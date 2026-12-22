//! Reusable in-place modal for registering an expirable batch (`F03`, `F18`).
//!
//! Used directly inside `DailyDashboardView` (`+ Lote`) and `CycleCountView` (`Ingresar lote`)
//! so operators never lose context or navigate away to `ItemDetail`.

use gpui::prelude::FluentBuilder;
use gpui::{
    App, AppContext, Context, Entity, FocusHandle, Focusable, InteractiveElement, IntoElement,
    KeyDownEvent, ParentElement, Render, SharedString, Styled, Window, div, px,
};
use uuid::Uuid;

use crate::components::{
    ButtonSize, ButtonVariant, ComboboxOption, InputFilter, SearchableCombobox, TextInput,
    render_button, render_feedback_banner, render_modal,
};
use crate::fonts::FONT_UI;
use crate::icons::IconName;
use crate::item_detail::{BatchIntakeHandler, BatchIntakeRequest};
use crate::theme::active_palette;

/// Parameters passed to [`BatchIntakeModal::open`].
#[derive(Debug, Clone)]
pub struct BatchIntakeModalOpenArgs {
    pub item_id: Uuid,
    pub item_name: String,
    pub locations: Vec<(Uuid, String)>,
    pub default_location_id: Option<Uuid>,
    pub suggested_qty: u32,
}

#[derive(Debug, Clone)]
struct BatchIntakeDraftSnapshot {
    item_id: Uuid,
    item_name: SharedString,
    locations: Vec<(Uuid, String)>,
    location_id: Option<Uuid>,
    batch_code: String,
    expires_at: String,
    qty: String,
    reason: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FocusField {
    BatchCode,
    ExpiresAt,
    Qty,
    Reason,
}

/// Reusable modal entity allowing operators to record a new batch with expiry date *in-place*.
pub struct BatchIntakeModal {
    open: bool,
    item_id: Option<Uuid>,
    item_name: SharedString,
    locations: Vec<(Uuid, String)>,
    selected_location_id: Option<Uuid>,
    location_combobox: Entity<SearchableCombobox>,
    batch_code_input: Entity<TextInput>,
    expires_at_input: Entity<TextInput>,
    qty_input: Entity<TextInput>,
    reason_input: Entity<TextInput>,
    pending_focus: bool,
    feedback: Option<SharedString>,
    pending_submit: Option<BatchIntakeDraftSnapshot>,
    on_submit: Option<BatchIntakeHandler>,
}

impl BatchIntakeModal {
    #[must_use]
    pub fn new(cx: &mut Context<Self>) -> Self {
        let weak_loc = cx.weak_entity();
        let location_combobox = cx.new(|cx| {
            SearchableCombobox::new("in-place-batch-loc", "Selecciona ubicación...", cx)
                .with_label("Ubicación destino *")
                .on_select(move |_, _, cx| {
                    let weak = weak_loc.clone();
                    cx.defer(move |cx| {
                        let _ = weak.update(cx, |this, cx| {
                            let parsed = this
                                .location_combobox
                                .read(cx)
                                .selected_id()
                                .and_then(|s| Uuid::parse_str(s.as_ref()).ok());
                            this.selected_location_id = parsed;
                            cx.notify();
                        });
                    });
                })
        });

        let batch_code_input = cx.new(|cx| {
            TextInput::new("in-place-batch-code", "LOT-2026-01", cx)
                .with_debug_selector("in-place-batch-code")
                .with_label("Código lote *")
        });
        let expires_at_input = cx.new(|cx| {
            TextInput::new("in-place-batch-expires-at", "2027-06-30", cx)
                .with_debug_selector("in-place-batch-expires-at")
                .with_label("Caducidad (AAAA-MM-DD) *")
                .with_filter(InputFilter::DateIso)
                .with_max_len(10)
        });
        let qty_input = cx.new(|cx| {
            TextInput::new("in-place-batch-qty", "1", cx)
                .with_debug_selector("in-place-batch-qty")
                .with_label("Cantidad *")
                .with_filter(InputFilter::Integer)
                .with_initial_value("1")
        });
        let reason_input = cx.new(|cx| {
            TextInput::new(
                "in-place-batch-reason",
                "Recepción o ajuste de inventario",
                cx,
            )
            .with_debug_selector("in-place-batch-reason")
            .with_label("Motivo (opcional)")
        });

        Self {
            open: false,
            item_id: None,
            item_name: SharedString::default(),
            locations: Vec::new(),
            selected_location_id: None,
            location_combobox,
            batch_code_input,
            expires_at_input,
            qty_input,
            reason_input,
            pending_focus: false,
            feedback: None,
            pending_submit: None,
            on_submit: None,
        }
    }

