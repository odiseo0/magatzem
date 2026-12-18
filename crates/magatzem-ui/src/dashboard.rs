use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui::prelude::FluentBuilder;
use gpui::{
    App, Context, ElementId, FocusHandle, Focusable, InteractiveElement, IntoElement, KeyDownEvent,
    ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};
use magatzem_core::{
    CountingUnit, ItemKind, StockStatus, StockThresholds, WorkspacePermissions, WorkspaceRole,
    derive_stock_status, suggested_restock_qty,
};
use uuid::Uuid;

use crate::review_panel::{
    ConflictDiscardRequest, FailedMediaViewModel, PendingReviewViewModel, render_review_panel,
};
use crate::theme::{QUICK_ACTION_MIN_PX, WarehousePalette, tabular_nums};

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
    palette: WarehousePalette,
    data: DashboardData,
    filters: DashboardFilterState,
    focus_target: FocusTarget,
    auth_prompt_visible: bool,
    auth_waiting_browser: bool,
    auth_error: Option<SharedString>,
    workspace_choices: Vec<WorkspaceOptionViewModel>,
    reconciling_ids: HashSet<Uuid>,
    loading: bool,
    fatal_error: Option<SharedString>,
    feedback_banner: Option<SharedString>,
    on_adjust: Option<QuickAdjustHandler>,
    on_hid_key: Option<HidKeyHandler>,
    on_retry_conflict: Option<ConflictRetryHandler>,
    on_discard_conflict: Option<ConflictDiscardHandler>,
    on_retry_failed_media: Option<MediaRetryHandler>,
    on_auth_start: Option<AuthStartHandler>,
    on_auth_cancel: Option<AuthCancelHandler>,
    on_workspace_select: Option<WorkspaceSelectHandler>,
    on_open_item: Option<ItemSelectHandler>,
}

impl DailyDashboardView {
    /// Creates a new Daily Status Dashboard view with initial data.
    #[must_use]
    pub fn new(data: DashboardData, cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            palette: WarehousePalette::dark(),
            data,
            filters: DashboardFilterState::default(),
            focus_target: FocusTarget::Search,
            auth_prompt_visible: false,
            auth_waiting_browser: false,
            auth_error: None,
            workspace_choices: Vec::new(),
            reconciling_ids: HashSet::new(),
            loading: false,
            fatal_error: None,
            feedback_banner: None,
            on_adjust: None,
            on_hid_key: None,
            on_retry_conflict: None,
            on_discard_conflict: None,
            on_retry_failed_media: None,
            on_auth_start: None,
            on_auth_cancel: None,
            on_workspace_select: None,
            on_open_item: None,
        }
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

    /// Shows the goauthentik session panel (with optional Spanish reason/message).
    pub fn show_auth_prompt(&mut self, message: Option<SharedString>, cx: &mut Context<Self>) {
        self.loading = false;
        self.auth_prompt_visible = true;
        self.auth_waiting_browser = false;
        self.auth_error = message;
        self.workspace_choices.clear();
        self.focus_target = FocusTarget::AuthPanel;
        cx.notify();
    }

    /// Hides the goauthentik session panel and returns focus to search/HID scanning.
    pub fn hide_auth_prompt(&mut self, cx: &mut Context<Self>) {
        self.auth_prompt_visible = false;
        self.auth_waiting_browser = false;
        self.auth_error = None;
        self.workspace_choices.clear();
        self.focus_target = FocusTarget::Search;
        cx.notify();
    }

    /// Updates whether the desktop client is currently waiting for the browser OIDC callback.
    pub fn set_auth_waiting_browser(&mut self, waiting: bool, cx: &mut Context<Self>) {
        self.loading = false;
        self.auth_prompt_visible = true;
        self.auth_waiting_browser = waiting;
        if waiting {
            self.auth_error = None;
            self.workspace_choices.clear();
        }
        self.focus_target = FocusTarget::AuthPanel;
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
        self.auth_error = None;
        self.workspace_choices = choices;
        self.focus_target = FocusTarget::AuthPanel;
        cx.notify();
    }

