//! Typed `camelCase` HTTP/Sync/Garage wire DTOs matching `docs/api-v1.md` and `docs/database-schema.md`.

use std::collections::BTreeMap;
use std::fmt;

use chrono::NaiveDate;
use magatzem_core::{
    ApiErrorCode, AssetStatus, BatchStatus, CaptureMethod, CountingUnit, ItemKind, LocationRole,
    LocationType, MovementKind, RfidTagStatus, RfidTagType, RfidTargetType, StockThresholds,
    UomUsageRole, WorkspacePermissions, WorkspaceRole,
};
use magatzem_storage::{EntityStatus, IncidentStatus, IncidentType, MediaPurpose};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::SyncOperationReceipt;

/// Standard HTTP headers defined by `docs/api-v1.md` §1 & §2.9.
pub const HEADER_AUTHORIZATION: &str = "Authorization";
pub const HEADER_WORKSPACE_ID: &str = "X-Workspace-Id";
pub const HEADER_DEVICE_ID: &str = "X-Device-Id";
pub const HEADER_IDEMPOTENCY_KEY: &str = "Idempotency-Key";
pub const HEADER_LAST_EVENT_ID: &str = "Last-Event-ID";

/// Uniform `4xx`/`5xx` error envelope (`docs/api-v1.md` §1.1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiErrorEnvelope {
    pub error: ApiErrorDetail,
}

/// Error payload inside `ApiErrorEnvelope`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiErrorDetail {
    pub code: ApiErrorCode,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
}

/// Credentials sent to `POST /v1/auth/login` (`docs/api-v1.md` §2.1).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoginRequest {
    pub email: String,
    pub password: String,
}

impl fmt::Debug for LoginRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LoginRequest")
            .field("email", &self.email)
            .field("password", &"[REDACTED]")
            .finish()
    }
}

/// Rotating refresh token payload sent to `POST /v1/auth/refresh`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RefreshRequest {
    pub refresh_token: String,
}

impl fmt::Debug for RefreshRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RefreshRequest")
            .field("refresh_token", &"[REDACTED]")
            .finish()
    }
}

/// Token pair returned by `POST /v1/auth/login` and `POST /v1/auth/refresh`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthTokensResponse {
    pub access_token: String,
    pub refresh_token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_id: Option<Uuid>,
}

impl fmt::Debug for AuthTokensResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AuthTokensResponse")
            .field("access_token", &"[REDACTED]")
            .field("refresh_token", &"[REDACTED]")
            .field("expires_at", &self.expires_at)
            .field("workspace_id", &self.workspace_id)
            .finish()
    }
}

/// Active workspace context returned by `GET /v1/workspaces/current` and snapshots.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceCurrentDto {
    pub workspace_id: Uuid,
    pub name: String,
    pub time_zone: String,
    pub default_currency: String,
    pub role: WorkspaceRole,
    pub permissions: WorkspacePermissions,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
}

/// Warehouse location wire DTO aligned with `locations` / `locations_view`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocationDto {
    pub id: Uuid,
    pub workspace_id: Uuid,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<Uuid>,
    pub name: String,
    pub code: String,
    pub location_type: LocationType,
    pub location_role: LocationRole,
    pub qr_token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rfid_epc: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub map_x: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub map_y: Option<f64>,
    pub status: EntityStatus,
    pub version: i64,
    pub updated_at: String,
}

/// Supplier wire DTO aligned with `suppliers` / `suppliers_view`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SupplierDto {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phone_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phone: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avg_lead_time_days: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    pub status: EntityStatus,
    pub version: i64,
    pub updated_at: String,
}

/// Catalog item wire DTO aligned with `items` / `items_view` (including optional decimal money strings).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemDto {
    pub id: Uuid,
    pub workspace_id: Uuid,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sku: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub barcode: Option<String>,
    pub qr_token: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub photo_media_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template_item_code: Option<String>,
    pub item_kind: ItemKind,
    pub category: String,
    #[serde(default = "default_empty_object")]
    pub custom_attributes: serde_json::Value,
    pub base_unit: CountingUnit,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pack_size_note: Option<String>,
    #[serde(flatten)]
    pub thresholds: StockThresholds,
    #[serde(default)]
    pub safety_stock_days: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ordering_cost: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub holding_cost_annual: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preferred_supplier_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_location_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset_status: Option<AssetStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maintenance_notes: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_maintenance_date: Option<NaiveDate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_unit_cost: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_sale_price: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub currency: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    pub status: EntityStatus,
    pub version: i64,
    pub updated_at: String,
}

