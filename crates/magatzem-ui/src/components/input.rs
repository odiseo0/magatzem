use gpui::prelude::FluentBuilder;
use gpui::{
    App, ClickEvent, ElementId, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window, div, px,
};

use crate::fonts::FONT_UI;
use crate::icons::{IconName, icon};
use crate::theme::{QUICK_ACTION_MIN_PX, TYPE_BODY, TYPE_CAPTION, WarehousePalette, tabular_nums};

/// Renders the unified search / HID barcode scanner input bar (`44 px` height).
#[allow(clippy::too_many_arguments)]
pub fn render_search_bar(
    p: WarehousePalette,
    id: impl Into<ElementId>,
    query: &str,
    placeholder: &str,
    focused: bool,
    on_focus: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_clear: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let is_empty = query.is_empty();
    let display_text = if is_empty {
        placeholder.to_string()
    } else {
        query.to_string()
    };
    let text_color = if is_empty {
        p.text_muted
    } else {
        p.text_primary
    };
    let border = if focused {
        p.border_active
    } else {
        p.border_subtle
    };

    div()
        .id(id.into())
        .flex_shrink_0()
        .min_h(px(44.0))
        .px_3()
        .py_1()
        .rounded_sm()
        .border_1()
        .border_color(border)
        .bg(p.surface_bg)
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .cursor_pointer()
        .hover(move |s| {
            if focused {
                s
            } else {
                s.border_color(p.border_strong)
            }
        })
        .on_click(move |ev, window, cx| {
            cx.stop_propagation();
            on_focus(ev, window, cx);
        })
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .child(icon(IconName::MagnifyingGlass, 16.0, p.text_muted))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_family(FONT_UI)
                        .text_size(px(TYPE_BODY))
                        .line_height(px(24.0))
                        .text_color(text_color)
                        .child(display_text),
                ),
        )
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .px_2()
                        .py_0p5()
                        .rounded_xs()
                        .border_1()
                        .border_color(p.border_subtle)
                        .bg(p.elevated_bg)
                        .font_family(FONT_UI)
                        .text_size(px(TYPE_CAPTION))
                        .line_height(px(16.0))
                        .text_color(p.text_muted)
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(icon(IconName::Barcode, 12.0, p.text_muted))
                        .child("HID"),
                )
                .when(!is_empty, |actions| {
                    actions.child(
                        div()
                            .id("clear-search")
                            .min_h(px(QUICK_ACTION_MIN_PX))
                            .px_2p5()
                            .rounded_sm()
                            .border_1()
                            .border_color(p.border_subtle)
                            .bg(p.elevated_bg)
                            .font_family(FONT_UI)
                            .text_size(px(TYPE_CAPTION))
                            .line_height(px(16.0))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(p.text_primary)
                            .flex()
                            .items_center()
                            .gap_1()
                            .cursor_pointer()
                            .hover(move |s| s.bg(p.surface_bg).border_color(p.border_strong))
                            .on_click(move |ev, window, cx| {
                                cx.stop_propagation();
                                on_clear(ev, window, cx);
                            })
                            .child(icon(IconName::X, 12.0, p.text_primary))
                            .child("Limpiar"),
                    )
                }),
        )
}

/// Renders a labeled industrial text input field (`12 px` label above `>= 36 px` box, `16 px` / `24 px` text).
#[allow(clippy::too_many_arguments)]
pub fn render_text_field(
    p: WarehousePalette,
    id: impl Into<ElementId>,
    debug_selector: Option<String>,
    label: impl Into<SharedString>,
    value: &str,
    placeholder: &str,
    focused: bool,
    helper: Option<SharedString>,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let is_empty = value.is_empty();
    let shown = if is_empty { placeholder } else { value };
    let border = if focused {
        p.border_active
    } else {
        p.border_subtle
    };

    let mut box_el = div()
        .id(id.into())
        .min_w(px(160.0))
        .min_h(px(QUICK_ACTION_MIN_PX))
        .px_3()
        .py_1p5()
        .rounded_sm()
        .border_1()
        .border_color(border)
        .bg(p.surface_bg)
        .overflow_hidden()
        .font_family(FONT_UI)
        .font_features(tabular_nums())
        .text_size(px(TYPE_BODY))
        .line_height(px(24.0))
        .text_color(if is_empty {
            p.text_muted
        } else {
            p.text_primary
        })
        .flex()
        .items_center()
        .cursor_pointer()
        .hover(move |s| {
            if focused {
                s
            } else {
                s.border_color(p.border_strong)
            }
        })
        .on_click(move |ev, window, cx| {
            cx.stop_propagation();
            on_click(ev, window, cx);
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .child(shown.to_string()),
        );

    if let Some(sel) = debug_selector {
        box_el = box_el.debug_selector(move || sel.clone());
    }

    div()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .font_family(FONT_UI)
                .text_size(px(TYPE_CAPTION))
                .line_height(px(16.0))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(if focused {
                    p.accent_soft_fg
                } else {
                    p.text_secondary
                })
                .child(label.into()),
        )
        .child(box_el)
        .when_some(helper, |col, help| {
            col.child(
                div()
                    .max_w(px(520.0))
                    .font_family(FONT_UI)
                    .text_size(px(TYPE_CAPTION))
                    .line_height(px(20.0))
                    .text_color(p.text_muted)
                    .child(help),
            )
        })
}
