//! Cooperative WHATWG Server-Sent Events (SSE) client for `GET /v1/sync/stream`.
//!
//! Uses `ureq = "=3.6.0"` with `Body::into_reader()`, bounding individual transport reads via
//! `timeout_per_read` and total connection lifetime via `timeout_recv_body` (note: in `ureq 3.6.0`,
//! `timeout_recv_body` is the total body budget from response headers, not a per-chunk timeout,
//! whereas `timeout_per_read` restarts on each socket read).
//!
//! Sources:
//! - https://docs.rs/ureq/3.6.0/ureq/config/struct.ConfigBuilder.html#method.timeout_recv_body
//! - https://docs.rs/ureq/3.6.0/ureq/config/struct.ConfigBuilder.html#method.timeout_per_read
//! - https://docs.rs/ureq/3.6.0/ureq/struct.Body.html#method.into_reader
//! - https://html.spec.whatwg.org/multipage/server-sent-events.html#event-stream-interpretation

use std::fmt;
use std::io::{self, Read};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use uuid::Uuid;

use crate::auth::AuthManager;
use crate::contracts::{
    HEADER_AUTHORIZATION, HEADER_DEVICE_ID, HEADER_LAST_EVENT_ID, HEADER_WORKSPACE_ID,
};
use crate::error::{SyncError, SyncResult};
use crate::http_client::{
    ApiClientConfig, ApiHttpClient, build_native_tls_agent, map_http_error, map_ureq_error,
    read_error_body_string,
};

const MAX_SSE_LINE_BYTES: usize = 64 * 1024;
const MAX_SSE_DATA_BYTES: usize = 256 * 1024;
const SSE_READ_CHUNK_BYTES: usize = 4096;
const MIN_BACKOFF_FLOOR: Duration = Duration::from_millis(10);
const UTF8_BOM: [u8; 3] = [0xEF, 0xBB, 0xBF];

/// Cooperative cancellation signal with interruptible `Condvar` waiting (never `thread::sleep`).
#[derive(Clone, Default)]
pub struct StopSignal {
    stopped: Arc<AtomicBool>,
    waiter: Arc<(Mutex<bool>, Condvar)>,
}

impl fmt::Debug for StopSignal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StopSignal")
            .field("stopped", &self.is_stopped())
            .finish()
    }
}

impl StopSignal {
    /// Creates an active, unstopped signal.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Signals shutdown and wakes any thread waiting inside [`StopSignal::wait_interruptible`].
    pub fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
        let (lock, cv) = &*self.waiter;
        if let Ok(mut guard) = lock.lock() {
            *guard = true;
            cv.notify_all();
        }
    }

    /// Returns `true` once [`StopSignal::stop`] has been called.
    #[must_use]
    pub fn is_stopped(&self) -> bool {
        self.stopped.load(Ordering::SeqCst)
    }

    /// Waits up to `duration`, returning `true` immediately if stopped or `false` once elapsed.
    #[must_use]
    pub fn wait_interruptible(&self, duration: Duration) -> bool {
        if self.is_stopped() {
            return true;
        }
        if duration.is_zero() {
            return self.is_stopped();
        }
        let (lock, cv) = &*self.waiter;
        let Ok(guard) = lock.lock() else {
            return true;
        };
        let (guard_after, _) = cv
            .wait_timeout_while(guard, duration, |stopped| {
                !*stopped && !self.is_stopped()
            })
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard_after || self.is_stopped()
    }
}

/// Deterministic exponential backoff policy for SSE reconnect delays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BackoffPolicy {
    pub initial: Duration,
    pub max: Duration,
    pub multiplier: u32,
}

impl Default for BackoffPolicy {
    fn default() -> Self {
        Self {
            initial: Duration::from_secs(1),
            max: Duration::from_secs(30),
            multiplier: 2,
        }
    }
}

