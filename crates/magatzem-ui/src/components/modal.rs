use std::rc::Rc;

use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, ClickEvent, ElementId, InteractiveElement, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, Window, div, px, rgba,
};

use crate::components::button::{ButtonSize, ButtonVariant, render_button};
use crate::fonts::FONT_DISPLAY;
use crate::icons::IconName;
use crate::theme::{TYPE_CAPTION, TYPE_SUBHEADING, ThemeMode, WarehousePalette};

/// Renders a centered industrial modal overlay (`absolute().inset_0().occlude()`) with backdrop dismiss.
///
/// Hosts MUST place this element as a sibling of the scrollable page container inside a `.relative().size_full()` root.
#[allow(clippy::too_many_arguments)]
pub fn render_modal(
    p: WarehousePalette,
    id: impl Into<ElementId>,
    debug_selector: Option<String>,
    title: impl Into<SharedString>,
    subtitle: Option<SharedString>,
    max_width_px: f32,
    body: AnyElement,
    footer: AnyElement,
    on_close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    render_modal_inner(
        p,
        id,
        debug_selector,
        title,
        subtitle,
        max_width_px,
        None,
        body,
        footer,
        on_close,
    )
}

/// Renders a centered modal with a stable fixed height so multi-step wizards never jump/resize.
#[allow(clippy::too_many_arguments)]
pub fn render_fixed_height_modal(
    p: WarehousePalette,
    id: impl Into<ElementId>,
    debug_selector: Option<String>,
    title: impl Into<SharedString>,
    subtitle: Option<SharedString>,
    max_width_px: f32,
    fixed_height_px: f32,
    body: AnyElement,
    footer: AnyElement,
    on_close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    render_modal_inner(
        p,
        id,
        debug_selector,
        title,
        subtitle,
        max_width_px,
        Some(fixed_height_px),
        body,
        footer,
        on_close,
    )
}

#[allow(clippy::too_many_arguments)]
fn render_modal_inner(
    p: WarehousePalette,
    id: impl Into<ElementId>,
    debug_selector: Option<String>,
    title: impl Into<SharedString>,
    subtitle: Option<SharedString>,
    max_width_px: f32,
    fixed_height_px: Option<f32>,
    body: AnyElement,
    footer: AnyElement,
    on_close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let base_id: ElementId = id.into();
    let backdrop_id = ElementId::Name(format!("{base_id}-backdrop").into());
    let dialog_id = ElementId::Name(format!("{base_id}-dialog").into());
    let body_id = ElementId::Name(format!("{base_id}-body").into());
    let close_btn_id = ElementId::Name(format!("{base_id}-close").into());

    let on_close = Rc::new(on_close);
    let on_close_backdrop = Rc::clone(&on_close);
    let on_close_btn = on_close;

    let mut dialog = div()
        .id(dialog_id)
        .w_full()
        .max_w(px(max_width_px))
        .when_some(fixed_height_px, |el, h| el.h(px(h)))
        .max_h_full()
        .rounded_md()
        .border_1()
        .border_color(p.border_strong)
        .bg(p.surface_bg)
        .shadow_xl()
        .overflow_hidden()
        .flex()
        .flex_col()
        .on_click(|_, _, cx| cx.stop_propagation());

    let backdrop_debug_selector = debug_selector.as_ref().map(|sel| format!("{sel}-backdrop"));
    if let Some(sel) = debug_selector {
        dialog = dialog.debug_selector(move || sel.clone());
    }

    dialog = dialog
        .child(
            div()
                .flex_shrink_0()
                .px_5()
                .py_3p5()
                .border_b_1()
                .border_color(p.border_subtle)
                .bg(p.elevated_bg)
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .child(
                            div()
                                .font_family(FONT_DISPLAY)
                                .text_size(px(TYPE_SUBHEADING))
                                .line_height(px(24.0))
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(p.text_primary)
                                .child(title.into()),
                        )
                        .when_some(subtitle, |col, sub| {
                            col.child(
                                div()
                                    .text_size(px(TYPE_CAPTION))
                                    .line_height(px(20.0))
                                    .text_color(p.text_muted)
                                    .child(sub),
                            )
                        }),
                )
                .child(render_button(
                    p,
                    close_btn_id,
                    None,
                    "Cerrar",
                    Some(IconName::X),
                    ButtonVariant::Ghost,
                    ButtonSize::Sm,
                    false,
                    move |ev, window, cx| on_close_btn(ev, window, cx),
                )),
        )
        .child(
            div()
                .id(body_id)
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .p_5()
                .flex()
                .flex_col()
                .gap_3()
                .child(body),
        )
        .child(
            div()
                .flex_shrink_0()
                .px_5()
                .py_3()
                .border_t_1()
                .border_color(p.border_subtle)
                .bg(p.elevated_bg)
                .flex()
                .flex_wrap()
                .items_center()
                .justify_end()
                .gap_2()
                .child(footer),
        );

    let mut backdrop = div()
        .id(backdrop_id)
        .absolute()
        .inset_0()
        .bg(if p.mode == ThemeMode::Dark {
            rgba(0x000000b8)
        } else {
            rgba(0x11111188)
        })
        .occlude()
        .flex()
        .items_center()
        .justify_center()
        .p_6()
        .on_click(move |ev, window, cx| {
            cx.stop_propagation();
            on_close_backdrop(ev, window, cx);
        });
    if let Some(sel) = backdrop_debug_selector {
        backdrop = backdrop.debug_selector(move || sel.clone());
    }
    backdrop.child(dialog)
}
