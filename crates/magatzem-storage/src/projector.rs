use chrono::NaiveDate;
use magatzem_core::{
    ApiErrorCode, AssetFieldsInput, AssetStatus, BatchStatus, CaptureMethod, CountingUnit,
    FefoBatch, ItemKind, LocationRole, LocationType, MAX_BASE_QTY, MovementKind, OutboxStatus,
    RfidTagStatus, RfidTagType, RfidTargetType, StockThresholds, UomUsageRole,
    WorkspacePermissions, WorkspaceRole, validate_asset_fields, validate_owner_permissions,
};
use rusqlite::{OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::db::{Storage, check_bound_workspace_in_tx, enum_to_sql, now_rfc3339_utc};
use crate::error::{StorageError, StorageResult};
use crate::outbox::StockDeltaIntent;

/// Lifecycle status for projected catalog, supplier, and location entities.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntityStatus {
    Active,
    Inactive,
}

/// Classification for projected warehouse incidents (`docs/database-schema.md` §2.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IncidentType {
    Damaged,
    MissingBarcode,
    UnlistedItem,
    QuantityMismatch,
    Expired,
    UnknownRfidTag,
}

/// Lifecycle state for projected warehouse incidents (`docs/database-schema.md` §2.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IncidentStatus {
    Open,
    Resolved,
    Dismissed,
}

/// Restock order lifecycle status (`docs/database-schema.md` §2.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RestockOrderStatus {
    Draft,
    Sent,
    Receiving,
    Received,
    Cancelled,
}

/// ABC scope for projected cycle counts (`docs/database-schema.md` §2.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CycleCountAbcScope {
    #[serde(rename = "all")]
    All,
    A,
    B,
    C,
}

/// Lifecycle state for projected cycle counts (`docs/database-schema.md` §2.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CycleCountStatus {
    InProgress,
    Completed,
    Cancelled,
}

/// Workspace context row projected into `workspace_context_view`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceContextProjection {
    pub workspace_id: Uuid,
    pub name: String,
    pub time_zone: String,
    pub default_currency: String,
    pub role: WorkspaceRole,
    pub permissions: WorkspacePermissions,
    pub updated_at: String,
}

/// Workspace-managed catalog category row projected into `categories_view`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CategoryProjection {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub name: String,
    pub status: EntityStatus,
    pub version: i64,
    pub created_at: String,
    pub updated_at: String,
}

/// Warehouse location row projected into `locations_view`.
#[derive(Debug, Clone, PartialEq)]
pub struct LocationProjection {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub parent_id: Option<Uuid>,
    pub name: String,
    pub code: String,
    pub location_type: LocationType,
    pub location_role: LocationRole,
    pub qr_token: String,
    pub rfid_epc: Option<String>,
    pub map_x: Option<f64>,
    pub map_y: Option<f64>,
    pub status: EntityStatus,
    pub version: i64,
    pub updated_at: String,
}

/// Supplier row projected into `suppliers_view`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SupplierProjection {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub name: String,
    pub phone_code: Option<String>,
    pub phone: Option<String>,
    pub email: Option<String>,
    pub avg_lead_time_days: Option<i32>,
    pub notes: Option<String>,
    pub status: EntityStatus,
    pub version: i64,
    pub updated_at: String,
}

/// Catalog item row projected into `items_view`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemProjection {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub sku: Option<String>,
    pub barcode: Option<String>,
    pub qr_token: String,
    pub name: String,
    pub photo_media_id: Option<Uuid>,
    pub template_item_code: Option<String>,
    pub item_kind: ItemKind,
    pub category: String,
    pub custom_attributes_json: String,
    pub base_unit: CountingUnit,
    pub pack_size_note: Option<String>,
    pub thresholds: StockThresholds,
    pub safety_stock_days: u32,
    pub ordering_cost: Option<String>,
    pub holding_cost_annual: Option<String>,
    pub preferred_supplier_id: Option<Uuid>,
    pub default_location_id: Option<Uuid>,
    pub asset_status: Option<AssetStatus>,
    pub maintenance_notes: Option<String>,
    pub next_maintenance_date: Option<NaiveDate>,
    pub last_unit_cost: Option<String>,
    pub last_sale_price: Option<String>,
    pub currency: Option<String>,
    pub notes: Option<String>,
    pub status: EntityStatus,
    pub version: i64,
    pub updated_at: String,
}

/// Multi-UOM conversion row projected into `item_uoms_view`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemUomProjection {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub item_id: Uuid,
    pub uom_code: String,
    pub uom_label: String,
    pub factor_to_base: u32,
    pub barcode: Option<String>,
    pub usage_role: UomUsageRole,
    pub version: i64,
    pub updated_at: String,
}

/// Accepted stock balance projected into `stock_balances_view`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StockBalanceProjection {
    pub workspace_id: Uuid,
    pub item_id: Uuid,
    pub location_id: Uuid,
    pub qty_on_hand: u32,
    pub updated_at: String,
}

/// Expirable batch row projected into `batches_view`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchProjection {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub item_id: Uuid,
    pub location_id: Uuid,
    pub batch_code: String,
    pub expires_at: NaiveDate,
    pub qty_remaining: u32,
    pub status: BatchStatus,
    pub quarantine_reason: Option<String>,
    pub version: i64,
    pub updated_at: String,
}

/// RFID tag assignment projected into `rfid_tags_view`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RfidTagProjection {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub epc: String,
    pub tid: Option<String>,
    pub tag_type: RfidTagType,
    pub target_type: RfidTargetType,
    pub item_id: Option<Uuid>,
    pub item_uom_id: Option<Uuid>,
    pub batch_id: Option<Uuid>,
    pub location_id: Option<Uuid>,
    pub status: RfidTagStatus,
    pub assigned_at: String,
    pub last_seen_at: Option<String>,
    pub version: i64,
    pub updated_at: String,
}

/// Immutable Kardex movement row projected into `movements_view`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MovementProjection {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub item_id: Uuid,
    pub location_id: Uuid,
    pub target_location_id: Option<Uuid>,
    pub batch_id: Option<Uuid>,
    pub rfid_tag_id: Option<Uuid>,
    pub restock_order_id: Option<Uuid>,
    pub cycle_count_id: Option<Uuid>,
    pub scan_session_id: Option<Uuid>,
    pub movement_kind: MovementKind,
    pub capture_method: CaptureMethod,
    pub qty_delta: i32,
    pub qty_before: u32,
    pub qty_after: u32,
    pub unit_cost: Option<String>,
    pub unit_sale_price: Option<String>,
    pub currency: Option<String>,
    pub reason: Option<String>,
    pub actor_user_id: Option<Uuid>,
    pub integration_token_id: Option<Uuid>,
    pub operation_id: Option<Uuid>,
    pub occurred_at: String,
    pub created_at: String,
}

/// Restock order header projected into `restock_orders_view`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestockOrderProjection {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub supplier_id: Option<Uuid>,
    pub status: RestockOrderStatus,
    pub blind_receiving: bool,
    pub notes: Option<String>,
    pub ordered_at: Option<String>,
    pub received_at: Option<String>,
    pub created_by_user_id: Option<Uuid>,
    pub version: i64,
    pub updated_at: String,
}

/// Restock order line projected into `restock_order_items_view`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestockOrderItemProjection {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub order_id: Uuid,
    pub item_id: Uuid,
    pub destination_location_id: Option<Uuid>,
    pub requested_qty: u32,
    pub counted_qty: Option<u32>,
    pub received_qty: u32,
    pub discrepancy_qty: Option<i32>,
    pub unit_cost: Option<String>,
    pub currency: Option<String>,
    pub batch_code: Option<String>,
    pub expires_at: Option<NaiveDate>,
}

/// Cycle count session projected into `cycle_counts_view`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CycleCountProjection {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub location_id: Option<Uuid>,
    pub abc_scope: CycleCountAbcScope,
    pub status: CycleCountStatus,
    pub started_by_user_id: Option<Uuid>,
    pub completed_at: Option<String>,
    pub version: i64,
    pub updated_at: String,
}

