use gpui::prelude::FluentBuilder;
use gpui::{
    App, ClickEvent, Div, ElementId, InteractiveElement, ParentElement, SharedString, Stateful,
    StatefulInteractiveElement, Styled, Window, div, px,
};

use crate::components::badge::StatusTone;
use crate::fonts::{FONT_DISPLAY, FONT_UI};
use crate::icons::{IconName, IconWeight, icon_weighted};
use crate::theme::{TYPE_CAPTION, TYPE_KPI, WarehousePalette, tabular_nums};

/// Click callback accepted by interactive KPI tiles.
pub type KpiClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// Renders an industrial telemetry KPI tile (*Orion N5* / *Label Vectors* style).
///
/// Interactive tiles carry a `3 px` top signal bar when `active` or when `alert_stripe` is set.
#[allow(clippy::too_many_arguments)]
pub fn render_kpi_tile(
    p: WarehousePalette,
    id: impl Into<ElementId>,
    debug_selector: Option<String>,
    label: impl Into<SharedString>,
    value: impl Into<SharedString>,
    subtitle: Option<SharedString>,
    icon_name: IconName,
    tone: StatusTone,
    active: bool,
    on_click: Option<KpiClickHandler>,
) -> Stateful<Div> {
    let (_, fg, tone_border) = tone.colors(p);
    let stripe_color = if active {
        p.accent_bg
    } else {
        match tone {
            StatusTone::Neutral => p.border_subtle,
            _ => tone_border,
        }
    };

    let card_border = if active { p.border_active } else { p.border_subtle };
    let card_bg = if active { p.accent_soft_bg } else { p.surface_bg };
    let label_color = if active { p.text_primary } else { p.text_muted };

    let mut tile = div()
        .id(id.into())
        .min_w(px(156.0))
        .flex_1()
        .rounded_md()
        .border_1()
        .border_color(card_border)
        .bg(card_bg)
        .overflow_hidden()
        .flex()
        .flex_col();

    if let Some(sel) = debug_selector {
        tile = tile.debug_selector(move || sel.clone());
    }

    if let Some(handler) = on_click {
        tile = tile
            .cursor_pointer()
            .hover(move |s| s.border_color(p.border_strong))
            .on_click(move |ev, window, cx| {
                cx.stop_propagation();
                handler(ev, window, cx);
            });
    }

    tile.child(div().h(px(3.0)).w_full().bg(stripe_color)).child(
        div()
            .px_3()
            .py_2p5()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .font_family(FONT_UI)
                            .text_size(px(TYPE_CAPTION))
                            .line_height(px(16.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(label_color)
                            .child(label.into()),
                    )
                    .child(icon_weighted(icon_name, IconWeight::Bold, 14.0, fg)),
            )
            .child(
                div()
                    .font_family(FONT_DISPLAY)
                    .font_features(tabular_nums())
                    .text_size(px(TYPE_KPI))
                    .line_height(px(32.0))
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(p.text_primary)
                    .child(value.into()),
            )
            .when_some(subtitle, |col, sub| {
                col.child(
                    div()
                        .font_family(FONT_UI)
                        .font_features(tabular_nums())
                        .text_size(px(TYPE_CAPTION))
                        .line_height(px(20.0))
                        .text_color(p.text_muted)
                        .child(sub),
                )
            }),
    )
}
