use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use chrono::{Days, Local, NaiveDate};
use magatzem_core::{
    AssetStatus, BatchStatus, CaptureMethod, CountingUnit, ItemKind, LocationRole, LocationType,
    MovementKind, StockThresholds, WorkspacePermissions, WorkspaceRole,
};
use magatzem_storage::{
    BatchProjection, DashboardBundle, DashboardQuery, EnqueueMovementInput, EntityStatus,
    ItemProjection, LocationProjection, SnapshotProjection, StockBalanceProjection, Storage,
    StorageError, StorageResult, WorkspaceContextProjection,
};
use magatzem_ui::{
    DashboardAlertCounts, DashboardData, DashboardLocationOption, DashboardRowViewModel,
    QuickAdjustRequest,
};
use uuid::Uuid;

/// Resolves the desktop SQLite database path from `MAGATZEM_DB_PATH` or `%LOCALAPPDATA%\magatzem\magatzem.db`.
#[must_use]
pub fn resolve_db_path() -> PathBuf {
    let override_path = std::env::var("MAGATZEM_DB_PATH").ok();
    let local_app_data = std::env::var_os("LOCALAPPDATA")
        .or_else(|| std::env::var_os("XDG_DATA_HOME"))
        .map(PathBuf::from);
    resolve_db_path_from(override_path.as_deref(), local_app_data.as_deref())
}

/// Pure helper resolving the SQLite path from an explicit override and local app-data directory.
#[must_use]
pub fn resolve_db_path_from(override_path: Option<&str>, local_app_data: Option<&Path>) -> PathBuf {
    if let Some(custom) = override_path.map(str::trim).filter(|p| !p.is_empty()) {
        return PathBuf::from(custom);
    }
    if let Some(base) = local_app_data.filter(|p| !p.as_os_str().is_empty()) {
        return base.join("magatzem").join("magatzem.db");
    }
    PathBuf::from("magatzem.db")
}

/// Returns the current local civil date used for expiration band classification on the dashboard.
#[must_use]
pub fn local_civil_date() -> NaiveDate {
    Local::now().date_naive()
}

/// Formats `StorageError` values into concise, actionable Spanish operator messages.
#[must_use]
pub fn format_storage_error(err: &StorageError) -> String {
    match err {
        StorageError::InsufficientStock {
            available_qty,
            requested_delta,
            ..
        } => format!(
            "Saldo insuficiente: disponible {available_qty}, ajuste solicitado {requested_delta}."
        ),
        StorageError::ForbiddenPermission { permission } => format!(
            "Sin permiso local ({permission}) para registrar movimientos de stock."
        ),
        StorageError::QuantityOverflow { .. } => {
            "El ajuste excede el límite máximo entero permitido.".to_string()
        }
        StorageError::NotFound {
            entity: "workspace_context_view",
            ..
        } => "No hay un almacén sincronizado localmente todavía.".to_string(),
        StorageError::NotFound { entity, .. } => {
            format!("Elemento o contexto no disponible localmente ({entity}).")
        }
        StorageError::InvalidInput { message } => message.clone(),
        other => format!("No se pudo completar la operación local: {other}"),
    }
}

/// Thread-safe desktop application service bridging `magatzem-ui` and `magatzem-storage`.
#[derive(Clone)]
pub struct DesktopAppService {
    storage: Arc<Mutex<Storage>>,
    workspace_id: Uuid,
    db_path: PathBuf,
}

impl DesktopAppService {
    /// Opens SQLite for the desktop binary, seeding demo data only in debug builds
    /// or when `MAGATZEM_DEMO_SEED=1` is explicitly set.
    pub fn open_for_desktop(
        db_path: impl AsRef<Path>,
        local_civil_date: NaiveDate,
    ) -> StorageResult<Self> {
        let allow_demo_seed = cfg!(debug_assertions)
            || std::env::var("MAGATZEM_DEMO_SEED").ok().as_deref() == Some("1");
        if allow_demo_seed {
            Self::open(db_path, local_civil_date)
        } else {
            let path = db_path.as_ref().to_path_buf();
            ensure_parent_dir(&path)?;
            Self::open_existing(path)
        }
    }

