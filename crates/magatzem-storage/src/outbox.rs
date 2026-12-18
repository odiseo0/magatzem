use std::collections::{HashSet, VecDeque};

use chrono::NaiveDate;
use magatzem_core::{
    ApiErrorCode, AssetStatus, BatchStatus, CaptureMethod, ItemKind, MAX_BASE_QTY, MovementKind,
    OutboxStatus, WorkspacePermissions,
};
use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::db::{
    Storage, check_bound_workspace_in_tx, enum_from_sql, enum_to_sql, fold_qty_u32,
    load_workspace_permissions, now_rfc3339_utc, parse_base_qty, parse_uuid,
};
use crate::error::{StorageError, StorageResult};
use crate::media_queue::MediaUploadStatus;
use crate::ops_outbox::{
    load_active_batch_status_intents, load_extra_stock_deltas, push_unique_dep,
    resolve_active_entity_with_op, resolve_active_item_with_op,
};

/// Maximum `depends_on` entries permitted per outbox operation (`docs/database-schema.md` §4.2).
pub const MAX_OUTBOX_DEPENDS_ON: usize = 8;

/// Payload for `RecordMovement` matching `SyncRecordMovementPayload` in `contracts/api-v1/schemas.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordMovementPayload {
    pub item_id: Uuid,
    pub location_id: Uuid,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_location_id: Option<Uuid>,
    pub movement_kind: MovementKind,
    pub capture_method: CaptureMethod,
    pub qty_delta: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<NaiveDate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rfid_tag_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit_cost: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit_sale_price: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub currency: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_asset_status: Option<AssetStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Optimistic delta stored in `local_intents.delta_json` for stock folding (including transfers & new batches).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StockDeltaIntent {
    pub workspace_id: Uuid,
    pub item_id: Uuid,
    pub location_id: Uuid,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_location_id: Option<Uuid>,
    pub movement_kind: MovementKind,
    pub capture_method: CaptureMethod,
    pub qty_delta: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<NaiveDate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_asset_status: Option<AssetStatus>,
}

/// Input parameters to record an offline stock movement (`-1`, `+1`, etc.) locally.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnqueueMovementInput {
    pub workspace_id: Uuid,
    pub item_id: Uuid,
    pub location_id: Uuid,
    pub movement_kind: MovementKind,
    pub capture_method: CaptureMethod,
    pub qty_delta: i32,
    pub batch_id: Option<Uuid>,
    pub reason: Option<String>,
    pub depends_on: Vec<Uuid>,
}

/// Extended movement input supporting transfers (`transfer_out`), batch intake (`batch_code` +
/// `expires_at`), cost/price metadata, RFID tag references, and `asset_status_change`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnqueueExtendedMovementInput {
    pub base: EnqueueMovementInput,
    pub target_location_id: Option<Uuid>,
    pub batch_code: Option<String>,
    pub expires_at: Option<NaiveDate>,
    pub rfid_tag_id: Option<Uuid>,
    pub unit_cost: Option<String>,
    pub unit_sale_price: Option<String>,
    pub currency: Option<String>,
    pub new_asset_status: Option<AssetStatus>,
}

impl From<EnqueueMovementInput> for EnqueueExtendedMovementInput {
    fn from(base: EnqueueMovementInput) -> Self {
        Self {
            base,
            target_location_id: None,
            batch_code: None,
            expires_at: None,
            rfid_tag_id: None,
            unit_cost: None,
            unit_sale_price: None,
            currency: None,
            new_asset_status: None,
        }
    }
}

/// Confirmation returned when a local stock movement is atomically queued.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnqueuedMovement {
    pub operation_id: Uuid,
    pub folded_qty_after: u32,
    pub occurred_at: String,
}

/// Optional optimistic intent attached to a generic outbox operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewLocalIntent {
    pub entity_type: String,
    pub entity_id: String,
    pub intent_kind: String,
    pub delta_json: String,
}

/// Input parameters to enqueue an arbitrary `sync_outbox` operation with optional dependencies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnqueueOutboxInput {
    pub action: String,
    pub entity_type: String,
    pub entity_id: String,
    pub payload_json: String,
    pub depends_on: Vec<Uuid>,
    pub intent: Option<NewLocalIntent>,
}

/// Persisted row from `sync_outbox`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboxRecord {
    pub operation_id: Uuid,
    pub action: String,
    pub entity_type: String,
    pub entity_id: String,
    pub payload_json: String,
    pub depends_on: Vec<Uuid>,
    pub status: OutboxStatus,
    pub error_code: Option<ApiErrorCode>,
    pub error_message: Option<String>,
    pub attempts: i64,
    pub created_at: String,
    pub updated_at: String,
}

/// Counts of interrupted in-flight rows restored on startup by `recover_in_flight_sync_queues`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RecoveredQueues {
    pub outbox_requeued: usize,
    pub media_requeued: usize,
}

/// Outbox entry claimed in `sending` state for dispatch via `POST /v1/sync/operations`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimedOutboxOperation {
    pub record: OutboxRecord,
    pub occurred_at: String,
}

/// Policy controlling child outbox operations whose `depends_on` references a discarded conflict.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DiscardDependentsPolicy {
    /// Reject discarding if any outbox entry references the target `operation_id` in `depends_on`.
    #[default]
    BlockIfDependentsExist,
    /// Atomically discard the parent conflict and every transitive dependent child operation.
    CascadeAtomic,
}

/// Summary returned after atomically discarding a conflict/rejected outbox operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscardedConflictReport {
    pub operation_id: Uuid,
    pub cascaded_operation_ids: Vec<Uuid>,
}

impl Storage {
    /// Atomically enqueues a stock movement in `sync_outbox` and `local_intents` inside `BEGIN IMMEDIATE`.
    ///
    /// Never mutates `*_view` tables; rejects movements lacking `inventory_use`/`inventory_manage`
    /// or movements that would make the folded `(workspace_id, item_id, location_id)` balance `< 0`.
    ///
    /// Sources:
    /// - https://docs.rs/rusqlite/0.44.0/rusqlite/struct.Connection.html#method.transaction_with_behavior
    /// - https://docs.rs/rusqlite/0.44.0/rusqlite/enum.TransactionBehavior.html
    pub fn enqueue_stock_movement(
        &mut self,
        input: EnqueueMovementInput,
    ) -> StorageResult<EnqueuedMovement> {
        self.enqueue_extended_movement(input.into())
    }

    /// Atomically enqueues a full `RecordMovement` operation (`transfer_out`, batch intake with
    /// `batch_code` + `expires_at`, `asset_status_change`, etc.) inside `BEGIN IMMEDIATE`, auto-chaining
    /// any pending offline `CreateItem` / `CreateLocation` operations into `depends_on_json`.
    pub fn enqueue_extended_movement(
        &mut self,
        input: EnqueueExtendedMovementInput,
    ) -> StorageResult<EnqueuedMovement> {
        let base = input.base;
        let payload = RecordMovementPayload {
            item_id: base.item_id,
            location_id: base.location_id,
            target_location_id: input.target_location_id,
            movement_kind: base.movement_kind,
            capture_method: base.capture_method,
            qty_delta: base.qty_delta,
            batch_id: base.batch_id,
            batch_code: input
                .batch_code
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            expires_at: input.expires_at,
            rfid_tag_id: input.rfid_tag_id,
            unit_cost: input
                .unit_cost
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            unit_sale_price: input
                .unit_sale_price
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            currency: input
                .currency
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            new_asset_status: input.new_asset_status,
            reason: base.reason,
        };
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut depends_on = base.depends_on;
        let (folded_qty_after, intent_delta, auto_deps) =
            validate_and_compute_movement_delta(&tx, base.workspace_id, &payload)?;
        for dep in auto_deps {
            push_unique_dep(&mut depends_on, dep)?;
        }
        validate_depends_on(&tx, &depends_on)?;

        let operation_id = Uuid::now_v7();
        let now = now_rfc3339_utc();

        let payload_json = serde_json::to_string(&payload)?;
        let depends_on_json = serde_json::to_string(&depends_on)?;
        let delta_json = serde_json::to_string(&intent_delta)?;

        let status_sql = enum_to_sql(&OutboxStatus::Pending)?;
        let item_id_str = base.item_id.to_string();

        tx.execute(
            "INSERT INTO sync_outbox (
                operation_id, action, entity_type, entity_id, payload_json,
                depends_on_json, status, error_code, error_message, attempts,
                created_at, updated_at
            ) VALUES (?1, 'RecordMovement', 'stock_balance', ?2, ?3, ?4, ?5, NULL, NULL, 0, ?6, ?7)",
            params![
                operation_id.to_string(),
                item_id_str,
                payload_json,
                depends_on_json,
                status_sql,
                now,
                now,
            ],
        )?;

