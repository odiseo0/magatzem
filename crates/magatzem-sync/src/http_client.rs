//! Blocking HTTPS/TLS REST client for `magatzem-api` (`/v1/*`) built on `ureq = "=3.6.0"`.
//!
//! Uses `TlsProvider::NativeTls` explicitly (so Windows SChannel / OS trust stores are used
//! without `aws-lc-rs`/`cmake`/`nasm`) and `.http_status_as_error(false)` so `4xx`/`5xx`
//! payloads can be decoded via [`ApiErrorEnvelope`].
//!
//! Sources:
//! - https://docs.rs/ureq/3.6.0/ureq/tls/enum.TlsProvider.html#variant.NativeTls
//! - https://docs.rs/ureq/3.6.0/ureq/config/struct.ConfigBuilder.html#method.http_status_as_error
//! - https://docs.rs/ureq/3.6.0/ureq/config/struct.ConfigBuilder.html#method.https_only

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use magatzem_core::ApiErrorCode;
use serde::Serialize;
use serde::de::DeserializeOwned;
use url::Url;
use uuid::Uuid;

use crate::auth::{
    AuthManager, RefreshedTokens, TokenRefreshRequest, TokenRefreshTarget, TokenRefresher,
};
use crate::contracts::{
    AbcClassificationDto, ApiErrorEnvelope, AuthLoginRequestDto, AuthLogoutRequestDto,
    AuthPublicConfigDto, AuthRefreshRequestDto, AuthTokenPairDto, ConfirmMediaResponse,
    CreateIntegrationTokenRequestDto, CreatedIntegrationTokenDto, HEADER_AUTHORIZATION,
    HEADER_DEVICE_ID, HEADER_IDEMPOTENCY_KEY, HEADER_WORKSPACE_ID,
    IntegrationTokenListResponseDto, MemberListResponseDto, PresignDownloadResponse,
    PresignUploadRequest, PresignUploadResponse, ReplenishmentRecommendationsDto,
    ResolveEscalatedConflictRequest, ResolveEscalatedConflictResponse, RfidTagDto,
    SyncChangesResponse, SyncOperationEnvelope, SyncOperationsRequest, SyncOperationsResponse,
    SyncSnapshotResponse, UpdateMemberPermissionsRequestDto, UserProfileDto, WeeklyKpisDto,
    WorkspaceCurrentDto, WorkspaceMemberDto,
};
use crate::error::{SyncError, SyncResult};
use crate::oidc::refresh_oidc_token;
use crate::session_store::SessionAuthMode;

const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_JSON_RESPONSE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_ERROR_RESPONSE_BYTES: u64 = 64 * 1024;
const MAX_SYNC_CHANGES_LIMIT: u32 = 500;
const ERROR_SNIPPET_LIMIT: usize = 256;

/// Validates `magatzem-api` base URL: requires `https://`, except `http://127.0.0.1` or `http://localhost`.
pub fn validate_api_base_url(raw: &str) -> SyncResult<Url> {
    validate_https_or_loopback_url(raw, "API base URL", false)
}

pub(crate) fn validate_https_or_loopback_url(
    raw: &str,
    label: &str,
    allow_query: bool,
) -> SyncResult<Url> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(SyncError::InvalidBaseUrl {
            message: format!("{label} must not be empty"),
        });
    }
    let url = Url::parse(trimmed).map_err(|err| SyncError::InvalidBaseUrl {
        message: format!("failed to parse {label}: {err}"),
    })?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err(SyncError::InvalidBaseUrl {
            message: format!("{label} must not contain embedded credentials"),
        });
    }
    if (!allow_query && url.query().is_some()) || url.fragment().is_some() {
        return Err(SyncError::InvalidBaseUrl {
            message: format!("{label} must not include disallowed query string or fragment"),
        });
    }

    let Some(host) = url.host_str() else {
        return Err(SyncError::InvalidBaseUrl {
            message: format!("{label} must include a hostname"),
        });
    };
    if host.is_empty() {
        return Err(SyncError::InvalidBaseUrl {
            message: format!("{label} host must not be empty"),
        });
    }

    match url.scheme() {
        "https" => Ok(url),
        "http" if matches!(host, "127.0.0.1" | "localhost") => Ok(url),
        "http" => Err(SyncError::InvalidBaseUrl {
            message: format!(
                "{label}: plain HTTP is only allowed for loopback hosts (127.0.0.1/localhost), got '{host}'"
            ),
        }),
        other => Err(SyncError::InvalidBaseUrl {
            message: format!("{label}: unsupported URL scheme '{other}', expected https"),
        }),
    }
}

/// Configuration for [`ApiHttpClient`] and `SseClient`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiClientConfig {
    base_url: Url,
    pub device_id: Uuid,
    pub connect_timeout: Duration,
    pub request_timeout: Duration,
}

