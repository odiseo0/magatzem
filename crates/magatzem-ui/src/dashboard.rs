use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::Arc;

use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, AppContext, Context, ElementId, Entity, FocusHandle, Focusable,
    InteractiveElement, IntoElement, KeyDownEvent, ParentElement, Render, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Window, div, px,
};
use magatzem_core::{
    CountingUnit, ItemKind, StockStatus, StockThresholds, WorkspacePermissions, WorkspaceRole,
    derive_stock_status, suggested_restock_qty,
};
use uuid::Uuid;

use crate::components::{
    BannerTone, BatchIntakeModal, BatchIntakeModalOpenArgs, ButtonSize, ButtonVariant,
    PageSizeChangeHandler, PaginationState, StatusTone, TableAlign, TableColumn, TextInput,
    TextInputStyle, ToastSink, emit_toast_deferred, infer_toast_tone, normalize_feedback_message,
    render_banner, render_button, render_empty_state_with_action, render_feedback_banner,
    render_filter_chip, render_kpi_tile, render_page_header, render_section_panel,
    render_status_badge, render_stepper_button, render_table_columns_header,
    render_table_pagination, render_table_scroll_wrap, render_table_shell, render_tech_tag,
    table_min_width_px,
};
use crate::fonts::{FONT_DISPLAY, FONT_UI};
use crate::icons::{IconName, icon};
use crate::item_detail::{BatchIntakeHandler, BatchIntakeRequest};
use crate::review_panel::{
    ConflictDiscardRequest, FailedMediaViewModel, PendingReviewViewModel, render_review_panel,
};
use crate::theme::{
    TYPE_BODY, TYPE_CAPTION, TYPE_SUBHEADING, WarehousePalette, active_palette, tabular_nums,
};

/// Callback invoked when the operator triggers `-1` or `+1` on a dashboard row.
pub type QuickAdjustHandler = Arc<dyn Fn(QuickAdjustRequest, &mut Window, &mut App) + Send + Sync>;

/// Optional callback translating raw desktop keystrokes into a decoded HID scan string.
pub type HidKeyHandler = Arc<dyn Fn(&KeyDownEvent) -> Option<String> + Send + Sync>;

/// Callback invoked when the operator clicks `Reintentar` on a «Por revisar» conflict.
pub type ConflictRetryHandler = Arc<dyn Fn(Uuid, &mut Window, &mut App) + Send + Sync>;

/// Callback invoked when the operator clicks `Descartar` on a «Por revisar» conflict.
pub type ConflictDiscardHandler =
    Arc<dyn Fn(ConflictDiscardRequest, &mut Window, &mut App) + Send + Sync>;

/// Callback invoked when the operator clicks `Reintentar subida` on failed media.
pub type MediaRetryHandler = Arc<dyn Fn(Uuid, &mut Window, &mut App) + Send + Sync>;

/// Credentials submitted from the inline native sign-in form.
///
/// Implements a manual [`fmt::Debug`] so passwords are never leaked in logs or panics.
#[derive(Clone, PartialEq, Eq)]
pub struct NativeLoginRequest {
    pub identifier: String,
    pub password: String,
}

impl fmt::Debug for NativeLoginRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NativeLoginRequest")
            .field("identifier", &self.identifier)
            .field("password", &"[REDACTED]")
            .finish()
    }
}

/// Callback invoked when the operator submits username/email + password inline.
pub type NativeLoginHandler = Arc<dyn Fn(NativeLoginRequest, &mut Window, &mut App) + Send + Sync>;

/// Callback invoked when the operator initiates goauthentik OIDC PKCE sign-in.
pub type AuthStartHandler = Arc<dyn Fn(&mut Window, &mut App) + Send + Sync>;

/// Callback invoked when the operator cancels an in-flight goauthentik OIDC sign-in.
pub type AuthCancelHandler = Arc<dyn Fn(&mut Window, &mut App) + Send + Sync>;

/// Callback invoked when the operator selects one active workspace from `/v1/auth/me`.
pub type WorkspaceSelectHandler = Arc<dyn Fn(Uuid, &mut Window, &mut App) + Send + Sync>;

/// Callback invoked when the operator opens an item's detail view («Ficha»).
pub type ItemSelectHandler = Arc<dyn Fn(Uuid, &mut Window, &mut App) + Send + Sync>;

/// Compact view model for choosing among active workspaces returned by `/v1/auth/me`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceOptionViewModel {
    pub workspace_id: Uuid,
    pub name: String,
    pub role_label: String,
}

/// Explicit keyboard focus routing target preventing auth panel shortcuts from leaking to search/HID.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FocusTarget {
    #[default]
    Search,
    AuthPanel,
}

/// Non-color-alone status indicator (`icon + label`) required for all stock states.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StatusBadge {
    pub icon: &'static str,
    pub label: &'static str,
}

/// Maps `StockStatus` to an explicit icon and Spanish label (never color alone).
#[must_use]
pub const fn status_badge(status: StockStatus) -> StatusBadge {
    match status {
        StockStatus::OutOfStock => StatusBadge {
            icon: "✕",
            label: "Agotado",
        },
        StockStatus::LowStock => StatusBadge {
            icon: "▲",
            label: "Bajo mínimo",
        },
        StockStatus::Ok => StatusBadge {
            icon: "✓",
            label: "En orden",
        },
    }
}

/// Spanish singular/plural unit label for row quantities.
#[must_use]
pub const fn unit_label_es(unit: CountingUnit, qty: u32) -> &'static str {
    let (singular, plural) = match unit {
        CountingUnit::Unit => ("u.", "u."),
        CountingUnit::Box => ("caja", "cajas"),
        CountingUnit::Pack => ("paq.", "paq."),
        CountingUnit::Bottle => ("bot.", "bot."),
        CountingUnit::Roll => ("rollo", "rollos"),
        CountingUnit::Set => ("juego", "juegos"),
        CountingUnit::Kit => ("kit", "kits"),
        CountingUnit::Tray => ("band.", "band."),
    };
    if qty == 1 { singular } else { plural }
}

/// Actionable top-band alert counters rendered on the Daily Status Dashboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DashboardAlertCounts {
    pub out_of_stock: usize,
    pub low_stock: usize,
    pub expired: usize,
    pub expiring_30d: usize,
    pub open_incidents: usize,
    pub pending_review: usize,
}

/// Active warehouse location option shown in the filter strip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DashboardLocationOption {
    pub id: Uuid,
    pub name: String,
}

/// Single folded item-location row rendered by `DailyDashboardView`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DashboardRowViewModel {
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
}

/// Complete dashboard state delivered asynchronously to `DailyDashboardView`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DashboardData {
    pub workspace_name: String,
    pub role: WorkspaceRole,
    pub permissions: WorkspacePermissions,
    pub locations: Vec<DashboardLocationOption>,
    pub alerts: DashboardAlertCounts,
    pub pending_review_item_ids: Vec<Uuid>,
    pub pending_review_summary: Option<String>,
    pub pending_review: Vec<PendingReviewViewModel>,
    pub failed_media: Vec<FailedMediaViewModel>,
    pub rows: Vec<DashboardRowViewModel>,
}

impl Default for DashboardData {
    fn default() -> Self {
        Self {
            workspace_name: String::new(),
            role: WorkspaceRole::Member,
            permissions: WorkspacePermissions::none(),
            locations: Vec::new(),
            alerts: DashboardAlertCounts::default(),
            pending_review_item_ids: Vec::new(),
            pending_review_summary: None,
            pending_review: Vec::new(),
            failed_media: Vec::new(),
            rows: Vec::new(),
        }
    }
}

impl DashboardData {
    /// Returns the total actionable count for «Por revisar» (`pending_review + failed_media`).
    #[must_use]
    pub fn effective_pending_review_count(&self) -> usize {
        let items = self.pending_review.len().saturating_add(self.failed_media.len());
        self.alerts.pending_review.max(items)
    }
}

/// Quick `-1`/`+1` stock adjustment request emitted to the application service.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QuickAdjustRequest {
    pub item_id: Uuid,
    pub location_id: Uuid,
    pub qty_delta: i32,
}

/// Top-band clickable alert filter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AlertFilter {
    #[default]
    All,
    OutOfStock,
    LowStock,
    Expired,
    Expiring30d,
    PendingReview,
}

/// Active client-side filter state for `DailyDashboardView`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DashboardFilterState {
    pub search_query: String,
    pub location_id: Option<Uuid>,
    pub item_kind: Option<ItemKind>,
    pub alert_filter: AlertFilter,
}

