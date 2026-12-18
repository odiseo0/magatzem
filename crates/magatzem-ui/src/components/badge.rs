use gpui::{IntoElement, ParentElement, SharedString, Styled, div, px};

use crate::fonts::FONT_UI;
use crate::icons::{IconName, IconWeight, icon_weighted};
use crate::theme::{TYPE_CAPTION, WarehousePalette, tabular_nums};

/// Semantic status tone for badges and pill counters (`DESIGN.md`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusTone {
    Critical,
    Warning,
    Ok,
    Neutral,
    Accent,
}

impl StatusTone {
    #[must_use]
    pub const fn colors(self, p: WarehousePalette) -> (gpui::Rgba, gpui::Rgba, gpui::Rgba) {
        match self {
            Self::Critical => (p.critical_bg, p.critical_fg, p.critical_border),
            Self::Warning => (p.warning_bg, p.warning_fg, p.warning_border),
            Self::Ok => (p.ok_bg, p.ok_fg, p.ok_border),
            Self::Neutral => (p.elevated_bg, p.text_secondary, p.border_subtle),
            Self::Accent => (p.accent_soft_bg, p.accent_soft_fg, p.accent_bg),
        }
    }
}

/// Renders an industrial status badge combining a Phosphor icon and explicit text (never color alone).
pub fn render_status_badge(
    p: WarehousePalette,
    tone: StatusTone,
    icon_name: IconName,
    label: impl Into<SharedString>,
) -> impl IntoElement {
    let (bg, fg, border) = tone.colors(p);
    div()
        .flex_shrink_0()
        .px_2()
        .py_0p5()
        .rounded_xs()
        .border_1()
        .border_color(border)
        .bg(bg)
        .font_family(FONT_UI)
        .font_features(tabular_nums())
        .text_size(px(TYPE_CAPTION))
        .line_height(px(16.0))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(fg)
        .flex()
        .items_center()
        .gap_1()
        .child(icon_weighted(icon_name, IconWeight::Bold, 12.0, fg))
        .child(label.into())
}

/// Renders a technical metadata plate (e.g., SKU, role, unit, category) inspired by *Label Vectors*.
pub fn render_tech_tag(p: WarehousePalette, label: impl Into<SharedString>) -> impl IntoElement {
    div()
        .flex_shrink_0()
        .px_1p5()
        .py_0p5()
        .rounded_xs()
        .border_1()
        .border_color(p.border_subtle)
        .bg(p.elevated_bg)
        .font_family(FONT_UI)
        .font_features(tabular_nums())
        .text_size(px(TYPE_CAPTION))
        .line_height(px(16.0))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(p.text_secondary)
        .child(label.into())
}

/// Renders a tabular numeric counter pill (used in sidebar badges and alert counts).
pub fn render_count_pill(
    p: WarehousePalette,
    tone: StatusTone,
    count: usize,
) -> impl IntoElement {
    let (bg, fg, border) = tone.colors(p);
    div()
        .flex_shrink_0()
        .px_1p5()
        .py_0p5()
        .rounded_xs()
        .border_1()
        .border_color(border)
        .bg(bg)
        .font_family(FONT_UI)
        .font_features(tabular_nums())
        .text_size(px(TYPE_CAPTION))
        .line_height(px(16.0))
        .font_weight(gpui::FontWeight::BOLD)
        .text_color(fg)
        .child(count.to_string())
}
