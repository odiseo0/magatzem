use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, Div, ElementId, InteractiveElement, IntoElement, ParentElement, SharedString,
    Stateful, StatefulInteractiveElement, Styled, div, px,
};

use crate::fonts::{FONT_DISPLAY, FONT_UI};
use crate::icons::{IconName, IconWeight, icon, icon_weighted};
use crate::theme::{
    TYPE_BODY, TYPE_CAPTION, TYPE_SUBHEADING, TYPE_TITLE, WarehousePalette, tabular_nums,
};

/// Tone for full-width contextual banners (`BannerTone`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BannerTone {
    Critical,
    Warning,
    Ok,
    Info,
}

/// Infers semantic [`BannerTone`] and [`IconName`] from a Spanish/domain feedback message.
///
/// Errors are matched before success keywords so messages like `"No se pudo guardar..."`
/// always classify as [`BannerTone::Critical`].
#[must_use]
pub fn infer_feedback_tone(message: &str) -> (BannerTone, IconName) {
    let lower = message.to_lowercase();
    const OFFLINE_WARNING_MARKERS: &[&str] = &["sin conexión", "no hay conexión"];
    if OFFLINE_WARNING_MARKERS.iter().any(|m| lower.contains(m)) {
        return (BannerTone::Warning, IconName::Warning);
    }

    const ERROR_MARKERS: &[&str] = &[
        "no se pudo",
        "no se puede",
        "error",
        "inválid",
        "invalid",
        "insuficiente",
        "sin permiso",
        "falló",
        "obligatori",
        "bloquead",
        "rechazad",
        "rechazó",
        "negativo",
        "excede",
        "requiere ",
        "requieren ",
        "ninguna ",
        "falta ",
        "solo se pueden",
        "solo se permiten",
        "solo el propietario",
        "debe ser",
        "deben ser",
        "ya existe",
        "selecciona ",
        "ingresa ",
        "asigna ",
        "incluye al menos",
        "no hay ",
        "no está",
        "no encontrado",
        "no disponible",
        "no tienes permiso",
        "denegad",
        "revocad",
        "desactualizad",
    ];
    if ERROR_MARKERS.iter().any(|m| lower.contains(m)) {
        return (BannerTone::Critical, IconName::XCircle);
    }

    const SUCCESS_MARKERS: &[&str] = &[
        "guardad",
        "registrad",
        "confirmad",
        "actualizad",
        "enviad",
        "copiad",
        "liberad",
        "cread",
        "aplicad",
        "escanead",
        "completad",
        "resuelt",
        "descartad",
        "ocult",
        "puesto en cuarentena",
    ];
    if SUCCESS_MARKERS.iter().any(|m| lower.contains(m)) {
        return (BannerTone::Ok, IconName::CheckCircle);
    }

    const WARNING_MARKERS: &[&str] = &[
        "solo lectura",
        "pendiente",
        "cuarentena",
        "caduc",
        "vencid",
        "atención",
    ];
    if WARNING_MARKERS.iter().any(|m| lower.contains(m)) {
        return (BannerTone::Warning, IconName::Warning);
    }

    (BannerTone::Info, IconName::Info)
}

/// Renders a semantic feedback banner inferring tone and Phosphor icon from `message`.
pub fn render_feedback_banner(
    p: WarehousePalette,
    debug_selector: Option<String>,
    message: impl Into<SharedString>,
) -> Div {
    let msg: SharedString = message.into();
    let (tone, icon_name) = infer_feedback_tone(msg.as_ref());
    render_banner(p, debug_selector, tone, icon_name, msg)
}

/// Renders a clean industrial page header (`Barlow 24 px` title + `12 px` subtitle + optional trailing actions).
pub fn render_page_header(
    p: WarehousePalette,
    title: impl Into<SharedString>,
    subtitle: Option<SharedString>,
    trailing: Option<AnyElement>,
) -> impl IntoElement {
    div()
        .flex_shrink_0()
        .pb_3()
        .border_b_1()
        .border_color(p.border_subtle)
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_3()
        .child(
            div()
                .flex()
                .flex_col()
                .gap_0p5()
                .child(
                    div()
                        .font_family(FONT_DISPLAY)
                        .text_size(px(TYPE_TITLE))
                        .line_height(px(28.0))
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(p.text_primary)
                        .child(title.into()),
                )
                .when_some(subtitle, |col, sub| {
                    col.child(
                        div()
                            .max_w(px(520.0))
                            .font_family(FONT_UI)
                            .text_size(px(TYPE_CAPTION))
                            .line_height(px(20.0))
                            .text_color(p.text_muted)
                            .child(sub),
                    )
                }),
        )
        .when_some(trailing, |row, el| row.child(el))
}

