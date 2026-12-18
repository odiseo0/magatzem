use std::sync::Arc;

use gpui::prelude::FluentBuilder;
use gpui::{
    App, ClipboardItem, Context, ElementId, FocusHandle, Focusable, InteractiveElement,
    IntoElement, KeyDownEvent, ParentElement, Render, SharedString, StatefulInteractiveElement,
    Styled, Window, div, px,
};
use magatzem_core::whatsapp::{
    RestockOrderLine, SupplierRestockGroup, UomPackDisplay, format_whatsapp_order,
};
use magatzem_core::{CountingUnit, WorkspacePermissions};
use uuid::Uuid;

use crate::dashboard::unit_label_es;
use crate::theme::{QUICK_ACTION_MIN_PX, WarehousePalette, tabular_nums};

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
pub struct RestockData {
    pub workspace_name: String,
    pub permissions: WorkspacePermissions,
    pub suggestion_groups: Vec<RestockSuggestionGroupVm>,
    pub orders: Vec<RestockOrderVm>,
}

impl Default for RestockData {
    fn default() -> Self {
        Self {
            workspace_name: String::new(),
            permissions: WorkspacePermissions::none(),
            suggestion_groups: Vec::new(),
            orders: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveRestockOrderLineRequest {
    pub item_id: Uuid,
    pub requested_qty: u32,
    pub destination_location_id: Option<Uuid>,
    pub unit_cost: Option<String>,
    pub currency: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveRestockOrderRequest {
    pub supplier_id: Option<Uuid>,
    pub blind_receiving: bool,
    pub lines: Vec<SaveRestockOrderLineRequest>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SendRestockOrderRequest {
    pub order_id: Uuid,
    pub expected_version: i64,
}

pub type SaveRestockOrderHandler =
    Arc<dyn Fn(SaveRestockOrderRequest, &mut Window, &mut App) + Send + Sync>;
pub type SendRestockOrderHandler =
    Arc<dyn Fn(SendRestockOrderRequest, &mut Window, &mut App) + Send + Sync>;
pub type OpenReceivingOrderHandler = Arc<dyn Fn(Uuid, &mut Window, &mut App) + Send + Sync>;

/// Momento 3 view («¿Qué toca pedir hoy?»): supplier cards, WhatsApp clipboard export,
/// printable plain-text preview, draft persistence, and `Draft -> Sent` transitions.
pub struct RestockView {
    focus_handle: FocusHandle,
    palette: WarehousePalette,
    data: RestockData,
    focus_field: RestockFocusField,
    printable_preview: Option<String>,
    feedback: Option<SharedString>,
    on_save_order: Option<SaveRestockOrderHandler>,
    on_send_order: Option<SendRestockOrderHandler>,
    on_open_receiving: Option<OpenReceivingOrderHandler>,
}

impl RestockView {
    #[must_use]
    pub fn new(data: RestockData, cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            palette: WarehousePalette::dark(),
            data,
            focus_field: RestockFocusField::None,
            printable_preview: None,
            feedback: None,
            on_save_order: None,
            on_send_order: None,
            on_open_receiving: None,
        }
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
    pub fn with_on_open_receiving(mut self, handler: OpenReceivingOrderHandler) -> Self {
        self.on_open_receiving = Some(handler);
        self
    }

    pub fn replace_data(&mut self, data: RestockData, cx: &mut Context<Self>) {
        self.data = data;
        self.focus_field = RestockFocusField::None;
        cx.notify();
    }

    pub fn set_feedback(&mut self, message: Option<SharedString>, cx: &mut Context<Self>) {
        self.feedback = message;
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
            line.suggested_qty_text = qty_text;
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
        let Some(text) = self.build_whatsapp_text(group_idx) else {
            self.feedback = Some("Incluye al menos un artículo con cantidad > 0 para copiar.".into());
            cx.notify();
            return false;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
        self.printable_preview = Some(text);
        self.feedback = Some("Pedido copiado al portapapeles para WhatsApp.".into());
        cx.notify();
        true
    }

    pub fn toggle_printable_preview(&mut self, group_idx: usize, cx: &mut Context<Self>) {
        if self.printable_preview.is_some() {
            self.printable_preview = None;
        } else {
            self.printable_preview = self.build_whatsapp_text(group_idx);
        }
        cx.notify();
    }

    pub fn submit_draft_for_group(
        &mut self,
        group_idx: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.data.permissions.can_manage() {
            self.feedback =
                Some("Sin permiso 'inventory_manage' para crear borradores de reposición.".into());
            cx.notify();
            return false;
        }
        let Some(group) = self.data.suggestion_groups.get(group_idx) else {
            return false;
        };
        let mut lines = Vec::new();
        for it in &group.items {
            let Ok(qty) = it.suggested_qty_text.trim().parse::<u32>() else {
                self.feedback = Some(
                    format!("Cantidad inválida para '{}': usa un entero.", it.item_name).into(),
                );
                cx.notify();
                return false;
            };
            if qty > 0 {
                lines.push(SaveRestockOrderLineRequest {
                    item_id: it.item_id,
                    requested_qty: qty,
                    destination_location_id: it.default_location_id,
                    unit_cost: it.last_unit_cost.clone(),
                    currency: it.currency.clone(),
                });
            }
        }
        if lines.is_empty() {
            self.feedback = Some("Selecciona al menos una cantidad > 0 para guardar borrador.".into());
            cx.notify();
            return false;
        }
        let req = SaveRestockOrderRequest {
            supplier_id: group.supplier_id,
            blind_receiving: group.blind_receiving,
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
            self.feedback =
                Some("Sin permiso 'inventory_manage' para marcar órdenes como enviadas.".into());
            cx.notify();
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
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let RestockFocusField::LineQty {
            group_idx,
            line_idx,
        } = self.focus_field
        else {
            return;
        };
        if event.keystroke.key.eq_ignore_ascii_case("escape") {
            self.focus_field = RestockFocusField::None;
            cx.notify();
            return;
        }
        if event.keystroke.key.eq_ignore_ascii_case("backspace") {
            if let Some(g) = self.data.suggestion_groups.get_mut(group_idx)
                && let Some(l) = g.items.get_mut(line_idx)
                && l.suggested_qty_text.pop().is_some()
            {
                cx.notify();
            }
            return;
        }
        if let Some(text) = event.keystroke.key_char.as_deref()
            && !text.is_empty()
            && text.chars().all(|c| c.is_ascii_digit())
            && let Some(g) = self.data.suggestion_groups.get_mut(group_idx)
            && let Some(l) = g.items.get_mut(line_idx)
        {
            if l.suggested_qty_text == "0" {
                l.suggested_qty_text.clear();
            }
            l.suggested_qty_text.push_str(text);
            cx.notify();
        }
    }
}

impl Focusable for RestockView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for RestockView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;

        let mut cards = div().flex().flex_col().gap_3();
        for (g_idx, group) in self.data.suggestion_groups.iter().enumerate() {
            let mut lines_box = div().flex().flex_col().gap_1p5();
            for (l_idx, line) in group.items.iter().enumerate() {
                let focused = matches!(
                    self.focus_field,
                    RestockFocusField::LineQty {
                        group_idx,
                        line_idx
                    } if group_idx == g_idx && line_idx == l_idx
                );
                lines_box = lines_box.child(
                    div()
                        .id(ElementId::Name(format!("restock-line-{g_idx}-{l_idx}").into()))
                        .p_2()
                        .rounded_sm()
                        .bg(p.elevated_bg)
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(p.text_primary)
                                        .child(line.item_name.clone()),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .font_features(tabular_nums())
                                        .text_color(p.text_muted)
                                        .child(format!(
                                            "Actual: {} · Mín: {} · Par: {} ({})",
                                            line.current_qty,
                                            line.min_stock,
                                            line.par_level,
                                            unit_label_es(line.base_unit, line.par_level)
                                        )),
                                ),
                        )
                        .child(
                            div()
                                .id(ElementId::Name(format!("restock-qty-{g_idx}-{l_idx}").into()))
                                .min_w(px(64.0))
                                .min_h(px(QUICK_ACTION_MIN_PX))
                                .px_2()
                                .rounded_sm()
                                .border_1()
                                .border_color(if focused { p.border_active } else { p.border_subtle })
                                .bg(p.app_bg)
                                .text_xs()
                                .font_features(tabular_nums())
                                .text_color(p.text_primary)
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.focus_field = RestockFocusField::LineQty {
                                        group_idx: g_idx,
                                        line_idx: l_idx,
                                    };
                                    this.focus_handle.focus(window, cx);
                                    cx.notify();
                                }))
                                .child(line.suggested_qty_text.clone()),
                        ),
                );
            }

            let blind = group.blind_receiving;
            cards = cards.child(
                div()
                    .id(ElementId::Name(format!("restock-card-{g_idx}").into()))
                    .p_3()
                    .rounded_md()
                    .border_1()
                    .border_color(p.border_subtle)
                    .bg(p.surface_bg)
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(p.text_primary)
                                    .child(group.supplier_name.clone()),
                            )
                            .child(
                                div()
                                    .id(ElementId::Name(format!("restock-blind-{g_idx}").into()))
                                    .min_h(px(QUICK_ACTION_MIN_PX))
                                    .px_2p5()
                                    .rounded_sm()
                                    .border_1()
                                    .border_color(if blind { p.border_active } else { p.border_subtle })
                                    .bg(p.elevated_bg)
                                    .text_xs()
                                    .text_color(p.text_primary)
                                    .flex()
                                    .items_center()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.set_group_blind_receiving(g_idx, !blind, cx);
                                    }))
                                    .child(if blind {
                                        "☑ Recepción a ciegas"
                                    } else {
                                        "☐ Recepción estándar"
                                    }),
                            ),
                    )
                    .child(lines_box)
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .child(
                                div()
                                    .id(ElementId::Name(format!("restock-wa-{g_idx}").into()))
                                    .min_h(px(QUICK_ACTION_MIN_PX))
                                    .px_3()
                                    .rounded_sm()
                                    .bg(p.ok_bg)
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(p.ok_fg)
                                    .flex()
                                    .items_center()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.copy_whatsapp_for_group(g_idx, window, cx);
                                    }))
                                    .child("⎘ Copiar para WhatsApp"),
                            )
                            .child(
                                div()
                                    .id(ElementId::Name(format!("restock-print-{g_idx}").into()))
                                    .min_h(px(QUICK_ACTION_MIN_PX))
                                    .px_3()
                                    .rounded_sm()
                                    .border_1()
                                    .border_color(p.border_subtle)
                                    .bg(p.elevated_bg)
                                    .text_xs()
                                    .text_color(p.text_primary)
                                    .flex()
                                    .items_center()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.toggle_printable_preview(g_idx, cx);
                                    }))
                                    .child("⎙ Vista imprimible"),
                            )
                            .child(
                                div()
                                    .id(ElementId::Name(format!("restock-save-{g_idx}").into()))
                                    .min_h(px(QUICK_ACTION_MIN_PX))
                                    .px_3()
                                    .rounded_sm()
                                    .bg(p.accent_bg)
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(p.accent_fg)
                                    .flex()
                                    .items_center()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.submit_draft_for_group(g_idx, window, cx);
                                    }))
                                    .child("✎ Guardar borrador"),
                            ),
                    ),
            );
        }

        let mut orders_box = div().flex().flex_col().gap_2();
        for ord in &self.data.orders {
            let (icon, st_label) = ord.status.badge();
            let ord_id = ord.id;
            let ord_ver = ord.version;
            let can_send =
                ord.status == RestockOrderStatusVm::Draft && self.data.permissions.can_manage();
            let can_receive = matches!(
                ord.status,
                RestockOrderStatusVm::Sent | RestockOrderStatusVm::Receiving
            ) && self.data.permissions.can_use();

            orders_box = orders_box.child(
                div()
                    .p_2p5()
                    .rounded_sm()
                    .border_1()
                    .border_color(p.border_subtle)
                    .bg(p.surface_bg)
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
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .px_2()
                                            .py_0p5()
                                            .rounded_sm()
                                            .bg(p.elevated_bg)
                                            .text_xs()
                                            .text_color(p.text_primary)
                                            .child(format!("{icon} {st_label}")),
                                    )
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(p.text_primary)
                                            .child(
                                                ord.supplier_name
                                                    .clone()
                                                    .unwrap_or_else(|| "Sin proveedor".to_string()),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .font_features(tabular_nums())
                                    .text_color(p.text_muted)
                                    .child(format!(
                                        "{} líneas · {}",
                                        ord.items.len(),
                                        if ord.blind_receiving {
                                            "Recepción a ciegas"
                                        } else {
                                            "Recepción estándar"
                                        }
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .when(can_send, |el| {
                                el.child(
                                    div()
                                        .id(ElementId::Name(format!("restock-send-{ord_id}").into()))
                                        .min_h(px(QUICK_ACTION_MIN_PX))
                                        .px_3()
                                        .rounded_sm()
                                        .bg(p.accent_bg)
                                        .text_xs()
                                        .text_color(p.accent_fg)
                                        .flex()
                                        .items_center()
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.trigger_send_order(ord_id, ord_ver, window, cx);
                                        }))
                                        .child("→ Marcar como enviada"),
                                )
                            })
                            .when(can_receive, |el| {
                                el.child(
                                    div()
                                        .id(ElementId::Name(format!("restock-recv-{ord_id}").into()))
                                        .min_h(px(QUICK_ACTION_MIN_PX))
                                        .px_3()
                                        .rounded_sm()
                                        .bg(p.ok_bg)
                                        .text_xs()
                                        .text_color(p.ok_fg)
                                        .flex()
                                        .items_center()
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.trigger_open_receiving(ord_id, window, cx);
                                        }))
                                        .child("⇩ Recibir pedido"),
                                )
                            }),
                    ),
            );
        }

        div()
            .id("restock-view")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_key_down))
            .size_full()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .bg(p.app_bg)
            .child(
                div()
                    .text_lg()
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(p.text_primary)
                    .child("↻ Reposición por proveedor — ¿Qué toca pedir hoy?"),
            )
            .when_some(self.feedback.clone(), |el, msg| {
                el.child(
                    div()
                        .px_3()
                        .py_2()
                        .rounded_sm()
                        .bg(p.elevated_bg)
                        .border_1()
                        .border_color(p.border_active)
                        .text_xs()
                        .text_color(p.text_primary)
                        .child(msg),
                )
            })
            .when_some(self.printable_preview.clone(), |el, txt| {
                el.child(
                    div()
                        .id("restock-printable-preview")
                        .debug_selector(|| "restock-printable-preview".to_string())
                        .p_3()
                        .rounded_sm()
                        .border_1()
                        .border_color(p.border_subtle)
                        .bg(p.surface_bg)
                        .text_xs()
                        .text_color(p.text_primary)
                        .child(txt),
                )
            })
            .child(cards)
            .child(
                div()
                    .text_sm()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(p.text_primary)
                    .child("Órdenes de reposición registradas"),
            )
            .child(orders_box)
    }
}
