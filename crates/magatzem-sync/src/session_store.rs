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
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::contracts::{AuthTokenPairDto, OidcTokenResponse};
use crate::error::{SyncError, SyncResult};

/// Default OS keyring service identifier for desktop sessions.
pub const DEFAULT_KEYRING_SERVICE: &str = "magatzem.desktop.session";
/// Default OS keyring account identifier for desktop sessions.
pub const DEFAULT_KEYRING_ACCOUNT: &str = "default";

const MAX_CHUNK_UTF16_UNITS: usize = 1000;
const MAX_CHUNK_UTF8_BYTES: usize = 2000;
const MAX_KEYRING_CHUNKS: usize = 32;
const CHUNK_MANIFEST_VERSION: u8 = 1;

#[derive(Debug, Serialize, Deserialize)]
struct ChunkManifest {
    #[serde(rename = "__magatzemChunked")]
    version: u8,
    chunks: usize,
    sha256: String,
}

fn chunk_account(base_account: &str, index: usize) -> String {
    format!("{base_account}.chunk.{index}")
}

fn sha256_hex(input: &str) -> String {
    hex::encode(Sha256::digest(input.as_bytes()))
}

fn split_into_chunks(input: &str) -> Vec<&str> {
    if input.is_empty() {
        return vec![""];
    }
    let mut chunks = Vec::new();
    let mut start = 0;
    let mut utf16_units = 0;
    let mut utf8_bytes = 0;

    for (idx, ch) in input.char_indices() {
        let ch_utf16 = ch.len_utf16();
        let ch_utf8 = ch.len_utf8();
        if idx > start
            && (utf16_units + ch_utf16 > MAX_CHUNK_UTF16_UNITS
                || utf8_bytes + ch_utf8 > MAX_CHUNK_UTF8_BYTES)
        {
            chunks.push(&input[start..idx]);
            start = idx;
            utf16_units = 0;
            utf8_bytes = 0;
        }
        utf16_units += ch_utf16;
        utf8_bytes += ch_utf8;
    }
    if start < input.len() {
        chunks.push(&input[start..]);
    }
    chunks
}

enum CredentialRead {
    Found(String),
    NotFound,
}

trait CredentialBackend {
    fn get(&self, account: &str) -> SyncResult<CredentialRead>;
    fn set(&self, account: &str, value: &str) -> SyncResult<()>;
    fn delete(&self, account: &str) -> SyncResult<()>;
}

struct OsKeyringBackend<'a> {
    service: &'a str,
}

impl OsKeyringBackend<'_> {
    fn entry(&self, account: &str) -> SyncResult<keyring::Entry> {
        keyring::Entry::new(self.service, account).map_err(|err| SyncError::SessionStore {
            message: format!("failed to initialize keyring entry: {err}"),
        })
    }
}

impl CredentialBackend for OsKeyringBackend<'_> {
    fn get(&self, account: &str) -> SyncResult<CredentialRead> {
        let entry = self.entry(account)?;
        match entry.get_password() {
            Ok(raw) => Ok(CredentialRead::Found(raw)),
            Err(keyring::Error::NoEntry) => Ok(CredentialRead::NotFound),
            Err(err) => Err(SyncError::SessionStore {
                message: format!("failed to read session from keyring: {err}"),
            }),
        }
    }

    fn set(&self, account: &str, value: &str) -> SyncResult<()> {
        let entry = self.entry(account)?;
        entry
            .set_password(value)
            .map_err(|err| SyncError::SessionStore {
                message: format!("failed to store session in keyring: {err}"),
            })
    }

    fn delete(&self, account: &str) -> SyncResult<()> {
        let entry = self.entry(account)?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(err) => Err(SyncError::SessionStore {
                message: format!("failed to delete session from keyring: {err}"),
            }),
        }
    }
}

