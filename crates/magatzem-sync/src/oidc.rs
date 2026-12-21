//! Native desktop OAuth 2.0 Authorization Code + PKCE (`S256`) flow for goauthentik.
//!
//! Implements:
//! - RFC 8252 loopback redirect listener (`127.0.0.1:0` or explicit loopback URI)
//!   Source: https://datatracker.ietf.org/doc/html/rfc8252
//! - RFC 7636 PKCE (`S256`) challenge generation using `sha2 = "=0.11.3"`
//!   Source: https://datatracker.ietf.org/doc/html/rfc7636
//! - OpenID Connect Discovery 1.0 (`{issuerUrl}/.well-known/openid-configuration`)
//!   Source: https://openid.net/specs/openid-connect-discovery-1_0.html
//! - `ureq = "=3.6.0"` `RequestBuilder::send_form` (`application/x-www-form-urlencoded`)
//!   Source: https://docs.rs/ureq/3.6.0/ureq/struct.RequestBuilder.html#method.send_form

use std::fmt;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};
use url::Url;
use uuid::Uuid;

use crate::contracts::{
    AuthPublicConfigDto, OidcDiscoveryDocument, OidcTokenErrorResponse, OidcTokenResponse,
};
use crate::error::{SyncError, SyncResult};
use crate::http_client::{
    build_native_tls_agent, map_http_error, map_ureq_error, read_error_body_string,
    read_response_body_string, truncate_error_snippet, validate_https_or_loopback_url,
};
use crate::session_store::StoredSession;
use crate::sse::StopSignal;

const DEFAULT_OIDC_SCOPES: &str = "openid profile email offline_access";
const DEFAULT_CALLBACK_TIMEOUT: Duration = Duration::from_secs(180);
const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const LOOPBACK_POLL_INTERVAL: Duration = Duration::from_millis(50);

/// Configuration options for the native Authentik OIDC PKCE loopback login flow.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OidcFlowConfig {
    pub client_id_override: Option<String>,
    pub redirect_uri_override: Option<String>,
    pub scopes: String,
    pub callback_timeout: Duration,
    pub connect_timeout: Duration,
    pub request_timeout: Duration,
}

impl Default for OidcFlowConfig {
    fn default() -> Self {
        Self {
            client_id_override: None,
            redirect_uri_override: None,
            scopes: DEFAULT_OIDC_SCOPES.to_string(),
            callback_timeout: DEFAULT_CALLBACK_TIMEOUT,
            connect_timeout: DEFAULT_CONNECT_TIMEOUT,
            request_timeout: DEFAULT_REQUEST_TIMEOUT,
        }
    }
}

/// Generated PKCE verifier/challenge pair and CSRF `state` (secrets redacted in `Debug`).
#[derive(Clone, PartialEq, Eq)]
pub struct PkceChallenge {
    pub code_verifier: String,
    pub code_challenge: String,
    pub state: String,
}

impl fmt::Debug for PkceChallenge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PkceChallenge")
            .field("code_verifier", &"[REDACTED]")
            .field("code_challenge", &self.code_challenge)
            .field("state", &"[REDACTED]")
            .finish()
    }
}

impl PkceChallenge {
    /// Generates a cryptographically random PKCE `S256` pair and `state` using OS CSPRNG.
    #[must_use]
    pub fn generate() -> Self {
        let mut verifier_bytes = [0u8; 48];
        for chunk in verifier_bytes.as_chunks_mut::<16>().0 {
            chunk.copy_from_slice(Uuid::new_v4().as_bytes());
        }
        let code_verifier = base64url_encode_nopad(&verifier_bytes);
        let code_challenge = pkce_s256_challenge(&code_verifier);

        let mut state_bytes = [0u8; 32];
        for chunk in state_bytes.as_chunks_mut::<16>().0 {
            chunk.copy_from_slice(Uuid::new_v4().as_bytes());
        }
        let state = base64url_encode_nopad(&state_bytes);

        Self {
            code_verifier,
            code_challenge,
            state,
        }
    }
}

/// Computes `BASE64URL-ENCODE(SHA256(ASCII(code_verifier)))` without padding (RFC 7636 §4.2).
#[must_use]
pub fn pkce_s256_challenge(code_verifier: &str) -> String {
    let digest = Sha256::digest(code_verifier.as_bytes());
    base64url_encode_nopad(digest.as_slice())
}

