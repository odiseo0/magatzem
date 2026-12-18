//! Secure OS credential storage abstraction for JWT session tokens.
//!
//! Tokens are stored exclusively in the OS keyring (`keyring = "=3.6.3"`) or in
//! ephemeral memory during automated tests — never in SQLite or plaintext files.
//!
//! Sources:
//! - https://docs.rs/keyring/3.6.3/keyring/struct.Entry.html
//! - https://docs.rs/keyring/3.6.3/keyring/enum.Error.html

use std::fmt;
use std::sync::Mutex;

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::contracts::OidcTokenResponse;
use crate::error::{SyncError, SyncResult};

/// Default OS keyring service identifier for desktop sessions.
pub const DEFAULT_KEYRING_SERVICE: &str = "magatzem.desktop.session";
/// Default OS keyring account identifier for desktop sessions.
pub const DEFAULT_KEYRING_ACCOUNT: &str = "default";

/// Authenticated OIDC/JWT session held in memory and persisted exclusively via [`SessionStore`].
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredSession {
    pub access_token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_email: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_full_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issuer_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_endpoint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
}

impl fmt::Debug for StoredSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StoredSession")
            .field("access_token", &"[REDACTED]")
            .field(
                "refresh_token",
                &self.refresh_token.as_ref().map(|_| "[REDACTED]"),
            )
            .field("expires_at", &self.expires_at)
            .field("workspace_id", &self.workspace_id)
            .field("user_email", &self.user_email)
            .field("user_full_name", &self.user_full_name)
            .field("issuer_url", &self.issuer_url)
            .field("token_endpoint", &self.token_endpoint)
            .field("client_id", &self.client_id)
            .finish()
    }
}

impl StoredSession {
    /// Builds a [`StoredSession`] from an Authentik OIDC token response and discovery metadata.
    #[must_use]
    pub fn from_oidc_token(
        resp: OidcTokenResponse,
        issuer_url: String,
        token_endpoint: String,
        client_id: String,
        workspace_id: Option<Uuid>,
        user_email: Option<String>,
        user_full_name: Option<String>,
    ) -> Self {
        let expires_at = resp
            .expires_in
            .filter(|secs| *secs > 0)
            .map(|secs| (Utc::now() + Duration::seconds(secs)).to_rfc3339());
        Self {
            access_token: resp.access_token,
            refresh_token: resp.refresh_token.filter(|rt| !rt.trim().is_empty()),
            expires_at,
            workspace_id,
            user_email,
            user_full_name,
            issuer_url: Some(issuer_url),
            token_endpoint: Some(token_endpoint),
            client_id: Some(client_id),
        }
    }

    /// Returns `true` if `expires_at` is set and falls within `now + leeway` (or fails to parse).
    #[must_use]
    pub fn is_access_token_expiring_within(&self, now: DateTime<Utc>, leeway: Duration) -> bool {
        let Some(raw) = self.expires_at.as_deref() else {
            return false;
        };
        match DateTime::parse_from_rfc3339(raw) {
            Ok(parsed) => parsed.with_timezone(&Utc) <= now + leeway,
            Err(_) => true,
        }
    }
}

/// Persistence boundary for active JWT session credentials.
pub trait SessionStore: Send + Sync {
    /// Loads the stored session if present.
    fn load(&self) -> SyncResult<Option<StoredSession>>;

    /// Persists or rotates the stored session atomically within the store.
    fn save(&self, session: &StoredSession) -> SyncResult<()>;

    /// Clears any stored session; succeeds cleanly if none exists.
    fn clear(&self) -> SyncResult<()>;
}

/// Ephemeral thread-safe [`SessionStore`] used in automated unit and integration tests.
#[derive(Default)]
pub struct InMemorySessionStore {
    inner: Mutex<Option<StoredSession>>,
}

impl InMemorySessionStore {
    /// Creates an empty in-memory session store.
    #[must_use]
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(None),
        }
    }

    /// Creates an in-memory session store pre-populated with a session.
    #[must_use]
    pub fn with_session(session: StoredSession) -> Self {
        Self {
            inner: Mutex::new(Some(session)),
        }
    }
}

impl fmt::Debug for InMemorySessionStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let has_session = self.inner.lock().map(|g| g.is_some()).unwrap_or(false);
        f.debug_struct("InMemorySessionStore")
            .field("has_session", &has_session)
            .finish()
    }
}

impl SessionStore for InMemorySessionStore {
    fn load(&self) -> SyncResult<Option<StoredSession>> {
        let guard = self.inner.lock().map_err(|_| SyncError::SessionStore {
            message: "in-memory session store mutex poisoned".to_string(),
        })?;
        Ok(guard.clone())
    }

    fn save(&self, session: &StoredSession) -> SyncResult<()> {
        let mut guard = self.inner.lock().map_err(|_| SyncError::SessionStore {
            message: "in-memory session store mutex poisoned".to_string(),
        })?;
        *guard = Some(session.clone());
        Ok(())
    }

    fn clear(&self) -> SyncResult<()> {
        let mut guard = self.inner.lock().map_err(|_| SyncError::SessionStore {
            message: "in-memory session store mutex poisoned".to_string(),
        })?;
        *guard = None;
        Ok(())
    }
}