fn load_from_backend(backend: &dyn CredentialBackend, account: &str) -> SyncResult<Option<StoredSession>> {
    let raw = match backend.get(account)? {
        CredentialRead::Found(raw) => raw,
        CredentialRead::NotFound => return Ok(None),
    };

    if let Ok(manifest) = serde_json::from_str::<ChunkManifest>(&raw) {
        if manifest.version != CHUNK_MANIFEST_VERSION
            || !(1..=MAX_KEYRING_CHUNKS).contains(&manifest.chunks)
        {
            return Err(SyncError::SessionStore {
                message: format!(
                    "invalid chunked session manifest (version={}, chunks={})",
                    manifest.version, manifest.chunks
                ),
            });
        }
        let mut full_json = String::new();
        for i in 0..manifest.chunks {
            let chunk_key = chunk_account(account, i);
            match backend.get(&chunk_key)? {
                CredentialRead::Found(part) => full_json.push_str(&part),
                CredentialRead::NotFound => {
                    return Err(SyncError::SessionStore {
                        message: format!("missing keyring session chunk {i} of {}", manifest.chunks),
                    });
                }
            }
        }
        if sha256_hex(&full_json) != manifest.sha256 {
            return Err(SyncError::SessionStore {
                message: "chunked keyring session checksum mismatch".to_string(),
            });
        }
        let session: StoredSession =
            serde_json::from_str(&full_json).map_err(|err| SyncError::SessionStore {
                message: format!("failed to decode chunked session from keyring: {err}"),
            })?;
        return Ok(Some(session));
    }

    let session: StoredSession =
        serde_json::from_str(&raw).map_err(|err| SyncError::SessionStore {
            message: format!("failed to decode session from keyring: {err}"),
        })?;
    Ok(Some(session))
}

fn save_to_backend(
    backend: &dyn CredentialBackend,
    account: &str,
    session: &StoredSession,
) -> SyncResult<()> {
    let encoded = serde_json::to_string(session).map_err(|err| SyncError::Serialization {
        message: format!("failed to encode session for keyring: {err}"),
    })?;

    let prev_chunks = match backend.get(account)? {
        CredentialRead::Found(prev) => serde_json::from_str::<ChunkManifest>(&prev)
            .map(|m| m.chunks.min(MAX_KEYRING_CHUNKS))
            .unwrap_or(0),
        CredentialRead::NotFound => 0,
    };

    let chunks = split_into_chunks(&encoded);
    if chunks.len() == 1 {
        backend.set(account, chunks[0])?;
        for i in 0..prev_chunks {
            backend.delete(&chunk_account(account, i))?;
        }
        return Ok(());
    }

    if chunks.len() > MAX_KEYRING_CHUNKS {
        return Err(SyncError::SessionStore {
            message: format!(
                "serialized session requires {} keyring chunks, exceeding limit of {}",
                chunks.len(),
                MAX_KEYRING_CHUNKS
            ),
        });
    }

    for (i, chunk) in chunks.iter().enumerate() {
        backend.set(&chunk_account(account, i), chunk)?;
    }

    let manifest = ChunkManifest {
        version: CHUNK_MANIFEST_VERSION,
        chunks: chunks.len(),
        sha256: sha256_hex(&encoded),
    };
    let manifest_json =
        serde_json::to_string(&manifest).map_err(|err| SyncError::Serialization {
            message: format!("failed to encode session manifest for keyring: {err}"),
        })?;
    backend.set(account, &manifest_json)?;

    for i in chunks.len()..prev_chunks {
        backend.delete(&chunk_account(account, i))?;
    }
    Ok(())
}

fn clear_from_backend(backend: &dyn CredentialBackend, account: &str) -> SyncResult<()> {
    let known_chunks = match backend.get(account) {
        Ok(CredentialRead::Found(prev)) => serde_json::from_str::<ChunkManifest>(&prev)
            .map(|m| m.chunks.min(MAX_KEYRING_CHUNKS))
            .unwrap_or(0),
        Ok(CredentialRead::NotFound) | Err(_) => 0,
    };

    backend.delete(account)?;

    let scan_floor = known_chunks.clamp(8, MAX_KEYRING_CHUNKS);
    for i in 0..MAX_KEYRING_CHUNKS {
        let key = chunk_account(account, i);
        if i < scan_floor {
            backend.delete(&key)?;
        } else {
            match backend.get(&key) {
                Ok(CredentialRead::Found(_)) => backend.delete(&key)?,
                Ok(CredentialRead::NotFound) | Err(_) => break,
            }
        }
    }
    Ok(())
}

