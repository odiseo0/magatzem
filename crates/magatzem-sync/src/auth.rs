//! OIDC/JWT session manager with single-flight refresh token serialization.

use std::fmt;
use std::sync::{Condvar, Mutex};

use chrono::{Duration, Utc};
use magatzem_core::ApiErrorCode;
use uuid::Uuid;

use crate::contracts::{AuthTokenPairDto, OidcTokenResponse};
use crate::error::{SyncError, SyncResult};
use crate::session_store::{SessionAuthMode, SessionStore, StoredSession};

const DEFAULT_REFRESH_LEEWAY_SECS: i64 = 30;

/// Target backend for [`TokenRefresher::refresh_tokens`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenRefreshTarget<'a> {
    NativeApi,
    Oidc {
        token_endpoint: &'a str,
        client_id: &'a str,
    },
}

/// Parameters passed to [`TokenRefresher::refresh_tokens`] for Native API or OIDC token refresh.
///
/// Implements a manual [`fmt::Debug`] so raw refresh tokens are never leaked in logs or panics.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct TokenRefreshRequest<'a> {
    pub target: TokenRefreshTarget<'a>,
    pub refresh_token: &'a str,
}

impl fmt::Debug for TokenRefreshRequest<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TokenRefreshRequest")
            .field("target", &self.target)
            .field("refresh_token", &"[REDACTED]")
            .finish()
    }
}

/// Normalized token pair returned by either native API or OIDC refresh flows without losing
/// server-provided `expires_at` or refreshed user profile metadata.
#[derive(Clone, PartialEq, Eq)]
pub struct RefreshedTokens {
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub expires_in: Option<i64>,
    pub expires_at: Option<String>,
    pub user_email: Option<String>,
    pub user_full_name: Option<String>,
}

impl fmt::Debug for RefreshedTokens {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RefreshedTokens")
            .field("access_token", &"[REDACTED]")
            .field(
                "refresh_token",
                &self.refresh_token.as_ref().map(|_| "[REDACTED]"),
            )
            .field("expires_in", &self.expires_in)
            .field("expires_at", &self.expires_at)
            .field("user_email", &self.user_email)
            .finish()
    }
}

impl From<OidcTokenResponse> for RefreshedTokens {
    fn from(tokens: OidcTokenResponse) -> Self {
        Self {
            access_token: tokens.access_token,
            refresh_token: tokens.refresh_token,
            expires_in: tokens.expires_in,
            expires_at: None,
            user_email: None,
            user_full_name: None,
        }
    }
}

impl From<AuthTokenPairDto> for RefreshedTokens {
    fn from(pair: AuthTokenPairDto) -> Self {
        Self {
            access_token: pair.access_token,
            refresh_token: Some(pair.refresh_token),
            expires_in: Some(pair.expires_in),
            expires_at: Some(pair.expires_at),
            user_email: Some(pair.user.email),
            user_full_name: Some(pair.user.full_name),
        }
    }
}

/// Abstracts the refresh transport call so [`AuthManager`] can be tested deterministically
/// without live sockets while preserving single-flight concurrency rules.
pub trait TokenRefresher: Send + Sync {
    /// Exchanges a `refresh_token` for fresh access/refresh tokens.
    fn refresh_tokens(&self, req: TokenRefreshRequest<'_>) -> SyncResult<RefreshedTokens>;
}

#[derive(Clone)]
enum RefreshAttemptOutcome {
    Success(StoredSession),
    Failure(RefreshFailureSnapshot),
    Superseded,
}

#[derive(Clone)]
enum RefreshFailureSnapshot {
    Unauthenticated,
    SessionExpired {
        message: String,
    },
    ForbiddenPermission {
        code: ApiErrorCode,
        message: String,
        reason: Option<String>,
        request_id: Option<String>,
    },
    Api {
        status: u16,
        code: Option<ApiErrorCode>,
        message: String,
        request_id: Option<String>,
    },
    Transport {
        message: String,
    },
    Serialization {
        message: String,
    },
    SessionStore {
        message: String,
    },
    InvalidInput {
        message: String,
    },
}

impl RefreshFailureSnapshot {
    fn from_error(err: &SyncError) -> Self {
        match err {
            SyncError::Unauthenticated => Self::Unauthenticated,
            SyncError::SessionExpired { message } => Self::SessionExpired {
                message: message.clone(),
            },
            SyncError::ForbiddenPermission {
                code,
                message,
                reason,
                request_id,
            } => Self::ForbiddenPermission {
                code: *code,
                message: message.clone(),
                reason: reason.clone(),
                request_id: request_id.clone(),
            },
            SyncError::Api {
                status,
                code,
                message,
                request_id,
                ..
            } => Self::Api {
                status: *status,
                code: *code,
                message: message.clone(),
                request_id: request_id.clone(),
            },
            SyncError::Transport { message } => Self::Transport {
                message: message.clone(),
            },
            SyncError::Serialization { message } => Self::Serialization {
                message: message.clone(),
            },
            SyncError::SessionStore { message } => Self::SessionStore {
                message: message.clone(),
            },
            SyncError::InvalidInput { message } => Self::InvalidInput {
                message: message.clone(),
            },
            other => Self::Transport {
                message: other.to_string(),
            },
        }
    }