/// Daily Status Dashboard view (`Tablero de Estado Diario`) built with GPUI `0.3.0` and `laws-of-ux`.
///
/// Sources:
/// - https://gpui.rs/docs/concepts/overview/
/// - https://docs.rs/gpui/0.3.0/gpui/struct.FontFeatures.html
pub struct DailyDashboardView {
    focus_handle: FocusHandle,
    search_input: Entity<TextInput>,
    auth_identifier_input: Entity<TextInput>,
    auth_password_input: Entity<TextInput>,
    pending_search_focus: bool,
    pending_auth_focus: bool,
    data: DashboardData,
    filters: DashboardFilterState,
    filters_expanded: bool,
    table_pagination: PaginationState,
    review_pagination: PaginationState,
    page_size: usize,
    focus_target: FocusTarget,
    auth_prompt_visible: bool,
    auth_waiting_browser: bool,
    auth_selecting_workspace: bool,
    auth_submitting: bool,
    native_login_enabled: bool,
    auth_error: Option<SharedString>,
    workspace_choices: Vec<WorkspaceOptionViewModel>,
    reconciling_ids: HashSet<Uuid>,
    loading: bool,
    fatal_error: Option<SharedString>,
    feedback_banner: Option<SharedString>,
    batch_intake_modal: Entity<BatchIntakeModal>,
    _modal_subscription: Subscription,
    host_renders_modals: bool,
    on_adjust: Option<QuickAdjustHandler>,
    on_batch_intake: Option<BatchIntakeHandler>,
    on_page_size_change: Option<PageSizeChangeHandler>,
    on_toast: Option<ToastSink>,
    on_hid_key: Option<HidKeyHandler>,
    on_retry_conflict: Option<ConflictRetryHandler>,
    on_discard_conflict: Option<ConflictDiscardHandler>,
    on_retry_failed_media: Option<MediaRetryHandler>,
    on_native_login: Option<NativeLoginHandler>,
    on_auth_start: Option<AuthStartHandler>,
    on_auth_cancel: Option<AuthCancelHandler>,
    on_workspace_select: Option<WorkspaceSelectHandler>,
    on_open_item: Option<ItemSelectHandler>,
}

impl DailyDashboardView {
    /// Creates a new Daily Status Dashboard view with initial data.
    #[must_use]
    pub fn new(data: DashboardData, cx: &mut Context<Self>) -> Self {
        let weak_change = cx.weak_entity();
        let weak_clear = cx.weak_entity();
        let weak_focus = cx.weak_entity();
        let search_input = cx.new(|cx| {
            TextInput::new(
                "search-filter-box",
                "Buscar por nombre, SKU, código o ubicación (teclea o escanea)...",
                cx,
            )
            .with_debug_selector("search-filter-box")
            .with_style(TextInputStyle::Search {
                embedded: true,
                show_hid_badge: true,
            })
            .on_focus(move |_window, cx| {
                let weak = weak_focus.clone();
                cx.defer(move |cx| {
                    let _ = weak.update(cx, |this, cx| {
                        this.focus_target = FocusTarget::Search;
                        cx.notify();
                    });
                });
            })
            .on_change(move |_text, _window, cx| {
                let weak = weak_change.clone();
                cx.defer(move |cx| {
                    let _ = weak.update(cx, |this, cx| {
                        let current = this.search_input.read(cx).value().to_string();
                        this.filters.search_query = current;
                        this.table_pagination.page = 1;
                        cx.notify();
                    });
                });
            })
            .on_clear(move |_window, cx| {
                let weak = weak_clear.clone();
                cx.defer(move |cx| {
                    let _ = weak.update(cx, |this, cx| {
                        let current = this.search_input.read(cx).value().to_string();
                        this.filters.search_query = current;
                        this.table_pagination.page = 1;
                        if this.filters.search_query.is_empty() {
                            this.feedback_banner = None;
                        }
                        cx.notify();
                    });
                });
            })
        });

        let weak_id_focus = cx.weak_entity();
        let weak_id_submit = cx.weak_entity();
        let auth_identifier_input = cx.new(|cx| {
            TextInput::new("auth-identifier-input", "operador@almacen.local", cx)
                .with_label("Usuario o correo")
                .with_debug_selector("auth-identifier-input")
                .on_focus(move |_window, cx| {
                    let weak = weak_id_focus.clone();
                    cx.defer(move |cx| {
                        let _ = weak.update(cx, |this, cx| {
                            if this.auth_prompt_visible {
                                this.focus_target = FocusTarget::AuthPanel;
                                cx.notify();
                            }
                        });
                    });
                })
                .on_submit(move |_text, window, cx| {
                    let weak = weak_id_submit.clone();
                    window.defer(cx, move |window, cx| {
                        let _ = weak.update(cx, |this, cx| {
                            let pw_focus = this.auth_password_input.focus_handle(cx);
                            this.focus_target = FocusTarget::AuthPanel;
                            window.focus(&pw_focus, cx);
                            cx.notify();
                        });
                    });
                })
        });

        let weak_pw_focus = cx.weak_entity();
        let weak_pw_submit = cx.weak_entity();
        let auth_password_input = cx.new(|cx| {
            TextInput::new("auth-password-input", "Ingresa tu contraseña", cx)
                .with_label("Contraseña")
                .with_debug_selector("auth-password-input")
                .with_masked(true)
                .on_focus(move |_window, cx| {
                    let weak = weak_pw_focus.clone();
                    cx.defer(move |cx| {
                        let _ = weak.update(cx, |this, cx| {
                            if this.auth_prompt_visible {
                                this.focus_target = FocusTarget::AuthPanel;
                                cx.notify();
                            }
                        });
                    });
                })
                .on_submit(move |_text, window, cx| {
                    let weak = weak_pw_submit.clone();
                    window.defer(cx, move |window, cx| {
                        let _ = weak.update(cx, |this, cx| {
                            this.trigger_native_login(window, cx);
                        });
                    });
                })
        });

        let weak_batch_submit = cx.weak_entity();
        let batch_intake_modal = cx.new(|cx| {
            BatchIntakeModal::new(cx).with_on_submit(Arc::new(
                move |req: BatchIntakeRequest, window, cx| {
                    let weak = weak_batch_submit.clone();
                    window.defer(cx, move |window, cx| {
                        let handler = weak
                            .read_with(cx, |this, _| this.on_batch_intake.clone())
                            .ok()
                            .flatten();
                        if let Some(handler) = handler {
                            handler(req, window, cx);
                        }
                    });
                },
            ))
        });
        let _modal_subscription = cx.observe(&batch_intake_modal, |_, _, cx| cx.notify());

        Self {
            focus_handle: cx.focus_handle(),
            search_input,
            auth_identifier_input,
            auth_password_input,
            pending_search_focus: false,
            pending_auth_focus: false,
            data,
            filters: DashboardFilterState::default(),
            filters_expanded: false,
            table_pagination: PaginationState::default(),
            review_pagination: PaginationState::default(),
            page_size: PaginationState::default().page_size,
            focus_target: FocusTarget::Search,
            auth_prompt_visible: false,
            auth_waiting_browser: false,
            auth_selecting_workspace: false,
            auth_submitting: false,
            native_login_enabled: true,
            auth_error: None,
            workspace_choices: Vec::new(),
            reconciling_ids: HashSet::new(),
            loading: false,
            fatal_error: None,
            feedback_banner: None,
            batch_intake_modal,
            _modal_subscription,
            host_renders_modals: false,
            on_adjust: None,
            on_batch_intake: None,
            on_page_size_change: None,
            on_toast: None,
            on_hid_key: None,
            on_retry_conflict: None,
            on_discard_conflict: None,
            on_retry_failed_media: None,
            on_native_login: None,
            on_auth_start: None,
            on_auth_cancel: None,
            on_workspace_select: None,
            on_open_item: None,
        }
    }

    #[must_use]
    pub fn with_toast_sink(mut self, sink: ToastSink) -> Self {
        self.on_toast = Some(sink);
        self
    }

    #[must_use]
    pub fn with_host_renders_modals(mut self, enabled: bool) -> Self {
        self.host_renders_modals = enabled;
        self
    }

    /// Attaches the handler invoked when submitting an in-place batch intake (`+ Lote`).
    #[must_use]
    pub fn with_on_batch_intake(mut self, handler: BatchIntakeHandler) -> Self {
        self.on_batch_intake = Some(handler);
        self
    }

    #[must_use]
    pub fn with_on_page_size_change(mut self, handler: PageSizeChangeHandler) -> Self {
        self.on_page_size_change = Some(handler);
        self
    }

    pub fn set_page_size(&mut self, page_size: usize, cx: &mut Context<Self>) {
        let size = page_size.max(1);
        self.page_size = size;
        self.table_pagination.set_page_size(size);
        self.review_pagination.set_page_size(size);
        cx.notify();
    }

    /// Returns the currently open in-place modal for global host mounting over the sidebar.
    pub fn render_active_modal(&self, cx: &App) -> Option<AnyElement> {
        self.batch_intake_modal
            .read(cx)
            .is_open()
            .then(|| self.batch_intake_modal.clone().into_any_element())
    }

    #[must_use]
    pub fn is_batch_intake_modal_open(&self, cx: &App) -> bool {
        self.batch_intake_modal.read(cx).is_open()
    }

    #[must_use]
    pub fn batch_intake_modal(&self) -> &Entity<BatchIntakeModal> {
        &self.batch_intake_modal
    }

    pub fn confirm_batch_intake_submission(&mut self, cx: &mut Context<Self>) {
        self.batch_intake_modal
            .update(cx, |m, _| m.confirm_submission());
    }