/// Renders a framed industrial section panel (`1 px` subtle border, crisp header bar, `rounded_md` = `6 px`).
pub fn render_section_panel(
    p: WarehousePalette,
    id: impl Into<ElementId>,
    debug_selector: Option<String>,
    title: impl Into<SharedString>,
    subtitle: Option<SharedString>,
    header_right: Option<AnyElement>,
    body: AnyElement,
) -> Stateful<Div> {
    render_section_panel_inner(p, id, debug_selector, title, subtitle, header_right, body, true)
}

/// Renders a section panel whose body sits flush edge-to-edge without inner padding (avoids double borders when embedding table rows).
pub fn render_section_panel_flush(
    p: WarehousePalette,
    id: impl Into<ElementId>,
    debug_selector: Option<String>,
    title: impl Into<SharedString>,
    subtitle: Option<SharedString>,
    header_right: Option<AnyElement>,
    body: AnyElement,
) -> Stateful<Div> {
    render_section_panel_inner(p, id, debug_selector, title, subtitle, header_right, body, false)
}

#[allow(clippy::too_many_arguments)]
fn render_section_panel_inner(
    p: WarehousePalette,
    id: impl Into<ElementId>,
    debug_selector: Option<String>,
    title: impl Into<SharedString>,
    subtitle: Option<SharedString>,
    header_right: Option<AnyElement>,
    body: AnyElement,
    padded_body: bool,
) -> Stateful<Div> {
    let mut panel = div()
        .id(id.into())
        .flex_shrink_0()
        .rounded_md()
        .border_1()
        .border_color(p.border_subtle)
        .bg(p.surface_bg)
        .overflow_hidden()
        .flex()
        .flex_col();

    if let Some(sel) = debug_selector {
        panel = panel.debug_selector(move || sel.clone());
    }

    let body_wrap = if padded_body {
        div().p_4().flex().flex_col().gap_3().child(body)
    } else {
        div().flex().flex_col().child(body)
    };

    panel
        .child(
            div()
                .px_4()
                .py_2p5()
                .border_b_1()
                .border_color(p.border_subtle)
                .bg(p.elevated_bg)
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .child(
                            div()
                                .font_family(FONT_DISPLAY)
                                .font_features(tabular_nums())
                                .text_size(px(TYPE_SUBHEADING))
                                .line_height(px(24.0))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(p.text_primary)
                                .child(title.into()),
                        )
                        .when_some(subtitle, |col, sub| {
                            col.child(
                                div()
                                    .max_w(px(520.0))
                                    .font_family(FONT_UI)
                                    .font_features(tabular_nums())
                                    .text_size(px(TYPE_CAPTION))
                                    .line_height(px(20.0))
                                    .text_color(p.text_muted)
                                    .child(sub),
                            )
                        }),
                )
                .when_some(header_right, |row, el| row.child(el)),
        )
        .child(body_wrap)
}

/// Renders an outer table container (`1 px` hairline frame, `surface_bg`, rows separated by `border_b_1()`).
pub fn render_table_shell(p: WarehousePalette, id: impl Into<ElementId>) -> Stateful<Div> {
    div()
        .id(id.into())
        .flex_shrink_0()
        .rounded_md()
        .border_1()
        .border_color(p.border_subtle)
        .bg(p.surface_bg)
        .overflow_hidden()
        .flex()
        .flex_col()
}

/// Computes the minimum table row width (in pixels) needed for columns + `px_3()` padding + `gap_3()` spacing.
#[must_use]
pub fn table_min_width_px(columns: &[TableColumn], extra_left_px: f32) -> f32 {
    let col_sum: f32 = columns
        .iter()
        .map(|col| col.width_px.or(col.min_width_px).unwrap_or(140.0))
        .sum();
    let gaps = 12.0 * (columns.len().saturating_sub(1) as f32);
    24.0 + extra_left_px + col_sum + gaps
}