    fn to_error(&self) -> SyncError {
        match self {
            Self::Unauthenticated => SyncError::Unauthenticated,
            Self::SessionExpired { message } => SyncError::SessionExpired {
                message: message.clone(),
            },
            Self::ForbiddenPermission {
                code,
                message,
                reason,
                request_id,
            } => SyncError::ForbiddenPermission {
                code: *code,
                message: message.clone(),
                reason: reason.clone(),
                request_id: request_id.clone(),
            },
            Self::Api {
                status,
                code,
                message,
                request_id,
            } => SyncError::Api {
                status: *status,
                code: *code,
                message: message.clone(),
                details: None,
                request_id: request_id.clone(),
            },
            Self::Transport { message } => SyncError::Transport {
                message: message.clone(),
            },
            Self::Serialization { message } => SyncError::Serialization {
                message: message.clone(),
            },
            Self::SessionStore { message } => SyncError::SessionStore {
                message: message.clone(),
            },
            Self::InvalidInput { message } => SyncError::InvalidInput {
                message: message.clone(),
            },
        }
    }
}

struct AuthState {
    loaded: bool,
    cached: Option<StoredSession>,
    refresh_in_flight: bool,
    session_epoch: u64,
    refresh_generation: u64,
    last_refresh_outcome: Option<(u64, RefreshAttemptOutcome)>,
}

struct RefreshFlightGuard<'a> {
    manager: &'a AuthManager,
    generation: u64,
    armed: bool,
}

impl<'a> RefreshFlightGuard<'a> {
    fn new(manager: &'a AuthManager, generation: u64) -> Self {
        Self {
            manager,
            generation,
            armed: true,
        }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for RefreshFlightGuard<'_> {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        if let Ok(mut guard) = self.manager.state.lock()
            && guard.refresh_in_flight
            && guard.refresh_generation == self.generation
        {
            guard.refresh_in_flight = false;
            guard.last_refresh_outcome = Some((
                self.generation,
                RefreshAttemptOutcome::Failure(RefreshFailureSnapshot::Transport {
                    message: "refresh flight aborted unexpectedly".to_string(),
                }),
            ));
            self.manager.condvar.notify_all();
        }
    }
}

/// Thread-safe OIDC/JWT session coordinator guaranteeing single-flight refresh rotation.
pub struct AuthManager {
    store: std::sync::Arc<dyn SessionStore>,
    state: Mutex<AuthState>,
    write_lock: Mutex<()>,
    condvar: Condvar,
    refresh_leeway: Duration,
}

impl fmt::Debug for AuthManager {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (has_session, refresh_in_flight, epoch) = self
            .state
            .lock()
            .map(|st| (st.cached.is_some(), st.refresh_in_flight, st.session_epoch))
            .unwrap_or((false, false, 0));
        f.debug_struct("AuthManager")
            .field("has_session", &has_session)
            .field("refresh_in_flight", &refresh_in_flight)
            .field("session_epoch", &epoch)
            .finish()
    }
}

impl AuthManager {
    /// Creates an [`AuthManager`] with the default 30-second proactive refresh leeway.
    #[must_use]
    pub fn new(store: std::sync::Arc<dyn SessionStore>) -> Self {
        Self::with_leeway(store, Duration::seconds(DEFAULT_REFRESH_LEEWAY_SECS))
    }

    /// Creates an [`AuthManager`] with a custom proactive refresh leeway.
    #[must_use]
    pub fn with_leeway(store: std::sync::Arc<dyn SessionStore>, refresh_leeway: Duration) -> Self {
        Self {
            store,
            state: Mutex::new(AuthState {
                loaded: false,
                cached: None,
                refresh_in_flight: false,
                session_epoch: 0,
                refresh_generation: 0,
                last_refresh_outcome: None,
            }),
            write_lock: Mutex::new(()),
            condvar: Condvar::new(),
            refresh_leeway,
        }
    }