    pub fn restore_failed_batch_intake(
        &mut self,
        error: SharedString,
        cx: &mut Context<Self>,
    ) {
        self.batch_intake_modal
            .update(cx, |m, cx| m.restore_failed_submission(error, cx));
    }

    /// Opens the in-place batch intake modal for an `ExpirableConsumable` row (`F03`).
    pub fn open_batch_intake_for_row(
        &mut self,
        item_id: Uuid,
        location_id: Option<Uuid>,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.data.permissions.can_use() {
            self.set_feedback(
                Some("Sin permiso 'inventory_use' para ingresar lotes.".into()),
                cx,
            );
            return false;
        }
        let Some(row) = self
            .data
            .rows
            .iter()
            .find(|r| r.item_id == item_id && (location_id.is_none() || r.location_id == location_id))
            .or_else(|| self.data.rows.iter().find(|r| r.item_id == item_id))
        else {
            self.set_feedback(
                Some("Artículo no encontrado en el tablero.".into()),
                cx,
            );
            return false;
        };
        if row.item_kind != ItemKind::ExpirableConsumable {
            self.set_feedback(
                Some("Solo los consumibles caducables requieren ingreso de lote.".into()),
                cx,
            );
            return false;
        }
        if self.data.locations.is_empty() {
            self.set_feedback(
                Some("Crea o asigna una ubicación antes de ingresar lotes.".into()),
                cx,
            );
            return false;
        }
        let locations: Vec<(Uuid, String)> = self
            .data
            .locations
            .iter()
            .map(|l| (l.id, l.name.clone()))
            .collect();
        let args = BatchIntakeModalOpenArgs {
            item_id: row.item_id,
            item_name: row.name.clone(),
            locations,
            default_location_id: location_id.or(row.location_id),
            suggested_qty: 1,
        };
        self.feedback_banner = None;
        self.batch_intake_modal.update(cx, |m, cx| m.open(args, cx));
        cx.notify();
        true
    }

    /// Attaches the asynchronous `-1`/`+1` adjustment handler.
    #[must_use]
    pub fn with_on_adjust(mut self, handler: QuickAdjustHandler) -> Self {
        self.on_adjust = Some(handler);
        self
    }

    /// Attaches a HID keyboard burst decoder hook for barcode/QR scanner input.
    #[must_use]
    pub fn with_on_hid_key(mut self, handler: HidKeyHandler) -> Self {
        self.on_hid_key = Some(handler);
        self
    }

    /// Attaches the handler for retrying a conflicted/rejected outbox operation.
    #[must_use]
    pub fn with_on_retry_conflict(mut self, handler: ConflictRetryHandler) -> Self {
        self.on_retry_conflict = Some(handler);
        self
    }

    /// Attaches the handler for discarding a conflicted/rejected outbox operation.
    #[must_use]
    pub fn with_on_discard_conflict(mut self, handler: ConflictDiscardHandler) -> Self {
        self.on_discard_conflict = Some(handler);
        self
    }

    /// Attaches the handler for requeuing a failed Garage media upload.
    #[must_use]
    pub fn with_on_retry_failed_media(mut self, handler: MediaRetryHandler) -> Self {
        self.on_retry_failed_media = Some(handler);
        self
    }

    /// Attaches the handler invoked when submitting inline native credentials.
    #[must_use]
    pub fn with_on_native_login(mut self, handler: NativeLoginHandler) -> Self {
        self.on_native_login = Some(handler);
        self
    }

    /// Attaches the handler invoked when starting the goauthentik browser sign-in flow.
    #[must_use]
    pub fn with_on_auth_start(mut self, handler: AuthStartHandler) -> Self {
        self.on_auth_start = Some(handler);
        self
    }

    /// Attaches the handler invoked when canceling an in-flight goauthentik sign-in flow.
    #[must_use]
    pub fn with_on_auth_cancel(mut self, handler: AuthCancelHandler) -> Self {
        self.on_auth_cancel = Some(handler);
        self
    }

    /// Attaches the handler invoked when the operator picks an active workspace.
    #[must_use]
    pub fn with_on_workspace_select(mut self, handler: WorkspaceSelectHandler) -> Self {
        self.on_workspace_select = Some(handler);
        self
    }

    /// Attaches the handler invoked when the operator opens an item's detail view.
    #[must_use]
    pub fn with_on_open_item(mut self, handler: ItemSelectHandler) -> Self {
        self.on_open_item = Some(handler);
        self
    }

    /// Replaces the dashboard snapshot with authoritative data from SQLite.
    pub fn replace_data(&mut self, data: DashboardData, cx: &mut Context<Self>) {
        if self.filters.alert_filter == AlertFilter::PendingReview
            && data.effective_pending_review_count() == 0
        {
            self.filters.alert_filter = AlertFilter::All;
        }
        if self.filters.alert_filter == AlertFilter::Expired && data.alerts.expired == 0 {
            self.filters.alert_filter = AlertFilter::All;
        }
        self.reconciling_ids.clear();
        self.loading = false;
        self.fatal_error = None;
        self.data = data;
        cx.notify();
    }

    /// Clears any pending «Por revisar» busy indicators after an action finishes or errors.
    pub fn clear_reconciling(&mut self, cx: &mut Context<Self>) {
        if !self.reconciling_ids.is_empty() {
            self.reconciling_ids.clear();
            cx.notify();
        }
    }

    fn stop_auth_input_blink(&mut self, cx: &mut Context<Self>) {
        self.auth_identifier_input
            .update(cx, |input, _| input.stop_blink());
        self.auth_password_input
            .update(cx, |input, _| input.stop_blink());
    }

