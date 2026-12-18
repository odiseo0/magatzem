use std::collections::{HashMap, HashSet};

use chrono::NaiveDate;
use magatzem_core::{
    ApiErrorCode, BatchStatus, CountingUnit, ExpiryBand, ItemKind, OutboxStatus, StockStatus,
    StockThresholds, classify_expiry_band, derive_stock_status, suggested_restock_qty,
};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use uuid::Uuid;

use crate::db::{
    Storage, enum_from_sql, fold_qty_u32, load_workspace_permissions, parse_base_qty, parse_uuid,
};
use crate::error::{StorageError, StorageResult};
use crate::media_queue::{MediaCacheRecord, map_media_row};
use crate::outbox::{StockDeltaIntent, read_folded_balance_parts};

/// Folded stock balance combining accepted `stock_balances_view` and active `local_intents`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FoldedBalance {
    pub accepted_qty: u32,
    pub pending_delta: i64,
    pub folded_qty: u32,
}

/// Filter parameters for querying the Daily Status Dashboard (`Tablero de Estado Diario`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DashboardQuery {
    pub workspace_id: Uuid,
    pub local_civil_date: NaiveDate,
    pub location_id: Option<Uuid>,
    pub item_kind: Option<ItemKind>,
    pub search: Option<String>,
}

/// Actionable top-band counts across the workspace (`docs/api-v1.md` §2.4).
///
/// Note: per `docs/database-schema.md` §4, each SQLite DB belongs to a single workspace/device,
/// so `pending_review_count` and `failed_media_count` reflect the local `sync_outbox` and
/// `media_cache_queue` tables for this store.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AlertSummary {
    pub out_of_stock_count: usize,
    pub low_stock_count: usize,
    pub expired_count: usize,
    pub expiring_30d_count: usize,
    pub open_incidents_count: usize,
    pub pending_review_count: usize,
    pub failed_media_count: usize,
}

/// Single folded item-location row rendered by the Daily Status Dashboard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DashboardItemRow {
    pub item_id: Uuid,
    pub sku: Option<String>,
    pub barcode: Option<String>,
    pub name: String,
    pub item_kind: ItemKind,
    pub category: String,
    pub base_unit: CountingUnit,
    pub location_id: Option<Uuid>,
    pub location_name: Option<String>,
    pub accepted_qty: u32,
    pub pending_delta: i64,
    pub folded_qty: u32,
    pub item_total_folded_qty: u32,
    pub min_stock: u32,
    pub par_level: u32,
    pub stock_status: StockStatus,
    pub suggested_restock_qty: u32,
    pub has_expired_batch: bool,
    pub has_expiring_30d_batch: bool,
    pub preferred_supplier_id: Option<Uuid>,
}

/// Full Daily Status Dashboard read result (`alerts` across workspace + filtered `items`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DashboardSnapshot {
    pub alerts: AlertSummary,
    pub items: Vec<DashboardItemRow>,
}

/// Complete single-snapshot desktop dashboard bundle (`workspace_name`, `locations`, `snapshot`, `pending_review`, `failed_media`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DashboardBundle {
    pub workspace_name: String,
    pub locations: Vec<(Uuid, String)>,
    pub snapshot: DashboardSnapshot,
    pub pending_review: Vec<PendingReviewEntry>,
    pub failed_media: Vec<MediaCacheRecord>,
}

/// Sync conflict or rejection surfaced in the «Por revisar» tray.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingReviewEntry {
    pub operation_id: Uuid,
    pub action: String,
    pub entity_type: String,
    pub entity_id: String,
    pub status: OutboxStatus,
    pub error_code: Option<ApiErrorCode>,
    pub error_message: Option<String>,
    pub attempts: i64,
    pub intent_active: Option<bool>,
    pub created_at: String,
    pub updated_at: String,
}

/// Persisted sync cursor state for a workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncCursorState {
    pub workspace_id: Uuid,
    pub last_cursor: i64,
    pub last_snapshot_at: Option<String>,
    pub last_sync_at: Option<String>,
}

struct ActiveItemMeta {
    item_id: Uuid,
    sku: Option<String>,
    barcode: Option<String>,
    name: String,
    item_kind: ItemKind,
    category: String,
    base_unit: CountingUnit,
    thresholds: StockThresholds,
    preferred_supplier_id: Option<Uuid>,
    default_location_id: Option<Uuid>,
}

