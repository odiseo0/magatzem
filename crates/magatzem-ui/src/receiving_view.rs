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
    BannerTone, ButtonSize, ButtonVariant, InputFilter, PageSizeChangeHandler, PaginationState,
    StatusTone, TableAlign, TableColumn, TextInput, TextInputStyle, ToastSink,
    emit_toast_deferred, infer_toast_tone, normalize_feedback_message, render_banner,
    render_button, render_empty_state, render_empty_state_with_action, render_feedback_banner,
    render_page_header, render_segmented_tab, render_status_badge, render_table_columns_header,
    render_table_columns_header_with_inset, render_table_pagination, render_table_scroll_wrap,
    render_table_shell, render_tech_tag, table_min_width_px,
};
use crate::dashboard::{HidKeyHandler, unit_label_es};
use crate::fonts::FONT_UI;
use crate::icons::IconName;
use crate::restock_view::RestockOrderStatusVm;
use crate::theme::{TYPE_BODY, TYPE_CAPTION, active_palette, tabular_nums};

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

/// Active screen mode inside [`ReceivingView`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ReceivingSubView {
    #[default]
    Inbox,
    OrderDetail,
}

/// Tab inside the [`ReceivingSubView::Inbox`] list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ReceivingInboxTab {
    #[default]
    Pending,
    Completed,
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
    pub ordered_at: Option<String>,
    pub received_at: Option<String>,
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
pub type OpenRestockFromReceivingHandler = Arc<dyn Fn(&mut Window, &mut App) + Send + Sync>;

struct ReceivingLineInputs {
    counted: Entity<TextInput>,
    batch_code: Entity<TextInput>,
    expires_at: Entity<TextInput>,
}

/// Momento 4 (~2 min): Receiving inbox (`Pendientes` / `Completadas`), blind receiving
/// (`blind_receiving` hides `requested_qty` prior to confirm, tracks real `0 / N contadas`,
/// discloses `batch_code` + `expires_at` only for `expirable_consumable` with `counted_qty > 0`,
/// supports HID scanning), read-only post-receive summary, and pagination.
pub struct ReceivingView {
    focus_handle: FocusHandle,
    data: ReceivingData,
    sub_view: ReceivingSubView,
    inbox_tab: ReceivingInboxTab,
    inbox_pagination: PaginationState,
    lines_pagination: PaginationState,
    page_size: usize,
    selected_line: usize,
    focus_field: ReceivingFocusField,
    confirmed_lines: Vec<bool>,
    line_inputs: Vec<ReceivingLineInputs>,
    pending_focus: bool,
    feedback: Option<SharedString>,
    on_submit_receive: Option<SubmitReceiveOrderHandler>,
    on_open_restock: Option<OpenRestockFromReceivingHandler>,
    on_page_size_change: Option<PageSizeChangeHandler>,
    on_toast: Option<ToastSink>,
    on_hid_key: Option<HidKeyHandler>,
}

impl ReceivingView {
    #[must_use]
    pub fn new(data: ReceivingData, cx: &mut Context<Self>) -> Self {
        let mut view = Self {
            focus_handle: cx.focus_handle(),
            data,
            sub_view: ReceivingSubView::Inbox,
            inbox_tab: ReceivingInboxTab::Pending,
            inbox_pagination: PaginationState::default(),
            lines_pagination: PaginationState::default(),
            page_size: PaginationState::default().page_size,
            selected_line: 0,
            focus_field: ReceivingFocusField::None,
            confirmed_lines: Vec::new(),
            line_inputs: Vec::new(),
            pending_focus: false,
            feedback: None,
            on_submit_receive: None,
            on_open_restock: None,
            on_page_size_change: None,
            on_toast: None,
            on_hid_key: None,
        };
        view.rebuild_line_inputs(cx);
        view
    }

