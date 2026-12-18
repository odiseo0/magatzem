use std::sync::Arc;

use gpui::prelude::FluentBuilder;
use gpui::{
    App, Context, ElementId, FocusHandle, Focusable, InteractiveElement, IntoElement, KeyDownEvent,
    ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};
use magatzem_core::{CaptureMethod, CountingUnit, ItemKind, WorkspacePermissions};
use uuid::Uuid;

use crate::components::{
    ButtonSize, ButtonVariant, StatusTone, render_button, render_empty_state,
    render_feedback_banner, render_filter_chip, render_page_header, render_status_badge,
    render_table_header, render_table_shell, render_tech_tag,
};
use crate::dashboard::{HidKeyHandler, unit_label_es};
use crate::fonts::{FONT_DISPLAY, FONT_UI};
use crate::icons::IconName;
use crate::restock_view::RestockOrderStatusVm;
use crate::theme::{
    QUICK_ACTION_MIN_PX, TYPE_BODY, TYPE_CAPTION, TYPE_SUBHEADING, active_palette, tabular_nums,
};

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

/// Momento 4 (~2 min): Blind Receiving (`blind_receiving` hides `requested_qty` prior to confirm,
/// discloses `batch_code` + `expires_at` strictly for `expirable_consumable`, supports HID scanning).
pub struct ReceivingView {
    focus_handle: FocusHandle,
    data: ReceivingData,
    selected_line: usize,
    focus_field: ReceivingFocusField,
    feedback: Option<SharedString>,
    on_submit_receive: Option<SubmitReceiveOrderHandler>,
    on_hid_key: Option<HidKeyHandler>,
}

impl ReceivingView {
    #[must_use]
    pub fn new(data: ReceivingData, cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            data,
            selected_line: 0,
            focus_field: ReceivingFocusField::None,
            feedback: None,
            on_submit_receive: None,
            on_hid_key: None,
        }
    }

    #[must_use]
    pub fn with_on_submit_receive(mut self, handler: SubmitReceiveOrderHandler) -> Self {
        self.on_submit_receive = Some(handler);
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
        cx.notify();
    }

    pub fn select_order(&mut self, order_id: Uuid, cx: &mut Context<Self>) {
        if self.data.orders.iter().any(|o| o.order_id == order_id) {
            self.data.selected_order_id = Some(order_id);
            self.selected_line = 0;
            self.focus_field = ReceivingFocusField::None;
            self.feedback = None;
            cx.notify();
        }
    }

    pub fn select_line(&mut self, idx: usize, field: ReceivingFocusField, cx: &mut Context<Self>) {
        self.selected_line = idx;
        self.focus_field = field;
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
            line.counted_text = counted_text;
            if let Some(bc) = batch_code {
                line.batch_code = bc;
            }
            if let Some(exp) = expires_at {
                line.expires_at = exp;
            }
            cx.notify();
        }
    }

    pub fn submit_receive(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.data.permissions.can_use() {
            self.feedback =
                Some("Sin permiso 'inventory_use' para confirmar recepciones.".into());
            cx.notify();
            return false;
        }
        let Some(order) = self.selected_order().cloned() else {
            self.feedback = Some("No hay una orden de reposición seleccionada.".into());
            cx.notify();
            return false;
        };
        if !matches!(
            order.status,
            RestockOrderStatusVm::Sent | RestockOrderStatusVm::Receiving
        ) {
            self.feedback = Some("Solo se pueden recibir órdenes enviadas o en recepción.".into());
            cx.notify();
            return false;
        }

        let mut req_lines = Vec::with_capacity(order.lines.len());
        for line in &order.lines {
            let Ok(counted_qty) = line.counted_text.trim().parse::<u32>() else {
                self.feedback = Some(
                    format!("Cantidad contada inválida para '{}'.", line.item_name).into(),
                );
                cx.notify();
                return false;
            };
            let batch_code = non_empty(&line.batch_code);
            let expires_at = non_empty(&line.expires_at);
            if counted_qty > 0
                && line.item_kind == ItemKind::ExpirableConsumable
                && (batch_code.is_none() || expires_at.as_deref().is_none_or(|d| !is_iso_date(d)))
            {
                self.feedback = Some(
                    format!(
                        "'{}' es caducable: ingresa código de lote y vencimiento (AAAA-MM-DD).",
                        line.item_name
                    )
                    .into(),
                );
                cx.notify();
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
            self.feedback = Some(format!("Escaneado +1: {name} ({next})").into());
            cx.notify();
        }
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.key.eq_ignore_ascii_case("escape") {
            self.focus_field = ReceivingFocusField::None;
            cx.notify();
            return;
        }
        if self.focus_field == ReceivingFocusField::None
            && let Some(hid) = self.on_hid_key.as_ref()
            && let Some(code) = hid(event)
        {
            self.apply_hid_scan(&code, cx);
            return;
        }

        let target_line = self.selected_line;
        let field = self.focus_field;
        if field == ReceivingFocusField::None {
            return;
        }

        if event.keystroke.key.eq_ignore_ascii_case("backspace") {
            if let Some(order) = self.selected_order_mut()
                && let Some(line) = order.lines.get_mut(target_line)
            {
                let buf = match field {
                    ReceivingFocusField::CountedQty => Some(&mut line.counted_text),
                    ReceivingFocusField::BatchCode => Some(&mut line.batch_code),
                    ReceivingFocusField::ExpiresAt => Some(&mut line.expires_at),
                    ReceivingFocusField::UnitCost => Some(&mut line.unit_cost),
                    ReceivingFocusField::None => None,
                };
                if let Some(s) = buf
                    && s.pop().is_some()
                {
                    cx.notify();
                }
            }
            return;
        }

        if (event.keystroke.modifiers.control
            || event.keystroke.modifiers.alt
            || event.keystroke.modifiers.platform)
            && !event.prefer_character_input
        {
            return;
        }

        if let Some(text) = event.keystroke.key_char.as_deref()
            && !text.is_empty()
            && text.chars().all(|c| !c.is_control())
            && let Some(order) = self.selected_order_mut()
            && let Some(line) = order.lines.get_mut(target_line)
        {
            match field {
                ReceivingFocusField::CountedQty if text.chars().all(|c| c.is_ascii_digit()) => {
                    if line.counted_text == "0" {
                        line.counted_text.clear();
                    }
                    line.counted_text.push_str(text);
                    cx.notify();
                }
                ReceivingFocusField::BatchCode => {
                    line.batch_code.push_str(text);
                    cx.notify();
                }
                ReceivingFocusField::ExpiresAt => {
                    line.expires_at.push_str(text);
                    cx.notify();
                }
                ReceivingFocusField::UnitCost => {
                    line.unit_cost.push_str(text);
                    cx.notify();
                }
                _ => {}
            }
        }
    }
}

