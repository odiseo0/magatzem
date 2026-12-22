use std::collections::{HashMap, HashSet};

use chrono::NaiveDate;
use magatzem_core::{
    ApiErrorCode, BatchStatus, CaptureMethod, CountingUnit, ExpiryBand, ItemKind, MovementKind,
    OutboxStatus, RestockLineInput, RestockOrderLine, StockStatus, StockThresholds,
    SupplierRestockGroup, UomFactor, UomPackDisplay, UomUsageRole, WorkspacePermissions,
    WorkspaceRole, classify_expiry_band, derive_stock_status, group_restock_by_supplier,
    suggested_restock_qty,
};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use uuid::Uuid;

use crate::db::{
    Storage, enum_from_sql, fold_qty_u32, load_workspace_permissions, parse_base_qty, parse_uuid,
};
use crate::error::{StorageError, StorageResult};
use crate::media_queue::{MediaCacheRecord, map_media_row};
use crate::ops_outbox::{
    EntityUpsertIntent, load_active_batch_status_intents, load_active_entity_intents,
    load_active_incident_resolve_intents, load_active_incident_upsert_intents,
    load_extra_stock_deltas, load_folded_restock_orders, load_restock_receive_batches_for_item,
    load_restock_receive_discrepancies,
};
use crate::outbox::{
    StockDeltaIntent, read_folded_balance_parts, stock_intent_location_deltas,
};
use crate::projector::{
    CategoryProjection, EntityStatus, IncidentProjection, IncidentStatus, ItemProjection,
    ItemUomProjection, LocationProjection, RestockOrderItemProjection, RestockOrderProjection,
    RfidTagProjection, SupplierProjection,
};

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

/// Complete single-snapshot desktop dashboard bundle (`workspace_name`, `role`, `permissions`, `locations`, `snapshot`, `pending_review`, `failed_media`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DashboardBundle {
    pub workspace_name: String,
    pub role: WorkspaceRole,
    pub permissions: WorkspacePermissions,
    pub locations: Vec<(Uuid, String)>,
    pub snapshot: DashboardSnapshot,
    pub pending_review: Vec<PendingReviewEntry>,
    pub failed_media: Vec<MediaCacheRecord>,
}

/// Folded stock balance for one active warehouse location in an item's detail view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemLocationBalance {
    pub location_id: Uuid,
    pub location_name: String,
    pub accepted_qty: u32,
    pub pending_delta: i64,
    pub folded_qty: u32,
}

/// Folded FEFO batch entry (projected from `batches_view` or pending offline `purchase_in`)
/// including active quarantine transitions and civil-date expiry band.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoldedBatchSummary {
    pub id: Option<Uuid>,
    pub pending_operation_id: Option<Uuid>,
    pub location_id: Uuid,
    pub location_name: String,
    pub batch_code: String,
    pub expires_at: NaiveDate,
    pub qty_remaining: u32,
    pub status: BatchStatus,
    pub quarantine_reason: Option<String>,
    pub expiry_band: ExpiryBand,
    pub version: i64,
    pub is_pending_sync: bool,
}

/// Folded Kardex movement row combining accepted `movements_view` and pending `local_intents`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoldedMovementSummary {
    pub id: Option<Uuid>,
    pub operation_id: Option<Uuid>,
    pub location_id: Uuid,
    pub location_name: String,
    pub target_location_id: Option<Uuid>,
    pub target_location_name: Option<String>,
    pub batch_id: Option<Uuid>,
    pub rfid_tag_id: Option<Uuid>,
    pub movement_kind: MovementKind,
    pub capture_method: CaptureMethod,
    pub qty_delta: i32,
    pub qty_before: Option<u32>,
    pub qty_after: Option<u32>,
    pub reason: Option<String>,
    pub occurred_at: String,
    pub is_pending_sync: bool,
}

/// Complete folded view for a catalog item's detail screen (Ficha de Artículo).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemDetailView {
    pub item: ItemProjection,
    pub balances: Vec<ItemLocationBalance>,
    pub total_folded_qty: u32,
    pub uoms: Vec<ItemUomProjection>,
    pub batches: Vec<FoldedBatchSummary>,
    pub movements: Vec<FoldedMovementSummary>,
    pub rfid_tags: Vec<RfidTagProjection>,
}

/// Folded item row prepared for keyboard-first Cycle Count at one warehouse location.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CycleCountItemRow {
    pub item_id: Uuid,
    pub sku: Option<String>,
    pub barcode: Option<String>,
    pub name: String,
    pub item_kind: ItemKind,
    pub category: String,
    pub base_unit: CountingUnit,
    pub location_id: Uuid,
    pub location_name: String,
    pub system_qty: u32,
    pub is_default_location: bool,
}

/// Folded low-stock suggestion line ready for creating a WhatsApp restock draft.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestockSuggestionLine {
    pub item_id: Uuid,
    pub sku: Option<String>,
    pub item_name: String,
    pub item_kind: ItemKind,
    pub base_unit: CountingUnit,
    pub current_qty: u32,
    pub min_stock: u32,
    pub par_level: u32,
    pub suggested_qty: u32,
    pub default_location_id: Option<Uuid>,
    pub last_unit_cost: Option<String>,
    pub currency: Option<String>,
    pub pack_size_note: Option<String>,
    pub uom_pack: Option<UomPackDisplay>,
}

/// Grouped restock suggestions combining canonical [`SupplierRestockGroup`] formatting
/// with actionable catalog item metadata for draft creation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestockSuggestionGroup {
    pub whatsapp_group: SupplierRestockGroup,
    pub items: Vec<RestockSuggestionLine>,
}

