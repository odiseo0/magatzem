use std::sync::Arc;

use gpui::prelude::FluentBuilder;
use gpui::{
    App, AppContext, Context, ElementId, Entity, FocusHandle, Focusable, InteractiveElement,
    IntoElement, KeyDownEvent, ParentElement, Render, SharedString, StatefulInteractiveElement,
    Styled, Window, div, px,
};
use magatzem_core::{CaptureMethod, CountingUnit, ItemKind, WorkspacePermissions};
use uuid::Uuid;

use crate::components::{
    ButtonSize, ButtonVariant, InputFilter, StatusTone, TableAlign, TableColumn, TextInput,
    TextInputStyle, ToastSink, emit_toast_deferred, infer_toast_tone, normalize_feedback_message,
    render_button, render_empty_state, render_feedback_banner, render_filter_chip,
    render_page_header, render_status_badge, render_table_columns_header_with_inset,
    render_table_scroll_wrap, render_table_shell, render_tech_tag, table_min_width_px,
};
use crate::dashboard::{HidKeyHandler, unit_label_es};
use crate::fonts::FONT_UI;
use crate::icons::IconName;
use crate::restock_view::RestockOrderStatusVm;
use crate::theme::{TYPE_BODY, TYPE_CAPTION, active_palette};

/// Active keyboard input field inside [`ReceivingView`], isolating edits from HID barcode scans.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ReceivingFocusField {
    #[default]
    None,
    CountedQty,
    BatchCode,
    ExpiresAt,
    UnitCost,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceivingLineVm {
    pub order_item_id: Uuid,
    pub item_id: Uuid,
    pub item_name: String,
    pub sku: Option<String>,
    pub barcode: Option<String>,
    pub item_kind: ItemKind,
    pub base_unit: CountingUnit,
    pub requested_qty: u32,
    pub destination_location_id: Option<Uuid>,
    pub counted_text: String,
    pub batch_code: String,
    pub expires_at: String,
    pub unit_cost: String,
    pub currency: String,
    pub discrepancy_qty: Option<i32>,
    pub capture_method: CaptureMethod,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceivingOrderVm {
    pub order_id: Uuid,
    pub supplier_name: Option<String>,
    pub status: RestockOrderStatusVm,
    pub blind_receiving: bool,
    pub expected_version: i64,
    pub lines: Vec<ReceivingLineVm>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceivingData {
    pub permissions: WorkspacePermissions,
    pub locations: Vec<(Uuid, String)>,
    pub orders: Vec<ReceivingOrderVm>,
    pub selected_order_id: Option<Uuid>,
}

impl Default for ReceivingData {
    fn default() -> Self {
        Self {
            permissions: WorkspacePermissions::none(),
            locations: Vec::new(),
            orders: Vec::new(),
            selected_order_id: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceiveOrderLineRequest {
    pub order_item_id: Uuid,
    pub item_id: Uuid,
    pub destination_location_id: Option<Uuid>,
    pub counted_qty: u32,
    pub batch_code: Option<String>,
    pub expires_at: Option<String>,
    pub unit_cost: Option<String>,
    pub currency: Option<String>,
    pub capture_method: CaptureMethod,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceiveOrderRequest {
    pub order_id: Uuid,
    pub expected_version: i64,
    pub lines: Vec<ReceiveOrderLineRequest>,
}

pub type SubmitReceiveOrderHandler =
    Arc<dyn Fn(ReceiveOrderRequest, &mut Window, &mut App) + Send + Sync>;

struct ReceivingLineInputs {
    counted: Entity<TextInput>,
    batch_code: Entity<TextInput>,
    expires_at: Entity<TextInput>,
}

/// Momento 4 (~2 min): Blind Receiving (`blind_receiving` hides `requested_qty` prior to confirm,
/// discloses `batch_code` + `expires_at` strictly for `expirable_consumable`, supports HID scanning).
pub struct ReceivingView {
    focus_handle: FocusHandle,
    data: ReceivingData,
    selected_line: usize,
    focus_field: ReceivingFocusField,
    line_inputs: Vec<ReceivingLineInputs>,
    pending_focus: bool,
    feedback: Option<SharedString>,
    on_submit_receive: Option<SubmitReceiveOrderHandler>,
    on_toast: Option<ToastSink>,
    on_hid_key: Option<HidKeyHandler>,
}

impl ReceivingView {
    #[must_use]
    pub fn new(data: ReceivingData, cx: &mut Context<Self>) -> Self {
        let mut view = Self {
            focus_handle: cx.focus_handle(),
            data,
            selected_line: 0,
            focus_field: ReceivingFocusField::None,
            line_inputs: Vec::new(),
            pending_focus: false,
            feedback: None,
            on_submit_receive: None,
            on_toast: None,
            on_hid_key: None,
        };
        view.rebuild_line_inputs(cx);
        view
    }

    fn rebuild_line_inputs(&mut self, cx: &mut Context<Self>) {
        let Some(order) = self.selected_order().cloned() else {
            self.line_inputs.clear();
            return;
        };
        self.line_inputs = order
            .lines
            .iter()
            .enumerate()
            .map(|(idx, line)| {
                let weak_qty = cx.weak_entity();
                let weak_qty_focus = cx.weak_entity();
                let qty_id = ElementId::Name(format!("recv-counted-{idx}").into());
                let qty_sel = format!("recv-counted-{idx}");
                let counted_init = line.counted_text.clone();
                let counted = cx.new(|cx| {
                    let input_id = cx.entity_id();
                    TextInput::new(qty_id, "0", cx)
                        .with_debug_selector(qty_sel)
                        .with_style(TextInputStyle::Numeric)
                        .with_filter(InputFilter::Integer)
                        .with_initial_value(counted_init)
                        .on_focus(move |_window, cx| {
                            let weak = weak_qty_focus.clone();
                            cx.defer(move |cx| {
                                let _ = weak.update(cx, |this, cx| {
                                    if this
                                        .line_inputs
                                        .get(idx)
                                        .is_some_and(|li| li.counted.entity_id() == input_id)
                                    {
                                        this.selected_line = idx;
                                        this.focus_field = ReceivingFocusField::CountedQty;
                                        cx.notify();
                                    }
                                });
                            });
                        })
                        .on_change(move |_text, _window, cx| {
                            let weak = weak_qty.clone();
                            cx.defer(move |cx| {
                                let _ = weak.update(cx, |this, cx| {
                                    if let Some(li) = this
                                        .line_inputs
                                        .get(idx)
                                        .filter(|li| li.counted.entity_id() == input_id)
                                    {
                                        let val = li.counted.read(cx).value().to_string();
                                        if let Some(ord) = this.selected_order_mut()
                                            && let Some(l) = ord.lines.get_mut(idx)
                                        {
                                            l.counted_text = val;
                                            this.selected_line = idx;
                                            this.focus_field = ReceivingFocusField::CountedQty;
                                            cx.notify();
                                        }
                                    }
                                });
                            });
                        })
                });

                let weak_batch = cx.weak_entity();
                let weak_batch_focus = cx.weak_entity();
                let batch_sel = format!("recv-batch-code-{idx}");
                let batch_init = line.batch_code.clone();
                let batch_code = cx.new(|cx| {
                    let input_id = cx.entity_id();
                    TextInput::new(ElementId::Name(batch_sel.clone().into()), "Ej. LOT-2026-01", cx)
                        .with_debug_selector(batch_sel)
                        .with_label("Lote *")
                        .with_initial_value(batch_init)
                        .on_focus(move |_window, cx| {
                            let weak = weak_batch_focus.clone();
                            cx.defer(move |cx| {
                                let _ = weak.update(cx, |this, cx| {
                                    if this
                                        .line_inputs
                                        .get(idx)
                                        .is_some_and(|li| li.batch_code.entity_id() == input_id)
                                    {
                                        this.selected_line = idx;
                                        this.focus_field = ReceivingFocusField::BatchCode;
                                        cx.notify();
                                    }
                                });
                            });
                        })
                        .on_change(move |_text, _window, cx| {
                            let weak = weak_batch.clone();
                            cx.defer(move |cx| {
                                let _ = weak.update(cx, |this, cx| {
                                    if let Some(li) = this
                                        .line_inputs
                                        .get(idx)
                                        .filter(|li| li.batch_code.entity_id() == input_id)
                                    {
                                        let val = li.batch_code.read(cx).value().to_string();
                                        if let Some(ord) = this.selected_order_mut()
                                            && let Some(l) = ord.lines.get_mut(idx)
                                        {
                                            l.batch_code = val;
                                            this.selected_line = idx;
                                            this.focus_field = ReceivingFocusField::BatchCode;
                                            cx.notify();
                                        }
                                    }
                                });
                            });
                        })
                });

                let weak_exp = cx.weak_entity();
                let weak_exp_focus = cx.weak_entity();
                let expiry_sel = format!("recv-batch-expiry-{idx}");
                let expiry_init = line.expires_at.clone();
                let expires_at = cx.new(|cx| {
                    let input_id = cx.entity_id();
                    TextInput::new(ElementId::Name(expiry_sel.clone().into()), "2027-06-30", cx)
                        .with_debug_selector(expiry_sel)
                        .with_label("Caducidad (AAAA-MM-DD) *")
                        .with_filter(InputFilter::DateIso)
                        .with_max_len(10)
                        .with_initial_value(expiry_init)
                        .on_focus(move |_window, cx| {
                            let weak = weak_exp_focus.clone();
                            cx.defer(move |cx| {
                                let _ = weak.update(cx, |this, cx| {
                                    if this
                                        .line_inputs
                                        .get(idx)
                                        .is_some_and(|li| li.expires_at.entity_id() == input_id)
                                    {
                                        this.selected_line = idx;
                                        this.focus_field = ReceivingFocusField::ExpiresAt;
                                        cx.notify();
                                    }
                                });
                            });
                        })
                        .on_change(move |_text, _window, cx| {
                            let weak = weak_exp.clone();
                            cx.defer(move |cx| {
                                let _ = weak.update(cx, |this, cx| {
                                    if let Some(li) = this
                                        .line_inputs
                                        .get(idx)
                                        .filter(|li| li.expires_at.entity_id() == input_id)
                                    {
                                        let val = li.expires_at.read(cx).value().to_string();
                                        if let Some(ord) = this.selected_order_mut()
                                            && let Some(l) = ord.lines.get_mut(idx)
                                        {
                                            l.expires_at = val;
                                            this.selected_line = idx;
                                            this.focus_field = ReceivingFocusField::ExpiresAt;
                                            cx.notify();
                                        }
                                    }
                                });
                            });
                        })
                });

                ReceivingLineInputs {
                    counted,
                    batch_code,
                    expires_at,
                }
            })
            .collect();
    }

    fn any_input_focused(&self, window: &Window, cx: &App) -> bool {
        self.line_inputs.iter().any(|li| {
            li.counted.read(cx).is_focused(window)
                || li.batch_code.read(cx).is_focused(window)
                || li.expires_at.read(cx).is_focused(window)
        })
    }

    fn flush_line_inputs(&mut self, cx: &App) {
        let values: Vec<(String, String, String)> = self
            .line_inputs
            .iter()
            .map(|li| {
                (
                    li.counted.read(cx).value().to_string(),
                    li.batch_code.read(cx).value().to_string(),
                    li.expires_at.read(cx).value().to_string(),
                )
            })
            .collect();
        if let Some(order) = self.selected_order_mut() {
            for (line, (counted, batch, exp)) in order.lines.iter_mut().zip(values) {
                line.counted_text = counted;
                line.batch_code = batch;
                line.expires_at = exp;
            }
        }
    }

    #[must_use]
    pub fn with_on_submit_receive(mut self, handler: SubmitReceiveOrderHandler) -> Self {
        self.on_submit_receive = Some(handler);
        self
    }

    #[must_use]
    pub fn with_toast_sink(mut self, sink: ToastSink) -> Self {
        self.on_toast = Some(sink);
        self
    }

    #[must_use]
    pub fn with_on_hid_key(mut self, handler: HidKeyHandler) -> Self {
        self.on_hid_key = Some(handler);
        self
    }

    pub fn replace_data(&mut self, data: ReceivingData, cx: &mut Context<Self>) {
        self.data = data;
        self.selected_line = 0;
        self.focus_field = ReceivingFocusField::None;
        self.rebuild_line_inputs(cx);
        cx.notify();
    }

    pub fn select_order(&mut self, order_id: Uuid, cx: &mut Context<Self>) {
        if self.data.orders.iter().any(|o| o.order_id == order_id) {
            self.data.selected_order_id = Some(order_id);
            self.selected_line = 0;
            self.focus_field = ReceivingFocusField::None;
            self.feedback = None;
            self.rebuild_line_inputs(cx);
            cx.notify();
        }
    }

    pub fn select_line(&mut self, idx: usize, field: ReceivingFocusField, cx: &mut Context<Self>) {
        self.selected_line = idx;
        self.focus_field = field;
        self.pending_focus = true;
        cx.notify();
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
    pub fn data(&self) -> &ReceivingData {
        &self.data
    }

    pub fn set_line_values(
        &mut self,
        line_idx: usize,
        counted_text: String,
        batch_code: Option<String>,
        expires_at: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if let Some(order) = self.selected_order_mut()
            && let Some(line) = order.lines.get_mut(line_idx)
        {
            line.counted_text = counted_text.clone();
            if let Some(bc) = batch_code.clone() {
                line.batch_code = bc;
            }
            if let Some(exp) = expires_at.clone() {
                line.expires_at = exp;
            }
            if let Some(li) = self.line_inputs.get(line_idx) {
                li.counted
                    .update(cx, |i, cx| i.set_value(counted_text, None, cx));
                if let Some(bc) = batch_code {
                    li.batch_code.update(cx, |i, cx| i.set_value(bc, None, cx));
                }
                if let Some(exp) = expires_at {
                    li.expires_at.update(cx, |i, cx| i.set_value(exp, None, cx));
                }
            }
            cx.notify();
        }
    }

    pub fn submit_receive(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.data.permissions.can_use() {
            self.set_feedback(
                Some("Sin permiso 'inventory_use' para confirmar recepciones.".into()),
                cx,
            );
            return false;
        }
        self.flush_line_inputs(cx);
        let Some(order) = self.selected_order().cloned() else {
            self.set_feedback(Some("No hay una orden de reposición seleccionada.".into()), cx);
            return false;
        };
        if !matches!(
            order.status,
            RestockOrderStatusVm::Sent | RestockOrderStatusVm::Receiving
        ) {
            self.set_feedback(
                Some("Solo se pueden recibir órdenes enviadas o en recepción.".into()),
                cx,
            );
            return false;
        }

        let mut req_lines = Vec::with_capacity(order.lines.len());
        for line in &order.lines {
            let Ok(counted_qty) = line.counted_text.trim().parse::<u32>() else {
                self.set_feedback(
                    Some(format!("Cantidad contada inválida para '{}'.", line.item_name).into()),
                    cx,
                );
                return false;
            };
            let batch_code = non_empty(&line.batch_code);
            let expires_at = non_empty(&line.expires_at);
            if counted_qty > 0
                && line.item_kind == ItemKind::ExpirableConsumable
                && (batch_code.is_none() || expires_at.as_deref().is_none_or(|d| !is_iso_date(d)))
            {
                self.set_feedback(
                    Some(
                        format!(
                            "'{}' es caducable: ingresa código de lote y vencimiento (AAAA-MM-DD).",
                            line.item_name
                        )
                        .into(),
                    ),
                    cx,
                );
                return false;
            }
            let unit_cost = non_empty(&line.unit_cost);
            let currency = unit_cost.as_ref().and_then(|_| non_empty(&line.currency));
            req_lines.push(ReceiveOrderLineRequest {
                order_item_id: line.order_item_id,
                item_id: line.item_id,
                destination_location_id: line.destination_location_id,
                counted_qty,
                batch_code,
                expires_at,
                unit_cost,
                currency,
                capture_method: line.capture_method,
            });
        }

        let req = ReceiveOrderRequest {
            order_id: order.order_id,
            expected_version: order.expected_version,
            lines: req_lines,
        };
        self.feedback = None;
        cx.notify();
        if let Some(handler) = self.on_submit_receive.clone() {
            handler(req, window, cx);
        }
        true
    }

    fn selected_order(&self) -> Option<&ReceivingOrderVm> {
        let sel = self.data.selected_order_id;
        sel.and_then(|id| self.data.orders.iter().find(|o| o.order_id == id))
            .or_else(|| self.data.orders.first())
    }

    fn selected_order_mut(&mut self) -> Option<&mut ReceivingOrderVm> {
        let sel = self
            .data
            .selected_order_id
            .or_else(|| self.data.orders.first().map(|o| o.order_id))?;
        self.data.orders.iter_mut().find(|o| o.order_id == sel)
    }

    fn apply_hid_scan(&mut self, scanned: &str, cx: &mut Context<Self>) {
        let needle = scanned.trim();
        if needle.is_empty() {
            return;
        }
        let Some(order) = self.selected_order_mut() else {
            return;
        };
        if let Some((idx, line)) = order.lines.iter_mut().enumerate().find(|(_, l)| {
            l.barcode
                .as_deref()
                .is_some_and(|b| b.eq_ignore_ascii_case(needle))
                || l.sku
                    .as_deref()
                    .is_some_and(|s| s.eq_ignore_ascii_case(needle))
        }) {
            let next = line
                .counted_text
                .trim()
                .parse::<u32>()
                .unwrap_or(0)
                .saturating_add(1);
            line.counted_text = next.to_string();
            line.capture_method = CaptureMethod::Barcode;
            let name = line.item_name.clone();
            self.selected_line = idx;
            if let Some(li) = self.line_inputs.get(idx) {
                li.counted
                    .update(cx, |i, cx| i.set_value(next.to_string(), None, cx));
            }
            self.set_feedback(Some(format!("Escaneado +1: {name} ({next})").into()), cx);
        }
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.key.eq_ignore_ascii_case("escape") {
            self.focus_field = ReceivingFocusField::None;
            let fh = self.focus_handle.clone();
            window.focus(&fh, cx);
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.focus_field == ReceivingFocusField::None
            && !self.any_input_focused(window, cx)
            && let Some(hid) = self.on_hid_key.as_ref()
            && let Some(code) = hid(event)
        {
            self.apply_hid_scan(&code, cx);
            cx.stop_propagation();
        }
    }
}

impl Focusable for ReceivingView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for ReceivingView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.pending_focus {
            self.pending_focus = false;
            let fh = match (self.line_inputs.get(self.selected_line), self.focus_field) {
                (Some(li), ReceivingFocusField::CountedQty) => li.counted.focus_handle(cx),
                (Some(li), ReceivingFocusField::BatchCode) => li.batch_code.focus_handle(cx),
                (Some(li), ReceivingFocusField::ExpiresAt) => li.expires_at.focus_handle(cx),
                _ => self.focus_handle.clone(),
            };
            window.focus(&fh, cx);
        }
        let p = active_palette(cx);
        let current = self.selected_order().cloned();

        let mut order_pills = div().flex_shrink_0().flex().flex_wrap().gap_2();
        for ord in &self.data.orders {
            let active = current.as_ref().is_some_and(|c| c.order_id == ord.order_id);
            let oid = ord.order_id;
            let (_icon, st) = ord.status.badge();
            order_pills = order_pills.child(render_filter_chip(
                p,
                ElementId::Name(format!("recv-ord-{oid}").into()),
                None,
                format!(
                    "{st} · {}",
                    ord.supplier_name.as_deref().unwrap_or("Sin proveedor")
                ),
                active,
                cx.listener(move |this, _, _, cx| {
                    this.select_order(oid, cx);
                }),
            ));
        }

        let reveal_expected = current
            .as_ref()
            .is_some_and(|o| !o.blind_receiving || o.status == RestockOrderStatusVm::Received);
        let mut header_cols = vec![
            TableColumn::flex("ARTÍCULO", 180.0, TableAlign::Left),
            TableColumn::fixed("SKU", 116.0, TableAlign::Left),
        ];
        if reveal_expected {
            header_cols.push(TableColumn::fixed("SOLICITADO", 112.0, TableAlign::Right));
        }
        header_cols.push(TableColumn::fixed("CONTEO FÍSICO", 136.0, TableAlign::Center));
        if reveal_expected {
            header_cols.push(TableColumn::fixed("DIFERENCIA", 132.0, TableAlign::Right));
        }

        let mut table_rows = div()
            .flex()
            .flex_col()
            .child(render_table_columns_header_with_inset(
                p,
                3.0,
                &header_cols,
            ));
        let can_confirm = current.as_ref().is_some_and(|o| {
            matches!(
                o.status,
                RestockOrderStatusVm::Sent | RestockOrderStatusVm::Receiving
            ) && self.data.permissions.can_use()
        });
        let total_order_lines = current.as_ref().map_or(0, |o| o.lines.len());
        let counted_lines = current.as_ref().map_or(0, |o| {
            o.lines
                .iter()
                .filter(|l| l.counted_text.trim().parse::<u32>().is_ok())
                .count()
        });

        if let Some(ref order) = current {
            let reveal_expected =
                !order.blind_receiving || order.status == RestockOrderStatusVm::Received;

            if order.lines.is_empty() {
                table_rows = table_rows.child(render_empty_state(
                    p,
                    IconName::Truck,
                    "Orden sin líneas",
                    None,
                ));
            } else {
                let total_lines = order.lines.len();
                for (idx, line) in order.lines.iter().enumerate() {
                    let is_expirable = line.item_kind == ItemKind::ExpirableConsumable;
                    let expected_sel = format!("recv-expected-qty-{idx}");
                    let discrepancy = line.discrepancy_qty;
                    let is_selected = self.selected_line == idx;

                    table_rows = table_rows.child(
                        div()
                            .id(ElementId::Name(format!("recv-line-{idx}").into()))
                            .flex_shrink_0()
                            .when(idx + 1 < total_lines, |r| {
                                r.border_b_1().border_color(p.border_subtle)
                            })
                            .bg(if is_selected {
                                p.elevated_bg
                            } else {
                                p.surface_bg
                            })
                            .hover(move |s| s.bg(p.elevated_bg))
                            .overflow_hidden()
                            .flex()
                            .items_stretch()
                            .child(div().w(px(3.0)).flex_shrink_0().bg(if is_selected {
                                p.accent_bg
                            } else {
                                p.surface_bg
                            }))
                            .child(
                                div()
                                    .flex_1()
                                    .px_3()
                                    .py_2p5()
                                    .flex()
                                    .flex_col()
                                    .gap_2()
                                    .child(
                                        div()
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
                                                            .font_weight(
                                                                gpui::FontWeight::SEMIBOLD,
                                                            )
                                                            .text_color(p.text_primary)
                                                            .child(line.item_name.clone()),
                                                    )
                                                    .child(
                                                        div()
                                                            .font_family(FONT_UI)
                                                            .text_size(px(TYPE_CAPTION))
                                                            .line_height(px(16.0))
                                                            .text_color(p.text_muted)
                                                            .child(unit_label_es(line.base_unit, 2)),
                                                    ),
                                            )
                                            // Col 2: SKU
                                            .child(
                                                div()
                                                    .w(px(116.0))
                                                    .flex_shrink_0()
                                                    .overflow_hidden()
                                                    .child(match line.sku.as_deref() {
                                                        Some(sku) => {
                                                            render_tech_tag(p, sku.to_string())
                                                                .into_any_element()
                                                        }
                                                        None => div()
                                                            .font_family(FONT_UI)
                                                            .text_size(px(TYPE_CAPTION))
                                                            .line_height(px(20.0))
                                                            .text_color(p.text_muted)
                                                            .child("—")
                                                            .into_any_element(),
                                                    }),
                                            )
                                            // Col 3: SOLICITADO (only when not blind)
                                            .when(reveal_expected, |row| {
                                                row.child(
                                                    div()
                                                        .w(px(112.0))
                                                        .flex_shrink_0()
                                                        .flex()
                                                        .justify_end()
                                                        .child(
                                                            div()
                                                                .id(ElementId::Name(
                                                                    expected_sel.clone().into(),
                                                                ))
                                                                .debug_selector(move || {
                                                                    expected_sel.clone()
                                                                })
                                                                .child(render_tech_tag(
                                                                    p,
                                                                    format!(
                                                                        "{} {}",
                                                                        line.requested_qty,
                                                                        unit_label_es(
                                                                            line.base_unit,
                                                                            line.requested_qty
                                                                        )
                                                                    ),
                                                                )),
                                                        ),
                                                )
                                            })
                                            // Col 4: CONTEO FÍSICO
                                            .child(
                                                div()
                                                    .w(px(136.0))
                                                    .flex_shrink_0()
                                                    .flex()
                                                    .justify_center()
                                                    .when_some(
                                                        self.line_inputs
                                                            .get(idx)
                                                            .map(|li| li.counted.clone()),
                                                        |el, inp| el.child(inp),
                                                    ),
                                            )
                                            // Col 5: DIFERENCIA (only when not blind)
                                            .when(reveal_expected, |row| {
                                                row.child(
                                                    div()
                                                        .w(px(132.0))
                                                        .flex_shrink_0()
                                                        .flex()
                                                        .justify_end()
                                                        .when_some(discrepancy, |el2, d| {
                                                            let (tone, ic) = if d == 0 {
                                                                (
                                                                    StatusTone::Ok,
                                                                    IconName::CheckCircle,
                                                                )
                                                            } else {
                                                                (
                                                                    StatusTone::Warning,
                                                                    IconName::Warning,
                                                                )
                                                            };
                                                            el2.child(render_status_badge(
                                                                p,
                                                                tone,
                                                                ic,
                                                                format!("Diferencia: {d:+}"),
                                                            ))
                                                        }),
                                                )
                                            }),
                                    )
                                    .when(is_expirable, |el| {
                                        el.when_some(self.line_inputs.get(idx), |el2, li| {
                                            el2.child(
                                                div()
                                                    .flex()
                                                    .flex_wrap()
                                                    .gap_3()
                                                    .child(
                                                        div()
                                                            .w(px(210.0))
                                                            .child(li.batch_code.clone()),
                                                    )
                                                    .child(
                                                        div()
                                                            .w(px(210.0))
                                                            .child(li.expires_at.clone()),
                                                    ),
                                            )
                                        })
                                    }),
                            ),
                    );
                }
            }
        } else {
            table_rows = table_rows.child(render_empty_state(
                p,
                IconName::Truck,
                "Sin órdenes de recepción activas",
                Some("Genera o envía una orden desde Reposición para recibir mercancía.".into()),
            ));
        }
        let table = render_table_shell(p, "recv-lines-table").child(render_table_scroll_wrap(
            "recv-lines-scroll",
            table_min_width_px(&header_cols, 3.0),
            table_rows.into_any_element(),
        ));

        let header_title = if current.as_ref().is_some_and(|o| o.blind_receiving) {
            "Recepción a ciegas"
        } else {
            "Recepción de reposición"
        };

        div()
            .id("receiving-view")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_key_down))
            .size_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_3()
            .p_5()
            .bg(p.app_bg)
            .font_family(FONT_UI)
            .child(render_page_header(
                p,
                header_title,
                Some("Cuenta físicamente antes de confirmar; escaneo HID suma +1 en foco libre.".into()),
                current.as_ref().map(|_| {
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(render_tech_tag(
                            p,
                            format!("{counted_lines} / {total_order_lines} contadas"),
                        ))
                        .when(can_confirm, |el| {
                            el.child(render_button(
                                p,
                                "recv-confirm",
                                None,
                                "Confirmar recepción",
                                Some(IconName::Check),
                                ButtonVariant::Primary,
                                ButtonSize::Md,
                                false,
                                cx.listener(|this, _, window, cx| {
                                    this.submit_receive(window, cx);
                                }),
                            ))
                        })
                        .into_any_element()
                }),
            ))
            .child(order_pills)
            .when(self.on_toast.is_none(), |el| {
                el.when_some(self.feedback.clone(), |el2, msg| {
                    el2.child(render_feedback_banner(p, None, msg))
                })
            })
            .child(table)
    }
}

fn non_empty(raw: &str) -> Option<String> {
    let t = raw.trim();
    (!t.is_empty()).then(|| t.to_string())
}

fn is_iso_date(raw: &str) -> bool {
    let b = raw.as_bytes();
    b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b[0..4].iter().all(u8::is_ascii_digit)
        && b[5..7].iter().all(u8::is_ascii_digit)
        && b[8..10].iter().all(u8::is_ascii_digit)
}