impl BackoffPolicy {
    /// Computes the reconnect delay for `attempt` (`0`-indexed), honoring server `retry:` as
    /// initial seed (floored at 10 ms to prevent tight CPU spin on `retry: 0`) and still
    /// backing off exponentially on consecutive failures up to `max`.
    #[must_use]
    pub fn delay_for_attempt(&self, attempt: u32, server_retry: Option<Duration>) -> Duration {
        let seed = match server_retry {
            Some(hint) => hint.max(MIN_BACKOFF_FLOOR),
            None => self.initial,
        };
        let exp = attempt.min(16);
        let factor = self.multiplier.max(1).saturating_pow(exp);
        seed.saturating_mul(factor).min(self.max)
    }
}

/// Parsed WHATWG SSE frame emitted from `/v1/sync/stream`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SseFrame {
    pub event: String,
    pub data: String,
    pub id: Option<String>,
}

/// Incremental WHATWG-compliant SSE parser supporting partial chunks, split BOM, `\r`, `\n`, and `\r\n`.
#[derive(Debug, Default)]
pub struct SseParser {
    bom_buf: Vec<u8>,
    bom_resolved: bool,
    line_buf: Vec<u8>,
    pending_cr: bool,
    event_type: Option<String>,
    data_lines: Vec<String>,
    data_bytes: usize,
    pending_event_id: Option<String>,
    last_event_id: Option<String>,
    last_retry: Option<Duration>,
}

impl SseParser {
    /// Creates an empty SSE stream parser.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates an SSE parser seeded with the previous stream's `Last-Event-ID`.
    #[must_use]
    pub fn with_last_event_id(initial: Option<String>) -> Self {
        Self {
            last_event_id: initial.filter(|id| !id.is_empty()),
            ..Self::default()
        }
    }

    /// Returns the last dispatched non-empty `id:` value eligible for `Last-Event-ID`.
    #[must_use]
    pub fn last_event_id(&self) -> Option<&str> {
        self.last_event_id.as_deref().filter(|id| !id.is_empty())
    }

    /// Returns the most recent valid `retry:` duration observed in the stream.
    #[must_use]
    pub const fn last_retry(&self) -> Option<Duration> {
        self.last_retry
    }

    /// Feeds raw bytes from the HTTP response body and returns any dispatched frames.
    pub fn feed_bytes(&mut self, chunk: &[u8]) -> SyncResult<Vec<SseFrame>> {
        let mut frames = Vec::new();
        let mut slice = chunk;

        if !self.bom_resolved {
            for (idx, &byte) in slice.iter().enumerate() {
                let next_pos = self.bom_buf.len();
                if byte == UTF8_BOM[next_pos] {
                    self.bom_buf.push(byte);
                    if self.bom_buf.len() == UTF8_BOM.len() {
                        self.bom_buf.clear();
                        self.bom_resolved = true;
                        slice = &slice[idx + 1..];
                        break;
                    }
                } else {
                    self.bom_resolved = true;
                    let prefix = std::mem::take(&mut self.bom_buf);
                    self.feed_body_bytes(&prefix, &mut frames)?;
                    slice = &slice[idx..];
                    break;
                }
            }
            if !self.bom_resolved {
                return Ok(frames);
            }
        }

        self.feed_body_bytes(slice, &mut frames)?;
        Ok(frames)
    }

    fn feed_body_bytes(&mut self, bytes: &[u8], frames: &mut Vec<SseFrame>) -> SyncResult<()> {
        for &byte in bytes {
            if self.pending_cr {
                self.pending_cr = false;
                if byte == b'\n' {
                    continue;
                }
            }

            if byte == b'\r' {
                self.pending_cr = true;
                self.process_current_line(frames)?;
            } else if byte == b'\n' {
                self.process_current_line(frames)?;
            } else {
                if self.line_buf.len() >= MAX_SSE_LINE_BYTES {
                    return Err(SyncError::Serialization {
                        message: format!(
                            "SSE line exceeded maximum allowed size ({MAX_SSE_LINE_BYTES} bytes)"
                        ),
                    });
                }
                self.line_buf.push(byte);
            }
        }
        Ok(())
    }

