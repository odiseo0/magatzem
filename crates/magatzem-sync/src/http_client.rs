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

use crate::auth::{AuthManager, TokenRefresher};
use crate::contracts::{
    ApiErrorEnvelope, AuthTokensResponse, ConfirmMediaResponse, HEADER_AUTHORIZATION,
    HEADER_DEVICE_ID, HEADER_IDEMPOTENCY_KEY, HEADER_WORKSPACE_ID, LoginRequest,
    PresignDownloadResponse, PresignUploadRequest, PresignUploadResponse, RefreshRequest,
    ResolveEscalatedConflictRequest, ResolveEscalatedConflictResponse, SyncChangesResponse,
    SyncOperationEnvelope, SyncOperationsRequest, SyncOperationsResponse, SyncSnapshotResponse,
    WorkspaceCurrentDto,
};
use crate::error::{SyncError, SyncResult};
use crate::session_store::StoredSession;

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

    /// Executes `POST /v1/auth/login` and stores the returned tokens in [`AuthManager`].
    pub fn login(&self, email: &str, password: &str) -> SyncResult<StoredSession> {
        let email = email.trim();
        if email.is_empty() || password.is_empty() {
            return Err(SyncError::InvalidInput {
                message: "email and password must not be empty".to_string(),
            });
        }
        let body = LoginRequest {
            email: email.to_string(),
            password: password.to_string(),
        };
        let (status, text) = post_public_json_raw(&self.agent, &self.config, "/v1/auth/login", &body)?;
        if !(200..=299).contains(&status) {
            return Err(map_http_error(status, &text));
        }
        let tokens: AuthTokensResponse =
            serde_json::from_str(&text).map_err(|err| SyncError::Serialization {
                message: format!("failed to decode login response: {err}"),
            })?;
        self.auth.store_login_session(tokens, Some(email.to_string()))
    }

    /// Clears the local stored session via [`AuthManager`].
    pub fn logout(&self) -> SyncResult<()> {
        self.auth.clear_session()
    }

    /// Queries `GET /v1/workspaces/current`, supporting initial bootstrap with `workspace_id = None`.
    pub fn current_workspace(&self, workspace_id: Option<Uuid>) -> SyncResult<WorkspaceCurrentDto> {
        self.execute_protected_json("GET", "/v1/workspaces/current", workspace_id, None, None::<&()>)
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
        let payload = body
            .map(|b| {
                serde_json::to_vec(b).map_err(|err| SyncError::Serialization {
                    message: format!("failed to serialize request body: {err}"),
                })
            })
            .transpose()?;
        let url = self.config.endpoint_url(path)?;
        let refresher = HttpTokenRefresher {
            agent: &self.agent,
            config: &self.config,
        };

        let first_session = self.auth.valid_access_token(&refresher)?;
        let (status, text) = self.send_once(
            method,
            &url,
            &first_session.access_token,
            workspace_id,
            idempotency_key,
            payload.as_deref(),
        )?;

        let (final_status, final_text) = if status == 401 {
            let refreshed = self
                .auth
                .refresh_after_unauthorized(&first_session.access_token, &refresher)?;
            let (retry_status, retry_text) = self.send_once(
                method,
                &url,
                &refreshed.access_token,
                workspace_id,
                idempotency_key,
                payload.as_deref(),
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

        serde_json::from_str(&final_text).map_err(|err| SyncError::Serialization {
            message: format!("failed to decode API response for {path}: {err}"),
        })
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

fn post_public_json_raw<B: Serialize>(
    agent: &ureq::Agent,
    config: &ApiClientConfig,
    path: &str,
    body: &B,
) -> SyncResult<(u16, String)> {
    let url = config.endpoint_url(path)?;
    let payload = serde_json::to_vec(body).map_err(|err| SyncError::Serialization {
        message: format!("failed to serialize request for {path}: {err}"),
    })?;
    let mut resp = agent
        .post(&url)
        .header(HEADER_DEVICE_ID, &config.device_id.to_string())
        .header("Content-Type", "application/json")
        .send(payload.as_slice())
        .map_err(map_ureq_error)?;
    let status = resp.status().as_u16();
    let text = if (200..=299).contains(&status) {
        read_response_body_string(&mut resp)?
    } else {
        read_error_body_string(&mut resp)?
    };
    Ok((status, text))
}

impl TokenRefresher for ApiHttpClient {
    fn refresh_tokens(&self, refresh_token: &str) -> SyncResult<AuthTokensResponse> {
        let refresher = HttpTokenRefresher {
            agent: &self.agent,
            config: &self.config,
        };
        refresher.refresh_tokens(refresh_token)
    }
}

struct HttpTokenRefresher<'a> {
    agent: &'a ureq::Agent,
    config: &'a ApiClientConfig,
}

impl TokenRefresher for HttpTokenRefresher<'_> {
    fn refresh_tokens(&self, refresh_token: &str) -> SyncResult<AuthTokensResponse> {
        let body = RefreshRequest {
            refresh_token: refresh_token.to_string(),
        };
        let (status, text) =
            post_public_json_raw(self.agent, self.config, "/v1/auth/refresh", &body)?;
        if status == 401 {
            return Err(SyncError::SessionExpired {
                message: extract_error_message(&text, "refresh token rejected by server (401)"),
            });
        }
        if !(200..=299).contains(&status) {
            return Err(map_http_error(status, &text));
        }
        serde_json::from_str(&text).map_err(|err| SyncError::Serialization {
            message: format!("failed to decode refresh response: {err}"),
        })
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
            return SyncError::ForbiddenPermission {
                code: env.error.code,
                message: env.error.message,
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