/// Complete folded restock order view (`restock_orders_view` + `restock_order_items_view` + intents).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoldedRestockOrderView {
    pub order: RestockOrderProjection,
    pub supplier_name: Option<String>,
    pub items: Vec<RestockOrderItemProjection>,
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

    /// Lists active folded locations (`(id, name)`) for `workspace_id` in deterministic display order.
    pub fn list_active_locations(&self, workspace_id: Uuid) -> StorageResult<Vec<(Uuid, String)>> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Deferred)?;
        let locs = load_folded_locations(&tx, workspace_id)?;
        Ok(locs
            .into_iter()
            .filter(|loc| loc.status == EntityStatus::Active)
            .map(|loc| (loc.id, loc.name))
            .collect())
    }

    /// Returns the `ItemKind` of an active item (projected or pending offline) in `workspace_id`.
    pub fn item_kind(&self, workspace_id: Uuid, item_id: Uuid) -> StorageResult<Option<ItemKind>> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Deferred)?;
        match crate::ops_outbox::resolve_active_item_with_op(&tx, workspace_id, item_id) {
            Ok((kind, _)) => Ok(Some(kind)),
            Err(StorageError::NotFound { .. }) => Ok(None),
            Err(err) => Err(err),
        }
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
        let (workspace_name, role, permissions) =
            load_workspace_context_meta(&tx, query.workspace_id)?;
        let mut locations: Vec<(Uuid, String)> = locations_map.into_iter().collect();
        locations.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
        let pending_review = load_pending_review(&tx)?;
        let failed_media = load_failed_media(&tx)?;

        Ok(DashboardBundle {
            workspace_name,
            role,
            permissions,
            locations,
            snapshot,
            pending_review,
            failed_media,
        })
    }

    /// Lists all folded locations (`locations_view` + active `entity_upsert` intents) sorted by name.
    pub fn query_catalog_locations(
        &self,
        workspace_id: Uuid,
    ) -> StorageResult<Vec<LocationProjection>> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Deferred)?;
        load_folded_locations(&tx, workspace_id)
    }

    /// Lists all folded suppliers (`suppliers_view` + active `entity_upsert` intents) sorted by name.
    pub fn query_catalog_suppliers(
        &self,
        workspace_id: Uuid,
    ) -> StorageResult<Vec<SupplierProjection>> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Deferred)?;
        load_folded_suppliers(&tx, workspace_id)
    }

    /// Returns a single folded supplier's name (`suppliers_view` + active `entity_upsert` intents).
    pub fn query_supplier_name(
        &self,
        workspace_id: Uuid,
        supplier_id: Uuid,
    ) -> StorageResult<Option<String>> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Deferred)?;
        let mut name: Option<String> = tx
            .query_row(
                "SELECT name FROM suppliers_view WHERE workspace_id = ?1 AND id = ?2",
                params![workspace_id.to_string(), supplier_id.to_string()],
                |r| r.get(0),
            )
            .optional()?;
        for (_op_id, intent) in load_active_entity_intents(&tx)? {
            if let EntityUpsertIntent::Supplier {
                id,
                workspace_id: ws,
                name: intent_name,
                ..
            } = intent
                && ws == workspace_id
                && id == supplier_id
            {
                name = Some(intent_name);
            }
        }
        Ok(name)
    }

    /// Returns the workspace role and RBAC permissions from `workspace_context_view`.
    pub fn query_workspace_role_permissions(
        &self,
        workspace_id: Uuid,
    ) -> StorageResult<(WorkspaceRole, WorkspacePermissions)> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Deferred)?;
        let (_name, role, perms) = load_workspace_context_meta(&tx, workspace_id)?;
        Ok((role, perms))
    }

    /// Returns the workspace default ISO-4217 currency code from `workspace_context_view`.
    pub fn query_workspace_default_currency(
        &self,
        workspace_id: Uuid,
    ) -> StorageResult<Option<String>> {
        let cur: Option<String> = self
            .conn
            .query_row(
                "SELECT default_currency FROM workspace_context_view WHERE workspace_id = ?1",
                params![workspace_id.to_string()],
                |row| row.get(0),
            )
            .optional()?;
        Ok(cur.map(|s| s.trim().to_ascii_uppercase()).filter(|s| !s.is_empty()))
    }

    /// Lists all folded catalog items (`items_view` + active `entity_upsert` intents) sorted by name.
    pub fn query_catalog_items(&self, workspace_id: Uuid) -> StorageResult<Vec<ItemProjection>> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Deferred)?;
        load_folded_items(&tx, workspace_id)
    }

    /// Lists all folded Multi-UOM entries grouped by `item_id` inside one snapshot transaction.
    pub fn query_catalog_item_uoms(
        &self,
        workspace_id: Uuid,
    ) -> StorageResult<HashMap<Uuid, Vec<ItemUomProjection>>> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Deferred)?;
        load_folded_workspace_item_uoms(&tx, workspace_id)
    }

    /// Lists all folded RFID tags (`rfid_tags_view` + active `entity_upsert` intents).
    pub fn query_rfid_tags(&self, workspace_id: Uuid) -> StorageResult<Vec<RfidTagProjection>> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Deferred)?;
        load_folded_rfid_tags(&tx, workspace_id)
    }

    /// Prepares active items with folded system balances at `location_id` for a Cycle Count session.
    pub fn query_cycle_count_items(
        &self,
        workspace_id: Uuid,
        location_id: Uuid,
    ) -> StorageResult<Vec<CycleCountItemRow>> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Deferred)?;
        let perms = load_workspace_permissions(&tx, workspace_id)?;
        if !perms.can_read() {
            return Err(StorageError::ForbiddenPermission {
                permission: "inventory_read",
            });
        }
        let loc_names = load_active_locations(&tx, &workspace_id.to_string())?;
        let loc_name = loc_names.get(&location_id).cloned().ok_or_else(|| {
            StorageError::NotFound {
                entity: "locations_view",
                id: location_id.to_string(),
            }
        })?;
        let active_deltas = load_active_stock_deltas(&tx, workspace_id)?;
        let balances = load_stock_balances(&tx, &workspace_id.to_string())?;
        let mut accepted_by_item: HashMap<Uuid, u32> = HashMap::new();
        for (item_id, locs) in balances {
            for (loc_id, qty) in locs {
                if loc_id == location_id {
                    accepted_by_item.insert(item_id, qty);
                }
            }
        }

        let mut rows: Vec<CycleCountItemRow> = load_active_items(&tx, &workspace_id.to_string())?
            .into_iter()
            .filter_map(|it| {
                let accepted = accepted_by_item.get(&it.item_id).copied().unwrap_or(0);
                let pending = active_deltas.get(&(it.item_id, location_id)).copied().unwrap_or(0);
                let folded_qty = match fold_qty_u32(it.item_id, location_id, accepted, pending) {
                    Ok(q) => q,
                    Err(e) => return Some(Err(e)),
                };
                let is_default = it.default_location_id == Some(location_id);
                if accepted == 0 && pending == 0 && !is_default {
                    return None;
                }
                Some(Ok(CycleCountItemRow {
                    item_id: it.item_id,
                    sku: it.sku,
                    barcode: it.barcode,
                    name: it.name,
                    item_kind: it.item_kind,
                    category: it.category,
                    base_unit: it.base_unit,
                    location_id,
                    location_name: loc_name.clone(),
                    system_qty: folded_qty,
                    is_default_location: is_default,
                }))
            })
            .collect::<StorageResult<Vec<_>>>()?;

        rows.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.item_id.cmp(&b.item_id)));
        Ok(rows)
    }

    /// Lists folded incidents (`incidents_view` + offline `incident_upsert`/`incident_resolve` intents),
    /// ordered open-first and most recent first.
    pub fn query_incidents(&self, workspace_id: Uuid) -> StorageResult<Vec<IncidentProjection>> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Deferred)?;
        let perms = load_workspace_permissions(&tx, workspace_id)?;
        if !perms.can_read() {
            return Err(StorageError::ForbiddenPermission {
                permission: "inventory_read",
            });
        }
        load_folded_incidents(&tx, workspace_id)
    }

    /// Computes supplier-grouped restock suggestions from folded balances below or at `min_stock`,
    /// reusing [`magatzem_core::group_restock_by_supplier`] and Multi-UOM purchase pack breakdowns.
    pub fn query_restock_suggestions(
        &self,
        workspace_id: Uuid,
    ) -> StorageResult<Vec<RestockSuggestionGroup>> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Deferred)?;
        let perms = load_workspace_permissions(&tx, workspace_id)?;
        if !perms.can_read() {
            return Err(StorageError::ForbiddenPermission {
                permission: "inventory_read",
            });
        }

        let ws_str = workspace_id.to_string();
        let locations = load_active_locations(&tx, &ws_str)?;
        let deltas = load_active_stock_deltas(&tx, workspace_id)?;
        let balances = load_stock_balances(&tx, &ws_str)?;
        let items = load_folded_items(&tx, workspace_id)?;
        let mut uoms_map = load_folded_workspace_item_uoms(&tx, workspace_id)?;
        let sup_names: HashMap<Uuid, String> = load_folded_suppliers(&tx, workspace_id)?
            .into_iter()
            .filter(|s| s.status == EntityStatus::Active)
            .map(|s| (s.id, s.name))
            .collect();

        let mut total_by_item: HashMap<Uuid, u32> = HashMap::new();
        for (item_id, loc_qtys) in balances {
            let mut sum: i64 = 0;
            for (loc_id, qty) in loc_qtys {
                if locations.contains_key(&loc_id) {
                    sum = sum.saturating_add(i64::from(qty));
                }
            }
            total_by_item.insert(item_id, u32::try_from(sum.max(0)).unwrap_or(u32::MAX));
        }
        for ((item_id, loc_id), delta) in deltas {
            if locations.contains_key(&loc_id) {
                let entry = total_by_item.entry(item_id).or_insert(0);
                let next = i64::from(*entry).saturating_add(delta).max(0);
                *entry = u32::try_from(next.min(i64::from(u32::MAX))).unwrap_or(u32::MAX);
            }
        }

        let mut inputs = Vec::new();
        let mut lines_by_supplier: HashMap<Option<Uuid>, Vec<RestockSuggestionLine>> =
            HashMap::new();

        for item in items {
            if item.status != EntityStatus::Active {
                continue;
            }
            let current_qty = total_by_item.get(&item.id).copied().unwrap_or(0);
            if current_qty > item.thresholds.min_stock() {
                continue;
            }
            let suggested = suggested_restock_qty(current_qty, item.thresholds);
            if suggested == 0 {
                continue;
            }
            let uoms = uoms_map.remove(&item.id).unwrap_or_default();
            let uom_pack = uoms
                .iter()
                .find(|u| u.usage_role == UomUsageRole::Purchase)
                .or_else(|| uoms.iter().find(|u| u.factor_to_base > 1))
                .and_then(|u| {
                    UomFactor::new(u.factor_to_base).ok().map(|factor| UomPackDisplay {
                        singular_label: u.uom_label.clone(),
                        plural_label: u.uom_label.clone(),
                        factor,
                    })
                });
            let sup_name = item
                .preferred_supplier_id
                .and_then(|sid| sup_names.get(&sid).cloned());

            inputs.push(RestockLineInput {
                supplier_id: item.preferred_supplier_id,
                supplier_name: sup_name,
                line: RestockOrderLine {
                    sku: item.sku.clone(),
                    item_name: item.name.clone(),
                    suggested_qty: suggested,
                    counting_unit: item.base_unit,
                    pack_size_note: item.pack_size_note.clone(),
                    uom_pack: uom_pack.clone(),
                },
            });
            lines_by_supplier
                .entry(item.preferred_supplier_id)
                .or_default()
                .push(RestockSuggestionLine {
                    item_id: item.id,
                    sku: item.sku,
                    item_name: item.name,
                    item_kind: item.item_kind,
                    base_unit: item.base_unit,
                    current_qty,
                    min_stock: item.thresholds.min_stock(),
                    par_level: item.thresholds.par_level(),
                    suggested_qty: suggested,
                    default_location_id: item.default_location_id,
                    last_unit_cost: item.last_unit_cost,
                    currency: item.currency,
                    pack_size_note: item.pack_size_note,
                    uom_pack,
                });
        }

        let groups = group_restock_by_supplier(&inputs);
        let mut out = Vec::with_capacity(groups.len());
        for whatsapp_group in groups {
            let mut sug_items = lines_by_supplier
                .remove(&whatsapp_group.supplier_id)
                .unwrap_or_default();
            sug_items.sort_by(|a, b| {
                a.item_name
                    .to_lowercase()
                    .cmp(&b.item_name.to_lowercase())
                    .then_with(|| a.sku.cmp(&b.sku))
                    .then_with(|| a.item_id.cmp(&b.item_id))
            });
            out.push(RestockSuggestionGroup {
                whatsapp_group,
                items: sug_items,
            });
        }
        Ok(out)
    }

    /// Lists all folded restock orders (`restock_orders_view` + `restock_order_items_view` + intents).
    pub fn query_restock_orders(
        &self,
        workspace_id: Uuid,
    ) -> StorageResult<Vec<FoldedRestockOrderView>> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Deferred)?;
        let perms = load_workspace_permissions(&tx, workspace_id)?;
        if !perms.can_read() {
            return Err(StorageError::ForbiddenPermission {
                permission: "inventory_read",
            });
        }
        let sup_names: HashMap<Uuid, String> = load_folded_suppliers(&tx, workspace_id)?
            .into_iter()
            .map(|s| (s.id, s.name))
            .collect();
        let orders = load_folded_restock_orders(&tx, workspace_id)?;
        Ok(orders
            .into_iter()
            .map(|o| {
                let supplier_name = o
                    .order
                    .supplier_id
                    .and_then(|sid| sup_names.get(&sid).cloned());
                FoldedRestockOrderView {
                    order: o.order,
                    supplier_name,
                    items: o.items,
                }
            })
            .collect())
    }

    /// Queries the full folded detail view (metadata, balances by location, Multi-UOMs,
    /// FEFO batches with quarantine & pending intake overlays, Kardex history, and RFID tags)
    /// for a single item inside one consistent SQLite WAL snapshot transaction.
    pub fn query_item_detail(
        &self,
        workspace_id: Uuid,
        item_id: Uuid,
        local_civil_date: NaiveDate,
    ) -> StorageResult<ItemDetailView> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Deferred)?;
        let perms = load_workspace_permissions(&tx, workspace_id)?;
        if !perms.can_read() {
            return Err(StorageError::ForbiddenPermission {
                permission: "inventory_read",
            });
        }

        let item = load_folded_items(&tx, workspace_id)?
            .into_iter()
            .find(|it| it.id == item_id)
            .ok_or_else(|| StorageError::NotFound {
                entity: "items_view",
                id: item_id.to_string(),
            })?;

        let all_locations = load_folded_locations(&tx, workspace_id)?;
        let mut loc_names: HashMap<Uuid, String> = HashMap::new();
        for loc in &all_locations {
            loc_names.insert(loc.id, loc.name.clone());
        }

        let active_deltas = load_active_stock_deltas(&tx, workspace_id)?;
        let balances_map = load_stock_balances(&tx, &workspace_id.to_string())?;
        let mut accepted_by_loc: HashMap<Uuid, u32> = HashMap::new();
        if let Some(entries) = balances_map.get(&item_id) {
            for (loc_id, qty) in entries {
                accepted_by_loc.insert(*loc_id, *qty);
            }
        }

        let mut balances = Vec::new();
        let mut total_folded: u64 = 0;
        for loc in &all_locations {
            if loc.status != EntityStatus::Active {
                continue;
            }
            let accepted_qty = accepted_by_loc.get(&loc.id).copied().unwrap_or(0);
            let pending_delta = active_deltas.get(&(item_id, loc.id)).copied().unwrap_or(0);
            let folded_qty = fold_qty_u32(item_id, loc.id, accepted_qty, pending_delta)?;
            if accepted_qty > 0
                || pending_delta != 0
                || item.default_location_id == Some(loc.id)
            {
                total_folded += u64::from(folded_qty);
                balances.push(ItemLocationBalance {
                    location_id: loc.id,
                    location_name: loc.name.clone(),
                    accepted_qty,
                    pending_delta,
                    folded_qty,
                });
            }
        }
        let total_folded_qty =
            u32::try_from(total_folded.min(u64::from(u32::MAX))).unwrap_or(u32::MAX);

        let uoms = load_folded_item_uoms(&tx, workspace_id, item_id)?;
        let batches = load_folded_item_batches(&tx, workspace_id, item_id, &loc_names, local_civil_date)?;
        let movements = load_folded_item_movements(&tx, workspace_id, item_id, &loc_names)?;
        let rfid_tags: Vec<RfidTagProjection> = load_folded_rfid_tags(&tx, workspace_id)?
            .into_iter()
            .filter(|tag| tag.item_id == Some(item_id))
            .collect();

        Ok(ItemDetailView {
            item,
            balances,
            total_folded_qty,
            uoms,
            batches,
            movements,
            rfid_tags,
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
    let ws_id = parse_uuid("workspace_id", workspace_id_str)?;
    let folded = load_folded_items(conn, ws_id)?;
    Ok(folded
        .into_iter()
        .filter(|it| it.status == EntityStatus::Active)
        .map(|it| ActiveItemMeta {
            item_id: it.id,
            sku: it.sku,
            barcode: it.barcode,
            name: it.name,
            item_kind: it.item_kind,
            category: it.category,
            base_unit: it.base_unit,
            thresholds: it.thresholds,
            preferred_supplier_id: it.preferred_supplier_id,
            default_location_id: it.default_location_id,
        })
        .collect())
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
    let ws_id = parse_uuid("workspace_id", ws_str)?;
    let open_incidents_count = load_folded_incidents(conn, ws_id)?
        .into_iter()
        .filter(|inc| inc.status == IncidentStatus::Open)
        .count();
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
            for (loc_id, delta) in stock_intent_location_deltas(&intent)? {
                let entry = map.entry((intent.item_id, loc_id)).or_insert(0);
                *entry = entry.checked_add(delta).ok_or(StorageError::InvalidStoredData {
                    context: "local_intents.qty_delta",
                    detail: "pending delta sum overflowed i64".to_string(),
                })?;
            }
        }
    }
    for extra in load_extra_stock_deltas(conn, workspace_id)? {
        let entry = map.entry((extra.item_id, extra.location_id)).or_insert(0);
        *entry = entry.checked_add(extra.delta).ok_or(StorageError::InvalidStoredData {
            context: "local_intents.qty_delta",
            detail: "extra stock delta sum overflowed i64".to_string(),
        })?;
    }
    Ok(map)
}