        tx.execute(
            "INSERT INTO local_intents (
                operation_id, entity_type, entity_id, intent_kind, delta_json, active, occurred_at
            ) VALUES (?1, 'stock_balance', ?2, 'stock_delta', ?3, 1, ?4)",
            params![operation_id.to_string(), item_id_str, delta_json, now],
        )?;

        tx.commit()?;

        Ok(EnqueuedMovement {
            operation_id,
            folded_qty_after,
            occurred_at: now,
        })
    }

    /// Atomically enqueues a generic outbox operation (and optional local intent) inside `BEGIN IMMEDIATE`.
    pub fn enqueue_outbox_operation(
        &mut self,
        input: EnqueueOutboxInput,
    ) -> StorageResult<OutboxRecord> {
        if input.action.trim().is_empty()
            || input.entity_type.trim().is_empty()
            || input.entity_id.trim().is_empty()
        {
            return Err(StorageError::InvalidInput {
                message: "action, entity_type, and entity_id must be non-empty".to_string(),
            });
        }
        serde_json::from_str::<serde_json::Value>(&input.payload_json)?;
        if let Some(intent) = &input.intent {
            if intent.entity_type.trim().is_empty()
                || intent.entity_id.trim().is_empty()
                || intent.intent_kind.trim().is_empty()
            {
                return Err(StorageError::InvalidInput {
                    message: "local intent metadata fields must be non-empty".to_string(),
                });
            }
            if intent.intent_kind == "stock_delta" {
                let parsed: StockDeltaIntent = serde_json::from_str(&intent.delta_json)?;
                if intent.entity_type != "stock_balance" {
                    return Err(StorageError::InvalidInput {
                        message: format!(
                            "stock_delta intent requires entity_type 'stock_balance', got '{}'",
                            intent.entity_type
                        ),
                    });
                }
                let expected_entity_id = parsed.item_id.to_string();
                if intent.entity_id != expected_entity_id {
                    return Err(StorageError::InvalidInput {
                        message: format!(
                            "stock_delta intent entity_id '{}' must match item_id '{}'",
                            intent.entity_id, expected_entity_id
                        ),
                    });
                }
                validate_movement_delta_sign(parsed.movement_kind, parsed.qty_delta)?;
            } else {
                serde_json::from_str::<serde_json::Value>(&intent.delta_json)?;
            }
        }

        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        validate_depends_on(&tx, &input.depends_on)?;

        let operation_id = Uuid::now_v7();
        let now = now_rfc3339_utc();
        let depends_on_json = serde_json::to_string(&input.depends_on)?;
        let status_sql = enum_to_sql(&OutboxStatus::Pending)?;

        tx.execute(
            "INSERT INTO sync_outbox (
                operation_id, action, entity_type, entity_id, payload_json,
                depends_on_json, status, error_code, error_message, attempts,
                created_at, updated_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL, NULL, 0, ?8, ?9)",
            params![
                operation_id.to_string(),
                input.action,
                input.entity_type,
                input.entity_id,
                input.payload_json,
                depends_on_json,
                status_sql,
                now,
                now,
            ],
        )?;

        if let Some(intent) = input.intent {
            tx.execute(
                "INSERT INTO local_intents (
                    operation_id, entity_type, entity_id, intent_kind, delta_json, active, occurred_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, 1, ?6)",
                params![
                    operation_id.to_string(),
                    intent.entity_type,
                    intent.entity_id,
                    intent.intent_kind,
                    intent.delta_json,
                    now,
                ],
            )?;
        }

        tx.commit()?;

        Ok(OutboxRecord {
            operation_id,
            action: input.action,
            entity_type: input.entity_type,
            entity_id: input.entity_id,
            payload_json: input.payload_json,
            depends_on: input.depends_on,
            status: OutboxStatus::Pending,
            error_code: None,
            error_message: None,
            attempts: 0,
            created_at: now.clone(),
            updated_at: now,
        })
    }

    /// Lists queued outbox operations waiting for sync (`pending` or `sending`) in FIFO order.
    pub fn list_outbox_pending(&self) -> StorageResult<Vec<OutboxRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT operation_id, action, entity_type, entity_id, payload_json,
                    depends_on_json, status, error_code, error_message, attempts,
                    created_at, updated_at
             FROM sync_outbox
             WHERE status IN ('pending', 'sending')
             ORDER BY created_at ASC, operation_id ASC",
        )?;
        let rows = stmt.query_map([], map_outbox_row)?;
        let mut records = Vec::new();
        for row in rows {
            records.push(row??);
        }
        Ok(records)
    }

    /// Restores `sending` outbox rows to `pending` and `uploading` media rows to `local_pending`
    /// inside `BEGIN IMMEDIATE` so crash/restart recovery never strands operations.
    pub fn recover_in_flight_sync_queues(&mut self) -> StorageResult<RecoveredQueues> {
        let now = now_rfc3339_utc();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let outbox_requeued = tx.execute(
            "UPDATE sync_outbox
             SET status = 'pending', updated_at = ?1
             WHERE status = 'sending'",
            params![now],
        )?;
        let media_requeued = tx.execute(
            "UPDATE media_cache_queue
             SET upload_status = 'local_pending', updated_at = ?1
             WHERE upload_status = 'uploading'",
            params![now],
        )?;
        tx.commit()?;
        Ok(RecoveredQueues {
            outbox_requeued,
            media_requeued,
        })
    }

    /// Claims up to `limit` FIFO `pending` outbox entries whose `depends_on_json` entries are all
    /// resolved (no dependency still in `sync_outbox` and every media dependency `confirmed`),
    /// transitioning them atomically to `sending` inside `BEGIN IMMEDIATE`.
    ///
    /// Note: scans `pending` rows and runs per-dependency lookups inside the transaction; designed
    /// for typical offline queues (< 1,000 rows). Upgrade path if bursts exceed thousands of rows:
    /// index `depends_on` edges in a dedicated junction table.
    pub fn claim_ready_outbox_batch(
        &mut self,
        limit: usize,
    ) -> StorageResult<Vec<ClaimedOutboxOperation>> {
        if limit == 0 {
            return Ok(Vec::new());
        }

        let now = now_rfc3339_utc();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let candidates = {
            let mut stmt = tx.prepare(
                "SELECT operation_id, action, entity_type, entity_id, payload_json,
                        depends_on_json, status, error_code, error_message, attempts,
                        created_at, updated_at
                 FROM sync_outbox
                 WHERE status = 'pending'
                 ORDER BY created_at ASC, operation_id ASC",
            )?;
            let rows = stmt.query_map([], map_outbox_row)?;
            let mut collected = Vec::new();
            for row in rows {
                collected.push(row??);
            }
            collected
        };

        let mut claimed = Vec::new();
        for mut record in candidates {
            if claimed.len() >= limit {
                break;
            }
            if has_unresolved_dependencies(&tx, &record.depends_on)? {
                continue;
            }

            let op_str = record.operation_id.to_string();
            tx.execute(
                "UPDATE sync_outbox
                 SET status = 'sending', updated_at = ?2
                 WHERE operation_id = ?1 AND status = 'pending'",
                params![op_str, now],
            )?;
            let occurred_at = tx
                .query_row(
                    "SELECT occurred_at FROM local_intents WHERE operation_id = ?1",
                    params![op_str],
                    |row| row.get::<_, String>(0),
                )
                .optional()?
                .unwrap_or_else(|| record.created_at.clone());

            record.status = OutboxStatus::Sending;
            record.updated_at = now.clone();
            claimed.push(ClaimedOutboxOperation {
                record,
                occurred_at,
            });
        }

        tx.commit()?;
        Ok(claimed)
    }

    /// Returns `sending` outbox rows back to `pending` after transient network/5xx failure,
    /// preserving `local_intents.active = 1`.
    pub fn release_sending_outbox_batch(
        &mut self,
        operation_ids: &[Uuid],
        increment_attempts: bool,
    ) -> StorageResult<usize> {
        if operation_ids.is_empty() {
            return Ok(0);
        }

        let now = now_rfc3339_utc();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let sql = if increment_attempts {
            "UPDATE sync_outbox
             SET status = 'pending', attempts = attempts + 1, updated_at = ?2
             WHERE operation_id = ?1 AND status = 'sending'"
        } else {
            "UPDATE sync_outbox
             SET status = 'pending', updated_at = ?2
             WHERE operation_id = ?1 AND status = 'sending'"
        };

        let mut released = 0usize;
        for op_id in operation_ids {
            released += tx.execute(sql, params![op_id.to_string(), now])?;
        }
        tx.commit()?;
        Ok(released)
    }

    /// Reads a single `sync_outbox` record by `operation_id`.
    pub fn get_outbox_entry(&self, operation_id: Uuid) -> StorageResult<Option<OutboxRecord>> {
        get_outbox_entry_conn(&self.conn, operation_id)
    }

    /// Lists all `sync_outbox` `operation_id`s whose `depends_on_json` directly references
    /// `parent_operation_id`.
    pub fn list_dependent_outbox_ids(&self, parent_operation_id: Uuid) -> StorageResult<Vec<Uuid>> {
        list_direct_dependents_conn(&self.conn, parent_operation_id)
    }

    /// Validates that `operation_id` is in `conflict`/`rejected`, optional `override_payload_json`
    /// parses cleanly, and any `RecordMovement` delta satisfies current server stock and RBAC.
    pub fn validate_conflict_retry_preconditions(
        &self,
        workspace_id: Uuid,
        operation_id: Uuid,
        override_payload_json: Option<&str>,
    ) -> StorageResult<OutboxRecord> {
        check_bound_workspace_in_tx(&self.conn, workspace_id)?;
        let (record, _, _) =
            validate_retry_state(&self.conn, workspace_id, operation_id, override_payload_json)?;
        Ok(record)
    }

    /// Replaces a `conflict`/`rejected` operation with a fresh `replacement_operation_id` (UUIDv7)
    /// inside `BEGIN IMMEDIATE`, re-activating `local_intents`, re-wiring any child `depends_on_json`
    /// edges, and deleting the old rejected row so stale `sync_operation_receipts` never replay.
    pub fn replace_conflict_for_retry(
        &mut self,
        workspace_id: Uuid,
        old_operation_id: Uuid,
        replacement_operation_id: Uuid,
        override_payload_json: Option<&str>,
    ) -> StorageResult<OutboxRecord> {
        if replacement_operation_id.get_version_num() != 7 {
            return Err(StorageError::InvalidInput {
                message: format!(
                    "replacement operation_id {replacement_operation_id} must be UUIDv7"
                ),
            });
        }
        if replacement_operation_id == old_operation_id {
            return Err(StorageError::InvalidInput {
                message: "conflict retry must issue a fresh replacement operation_id".to_string(),
            });
        }

        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        check_bound_workspace_in_tx(&tx, workspace_id)?;

        let (old_record, effective_payload_json, stock_intent) =
            validate_retry_state(&tx, workspace_id, old_operation_id, override_payload_json)?;

        let existing_intent: Option<(String, String, String, String)> = tx
            .query_row(
                "SELECT entity_type, entity_id, intent_kind, delta_json
                 FROM local_intents
                 WHERE operation_id = ?1",
                params![old_operation_id.to_string()],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()?;

        let now = now_rfc3339_utc();
        let depends_on_json = serde_json::to_string(&old_record.depends_on)?;
        let pending_sql = enum_to_sql(&OutboxStatus::Pending)?;

        // Rewire any child outbox rows referencing `old_operation_id` before deleting it.
        let dependent_rows = load_all_outbox_rows(&tx)?;
        for mut dep_row in dependent_rows {
            if dep_row.operation_id == old_operation_id {
                continue;
            }
            let mut changed = false;
            for dep in &mut dep_row.depends_on {
                if *dep == old_operation_id {
                    *dep = replacement_operation_id;
                    changed = true;
                }
            }
            if changed {
                let updated_deps = serde_json::to_string(&dep_row.depends_on)?;
                tx.execute(
                    "UPDATE sync_outbox SET depends_on_json = ?2, updated_at = ?3 WHERE operation_id = ?1",
                    params![dep_row.operation_id.to_string(), updated_deps, now],
                )?;
            }
        }

        // Remove old failed operation (`ON DELETE CASCADE` removes old inactive `local_intents`),
        // then insert the fresh UUIDv7 replacement as `pending` (`attempts = 0`).
        tx.execute(
            "DELETE FROM sync_outbox WHERE operation_id = ?1",
            params![old_operation_id.to_string()],
        )?;
        tx.execute(
            "INSERT INTO sync_outbox (
                operation_id, action, entity_type, entity_id, payload_json,
                depends_on_json, status, error_code, error_message, attempts,
                created_at, updated_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL, NULL, 0, ?8, ?9)",
            params![
                replacement_operation_id.to_string(),
                old_record.action,
                old_record.entity_type,
                old_record.entity_id,
                effective_payload_json,
                depends_on_json,
                pending_sql,
                now,
                now,
            ],
        )?;

        if let Some(intent) = stock_intent {
            let delta_json = serde_json::to_string(&intent)?;
            tx.execute(
                "INSERT INTO local_intents (
                    operation_id, entity_type, entity_id, intent_kind, delta_json, active, occurred_at
                ) VALUES (?1, 'stock_balance', ?2, 'stock_delta', ?3, 1, ?4)",
                params![
                    replacement_operation_id.to_string(),
                    intent.item_id.to_string(),
                    delta_json,
                    now
                ],
            )?;
        } else if let Some((entity_type, entity_id, intent_kind, delta_json)) = existing_intent {
            if intent_kind == "stock_delta" {
                return Err(StorageError::InvalidInput {
                    message: format!(
                        "cannot reactivate stock_delta intent on non-RecordMovement action '{}'",
                        old_record.action
                    ),
                });
            }
            tx.execute(
                "INSERT INTO local_intents (
                    operation_id, entity_type, entity_id, intent_kind, delta_json, active, occurred_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, 1, ?6)",
                params![
                    replacement_operation_id.to_string(),
                    entity_type,
                    entity_id,
                    intent_kind,
                    delta_json,
                    now
                ],
            )?;
        }

        tx.commit()?;
        Ok(OutboxRecord {
            operation_id: replacement_operation_id,
            action: old_record.action,
            entity_type: old_record.entity_type,
            entity_id: old_record.entity_id,
            payload_json: effective_payload_json,
            depends_on: old_record.depends_on,
            status: OutboxStatus::Pending,
            error_code: None,
            error_message: None,
            attempts: 0,
            created_at: now.clone(),
            updated_at: now,
        })
    }

    /// Validates whether `operation_id` (`conflict`/`rejected`) can be discarded under `policy`,
    /// returning all transitive dependent `operation_id`s when `CascadeAtomic` is allowed.
    pub fn validate_conflict_discard_preconditions(
        &self,
        workspace_id: Uuid,
        operation_id: Uuid,
        policy: DiscardDependentsPolicy,
    ) -> StorageResult<Vec<Uuid>> {
        check_bound_workspace_in_tx(&self.conn, workspace_id)?;
        compute_discard_targets(&self.conn, operation_id, policy)
    }

    /// Atomically discards a `conflict`/`rejected` outbox entry (and any transitive dependents if
    /// `policy == DiscardDependentsPolicy::CascadeAtomic`) inside `BEGIN IMMEDIATE`, leaving all
    /// accepted `*_view` tables untouched.
    pub fn discard_conflict_operation(
        &mut self,
        workspace_id: Uuid,
        operation_id: Uuid,
        policy: DiscardDependentsPolicy,
    ) -> StorageResult<DiscardedConflictReport> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        check_bound_workspace_in_tx(&tx, workspace_id)?;
        let cascaded_operation_ids = compute_discard_targets(&tx, operation_id, policy)?;

        for child_id in &cascaded_operation_ids {
            tx.execute(
                "DELETE FROM sync_outbox WHERE operation_id = ?1",
                params![child_id.to_string()],
            )?;
        }
        tx.execute(
            "DELETE FROM sync_outbox WHERE operation_id = ?1",
            params![operation_id.to_string()],
        )?;
        tx.commit()?;

        Ok(DiscardedConflictReport {
            operation_id,
            cascaded_operation_ids,
        })
    }
}

