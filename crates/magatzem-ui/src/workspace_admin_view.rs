use std::fmt;
use std::sync::Arc;

use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, AppContext, ClipboardItem, Context, ElementId, Entity, FocusHandle,
    Focusable, InteractiveElement, IntoElement, KeyDownEvent, ParentElement, Render, SharedString,
    StatefulInteractiveElement, Styled, Window, div, px,
};
use magatzem_core::{
    PermissionGrant, RfidTagStatus, RfidTagType, RfidTargetType, WorkspacePermissions,
    WorkspaceRole,
};
use uuid::Uuid;

use crate::components::{
    BannerTone, ButtonSize, ButtonVariant, PageSizeChangeHandler, PaginationState, StatusTone,
    TableAlign, TableColumn, TextInput, ToastSink, ToastTone, emit_toast_deferred, infer_toast_tone,
    normalize_feedback_message, render_banner, render_button, render_copyable_text,
    render_empty_state, render_feedback_banner, render_filter_chip, render_modal,
    render_page_header, render_section_panel, render_segmented_tab, render_status_badge,
    render_table_columns_header, render_table_pagination, render_table_scroll_wrap,
    render_table_shell, render_tech_tag, table_min_width_px,
};
use crate::fonts::FONT_UI;
use crate::icons::IconName;
use crate::theme::{TYPE_BODY, TYPE_CAPTION, WarehousePalette, active_palette, tabular_nums};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AdminTab {
    #[default]
    Members,
    Tokens,
    RfidTags,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AdminFocusField {
    #[default]
    None,
    TokenName,
    RfidEpc,
    RfidTid,
    RfidLookupEpc,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceMemberVm {
    pub id: Uuid,
    pub user_id: Uuid,
    pub email: String,
    pub full_name: String,
    pub role: WorkspaceRole,
    pub permissions: WorkspacePermissions,
    pub status: String,
    pub version: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntegrationTokenVm {
    pub id: Uuid,
    pub name: String,
    pub token_prefix: String,
    pub scopes: Vec<String>,
    pub status: String,
    pub expires_at: Option<String>,
    pub last_used_at: Option<String>,
}

/// Newly minted integration token revealed once in memory (secret redacted in `Debug`).
#[derive(Clone, PartialEq, Eq)]
pub struct CreatedIntegrationTokenVm {
    pub id: Uuid,
    pub name: String,
    pub token_prefix: String,
    pub scopes: Vec<String>,
    pub token: String,
}

impl fmt::Debug for CreatedIntegrationTokenVm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CreatedIntegrationTokenVm")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("token_prefix", &self.token_prefix)
            .field("scopes", &self.scopes)
            .field("token", &"[REDACTED]")
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RfidTagVm {
    pub id: Uuid,
    pub epc: String,
    pub tid: Option<String>,
    pub tag_type: RfidTagType,
    pub target_type: RfidTargetType,
    pub item_id: Option<Uuid>,
    pub location_id: Option<Uuid>,
    pub batch_id: Option<Uuid>,
    pub item_uom_id: Option<Uuid>,
    pub status: RfidTagStatus,
    pub version: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UpdateMemberPermsRequest {
    pub user_id: Uuid,
    pub permissions: WorkspacePermissions,
    pub expected_version: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateTokenRequest {
    pub name: String,
    pub scopes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveRfidTagRequest {
    pub tag_id: Option<Uuid>,
    pub expected_version: Option<i64>,
    pub epc: String,
    pub tid: Option<String>,
    pub tag_type: RfidTagType,
    pub target_type: RfidTargetType,
    pub item_id: Option<Uuid>,
    pub location_id: Option<Uuid>,
    pub batch_id: Option<Uuid>,
    pub status: RfidTagStatus,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceAdminData {
    pub role: WorkspaceRole,
    pub permissions: WorkspacePermissions,
    pub is_online: bool,
    pub members: Vec<WorkspaceMemberVm>,
    pub tokens: Vec<IntegrationTokenVm>,
    pub rfid_tags: Vec<RfidTagVm>,
    pub items: Vec<(Uuid, String)>,
    pub locations: Vec<(Uuid, String)>,
    pub batches: Vec<(Uuid, String)>,
    pub online_epc_result: Option<Result<RfidTagVm, String>>,
    pub online_error: Option<String>,
}

impl Default for WorkspaceAdminData {
    fn default() -> Self {
        Self {
            role: WorkspaceRole::Member,
            permissions: WorkspacePermissions::none(),
            is_online: false,
            members: Vec::new(),
            tokens: Vec::new(),
            rfid_tags: Vec::new(),
            items: Vec::new(),
            locations: Vec::new(),
            batches: Vec::new(),
            online_epc_result: None,
            online_error: None,
        }
    }
}

pub type LoadAdminOnlineHandler = Arc<dyn Fn(&mut Window, &mut App) + Send + Sync>;
pub type UpdateMemberPermsHandler =
    Arc<dyn Fn(UpdateMemberPermsRequest, &mut Window, &mut App) + Send + Sync>;
pub type CreateTokenHandler = Arc<dyn Fn(CreateTokenRequest, &mut Window, &mut App) + Send + Sync>;
pub type RevokeTokenHandler = Arc<dyn Fn(Uuid, &mut Window, &mut App) + Send + Sync>;
pub type SaveRfidTagHandler = Arc<dyn Fn(SaveRfidTagRequest, &mut Window, &mut App) + Send + Sync>;
pub type LookupRfidEpcHandler = Arc<dyn Fn(String, &mut Window, &mut App) + Send + Sync>;

/// Administration view: strictly Owner-only online RBAC + Tokens, plus offline RFID CRUD + online EPC lookup.
pub struct WorkspaceAdminView {
    focus_handle: FocusHandle,
    data: WorkspaceAdminData,
    active_tab: AdminTab,
    focused_field: AdminFocusField,
    host_renders_modals: bool,
    active_member_menu_user_id: Option<Uuid>,
    members_pagination: PaginationState,
    tokens_pagination: PaginationState,
    rfid_pagination: PaginationState,
    page_size: usize,
    feedback: Option<SharedString>,
    token_name_text: String,
    token_name_input: Entity<TextInput>,
    token_scopes: Vec<String>,
    created_token: Option<CreatedIntegrationTokenVm>,
    editing_tag_id: Option<Uuid>,
    editing_tag_version: Option<i64>,
    rfid_epc_text: String,
    rfid_epc_input: Entity<TextInput>,
    rfid_tid_text: String,
    rfid_tag_type: RfidTagType,
    rfid_target_type: RfidTargetType,
    rfid_item_idx: usize,
    rfid_location_idx: usize,
    rfid_status: RfidTagStatus,
    rfid_lookup_text: String,
    rfid_lookup_input: Entity<TextInput>,
    pending_focus: bool,
    on_load_members: Option<LoadAdminOnlineHandler>,
    on_toast: Option<ToastSink>,
    on_update_member_perms: Option<UpdateMemberPermsHandler>,
    on_load_tokens: Option<LoadAdminOnlineHandler>,
    on_create_token: Option<CreateTokenHandler>,
    on_revoke_token: Option<RevokeTokenHandler>,
    on_save_rfid_tag: Option<SaveRfidTagHandler>,
    on_lookup_epc: Option<LookupRfidEpcHandler>,
    on_page_size_change: Option<PageSizeChangeHandler>,
}

impl WorkspaceAdminView {
    pub fn new(data: WorkspaceAdminData, cx: &mut Context<Self>) -> Self {
        let weak_tok = cx.weak_entity();
        let token_name_input = cx.new(|cx| {
            TextInput::new("admin-token-name-input", "Ej. Arco UHF Muelle", cx)
                .with_debug_selector("admin-token-name-input")
                .with_label("Nombre del token")
                .on_change(move |_text, _window, cx| {
                    let weak = weak_tok.clone();
                    cx.defer(move |cx| {
                        let _ = weak.update(cx, |this, cx| {
                            this.token_name_text =
                                this.token_name_input.read(cx).value().to_string();
                            cx.notify();
                        });
                    });
                })
        });

        let weak_epc = cx.weak_entity();
        let rfid_epc_input = cx.new(|cx| {
            TextInput::new("admin-rfid-epc-input", "EPC (ej. E280117000000201)", cx)
                .with_debug_selector("admin-rfid-epc-input")
                .with_label("Código EPC")
                .on_change(move |_text, _window, cx| {
                    let weak = weak_epc.clone();
                    cx.defer(move |cx| {
                        let _ = weak.update(cx, |this, cx| {
                            this.rfid_epc_text =
                                this.rfid_epc_input.read(cx).value().to_string();
                            cx.notify();
                        });
                    });
                })
        });

        let weak_lookup = cx.weak_entity();
        let weak_lookup_submit = cx.weak_entity();
        let rfid_lookup_input = cx.new(|cx| {
            TextInput::new("admin-epc-lookup-input", "Ej. E280117000000201", cx)
                .with_debug_selector("admin-epc-lookup-input")
                .with_label("Consultar EPC en servidor")
                .on_change(move |_text, _window, cx| {
                    let weak = weak_lookup.clone();
                    cx.defer(move |cx| {
                        let _ = weak.update(cx, |this, cx| {
                            this.rfid_lookup_text =
                                this.rfid_lookup_input.read(cx).value().to_string();
                            cx.notify();
                        });
                    });
                })
                .on_submit(move |_text, window, cx| {
                    let weak = weak_lookup_submit.clone();
                    window.defer(cx, move |window, cx| {
                        let _ = weak.update(cx, |this, cx| {
                            this.trigger_lookup_epc(None, window, cx);
                        });
                    });
                })
        });

        Self {
            focus_handle: cx.focus_handle(),
            data,
            active_tab: AdminTab::Members,
            focused_field: AdminFocusField::None,
            host_renders_modals: false,
            active_member_menu_user_id: None,
            members_pagination: PaginationState::default(),
            tokens_pagination: PaginationState::default(),
            rfid_pagination: PaginationState::default(),
            page_size: PaginationState::default().page_size,
            feedback: None,
            token_name_text: String::new(),
            token_name_input,
            token_scopes: vec!["rfid:ingest".to_string()],
            created_token: None,
            editing_tag_id: None,
            editing_tag_version: None,
            rfid_epc_text: String::new(),
            rfid_epc_input,
            rfid_tid_text: String::new(),
            rfid_tag_type: RfidTagType::Uhf,
            rfid_target_type: RfidTargetType::ItemUnit,
            rfid_item_idx: 0,
            rfid_location_idx: 0,
            rfid_status: RfidTagStatus::Active,
            rfid_lookup_text: String::new(),
            rfid_lookup_input,
            pending_focus: false,
            on_load_members: None,
            on_toast: None,
            on_update_member_perms: None,
            on_load_tokens: None,
            on_create_token: None,
            on_revoke_token: None,
            on_save_rfid_tag: None,
            on_lookup_epc: None,
            on_page_size_change: None,
        }
    }

    #[must_use]
    pub fn with_host_renders_modals(mut self, enabled: bool) -> Self {
        self.host_renders_modals = enabled;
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
        self.members_pagination.set_page_size(size);
        self.tokens_pagination.set_page_size(size);
        self.rfid_pagination.set_page_size(size);
        cx.notify();
    }

    #[must_use]
    pub const fn has_active_modal(&self) -> bool {
        self.active_member_menu_user_id.is_some()
    }

    #[must_use]
    pub fn active_member_menu_user_id(&self) -> Option<Uuid> {
        self.active_member_menu_user_id
    }

    pub fn open_member_perms_modal(&mut self, user_id: Uuid, cx: &mut Context<Self>) {
        if !self.require_owner_online("actualizar permisos RBAC", cx) {
            return;
        }
        let Some(member) = self.data.members.iter().find(|m| m.user_id == user_id) else {
            return;
        };
        if member.role == WorkspaceRole::Owner {
            self.set_feedback(
                Some("Los permisos del propietario (Owner) no se pueden modificar.".into()),
                cx,
            );
            return;
        }
        self.active_member_menu_user_id = Some(user_id);
        cx.notify();
    }

    pub fn close_member_perms_modal(&mut self, cx: &mut Context<Self>) {
        if self.active_member_menu_user_id.take().is_some() {
            cx.notify();
        }
    }

    /// Renders the currently open member permissions modal wrapped in a full-viewport overlay for host mounting.
    pub fn render_active_modal(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = active_palette(cx);
        let modal = self.render_member_perms_modal(p, cx)?;
        Some(
            div()
                .track_focus(&self.focus_handle)
                .absolute()
                .inset_0()
                .on_key_down(cx.listener(Self::handle_key_down))
                .child(modal)
                .into_any_element(),
        )
    }

    #[must_use]
    pub fn with_toast_sink(mut self, sink: ToastSink) -> Self {
        self.on_toast = Some(sink);
        self
    }

    #[must_use]
    pub fn with_on_load_members(mut self, handler: LoadAdminOnlineHandler) -> Self {
        self.on_load_members = Some(handler);
        self
    }

    #[must_use]
    pub fn with_on_update_member_perms(mut self, handler: UpdateMemberPermsHandler) -> Self {
        self.on_update_member_perms = Some(handler);
        self
    }

    #[must_use]
    pub fn with_on_load_tokens(mut self, handler: LoadAdminOnlineHandler) -> Self {
        self.on_load_tokens = Some(handler);
        self
    }

    #[must_use]
    pub fn with_on_create_token(mut self, handler: CreateTokenHandler) -> Self {
        self.on_create_token = Some(handler);
        self
    }

    #[must_use]
    pub fn with_on_revoke_token(mut self, handler: RevokeTokenHandler) -> Self {
        self.on_revoke_token = Some(handler);
        self
    }

    #[must_use]
    pub fn with_on_save_rfid_tag(mut self, handler: SaveRfidTagHandler) -> Self {
        self.on_save_rfid_tag = Some(handler);
        self
    }

    #[must_use]
    pub fn with_on_lookup_epc(mut self, handler: LookupRfidEpcHandler) -> Self {
        self.on_lookup_epc = Some(handler);
        self
    }

    #[must_use]
    pub fn data(&self) -> &WorkspaceAdminData {
        &self.data
    }

    #[must_use]
    pub const fn active_tab(&self) -> AdminTab {
        self.active_tab
    }

    #[must_use]
    pub fn created_token(&self) -> Option<&CreatedIntegrationTokenVm> {
        self.created_token.as_ref()
    }

    #[must_use]
    pub fn feedback(&self) -> Option<&SharedString> {
        self.feedback.as_ref()
    }

    pub fn select_tab(&mut self, tab: AdminTab, cx: &mut Context<Self>) {
        if self.active_tab == AdminTab::Tokens && tab != AdminTab::Tokens {
            // Wipe one-time plaintext token when leaving the Tokens tab.
            self.created_token = None;
        }
        self.active_tab = tab;
        self.active_member_menu_user_id = None;
        self.focused_field = AdminFocusField::None;
        self.pending_focus = true;
        self.data.online_error = None;
        cx.notify();
    }

    pub fn focus_field(&mut self, field: AdminFocusField, cx: &mut Context<Self>) {
        self.focused_field = field;
        self.pending_focus = true;
        cx.notify();
    }

    pub fn replace_local_data(&mut self, mut next: WorkspaceAdminData, cx: &mut Context<Self>) {
        // Preserve already-loaded online admin state across local RFID refreshes.
        next.members = std::mem::take(&mut self.data.members);
        next.tokens = std::mem::take(&mut self.data.tokens);
        next.online_epc_result = self.data.online_epc_result.take();
        next.online_error = self.data.online_error.take();
        self.data = next;
        self.clamp_indices();
        cx.notify();
    }

    pub fn set_shell_context(
        &mut self,
        role: WorkspaceRole,
        permissions: WorkspacePermissions,
        is_online: bool,
        cx: &mut Context<Self>,
    ) {
        self.data.role = role;
        self.data.permissions = permissions;
        self.data.is_online = is_online;
        if !self.is_owner() {
            self.data.members.clear();
            self.data.tokens.clear();
            self.created_token = None;
            self.active_member_menu_user_id = None;
            self.data.online_error = None;
        }
        cx.notify();
    }

    pub fn set_members(&mut self, members: Vec<WorkspaceMemberVm>, cx: &mut Context<Self>) {
        if !self.is_owner() {
            return;
        }
        self.data.members = members;
        if self
            .active_member_menu_user_id
            .is_some_and(|uid| !self.data.members.iter().any(|m| m.user_id == uid))
        {
            self.active_member_menu_user_id = None;
        }
        self.data.online_error = None;
        cx.notify();
    }

    pub fn set_tokens(&mut self, tokens: Vec<IntegrationTokenVm>, cx: &mut Context<Self>) {
        if !self.is_owner() {
            return;
        }
        self.data.tokens = tokens;
        self.data.online_error = None;
        cx.notify();
    }

    pub fn set_created_token(
        &mut self,
        token: CreatedIntegrationTokenVm,
        cx: &mut Context<Self>,
    ) {
        if !self.is_owner() {
            return;
        }
        self.created_token = Some(token);
        self.token_name_text.clear();
        self.token_name_input
            .update(cx, |i, cx| i.set_value("", None, cx));
        self.data.online_error = None;
        cx.notify();
    }

    pub fn dismiss_created_token(&mut self, cx: &mut Context<Self>) {
        self.created_token = None;
        cx.notify();
    }

    pub fn copy_created_token(&mut self, cx: &mut Context<Self>) {
        if let Some(tok) = &self.created_token {
            cx.write_to_clipboard(ClipboardItem::new_string(tok.token.clone()));
            self.set_feedback(
                Some(
                    "Token copiado al portapapeles. Guárdalo ahora: no volverá a mostrarse."
                        .into(),
                ),
                cx,
            );
        }
    }

    pub fn set_online_error(&mut self, msg: Option<String>, cx: &mut Context<Self>) {
        let normalized = msg.and_then(|s| {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        });
        self.data.online_error = normalized.clone();
        if let Some(err) = normalized {
            emit_toast_deferred(self.on_toast.as_ref(), ToastTone::Error, &err, cx);
        }
        cx.notify();
    }

    pub fn set_epc_lookup_result(
        &mut self,
        res: Result<RfidTagVm, String>,
        cx: &mut Context<Self>,
    ) {
        self.data.online_epc_result = Some(res);
        cx.notify();
    }

    pub fn set_feedback(&mut self, feedback: Option<SharedString>, cx: &mut Context<Self>) {
        let normalized = normalize_feedback_message(feedback);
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

    pub fn set_token_name_and_scopes(
        &mut self,
        name: String,
        scopes: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        self.token_name_text = name.clone();
        self.token_name_input
            .update(cx, |i, cx| i.set_value(name, None, cx));
        self.token_scopes = scopes;
        cx.notify();
    }

    pub fn set_rfid_draft(
        &mut self,
        epc: String,
        tid: Option<String>,
        tag_type: RfidTagType,
        target_type: RfidTargetType,
        cx: &mut Context<Self>,
    ) {
        self.rfid_epc_text = epc.clone();
        self.rfid_epc_input
            .update(cx, |i, cx| i.set_value(epc, None, cx));
        self.rfid_tid_text = tid.unwrap_or_default();
        self.rfid_tag_type = tag_type;
        self.rfid_target_type = target_type;
        cx.notify();
    }

    pub fn select_rfid_for_edit(&mut self, tag_id: Uuid, cx: &mut Context<Self>) {
        let Some(tag) = self.data.rfid_tags.iter().find(|t| t.id == tag_id).cloned() else {
            return;
        };
        self.editing_tag_id = Some(tag.id);
        self.editing_tag_version = Some(tag.version);
        self.rfid_epc_text = tag.epc.clone();
        self.rfid_epc_input
            .update(cx, |i, cx| i.set_value(tag.epc, None, cx));
        self.rfid_tid_text = tag.tid.unwrap_or_default();
        self.rfid_tag_type = tag.tag_type;
        self.rfid_target_type = tag.target_type;
        self.rfid_status = tag.status;
        if let Some(item_id) = tag.item_id
            && let Some(idx) = self.data.items.iter().position(|(id, _)| *id == item_id)
        {
            self.rfid_item_idx = idx;
        }
        if let Some(loc_id) = tag.location_id
            && let Some(idx) = self.data.locations.iter().position(|(id, _)| *id == loc_id)
        {
            self.rfid_location_idx = idx;
        }
        cx.notify();
    }

    pub fn clear_rfid_draft(&mut self, cx: &mut Context<Self>) {
        self.editing_tag_id = None;
        self.editing_tag_version = None;
        self.rfid_epc_text.clear();
        self.rfid_epc_input
            .update(cx, |i, cx| i.set_value("", None, cx));
        self.rfid_tid_text.clear();
        self.rfid_status = RfidTagStatus::Active;
        cx.notify();
    }

    pub fn trigger_toggle_member_permission(
        &mut self,
        user_id: Uuid,
        field: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.require_owner_online("actualizar permisos RBAC", cx) {
            return;
        }
        let Some(member) = self.data.members.iter().find(|m| m.user_id == user_id).cloned() else {
            return;
        };
        if member.role == WorkspaceRole::Owner {
            self.set_feedback(
                Some("Los permisos del propietario (Owner) no se pueden modificar.".into()),
                cx,
            );
            return;
        }
        let mut perms = member.permissions;
        let flip = |g: PermissionGrant| match g {
            PermissionGrant::None => PermissionGrant::Granted,
            PermissionGrant::Granted => PermissionGrant::None,
        };
        match field {
            "inventory_read" => perms.inventory_read = flip(perms.inventory_read),
            "inventory_use" => perms.inventory_use = flip(perms.inventory_use),
            "inventory_manage" => perms.inventory_manage = flip(perms.inventory_manage),
            "analytics_read" => perms.analytics_read = flip(perms.analytics_read),
            _ => return,
        }
        if let Some(cb) = &self.on_update_member_perms {
            cb(
                UpdateMemberPermsRequest {
                    user_id,
                    permissions: perms,
                    expected_version: member.version,
                },
                window,
                cx,
            );
        }
    }

    pub fn trigger_create_token(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.require_owner_online("crear tokens de integración", cx) {
            return;
        }
        let name_raw = self.token_name_input.read(cx).value().to_string();
        self.token_name_text = name_raw.clone();
        let name = name_raw.trim().to_string();
        if name.is_empty() {
            self.set_feedback(Some("Ingresa un nombre para el token de integración.".into()), cx);
            return;
        }
        if self.token_scopes.is_empty() {
            self.set_feedback(Some("Selecciona al menos un scope para el token.".into()), cx);
            return;
        }
        if let Some(cb) = &self.on_create_token {
            cb(
                CreateTokenRequest {
                    name,
                    scopes: self.token_scopes.clone(),
                },
                window,
                cx,
            );
        }
    }

    pub fn trigger_revoke_token(
        &mut self,
        token_id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.require_owner_online("revocar tokens", cx) {
            return;
        }
        if let Some(cb) = &self.on_revoke_token {
            cb(token_id, window, cx);
        }
    }

    pub fn trigger_save_rfid_tag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.data.permissions.can_manage() {
            self.set_feedback(
                Some("Requiere permiso inventory_manage para registrar o editar RFID.".into()),
                cx,
            );
            return;
        }
        let epc_raw = self.rfid_epc_input.read(cx).value().to_string();
        self.rfid_epc_text = epc_raw.clone();
        let epc = epc_raw.trim().to_string();
        if epc.is_empty() {
            self.set_feedback(Some("Ingresa el código EPC de la etiqueta RFID.".into()), cx);
            return;
        }
        let tid = {
            let t = self.rfid_tid_text.trim();
            (!t.is_empty()).then(|| t.to_string())
        };
        let item_id = if self.rfid_target_type == RfidTargetType::Location {
            None
        } else {
            self.data.items.get(self.rfid_item_idx).map(|(id, _)| *id)
        };
        let location_id = self
            .data
            .locations
            .get(self.rfid_location_idx)
            .map(|(id, _)| *id);
        let batch_id = if self.rfid_target_type == RfidTargetType::Batch {
            self.data.batches.first().map(|(id, _)| *id)
        } else {
            None
        };

        if let Some(cb) = &self.on_save_rfid_tag {
            cb(
                SaveRfidTagRequest {
                    tag_id: self.editing_tag_id,
                    expected_version: self.editing_tag_version,
                    epc,
                    tid,
                    tag_type: self.rfid_tag_type,
                    target_type: self.rfid_target_type,
                    item_id,
                    location_id,
                    batch_id,
                    status: self.rfid_status,
                },
                window,
                cx,
            );
        }
        self.clear_rfid_draft(cx);
    }

    pub fn trigger_lookup_epc(
        &mut self,
        epc_override: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.data.is_online {
            self.set_feedback(
                Some("Sin conexión: la búsqueda por EPC en el servidor es solo online.".into()),
                cx,
            );
            return;
        }
        let epc = epc_override.unwrap_or_else(|| {
            let raw = self.rfid_lookup_input.read(cx).value().to_string();
            self.rfid_lookup_text = raw.clone();
            raw.trim().to_string()
        });
        if epc.is_empty() {
            self.set_feedback(
                Some("Ingresa un código EPC para buscar en el servidor.".into()),
                cx,
            );
            return;
        }
        if let Some(cb) = &self.on_lookup_epc {
            cb(epc, window, cx);
        }
    }

    const fn is_owner(&self) -> bool {
        // Explicit strict equality: WorkspaceRole::Integration is NEVER Owner.
        matches!(self.data.role, WorkspaceRole::Owner)
    }

    fn require_owner_online(&mut self, action_es: &str, cx: &mut Context<Self>) -> bool {
        if !self.is_owner() {
            self.set_feedback(
                Some(
                    format!("Solo el propietario (Owner) del almacén puede {action_es}.").into(),
                ),
                cx,
            );
            return false;
        }
        if !self.data.is_online {
            self.set_feedback(
                Some(format!("Sin conexión: se requiere red para {action_es}.").into()),
                cx,
            );
            return false;
        }
        true
    }

    fn clamp_indices(&mut self) {
        if !self.data.items.is_empty() && self.rfid_item_idx >= self.data.items.len() {
            self.rfid_item_idx = 0;
        }
        if !self.data.locations.is_empty() && self.rfid_location_idx >= self.data.locations.len() {
            self.rfid_location_idx = 0;
        }
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.key.eq_ignore_ascii_case("escape") {
            if self.active_member_menu_user_id.is_some() {
                self.close_member_perms_modal(cx);
                cx.stop_propagation();
                return;
            }
            self.focused_field = AdminFocusField::None;
            self.pending_focus = true;
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if event.keystroke.key.eq_ignore_ascii_case("enter")
            && (self.rfid_lookup_input.read(cx).is_focused(window)
                || self.focused_field == AdminFocusField::RfidLookupEpc)
        {
            self.trigger_lookup_epc(None, window, cx);
            cx.stop_propagation();
        }
    }

    fn toggle_scope(&mut self, scope: &'static str, cx: &mut Context<Self>) {
        if let Some(pos) = self.token_scopes.iter().position(|s| s == scope) {
            self.token_scopes.remove(pos);
        } else {
            self.token_scopes.push(scope.to_string());
        }
        cx.notify();
    }

    fn render_owner_guard(p: WarehousePalette) -> gpui::Stateful<gpui::Div> {
        render_banner(
            p,
            Some("admin-owner-only-denied".to_string()),
            BannerTone::Critical,
            IconName::ShieldWarning,
            "Solo el propietario del almacén puede administrar miembros o tokens de integración. Los roles Operador e Integración no tienen acceso.",
        )
        .id(ElementId::Name("admin-owner-only-denied".into()))
    }

    fn render_offline_guard(p: WarehousePalette) -> gpui::Stateful<gpui::Div> {
        render_banner(
            p,
            Some("admin-online-required-notice".to_string()),
            BannerTone::Warning,
            IconName::WifiSlash,
            "Solo con conexión: sin conexión con el servidor estas acciones quedan deshabilitadas.",
        )
        .id(ElementId::Name("admin-online-required-notice".into()))
    }

    fn render_member_perms_modal(
        &self,
        p: WarehousePalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let uid = self.active_member_menu_user_id?;
        let member = self.data.members.iter().find(|m| m.user_id == uid)?;
        if member.role == WorkspaceRole::Owner {
            return None;
        }
        let perms = member.permissions;
        let toggles = [
            ("read", "Lectura (inventory_read)", "inventory_read", perms.can_read()),
            ("use", "Operación (inventory_use)", "inventory_use", perms.can_use()),
            (
                "manage",
                "Gestión (inventory_manage)",
                "inventory_manage",
                perms.can_manage(),
            ),
            (
                "analytics",
                "Analítica (analytics_read)",
                "analytics_read",
                perms.can_read_analytics(),
            ),
        ];
        let mut body = div().flex().flex_col().gap_2();
        for (slug, label, field, active) in toggles {
            body = body.child(
                div()
                    .px_3()
                    .py_2()
                    .rounded_sm()
                    .border_1()
                    .border_color(if active {
                        p.accent_bg
                    } else {
                        p.border_subtle
                    })
                    .bg(p.elevated_bg)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .font_family(FONT_UI)
                            .text_size(px(TYPE_BODY))
                            .text_color(p.text_primary)
                            .child(label),
                    )
                    .child(render_filter_chip(
                        p,
                        ElementId::Name(format!("admin-perm-toggle-{slug}").into()),
                        Some(format!("admin-perm-toggle-{slug}")),
                        if active { "Activo" } else { "Inactivo" },
                        active,
                        cx.listener(move |this, _, window, cx| {
                            this.trigger_toggle_member_permission(uid, field, window, cx);
                        }),
                    )),
            );
        }

        let footer = render_button(
            p,
            "admin-member-perms-close",
            Some("admin-member-perms-close".to_string()),
            "Cerrar",
            Some(IconName::X),
            ButtonVariant::Secondary,
            ButtonSize::Md,
            false,
            cx.listener(|this, _, _, cx| {
                this.close_member_perms_modal(cx);
            }),
        )
        .into_any_element();

        Some(
            render_modal(
                p,
                "admin-member-perms-modal",
                Some("admin-member-perms-modal".to_string()),
                format!("Permisos de {}", member.full_name),
                Some(format!("{} · v{}", member.email, member.version).into()),
                520.0,
                body.into_any_element(),
                footer,
                cx.listener(|this, _, _, cx| {
                    this.close_member_perms_modal(cx);
                }),
            )
            .into_any_element(),
        )
    }
}

impl Focusable for WorkspaceAdminView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for WorkspaceAdminView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.pending_focus {
            self.pending_focus = false;
            let fh = match self.focused_field {
                AdminFocusField::TokenName => self.token_name_input.focus_handle(cx),
                AdminFocusField::RfidEpc => self.rfid_epc_input.focus_handle(cx),
                AdminFocusField::RfidLookupEpc => self.rfid_lookup_input.focus_handle(cx),
                AdminFocusField::RfidTid | AdminFocusField::None => self.focus_handle.clone(),
            };
            window.focus(&fh, cx);
        }
        let p = active_palette(cx);
        let is_owner = self.is_owner();
        let is_online = self.data.is_online;
        let can_manage = self.data.permissions.can_manage();

        let tabs = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(render_segmented_tab(
                p,
                "admin-tab-members",
                None,
                "Miembros RBAC",
                Some(IconName::Users),
                self.active_tab == AdminTab::Members,
                cx.listener(|this, _, _, cx| {
                    this.select_tab(AdminTab::Members, cx);
                }),
            ))
            .child(render_segmented_tab(
                p,
                "admin-tab-tokens",
                None,
                "Tokens de integración",
                Some(IconName::Key),
                self.active_tab == AdminTab::Tokens,
                cx.listener(|this, _, _, cx| {
                    this.select_tab(AdminTab::Tokens, cx);
                }),
            ))
            .child(render_segmented_tab(
                p,
                "admin-tab-rfid",
                None,
                "Etiquetas RFID",
                Some(IconName::Broadcast),
                self.active_tab == AdminTab::RfidTags,
                cx.listener(|this, _, _, cx| {
                    this.select_tab(AdminTab::RfidTags, cx);
                }),
            ));

        let body = match self.active_tab {
            AdminTab::Members => {
                if !is_owner {
                    Self::render_owner_guard(p).into_any_element()
                } else {
                    let mut panel = div().flex_shrink_0().flex().flex_col().gap_3();
                    if !is_online {
                        panel = panel.child(Self::render_offline_guard(p));
                    } else {
                        panel = panel.child(
                            div().flex().child(render_button(
                                p,
                                "admin-refresh-members",
                                None,
                                "Actualizar miembros",
                                Some(IconName::ArrowsClockwise),
                                ButtonVariant::Secondary,
                                ButtonSize::Sm,
                                false,
                                cx.listener(|this, _, window, cx| {
                                    if let Some(cb) = &this.on_load_members {
                                        cb(window, cx);
                                    }
                                }),
                            )),
                        );
                    }

                    let member_cols = [
                        TableColumn::flex("MIEMBRO", 220.0, TableAlign::Left),
                        TableColumn::fixed("ROL", 116.0, TableAlign::Left),
                        TableColumn::fixed("ESTADO", 104.0, TableAlign::Left),
                        TableColumn::fixed("PERMISOS", 240.0, TableAlign::Left),
                        TableColumn::fixed("ACCIONES", 64.0, TableAlign::Right),
                    ];
                    let mut table_rows = div()
                        .flex()
                        .flex_col()
                        .child(render_table_columns_header(p, &member_cols));
                    let total = self.data.members.len();
                    if self.data.members.is_empty() {
                        table_rows = table_rows.child(render_empty_state(
                            p,
                            IconName::Users,
                            "Sin miembros cargados",
                            None,
                        ));
                    } else {
                        let range = self.members_pagination.slice_range(total);
                        let slice_end = range.end;
                        for idx in range {
                            let member = &self.data.members[idx];
                            let uid = member.user_id;
                            let is_member_owner = member.role == WorkspaceRole::Owner;
                            let role_label = match member.role {
                                WorkspaceRole::Owner => "Propietario",
                                WorkspaceRole::Member => "Operador",
                                WorkspaceRole::Integration => "Integración",
                            };
                            let perm_summary = if is_member_owner {
                                "Acceso total (Owner)".to_string()
                            } else {
                                summarize_permissions(member.permissions)
                            };

                            let row = div()
                                .id(ElementId::Name(format!("admin-member-row-{idx}").into()))
                                .px_3()
                                .py_2p5()
                                .when(idx + 1 < slice_end, |r| {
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
                                                .line_height(px(24.0))
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(p.text_primary)
                                                .child(member.full_name.clone()),
                                        )
                                        .child(
                                            div()
                                                .truncate()
                                                .font_family(FONT_UI)
                                                .text_size(px(TYPE_CAPTION))
                                                .line_height(px(16.0))
                                                .text_color(p.text_muted)
                                                .child(member.email.clone()),
                                        ),
                                )
                                .child(
                                    div()
                                        .w(px(116.0))
                                        .flex_shrink_0()
                                        .child(render_tech_tag(p, role_label)),
                                )
                                .child(
                                    div()
                                        .w(px(104.0))
                                        .flex_shrink_0()
                                        .font_family(FONT_UI)
                                        .font_features(tabular_nums())
                                        .text_size(px(TYPE_CAPTION))
                                        .line_height(px(20.0))
                                        .text_color(p.text_muted)
                                        .child(format!(
                                            "{} · v{}",
                                            status_label_es(&member.status),
                                            member.version
                                        )),
                                )
                                .child(
                                    div()
                                        .w(px(240.0))
                                        .flex_shrink_0()
                                        .truncate()
                                        .font_family(FONT_UI)
                                        .text_size(px(TYPE_CAPTION))
                                        .line_height(px(20.0))
                                        .text_color(p.text_secondary)
                                        .child(perm_summary),
                                )
                                .child(
                                    div()
                                        .w(px(64.0))
                                        .flex_shrink_0()
                                        .flex()
                                        .justify_end()
                                        .child(render_button(
                                            p,
                                            ElementId::Name(
                                                format!("admin-member-menu-{idx}").into(),
                                            ),
                                            Some(format!("admin-member-menu-{idx}")),
                                            "•••",
                                            None,
                                            ButtonVariant::Secondary,
                                            ButtonSize::Sm,
                                            is_member_owner || !is_online,
                                            cx.listener(move |this, _, _, cx| {
                                                this.open_member_perms_modal(uid, cx);
                                            }),
                                        )),
                                );
                            table_rows = table_rows.child(row);
                        }
                    }
                    let on_size = self.on_page_size_change.clone();
                    let table = render_table_shell(p, "admin-members-table")
                        .child(render_table_scroll_wrap(
                            "admin-members-scroll",
                            table_min_width_px(&member_cols, 0.0),
                            table_rows.into_any_element(),
                        ))
                        .child(render_table_pagination(
                            p,
                            "admin-members-pagination",
                            self.members_pagination,
                            total,
                            cx.listener(move |this, page, _, cx| {
                                this.members_pagination.set_page(*page, total);
                                cx.notify();
                            }),
                            cx.listener(move |this, size, window, cx| {
                                this.set_page_size(*size, cx);
                                if let Some(cb) = &on_size {
                                    cb(*size, window, cx);
                                }
                            }),
                        ));
                    panel = panel.child(table);
                    panel.into_any_element()
                }
            }
            AdminTab::Tokens => {
                if !is_owner {
                    Self::render_owner_guard(p).into_any_element()
                } else {
                    let mut panel = div().flex_shrink_0().flex().flex_col().gap_3();
                    if !is_online {
                        panel = panel.child(Self::render_offline_guard(p));
                    }

                    if let Some(created) = &self.created_token {
                        let token_body = div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(
                                div()
                                    .id(ElementId::Name("admin-token-plaintext".into()))
                                    .overflow_hidden()
                                    .min_w_0()
                                    .px_3()
                                    .py_2()
                                    .rounded_sm()
                                    .border_1()
                                    .border_color(p.border_active)
                                    .bg(p.elevated_bg)
                                    .font_family(FONT_UI)
                                    .font_features(tabular_nums())
                                    .text_size(px(TYPE_CAPTION))
                                    .line_height(px(20.0))
                                    .text_color(p.text_primary)
                                    .child(created.token.clone()),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap_2()
                                    .child(render_button(
                                        p,
                                        "admin-copy-token-btn",
                                        Some("admin-copy-token-btn".to_string()),
                                        "Copiar token",
                                        Some(IconName::Copy),
                                        ButtonVariant::Primary,
                                        ButtonSize::Sm,
                                        false,
                                        cx.listener(|this, _, _, cx| {
                                            this.copy_created_token(cx);
                                        }),
                                    ))
                                    .child(render_button(
                                        p,
                                        "admin-dismiss-token-btn",
                                        Some("admin-dismiss-token-btn".to_string()),
                                        "Ocultar secreto",
                                        Some(IconName::X),
                                        ButtonVariant::Secondary,
                                        ButtonSize::Sm,
                                        false,
                                        cx.listener(|this, _, _, cx| {
                                            this.dismiss_created_token(cx);
                                        }),
                                    )),
                            )
                            .into_any_element();

                        panel = panel.child(render_section_panel(
                            p,
                            "admin-token-once-banner",
                            Some("admin-token-once-banner".to_string()),
                            format!("Token creado «{}»", created.name),
                            Some(
                                format!(
                                    "Se muestra una sola vez — prefijo {}",
                                    created.token_prefix
                                )
                                .into(),
                            ),
                            Some(
                                render_status_badge(
                                    p,
                                    StatusTone::Accent,
                                    IconName::Key,
                                    "SECRETO ÚNICO",
                                )
                                .into_any_element(),
                            ),
                            token_body,
                        ));
                    }

                    if is_online {
                        let scope_opts = [
                            "rfid:ingest",
                            "inventory:read",
                            "inventory:use",
                            "inventory:manage",
                        ];
                        let mut scope_row = div().flex().flex_wrap().gap_2();
                        for sc in scope_opts {
                            let active = self.token_scopes.iter().any(|s| s == sc);
                            scope_row = scope_row.child(render_filter_chip(
                                p,
                                ElementId::Name(
                                    format!("admin-scope-{}", sc.replace(':', "-")).into(),
                                ),
                                None,
                                sc,
                                active,
                                cx.listener(move |this, _, _, cx| {
                                    this.toggle_scope(sc, cx);
                                }),
                            ));
                        }

                        let token_form = div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_end()
                                    .gap_2()
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w(px(220.0))
                                            .child(self.token_name_input.clone()),
                                    )
                                    .child(render_button(
                                        p,
                                        "admin-create-token-btn",
                                        Some("admin-create-token-btn".to_string()),
                                        "Crear token",
                                        Some(IconName::Plus),
                                        if self.created_token.is_some() {
                                            ButtonVariant::Ink
                                        } else {
                                            ButtonVariant::Primary
                                        },
                                        ButtonSize::Sm,
                                        false,
                                        cx.listener(|this, _, window, cx| {
                                            this.trigger_create_token(window, cx);
                                        }),
                                    ))
                                    .child(render_button(
                                        p,
                                        "admin-refresh-tokens-btn",
                                        None,
                                        "Actualizar tokens",
                                        Some(IconName::ArrowsClockwise),
                                        ButtonVariant::Secondary,
                                        ButtonSize::Sm,
                                        false,
                                        cx.listener(|this, _, window, cx| {
                                            if let Some(cb) = &this.on_load_tokens {
                                                cb(window, cx);
                                            }
                                        }),
                                    )),
                            )
                            .child(scope_row)
                            .into_any_element();

                        panel = panel.child(render_section_panel(
                            p,
                            "admin-token-create-panel",
                            None,
                            "Emitir token de integración",
                            None,
                            None,
                            token_form,
                        ));
                    }

                    let token_cols = [
                        TableColumn::flex("TOKEN", 180.0, TableAlign::Left),
                        TableColumn::fixed("PREFIJO", 116.0, TableAlign::Left),
                        TableColumn::fixed("SCOPES", 220.0, TableAlign::Left),
                        TableColumn::fixed("ESTADO", 116.0, TableAlign::Left),
                        TableColumn::fixed("ACCIÓN", 104.0, TableAlign::Right),
                    ];
                    let mut token_rows = div()
                        .flex()
                        .flex_col()
                        .child(render_table_columns_header(p, &token_cols));
                    let total = self.data.tokens.len();
                    if self.data.tokens.is_empty() {
                        token_rows = token_rows.child(render_empty_state(
                            p,
                            IconName::Key,
                            "Sin tokens de integración activos",
                            None,
                        ));
                    } else {
                        let range = self.tokens_pagination.slice_range(total);
                        let slice_end = range.end;
                        for idx in range {
                            let tok = &self.data.tokens[idx];
                            let tok_id = tok.id;
                            let is_active = tok.status == "active";
                            token_rows = token_rows.child(
                                div()
                                    .id(ElementId::Name(format!("admin-token-row-{idx}").into()))
                                    .px_3()
                                    .py_2p5()
                                    .when(idx + 1 < slice_end, |r| {
                                        r.border_b_1().border_color(p.border_subtle)
                                    })
                                    .hover(move |s| s.bg(p.elevated_bg))
                                    .flex()
                                    .items_center()
                                    .gap_3()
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
                                            .child(tok.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .w(px(116.0))
                                            .flex_shrink_0()
                                            .child(render_tech_tag(
                                                p,
                                                format!("{}…", tok.token_prefix),
                                            )),
                                    )
                                    .child(
                                        div()
                                            .w(px(220.0))
                                            .flex_shrink_0()
                                            .truncate()
                                            .font_family(FONT_UI)
                                            .text_size(px(TYPE_CAPTION))
                                            .line_height(px(20.0))
                                            .text_color(p.text_secondary)
                                            .child(tok.scopes.join(", ")),
                                    )
                                    .child(
                                        div()
                                            .w(px(116.0))
                                            .flex_shrink_0()
                                            .child(render_status_badge(
                                                p,
                                                if is_active {
                                                    StatusTone::Ok
                                                } else {
                                                    StatusTone::Critical
                                                },
                                                if is_active {
                                                    IconName::CheckCircle
                                                } else {
                                                    IconName::XCircle
                                                },
                                                if is_active {
                                                    "Activo".to_string()
                                                } else {
                                                    status_label_es(&tok.status)
                                                },
                                            )),
                                    )
                                    .child(
                                        div()
                                            .w(px(104.0))
                                            .flex_shrink_0()
                                            .flex()
                                            .justify_end()
                                            .when(is_online && is_active, |row| {
                                                row.child(render_button(
                                                    p,
                                                    ElementId::Name(
                                                        format!("admin-revoke-token-{idx}").into(),
                                                    ),
                                                    None,
                                                    "Revocar",
                                                    Some(IconName::X),
                                                    ButtonVariant::Danger,
                                                    ButtonSize::Sm,
                                                    false,
                                                    cx.listener(move |this, _, window, cx| {
                                                        this.trigger_revoke_token(
                                                            tok_id, window, cx,
                                                        );
                                                    }),
                                                ))
                                            }),
                                    ),
                            );
                        }
                    }
                    let on_size = self.on_page_size_change.clone();
                    let tokens_table = render_table_shell(p, "admin-tokens-table")
                        .child(render_table_scroll_wrap(
                            "admin-tokens-scroll",
                            table_min_width_px(&token_cols, 0.0),
                            token_rows.into_any_element(),
                        ))
                        .child(render_table_pagination(
                            p,
                            "admin-tokens-pagination",
                            self.tokens_pagination,
                            total,
                            cx.listener(move |this, page, _, cx| {
                                this.tokens_pagination.set_page(*page, total);
                                cx.notify();
                            }),
                            cx.listener(move |this, size, window, cx| {
                                this.set_page_size(*size, cx);
                                if let Some(cb) = &on_size {
                                    cb(*size, window, cx);
                                }
                            }),
                        ));
                    panel = panel.child(tokens_table);
                    panel.into_any_element()
                }
            }
            AdminTab::RfidTags => {
                if !is_owner {
                    Self::render_owner_guard(p).into_any_element()
                } else {
                    let mut panel = div().flex_shrink_0().flex().flex_col().gap_3();

                    // Online EPC Lookup
                    let lookup_body = div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_end()
                                .gap_2()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(220.0))
                                        .child(self.rfid_lookup_input.clone()),
                                )
                                .child(render_button(
                                    p,
                                    "admin-epc-lookup-btn",
                                    Some("admin-epc-lookup-btn".to_string()),
                                    "Buscar EPC online",
                                    Some(IconName::MagnifyingGlass),
                                    if is_online {
                                        ButtonVariant::Ink
                                    } else {
                                        ButtonVariant::Secondary
                                    },
                                    ButtonSize::Sm,
                                    !is_online,
                                    cx.listener(|this, _, window, cx| {
                                        this.trigger_lookup_epc(None, window, cx);
                                    }),
                                )),
                        )
                        .when_some(self.data.online_epc_result.clone(), |box_div, res| {
                            box_div.child(match res {
                                Ok(tag) => render_banner(
                                    p,
                                    Some("admin-epc-lookup-ok".to_string()),
                                    BannerTone::Ok,
                                    IconName::CheckCircle,
                                    format!(
                                        "EPC {} · {} / {} · v{} · {}",
                                        tag.epc,
                                        tag_type_label(tag.tag_type),
                                        target_type_label(tag.target_type),
                                        tag.version,
                                        tag_status_badge(tag.status).2,
                                    ),
                                )
                                .id(ElementId::Name("admin-epc-lookup-ok".into())),
                                Err(err) => render_banner(
                                    p,
                                    Some("admin-epc-lookup-err".to_string()),
                                    BannerTone::Critical,
                                    IconName::XCircle,
                                    err,
                                )
                                .id(ElementId::Name("admin-epc-lookup-err".into())),
                            })
                        })
                        .into_any_element();

                    panel = panel.child(render_section_panel(
                        p,
                        "admin-epc-lookup-panel",
                        None,
                        "Búsqueda rápida por EPC en servidor",
                        Some("Consulta autoritativa en línea del registro maestro RFID.".into()),
                        None,
                        lookup_body,
                    ));

                    // Offline CRUD (`RegisterRfidTag` / `UpdateRfidTag`)
                    if can_manage {
                        let rfid_form = div()
                            .flex()
                            .flex_wrap()
                            .items_end()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(220.0))
                                    .child(self.rfid_epc_input.clone()),
                            )
                            .when(self.editing_tag_id.is_some(), |form| {
                                form.child(render_button(
                                    p,
                                    "admin-rfid-cancel-btn",
                                    None,
                                    "Cancelar",
                                    Some(IconName::X),
                                    ButtonVariant::Secondary,
                                    ButtonSize::Sm,
                                    false,
                                    cx.listener(|this, _, _, cx| {
                                        this.clear_rfid_draft(cx);
                                    }),
                                ))
                            })
                            .child(render_button(
                                p,
                                "admin-rfid-save-btn",
                                Some("admin-rfid-save-btn".to_string()),
                                if self.editing_tag_id.is_some() {
                                    "Guardar cambios RFID"
                                } else {
                                    "Registrar etiqueta"
                                },
                                Some(IconName::Check),
                                ButtonVariant::Primary,
                                ButtonSize::Sm,
                                false,
                                cx.listener(|this, _, window, cx| {
                                    this.trigger_save_rfid_tag(window, cx);
                                }),
                            ))
                            .into_any_element();

                        panel = panel.child(render_section_panel(
                            p,
                            "admin-rfid-form-panel",
                            None,
                            if self.editing_tag_id.is_some() {
                                "Editar etiqueta RFID"
                            } else {
                                "Registrar etiqueta RFID"
                            },
                            None,
                            None,
                            rfid_form,
                        ));
                    }

                    let rfid_cols = [
                        TableColumn::flex("EPC", 200.0, TableAlign::Left),
                        TableColumn::fixed("TIPO", 84.0, TableAlign::Left),
                        TableColumn::fixed("DESTINO", 120.0, TableAlign::Left),
                        TableColumn::fixed("ESTADO", 128.0, TableAlign::Left),
                        TableColumn::fixed("VERSIÓN", 76.0, TableAlign::Right),
                        TableColumn::fixed("ACCIÓN", 96.0, TableAlign::Right),
                    ];
                    let mut rfid_rows = div()
                        .flex()
                        .flex_col()
                        .child(render_table_columns_header(p, &rfid_cols));
                    let total = self.data.rfid_tags.len();
                    if self.data.rfid_tags.is_empty() {
                        rfid_rows = rfid_rows.child(render_empty_state(
                            p,
                            IconName::Broadcast,
                            "Sin etiquetas RFID registradas",
                            None,
                        ));
                    } else {
                        let range = self.rfid_pagination.slice_range(total);
                        let slice_end = range.end;
                        for idx in range {
                            let tag = &self.data.rfid_tags[idx];
                            let tag_id = tag.id;
                            let (st_tone, st_icon, st_label) = tag_status_badge(tag.status);
                            rfid_rows = rfid_rows.child(
                                div()
                                    .id(ElementId::Name(format!("admin-rfid-row-{idx}").into()))
                                    .px_3()
                                    .py_2()
                                    .when(idx + 1 < slice_end, |r| {
                                        r.border_b_1().border_color(p.border_subtle)
                                    })
                                    .hover(move |s| s.bg(p.elevated_bg))
                                    .flex()
                                    .items_center()
                                    .gap_3()
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w(px(200.0))
                                            .overflow_hidden()
                                            .child(render_copyable_text(
                                                p,
                                                ElementId::Name(
                                                    format!("admin-rfid-epc-{idx}").into(),
                                                ),
                                                tag.epc.clone(),
                                                cx.listener(|this, val: &str, _, cx| {
                                                    this.set_feedback(
                                                        Some(format!("EPC copiado: {val}").into()),
                                                        cx,
                                                    );
                                                }),
                                            )),
                                    )
                                    .child(
                                        div()
                                            .w(px(84.0))
                                            .flex_shrink_0()
                                            .font_family(FONT_UI)
                                            .text_size(px(TYPE_CAPTION))
                                            .line_height(px(20.0))
                                            .text_color(p.text_primary)
                                            .child(tag_type_label(tag.tag_type)),
                                    )
                                    .child(
                                        div()
                                            .w(px(120.0))
                                            .flex_shrink_0()
                                            .font_family(FONT_UI)
                                            .text_size(px(TYPE_CAPTION))
                                            .line_height(px(20.0))
                                            .text_color(p.text_secondary)
                                            .child(target_type_label(tag.target_type)),
                                    )
                                    .child(
                                        div()
                                            .w(px(128.0))
                                            .flex_shrink_0()
                                            .child(render_status_badge(
                                                p, st_tone, st_icon, st_label,
                                            )),
                                    )
                                    .child(
                                        div()
                                            .w(px(76.0))
                                            .flex_shrink_0()
                                            .font_family(FONT_UI)
                                            .font_features(tabular_nums())
                                            .text_size(px(TYPE_CAPTION))
                                            .line_height(px(20.0))
                                            .text_color(p.text_muted)
                                            .text_right()
                                            .child(format!("v{}", tag.version)),
                                    )
                                    .child(
                                        div()
                                            .w(px(96.0))
                                            .flex_shrink_0()
                                            .flex()
                                            .justify_end()
                                            .when(can_manage, |row| {
                                                row.child(render_button(
                                                    p,
                                                    ElementId::Name(
                                                        format!("admin-rfid-edit-{idx}").into(),
                                                    ),
                                                    None,
                                                    "Editar",
                                                    None,
                                                    ButtonVariant::Secondary,
                                                    ButtonSize::Sm,
                                                    false,
                                                    cx.listener(move |this, _, _, cx| {
                                                        this.select_rfid_for_edit(tag_id, cx);
                                                    }),
                                                ))
                                            }),
                                    ),
                            );
                        }
                    }
                    let on_size = self.on_page_size_change.clone();
                    let rfid_table = render_table_shell(p, "admin-rfid-table")
                        .child(render_table_scroll_wrap(
                            "admin-rfid-scroll",
                            table_min_width_px(&rfid_cols, 0.0),
                            rfid_rows.into_any_element(),
                        ))
                        .child(render_table_pagination(
                            p,
                            "admin-rfid-pagination",
                            self.rfid_pagination,
                            total,
                            cx.listener(move |this, page, _, cx| {
                                this.rfid_pagination.set_page(*page, total);
                                cx.notify();
                            }),
                            cx.listener(move |this, size, window, cx| {
                                this.set_page_size(*size, cx);
                                if let Some(cb) = &on_size {
                                    cb(*size, window, cx);
                                }
                            }),
                        ));
                    panel = panel.child(rfid_table);
                    panel.into_any_element()
                }
            }
        };

        let inline_modal = if self.host_renders_modals {
            None
        } else {
            self.render_member_perms_modal(p, cx)
        };

        div()
            .id(ElementId::Name("workspace-admin-root".into()))
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_key_down))
            .relative()
            .size_full()
            .bg(p.app_bg)
            .font_family(FONT_UI)
            .child(
                div()
                    .id(ElementId::Name("workspace-admin-scroll".into()))
                    .size_full()
                    .overflow_y_scroll()
                    .p_5()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(render_page_header(
                        p,
                        "Administración y RFID",
                        Some(
                            "Gestión RBAC de miembros, tokens de integración y etiquetas físicas EPC."
                                .into(),
                        ),
                        Some(tabs.into_any_element()),
                    ))
                    .when(self.on_toast.is_none(), |root| {
                        root.when_some(self.data.online_error.clone(), |root2, err| {
                            root2.child(
                                render_banner(
                                    p,
                                    Some("admin-online-error".to_string()),
                                    BannerTone::Critical,
                                    IconName::XCircle,
                                    err,
                                )
                                .id(ElementId::Name("admin-online-error".into())),
                            )
                        })
                        .when_some(self.feedback.clone(), |root2, msg| {
                            root2.child(
                                render_feedback_banner(p, None, msg)
                                    .id(ElementId::Name("admin-feedback".into())),
                            )
                        })
                    })
                    .child(body),
            )
            .when_some(inline_modal, |root, m| root.child(m))
    }
}

