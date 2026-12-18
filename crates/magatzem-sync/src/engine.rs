//! Silent background synchronization orchestrator (`SyncEngine`).
//!
//! Coordinates startup crash recovery, workspace permission validation, initial snapshot bootstrap,
//! incremental `/v1/sync/changes` delta pulls (`410 Gone` fallback), Garage S3 media draining, and
//! atomic outbox push + cursor swap without ever holding `Mutex<Storage>` across HTTP or file I/O.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};

use chrono::{SecondsFormat, Utc};
use magatzem_storage::{
    RecoveredQueues, Storage, StorageError, SyncChangeEntity, SyncReceiptResolution,
};
use uuid::Uuid;

use crate::contracts::{SyncAudienceDto, WorkspaceCurrentDto, WorkspaceSummaryDto};
use crate::error::{SyncError, SyncResult, lock_storage};
use crate::http_client::ApiHttpClient;
use crate::mapper::{
    map_change_log, map_claimed_outbox_to_envelope, map_snapshot, map_workspace_context,
};
use crate::media_worker::{MediaDrainReport, MediaQueueWorker};
use crate::sse::StopSignal;
use crate::{SyncOperationReceipt, SyncOperationStatus};

const DEFAULT_CHANGES_PAGE_LIMIT: u32 = 500;
const DEFAULT_MAX_CHANGES_PAGES: usize = 64;
const DEFAULT_OUTBOX_BATCH_SIZE: usize = 32;
const DEFAULT_MAX_OUTBOX_ROUNDS: usize = 32;

/// Tuning limits for [`SyncEngine`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SyncEngineConfig {
    pub changes_page_limit: u32,
    pub max_changes_pages: usize,
    pub outbox_batch_size: usize,
    pub max_outbox_rounds: usize,
    pub drain_media_before_push: bool,
    pub preferred_workspace_id: Option<Uuid>,
}

impl Default for SyncEngineConfig {
    fn default() -> Self {
        Self {
            changes_page_limit: DEFAULT_CHANGES_PAGE_LIMIT,
            max_changes_pages: DEFAULT_MAX_CHANGES_PAGES,
            outbox_batch_size: DEFAULT_OUTBOX_BATCH_SIZE,
            max_outbox_rounds: DEFAULT_MAX_OUTBOX_ROUNDS,
            drain_media_before_push: true,
            preferred_workspace_id: None,
        }
    }
}

/// Summary metrics produced by one [`SyncEngine::sync_once`] cycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SyncCycleReport {
    pub workspace_id: Uuid,
    pub recovered_outbox: usize,
    pub recovered_media: usize,
    pub snapshot_applied: bool,
    pub changes_applied: usize,
    pub media_report: MediaDrainReport,
    pub operations_applied: usize,
    pub operations_conflicted: usize,
    pub operations_rejected: usize,
    pub operations_deferred: usize,
    pub cursor_after: i64,
    pub paused_permission_revoked: bool,
}

/// Result returned by [`SyncEngine::refresh_from_server`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerRefreshOutcome {
    pub workspace: WorkspaceCurrentDto,
    pub recovered: RecoveredQueues,
    pub snapshot_applied: bool,
    pub changes_applied: usize,
    pub cursor_after: i64,
    pub paused_permission_revoked: bool,
}

/// RAII guard returning unresolved `sending` outbox rows back to `pending` on early error/panic.
struct ClaimedOutboxGuard<'a> {
    storage: &'a Mutex<Storage>,
    remaining: Vec<Uuid>,
    armed: bool,
}

impl<'a> ClaimedOutboxGuard<'a> {
    fn new(storage: &'a Mutex<Storage>, ids: Vec<Uuid>) -> Self {
        Self {
            storage,
            remaining: ids,
            armed: true,
        }
    }