    #[must_use]
    pub fn with_on_submit(mut self, handler: BatchIntakeHandler) -> Self {
        self.on_submit = Some(handler);
        self
    }

    pub fn set_on_submit(&mut self, handler: BatchIntakeHandler) {
        self.on_submit = Some(handler);
    }

    pub fn open(&mut self, args: BatchIntakeModalOpenArgs, cx: &mut Context<Self>) {
        let selected_loc = args
            .default_location_id
            .filter(|id| args.locations.iter().any(|(lid, _)| lid == id))
            .or_else(|| args.locations.first().map(|(id, _)| *id));

        self.item_id = Some(args.item_id);
        self.item_name = SharedString::from(args.item_name);
        self.locations = args.locations;
        self.selected_location_id = selected_loc;
        self.sync_location_combobox(cx);

        let qty = args.suggested_qty.max(1).to_string();
        self.batch_code_input
            .update(cx, |i, cx| i.set_value("", None, cx));
        self.expires_at_input
            .update(cx, |i, cx| i.set_value("", None, cx));
        self.qty_input
            .update(cx, |i, cx| i.set_value(qty, None, cx));
        self.reason_input
            .update(cx, |i, cx| i.set_value("", None, cx));

        self.feedback = None;
        self.pending_submit = None;
        self.open = true;
        self.pending_focus = true;
        cx.notify();
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.location_combobox.update(cx, |c, cx| c.close(cx));
        self.batch_code_input
            .update(cx, |i, cx| i.set_value("", None, cx));
        self.expires_at_input
            .update(cx, |i, cx| i.set_value("", None, cx));
        self.qty_input
            .update(cx, |i, cx| i.set_value("1", None, cx));
        self.reason_input
            .update(cx, |i, cx| i.set_value("", None, cx));
        self.feedback = None;
        self.open = false;
        self.pending_focus = false;
        cx.notify();
    }

    #[must_use]
    pub const fn is_open(&self) -> bool {
        self.open
    }

    #[must_use]
    pub fn feedback(&self) -> Option<&str> {
        self.feedback.as_deref()
    }

    #[must_use]
    pub const fn item_id(&self) -> Option<Uuid> {
        self.item_id
    }

    /// Programmatic helper for updating form inputs (used in tests and quick prefill).
    pub fn set_draft_fields(
        &mut self,
        batch_code: &str,
        expires_at: &str,
        qty: &str,
        reason: &str,
        cx: &mut Context<Self>,
    ) {
        let code = batch_code.to_string();
        let exp = expires_at.to_string();
        let qty_str = qty.to_string();
        let reason_str = reason.to_string();
        self.batch_code_input
            .update(cx, |i, cx| i.set_value(code, None, cx));
        self.expires_at_input
            .update(cx, |i, cx| i.set_value(exp, None, cx));
        self.qty_input
            .update(cx, |i, cx| i.set_value(qty_str, None, cx));
        self.reason_input
            .update(cx, |i, cx| i.set_value(reason_str, None, cx));
        cx.notify();
    }

    /// Clears the pending submit snapshot after background persistence succeeds.
    pub fn confirm_submission(&mut self) {
        self.pending_submit = None;
    }

    /// Reopens the modal with the operator's typed draft intact when async persistence fails.
    pub fn restore_failed_submission(&mut self, error: SharedString, cx: &mut Context<Self>) {
        if let Some(snap) = self.pending_submit.take() {
            self.item_id = Some(snap.item_id);
            self.item_name = snap.item_name;
            self.locations = snap.locations;
            self.selected_location_id = snap.location_id;
            self.sync_location_combobox(cx);
            self.batch_code_input
                .update(cx, |i, cx| i.set_value(snap.batch_code, None, cx));
            self.expires_at_input
                .update(cx, |i, cx| i.set_value(snap.expires_at, None, cx));
            self.qty_input
                .update(cx, |i, cx| i.set_value(snap.qty, None, cx));
            self.reason_input
                .update(cx, |i, cx| i.set_value(snap.reason, None, cx));
            self.open = true;
            self.pending_focus = true;
        }
        self.feedback = Some(error);
        cx.notify();
    }