impl ApiClientConfig {
    /// Builds a validated [`ApiClientConfig`] with standard connect/request timeouts.
    pub fn new(base_url: &str, device_id: Uuid) -> SyncResult<Self> {
        let base_url = validate_api_base_url(base_url)?;
        Ok(Self {
            base_url,
            device_id,
            connect_timeout: DEFAULT_CONNECT_TIMEOUT,
            request_timeout: DEFAULT_REQUEST_TIMEOUT,
        })
    }

    /// Returns the validated API base URL.
    #[must_use]
    pub const fn base_url(&self) -> &Url {
        &self.base_url
    }

    /// Overrides connect and per-call request timeouts (useful in integration tests).
    #[must_use]
    pub const fn with_timeouts(mut self, connect_timeout: Duration, request_timeout: Duration) -> Self {
        self.connect_timeout = connect_timeout;
        self.request_timeout = request_timeout;
        self
    }

    /// Builds a full URL for a `/v1/...` path and optional pre-formatted query string.
    pub fn endpoint_url(&self, path: &str) -> SyncResult<String> {
        let mut url = self.base_url.clone();
        let base_path = url.path().trim_end_matches('/').to_string();
        let suffix = path.trim_start_matches('/');
        let combined = if base_path.is_empty() {
            format!("/{suffix}")
        } else {
            format!("{base_path}/{suffix}")
        };
        if let Some((path_only, query)) = combined.split_once('?') {
            url.set_path(path_only);
            url.set_query(Some(query));
        } else {
            url.set_path(&combined);
            url.set_query(None);
        }
        Ok(url.to_string())
    }
}

/// Shared blocking HTTPS REST client for `magatzem-api`.
#[derive(Clone)]
pub struct ApiHttpClient {
    config: ApiClientConfig,
    agent: ureq::Agent,
    auth: Arc<AuthManager>,
}

impl fmt::Debug for ApiHttpClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ApiHttpClient")
            .field("base_url", &self.config.base_url.as_str())
            .field("device_id", &self.config.device_id)
            .field("auth", &self.auth)
            .finish()
    }
}

impl ApiHttpClient {
    /// Creates an [`ApiHttpClient`] configured with `TlsProvider::NativeTls` and
    /// `.http_status_as_error(false)`.
    pub fn new(config: ApiClientConfig, auth: Arc<AuthManager>) -> Self {
        let agent = build_native_tls_agent(
            config.base_url.scheme() == "https",
            config.connect_timeout,
            Some(config.request_timeout),
            None,
            None,
            None,
        );
        Self {
            config,
            agent,
            auth,
        }
    }

    /// Returns the immutable client configuration.
    #[must_use]
    pub const fn config(&self) -> &ApiClientConfig {
        &self.config
    }

    /// Returns the shared [`AuthManager`] coordinator.
    #[must_use]
    pub fn auth(&self) -> &Arc<AuthManager> {
        &self.auth
    }

    /// Fetches public Authentik OIDC bootstrap parameters (`GET /v1/auth/config`, public, no `X-Workspace-Id`).
    pub fn fetch_auth_config(&self) -> SyncResult<AuthPublicConfigDto> {
        let url = self.config.endpoint_url("/v1/auth/config")?;
        let mut resp = self
            .agent
            .get(&url)
            .header(HEADER_DEVICE_ID, &self.config.device_id.to_string())
            .call()
            .map_err(map_ureq_error)?;
        let status = resp.status().as_u16();
        if !(200..=299).contains(&status) {
            let err_text = read_error_body_string(&mut resp)?;
            return Err(map_http_error(status, &err_text));
        }
        let text = read_response_body_string(&mut resp)?;
        let cfg: AuthPublicConfigDto =
            serde_json::from_str(&text).map_err(|err| SyncError::Serialization {
                message: format!("failed to decode /v1/auth/config response: {err}"),
            })?;
        if cfg.provider != "authentik" {
            return Err(SyncError::InvalidInput {
                message: format!(
                    "unsupported auth provider '{}' from /v1/auth/config",
                    cfg.provider
                ),
            });
        }
        Ok(cfg)
    }

    /// Queries `GET /v1/auth/me` (authenticated user profile + active workspaces, never sends `X-Workspace-Id`).
    pub fn fetch_auth_me(&self) -> SyncResult<UserProfileDto> {
        self.execute_protected_json("GET", "/v1/auth/me", None, None, None::<&()>)
    }