    /// Returns the active session, lazy-loading from the underlying [`SessionStore`] on first read.
    pub fn load_session(&self) -> SyncResult<Option<StoredSession>> {
        let epoch = {
            let guard = self.lock_state()?;
            if guard.loaded {
                return Ok(guard.cached.clone());
            }
            guard.session_epoch
        };

        let loaded_from_store = self.store.load()?;
        let mut guard = self.lock_state()?;
        if !guard.loaded && guard.session_epoch == epoch {
            guard.cached = loaded_from_store;
            guard.loaded = true;
        }
        Ok(guard.cached.clone())
    }

    /// Validates and persists a newly authenticated OIDC session in [`SessionStore`].
    pub fn store_session(&self, session: StoredSession) -> SyncResult<StoredSession> {
        if session.access_token.trim().is_empty() {
            return Err(SyncError::InvalidInput {
                message: "access_token must not be blank".to_string(),
            });
        }

        let _write_guard = self.lock_write()?;
        self.store.save(&session)?;

        let mut guard = self.lock_state()?;
        guard.cached = Some(session.clone());
        guard.loaded = true;
        guard.session_epoch = guard.session_epoch.wrapping_add(1);
        self.condvar.notify_all();
        Ok(session)
    }

    /// Updates non-secret session metadata (`workspace_id`, `user_email`, `user_full_name`)
    /// after `/v1/auth/me` or workspace selection without altering tokens.
    pub fn update_session_metadata(
        &self,
        workspace_id: Option<Uuid>,
        user_email: Option<String>,
        user_full_name: Option<String>,
    ) -> SyncResult<()> {
        let _ = self.load_session()?;
        let _write_guard = self.lock_write()?;
        let current = {
            let guard = self.lock_state()?;
            guard.cached.clone()
        };
        let Some(mut updated) = current else {
            return Ok(());
        };
        let mut changed = false;
        if let Some(ws) = workspace_id
            && updated.workspace_id != Some(ws)
        {
            updated.workspace_id = Some(ws);
            changed = true;
        }
        if let Some(email) = user_email
            && updated.user_email.as_deref() != Some(email.as_str())
        {
            updated.user_email = Some(email);
            changed = true;
        }
        if let Some(full_name) = user_full_name
            && updated.user_full_name.as_deref() != Some(full_name.as_str())
        {
            updated.user_full_name = Some(full_name);
            changed = true;
        }
        if !changed {
            return Ok(());
        }
        self.store.save(&updated)?;
        let mut guard = self.lock_state()?;
        if guard.cached.is_some() {
            guard.cached = Some(updated);
            guard.loaded = true;
        }
        Ok(())
    }

    /// Clears the active session from memory and [`SessionStore`], invalidating any in-flight refresh.
    pub fn clear_session(&self) -> SyncResult<()> {
        let _write_guard = self.lock_write()?;
        self.store.clear()?;

        let mut guard = self.lock_state()?;
        guard.cached = None;
        guard.loaded = true;
        guard.session_epoch = guard.session_epoch.wrapping_add(1);
        self.condvar.notify_all();
        Ok(())
    }

    /// Clears the active session only if `cached.access_token` still equals `rejected_access_token`.
    ///
    /// Prevents a slow `401` retry failure from wiping a newer concurrent login session.
    pub fn clear_session_if_access_token(&self, rejected_access_token: &str) -> SyncResult<bool> {
        let _write_guard = self.lock_write()?;
        {
            let guard = self.lock_state()?;
            let matches_token = guard
                .cached
                .as_ref()
                .is_some_and(|s| s.access_token == rejected_access_token);
            if !matches_token {
                return Ok(false);
            }
        }
        self.store.clear()?;

        let mut guard = self.lock_state()?;
        if guard
            .cached
            .as_ref()
            .is_some_and(|s| s.access_token == rejected_access_token)
        {
            guard.cached = None;
            guard.loaded = true;
            guard.session_epoch = guard.session_epoch.wrapping_add(1);
            self.condvar.notify_all();
            return Ok(true);
        }
        Ok(false)
    }

    /// Returns a currently valid session, refreshing single-flight if `expires_at` is within leeway.
    pub fn valid_access_token(&self, refresher: &dyn TokenRefresher) -> SyncResult<StoredSession> {
        let _ = self.load_session()?;
        {
            let guard = self.lock_state()?;
            if let Some(session) = guard.cached.as_ref()
                && !session.access_token.trim().is_empty()
                && !session.is_access_token_expiring_within(Utc::now(), self.refresh_leeway)
            {
                return Ok(session.clone());
            }
        }
        self.run_single_flight_refresh(None, refresher)
    }