impl Storage {
    /// Returns accepted, pending delta, and folded quantity for `(workspace_id, item_id, location_id)`
    /// within a single consistent SQLite WAL snapshot transaction.
    ///
    /// Source: https://docs.rs/rusqlite/0.44.0/rusqlite/struct.Transaction.html#method.new_unchecked
    pub fn folded_balance_at(
        &self,
        workspace_id: Uuid,
        item_id: Uuid,
        location_id: Uuid,
    ) -> StorageResult<FoldedBalance> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Deferred)?;
        let (accepted_qty, pending_delta, folded_qty) =
            read_folded_balance_parts(&tx, workspace_id, item_id, location_id)?;
        Ok(FoldedBalance {
            accepted_qty,
            pending_delta,
            folded_qty,
        })
    }

    /// Returns `true` when `local_intents` still contains a row for `operation_id`.
    pub fn has_local_intent(&self, operation_id: Uuid) -> StorageResult<bool> {
        let found: Option<i64> = self
            .conn
            .query_row(
                "SELECT 1 FROM local_intents WHERE operation_id = ?1",
                params![operation_id.to_string()],
                |row| row.get(0),
            )
            .optional()?;
        Ok(found.is_some())
    }

    /// Reads the `sync_state` cursor metadata for `workspace_id`, if present.
    pub fn sync_state(&self, workspace_id: Uuid) -> StorageResult<Option<SyncCursorState>> {
        self.conn
            .query_row(
                "SELECT last_cursor, last_snapshot_at, last_sync_at
                 FROM sync_state
                 WHERE workspace_id = ?1",
                params![workspace_id.to_string()],
                |row| {
                    Ok(SyncCursorState {
                        workspace_id,
                        last_cursor: row.get(0)?,
                        last_snapshot_at: row.get(1)?,
                        last_sync_at: row.get(2)?,
                    })
                },
            )
            .optional()
            .map_err(StorageError::from)
    }

    /// Returns the first projected workspace ID stored in `workspace_context_view`, if any.
    pub fn active_workspace_id(&self) -> StorageResult<Option<Uuid>> {
        let raw: Option<String> = self
            .conn
            .query_row(
                "SELECT workspace_id FROM workspace_context_view ORDER BY updated_at DESC, workspace_id ASC LIMIT 1",
                [],
                |row| row.get(0),
            )
            .optional()?;
        raw.as_deref()
            .map(|id| parse_uuid("workspace_context_view.workspace_id", id))
            .transpose()
    }

    /// Returns the display name for `workspace_id` from `workspace_context_view`.
    pub fn workspace_name(&self, workspace_id: Uuid) -> StorageResult<Option<String>> {
        self.conn
            .query_row(
                "SELECT name FROM workspace_context_view WHERE workspace_id = ?1",
                params![workspace_id.to_string()],
                |row| row.get(0),
            )
            .optional()
            .map_err(StorageError::from)
    }

    /// Lists active locations (`(id, name)`) for `workspace_id` in deterministic display order.
    pub fn list_active_locations(&self, workspace_id: Uuid) -> StorageResult<Vec<(Uuid, String)>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name
             FROM locations_view
             WHERE workspace_id = ?1 AND status = 'active'
             ORDER BY name ASC, id ASC",
        )?;
        let rows = stmt.query_map(params![workspace_id.to_string()], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        let mut locations = Vec::new();
        for row in rows {
            let (id_raw, name) = row?;
            locations.push((parse_uuid("locations_view.id", &id_raw)?, name));
        }
        Ok(locations)
    }

    /// Returns the `ItemKind` of an active item in `workspace_id`, if present.
    pub fn item_kind(&self, workspace_id: Uuid, item_id: Uuid) -> StorageResult<Option<ItemKind>> {
        let raw: Option<String> = self
            .conn
            .query_row(
                "SELECT item_kind FROM items_view WHERE workspace_id = ?1 AND id = ?2 AND status = 'active'",
                params![workspace_id.to_string(), item_id.to_string()],
                |row| row.get(0),
            )
            .optional()?;
        raw.as_deref()
            .map(|k| enum_from_sql("items_view.item_kind", k))
            .transpose()
    }

    /// Queries the folded Daily Status Dashboard (`*_view` + active `local_intents`)
    /// inside a consistent SQLite WAL snapshot transaction.
    ///
    /// Enforces cached `inventory_read` permission from `workspace_context_view`. Normal
    /// `pending` / `sending` outbox rows are folded silently and never increment
    /// `pending_review_count`; only `conflict` and `rejected` rows count in `pending_review_count`.
    ///
    /// Sources:
    /// - https://docs.rs/rusqlite/0.44.0/rusqlite/struct.Transaction.html#method.new_unchecked
    /// - https://www.sqlite.org/isolation.html
    pub fn query_dashboard(&self, query: &DashboardQuery) -> StorageResult<DashboardSnapshot> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Deferred)?;
        let (snapshot, _) = build_dashboard_snapshot_in_tx(&tx, query)?;
        Ok(snapshot)
    }

    /// Queries workspace name, active locations, folded dashboard snapshot, and «Por revisar»
    /// entries atomically within a single SQLite WAL snapshot transaction.
    pub fn query_dashboard_bundle(&self, query: &DashboardQuery) -> StorageResult<DashboardBundle> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Deferred)?;
        let (snapshot, locations_map) = build_dashboard_snapshot_in_tx(&tx, query)?;
        let workspace_name: String = tx
            .query_row(
                "SELECT name FROM workspace_context_view WHERE workspace_id = ?1",
                params![query.workspace_id.to_string()],
                |row| row.get(0),
            )
            .optional()?
            .unwrap_or_else(|| "Almacén".to_string());
        let mut locations: Vec<(Uuid, String)> = locations_map.into_iter().collect();
        locations.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
        let pending_review = load_pending_review(&tx)?;
        let failed_media = load_failed_media(&tx)?;

        Ok(DashboardBundle {
            workspace_name,
            locations,
            snapshot,
            pending_review,
            failed_media,
        })
    }

    /// Lists all `conflict` and `rejected` outbox operations for the «Por revisar» tray.
    pub fn list_pending_review(&self) -> StorageResult<Vec<PendingReviewEntry>> {
        load_pending_review(&self.conn)
    }

    /// Lists all `failed` media uploads in `media_cache_queue` ordered most-recent first.
    pub fn list_failed_media(&self) -> StorageResult<Vec<MediaCacheRecord>> {
        load_failed_media(&self.conn)
    }
}

