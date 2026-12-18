//! Local-first SQLite persistence, outbox intents, media cache queue, and view projections.

pub mod db;
pub mod error;
pub mod media_queue;
mod migrations;
pub mod outbox;
pub mod projector;
pub mod queries;

pub use db::{PragmaStatus, Storage};
pub use error::{StorageError, StorageResult};
pub use media_queue::{MediaCacheRecord, MediaPurpose, MediaUploadStatus, OfflineMediaInput};
pub use outbox::{
    EnqueueMovementInput, EnqueueOutboxInput, EnqueuedMovement, MAX_OUTBOX_DEPENDS_ON,
    NewLocalIntent, OutboxRecord, RecordMovementPayload, StockDeltaIntent,
};
pub use projector::{
    BatchProjection, EntityStatus, IncidentProjection, IncidentStatus, IncidentType,
    ItemProjection, LocationProjection, SnapshotProjection, StockBalanceProjection,
    SupplierProjection, SyncReceiptResolution, WorkspaceContextProjection,
};
pub use queries::{
    AlertSummary, DashboardBundle, DashboardItemRow, DashboardQuery, DashboardSnapshot,
    FoldedBalance, PendingReviewEntry, SyncCursorState,
};