/// Incident row projected into `incidents_view`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IncidentProjection {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub incident_type: IncidentType,
    pub item_id: Option<Uuid>,
    pub location_id: Option<Uuid>,
    pub restock_order_id: Option<Uuid>,
    pub batch_id: Option<Uuid>,
    pub scan_session_id: Option<Uuid>,
    pub unknown_epc: Option<String>,
    pub photo_media_id: Option<Uuid>,
    pub notes: Option<String>,
    pub resolution_note: Option<String>,
    pub status: IncidentStatus,
    pub actor_user_id: Option<Uuid>,
    pub resolved_by_user_id: Option<Uuid>,
    pub created_at: String,
    pub resolved_at: Option<String>,
}

/// Authoritative workspace snapshot projected into all 13 `*_view` tables.
#[derive(Debug, Clone, PartialEq)]
pub struct SnapshotProjection {
    pub workspace: WorkspaceContextProjection,
    pub cursor: i64,
    pub snapshot_at: String,
    pub locations: Vec<LocationProjection>,
    pub categories: Vec<CategoryProjection>,
    pub suppliers: Vec<SupplierProjection>,
    pub items: Vec<ItemProjection>,
    pub item_uoms: Vec<ItemUomProjection>,
    pub stock_balances: Vec<StockBalanceProjection>,
    pub batches: Vec<BatchProjection>,
    pub rfid_tags: Vec<RfidTagProjection>,
    pub movements: Vec<MovementProjection>,
    pub restock_orders: Vec<RestockOrderProjection>,
    pub restock_order_items: Vec<RestockOrderItemProjection>,
    pub cycle_counts: Vec<CycleCountProjection>,
    pub incidents: Vec<IncidentProjection>,
}

/// Incremental `upsert` / `delete` delta applied by `apply_sync_changes` across all 13 `*_view` tables.
#[derive(Debug, Clone, PartialEq)]
pub enum SyncChangeEntity {
    UpsertWorkspaceContext(WorkspaceContextProjection),
    UpsertLocation(LocationProjection),
    DeleteLocation { id: Uuid },
    UpsertCategory(CategoryProjection),
    DeleteCategory { id: Uuid },
    UpsertSupplier(SupplierProjection),
    DeleteSupplier { id: Uuid },
    UpsertItem(ItemProjection),
    DeleteItem { id: Uuid },
    UpsertItemUom(ItemUomProjection),
    DeleteItemUom { id: Uuid },
    UpsertStockBalance(StockBalanceProjection),
    DeleteStockBalance { item_id: Uuid, location_id: Uuid },
    UpsertBatch(BatchProjection),
    DeleteBatch { id: Uuid },
    UpsertRfidTag(RfidTagProjection),
    DeleteRfidTag { id: Uuid },
    UpsertMovement(MovementProjection),
    DeleteMovement { id: Uuid },
    UpsertRestockOrder(RestockOrderProjection),
    DeleteRestockOrder { id: Uuid },
    UpsertRestockOrderItem(RestockOrderItemProjection),
    DeleteRestockOrderItem { id: Uuid },
    UpsertCycleCount(CycleCountProjection),
    DeleteCycleCount { id: Uuid },
    UpsertIncident(IncidentProjection),
    DeleteIncident { id: Uuid },
}

/// Outcome of applying a server sync receipt to a local outbox entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncReceiptResolution {
    Applied {
        workspace_id: Uuid,
        cursor: i64,
        updated_balances: Vec<StockBalanceProjection>,
    },
    Conflict {
        error_code: ApiErrorCode,
        error_message: Option<String>,
    },
    Rejected {
        error_code: ApiErrorCode,
        error_message: Option<String>,
    },
}

const ALL_CHILD_VIEW_TABLES: [&str; 13] = [
    "incidents_view",
    "cycle_counts_view",
    "restock_order_items_view",
    "restock_orders_view",
    "movements_view",
    "rfid_tags_view",
    "batches_view",
    "stock_balances_view",
    "item_uoms_view",
    "items_view",
    "suppliers_view",
    "categories_view",
    "locations_view",
];

impl Storage {
    /// Projects an authoritative workspace snapshot into all 13 `*_view` tables and `sync_state`
    /// atomically inside `BEGIN IMMEDIATE`.
    ///
    /// Preserves pending `sync_outbox`, `local_intents`, and `media_cache_queue` rows untouched.
    pub fn apply_snapshot(&mut self, snapshot: &SnapshotProjection) -> StorageResult<()> {
        self.apply_snapshot_internal(snapshot, &[])
    }

    /// Projects an authoritative workspace snapshot and atomically deletes any `Applied`
    /// `sync_outbox` rows covered by `snapshot.cursor` in a single `BEGIN IMMEDIATE` transaction.
    pub fn apply_snapshot_and_clear_applied_ops(
        &mut self,
        snapshot: &SnapshotProjection,
        applied_operation_ids: &[Uuid],
    ) -> StorageResult<()> {
        self.apply_snapshot_internal(snapshot, applied_operation_ids)
    }

    fn apply_snapshot_internal(
        &mut self,
        snapshot: &SnapshotProjection,
        applied_operation_ids: &[Uuid],
    ) -> StorageResult<()> {
        if snapshot.cursor < 0 {
            return Err(StorageError::InvalidInput {
                message: format!("snapshot cursor must be >= 0, got {}", snapshot.cursor),
            });
        }
        if snapshot.snapshot_at.trim().is_empty() {
            return Err(StorageError::InvalidInput {
                message: "snapshot_at must not be blank".to_string(),
            });
        }
        validate_owner_permissions(snapshot.workspace.role, snapshot.workspace.permissions)?;

        let ws_id = snapshot.workspace.workspace_id;
        let ws_str = ws_id.to_string();

        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        check_bound_workspace_in_tx(&tx, ws_id)?;

        upsert_workspace_context(&tx, &snapshot.workspace, &ws_str)?;
        clear_workspace_views(&tx, &ws_str)?;
        for loc in &snapshot.locations {
            upsert_location(&tx, ws_id, &ws_str, loc)?;
        }
        for cat in &snapshot.categories {
            upsert_category(&tx, ws_id, &ws_str, cat)?;
        }
        for sup in &snapshot.suppliers {
            upsert_supplier(&tx, ws_id, &ws_str, sup)?;
        }
        for item in &snapshot.items {
            upsert_item(&tx, ws_id, &ws_str, item)?;
        }
        for uom in &snapshot.item_uoms {
            upsert_item_uom(&tx, ws_id, &ws_str, uom)?;
        }
        for bal in &snapshot.stock_balances {
            upsert_stock_balance(&tx, ws_id, bal)?;
        }
        for batch in &snapshot.batches {
            upsert_batch(&tx, ws_id, &ws_str, batch)?;
        }
        for tag in &snapshot.rfid_tags {
            upsert_rfid_tag(&tx, ws_id, &ws_str, tag)?;
        }
        for mv in &snapshot.movements {
            upsert_movement(&tx, ws_id, &ws_str, mv)?;
        }
        for order in &snapshot.restock_orders {
            upsert_restock_order(&tx, ws_id, &ws_str, order)?;
        }
        for line in &snapshot.restock_order_items {
            upsert_restock_order_item(&tx, ws_id, &ws_str, line)?;
        }
        for cc in &snapshot.cycle_counts {
            upsert_cycle_count(&tx, ws_id, &ws_str, cc)?;
        }
        for inc in &snapshot.incidents {
            upsert_incident(&tx, ws_id, &ws_str, inc)?;
        }
        for op_id in applied_operation_ids {
            clear_applied_outbox_op_in_tx(&tx, ws_id, *op_id)?;
        }
        upsert_sync_state(
            &tx,
            &ws_str,
            snapshot.cursor,
            Some(&snapshot.snapshot_at),
            &snapshot.snapshot_at,
        )?;

        tx.commit()?;
        Ok(())
    }

