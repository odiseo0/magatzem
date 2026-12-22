use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::{Days, Local, NaiveDate};
use magatzem_core::{
    AssetStatus, BatchStatus, CaptureMethod, CountingUnit, ItemKind, LocationRole, LocationType,
    MovementKind, StockThresholds, WorkspacePermissions, WorkspaceRole,
};
use magatzem_storage::{
    BatchProjection, CategoryProjection, CycleCountAbcScope, DashboardBundle, DashboardQuery,
    EnqueueBatchTransitionInput, EnqueueCreateCategoryInput, EnqueueCreateIncidentInput,
    EnqueueCreateItemInput, EnqueueCreateLocationInput, EnqueueCreateSupplierInput,
    EnqueueCycleCountLineInput, EnqueueExtendedMovementInput, EnqueueMovementInput,
    EnqueueReceiveRestockLineInput, EnqueueReceiveRestockOrderInput, EnqueueRegisterRfidTagInput,
    EnqueueResolveIncidentInput, EnqueueRestockOrderItemInput, EnqueueSendRestockOrderInput,
    EnqueueSubmitCycleCountInput, EnqueueUpdateCategoryInput, EnqueueUpdateItemInput,
    EnqueueUpdateLocationInput, EnqueueUpdateRfidTagInput, EnqueueUpdateSupplierInput,
    EnqueueUpsertRestockOrderInput, EntityStatus, IncidentStatus, IncidentType, ItemDetailView,
    ItemProjection, ItemUomProjection, ItemUomWritePayload, LocationProjection,
    META_TABLE_PAGE_SIZE, MediaPurpose, OfflineMediaInput, RestockOrderStatus, RfidTagProjection,
    SnapshotProjection, StarterTemplateProfile, StockBalanceProjection, Storage, StorageError,
    StorageResult, WorkspaceContextProjection,
};
use magatzem_sync::{
    SseConfig, SyncEngineConfig, resolve_media_cache_dir, validate_api_base_url,
    validate_oidc_redirect_uri,
};
use magatzem_ui::{
    AnalyticsData, BatchIntakeRequest, CancelRestockOrderRequest, CatalogCategoryVm, CatalogData,
    CatalogItemUomVm, CatalogItemVm, CatalogLocationVm, CatalogSaveCategoryRequest,
    CatalogSaveItemRequest, CatalogSaveLocationRequest, CatalogSaveSupplierRequest,
    CatalogSupplierVm, CreateIncidentRequest, CycleCountData, CycleCountLineVm, DEFAULT_PAGE_SIZE,
    DashboardAlertCounts, DashboardData, DashboardLocationOption, DashboardRowViewModel,
    FailedMediaViewModel, IncidentKindVm, IncidentStatusVm, IncidentVm, IncidentsData,
    ItemDetailBatchVm, ItemDetailData, ItemDetailLocationBalanceVm, ItemDetailMovementVm,
    ItemDetailRfidTagVm, PAGE_SIZE_OPTIONS, PendingReviewViewModel, QuarantineBatchRequest,
    QuickAdjustRequest, ReceiveOrderRequest, ReceivingData, ReceivingLineVm, ReceivingOrderVm,
    ReleaseBatchRequest, ResolveIncidentRequest, RestockCatalogItemVm, RestockData,
    RestockOrderLineVm, RestockOrderStatusVm, RestockOrderVm, RestockSuggestionGroupVm,
    RestockSuggestionItemVm, RestockSupplierVm, RfidTagVm, SaveRestockOrderRequest,
    SaveRfidTagRequest, SendRestockOrderRequest, StarterTemplateProfileVm, SubmitCycleCountRequest,
    TransferOutRequest, WorkspaceAdminData,
};
use uuid::Uuid;

use crate::hardware::{MAX_LOCAL_PHOTO_BYTES, ingest_local_photo};

const DEFAULT_SYNC_POLL_INTERVAL: Duration = Duration::from_secs(30);

/// Optional remote synchronization and goauthentik OIDC settings loaded from environment
/// variables (`MAGATZEM_API_URL`, `MAGATZEM_OIDC_CLIENT_ID`, `MAGATZEM_OIDC_REDIRECT_URI`,
/// `MAGATZEM_WORKSPACE_ID`, and `MAGATZEM_MEDIA_CACHE_DIR`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesktopSyncConfig {
    pub api_base_url: String,
    pub media_cache_dir: PathBuf,
    pub oidc_client_id: Option<String>,
    pub oidc_redirect_uri: Option<String>,
    pub preferred_workspace_id: Option<Uuid>,
    pub poll_interval: Duration,
    pub sse_config: SseConfig,
    pub engine_config: SyncEngineConfig,
}

impl DesktopSyncConfig {
    /// Reads remote API and OIDC configuration from environment variables, returning `Ok(None)`
    /// for pure offline mode when `MAGATZEM_API_URL` is unset or empty.
    pub fn from_env() -> Result<Option<Self>, String> {
        let raw_url = std::env::var("MAGATZEM_API_URL").ok();
        let raw_client_id = std::env::var("MAGATZEM_OIDC_CLIENT_ID").ok();
        let raw_redirect_uri = std::env::var("MAGATZEM_OIDC_REDIRECT_URI").ok();
        let raw_workspace_id = std::env::var("MAGATZEM_WORKSPACE_ID").ok();
        Self::from_env_vars(
            raw_url.as_deref(),
            raw_client_id.as_deref(),
            raw_redirect_uri.as_deref(),
            raw_workspace_id.as_deref(),
        )
    }

    /// Pure parser/validator for desktop remote sync + OIDC bootstrap environment variables.
    pub fn from_env_vars(
        raw_api_url: Option<&str>,
        raw_oidc_client_id: Option<&str>,
        raw_oidc_redirect_uri: Option<&str>,
        raw_workspace_id: Option<&str>,
    ) -> Result<Option<Self>, String> {
        let Some(trimmed) = raw_api_url.map(str::trim).filter(|s| !s.is_empty()) else {
            return Ok(None);
        };
        let validated = validate_api_base_url(trimmed).map_err(|err| {
            format!("URL remota inválida en MAGATZEM_API_URL: {err}")
        })?;

        let oidc_client_id = raw_oidc_client_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        let oidc_redirect_uri = match raw_oidc_redirect_uri.map(str::trim).filter(|s| !s.is_empty()) {
            Some(raw) => {
                let parsed = validate_oidc_redirect_uri(raw).map_err(|err| {
                    format!("Redirect URI OIDC inválida en MAGATZEM_OIDC_REDIRECT_URI: {err}")
                })?;
                Some(parsed.to_string())
            }
            None => None,
        };

        let preferred_workspace_id =
            match raw_workspace_id.map(str::trim).filter(|s| !s.is_empty()) {
                Some(raw) => Some(Uuid::parse_str(raw).map_err(|err| {
                    format!("UUID inválido en MAGATZEM_WORKSPACE_ID: {err}")
                })?),
                None => None,
            };

        Ok(Some(Self {
            api_base_url: validated.to_string(),
            media_cache_dir: resolve_media_cache_dir(),
            oidc_client_id,
            oidc_redirect_uri,
            preferred_workspace_id,
            poll_interval: DEFAULT_SYNC_POLL_INTERVAL,
            sse_config: SseConfig::default(),
            engine_config: SyncEngineConfig {
                preferred_workspace_id,
                ..SyncEngineConfig::default()
            },
        }))
    }
}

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
        } => {
            let requested = requested_delta.unsigned_abs();
            if *available_qty == 0 {
                format!(
                    "Saldo insuficiente: no hay existencias disponibles (se solicitaron {requested})."
                )
            } else {
                format!(
                    "Saldo insuficiente: disponibles {available_qty}, solicitadas {requested}."
                )
            }
        }
        StorageError::BatchRequiredForPositiveAdjustment { .. } => {
            "Los consumibles caducables requieren lote y fecha de caducidad para ingresos positivos."
                .to_string()
        }
        StorageError::ForbiddenPermission { permission } => {
            format!("Sin permiso local ({permission}) para realizar esta acción.")
        }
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

/// Thread-safe desktop application service bridging `magatzem-ui`, `magatzem-storage`, and `magatzem-sync`.
#[derive(Clone)]
pub struct DesktopAppService {
    storage: Arc<Mutex<Storage>>,
    workspace_id: Arc<Mutex<Option<Uuid>>>,
    db_path: PathBuf,
    media_cache_dir: PathBuf,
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