    fn process_current_line(&mut self, frames: &mut Vec<SseFrame>) -> SyncResult<()> {
        let line = String::from_utf8_lossy(&self.line_buf).into_owned();
        self.line_buf.clear();

        if line.is_empty() {
            if let Some(frame) = self.dispatch_event() {
                frames.push(frame);
            }
            return Ok(());
        }

        if line.starts_with(':') {
            return Ok(());
        }

        let (field, raw_value) = match line.split_once(':') {
            Some((f, v)) => (f, v.strip_prefix(' ').unwrap_or(v)),
            None => (line.as_str(), ""),
        };

        match field {
            "event" => {
                self.event_type = Some(raw_value.to_string());
            }
            "data" => {
                self.data_bytes = self.data_bytes.saturating_add(raw_value.len() + 1);
                if self.data_bytes > MAX_SSE_DATA_BYTES {
                    return Err(SyncError::Serialization {
                        message: format!(
                            "SSE event data exceeded maximum allowed size ({MAX_SSE_DATA_BYTES} bytes)"
                        ),
                    });
                }
                self.data_lines.push(raw_value.to_string());
            }
            "id" => {
                if !raw_value.contains('\0') {
                    self.pending_event_id = Some(raw_value.to_string());
                }
            }
            "retry" => {
                if !raw_value.is_empty()
                    && raw_value.bytes().all(|b| b.is_ascii_digit())
                    && let Ok(ms) = raw_value.parse::<u64>()
                {
                    self.last_retry = Some(Duration::from_millis(ms));
                }
            }
            _ => {}
        }

        Ok(())
    }

    fn dispatch_event(&mut self) -> Option<SseFrame> {
        let event = self.event_type.take().filter(|e| !e.is_empty());
        if self.data_lines.is_empty() {
            self.data_bytes = 0;
            self.pending_event_id = None;
            return None;
        }

        // Promote `id:` into `last_event_id` only when an actual event dispatches (WHATWG §9.2.6).
        if let Some(pending_id) = self.pending_event_id.take() {
            self.last_event_id = if pending_id.is_empty() {
                None
            } else {
                Some(pending_id)
            };
        }

        let data = self.data_lines.join("\n");
        self.data_lines.clear();
        self.data_bytes = 0;
        Some(SseFrame {
            event: event.unwrap_or_else(|| "message".to_string()),
            data,
            id: self.last_event_id.clone(),
        })
    }
}

/// Timeout and backoff settings for [`SseClient`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SseConfig {
    pub connect_timeout: Duration,
    pub response_header_timeout: Duration,
    pub read_poll_interval: Duration,
    pub max_stream_duration: Duration,
    pub backoff: BackoffPolicy,
}

impl Default for SseConfig {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(10),
            response_header_timeout: Duration::from_secs(15),
            read_poll_interval: Duration::from_secs(2),
            max_stream_duration: Duration::from_secs(300),
            backoff: BackoffPolicy::default(),
        }
    }
}

/// Events surfaced by [`SseClient::run`] to the sync worker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SseEvent {
    /// Connected cleanly; `reconnected = true` signals callers to trigger a catch-up delta pull.
    Connected { reconnected: bool },
    /// Received a server event notification (`Last-Event-ID` already tracked inside the frame).
    ChangeAvailable(SseFrame),
    /// Server does not support SSE (`404`/`405`); worker should fall back to periodic polling.
    UnsupportedFallback { status: u16 },
    /// Server rejected authorization (`403 FORBIDDEN_PERMISSION`); worker should surface and pause.
    PermissionRevoked,
    /// Session cannot be refreshed (`401` after refresh); user re-login is required.
    SessionExpired { reason: String },
    /// Stream disconnected transiently and will sleep `retry_in` before reconnecting.
    Disconnected { message: String, retry_in: Duration },
}