    /// Updates `workspace_context_view` inside `BEGIN IMMEDIATE` to reflect revoked remote
    /// permissions (`403 FORBIDDEN_PERMISSION`) so local reads enforce the revocation until
    /// permissions are restored by the workspace owner.
    pub fn mark_workspace_permissions_revoked(
        &mut self,
        workspace_id: Uuid,
    ) -> StorageResult<bool> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        check_bound_workspace_in_tx(&tx, workspace_id)?;
        let perms_json = serde_json::to_string(&WorkspacePermissions::none())?;
        let updated_at = now_rfc3339_utc();
        let affected = tx.execute(
            "UPDATE workspace_context_view
             SET role = 'member', permissions_json = ?2, updated_at = ?3
             WHERE workspace_id = ?1",
            params![workspace_id.to_string(), perms_json, updated_at],
        )?;
        tx.commit()?;
        Ok(affected > 0)
    }

    /// Updates `workspace_context_view` atomically inside `BEGIN IMMEDIATE` (for example on
    /// incremental permission/context sync updates).
    pub fn apply_workspace_context(&mut self, ws: &WorkspaceContextProjection) -> StorageResult<()> {
        validate_owner_permissions(ws.role, ws.permissions)?;
        let ws_str = ws.workspace_id.to_string();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        check_bound_workspace_in_tx(&tx, ws.workspace_id)?;
        upsert_workspace_context(&tx, ws, &ws_str)?;
        tx.commit()?;
        Ok(())
    }

    /// Projects incremental `upsert`/`delete` deltas from `GET /v1/sync/changes` and advances
    /// `sync_state.last_cursor` atomically inside `BEGIN IMMEDIATE`.
    pub fn apply_sync_changes(
        &mut self,
        workspace_id: Uuid,
        changes: &[SyncChangeEntity],
        next_cursor: i64,
        synced_at: &str,
    ) -> StorageResult<()> {
        self.apply_changes_internal(workspace_id, changes, &[], next_cursor, synced_at)
    }

    /// Atomically projects incremental changes from `GET /v1/sync/changes`, removes `Applied`
    /// `sync_outbox` rows (cascading `local_intents`), and advances `sync_state.last_cursor`
    /// in a single `BEGIN IMMEDIATE` transaction so `last_cursor` never skips ahead of `*_view`.
    pub fn apply_changes_and_clear_applied_ops(
        &mut self,
        workspace_id: Uuid,
        changes: &[SyncChangeEntity],
        applied_operation_ids: &[Uuid],
        next_cursor: i64,
        synced_at: &str,
    ) -> StorageResult<()> {
        self.apply_changes_internal(
            workspace_id,
            changes,
            applied_operation_ids,
            next_cursor,
            synced_at,
        )
    }

    fn apply_changes_internal(
        &mut self,
        workspace_id: Uuid,
        changes: &[SyncChangeEntity],
        applied_operation_ids: &[Uuid],
        next_cursor: i64,
        synced_at: &str,
    ) -> StorageResult<()> {
        if next_cursor < 0 {
            return Err(StorageError::InvalidInput {
                message: format!("sync cursor must be >= 0, got {next_cursor}"),
            });
        }
        if synced_at.trim().is_empty() {
            return Err(StorageError::InvalidInput {
                message: "synced_at must not be blank".to_string(),
            });
        }

        let ws_str = workspace_id.to_string();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        check_bound_workspace_in_tx(&tx, workspace_id)?;

        for change in changes {
            apply_single_change(&tx, workspace_id, &ws_str, change)?;
        }

        for op_id in applied_operation_ids {
            clear_applied_outbox_op_in_tx(&tx, workspace_id, *op_id)?;
        }

        upsert_sync_state(&tx, &ws_str, next_cursor, None, synced_at)?;
        tx.commit()?;
        Ok(())
    }

    /// Applies an `applied | conflict | rejected` sync receipt to `sync_outbox` and `local_intents`.
    ///
    /// - `Applied`: projects updated accepted balances, removes the outbox row (`CASCADE` clears
    ///   `local_intents`), and advances `sync_state.last_cursor`.
    /// - `Conflict` / `Rejected`: marks `sync_outbox` accordingly and sets `local_intents.active = 0`
    ///   so optimistic folding stops while preserving the row for «Por revisar».
    pub fn apply_sync_receipt(
        &mut self,
        operation_id: Uuid,
        resolution: SyncReceiptResolution,
    ) -> StorageResult<()> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let op_str = operation_id.to_string();

        let exists: Option<i64> = tx
            .query_row(
                "SELECT 1 FROM sync_outbox WHERE operation_id = ?1",
                params![op_str],
                |row| row.get(0),
            )
            .optional()?;
        if exists.is_none() {
            return Err(StorageError::NotFound {
                entity: "sync_outbox",
                id: op_str,
            });
        }

        let now = now_rfc3339_utc();
        match resolution {
            SyncReceiptResolution::Applied {
                workspace_id,
                cursor,
                updated_balances,
            } => {
                if cursor <= 0 {
                    return Err(StorageError::InvalidInput {
                        message: format!("applied sync receipt cursor must be > 0, got {cursor}"),
                    });
                }
                check_bound_workspace_in_tx(&tx, workspace_id)?;
                let intent_row: Option<(String, String)> = tx
                    .query_row(
                        "SELECT intent_kind, delta_json FROM local_intents WHERE operation_id = ?1",
                        params![op_str],
                        |row| Ok((row.get(0)?, row.get(1)?)),
                    )
                    .optional()?;
                if let Some((intent_kind, delta_raw)) = intent_row
                    && intent_kind == "stock_delta"
                {
                    let intent: StockDeltaIntent = serde_json::from_str(&delta_raw).map_err(|err| {
                        StorageError::InvalidStoredData {
                            context: "local_intents.delta_json",
                            detail: err.to_string(),
                        }
                    })?;
                    ensure_same_workspace(
                        intent.workspace_id,
                        workspace_id,
                        "sync_receipt.workspace_id",
                    )?;
                }
                for bal in &updated_balances {
                    upsert_stock_balance(&tx, workspace_id, bal)?;
                }
                tx.execute(
                    "DELETE FROM sync_outbox WHERE operation_id = ?1",
                    params![op_str],
                )?;
                upsert_sync_state(&tx, &workspace_id.to_string(), cursor, None, &now)?;
            }
            SyncReceiptResolution::Conflict {
                error_code,
                error_message,
            } => {
                validate_optional_non_blank(error_message.as_deref(), "error_message")?;
                mark_outbox_failed(
                    &tx,
                    &op_str,
                    OutboxStatus::Conflict,
                    error_code,
                    error_message.as_deref(),
                    &now,
                )?;
            }
            SyncReceiptResolution::Rejected {
                error_code,
                error_message,
            } => {
                validate_optional_non_blank(error_message.as_deref(), "error_message")?;
                mark_outbox_failed(
                    &tx,
                    &op_str,
                    OutboxStatus::Rejected,
                    error_code,
                    error_message.as_deref(),
                    &now,
                )?;
            }
        }

        tx.commit()?;
        Ok(())
    }
}

fn clear_applied_outbox_op_in_tx(
    tx: &Transaction<'_>,
    workspace_id: Uuid,
    op_id: Uuid,
) -> StorageResult<()> {
    let op_str = op_id.to_string();
    {
        let mut stmt = tx.prepare(
            "SELECT delta_json FROM local_intents WHERE operation_id = ?1 AND intent_kind = 'stock_delta'",
        )?;
        let deltas = stmt.query_map(params![&op_str], |row| row.get::<_, String>(0))?;
        for delta_res in deltas {
            let delta_json = delta_res?;
            let delta: StockDeltaIntent = serde_json::from_str(&delta_json)?;
            ensure_same_workspace(workspace_id, delta.workspace_id, "local_intents")?;
        }
    }
    tx.execute(
        "DELETE FROM sync_outbox WHERE operation_id = ?1 AND status IN ('pending', 'sending')",
        params![op_str],
    )?;
    Ok(())
}