fn load_failed_media(conn: &Connection) -> StorageResult<Vec<MediaCacheRecord>> {
    let mut stmt = conn.prepare(
        "SELECT media_id, purpose, local_path, mime_type, byte_size, sha256,
                upload_status, last_error, created_at, updated_at
         FROM media_cache_queue
         WHERE upload_status = 'failed'
         ORDER BY updated_at DESC, media_id ASC",
    )?;
    let rows = stmt.query_map([], map_media_row)?;
    let mut records = Vec::new();
    for row in rows {
        records.push(row??);
    }
    Ok(records)
}

fn build_dashboard_snapshot_in_tx(
    tx: &Transaction<'_>,
    query: &DashboardQuery,
) -> StorageResult<(DashboardSnapshot, HashMap<Uuid, String>)> {
    let perms = load_workspace_permissions(tx, query.workspace_id)?;
    if !perms.can_read() {
        return Err(StorageError::ForbiddenPermission {
            permission: "inventory_read",
        });
    }

    let ws_str = query.workspace_id.to_string();
    let active_deltas = load_active_stock_deltas(tx, query.workspace_id)?;
    let locations = load_active_locations(tx, &ws_str)?;
    let balances = load_stock_balances(tx, &ws_str)?;
    let (batch_flags, expired_count, expiring_30d_count) =
        load_batch_expiry_summary(tx, &ws_str, query.local_civil_date)?;
    let items = load_active_items(tx, &ws_str)?;

    let (all_rows, out_of_stock_count, low_stock_count) =
        build_dashboard_rows(&items, &locations, &balances, &active_deltas, &batch_flags)?;

    let alerts = compute_alert_summary(
        tx,
        &ws_str,
        out_of_stock_count,
        low_stock_count,
        expired_count,
        expiring_30d_count,
    )?;
    let filtered = filter_and_sort_rows(all_rows, query);

    Ok((
        DashboardSnapshot {
            alerts,
            items: filtered,
        },
        locations,
    ))
}

