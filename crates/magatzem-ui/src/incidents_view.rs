use std::sync::Arc;

use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, AppContext, Context, ElementId, Entity, FocusHandle, Focusable,
    InteractiveElement, IntoElement, KeyDownEvent, ParentElement, Render, SharedString,
    StatefulInteractiveElement, Styled, Window, div, px,
};
use magatzem_core::WorkspacePermissions;
use uuid::Uuid;

use crate::components::{
    ButtonSize, ButtonVariant, PageSizeChangeHandler, PaginationState, StatusTone, TableAlign,
    TableColumn, TextInput, TextInputStyle, ToastSink, emit_toast_deferred, infer_toast_tone,
    normalize_feedback_message, render_button, render_copyable_text, render_empty_state,
    render_empty_state_with_action, render_feedback_banner, render_filter_chip, render_kpi_tile,
    render_modal, render_page_header, render_status_badge, render_table_columns_header,
    render_table_pagination, render_table_scroll_wrap, render_table_shell, render_tech_tag,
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

/// Active modal dialog inside [`IncidentsView`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IncidentModal {
    Create,
    Resolve {
        incident_id: Uuid,
        target_status: IncidentStatusVm,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum IncidentFocusField {
    #[default]
    None,
    ItemFilter,
    Notes,
    ResolutionNote,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncidentVm {
    pub id: Uuid,
    pub kind: IncidentKindVm,
    pub item_name: Option<String>,
    pub location_name: Option<String>,
    pub notes: Option<String>,
    pub resolution_note: Option<String>,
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
    pub resolution_note: Option<String>,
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

#[derive(Debug, Clone)]
enum PendingIncidentSubmit {
    Create(IncidentDraftSnapshot),
    Resolve {
        incident_id: Uuid,
        target_status: IncidentStatusVm,
        resolution_note: String,
    },
}

/// Incident capture modal, resolution note modal, and open/resolved incident inbox (`Incidencias`).
pub struct IncidentsView {
    focus_handle: FocusHandle,
    data: IncidentsData,
    active_modal: Option<IncidentModal>,
    status_filter: Option<IncidentStatusVm>,
    pagination: PaginationState,
    page_size: usize,
    focus_field: IncidentFocusField,
    draft_kind: IncidentKindVm,
    draft_item_id: Option<Uuid>,
    draft_location_id: Option<Uuid>,
    draft_photo_media_id: Option<Uuid>,
    draft_photo_label: Option<String>,
    draft_notes: String,
    draft_item_filter: String,
    draft_resolution_note: String,
    item_filter_input: Entity<TextInput>,
    notes_input: Entity<TextInput>,
    resolution_note_input: Entity<TextInput>,
    pending_focus: bool,
    pending_submit: Option<PendingIncidentSubmit>,
    host_renders_modals: bool,
    feedback: Option<SharedString>,
    on_toast: Option<ToastSink>,
    on_create: Option<CreateIncidentHandler>,
    on_resolve: Option<ResolveIncidentHandler>,
    on_pick_photo: Option<PickIncidentPhotoHandler>,
    on_page_size_change: Option<PageSizeChangeHandler>,
}

impl IncidentsView {
    #[must_use]
    pub fn new(data: IncidentsData, cx: &mut Context<Self>) -> Self {
        let weak_filter = cx.weak_entity();
        let item_filter_input = cx.new(|cx| {
            TextInput::new("inc-item-filter-input", "Filtrar artículo por nombre...", cx)
                .with_debug_selector("inc-item-filter-input")
                .with_style(TextInputStyle::Inline { min_width_px: 220.0 })
                .on_change(move |_text, _window, cx| {
                    let weak = weak_filter.clone();
                    cx.defer(move |cx| {
                        let _ = weak.update(cx, |this, cx| {
                            this.draft_item_filter =
                                this.item_filter_input.read(cx).value().to_string();
                            cx.notify();
                        });
                    });
                })
        });

        let weak_notes = cx.weak_entity();
        let notes_input = cx.new(|cx| {
            TextInput::new("inc-notes-input", "Describe brevemente lo ocurrido...", cx)
                .with_debug_selector("inc-notes-input")
                .with_label("Notas de incidencia")
                .on_change(move |_text, _window, cx| {
                    let weak = weak_notes.clone();
                    cx.defer(move |cx| {
                        let _ = weak.update(cx, |this, cx| {
                            this.draft_notes = this.notes_input.read(cx).value().to_string();
                            cx.notify();
                        });
                    });
                })
        });

        let weak_res_note = cx.weak_entity();
        let resolution_note_input = cx.new(|cx| {
            TextInput::new(
                "inc-resolution-note-input",
                "Ej. Merma confirmada, reposición solicitada o falsa alarma...",
                cx,
            )
            .with_debug_selector("inc-resolution-note-input")
            .with_label("Nota de resolución (opcional)")
            .on_change(move |_text, _window, cx| {
                let weak = weak_res_note.clone();
                cx.defer(move |cx| {
                    let _ = weak.update(cx, |this, cx| {
                        this.draft_resolution_note =
                            this.resolution_note_input.read(cx).value().to_string();
                        cx.notify();
                    });
                });
            })
        });

        Self {
            focus_handle: cx.focus_handle(),
            data,
            active_modal: None,
            status_filter: None,
            pagination: PaginationState::default(),
            page_size: PaginationState::default().page_size,
            focus_field: IncidentFocusField::None,
            draft_kind: IncidentKindVm::Damaged,
            draft_item_id: None,
            draft_location_id: None,
            draft_photo_media_id: None,
            draft_photo_label: None,
            draft_notes: String::new(),
            draft_item_filter: String::new(),
            draft_resolution_note: String::new(),
            item_filter_input,
            notes_input,
            resolution_note_input,
            pending_focus: false,
            pending_submit: None,
            host_renders_modals: false,
            feedback: None,
            on_toast: None,
            on_create: None,
            on_resolve: None,
            on_pick_photo: None,
            on_page_size_change: None,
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

    /// Returns `true` when an incident modal is currently open.
    #[must_use]
    pub const fn has_active_modal(&self) -> bool {
        self.active_modal.is_some()
    }

    /// Renders the currently open incident modal for host-level mounting over the sidebar.
    pub fn render_active_modal(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let active_modal = self.active_modal?;
        let p = active_palette(cx);
        let modal_el = match active_modal {
            IncidentModal::Create => self.render_create_modal(p, cx).into_any_element(),
            IncidentModal::Resolve {
                incident_id,
                target_status,
            } => self
                .render_resolve_modal(p, incident_id, target_status, cx)
                .into_any_element(),
        };
        Some(
            div()
                .absolute()
                .inset_0()
                .on_key_down(cx.listener(Self::handle_key_down))
                .child(modal_el)
                .into_any_element(),
        )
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

    #[must_use]
    pub fn with_on_page_size_change(mut self, handler: PageSizeChangeHandler) -> Self {
        self.on_page_size_change = Some(handler);
        self
    }

    pub fn set_page_size(&mut self, page_size: usize, cx: &mut Context<Self>) {
        let size = page_size.max(1);
        self.page_size = size;
        self.pagination.set_page_size(size);
        cx.notify();
    }

    pub fn replace_data(&mut self, data: IncidentsData, cx: &mut Context<Self>) {
        self.data = data;
        cx.notify();
    }

    fn reset_draft(&mut self, cx: &mut Context<Self>) {
        self.draft_kind = IncidentKindVm::Damaged;
        self.draft_item_id = None;
        self.draft_location_id = None;
        self.draft_photo_media_id = None;
        self.draft_photo_label = None;
        self.draft_notes.clear();
        self.draft_item_filter.clear();
        self.item_filter_input
            .update(cx, |i, cx| i.set_value("", None, cx));
        self.notes_input
            .update(cx, |i, cx| i.set_value("", None, cx));
    }

    pub fn open_create_modal(&mut self, cx: &mut Context<Self>) {
        self.reset_draft(cx);
        self.pending_submit = None;
        self.active_modal = Some(IncidentModal::Create);
        self.focus_field = IncidentFocusField::Notes;
        self.pending_focus = true;
        self.feedback = None;
        cx.notify();
    }

    pub fn open_resolve_modal(
        &mut self,
        incident_id: Uuid,
        target_status: IncidentStatusVm,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.data.permissions.can_manage() {
            self.set_feedback(
                Some("Sin permiso 'inventory_manage' para cerrar incidencias.".into()),
                cx,
            );
            return false;
        }
        if !matches!(
            target_status,
            IncidentStatusVm::Resolved | IncidentStatusVm::Dismissed
        ) {
            return false;
        }
        self.draft_resolution_note.clear();
        self.resolution_note_input
            .update(cx, |i, cx| i.set_value("", None, cx));
        self.pending_submit = None;
        self.active_modal = Some(IncidentModal::Resolve {
            incident_id,
            target_status,
        });
        self.focus_field = IncidentFocusField::ResolutionNote;
        self.pending_focus = true;
        self.feedback = None;
        cx.notify();
        true
    }

    pub fn set_draft_resolution_note(&mut self, note: impl Into<String>, cx: &mut Context<Self>) {
        let val = note.into();
        self.draft_resolution_note = val.clone();
        self.resolution_note_input
            .update(cx, |i, cx| i.set_value(val, None, cx));
        cx.notify();
    }

    #[must_use]
    pub fn draft_resolution_note(&self) -> &str {
        &self.draft_resolution_note
    }

    pub fn close_modal(&mut self, cx: &mut Context<Self>) {
        self.reset_draft(cx);
        self.draft_resolution_note.clear();
        self.resolution_note_input
            .update(cx, |i, cx| i.set_value("", None, cx));
        self.active_modal = None;
        self.focus_field = IncidentFocusField::None;
        self.pending_focus = true;
        self.feedback = None;
        cx.notify();
    }

    /// Clears the pending submit snapshot after the background persistence succeeded.
    pub fn confirm_submission(&mut self) {
        self.pending_submit = None;
    }

    /// Reopens the incident modal with its previous draft intact when async persistence fails.
    pub fn restore_failed_submission(&mut self, error: SharedString, cx: &mut Context<Self>) {
        if let Some(pending) = self.pending_submit.take() {
            match pending {
                PendingIncidentSubmit::Create(snap) => {
                    self.draft_kind = snap.kind;
                    self.draft_item_id = snap.item_id;
                    self.draft_location_id = snap.location_id;
                    self.draft_photo_media_id = snap.photo_media_id;
                    self.draft_photo_label = snap.photo_label;
                    self.draft_notes = snap.notes.clone();
                    self.draft_item_filter = snap.item_filter.clone();
                    self.notes_input
                        .update(cx, |i, cx| i.set_value(snap.notes, None, cx));
                    self.item_filter_input
                        .update(cx, |i, cx| i.set_value(snap.item_filter, None, cx));
                    self.active_modal = Some(IncidentModal::Create);
                    self.focus_field = IncidentFocusField::Notes;
                    self.pending_focus = true;
                }
                PendingIncidentSubmit::Resolve {
                    incident_id,
                    target_status,
                    resolution_note,
                } => {
                    self.draft_resolution_note = resolution_note.clone();
                    self.resolution_note_input
                        .update(cx, |i, cx| i.set_value(resolution_note, None, cx));
                    self.active_modal = Some(IncidentModal::Resolve {
                        incident_id,
                        target_status,
                    });
                    self.focus_field = IncidentFocusField::ResolutionNote;
                    self.pending_focus = true;
                }
            }
        }
        self.set_feedback(Some(error), cx);
    }

    #[must_use]
    pub const fn is_modal_open(&self) -> bool {
        self.active_modal.is_some()
    }

    #[must_use]
    pub const fn active_modal(&self) -> Option<IncidentModal> {
        self.active_modal
    }

    pub fn toggle_status_filter(&mut self, status: IncidentStatusVm, cx: &mut Context<Self>) {
        if self.status_filter == Some(status) {
            self.status_filter = None;
        } else {
            self.status_filter = Some(status);
        }
        self.pagination.page = 1;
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
        let f = filter.into();
        self.draft_item_filter = f.clone();
        self.item_filter_input
            .update(cx, |i, cx| i.set_value(f, None, cx));
        cx.notify();
    }

    pub fn set_focus_field(&mut self, field: IncidentFocusField, cx: &mut Context<Self>) {
        self.focus_field = field;
        self.pending_focus = true;
        cx.notify();
    }

    pub fn set_feedback(&mut self, message: Option<SharedString>, cx: &mut Context<Self>) {
        let normalized = normalize_feedback_message(message);
        self.feedback = normalized.clone();
        if self.active_modal.is_none()
            && let Some(msg) = normalized
        {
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
    pub fn draft_photo_media_id(&self) -> Option<Uuid> {
        self.draft_photo_media_id
    }

    #[must_use]
    pub fn data(&self) -> &IncidentsData {
        &self.data
    }

    pub fn trigger_pick_photo(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.data.permissions.can_use() {
            self.set_feedback(
                Some("Sin permiso 'inventory_use' para adjuntar fotografía.".into()),
                cx,
            );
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
            self.set_feedback(
                Some("Sin permiso 'inventory_use' para crear incidencias.".into()),
                cx,
            );
            return false;
        }
        let notes_raw = self.notes_input.read(cx).value().to_string();
        let item_filter_raw = self.item_filter_input.read(cx).value().to_string();
        self.draft_notes = notes_raw.clone();
        self.draft_item_filter = item_filter_raw.clone();
        let notes = notes_raw.trim();
        let req = CreateIncidentRequest {
            kind: self.draft_kind,
            item_id: self.draft_item_id,
            location_id: self.draft_location_id,
            photo_media_id: self.draft_photo_media_id,
            notes: (!notes.is_empty()).then(|| notes.to_string()),
        };
        self.pending_submit = Some(PendingIncidentSubmit::Create(IncidentDraftSnapshot {
            kind: self.draft_kind,
            item_id: self.draft_item_id,
            location_id: self.draft_location_id,
            photo_media_id: self.draft_photo_media_id,
            photo_label: self.draft_photo_label.clone(),
            notes: notes_raw,
            item_filter: item_filter_raw,
        }));
        self.reset_draft(cx);
        self.active_modal = None;
        self.focus_field = IncidentFocusField::None;
        self.pending_focus = true;
        self.feedback = None;
        cx.notify();

        if let Some(handler) = self.on_create.clone() {
            handler(req, window, cx);
        }
        true
    }

    pub fn submit_resolve(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(IncidentModal::Resolve {
            incident_id,
            target_status,
        }) = self.active_modal
        else {
            if !self.data.permissions.can_manage() {
                self.set_feedback(
                    Some("Sin permiso 'inventory_manage' para cerrar incidencias.".into()),
                    cx,
                );
            }
            return false;
        };
        let raw_note = self.resolution_note_input.read(cx).value().to_string();
        self.dispatch_resolve(incident_id, target_status, raw_note, window, cx)
    }

    pub fn trigger_resolve(
        &mut self,
        incident_id: Uuid,
        status: IncidentStatusVm,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let raw_note = if self.active_modal
            == Some(IncidentModal::Resolve {
                incident_id,
                target_status: status,
            })
        {
            self.resolution_note_input.read(cx).value().to_string()
        } else {
            String::new()
        };
        self.dispatch_resolve(incident_id, status, raw_note, window, cx)
    }

    fn dispatch_resolve(
        &mut self,
        incident_id: Uuid,
        target_status: IncidentStatusVm,
        raw_note: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.data.permissions.can_manage() {
            self.set_feedback(
                Some("Sin permiso 'inventory_manage' para cerrar incidencias.".into()),
                cx,
            );
            return false;
        }
        if !matches!(
            target_status,
            IncidentStatusVm::Resolved | IncidentStatusVm::Dismissed
        ) {
            return false;
        }
        let trimmed = raw_note.trim();
        if trimmed.chars().count() > 2000 {
            self.set_feedback(
                Some("La nota de resolución no puede superar 2000 caracteres.".into()),
                cx,
            );
            return false;
        }
        let resolution_note = (!trimmed.is_empty()).then(|| trimmed.to_string());
        self.pending_submit = Some(PendingIncidentSubmit::Resolve {
            incident_id,
            target_status,
            resolution_note: raw_note,
        });
        self.draft_resolution_note.clear();
        self.resolution_note_input
            .update(cx, |i, cx| i.set_value("", None, cx));
        self.active_modal = None;
        self.focus_field = IncidentFocusField::None;
        self.pending_focus = true;
        self.feedback = None;
        cx.notify();
        if let Some(handler) = self.on_resolve.clone() {
            handler(
                ResolveIncidentRequest {
                    incident_id,
                    status: target_status,
                    resolution_note,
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
            if self.active_modal.is_some() {
                self.close_modal(cx);
            } else {
                self.focus_field = IncidentFocusField::None;
                self.pending_focus = true;
                cx.notify();
            }
            cx.stop_propagation();
            return;
        }
        if event.keystroke.key.eq_ignore_ascii_case("tab")
            && self.active_modal == Some(IncidentModal::Create)
        {
            if self.data.items.len() > 8 {
                let current = if self.item_filter_input.read(cx).is_focused(window) {
                    IncidentFocusField::ItemFilter
                } else if self.notes_input.read(cx).is_focused(window) {
                    IncidentFocusField::Notes
                } else {
                    self.focus_field
                };
                self.focus_field = match current {
                    IncidentFocusField::ItemFilter => IncidentFocusField::Notes,
                    IncidentFocusField::Notes
                    | IncidentFocusField::ResolutionNote
                    | IncidentFocusField::None => IncidentFocusField::ItemFilter,
                };
            } else {
                self.focus_field = IncidentFocusField::Notes;
            }
            let fh = match self.focus_field {
                IncidentFocusField::ItemFilter => self.item_filter_input.focus_handle(cx),
                IncidentFocusField::ResolutionNote => self.resolution_note_input.focus_handle(cx),
                IncidentFocusField::Notes | IncidentFocusField::None => {
                    self.notes_input.focus_handle(cx)
                }
            };
            window.focus(&fh, cx);
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if event.keystroke.key.eq_ignore_ascii_case("enter")
            && (event.keystroke.modifiers.control || event.keystroke.modifiers.platform)
            && let Some(modal) = self.active_modal
        {
            match modal {
                IncidentModal::Create => {
                    self.submit_incident(window, cx);
                }
                IncidentModal::Resolve { .. } => {
                    self.submit_resolve(window, cx);
                }
            }
            cx.stop_propagation();
        }
    }

    fn render_resolve_modal(
        &self,
        p: WarehousePalette,
        incident_id: Uuid,
        target_status: IncidentStatusVm,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_dismiss = target_status == IncidentStatusVm::Dismissed;
        let title = if is_dismiss {
            "Descartar incidencia"
        } else {
            "Resolver incidencia"
        };
        let subtitle = if is_dismiss {
            "Indica opcionalmente el motivo del descarte. La nota original se conservará intacta."
        } else {
            "Indica opcionalmente cómo se resolvió. La nota original se conservará intacta."
        };
        let confirm_label = if is_dismiss {
            "Confirmar descarte"
        } else {
            "Confirmar resolución"
        };
        let confirm_variant = if is_dismiss {
            ButtonVariant::Danger
        } else {
            ButtonVariant::Primary
        };
        let incident = self.data.incidents.iter().find(|i| i.id == incident_id);

        let original_summary = incident.map(|inc| {
            let mut parts = vec![inc.kind.label_es().to_string()];
            if let Some(ref item_name) = inc.item_name {
                parts.push(item_name.clone());
            }
            if let Some(ref loc_name) = inc.location_name {
                parts.push(loc_name.clone());
            }
            let heading = parts.join(" · ");
            let original_note = inc
                .notes
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("Sin nota original registrada.");
            (heading, original_note.to_string())
        });

        let body = div()
            .flex()
            .flex_col()
            .gap_3()
            .when_some(self.feedback.clone(), |el, msg| {
                el.child(render_feedback_banner(p, None, msg))
            })
            .when_some(original_summary, |el, (heading, original_note)| {
                el.child(
                    div()
                        .p_3()
                        .rounded_sm()
                        .border_1()
                        .border_color(p.border_subtle)
                        .bg(p.elevated_bg)
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .font_family(FONT_UI)
                                .text_size(px(TYPE_CAPTION))
                                .line_height(px(16.0))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(p.text_muted)
                                .child("NOTA ORIGINAL (SE CONSERVA)"),
                        )
                        .child(
                            div()
                                .font_family(FONT_UI)
                                .text_size(px(TYPE_CAPTION))
                                .line_height(px(16.0))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(p.text_secondary)
                                .child(heading),
                        )
                        .child(
                            div()
                                .font_family(FONT_UI)
                                .text_size(px(TYPE_BODY))
                                .line_height(px(22.0))
                                .text_color(p.text_primary)
                                .child(original_note),
                        ),
                )
            })
            .child(self.resolution_note_input.clone())
            .into_any_element();

        let footer = div()
            .flex()
            .items_center()
            .gap_2()
            .child(render_button(
                p,
                "inc-resolve-cancel",
                Some("inc-resolve-cancel".to_string()),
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
                "inc-resolve-submit",
                Some("inc-resolve-submit".to_string()),
                confirm_label,
                Some(if is_dismiss {
                    IconName::XCircle
                } else {
                    IconName::Check
                }),
                confirm_variant,
                ButtonSize::Md,
                !self.data.permissions.can_manage(),
                cx.listener(|this, _, window, cx| {
                    this.submit_resolve(window, cx);
                }),
            ))
            .into_any_element();

        render_modal(
            p,
            "incident-resolve-modal",
            Some("incident-resolve-modal".to_string()),
            title,
            Some(subtitle.into()),
            560.0,
            body,
            footer,
            cx.listener(|this, _, _, cx| {
                this.close_modal(cx);
            }),
        )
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
                        inner.child(self.item_filter_input.clone())
                    })
                    .child(item_pills)
            })
            .when(!self.data.locations.is_empty(), |el| {
                el.child(modal_section_label(p, "Ubicación (opcional)"))
                    .child(loc_pills)
            })
            .child(self.notes_input.clone())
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.pending_focus {
            self.pending_focus = false;
            let fh = match self.active_modal {
                Some(IncidentModal::Create) => match self.focus_field {
                    IncidentFocusField::ItemFilter if self.data.items.len() > 8 => {
                        self.item_filter_input.focus_handle(cx)
                    }
                    IncidentFocusField::Notes
                    | IncidentFocusField::ItemFilter
                    | IncidentFocusField::ResolutionNote => self.notes_input.focus_handle(cx),
                    IncidentFocusField::None => self.focus_handle.clone(),
                },
                Some(IncidentModal::Resolve { .. }) => self.resolution_note_input.focus_handle(cx),
                None => self.focus_handle.clone(),
            };
            window.focus(&fh, cx);
        }
        let p = active_palette(cx);
        let can_use = self.data.permissions.can_use();
        let can_manage = self.data.permissions.can_manage();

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
            TableColumn::fixed("ACCIONES", 220.0, TableAlign::Right),
        ];
        let mut rows_wrap = div()
            .flex()
            .flex_col()
            .child(render_table_columns_header(p, &inc_cols));

        let total = filtered.len();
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
                                this.pagination.page = 1;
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
            let range = self.pagination.slice_range(total);
            let slice_len = range.len();
            for (local_idx, inc) in filtered[range].iter().copied().enumerate() {
                let (_icon, status_txt) = inc.status.badge();
                let (st_tone, st_icon) = match inc.status {
                    IncidentStatusVm::Open => (StatusTone::Warning, IconName::Warning),
                    IncidentStatusVm::Resolved => (StatusTone::Ok, IconName::CheckCircle),
                    IncidentStatusVm::Dismissed => (StatusTone::Neutral, IconName::XCircle),
                };
                let inc_id = inc.id;
                let is_open = inc.status == IncidentStatusVm::Open && can_manage;
                let resolution_note = inc
                    .resolution_note
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .map(ToString::to_string);
                let copyable = inc
                    .notes
                    .as_deref()
                    .filter(|n| !n.trim().is_empty())
                    .map(|n| (n, "Nota copiada al portapapeles."))
                    .or_else(|| {
                        inc.unknown_epc
                            .as_deref()
                            .filter(|e| !e.trim().is_empty())
                            .map(|e| (e, "EPC copiado al portapapeles."))
                    });

                rows_wrap = rows_wrap.child(
                    div()
                        .id(ElementId::Name(format!("inc-row-{inc_id}").into()))
                        .px_3()
                        .py_2p5()
                        .when(local_idx + 1 < slice_len, |r| {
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
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .child(if let Some((text, toast_msg)) = copyable {
                                            render_copyable_text(
                                                p,
                                                ElementId::Name(format!("inc-notes-{inc_id}").into()),
                                                text.to_string(),
                                                cx.listener(move |this, _, _, cx| {
                                                    this.set_feedback(Some(toast_msg.into()), cx);
                                                }),
                                            )
                                            .flex_1()
                                            .into_any_element()
                                        } else {
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .font_family(FONT_UI)
                                                .text_size(px(TYPE_CAPTION))
                                                .line_height(px(20.0))
                                                .text_color(p.text_muted)
                                                .child("Sin notas")
                                                .into_any_element()
                                        })
                                        .when(inc.photo_media_id.is_some(), |el| {
                                            el.child(render_tech_tag(p, "Con foto"))
                                        }),
                                )
                                .when_some(resolution_note, |col, res_note| {
                                    col.child(
                                        div()
                                            .truncate()
                                            .font_family(FONT_UI)
                                            .text_size(px(TYPE_CAPTION))
                                            .line_height(px(16.0))
                                            .text_color(p.text_secondary)
                                            .child(format!("Cierre: {res_note}")),
                                    )
                                }),
                        )
                        // Col 6: ACCIONES
                        .child(
                            div()
                                .w(px(220.0))
                                .flex_shrink_0()
                                .overflow_hidden()
                                .flex()
                                .items_center()
                                .justify_end()
                                .gap_2()
                                .when(is_open, |el| {
                                    el.child(render_button(
                                        p,
                                        ElementId::Name(format!("inc-res-{inc_id}").into()),
                                        Some(format!("inc-res-{inc_id}")),
                                        "Resolver",
                                        Some(IconName::Check),
                                        ButtonVariant::Ink,
                                        ButtonSize::Sm,
                                        false,
                                        cx.listener(move |this, _, _, cx| {
                                            this.open_resolve_modal(
                                                inc_id,
                                                IncidentStatusVm::Resolved,
                                                cx,
                                            );
                                        }),
                                    ))
                                    .child(render_button(
                                        p,
                                        ElementId::Name(format!("inc-dis-{inc_id}").into()),
                                        Some(format!("inc-dis-{inc_id}")),
                                        "Descartar",
                                        None,
                                        ButtonVariant::Secondary,
                                        ButtonSize::Sm,
                                        false,
                                        cx.listener(move |this, _, _, cx| {
                                            this.open_resolve_modal(
                                                inc_id,
                                                IncidentStatusVm::Dismissed,
                                                cx,
                                            );
                                        }),
                                    ))
                                }),
                        ),
                );
            }
        }
        let on_size = self.on_page_size_change.clone();
        let list_table = render_table_shell(p, "incidents-table")
            .child(render_table_scroll_wrap(
                "incidents-table-scroll",
                table_min_width_px(&inc_cols, 0.0),
                rows_wrap.into_any_element(),
            ))
            .child(render_table_pagination(
                p,
                "incidents-pagination",
                self.pagination,
                total,
                cx.listener(move |this, page, _, cx| {
                    this.pagination.set_page(*page, total);
                    cx.notify();
                }),
                cx.listener(move |this, size, window, cx| {
                    this.set_page_size(*size, cx);
                    if let Some(cb) = &on_size {
                        cb(*size, window, cx);
                    }
                }),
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

        let modal = if self.host_renders_modals {
            None
        } else {
            match self.active_modal {
                Some(IncidentModal::Create) => {
                    Some(self.render_create_modal(p, cx).into_any_element())
                }
                Some(IncidentModal::Resolve {
                    incident_id,
                    target_status,
                }) => Some(
                    self.render_resolve_modal(p, incident_id, target_status, cx)
                        .into_any_element(),
                ),
                None => None,
            }
        };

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
                    .when(self.active_modal.is_none() && self.on_toast.is_none(), |el| {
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