    /// Opens (and migrates) the SQLite store at `db_path`, seeding a local demo workspace if empty.
    pub fn open(db_path: impl AsRef<Path>, local_civil_date: NaiveDate) -> StorageResult<Self> {
        let path = db_path.as_ref().to_path_buf();
        ensure_parent_dir(&path)?;

        let mut storage = Storage::open(&path)?;
        let workspace_id = match storage.active_workspace_id()? {
            Some(existing_ws) => existing_ws,
            None => seed_demo_workspace(&mut storage, local_civil_date)?,
        };

        Ok(Self {
            storage: Arc::new(Mutex::new(storage)),
            workspace_id,
            db_path: path,
        })
    }

    /// Opens an already initialized SQLite store at `db_path` without inserting demo data.
    pub fn open_existing(db_path: impl AsRef<Path>) -> StorageResult<Self> {
        let path = db_path.as_ref().to_path_buf();
        let storage = Storage::open(&path)?;
        let workspace_id = storage
            .active_workspace_id()?
            .ok_or_else(|| StorageError::NotFound {
                entity: "workspace_context_view",
                id: path.display().to_string(),
            })?;

        Ok(Self {
            storage: Arc::new(Mutex::new(storage)),
            workspace_id,
            db_path: path,
        })
    }

    /// Active workspace identifier served by this desktop service.
    #[must_use]
    pub fn workspace_id(&self) -> Uuid {
        self.workspace_id
    }

    /// Path to the opened SQLite database file.
    #[must_use]
    pub fn db_path(&self) -> &Path {
        &self.db_path
    }

    /// Reads the folded Daily Status Dashboard snapshot from SQLite.
    pub fn load_dashboard(&self, local_civil_date: NaiveDate) -> StorageResult<DashboardData> {
        let guard = self.lock_storage()?;
        read_dashboard_data(&guard, self.workspace_id, local_civil_date)
    }

    /// Enqueues an offline `-1`/`+1` movement (`sync_outbox` + `local_intents` inside `BEGIN IMMEDIATE`)
    /// and returns the refreshed folded `DashboardData`.
    pub fn apply_quick_adjust(
        &self,
        request: QuickAdjustRequest,
        local_civil_date: NaiveDate,
    ) -> StorageResult<DashboardData> {
        let (movement_kind, reason) = match request.qty_delta {
            -1 => (MovementKind::UsageOut, "Ajuste rápido tablero (-1)"),
            1 => (MovementKind::PurchaseIn, "Ajuste rápido tablero (+1)"),
            delta => {
                return Err(StorageError::InvalidInput {
                    message: format!("quick adjust only supports -1 or +1, got {delta}"),
                });
            }
        };

        let mut guard = self.lock_storage()?;
        if request.qty_delta > 0
            && guard.item_kind(self.workspace_id, request.item_id)?
                == Some(ItemKind::ExpirableConsumable)
        {
            return Err(StorageError::InvalidInput {
                message: "Los consumibles caducables requieren lote y fecha de caducidad para ingresos (+1).".to_string(),
            });
        }

        guard.enqueue_stock_movement(EnqueueMovementInput {
            workspace_id: self.workspace_id,
            item_id: request.item_id,
            location_id: request.location_id,
            movement_kind,
            capture_method: CaptureMethod::Manual,
            qty_delta: request.qty_delta,
            batch_id: None,
            reason: Some(reason.to_string()),
            depends_on: Vec::new(),
        })?;

        read_dashboard_data(&guard, self.workspace_id, local_civil_date)
    }