/// Encodes `input` using RFC 4648 §5 URL-safe base64 without `=` padding.
#[must_use]
pub fn base64url_encode_nopad(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity((input.len() * 4).div_ceil(3));
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as usize;
        let b1 = chunk.get(1).copied().unwrap_or(0) as usize;
        let b2 = chunk.get(2).copied().unwrap_or(0) as usize;
        out.push(TABLE[b0 >> 2] as char);
        out.push(TABLE[((b0 & 0x03) << 4) | (b1 >> 4)] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((b1 & 0x0f) << 2) | (b2 >> 6)] as char);
        }
        if chunk.len() > 2 {
            out.push(TABLE[b2 & 0x3f] as char);
        }
    }
    out
}

/// Constant-time byte slice comparison used for OAuth `state` verification.
#[must_use]
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    let mut diff = a.len() ^ b.len();
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= usize::from(x ^ y);
    }
    diff == 0
}

/// Validates an OIDC loopback redirect URI (`http://127.0.0.1[:port]/...` or `http://localhost[:port]/...`).
pub fn validate_oidc_redirect_uri(raw: &str) -> SyncResult<Url> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(SyncError::InvalidInput {
            message: "OIDC redirect URI must not be empty".to_string(),
        });
    }
    let url = Url::parse(trimmed).map_err(|err| SyncError::InvalidInput {
        message: format!("invalid OIDC redirect URI: {err}"),
    })?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err(SyncError::InvalidInput {
            message: "OIDC redirect URI must not contain embedded credentials".to_string(),
        });
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err(SyncError::InvalidInput {
            message: "OIDC redirect URI must not include query string or fragment".to_string(),
        });
    }
    if url.scheme() != "http" {
        return Err(SyncError::InvalidInput {
            message: format!(
                "OIDC loopback redirect URI must use http://, got '{}'",
                url.scheme()
            ),
        });
    }
    let Some(host) = url.host_str() else {
        return Err(SyncError::InvalidInput {
            message: "OIDC redirect URI must include a loopback host".to_string(),
        });
    };
    if !matches!(host, "127.0.0.1" | "localhost") {
        return Err(SyncError::InvalidInput {
            message: format!(
                "OIDC redirect URI must use loopback host 127.0.0.1 or localhost, got '{host}'"
            ),
        });
    }
    Ok(url)
}

/// Fetches and validates `{issuer_url}/.well-known/openid-configuration`.
pub fn discover_oidc(
    issuer_url: &str,
    connect_timeout: Duration,
    request_timeout: Duration,
) -> SyncResult<OidcDiscoveryDocument> {
    let validated_issuer = validate_https_or_loopback_url(issuer_url, "OIDC issuerUrl", false)?;
    let base = validated_issuer.as_str().trim_end_matches('/');
    let discovery_url = format!("{base}/.well-known/openid-configuration");

    let agent = build_native_tls_agent(
        validated_issuer.scheme() == "https",
        connect_timeout,
        Some(request_timeout),
        None,
        None,
        None,
    );

    let mut resp = agent.get(&discovery_url).call().map_err(map_ureq_error)?;
    let status = resp.status().as_u16();
    if !(200..=299).contains(&status) {
        let body = read_error_body_string(&mut resp)?;
        return Err(map_http_error(status, &body));
    }

    let body = read_response_body_string(&mut resp)?;
    let doc: OidcDiscoveryDocument =
        serde_json::from_str(&body).map_err(|err| SyncError::Serialization {
            message: format!("failed to decode OIDC discovery document: {err}"),
        })?;

    if doc.issuer.trim().trim_end_matches('/') != base {
        return Err(SyncError::InvalidInput {
            message: format!(
                "OIDC discovery issuer mismatch: expected '{base}', got '{}'",
                doc.issuer
            ),
        });
    }
    let _ = validate_https_or_loopback_url(
        &doc.authorization_endpoint,
        "OIDC authorization_endpoint",
        true,
    )?;
    let _ = validate_https_or_loopback_url(&doc.token_endpoint, "OIDC token_endpoint", false)?;
    Ok(doc)
}