fn load_pending_review(conn: &Connection) -> StorageResult<Vec<PendingReviewEntry>> {
    let mut stmt = conn.prepare(
        "SELECT o.operation_id, o.action, o.entity_type, o.entity_id,
                o.status, o.error_code, o.error_message, o.attempts,
                i.active, o.created_at, o.updated_at
         FROM sync_outbox o
         LEFT JOIN local_intents i ON i.operation_id = o.operation_id
         WHERE o.status IN ('conflict', 'rejected')
         ORDER BY o.updated_at DESC, o.operation_id ASC",
    )?;

    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, String>(4)?,
            row.get::<_, Option<String>>(5)?,
            row.get::<_, Option<String>>(6)?,
            row.get::<_, i64>(7)?,
            row.get::<_, Option<i64>>(8)?,
            row.get::<_, String>(9)?,
            row.get::<_, String>(10)?,
        ))
    })?;

    let mut entries = Vec::new();
    for row in rows {
        let (
            op_raw,
            action,
            entity_type,
            entity_id,
            status_raw,
            err_code_raw,
            error_message,
            attempts,
            intent_active_raw,
            created_at,
            updated_at,
        ) = row?;

        let operation_id = parse_uuid("sync_outbox.operation_id", &op_raw)?;
        let status: OutboxStatus = enum_from_sql("sync_outbox.status", &status_raw)?;
        let error_code = err_code_raw
            .as_deref()
            .map(|raw| enum_from_sql("sync_outbox.error_code", raw))
            .transpose()?;
        let intent_active = intent_active_raw.map(|v| v != 0);

        entries.push(PendingReviewEntry {
            operation_id,
            action,
            entity_type,
            entity_id,
            status,
            error_code,
            error_message,
            attempts,
            intent_active,
            created_at,
            updated_at,
        });
    }

    Ok(entries)
}

fn load_active_items(conn: &Connection, workspace_id_str: &str) -> StorageResult<Vec<ActiveItemMeta>> {
    let mut stmt = conn.prepare(
        "SELECT id, sku, barcode, name, item_kind, category, base_unit,
                min_stock, par_level, preferred_supplier_id, default_location_id
         FROM items_view
         WHERE workspace_id = ?1 AND status = 'active'",
    )?;
    let rows = stmt.query_map(params![workspace_id_str], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, Option<String>>(1)?,
            row.get::<_, Option<String>>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, String>(4)?,
            row.get::<_, String>(5)?,
            row.get::<_, String>(6)?,
            row.get::<_, i64>(7)?,
            row.get::<_, i64>(8)?,
            row.get::<_, Option<String>>(9)?,
            row.get::<_, Option<String>>(10)?,
        ))
    })?;

    let mut items = Vec::new();
    for row in rows {
        let (
            id_raw,
            sku,
            barcode,
            name,
            kind_raw,
            category,
            unit_raw,
            min_i64,
            par_i64,
            sup_raw,
            def_loc_raw,
        ) = row?;

        let item_id = parse_uuid("items_view.id", &id_raw)?;
        let item_kind: ItemKind = enum_from_sql("items_view.item_kind", &kind_raw)?;
        let base_unit: CountingUnit = enum_from_sql("items_view.base_unit", &unit_raw)?;
        let min_stock = parse_base_qty("items_view.min_stock", min_i64)?;
        let par_level = parse_base_qty("items_view.par_level", par_i64)?;
        let thresholds = StockThresholds::new(min_stock, par_level)?;
        let preferred_supplier_id = sup_raw
            .as_deref()
            .map(|raw| parse_uuid("items_view.preferred_supplier_id", raw))
            .transpose()?;
        let default_location_id = def_loc_raw
            .as_deref()
            .map(|raw| parse_uuid("items_view.default_location_id", raw))
            .transpose()?;

        items.push(ActiveItemMeta {
            item_id,
            sku,
            barcode,
            name,
            item_kind,
            category,
            base_unit,
            thresholds,
            preferred_supplier_id,
            default_location_id,
        });
    }
    Ok(items)
}