fn validate_and_compute_movement_delta(
    conn: &Connection,
    workspace_id: Uuid,
    payload: &RecordMovementPayload,
) -> StorageResult<(u32, StockDeltaIntent, Vec<Uuid>)> {
    validate_movement_delta_sign(payload.movement_kind, payload.qty_delta)?;

    if let Some(reason) = &payload.reason
        && reason.trim().is_empty()
    {
        return Err(StorageError::InvalidInput {
            message: "reason cannot be blank when provided".to_string(),
        });
    }

    let perms = load_workspace_permissions(conn, workspace_id)?;
    check_movement_permission(payload.movement_kind, perms)?;

    let mut auto_deps = Vec::new();
    let (item_kind, item_dep) = resolve_active_item_with_op(conn, workspace_id, payload.item_id)?;
    if let Some(op) = item_dep {
        auto_deps.push(op);
    }
    if let Some(op) =
        resolve_active_entity_with_op(conn, "locations_view", workspace_id, payload.location_id)?
    {
        auto_deps.push(op);
    }

    if payload.movement_kind == MovementKind::AssetStatusChange {
        if item_kind != ItemKind::ReusableAsset {
            return Err(StorageError::InvalidInput {
                message: "asset_status_change is only valid for reusable_asset items".to_string(),
            });
        }
        if payload.new_asset_status.is_none() {
            return Err(StorageError::InvalidInput {
                message: "asset_status_change requires new_asset_status".to_string(),
            });
        }
    }

    if payload.movement_kind == MovementKind::TransferOut {
        let Some(target_loc) = payload.target_location_id else {
            return Err(StorageError::InvalidInput {
                message: "transfer_out requires target_location_id".to_string(),
            });
        };
        if target_loc == payload.location_id {
            return Err(StorageError::InvalidInput {
                message: "transfer_out target_location_id must differ from location_id".to_string(),
            });
        }
        if let Some(op) =
            resolve_active_entity_with_op(conn, "locations_view", workspace_id, target_loc)?
        {
            auto_deps.push(op);
        }

        let transfer_qty = i64::from(payload.qty_delta).checked_neg().ok_or(
            StorageError::QuantityOverflow {
                item_id: payload.item_id,
                location_id: target_loc,
                resulting_qty: i64::MAX,
            },
        )?;
        let (dst_accepted, dst_pending, _) =
            read_folded_balance_parts(conn, workspace_id, payload.item_id, target_loc)?;
        let dst_resulting = i64::from(dst_accepted)
            .checked_add(dst_pending)
            .and_then(|v| v.checked_add(transfer_qty))
            .ok_or(StorageError::QuantityOverflow {
                item_id: payload.item_id,
                location_id: target_loc,
                resulting_qty: i64::MAX,
            })?;
        if dst_resulting > i64::from(MAX_BASE_QTY) {
            return Err(StorageError::QuantityOverflow {
                item_id: payload.item_id,
                location_id: target_loc,
                resulting_qty: dst_resulting,
            });
        }
    } else if payload.target_location_id.is_some() {
        return Err(StorageError::InvalidInput {
            message: "target_location_id is only allowed on transfer_out movements".to_string(),
        });
    }

    if item_kind == ItemKind::ExpirableConsumable
        && matches!(
            payload.movement_kind,
            MovementKind::PurchaseIn | MovementKind::ReturnIn
        )
        && payload.batch_id.is_none()
    {
        let valid_code = payload
            .batch_code
            .as_deref()
            .map(str::trim)
            .is_some_and(|c| !c.is_empty() && c.chars().count() <= 64);
        if !valid_code || payload.expires_at.is_none() {
            return Err(StorageError::BatchRequiredForPositiveAdjustment {
                item_id: payload.item_id,
                location_id: payload.location_id,
            });
        }
    }

    if let Some(batch_id) = payload.batch_id {
        validate_batch_target(
            conn,
            workspace_id,
            payload.item_id,
            item_kind,
            payload.location_id,
            batch_id,
            payload.qty_delta,
        )?;
    }

    // Compute from the unclamped sum (`accepted_qty + pending_delta`) so a new +delta
    // accurately reconciles any temporarily negative pending sum instead of double-counting.
    let (accepted_qty, pending_delta, _folded_qty) =
        read_folded_balance_parts(conn, workspace_id, payload.item_id, payload.location_id)?;
    let current_unclamped = i64::from(accepted_qty).checked_add(pending_delta).ok_or(
        StorageError::QuantityOverflow {
            item_id: payload.item_id,
            location_id: payload.location_id,
            resulting_qty: i64::MAX,
        },
    )?;
    let resulting = current_unclamped
        .checked_add(i64::from(payload.qty_delta))
        .ok_or(StorageError::QuantityOverflow {
            item_id: payload.item_id,
            location_id: payload.location_id,
            resulting_qty: i64::MAX,
        })?;
    if resulting < 0 {
        return Err(StorageError::InsufficientStock {
            item_id: payload.item_id,
            location_id: payload.location_id,
            available_qty: current_unclamped.max(0),
            requested_delta: payload.qty_delta,
        });
    }
    if resulting > i64::from(MAX_BASE_QTY) {
        return Err(StorageError::QuantityOverflow {
            item_id: payload.item_id,
            location_id: payload.location_id,
            resulting_qty: resulting,
        });
    }
    let folded_qty_after = u32::try_from(resulting).map_err(|_| StorageError::QuantityOverflow {
        item_id: payload.item_id,
        location_id: payload.location_id,
        resulting_qty: resulting,
    })?;

    Ok((
        folded_qty_after,
        StockDeltaIntent {
            workspace_id,
            item_id: payload.item_id,
            location_id: payload.location_id,
            target_location_id: payload.target_location_id,
            movement_kind: payload.movement_kind,
            capture_method: payload.capture_method,
            qty_delta: payload.qty_delta,
            batch_id: payload.batch_id,
            batch_code: payload.batch_code.clone(),
            expires_at: payload.expires_at,
            new_asset_status: payload.new_asset_status,
        },
        auto_deps,
    ))
}