fn apply_single_change(
    tx: &Transaction<'_>,
    ws_id: Uuid,
    ws_str: &str,
    change: &SyncChangeEntity,
) -> StorageResult<()> {
    match change {
        SyncChangeEntity::UpsertWorkspaceContext(ws) => {
            ensure_same_workspace(ws_id, ws.workspace_id, "workspace_context_view")?;
            validate_owner_permissions(ws.role, ws.permissions)?;
            upsert_workspace_context(tx, ws, ws_str)
        }
        SyncChangeEntity::UpsertLocation(loc) => upsert_location(tx, ws_id, ws_str, loc),
        SyncChangeEntity::DeleteLocation { id } => {
            delete_by_ws_and_id(tx, "locations_view", ws_str, *id)
        }
        SyncChangeEntity::UpsertCategory(cat) => upsert_category(tx, ws_id, ws_str, cat),
        SyncChangeEntity::DeleteCategory { id } => {
            delete_by_ws_and_id(tx, "categories_view", ws_str, *id)
        }
        SyncChangeEntity::UpsertSupplier(sup) => upsert_supplier(tx, ws_id, ws_str, sup),
        SyncChangeEntity::DeleteSupplier { id } => {
            delete_by_ws_and_id(tx, "suppliers_view", ws_str, *id)
        }
        SyncChangeEntity::UpsertItem(item) => upsert_item(tx, ws_id, ws_str, item),
        SyncChangeEntity::DeleteItem { id } => delete_by_ws_and_id(tx, "items_view", ws_str, *id),
        SyncChangeEntity::UpsertItemUom(uom) => upsert_item_uom(tx, ws_id, ws_str, uom),
        SyncChangeEntity::DeleteItemUom { id } => {
            delete_by_ws_and_id(tx, "item_uoms_view", ws_str, *id)
        }
        SyncChangeEntity::UpsertStockBalance(bal) => upsert_stock_balance(tx, ws_id, bal),
        SyncChangeEntity::DeleteStockBalance {
            item_id,
            location_id,
        } => {
            tx.execute(
                "DELETE FROM stock_balances_view
                 WHERE workspace_id = ?1 AND item_id = ?2 AND location_id = ?3",
                params![ws_str, item_id.to_string(), location_id.to_string()],
            )?;
            Ok(())
        }
        SyncChangeEntity::UpsertBatch(batch) => upsert_batch(tx, ws_id, ws_str, batch),
        SyncChangeEntity::DeleteBatch { id } => {
            delete_by_ws_and_id(tx, "batches_view", ws_str, *id)
        }
        SyncChangeEntity::UpsertRfidTag(tag) => upsert_rfid_tag(tx, ws_id, ws_str, tag),
        SyncChangeEntity::DeleteRfidTag { id } => {
            delete_by_ws_and_id(tx, "rfid_tags_view", ws_str, *id)
        }
        SyncChangeEntity::UpsertMovement(mv) => upsert_movement(tx, ws_id, ws_str, mv),
        SyncChangeEntity::DeleteMovement { id } => {
            delete_by_ws_and_id(tx, "movements_view", ws_str, *id)
        }
        SyncChangeEntity::UpsertRestockOrder(order) => {
            upsert_restock_order(tx, ws_id, ws_str, order)
        }
        SyncChangeEntity::DeleteRestockOrder { id } => {
            delete_by_ws_and_id(tx, "restock_orders_view", ws_str, *id)
        }
        SyncChangeEntity::UpsertRestockOrderItem(line) => {
            upsert_restock_order_item(tx, ws_id, ws_str, line)
        }
        SyncChangeEntity::DeleteRestockOrderItem { id } => {
            delete_by_ws_and_id(tx, "restock_order_items_view", ws_str, *id)
        }
        SyncChangeEntity::UpsertCycleCount(cc) => upsert_cycle_count(tx, ws_id, ws_str, cc),
        SyncChangeEntity::DeleteCycleCount { id } => {
            delete_by_ws_and_id(tx, "cycle_counts_view", ws_str, *id)
        }
        SyncChangeEntity::UpsertIncident(inc) => upsert_incident(tx, ws_id, ws_str, inc),
        SyncChangeEntity::DeleteIncident { id } => {
            delete_by_ws_and_id(tx, "incidents_view", ws_str, *id)
        }
    }
}

fn delete_by_ws_and_id(
    tx: &Transaction<'_>,
    table: &'static str,
    ws_str: &str,
    id: Uuid,
) -> StorageResult<()> {
    let sql = format!("DELETE FROM {table} WHERE workspace_id = ?1 AND id = ?2");
    tx.execute(&sql, params![ws_str, id.to_string()])?;
    Ok(())
}

fn upsert_workspace_context(
    tx: &Transaction<'_>,
    ws: &WorkspaceContextProjection,
    ws_str: &str,
) -> StorageResult<()> {
    let role_sql = enum_to_sql(&ws.role)?;
    let perms_json = serde_json::to_string(&ws.permissions)?;
    tx.execute(
        "INSERT INTO workspace_context_view (
            workspace_id, name, time_zone, default_currency, role, permissions_json, updated_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
        ON CONFLICT(workspace_id) DO UPDATE SET
            name = excluded.name,
            time_zone = excluded.time_zone,
            default_currency = excluded.default_currency,
            role = excluded.role,
            permissions_json = excluded.permissions_json,
            updated_at = excluded.updated_at",
        params![
            ws_str,
            ws.name,
            ws.time_zone,
            ws.default_currency,
            role_sql,
            perms_json,
            ws.updated_at,
        ],
    )?;
    Ok(())
}

fn clear_workspace_views(tx: &Transaction<'_>, ws_str: &str) -> StorageResult<()> {
    for table in ALL_CHILD_VIEW_TABLES {
        let sql = format!("DELETE FROM {table} WHERE workspace_id = ?1");
        tx.execute(&sql, params![ws_str])?;
    }
    Ok(())
}

fn upsert_location(
    tx: &Transaction<'_>,
    ws_id: Uuid,
    ws_str: &str,
    loc: &LocationProjection,
) -> StorageResult<()> {
    ensure_same_workspace(ws_id, loc.workspace_id, "locations_view")?;
    if let Some(x) = loc.map_x
        && !x.is_finite()
    {
        return Err(StorageError::InvalidInput {
            message: "locations_view.map_x must be finite".to_string(),
        });
    }
    if let Some(y) = loc.map_y
        && !y.is_finite()
    {
        return Err(StorageError::InvalidInput {
            message: "locations_view.map_y must be finite".to_string(),
        });
    }
    let loc_type = enum_to_sql(&loc.location_type)?;
    let loc_role = enum_to_sql(&loc.location_role)?;
    let status_sql = enum_to_sql(&loc.status)?;
    let affected = tx.execute(
        "INSERT INTO locations_view (
            id, workspace_id, parent_id, name, code, location_type, location_role,
            qr_token, rfid_epc, map_x, map_y, status, version, updated_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
        ON CONFLICT(id) DO UPDATE SET
            parent_id = excluded.parent_id,
            name = excluded.name,
            code = excluded.code,
            location_type = excluded.location_type,
            location_role = excluded.location_role,
            qr_token = excluded.qr_token,
            rfid_epc = excluded.rfid_epc,
            map_x = excluded.map_x,
            map_y = excluded.map_y,
            status = excluded.status,
            version = excluded.version,
            updated_at = excluded.updated_at
        WHERE locations_view.workspace_id = excluded.workspace_id",
        params![
            loc.id.to_string(),
            ws_str,
            loc.parent_id.map(|id| id.to_string()),
            loc.name,
            loc.code,
            loc_type,
            loc_role,
            loc.qr_token,
            loc.rfid_epc,
            loc.map_x,
            loc.map_y,
            status_sql,
            loc.version,
            loc.updated_at,
        ],
    )?;
    ensure_single_row_upserted(affected, "locations_view", loc.id)?;
    Ok(())
}