    /// Authenticates with username/email and password via `POST /v1/auth/login` (public, no `X-Workspace-Id`).
    pub fn login_with_credentials(
        &self,
        identifier: &str,
        password: &str,
    ) -> SyncResult<AuthTokenPairDto> {
        let trimmed = identifier.trim();
        if trimmed.is_empty() || password.is_empty() {
            return Err(SyncError::InvalidInput {
                message: "identifier and password must not be blank".to_string(),
            });
        }
        let url = self.config.endpoint_url("/v1/auth/login")?;
        let req_body = AuthLoginRequestDto {
            identifier: trimmed.to_string(),
            password: password.to_string(),
            device_id: Some(self.config.device_id.to_string()),
        };
        let bytes = serde_json::to_vec(&req_body).map_err(|err| SyncError::Serialization {
            message: format!("failed to encode /v1/auth/login request: {err}"),
        })?;
        let mut resp = self
            .agent
            .post(&url)
            .header(HEADER_DEVICE_ID, &self.config.device_id.to_string())
            .header("Content-Type", "application/json")
            .send(bytes.as_slice())
            .map_err(map_ureq_error)?;
        let status = resp.status().as_u16();
        if !(200..=299).contains(&status) {
            let err_text = read_error_body_string(&mut resp)?;
            return Err(map_http_error(status, &err_text));
        }
        let text = read_response_body_string(&mut resp)?;
        let pair: AuthTokenPairDto =
            serde_json::from_str(&text).map_err(|err| SyncError::Serialization {
                message: format!("failed to decode /v1/auth/login response: {err}"),
            })?;
        if pair.access_token.trim().is_empty() || pair.refresh_token.trim().is_empty() {
            return Err(SyncError::Serialization {
                message: "/v1/auth/login returned blank accessToken or refreshToken".to_string(),
            });
        }
        Ok(pair)
    }

    /// Rotates an opaque native refresh token via `POST /v1/auth/refresh`.
    ///
    /// Returns `SyncError::SessionExpired` only on definitive `400`/`401`/`422` rejection;
    /// transient network or `5xx` responses preserve the stored session for retry.
    pub fn refresh_native_session(&self, refresh_token: &str) -> SyncResult<AuthTokenPairDto> {
        let trimmed = refresh_token.trim();
        if trimmed.is_empty() {
            return Err(SyncError::SessionExpired {
                message: "native refresh token is blank".to_string(),
            });
        }
        let url = self.config.endpoint_url("/v1/auth/refresh")?;
        let req_body = AuthRefreshRequestDto {
            refresh_token: trimmed.to_string(),
            device_id: Some(self.config.device_id.to_string()),
        };
        let bytes = serde_json::to_vec(&req_body).map_err(|err| SyncError::Serialization {
            message: format!("failed to encode /v1/auth/refresh request: {err}"),
        })?;
        let mut resp = self
            .agent
            .post(&url)
            .header(HEADER_DEVICE_ID, &self.config.device_id.to_string())
            .header("Content-Type", "application/json")
            .send(bytes.as_slice())
            .map_err(map_ureq_error)?;
        let status = resp.status().as_u16();
        if !(200..=299).contains(&status) {
            let err_text = read_error_body_string(&mut resp)?;
            return match status {
                401 => Err(SyncError::SessionExpired {
                    message: extract_error_message(
                        &err_text,
                        "native refresh token expired or revoked",
                    ),
                }),
                400 | 422 => Err(SyncError::SessionExpired {
                    message: extract_error_message(&err_text, "invalid native refresh token"),
                }),
                _ => Err(map_http_error(status, &err_text)),
            };
        }
        let text = read_response_body_string(&mut resp)?;
        let pair: AuthTokenPairDto =
            serde_json::from_str(&text).map_err(|err| SyncError::Serialization {
                message: format!("failed to decode /v1/auth/refresh response: {err}"),
            })?;
        if pair.access_token.trim().is_empty() || pair.refresh_token.trim().is_empty() {
            return Err(SyncError::Serialization {
                message: "/v1/auth/refresh returned blank accessToken or refreshToken".to_string(),
            });
        }
        Ok(pair)
    }

    /// Clears the local stored session immediately via [`AuthManager`], then sends a
    /// best-effort short-timeout remote revocation (`POST /v1/auth/logout`) for native sessions.
    pub fn logout(&self) -> SyncResult<()> {
        let remote_rt = self.auth.load_session().ok().flatten().and_then(|session| {
            (session.auth_mode == SessionAuthMode::Native)
                .then_some(session.refresh_token)
                .flatten()
                .filter(|r| !r.trim().is_empty())
        });

        let clear_res = self.auth.clear_session();

        if let Some(rt) = remote_rt
            && let Ok(url) = self.config.endpoint_url("/v1/auth/logout")
            && let Ok(bytes) = serde_json::to_vec(&AuthLogoutRequestDto {
                refresh_token: Some(rt),
            })
        {
            let short_timeout = Duration::from_secs(3);
            let agent = build_native_tls_agent(
                self.config.base_url.scheme() == "https",
                self.config.connect_timeout.min(short_timeout),
                Some(short_timeout),
                None,
                None,
                None,
            );
            let _ = agent
                .post(&url)
                .header(HEADER_DEVICE_ID, &self.config.device_id.to_string())
                .header("Content-Type", "application/json")
                .send(bytes.as_slice());
        }
        clear_res
    }

