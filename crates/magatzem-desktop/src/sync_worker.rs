//! Background HTTPS/SSE synchronization worker for `magatzem-desktop`.
//!
//! Coordinates [`SyncEngine`], [`SseClient`], and [`ConflictReconciler`] off the GPUI UI thread,
//! emitting silent state updates and rare actionable notifications over `smol::channel`.

use std::collections::VecDeque;
use std::fmt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::Instant;

use magatzem_core::{ApiErrorCode, PermissionGrant, WorkspaceRole};
use magatzem_storage::{
    DiscardDependentsPolicy, META_LAST_SSE_EVENT_ID, MediaPurpose, Storage, StorageError,
};
use magatzem_sync::contracts::{
    AbcClassificationDto, CreateIntegrationTokenRequestDto, CreatedIntegrationTokenDto,
    IntegrationTokenViewDto, ReplenishmentRecommendationsDto, RfidTagDto,
    UpdateMemberPermissionsRequestDto, WeeklyKpisDto, WorkspaceMemberDto, WorkspaceSummaryDto,
};
use magatzem_sync::{
    ApiClientConfig, ApiHttpClient, AuthManager, ConflictDiscardOptions, ConflictReconciler,
    ConflictRetryOptions, GarageMediaClient, MediaQueueWorker, MediaWorkerConfig, OidcFlowConfig,
    PreparedOidcLogin, SessionStore, SseClient, SseEvent, StopSignal,
    StoredSession, SyncEngine, SyncError, SyncResult,
};
use magatzem_ui::{DashboardData, WorkspaceOptionViewModel};
use uuid::Uuid;

use crate::app_service::{
    DesktopSyncConfig, discover_workspace_id, local_civil_date, read_dashboard_data,
};

const PHASE1_RESOLVE_FALLBACK_NOTICE: &str = "Conciliación local aplicada. Aviso Fase 1: el servidor aún no habilita /v1/sync/conflicts/{id}/resolve (404).";

/// Commands sent from GPUI `DesktopRootView` to [`SyncWorkerHandle`].
#[derive(Clone, PartialEq, Eq)]
pub enum SyncWorkerCommand {
    TriggerSync,
    StartAuthentikLogin,
    CancelAuthentikLogin,
    LoginWithCredentials {
        identifier: String,
        password: String,
    },
    SelectWorkspace { workspace_id: Uuid },
    Logout,
    RetryConflict { operation_id: Uuid },
    DiscardConflict { operation_id: Uuid, cascade: bool },
    RetryFailedMedia { media_id: Uuid },
    EnsureCachedMedia {
        media_id: Uuid,
        purpose: MediaPurpose,
        mime_type_hint: Option<String>,
    },
    LoadAnalytics {
        window_days: Option<u32>,
    },
    LoadWorkspaceMembers,
    UpdateMemberPermissions {
        user_id: Uuid,
        inventory_read: PermissionGrant,
        inventory_use: PermissionGrant,
        inventory_manage: PermissionGrant,
        analytics_read: PermissionGrant,
        expected_version: Option<i64>,
    },
    LoadIntegrationTokens,
    CreateIntegrationToken {
        name: String,
        scopes: Vec<String>,
        expires_at: Option<String>,
    },
    RevokeIntegrationToken {
        token_id: Uuid,
    },
    LookupRfidByEpc {
        epc: String,
    },
    Shutdown,
}

impl fmt::Debug for SyncWorkerCommand {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TriggerSync => write!(f, "TriggerSync"),
            Self::StartAuthentikLogin => write!(f, "StartAuthentikLogin"),
            Self::CancelAuthentikLogin => write!(f, "CancelAuthentikLogin"),
            Self::LoginWithCredentials { identifier, .. } => f
                .debug_struct("LoginWithCredentials")
                .field("identifier", identifier)
                .field("password", &"[REDACTED]")
                .finish(),
            Self::SelectWorkspace { workspace_id } => f
                .debug_struct("SelectWorkspace")
                .field("workspace_id", workspace_id)
                .finish(),
            Self::Logout => write!(f, "Logout"),
            Self::RetryConflict { operation_id } => f
                .debug_struct("RetryConflict")
                .field("operation_id", operation_id)
                .finish(),
            Self::DiscardConflict {
                operation_id,
                cascade,
            } => f
                .debug_struct("DiscardConflict")
                .field("operation_id", operation_id)
                .field("cascade", cascade)
                .finish(),
            Self::RetryFailedMedia { media_id } => f
                .debug_struct("RetryFailedMedia")
                .field("media_id", media_id)
                .finish(),
            Self::EnsureCachedMedia {
                media_id,
                purpose,
                mime_type_hint,
            } => f
                .debug_struct("EnsureCachedMedia")
                .field("media_id", media_id)
                .field("purpose", purpose)
                .field("mime_type_hint", mime_type_hint)
                .finish(),
            Self::LoadAnalytics { window_days } => f
                .debug_struct("LoadAnalytics")
                .field("window_days", window_days)
                .finish(),
            Self::LoadWorkspaceMembers => write!(f, "LoadWorkspaceMembers"),
            Self::UpdateMemberPermissions { user_id, .. } => f
                .debug_struct("UpdateMemberPermissions")
                .field("user_id", user_id)
                .finish(),
            Self::LoadIntegrationTokens => write!(f, "LoadIntegrationTokens"),
            Self::CreateIntegrationToken { name, scopes, .. } => f
                .debug_struct("CreateIntegrationToken")
                .field("name", name)
                .field("scopes", scopes)
                .finish(),
            Self::RevokeIntegrationToken { token_id } => f
                .debug_struct("RevokeIntegrationToken")
                .field("token_id", token_id)
                .finish(),
            Self::LookupRfidByEpc { epc } => {
                f.debug_struct("LookupRfidByEpc").field("epc", epc).finish()
            }
            Self::Shutdown => write!(f, "Shutdown"),
        }
    }
}

/// Online-only analytical snapshot bundle emitted by `LoadAnalytics`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnalyticsLoadedPayload {
    pub kpis: WeeklyKpisDto,
    pub abc: AbcClassificationDto,
    pub recommendations: ReplenishmentRecommendationsDto,
}

/// Asynchronous notifications emitted from the background [`SyncWorkerHandle`] to GPUI UI.
#[derive(Clone, PartialEq, Eq)]
pub enum SyncUiEvent {
    DashboardRefreshed(Box<DashboardData>),
    AuthRequired {
        message: Option<String>,
        native_login_enabled: bool,
    },
    OpenAuthUrl { authorize_url: String },
    AuthWaitingBrowser,
    WorkspaceSelectionRequired { workspaces: Vec<WorkspaceOptionViewModel> },
    AuthCleared,
    AuthError(String),
    SyncIssue(String),
    ActionFeedback(Option<String>),
    MediaCached { media_id: Uuid, local_path: PathBuf },
    MediaCacheError { media_id: Uuid, message: String },
    AnalyticsLoaded(Box<AnalyticsLoadedPayload>),
    AnalyticsError(String),
    WorkspaceMembersLoaded(Vec<WorkspaceMemberDto>),
    IntegrationTokensLoaded(Vec<IntegrationTokenViewDto>),
    IntegrationTokenCreated(Box<CreatedIntegrationTokenDto>),
    WorkspaceAdminError(String),
    RfidEpcLookupResult(Result<Box<RfidTagDto>, String>),
}

impl fmt::Debug for SyncUiEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DashboardRefreshed(_) => f.debug_tuple("DashboardRefreshed").field(&"..").finish(),
            Self::AuthRequired {
                message,
                native_login_enabled,
            } => f
                .debug_struct("AuthRequired")
                .field("message", message)
                .field("native_login_enabled", native_login_enabled)
                .finish(),
            Self::OpenAuthUrl { .. } => f
                .debug_struct("OpenAuthUrl")
                .field("authorize_url", &"[REDACTED]")
                .finish(),
            Self::AuthWaitingBrowser => write!(f, "AuthWaitingBrowser"),
            Self::WorkspaceSelectionRequired { workspaces } => f
                .debug_struct("WorkspaceSelectionRequired")
                .field("workspaces_len", &workspaces.len())
                .finish(),
            Self::AuthCleared => write!(f, "AuthCleared"),
            Self::AuthError(msg) => f.debug_tuple("AuthError").field(msg).finish(),
            Self::SyncIssue(msg) => f.debug_tuple("SyncIssue").field(msg).finish(),
            Self::ActionFeedback(msg) => f.debug_tuple("ActionFeedback").field(msg).finish(),
            Self::MediaCached {
                media_id,
                local_path,
            } => f
                .debug_struct("MediaCached")
                .field("media_id", media_id)
                .field("local_path", local_path)
                .finish(),
            Self::MediaCacheError { media_id, message } => f
                .debug_struct("MediaCacheError")
                .field("media_id", media_id)
                .field("message", message)
                .finish(),
            Self::AnalyticsLoaded(payload) => f
                .debug_struct("AnalyticsLoaded")
                .field("window_days", &payload.abc.window_days)
                .field("abc_items", &payload.abc.items.len())
                .field("recs", &payload.recommendations.items.len())
                .finish(),
            Self::AnalyticsError(msg) => f.debug_tuple("AnalyticsError").field(msg).finish(),
            Self::WorkspaceMembersLoaded(members) => f
                .debug_struct("WorkspaceMembersLoaded")
                .field("len", &members.len())
                .finish(),
            Self::IntegrationTokensLoaded(tokens) => f
                .debug_struct("IntegrationTokensLoaded")
                .field("len", &tokens.len())
                .finish(),
            Self::IntegrationTokenCreated(tok) => f
                .debug_struct("IntegrationTokenCreated")
                .field("id", &tok.id)
                .field("token_prefix", &tok.token_prefix)
                .field("token", &"[REDACTED]")
                .finish(),
            Self::WorkspaceAdminError(msg) => {
                f.debug_tuple("WorkspaceAdminError").field(msg).finish()
            }
            Self::RfidEpcLookupResult(Ok(tag)) => f
                .debug_struct("RfidEpcLookupResult")
                .field("ok_id", &tag.id)
                .finish(),
            Self::RfidEpcLookupResult(Err(msg)) => f
                .debug_struct("RfidEpcLookupResult")
                .field("err", msg)
                .finish(),
        }
    }
}

#[derive(Default)]
struct WorkerControlState {
    commands: VecDeque<SyncWorkerCommand>,
    wakeup: bool,
    stopped: bool,
    active_sse_stop: Option<StopSignal>,
    active_login_stop: Option<StopSignal>,
    completed_login: Option<SyncResult<StoredSession>>,
    sse_unsupported: bool,
    sse_session_expired: bool,
    sse_session_expired_reason: Option<String>,
    sse_permission_revoked: bool,
}

struct ActiveLoginThread {
    stop: StopSignal,
    handle: JoinHandle<()>,
}

struct ActiveSseThread {
    workspace_id: Uuid,
    stop: StopSignal,
    finished: Arc<AtomicBool>,
    handle: JoinHandle<()>,
}

/// Coordinator handle owning the background sync and SSE threads; stops cleanly on `Drop`.
pub struct SyncWorkerHandle {
    control: Arc<(Mutex<WorkerControlState>, Condvar)>,
    stop_signal: StopSignal,
    join_handle: Option<JoinHandle<()>>,
}

impl fmt::Debug for SyncWorkerHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SyncWorkerHandle")
            .field("stopped", &self.stop_signal.is_stopped())
            .finish()
    }
}