    fn mark_resolved_set(&mut self, resolved: &HashSet<Uuid>) {
        self.remaining.retain(|id| !resolved.contains(id));
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for ClaimedOutboxGuard<'_> {
    fn drop(&mut self) {
        if self.armed
            && !self.remaining.is_empty()
            && let Ok(mut db) = self.storage.lock()
        {
            let _ = db.release_sending_outbox_batch(&self.remaining, false);
        }
    }
}

struct PulledChangesBatch {
    entities: Vec<SyncChangeEntity>,
    cursor_after: i64,
    synced_at: String,
    requires_snapshot: bool,
    members_changed: bool,
    truncated: bool,
}

/// Coordinates offline-first HTTP sync, Garage S3 media draining, and atomic SQLite projection.
///
/// Serializes full sync cycles behind an internal `sync_gate` so concurrent callers cannot race
/// FIFO outbox batches while `Mutex<Storage>` is released during HTTP/file I/O.
#[derive(Debug)]
pub struct SyncEngine {
    http_client: ApiHttpClient,
    media_worker: MediaQueueWorker,
    config: SyncEngineConfig,
    recovered_once: AtomicBool,
    sync_gate: Mutex<()>,
}

impl SyncEngine {
    /// Creates a [`SyncEngine`] over shared HTTP, Garage media, and configuration handles.
    #[must_use]
    pub fn new(
        http_client: ApiHttpClient,
        media_worker: MediaQueueWorker,
        config: SyncEngineConfig,
    ) -> Self {
        Self {
            http_client,
            media_worker,
            config,
            recovered_once: AtomicBool::new(false),
            sync_gate: Mutex::new(()),
        }
    }

    /// Returns the underlying authenticated API HTTP client.
    #[must_use]
    pub const fn http_client(&self) -> &ApiHttpClient {
        &self.http_client
    }

    /// Returns the Garage media worker handle.
    #[must_use]
    pub const fn media_worker(&self) -> &MediaQueueWorker {
        &self.media_worker
    }

    /// Returns the engine tuning configuration.
    #[must_use]
    pub const fn config(&self) -> SyncEngineConfig {
        self.config
    }

    /// Explicitly recovers interrupted `sending` / `uploading` queue rows inside `BEGIN IMMEDIATE`.
    pub fn recover_in_flight(&self, storage: &Mutex<Storage>) -> SyncResult<RecoveredQueues> {
        let _gate = self.lock_sync_gate()?;
        let mut db = lock_storage(storage)?;
        let recovered = db.recover_in_flight_sync_queues()?;
        self.recovered_once.store(true, Ordering::SeqCst);
        Ok(recovered)
    }

    /// Refreshes workspace context/permissions and remote state (`snapshot` or incremental `changes`)
    /// without draining `media_cache_queue` or pushing `sync_outbox`.
    pub fn refresh_from_server(
        &self,
        storage: &Mutex<Storage>,
        expected_workspace_id: Option<Uuid>,
        stop: Option<&StopSignal>,
    ) -> SyncResult<ServerRefreshOutcome> {
        let _gate = self.lock_sync_gate()?;
        self.refresh_from_server_unlocked(storage, expected_workspace_id, stop)
    }

    pub(crate) fn refresh_from_server_unlocked(
        &self,
        storage: &Mutex<Storage>,
        expected_workspace_id: Option<Uuid>,
        stop: Option<&StopSignal>,
    ) -> SyncResult<ServerRefreshOutcome> {
        let recovered = self.recover_once_if_needed(storage)?;
        self.pull_workspace_state(storage, expected_workspace_id, recovered, stop)
    }

    /// Runs one complete silent sync cycle serialized by `sync_gate`:
    /// 1. First-run recovery of `sending` / `uploading` queue rows.
    /// 2. Live workspace context & permission verification (`/v1/workspaces/current`).
    /// 3. Snapshot bootstrap or incremental `/v1/sync/changes` pull (with `410` snapshot fallback).
    /// 4. Garage media queue upload drain (`presign-upload` -> `PUT` -> `confirm`).
    /// 5. Bounded FIFO rounds of `sync_outbox` push -> `/v1/sync/changes?cursor=C_prev` -> atomic
    ///    swap via `apply_changes_and_clear_applied_ops`.
    pub fn sync_once(
        &self,
        storage: &Mutex<Storage>,
        expected_workspace_id: Option<Uuid>,
        stop: Option<&StopSignal>,
    ) -> SyncResult<SyncCycleReport> {
        let _gate = self.lock_sync_gate()?;
        self.sync_once_unlocked(storage, expected_workspace_id, stop)
    }