/// Terminal reason returned when [`SseClient::run`] stops.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SseExitReason {
    Stopped,
    UnsupportedFallback { status: u16 },
    PermissionRevoked,
    SessionExpired,
}

enum StreamConnectOutcome {
    Open {
        resp: ureq::http::Response<ureq::Body>,
        access_token: String,
    },
    Terminal(SseExitReason, Option<String>),
    RetryableError(String),
}

enum StreamPumpOutcome {
    Stopped,
    Recycle,
    TokenRevoked,
    PermissionRevoked,
    Disconnected(String),
}

/// Cooperative SSE client for `GET /v1/sync/stream`.
pub struct SseClient {
    http_client: ApiHttpClient,
    sse_agent: ureq::Agent,
    sse_config: SseConfig,
}

impl fmt::Debug for SseClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SseClient")
            .field("http_client", &self.http_client)
            .field("sse_config", &self.sse_config)
            .finish()
    }
}

impl SseClient {
    /// Builds an [`SseClient`] using `NativeTls`, `.http_status_as_error(false)`, and bounded
    /// per-read / total-body timeouts on a dedicated SSE `ureq::Agent`.
    #[must_use]
    pub fn new(http_client: ApiHttpClient, sse_config: SseConfig) -> Self {
        let https_only = http_client.config().base_url().scheme() == "https";
        let sse_agent = build_native_tls_agent(
            https_only,
            sse_config.connect_timeout,
            None,
            Some(sse_config.response_header_timeout),
            Some(sse_config.read_poll_interval),
            Some(sse_config.max_stream_duration),
        );
        Self {
            http_client,
            sse_agent,
            sse_config,
        }
    }