/// OS-native keyring [`SessionStore`] backed by `keyring = "=3.6.3"`.
///
/// Serializes operations across threads because Windows Credential Manager and D-Bus Secret
/// Service document failures under concurrent multi-threaded access to the same entry.
pub struct KeyringSessionStore {
    service: String,
    account: String,
    lock: Mutex<()>,
}

impl fmt::Debug for KeyringSessionStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KeyringSessionStore")
            .field("service", &self.service)
            .field("account", &self.account)
            .finish()
    }
}

impl KeyringSessionStore {
    /// Creates a [`KeyringSessionStore`] bound to non-blank `service` and `account` names.
    pub fn new(service: impl Into<String>, account: impl Into<String>) -> SyncResult<Self> {
        let service = service.into();
        let account = account.into();
        if service.trim().is_empty() || account.trim().is_empty() {
            return Err(SyncError::InvalidInput {
                message: "keyring service and account must not be blank".to_string(),
            });
        }
        Ok(Self {
            service,
            account,
            lock: Mutex::new(()),
        })
    }

    /// Creates a [`KeyringSessionStore`] with the default desktop service and account IDs.
    #[must_use]
    pub fn default_desktop() -> Self {
        Self {
            service: DEFAULT_KEYRING_SERVICE.to_string(),
            account: DEFAULT_KEYRING_ACCOUNT.to_string(),
            lock: Mutex::new(()),
        }
    }

    fn entry(&self) -> SyncResult<keyring::Entry> {
        keyring::Entry::new(&self.service, &self.account).map_err(|err| SyncError::SessionStore {
            message: format!("failed to initialize keyring entry: {err}"),
        })
    }
}

impl SessionStore for KeyringSessionStore {
    fn load(&self) -> SyncResult<Option<StoredSession>> {
        let _guard = self.lock.lock().map_err(|_| SyncError::SessionStore {
            message: "keyring session store mutex poisoned".to_string(),
        })?;
        let entry = self.entry()?;
        match entry.get_password() {
            Ok(raw_json) => {
                let session: StoredSession =
                    serde_json::from_str(&raw_json).map_err(|err| SyncError::SessionStore {
                        message: format!("failed to decode session from keyring: {err}"),
                    })?;
                Ok(Some(session))
            }
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(err) => Err(SyncError::SessionStore {
                message: format!("failed to read session from keyring: {err}"),
            }),
        }
    }

    fn save(&self, session: &StoredSession) -> SyncResult<()> {
        let _guard = self.lock.lock().map_err(|_| SyncError::SessionStore {
            message: "keyring session store mutex poisoned".to_string(),
        })?;
        let encoded = serde_json::to_string(session).map_err(|err| SyncError::Serialization {
            message: format!("failed to encode session for keyring: {err}"),
        })?;
        let entry = self.entry()?;
        entry
            .set_password(&encoded)
            .map_err(|err| SyncError::SessionStore {
                message: format!("failed to store session in keyring: {err}"),
            })
    }

    fn clear(&self) -> SyncResult<()> {
        let _guard = self.lock.lock().map_err(|_| SyncError::SessionStore {
            message: "keyring session store mutex poisoned".to_string(),
        })?;
        let entry = self.entry()?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(err) => Err(SyncError::SessionStore {
                message: format!("failed to delete session from keyring: {err}"),
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_session_and_stores_redact_tokens_in_debug_and_roundtrip() {
        let ws_id = Uuid::now_v7();
        let session = StoredSession {
            access_token: "super_secret_jwt_access_123".to_string(),
            refresh_token: Some("super_secret_refresh_456".to_string()),
            expires_at: Some("2026-12-18T03:00:00Z".to_string()),
            workspace_id: Some(ws_id),
            user_email: Some("operador@magatzem.local".to_string()),
            user_full_name: Some("Operador Central".to_string()),
            issuer_url: Some("https://auth.magatzem.local/application/o/magatzem/".to_string()),
            token_endpoint: Some("https://auth.magatzem.local/application/o/token/".to_string()),
            client_id: Some("magatzem-desktop".to_string()),
        };

        let dbg = format!("{session:?}");
        assert!(!dbg.contains("super_secret_jwt_access_123"));
        assert!(!dbg.contains("super_secret_refresh_456"));
        assert!(dbg.contains("[REDACTED]"));
        assert!(dbg.contains("operador@magatzem.local"));

        let store = InMemorySessionStore::new();
        assert!(store.load().unwrap().is_none());
        store.save(&session).unwrap();
        let store_dbg = format!("{store:?}");
        assert!(!store_dbg.contains("super_secret"));
        assert_eq!(store.load().unwrap(), Some(session.clone()));
        store.clear().unwrap();
        assert!(store.load().unwrap().is_none());

        let kr = KeyringSessionStore::default_desktop();
        assert!(format!("{kr:?}").contains(DEFAULT_KEYRING_SERVICE));
        assert!(KeyringSessionStore::new("   ", "default").is_err());

        let now = DateTime::parse_from_rfc3339("2026-12-18T02:59:40Z")
            .unwrap()
            .with_timezone(&Utc);
        assert!(session.is_access_token_expiring_within(now, Duration::seconds(30)));
        assert!(!session.is_access_token_expiring_within(now, Duration::seconds(10)));

        let invalid_exp = StoredSession {
            expires_at: Some("not-a-timestamp".to_string()),
            ..session
        };
        assert!(invalid_exp.is_access_token_expiring_within(now, Duration::seconds(10)));
    }
}
