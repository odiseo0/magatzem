pub mod dashboard;
pub mod hardware;
pub mod theme;

pub use dashboard::{
    AlertFilter, DailyDashboardView, DashboardAlertCounts, DashboardData, DashboardFilterState,
    DashboardLocationOption, DashboardRowViewModel, HidKeyHandler, QuickAdjustHandler,
    QuickAdjustRequest, StatusBadge, status_badge, unit_label_es,
};
pub use hardware::{
    HardwareBridge, HardwareCapabilities, HardwareError, PhotoCaptureRequest, PhotoCaptureResult,
    PrintLabelRequest, ScanEvent,
};
pub use theme::{QUICK_ACTION_MIN_PX, WarehousePalette, tabular_nums};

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