impl Focusable for ReceivingView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for ReceivingView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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

        let mut table = render_table_shell(p, "recv-lines-table").child(render_table_header(
            p,
            "ARTÍCULO · SKU · LOTE FEFO",
            "SOLICITADO · CONTEO FÍSICO",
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
                table = table.child(render_empty_state(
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
                    let batch_sel = format!("recv-batch-code-{idx}");
                    let expiry_sel = format!("recv-batch-expiry-{idx}");
                    let discrepancy = line.discrepancy_qty;
                    let is_selected = self.selected_line == idx;
                    let focus_field = self.focus_field;

                    table = table.child(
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
                                                            .font_features(tabular_nums())
                                                            .text_size(px(TYPE_CAPTION))
                                                            .line_height(px(20.0))
                                                            .text_color(p.text_muted)
                                                            .child(format!(
                                                                "SKU: {} · {}",
                                                                line.sku
                                                                    .as_deref()
                                                                    .unwrap_or("—"),
                                                                unit_label_es(line.base_unit, 1)
                                                            )),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap_2()
                                                    .font_features(tabular_nums())
                                                    .when(reveal_expected, |el| {
                                                        el.child(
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
                                                                        "Solicitado: {}",
                                                                        line.requested_qty
                                                                    ),
                                                                )),
                                                        )
                                                    })
                                                    .when(reveal_expected, |el| {
                                                        el.when_some(discrepancy, |el2, d| {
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
                                                        })
                                                    })
                                                    .child(
                                                        div()
                                                            .id(ElementId::Name(
                                                                format!("recv-counted-{idx}")
                                                                    .into(),
                                                            ))
                                                            .min_w(px(76.0))
                                                            .min_h(px(QUICK_ACTION_MIN_PX))
                                                            .px_2p5()
                                                            .rounded_sm()
                                                            .border_1()
                                                            .border_color(
                                                                if is_selected
                                                                    && self.focus_field
                                                                        == ReceivingFocusField::CountedQty
                                                                {
                                                                    p.border_active
                                                                } else {
                                                                    p.border_subtle
                                                                },
                                                            )
                                                            .bg(p.surface_bg)
                                                            .hover(move |s| {
                                                                if is_selected
                                                                    && focus_field
                                                                        == ReceivingFocusField::CountedQty
                                                                {
                                                                    s
                                                                } else {
                                                                    s.border_color(p.border_strong)
                                                                }
                                                            })
                                                            .font_family(FONT_DISPLAY)
                                                            .text_size(px(TYPE_SUBHEADING))
                                                            .line_height(px(24.0))
                                                            .font_weight(gpui::FontWeight::BOLD)
                                                            .text_color(p.text_primary)
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .cursor_pointer()
                                                            .on_click(cx.listener(
                                                                move |this, _, window, cx| {
                                                                    this.select_line(
                                                                        idx,
                                                                        ReceivingFocusField::CountedQty,
                                                                        cx,
                                                                    );
                                                                    this.focus_handle
                                                                        .focus(window, cx);
                                                                },
                                                            ))
                                                            .child(line.counted_text.clone()),
                                                    ),
                                            ),
                                    )
                                    .when(is_expirable, |el| {
                                        el.child(
                                            div()
                                                .flex()
                                                .flex_wrap()
                                                .gap_2()
                                                .child(
                                                    div()
                                                        .id(ElementId::Name(
                                                            batch_sel.clone().into(),
                                                        ))
                                                        .debug_selector(move || batch_sel.clone())
                                                        .min_w(px(180.0))
                                                        .min_h(px(QUICK_ACTION_MIN_PX))
                                                        .px_2p5()
                                                        .rounded_sm()
                                                        .border_1()
                                                        .border_color(
                                                            if is_selected
                                                                && self.focus_field
                                                                    == ReceivingFocusField::BatchCode
                                                            {
                                                                p.border_active
                                                            } else {
                                                                p.border_subtle
                                                            },
                                                        )
                                                        .bg(p.surface_bg)
                                                        .hover(move |s| {
                                                            if is_selected
                                                                && focus_field
                                                                    == ReceivingFocusField::BatchCode
                                                            {
                                                                s
                                                            } else {
                                                                s.border_color(p.border_strong)
                                                            }
                                                        })
                                                        .font_family(FONT_UI)
                                                        .font_features(tabular_nums())
                                                        .text_size(px(TYPE_BODY))
                                                        .line_height(px(24.0))
                                                        .text_color(if line.batch_code.is_empty() {
                                                            p.text_muted
                                                        } else {
                                                            p.text_primary
                                                        })
                                                        .flex()
                                                        .items_center()
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(
                                                            move |this, _, window, cx| {
                                                                this.select_line(
                                                                    idx,
                                                                    ReceivingFocusField::BatchCode,
                                                                    cx,
                                                                );
                                                                this.focus_handle
                                                                    .focus(window, cx);
                                                            },
                                                        ))
                                                        .child(if line.batch_code.is_empty() {
                                                            "Lote obligatorio...".to_string()
                                                        } else {
                                                            format!("Lote: {}", line.batch_code)
                                                        }),
                                                )
                                                .child(
                                                    div()
                                                        .id(ElementId::Name(
                                                            expiry_sel.clone().into(),
                                                        ))
                                                        .debug_selector(move || expiry_sel.clone())
                                                        .min_w(px(180.0))
                                                        .min_h(px(QUICK_ACTION_MIN_PX))
                                                        .px_2p5()
                                                        .rounded_sm()
                                                        .border_1()
                                                        .border_color(
                                                            if is_selected
                                                                && self.focus_field
                                                                    == ReceivingFocusField::ExpiresAt
                                                            {
                                                                p.border_active
                                                            } else {
                                                                p.border_subtle
                                                            },
                                                        )
                                                        .bg(p.surface_bg)
                                                        .hover(move |s| {
                                                            if is_selected
                                                                && focus_field
                                                                    == ReceivingFocusField::ExpiresAt
                                                            {
                                                                s
                                                            } else {
                                                                s.border_color(p.border_strong)
                                                            }
                                                        })
                                                        .font_family(FONT_UI)
                                                        .font_features(tabular_nums())
                                                        .text_size(px(TYPE_BODY))
                                                        .line_height(px(24.0))
                                                        .text_color(if line.expires_at.is_empty() {
                                                            p.text_muted
                                                        } else {
                                                            p.text_primary
                                                        })
                                                        .flex()
                                                        .items_center()
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(
                                                            move |this, _, window, cx| {
                                                                this.select_line(
                                                                    idx,
                                                                    ReceivingFocusField::ExpiresAt,
                                                                    cx,
                                                                );
                                                                this.focus_handle
                                                                    .focus(window, cx);
                                                            },
                                                        ))
                                                        .child(if line.expires_at.is_empty() {
                                                            "Caducidad AAAA-MM-DD...".to_string()
                                                        } else {
                                                            format!("Vence: {}", line.expires_at)
                                                        }),
                                                ),
                                        )
                                    }),
                            ),
                    );
                }
            }
        } else {
            table = table.child(render_empty_state(
                p,
                IconName::Truck,
                "Sin órdenes de recepción activas",
                Some("Genera o envía una orden desde Reposición para recibir mercancía.".into()),
            ));
        }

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
            .when_some(self.feedback.clone(), |el, msg| {
                el.child(render_feedback_banner(p, None, msg))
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
