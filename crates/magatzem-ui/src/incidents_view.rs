use std::sync::Arc;

use gpui::prelude::FluentBuilder;
use gpui::{
    App, Context, ElementId, FocusHandle, Focusable, InteractiveElement, IntoElement, KeyDownEvent,
    ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};
use magatzem_core::WorkspacePermissions;
use uuid::Uuid;

use crate::components::{
    ButtonSize, ButtonVariant, StatusTone, TableAlign, TableColumn, is_paste_shortcut,
    read_clipboard_sanitized, render_button, render_empty_state, render_empty_state_with_action,
    render_feedback_banner, render_filter_chip, render_inline_text_input, render_kpi_tile,
    render_modal, render_page_header, render_status_badge, render_table_columns_header,
    render_table_scroll_wrap, render_table_shell, render_tech_tag, render_text_field,
    table_min_width_px,
};
use crate::fonts::FONT_UI;
use crate::icons::IconName;
use crate::theme::{TYPE_BODY, TYPE_CAPTION, WarehousePalette, active_palette, tabular_nums};

/// Incident classification aligned with `IncidentType` (`contracts/api-v1/schemas.json`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IncidentKindVm {
    Damaged,
    MissingBarcode,
    UnlistedItem,
    QuantityMismatch,
    Expired,
    UnknownRfidTag,
}

