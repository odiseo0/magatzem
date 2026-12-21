pub mod auth;
pub mod contract_check;
pub mod contracts;
pub mod engine;
pub mod error;
pub mod http_client;
pub mod mapper;
pub mod media_client;
pub mod media_worker;
pub mod oidc;
pub mod reconcile;
pub mod session_store;
pub mod sse;

pub use auth::{
    AuthManager, RefreshedTokens, TokenRefreshRequest, TokenRefreshTarget, TokenRefresher,
};
pub use oidc::{
    LoopbackCallbackListener, OidcFlowConfig, PkceChallenge, PreparedOidcLogin, build_authorize_url,
    discover_oidc, exchange_authorization_code, pkce_s256_challenge, refresh_oidc_token,
    validate_oidc_redirect_uri,
};
pub use engine::{ServerRefreshOutcome, SyncCycleReport, SyncEngine, SyncEngineConfig};
pub use error::{SyncError, SyncResult};
pub use http_client::{ApiClientConfig, ApiHttpClient, validate_api_base_url};
pub use magatzem_core::{ApiErrorCode, OutboxStatus};
pub use mapper::{
    map_change_log, map_claimed_outbox_to_envelope, map_snapshot, map_workspace_context,
};
pub use media_client::{
    DownloadedMedia, GarageMediaClient, LocalFileDigest, MAX_MEDIA_TRANSFER_BYTES,
    MediaUploadTask, compute_file_digest, resolve_media_cache_dir, sanitized_cache_filename,
    validate_garage_presigned_url,
};
pub use media_worker::{MediaDrainReport, MediaQueueWorker, MediaWorkerConfig};
pub use reconcile::{
    ConflictDiscardOptions, ConflictDiscardResult, ConflictReconciler, ConflictRetryOptions,
    ConflictRetryResult,
};
pub use session_store::{
    DEFAULT_KEYRING_ACCOUNT, DEFAULT_KEYRING_SERVICE, InMemorySessionStore, KeyringSessionStore,
    SessionAuthMode, SessionStore, StoredSession,
};
pub use sse::{BackoffPolicy, SseClient, SseConfig, SseEvent, SseExitReason, SseFrame, SseParser, StopSignal};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

/// Server resolution status for an operation sent via `POST /v1/sync/operations`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncOperationStatus {
    Applied,
    Conflict,
    Rejected,
}

/// Validation errors for `SyncOperationReceipt` payloads (`docs/api-v1.md` §2.9).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SyncContractError {
    #[error("applied receipt requires positive cursor and no error fields")]
    AppliedReceiptInvalid,
    #[error("conflict/rejected receipt requires error_code and no cursor")]
    FailureReceiptInvalid,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawSyncOperationReceipt {
    operation_id: Uuid,
    status: SyncOperationStatus,
    cursor: Option<i64>,
    error_code: Option<ApiErrorCode>,
    message: Option<String>,
    #[serde(default)]
    details: Option<serde_json::Value>,
}

/// Validated per-operation receipt returned by `magatzem-api` sync endpoint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RawSyncOperationReceipt", rename_all = "camelCase")]
pub struct SyncOperationReceipt {
    operation_id: Uuid,
    status: SyncOperationStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    cursor: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error_code: Option<ApiErrorCode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    details: Option<serde_json::Value>,
}

impl TryFrom<RawSyncOperationReceipt> for SyncOperationReceipt {
    type Error = SyncContractError;

    fn try_from(raw: RawSyncOperationReceipt) -> Result<Self, Self::Error> {
        Self::new(
            raw.operation_id,
            raw.status,
            raw.cursor,
            raw.error_code,
            raw.message,
            raw.details,
        )
    }
}

impl SyncOperationReceipt {
    /// Constructs a validated sync receipt matching `contracts/api-v1/schemas.json#/$defs/SyncOperationReceipt`.
    pub fn new(
        operation_id: Uuid,
        status: SyncOperationStatus,
        cursor: Option<i64>,
        error_code: Option<ApiErrorCode>,
        message: Option<String>,
        details: Option<serde_json::Value>,
    ) -> Result<Self, SyncContractError> {
        match status {
            SyncOperationStatus::Applied => {
                if !cursor.is_some_and(|c| c > 0)
                    || error_code.is_some()
                    || message.is_some()
                    || details.is_some()
                {
                    return Err(SyncContractError::AppliedReceiptInvalid);
                }
            }
            SyncOperationStatus::Conflict | SyncOperationStatus::Rejected => {
                if cursor.is_some() || error_code.is_none() {
                    return Err(SyncContractError::FailureReceiptInvalid);
                }
            }
        }

        Ok(Self {
            operation_id,
            status,
            cursor,
            error_code,
            message,
            details,
        })
    }

    /// Returns the operation ID.
    #[must_use]
    pub const fn operation_id(&self) -> Uuid {
        self.operation_id
    }

    /// Returns the server resolution status.
    #[must_use]
    pub const fn status(&self) -> SyncOperationStatus {
        self.status
    }