fn load_active_locations(
    conn: &Connection,
    workspace_id_str: &str,
) -> StorageResult<HashMap<Uuid, String>> {
    let ws_id = parse_uuid("workspace_id", workspace_id_str)?;
    let folded = load_folded_locations(conn, ws_id)?;
    let mut map = HashMap::new();
    for loc in folded {
        if loc.status == EntityStatus::Active {
            map.insert(loc.id, loc.name);
        }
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
    let ws_id = parse_uuid("workspace_id", workspace_id_str)?;
    let active_items: HashSet<Uuid> = load_active_items(conn, workspace_id_str)?
        .into_iter()
        .filter(|it| it.item_kind == ItemKind::ExpirableConsumable)
        .map(|it| it.item_id)
        .collect();
    let active_locs = load_active_locations(conn, workspace_id_str)?;
    let status_overrides = load_active_batch_status_intents(conn)?;
    let mut status_map: HashMap<Uuid, BatchStatus> = HashMap::new();
    for intent in status_overrides {
        if intent.workspace_id == ws_id {
            status_map.insert(intent.batch_id, intent.status);
        }
    }

    let mut stmt = conn.prepare(
        "SELECT id, item_id, location_id, expires_at, qty_remaining, status
         FROM batches_view
         WHERE workspace_id = ?1",
    )?;
    let rows = stmt.query_map(params![workspace_id_str], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, i64>(4)?,
            row.get::<_, String>(5)?,
        ))
    })?;

    let mut flags: HashMap<(Uuid, Uuid), (bool, bool)> = HashMap::new();
    let mut expired_count = 0usize;
    let mut expiring_30d_count = 0usize;

    for row in rows {
        let (batch_raw, item_raw, loc_raw, expires_raw, qty_i64, status_raw) = row?;
        let batch_id = parse_uuid("batches_view.id", &batch_raw)?;
        let item_id = parse_uuid("batches_view.item_id", &item_raw)?;
        let loc_id = parse_uuid("batches_view.location_id", &loc_raw)?;
        if !active_items.contains(&item_id) || !active_locs.contains_key(&loc_id) {
            continue;
        }
        let mut status: BatchStatus = enum_from_sql("batches_view.status", &status_raw)?;
        if let Some(override_status) = status_map.get(&batch_id) {
            status = *override_status;
        }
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

    // Also include pending offline `purchase_in` batches that have not yet synced.
    let mut intent_stmt = conn.prepare(
        "SELECT delta_json FROM local_intents
         WHERE active = 1 AND intent_kind = 'stock_delta' AND entity_type = 'stock_balance'",
    )?;
    let intent_rows = intent_stmt.query_map([], |r| r.get::<_, String>(0))?;
    for raw in intent_rows {
        let intent: StockDeltaIntent = serde_json::from_str(&raw?)?;
        if intent.workspace_id == ws_id
            && intent.batch_id.is_none()
            && intent.qty_delta > 0
            && active_items.contains(&intent.item_id)
            && active_locs.contains_key(&intent.location_id)
            && let Some(expires_at) = intent.expires_at
        {
            match classify_expiry_band(expires_at, local_civil_date) {
                ExpiryBand::Expired => {
                    expired_count += 1;
                    flags.entry((intent.item_id, intent.location_id)).or_default().0 = true;
                }
                ExpiryBand::Expiring30d => {
                    expiring_30d_count += 1;
                    flags.entry((intent.item_id, intent.location_id)).or_default().1 = true;
                }
                ExpiryBand::Expiring60d | ExpiryBand::Expiring90d | ExpiryBand::Valid => {}
            }
        }
    }

    Ok((flags, expired_count, expiring_30d_count))
}

