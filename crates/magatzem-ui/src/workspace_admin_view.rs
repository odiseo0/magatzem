use std::fmt;
use std::sync::Arc;

use gpui::prelude::FluentBuilder;
use gpui::{
    App, ClipboardItem, Context, ElementId, FocusHandle, Focusable, InteractiveElement,
    IntoElement, KeyDownEvent, ParentElement, Render, SharedString, StatefulInteractiveElement,
    Styled, Window, div, px,
};
use magatzem_core::{
    PermissionGrant, RfidTagStatus, RfidTagType, RfidTargetType, WorkspacePermissions,
    WorkspaceRole,
};
use uuid::Uuid;

use crate::theme::{QUICK_ACTION_MIN_PX, WarehousePalette, tabular_nums};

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
    feedback: Option<SharedString>,
    token_name_text: String,
    token_scopes: Vec<String>,
    created_token: Option<CreatedIntegrationTokenVm>,
    editing_tag_id: Option<Uuid>,
    editing_tag_version: Option<i64>,
    rfid_epc_text: String,
    rfid_tid_text: String,
    rfid_tag_type: RfidTagType,
    rfid_target_type: RfidTargetType,
    rfid_item_idx: usize,
    rfid_location_idx: usize,
    rfid_status: RfidTagStatus,
    rfid_lookup_text: String,
    on_load_members: Option<LoadAdminOnlineHandler>,
    on_update_member_perms: Option<UpdateMemberPermsHandler>,
    on_load_tokens: Option<LoadAdminOnlineHandler>,
    on_create_token: Option<CreateTokenHandler>,
    on_revoke_token: Option<RevokeTokenHandler>,
    on_save_rfid_tag: Option<SaveRfidTagHandler>,
    on_lookup_epc: Option<LookupRfidEpcHandler>,
}