fn upsert_supplier(
    tx: &Transaction<'_>,
    ws_id: Uuid,
    ws_str: &str,
    sup: &SupplierProjection,
) -> StorageResult<()> {
    ensure_same_workspace(ws_id, sup.workspace_id, "suppliers_view")?;
    let status_sql = enum_to_sql(&sup.status)?;
    let affected = tx.execute(
        "INSERT INTO suppliers_view (
            id, workspace_id, name, phone_code, phone, email, avg_lead_time_days,
            notes, status, version, updated_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
        ON CONFLICT(id) DO UPDATE SET
            name = excluded.name,
            phone_code = excluded.phone_code,
            phone = excluded.phone,
            email = excluded.email,
            avg_lead_time_days = excluded.avg_lead_time_days,
            notes = excluded.notes,
            status = excluded.status,
            version = excluded.version,
            updated_at = excluded.updated_at
        WHERE suppliers_view.workspace_id = excluded.workspace_id",
        params![
            sup.id.to_string(),
            ws_str,
            sup.name,
            sup.phone_code,
            sup.phone,
            sup.email,
            sup.avg_lead_time_days,
            sup.notes,
            status_sql,
            sup.version,
            sup.updated_at,
        ],
    )?;
    ensure_single_row_upserted(affected, "suppliers_view", sup.id)?;
    Ok(())
}

fn upsert_item(
    tx: &Transaction<'_>,
    ws_id: Uuid,
    ws_str: &str,
    item: &ItemProjection,
) -> StorageResult<()> {
    ensure_same_workspace(ws_id, item.workspace_id, "items_view")?;
    validate_asset_fields(
        item.item_kind,
        AssetFieldsInput {
            asset_status: item.asset_status,
            has_maintenance_notes: item.maintenance_notes.is_some(),
            has_next_maintenance_date: item.next_maintenance_date.is_some(),
        },
    )?;
    if item.safety_stock_days > MAX_BASE_QTY {
        return Err(StorageError::InvalidInput {
            message: format!(
                "items_view.safety_stock_days ({}) exceeds MAX_BASE_QTY ({MAX_BASE_QTY})",
                item.safety_stock_days
            ),
        });
    }
    let has_any_amount = item.ordering_cost.is_some()
        || item.holding_cost_annual.is_some()
        || item.last_unit_cost.is_some()
        || item.last_sale_price.is_some();
    validate_currency_coherence(has_any_amount, item.currency.as_deref(), "items_view")?;
    validate_decimal_amount(item.ordering_cost.as_deref(), true, "items_view.ordering_cost")?;
    validate_decimal_amount(
        item.holding_cost_annual.as_deref(),
        false,
        "items_view.holding_cost_annual",
    )?;
    validate_decimal_amount(
        item.last_unit_cost.as_deref(),
        true,
        "items_view.last_unit_cost",
    )?;
    validate_decimal_amount(
        item.last_sale_price.as_deref(),
        true,
        "items_view.last_sale_price",
    )?;

    let custom_attrs: serde_json::Value = serde_json::from_str(&item.custom_attributes_json)?;
    if !custom_attrs.is_object() {
        return Err(StorageError::InvalidInput {
            message: "items_view.custom_attributes_json must be a JSON object".to_string(),
        });
    }

    let item_kind = enum_to_sql(&item.item_kind)?;
    let base_unit = enum_to_sql(&item.base_unit)?;
    let asset_status = item.asset_status.as_ref().map(enum_to_sql).transpose()?;
    let status_sql = enum_to_sql(&item.status)?;
    let next_maint = item
        .next_maintenance_date
        .map(|d| d.format("%Y-%m-%d").to_string());

    let affected = tx.execute(
        "INSERT INTO items_view (
            id, workspace_id, sku, barcode, qr_token, name, photo_media_id,
            template_item_code, item_kind, category, custom_attributes_json, base_unit,
            pack_size_note, min_stock, par_level, safety_stock_days,
            ordering_cost, holding_cost_annual, preferred_supplier_id, default_location_id,
            asset_status, maintenance_notes, next_maintenance_date,
            last_unit_cost, last_sale_price, currency, notes, status, version, updated_at
        ) VALUES (
            ?1, ?2, ?3, ?4, ?5, ?6, ?7,
            ?8, ?9, ?10, ?11, ?12,
            ?13, ?14, ?15, ?16,
            ?17, ?18, ?19, ?20,
            ?21, ?22, ?23,
            ?24, ?25, ?26, ?27, ?28, ?29, ?30
        )
        ON CONFLICT(id) DO UPDATE SET
            sku = excluded.sku,
            barcode = excluded.barcode,
            qr_token = excluded.qr_token,
            name = excluded.name,
            photo_media_id = excluded.photo_media_id,
            template_item_code = excluded.template_item_code,
            item_kind = excluded.item_kind,
            category = excluded.category,
            custom_attributes_json = excluded.custom_attributes_json,
            base_unit = excluded.base_unit,
            pack_size_note = excluded.pack_size_note,
            min_stock = excluded.min_stock,
            par_level = excluded.par_level,
            safety_stock_days = excluded.safety_stock_days,
            ordering_cost = excluded.ordering_cost,
            holding_cost_annual = excluded.holding_cost_annual,
            preferred_supplier_id = excluded.preferred_supplier_id,
            default_location_id = excluded.default_location_id,
            asset_status = excluded.asset_status,
            maintenance_notes = excluded.maintenance_notes,
            next_maintenance_date = excluded.next_maintenance_date,
            last_unit_cost = excluded.last_unit_cost,
            last_sale_price = excluded.last_sale_price,
            currency = excluded.currency,
            notes = excluded.notes,
            status = excluded.status,
            version = excluded.version,
            updated_at = excluded.updated_at
        WHERE items_view.workspace_id = excluded.workspace_id",
        params![
            item.id.to_string(),
            ws_str,
            item.sku,
            item.barcode,
            item.qr_token,
            item.name,
            item.photo_media_id.map(|id| id.to_string()),
            item.template_item_code,
            item_kind,
            item.category,
            item.custom_attributes_json,
            base_unit,
            item.pack_size_note,
            i64::from(item.thresholds.min_stock()),
            i64::from(item.thresholds.par_level()),
            i64::from(item.safety_stock_days),
            item.ordering_cost,
            item.holding_cost_annual,
            item.preferred_supplier_id.map(|id| id.to_string()),
            item.default_location_id.map(|id| id.to_string()),
            asset_status,
            item.maintenance_notes,
            next_maint,
            item.last_unit_cost,
            item.last_sale_price,
            item.currency,
            item.notes,
            status_sql,
            item.version,
            item.updated_at,
        ],
    )?;
    ensure_single_row_upserted(affected, "items_view", item.id)?;
    Ok(())
}

fn upsert_item_uom(
    tx: &Transaction<'_>,
    ws_id: Uuid,
    ws_str: &str,
    uom: &ItemUomProjection,
) -> StorageResult<()> {
    ensure_same_workspace(ws_id, uom.workspace_id, "item_uoms_view")?;
    if uom.factor_to_base == 0 || uom.factor_to_base > MAX_BASE_QTY {
        return Err(StorageError::InvalidInput {
            message: format!(
                "item_uoms_view.factor_to_base must be in 1..={MAX_BASE_QTY}, got {}",
                uom.factor_to_base
            ),
        });
    }
    let role_sql = enum_to_sql(&uom.usage_role)?;
    let affected = tx.execute(
        "INSERT INTO item_uoms_view (
            id, workspace_id, item_id, uom_code, uom_label, factor_to_base,
            barcode, usage_role, version, updated_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
        ON CONFLICT(id) DO UPDATE SET
            item_id = excluded.item_id,
            uom_code = excluded.uom_code,
            uom_label = excluded.uom_label,
            factor_to_base = excluded.factor_to_base,
            barcode = excluded.barcode,
            usage_role = excluded.usage_role,
            version = excluded.version,
            updated_at = excluded.updated_at
        WHERE item_uoms_view.workspace_id = excluded.workspace_id",
        params![
            uom.id.to_string(),
            ws_str,
            uom.item_id.to_string(),
            uom.uom_code,
            uom.uom_label,
            i64::from(uom.factor_to_base),
            uom.barcode,
            role_sql,
            uom.version,
            uom.updated_at,
        ],
    )?;
    ensure_single_row_upserted(affected, "item_uoms_view", uom.id)?;
    Ok(())
}