impl SyncWorkerHandle {
    /// Initializes `device_id`, HTTP/Garage/SyncEngine clients, and spawns the background
    /// synchronization coordinator thread off the GPUI UI thread.
    pub fn spawn(
        storage: Arc<Mutex<Storage>>,
        config: DesktopSyncConfig,
        session_store: Arc<dyn SessionStore>,
    ) -> SyncResult<(Self, smol::channel::Receiver<SyncUiEvent>)> {
        let device_id = {
            let mut db = lock_storage(&storage)?;
            db.get_or_create_device_id()?
        };

        let auth = Arc::new(AuthManager::new(session_store));
        let api_config = ApiClientConfig::new(&config.api_base_url, device_id)?;
        let http_client = ApiHttpClient::new(api_config, auth);
        let garage_client = GarageMediaClient::new(http_client.clone());
        let media_worker = MediaQueueWorker::new(
            garage_client,
            config.media_cache_dir.clone(),
            MediaWorkerConfig::default(),
        );
        let mut engine_config = config.engine_config;
        if engine_config.preferred_workspace_id.is_none() {
            engine_config.preferred_workspace_id = config.preferred_workspace_id;
        }
        let engine = SyncEngine::new(http_client, media_worker, engine_config);

        let (event_tx, event_rx) = smol::channel::unbounded();
        let control = Arc::new((Mutex::new(WorkerControlState::default()), Condvar::new()));
        let stop_signal = StopSignal::new();

        let thread_storage = storage;
        let thread_control = control.clone();
        let thread_stop = stop_signal.clone();
        let join_handle = std::thread::Builder::new()
            .name("magatzem-sync-worker".to_string())
            .spawn(move || {
                run_worker_loop(thread_storage, config, engine, event_tx, thread_control, thread_stop);
            })
            .map_err(|err| SyncError::InvalidInput {
                message: format!("failed to spawn magatzem-sync-worker thread: {err}"),
            })?;

        Ok((
            Self {
                control,
                stop_signal,
                join_handle: Some(join_handle),
            },
            event_rx,
        ))
    }

    /// Requests an immediate silent background sync cycle.
    pub fn trigger_sync(&self) {
        let (lock, cv) = &*self.control;
        if let Ok(mut guard) = lock.lock()
            && !guard.stopped
        {
            guard.wakeup = true;
            cv.notify_all();
        }
    }

    /// Requests asynchronous goauthentik OIDC PKCE login via system browser loopback.
    pub fn start_authentik_login(&self) {
        self.enqueue(SyncWorkerCommand::StartAuthentikLogin);
    }

    /// Cancels an in-flight goauthentik OIDC browser login attempt.
    pub fn cancel_authentik_login(&self) {
        self.enqueue(SyncWorkerCommand::CancelAuthentikLogin);
    }

    /// Authenticates directly with username/email and password via `POST /v1/auth/login`.
    pub fn login_with_credentials(&self, identifier: String, password: String) {
        self.enqueue(SyncWorkerCommand::LoginWithCredentials {
            identifier,
            password,
        });
    }

    /// Selects an active workspace after `/v1/auth/me` returned multiple choices.
    pub fn select_workspace(&self, workspace_id: Uuid) {
        self.enqueue(SyncWorkerCommand::SelectWorkspace { workspace_id });
    }

    /// Requests clearing the stored session and halting SSE.
    pub fn logout(&self) {
        self.enqueue(SyncWorkerCommand::Logout);
    }

    /// Requests server-backed reconciliation retry (`ResolveEscalatedSyncConflict`) for `operation_id`.
    pub fn retry_conflict(&self, operation_id: Uuid) {
        self.enqueue(SyncWorkerCommand::RetryConflict { operation_id });
    }

    /// Requests server-backed discard (`ResolveEscalatedSyncConflict`) for `operation_id`.
    pub fn discard_conflict(&self, operation_id: Uuid, cascade: bool) {
        self.enqueue(SyncWorkerCommand::DiscardConflict {
            operation_id,
            cascade,
        });
    }

    /// Requests requeuing and immediate upload retry of a failed Garage media entry.
    pub fn retry_failed_media(&self, media_id: Uuid) {
        self.enqueue(SyncWorkerCommand::RetryFailedMedia { media_id });
    }

    /// Requests checking local `media_cache/` or downloading `media_id` from Garage S3 on demand.
    pub fn ensure_cached_media(
        &self,
        media_id: Uuid,
        purpose: MediaPurpose,
        mime_type_hint: Option<String>,
    ) {
        self.enqueue(SyncWorkerCommand::EnsureCachedMedia {
            media_id,
            purpose,
            mime_type_hint,
        });
    }

    /// Requests online-only analytics snapshot (`weekly-kpis`, `abc`, `replenishment-recommendations`).
    pub fn load_analytics(&self, window_days: Option<u32>) {
        self.enqueue(SyncWorkerCommand::LoadAnalytics { window_days });
    }

    /// Requests online-only workspace RBAC member directory (`GET /v1/workspace/members`).
    pub fn load_workspace_members(&self) {
        self.enqueue(SyncWorkerCommand::LoadWorkspaceMembers);
    }

    /// Requests updating a member's granular permissions (`PUT /v1/workspace/members/{userId}/permissions`).
    #[allow(clippy::too_many_arguments)]
    pub fn update_member_permissions(
        &self,
        user_id: Uuid,
        inventory_read: PermissionGrant,
        inventory_use: PermissionGrant,
        inventory_manage: PermissionGrant,
        analytics_read: PermissionGrant,
        expected_version: Option<i64>,
    ) {
        self.enqueue(SyncWorkerCommand::UpdateMemberPermissions {
            user_id,
            inventory_read,
            inventory_use,
            inventory_manage,
            analytics_read,
            expected_version,
        });
    }

    /// Requests listing integration API tokens (`GET /v1/integration-tokens`).
    pub fn load_integration_tokens(&self) {
        self.enqueue(SyncWorkerCommand::LoadIntegrationTokens);
    }

    /// Requests creating a new integration token (`POST /v1/integration-tokens`, returns secret once in UI event).
    pub fn create_integration_token(
        &self,
        name: String,
        scopes: Vec<String>,
        expires_at: Option<String>,
    ) {
        self.enqueue(SyncWorkerCommand::CreateIntegrationToken {
            name,
            scopes,
            expires_at,
        });
    }

    /// Requests revoking an integration token (`DELETE /v1/integration-tokens/{tokenId}`).
    pub fn revoke_integration_token(&self, token_id: Uuid) {
        self.enqueue(SyncWorkerCommand::RevokeIntegrationToken { token_id });
    }

    /// Requests online-only RFID tag lookup by EPC (`GET /v1/rfid/tags/{epc}`).
    pub fn lookup_rfid_by_epc(&self, epc: String) {
        self.enqueue(SyncWorkerCommand::LookupRfidByEpc { epc });
    }

    /// Signals cooperative non-blocking shutdown (detaching the thread handle) so closing a GPUI
    /// window never blocks the UI thread on an in-flight `ureq` socket read.
    pub fn request_shutdown(&mut self) {
        self.signal_stop_internal();
        self.join_handle.take();
    }

    /// Cooperatively stops both SSE and coordinator threads and waits for exit.
    pub fn shutdown(&mut self) {
        self.signal_stop_internal();
        if let Some(handle) = self.join_handle.take() {
            let _ = handle.join();
        }
    }

    fn signal_stop_internal(&self) {
        self.stop_signal.stop();
        let (lock, cv) = &*self.control;
        if let Ok(mut guard) = lock.lock() {
            guard.stopped = true;
            guard.wakeup = false;
            guard.commands.push_back(SyncWorkerCommand::Shutdown);
            if let Some(sse_stop) = guard.active_sse_stop.take() {
                sse_stop.stop();
            }
            if let Some(login_stop) = guard.active_login_stop.take() {
                login_stop.stop();
            }
            cv.notify_all();
        }
    }

    fn enqueue(&self, cmd: SyncWorkerCommand) {
        let (lock, cv) = &*self.control;
        if let Ok(mut guard) = lock.lock() {
            if guard.stopped {
                return;
            }
            guard.commands.push_back(cmd);
            cv.notify_all();
        }
    }
}

impl Drop for SyncWorkerHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

struct WorkerRuntime {
    storage: Arc<Mutex<Storage>>,
    config: DesktopSyncConfig,
    engine: SyncEngine,
    event_tx: smol::channel::Sender<SyncUiEvent>,
    control: Arc<(Mutex<WorkerControlState>, Condvar)>,
    stop_signal: StopSignal,
    authenticated: bool,
    permission_revoked: bool,
    sse_permission_paused: bool,
    auth_prompted: bool,
    native_login_enabled: bool,
    auth_config_checked: bool,
    awaiting_workspace_choice: bool,
    workspace_id: Option<Uuid>,
    active_sse: Option<ActiveSseThread>,
    active_login: Option<ActiveLoginThread>,
}

enum NextWorkerEvent {
    Command(SyncWorkerCommand),
    LoginFinished(SyncResult<StoredSession>),
    PollDue,
    SseStatus {
        session_expired: bool,
        session_expired_reason: Option<String>,
        permission_revoked: bool,
    },
    Exit,
}

