use std::collections::HashSet;

use magatzem_core::{
    ApiErrorCode, BatchStatus, CaptureMethod, ItemKind, MAX_BASE_QTY, MovementKind, OutboxStatus,
    WorkspacePermissions,
};
use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::db::{
    Storage, enum_from_sql, enum_to_sql, fold_qty_u32, load_workspace_permissions,
    now_rfc3339_utc, parse_base_qty, parse_uuid,
};
use crate::error::{StorageError, StorageResult};
use crate::media_queue::MediaUploadStatus;

/// Maximum `depends_on` entries permitted per outbox operation (`docs/database-schema.md` §4.2).
pub const MAX_OUTBOX_DEPENDS_ON: usize = 8;

/// Payload for `RecordMovement` matching `docs/api-v1.md` §2.9.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordMovementPayload {
    pub item_id: Uuid,
    pub location_id: Uuid,
    pub movement_kind: MovementKind,
    pub capture_method: CaptureMethod,
    pub qty_delta: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub batch_id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Optimistic delta stored in `local_intents.delta_json` for stock folding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StockDeltaIntent {
    pub workspace_id: Uuid,
    pub item_id: Uuid,
    pub location_id: Uuid,
    pub movement_kind: MovementKind,
    pub capture_method: CaptureMethod,
    pub qty_delta: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch_id: Option<Uuid>,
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
        validate_movement_delta_sign(input.movement_kind, input.qty_delta)?;

        if let Some(reason) = &input.reason
            && reason.trim().is_empty()
        {
            return Err(StorageError::InvalidInput {
                message: "reason cannot be blank when provided".to_string(),
            });
        }

        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;

        let perms = load_workspace_permissions(&tx, input.workspace_id)?;
        check_movement_permission(input.movement_kind, perms)?;

        let item_kind = ensure_active_item(&tx, input.workspace_id, input.item_id)?;
        ensure_active_entity(&tx, "locations_view", input.workspace_id, input.location_id)?;
        if let Some(batch_id) = input.batch_id {
            validate_batch_target(
                &tx,
                input.workspace_id,
                input.item_id,
                item_kind,
                input.location_id,
                batch_id,
                input.qty_delta,
            )?;
        }
        validate_depends_on(&tx, &input.depends_on)?;

        // Compute from the unclamped sum (`accepted_qty + pending_delta`) so a new +delta
        // accurately reconciles any temporarily negative pending sum instead of double-counting.
        let (accepted_qty, pending_delta, _folded_qty) =
            read_folded_balance_parts(&tx, input.workspace_id, input.item_id, input.location_id)?;
        let current_unclamped = i64::from(accepted_qty).checked_add(pending_delta).ok_or(
            StorageError::QuantityOverflow {
                item_id: input.item_id,
                location_id: input.location_id,
                resulting_qty: i64::MAX,
            },
        )?;
        let resulting = current_unclamped
            .checked_add(i64::from(input.qty_delta))
            .ok_or(StorageError::QuantityOverflow {
                item_id: input.item_id,
                location_id: input.location_id,
                resulting_qty: i64::MAX,
            })?;
        if resulting < 0 {
            return Err(StorageError::InsufficientStock {
                item_id: input.item_id,
                location_id: input.location_id,
                available_qty: current_unclamped.max(0),
                requested_delta: input.qty_delta,
            });
        }
        if resulting > i64::from(MAX_BASE_QTY) {
            return Err(StorageError::QuantityOverflow {
                item_id: input.item_id,
                location_id: input.location_id,
                resulting_qty: resulting,
            });
        }
        let folded_qty_after = u32::try_from(resulting).map_err(|_| StorageError::QuantityOverflow {
            item_id: input.item_id,
            location_id: input.location_id,
            resulting_qty: resulting,
        })?;

        let operation_id = Uuid::now_v7();
        let now = now_rfc3339_utc();

        let payload = RecordMovementPayload {
            item_id: input.item_id,
            location_id: input.location_id,
            movement_kind: input.movement_kind,
            capture_method: input.capture_method,
            qty_delta: input.qty_delta,
            batch_id: input.batch_id,
            reason: input.reason,
        };
        let payload_json = serde_json::to_string(&payload)?;
        let depends_on_json = serde_json::to_string(&input.depends_on)?;
        let intent_delta = StockDeltaIntent {
            workspace_id: input.workspace_id,
            item_id: input.item_id,
            location_id: input.location_id,
            movement_kind: input.movement_kind,
            capture_method: input.capture_method,
            qty_delta: input.qty_delta,
            batch_id: input.batch_id,
        };
        let delta_json = serde_json::to_string(&intent_delta)?;

        let status_sql = enum_to_sql(&OutboxStatus::Pending)?;
        let item_id_str = input.item_id.to_string();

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
        if intent.workspace_id == workspace_id && intent.location_id == location_id {
            pending_delta = pending_delta
                .checked_add(i64::from(intent.qty_delta))
                .ok_or(StorageError::InvalidStoredData {
                    context: "local_intents.qty_delta",
                    detail: "pending delta sum overflowed i64".to_string(),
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
            return Err(StorageError::InvalidInput {
                message: "asset_status_change cannot be enqueued via stock movement".to_string(),
            });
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

    let status: BatchStatus = enum_from_sql("batches_view.status", &status_raw)?;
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

fn ensure_active_item(
    conn: &Connection,
    workspace_id: Uuid,
    item_id: Uuid,
) -> StorageResult<ItemKind> {
    let kind_raw: Option<String> = conn
        .query_row(
            "SELECT item_kind FROM items_view WHERE workspace_id = ?1 AND id = ?2 AND status = 'active'",
            params![workspace_id.to_string(), item_id.to_string()],
            |row| row.get(0),
        )
        .optional()?;
    let Some(kind_raw) = kind_raw else {
        return Err(StorageError::NotFound {
            entity: "items_view",
            id: item_id.to_string(),
        });
    };
    enum_from_sql("items_view.item_kind", &kind_raw)
}

fn ensure_active_entity(
    conn: &Connection,
    table: &'static str,
    workspace_id: Uuid,
    entity_id: Uuid,
) -> StorageResult<()> {
    let sql = match table {
        "locations_view" => {
            "SELECT 1 FROM locations_view WHERE workspace_id = ?1 AND id = ?2 AND status = 'active'"
        }
        _ => {
            return Err(StorageError::InvalidInput {
                message: format!("unsupported entity lookup table {table}"),
            });
        }
    };

    let found: Option<i64> = conn
        .query_row(
            sql,
            params![workspace_id.to_string(), entity_id.to_string()],
            |row| row.get(0),
        )
        .optional()?;
    if found.is_none() {
        return Err(StorageError::NotFound {
            entity: table,
            id: entity_id.to_string(),
        });
    }
    Ok(())
}

fn validate_depends_on(conn: &Connection, depends_on: &[Uuid]) -> StorageResult<()> {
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
            movement_kind: MovementKind::UsageOut,
            capture_method: CaptureMethod::Manual,
            qty_delta: -1,
            batch_id: None,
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
}