    fn lock_storage(&self) -> StorageResult<std::sync::MutexGuard<'_, Storage>> {
        self.storage.lock().map_err(|_| StorageError::InvalidInput {
            message: "local SQLite storage lock was poisoned".to_string(),
        })
    }
}

fn ensure_parent_dir(db_path: &Path) -> StorageResult<()> {
    if let Some(parent) = db_path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    Ok(())
}

fn read_dashboard_data(
    storage: &Storage,
    workspace_id: Uuid,
    local_civil_date: NaiveDate,
) -> StorageResult<DashboardData> {
    let bundle = storage.query_dashboard_bundle(&DashboardQuery {
        workspace_id,
        local_civil_date,
        location_id: None,
        item_kind: None,
        search: None,
    })?;

    Ok(map_dashboard_bundle(bundle))
}

fn map_dashboard_bundle(bundle: DashboardBundle) -> DashboardData {
    let DashboardBundle {
        workspace_name,
        locations,
        snapshot,
        pending_review,
        failed_media: _,
    } = bundle;

    let locations = locations
        .into_iter()
        .map(|(id, name)| DashboardLocationOption { id, name })
        .collect();

    let alerts = DashboardAlertCounts {
        out_of_stock: snapshot.alerts.out_of_stock_count,
        low_stock: snapshot.alerts.low_stock_count,
        expired: snapshot.alerts.expired_count,
        expiring_30d: snapshot.alerts.expiring_30d_count,
        open_incidents: snapshot.alerts.open_incidents_count,
        pending_review: snapshot.alerts.pending_review_count,
    };

    let mut pending_review_item_ids = Vec::new();
    for entry in &pending_review {
        if (entry.entity_type == "stock_balance" || entry.entity_type == "item")
            && let Ok(id) = Uuid::parse_str(&entry.entity_id)
            && !pending_review_item_ids.contains(&id)
        {
            pending_review_item_ids.push(id);
        }
    }
    let pending_review_summary = pending_review.first().map(|first| {
        let code = first
            .error_code
            .map(magatzem_core::ApiErrorCode::as_str)
            .unwrap_or_else(|| first.action.as_str());
        let detail = first
            .error_message
            .as_deref()
            .filter(|m| !m.trim().is_empty())
            .unwrap_or("requiere revisión al sincronizar");
        let extra = if pending_review.len() > 1 {
            format!(" (+{} más)", pending_review.len() - 1)
        } else {
            String::new()
        };
        format!(
            "Por revisar ({}): {} — {}{}",
            pending_review.len(),
            code,
            detail,
            extra
        )
    });

    let rows = snapshot
        .items
        .into_iter()
        .map(|row| DashboardRowViewModel {
            item_id: row.item_id,
            sku: row.sku,
            barcode: row.barcode,
            name: row.name,
            item_kind: row.item_kind,
            category: row.category,
            base_unit: row.base_unit,
            location_id: row.location_id,
            location_name: row.location_name,
            accepted_qty: row.accepted_qty,
            pending_delta: row.pending_delta,
            folded_qty: row.folded_qty,
            item_total_folded_qty: row.item_total_folded_qty,
            min_stock: row.min_stock,
            par_level: row.par_level,
            stock_status: row.stock_status,
            suggested_restock_qty: row.suggested_restock_qty,
            has_expired_batch: row.has_expired_batch,
            has_expiring_30d_batch: row.has_expiring_30d_batch,
        })
        .collect();

    DashboardData {
        workspace_name,
        locations,
        alerts,
        pending_review_item_ids,
        pending_review_summary,
        rows,
    }
}