/// Ephemeral loopback HTTP listener waiting for the browser's RFC 8252 OAuth 2.0 callback.
pub struct LoopbackCallbackListener {
    listener: TcpListener,
    redirect_uri: String,
    callback_path: String,
}

impl LoopbackCallbackListener {
    /// Binds `127.0.0.1:0` (or the validated loopback URI override) in non-blocking mode.
    pub fn bind(redirect_uri_override: Option<&str>) -> SyncResult<Self> {
        let (bind_host, bind_port, mut parsed_url) = match redirect_uri_override {
            Some(raw) => {
                let url = validate_oidc_redirect_uri(raw)?;
                let host = url.host_str().unwrap_or("127.0.0.1").to_string();
                let bind_host = if host == "localhost" {
                    "127.0.0.1".to_string()
                } else {
                    host
                };
                let port = url.port().unwrap_or(0);
                (bind_host, port, url)
            }
            None => {
                let url = validate_oidc_redirect_uri("http://127.0.0.1:0/callback")?;
                ("127.0.0.1".to_string(), 0, url)
            }
        };

        let listener =
            TcpListener::bind((bind_host.as_str(), bind_port)).map_err(|err| SyncError::Transport {
                message: format!("failed to bind OIDC loopback callback listener: {err}"),
            })?;
        listener
            .set_nonblocking(true)
            .map_err(|err| SyncError::Transport {
                message: format!("failed to configure non-blocking loopback listener: {err}"),
            })?;
        let local_addr = listener.local_addr().map_err(|err| SyncError::Transport {
            message: format!("failed to inspect loopback listener address: {err}"),
        })?;

        let _ = parsed_url.set_port(Some(local_addr.port()));
        let callback_path = if parsed_url.path().is_empty() {
            "/".to_string()
        } else {
            parsed_url.path().to_string()
        };

        Ok(Self {
            listener,
            redirect_uri: parsed_url.to_string(),
            callback_path,
        })
    }

    /// Returns the exact `redirect_uri` (with resolved ephemeral port) sent to Authentik.
    #[must_use]
    pub fn redirect_uri(&self) -> &str {
        &self.redirect_uri
    }