fn upsert_batch(
    tx: &Transaction<'_>,
    ws_id: Uuid,
    ws_str: &str,
    batch: &BatchProjection,
) -> StorageResult<()> {
    ensure_same_workspace(ws_id, batch.workspace_id, "batches_view")?;
    let validated = FefoBatch::new(
        batch.id,
        batch.expires_at,
        batch.qty_remaining,
        batch.status,
    )?;
    let status_sql = enum_to_sql(&validated.status())?;
    let affected = tx.execute(
        "INSERT INTO batches_view (
            id, workspace_id, item_id, location_id, batch_code, expires_at,
            qty_remaining, status, quarantine_reason, version, updated_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
        ON CONFLICT(id) DO UPDATE SET
            item_id = excluded.item_id,
            location_id = excluded.location_id,
            batch_code = excluded.batch_code,
            expires_at = excluded.expires_at,
            qty_remaining = excluded.qty_remaining,
            status = excluded.status,
            quarantine_reason = excluded.quarantine_reason,
            version = excluded.version,
            updated_at = excluded.updated_at
        WHERE batches_view.workspace_id = excluded.workspace_id",
        params![
            validated.id().to_string(),
            ws_str,
            batch.item_id.to_string(),
            batch.location_id.to_string(),
            batch.batch_code,
            validated.expires_at().format("%Y-%m-%d").to_string(),
            i64::from(validated.qty_remaining()),
            status_sql,
            batch.quarantine_reason,
            batch.version,
            batch.updated_at,
        ],
    )?;
    ensure_single_row_upserted(affected, "batches_view", validated.id())?;
    Ok(())
}

fn upsert_rfid_tag(
    tx: &Transaction<'_>,
    ws_id: Uuid,
    ws_str: &str,
    tag: &RfidTagProjection,
) -> StorageResult<()> {
    ensure_same_workspace(ws_id, tag.workspace_id, "rfid_tags_view")?;
    let valid_target = match tag.target_type {
        RfidTargetType::ItemUnit | RfidTargetType::ReusableAsset => {
            tag.item_id.is_some() && tag.batch_id.is_none() && tag.item_uom_id.is_none()
        }
        RfidTargetType::ItemUomPack => tag.item_id.is_some() && tag.item_uom_id.is_some(),
        RfidTargetType::Batch => tag.item_id.is_some() && tag.batch_id.is_some(),
        RfidTargetType::Location => tag.location_id.is_some() && tag.item_id.is_none(),
    };
    if !valid_target {
        return Err(StorageError::InvalidInput {
            message: format!(
                "rfid_tags_view target_type {:?} violates foreign-key target constraints",
                tag.target_type
            ),
        });
    }
    let tag_type = enum_to_sql(&tag.tag_type)?;
    let target_type = enum_to_sql(&tag.target_type)?;
    let status_sql = enum_to_sql(&tag.status)?;
    let affected = tx.execute(
        "INSERT INTO rfid_tags_view (
            id, workspace_id, epc, tid, tag_type, target_type,
            item_id, item_uom_id, batch_id, location_id,
            status, assigned_at, last_seen_at, version, updated_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
        ON CONFLICT(id) DO UPDATE SET
            epc = excluded.epc,
            tid = excluded.tid,
            tag_type = excluded.tag_type,
            target_type = excluded.target_type,
            item_id = excluded.item_id,
            item_uom_id = excluded.item_uom_id,
            batch_id = excluded.batch_id,
            location_id = excluded.location_id,
            status = excluded.status,
            assigned_at = excluded.assigned_at,
            last_seen_at = excluded.last_seen_at,
            version = excluded.version,
            updated_at = excluded.updated_at
        WHERE rfid_tags_view.workspace_id = excluded.workspace_id",
        params![
            tag.id.to_string(),
            ws_str,
            tag.epc,
            tag.tid,
            tag_type,
            target_type,
            tag.item_id.map(|id| id.to_string()),
            tag.item_uom_id.map(|id| id.to_string()),
            tag.batch_id.map(|id| id.to_string()),
            tag.location_id.map(|id| id.to_string()),
            status_sql,
            tag.assigned_at,
            tag.last_seen_at,
            tag.version,
            tag.updated_at,
        ],
    )?;
    ensure_single_row_upserted(affected, "rfid_tags_view", tag.id)?;
    Ok(())
}

fn upsert_movement(
    tx: &Transaction<'_>,
    ws_id: Uuid,
    ws_str: &str,
    mv: &MovementProjection,
) -> StorageResult<()> {
    ensure_same_workspace(ws_id, mv.workspace_id, "movements_view")?;
    if mv.qty_before > MAX_BASE_QTY || mv.qty_after > MAX_BASE_QTY {
        return Err(StorageError::QuantityOverflow {
            item_id: mv.item_id,
            location_id: mv.location_id,
            resulting_qty: i64::from(mv.qty_after.max(mv.qty_before)),
        });
    }
    let expected_after = i64::from(mv.qty_before) + i64::from(mv.qty_delta);
    if expected_after != i64::from(mv.qty_after) {
        return Err(StorageError::InvalidInput {
            message: format!(
                "movements_view qty_after ({}) != qty_before ({}) + qty_delta ({})",
                mv.qty_after, mv.qty_before, mv.qty_delta
            ),
        });
    }
    let valid_delta = match mv.movement_kind {
        MovementKind::AssetStatusChange => mv.qty_delta == 0,
        _ => mv.qty_delta != 0,
    };
    if !valid_delta {
        return Err(StorageError::InvalidInput {
            message: format!(
                "movements_view invalid qty_delta {} for {:?}",
                mv.qty_delta, mv.movement_kind
            ),
        });
    }
    if mv.actor_user_id.is_none() && mv.integration_token_id.is_none() {
        return Err(StorageError::InvalidInput {
            message: "movements_view requires actor_user_id or integration_token_id".to_string(),
        });
    }
    let has_price = mv.unit_cost.is_some() || mv.unit_sale_price.is_some();
    validate_currency_coherence(has_price, mv.currency.as_deref(), "movements_view")?;
    validate_decimal_amount(mv.unit_cost.as_deref(), true, "movements_view.unit_cost")?;
    validate_decimal_amount(
        mv.unit_sale_price.as_deref(),
        true,
        "movements_view.unit_sale_price",
    )?;

    let kind_sql = enum_to_sql(&mv.movement_kind)?;
    let method_sql = enum_to_sql(&mv.capture_method)?;
    let affected = tx.execute(
        "INSERT INTO movements_view (
            id, workspace_id, item_id, location_id, target_location_id, batch_id,
            rfid_tag_id, restock_order_id, cycle_count_id, scan_session_id,
            movement_kind, capture_method, qty_delta, qty_before, qty_after,
            unit_cost, unit_sale_price, currency, reason, actor_user_id,
            integration_token_id, operation_id, occurred_at, created_at
        ) VALUES (
            ?1, ?2, ?3, ?4, ?5, ?6,
            ?7, ?8, ?9, ?10,
            ?11, ?12, ?13, ?14, ?15,
            ?16, ?17, ?18, ?19, ?20,
            ?21, ?22, ?23, ?24
        )
        ON CONFLICT(id) DO UPDATE SET
            item_id = excluded.item_id,
            location_id = excluded.location_id,
            target_location_id = excluded.target_location_id,
            batch_id = excluded.batch_id,
            rfid_tag_id = excluded.rfid_tag_id,
            restock_order_id = excluded.restock_order_id,
            cycle_count_id = excluded.cycle_count_id,
            scan_session_id = excluded.scan_session_id,
            movement_kind = excluded.movement_kind,
            capture_method = excluded.capture_method,
            qty_delta = excluded.qty_delta,
            qty_before = excluded.qty_before,
            qty_after = excluded.qty_after,
            unit_cost = excluded.unit_cost,
            unit_sale_price = excluded.unit_sale_price,
            currency = excluded.currency,
            reason = excluded.reason,
            actor_user_id = excluded.actor_user_id,
            integration_token_id = excluded.integration_token_id,
            operation_id = excluded.operation_id,
            occurred_at = excluded.occurred_at,
            created_at = excluded.created_at
        WHERE movements_view.workspace_id = excluded.workspace_id",
        params![
            mv.id.to_string(),
            ws_str,
            mv.item_id.to_string(),
            mv.location_id.to_string(),
            mv.target_location_id.map(|id| id.to_string()),
            mv.batch_id.map(|id| id.to_string()),
            mv.rfid_tag_id.map(|id| id.to_string()),
            mv.restock_order_id.map(|id| id.to_string()),
            mv.cycle_count_id.map(|id| id.to_string()),
            mv.scan_session_id.map(|id| id.to_string()),
            kind_sql,
            method_sql,
            i64::from(mv.qty_delta),
            i64::from(mv.qty_before),
            i64::from(mv.qty_after),
            mv.unit_cost,
            mv.unit_sale_price,
            mv.currency,
            mv.reason,
            mv.actor_user_id.map(|id| id.to_string()),
            mv.integration_token_id.map(|id| id.to_string()),
            mv.operation_id.map(|id| id.to_string()),
            mv.occurred_at,
            mv.created_at,
        ],
    )?;
    ensure_single_row_upserted(affected, "movements_view", mv.id)?;
    Ok(())
}