fn default_empty_object() -> serde_json::Value {
    serde_json::Value::Object(serde_json::Map::new())
}

/// Multi-UOM conversion wire DTO aligned with `item_uoms` / `item_uoms_view`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemUomDto {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub item_id: Uuid,
    pub uom_code: String,
    pub uom_label: String,
    pub factor_to_base: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub barcode: Option<String>,
    pub usage_role: UomUsageRole,
    pub version: i64,
    pub updated_at: String,
}

/// Stock balance wire DTO aligned with `stock_balances` / `stock_balances_view`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StockBalanceDto {
    pub workspace_id: Uuid,
    pub item_id: Uuid,
    pub location_id: Uuid,
    pub qty_on_hand: u32,
    pub updated_at: String,
}

/// Expirable batch wire DTO aligned with `batches` / `batches_view`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchDto {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub item_id: Uuid,
    pub location_id: Uuid,
    pub batch_code: String,
    pub expires_at: NaiveDate,
    pub qty_remaining: u32,
    pub status: BatchStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quarantine_reason: Option<String>,
    pub version: i64,
    pub updated_at: String,
}

/// RFID tag wire DTO aligned with `rfid_tags` / `rfid_tags_view`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RfidTagDto {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub epc: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tid: Option<String>,
    pub tag_type: RfidTagType,
    pub target_type: RfidTargetType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_uom_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location_id: Option<Uuid>,
    pub status: RfidTagStatus,
    pub assigned_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_seen_at: Option<String>,
    pub version: i64,
    pub updated_at: String,
}

/// Immutable Kardex movement wire DTO aligned with `inventory_movements` / `movements_view`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MovementDto {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub item_id: Uuid,
    pub location_id: Uuid,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_location_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rfid_tag_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restock_order_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cycle_count_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scan_session_id: Option<Uuid>,
    pub movement_kind: MovementKind,
    pub capture_method: CaptureMethod,
    pub qty_delta: i32,
    pub qty_before: u32,
    pub qty_after: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit_cost: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit_sale_price: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub currency: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actor_user_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub integration_token_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation_id: Option<Uuid>,
    pub occurred_at: String,
    pub created_at: String,
}

/// Restock order lifecycle status (`docs/database-schema.md` §2.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RestockOrderStatusDto {
    Draft,
    Sent,
    Receiving,
    Received,
    Cancelled,
}

/// Restock order wire DTO aligned with `restock_orders` / `restock_orders_view`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RestockOrderDto {
    pub id: Uuid,
    pub workspace_id: Uuid,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supplier_id: Option<Uuid>,
    pub status: RestockOrderStatusDto,
    pub blind_receiving: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ordered_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub received_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_by_user_id: Option<Uuid>,
    pub version: i64,
    pub updated_at: String,
}

/// Restock order line wire DTO aligned with `restock_order_items` / `restock_order_items_view`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RestockOrderItemDto {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub order_id: Uuid,
    pub item_id: Uuid,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destination_location_id: Option<Uuid>,
    pub requested_qty: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub counted_qty: Option<u32>,
    #[serde(default)]
    pub received_qty: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discrepancy_qty: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit_cost: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub currency: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<NaiveDate>,
}

/// ABC scope filter for cycle counts (`docs/database-schema.md` §2.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CycleCountAbcScopeDto {
    #[serde(rename = "all")]
    All,
    A,
    B,
    C,
}

/// Lifecycle state for cycle counts (`docs/database-schema.md` §2.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CycleCountStatusDto {
    InProgress,
    Completed,
    Cancelled,
}

/// Cycle count session wire DTO aligned with `cycle_counts` / `cycle_counts_view`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CycleCountDto {
    pub id: Uuid,
    pub workspace_id: Uuid,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location_id: Option<Uuid>,
    pub abc_scope: CycleCountAbcScopeDto,
    pub status: CycleCountStatusDto,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_by_user_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completed_at: Option<String>,
    pub version: i64,
    pub updated_at: String,
}

/// Warehouse incident wire DTO aligned with `incidents` / `incidents_view`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IncidentDto {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub incident_type: IncidentType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restock_order_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scan_session_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unknown_epc: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub photo_media_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    pub status: IncidentStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actor_user_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_by_user_id: Option<Uuid>,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_at: Option<String>,
}