fn get_outbox_entry_conn(conn: &Connection, operation_id: Uuid) -> StorageResult<Option<OutboxRecord>> {
    conn.query_row(
        "SELECT operation_id, action, entity_type, entity_id, payload_json,
                depends_on_json, status, error_code, error_message, attempts,
                created_at, updated_at
         FROM sync_outbox
         WHERE operation_id = ?1",
        params![operation_id.to_string()],
        map_outbox_row,
    )
    .optional()
    .map_err(StorageError::from)
    .and_then(|opt| opt.transpose())
}

fn load_all_outbox_rows(conn: &Connection) -> StorageResult<Vec<OutboxRecord>> {
    let mut stmt = conn.prepare(
        "SELECT operation_id, action, entity_type, entity_id, payload_json,
                depends_on_json, status, error_code, error_message, attempts,
                created_at, updated_at
         FROM sync_outbox
         ORDER BY created_at ASC, operation_id ASC",
    )?;
    let rows = stmt.query_map([], map_outbox_row)?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row??);
    }
    Ok(out)
}

fn list_direct_dependents_conn(conn: &Connection, parent_operation_id: Uuid) -> StorageResult<Vec<Uuid>> {
    let rows = load_all_outbox_rows(conn)?;
    Ok(rows
        .into_iter()
        .filter(|row| {
            row.operation_id != parent_operation_id && row.depends_on.contains(&parent_operation_id)
        })
        .map(|row| row.operation_id)
        .collect())
}

fn validate_retry_state(
    conn: &Connection,
    workspace_id: Uuid,
    operation_id: Uuid,
    override_payload_json: Option<&str>,
) -> StorageResult<(OutboxRecord, String, Option<StockDeltaIntent>)> {
    let Some(record) = get_outbox_entry_conn(conn, operation_id)? else {
        return Err(StorageError::NotFound {
            entity: "sync_outbox",
            id: operation_id.to_string(),
        });
    };
    if !matches!(record.status, OutboxStatus::Conflict | OutboxStatus::Rejected) {
        return Err(StorageError::InvalidInput {
            message: format!(
                "only conflict/rejected outbox operations can be retried, got {:?} for {operation_id}",
                record.status
            ),
        });
    }

    let effective_payload_json = if let Some(override_raw) = override_payload_json {
        serde_json::from_str::<serde_json::Value>(override_raw)?;
        override_raw.to_string()
    } else {
        record.payload_json.clone()
    };

    let stock_intent = if record.action == "RecordMovement" {
        let payload: RecordMovementPayload = serde_json::from_str(&effective_payload_json)?;
        if payload.item_id.to_string() != record.entity_id {
            return Err(StorageError::InvalidInput {
                message: format!(
                    "cannot change RecordMovement item_id from '{}' to '{}' during conflict retry; discard and enqueue a new movement",
                    record.entity_id, payload.item_id
                ),
            });
        }
        let (_folded_qty, intent, _) =
            validate_and_compute_movement_delta(conn, workspace_id, &payload)?;
        Some(intent)
    } else {
        None
    };

    Ok((record, effective_payload_json, stock_intent))
}

