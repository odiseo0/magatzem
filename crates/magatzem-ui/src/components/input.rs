use gpui::prelude::FluentBuilder;
use gpui::{
    App, ClickEvent, Div, ElementId, InteractiveElement, IntoElement, KeyDownEvent, ParentElement,
    SharedString, Stateful, StatefulInteractiveElement, Styled, Window, div, px,
};

use crate::fonts::{FONT_DISPLAY, FONT_UI};
use crate::icons::{IconName, icon};
use crate::theme::{
    QUICK_ACTION_MIN_PX, TYPE_BODY, TYPE_CAPTION, TYPE_SUBHEADING, WarehousePalette, tabular_nums,
};

/// Returns `true` when `event` is `Ctrl+V` (Windows/Linux) or `Cmd+V` (macOS) for pasting text.
#[must_use]
pub fn is_paste_shortcut(event: &KeyDownEvent) -> bool {
    (event.keystroke.modifiers.control || event.keystroke.modifiers.platform)
        && !event.keystroke.modifiers.alt
        && event.keystroke.key.eq_ignore_ascii_case("v")
}

/// Reads plain single-line text from the system clipboard filtered by `allowed`, returning `None` if empty.
#[must_use]
pub fn read_clipboard_sanitized(
    cx: &App,
    mut allowed: impl FnMut(char) -> bool,
) -> Option<String> {
    let raw = cx.read_from_clipboard()?.text()?;
    let filtered: String = raw
        .chars()
        .map(|c| if c == '\r' || c == '\n' { ' ' } else { c })
        .filter(|c| !c.is_control() && allowed(*c))
        .collect();
    if filtered.is_empty() {
        None
    } else {
        Some(filtered)
    }
}

fn render_text_caret(p: WarehousePalette) -> Div {
    div()
        .w(px(2.0))
        .h(px(18.0))
        .rounded_xs()
        .bg(p.accent_bg)
        .flex_shrink_0()
}

fn render_editable_text_content(
    p: WarehousePalette,
    value: &str,
    placeholder: &str,
    focused: bool,
) -> Div {
    let is_empty = value.is_empty();
    let row = div().flex_1().min_w_0().overflow_hidden().flex().items_center().gap_0p5();

    if is_empty {
        row.when(focused, |el| el.child(render_text_caret(p))).child(
            div()
                .min_w_0()
                .truncate()
                .text_color(p.text_muted)
                .child(placeholder.to_string()),
        )
    } else if focused {
        row.child(
            div()
                .min_w_0()
                .flex_shrink_1()
                .overflow_hidden()
                .flex()
                .justify_end()
                .child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .text_color(p.text_primary)
                        .child(value.to_string()),
                ),
        )
        .child(render_text_caret(p))
    } else {
        row.child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(p.text_primary)
                .child(value.to_string()),
        )
    }
}

/// Renders the unified search / HID barcode scanner input bar (`44 px` height) with I-beam cursor and visible caret.
#[allow(clippy::too_many_arguments)]
pub fn render_search_bar(
    p: WarehousePalette,
    id: impl Into<ElementId>,
    query: &str,
    placeholder: &str,
    focused: bool,
    on_focus: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_clear: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    render_search_bar_inner(
        p,
        id,
        query,
        placeholder,
        focused,
        false,
        true,
        on_focus,
        on_clear,
    )
}

/// Renders a plain search bar without the `HID` hardware-scanner badge (for text-only search views).
#[allow(clippy::too_many_arguments)]
pub fn render_search_bar_plain(
    p: WarehousePalette,
    id: impl Into<ElementId>,
    query: &str,
    placeholder: &str,
    focused: bool,
    on_focus: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_clear: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    render_search_bar_inner(
        p,
        id,
        query,
        placeholder,
        focused,
        false,
        false,
        on_focus,
        on_clear,
    )
}

/// Renders an embedded search bar flush inside a unified filter+search container (zero double border).
#[allow(clippy::too_many_arguments)]
pub fn render_embedded_search_bar(
    p: WarehousePalette,
    id: impl Into<ElementId>,
    query: &str,
    placeholder: &str,
    focused: bool,
    on_focus: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_clear: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    render_search_bar_inner(
        p,
        id,
        query,
        placeholder,
        focused,
        true,
        true,
        on_focus,
        on_clear,
    )
}