/// Wraps a multi-column table body so header and rows scroll horizontally together on narrow windows.
pub fn render_table_scroll_wrap(
    id: impl Into<ElementId>,
    min_width_px: f32,
    content: AnyElement,
) -> Stateful<Div> {
    div()
        .id(id.into())
        .w_full()
        .overflow_x_scroll()
        .child(
            div()
                .w_full()
                .min_w(px(min_width_px))
                .flex()
                .flex_col()
                .child(content),
        )
}

/// Horizontal alignment for aligned multi-column table headers and rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableAlign {
    Left,
    Center,
    Right,
}

/// Column definition for [`render_table_columns_header`].
#[derive(Debug, Clone)]
pub struct TableColumn {
    pub label: SharedString,
    pub width_px: Option<f32>,
    pub min_width_px: Option<f32>,
    pub align: TableAlign,
}

impl TableColumn {
    /// Flexible primary column (`flex_1` with optional `min_w`).
    #[must_use]
    pub fn flex(label: impl Into<SharedString>, min_width_px: f32, align: TableAlign) -> Self {
        Self {
            label: label.into(),
            width_px: None,
            min_width_px: Some(min_width_px),
            align,
        }
    }

    /// Fixed-width column (`w(px(width_px)).flex_shrink_0()`).
    #[must_use]
    pub fn fixed(label: impl Into<SharedString>, width_px: f32, align: TableAlign) -> Self {
        Self {
            label: label.into(),
            width_px: Some(width_px),
            min_width_px: None,
            align,
        }
    }
}

/// Renders an aligned multi-column table header strip (`12 px` uppercase `elevated_bg`).
pub fn render_table_columns_header(
    p: WarehousePalette,
    columns: &[TableColumn],
) -> impl IntoElement {
    render_table_columns_header_with_inset(p, 0.0, columns)
}

/// Renders an aligned multi-column table header strip with an optional extra left inset (e.g., `3 px` row status bar).
pub fn render_table_columns_header_with_inset(
    p: WarehousePalette,
    left_inset_px: f32,
    columns: &[TableColumn],
) -> impl IntoElement {
    let mut row = div()
        .flex_shrink_0()
        .pl(px(12.0 + left_inset_px))
        .pr_3()
        .py_2()
        .border_b_1()
        .border_color(p.border_subtle)
        .bg(p.elevated_bg)
        .font_family(FONT_UI)
        .text_size(px(TYPE_CAPTION))
        .line_height(px(16.0))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(p.text_muted)
        .flex()
        .items_center()
        .gap_3();

    for col in columns {
        let mut cell = div().overflow_hidden().flex().items_center();
        cell = match col.align {
            TableAlign::Left => cell.justify_start().text_left(),
            TableAlign::Center => cell.justify_center().text_center(),
            TableAlign::Right => cell.justify_end().text_right(),
        };
        if let Some(w) = col.width_px {
            cell = cell.w(px(w)).flex_shrink_0();
        } else {
            cell = cell
                .flex_1()
                .min_w(px(col.min_width_px.unwrap_or(140.0)));
        }
        row = row.child(cell.child(div().truncate().child(col.label.clone())));
    }
    row
}

/// Renders a sticky-style compact table header strip (`12 px` uppercase `elevated_bg`).
pub fn render_table_header(
    p: WarehousePalette,
    left: impl Into<SharedString>,
    right: impl Into<SharedString>,
) -> impl IntoElement {
    div()
        .flex_shrink_0()
        .px_3()
        .py_2()
        .border_b_1()
        .border_color(p.border_subtle)
        .bg(p.elevated_bg)
        .font_family(FONT_UI)
        .text_size(px(TYPE_CAPTION))
        .line_height(px(16.0))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(p.text_muted)
        .flex()
        .items_center()
        .justify_between()
        .gap_3()
        .child(left.into())
        .child(right.into())
}

