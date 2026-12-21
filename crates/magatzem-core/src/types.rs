use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Maximum base quantity matching PostgreSQL `integer` (`int4`, `docs/database-schema.md` §1.3).
pub const MAX_BASE_QTY: u32 = i32::MAX as u32;

/// Standard error codes defined by the `magatzem-api` v1 contract (`docs/api-v1.md`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ApiErrorCode {
    ValidationError,
    Unauthorized,
    ForbiddenPermission,
    NotFound,
    VersionConflict,
    InsufficientStock,
    ExpiredBatchBlocked,
    QuarantinedBatchBlocked,
    BatchRequiredForPositiveAdjustment,
    DuplicateEpc,
    UnknownRfidTag,
    MediaNotConfirmed,
    InternalError,
}

impl ApiErrorCode {
    /// Returns the `SCREAMING_SNAKE_CASE` wire code matching `docs/api-v1.md`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ValidationError => "VALIDATION_ERROR",
            Self::Unauthorized => "UNAUTHORIZED",
            Self::ForbiddenPermission => "FORBIDDEN_PERMISSION",
            Self::NotFound => "NOT_FOUND",
            Self::VersionConflict => "VERSION_CONFLICT",
            Self::InsufficientStock => "INSUFFICIENT_STOCK",
            Self::ExpiredBatchBlocked => "EXPIRED_BATCH_BLOCKED",
            Self::QuarantinedBatchBlocked => "QUARANTINED_BATCH_BLOCKED",
            Self::BatchRequiredForPositiveAdjustment => "BATCH_REQUIRED_FOR_POSITIVE_ADJUSTMENT",
            Self::DuplicateEpc => "DUPLICATE_EPC",
            Self::UnknownRfidTag => "UNKNOWN_RFID_TAG",
            Self::MediaNotConfirmed => "MEDIA_NOT_CONFIRMED",
            Self::InternalError => "INTERNAL_ERROR",
        }
    }
}

/// Client `sync_outbox.status` values shared by `magatzem-storage` and `magatzem-sync` (`docs/database-schema.md` §4.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutboxStatus {
    Pending,
    Sending,
    Conflict,
    Rejected,
}

/// Operational nature of a catalog item driving adaptive UI and FEFO rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemKind {
    Consumable,
    ExpirableConsumable,
    ReusableAsset,
}

/// Practical counting or base unit configured on an item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CountingUnit {
    Unit,
    Box,
    Pack,
    Bottle,
    Roll,
    Set,
    Kit,
    Tray,
}

/// Spatial hierarchy level within a warehouse.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LocationType {
    Warehouse,
    Zone,
    Aisle,
    Rack,
    Level,
    Position,
    Bin,
}

/// Operational role of a warehouse location.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LocationRole {
    PickFace,
    Reserve,
    Dock,
    Quarantine,
    Transit,
}

/// Operational lifecycle state for `reusable_asset` items.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssetStatus {
    Operational,
    Maintenance,
    Damaged,
    Retired,
    InSterilization,
}

/// Lifecycle state for an `expirable_consumable` batch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BatchStatus {
    Active,
    Quarantined,
    Depleted,
}

/// Immutable Kardex movement classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MovementKind {
    PurchaseIn,
    UsageOut,
    SaleOut,
    TransferOut,
    TransferIn,
    CycleCountAdjustment,
    WasteExpired,
    WasteDamaged,
    Shrinkage,
    ReturnIn,
    AssetStatusChange,
}

/// Capture channel recorded on Kardex movements and scan sessions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptureMethod {
    Manual,
    Barcode,
    Qr,
    RfidUhf,
    RfidNfc,
    ExternalApi,
}

/// Operational role for a Multi-UOM conversion factor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UomUsageRole {
    Purchase,
    Storage,
    Dispatch,
}

/// Physical RFID tag radio family.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RfidTagType {
    Uhf,
    Nfc,
}

/// Domain entity bound to a physical RFID tag (N:1 vs catalog SKU).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RfidTargetType {
    ItemUnit,
    ItemUomPack,
    Batch,
    ReusableAsset,
    Location,
}

/// Lifecycle state of an RFID tag assignment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RfidTagStatus {
    Active,
    Dispatched,
    Detached,
    Damaged,
    Lost,
}