    pub(crate) fn sync_once_unlocked(
        &self,
        storage: &Mutex<Storage>,
        expected_workspace_id: Option<Uuid>,
        stop: Option<&StopSignal>,
    ) -> SyncResult<SyncCycleReport> {
        let recovered = self.recover_once_if_needed(storage)?;
        let refresh = self.pull_workspace_state(storage, expected_workspace_id, recovered, stop)?;

        let mut report = SyncCycleReport {
            workspace_id: refresh.workspace.workspace_id,
            recovered_outbox: refresh.recovered.outbox_requeued,
            recovered_media: refresh.recovered.media_requeued,
            snapshot_applied: refresh.snapshot_applied,
            changes_applied: refresh.changes_applied,
            cursor_after: refresh.cursor_after,
            paused_permission_revoked: refresh.paused_permission_revoked,
            ..SyncCycleReport::default()
        };

        if report.paused_permission_revoked || stop.is_some_and(StopSignal::is_stopped) {
            return Ok(report);
        }

        let ws_id = refresh.workspace.workspace_id;
        if self.config.drain_media_before_push {
            report.media_report = self
                .media_worker
                .drain_pending_uploads(storage, ws_id, stop)?;
        }

        if stop.is_some_and(StopSignal::is_stopped) {
            return Ok(report);
        }

        self.push_ready_outbox_rounds(storage, ws_id, stop, &mut report)?;
        Ok(report)
    }

    pub(crate) fn lock_sync_gate(&self) -> SyncResult<MutexGuard<'_, ()>> {
        self.sync_gate.lock().map_err(|_| SyncError::LockPoisoned {
            message: "sync engine gate mutex poisoned".to_string(),
        })
    }

    fn recover_once_if_needed(&self, storage: &Mutex<Storage>) -> SyncResult<RecoveredQueues> {
        if !self.recovered_once.load(Ordering::SeqCst) {
            let mut db = lock_storage(storage)?;
            let recovered = db.recover_in_flight_sync_queues()?;
            self.recovered_once.store(true, Ordering::SeqCst);
            return Ok(recovered);
        }
        Ok(RecoveredQueues::default())
    }

    fn pull_workspace_state(
        &self,
        storage: &Mutex<Storage>,
        expected_workspace_id: Option<Uuid>,
        recovered: RecoveredQueues,
        stop: Option<&StopSignal>,
    ) -> SyncResult<ServerRefreshOutcome> {
        let local_ws = {
            let db = lock_storage(storage)?;
            let bound = db.bound_workspace_id()?;
            let active = db.active_workspace_id()?;
            bound.or(active)
        };

        let target_ws = match local_ws {
            Some(existing_ws) => {
                if let Some(expected) = expected_workspace_id
                    && expected != existing_ws
                {
                    return Err(SyncError::Storage(Box::new(
                        StorageError::WorkspaceMismatch {
                            expected,
                            actual: existing_ws,
                        },
                    )));
                }
                existing_ws
            }
            None => match expected_workspace_id {
                Some(chosen) => chosen,
                None => self.discover_bootstrap_workspace()?,
            },
        };

        let stored_cursor = {
            let db = lock_storage(storage)?;
            db.sync_state(target_ws)?.map_or(0, |s| s.last_cursor)
        };

        let ws_dto = match self.http_client.current_workspace(target_ws) {
            Ok(dto) => dto,
            Err(SyncError::ForbiddenPermission { .. }) => {
                persist_revoked_permissions(storage, target_ws)?;
                return Ok(ServerRefreshOutcome {
                    workspace: fallback_revoked_workspace(target_ws),
                    recovered,
                    snapshot_applied: false,
                    changes_applied: 0,
                    cursor_after: stored_cursor,
                    paused_permission_revoked: true,
                });
            }
            Err(err) => return Err(err),
        };

        if ws_dto.workspace_id != target_ws {
            return Err(SyncError::Storage(Box::new(
                StorageError::WorkspaceMismatch {
                    expected: target_ws,
                    actual: ws_dto.workspace_id,
                },
            )));
        }

        let ws_id = ws_dto.workspace_id;
        let now_ts = now_utc_rfc3339();
        let ws_proj = map_workspace_context(ws_dto.clone(), &now_ts)?;
        let existing_sync_state = {
            let mut db = lock_storage(storage)?;
            db.bind_workspace(ws_id)?;
            db.apply_workspace_context(&ws_proj)?;
            db.sync_state(ws_id)?
        };
        let _ = self
            .http_client
            .auth()
            .update_session_metadata(Some(ws_id), None, None);

        if !ws_dto.permissions.can_read() {
            return Ok(ServerRefreshOutcome {
                workspace: ws_dto,
                recovered,
                snapshot_applied: false,
                changes_applied: 0,
                cursor_after: existing_sync_state.map_or(0, |s| s.last_cursor),
                paused_permission_revoked: true,
            });
        }

        let mut outcome = ServerRefreshOutcome {
            workspace: ws_dto,
            recovered,
            snapshot_applied: false,
            changes_applied: 0,
            cursor_after: existing_sync_state.as_ref().map_or(0, |s| s.last_cursor),
            paused_permission_revoked: false,
        };

        let Some(sync_state) = existing_sync_state else {
            return self.bootstrap_snapshot_into_outcome(storage, ws_id, outcome);
        };

        let pulled = match self.pull_changes_pages(ws_id, sync_state.last_cursor, stop) {
            Ok(batch) => batch,
            Err(SyncError::CursorExpired { .. }) => {
                return self.bootstrap_snapshot_into_outcome(storage, ws_id, outcome);
            }
            Err(SyncError::ForbiddenPermission { .. }) => {
                persist_revoked_permissions(storage, ws_id)?;
                outcome.paused_permission_revoked = true;
                return Ok(outcome);
            }
            Err(err) => return Err(err),
        };

        if pulled.requires_snapshot {
            return self.bootstrap_snapshot_into_outcome(storage, ws_id, outcome);
        }

        let next_cursor = pulled.cursor_after.max(sync_state.last_cursor);
        if !pulled.entities.is_empty() || next_cursor > sync_state.last_cursor {
            let mut db = lock_storage(storage)?;
            db.apply_sync_changes(ws_id, &pulled.entities, next_cursor, &pulled.synced_at)?;
            outcome.changes_applied = pulled.entities.len();
            outcome.cursor_after = next_cursor;
        }

        if pulled.members_changed {
            self.refresh_member_permissions_after_delta(storage, ws_id, &mut outcome)?;
        }

        Ok(outcome)
    }

