use thiserror::Error;
use uuid::Uuid;

/// Result alias for local SQLite storage operations.
pub type StorageResult<T> = Result<T, StorageError>;

/// Errors returned by `magatzem-storage` connections, migrations, outbox, and projections.
#[derive(Debug, Error)]
pub enum StorageError {
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("filesystem error: {0}")]
    Io(#[from] std::io::Error),
    #[error("json serialization error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("domain validation error: {0}")]
    Domain(#[from] magatzem_core::DomainError),
    #[error("FEFO validation error: {0}")]
    Fefo(#[from] magatzem_core::FefoError),
    #[error("invalid sqlite PRAGMA {pragma}: expected {expected}, got {actual}")]
    InvalidPragma {
        pragma: &'static str,
        expected: &'static str,
        actual: String,
    },
    #[error(
        "insufficient stock for item {item_id} at location {location_id}: available {available_qty}, requested delta {requested_delta}"
    )]
    InsufficientStock {
        item_id: Uuid,
        location_id: Uuid,
        available_qty: i64,
        requested_delta: i32,
    },
    #[error(
        "expirable item {item_id} at location {location_id} requires batch code and expiration date for positive adjustment"
    )]
    BatchRequiredForPositiveAdjustment { item_id: Uuid, location_id: Uuid },
    #[error(
        "quantity overflow for item {item_id} at location {location_id}: resulting qty {resulting_qty} exceeds MAX_BASE_QTY"
    )]
    QuantityOverflow {
        item_id: Uuid,
        location_id: Uuid,
        resulting_qty: i64,
    },
    #[error("forbidden: workspace member lacks {permission} permission")]
    ForbiddenPermission { permission: &'static str },
    #[error("{entity} not found: {id}")]
    NotFound { entity: &'static str, id: String },
    #[error("invalid input: {message}")]
    InvalidInput { message: String },
    #[error("workspace mismatch: local storage is bound to {expected}, got {actual}")]
    WorkspaceMismatch { expected: Uuid, actual: Uuid },
    #[error("corrupted or invalid stored data in {context}: {detail}")]
    InvalidStoredData {
        context: &'static str,
        detail: String,
    },
}