    pub fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(item_id) = self.item_id else {
            return false;
        };
        let Some(location_id) = self.selected_location_id else {
            self.feedback = Some("Selecciona la ubicación de destino del lote.".into());
            cx.notify();
            return false;
        };

        let code_raw = self.batch_code_input.read(cx).value().to_string();
        let exp_raw = self.expires_at_input.read(cx).value().to_string();
        let qty_raw = self.qty_input.read(cx).value().to_string();
        let reason_raw = self.reason_input.read(cx).value().to_string();

        let batch_code = code_raw.trim().to_string();
        let expires_at = exp_raw.trim().to_string();
        if batch_code.is_empty() || !is_valid_iso_calendar_date(&expires_at) {
            self.feedback = Some(
                "Ingresa código de lote no vacío y fecha de caducidad válida (AAAA-MM-DD).".into(),
            );
            cx.notify();
            return false;
        }

        let Ok(qty) = qty_raw.trim().parse::<u32>() else {
            self.feedback = Some("La cantidad del lote debe ser un entero positivo.".into());
            cx.notify();
            return false;
        };
        if qty == 0 {
            self.feedback = Some("La cantidad del lote debe ser mayor que 0.".into());
            cx.notify();
            return false;
        }

        let reason_trimmed = reason_raw.trim();
        let req = BatchIntakeRequest {
            item_id,
            location_id,
            qty,
            batch_code,
            expires_at,
            reason: (!reason_trimmed.is_empty()).then(|| reason_trimmed.to_string()),
        };

        self.pending_submit = Some(BatchIntakeDraftSnapshot {
            item_id,
            item_name: self.item_name.clone(),
            locations: self.locations.clone(),
            location_id: self.selected_location_id,
            batch_code: code_raw,
            expires_at: exp_raw,
            qty: qty_raw,
            reason: reason_raw,
        });

        self.close(cx);

        if let Some(handler) = self.on_submit.clone() {
            handler(req, window, cx);
        }
        true
    }

    fn sync_location_combobox(&mut self, cx: &mut Context<Self>) {
        let options = self
            .locations
            .iter()
            .map(|(id, name)| ComboboxOption::new(id.to_string(), name.clone()))
            .collect();
        let selected = self
            .selected_location_id
            .map(|id| SharedString::from(id.to_string()));
        self.location_combobox.update(cx, |cb, cx| {
            cb.set_options(options, cx);
            cb.set_selected(selected, cx);
        });
    }

    fn focused_field(&self, window: &Window, cx: &App) -> Option<FocusField> {
        if self.batch_code_input.read(cx).is_focused(window) {
            Some(FocusField::BatchCode)
        } else if self.expires_at_input.read(cx).is_focused(window) {
            Some(FocusField::ExpiresAt)
        } else if self.qty_input.read(cx).is_focused(window) {
            Some(FocusField::Qty)
        } else if self.reason_input.read(cx).is_focused(window) {
            Some(FocusField::Reason)
        } else {
            None
        }
    }

