use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use gpui::prelude::FluentBuilder;
use gpui::{
    App, AppContext, Context, Entity, FocusHandle, Focusable, InteractiveElement, IntoElement,
    KeyDownEvent, ParentElement, Render, SharedString, Styled, Subscription, Task, WeakEntity,
    Window, div,
};
use magatzem_core::WorkspaceRole;
use magatzem_storage::{MediaPurpose, StorageResult};
use magatzem_sync::{KeyringSessionStore, SessionStore};
use magatzem_ui::{
    AbcClassificationVm, AbcSkuRowVm, AlertFilter, AnalyticsData, AnalyticsView, AppSection,
    BatchIntakeRequest, CancelRestockOrderRequest, CatalogData, CatalogSaveCategoryRequest,
    CatalogSaveItemRequest, CatalogSaveLocationRequest, CatalogSaveSupplierRequest, CatalogView,
    ConflictDiscardRequest, CreateIncidentRequest, CreateTokenRequest, CreatedIntegrationTokenVm,
    CycleCountData, CycleCountView, DEFAULT_PAGE_SIZE, DailyDashboardView, DashboardData, FONT_UI,
    HardwareBridge, IncidentsData, IncidentsView, IntegrationTokenVm, ItemDetailData,
    ItemDetailView, NativeLoginRequest, QuarantineBatchRequest, QuickAdjustRequest,
    ReceiveOrderRequest, ReceivingData, ReceivingView, ReleaseBatchRequest,
    ReplenishmentRecommendationVm, ResolveIncidentRequest, RestockData, RestockView, RfidTagVm,
    SaveRestockOrderRequest, SaveRfidTagRequest, SendRestockOrderRequest, StarterTemplateProfileVm,
    SubmitCycleCountRequest, ToastItem, ToastSink, ToastStore, ToastTone, TransferOutRequest,
    UpdateMemberPermsRequest, WeeklyKpisVm, WorkspaceAdminData, WorkspaceAdminView,
    WorkspaceMemberVm, active_palette, render_sidebar, render_toast_stack, toggle_theme,
};

/// File picker callback invoked when attaching a local photo (defaults to `gpui::App::prompt_for_paths`).
pub type PhotoPickerHandler =
    Arc<dyn Fn(&mut App) -> Task<Result<Option<PathBuf>, String>> + Send + Sync>;

fn default_photo_picker() -> PhotoPickerHandler {
    Arc::new(|cx| {
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Seleccionar fotografía".into()),
        });
        cx.spawn(async move |_cx| match rx.await {
            Ok(Ok(Some(mut paths))) => Ok(paths.drain(..).next()),
            Ok(Ok(None)) => Ok(None),
            Ok(Err(err)) => Err(format!("No se pudo abrir el selector de archivos: {err}")),
            Err(_) => Ok(None),
        })
    })
}

/// Browser opener callback invoked when launching goauthentik OIDC PKCE authorization.
///
/// Defaults to [`gpui::App::open_url`](https://docs.rs/gpui/0.3.0/gpui/struct.App.html#method.open_url)
/// and is injectable in headless `#[gpui::test]` runs.
pub type UrlOpenHandler = Arc<dyn Fn(&str, &mut App) + Send + Sync>;

fn default_url_opener() -> UrlOpenHandler {
    Arc::new(|url, cx| cx.open_url(url))
}
use uuid::Uuid;

use crate::app_service::{
    DesktopAppService, DesktopSyncConfig, format_storage_error, local_civil_date,
};
use crate::hardware::DesktopHardwareBridge;
use crate::sync_worker::{SyncUiEvent, SyncWorkerHandle, format_sync_error_es};

/// Root desktop view coordinating `DailyDashboardView` with off-UI-thread SQLite and HTTPS sync tasks.
///
/// Sources:
/// - https://docs.rs/gpui/0.3.0/gpui/struct.Context.html#method.spawn
/// - https://docs.rs/gpui/0.3.0/gpui/struct.AsyncApp.html#method.background_spawn
/// - https://docs.rs/gpui/0.3.0/gpui/struct.WeakEntity.html#method.update
/// - https://docs.rs/gpui/0.3.0/gpui/trait.Focusable.html
/// - https://docs.rs/gpui/0.3.0/gpui/struct.App.html#method.open_url
pub struct DesktopRootView {
    active_section: AppSection,
    item_detail_return_section: AppSection,
    sidebar_collapsed: bool,
    active_item_id: Option<Uuid>,
    pending_detail_refresh: Option<Uuid>,
    table_page_size: usize,
    pending_table_page_size: Option<usize>,
    dashboard: Entity<DailyDashboardView>,
    catalog: Entity<CatalogView>,
    item_detail: Entity<ItemDetailView>,
    cycle_count: Entity<CycleCountView>,
    incidents: Entity<IncidentsView>,
    restock: Entity<RestockView>,
    receiving: Entity<ReceivingView>,
    analytics: Entity<AnalyticsView>,
    workspace_admin: Entity<WorkspaceAdminView>,
    service: Option<DesktopAppService>,
    pending_adjustments: VecDeque<QuickAdjustRequest>,
    pending_dashboard_batches: VecDeque<BatchIntakeRequest>,
    pending_cycle_count_batches: VecDeque<BatchIntakeRequest>,
    init_task: Option<Task<()>>,
    page_size_task: Option<Task<()>>,
    worker_task: Option<Task<()>>,
    dashboard_batch_task: Option<Task<()>>,
    catalog_reload_task: Option<Task<()>>,
    catalog_mutation_task: Option<Task<()>>,
    detail_reload_task: Option<Task<()>>,
    detail_mutation_task: Option<Task<()>>,
    cycle_count_reload_task: Option<Task<()>>,
    cycle_count_mutation_task: Option<Task<()>>,
    incidents_task: Option<Task<()>>,
    restock_task: Option<Task<()>>,
    receiving_task: Option<Task<()>>,
    admin_task: Option<Task<()>>,
    photo_task: Option<Task<()>>,
    sync_worker: Option<SyncWorkerHandle>,
    sync_events_task: Option<Task<()>>,
    toast_store: ToastStore,
    toast_timers: HashMap<u64, Task<()>>,
    _view_subscriptions: Vec<Subscription>,
    url_opener: UrlOpenHandler,
    photo_picker: PhotoPickerHandler,
}

struct RemoteBootstrapState {
    service: DesktopAppService,
    data: DashboardData,
    table_page_size: usize,
    worker: SyncWorkerHandle,
    event_rx: smol::channel::Receiver<SyncUiEvent>,
}

impl DesktopRootView {
    /// Opens SQLite asynchronously off the UI thread (seeding demo data if empty) and focuses the dashboard.
    pub fn from_db_path(
        db_path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let date = local_civil_date();
        Self::init_with_loader(window, cx, move || {
            let service = DesktopAppService::open(&db_path, date)?;
            let data = service.load_dashboard(date)?;
            let table_page_size = service.load_table_page_size().unwrap_or(DEFAULT_PAGE_SIZE);
            Ok((service, data, table_page_size))
        })
    }

    /// Opens desktop SQLite off the UI thread honoring debug/`MAGATZEM_DEMO_SEED` seeding rules.
    pub fn from_desktop_db_path(
        db_path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let date = local_civil_date();
        Self::init_with_loader(window, cx, move || {
            let service = DesktopAppService::open_for_desktop(&db_path, date)?;
            let data = service.load_dashboard(date)?;
            let table_page_size = service.load_table_page_size().unwrap_or(DEFAULT_PAGE_SIZE);
            Ok((service, data, table_page_size))
        })
    }

    /// Starts desktop either 100% offline (`sync_config = None`) or connected to `magatzem-api`
    /// (`sync_config = Some(...)`) using OS keyring credentials without blocking the GPUI UI thread.
    pub fn from_desktop_config(
        db_path: PathBuf,
        sync_config: Option<DesktopSyncConfig>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        match sync_config {
            None => Self::from_desktop_db_path(db_path, window, cx),
            Some(cfg) => Self::from_remote_config(
                db_path,
                cfg,
                Arc::new(KeyringSessionStore::default_desktop()),
                window,
                cx,
            ),
        }
    }

    /// Starts desktop in remote server-backed mode (`workspace_id: Option<Uuid>`, no demo seed)
    /// spawning [`SyncWorkerHandle`] and subscribing to its `smol::channel` on GPUI's executor.
    pub fn from_remote_config(
        db_path: PathBuf,
        sync_config: DesktopSyncConfig,
        session_store: Arc<dyn SessionStore>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::from_remote_config_with_url_opener(
            db_path,
            sync_config,
            session_store,
            default_url_opener(),
            window,
            cx,
        )
    }

