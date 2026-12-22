pub mod analytics_view;
pub mod catalog_view;
pub mod components;
pub mod cycle_count_view;
pub mod dashboard;
pub mod fonts;
pub mod hardware;
pub mod icons;
pub mod incidents_view;
pub mod item_detail;
pub mod navigation;
pub mod receiving_view;
pub mod restock_view;
pub mod review_panel;
pub mod theme;
pub mod workspace_admin_view;

pub use analytics_view::{
    AbcClassificationVm, AbcSkuRowVm, AnalyticsData, AnalyticsView, ApplyStarterTemplateHandler,
    RefreshAnalyticsHandler, ReplenishmentRecommendationVm, StarterTemplateProfileVm, WeeklyKpisVm,
    cost_coverage_below_100,
};

pub use catalog_view::{
    CatalogCategoryVm, CatalogData, CatalogFocusField, CatalogItemUomVm, CatalogItemVm,
    CatalogLocationVm, CatalogModal, CatalogSaveCategoryRequest, CatalogSaveItemRequest,
    CatalogSaveLocationRequest, CatalogSaveSupplierRequest, CatalogSupplierVm, CatalogTab,
    CatalogView, ItemWizardStep, OpenItemFromCatalogHandler, PickItemPhotoHandler,
    SaveCatalogCategoryHandler, SaveCatalogItemHandler, SaveCatalogLocationHandler,
    SaveCatalogSupplierHandler,
};
pub use components::{
    BannerTone, BatchIntakeModal, BatchIntakeModalOpenArgs, ButtonSize, ButtonVariant,
    ComboboxOption, DEFAULT_PAGE_SIZE, InputFilter,
    KpiClickHandler, MAX_ACTIVE_TOASTS, PAGE_SIZE_OPTIONS, PageSizeChangeHandler, PaginationState,
    SearchableCombobox,
    StatusTone, TableAlign, TableColumn, TextInput, TextInputStyle, ToastItem, ToastSink,
    ToastStore, ToastTone, clamp_char_boundary, content_byte_to_display_byte,
    display_byte_to_content_byte, emit_toast_deferred, filter_combobox_options,
    infer_feedback_tone, infer_toast_tone, is_paste_shortcut, next_char_boundary,
    normalize_feedback_message, offset_from_utf16, offset_to_utf16, previous_char_boundary,
    read_clipboard_sanitized,
    render_banner, render_button, render_copyable_text, render_count_pill,
    render_embedded_search_bar, render_empty_state, render_empty_state_with_action,
    render_feedback_banner, render_filter_chip, render_inline_text_input, render_kpi_tile,
    render_modal, render_numeric_input, render_page_header, render_search_bar,
    render_search_bar_plain, render_section_panel, render_section_panel_flush,
    render_segmented_tab, render_status_badge, render_stepper_button, render_table_columns_header,
    render_table_columns_header_with_inset, render_table_header, render_table_pagination,
    render_table_scroll_wrap, render_table_shell, render_tech_tag, render_text_field,
    render_toast_stack, table_min_width_px,
};
pub use cycle_count_view::{
    CycleCountBatchIntakeTarget, CycleCountData, CycleCountFocusField, CycleCountLineVm,
    CycleCountView, OpenBatchIntakeFromCountHandler, SelectCycleCountLocationHandler,
    SubmitCycleCountHandler, SubmitCycleCountLineVm, SubmitCycleCountRequest,
};
pub use dashboard::{
    AlertFilter, AuthCancelHandler, AuthStartHandler, ConflictDiscardHandler, ConflictRetryHandler,
    DailyDashboardView, DashboardAlertCounts, DashboardData, DashboardFilterState,
    DashboardLocationOption, DashboardRowViewModel, FocusTarget, HidKeyHandler, ItemSelectHandler,
    MediaRetryHandler, NativeLoginHandler, NativeLoginRequest, QuickAdjustHandler,
    QuickAdjustRequest, StatusBadge, WorkspaceOptionViewModel, WorkspaceSelectHandler,
    status_badge, unit_label_es,
};
pub use fonts::{FONT_DISPLAY, FONT_UI, embedded_font_buffers, register_embedded_fonts};
pub use hardware::{
    HardwareBridge, HardwareCapabilities, HardwareError, PhotoCaptureRequest, PhotoCaptureResult,
    PrintLabelRequest, ScanEvent,
};
pub use icons::{IconName, IconWeight, icon, icon_weighted};
pub use incidents_view::{
    CreateIncidentHandler, CreateIncidentRequest, IncidentFocusField, IncidentKindVm,
    IncidentModal, IncidentStatusVm, IncidentVm, IncidentsData, IncidentsView,
    PickIncidentPhotoHandler, ResolveIncidentHandler, ResolveIncidentRequest,
};
pub use item_detail::{
    BatchIntakeHandler, BatchIntakeRequest, FetchItemPhotoHandler, ItemDetailBackHandler,
    ItemDetailBatchVm, ItemDetailData, ItemDetailFocusField, ItemDetailLocationBalanceVm,
    ItemDetailModal, ItemDetailMovementVm, ItemDetailRfidTagVm, ItemDetailView,
    QuarantineBatchHandler, QuarantineBatchRequest, ReleaseBatchHandler, ReleaseBatchRequest,
    TransferOutHandler, TransferOutRequest, expiry_band_badge,
};
pub use navigation::{AppSection, NavGroup, render_sidebar, visible_sections};
pub use receiving_view::{
    OpenRestockFromReceivingHandler, ReceiveOrderLineRequest, ReceiveOrderRequest, ReceivingData,
    ReceivingFocusField, ReceivingInboxTab, ReceivingLineVm, ReceivingOrderVm, ReceivingSubView,
    ReceivingView, SubmitReceiveOrderHandler,
};
pub use restock_view::{
    CancelRestockOrderHandler, CancelRestockOrderRequest, OpenReceivingOrderHandler,
    RestockCatalogItemVm, RestockData, RestockFocusField, RestockOrderLineVm,
    RestockOrderStatusVm, RestockOrderVm, RestockSuggestionGroupVm, RestockSuggestionItemVm,
    RestockSupplierVm, RestockView, SaveRestockOrderHandler, SaveRestockOrderLineRequest,
    SaveRestockOrderRequest, SendRestockOrderHandler, SendRestockOrderRequest,
};
pub use review_panel::{
    ConflictDiscardRequest, FailedMediaViewModel, PendingReviewViewModel, conflict_badge,
    failed_media_badge, format_bytes_es,
};
pub use theme::{
    AppTheme, QUICK_ACTION_MIN_PX, RADIUS_CONTROL, RADIUS_PANEL, RADIUS_TAG,
    SIDEBAR_COLLAPSED_PX, SIDEBAR_EXPANDED_PX, TYPE_BODY, TYPE_CAPTION, TYPE_DISPLAY, TYPE_KPI,
    TYPE_SUBHEADING, TYPE_TITLE, ThemeMode, WarehousePalette, active_palette, active_theme,
    set_theme, tabular_nums, toggle_theme,
};
pub use workspace_admin_view::{
    AdminFocusField, AdminTab, CreateTokenHandler, CreateTokenRequest, CreatedIntegrationTokenVm,
    IntegrationTokenVm, LoadAdminOnlineHandler, LookupRfidEpcHandler, RevokeTokenHandler,
    RfidTagVm, SaveRfidTagHandler, SaveRfidTagRequest, UpdateMemberPermsHandler,
    UpdateMemberPermsRequest, WorkspaceAdminData, WorkspaceAdminView, WorkspaceMemberVm,
};

