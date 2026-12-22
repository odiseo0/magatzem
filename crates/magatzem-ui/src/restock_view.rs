use std::sync::Arc;

use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, AppContext, ClipboardItem, Context, ElementId, Entity, FocusHandle,
    Focusable, InteractiveElement, IntoElement, KeyDownEvent, ParentElement, Render, SharedString,
    StatefulInteractiveElement, Styled, Window, div, px,
};
use magatzem_core::whatsapp::{
    RestockOrderLine, SupplierRestockGroup, UomPackDisplay, format_whatsapp_order,
};
use magatzem_core::{CountingUnit, WorkspacePermissions};
use uuid::Uuid;

use crate::components::{
    ButtonSize, ButtonVariant, ComboboxOption, InputFilter, PageSizeChangeHandler, PaginationState,
    SearchableCombobox, StatusTone, TableAlign, TableColumn, TextInput, TextInputStyle, ToastSink,
    emit_toast_deferred, infer_toast_tone, normalize_feedback_message, render_button,
    render_empty_state, render_empty_state_with_action, render_feedback_banner, render_kpi_tile,
    render_modal, render_page_header, render_section_panel, render_section_panel_flush,
    render_segmented_tab, render_status_badge, render_table_columns_header,
    render_table_pagination, render_table_scroll_wrap, render_tech_tag, table_min_width_px,
};
use crate::dashboard::unit_label_es;
use crate::fonts::{FONT_DISPLAY, FONT_UI};
use crate::icons::IconName;
use crate::theme::{TYPE_BODY, TYPE_CAPTION, WarehousePalette, active_palette, tabular_nums};

/// Lifecycle state rendered with explicit icon + text (never color alone).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RestockOrderStatusVm {
    Draft,
    Sent,
    Receiving,
    Received,
    Cancelled,
}

impl RestockOrderStatusVm {
    #[must_use]
    pub const fn badge(self) -> (&'static str, &'static str) {
        match self {
            Self::Draft => ("✎", "Borrador"),
            Self::Sent => ("→", "Enviada"),
            Self::Receiving => ("⇩", "Recibiendo"),
            Self::Received => ("✓", "Recibida"),
            Self::Cancelled => ("✕", "Cancelada"),
        }
    }