    /// Variant of [`Self::from_remote_config`] accepting a custom [`UrlOpenHandler`] (for tests).
    pub fn from_remote_config_with_url_opener(
        db_path: PathBuf,
        sync_config: DesktopSyncConfig,
        session_store: Arc<dyn SessionStore>,
        url_opener: UrlOpenHandler,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut root = Self::new_unloaded_with_url_opener(url_opener, window, cx);
        let date = local_civil_date();
        root.init_task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    let service = DesktopAppService::open_for_remote(&db_path)
                        .map_err(|err| format_storage_error(&err))?;
                    let data = service
                        .load_dashboard_or_empty(date)
                        .map_err(|err| format_storage_error(&err))?;
                    let table_page_size = service
                        .load_table_page_size()
                        .unwrap_or(DEFAULT_PAGE_SIZE);
                    let (worker, event_rx) = SyncWorkerHandle::spawn(
                        service.storage_handle(),
                        sync_config,
                        session_store,
                    )
                    .map_err(|err| format_sync_error_es(&err))?;
                    Ok::<RemoteBootstrapState, String>(RemoteBootstrapState {
                        service,
                        data,
                        table_page_size,
                        worker,
                        event_rx,
                    })
                })
                .await;
            let _ = this.update(cx, |root, cx| root.finish_remote_load(result, cx));
        }));
        root
    }

    /// Renders an immediate fatal configuration error banner without accessing disk or network.
    pub fn with_fatal_error(
        message: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let root = Self::new_unloaded(window, cx);
        let msg: SharedString = message.into();
        root.dashboard.update(cx, |view, cx| {
            view.set_fatal_error(Some(msg), cx);
        });
        root
    }

    /// Mounts the dashboard backed by an already opened `DesktopAppService`, loading data off the UI thread.
    pub fn with_service(
        service: DesktopAppService,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let date = local_civil_date();
        Self::init_with_loader(window, cx, move || {
            let data = service.load_dashboard(date)?;
            let table_page_size = service.load_table_page_size().unwrap_or(DEFAULT_PAGE_SIZE);
            Ok((service, data, table_page_size))
        })
    }

    /// Returns a handle to the mounted `DailyDashboardView`.
    #[must_use]
    pub fn dashboard(&self) -> &Entity<DailyDashboardView> {
        &self.dashboard
    }

    /// Returns a handle to the mounted `CatalogView`.
    #[must_use]
    pub fn catalog(&self) -> &Entity<CatalogView> {
        &self.catalog
    }

    /// Returns a handle to the mounted `ItemDetailView`.
    #[must_use]
    pub fn item_detail(&self) -> &Entity<ItemDetailView> {
        &self.item_detail
    }

    /// Returns a handle to the mounted `CycleCountView`.
    #[must_use]
    pub fn cycle_count(&self) -> &Entity<CycleCountView> {
        &self.cycle_count
    }

    /// Returns a handle to the mounted `IncidentsView`.
    #[must_use]
    pub fn incidents(&self) -> &Entity<IncidentsView> {
        &self.incidents
    }

    /// Returns a handle to the mounted `RestockView`.
    #[must_use]
    pub fn restock(&self) -> &Entity<RestockView> {
        &self.restock
    }

    /// Returns a handle to the mounted `ReceivingView`.
    #[must_use]
    pub fn receiving(&self) -> &Entity<ReceivingView> {
        &self.receiving
    }

    /// Returns a handle to the mounted `AnalyticsView`.
    #[must_use]
    pub fn analytics(&self) -> &Entity<AnalyticsView> {
        &self.analytics
    }

    /// Returns a handle to the mounted `WorkspaceAdminView`.
    #[must_use]
    pub fn workspace_admin(&self) -> &Entity<WorkspaceAdminView> {
        &self.workspace_admin
    }

    /// Returns the currently active workspace navigation section.
    #[must_use]
    pub const fn active_section(&self) -> AppSection {
        self.active_section
    }

    /// Returns whether the left navigation sidebar is currently collapsed.
    #[must_use]
    pub const fn is_sidebar_collapsed(&self) -> bool {
        self.sidebar_collapsed
    }

    /// Toggles the collapsible navigation sidebar width.
    pub fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.sidebar_collapsed = !self.sidebar_collapsed;
        cx.notify();
    }

    /// Replaces the platform photo picker (used by headless `#[gpui::test]` suites).
    pub fn set_photo_picker(&mut self, picker: PhotoPickerHandler) {
        self.photo_picker = picker;
    }

    /// Pushes a non-blank floating toast notification and schedules tone-scaled auto-dismiss.
    pub fn push_toast(
        &mut self,
        tone: ToastTone,
        message: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) {
        let msg: SharedString = message.into();
        let Some(id) = self.toast_store.push(tone, msg.as_ref()) else {
            return;
        };
        let active_ids: HashSet<u64> = self.toast_store.items().iter().map(|t| t.id).collect();
        self.toast_timers
            .retain(|existing_id, _| active_ids.contains(existing_id));

        let delay = tone.auto_dismiss_duration();
        let timer_task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let _ = this.update(cx, |root, cx| {
                root.dismiss_toast(id, cx);
            });
        });
        self.toast_timers.insert(id, timer_task);
        cx.notify();
    }

    /// Dismisses an active floating toast by ID and cancels its pending timer.
    pub fn dismiss_toast(&mut self, id: u64, cx: &mut Context<Self>) {
        self.toast_timers.remove(&id);
        if self.toast_store.dismiss(id) {
            cx.notify();
        }
    }

    /// Returns currently visible floating toast notifications.
    #[must_use]
    pub fn active_toasts(&self) -> &[ToastItem] {
        self.toast_store.items()
    }

    /// Switches the active section and focuses + refreshes the target view off the UI thread.
    pub fn open_section(
        &mut self,
        section: AppSection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (role, perms, pending_review) = {
            let dash = self.dashboard.read(cx).data();
            (dash.role, dash.permissions, dash.effective_pending_review_count())
        };
        if !section.is_accessible(role, perms, pending_review) {
            return;
        }
        match section {
            AppSection::Review => {
                self.dashboard.update(cx, |view, cx| {
                    view.set_alert_filter_exact(AlertFilter::PendingReview, cx);
                });
            }
            AppSection::Dashboard => {
                self.dashboard.update(cx, |view, cx| {
                    if view.filters().alert_filter == AlertFilter::PendingReview {
                        view.set_alert_filter_exact(AlertFilter::All, cx);
                    }
                });
            }
            _ => {}
        }
        if section != AppSection::ItemDetail {
            self.pending_detail_refresh = None;
        }
        self.active_section = section;
        match section {
            AppSection::Catalog => {
                let fh = self.catalog.focus_handle(cx);
                window.focus(&fh, cx);
                self.reload_catalog(cx);
            }
            AppSection::ItemDetail => {
                let fh = self.item_detail.focus_handle(cx);
                window.focus(&fh, cx);
                if let Some(item_id) = self.active_item_id {
                    self.reload_item_detail(item_id, cx);
                }
            }
            AppSection::CycleCount => {
                let fh = self.cycle_count.focus_handle(cx);
                window.focus(&fh, cx);
                let loc = self.cycle_count.read(cx).data().selected_location_id;
                self.reload_cycle_count(loc, cx);
            }
            AppSection::Incidents => {
                let fh = self.incidents.focus_handle(cx);
                window.focus(&fh, cx);
                self.reload_incidents(cx);
            }
            AppSection::Restock => {
                let fh = self.restock.focus_handle(cx);
                window.focus(&fh, cx);
                self.reload_restock(cx);
            }
            AppSection::Receiving => {
                let fh = self.receiving.focus_handle(cx);
                window.focus(&fh, cx);
                self.receiving.update(cx, |v, cx| v.show_inbox(cx));
                self.reload_receiving(None, false, cx);
            }
            AppSection::Analytics => {
                let fh = self.analytics.focus_handle(cx);
                window.focus(&fh, cx);
                let dash = self.dashboard.read(cx).data();
                let perms = dash.permissions;
                let online = self.sync_worker.is_some();
                let window_days = self.analytics.read(cx).data().window_days;
                self.analytics.update(cx, |view, cx| {
                    view.set_shell_context(perms, online, cx);
                    if online && perms.can_read_analytics() {
                        view.set_loading(true, cx);
                    }
                });
                if online && perms.can_read_analytics()
                    && let Some(worker) = &self.sync_worker
                {
                    worker.load_analytics(Some(window_days));
                }
            }
            AppSection::Admin => {
                let fh = self.workspace_admin.focus_handle(cx);
                window.focus(&fh, cx);
                let dash = self.dashboard.read(cx).data();
                let role = dash.role;
                let perms = dash.permissions;
                let online = self.sync_worker.is_some();
                self.workspace_admin.update(cx, |view, cx| {
                    view.set_shell_context(role, perms, online, cx);
                });
                self.reload_workspace_admin(cx);
                if online && role == WorkspaceRole::Owner
                    && let Some(worker) = &self.sync_worker
                {
                    worker.load_workspace_members();
                    worker.load_integration_tokens();
                }
            }
            _ => {
                let fh = self.dashboard.focus_handle(cx);
                window.focus(&fh, cx);
            }
        }
        cx.notify();
    }

    /// Switches to `ReceivingView` focused on `order_id`.
    pub fn open_receiving_order(
        &mut self,
        order_id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.dashboard.read(cx).data().permissions.can_use() {
            return;
        }
        self.pending_detail_refresh = None;
        self.active_section = AppSection::Receiving;
        let fh = self.receiving.focus_handle(cx);
        window.focus(&fh, cx);
        self.reload_receiving(Some(order_id), true, cx);
        cx.notify();
    }

    /// Opens the Item Detail view (`Ficha`) for `item_id`, loading folded data off the UI thread
    /// and requesting cached Garage media download when an uncached `photo_media_id` exists.
    pub fn open_item_detail(
        &mut self,
        item_id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active_section != AppSection::ItemDetail {
            self.item_detail_return_section = self.active_section;
        }
        self.active_item_id = Some(item_id);
        self.active_section = AppSection::ItemDetail;
        let fh = self.item_detail.focus_handle(cx);
        window.focus(&fh, cx);
        self.reload_item_detail(item_id, cx);
        cx.notify();
    }

    fn init_with_loader(
        window: &mut Window,
        cx: &mut Context<Self>,
        loader: impl FnOnce() -> StorageResult<(DesktopAppService, DashboardData, usize)>
            + Send
            + 'static,
    ) -> Self {
        let mut root = Self::new_unloaded(window, cx);
        root.init_task = Some(cx.spawn(async move |this, cx| {
            let result = cx.background_spawn(async move { loader() }).await;
            let _ = this.update(cx, |root, cx| root.finish_initial_load(result, cx));
        }));
        root
    }

    fn new_unloaded(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::new_unloaded_with_url_opener(default_url_opener(), window, cx)
    }

    fn new_unloaded_with_url_opener(
        url_opener: UrlOpenHandler,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let hid_bridge = Arc::new(Mutex::new(DesktopHardwareBridge::default()));
        let root_adjust = cx.weak_entity();
        let root_dash_batch = cx.weak_entity();
        let root_retry_op = cx.weak_entity();
        let root_discard_op = cx.weak_entity();
        let root_retry_media = cx.weak_entity();
        let root_auth_native = cx.weak_entity();
        let root_auth_start = cx.weak_entity();
        let root_auth_cancel = cx.weak_entity();
        let root_ws_select = cx.weak_entity();
        let root_dash_open = cx.weak_entity();

        let make_toast_sink = |weak: WeakEntity<DesktopRootView>| -> ToastSink {
            Arc::new(move |tone, msg, cx| {
                let _ = weak.update(cx, |root, cx| {
                    root.push_toast(tone, msg, cx);
                });
            })
        };

        let make_page_size_handler = |weak: WeakEntity<DesktopRootView>| {
            Arc::new(move |size: usize, _window: &mut Window, cx: &mut App| {
                let _ = weak.update(cx, |root, cx| {
                    root.persist_table_page_size(size, cx);
                });
            })
        };

        let dashboard = cx.new(|cx| {
            let mut view = DailyDashboardView::new(DashboardData::default(), cx)
                .with_host_renders_modals(true)
                .with_toast_sink(make_toast_sink(root_adjust.clone()))
                .with_on_page_size_change(make_page_size_handler(root_adjust.clone()))
                .with_on_adjust(Arc::new(move |req, _window, cx| {
                    let _ = root_adjust.update(cx, |root, cx| {
                        root.enqueue_adjust(req, cx);
                    });
                }))
                .with_on_batch_intake(Arc::new(move |req, _window, cx| {
                    let _ = root_dash_batch.update(cx, |root, cx| {
                        root.apply_batch_intake_from_dashboard(req, cx);
                    });
                }))
                .with_on_hid_key(Arc::new(move |event: &KeyDownEvent| {
                    handle_hid_key_event(&hid_bridge, event)
                }))
                .with_on_retry_conflict(Arc::new(move |op_id: Uuid, _window, cx| {
                    let _ = root_retry_op.update(cx, |root, cx| {
                        root.dispatch_retry_conflict(op_id, cx);
                    });
                }))
                .with_on_discard_conflict(Arc::new(
                    move |req: ConflictDiscardRequest, _window, cx| {
                        let _ = root_discard_op.update(cx, |root, cx| {
                            root.dispatch_discard_conflict(req, cx);
                        });
                    },
                ))
                .with_on_retry_failed_media(Arc::new(move |media_id: Uuid, _window, cx| {
                    let _ = root_retry_media.update(cx, |root, cx| {
                        root.dispatch_retry_failed_media(media_id, cx);
                    });
                }))
                .with_on_native_login(Arc::new(move |req: NativeLoginRequest, _window, cx| {
                    let _ = root_auth_native.update(cx, |root, cx| {
                        root.dispatch_native_login(req, cx);
                    });
                }))
                .with_on_auth_start(Arc::new(move |_window, cx| {
                    let _ = root_auth_start.update(cx, |root, cx| {
                        root.dispatch_start_auth(cx);
                    });
                }))
                .with_on_auth_cancel(Arc::new(move |_window, cx| {
                    let _ = root_auth_cancel.update(cx, |root, cx| {
                        root.dispatch_cancel_auth(cx);
                    });
                }))
                .with_on_workspace_select(Arc::new(move |ws_id: Uuid, _window, cx| {
                    let _ = root_ws_select.update(cx, |root, cx| {
                        root.dispatch_select_workspace(ws_id, cx);
                    });
                }))
                .with_on_open_item(Arc::new(move |item_id: Uuid, window, cx| {
                    let _ = root_dash_open.update(cx, |root, cx| {
                        root.open_item_detail(item_id, window, cx);
                    });
                }));
            view.set_loading(true, cx);
            view
        });

        let root_cat_item = cx.weak_entity();
        let root_cat_cat = cx.weak_entity();
        let root_cat_loc = cx.weak_entity();
        let root_cat_sup = cx.weak_entity();
        let root_cat_photo = cx.weak_entity();
        let root_cat_open = cx.weak_entity();
        let root_cat_tpl = cx.weak_entity();
        let catalog = cx.new(|cx| {
            CatalogView::new(CatalogData::default(), cx)
                .with_host_renders_modals(true)
                .with_toast_sink(make_toast_sink(root_cat_item.clone()))
                .with_on_page_size_change(make_page_size_handler(root_cat_item.clone()))
                .with_on_save_item(Arc::new(move |req, _window, cx| {
                    let _ = root_cat_item.update(cx, |root, cx| {
                        root.save_catalog_item(req, cx);
                    });
                }))
                .with_on_save_category(Arc::new(move |req, _window, cx| {
                    let _ = root_cat_cat.update(cx, |root, cx| {
                        root.save_catalog_category(req, cx);
                    });
                }))
                .with_on_save_location(Arc::new(move |req, _window, cx| {
                    let _ = root_cat_loc.update(cx, |root, cx| {
                        root.save_catalog_location(req, cx);
                    });
                }))
                .with_on_save_supplier(Arc::new(move |req, _window, cx| {
                    let _ = root_cat_sup.update(cx, |root, cx| {
                        root.save_catalog_supplier(req, cx);
                    });
                }))
                .with_on_pick_photo(Arc::new(move |_window, cx| {
                    let _ = root_cat_photo.update(cx, |root, cx| {
                        root.pick_local_photo_for(MediaPurpose::ItemPhoto, cx);
                    });
                }))
                .with_on_open_item(Arc::new(move |item_id, window, cx| {
                    let _ = root_cat_open.update(cx, |root, cx| {
                        root.open_item_detail(item_id, window, cx);
                    });
                }))
                .with_on_apply_template(Arc::new(move |profile, _window, cx| {
                    let _ = root_cat_tpl.update(cx, |root, cx| {
                        root.apply_starter_template(profile, cx);
                    });
                }))
        });

        let root_det_transfer = cx.weak_entity();
        let root_det_intake = cx.weak_entity();
        let root_det_quarantine = cx.weak_entity();
        let root_det_release = cx.weak_entity();
        let root_det_back = cx.weak_entity();
        let root_det_fetch = cx.weak_entity();
        let item_detail = cx.new(|cx| {
            ItemDetailView::new(None, cx)
                .with_host_renders_modals(true)
                .with_toast_sink(make_toast_sink(root_det_transfer.clone()))
                .with_on_page_size_change(make_page_size_handler(root_det_transfer.clone()))
                .with_on_transfer(Arc::new(move |req, _window, cx| {
                    let _ = root_det_transfer.update(cx, |root, cx| {
                        root.apply_transfer_out(req, cx);
                    });
                }))
                .with_on_batch_intake(Arc::new(move |req, _window, cx| {
                    let _ = root_det_intake.update(cx, |root, cx| {
                        root.apply_batch_intake(req, cx);
                    });
                }))
                .with_on_quarantine_batch(Arc::new(move |req, _window, cx| {
                    let _ = root_det_quarantine.update(cx, |root, cx| {
                        root.quarantine_batch(req, cx);
                    });
                }))
                .with_on_release_batch(Arc::new(move |req, _window, cx| {
                    let _ = root_det_release.update(cx, |root, cx| {
                        root.release_batch(req, cx);
                    });
                }))
                .with_on_back(Arc::new(move |window, cx| {
                    let _ = root_det_back.update(cx, |root, cx| {
                        let target = if root.item_detail_return_section == AppSection::ItemDetail {
                            AppSection::Dashboard
                        } else {
                            root.item_detail_return_section
                        };
                        let (role, perms, pending_review) = {
                            let dash = root.dashboard.read(cx).data();
                            (dash.role, dash.permissions, dash.effective_pending_review_count())
                        };
                        let safe_target = if target.is_accessible(role, perms, pending_review) {
                            target
                        } else {
                            AppSection::Dashboard
                        };
                        root.open_section(safe_target, window, cx);
                    });
                }))
                .with_on_fetch_photo(Arc::new(move |media_id, _window, cx| {
                    let _ = root_det_fetch.update(cx, |root, _cx| {
                        if let Some(worker) = &root.sync_worker {
                            worker.ensure_cached_media(media_id, MediaPurpose::ItemPhoto, None);
                        }
                    });
                }))
        });

        let root_cc_loc = cx.weak_entity();
        let root_cc_submit = cx.weak_entity();
        let root_cc_intake = cx.weak_entity();
        let cc_hid_bridge = Arc::new(Mutex::new(DesktopHardwareBridge::default()));
        let cycle_count = cx.new(|cx| {
            CycleCountView::new(CycleCountData::default(), cx)
                .with_host_renders_modals(true)
                .with_toast_sink(make_toast_sink(root_cc_loc.clone()))
                .with_on_page_size_change(make_page_size_handler(root_cc_loc.clone()))
                .with_on_select_location(Arc::new(move |loc_id, _window, cx| {
                    let _ = root_cc_loc.update(cx, |root, cx| {
                        root.reload_cycle_count(Some(loc_id), cx);
                    });
                }))
                .with_on_submit(Arc::new(move |req, _window, cx| {
                    let _ = root_cc_submit.update(cx, |root, cx| {
                        root.submit_cycle_count(req, cx);
                    });
                }))
                .with_on_batch_intake(Arc::new(move |req, _window, cx| {
                    let _ = root_cc_intake.update(cx, |root, cx| {
                        root.apply_batch_intake_from_cycle_count(req, cx);
                    });
                }))
                .with_on_hid_key(Arc::new(move |event: &KeyDownEvent| {
                    handle_hid_key_event(&cc_hid_bridge, event)
                }))
        });

        let root_inc_create = cx.weak_entity();
        let root_inc_resolve = cx.weak_entity();
        let root_inc_photo = cx.weak_entity();
        let incidents = cx.new(|cx| {
            IncidentsView::new(IncidentsData::default(), cx)
                .with_host_renders_modals(true)
                .with_toast_sink(make_toast_sink(root_inc_create.clone()))
                .with_on_page_size_change(make_page_size_handler(root_inc_create.clone()))
                .with_on_create(Arc::new(move |req, _window, cx| {
                    let _ = root_inc_create.update(cx, |root, cx| {
                        root.create_incident(req, cx);
                    });
                }))
                .with_on_resolve(Arc::new(move |req, _window, cx| {
                    let _ = root_inc_resolve.update(cx, |root, cx| {
                        root.resolve_incident(req, cx);
                    });
                }))
                .with_on_pick_photo(Arc::new(move |_window, cx| {
                    let _ = root_inc_photo.update(cx, |root, cx| {
                        root.pick_local_photo_for(MediaPurpose::IncidentPhoto, cx);
                    });
                }))
        });

        let root_rst_save = cx.weak_entity();
        let root_rst_send = cx.weak_entity();
        let root_rst_cancel = cx.weak_entity();
        let root_rst_recv = cx.weak_entity();
        let restock = cx.new(|cx| {
            RestockView::new(RestockData::default(), cx)
                .with_host_renders_modals(true)
                .with_toast_sink(make_toast_sink(root_rst_save.clone()))
                .with_on_page_size_change(make_page_size_handler(root_rst_save.clone()))
                .with_on_save_order(Arc::new(move |req, _window, cx| {
                    let _ = root_rst_save.update(cx, |root, cx| {
                        root.save_restock_order(req, cx);
                    });
                }))
                .with_on_send_order(Arc::new(move |req, _window, cx| {
                    let _ = root_rst_send.update(cx, |root, cx| {
                        root.send_restock_order(req, cx);
                    });
                }))
                .with_on_cancel_order(Arc::new(move |req, _window, cx| {
                    let _ = root_rst_cancel.update(cx, |root, cx| {
                        root.cancel_restock_order(req, cx);
                    });
                }))
                .with_on_open_receiving(Arc::new(move |order_id, window, cx| {
                    let _ = root_rst_recv.update(cx, |root, cx| {
                        root.open_receiving_order(order_id, window, cx);
                    });
                }))
        });

        let root_rcv_submit = cx.weak_entity();
        let root_rcv_restock = cx.weak_entity();
        let rcv_hid_bridge = Arc::new(Mutex::new(DesktopHardwareBridge::default()));
        let receiving = cx.new(|cx| {
            ReceivingView::new(ReceivingData::default(), cx)
                .with_toast_sink(make_toast_sink(root_rcv_submit.clone()))
                .with_on_page_size_change(make_page_size_handler(root_rcv_submit.clone()))
                .with_on_submit_receive(Arc::new(move |req, _window, cx| {
                    let _ = root_rcv_submit.update(cx, |root, cx| {
                        root.receive_restock_order(req, cx);
                    });
                }))
                .with_on_open_restock(Arc::new(move |window, cx| {
                    let _ = root_rcv_restock.update(cx, |root, cx| {
                        root.open_section(AppSection::Restock, window, cx);
                    });
                }))
                .with_on_hid_key(Arc::new(move |event: &KeyDownEvent| {
                    handle_hid_key_event(&rcv_hid_bridge, event)
                }))
        });

        let root_ana_refresh = cx.weak_entity();
        let analytics = cx.new(|cx| {
            AnalyticsView::new(AnalyticsData::default(), cx)
                .with_toast_sink(make_toast_sink(root_ana_refresh.clone()))
                .with_on_page_size_change(make_page_size_handler(root_ana_refresh.clone()))
                .with_on_refresh(Arc::new(move |window_days, _window, cx| {
                    let _ = root_ana_refresh.update(cx, |root, cx| {
                        root.request_online_analytics(window_days, cx);
                    });
                }))
        });

        let root_adm_members = cx.weak_entity();
        let root_adm_perms = cx.weak_entity();
        let root_adm_tokens = cx.weak_entity();
        let root_adm_create_tok = cx.weak_entity();
        let root_adm_revoke_tok = cx.weak_entity();
        let root_adm_save_rfid = cx.weak_entity();
        let root_adm_lookup_epc = cx.weak_entity();
        let workspace_admin = cx.new(|cx| {
            WorkspaceAdminView::new(WorkspaceAdminData::default(), cx)
                .with_host_renders_modals(true)
                .with_toast_sink(make_toast_sink(root_adm_members.clone()))
                .with_on_page_size_change(make_page_size_handler(root_adm_members.clone()))
                .with_on_load_members(Arc::new(move |_window, cx| {
                    let _ = root_adm_members.update(cx, |root, cx| {
                        if let Some(worker) = &root.sync_worker {
                            worker.load_workspace_members();
                        } else {
                            root.workspace_admin.update(cx, |v, cx| {
                                v.set_online_error(
                                    Some("Sin conexión con el servidor.".to_string()),
                                    cx,
                                );
                            });
                        }
                    });
                }))
                .with_on_update_member_perms(Arc::new(
                    move |req: UpdateMemberPermsRequest, _window, cx| {
                        let _ = root_adm_perms.update(cx, |root, _cx| {
                            if let Some(worker) = &root.sync_worker {
                                worker.update_member_permissions(
                                    req.user_id,
                                    req.permissions.inventory_read,
                                    req.permissions.inventory_use,
                                    req.permissions.inventory_manage,
                                    req.permissions.analytics_read,
                                    Some(req.expected_version),
                                );
                            }
                        });
                    },
                ))
                .with_on_load_tokens(Arc::new(move |_window, cx| {
                    let _ = root_adm_tokens.update(cx, |root, cx| {
                        if let Some(worker) = &root.sync_worker {
                            worker.load_integration_tokens();
                        } else {
                            root.workspace_admin.update(cx, |v, cx| {
                                v.set_online_error(
                                    Some("Sin conexión con el servidor.".to_string()),
                                    cx,
                                );
                            });
                        }
                    });
                }))
                .with_on_create_token(Arc::new(move |req: CreateTokenRequest, _window, cx| {
                    let _ = root_adm_create_tok.update(cx, |root, _cx| {
                        if let Some(worker) = &root.sync_worker {
                            worker.create_integration_token(req.name, req.scopes, None);
                        }
                    });
                }))
                .with_on_revoke_token(Arc::new(move |token_id, _window, cx| {
                    let _ = root_adm_revoke_tok.update(cx, |root, _cx| {
                        if let Some(worker) = &root.sync_worker {
                            worker.revoke_integration_token(token_id);
                        }
                    });
                }))
                .with_on_save_rfid_tag(Arc::new(move |req: SaveRfidTagRequest, _window, cx| {
                    let _ = root_adm_save_rfid.update(cx, |root, cx| {
                        root.save_rfid_tag(req, cx);
                    });
                }))
                .with_on_lookup_epc(Arc::new(move |epc: String, _window, cx| {
                    let _ = root_adm_lookup_epc.update(cx, |root, cx| {
                        if let Some(worker) = &root.sync_worker {
                            worker.lookup_rfid_by_epc(epc);
                        } else {
                            root.workspace_admin.update(cx, |v, cx| {
                                v.set_epc_lookup_result(
                                    Err("Sin conexión con el servidor.".to_string()),
                                    cx,
                                );
                            });
                        }
                    });
                }))
        });

        let dashboard_modal = dashboard.read(cx).batch_intake_modal().clone();
        let cycle_count_modal = cycle_count.read(cx).batch_intake_modal().clone();
        let mut dash_modal_was_open = false;
        let mut cc_modal_was_open = false;
        let mut cat_modal_was_open = false;
        let mut detail_modal_was_open = false;
        let mut inc_modal_was_open = false;
        let mut rst_modal_was_open = false;
        let mut adm_modal_was_open = false;
        let _view_subscriptions = vec![
            cx.observe(&dashboard_modal, move |root, modal, cx| {
                let is_open = modal.read(cx).is_open();
                if is_open != dash_modal_was_open {
                    dash_modal_was_open = is_open;
                    if matches!(root.active_section, AppSection::Dashboard | AppSection::Review) {
                        cx.notify();
                    }
                }
            }),
            cx.observe(&catalog, move |root, view, cx| {
                let is_open = view.read(cx).has_active_modal();
                if (is_open || cat_modal_was_open) && root.active_section == AppSection::Catalog {
                    cx.notify();
                }
                cat_modal_was_open = is_open;
            }),
            cx.observe(&item_detail, move |root, view, cx| {
                let is_open = view.read(cx).has_active_modal();
                if (is_open || detail_modal_was_open)
                    && root.active_section == AppSection::ItemDetail
                {
                    cx.notify();
                }
                detail_modal_was_open = is_open;
            }),
            cx.observe(&cycle_count_modal, move |root, modal, cx| {
                let is_open = modal.read(cx).is_open();
                if is_open != cc_modal_was_open {
                    cc_modal_was_open = is_open;
                    if root.active_section == AppSection::CycleCount {
                        cx.notify();
                    }
                }
            }),
            cx.observe(&incidents, move |root, view, cx| {
                let is_open = view.read(cx).has_active_modal();
                if (is_open || inc_modal_was_open) && root.active_section == AppSection::Incidents {
                    cx.notify();
                }
                inc_modal_was_open = is_open;
            }),
            cx.observe(&restock, move |root, view, cx| {
                let is_open = view.read(cx).has_active_modal();
                if (is_open || rst_modal_was_open) && root.active_section == AppSection::Restock {
                    cx.notify();
                }
                rst_modal_was_open = is_open;
            }),
            cx.observe(&workspace_admin, move |root, view, cx| {
                let is_open = view.read(cx).has_active_modal();
                if (is_open || adm_modal_was_open) && root.active_section == AppSection::Admin {
                    cx.notify();
                }
                adm_modal_was_open = is_open;
            }),
        ];

        let focus_handle = dashboard.focus_handle(cx);
        window.focus(&focus_handle, cx);

        Self {
            active_section: AppSection::Dashboard,
            item_detail_return_section: AppSection::Dashboard,
            sidebar_collapsed: false,
            active_item_id: None,
            pending_detail_refresh: None,
            table_page_size: DEFAULT_PAGE_SIZE,
            pending_table_page_size: None,
            dashboard,
            catalog,
            item_detail,
            cycle_count,
            incidents,
            restock,
            receiving,
            analytics,
            workspace_admin,
            service: None,
            pending_adjustments: VecDeque::new(),
            pending_dashboard_batches: VecDeque::new(),
            pending_cycle_count_batches: VecDeque::new(),
            init_task: None,
            page_size_task: None,
            worker_task: None,
            dashboard_batch_task: None,
            catalog_reload_task: None,
            catalog_mutation_task: None,
            detail_reload_task: None,
            detail_mutation_task: None,
            cycle_count_reload_task: None,
            cycle_count_mutation_task: None,
            incidents_task: None,
            restock_task: None,
            receiving_task: None,
            admin_task: None,
            photo_task: None,
            sync_worker: None,
            sync_events_task: None,
            toast_store: ToastStore::new(),
            toast_timers: HashMap::new(),
            _view_subscriptions,
            url_opener,
            photo_picker: default_photo_picker(),
        }
    }

    fn finish_initial_load(
        &mut self,
        result: StorageResult<(DesktopAppService, DashboardData, usize)>,
        cx: &mut Context<Self>,
    ) {
        self.init_task = None;
        match result {
            Ok((service, data, table_page_size)) => {
                let role = data.role;
                let perms = data.permissions;
                self.service = Some(service);
                self.dashboard.update(cx, |view, cx| {
                    view.replace_data(data, cx);
                    view.set_feedback(None, cx);
                });
                self.analytics.update(cx, |view, cx| {
                    view.set_shell_context(perms, false, cx);
                });
                self.workspace_admin.update(cx, |view, cx| {
                    view.set_shell_context(role, perms, false, cx);
                });
                self.apply_table_page_size(table_page_size, cx);
                if !self.pending_adjustments.is_empty() && self.worker_task.is_none() {
                    self.start_adjust_worker(cx);
                }
            }
            Err(err) => {
                let msg = format_storage_error(&err);
                self.dashboard.update(cx, |view, cx| {
                    view.set_fatal_error(Some(msg.into()), cx);
                });
            }
        }
        cx.notify();
    }

    fn finish_remote_load(
        &mut self,
        result: Result<RemoteBootstrapState, String>,
        cx: &mut Context<Self>,
    ) {
        self.init_task = None;
        match result {
            Ok(state) => {
                let role = state.data.role;
                let perms = state.data.permissions;
                self.service = Some(state.service);
                self.sync_worker = Some(state.worker);
                self.dashboard.update(cx, |view, cx| {
                    view.replace_data(state.data, cx);
                    view.set_feedback(None, cx);
                });
                self.analytics.update(cx, |view, cx| {
                    view.set_shell_context(perms, true, cx);
                });
                self.workspace_admin.update(cx, |view, cx| {
                    view.set_shell_context(role, perms, true, cx);
                });
                self.apply_table_page_size(state.table_page_size, cx);
                let event_rx = state.event_rx;
                self.sync_events_task = Some(cx.spawn(async move |this, cx| {
                    while let Ok(event) = event_rx.recv().await {
                        let updated = this.update(cx, |root, cx| {
                            root.handle_sync_event(event, cx);
                        });
                        if updated.is_err() {
                            break;
                        }
                    }
                }));
                if !self.pending_adjustments.is_empty() && self.worker_task.is_none() {
                    self.start_adjust_worker(cx);
                }
            }
            Err(msg) => {
                self.dashboard.update(cx, |view, cx| {
                    view.set_fatal_error(Some(msg.into()), cx);
                });
            }
        }
        cx.notify();
    }

    fn handle_sync_event(&mut self, event: SyncUiEvent, cx: &mut Context<Self>) {
        match event {
            SyncUiEvent::DashboardRefreshed(data) => {
                if self.pending_adjustments.is_empty()
                    && self.worker_task.is_none()
                    && self.dashboard_batch_task.is_none()
                    && self.pending_dashboard_batches.is_empty()
                    && self.cycle_count_mutation_task.is_none()
                    && self.pending_cycle_count_batches.is_empty()
                    && self.catalog_mutation_task.is_none()
                {
                    self.dashboard.update(cx, |view, cx| {
                        view.replace_data(*data, cx);
                    });
                    if self.active_section == AppSection::Catalog {
                        self.reload_catalog(cx);
                    } else if self.active_section == AppSection::ItemDetail
                        && self.detail_mutation_task.is_none()
                        && let Some(item_id) = self.active_item_id
                    {
                        self.reload_item_detail(item_id, cx);
                    } else if self.active_section == AppSection::CycleCount {
                        let loc = self.cycle_count.read(cx).data().selected_location_id;
                        self.reload_cycle_count_preserving_edits(loc, cx);
                    } else if self.active_section == AppSection::Incidents
                        && self.incidents_task.is_none()
                    {
                        self.reload_incidents(cx);
                    } else if self.active_section == AppSection::Restock
                        && self.restock_task.is_none()
                    {
                        self.reload_restock(cx);
                    } else if self.active_section == AppSection::Receiving
                        && self.receiving_task.is_none()
                    {
                        let sel = self.receiving.read(cx).data().selected_order_id;
                        self.reload_receiving(sel, false, cx);
                    } else if self.active_section == AppSection::Analytics {
                        let perms = self.dashboard.read(cx).data().permissions;
                        let online = self.sync_worker.is_some();
                        self.analytics.update(cx, |v, cx| {
                            v.set_shell_context(perms, online, cx);
                        });
                    } else if self.active_section == AppSection::Admin
                        && self.admin_task.is_none()
                    {
                        self.reload_workspace_admin(cx);
                    }
                }
            }
            SyncUiEvent::AuthRequired {
                message,
                native_login_enabled,
            } => {
                self.pending_detail_refresh = None;
                self.active_section = AppSection::Dashboard;
                self.dashboard.update(cx, |view, cx| {
                    view.set_native_login_enabled(native_login_enabled, cx);
                    view.show_auth_prompt(message.map(Into::into), cx);
                });
            }
            SyncUiEvent::OpenAuthUrl { authorize_url } => {
                (self.url_opener)(&authorize_url, cx);
            }
            SyncUiEvent::AuthWaitingBrowser => {
                self.pending_detail_refresh = None;
                self.active_section = AppSection::Dashboard;
                self.dashboard.update(cx, |view, cx| {
                    view.set_auth_waiting_browser(true, cx);
                });
            }
            SyncUiEvent::WorkspaceSelectionRequired { workspaces } => {
                self.pending_detail_refresh = None;
                self.active_section = AppSection::Dashboard;
                self.dashboard.update(cx, |view, cx| {
                    view.show_workspace_selector(workspaces, cx);
                });
            }
            SyncUiEvent::AuthCleared => {
                self.dashboard.update(cx, |view, cx| {
                    view.hide_auth_prompt(cx);
                });
            }
            SyncUiEvent::AuthError(msg) => {
                self.pending_detail_refresh = None;
                self.active_section = AppSection::Dashboard;
                self.dashboard.update(cx, |view, cx| {
                    view.set_auth_error(Some(msg.into()), cx);
                });
            }
            SyncUiEvent::SyncIssue(msg) => {
                self.dashboard.update(cx, |view, cx| {
                    view.set_feedback(Some(msg.into()), cx);
                });
            }
            SyncUiEvent::ActionFeedback(maybe_msg) => {
                self.dashboard.update(cx, |view, cx| {
                    view.clear_reconciling(cx);
                    view.set_feedback(maybe_msg.map(Into::into), cx);
                });
            }
            SyncUiEvent::MediaCached {
                media_id,
                local_path,
            } => {
                let path_str = local_path.to_string_lossy().into_owned();
                self.item_detail.update(cx, |view, cx| {
                    view.set_cached_photo_path(media_id, path_str, cx);
                });
            }
            SyncUiEvent::MediaCacheError { message, .. } => {
                self.dashboard.update(cx, |view, cx| {
                    view.set_feedback(Some(message.clone().into()), cx);
                });
                self.item_detail.update(cx, |view, cx| {
                    view.set_feedback(Some(message.into()), cx);
                });
            }
            SyncUiEvent::AnalyticsLoaded(payload) => {
                let kpis = WeeklyKpisVm {
                    currency: payload.kpis.currency,
                    days_of_inventory_on_hand: payload.kpis.days_of_inventory_on_hand,
                    category_a_stockout_pct: payload.kpis.category_a_stockout_pct,
                    dead_stock_count: payload.kpis.dead_stock_count,
                    dead_stock_value: payload.kpis.dead_stock_value,
                    gmroi: payload.kpis.gmroi,
                    cost_coverage_pct: payload.kpis.cost_coverage_pct,
                };
                let abc = AbcClassificationVm {
                    window_days: payload.abc.window_days,
                    currency: payload.abc.currency,
                    total_consumption_value: payload.abc.total_consumption_value,
                    total_skus: payload.abc.total_skus,
                    class_a_count: payload.abc.class_a_count,
                    class_b_count: payload.abc.class_b_count,
                    class_c_count: payload.abc.class_c_count,
                    items: payload
                        .abc
                        .items
                        .into_iter()
                        .map(|i| AbcSkuRowVm {
                            item_id: i.item_id,
                            name: i.name,
                            sku: i.sku,
                            category: i.category,
                            class: i.class,
                            total_outflow_qty: i.total_outflow_qty,
                            consumption_value: i.consumption_value,
                            value_share_pct: i.value_share_pct,
                            cumulative_share_pct: i.cumulative_share_pct,
                            current_qty: i.current_qty,
                            min_stock: i.min_stock,
                            is_stockout_or_low_stock: i.is_stockout_or_low_stock,
                        })
                        .collect(),
                };
                let recs = payload
                    .recommendations
                    .items
                    .into_iter()
                    .map(|r| ReplenishmentRecommendationVm {
                        item_id: r.item_id,
                        name: r.name,
                        sku: r.sku,
                        category: r.category,
                        daily_consumption: r.daily_consumption,
                        lead_time_days: r.lead_time_days,
                        safety_stock_days: r.safety_stock_days,
                        current_min_stock: r.current_min_stock,
                        recommended_min_stock: r.recommended_min_stock,
                        current_par_level: r.current_par_level,
                        current_qty: r.current_qty,
                        recommended_order_qty: r.recommended_order_qty,
                    })
                    .collect();
                self.analytics.update(cx, |view, cx| {
                    view.set_online_analytics(kpis, abc, recs, cx);
                });
            }
            SyncUiEvent::AnalyticsError(msg) => {
                self.analytics.update(cx, |view, cx| {
                    view.set_analytics_error(Some(msg), cx);
                });
            }
            SyncUiEvent::WorkspaceMembersLoaded(members) => {
                let vms = members
                    .into_iter()
                    .map(|m| WorkspaceMemberVm {
                        id: m.id,
                        user_id: m.user_id,
                        email: m.email,
                        full_name: m.full_name,
                        role: m.role,
                        permissions: m.permissions,
                        status: m.status,
                        version: m.version,
                    })
                    .collect();
                self.workspace_admin.update(cx, |view, cx| {
                    view.set_members(vms, cx);
                });
            }
            SyncUiEvent::IntegrationTokensLoaded(tokens) => {
                let vms = tokens
                    .into_iter()
                    .map(|t| IntegrationTokenVm {
                        id: t.id,
                        name: t.name,
                        token_prefix: t.token_prefix,
                        scopes: t.scopes,
                        status: t.status,
                        expires_at: t.expires_at,
                        last_used_at: t.last_used_at,
                    })
                    .collect();
                self.workspace_admin.update(cx, |view, cx| {
                    view.set_tokens(vms, cx);
                });
            }
            SyncUiEvent::IntegrationTokenCreated(tok) => {
                let vm = CreatedIntegrationTokenVm {
                    id: tok.id,
                    name: tok.name,
                    token_prefix: tok.token_prefix,
                    scopes: tok.scopes,
                    token: tok.token,
                };
                self.workspace_admin.update(cx, |view, cx| {
                    view.set_created_token(vm, cx);
                });
            }
            SyncUiEvent::WorkspaceAdminError(msg) => {
                self.workspace_admin.update(cx, |view, cx| {
                    view.set_online_error(Some(msg), cx);
                });
            }
            SyncUiEvent::RfidEpcLookupResult(res) => {
                let mapped = res.map(|tag| RfidTagVm {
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
                });
                self.workspace_admin.update(cx, |view, cx| {
                    view.set_epc_lookup_result(mapped, cx);
                });
            }
        }
        cx.notify();
    }

    fn dispatch_retry_conflict(&self, operation_id: Uuid, cx: &mut Context<Self>) {
        if let Some(worker) = &self.sync_worker {
            worker.retry_conflict(operation_id);
        } else {
            self.clear_offline_reconciling(
                "No hay conexión configurada para conciliar con el servidor.",
                cx,
            );
        }
    }

    fn dispatch_discard_conflict(&self, request: ConflictDiscardRequest, cx: &mut Context<Self>) {
        if let Some(worker) = &self.sync_worker {
            worker.discard_conflict(request.operation_id, request.cascade_dependents);
        } else {
            self.clear_offline_reconciling(
                "No hay conexión configurada para descartar con el servidor.",
                cx,
            );
        }
    }

    fn dispatch_retry_failed_media(&self, media_id: Uuid, cx: &mut Context<Self>) {
        if let Some(worker) = &self.sync_worker {
            worker.retry_failed_media(media_id);
        } else {
            self.clear_offline_reconciling(
                "No hay conexión configurada para reintentar subidas.",
                cx,
            );
        }
    }

    fn clear_offline_reconciling(&self, msg: &'static str, cx: &mut Context<Self>) {
        self.dashboard.update(cx, |view, cx| {
            view.clear_reconciling(cx);
            view.set_feedback(Some(msg.into()), cx);
        });
    }

    fn dispatch_native_login(&self, req: NativeLoginRequest, cx: &mut Context<Self>) {
        if let Some(worker) = &self.sync_worker {
            worker.login_with_credentials(req.identifier, req.password);
        } else {
            self.dashboard.update(cx, |view, cx| {
                view.set_auth_error(Some("Servicio de conexión no disponible.".into()), cx);
            });
        }
    }

    /// Triggers remote revocation (for native sessions) and local sign-out.
    pub fn dispatch_logout(&self, _cx: &mut Context<Self>) {
        if let Some(worker) = &self.sync_worker {
            worker.logout();
        }
    }

    fn dispatch_start_auth(&self, cx: &mut Context<Self>) {
        if let Some(worker) = &self.sync_worker {
            worker.start_authentik_login();
        } else {
            self.dashboard.update(cx, |view, cx| {
                view.set_auth_error(Some("Servicio de conexión no disponible.".into()), cx);
            });
        }
    }

    fn dispatch_cancel_auth(&self, _cx: &mut Context<Self>) {
        if let Some(worker) = &self.sync_worker {
            worker.cancel_authentik_login();
        }
    }

    fn dispatch_select_workspace(&self, workspace_id: Uuid, cx: &mut Context<Self>) {
        if let Some(worker) = &self.sync_worker {
            worker.select_workspace(workspace_id);
        } else {
            self.dashboard.update(cx, |view, cx| {
                view.set_auth_error(Some("Servicio de conexión no disponible.".into()), cx);
            });
        }
    }

    fn reload_catalog(&mut self, cx: &mut Context<Self>) {
        let Some(service) = self.service.clone() else {
            return;
        };
        self.catalog_reload_task = Some(cx.spawn(async move |this, cx| {
            let outcome = cx
                .background_spawn(async move { service.load_catalog_data() })
                .await;
            let _ = this.update(cx, |root, cx| {
                root.catalog_reload_task = None;
                match outcome {
                    Ok(data) => {
                        root.catalog.update(cx, |view, cx| {
                            view.replace_data(data, cx);
                        });
                    }
                    Err(err) => {
                        let msg = format_storage_error(&err);
                        root.catalog.update(cx, |view, cx| {
                            view.set_feedback(Some(msg.into()), cx);
                        });
                    }
                }
                cx.notify();
            });
        }));
    }

    fn reload_item_detail(&mut self, item_id: Uuid, cx: &mut Context<Self>) {
        if self.worker_task.is_some()
            || self.dashboard_batch_task.is_some()
            || !self.pending_adjustments.is_empty()
            || !self.pending_dashboard_batches.is_empty()
        {
            self.pending_detail_refresh = Some(item_id);
            return;
        }
        let Some(service) = self.service.clone() else {
            return;
        };
        let date = local_civil_date();
        self.detail_reload_task = Some(cx.spawn(async move |this, cx| {
            let outcome = cx
                .background_spawn(async move { service.load_item_detail_data(item_id, date) })
                .await;
            let _ = this.update(cx, |root, cx| {
                root.detail_reload_task = None;
                match outcome {
                    Ok(detail) => {
                        let uncached_media_id = if detail.photo_local_path.is_none() {
                            detail.item.photo_media_id
                        } else {
                            None
                        };
                        root.item_detail.update(cx, |view, cx| {
                            view.replace_data(detail, cx);
                        });
                        if let Some(media_id) = uncached_media_id
                            && let Some(worker) = &root.sync_worker
                        {
                            worker.ensure_cached_media(media_id, MediaPurpose::ItemPhoto, None);
                        }
                    }
                    Err(err) => {
                        let msg = format_storage_error(&err);
                        root.item_detail.update(cx, |view, cx| {
                            view.set_feedback(Some(msg.into()), cx);
                        });
                    }
                }
                cx.notify();
            });
        }));
    }

    fn pick_local_photo_for(&mut self, purpose: MediaPurpose, cx: &mut Context<Self>) {
        let Some(service) = self.service.clone() else {
            return;
        };
        let pick_task = (self.photo_picker)(cx);
        self.photo_task = Some(cx.spawn(async move |this, cx| {
            let picked = match pick_task.await {
                Ok(Some(path)) => path,
                Ok(None) => {
                    let _ = this.update(cx, |root, _cx| {
                        root.photo_task = None;
                    });
                    return;
                }
                Err(err) => {
                    let _ = this.update(cx, |root, cx| {
                        root.photo_task = None;
                        match purpose {
                            MediaPurpose::IncidentPhoto => {
                                root.incidents.update(cx, |view, cx| {
                                    view.set_feedback(Some(err.into()), cx);
                                });
                            }
                            _ => {
                                root.catalog.update(cx, |view, cx| {
                                    view.set_feedback(Some(err.into()), cx);
                                });
                            }
                        }
                    });
                    return;
                }
            };
            let label = picked
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "foto".to_string());
            let outcome = cx
                .background_spawn(async move { service.register_local_photo(&picked, purpose) })
                .await;
            let _ = this.update(cx, |root, cx| {
                root.photo_task = None;
                match outcome {
                    Ok(media_id) => match purpose {
                        MediaPurpose::IncidentPhoto => {
                            root.incidents.update(cx, |view, cx| {
                                view.set_attached_photo(media_id, label, cx);
                            });
                        }
                        _ => {
                            root.catalog.update(cx, |view, cx| {
                                view.set_attached_photo(media_id, label, cx);
                            });
                        }
                    },
                    Err(err) => {
                        let msg = format_storage_error(&err);
                        match purpose {
                            MediaPurpose::IncidentPhoto => {
                                root.incidents.update(cx, |view, cx| {
                                    view.set_feedback(Some(msg.into()), cx);
                                });
                            }
                            _ => {
                                root.catalog.update(cx, |view, cx| {
                                    view.set_feedback(Some(msg.into()), cx);
                                });
                            }
                        }
                    }
                }
                cx.notify();
            });
        }));
    }

    fn reload_cycle_count(&mut self, location_id: Option<Uuid>, cx: &mut Context<Self>) {
        self.reload_cycle_count_inner(location_id, false, cx);
    }

    fn reload_cycle_count_preserving_edits(
        &mut self,
        location_id: Option<Uuid>,
        cx: &mut Context<Self>,
    ) {
        self.reload_cycle_count_inner(location_id, true, cx);
    }

    fn reload_cycle_count_inner(
        &mut self,
        location_id: Option<Uuid>,
        preserve_edits: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(service) = self.service.clone() else {
            return;
        };
        self.cycle_count_reload_task = Some(cx.spawn(async move |this, cx| {
            let outcome = cx
                .background_spawn(async move { service.load_cycle_count_data(location_id) })
                .await;
            let _ = this.update(cx, |root, cx| {
                root.cycle_count_reload_task = None;
                match outcome {
                    Ok(data) => {
                        root.cycle_count.update(cx, |view, cx| {
                            if preserve_edits {
                                view.merge_remote_refresh(data, cx);
                            } else {
                                view.replace_data(data, cx);
                            }
                        });
                    }
                    Err(err) => {
                        let msg = format_storage_error(&err);
                        root.cycle_count.update(cx, |view, cx| {
                            view.set_feedback(Some(msg.into()), cx);
                        });
                    }
                }
                cx.notify();
            });
        }));
    }

    fn submit_cycle_count(&mut self, req: SubmitCycleCountRequest, cx: &mut Context<Self>) {
        if self.cycle_count_mutation_task.is_some() || !self.pending_cycle_count_batches.is_empty() {
            self.cycle_count.update(cx, |view, cx| {
                view.set_feedback(
                    Some("Hay una operación de conteo en curso. Espera un momento.".into()),
                    cx,
                );
            });
            return;
        }
        let Some(service) = self.service.clone() else {
            return;
        };
        let date = local_civil_date();
        self.cycle_count_mutation_task = Some(cx.spawn(async move |this, cx| {
            let outcome = cx
                .background_spawn(async move { service.submit_cycle_count(req, date) })
                .await;
            let _ = this.update(cx, |root, cx| {
                root.cycle_count_mutation_task = None;
                match outcome {
                    Ok((cc, dashboard)) => {
                        root.cycle_count.update(cx, |view, cx| {
                            view.replace_data(cc, cx);
                            view.set_feedback(Some("Conteo rápido confirmado localmente.".into()), cx);
                        });
                        root.dashboard.update(cx, |view, cx| {
                            view.replace_data(dashboard, cx);
                        });
                        if let Some(worker) = &root.sync_worker {
                            worker.trigger_sync();
                        }
                    }
                    Err(err) => {
                        let msg = format_storage_error(&err);
                        root.cycle_count.update(cx, |view, cx| {
                            view.set_feedback(Some(msg.into()), cx);
                        });
                    }
                }
                cx.notify();
            });
        }));
    }

    fn reload_incidents(&mut self, cx: &mut Context<Self>) {
        let Some(service) = self.service.clone() else {
            return;
        };
        self.incidents_task = Some(cx.spawn(async move |this, cx| {
            let outcome = cx
                .background_spawn(async move { service.load_incidents_data() })
                .await;
            let _ = this.update(cx, |root, cx| {
                root.incidents_task = None;
                match outcome {
                    Ok(data) => {
                        root.incidents.update(cx, |view, cx| {
                            view.replace_data(data, cx);
                        });
                    }
                    Err(err) => {
                        let msg = format_storage_error(&err);
                        root.incidents.update(cx, |view, cx| {
                            view.set_feedback(Some(msg.into()), cx);
                        });
                    }
                }
                cx.notify();
            });
        }));
    }

    fn create_incident(&mut self, req: CreateIncidentRequest, cx: &mut Context<Self>) {
        self.run_incidents_mutation(
            move |service, date| service.create_incident(req, date),
            "Incidencia registrada localmente.",
            cx,
        );
    }

    fn resolve_incident(&mut self, req: ResolveIncidentRequest, cx: &mut Context<Self>) {
        self.run_incidents_mutation(
            move |service, date| service.resolve_incident(req, date),
            "Incidencia actualizada.",
            cx,
        );
    }

    fn run_incidents_mutation<F>(
        &mut self,
        work: F,
        success_msg: &'static str,
        cx: &mut Context<Self>,
    ) where
        F: FnOnce(&DesktopAppService, chrono::NaiveDate) -> StorageResult<(IncidentsData, DashboardData)>
            + Send
            + 'static,
    {
        let Some(service) = self.service.clone() else {
            return;
        };
        let date = local_civil_date();
        self.incidents_task = Some(cx.spawn(async move |this, cx| {
            let outcome = cx
                .background_spawn(async move { work(&service, date) })
                .await;
            let _ = this.update(cx, |root, cx| {
                root.incidents_task = None;
                match outcome {
                    Ok((incidents, dashboard)) => {
                        root.incidents.update(cx, |view, cx| {
                            view.confirm_submission();
                            view.replace_data(incidents, cx);
                            view.set_feedback(Some(success_msg.into()), cx);
                        });
                        root.dashboard.update(cx, |view, cx| {
                            view.replace_data(dashboard, cx);
                        });
                        if let Some(worker) = &root.sync_worker {
                            worker.trigger_sync();
                        }
                    }
                    Err(err) => {
                        let msg = format_storage_error(&err);
                        root.incidents.update(cx, |view, cx| {
                            view.restore_failed_submission(msg.clone().into(), cx);
                        });
                        if root.active_section != AppSection::Incidents {
                            root.push_toast(ToastTone::Error, msg, cx);
                        }
                    }
                }
                cx.notify();
            });
        }));
    }

    fn reload_restock(&mut self, cx: &mut Context<Self>) {
        self.run_restock_op(|service| service.load_restock_data(), None, cx);
    }

    fn apply_table_page_size(&mut self, size: usize, cx: &mut Context<Self>) {
        self.table_page_size = size;
        self.dashboard.update(cx, |v, cx| v.set_page_size(size, cx));
        self.catalog.update(cx, |v, cx| v.set_page_size(size, cx));
        self.item_detail
            .update(cx, |v, cx| v.set_page_size(size, cx));
        self.cycle_count
            .update(cx, |v, cx| v.set_page_size(size, cx));
        self.incidents.update(cx, |v, cx| v.set_page_size(size, cx));
        self.restock.update(cx, |v, cx| v.set_page_size(size, cx));
        self.receiving.update(cx, |v, cx| v.set_page_size(size, cx));
        self.analytics.update(cx, |v, cx| v.set_page_size(size, cx));
        self.workspace_admin
            .update(cx, |v, cx| v.set_page_size(size, cx));
    }

    fn persist_table_page_size(&mut self, size: usize, cx: &mut Context<Self>) {
        self.apply_table_page_size(size, cx);
        if self.page_size_task.is_some() {
            self.pending_table_page_size = Some(size);
            return;
        }
        let Some(service) = self.service.clone() else {
            return;
        };
        self.page_size_task = Some(cx.spawn(async move |this, cx| {
            let outcome = cx
                .background_spawn(async move { service.save_table_page_size(size) })
                .await;
            let _ = this.update(cx, |root, cx| {
                root.page_size_task = None;
                if let Some(next_size) = root.pending_table_page_size.take() {
                    root.persist_table_page_size(next_size, cx);
                } else if let Ok(saved) = outcome
                    && saved != root.table_page_size
                {
                    root.apply_table_page_size(saved, cx);
                }
            });
        }));
    }

    fn save_restock_order(&mut self, req: SaveRestockOrderRequest, cx: &mut Context<Self>) {
        self.run_restock_op(
            move |service| service.save_restock_order(req),
            Some("Borrador de reposición guardado localmente."),
            cx,
        );
    }

    fn send_restock_order(&mut self, req: SendRestockOrderRequest, cx: &mut Context<Self>) {
        self.run_restock_op(
            move |service| service.send_restock_order(req),
            Some("Orden marcada como enviada y lista para recepción."),
            cx,
        );
    }

    fn cancel_restock_order(&mut self, req: CancelRestockOrderRequest, cx: &mut Context<Self>) {
        self.run_restock_op(
            move |service| service.cancel_restock_order(req),
            Some("Orden de reposición cancelada."),
            cx,
        );
    }

    fn run_restock_op<F>(
        &mut self,
        work: F,
        success_msg: Option<&'static str>,
        cx: &mut Context<Self>,
    ) where
        F: FnOnce(&DesktopAppService) -> StorageResult<RestockData> + Send + 'static,
    {
        let Some(service) = self.service.clone() else {
            return;
        };
        self.restock_task = Some(cx.spawn(async move |this, cx| {
            let outcome = cx.background_spawn(async move { work(&service) }).await;
            let _ = this.update(cx, |root, cx| {
                root.restock_task = None;
                match outcome {
                    Ok(data) => {
                        root.restock.update(cx, |view, cx| {
                            view.replace_data(data, cx);
                            if success_msg.is_some() {
                                view.confirm_composer_saved(cx);
                            }
                            if let Some(msg) = success_msg {
                                view.set_feedback(Some(msg.into()), cx);
                            }
                        });
                        if success_msg.is_some()
                            && let Some(worker) = &root.sync_worker
                        {
                            worker.trigger_sync();
                        }
                    }
                    Err(err) => {
                        let msg = format_storage_error(&err);
                        root.restock.update(cx, |view, cx| {
                            view.set_feedback(Some(msg.into()), cx);
                        });
                    }
                }
                cx.notify();
            });
        }));
    }

    fn reload_receiving(
        &mut self,
        selected_order_id: Option<Uuid>,
        open_detail: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(service) = self.service.clone() else {
            return;
        };
        self.receiving_task = Some(cx.spawn(async move |this, cx| {
            let outcome = cx
                .background_spawn(async move { service.load_receiving_data(selected_order_id) })
                .await;
            let _ = this.update(cx, |root, cx| {
                root.receiving_task = None;
                match outcome {
                    Ok(data) => {
                        root.receiving.update(cx, |view, cx| {
                            view.replace_data(data, cx);
                            if open_detail && let Some(order_id) = selected_order_id {
                                view.open_order_detail(order_id, cx);
                            }
                        });
                    }
                    Err(err) => {
                        let msg = format_storage_error(&err);
                        root.receiving.update(cx, |view, cx| {
                            view.set_feedback(Some(msg.into()), cx);
                        });
                    }
                }
                cx.notify();
            });
        }));
    }

    fn receive_restock_order(&mut self, req: ReceiveOrderRequest, cx: &mut Context<Self>) {
        let Some(service) = self.service.clone() else {
            return;
        };
        let date = local_civil_date();
        self.receiving_task = Some(cx.spawn(async move |this, cx| {
            let outcome = cx
                .background_spawn(async move { service.receive_restock_order(req, date) })
                .await;
            let _ = this.update(cx, |root, cx| {
                root.receiving_task = None;
                match outcome {
                    Ok((receiving, restock, dashboard)) => {
                        root.receiving.update(cx, |view, cx| {
                            view.replace_data(receiving, cx);
                            view.set_feedback(
                                Some("Recepción confirmada localmente y stock actualizado.".into()),
                                cx,
                            );
                        });
                        root.restock.update(cx, |view, cx| {
                            view.replace_data(restock, cx);
                        });
                        root.dashboard.update(cx, |view, cx| {
                            view.replace_data(dashboard, cx);
                        });
                        if let Some(worker) = &root.sync_worker {
                            worker.trigger_sync();
                        }
                    }
                    Err(err) => {
                        let msg = format_storage_error(&err);
                        root.receiving.update(cx, |view, cx| {
                            view.set_feedback(Some(msg.into()), cx);
                        });
                    }
                }
                cx.notify();
            });
        }));
    }

    fn request_online_analytics(&mut self, window_days: u32, cx: &mut Context<Self>) {
        if let Some(worker) = &self.sync_worker {
            worker.load_analytics(Some(window_days));
        } else {
            self.analytics.update(cx, |view, cx| {
                view.set_analytics_error(
                    Some("Sin conexión: la analítica requiere conexión con el servidor.".to_string()),
                    cx,
                );
            });
        }
    }

    fn apply_starter_template(
        &mut self,
        profile: StarterTemplateProfileVm,
        cx: &mut Context<Self>,
    ) {
        let Some(service) = self.service.clone() else {
            return;
        };
        let label = profile.label_es();
        let date = local_civil_date();
        self.catalog_reload_task = None;
        self.catalog_mutation_task = Some(cx.spawn(async move |this, cx| {
            let outcome = cx
                .background_spawn(async move { service.apply_starter_template(profile, date) })
                .await;
            let _ = this.update(cx, |root, cx| {
                root.catalog_mutation_task = None;
                match outcome {
                    Ok((cat_data, dash_data)) => {
                        root.dashboard.update(cx, |v, cx| v.replace_data(dash_data, cx));
                        root.catalog.update(cx, |v, cx| {
                            v.replace_data(cat_data, cx);
                            v.set_feedback(
                                Some(
                                    format!(
                                        "Plantilla «{label}» encolada; se aplicará al sincronizar con el servidor."
                                    )
                                    .into(),
                                ),
                                cx,
                            );
                        });
                        if let Some(worker) = &root.sync_worker {
                            worker.trigger_sync();
                        }
                    }
                    Err(err) => {
                        let msg = format_storage_error(&err);
                        root.catalog.update(cx, |v, cx| {
                            v.set_feedback(Some(msg.into()), cx);
                        });
                    }
                }
                cx.notify();
            });
        }));
    }

    fn reload_workspace_admin(&mut self, cx: &mut Context<Self>) {
        let Some(service) = self.service.clone() else {
            return;
        };
        let is_online = self.sync_worker.is_some();
        self.admin_task = Some(cx.spawn(async move |this, cx| {
            let outcome = cx
                .background_spawn(async move { service.load_workspace_admin_data(is_online) })
                .await;
            let _ = this.update(cx, |root, cx| {
                root.admin_task = None;
                match outcome {
                    Ok(data) => {
                        root.workspace_admin.update(cx, |v, cx| {
                            v.replace_local_data(data, cx);
                        });
                    }
                    Err(err) => {
                        let msg = format_storage_error(&err);
                        root.workspace_admin.update(cx, |v, cx| {
                            v.set_feedback(Some(msg.into()), cx);
                        });
                    }
                }
                cx.notify();
            });
        }));
    }

    fn save_rfid_tag(&mut self, req: SaveRfidTagRequest, cx: &mut Context<Self>) {
        let Some(service) = self.service.clone() else {
            return;
        };
        let is_online = self.sync_worker.is_some();
        self.admin_task = Some(cx.spawn(async move |this, cx| {
            let outcome = cx
                .background_spawn(async move { service.save_rfid_tag(req, is_online) })
                .await;
            let _ = this.update(cx, |root, cx| {
                root.admin_task = None;
                match outcome {
                    Ok(data) => {
                        root.workspace_admin.update(cx, |v, cx| {
                            v.replace_local_data(data, cx);
                            v.set_feedback(
                                Some("Etiqueta RFID guardada localmente.".into()),
                                cx,
                            );
                        });
                        if let Some(worker) = &root.sync_worker {
                            worker.trigger_sync();
                        }
                    }
                    Err(err) => {
                        let msg = format_storage_error(&err);
                        root.workspace_admin.update(cx, |v, cx| {
                            v.set_feedback(Some(msg.into()), cx);
                        });
                    }
                }
                cx.notify();
            });
        }));
    }

    fn save_catalog_item(&mut self, req: CatalogSaveItemRequest, cx: &mut Context<Self>) {
        self.run_catalog_mutation(
            move |service, date| service.save_catalog_item(req, date),
            "Artículo guardado localmente.",
            cx,
        );
    }

    fn save_catalog_category(&mut self, req: CatalogSaveCategoryRequest, cx: &mut Context<Self>) {
        self.run_catalog_mutation(
            move |service, date| service.save_catalog_category(req, date),
            "Categoría guardada localmente.",
            cx,
        );
    }

    fn save_catalog_location(&mut self, req: CatalogSaveLocationRequest, cx: &mut Context<Self>) {
        self.run_catalog_mutation(
            move |service, date| service.save_catalog_location(req, date),
            "Ubicación guardada localmente.",
            cx,
        );
    }

    fn save_catalog_supplier(&mut self, req: CatalogSaveSupplierRequest, cx: &mut Context<Self>) {
        self.run_catalog_mutation(
            move |service, date| service.save_catalog_supplier(req, date),
            "Proveedor guardado localmente.",
            cx,
        );
    }

    fn run_catalog_mutation<F>(
        &mut self,
        work: F,
        success_msg: &'static str,
        cx: &mut Context<Self>,
    ) where
        F: FnOnce(&DesktopAppService, chrono::NaiveDate) -> StorageResult<(Uuid, CatalogData, DashboardData)>
            + Send
            + 'static,
    {
        let Some(service) = self.service.clone() else {
            return;
        };
        let date = local_civil_date();
        // Drop any in-flight catalog reload so stale data cannot overwrite this mutation's result.
        self.catalog_reload_task = None;
        self.catalog_mutation_task = Some(cx.spawn(async move |this, cx| {
            let outcome = cx
                .background_spawn(async move { work(&service, date) })
                .await;
            let _ = this.update(cx, |root, cx| {
                root.catalog_mutation_task = None;
                match outcome {
                    Ok((_id, catalog, dashboard)) => {
                        root.catalog.update(cx, |view, cx| {
                            view.confirm_submission();
                            view.replace_data(catalog, cx);
                            view.set_feedback(Some(success_msg.into()), cx);
                        });
                        root.dashboard.update(cx, |view, cx| {
                            view.replace_data(dashboard, cx);
                        });
                        if let Some(worker) = &root.sync_worker {
                            worker.trigger_sync();
                        }
                    }
                    Err(err) => {
                        let msg = format_storage_error(&err);
                        root.catalog.update(cx, |view, cx| {
                            view.restore_failed_submission(msg.clone().into(), cx);
                        });
                        if root.active_section != AppSection::Catalog {
                            root.push_toast(ToastTone::Error, msg, cx);
                        }
                    }
                }
                cx.notify();
            });
        }));
    }

    fn apply_transfer_out(&mut self, req: TransferOutRequest, cx: &mut Context<Self>) {
        self.run_detail_mutation(
            move |service, date| service.apply_transfer_out(req, date),
            "Traslado registrado localmente.",
            cx,
        );
    }

    fn apply_batch_intake_from_dashboard(
        &mut self,
        req: BatchIntakeRequest,
        cx: &mut Context<Self>,
    ) {
        self.pending_dashboard_batches.push_back(req);
        if self.dashboard_batch_task.is_none() && self.service.is_some() {
            self.start_dashboard_batch_worker(cx);
        }
    }

    fn start_dashboard_batch_worker(&mut self, cx: &mut Context<Self>) {
        self.dashboard_batch_task = Some(cx.spawn(async move |this, cx| {
            loop {
                let next_job = this
                    .update(cx, |root, _cx| {
                        let service = root.service.clone()?;
                        let req = root.pending_dashboard_batches.pop_front()?;
                        Some((service, req))
                    })
                    .ok()
                    .flatten();

                let Some((service, req)) = next_job else {
                    let _ = this.update(cx, |root, cx| {
                        root.dashboard_batch_task = None;
                        root.flush_pending_detail_refresh(cx);
                        cx.notify();
                    });
                    break;
                };

                let date = local_civil_date();
                let outcome = cx
                    .background_spawn(async move {
                        service.apply_batch_intake_for_dashboard(req, date)
                    })
                    .await;

                let updated = this.update(cx, |root, cx| {
                    let queue_drained = root.pending_dashboard_batches.is_empty();
                    match outcome {
                        Ok(dashboard) => {
                            root.dashboard.update(cx, |view, cx| {
                                view.confirm_batch_intake_submission(cx);
                                if queue_drained {
                                    view.replace_data(dashboard, cx);
                                    view.set_feedback(
                                        Some("Ingreso de lote registrado localmente.".into()),
                                        cx,
                                    );
                                }
                            });
                            if queue_drained && let Some(worker) = &root.sync_worker {
                                worker.trigger_sync();
                            }
                        }
                        Err(err) => {
                            let msg = format_storage_error(&err);
                            root.dashboard.update(cx, |view, cx| {
                                view.restore_failed_batch_intake(msg.clone().into(), cx);
                            });
                            if !matches!(
                                root.active_section,
                                AppSection::Dashboard | AppSection::Review
                            ) {
                                root.push_toast(ToastTone::Error, msg, cx);
                            }
                        }
                    }
                    cx.notify();
                });

                if updated.is_err() {
                    break;
                }
            }
        }));
    }

    fn apply_batch_intake_from_cycle_count(
        &mut self,
        req: BatchIntakeRequest,
        cx: &mut Context<Self>,
    ) {
        self.pending_cycle_count_batches.push_back(req);
        if self.cycle_count_mutation_task.is_none() && self.service.is_some() {
            self.start_cycle_count_batch_worker(cx);
        }
    }

    fn start_cycle_count_batch_worker(&mut self, cx: &mut Context<Self>) {
        self.cycle_count_mutation_task = Some(cx.spawn(async move |this, cx| {
            loop {
                let next_job = this
                    .update(cx, |root, cx| {
                        let service = root.service.clone()?;
                        let req = root.pending_cycle_count_batches.pop_front()?;
                        let selected_loc = root.cycle_count.read(cx).data().selected_location_id;
                        Some((service, req, selected_loc))
                    })
                    .ok()
                    .flatten();

                let Some((service, req, selected_loc)) = next_job else {
                    let _ = this.update(cx, |root, cx| {
                        root.cycle_count_mutation_task = None;
                        cx.notify();
                    });
                    break;
                };

                let date = local_civil_date();
                let intake_item_id = req.item_id;
                let intake_location_id = req.location_id;
                let outcome = cx
                    .background_spawn(async move {
                        service.apply_batch_intake_for_cycle_count(req, selected_loc, date)
                    })
                    .await;

                let updated = this.update(cx, |root, cx| {
                    let queue_drained = root.pending_cycle_count_batches.is_empty();
                    match outcome {
                        Ok((cc, dashboard)) => {
                            root.cycle_count.update(cx, |view, cx| {
                                view.confirm_batch_intake_submission(cx);
                                view.merge_after_batch_intake(
                                    cc,
                                    intake_item_id,
                                    intake_location_id,
                                    cx,
                                );
                                if queue_drained {
                                    view.set_feedback(
                                        Some("Ingreso de lote registrado localmente.".into()),
                                        cx,
                                    );
                                }
                            });
                            if queue_drained {
                                root.dashboard.update(cx, |view, cx| {
                                    view.replace_data(dashboard, cx);
                                });
                                if let Some(worker) = &root.sync_worker {
                                    worker.trigger_sync();
                                }
                            }
                        }
                        Err(err) => {
                            let msg = format_storage_error(&err);
                            root.cycle_count.update(cx, |view, cx| {
                                view.restore_failed_batch_intake(msg.clone().into(), cx);
                            });
                            if root.active_section != AppSection::CycleCount {
                                root.push_toast(ToastTone::Error, msg, cx);
                            }
                        }
                    }
                    cx.notify();
                });

                if updated.is_err() {
                    break;
                }
            }
        }));
    }

    fn flush_pending_detail_refresh(&mut self, cx: &mut Context<Self>) {
        if self.worker_task.is_some()
            || !self.pending_adjustments.is_empty()
            || self.dashboard_batch_task.is_some()
            || !self.pending_dashboard_batches.is_empty()
            || self.detail_mutation_task.is_some()
        {
            return;
        }
        let Some(item_id) = self.pending_detail_refresh.take() else {
            return;
        };
        if self.active_section == AppSection::ItemDetail && self.active_item_id == Some(item_id) {
            self.reload_item_detail(item_id, cx);
        }
    }

    fn apply_batch_intake(&mut self, req: BatchIntakeRequest, cx: &mut Context<Self>) {
        self.run_detail_mutation(
            move |service, date| service.apply_batch_intake(req, date),
            "Ingreso de lote registrado localmente.",
            cx,
        );
    }

    fn quarantine_batch(&mut self, req: QuarantineBatchRequest, cx: &mut Context<Self>) {
        self.run_detail_mutation(
            move |service, date| service.quarantine_batch(req, date),
            "Lote puesto en cuarentena.",
            cx,
        );
    }

    fn release_batch(&mut self, req: ReleaseBatchRequest, cx: &mut Context<Self>) {
        self.run_detail_mutation(
            move |service, date| service.release_batch(req, date),
            "Lote liberado a activo.",
            cx,
        );
    }

    fn run_detail_mutation<F>(
        &mut self,
        work: F,
        success_msg: &'static str,
        cx: &mut Context<Self>,
    ) where
        F: FnOnce(&DesktopAppService, chrono::NaiveDate) -> StorageResult<(ItemDetailData, DashboardData)>
            + Send
            + 'static,
    {
        let Some(service) = self.service.clone() else {
            return;
        };
        let date = local_civil_date();
        self.detail_mutation_task = Some(cx.spawn(async move |this, cx| {
            let outcome = cx
                .background_spawn(async move { work(&service, date) })
                .await;
            let _ = this.update(cx, |root, cx| {
                root.detail_mutation_task = None;
                match outcome {
                    Ok((detail, dashboard)) => {
                        root.item_detail.update(cx, |view, cx| {
                            view.confirm_submission();
                            view.replace_data(detail, cx);
                            view.set_feedback(Some(success_msg.into()), cx);
                        });
                        root.dashboard.update(cx, |view, cx| {
                            view.replace_data(dashboard, cx);
                        });
                        if let Some(worker) = &root.sync_worker {
                            worker.trigger_sync();
                        }
                    }
                    Err(err) => {
                        let msg = format_storage_error(&err);
                        root.item_detail.update(cx, |view, cx| {
                            view.restore_failed_submission(msg.clone().into(), cx);
                        });
                        if root.active_section != AppSection::ItemDetail {
                            root.push_toast(ToastTone::Error, msg, cx);
                        }
                    }
                }
                cx.notify();
            });
        }));
    }

    fn enqueue_adjust(&mut self, req: QuickAdjustRequest, cx: &mut Context<Self>) {
        self.pending_adjustments.push_back(req);
        if self.worker_task.is_none() && self.service.is_some() {
            self.start_adjust_worker(cx);
        }
    }

    fn start_adjust_worker(&mut self, cx: &mut Context<Self>) {
        self.worker_task = Some(cx.spawn(async move |this, cx| {
            loop {
                let next_job = this
                    .update(cx, |root, _cx| {
                        let service = root.service.clone()?;
                        let req = root.pending_adjustments.pop_front()?;
                        Some((service, req))
                    })
                    .ok()
                    .flatten();

                let Some((service, req)) = next_job else {
                    let _ = this.update(cx, |root, cx| {
                        root.worker_task = None;
                        if root.pending_detail_refresh.is_none()
                            && root.active_section == AppSection::ItemDetail
                        {
                            root.pending_detail_refresh = root.active_item_id;
                        }
                        root.flush_pending_detail_refresh(cx);
                        cx.notify();
                    });
                    break;
                };

                let date = local_civil_date();
                let outcome = cx
                    .background_spawn(async move {
                        match service.apply_quick_adjust(req, date) {
                            Ok(data) => Ok(data),
                            Err(err) => {
                                let reloaded = service.load_dashboard(date).ok();
                                Err((err, reloaded))
                            }
                        }
                    })
                    .await;

                let updated = this.update(cx, |root, cx| {
                    let queue_drained = root.pending_adjustments.is_empty();
                    match outcome {
                        Ok(data) => {
                            if queue_drained {
                                root.dashboard.update(cx, |view, cx| {
                                    view.replace_data(data, cx);
                                });
                                if let Some(worker) = &root.sync_worker {
                                    worker.trigger_sync();
                                }
                            }
                        }
                        Err((err, reloaded)) => {
                            let msg = format_storage_error(&err);
                            root.dashboard.update(cx, |view, cx| {
                                if queue_drained
                                    && let Some(data) = reloaded
                                {
                                    view.replace_data(data, cx);
                                }
                                view.set_feedback(Some(msg.into()), cx);
                            });
                        }
                    }
                    cx.notify();
                });

                if updated.is_err() {
                    break;
                }
            }
        }));
    }
}

