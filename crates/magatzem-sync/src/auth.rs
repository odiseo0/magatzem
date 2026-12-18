//! JWT session manager with single-flight rotating refresh token serialization.

use std::fmt;
use std::sync::{Condvar, Mutex};

use chrono::{Duration, Utc};
use magatzem_core::ApiErrorCode;

use crate::contracts::AuthTokensResponse;
use crate::error::{SyncError, SyncResult};
use crate::session_store::{SessionStore, StoredSession};

const DEFAULT_REFRESH_LEEWAY_SECS: i64 = 30;

/// Abstracts the `POST /v1/auth/refresh` transport call so [`AuthManager`] can be tested
/// deterministically without live sockets while preserving single-flight concurrency rules.
pub trait TokenRefresher: Send + Sync {
    /// Exchanges a rotating `refresh_token` for a fresh access/refresh token pair.
    fn refresh_tokens(&self, refresh_token: &str) -> SyncResult<AuthTokensResponse>;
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
                request_id,
            } => Self::ForbiddenPermission {
                code: *code,
                message: message.clone(),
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
                request_id,
            } => SyncError::ForbiddenPermission {
                code: *code,
                message: message.clone(),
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

/// Thread-safe JWT session coordinator guaranteeing single-flight refresh rotation.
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

    /// Validates and persists a newly authenticated login session in [`SessionStore`].
    pub fn store_login_session(
        &self,
        tokens: AuthTokensResponse,
        user_email: Option<String>,
    ) -> SyncResult<StoredSession> {
        validate_tokens(&tokens)?;
        let session = StoredSession::from_tokens(tokens, user_email);

        let _write_guard = self.lock_write()?;
        self.store.save(&session)?;

        let mut guard = self.lock_state()?;
        guard.cached = Some(session.clone());
        guard.loaded = true;
        guard.session_epoch = guard.session_epoch.wrapping_add(1);
        self.condvar.notify_all();
        Ok(session)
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
    /// of firing duplicate `/v1/auth/refresh` requests that would revoke a rotating refresh token.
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

            if current.refresh_token.trim().is_empty() {
                drop(guard);
                let _ = self.clear_session_if_access_token(&current.access_token);
                return Err(SyncError::SessionExpired {
                    message: "stored refresh token is blank".to_string(),
                });
            }

            guard.refresh_in_flight = true;
            guard.refresh_generation = guard.refresh_generation.wrapping_add(1);
            let my_gen = guard.refresh_generation;
            let my_epoch = guard.session_epoch;
            drop(guard);

            let mut flight_guard = RefreshFlightGuard::new(self, my_gen);
            let refresh_result = refresher.refresh_tokens(&current.refresh_token);

            let outcome = match refresh_result {
                Ok(tokens) => match validate_tokens(&tokens) {
                    Ok(()) => {
                        let next = StoredSession {
                            access_token: tokens.access_token,
                            refresh_token: tokens.refresh_token,
                            expires_at: tokens.expires_at,
                            workspace_id: tokens.workspace_id.or(current.workspace_id),
                            user_email: current.user_email,
                        };
                        self.commit_refreshed_session(my_gen, my_epoch, next)
                    }
                    Err(err) => self.record_transient_failure(my_gen, err),
                },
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

fn validate_tokens(tokens: &AuthTokensResponse) -> SyncResult<()> {
    if tokens.access_token.trim().is_empty() || tokens.refresh_token.trim().is_empty() {
        return Err(SyncError::InvalidInput {
            message: "accessToken and refreshToken must not be blank".to_string(),
        });
    }
    Ok(())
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
        F: Fn(&str) -> SyncResult<AuthTokensResponse> + Send + Sync,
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
        F: Fn(&str) -> SyncResult<AuthTokensResponse> + Send + Sync,
    {
        fn refresh_tokens(&self, refresh_token: &str) -> SyncResult<AuthTokensResponse> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            (self.handler)(refresh_token)
        }
    }

    fn sample_session(access: &str, refresh: &str, expires_at: Option<&str>) -> StoredSession {
        StoredSession {
            access_token: access.to_string(),
            refresh_token: refresh.to_string(),
            expires_at: expires_at.map(str::to_string),
            workspace_id: Some(Uuid::now_v7()),
            user_email: Some("admin@magatzem.local".to_string()),
        }
    }

    #[test]
    fn valid_access_token_uses_cache_or_triggers_proactive_leeway_refresh() {
        let store = Arc::new(InMemorySessionStore::new());
        let manager = AuthManager::with_leeway(store.clone(), Duration::seconds(30));
        let dbg = format!("{manager:?}");
        assert!(!dbg.contains("tok"));

        let future = (Utc::now() + Duration::minutes(10)).to_rfc3339();
        manager
            .store_login_session(
                AuthTokensResponse {
                    access_token: "fresh-access".to_string(),
                    refresh_token: "fresh-refresh".to_string(),
                    expires_at: Some(future),
                    workspace_id: None,
                },
                Some("op@magatzem.local".to_string()),
            )
            .unwrap();

        let no_call_refresher = StubRefresher::new(|_| unreachable!("should not refresh"));
        let active = manager.valid_access_token(&no_call_refresher).unwrap();
        assert_eq!(active.access_token, "fresh-access");
        assert_eq!(no_call_refresher.calls.load(Ordering::SeqCst), 0);

        // Store an expiring session (< 30s left) and verify proactive refresh runs once.
        let soon = (Utc::now() + Duration::seconds(10)).to_rfc3339();
        let rotating_refresher = StubRefresher::new(|rt| {
            assert_eq!(rt, "expiring-refresh");
            Ok(AuthTokensResponse {
                access_token: "rotated-access".to_string(),
                refresh_token: "rotated-refresh".to_string(),
                expires_at: Some((Utc::now() + Duration::minutes(15)).to_rfc3339()),
                workspace_id: None,
            })
        });
        let seeded_store = Arc::new(InMemorySessionStore::with_session(sample_session(
            "expiring-access",
            "expiring-refresh",
            Some(&soon),
        )));
        let mgr2 = AuthManager::with_leeway(seeded_store.clone(), Duration::seconds(30));
        let updated = mgr2.valid_access_token(&rotating_refresher).unwrap();
        assert_eq!(updated.access_token, "rotated-access");
        assert_eq!(updated.refresh_token, "rotated-refresh");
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
            "rt-1",
            None,
        )));
        let manager = Arc::new(AuthManager::new(store.clone()));
        let refresher = Arc::new(StubRefresher::new(|rt| {
            assert_eq!(rt, "rt-1");
            std::thread::sleep(std::time::Duration::from_millis(60));
            Ok(AuthTokensResponse {
                access_token: "new-access".to_string(),
                refresh_token: "rt-2".to_string(),
                expires_at: Some((Utc::now() + Duration::minutes(15)).to_rfc3339()),
                workspace_id: None,
            })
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
            assert_eq!(res.refresh_token, "rt-2");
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
            "tok-1", "rt-1", None,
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
            Ok(AuthTokensResponse {
                access_token: "stale-new".to_string(),
                refresh_token: "stale-rt".to_string(),
                expires_at: None,
                workspace_id: None,
            })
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
    fn blank_access_token_triggers_refresh_and_blank_refresh_clears_session() {
        let store_blank_access = Arc::new(InMemorySessionStore::with_session(sample_session(
            "   ",
            "rt-valid",
            None,
        )));
        let mgr = AuthManager::new(store_blank_access.clone());
        let refresher = StubRefresher::new(|rt| {
            assert_eq!(rt, "rt-valid");
            Ok(AuthTokensResponse {
                access_token: "repaired-access".to_string(),
                refresh_token: "rt-next".to_string(),
                expires_at: None,
                workspace_id: None,
            })
        });
        let refreshed = mgr.valid_access_token(&refresher).unwrap();
        assert_eq!(refreshed.access_token, "repaired-access");
        assert_eq!(refresher.calls.load(Ordering::SeqCst), 1);

        let store_both_blank = Arc::new(InMemorySessionStore::with_session(sample_session(
            "   ", "   ", None,
        )));
        let mgr_blank = AuthManager::new(store_both_blank.clone());
        let no_call = StubRefresher::new(|_| unreachable!("should not call refresher"));
        let err = mgr_blank.valid_access_token(&no_call).unwrap_err();
        assert!(matches!(err, SyncError::SessionExpired { .. }));
        assert!(store_both_blank.load().unwrap().is_none());
    }
}