    /// Configures whether the server enables inline native username/password sign-in.
    pub fn set_native_login_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.native_login_enabled != enabled {
            self.native_login_enabled = enabled;
            if !enabled {
                self.auth_password_input
                    .update(cx, |input, cx| input.set_value("", None, cx));
                self.stop_auth_input_blink(cx);
            }
            cx.notify();
        }
    }

    /// Returns whether inline native login is enabled for this server.
    #[must_use]
    pub const fn native_login_enabled(&self) -> bool {
        self.native_login_enabled
    }

    /// Returns whether the panel is currently loading a newly selected workspace.
    #[must_use]
    pub const fn auth_selecting_workspace(&self) -> bool {
        self.auth_selecting_workspace
    }

    /// Shows the sign-in panel (with optional Spanish reason/message).
    pub fn show_auth_prompt(&mut self, message: Option<SharedString>, cx: &mut Context<Self>) {
        self.loading = false;
        self.auth_prompt_visible = true;
        self.auth_waiting_browser = false;
        self.auth_selecting_workspace = false;
        self.auth_submitting = false;
        self.auth_error = normalize_feedback_message(message);
        self.workspace_choices.clear();
        if !self.native_login_enabled {
            self.stop_auth_input_blink(cx);
        }
        self.focus_target = FocusTarget::AuthPanel;
        self.pending_search_focus = false;
        self.pending_auth_focus = true;
        cx.notify();
    }

    /// Hides the sign-in panel, clears any entered password, and returns focus to search/HID scanning.
    pub fn hide_auth_prompt(&mut self, cx: &mut Context<Self>) {
        self.auth_prompt_visible = false;
        self.auth_waiting_browser = false;
        self.auth_selecting_workspace = false;
        self.auth_submitting = false;
        self.auth_error = None;
        self.workspace_choices.clear();
        self.auth_password_input
            .update(cx, |input, cx| input.set_value("", None, cx));
        self.stop_auth_input_blink(cx);
        self.focus_target = FocusTarget::Search;
        self.pending_auth_focus = false;
        self.pending_search_focus = true;
        cx.notify();
    }

    /// Updates whether the desktop client is currently waiting for the browser OIDC callback.
    pub fn set_auth_waiting_browser(&mut self, waiting: bool, cx: &mut Context<Self>) {
        self.loading = false;
        self.auth_prompt_visible = true;
        self.auth_waiting_browser = waiting;
        self.auth_selecting_workspace = false;
        self.auth_submitting = false;
        if waiting {
            self.auth_error = None;
            self.workspace_choices.clear();
            self.auth_password_input
                .update(cx, |input, cx| input.set_value("", None, cx));
            self.stop_auth_input_blink(cx);
        }
        self.focus_target = FocusTarget::AuthPanel;
        self.pending_search_focus = false;
        self.pending_auth_focus = true;
        cx.notify();
    }

    /// Displays the compact active-workspace picker when `/v1/auth/me` returns multiple workspaces.
    pub fn show_workspace_selector(
        &mut self,
        choices: Vec<WorkspaceOptionViewModel>,
        cx: &mut Context<Self>,
    ) {
        self.loading = false;
        self.auth_prompt_visible = true;
        self.auth_waiting_browser = false;
        self.auth_selecting_workspace = false;
        self.auth_submitting = false;
        self.auth_error = None;
        self.workspace_choices = choices;
        self.auth_password_input
            .update(cx, |input, cx| input.set_value("", None, cx));
        self.stop_auth_input_blink(cx);
        self.focus_target = FocusTarget::AuthPanel;
        self.pending_search_focus = false;
        self.pending_auth_focus = true;
        cx.notify();
    }

    /// Updates an authentication error while keeping the sign-in panel interactive.
    pub fn set_auth_error(&mut self, message: Option<SharedString>, cx: &mut Context<Self>) {
        self.auth_prompt_visible = true;
        self.auth_waiting_browser = false;
        self.auth_selecting_workspace = false;
        self.auth_submitting = false;
        self.auth_error = normalize_feedback_message(message);
        self.focus_target = FocusTarget::AuthPanel;
        self.pending_search_focus = false;
        self.pending_auth_focus = true;
        cx.notify();
    }

    /// Routes keyboard input explicitly to search or the auth panel.
    pub fn set_focus_target(&mut self, target: FocusTarget, cx: &mut Context<Self>) {
        let next = if self.auth_prompt_visible {
            target
        } else {
            FocusTarget::Search
        };
        if self.focus_target != next {
            self.focus_target = next;
            if next == FocusTarget::Search {
                self.pending_search_focus = true;
                self.pending_auth_focus = false;
            } else {
                self.pending_auth_focus = true;
                self.pending_search_focus = false;
            }
            cx.notify();
        }
    }

    /// Returns the active keyboard routing target.
    #[must_use]
    pub const fn focus_target(&self) -> FocusTarget {
        if self.auth_prompt_visible {
            self.focus_target
        } else {
            FocusTarget::Search
        }
    }

    /// Returns whether the goauthentik session panel is currently visible.
    #[must_use]
    pub const fn auth_prompt_visible(&self) -> bool {
        self.auth_prompt_visible
    }

    /// Returns whether an OIDC browser login is currently awaiting confirmation.
    #[must_use]
    pub const fn auth_waiting_browser(&self) -> bool {
        self.auth_waiting_browser
    }

    /// Returns whether a native credential sign-in request is currently in flight.
    #[must_use]
    pub const fn auth_submitting(&self) -> bool {
        self.auth_submitting
    }

    /// Returns the length of the current masked password field (never exposing its characters).
    #[must_use]
    pub fn auth_password_len(&self, cx: &App) -> usize {
        self.auth_password_input.read(cx).value().len()
    }

    /// Validates and submits the inline native login credentials.
    pub fn trigger_native_login(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.native_login_enabled
            || self.auth_submitting
            || self.auth_waiting_browser
            || self.auth_selecting_workspace
            || !self.workspace_choices.is_empty()
        {
            return false;
        }
        let identifier = self.auth_identifier_input.read(cx).value().trim().to_string();
        let password = self.auth_password_input.read(cx).value().to_string();
        if identifier.is_empty() {
            self.auth_error = Some("Ingresa tu usuario o correo electrónico.".into());
            let fh = self.auth_identifier_input.focus_handle(cx);
            window.focus(&fh, cx);
            cx.notify();
            return false;
        }
        if password.is_empty() {
            self.auth_error = Some("Ingresa tu contraseña.".into());
            let fh = self.auth_password_input.focus_handle(cx);
            window.focus(&fh, cx);
            cx.notify();
            return false;
        }
        self.auth_error = None;
        self.focus_target = FocusTarget::AuthPanel;
        if let Some(handler) = self.on_native_login.clone() {
            self.auth_submitting = true;
            self.stop_auth_input_blink(cx);
            cx.notify();
            handler(NativeLoginRequest { identifier, password }, window, cx);
            true
        } else {
            cx.notify();
            false
        }
    }

    /// Returns active workspace choices awaiting operator selection.
    #[must_use]
    pub fn workspace_choices(&self) -> &[WorkspaceOptionViewModel] {
        &self.workspace_choices
    }

    /// Triggers initiating the goauthentik browser sign-in flow.
    pub fn trigger_start_auth(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.auth_waiting_browser || self.auth_selecting_workspace || self.auth_submitting {
            return false;
        }
        self.auth_waiting_browser = true;
        self.auth_selecting_workspace = false;
        self.auth_error = None;
        self.workspace_choices.clear();
        self.auth_password_input
            .update(cx, |input, cx| input.set_value("", None, cx));
        self.stop_auth_input_blink(cx);
        self.focus_target = FocusTarget::AuthPanel;
        cx.notify();

        if let Some(handler) = self.on_auth_start.clone() {
            handler(window, cx);
        }
        true
    }

    /// Triggers canceling an in-flight goauthentik browser sign-in flow.
    pub fn trigger_cancel_auth(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.auth_waiting_browser {
            return false;
        }
        self.auth_waiting_browser = false;
        cx.notify();

        if let Some(handler) = self.on_auth_cancel.clone() {
            handler(window, cx);
        }
        true
    }

    /// Triggers selecting a workspace from the active list returned by `/v1/auth/me`.
    pub fn trigger_select_workspace(
        &mut self,
        workspace_id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self
            .workspace_choices
            .iter()
            .any(|opt| opt.workspace_id == workspace_id)
        {
            return false;
        }
        self.workspace_choices.clear();
        self.auth_waiting_browser = false;
        self.auth_selecting_workspace = true;
        self.auth_error = None;
        cx.notify();

        if let Some(handler) = self.on_workspace_select.clone() {
            handler(workspace_id, window, cx);
        }
        true
    }

    fn begin_reconciling(&mut self, id: Uuid, cx: &mut Context<Self>) -> bool {
        if !self.reconciling_ids.insert(id) {
            return false;
        }
        self.feedback_banner = None;
        cx.notify();
        true
    }

    /// Triggers reconciliation retry for `operation_id`.
    pub fn trigger_retry_conflict(
        &mut self,
        operation_id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.begin_reconciling(operation_id, cx)
            && let Some(handler) = self.on_retry_conflict.clone()
        {
            handler(operation_id, window, cx);
        }
    }

    /// Triggers discard (single or cascade) for a conflicted operation.
    pub fn trigger_discard_conflict(
        &mut self,
        request: ConflictDiscardRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.begin_reconciling(request.operation_id, cx)
            && let Some(handler) = self.on_discard_conflict.clone()
        {
            handler(request, window, cx);
        }
    }

    /// Triggers requeue/retry for a failed Garage media upload.
    pub fn trigger_retry_failed_media(
        &mut self,
        media_id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.begin_reconciling(media_id, cx)
            && let Some(handler) = self.on_retry_failed_media.clone()
        {
            handler(media_id, window, cx);
        }
    }

    /// Updates whether the initial local SQLite load is still running.
    pub fn set_loading(&mut self, loading: bool, cx: &mut Context<Self>) {
        self.loading = loading;
        cx.notify();
    }

    /// Sets or clears a fatal startup error banner (preserved across Escape / scans).
    pub fn set_fatal_error(&mut self, message: Option<SharedString>, cx: &mut Context<Self>) {
        self.loading = false;
        self.fatal_error = normalize_feedback_message(message);
        cx.notify();
    }

    /// Returns the active fatal startup error banner, if any.
    #[must_use]
    pub fn fatal_error(&self) -> Option<&str> {
        self.fatal_error.as_deref()
    }

    /// Sets or clears a visible feedback/error banner.
    pub fn set_feedback(&mut self, message: Option<SharedString>, cx: &mut Context<Self>) {
        let normalized = normalize_feedback_message(message);
        self.feedback_banner = normalized.clone();
        if let Some(msg) = normalized {
            emit_toast_deferred(
                self.on_toast.as_ref(),
                infer_toast_tone(msg.as_ref()),
                msg.as_ref(),
                cx,
            );
        }
        cx.notify();
    }

    /// Updates the text search query (SKU, barcode, name, category, or location).
    pub fn set_search_query(&mut self, query: impl Into<String>, cx: &mut Context<Self>) {
        let q = query.into();
        self.filters.search_query = q.clone();
        self.table_pagination.page = 1;
        self.search_input
            .update(cx, |input, cx| input.set_value(q, None, cx));
        cx.notify();
    }

    /// Updates the active location filter (`None` shows all locations).
    pub fn set_location_filter(&mut self, location_id: Option<Uuid>, cx: &mut Context<Self>) {
        self.filters.location_id = location_id;
        self.table_pagination.page = 1;
        cx.notify();
    }

    /// Updates the active `ItemKind` filter (`None` shows all kinds).
    pub fn set_item_kind_filter(&mut self, item_kind: Option<ItemKind>, cx: &mut Context<Self>) {
        self.filters.item_kind = item_kind;
        self.table_pagination.page = 1;
        cx.notify();
    }

    /// Toggles whether the dashboard filter drawer (`Tipo` and `Ubicación`) is expanded.
    pub fn toggle_filters_expanded(&mut self, cx: &mut Context<Self>) {
        self.filters_expanded = !self.filters_expanded;
        cx.notify();
    }

    /// Sets whether the dashboard filter drawer is expanded.
    pub fn set_filters_expanded(&mut self, expanded: bool, cx: &mut Context<Self>) {
        if self.filters_expanded != expanded {
            self.filters_expanded = expanded;
            cx.notify();
        }
    }

    /// Returns whether the dashboard filter drawer is currently expanded.
    #[must_use]
    pub const fn filters_expanded(&self) -> bool {
        self.filters_expanded
    }

    /// Updates or toggles the active top-band alert filter.
    pub fn set_alert_filter(&mut self, alert_filter: AlertFilter, cx: &mut Context<Self>) {
        if self.filters.alert_filter == alert_filter && alert_filter != AlertFilter::All {
            self.filters.alert_filter = AlertFilter::All;
        } else {
            self.filters.alert_filter = alert_filter;
        }
        self.table_pagination.page = 1;
        cx.notify();
    }

    /// Sets the active alert filter explicitly without toggling off when already selected.
    pub fn set_alert_filter_exact(&mut self, alert_filter: AlertFilter, cx: &mut Context<Self>) {
        if self.filters.alert_filter != alert_filter {
            self.filters.alert_filter = alert_filter;
            self.table_pagination.page = 1;
            cx.notify();
        }
    }

    /// Returns a read-only reference to the current dashboard data.
    #[must_use]
    pub fn data(&self) -> &DashboardData {
        &self.data
    }

    /// Returns the active filter state.
    #[must_use]
    pub fn filters(&self) -> &DashboardFilterState {
        &self.filters
    }

    /// Returns the current feedback banner, if any.
    #[must_use]
    pub fn feedback_banner(&self) -> Option<&str> {
        self.feedback_banner.as_deref()
    }

    /// Returns rows matching the active search, location, `item_kind`, and alert filters.
    #[must_use]
    pub fn filtered_rows(&self) -> Vec<&DashboardRowViewModel> {
        let needle = self.filters.search_query.trim().to_lowercase();
        self.data
            .rows
            .iter()
            .filter(|row| {
                self.filters
                    .location_id
                    .is_none_or(|loc| row.location_id == Some(loc))
            })
            .filter(|row| {
                self.filters
                    .item_kind
                    .is_none_or(|kind| row.item_kind == kind)
            })
            .filter(|row| match self.filters.alert_filter {
                AlertFilter::All => true,
                AlertFilter::PendingReview => self.data.pending_review_item_ids.contains(&row.item_id),
                AlertFilter::OutOfStock => row.stock_status == StockStatus::OutOfStock,
                AlertFilter::LowStock => row.stock_status == StockStatus::LowStock,
                AlertFilter::Expired => row.has_expired_batch,
                AlertFilter::Expiring30d => row.has_expiring_30d_batch,
            })
            .filter(|row| {
                if needle.is_empty() {
                    return true;
                }
                row.name.to_lowercase().contains(&needle)
                    || row.category.to_lowercase().contains(&needle)
                    || row
                        .location_name
                        .as_deref()
                        .is_some_and(|l| l.to_lowercase().contains(&needle))
                    || row
                        .sku
                        .as_deref()
                        .is_some_and(|s| s.to_lowercase().contains(&needle))
                    || row
                        .barcode
                        .as_deref()
                        .is_some_and(|b| b.to_lowercase().contains(&needle))
            })
            .collect()
    }

    /// Applies immediate optimistic `-1`/`+1` feedback (Doherty Threshold <100 ms) and emits
    /// `QuickAdjustRequest` to the background SQLite worker, blocking negative stock upfront.
    pub fn trigger_quick_adjust(
        &mut self,
        item_id: Uuid,
        location_id: Option<Uuid>,
        qty_delta: i32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if qty_delta != -1 && qty_delta != 1 {
            self.set_feedback(
                Some("Solo se permiten ajustes rápidos de -1 o +1 desde el tablero.".into()),
                cx,
            );
            return false;
        }

        let Some(location_id) = location_id else {
            self.set_feedback(
                Some("Asigna una ubicación al artículo antes de registrar movimientos.".into()),
                cx,
            );
            return false;
        };

        let Some(target_idx) = self
            .data
            .rows
            .iter()
            .position(|r| r.item_id == item_id && r.location_id == Some(location_id))
        else {
            self.set_feedback(
                Some("Artículo o ubicación no encontrado en el tablero.".into()),
                cx,
            );
            return false;
        };

        if qty_delta > 0 && self.data.rows[target_idx].item_kind == ItemKind::ExpirableConsumable {
            self.set_feedback(
                Some(
                    "Los consumibles caducables requieren lote y fecha de caducidad para ingresos (+1)."
                        .into(),
                ),
                cx,
            );
            return false;
        }

        let current_folded = i64::from(self.data.rows[target_idx].folded_qty);
        let next_folded_i64 = current_folded + i64::from(qty_delta);
        if next_folded_i64 < 0 {
            self.set_feedback(
                Some(
                    format!(
                        "Saldo insuficiente en '{}': no puede quedar por debajo de 0.",
                        self.data.rows[target_idx].name
                    )
                    .into(),
                ),
                cx,
            );
            return false;
        }

        if next_folded_i64 > i64::from(magatzem_core::MAX_BASE_QTY) {
            self.set_feedback(
                Some("El ajuste excede el límite máximo entero permitido.".into()),
                cx,
            );
            return false;
        }

        let next_folded = u32::try_from(next_folded_i64).unwrap_or(0);
        self.data.rows[target_idx].folded_qty = next_folded;
        self.data.rows[target_idx].pending_delta += i64::from(qty_delta);

        let total_folded_u64: u64 = self
            .data
            .rows
            .iter()
            .filter(|r| r.item_id == item_id)
            .map(|r| u64::from(r.folded_qty))
            .sum();
        let next_total =
            u32::try_from(total_folded_u64.min(u64::from(u32::MAX))).unwrap_or(u32::MAX);

        for row in &mut self.data.rows {
            if row.item_id == item_id {
                row.item_total_folded_qty = next_total;
                if let Ok(thresholds) = StockThresholds::new(row.min_stock, row.par_level) {
                    row.stock_status = derive_stock_status(next_total, thresholds);
                    row.suggested_restock_qty = suggested_restock_qty(next_total, thresholds);
                }
            }
        }
        recompute_stock_alert_counts(&mut self.data);
        self.feedback_banner = None;
        cx.notify();

        if let Some(handler) = self.on_adjust.clone() {
            handler(
                QuickAdjustRequest {
                    item_id,
                    location_id,
                    qty_delta,
                },
                window,
                cx,
            );
        }
        true
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.batch_intake_modal.read(cx).is_open() {
            return;
        }
        let auth_input_focused = self.auth_prompt_visible
            && (self.auth_identifier_input.read(cx).is_focused(window)
                || self.auth_password_input.read(cx).is_focused(window));
        if auth_input_focused {
            self.focus_target = FocusTarget::AuthPanel;
            self.handle_auth_panel_key_down(event, window, cx);
            return;
        }
        if self.search_input.read(cx).is_focused(window) {
            self.focus_target = FocusTarget::Search;
        } else if self.focus_target() != FocusTarget::Search {
            self.handle_auth_panel_key_down(event, window, cx);
            return;
        }

        if let Some(hid) = &self.on_hid_key
            && let Some(scanned) = hid(event)
        {
            self.filters.search_query = scanned.clone();
            self.table_pagination.page = 1;
            self.search_input
                .update(cx, |input, cx| input.set_value(scanned, Some(window), cx));
            self.feedback_banner = None;
            cx.stop_propagation();
            cx.notify();
            return;
        }

        if event.keystroke.key.eq_ignore_ascii_case("escape") {
            self.filters.search_query.clear();
            self.table_pagination.page = 1;
            self.search_input
                .update(cx, |input, cx| input.set_value("", Some(window), cx));
            self.feedback_banner = None;
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn handle_auth_panel_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let showing_native_form = self.native_login_enabled
            && !self.auth_waiting_browser
            && !self.auth_selecting_workspace
            && self.workspace_choices.is_empty();

        if event.keystroke.key.eq_ignore_ascii_case("tab") && showing_native_form {
            let id_focused = self.auth_identifier_input.read(cx).is_focused(window);
            let pw_focused = self.auth_password_input.read(cx).is_focused(window);
            let next = if !event.keystroke.modifiers.shift && id_focused {
                Some(self.auth_password_input.focus_handle(cx))
            } else if event.keystroke.modifiers.shift && pw_focused {
                Some(self.auth_identifier_input.focus_handle(cx))
            } else {
                None
            };
            if let Some(fh) = next {
                window.focus(&fh, cx);
                cx.stop_propagation();
                cx.notify();
                return;
            }
        }

        if event.keystroke.key.eq_ignore_ascii_case("enter") {
            let input_focused = self.auth_identifier_input.read(cx).is_focused(window)
                || self.auth_password_input.read(cx).is_focused(window);
            if !input_focused
                && !self.auth_waiting_browser
                && !self.auth_selecting_workspace
                && !self.auth_submitting
                && self.workspace_choices.is_empty()
            {
                if self.native_login_enabled {
                    self.trigger_native_login(window, cx);
                } else {
                    self.trigger_start_auth(window, cx);
                }
            }
            return;
        }

        if event.keystroke.key.eq_ignore_ascii_case("escape") {
            if self.auth_waiting_browser {
                self.trigger_cancel_auth(window, cx);
            } else {
                self.set_focus_target(FocusTarget::Search, cx);
            }
            cx.stop_propagation();
        }
    }

    fn render_auth_panel(&self, p: WarehousePalette, cx: &mut Context<Self>) -> impl IntoElement {
        let hint = if !self.workspace_choices.is_empty() {
            "Elige el almacén a sincronizar"
        } else if self.auth_selecting_workspace {
            "Preparando el almacén seleccionado"
        } else if self.auth_waiting_browser {
            "Completa el acceso en tu navegador"
        } else if self.native_login_enabled {
            "Ingresa con tus credenciales o continúa vía navegador (SSO)"
        } else {
            "Autenticación vía navegador (SSO)"
        };

        let mut body = div().flex().flex_col().gap_3();

        if let Some(err) = self.auth_error.clone() {
            body = body.child(render_banner(
                p,
                None,
                BannerTone::Critical,
                IconName::XCircle,
                err,
            ));
        }

        if !self.workspace_choices.is_empty() {
            let mut choices_row = div().flex().flex_wrap().items_center().gap_2();
            for opt in &self.workspace_choices {
                let ws_id = opt.workspace_id;
                let choice_id = format!("ws-choice-{ws_id}");
                let label = format!("{} · {}", opt.name, opt.role_label);
                choices_row = choices_row.child(render_button(
                    p,
                    ElementId::Name(choice_id.clone().into()),
                    Some(choice_id),
                    label,
                    Some(IconName::Buildings),
                    ButtonVariant::Secondary,
                    ButtonSize::Md,
                    false,
                    cx.listener(move |this, _, window, cx| {
                        this.trigger_select_workspace(ws_id, window, cx);
                    }),
                ));
            }
            body = body
                .child(
                    div()
                        .font_family(FONT_UI)
                        .text_size(px(TYPE_CAPTION))
                        .line_height(px(20.0))
                        .text_color(p.text_secondary)
                        .child("Selecciona un almacén activo:"),
                )
                .child(choices_row);
        } else if self.auth_selecting_workspace {
            body = body.child(render_status_badge(
                p,
                StatusTone::Neutral,
                IconName::Clock,
                "Cargando almacén seleccionado…",
            ));
        } else if self.auth_waiting_browser {
            body = body.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(render_status_badge(
                        p,
                        StatusTone::Warning,
                        IconName::Clock,
                        "Esperando confirmación en el navegador…",
                    ))
                    .child(render_button(
                        p,
                        "auth-cancel-btn",
                        Some("auth-cancel-btn".to_string()),
                        "Cancelar",
                        Some(IconName::X),
                        ButtonVariant::Secondary,
                        ButtonSize::Md,
                        false,
                        cx.listener(|this, _, window, cx| {
                            this.trigger_cancel_auth(window, cx);
                        }),
                    )),
            );
        } else if !self.native_login_enabled {
            body = body.child(
                div().flex().items_center().gap_2().child(render_button(
                    p,
                    "auth-start-btn",
                    Some("auth-start-btn".to_string()),
                    "Continuar en navegador (SSO)",
                    Some(IconName::Key),
                    ButtonVariant::Primary,
                    ButtonSize::Md,
                    false,
                    cx.listener(|this, _, window, cx| {
                        this.trigger_start_auth(window, cx);
                    }),
                )),
            );
        } else {
            let submit_label = if self.auth_submitting {
                "Verificando…"
            } else {
                "Iniciar sesión"
            };
            body = body.child(
                div()
                    .w_full()
                    .max_w(px(420.0))
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(self.auth_identifier_input.clone())
                    .child(self.auth_password_input.clone())
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(render_button(
                                p,
                                "auth-login-submit-btn",
                                Some("auth-login-submit-btn".to_string()),
                                submit_label,
                                Some(IconName::Key),
                                ButtonVariant::Primary,
                                ButtonSize::Md,
                                self.auth_submitting,
                                cx.listener(|this, _, window, cx| {
                                    this.trigger_native_login(window, cx);
                                }),
                            ))
                            .child(render_button(
                                p,
                                "auth-start-btn",
                                Some("auth-start-btn".to_string()),
                                "Continuar en navegador (SSO)",
                                Some(IconName::ArrowRight),
                                ButtonVariant::Secondary,
                                ButtonSize::Md,
                                self.auth_submitting,
                                cx.listener(|this, _, window, cx| {
                                    this.trigger_start_auth(window, cx);
                                }),
                            )),
                    ),
            );
        }

        render_section_panel(
            p,
            "auth-panel",
            Some("auth-panel".to_string()),
            "Iniciar sesión",
            Some(hint.into()),
            None,
            body.into_any_element(),
        )
    }

    fn render_header(&self, p: WarehousePalette) -> impl IntoElement {
        let ws_title = if self.data.workspace_name.trim().is_empty() {
            "Tablero de Estado Diario".to_string()
        } else {
            format!("Tablero de Estado Diario — {}", self.data.workspace_name)
        };

        render_page_header(
            p,
            ws_title,
            Some("Ajusta existencias en segundos con -1 / +1 o lector HID.".into()),
            None,
        )
    }

    fn render_alert_band(&self, p: WarehousePalette, cx: &mut Context<Self>) -> impl IntoElement {
        let alerts = self.data.alerts;
        let out_tone = if alerts.out_of_stock > 0 {
            StatusTone::Critical
        } else {
            StatusTone::Neutral
        };
        let low_tone = if alerts.low_stock > 0 {
            StatusTone::Warning
        } else {
            StatusTone::Neutral
        };
        let expiring_tone = if alerts.expiring_30d > 0 {
            StatusTone::Warning
        } else {
            StatusTone::Neutral
        };

        let mut band = div()
            .flex_shrink_0()
            .flex()
            .flex_wrap()
            .gap_3()
            .child(self.render_alert_card(
                p,
                "alert-out-of-stock",
                IconName::XCircle,
                "AGOTADOS",
                alerts.out_of_stock,
                AlertFilter::OutOfStock,
                out_tone,
                cx,
            ))
            .child(self.render_alert_card(
                p,
                "alert-low-stock",
                IconName::Warning,
                "BAJO MÍNIMO",
                alerts.low_stock,
                AlertFilter::LowStock,
                low_tone,
                cx,
            ));

        if alerts.expired > 0 {
            band = band.child(self.render_alert_card(
                p,
                "alert-expired",
                IconName::XCircle,
                "VENCIDOS",
                alerts.expired,
                AlertFilter::Expired,
                StatusTone::Critical,
                cx,
            ));
        }

        band = band.child(self.render_alert_card(
            p,
            "alert-expiring-30d",
            IconName::Clock,
            "POR VENCER 30D",
            alerts.expiring_30d,
            AlertFilter::Expiring30d,
            expiring_tone,
            cx,
        ));

        // Silent sync policy: surface «Por revisar» only when conflicts or failed media exist.
        let pending_review_count = self.data.effective_pending_review_count();
        if pending_review_count > 0 {
            band = band.child(self.render_alert_card(
                p,
                "alert-pending-review",
                IconName::Flag,
                "POR REVISAR",
                pending_review_count,
                AlertFilter::PendingReview,
                StatusTone::Critical,
                cx,
            ));
        }

        band
    }

    #[allow(clippy::too_many_arguments)]
    fn render_alert_card(
        &self,
        p: WarehousePalette,
        id: &'static str,
        icon_name: IconName,
        label: &'static str,
        count: usize,
        filter: AlertFilter,
        tone: StatusTone,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let active = self.filters.alert_filter == filter;
        render_kpi_tile(
            p,
            id,
            Some(id.to_string()),
            label,
            count.to_string(),
            None,
            icon_name,
            tone,
            active,
            Some(Box::new(cx.listener(move |this, _, _, cx| {
                this.set_alert_filter(filter, cx);
            }))),
        )
    }

    fn render_filter_bar(&self, p: WarehousePalette, cx: &mut Context<Self>) -> impl IntoElement {
        let mut kind_row = div().flex().flex_wrap().items_center().gap_1p5().child(
            div()
                .font_family(FONT_UI)
                .text_size(px(TYPE_CAPTION))
                .line_height(px(16.0))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(p.text_muted)
                .pr_1()
                .child("Tipo:"),
        );
        let kinds = [
            ("kind-all", "Todos", None),
            ("kind-consumable", "Consumibles", Some(ItemKind::Consumable)),
            (
                "kind-expirable",
                "Caducables",
                Some(ItemKind::ExpirableConsumable),
            ),
            ("kind-asset", "Activos", Some(ItemKind::ReusableAsset)),
        ];
        for (id, label, kind) in kinds {
            let active = self.filters.item_kind == kind;
            kind_row = kind_row.child(render_filter_chip(
                p,
                ElementId::Name(id.into()),
                None,
                label,
                active,
                cx.listener(move |this, _, _, cx| {
                    this.set_item_kind_filter(kind, cx);
                }),
            ));
        }

        let mut loc_row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1p5()
            .child(
                div()
                    .font_family(FONT_UI)
                    .text_size(px(TYPE_CAPTION))
                    .line_height(px(16.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(p.text_muted)
                    .pr_1()
                    .child("Ubicación:"),
            )
            .child(render_filter_chip(
                p,
                ElementId::Name("loc-all".into()),
                None,
                "Todas las ubicaciones",
                self.filters.location_id.is_none(),
                cx.listener(|this, _, _, cx| {
                    this.set_location_filter(None, cx);
                }),
            ));
        for loc in &self.data.locations {
            let loc_id = loc.id;
            let active = self.filters.location_id == Some(loc_id);
            loc_row = loc_row.child(render_filter_chip(
                p,
                ElementId::Name(format!("loc-{loc_id}").into()),
                None,
                loc.name.clone(),
                active,
                cx.listener(move |this, _, _, cx| {
                    this.set_location_filter(Some(loc_id), cx);
                }),
            ));
        }

        let container_border = p.border_subtle;
        let active_kind_label = self.filters.item_kind.map(|k| match k {
            ItemKind::Consumable => "Tipo: Consumibles",
            ItemKind::ExpirableConsumable => "Tipo: Caducables",
            ItemKind::ReusableAsset => "Tipo: Activos",
        });
        let active_loc_label = self.filters.location_id.and_then(|id| {
            self.data
                .locations
                .iter()
                .find(|l| l.id == id)
                .map(|l| format!("Ubicación: {}", l.name))
        });
        let has_drawer_filters = active_kind_label.is_some() || active_loc_label.is_some();
        let active_filter_count =
            usize::from(active_kind_label.is_some()) + usize::from(active_loc_label.is_some());

        let toggle_label = if self.filters_expanded {
            if active_filter_count > 0 {
                format!("Filtros ({active_filter_count}) · Ocultar")
            } else {
                "Filtros · Ocultar".to_string()
            }
        } else if active_filter_count > 0 {
            format!("Filtros ({active_filter_count}) · Desplegar")
        } else {
            "Filtros · Desplegar".to_string()
        };

        div()
            .id("dashboard-search-filter-card")
            .debug_selector(|| "dashboard-search-filter-card".to_string())
            .flex_shrink_0()
            .rounded_md()
            .border_1()
            .border_color(container_border)
            .bg(p.surface_bg)
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(
                div()
                    .px_3()
                    .py_2()
                    .bg(p.elevated_bg)
                    .border_b_1()
                    .border_color(p.border_subtle)
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(render_button(
                                p,
                                "dashboard-filters-toggle",
                                Some("dashboard-filters-toggle".to_string()),
                                toggle_label,
                                Some(IconName::SlidersHorizontal),
                                if self.filters_expanded || has_drawer_filters {
                                    ButtonVariant::Ink
                                } else {
                                    ButtonVariant::Secondary
                                },
                                ButtonSize::Sm,
                                false,
                                cx.listener(|this, _, _, cx| {
                                    this.toggle_filters_expanded(cx);
                                }),
                            ))
                            .when(!self.filters_expanded, |summary| {
                                summary
                                    .when_some(active_kind_label, |s, lbl| {
                                        s.child(render_tech_tag(p, lbl))
                                    })
                                    .when_some(active_loc_label, |s, lbl| {
                                        s.child(render_tech_tag(p, lbl))
                                    })
                            }),
                    )
                    .when(has_drawer_filters, |right| {
                        right.child(render_button(
                            p,
                            "dashboard-clear-drawer-filters",
                            None,
                            "Limpiar filtros",
                            Some(IconName::X),
                            ButtonVariant::Ghost,
                            ButtonSize::Sm,
                            false,
                            cx.listener(|this, _, _, cx| {
                                this.filters.item_kind = None;
                                this.filters.location_id = None;
                                cx.notify();
                            }),
                        ))
                    }),
            )
            .when(self.filters_expanded, |card| {
                card.child(
                    div()
                        .id("dashboard-filters-drawer")
                        .debug_selector(|| "dashboard-filters-drawer".to_string())
                        .px_3()
                        .py_2p5()
                        .border_b_1()
                        .border_color(p.border_subtle)
                        .bg(p.surface_bg)
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_4()
                        .child(kind_row)
                        .child(loc_row),
                )
            })
            .child(self.search_input.clone())
    }

    fn render_row(
        &self,
        p: WarehousePalette,
        row: &DashboardRowViewModel,
        is_last: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let badge = status_badge(row.stock_status);
        let (badge_tone, badge_icon) = match row.stock_status {
            StockStatus::OutOfStock => (StatusTone::Critical, IconName::XCircle),
            StockStatus::LowStock => (StatusTone::Warning, IconName::Warning),
            StockStatus::Ok => (StatusTone::Ok, IconName::CheckCircle),
        };

        let sku_text = row.sku.as_deref().unwrap_or("Sin SKU");
        let loc_text = row
            .location_name
            .as_deref()
            .unwrap_or("Sin ubicación asignada");
        let expiry_tag = if row.has_expired_batch {
            Some((StatusTone::Critical, IconName::XCircle, "Lote vencido"))
        } else if row.has_expiring_30d_batch {
            Some((StatusTone::Warning, IconName::Clock, "Vence ≤30d"))
        } else {
            None
        };

        let item_id = row.item_id;
        let location_id = row.location_id;
        let unit = unit_label_es(row.base_unit, row.folded_qty);
        let row_key = match location_id {
            Some(loc) => format!("row-{item_id}-{loc}"),
            None => format!("row-{item_id}-none"),
        };

        let minus_id = format!("{row_key}-minus");
        let plus_id = format!("{row_key}-plus");
        let add_batch_id = format!("{row_key}-add-batch");
        let detail_id = format!("{row_key}-detail");
        let has_open_item = self.on_open_item.is_some();
        let is_expirable = row.item_kind == ItemKind::ExpirableConsumable;
        let can_add_batch = self.data.permissions.can_use() && !self.data.locations.is_empty();

        div()
            .id(ElementId::Name(row_key.into()))
            .flex_shrink_0()
            .px_3()
            .py_2p5()
            .when(!is_last, |el| el.border_b_1().border_color(p.border_subtle))
            .bg(p.surface_bg)
            .hover(move |s| s.bg(p.elevated_bg))
            .flex()
            .items_center()
            .gap_3()
            // Col 1: ARTÍCULO (Name + SKU · Category)
            .child(
                div()
                    .flex_1()
                    .min_w(px(180.0))
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .child(
                        div()
                            .truncate()
                            .font_family(FONT_UI)
                            .text_size(px(TYPE_BODY))
                            .line_height(px(24.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(p.text_primary)
                            .child(row.name.clone()),
                    )
                    .child(
                        div()
                            .truncate()
                            .font_family(FONT_UI)
                            .font_features(tabular_nums())
                            .text_size(px(TYPE_CAPTION))
                            .line_height(px(20.0))
                            .text_color(p.text_muted)
                            .child(format!("{sku_text} · {}", row.category)),
                    ),
            )
            // Col 2: ESTADO (Traffic-light badge + optional expiry badge)
            .child(
                div()
                    .w(px(164.0))
                    .flex_shrink_0()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_1()
                    .child(render_status_badge(p, badge_tone, badge_icon, badge.label))
                    .when_some(expiry_tag, |col, (tone, ic, tag)| {
                        col.child(render_status_badge(p, tone, ic, tag))
                    }),
            )
            // Col 3: UBICACIÓN
            .child(
                div()
                    .w(px(140.0))
                    .flex_shrink_0()
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(icon(IconName::MapPin, 14.0, p.text_muted))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_family(FONT_UI)
                            .text_size(px(TYPE_CAPTION))
                            .line_height(px(20.0))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(p.text_secondary)
                            .child(loc_text.to_string()),
                    ),
            )
            // Col 4: EXISTENCIAS
            .child(
                div()
                    .w(px(132.0))
                    .flex_shrink_0()
                    .font_features(tabular_nums())
                    .flex()
                    .flex_col()
                    .items_end()
                    .child(
                        div()
                            .font_family(FONT_DISPLAY)
                            .text_size(px(TYPE_SUBHEADING))
                            .line_height(px(24.0))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(p.text_primary)
                            .child(format!("{} {unit}", row.folded_qty)),
                    )
                    .child(
                        div()
                            .font_family(FONT_UI)
                            .text_size(px(TYPE_CAPTION))
                            .line_height(px(20.0))
                            .text_color(p.text_muted)
                            .child(if row.item_total_folded_qty != row.folded_qty {
                                format!(
                                    "Total {} · Mín {} · Par {}",
                                    row.item_total_folded_qty,
                                    row.min_stock,
                                    row.par_level
                                )
                            } else {
                                format!("Mín {} · Par {}", row.min_stock, row.par_level)
                            }),
                    ),
            )
            // Col 5: ACCIONES (-1 / +1 or + Lote / Ficha)
            .child(
                div()
                    .w(px(228.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap_2()
                    .child(render_stepper_button(
                        p,
                        ElementId::Name(minus_id.clone().into()),
                        minus_id,
                        "-1",
                        false,
                        cx.listener(move |this, _, window, cx| {
                            this.trigger_quick_adjust(item_id, location_id, -1, window, cx);
                        }),
                    ))
                    .child(if is_expirable {
                        render_button(
                            p,
                            ElementId::Name(add_batch_id.clone().into()),
                            Some(add_batch_id),
                            "+ Lote",
                            None,
                            ButtonVariant::Ink,
                            ButtonSize::Sm,
                            !can_add_batch,
                            cx.listener(move |this, _, _, cx| {
                                this.open_batch_intake_for_row(item_id, location_id, cx);
                            }),
                        )
                        .into_any_element()
                    } else {
                        render_stepper_button(
                            p,
                            ElementId::Name(plus_id.clone().into()),
                            plus_id,
                            "+1",
                            true,
                            cx.listener(move |this, _, window, cx| {
                                this.trigger_quick_adjust(item_id, location_id, 1, window, cx);
                            }),
                        )
                        .into_any_element()
                    })
                    .when(has_open_item, |actions| {
                        actions.child(render_button(
                            p,
                            ElementId::Name(detail_id.clone().into()),
                            Some(detail_id),
                            "Ficha",
                            Some(IconName::ArrowRight),
                            ButtonVariant::Ghost,
                            ButtonSize::Sm,
                            false,
                            cx.listener(move |this, _, window, cx| {
                                if let Some(handler) = this.on_open_item.clone() {
                                    handler(item_id, window, cx);
                                }
                            }),
                        ))
                    }),
            )
    }
}

impl Focusable for DailyDashboardView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        if self.focus_target() == FocusTarget::Search {
            self.search_input.focus_handle(cx)
        } else if self.native_login_enabled
            && !self.auth_waiting_browser
            && !self.auth_selecting_workspace
            && self.workspace_choices.is_empty()
        {
            self.auth_identifier_input.focus_handle(cx)
        } else {
            self.focus_handle.clone()
        }
    }
}

impl Render for DailyDashboardView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.pending_search_focus {
            self.pending_search_focus = false;
            let fh = self.search_input.focus_handle(cx);
            window.focus(&fh, cx);
        } else if self.pending_auth_focus {
            self.pending_auth_focus = false;
            let show_native_form = self.auth_prompt_visible
                && self.native_login_enabled
                && !self.auth_waiting_browser
                && !self.auth_selecting_workspace
                && self.workspace_choices.is_empty();
            let fh = if show_native_form {
                if self.auth_password_input.read(cx).is_focused(window) {
                    self.auth_password_input.focus_handle(cx)
                } else {
                    self.auth_identifier_input.focus_handle(cx)
                }
            } else {
                self.focus_handle.clone()
            };
            window.focus(&fh, cx);
        }
        let p = active_palette(cx);
        let filtered = self.filtered_rows();
        let show_actionable_review = self.filters.alert_filter == AlertFilter::PendingReview
            && (!self.data.pending_review.is_empty() || !self.data.failed_media.is_empty());
        let review_notice = (!show_actionable_review
            && self.filters.alert_filter == AlertFilter::PendingReview
            && self.data.effective_pending_review_count() > 0)
            .then(|| {
                self.data.pending_review_summary.clone().unwrap_or_else(|| {
                    format!(
                        "Por revisar: {} operación(es) con conflicto o rechazo esperan conciliación al sincronizar.",
                        self.data.effective_pending_review_count()
                    )
                })
            });

        let mut list_rows = div()
            .id("dashboard-rows")
            .flex_shrink_0()
            .flex()
            .flex_col();

        let total_rows = filtered.len();
        if filtered.is_empty() {
            let empty_msg = if self.loading {
                "Cargando inventario local…"
            } else if self.fatal_error.is_some() {
                "No se pudo cargar la base de datos local."
            } else if self.filters.alert_filter == AlertFilter::PendingReview {
                "No hay artículos directamente ligados en «Por revisar»; revisa el aviso superior."
            } else {
                "No hay artículos que coincidan con los filtros activos."
            };
            let has_active_filters = self.filters != DashboardFilterState::default();
            let reset_cta = (!self.loading && self.fatal_error.is_none() && has_active_filters).then(|| {
                render_button(
                    p,
                    "dashboard-reset-filters",
                    None,
                    "Limpiar filtros",
                    Some(IconName::X),
                    ButtonVariant::Secondary,
                    ButtonSize::Sm,
                    false,
                    cx.listener(|this, _, window, cx| {
                        this.filters = DashboardFilterState::default();
                        this.table_pagination.page = 1;
                        this.search_input
                            .update(cx, |input, cx| input.set_value("", Some(window), cx));
                        cx.notify();
                    }),
                )
                .into_any_element()
            });
            let empty_detail = if self.loading || self.fatal_error.is_some() {
                None
            } else {
                Some("Ajusta la búsqueda, borra los filtros o escanea un código HID.".into())
            };
            list_rows = list_rows.child(render_empty_state_with_action(
                p,
                IconName::Package,
                empty_msg,
                empty_detail,
                reset_cta,
            ));
        } else {
            let range = self.table_pagination.slice_range(total_rows);
            let slice_len = range.len();
            for (local_idx, row) in filtered[range].iter().copied().enumerate() {
                list_rows =
                    list_rows.child(self.render_row(p, row, local_idx + 1 == slice_len, cx));
            }
        }

        let cols = [
            TableColumn::flex("ARTÍCULO", 180.0, TableAlign::Left),
            TableColumn::fixed("ESTADO", 164.0, TableAlign::Left),
            TableColumn::fixed("UBICACIÓN", 140.0, TableAlign::Left),
            TableColumn::fixed("EXISTENCIAS", 132.0, TableAlign::Right),
            TableColumn::fixed("ACCIONES", 228.0, TableAlign::Right),
        ];
        let table_content = div()
            .flex()
            .flex_col()
            .child(render_table_columns_header(p, &cols))
            .child(list_rows)
            .into_any_element();
        let on_size = self.on_page_size_change.clone();
        let table = render_table_shell(p, "dashboard-table-shell")
            .child(render_table_scroll_wrap(
                "dashboard-table-scroll",
                table_min_width_px(&cols, 0.0),
                table_content,
            ))
            .child(render_table_pagination(
                p,
                "dashboard-table-pagination",
                self.table_pagination,
                total_rows,
                cx.listener(move |this, page, _, cx| {
                    this.table_pagination.set_page(*page, total_rows);
                    cx.notify();
                }),
                cx.listener(move |this, size, window, cx| {
                    this.set_page_size(*size, cx);
                    if let Some(cb) = &on_size {
                        cb(*size, window, cx);
                    }
                }),
            ));

        let inline_modal = (!self.host_renders_modals && self.batch_intake_modal.read(cx).is_open())
            .then(|| self.batch_intake_modal.clone());

        div()
            .id("daily-dashboard-root")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_key_down))
            .relative()
            .size_full()
            .bg(p.app_bg)
            .font_family(FONT_UI)
            .text_color(p.text_primary)
            .child(
                div()
                    .id("daily-dashboard-scroll")
                    .size_full()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .p_5()
                    .child(self.render_header(p))
                    .when(self.auth_prompt_visible, |root| {
                        root.child(self.render_auth_panel(p, cx))
                    })
                    .child(self.render_alert_band(p, cx))
                    .child(self.render_filter_bar(p, cx))
                    .when_some(self.fatal_error.clone(), |root, msg| {
                        root.child(render_banner(
                            p,
                            None,
                            BannerTone::Critical,
                            IconName::XCircle,
                            msg,
                        ))
                    })
                    .when(show_actionable_review, |root| {
                        let review_total =
                            self.data.pending_review.len() + self.data.failed_media.len();
                        let on_review_size = self.on_page_size_change.clone();
                        root.child(render_review_panel(
                            p,
                            &self.data.pending_review,
                            &self.data.failed_media,
                            &self.reconciling_ids,
                            self.review_pagination,
                            cx.listener(move |this, page, _, cx| {
                                this.review_pagination.set_page(*page, review_total);
                                cx.notify();
                            }),
                            cx.listener(move |this, size, window, cx| {
                                this.set_page_size(*size, cx);
                                if let Some(cb) = &on_review_size {
                                    cb(*size, window, cx);
                                }
                            }),
                            cx,
                        ))
                    })
                    .when_some(review_notice, |root, notice| {
                        root.child(render_banner(
                            p,
                            None,
                            BannerTone::Warning,
                            IconName::Warning,
                            notice,
                        ))
                    })
                    .when(self.on_toast.is_none(), |root| {
                        root.when_some(self.feedback_banner.clone(), |root2, msg| {
                            root2.child(render_feedback_banner(p, None, msg))
                        })
                    })
                    .child(table),
            )
            .when_some(inline_modal, |root, modal| root.child(modal))
    }
}

fn recompute_stock_alert_counts(data: &mut DashboardData) {
    let mut seen_items: HashMap<Uuid, StockStatus> = HashMap::new();
    for row in &data.rows {
        seen_items.entry(row.item_id).or_insert(row.stock_status);
    }

    let mut out_of_stock = 0usize;
    let mut low_stock = 0usize;
    for status in seen_items.values() {
        match status {
            StockStatus::OutOfStock => out_of_stock += 1,
            StockStatus::LowStock => low_stock += 1,
            StockStatus::Ok => {}
        }
    }
    data.alerts.out_of_stock = out_of_stock;
    data.alerts.low_stock = low_stock;
}