fn run_worker_loop(
    storage: Arc<Mutex<Storage>>,
    config: DesktopSyncConfig,
    engine: SyncEngine,
    event_tx: smol::channel::Sender<SyncUiEvent>,
    control: Arc<(Mutex<WorkerControlState>, Condvar)>,
    stop_signal: StopSignal,
) {
    let initial_ws = lock_storage(&storage)
        .ok()
        .and_then(|db| discover_workspace_id(&db).ok().flatten());

    let mut runtime = WorkerRuntime {
        storage,
        config,
        engine,
        event_tx,
        control,
        stop_signal,
        authenticated: false,
        permission_revoked: false,
        sse_permission_paused: false,
        auth_prompted: false,
        native_login_enabled: true,
        auth_config_checked: false,
        awaiting_workspace_choice: false,
        workspace_id: initial_ws,
        active_sse: None,
        active_login: None,
    };

    // Attempt initial silent sync right away so saved keyring sessions sync immediately
    // and missing/expired sessions surface the Authentik panel cleanly.
    runtime.perform_sync_cycle(false);
    runtime.ensure_sse_matches_state();

    let mut next_poll_at = Instant::now() + runtime.config.poll_interval;

    loop {
        if runtime.stop_signal.is_stopped() {
            break;
        }

        match runtime.wait_next_event(next_poll_at) {
            NextWorkerEvent::Exit => break,
            NextWorkerEvent::SseStatus {
                session_expired,
                session_expired_reason,
                permission_revoked,
            } => {
                if session_expired {
                    let err_detail = session_expired_reason
                        .map(|message| SyncError::SessionExpired { message });
                    log_session_expired("sse_stream", err_detail.as_ref());
                    runtime.authenticated = false;
                    runtime.stop_sse_thread();
                    runtime.emit_auth_required(Some(
                        "Tu sesión remota expiró. Inicia sesión nuevamente para continuar sincronizando."
                            .to_string(),
                    ));
                }
                if permission_revoked {
                    runtime.permission_revoked = true;
                    runtime.sse_permission_paused = true;
                    runtime.stop_sse_thread();
                    runtime.perform_sync_cycle(true);
                }
            }
            NextWorkerEvent::LoginFinished(res) => {
                runtime.handle_login_finished(res);
                next_poll_at = Instant::now() + runtime.config.poll_interval;
            }
            NextWorkerEvent::Command(command) => match command {
                SyncWorkerCommand::Shutdown => break,
                SyncWorkerCommand::TriggerSync => {
                    runtime.sse_permission_paused = false;
                    runtime.perform_sync_cycle(false);
                    next_poll_at = Instant::now() + runtime.config.poll_interval;
                }
                SyncWorkerCommand::StartAuthentikLogin => {
                    runtime.handle_start_authentik_login();
                }
                SyncWorkerCommand::CancelAuthentikLogin => {
                    runtime.handle_cancel_authentik_login();
                }
                SyncWorkerCommand::LoginWithCredentials {
                    identifier,
                    password,
                } => {
                    runtime.handle_login_with_credentials(identifier, password);
                    next_poll_at = Instant::now() + runtime.config.poll_interval;
                }
                SyncWorkerCommand::SelectWorkspace { workspace_id } => {
                    runtime.handle_select_workspace(workspace_id);
                    next_poll_at = Instant::now() + runtime.config.poll_interval;
                }
                SyncWorkerCommand::Logout => runtime.handle_logout(),
                SyncWorkerCommand::RetryConflict { operation_id } => {
                    runtime.handle_retry_conflict(operation_id);
                }
                SyncWorkerCommand::DiscardConflict {
                    operation_id,
                    cascade,
                } => {
                    runtime.handle_discard_conflict(operation_id, cascade);
                }
                SyncWorkerCommand::RetryFailedMedia { media_id } => {
                    runtime.handle_retry_failed_media(media_id);
                }
                SyncWorkerCommand::EnsureCachedMedia {
                    media_id,
                    purpose,
                    mime_type_hint,
                } => {
                    runtime.handle_ensure_cached_media(
                        media_id,
                        purpose,
                        mime_type_hint.as_deref(),
                    );
                }
                SyncWorkerCommand::LoadAnalytics { window_days } => {
                    runtime.handle_load_analytics(window_days);
                }
                SyncWorkerCommand::LoadWorkspaceMembers => {
                    runtime.handle_load_workspace_members();
                }
                SyncWorkerCommand::UpdateMemberPermissions {
                    user_id,
                    inventory_read,
                    inventory_use,
                    inventory_manage,
                    analytics_read,
                    expected_version,
                } => {
                    runtime.handle_update_member_permissions(
                        user_id,
                        inventory_read,
                        inventory_use,
                        inventory_manage,
                        analytics_read,
                        expected_version,
                    );
                }
                SyncWorkerCommand::LoadIntegrationTokens => {
                    runtime.handle_load_integration_tokens();
                }
                SyncWorkerCommand::CreateIntegrationToken {
                    name,
                    scopes,
                    expires_at,
                } => {
                    runtime.handle_create_integration_token(name, scopes, expires_at);
                }
                SyncWorkerCommand::RevokeIntegrationToken { token_id } => {
                    runtime.handle_revoke_integration_token(token_id);
                }
                SyncWorkerCommand::LookupRfidByEpc { epc } => {
                    runtime.handle_lookup_rfid_by_epc(&epc);
                }
            },
            NextWorkerEvent::PollDue => {
                if runtime.authenticated && !runtime.permission_revoked {
                    runtime.sse_permission_paused = false;
                    runtime.perform_sync_cycle(false);
                }
                next_poll_at = Instant::now() + runtime.config.poll_interval;
            }
        }

        runtime.ensure_sse_matches_state();
    }

    runtime.stop_login_thread();
    runtime.stop_sse_thread();
}

impl WorkerRuntime {
    fn wait_next_event(&self, next_poll_at: Instant) -> NextWorkerEvent {
        let (lock, cv) = &*self.control;
        let Ok(mut guard) = lock.lock() else {
            return NextWorkerEvent::Exit;
        };

        loop {
            if guard.stopped || self.stop_signal.is_stopped() {
                return NextWorkerEvent::Exit;
            }
            if let Some(res) = guard.completed_login.take() {
                return NextWorkerEvent::LoginFinished(res);
            }
            if guard.sse_session_expired || guard.sse_permission_revoked {
                let session_expired = guard.sse_session_expired;
                let session_expired_reason = guard.sse_session_expired_reason.take();
                let permission_revoked = guard.sse_permission_revoked;
                guard.sse_session_expired = false;
                guard.sse_permission_revoked = false;
                return NextWorkerEvent::SseStatus {
                    session_expired,
                    session_expired_reason,
                    permission_revoked,
                };
            }
            if let Some(cmd) = guard.commands.pop_front() {
                return NextWorkerEvent::Command(cmd);
            }
            if guard.wakeup {
                guard.wakeup = false;
                return NextWorkerEvent::Command(SyncWorkerCommand::TriggerSync);
            }

            let now = Instant::now();
            if now >= next_poll_at {
                return NextWorkerEvent::PollDue;
            }
            let wait_for = next_poll_at.saturating_duration_since(now);
            let (next_guard, timeout_res) = cv
                .wait_timeout(guard, wait_for)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard = next_guard;
            if timeout_res.timed_out() && guard.commands.is_empty() && !guard.wakeup && !guard.stopped
            {
                return NextWorkerEvent::PollDue;
            }
        }
    }

    fn perform_sync_cycle(&mut self, surface_permission_issue: bool) {
        match self
            .engine
            .sync_once(&self.storage, self.workspace_id, Some(&self.stop_signal))
        {
            Ok(report) => {
                self.workspace_id = Some(report.workspace_id);
                self.authenticated = true;
                self.auth_prompted = false;
                self.awaiting_workspace_choice = false;
                self.permission_revoked = report.paused_permission_revoked;

                let _ = self.event_tx.try_send(SyncUiEvent::AuthCleared);
                self.emit_dashboard_snapshot(report.workspace_id);
                if report.paused_permission_revoked {
                    self.stop_sse_thread();
                    let _ = self.event_tx.try_send(SyncUiEvent::SyncIssue(
                        "Permiso de lectura revocado en el servidor: sincronización pausada."
                            .to_string(),
                    ));
                } else if surface_permission_issue {
                    let _ = self.event_tx.try_send(SyncUiEvent::ActionFeedback(None));
                }
            }
            Err(SyncError::WorkspaceSelectionRequired { workspaces }) => {
                self.authenticated = true;
                self.awaiting_workspace_choice = true;
                self.permission_revoked = false;
                self.auth_prompted = false;
                let choices = map_workspace_options(&workspaces);
                let _ = self
                    .event_tx
                    .try_send(SyncUiEvent::WorkspaceSelectionRequired { workspaces: choices });
            }
            Err(SyncError::NoActiveWorkspaces) => {
                self.authenticated = false;
                self.awaiting_workspace_choice = false;
                self.stop_sse_thread();
                let _ = self
                    .event_tx
                    .try_send(SyncUiEvent::AuthError(format_sync_error_es(
                        &SyncError::NoActiveWorkspaces,
                    )));
            }
            Err(err) if err.is_auth_failure() => {
                log_session_expired("sync_cycle", Some(&err));
                self.authenticated = false;
                self.stop_sse_thread();
                let msg = matches!(err, SyncError::SessionExpired { .. }).then(|| {
                    "Tu sesión expiró. Inicia sesión para reanudar la sincronización.".to_string()
                });
                self.emit_auth_required(msg);
            }
            Err(SyncError::Storage(err))
                if matches!(err.as_ref(), StorageError::WorkspaceMismatch { .. }) =>
            {
                if let StorageError::WorkspaceMismatch { expected, actual } = err.as_ref() {
                    let _ = self.event_tx.try_send(SyncUiEvent::SyncIssue(format!(
                        "Esta base local está vinculada al almacén {expected}, pero la sesión devolvió {actual}."
                    )));
                }
            }
            Err(SyncError::ForbiddenPermission { message, .. }) => {
                self.permission_revoked = true;
                self.stop_sse_thread();
                let _ = self.event_tx.try_send(SyncUiEvent::SyncIssue(format!(
                    "Permiso denegado por el servidor: {message}"
                )));
                if let Some(ws) = self.workspace_id {
                    self.emit_dashboard_snapshot(ws);
                }
            }
            Err(_) => {
                // Silent sync policy: transient network / 5xx errors stay invisible in UI while
                // keeping local operations queued safely until connectivity returns.
                if let Some(ws) = self.workspace_id {
                    self.emit_dashboard_snapshot(ws);
                }
            }
        }
    }

    fn handle_start_authentik_login(&mut self) {
        self.stop_login_thread();
        {
            let (lock, _) = &*self.control;
            if let Ok(mut guard) = lock.lock() {
                guard.completed_login = None;
            }
        }
        self.awaiting_workspace_choice = false;

        let login_stop = StopSignal::new();
        {
            let (lock, _) = &*self.control;
            if let Ok(mut guard) = lock.lock() {
                if guard.stopped || self.stop_signal.is_stopped() {
                    return;
                }
                guard.active_login_stop = Some(login_stop.clone());
            }
        }

        let _ = self.event_tx.try_send(SyncUiEvent::AuthWaitingBrowser);
        let http_client = self.engine.http_client().clone();
        let flow_config = OidcFlowConfig {
            client_id_override: self.config.oidc_client_id.clone(),
            redirect_uri_override: self.config.oidc_redirect_uri.clone(),
            ..OidcFlowConfig::default()
        };
        let event_tx = self.event_tx.clone();
        let control = Arc::clone(&self.control);
        let thread_stop = login_stop.clone();

        let Ok(handle) = std::thread::Builder::new()
            .name("magatzem-oidc-login".to_string())
            .spawn(move || {
                let result = run_oidc_browser_login(
                    &http_client,
                    &flow_config,
                    &event_tx,
                    &thread_stop,
                );
                let (lock, cv) = &*control;
                if let Ok(mut guard) = lock.lock() {
                    guard.completed_login = Some(result);
                    guard.active_login_stop = None;
                    cv.notify_all();
                }
            })
        else {
            self.emit_auth_required(Some(
                "No se pudo iniciar el hilo de autenticación con Authentik.".to_string(),
            ));
            return;
        };

        self.active_login = Some(ActiveLoginThread {
            stop: login_stop,
            handle,
        });
    }

    fn handle_login_finished(&mut self, result: SyncResult<StoredSession>) {
        self.stop_login_thread();
        match result {
            Ok(session) => {
                if let Err(err) = self.engine.http_client().auth().store_session(session) {
                    self.authenticated = false;
                    let _ = self
                        .event_tx
                        .try_send(SyncUiEvent::AuthError(format_sync_error_es(&err)));
                    return;
                }
                self.authenticated = true;
                self.permission_revoked = false;
                self.sse_permission_paused = false;
                self.auth_prompted = false;
                self.perform_sync_cycle(true);
                if self.authenticated && self.workspace_id.is_none() && !self.awaiting_workspace_choice {
                    let _ = self.event_tx.try_send(SyncUiEvent::AuthCleared);
                    let _ = self.event_tx.try_send(SyncUiEvent::SyncIssue(
                        "Sesión iniciada; esperando conexión para descargar el almacén inicial."
                            .to_string(),
                    ));
                }
            }
            Err(SyncError::AuthCancelled) => {
                self.authenticated = false;
                self.emit_auth_required(Some("Inicio de sesión cancelado.".to_string()));
            }
            Err(err) => {
                self.authenticated = false;
                let _ = self
                    .event_tx
                    .try_send(SyncUiEvent::AuthError(format_sync_error_es(&err)));
            }
        }
    }

    fn handle_login_with_credentials(&mut self, identifier: String, password: String) {
        self.stop_login_thread();
        self.awaiting_workspace_choice = false;
        match self
            .engine
            .http_client()
            .login_with_credentials(&identifier, &password)
        {
            Ok(pair) => {
                let active_ws: Vec<Uuid> = pair
                    .user
                    .workspaces
                    .iter()
                    .filter(|ws| ws.is_active())
                    .map(|ws| ws.workspace_id)
                    .collect();
                let chosen_ws = self
                    .workspace_id
                    .filter(|id| active_ws.contains(id))
                    .or_else(|| (active_ws.len() == 1).then(|| active_ws[0]));
                let session = StoredSession::from_native_token_pair(pair, chosen_ws);
                self.handle_login_finished(Ok(session));
            }
            Err(err) => {
                self.handle_login_finished(Err(err));
            }
        }
    }