    /// Updates an authentication error while keeping the goauthentik panel interactive.
    pub fn set_auth_error(&mut self, message: Option<SharedString>, cx: &mut Context<Self>) {
        self.auth_prompt_visible = true;
        self.auth_waiting_browser = false;
        self.auth_error = message;
        self.focus_target = FocusTarget::AuthPanel;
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

    /// Returns active workspace choices awaiting operator selection.
    #[must_use]
    pub fn workspace_choices(&self) -> &[WorkspaceOptionViewModel] {
        &self.workspace_choices
    }

    /// Triggers initiating the goauthentik browser sign-in flow.
    pub fn trigger_start_auth(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.auth_waiting_browser {
            return false;
        }
        self.auth_waiting_browser = true;
        self.auth_error = None;
        self.workspace_choices.clear();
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
        self.auth_waiting_browser = true;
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
        self.fatal_error = message;
        cx.notify();
    }

    /// Returns the active fatal startup error banner, if any.
    #[must_use]
    pub fn fatal_error(&self) -> Option<&str> {
        self.fatal_error.as_deref()
    }

    /// Sets or clears a visible feedback/error banner.
    pub fn set_feedback(&mut self, message: Option<SharedString>, cx: &mut Context<Self>) {
        self.feedback_banner = message;
        cx.notify();
    }

    /// Updates the text search query (SKU, barcode, name, category, or location).
    pub fn set_search_query(&mut self, query: impl Into<String>, cx: &mut Context<Self>) {
        self.filters.search_query = query.into();
        cx.notify();
    }

    /// Updates the active location filter (`None` shows all locations).
    pub fn set_location_filter(&mut self, location_id: Option<Uuid>, cx: &mut Context<Self>) {
        self.filters.location_id = location_id;
        cx.notify();
    }

    /// Updates the active `ItemKind` filter (`None` shows all kinds).
    pub fn set_item_kind_filter(&mut self, item_kind: Option<ItemKind>, cx: &mut Context<Self>) {
        self.filters.item_kind = item_kind;
        cx.notify();
    }

    /// Updates or toggles the active top-band alert filter.
    pub fn set_alert_filter(&mut self, alert_filter: AlertFilter, cx: &mut Context<Self>) {
        if self.filters.alert_filter == alert_filter && alert_filter != AlertFilter::All {
            self.filters.alert_filter = AlertFilter::All;
        } else {
            self.filters.alert_filter = alert_filter;
        }
        cx.notify();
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
            self.feedback_banner =
                Some("Solo se permiten ajustes rápidos de -1 o +1 desde el tablero.".into());
            cx.notify();
            return false;
        }

        let Some(location_id) = location_id else {
            self.feedback_banner =
                Some("Asigna una ubicación al artículo antes de registrar movimientos.".into());
            cx.notify();
            return false;
        };

        let Some(target_idx) = self
            .data
            .rows
            .iter()
            .position(|r| r.item_id == item_id && r.location_id == Some(location_id))
        else {
            self.feedback_banner = Some("Artículo o ubicación no encontrado en el tablero.".into());
            cx.notify();
            return false;
        };

        if qty_delta > 0 && self.data.rows[target_idx].item_kind == ItemKind::ExpirableConsumable {
            self.feedback_banner = Some(
                "Los consumibles caducables requieren lote y fecha de caducidad para ingresos (+1)."
                    .into(),
            );
            cx.notify();
            return false;
        }

        let current_folded = i64::from(self.data.rows[target_idx].folded_qty);
        let next_folded_i64 = current_folded + i64::from(qty_delta);
        if next_folded_i64 < 0 {
            self.feedback_banner = Some(
                format!(
                    "Saldo insuficiente en '{}': no puede quedar por debajo de 0.",
                    self.data.rows[target_idx].name
                )
                .into(),
            );
            cx.notify();
            return false;
        }

        if next_folded_i64 > i64::from(magatzem_core::MAX_BASE_QTY) {
            self.feedback_banner = Some("El ajuste excede el límite máximo entero permitido.".into());
            cx.notify();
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
        if self.focus_target() != FocusTarget::Search {
            self.handle_auth_panel_key_down(event, window, cx);
            return;
        }

        if let Some(hid) = &self.on_hid_key
            && let Some(scanned) = hid(event)
        {
            self.filters.search_query = scanned;
            self.feedback_banner = None;
            cx.notify();
            return;
        }

        if (event.keystroke.modifiers.control
            || event.keystroke.modifiers.alt
            || event.keystroke.modifiers.platform)
            && !event.prefer_character_input
        {
            return;
        }

        if event.keystroke.key.eq_ignore_ascii_case("backspace") {
            if self.filters.search_query.pop().is_some() {
                cx.notify();
            }
            return;
        }

        if event.keystroke.key.eq_ignore_ascii_case("escape") {
            self.filters.search_query.clear();
            self.feedback_banner = None;
            cx.notify();
            return;
        }

        if let Some(ch) = single_printable_char(event.keystroke.key_char.as_deref()) {
            self.filters.search_query.push(ch);
            cx.notify();
        }
    }

    fn handle_auth_panel_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.key.eq_ignore_ascii_case("enter") {
            if !self.auth_waiting_browser && self.workspace_choices.is_empty() {
                self.trigger_start_auth(window, cx);
            }
            return;
        }

        if event.keystroke.key.eq_ignore_ascii_case("escape") {
            if self.auth_waiting_browser {
                self.trigger_cancel_auth(window, cx);
            } else {
                self.set_focus_target(FocusTarget::Search, cx);
            }
        }
    }