fn load_workspace_context_meta(
    conn: &Connection,
    workspace_id: Uuid,
) -> StorageResult<(String, WorkspaceRole, WorkspacePermissions)> {
    let row: Option<(String, String, String)> = conn
        .query_row(
            "SELECT name, role, permissions_json FROM workspace_context_view WHERE workspace_id = ?1",
            params![workspace_id.to_string()],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((name, role_raw, perms_raw)) = row else {
        return Err(StorageError::NotFound {
            entity: "workspace_context_view",
            id: workspace_id.to_string(),
        });
    };
    let role = enum_from_sql("workspace_context_view.role", &role_raw)?;
    let perms = serde_json::from_str(&perms_raw).map_err(|err| StorageError::InvalidStoredData {
        context: "workspace_context_view.permissions_json",
        detail: err.to_string(),
    })?;
    Ok((name, role, perms))
}

pub(crate) fn load_folded_locations(
    conn: &Connection,
    workspace_id: Uuid,
) -> StorageResult<Vec<LocationProjection>> {
    let mut map: HashMap<Uuid, LocationProjection> = HashMap::new();
    let mut stmt = conn.prepare(
        "SELECT id, parent_id, name, code, location_type, location_role, qr_token, rfid_epc, map_x, map_y, status, version, updated_at
         FROM locations_view
         WHERE workspace_id = ?1",
    )?;
    let rows = stmt.query_map(params![workspace_id.to_string()], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, Option<String>>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, String>(5)?,
            r.get::<_, String>(6)?,
            r.get::<_, Option<String>>(7)?,
            r.get::<_, Option<f64>>(8)?,
            r.get::<_, Option<f64>>(9)?,
            r.get::<_, String>(10)?,
            r.get::<_, i64>(11)?,
            r.get::<_, String>(12)?,
        ))
    })?;
    for r in rows {
        let row = r?;
        let id = parse_uuid("locations_view.id", &row.0)?;
        map.insert(
            id,
            LocationProjection {
                id,
                workspace_id,
                parent_id: row.1.as_deref().map(|s| parse_uuid("locations_view.parent_id", s)).transpose()?,
                name: row.2,
                code: row.3,
                location_type: enum_from_sql("locations_view.location_type", &row.4)?,
                location_role: enum_from_sql("locations_view.location_role", &row.5)?,
                qr_token: row.6,
                rfid_epc: row.7,
                map_x: row.8,
                map_y: row.9,
                status: enum_from_sql("locations_view.status", &row.10)?,
                version: row.11,
                updated_at: row.12,
            },
        );
    }

    for (_op_id, intent) in load_active_entity_intents(conn)? {
        if let EntityUpsertIntent::Location {
            id,
            workspace_id: ws,
            parent_id,
            name,
            code,
            location_type,
            location_role,
            qr_token,
            rfid_epc,
            map_x,
            map_y,
            status,
            version,
            updated_at,
        } = intent
            && ws == workspace_id
        {
            map.insert(
                id,
                LocationProjection {
                    id,
                    workspace_id: ws,
                    parent_id,
                    name,
                    code,
                    location_type,
                    location_role,
                    qr_token,
                    rfid_epc,
                    map_x,
                    map_y,
                    status,
                    version,
                    updated_at,
                },
            );
        }
    }

    let mut out: Vec<LocationProjection> = map.into_values().collect();
    out.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
    Ok(out)
}