fn summarize_permissions(perms: WorkspacePermissions) -> String {
    let mut parts = Vec::new();
    if perms.can_read() {
        parts.push("Lectura");
    }
    if perms.can_use() {
        parts.push("Operación");
    }
    if perms.can_manage() {
        parts.push("Gestión");
    }
    if perms.can_read_analytics() {
        parts.push("Analítica");
    }
    if parts.is_empty() {
        "Sin permisos".to_string()
    } else {
        parts.join(" · ")
    }
}

fn status_label_es(status: &str) -> String {
    match status {
        "active" => "Activo".to_string(),
        "revoked" => "Revocado".to_string(),
        "suspended" => "Suspendido".to_string(),
        other => other.to_string(),
    }
}

fn tag_type_label(t: RfidTagType) -> &'static str {
    match t {
        RfidTagType::Uhf => "UHF",
        RfidTagType::Nfc => "NFC",
    }
}

fn target_type_label(t: RfidTargetType) -> &'static str {
    match t {
        RfidTargetType::ItemUnit => "Unidad SKU",
        RfidTargetType::ItemUomPack => "Empaque",
        RfidTargetType::Batch => "Lote",
        RfidTargetType::ReusableAsset => "Activo",
        RfidTargetType::Location => "Ubicación",
    }
}

fn tag_status_badge(s: RfidTagStatus) -> (StatusTone, IconName, &'static str) {
    match s {
        RfidTagStatus::Active => (StatusTone::Ok, IconName::CheckCircle, "Activa"),
        RfidTagStatus::Dispatched => (StatusTone::Accent, IconName::ArrowRight, "Despachada"),
        RfidTagStatus::Detached => (StatusTone::Neutral, IconName::Minus, "Desvinculada"),
        RfidTagStatus::Damaged => (StatusTone::Critical, IconName::XCircle, "Dañada"),
        RfidTagStatus::Lost => (StatusTone::Warning, IconName::Warning, "Perdida"),
    }
}