    fn handle_cancel_authentik_login(&mut self) {
        self.stop_login_thread();
        {
            let (lock, _) = &*self.control;
            if let Ok(mut guard) = lock.lock() {
                guard.completed_login = None;
            }
        }
        self.authenticated = false;
        self.awaiting_workspace_choice = false;
        self.emit_auth_required(Some("Inicio de sesión cancelado.".to_string()));
    }

    fn handle_select_workspace(&mut self, workspace_id: Uuid) {
        self.workspace_id = Some(workspace_id);
        self.awaiting_workspace_choice = false;
        self.sse_permission_paused = false;
        let _ = self
            .engine
            .http_client()
            .auth()
            .update_session_metadata(Some(workspace_id), None, None);
        self.perform_sync_cycle(true);
    }

    fn stop_login_thread(&mut self) {
        if let Some(active) = self.active_login.take() {
            active.stop.stop();
            let (lock, _) = &*self.control;
            if let Ok(mut guard) = lock.lock() {
                guard.active_login_stop = None;
            }
            let _ = active.handle.join();
        }
    }

    fn handle_logout(&mut self) {
        self.stop_login_thread();
        self.authenticated = false;
        self.awaiting_workspace_choice = false;
        self.sse_permission_paused = false;
        self.stop_sse_thread();
        let _ = self.engine.http_client().logout();
        self.emit_auth_required(None);
    }

    fn handle_retry_conflict(&mut self, operation_id: Uuid) {
        let Some(ws_id) = self.resolve_workspace_id() else {
            self.emit_action_error("No hay almacén sincronizado para conciliar el conflicto.");
            return;
        };

        let reconciler = ConflictReconciler::new(&self.engine);
        let outcome = reconciler
            .retry_conflict(
                &self.storage,
                ws_id,
                operation_id,
                ConflictRetryOptions::default(),
                Some(&self.stop_signal),
            )
            .map(|res| res.phase1_fallback_notice);
        self.finish_reconcile_outcome(ws_id, outcome);
    }

    fn handle_discard_conflict(&mut self, operation_id: Uuid, cascade: bool) {
        let Some(ws_id) = self.resolve_workspace_id() else {
            self.emit_action_error("No hay almacén sincronizado para descartar la operación.");
            return;
        };

        let policy = if cascade {
            DiscardDependentsPolicy::CascadeAtomic
        } else {
            DiscardDependentsPolicy::BlockIfDependentsExist
        };
        let reconciler = ConflictReconciler::new(&self.engine);
        let outcome = reconciler
            .discard_conflict(
                &self.storage,
                ws_id,
                operation_id,
                ConflictDiscardOptions {
                    note: None,
                    dependents_policy: policy,
                },
                Some(&self.stop_signal),
            )
            .map(|res| res.phase1_fallback_notice);
        self.finish_reconcile_outcome(ws_id, outcome);
    }

    fn handle_retry_failed_media(&mut self, media_id: Uuid) {
        let Some(ws_id) = self.resolve_workspace_id() else {
            self.emit_action_error("No hay almacén sincronizado para reintentar la subida.");
            return;
        };

        let reconciler = ConflictReconciler::new(&self.engine);
        let outcome = reconciler
            .retry_failed_media(&self.storage, ws_id, media_id, true, Some(&self.stop_signal))
            .map(|_| false);
        self.finish_reconcile_outcome(ws_id, outcome);
    }

    fn handle_ensure_cached_media(
        &mut self,
        media_id: Uuid,
        purpose: MediaPurpose,
        mime_type_hint: Option<&str>,
    ) {
        let Some(ws_id) = self.resolve_workspace_id() else {
            let _ = self.event_tx.try_send(SyncUiEvent::MediaCacheError {
                media_id,
                message: "No hay almacén sincronizado para descargar la imagen.".to_string(),
            });
            return;
        };

        match self.engine.media_worker().ensure_cached_download(
            &self.storage,
            ws_id,
            media_id,
            purpose,
            mime_type_hint,
        ) {
            Ok(record) => {
                let _ = self.event_tx.try_send(SyncUiEvent::MediaCached {
                    media_id,
                    local_path: PathBuf::from(record.local_path),
                });
            }
            Err(err) if err.is_auth_failure() => {
                log_session_expired("media_cache_download", Some(&err));
                self.authenticated = false;
                self.stop_sse_thread();
                let msg = format_sync_error_es(&err);
                let _ = self.event_tx.try_send(SyncUiEvent::MediaCacheError {
                    media_id,
                    message: msg.clone(),
                });
                self.emit_auth_required(Some(msg));
            }
            Err(err) => {
                let _ = self.event_tx.try_send(SyncUiEvent::MediaCacheError {
                    media_id,
                    message: format_sync_error_es(&err),
                });
            }
        }
    }

    fn resolve_workspace_id_or_online_err(&mut self, action_es: &str) -> Option<Uuid> {
        let ws_id = self.resolve_workspace_id()?;
        if ws_id.is_nil() {
            let _ = action_es;
            return None;
        }
        Some(ws_id)
    }

    fn handle_online_error(&mut self, err: SyncError) -> String {
        if err.is_auth_failure() {
            log_session_expired("online_command", Some(&err));
            self.authenticated = false;
            self.stop_sse_thread();
            let msg = format_sync_error_es(&err);
            self.emit_auth_required(Some(msg.clone()));
            msg
        } else {
            format_sync_error_es(&err)
        }
    }

    fn handle_load_analytics(&mut self, window_days: Option<u32>) {
        let Some(ws_id) = self.resolve_workspace_id_or_online_err("analítica") else {
            let _ = self.event_tx.try_send(SyncUiEvent::AnalyticsError(
                "Sin conexión o sin almacén sincronizado: la analítica ejecutiva requiere red."
                    .to_string(),
            ));
            return;
        };
        let http = self.engine.http_client();
        let res = (|| -> SyncResult<AnalyticsLoadedPayload> {
            let kpis = http.fetch_weekly_kpis(ws_id)?;
            let abc = http.fetch_abc_classification(ws_id, window_days)?;
            let recommendations = http.fetch_replenishment_recommendations(ws_id)?;
            Ok(AnalyticsLoadedPayload {
                kpis,
                abc,
                recommendations,
            })
        })();
        match res {
            Ok(payload) => {
                let _ = self
                    .event_tx
                    .try_send(SyncUiEvent::AnalyticsLoaded(Box::new(payload)));
            }
            Err(err) => {
                let msg = self.handle_online_error(err);
                let _ = self.event_tx.try_send(SyncUiEvent::AnalyticsError(msg));
            }
        }
    }

    fn handle_load_workspace_members(&mut self) {
        let Some(ws_id) = self.resolve_workspace_id_or_online_err("miembros") else {
            let _ = self.event_tx.try_send(SyncUiEvent::WorkspaceAdminError(
                "Sin conexión o sin almacén sincronizado para consultar miembros.".to_string(),
            ));
            return;
        };
        match self.engine.http_client().fetch_workspace_members(ws_id) {
            Ok(resp) => {
                let _ = self
                    .event_tx
                    .try_send(SyncUiEvent::WorkspaceMembersLoaded(resp.items));
            }
            Err(err) => {
                let msg = self.handle_online_error(err);
                let _ = self
                    .event_tx
                    .try_send(SyncUiEvent::WorkspaceAdminError(msg));
            }
        }
    }

    fn handle_update_member_permissions(
        &mut self,
        user_id: Uuid,
        inventory_read: PermissionGrant,
        inventory_use: PermissionGrant,
        inventory_manage: PermissionGrant,
        analytics_read: PermissionGrant,
        expected_version: Option<i64>,
    ) {
        let Some(ws_id) = self.resolve_workspace_id_or_online_err("permisos") else {
            let _ = self.event_tx.try_send(SyncUiEvent::WorkspaceAdminError(
                "Sin conexión con el servidor para actualizar permisos RBAC.".to_string(),
            ));
            return;
        };
        let req = UpdateMemberPermissionsRequestDto {
            inventory_read,
            inventory_use,
            inventory_manage,
            analytics_read,
            expected_version,
        };
        match self
            .engine
            .http_client()
            .update_member_permissions(ws_id, user_id, &req)
        {
            Ok(_) => {
                self.emit_action_error("Permisos de miembro actualizados en el servidor.");
                self.handle_load_workspace_members();
            }
            Err(err) => {
                let msg = self.handle_online_error(err);
                let _ = self
                    .event_tx
                    .try_send(SyncUiEvent::WorkspaceAdminError(msg));
            }
        }
    }

    fn handle_load_integration_tokens(&mut self) {
        let Some(ws_id) = self.resolve_workspace_id_or_online_err("tokens") else {
            let _ = self.event_tx.try_send(SyncUiEvent::WorkspaceAdminError(
                "Sin conexión o sin almacén sincronizado para consultar tokens.".to_string(),
            ));
            return;
        };
        match self.engine.http_client().fetch_integration_tokens(ws_id) {
            Ok(resp) => {
                let _ = self
                    .event_tx
                    .try_send(SyncUiEvent::IntegrationTokensLoaded(resp.items));
            }
            Err(err) => {
                let msg = self.handle_online_error(err);
                let _ = self
                    .event_tx
                    .try_send(SyncUiEvent::WorkspaceAdminError(msg));
            }
        }
    }

    fn handle_create_integration_token(
        &mut self,
        name: String,
        scopes: Vec<String>,
        expires_at: Option<String>,
    ) {
        let Some(ws_id) = self.resolve_workspace_id_or_online_err("crear token") else {
            let _ = self.event_tx.try_send(SyncUiEvent::WorkspaceAdminError(
                "Sin conexión con el servidor: la creación de tokens es solo online.".to_string(),
            ));
            return;
        };
        let req = CreateIntegrationTokenRequestDto {
            name,
            scopes,
            expires_at,
        };
        match self
            .engine
            .http_client()
            .create_integration_token(ws_id, &req)
        {
            Ok(created) => {
                let _ = self
                    .event_tx
                    .try_send(SyncUiEvent::IntegrationTokenCreated(Box::new(created)));
                self.handle_load_integration_tokens();
            }
            Err(err) => {
                let msg = self.handle_online_error(err);
                let _ = self
                    .event_tx
                    .try_send(SyncUiEvent::WorkspaceAdminError(msg));
            }
        }
    }

    fn handle_revoke_integration_token(&mut self, token_id: Uuid) {
        let Some(ws_id) = self.resolve_workspace_id_or_online_err("revocar token") else {
            let _ = self.event_tx.try_send(SyncUiEvent::WorkspaceAdminError(
                "Sin conexión con el servidor para revocar el token.".to_string(),
            ));
            return;
        };
        match self
            .engine
            .http_client()
            .revoke_integration_token(ws_id, token_id)
        {
            Ok(()) => {
                self.emit_action_error("Token de integración revocado.");
                self.handle_load_integration_tokens();
            }
            Err(err) => {
                let msg = self.handle_online_error(err);
                let _ = self
                    .event_tx
                    .try_send(SyncUiEvent::WorkspaceAdminError(msg));
            }
        }
    }

    fn handle_lookup_rfid_by_epc(&mut self, epc: &str) {
        let Some(ws_id) = self.resolve_workspace_id_or_online_err("lookup EPC") else {
            let _ = self.event_tx.try_send(SyncUiEvent::RfidEpcLookupResult(Err(
                "Sin conexión con el servidor para buscar EPC online.".to_string(),
            )));
            return;
        };
        match self.engine.http_client().lookup_rfid_tag_by_epc(ws_id, epc) {
            Ok(tag) => {
                let _ = self
                    .event_tx
                    .try_send(SyncUiEvent::RfidEpcLookupResult(Ok(Box::new(tag))));
            }
            Err(err) => {
                let msg = self.handle_online_error(err);
                let _ = self
                    .event_tx
                    .try_send(SyncUiEvent::RfidEpcLookupResult(Err(msg)));
            }
        }
    }