/// Renders an alert/feedback banner with a `3 px` left signal bar, Phosphor icon, and readable `<= 75ch` copy.
pub fn render_banner(
    p: WarehousePalette,
    debug_selector: Option<String>,
    tone: BannerTone,
    icon_name: IconName,
    message: impl Into<SharedString>,
) -> Div {
    let msg: SharedString = message.into();
    if msg.trim().is_empty() {
        return div().hidden();
    }

    let (bg, fg, border) = match tone {
        BannerTone::Critical => (p.critical_bg, p.critical_fg, p.critical_border),
        BannerTone::Warning => (p.warning_bg, p.warning_fg, p.warning_border),
        BannerTone::Ok => (p.ok_bg, p.ok_fg, p.ok_border),
        BannerTone::Info => (p.elevated_bg, p.text_primary, p.border_strong),
    };

    let mut banner = div()
        .flex_shrink_0()
        .rounded_md()
        .border_1()
        .border_color(border)
        .bg(bg)
        .overflow_hidden()
        .flex()
        .items_stretch();

    if let Some(sel) = debug_selector {
        banner = banner.debug_selector(move || sel.clone());
    }

    banner
        .child(div().w(px(3.0)).flex_shrink_0().bg(border))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .px_3()
                .py_2()
                .flex()
                .items_center()
                .gap_2()
                .child(icon_weighted(icon_name, IconWeight::Bold, 16.0, fg))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .max_w(px(520.0))
                        .font_family(FONT_UI)
                        .font_features(tabular_nums())
                        .text_size(px(TYPE_CAPTION))
                        .line_height(px(20.0))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(fg)
                        .child(msg),
                ),
        )
}

/// Renders a quiet, centered empty state with Phosphor icon, concise copy, and optional recovery CTA.
pub fn render_empty_state(
    p: WarehousePalette,
    icon_name: IconName,
    title: impl Into<SharedString>,
    detail: Option<SharedString>,
) -> impl IntoElement {
    render_empty_state_with_action(p, icon_name, title, detail, None)
}

/// Variant of [`render_empty_state`] supporting an explicit recovery action button (`Peak-End Rule`).
pub fn render_empty_state_with_action(
    p: WarehousePalette,
    icon_name: IconName,
    title: impl Into<SharedString>,
    detail: Option<SharedString>,
    action: Option<AnyElement>,
) -> impl IntoElement {
    div()
        .flex_shrink_0()
        .px_4()
        .py_6()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_2()
        .child(
            div()
                .p_2p5()
                .rounded_sm()
                .border_1()
                .border_color(p.border_subtle)
                .bg(p.elevated_bg)
                .child(icon(icon_name, 24.0, p.text_muted)),
        )
        .child(
            div()
                .max_w(px(460.0))
                .text_center()
                .font_family(FONT_UI)
                .text_size(px(TYPE_BODY))
                .line_height(px(24.0))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(p.text_primary)
                .child(title.into()),
        )
        .when_some(detail, |col, msg| {
            col.child(
                div()
                    .max_w(px(460.0))
                    .text_center()
                    .font_family(FONT_UI)
                    .text_size(px(TYPE_CAPTION))
                    .line_height(px(20.0))
                    .text_color(p.text_muted)
                    .child(msg),
            )
        })
        .when_some(action, |col, el| col.child(div().pt_1().child(el)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{AppContext, Context, Render, VisualTestContext, Window};

    struct BannerHarness {
        message: SharedString,
    }

    impl Render for BannerHarness {
        fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let p = crate::theme::active_palette(cx);
            div().size_full().child(render_banner(
                p,
                Some("test-banner".to_string()),
                BannerTone::Critical,
                IconName::Warning,
                self.message.clone(),
            ))
        }
    }

    #[gpui::test]
    async fn blank_banner_is_hidden_while_non_blank_renders_bounds(cx: &mut gpui::TestAppContext) {
        let win = cx
            .update(|cx| {
                cx.open_window(Default::default(), |_, cx| {
                    cx.new(|_| BannerHarness {
                        message: "   ".into(),
                    })
                })
            })
            .await
            .unwrap();
        let mut cx = VisualTestContext::from_window(win.into(), cx);
        cx.run_until_parked();
        assert!(cx.debug_bounds("test-banner").is_none());

        let root = win.root(&mut cx).unwrap();
        root.update(&mut cx, |h, cx| {
            h.message = "Error visible".into();
            cx.notify();
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("test-banner").is_some());
    }
}