    /// Queries `GET /v1/workspaces/current` (always sends `X-Workspace-Id`).
    pub fn current_workspace(&self, workspace_id: Uuid) -> SyncResult<WorkspaceCurrentDto> {
        self.execute_protected_json(
            "GET",
            "/v1/workspaces/current",
            Some(workspace_id),
            None,
            None::<&()>,
        )
    }

    /// Fetches an initial `REPEATABLE READ` workspace snapshot from `GET /v1/sync/snapshot`.
    pub fn fetch_sync_snapshot(&self, workspace_id: Uuid) -> SyncResult<SyncSnapshotResponse> {
        self.execute_protected_json(
            "GET",
            "/v1/sync/snapshot",
            Some(workspace_id),
            None,
            None::<&()>,
        )
    }

    /// Fetches incremental deltas from `GET /v1/sync/changes?cursor={cursor}&limit={limit}`.
    pub fn fetch_sync_changes(
        &self,
        workspace_id: Uuid,
        cursor: i64,
        limit: u32,
    ) -> SyncResult<SyncChangesResponse> {
        if cursor < 0 {
            return Err(SyncError::InvalidInput {
                message: format!("sync cursor must be >= 0, got {cursor}"),
            });
        }
        if limit == 0 || limit > MAX_SYNC_CHANGES_LIMIT {
            return Err(SyncError::InvalidInput {
                message: format!(
                    "sync changes limit must be in 1..={MAX_SYNC_CHANGES_LIMIT}, got {limit}"
                ),
            });
        }
        let path = format!("/v1/sync/changes?cursor={cursor}&limit={limit}");
        self.execute_protected_json("GET", &path, Some(workspace_id), None, None::<&()>)
    }

    /// Pushes an ordered batch of outbox operations via `POST /v1/sync/operations`.
    pub fn push_sync_operations(
        &self,
        workspace_id: Uuid,
        operations: Vec<SyncOperationEnvelope>,
    ) -> SyncResult<SyncOperationsResponse> {
        let req = SyncOperationsRequest {
            device_id: self.config.device_id.to_string(),
            operations,
        };
        self.execute_protected_json(
            "POST",
            "/v1/sync/operations",
            Some(workspace_id),
            None,
            Some(&req),
        )
    }

    /// Requests a presigned Garage PUT URL via `POST /v1/media/presign-upload`.
    pub fn presign_media_upload(
        &self,
        workspace_id: Uuid,
        request: &PresignUploadRequest,
    ) -> SyncResult<PresignUploadResponse> {
        self.execute_protected_json(
            "POST",
            "/v1/media/presign-upload",
            Some(workspace_id),
            None,
            Some(request),
        )
    }

    /// Confirms an uploaded Garage object via `POST /v1/media/{mediaId}/confirm`.
    pub fn confirm_media_upload(
        &self,
        workspace_id: Uuid,
        media_id: Uuid,
        idempotency_key: Uuid,
    ) -> SyncResult<ConfirmMediaResponse> {
        let path = format!("/v1/media/{media_id}/confirm");
        self.execute_protected_json(
            "POST",
            &path,
            Some(workspace_id),
            Some(idempotency_key),
            None::<&()>,
        )
    }

    /// Requests a presigned Garage GET URL via `GET /v1/media/{mediaId}/presign-download`.
    pub fn presign_media_download(
        &self,
        workspace_id: Uuid,
        media_id: Uuid,
    ) -> SyncResult<PresignDownloadResponse> {
        let path = format!("/v1/media/{media_id}/presign-download");
        self.execute_protected_json("GET", &path, Some(workspace_id), None, None::<&()>)
    }

    /// Online-only conflict reconciliation adapter (`ResolveEscalatedSyncConflict`, `docs/api-v1.md` §3).
    ///
    /// Provisional wire adapter (`POST /v1/sync/conflicts/{operationId}/resolve`) isolated here
    /// for 1:1 alignment once `magatzem-api` exports `contracts/api-v1/`.
    pub fn resolve_escalated_sync_conflict(
        &self,
        workspace_id: Uuid,
        request: &ResolveEscalatedConflictRequest,
        idempotency_key: Uuid,
    ) -> SyncResult<ResolveEscalatedConflictResponse> {
        let path = format!("/v1/sync/conflicts/{}/resolve", request.operation_id);
        self.execute_protected_json(
            "POST",
            &path,
            Some(workspace_id),
            Some(idempotency_key),
            Some(request),
        )
    }

