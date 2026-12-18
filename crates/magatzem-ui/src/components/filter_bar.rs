use gpui::prelude::FluentBuilder;
use gpui::{
    App, ClickEvent, ElementId, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window, div, px,
};

use crate::fonts::FONT_UI;
use crate::icons::{IconName, IconWeight, icon_weighted};
use crate::theme::{QUICK_ACTION_MIN_PX, TYPE_CAPTION, WarehousePalette, tabular_nums};

/// Renders a quiet filter chip (`ink_btn_bg` high-contrast + Phosphor `Check` when active).
pub fn render_filter_chip(
    p: WarehousePalette,
    id: impl Into<ElementId>,
    debug_selector: Option<String>,
    label: impl Into<SharedString>,
    active: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let bg = if active { p.ink_btn_bg } else { p.surface_bg };
    let fg = if active {
        p.ink_btn_fg
    } else {
        p.text_secondary
    };
    let border = if active {
        p.border_strong
    } else {
        p.border_subtle
    };

    let mut chip = div()
        .id(id.into())
        .flex_shrink_0()
        .min_h(px(QUICK_ACTION_MIN_PX))
        .px_3()
        .rounded_sm()
        .border_1()
        .border_color(border)
        .bg(bg)
        .font_family(FONT_UI)
        .font_features(tabular_nums())
        .text_size(px(TYPE_CAPTION))
        .line_height(px(16.0))
        .font_weight(if active {
            gpui::FontWeight::SEMIBOLD
        } else {
            gpui::FontWeight::MEDIUM
        })
        .text_color(fg)
        .flex()
        .items_center()
        .justify_center()
        .gap_1p5()
        .cursor_pointer()
        .hover(move |s| {
            if active {
                s
            } else {
                s.bg(p.elevated_bg).border_color(p.border_strong)
            }
        })
        .on_click(move |ev, window, cx| {
            cx.stop_propagation();
            on_click(ev, window, cx);
        });

    if let Some(sel) = debug_selector {
        chip = chip.debug_selector(move || sel.clone());
    }

    chip.when(active, |el| {
        el.child(icon_weighted(IconName::Check, IconWeight::Bold, 12.0, fg))
    })
    .child(label.into())
}

/// Renders a single segmented tab inside a Linear-style hairline switcher.
#[allow(clippy::too_many_arguments)]
pub fn render_segmented_tab(
    p: WarehousePalette,
    id: impl Into<ElementId>,
    debug_selector: Option<String>,
    label: impl Into<SharedString>,
    icon_name: Option<IconName>,
    active: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let bg = if active { p.surface_bg } else { p.elevated_bg };
    let fg = if active { p.text_primary } else { p.text_muted };
    let border = if active {
        p.border_active
    } else {
        p.border_subtle
    };

    let mut tab = div()
        .id(id.into())
        .flex_shrink_0()
        .min_h(px(QUICK_ACTION_MIN_PX))
        .px_3()
        .rounded_sm()
        .border_1()
        .border_color(border)
        .bg(bg)
        .font_family(FONT_UI)
        .font_features(tabular_nums())
        .text_size(px(TYPE_CAPTION))
        .line_height(px(16.0))
        .font_weight(if active {
            gpui::FontWeight::SEMIBOLD
        } else {
            gpui::FontWeight::MEDIUM
        })
        .text_color(fg)
        .flex()
        .items_center()
        .gap_1p5()
        .cursor_pointer()
        .hover(move |s| {
            if active {
                s
            } else {
                s.bg(p.surface_bg).border_color(p.border_strong)
            }
        })
        .on_click(move |ev, window, cx| {
            cx.stop_propagation();
            on_click(ev, window, cx);
        });

    if let Some(sel) = debug_selector {
        tab = tab.debug_selector(move || sel.clone());
    }

    tab.when_some(icon_name, |el, name| {
        let icon_fg = if active { p.accent_bg } else { p.text_muted };
        el.child(icon_weighted(
            name,
            if active {
                IconWeight::Bold
            } else {
                IconWeight::Regular
            },
            14.0,
            icon_fg,
        ))
    })
    .child(label.into())
}