    /// Cooperatively waits for the loopback callback, honoring `stop` and `timeout`.
    pub fn wait_for_code(
        &self,
        expected_state: &str,
        timeout: Duration,
        stop: &StopSignal,
    ) -> SyncResult<String> {
        let deadline = Instant::now() + timeout;

        loop {
            if stop.is_stopped() {
                return Err(SyncError::AuthCancelled);
            }
            if Instant::now() >= deadline {
                return Err(SyncError::Transport {
                    message: "tiempo de espera agotado esperando confirmación en el navegador"
                        .to_string(),
                });
            }

            match self.listener.accept() {
                Ok((mut stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));

                    let mut reader = BufReader::new(match stream.try_clone() {
                        Ok(cloned) => cloned,
                        Err(_) => continue,
                    });
                    let mut request_line = String::new();
                    if reader.read_line(&mut request_line).unwrap_or(0) == 0 {
                        continue;
                    }
                    loop {
                        let mut header_line = String::new();
                        if reader.read_line(&mut header_line).unwrap_or(0) == 0
                            || header_line.trim().is_empty()
                        {
                            break;
                        }
                    }

                    let mut parts = request_line.split_whitespace();
                    let _method = parts.next().unwrap_or("");
                    let target = parts.next().unwrap_or("/");
                    let Ok(parsed_target) = Url::parse(&format!("http://127.0.0.1{target}")) else {
                        write_loopback_html(
                            &mut stream,
                            "400 Bad Request",
                            "Solicitud inválida",
                            "No se pudo interpretar la respuesta de autenticación.",
                        );
                        continue;
                    };

                    if parsed_target.path() != self.callback_path {
                        write_loopback_html(
                            &mut stream,
                            "404 Not Found",
                            "No encontrado",
                            "Ruta no reconocida.",
                        );
                        continue;
                    }

                    let mut code: Option<String> = None;
                    let mut state: Option<String> = None;
                    let mut error: Option<String> = None;
                    let mut error_description: Option<String> = None;
                    for (k, v) in parsed_target.query_pairs() {
                        match k.as_ref() {
                            "code" => code = Some(v.into_owned()),
                            "state" => state = Some(v.into_owned()),
                            "error" => error = Some(v.into_owned()),
                            "error_description" => error_description = Some(v.into_owned()),
                            _ => {}
                        }
                    }

                    if let Some(err_code) = error {
                        write_loopback_html(
                            &mut stream,
                            "400 Bad Request",
                            "Autenticación cancelada o denegada",
                            "Puedes cerrar esta pestaña y volver a Magatzem.",
                        );
                        if err_code == "access_denied" {
                            return Err(SyncError::AuthCancelled);
                        }
                        let detail = error_description.unwrap_or(err_code);
                        return Err(SyncError::InvalidInput {
                            message: format!("Authentik devolvió un error de inicio de sesión: {detail}"),
                        });
                    }

                    let Some(received_state) = state.as_deref() else {
                        write_loopback_html(
                            &mut stream,
                            "400 Bad Request",
                            "Estado de seguridad ausente",
                            "La respuesta OIDC no incluyó el parámetro state.",
                        );
                        return Err(SyncError::InvalidInput {
                            message: "OIDC callback missing state parameter".to_string(),
                        });
                    };

                    if !constant_time_eq(received_state.as_bytes(), expected_state.as_bytes()) {
                        write_loopback_html(
                            &mut stream,
                            "400 Bad Request",
                            "Estado de seguridad inválido",
                            "La verificación CSRF (state) no coincide. Vuelve a intentarlo desde Magatzem.",
                        );
                        return Err(SyncError::InvalidInput {
                            message: "OIDC state mismatch in loopback callback".to_string(),
                        });
                    }

                    let Some(auth_code) = code.filter(|c| !c.trim().is_empty()) else {
                        write_loopback_html(
                            &mut stream,
                            "400 Bad Request",
                            "Código de autorización ausente",
                            "La respuesta OIDC no incluyó un código válido.",
                        );
                        return Err(SyncError::InvalidInput {
                            message: "OIDC callback missing authorization code".to_string(),
                        });
                    };

                    write_loopback_html(
                        &mut stream,
                        "200 OK",
                        "Sesión iniciada en Magatzem",
                        "Autenticación completada correctamente. Ya puedes cerrar esta pestaña y volver a la aplicación.",
                    );
                    return Ok(auth_code);
                }
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    if stop.wait_interruptible(remaining.min(LOOPBACK_POLL_INTERVAL)) {
                        return Err(SyncError::AuthCancelled);
                    }
                }
                Err(err) => {
                    return Err(SyncError::Transport {
                        message: format!("error en listener loopback OIDC: {err}"),
                    });
                }
            }
        }
    }
}

/// Builds the Authentik OAuth 2.0 Authorization Code + PKCE (`S256`) URL.
pub fn build_authorize_url(
    authorization_endpoint: &str,
    client_id: &str,
    redirect_uri: &str,
    scopes: &str,
    pkce: &PkceChallenge,
) -> SyncResult<String> {
    let mut url = validate_https_or_loopback_url(
        authorization_endpoint,
        "OIDC authorization_endpoint",
        true,
    )?;
    url.query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", client_id)
        .append_pair("redirect_uri", redirect_uri)
        .append_pair("scope", scopes)
        .append_pair("code_challenge", &pkce.code_challenge)
        .append_pair("code_challenge_method", "S256")
        .append_pair("state", &pkce.state);
    Ok(url.to_string())
}

/// Exchanges an authorization code + PKCE `code_verifier` at Authentik's `token_endpoint`.
pub fn exchange_authorization_code(
    token_endpoint: &str,
    client_id: &str,
    code: &str,
    redirect_uri: &str,
    code_verifier: &str,
    connect_timeout: Duration,
    request_timeout: Duration,
) -> SyncResult<OidcTokenResponse> {
    post_token_form(
        token_endpoint,
        &[
            ("grant_type", "authorization_code"),
            ("client_id", client_id),
            ("code", code),
            ("redirect_uri", redirect_uri),
            ("code_verifier", code_verifier),
        ],
        connect_timeout,
        request_timeout,
        false,
    )
}