    fn bootstrap_snapshot_into_outcome(
        &self,
        storage: &Mutex<Storage>,
        ws_id: Uuid,
        mut outcome: ServerRefreshOutcome,
    ) -> SyncResult<ServerRefreshOutcome> {
        let snap_dto = match self.http_client.fetch_sync_snapshot(ws_id) {
            Ok(s) => s,
            Err(SyncError::ForbiddenPermission { .. }) => {
                persist_revoked_permissions(storage, ws_id)?;
                outcome.paused_permission_revoked = true;
                return Ok(outcome);
            }
            Err(err) => return Err(err),
        };
        let ws_after = snap_dto.workspace.clone();
        let snap_proj = map_snapshot(snap_dto)?;
        {
            let mut db = lock_storage(storage)?;
            db.bind_workspace(ws_id)?;
            db.apply_snapshot(&snap_proj)?;
        }
        outcome.workspace = ws_after;
        outcome.snapshot_applied = true;
        outcome.cursor_after = snap_proj.cursor;
        if !outcome.workspace.permissions.can_read() {
            outcome.paused_permission_revoked = true;
        }
        Ok(outcome)
    }

    fn discover_bootstrap_workspace(&self) -> SyncResult<Uuid> {
        let profile = self.http_client.fetch_auth_me()?;
        let _ = self.http_client.auth().update_session_metadata(
            None,
            Some(profile.email),
            Some(profile.full_name),
        );

        let active_workspaces: Vec<WorkspaceSummaryDto> = profile
            .workspaces
            .into_iter()
            .filter(WorkspaceSummaryDto::is_active)
            .collect();
        if active_workspaces.is_empty() {
            return Err(SyncError::NoActiveWorkspaces);
        }
        if let Some(preferred) = self.config.preferred_workspace_id
            && active_workspaces
                .iter()
                .any(|ws| ws.workspace_id == preferred)
        {
            return Ok(preferred);
        }
        if active_workspaces.len() == 1 {
            return Ok(active_workspaces[0].workspace_id);
        }
        Err(SyncError::WorkspaceSelectionRequired {
            workspaces: active_workspaces,
        })
    }