    #[must_use]
    pub const fn icon_and_tone(self) -> (IconName, StatusTone) {
        match self {
            Self::Draft => (IconName::ClipboardText, StatusTone::Neutral),
            Self::Sent => (IconName::ArrowRight, StatusTone::Accent),
            Self::Receiving => (IconName::Truck, StatusTone::Warning),
            Self::Received => (IconName::CheckCircle, StatusTone::Ok),
            Self::Cancelled => (IconName::XCircle, StatusTone::Critical),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RestockFocusField {
    #[default]
    None,
    LineQty {
        group_idx: usize,
        line_idx: usize,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestockSuggestionItemVm {
    pub item_id: Uuid,
    pub sku: Option<String>,
    pub item_name: String,
    pub base_unit: CountingUnit,
    pub current_qty: u32,
    pub min_stock: u32,
    pub par_level: u32,
    pub suggested_qty_text: String,
    pub default_location_id: Option<Uuid>,
    pub last_unit_cost: Option<String>,
    pub currency: Option<String>,
    pub pack_size_note: Option<String>,
    pub uom_pack: Option<UomPackDisplay>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestockSuggestionGroupVm {
    pub supplier_id: Option<Uuid>,
    pub supplier_name: String,
    pub blind_receiving: bool,
    pub items: Vec<RestockSuggestionItemVm>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestockOrderLineVm {
    pub id: Uuid,
    pub item_id: Uuid,
    pub item_name: String,
    pub sku: Option<String>,
    pub requested_qty: u32,
    pub received_qty: u32,
    pub discrepancy_qty: Option<i32>,
    pub base_unit: CountingUnit,
    pub destination_location_id: Option<Uuid>,
    pub unit_cost: Option<String>,
    pub currency: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestockOrderVm {
    pub id: Uuid,
    pub supplier_id: Option<Uuid>,
    pub supplier_name: Option<String>,
    pub status: RestockOrderStatusVm,
    pub blind_receiving: bool,
    pub notes: Option<String>,
    pub version: i64,
    pub items: Vec<RestockOrderLineVm>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestockCatalogItemVm {
    pub id: Uuid,
    pub name: String,
    pub sku: Option<String>,
    pub base_unit: CountingUnit,
    pub default_location_id: Option<Uuid>,
    pub preferred_supplier_id: Option<Uuid>,
    pub last_unit_cost: Option<String>,
    pub currency: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestockSupplierVm {
    pub id: Uuid,
    pub name: String,
    pub phone_code: Option<String>,
    pub phone: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestockData {
    pub workspace_name: String,
    pub permissions: WorkspacePermissions,
    pub suggestion_groups: Vec<RestockSuggestionGroupVm>,
    pub orders: Vec<RestockOrderVm>,
    pub catalog_items: Vec<RestockCatalogItemVm>,
    pub suppliers: Vec<RestockSupplierVm>,
}

impl Default for RestockData {
    fn default() -> Self {
        Self {
            workspace_name: String::new(),
            permissions: WorkspacePermissions::none(),
            suggestion_groups: Vec::new(),
            orders: Vec::new(),
            catalog_items: Vec::new(),
            suppliers: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveRestockOrderLineRequest {
    pub id: Option<Uuid>,
    pub item_id: Uuid,
    pub requested_qty: u32,
    pub destination_location_id: Option<Uuid>,
    pub unit_cost: Option<String>,
    pub currency: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveRestockOrderRequest {
    pub order_id: Option<Uuid>,
    pub expected_version: Option<i64>,
    pub supplier_id: Option<Uuid>,
    pub blind_receiving: bool,
    pub notes: Option<String>,
    pub lines: Vec<SaveRestockOrderLineRequest>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SendRestockOrderRequest {
    pub order_id: Uuid,
    pub expected_version: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CancelRestockOrderRequest {
    pub order_id: Uuid,
    pub expected_version: i64,
}

pub type SaveRestockOrderHandler =
    Arc<dyn Fn(SaveRestockOrderRequest, &mut Window, &mut App) + Send + Sync>;
pub type SendRestockOrderHandler =
    Arc<dyn Fn(SendRestockOrderRequest, &mut Window, &mut App) + Send + Sync>;
pub type CancelRestockOrderHandler =
    Arc<dyn Fn(CancelRestockOrderRequest, &mut Window, &mut App) + Send + Sync>;
pub type OpenReceivingOrderHandler = Arc<dyn Fn(Uuid, &mut Window, &mut App) + Send + Sync>;

#[derive(Debug, Clone)]
struct ComposerLine {
    id: Option<Uuid>,
    item_id: Uuid,
    item_name: String,
    sku: Option<String>,
    base_unit: CountingUnit,
    destination_location_id: Option<Uuid>,
    unit_cost: Option<String>,
    currency: Option<String>,
    qty_text: String,
    qty_input: Entity<TextInput>,
}

#[derive(Debug, Clone)]
struct ComposerState {
    editing_order_id: Option<Uuid>,
    expected_version: Option<i64>,
    supplier_id: Option<Uuid>,
    blind_receiving: bool,
    notes: String,
    pending_item_id: Option<Uuid>,
    lines: Vec<ComposerLine>,
}

impl Default for ComposerState {
    fn default() -> Self {
        Self {
            editing_order_id: None,
            expected_version: None,
            supplier_id: None,
            blind_receiving: true,
            notes: String::new(),
            pending_item_id: None,
            lines: Vec::new(),
        }
    }
}

/// Momento 3 view («Reposición por proveedor»): manual & suggested orders, draft editing/cancelling,
/// WhatsApp clipboard export, printable modal preview, pagination, and `Draft -> Sent` transitions.
pub struct RestockView {
    focus_handle: FocusHandle,
    data: RestockData,
    focus_field: RestockFocusField,
    line_qty_inputs: Vec<Vec<Entity<TextInput>>>,
    group_paginations: Vec<PaginationState>,
    orders_pagination: PaginationState,
    page_size: usize,
    pending_focus: bool,
    printable_preview: Option<String>,
    show_preview_modal: bool,
    show_composer_modal: bool,
    composer: ComposerState,
    composer_supplier_cb: Entity<SearchableCombobox>,
    composer_item_cb: Entity<SearchableCombobox>,
    composer_add_qty_input: Entity<TextInput>,
    composer_notes_input: Entity<TextInput>,
    host_renders_modals: bool,
    feedback: Option<SharedString>,
    on_toast: Option<ToastSink>,
    on_save_order: Option<SaveRestockOrderHandler>,
    on_send_order: Option<SendRestockOrderHandler>,
    on_cancel_order: Option<CancelRestockOrderHandler>,
    on_open_receiving: Option<OpenReceivingOrderHandler>,
    on_page_size_change: Option<PageSizeChangeHandler>,
}

impl RestockView {
    #[must_use]
    pub fn new(data: RestockData, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        let weak_sup = cx.weak_entity();
        let restore_sup = focus_handle.clone();
        let composer_supplier_cb = cx.new(|cx| {
            SearchableCombobox::new("restock-composer-supplier", "Sin proveedor asignado", cx)
                .with_label("Proveedor")
                .with_empty_option("Sin proveedor")
                .with_restore_focus(restore_sup)
                .on_select(move |sel, _, cx| {
                    let parsed = sel.and_then(|s| Uuid::parse_str(s.as_ref()).ok());
                    let weak = weak_sup.clone();
                    cx.defer(move |cx| {
                        let _ = weak.update(cx, |this, cx| {
                            this.composer.supplier_id = parsed;
                            cx.notify();
                        });
                    });
                })
        });
        let weak_item = cx.weak_entity();
        let restore_item = focus_handle.clone();
        let composer_item_cb = cx.new(|cx| {
            SearchableCombobox::new("restock-composer-item", "Buscar artículo del catálogo...", cx)
                .with_label("Agregar artículo")
                .with_restore_focus(restore_item)
                .on_select(move |sel, _, cx| {
                    let parsed = sel.and_then(|s| Uuid::parse_str(s.as_ref()).ok());
                    let weak = weak_item.clone();
                    cx.defer(move |cx| {
                        let _ = weak.update(cx, |this, cx| {
                            this.composer.pending_item_id = parsed;
                            cx.notify();
                        });
                    });
                })
        });
        let composer_add_qty_input = cx.new(|cx| {
            TextInput::new("restock-composer-add-qty", "1", cx)
                .with_debug_selector("restock-composer-add-qty")
                .with_label("Cant.")
                .with_style(TextInputStyle::Numeric)
                .with_filter(InputFilter::Integer)
                .with_initial_value("1")
        });
        let weak_notes = cx.weak_entity();
        let composer_notes_input = cx.new(|cx| {
            TextInput::new("restock-composer-notes", "Opcional: horario de entrega, referencia...", cx)
                .with_debug_selector("restock-composer-notes")
                .with_label("Notas del pedido (opcional)")
                .with_max_len(2000)
                .on_change(move |_, _, cx| {
                    let weak = weak_notes.clone();
                    cx.defer(move |cx| {
                        let _ = weak.update(cx, |this, cx| {
                            this.composer.notes =
                                this.composer_notes_input.read(cx).value().to_string();
                        });
                    });
                })
        });

        let mut view = Self {
            focus_handle,
            data,
            focus_field: RestockFocusField::None,
            line_qty_inputs: Vec::new(),
            group_paginations: Vec::new(),
            orders_pagination: PaginationState::default(),
            page_size: crate::components::DEFAULT_PAGE_SIZE,
            pending_focus: false,
            printable_preview: None,
            show_preview_modal: false,
            show_composer_modal: false,
            composer: ComposerState::default(),
            composer_supplier_cb,
            composer_item_cb,
            composer_add_qty_input,
            composer_notes_input,
            host_renders_modals: false,
            feedback: None,
            on_toast: None,
            on_save_order: None,
            on_send_order: None,
            on_cancel_order: None,
            on_open_receiving: None,
            on_page_size_change: None,
        };
        view.rebuild_line_inputs(cx);
        view.sync_group_paginations();
        view.sync_composer_comboboxes(cx);
        view
    }

    fn sync_group_paginations(&mut self) {
        self.group_paginations.resize_with(
            self.data.suggestion_groups.len(),
            || PaginationState::new(self.page_size),
        );
        for pg in &mut self.group_paginations {
            pg.page_size = self.page_size.max(1);
        }
    }

    fn sync_composer_comboboxes(&self, cx: &mut Context<Self>) {
        let sup_opts: Vec<ComboboxOption> = self
            .data
            .suppliers
            .iter()
            .map(|s| {
                let mut opt = ComboboxOption::new(s.id.to_string(), s.name.clone());
                let phone = format!(
                    "{} {}",
                    s.phone_code.as_deref().unwrap_or(""),
                    s.phone.as_deref().unwrap_or("")
                );
                let trimmed = phone.trim();
                if !trimmed.is_empty() {
                    opt = opt.with_subtitle(trimmed.to_string());
                }
                opt
            })
            .collect();
        let sup_sel = self
            .composer
            .supplier_id
            .map(|id| SharedString::from(id.to_string()));
        self.composer_supplier_cb.update(cx, |cb, cx| {
            cb.set_options(sup_opts, cx);
            cb.set_selected(sup_sel, cx);
        });

        let item_opts: Vec<ComboboxOption> = self
            .data
            .catalog_items
            .iter()
            .map(|it| {
                let mut opt = ComboboxOption::new(it.id.to_string(), it.name.clone());
                if let Some(sku) = it.sku.as_deref().filter(|s| !s.trim().is_empty()) {
                    opt = opt.with_subtitle(sku.to_string());
                }
                opt
            })
            .collect();
        let item_sel = self
            .composer
            .pending_item_id
            .map(|id| SharedString::from(id.to_string()));
        self.composer_item_cb.update(cx, |cb, cx| {
            cb.set_options(item_opts, cx);
            cb.set_selected(item_sel, cx);
        });
    }

    fn make_composer_qty_input(
        item_id: Uuid,
        initial: String,
        cx: &mut Context<Self>,
    ) -> Entity<TextInput> {
        let weak = cx.weak_entity();
        let id = ElementId::Name(format!("restock-composer-line-qty-{item_id}").into());
        cx.new(|cx| {
            TextInput::new(id, "1", cx)
                .with_debug_selector(format!("restock-composer-line-qty-{item_id}"))
                .with_style(TextInputStyle::Numeric)
                .with_filter(InputFilter::Integer)
                .with_initial_value(initial)
                .on_change(move |_, _, cx| {
                    let weak = weak.clone();
                    cx.defer(move |cx| {
                        let _ = weak.update(cx, |this, cx| {
                            if let Some(line) = this
                                .composer
                                .lines
                                .iter_mut()
                                .find(|l| l.item_id == item_id)
                            {
                                line.qty_text = line.qty_input.read(cx).value().to_string();
                                cx.notify();
                            }
                        });
                    });
                })
        })
    }

    fn rebuild_line_inputs(&mut self, cx: &mut Context<Self>) {
        self.line_qty_inputs = self
            .data
            .suggestion_groups
            .iter()
            .enumerate()
            .map(|(g_idx, group)| {
                group
                    .items
                    .iter()
                    .enumerate()
                    .map(|(l_idx, line)| {
                        let weak = cx.weak_entity();
                        let initial = line.suggested_qty_text.clone();
                        let id = ElementId::Name(format!("restock-qty-{g_idx}-{l_idx}").into());
                        let selector = format!("restock-qty-{g_idx}-{l_idx}");
                        cx.new(|cx| {
                            let input_id = cx.entity_id();
                            TextInput::new(id, "0", cx)
                                .with_debug_selector(selector)
                                .with_style(TextInputStyle::Numeric)
                                .with_filter(InputFilter::Integer)
                                .with_initial_value(initial)
                                .on_change(move |_text, _window, cx| {
                                    let weak = weak.clone();
                                    cx.defer(move |cx| {
                                        let _ = weak.update(cx, |this, cx| {
                                            if let Some(inp) = this
                                                .line_qty_inputs
                                                .get(g_idx)
                                                .and_then(|v| v.get(l_idx))
                                                .filter(|e| e.entity_id() == input_id)
                                            {
                                                let val = inp.read(cx).value().to_string();
                                                if let Some(g) =
                                                    this.data.suggestion_groups.get_mut(g_idx)
                                                    && let Some(l) = g.items.get_mut(l_idx)
                                                {
                                                    l.suggested_qty_text = val;
                                                    cx.notify();
                                                }
                                            }
                                        });
                                    });
                                })
                        })
                    })
                    .collect()
            })
            .collect();
    }

    fn flush_group_inputs(&mut self, group_idx: usize, cx: &App) {
        if let (Some(group), Some(inputs)) = (
            self.data.suggestion_groups.get_mut(group_idx),
            self.line_qty_inputs.get(group_idx),
        ) {
            for (line, inp) in group.items.iter_mut().zip(inputs.iter()) {
                line.suggested_qty_text = inp.read(cx).value().to_string();
            }
        }
    }

    #[must_use]
    pub fn with_host_renders_modals(mut self, enabled: bool) -> Self {
        self.host_renders_modals = enabled;
        self
    }

    #[must_use]
    pub fn with_toast_sink(mut self, sink: ToastSink) -> Self {
        self.on_toast = Some(sink);
        self
    }

    /// Returns `true` when the printable preview or manual order composer modal is currently open.
    #[must_use]
    pub const fn has_active_modal(&self) -> bool {
        self.show_composer_modal || (self.show_preview_modal && self.printable_preview.is_some())
    }

    /// Renders the currently open modal for host-level mounting over the sidebar.
    pub fn render_active_modal(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = active_palette(cx);
        let modal_el = if self.show_composer_modal {
            self.render_composer_modal(p, cx)?
        } else {
            self.render_preview_modal(p, cx)?
        };
        Some(
            div()
                .track_focus(&self.focus_handle)
                .absolute()
                .inset_0()
                .on_key_down(cx.listener(Self::handle_key_down))
                .child(modal_el)
                .into_any_element(),
        )
    }

    fn render_composer_modal(
        &self,
        p: WarehousePalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.show_composer_modal {
            return None;
        }
        let is_editing = self.composer.editing_order_id.is_some();
        let title = if is_editing {
            "Editar borrador de reposición"
        } else {
            "Nuevo pedido manual"
        };

        let mut lines_wrap = div()
            .id("restock-composer-lines")
            .max_h(px(220.0))
            .overflow_y_scroll()
            .rounded_sm()
            .border_1()
            .border_color(p.border_subtle)
            .flex()
            .flex_col();
        if self.composer.lines.is_empty() {
            lines_wrap = lines_wrap.child(render_empty_state(
                p,
                IconName::Package,
                "Sin artículos en el pedido",
                Some("Selecciona un artículo arriba y pulsa «Añadir línea».".into()),
            ));
        } else {
            let total = self.composer.lines.len();
            for (idx, line) in self.composer.lines.iter().enumerate() {
                let item_id = line.item_id;
                lines_wrap = lines_wrap.child(
                    div()
                        .id(ElementId::Name(format!("restock-composer-row-{item_id}").into()))
                        .px_3()
                        .py_2()
                        .when(idx + 1 < total, |r| {
                            r.border_b_1().border_color(p.border_subtle)
                        })
                        .flex()
                        .items_center()
                        .gap_2()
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
                                        .text_size(px(TYPE_BODY))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(p.text_primary)
                                        .child(line.item_name.clone()),
                                )
                                .when_some(line.sku.clone(), |c, sku| {
                                    c.child(
                                        div()
                                            .font_family(FONT_UI)
                                            .text_size(px(TYPE_CAPTION))
                                            .text_color(p.text_muted)
                                            .child(sku),
                                    )
                                }),
                        )
                        .child(div().w(px(96.0)).flex_shrink_0().child(line.qty_input.clone()))
                        .child(
                            div()
                                .w(px(56.0))
                                .flex_shrink_0()
                                .font_family(FONT_UI)
                                .text_size(px(TYPE_CAPTION))
                                .text_color(p.text_muted)
                                .child(unit_label_es(
                                    line.base_unit,
                                    line.qty_text.trim().parse::<u32>().unwrap_or(1),
                                )),
                        )
                        .child(render_button(
                            p,
                            ElementId::Name(format!("btn-restock-remove-line-{idx}").into()),
                            Some(format!("btn-restock-remove-line-{idx}")),
                            "Quitar",
                            Some(IconName::X),
                            ButtonVariant::Ghost,
                            ButtonSize::Sm,
                            false,
                            cx.listener(move |this, _, _, cx| {
                                this.remove_composer_line(item_id, cx);
                            }),
                        )),
                );
            }
        }

        let blind = self.composer.blind_receiving;
        let body = div()
            .flex()
            .flex_col()
            .gap_3()
            .when_some(self.feedback.clone(), |el, msg| {
                el.child(render_feedback_banner(p, None, msg))
            })
            .child(self.composer_supplier_cb.clone())
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_end()
                    .gap_2()
                    .child(div().flex_1().min_w(px(240.0)).child(self.composer_item_cb.clone()))
                    .child(div().w(px(88.0)).child(self.composer_add_qty_input.clone()))
                    .child(render_button(
                        p,
                        "btn-restock-add-line",
                        Some("btn-restock-add-line".to_string()),
                        "Añadir línea",
                        Some(IconName::Plus),
                        ButtonVariant::Secondary,
                        ButtonSize::Md,
                        false,
                        cx.listener(|this, _, _, cx| {
                            this.add_pending_composer_line(cx);
                        }),
                    )),
            )
            .child(lines_wrap)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .font_family(FONT_UI)
                            .text_size(px(TYPE_CAPTION))
                            .text_color(p.text_muted)
                            .child("Modo recepción:"),
                    )
                    .child(render_segmented_tab(
                        p,
                        "restock-composer-std",
                        None,
                        "Estándar",
                        None,
                        !blind,
                        cx.listener(|this, _, _, cx| {
                            this.composer.blind_receiving = false;
                            cx.notify();
                        }),
                    ))
                    .child(render_segmented_tab(
                        p,
                        "restock-composer-blind",
                        None,
                        "A ciegas",
                        None,
                        blind,
                        cx.listener(|this, _, _, cx| {
                            this.composer.blind_receiving = true;
                            cx.notify();
                        }),
                    )),
            )
            .child(self.composer_notes_input.clone())
            .into_any_element();

        let footer = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(render_button(
                p,
                "btn-restock-composer-cancel",
                None,
                "Cerrar",
                Some(IconName::X),
                ButtonVariant::Secondary,
                ButtonSize::Md,
                false,
                cx.listener(|this, _, _, cx| {
                    this.close_composer_modal(cx);
                }),
            ))
            .child(render_button(
                p,
                "btn-restock-composer-wa",
                None,
                "Copiar WhatsApp",
                Some(IconName::Copy),
                ButtonVariant::Secondary,
                ButtonSize::Md,
                self.composer.lines.is_empty(),
                cx.listener(|this, _, window, cx| {
                    this.copy_whatsapp_for_composer(window, cx);
                }),
            ))
            .child(render_button(
                p,
                "btn-restock-save-composer",
                Some("btn-restock-save-composer".to_string()),
                if is_editing {
                    "Actualizar borrador"
                } else {
                    "Guardar borrador"
                },
                Some(IconName::Check),
                ButtonVariant::Primary,
                ButtonSize::Md,
                !self.data.permissions.can_manage(),
                cx.listener(|this, _, window, cx| {
                    this.submit_composer_draft(window, cx);
                }),
            ))
            .into_any_element();

        Some(
            render_modal(
                p,
                "restock-composer-modal",
                Some("restock-composer-modal".to_string()),
                title,
                Some("Agrega artículos del catálogo, ajusta cantidades y elige proveedor.".into()),
                680.0,
                body,
                footer,
                cx.listener(|this, _, _, cx| {
                    this.close_composer_modal(cx);
                }),
            )
            .into_any_element(),
        )
    }

    fn render_preview_modal(
        &self,
        p: WarehousePalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.show_preview_modal {
            return None;
        }
        let txt = self.printable_preview.clone()?;
        let txt_copy = txt.clone();
        let body = div()
            .p_3()
            .rounded_sm()
            .border_1()
            .border_color(p.border_subtle)
            .bg(p.elevated_bg)
            .font_family(FONT_UI)
            .font_features(tabular_nums())
            .text_size(px(TYPE_CAPTION))
            .line_height(px(20.0))
            .text_color(p.text_primary)
            .child(txt)
            .into_any_element();
        let footer = div()
            .flex()
            .items_center()
            .gap_2()
            .child(render_button(
                p,
                "restock-preview-copy",
                None,
                "Copiar texto",
                Some(IconName::Copy),
                ButtonVariant::Primary,
                ButtonSize::Md,
                false,
                cx.listener(move |this, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(txt_copy.clone()));
                    this.show_preview_modal = false;
                    this.set_feedback(Some("Pedido copiado al portapapeles.".into()), cx);
                }),
            ))
            .child(render_button(
                p,
                "restock-preview-close",
                None,
                "Cerrar",
                Some(IconName::X),
                ButtonVariant::Secondary,
                ButtonSize::Md,
                false,
                cx.listener(|this, _, _, cx| {
                    this.close_preview_modal(cx);
                }),
            ))
            .into_any_element();

        Some(
            render_modal(
                p,
                "restock-printable-preview",
                Some("restock-printable-preview".to_string()),
                "Vista previa imprimible",
                Some("Texto listo para enviar por WhatsApp, correo o imprimir.".into()),
                560.0,
                body,
                footer,
                cx.listener(|this, _, _, cx| {
                    this.close_preview_modal(cx);
                }),
            )
            .into_any_element(),
        )
    }

    #[must_use]
    pub fn with_on_save_order(mut self, handler: SaveRestockOrderHandler) -> Self {
        self.on_save_order = Some(handler);
        self
    }

    #[must_use]
    pub fn with_on_send_order(mut self, handler: SendRestockOrderHandler) -> Self {
        self.on_send_order = Some(handler);
        self
    }

    #[must_use]
    pub fn with_on_cancel_order(mut self, handler: CancelRestockOrderHandler) -> Self {
        self.on_cancel_order = Some(handler);
        self
    }

    #[must_use]
    pub fn with_on_open_receiving(mut self, handler: OpenReceivingOrderHandler) -> Self {
        self.on_open_receiving = Some(handler);
        self
    }

    #[must_use]
    pub fn with_on_page_size_change(mut self, handler: PageSizeChangeHandler) -> Self {
        self.on_page_size_change = Some(handler);
        self
    }

    pub fn set_page_size(&mut self, page_size: usize, cx: &mut Context<Self>) {
        self.page_size = page_size.max(1);
        self.orders_pagination.set_page_size(self.page_size);
        for pg in &mut self.group_paginations {
            pg.set_page_size(self.page_size);
        }
        cx.notify();
    }

    pub fn replace_data(&mut self, data: RestockData, cx: &mut Context<Self>) {
        self.data = data;
        self.focus_field = RestockFocusField::None;
        self.rebuild_line_inputs(cx);
        self.sync_group_paginations();
        self.sync_composer_comboboxes(cx);
        cx.notify();
    }

    pub fn open_manual_composer(&mut self, cx: &mut Context<Self>) {
        self.composer = ComposerState::default();
        self.composer_add_qty_input
            .update(cx, |i, cx| i.set_value("1", None, cx));
        self.composer_notes_input
            .update(cx, |i, cx| i.set_value("", None, cx));
        self.sync_composer_comboboxes(cx);
        self.show_preview_modal = false;
        self.show_composer_modal = true;
        self.feedback = None;
        cx.notify();
    }

    pub fn open_edit_draft_composer(&mut self, order_id: Uuid, cx: &mut Context<Self>) -> bool {
        let Some(order) = self
            .data
            .orders
            .iter()
            .find(|o| o.id == order_id && o.status == RestockOrderStatusVm::Draft)
            .cloned()
        else {
            return false;
        };
        let mut lines = Vec::with_capacity(order.items.len());
        for li in order.items {
            let cat_meta = self.data.catalog_items.iter().find(|c| c.id == li.item_id);
            let qty_text = li.requested_qty.to_string();
            let qty_input = Self::make_composer_qty_input(li.item_id, qty_text.clone(), cx);
            lines.push(ComposerLine {
                id: Some(li.id),
                item_id: li.item_id,
                item_name: li.item_name,
                sku: li.sku,
                base_unit: li.base_unit,
                destination_location_id: li
                    .destination_location_id
                    .or_else(|| cat_meta.and_then(|m| m.default_location_id)),
                unit_cost: li
                    .unit_cost
                    .or_else(|| cat_meta.and_then(|m| m.last_unit_cost.clone())),
                currency: li.currency.or_else(|| {
                    cat_meta
                        .filter(|m| {
                            m.last_unit_cost
                                .as_deref()
                                .is_some_and(|s| !s.trim().is_empty())
                        })
                        .and_then(|m| m.currency.clone())
                }),
                qty_text,
                qty_input,
            });
        }
        let notes = order.notes.unwrap_or_default();
        self.composer = ComposerState {
            editing_order_id: Some(order.id),
            expected_version: Some(order.version),
            supplier_id: order.supplier_id,
            blind_receiving: order.blind_receiving,
            notes: notes.clone(),
            pending_item_id: None,
            lines,
        };
        self.composer_add_qty_input
            .update(cx, |i, cx| i.set_value("1", None, cx));
        self.composer_notes_input
            .update(cx, |i, cx| i.set_value(notes, None, cx));
        self.sync_composer_comboboxes(cx);
        self.show_preview_modal = false;
        self.show_composer_modal = true;
        self.feedback = None;
        cx.notify();
        true
    }

    pub fn close_composer_modal(&mut self, cx: &mut Context<Self>) {
        self.composer_supplier_cb.update(cx, |cb, cx| cb.close(cx));
        self.composer_item_cb.update(cx, |cb, cx| cb.close(cx));
        self.show_composer_modal = false;
        self.feedback = None;
        cx.notify();
    }

    pub fn set_composer_supplier(&mut self, supplier_id: Option<Uuid>, cx: &mut Context<Self>) {
        self.composer.supplier_id = supplier_id;
        self.composer_supplier_cb.update(cx, |cb, cx| {
            cb.set_selected(supplier_id.map(|id| SharedString::from(id.to_string())), cx);
        });
        cx.notify();
    }

    pub fn add_composer_line(&mut self, item_id: Uuid, qty: u32, cx: &mut Context<Self>) -> bool {
        if qty == 0 {
            self.set_feedback(Some("La cantidad debe ser un entero mayor que 0.".into()), cx);
            return false;
        }
        let Some(item) = self
            .data
            .catalog_items
            .iter()
            .find(|c| c.id == item_id)
            .cloned()
        else {
            self.set_feedback(Some("Selecciona un artículo válido del catálogo.".into()), cx);
            return false;
        };
        if let Some(existing) = self.composer.lines.iter_mut().find(|l| l.item_id == item_id) {
            let current = existing.qty_text.trim().parse::<u32>().unwrap_or(0);
            let next = current.saturating_add(qty).to_string();
            existing.qty_text = next.clone();
            existing
                .qty_input
                .update(cx, |i, cx| i.set_value(next, None, cx));
        } else {
            let qty_text = qty.to_string();
            let qty_input = Self::make_composer_qty_input(item_id, qty_text.clone(), cx);
            self.composer.lines.push(ComposerLine {
                id: None,
                item_id: item.id,
                item_name: item.name,
                sku: item.sku,
                base_unit: item.base_unit,
                destination_location_id: item.default_location_id,
                unit_cost: item.last_unit_cost.clone(),
                currency: item
                    .last_unit_cost
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .and_then(|_| item.currency.clone()),
                qty_text,
                qty_input,
            });
            if self.composer.supplier_id.is_none() && item.preferred_supplier_id.is_some() {
                self.set_composer_supplier(item.preferred_supplier_id, cx);
            }
        }
        self.composer.pending_item_id = None;
        self.composer_item_cb.update(cx, |cb, cx| cb.set_selected(None, cx));
        self.composer_add_qty_input
            .update(cx, |i, cx| i.set_value("1", None, cx));
        self.feedback = None;
        cx.notify();
        true
    }

    fn add_pending_composer_line(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(item_id) = self.composer.pending_item_id.or_else(|| {
            self.composer_item_cb
                .read(cx)
                .selected_id()
                .and_then(|s| Uuid::parse_str(s.as_ref()).ok())
        }) else {
            self.set_feedback(Some("Selecciona un artículo del desplegable antes de añadir.".into()), cx);
            return false;
        };
        let qty = self
            .composer_add_qty_input
            .read(cx)
            .value()
            .trim()
            .parse::<u32>()
            .unwrap_or(0);
        self.add_composer_line(item_id, qty, cx)
    }

    pub fn remove_composer_line(&mut self, item_id: Uuid, cx: &mut Context<Self>) {
        self.composer.lines.retain(|l| l.item_id != item_id);
        cx.notify();
    }

    pub fn set_composer_line_qty(&mut self, item_id: Uuid, qty_text: impl Into<String>, cx: &mut Context<Self>) {
        let q = qty_text.into();
        if let Some(line) = self.composer.lines.iter_mut().find(|l| l.item_id == item_id) {
            line.qty_text = q.clone();
            line.qty_input.update(cx, |i, cx| i.set_value(q, None, cx));
            cx.notify();
        }
    }

    fn copy_whatsapp_for_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        for line in &mut self.composer.lines {
            line.qty_text = line.qty_input.read(cx).value().to_string();
        }
        let supplier_name = self
            .composer
            .supplier_id
            .and_then(|sid| self.data.suppliers.iter().find(|s| s.id == sid))
            .map_or_else(|| "Sin proveedor".to_string(), |s| s.name.clone());
        let mut wa_lines = Vec::new();
        for l in &self.composer.lines {
            let qty = l.qty_text.trim().parse::<u32>().unwrap_or(0);
            if qty > 0 {
                wa_lines.push(RestockOrderLine {
                    sku: l.sku.clone(),
                    item_name: l.item_name.clone(),
                    suggested_qty: qty,
                    counting_unit: l.base_unit,
                    pack_size_note: None,
                    uom_pack: None,
                });
            }
        }
        if wa_lines.is_empty() {
            self.set_feedback(Some("Incluye al menos una línea con cantidad > 0.".into()), cx);
            return false;
        }
        let group = SupplierRestockGroup {
            supplier_id: self.composer.supplier_id,
            supplier_name,
            lines: wa_lines,
        };
        let text = format_whatsapp_order(&group, &self.data.workspace_name);
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.set_feedback(Some("Pedido copiado al portapapeles para WhatsApp.".into()), cx);
        let _ = window;
        true
    }

    pub fn submit_composer_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.data.permissions.can_manage() {
            self.set_feedback(
                Some("Sin permiso 'inventory_manage' para guardar pedidos de reposición.".into()),
                cx,
            );
            return false;
        }
        self.composer.notes = self.composer_notes_input.read(cx).value().to_string();
        let qty_values: Vec<String> = self
            .composer
            .lines
            .iter()
            .map(|l| l.qty_input.read(cx).value().to_string())
            .collect();
        let mut lines = Vec::new();
        let mut invalid_name: Option<String> = None;
        for (line, qty_text) in self.composer.lines.iter_mut().zip(qty_values) {
            line.qty_text = qty_text;
            let Ok(qty) = line.qty_text.trim().parse::<u32>() else {
                invalid_name = Some(line.item_name.clone());
                break;
            };
            if qty > 0 {
                lines.push(SaveRestockOrderLineRequest {
                    id: line.id,
                    item_id: line.item_id,
                    requested_qty: qty,
                    destination_location_id: line.destination_location_id,
                    unit_cost: line.unit_cost.clone(),
                    currency: line.currency.clone(),
                });
            }
        }
        if let Some(name) = invalid_name {
            self.set_feedback(
                Some(format!("Cantidad inválida para '{name}': usa un entero.").into()),
                cx,
            );
            return false;
        }
        if lines.is_empty() {
            self.set_feedback(
                Some("Añade al menos un artículo con cantidad > 0 para guardar el borrador.".into()),
                cx,
            );
            return false;
        }
        let notes_opt = {
            let trimmed = self.composer.notes.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        };
        let req = SaveRestockOrderRequest {
            order_id: self.composer.editing_order_id,
            expected_version: self.composer.expected_version,
            supplier_id: self.composer.supplier_id,
            blind_receiving: self.composer.blind_receiving,
            notes: notes_opt,
            lines,
        };
        self.composer_supplier_cb.update(cx, |cb, cx| cb.close(cx));
        self.composer_item_cb.update(cx, |cb, cx| cb.close(cx));
        self.feedback = None;
        cx.notify();
        if let Some(handler) = self.on_save_order.clone() {
            handler(req, window, cx);
        }
        true
    }

    pub fn confirm_composer_saved(&mut self, cx: &mut Context<Self>) {
        if self.show_composer_modal {
            self.show_composer_modal = false;
            self.composer_supplier_cb.update(cx, |cb, cx| cb.close(cx));
            self.composer_item_cb.update(cx, |cb, cx| cb.close(cx));
            cx.notify();
        }
    }

    pub fn set_feedback(&mut self, message: Option<SharedString>, cx: &mut Context<Self>) {
        let normalized = normalize_feedback_message(message);
        self.feedback = normalized.clone();
        if let Some(msg) = normalized {
            emit_toast_deferred(
                self.on_toast.as_ref(),
                infer_toast_tone(msg.as_ref()),
                msg.as_ref(),
                cx,
            );
        }
        cx.notify();
    }

    #[must_use]
    pub fn feedback(&self) -> Option<&str> {
        self.feedback.as_deref()
    }

    #[must_use]
    pub fn printable_preview(&self) -> Option<&str> {
        self.printable_preview.as_deref()
    }

    #[must_use]
    pub const fn is_preview_modal_open(&self) -> bool {
        self.show_preview_modal
    }

    pub fn close_preview_modal(&mut self, cx: &mut Context<Self>) {
        self.show_preview_modal = false;
        cx.notify();
    }

    #[must_use]
    pub fn data(&self) -> &RestockData {
        &self.data
    }

    pub fn set_group_blind_receiving(
        &mut self,
        group_idx: usize,
        blind: bool,
        cx: &mut Context<Self>,
    ) {
        if let Some(g) = self.data.suggestion_groups.get_mut(group_idx) {
            g.blind_receiving = blind;
            cx.notify();
        }
    }

    pub fn set_line_qty_text(
        &mut self,
        group_idx: usize,
        line_idx: usize,
        qty_text: String,
        cx: &mut Context<Self>,
    ) {
        if let Some(group) = self.data.suggestion_groups.get_mut(group_idx)
            && let Some(line) = group.items.get_mut(line_idx)
        {
            line.suggested_qty_text = qty_text.clone();
            if let Some(inp) = self
                .line_qty_inputs
                .get(group_idx)
                .and_then(|v| v.get(line_idx))
            {
                inp.update(cx, |i, cx| i.set_value(qty_text, None, cx));
            }
            cx.notify();
        }
    }

    #[must_use]
    pub fn build_whatsapp_text(&self, group_idx: usize) -> Option<String> {
        let group = self.data.suggestion_groups.get(group_idx)?;
        let lines: Vec<RestockOrderLine> = group
            .items
            .iter()
            .filter_map(|it| {
                let qty = it.suggested_qty_text.trim().parse::<u32>().ok()?;
                if qty == 0 {
                    return None;
                }
                Some(RestockOrderLine {
                    sku: it.sku.clone(),
                    item_name: it.item_name.clone(),
                    suggested_qty: qty,
                    counting_unit: it.base_unit,
                    pack_size_note: it.pack_size_note.clone(),
                    uom_pack: it.uom_pack.clone(),
                })
            })
            .collect();
        if lines.is_empty() {
            return None;
        }
        let sup_group = SupplierRestockGroup {
            supplier_id: group.supplier_id,
            supplier_name: group.supplier_name.clone(),
            lines,
        };
        Some(format_whatsapp_order(&sup_group, &self.data.workspace_name))
    }

    pub fn copy_whatsapp_for_group(
        &mut self,
        group_idx: usize,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.flush_group_inputs(group_idx, cx);
        let Some(text) = self.build_whatsapp_text(group_idx) else {
            self.set_feedback(
                Some("Incluye al menos un artículo con cantidad > 0 para copiar.".into()),
                cx,
            );
            return false;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
        self.printable_preview = Some(text);
        self.set_feedback(Some("Pedido copiado al portapapeles para WhatsApp.".into()), cx);
        true
    }

    pub fn toggle_printable_preview(&mut self, group_idx: usize, cx: &mut Context<Self>) {
        if self.show_preview_modal {
            self.show_preview_modal = false;
            cx.notify();
        } else {
            self.flush_group_inputs(group_idx, cx);
            if let Some(txt) = self.build_whatsapp_text(group_idx) {
                self.printable_preview = Some(txt);
                self.show_preview_modal = true;
                self.focus_field = RestockFocusField::None;
                self.pending_focus = true;
                self.feedback = None;
                cx.notify();
            } else {
                self.set_feedback(
                    Some("Incluye al menos un artículo con cantidad > 0 para previsualizar.".into()),
                    cx,
                );
            }
        }
    }

    pub fn submit_draft_for_group(
        &mut self,
        group_idx: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.data.permissions.can_manage() {
            self.set_feedback(
                Some("Sin permiso 'inventory_manage' para crear borradores de reposición.".into()),
                cx,
            );
            return false;
        }
        self.flush_group_inputs(group_idx, cx);
        let Some(group) = self.data.suggestion_groups.get(group_idx) else {
            return false;
        };
        let mut lines = Vec::new();
        for it in &group.items {
            let Ok(qty) = it.suggested_qty_text.trim().parse::<u32>() else {
                self.set_feedback(
                    Some(
                        format!("Cantidad inválida para '{}': usa un entero.", it.item_name).into(),
                    ),
                    cx,
                );
                return false;
            };
            if qty > 0 {
                lines.push(SaveRestockOrderLineRequest {
                    id: None,
                    item_id: it.item_id,
                    requested_qty: qty,
                    destination_location_id: it.default_location_id,
                    unit_cost: it.last_unit_cost.clone(),
                    currency: it
                        .last_unit_cost
                        .as_deref()
                        .filter(|s| !s.trim().is_empty())
                        .and_then(|_| it.currency.clone()),
                });
            }
        }
        if lines.is_empty() {
            self.set_feedback(
                Some("Selecciona al menos una cantidad > 0 para guardar borrador.".into()),
                cx,
            );
            return false;
        }
        let req = SaveRestockOrderRequest {
            order_id: None,
            expected_version: None,
            supplier_id: group.supplier_id,
            blind_receiving: group.blind_receiving,
            notes: None,
            lines,
        };
        self.feedback = None;
        cx.notify();
        if let Some(handler) = self.on_save_order.clone() {
            handler(req, window, cx);
        }
        true
    }

    pub fn trigger_send_order(
        &mut self,
        order_id: Uuid,
        expected_version: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.data.permissions.can_manage() {
            self.set_feedback(
                Some("Sin permiso 'inventory_manage' para marcar órdenes como enviadas.".into()),
                cx,
            );
            return false;
        }
        self.feedback = None;
        cx.notify();
        if let Some(handler) = self.on_send_order.clone() {
            handler(
                SendRestockOrderRequest {
                    order_id,
                    expected_version,
                },
                window,
                cx,
            );
        }
        true
    }

    pub fn trigger_cancel_order(
        &mut self,
        order_id: Uuid,
        expected_version: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.data.permissions.can_manage() {
            self.set_feedback(
                Some("Sin permiso 'inventory_manage' para cancelar órdenes.".into()),
                cx,
            );
            return false;
        }
        self.feedback = None;
        cx.notify();
        if let Some(handler) = self.on_cancel_order.clone() {
            handler(
                CancelRestockOrderRequest {
                    order_id,
                    expected_version,
                },
                window,
                cx,
            );
        }
        true
    }

    pub fn trigger_open_receiving(
        &mut self,
        order_id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(handler) = self.on_open_receiving.clone() {
            handler(order_id, window, cx);
        }
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.key.eq_ignore_ascii_case("escape") {
            if self.show_composer_modal {
                self.close_composer_modal(cx);
            } else if self.show_preview_modal {
                self.close_preview_modal(cx);
            } else {
                self.focus_field = RestockFocusField::None;
                let fh = self.focus_handle.clone();
                window.focus(&fh, cx);
                cx.notify();
            }
            cx.stop_propagation();
        }
    }

    fn render_workflow_guide(&self, p: WarehousePalette) -> impl IntoElement {
        let steps = [
            (
                "1. Revisa sugerencias",
                "Artículos con existencias en o por debajo de su mínimo, agrupados por proveedor.",
            ),
            (
                "2. Genera el pedido",
                "Ajusta cantidades, copia el mensaje para WhatsApp o guarda un borrador.",
            ),
            (
                "3. Envía y recibe",
                "Marca el borrador como «Enviada» para registrar su entrada en Recepción.",
            ),
        ];

        let mut row = div()
            .flex_shrink_0()
            .rounded_md()
            .border_1()
            .border_color(p.border_subtle)
            .bg(p.surface_bg)
            .p_3()
            .flex()
            .flex_wrap()
            .gap_3();

        for (idx, (title, desc)) in steps.into_iter().enumerate() {
            row = row.child(
                div()
                    .flex_1()
                    .min_w(px(210.0))
                    .px_2p5()
                    .py_2()
                    .rounded_sm()
                    .bg(p.elevated_bg)
                    .border_1()
                    .border_color(p.border_subtle)
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .child(
                        div()
                            .font_family(FONT_DISPLAY)
                            .text_size(px(TYPE_CAPTION))
                            .line_height(px(16.0))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(if idx == 0 {
                                p.accent_soft_fg
                            } else {
                                p.text_primary
                            })
                            .child(title),
                    )
                    .child(
                        div()
                            .font_family(FONT_UI)
                            .text_size(px(TYPE_CAPTION))
                            .line_height(px(20.0))
                            .text_color(p.text_muted)
                            .child(desc),
                    ),
            );
        }
        row
    }
}

impl Focusable for RestockView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for RestockView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.pending_focus {
            self.pending_focus = false;
            let fh = self.focus_handle.clone();
            window.focus(&fh, cx);
        }
        let p = active_palette(cx);

        let suggested_items_total: usize = self
            .data
            .suggestion_groups
            .iter()
            .map(|g| g.items.len())
            .sum();
        let active_orders_count = self
            .data
            .orders
            .iter()
            .filter(|o| {
                matches!(
                    o.status,
                    RestockOrderStatusVm::Draft
                        | RestockOrderStatusVm::Sent
                        | RestockOrderStatusVm::Receiving
                )
            })
            .count();

        let kpi_strip = div()
            .flex_shrink_0()
            .flex()
            .flex_wrap()
            .gap_3()
            .child(render_kpi_tile(
                p,
                "restock-kpi-items",
                None,
                "POR REPONER",
                suggested_items_total.to_string(),
                Some("Artículos bajo mínimo o par".into()),
                IconName::Package,
                if suggested_items_total > 0 {
                    StatusTone::Warning
                } else {
                    StatusTone::Ok
                },
                false,
                None,
            ))
            .child(render_kpi_tile(
                p,
                "restock-kpi-groups",
                None,
                "PROVEEDORES",
                self.data.suggestion_groups.len().to_string(),
                Some("Pedidos sugeridos agrupados".into()),
                IconName::Buildings,
                StatusTone::Neutral,
                false,
                None,
            ))
            .child(render_kpi_tile(
                p,
                "restock-kpi-orders",
                None,
                "ÓRDENES ACTIVAS",
                active_orders_count.to_string(),
                Some(format!("{} en historial", self.data.orders.len()).into()),
                IconName::Truck,
                StatusTone::Neutral,
                false,
                None,
            ));

        let mut cards = div().flex_shrink_0().flex().flex_col().gap_3();
        if self.data.suggestion_groups.is_empty() {
            cards = cards.child(render_section_panel(
                p,
                "restock-empty-suggestions",
                None,
                "Sin sugerencias de reposición",
                None,
                None,
                render_empty_state_with_action(
                    p,
                    IconName::CheckCircle,
                    "Todo el inventario supera el mínimo configurado",
                    Some("No hay artículos bajo mínimo hoy, pero puedes crear un pedido manual.".into()),
                    self.data.permissions.can_manage().then(|| {
                        render_button(
                            p,
                            "btn-restock-empty-manual",
                            None,
                            "Nuevo pedido manual",
                            Some(IconName::Plus),
                            ButtonVariant::Primary,
                            ButtonSize::Md,
                            false,
                            cx.listener(|this, _, _, cx| {
                                this.open_manual_composer(cx);
                            }),
                        )
                        .into_any_element()
                    }),
                )
                .into_any_element(),
            ));
        } else {
            for (g_idx, group) in self.data.suggestion_groups.iter().enumerate() {
                let sug_cols = [
                    TableColumn::flex("ARTÍCULO", 180.0, TableAlign::Left),
                    TableColumn::fixed("ACTUAL", 84.0, TableAlign::Right),
                    TableColumn::fixed("MÍNIMO", 84.0, TableAlign::Right),
                    TableColumn::fixed("PAR", 84.0, TableAlign::Right),
                    TableColumn::fixed("CANTIDAD A PEDIR", 156.0, TableAlign::Right),
                ];
                let mut lines_table = div()
                    .id(ElementId::Name(format!("restock-lines-{g_idx}").into()))
                    .border_t_1()
                    .border_b_1()
                    .border_color(p.border_subtle)
                    .flex()
                    .flex_col()
                    .child(render_table_columns_header(p, &sug_cols));
                let total_lines = group.items.len();
                let group_pg = self
                    .group_paginations
                    .get(g_idx)
                    .copied()
                    .unwrap_or_else(|| PaginationState::new(self.page_size));
                let range = group_pg.slice_range(total_lines);
                for l_idx in range.clone() {
                    let line = &group.items[l_idx];
                    let unit_qty = line
                        .suggested_qty_text
                        .trim()
                        .parse::<u32>()
                        .unwrap_or(line.par_level);
                    let unit_text = unit_label_es(line.base_unit, unit_qty);
                    lines_table = lines_table.child(
                        div()
                            .id(ElementId::Name(format!("restock-line-{g_idx}-{l_idx}").into()))
                            .px_3()
                            .py_2()
                            .when(l_idx + 1 < range.end, |r| {
                                r.border_b_1().border_color(p.border_subtle)
                            })
                            .hover(move |s| s.bg(p.elevated_bg))
                            .flex()
                            .items_center()
                            .gap_3()
                            // Col 1: ARTÍCULO
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(180.0))
                                    .overflow_hidden()
                                    .flex()
                                    .flex_col()
                                    .gap_0p5()
                                    .child(
                                        div()
                                            .truncate()
                                            .font_family(FONT_UI)
                                            .text_size(px(TYPE_BODY))
                                            .line_height(px(24.0))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(p.text_primary)
                                            .child(line.item_name.clone()),
                                    )
                                    .when_some(line.sku.clone(), |col, sku| {
                                        col.child(
                                            div()
                                                .font_family(FONT_UI)
                                                .text_size(px(TYPE_CAPTION))
                                                .line_height(px(16.0))
                                                .text_color(p.text_muted)
                                                .child(sku),
                                        )
                                    }),
                            )
                            // Col 2: ACTUAL
                            .child(
                                div()
                                    .w(px(84.0))
                                    .flex_shrink_0()
                                    .font_family(FONT_UI)
                                    .font_features(tabular_nums())
                                    .text_size(px(TYPE_BODY))
                                    .line_height(px(24.0))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(p.text_primary)
                                    .text_right()
                                    .child(line.current_qty.to_string()),
                            )
                            // Col 3: MÍNIMO
                            .child(
                                div()
                                    .w(px(84.0))
                                    .flex_shrink_0()
                                    .font_family(FONT_UI)
                                    .font_features(tabular_nums())
                                    .text_size(px(TYPE_CAPTION))
                                    .line_height(px(20.0))
                                    .text_color(p.text_muted)
                                    .text_right()
                                    .child(line.min_stock.to_string()),
                            )
                            // Col 4: PAR
                            .child(
                                div()
                                    .w(px(84.0))
                                    .flex_shrink_0()
                                    .font_family(FONT_UI)
                                    .font_features(tabular_nums())
                                    .text_size(px(TYPE_CAPTION))
                                    .line_height(px(20.0))
                                    .text_color(p.text_muted)
                                    .text_right()
                                    .child(line.par_level.to_string()),
                            )
                            // Col 5: CANTIDAD A PEDIR
                            .child(
                                div()
                                    .w(px(156.0))
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .justify_end()
                                    .gap_2()
                                    .when_some(
                                        self.line_qty_inputs
                                            .get(g_idx)
                                            .and_then(|v| v.get(l_idx))
                                            .cloned(),
                                        |el, inp| el.child(inp),
                                    )
                                    .child(
                                        div()
                                            .font_family(FONT_UI)
                                            .text_size(px(TYPE_CAPTION))
                                            .line_height(px(16.0))
                                            .text_color(p.text_muted)
                                            .child(unit_text),
                                    ),
                            ),
                    );
                }

                let blind = group.blind_receiving;
                let header_toggle = div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .font_family(FONT_UI)
                            .text_size(px(TYPE_CAPTION))
                            .line_height(px(16.0))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(p.text_muted)
                            .child("Modo recepción:"),
                    )
                    .child(render_segmented_tab(
                        p,
                        ElementId::Name(format!("restock-std-{g_idx}").into()),
                        None,
                        "Estándar",
                        None,
                        !blind,
                        cx.listener(move |this, _, _, cx| {
                            this.set_group_blind_receiving(g_idx, false, cx);
                        }),
                    ))
                    .child(render_segmented_tab(
                        p,
                        ElementId::Name(format!("restock-blind-{g_idx}").into()),
                        None,
                        "A ciegas",
                        None,
                        blind,
                        cx.listener(move |this, _, _, cx| {
                            this.set_group_blind_receiving(g_idx, true, cx);
                        }),
                    ))
                    .into_any_element();

                let card_subtitle = if group.supplier_id.is_none() {
                    format!(
                        "{} artículo(s) sugerido(s) · Sin proveedor preferido en Catálogo (puedes pedir o asignarlo al editar el artículo).",
                        group.items.len()
                    )
                } else {
                    format!("{} artículo(s) sugerido(s) para pedir", group.items.len())
                };

                let body = div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .when(blind, |col| {
                        col.child(
                            div()
                                .font_family(FONT_UI)
                                .text_size(px(TYPE_CAPTION))
                                .line_height(px(20.0))
                                .text_color(p.text_muted)
                                .child("Modo a ciegas activo: al recibir la mercancía no se mostrará la cantidad solicitada para asegurar un conteo real."),
                        )
                    })
                    .child(render_table_scroll_wrap(
                        ElementId::Name(format!("restock-lines-scroll-{g_idx}").into()),
                        table_min_width_px(&sug_cols, 0.0),
                        lines_table.into_any_element(),
                    ))
                    .child(render_table_pagination(
                        p,
                        ElementId::Name(format!("restock-lines-pg-{g_idx}").into()),
                        group_pg,
                        total_lines,
                        cx.listener(move |this, next_page, _, cx| {
                            this.sync_group_paginations();
                            if let Some(pg) = this.group_paginations.get_mut(g_idx) {
                                pg.set_page(*next_page, total_lines);
                            }
                            cx.notify();
                        }),
                        cx.listener(|this, new_size, window, cx| {
                            this.set_page_size(*new_size, cx);
                            if let Some(cb) = this.on_page_size_change.clone() {
                                cb(*new_size, window, cx);
                            }
                        }),
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(render_button(
                                p,
                                ElementId::Name(format!("restock-wa-{g_idx}").into()),
                                None,
                                "Copiar para WhatsApp",
                                Some(IconName::Copy),
                                if g_idx == 0 {
                                    ButtonVariant::Primary
                                } else {
                                    ButtonVariant::Ink
                                },
                                ButtonSize::Sm,
                                false,
                                cx.listener(move |this, _, window, cx| {
                                    this.copy_whatsapp_for_group(g_idx, window, cx);
                                }),
                            ))
                            .child(render_button(
                                p,
                                ElementId::Name(format!("restock-print-{g_idx}").into()),
                                None,
                                "Vista imprimible",
                                Some(IconName::Printer),
                                ButtonVariant::Secondary,
                                ButtonSize::Sm,
                                false,
                                cx.listener(move |this, _, window, cx| {
                                    this.toggle_printable_preview(g_idx, cx);
                                    this.focus_handle.focus(window, cx);
                                }),
                            ))
                            .child(render_button(
                                p,
                                ElementId::Name(format!("restock-save-{g_idx}").into()),
                                None,
                                "Guardar borrador",
                                Some(IconName::Check),
                                ButtonVariant::Ink,
                                ButtonSize::Sm,
                                !self.data.permissions.can_manage(),
                                cx.listener(move |this, _, window, cx| {
                                    this.submit_draft_for_group(g_idx, window, cx);
                                }),
                            )),
                    )
                    .into_any_element();

                cards = cards.child(render_section_panel(
                    p,
                    ElementId::Name(format!("restock-card-{g_idx}").into()),
                    None,
                    group.supplier_name.clone(),
                    Some(card_subtitle.into()),
                    Some(header_toggle),
                    body,
                ));
            }
        }

        let order_cols = [
            TableColumn::flex("PROVEEDOR", 180.0, TableAlign::Left),
            TableColumn::fixed("ESTADO", 132.0, TableAlign::Left),
            TableColumn::fixed("LÍNEAS", 84.0, TableAlign::Right),
            TableColumn::fixed("RECEPCIÓN", 112.0, TableAlign::Left),
            TableColumn::fixed("ACCIONES", 320.0, TableAlign::Right),
        ];
        let mut orders_table = div()
            .id("restock-orders-table")
            .flex()
            .flex_col()
            .child(render_table_columns_header(p, &order_cols));
        let total_orders = self.data.orders.len();
        let orders_range = self.orders_pagination.slice_range(total_orders);
        if self.data.orders.is_empty() {
            orders_table = orders_table.child(render_empty_state(
                p,
                IconName::ArrowsClockwise,
                "Sin órdenes de reposición registradas",
                Some("Guarda un borrador o crea un pedido manual para seguirlo hasta Recepción.".into()),
            ));
        } else {
            for idx in orders_range.clone() {
                let ord = &self.data.orders[idx];
                let (_icon, st_label) = ord.status.badge();
                let (st_icon, st_tone) = ord.status.icon_and_tone();
                let ord_id = ord.id;
                let ord_ver = ord.version;
                let can_manage = self.data.permissions.can_manage();
                let can_edit = ord.status == RestockOrderStatusVm::Draft && can_manage;
                let can_send = ord.status == RestockOrderStatusVm::Draft && can_manage;
                let can_cancel = matches!(
                    ord.status,
                    RestockOrderStatusVm::Draft | RestockOrderStatusVm::Sent
                ) && can_manage;
                let can_receive = matches!(
                    ord.status,
                    RestockOrderStatusVm::Sent | RestockOrderStatusVm::Receiving
                ) && self.data.permissions.can_use();
                let is_received = ord.status == RestockOrderStatusVm::Received;

                orders_table = orders_table.child(
                    div()
                        .id(ElementId::Name(format!("restock-order-row-{ord_id}").into()))
                        .px_3()
                        .py_2p5()
                        .when(idx + 1 < orders_range.end, |r| {
                            r.border_b_1().border_color(p.border_subtle)
                        })
                        .hover(move |s| s.bg(p.elevated_bg))
                        .flex()
                        .items_center()
                        .gap_3()
                        // Col 1: PROVEEDOR
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(180.0))
                                .truncate()
                                .font_family(FONT_UI)
                                .text_size(px(TYPE_BODY))
                                .line_height(px(24.0))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(p.text_primary)
                                .child(
                                    ord.supplier_name
                                        .clone()
                                        .unwrap_or_else(|| "Sin proveedor".to_string()),
                                ),
                        )
                        // Col 2: ESTADO
                        .child(
                            div()
                                .w(px(132.0))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .child(render_status_badge(p, st_tone, st_icon, st_label)),
                        )
                        // Col 3: LÍNEAS
                        .child(
                            div()
                                .w(px(84.0))
                                .flex_shrink_0()
                                .font_family(FONT_UI)
                                .font_features(tabular_nums())
                                .text_size(px(TYPE_CAPTION))
                                .line_height(px(20.0))
                                .text_color(p.text_secondary)
                                .text_right()
                                .child(if ord.items.len() == 1 {
                                    "1 línea".to_string()
                                } else {
                                    format!("{} líneas", ord.items.len())
                                }),
                        )
                        // Col 4: RECEPCIÓN
                        .child(
                            div()
                                .w(px(112.0))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .child(render_tech_tag(
                                    p,
                                    if ord.blind_receiving {
                                        "A ciegas"
                                    } else {
                                        "Estándar"
                                    },
                                )),
                        )
                        // Col 5: ACCIONES
                        .child(
                            div()
                                .w(px(320.0))
                                .flex_shrink_0()
                                .flex()
                                .justify_end()
                                .gap_1p5()
                                .when(can_edit, |el| {
                                    el.child(render_button(
                                        p,
                                        ElementId::Name(format!("btn-restock-edit-{ord_id}").into()),
                                        Some(format!("btn-restock-edit-{ord_id}")),
                                        "Editar",
                                        None,
                                        ButtonVariant::Secondary,
                                        ButtonSize::Sm,
                                        false,
                                        cx.listener(move |this, _, _, cx| {
                                            this.open_edit_draft_composer(ord_id, cx);
                                        }),
                                    ))
                                })
                                .when(can_send, |el| {
                                    el.child(render_button(
                                        p,
                                        ElementId::Name(format!("restock-send-{ord_id}").into()),
                                        None,
                                        "Marcar enviada",
                                        Some(IconName::ArrowRight),
                                        ButtonVariant::Ink,
                                        ButtonSize::Sm,
                                        false,
                                        cx.listener(move |this, _, window, cx| {
                                            this.trigger_send_order(ord_id, ord_ver, window, cx);
                                        }),
                                    ))
                                })
                                .when(can_receive, |el| {
                                    el.child(render_button(
                                        p,
                                        ElementId::Name(format!("restock-recv-{ord_id}").into()),
                                        None,
                                        "Recibir",
                                        Some(IconName::Truck),
                                        ButtonVariant::Ink,
                                        ButtonSize::Sm,
                                        false,
                                        cx.listener(move |this, _, window, cx| {
                                            this.trigger_open_receiving(ord_id, window, cx);
                                        }),
                                    ))
                                })
                                .when(is_received, |el| {
                                    el.child(render_button(
                                        p,
                                        ElementId::Name(format!("restock-summary-{ord_id}").into()),
                                        None,
                                        "Ver resumen",
                                        None,
                                        ButtonVariant::Secondary,
                                        ButtonSize::Sm,
                                        false,
                                        cx.listener(move |this, _, window, cx| {
                                            this.trigger_open_receiving(ord_id, window, cx);
                                        }),
                                    ))
                                })
                                .when(can_cancel, |el| {
                                    el.child(render_button(
                                        p,
                                        ElementId::Name(format!("btn-restock-cancel-{ord_id}").into()),
                                        Some(format!("btn-restock-cancel-{ord_id}")),
                                        "Cancelar",
                                        None,
                                        ButtonVariant::Ghost,
                                        ButtonSize::Sm,
                                        false,
                                        cx.listener(move |this, _, window, cx| {
                                            this.trigger_cancel_order(ord_id, ord_ver, window, cx);
                                        }),
                                    ))
                                }),
                        ),
                );
            }
        }

        let active_inline_modal = if self.host_renders_modals {
            None
        } else if self.show_composer_modal {
            self.render_composer_modal(p, cx)
        } else {
            self.render_preview_modal(p, cx)
        };

        let header_cta = self.data.permissions.can_manage().then(|| {
            render_button(
                p,
                "btn-restock-new-manual",
                Some("btn-restock-new-manual".to_string()),
                "Nuevo pedido manual",
                Some(IconName::Plus),
                ButtonVariant::Primary,
                ButtonSize::Md,
                false,
                cx.listener(|this, _, _, cx| {
                    this.open_manual_composer(cx);
                }),
            )
            .into_any_element()
        });

        div()
            .id("restock-view")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_key_down))
            .relative()
            .size_full()
            .bg(p.app_bg)
            .font_family(FONT_UI)
            .child(
                div()
                    .id("restock-view-scroll")
                    .size_full()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .p_5()
                    .child(render_page_header(
                        p,
                        "Reposición por proveedor",
                        Some(
                            "Crea pedidos manuales o usa sugerencias bajo mínimo, copia para WhatsApp y sigue hasta Recepción."
                                .into(),
                        ),
                        header_cta,
                    ))
                    .child(self.render_workflow_guide(p))
                    .child(kpi_strip)
                    .when(self.on_toast.is_none(), |el| {
                        el.when_some(self.feedback.clone(), |el2, msg| {
                            el2.child(render_feedback_banner(p, None, msg))
                        })
                    })
                    .child(cards)
                    .child(render_section_panel_flush(
                        p,
                        "restock-orders-section",
                        None,
                        "Órdenes de reposición registradas",
                        Some("Flujo: Borrador → Marcar enviada → Recibir pedido en Recepción.".into()),
                        None,
                        div()
                            .flex()
                            .flex_col()
                            .child(render_table_scroll_wrap(
                                "restock-orders-scroll",
                                table_min_width_px(&order_cols, 0.0),
                                orders_table.into_any_element(),
                            ))
                            .child(render_table_pagination(
                                p,
                                "restock-orders-pg",
                                self.orders_pagination,
                                total_orders,
                                cx.listener(move |this, next_page, _, cx| {
                                    this.orders_pagination.set_page(*next_page, total_orders);
                                    cx.notify();
                                }),
                                cx.listener(|this, new_size, window, cx| {
                                    this.set_page_size(*new_size, cx);
                                    if let Some(cb) = this.on_page_size_change.clone() {
                                        cb(*new_size, window, cx);
                                    }
                                }),
                            ))
                            .into_any_element(),
                    )),
            )
            .when_some(active_inline_modal, |root, modal_el| root.child(modal_el))
    }
}
