//! Reusable searchable dropdown combobox overlay (`F10`).
//!
//! Renders a single compact trigger that opens a `deferred` + `anchored` overlay with a native
//! [`TextInput`] search box, replacing sprawling walls of filter chips.
//!
//! Source: https://docs.rs/gpui/0.3.0/gpui/fn.deferred.html

use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::FluentBuilder;
use gpui::{
    Anchor, App, AppContext, Bounds, Context, ElementId, Entity, FocusHandle, InteractiveElement,
    IntoElement, KeyDownEvent, ParentElement, Pixels, Render, SharedString,
    StatefulInteractiveElement, Styled, Window, anchored, canvas, deferred, div, px,
};

use crate::components::text_input::{TextInput, TextInputStyle};
use crate::fonts::FONT_UI;
use crate::icons::{IconName, icon};
use crate::theme::{QUICK_ACTION_MIN_PX, TYPE_BODY, TYPE_CAPTION, active_palette, tabular_nums};

type SelectCallback = Rc<dyn Fn(Option<SharedString>, &mut Window, &mut App)>;

/// Single selectable option inside [`SearchableCombobox`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComboboxOption {
    pub id: SharedString,
    pub label: SharedString,
    pub subtitle: Option<SharedString>,
    pub disabled: bool,
}

impl ComboboxOption {
    #[must_use]
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            subtitle: None,
            disabled: false,
        }
    }

    #[must_use]
    pub fn with_subtitle(mut self, subtitle: impl Into<SharedString>) -> Self {
        self.subtitle = Some(subtitle.into());
        self
    }

    #[must_use]
    pub fn with_disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

pub(crate) fn fold_spanish_diacritics(s: &str) -> String {
    s.chars()
        .flat_map(|c| c.to_lowercase())
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ä' | 'ã' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'ö' | 'õ' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ñ' => 'n',
            'ç' => 'c',
            other => other,
        })
        .collect()
}

/// Filters `options` by case- and diacritic-insensitive substring match against `label` and `subtitle`.
#[must_use]
pub fn filter_combobox_options(options: &[ComboboxOption], query: &str) -> Vec<usize> {
    let needle = fold_spanish_diacritics(query.trim());
    if needle.is_empty() {
        return (0..options.len()).collect();
    }
    options
        .iter()
        .enumerate()
        .filter(|(_, opt)| {
            fold_spanish_diacritics(&opt.label).contains(&needle)
                || opt
                    .subtitle
                    .as_ref()
                    .is_some_and(|sub| fold_spanish_diacritics(sub).contains(&needle))
        })
        .map(|(idx, _)| idx)
        .collect()
}

/// Stateful searchable combobox backed by a [`TextInput`] inside a floating dropdown overlay.
pub struct SearchableCombobox {
    id: ElementId,
    label: Option<SharedString>,
    placeholder: SharedString,
    empty_option_label: Option<SharedString>,
    options: Vec<ComboboxOption>,
    selected_id: Option<SharedString>,
    open: bool,
    closed_on_mouse_down_out: bool,
    search_input: Entity<TextInput>,
    on_select: Option<SelectCallback>,
    restore_focus: Option<FocusHandle>,
    trigger_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
}

impl SearchableCombobox {
    /// Creates a new [`SearchableCombobox`] entity.
    pub fn new(
        id: impl Into<ElementId>,
        placeholder: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) -> Self {
        let base_id: ElementId = id.into();
        let search_id = ElementId::Name(format!("{base_id}-search").into());
        let entity_weak = cx.weak_entity();
        let submit_weak = entity_weak.clone();
        let search_input = cx.new(|cx| {
            TextInput::new(search_id, "Buscar...", cx)
                .with_style(TextInputStyle::Search {
                    embedded: true,
                    show_hid_badge: false,
                })
                .on_change(move |_, _, cx| {
                    let weak = entity_weak.clone();
                    cx.defer(move |cx| {
                        if let Some(ent) = weak.upgrade() {
                            ent.update(cx, |_, cx| cx.notify());
                        }
                    });
                })
                .on_submit(move |_, window, cx| {
                    let weak = submit_weak.clone();
                    window.defer(cx, move |window, cx| {
                        if let Some(ent) = weak.upgrade() {
                            ent.update(cx, |this, cx| {
                                this.select_first_match(window, cx);
                            });
                        }
                    });
                })
        });

        Self {
            id: base_id,
            label: None,
            placeholder: placeholder.into(),
            empty_option_label: None,
            options: Vec::new(),
            selected_id: None,
            open: false,
            closed_on_mouse_down_out: false,
            search_input,
            on_select: None,
            restore_focus: None,
            trigger_bounds: Rc::new(Cell::new(None)),
        }
    }