    /// Online-only weekly executive KPIs (`GET /v1/analytics/weekly-kpis`).
    pub fn fetch_weekly_kpis(&self, workspace_id: Uuid) -> SyncResult<WeeklyKpisDto> {
        self.execute_protected_json(
            "GET",
            "/v1/analytics/weekly-kpis",
            Some(workspace_id),
            None,
            None::<&()>,
        )
    }

    /// Online-only Pareto 80/15/5 classification (`GET /v1/analytics/abc?windowDays={90|180}`).
    pub fn fetch_abc_classification(
        &self,
        workspace_id: Uuid,
        window_days: Option<u32>,
    ) -> SyncResult<AbcClassificationDto> {
        let path = match window_days {
            None => "/v1/analytics/abc".to_string(),
            Some(90 | 180) => format!("/v1/analytics/abc?windowDays={}", window_days.unwrap()),
            Some(other) => {
                return Err(SyncError::InvalidInput {
                    message: format!("ABC windowDays must be 90 or 180, got {other}"),
                });
            }
        };
        self.execute_protected_json("GET", &path, Some(workspace_id), None, None::<&()>)
    }

    /// Online-only dynamic ROP & suggested order quantities (`GET /v1/analytics/replenishment-recommendations`).
    pub fn fetch_replenishment_recommendations(
        &self,
        workspace_id: Uuid,
    ) -> SyncResult<ReplenishmentRecommendationsDto> {
        self.execute_protected_json(
            "GET",
            "/v1/analytics/replenishment-recommendations",
            Some(workspace_id),
            None,
            None::<&()>,
        )
    }

    /// Online-only workspace member RBAC directory (`GET /v1/workspace/members`).
    pub fn fetch_workspace_members(&self, workspace_id: Uuid) -> SyncResult<MemberListResponseDto> {
        self.execute_protected_json(
            "GET",
            "/v1/workspace/members",
            Some(workspace_id),
            None,
            None::<&()>,
        )
    }

    /// Online-only member permission update (`PUT /v1/workspace/members/{userId}/permissions`).
    pub fn update_member_permissions(
        &self,
        workspace_id: Uuid,
        user_id: Uuid,
        request: &UpdateMemberPermissionsRequestDto,
    ) -> SyncResult<WorkspaceMemberDto> {
        let path = format!("/v1/workspace/members/{user_id}/permissions");
        self.execute_protected_json("PUT", &path, Some(workspace_id), None, Some(request))
    }

    /// Online-only integration token list without secrets (`GET /v1/integration-tokens`).
    pub fn fetch_integration_tokens(
        &self,
        workspace_id: Uuid,
    ) -> SyncResult<IntegrationTokenListResponseDto> {
        self.execute_protected_json(
            "GET",
            "/v1/integration-tokens",
            Some(workspace_id),
            None,
            None::<&()>,
        )
    }

    /// Online-only integration token creation returning plaintext once (`POST /v1/integration-tokens`).
    pub fn create_integration_token(
        &self,
        workspace_id: Uuid,
        request: &CreateIntegrationTokenRequestDto,
    ) -> SyncResult<CreatedIntegrationTokenDto> {
        self.execute_protected_json(
            "POST",
            "/v1/integration-tokens",
            Some(workspace_id),
            None,
            Some(request),
        )
    }

    /// Online-only integration token revocation (`DELETE /v1/integration-tokens/{tokenId}`, `204 No Content`).
    pub fn revoke_integration_token(&self, workspace_id: Uuid, token_id: Uuid) -> SyncResult<()> {
        let path = format!("/v1/integration-tokens/{token_id}");
        let url = self.config.endpoint_url(&path)?;
        self.execute_protected_url_empty("DELETE", &url, Some(workspace_id), None)
    }

    /// Online-only RFID tag lookup by EPC (`GET /v1/rfid/tags/{epc}` with safe path-segment encoding).
    pub fn lookup_rfid_tag_by_epc(&self, workspace_id: Uuid, epc: &str) -> SyncResult<RfidTagDto> {
        let trimmed = epc.trim();
        if trimmed.is_empty() {
            return Err(SyncError::InvalidInput {
                message: "RFID EPC must not be empty".to_string(),
            });
        }
        let mut url = self.config.base_url().clone();
        url.set_query(None);
        url.set_fragment(None);
        {
            let mut segments = url.path_segments_mut().map_err(|_| SyncError::InvalidInput {
                message: "API base URL cannot accept RFID EPC path segments".to_string(),
            })?;
            segments.pop_if_empty();
            segments.extend(["v1", "rfid", "tags", trimmed]);
        }
        self.execute_protected_url_json(
            "GET",
            url.as_str(),
            "/v1/rfid/tags/{epc}",
            Some(workspace_id),
            None,
            None::<&()>,
        )
    }