/// Refreshes an OIDC session against Authentik's `token_endpoint` using `refresh_token`.
pub fn refresh_oidc_token(
    token_endpoint: &str,
    client_id: &str,
    refresh_token: &str,
    connect_timeout: Duration,
    request_timeout: Duration,
) -> SyncResult<OidcTokenResponse> {
    post_token_form(
        token_endpoint,
        &[
            ("grant_type", "refresh_token"),
            ("client_id", client_id),
            ("refresh_token", refresh_token),
        ],
        connect_timeout,
        request_timeout,
        true,
    )
}

fn post_token_form(
    token_endpoint: &str,
    params: &[(&str, &str)],
    connect_timeout: Duration,
    request_timeout: Duration,
    is_refresh: bool,
) -> SyncResult<OidcTokenResponse> {
    let url = validate_https_or_loopback_url(token_endpoint, "OIDC token_endpoint", false)?;
    let agent = build_native_tls_agent(
        url.scheme() == "https",
        connect_timeout,
        Some(request_timeout),
        None,
        None,
        None,
    );

    let mut resp = agent
        .post(url.as_str())
        .send_form(params.iter().copied())
        .map_err(map_ureq_error)?;
    let status = resp.status().as_u16();

    if !(200..=299).contains(&status) {
        let body = read_error_body_string(&mut resp)?;
        let message = extract_oidc_token_error(&body, status);
        if is_refresh && matches!(status, 400 | 401) {
            return Err(SyncError::SessionExpired { message });
        }
        return Err(SyncError::Api {
            status,
            code: None,
            message,
            details: None,
            request_id: None,
        });
    }

    let body = read_response_body_string(&mut resp)?;
    let token_resp: OidcTokenResponse =
        serde_json::from_str(&body).map_err(|err| SyncError::Serialization {
            message: format!("failed to decode OIDC token response: {err}"),
        })?;
    if token_resp.access_token.trim().is_empty() {
        return Err(SyncError::InvalidInput {
            message: "OIDC token endpoint returned an empty access_token".to_string(),
        });
    }
    Ok(token_resp)
}

/// Prepared Authentik OIDC PKCE login waiting for browser confirmation on its loopback socket.
pub struct PreparedOidcLogin {
    authorize_url: String,
    issuer_url: String,
    token_endpoint: String,
    client_id: String,
    pkce: PkceChallenge,
    listener: LoopbackCallbackListener,
    callback_timeout: Duration,
    connect_timeout: Duration,
    request_timeout: Duration,
}

impl fmt::Debug for PreparedOidcLogin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PreparedOidcLogin")
            .field("issuer_url", &self.issuer_url)
            .field("token_endpoint", &self.token_endpoint)
            .field("client_id", &self.client_id)
            .field("redirect_uri", &self.listener.redirect_uri())
            .finish()
    }
}

impl PreparedOidcLogin {
    /// Performs OIDC discovery from `auth_config`, binds the loopback listener, and builds `authorize_url`.
    pub fn prepare(
        auth_config: &AuthPublicConfigDto,
        flow_config: &OidcFlowConfig,
    ) -> SyncResult<Self> {
        if auth_config.provider != "authentik" {
            return Err(SyncError::InvalidInput {
                message: format!(
                    "unsupported OIDC auth provider '{}', expected 'authentik'",
                    auth_config.provider
                ),
            });
        }

        let client_id = resolve_oidc_client_id(auth_config, flow_config)?;

        let discovery = discover_oidc(
            &auth_config.issuer_url,
            flow_config.connect_timeout,
            flow_config.request_timeout,
        )?;
        let listener =
            LoopbackCallbackListener::bind(flow_config.redirect_uri_override.as_deref())?;
        let pkce = PkceChallenge::generate();
        let authorize_url = build_authorize_url(
            &discovery.authorization_endpoint,
            &client_id,
            listener.redirect_uri(),
            &flow_config.scopes,
            &pkce,
        )?;

        Ok(Self {
            authorize_url,
            issuer_url: auth_config.issuer_url.clone(),
            token_endpoint: discovery.token_endpoint,
            client_id,
            pkce,
            listener,
            callback_timeout: flow_config.callback_timeout,
            connect_timeout: flow_config.connect_timeout,
            request_timeout: flow_config.request_timeout,
        })
    }