/// Initial consistent `REPEATABLE READ` workspace snapshot (`GET /v1/sync/snapshot`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncSnapshotResponse {
    pub cursor: i64,
    pub snapshot_at: String,
    pub workspace: WorkspaceCurrentDto,
    #[serde(default)]
    pub locations: Vec<LocationDto>,
    #[serde(default)]
    pub suppliers: Vec<SupplierDto>,
    #[serde(default)]
    pub items: Vec<ItemDto>,
    #[serde(default)]
    pub item_uoms: Vec<ItemUomDto>,
    #[serde(default)]
    pub stock_balances: Vec<StockBalanceDto>,
    #[serde(default)]
    pub batches: Vec<BatchDto>,
    #[serde(default)]
    pub rfid_tags: Vec<RfidTagDto>,
    #[serde(default)]
    pub movements: Vec<MovementDto>,
    #[serde(default)]
    pub restock_orders: Vec<RestockOrderDto>,
    #[serde(default)]
    pub restock_order_items: Vec<RestockOrderItemDto>,
    #[serde(default)]
    pub cycle_counts: Vec<CycleCountDto>,
    #[serde(default)]
    pub incidents: Vec<IncidentDto>,
}

/// Incremental change operation type (`docs/database-schema.md` §2.7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncChangeKindDto {
    Upsert,
    Delete,
}

/// Sync change-log audience (`docs/database-schema.md` §2.7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncAudienceDto {
    Inventory,
    Members,
}

/// Single `sync_change_log` delta emitted by `GET /v1/sync/changes`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncChangeLogDto {
    pub seq: i64,
    #[serde(default = "default_inventory_audience")]
    pub audience: SyncAudienceDto,
    pub entity_type: String,
    pub entity_id: Uuid,
    pub change_kind: SyncChangeKindDto,
    #[serde(default)]
    pub payload: serde_json::Value,
    pub occurred_at: String,
}

fn default_inventory_audience() -> SyncAudienceDto {
    SyncAudienceDto::Inventory
}

/// Paginated delta response returned by `GET /v1/sync/changes?cursor=...`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncChangesResponse {
    pub cursor: i64,
    #[serde(default)]
    pub has_more: bool,
    #[serde(default)]
    pub requires_snapshot: bool,
    #[serde(default)]
    pub changes: Vec<SyncChangeLogDto>,
}

/// Single outbox operation sent in `POST /v1/sync/operations` (`docs/api-v1.md` §2.9).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncOperationEnvelope {
    pub operation_id: Uuid,
    pub action: String,
    pub occurred_at: String,
    pub payload: serde_json::Value,
}

/// Ordered batch pushed to `POST /v1/sync/operations`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncOperationsRequest {
    pub device_id: String,
    pub operations: Vec<SyncOperationEnvelope>,
}

/// Per-operation receipts returned by `POST /v1/sync/operations`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncOperationsResponse {
    pub results: Vec<SyncOperationReceipt>,
}

/// Presign request sent to `POST /v1/media/presign-upload` (`docs/api-v1.md` §2.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PresignUploadRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_id: Option<Uuid>,
    pub purpose: MediaPurpose,
    pub mime_type: String,
    pub byte_size: i64,
    pub sha256: String,
}

/// Presign upload response (`201 Created`) pointing directly to Garage S3.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PresignUploadResponse {
    pub media_id: Uuid,
    pub upload_url: String,
    pub expires_at: String,
    #[serde(default)]
    pub required_headers: BTreeMap<String, String>,
}

/// Confirmation payload returned by `POST /v1/media/{mediaId}/confirm`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfirmMediaResponse {
    pub media_id: Uuid,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirmed_at: Option<String>,
}

/// Presigned GET URL returned by `GET /v1/media/{mediaId}/presign-download`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PresignDownloadResponse {
    pub media_id: Uuid,
    pub download_url: String,
    pub expires_at: String,
}

/// Resolution choice for `ResolveEscalatedSyncConflict` (`docs/api-v1.md` §3).
///
/// Provisional wire adapter until `magatzem-api` exports `contracts/api-v1/`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConflictResolutionKind {
    Retry,
    Discard,
}

/// Online-only conflict reconciliation payload (`docs/api-v1.md` §3).
///
/// Provisional wire adapter until `magatzem-api` exports `contracts/api-v1/`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolveEscalatedConflictRequest {
    pub operation_id: Uuid,
    pub resolution: ConflictResolutionKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replacement_operation_id: Option<Uuid>,
}