    /// Shared protected JSON execution path with single-flight `401` refresh and one retry.
    pub(crate) fn execute_protected_json<B, T>(
        &self,
        method: &'static str,
        path: &str,
        workspace_id: Option<Uuid>,
        idempotency_key: Option<Uuid>,
        body: Option<&B>,
    ) -> SyncResult<T>
    where
        B: Serialize + ?Sized,
        T: DeserializeOwned,
    {
        let url = self.config.endpoint_url(path)?;
        self.execute_protected_url_json(method, &url, path, workspace_id, idempotency_key, body)
    }

    fn execute_protected_url_json<B, T>(
        &self,
        method: &'static str,
        url: &str,
        label: &str,
        workspace_id: Option<Uuid>,
        idempotency_key: Option<Uuid>,
        body: Option<&B>,
    ) -> SyncResult<T>
    where
        B: Serialize + ?Sized,
        T: DeserializeOwned,
    {
        let payload = body
            .map(|b| {
                serde_json::to_vec(b).map_err(|err| SyncError::Serialization {
                    message: format!("failed to serialize request body: {err}"),
                })
            })
            .transpose()?;
        let final_text = self.execute_protected_url_raw(
            method,
            url,
            workspace_id,
            idempotency_key,
            payload.as_deref(),
        )?;
        serde_json::from_str(&final_text).map_err(|err| SyncError::Serialization {
            message: format!("failed to decode API response for {label}: {err}"),
        })
    }

    fn execute_protected_url_empty(
        &self,
        method: &'static str,
        url: &str,
        workspace_id: Option<Uuid>,
        idempotency_key: Option<Uuid>,
    ) -> SyncResult<()> {
        let _ = self.execute_protected_url_raw(method, url, workspace_id, idempotency_key, None)?;
        Ok(())
    }

    fn execute_protected_url_raw(
        &self,
        method: &'static str,
        url: &str,
        workspace_id: Option<Uuid>,
        idempotency_key: Option<Uuid>,
        payload: Option<&[u8]>,
    ) -> SyncResult<String> {
        let first_session = self.auth.valid_access_token(self)?;
        let (status, text) = self.send_once(
            method,
            url,
            &first_session.access_token,
            workspace_id,
            idempotency_key,
            payload,
        )?;

        let (final_status, final_text) = if status == 401 {
            let refreshed = self
                .auth
                .refresh_after_unauthorized(&first_session.access_token, self)?;
            let (retry_status, retry_text) = self.send_once(
                method,
                url,
                &refreshed.access_token,
                workspace_id,
                idempotency_key,
                payload,
            )?;
            if retry_status == 401 {
                let _ = self
                    .auth
                    .clear_session_if_access_token(&refreshed.access_token);
                return Err(SyncError::SessionExpired {
                    message: extract_error_message(
                        &retry_text,
                        "access token rejected after single refresh attempt",
                    ),
                });
            }
            (retry_status, retry_text)
        } else {
            (status, text)
        };

        if !(200..=299).contains(&final_status) {
            return Err(map_http_error(final_status, &final_text));
        }

        Ok(final_text)
    }

    fn send_once(
        &self,
        method: &'static str,
        url: &str,
        access_token: &str,
        workspace_id: Option<Uuid>,
        idempotency_key: Option<Uuid>,
        payload: Option<&[u8]>,
    ) -> SyncResult<(u16, String)> {
        let device_str = self.config.device_id.to_string();
        let auth_header = format!("Bearer {access_token}");
        let mut resp = match method {
            "GET" => apply_protected_headers(
                self.agent.get(url),
                &auth_header,
                &device_str,
                workspace_id,
                idempotency_key,
            )
            .call()
            .map_err(map_ureq_error)?,
            "DELETE" => apply_protected_headers(
                self.agent.delete(url),
                &auth_header,
                &device_str,
                workspace_id,
                idempotency_key,
            )
            .call()
            .map_err(map_ureq_error)?,
            "POST" => {
                let req = apply_protected_headers(
                    self.agent.post(url),
                    &auth_header,
                    &device_str,
                    workspace_id,
                    idempotency_key,
                );
                if let Some(bytes) = payload {
                    req.header("Content-Type", "application/json")
                        .send(bytes)
                        .map_err(map_ureq_error)?
                } else {
                    req.send_empty().map_err(map_ureq_error)?
                }
            }
            "PUT" => {
                let req = apply_protected_headers(
                    self.agent.put(url),
                    &auth_header,
                    &device_str,
                    workspace_id,
                    idempotency_key,
                );
                if let Some(bytes) = payload {
                    req.header("Content-Type", "application/json")
                        .send(bytes)
                        .map_err(map_ureq_error)?
                } else {
                    req.send_empty().map_err(map_ureq_error)?
                }
            }
            other => {
                return Err(SyncError::InvalidInput {
                    message: format!("unsupported HTTP method {other}"),
                });
            }
        };

        let status = resp.status().as_u16();
        let text = if (200..=299).contains(&status) {
            read_response_body_string(&mut resp)?
        } else {
            read_error_body_string(&mut resp)?
        };
        Ok((status, text))
    }
}