    fn refresh_member_permissions_after_delta(
        &self,
        storage: &Mutex<Storage>,
        ws_id: Uuid,
        outcome: &mut ServerRefreshOutcome,
    ) -> SyncResult<()> {
        let ws_dto = match self.http_client.current_workspace(ws_id) {
            Ok(dto) => dto,
            Err(SyncError::ForbiddenPermission { .. }) => {
                persist_revoked_permissions(storage, ws_id)?;
                outcome.paused_permission_revoked = true;
                return Ok(());
            }
            Err(err) => return Err(err),
        };
        let now_ts = now_utc_rfc3339();
        let ws_proj = map_workspace_context(ws_dto.clone(), &now_ts)?;
        {
            let mut db = lock_storage(storage)?;
            db.apply_workspace_context(&ws_proj)?;
        }
        outcome.workspace = ws_dto;
        if !outcome.workspace.permissions.can_read() {
            outcome.paused_permission_revoked = true;
        }
        Ok(())
    }

    fn push_ready_outbox_rounds(
        &self,
        storage: &Mutex<Storage>,
        ws_id: Uuid,
        stop: Option<&StopSignal>,
        report: &mut SyncCycleReport,
    ) -> SyncResult<()> {
        if self.config.outbox_batch_size == 0 {
            return Ok(());
        }

        for _round in 0..self.config.max_outbox_rounds {
            if stop.is_some_and(StopSignal::is_stopped) {
                break;
            }

            let (cursor_before, claimed) = {
                let mut db = lock_storage(storage)?;
                let c_prev = db.sync_state(ws_id)?.map_or(0, |s| s.last_cursor);
                let batch = db.claim_ready_outbox_batch(self.config.outbox_batch_size)?;
                (c_prev, batch)
            };
            if claimed.is_empty() {
                break;
            }

            let claimed_len = claimed.len();
            let claimed_ids: Vec<Uuid> = claimed.iter().map(|op| op.record.operation_id).collect();
            let mut guard = ClaimedOutboxGuard::new(storage, claimed_ids.clone());

            let mut envelopes = Vec::with_capacity(claimed_len);
            for op in &claimed {
                envelopes.push(map_claimed_outbox_to_envelope(op)?);
            }

            let push_resp = match self.http_client.push_sync_operations(ws_id, envelopes) {
                Ok(resp) => resp,
                Err(err) if err.is_retryable() => {
                    release_batch(storage, &claimed_ids, true)?;
                    guard.disarm();
                    report.operations_deferred += claimed_len;
                    break;
                }
                Err(SyncError::ForbiddenPermission { .. }) => {
                    release_batch(storage, &claimed_ids, false)?;
                    let mut temp_outcome = ServerRefreshOutcome {
                        workspace: fallback_revoked_workspace(ws_id),
                        recovered: RecoveredQueues::default(),
                        snapshot_applied: false,
                        changes_applied: 0,
                        cursor_after: cursor_before,
                        paused_permission_revoked: false,
                    };
                    self.refresh_member_permissions_after_delta(storage, ws_id, &mut temp_outcome)?;
                    report.paused_permission_revoked = temp_outcome.paused_permission_revoked;
                    guard.disarm();
                    break;
                }
                Err(err) => {
                    release_batch(storage, &claimed_ids, false)?;
                    guard.disarm();
                    return Err(err);
                }
            };

            let partitioned = partition_receipts(&claimed_ids, push_resp.results)?;
            let mut resolved_ids = HashSet::new();

            if !partitioned.failed_receipts.is_empty() {
                let mut db = lock_storage(storage)?;
                for receipt in &partitioned.failed_receipts {
                    let resolution = receipt_to_failure_resolution(receipt)?;
                    db.apply_sync_receipt(receipt.operation_id(), resolution)?;
                    resolved_ids.insert(receipt.operation_id());
                    match receipt.status() {
                        SyncOperationStatus::Conflict => report.operations_conflicted += 1,
                        SyncOperationStatus::Rejected => report.operations_rejected += 1,
                        SyncOperationStatus::Applied => {}
                    }
                }
                guard.mark_resolved_set(&resolved_ids);
            }

            let mut applied_ok = true;
            if !partitioned.applied_ids.is_empty() {
                applied_ok = self.swap_applied_operations_with_changes(
                    storage,
                    ws_id,
                    cursor_before,
                    &partitioned.applied_ids,
                    partitioned.max_applied_cursor,
                    stop,
                    report,
                )?;
                if applied_ok {
                    resolved_ids.extend(&partitioned.applied_ids);
                    guard.mark_resolved_set(&resolved_ids);
                }
            }

            if !partitioned.missing_ids.is_empty() {
                release_batch(storage, &partitioned.missing_ids, false)?;
                resolved_ids.extend(&partitioned.missing_ids);
                guard.mark_resolved_set(&resolved_ids);
                report.operations_deferred += partitioned.missing_ids.len();
            }

            guard.disarm();
            // Do NOT break early on `claimed_len < outbox_batch_size`: applying operations in this
            // round can immediately unblock dependent outbox operations waiting in `depends_on_json`.
            if !applied_ok
                || report.paused_permission_revoked
                || (partitioned.applied_ids.is_empty() && partitioned.failed_receipts.is_empty())
            {
                break;
            }
        }

        Ok(())
    }