    /// Refreshes the session after a `401 Unauthorized` response on `rejected_access_token`.
    ///
    /// Concurrent callers sharing the same stale token wait on the single-flight leader instead
    /// of firing duplicate refresh requests that would revoke a rotating refresh token.
    pub fn refresh_after_unauthorized(
        &self,
        rejected_access_token: &str,
        refresher: &dyn TokenRefresher,
    ) -> SyncResult<StoredSession> {
        let _ = self.load_session()?;
        self.run_single_flight_refresh(Some(rejected_access_token), refresher)
    }

    fn run_single_flight_refresh(
        &self,
        rejected_access_token: Option<&str>,
        refresher: &dyn TokenRefresher,
    ) -> SyncResult<StoredSession> {
        loop {
            let mut guard = self.lock_state()?;
            if !guard.loaded {
                drop(guard);
                let _ = self.load_session()?;
                continue;
            }

            if guard.refresh_in_flight {
                let target_gen = guard.refresh_generation;
                guard = self
                    .condvar
                    .wait_while(guard, |st| {
                        st.refresh_in_flight && st.refresh_generation == target_gen
                    })
                    .map_err(|_| SyncError::SessionStore {
                        message: "auth condvar wait mutex poisoned".to_string(),
                    })?;

                if let Some((outcome_gen, outcome)) = guard.last_refresh_outcome.as_ref()
                    && *outcome_gen == target_gen
                {
                    return match outcome {
                        RefreshAttemptOutcome::Success(session) => Ok(session.clone()),
                        RefreshAttemptOutcome::Failure(snapshot) => Err(snapshot.to_error()),
                        RefreshAttemptOutcome::Superseded => Err(SyncError::Unauthenticated),
                    };
                }
                continue;
            }

            let Some(current) = guard.cached.clone() else {
                return Err(SyncError::Unauthenticated);
            };

            if let Some(rejected) = rejected_access_token
                && current.access_token != rejected
            {
                return Ok(current);
            }

            if rejected_access_token.is_none()
                && !current.access_token.trim().is_empty()
                && !current.is_access_token_expiring_within(Utc::now(), self.refresh_leeway)
            {
                return Ok(current);
            }

            let refresh_token = current
                .refresh_token
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());

            let (rt, target) = match current.auth_mode {
                SessionAuthMode::Native => {
                    let Some(rt) = refresh_token else {
                        drop(guard);
                        let _ = self.clear_session_if_access_token(&current.access_token);
                        return Err(SyncError::SessionExpired {
                            message: "stored native session cannot be refreshed without refresh token"
                                .to_string(),
                        });
                    };
                    (rt, TokenRefreshTarget::NativeApi)
                }
                SessionAuthMode::Oidc => {
                    let token_endpoint = current
                        .token_endpoint
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty());
                    let client_id = current
                        .client_id
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty());

                    let (Some(rt), Some(endpoint), Some(cid)) =
                        (refresh_token, token_endpoint, client_id)
                    else {
                        drop(guard);
                        let _ = self.clear_session_if_access_token(&current.access_token);
                        return Err(SyncError::SessionExpired {
                            message: "stored session cannot be refreshed without OIDC refresh token and metadata"
                                .to_string(),
                        });
                    };
                    (
                        rt,
                        TokenRefreshTarget::Oidc {
                            token_endpoint: endpoint,
                            client_id: cid,
                        },
                    )
                }
            };

            guard.refresh_in_flight = true;
            guard.refresh_generation = guard.refresh_generation.wrapping_add(1);
            let my_gen = guard.refresh_generation;
            let my_epoch = guard.session_epoch;
            drop(guard);

            let mut flight_guard = RefreshFlightGuard::new(self, my_gen);
            let refresh_result = refresher.refresh_tokens(TokenRefreshRequest {
                target,
                refresh_token: rt,
            });

            let outcome = match refresh_result {
                Ok(tokens) => {
                    if tokens.access_token.trim().is_empty() {
                        self.record_transient_failure(
                            my_gen,
                            SyncError::InvalidInput {
                                message: "token refresh returned an empty access_token".to_string(),
                            },
                        )
                    } else {
                        let next_rt = tokens
                            .refresh_token
                            .filter(|r| !r.trim().is_empty())
                            .or_else(|| Some(rt.to_string()));
                        let next_expires = tokens
                            .expires_at
                            .filter(|s| !s.trim().is_empty())
                            .or_else(|| {
                                tokens
                                    .expires_in
                                    .filter(|secs| *secs > 0)
                                    .map(|secs| (Utc::now() + Duration::seconds(secs)).to_rfc3339())
                            });
                        let next_email = tokens
                            .user_email
                            .filter(|s| !s.trim().is_empty())
                            .or(current.user_email);
                        let next_full_name = tokens
                            .user_full_name
                            .filter(|s| !s.trim().is_empty())
                            .or(current.user_full_name);
                        let next = StoredSession {
                            auth_mode: current.auth_mode,
                            access_token: tokens.access_token,
                            refresh_token: next_rt,
                            expires_at: next_expires,
                            workspace_id: current.workspace_id,
                            user_email: next_email,
                            user_full_name: next_full_name,
                            issuer_url: current.issuer_url,
                            token_endpoint: current.token_endpoint,
                            client_id: current.client_id,
                        };
                        self.commit_refreshed_session(my_gen, my_epoch, next)
                    }
                }
                Err(SyncError::SessionExpired { message }) => {
                    self.commit_expired_session(my_gen, my_epoch, message)
                }
                Err(other) => self.record_transient_failure(my_gen, other),
            };

            flight_guard.disarm();
            return outcome;
        }
    }

    fn commit_refreshed_session(
        &self,
        my_gen: u64,
        my_epoch: u64,
        next: StoredSession,
    ) -> SyncResult<StoredSession> {
        let _write_guard = self.lock_write()?;
        if self.lock_state()?.session_epoch != my_epoch {
            return self.finish_superseded(my_gen);
        }

        if let Err(err) = self.store.save(&next) {
            return self.record_transient_failure(my_gen, err);
        }

        let mut guard = self.lock_state()?;
        if guard.session_epoch != my_epoch {
            return self.finish_superseded_locked(&mut guard, my_gen);
        }

        guard.cached = Some(next.clone());
        guard.loaded = true;
        guard.session_epoch = guard.session_epoch.wrapping_add(1);
        guard.refresh_in_flight = false;
        guard.last_refresh_outcome = Some((my_gen, RefreshAttemptOutcome::Success(next.clone())));
        self.condvar.notify_all();
        Ok(next)
    }

    fn commit_expired_session(
        &self,
        my_gen: u64,
        my_epoch: u64,
        message: String,
    ) -> SyncResult<StoredSession> {
        let _write_guard = self.lock_write()?;
        if self.lock_state()?.session_epoch != my_epoch {
            return self.finish_superseded(my_gen);
        }

        let _ = self.store.clear();

        let mut guard = self.lock_state()?;
        if guard.session_epoch != my_epoch {
            return self.finish_superseded_locked(&mut guard, my_gen);
        }

        let err = SyncError::SessionExpired { message };
        let snapshot = RefreshFailureSnapshot::from_error(&err);
        guard.cached = None;
        guard.loaded = true;
        guard.session_epoch = guard.session_epoch.wrapping_add(1);
        guard.refresh_in_flight = false;
        guard.last_refresh_outcome = Some((my_gen, RefreshAttemptOutcome::Failure(snapshot)));
        self.condvar.notify_all();
        Err(err)
    }

    fn record_transient_failure(&self, my_gen: u64, err: SyncError) -> SyncResult<StoredSession> {
        let snapshot = RefreshFailureSnapshot::from_error(&err);
        let mut guard = self.lock_state()?;
        guard.refresh_in_flight = false;
        guard.last_refresh_outcome = Some((my_gen, RefreshAttemptOutcome::Failure(snapshot)));
        self.condvar.notify_all();
        Err(err)
    }

    fn finish_superseded(&self, my_gen: u64) -> SyncResult<StoredSession> {
        let mut guard = self.lock_state()?;
        self.finish_superseded_locked(&mut guard, my_gen)
    }

    fn finish_superseded_locked(
        &self,
        guard: &mut std::sync::MutexGuard<'_, AuthState>,
        my_gen: u64,
    ) -> SyncResult<StoredSession> {
        guard.refresh_in_flight = false;
        guard.last_refresh_outcome = Some((my_gen, RefreshAttemptOutcome::Superseded));
        self.condvar.notify_all();
        Err(SyncError::Unauthenticated)
    }

    fn lock_state(&self) -> SyncResult<std::sync::MutexGuard<'_, AuthState>> {
        self.state.lock().map_err(|_| SyncError::SessionStore {
            message: "auth manager state mutex poisoned".to_string(),
        })
    }

    fn lock_write(&self) -> SyncResult<std::sync::MutexGuard<'_, ()>> {
        self.write_lock.lock().map_err(|_| SyncError::SessionStore {
            message: "auth manager write mutex poisoned".to_string(),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use uuid::Uuid;

    use super::*;
    use crate::session_store::InMemorySessionStore;

    struct StubRefresher<F> {
        calls: AtomicUsize,
        handler: F,
    }

    impl<F> StubRefresher<F>
    where
        F: Fn(TokenRefreshRequest<'_>) -> SyncResult<RefreshedTokens> + Send + Sync,
    {
        fn new(handler: F) -> Self {
            Self {
                calls: AtomicUsize::new(0),
                handler,
            }
        }
    }

    impl<F> TokenRefresher for StubRefresher<F>
    where
        F: Fn(TokenRefreshRequest<'_>) -> SyncResult<RefreshedTokens> + Send + Sync,
    {
        fn refresh_tokens(&self, req: TokenRefreshRequest<'_>) -> SyncResult<RefreshedTokens> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            (self.handler)(req)
        }
    }

    fn sample_session(access: &str, refresh: Option<&str>, expires_at: Option<&str>) -> StoredSession {
        StoredSession {
            auth_mode: SessionAuthMode::Oidc,
            access_token: access.to_string(),
            refresh_token: refresh.map(str::to_string),
            expires_at: expires_at.map(str::to_string),
            workspace_id: Some(Uuid::now_v7()),
            user_email: Some("admin@magatzem.local".to_string()),
            user_full_name: Some("Admin".to_string()),
            issuer_url: Some("https://auth.magatzem.local/application/o/magatzem/".to_string()),
            token_endpoint: Some("https://auth.magatzem.local/application/o/token/".to_string()),
            client_id: Some("magatzem-desktop".to_string()),
        }
    }

    fn sample_token_resp(
        access: &str,
        refresh: Option<&str>,
        expires_in: Option<i64>,
    ) -> RefreshedTokens {
        RefreshedTokens::from(OidcTokenResponse {
            access_token: access.to_string(),
            token_type: Some("Bearer".to_string()),
            expires_in,
            refresh_token: refresh.map(str::to_string),
            id_token: None,
            scope: None,
        })
    }

    #[test]
    fn valid_access_token_uses_cache_or_triggers_proactive_leeway_refresh() {
        let store = Arc::new(InMemorySessionStore::new());
        let manager = AuthManager::with_leeway(store.clone(), Duration::seconds(30));
        let dbg = format!("{manager:?}");
        assert!(!dbg.contains("tok"));

        let future = (Utc::now() + Duration::minutes(10)).to_rfc3339();
        manager
            .store_session(sample_session("fresh-access", Some("fresh-refresh"), Some(&future)))
            .unwrap();

        let no_call_refresher = StubRefresher::new(|_| unreachable!("should not refresh"));
        let active = manager.valid_access_token(&no_call_refresher).unwrap();
        assert_eq!(active.access_token, "fresh-access");
        assert_eq!(no_call_refresher.calls.load(Ordering::SeqCst), 0);

        // Store an expiring session (< 30s left) and verify proactive refresh runs once and preserves prior refresh_token if omitted.
        let soon = (Utc::now() + Duration::seconds(10)).to_rfc3339();
        let rotating_refresher = StubRefresher::new(|req| {
            assert_eq!(req.refresh_token, "expiring-refresh");
            assert_eq!(
                req.target,
                TokenRefreshTarget::Oidc {
                    token_endpoint: "https://auth.magatzem.local/application/o/token/",
                    client_id: "magatzem-desktop",
                }
            );
            Ok(sample_token_resp("rotated-access", None, Some(900)))
        });
        let seeded_store = Arc::new(InMemorySessionStore::with_session(sample_session(
            "expiring-access",
            Some("expiring-refresh"),
            Some(&soon),
        )));
        let mgr2 = AuthManager::with_leeway(seeded_store.clone(), Duration::seconds(30));
        let updated = mgr2.valid_access_token(&rotating_refresher).unwrap();
        assert_eq!(updated.access_token, "rotated-access");
        assert_eq!(updated.refresh_token.as_deref(), Some("expiring-refresh"));
        assert_eq!(rotating_refresher.calls.load(Ordering::SeqCst), 1);
        assert_eq!(
            seeded_store.load().unwrap().unwrap().access_token,
            "rotated-access"
        );
    }

    #[test]
    fn concurrent_unauthorized_refresh_runs_single_flight_and_clears_on_401() {
        let store = Arc::new(InMemorySessionStore::with_session(sample_session(
            "old-access",
            Some("rt-1"),
            None,
        )));
        let manager = Arc::new(AuthManager::new(store.clone()));
        let refresher = Arc::new(StubRefresher::new(|req| {
            assert_eq!(req.refresh_token, "rt-1");
            std::thread::sleep(std::time::Duration::from_millis(60));
            Ok(sample_token_resp("new-access", Some("rt-2"), Some(900)))
        }));

        let mut handles = Vec::new();
        for _ in 0..4 {
            let mgr = Arc::clone(&manager);
            let rf = Arc::clone(&refresher);
            handles.push(std::thread::spawn(move || {
                mgr.refresh_after_unauthorized("old-access", rf.as_ref())
            }));
        }

        for h in handles {
            let res = h.join().unwrap().unwrap();
            assert_eq!(res.access_token, "new-access");
            assert_eq!(res.refresh_token.as_deref(), Some("rt-2"));
        }
        assert_eq!(refresher.calls.load(Ordering::SeqCst), 1);

        // Definitive SessionExpired clears stored session across threads; transient error preserves it.
        let transient = StubRefresher::new(|_| Err(SyncError::Transport {
            message: "socket reset".to_string(),
        }));
        let err = manager
            .refresh_after_unauthorized("new-access", &transient)
            .unwrap_err();
        assert!(err.is_retryable());
        assert!(store.load().unwrap().is_some());

        let expired = StubRefresher::new(|_| {
            Err(SyncError::SessionExpired {
                message: "refresh token revoked".to_string(),
            })
        });
        let exp_err = manager
            .refresh_after_unauthorized("new-access", &expired)
            .unwrap_err();
        assert!(exp_err.is_auth_failure());
        assert!(store.load().unwrap().is_none());
    }

    #[test]
    fn clear_session_during_in_flight_refresh_discards_stale_tokens() {
        let store = Arc::new(InMemorySessionStore::with_session(sample_session(
            "tok-1",
            Some("rt-1"),
            None,
        )));
        let manager = Arc::new(AuthManager::new(store.clone()));
        let started = Arc::new((Mutex::new(false), Condvar::new()));
        let proceed = Arc::new((Mutex::new(false), Condvar::new()));

        let started_ref = Arc::clone(&started);
        let proceed_ref = Arc::clone(&proceed);
        let refresher = Arc::new(StubRefresher::new(move |_| {
            {
                let (lock, cv) = &*started_ref;
                let mut g = lock.lock().unwrap();
                *g = true;
                cv.notify_all();
            }
            {
                let (lock, cv) = &*proceed_ref;
                let mut g = lock.lock().unwrap();
                while !*g {
                    g = cv.wait(g).unwrap();
                }
            }
            Ok(sample_token_resp("stale-new", Some("stale-rt"), None))
        }));

        let mgr_bg = Arc::clone(&manager);
        let rf_bg = Arc::clone(&refresher);
        let t = std::thread::spawn(move || mgr_bg.refresh_after_unauthorized("tok-1", rf_bg.as_ref()));

        {
            let (lock, cv) = &*started;
            let mut g = lock.lock().unwrap();
            while !*g {
                g = cv.wait(g).unwrap();
            }
        }
        manager.clear_session().unwrap();
        {
            let (lock, cv) = &*proceed;
            let mut g = lock.lock().unwrap();
            *g = true;
            cv.notify_all();
        }

        let err = t.join().unwrap().unwrap_err();
        assert!(matches!(err, SyncError::Unauthenticated));
        assert!(store.load().unwrap().is_none());
    }

    #[test]
    fn blank_access_token_or_missing_refresh_token_handles_session_expiration() {
        let store_blank_access = Arc::new(InMemorySessionStore::with_session(sample_session(
            "   ",
            Some("rt-valid"),
            None,
        )));
        let mgr = AuthManager::new(store_blank_access);
        let refresher = StubRefresher::new(|req| {
            assert_eq!(req.refresh_token, "rt-valid");
            Ok(sample_token_resp("repaired-access", Some("rt-next"), None))
        });
        let refreshed = mgr.valid_access_token(&refresher).unwrap();
        assert_eq!(refreshed.access_token, "repaired-access");
        assert_eq!(refresher.calls.load(Ordering::SeqCst), 1);

        // Integration/bearer tokens without refresh_token clear cleanly on expiration/401.
        let store_no_rt = Arc::new(InMemorySessionStore::with_session(sample_session(
            "mgz_it_abc",
            None,
            None,
        )));
        let mgr_no_rt = AuthManager::new(store_no_rt.clone());
        let no_call = StubRefresher::new(|_| unreachable!("should not call refresher"));
        let err = mgr_no_rt
            .refresh_after_unauthorized("mgz_it_abc", &no_call)
            .unwrap_err();
        assert!(matches!(err, SyncError::SessionExpired { .. }));
        assert!(store_no_rt.load().unwrap().is_none());
    }

    #[test]
    fn native_session_refreshes_single_flight_without_oidc_metadata_and_preserves_on_transient_error() {
        let store = Arc::new(InMemorySessionStore::with_session(StoredSession {
            auth_mode: SessionAuthMode::Native,
            access_token: "native-old".to_string(),
            refresh_token: Some("native-rt-1".to_string()),
            expires_at: Some((Utc::now() + Duration::seconds(5)).to_rfc3339()),
            workspace_id: None,
            user_email: Some("op@magatzem.local".to_string()),
            user_full_name: Some("Op".to_string()),
            issuer_url: None,
            token_endpoint: None,
            client_id: None,
        }));
        let manager = AuthManager::with_leeway(store.clone(), Duration::seconds(30));

        let transient = StubRefresher::new(|req| {
            assert_eq!(req.target, TokenRefreshTarget::NativeApi);
            Err(SyncError::Transport {
                message: "network down".to_string(),
            })
        });
        assert!(manager.valid_access_token(&transient).unwrap_err().is_retryable());
        assert!(store.load().unwrap().is_some());

        let rotating = StubRefresher::new(|req| {
            assert_eq!(req.target, TokenRefreshTarget::NativeApi);
            assert_eq!(req.refresh_token, "native-rt-1");
            Ok(sample_token_resp("native-new", Some("native-rt-2"), Some(900)))
        });
        let updated = manager.valid_access_token(&rotating).unwrap();
        assert_eq!(updated.auth_mode, SessionAuthMode::Native);
        assert_eq!(updated.access_token, "native-new");
        assert_eq!(updated.refresh_token.as_deref(), Some("native-rt-2"));
        assert_eq!(rotating.calls.load(Ordering::SeqCst), 1);

        let revoked = StubRefresher::new(|_| {
            Err(SyncError::SessionExpired {
                message: "revoked".to_string(),
            })
        });
        assert!(
            manager
                .refresh_after_unauthorized("native-new", &revoked)
                .unwrap_err()
                .is_auth_failure()
        );
        assert!(store.load().unwrap().is_none());
    }

    #[test]
    fn token_refresh_request_redacts_token_and_preserves_native_metadata() {
        let req = TokenRefreshRequest {
            target: TokenRefreshTarget::NativeApi,
            refresh_token: "super-secret-rt-999",
        };
        assert!(!format!("{req:?}").contains("super-secret-rt-999"));
        assert!(format!("{req:?}").contains("[REDACTED]"));

        let store = Arc::new(InMemorySessionStore::with_session(StoredSession {
            auth_mode: SessionAuthMode::Native,
            access_token: "old-at".to_string(),
            refresh_token: Some("old-rt".to_string()),
            expires_at: Some((Utc::now() + Duration::seconds(5)).to_rfc3339()),
            workspace_id: None,
            user_email: Some("old@magatzem.local".to_string()),
            user_full_name: Some("Old Name".to_string()),
            issuer_url: None,
            token_endpoint: None,
            client_id: None,
        }));
        let manager = AuthManager::with_leeway(store, Duration::seconds(30));
        let refresher = StubRefresher::new(|_| {
            Ok(RefreshedTokens {
                access_token: "new-at".to_string(),
                refresh_token: Some("new-rt".to_string()),
                expires_in: Some(900),
                expires_at: Some("2099-06-01T12:00:00Z".to_string()),
                user_email: Some("new@magatzem.local".to_string()),
                user_full_name: Some("New Name".to_string()),
            })
        });
        let dbg_tokens = format!("{:?}", refresher.refresh_tokens(req).unwrap());
        assert!(!dbg_tokens.contains("new-at"));
        assert!(!dbg_tokens.contains("new-rt"));

        let updated = manager.valid_access_token(&refresher).unwrap();
        assert_eq!(updated.expires_at.as_deref(), Some("2099-06-01T12:00:00Z"));
        assert_eq!(updated.user_email.as_deref(), Some("new@magatzem.local"));
        assert_eq!(updated.user_full_name.as_deref(), Some("New Name"));
    }
}