pub(crate) fn build_native_tls_agent(
    https_only: bool,
    connect_timeout: Duration,
    per_call_timeout: Option<Duration>,
    recv_response_timeout: Option<Duration>,
    per_read_timeout: Option<Duration>,
    recv_body_timeout: Option<Duration>,
) -> ureq::Agent {
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::NativeTls)
        .build();
    let agent_config = ureq::Agent::config_builder()
        .tls_config(tls)
        .http_status_as_error(false)
        .https_only(https_only)
        .max_redirects(0)
        .timeout_connect(Some(connect_timeout))
        .timeout_per_call(per_call_timeout)
        .timeout_recv_response(recv_response_timeout)
        .timeout_per_read(per_read_timeout)
        .timeout_recv_body(recv_body_timeout)
        .build();
    ureq::Agent::new_with_config(agent_config)
}

fn apply_protected_headers<B>(
    mut req: ureq::RequestBuilder<B>,
    auth_header: &str,
    device_id: &str,
    workspace_id: Option<Uuid>,
    idempotency_key: Option<Uuid>,
) -> ureq::RequestBuilder<B> {
    req = req
        .header(HEADER_AUTHORIZATION, auth_header)
        .header(HEADER_DEVICE_ID, device_id);
    if let Some(ws) = workspace_id {
        req = req.header(HEADER_WORKSPACE_ID, &ws.to_string());
    }
    if let Some(key) = idempotency_key {
        req = req.header(HEADER_IDEMPOTENCY_KEY, &key.to_string());
    }
    req
}

impl TokenRefresher for ApiHttpClient {
    fn refresh_tokens(&self, req: TokenRefreshRequest<'_>) -> SyncResult<RefreshedTokens> {
        match req.target {
            TokenRefreshTarget::NativeApi => {
                Ok(RefreshedTokens::from(self.refresh_native_session(req.refresh_token)?))
            }
            TokenRefreshTarget::Oidc {
                token_endpoint,
                client_id,
            } => Ok(RefreshedTokens::from(refresh_oidc_token(
                token_endpoint,
                client_id,
                req.refresh_token,
                self.config.connect_timeout,
                self.config.request_timeout,
            )?)),
        }
    }
}

pub(crate) fn read_response_body_string(
    resp: &mut ureq::http::Response<ureq::Body>,
) -> SyncResult<String> {
    read_limited_body_string(resp, MAX_JSON_RESPONSE_BYTES)
}

pub(crate) fn read_error_body_string(
    resp: &mut ureq::http::Response<ureq::Body>,
) -> SyncResult<String> {
    read_limited_body_string(resp, MAX_ERROR_RESPONSE_BYTES)
}

fn read_limited_body_string(
    resp: &mut ureq::http::Response<ureq::Body>,
    limit: u64,
) -> SyncResult<String> {
    resp.body_mut()
        .with_config()
        .limit(limit)
        .lossy_utf8(true)
        .read_to_string()
        .map_err(map_ureq_error)
}

pub(crate) fn map_ureq_error(err: ureq::Error) -> SyncError {
    match err {
        ureq::Error::Http(_) | ureq::Error::BadUri(_) | ureq::Error::RequireHttpsOnly(_) => {
            SyncError::InvalidInput {
                message: err.to_string(),
            }
        }
        other => SyncError::Transport {
            message: other.to_string(),
        },
    }
}