fn upsert_restock_order(
    tx: &Transaction<'_>,
    ws_id: Uuid,
    ws_str: &str,
    order: &RestockOrderProjection,
) -> StorageResult<()> {
    ensure_same_workspace(ws_id, order.workspace_id, "restock_orders_view")?;
    let status_sql = enum_to_sql(&order.status)?;
    let blind_int: i64 = i64::from(order.blind_receiving);
    let affected = tx.execute(
        "INSERT INTO restock_orders_view (
            id, workspace_id, supplier_id, status, blind_receiving, notes,
            ordered_at, received_at, created_by_user_id, version, updated_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
        ON CONFLICT(id) DO UPDATE SET
            supplier_id = excluded.supplier_id,
            status = excluded.status,
            blind_receiving = excluded.blind_receiving,
            notes = excluded.notes,
            ordered_at = excluded.ordered_at,
            received_at = excluded.received_at,
            created_by_user_id = excluded.created_by_user_id,
            version = excluded.version,
            updated_at = excluded.updated_at
        WHERE restock_orders_view.workspace_id = excluded.workspace_id",
        params![
            order.id.to_string(),
            ws_str,
            order.supplier_id.map(|id| id.to_string()),
            status_sql,
            blind_int,
            order.notes,
            order.ordered_at,
            order.received_at,
            order.created_by_user_id.map(|id| id.to_string()),
            order.version,
            order.updated_at,
        ],
    )?;
    ensure_single_row_upserted(affected, "restock_orders_view", order.id)?;
    Ok(())
}

fn upsert_restock_order_item(
    tx: &Transaction<'_>,
    ws_id: Uuid,
    ws_str: &str,
    line: &RestockOrderItemProjection,
) -> StorageResult<()> {
    ensure_same_workspace(ws_id, line.workspace_id, "restock_order_items_view")?;
    if line.requested_qty == 0 || line.requested_qty > MAX_BASE_QTY {
        return Err(StorageError::InvalidInput {
            message: format!(
                "restock_order_items_view.requested_qty must be in 1..={MAX_BASE_QTY}, got {}",
                line.requested_qty
            ),
        });
    }
    if line.counted_qty.is_some_and(|q| q > MAX_BASE_QTY) {
        return Err(StorageError::InvalidInput {
            message: format!(
                "restock_order_items_view.counted_qty exceeds MAX_BASE_QTY ({MAX_BASE_QTY})"
            ),
        });
    }
    if line.received_qty > MAX_BASE_QTY {
        return Err(StorageError::InvalidInput {
            message: format!(
                "restock_order_items_view.received_qty ({}) exceeds MAX_BASE_QTY ({MAX_BASE_QTY})",
                line.received_qty
            ),
        });
    }
    validate_currency_coherence(
        line.unit_cost.is_some(),
        line.currency.as_deref(),
        "restock_order_items_view",
    )?;
    validate_decimal_amount(
        line.unit_cost.as_deref(),
        true,
        "restock_order_items_view.unit_cost",
    )?;
    let expires = line.expires_at.map(|d| d.format("%Y-%m-%d").to_string());
    let affected = tx.execute(
        "INSERT INTO restock_order_items_view (
            id, workspace_id, order_id, item_id, destination_location_id,
            requested_qty, counted_qty, received_qty, discrepancy_qty,
            unit_cost, currency, batch_code, expires_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
        ON CONFLICT(id) DO UPDATE SET
            order_id = excluded.order_id,
            item_id = excluded.item_id,
            destination_location_id = excluded.destination_location_id,
            requested_qty = excluded.requested_qty,
            counted_qty = excluded.counted_qty,
            received_qty = excluded.received_qty,
            discrepancy_qty = excluded.discrepancy_qty,
            unit_cost = excluded.unit_cost,
            currency = excluded.currency,
            batch_code = excluded.batch_code,
            expires_at = excluded.expires_at
        WHERE restock_order_items_view.workspace_id = excluded.workspace_id",
        params![
            line.id.to_string(),
            ws_str,
            line.order_id.to_string(),
            line.item_id.to_string(),
            line.destination_location_id.map(|id| id.to_string()),
            i64::from(line.requested_qty),
            line.counted_qty.map(i64::from),
            i64::from(line.received_qty),
            line.discrepancy_qty.map(i64::from),
            line.unit_cost,
            line.currency,
            line.batch_code,
            expires,
        ],
    )?;
    ensure_single_row_upserted(affected, "restock_order_items_view", line.id)?;
    Ok(())
}

fn upsert_cycle_count(
    tx: &Transaction<'_>,
    ws_id: Uuid,
    ws_str: &str,
    cc: &CycleCountProjection,
) -> StorageResult<()> {
    ensure_same_workspace(ws_id, cc.workspace_id, "cycle_counts_view")?;
    let scope_sql = enum_to_sql(&cc.abc_scope)?;
    let status_sql = enum_to_sql(&cc.status)?;
    let affected = tx.execute(
        "INSERT INTO cycle_counts_view (
            id, workspace_id, location_id, abc_scope, status,
            started_by_user_id, completed_at, version, updated_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
        ON CONFLICT(id) DO UPDATE SET
            location_id = excluded.location_id,
            abc_scope = excluded.abc_scope,
            status = excluded.status,
            started_by_user_id = excluded.started_by_user_id,
            completed_at = excluded.completed_at,
            version = excluded.version,
            updated_at = excluded.updated_at
        WHERE cycle_counts_view.workspace_id = excluded.workspace_id",
        params![
            cc.id.to_string(),
            ws_str,
            cc.location_id.map(|id| id.to_string()),
            scope_sql,
            status_sql,
            cc.started_by_user_id.map(|id| id.to_string()),
            cc.completed_at,
            cc.version,
            cc.updated_at,
        ],
    )?;
    ensure_single_row_upserted(affected, "cycle_counts_view", cc.id)?;
    Ok(())
}

fn upsert_category(
    tx: &Transaction<'_>,
    ws_id: Uuid,
    ws_str: &str,
    cat: &CategoryProjection,
) -> StorageResult<()> {
    ensure_same_workspace(ws_id, cat.workspace_id, "categories_view")?;
    let status_sql = enum_to_sql(&cat.status)?;
    let affected = tx.execute(
        "INSERT INTO categories_view (
            id, workspace_id, name, status, version, created_at, updated_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
        ON CONFLICT(id) DO UPDATE SET
            name = excluded.name,
            status = excluded.status,
            version = excluded.version,
            created_at = excluded.created_at,
            updated_at = excluded.updated_at
        WHERE categories_view.workspace_id = excluded.workspace_id",
        params![
            cat.id.to_string(),
            ws_str,
            cat.name,
            status_sql,
            cat.version,
            cat.created_at,
            cat.updated_at,
        ],
    )?;
    ensure_single_row_upserted(affected, "categories_view", cat.id)?;
    Ok(())
}