/// Workspace membership role.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceRole {
    Owner,
    Member,
    Integration,
}

/// Permission grant state matching `docs/database-schema.md` (`'none' | 'granted'`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PermissionGrant {
    #[default]
    None,
    Granted,
}

impl PermissionGrant {
    /// Returns `true` when the permission is explicitly granted.
    #[must_use]
    pub const fn is_granted(self) -> bool {
        matches!(self, Self::Granted)
    }
}

/// Granular permissions synced for the active workspace member.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct WorkspacePermissions {
    pub inventory_read: PermissionGrant,
    pub inventory_use: PermissionGrant,
    pub inventory_manage: PermissionGrant,
    pub analytics_read: PermissionGrant,
}

impl WorkspacePermissions {
    /// Returns full permissions granted to a workspace owner.
    #[must_use]
    pub const fn owner_all() -> Self {
        Self {
            inventory_read: PermissionGrant::Granted,
            inventory_use: PermissionGrant::Granted,
            inventory_manage: PermissionGrant::Granted,
            analytics_read: PermissionGrant::Granted,
        }
    }

    /// Returns no permissions (default starting state for a new member).
    #[must_use]
    pub const fn none() -> Self {
        Self {
            inventory_read: PermissionGrant::None,
            inventory_use: PermissionGrant::None,
            inventory_manage: PermissionGrant::None,
            analytics_read: PermissionGrant::None,
        }
    }

    /// Returns `true` if `inventory_read` is granted.
    #[must_use]
    pub const fn can_read(self) -> bool {
        self.inventory_read.is_granted()
    }

    /// Returns `true` if `inventory_use` is granted.
    #[must_use]
    pub const fn can_use(self) -> bool {
        self.inventory_use.is_granted()
    }

    /// Returns `true` if `inventory_manage` is granted.
    #[must_use]
    pub const fn can_manage(self) -> bool {
        self.inventory_manage.is_granted()
    }

    /// Returns `true` if `analytics_read` is granted.
    #[must_use]
    pub const fn can_read_analytics(self) -> bool {
        self.analytics_read.is_granted()
    }
}

/// Pure domain validation errors.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum DomainError {
    #[error("quantity {value} exceeds PostgreSQL integer max ({MAX_BASE_QTY})")]
    QuantityExceedsInt32Max { value: u32 },
    #[error("par_level ({par_level}) must be >= min_stock ({min_stock})")]
    InvalidThresholds { min_stock: u32, par_level: u32 },
    #[error("reusable_asset requires an explicit asset_status")]
    MissingAssetStatusForReusableAsset,
    #[error("asset fields are only valid for reusable_asset, got {item_kind:?}")]
    InvalidAssetFieldsForKind { item_kind: ItemKind },
    #[error("workspace owner must have all four permissions granted")]
    OwnerMustHaveAllPermissions,
}

/// Adaptive asset-specific fields validated against `item_kind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AssetFieldsInput {
    pub asset_status: Option<AssetStatus>,
    pub has_maintenance_notes: bool,
    pub has_next_maintenance_date: bool,
}

/// Validates adaptive asset fields according to `item_kind` (`docs/database-schema.md`).
pub fn validate_asset_fields(
    item_kind: ItemKind,
    fields: AssetFieldsInput,
) -> Result<(), DomainError> {
    match item_kind {
        ItemKind::ReusableAsset => {
            if fields.asset_status.is_none() {
                return Err(DomainError::MissingAssetStatusForReusableAsset);
            }
            Ok(())
        }
        ItemKind::Consumable | ItemKind::ExpirableConsumable => {
            if fields.asset_status.is_some()
                || fields.has_maintenance_notes
                || fields.has_next_maintenance_date
            {
                return Err(DomainError::InvalidAssetFieldsForKind { item_kind });
            }
            Ok(())
        }
    }
}