/// Authentication protocol mode governing how [`StoredSession`] refreshes tokens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionAuthMode {
    #[default]
    Oidc,
    Native,
}

/// Authenticated OIDC/JWT session held in memory and persisted exclusively via [`SessionStore`].
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredSession {
    #[serde(default)]
    pub auth_mode: SessionAuthMode,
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
            .field("auth_mode", &self.auth_mode)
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
            auth_mode: SessionAuthMode::Oidc,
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

    /// Builds a [`StoredSession`] from a native API `/v1/auth/login` or `/v1/auth/refresh` pair.
    #[must_use]
    pub fn from_native_token_pair(pair: AuthTokenPairDto, workspace_id: Option<Uuid>) -> Self {
        let expires_at = if !pair.expires_at.trim().is_empty() {
            Some(pair.expires_at)
        } else {
            (pair.expires_in > 0)
                .then(|| (Utc::now() + Duration::seconds(pair.expires_in)).to_rfc3339())
        };
        Self {
            auth_mode: SessionAuthMode::Native,
            access_token: pair.access_token,
            refresh_token: (!pair.refresh_token.trim().is_empty()).then_some(pair.refresh_token),
            expires_at,
            workspace_id,
            user_email: Some(pair.user.email),
            user_full_name: Some(pair.user.full_name),
            issuer_url: None,
            token_endpoint: None,
            client_id: None,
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
}

impl SessionStore for KeyringSessionStore {
    fn load(&self) -> SyncResult<Option<StoredSession>> {
        let _guard = self.lock.lock().map_err(|_| SyncError::SessionStore {
            message: "keyring session store mutex poisoned".to_string(),
        })?;
        let backend = OsKeyringBackend {
            service: &self.service,
        };
        load_from_backend(&backend, &self.account)
    }

    fn save(&self, session: &StoredSession) -> SyncResult<()> {
        let _guard = self.lock.lock().map_err(|_| SyncError::SessionStore {
            message: "keyring session store mutex poisoned".to_string(),
        })?;
        let backend = OsKeyringBackend {
            service: &self.service,
        };
        save_to_backend(&backend, &self.account, session)
    }

    fn clear(&self) -> SyncResult<()> {
        let _guard = self.lock.lock().map_err(|_| SyncError::SessionStore {
            message: "keyring session store mutex poisoned".to_string(),
        })?;
        let backend = OsKeyringBackend {
            service: &self.service,
        };
        clear_from_backend(&backend, &self.account)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    struct FakeWindowsKeyringBackend {
        entries: Mutex<HashMap<String, String>>,
    }

    impl FakeWindowsKeyringBackend {
        fn new() -> Self {
            Self {
                entries: Mutex::new(HashMap::new()),
            }
        }

        fn keys(&self) -> Vec<String> {
            let mut keys: Vec<String> = self.entries.lock().unwrap().keys().cloned().collect();
            keys.sort();
            keys
        }

        fn set_raw_unvalidated(&self, account: &str, value: &str) {
            self.entries
                .lock()
                .unwrap()
                .insert(account.to_string(), value.to_string());
        }
    }

    impl CredentialBackend for FakeWindowsKeyringBackend {
        fn get(&self, account: &str) -> SyncResult<CredentialRead> {
            Ok(match self.entries.lock().unwrap().get(account) {
                Some(v) => CredentialRead::Found(v.clone()),
                None => CredentialRead::NotFound,
            })
        }

        fn set(&self, account: &str, value: &str) -> SyncResult<()> {
            let utf16_bytes = value.encode_utf16().count() * 2;
            if utf16_bytes > 2560 {
                return Err(SyncError::SessionStore {
                    message: "failed to store session in keyring: Attribute 'password encoded as UTF-16' is longer than platform limit of 2560 chars".to_string(),
                });
            }
            self.entries
                .lock()
                .unwrap()
                .insert(account.to_string(), value.to_string());
            Ok(())
        }

        fn delete(&self, account: &str) -> SyncResult<()> {
            self.entries.lock().unwrap().remove(account);
            Ok(())
        }
    }

    #[test]
    fn stored_session_and_stores_redact_tokens_in_debug_and_roundtrip() {
        let ws_id = Uuid::now_v7();
        let session = StoredSession {
            auth_mode: SessionAuthMode::Oidc,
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

    #[test]
    fn chunked_keyring_roundtrip_respects_windows_utf16_limit_and_cleans_stale_chunks() {
        let backend = FakeWindowsKeyringBackend::new();
        let account = DEFAULT_KEYRING_ACCOUNT;

        let small = StoredSession {
            auth_mode: SessionAuthMode::Oidc,
            access_token: "short_access".to_string(),
            refresh_token: Some("short_refresh".to_string()),
            expires_at: Some("2026-12-19T12:00:00Z".to_string()),
            workspace_id: None,
            user_email: Some("pedro@magatzem.local".to_string()),
            user_full_name: Some("Pedro".to_string()),
            issuer_url: Some("https://auth.example.com/application/o/magatzem/".to_string()),
            token_endpoint: Some("https://auth.example.com/application/o/token/".to_string()),
            client_id: Some("client-1".to_string()),
        };

        // 1. Small session stores in a single entry with no chunk keys.
        save_to_backend(&backend, account, &small).unwrap();
        assert_eq!(backend.keys(), vec![account.to_string()]);
        assert_eq!(load_from_backend(&backend, account).unwrap(), Some(small.clone()));

        // 2. Large Authentik-like session (~5 KB + multi-byte Unicode/emoji) chunks safely under 2560 bytes.
        let large = StoredSession {
            access_token: "eyJ".to_string() + &"a".repeat(2400),
            refresh_token: Some("rt_".to_string() + &"b".repeat(2200)),
            user_full_name: Some("Pedro 📦 Magatzem — Almacén Central 🚀".repeat(4)),
            ..small.clone()
        };
        save_to_backend(&backend, account, &large).unwrap();
        assert!(backend.keys().len() > 3);
        assert_eq!(load_from_backend(&backend, account).unwrap(), Some(large.clone()));

        // 3. Overwrite with a smaller multi-chunk session: stale tail chunks are deleted.
        let medium = StoredSession {
            access_token: "eyJ".to_string() + &"c".repeat(1400),
            refresh_token: Some("rt_short".to_string()),
            ..small.clone()
        };
        let prev_count = backend.keys().len();
        save_to_backend(&backend, account, &medium).unwrap();
        assert!(backend.keys().len() < prev_count);
        assert_eq!(load_from_backend(&backend, account).unwrap(), Some(medium));

        // 4. Overwrite with small session: all chunk keys are removed.
        save_to_backend(&backend, account, &small).unwrap();
        assert_eq!(backend.keys(), vec![account.to_string()]);
        assert_eq!(load_from_backend(&backend, account).unwrap(), Some(small));

        // 5. Clear removes primary entry and any chunks.
        save_to_backend(&backend, account, &large).unwrap();
        clear_from_backend(&backend, account).unwrap();
        assert!(backend.keys().is_empty());
        assert_eq!(load_from_backend(&backend, account).unwrap(), None);
    }

    #[test]
    fn chunked_keyring_detects_corruption_and_missing_chunks() {
        let backend = FakeWindowsKeyringBackend::new();
        let account = DEFAULT_KEYRING_ACCOUNT;
        let large = StoredSession {
            auth_mode: SessionAuthMode::Oidc,
            access_token: "x".repeat(2600),
            refresh_token: Some("y".repeat(600)),
            expires_at: None,
            workspace_id: None,
            user_email: Some("a@b.c".to_string()),
            user_full_name: None,
            issuer_url: None,
            token_endpoint: None,
            client_id: None,
        };

        save_to_backend(&backend, account, &large).unwrap();

        // Corrupt chunk 0 -> SHA-256 mismatch.
        backend.set_raw_unvalidated(&chunk_account(account, 0), "corrupted");
        let err = load_from_backend(&backend, account).unwrap_err();
        assert!(matches!(err, SyncError::SessionStore { .. }));

        // Delete chunk 1 -> missing chunk error.
        save_to_backend(&backend, account, &large).unwrap();
        backend.delete(&chunk_account(account, 1)).unwrap();
        let err = load_from_backend(&backend, account).unwrap_err();
        assert!(matches!(err, SyncError::SessionStore { .. }));
    }

    #[test]
    fn native_session_stores_compactly_cleans_orphaned_chunks_and_redacts_tokens() {
        use crate::contracts::UserProfileDto;

        let backend = FakeWindowsKeyringBackend::new();
        let account = DEFAULT_KEYRING_ACCOUNT;
        // Seed orphaned legacy chunks (even without manifest) and ensure clear removes them.
        backend.set_raw_unvalidated(&chunk_account(account, 0), "orphan0");
        backend.set_raw_unvalidated(&chunk_account(account, 3), "orphan3");
        clear_from_backend(&backend, account).unwrap();
        assert!(backend.keys().is_empty());

        let pair = AuthTokenPairDto {
            token_type: "Bearer".to_string(),
            access_token: "native-jwt-secret".to_string(),
            refresh_token: "native-refresh-secret".to_string(),
            expires_at: "2026-12-21T15:00:00Z".to_string(),
            expires_in: 900,
            user: UserProfileDto {
                user_id: Uuid::now_v7(),
                email: "op@magatzem.local".to_string(),
                full_name: "Operador".to_string(),
                status: "active".to_string(),
                workspaces: Vec::new(),
            },
        };
        let session = StoredSession::from_native_token_pair(pair, None);
        assert_eq!(session.auth_mode, SessionAuthMode::Native);
        assert_eq!(session.issuer_url, None);
        let dbg = format!("{session:?}");
        assert!(!dbg.contains("native-jwt-secret"));
        assert!(!dbg.contains("native-refresh-secret"));
        assert!(dbg.contains("Native"));

        save_to_backend(&backend, account, &session).unwrap();
        assert_eq!(backend.keys(), vec![account.to_string()]);
        assert_eq!(load_from_backend(&backend, account).unwrap(), Some(session));
    }

    #[test]
    fn clear_from_backend_deletes_primary_and_chunks_even_when_primary_get_errors() {
        struct FailPrimaryGetBackend {
            inner: FakeWindowsKeyringBackend,
            fail_key: String,
        }

        impl CredentialBackend for FailPrimaryGetBackend {
            fn get(&self, account: &str) -> SyncResult<CredentialRead> {
                if account == self.fail_key {
                    return Err(SyncError::SessionStore {
                        message: "corrupted primary entry".to_string(),
                    });
                }
                self.inner.get(account)
            }

            fn set(&self, account: &str, secret: &str) -> SyncResult<()> {
                self.inner.set(account, secret)
            }

            fn delete(&self, account: &str) -> SyncResult<()> {
                self.inner.delete(account)
            }
        }

        let inner = FakeWindowsKeyringBackend::new();
        let account = DEFAULT_KEYRING_ACCOUNT;
        inner.set_raw_unvalidated(account, "\x00corrupt");
        inner.set_raw_unvalidated(&chunk_account(account, 0), "chunk0");
        inner.set_raw_unvalidated(&chunk_account(account, 2), "chunk2");
        let backend = FailPrimaryGetBackend {
            inner,
            fail_key: account.to_string(),
        };

        clear_from_backend(&backend, account).unwrap();
        assert!(backend.inner.keys().is_empty());
    }
}