fn load_folded_suppliers(
    conn: &Connection,
    workspace_id: Uuid,
) -> StorageResult<Vec<SupplierProjection>> {
    let mut map: HashMap<Uuid, SupplierProjection> = HashMap::new();
    let mut stmt = conn.prepare(
        "SELECT id, name, phone_code, phone, email, avg_lead_time_days, notes, status, version, updated_at
         FROM suppliers_view
         WHERE workspace_id = ?1",
    )?;
    let rows = stmt.query_map(params![workspace_id.to_string()], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, Option<String>>(2)?,
            r.get::<_, Option<String>>(3)?,
            r.get::<_, Option<String>>(4)?,
            r.get::<_, Option<i32>>(5)?,
            r.get::<_, Option<String>>(6)?,
            r.get::<_, String>(7)?,
            r.get::<_, i64>(8)?,
            r.get::<_, String>(9)?,
        ))
    })?;
    for r in rows {
        let row = r?;
        let id = parse_uuid("suppliers_view.id", &row.0)?;
        map.insert(
            id,
            SupplierProjection {
                id,
                workspace_id,
                name: row.1,
                phone_code: row.2,
                phone: row.3,
                email: row.4,
                avg_lead_time_days: row.5,
                notes: row.6,
                status: enum_from_sql("suppliers_view.status", &row.7)?,
                version: row.8,
                updated_at: row.9,
            },
        );
    }

    for (_op_id, intent) in load_active_entity_intents(conn)? {
        if let EntityUpsertIntent::Supplier {
            id,
            workspace_id: ws,
            name,
            phone_code,
            phone,
            email,
            avg_lead_time_days,
            notes,
            status,
            version,
            updated_at,
        } = intent
            && ws == workspace_id
        {
            map.insert(
                id,
                SupplierProjection {
                    id,
                    workspace_id: ws,
                    name,
                    phone_code,
                    phone,
                    email,
                    avg_lead_time_days,
                    notes,
                    status,
                    version,
                    updated_at,
                },
            );
        }
    }

    let mut out: Vec<SupplierProjection> = map.into_values().collect();
    out.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
    Ok(out)
}

pub(crate) fn load_folded_items_map(
    conn: &Connection,
    workspace_id: Uuid,
) -> StorageResult<HashMap<Uuid, ItemProjection>> {
    let mut map: HashMap<Uuid, ItemProjection> = HashMap::new();
    let mut stmt = conn.prepare(
        "SELECT id, sku, barcode, qr_token, name, photo_media_id, template_item_code,
                item_kind, category, custom_attributes_json, base_unit, pack_size_note,
                min_stock, par_level, safety_stock_days, ordering_cost, holding_cost_annual,
                preferred_supplier_id, default_location_id, asset_status, maintenance_notes,
                next_maintenance_date, last_unit_cost, last_sale_price, currency, notes,
                status, version, updated_at
         FROM items_view
         WHERE workspace_id = ?1",
    )?;
    let rows = stmt.query_map(params![workspace_id.to_string()], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, Option<String>>(1)?,
            r.get::<_, Option<String>>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, Option<String>>(5)?,
            r.get::<_, Option<String>>(6)?,
            r.get::<_, String>(7)?,
            r.get::<_, String>(8)?,
            r.get::<_, String>(9)?,
            r.get::<_, String>(10)?,
            r.get::<_, Option<String>>(11)?,
            r.get::<_, i64>(12)?,
            r.get::<_, i64>(13)?,
            r.get::<_, i64>(14)?,
            r.get::<_, Option<String>>(15)?,
            r.get::<_, Option<String>>(16)?,
            r.get::<_, Option<String>>(17)?,
            r.get::<_, Option<String>>(18)?,
            r.get::<_, Option<String>>(19)?,
            r.get::<_, Option<String>>(20)?,
            r.get::<_, Option<String>>(21)?,
            r.get::<_, Option<String>>(22)?,
            r.get::<_, Option<String>>(23)?,
            r.get::<_, Option<String>>(24)?,
            r.get::<_, Option<String>>(25)?,
            r.get::<_, String>(26)?,
            r.get::<_, i64>(27)?,
            r.get::<_, String>(28)?,
        ))
    })?;
    for r in rows {
        let row = r?;
        let id = parse_uuid("items_view.id", &row.0)?;
        let thresholds = StockThresholds::new(
            parse_base_qty("items_view.min_stock", row.12)?,
            parse_base_qty("items_view.par_level", row.13)?,
        )?;
        map.insert(
            id,
            ItemProjection {
                id,
                workspace_id,
                sku: row.1,
                barcode: row.2,
                qr_token: row.3,
                name: row.4,
                photo_media_id: row.5.as_deref().map(|s| parse_uuid("items_view.photo_media_id", s)).transpose()?,
                template_item_code: row.6,
                item_kind: enum_from_sql("items_view.item_kind", &row.7)?,
                category: row.8,
                custom_attributes_json: row.9,
                base_unit: enum_from_sql("items_view.base_unit", &row.10)?,
                pack_size_note: row.11,
                thresholds,
                safety_stock_days: parse_base_qty("items_view.safety_stock_days", row.14)?,
                ordering_cost: row.15,
                holding_cost_annual: row.16,
                preferred_supplier_id: row.17.as_deref().map(|s| parse_uuid("items_view.preferred_supplier_id", s)).transpose()?,
                default_location_id: row.18.as_deref().map(|s| parse_uuid("items_view.default_location_id", s)).transpose()?,
                asset_status: row.19.as_deref().map(|s| enum_from_sql("items_view.asset_status", s)).transpose()?,
                maintenance_notes: row.20,
                next_maintenance_date: row.21.as_deref().map(|s| NaiveDate::parse_from_str(s, "%Y-%m-%d").map_err(|e| StorageError::InvalidStoredData { context: "items_view.next_maintenance_date", detail: e.to_string() })).transpose()?,
                last_unit_cost: row.22,
                last_sale_price: row.23,
                currency: row.24,
                notes: row.25,
                status: enum_from_sql("items_view.status", &row.26)?,
                version: row.27,
                updated_at: row.28,
            },
        );
    }

    for (_op_id, intent) in load_active_entity_intents(conn)? {
        match intent {
            EntityUpsertIntent::Item { item } if item.workspace_id == workspace_id => {
                let rec = *item;
                map.insert(
                    rec.id,
                    ItemProjection {
                        id: rec.id,
                        workspace_id: rec.workspace_id,
                        sku: rec.sku,
                        barcode: rec.barcode,
                        qr_token: rec.qr_token,
                        name: rec.name,
                        photo_media_id: rec.photo_media_id,
                        template_item_code: rec.template_item_code,
                        item_kind: rec.item_kind,
                        category: rec.category,
                        custom_attributes_json: rec.custom_attributes_json,
                        base_unit: rec.base_unit,
                        pack_size_note: rec.pack_size_note,
                        thresholds: StockThresholds::new(rec.min_stock, rec.par_level)?,
                        safety_stock_days: rec.safety_stock_days,
                        ordering_cost: rec.ordering_cost,
                        holding_cost_annual: rec.holding_cost_annual,
                        preferred_supplier_id: rec.preferred_supplier_id,
                        default_location_id: rec.default_location_id,
                        asset_status: rec.asset_status,
                        maintenance_notes: rec.maintenance_notes,
                        next_maintenance_date: rec.next_maintenance_date,
                        last_unit_cost: rec.last_unit_cost,
                        last_sale_price: rec.last_sale_price,
                        currency: rec.currency,
                        notes: rec.notes,
                        status: rec.status,
                        version: rec.version,
                        updated_at: rec.updated_at,
                    },
                );
            }
            EntityUpsertIntent::Category {
                workspace_id: ws,
                name,
                renamed_from: Some(old),
                ..
            } if ws == workspace_id => {
                let old_norm = old.trim().to_lowercase();
                for item in map.values_mut() {
                    if item.category.trim().to_lowercase() == old_norm {
                        item.category = name.clone();
                        item.version = item.version.saturating_add(1);
                    }
                }
            }
            _ => {}
        }
    }

    // Apply latest pending asset_status_change intent on top of ReusableAsset items.
    let mut delta_stmt = conn.prepare(
        "SELECT i.delta_json FROM local_intents i
         INNER JOIN sync_outbox o ON o.operation_id = i.operation_id
         WHERE i.active = 1 AND i.intent_kind = 'stock_delta'
         ORDER BY o.created_at ASC, o.operation_id ASC",
    )?;
    let delta_rows = delta_stmt.query_map([], |r| r.get::<_, String>(0))?;
    for raw in delta_rows {
        let intent: StockDeltaIntent = serde_json::from_str(&raw?)?;
        if intent.workspace_id == workspace_id
            && intent.movement_kind == MovementKind::AssetStatusChange
            && let Some(new_status) = intent.new_asset_status
            && let Some(item) = map.get_mut(&intent.item_id)
        {
            item.asset_status = Some(new_status);
        }
    }

    Ok(map)
}