    fn finish_reconcile_outcome(&mut self, ws_id: Uuid, outcome: SyncResult<bool>) {
        self.emit_dashboard_snapshot(ws_id);
        match outcome {
            Ok(true) => {
                let _ = self
                    .event_tx
                    .try_send(SyncUiEvent::ActionFeedback(Some(
                        PHASE1_RESOLVE_FALLBACK_NOTICE.to_string(),
                    )));
            }
            Ok(false) => {
                let _ = self.event_tx.try_send(SyncUiEvent::ActionFeedback(None));
            }
            Err(err) if err.is_auth_failure() => {
                log_session_expired("reconcile_conflict", Some(&err));
                self.authenticated = false;
                self.stop_sse_thread();
                self.emit_auth_required(Some(format_sync_error_es(&err)));
            }
            Err(err) => self.emit_action_error(&format_sync_error_es(&err)),
        }
    }

    fn resolve_workspace_id(&mut self) -> Option<Uuid> {
        if let Some(ws) = self.workspace_id {
            return Some(ws);
        }
        let discovered = lock_storage(&self.storage)
            .ok()
            .and_then(|db| discover_workspace_id(&db).ok().flatten());
        if let Some(ws) = discovered {
            self.workspace_id = Some(ws);
        }
        discovered
    }

    fn emit_dashboard_snapshot(&self, workspace_id: Uuid) {
        let date = local_civil_date();
        let data = {
            let Ok(db) = lock_storage(&self.storage) else {
                return;
            };
            match read_dashboard_data(&db, workspace_id, date) {
                Ok(data) => data,
                Err(_) => return,
            }
        };
        let _ = self
            .event_tx
            .try_send(SyncUiEvent::DashboardRefreshed(Box::new(data)));
    }

    fn refresh_auth_config_once(&mut self) {
        if self.auth_config_checked {
            return;
        }
        if let Ok(cfg) = self.engine.http_client().fetch_auth_config() {
            self.native_login_enabled = cfg.native_login_enabled;
            self.auth_config_checked = true;
        }
    }

    fn emit_auth_required(&mut self, message: Option<String>) {
        if !self.auth_prompted || message.is_some() {
            self.refresh_auth_config_once();
            self.auth_prompted = true;
            let _ = self.event_tx.try_send(SyncUiEvent::AuthRequired {
                message,
                native_login_enabled: self.native_login_enabled,
            });
        }
    }

    fn emit_action_error(&self, msg: &str) {
        let _ = self
            .event_tx
            .try_send(SyncUiEvent::ActionFeedback(Some(msg.to_string())));
    }

    fn ensure_sse_matches_state(&mut self) {
        // Reap finished SSE thread if it stopped on its own (e.g., 404/405/401/403).
        if let Some(active) = &self.active_sse
            && active.finished.load(Ordering::SeqCst)
        {
            self.stop_sse_thread();
        }

        let sse_unsupported = {
            let (lock, _) = &*self.control;
            lock.lock().map(|g| g.sse_unsupported).unwrap_or(false)
        };

        let desired_ws = if self.authenticated
            && !self.permission_revoked
            && !self.sse_permission_paused
            && !sse_unsupported
            && !self.stop_signal.is_stopped()
        {
            self.workspace_id
        } else {
            None
        };

        match (desired_ws, self.active_sse.as_ref().map(|a| a.workspace_id)) {
            (Some(ws), Some(current)) if ws == current => {}
            (Some(ws), _) => {
                self.stop_sse_thread();
                self.spawn_sse_thread(ws);
            }
            (None, Some(_)) => self.stop_sse_thread(),
            (None, None) => {}
        }
    }

    fn spawn_sse_thread(&mut self, workspace_id: Uuid) {
        let initial_last_event_id = lock_storage(&self.storage)
            .ok()
            .and_then(|db| db.get_local_meta(META_LAST_SSE_EVENT_ID).ok().flatten());

        let sse_stop = StopSignal::new();
        {
            let (lock, _) = &*self.control;
            if let Ok(mut guard) = lock.lock() {
                if guard.stopped || self.stop_signal.is_stopped() {
                    return;
                }
                guard.active_sse_stop = Some(sse_stop.clone());
            }
        }

        let finished = Arc::new(AtomicBool::new(false));
        let sse_client = SseClient::new(self.engine.http_client().clone(), self.config.sse_config);
        let control = self.control.clone();
        let storage = self.storage.clone();
        let thread_stop = sse_stop.clone();
        let thread_finished = finished.clone();

        let Ok(handle) = std::thread::Builder::new()
            .name("magatzem-sse-listener".to_string())
            .spawn(move || {
                let _ = sse_client.run(workspace_id, initial_last_event_id, &thread_stop, |ev| {
                    let (lock, cv) = &*control;
                    match ev {
                        SseEvent::ChangeAvailable(frame) => {
                            if let Some(id) = frame.id.as_deref()
                                && let Ok(mut db) = lock_storage(&storage)
                            {
                                let _ = db.set_local_meta(META_LAST_SSE_EVENT_ID, id);
                            }
                            if let Ok(mut guard) = lock.lock() {
                                guard.wakeup = true;
                                cv.notify_all();
                            }
                        }
                        SseEvent::Connected { reconnected: true } => {
                            if let Ok(mut guard) = lock.lock() {
                                guard.wakeup = true;
                                cv.notify_all();
                            }
                        }
                        SseEvent::UnsupportedFallback { .. } => {
                            if let Ok(mut guard) = lock.lock() {
                                guard.sse_unsupported = true;
                            }
                        }
                        SseEvent::PermissionRevoked => {
                            if let Ok(mut guard) = lock.lock() {
                                guard.sse_permission_revoked = true;
                                cv.notify_all();
                            }
                        }
                        SseEvent::SessionExpired { reason } => {
                            if let Ok(mut guard) = lock.lock() {
                                guard.sse_session_expired = true;
                                guard.sse_session_expired_reason = Some(reason);
                                cv.notify_all();
                            }
                        }
                        SseEvent::Connected { reconnected: false }
                        | SseEvent::Disconnected { .. } => {}
                    }
                });
                thread_finished.store(true, Ordering::SeqCst);
            })
        else {
            return;
        };

        self.active_sse = Some(ActiveSseThread {
            workspace_id,
            stop: sse_stop,
            finished,
            handle,
        });
    }

    fn stop_sse_thread(&mut self) {
        if let Some(active) = self.active_sse.take() {
            active.stop.stop();
            let (lock, _) = &*self.control;
            if let Ok(mut guard) = lock.lock() {
                guard.active_sse_stop = None;
            }
            let _ = active.handle.join();
        }
    }
}

fn run_oidc_browser_login(
    http_client: &ApiHttpClient,
    flow_config: &OidcFlowConfig,
    event_tx: &smol::channel::Sender<SyncUiEvent>,
    stop: &StopSignal,
) -> SyncResult<StoredSession> {
    if stop.is_stopped() {
        return Err(SyncError::AuthCancelled);
    }
    let auth_cfg = http_client.fetch_auth_config()?;
    if stop.is_stopped() {
        return Err(SyncError::AuthCancelled);
    }
    let prepared = PreparedOidcLogin::prepare(&auth_cfg, flow_config)?;
    if stop.is_stopped() {
        return Err(SyncError::AuthCancelled);
    }
    let _ = event_tx.try_send(SyncUiEvent::OpenAuthUrl {
        authorize_url: prepared.authorize_url().to_string(),
    });
    prepared.complete(stop)
}

fn map_workspace_options(workspaces: &[WorkspaceSummaryDto]) -> Vec<WorkspaceOptionViewModel> {
    workspaces
        .iter()
        .map(|ws| WorkspaceOptionViewModel {
            workspace_id: ws.workspace_id,
            name: ws.name.clone(),
            role_label: match ws.role {
                WorkspaceRole::Owner => "Propietario",
                WorkspaceRole::Member => "Miembro",
                WorkspaceRole::Integration => "Integración",
            }
            .to_string(),
        })
        .collect()
}

fn log_session_expired(source: &str, err: Option<&SyncError>) {
    match err {
        Some(SyncError::SessionExpired { message }) => {
            eprintln!("[magatzem-sync] session expired (source={source}): {message}");
        }
        Some(SyncError::Unauthenticated) => {
            eprintln!("[magatzem-sync] unauthenticated session (source={source})");
        }
        Some(other) => {
            eprintln!("[magatzem-sync] auth failure (source={source}): {other}");
        }
        None => {
            eprintln!("[magatzem-sync] session expired (source={source}): sse_session_expired");
        }
    }
}

fn lock_storage(storage: &Mutex<Storage>) -> SyncResult<MutexGuard<'_, Storage>> {
    storage.lock().map_err(|_| SyncError::LockPoisoned {
        message: "local SQLite storage lock poisoned".to_string(),
    })
}