fn seed_demo_workspace(storage: &mut Storage, local_civil_date: NaiveDate) -> StorageResult<Uuid> {
    let workspace_id = Uuid::now_v7();
    let loc_shelf = Uuid::now_v7();
    let loc_counter = Uuid::now_v7();
    let item_gloves = Uuid::now_v7();
    let item_reagent = Uuid::now_v7();
    let item_labels = Uuid::now_v7();
    let item_scanner = Uuid::now_v7();
    let batch_reagent = Uuid::now_v7();

    let updated_at = format!("{}T00:00:00.000000Z", local_civil_date.format("%Y-%m-%d"));
    let expiring_date = local_civil_date
        .checked_add_days(Days::new(15))
        .unwrap_or(local_civil_date);

    let snapshot = SnapshotProjection {
        workspace: WorkspaceContextProjection {
            workspace_id,
            name: "Almacén Principal".to_string(),
            time_zone: "UTC".to_string(),
            default_currency: "EUR".to_string(),
            role: WorkspaceRole::Owner,
            permissions: WorkspacePermissions::owner_all(),
            updated_at: updated_at.clone(),
        },
        cursor: 0,
        snapshot_at: updated_at.clone(),
        locations: vec![
            LocationProjection {
                id: loc_shelf,
                workspace_id,
                parent_id: None,
                name: "Estantería A".to_string(),
                code: "EST-A".to_string(),
                location_type: LocationType::Rack,
                location_role: LocationRole::PickFace,
                qr_token: format!("QR-LOC-{loc_shelf}"),
                rfid_epc: None,
                map_x: None,
                map_y: None,
                status: EntityStatus::Active,
                version: 1,
                updated_at: updated_at.clone(),
            },
            LocationProjection {
                id: loc_counter,
                workspace_id,
                parent_id: None,
                name: "Mostrador".to_string(),
                code: "MOST-1".to_string(),
                location_type: LocationType::Zone,
                location_role: LocationRole::Dock,
                qr_token: format!("QR-LOC-{loc_counter}"),
                rfid_epc: None,
                map_x: None,
                map_y: None,
                status: EntityStatus::Active,
                version: 1,
                updated_at: updated_at.clone(),
            },
        ],
        suppliers: Vec::new(),
        items: vec![
            ItemProjection {
                id: item_gloves,
                workspace_id,
                sku: Some("GUA-NIT-M".to_string()),
                barcode: Some("8412345000011".to_string()),
                qr_token: format!("QR-ITEM-{item_gloves}"),
                name: "Guantes nitrilo M".to_string(),
                photo_media_id: None,
                template_item_code: None,
                item_kind: ItemKind::Consumable,
                category: "EPP".to_string(),
                custom_attributes_json: "{}".to_string(),
                base_unit: CountingUnit::Box,
                pack_size_note: Some("Caja de 100 u.".to_string()),
                thresholds: StockThresholds::new(4, 16)?,
                safety_stock_days: 7,
                ordering_cost: None,
                holding_cost_annual: None,
                preferred_supplier_id: None,
                default_location_id: Some(loc_shelf),
                asset_status: None,
                maintenance_notes: None,
                next_maintenance_date: None,
                last_unit_cost: None,
                last_sale_price: None,
                currency: None,
                notes: None,
                status: EntityStatus::Active,
                version: 1,
                updated_at: updated_at.clone(),
            },
            ItemProjection {
                id: item_reagent,
                workspace_id,
                sku: Some("REA-GLU-500".to_string()),
                barcode: Some("8412345000028".to_string()),
                qr_token: format!("QR-ITEM-{item_reagent}"),
                name: "Solución buffer 500 ml".to_string(),
                photo_media_id: None,
                template_item_code: None,
                item_kind: ItemKind::ExpirableConsumable,
                category: "Reactivos".to_string(),
                custom_attributes_json: "{}".to_string(),
                base_unit: CountingUnit::Bottle,
                pack_size_note: None,
                thresholds: StockThresholds::new(3, 10)?,
                safety_stock_days: 10,
                ordering_cost: None,
                holding_cost_annual: None,
                preferred_supplier_id: None,
                default_location_id: Some(loc_shelf),
                asset_status: None,
                maintenance_notes: None,
                next_maintenance_date: None,
                last_unit_cost: None,
                last_sale_price: None,
                currency: None,
                notes: None,
                status: EntityStatus::Active,
                version: 1,
                updated_at: updated_at.clone(),
            },
            ItemProjection {
                id: item_labels,
                workspace_id,
                sku: Some("ETQ-TER-50".to_string()),
                barcode: Some("8412345000035".to_string()),
                qr_token: format!("QR-ITEM-{item_labels}"),
                name: "Rollo etiquetas térmicas".to_string(),
                photo_media_id: None,
                template_item_code: None,
                item_kind: ItemKind::Consumable,
                category: "Logística".to_string(),
                custom_attributes_json: "{}".to_string(),
                base_unit: CountingUnit::Roll,
                pack_size_note: Some("1000 etiquetas".to_string()),
                thresholds: StockThresholds::new(2, 8)?,
                safety_stock_days: 5,
                ordering_cost: None,
                holding_cost_annual: None,
                preferred_supplier_id: None,
                default_location_id: Some(loc_counter),
                asset_status: None,
                maintenance_notes: None,
                next_maintenance_date: None,
                last_unit_cost: None,
                last_sale_price: None,
                currency: None,
                notes: None,
                status: EntityStatus::Active,
                version: 1,
                updated_at: updated_at.clone(),
            },
            ItemProjection {
                id: item_scanner,
                workspace_id,
                sku: Some("ACT-LEC-01".to_string()),
                barcode: Some("8412345000042".to_string()),
                qr_token: format!("QR-ITEM-{item_scanner}"),
                name: "Lector códigos USB".to_string(),
                photo_media_id: None,
                template_item_code: None,
                item_kind: ItemKind::ReusableAsset,
                category: "Equipamiento".to_string(),
                custom_attributes_json: "{}".to_string(),
                base_unit: CountingUnit::Unit,
                pack_size_note: None,
                thresholds: StockThresholds::new(1, 3)?,
                safety_stock_days: 0,
                ordering_cost: None,
                holding_cost_annual: None,
                preferred_supplier_id: None,
                default_location_id: Some(loc_counter),
                asset_status: Some(AssetStatus::Operational),
                maintenance_notes: None,
                next_maintenance_date: None,
                last_unit_cost: None,
                last_sale_price: None,
                currency: None,
                notes: None,
                status: EntityStatus::Active,
                version: 1,
                updated_at: updated_at.clone(),
            },
        ],
        item_uoms: Vec::new(),
        stock_balances: vec![
            StockBalanceProjection {
                workspace_id,
                item_id: item_gloves,
                location_id: loc_shelf,
                qty_on_hand: 12,
                updated_at: updated_at.clone(),
            },
            StockBalanceProjection {
                workspace_id,
                item_id: item_reagent,
                location_id: loc_shelf,
                qty_on_hand: 2,
                updated_at: updated_at.clone(),
            },
            StockBalanceProjection {
                workspace_id,
                item_id: item_labels,
                location_id: loc_counter,
                qty_on_hand: 0,
                updated_at: updated_at.clone(),
            },
            StockBalanceProjection {
                workspace_id,
                item_id: item_scanner,
                location_id: loc_counter,
                qty_on_hand: 3,
                updated_at: updated_at.clone(),
            },
        ],
        batches: vec![BatchProjection {
            id: batch_reagent,
            workspace_id,
            item_id: item_reagent,
            location_id: loc_shelf,
            batch_code: "LOT-2026-A1".to_string(),
            expires_at: expiring_date,
            qty_remaining: 2,
            status: BatchStatus::Active,
            quarantine_reason: None,
            version: 1,
            updated_at,
        }],
        rfid_tags: Vec::new(),
        movements: Vec::new(),
        restock_orders: Vec::new(),
        restock_order_items: Vec::new(),
        cycle_counts: Vec::new(),
        incidents: Vec::new(),
    };

    storage.apply_snapshot(&snapshot)?;
    Ok(workspace_id)
}
