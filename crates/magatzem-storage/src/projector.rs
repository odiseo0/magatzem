use chrono::NaiveDate;
use magatzem_core::{
    ApiErrorCode, AssetFieldsInput, AssetStatus, BatchStatus, CountingUnit, FefoBatch, ItemKind,
    LocationRole, LocationType, MAX_BASE_QTY, OutboxStatus, StockThresholds, WorkspacePermissions,
    WorkspaceRole, validate_asset_fields, validate_owner_permissions,
};
use rusqlite::{OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::db::{Storage, enum_to_sql, now_rfc3339_utc};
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
    pub preferred_supplier_id: Option<Uuid>,
    pub default_location_id: Option<Uuid>,
    pub asset_status: Option<AssetStatus>,
    pub maintenance_notes: Option<String>,
    pub next_maintenance_date: Option<NaiveDate>,
    pub notes: Option<String>,
    pub status: EntityStatus,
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

/// Incident row projected into `incidents_view`.
#[derive(Debug, Clone, PartialEq, Eq)]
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
    pub status: IncidentStatus,
    pub created_at: String,
    pub resolved_at: Option<String>,
}

/// Authoritative workspace snapshot projected into `*_view` tables.
#[derive(Debug, Clone, PartialEq)]
pub struct SnapshotProjection {
    pub workspace: WorkspaceContextProjection,
    pub cursor: i64,
    pub snapshot_at: String,
    pub locations: Vec<LocationProjection>,
    pub suppliers: Vec<SupplierProjection>,
    pub items: Vec<ItemProjection>,
    pub stock_balances: Vec<StockBalanceProjection>,
    pub batches: Vec<BatchProjection>,
    pub incidents: Vec<IncidentProjection>,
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

const ALL_CHILD_VIEW_TABLES: [&str; 12] = [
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
    "locations_view",
];

impl Storage {
    /// Projects an authoritative workspace snapshot into `*_view` and `sync_state` atomically.
    ///
    /// Preserves pending `sync_outbox`, `local_intents`, and `media_cache_queue` rows untouched.
    pub fn apply_snapshot(&mut self, snapshot: &SnapshotProjection) -> StorageResult<()> {
        if snapshot.cursor < 0 {
            return Err(StorageError::InvalidInput {
                message: format!("snapshot cursor must be >= 0, got {}", snapshot.cursor),
            });
        }
        validate_owner_permissions(snapshot.workspace.role, snapshot.workspace.permissions)?;

        let ws_id = snapshot.workspace.workspace_id;
        let ws_str = ws_id.to_string();

        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;

        project_workspace_context(&tx, &snapshot.workspace, &ws_str)?;
        clear_workspace_views(&tx, &ws_str)?;
        project_locations(&tx, ws_id, &ws_str, &snapshot.locations)?;
        project_suppliers(&tx, ws_id, &ws_str, &snapshot.suppliers)?;
        project_items(&tx, ws_id, &ws_str, &snapshot.items)?;
        for bal in &snapshot.stock_balances {
            ensure_same_workspace(ws_id, bal.workspace_id, "stock_balances_view")?;
            upsert_stock_balance(&tx, bal)?;
        }
        project_batches(&tx, ws_id, &ws_str, &snapshot.batches)?;
        project_incidents(&tx, ws_id, &ws_str, &snapshot.incidents)?;
        upsert_sync_state(&tx, &ws_str, snapshot.cursor, &snapshot.snapshot_at)?;

        tx.commit()?;
        Ok(())
    }