#[allow(clippy::too_many_arguments)]
fn render_search_bar_inner(
    p: WarehousePalette,
    id: impl Into<ElementId>,
    query: &str,
    placeholder: &str,
    focused: bool,
    embedded: bool,
    show_hid_badge: bool,
    on_focus: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_clear: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let base_id: ElementId = id.into();
    let clear_id = ElementId::Name(format!("{base_id}-clear").into());
    let is_empty = query.is_empty();
    let border = if focused {
        p.border_active
    } else {
        p.border_subtle
    };

    let base = div()
        .id(base_id)
        .flex_shrink_0()
        .min_h(px(44.0))
        .px_3()
        .py_1()
        .bg(p.surface_bg)
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .cursor_text()
        .on_click(move |ev, window, cx| {
            cx.stop_propagation();
            on_focus(ev, window, cx);
        });

    let styled = if embedded {
        base.border_b_2().border_color(if focused {
            p.border_active
        } else {
            p.surface_bg
        })
    } else {
        base.rounded_sm()
            .border_1()
            .border_color(border)
            .hover(move |s| {
                if focused {
                    s
                } else {
                    s.border_color(p.border_strong)
                }
            })
    };

    styled
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .font_family(FONT_UI)
                .text_size(px(TYPE_BODY))
                .line_height(px(24.0))
                .child(icon(
                    IconName::MagnifyingGlass,
                    16.0,
                    if focused { p.accent_bg } else { p.text_muted },
                ))
                .child(render_editable_text_content(p, query, placeholder, focused)),
        )
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap_2()
                .when(show_hid_badge, |badges| {
                    badges.child(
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
                })
                .when(!is_empty, |actions| {
                    actions.child(
                        div()
                            .id(clear_id)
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

/// Renders a labeled industrial text input field with I-beam cursor, zero-shift focus ring, and visible caret.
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
    let border = if focused {
        p.border_active
    } else {
        p.border_subtle
    };

    let mut box_el = div()
        .id(id.into())
        .w_full()
        .min_w(px(140.0))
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
        .flex()
        .items_center()
        .cursor_text()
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
        .child(render_editable_text_content(p, value, placeholder, focused));

    if let Some(sel) = debug_selector {
        box_el = box_el.debug_selector(move || sel.clone());
    }

    let ring_wrap = div()
        .p(px(1.0))
        .rounded_sm()
        .when(focused, |el| el.bg(p.accent_soft_bg))
        .child(box_el);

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
        .child(ring_wrap)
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

/// Renders an unlabeled compact inline text input with I-beam cursor, zero-shift focus ring, and visible caret.
#[allow(clippy::too_many_arguments)]
pub fn render_inline_text_input(
    p: WarehousePalette,
    id: impl Into<ElementId>,
    debug_selector: Option<String>,
    value: &str,
    placeholder: &str,
    min_width_px: f32,
    focused: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let border = if focused {
        p.border_active
    } else {
        p.border_subtle
    };

    let mut box_el = div()
        .id(id.into())
        .min_w(px(min_width_px))
        .min_h(px(QUICK_ACTION_MIN_PX))
        .px_2p5()
        .rounded_sm()
        .border_1()
        .border_color(border)
        .bg(p.surface_bg)
        .overflow_hidden()
        .font_family(FONT_UI)
        .font_features(tabular_nums())
        .text_size(px(TYPE_BODY))
        .line_height(px(24.0))
        .flex()
        .items_center()
        .cursor_text()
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
        .child(render_editable_text_content(p, value, placeholder, focused));

    if let Some(sel) = debug_selector {
        box_el = box_el.debug_selector(move || sel.clone());
    }

    div()
        .p(px(1.0))
        .rounded_sm()
        .when(focused, |el| el.bg(p.accent_soft_bg))
        .child(box_el)
}

/// Renders a compact centered numeric input box (`>= 36 px` height) with I-beam cursor, focus ring, and visible caret.
pub fn render_numeric_input(
    p: WarehousePalette,
    id: impl Into<ElementId>,
    debug_selector: Option<String>,
    value: &str,
    focused: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let border = if focused {
        p.border_active
    } else {
        p.border_subtle
    };

    let mut box_el = div()
        .id(id.into())
        .min_w(px(76.0))
        .min_h(px(QUICK_ACTION_MIN_PX))
        .px_2p5()
        .rounded_sm()
        .border_1()
        .border_color(border)
        .bg(p.surface_bg)
        .font_family(FONT_DISPLAY)
        .font_features(tabular_nums())
        .text_size(px(TYPE_SUBHEADING))
        .line_height(px(24.0))
        .font_weight(gpui::FontWeight::BOLD)
        .text_color(p.text_primary)
        .flex()
        .items_center()
        .justify_center()
        .gap_0p5()
        .cursor_text()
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
        .when(!value.is_empty(), |el| el.child(value.to_string()))
        .when(focused, |el| el.child(render_text_caret(p)));

    if let Some(sel) = debug_selector {
        box_el = box_el.debug_selector(move || sel.clone());
    }

    div()
        .flex_shrink_0()
        .p(px(1.0))
        .rounded_sm()
        .when(focused, |el| el.bg(p.accent_soft_bg))
        .child(box_el)
}