/// Enforces `ck_mag_members_owner_all` (`docs/database-schema.md`).
pub fn validate_owner_permissions(
    role: WorkspaceRole,
    permissions: WorkspacePermissions,
) -> Result<(), DomainError> {
    if role == WorkspaceRole::Owner && permissions != WorkspacePermissions::owner_all() {
        return Err(DomainError::OwnerMustHaveAllPermissions);
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawStockThresholds {
    min_stock: u32,
    par_level: u32,
}

/// Validated replenishment thresholds enforcing `0 <= min_stock <= par_level <= MAX_BASE_QTY`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "RawStockThresholds", rename_all = "camelCase")]
pub struct StockThresholds {
    min_stock: u32,
    par_level: u32,
}

impl TryFrom<RawStockThresholds> for StockThresholds {
    type Error = DomainError;

    fn try_from(raw: RawStockThresholds) -> Result<Self, Self::Error> {
        Self::new(raw.min_stock, raw.par_level)
    }
}

impl StockThresholds {
    /// Constructs thresholds after verifying `par_level >= min_stock` and `<= MAX_BASE_QTY`.
    pub fn new(min_stock: u32, par_level: u32) -> Result<Self, DomainError> {
        if min_stock > MAX_BASE_QTY {
            return Err(DomainError::QuantityExceedsInt32Max { value: min_stock });
        }
        if par_level > MAX_BASE_QTY {
            return Err(DomainError::QuantityExceedsInt32Max { value: par_level });
        }
        if par_level < min_stock {
            return Err(DomainError::InvalidThresholds {
                min_stock,
                par_level,
            });
        }
        Ok(Self {
            min_stock,
            par_level,
        })
    }

    /// Returns the minimum stock threshold.
    #[must_use]
    pub const fn min_stock(self) -> u32 {
        self.min_stock
    }

    /// Returns the target par-level threshold.
    #[must_use]
    pub const fn par_level(self) -> u32 {
        self.par_level
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn domain_enums_serialize_as_expected_snake_case() {
        assert_eq!(
            serde_json::to_string(&ItemKind::ExpirableConsumable).unwrap(),
            "\"expirable_consumable\""
        );
        assert_eq!(
            serde_json::to_string(&CaptureMethod::RfidUhf).unwrap(),
            "\"rfid_uhf\""
        );
        assert_eq!(
            serde_json::to_string(&MovementKind::CycleCountAdjustment).unwrap(),
            "\"cycle_count_adjustment\""
        );
        assert_eq!(
            serde_json::to_string(&ApiErrorCode::BatchRequiredForPositiveAdjustment).unwrap(),
            "\"BATCH_REQUIRED_FOR_POSITIVE_ADJUSTMENT\""
        );
        for code in [
            ApiErrorCode::ValidationError,
            ApiErrorCode::Unauthorized,
            ApiErrorCode::ForbiddenPermission,
            ApiErrorCode::NotFound,
            ApiErrorCode::VersionConflict,
            ApiErrorCode::InsufficientStock,
            ApiErrorCode::ExpiredBatchBlocked,
            ApiErrorCode::QuarantinedBatchBlocked,
            ApiErrorCode::BatchRequiredForPositiveAdjustment,
            ApiErrorCode::DuplicateEpc,
            ApiErrorCode::UnknownRfidTag,
            ApiErrorCode::MediaNotConfirmed,
            ApiErrorCode::InternalError,
        ] {
            assert_eq!(serde_json::to_string(&code).unwrap(), format!("\"{}\"", code.as_str()));
            let decoded: ApiErrorCode =
                serde_json::from_str(&format!("\"{}\"", code.as_str())).unwrap();
            assert_eq!(decoded, code);
        }
        assert_eq!(
            serde_json::to_string(&WorkspaceRole::Integration).unwrap(),
            "\"integration\""
        );
        assert_eq!(
            serde_json::from_str::<WorkspaceRole>("\"integration\"").unwrap(),
            WorkspaceRole::Integration
        );
        assert_eq!(
            serde_json::to_string(&OutboxStatus::Pending).unwrap(),
            "\"pending\""
        );
        assert_eq!(
            serde_json::to_string(&LocationType::Level).unwrap(),
            "\"level\""
        );
        assert_eq!(
            serde_json::from_str::<LocationType>("\"position\"").unwrap(),
            LocationType::Position
        );
        assert_eq!(
            serde_json::to_string(&OutboxStatus::Rejected).unwrap(),
            "\"rejected\""
        );
    }

    #[test]
    fn workspace_permissions_and_owner_rule() {
        let perms = WorkspacePermissions::owner_all();
        let json = serde_json::to_string(&perms).unwrap();
        assert_eq!(
            json,
            r#"{"inventoryRead":"granted","inventoryUse":"granted","inventoryManage":"granted","analyticsRead":"granted"}"#
        );
        let decoded: WorkspacePermissions = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, perms);
        assert!(decoded.can_read());
        assert!(decoded.can_use());
        assert!(decoded.can_manage());
        assert!(decoded.can_read_analytics());

        assert_eq!(validate_owner_permissions(WorkspaceRole::Owner, perms), Ok(()));
        let partial = WorkspacePermissions {
            inventory_read: PermissionGrant::Granted,
            ..WorkspacePermissions::none()
        };
        assert_eq!(
            validate_owner_permissions(WorkspaceRole::Owner, partial),
            Err(DomainError::OwnerMustHaveAllPermissions)
        );
        assert_eq!(
            validate_owner_permissions(WorkspaceRole::Member, partial),
            Ok(())
        );
        assert_eq!(
            validate_owner_permissions(WorkspaceRole::Integration, partial),
            Ok(())
        );

        let none = WorkspacePermissions::none();
        assert_eq!(none, WorkspacePermissions::default());
        assert!(!none.can_read());

        let invalid = r#"{"inventoryRead":true,"inventoryUse":"none","inventoryManage":"none","analyticsRead":"none"}"#;
        assert!(serde_json::from_str::<WorkspacePermissions>(invalid).is_err());
    }

    #[test]
    fn stock_thresholds_enforce_invariants_and_int32_bound() {
        let ok = StockThresholds::new(5, 10).unwrap();
        assert_eq!(ok.min_stock(), 5);
        assert_eq!(ok.par_level(), 10);
        let json = serde_json::to_string(&ok).unwrap();
        assert_eq!(json, r#"{"minStock":5,"parLevel":10}"#);

        let decoded: StockThresholds = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, ok);

        let equal = StockThresholds::new(5, 5).unwrap();
        assert_eq!(equal.min_stock(), 5);
        assert_eq!(equal.par_level(), 5);

        assert_eq!(
            StockThresholds::new(10, 5).unwrap_err(),
            DomainError::InvalidThresholds {
                min_stock: 10,
                par_level: 5,
            }
        );
        assert_eq!(
            StockThresholds::new(0, MAX_BASE_QTY + 1).unwrap_err(),
            DomainError::QuantityExceedsInt32Max {
                value: MAX_BASE_QTY + 1,
            }
        );

        assert!(serde_json::from_str::<StockThresholds>(r#"{"minStock":10,"parLevel":5}"#).is_err());
        assert!(
            serde_json::from_str::<StockThresholds>(
                &format!(r#"{{"minStock":0,"parLevel":{}}}"#, MAX_BASE_QTY + 1)
            )
            .is_err()
        );
    }

    #[test]
    fn validates_asset_fields_by_item_kind() {
        assert_eq!(
            validate_asset_fields(
                ItemKind::ReusableAsset,
                AssetFieldsInput {
                    asset_status: Some(AssetStatus::Operational),
                    has_maintenance_notes: true,
                    has_next_maintenance_date: true,
                },
            ),
            Ok(())
        );
        assert_eq!(
            validate_asset_fields(ItemKind::ReusableAsset, AssetFieldsInput::default()),
            Err(DomainError::MissingAssetStatusForReusableAsset)
        );
        assert_eq!(
            validate_asset_fields(ItemKind::Consumable, AssetFieldsInput::default()),
            Ok(())
        );
        assert_eq!(
            validate_asset_fields(
                ItemKind::Consumable,
                AssetFieldsInput {
                    asset_status: Some(AssetStatus::Operational),
                    ..AssetFieldsInput::default()
                },
            ),
            Err(DomainError::InvalidAssetFieldsForKind {
                item_kind: ItemKind::Consumable,
            })
        );
        assert_eq!(
            validate_asset_fields(
                ItemKind::ExpirableConsumable,
                AssetFieldsInput {
                    has_maintenance_notes: true,
                    ..AssetFieldsInput::default()
                },
            ),
            Err(DomainError::InvalidAssetFieldsForKind {
                item_kind: ItemKind::ExpirableConsumable,
            })
        );
    }
}