impl Drop for DesktopRootView {
    fn drop(&mut self) {
        self.sync_events_task = None;
        if let Some(mut worker) = self.sync_worker.take() {
            worker.request_shutdown();
        }
    }
}

impl Focusable for DesktopRootView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match self.active_section {
            AppSection::Catalog => self.catalog.focus_handle(cx),
            AppSection::ItemDetail => self.item_detail.focus_handle(cx),
            AppSection::CycleCount => self.cycle_count.focus_handle(cx),
            AppSection::Incidents => self.incidents.focus_handle(cx),
            AppSection::Restock => self.restock.focus_handle(cx),
            AppSection::Receiving => self.receiving.focus_handle(cx),
            AppSection::Analytics => self.analytics.focus_handle(cx),
            AppSection::Admin => self.workspace_admin.focus_handle(cx),
            _ => self.dashboard.focus_handle(cx),
        }
    }
}

impl Render for DesktopRootView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = active_palette(cx);
        let dash = self.dashboard.read(cx).data();
        let workspace_name = dash.workspace_name.clone();
        let role = dash.role;
        let permissions = dash.permissions;
        let open_incidents = dash.alerts.open_incidents;
        let pending_review = dash.effective_pending_review_count();

        let body = match self.active_section {
            AppSection::Catalog => self.catalog.clone().into_any_element(),
            AppSection::ItemDetail => self.item_detail.clone().into_any_element(),
            AppSection::CycleCount => self.cycle_count.clone().into_any_element(),
            AppSection::Incidents => self.incidents.clone().into_any_element(),
            AppSection::Restock => self.restock.clone().into_any_element(),
            AppSection::Receiving => self.receiving.clone().into_any_element(),
            AppSection::Analytics => self.analytics.clone().into_any_element(),
            AppSection::Admin => self.workspace_admin.clone().into_any_element(),
            _ => self.dashboard.clone().into_any_element(),
        };

        let active_modal = match self.active_section {
            AppSection::Dashboard | AppSection::Review => {
                self.dashboard.read(cx).render_active_modal(cx)
            }
            AppSection::Catalog => self.catalog.update(cx, |v, cx| v.render_active_modal(cx)),
            AppSection::ItemDetail => self
                .item_detail
                .update(cx, |v, cx| v.render_active_modal(cx)),
            AppSection::CycleCount => self.cycle_count.read(cx).render_active_modal(cx),
            AppSection::Incidents => self.incidents.update(cx, |v, cx| v.render_active_modal(cx)),
            AppSection::Restock => self.restock.update(cx, |v, cx| v.render_active_modal(cx)),
            AppSection::Admin => self
                .workspace_admin
                .update(cx, |v, cx| v.render_active_modal(cx)),
            _ => None,
        };
        let weak_toast = cx.weak_entity();
        let toast_layer = render_toast_stack(palette, self.toast_store.items(), move |id, _, cx| {
            let _ = weak_toast.update(cx, |root, cx| {
                root.dismiss_toast(id, cx);
            });
        });

        div()
            .id("desktop-root")
            .debug_selector(|| "desktop-root".to_string())
            .relative()
            .size_full()
            .bg(palette.app_bg)
            .font_family(FONT_UI)
            .child(
                div()
                    .size_full()
                    .flex()
                    .flex_row()
                    .child(render_sidebar(
                        &workspace_name,
                        role,
                        permissions,
                        self.active_section,
                        open_incidents,
                        pending_review,
                        self.sidebar_collapsed,
                        self.sync_worker.is_some() && !self.dashboard.read(cx).auth_prompt_visible(),
                        cx,
                        |root, sec, window, cx| root.open_section(sec, window, cx),
                        |_root, _window, cx| {
                            toggle_theme(cx);
                        },
                        |root, _window, cx| {
                            root.toggle_sidebar(cx);
                        },
                        |root, _window, cx| {
                            root.dispatch_logout(cx);
                        },
                    ))
                    .child(div().flex_1().min_w_0().min_h_0().child(body)),
            )
            .when_some(active_modal, |root, modal_el| root.child(modal_el))
            .child(toast_layer)
    }
}