    fn rebuild_line_inputs(&mut self, cx: &mut Context<Self>) {
        let Some(order) = self.selected_order().cloned() else {
            self.line_inputs.clear();
            self.confirmed_lines.clear();
            return;
        };
        self.confirmed_lines = order
            .lines
            .iter()
            .map(|l| l.counted_text.trim().parse::<u32>().is_ok())
            .collect();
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
                    TextInput::new(qty_id, "—", cx)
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
                                        let is_valid = val.trim().parse::<u32>().is_ok();
                                        if let Some(ord) = this.selected_order_mut()
                                            && let Some(l) = ord.lines.get_mut(idx)
                                        {
                                            l.counted_text = val;
                                            if let Some(flag) = this.confirmed_lines.get_mut(idx) {
                                                *flag = is_valid;
                                            }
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
        let mut updates = Vec::new();
        if let Some(order) = self.selected_order_mut() {
            for (idx, (line, (counted, batch, exp))) in
                order.lines.iter_mut().zip(values).enumerate()
            {
                let is_valid = counted.trim().parse::<u32>().is_ok();
                line.counted_text = counted;
                line.batch_code = batch;
                line.expires_at = exp;
                updates.push((idx, is_valid));
            }
        }
        for (idx, is_valid) in updates {
            if let Some(flag) = self.confirmed_lines.get_mut(idx) {
                *flag = is_valid;
            }
        }
    }

    fn sync_line_page(&mut self, line_idx: usize, total_lines: usize) {
        let size = self.lines_pagination.page_size.max(1);
        let page = (line_idx / size) + 1;
        self.lines_pagination.set_page(page, total_lines);
    }

    #[must_use]
    pub fn with_on_submit_receive(mut self, handler: SubmitReceiveOrderHandler) -> Self {
        self.on_submit_receive = Some(handler);
        self
    }

    #[must_use]
    pub fn with_on_open_restock(mut self, handler: OpenRestockFromReceivingHandler) -> Self {
        self.on_open_restock = Some(handler);
        self
    }

    #[must_use]
    pub fn with_on_page_size_change(mut self, handler: PageSizeChangeHandler) -> Self {
        self.on_page_size_change = Some(handler);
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

    pub fn set_page_size(&mut self, page_size: usize, cx: &mut Context<Self>) {
        let size = page_size.max(1);
        self.page_size = size;
        self.inbox_pagination.set_page_size(size);
        self.lines_pagination.set_page_size(size);
        cx.notify();
    }

    #[must_use]
    pub const fn sub_view(&self) -> ReceivingSubView {
        self.sub_view
    }

    #[must_use]
    pub const fn inbox_tab(&self) -> ReceivingInboxTab {
        self.inbox_tab
    }

    pub fn show_inbox(&mut self, cx: &mut Context<Self>) {
        self.sub_view = ReceivingSubView::Inbox;
        self.focus_field = ReceivingFocusField::None;
        cx.notify();
    }

    pub fn set_inbox_tab(&mut self, tab: ReceivingInboxTab, cx: &mut Context<Self>) {
        self.inbox_tab = tab;
        self.inbox_pagination.page = 1;
        cx.notify();
    }

    pub fn open_order_detail(&mut self, order_id: Uuid, cx: &mut Context<Self>) {
        if let Some(order) = self.data.orders.iter().find(|o| o.order_id == order_id) {
            self.inbox_tab = if is_pending_order(order.status) {
                ReceivingInboxTab::Pending
            } else {
                ReceivingInboxTab::Completed
            };
            self.data.selected_order_id = Some(order_id);
            self.sub_view = ReceivingSubView::OrderDetail;
            self.selected_line = 0;
            self.focus_field = ReceivingFocusField::None;
            self.lines_pagination.page = 1;
            self.feedback = None;
            self.rebuild_line_inputs(cx);
            cx.notify();
        } else {
            self.show_inbox(cx);
        }
    }

    pub fn replace_data(&mut self, mut data: ReceivingData, cx: &mut Context<Self>) {
        let prev_order_id = self.data.selected_order_id;
        let same_order = self.sub_view == ReceivingSubView::OrderDetail
            && data.selected_order_id == prev_order_id;
        type SavedEdit = (String, String, String, bool, CaptureMethod);
        let prev_edits: Option<std::collections::HashMap<Uuid, SavedEdit>> = if same_order {
            self.selected_order()
                .filter(|o| {
                    matches!(
                        o.status,
                        RestockOrderStatusVm::Sent | RestockOrderStatusVm::Receiving
                    )
                })
                .map(|o| {
                    o.lines
                        .iter()
                        .enumerate()
                        .map(|(idx, l)| {
                            let (counted, batch, exp) = self.line_inputs.get(idx).map_or_else(
                                || {
                                    (
                                        l.counted_text.clone(),
                                        l.batch_code.clone(),
                                        l.expires_at.clone(),
                                    )
                                },
                                |li| {
                                    (
                                        li.counted.read(cx).value().to_string(),
                                        li.batch_code.read(cx).value().to_string(),
                                        li.expires_at.read(cx).value().to_string(),
                                    )
                                },
                            );
                            let confirmed = self.confirmed_lines.get(idx).copied().unwrap_or(false);
                            (
                                l.order_item_id,
                                (counted, batch, exp, confirmed, l.capture_method),
                            )
                        })
                        .collect()
                })
        } else {
            None
        };

        let mut preserved_confirmed: Option<Vec<bool>> = None;
        if let Some(edits) = prev_edits
            && let Some(sel_id) = data.selected_order_id
            && let Some(next_order) = data.orders.iter_mut().find(|o| o.order_id == sel_id)
            && matches!(
                next_order.status,
                RestockOrderStatusVm::Sent | RestockOrderStatusVm::Receiving
            )
        {
            let mut flags = Vec::with_capacity(next_order.lines.len());
            for line in &mut next_order.lines {
                if let Some((counted, batch, exp, confirmed, method)) =
                    edits.get(&line.order_item_id)
                {
                    line.counted_text = counted.clone();
                    line.batch_code = batch.clone();
                    line.expires_at = exp.clone();
                    line.capture_method = *method;
                    flags.push(*confirmed && counted.trim().parse::<u32>().is_ok());
                } else {
                    flags.push(line.counted_text.trim().parse::<u32>().is_ok());
                }
            }
            preserved_confirmed = Some(flags);
        }

        let order_changed = data.selected_order_id != prev_order_id;
        self.data = data;
        if order_changed {
            self.selected_line = 0;
            self.lines_pagination.page = 1;
        }
        self.focus_field = ReceivingFocusField::None;
        if self.sub_view == ReceivingSubView::OrderDetail
            && self
                .data
                .selected_order_id
                .is_some_and(|id| !self.data.orders.iter().any(|o| o.order_id == id))
        {
            self.sub_view = ReceivingSubView::Inbox;
        }
        self.rebuild_line_inputs(cx);
        if let Some(flags) = preserved_confirmed {
            self.confirmed_lines = flags;
        }
        cx.notify();
    }

    pub fn select_order(&mut self, order_id: Uuid, cx: &mut Context<Self>) {
        self.open_order_detail(order_id, cx);
    }

    pub fn select_line(&mut self, idx: usize, field: ReceivingFocusField, cx: &mut Context<Self>) {
        self.selected_line = idx;
        self.focus_field = field;
        if let Some(order) = self.selected_order() {
            let total = order.lines.len();
            self.sync_line_page(idx, total);
        }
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

    #[must_use]
    pub fn counted_progress(&self) -> (usize, usize) {
        let Some(order) = self.selected_order() else {
            return (0, 0);
        };
        let counted = order
            .lines
            .iter()
            .enumerate()
            .filter(|(idx, l)| {
                self.confirmed_lines.get(*idx).copied().unwrap_or(false)
                    && l.counted_text.trim().parse::<u32>().is_ok()
            })
            .count();
        (counted, order.lines.len())
    }

    pub fn mark_all_as_received(&mut self, cx: &mut Context<Self>) {
        let Some(order) = self.selected_order_mut() else {
            return;
        };
        if order.blind_receiving
            || !matches!(
                order.status,
                RestockOrderStatusVm::Sent | RestockOrderStatusVm::Receiving
            )
        {
            return;
        }
        let requested: Vec<String> = order
            .lines
            .iter_mut()
            .map(|line| {
                let s = line.requested_qty.to_string();
                line.counted_text = s.clone();
                s
            })
            .collect();
        self.confirmed_lines = vec![true; requested.len()];
        for (li, val) in self.line_inputs.iter().zip(requested) {
            li.counted.update(cx, |i, cx| i.set_value(val, None, cx));
        }
        self.set_feedback(
            Some("Todas las líneas fueron marcadas con la cantidad solicitada.".into()),
            cx,
        );
    }

    pub fn set_line_values(
        &mut self,
        line_idx: usize,
        counted_text: String,
        batch_code: Option<String>,
        expires_at: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let mut valid_update = None;
        if let Some(order) = self.selected_order_mut()
            && let Some(line) = order.lines.get_mut(line_idx)
        {
            let is_valid = counted_text.trim().parse::<u32>().is_ok();
            line.counted_text = counted_text.clone();
            valid_update = Some(is_valid);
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
        }
        if let Some(is_valid) = valid_update {
            if let Some(flag) = self.confirmed_lines.get_mut(line_idx) {
                *flag = is_valid;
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
            self.set_feedback(
                Some("No hay una orden de reposición seleccionada.".into()),
                cx,
            );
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
        if order.lines.is_empty() {
            self.set_feedback(
                Some("La orden no tiene líneas para recibir.".into()),
                cx,
            );
            return false;
        }

        let mut req_lines = Vec::with_capacity(order.lines.len());
        for (idx, line) in order.lines.iter().enumerate() {
            let confirmed = self.confirmed_lines.get(idx).copied().unwrap_or(false);
            let parsed = line.counted_text.trim().parse::<u32>();
            let Ok(counted_qty) = parsed else {
                self.sync_line_page(idx, order.lines.len());
                self.selected_line = idx;
                let msg = if order.blind_receiving && line.counted_text.trim().is_empty() {
                    format!(
                        "Recepción a ciegas incompleta: ingresa el conteo físico para '{}' antes de confirmar.",
                        line.item_name
                    )
                } else {
                    format!("Cantidad contada inválida para '{}'.", line.item_name)
                };
                self.set_feedback(Some(msg.into()), cx);
                return false;
            };
            if order.blind_receiving && !confirmed {
                self.sync_line_page(idx, order.lines.len());
                self.selected_line = idx;
                self.set_feedback(
                    Some(
                        format!(
                            "Confirma el conteo físico para '{}' antes de cerrar la recepción.",
                            line.item_name
                        )
                        .into(),
                    ),
                    cx,
                );
                return false;
            }
            let batch_code = non_empty(&line.batch_code);
            let expires_at = non_empty(&line.expires_at);
            if counted_qty > 0
                && line.item_kind == ItemKind::ExpirableConsumable
                && (batch_code.is_none() || expires_at.as_deref().is_none_or(|d| !is_iso_date(d)))
            {
                self.sync_line_page(idx, order.lines.len());
                self.selected_line = idx;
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

    fn filtered_orders(&self, tab: ReceivingInboxTab) -> Vec<&ReceivingOrderVm> {
        self.data
            .orders
            .iter()
            .filter(|o| match tab {
                ReceivingInboxTab::Pending => is_pending_order(o.status),
                ReceivingInboxTab::Completed => !is_pending_order(o.status),
            })
            .collect()
    }

    fn apply_hid_scan(&mut self, scanned: &str, cx: &mut Context<Self>) {
        if self.sub_view != ReceivingSubView::OrderDetail {
            return;
        }
        let needle = scanned.trim();
        if needle.is_empty() {
            return;
        }
        let Some(order) = self.selected_order_mut() else {
            return;
        };
        if !matches!(
            order.status,
            RestockOrderStatusVm::Sent | RestockOrderStatusVm::Receiving
        ) {
            return;
        }
        let total_lines = order.lines.len();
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
            if let Some(flag) = self.confirmed_lines.get_mut(idx) {
                *flag = true;
            }
            self.selected_line = idx;
            self.sync_line_page(idx, total_lines);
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
        if self.sub_view == ReceivingSubView::OrderDetail
            && self.focus_field == ReceivingFocusField::None
            && !self.any_input_focused(window, cx)
            && let Some(hid) = self.on_hid_key.as_ref()
            && let Some(code) = hid(event)
        {
            self.apply_hid_scan(&code, cx);
            cx.stop_propagation();
        }
    }

    fn render_inbox(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = active_palette(cx);
        let pending_count = self
            .data
            .orders
            .iter()
            .filter(|o| is_pending_order(o.status))
            .count();
        let completed_count = self.data.orders.len().saturating_sub(pending_count);
        let filtered: Vec<ReceivingOrderVm> = self
            .filtered_orders(self.inbox_tab)
            .into_iter()
            .cloned()
            .collect();
        let total = filtered.len();
        let range = self.inbox_pagination.slice_range(total);
        let page_slice = &filtered[range];

        let tabs = div()
            .flex_shrink_0()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(render_segmented_tab(
                p,
                "recv-tab-pending",
                Some("recv-tab-pending".to_string()),
                format!("Pendientes ({pending_count})"),
                Some(IconName::Truck),
                self.inbox_tab == ReceivingInboxTab::Pending,
                cx.listener(|this, _, _, cx| {
                    this.set_inbox_tab(ReceivingInboxTab::Pending, cx);
                }),
            ))
            .child(render_segmented_tab(
                p,
                "recv-tab-completed",
                Some("recv-tab-completed".to_string()),
                format!("Completadas ({completed_count})"),
                Some(IconName::CheckCircle),
                self.inbox_tab == ReceivingInboxTab::Completed,
                cx.listener(|this, _, _, cx| {
                    this.set_inbox_tab(ReceivingInboxTab::Completed, cx);
                }),
            ));

        let cols = [
            TableColumn::flex("PROVEEDOR / ORDEN", 220.0, TableAlign::Left),
            TableColumn::fixed("ESTADO", 124.0, TableAlign::Left),
            TableColumn::fixed("MODO", 112.0, TableAlign::Left),
            TableColumn::fixed("LÍNEAS", 84.0, TableAlign::Right),
            TableColumn::fixed("FECHA", 116.0, TableAlign::Left),
            TableColumn::fixed("ACCIÓN", 140.0, TableAlign::Right),
        ];

        let mut rows = div()
            .flex()
            .flex_col()
            .child(render_table_columns_header(p, &cols));

        if filtered.is_empty() {
            let (title, hint) = match self.inbox_tab {
                ReceivingInboxTab::Pending => (
                    "Sin órdenes pendientes por recibir",
                    "Envía una orden desde Reposición para iniciar el conteo físico en almacén.",
                ),
                ReceivingInboxTab::Completed => (
                    "Aún no hay recepciones completadas",
                    "Las órdenes recibidas o canceladas aparecerán en este historial.",
                ),
            };
            let empty_el = if let Some(handler) = self.on_open_restock.clone() {
                render_empty_state_with_action(
                    p,
                    IconName::Truck,
                    title,
                    Some(hint.into()),
                    Some(
                        render_button(
                            p,
                            "recv-go-restock",
                            Some("recv-go-restock".to_string()),
                            "Ir a Reposición",
                            Some(IconName::ArrowRight),
                            ButtonVariant::Secondary,
                            ButtonSize::Sm,
                            false,
                            move |_, window, cx| handler(window, cx),
                        )
                        .into_any_element(),
                    ),
                )
            } else {
                render_empty_state_with_action(p, IconName::Truck, title, Some(hint.into()), None)
            };
            rows = rows.child(empty_el);
        } else {
            let slice_len = page_slice.len();
            for (local_idx, ord) in page_slice.iter().enumerate() {
                let oid = ord.order_id;
                let (st_icon, st_tone) = ord.status.icon_and_tone();
                let (_, st_label) = ord.status.badge();
                let is_pending = is_pending_order(ord.status);
                let action_label = if is_pending {
                    "Abrir recepción"
                } else {
                    "Ver resumen"
                };
                let date_label = if is_pending {
                    format_short_date(ord.ordered_at.as_deref())
                } else {
                    format_short_date(ord.received_at.as_deref().or(ord.ordered_at.as_deref()))
                };
                let mode_label = if ord.blind_receiving {
                    "A ciegas"
                } else {
                    "Estándar"
                };
                let short_id = oid.to_string();
                let short_id_slice = short_id.get(..8).unwrap_or(&short_id).to_string();

                rows = rows.child(
                    div()
                        .id(ElementId::Name(format!("recv-inbox-row-{oid}").into()))
                        .debug_selector(move || format!("recv-inbox-row-{oid}"))
                        .px_3()
                        .py_2p5()
                        .when(local_idx + 1 < slice_len, |r| {
                            r.border_b_1().border_color(p.border_subtle)
                        })
                        .hover(move |s| s.bg(p.elevated_bg))
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(220.0))
                                .overflow_hidden()
                                .flex()
                                .flex_col()
                                .gap_0p5()
                                .child(
                                    div()
                                        .truncate()
                                        .font_family(FONT_UI)
                                        .text_size(px(TYPE_BODY))
                                        .line_height(px(22.0))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(p.text_primary)
                                        .child(
                                            ord.supplier_name
                                                .clone()
                                                .unwrap_or_else(|| "Sin proveedor".to_string()),
                                        ),
                                )
                                .child(
                                    div()
                                        .font_family(FONT_UI)
                                        .font_features(tabular_nums())
                                        .text_size(px(TYPE_CAPTION))
                                        .line_height(px(16.0))
                                        .text_color(p.text_muted)
                                        .child(format!("Orden #{short_id_slice}")),
                                ),
                        )
                        .child(
                            div()
                                .w(px(124.0))
                                .flex_shrink_0()
                                .child(render_status_badge(p, st_tone, st_icon, st_label)),
                        )
                        .child(
                            div()
                                .w(px(112.0))
                                .flex_shrink_0()
                                .child(render_tech_tag(p, mode_label)),
                        )
                        .child(
                            div()
                                .w(px(84.0))
                                .flex_shrink_0()
                                .font_family(FONT_UI)
                                .font_features(tabular_nums())
                                .text_size(px(TYPE_CAPTION))
                                .text_color(p.text_secondary)
                                .text_right()
                                .child(format!("{}", ord.lines.len())),
                        )
                        .child(
                            div()
                                .w(px(116.0))
                                .flex_shrink_0()
                                .font_family(FONT_UI)
                                .font_features(tabular_nums())
                                .text_size(px(TYPE_CAPTION))
                                .text_color(p.text_muted)
                                .child(date_label),
                        )
                        .child(
                            div()
                                .w(px(140.0))
                                .flex_shrink_0()
                                .flex()
                                .justify_end()
                                .child(render_button(
                                    p,
                                    ElementId::Name(format!("recv-open-{oid}").into()),
                                    Some(format!("recv-open-{oid}")),
                                    action_label,
                                    Some(if is_pending {
                                        IconName::ArrowRight
                                    } else {
                                        IconName::ClipboardText
                                    }),
                                    if is_pending {
                                        ButtonVariant::Primary
                                    } else {
                                        ButtonVariant::Secondary
                                    },
                                    ButtonSize::Sm,
                                    false,
                                    cx.listener(move |this, _, _, cx| {
                                        this.open_order_detail(oid, cx);
                                    }),
                                )),
                        ),
                );
            }
        }

        let on_size = self.on_page_size_change.clone();
        let inbox_table = render_table_shell(p, "recv-inbox-table")
            .child(render_table_scroll_wrap(
                "recv-inbox-scroll",
                table_min_width_px(&cols, 0.0),
                rows.into_any_element(),
            ))
            .child(render_table_pagination(
                p,
                "recv-inbox-pagination",
                self.inbox_pagination,
                total,
                cx.listener(move |this, page, _, cx| {
                    this.inbox_pagination.set_page(*page, total);
                    cx.notify();
                }),
                cx.listener(move |this, size, window, cx| {
                    this.set_page_size(*size, cx);
                    if let Some(cb) = &on_size {
                        cb(*size, window, cx);
                    }
                }),
            ));

        let header_action = self.on_open_restock.clone().map(|handler| {
            render_button(
                p,
                "recv-header-restock",
                Some("recv-header-restock".to_string()),
                "Ir a Reposición",
                Some(IconName::ArrowRight),
                ButtonVariant::Secondary,
                ButtonSize::Sm,
                false,
                move |_, window, cx| handler(window, cx),
            )
            .into_any_element()
        });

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
                "Recepción de mercancía",
                Some(
                    "Gestiona órdenes pendientes por recibir y consulta el historial de entregas completadas."
                        .into(),
                ),
                header_action,
            ))
            .child(tabs)
            .when(self.on_toast.is_none(), |el| {
                el.when_some(self.feedback.clone(), |el2, msg| {
                    el2.child(render_feedback_banner(p, None, msg))
                })
            })
            .child(inbox_table)
    }

    fn render_order_detail(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = active_palette(cx);
        let current = self.selected_order().cloned();
        let is_read_only_summary = current.as_ref().is_some_and(|o| {
            matches!(
                o.status,
                RestockOrderStatusVm::Received | RestockOrderStatusVm::Cancelled
            )
        });
        let reveal_expected = current
            .as_ref()
            .is_some_and(|o| !o.blind_receiving || is_read_only_summary);
        let can_confirm = current.as_ref().is_some_and(|o| {
            matches!(
                o.status,
                RestockOrderStatusVm::Sent | RestockOrderStatusVm::Receiving
            ) && self.data.permissions.can_use()
        });
        let can_mark_all =
            can_confirm && current.as_ref().is_some_and(|o| !o.blind_receiving);

        let (counted_lines, total_order_lines) = self.counted_progress();

        let mut header_cols = vec![
            TableColumn::flex("ARTÍCULO", 180.0, TableAlign::Left),
            TableColumn::fixed("SKU", 116.0, TableAlign::Left),
        ];
        if reveal_expected {
            header_cols.push(TableColumn::fixed("SOLICITADO", 112.0, TableAlign::Right));
        }
        header_cols.push(TableColumn::fixed(
            "CONTEO FÍSICO",
            136.0,
            TableAlign::Center,
        ));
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

        let total_lines_for_pagination = current.as_ref().map_or(0, |o| o.lines.len());
        if let Some(ref order) = current {
            if order.lines.is_empty() {
                table_rows = table_rows.child(render_empty_state(
                    p,
                    IconName::Truck,
                    "Orden sin líneas",
                    None,
                ));
            } else {
                let range = self.lines_pagination.slice_range(order.lines.len());
                let slice_end = range.end;
                for idx in range {
                    let line = &order.lines[idx];
                    let is_expirable = line.item_kind == ItemKind::ExpirableConsumable;
                    let counted_qty = line.counted_text.trim().parse::<u32>().unwrap_or(0);
                    let show_batch_fields = is_expirable && can_confirm && counted_qty > 0;
                    let expected_sel = format!("recv-expected-qty-{idx}");
                    let discrepancy = line.discrepancy_qty;
                    let is_selected = self.selected_line == idx;
                    let line_counted_display = if line.counted_text.trim().is_empty() {
                        "—".to_string()
                    } else {
                        format!(
                            "{} {}",
                            line.counted_text.trim(),
                            unit_label_es(line.base_unit, counted_qty)
                        )
                    };

                    table_rows = table_rows.child(
                        div()
                            .id(ElementId::Name(format!("recv-line-{idx}").into()))
                            .flex_shrink_0()
                            .when(idx + 1 < slice_end, |r| {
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
                                            .child(
                                                div()
                                                    .w(px(136.0))
                                                    .flex_shrink_0()
                                                    .flex()
                                                    .justify_center()
                                                    .child(if can_confirm {
                                                        self.line_inputs
                                                            .get(idx)
                                                            .map(|li| li.counted.clone().into_any_element())
                                                            .unwrap_or_else(|| {
                                                                div().into_any_element()
                                                            })
                                                    } else {
                                                        div()
                                                            .font_family(FONT_UI)
                                                            .font_features(tabular_nums())
                                                            .text_size(px(TYPE_CAPTION))
                                                            .font_weight(
                                                                gpui::FontWeight::SEMIBOLD,
                                                            )
                                                            .text_color(p.text_primary)
                                                            .child(line_counted_display)
                                                            .into_any_element()
                                                    }),
                                            )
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
                                    .when(show_batch_fields, |el| {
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
                "Orden no encontrada",
                Some("Vuelve a la bandeja de recepción para elegir otra orden.".into()),
            ));
        }

        let on_size = self.on_page_size_change.clone();
        let table = render_table_shell(p, "recv-lines-table")
            .child(render_table_scroll_wrap(
                "recv-lines-scroll",
                table_min_width_px(&header_cols, 3.0),
                table_rows.into_any_element(),
            ))
            .child(render_table_pagination(
                p,
                "recv-lines-pagination",
                self.lines_pagination,
                total_lines_for_pagination,
                cx.listener(move |this, page, _, cx| {
                    this.lines_pagination.set_page(*page, total_lines_for_pagination);
                    cx.notify();
                }),
                cx.listener(move |this, size, window, cx| {
                    this.set_page_size(*size, cx);
                    if let Some(cb) = &on_size {
                        cb(*size, window, cx);
                    }
                }),
            ));

        let summary_banner = current.as_ref().filter(|_| is_read_only_summary).map(|order| {
            let total_req: u64 = order.lines.iter().map(|l| u64::from(l.requested_qty)).sum();
            let total_rec: u64 = order
                .lines
                .iter()
                .map(|l| u64::from(l.counted_text.trim().parse::<u32>().unwrap_or(0)))
                .sum();
            let diff_lines = order
                .lines
                .iter()
                .filter(|l| l.discrepancy_qty.is_some_and(|d| d != 0))
                .count();
            let date_txt = format_short_date(order.received_at.as_deref().or(order.ordered_at.as_deref()));
            let msg = if order.status == RestockOrderStatusVm::Cancelled {
                format!(
                    "Orden cancelada · {} · {} líneas · Fecha: {date_txt}",
                    order.supplier_name.as_deref().unwrap_or("Sin proveedor"),
                    order.lines.len(),
                )
            } else {
                format!(
                    "Recepción completada · {} · Solicitadas: {total_req} · Recibidas: {total_rec} · Líneas con diferencia: {diff_lines} · Fecha: {date_txt}",
                    order.supplier_name.as_deref().unwrap_or("Sin proveedor"),
                )
            };
            render_banner(
                p,
                Some("recv-completed-summary".to_string()),
                if order.status == RestockOrderStatusVm::Cancelled {
                    BannerTone::Warning
                } else {
                    BannerTone::Ok
                },
                if order.status == RestockOrderStatusVm::Cancelled {
                    IconName::XCircle
                } else {
                    IconName::CheckCircle
                },
                msg,
            )
            .id(ElementId::Name("recv-completed-summary".into()))
        });

        let header_title = match current.as_ref() {
            Some(o) if is_read_only_summary => {
                if o.status == RestockOrderStatusVm::Cancelled {
                    "Resumen de orden cancelada"
                } else {
                    "Resumen de recepción"
                }
            }
            Some(o) if o.blind_receiving => "Recepción a ciegas",
            _ => "Recepción de reposición",
        };
        let header_subtitle = current.as_ref().map(|o| {
            let sup = o.supplier_name.as_deref().unwrap_or("Sin proveedor");
            if is_read_only_summary {
                format!("Proveedor: {sup} · Vista de solo lectura.")
            } else if o.blind_receiving {
                format!(
                    "Proveedor: {sup} · Cuenta físicamente cada línea; las cantidades solicitadas se revelan al confirmar."
                )
            } else {
                format!(
                    "Proveedor: {sup} · Verifica las cantidades recibidas; escaneo HID suma +1 en foco libre."
                )
            }
        });

        let header_actions = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(render_button(
                p,
                "recv-back-inbox",
                Some("recv-back-inbox".to_string()),
                "Volver",
                Some(IconName::ArrowLeft),
                ButtonVariant::Secondary,
                ButtonSize::Sm,
                false,
                cx.listener(|this, _, _, cx| {
                    this.show_inbox(cx);
                }),
            ))
            .when(can_confirm, |el| {
                el.child(
                    div()
                        .id("recv-progress-counter")
                        .debug_selector(|| "recv-progress-counter".to_string())
                        .child(render_tech_tag(
                            p,
                            format!("{counted_lines} / {total_order_lines} contadas"),
                        )),
                )
            })
            .when(can_mark_all, |el| {
                el.child(render_button(
                    p,
                    "recv-mark-all",
                    Some("recv-mark-all".to_string()),
                    "Marcar todas como recibidas",
                    Some(IconName::CheckCircle),
                    ButtonVariant::Secondary,
                    ButtonSize::Sm,
                    false,
                    cx.listener(|this, _, _, cx| {
                        this.mark_all_as_received(cx);
                    }),
                ))
            })
            .when(can_confirm, |el| {
                el.child(render_button(
                    p,
                    "recv-confirm",
                    Some("recv-confirm".to_string()),
                    "Confirmar recepción",
                    Some(IconName::Check),
                    ButtonVariant::Primary,
                    ButtonSize::Md,
                    false,
                    cx.listener(|this, _, window, cx| {
                        this.submit_receive(window, cx);
                    }),
                ))
            });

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
                header_subtitle.map(Into::into),
                Some(header_actions.into_any_element()),
            ))
            .when_some(summary_banner, |el, banner| el.child(banner))
            .when(self.on_toast.is_none(), |el| {
                el.when_some(self.feedback.clone(), |el2, msg| {
                    el2.child(render_feedback_banner(p, None, msg))
                })
            })
            .child(table)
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
        match self.sub_view {
            ReceivingSubView::Inbox => self.render_inbox(cx).into_any_element(),
            ReceivingSubView::OrderDetail => self.render_order_detail(cx).into_any_element(),
        }
    }
}

fn is_pending_order(status: RestockOrderStatusVm) -> bool {
    matches!(
        status,
        RestockOrderStatusVm::Sent | RestockOrderStatusVm::Receiving
    )
}

fn format_short_date(raw: Option<&str>) -> String {
    match raw.map(str::trim).filter(|s| !s.is_empty()) {
        Some(s) if s.len() >= 10 && s.is_char_boundary(10) => s[..10].to_string(),
        Some(s) => s.chars().take(10).collect(),
        None => "—".to_string(),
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