use gpui::{
    Context, IntoElement, ParentElement, Render, SharedString, Styled, Window, div, px,
};

/// Minimal root GPUI shell verified during Phase 1A before adding the daily board.
///
/// Source: https://gpui.rs/docs/concepts/overview/
pub struct MagatzemShell {
    title: SharedString,
    subtitle: SharedString,
}

impl MagatzemShell {
    #[must_use]
    pub fn new() -> Self {
        Self {
            title: "Magatzem".into(),
            subtitle: "Cliente offline-first de almacén — Señalética Industrial".into(),
        }
    }

    #[must_use]
    pub fn title(&self) -> &str {
        self.title.as_ref()
    }
}

impl Default for MagatzemShell {
    fn default() -> Self {
        Self::new()
    }
}

impl Render for MagatzemShell {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = active_palette(cx);
        div()
            .size_full()
            .flex()
            .flex_col()
            .justify_center()
            .items_center()
            .gap_2()
            .bg(p.app_bg)
            .font_family(FONT_UI)
            .text_color(p.text_primary)
            .child(icon(IconName::Warehouse, 32.0, p.accent_bg))
            .child(
                div()
                    .font_family(FONT_DISPLAY)
                    .text_size(px(TYPE_TITLE))
                    .line_height(px(28.0))
                    .font_weight(gpui::FontWeight::BOLD)
                    .child(self.title.clone()),
            )
            .child(
                div()
                    .text_size(px(TYPE_CAPTION))
                    .line_height(px(20.0))
                    .text_color(p.text_muted)
                    .child(self.subtitle.clone()),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{AppContext, VisualTestContext};

    // Source: https://gpui.rs/docs/concepts/testing/
    #[gpui::test]
    async fn renders_root_shell_in_window(cx: &mut gpui::TestAppContext) {
        let window = cx
            .update(|cx| cx.open_window(Default::default(), |_, cx| cx.new(|_| MagatzemShell::new())))
            .await
            .unwrap();

        let mut cx = VisualTestContext::from_window(window.into(), cx);
        let root = window.root(&mut cx).unwrap();
        let title = root.read_with(&cx, |shell, _| shell.title().to_string());
        assert_eq!(title, "Magatzem");
    }
}