fn upsert_incident(
    tx: &Transaction<'_>,
    ws_id: Uuid,
    ws_str: &str,
    inc: &IncidentProjection,
) -> StorageResult<()> {
    ensure_same_workspace(ws_id, inc.workspace_id, "incidents_view")?;
    let type_sql = enum_to_sql(&inc.incident_type)?;
    let status_sql = enum_to_sql(&inc.status)?;
    let affected = tx.execute(
        "INSERT INTO incidents_view (
            id, workspace_id, incident_type, item_id, location_id, restock_order_id,
            batch_id, scan_session_id, unknown_epc, photo_media_id, notes, status,
            actor_user_id, resolved_by_user_id, created_at, resolved_at, resolution_note
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)
        ON CONFLICT(id) DO UPDATE SET
            incident_type = excluded.incident_type,
            item_id = excluded.item_id,
            location_id = excluded.location_id,
            restock_order_id = excluded.restock_order_id,
            batch_id = excluded.batch_id,
            scan_session_id = excluded.scan_session_id,
            unknown_epc = excluded.unknown_epc,
            photo_media_id = excluded.photo_media_id,
            notes = excluded.notes,
            status = excluded.status,
            actor_user_id = excluded.actor_user_id,
            resolved_by_user_id = excluded.resolved_by_user_id,
            created_at = excluded.created_at,
            resolved_at = excluded.resolved_at,
            resolution_note = excluded.resolution_note
        WHERE incidents_view.workspace_id = excluded.workspace_id",
        params![
            inc.id.to_string(),
            ws_str,
            type_sql,
            inc.item_id.map(|id| id.to_string()),
            inc.location_id.map(|id| id.to_string()),
            inc.restock_order_id.map(|id| id.to_string()),
            inc.batch_id.map(|id| id.to_string()),
            inc.scan_session_id.map(|id| id.to_string()),
            inc.unknown_epc,
            inc.photo_media_id.map(|id| id.to_string()),
            inc.notes,
            status_sql,
            inc.actor_user_id.map(|id| id.to_string()),
            inc.resolved_by_user_id.map(|id| id.to_string()),
            inc.created_at,
            inc.resolved_at,
            inc.resolution_note,
        ],
    )?;
    ensure_single_row_upserted(affected, "incidents_view", inc.id)?;
    Ok(())
}

fn upsert_sync_state(
    tx: &Transaction<'_>,
    ws_str: &str,
    cursor: i64,
    snapshot_at: Option<&str>,
    sync_at: &str,
) -> StorageResult<()> {
    tx.execute(
        "INSERT INTO sync_state (workspace_id, last_cursor, last_snapshot_at, last_sync_at)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(workspace_id) DO UPDATE SET
            last_cursor = CASE
                WHEN excluded.last_snapshot_at IS NOT NULL THEN excluded.last_cursor
                ELSE MAX(sync_state.last_cursor, excluded.last_cursor)
            END,
            last_snapshot_at = COALESCE(excluded.last_snapshot_at, sync_state.last_snapshot_at),
            last_sync_at = excluded.last_sync_at",
        params![ws_str, cursor, snapshot_at, sync_at],
    )?;
    Ok(())
}

fn validate_currency_coherence(
    has_amount: bool,
    currency: Option<&str>,
    context: &'static str,
) -> StorageResult<()> {
    match (has_amount, currency) {
        (false, None) => Ok(()),
        (true, Some(cur))
            if cur.len() == 3 && cur.bytes().all(|b| b.is_ascii_uppercase()) =>
        {
            Ok(())
        }
        _ => Err(StorageError::InvalidInput {
            message: format!(
                "{context} monetary amounts and 3-letter uppercase currency must be coherent"
            ),
        }),
    }
}

fn validate_decimal_amount(
    value: Option<&str>,
    allow_zero: bool,
    field: &'static str,
) -> StorageResult<()> {
    let Some(raw) = value else {
        return Ok(());
    };
    let Some((int_part, frac_part)) = raw.split_once('.') else {
        return Err(StorageError::InvalidInput {
            message: format!("{field} must be an exact 2-decimal string (e.g. '12.50'), got '{raw}'"),
        });
    };
    if int_part.is_empty()
        || int_part.len() > 10
        || !int_part.bytes().all(|b| b.is_ascii_digit())
        || frac_part.len() != 2
        || !frac_part.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(StorageError::InvalidInput {
            message: format!("{field} must be numeric(12, 2) >= 0, got '{raw}'"),
        });
    }
    if !allow_zero && int_part.bytes().all(|b| b == b'0') && frac_part == "00" {
        return Err(StorageError::InvalidInput {
            message: format!("{field} must be strictly > 0.00"),
        });
    }
    Ok(())
}

fn ensure_single_row_upserted(
    affected: usize,
    table: &'static str,
    id: Uuid,
) -> StorageResult<()> {
    if affected == 0 {
        return Err(StorageError::InvalidInput {
            message: format!(
                "cannot upsert {table} row {id}: existing row belongs to another workspace"
            ),
        });
    }
    Ok(())
}

fn ensure_same_workspace(
    expected: Uuid,
    actual: Uuid,
    context: &'static str,
) -> StorageResult<()> {
    if expected != actual {
        return Err(StorageError::InvalidInput {
            message: format!(
                "{context} workspace mismatch: expected {expected}, got {actual}"
            ),
        });
    }
    Ok(())
}

fn upsert_stock_balance(
    tx: &Transaction<'_>,
    ws_id: Uuid,
    bal: &StockBalanceProjection,
) -> StorageResult<()> {
    ensure_same_workspace(ws_id, bal.workspace_id, "stock_balances_view")?;
    if bal.qty_on_hand > MAX_BASE_QTY {
        return Err(StorageError::QuantityOverflow {
            item_id: bal.item_id,
            location_id: bal.location_id,
            resulting_qty: i64::from(bal.qty_on_hand),
        });
    }
    tx.execute(
        "INSERT INTO stock_balances_view (
            workspace_id, item_id, location_id, qty_on_hand, updated_at
        ) VALUES (?1, ?2, ?3, ?4, ?5)
        ON CONFLICT(workspace_id, item_id, location_id) DO UPDATE SET
            qty_on_hand = excluded.qty_on_hand,
            updated_at = excluded.updated_at",
        params![
            bal.workspace_id.to_string(),
            bal.item_id.to_string(),
            bal.location_id.to_string(),
            i64::from(bal.qty_on_hand),
            bal.updated_at,
        ],
    )?;
    Ok(())
}

fn validate_optional_non_blank(value: Option<&str>, field: &'static str) -> StorageResult<()> {
    if let Some(text) = value
        && text.trim().is_empty()
    {
        return Err(StorageError::InvalidInput {
            message: format!("{field} cannot be blank when provided"),
        });
    }
    Ok(())
}

fn mark_outbox_failed(
    tx: &Transaction<'_>,
    op_str: &str,
    status: OutboxStatus,
    error_code: ApiErrorCode,
    error_message: Option<&str>,
    now: &str,
) -> StorageResult<()> {
    let status_sql = enum_to_sql(&status)?;
    let error_code_sql = enum_to_sql(&error_code)?;
    tx.execute(
        "UPDATE sync_outbox
         SET status = ?2,
             error_code = ?3,
             error_message = ?4,
             attempts = attempts + 1,
             updated_at = ?5
         WHERE operation_id = ?1",
        params![op_str, status_sql, error_code_sql, error_message, now],
    )?;
    tx.execute(
        "UPDATE local_intents SET active = 0 WHERE operation_id = ?1",
        params![op_str],
    )?;
    Ok(())
}