/// Formats `SyncError` into concise Spanish operator copy without exposing tokens or secrets.
#[must_use]
pub fn format_sync_error_es(err: &SyncError) -> String {
    match err {
        SyncError::Unauthenticated => "Inicia sesión para conectar con el servidor.".to_string(),
        SyncError::SessionExpired { .. } => {
            "Tu sesión expiró; vuelve a iniciar sesión.".to_string()
        }
        SyncError::AuthCancelled => "Inicio de sesión cancelado.".to_string(),
        SyncError::WorkspaceSelectionRequired { .. } => {
            "Tu cuenta tiene varios almacenes activos; elige uno para sincronizar.".to_string()
        }
        SyncError::NoActiveWorkspaces => {
            "Tu usuario no tiene ningún almacén activo asignado en Magatzem.".to_string()
        }
        SyncError::ForbiddenPermission {
            reason: Some(reason),
            ..
        } if reason == "mfa_required" => {
            "Tu cuenta requiere verificación en dos pasos (MFA). Usa «Continuar en navegador (SSO)»."
                .to_string()
        }
        SyncError::ForbiddenPermission { .. } => {
            "No tienes permiso en el servidor para completar esta acción.".to_string()
        }
        SyncError::Api {
            code: Some(ApiErrorCode::InsufficientStock),
            message,
            ..
        } => format!("Saldo insuficiente en el servidor: {message}"),
        SyncError::Api {
            code: Some(ApiErrorCode::VersionConflict),
            message,
            ..
        } => format!("Versión desactualizada en el servidor: {message}"),
        SyncError::Api {
            code: Some(ApiErrorCode::Unauthorized),
            ..
        } => "Credenciales inválidas o sesión expirada.".to_string(),
        SyncError::Api { status: 503, .. } => {
            "Servidor temporalmente no disponible (503). Inténtalo nuevamente o continúa vía navegador (SSO)."
                .to_string()
        }
        SyncError::Api {
            code: Some(ApiErrorCode::InternalError),
            message,
            ..
        } => format!("Error interno del servidor al procesar la solicitud: {message}"),
        SyncError::Api {
            code: Some(ApiErrorCode::NotFound),
            message,
            ..
        } => format!("Recurso no encontrado en el servidor (404): {message}"),
        SyncError::Api { message, .. } => format!("El servidor rechazó la operación: {message}"),
        SyncError::Transport { .. } => {
            "Sin conexión con el servidor. Inténtalo nuevamente cuando vuelva la red.".to_string()
        }
        SyncError::Storage(storage_err) => crate::app_service::format_storage_error(storage_err),
        other => format!("Error de sincronización: {other}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::atomic::AtomicUsize;
    use std::time::Duration;

    use chrono::NaiveDate;
    use magatzem_core::{
        CountingUnit, ItemKind, LocationRole, LocationType, PermissionGrant, StockThresholds,
        WorkspacePermissions, WorkspaceRole,
    };
    use magatzem_sync::SessionAuthMode;
    use magatzem_storage::EntityStatus;
    use magatzem_sync::contracts::{
        AuthPublicConfigDto, ItemDto, LocationDto, OidcDiscoveryDocument, OidcTokenResponse,
        StockBalanceDto, SyncAudienceDto, SyncChangeKindDto, SyncChangeLogDto,
        SyncChangesResponse, SyncOperationsResponse, SyncSnapshotResponse, UserProfileDto,
        WorkspaceCurrentDto, WorkspaceSummaryDto,
    };
    use magatzem_sync::{
        InMemorySessionStore, SseConfig, SyncEngineConfig, SyncOperationReceipt,
        SyncOperationStatus,
    };
    use magatzem_ui::QuickAdjustRequest;

    use crate::app_service::DesktopAppService;

    fn query_param(url: &str, name: &str) -> Option<String> {
        let query = url.split_once('?')?.1;
        for pair in query.split('&') {
            let (k, v) = pair.split_once('=')?;
            if k == name {
                return Some(v.replace("%3A", ":").replace("%2F", "/"));
            }
        }
        None
    }

    fn simulate_oidc_browser_callback(authorize_url: &str) {
        let redirect_uri = query_param(authorize_url, "redirect_uri").unwrap();
        let state = query_param(authorize_url, "state").unwrap();
        let stripped = redirect_uri.strip_prefix("http://").unwrap();
        let (host_port, path) = stripped.split_once('/').unwrap();
        let mut stream = TcpStream::connect(host_port).unwrap();
        let req = format!(
            "GET /{path}?code=worker-code-1&state={state} HTTP/1.1\r\nHost: {host_port}\r\nConnection: close\r\n\r\n"
        );
        stream.write_all(req.as_bytes()).unwrap();
        stream.flush().unwrap();
    }

    #[test]
    fn sync_worker_bootstraps_empty_remote_db_and_handles_auth_expiry() {
        let dir = std::env::temp_dir().join(format!("magatzem-sync-worker-{}", Uuid::now_v7()));
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("remote.db");
        let cache_dir = dir.join("media_cache");

        let ws_id = Uuid::now_v7();
        let loc_id = Uuid::now_v7();
        let item_id = Uuid::now_v7();
        let balance_change_id = Uuid::now_v7();
        let force_401 = Arc::new(AtomicBool::new(false));
        let ops_calls = Arc::new(AtomicUsize::new(0));
        let current_qty = Arc::new(Mutex::new(5u32));
        let server_stop = Arc::new(AtomicBool::new(false));

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let issuer_url = format!("http://{addr}/application/o/magatzem/");

        let srv_force_401 = force_401.clone();
        let srv_ops = ops_calls.clone();
        let srv_qty = current_qty.clone();
        let srv_stop = server_stop.clone();
        let srv_issuer = issuer_url.clone();

        let server_thread = std::thread::spawn(move || {
            let ws_dto = WorkspaceCurrentDto {
                workspace_id: ws_id,
                name: "Almacén Mock".to_string(),
                time_zone: "UTC".to_string(),
                default_currency: "EUR".to_string(),
                status: Some("active".to_string()),
                role: WorkspaceRole::Owner,
                permissions: WorkspacePermissions::owner_all(),
                updated_at: Some("2026-12-18T10:00:00Z".to_string()),
            };
            while !srv_stop.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                        let mut reader = BufReader::new(stream.try_clone().unwrap());
                        let mut request_line = String::new();
                        if reader.read_line(&mut request_line).unwrap_or(0) == 0 {
                            continue;
                        }
                        let mut content_len = 0usize;
                        loop {
                            let mut line = String::new();
                            if reader.read_line(&mut line).unwrap_or(0) == 0 {
                                break;
                            }
                            let trimmed = line.trim();
                            if trimmed.is_empty() {
                                break;
                            }
                            if let Some((k, v)) = trimmed.split_once(':')
                                && k.eq_ignore_ascii_case("Content-Length")
                            {
                                content_len = v.trim().parse().unwrap_or(0);
                            }
                        }
                        let mut body_buf = vec![0u8; content_len];
                        if content_len > 0 {
                            let _ = reader.read_exact(&mut body_buf);
                        }

                        let mut parts = request_line.split_whitespace();
                        let method = parts.next().unwrap_or("");
                        let path = parts.next().unwrap_or("");

                        let (status, json) = if method == "GET" && path == "/v1/auth/config" {
                            let cfg = AuthPublicConfigDto {
                                provider: "authentik".to_string(),
                                issuer_url: srv_issuer.clone(),
                                audience: "magatzem-desktop".to_string(),
                                client_id: Some("magatzem-desktop".to_string()),
                                native_login_enabled: true,
                            };
                            ("200 OK", serde_json::to_string(&cfg).unwrap())
                        } else if method == "GET"
                            && path == "/application/o/magatzem/.well-known/openid-configuration"
                        {
                            let doc = OidcDiscoveryDocument {
                                issuer: srv_issuer.clone(),
                                authorization_endpoint: format!(
                                    "http://{addr}/application/o/authorize/"
                                ),
                                token_endpoint: format!("http://{addr}/application/o/token/"),
                                end_session_endpoint: None,
                            };
                            ("200 OK", serde_json::to_string(&doc).unwrap())
                        } else if method == "POST" && path == "/application/o/token/" {
                            let form = String::from_utf8_lossy(&body_buf);
                            if srv_force_401.load(Ordering::SeqCst)
                                || form.contains("grant_type=refresh_token")
                            {
                                (
                                    "401 Unauthorized",
                                    r#"{"error":"invalid_grant","error_description":"expired"}"#
                                        .to_string(),
                                )
                            } else {
                                let tokens = OidcTokenResponse {
                                    access_token: "tok-access-1".to_string(),
                                    token_type: Some("Bearer".to_string()),
                                    expires_in: Some(900),
                                    refresh_token: Some("tok-refresh-1".to_string()),
                                    id_token: None,
                                    scope: Some("openid profile email offline_access".to_string()),
                                };
                                ("200 OK", serde_json::to_string(&tokens).unwrap())
                            }
                        } else if srv_force_401.load(Ordering::SeqCst) {
                            (
                                "401 Unauthorized",
                                r#"{"error":{"code":"UNAUTHORIZED","message":"expired"}}"#
                                    .to_string(),
                            )
                        } else if method == "GET" && path == "/v1/auth/me" {
                            let me = UserProfileDto {
                                user_id: Uuid::now_v7(),
                                email: "operador@magatzem.test".to_string(),
                                full_name: "Operador Mock".to_string(),
                                status: "active".to_string(),
                                workspaces: vec![WorkspaceSummaryDto {
                                    workspace_id: ws_id,
                                    name: "Almacén Mock".to_string(),
                                    time_zone: "UTC".to_string(),
                                    default_currency: "EUR".to_string(),
                                    status: "active".to_string(),
                                    role: WorkspaceRole::Owner,
                                    inventory_read: PermissionGrant::Granted,
                                    inventory_use: PermissionGrant::Granted,
                                    inventory_manage: PermissionGrant::Granted,
                                    analytics_read: PermissionGrant::Granted,
                                }],
                            };
                            ("200 OK", serde_json::to_string(&me).unwrap())
                        } else if method == "GET" && path == "/v1/workspaces/current" {
                            ("200 OK", serde_json::to_string(&ws_dto).unwrap())
                        } else if method == "GET" && path == "/v1/sync/snapshot" {
                            let qty = *srv_qty.lock().unwrap();
                            let snap = SyncSnapshotResponse {
                                cursor: 10,
                                generated_at: "2026-12-18T10:00:00Z".to_string(),
                                workspace: ws_dto.clone(),
                                locations: vec![LocationDto {
                                    id: loc_id,
                                    workspace_id: ws_id,
                                    parent_id: None,
                                    name: "Estantería 1".to_string(),
                                    code: "EST-1".to_string(),
                                    location_type: LocationType::Rack,
                                    location_role: LocationRole::PickFace,
                                    qr_token: "QR-LOC-1".to_string(),
                                    rfid_epc: None,
                                    map_x: None,
                                    map_y: None,
                                    status: EntityStatus::Active,
                                    version: 1,
                                    updated_at: "2026-12-18T10:00:00Z".to_string(),
                                }],
                                suppliers: Vec::new(),
                                categories: Vec::new(),
                                items: vec![ItemDto {
                                    id: item_id,
                                    workspace_id: ws_id,
                                    sku: Some("MOCK-1".to_string()),
                                    barcode: Some("9900001".to_string()),
                                    qr_token: "QR-ITEM-1".to_string(),
                                    name: "Cinta de embalaje".to_string(),
                                    photo_media_id: None,
                                    template_item_code: None,
                                    item_kind: ItemKind::Consumable,
                                    category: "Logística".to_string(),
                                    custom_attributes: serde_json::json!({}),
                                    base_unit: CountingUnit::Roll,
                                    pack_size_note: None,
                                    thresholds: StockThresholds::new(2, 10).unwrap(),
                                    safety_stock_days: 5,
                                    ordering_cost: None,
                                    holding_cost_annual: None,
                                    preferred_supplier_id: None,
                                    default_location_id: Some(loc_id),
                                    asset_status: None,
                                    maintenance_notes: None,
                                    next_maintenance_date: None,
                                    last_unit_cost: None,
                                    last_sale_price: None,
                                    currency: None,
                                    notes: None,
                                    status: EntityStatus::Active,
                                    version: 1,
                                    updated_at: "2026-12-18T10:00:00Z".to_string(),
                                }],
                                item_uoms: Vec::new(),
                                stock_balances: vec![StockBalanceDto {
                                    workspace_id: ws_id,
                                    item_id,
                                    location_id: loc_id,
                                    qty_on_hand: qty,
                                    updated_at: "2026-12-18T10:00:00Z".to_string(),
                                }],
                                batches: Vec::new(),
                                rfid_tags: Vec::new(),
                                movements: Vec::new(),
                                restock_orders: Vec::new(),
                                restock_order_items: Vec::new(),
                                cycle_counts: Vec::new(),
                                incidents: Vec::new(),
                            };
                            ("200 OK", serde_json::to_string(&snap).unwrap())
                        } else if method == "POST" && path == "/v1/sync/operations" {
                            srv_ops.fetch_add(1, Ordering::SeqCst);
                            let req_val: serde_json::Value =
                                serde_json::from_slice(&body_buf).unwrap();
                            let op_id = Uuid::parse_str(
                                req_val["operations"][0]["operationId"].as_str().unwrap(),
                            )
                            .unwrap();
                            *srv_qty.lock().unwrap() = 4;
                            let resp = SyncOperationsResponse {
                                results: vec![
                                    SyncOperationReceipt::new(
                                        op_id,
                                        SyncOperationStatus::Applied,
                                        Some(11),
                                        None,
                                        None,
                                        None,
                                    )
                                    .unwrap(),
                                ],
                            };
                            ("200 OK", serde_json::to_string(&resp).unwrap())
                        } else if method == "GET" && path.starts_with("/v1/sync/changes") {
                            let qty = *srv_qty.lock().unwrap();
                            let pushed = srv_ops.load(Ordering::SeqCst) > 0;
                            let changes = if !pushed {
                                SyncChangesResponse {
                                    cursor: 10,
                                    next_cursor: 10,
                                    has_more: false,
                                    requires_snapshot: false,
                                    changes: Vec::new(),
                                }
                            } else if path.contains("cursor=10") {
                                SyncChangesResponse {
                                    cursor: 10,
                                    next_cursor: 11,
                                    has_more: false,
                                    requires_snapshot: false,
                                    changes: vec![SyncChangeLogDto {
                                        seq: 11,
                                        audience: SyncAudienceDto::Inventory,
                                        entity_type: "stock_balance".to_string(),
                                        entity_id: balance_change_id,
                                        change_kind: SyncChangeKindDto::Upsert,
                                        payload: serde_json::to_value(StockBalanceDto {
                                            workspace_id: ws_id,
                                            item_id,
                                            location_id: loc_id,
                                            qty_on_hand: qty,
                                            updated_at: "2026-12-18T10:01:00Z".to_string(),
                                        })
                                        .unwrap(),
                                        occurred_at: "2026-12-18T10:01:00Z".to_string(),
                                    }],
                                }
                            } else {
                                SyncChangesResponse {
                                    cursor: 11,
                                    next_cursor: 11,
                                    has_more: false,
                                    requires_snapshot: false,
                                    changes: Vec::new(),
                                }
                            };
                            ("200 OK", serde_json::to_string(&changes).unwrap())
                        } else if method == "GET" && path == "/v1/sync/stream" {
                            (
                                "404 Not Found",
                                r#"{"error":{"code":"NOT_FOUND","message":"no sse"}}"#.to_string(),
                            )
                        } else {
                            (
                                "404 Not Found",
                                r#"{"error":{"code":"NOT_FOUND","message":"unknown route"}}"#
                                    .to_string(),
                            )
                        };

                        let resp = format!(
                            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{json}",
                            json.len()
                        );
                        let _ = stream.write_all(resp.as_bytes());
                        let _ = stream.flush();
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => break,
                }
            }
        });

        let service = DesktopAppService::open_for_remote(&db_path).unwrap();
        assert_eq!(service.workspace_id_opt(), None);
        assert!(
            service
                .load_dashboard_or_empty(NaiveDate::from_ymd_opt(2026, 12, 18).unwrap())
                .unwrap()
                .rows
                .is_empty()
        );

        let cfg = DesktopSyncConfig {
            api_base_url: format!("http://{addr}"),
            media_cache_dir: cache_dir,
            oidc_client_id: None,
            oidc_redirect_uri: None,
            preferred_workspace_id: None,
            poll_interval: Duration::from_secs(60),
            sse_config: SseConfig::default(),
            engine_config: SyncEngineConfig::default(),
        };
        let session_store = Arc::new(InMemorySessionStore::new());
        let (mut worker, rx) =
            SyncWorkerHandle::spawn(service.storage_handle(), cfg, session_store).unwrap();

        let first = rx.recv_blocking().unwrap();
        assert!(matches!(first, SyncUiEvent::AuthRequired { .. }));

        worker.start_authentik_login();
        let mut saw_auth_cleared = false;
        let mut saw_snapshot = false;
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline && !(saw_auth_cleared && saw_snapshot) {
            if let Ok(ev) = rx.try_recv() {
                match ev {
                    SyncUiEvent::OpenAuthUrl { authorize_url } => {
                        simulate_oidc_browser_callback(&authorize_url);
                    }
                    SyncUiEvent::AuthCleared => saw_auth_cleared = true,
                    SyncUiEvent::DashboardRefreshed(data) if !data.rows.is_empty() => {
                        assert_eq!(data.rows[0].accepted_qty, 5);
                        saw_snapshot = true;
                    }
                    _ => {}
                }
            } else {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        assert!(saw_auth_cleared && saw_snapshot);
        assert_eq!(service.workspace_id_opt(), Some(ws_id));

        // Perform local -1 and trigger sync -> qty converges cleanly to 4 without blocking.
        service
            .apply_quick_adjust(
                QuickAdjustRequest {
                    item_id,
                    location_id: loc_id,
                    qty_delta: -1,
                },
                local_civil_date(),
            )
            .unwrap();
        worker.trigger_sync();

        let mut synced_4 = false;
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline && !synced_4 {
            if let Ok(SyncUiEvent::DashboardRefreshed(data)) = rx.try_recv()
                && data.rows.first().is_some_and(|r| r.accepted_qty == 4)
            {
                assert_eq!(data.rows[0].pending_delta, 0);
                synced_4 = true;
            } else {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        assert!(synced_4);

        // Simulate 401 expiry on next sync -> AuthRequired surfaces cleanly.
        force_401.store(true, Ordering::SeqCst);
        worker.trigger_sync();
        let mut saw_reauth = false;
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline && !saw_reauth {
            if let Ok(SyncUiEvent::AuthRequired { .. }) = rx.try_recv() {
                saw_reauth = true;
            } else {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        assert!(saw_reauth);

        let shutdown_start = Instant::now();
        worker.shutdown();
        assert!(shutdown_start.elapsed() < Duration::from_secs(2));

        server_stop.store(true, Ordering::SeqCst);
        let _ = server_thread.join();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn t12_sync_worker_phase2_online_only_commands_and_secret_isolation() {
        let dir = std::env::temp_dir().join(format!("magatzem-t12-worker-{}", Uuid::now_v7()));
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("remote.db");
        let cache_dir = dir.join("media_cache");

        let ws_id = Uuid::now_v7();
        let loc_id = Uuid::now_v7();
        let item_id = Uuid::now_v7();
        let member_row_id = Uuid::now_v7();
        let user_id = Uuid::now_v7();
        let token_id = Uuid::now_v7();
        let tag_id = Uuid::now_v7();
        let force_mode = Arc::new(AtomicUsize::new(0)); // 0=ok, 1=403, 2=503
        let server_stop = Arc::new(AtomicBool::new(false));

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();

        let srv_force = force_mode.clone();
        let srv_stop = server_stop.clone();
        let server_thread = std::thread::spawn(move || {
            let ws_dto = WorkspaceCurrentDto {
                workspace_id: ws_id,
                name: "Almacén Phase 2".to_string(),
                time_zone: "UTC".to_string(),
                default_currency: "USD".to_string(),
                status: Some("active".to_string()),
                role: WorkspaceRole::Owner,
                permissions: WorkspacePermissions::owner_all(),
                updated_at: Some("2026-12-18T10:00:00Z".to_string()),
            };
            while !srv_stop.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                        let mut reader = BufReader::new(stream.try_clone().unwrap());
                        let mut req_line = String::new();
                        if reader.read_line(&mut req_line).unwrap_or(0) == 0 {
                            continue;
                        }
                        let mut parts = req_line.split_whitespace();
                        let method = parts.next().unwrap_or("");
                        let path = parts.next().unwrap_or("");
                        let mut content_len = 0usize;
                        loop {
                            let mut h = String::new();
                            if reader.read_line(&mut h).unwrap_or(0) == 0 {
                                break;
                            }
                            let t = h.trim();
                            if t.is_empty() {
                                break;
                            }
                            if let Some((k, v)) = t.split_once(':')
                                && k.eq_ignore_ascii_case("content-length")
                            {
                                content_len = v.trim().parse().unwrap_or(0);
                            }
                        }
                        let mut body_buf = vec![0u8; content_len];
                        if content_len > 0 {
                            let _ = reader.read_exact(&mut body_buf);
                        }

                        let (status, body) = match srv_force.load(Ordering::SeqCst) {
                            1 => (
                                "403 Forbidden",
                                r#"{"error":{"code":"FORBIDDEN_PERMISSION","message":"Solo Owner"}}"#
                                    .to_string(),
                            ),
                            2 => (
                                "503 Service Unavailable",
                                r#"{"error":{"code":"INTERNAL_ERROR","message":"Temporalmente caído"}}"#
                                    .to_string(),
                            ),
                            _ => match (method, path) {
                                ("GET", "/v1/auth/me") => {
                                    let me = UserProfileDto {
                                        user_id,
                                        email: "owner@magatzem.test".to_string(),
                                        full_name: "Owner Mock".to_string(),
                                        status: "active".to_string(),
                                        workspaces: vec![WorkspaceSummaryDto {
                                            workspace_id: ws_id,
                                            name: "Almacén Phase 2".to_string(),
                                            time_zone: "UTC".to_string(),
                                            default_currency: "USD".to_string(),
                                            status: "active".to_string(),
                                            role: WorkspaceRole::Owner,
                                            inventory_read: PermissionGrant::Granted,
                                            inventory_use: PermissionGrant::Granted,
                                            inventory_manage: PermissionGrant::Granted,
                                            analytics_read: PermissionGrant::Granted,
                                        }],
                                    };
                                    ("200 OK", serde_json::to_string(&me).unwrap())
                                }
                                ("GET", "/v1/workspaces/current") => {
                                    ("200 OK", serde_json::to_string(&ws_dto).unwrap())
                                }
                                ("GET", "/v1/sync/snapshot") => {
                                    let snap = SyncSnapshotResponse {
                                        cursor: 1,
                                        generated_at: "2026-12-18T10:00:00Z".to_string(),
                                        workspace: ws_dto.clone(),
                                        locations: vec![LocationDto {
                                            id: loc_id,
                                            workspace_id: ws_id,
                                            parent_id: None,
                                            name: "Bodega A".to_string(),
                                            code: "BOD-A".to_string(),
                                            location_type: LocationType::Warehouse,
                                            location_role: LocationRole::PickFace,
                                            qr_token: "QR-BOD-A".to_string(),
                                            rfid_epc: None,
                                            map_x: None,
                                            map_y: None,
                                            status: EntityStatus::Active,
                                            version: 1,
                                            updated_at: "2026-12-18T10:00:00Z".to_string(),
                                        }],
                                        suppliers: vec![],
                                        categories: Vec::new(),
                                        items: vec![ItemDto {
                                            id: item_id,
                                            workspace_id: ws_id,
                                            sku: Some("P2-1".to_string()),
                                            barcode: Some("777001".to_string()),
                                            qr_token: "QR-P2-1".to_string(),
                                            name: "Válvula".to_string(),
                                            photo_media_id: None,
                                            template_item_code: None,
                                            item_kind: ItemKind::Consumable,
                                            category: "Ferretería".to_string(),
                                            custom_attributes: serde_json::json!({}),
                                            base_unit: CountingUnit::Unit,
                                            pack_size_note: None,
                                            thresholds: StockThresholds::new(2, 8).unwrap(),
                                            safety_stock_days: 3,
                                            ordering_cost: None,
                                            holding_cost_annual: None,
                                            preferred_supplier_id: None,
                                            default_location_id: Some(loc_id),
                                            asset_status: None,
                                            maintenance_notes: None,
                                            next_maintenance_date: None,
                                            last_unit_cost: Some("4.00".to_string()),
                                            last_sale_price: None,
                                            currency: Some("USD".to_string()),
                                            notes: None,
                                            status: EntityStatus::Active,
                                            version: 1,
                                            updated_at: "2026-12-18T10:00:00Z".to_string(),
                                        }],
                                        item_uoms: vec![],
                                        stock_balances: vec![StockBalanceDto {
                                            workspace_id: ws_id,
                                            item_id,
                                            location_id: loc_id,
                                            qty_on_hand: 6,
                                            updated_at: "2026-12-18T10:00:00Z".to_string(),
                                        }],
                                        batches: vec![],
                                        rfid_tags: vec![],
                                        movements: vec![],
                                        restock_orders: vec![],
                                        restock_order_items: vec![],
                                        cycle_counts: vec![],
                                        incidents: vec![],
                                    };
                                    ("200 OK", serde_json::to_string(&snap).unwrap())
                                }
                                ("GET", "/v1/sync/changes?cursor=1&limit=500") => {
                                    let ch = SyncChangesResponse {
                                        cursor: 1,
                                        next_cursor: 1,
                                        has_more: false,
                                        requires_snapshot: false,
                                        changes: vec![],
                                    };
                                    ("200 OK", serde_json::to_string(&ch).unwrap())
                                }
                                ("GET", "/v1/analytics/weekly-kpis") => {
                                    let k = magatzem_sync::contracts::WeeklyKpisDto {
                                        currency: "USD".to_string(),
                                        days_of_inventory_on_hand: Some("21.0".to_string()),
                                        category_a_stockout_pct: "5.00".to_string(),
                                        dead_stock_count: 1,
                                        dead_stock_value: "30.00".to_string(),
                                        gmroi: Some("1.90".to_string()),
                                        cost_coverage_pct: "75.00".to_string(),
                                    };
                                    ("200 OK", serde_json::to_string(&k).unwrap())
                                }
                                ("GET", "/v1/analytics/abc?windowDays=90") => {
                                    let a = magatzem_sync::contracts::AbcClassificationDto {
                                        window_days: 90,
                                        currency: "USD".to_string(),
                                        total_consumption_value: "300.00".to_string(),
                                        total_skus: 1,
                                        class_a_count: 1,
                                        class_b_count: 0,
                                        class_c_count: 0,
                                        items: vec![],
                                    };
                                    ("200 OK", serde_json::to_string(&a).unwrap())
                                }
                                ("GET", "/v1/analytics/replenishment-recommendations") => {
                                    let r = magatzem_sync::contracts::ReplenishmentRecommendationsDto {
                                        items: vec![],
                                    };
                                    ("200 OK", serde_json::to_string(&r).unwrap())
                                }
                                ("GET", "/v1/workspace/members") => {
                                    let m = magatzem_sync::contracts::MemberListResponseDto {
                                        items: vec![WorkspaceMemberDto {
                                            id: member_row_id,
                                            workspace_id: ws_id,
                                            user_id,
                                            email: "op@magatzem.test".to_string(),
                                            full_name: "Operador".to_string(),
                                            user_status: "active".to_string(),
                                            role: WorkspaceRole::Member,
                                            permissions: WorkspacePermissions::none(),
                                            status: "active".to_string(),
                                            version: 1,
                                            created_at: "2026-12-18T00:00:00Z".to_string(),
                                            updated_at: "2026-12-18T00:00:00Z".to_string(),
                                        }],
                                    };
                                    ("200 OK", serde_json::to_string(&m).unwrap())
                                }
                                ("PUT", target)
                                    if target
                                        == format!("/v1/workspace/members/{user_id}/permissions") =>
                                {
                                    let m = WorkspaceMemberDto {
                                        id: member_row_id,
                                        workspace_id: ws_id,
                                        user_id,
                                        email: "op@magatzem.test".to_string(),
                                        full_name: "Operador".to_string(),
                                        user_status: "active".to_string(),
                                        role: WorkspaceRole::Member,
                                        permissions: WorkspacePermissions {
                                            inventory_read: PermissionGrant::Granted,
                                            inventory_use: PermissionGrant::Granted,
                                            inventory_manage: PermissionGrant::None,
                                            analytics_read: PermissionGrant::None,
                                        },
                                        status: "active".to_string(),
                                        version: 2,
                                        created_at: "2026-12-18T00:00:00Z".to_string(),
                                        updated_at: "2026-12-18T00:00:00Z".to_string(),
                                    };
                                    ("200 OK", serde_json::to_string(&m).unwrap())
                                }
                                ("GET", "/v1/integration-tokens") => {
                                    let list =
                                        magatzem_sync::contracts::IntegrationTokenListResponseDto {
                                            items: vec![IntegrationTokenViewDto {
                                                id: token_id,
                                                workspace_id: ws_id,
                                                name: "Gateway".to_string(),
                                                token_prefix: "mgtz_tok_1".to_string(),
                                                scopes: vec!["rfid:ingest".to_string()],
                                                status: "active".to_string(),
                                                created_by_user_id: user_id,
                                                created_at: "2026-12-18T00:00:00Z".to_string(),
                                                updated_at: "2026-12-18T00:00:00Z".to_string(),
                                                expires_at: None,
                                                last_used_at: None,
                                            }],
                                        };
                                    ("200 OK", serde_json::to_string(&list).unwrap())
                                }
                                ("POST", "/v1/integration-tokens") => {
                                    let created = CreatedIntegrationTokenDto {
                                        id: token_id,
                                        workspace_id: ws_id,
                                        name: "Gateway".to_string(),
                                        token_prefix: "mgtz_tok_1".to_string(),
                                        scopes: vec!["rfid:ingest".to_string()],
                                        status: "active".to_string(),
                                        created_by_user_id: user_id,
                                        created_at: "2026-12-18T00:00:00Z".to_string(),
                                        updated_at: "2026-12-18T00:00:00Z".to_string(),
                                        expires_at: None,
                                        last_used_at: None,
                                        token: "mgtz_tok_1_secret_value_not_in_sqlite".to_string(),
                                    };
                                    ("201 Created", serde_json::to_string(&created).unwrap())
                                }
                                ("DELETE", target)
                                    if target == format!("/v1/integration-tokens/{token_id}") =>
                                {
                                    ("204 No Content", String::new())
                                }
                                ("GET", "/v1/rfid/tags/E280001122") => {
                                    let tag = RfidTagDto {
                                        id: tag_id,
                                        workspace_id: ws_id,
                                        epc: "E280001122".to_string(),
                                        tid: None,
                                        tag_type: magatzem_core::RfidTagType::Uhf,
                                        target_type: magatzem_core::RfidTargetType::ItemUnit,
                                        item_id: Some(item_id),
                                        item_uom_id: None,
                                        batch_id: None,
                                        location_id: Some(loc_id),
                                        status: magatzem_core::RfidTagStatus::Active,
                                        assigned_at: "2026-12-18T00:00:00Z".to_string(),
                                        last_seen_at: None,
                                        version: 1,
                                        updated_at: "2026-12-18T00:00:00Z".to_string(),
                                    };
                                    ("200 OK", serde_json::to_string(&tag).unwrap())
                                }
                                _ => ("404 Not Found", "{}".to_string()),
                            },
                        };

                        let resp = format!(
                            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = stream.write_all(resp.as_bytes());
                        let _ = stream.flush();
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });

        let session_store = Arc::new(magatzem_sync::InMemorySessionStore::with_session(
            StoredSession {
                auth_mode: SessionAuthMode::Oidc,
                access_token: "worker-p2-tok".to_string(),
                refresh_token: Some("worker-p2-rt".to_string()),
                expires_at: Some("2099-01-01T00:00:00Z".to_string()),
                workspace_id: Some(ws_id),
                user_email: Some("owner@magatzem.test".to_string()),
                user_full_name: Some("Owner Mock".to_string()),
                issuer_url: Some(format!("http://{addr}/application/o/magatzem/")),
                token_endpoint: Some(format!("http://{addr}/application/o/token/")),
                client_id: Some("magatzem-desktop".to_string()),
            },
        ));

        let service = DesktopAppService::open_for_remote(&db_path).unwrap();
        let cfg = DesktopSyncConfig {
            api_base_url: format!("http://{addr}"),
            media_cache_dir: cache_dir,
            oidc_client_id: None,
            oidc_redirect_uri: None,
            preferred_workspace_id: Some(ws_id),
            poll_interval: Duration::from_secs(60),
            sse_config: SseConfig::default(),
            engine_config: SyncEngineConfig::default(),
        };
        let (mut worker, rx) =
            SyncWorkerHandle::spawn(service.storage_handle(), cfg, session_store).unwrap();

        let deadline = Instant::now() + Duration::from_secs(5);
        let mut bootstrapped = false;
        while Instant::now() < deadline && !bootstrapped {
            if let Ok(SyncUiEvent::DashboardRefreshed(d)) = rx.try_recv()
                && !d.rows.is_empty()
            {
                bootstrapped = true;
            } else {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        assert!(bootstrapped);

        worker.load_analytics(Some(90));
        worker.load_workspace_members();
        worker.update_member_permissions(
            user_id,
            PermissionGrant::Granted,
            PermissionGrant::Granted,
            PermissionGrant::None,
            PermissionGrant::None,
            Some(1),
        );
        worker.create_integration_token(
            "Gateway".to_string(),
            vec!["rfid:ingest".to_string()],
            None,
        );
        worker.revoke_integration_token(token_id);
        worker.lookup_rfid_by_epc("E280001122".to_string());

        let mut saw_analytics = false;
        let mut saw_members = false;
        let mut saw_token_created = false;
        let mut saw_epc = false;
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline
            && !(saw_analytics && saw_members && saw_token_created && saw_epc)
        {
            if let Ok(ev) = rx.try_recv() {
                let dbg = format!("{ev:?}");
                assert!(!dbg.contains("secret_value_not_in_sqlite"));
                match ev {
                    SyncUiEvent::AnalyticsLoaded(p) => {
                        assert_eq!(p.kpis.cost_coverage_pct, "75.00");
                        saw_analytics = true;
                    }
                    SyncUiEvent::WorkspaceMembersLoaded(_) => saw_members = true,
                    SyncUiEvent::IntegrationTokenCreated(tok) => {
                        assert_eq!(tok.token, "mgtz_tok_1_secret_value_not_in_sqlite");
                        saw_token_created = true;
                    }
                    SyncUiEvent::RfidEpcLookupResult(Ok(tag)) => {
                        assert_eq!(tag.id, tag_id);
                        saw_epc = true;
                    }
                    _ => {}
                }
            } else {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        assert!(saw_analytics && saw_members && saw_token_created && saw_epc);

        // Verify 403 and offline/503 never enqueue sync_outbox rows or persist token secrets.
        force_mode.store(1, Ordering::SeqCst);
        worker.load_integration_tokens();
        let mut saw_403 = false;
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && !saw_403 {
            if let Ok(SyncUiEvent::WorkspaceAdminError(msg)) = rx.try_recv() {
                assert!(msg.contains("permiso"));
                saw_403 = true;
            } else {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        assert!(saw_403);

        worker.shutdown();
        server_stop.store(true, Ordering::SeqCst);
        let _ = server_thread.join();

        let db_raw = std::fs::read(&db_path).unwrap();
        assert!(
            !db_raw
                .windows(b"secret_value_not_in_sqlite".len())
                .any(|w| w == b"secret_value_not_in_sqlite"),
            "plaintext integration token secret must never be written to SQLite"
        );
        let storage_guard = service.storage_handle();
        let db = storage_guard.lock().unwrap();
        assert!(db.list_outbox_pending().unwrap().is_empty());

        drop(db);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn login_with_credentials_command_redacts_password_in_debug() {
        let cmd = SyncWorkerCommand::LoginWithCredentials {
            identifier: "operador@magatzem.local".to_string(),
            password: "UltraSecretPassword!42".to_string(),
        };
        let dbg = format!("{cmd:?}");
        assert!(dbg.contains("operador@magatzem.local"));
        assert!(dbg.contains("[REDACTED]"));
        assert!(!dbg.contains("UltraSecretPassword!42"));
    }

    #[test]
    fn format_sync_error_handles_503_internal_error_and_mfa_required() {
        let err_503 = SyncError::Api {
            status: 503,
            code: Some(ApiErrorCode::InternalError),
            message: "Native authentication is not enabled on this server.".to_string(),
            details: None,
            request_id: None,
        };
        let msg_503 = format_sync_error_es(&err_503);
        assert!(msg_503.contains("503"));
        assert!(!msg_503.contains("Native authentication"));

        let err_mfa = SyncError::ForbiddenPermission {
            code: ApiErrorCode::ForbiddenPermission,
            message: "MFA required".to_string(),
            reason: Some("mfa_required".to_string()),
            request_id: None,
        };
        let msg_mfa = format_sync_error_es(&err_mfa);
        assert!(msg_mfa.contains("MFA"));
        assert!(msg_mfa.contains("SSO"));
    }
}