    /// Keeps `C_prev` (`cursor_before`), fetches `/v1/sync/changes?cursor=C_prev`, and executes
    /// `apply_changes_and_clear_applied_ops` inside one `BEGIN IMMEDIATE` transaction only once all
    /// deltas through `max_applied_cursor` have been downloaded without truncation.
    #[allow(clippy::too_many_arguments)]
    fn swap_applied_operations_with_changes(
        &self,
        storage: &Mutex<Storage>,
        ws_id: Uuid,
        cursor_before: i64,
        applied_ids: &[Uuid],
        max_applied_cursor: i64,
        stop: Option<&StopSignal>,
        report: &mut SyncCycleReport,
    ) -> SyncResult<bool> {
        let pulled = match self.pull_changes_pages(ws_id, cursor_before, stop) {
            Ok(batch) => batch,
            Err(SyncError::CursorExpired { .. }) => {
                return self.handle_snapshot_fallback_for_applied(
                    storage,
                    ws_id,
                    applied_ids,
                    max_applied_cursor,
                    report,
                );
            }
            Err(SyncError::ForbiddenPermission { .. }) => {
                release_batch(storage, applied_ids, false)?;
                persist_revoked_permissions(storage, ws_id)?;
                report.paused_permission_revoked = true;
                return Ok(false);
            }
            Err(err) if err.is_retryable() => {
                release_batch(storage, applied_ids, false)?;
                report.operations_deferred += applied_ids.len();
                return Ok(false);
            }
            Err(err) => {
                release_batch(storage, applied_ids, false)?;
                return Err(err);
            }
        };

        if pulled.requires_snapshot {
            return self.handle_snapshot_fallback_for_applied(
                storage,
                ws_id,
                applied_ids,
                max_applied_cursor,
                report,
            );
        }

        // Never advance `last_cursor` past unprojected deltas when changes were truncated or lag behind
        // `max_applied_cursor`: project whatever pages were pulled safely and defer clearing until
        // a full range through `max_applied_cursor` is projected.
        if pulled.truncated || pulled.cursor_after < max_applied_cursor {
            let safe_cursor = pulled.cursor_after.max(cursor_before);
            {
                let mut db = lock_storage(storage)?;
                if !pulled.entities.is_empty() || safe_cursor > cursor_before {
                    db.apply_sync_changes(ws_id, &pulled.entities, safe_cursor, &pulled.synced_at)?;
                }
                db.release_sending_outbox_batch(applied_ids, false)?;
            }
            report.changes_applied += pulled.entities.len();
            report.cursor_after = safe_cursor;
            report.operations_deferred += applied_ids.len();
            if pulled.members_changed {
                let mut temp_outcome = ServerRefreshOutcome {
                    workspace: fallback_revoked_workspace(ws_id),
                    recovered: RecoveredQueues::default(),
                    snapshot_applied: false,
                    changes_applied: 0,
                    cursor_after: safe_cursor,
                    paused_permission_revoked: false,
                };
                self.refresh_member_permissions_after_delta(storage, ws_id, &mut temp_outcome)?;
                if temp_outcome.paused_permission_revoked {
                    report.paused_permission_revoked = true;
                }
            }
            return Ok(false);
        }

        let target_cursor = pulled.cursor_after.max(cursor_before);
        {
            let mut db = lock_storage(storage)?;
            db.apply_changes_and_clear_applied_ops(
                ws_id,
                &pulled.entities,
                applied_ids,
                target_cursor,
                &pulled.synced_at,
            )?;
        }
        report.changes_applied += pulled.entities.len();
        report.operations_applied += applied_ids.len();
        report.cursor_after = target_cursor;

        if pulled.members_changed {
            let mut temp_outcome = ServerRefreshOutcome {
                workspace: fallback_revoked_workspace(ws_id),
                recovered: RecoveredQueues::default(),
                snapshot_applied: false,
                changes_applied: 0,
                cursor_after: target_cursor,
                paused_permission_revoked: false,
            };
            self.refresh_member_permissions_after_delta(storage, ws_id, &mut temp_outcome)?;
            if temp_outcome.paused_permission_revoked {
                report.paused_permission_revoked = true;
            }
        }

        Ok(true)
    }