fn load_folded_items(
    conn: &Connection,
    workspace_id: Uuid,
) -> StorageResult<Vec<ItemProjection>> {
    let map = load_folded_items_map(conn, workspace_id)?;
    let mut out: Vec<ItemProjection> = map.into_values().collect();
    out.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
    Ok(out)
}

fn load_folded_item_uoms(
    conn: &Connection,
    workspace_id: Uuid,
    item_id: Uuid,
) -> StorageResult<Vec<ItemUomProjection>> {
    let mut grouped = load_folded_workspace_item_uoms(conn, workspace_id)?;
    Ok(grouped.remove(&item_id).unwrap_or_default())
}

fn load_folded_workspace_item_uoms(
    conn: &Connection,
    workspace_id: Uuid,
) -> StorageResult<HashMap<Uuid, Vec<ItemUomProjection>>> {
    let mut per_item: HashMap<Uuid, HashMap<Uuid, ItemUomProjection>> = HashMap::new();
    let mut stmt = conn.prepare(
        "SELECT id, item_id, uom_code, uom_label, factor_to_base, barcode, usage_role, version, updated_at
         FROM item_uoms_view
         WHERE workspace_id = ?1",
    )?;
    let rows = stmt.query_map(params![workspace_id.to_string()], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, i64>(4)?,
            r.get::<_, Option<String>>(5)?,
            r.get::<_, String>(6)?,
            r.get::<_, i64>(7)?,
            r.get::<_, String>(8)?,
        ))
    })?;
    for r in rows {
        let row = r?;
        let id = parse_uuid("item_uoms_view.id", &row.0)?;
        let item_id = parse_uuid("item_uoms_view.item_id", &row.1)?;
        per_item.entry(item_id).or_default().insert(
            id,
            ItemUomProjection {
                id,
                workspace_id,
                item_id,
                uom_code: row.2,
                uom_label: row.3,
                factor_to_base: parse_base_qty("item_uoms_view.factor_to_base", row.4)?,
                barcode: row.5,
                usage_role: enum_from_sql("item_uoms_view.usage_role", &row.6)?,
                version: row.7,
                updated_at: row.8,
            },
        );
    }

    for (_op_id, intent) in load_active_entity_intents(conn)? {
        match intent {
            EntityUpsertIntent::Item { item }
                if item.workspace_id == workspace_id
                    && (item.uoms_replaced || !item.uoms.is_empty()) =>
            {
                let map = per_item.entry(item.id).or_default();
                map.clear();
                for u in &item.uoms {
                    map.insert(u.id, ItemUomProjection::from(u));
                }
            }
            EntityUpsertIntent::ItemUom { uom } if uom.workspace_id == workspace_id => {
                per_item
                    .entry(uom.item_id)
                    .or_default()
                    .insert(uom.id, ItemUomProjection::from(&uom));
            }
            _ => {}
        }
    }

    let mut out = HashMap::with_capacity(per_item.len());
    for (item_id, map) in per_item {
        let mut list: Vec<ItemUomProjection> = map.into_values().collect();
        list.sort_by(|a, b| {
            a.factor_to_base
                .cmp(&b.factor_to_base)
                .then_with(|| a.uom_code.cmp(&b.uom_code))
        });
        out.insert(item_id, list);
    }
    Ok(out)
}

fn load_folded_rfid_tags(
    conn: &Connection,
    workspace_id: Uuid,
) -> StorageResult<Vec<RfidTagProjection>> {
    let mut map: HashMap<Uuid, RfidTagProjection> = HashMap::new();
    let mut stmt = conn.prepare(
        "SELECT id, epc, tid, tag_type, target_type, item_id, item_uom_id, batch_id, location_id, status, assigned_at, last_seen_at, version, updated_at
         FROM rfid_tags_view
         WHERE workspace_id = ?1",
    )?;
    let rows = stmt.query_map(params![workspace_id.to_string()], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, Option<String>>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, Option<String>>(5)?,
            r.get::<_, Option<String>>(6)?,
            r.get::<_, Option<String>>(7)?,
            r.get::<_, Option<String>>(8)?,
            r.get::<_, String>(9)?,
            r.get::<_, String>(10)?,
            r.get::<_, Option<String>>(11)?,
            r.get::<_, i64>(12)?,
            r.get::<_, String>(13)?,
        ))
    })?;
    for r in rows {
        let row = r?;
        let id = parse_uuid("rfid_tags_view.id", &row.0)?;
        map.insert(
            id,
            RfidTagProjection {
                id,
                workspace_id,
                epc: row.1,
                tid: row.2,
                tag_type: enum_from_sql("rfid_tags_view.tag_type", &row.3)?,
                target_type: enum_from_sql("rfid_tags_view.target_type", &row.4)?,
                item_id: row.5.as_deref().map(|s| parse_uuid("rfid_tags_view.item_id", s)).transpose()?,
                item_uom_id: row.6.as_deref().map(|s| parse_uuid("rfid_tags_view.item_uom_id", s)).transpose()?,
                batch_id: row.7.as_deref().map(|s| parse_uuid("rfid_tags_view.batch_id", s)).transpose()?,
                location_id: row.8.as_deref().map(|s| parse_uuid("rfid_tags_view.location_id", s)).transpose()?,
                status: enum_from_sql("rfid_tags_view.status", &row.9)?,
                assigned_at: row.10,
                last_seen_at: row.11,
                version: row.12,
                updated_at: row.13,
            },
        );
    }

    for (_op_id, intent) in load_active_entity_intents(conn)? {
        if let EntityUpsertIntent::RfidTag {
            id,
            workspace_id: ws,
            epc,
            tid,
            tag_type,
            target_type,
            item_id,
            item_uom_id,
            batch_id,
            location_id,
            status,
            assigned_at,
            last_seen_at,
            version,
            updated_at,
        } = intent
            && ws == workspace_id
        {
            map.insert(
                id,
                RfidTagProjection {
                    id,
                    workspace_id: ws,
                    epc,
                    tid,
                    tag_type,
                    target_type,
                    item_id,
                    item_uom_id,
                    batch_id,
                    location_id,
                    status,
                    assigned_at,
                    last_seen_at,
                    version,
                    updated_at,
                },
            );
        }
    }

    let mut out: Vec<RfidTagProjection> = map.into_values().collect();
    out.sort_by(|a, b| b.assigned_at.cmp(&a.assigned_at).then_with(|| a.epc.cmp(&b.epc)));
    Ok(out)
}