fn build_dashboard_rows(
    items: &[ActiveItemMeta],
    locations: &HashMap<Uuid, String>,
    balances: &HashMap<Uuid, Vec<(Uuid, u32)>>,
    active_deltas: &HashMap<(Uuid, Uuid), i64>,
    batch_flags: &HashMap<(Uuid, Uuid), (bool, bool)>,
) -> StorageResult<(Vec<DashboardItemRow>, usize, usize)> {
    let mut rows = Vec::new();
    let mut out_of_stock_count = 0usize;
    let mut low_stock_count = 0usize;

    for item in items {
        let mut loc_entries: Vec<(Uuid, u32)> = Vec::new();
        let mut seen_locs = HashSet::new();
        if let Some(item_locs) = balances.get(&item.item_id) {
            for (loc_id, qty) in item_locs {
                if locations.contains_key(loc_id) {
                    seen_locs.insert(*loc_id);
                    loc_entries.push((*loc_id, *qty));
                }
            }
        }
        for (d_item, d_loc) in active_deltas.keys() {
            if *d_item == item.item_id && locations.contains_key(d_loc) && seen_locs.insert(*d_loc)
            {
                loc_entries.push((*d_loc, 0));
            }
        }
        if loc_entries.is_empty()
            && let Some(def_loc) = item.default_location_id
            && locations.contains_key(&def_loc)
        {
            loc_entries.push((def_loc, 0));
        }

        // Compute item-level total folded stock across active locations so items without a balance
        // row or default location still appear in the dashboard and trigger OutOfStock alerts.
        if loc_entries.is_empty() {
            let stock_status = derive_stock_status(0, item.thresholds);
            let restock_qty = suggested_restock_qty(0, item.thresholds);
            rows.push(DashboardItemRow {
                item_id: item.item_id,
                sku: item.sku.clone(),
                barcode: item.barcode.clone(),
                name: item.name.clone(),
                item_kind: item.item_kind,
                category: item.category.clone(),
                base_unit: item.base_unit,
                location_id: None,
                location_name: None,
                accepted_qty: 0,
                pending_delta: 0,
                folded_qty: 0,
                item_total_folded_qty: 0,
                min_stock: item.thresholds.min_stock(),
                par_level: item.thresholds.par_level(),
                stock_status,
                suggested_restock_qty: restock_qty,
                has_expired_batch: false,
                has_expiring_30d_batch: false,
                preferred_supplier_id: item.preferred_supplier_id,
            });
            match stock_status {
                StockStatus::OutOfStock => out_of_stock_count += 1,
                StockStatus::LowStock => low_stock_count += 1,
                StockStatus::Ok => {}
            }
            continue;
        }

        let mut per_location_data = Vec::with_capacity(loc_entries.len());
        let mut item_total_folded: u64 = 0;
        for (location_id, accepted_qty) in loc_entries {
            let location_name = locations.get(&location_id).cloned().unwrap_or_default();
            let pending_delta = active_deltas
                .get(&(item.item_id, location_id))
                .copied()
                .unwrap_or(0);
            let folded_qty = fold_qty_u32(item.item_id, location_id, accepted_qty, pending_delta)?;
            item_total_folded += u64::from(folded_qty);
            per_location_data.push((location_id, location_name, accepted_qty, pending_delta, folded_qty));
        }

        let item_total_folded_qty =
            u32::try_from(item_total_folded.min(u64::from(u32::MAX))).unwrap_or(u32::MAX);
        let item_stock_status = derive_stock_status(item_total_folded_qty, item.thresholds);
        let item_restock_qty = suggested_restock_qty(item_total_folded_qty, item.thresholds);
        match item_stock_status {
            StockStatus::OutOfStock => out_of_stock_count += 1,
            StockStatus::LowStock => low_stock_count += 1,
            StockStatus::Ok => {}
        }

        for (location_id, location_name, accepted_qty, pending_delta, folded_qty) in per_location_data {
            let (has_expired_batch, has_expiring_30d_batch) = batch_flags
                .get(&(item.item_id, location_id))
                .copied()
                .unwrap_or((false, false));

            rows.push(DashboardItemRow {
                item_id: item.item_id,
                sku: item.sku.clone(),
                barcode: item.barcode.clone(),
                name: item.name.clone(),
                item_kind: item.item_kind,
                category: item.category.clone(),
                base_unit: item.base_unit,
                location_id: Some(location_id),
                location_name: Some(location_name),
                accepted_qty,
                pending_delta,
                folded_qty,
                item_total_folded_qty,
                min_stock: item.thresholds.min_stock(),
                par_level: item.thresholds.par_level(),
                stock_status: item_stock_status,
                suggested_restock_qty: item_restock_qty,
                has_expired_batch,
                has_expiring_30d_batch,
                preferred_supplier_id: item.preferred_supplier_id,
            });
        }
    }

    Ok((rows, out_of_stock_count, low_stock_count))
}

