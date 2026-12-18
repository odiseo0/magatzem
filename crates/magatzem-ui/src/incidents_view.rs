use std::sync::Arc;

use gpui::prelude::FluentBuilder;
use gpui::{
    App, Context, ElementId, FocusHandle, Focusable, InteractiveElement, IntoElement, KeyDownEvent,
    ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};
use magatzem_core::WorkspacePermissions;
use uuid::Uuid;

use crate::components::{
    ButtonSize, ButtonVariant, StatusTone, render_button, render_empty_state,
    render_feedback_banner, render_filter_chip, render_page_header, render_section_panel,
    render_status_badge, render_table_header, render_table_shell, render_text_field,
};
use crate::fonts::FONT_UI;
use crate::icons::IconName;
use crate::theme::{TYPE_BODY, TYPE_CAPTION, active_palette, tabular_nums};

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

/// Fast Incident capture (<10 s with photo) & open/resolved incident inbox (`Incidencias`).
pub struct IncidentsView {
    focus_handle: FocusHandle,
    data: IncidentsData,
    focus_field: IncidentFocusField,
    draft_kind: IncidentKindVm,
    draft_item_id: Option<Uuid>,
    draft_location_id: Option<Uuid>,
    draft_photo_media_id: Option<Uuid>,
    draft_photo_label: Option<String>,
    draft_notes: String,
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
            focus_field: IncidentFocusField::None,
            draft_kind: IncidentKindVm::Damaged,
            draft_item_id: None,
            draft_location_id: None,
            draft_photo_media_id: None,
            draft_photo_label: None,
            draft_notes: String::new(),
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
        self.draft_notes.clear();
        self.draft_photo_media_id = None;
        self.draft_photo_label = None;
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
        if self.focus_field != IncidentFocusField::Notes {
            return;
        }
        if event.keystroke.key.eq_ignore_ascii_case("escape") {
            self.focus_field = IncidentFocusField::None;
            cx.notify();
            return;
        }
        if event.keystroke.key.eq_ignore_ascii_case("enter") {
            self.submit_incident(window, cx);
            return;
        }
        if event.keystroke.key.eq_ignore_ascii_case("backspace") {
            if self.draft_notes.pop().is_some() {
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
            self.draft_notes.push_str(text);
            cx.notify();
        }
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

        let mut list_table = render_table_shell(p, "incidents-table").child(render_table_header(
            p,
            "ESTADO · TIPO · DETALLE",
            "ACCIONES",
        ));

        if self.data.incidents.is_empty() {
            list_table = list_table.child(render_empty_state(
                p,
                IconName::CheckCircle,
                "Sin incidencias registradas",
                Some("Reporta daños, faltantes o códigos faltantes en menos de 10 s.".into()),
            ));
        } else {
            let total = self.data.incidents.len();
            for (idx, inc) in self.data.incidents.iter().enumerate() {
                let (_icon, status_txt) = inc.status.badge();
                let (st_tone, st_icon) = match inc.status {
                    IncidentStatusVm::Open => (StatusTone::Warning, IconName::Warning),
                    IncidentStatusVm::Resolved => (StatusTone::Ok, IconName::CheckCircle),
                    IncidentStatusVm::Dismissed => (StatusTone::Neutral, IconName::XCircle),
                };
                let inc_id = inc.id;
                let is_open =
                    inc.status == IncidentStatusVm::Open && self.data.permissions.can_use();
                list_table = list_table.child(
                    div()
                        .id(ElementId::Name(format!("inc-row-{inc_id}").into()))
                        .px_3()
                        .py_2p5()
                        .when(idx + 1 < total, |r| {
                            r.border_b_1().border_color(p.border_subtle)
                        })
                        .hover(move |s| s.bg(p.elevated_bg))
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap_2()
                                        .child(render_status_badge(
                                            p, st_tone, st_icon, status_txt,
                                        ))
                                        .child(
                                            div()
                                                .font_family(FONT_UI)
                                                .text_size(px(TYPE_BODY))
                                                .line_height(px(24.0))
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(p.text_primary)
                                                .child(inc.kind.label_es()),
                                        ),
                                )
                                .child(
                                    div()
                                        .max_w(px(520.0))
                                        .font_family(FONT_UI)
                                        .text_size(px(TYPE_CAPTION))
                                        .line_height(px(20.0))
                                        .text_color(p.text_muted)
                                        .child(format!(
                                            "{}{}{}{}",
                                            inc.item_name.as_deref().unwrap_or("Sin artículo"),
                                            inc.location_name
                                                .as_deref()
                                                .map(|l| format!(" · {l}"))
                                                .unwrap_or_default(),
                                            inc.notes
                                                .as_deref()
                                                .map(|n| format!(" — {n}"))
                                                .unwrap_or_default(),
                                            if inc.photo_media_id.is_some() {
                                                " · Foto adjunta"
                                            } else {
                                                ""
                                            }
                                        )),
                                ),
                        )
                        .when(is_open, |el| {
                            el.child(
                                div()
                                    .flex()
                                    .gap_3()
                                    .child(render_button(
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
                                    )),
                            )
                        }),
                );
            }
        }

        let form_body = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(kind_pills)
            .child(render_text_field(
                p,
                "inc-notes-input",
                None,
                "Notas de incidencia",
                &self.draft_notes,
                "Nota breve de la incidencia (clic para escribir)...",
                self.focus_field == IncidentFocusField::Notes,
                None,
                cx.listener(|this, _, window, cx| {
                    this.set_focus_field(IncidentFocusField::Notes, cx);
                    this.focus_handle.focus(window, cx);
                }),
            ))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(render_button(
                        p,
                        "inc-pick-photo",
                        None,
                        match &self.draft_photo_label {
                            Some(lbl) => format!("Foto: {lbl}"),
                            None => "Adjuntar foto".to_string(),
                        },
                        Some(IconName::Camera),
                        ButtonVariant::Secondary,
                        ButtonSize::Md,
                        !self.data.permissions.can_use(),
                        cx.listener(|this, _, window, cx| {
                            this.trigger_pick_photo(window, cx);
                        }),
                    ))
                    .child(render_button(
                        p,
                        "inc-submit",
                        None,
                        "Reportar incidencia",
                        Some(IconName::Warning),
                        ButtonVariant::Primary,
                        ButtonSize::Md,
                        !self.data.permissions.can_use(),
                        cx.listener(|this, _, window, cx| {
                            this.submit_incident(window, cx);
                        }),
                    )),
            )
            .into_any_element();

        div()
            .id("incidents-view")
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
            .font_features(tabular_nums())
            .child(render_page_header(
                p,
                "Incidencias rápidas (<10 s)",
                Some("Registra daños, mermas, faltantes o etiquetas RFID desconocidas con fotografía de evidencia.".into()),
                None,
            ))
            .when_some(self.feedback.clone(), |el, msg| {
                el.child(render_feedback_banner(p, None, msg))
            })
            .child(render_section_panel(
                p,
                "incidents-form-panel",
                None,
                "Nueva incidencia",
                None,
                None,
                form_body,
            ))
            .child(list_table)
    }
}