    #[must_use]
    pub fn with_restore_focus(mut self, handle: FocusHandle) -> Self {
        self.restore_focus = Some(handle);
        self
    }

    #[must_use]
    pub fn with_search_placeholder(self, placeholder: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        let ph = placeholder.into();
        self.search_input.update(cx, |input, cx| {
            input.set_placeholder(ph, cx);
        });
        self
    }

    #[must_use]
    pub fn with_label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    #[must_use]
    pub fn with_empty_option(mut self, label: impl Into<SharedString>) -> Self {
        self.empty_option_label = Some(label.into());
        self
    }

    #[must_use]
    pub fn with_options(mut self, options: Vec<ComboboxOption>) -> Self {
        self.options = options;
        self
    }

    #[must_use]
    pub fn on_select(
        mut self,
        cb: impl Fn(Option<SharedString>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_select = Some(Rc::new(cb));
        self
    }

    pub fn set_options(&mut self, options: Vec<ComboboxOption>, cx: &mut Context<Self>) {
        self.options = options;
        cx.notify();
    }

    pub fn set_selected(&mut self, selected: Option<SharedString>, cx: &mut Context<Self>) {
        self.selected_id = selected;
        cx.notify();
    }

    #[must_use]
    pub fn selected_id(&self) -> Option<&SharedString> {
        self.selected_id.as_ref()
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.closed_on_mouse_down_out = false;
        if self.open {
            self.open = false;
            cx.notify();
        }
    }

    fn select_first_match(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        let query = self.search_input.read(cx).value().to_string();
        let picked = filter_combobox_options(&self.options, &query)
            .into_iter()
            .find_map(|idx| {
                let opt = &self.options[idx];
                (!opt.disabled).then(|| opt.id.clone())
            });
        if let Some(id) = picked {
            self.pick(Some(id), window, cx);
        }
    }

    fn toggle_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.closed_on_mouse_down_out {
            self.closed_on_mouse_down_out = false;
            return;
        }
        self.open = !self.open;
        if self.open {
            self.search_input.update(cx, |input, cx| {
                input.set_value("", Some(window), cx);
                input.focus(window, cx);
            });
        }
        cx.notify();
    }

    fn pick(&mut self, id: Option<SharedString>, window: &mut Window, cx: &mut Context<Self>) {
        self.selected_id = id.clone();
        self.open = false;
        if let Some(handle) = self.restore_focus.clone() {
            window.focus(&handle, cx);
        }
        if let Some(cb) = self.on_select.clone() {
            cb(id, window, cx);
        }
        cx.notify();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.open && event.keystroke.key.eq_ignore_ascii_case("escape") {
            self.open = false;
            if let Some(handle) = self.restore_focus.clone() {
                window.focus(&handle, cx);
            }
            cx.stop_propagation();
            cx.notify();
        }
    }
}

impl Render for SearchableCombobox {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = active_palette(cx);
        let trigger_id = ElementId::Name(format!("{}-trigger", self.id).into());
        let selected_label = self
            .selected_id
            .as_ref()
            .and_then(|sel| self.options.iter().find(|o| &o.id == sel))
            .map(|o| o.label.clone())
            .or_else(|| self.empty_option_label.clone());
        let has_selected = self.selected_id.is_some();

        let matches = if self.open {
            let query = self.search_input.read(cx).value().to_string();
            filter_combobox_options(&self.options, &query)
        } else {
            Vec::new()
        };