    /// Streams events from `GET /v1/sync/stream` until [`StopSignal`] triggers or a terminal
    /// status (`401` after refresh, `403`, `404`, `405`) is returned.
    pub fn run<F>(
        &self,
        workspace_id: Uuid,
        initial_last_event_id: Option<String>,
        stop: &StopSignal,
        mut on_event: F,
    ) -> SyncResult<SseExitReason>
    where
        F: FnMut(SseEvent),
    {
        let api_config: &ApiClientConfig = self.http_client.config();
        let url = api_config.endpoint_url("/v1/sync/stream")?;
        let device_str = api_config.device_id.to_string();
        let ws_str = workspace_id.to_string();

        let mut last_event_id = initial_last_event_id.filter(|id| !id.is_empty());
        let mut server_retry: Option<Duration> = None;
        let mut attempt: u32 = 0;
        let mut consecutive_token_revoked: u32 = 0;
        let mut has_connected_before = false;

        loop {
            if stop.is_stopped() {
                return Ok(SseExitReason::Stopped);
            }

            let (mut resp, active_access_token) = match self.connect_with_single_refresh(
                &url,
                &ws_str,
                &device_str,
                last_event_id.as_deref(),
            ) {
                StreamConnectOutcome::Open { resp, access_token } => (resp, access_token),
                StreamConnectOutcome::Terminal(reason, detail) => {
                    emit_terminal_event(reason, detail, &mut on_event);
                    return Ok(reason);
                }
                StreamConnectOutcome::RetryableError(msg) => {
                    if self.wait_reconnect(
                        msg,
                        &mut attempt,
                        server_retry,
                        stop,
                        &mut on_event,
                    ) {
                        return Ok(SseExitReason::Stopped);
                    }
                    continue;
                }
            };

            let status = resp.status().as_u16();
            if let Some(terminal) = terminal_reason_for_status(status) {
                emit_terminal_event(
                    terminal,
                    Some(format!("SSE returned HTTP {status}")),
                    &mut on_event,
                );
                return Ok(terminal);
            }

            if status != 200 {
                let err_body = read_error_body_string(&mut resp).unwrap_or_default();
                let msg = map_http_error(status, &err_body).to_string();
                if self.wait_reconnect(msg, &mut attempt, server_retry, stop, &mut on_event) {
                    return Ok(SseExitReason::Stopped);
                }
                continue;
            }

            let content_type = resp
                .headers()
                .get("content-type")
                .and_then(|v| v.to_str().ok())
                .unwrap_or_default()
                .to_ascii_lowercase();
            if !content_type.contains("text/event-stream") {
                let msg = format!("unexpected SSE content-type '{content_type}'");
                if self.wait_reconnect(msg, &mut attempt, server_retry, stop, &mut on_event) {
                    return Ok(SseExitReason::Stopped);
                }
                continue;
            }

            let reconnected = has_connected_before;
            has_connected_before = true;
            attempt = 0;
            on_event(SseEvent::Connected { reconnected });

            match pump_sse_body(
                resp,
                &mut last_event_id,
                &mut server_retry,
                &mut consecutive_token_revoked,
                stop,
                &mut on_event,
            ) {
                StreamPumpOutcome::Stopped => return Ok(SseExitReason::Stopped),
                StreamPumpOutcome::Recycle => {
                    consecutive_token_revoked = 0;
                    continue;
                }
                StreamPumpOutcome::PermissionRevoked => {
                    emit_terminal_event(SseExitReason::PermissionRevoked, None, &mut on_event);
                    return Ok(SseExitReason::PermissionRevoked);
                }
                StreamPumpOutcome::TokenRevoked => {
                    consecutive_token_revoked = consecutive_token_revoked.saturating_add(1);
                    match self
                        .http_client
                        .auth()
                        .refresh_after_unauthorized(&active_access_token, &self.http_client)
                    {
                        Ok(_) => {
                            if consecutive_token_revoked == 1 {
                                attempt = 0;
                                continue;
                            }
                            if self.wait_reconnect(
                                format!(
                                    "SSE token revoked repeatedly ({consecutive_token_revoked}x)"
                                ),
                                &mut attempt,
                                server_retry,
                                stop,
                                &mut on_event,
                            ) {
                                return Ok(SseExitReason::Stopped);
                            }
                        }
                        Err(err) if err.is_auth_failure() => {
                            emit_terminal_event(
                                SseExitReason::SessionExpired,
                                Some(err.to_string()),
                                &mut on_event,
                            );
                            return Ok(SseExitReason::SessionExpired);
                        }
                        Err(err) => {
                            if self.wait_reconnect(
                                err.to_string(),
                                &mut attempt,
                                server_retry,
                                stop,
                                &mut on_event,
                            ) {
                                return Ok(SseExitReason::Stopped);
                            }
                        }
                    }
                }
                StreamPumpOutcome::Disconnected(msg) => {
                    consecutive_token_revoked = 0;
                    if self.wait_reconnect(msg, &mut attempt, server_retry, stop, &mut on_event) {
                        return Ok(SseExitReason::Stopped);
                    }
                }
            }
        }
    }

