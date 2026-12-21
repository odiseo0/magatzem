//! Typed errors for `magatzem-sync` HTTPS, authentication, keyring, and SSE operations.

use std::sync::{Mutex, MutexGuard};

use magatzem_core::ApiErrorCode;
use thiserror::Error;

use crate::contracts::WorkspaceSummaryDto;

/// Result alias for synchronization, authentication, and media operations.
pub type SyncResult<T> = Result<T, SyncError>;

/// Errors returned by `magatzem-sync` clients and orchestrators.
#[derive(Debug, Error)]
pub enum SyncError {
    #[error("invalid API base URL: {message}")]
    InvalidBaseUrl { message: String },

    #[error("invalid sync input: {message}")]
    InvalidInput { message: String },

    #[error("authentication required: no active session")]
    Unauthenticated,

    #[error("session expired: {message}")]
    SessionExpired { message: String },

    #[error("multiple active workspaces available; operator selection required")]
    WorkspaceSelectionRequired {
        workspaces: Vec<WorkspaceSummaryDto>,
    },

    #[error("user has no active workspaces in Magatzem")]
    NoActiveWorkspaces,

    #[error("authentication flow cancelled by user")]
    AuthCancelled,

    #[error("forbidden permission ({code:?}): {message}")]
    ForbiddenPermission {
        code: ApiErrorCode,
        message: String,
        reason: Option<String>,
        request_id: Option<String>,
    },

    #[error("sync cursor expired (410 Gone): {message}")]
    CursorExpired {
        message: String,
        request_id: Option<String>,
    },

    #[error("SSE stream endpoint unsupported (HTTP {status})")]
    SseUnsupported { status: u16 },

    #[error("API request failed with HTTP {status}: {message}")]
    Api {
        status: u16,
        code: Option<ApiErrorCode>,
        message: String,
        details: Option<Box<serde_json::Value>>,
        request_id: Option<String>,
    },

    #[error("HTTP transport failed: {message}")]
    Transport { message: String },

    #[error("wire payload serialization/deserialization failed: {message}")]
    Serialization { message: String },

    #[error("OS session store operation failed: {message}")]
    SessionStore { message: String },

    #[error("internal synchronization lock poisoned: {message}")]
    LockPoisoned { message: String },

    #[error(transparent)]
    Storage(Box<magatzem_storage::StorageError>),
}

pub(crate) fn lock_storage(
    storage: &Mutex<magatzem_storage::Storage>,
) -> SyncResult<MutexGuard<'_, magatzem_storage::Storage>> {
    storage.lock().map_err(|_| SyncError::LockPoisoned {
        message: "storage mutex poisoned".to_string(),
    })
}

impl From<magatzem_storage::StorageError> for SyncError {
    fn from(err: magatzem_storage::StorageError) -> Self {
        Self::Storage(Box::new(err))
    }
}

impl SyncError {
    /// Returns `true` when the failure is transient and eligible for retry with backoff.
    #[must_use]
    pub const fn is_retryable(&self) -> bool {
        match self {
            Self::Transport { .. } => true,
            Self::Api { status, .. } => *status == 429 || *status >= 500,
            _ => false,
        }
    }

    /// Returns `true` when authentication must be re-established interactively.
    #[must_use]
    pub const fn is_auth_failure(&self) -> bool {
        matches!(self, Self::Unauthenticated | Self::SessionExpired { .. })
    }
}
