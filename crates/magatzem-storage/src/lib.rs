//! Local-first SQLite persistence, outbox intents, media cache queue, and view projections.

pub mod db;
pub mod error;
pub mod media_queue;
mod migrations;
pub mod outbox;
pub mod projector;
pub mod queries;

pub use db::{
    META_BOUND_WORKSPACE_ID, META_DEVICE_ID, META_LAST_SSE_EVENT_ID, PragmaStatus, Storage,
};
pub use error::{StorageError, StorageResult};
pub use media_queue::{MediaCacheRecord, MediaPurpose, MediaUploadStatus, OfflineMediaInput};
pub use outbox::{
    ClaimedOutboxOperation, DiscardDependentsPolicy, DiscardedConflictReport, EnqueueMovementInput,
    EnqueueOutboxInput, EnqueuedMovement, MAX_OUTBOX_DEPENDS_ON, NewLocalIntent, OutboxRecord,
    RecordMovementPayload, RecoveredQueues, StockDeltaIntent,
};
pub use projector::{
    BatchProjection, CycleCountAbcScope, CycleCountProjection, CycleCountStatus, EntityStatus,
    IncidentProjection, IncidentStatus, IncidentType, ItemProjection, ItemUomProjection,
    LocationProjection, MovementProjection, RestockOrderItemProjection, RestockOrderProjection,
    RestockOrderStatus, RfidTagProjection, SnapshotProjection, StockBalanceProjection,
    SupplierProjection, SyncChangeEntity, SyncReceiptResolution, WorkspaceContextProjection,
};
pub use queries::{
    AlertSummary, DashboardBundle, DashboardItemRow, DashboardQuery, DashboardSnapshot,
    FoldedBalance, PendingReviewEntry, SyncCursorState,
};