    /// Returns the URL to open in the user's system browser via `gpui::App::open_url`.
    #[must_use]
    pub fn authorize_url(&self) -> &str {
        &self.authorize_url
    }

    /// Waits for the loopback callback and exchanges the authorization code for a [`StoredSession`].
    pub fn complete(self, stop: &StopSignal) -> SyncResult<StoredSession> {
        let code =
            self.listener
                .wait_for_code(&self.pkce.state, self.callback_timeout, stop)?;
        let token_resp = exchange_authorization_code(
            &self.token_endpoint,
            &self.client_id,
            &code,
            self.listener.redirect_uri(),
            &self.pkce.code_verifier,
            self.connect_timeout,
            self.request_timeout,
        )?;
        Ok(StoredSession::from_oidc_token(
            token_resp,
            self.issuer_url,
            self.token_endpoint,
            self.client_id,
            None,
            None,
            None,
        ))
    }
}

fn extract_oidc_token_error(body: &str, status: u16) -> String {
    if let Ok(err) = serde_json::from_str::<OidcTokenErrorResponse>(body) {
        return match err.error_description.as_deref().map(str::trim) {
            Some(desc) if !desc.is_empty() => format!("{}: {desc}", err.error),
            _ => err.error,
        };
    }
    let snippet = truncate_error_snippet(body, 256);
    if snippet.is_empty() {
        format!("OIDC token endpoint returned HTTP {status}")
    } else {
        snippet
    }
}

fn write_loopback_html(
    stream: &mut std::net::TcpStream,
    status: &str,
    heading: &str,
    body_text: &str,
) {
    let html = format!(
        "<!doctype html><html lang=\"es\"><head><meta charset=\"utf-8\"><title>{heading}</title></head>\
         <body style=\"font-family:sans-serif;max-width:480px;margin:48px auto;padding:24px;\">\
         <h1>{heading}</h1><p>{body_text}</p></body></html>"
    );
    let resp = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nCache-Control: no-store\r\nPragma: no-cache\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}",
        html.len()
    );
    let _ = stream.write_all(resp.as_bytes());
    let _ = stream.flush();
}

/// Resolves OIDC `client_id` priority:
/// 1. `MAGATZEM_OIDC_CLIENT_ID` override (`OidcFlowConfig::client_id_override`)
/// 2. `clientId` returned by `GET /v1/auth/config` (`AuthPublicConfigDto::client_id`)
/// 3. Legacy Phase 1 fallback to `AuthPublicConfigDto::audience`
pub(crate) fn resolve_oidc_client_id(
    auth_config: &AuthPublicConfigDto,
    flow_config: &OidcFlowConfig,
) -> SyncResult<String> {
    let resolved = flow_config
        .client_id_override
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            auth_config
                .client_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_else(|| auth_config.audience.trim())
        .to_string();
    if resolved.is_empty() {
        return Err(SyncError::InvalidInput {
            message: "OIDC client_id / audience must not be empty".to_string(),
        });
    }
    Ok(resolved)
}

#[cfg(test)]
mod tests {
    use std::io::Read;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::*;