impl IncidentKindVm {
    #[must_use]
    pub const fn label_es(self) -> &'static str {
        match self {
            Self::Damaged => "Dañado",
            Self::MissingBarcode => "Sin código",
            Self::UnlistedItem => "No catalogado",
            Self::QuantityMismatch => "Diferencia cantidad",
            Self::Expired => "Caducado",
            Self::UnknownRfidTag => "RFID desconocido",
        }
    }

    pub const ALL: [Self; 6] = [
        Self::Damaged,
        Self::MissingBarcode,
        Self::UnlistedItem,
        Self::QuantityMismatch,
        Self::Expired,
        Self::UnknownRfidTag,
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IncidentStatusVm {
    Open,
    Resolved,
    Dismissed,
}

impl IncidentStatusVm {
    #[must_use]
    pub const fn badge(self) -> (&'static str, &'static str) {
        match self {
            Self::Open => ("▲", "Abierta"),
            Self::Resolved => ("✓", "Resuelta"),
            Self::Dismissed => ("—", "Descartada"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum IncidentFocusField {
    #[default]
    None,
    ItemFilter,
    Notes,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncidentVm {
    pub id: Uuid,
    pub kind: IncidentKindVm,
    pub item_name: Option<String>,
    pub location_name: Option<String>,
    pub notes: Option<String>,
    pub status: IncidentStatusVm,
    pub photo_media_id: Option<Uuid>,
    pub unknown_epc: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncidentsData {
    pub permissions: WorkspacePermissions,
    pub items: Vec<(Uuid, String)>,
    pub locations: Vec<(Uuid, String)>,
    pub incidents: Vec<IncidentVm>,
}

impl Default for IncidentsData {
    fn default() -> Self {
        Self {
            permissions: WorkspacePermissions::none(),
            items: Vec::new(),
            locations: Vec::new(),
            incidents: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateIncidentRequest {
    pub kind: IncidentKindVm,
    pub item_id: Option<Uuid>,
    pub location_id: Option<Uuid>,
    pub photo_media_id: Option<Uuid>,
    pub notes: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolveIncidentRequest {
    pub incident_id: Uuid,
    pub status: IncidentStatusVm,
    pub notes: Option<String>,
}

pub type CreateIncidentHandler =
    Arc<dyn Fn(CreateIncidentRequest, &mut Window, &mut App) + Send + Sync>;
pub type ResolveIncidentHandler =
    Arc<dyn Fn(ResolveIncidentRequest, &mut Window, &mut App) + Send + Sync>;
pub type PickIncidentPhotoHandler = Arc<dyn Fn(&mut Window, &mut App) + Send + Sync>;

#[derive(Debug, Clone)]
struct IncidentDraftSnapshot {
    kind: IncidentKindVm,
    item_id: Option<Uuid>,
    location_id: Option<Uuid>,
    photo_media_id: Option<Uuid>,
    photo_label: Option<String>,
    notes: String,
    item_filter: String,
}

/// Incident capture modal & open/resolved incident inbox (`Incidencias`).
pub struct IncidentsView {
    focus_handle: FocusHandle,
    data: IncidentsData,
    modal_open: bool,
    status_filter: Option<IncidentStatusVm>,
    focus_field: IncidentFocusField,
    draft_kind: IncidentKindVm,
    draft_item_id: Option<Uuid>,
    draft_location_id: Option<Uuid>,
    draft_photo_media_id: Option<Uuid>,
    draft_photo_label: Option<String>,
    draft_notes: String,
    draft_item_filter: String,
    pending_submit: Option<IncidentDraftSnapshot>,
    feedback: Option<SharedString>,
    on_create: Option<CreateIncidentHandler>,
    on_resolve: Option<ResolveIncidentHandler>,
    on_pick_photo: Option<PickIncidentPhotoHandler>,
}

impl IncidentsView {
    #[must_use]
    pub fn new(data: IncidentsData, cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            data,
            modal_open: false,
            status_filter: None,
            focus_field: IncidentFocusField::None,
            draft_kind: IncidentKindVm::Damaged,
            draft_item_id: None,
            draft_location_id: None,
            draft_photo_media_id: None,
            draft_photo_label: None,
            draft_notes: String::new(),
            draft_item_filter: String::new(),
            pending_submit: None,
            feedback: None,
            on_create: None,
            on_resolve: None,
            on_pick_photo: None,
        }
    }

    #[must_use]
    pub fn with_on_create(mut self, handler: CreateIncidentHandler) -> Self {
        self.on_create = Some(handler);
        self
    }

    #[must_use]
    pub fn with_on_resolve(mut self, handler: ResolveIncidentHandler) -> Self {
        self.on_resolve = Some(handler);
        self
    }

    #[must_use]
    pub fn with_on_pick_photo(mut self, handler: PickIncidentPhotoHandler) -> Self {
        self.on_pick_photo = Some(handler);
        self
    }

    pub fn replace_data(&mut self, data: IncidentsData, cx: &mut Context<Self>) {
        self.data = data;
        cx.notify();
    }

    fn reset_draft(&mut self) {
        self.draft_kind = IncidentKindVm::Damaged;
        self.draft_item_id = None;
        self.draft_location_id = None;
        self.draft_photo_media_id = None;
        self.draft_photo_label = None;
        self.draft_notes.clear();
        self.draft_item_filter.clear();
    }

    pub fn open_create_modal(&mut self, cx: &mut Context<Self>) {
        self.reset_draft();
        self.pending_submit = None;
        self.modal_open = true;
        self.focus_field = IncidentFocusField::Notes;
        self.feedback = None;
        cx.notify();
    }

    pub fn close_modal(&mut self, cx: &mut Context<Self>) {
        self.reset_draft();
        self.modal_open = false;
        self.focus_field = IncidentFocusField::None;
        self.feedback = None;
        cx.notify();
    }

    /// Clears the pending submit snapshot after the background persistence succeeded.
    pub fn confirm_submission(&mut self) {
        self.pending_submit = None;
    }

    /// Reopens the incident modal with its previous draft intact when async persistence fails.
    pub fn restore_failed_submission(&mut self, error: SharedString, cx: &mut Context<Self>) {
        if let Some(snap) = self.pending_submit.take() {
            self.draft_kind = snap.kind;
            self.draft_item_id = snap.item_id;
            self.draft_location_id = snap.location_id;
            self.draft_photo_media_id = snap.photo_media_id;
            self.draft_photo_label = snap.photo_label;
            self.draft_notes = snap.notes;
            self.draft_item_filter = snap.item_filter;
            self.modal_open = true;
            self.focus_field = IncidentFocusField::Notes;
        }
        self.feedback = Some(error);
        cx.notify();
    }

    #[must_use]
    pub const fn is_modal_open(&self) -> bool {
        self.modal_open
    }

    pub fn toggle_status_filter(&mut self, status: IncidentStatusVm, cx: &mut Context<Self>) {
        if self.status_filter == Some(status) {
            self.status_filter = None;
        } else {
            self.status_filter = Some(status);
        }
        cx.notify();
    }

    pub fn set_draft_kind(&mut self, kind: IncidentKindVm, cx: &mut Context<Self>) {
        self.draft_kind = kind;
        cx.notify();
    }

    pub fn set_draft_item(&mut self, item_id: Option<Uuid>, cx: &mut Context<Self>) {
        self.draft_item_id = item_id;
        cx.notify();
    }

    pub fn set_draft_location(&mut self, loc_id: Option<Uuid>, cx: &mut Context<Self>) {
        self.draft_location_id = loc_id;
        cx.notify();
    }

    pub fn set_attached_photo(
        &mut self,
        media_id: Uuid,
        label: String,
        cx: &mut Context<Self>,
    ) {
        self.draft_photo_media_id = Some(media_id);
        self.draft_photo_label = Some(label);
        self.feedback = None;
        cx.notify();
    }

    #[must_use]
    pub fn draft_item_filter(&self) -> &str {
        &self.draft_item_filter
    }

    #[must_use]
    pub fn draft_notes(&self) -> &str {
        &self.draft_notes
    }

    #[must_use]
    pub const fn focus_field(&self) -> IncidentFocusField {
        self.focus_field
    }

    pub fn set_draft_item_filter(&mut self, filter: impl Into<String>, cx: &mut Context<Self>) {
        self.draft_item_filter = filter.into();
        cx.notify();
    }

    pub fn set_focus_field(&mut self, field: IncidentFocusField, cx: &mut Context<Self>) {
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
    pub fn draft_photo_media_id(&self) -> Option<Uuid> {
        self.draft_photo_media_id
    }

    #[must_use]
    pub fn data(&self) -> &IncidentsData {
        &self.data
    }

    pub fn trigger_pick_photo(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.data.permissions.can_use() {
            self.feedback =
                Some("Sin permiso 'inventory_use' para adjuntar fotografía.".into());
            cx.notify();
            return false;
        }
        if let Some(handler) = self.on_pick_photo.clone() {
            handler(window, cx);
            return true;
        }
        false
    }

    pub fn submit_incident(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.data.permissions.can_use() {
            self.feedback = Some("Sin permiso 'inventory_use' para crear incidencias.".into());
            cx.notify();
            return false;
        }
        let notes = self.draft_notes.trim();
        let req = CreateIncidentRequest {
            kind: self.draft_kind,
            item_id: self.draft_item_id,
            location_id: self.draft_location_id,
            photo_media_id: self.draft_photo_media_id,
            notes: (!notes.is_empty()).then(|| notes.to_string()),
        };
        self.pending_submit = Some(IncidentDraftSnapshot {
            kind: self.draft_kind,
            item_id: self.draft_item_id,
            location_id: self.draft_location_id,
            photo_media_id: self.draft_photo_media_id,
            photo_label: self.draft_photo_label.clone(),
            notes: self.draft_notes.clone(),
            item_filter: self.draft_item_filter.clone(),
        });
        self.reset_draft();
        self.modal_open = false;
        self.focus_field = IncidentFocusField::None;
        self.feedback = None;
        cx.notify();

        if let Some(handler) = self.on_create.clone() {
            handler(req, window, cx);
        }
        true
    }

    pub fn trigger_resolve(
        &mut self,
        incident_id: Uuid,
        status: IncidentStatusVm,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.data.permissions.can_use() {
            self.feedback = Some("Sin permiso 'inventory_use' para cerrar incidencias.".into());
            cx.notify();
            return false;
        }
        if !matches!(status, IncidentStatusVm::Resolved | IncidentStatusVm::Dismissed) {
            return false;
        }
        self.feedback = None;
        cx.notify();
        if let Some(handler) = self.on_resolve.clone() {
            handler(
                ResolveIncidentRequest {
                    incident_id,
                    status,
                    notes: None,
                },
                window,
                cx,
            );
        }
        true
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.key.eq_ignore_ascii_case("escape") {
            if self.modal_open {
                self.close_modal(cx);
            } else {
                self.focus_field = IncidentFocusField::None;
                cx.notify();
            }
            return;
        }
        if event.keystroke.key.eq_ignore_ascii_case("tab") && self.modal_open {
            if self.data.items.len() > 8 {
                self.focus_field = match self.focus_field {
                    IncidentFocusField::ItemFilter => IncidentFocusField::Notes,
                    IncidentFocusField::Notes | IncidentFocusField::None => {
                        IncidentFocusField::ItemFilter
                    }
                };
            } else {
                self.focus_field = IncidentFocusField::Notes;
            }
            cx.notify();
            return;
        }
        if event.keystroke.key.eq_ignore_ascii_case("enter")
            && (event.keystroke.modifiers.control || event.keystroke.modifiers.platform)
            && self.modal_open
        {
            self.submit_incident(window, cx);
            return;
        }
        let active_buf = match self.focus_field {
            IncidentFocusField::ItemFilter => Some(&mut self.draft_item_filter),
            IncidentFocusField::Notes => Some(&mut self.draft_notes),
            IncidentFocusField::None => None,
        };
        let Some(buf) = active_buf else {
            return;
        };
        if event.keystroke.key.eq_ignore_ascii_case("backspace") {
            if buf.pop().is_some() {
                cx.notify();
            }
            return;
        }
        if is_paste_shortcut(event) {
            if let Some(pasted) = read_clipboard_sanitized(cx, |_| true) {
                buf.push_str(&pasted);
                cx.notify();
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
        {
            buf.push_str(text);
            cx.notify();
        }
    }

    fn render_create_modal(&self, p: WarehousePalette, cx: &mut Context<Self>) -> impl IntoElement {
        let mut kind_pills = div().flex().flex_wrap().gap_1p5();
        for kind in IncidentKindVm::ALL {
            let active = self.draft_kind == kind;
            kind_pills = kind_pills.child(render_filter_chip(
                p,
                ElementId::Name(format!("inc-kind-{}", kind.label_es()).into()),
                None,
                kind.label_es(),
                active,
                cx.listener(move |this, _, _, cx| {
                    this.set_draft_kind(kind, cx);
                }),
            ));
        }

        let item_needle = self.draft_item_filter.trim().to_lowercase();
        let mut item_pills = div()
            .id("inc-item-pills-scroll")
            .max_h(px(132.0))
            .overflow_y_scroll()
            .flex()
            .flex_wrap()
            .gap_1p5()
            .child(render_filter_chip(
                p,
                "inc-item-none",
                None,
                "Sin artículo",
                self.draft_item_id.is_none(),
                cx.listener(|this, _, _, cx| {
                    this.set_draft_item(None, cx);
                }),
            ));
        for (idx, (item_id, item_name)) in self.data.items.iter().enumerate() {
            let iid = *item_id;
            let selected = self.draft_item_id == Some(iid);
            if !item_needle.is_empty()
                && !selected
                && !item_name.to_lowercase().contains(&item_needle)
            {
                continue;
            }
            item_pills = item_pills.child(render_filter_chip(
                p,
                ElementId::Name(format!("inc-item-{iid}").into()),
                Some(format!("inc-item-idx-{idx}")),
                item_name.clone(),
                selected,
                cx.listener(move |this, _, _, cx| {
                    this.set_draft_item(Some(iid), cx);
                }),
            ));
        }

        let mut loc_pills = div()
            .flex()
            .flex_wrap()
            .gap_1p5()
            .child(render_filter_chip(
                p,
                "inc-loc-none",
                None,
                "Sin ubicación",
                self.draft_location_id.is_none(),
                cx.listener(|this, _, _, cx| {
                    this.set_draft_location(None, cx);
                }),
            ));
        for (loc_id, loc_name) in &self.data.locations {
            let lid = *loc_id;
            loc_pills = loc_pills.child(render_filter_chip(
                p,
                ElementId::Name(format!("inc-loc-{lid}").into()),
                None,
                loc_name.clone(),
                self.draft_location_id == Some(lid),
                cx.listener(move |this, _, _, cx| {
                    this.set_draft_location(Some(lid), cx);
                }),
            ));
        }

        let body = div()
            .flex()
            .flex_col()
            .gap_3()
            .when_some(self.feedback.clone(), |el, msg| {
                el.child(render_feedback_banner(p, None, msg))
            })
            .child(modal_section_label(p, "Tipo de incidencia *"))
            .child(kind_pills)
            .when(!self.data.items.is_empty(), |el| {
                el.child(modal_section_label(p, "Artículo relacionado (opcional)"))
                    .when(self.data.items.len() > 8, |inner| {
                        inner.child(render_inline_text_input(
                            p,
                            "inc-item-filter-input",
                            Some("inc-item-filter-input".to_string()),
                            &self.draft_item_filter,
                            "Filtrar artículo por nombre...",
                            220.0,
                            self.focus_field == IncidentFocusField::ItemFilter,
                            cx.listener(|this, _, window, cx| {
                                this.set_focus_field(IncidentFocusField::ItemFilter, cx);
                                this.focus_handle.focus(window, cx);
                            }),
                        ))
                    })
                    .child(item_pills)
            })
            .when(!self.data.locations.is_empty(), |el| {
                el.child(modal_section_label(p, "Ubicación (opcional)"))
                    .child(loc_pills)
            })
            .child(render_text_field(
                p,
                "inc-notes-input",
                Some("inc-notes-input".to_string()),
                "Notas de incidencia",
                &self.draft_notes,
                "Describe brevemente lo ocurrido...",
                self.focus_field == IncidentFocusField::Notes,
                None,
                cx.listener(|this, _, window, cx| {
                    this.set_focus_field(IncidentFocusField::Notes, cx);
                    this.focus_handle.focus(window, cx);
                }),
            ))
            .child(
                div().flex().items_center().child(render_button(
                    p,
                    "inc-pick-photo",
                    None,
                    match &self.draft_photo_label {
                        Some(lbl) => format!("Foto: {lbl}"),
                        None => "Adjuntar fotografía de evidencia".to_string(),
                    },
                    Some(IconName::Camera),
                    ButtonVariant::Secondary,
                    ButtonSize::Md,
                    !self.data.permissions.can_use(),
                    cx.listener(|this, _, window, cx| {
                        this.trigger_pick_photo(window, cx);
                    }),
                )),
            )
            .into_any_element();

        let footer = div()
            .flex()
            .items_center()
            .gap_2()
            .child(render_button(
                p,
                "inc-modal-cancel",
                None,
                "Cancelar",
                Some(IconName::X),
                ButtonVariant::Secondary,
                ButtonSize::Md,
                false,
                cx.listener(|this, _, _, cx| {
                    this.close_modal(cx);
                }),
            ))
            .child(render_button(
                p,
                "inc-submit",
                Some("inc-submit".to_string()),
                "Reportar incidencia",
                Some(IconName::Warning),
                ButtonVariant::Primary,
                ButtonSize::Md,
                !self.data.permissions.can_use(),
                cx.listener(|this, _, window, cx| {
                    this.submit_incident(window, cx);
                }),
            ))
            .into_any_element();

        render_modal(
            p,
            "incident-create-modal",
            Some("incident-create-modal".to_string()),
            "Nueva incidencia",
            Some("Registra daños, mermas, faltantes o etiquetas RFID desconocidas.".into()),
            640.0,
            body,
            footer,
            cx.listener(|this, _, _, cx| {
                this.close_modal(cx);
            }),
        )
    }
}

impl Focusable for IncidentsView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for IncidentsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = active_palette(cx);
        let can_use = self.data.permissions.can_use();

        let open_count = self
            .data
            .incidents
            .iter()
            .filter(|i| i.status == IncidentStatusVm::Open)
            .count();
        let resolved_count = self
            .data
            .incidents
            .iter()
            .filter(|i| i.status == IncidentStatusVm::Resolved)
            .count();
        let dismissed_count = self
            .data
            .incidents
            .iter()
            .filter(|i| i.status == IncidentStatusVm::Dismissed)
            .count();

        let kpi_strip = div()
            .flex_shrink_0()
            .flex()
            .flex_wrap()
            .gap_3()
            .child(render_kpi_tile(
                p,
                "inc-kpi-open",
                None,
                "ABIERTAS",
                open_count.to_string(),
                Some("Pendientes de revisión".into()),
                IconName::Warning,
                if open_count > 0 {
                    StatusTone::Warning
                } else {
                    StatusTone::Ok
                },
                self.status_filter == Some(IncidentStatusVm::Open),
                Some(Box::new(cx.listener(|this, _, _, cx| {
                    this.toggle_status_filter(IncidentStatusVm::Open, cx);
                }))),
            ))
            .child(render_kpi_tile(
                p,
                "inc-kpi-resolved",
                None,
                "RESUELTAS",
                resolved_count.to_string(),
                Some("Cerradas con acción".into()),
                IconName::CheckCircle,
                StatusTone::Ok,
                self.status_filter == Some(IncidentStatusVm::Resolved),
                Some(Box::new(cx.listener(|this, _, _, cx| {
                    this.toggle_status_filter(IncidentStatusVm::Resolved, cx);
                }))),
            ))
            .child(render_kpi_tile(
                p,
                "inc-kpi-dismissed",
                None,
                "DESCARTADAS",
                dismissed_count.to_string(),
                Some("Cerradas sin impacto".into()),
                IconName::XCircle,
                StatusTone::Neutral,
                self.status_filter == Some(IncidentStatusVm::Dismissed),
                Some(Box::new(cx.listener(|this, _, _, cx| {
                    this.toggle_status_filter(IncidentStatusVm::Dismissed, cx);
                }))),
            ));

        let filtered: Vec<&IncidentVm> = self
            .data
            .incidents
            .iter()
            .filter(|inc| self.status_filter.is_none_or(|st| inc.status == st))
            .collect();

        let inc_cols = [
            TableColumn::fixed("ESTADO", 108.0, TableAlign::Left),
            TableColumn::fixed("TIPO", 136.0, TableAlign::Left),
            TableColumn::fixed("ARTÍCULO", 148.0, TableAlign::Left),
            TableColumn::fixed("UBICACIÓN", 120.0, TableAlign::Left),
            TableColumn::flex("NOTAS / EVIDENCIA", 168.0, TableAlign::Left),
            TableColumn::fixed("ACCIONES", 172.0, TableAlign::Right),
        ];
        let mut rows_wrap = div()
            .flex()
            .flex_col()
            .child(render_table_columns_header(p, &inc_cols));

        if filtered.is_empty() {
            if !self.data.incidents.is_empty() && self.status_filter.is_some() {
                rows_wrap = rows_wrap.child(render_empty_state_with_action(
                    p,
                    IconName::CheckCircle,
                    "Sin incidencias en esta categoría",
                    Some("No hay incidencias que coincidan con el filtro de estado activo.".into()),
                    Some(
                        render_button(
                            p,
                            "inc-clear-status-filter",
                            Some("inc-clear-status-filter".to_string()),
                            "Ver todas",
                            Some(IconName::X),
                            ButtonVariant::Secondary,
                            ButtonSize::Sm,
                            false,
                            cx.listener(|this, _, _, cx| {
                                this.status_filter = None;
                                cx.notify();
                            }),
                        )
                        .into_any_element(),
                    ),
                ));
            } else {
                rows_wrap = rows_wrap.child(render_empty_state(
                    p,
                    IconName::CheckCircle,
                    "Sin incidencias registradas",
                    Some(
                        "Reporta daños, mermas, faltantes o códigos faltantes desde «Reportar incidencia»."
                            .into(),
                    ),
                ));
            }
        } else {
            let total = filtered.len();
            for (idx, inc) in filtered.into_iter().enumerate() {
                let (_icon, status_txt) = inc.status.badge();
                let (st_tone, st_icon) = match inc.status {
                    IncidentStatusVm::Open => (StatusTone::Warning, IconName::Warning),
                    IncidentStatusVm::Resolved => (StatusTone::Ok, IconName::CheckCircle),
                    IncidentStatusVm::Dismissed => (StatusTone::Neutral, IconName::XCircle),
                };
                let inc_id = inc.id;
                let is_open = inc.status == IncidentStatusVm::Open && can_use;
                let notes_text = inc
                    .notes
                    .as_deref()
                    .or(inc.unknown_epc.as_deref())
                    .unwrap_or("Sin notas");

                rows_wrap = rows_wrap.child(
                    div()
                        .id(ElementId::Name(format!("inc-row-{inc_id}").into()))
                        .px_3()
                        .py_2p5()
                        .when(idx + 1 < total, |r| {
                            r.border_b_1().border_color(p.border_subtle)
                        })
                        .hover(move |s| s.bg(p.elevated_bg))
                        .flex()
                        .items_center()
                        .gap_3()
                        // Col 1: ESTADO
                        .child(
                            div()
                                .w(px(108.0))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .child(render_status_badge(p, st_tone, st_icon, status_txt)),
                        )
                        // Col 2: TIPO
                        .child(
                            div()
                                .w(px(136.0))
                                .flex_shrink_0()
                                .truncate()
                                .font_family(FONT_UI)
                                .text_size(px(TYPE_BODY))
                                .line_height(px(24.0))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(p.text_primary)
                                .child(inc.kind.label_es()),
                        )
                        // Col 3: ARTÍCULO
                        .child(
                            div()
                                .w(px(148.0))
                                .flex_shrink_0()
                                .truncate()
                                .font_family(FONT_UI)
                                .text_size(px(TYPE_CAPTION))
                                .line_height(px(20.0))
                                .text_color(p.text_secondary)
                                .child(inc.item_name.as_deref().unwrap_or("Sin artículo").to_string()),
                        )
                        // Col 4: UBICACIÓN
                        .child(
                            div()
                                .w(px(120.0))
                                .flex_shrink_0()
                                .truncate()
                                .font_family(FONT_UI)
                                .text_size(px(TYPE_CAPTION))
                                .line_height(px(20.0))
                                .text_color(p.text_secondary)
                                .child(
                                    inc.location_name
                                        .as_deref()
                                        .unwrap_or("Sin ubicación")
                                        .to_string(),
                                ),
                        )
                        // Col 5: NOTAS / EVIDENCIA
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(168.0))
                                .overflow_hidden()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .font_family(FONT_UI)
                                        .text_size(px(TYPE_CAPTION))
                                        .line_height(px(20.0))
                                        .text_color(p.text_muted)
                                        .child(notes_text.to_string()),
                                )
                                .when(inc.photo_media_id.is_some(), |el| {
                                    el.child(render_tech_tag(p, "Con foto"))
                                }),
                        )
                        // Col 6: ACCIONES
                        .child(
                            div()
                                .w(px(172.0))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_end()
                                .gap_2()
                                .when(is_open, |el| {
                                    el.child(render_button(
                                        p,
                                        ElementId::Name(format!("inc-res-{inc_id}").into()),
                                        None,
                                        "Resolver",
                                        Some(IconName::Check),
                                        ButtonVariant::Ink,
                                        ButtonSize::Sm,
                                        false,
                                        cx.listener(move |this, _, window, cx| {
                                            this.trigger_resolve(
                                                inc_id,
                                                IncidentStatusVm::Resolved,
                                                window,
                                                cx,
                                            );
                                        }),
                                    ))
                                    .child(render_button(
                                        p,
                                        ElementId::Name(format!("inc-dis-{inc_id}").into()),
                                        None,
                                        "Descartar",
                                        None,
                                        ButtonVariant::Secondary,
                                        ButtonSize::Sm,
                                        false,
                                        cx.listener(move |this, _, window, cx| {
                                            this.trigger_resolve(
                                                inc_id,
                                                IncidentStatusVm::Dismissed,
                                                window,
                                                cx,
                                            );
                                        }),
                                    ))
                                }),
                        ),
                );
            }
        }
        let list_table = render_table_shell(p, "incidents-table").child(render_table_scroll_wrap(
            "incidents-table-scroll",
            table_min_width_px(&inc_cols, 0.0),
            rows_wrap.into_any_element(),
        ));

        let header_cta = can_use.then(|| {
            render_button(
                p,
                "btn-new-incident",
                Some("btn-new-incident".to_string()),
                "Reportar incidencia",
                Some(IconName::Plus),
                ButtonVariant::Primary,
                ButtonSize::Md,
                false,
                cx.listener(|this, _, window, cx| {
                    this.open_create_modal(cx);
                    this.focus_handle.focus(window, cx);
                }),
            )
            .into_any_element()
        });

        let modal = self
            .modal_open
            .then(|| self.render_create_modal(p, cx).into_any_element());

        div()
            .id("incidents-view")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_key_down))
            .relative()
            .size_full()
            .bg(p.app_bg)
            .font_family(FONT_UI)
            .font_features(tabular_nums())
            .child(
                div()
                    .id("incidents-view-scroll")
                    .size_full()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .p_5()
                    .child(render_page_header(
                        p,
                        "Incidencias",
                        Some("Registra daños, mermas, faltantes o etiquetas RFID desconocidas con fotografía de evidencia.".into()),
                        header_cta,
                    ))
                    .child(kpi_strip)
                    .when(!self.modal_open, |el| {
                        el.when_some(self.feedback.clone(), |el2, msg| {
                            el2.child(render_feedback_banner(p, None, msg))
                        })
                    })
                    .child(list_table),
            )
            .when_some(modal, |root, modal_el| root.child(modal_el))
    }
}

fn modal_section_label(p: WarehousePalette, text: &'static str) -> impl IntoElement {
    div()
        .font_family(FONT_UI)
        .text_size(px(TYPE_CAPTION))
        .line_height(px(16.0))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(p.text_secondary)
        .child(text)
}