    fn render_auth_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let panel_border = if self.focus_target() == FocusTarget::AuthPanel {
            p.border_active
        } else {
            p.border_subtle
        };

        let hint = if !self.workspace_choices.is_empty() {
            "Elige el almacén a sincronizar"
        } else if self.auth_waiting_browser {
            "Completa el acceso en tu navegador"
        } else {
            "Autenticación segura vía goauthentik (PKCE)"
        };

        let mut panel = div()
            .id("auth-panel")
            .debug_selector(|| "auth-panel".to_string())
            .p_3()
            .rounded_md()
            .border_1()
            .border_color(panel_border)
            .bg(p.surface_bg)
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(p.text_primary)
                            .child("🔑 Sesión con Authentik"),
                    )
                    .child(div().text_xs().text_color(p.text_muted).child(hint)),
            )
            .when_some(self.auth_error.clone(), |el, err| {
                el.child(
                    div()
                        .px_2()
                        .py_1()
                        .rounded_sm()
                        .border_1()
                        .border_color(p.banner_border)
                        .bg(p.banner_bg)
                        .text_xs()
                        .text_color(p.critical_fg)
                        .child(format!("✕ {err}")),
                )
            });

        if !self.workspace_choices.is_empty() {
            let mut choices_row = div().flex().flex_wrap().items_center().gap_2();
            for opt in &self.workspace_choices {
                let ws_id = opt.workspace_id;
                let choice_id = format!("ws-choice-{ws_id}");
                let choice_selector = choice_id.clone();
                let label = format!("🏢 {} · {}", opt.name, opt.role_label);
                choices_row = choices_row.child(
                    div()
                        .id(ElementId::Name(choice_id.into()))
                        .debug_selector(move || choice_selector.clone())
                        .min_h(px(QUICK_ACTION_MIN_PX))
                        .px_3()
                        .rounded_md()
                        .border_1()
                        .border_color(p.border_active)
                        .bg(p.elevated_bg)
                        .text_sm()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(p.text_primary)
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.trigger_select_workspace(ws_id, window, cx);
                        }))
                        .child(label),
                );
            }
            panel = panel
                .child(
                    div()
                        .text_xs()
                        .text_color(p.text_primary)
                        .child("Selecciona un almacén activo:"),
                )
                .child(choices_row);
        } else if self.auth_waiting_browser {
            panel = panel.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .px_2()
                            .py_1()
                            .rounded_sm()
                            .bg(p.warning_bg)
                            .text_xs()
                            .text_color(p.warning_fg)
                            .child("◷ Esperando confirmación en el navegador…"),
                    )
                    .child(
                        div()
                            .id("auth-cancel-btn")
                            .debug_selector(|| "auth-cancel-btn".to_string())
                            .min_h(px(QUICK_ACTION_MIN_PX))
                            .px_4()
                            .rounded_md()
                            .border_1()
                            .border_color(p.banner_border)
                            .bg(p.critical_bg)
                            .text_sm()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(p.critical_fg)
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.trigger_cancel_auth(window, cx);
                            }))
                            .child("✕ Cancelar"),
                    ),
            );
        } else {
            panel = panel.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .id("auth-start-btn")
                            .debug_selector(|| "auth-start-btn".to_string())
                            .min_h(px(QUICK_ACTION_MIN_PX))
                            .px_4()
                            .rounded_md()
                            .border_1()
                            .border_color(p.border_active)
                            .bg(p.accent_bg)
                            .text_sm()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(p.accent_fg)
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.trigger_start_auth(window, cx);
                            }))
                            .child("🔑 Iniciar sesión con Authentik"),
                    ),
            );
        }

        panel
    }

    fn render_header(&self) -> impl IntoElement {
        let p = self.palette;
        let ws_title = if self.data.workspace_name.trim().is_empty() {
            "Tablero de Estado Diario".to_string()
        } else {
            format!("Tablero de Estado Diario — {}", self.data.workspace_name)
        };

        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_xl()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(p.text_primary)
                            .child(ws_title),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.text_muted)
                            .child("Operación local-first · ajusta existencias con -1 / +1 o lector HID"),
                    ),
            )
    }

    fn render_alert_band(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let alerts = self.data.alerts;
        let (expiring_bg, expiring_fg) = if alerts.expiring_30d > 0 {
            (p.warning_bg, p.warning_fg)
        } else {
            (p.elevated_bg, p.text_primary)
        };

        let mut band = div()
            .flex()
            .flex_wrap()
            .gap_3()
            .child(self.render_alert_card(
                "alert-out-of-stock",
                "✕",
                "Agotados",
                alerts.out_of_stock,
                AlertFilter::OutOfStock,
                p.critical_bg,
                p.critical_fg,
                cx,
            ))
            .child(self.render_alert_card(
                "alert-low-stock",
                "▲",
                "Bajo mínimo",
                alerts.low_stock,
                AlertFilter::LowStock,
                p.warning_bg,
                p.warning_fg,
                cx,
            ));

        if alerts.expired > 0 {
            band = band.child(self.render_alert_card(
                "alert-expired",
                "✕",
                "Vencidos",
                alerts.expired,
                AlertFilter::Expired,
                p.critical_bg,
                p.critical_fg,
                cx,
            ));
        }

        band = band.child(self.render_alert_card(
            "alert-expiring-30d",
            "◷",
            "Por vencer 30d",
            alerts.expiring_30d,
            AlertFilter::Expiring30d,
            expiring_bg,
            expiring_fg,
            cx,
        ));

        // Silent sync policy: surface «Por revisar» only when conflicts or failed media exist.
        let pending_review_count = self.data.effective_pending_review_count();
        if pending_review_count > 0 {
            band = band.child(self.render_alert_card(
                "alert-pending-review",
                "!",
                "Por revisar",
                pending_review_count,
                AlertFilter::PendingReview,
                p.critical_bg,
                p.critical_fg,
                cx,
            ));
        }

        band
    }

    #[allow(clippy::too_many_arguments)]
    fn render_alert_card(
        &self,
        id: &'static str,
        icon: &'static str,
        label: &'static str,
        count: usize,
        filter: AlertFilter,
        bg: gpui::Rgba,
        fg: gpui::Rgba,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = self.palette;
        let active = self.filters.alert_filter == filter;
        let border = if active { p.border_active } else { p.border_subtle };
        let label_text = if active {
            format!("● {label}")
        } else {
            label.to_string()
        };

        div()
            .id(id)
            .debug_selector(move || id.to_string())
            .min_w(px(155.0))
            .min_h(px(QUICK_ACTION_MIN_PX))
            .px_3()
            .py_2()
            .rounded_md()
            .border_2()
            .border_color(border)
            .bg(bg)
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.set_alert_filter(filter, cx);
            }))
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_sm()
                    .text_color(fg)
                    .child(icon)
                    .child(label_text),
            )
            .child(
                div()
                    .text_lg()
                    .font_weight(gpui::FontWeight::BOLD)
                    .font_features(tabular_nums())
                    .text_color(fg)
                    .child(count.to_string()),
            )
    }

    fn render_filter_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let search_text = if self.filters.search_query.is_empty() {
            "Buscar por nombre, SKU, código o ubicación (teclea o escanea)...".to_string()
        } else {
            self.filters.search_query.clone()
        };
        let search_color = if self.filters.search_query.is_empty() {
            p.text_muted
        } else {
            p.text_primary
        };

        let mut kind_row = div().flex().flex_wrap().items_center().gap_2();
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
            kind_row = kind_row.child(self.render_filter_chip(
                ElementId::Name(id.into()),
                label,
                active,
                cx.listener(move |this, _, _, cx| {
                    this.set_item_kind_filter(kind, cx);
                }),
            ));
        }

        let mut loc_row = div().flex().flex_wrap().items_center().gap_2().child(
            self.render_filter_chip(
                ElementId::Name("loc-all".into()),
                "Todas las ubicaciones",
                self.filters.location_id.is_none(),
                cx.listener(|this, _, _, cx| {
                    this.set_location_filter(None, cx);
                }),
            ),
        );
        for loc in &self.data.locations {
            let loc_id = loc.id;
            let active = self.filters.location_id == Some(loc_id);
            loc_row = loc_row.child(self.render_filter_chip(
                ElementId::Name(format!("loc-{loc_id}").into()),
                loc.name.clone(),
                active,
                cx.listener(move |this, _, _, cx| {
                    this.set_location_filter(Some(loc_id), cx);
                }),
            ));
        }

        let search_border = if self.focus_target() == FocusTarget::Search && self.auth_prompt_visible {
            p.border_active
        } else {
            p.border_subtle
        };

        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .id("search-filter-box")
                    .min_h(px(44.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_3()
                    .py_1()
                    .rounded_md()
                    .border_1()
                    .border_color(search_border)
                    .bg(p.surface_bg)
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.set_focus_target(FocusTarget::Search, cx);
                    }))
                    .child(div().text_sm().text_color(search_color).child(search_text))
                    .when(!self.filters.search_query.is_empty(), |row| {
                        row.child(
                            div()
                                .id("clear-search")
                                .min_h(px(QUICK_ACTION_MIN_PX))
                                .px_3()
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_sm()
                                .bg(p.elevated_bg)
                                .text_xs()
                                .text_color(p.text_primary)
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.set_search_query("", cx);
                                }))
                                .child("Limpiar"),
                        )
                    }),
            )
            .child(kind_row)
            .child(loc_row)
    }

    fn render_filter_chip(
        &self,
        id: ElementId,
        label: impl Into<SharedString>,
        active: bool,
        on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    ) -> impl IntoElement {
        let p = self.palette;
        let bg = if active { p.accent_bg } else { p.surface_bg };
        let fg = if active { p.accent_fg } else { p.text_muted };
        let border = if active { p.border_active } else { p.border_subtle };
        let label_text = if active {
            format!("✓ {}", label.into())
        } else {
            label.into().to_string()
        };

        div()
            .id(id)
            .min_h(px(QUICK_ACTION_MIN_PX))
            .px_3()
            .flex()
            .items_center()
            .justify_center()
            .rounded_md()
            .border_2()
            .border_color(border)
            .bg(bg)
            .text_xs()
            .text_color(fg)
            .cursor_pointer()
            .on_click(on_click)
            .child(label_text)
    }

    fn render_row(&self, row: &DashboardRowViewModel, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let badge = status_badge(row.stock_status);
        let (badge_bg, badge_fg) = match row.stock_status {
            StockStatus::OutOfStock => (p.critical_bg, p.critical_fg),
            StockStatus::LowStock => (p.warning_bg, p.warning_fg),
            StockStatus::Ok => (p.ok_bg, p.ok_fg),
        };

        let sku_text = row.sku.as_deref().unwrap_or("Sin SKU");
        let loc_text = row
            .location_name
            .as_deref()
            .unwrap_or("Sin ubicación asignada");
        let expiry_tag = if row.has_expired_batch {
            Some(("✕ Lote vencido", p.critical_bg, p.critical_fg))
        } else if row.has_expiring_30d_batch {
            Some(("◷ Vence ≤30d", p.warning_bg, p.warning_fg))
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
        let detail_id = format!("{row_key}-detail");
        let minus_selector = minus_id.clone();
        let plus_selector = plus_id.clone();
        let detail_selector = detail_id.clone();
        let has_open_item = self.on_open_item.is_some();

        div()
            .id(ElementId::Name(row_key.clone().into()))
            .px_3()
            .py_2()
            .rounded_md()
            .border_1()
            .border_color(p.border_subtle)
            .bg(p.surface_bg)
            .flex()
            .items_center()
            .justify_between()
            .gap_4()
            // Left: Identity, location, and text+icon traffic-light status (Serial Position + Von Restorff).
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .min_w(px(280.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(p.text_primary)
                                    .child(row.name.clone()),
                            )
                            .child(
                                div()
                                    .px_2()
                                    .py_0p5()
                                    .rounded_sm()
                                    .bg(badge_bg)
                                    .text_xs()
                                    .text_color(badge_fg)
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .child(badge.icon)
                                    .child(badge.label),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .text_xs()
                            .text_color(p.text_muted)
                            .child(format!("{sku_text} · {loc_text} · {}", row.category))
                            .when_some(expiry_tag, |meta, (tag, tag_bg, tag_fg)| {
                                meta.child(
                                    div()
                                        .px_1p5()
                                        .rounded_sm()
                                        .bg(tag_bg)
                                        .text_color(tag_fg)
                                        .child(tag),
                                )
                            }),
                    ),
            )
            // Center-right: Folded quantity and min/par thresholds with tabular-nums.
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_4()
                    .font_features(tabular_nums())
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_end()
                            .child(
                                div()
                                    .text_lg()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(p.text_primary)
                                    .child(format!("{} {unit}", row.folded_qty)),
                            )
                            .child(
                                div()
                                    .text_xs()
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
                    // Far right: Ergonomic >= 36px -1 / +1 controls (Fitts's Law).
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .id(ElementId::Name(minus_id.into()))
                                    .debug_selector(move || minus_selector.clone())
                                    .min_w(px(QUICK_ACTION_MIN_PX))
                                    .min_h(px(QUICK_ACTION_MIN_PX))
                                    .px_2()
                                    .rounded_md()
                                    .border_1()
                                    .border_color(p.border_subtle)
                                    .bg(p.elevated_bg)
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(p.text_primary)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.trigger_quick_adjust(
                                            item_id,
                                            location_id,
                                            -1,
                                            window,
                                            cx,
                                        );
                                    }))
                                    .child("-1"),
                            )
                            .child(
                                div()
                                    .id(ElementId::Name(plus_id.into()))
                                    .debug_selector(move || plus_selector.clone())
                                    .min_w(px(QUICK_ACTION_MIN_PX))
                                    .min_h(px(QUICK_ACTION_MIN_PX))
                                    .px_2()
                                    .rounded_md()
                                    .border_1()
                                    .border_color(p.border_active)
                                    .bg(p.accent_bg)
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(p.accent_fg)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.trigger_quick_adjust(
                                            item_id,
                                            location_id,
                                            1,
                                            window,
                                            cx,
                                        );
                                    }))
                                    .child("+1"),
                            )
                            .when(has_open_item, |actions| {
                                actions.child(
                                    div()
                                        .id(ElementId::Name(detail_id.into()))
                                        .debug_selector(move || detail_selector.clone())
                                        .min_h(px(QUICK_ACTION_MIN_PX))
                                        .px_2p5()
                                        .rounded_md()
                                        .border_1()
                                        .border_color(p.border_subtle)
                                        .bg(p.surface_bg)
                                        .text_xs()
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(p.text_primary)
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            if let Some(handler) = this.on_open_item.clone() {
                                                handler(item_id, window, cx);
                                            }
                                        }))
                                        .child("Ficha →"),
                                )
                            }),
                    ),
            )
    }
}

