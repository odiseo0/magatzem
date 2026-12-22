//! Local-first SQLite persistence, outbox intents, media cache queue, and view projections.

pub mod db;
pub mod error;
pub mod media_queue;
mod migrations;
pub mod ops_outbox;
pub mod outbox;
pub mod projector;
pub mod queries;

pub use db::{
    META_BOUND_WORKSPACE_ID, META_DEVICE_ID, META_LAST_SSE_EVENT_ID, META_TABLE_PAGE_SIZE,
    PragmaStatus, Storage,
};
pub use error::{StorageError, StorageResult};
pub use media_queue::{MediaCacheRecord, MediaPurpose, MediaUploadStatus, OfflineMediaInput};
pub use ops_outbox::{
    ApplyStarterTemplatePayload, BatchStatusIntent, CreateCategoryPayload, CreateIncidentPayload,
    CreateItemPayload, CreateLocationPayload, CreateSupplierPayload, CycleCountLineDelta,
    CycleCountLineInputPayload, EnqueueBatchTransitionInput, EnqueueCreateCategoryInput,
    EnqueueCreateIncidentInput, EnqueueCreateItemInput, EnqueueCreateLocationInput,
    EnqueueCreateSupplierInput, EnqueueCycleCountLineInput, EnqueueReceiveRestockLineInput,
    EnqueueReceiveRestockOrderInput, EnqueueRegisterRfidTagInput, EnqueueResolveIncidentInput,
    EnqueueRestockOrderItemInput, EnqueueSendRestockOrderInput, EnqueueSubmitCycleCountInput,
    EnqueueUpdateCategoryInput, EnqueueUpdateItemInput, EnqueueUpdateLocationInput,
    EnqueueUpdateRfidTagInput, EnqueueUpdateSupplierInput, EnqueueUpsertItemUomInput,
    EnqueueUpsertRestockOrderInput, EnqueuedEntityOperation, EntityUpsertIntent, ItemIntentRecord,
    ItemUomIntentRecord, ItemUomWritePayload, QuarantineBatchPayload,
    ReceiveRestockLineInputPayload, ReceiveRestockOrderPayload, RegisterRfidTagPayload,
    ReleaseBatchPayload, ResolveIncidentPayload, RestockOrderItemInputPayload,
    SendRestockOrderPayload, StarterTemplateProfile, SubmitCycleCountPayload,
    UpdateCategoryPayload, UpdateItemPayload, UpdateLocationPayload, UpdateRfidTagPayload,
    UpdateSupplierPayload, UpsertItemUomPayload, UpsertRestockOrderPayload, double_option,
};
pub use outbox::{
    ClaimedOutboxOperation, DiscardDependentsPolicy, DiscardedConflictReport,
    EnqueueExtendedMovementInput, EnqueueMovementInput, EnqueueOutboxInput, EnqueuedMovement,
    MAX_OUTBOX_DEPENDS_ON, NewLocalIntent, OutboxRecord, RecordMovementPayload, RecoveredQueues,
    StockDeltaIntent,
};
pub use projector::{
    BatchProjection, CategoryProjection, CycleCountAbcScope, CycleCountProjection,
    CycleCountStatus, EntityStatus, IncidentProjection, IncidentStatus, IncidentType,
    ItemProjection, ItemUomProjection, LocationProjection, MovementProjection,
    RestockOrderItemProjection, RestockOrderProjection, RestockOrderStatus, RfidTagProjection,
    SnapshotProjection, StockBalanceProjection, SupplierProjection, SyncChangeEntity,
    SyncReceiptResolution, WorkspaceContextProjection,
};
pub use queries::{
    AlertSummary, CycleCountItemRow, DashboardBundle, DashboardItemRow, DashboardQuery,
    DashboardSnapshot, FoldedBalance, FoldedBatchSummary, FoldedMovementSummary,
    FoldedRestockOrderView, ItemDetailView, ItemLocationBalance, PendingReviewEntry,
    RestockSuggestionGroup, RestockSuggestionLine, SyncCursorState,
};