fn compute_alert_summary(
    conn: &Connection,
    ws_str: &str,
    out_of_stock_count: usize,
    low_stock_count: usize,
    expired_count: usize,
    expiring_30d_count: usize,
) -> StorageResult<AlertSummary> {
    let open_incidents_count = count_rows(
        conn,
        "SELECT COUNT(*) FROM incidents_view WHERE workspace_id = ?1 AND status = 'open'",
        params![ws_str],
    )?;
    let pending_review_count = count_rows(
        conn,
        "SELECT COUNT(*) FROM sync_outbox WHERE status IN ('conflict', 'rejected')",
        [],
    )?;
    let failed_media_count = count_rows(
        conn,
        "SELECT COUNT(*) FROM media_cache_queue WHERE upload_status = 'failed'",
        [],
    )?;

    Ok(AlertSummary {
        out_of_stock_count,
        low_stock_count,
        expired_count,
        expiring_30d_count,
        open_incidents_count,
        pending_review_count,
        failed_media_count,
    })
}

fn filter_and_sort_rows(
    all_rows: Vec<DashboardItemRow>,
    query: &DashboardQuery,
) -> Vec<DashboardItemRow> {
    let search_needle = query
        .search
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase);

    let mut filtered: Vec<DashboardItemRow> = all_rows
        .into_iter()
        .filter(|row| query.location_id.is_none_or(|loc| row.location_id == Some(loc)))
        .filter(|row| query.item_kind.is_none_or(|kind| row.item_kind == kind))
        .filter(|row| {
            search_needle.as_ref().is_none_or(|needle| {
                row.name.to_lowercase().contains(needle)
                    || row.category.to_lowercase().contains(needle)
                    || row
                        .location_name
                        .as_deref()
                        .is_some_and(|l| l.to_lowercase().contains(needle))
                    || row
                        .sku
                        .as_deref()
                        .is_some_and(|s| s.to_lowercase().contains(needle))
                    || row
                        .barcode
                        .as_deref()
                        .is_some_and(|b| b.to_lowercase().contains(needle))
            })
        })
        .collect();

    filtered.sort_by(|a, b| {
        a.name
            .cmp(&b.name)
            .then_with(|| a.location_name.cmp(&b.location_name))
            .then_with(|| a.item_id.cmp(&b.item_id))
            .then_with(|| a.location_id.cmp(&b.location_id))
    });
    filtered
}

fn load_active_stock_deltas(
    conn: &Connection,
    workspace_id: Uuid,
) -> StorageResult<HashMap<(Uuid, Uuid), i64>> {
    let mut stmt = conn.prepare(
        "SELECT delta_json
         FROM local_intents
         WHERE active = 1 AND intent_kind = 'stock_delta' AND entity_type = 'stock_balance'",
    )?;
    let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;

    let mut map: HashMap<(Uuid, Uuid), i64> = HashMap::new();
    for row in rows {
        let delta_raw = row?;
        let intent: StockDeltaIntent =
            serde_json::from_str(&delta_raw).map_err(|err| StorageError::InvalidStoredData {
                context: "local_intents.delta_json",
                detail: err.to_string(),
            })?;
        if intent.workspace_id == workspace_id {
            let entry = map.entry((intent.item_id, intent.location_id)).or_insert(0);
            *entry = entry
                .checked_add(i64::from(intent.qty_delta))
                .ok_or(StorageError::InvalidStoredData {
                    context: "local_intents.qty_delta",
                    detail: "pending delta sum overflowed i64".to_string(),
                })?;
        }
    }
    Ok(map)
}