    fn focus_handle_for(&self, field: FocusField, cx: &App) -> FocusHandle {
        match field {
            FocusField::BatchCode => self.batch_code_input.focus_handle(cx),
            FocusField::ExpiresAt => self.expires_at_input.focus_handle(cx),
            FocusField::Qty => self.qty_input.focus_handle(cx),
            FocusField::Reason => self.reason_input.focus_handle(cx),
        }
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.open {
            return;
        }
        if event.keystroke.key.eq_ignore_ascii_case("escape") {
            self.close(cx);
            cx.stop_propagation();
            return;
        }
        if event.keystroke.key.eq_ignore_ascii_case("tab") {
            let order = [
                FocusField::BatchCode,
                FocusField::ExpiresAt,
                FocusField::Qty,
                FocusField::Reason,
            ];
            let next_idx = match self
                .focused_field(window, cx)
                .and_then(|f| order.iter().position(|x| *x == f))
            {
                Some(i) if event.keystroke.modifiers.shift => (i + order.len() - 1) % order.len(),
                Some(i) => (i + 1) % order.len(),
                None => 0,
            };
            let fh = self.focus_handle_for(order[next_idx], cx);
            window.focus(&fh, cx);
            cx.stop_propagation();
            return;
        }
        if event.keystroke.key.eq_ignore_ascii_case("enter") {
            match self.focused_field(window, cx) {
                Some(FocusField::BatchCode)
                    if self.expires_at_input.read(cx).value().trim().is_empty() =>
                {
                    let fh = self.focus_handle_for(FocusField::ExpiresAt, cx);
                    window.focus(&fh, cx);
                }
                Some(FocusField::ExpiresAt) => {
                    if self.batch_code_input.read(cx).value().trim().is_empty() {
                        let fh = self.focus_handle_for(FocusField::BatchCode, cx);
                        window.focus(&fh, cx);
                    } else if self.qty_input.read(cx).value().trim().is_empty() {
                        let fh = self.focus_handle_for(FocusField::Qty, cx);
                        window.focus(&fh, cx);
                    } else {
                        self.submit(window, cx);
                    }
                }
                _ => {
                    self.submit(window, cx);
                }
            }
            cx.stop_propagation();
        }
    }
}

impl Focusable for BatchIntakeModal {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.batch_code_input.focus_handle(cx)
    }
}

impl Render for BatchIntakeModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.open {
            return div().into_any_element();
        }
        if self.pending_focus {
            self.pending_focus = false;
            let fh = self.batch_code_input.focus_handle(cx);
            window.focus(&fh, cx);
        }

        let p = active_palette(cx);
        let subtitle = format!(
            "Artículo: «{}» · Orden FEFO automático.",
            self.item_name
        );

        let body = div()
            .flex()
            .flex_col()
            .gap_3()
            .when_some(self.feedback.clone(), |el, msg| {
                el.child(render_feedback_banner(p, None, msg))
            })
            .child(self.location_combobox.clone())
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(180.0))
                            .child(self.batch_code_input.clone()),
                    )
                    .child(
                        div()
                            .w(px(210.0))
                            .child(self.expires_at_input.clone()),
                    )
                    .child(div().w(px(130.0)).child(self.qty_input.clone())),
            )
            .child(self.reason_input.clone())
            .into_any_element();

        let footer = div()
            .flex()
            .items_center()
            .gap_2()
            .child(render_button(
                p,
                "in-place-batch-cancel",
                Some("in-place-batch-cancel".to_string()),
                "Cancelar",
                Some(IconName::X),
                ButtonVariant::Secondary,
                ButtonSize::Md,
                false,
                cx.listener(|this, _, _, cx| {
                    this.close(cx);
                }),
            ))
            .child(render_button(
                p,
                "in-place-batch-submit",
                Some("in-place-batch-submit".to_string()),
                "Ingresar lote",
                Some(IconName::Plus),
                ButtonVariant::Primary,
                ButtonSize::Md,
                false,
                cx.listener(|this, _, window, cx| {
                    this.submit(window, cx);
                }),
            ))
            .into_any_element();

        div()
            .absolute()
            .inset_0()
            .font_family(FONT_UI)
            .on_key_down(cx.listener(Self::handle_key_down))
            .child(render_modal(
                p,
                "in-place-batch-modal",
                Some("in-place-batch-modal".to_string()),
                "Ingresar lote con vencimiento",
                Some(subtitle.into()),
                620.0,
                body,
                footer,
                cx.listener(|this, _, _, cx| {
                    this.close(cx);
                }),
            ))
            .into_any_element()
    }
}

/// Validates an ISO calendar date string (`YYYY-MM-DD`) including leap years.
pub(crate) fn is_valid_iso_calendar_date(raw: &str) -> bool {
    let bytes = raw.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return false;
    }
    let Ok(year) = raw[0..4].parse::<u32>() else {
        return false;
    };
    let Ok(month) = raw[5..7].parse::<u32>() else {
        return false;
    };
    let Ok(day) = raw[8..10].parse::<u32>() else {
        return false;
    };
    let is_leap = (year.is_multiple_of(4) && !year.is_multiple_of(100)) || year.is_multiple_of(400);
    let max_day = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap => 29,
        2 => 28,
        _ => return false,
    };
    year > 0 && (1..=max_day).contains(&day)
}
