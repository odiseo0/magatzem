use gpui::prelude::FluentBuilder;
use gpui::{
    App, ClickEvent, Div, ElementId, InteractiveElement, IntoElement, ParentElement, SharedString,
    Stateful, StatefulInteractiveElement, Styled, Window, div, px,
};

use crate::fonts::FONT_UI;
use crate::icons::{IconName, IconWeight, icon_weighted};
use crate::theme::{QUICK_ACTION_MIN_PX, TYPE_BODY, TYPE_CAPTION, WarehousePalette, tabular_nums};

/// Visual hierarchy of buttons (`DESIGN.md` — orange reserved for primary focal CTAs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonVariant {
    /// Focal signal-orange button (at most one primary CTA per screen/form).
    Primary,
    /// High-contrast neutral ink button (black on light, white on dark; used for `+1` and active neutral actions).
    Ink,
    /// Subtle framed button on elevated surface (used for `-1` and standard secondary actions).
    Secondary,
    /// Quiet bordered/transparent action (table row links like `Ficha`, inline navigation).
    Ghost,
    /// Destructive or conflict-resolution action.
    Danger,
}

/// Button scale aligned to the 4-step typography scale and `>= 36 px` touch/click targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonSize {
    /// Compact control (`36 px` min height, `12 px` label).
    Sm,
    /// Standard form/header CTA (`40 px` min height, `16 px` label).
    Md,
}

/// Renders an industrial-styled interactive button with optional Phosphor icon, `debug_selector`, and disabled/hover states.
#[allow(clippy::too_many_arguments)]
pub fn render_button(
    p: WarehousePalette,
    id: impl Into<ElementId>,
    debug_selector: Option<String>,
    label: impl Into<SharedString>,
    icon_name: Option<IconName>,
    variant: ButtonVariant,
    size: ButtonSize,
    disabled: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let (bg, fg, border, hover_bg, hover_border) = match (variant, disabled) {
        (_, true) => (
            p.elevated_bg,
            p.text_muted,
            p.border_subtle,
            p.elevated_bg,
            p.border_subtle,
        ),
        (ButtonVariant::Primary, false) => (
            p.accent_bg,
            p.accent_fg,
            p.accent_bg,
            p.accent_hover_bg,
            p.accent_hover_bg,
        ),
        (ButtonVariant::Ink, false) => (
            p.ink_btn_bg,
            p.ink_btn_fg,
            p.border_strong,
            p.ink_hover_bg,
            p.ink_hover_bg,
        ),
        (ButtonVariant::Secondary, false) => (
            p.elevated_bg,
            p.text_primary,
            p.border_subtle,
            p.surface_bg,
            p.border_strong,
        ),
        (ButtonVariant::Ghost, false) => (
            p.surface_bg,
            p.text_primary,
            p.border_subtle,
            p.elevated_bg,
            p.border_strong,
        ),
        (ButtonVariant::Danger, false) => (
            p.critical_bg,
            p.critical_fg,
            p.critical_border,
            p.critical_hover_bg,
            p.critical_border,
        ),
    };

    let (min_h, px_pad, text_sz, line_h, icon_sz) = match size {
        ButtonSize::Sm => (QUICK_ACTION_MIN_PX, 12.0, TYPE_CAPTION, 16.0, 14.0),
        ButtonSize::Md => (40.0, 16.0, TYPE_BODY, 24.0, 16.0),
    };

    let weight = match variant {
        ButtonVariant::Primary | ButtonVariant::Ink | ButtonVariant::Danger => {
            gpui::FontWeight::SEMIBOLD
        }
        ButtonVariant::Secondary | ButtonVariant::Ghost => gpui::FontWeight::MEDIUM,
    };

    let icon_weight = match variant {
        ButtonVariant::Primary | ButtonVariant::Ink => IconWeight::Bold,
        _ => IconWeight::Regular,
    };

    let mut el = div()
        .id(id.into())
        .flex_shrink_0()
        .min_h(px(min_h))
        .px(px(px_pad))
        .rounded_sm()
        .border_1()
        .border_color(border)
        .bg(bg)
        .font_family(FONT_UI)
        .text_size(px(text_sz))
        .line_height(px(line_h))
        .font_weight(weight)
        .text_color(fg)
        .flex()
        .items_center()
        .justify_center()
        .gap_1p5();

    if let Some(sel) = debug_selector {
        el = el.debug_selector(move || sel.clone());
    }

    if disabled {
        el = el
            .opacity(0.55)
            .on_click(|_, _, cx| cx.stop_propagation());
    } else {
        el = el
            .cursor_pointer()
            .hover(move |style| style.bg(hover_bg).border_color(hover_border))
            .on_click(move |ev, window, cx| {
                cx.stop_propagation();
                on_click(ev, window, cx);
            });
    }

    el.when_some(icon_name, |root, name| {
        root.child(icon_weighted(name, icon_weight, icon_sz, fg))
    })
    .child(label.into())
}

/// Renders a high-contrast `-1` / `+1` warehouse stepper button (`>= 36 px` Fitts target, `tabular_nums()`).
pub fn render_stepper_button(
    p: WarehousePalette,
    id: impl Into<ElementId>,
    debug_selector: impl Into<String>,
    label: &'static str,
    positive: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let selector = debug_selector.into();
    let (bg, fg, border, hover_bg, hover_fg, hover_border) = if positive {
        (
            p.ink_btn_bg,
            p.ink_btn_fg,
            p.border_strong,
            p.accent_bg,
            p.accent_fg,
            p.accent_bg,
        )
    } else {
        (
            p.elevated_bg,
            p.text_primary,
            p.border_subtle,
            p.surface_bg,
            p.text_primary,
            p.border_strong,
        )
    };

    div()
        .id(id.into())
        .flex_shrink_0()
        .debug_selector(move || selector.clone())
        .min_w(px(QUICK_ACTION_MIN_PX))
        .min_h(px(QUICK_ACTION_MIN_PX))
        .px_2p5()
        .rounded_sm()
        .border_1()
        .border_color(border)
        .bg(bg)
        .font_family(FONT_UI)
        .font_features(tabular_nums())
        .text_size(px(TYPE_CAPTION))
        .line_height(px(16.0))
        .font_weight(gpui::FontWeight::BOLD)
        .text_color(fg)
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(move |s| {
            s.bg(hover_bg)
                .text_color(hover_fg)
                .border_color(hover_border)
        })
        .on_click(move |ev, window, cx| {
            cx.stop_propagation();
            on_click(ev, window, cx);
        })
        .child(label)
}