    /// Returns the monotonic `sync_change_log` cursor when `status == Applied`.
    #[must_use]
    pub const fn cursor(&self) -> Option<i64> {
        self.cursor
    }

    /// Returns the error code when `status` is `Conflict` or `Rejected`.
    #[must_use]
    pub const fn error_code(&self) -> Option<ApiErrorCode> {
        self.error_code
    }

    /// Returns the optional human-readable server message (`SyncOperationReceipt.message`).
    #[must_use]
    pub fn message(&self) -> Option<&str> {
        self.message.as_deref()
    }

    /// Returns optional structured details emitted with a conflict/rejected receipt.
    #[must_use]
    pub const fn details(&self) -> Option<&serde_json::Value> {
        self.details.as_ref()
    }

    /// Returns `true` when the operation must move to «Por revisar» and stop optimistic folding.
    #[must_use]
    pub const fn requires_review(&self) -> bool {
        matches!(
            self.status,
            SyncOperationStatus::Conflict | SyncOperationStatus::Rejected
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_error_codes_roundtrip_screaming_snake_case() {
        let cases = [
            (ApiErrorCode::InsufficientStock, "\"INSUFFICIENT_STOCK\""),
            (ApiErrorCode::VersionConflict, "\"VERSION_CONFLICT\""),
            (
                ApiErrorCode::BatchRequiredForPositiveAdjustment,
                "\"BATCH_REQUIRED_FOR_POSITIVE_ADJUSTMENT\"",
            ),
            (ApiErrorCode::MediaNotConfirmed, "\"MEDIA_NOT_CONFIRMED\""),
            (ApiErrorCode::InternalError, "\"INTERNAL_ERROR\""),
        ];

        for (code, expected) in cases {
            let serialized = serde_json::to_string(&code).unwrap();
            assert_eq!(serialized, expected);
            let decoded: ApiErrorCode = serde_json::from_str(&serialized).unwrap();
            assert_eq!(decoded, code);
        }
    }

    #[test]
    fn sync_operation_receipt_enforces_api_v1_contract_invariants() {
        let applied_json =
            r#"{"operationId":"019b2d00-0001-7000-8000-000000000001","status":"applied","cursor":1482}"#;
        let applied: SyncOperationReceipt = serde_json::from_str(applied_json).unwrap();
        assert!(!applied.requires_review());
        assert_eq!(applied.cursor(), Some(1482));
        assert_eq!(serde_json::to_string(&applied).unwrap(), applied_json);

        let conflict_json = r#"{
            "operationId": "019b2d00-0001-7000-8000-000000000002",
            "status": "conflict",
            "errorCode": "INSUFFICIENT_STOCK",
            "message": "Saldo insuficiente en servidor",
            "details": { "availableQty": 0 }
        }"#;
        let conflict: SyncOperationReceipt = serde_json::from_str(conflict_json).unwrap();
        assert!(conflict.requires_review());
        assert_eq!(conflict.cursor(), None);
        assert_eq!(conflict.error_code(), Some(ApiErrorCode::InsufficientStock));
        assert_eq!(conflict.message(), Some("Saldo insuficiente en servidor"));
        assert_eq!(conflict.details().and_then(|d| d.get("availableQty")).and_then(|v| v.as_i64()), Some(0));

        let rejected_json = r#"{
            "operationId": "019b2d00-0001-7000-8000-000000000003",
            "status": "rejected",
            "errorCode": "FORBIDDEN_PERMISSION"
        }"#;
        let rejected: SyncOperationReceipt = serde_json::from_str(rejected_json).unwrap();
        assert!(rejected.requires_review());
        assert_eq!(rejected.error_code(), Some(ApiErrorCode::ForbiddenPermission));

        // Reject invalid applied receipts (missing cursor, cursor <= 0, or errorCode present)
        assert!(
            serde_json::from_str::<SyncOperationReceipt>(
                r#"{"operationId":"019b2d00-0001-7000-8000-000000000001","status":"applied"}"#
            )
            .is_err()
        );
        assert!(
            serde_json::from_str::<SyncOperationReceipt>(
                r#"{"operationId":"019b2d00-0001-7000-8000-000000000001","status":"applied","cursor":0}"#
            )
            .is_err()
        );
        assert!(
            serde_json::from_str::<SyncOperationReceipt>(
                r#"{"operationId":"019b2d00-0001-7000-8000-000000000001","status":"applied","cursor":10,"errorCode":"NOT_FOUND"}"#
            )
            .is_err()
        );

        // Reject invalid conflict/rejected receipts (missing errorCode or cursor present)
        assert!(
            serde_json::from_str::<SyncOperationReceipt>(
                r#"{"operationId":"019b2d00-0001-7000-8000-000000000002","status":"conflict"}"#
            )
            .is_err()
        );
        assert!(
            serde_json::from_str::<SyncOperationReceipt>(
                r#"{"operationId":"019b2d00-0001-7000-8000-000000000003","status":"rejected","cursor":5,"errorCode":"NOT_FOUND"}"#
            )
            .is_err()
        );
    }
}