fn handle_hid_key_event(
    hid_bridge: &Arc<Mutex<DesktopHardwareBridge>>,
    event: &KeyDownEvent,
) -> Option<String> {
    if event.is_held {
        if let Ok(mut bridge) = hid_bridge.lock() {
            bridge.reset_decoder();
        }
        return None;
    }

    if (event.keystroke.modifiers.control
        || event.keystroke.modifiers.alt
        || event.keystroke.modifiers.platform)
        && !event.prefer_character_input
    {
        if let Ok(mut bridge) = hid_bridge.lock() {
            bridge.reset_decoder();
        }
        return None;
    }

    let mut bridge = hid_bridge.lock().ok()?;
    let scan = bridge.handle_key_at(
        &event.keystroke.key,
        event.keystroke.key_char.as_deref(),
        Instant::now(),
    )?;
    // Drain the single-event queue immediately so desktop session memory stays bounded.
    let _ = bridge.drain_scan_events();
    Some(scan.code)
}

#[cfg(test)]
mod tests {
    use super::*;
    use magatzem_core::ItemKind;
    use magatzem_ui::CycleCountLineVm;

    #[gpui::test]
    async fn sync_refresh_preserves_in_progress_cycle_count_and_post_batch_intake(
        cx: &mut gpui::TestAppContext,
    ) {
        let temp = std::env::temp_dir().join(format!("magatzem-shell-cc-{}.db", Uuid::now_v7()));
        let service = DesktopAppService::open(&temp, local_civil_date()).unwrap();
        let ws_dash = service.load_dashboard(local_civil_date()).unwrap();
        let cc_data = service.load_cycle_count_data(None).unwrap();
        let target_loc = cc_data.selected_location_id.unwrap();
        let exp_idx = cc_data
            .rows
            .iter()
            .position(|r| r.item_kind == ItemKind::ExpirableConsumable)
            .expect("seeded expirable row in cycle count");
        let exp_item_id = cc_data.rows[exp_idx].item_id;
        let exp_sys_qty = cc_data.rows[exp_idx].system_qty;

        let window = cx
            .update(|cx| {
                let svc = service.clone();
                cx.open_window(Default::default(), |window, cx| {
                    cx.new(|cx| DesktopRootView::with_service(svc, window, cx))
                })
            })
            .await
            .unwrap();
        let mut cx = gpui::VisualTestContext::from_window(window.into(), cx);
        let root = window.root(&mut cx).unwrap();
        for _ in 0..100 {
            cx.run_until_parked();
            if root.read_with(&cx, |r, _| r.service.is_some()) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }

        // Open Cycle Count and edit a row + register an in-place batch intake.
        root.update_in(&mut cx, |r, window, cx| {
            r.open_section(AppSection::CycleCount, window, cx);
        });
        for _ in 0..100 {
            cx.run_until_parked();
            if root.read_with(&cx, |r, app| !r.cycle_count().read(app).data().rows.is_empty()) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let cc_entity = root.read_with(&cx, |r, _| r.cycle_count().clone());
        let other_idx = cc_entity.read_with(&cx, |v, _| {
            v.data()
                .rows
                .iter()
                .position(|r| r.item_kind == ItemKind::Consumable)
                .unwrap()
        });
        let other_item_id = cc_entity.read_with(&cx, |v, _| v.data().rows[other_idx].item_id);

        cc_entity.update_in(&mut cx, |v, _window, cx| {
            v.set_row_counted_text(other_idx, "42".to_string(), cx);
            v.set_row_counted_text(exp_idx, (exp_sys_qty + 3).to_string(), cx);
        });
        cx.run_until_parked();

        // Trigger in-place batch intake on the expirable row.
        root.update_in(&mut cx, |r, _window, cx| {
            r.apply_batch_intake_from_cycle_count(
                BatchIntakeRequest {
                    item_id: exp_item_id,
                    location_id: target_loc,
                    qty: 3,
                    batch_code: "LOT-SYNC-1".to_string(),
                    expires_at: "2028-06-30".to_string(),
                    reason: None,
                },
                cx,
            );
        });
        for _ in 0..100 {
            cx.run_until_parked();
            if root.read_with(&cx, |r, _| r.cycle_count_mutation_task.is_none()) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }

        // Now simulate a remote SyncUiEvent::DashboardRefreshed arriving while counting!
        root.update_in(&mut cx, |r, _window, cx| {
            r.handle_sync_event(SyncUiEvent::DashboardRefreshed(Box::new(ws_dash.clone())), cx);
        });
        for _ in 0..100 {
            cx.run_until_parked();
            if root.read_with(&cx, |r, _| r.cycle_count_reload_task.is_none()) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }

        cc_entity.read_with(&cx, |v, _| {
            let other_row: &CycleCountLineVm = v
                .data()
                .rows
                .iter()
                .find(|r| r.item_id == other_item_id)
                .unwrap();
            let exp_row: &CycleCountLineVm = v
                .data()
                .rows
                .iter()
                .find(|r| r.item_id == exp_item_id)
                .unwrap();
            assert_eq!(
                other_row.counted_text, "42",
                "DashboardRefreshed must preserve in-progress counted_text"
            );
            assert_eq!(exp_row.system_qty, exp_sys_qty + 3);
            assert_eq!(exp_row.counted_text, (exp_sys_qty + 3).to_string());
        });

        let _ = std::fs::remove_file(&temp);
    }

    #[gpui::test]
    async fn leaving_item_detail_clears_pending_detail_refresh(cx: &mut gpui::TestAppContext) {
        let temp = std::env::temp_dir().join(format!("magatzem-shell-pdr-{}.db", Uuid::now_v7()));
        let service = DesktopAppService::open(&temp, local_civil_date()).unwrap();
        let dash = service.load_dashboard(local_civil_date()).unwrap();
        let item_id = dash.rows[0].item_id;

        let window = cx
            .update(|cx| {
                let svc = service.clone();
                cx.open_window(Default::default(), |window, cx| {
                    cx.new(|cx| DesktopRootView::with_service(svc, window, cx))
                })
            })
            .await
            .unwrap();
        let mut cx = gpui::VisualTestContext::from_window(window.into(), cx);
        let root = window.root(&mut cx).unwrap();
        for _ in 0..100 {
            cx.run_until_parked();
            if root.read_with(&cx, |r, _| r.service.is_some()) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }

        root.update_in(&mut cx, |r, window, cx| {
            r.pending_detail_refresh = Some(item_id);
            r.active_section = AppSection::ItemDetail;
            r.open_section(AppSection::Dashboard, window, cx);
            assert_eq!(r.pending_detail_refresh, None);
        });

        let _ = std::fs::remove_file(&temp);
    }
}