    /// Opens (and migrates) the SQLite store at `db_path` for remote server-backed mode without
    /// inserting demo data, allowing `workspace_id` to remain `None` until initial bootstrap.
    pub fn open_for_remote(db_path: impl AsRef<Path>) -> StorageResult<Self> {
        let path = db_path.as_ref().to_path_buf();
        ensure_parent_dir(&path)?;
        let storage = Storage::open(&path)?;
        let ws = discover_workspace_id(&storage)?;
        let media_cache_dir = default_media_cache_dir(&path);
        Ok(Self {
            storage: Arc::new(Mutex::new(storage)),
            workspace_id: Arc::new(Mutex::new(ws)),
            db_path: path,
            media_cache_dir,
        })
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
        let media_cache_dir = default_media_cache_dir(&path);

        Ok(Self {
            storage: Arc::new(Mutex::new(storage)),
            workspace_id: Arc::new(Mutex::new(Some(workspace_id))),
            db_path: path,
            media_cache_dir,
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
        let media_cache_dir = default_media_cache_dir(&path);

        Ok(Self {
            storage: Arc::new(Mutex::new(storage)),
            workspace_id: Arc::new(Mutex::new(Some(workspace_id))),
            db_path: path,
            media_cache_dir,
        })
    }

    /// Overrides the directory used for validated offline photos ingested via [`crate::hardware::ingest_local_photo`].
    #[must_use]
    pub fn with_media_cache_dir(mut self, dir: PathBuf) -> Self {
        self.media_cache_dir = dir;
        self
    }

    /// Returns the directory used for local ingested/cached photos.
    #[must_use]
    pub fn media_cache_dir(&self) -> &Path {
        &self.media_cache_dir
    }

    /// Returns a shared handle to the underlying `Storage` mutex for `SyncWorker`.
    #[must_use]
    pub fn storage_handle(&self) -> Arc<Mutex<Storage>> {
        self.storage.clone()
    }

    /// Active workspace identifier served by this desktop service.
    ///
    /// Panics if called on a remote-mode instance before initial workspace bootstrap;
    /// prefer [`Self::workspace_id_opt`] when remote bootstrap may still be pending.
    #[must_use]
    pub fn workspace_id(&self) -> Uuid {
        self.workspace_id_opt()
            .expect("workspace_id called before remote workspace bootstrap")
    }

    /// Active or bound workspace identifier, if bootstrapped.
    #[must_use]
    pub fn workspace_id_opt(&self) -> Option<Uuid> {
        if let Some(cached) = self.cached_workspace_id() {
            return Some(cached);
        }
        let guard = self.lock_storage().ok()?;
        self.resolve_workspace_in_storage(&guard).ok().flatten()
    }

    fn cached_workspace_id(&self) -> Option<Uuid> {
        self.workspace_id
            .lock()
            .ok()
            .and_then(|guard| *guard)
    }

    /// Updates the cached workspace identifier after remote bootstrap completes.
    pub fn set_workspace_id(&self, workspace_id: Uuid) {
        if let Ok(mut guard) = self.workspace_id.lock() {
            *guard = Some(workspace_id);
        }
    }

    /// Path to the opened SQLite database file.
    #[must_use]
    pub fn db_path(&self) -> &Path {
        &self.db_path
    }

    /// Reads the folded Daily Status Dashboard snapshot from SQLite.
    pub fn load_dashboard(&self, local_civil_date: NaiveDate) -> StorageResult<DashboardData> {
        let guard = self.lock_storage()?;
        let ws_id = self.resolve_workspace_in_storage(&guard)?.ok_or_else(|| {
            StorageError::NotFound {
                entity: "workspace_context_view",
                id: self.db_path.display().to_string(),
            }
        })?;
        read_dashboard_data(&guard, ws_id, local_civil_date)
    }

    /// Reads the folded Daily Status Dashboard if a workspace exists locally, or returns
    /// an empty `DashboardData` when waiting for remote login/bootstrap.
    pub fn load_dashboard_or_empty(
        &self,
        local_civil_date: NaiveDate,
    ) -> StorageResult<DashboardData> {
        let guard = self.lock_storage()?;
        let Some(ws_id) = self.resolve_workspace_in_storage(&guard)? else {
            return Ok(DashboardData::default());
        };
        read_dashboard_data(&guard, ws_id, local_civil_date)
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
        let ws_id = self.resolve_workspace_in_storage(&guard)?.ok_or_else(|| {
            StorageError::NotFound {
                entity: "workspace_context_view",
                id: self.db_path.display().to_string(),
            }
        })?;
        if request.qty_delta > 0
            && guard.item_kind(ws_id, request.item_id)? == Some(ItemKind::ExpirableConsumable)
        {
            return Err(StorageError::InvalidInput {
                message: "Los consumibles caducables requieren lote y fecha de caducidad para ingresos (+1).".to_string(),
            });
        }

        guard.enqueue_stock_movement(EnqueueMovementInput {
            workspace_id: ws_id,
            item_id: request.item_id,
            location_id: request.location_id,
            movement_kind,
            capture_method: CaptureMethod::Manual,
            qty_delta: request.qty_delta,
            batch_id: None,
            reason: Some(reason.to_string()),
            depends_on: Vec::new(),
        })?;

        read_dashboard_data(&guard, ws_id, local_civil_date)
    }

    /// Reads the folded Catalog view model (`items`, `locations`, `suppliers`, `uoms`).
    pub fn load_catalog_data(&self) -> StorageResult<CatalogData> {
        let guard = self.lock_storage()?;
        let ws_id = self.resolve_workspace_or_err(&guard)?;
        read_catalog_data(&guard, ws_id)
    }

    /// Reads the folded Item Detail (`Ficha`) view model including any cached/ingested photo path.
    pub fn load_item_detail_data(
        &self,
        item_id: Uuid,
        local_civil_date: NaiveDate,
    ) -> StorageResult<ItemDetailData> {
        let guard = self.lock_storage()?;
        let ws_id = self.resolve_workspace_or_err(&guard)?;
        read_item_detail_data(&guard, ws_id, item_id, local_civil_date)
    }

    /// Validates, copies, and SHA-256 hashes a user-selected image file into `media_cache_dir`,
    /// then enqueues it in `media_cache_queue` inside `BEGIN IMMEDIATE`.
    pub fn register_local_photo(
        &self,
        source_path: &Path,
        purpose: MediaPurpose,
    ) -> StorageResult<Uuid> {
        let ingested = ingest_local_photo(
            source_path,
            &self.media_cache_dir,
            purpose,
            MAX_LOCAL_PHOTO_BYTES,
        )
        .map_err(|err| StorageError::InvalidInput {
            message: err.to_string(),
        })?;
        let mut guard = self.lock_storage()?;
        let record = guard.enqueue_offline_media(OfflineMediaInput {
            media_id: Some(ingested.media_id),
            purpose: ingested.purpose,
            local_path: ingested.local_path.to_string_lossy().into_owned(),
            mime_type: ingested.mime_type.to_string(),
            byte_size: ingested.byte_size,
            sha256: ingested.sha256,
        })?;
        Ok(record.media_id)
    }

    /// Enqueues an offline `CreateItem` or `UpdateItem` (including Multi-UOMs and pending photo dep)
    /// and returns `(item_id, CatalogData, DashboardData)`.
    pub fn save_catalog_item(
        &self,
        req: CatalogSaveItemRequest,
        local_civil_date: NaiveDate,
    ) -> StorageResult<(Uuid, CatalogData, DashboardData)> {
        let next_maintenance_date = parse_optional_iso_date(
            req.next_maintenance_date.as_deref(),
            "fecha de mantenimiento",
        )?;
        let uoms = req
            .uoms
            .into_iter()
            .map(|u| ItemUomWritePayload {
                id: u.id,
                uom_code: u.uom_code,
                uom_label: u.uom_label,
                factor_to_base: u.factor_to_base,
                barcode: u.barcode,
                usage_role: u.usage_role,
            })
            .collect::<Vec<_>>();

        let mut guard = self.lock_storage()?;
        let ws_id = self.resolve_workspace_or_err(&guard)?;
        let item_id = if let Some(existing_id) = req.existing_item_id {
            let expected_version = req.expected_version.ok_or_else(|| {
                StorageError::InvalidInput {
                    message: "Falta la versión esperada para editar el artículo.".to_string(),
                }
            })?;
            let op = guard.enqueue_update_item(EnqueueUpdateItemInput {
                workspace_id: ws_id,
                item_id: existing_id,
                expected_version,
                sku: Some(req.sku),
                barcode: Some(req.barcode),
                name: Some(req.name),
                photo_media_id: Some(req.photo_media_id),
                category: Some(req.category),
                base_unit: Some(req.base_unit),
                pack_size_note: None,
                min_stock: Some(req.min_stock),
                par_level: Some(req.par_level),
                safety_stock_days: None,
                ordering_cost: Some(req.ordering_cost),
                holding_cost_annual: Some(req.holding_cost_annual),
                preferred_supplier_id: Some(req.preferred_supplier_id),
                default_location_id: Some(req.default_location_id),
                asset_status: req.asset_status.map(Some),
                maintenance_notes: req.asset_status.map(|_| req.maintenance_notes),
                next_maintenance_date: req.asset_status.map(|_| next_maintenance_date),
                last_unit_cost: Some(req.last_unit_cost),
                last_sale_price: Some(req.last_sale_price),
                currency: Some(req.currency),
                notes: None,
                status: None,
                uoms: Some(uoms),
            })?;
            op.entity_id
        } else {
            let op = guard.enqueue_create_item(EnqueueCreateItemInput {
                workspace_id: ws_id,
                id: None,
                sku: req.sku,
                barcode: req.barcode,
                qr_token: None,
                name: req.name,
                photo_media_id: req.photo_media_id,
                item_kind: req.item_kind,
                category: req.category,
                base_unit: req.base_unit,
                pack_size_note: None,
                min_stock: req.min_stock,
                par_level: req.par_level,
                safety_stock_days: 0,
                ordering_cost: req.ordering_cost,
                holding_cost_annual: req.holding_cost_annual,
                preferred_supplier_id: req.preferred_supplier_id,
                default_location_id: req.default_location_id,
                asset_status: req.asset_status,
                maintenance_notes: req.maintenance_notes,
                next_maintenance_date,
                last_unit_cost: req.last_unit_cost,
                last_sale_price: req.last_sale_price,
                currency: req.currency,
                notes: None,
                uoms,
            })?;
            op.entity_id
        };
        let catalog = read_catalog_data(&guard, ws_id)?;
        let dashboard = read_dashboard_data(&guard, ws_id, local_civil_date)?;
        Ok((item_id, catalog, dashboard))
    }

    /// Enqueues an offline `CreateCategory` or `UpdateCategory`.
    pub fn save_catalog_category(
        &self,
        req: CatalogSaveCategoryRequest,
        local_civil_date: NaiveDate,
    ) -> StorageResult<(Uuid, CatalogData, DashboardData)> {
        let mut guard = self.lock_storage()?;
        let ws_id = self.resolve_workspace_or_err(&guard)?;
        let cat_id = if let Some(existing_id) = req.existing_category_id {
            let expected_version = req.expected_version.ok_or_else(|| {
                StorageError::InvalidInput {
                    message: "Falta la versión esperada para renombrar la categoría.".to_string(),
                }
            })?;
            let op = guard.enqueue_update_category(EnqueueUpdateCategoryInput {
                workspace_id: ws_id,
                category_id: existing_id,
                expected_version,
                name: Some(req.name),
                status: None,
            })?;
            op.entity_id
        } else {
            let op = guard.enqueue_create_category(EnqueueCreateCategoryInput {
                workspace_id: ws_id,
                id: None,
                name: req.name,
            })?;
            op.entity_id
        };
        let catalog = read_catalog_data(&guard, ws_id)?;
        let dashboard = read_dashboard_data(&guard, ws_id, local_civil_date)?;
        Ok((cat_id, catalog, dashboard))
    }

    /// Enqueues an offline `CreateLocation` or `UpdateLocation` preserving `parent_id`.
    pub fn save_catalog_location(
        &self,
        req: CatalogSaveLocationRequest,
        local_civil_date: NaiveDate,
    ) -> StorageResult<(Uuid, CatalogData, DashboardData)> {
        let mut guard = self.lock_storage()?;
        let ws_id = self.resolve_workspace_or_err(&guard)?;
        let loc_id = if let Some(existing_id) = req.existing_location_id {
            let expected_version = req.expected_version.ok_or_else(|| {
                StorageError::InvalidInput {
                    message: "Falta la versión esperada para editar la ubicación.".to_string(),
                }
            })?;
            let op = guard.enqueue_update_location(EnqueueUpdateLocationInput {
                workspace_id: ws_id,
                location_id: existing_id,
                expected_version,
                parent_id: Some(req.parent_id),
                name: Some(req.name),
                code: Some(req.code),
                location_type: Some(req.location_type),
                location_role: Some(req.location_role),
                rfid_epc: None,
                status: None,
            })?;
            op.entity_id
        } else {
            let op = guard.enqueue_create_location(EnqueueCreateLocationInput {
                workspace_id: ws_id,
                id: None,
                parent_id: req.parent_id,
                name: req.name,
                code: req.code,
                location_type: req.location_type,
                location_role: Some(req.location_role),
                qr_token: None,
                rfid_epc: None,
                map_x: None,
                map_y: None,
            })?;
            op.entity_id
        };
        let catalog = read_catalog_data(&guard, ws_id)?;
        let dashboard = read_dashboard_data(&guard, ws_id, local_civil_date)?;
        Ok((loc_id, catalog, dashboard))
    }

    /// Enqueues an offline `CreateSupplier` or `UpdateSupplier`.
    pub fn save_catalog_supplier(
        &self,
        req: CatalogSaveSupplierRequest,
        local_civil_date: NaiveDate,
    ) -> StorageResult<(Uuid, CatalogData, DashboardData)> {
        let mut guard = self.lock_storage()?;
        let ws_id = self.resolve_workspace_or_err(&guard)?;
        let sup_id = if let Some(existing_id) = req.existing_supplier_id {
            let expected_version = req.expected_version.ok_or_else(|| {
                StorageError::InvalidInput {
                    message: "Falta la versión esperada para editar el proveedor.".to_string(),
                }
            })?;
            let op = guard.enqueue_update_supplier(EnqueueUpdateSupplierInput {
                workspace_id: ws_id,
                supplier_id: existing_id,
                expected_version,
                name: Some(req.name),
                phone_code: req.phone_code,
                phone: req.phone,
                email: req.email,
                avg_lead_time_days: req.avg_lead_time_days,
                notes: req.notes,
                status: None,
            })?;
            op.entity_id
        } else {
            let op = guard.enqueue_create_supplier(EnqueueCreateSupplierInput {
                workspace_id: ws_id,
                id: None,
                name: req.name,
                phone_code: req.phone_code,
                phone: req.phone,
                email: req.email,
                avg_lead_time_days: req.avg_lead_time_days,
                notes: req.notes,
            })?;
            op.entity_id
        };
        let catalog = read_catalog_data(&guard, ws_id)?;
        let dashboard = read_dashboard_data(&guard, ws_id, local_civil_date)?;
        Ok((sup_id, catalog, dashboard))
    }

    /// Enqueues an offline transfer between locations (`movement_kind = "transfer_out"` + `targetLocationId`).
    pub fn apply_transfer_out(
        &self,
        req: TransferOutRequest,
        local_civil_date: NaiveDate,
    ) -> StorageResult<(ItemDetailData, DashboardData)> {
        let qty = i32::try_from(req.qty).map_err(|_| StorageError::QuantityOverflow {
            item_id: req.item_id,
            location_id: req.source_location_id,
            resulting_qty: i64::from(req.qty),
        })?;
        let mut guard = self.lock_storage()?;
        let ws_id = self.resolve_workspace_or_err(&guard)?;
        guard.enqueue_extended_movement(EnqueueExtendedMovementInput {
            base: EnqueueMovementInput {
                workspace_id: ws_id,
                item_id: req.item_id,
                location_id: req.source_location_id,
                movement_kind: MovementKind::TransferOut,
                capture_method: CaptureMethod::Manual,
                qty_delta: -qty,
                batch_id: None,
                reason: req.reason,
                depends_on: Vec::new(),
            },
            target_location_id: Some(req.target_location_id),
            batch_code: None,
            expires_at: None,
            rfid_tag_id: None,
            unit_cost: None,
            unit_sale_price: None,
            currency: None,
            new_asset_status: None,
        })?;
        let detail = read_item_detail_data(&guard, ws_id, req.item_id, local_civil_date)?;
        let dashboard = read_dashboard_data(&guard, ws_id, local_civil_date)?;
        Ok((detail, dashboard))
    }

    /// Enqueues an offline batch intake (`purchase_in` + `batchCode` + `expiresAt`) and reloads
    /// `CycleCountData` + `DashboardData` for in-place Cycle Count submission (`F18`).
    pub fn apply_batch_intake_for_cycle_count(
        &self,
        req: BatchIntakeRequest,
        selected_location_id: Option<Uuid>,
        local_civil_date: NaiveDate,
    ) -> StorageResult<(CycleCountData, DashboardData)> {
        let mut guard = self.lock_storage()?;
        let ws_id = self.resolve_workspace_or_err(&guard)?;
        enqueue_batch_intake_in_storage(&mut guard, ws_id, req)?;
        let cc = read_cycle_count_data(&guard, ws_id, selected_location_id)?;
        let dashboard = read_dashboard_data(&guard, ws_id, local_civil_date)?;
        Ok((cc, dashboard))
    }

    /// Enqueues an offline batch intake (`purchase_in` + `batchCode` + `expiresAt`) from Dashboard (`F03`).
    pub fn apply_batch_intake_for_dashboard(
        &self,
        req: BatchIntakeRequest,
        local_civil_date: NaiveDate,
    ) -> StorageResult<DashboardData> {
        let mut guard = self.lock_storage()?;
        let ws_id = self.resolve_workspace_or_err(&guard)?;
        enqueue_batch_intake_in_storage(&mut guard, ws_id, req)?;
        read_dashboard_data(&guard, ws_id, local_civil_date)
    }

    /// Enqueues an offline batch intake (`purchase_in` + `batchCode` + `expiresAt`).
    pub fn apply_batch_intake(
        &self,
        req: BatchIntakeRequest,
        local_civil_date: NaiveDate,
    ) -> StorageResult<(ItemDetailData, DashboardData)> {
        let item_id = req.item_id;
        let mut guard = self.lock_storage()?;
        let ws_id = self.resolve_workspace_or_err(&guard)?;
        enqueue_batch_intake_in_storage(&mut guard, ws_id, req)?;
        let detail = read_item_detail_data(&guard, ws_id, item_id, local_civil_date)?;
        let dashboard = read_dashboard_data(&guard, ws_id, local_civil_date)?;
        Ok((detail, dashboard))
    }

    /// Enqueues `QuarantineBatch` with mandatory reason and reloads detail + dashboard.
    pub fn quarantine_batch(
        &self,
        req: QuarantineBatchRequest,
        local_civil_date: NaiveDate,
    ) -> StorageResult<(ItemDetailData, DashboardData)> {
        let mut guard = self.lock_storage()?;
        let ws_id = self.resolve_workspace_or_err(&guard)?;
        guard.enqueue_quarantine_batch(EnqueueBatchTransitionInput {
            workspace_id: ws_id,
            batch_id: req.batch_id,
            expected_version: req.expected_version,
            reason: Some(req.reason),
        })?;
        let detail = read_item_detail_data(&guard, ws_id, req.item_id, local_civil_date)?;
        let dashboard = read_dashboard_data(&guard, ws_id, local_civil_date)?;
        Ok((detail, dashboard))
    }

    /// Enqueues `ReleaseBatch` and reloads detail + dashboard.
    pub fn release_batch(
        &self,
        req: ReleaseBatchRequest,
        local_civil_date: NaiveDate,
    ) -> StorageResult<(ItemDetailData, DashboardData)> {
        let mut guard = self.lock_storage()?;
        let ws_id = self.resolve_workspace_or_err(&guard)?;
        guard.enqueue_release_batch(EnqueueBatchTransitionInput {
            workspace_id: ws_id,
            batch_id: req.batch_id,
            expected_version: req.expected_version,
            reason: None,
        })?;
        let detail = read_item_detail_data(&guard, ws_id, req.item_id, local_civil_date)?;
        let dashboard = read_dashboard_data(&guard, ws_id, local_civil_date)?;
        Ok((detail, dashboard))
    }

    /// Loads active locations and folded items for the keyboard-first Cycle Count view.
    pub fn load_cycle_count_data(
        &self,
        location_id: Option<Uuid>,
    ) -> StorageResult<CycleCountData> {
        let guard = self.lock_storage()?;
        let ws_id = self.resolve_workspace_or_err(&guard)?;
        read_cycle_count_data(&guard, ws_id, location_id)
    }

    /// Enqueues `SubmitCycleCount` atomically and reloads Cycle Count + Dashboard data.
    pub fn submit_cycle_count(
        &self,
        req: SubmitCycleCountRequest,
        local_civil_date: NaiveDate,
    ) -> StorageResult<(CycleCountData, DashboardData)> {
        let mut guard = self.lock_storage()?;
        let ws_id = self.resolve_workspace_or_err(&guard)?;
        let lines = req
            .lines
            .into_iter()
            .map(|l| EnqueueCycleCountLineInput {
                id: None,
                item_id: l.item_id,
                location_id: Some(l.location_id),
                counted_qty: l.counted_qty,
                capture_method: Some(l.capture_method),
            })
            .collect();
        guard.enqueue_submit_cycle_count(EnqueueSubmitCycleCountInput {
            workspace_id: ws_id,
            cycle_count_id: None,
            location_id: Some(req.location_id),
            abc_scope: Some(CycleCountAbcScope::All),
            reason: req.reason,
            lines,
        })?;
        let cc = read_cycle_count_data(&guard, ws_id, Some(req.location_id))?;
        let dashboard = read_dashboard_data(&guard, ws_id, local_civil_date)?;
        Ok((cc, dashboard))
    }

    /// Loads folded open/resolved incidents and reference metadata for `IncidentsView`.
    pub fn load_incidents_data(&self) -> StorageResult<IncidentsData> {
        let guard = self.lock_storage()?;
        let ws_id = self.resolve_workspace_or_err(&guard)?;
        read_incidents_data(&guard, ws_id)
    }

    /// Enqueues `CreateIncident` (optionally chained to a pending local photo) and reloads.
    pub fn create_incident(
        &self,
        req: CreateIncidentRequest,
        local_civil_date: NaiveDate,
    ) -> StorageResult<(IncidentsData, DashboardData)> {
        let mut guard = self.lock_storage()?;
        let ws_id = self.resolve_workspace_or_err(&guard)?;
        guard.enqueue_create_incident(EnqueueCreateIncidentInput {
            workspace_id: ws_id,
            id: None,
            incident_type: map_incident_kind_storage(req.kind),
            item_id: req.item_id,
            batch_id: None,
            location_id: req.location_id,
            restock_order_id: None,
            scan_session_id: None,
            unknown_epc: None,
            photo_media_id: req.photo_media_id,
            notes: req.notes,
        })?;
        let incidents = read_incidents_data(&guard, ws_id)?;
        let dashboard = read_dashboard_data(&guard, ws_id, local_civil_date)?;
        Ok((incidents, dashboard))
    }

    /// Enqueues `ResolveIncident` and reloads Incidents + Dashboard data.
    pub fn resolve_incident(
        &self,
        req: ResolveIncidentRequest,
        local_civil_date: NaiveDate,
    ) -> StorageResult<(IncidentsData, DashboardData)> {
        let mut guard = self.lock_storage()?;
        let ws_id = self.resolve_workspace_or_err(&guard)?;
        guard.enqueue_resolve_incident(EnqueueResolveIncidentInput {
            workspace_id: ws_id,
            incident_id: req.incident_id,
            status: map_incident_status_storage(req.status),
            resolution_note: req.resolution_note,
        })?;
        let incidents = read_incidents_data(&guard, ws_id)?;
        let dashboard = read_dashboard_data(&guard, ws_id, local_civil_date)?;
        Ok((incidents, dashboard))
    }

    /// Loads supplier-grouped restock suggestions and active restock orders for `RestockView`.
    pub fn load_restock_data(&self) -> StorageResult<RestockData> {
        let guard = self.lock_storage()?;
        let ws_id = self.resolve_workspace_or_err(&guard)?;
        read_restock_data(&guard, ws_id)
    }

    /// Reads the persisted global table page size (`20 | 50 | 100`, defaulting to `20`).
    pub fn load_table_page_size(&self) -> StorageResult<usize> {
        let guard = self.lock_storage()?;
        let parsed = guard
            .get_local_meta(META_TABLE_PAGE_SIZE)?
            .and_then(|raw| raw.trim().parse::<usize>().ok());
        Ok(normalize_table_page_size(parsed.unwrap_or(DEFAULT_PAGE_SIZE)))
    }

    /// Persists the global table page size (`20 | 50 | 100`) inside `local_meta`.
    pub fn save_table_page_size(&self, size: usize) -> StorageResult<usize> {
        let normalized = normalize_table_page_size(size);
        let mut guard = self.lock_storage()?;
        guard.set_local_meta(META_TABLE_PAGE_SIZE, &normalized.to_string())?;
        Ok(normalized)
    }

    /// Enqueues `UpsertRestockOrder` draft (create or update) and reloads `RestockData`.
    pub fn save_restock_order(&self, req: SaveRestockOrderRequest) -> StorageResult<RestockData> {
        let mut guard = self.lock_storage()?;
        let ws_id = self.resolve_workspace_or_err(&guard)?;
        let items = req
            .lines
            .into_iter()
            .map(|l| EnqueueRestockOrderItemInput {
                id: l.id,
                item_id: l.item_id,
                requested_qty: l.requested_qty,
                destination_location_id: l.destination_location_id,
                unit_cost: l.unit_cost,
                currency: l.currency,
                batch_code: None,
                expires_at: None,
            })
            .collect();
        guard.enqueue_upsert_restock_order(EnqueueUpsertRestockOrderInput {
            workspace_id: ws_id,
            order_id: req.order_id,
            supplier_id: Some(req.supplier_id),
            blind_receiving: Some(req.blind_receiving),
            notes: Some(req.notes),
            status: Some(RestockOrderStatus::Draft),
            expected_version: req.expected_version,
            items: Some(items),
        })?;
        read_restock_data(&guard, ws_id)
    }

    /// Enqueues `UpsertRestockOrder` cancellation (`status = cancelled`, omitting all patch fields
    /// so `Sent` orders satisfy the server contract) and reloads `RestockData`.
    pub fn cancel_restock_order(
        &self,
        req: CancelRestockOrderRequest,
    ) -> StorageResult<RestockData> {
        let mut guard = self.lock_storage()?;
        let ws_id = self.resolve_workspace_or_err(&guard)?;
        guard.enqueue_upsert_restock_order(EnqueueUpsertRestockOrderInput {
            workspace_id: ws_id,
            order_id: Some(req.order_id),
            supplier_id: None,
            blind_receiving: None,
            notes: None,
            status: Some(RestockOrderStatus::Cancelled),
            expected_version: Some(req.expected_version),
            items: None,
        })?;
        read_restock_data(&guard, ws_id)
    }

    /// Enqueues `SendRestockOrder` (`Draft -> Sent`) and reloads `RestockData`.
    pub fn send_restock_order(&self, req: SendRestockOrderRequest) -> StorageResult<RestockData> {
        let mut guard = self.lock_storage()?;
        let ws_id = self.resolve_workspace_or_err(&guard)?;
        guard.enqueue_send_restock_order(EnqueueSendRestockOrderInput {
            workspace_id: ws_id,
            order_id: req.order_id,
            expected_version: Some(req.expected_version),
        })?;
        read_restock_data(&guard, ws_id)
    }

    /// Loads `Sent` / `Receiving` / `Received` / `Cancelled` orders for Receiving (`ReceivingView`).
    pub fn load_receiving_data(&self, selected_order_id: Option<Uuid>) -> StorageResult<ReceivingData> {
        let guard = self.lock_storage()?;
        let ws_id = self.resolve_workspace_or_err(&guard)?;
        read_receiving_data(&guard, ws_id, selected_order_id)
    }

    /// Enqueues `ReceiveRestockOrder` and reloads `ReceivingData`, `RestockData`, and `DashboardData`.
    pub fn receive_restock_order(
        &self,
        req: ReceiveOrderRequest,
        local_civil_date: NaiveDate,
    ) -> StorageResult<(ReceivingData, RestockData, DashboardData)> {
        let mut guard = self.lock_storage()?;
        let ws_id = self.resolve_workspace_or_err(&guard)?;
        let mut lines = Vec::with_capacity(req.lines.len());
        for line in req.lines {
            let expires_at = parse_optional_iso_date(
                line.expires_at.as_deref(),
                "fecha de caducidad de recepción",
            )?;
            lines.push(EnqueueReceiveRestockLineInput {
                order_item_id: Some(line.order_item_id),
                item_id: Some(line.item_id),
                destination_location_id: line.destination_location_id,
                counted_qty: line.counted_qty,
                batch_code: line.batch_code,
                expires_at,
                unit_cost: line.unit_cost,
                currency: line.currency,
                capture_method: Some(line.capture_method),
            });
        }
        guard.enqueue_receive_restock_order(EnqueueReceiveRestockOrderInput {
            workspace_id: ws_id,
            order_id: req.order_id,
            expected_version: Some(req.expected_version),
            lines,
        })?;
        let receiving = read_receiving_data(&guard, ws_id, Some(req.order_id))?;
        let restock = read_restock_data(&guard, ws_id)?;
        let dashboard = read_dashboard_data(&guard, ws_id, local_civil_date)?;
        Ok((receiving, restock, dashboard))
    }

    /// Reads local permission context for `AnalyticsView`.
    pub fn load_analytics_shell_data(&self, is_online: bool) -> StorageResult<AnalyticsData> {
        let guard = self.lock_storage()?;
        let ws_id = self.resolve_workspace_or_err(&guard)?;
        let (_, permissions) = guard.query_workspace_role_permissions(ws_id)?;
        Ok(AnalyticsData {
            permissions,
            is_online,
            ..AnalyticsData::default()
        })
    }

    /// Atomically enqueues idempotent `ApplyStarterTemplate` off the GPUI UI thread
    /// and refreshes both `CatalogData` and `DashboardData`.
    pub fn apply_starter_template(
        &self,
        profile: StarterTemplateProfileVm,
        local_civil_date: NaiveDate,
    ) -> StorageResult<(CatalogData, DashboardData)> {
        let mut guard = self.lock_storage()?;
        let ws_id = self.resolve_workspace_or_err(&guard)?;
        let domain_profile = match profile {
            StarterTemplateProfileVm::General => StarterTemplateProfile::General,
            StarterTemplateProfileVm::HardwareStore => StarterTemplateProfile::HardwareStore,
            StarterTemplateProfileVm::Grocery => StarterTemplateProfile::Grocery,
            StarterTemplateProfileVm::Pharmacy => StarterTemplateProfile::Pharmacy,
            StarterTemplateProfileVm::SpareParts => StarterTemplateProfile::SpareParts,
        };
        guard.enqueue_apply_starter_template(ws_id, domain_profile)?;
        let catalog = read_catalog_data(&guard, ws_id)?;
        let dashboard = read_dashboard_data(&guard, ws_id, local_civil_date)?;
        Ok((catalog, dashboard))
    }

    /// Reads local role, RBAC permissions, and folded `rfid_tags` + reference lists for `WorkspaceAdminView`.
    pub fn load_workspace_admin_data(&self, is_online: bool) -> StorageResult<WorkspaceAdminData> {
        let guard = self.lock_storage()?;
        let ws_id = self.resolve_workspace_or_err(&guard)?;
        read_workspace_admin_data(&guard, ws_id, is_online)
    }

    /// Atomically enqueues offline `RegisterRfidTag` or `UpdateRfidTag` and returns refreshed local admin state.
    pub fn save_rfid_tag(
        &self,
        req: SaveRfidTagRequest,
        is_online: bool,
    ) -> StorageResult<WorkspaceAdminData> {
        let mut guard = self.lock_storage()?;
        let ws_id = self.resolve_workspace_or_err(&guard)?;
        match req.tag_id {
            Some(tag_id) => {
                let expected_version = req.expected_version.unwrap_or(1);
                guard.enqueue_update_rfid_tag(EnqueueUpdateRfidTagInput {
                    workspace_id: ws_id,
                    tag_id,
                    expected_version,
                    epc: Some(req.epc),
                    tid: req.tid,
                    tag_type: Some(req.tag_type),
                    target_type: Some(req.target_type),
                    item_id: req.item_id,
                    item_uom_id: None,
                    batch_id: req.batch_id,
                    location_id: req.location_id,
                    status: Some(req.status),
                })?;
            }
            None => {
                guard.enqueue_register_rfid_tag(EnqueueRegisterRfidTagInput {
                    workspace_id: ws_id,
                    id: None,
                    epc: req.epc,
                    tid: req.tid,
                    tag_type: req.tag_type,
                    target_type: req.target_type,
                    item_id: req.item_id,
                    item_uom_id: None,
                    batch_id: req.batch_id,
                    location_id: req.location_id,
                })?;
            }
        }
        read_workspace_admin_data(&guard, ws_id, is_online)
    }

    fn resolve_workspace_or_err(&self, storage: &Storage) -> StorageResult<Uuid> {
        self.resolve_workspace_in_storage(storage)?.ok_or_else(|| {
            StorageError::NotFound {
                entity: "workspace_context_view",
                id: self.db_path.display().to_string(),
            }
        })
    }

    fn resolve_workspace_in_storage(&self, storage: &Storage) -> StorageResult<Option<Uuid>> {
        if let Some(cached) = self.cached_workspace_id() {
            return Ok(Some(cached));
        }
        let discovered = discover_workspace_id(storage)?;
        if let Some(ws) = discovered {
            self.set_workspace_id(ws);
        }
        Ok(discovered)
    }

    fn lock_storage(&self) -> StorageResult<std::sync::MutexGuard<'_, Storage>> {
        self.storage.lock().map_err(|_| StorageError::InvalidInput {
            message: "local SQLite storage lock was poisoned".to_string(),
        })
    }
}

pub(crate) fn discover_workspace_id(storage: &Storage) -> StorageResult<Option<Uuid>> {
    Ok(storage
        .bound_workspace_id()?
        .or(storage.active_workspace_id()?))
}

fn default_media_cache_dir(db_path: &Path) -> PathBuf {
    let custom = std::env::var_os("MAGATZEM_MEDIA_CACHE_DIR")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    if let Some(dir) = custom {
        return dir;
    }
    db_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(|p| p.join("media_cache"))
        .unwrap_or_else(resolve_media_cache_dir)
}

fn parse_optional_iso_date(raw: Option<&str>, label: &str) -> StorageResult<Option<NaiveDate>> {
    match raw.map(str::trim).filter(|s| !s.is_empty()) {
        Some(text) => parse_required_iso_date(text, label).map(Some),
        None => Ok(None),
    }
}

fn parse_required_iso_date(raw: &str, label: &str) -> StorageResult<NaiveDate> {
    NaiveDate::parse_from_str(raw.trim(), "%Y-%m-%d").map_err(|_| StorageError::InvalidInput {
        message: format!("Formato inválido en {label}: usa AAAA-MM-DD."),
    })
}

fn map_item_uom_vm(u: ItemUomProjection) -> CatalogItemUomVm {
    CatalogItemUomVm {
        id: Some(u.id),
        uom_code: u.uom_code,
        uom_label: u.uom_label,
        factor_to_base: u.factor_to_base,
        barcode: u.barcode,
        usage_role: u.usage_role,
    }
}

fn map_item_vm(item: ItemProjection, uoms: Vec<ItemUomProjection>) -> CatalogItemVm {
    CatalogItemVm {
        id: item.id,
        sku: item.sku,
        barcode: item.barcode,
        name: item.name,
        photo_media_id: item.photo_media_id,
        item_kind: item.item_kind,
        category: item.category,
        base_unit: item.base_unit,
        min_stock: item.thresholds.min_stock(),
        par_level: item.thresholds.par_level(),
        preferred_supplier_id: item.preferred_supplier_id,
        default_location_id: item.default_location_id,
        asset_status: item.asset_status,
        maintenance_notes: item.maintenance_notes,
        next_maintenance_date: item
            .next_maintenance_date
            .map(|d| d.format("%Y-%m-%d").to_string()),
        ordering_cost: item.ordering_cost,
        holding_cost_annual: item.holding_cost_annual,
        last_unit_cost: item.last_unit_cost,
        last_sale_price: item.last_sale_price,
        currency: item.currency,
        version: item.version,
        uoms: uoms.into_iter().map(map_item_uom_vm).collect(),
    }
}

fn read_catalog_data(storage: &Storage, workspace_id: Uuid) -> StorageResult<CatalogData> {
    let (role, permissions) = storage.query_workspace_role_permissions(workspace_id)?;
    let default_currency = storage
        .query_workspace_default_currency(workspace_id)?
        .unwrap_or_else(|| "EUR".to_string());
    let mut uom_map = storage.query_catalog_item_uoms(workspace_id)?;
    let items = storage
        .query_catalog_items(workspace_id)?
        .into_iter()
        .filter(|it| it.status == EntityStatus::Active)
        .map(|it| {
            let uoms = uom_map.remove(&it.id).unwrap_or_default();
            map_item_vm(it, uoms)
        })
        .collect();
    let categories = storage
        .query_catalog_categories(workspace_id)?
        .into_iter()
        .map(|cat| CatalogCategoryVm {
            id: cat.id,
            name: cat.name,
            version: cat.version,
        })
        .collect();
    let locations = storage
        .query_catalog_locations(workspace_id)?
        .into_iter()
        .filter(|loc| loc.status == EntityStatus::Active)
        .map(|loc| CatalogLocationVm {
            id: loc.id,
            parent_id: loc.parent_id,
            name: loc.name,
            code: loc.code,
            location_type: loc.location_type,
            location_role: loc.location_role,
            version: loc.version,
        })
        .collect();
    let suppliers = storage
        .query_catalog_suppliers(workspace_id)?
        .into_iter()
        .filter(|sup| sup.status == EntityStatus::Active)
        .map(|sup| CatalogSupplierVm {
            id: sup.id,
            name: sup.name,
            phone_code: sup.phone_code,
            phone: sup.phone,
            email: sup.email,
            avg_lead_time_days: sup.avg_lead_time_days,
            notes: sup.notes,
            version: sup.version,
        })
        .collect();
    Ok(CatalogData {
        role,
        permissions,
        default_currency,
        items,
        categories,
        locations,
        suppliers,
    })
}

fn enqueue_batch_intake_in_storage(
    storage: &mut Storage,
    workspace_id: Uuid,
    req: BatchIntakeRequest,
) -> StorageResult<()> {
    let expires_at = parse_required_iso_date(&req.expires_at, "fecha de caducidad")?;
    let qty = i32::try_from(req.qty).map_err(|_| StorageError::QuantityOverflow {
        item_id: req.item_id,
        location_id: req.location_id,
        resulting_qty: i64::from(req.qty),
    })?;
    storage.enqueue_extended_movement(EnqueueExtendedMovementInput {
        base: EnqueueMovementInput {
            workspace_id,
            item_id: req.item_id,
            location_id: req.location_id,
            movement_kind: MovementKind::PurchaseIn,
            capture_method: CaptureMethod::Manual,
            qty_delta: qty,
            batch_id: None,
            reason: req.reason,
            depends_on: Vec::new(),
        },
        target_location_id: None,
        batch_code: Some(req.batch_code),
        expires_at: Some(expires_at),
        rfid_tag_id: None,
        unit_cost: None,
        unit_sale_price: None,
        currency: None,
        new_asset_status: None,
    })?;
    Ok(())
}

fn read_item_detail_data(
    storage: &Storage,
    workspace_id: Uuid,
    item_id: Uuid,
    local_civil_date: NaiveDate,
) -> StorageResult<ItemDetailData> {
    let (_role, permissions) = storage.query_workspace_role_permissions(workspace_id)?;
    let ItemDetailView {
        item,
        balances,
        total_folded_qty,
        uoms,
        batches,
        movements,
        rfid_tags,
    } = storage.query_item_detail(workspace_id, item_id, local_civil_date)?;

    let photo_local_path = item
        .photo_media_id
        .and_then(|media_id| storage.get_media_entry(media_id).ok().flatten())
        .map(|rec| rec.local_path)
        .filter(|p| Path::new(p).is_file());

    let all_locations = storage
        .list_active_locations(workspace_id)?
        .into_iter()
        .collect::<Vec<_>>();
    let default_location_name = item.default_location_id.and_then(|loc_id| {
        all_locations
            .iter()
            .find(|(id, _)| *id == loc_id)
            .map(|(_, name)| name.clone())
    });
    let preferred_supplier_name = match item.preferred_supplier_id {
        Some(sup_id) => storage.query_supplier_name(workspace_id, sup_id)?,
        None => None,
    };
    let item_notes = item.notes.clone();
    let pack_size_note = item.pack_size_note.clone();

    Ok(ItemDetailData {
        item: map_item_vm(item, uoms),
        permissions,
        photo_local_path,
        default_location_name,
        preferred_supplier_name,
        item_notes,
        pack_size_note,
        total_folded_qty,
        all_locations,
        balances: balances
            .into_iter()
            .map(|b| ItemDetailLocationBalanceVm {
                location_id: b.location_id,
                location_name: b.location_name,
                accepted_qty: b.accepted_qty,
                pending_delta: b.pending_delta,
                folded_qty: b.folded_qty,
            })
            .collect(),
        batches: batches
            .into_iter()
            .map(|b| ItemDetailBatchVm {
                id: b.id,
                pending_operation_id: b.pending_operation_id,
                location_id: b.location_id,
                location_name: b.location_name,
                batch_code: b.batch_code,
                expires_at: b.expires_at.format("%Y-%m-%d").to_string(),
                qty_remaining: b.qty_remaining,
                status: b.status,
                quarantine_reason: b.quarantine_reason,
                expiry_band: b.expiry_band,
                version: b.version,
                is_pending_sync: b.is_pending_sync,
            })
            .collect(),
        movements: movements
            .into_iter()
            .map(|m| ItemDetailMovementVm {
                location_name: m.location_name,
                target_location_name: m.target_location_name,
                movement_kind: m.movement_kind,
                capture_method: m.capture_method,
                qty_delta: m.qty_delta,
                reason: m.reason,
                occurred_at: m.occurred_at,
                is_pending_sync: m.is_pending_sync,
            })
            .collect(),
        rfid_tags: rfid_tags
            .into_iter()
            .map(|t| ItemDetailRfidTagVm {
                id: t.id,
                epc: t.epc,
                tag_type: t.tag_type,
                target_type: t.target_type,
                status: t.status,
            })
            .collect(),
    })
}

fn read_cycle_count_data(
    storage: &Storage,
    workspace_id: Uuid,
    requested_loc: Option<Uuid>,
) -> StorageResult<CycleCountData> {
    let (_role, permissions) = storage.query_workspace_role_permissions(workspace_id)?;
    let locations = storage.list_active_locations(workspace_id)?;
    let selected_location_id = requested_loc
        .filter(|id| locations.iter().any(|(lid, _)| lid == id))
        .or_else(|| locations.first().map(|(id, _)| *id));

    let rows = if let Some(loc_id) = selected_location_id {
        storage
            .query_cycle_count_items(workspace_id, loc_id)?
            .into_iter()
            .map(|r| CycleCountLineVm {
                item_id: r.item_id,
                sku: r.sku,
                barcode: r.barcode,
                name: r.name,
                item_kind: r.item_kind,
                base_unit: r.base_unit,
                location_id: r.location_id,
                system_qty: r.system_qty,
                counted_text: r.system_qty.to_string(),
                confirmed: false,
                capture_method: CaptureMethod::Manual,
            })
            .collect()
    } else {
        Vec::new()
    };

    Ok(CycleCountData {
        permissions,
        locations,
        selected_location_id,
        rows,
    })
}

fn read_incidents_data(storage: &Storage, workspace_id: Uuid) -> StorageResult<IncidentsData> {
    let (_role, permissions) = storage.query_workspace_role_permissions(workspace_id)?;
    let item_list = storage.query_catalog_items(workspace_id)?;
    let items: Vec<(Uuid, String)> = item_list
        .into_iter()
        .filter(|it| it.status == EntityStatus::Active)
        .map(|it| (it.id, it.name))
        .collect();
    let locations = storage.list_active_locations(workspace_id)?;
    let item_names: HashMap<Uuid, String> = items.iter().cloned().collect();
    let loc_names: HashMap<Uuid, String> = locations.iter().cloned().collect();

    let incidents = storage
        .query_incidents(workspace_id)?
        .into_iter()
        .map(|inc| IncidentVm {
            id: inc.id,
            kind: map_incident_kind_vm(inc.incident_type),
            item_name: inc.item_id.and_then(|id| item_names.get(&id).cloned()),
            location_name: inc.location_id.and_then(|id| loc_names.get(&id).cloned()),
            notes: inc.notes,
            resolution_note: inc.resolution_note,
            status: map_incident_status_vm(inc.status),
            photo_media_id: inc.photo_media_id,
            unknown_epc: inc.unknown_epc,
            created_at: inc.created_at,
        })
        .collect();

    Ok(IncidentsData {
        permissions,
        items,
        locations,
        incidents,
    })
}

const fn map_incident_kind_storage(kind: IncidentKindVm) -> IncidentType {
    match kind {
        IncidentKindVm::Damaged => IncidentType::Damaged,
        IncidentKindVm::MissingBarcode => IncidentType::MissingBarcode,
        IncidentKindVm::UnlistedItem => IncidentType::UnlistedItem,
        IncidentKindVm::QuantityMismatch => IncidentType::QuantityMismatch,
        IncidentKindVm::Expired => IncidentType::Expired,
        IncidentKindVm::UnknownRfidTag => IncidentType::UnknownRfidTag,
    }
}

const fn map_incident_kind_vm(kind: IncidentType) -> IncidentKindVm {
    match kind {
        IncidentType::Damaged => IncidentKindVm::Damaged,
        IncidentType::MissingBarcode => IncidentKindVm::MissingBarcode,
        IncidentType::UnlistedItem => IncidentKindVm::UnlistedItem,
        IncidentType::QuantityMismatch => IncidentKindVm::QuantityMismatch,
        IncidentType::Expired => IncidentKindVm::Expired,
        IncidentType::UnknownRfidTag => IncidentKindVm::UnknownRfidTag,
    }
}

const fn map_incident_status_storage(status: IncidentStatusVm) -> IncidentStatus {
    match status {
        IncidentStatusVm::Open => IncidentStatus::Open,
        IncidentStatusVm::Resolved => IncidentStatus::Resolved,
        IncidentStatusVm::Dismissed => IncidentStatus::Dismissed,
    }
}

const fn map_incident_status_vm(status: IncidentStatus) -> IncidentStatusVm {
    match status {
        IncidentStatus::Open => IncidentStatusVm::Open,
        IncidentStatus::Resolved => IncidentStatusVm::Resolved,
        IncidentStatus::Dismissed => IncidentStatusVm::Dismissed,
    }
}

const fn map_restock_status_vm(status: RestockOrderStatus) -> RestockOrderStatusVm {
    match status {
        RestockOrderStatus::Draft => RestockOrderStatusVm::Draft,
        RestockOrderStatus::Sent => RestockOrderStatusVm::Sent,
        RestockOrderStatus::Receiving => RestockOrderStatusVm::Receiving,
        RestockOrderStatus::Received => RestockOrderStatusVm::Received,
        RestockOrderStatus::Cancelled => RestockOrderStatusVm::Cancelled,
    }
}

fn normalize_table_page_size(size: usize) -> usize {
    if PAGE_SIZE_OPTIONS.contains(&size) {
        size
    } else {
        DEFAULT_PAGE_SIZE
    }
}

fn read_restock_data(storage: &Storage, workspace_id: Uuid) -> StorageResult<RestockData> {
    let (_role, permissions) = storage.query_workspace_role_permissions(workspace_id)?;
    let workspace_name = storage
        .workspace_name(workspace_id)?
        .unwrap_or_else(|| "Almacén".to_string());
    let items_map: HashMap<Uuid, ItemProjection> = storage
        .query_catalog_items(workspace_id)?
        .into_iter()
        .map(|it| (it.id, it))
        .collect();
    let mut catalog_items: Vec<RestockCatalogItemVm> = items_map
        .values()
        .filter(|it| it.status == EntityStatus::Active)
        .map(|it| RestockCatalogItemVm {
            id: it.id,
            name: it.name.clone(),
            sku: it.sku.clone(),
            base_unit: it.base_unit,
            default_location_id: it.default_location_id,
            preferred_supplier_id: it.preferred_supplier_id,
            last_unit_cost: it.last_unit_cost.clone(),
            currency: it.currency.clone(),
        })
        .collect();
    catalog_items.sort_by_key(|a| a.name.to_lowercase());

    let mut suppliers: Vec<RestockSupplierVm> = storage
        .query_catalog_suppliers(workspace_id)?
        .into_iter()
        .filter(|sup| sup.status == EntityStatus::Active)
        .map(|sup| RestockSupplierVm {
            id: sup.id,
            name: sup.name,
            phone_code: sup.phone_code,
            phone: sup.phone,
        })
        .collect();
    suppliers.sort_by_key(|a| a.name.to_lowercase());

    let suggestion_groups = storage
        .query_restock_suggestions(workspace_id)?
        .into_iter()
        .map(|g| RestockSuggestionGroupVm {
            supplier_id: g.whatsapp_group.supplier_id,
            supplier_name: g.whatsapp_group.supplier_name,
            blind_receiving: true,
            items: g
                .items
                .into_iter()
                .map(|it| RestockSuggestionItemVm {
                    item_id: it.item_id,
                    sku: it.sku,
                    item_name: it.item_name,
                    base_unit: it.base_unit,
                    current_qty: it.current_qty,
                    min_stock: it.min_stock,
                    par_level: it.par_level,
                    suggested_qty_text: it.suggested_qty.to_string(),
                    default_location_id: it.default_location_id,
                    last_unit_cost: it.last_unit_cost,
                    currency: it.currency,
                    pack_size_note: it.pack_size_note,
                    uom_pack: it.uom_pack,
                })
                .collect(),
        })
        .collect();
    let orders = storage
        .query_restock_orders(workspace_id)?
        .into_iter()
        .map(|o| RestockOrderVm {
            id: o.order.id,
            supplier_id: o.order.supplier_id,
            supplier_name: o.supplier_name,
            status: map_restock_status_vm(o.order.status),
            blind_receiving: o.order.blind_receiving,
            notes: o.order.notes,
            version: o.order.version,
            items: o
                .items
                .into_iter()
                .map(|li| {
                    let meta = items_map.get(&li.item_id);
                    RestockOrderLineVm {
                        id: li.id,
                        item_id: li.item_id,
                        item_name: meta.map_or_else(|| li.item_id.to_string(), |m| m.name.clone()),
                        sku: meta.and_then(|m| m.sku.clone()),
                        requested_qty: li.requested_qty,
                        received_qty: li.received_qty,
                        discrepancy_qty: li.discrepancy_qty,
                        base_unit: meta.map_or(CountingUnit::Unit, |m| m.base_unit),
                        destination_location_id: li.destination_location_id,
                        unit_cost: li.unit_cost,
                        currency: li.currency,
                    }
                })
                .collect(),
        })
        .collect();
    Ok(RestockData {
        workspace_name,
        permissions,
        suggestion_groups,
        orders,
        catalog_items,
        suppliers,
    })
}

fn read_receiving_data(
    storage: &Storage,
    workspace_id: Uuid,
    selected_order_id: Option<Uuid>,
) -> StorageResult<ReceivingData> {
    let (_role, permissions) = storage.query_workspace_role_permissions(workspace_id)?;
    let default_currency = storage
        .query_workspace_default_currency(workspace_id)?
        .unwrap_or_else(|| "EUR".to_string());
    let locations = storage.list_active_locations(workspace_id)?;
    let default_loc = locations.first().map(|(id, _)| *id);
    let items_map: HashMap<Uuid, ItemProjection> = storage
        .query_catalog_items(workspace_id)?
        .into_iter()
        .map(|it| (it.id, it))
        .collect();

    let orders: Vec<ReceivingOrderVm> = storage
        .query_restock_orders(workspace_id)?
        .into_iter()
        .filter(|o| {
            matches!(
                o.order.status,
                RestockOrderStatus::Sent
                    | RestockOrderStatus::Receiving
                    | RestockOrderStatus::Received
                    | RestockOrderStatus::Cancelled
            )
        })
        .map(|o| ReceivingOrderVm {
            order_id: o.order.id,
            supplier_name: o.supplier_name,
            status: map_restock_status_vm(o.order.status),
            blind_receiving: o.order.blind_receiving,
            expected_version: o.order.version,
            ordered_at: o.order.ordered_at,
            received_at: o.order.received_at,
            lines: o
                .items
                .into_iter()
                .map(|li| {
                    let meta = items_map.get(&li.item_id);
                    let counted = if o.order.status == RestockOrderStatus::Received {
                        li.counted_qty.unwrap_or(li.received_qty).to_string()
                    } else if o.order.status == RestockOrderStatus::Cancelled
                        || o.order.blind_receiving
                    {
                        String::new()
                    } else {
                        li.requested_qty.to_string()
                    };
                    ReceivingLineVm {
                        order_item_id: li.id,
                        item_id: li.item_id,
                        item_name: meta.map_or_else(|| li.item_id.to_string(), |m| m.name.clone()),
                        sku: meta.and_then(|m| m.sku.clone()),
                        barcode: meta.and_then(|m| m.barcode.clone()),
                        item_kind: meta.map_or(ItemKind::Consumable, |m| m.item_kind),
                        base_unit: meta.map_or(CountingUnit::Unit, |m| m.base_unit),
                        requested_qty: li.requested_qty,
                        destination_location_id: li
                            .destination_location_id
                            .or_else(|| meta.and_then(|m| m.default_location_id))
                            .or(default_loc),
                        counted_text: counted,
                        batch_code: li.batch_code.unwrap_or_default(),
                        expires_at: li
                            .expires_at
                            .map(|d| d.format("%Y-%m-%d").to_string())
                            .unwrap_or_default(),
                        unit_cost: li.unit_cost.unwrap_or_default(),
                        currency: li.currency.unwrap_or_else(|| default_currency.clone()),
                        discrepancy_qty: li.discrepancy_qty,
                        capture_method: CaptureMethod::Manual,
                    }
                })
                .collect(),
        })
        .collect();

    let resolved_selected = selected_order_id
        .filter(|id| orders.iter().any(|o| o.order_id == *id))
        .or_else(|| {
            orders
                .iter()
                .find(|o| {
                    matches!(
                        o.status,
                        RestockOrderStatusVm::Sent | RestockOrderStatusVm::Receiving
                    )
                })
                .or_else(|| orders.first())
                .map(|o| o.order_id)
        });

    Ok(ReceivingData {
        permissions,
        locations,
        orders,
        selected_order_id: resolved_selected,
    })
}

fn ensure_parent_dir(db_path: &Path) -> StorageResult<()> {
    if let Some(parent) = db_path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    Ok(())
}

pub(crate) fn read_dashboard_data(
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

    let mut ops_with_dependents = HashSet::new();
    for entry in &bundle.pending_review {
        if !storage
            .list_dependent_outbox_ids(entry.operation_id)?
            .is_empty()
        {
            ops_with_dependents.insert(entry.operation_id);
        }
    }

    Ok(map_dashboard_bundle(bundle, &ops_with_dependents))
}

fn media_purpose_label_es(purpose: MediaPurpose) -> String {
    match purpose {
        MediaPurpose::ItemPhoto => "Foto de artículo",
        MediaPurpose::IncidentPhoto => "Foto de incidencia",
        MediaPurpose::Document => "Recibo / documento",
    }
    .to_string()
}

fn map_dashboard_bundle(
    bundle: DashboardBundle,
    ops_with_dependents: &HashSet<Uuid>,
) -> DashboardData {
    let DashboardBundle {
        workspace_name,
        role,
        permissions,
        locations,
        snapshot,
        pending_review,
        failed_media,
    } = bundle;

    let locations = locations
        .into_iter()
        .map(|(id, name)| DashboardLocationOption { id, name })
        .collect();

    let total_pending_review = pending_review.len().saturating_add(failed_media.len());
    let alerts = DashboardAlertCounts {
        out_of_stock: snapshot.alerts.out_of_stock_count,
        low_stock: snapshot.alerts.low_stock_count,
        expired: snapshot.alerts.expired_count,
        expiring_30d: snapshot.alerts.expiring_30d_count,
        open_incidents: snapshot.alerts.open_incidents_count,
        pending_review: total_pending_review,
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
    let pending_review_summary = if let Some(first) = pending_review.first() {
        let code = first
            .error_code
            .map(magatzem_core::ApiErrorCode::as_str)
            .unwrap_or_else(|| first.action.as_str());
        let detail = first
            .error_message
            .as_deref()
            .filter(|m| !m.trim().is_empty())
            .unwrap_or("requiere revisión al sincronizar");
        let extra = if total_pending_review > 1 {
            format!(" (+{} más)", total_pending_review - 1)
        } else {
            String::new()
        };
        Some(format!(
            "Por revisar ({total_pending_review}): {code} — {detail}{extra}"
        ))
    } else {
        failed_media.first().map(|media| {
            let detail = media
                .last_error
                .as_deref()
                .filter(|m| !m.trim().is_empty())
                .unwrap_or("subida fallida en almacenamiento remoto");
            format!("Por revisar ({total_pending_review}): error de medio — {detail}")
        })
    };

    let pending_review_vms = pending_review
        .into_iter()
        .map(|entry| {
            let has_dependents = ops_with_dependents.contains(&entry.operation_id);
            PendingReviewViewModel {
                operation_id: entry.operation_id,
                action: entry.action,
                entity_type: entry.entity_type,
                entity_id: entry.entity_id,
                status: entry.status,
                error_code: entry.error_code,
                error_message: entry.error_message,
                attempts: entry.attempts,
                created_at: entry.created_at,
                has_dependents,
            }
        })
        .collect();

    let failed_media_vms = failed_media
        .into_iter()
        .map(|media| FailedMediaViewModel {
            media_id: media.media_id,
            purpose_label: media_purpose_label_es(media.purpose),
            local_path: media.local_path,
            byte_size: media.byte_size,
            last_error: media.last_error,
            updated_at: media.updated_at,
        })
        .collect();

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
        role,
        permissions,
        locations,
        alerts,
        pending_review_item_ids,
        pending_review_summary,
        pending_review: pending_review_vms,
        failed_media: failed_media_vms,
        rows,
    }
}

fn read_workspace_admin_data(
    storage: &Storage,
    workspace_id: Uuid,
    is_online: bool,
) -> StorageResult<WorkspaceAdminData> {
    let (role, permissions) = storage.query_workspace_role_permissions(workspace_id)?;
    let rfid_tags = storage
        .query_rfid_tags(workspace_id)?
        .into_iter()
        .map(map_rfid_tag_vm)
        .collect();
    let items = storage
        .query_catalog_items(workspace_id)?
        .into_iter()
        .map(|i| (i.id, i.name))
        .collect();
    let locations = storage
        .query_catalog_locations(workspace_id)?
        .into_iter()
        .map(|l| (l.id, l.name))
        .collect();
    Ok(WorkspaceAdminData {
        role,
        permissions,
        is_online,
        members: Vec::new(),
        tokens: Vec::new(),
        rfid_tags,
        items,
        locations,
        batches: Vec::new(),
        online_epc_result: None,
        online_error: None,
    })
}

fn map_rfid_tag_vm(tag: RfidTagProjection) -> RfidTagVm {
    RfidTagVm {
        id: tag.id,
        epc: tag.epc,
        tid: tag.tid,
        tag_type: tag.tag_type,
        target_type: tag.target_type,
        item_id: tag.item_id,
        location_id: tag.location_id,
        batch_id: tag.batch_id,
        item_uom_id: tag.item_uom_id,
        status: tag.status,
        version: tag.version,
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
        categories: ["EPP", "Reactivos", "Logística", "Equipamiento"]
            .into_iter()
            .map(|name| CategoryProjection {
                id: Uuid::now_v7(),
                workspace_id,
                name: name.to_string(),
                status: EntityStatus::Active,
                version: 1,
                created_at: updated_at.clone(),
                updated_at: updated_at.clone(),
            })
            .collect(),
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

#[cfg(test)]
mod tests {
    use super::DesktopSyncConfig;
    use uuid::Uuid;

    #[test]
    fn desktop_sync_config_parses_oidc_loopback_and_workspace_uuid() {
        assert_eq!(
            DesktopSyncConfig::from_env_vars(None, None, None, None).unwrap(),
            None
        );

        let err_redirect = DesktopSyncConfig::from_env_vars(
            Some("https://api.magatzem.example"),
            None,
            Some("https://evil.example/cb"),
            None,
        )
        .unwrap_err();
        assert!(err_redirect.contains("MAGATZEM_OIDC_REDIRECT_URI"));

        let err_ws = DesktopSyncConfig::from_env_vars(
            Some("https://api.magatzem.example"),
            None,
            None,
            Some("no-es-uuid"),
        )
        .unwrap_err();
        assert!(err_ws.contains("MAGATZEM_WORKSPACE_ID"));

        let ws = Uuid::now_v7();
        let ws_str = ws.to_string();
        let cfg = DesktopSyncConfig::from_env_vars(
            Some("http://127.0.0.1:8080"),
            Some("magatzem-custom-client"),
            Some("http://127.0.0.1:1455/callback"),
            Some(&ws_str),
        )
        .unwrap()
        .unwrap();
        assert_eq!(cfg.oidc_client_id.as_deref(), Some("magatzem-custom-client"));
        assert_eq!(
            cfg.oidc_redirect_uri.as_deref(),
            Some("http://127.0.0.1:1455/callback")
        );
        assert_eq!(cfg.preferred_workspace_id, Some(ws));
        assert_eq!(cfg.engine_config.preferred_workspace_id, Some(ws));
    }
}