fn compute_discard_targets(
    conn: &Connection,
    operation_id: Uuid,
    policy: DiscardDependentsPolicy,
) -> StorageResult<Vec<Uuid>> {
    let Some(record) = get_outbox_entry_conn(conn, operation_id)? else {
        return Err(StorageError::NotFound {
            entity: "sync_outbox",
            id: operation_id.to_string(),
        });
    };
    if !matches!(record.status, OutboxStatus::Conflict | OutboxStatus::Rejected) {
        return Err(StorageError::InvalidInput {
            message: format!(
                "only conflict/rejected outbox operations can be discarded, got {:?} for {operation_id}",
                record.status
            ),
        });
    }

    let all_rows = load_all_outbox_rows(conn)?;
    let mut visited = HashSet::new();
    visited.insert(operation_id);
    let mut queue = VecDeque::new();
    queue.push_back(operation_id);
    let mut dependents = Vec::new();

    while let Some(parent) = queue.pop_front() {
        for row in &all_rows {
            if row.depends_on.contains(&parent) && visited.insert(row.operation_id) {
                if row.status == OutboxStatus::Sending {
                    return Err(StorageError::InvalidInput {
                        message: format!(
                            "cannot discard conflict {operation_id} while dependent outbox operation {} is in-flight (sending)",
                            row.operation_id
                        ),
                    });
                }
                dependents.push(row.operation_id);
                queue.push_back(row.operation_id);
            }
        }
    }

    if policy == DiscardDependentsPolicy::BlockIfDependentsExist && !dependents.is_empty() {
        let ids_joined = dependents
            .iter()
            .map(Uuid::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        return Err(StorageError::InvalidInput {
            message: format!(
                "cannot discard conflict {operation_id} while dependent outbox operations reference it: {ids_joined}"
            ),
        });
    }

    Ok(dependents)
}

fn has_unresolved_dependencies(conn: &Connection, depends_on: &[Uuid]) -> StorageResult<bool> {
    for dep in depends_on {
        let dep_str = dep.to_string();
        let outbox_present: Option<i64> = conn
            .query_row(
                "SELECT 1 FROM sync_outbox WHERE operation_id = ?1",
                params![dep_str],
                |row| row.get(0),
            )
            .optional()?;
        if outbox_present.is_some() {
            return Ok(true);
        }

        let media_status: Option<String> = conn
            .query_row(
                "SELECT upload_status FROM media_cache_queue WHERE media_id = ?1",
                params![dep_str],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(status_raw) = media_status {
            let status: MediaUploadStatus =
                enum_from_sql("media_cache_queue.upload_status", &status_raw)?;
            if !matches!(
                status,
                MediaUploadStatus::Confirmed | MediaUploadStatus::CachedOnly
            ) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

pub(crate) fn map_outbox_row(row: &Row<'_>) -> rusqlite::Result<StorageResult<OutboxRecord>> {
    let op_raw: String = row.get(0)?;
    let action: String = row.get(1)?;
    let entity_type: String = row.get(2)?;
    let entity_id: String = row.get(3)?;
    let payload_json: String = row.get(4)?;
    let depends_on_raw: String = row.get(5)?;
    let status_raw: String = row.get(6)?;
    let error_code_raw: Option<String> = row.get(7)?;
    let error_message: Option<String> = row.get(8)?;
    let attempts: i64 = row.get(9)?;
    let created_at: String = row.get(10)?;
    let updated_at: String = row.get(11)?;

    Ok((|| {
        let operation_id = parse_uuid("sync_outbox.operation_id", &op_raw)?;
        let depends_on: Vec<Uuid> = serde_json::from_str(&depends_on_raw)?;
        let status = enum_from_sql("sync_outbox.status", &status_raw)?;
        let error_code = error_code_raw
            .as_deref()
            .map(|raw| enum_from_sql("sync_outbox.error_code", raw))
            .transpose()?;
        Ok(OutboxRecord {
            operation_id,
            action,
            entity_type,
            entity_id,
            payload_json,
            depends_on,
            status,
            error_code,
            error_message,
            attempts,
            created_at,
            updated_at,
        })
    })())
}

/// Computes the signed delta entries applied by `intent` across source (and optional destination)
/// locations so `read_folded_balance_parts` and `load_active_stock_deltas` share identical rules.
pub(crate) fn stock_intent_location_deltas(intent: &StockDeltaIntent) -> StorageResult<Vec<(Uuid, i64)>> {
    let mut entries = vec![(intent.location_id, i64::from(intent.qty_delta))];
    if intent.movement_kind == MovementKind::TransferOut
        && let Some(target_loc) = intent.target_location_id
        && target_loc != intent.location_id
    {
        let inflow = i64::from(intent.qty_delta).checked_neg().ok_or(
            StorageError::QuantityOverflow {
                item_id: intent.item_id,
                location_id: target_loc,
                resulting_qty: i64::MAX,
            },
        )?;
        entries.push((target_loc, inflow));
    }
    Ok(entries)
}

pub(crate) fn read_folded_balance_parts(
    conn: &Connection,
    workspace_id: Uuid,
    item_id: Uuid,
    location_id: Uuid,
) -> StorageResult<(u32, i64, u32)> {
    let accepted_i64: i64 = conn
        .query_row(
            "SELECT qty_on_hand
             FROM stock_balances_view
             WHERE workspace_id = ?1 AND item_id = ?2 AND location_id = ?3",
            params![
                workspace_id.to_string(),
                item_id.to_string(),
                location_id.to_string()
            ],
            |row| row.get(0),
        )
        .optional()?
        .unwrap_or(0);

    let accepted_qty = parse_base_qty("stock_balances_view.qty_on_hand", accepted_i64)?;
    let intents = load_active_stock_intents_for_item(conn, item_id)?;

    let mut pending_delta: i64 = 0;
    for intent in intents {
        if intent.workspace_id != workspace_id {
            continue;
        }
        for (loc, delta) in stock_intent_location_deltas(&intent)? {
            if loc == location_id {
                pending_delta =
                    pending_delta
                        .checked_add(delta)
                        .ok_or(StorageError::InvalidStoredData {
                            context: "local_intents.qty_delta",
                            detail: "pending delta sum overflowed i64".to_string(),
                        })?;
            }
        }
    }
    for extra in load_extra_stock_deltas(conn, workspace_id)? {
        if extra.item_id == item_id && extra.location_id == location_id {
            pending_delta =
                pending_delta
                    .checked_add(extra.delta)
                    .ok_or(StorageError::InvalidStoredData {
                        context: "local_intents.qty_delta",
                        detail: "extra pending delta sum overflowed i64".to_string(),
                    })?;
        }
    }

    let folded_qty = fold_qty_u32(item_id, location_id, accepted_qty, pending_delta)?;
    Ok((accepted_qty, pending_delta, folded_qty))
}

fn load_active_stock_intents_for_item(
    conn: &Connection,
    item_id: Uuid,
) -> StorageResult<Vec<StockDeltaIntent>> {
    let mut stmt = conn.prepare(
        "SELECT delta_json
         FROM local_intents
         WHERE active = 1 AND intent_kind = 'stock_delta' AND entity_type = 'stock_balance' AND entity_id = ?1",
    )?;
    let rows = stmt.query_map(params![item_id.to_string()], |row| row.get::<_, String>(0))?;

    let mut intents = Vec::new();
    for row in rows {
        let delta_raw = row?;
        let intent: StockDeltaIntent =
            serde_json::from_str(&delta_raw).map_err(|err| StorageError::InvalidStoredData {
                context: "local_intents.delta_json",
                detail: err.to_string(),
            })?;
        intents.push(intent);
    }
    Ok(intents)
}

fn validate_movement_delta_sign(
    movement_kind: MovementKind,
    qty_delta: i32,
) -> StorageResult<()> {
    match movement_kind {
        MovementKind::PurchaseIn | MovementKind::TransferIn | MovementKind::ReturnIn => {
            if qty_delta <= 0 {
                return Err(StorageError::InvalidInput {
                    message: format!("{movement_kind:?} requires qty_delta > 0, got {qty_delta}"),
                });
            }
        }
        MovementKind::UsageOut
        | MovementKind::SaleOut
        | MovementKind::TransferOut
        | MovementKind::WasteExpired
        | MovementKind::WasteDamaged
        | MovementKind::Shrinkage => {
            if qty_delta >= 0 {
                return Err(StorageError::InvalidInput {
                    message: format!("{movement_kind:?} requires qty_delta < 0, got {qty_delta}"),
                });
            }
        }
        MovementKind::CycleCountAdjustment => {
            if qty_delta == 0 {
                return Err(StorageError::InvalidInput {
                    message: "cycle_count_adjustment requires non-zero qty_delta".to_string(),
                });
            }
        }
        MovementKind::AssetStatusChange => {
            if qty_delta != 0 {
                return Err(StorageError::InvalidInput {
                    message: format!("asset_status_change requires qty_delta == 0, got {qty_delta}"),
                });
            }
        }
    }
    Ok(())
}

fn validate_batch_target(
    conn: &Connection,
    workspace_id: Uuid,
    item_id: Uuid,
    item_kind: ItemKind,
    location_id: Uuid,
    batch_id: Uuid,
    qty_delta: i32,
) -> StorageResult<()> {
    if item_kind != ItemKind::ExpirableConsumable {
        return Err(StorageError::InvalidInput {
            message: format!("batch_id is only valid for expirable_consumable, got {item_kind:?}"),
        });
    }

    let row: Option<(String, i64)> = conn
        .query_row(
            "SELECT status, qty_remaining
             FROM batches_view
             WHERE workspace_id = ?1 AND id = ?2 AND item_id = ?3 AND location_id = ?4",
            params![
                workspace_id.to_string(),
                batch_id.to_string(),
                item_id.to_string(),
                location_id.to_string(),
            ],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;

    let Some((status_raw, qty_remaining)) = row else {
        return Err(StorageError::NotFound {
            entity: "batches_view",
            id: batch_id.to_string(),
        });
    };

    let mut status: BatchStatus = enum_from_sql("batches_view.status", &status_raw)?;
    for b_intent in load_active_batch_status_intents(conn)? {
        if b_intent.workspace_id == workspace_id && b_intent.batch_id == batch_id {
            status = b_intent.status;
        }
    }
    if status == BatchStatus::Quarantined {
        return Err(StorageError::InvalidInput {
            message: format!("quarantined batch {batch_id} cannot be used for stock movements"),
        });
    }
    if qty_delta < 0 && status == BatchStatus::Depleted {
        return Err(StorageError::InsufficientStock {
            item_id,
            location_id,
            available_qty: 0,
            requested_delta: qty_delta,
        });
    }

    // Fold active stock_delta intents targeting this batch so repeated offline deductions
    // cannot oversell the batch beyond its remaining quantity.
    let intents = load_active_stock_intents_for_item(conn, item_id)?;
    let mut batch_pending_delta: i64 = 0;
    for intent in intents {
        if intent.workspace_id == workspace_id
            && intent.location_id == location_id
            && intent.batch_id == Some(batch_id)
        {
            batch_pending_delta = batch_pending_delta
                .checked_add(i64::from(intent.qty_delta))
                .ok_or(StorageError::InvalidStoredData {
                    context: "local_intents.qty_delta",
                    detail: "batch pending delta overflowed i64".to_string(),
                })?;
        }
    }

    let current_batch_qty = qty_remaining.checked_add(batch_pending_delta).ok_or(
        StorageError::QuantityOverflow {
            item_id,
            location_id,
            resulting_qty: i64::MAX,
        },
    )?;
    let resulting_batch_qty = current_batch_qty.checked_add(i64::from(qty_delta)).ok_or(
        StorageError::QuantityOverflow {
            item_id,
            location_id,
            resulting_qty: i64::MAX,
        },
    )?;

    if resulting_batch_qty < 0 {
        return Err(StorageError::InsufficientStock {
            item_id,
            location_id,
            available_qty: current_batch_qty.max(0),
            requested_delta: qty_delta,
        });
    }
    if resulting_batch_qty > i64::from(MAX_BASE_QTY) {
        return Err(StorageError::QuantityOverflow {
            item_id,
            location_id,
            resulting_qty: resulting_batch_qty,
        });
    }
    Ok(())
}

fn check_movement_permission(
    movement_kind: MovementKind,
    perms: WorkspacePermissions,
) -> StorageResult<()> {
    let (allowed, permission_name) = match movement_kind {
        MovementKind::PurchaseIn
        | MovementKind::UsageOut
        | MovementKind::SaleOut
        | MovementKind::TransferOut
        | MovementKind::TransferIn
        | MovementKind::ReturnIn => (perms.can_use(), "inventory_use"),
        MovementKind::CycleCountAdjustment
        | MovementKind::WasteExpired
        | MovementKind::WasteDamaged
        | MovementKind::Shrinkage
        | MovementKind::AssetStatusChange => (perms.can_manage(), "inventory_manage"),
    };

    if !allowed {
        return Err(StorageError::ForbiddenPermission {
            permission: permission_name,
        });
    }
    Ok(())
}

pub(crate) fn validate_depends_on(conn: &Connection, depends_on: &[Uuid]) -> StorageResult<()> {
    if depends_on.len() > MAX_OUTBOX_DEPENDS_ON {
        return Err(StorageError::InvalidInput {
            message: format!(
                "depends_on supports at most {MAX_OUTBOX_DEPENDS_ON} entries, got {}",
                depends_on.len()
            ),
        });
    }

    let mut seen = HashSet::with_capacity(depends_on.len());
    for dep in depends_on {
        if !seen.insert(*dep) {
            return Err(StorageError::InvalidInput {
                message: format!("duplicate dependency UUID {dep}"),
            });
        }
        let dep_str = dep.to_string();
        let outbox_status: Option<String> = conn
            .query_row(
                "SELECT status FROM sync_outbox WHERE operation_id = ?1",
                params![dep_str],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(status_raw) = outbox_status {
            let status: OutboxStatus = enum_from_sql("sync_outbox.status", &status_raw)?;
            if matches!(status, OutboxStatus::Conflict | OutboxStatus::Rejected) {
                return Err(StorageError::InvalidInput {
                    message: format!("cannot depend on {status:?} outbox operation {dep}"),
                });
            }
            continue;
        }

        let media_status: Option<String> = conn
            .query_row(
                "SELECT upload_status FROM media_cache_queue WHERE media_id = ?1",
                params![dep_str],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(status_raw) = media_status {
            let status: MediaUploadStatus =
                enum_from_sql("media_cache_queue.upload_status", &status_raw)?;
            if status == MediaUploadStatus::Failed {
                return Err(StorageError::InvalidInput {
                    message: format!("cannot depend on failed media {dep}"),
                });
            }
            continue;
        }

        return Err(StorageError::NotFound {
            entity: "sync_outbox or media_cache_queue dependency",
            id: dep_str,
        });
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media_queue::{MediaPurpose, OfflineMediaInput};

    fn seed_baseline_views(
        storage: &mut Storage,
        workspace_id: Uuid,
        item_id: Uuid,
        location_id: Uuid,
        permissions: WorkspacePermissions,
        qty_on_hand: i64,
    ) {
        let conn = &mut storage.conn;
        let perms_json = serde_json::to_string(&permissions).unwrap();
        conn.execute(
            "INSERT INTO workspace_context_view (
                workspace_id, name, time_zone, default_currency, role, permissions_json, updated_at
            ) VALUES (?1, 'Almacen Central', 'America/Caracas', 'USD', 'member', ?2, '2026-12-18T00:00:00Z')",
            params![workspace_id.to_string(), perms_json],
        )
        .unwrap();

        conn.execute(
            "INSERT INTO locations_view (
                id, workspace_id, parent_id, name, code, location_type, location_role,
                qr_token, status, version, updated_at
            ) VALUES (?1, ?2, NULL, 'Pasillo A', 'PAS-A', 'aisle', 'pick_face', 'qr-loc-1', 'active', 1, '2026-12-18T00:00:00Z')",
            params![location_id.to_string(), workspace_id.to_string()],
        )
        .unwrap();

        conn.execute(
            "INSERT INTO items_view (
                id, workspace_id, sku, barcode, qr_token, name, item_kind, category,
                custom_attributes_json, base_unit, min_stock, par_level, safety_stock_days,
                status, version, updated_at
            ) VALUES (?1, ?2, 'SKU-001', '7501234567890', 'qr-item-1', 'Guantes Nitrilo M',
                'consumable', 'EPP', '{}', 'box', 2, 10, 0, 'active', 1, '2026-12-18T00:00:00Z')",
            params![item_id.to_string(), workspace_id.to_string()],
        )
        .unwrap();

        conn.execute(
            "INSERT INTO stock_balances_view (
                workspace_id, item_id, location_id, qty_on_hand, updated_at
            ) VALUES (?1, ?2, ?3, ?4, '2026-12-18T00:00:00Z')",
            params![
                workspace_id.to_string(),
                item_id.to_string(),
                location_id.to_string(),
                qty_on_hand
            ],
        )
        .unwrap();
    }

    #[test]
    fn enqueue_stock_movement_writes_atomically_without_touching_views() {
        let mut storage = Storage::open_in_memory().unwrap();
        let ws = Uuid::now_v7();
        let item = Uuid::now_v7();
        let loc = Uuid::now_v7();
        let perms = WorkspacePermissions {
            inventory_read: magatzem_core::PermissionGrant::Granted,
            inventory_use: magatzem_core::PermissionGrant::Granted,
            ..WorkspacePermissions::none()
        };
        seed_baseline_views(&mut storage, ws, item, loc, perms, 5);

        let minus_one = storage
            .enqueue_stock_movement(EnqueueMovementInput {
                workspace_id: ws,
                item_id: item,
                location_id: loc,
                movement_kind: MovementKind::UsageOut,
                capture_method: CaptureMethod::Manual,
                qty_delta: -1,
                batch_id: None,
                reason: None,
                depends_on: Vec::new(),
            })
            .unwrap();
        assert_eq!(minus_one.operation_id.get_version_num(), 7);
        assert_eq!(minus_one.folded_qty_after, 4);

        let plus_two = storage
            .enqueue_stock_movement(EnqueueMovementInput {
                workspace_id: ws,
                item_id: item,
                location_id: loc,
                movement_kind: MovementKind::PurchaseIn,
                capture_method: CaptureMethod::Barcode,
                qty_delta: 2,
                batch_id: None,
                reason: Some("Reposicion de caja".to_string()),
                depends_on: vec![minus_one.operation_id],
            })
            .unwrap();
        assert_eq!(plus_two.folded_qty_after, 6);

        let view_qty: i64 = storage
            .conn
            .query_row(
                "SELECT qty_on_hand FROM stock_balances_view WHERE workspace_id = ?1 AND item_id = ?2 AND location_id = ?3",
                params![ws.to_string(), item.to_string(), loc.to_string()],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(view_qty, 5);

        let pending = storage.list_outbox_pending().unwrap();
        assert_eq!(pending.len(), 2);
        assert_eq!(pending[1].depends_on, vec![minus_one.operation_id]);
    }

    #[test]
    fn reconciles_negative_unclamped_pending_delta_accurately() {
        let mut storage = Storage::open_in_memory().unwrap();
        let ws = Uuid::now_v7();
        let item = Uuid::now_v7();
        let loc = Uuid::now_v7();
        seed_baseline_views(&mut storage, ws, item, loc, WorkspacePermissions::owner_all(), 3);

        // Queue -2 (3 -> 1), then simulate snapshot dropping accepted view to 1 (unclamped = -1).
        storage
            .enqueue_stock_movement(EnqueueMovementInput {
                workspace_id: ws,
                item_id: item,
                location_id: loc,
                movement_kind: MovementKind::UsageOut,
                capture_method: CaptureMethod::Manual,
                qty_delta: -2,
                batch_id: None,
                reason: None,
                depends_on: Vec::new(),
            })
            .unwrap();

        storage
            .conn
            .execute(
                "UPDATE stock_balances_view SET qty_on_hand = 1 WHERE workspace_id = ?1 AND item_id = ?2 AND location_id = ?3",
                params![ws.to_string(), item.to_string(), loc.to_string()],
            )
            .unwrap();

        // A +2 inflow must yield (-1) + 2 = 1, not 2.
        let added = storage
            .enqueue_stock_movement(EnqueueMovementInput {
                workspace_id: ws,
                item_id: item,
                location_id: loc,
                movement_kind: MovementKind::PurchaseIn,
                capture_method: CaptureMethod::Manual,
                qty_delta: 2,
                batch_id: None,
                reason: None,
                depends_on: Vec::new(),
            })
            .unwrap();
        assert_eq!(added.folded_qty_after, 1);
    }

    #[test]
    fn rejects_invalid_sign_negative_folded_balance_and_missing_permission() {
        let mut storage = Storage::open_in_memory().unwrap();
        let ws = Uuid::now_v7();
        let item = Uuid::now_v7();
        let loc = Uuid::now_v7();

        let read_only = WorkspacePermissions {
            inventory_read: magatzem_core::PermissionGrant::Granted,
            ..WorkspacePermissions::none()
        };
        seed_baseline_views(&mut storage, ws, item, loc, read_only, 1);

        let wrong_sign = storage
            .enqueue_stock_movement(EnqueueMovementInput {
                workspace_id: ws,
                item_id: item,
                location_id: loc,
                movement_kind: MovementKind::UsageOut,
                capture_method: CaptureMethod::Manual,
                qty_delta: 1,
                batch_id: None,
                reason: None,
                depends_on: Vec::new(),
            })
            .unwrap_err();
        assert!(matches!(wrong_sign, StorageError::InvalidInput { .. }));

        let forbidden = storage
            .enqueue_stock_movement(EnqueueMovementInput {
                workspace_id: ws,
                item_id: item,
                location_id: loc,
                movement_kind: MovementKind::UsageOut,
                capture_method: CaptureMethod::Manual,
                qty_delta: -1,
                batch_id: None,
                reason: None,
                depends_on: Vec::new(),
            })
            .unwrap_err();
        assert!(matches!(
            forbidden,
            StorageError::ForbiddenPermission {
                permission: "inventory_use"
            }
        ));

        let use_perms = WorkspacePermissions {
            inventory_read: magatzem_core::PermissionGrant::Granted,
            inventory_use: magatzem_core::PermissionGrant::Granted,
            ..WorkspacePermissions::none()
        };
        storage
            .conn
            .execute(
                "UPDATE workspace_context_view SET permissions_json = ?2 WHERE workspace_id = ?1",
                params![ws.to_string(), serde_json::to_string(&use_perms).unwrap()],
            )
            .unwrap();

        let insufficient = storage
            .enqueue_stock_movement(EnqueueMovementInput {
                workspace_id: ws,
                item_id: item,
                location_id: loc,
                movement_kind: MovementKind::UsageOut,
                capture_method: CaptureMethod::Manual,
                qty_delta: -2,
                batch_id: None,
                reason: None,
                depends_on: Vec::new(),
            })
            .unwrap_err();
        assert!(matches!(
            insufficient,
            StorageError::InsufficientStock {
                available_qty: 1,
                requested_delta: -2,
                ..
            }
        ));

        assert!(storage.list_outbox_pending().unwrap().is_empty());
        let intent_count: i64 = storage
            .conn
            .query_row("SELECT COUNT(*) FROM local_intents", [], |r| r.get(0))
            .unwrap();
        assert_eq!(intent_count, 0);
    }

    #[test]
    fn failed_intent_insert_rolls_back_sync_outbox_atomically() {
        let mut storage = Storage::open_in_memory().unwrap();
        let ws = Uuid::now_v7();
        let item = Uuid::now_v7();
        let loc = Uuid::now_v7();
        seed_baseline_views(&mut storage, ws, item, loc, WorkspacePermissions::owner_all(), 5);

        storage
            .conn
            .execute_batch(
                "CREATE TRIGGER fail_intent_insert BEFORE INSERT ON local_intents
                 BEGIN
                     SELECT RAISE(ABORT, 'simulated failure on local_intents');
                 END;",
            )
            .unwrap();

        let err = storage
            .enqueue_stock_movement(EnqueueMovementInput {
                workspace_id: ws,
                item_id: item,
                location_id: loc,
                movement_kind: MovementKind::UsageOut,
                capture_method: CaptureMethod::Manual,
                qty_delta: -1,
                batch_id: None,
                reason: None,
                depends_on: Vec::new(),
            })
            .unwrap_err();
        assert!(matches!(err, StorageError::Sqlite(_)));

        let outbox_count: i64 = storage
            .conn
            .query_row("SELECT COUNT(*) FROM sync_outbox", [], |r| r.get(0))
            .unwrap();
        assert_eq!(outbox_count, 0);
    }

    #[test]
    fn outbox_depends_on_media_rejects_failed_missing_and_over_eight() {
        let mut storage = Storage::open_in_memory().unwrap();
        let media = storage
            .enqueue_offline_media(OfflineMediaInput {
                media_id: None,
                purpose: MediaPurpose::ItemPhoto,
                local_path: "cache/item-1.webp".to_string(),
                mime_type: "image/webp".to_string(),
                byte_size: 12_345,
                sha256: "b".repeat(64),
            })
            .unwrap();

        let op = storage
            .enqueue_outbox_operation(EnqueueOutboxInput {
                action: "CreateItem".to_string(),
                entity_type: "item".to_string(),
                entity_id: Uuid::now_v7().to_string(),
                payload_json: format!(r#"{{"name":"Casco","photoMediaId":"{}"}}"#, media.media_id),
                depends_on: vec![media.media_id],
                intent: None,
            })
            .unwrap();
        assert_eq!(op.depends_on, vec![media.media_id]);

        // Depending on failed media is rejected.
        storage
            .update_media_upload_status(media.media_id, MediaUploadStatus::Failed, Some("503"))
            .unwrap();
        let failed_dep = storage
            .enqueue_outbox_operation(EnqueueOutboxInput {
                action: "CreateIncident".to_string(),
                entity_type: "incident".to_string(),
                entity_id: Uuid::now_v7().to_string(),
                payload_json: "{}".to_string(),
                depends_on: vec![media.media_id],
                intent: None,
            })
            .unwrap_err();
        assert!(matches!(failed_dep, StorageError::InvalidInput { .. }));

        // Missing dependency UUID fails cleanly.
        let missing_dep = storage
            .enqueue_outbox_operation(EnqueueOutboxInput {
                action: "CreateIncident".to_string(),
                entity_type: "incident".to_string(),
                entity_id: Uuid::now_v7().to_string(),
                payload_json: "{}".to_string(),
                depends_on: vec![Uuid::now_v7()],
                intent: None,
            })
            .unwrap_err();
        assert!(matches!(missing_dep, StorageError::NotFound { .. }));

        // Exceeding 8 dependencies is rejected.
        let nine_deps = vec![op.operation_id; 9];
        let too_many = storage
            .enqueue_outbox_operation(EnqueueOutboxInput {
                action: "CreateIncident".to_string(),
                entity_type: "incident".to_string(),
                entity_id: Uuid::now_v7().to_string(),
                payload_json: "{}".to_string(),
                depends_on: nine_deps,
                intent: None,
            })
            .unwrap_err();
        assert!(matches!(too_many, StorageError::InvalidInput { .. }));

        // Malformed stock_delta intent payload is rejected before writing.
        let bad_stock_delta = storage
            .enqueue_outbox_operation(EnqueueOutboxInput {
                action: "RecordMovement".to_string(),
                entity_type: "stock_balance".to_string(),
                entity_id: Uuid::now_v7().to_string(),
                payload_json: "{}".to_string(),
                depends_on: Vec::new(),
                intent: Some(NewLocalIntent {
                    entity_type: "stock_balance".to_string(),
                    entity_id: Uuid::now_v7().to_string(),
                    intent_kind: "stock_delta".to_string(),
                    delta_json: r#"{"qtyDelta":"bad"}"#.to_string(),
                }),
            })
            .unwrap_err();
        assert!(matches!(bad_stock_delta, StorageError::Json(_)));

        // stock_delta whose entity_id mismatches delta_json itemId is rejected.
        let mismatched_item = Uuid::now_v7();
        let mismatched_entity = Uuid::now_v7();
        let mismatch_delta = serde_json::to_string(&StockDeltaIntent {
            workspace_id: Uuid::now_v7(),
            item_id: mismatched_item,
            location_id: Uuid::now_v7(),
            target_location_id: None,
            movement_kind: MovementKind::UsageOut,
            capture_method: CaptureMethod::Manual,
            qty_delta: -1,
            batch_id: None,
            batch_code: None,
            expires_at: None,
            new_asset_status: None,
        })
        .unwrap();
        let mismatch_err = storage
            .enqueue_outbox_operation(EnqueueOutboxInput {
                action: "RecordMovement".to_string(),
                entity_type: "stock_balance".to_string(),
                entity_id: mismatched_entity.to_string(),
                payload_json: "{}".to_string(),
                depends_on: Vec::new(),
                intent: Some(NewLocalIntent {
                    entity_type: "stock_balance".to_string(),
                    entity_id: mismatched_entity.to_string(),
                    intent_kind: "stock_delta".to_string(),
                    delta_json: mismatch_delta,
                }),
            })
            .unwrap_err();
        assert!(matches!(mismatch_err, StorageError::InvalidInput { .. }));
    }

    #[test]
    fn batch_folding_prevents_double_deduction_and_rejects_non_expirable_or_asset_status_change() {
        let mut storage = Storage::open_in_memory().unwrap();
        let ws = Uuid::now_v7();
        let consumable_item = Uuid::now_v7();
        let expirable_item = Uuid::now_v7();
        let loc = Uuid::now_v7();
        let batch_id = Uuid::now_v7();
        seed_baseline_views(
            &mut storage,
            ws,
            consumable_item,
            loc,
            WorkspacePermissions::owner_all(),
            10,
        );

        // Add expirable item + batch with qty_remaining = 2 (while total balance at loc is 5).
        storage
            .conn
            .execute(
                "INSERT INTO items_view (
                    id, workspace_id, sku, qr_token, name, item_kind, category,
                    custom_attributes_json, base_unit, min_stock, par_level, safety_stock_days,
                    status, version, updated_at
                ) VALUES (?1, ?2, 'EXP-1', 'qr-exp-1', 'Suero Fisiologico',
                    'expirable_consumable', 'Clinica', '{}', 'bottle', 1, 5, 0, 'active', 1, '2026-12-18T00:00:00.000000Z')",
                params![expirable_item.to_string(), ws.to_string()],
            )
            .unwrap();
        storage
            .conn
            .execute(
                "INSERT INTO stock_balances_view (
                    workspace_id, item_id, location_id, qty_on_hand, updated_at
                ) VALUES (?1, ?2, ?3, 5, '2026-12-18T00:00:00.000000Z')",
                params![ws.to_string(), expirable_item.to_string(), loc.to_string()],
            )
            .unwrap();
        storage
            .conn
            .execute(
                "INSERT INTO batches_view (
                    id, workspace_id, item_id, location_id, batch_code, expires_at,
                    qty_remaining, status, version, updated_at
                ) VALUES (?1, ?2, ?3, ?4, 'B-01', '2027-05-01', 2, 'active', 1, '2026-12-18T00:00:00.000000Z')",
                params![
                    batch_id.to_string(),
                    ws.to_string(),
                    expirable_item.to_string(),
                    loc.to_string()
                ],
            )
            .unwrap();

        // First -2 consumes the entire batch (2 -> 0).
        storage
            .enqueue_stock_movement(EnqueueMovementInput {
                workspace_id: ws,
                item_id: expirable_item,
                location_id: loc,
                movement_kind: MovementKind::UsageOut,
                capture_method: CaptureMethod::Manual,
                qty_delta: -2,
                batch_id: Some(batch_id),
                reason: None,
                depends_on: Vec::new(),
            })
            .unwrap();

        // Second -1 against the same batch must fail with InsufficientStock even though
        // location total balance is still 3.
        let oversell = storage
            .enqueue_stock_movement(EnqueueMovementInput {
                workspace_id: ws,
                item_id: expirable_item,
                location_id: loc,
                movement_kind: MovementKind::UsageOut,
                capture_method: CaptureMethod::Manual,
                qty_delta: -1,
                batch_id: Some(batch_id),
                reason: None,
                depends_on: Vec::new(),
            })
            .unwrap_err();
        assert!(matches!(
            oversell,
            StorageError::InsufficientStock {
                available_qty: 0,
                requested_delta: -1,
                ..
            }
        ));

        // Passing batch_id for a non-expirable consumable must fail.
        let wrong_kind = storage
            .enqueue_stock_movement(EnqueueMovementInput {
                workspace_id: ws,
                item_id: consumable_item,
                location_id: loc,
                movement_kind: MovementKind::UsageOut,
                capture_method: CaptureMethod::Manual,
                qty_delta: -1,
                batch_id: Some(batch_id),
                reason: None,
                depends_on: Vec::new(),
            })
            .unwrap_err();
        assert!(matches!(wrong_kind, StorageError::InvalidInput { .. }));

        // AssetStatusChange is rejected in enqueue_stock_movement.
        let asset_change = storage
            .enqueue_stock_movement(EnqueueMovementInput {
                workspace_id: ws,
                item_id: consumable_item,
                location_id: loc,
                movement_kind: MovementKind::AssetStatusChange,
                capture_method: CaptureMethod::Manual,
                qty_delta: 0,
                batch_id: None,
                reason: None,
                depends_on: Vec::new(),
            })
            .unwrap_err();
        assert!(matches!(asset_change, StorageError::InvalidInput { .. }));
    }

    #[test]
    fn conflict_retry_issues_fresh_uuid_rewires_dependents_and_discard_protects_children() {
        use crate::projector::SyncReceiptResolution;

        let mut storage = Storage::open_in_memory().unwrap();
        let ws = Uuid::now_v7();
        let item = Uuid::now_v7();
        let loc = Uuid::now_v7();
        seed_baseline_views(&mut storage, ws, item, loc, WorkspacePermissions::owner_all(), 5);

        let mv = storage
            .enqueue_stock_movement(EnqueueMovementInput {
                workspace_id: ws,
                item_id: item,
                location_id: loc,
                movement_kind: MovementKind::UsageOut,
                capture_method: CaptureMethod::Manual,
                qty_delta: -2,
                batch_id: None,
                reason: None,
                depends_on: vec![],
            })
            .unwrap();
        let child = storage
            .enqueue_outbox_operation(EnqueueOutboxInput {
                action: "CreateIncident".to_string(),
                entity_type: "incident".to_string(),
                entity_id: Uuid::now_v7().to_string(),
                payload_json: "{}".to_string(),
                depends_on: vec![mv.operation_id],
                intent: None,
            })
            .unwrap();

        storage
            .apply_sync_receipt(
                mv.operation_id,
                SyncReceiptResolution::Conflict {
                    error_code: ApiErrorCode::InsufficientStock,
                    error_message: Some("Stock changed remotely".to_string()),
                },
            )
            .unwrap();

        // Retrying with same UUID must fail.
        assert!(matches!(
            storage.replace_conflict_for_retry(ws, mv.operation_id, mv.operation_id, None),
            Err(StorageError::InvalidInput { .. })
        ));

        // Changing RecordMovement item_id during retry must be rejected.
        let different_item_payload = serde_json::json!({
            "itemId": Uuid::now_v7(),
            "locationId": loc,
            "movementKind": "usage_out",
            "captureMethod": "manual",
            "qtyDelta": -1
        })
        .to_string();
        assert!(matches!(
            storage.replace_conflict_for_retry(
                ws,
                mv.operation_id,
                Uuid::now_v7(),
                Some(&different_item_payload),
            ),
            Err(StorageError::InvalidInput { .. })
        ));

        // Discarding with BlockIfDependentsExist must reject without removing parent or child.
        assert!(matches!(
            storage.discard_conflict_operation(
                ws,
                mv.operation_id,
                DiscardDependentsPolicy::BlockIfDependentsExist
            ),
            Err(StorageError::InvalidInput { .. })
        ));
        assert!(storage.get_outbox_entry(mv.operation_id).unwrap().is_some());
        assert!(storage.get_outbox_entry(child.operation_id).unwrap().is_some());

        // Retrying with a fresh UUIDv7 rewires `child.depends_on` and reactivates local_intents.
        let replacement_id = Uuid::now_v7();
        let replaced = storage
            .replace_conflict_for_retry(ws, mv.operation_id, replacement_id, None)
            .unwrap();
        assert_eq!(replaced.operation_id, replacement_id);
        assert_eq!(replaced.status, OutboxStatus::Pending);
        assert!(storage.get_outbox_entry(mv.operation_id).unwrap().is_none());
        assert!(storage.has_local_intent(replacement_id).unwrap());

        let child_after = storage.get_outbox_entry(child.operation_id).unwrap().unwrap();
        assert_eq!(child_after.depends_on, vec![replacement_id]);
        assert_eq!(storage.folded_balance_at(ws, item, loc).unwrap().folded_qty, 3);

        // If the retried op conflicts again, `CascadeAtomic` must reject while a child is `sending`,
        // then succeed once the child returns to `pending`.
        storage
            .apply_sync_receipt(
                replacement_id,
                SyncReceiptResolution::Conflict {
                    error_code: ApiErrorCode::InsufficientStock,
                    error_message: Some("Still insufficient".to_string()),
                },
            )
            .unwrap();
        storage
            .conn
            .execute(
                "UPDATE sync_outbox SET status = 'sending' WHERE operation_id = ?1",
                params![child.operation_id.to_string()],
            )
            .unwrap();
        assert!(matches!(
            storage.discard_conflict_operation(
                ws,
                replacement_id,
                DiscardDependentsPolicy::CascadeAtomic
            ),
            Err(StorageError::InvalidInput { .. })
        ));
        storage
            .conn
            .execute(
                "UPDATE sync_outbox SET status = 'pending' WHERE operation_id = ?1",
                params![child.operation_id.to_string()],
            )
            .unwrap();
        let discarded = storage
            .discard_conflict_operation(ws, replacement_id, DiscardDependentsPolicy::CascadeAtomic)
            .unwrap();
        assert_eq!(discarded.operation_id, replacement_id);
        assert_eq!(discarded.cascaded_operation_ids, vec![child.operation_id]);
        assert!(storage.get_outbox_entry(replacement_id).unwrap().is_none());
        assert!(storage.get_outbox_entry(child.operation_id).unwrap().is_none());
    }
}