    fn connect_with_single_refresh(
        &self,
        url: &str,
        ws_str: &str,
        device_str: &str,
        last_event_id: Option<&str>,
    ) -> StreamConnectOutcome {
        let auth: &Arc<AuthManager> = self.http_client.auth();
        let session = match auth.valid_access_token(&self.http_client) {
            Ok(s) => s,
            Err(err) if err.is_auth_failure() => {
                return StreamConnectOutcome::Terminal(
                    SseExitReason::SessionExpired,
                    Some(err.to_string()),
                );
            }
            Err(err) => return StreamConnectOutcome::RetryableError(err.to_string()),
        };

        let first = match self.open_stream(
            url,
            &session.access_token,
            ws_str,
            device_str,
            last_event_id,
        ) {
            Ok(resp) => resp,
            Err(err) => return StreamConnectOutcome::RetryableError(err.to_string()),
        };

        if first.status().as_u16() != 401 {
            return StreamConnectOutcome::Open {
                resp: first,
                access_token: session.access_token,
            };
        }

        let refreshed = match auth.refresh_after_unauthorized(&session.access_token, &self.http_client)
        {
            Ok(s) => s,
            Err(err) if err.is_auth_failure() => {
                return StreamConnectOutcome::Terminal(
                    SseExitReason::SessionExpired,
                    Some(err.to_string()),
                );
            }
            Err(err) => return StreamConnectOutcome::RetryableError(err.to_string()),
        };

        match self.open_stream(
            url,
            &refreshed.access_token,
            ws_str,
            device_str,
            last_event_id,
        ) {
            Ok(resp) if resp.status().as_u16() == 401 => {
                let _ = auth.clear_session_if_access_token(&refreshed.access_token);
                StreamConnectOutcome::Terminal(
                    SseExitReason::SessionExpired,
                    Some("SSE returned HTTP 401 after token refresh".to_string()),
                )
            }
            Ok(resp) => StreamConnectOutcome::Open {
                resp,
                access_token: refreshed.access_token,
            },
            Err(err) => StreamConnectOutcome::RetryableError(err.to_string()),
        }
    }

    fn wait_reconnect<F>(
        &self,
        message: String,
        attempt: &mut u32,
        server_retry: Option<Duration>,
        stop: &StopSignal,
        on_event: &mut F,
    ) -> bool
    where
        F: FnMut(SseEvent),
    {
        if stop.is_stopped() {
            return true;
        }
        let delay = self.sse_config.backoff.delay_for_attempt(*attempt, server_retry);
        *attempt = attempt.saturating_add(1);
        on_event(SseEvent::Disconnected {
            message,
            retry_in: delay,
        });
        stop.wait_interruptible(delay)
    }

    fn open_stream(
        &self,
        url: &str,
        access_token: &str,
        workspace_id: &str,
        device_id: &str,
        last_event_id: Option<&str>,
    ) -> SyncResult<ureq::http::Response<ureq::Body>> {
        let auth_header = format!("Bearer {access_token}");
        let mut req = self
            .sse_agent
            .get(url)
            .header("Accept", "text/event-stream")
            .header("Cache-Control", "no-cache")
            .header(HEADER_AUTHORIZATION, &auth_header)
            .header(HEADER_WORKSPACE_ID, workspace_id)
            .header(HEADER_DEVICE_ID, device_id);
        if let Some(id) = sanitize_header_event_id(last_event_id) {
            req = req.header(HEADER_LAST_EVENT_ID, id);
        }
        req.call().map_err(map_ureq_error)
    }
}

fn sanitize_header_event_id(raw: Option<&str>) -> Option<&str> {
    raw.filter(|id| !id.is_empty() && id.bytes().all(|b| (0x20..=0x7E).contains(&b)))
}

fn terminal_reason_for_status(status: u16) -> Option<SseExitReason> {
    match status {
        401 => Some(SseExitReason::SessionExpired),
        403 => Some(SseExitReason::PermissionRevoked),
        404 | 405 => Some(SseExitReason::UnsupportedFallback { status }),
        _ => None,
    }
}

fn emit_terminal_event<F: FnMut(SseEvent)>(
    reason: SseExitReason,
    detail: Option<String>,
    on_event: &mut F,
) {
    match reason {
        SseExitReason::Stopped => {}
        SseExitReason::SessionExpired => on_event(SseEvent::SessionExpired {
            reason: detail.unwrap_or_else(|| "session expired".to_string()),
        }),
        SseExitReason::PermissionRevoked => on_event(SseEvent::PermissionRevoked),
        SseExitReason::UnsupportedFallback { status } => {
            on_event(SseEvent::UnsupportedFallback { status });
        }
    }
}