/// Server acknowledgement for `ResolveEscalatedSyncConflict`.
///
/// Provisional wire adapter until `magatzem-api` exports `contracts/api-v1/`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolveEscalatedConflictResponse {
    pub operation_id: Uuid,
    pub resolution: ConflictResolutionKind,
    pub resolved_at: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use magatzem_core::PermissionGrant;

    #[test]
    fn auth_and_error_dtos_roundtrip_and_redact_secrets_in_debug() {
        let login = LoginRequest {
            email: "operario@magatzem.local".to_string(),
            password: "super-secret-password-123".to_string(),
        };
        let login_debug = format!("{login:?}");
        assert!(!login_debug.contains("super-secret-password-123"));
        assert!(login_debug.contains("[REDACTED]"));

        let refresh = RefreshRequest {
            refresh_token: "rt_secret_987654".to_string(),
        };
        assert!(!format!("{refresh:?}").contains("rt_secret_987654"));

        let tokens = AuthTokensResponse {
            access_token: "jwt_access_abc".to_string(),
            refresh_token: "jwt_refresh_xyz".to_string(),
            expires_at: Some("2026-12-18T03:00:00Z".to_string()),
            workspace_id: Some(Uuid::now_v7()),
        };
        let tokens_debug = format!("{tokens:?}");
        assert!(!tokens_debug.contains("jwt_access_abc"));
        assert!(!tokens_debug.contains("jwt_refresh_xyz"));

        let envelope_json = r#"{
            "error": {
                "code": "INSUFFICIENT_STOCK",
                "message": "Saldo insuficiente",
                "details": { "availableQty": 1, "requestedDelta": -3 },
                "requestId": "req_019b2a99"
            }
        }"#;
        let envelope: ApiErrorEnvelope = serde_json::from_str(envelope_json).unwrap();
        assert_eq!(envelope.error.code, ApiErrorCode::InsufficientStock);
        assert_eq!(envelope.error.request_id.as_deref(), Some("req_019b2a99"));
        let re_encoded = serde_json::to_string(&envelope).unwrap();
        assert_eq!(
            serde_json::from_str::<ApiErrorEnvelope>(&re_encoded).unwrap(),
            envelope
        );
    }

    #[test]
    fn snapshot_changes_operations_and_media_dtos_match_api_v1_camel_case() {
        let ws_id = Uuid::now_v7();
        let item_id = Uuid::now_v7();
        let loc_id = Uuid::now_v7();
        let op_id = Uuid::now_v7();
        let media_id = Uuid::now_v7();

        let snapshot = SyncSnapshotResponse {
            cursor: 42,
            snapshot_at: "2026-12-18T02:00:00Z".to_string(),
            workspace: WorkspaceCurrentDto {
                workspace_id: ws_id,
                name: "Almacen Central".to_string(),
                time_zone: "UTC".to_string(),
                default_currency: "USD".to_string(),
                role: WorkspaceRole::Member,
                permissions: WorkspacePermissions {
                    inventory_read: PermissionGrant::Granted,
                    inventory_use: PermissionGrant::Granted,
                    inventory_manage: PermissionGrant::None,
                    analytics_read: PermissionGrant::None,
                },
                updated_at: Some("2026-12-18T02:00:00Z".to_string()),
            },
            locations: vec![],
            suppliers: vec![],
            items: vec![ItemDto {
                id: item_id,
                workspace_id: ws_id,
                sku: Some("SKU-1".to_string()),
                barcode: Some("7500001".to_string()),
                qr_token: "qr-1".to_string(),
                name: "Caja Guantes".to_string(),
                photo_media_id: Some(media_id),
                template_item_code: None,
                item_kind: ItemKind::ExpirableConsumable,
                category: "EPP".to_string(),
                custom_attributes: serde_json::json!({"talla": "M"}),
                base_unit: CountingUnit::Box,
                pack_size_note: None,
                thresholds: StockThresholds::new(2, 10).unwrap(),
                safety_stock_days: 5,
                ordering_cost: Some("12.50".to_string()),
                holding_cost_annual: Some("1.25".to_string()),
                preferred_supplier_id: None,
                default_location_id: Some(loc_id),
                asset_status: None,
                maintenance_notes: None,
                next_maintenance_date: Some(NaiveDate::from_ymd_opt(2027, 6, 30).unwrap()),
                last_unit_cost: Some("8.00".to_string()),
                last_sale_price: Some("15.00".to_string()),
                currency: Some("USD".to_string()),
                notes: None,
                status: EntityStatus::Active,
                version: 1,
                updated_at: "2026-12-18T02:00:00Z".to_string(),
            }],
            item_uoms: vec![],
            stock_balances: vec![StockBalanceDto {
                workspace_id: ws_id,
                item_id,
                location_id: loc_id,
                qty_on_hand: 10,
                updated_at: "2026-12-18T02:00:00Z".to_string(),
            }],
            batches: vec![],
            rfid_tags: vec![],
            movements: vec![],
            restock_orders: vec![],
            restock_order_items: vec![],
            cycle_counts: vec![],
            incidents: vec![IncidentDto {
                id: Uuid::now_v7(),
                workspace_id: ws_id,
                incident_type: IncidentType::Damaged,
                item_id: Some(item_id),
                location_id: Some(loc_id),
                restock_order_id: None,
                batch_id: None,
                scan_session_id: None,
                unknown_epc: None,
                photo_media_id: Some(media_id),
                notes: Some("Caja dañada".to_string()),
                status: IncidentStatus::Open,
                actor_user_id: Some(Uuid::now_v7()),
                resolved_by_user_id: None,
                created_at: "2026-12-18T02:00:00Z".to_string(),
                resolved_at: None,
            }],
        };

        let json = serde_json::to_value(&snapshot).unwrap();
        assert_eq!(json["snapshotAt"], "2026-12-18T02:00:00Z");
        assert_eq!(json["items"][0]["lastUnitCost"], "8.00");
        assert_eq!(json["items"][0]["nextMaintenanceDate"], "2027-06-30");
        assert_eq!(json["items"][0]["minStock"], 2);
        assert_eq!(json["items"][0]["parLevel"], 10);

        let decoded: SyncSnapshotResponse = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(decoded, snapshot);

        let mut bad_item = json["items"][0].clone();
        bad_item["minStock"] = serde_json::json!(20);
        bad_item["parLevel"] = serde_json::json!(10);
        assert!(serde_json::from_value::<ItemDto>(bad_item).is_err());

        let ops_req = SyncOperationsRequest {
            device_id: "dev_win_01".to_string(),
            operations: vec![SyncOperationEnvelope {
                operation_id: op_id,
                action: "RecordMovement".to_string(),
                occurred_at: "2026-12-18T02:01:00Z".to_string(),
                payload: serde_json::json!({
                    "itemId": item_id,
                    "locationId": loc_id,
                    "movementKind": "usage_out",
                    "captureMethod": "qr",
                    "qtyDelta": -1
                }),
            }],
        };
        let ops_val = serde_json::to_value(&ops_req).unwrap();
        assert_eq!(ops_val["deviceId"], "dev_win_01");
        assert_eq!(ops_val["operations"][0]["operationId"], op_id.to_string());

        let presign_json = r#"{
            "mediaId": "019b2b00-1111-7000-8000-000000000001",
            "uploadUrl": "https://garage.example.com/bucket/key?X-Amz-Algorithm=AWS4-HMAC-SHA256",
            "expiresAt": "2026-12-18T02:15:00Z",
            "requiredHeaders": { "Content-Type": "image/webp" }
        }"#;
        let presign: PresignUploadResponse = serde_json::from_str(presign_json).unwrap();
        assert_eq!(
            presign.required_headers.get("Content-Type").map(String::as_str),
            Some("image/webp")
        );

        let changes_json = r#"{
            "cursor": 1482,
            "hasMore": true,
            "requiresSnapshot": false,
            "changes": [{
                "seq": 1482,
                "audience": "inventory",
                "entityType": "stock_balance",
                "entityId": "019b2a10-0000-7000-8000-000000000005",
                "changeKind": "upsert",
                "payload": { "qtyOnHand": 9 },
                "occurredAt": "2026-12-18T02:05:00Z"
            }]
        }"#;
        let changes: SyncChangesResponse = serde_json::from_str(changes_json).unwrap();
        assert!(changes.has_more);
        assert!(!changes.requires_snapshot);
        assert_eq!(changes.changes[0].audience, SyncAudienceDto::Inventory);
        assert_eq!(changes.changes[0].change_kind, SyncChangeKindDto::Upsert);
    }
}
