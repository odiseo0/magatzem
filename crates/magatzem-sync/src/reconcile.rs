//! Real online-only reconciliation workflows for the «Por revisar» tray.
//!
//! Enforces `docs/api-v1.md` §3 invariants for `ResolveEscalatedSyncConflict`:
//! 1. Mandatory fresh server read before retrying or discarding.
//! 2. `inventory_manage` RBAC verification before issuing conflict mutations.
//! 3. Fresh UUIDv7 `operationId` on retry (never reuses the failed `operationId`).
//! 4. Dependent `depends_on_json` protection when discarding (`BlockIfDependentsExist` or
//!    atomic cascade).

use std::sync::Mutex;

use chrono::{SecondsFormat, Utc};
use magatzem_core::ApiErrorCode;
use magatzem_storage::{DiscardDependentsPolicy, Storage};
use uuid::Uuid;

use crate::contracts::{ConflictResolutionKind, ResolveEscalatedConflictRequest};
use crate::engine::{SyncCycleReport, SyncEngine};
use crate::error::{SyncError, SyncResult, lock_storage};
use crate::sse::StopSignal;

/// Options controlling how a «Por revisar» conflict/rejected operation is retried.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConflictRetryOptions {
    pub note: Option<String>,
    pub updated_payload_json: Option<String>,
    pub push_immediately: bool,
}

impl Default for ConflictRetryOptions {
    fn default() -> Self {
        Self {
            note: None,
            updated_payload_json: None,
            push_immediately: true,
        }
    }
}

/// Outcome returned after replacing and optionally pushing a conflicted outbox entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConflictRetryResult {
    pub old_operation_id: Uuid,
    pub new_operation_id: Uuid,
    pub resolved_at: String,
    pub sync_report: Option<SyncCycleReport>,
    pub phase1_fallback_notice: bool,
}

/// Options controlling how a «Por revisar» conflict/rejected operation is discarded.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ConflictDiscardOptions {
    pub note: Option<String>,
    pub dependents_policy: DiscardDependentsPolicy,
}

/// Outcome returned after discarding a conflicted outbox entry (and any cascaded dependents).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConflictDiscardResult {
    pub operation_id: Uuid,
    pub cascaded_operation_ids: Vec<Uuid>,
    pub resolved_at: String,
    pub phase1_fallback_notice: bool,
}

/// Coordinates real server-backed «Por revisar» reconciliation without holding `Mutex<Storage>`
/// across HTTP calls.
#[derive(Debug, Clone, Copy)]
pub struct ConflictReconciler<'a> {
    engine: &'a SyncEngine,
}

impl<'a> ConflictReconciler<'a> {
    /// Creates a [`ConflictReconciler`] backed by `engine`.
    #[must_use]
    pub const fn new(engine: &'a SyncEngine) -> Self {
        Self { engine }
    }

    /// Reconciles a `conflict`/`rejected` outbox entry by:
    /// 1. Refreshing workspace permissions & remote state (`snapshot`/`changes`).
    /// 2. Enforcing `inventory_manage` and validating local preconditions (active item/location/stock).
    /// 3. Generating a fresh UUIDv7 `replacement_operation_id` and calling `ResolveEscalatedSyncConflict`.
    /// 4. Atomically replacing the failed operation in SQLite inside `BEGIN IMMEDIATE`.
    /// 5. Optionally triggering an immediate `sync_once` cycle to push the replacement.
    pub fn retry_conflict(
        &self,
        storage: &Mutex<Storage>,
        workspace_id: Uuid,
        operation_id: Uuid,
        options: ConflictRetryOptions,
        stop: Option<&StopSignal>,
    ) -> SyncResult<ConflictRetryResult> {
        let _gate = self.engine.lock_sync_gate()?;
        let refresh = self
            .engine
            .refresh_from_server_unlocked(storage, Some(workspace_id), stop)?;
        ensure_manage_permission(&refresh)?;

        {
            let db = lock_storage(storage)?;
            db.validate_conflict_retry_preconditions(
                workspace_id,
                operation_id,
                options.updated_payload_json.as_deref(),
            )?;
        }

        let replacement_operation_id = Uuid::now_v7();
        let req = ResolveEscalatedConflictRequest {
            operation_id,
            resolution: ConflictResolutionKind::Retry,
            note: options.note,
            replacement_operation_id: Some(replacement_operation_id),
        };
        let (resolved_at, phase1_fallback_notice) =
            self.execute_resolve_or_phase1_fallback(workspace_id, &req)?;

        {
            let mut db = lock_storage(storage)?;
            db.replace_conflict_for_retry(
                workspace_id,
                operation_id,
                replacement_operation_id,
                options.updated_payload_json.as_deref(),
            )?;
        }

        let sync_report = if options.push_immediately {
            Some(
                self.engine
                    .sync_once_unlocked(storage, Some(workspace_id), stop)?,
            )
        } else {
            None
        };

        Ok(ConflictRetryResult {
            old_operation_id: operation_id,
            new_operation_id: replacement_operation_id,
            resolved_at,
            sync_report,
            phase1_fallback_notice,
        })
    }