fn pump_sse_body<F: FnMut(SseEvent)>(
    resp: ureq::http::Response<ureq::Body>,
    last_event_id: &mut Option<String>,
    server_retry: &mut Option<Duration>,
    consecutive_token_revoked: &mut u32,
    stop: &StopSignal,
    on_event: &mut F,
) -> StreamPumpOutcome {
    let mut reader = resp.into_body().into_reader();
    let mut parser = SseParser::with_last_event_id(last_event_id.clone());
    let mut buf = [0_u8; SSE_READ_CHUNK_BYTES];

    loop {
        if stop.is_stopped() {
            return StreamPumpOutcome::Stopped;
        }

        match reader.read(&mut buf) {
            Ok(0) => return StreamPumpOutcome::Disconnected("SSE stream closed by server".to_string()),
            Ok(n) => match parser.feed_bytes(&buf[..n]) {
                Ok(frames) => {
                    if let Some(r) = parser.last_retry() {
                        *server_retry = Some(r);
                    }
                    if !frames.is_empty() {
                        *last_event_id = parser.last_event_id().map(str::to_string);
                        for frame in frames {
                            if frame.event.eq_ignore_ascii_case("revoked") {
                                let code = serde_json::from_str::<serde_json::Value>(&frame.data)
                                    .ok()
                                    .and_then(|v| {
                                        v.get("code")
                                            .and_then(serde_json::Value::as_str)
                                            .map(str::to_string)
                                    });
                                return if code.as_deref() == Some("FORBIDDEN_PERMISSION") {
                                    StreamPumpOutcome::PermissionRevoked
                                } else {
                                    StreamPumpOutcome::TokenRevoked
                                };
                            }
                            *consecutive_token_revoked = 0;
                            on_event(SseEvent::ChangeAvailable(frame));
                        }
                    }
                }
                Err(err) => return StreamPumpOutcome::Disconnected(err.to_string()),
            },
            Err(io_err) => match classify_stream_io_error(&io_err) {
                StreamIoTimeout::PerRead => {
                    if stop.is_stopped() {
                        return StreamPumpOutcome::Stopped;
                    }
                }
                StreamIoTimeout::RecvBody => return StreamPumpOutcome::Recycle,
                StreamIoTimeout::Fatal(msg) => return StreamPumpOutcome::Disconnected(msg),
            },
        }
    }
}

enum StreamIoTimeout {
    PerRead,
    RecvBody,
    Fatal(String),
}