impl Focusable for DailyDashboardView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for DailyDashboardView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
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

        let mut list = div()
            .id("dashboard-rows")
            .flex_1()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_2();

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
            list = list.child(
                div()
                    .p_4()
                    .rounded_md()
                    .border_1()
                    .border_color(p.border_subtle)
                    .bg(p.surface_bg)
                    .text_sm()
                    .text_color(p.text_muted)
                    .child(empty_msg),
            );
        } else {
            for row in filtered {
                list = list.child(self.render_row(row, cx));
            }
        }

        div()
            .id("daily-dashboard-root")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_key_down))
            .size_full()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .bg(p.app_bg)
            .text_color(p.text_primary)
            .child(self.render_header())
            .when(self.auth_prompt_visible, |root| {
                root.child(self.render_auth_panel(cx))
            })
            .child(self.render_alert_band(cx))
            .child(self.render_filter_bar(cx))
            .when_some(self.fatal_error.clone(), |root, msg| {
                root.child(
                    div()
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .border_1()
                        .border_color(p.banner_border)
                        .bg(p.banner_bg)
                        .font_features(tabular_nums())
                        .text_sm()
                        .text_color(p.critical_fg)
                        .child(format!("✕ {msg}")),
                )
            })
            .when(show_actionable_review, |root| {
                root.child(render_review_panel(
                    p,
                    &self.data.pending_review,
                    &self.data.failed_media,
                    &self.reconciling_ids,
                    cx,
                ))
            })
            .when_some(review_notice, |root, notice| {
                root.child(
                    div()
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .border_1()
                        .border_color(p.warning_fg)
                        .bg(p.warning_bg)
                        .font_features(tabular_nums())
                        .text_sm()
                        .text_color(p.warning_fg)
                        .child(format!("▲ {notice}")),
                )
            })
            .when_some(self.feedback_banner.clone(), |root, msg| {
                root.child(
                    div()
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .border_1()
                        .border_color(p.banner_border)
                        .bg(p.banner_bg)
                        .font_features(tabular_nums())
                        .text_sm()
                        .text_color(p.critical_fg)
                        .child(format!("✕ {msg}")),
                )
            })
            .child(list)
    }
}

fn single_printable_char(key_char: Option<&str>) -> Option<char> {
    let text = key_char?;
    let mut chars = text.chars();
    match (chars.next(), chars.next()) {
        (Some(ch), None) if !ch.is_control() => Some(ch),
        _ => None,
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
