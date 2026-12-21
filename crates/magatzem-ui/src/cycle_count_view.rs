use std::sync::Arc;

use gpui::prelude::FluentBuilder;
use gpui::{
    App, AppContext, Context, ElementId, Entity, FocusHandle, Focusable, InteractiveElement,
    IntoElement, KeyDownEvent, ParentElement, Render, SharedString, StatefulInteractiveElement,
    Styled, Window, div, px,
};
use magatzem_core::{
    CaptureMethod, CountingUnit, ItemKind, WorkspacePermissions, evaluate_cycle_count_line,
};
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
use crate::icons::{IconName, icon};
use crate::theme::{
    QUICK_ACTION_MIN_PX, TYPE_BODY, TYPE_CAPTION, active_palette, tabular_nums,
};

/// Explicit keyboard target preventing numeric row entry or reason typing from triggering HID scans.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CycleCountFocusField {
    #[default]
    None,
    RowQty,
    Reason,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CycleCountLineVm {
    pub item_id: Uuid,
    pub sku: Option<String>,
    pub barcode: Option<String>,
    pub name: String,
    pub item_kind: ItemKind,
    pub base_unit: CountingUnit,
    pub location_id: Uuid,
    pub system_qty: u32,
    pub counted_text: String,
    pub confirmed: bool,
    pub capture_method: CaptureMethod,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CycleCountData {
    pub permissions: WorkspacePermissions,
    pub locations: Vec<(Uuid, String)>,
    pub selected_location_id: Option<Uuid>,
    pub rows: Vec<CycleCountLineVm>,
}

impl Default for CycleCountData {
    fn default() -> Self {
        Self {
            permissions: WorkspacePermissions::none(),
            locations: Vec::new(),
            selected_location_id: None,
            rows: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubmitCycleCountLineVm {
    pub item_id: Uuid,
    pub location_id: Uuid,
    pub counted_qty: u32,
    pub capture_method: CaptureMethod,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubmitCycleCountRequest {
    pub location_id: Uuid,
    pub reason: Option<String>,
    pub lines: Vec<SubmitCycleCountLineVm>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CycleCountBatchIntakeTarget {
    pub item_id: Uuid,
    pub location_id: Uuid,
    pub suggested_qty: u32,
}

pub type SelectCycleCountLocationHandler =
    Arc<dyn Fn(Uuid, &mut Window, &mut App) + Send + Sync>;
pub type SubmitCycleCountHandler =
    Arc<dyn Fn(SubmitCycleCountRequest, &mut Window, &mut App) + Send + Sync>;
pub type OpenBatchIntakeFromCountHandler =
    Arc<dyn Fn(CycleCountBatchIntakeTarget, &mut Window, &mut App) + Send + Sync>;

/// Keyboard-first Cycle Count view (`Conteo Rápido` — Momento 2, 100% `Tab`/`Enter` + HID).
pub struct CycleCountView {
    focus_handle: FocusHandle,
    data: CycleCountData,
    selected_index: usize,
    focus_field: CycleCountFocusField,
    reason: String,
    reason_input: Entity<TextInput>,
    row_qty_inputs: Vec<Entity<TextInput>>,
    pending_focus: bool,
    feedback: Option<SharedString>,
    on_select_location: Option<SelectCycleCountLocationHandler>,
    on_submit: Option<SubmitCycleCountHandler>,
    on_open_batch_intake: Option<OpenBatchIntakeFromCountHandler>,
    on_toast: Option<ToastSink>,
    on_hid_key: Option<HidKeyHandler>,
}

impl CycleCountView {
    #[must_use]
    pub fn new(data: CycleCountData, cx: &mut Context<Self>) -> Self {
        let weak_reason = cx.weak_entity();
        let weak_reason_focus = cx.weak_entity();
        let reason_input = cx.new(|cx| {
            TextInput::new("cc-reason-input", "Ej. Conteo semanal de pasillo...", cx)
                .with_debug_selector("cc-reason-input")
                .with_label("Motivo del conteo (opcional)")
                .on_focus(move |_window, cx| {
                    let weak = weak_reason_focus.clone();
                    cx.defer(move |cx| {
                        let _ = weak.update(cx, |this, cx| {
                            this.focus_field = CycleCountFocusField::Reason;
                            cx.notify();
                        });
                    });
                })
                .on_change(move |_text, _window, cx| {
                    let weak = weak_reason.clone();
                    cx.defer(move |cx| {
                        let _ = weak.update(cx, |this, cx| {
                            this.reason = this.reason_input.read(cx).value().to_string();
                            cx.notify();
                        });
                    });
                })
        });

        let mut view = Self {
            focus_handle: cx.focus_handle(),
            data,
            selected_index: 0,
            focus_field: CycleCountFocusField::RowQty,
            reason: String::new(),
            reason_input,
            row_qty_inputs: Vec::new(),
            pending_focus: false,
            feedback: None,
            on_select_location: None,
            on_submit: None,
            on_open_batch_intake: None,
            on_toast: None,
            on_hid_key: None,
        };
        view.rebuild_row_inputs(cx);
        view
    }

    fn rebuild_row_inputs(&mut self, cx: &mut Context<Self>) {
        self.row_qty_inputs = self
            .data
            .rows
            .iter()
            .enumerate()
            .map(|(idx, row)| {
                let weak_change = cx.weak_entity();
                let weak_focus = cx.weak_entity();
                let initial = row.counted_text.clone();
                let id = ElementId::Name(format!("cc-qty-input-{idx}").into());
                let selector = format!("cc-qty-input-{idx}");
                cx.new(|cx| {
                    let input_id = cx.entity_id();
                    TextInput::new(id, "0", cx)
                        .with_debug_selector(selector)
                        .with_style(TextInputStyle::Numeric)
                        .with_filter(InputFilter::Integer)
                        .with_initial_value(initial)
                        .on_focus(move |_window, cx| {
                            let weak = weak_focus.clone();
                            cx.defer(move |cx| {
                                let _ = weak.update(cx, |this, cx| {
                                    if this
                                        .row_qty_inputs
                                        .get(idx)
                                        .is_some_and(|e| e.entity_id() == input_id)
                                    {
                                        this.selected_index = idx;
                                        this.focus_field = CycleCountFocusField::RowQty;
                                        cx.notify();
                                    }
                                });
                            });
                        })
                        .on_change(move |_text, _window, cx| {
                            let weak = weak_change.clone();
                            cx.defer(move |cx| {
                                let _ = weak.update(cx, |this, cx| {
                                    if let Some(inp) = this
                                        .row_qty_inputs
                                        .get(idx)
                                        .filter(|e| e.entity_id() == input_id)
                                    {
                                        let val = inp.read(cx).value().to_string();
                                        if let Some(r) = this.data.rows.get_mut(idx) {
                                            r.counted_text = val;
                                            r.confirmed = false;
                                            this.selected_index = idx;
                                            this.focus_field = CycleCountFocusField::RowQty;
                                            cx.notify();
                                        }
                                    }
                                });
                            });
                        })
                })
            })
            .collect();
    }

    fn any_input_focused(&self, window: &Window, cx: &App) -> bool {
        self.reason_input.read(cx).is_focused(window)
            || self
                .row_qty_inputs
                .iter()
                .any(|inp| inp.read(cx).is_focused(window))
    }

    #[must_use]
    pub fn with_on_select_location(mut self, handler: SelectCycleCountLocationHandler) -> Self {
        self.on_select_location = Some(handler);
        self
    }

    #[must_use]
    pub fn with_on_submit(mut self, handler: SubmitCycleCountHandler) -> Self {
        self.on_submit = Some(handler);
        self
    }

    #[must_use]
    pub fn with_on_open_batch_intake(
        mut self,
        handler: OpenBatchIntakeFromCountHandler,
    ) -> Self {
        self.on_open_batch_intake = Some(handler);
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

    pub fn replace_data(&mut self, data: CycleCountData, cx: &mut Context<Self>) {
        self.data = data;
        if self.selected_index >= self.data.rows.len() {
            self.selected_index = 0;
        }
        self.rebuild_row_inputs(cx);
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
    pub const fn selected_index(&self) -> usize {
        self.selected_index
    }

    #[must_use]
    pub const fn focus_field(&self) -> CycleCountFocusField {
        self.focus_field
    }

    pub fn set_focus_field(&mut self, field: CycleCountFocusField, cx: &mut Context<Self>) {
        self.focus_field = field;
        self.pending_focus = true;
        cx.notify();
    }

    pub fn select_row(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.data.rows.len() {
            self.selected_index = index;
            self.focus_field = CycleCountFocusField::RowQty;
            self.pending_focus = true;
            cx.notify();
        }
    }

    pub fn set_row_counted_text(
        &mut self,
        index: usize,
        text: String,
        cx: &mut Context<Self>,
    ) {
        if let Some(row) = self.data.rows.get_mut(index) {
            row.counted_text = text.clone();
            row.confirmed = false;
            if let Some(inp) = self.row_qty_inputs.get(index) {
                inp.update(cx, |i, cx| i.set_value(text, None, cx));
            }
            cx.notify();
        }
    }

    #[must_use]
    pub fn data(&self) -> &CycleCountData {
        &self.data
    }

    pub fn trigger_open_batch_intake(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(row) = self.data.rows.get(index) else {
            return false;
        };
        let Ok(counted_qty) = row.counted_text.trim().parse::<u32>() else {
            return false;
        };
        let Ok(eval) =
            evaluate_cycle_count_line(row.item_kind, i64::from(row.system_qty), i64::from(counted_qty))
        else {
            return false;
        };
        if !eval.requires_batch_intake() {
            return false;
        }
        let target = CycleCountBatchIntakeTarget {
            item_id: row.item_id,
            location_id: row.location_id,
            suggested_qty: u32::try_from(eval.delta().max(1)).unwrap_or(1),
        };
        if let Some(handler) = self.on_open_batch_intake.clone() {
            handler(target, window, cx);
            return true;
        }
        false
    }

    pub fn submit_cycle_count(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.data.permissions.can_use() {
            self.set_feedback(
                Some("Sin permiso 'inventory_use' para confirmar conteos cíclicos.".into()),
                cx,
            );
            return false;
        }
        let Some(location_id) = self.data.selected_location_id else {
            self.set_feedback(
                Some("Selecciona una ubicación antes de confirmar el conteo.".into()),
                cx,
            );
            return false;
        };
        if self.data.rows.is_empty() {
            self.set_feedback(Some("No hay artículos cargados en esta ubicación.".into()), cx);
            return false;
        }

        for (idx, row) in self.data.rows.iter_mut().enumerate() {
            if let Some(inp) = self.row_qty_inputs.get(idx) {
                row.counted_text = inp.read(cx).value().to_string();
            }
        }
        self.reason = self.reason_input.read(cx).value().to_string();

        let mut lines = Vec::with_capacity(self.data.rows.len());
        for row in &self.data.rows {
            let Ok(counted_qty) = row.counted_text.trim().parse::<u32>() else {
                self.set_feedback(
                    Some(
                        format!("Cantidad inválida para '{}': usa un entero >= 0.", row.name)
                            .into(),
                    ),
                    cx,
                );
                return false;
            };
            match evaluate_cycle_count_line(
                row.item_kind,
                i64::from(row.system_qty),
                i64::from(counted_qty),
            ) {
                Ok(eval) if eval.requires_batch_intake() => {
                    self.set_feedback(
                        Some(
                            format!(
                                "'{}' es caducable y excede el saldo del sistema: usa 'Ingresar lote con vencimiento'.",
                                row.name
                            )
                            .into(),
                        ),
                        cx,
                    );
                    return false;
                }
                Ok(_) => {}
                Err(err) => {
                    self.set_feedback(Some(err.to_string().into()), cx);
                    return false;
                }
            }
            lines.push(SubmitCycleCountLineVm {
                item_id: row.item_id,
                location_id: row.location_id,
                counted_qty,
                capture_method: row.capture_method,
            });
        }

        let reason = self.reason.trim();
        let req = SubmitCycleCountRequest {
            location_id,
            reason: (!reason.is_empty()).then(|| reason.to_string()),
            lines,
        };
        self.feedback = None;
        self.reason.clear();
        self.reason_input
            .update(cx, |i, cx| i.set_value("", None, cx));
        cx.notify();
        if let Some(handler) = self.on_submit.clone() {
            handler(req, window, cx);
        }
        true
    }

    fn jump_by_hid_scan(&mut self, scanned_code: &str, cx: &mut Context<Self>) {
        let needle = scanned_code.trim();
        if needle.is_empty() {
            return;
        }
        if let Some(idx) = self.data.rows.iter().position(|row| {
            row.barcode
                .as_deref()
                .is_some_and(|b| b.eq_ignore_ascii_case(needle))
                || row
                    .sku
                    .as_deref()
                    .is_some_and(|s| s.eq_ignore_ascii_case(needle))
        }) {
            self.selected_index = idx;
            self.focus_field = CycleCountFocusField::RowQty;
            self.pending_focus = true;
            if let Some(row) = self.data.rows.get_mut(idx) {
                row.capture_method = CaptureMethod::Barcode;
            }
            self.set_feedback(
                Some(format!("Escaneado: {}", self.data.rows[idx].name).into()),
                cx,
            );
        } else {
            self.set_feedback(
                Some(format!("Código '{needle}' no está en el conteo de esta ubicación.").into()),
                cx,
            );
        }
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.key.eq_ignore_ascii_case("escape") {
            self.focus_field = CycleCountFocusField::None;
            let fh = self.focus_handle.clone();
            window.focus(&fh, cx);
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if event.keystroke.key.eq_ignore_ascii_case("tab") {
            if !self.data.rows.is_empty() {
                let current = self
                    .row_qty_inputs
                    .iter()
                    .position(|i| i.read(cx).is_focused(window))
                    .unwrap_or(self.selected_index);
                if event.keystroke.modifiers.shift {
                    self.selected_index = if current == 0 {
                        self.data.rows.len() - 1
                    } else {
                        current - 1
                    };
                } else {
                    self.selected_index = (current + 1) % self.data.rows.len();
                }
                self.focus_field = CycleCountFocusField::RowQty;
                if let Some(inp) = self.row_qty_inputs.get(self.selected_index) {
                    let fh = inp.focus_handle(cx);
                    window.focus(&fh, cx);
                }
                cx.stop_propagation();
                cx.notify();
            }
            return;
        }
        if event.keystroke.key.eq_ignore_ascii_case("enter") {
            let focused_row = self
                .row_qty_inputs
                .iter()
                .position(|i| i.read(cx).is_focused(window));
            let active_row = focused_row.or_else(|| {
                (self.focus_field == CycleCountFocusField::RowQty).then_some(self.selected_index)
            });
            if let Some(idx) = active_row {
                if let Some(row) = self.data.rows.get_mut(idx) {
                    row.confirmed = true;
                }
                self.selected_index = idx;
                if !self.data.rows.is_empty() && self.selected_index + 1 < self.data.rows.len() {
                    self.selected_index += 1;
                }
                self.focus_field = CycleCountFocusField::RowQty;
                if let Some(inp) = self.row_qty_inputs.get(self.selected_index) {
                    let fh = inp.focus_handle(cx);
                    window.focus(&fh, cx);
                }
                cx.stop_propagation();
                cx.notify();
                return;
            }
        }

        // Only decode HID burst when operator is NOT editing numeric quantity or reason text.
        if self.focus_field == CycleCountFocusField::None
            && !self.any_input_focused(window, cx)
            && let Some(hid) = self.on_hid_key.as_ref()
            && let Some(code) = hid(event)
        {
            self.jump_by_hid_scan(&code, cx);
            cx.stop_propagation();
        }
    }
}

impl Focusable for CycleCountView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match self.focus_field {
            CycleCountFocusField::RowQty => self
                .row_qty_inputs
                .get(self.selected_index)
                .map_or_else(|| self.focus_handle.clone(), |inp| inp.focus_handle(cx)),
            CycleCountFocusField::Reason => self.reason_input.focus_handle(cx),
            CycleCountFocusField::None => self.focus_handle.clone(),
        }
    }
}

impl Render for CycleCountView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.pending_focus {
            self.pending_focus = false;
            let fh = self.focus_handle(cx);
            window.focus(&fh, cx);
        }
        let p = active_palette(cx);

        let mut loc_pills = div().flex_shrink_0().flex().flex_wrap().gap_2();
        for (loc_id, loc_name) in &self.data.locations {
            let selected = self.data.selected_location_id == Some(*loc_id);
            let id_str = format!("cc-loc-{loc_id}");
            let loc_val = *loc_id;
            loc_pills = loc_pills.child(render_filter_chip(
                p,
                ElementId::Name(id_str.into()),
                None,
                loc_name.clone(),
                selected,
                cx.listener(move |this, _, window, cx| {
                    this.feedback = None;
                    if let Some(handler) = this.on_select_location.clone() {
                        handler(loc_val, window, cx);
                    }
                }),
            ));
        }

        let confirmed_count = self.data.rows.iter().filter(|r| r.confirmed).count();
        let mut has_blocked_surplus = false;
        let cc_cols = [
            TableColumn::flex("ARTÍCULO", 168.0, TableAlign::Left),
            TableColumn::fixed("SKU", 112.0, TableAlign::Left),
            TableColumn::fixed("UNIDAD", 76.0, TableAlign::Left),
            TableColumn::fixed("SISTEMA", 76.0, TableAlign::Right),
            TableColumn::fixed("CONTEO", 100.0, TableAlign::Center),
            TableColumn::fixed("DIFERENCIA", 228.0, TableAlign::Right),
        ];
        let mut rows_wrap = div()
            .flex()
            .flex_col()
            .child(render_table_columns_header_with_inset(p, 3.0, &cc_cols));

        if self.data.rows.is_empty() {
            rows_wrap = rows_wrap.child(render_empty_state(
                p,
                IconName::ClipboardText,
                "Sin artículos en la ubicación seleccionada",
                Some("Selecciona una ubicación arriba para iniciar el conteo rápido.".into()),
            ));
        } else {
            let total = self.data.rows.len();
            let focused_row = self
                .row_qty_inputs
                .iter()
                .position(|i| i.read(cx).is_focused(window));
            for (idx, row) in self.data.rows.iter().enumerate() {
                let active = focused_row.unwrap_or(self.selected_index) == idx;
                let parsed = row.counted_text.trim().parse::<u32>().ok();
                let eval = parsed.and_then(|c| {
                    evaluate_cycle_count_line(
                        row.item_kind,
                        i64::from(row.system_qty),
                        i64::from(c),
                    )
                    .ok()
                });
                let (delta_tone, delta_icon, delta_txt, is_blocked, surplus_qty) = match eval {
                    Some(ev) if ev.requires_batch_intake() => {
                        has_blocked_surplus = true;
                        let sug = u32::try_from(ev.delta().max(1)).unwrap_or(1);
                        (
                            StatusTone::Critical,
                            IconName::Warning,
                            format!("+{} (Exige lote y caducidad)", ev.delta()),
                            true,
                            sug,
                        )
                    }
                    Some(ev) if ev.delta() > 0 => (
                        StatusTone::Accent,
                        IconName::Plus,
                        format!("+{}", ev.delta()),
                        false,
                        0,
                    ),
                    Some(ev) if ev.delta() < 0 => (
                        StatusTone::Warning,
                        IconName::Minus,
                        format!("{}", ev.delta()),
                        false,
                        0,
                    ),
                    Some(_) => (
                        StatusTone::Ok,
                        IconName::CheckCircle,
                        "0 (Sin diferencia)".to_string(),
                        false,
                        0,
                    ),
                    None => (
                        StatusTone::Critical,
                        IconName::XCircle,
                        "Cantidad inválida".to_string(),
                        false,
                        0,
                    ),
                };
                let item_id = row.item_id;
                let loc_id = row.location_id;
                let batch_btn_id = format!("cc-open-batch-{idx}");

                rows_wrap = rows_wrap.child(
                    div()
                        .id(ElementId::Name(format!("cc-row-{idx}").into()))
                        .flex_shrink_0()
                        .min_h(px(QUICK_ACTION_MIN_PX))
                        .when(idx + 1 < total, |r| {
                            r.border_b_1().border_color(p.border_subtle)
                        })
                        .bg(if active { p.elevated_bg } else { p.surface_bg })
                        .hover(move |s| s.bg(p.elevated_bg))
                        .overflow_hidden()
                        .flex()
                        .items_stretch()
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.select_row(idx, cx);
                            this.focus_handle.focus(window, cx);
                        }))
                        .child(div().w(px(3.0)).flex_shrink_0().bg(if active {
                            p.accent_bg
                        } else if row.confirmed {
                            p.ok_border
                        } else {
                            p.surface_bg
                        }))
                        .child(
                            div()
                                .flex_1()
                                .px_3()
                                .py_2p5()
                                .flex()
                                .items_center()
                                .gap_3()
                                // Col 1: ARTÍCULO
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(168.0))
                                        .overflow_hidden()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .child(icon(
                                            if row.confirmed {
                                                IconName::CheckCircle
                                            } else {
                                                IconName::Clock
                                            },
                                            16.0,
                                            if row.confirmed {
                                                p.ok_fg
                                            } else {
                                                p.text_muted
                                            },
                                        ))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .font_family(FONT_UI)
                                                .text_size(px(TYPE_BODY))
                                                .line_height(px(24.0))
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(p.text_primary)
                                                .child(row.name.clone()),
                                        ),
                                )
                                // Col 2: SKU
                                .child(
                                    div()
                                        .w(px(112.0))
                                        .flex_shrink_0()
                                        .overflow_hidden()
                                        .flex()
                                        .items_center()
                                        .child(match row.sku.as_deref() {
                                            Some(sku) => render_tech_tag(p, sku.to_string())
                                                .into_any_element(),
                                            None => div()
                                                .font_family(FONT_UI)
                                                .text_size(px(TYPE_CAPTION))
                                                .line_height(px(20.0))
                                                .text_color(p.text_muted)
                                                .child("—")
                                                .into_any_element(),
                                        }),
                                )
                                // Col 3: UNIDAD
                                .child(
                                    div()
                                        .w(px(76.0))
                                        .flex_shrink_0()
                                        .font_family(FONT_UI)
                                        .text_size(px(TYPE_CAPTION))
                                        .line_height(px(20.0))
                                        .text_color(p.text_secondary)
                                        .child(unit_label_es(row.base_unit, row.system_qty)),
                                )
                                // Col 4: SISTEMA
                                .child(
                                    div()
                                        .w(px(76.0))
                                        .flex_shrink_0()
                                        .font_family(FONT_UI)
                                        .font_features(tabular_nums())
                                        .text_size(px(TYPE_BODY))
                                        .line_height(px(24.0))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(p.text_secondary)
                                        .text_right()
                                        .child(row.system_qty.to_string()),
                                )
                                // Col 5: CONTEO
                                .child(
                                    div()
                                        .w(px(100.0))
                                        .flex_shrink_0()
                                        .flex()
                                        .justify_center()
                                        .when_some(
                                            self.row_qty_inputs.get(idx).cloned(),
                                            |el, inp| el.child(inp),
                                        ),
                                )
                                // Col 6: DIFERENCIA
                                .child(
                                    div()
                                        .w(px(228.0))
                                        .flex_shrink_0()
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .justify_end()
                                        .gap_2()
                                        .font_features(tabular_nums())
                                        .child(render_status_badge(
                                            p,
                                            delta_tone,
                                            delta_icon,
                                            format!("Δ {delta_txt}"),
                                        ))
                                        .when(is_blocked, |el| {
                                            el.child(render_button(
                                                p,
                                                ElementId::Name(batch_btn_id.clone().into()),
                                                Some(batch_btn_id),
                                                "Ingresar lote",
                                                Some(IconName::Plus),
                                                ButtonVariant::Secondary,
                                                ButtonSize::Sm,
                                                false,
                                                cx.listener(move |this, _, window, cx| {
                                                    if let Some(handler) =
                                                        this.on_open_batch_intake.clone()
                                                    {
                                                        handler(
                                                            CycleCountBatchIntakeTarget {
                                                                item_id,
                                                                location_id: loc_id,
                                                                suggested_qty: surplus_qty,
                                                            },
                                                            window,
                                                            cx,
                                                        );
                                                    }
                                                }),
                                            ))
                                        }),
                                ),
                        ),
                );
            }
        }
        let table = render_table_shell(p, "cc-rows-table").child(render_table_scroll_wrap(
            "cc-rows-scroll",
            table_min_width_px(&cc_cols, 3.0),
            rows_wrap.into_any_element(),
        ));

        div()
            .id("cycle-count-view")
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
                "Conteo Rápido por ubicación",
                Some("Tab: siguiente fila · Enter: confirmar fila · Esc: modo escáner HID".into()),
                Some(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(render_tech_tag(
                            p,
                            format!("{confirmed_count} / {} confirmadas", self.data.rows.len()),
                        ))
                        .child(render_button(
                            p,
                            "cc-submit",
                            None,
                            "Confirmar conteo",
                            Some(IconName::Check),
                            ButtonVariant::Primary,
                            ButtonSize::Md,
                            has_blocked_surplus
                                || !self.data.permissions.can_use()
                                || self.data.rows.is_empty(),
                            cx.listener(|this, _, window, cx| {
                                this.submit_cycle_count(window, cx);
                            }),
                        ))
                        .into_any_element(),
                ),
            ))
            .child(loc_pills)
            .when(self.on_toast.is_none(), |el| {
                el.when_some(self.feedback.clone(), |el2, msg| {
                    el2.child(
                        render_feedback_banner(p, Some("cc-feedback".to_string()), msg)
                            .id("cc-feedback"),
                    )
                })
            })
            .child(self.reason_input.clone())
            .child(table)
    }
}