    /// Discards a `conflict`/`rejected` outbox entry after fresh server validation, permission check
    /// (`inventory_manage`), and `depends_on_json` child protection.
    pub fn discard_conflict(
        &self,
        storage: &Mutex<Storage>,
        workspace_id: Uuid,
        operation_id: Uuid,
        options: ConflictDiscardOptions,
        stop: Option<&StopSignal>,
    ) -> SyncResult<ConflictDiscardResult> {
        let _gate = self.engine.lock_sync_gate()?;
        let refresh = self
            .engine
            .refresh_from_server_unlocked(storage, Some(workspace_id), stop)?;
        ensure_manage_permission(&refresh)?;

        {
            let db = lock_storage(storage)?;
            db.validate_conflict_discard_preconditions(
                workspace_id,
                operation_id,
                options.dependents_policy,
            )?;
        }

        let req = ResolveEscalatedConflictRequest {
            operation_id,
            resolution: ConflictResolutionKind::Discard,
            note: options.note,
            replacement_operation_id: None,
        };
        let (resolved_at, phase1_fallback_notice) =
            self.execute_resolve_or_phase1_fallback(workspace_id, &req)?;

        let discarded = {
            let mut db = lock_storage(storage)?;
            db.discard_conflict_operation(workspace_id, operation_id, options.dependents_policy)?
        };

        Ok(ConflictDiscardResult {
            operation_id: discarded.operation_id,
            cascaded_operation_ids: discarded.cascaded_operation_ids,
            resolved_at,
            phase1_fallback_notice,
        })
    }

    fn execute_resolve_or_phase1_fallback(
        &self,
        workspace_id: Uuid,
        req: &ResolveEscalatedConflictRequest,
    ) -> SyncResult<(String, bool)> {
        match self.engine.http_client().resolve_escalated_sync_conflict(
            workspace_id,
            req,
            Uuid::now_v7(),
        ) {
            Ok(ack) => {
                validate_conflict_ack(&ack, req.operation_id, req.resolution)?;
                Ok((ack.resolved_at, false))
            }
            // Phase 1 magatzem-api does not mount /v1/sync/conflicts/{id}/resolve yet (HTTP 404).
            // Because we already performed a mandatory fresh server refresh and RBAC check above,
            // allow local «Reintentar tras actualizar» / «Descartar local» and report the notice.
            Err(SyncError::Api { status: 404, .. }) => Ok((
                Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true),
                true,
            )),
            Err(err) => Err(err),
        }
    }

    /// Requeues a `failed` media entry back to `local_pending` and optionally runs `sync_once`
    /// so its Garage upload confirms and unblocks dependent `sync_outbox` operations.
    pub fn retry_failed_media(
        &self,
        storage: &Mutex<Storage>,
        workspace_id: Uuid,
        media_id: Uuid,
        sync_immediately: bool,
        stop: Option<&StopSignal>,
    ) -> SyncResult<Option<SyncCycleReport>> {
        {
            let mut db = lock_storage(storage)?;
            db.requeue_failed_media(media_id)?;
        }
        if sync_immediately {
            let report = self.engine.sync_once(storage, Some(workspace_id), stop)?;
            Ok(Some(report))
        } else {
            Ok(None)
        }
    }
}

fn validate_conflict_ack(
    ack: &crate::contracts::ResolveEscalatedConflictResponse,
    expected_operation_id: Uuid,
    expected_resolution: ConflictResolutionKind,
) -> SyncResult<()> {
    if ack.operation_id != expected_operation_id || ack.resolution != expected_resolution {
        return Err(SyncError::Serialization {
            message: format!(
                "ResolveEscalatedSyncConflict response mismatch: expected ({expected_operation_id}, {expected_resolution:?}), got ({}, {:?})",
                ack.operation_id, ack.resolution
            ),
        });
    }
    Ok(())
}

fn ensure_manage_permission(refresh: &crate::engine::ServerRefreshOutcome) -> SyncResult<()> {
    if refresh.paused_permission_revoked || !refresh.workspace.permissions.can_manage() {
        return Err(SyncError::ForbiddenPermission {
            code: ApiErrorCode::ForbiddenPermission,
            message: "ResolveEscalatedSyncConflict requires inventory_manage permission"
                .to_string(),
            reason: None,
            request_id: None,
        });
    }
    Ok(())
}