    /// Updates `workspace_context_view` atomically inside `BEGIN IMMEDIATE` (for example on
    /// incremental permission/context sync updates).
    pub fn apply_workspace_context(&mut self, ws: &WorkspaceContextProjection) -> StorageResult<()> {
        validate_owner_permissions(ws.role, ws.permissions)?;
        let ws_str = ws.workspace_id.to_string();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        project_workspace_context(&tx, ws, &ws_str)?;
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
                    ensure_same_workspace(workspace_id, bal.workspace_id, "stock_balances_view")?;
                    upsert_stock_balance(&tx, bal)?;
                }
                tx.execute(
                    "DELETE FROM sync_outbox WHERE operation_id = ?1",
                    params![op_str],
                )?;
                tx.execute(
                    "INSERT INTO sync_state (workspace_id, last_cursor, last_snapshot_at, last_sync_at)
                     VALUES (?1, ?2, NULL, ?3)
                     ON CONFLICT(workspace_id) DO UPDATE SET
                        last_cursor = MAX(sync_state.last_cursor, excluded.last_cursor),
                        last_sync_at = excluded.last_sync_at",
                    params![workspace_id.to_string(), cursor, now],
                )?;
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

fn project_workspace_context(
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

fn project_locations(
    tx: &Transaction<'_>,
    ws_id: Uuid,
    ws_str: &str,
    locations: &[LocationProjection],
) -> StorageResult<()> {
    for loc in locations {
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
        tx.execute(
            "INSERT INTO locations_view (
                id, workspace_id, parent_id, name, code, location_type, location_role,
                qr_token, rfid_epc, map_x, map_y, status, version, updated_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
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
    }
    Ok(())
}

fn project_suppliers(
    tx: &Transaction<'_>,
    ws_id: Uuid,
    ws_str: &str,
    suppliers: &[SupplierProjection],
) -> StorageResult<()> {
    for sup in suppliers {
        ensure_same_workspace(ws_id, sup.workspace_id, "suppliers_view")?;
        let status_sql = enum_to_sql(&sup.status)?;
        tx.execute(
            "INSERT INTO suppliers_view (
                id, workspace_id, name, phone_code, phone, email, avg_lead_time_days,
                notes, status, version, updated_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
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
    }
    Ok(())
}

fn project_items(
    tx: &Transaction<'_>,
    ws_id: Uuid,
    ws_str: &str,
    items: &[ItemProjection],
) -> StorageResult<()> {
    for item in items {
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

        tx.execute(
            "INSERT INTO items_view (
                id, workspace_id, sku, barcode, qr_token, name, photo_media_id,
                template_item_code, item_kind, category, custom_attributes_json, base_unit,
                pack_size_note, min_stock, par_level, safety_stock_days,
                preferred_supplier_id, default_location_id, asset_status, maintenance_notes,
                next_maintenance_date, notes, status, version, updated_at
            ) VALUES (
                ?1, ?2, ?3, ?4, ?5, ?6, ?7,
                ?8, ?9, ?10, ?11, ?12,
                ?13, ?14, ?15, ?16,
                ?17, ?18, ?19, ?20,
                ?21, ?22, ?23, ?24, ?25
            )",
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
                item.preferred_supplier_id.map(|id| id.to_string()),
                item.default_location_id.map(|id| id.to_string()),
                asset_status,
                item.maintenance_notes,
                next_maint,
                item.notes,
                status_sql,
                item.version,
                item.updated_at,
            ],
        )?;
    }
    Ok(())
}

fn project_batches(
    tx: &Transaction<'_>,
    ws_id: Uuid,
    ws_str: &str,
    batches: &[BatchProjection],
) -> StorageResult<()> {
    for batch in batches {
        ensure_same_workspace(ws_id, batch.workspace_id, "batches_view")?;
        let validated = FefoBatch::new(
            batch.id,
            batch.expires_at,
            batch.qty_remaining,
            batch.status,
        )?;
        let status_sql = enum_to_sql(&validated.status())?;
        tx.execute(
            "INSERT INTO batches_view (
                id, workspace_id, item_id, location_id, batch_code, expires_at,
                qty_remaining, status, quarantine_reason, version, updated_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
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
    }
    Ok(())
}

fn project_incidents(
    tx: &Transaction<'_>,
    ws_id: Uuid,
    ws_str: &str,
    incidents: &[IncidentProjection],
) -> StorageResult<()> {
    for inc in incidents {
        ensure_same_workspace(ws_id, inc.workspace_id, "incidents_view")?;
        let type_sql = enum_to_sql(&inc.incident_type)?;
        let status_sql = enum_to_sql(&inc.status)?;
        tx.execute(
            "INSERT INTO incidents_view (
                id, workspace_id, incident_type, item_id, location_id, restock_order_id,
                batch_id, scan_session_id, unknown_epc, photo_media_id, notes, status,
                created_at, resolved_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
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
                inc.created_at,
                inc.resolved_at,
            ],
        )?;
    }
    Ok(())
}

fn upsert_sync_state(
    tx: &Transaction<'_>,
    ws_str: &str,
    cursor: i64,
    snapshot_at: &str,
) -> StorageResult<()> {
    tx.execute(
        "INSERT INTO sync_state (workspace_id, last_cursor, last_snapshot_at, last_sync_at)
         VALUES (?1, ?2, ?3, ?3)
         ON CONFLICT(workspace_id) DO UPDATE SET
            last_cursor = excluded.last_cursor,
            last_snapshot_at = excluded.last_snapshot_at,
            last_sync_at = excluded.last_sync_at",
        params![ws_str, cursor, snapshot_at],
    )?;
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

fn upsert_stock_balance(tx: &Transaction<'_>, bal: &StockBalanceProjection) -> StorageResult<()> {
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
