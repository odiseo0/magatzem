pub mod analytics_view;
pub mod catalog_view;
pub mod cycle_count_view;
pub mod dashboard;
pub mod hardware;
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
    CatalogData, CatalogFocusField, CatalogItemUomVm, CatalogItemVm, CatalogLocationVm,
    CatalogSaveItemRequest, CatalogSaveLocationRequest, CatalogSaveSupplierRequest,
    CatalogSupplierVm, CatalogTab, CatalogView, OpenItemFromCatalogHandler, PickItemPhotoHandler,
    SaveCatalogItemHandler, SaveCatalogLocationHandler, SaveCatalogSupplierHandler,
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
    MediaRetryHandler, QuickAdjustHandler, QuickAdjustRequest, StatusBadge,
    WorkspaceOptionViewModel, WorkspaceSelectHandler, status_badge, unit_label_es,
};
pub use hardware::{
    HardwareBridge, HardwareCapabilities, HardwareError, PhotoCaptureRequest, PhotoCaptureResult,
    PrintLabelRequest, ScanEvent,
};
pub use incidents_view::{
    CreateIncidentHandler, CreateIncidentRequest, IncidentFocusField, IncidentKindVm,
    IncidentStatusVm, IncidentVm, IncidentsData, IncidentsView, PickIncidentPhotoHandler,
    ResolveIncidentHandler, ResolveIncidentRequest,
};
pub use item_detail::{
    BatchIntakeHandler, BatchIntakeRequest, FetchItemPhotoHandler, ItemDetailBackHandler,
    ItemDetailBatchVm, ItemDetailData, ItemDetailFocusField, ItemDetailLocationBalanceVm,
    ItemDetailMovementVm, ItemDetailRfidTagVm, ItemDetailView, QuarantineBatchHandler,
    QuarantineBatchRequest, ReleaseBatchHandler, ReleaseBatchRequest, TransferOutHandler,
    TransferOutRequest, expiry_band_badge,
};
pub use navigation::{AppSection, render_navigation_bar, visible_sections};
pub use receiving_view::{
    ReceiveOrderLineRequest, ReceiveOrderRequest, ReceivingData, ReceivingFocusField,
    ReceivingLineVm, ReceivingOrderVm, ReceivingView, SubmitReceiveOrderHandler,
};
pub use restock_view::{
    OpenReceivingOrderHandler, RestockData, RestockFocusField, RestockOrderLineVm,
    RestockOrderStatusVm, RestockOrderVm, RestockSuggestionGroupVm, RestockSuggestionItemVm,
    RestockView, SaveRestockOrderHandler, SaveRestockOrderLineRequest, SaveRestockOrderRequest,
    SendRestockOrderHandler, SendRestockOrderRequest,
};
pub use review_panel::{
    ConflictDiscardRequest, FailedMediaViewModel, PendingReviewViewModel, conflict_badge,
    failed_media_badge, format_bytes_es,
};
pub use theme::{QUICK_ACTION_MIN_PX, WarehousePalette, tabular_nums};
pub use workspace_admin_view::{
    AdminFocusField, AdminTab, CreateTokenHandler, CreateTokenRequest, CreatedIntegrationTokenVm,
    IntegrationTokenVm, LoadAdminOnlineHandler, LookupRfidEpcHandler, RevokeTokenHandler,
    RfidTagVm, SaveRfidTagHandler, SaveRfidTagRequest, UpdateMemberPermsHandler,
    UpdateMemberPermsRequest, WorkspaceAdminData, WorkspaceAdminView, WorkspaceMemberVm,
};

use gpui::{
    Context, IntoElement, ParentElement, Render, SharedString, Styled, Window, div, rgb,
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
            subtitle: "Cliente offline-first de almacén — Fundación Fase 1".into(),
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
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .justify_center()
            .items_center()
            .gap_2()
            .bg(rgb(0x18181b))
            .text_color(rgb(0xf4f4f5))
            .child(div().text_2xl().child(self.title.clone()))
            .child(
                div()
                    .text_sm()
                    .text_color(rgb(0xa1a1aa))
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