fn load_folded_item_batches(
    conn: &Connection,
    workspace_id: Uuid,
    item_id: Uuid,
    loc_names: &HashMap<Uuid, String>,
    local_civil_date: NaiveDate,
) -> StorageResult<Vec<FoldedBatchSummary>> {
    let status_overrides = load_active_batch_status_intents(conn)?;
    let mut override_map: HashMap<Uuid, (BatchStatus, Option<String>)> = HashMap::new();
    for intent in status_overrides {
        if intent.workspace_id == workspace_id && intent.item_id == item_id {
            override_map.insert(intent.batch_id, (intent.status, intent.quarantine_reason));
        }
    }

    let mut stmt = conn.prepare(
        "SELECT id, location_id, batch_code, expires_at, qty_remaining, status, quarantine_reason, version
         FROM batches_view
         WHERE workspace_id = ?1 AND item_id = ?2",
    )?;
    let rows = stmt.query_map(params![workspace_id.to_string(), item_id.to_string()], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, i64>(4)?,
            r.get::<_, String>(5)?,
            r.get::<_, Option<String>>(6)?,
            r.get::<_, i64>(7)?,
        ))
    })?;

    let mut batch_deltas: HashMap<Uuid, i64> = HashMap::new();
    let mut pending_new_batches = Vec::new();
    let mut intent_stmt = conn.prepare(
        "SELECT operation_id, delta_json FROM local_intents
         WHERE active = 1 AND intent_kind = 'stock_delta' AND entity_id = ?1",
    )?;
    let intent_rows = intent_stmt.query_map(params![item_id.to_string()], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
    })?;
    for row in intent_rows {
        let (op_raw, delta_raw) = row?;
        let op_id = parse_uuid("local_intents.operation_id", &op_raw)?;
        let intent: StockDeltaIntent = serde_json::from_str(&delta_raw)?;
        if intent.workspace_id != workspace_id {
            continue;
        }
        if let Some(batch_id) = intent.batch_id {
            *batch_deltas.entry(batch_id).or_insert(0) += i64::from(intent.qty_delta);
        } else if intent.qty_delta > 0
            && let Some(batch_code) = intent.batch_code
            && let Some(expires_at) = intent.expires_at
        {
            pending_new_batches.push(FoldedBatchSummary {
                id: None,
                pending_operation_id: Some(op_id),
                location_id: intent.location_id,
                location_name: loc_names
                    .get(&intent.location_id)
                    .cloned()
                    .unwrap_or_default(),
                batch_code,
                expires_at,
                qty_remaining: u32::try_from(intent.qty_delta).unwrap_or(0),
                status: BatchStatus::Active,
                quarantine_reason: None,
                expiry_band: classify_expiry_band(expires_at, local_civil_date),
                version: 1,
                is_pending_sync: true,
            });
        }
    }
    for (op_id, rec) in load_restock_receive_batches_for_item(conn, workspace_id, item_id)? {
        pending_new_batches.push(FoldedBatchSummary {
            id: None,
            pending_operation_id: Some(op_id),
            location_id: rec.location_id,
            location_name: loc_names
                .get(&rec.location_id)
                .cloned()
                .unwrap_or_default(),
            batch_code: rec.batch_code,
            expires_at: rec.expires_at,
            qty_remaining: rec.qty,
            status: BatchStatus::Active,
            quarantine_reason: None,
            expiry_band: classify_expiry_band(rec.expires_at, local_civil_date),
            version: 1,
            is_pending_sync: true,
        });
    }

    let mut out = Vec::new();
    for r in rows {
        let row = r?;
        let id = parse_uuid("batches_view.id", &row.0)?;
        let location_id = parse_uuid("batches_view.location_id", &row.1)?;
        let expires_at = NaiveDate::parse_from_str(&row.3, "%Y-%m-%d").map_err(|err| {
            StorageError::InvalidStoredData {
                context: "batches_view.expires_at",
                detail: err.to_string(),
            }
        })?;
        let accepted_qty = parse_base_qty("batches_view.qty_remaining", row.4)?;
        let pending_delta = batch_deltas.get(&id).copied().unwrap_or(0);
        let qty_remaining = fold_qty_u32(item_id, location_id, accepted_qty, pending_delta)?;
        let mut status: BatchStatus = enum_from_sql("batches_view.status", &row.5)?;
        let mut quarantine_reason = row.6;
        if let Some((ov_status, ov_reason)) = override_map.get(&id) {
            status = *ov_status;
            quarantine_reason = ov_reason.clone();
        }
        if status == BatchStatus::Active && qty_remaining == 0 {
            status = BatchStatus::Depleted;
        }
        out.push(FoldedBatchSummary {
            id: Some(id),
            pending_operation_id: None,
            location_id,
            location_name: loc_names.get(&location_id).cloned().unwrap_or_default(),
            batch_code: row.2,
            expires_at,
            qty_remaining,
            status,
            quarantine_reason,
            expiry_band: classify_expiry_band(expires_at, local_civil_date),
            version: row.7,
            is_pending_sync: false,
        });
    }
    out.extend(pending_new_batches);
    out.sort_by(|a, b| {
        a.expires_at
            .cmp(&b.expires_at)
            .then_with(|| a.id.cmp(&b.id))
            .then_with(|| a.pending_operation_id.cmp(&b.pending_operation_id))
    });
    Ok(out)
}

fn load_folded_item_movements(
    conn: &Connection,
    workspace_id: Uuid,
    item_id: Uuid,
    loc_names: &HashMap<Uuid, String>,
) -> StorageResult<Vec<FoldedMovementSummary>> {
    let mut out = Vec::new();

    // Prepend active pending local stock movements for immediate visibility.
    let mut intent_stmt = conn.prepare(
        "SELECT i.operation_id, i.delta_json, o.payload_json, i.occurred_at
         FROM local_intents i
         INNER JOIN sync_outbox o ON o.operation_id = i.operation_id
         WHERE i.active = 1 AND i.intent_kind = 'stock_delta' AND i.entity_id = ?1
         ORDER BY i.occurred_at DESC, i.operation_id DESC",
    )?;
    let intent_rows = intent_stmt.query_map(params![item_id.to_string()], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
        ))
    })?;
    for r in intent_rows {
        let (op_raw, delta_raw, payload_raw, occurred_at) = r?;
        let op_id = parse_uuid("local_intents.operation_id", &op_raw)?;
        let intent: StockDeltaIntent = serde_json::from_str(&delta_raw)?;
        if intent.workspace_id != workspace_id {
            continue;
        }
        let reason = serde_json::from_str::<serde_json::Value>(&payload_raw)
            .ok()
            .and_then(|v| v.get("reason").and_then(|r| r.as_str()).map(str::to_string));
        out.push(FoldedMovementSummary {
            id: None,
            operation_id: Some(op_id),
            location_id: intent.location_id,
            location_name: loc_names.get(&intent.location_id).cloned().unwrap_or_default(),
            target_location_id: intent.target_location_id,
            target_location_name: intent
                .target_location_id
                .and_then(|id| loc_names.get(&id).cloned()),
            batch_id: intent.batch_id,
            rfid_tag_id: None,
            movement_kind: intent.movement_kind,
            capture_method: intent.capture_method,
            qty_delta: intent.qty_delta,
            qty_before: None,
            qty_after: None,
            reason,
            occurred_at,
            is_pending_sync: true,
        });
    }

    let mut stmt = conn.prepare(
        "SELECT id, operation_id, location_id, target_location_id, batch_id, rfid_tag_id,
                movement_kind, capture_method, qty_delta, qty_before, qty_after, reason, occurred_at
         FROM movements_view
         WHERE workspace_id = ?1 AND item_id = ?2
         ORDER BY occurred_at DESC, id DESC
         LIMIT 200",
    )?;
    let rows = stmt.query_map(params![workspace_id.to_string(), item_id.to_string()], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, Option<String>>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, Option<String>>(3)?,
            r.get::<_, Option<String>>(4)?,
            r.get::<_, Option<String>>(5)?,
            r.get::<_, String>(6)?,
            r.get::<_, String>(7)?,
            r.get::<_, i32>(8)?,
            r.get::<_, i64>(9)?,
            r.get::<_, i64>(10)?,
            r.get::<_, Option<String>>(11)?,
            r.get::<_, String>(12)?,
        ))
    })?;
    for r in rows {
        let row = r?;
        let id = parse_uuid("movements_view.id", &row.0)?;
        let location_id = parse_uuid("movements_view.location_id", &row.2)?;
        let target_location_id = row
            .3
            .as_deref()
            .map(|s| parse_uuid("movements_view.target_location_id", s))
            .transpose()?;
        out.push(FoldedMovementSummary {
            id: Some(id),
            operation_id: row
                .1
                .as_deref()
                .map(|s| parse_uuid("movements_view.operation_id", s))
                .transpose()?,
            location_id,
            location_name: loc_names.get(&location_id).cloned().unwrap_or_default(),
            target_location_id,
            target_location_name: target_location_id.and_then(|id| loc_names.get(&id).cloned()),
            batch_id: row
                .4
                .as_deref()
                .map(|s| parse_uuid("movements_view.batch_id", s))
                .transpose()?,
            rfid_tag_id: row
                .5
                .as_deref()
                .map(|s| parse_uuid("movements_view.rfid_tag_id", s))
                .transpose()?,
            movement_kind: enum_from_sql("movements_view.movement_kind", &row.6)?,
            capture_method: enum_from_sql("movements_view.capture_method", &row.7)?,
            qty_delta: row.8,
            qty_before: Some(parse_base_qty("movements_view.qty_before", row.9)?),
            qty_after: Some(parse_base_qty("movements_view.qty_after", row.10)?),
            reason: row.11,
            occurred_at: row.12,
            is_pending_sync: false,
        });
    }

    Ok(out)
}