        let trigger_debug_id = format!("{trigger_id}");
        let trigger_bounds_cell = Rc::clone(&self.trigger_bounds);
        let trigger_bounds_probe = canvas(
            move |bounds, _, _| {
                trigger_bounds_cell.set(Some(bounds));
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0();
        let trigger = div()
            .id(trigger_id)
            .debug_selector(move || trigger_debug_id.clone())
            .relative()
            .w_full()
            .min_w(px(180.0))
            .min_h(px(QUICK_ACTION_MIN_PX))
            .px_3()
            .py_1p5()
            .rounded_sm()
            .border_1()
            .border_color(if self.open {
                p.border_active
            } else {
                p.border_subtle
            })
            .bg(p.surface_bg)
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .cursor_pointer()
            .hover(move |s| s.border_color(p.border_strong))
            .on_click(cx.listener(|this, _, window, cx| {
                cx.stop_propagation();
                this.toggle_open(window, cx);
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_family(FONT_UI)
                    .font_features(tabular_nums())
                    .text_size(px(TYPE_BODY))
                    .line_height(px(22.0))
                    .text_color(if has_selected {
                        p.text_primary
                    } else {
                        p.text_muted
                    })
                    .child(selected_label.unwrap_or_else(|| self.placeholder.clone())),
            )
            .child(icon(IconName::MagnifyingGlass, 14.0, p.text_muted))
            .child(trigger_bounds_probe);

        let dropdown_id = ElementId::Name(format!("{}-dropdown", self.id).into());
        let list_id = ElementId::Name(format!("{}-list", self.id).into());
        let empty_opt_id = ElementId::Name(format!("{}-opt-none", self.id).into());

        div()
            .relative()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap_1()
            .on_key_down(cx.listener(Self::on_key_down))
            .when_some(self.label.clone(), |col, lbl| {
                col.child(
                    div()
                        .font_family(FONT_UI)
                        .text_size(px(TYPE_CAPTION))
                        .line_height(px(16.0))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(if self.open {
                            p.accent_soft_fg
                        } else {
                            p.text_secondary
                        })
                        .child(lbl),
                )
            })
            .child(trigger)
            .when(self.open, |wrap| {
                let mut list = div()
                    .id(list_id)
                    .max_h(px(240.0))
                    .overflow_y_scroll()
                    .p_1()
                    .flex()
                    .flex_col()
                    .gap_0p5();

                if let Some(empty_label) = self.empty_option_label.clone() {
                    let is_active = self.selected_id.is_none();
                    list = list.child(
                        div()
                            .id(empty_opt_id)
                            .px_2p5()
                            .py_1p5()
                            .rounded_xs()
                            .bg(if is_active {
                                p.accent_soft_bg
                            } else {
                                p.surface_bg
                            })
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .cursor_pointer()
                            .hover(move |s| s.bg(p.elevated_bg))
                            .on_click(cx.listener(|this, _, window, cx| {
                                cx.stop_propagation();
                                this.pick(None, window, cx);
                            }))
                            .child(
                                div()
                                    .font_family(FONT_UI)
                                    .text_size(px(TYPE_CAPTION))
                                    .text_color(if is_active {
                                        p.accent_soft_fg
                                    } else {
                                        p.text_secondary
                                    })
                                    .child(empty_label),
                            )
                            .when(is_active, |r| {
                                r.child(icon(IconName::Check, 12.0, p.accent_soft_fg))
                            }),
                    );
                }

                if matches.is_empty() {
                    list = list.child(
                        div()
                            .px_3()
                            .py_3()
                            .font_family(FONT_UI)
                            .text_size(px(TYPE_CAPTION))
                            .text_color(p.text_muted)
                            .child("Sin coincidencias"),
                    );
                } else {
                    for idx in matches {
                        let opt = &self.options[idx];
                        let opt_id = opt.id.clone();
                        let row_el_id = ElementId::Name(format!("{}-opt-{idx}", self.id).into());
                        let is_selected = self.selected_id.as_ref() == Some(&opt.id);
                        let disabled = opt.disabled;

                        let mut row = div()
                            .id(row_el_id)
                            .px_2p5()
                            .py_1p5()
                            .rounded_xs()
                            .bg(if is_selected {
                                p.accent_soft_bg
                            } else {
                                p.surface_bg
                            })
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .when(disabled, |el| el.opacity(0.5))
                            .when(!disabled, |el| {
                                el.cursor_pointer()
                                    .hover(move |s| s.bg(p.elevated_bg))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        cx.stop_propagation();
                                        this.pick(Some(opt_id.clone()), window, cx);
                                    }))
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .truncate()
                                            .font_family(FONT_UI)
                                            .text_size(px(TYPE_CAPTION))
                                            .font_weight(if is_selected {
                                                gpui::FontWeight::SEMIBOLD
                                            } else {
                                                gpui::FontWeight::MEDIUM
                                            })
                                            .text_color(if is_selected {
                                                p.accent_soft_fg
                                            } else {
                                                p.text_primary
                                            })
                                            .child(opt.label.clone()),
                                    )
                                    .when_some(opt.subtitle.clone(), |c, sub| {
                                        c.child(
                                            div()
                                                .truncate()
                                                .font_family(FONT_UI)
                                                .font_features(tabular_nums())
                                                .text_size(px(TYPE_CAPTION))
                                                .text_color(p.text_muted)
                                                .child(sub),
                                        )
                                    }),
                            );

                        if is_selected {
                            row = row.child(icon(IconName::Check, 12.0, p.accent_soft_fg));
                        }
                        list = list.child(row);
                    }
                }

                wrap.child(
                    div().relative().w_full().h(px(0.0)).child(
                        deferred(
                            anchored()
                                .anchor(Anchor::TopLeft)
                                .snap_to_window_with_margin(px(8.0))
                                .child(
                                    div()
                                        .id(dropdown_id)
                                        .occlude()
                                        .min_w(px(280.0))
                                        .max_w(px(420.0))
                                        .rounded_md()
                                        .border_1()
                                        .border_color(p.border_strong)
                                        .bg(p.surface_bg)
                                        .shadow_lg()
                                        .overflow_hidden()
                                        .flex()
                                        .flex_col()
                                        .on_mouse_down_out(cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                                            let on_trigger = this
                                                .trigger_bounds
                                                .get()
                                                .is_some_and(|b| b.contains(&event.position));
                                            this.closed_on_mouse_down_out = on_trigger;
                                            this.open = false;
                                            if on_trigger
                                                && let Some(handle) = this.restore_focus.clone()
                                            {
                                                window.focus(&handle, cx);
                                            }
                                            cx.notify();
                                        }))
                                        .on_click(|_, _, cx| cx.stop_propagation())
                                        .child(self.search_input.clone())
                                        .child(list),
                                ),
                        )
                        .priority(2),
                    ),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_matches_label_and_subtitle_case_and_diacritic_insensitively() {
        let opts = vec![
            ComboboxOption::new("1", "Guantes de nitrilo").with_subtitle("SKU-0001"),
            ComboboxOption::new("2", "Almacén Principal").with_subtitle("LUB-0002"),
            ComboboxOption::new("3", "Adhesivo epóxico").with_subtitle("ADH-0003"),
        ];

        assert_eq!(filter_combobox_options(&opts, ""), vec![0, 1, 2]);
        assert_eq!(filter_combobox_options(&opts, "   "), vec![0, 1, 2]);
        assert_eq!(filter_combobox_options(&opts, "NITRILO"), vec![0]);
        assert_eq!(filter_combobox_options(&opts, "almacen"), vec![1]);
        assert_eq!(filter_combobox_options(&opts, "epoxico"), vec![2]);
        assert_eq!(filter_combobox_options(&opts, "lub-00"), vec![1]);
        assert!(filter_combobox_options(&opts, "inexistente").is_empty());
    }

    #[gpui::test]
    async fn combobox_enter_selects_match_escape_closes_and_trigger_click_does_not_reopen(
        cx: &mut gpui::TestAppContext,
    ) {
        use std::cell::RefCell;
        use gpui::{AppContext, EntityInputHandler, Keystroke, Modifiers, VisualTestContext};

        let picked: Rc<RefCell<Option<Option<SharedString>>>> = Rc::new(RefCell::new(None));
        let picked_cb = Rc::clone(&picked);

        let window = cx
            .update(|cx| {
                cx.open_window(Default::default(), |_, cx| {
                    cx.new(|cx| {
                        SearchableCombobox::new("test-combo", "Seleccionar...", cx)
                            .with_options(vec![
                                ComboboxOption::new("d", "Adhesivo deshabilitado").with_disabled(true),
                                ComboboxOption::new("1", "Adhesivo epóxico").with_subtitle("ADH-0001"),
                                ComboboxOption::new("2", "Guantes nitrilo").with_subtitle("GUA-0002"),
                            ])
                            .on_select(move |val, _, _| {
                                *picked_cb.borrow_mut() = Some(val);
                            })
                    })
                })
            })
            .await
            .unwrap();

        let mut cx = VisualTestContext::from_window(window.into(), cx);
        let combo = window.root(&mut cx).unwrap();

        combo.update_in(&mut cx, |c, window, cx| {
            c.toggle_open(window, cx);
            assert!(c.open);
            c.search_input.update(cx, |inp, cx| {
                inp.replace_text_in_range(None, "epoxico", window, cx);
            });
            c.select_first_match(window, cx);
            assert!(!c.open);
            assert_eq!(c.selected_id().map(|s| s.as_ref()), Some("1"));
        });
        assert_eq!(
            picked.borrow().as_ref().and_then(|o| o.as_deref()),
            Some("1")
        );

        // Escape closes open combobox.
        combo.update_in(&mut cx, |c, window, cx| {
            c.toggle_open(window, cx);
            assert!(c.open);
            let esc = KeyDownEvent {
                keystroke: Keystroke {
                    modifiers: Modifiers::none(),
                    key: "escape".into(),
                    key_char: None,
                },
                is_held: false,
                prefer_character_input: false,
            };
            c.on_key_down(&esc, window, cx);
            assert!(!c.open);
        });

        // Simulating click on trigger during on_mouse_down_out must NOT reopen;
        // explicit close() clears the guard so the next trigger click opens normally.
        combo.update_in(&mut cx, |c, window, cx| {
            c.toggle_open(window, cx);
            assert!(c.open);
            c.closed_on_mouse_down_out = true;
            c.open = false;
            c.toggle_open(window, cx);
            assert!(!c.open);

            c.toggle_open(window, cx);
            assert!(c.open);
            c.close(cx);
            assert!(!c.open);
            c.toggle_open(window, cx);
            assert!(c.open);
        });
    }
}