    fn spawn_once_http(
        handler: impl FnOnce(String, String) -> (String, String) + Send + 'static,
    ) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut req_line = String::new();
                let _ = reader.read_line(&mut req_line);
                let mut content_len = 0usize;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
                        break;
                    }
                    if let Some((k, v)) = line.split_once(':')
                        && k.eq_ignore_ascii_case("Content-Length")
                    {
                        content_len = v.trim().parse().unwrap_or(0);
                    }
                }
                let mut body = vec![0u8; content_len];
                if content_len > 0 {
                    let _ = reader.read_exact(&mut body);
                }
                let (status, json) = handler(req_line, String::from_utf8_lossy(&body).into_owned());
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{json}",
                    json.len()
                );
                let _ = stream.write_all(resp.as_bytes());
                let _ = stream.flush();
            }
        });
        format!("http://{addr}")
    }

    #[test]
    fn pkce_s256_matches_rfc7636_appendix_b_and_redacts_debug() {
        // RFC 7636 Appendix B test vector.
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        let expected_challenge = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
        assert_eq!(pkce_s256_challenge(verifier), expected_challenge);

        let pkce = PkceChallenge::generate();
        assert!(pkce.code_verifier.len() >= 43 && pkce.code_verifier.len() <= 128);
        assert_eq!(pkce.code_challenge, pkce_s256_challenge(&pkce.code_verifier));
        let dbg = format!("{pkce:?}");
        assert!(!dbg.contains(&pkce.code_verifier));
        assert!(!dbg.contains(&pkce.state));
        assert!(dbg.contains("[REDACTED]"));

        assert!(constant_time_eq(b"state-abc", b"state-abc"));
        assert!(!constant_time_eq(b"state-abc", b"state-abd"));
        assert!(!constant_time_eq(b"state-abc", b"state-ab"));
    }

    #[test]
    fn redirect_uri_validation_allows_loopback_only() {
        assert!(validate_oidc_redirect_uri("http://127.0.0.1:0/callback").is_ok());
        assert!(validate_oidc_redirect_uri("http://localhost:8765/oidc/cb").is_ok());
        for bad in [
            "",
            "https://app.example.com/callback",
            "http://192.168.1.5:8080/callback",
            "http://user:pass@127.0.0.1:8080/cb",
            "http://127.0.0.1:8080/cb?foo=bar",
            "http://127.0.0.1:8080/cb#frag",
        ] {
            assert!(
                validate_oidc_redirect_uri(bad).is_err(),
                "expected invalid redirect URI for '{bad}'"
            );
        }
    }

    #[test]
    fn loopback_listener_ignores_favicon_rejects_bad_state_and_cancels_on_stop_signal() {
        let listener = LoopbackCallbackListener::bind(None).unwrap();
        let redirect_uri = listener.redirect_uri().to_string();
        assert!(redirect_uri.starts_with("http://127.0.0.1:"));

        let stop = StopSignal::new();
        let url_clone = redirect_uri.clone();
        let browser_thread = std::thread::spawn(move || {
            let base = url_clone.strip_suffix("/callback").unwrap();
            let agent = build_native_tls_agent(
                false,
                Duration::from_secs(2),
                Some(Duration::from_secs(2)),
                None,
                None,
                None,
            );
            let fav = agent.get(&format!("{base}/favicon.ico")).call().unwrap();
            assert_eq!(fav.status().as_u16(), 404);

            let cb = agent
                .get(&format!("{url_clone}?code=auth-code-123&state=expected-state-xyz"))
                .call()
                .unwrap();
            assert_eq!(cb.status().as_u16(), 200);
            assert_eq!(
                cb.headers().get("cache-control").and_then(|v| v.to_str().ok()),
                Some("no-store")
            );
        });

        let code = listener
            .wait_for_code("expected-state-xyz", Duration::from_secs(5), &stop)
            .unwrap();
        assert_eq!(code, "auth-code-123");
        browser_thread.join().unwrap();

        // State mismatch must fail explicitly.
        let listener_bad_state = LoopbackCallbackListener::bind(None).unwrap();
        let bad_url = listener_bad_state.redirect_uri().to_string();
        let bad_thread = std::thread::spawn(move || {
            let agent = build_native_tls_agent(
                false,
                Duration::from_secs(2),
                Some(Duration::from_secs(2)),
                None,
                None,
                None,
            );
            let resp = agent
                .get(&format!("{bad_url}?code=c1&state=wrong-state"))
                .call()
                .unwrap();
            assert_eq!(resp.status().as_u16(), 400);
        });
        let state_err = listener_bad_state
            .wait_for_code("expected-state", Duration::from_secs(5), &stop)
            .unwrap_err();
        assert!(matches!(state_err, SyncError::InvalidInput { .. }));
        bad_thread.join().unwrap();

        // StopSignal cancels immediately without waiting for timeout.
        let listener_cancel = LoopbackCallbackListener::bind(None).unwrap();
        let stop_cancel = StopSignal::new();
        let stop_trigger = stop_cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(40));
            stop_trigger.stop();
        });
        let cancel_err = listener_cancel
            .wait_for_code("s", Duration::from_secs(30), &stop_cancel)
            .unwrap_err();
        assert!(matches!(cancel_err, SyncError::AuthCancelled));
    }

    #[test]
    fn discovery_exchange_and_refresh_work_against_mock_authentik() {
        let issuer_base = Arc::new(std::sync::Mutex::new(String::new()));
        let token_srv = spawn_once_http(|req_line, body| {
            assert!(req_line.starts_with("POST /application/o/token/ "));
            assert!(body.contains("grant_type=authorization_code"));
            assert!(body.contains("code=code-abc"));
            assert!(body.contains("code_verifier=ver-123"));
            (
                "200 OK".to_string(),
                r#"{"access_token":"at-1","refresh_token":"rt-1","expires_in":900,"token_type":"Bearer"}"#
                    .to_string(),
            )
        });
        let token_ep = format!("{token_srv}/application/o/token/");

        let disc_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let disc_addr = disc_listener.local_addr().unwrap();
        let disc_issuer = format!("http://{disc_addr}/application/o/magatzem");
        *issuer_base.lock().unwrap() = disc_issuer.clone();
        let token_ep_clone = token_ep.clone();
        let disc_done = Arc::new(AtomicBool::new(false));
        let disc_done_srv = Arc::clone(&disc_done);
        let disc_handle = std::thread::spawn(move || {
            if let Ok((mut stream, _)) = disc_listener.accept() {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut req_line = String::new();
                let _ = reader.read_line(&mut req_line);
                assert!(req_line.starts_with("GET /application/o/magatzem/.well-known/openid-configuration "));
                let json = serde_json::json!({
                    "issuer": format!("{disc_issuer}/"),
                    "authorization_endpoint": format!("http://{disc_addr}/application/o/authorize/"),
                    "token_endpoint": token_ep_clone,
                })
                .to_string();
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{json}",
                    json.len()
                );
                let _ = stream.write_all(resp.as_bytes());
                let _ = stream.flush();
                disc_done_srv.store(true, Ordering::SeqCst);
            }
        });

        let issuer = issuer_base.lock().unwrap().clone();
        let doc = discover_oidc(&issuer, Duration::from_secs(2), Duration::from_secs(2)).unwrap();
        assert!(disc_done.load(Ordering::SeqCst));
        disc_handle.join().unwrap();
        assert_eq!(doc.token_endpoint, token_ep);

        let tokens = exchange_authorization_code(
            &doc.token_endpoint,
            "magatzem-desktop",
            "code-abc",
            "http://127.0.0.1:5000/callback",
            "ver-123",
            Duration::from_secs(2),
            Duration::from_secs(2),
        )
        .unwrap();
        assert_eq!(tokens.access_token, "at-1");
        assert_eq!(tokens.refresh_token.as_deref(), Some("rt-1"));

        // Invalid grant on refresh maps to SessionExpired.
        let bad_refresh_srv = spawn_once_http(|_, body| {
            assert!(body.contains("grant_type=refresh_token"));
            assert!(body.contains("refresh_token=rt-revoked"));
            (
                "400 Bad Request".to_string(),
                r#"{"error":"invalid_grant","error_description":"Token has expired"}"#.to_string(),
            )
        });
        let err = refresh_oidc_token(
            &format!("{bad_refresh_srv}/application/o/token/"),
            "magatzem-desktop",
            "rt-revoked",
            Duration::from_secs(2),
            Duration::from_secs(2),
        )
        .unwrap_err();
        assert!(matches!(err, SyncError::SessionExpired { .. }));
    }

    #[test]
    fn resolve_oidc_client_id_honors_override_server_client_id_and_audience_fallback() {
        let mut cfg = AuthPublicConfigDto {
            provider: "authentik".to_string(),
            issuer_url: "https://auth.example.com/application/o/magatzem/".to_string(),
            audience: "magatzem-api".to_string(),
            client_id: Some("magatzem-desktop-public".to_string()),
            native_login_enabled: true,
        };
        let mut flow = OidcFlowConfig::default();
        assert_eq!(
            resolve_oidc_client_id(&cfg, &flow).unwrap(),
            "magatzem-desktop-public"
        );

        flow.client_id_override = Some("env-override-client".to_string());
        assert_eq!(
            resolve_oidc_client_id(&cfg, &flow).unwrap(),
            "env-override-client"
        );

        flow.client_id_override = None;
        cfg.client_id = None;
        assert_eq!(resolve_oidc_client_id(&cfg, &flow).unwrap(), "magatzem-api");
    }
}