fn load_folded_incidents(
    conn: &Connection,
    workspace_id: Uuid,
) -> StorageResult<Vec<IncidentProjection>> {
    let mut map: HashMap<Uuid, IncidentProjection> = HashMap::new();
    let mut stmt = conn.prepare(
        "SELECT id, incident_type, item_id, location_id, restock_order_id, batch_id,
                scan_session_id, unknown_epc, photo_media_id, notes, status,
                actor_user_id, resolved_by_user_id, created_at, resolved_at, resolution_note
         FROM incidents_view
         WHERE workspace_id = ?1",
    )?;
    let rows = stmt.query_map(params![workspace_id.to_string()], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, Option<String>>(2)?,
            r.get::<_, Option<String>>(3)?,
            r.get::<_, Option<String>>(4)?,
            r.get::<_, Option<String>>(5)?,
            r.get::<_, Option<String>>(6)?,
            r.get::<_, Option<String>>(7)?,
            r.get::<_, Option<String>>(8)?,
            r.get::<_, Option<String>>(9)?,
            r.get::<_, String>(10)?,
            r.get::<_, Option<String>>(11)?,
            r.get::<_, Option<String>>(12)?,
            r.get::<_, String>(13)?,
            r.get::<_, Option<String>>(14)?,
            r.get::<_, Option<String>>(15)?,
        ))
    })?;
    for r in rows {
        let row = r?;
        let id = parse_uuid("incidents_view.id", &row.0)?;
        map.insert(
            id,
            IncidentProjection {
                id,
                workspace_id,
                incident_type: enum_from_sql("incidents_view.incident_type", &row.1)?,
                item_id: row.2.as_deref().map(|s| parse_uuid("incidents_view.item_id", s)).transpose()?,
                location_id: row.3.as_deref().map(|s| parse_uuid("incidents_view.location_id", s)).transpose()?,
                restock_order_id: row.4.as_deref().map(|s| parse_uuid("incidents_view.restock_order_id", s)).transpose()?,
                batch_id: row.5.as_deref().map(|s| parse_uuid("incidents_view.batch_id", s)).transpose()?,
                scan_session_id: row.6.as_deref().map(|s| parse_uuid("incidents_view.scan_session_id", s)).transpose()?,
                unknown_epc: row.7,
                photo_media_id: row.8.as_deref().map(|s| parse_uuid("incidents_view.photo_media_id", s)).transpose()?,
                notes: row.9,
                resolution_note: row.15,
                status: enum_from_sql("incidents_view.status", &row.10)?,
                actor_user_id: row.11.as_deref().map(|s| parse_uuid("incidents_view.actor_user_id", s)).transpose()?,
                resolved_by_user_id: row.12.as_deref().map(|s| parse_uuid("incidents_view.resolved_by_user_id", s)).transpose()?,
                created_at: row.13,
                resolved_at: row.14,
            },
        );
    }

    for (_op_id, upsert) in load_active_incident_upsert_intents(conn)? {
        if upsert.incident.workspace_id == workspace_id {
            map.insert(upsert.incident.id, upsert.incident);
        }
    }
    for discrepancy in load_restock_receive_discrepancies(conn, workspace_id)? {
        map.insert(discrepancy.id, discrepancy);
    }
    for res in load_active_incident_resolve_intents(conn)? {
        if res.workspace_id == workspace_id
            && let Some(inc) = map.get_mut(&res.incident_id)
        {
            inc.status = res.status;
            inc.resolved_at = Some(res.resolved_at);
            if let Some(note) = res.notes {
                inc.notes = Some(note);
            }
            if let Some(resolution_note) = res.resolution_note {
                inc.resolution_note = Some(resolution_note);
            }
        }
    }

    let mut out: Vec<IncidentProjection> = map.into_values().collect();
    out.sort_by(|a, b| {
        let a_open = a.status == IncidentStatus::Open;
        let b_open = b.status == IncidentStatus::Open;
        b_open
            .cmp(&a_open)
            .then_with(|| b.created_at.cmp(&a.created_at))
            .then_with(|| b.id.cmp(&a.id))
    });
    Ok(out)
}

pub(crate) fn load_folded_categories(
    conn: &Connection,
    workspace_id: Uuid,
    include_inactive: bool,
) -> StorageResult<Vec<CategoryProjection>> {
    let mut map: HashMap<Uuid, CategoryProjection> = HashMap::new();
    let mut stmt = conn.prepare(
        "SELECT id, name, status, version, created_at, updated_at
         FROM categories_view
         WHERE workspace_id = ?1",
    )?;
    let rows = stmt.query_map(params![workspace_id.to_string()], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, i64>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, String>(5)?,
        ))
    })?;
    for r in rows {
        let row = r?;
        let id = parse_uuid("categories_view.id", &row.0)?;
        map.insert(
            id,
            CategoryProjection {
                id,
                workspace_id,
                name: row.1,
                status: enum_from_sql("categories_view.status", &row.2)?,
                version: row.3,
                created_at: row.4,
                updated_at: row.5,
            },
        );
    }

    for (_op_id, intent) in load_active_entity_intents(conn)? {
        if let EntityUpsertIntent::Category {
            id,
            workspace_id: ws,
            name,
            status,
            version,
            created_at,
            updated_at,
            ..
        } = intent
            && ws == workspace_id
        {
            map.insert(
                id,
                CategoryProjection {
                    id,
                    workspace_id: ws,
                    name,
                    status,
                    version,
                    created_at,
                    updated_at,
                },
            );
        }
    }

    let mut out: Vec<CategoryProjection> = map
        .into_values()
        .filter(|c| include_inactive || c.status == EntityStatus::Active)
        .collect();
    out.sort_by(|a, b| {
        a.name
            .trim()
            .to_lowercase()
            .cmp(&b.name.trim().to_lowercase())
            .then_with(|| a.id.cmp(&b.id))
    });
    Ok(out)
}

impl Storage {
    /// Lists folded workspace categories (`categories_view` + active `entity_upsert` intents).
    pub fn list_categories(
        &self,
        workspace_id: Uuid,
        include_inactive: bool,
    ) -> StorageResult<Vec<CategoryProjection>> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Deferred)?;
        load_folded_categories(&tx, workspace_id, include_inactive)
    }

    /// Lists active folded workspace categories for catalog selectors and management.
    pub fn query_catalog_categories(
        &self,
        workspace_id: Uuid,
    ) -> StorageResult<Vec<CategoryProjection>> {
        self.list_categories(workspace_id, false)
    }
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