fn classify_stream_io_error(err: &io::Error) -> StreamIoTimeout {
    if let Some(ureq_err) = err.get_ref().and_then(|e| e.downcast_ref::<ureq::Error>())
        && let ureq::Error::Timeout(kind) = ureq_err
    {
        return match kind {
            ureq::Timeout::PerRead => StreamIoTimeout::PerRead,
            ureq::Timeout::RecvBody => StreamIoTimeout::RecvBody,
            other => StreamIoTimeout::Fatal(format!("SSE timeout: {other:?}")),
        };
    }
    if matches!(
        err.kind(),
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
    ) {
        return StreamIoTimeout::PerRead;
    }
    StreamIoTimeout::Fatal(err.to_string())
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    #[test]
    fn sse_parser_handles_split_bom_comments_crlf_multiline_id_promotion_and_empty_event() {
        let mut parser = SseParser::new();

        // Split UTF-8 BOM across chunks + partial event before dispatch.
        assert!(parser.feed_bytes(&[0xEF, 0xBB]).unwrap().is_empty());
        assert!(
            parser
                .feed_bytes(b"\xBF: keep-alive\r\nevent: sync\rid: evt-42\r\n")
                .unwrap()
                .is_empty()
        );
        // `id:` must NOT promote to `last_event_id` until event dispatches (WHATWG §9.2.6).
        assert_eq!(parser.last_event_id(), None);

        let dispatched = parser
            .feed_bytes(b"retry: 1500\ndata: {\"cursor\":10\ndata: }\n\n")
            .unwrap();
        assert_eq!(dispatched.len(), 1);
        assert_eq!(dispatched[0].event, "sync");
        assert_eq!(dispatched[0].id.as_deref(), Some("evt-42"));
        assert_eq!(dispatched[0].data, "{\"cursor\":10\n}");
        assert_eq!(parser.last_event_id(), Some("evt-42"));
        assert_eq!(parser.last_retry(), Some(Duration::from_millis(1500)));

        // Explicit empty `event:` falls back to `"message"`, NUL `id:` is ignored.
        let f2 = parser
            .feed_bytes(b"id: bad\0ignored\nevent:\ndata: plain\r\r")
            .unwrap();
        assert_eq!(f2.len(), 1);
        assert_eq!(f2[0].event, "message");
        assert_eq!(f2[0].data, "plain");
        assert_eq!(f2[0].id.as_deref(), Some("evt-42"));

        // Explicit empty `id:` resets `last_event_id` to `None` on dispatch.
        let f3 = parser.feed_bytes(b"id:\ndata: reset\n\n").unwrap();
        assert_eq!(f3.len(), 1);
        assert_eq!(f3[0].id, None);
        assert_eq!(parser.last_event_id(), None);

        // Initial `with_last_event_id` persists across frames without `id:`, ignores `id:` on
        // data-less blocks, and updates only on actual event dispatch.
        let mut seeded = SseParser::with_last_event_id(Some("evt-99".to_string()));
        assert!(seeded.feed_bytes(b"id: skipped\n\n").unwrap().is_empty());
        assert_eq!(seeded.last_event_id(), Some("evt-99"));

        let f_no_id = seeded.feed_bytes(b"data: keep-cursor\n\n").unwrap();
        assert_eq!(f_no_id.len(), 1);
        assert_eq!(f_no_id[0].id.as_deref(), Some("evt-99"));
        assert_eq!(seeded.last_event_id(), Some("evt-99"));

        assert_eq!(sanitize_header_event_id(Some("evt-99")), Some("evt-99"));
        assert_eq!(sanitize_header_event_id(Some("")), None);
        assert_eq!(sanitize_header_event_id(Some("evt-\u{00E9}")), None);
        assert_eq!(sanitize_header_event_id(Some("evt\n99")), None);
    }

    #[test]
    fn backoff_and_interruptible_stop_signal_behave_accurately() {
        let policy = BackoffPolicy {
            initial: Duration::from_millis(100),
            max: Duration::from_millis(800),
            multiplier: 2,
        };
        assert_eq!(policy.delay_for_attempt(0, None), Duration::from_millis(100));
        assert_eq!(policy.delay_for_attempt(1, None), Duration::from_millis(200));
        assert_eq!(policy.delay_for_attempt(2, None), Duration::from_millis(400));
        assert_eq!(policy.delay_for_attempt(3, None), Duration::from_millis(800));
        assert_eq!(policy.delay_for_attempt(5, None), Duration::from_millis(800));
        assert_eq!(
            policy.delay_for_attempt(0, Some(Duration::from_millis(2500))),
            Duration::from_millis(800)
        );
        // Server `retry:` seeds exponential backoff across consecutive attempts and floors `0` to 10ms.
        assert_eq!(
            policy.delay_for_attempt(0, Some(Duration::from_millis(50))),
            Duration::from_millis(50)
        );
        assert_eq!(
            policy.delay_for_attempt(1, Some(Duration::from_millis(50))),
            Duration::from_millis(100)
        );
        assert_eq!(
            policy.delay_for_attempt(2, Some(Duration::from_millis(50))),
            Duration::from_millis(200)
        );
        assert_eq!(
            policy.delay_for_attempt(0, Some(Duration::ZERO)),
            Duration::from_millis(10)
        );

        let stop = StopSignal::new();
        let stop_bg = stop.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(20));
            stop_bg.stop();
        });
        let start = Instant::now();
        assert!(stop.wait_interruptible(Duration::from_secs(5)));
        assert!(start.elapsed() < Duration::from_millis(300));
    }
}