pub(crate) fn map_http_error(status: u16, body: &str) -> SyncError {
    if let Ok(env) = serde_json::from_str::<ApiErrorEnvelope>(body) {
        if status == 403 && env.error.code == ApiErrorCode::ForbiddenPermission {
            let reason = env
                .error
                .details
                .as_ref()
                .and_then(|d| d.get("reason"))
                .and_then(serde_json::Value::as_str)
                .map(str::to_string);
            return SyncError::ForbiddenPermission {
                code: env.error.code,
                message: env.error.message,
                reason,
                request_id: env.error.request_id,
            };
        }
        if status == 410 {
            return SyncError::CursorExpired {
                message: env.error.message,
                request_id: env.error.request_id,
            };
        }
        return SyncError::Api {
            status,
            code: Some(env.error.code),
            message: env.error.message,
            details: env.error.details.map(Box::new),
            request_id: env.error.request_id,
        };
    }

    let snippet = truncate_error_snippet(body, ERROR_SNIPPET_LIMIT);
    if status == 410 {
        return SyncError::CursorExpired {
            message: if snippet.is_empty() {
                "sync cursor no longer retained on server".to_string()
            } else {
                snippet
            },
            request_id: None,
        };
    }
    SyncError::Api {
        status,
        code: None,
        message: if snippet.is_empty() {
            format!("HTTP {status} with empty body")
        } else {
            snippet
        },
        details: None,
        request_id: None,
    }
}

fn extract_error_message(body: &str, fallback: &str) -> String {
    if let Ok(env) = serde_json::from_str::<ApiErrorEnvelope>(body) {
        return env.error.message;
    }
    let snippet = truncate_error_snippet(body, ERROR_SNIPPET_LIMIT);
    if snippet.is_empty() {
        fallback.to_string()
    } else {
        snippet
    }
}

pub(crate) fn truncate_error_snippet(raw: &str, max_chars: usize) -> String {
    let trimmed = raw.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }
    let mut out: String = trimmed.chars().take(max_chars).collect();
    out.push_str("...");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session_store::InMemorySessionStore;

    #[test]
    fn api_base_url_validation_allows_https_and_loopback_only() {
        assert!(validate_api_base_url("https://api.magatzem.com").is_ok());
        assert!(validate_api_base_url("https://api.magatzem.com:8443/prefix").is_ok());
        assert!(validate_api_base_url("http://127.0.0.1:8080").is_ok());
        assert!(validate_api_base_url("http://localhost:3000").is_ok());

        for bad in [
            "",
            "http://example.com",
            "http://192.168.1.10:8080",
            "ftp://files.magatzem.com",
            "https://user:pass@api.magatzem.com",
            "https://api.magatzem.com?foo=bar",
            "https://api.magatzem.com#frag",
        ] {
            assert!(
                matches!(
                    validate_api_base_url(bad),
                    Err(SyncError::InvalidBaseUrl { .. })
                ),
                "expected InvalidBaseUrl for '{bad}'"
            );
        }
    }

    #[test]
    fn error_mapping_and_debug_redaction_cover_api_envelopes() {
        let forbidden_json = r#"{
            "error": {
                "code": "FORBIDDEN_PERMISSION",
                "message": "Permiso revocado",
                "requestId": "req_1"
            }
        }"#;
        assert!(matches!(
            map_http_error(403, forbidden_json),
            SyncError::ForbiddenPermission {
                code: ApiErrorCode::ForbiddenPermission,
                request_id: Some(ref rid),
                ..
            } if rid == "req_1"
        ));

        let gone_json = r#"{
            "error": {
                "code": "NOT_FOUND",
                "message": "Cursor compactado",
                "requestId": "req_410"
            }
        }"#;
        assert!(matches!(
            map_http_error(410, gone_json),
            SyncError::CursorExpired {
                request_id: Some(ref rid),
                ..
            } if rid == "req_410"
        ));

        let conflict_json = r#"{
            "error": {
                "code": "INSUFFICIENT_STOCK",
                "message": "Stock insuficiente",
                "details": { "availableQty": 0 },
                "requestId": "req_409"
            }
        }"#;
        assert!(matches!(
            map_http_error(409, conflict_json),
            SyncError::Api {
                status: 409,
                code: Some(ApiErrorCode::InsufficientStock),
                ..
            }
        ));

        let internal_json = r#"{
            "error": {
                "code": "INTERNAL_ERROR",
                "message": "Fallo inesperado",
                "requestId": "req_500"
            }
        }"#;
        assert!(matches!(
            map_http_error(500, internal_json),
            SyncError::Api {
                status: 500,
                code: Some(ApiErrorCode::InternalError),
                request_id: Some(ref rid),
                ..
            } if rid == "req_500"
        ));

        let cfg = ApiClientConfig::new("http://127.0.0.1:8080/api", Uuid::now_v7()).unwrap();
        assert_eq!(
            cfg.endpoint_url("/v1/sync/changes?cursor=5&limit=500").unwrap(),
            "http://127.0.0.1:8080/api/v1/sync/changes?cursor=5&limit=500"
        );
        let auth = Arc::new(AuthManager::new(Arc::new(InMemorySessionStore::new())));
        let client = ApiHttpClient::new(cfg, auth);
        let dbg = format!("{client:?}");
        assert!(dbg.contains("http://127.0.0.1:8080/api"));
        assert!(!dbg.contains("access_token"));
    }
}