fn load_active_locations(
    conn: &Connection,
    workspace_id_str: &str,
) -> StorageResult<HashMap<Uuid, String>> {
    let mut stmt = conn.prepare(
        "SELECT id, name
         FROM locations_view
         WHERE workspace_id = ?1 AND status = 'active'",
    )?;
    let rows = stmt.query_map(params![workspace_id_str], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;

    let mut map = HashMap::new();
    for row in rows {
        let (id_raw, name) = row?;
        map.insert(parse_uuid("locations_view.id", &id_raw)?, name);
    }
    Ok(map)
}

fn load_stock_balances(
    conn: &Connection,
    workspace_id_str: &str,
) -> StorageResult<HashMap<Uuid, Vec<(Uuid, u32)>>> {
    let mut stmt = conn.prepare(
        "SELECT item_id, location_id, qty_on_hand
         FROM stock_balances_view
         WHERE workspace_id = ?1",
    )?;
    let rows = stmt.query_map(params![workspace_id_str], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, i64>(2)?,
        ))
    })?;

    let mut map: HashMap<Uuid, Vec<(Uuid, u32)>> = HashMap::new();
    for row in rows {
        let (item_raw, loc_raw, qty_i64) = row?;
        let item_id = parse_uuid("stock_balances_view.item_id", &item_raw)?;
        let loc_id = parse_uuid("stock_balances_view.location_id", &loc_raw)?;
        let qty = parse_base_qty("stock_balances_view.qty_on_hand", qty_i64)?;
        map.entry(item_id).or_default().push((loc_id, qty));
    }
    Ok(map)
}

type BatchExpirySummary = (HashMap<(Uuid, Uuid), (bool, bool)>, usize, usize);

fn load_batch_expiry_summary(
    conn: &Connection,
    workspace_id_str: &str,
    local_civil_date: NaiveDate,
) -> StorageResult<BatchExpirySummary> {
    let mut stmt = conn.prepare(
        "SELECT b.item_id, b.location_id, b.expires_at, b.qty_remaining, b.status
         FROM batches_view b
         INNER JOIN items_view i
             ON i.workspace_id = b.workspace_id AND i.id = b.item_id AND i.status = 'active'
         INNER JOIN locations_view l
             ON l.workspace_id = b.workspace_id AND l.id = b.location_id AND l.status = 'active'
         WHERE b.workspace_id = ?1",
    )?;
    let rows = stmt.query_map(params![workspace_id_str], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, i64>(3)?,
            row.get::<_, String>(4)?,
        ))
    })?;

    let mut flags: HashMap<(Uuid, Uuid), (bool, bool)> = HashMap::new();
    let mut expired_count = 0usize;
    let mut expiring_30d_count = 0usize;

    for row in rows {
        let (item_raw, loc_raw, expires_raw, qty_i64, status_raw) = row?;
        let item_id = parse_uuid("batches_view.item_id", &item_raw)?;
        let loc_id = parse_uuid("batches_view.location_id", &loc_raw)?;
        let status: BatchStatus = enum_from_sql("batches_view.status", &status_raw)?;
        let qty = parse_base_qty("batches_view.qty_remaining", qty_i64)?;
        if status != BatchStatus::Active || qty == 0 {
            continue;
        }
        let expires_at =
            NaiveDate::parse_from_str(&expires_raw, "%Y-%m-%d").map_err(|err| {
                StorageError::InvalidStoredData {
                    context: "batches_view.expires_at",
                    detail: format!("date '{expires_raw}': {err}"),
                }
            })?;

        match classify_expiry_band(expires_at, local_civil_date) {
            ExpiryBand::Expired => {
                expired_count += 1;
                flags.entry((item_id, loc_id)).or_default().0 = true;
            }
            ExpiryBand::Expiring30d => {
                expiring_30d_count += 1;
                flags.entry((item_id, loc_id)).or_default().1 = true;
            }
            ExpiryBand::Expiring60d | ExpiryBand::Expiring90d | ExpiryBand::Valid => {}
        }
    }

    Ok((flags, expired_count, expiring_30d_count))
}

fn count_rows<P: rusqlite::Params>(
    conn: &Connection,
    sql: &str,
    params: P,
) -> StorageResult<usize> {
    let raw: i64 = conn.query_row(sql, params, |row| row.get(0))?;
    usize::try_from(raw).map_err(|_| StorageError::InvalidStoredData {
        context: "COUNT(*)",
        detail: format!("negative or out-of-range count {raw}"),
    })
}