    fn pull_changes_pages(
        &self,
        ws_id: Uuid,
        start_cursor: i64,
        stop: Option<&StopSignal>,
    ) -> SyncResult<PulledChangesBatch> {
        let mut cursor = start_cursor;
        let mut entities = Vec::new();
        let mut last_occurred = None;
        let mut members_changed = false;
        let mut truncated = false;

        for page_idx in 0..self.config.max_changes_pages {
            if stop.is_some_and(StopSignal::is_stopped) {
                truncated = true;
                break;
            }
            let page = self.http_client.fetch_sync_changes(
                ws_id,
                cursor,
                self.config.changes_page_limit,
            )?;
            if page.requires_snapshot {
                return Ok(PulledChangesBatch {
                    entities: Vec::new(),
                    cursor_after: cursor,
                    synced_at: now_utc_rfc3339(),
                    requires_snapshot: true,
                    members_changed: false,
                    truncated: false,
                });
            }

            let raw_len = page.changes.len();
            let has_more = page.has_more;
            let prev_cursor = cursor;
            cursor = page.next_cursor.max(cursor);

            for delta in page.changes {
                if delta.audience == SyncAudienceDto::Members {
                    members_changed = true;
                }
                last_occurred = Some(delta.occurred_at.clone());
                if let Some(mapped) = map_change_log(delta, ws_id)? {
                    entities.push(mapped);
                }
            }

            if !has_more || raw_len == 0 {
                break;
            }
            if page.next_cursor <= prev_cursor || page_idx + 1 == self.config.max_changes_pages {
                truncated = true;
                break;
            }
        }

        Ok(PulledChangesBatch {
            entities,
            cursor_after: cursor,
            synced_at: last_occurred.unwrap_or_else(now_utc_rfc3339),
            requires_snapshot: false,
            members_changed,
            truncated,
        })
    }

    fn handle_snapshot_fallback_for_applied(
        &self,
        storage: &Mutex<Storage>,
        ws_id: Uuid,
        applied_ids: &[Uuid],
        max_applied_cursor: i64,
        report: &mut SyncCycleReport,
    ) -> SyncResult<bool> {
        let snap_dto = match self.http_client.fetch_sync_snapshot(ws_id) {
            Ok(s) => s,
            Err(SyncError::ForbiddenPermission { .. }) => {
                release_batch(storage, applied_ids, false)?;
                persist_revoked_permissions(storage, ws_id)?;
                report.paused_permission_revoked = true;
                return Ok(false);
            }
            Err(err) if err.is_retryable() => {
                release_batch(storage, applied_ids, false)?;
                report.operations_deferred += applied_ids.len();
                return Ok(false);
            }
            Err(err) => {
                release_batch(storage, applied_ids, false)?;
                return Err(err);
            }
        };

        let ws_perm_can_read = snap_dto.workspace.permissions.can_read();
        let snap_proj = map_snapshot(snap_dto)?;
        let snap_cursor = snap_proj.cursor;
        {
            let mut db = lock_storage(storage)?;
            if snap_cursor >= max_applied_cursor {
                db.apply_snapshot_and_clear_applied_ops(&snap_proj, applied_ids)?;
                report.operations_applied += applied_ids.len();
            } else {
                db.apply_snapshot(&snap_proj)?;
                db.release_sending_outbox_batch(applied_ids, false)?;
                report.operations_deferred += applied_ids.len();
            }
        }
        report.snapshot_applied = true;
        report.cursor_after = snap_cursor;
        if !ws_perm_can_read {
            report.paused_permission_revoked = true;
            return Ok(false);
        }
        Ok(snap_cursor >= max_applied_cursor)
    }
}