impl WorkspaceAdminView {
    pub fn new(data: WorkspaceAdminData, cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            data,
            active_tab: AdminTab::Members,
            focused_field: AdminFocusField::None,
            feedback: None,
            token_name_text: String::new(),
            token_scopes: vec!["rfid:ingest".to_string()],
            created_token: None,
            editing_tag_id: None,
            editing_tag_version: None,
            rfid_epc_text: String::new(),
            rfid_tid_text: String::new(),
            rfid_tag_type: RfidTagType::Uhf,
            rfid_target_type: RfidTargetType::ItemUnit,
            rfid_item_idx: 0,
            rfid_location_idx: 0,
            rfid_status: RfidTagStatus::Active,
            rfid_lookup_text: String::new(),
            on_load_members: None,
            on_update_member_perms: None,
            on_load_tokens: None,
            on_create_token: None,
            on_revoke_token: None,
            on_save_rfid_tag: None,
            on_lookup_epc: None,
        }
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
        self.focused_field = AdminFocusField::None;
        cx.notify();
    }

    pub fn focus_field(&mut self, field: AdminFocusField, cx: &mut Context<Self>) {
        self.focused_field = field;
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
        }
        cx.notify();
    }

    pub fn set_members(&mut self, members: Vec<WorkspaceMemberVm>, cx: &mut Context<Self>) {
        if !self.is_owner() {
            return;
        }
        self.data.members = members;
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
            self.feedback = Some(
                "Token copiado al portapapeles. Guárdalo ahora: no volverá a mostrarse."
                    .into(),
            );
            cx.notify();
        }
    }

    pub fn set_online_error(&mut self, msg: Option<String>, cx: &mut Context<Self>) {
        self.data.online_error = msg;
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
        self.feedback = feedback;
        cx.notify();
    }

    pub fn set_token_name_and_scopes(
        &mut self,
        name: String,
        scopes: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        self.token_name_text = name;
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
        self.rfid_epc_text = epc;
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
        self.rfid_epc_text = tag.epc;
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
        let name = self.token_name_text.trim().to_string();
        if name.is_empty() {
            self.feedback = Some("Ingresa un nombre para el token de integración.".into());
            cx.notify();
            return;
        }
        if self.token_scopes.is_empty() {
            self.feedback = Some("Selecciona al menos un scope para el token.".into());
            cx.notify();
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
            self.feedback =
                Some("Requiere permiso inventory_manage para registrar o editar RFID.".into());
            cx.notify();
            return;
        }
        let epc = self.rfid_epc_text.trim().to_string();
        if epc.is_empty() {
            self.feedback = Some("Ingresa el código EPC de la etiqueta RFID.".into());
            cx.notify();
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
            self.feedback =
                Some("Sin conexión: la búsqueda por EPC en el servidor es solo online.".into());
            cx.notify();
            return;
        }
        let epc = epc_override.unwrap_or_else(|| self.rfid_lookup_text.trim().to_string());
        if epc.is_empty() {
            self.feedback = Some("Ingresa un código EPC para buscar en el servidor.".into());
            cx.notify();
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
            self.feedback = Some(
                format!(
                    "Solo el propietario (Owner) del almacén puede {action_es}."
                )
                .into(),
            );
            cx.notify();
            return false;
        }
        if !self.data.is_online {
            self.feedback = Some(
                format!("Sin conexión: se requiere red para {action_es}.")
                    .into(),
            );
            cx.notify();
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
        if self.focused_field == AdminFocusField::None {
            return;
        }
        if event.keystroke.key == "escape" {
            self.focused_field = AdminFocusField::None;
            cx.notify();
            return;
        }
        if event.keystroke.key == "backspace" {
            match self.focused_field {
                AdminFocusField::TokenName => {
                    self.token_name_text.pop();
                }
                AdminFocusField::RfidEpc => {
                    self.rfid_epc_text.pop();
                }
                AdminFocusField::RfidTid => {
                    self.rfid_tid_text.pop();
                }
                AdminFocusField::RfidLookupEpc => {
                    self.rfid_lookup_text.pop();
                }
                AdminFocusField::None => {}
            }
            cx.notify();
            return;
        }
        if event.keystroke.key == "enter" && self.focused_field == AdminFocusField::RfidLookupEpc {
            self.trigger_lookup_epc(None, window, cx);
            return;
        }
        if let Some(ch) = event.keystroke.key_char.as_deref()
            && !ch.is_empty()
            && ch.chars().all(|c| !c.is_control())
        {
            match self.focused_field {
                AdminFocusField::TokenName => self.token_name_text.push_str(ch),
                AdminFocusField::RfidEpc => self.rfid_epc_text.push_str(ch),
                AdminFocusField::RfidTid => self.rfid_tid_text.push_str(ch),
                AdminFocusField::RfidLookupEpc => self.rfid_lookup_text.push_str(ch),
                AdminFocusField::None => {}
            }
            cx.notify();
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

    fn render_owner_guard(palette: WarehousePalette) -> gpui::Stateful<gpui::Div> {
        div()
            .id(ElementId::Name("admin-owner-only-denied".into()))
            .debug_selector(|| "admin-owner-only-denied".to_string())
            .p_4()
            .rounded_md()
            .bg(palette.banner_bg)
            .border_1()
            .border_color(palette.banner_border)
            .text_sm()
            .text_color(palette.critical_fg)
            .child("🔒 Solo el propietario (Owner) del almacén puede administrar miembros o tokens de integración. Los roles Member e Integration no tienen acceso.")
    }

    fn render_offline_guard(palette: WarehousePalette) -> gpui::Stateful<gpui::Div> {
        div()
            .id(ElementId::Name("admin-online-required-notice".into()))
            .debug_selector(|| "admin-online-required-notice".to_string())
            .p_3()
            .rounded_md()
            .bg(palette.warning_bg)
            .border_1()
            .border_color(palette.warning_fg)
            .text_sm()
            .text_color(palette.warning_fg)
            .child("▲ Administración online-only: sin conexión con el servidor estas acciones quedan deshabilitadas.")
    }
}

impl Focusable for WorkspaceAdminView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for WorkspaceAdminView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = WarehousePalette::dark();
        let is_owner = self.is_owner();
        let is_online = self.data.is_online;
        let can_manage = self.data.permissions.can_manage();

        let tabs = div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .id(ElementId::Name("admin-tab-members".into()))
                    .min_h(px(QUICK_ACTION_MIN_PX))
                    .px_3()
                    .flex()
                    .items_center()
                    .rounded_md()
                    .bg(if self.active_tab == AdminTab::Members {
                        palette.accent_bg
                    } else {
                        palette.elevated_bg
                    })
                    .text_xs()
                    .text_color(if self.active_tab == AdminTab::Members {
                        palette.accent_fg
                    } else {
                        palette.text_primary
                    })
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.select_tab(AdminTab::Members, cx);
                    }))
                    .child("👥 Miembros RBAC"),
            )
            .child(
                div()
                    .id(ElementId::Name("admin-tab-tokens".into()))
                    .min_h(px(QUICK_ACTION_MIN_PX))
                    .px_3()
                    .flex()
                    .items_center()
                    .rounded_md()
                    .bg(if self.active_tab == AdminTab::Tokens {
                        palette.accent_bg
                    } else {
                        palette.elevated_bg
                    })
                    .text_xs()
                    .text_color(if self.active_tab == AdminTab::Tokens {
                        palette.accent_fg
                    } else {
                        palette.text_primary
                    })
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.select_tab(AdminTab::Tokens, cx);
                    }))
                    .child("🔑 Tokens de integración"),
            )
            .child(
                div()
                    .id(ElementId::Name("admin-tab-rfid".into()))
                    .min_h(px(QUICK_ACTION_MIN_PX))
                    .px_3()
                    .flex()
                    .items_center()
                    .rounded_md()
                    .bg(if self.active_tab == AdminTab::RfidTags {
                        palette.accent_bg
                    } else {
                        palette.elevated_bg
                    })
                    .text_xs()
                    .text_color(if self.active_tab == AdminTab::RfidTags {
                        palette.accent_fg
                    } else {
                        palette.text_primary
                    })
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.select_tab(AdminTab::RfidTags, cx);
                    }))
                    .child("📡 Etiquetas RFID"),
            );

        let body = match self.active_tab {
            AdminTab::Members => {
                if !is_owner {
                    Self::render_owner_guard(palette).into_any_element()
                } else {
                    let mut panel = div().flex().flex_col().gap_3();
                    if !is_online {
                        panel = panel.child(Self::render_offline_guard(palette));
                    } else {
                        panel = panel.child(
                            div().flex().child(
                                div()
                                    .id(ElementId::Name("admin-refresh-members".into()))
                                    .min_h(px(QUICK_ACTION_MIN_PX))
                                    .px_3()
                                    .flex()
                                    .items_center()
                                    .rounded_md()
                                    .bg(palette.accent_bg)
                                    .text_xs()
                                    .text_color(palette.accent_fg)
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        if let Some(cb) = &this.on_load_members {
                                            cb(window, cx);
                                        }
                                    }))
                                    .child("↻ Cargar miembros"),
                            ),
                        );
                    }

                    for (idx, member) in self.data.members.iter().enumerate() {
                        let uid = member.user_id;
                        let perms = member.permissions;
                        let role_label = match member.role {
                            WorkspaceRole::Owner => "Propietario",
                            WorkspaceRole::Member => "Miembro",
                            WorkspaceRole::Integration => "Integración",
                        };
                        let mut row = div()
                            .id(ElementId::Name(format!("admin-member-row-{idx}").into()))
                            .p_3()
                            .rounded_md()
                            .bg(palette.surface_bg)
                            .border_1()
                            .border_color(palette.border_subtle)
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .child(
                                        div().text_sm().text_color(palette.text_primary).child(
                                            format!(
                                                "{} ({}) · {}",
                                                member.full_name, member.email, role_label
                                            ),
                                        ),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_features(tabular_nums())
                                            .text_color(palette.text_muted)
                                            .child(format!(
                                                "v{} · estado {}",
                                                member.version, member.status
                                            )),
                                    ),
                            );

                        if is_online {
                            let toggles = [
                                ("read", "inventory_read", perms.can_read()),
                                ("use", "inventory_use", perms.can_use()),
                                ("manage", "inventory_manage", perms.can_manage()),
                                ("analytics", "analytics_read", perms.can_read_analytics()),
                            ];
                            let mut btn_row = div().flex().items_center().gap_2();
                            for (slug, field, active) in toggles {
                                btn_row = btn_row.child(
                                    div()
                                        .id(ElementId::Name(
                                            format!("admin-perm-{idx}-{slug}").into(),
                                        ))
                                        .min_h(px(QUICK_ACTION_MIN_PX))
                                        .px_2()
                                        .flex()
                                        .items_center()
                                        .rounded_sm()
                                        .bg(if active {
                                            palette.ok_bg
                                        } else {
                                            palette.elevated_bg
                                        })
                                        .text_xs()
                                        .text_color(if active {
                                            palette.ok_fg
                                        } else {
                                            palette.text_muted
                                        })
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.trigger_toggle_member_permission(
                                                uid, field, window, cx,
                                            );
                                        }))
                                        .child(format!(
                                            "{} {slug}",
                                            if active { "✓" } else { "○" }
                                        )),
                                );
                            }
                            row = row.child(btn_row);
                        }
                        panel = panel.child(row);
                    }
                    panel.into_any_element()
                }
            }
            AdminTab::Tokens => {
                if !is_owner {
                    Self::render_owner_guard(palette).into_any_element()
                } else {
                    let mut panel = div().flex().flex_col().gap_3();
                    if !is_online {
                        panel = panel.child(Self::render_offline_guard(palette));
                    }

                    if let Some(created) = &self.created_token {
                        panel = panel.child(
                            div()
                                .id(ElementId::Name("admin-token-once-banner".into()))
                                .debug_selector(|| "admin-token-once-banner".to_string())
                                .p_3()
                                .rounded_md()
                                .bg(palette.ok_bg)
                                .border_1()
                                .border_color(palette.ok_fg)
                                .flex()
                                .flex_col()
                                .gap_2()
                                .child(div().text_sm().text_color(palette.ok_fg).child(format!(
                                    "🔑 Token creado «{}» (se muestra UNA sola vez — prefijo {}):",
                                    created.name, created.token_prefix
                                )))
                                .child(
                                    div()
                                        .id(ElementId::Name("admin-token-plaintext".into()))
                                        .text_xs()
                                        .text_color(palette.text_primary)
                                        .child(created.token.clone()),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .gap_2()
                                        .child(
                                            div()
                                                .id(ElementId::Name("admin-copy-token-btn".into()))
                                                .debug_selector(|| {
                                                    "admin-copy-token-btn".to_string()
                                                })
                                                .min_h(px(QUICK_ACTION_MIN_PX))
                                                .px_3()
                                                .flex()
                                                .items_center()
                                                .rounded_md()
                                                .bg(palette.accent_bg)
                                                .text_xs()
                                                .text_color(palette.accent_fg)
                                                .cursor_pointer()
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.copy_created_token(cx);
                                                }))
                                                .child("📋 Copiar token"),
                                        )
                                        .child(
                                            div()
                                                .id(ElementId::Name(
                                                    "admin-dismiss-token-btn".into(),
                                                ))
                                                .debug_selector(|| {
                                                    "admin-dismiss-token-btn".to_string()
                                                })
                                                .min_h(px(QUICK_ACTION_MIN_PX))
                                                .px_3()
                                                .flex()
                                                .items_center()
                                                .rounded_md()
                                                .bg(palette.elevated_bg)
                                                .text_xs()
                                                .text_color(palette.text_primary)
                                                .cursor_pointer()
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.dismiss_created_token(cx);
                                                }))
                                                .child("✕ Ocultar secreto"),
                                        ),
                                ),
                        );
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
                            scope_row = scope_row.child(
                                div()
                                    .id(ElementId::Name(
                                        format!("admin-scope-{}", sc.replace(':', "-")).into(),
                                    ))
                                    .min_h(px(QUICK_ACTION_MIN_PX))
                                    .px_2()
                                    .flex()
                                    .items_center()
                                    .rounded_sm()
                                    .bg(if active {
                                        palette.accent_bg
                                    } else {
                                        palette.elevated_bg
                                    })
                                    .text_xs()
                                    .text_color(if active {
                                        palette.accent_fg
                                    } else {
                                        palette.text_primary
                                    })
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.toggle_scope(sc, cx);
                                    }))
                                    .child(format!("{} {sc}", if active { "✓" } else { "○" })),
                            );
                        }

                        panel = panel.child(
                            div()
                                .p_3()
                                .rounded_md()
                                .bg(palette.surface_bg)
                                .border_1()
                                .border_color(palette.border_subtle)
                                .flex()
                                .flex_col()
                                .gap_2()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            div()
                                                .id(ElementId::Name("admin-token-name-input".into()))
                                                .flex_1()
                                                .min_h(px(QUICK_ACTION_MIN_PX))
                                                .px_3()
                                                .flex()
                                                .items_center()
                                                .rounded_sm()
                                                .bg(palette.elevated_bg)
                                                .border_1()
                                                .border_color(
                                                    if self.focused_field
                                                        == AdminFocusField::TokenName
                                                    {
                                                        palette.border_active
                                                    } else {
                                                        palette.border_subtle
                                                    },
                                                )
                                                .text_xs()
                                                .text_color(palette.text_primary)
                                                .cursor_pointer()
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.focus_field(AdminFocusField::TokenName, cx);
                                                    this.focus_handle.focus(window, cx);
                                                }))
                                                .child(if self.token_name_text.is_empty() {
                                                    "Nombre del token (ej. Arco UHF Muelle)"
                                                        .to_string()
                                                } else {
                                                    self.token_name_text.clone()
                                                }),
                                        )
                                        .child(
                                            div()
                                                .id(ElementId::Name("admin-create-token-btn".into()))
                                                .debug_selector(|| {
                                                    "admin-create-token-btn".to_string()
                                                })
                                                .min_h(px(QUICK_ACTION_MIN_PX))
                                                .px_3()
                                                .flex()
                                                .items_center()
                                                .rounded_md()
                                                .bg(palette.accent_bg)
                                                .text_xs()
                                                .text_color(palette.accent_fg)
                                                .cursor_pointer()
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.trigger_create_token(window, cx);
                                                }))
                                                .child("+ Crear token"),
                                        )
                                        .child(
                                            div()
                                                .id(ElementId::Name(
                                                    "admin-refresh-tokens-btn".into(),
                                                ))
                                                .min_h(px(QUICK_ACTION_MIN_PX))
                                                .px_3()
                                                .flex()
                                                .items_center()
                                                .rounded_md()
                                                .bg(palette.elevated_bg)
                                                .text_xs()
                                                .text_color(palette.text_primary)
                                                .cursor_pointer()
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    if let Some(cb) = &this.on_load_tokens {
                                                        cb(window, cx);
                                                    }
                                                }))
                                                .child("↻ Listar"),
                                        ),
                                )
                                .child(scope_row),
                        );
                    }

                    for (idx, tok) in self.data.tokens.iter().enumerate() {
                        let tok_id = tok.id;
                        panel = panel.child(
                            div()
                                .id(ElementId::Name(format!("admin-token-row-{idx}").into()))
                                .p_3()
                                .rounded_md()
                                .bg(palette.surface_bg)
                                .border_1()
                                .border_color(palette.border_subtle)
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_3()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(palette.text_primary)
                                                .child(format!(
                                                    "{} · {}… · [{}]",
                                                    tok.name,
                                                    tok.token_prefix,
                                                    tok.scopes.join(", "),
                                                )),
                                        )
                                        .child(
                                            div()
                                                .px_2()
                                                .py_0p5()
                                                .rounded_sm()
                                                .bg(if tok.status == "active" {
                                                    palette.ok_bg
                                                } else {
                                                    palette.critical_bg
                                                })
                                                .text_xs()
                                                .text_color(if tok.status == "active" {
                                                    palette.ok_fg
                                                } else {
                                                    palette.critical_fg
                                                })
                                                .child(if tok.status == "active" {
                                                    "✓ Activo".to_string()
                                                } else {
                                                    format!("⊘ {}", tok.status)
                                                }),
                                        ),
                                )
                                .when(is_online && tok.status == "active", |row| {
                                    row.child(
                                        div()
                                            .id(ElementId::Name(
                                                format!("admin-revoke-token-{idx}").into(),
                                            ))
                                            .min_h(px(QUICK_ACTION_MIN_PX))
                                            .px_3()
                                            .flex()
                                            .items_center()
                                            .rounded_md()
                                            .bg(palette.critical_bg)
                                            .text_xs()
                                            .text_color(palette.critical_fg)
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.trigger_revoke_token(tok_id, window, cx);
                                            }))
                                            .child("✕ Revocar"),
                                    )
                                }),
                        );
                    }
                    panel.into_any_element()
                }
            }
            AdminTab::RfidTags => {
                if !is_owner {
                    Self::render_owner_guard(palette).into_any_element()
                } else {
                    let mut panel = div().flex().flex_col().gap_3();

                // Online EPC Lookup (`GET /v1/rfid/tags/{epc}`)
                panel = panel.child(
                    div()
                        .p_3()
                        .rounded_md()
                        .bg(palette.surface_bg)
                        .border_1()
                        .border_color(palette.border_subtle)
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            div()
                                .text_sm()
                                .text_color(palette.text_primary)
                                .child("Búsqueda rápida por EPC en servidor (solo online)"),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .id(ElementId::Name("admin-epc-lookup-input".into()))
                                        .flex_1()
                                        .min_h(px(QUICK_ACTION_MIN_PX))
                                        .px_3()
                                        .flex()
                                        .items_center()
                                        .rounded_sm()
                                        .bg(palette.elevated_bg)
                                        .border_1()
                                        .border_color(
                                            if self.focused_field == AdminFocusField::RfidLookupEpc
                                            {
                                                palette.border_active
                                            } else {
                                                palette.border_subtle
                                            },
                                        )
                                        .text_xs()
                                        .text_color(palette.text_primary)
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.focus_field(AdminFocusField::RfidLookupEpc, cx);
                                            this.focus_handle.focus(window, cx);
                                        }))
                                        .child(if self.rfid_lookup_text.is_empty() {
                                            "EPC a consultar en /v1/rfid/tags/{epc}".to_string()
                                        } else {
                                            self.rfid_lookup_text.clone()
                                        }),
                                )
                                .child(
                                    div()
                                        .id(ElementId::Name("admin-epc-lookup-btn".into()))
                                        .debug_selector(|| "admin-epc-lookup-btn".to_string())
                                        .min_h(px(QUICK_ACTION_MIN_PX))
                                        .px_3()
                                        .flex()
                                        .items_center()
                                        .rounded_md()
                                        .bg(if is_online {
                                            palette.accent_bg
                                        } else {
                                            palette.elevated_bg
                                        })
                                        .text_xs()
                                        .text_color(if is_online {
                                            palette.accent_fg
                                        } else {
                                            palette.text_muted
                                        })
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.trigger_lookup_epc(None, window, cx);
                                        }))
                                        .child("⌕ Buscar EPC online"),
                                ),
                        )
                        .when_some(self.data.online_epc_result.clone(), |box_div, res| {
                            box_div.child(match res {
                                Ok(tag) => div()
                                    .id(ElementId::Name("admin-epc-lookup-ok".into()))
                                    .debug_selector(|| "admin-epc-lookup-ok".to_string())
                                    .text_xs()
                                    .font_features(tabular_nums())
                                    .text_color(palette.ok_fg)
                                    .child(format!(
                                        "✓ EPC {} · {} / {} · v{} · {}",
                                        tag.epc,
                                        tag_type_label(tag.tag_type),
                                        target_type_label(tag.target_type),
                                        tag.version,
                                        tag_status_label(tag.status),
                                    )),
                                Err(err) => div()
                                    .id(ElementId::Name("admin-epc-lookup-err".into()))
                                    .debug_selector(|| "admin-epc-lookup-err".to_string())
                                    .text_xs()
                                    .text_color(palette.critical_fg)
                                    .child(format!("▲ {err}")),
                            })
                        }),
                );

                // Offline CRUD (`RegisterRfidTag` / `UpdateRfidTag`)
                if can_manage {
                    panel = panel.child(
                        div()
                            .p_3()
                            .rounded_md()
                            .bg(palette.surface_bg)
                            .border_1()
                            .border_color(palette.border_subtle)
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(div().text_sm().text_color(palette.text_primary).child(
                                if self.editing_tag_id.is_some() {
                                    "Editar etiqueta RFID (cola offline)"
                                } else {
                                    "Registrar etiqueta RFID (cola offline)"
                                },
                            ))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .id(ElementId::Name("admin-rfid-epc-input".into()))
                                            .debug_selector(|| "admin-rfid-epc-input".to_string())
                                            .flex_1()
                                            .min_h(px(QUICK_ACTION_MIN_PX))
                                            .px_3()
                                            .flex()
                                            .items_center()
                                            .rounded_sm()
                                            .border_1()
                                            .border_color(
                                                if self.focused_field == AdminFocusField::RfidEpc {
                                                    palette.border_active
                                                } else {
                                                    palette.border_subtle
                                                },
                                            )
                                            .bg(palette.elevated_bg)
                                            .text_xs()
                                            .text_color(palette.text_primary)
                                            .cursor_pointer()
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.focus_field(AdminFocusField::RfidEpc, cx);
                                                this.focus_handle.focus(window, cx);
                                            }))
                                            .child(if self.rfid_epc_text.is_empty() {
                                                "EPC (ej. E280117000000201)".to_string()
                                            } else {
                                                self.rfid_epc_text.clone()
                                            }),
                                    )
                                    .child(
                                        div()
                                            .id(ElementId::Name("admin-rfid-save-btn".into()))
                                            .debug_selector(|| "admin-rfid-save-btn".to_string())
                                            .min_h(px(QUICK_ACTION_MIN_PX))
                                            .px_3()
                                            .flex()
                                            .items_center()
                                            .rounded_md()
                                            .bg(palette.accent_bg)
                                            .text_xs()
                                            .text_color(palette.accent_fg)
                                            .cursor_pointer()
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.trigger_save_rfid_tag(window, cx);
                                            }))
                                            .child(if self.editing_tag_id.is_some() {
                                                "Guardar cambios RFID"
                                            } else {
                                                "+ Registrar etiqueta"
                                            }),
                                    ),
                            ),
                    );
                }

                for (idx, tag) in self.data.rfid_tags.iter().enumerate() {
                    let tag_id = tag.id;
                    panel = panel.child(
                        div()
                            .id(ElementId::Name(format!("admin-rfid-row-{idx}").into()))
                            .p_2()
                            .rounded_sm()
                            .bg(palette.surface_bg)
                            .border_1()
                            .border_color(palette.border_subtle)
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .font_features(tabular_nums())
                                    .text_color(palette.text_primary)
                                    .child(format!(
                                        "📡 {} · {}/{} · {} · v{}",
                                        tag.epc,
                                        tag_type_label(tag.tag_type),
                                        target_type_label(tag.target_type),
                                        tag_status_label(tag.status),
                                        tag.version
                                    )),
                            )
                            .when(can_manage, |row| {
                                row.child(
                                    div()
                                        .id(ElementId::Name(
                                            format!("admin-rfid-edit-{idx}").into(),
                                        ))
                                        .min_h(px(QUICK_ACTION_MIN_PX))
                                        .px_2()
                                        .flex()
                                        .items_center()
                                        .rounded_sm()
                                        .bg(palette.elevated_bg)
                                        .text_xs()
                                        .text_color(palette.text_primary)
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.select_rfid_for_edit(tag_id, cx);
                                        }))
                                        .child("Editar"),
                                )
                            }),
                    );
                }
                panel.into_any_element()
                }
            }
        };

        div()
            .id(ElementId::Name("workspace-admin-root".into()))
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_key_down))
            .size_full()
            .p_4()
            .flex()
            .flex_col()
            .gap_3()
            .bg(palette.app_bg)
            .child(
                div()
                    .text_lg()
                    .text_color(palette.text_primary)
                    .child("Administración y RFID"),
            )
            .child(tabs)
            .when_some(self.data.online_error.clone(), |root, err| {
                root.child(
                    div()
                        .id(ElementId::Name("admin-online-error".into()))
                        .debug_selector(|| "admin-online-error".to_string())
                        .p_2()
                        .rounded_md()
                        .bg(palette.banner_bg)
                        .border_1()
                        .border_color(palette.banner_border)
                        .text_xs()
                        .text_color(palette.critical_fg)
                        .child(format!("▲ {err}")),
                )
            })
            .when_some(self.feedback.clone(), |root, msg| {
                root.child(
                    div()
                        .id(ElementId::Name("admin-feedback".into()))
                        .p_2()
                        .rounded_md()
                        .bg(palette.elevated_bg)
                        .border_1()
                        .border_color(palette.border_active)
                        .text_xs()
                        .text_color(palette.text_primary)
                        .child(msg),
                )
            })
            .child(body)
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

fn tag_status_label(s: RfidTagStatus) -> &'static str {
    match s {
        RfidTagStatus::Active => "✓ Activa",
        RfidTagStatus::Dispatched => "→ Despachada",
        RfidTagStatus::Detached => "○ Desvinculada",
        RfidTagStatus::Damaged => "✕ Dañada",
        RfidTagStatus::Lost => "▲ Perdida",
    }
}