fn release_batch(
    storage: &Mutex<Storage>,
    ids: &[Uuid],
    increment_attempts: bool,
) -> SyncResult<()> {
    if ids.is_empty() {
        return Ok(());
    }
    let mut db = lock_storage(storage)?;
    db.release_sending_outbox_batch(ids, increment_attempts)?;
    Ok(())
}

fn persist_revoked_permissions(storage: &Mutex<Storage>, workspace_id: Uuid) -> SyncResult<()> {
    let mut db = lock_storage(storage)?;
    db.mark_workspace_permissions_revoked(workspace_id)?;
    Ok(())
}

struct PartitionedReceipts {
    applied_ids: Vec<Uuid>,
    max_applied_cursor: i64,
    failed_receipts: Vec<SyncOperationReceipt>,
    missing_ids: Vec<Uuid>,
}

fn partition_receipts(
    claimed_ids: &[Uuid],
    receipts: Vec<SyncOperationReceipt>,
) -> SyncResult<PartitionedReceipts> {
    let mut by_id: HashMap<Uuid, SyncOperationReceipt> = HashMap::with_capacity(receipts.len());
    for receipt in receipts {
        by_id.insert(receipt.operation_id(), receipt);
    }

    let mut applied_ids = Vec::new();
    let mut max_applied_cursor = 0_i64;
    let mut failed_receipts = Vec::new();
    let mut missing_ids = Vec::new();

    for &op_id in claimed_ids {
        match by_id.remove(&op_id) {
            Some(receipt) => match receipt.status() {
                SyncOperationStatus::Applied => {
                    let cursor = receipt.cursor().ok_or_else(|| SyncError::Serialization {
                        message: format!(
                            "applied sync receipt {op_id} missing positive cursor"
                        ),
                    })?;
                    max_applied_cursor = max_applied_cursor.max(cursor);
                    applied_ids.push(op_id);
                }
                SyncOperationStatus::Conflict | SyncOperationStatus::Rejected => {
                    failed_receipts.push(receipt);
                }
            },
            None => missing_ids.push(op_id),
        }
    }

    Ok(PartitionedReceipts {
        applied_ids,
        max_applied_cursor,
        failed_receipts,
        missing_ids,
    })
}

fn receipt_to_failure_resolution(receipt: &SyncOperationReceipt) -> SyncResult<SyncReceiptResolution> {
    let error_code = receipt.error_code().ok_or_else(|| SyncError::Serialization {
        message: format!(
            "conflict/rejected receipt {} missing errorCode",
            receipt.operation_id()
        ),
    })?;
    let error_message = receipt
        .message()
        .map(str::trim)
        .filter(|msg| !msg.is_empty())
        .map(str::to_string);

    match receipt.status() {
        SyncOperationStatus::Conflict => Ok(SyncReceiptResolution::Conflict {
            error_code,
            error_message,
        }),
        SyncOperationStatus::Rejected => Ok(SyncReceiptResolution::Rejected {
            error_code,
            error_message,
        }),
        SyncOperationStatus::Applied => Err(SyncError::Serialization {
            message: "expected conflict/rejected receipt, got applied".to_string(),
        }),
    }
}

fn now_utc_rfc3339() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true)
}

fn fallback_revoked_workspace(workspace_id: Uuid) -> WorkspaceCurrentDto {
    WorkspaceCurrentDto {
        workspace_id,
        name: String::new(),
        time_zone: "UTC".to_string(),
        default_currency: "USD".to_string(),
        status: None,
        role: magatzem_core::WorkspaceRole::Member,
        permissions: magatzem_core::WorkspacePermissions {
            inventory_read: magatzem_core::PermissionGrant::None,
            inventory_use: magatzem_core::PermissionGrant::None,
            inventory_manage: magatzem_core::PermissionGrant::None,
            analytics_read: magatzem_core::PermissionGrant::None,
        },
        updated_at: None,
    }
}
