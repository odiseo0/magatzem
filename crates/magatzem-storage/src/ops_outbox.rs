use std::collections::{HashMap, HashSet};

/// Serde adapter for tri-state JSON patch fields (`None` = omit, `Some(None)` = `null`, `Some(Some(v))` = `v`).
pub mod double_option {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<T, S>(val: &Option<Option<T>>, serializer: S) -> Result<S::Ok, S::Error>
    where
        T: Serialize,
        S: Serializer,
    {
        match val {
            Some(inner) => inner.serialize(serializer),
            None => serializer.serialize_none(),
        }
    }

    pub fn deserialize<'de, T, D>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
    where
        T: Deserialize<'de>,
        D: Deserializer<'de>,
    {
        Option::<T>::deserialize(deserializer).map(Some)
    }
}

use chrono::NaiveDate;
use magatzem_core::{
    AssetFieldsInput, AssetStatus, BatchStatus, CaptureMethod, CountingUnit, ItemKind,
    LocationRole, LocationType, MAX_BASE_QTY, OutboxStatus, RfidTagStatus, RfidTagType,
    RfidTargetType, StockThresholds, UomUsageRole, evaluate_cycle_count_line,
    normalize_decimal_money, validate_asset_fields,
};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::db::{
    Storage, check_bound_workspace_in_tx, enum_from_sql, enum_to_sql, load_workspace_permissions,
    now_rfc3339_utc, parse_uuid,
};
use crate::error::{StorageError, StorageResult};
use crate::media_queue::MediaUploadStatus;
use crate::outbox::{
    MAX_OUTBOX_DEPENDS_ON, read_folded_balance_parts, validate_depends_on,
};
use crate::projector::{
    BatchProjection, CategoryProjection, CycleCountAbcScope, EntityStatus, IncidentProjection,
    IncidentStatus, IncidentType, ItemProjection, ItemUomProjection, LocationProjection,
    RestockOrderItemProjection, RestockOrderProjection, RestockOrderStatus, RfidTagProjection,
    SupplierProjection,
};

/// Sector starter template profile matching `StarterTemplateProfile` in `contracts/api-v1/schemas.json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StarterTemplateProfile {
    General,
    HardwareStore,
    Grocery,
    Pharmacy,
    SpareParts,
}

impl StarterTemplateProfile {
    /// Spanish display label for starter template selection in desktop UI.
    #[must_use]
    pub const fn label_es(self) -> &'static str {
        match self {
            Self::General => "Almacén general",
            Self::HardwareStore => "Ferretería y herramientas",
            Self::Grocery => "Abarrotes y alimentación",
            Self::Pharmacy => "Farmacia y laboratorio",
            Self::SpareParts => "Repuestos y mantenimiento",
        }
    }
}

/// Multi-UOM write payload nested inside `CreateItem` / `UpdateItem` (`ItemUOMWriteInput`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemUomWritePayload {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<Uuid>,
    pub uom_code: String,
    pub uom_label: String,
    pub factor_to_base: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub barcode: Option<String>,
    pub usage_role: UomUsageRole,
}

/// Wire payload for `CreateCategory` (`SyncCreateCategoryPayload`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateCategoryPayload {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<Uuid>,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<EntityStatus>,
}

/// Wire payload for `UpdateCategory` (`SyncUpdateCategoryPayload`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCategoryPayload {
    pub category_id: Uuid,
    pub expected_version: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<EntityStatus>,
}

/// Wire payload for `CreateLocation` (`SyncCreateLocationPayload`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateLocationPayload {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<Uuid>,
    pub name: String,
    pub code: String,
    pub location_type: LocationType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location_role: Option<LocationRole>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qr_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rfid_epc: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub map_x: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub map_y: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<EntityStatus>,
}

/// Wire payload for `UpdateLocation` (`SyncUpdateLocationPayload`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateLocationPayload {
    pub location_id: Uuid,
    pub expected_version: i64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "double_option"
    )]
    pub parent_id: Option<Option<Uuid>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location_type: Option<LocationType>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location_role: Option<LocationRole>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qr_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rfid_epc: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub map_x: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub map_y: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<EntityStatus>,
}

/// Wire payload for `CreateSupplier` (`SyncCreateSupplierPayload`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateSupplierPayload {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<Uuid>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<EntityStatus>,
}

/// Wire payload for `UpdateSupplier` (`SyncUpdateSupplierPayload`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateSupplierPayload {
    pub supplier_id: Uuid,
    pub expected_version: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<EntityStatus>,
}

/// Wire payload for `CreateItem` (`SyncCreateItemPayload`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateItemPayload {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sku: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub barcode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qr_token: Option<String>,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub photo_media_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template_item_code: Option<String>,
    pub item_kind: ItemKind,
    pub category: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_attributes: Option<serde_json::Value>,
    pub base_unit: CountingUnit,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pack_size_note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_stock: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub par_level: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub safety_stock_days: Option<u32>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<EntityStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uoms: Option<Vec<ItemUomWritePayload>>,
}

/// Wire payload for `UpdateItem` (`SyncUpdateItemPayload`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateItemPayload {
    pub item_id: Uuid,
    pub expected_version: i64,
    #[serde(default, skip_serializing_if = "Option::is_none", with = "double_option")]
    pub sku: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none", with = "double_option")]
    pub barcode: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qr_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none", with = "double_option")]
    pub photo_media_id: Option<Option<Uuid>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_kind: Option<ItemKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_unit: Option<CountingUnit>,
    #[serde(default, skip_serializing_if = "Option::is_none", with = "double_option")]
    pub pack_size_note: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_stock: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub par_level: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub safety_stock_days: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none", with = "double_option")]
    pub ordering_cost: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none", with = "double_option")]
    pub holding_cost_annual: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none", with = "double_option")]
    pub preferred_supplier_id: Option<Option<Uuid>>,
    #[serde(default, skip_serializing_if = "Option::is_none", with = "double_option")]
    pub default_location_id: Option<Option<Uuid>>,
    #[serde(default, skip_serializing_if = "Option::is_none", with = "double_option")]
    pub asset_status: Option<Option<AssetStatus>>,
    #[serde(default, skip_serializing_if = "Option::is_none", with = "double_option")]
    pub maintenance_notes: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none", with = "double_option")]
    pub next_maintenance_date: Option<Option<NaiveDate>>,
    #[serde(default, skip_serializing_if = "Option::is_none", with = "double_option")]
    pub last_unit_cost: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none", with = "double_option")]
    pub last_sale_price: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none", with = "double_option")]
    pub currency: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none", with = "double_option")]
    pub notes: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<EntityStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uoms: Option<Vec<ItemUomWritePayload>>,
}

/// Wire payload for `UpsertItemUom` (`SyncUpsertItemUomPayload`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpsertItemUomPayload {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<Uuid>,
    pub item_id: Uuid,
    pub uom_code: String,
    pub uom_label: String,
    pub factor_to_base: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub barcode: Option<String>,
    pub usage_role: UomUsageRole,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_version: Option<i64>,
}

/// Wire payload for `ApplyStarterTemplate` (`SyncApplyStarterTemplatePayload`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyStarterTemplatePayload {
    pub profile: StarterTemplateProfile,
}

/// Wire payload for `QuarantineBatch` (`SyncQuarantineBatchPayload`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuarantineBatchPayload {
    pub batch_id: Uuid,
    pub expected_version: i64,
    pub quarantine_reason: String,
}

/// Wire payload for `ReleaseBatch` (`SyncReleaseBatchPayload`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseBatchPayload {
    pub batch_id: Uuid,
    pub expected_version: i64,
}

/// Wire payload for `RegisterRfidTag` (`SyncRegisterRfidTagPayload`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegisterRfidTagPayload {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<Uuid>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<RfidTagStatus>,
}

/// Wire payload for `UpdateRfidTag` (`SyncUpdateRfidTagPayload`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateRfidTagPayload {
    pub tag_id: Uuid,
    pub expected_version: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub epc: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag_type: Option<RfidTagType>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_type: Option<RfidTargetType>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_uom_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<RfidTagStatus>,
}

/// Optimistic batch status transition stored in `local_intents` (`intent_kind = "batch_status_change"`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchStatusIntent {
    pub workspace_id: Uuid,
    pub batch_id: Uuid,
    pub item_id: Uuid,
    pub location_id: Uuid,
    pub status: BatchStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quarantine_reason: Option<String>,
    pub expected_version: i64,
}

/// Optimistic catalog item payload stored inside `EntityUpsertIntent::Item`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemIntentRecord {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub sku: Option<String>,
    pub barcode: Option<String>,
    pub qr_token: String,
    pub name: String,
    pub photo_media_id: Option<Uuid>,
    pub template_item_code: Option<String>,
    pub item_kind: ItemKind,
    pub category: String,
    pub custom_attributes_json: String,
    pub base_unit: CountingUnit,
    pub pack_size_note: Option<String>,
    pub min_stock: u32,
    pub par_level: u32,
    pub safety_stock_days: u32,
    pub ordering_cost: Option<String>,
    pub holding_cost_annual: Option<String>,
    pub preferred_supplier_id: Option<Uuid>,
    pub default_location_id: Option<Uuid>,
    pub asset_status: Option<AssetStatus>,
    pub maintenance_notes: Option<String>,
    pub next_maintenance_date: Option<NaiveDate>,
    pub last_unit_cost: Option<String>,
    pub last_sale_price: Option<String>,
    pub currency: Option<String>,
    pub notes: Option<String>,
    pub status: EntityStatus,
    pub version: i64,
    pub updated_at: String,
    pub uoms: Vec<ItemUomIntentRecord>,
    #[serde(default)]
    pub uoms_replaced: bool,
}

/// Optimistic catalog/location/supplier/UOM/RFID projection stored in `local_intents`
/// (`intent_kind = "entity_upsert"`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "entityKind", rename_all = "snake_case")]
pub enum EntityUpsertIntent {
    Category {
        id: Uuid,
        workspace_id: Uuid,
        name: String,
        status: EntityStatus,
        version: i64,
        created_at: String,
        updated_at: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        renamed_from: Option<String>,
    },
    Location {
        id: Uuid,
        workspace_id: Uuid,
        parent_id: Option<Uuid>,
        name: String,
        code: String,
        location_type: LocationType,
        location_role: LocationRole,
        qr_token: String,
        rfid_epc: Option<String>,
        map_x: Option<f64>,
        map_y: Option<f64>,
        status: EntityStatus,
        version: i64,
        updated_at: String,
    },
    Supplier {
        id: Uuid,
        workspace_id: Uuid,
        name: String,
        phone_code: Option<String>,
        phone: Option<String>,
        email: Option<String>,
        avg_lead_time_days: Option<i32>,
        notes: Option<String>,
        status: EntityStatus,
        version: i64,
        updated_at: String,
    },
    Item {
        item: Box<ItemIntentRecord>,
    },
    ItemUom {
        uom: ItemUomIntentRecord,
    },
    RfidTag {
        id: Uuid,
        workspace_id: Uuid,
        epc: String,
        tid: Option<String>,
        tag_type: RfidTagType,
        target_type: RfidTargetType,
        item_id: Option<Uuid>,
        item_uom_id: Option<Uuid>,
        batch_id: Option<Uuid>,
        location_id: Option<Uuid>,
        status: RfidTagStatus,
        assigned_at: String,
        last_seen_at: Option<String>,
        version: i64,
        updated_at: String,
    },
}

/// Serializable representation of an offline UOM record inside `EntityUpsertIntent`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemUomIntentRecord {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub item_id: Uuid,
    pub uom_code: String,
    pub uom_label: String,
    pub factor_to_base: u32,
    pub barcode: Option<String>,
    pub usage_role: UomUsageRole,
    pub version: i64,
    pub updated_at: String,
}

impl From<&ItemUomIntentRecord> for ItemUomProjection {
    fn from(v: &ItemUomIntentRecord) -> Self {
        Self {
            id: v.id,
            workspace_id: v.workspace_id,
            item_id: v.item_id,
            uom_code: v.uom_code.clone(),
            uom_label: v.uom_label.clone(),
            factor_to_base: v.factor_to_base,
            barcode: v.barcode.clone(),
            usage_role: v.usage_role,
            version: v.version,
            updated_at: v.updated_at.clone(),
        }
    }
}

/// Result returned when an entity-level offline mutation is atomically enqueued.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnqueuedEntityOperation {
    pub operation_id: Uuid,
    pub entity_id: Uuid,
    pub updated_at: String,
}

/// Input to create an offline location (`CreateLocation`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnqueueCreateLocationInput {
    pub workspace_id: Uuid,
    pub id: Option<Uuid>,
    pub parent_id: Option<Uuid>,
    pub name: String,
    pub code: String,
    pub location_type: LocationType,
    pub location_role: Option<LocationRole>,
    pub qr_token: Option<String>,
    pub rfid_epc: Option<String>,
    pub map_x: Option<String>,
    pub map_y: Option<String>,
}

/// Input to update an existing location (`UpdateLocation`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnqueueUpdateLocationInput {
    pub workspace_id: Uuid,
    pub location_id: Uuid,
    pub expected_version: i64,
    /// `None` leaves unchanged, `Some(None)` clears parent to root (`null`), `Some(Some(id))` reparents.
    pub parent_id: Option<Option<Uuid>>,
    pub name: Option<String>,
    pub code: Option<String>,
    pub location_type: Option<LocationType>,
    pub location_role: Option<LocationRole>,
    pub rfid_epc: Option<String>,
    pub status: Option<EntityStatus>,
}

/// Input to create an offline supplier (`CreateSupplier`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnqueueCreateSupplierInput {
    pub workspace_id: Uuid,
    pub id: Option<Uuid>,
    pub name: String,
    pub phone_code: Option<String>,
    pub phone: Option<String>,
    pub email: Option<String>,
    pub avg_lead_time_days: Option<i32>,
    pub notes: Option<String>,
}

/// Input to update an existing supplier (`UpdateSupplier`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnqueueUpdateSupplierInput {
    pub workspace_id: Uuid,
    pub supplier_id: Uuid,
    pub expected_version: i64,
    pub name: Option<String>,
    pub phone_code: Option<String>,
    pub phone: Option<String>,
    pub email: Option<String>,
    pub avg_lead_time_days: Option<i32>,
    pub notes: Option<String>,
    pub status: Option<EntityStatus>,
}

/// Input to create an offline catalog item (`CreateItem`), optionally with Multi-UOM packs & photo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnqueueCreateItemInput {
    pub workspace_id: Uuid,
    pub id: Option<Uuid>,
    pub sku: Option<String>,
    pub barcode: Option<String>,
    pub qr_token: Option<String>,
    pub name: String,
    pub photo_media_id: Option<Uuid>,
    pub item_kind: ItemKind,
    pub category: String,
    pub base_unit: CountingUnit,
    pub pack_size_note: Option<String>,
    pub min_stock: u32,
    pub par_level: u32,
    pub safety_stock_days: u32,
    pub ordering_cost: Option<String>,
    pub holding_cost_annual: Option<String>,
    pub preferred_supplier_id: Option<Uuid>,
    pub default_location_id: Option<Uuid>,
    pub asset_status: Option<AssetStatus>,
    pub maintenance_notes: Option<String>,
    pub next_maintenance_date: Option<NaiveDate>,
    pub last_unit_cost: Option<String>,
    pub last_sale_price: Option<String>,
    pub currency: Option<String>,
    pub notes: Option<String>,
    pub uoms: Vec<ItemUomWritePayload>,
}

/// Input to create an offline workspace category (`CreateCategory`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnqueueCreateCategoryInput {
    pub workspace_id: Uuid,
    pub id: Option<Uuid>,
    pub name: String,
}

/// Input to rename or change status of an existing category (`UpdateCategory`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnqueueUpdateCategoryInput {
    pub workspace_id: Uuid,
    pub category_id: Uuid,
    pub expected_version: i64,
    pub name: Option<String>,
    pub status: Option<EntityStatus>,
}

/// Input to update an existing catalog item (`UpdateItem`).
/// Nullable fields use tri-state semantics: `None` = unchanged, `Some(None)` = clear (`null`),
/// `Some(Some(v))` = set value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnqueueUpdateItemInput {
    pub workspace_id: Uuid,
    pub item_id: Uuid,
    pub expected_version: i64,
    pub sku: Option<Option<String>>,
    pub barcode: Option<Option<String>>,
    pub name: Option<String>,
    pub photo_media_id: Option<Option<Uuid>>,
    pub category: Option<String>,
    pub base_unit: Option<CountingUnit>,
    pub pack_size_note: Option<Option<String>>,
    pub min_stock: Option<u32>,
    pub par_level: Option<u32>,
    pub safety_stock_days: Option<u32>,
    pub ordering_cost: Option<Option<String>>,
    pub holding_cost_annual: Option<Option<String>>,
    pub preferred_supplier_id: Option<Option<Uuid>>,
    pub default_location_id: Option<Option<Uuid>>,
    pub asset_status: Option<Option<AssetStatus>>,
    pub maintenance_notes: Option<Option<String>>,
    pub next_maintenance_date: Option<Option<NaiveDate>>,
    pub last_unit_cost: Option<Option<String>>,
    pub last_sale_price: Option<Option<String>>,
    pub currency: Option<Option<String>>,
    pub notes: Option<Option<String>>,
    pub status: Option<EntityStatus>,
    pub uoms: Option<Vec<ItemUomWritePayload>>,
}

/// Input to upsert an item UOM conversion (`UpsertItemUom`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnqueueUpsertItemUomInput {
    pub workspace_id: Uuid,
    pub id: Option<Uuid>,
    pub item_id: Uuid,
    pub uom_code: String,
    pub uom_label: String,
    pub factor_to_base: u32,
    pub barcode: Option<String>,
    pub usage_role: UomUsageRole,
    pub expected_version: Option<i64>,
}

/// Input to quarantine or release an expirable batch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnqueueBatchTransitionInput {
    pub workspace_id: Uuid,
    pub batch_id: Uuid,
    pub expected_version: i64,
    pub reason: Option<String>,
}

/// Input to register an offline RFID tag assignment (`RegisterRfidTag`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnqueueRegisterRfidTagInput {
    pub workspace_id: Uuid,
    pub id: Option<Uuid>,
    pub epc: String,
    pub tid: Option<String>,
    pub tag_type: RfidTagType,
    pub target_type: RfidTargetType,
    pub item_id: Option<Uuid>,
    pub item_uom_id: Option<Uuid>,
    pub batch_id: Option<Uuid>,
    pub location_id: Option<Uuid>,
}

/// Input to update an RFID tag (`UpdateRfidTag`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnqueueUpdateRfidTagInput {
    pub workspace_id: Uuid,
    pub tag_id: Uuid,
    pub expected_version: i64,
    pub epc: Option<String>,
    pub tid: Option<String>,
    pub tag_type: Option<RfidTagType>,
    pub target_type: Option<RfidTargetType>,
    pub item_id: Option<Uuid>,
    pub item_uom_id: Option<Uuid>,
    pub batch_id: Option<Uuid>,
    pub location_id: Option<Uuid>,
    pub status: Option<RfidTagStatus>,
}

impl Storage {
    /// Atomically enqueues `CreateCategory` + `entity_upsert` intent inside `BEGIN IMMEDIATE`.
    pub fn enqueue_create_category(
        &mut self,
        input: EnqueueCreateCategoryInput,
    ) -> StorageResult<EnqueuedEntityOperation> {
        let name = require_trimmed(&input.name, "nombre de categoría")?;
        if name.len() > 120 {
            return Err(StorageError::InvalidInput {
                message: "El nombre de la categoría no puede superar 120 bytes UTF-8.".to_string(),
            });
        }
        let cat_id = resolve_client_uuid_v7(input.id, "category id")?;

        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        require_manage_in_tx(&tx, input.workspace_id)?;

        let existing = crate::queries::load_folded_categories(&tx, input.workspace_id, true)?;
        let norm = name.to_lowercase();
        if existing.iter().any(|c| c.name.trim().to_lowercase() == norm) {
            return Err(StorageError::InvalidInput {
                message: format!("Ya existe una categoría llamada «{name}»."),
            });
        }

        let now = now_rfc3339_utc();
        let payload = CreateCategoryPayload {
            id: Some(cat_id),
            name: name.clone(),
            status: Some(EntityStatus::Active),
        };
        let intent = EntityUpsertIntent::Category {
            id: cat_id,
            workspace_id: input.workspace_id,
            name,
            status: EntityStatus::Active,
            version: 1,
            created_at: now.clone(),
            updated_at: now.clone(),
            renamed_from: None,
        };
        let op_id = insert_outbox_with_intent_in_tx(
            &tx,
            OutboxTarget {
                action: "CreateCategory",
                entity_type: "category",
                entity_id: cat_id,
                now: &now,
            },
            &payload,
            &[],
            Some(("entity_upsert", &intent)),
        )?;
        tx.commit()?;
        Ok(EnqueuedEntityOperation {
            operation_id: op_id,
            entity_id: cat_id,
            updated_at: now,
        })
    }

    /// Atomically enqueues `UpdateCategory` + `entity_upsert` intent inside `BEGIN IMMEDIATE`.
    pub fn enqueue_update_category(
        &mut self,
        input: EnqueueUpdateCategoryInput,
    ) -> StorageResult<EnqueuedEntityOperation> {
        validate_expected_version(input.expected_version)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        require_manage_in_tx(&tx, input.workspace_id)?;

        let (mut existing, pending_create) =
            load_folded_category_for_update(&tx, input.workspace_id, input.category_id)?;
        let mut deps = Vec::new();
        if let Some(op) = pending_create {
            push_unique_dep(&mut deps, op)?;
        }

        let mut changed = false;
        let mut renamed_from: Option<String> = None;
        let name_patch = input
            .name
            .map(|s| require_trimmed(&s, "nombre de categoría"))
            .transpose()?;
        if let Some(ref next_name) = name_patch {
            if next_name.len() > 120 {
                return Err(StorageError::InvalidInput {
                    message: "El nombre de la categoría no puede superar 120 bytes UTF-8."
                        .to_string(),
                });
            }
            let norm = next_name.to_lowercase();
            let all = crate::queries::load_folded_categories(&tx, input.workspace_id, true)?;
            if all
                .iter()
                .any(|c| c.id != input.category_id && c.name.trim().to_lowercase() == norm)
            {
                return Err(StorageError::InvalidInput {
                    message: format!("Ya existe una categoría llamada «{next_name}»."),
                });
            }
            if existing.name != *next_name {
                renamed_from = Some(existing.name.clone());
                existing.name = next_name.clone();
                changed = true;
            }
        }
        if let Some(st) = input.status
            && st != existing.status
        {
            existing.status = st;
            changed = true;
        }
        if !changed {
            return Err(StorageError::InvalidInput {
                message: "No hay cambios en la categoría para guardar.".to_string(),
            });
        }

        let now = now_rfc3339_utc();
        let payload = UpdateCategoryPayload {
            category_id: input.category_id,
            expected_version: input.expected_version,
            name: name_patch,
            status: input.status,
        };
        let intent = EntityUpsertIntent::Category {
            id: existing.id,
            workspace_id: existing.workspace_id,
            name: existing.name,
            status: existing.status,
            version: input.expected_version.saturating_add(1),
            created_at: existing.created_at,
            updated_at: now.clone(),
            renamed_from,
        };
        let op_id = insert_outbox_with_intent_in_tx(
            &tx,
            OutboxTarget {
                action: "UpdateCategory",
                entity_type: "category",
                entity_id: input.category_id,
                now: &now,
            },
            &payload,
            &deps,
            Some(("entity_upsert", &intent)),
        )?;
        tx.commit()?;
        Ok(EnqueuedEntityOperation {
            operation_id: op_id,
            entity_id: input.category_id,
            updated_at: now,
        })
    }

    /// Atomically enqueues `CreateLocation` + `entity_upsert` intent inside `BEGIN IMMEDIATE`.
    pub fn enqueue_create_location(
        &mut self,
        input: EnqueueCreateLocationInput,
    ) -> StorageResult<EnqueuedEntityOperation> {
        let name = require_trimmed(&input.name, "location name")?;
        let code = require_trimmed(&input.code, "location code")?;
        let loc_id = resolve_client_uuid_v7(input.id, "location id")?;
        let map_x = parse_optional_coord(input.map_x.as_deref(), "map_x")?;
        let map_y = parse_optional_coord(input.map_y.as_deref(), "map_y")?;
        let qr_token = clean_optional(input.qr_token)
            .unwrap_or_else(|| format!("QR-LOC-{loc_id}"));
        let role = input.location_role.unwrap_or(LocationRole::Reserve);

        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        require_manage_in_tx(&tx, input.workspace_id)?;

        let mut deps = Vec::new();
        if let Some(parent_id) = input.parent_id {
            if parent_id == loc_id {
                return Err(StorageError::InvalidInput {
                    message: "location parent_id cannot reference itself".to_string(),
                });
            }
            if let Some(dep_op) =
                resolve_active_entity_with_op(&tx, "locations_view", input.workspace_id, parent_id)?
            {
                push_unique_dep(&mut deps, dep_op)?;
            }
            ensure_location_hierarchy_valid_in_tx(&tx, input.workspace_id, None, parent_id)?;
        }

        let now = now_rfc3339_utc();
        let payload = CreateLocationPayload {
            id: Some(loc_id),
            parent_id: input.parent_id,
            name: name.clone(),
            code: code.clone(),
            location_type: input.location_type,
            location_role: input.location_role,
            qr_token: Some(qr_token.clone()),
            rfid_epc: clean_optional(input.rfid_epc.clone()),
            map_x: input.map_x,
            map_y: input.map_y,
            status: Some(EntityStatus::Active),
        };
        let intent = EntityUpsertIntent::Location {
            id: loc_id,
            workspace_id: input.workspace_id,
            parent_id: input.parent_id,
            name,
            code,
            location_type: input.location_type,
            location_role: role,
            qr_token,
            rfid_epc: payload.rfid_epc.clone(),
            map_x,
            map_y,
            status: EntityStatus::Active,
            version: 1,
            updated_at: now.clone(),
        };

        let op_id = insert_outbox_with_intent_in_tx(
            &tx,
            OutboxTarget {
                action: "CreateLocation",
                entity_type: "location",
                entity_id: loc_id,
                now: &now,
            },
            &payload,
            &deps,
            Some(("entity_upsert", &intent)),
        )?;
        tx.commit()?;
        Ok(EnqueuedEntityOperation {
            operation_id: op_id,
            entity_id: loc_id,
            updated_at: now,
        })
    }

    /// Atomically enqueues `UpdateLocation` + `entity_upsert` intent inside `BEGIN IMMEDIATE`.
    pub fn enqueue_update_location(
        &mut self,
        input: EnqueueUpdateLocationInput,
    ) -> StorageResult<EnqueuedEntityOperation> {
        validate_expected_version(input.expected_version)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        require_manage_in_tx(&tx, input.workspace_id)?;

        let (mut existing, pending_create) =
            load_folded_location_for_update(&tx, input.workspace_id, input.location_id)?;
        let mut deps = Vec::new();
        if let Some(op) = pending_create {
            push_unique_dep(&mut deps, op)?;
        }

        let mut changed = false;
        let name_patch = input.name.map(|s| require_trimmed(&s, "location name")).transpose()?;
        let code_patch = input.code.map(|s| require_trimmed(&s, "location code")).transpose()?;
        let rfid_patch = input.rfid_epc.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);

        match input.parent_id {
            Some(Some(parent_id)) => {
                if parent_id == input.location_id {
                    return Err(StorageError::InvalidInput {
                        message: "Una ubicación no puede ser su propia ubicación padre."
                            .to_string(),
                    });
                }
                if let Some(dep_op) = resolve_active_entity_with_op(
                    &tx,
                    "locations_view",
                    input.workspace_id,
                    parent_id,
                )? {
                    push_unique_dep(&mut deps, dep_op)?;
                }
                ensure_location_hierarchy_valid_in_tx(
                    &tx,
                    input.workspace_id,
                    Some(input.location_id),
                    parent_id,
                )?;
                existing.parent_id = Some(parent_id);
                changed = true;
            }
            Some(None) => {
                existing.parent_id = None;
                changed = true;
            }
            None => {}
        }
        if let Some(ref v) = name_patch {
            existing.name = v.clone();
            changed = true;
        }
        if let Some(ref v) = code_patch {
            existing.code = v.clone();
            changed = true;
        }
        if let Some(lt) = input.location_type {
            existing.location_type = lt;
            changed = true;
        }
        if let Some(lr) = input.location_role {
            existing.location_role = lr;
            changed = true;
        }
        if let Some(ref v) = rfid_patch {
            existing.rfid_epc = Some(v.clone());
            changed = true;
        }
        if let Some(st) = input.status {
            existing.status = st;
            changed = true;
        }
        if !changed {
            return Err(StorageError::InvalidInput {
                message: "UpdateLocation requires at least one modified field".to_string(),
            });
        }

        let now = now_rfc3339_utc();
        let payload = UpdateLocationPayload {
            location_id: input.location_id,
            expected_version: input.expected_version,
            parent_id: input.parent_id,
            name: name_patch,
            code: code_patch,
            location_type: input.location_type,
            location_role: input.location_role,
            qr_token: None,
            rfid_epc: rfid_patch,
            map_x: None,
            map_y: None,
            status: input.status,
        };
        let intent = EntityUpsertIntent::Location {
            id: existing.id,
            workspace_id: existing.workspace_id,
            parent_id: existing.parent_id,
            name: existing.name,
            code: existing.code,
            location_type: existing.location_type,
            location_role: existing.location_role,
            qr_token: existing.qr_token,
            rfid_epc: existing.rfid_epc,
            map_x: existing.map_x,
            map_y: existing.map_y,
            status: existing.status,
            version: input.expected_version.saturating_add(1),
            updated_at: now.clone(),
        };

        let op_id = insert_outbox_with_intent_in_tx(
            &tx,
            OutboxTarget {
                action: "UpdateLocation",
                entity_type: "location",
                entity_id: input.location_id,
                now: &now,
            },
            &payload,
            &deps,
            Some(("entity_upsert", &intent)),
        )?;
        tx.commit()?;
        Ok(EnqueuedEntityOperation {
            operation_id: op_id,
            entity_id: input.location_id,
            updated_at: now,
        })
    }

    /// Atomically enqueues `CreateSupplier` + `entity_upsert` intent inside `BEGIN IMMEDIATE`.
    pub fn enqueue_create_supplier(
        &mut self,
        input: EnqueueCreateSupplierInput,
    ) -> StorageResult<EnqueuedEntityOperation> {
        let name = require_trimmed(&input.name, "supplier name")?;
        let supplier_id = resolve_client_uuid_v7(input.id, "supplier id")?;
        if let Some(days) = input.avg_lead_time_days
            && days < 0
        {
            return Err(StorageError::InvalidInput {
                message: "avg_lead_time_days must be >= 0".to_string(),
            });
        }

        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        require_manage_in_tx(&tx, input.workspace_id)?;

        let now = now_rfc3339_utc();
        let phone = clean_optional(input.phone);
        let phone_code = clean_optional(input.phone_code);
        let email = clean_optional(input.email);
        let notes = clean_optional(input.notes);
        let payload = CreateSupplierPayload {
            id: Some(supplier_id),
            name: name.clone(),
            phone_code: phone_code.clone(),
            phone: phone.clone(),
            email: email.clone(),
            avg_lead_time_days: input.avg_lead_time_days,
            notes: notes.clone(),
            status: Some(EntityStatus::Active),
        };
        let intent = EntityUpsertIntent::Supplier {
            id: supplier_id,
            workspace_id: input.workspace_id,
            name,
            phone_code,
            phone,
            email,
            avg_lead_time_days: input.avg_lead_time_days,
            notes,
            status: EntityStatus::Active,
            version: 1,
            updated_at: now.clone(),
        };

        let op_id = insert_outbox_with_intent_in_tx(
            &tx,
            OutboxTarget {
                action: "CreateSupplier",
                entity_type: "supplier",
                entity_id: supplier_id,
                now: &now,
            },
            &payload,
            &[],
            Some(("entity_upsert", &intent)),
        )?;
        tx.commit()?;
        Ok(EnqueuedEntityOperation {
            operation_id: op_id,
            entity_id: supplier_id,
            updated_at: now,
        })
    }

    /// Atomically enqueues `UpdateSupplier` + `entity_upsert` intent inside `BEGIN IMMEDIATE`.
    pub fn enqueue_update_supplier(
        &mut self,
        input: EnqueueUpdateSupplierInput,
    ) -> StorageResult<EnqueuedEntityOperation> {
        validate_expected_version(input.expected_version)?;
        if let Some(days) = input.avg_lead_time_days
            && days < 0
        {
            return Err(StorageError::InvalidInput {
                message: "avg_lead_time_days must be >= 0".to_string(),
            });
        }

        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        require_manage_in_tx(&tx, input.workspace_id)?;

        let (mut existing, pending_create) =
            load_folded_supplier_for_update(&tx, input.workspace_id, input.supplier_id)?;
        let mut deps = Vec::new();
        if let Some(op) = pending_create {
            push_unique_dep(&mut deps, op)?;
        }

        let mut changed = false;
        let name_patch = input.name.map(|s| require_trimmed(&s, "supplier name")).transpose()?;
        let phone_code_patch = clean_optional(input.phone_code);
        let phone_patch = clean_optional(input.phone);
        let email_patch = clean_optional(input.email);
        let notes_patch = clean_optional(input.notes);

        if let Some(ref v) = name_patch {
            existing.name = v.clone();
            changed = true;
        }
        if let Some(ref v) = phone_code_patch {
            existing.phone_code = Some(v.clone());
            changed = true;
        }
        if let Some(ref v) = phone_patch {
            existing.phone = Some(v.clone());
            changed = true;
        }
        if let Some(ref v) = email_patch {
            existing.email = Some(v.clone());
            changed = true;
        }
        if let Some(days) = input.avg_lead_time_days {
            existing.avg_lead_time_days = Some(days);
            changed = true;
        }
        if let Some(ref v) = notes_patch {
            existing.notes = Some(v.clone());
            changed = true;
        }
        if let Some(st) = input.status {
            existing.status = st;
            changed = true;
        }
        if !changed {
            return Err(StorageError::InvalidInput {
                message: "UpdateSupplier requires at least one modified field".to_string(),
            });
        }

        let now = now_rfc3339_utc();
        let payload = UpdateSupplierPayload {
            supplier_id: input.supplier_id,
            expected_version: input.expected_version,
            name: name_patch,
            phone_code: phone_code_patch,
            phone: phone_patch,
            email: email_patch,
            avg_lead_time_days: input.avg_lead_time_days,
            notes: notes_patch,
            status: input.status,
        };
        let intent = EntityUpsertIntent::Supplier {
            id: existing.id,
            workspace_id: existing.workspace_id,
            name: existing.name,
            phone_code: existing.phone_code,
            phone: existing.phone,
            email: existing.email,
            avg_lead_time_days: existing.avg_lead_time_days,
            notes: existing.notes,
            status: existing.status,
            version: input.expected_version.saturating_add(1),
            updated_at: now.clone(),
        };

        let op_id = insert_outbox_with_intent_in_tx(
            &tx,
            OutboxTarget {
                action: "UpdateSupplier",
                entity_type: "supplier",
                entity_id: input.supplier_id,
                now: &now,
            },
            &payload,
            &deps,
            Some(("entity_upsert", &intent)),
        )?;
        tx.commit()?;
        Ok(EnqueuedEntityOperation {
            operation_id: op_id,
            entity_id: input.supplier_id,
            updated_at: now,
        })
    }

    /// Atomically enqueues `CreateItem` + `entity_upsert` intent inside `BEGIN IMMEDIATE`,
    /// auto-chaining offline supplier, location, and pending Garage `photo_media_id` dependencies.
    pub fn enqueue_create_item(
        &mut self,
        input: EnqueueCreateItemInput,
    ) -> StorageResult<EnqueuedEntityOperation> {
        let name = require_trimmed(&input.name, "item name")?;
        let category = require_trimmed(&input.category, "item category")?;
        let item_id = resolve_client_uuid_v7(input.id, "item id")?;
        let thresholds = StockThresholds::new(input.min_stock, input.par_level)?;
        let maintenance_notes = clean_optional(input.maintenance_notes);
        validate_asset_fields(
            input.item_kind,
            AssetFieldsInput {
                asset_status: input.asset_status,
                has_maintenance_notes: maintenance_notes.is_some(),
                has_next_maintenance_date: input.next_maintenance_date.is_some(),
            },
        )?;
        let asset_status = input.asset_status;
        validate_uom_write_list(&input.uoms)?;

        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        require_manage_in_tx(&tx, input.workspace_id)?;

        let mut deps = Vec::new();
        if let Some(sup_id) = input.preferred_supplier_id
            && let Some(dep_op) =
                resolve_active_entity_with_op(&tx, "suppliers_view", input.workspace_id, sup_id)?
        {
            push_unique_dep(&mut deps, dep_op)?;
        }
        if let Some(loc_id) = input.default_location_id
            && let Some(dep_op) =
                resolve_active_entity_with_op(&tx, "locations_view", input.workspace_id, loc_id)?
        {
            push_unique_dep(&mut deps, dep_op)?;
        }
        if let Some(media_id) = input.photo_media_id {
            append_pending_media_dep_in_tx(&tx, &mut deps, media_id)?;
        }
        if let Some(cat_op) =
            find_latest_pending_category_op_in_tx(&tx, input.workspace_id, &category)?
        {
            push_unique_dep(&mut deps, cat_op)?;
        }

        let now = now_rfc3339_utc();
        let sku = clean_optional(input.sku);
        let barcode = clean_optional(input.barcode);
        let qr_token = clean_optional(input.qr_token)
            .unwrap_or_else(|| format!("QR-ITEM-{item_id}"));
        let pack_size_note = clean_optional(input.pack_size_note);
        let next_maintenance_date = if input.item_kind == ItemKind::ReusableAsset {
            input.next_maintenance_date
        } else {
            None
        };
        let ordering_cost =
            clean_optional_decimal_money(input.ordering_cost, "costo por pedido", false)?;
        let holding_cost_annual = clean_optional_decimal_money(
            input.holding_cost_annual,
            "costo anual de mantenimiento",
            true,
        )?;
        let last_unit_cost =
            clean_optional_decimal_money(input.last_unit_cost, "costo unitario", false)?;
        let last_sale_price =
            clean_optional_decimal_money(input.last_sale_price, "precio venta", false)?;
        let currency = clean_optional_currency(input.currency)?;
        validate_item_money_currency_coherence(
            ordering_cost.as_deref(),
            holding_cost_annual.as_deref(),
            last_unit_cost.as_deref(),
            last_sale_price.as_deref(),
            currency.as_deref(),
        )?;
        let notes = clean_optional(input.notes);

        let mut normalized_uoms = Vec::with_capacity(input.uoms.len());
        let mut intent_uoms = Vec::with_capacity(input.uoms.len());
        for uom in input.uoms {
            let uom_id = resolve_client_uuid_v7(uom.id, "uom id")?;
            let uom_code = require_trimmed(&uom.uom_code, "uom_code")?;
            let uom_label = require_trimmed(&uom.uom_label, "uom_label")?;
            let uom_barcode = clean_optional(uom.barcode);
            normalized_uoms.push(ItemUomWritePayload {
                id: Some(uom_id),
                uom_code: uom_code.clone(),
                uom_label: uom_label.clone(),
                factor_to_base: uom.factor_to_base,
                barcode: uom_barcode.clone(),
                usage_role: uom.usage_role,
            });
            intent_uoms.push(ItemUomIntentRecord {
                id: uom_id,
                workspace_id: input.workspace_id,
                item_id,
                uom_code,
                uom_label,
                factor_to_base: uom.factor_to_base,
                barcode: uom_barcode,
                usage_role: uom.usage_role,
                version: 1,
                updated_at: now.clone(),
            });
        }

        let payload = CreateItemPayload {
            id: Some(item_id),
            sku: sku.clone(),
            barcode: barcode.clone(),
            qr_token: Some(qr_token.clone()),
            name: name.clone(),
            photo_media_id: input.photo_media_id,
            template_item_code: None,
            item_kind: input.item_kind,
            category: category.clone(),
            custom_attributes: None,
            base_unit: input.base_unit,
            pack_size_note: pack_size_note.clone(),
            min_stock: Some(thresholds.min_stock()),
            par_level: Some(thresholds.par_level()),
            safety_stock_days: Some(input.safety_stock_days),
            ordering_cost: ordering_cost.clone(),
            holding_cost_annual: holding_cost_annual.clone(),
            preferred_supplier_id: input.preferred_supplier_id,
            default_location_id: input.default_location_id,
            asset_status,
            maintenance_notes: maintenance_notes.clone(),
            next_maintenance_date,
            last_unit_cost: last_unit_cost.clone(),
            last_sale_price: last_sale_price.clone(),
            currency: currency.clone(),
            notes: notes.clone(),
            status: Some(EntityStatus::Active),
            uoms: if normalized_uoms.is_empty() {
                None
            } else {
                Some(normalized_uoms)
            },
        };

        let intent = EntityUpsertIntent::Item {
            item: Box::new(ItemIntentRecord {
                id: item_id,
                workspace_id: input.workspace_id,
                sku,
                barcode,
                qr_token,
                name,
                photo_media_id: input.photo_media_id,
                template_item_code: None,
                item_kind: input.item_kind,
                category,
                custom_attributes_json: "{}".to_string(),
                base_unit: input.base_unit,
                pack_size_note,
                min_stock: thresholds.min_stock(),
                par_level: thresholds.par_level(),
                safety_stock_days: input.safety_stock_days,
                ordering_cost,
                holding_cost_annual,
                preferred_supplier_id: input.preferred_supplier_id,
                default_location_id: input.default_location_id,
                asset_status,
                maintenance_notes,
                next_maintenance_date,
                last_unit_cost,
                last_sale_price,
                currency,
                notes,
                status: EntityStatus::Active,
                version: 1,
                updated_at: now.clone(),
                uoms: intent_uoms,
                uoms_replaced: true,
            }),
        };

        let op_id = insert_outbox_with_intent_in_tx(
            &tx,
            OutboxTarget {
                action: "CreateItem",
                entity_type: "item",
                entity_id: item_id,
                now: &now,
            },
            &payload,
            &deps,
            Some(("entity_upsert", &intent)),
        )?;
        tx.commit()?;
        Ok(EnqueuedEntityOperation {
            operation_id: op_id,
            entity_id: item_id,
            updated_at: now,
        })
    }

    /// Atomically enqueues `UpdateItem` + `entity_upsert` intent inside `BEGIN IMMEDIATE`.
    pub fn enqueue_update_item(
        &mut self,
        input: EnqueueUpdateItemInput,
    ) -> StorageResult<EnqueuedEntityOperation> {
        validate_expected_version(input.expected_version)?;
        if let Some(ref uoms) = input.uoms {
            validate_uom_write_list(uoms)?;
        }

        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        require_manage_in_tx(&tx, input.workspace_id)?;

        let (mut existing, existing_uoms, pending_create) =
            load_folded_item_for_update(&tx, input.workspace_id, input.item_id)?;
        let mut deps = Vec::new();
        if let Some(op) = pending_create {
            push_unique_dep(&mut deps, op)?;
        }

        let mut changed = false;
        let name_patch = input.name.map(|s| require_trimmed(&s, "item name")).transpose()?;
        let cat_patch = input
            .category
            .map(|s| require_trimmed(&s, "item category"))
            .transpose()?;
        let sku_patch = clean_optional_patch(input.sku);
        let barcode_patch = clean_optional_patch(input.barcode);
        let pack_patch = clean_optional_patch(input.pack_size_note);
        let maint_patch = clean_optional_patch(input.maintenance_notes);
        let ordering_cost_patch =
            clean_optional_money_patch(input.ordering_cost, "costo por pedido", false)?;
        let holding_cost_annual_patch = clean_optional_money_patch(
            input.holding_cost_annual,
            "costo anual de mantenimiento",
            true,
        )?;
        let last_unit_cost_patch =
            clean_optional_money_patch(input.last_unit_cost, "costo unitario", false)?;
        let last_sale_price_patch =
            clean_optional_money_patch(input.last_sale_price, "precio venta", false)?;
        let currency_patch = clean_optional_currency_patch(input.currency)?;
        let notes_patch = clean_optional_patch(input.notes);

        if let Some(ref patch) = sku_patch
            && existing.sku != *patch
        {
            existing.sku = patch.clone();
            changed = true;
        }
        if let Some(ref patch) = barcode_patch
            && existing.barcode != *patch
        {
            existing.barcode = patch.clone();
            changed = true;
        }
        if let Some(ref v) = name_patch {
            existing.name = v.clone();
            changed = true;
        }
        if let Some(patch) = input.photo_media_id {
            if let Some(media_id) = patch {
                append_pending_media_dep_in_tx(&tx, &mut deps, media_id)?;
            }
            if existing.photo_media_id != patch {
                existing.photo_media_id = patch;
                changed = true;
            }
        }
        if let Some(ref v) = cat_patch {
            existing.category = v.clone();
            changed = true;
        }
        if let Some(cat_op) =
            find_latest_pending_category_op_in_tx(&tx, input.workspace_id, &existing.category)?
        {
            push_unique_dep(&mut deps, cat_op)?;
        }
        if let Some(u) = input.base_unit {
            existing.base_unit = u;
            changed = true;
        }
        if let Some(ref patch) = pack_patch
            && existing.pack_size_note != *patch
        {
            existing.pack_size_note = patch.clone();
            changed = true;
        }
        let next_min = input.min_stock.unwrap_or(existing.thresholds.min_stock());
        let next_par = input.par_level.unwrap_or(existing.thresholds.par_level());
        if input.min_stock.is_some() || input.par_level.is_some() {
            existing.thresholds = StockThresholds::new(next_min, next_par)?;
            changed = true;
        }
        if let Some(days) = input.safety_stock_days {
            existing.safety_stock_days = days;
            changed = true;
        }
        if let Some(ref patch) = ordering_cost_patch
            && existing.ordering_cost != *patch
        {
            existing.ordering_cost = patch.clone();
            changed = true;
        }
        if let Some(ref patch) = holding_cost_annual_patch
            && existing.holding_cost_annual != *patch
        {
            existing.holding_cost_annual = patch.clone();
            changed = true;
        }
        if let Some(patch) = input.preferred_supplier_id {
            if let Some(sup_id) = patch
                && let Some(dep_op) = resolve_active_entity_with_op(
                    &tx,
                    "suppliers_view",
                    input.workspace_id,
                    sup_id,
                )?
            {
                push_unique_dep(&mut deps, dep_op)?;
            }
            if existing.preferred_supplier_id != patch {
                existing.preferred_supplier_id = patch;
                changed = true;
            }
        }
        if let Some(patch) = input.default_location_id {
            if let Some(loc_id) = patch
                && let Some(dep_op) = resolve_active_entity_with_op(
                    &tx,
                    "locations_view",
                    input.workspace_id,
                    loc_id,
                )?
            {
                push_unique_dep(&mut deps, dep_op)?;
            }
            if existing.default_location_id != patch {
                existing.default_location_id = patch;
                changed = true;
            }
        }
        if let Some(patch) = input.asset_status
            && existing.asset_status != patch
        {
            existing.asset_status = patch;
            changed = true;
        }
        if let Some(ref patch) = maint_patch
            && existing.maintenance_notes != *patch
        {
            existing.maintenance_notes = patch.clone();
            changed = true;
        }
        if let Some(patch) = input.next_maintenance_date
            && existing.next_maintenance_date != patch
        {
            existing.next_maintenance_date = patch;
            changed = true;
        }
        if let Some(ref patch) = last_unit_cost_patch
            && existing.last_unit_cost != *patch
        {
            existing.last_unit_cost = patch.clone();
            changed = true;
        }
        if let Some(ref patch) = last_sale_price_patch
            && existing.last_sale_price != *patch
        {
            existing.last_sale_price = patch.clone();
            changed = true;
        }
        if let Some(ref patch) = currency_patch
            && existing.currency != *patch
        {
            existing.currency = patch.clone();
            changed = true;
        }
        if let Some(ref patch) = notes_patch
            && existing.notes != *patch
        {
            existing.notes = patch.clone();
            changed = true;
        }
        if let Some(st) = input.status {
            existing.status = st;
            changed = true;
        }

        validate_item_money_currency_coherence(
            existing.ordering_cost.as_deref(),
            existing.holding_cost_annual.as_deref(),
            existing.last_unit_cost.as_deref(),
            existing.last_sale_price.as_deref(),
            existing.currency.as_deref(),
        )?;

        validate_asset_fields(
            existing.item_kind,
            AssetFieldsInput {
                asset_status: existing.asset_status,
                has_maintenance_notes: existing.maintenance_notes.is_some(),
                has_next_maintenance_date: existing.next_maintenance_date.is_some(),
            },
        )?;

        let now = now_rfc3339_utc();
        let (uoms_payload, intent_uoms, uoms_replaced) = if let Some(uoms) = input.uoms {
            changed = true;
            let mut out_payload = Vec::with_capacity(uoms.len());
            let mut out_intent = Vec::with_capacity(uoms.len());
            for u in uoms {
                let uom_id = resolve_client_uuid_v7(u.id, "uom id")?;
                let code = require_trimmed(&u.uom_code, "uom_code")?;
                let label = require_trimmed(&u.uom_label, "uom_label")?;
                let bc = clean_optional(u.barcode);
                out_payload.push(ItemUomWritePayload {
                    id: Some(uom_id),
                    uom_code: code.clone(),
                    uom_label: label.clone(),
                    factor_to_base: u.factor_to_base,
                    barcode: bc.clone(),
                    usage_role: u.usage_role,
                });
                out_intent.push(ItemUomIntentRecord {
                    id: uom_id,
                    workspace_id: input.workspace_id,
                    item_id: input.item_id,
                    uom_code: code,
                    uom_label: label,
                    factor_to_base: u.factor_to_base,
                    barcode: bc,
                    usage_role: u.usage_role,
                    version: 1,
                    updated_at: now.clone(),
                });
            }
            (Some(out_payload), out_intent, true)
        } else {
            (None, existing_uoms, false)
        };

        if !changed {
            return Err(StorageError::InvalidInput {
                message: "UpdateItem requires at least one modified field".to_string(),
            });
        }

        let payload = UpdateItemPayload {
            item_id: input.item_id,
            expected_version: input.expected_version,
            sku: sku_patch,
            barcode: barcode_patch,
            qr_token: None,
            name: name_patch,
            photo_media_id: input.photo_media_id,
            item_kind: None,
            category: cat_patch,
            base_unit: input.base_unit,
            pack_size_note: pack_patch,
            min_stock: input.min_stock,
            par_level: input.par_level,
            safety_stock_days: input.safety_stock_days,
            ordering_cost: ordering_cost_patch,
            holding_cost_annual: holding_cost_annual_patch,
            preferred_supplier_id: input.preferred_supplier_id,
            default_location_id: input.default_location_id,
            asset_status: input.asset_status,
            maintenance_notes: maint_patch,
            next_maintenance_date: input.next_maintenance_date,
            last_unit_cost: last_unit_cost_patch,
            last_sale_price: last_sale_price_patch,
            currency: currency_patch,
            notes: notes_patch,
            status: input.status,
            uoms: uoms_payload,
        };
        let intent = EntityUpsertIntent::Item {
            item: Box::new(ItemIntentRecord {
                id: existing.id,
                workspace_id: existing.workspace_id,
                sku: existing.sku,
                barcode: existing.barcode,
                qr_token: existing.qr_token,
                name: existing.name,
                photo_media_id: existing.photo_media_id,
                template_item_code: existing.template_item_code,
                item_kind: existing.item_kind,
                category: existing.category,
                custom_attributes_json: existing.custom_attributes_json,
                base_unit: existing.base_unit,
                pack_size_note: existing.pack_size_note,
                min_stock: existing.thresholds.min_stock(),
                par_level: existing.thresholds.par_level(),
                safety_stock_days: existing.safety_stock_days,
                ordering_cost: existing.ordering_cost,
                holding_cost_annual: existing.holding_cost_annual,
                preferred_supplier_id: existing.preferred_supplier_id,
                default_location_id: existing.default_location_id,
                asset_status: existing.asset_status,
                maintenance_notes: existing.maintenance_notes,
                next_maintenance_date: existing.next_maintenance_date,
                last_unit_cost: existing.last_unit_cost,
                last_sale_price: existing.last_sale_price,
                currency: existing.currency,
                notes: existing.notes,
                status: existing.status,
                version: input.expected_version.max(existing.version).saturating_add(1),
                updated_at: now.clone(),
                uoms: intent_uoms,
                uoms_replaced,
            }),
        };

        let op_id = insert_outbox_with_intent_in_tx(
            &tx,
            OutboxTarget {
                action: "UpdateItem",
                entity_type: "item",
                entity_id: input.item_id,
                now: &now,
            },
            &payload,
            &deps,
            Some(("entity_upsert", &intent)),
        )?;
        tx.commit()?;
        Ok(EnqueuedEntityOperation {
            operation_id: op_id,
            entity_id: input.item_id,
            updated_at: now,
        })
    }

    /// Atomically enqueues `UpsertItemUom` + `entity_upsert` intent inside `BEGIN IMMEDIATE`.
    pub fn enqueue_upsert_item_uom(
        &mut self,
        input: EnqueueUpsertItemUomInput,
    ) -> StorageResult<EnqueuedEntityOperation> {
        let uom_code = require_trimmed(&input.uom_code, "uom_code")?;
        let uom_label = require_trimmed(&input.uom_label, "uom_label")?;
        if input.factor_to_base == 0 || input.factor_to_base > magatzem_core::MAX_BASE_QTY {
            return Err(StorageError::InvalidInput {
                message: format!(
                    "factor_to_base must be between 1 and {}, got {}",
                    magatzem_core::MAX_BASE_QTY, input.factor_to_base
                ),
            });
        }
        if let Some(v) = input.expected_version {
            validate_expected_version(v)?;
        }
        let uom_id = resolve_client_uuid_v7(input.id, "uom id")?;

        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        require_manage_in_tx(&tx, input.workspace_id)?;

        let mut deps = Vec::new();
        let (_kind, item_dep) = resolve_active_item_with_op(&tx, input.workspace_id, input.item_id)?;
        if let Some(op) = item_dep {
            push_unique_dep(&mut deps, op)?;
        }

        let now = now_rfc3339_utc();
        let barcode = clean_optional(input.barcode);
        let payload = UpsertItemUomPayload {
            id: Some(uom_id),
            item_id: input.item_id,
            uom_code: uom_code.clone(),
            uom_label: uom_label.clone(),
            factor_to_base: input.factor_to_base,
            barcode: barcode.clone(),
            usage_role: input.usage_role,
            expected_version: input.expected_version,
        };
        let intent = EntityUpsertIntent::ItemUom {
            uom: ItemUomIntentRecord {
                id: uom_id,
                workspace_id: input.workspace_id,
                item_id: input.item_id,
                uom_code,
                uom_label,
                factor_to_base: input.factor_to_base,
                barcode,
                usage_role: input.usage_role,
                version: input.expected_version.map_or(1, |v| v.saturating_add(1)),
                updated_at: now.clone(),
            },
        };

        let op_id = insert_outbox_with_intent_in_tx(
            &tx,
            OutboxTarget {
                action: "UpsertItemUom",
                entity_type: "item_uom",
                entity_id: uom_id,
                now: &now,
            },
            &payload,
            &deps,
            Some(("entity_upsert", &intent)),
        )?;
        tx.commit()?;
        Ok(EnqueuedEntityOperation {
            operation_id: op_id,
            entity_id: uom_id,
            updated_at: now,
        })
    }

    /// Atomically enqueues `ApplyStarterTemplate` inside `BEGIN IMMEDIATE` (requires `inventory_manage`).
    pub fn enqueue_apply_starter_template(
        &mut self,
        workspace_id: Uuid,
        profile: StarterTemplateProfile,
    ) -> StorageResult<EnqueuedEntityOperation> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        require_manage_in_tx(&tx, workspace_id)?;
        let now = now_rfc3339_utc();
        let payload = ApplyStarterTemplatePayload { profile };
        let op_id = insert_outbox_with_intent_in_tx::<_, ()>(
            &tx,
            OutboxTarget {
                action: "ApplyStarterTemplate",
                entity_type: "workspace",
                entity_id: workspace_id,
                now: &now,
            },
            &payload,
            &[],
            None,
        )?;
        tx.commit()?;
        Ok(EnqueuedEntityOperation {
            operation_id: op_id,
            entity_id: workspace_id,
            updated_at: now,
        })
    }

    /// Atomically enqueues `QuarantineBatch` + `batch_status_change` intent inside `BEGIN IMMEDIATE`.
    pub fn enqueue_quarantine_batch(
        &mut self,
        input: EnqueueBatchTransitionInput,
    ) -> StorageResult<EnqueuedEntityOperation> {
        validate_expected_version(input.expected_version)?;
        let reason = input
            .reason
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| StorageError::InvalidInput {
                message: "quarantine_reason is required and cannot be blank".to_string(),
            })?
            .to_string();
        if reason.chars().count() > 500 {
            return Err(StorageError::InvalidInput {
                message: "quarantine_reason exceeds 500 characters".to_string(),
            });
        }

        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        require_manage_in_tx(&tx, input.workspace_id)?;

        let batch = load_folded_batch_in_tx(&tx, input.workspace_id, input.batch_id)?;
        if batch.status == BatchStatus::Depleted {
            return Err(StorageError::InvalidInput {
                message: format!("depleted batch {} cannot be quarantined", input.batch_id),
            });
        }
        if batch.status == BatchStatus::Quarantined {
            return Err(StorageError::InvalidInput {
                message: format!("batch {} is already quarantined", input.batch_id),
            });
        }

        let now = now_rfc3339_utc();
        let payload = QuarantineBatchPayload {
            batch_id: input.batch_id,
            expected_version: input.expected_version,
            quarantine_reason: reason.clone(),
        };
        let intent = BatchStatusIntent {
            workspace_id: input.workspace_id,
            batch_id: input.batch_id,
            item_id: batch.item_id,
            location_id: batch.location_id,
            status: BatchStatus::Quarantined,
            quarantine_reason: Some(reason),
            expected_version: input.expected_version,
        };
        let op_id = insert_outbox_with_intent_in_tx(
            &tx,
            OutboxTarget {
                action: "QuarantineBatch",
                entity_type: "batch",
                entity_id: input.batch_id,
                now: &now,
            },
            &payload,
            &[],
            Some(("batch_status_change", &intent)),
        )?;
        tx.commit()?;
        Ok(EnqueuedEntityOperation {
            operation_id: op_id,
            entity_id: input.batch_id,
            updated_at: now,
        })
    }

    /// Atomically enqueues `ReleaseBatch` + `batch_status_change` intent inside `BEGIN IMMEDIATE`.
    pub fn enqueue_release_batch(
        &mut self,
        input: EnqueueBatchTransitionInput,
    ) -> StorageResult<EnqueuedEntityOperation> {
        validate_expected_version(input.expected_version)?;

        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        require_manage_in_tx(&tx, input.workspace_id)?;

        let batch = load_folded_batch_in_tx(&tx, input.workspace_id, input.batch_id)?;
        if batch.status != BatchStatus::Quarantined {
            return Err(StorageError::InvalidInput {
                message: format!("batch {} is not quarantined", input.batch_id),
            });
        }
        let next_status = if batch.qty_remaining == 0 {
            BatchStatus::Depleted
        } else {
            BatchStatus::Active
        };

        let now = now_rfc3339_utc();
        let payload = ReleaseBatchPayload {
            batch_id: input.batch_id,
            expected_version: input.expected_version,
        };
        let intent = BatchStatusIntent {
            workspace_id: input.workspace_id,
            batch_id: input.batch_id,
            item_id: batch.item_id,
            location_id: batch.location_id,
            status: next_status,
            quarantine_reason: None,
            expected_version: input.expected_version,
        };
        let op_id = insert_outbox_with_intent_in_tx(
            &tx,
            OutboxTarget {
                action: "ReleaseBatch",
                entity_type: "batch",
                entity_id: input.batch_id,
                now: &now,
            },
            &payload,
            &[],
            Some(("batch_status_change", &intent)),
        )?;
        tx.commit()?;
        Ok(EnqueuedEntityOperation {
            operation_id: op_id,
            entity_id: input.batch_id,
            updated_at: now,
        })
    }

    /// Atomically enqueues `RegisterRfidTag` + `entity_upsert` intent inside `BEGIN IMMEDIATE`.
    pub fn enqueue_register_rfid_tag(
        &mut self,
        input: EnqueueRegisterRfidTagInput,
    ) -> StorageResult<EnqueuedEntityOperation> {
        let epc = require_trimmed(&input.epc, "rfid epc")?;
        let tag_id = resolve_client_uuid_v7(input.id, "rfid tag id")?;
        validate_rfid_target_binding(
            input.target_type,
            input.item_id,
            input.item_uom_id,
            input.batch_id,
            input.location_id,
        )?;

        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        require_manage_in_tx(&tx, input.workspace_id)?;

        // Prevent duplicate active/pending EPC in the same workspace locally before sync.
        ensure_epc_available_in_tx(&tx, input.workspace_id, &epc, None)?;

        let mut deps = Vec::new();
        append_rfid_target_deps_in_tx(
            &tx,
            input.workspace_id,
            input.item_id,
            input.location_id,
            &mut deps,
        )?;

        let now = now_rfc3339_utc();
        let tid = clean_optional(input.tid);
        let payload = RegisterRfidTagPayload {
            id: Some(tag_id),
            epc: epc.clone(),
            tid: tid.clone(),
            tag_type: input.tag_type,
            target_type: input.target_type,
            item_id: input.item_id,
            item_uom_id: input.item_uom_id,
            batch_id: input.batch_id,
            location_id: input.location_id,
            status: Some(RfidTagStatus::Active),
        };
        let intent = EntityUpsertIntent::RfidTag {
            id: tag_id,
            workspace_id: input.workspace_id,
            epc,
            tid,
            tag_type: input.tag_type,
            target_type: input.target_type,
            item_id: input.item_id,
            item_uom_id: input.item_uom_id,
            batch_id: input.batch_id,
            location_id: input.location_id,
            status: RfidTagStatus::Active,
            assigned_at: now.clone(),
            last_seen_at: None,
            version: 1,
            updated_at: now.clone(),
        };

        let op_id = insert_outbox_with_intent_in_tx(
            &tx,
            OutboxTarget {
                action: "RegisterRfidTag",
                entity_type: "rfid_tag",
                entity_id: tag_id,
                now: &now,
            },
            &payload,
            &deps,
            Some(("entity_upsert", &intent)),
        )?;
        tx.commit()?;
        Ok(EnqueuedEntityOperation {
            operation_id: op_id,
            entity_id: tag_id,
            updated_at: now,
        })
    }

    /// Atomically enqueues `UpdateRfidTag` + `entity_upsert` intent inside `BEGIN IMMEDIATE`.
    pub fn enqueue_update_rfid_tag(
        &mut self,
        input: EnqueueUpdateRfidTagInput,
    ) -> StorageResult<EnqueuedEntityOperation> {
        validate_expected_version(input.expected_version)?;

        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        require_manage_in_tx(&tx, input.workspace_id)?;

        let (mut existing, pending_create) =
            load_folded_rfid_for_update(&tx, input.workspace_id, input.tag_id)?;
        let mut deps = Vec::new();
        if let Some(op) = pending_create {
            push_unique_dep(&mut deps, op)?;
        }

        let mut changed = false;
        let epc_patch = input.epc.map(|s| require_trimmed(&s, "rfid epc")).transpose()?;
        let tid_patch = clean_optional(input.tid);

        if let Some(ref epc) = epc_patch {
            ensure_epc_available_in_tx(&tx, input.workspace_id, epc, Some(input.tag_id))?;
            existing.epc = epc.clone();
            changed = true;
        }
        if let Some(ref tid) = tid_patch {
            existing.tid = Some(tid.clone());
            changed = true;
        }
        if let Some(tt) = input.tag_type {
            existing.tag_type = tt;
            changed = true;
        }
        if let Some(tg) = input.target_type {
            existing.target_type = tg;
            changed = true;
        }
        if let Some(id) = input.item_id {
            existing.item_id = Some(id);
            changed = true;
        }
        if let Some(id) = input.item_uom_id {
            existing.item_uom_id = Some(id);
            changed = true;
        }
        if let Some(id) = input.batch_id {
            existing.batch_id = Some(id);
            changed = true;
        }
        if let Some(id) = input.location_id {
            existing.location_id = Some(id);
            changed = true;
        }
        if let Some(st) = input.status {
            existing.status = st;
            changed = true;
        }
        if !changed {
            return Err(StorageError::InvalidInput {
                message: "UpdateRfidTag requires at least one modified field".to_string(),
            });
        }

        validate_rfid_target_binding(
            existing.target_type,
            existing.item_id,
            existing.item_uom_id,
            existing.batch_id,
            existing.location_id,
        )?;
        append_rfid_target_deps_in_tx(
            &tx,
            input.workspace_id,
            input.item_id,
            input.location_id,
            &mut deps,
        )?;

        let now = now_rfc3339_utc();
        let payload = UpdateRfidTagPayload {
            tag_id: input.tag_id,
            expected_version: input.expected_version,
            epc: epc_patch,
            tid: tid_patch,
            tag_type: input.tag_type,
            target_type: input.target_type,
            item_id: input.item_id,
            item_uom_id: input.item_uom_id,
            batch_id: input.batch_id,
            location_id: input.location_id,
            status: input.status,
        };
        let intent = EntityUpsertIntent::RfidTag {
            id: existing.id,
            workspace_id: existing.workspace_id,
            epc: existing.epc,
            tid: existing.tid,
            tag_type: existing.tag_type,
            target_type: existing.target_type,
            item_id: existing.item_id,
            item_uom_id: existing.item_uom_id,
            batch_id: existing.batch_id,
            location_id: existing.location_id,
            status: existing.status,
            assigned_at: existing.assigned_at,
            last_seen_at: existing.last_seen_at,
            version: input.expected_version.saturating_add(1),
            updated_at: now.clone(),
        };

        let op_id = insert_outbox_with_intent_in_tx(
            &tx,
            OutboxTarget {
                action: "UpdateRfidTag",
                entity_type: "rfid_tag",
                entity_id: input.tag_id,
                now: &now,
            },
            &payload,
            &deps,
            Some(("entity_upsert", &intent)),
        )?;
        tx.commit()?;
        Ok(EnqueuedEntityOperation {
            operation_id: op_id,
            entity_id: input.tag_id,
            updated_at: now,
        })
    }
}

pub(crate) struct OutboxTarget<'a> {
    pub action: &'a str,
    pub entity_type: &'a str,
    pub entity_id: Uuid,
    pub now: &'a str,
}

pub(crate) fn insert_outbox_with_intent_in_tx<P: Serialize, I: Serialize>(
    tx: &Connection,
    target: OutboxTarget<'_>,
    payload: &P,
    depends_on: &[Uuid],
    intent: Option<(&str, &I)>,
) -> StorageResult<Uuid> {
    validate_depends_on(tx, depends_on)?;
    let operation_id = Uuid::now_v7();
    let payload_json = serde_json::to_string(payload)?;
    let depends_on_json = serde_json::to_string(depends_on)?;
    let status_sql = enum_to_sql(&OutboxStatus::Pending)?;
    let op_str = operation_id.to_string();
    let ent_str = target.entity_id.to_string();

    tx.execute(
        "INSERT INTO sync_outbox (
            operation_id, action, entity_type, entity_id, payload_json,
            depends_on_json, status, error_code, error_message, attempts,
            created_at, updated_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL, NULL, 0, ?8, ?9)",
        params![
            op_str,
            target.action,
            target.entity_type,
            ent_str,
            payload_json,
            depends_on_json,
            status_sql,
            target.now,
            target.now,
        ],
    )?;

    if let Some((intent_kind, intent_val)) = intent {
        let delta_json = serde_json::to_string(intent_val)?;
        tx.execute(
            "INSERT INTO local_intents (
                operation_id, entity_type, entity_id, intent_kind, delta_json, active, occurred_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, 1, ?6)",
            params![
                op_str,
                target.entity_type,
                ent_str,
                intent_kind,
                delta_json,
                target.now
            ],
        )?;
    }

    Ok(operation_id)
}

pub(crate) fn push_unique_dep(deps: &mut Vec<Uuid>, op_id: Uuid) -> StorageResult<()> {
    if !deps.contains(&op_id) {
        if deps.len() >= MAX_OUTBOX_DEPENDS_ON {
            return Err(StorageError::InvalidInput {
                message: format!(
                    "operation dependency chain exceeds {MAX_OUTBOX_DEPENDS_ON} entries"
                ),
            });
        }
        deps.push(op_id);
    }
    Ok(())
}

pub(crate) fn require_manage_in_tx(conn: &Connection, workspace_id: Uuid) -> StorageResult<()> {
    check_bound_workspace_in_tx(conn, workspace_id)?;
    let perms = load_workspace_permissions(conn, workspace_id)?;
    if !perms.can_manage() {
        return Err(StorageError::ForbiddenPermission {
            permission: "inventory_manage",
        });
    }
    Ok(())
}

pub(crate) fn require_use_in_tx(conn: &Connection, workspace_id: Uuid) -> StorageResult<()> {
    check_bound_workspace_in_tx(conn, workspace_id)?;
    let perms = load_workspace_permissions(conn, workspace_id)?;
    if !perms.can_use() {
        return Err(StorageError::ForbiddenPermission {
            permission: "inventory_use",
        });
    }
    Ok(())
}

pub(crate) fn load_active_entity_intents(
    conn: &Connection,
) -> StorageResult<Vec<(Uuid, EntityUpsertIntent)>> {
    let mut stmt = conn.prepare(
        "SELECT o.operation_id, i.delta_json
         FROM local_intents i
         INNER JOIN sync_outbox o ON o.operation_id = i.operation_id
         WHERE i.active = 1 AND i.intent_kind = 'entity_upsert'
         ORDER BY o.created_at ASC, o.operation_id ASC",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (op_raw, delta_raw) = row?;
        let op_id = parse_uuid("local_intents.operation_id", &op_raw)?;
        let intent: EntityUpsertIntent =
            serde_json::from_str(&delta_raw).map_err(|err| StorageError::InvalidStoredData {
                context: "local_intents.entity_upsert",
                detail: err.to_string(),
            })?;
        out.push((op_id, intent));
    }
    Ok(out)
}

pub(crate) fn load_active_batch_status_intents(
    conn: &Connection,
) -> StorageResult<Vec<BatchStatusIntent>> {
    let mut stmt = conn.prepare(
        "SELECT i.delta_json
         FROM local_intents i
         INNER JOIN sync_outbox o ON o.operation_id = i.operation_id
         WHERE i.active = 1 AND i.intent_kind = 'batch_status_change'
         ORDER BY o.created_at ASC, o.operation_id ASC",
    )?;
    let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
    let mut out = Vec::new();
    for row in rows {
        let raw = row?;
        let intent: BatchStatusIntent =
            serde_json::from_str(&raw).map_err(|err| StorageError::InvalidStoredData {
                context: "local_intents.batch_status_change",
                detail: err.to_string(),
            })?;
        out.push(intent);
    }
    Ok(out)
}

/// Resolves whether `entity_id` is currently active in `*_view` or pending in `local_intents`.
///
/// Returns `Ok(None)` when the entity is already active in `*_view` (no `depends_on` needed),
/// or `Ok(Some(pending_op_id))` when it exists only via an active offline `entity_upsert` intent.
pub(crate) fn resolve_active_entity_with_op(
    conn: &Connection,
    table: &'static str,
    workspace_id: Uuid,
    entity_id: Uuid,
) -> StorageResult<Option<Uuid>> {
    let intents = load_active_entity_intents(conn)?;
    let mut latest_status: Option<(Uuid, EntityStatus)> = None;
    for (op_id, intent) in intents {
        match (table, intent) {
            (
                "locations_view",
                EntityUpsertIntent::Location {
                    id,
                    workspace_id: ws,
                    status,
                    ..
                },
            )
            | (
                "suppliers_view",
                EntityUpsertIntent::Supplier {
                    id,
                    workspace_id: ws,
                    status,
                    ..
                },
            ) if ws == workspace_id && id == entity_id => {
                latest_status = Some((op_id, status));
            }
            _ => {}
        }
    }

    let sql = match table {
        "locations_view" => {
            "SELECT status FROM locations_view WHERE workspace_id = ?1 AND id = ?2"
        }
        "suppliers_view" => {
            "SELECT status FROM suppliers_view WHERE workspace_id = ?1 AND id = ?2"
        }
        _ => {
            return Err(StorageError::InvalidInput {
                message: format!("unsupported entity lookup table {table}"),
            });
        }
    };

    let view_status_raw: Option<String> = conn
        .query_row(
            sql,
            params![workspace_id.to_string(), entity_id.to_string()],
            |row| row.get(0),
        )
        .optional()?;
    let in_view = view_status_raw.is_some();
    let view_status = view_status_raw
        .as_deref()
        .map(|s| enum_from_sql::<EntityStatus>(table, s))
        .transpose()?;

    let effective_status = latest_status
        .as_ref()
        .map(|(_, st)| *st)
        .or(view_status);
    match effective_status {
        Some(EntityStatus::Active) => {
            if in_view {
                Ok(None)
            } else {
                Ok(latest_status.map(|(op, _)| op))
            }
        }
        _ => Err(StorageError::NotFound {
            entity: table,
            id: entity_id.to_string(),
        }),
    }
}

/// Resolves active `ItemKind` (from `entity_upsert` intent or `items_view`) and returns an
/// optional pending `CreateItem` `operation_id` when the item is not yet projected into `items_view`.
pub(crate) fn resolve_active_item_with_op(
    conn: &Connection,
    workspace_id: Uuid,
    item_id: Uuid,
) -> StorageResult<(ItemKind, Option<Uuid>)> {
    let intents = load_active_entity_intents(conn)?;
    let mut latest_intent: Option<(Uuid, ItemKind, EntityStatus)> = None;
    for (op_id, intent) in intents {
        if let EntityUpsertIntent::Item { item } = intent
            && item.workspace_id == workspace_id
            && item.id == item_id
        {
            latest_intent = Some((op_id, item.item_kind, item.status));
        }
    }

    let view_row: Option<(String, String)> = conn
        .query_row(
            "SELECT item_kind, status FROM items_view WHERE workspace_id = ?1 AND id = ?2",
            params![workspace_id.to_string(), item_id.to_string()],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let in_view = view_row.is_some();
    let view_parsed = view_row
        .map(|(kind_raw, status_raw)| {
            Ok::<_, StorageError>((
                enum_from_sql::<ItemKind>("items_view.item_kind", &kind_raw)?,
                enum_from_sql::<EntityStatus>("items_view.status", &status_raw)?,
            ))
        })
        .transpose()?;

    match (latest_intent, view_parsed) {
        (Some((op_id, kind, EntityStatus::Active)), _) => {
            Ok((kind, if in_view { None } else { Some(op_id) }))
        }
        (Some((_, _, EntityStatus::Inactive)), _) => Err(StorageError::NotFound {
            entity: "items_view",
            id: item_id.to_string(),
        }),
        (None, Some((kind, EntityStatus::Active))) => Ok((kind, None)),
        _ => Err(StorageError::NotFound {
            entity: "items_view",
            id: item_id.to_string(),
        }),
    }
}

fn require_trimmed(raw: &str, field: &str) -> StorageResult<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(StorageError::InvalidInput {
            message: format!("{field} cannot be blank"),
        });
    }
    Ok(trimmed.to_string())
}

fn clean_optional(raw: Option<String>) -> Option<String> {
    raw.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

fn resolve_client_uuid_v7(id: Option<Uuid>, field: &str) -> StorageResult<Uuid> {
    match id {
        Some(v) => {
            if v.get_version_num() != 7 {
                return Err(StorageError::InvalidInput {
                    message: format!("{field} ({v}) must be UUIDv7"),
                });
            }
            Ok(v)
        }
        None => Ok(Uuid::now_v7()),
    }
}

fn validate_expected_version(expected_version: i64) -> StorageResult<()> {
    if expected_version < 1 {
        return Err(StorageError::InvalidInput {
            message: format!("expected_version must be >= 1, got {expected_version}"),
        });
    }
    Ok(())
}

fn parse_optional_coord(raw: Option<&str>, field: &str) -> StorageResult<Option<f64>> {
    match raw.map(str::trim).filter(|s| !s.is_empty()) {
        None => Ok(None),
        Some(text) => {
            let parsed = text.parse::<f64>().map_err(|_| StorageError::InvalidInput {
                message: format!("{field} must be a valid decimal coordinate, got '{text}'"),
            })?;
            if !parsed.is_finite() {
                return Err(StorageError::InvalidInput {
                    message: format!("{field} must be finite, got '{text}'"),
                });
            }
            Ok(Some(parsed))
        }
    }
}

fn validate_uom_write_list(uoms: &[ItemUomWritePayload]) -> StorageResult<()> {
    if uoms.len() > 32 {
        return Err(StorageError::InvalidInput {
            message: format!("at most 32 UOMs allowed per item, got {}", uoms.len()),
        });
    }
    let mut codes = HashSet::new();
    for u in uoms {
        let code = require_trimmed(&u.uom_code, "uom_code")?;
        let _ = require_trimmed(&u.uom_label, "uom_label")?;
        if u.factor_to_base == 0 || u.factor_to_base > magatzem_core::MAX_BASE_QTY {
            return Err(StorageError::InvalidInput {
                message: format!("uom factor_to_base out of range: {}", u.factor_to_base),
            });
        }
        if !codes.insert(code.to_ascii_lowercase()) {
            return Err(StorageError::InvalidInput {
                message: format!("duplicate uom_code '{code}'"),
            });
        }
    }
    Ok(())
}

fn append_pending_media_dep_in_tx(
    conn: &Connection,
    deps: &mut Vec<Uuid>,
    media_id: Uuid,
) -> StorageResult<()> {
    let status_raw: Option<String> = conn
        .query_row(
            "SELECT upload_status FROM media_cache_queue WHERE media_id = ?1",
            params![media_id.to_string()],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(raw) = status_raw {
        let status: MediaUploadStatus = enum_from_sql("media_cache_queue.upload_status", &raw)?;
        if !matches!(
            status,
            MediaUploadStatus::Confirmed | MediaUploadStatus::CachedOnly
        ) {
            push_unique_dep(deps, media_id)?;
        }
    }
    Ok(())
}

fn load_folded_location_for_update(
    conn: &Connection,
    workspace_id: Uuid,
    location_id: Uuid,
) -> StorageResult<(LocationProjection, Option<Uuid>)> {
    let mut in_view: Option<LocationProjection> = None;
    if let Some(row) = conn
        .query_row(
            "SELECT parent_id, name, code, location_type, location_role, qr_token, rfid_epc, map_x, map_y, status, version, updated_at
             FROM locations_view
             WHERE workspace_id = ?1 AND id = ?2",
            params![workspace_id.to_string(), location_id.to_string()],
            |r| {
                Ok((
                    r.get::<_, Option<String>>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, Option<String>>(6)?,
                    r.get::<_, Option<f64>>(7)?,
                    r.get::<_, Option<f64>>(8)?,
                    r.get::<_, String>(9)?,
                    r.get::<_, i64>(10)?,
                    r.get::<_, String>(11)?,
                ))
            },
        )
        .optional()?
    {
        in_view = Some(LocationProjection {
            id: location_id,
            workspace_id,
            parent_id: row.0.as_deref().map(|s| parse_uuid("locations_view.parent_id", s)).transpose()?,
            name: row.1,
            code: row.2,
            location_type: enum_from_sql("locations_view.location_type", &row.3)?,
            location_role: enum_from_sql("locations_view.location_role", &row.4)?,
            qr_token: row.5,
            rfid_epc: row.6,
            map_x: row.7,
            map_y: row.8,
            status: enum_from_sql("locations_view.status", &row.9)?,
            version: row.10,
            updated_at: row.11,
        });
    }

    let mut latest: Option<(Uuid, LocationProjection)> = None;
    for (op_id, intent) in load_active_entity_intents(conn)? {
        if let EntityUpsertIntent::Location {
            id,
            workspace_id: ws,
            parent_id,
            name,
            code,
            location_type,
            location_role,
            qr_token,
            rfid_epc,
            map_x,
            map_y,
            status,
            version,
            updated_at,
        } = intent
            && ws == workspace_id
            && id == location_id
        {
            latest = Some((
                op_id,
                LocationProjection {
                    id,
                    workspace_id: ws,
                    parent_id,
                    name,
                    code,
                    location_type,
                    location_role,
                    qr_token,
                    rfid_epc,
                    map_x,
                    map_y,
                    status,
                    version,
                    updated_at,
                },
            ));
        }
    }

    match (latest, in_view) {
        (Some((op_id, loc)), _) => Ok((loc, Some(op_id))),
        (None, Some(loc)) => Ok((loc, None)),
        (None, None) => Err(StorageError::NotFound {
            entity: "locations_view",
            id: location_id.to_string(),
        }),
    }
}

const MAX_LOCATION_DEPTH: usize = 64;

fn clean_optional_patch(raw: Option<Option<String>>) -> Option<Option<String>> {
    raw.map(clean_optional)
}

fn clean_optional_decimal_money(
    raw: Option<String>,
    field: &str,
    positive_only: bool,
) -> StorageResult<Option<String>> {
    let Some(val) = raw else {
        return Ok(None);
    };
    normalize_decimal_money(&val, field, positive_only)
        .map_err(|message| StorageError::InvalidInput { message })
}

fn clean_optional_money_patch(
    raw: Option<Option<String>>,
    field: &str,
    positive_only: bool,
) -> StorageResult<Option<Option<String>>> {
    raw.map(|inner| clean_optional_decimal_money(inner, field, positive_only))
        .transpose()
}

fn clean_optional_currency(raw: Option<String>) -> StorageResult<Option<String>> {
    let Some(val) = clean_optional(raw) else {
        return Ok(None);
    };
    let upper = val.to_ascii_uppercase();
    if upper.len() != 3 || !upper.chars().all(|ch| ch.is_ascii_uppercase()) {
        return Err(StorageError::InvalidInput {
            message: format!("La moneda «{val}» debe ser un código ISO-4217 de 3 letras (ej. EUR)."),
        });
    }
    Ok(Some(upper))
}

fn clean_optional_currency_patch(
    raw: Option<Option<String>>,
) -> StorageResult<Option<Option<String>>> {
    raw.map(clean_optional_currency).transpose()
}

fn validate_item_money_currency_coherence(
    ordering_cost: Option<&str>,
    holding_cost_annual: Option<&str>,
    last_unit_cost: Option<&str>,
    last_sale_price: Option<&str>,
    currency: Option<&str>,
) -> StorageResult<()> {
    let has_money = ordering_cost.is_some()
        || holding_cost_annual.is_some()
        || last_unit_cost.is_some()
        || last_sale_price.is_some();
    match (has_money, currency.is_some()) {
        (true, true) | (false, false) => Ok(()),
        (true, false) => Err(StorageError::InvalidInput {
            message: "Debes indicar una moneda ISO-4217 (ej. EUR) cuando informas costos o precios."
                .to_string(),
        }),
        (false, true) => Err(StorageError::InvalidInput {
            message: "No puedes guardar una moneda sin al menos un costo o precio.".to_string(),
        }),
    }
}

fn find_latest_pending_category_op_in_tx(
    conn: &Connection,
    workspace_id: Uuid,
    category_name: &str,
) -> StorageResult<Option<Uuid>> {
    let norm = category_name.trim().to_lowercase();
    if norm.is_empty() {
        return Ok(None);
    }
    let mut latest = None;
    for (op_id, intent) in load_active_entity_intents(conn)? {
        if let EntityUpsertIntent::Category {
            workspace_id: ws,
            name,
            renamed_from,
            ..
        } = intent
            && ws == workspace_id
        {
            let matches_current = name.trim().to_lowercase() == norm;
            let matches_old = renamed_from
                .as_deref()
                .is_some_and(|old| old.trim().to_lowercase() == norm);
            if matches_current || matches_old {
                latest = Some(op_id);
            }
        }
    }
    Ok(latest)
}

fn ensure_location_hierarchy_valid_in_tx(
    conn: &Connection,
    workspace_id: Uuid,
    moving_location_id: Option<Uuid>,
    new_parent_id: Uuid,
) -> StorageResult<()> {
    let all = crate::queries::load_folded_locations(conn, workspace_id)?;
    let mut parent_map: HashMap<Uuid, Option<Uuid>> = HashMap::with_capacity(all.len());
    let mut children_map: HashMap<Uuid, Vec<Uuid>> = HashMap::new();
    for loc in all {
        parent_map.insert(loc.id, loc.parent_id);
        if let Some(pid) = loc.parent_id {
            children_map.entry(pid).or_default().push(loc.id);
        }
    }

    let mut ancestor_depth = 0usize;
    let mut seen = HashSet::new();
    let mut cursor = Some(new_parent_id);
    while let Some(cur) = cursor {
        if moving_location_id == Some(cur) || !seen.insert(cur) {
            return Err(StorageError::InvalidInput {
                message: "La ubicación padre seleccionada crearía un ciclo en la jerarquía."
                    .to_string(),
            });
        }
        ancestor_depth += 1;
        if ancestor_depth >= MAX_LOCATION_DEPTH {
            return Err(StorageError::InvalidInput {
                message: format!(
                    "La jerarquía de ubicaciones excede la profundidad máxima permitida ({MAX_LOCATION_DEPTH})."
                ),
            });
        }
        cursor = parent_map.get(&cur).copied().flatten();
    }

    let mut subtree_height = 0usize;
    if let Some(moving_id) = moving_location_id {
        let mut visited = HashSet::new();
        let mut stack = vec![(moving_id, 0usize)];
        while let Some((node, height)) = stack.pop() {
            if !visited.insert(node) {
                continue;
            }
            if height > subtree_height {
                subtree_height = height;
            }
            if let Some(kids) = children_map.get(&node) {
                for &kid in kids {
                    if !visited.contains(&kid) {
                        stack.push((kid, height + 1));
                    }
                }
            }
        }
    }

    if ancestor_depth + 1 + subtree_height > MAX_LOCATION_DEPTH {
        return Err(StorageError::InvalidInput {
            message: format!(
                "La jerarquía de ubicaciones excede la profundidad máxima permitida ({MAX_LOCATION_DEPTH})."
            ),
        });
    }
    Ok(())
}

fn load_folded_category_for_update(
    conn: &Connection,
    workspace_id: Uuid,
    category_id: Uuid,
) -> StorageResult<(CategoryProjection, Option<Uuid>)> {
    let in_view = conn
        .query_row(
            "SELECT name, status, version, created_at, updated_at
             FROM categories_view
             WHERE workspace_id = ?1 AND id = ?2",
            params![workspace_id.to_string(), category_id.to_string()],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                ))
            },
        )
        .optional()?
        .map(|row| {
            Ok::<_, StorageError>(CategoryProjection {
                id: category_id,
                workspace_id,
                name: row.0,
                status: enum_from_sql("categories_view.status", &row.1)?,
                version: row.2,
                created_at: row.3,
                updated_at: row.4,
            })
        })
        .transpose()?;

    let mut latest: Option<(Uuid, CategoryProjection)> = None;
    for (op_id, intent) in load_active_entity_intents(conn)? {
        if let EntityUpsertIntent::Category {
            id,
            workspace_id: ws,
            name,
            status,
            version,
            created_at,
            updated_at,
            ..
        } = intent
            && ws == workspace_id
            && id == category_id
        {
            latest = Some((
                op_id,
                CategoryProjection {
                    id,
                    workspace_id: ws,
                    name,
                    status,
                    version,
                    created_at,
                    updated_at,
                },
            ));
        }
    }

    match (latest, in_view) {
        (Some((op_id, cat)), _) => Ok((cat, Some(op_id))),
        (None, Some(cat)) => Ok((cat, None)),
        (None, None) => Err(StorageError::NotFound {
            entity: "categories_view",
            id: category_id.to_string(),
        }),
    }
}

fn load_folded_supplier_for_update(
    conn: &Connection,
    workspace_id: Uuid,
    supplier_id: Uuid,
) -> StorageResult<(SupplierProjection, Option<Uuid>)> {
    let in_view = conn
        .query_row(
            "SELECT name, phone_code, phone, email, avg_lead_time_days, notes, status, version, updated_at
             FROM suppliers_view
             WHERE workspace_id = ?1 AND id = ?2",
            params![workspace_id.to_string(), supplier_id.to_string()],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, Option<i32>>(4)?,
                    r.get::<_, Option<String>>(5)?,
                    r.get::<_, String>(6)?,
                    r.get::<_, i64>(7)?,
                    r.get::<_, String>(8)?,
                ))
            },
        )
        .optional()?
        .map(|row| {
            Ok::<_, StorageError>(SupplierProjection {
                id: supplier_id,
                workspace_id,
                name: row.0,
                phone_code: row.1,
                phone: row.2,
                email: row.3,
                avg_lead_time_days: row.4,
                notes: row.5,
                status: enum_from_sql("suppliers_view.status", &row.6)?,
                version: row.7,
                updated_at: row.8,
            })
        })
        .transpose()?;

    let mut latest: Option<(Uuid, SupplierProjection)> = None;
    for (op_id, intent) in load_active_entity_intents(conn)? {
        if let EntityUpsertIntent::Supplier {
            id,
            workspace_id: ws,
            name,
            phone_code,
            phone,
            email,
            avg_lead_time_days,
            notes,
            status,
            version,
            updated_at,
        } = intent
            && ws == workspace_id
            && id == supplier_id
        {
            latest = Some((
                op_id,
                SupplierProjection {
                    id,
                    workspace_id: ws,
                    name,
                    phone_code,
                    phone,
                    email,
                    avg_lead_time_days,
                    notes,
                    status,
                    version,
                    updated_at,
                },
            ));
        }
    }

    match (latest, in_view) {
        (Some((op_id, sup)), _) => Ok((sup, Some(op_id))),
        (None, Some(sup)) => Ok((sup, None)),
        (None, None) => Err(StorageError::NotFound {
            entity: "suppliers_view",
            id: supplier_id.to_string(),
        }),
    }
}

fn load_folded_item_for_update(
    conn: &Connection,
    workspace_id: Uuid,
    item_id: Uuid,
) -> StorageResult<(ItemProjection, Vec<ItemUomIntentRecord>, Option<Uuid>)> {
    let view_item = conn
        .query_row(
            "SELECT sku, barcode, qr_token, name, photo_media_id, template_item_code,
                    item_kind, category, custom_attributes_json, base_unit, pack_size_note,
                    min_stock, par_level, safety_stock_days, ordering_cost, holding_cost_annual,
                    preferred_supplier_id, default_location_id, asset_status, maintenance_notes,
                    next_maintenance_date, last_unit_cost, last_sale_price, currency, notes,
                    status, version, updated_at
             FROM items_view
             WHERE workspace_id = ?1 AND id = ?2",
            params![workspace_id.to_string(), item_id.to_string()],
            |r| {
                Ok((
                    r.get::<_, Option<String>>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, Option<String>>(4)?,
                    r.get::<_, Option<String>>(5)?,
                    r.get::<_, String>(6)?,
                    r.get::<_, String>(7)?,
                    r.get::<_, String>(8)?,
                    r.get::<_, String>(9)?,
                    r.get::<_, Option<String>>(10)?,
                    r.get::<_, i64>(11)?,
                    r.get::<_, i64>(12)?,
                    r.get::<_, i64>(13)?,
                    r.get::<_, Option<String>>(14)?,
                    r.get::<_, Option<String>>(15)?,
                    r.get::<_, Option<String>>(16)?,
                    r.get::<_, Option<String>>(17)?,
                    r.get::<_, Option<String>>(18)?,
                    r.get::<_, Option<String>>(19)?,
                    r.get::<_, Option<String>>(20)?,
                    r.get::<_, Option<String>>(21)?,
                    r.get::<_, Option<String>>(22)?,
                    r.get::<_, Option<String>>(23)?,
                    r.get::<_, Option<String>>(24)?,
                    r.get::<_, String>(25)?,
                    r.get::<_, i64>(26)?,
                    r.get::<_, String>(27)?,
                ))
            },
        )
        .optional()?
        .map(|row| {
            let thresholds = StockThresholds::new(
                crate::db::parse_base_qty("items_view.min_stock", row.11)?,
                crate::db::parse_base_qty("items_view.par_level", row.12)?,
            )?;
            Ok::<_, StorageError>(ItemProjection {
                id: item_id,
                workspace_id,
                sku: row.0,
                barcode: row.1,
                qr_token: row.2,
                name: row.3,
                photo_media_id: row.4.as_deref().map(|s| parse_uuid("items_view.photo_media_id", s)).transpose()?,
                template_item_code: row.5,
                item_kind: enum_from_sql("items_view.item_kind", &row.6)?,
                category: row.7,
                custom_attributes_json: row.8,
                base_unit: enum_from_sql("items_view.base_unit", &row.9)?,
                pack_size_note: row.10,
                thresholds,
                safety_stock_days: crate::db::parse_base_qty("items_view.safety_stock_days", row.13)?,
                ordering_cost: row.14,
                holding_cost_annual: row.15,
                preferred_supplier_id: row.16.as_deref().map(|s| parse_uuid("items_view.preferred_supplier_id", s)).transpose()?,
                default_location_id: row.17.as_deref().map(|s| parse_uuid("items_view.default_location_id", s)).transpose()?,
                asset_status: row.18.as_deref().map(|s| enum_from_sql("items_view.asset_status", s)).transpose()?,
                maintenance_notes: row.19,
                next_maintenance_date: row.20.as_deref().map(|s| NaiveDate::parse_from_str(s, "%Y-%m-%d").map_err(|e| StorageError::InvalidStoredData { context: "items_view.next_maintenance_date", detail: e.to_string() })).transpose()?,
                last_unit_cost: row.21,
                last_sale_price: row.22,
                currency: row.23,
                notes: row.24,
                status: enum_from_sql("items_view.status", &row.25)?,
                version: row.26,
                updated_at: row.27,
            })
        })
        .transpose()?;

    let mut latest_op_id: Option<Uuid> = None;
    let mut folded_item: Option<ItemProjection> = view_item;
    let mut uom_map: HashMap<Uuid, ItemUomIntentRecord> = HashMap::new();
    let mut uom_stmt = conn.prepare(
        "SELECT id, uom_code, uom_label, factor_to_base, barcode, usage_role, version, updated_at
         FROM item_uoms_view
         WHERE workspace_id = ?1 AND item_id = ?2",
    )?;
    let uom_rows = uom_stmt.query_map(params![workspace_id.to_string(), item_id.to_string()], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, i64>(3)?,
            r.get::<_, Option<String>>(4)?,
            r.get::<_, String>(5)?,
            r.get::<_, i64>(6)?,
            r.get::<_, String>(7)?,
        ))
    })?;
    for r in uom_rows {
        let row = r?;
        let uom_id = parse_uuid("item_uoms_view.id", &row.0)?;
        uom_map.insert(
            uom_id,
            ItemUomIntentRecord {
                id: uom_id,
                workspace_id,
                item_id,
                uom_code: row.1,
                uom_label: row.2,
                factor_to_base: crate::db::parse_base_qty("item_uoms_view.factor_to_base", row.3)?,
                barcode: row.4,
                usage_role: enum_from_sql("item_uoms_view.usage_role", &row.5)?,
                version: row.6,
                updated_at: row.7,
            },
        );
    }

    for (op_id, intent) in load_active_entity_intents(conn)? {
        match intent {
            EntityUpsertIntent::Item { item }
                if item.workspace_id == workspace_id && item.id == item_id =>
            {
                let rec = *item;
                latest_op_id = Some(op_id);
                folded_item = Some(ItemProjection {
                    id: rec.id,
                    workspace_id: rec.workspace_id,
                    sku: rec.sku,
                    barcode: rec.barcode,
                    qr_token: rec.qr_token,
                    name: rec.name,
                    photo_media_id: rec.photo_media_id,
                    template_item_code: rec.template_item_code,
                    item_kind: rec.item_kind,
                    category: rec.category,
                    custom_attributes_json: rec.custom_attributes_json,
                    base_unit: rec.base_unit,
                    pack_size_note: rec.pack_size_note,
                    thresholds: StockThresholds::new(rec.min_stock, rec.par_level)?,
                    safety_stock_days: rec.safety_stock_days,
                    ordering_cost: rec.ordering_cost,
                    holding_cost_annual: rec.holding_cost_annual,
                    preferred_supplier_id: rec.preferred_supplier_id,
                    default_location_id: rec.default_location_id,
                    asset_status: rec.asset_status,
                    maintenance_notes: rec.maintenance_notes,
                    next_maintenance_date: rec.next_maintenance_date,
                    last_unit_cost: rec.last_unit_cost,
                    last_sale_price: rec.last_sale_price,
                    currency: rec.currency,
                    notes: rec.notes,
                    status: rec.status,
                    version: rec.version,
                    updated_at: rec.updated_at,
                });
                if rec.uoms_replaced || !rec.uoms.is_empty() {
                    uom_map.clear();
                    for u in rec.uoms {
                        uom_map.insert(u.id, u);
                    }
                }
            }
            EntityUpsertIntent::ItemUom { uom }
                if uom.workspace_id == workspace_id && uom.item_id == item_id =>
            {
                uom_map.insert(uom.id, uom);
            }
            EntityUpsertIntent::Category {
                workspace_id: ws,
                name,
                renamed_from: Some(old),
                ..
            } if ws == workspace_id => {
                if let Some(ref mut item) = folded_item
                    && item.category.trim().to_lowercase() == old.trim().to_lowercase()
                {
                    item.category = name;
                    item.version = item.version.saturating_add(1);
                    latest_op_id = Some(op_id);
                }
            }
            _ => {}
        }
    }

    // Apply pending AssetStatusChange stock_delta intents (parity with load_folded_items_map).
    if let Some(ref mut item) = folded_item {
        let mut delta_stmt = conn.prepare(
            "SELECT i.delta_json FROM local_intents i
             INNER JOIN sync_outbox o ON o.operation_id = i.operation_id
             WHERE i.active = 1 AND i.intent_kind = 'stock_delta'
             ORDER BY o.created_at ASC, o.operation_id ASC",
        )?;
        let delta_rows = delta_stmt.query_map([], |r| r.get::<_, String>(0))?;
        for raw in delta_rows {
            let intent: crate::outbox::StockDeltaIntent = serde_json::from_str(&raw?)?;
            if intent.workspace_id == workspace_id
                && intent.item_id == item_id
                && intent.movement_kind == magatzem_core::MovementKind::AssetStatusChange
                && let Some(new_status) = intent.new_asset_status
            {
                item.asset_status = Some(new_status);
            }
        }
    }

    match folded_item {
        Some(item) => Ok((item, uom_map.into_values().collect(), latest_op_id)),
        None => Err(StorageError::NotFound {
            entity: "items_view",
            id: item_id.to_string(),
        }),
    }
}

fn load_folded_batch_in_tx(
    conn: &Connection,
    workspace_id: Uuid,
    batch_id: Uuid,
) -> StorageResult<BatchProjection> {
    let row = conn
        .query_row(
            "SELECT item_id, location_id, batch_code, expires_at, qty_remaining, status, quarantine_reason, version, updated_at
             FROM batches_view
             WHERE workspace_id = ?1 AND id = ?2",
            params![workspace_id.to_string(), batch_id.to_string()],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, Option<String>>(6)?,
                    r.get::<_, i64>(7)?,
                    r.get::<_, String>(8)?,
                ))
            },
        )
        .optional()?
        .ok_or_else(|| StorageError::NotFound {
            entity: "batches_view",
            id: batch_id.to_string(),
        })?;

    let mut batch = BatchProjection {
        id: batch_id,
        workspace_id,
        item_id: parse_uuid("batches_view.item_id", &row.0)?,
        location_id: parse_uuid("batches_view.location_id", &row.1)?,
        batch_code: row.2,
        expires_at: NaiveDate::parse_from_str(&row.3, "%Y-%m-%d").map_err(|err| {
            StorageError::InvalidStoredData {
                context: "batches_view.expires_at",
                detail: err.to_string(),
            }
        })?,
        qty_remaining: crate::db::parse_base_qty("batches_view.qty_remaining", row.4)?,
        status: enum_from_sql("batches_view.status", &row.5)?,
        quarantine_reason: row.6,
        version: row.7,
        updated_at: row.8,
    };

    for intent in load_active_batch_status_intents(conn)? {
        if intent.workspace_id == workspace_id && intent.batch_id == batch_id {
            batch.status = intent.status;
            batch.quarantine_reason = intent.quarantine_reason;
        }
    }
    Ok(batch)
}

fn validate_rfid_target_binding(
    target_type: RfidTargetType,
    item_id: Option<Uuid>,
    item_uom_id: Option<Uuid>,
    batch_id: Option<Uuid>,
    location_id: Option<Uuid>,
) -> StorageResult<()> {
    let valid = match target_type {
        RfidTargetType::ItemUnit | RfidTargetType::ReusableAsset => {
            item_id.is_some() && item_uom_id.is_none() && batch_id.is_none()
        }
        RfidTargetType::ItemUomPack => item_id.is_some() && item_uom_id.is_some(),
        RfidTargetType::Batch => item_id.is_some() && batch_id.is_some(),
        RfidTargetType::Location => location_id.is_some() && item_id.is_none(),
    };
    if !valid {
        return Err(StorageError::InvalidInput {
            message: format!("invalid RFID target references for target_type {target_type:?}"),
        });
    }
    Ok(())
}

fn ensure_epc_available_in_tx(
    conn: &Connection,
    workspace_id: Uuid,
    epc: &str,
    excluding_tag_id: Option<Uuid>,
) -> StorageResult<()> {
    let normalized = epc.trim().to_ascii_uppercase();
    let mut stmt = conn.prepare(
        "SELECT id, epc FROM rfid_tags_view WHERE workspace_id = ?1",
    )?;
    let rows = stmt.query_map(params![workspace_id.to_string()], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
    })?;
    for row in rows {
        let (id_raw, existing_epc) = row?;
        let existing_id = parse_uuid("rfid_tags_view.id", &id_raw)?;
        if Some(existing_id) != excluding_tag_id
            && existing_epc.trim().to_ascii_uppercase() == normalized
        {
            return Err(StorageError::InvalidInput {
                message: format!("DUPLICATE_EPC: RFID EPC '{epc}' is already assigned"),
            });
        }
    }
    for (_op_id, intent) in load_active_entity_intents(conn)? {
        if let EntityUpsertIntent::RfidTag {
            id,
            workspace_id: ws,
            epc: pending_epc,
            ..
        } = intent
            && ws == workspace_id
            && Some(id) != excluding_tag_id
            && pending_epc.trim().to_ascii_uppercase() == normalized
        {
            return Err(StorageError::InvalidInput {
                message: format!("DUPLICATE_EPC: RFID EPC '{epc}' is already queued locally"),
            });
        }
    }
    Ok(())
}

fn append_rfid_target_deps_in_tx(
    conn: &Connection,
    workspace_id: Uuid,
    item_id: Option<Uuid>,
    location_id: Option<Uuid>,
    deps: &mut Vec<Uuid>,
) -> StorageResult<()> {
    if let Some(iid) = item_id {
        let (_kind, item_op) = resolve_active_item_with_op(conn, workspace_id, iid)?;
        if let Some(op) = item_op {
            push_unique_dep(deps, op)?;
        }
    }
    if let Some(lid) = location_id
        && let Some(op) = resolve_active_entity_with_op(conn, "locations_view", workspace_id, lid)?
    {
        push_unique_dep(deps, op)?;
    }
    Ok(())
}

fn load_folded_rfid_for_update(
    conn: &Connection,
    workspace_id: Uuid,
    tag_id: Uuid,
) -> StorageResult<(RfidTagProjection, Option<Uuid>)> {
    let view_tag = conn
        .query_row(
            "SELECT epc, tid, tag_type, target_type, item_id, item_uom_id, batch_id, location_id, status, assigned_at, last_seen_at, version, updated_at
             FROM rfid_tags_view
             WHERE workspace_id = ?1 AND id = ?2",
            params![workspace_id.to_string(), tag_id.to_string()],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, Option<String>>(4)?,
                    r.get::<_, Option<String>>(5)?,
                    r.get::<_, Option<String>>(6)?,
                    r.get::<_, Option<String>>(7)?,
                    r.get::<_, String>(8)?,
                    r.get::<_, String>(9)?,
                    r.get::<_, Option<String>>(10)?,
                    r.get::<_, i64>(11)?,
                    r.get::<_, String>(12)?,
                ))
            },
        )
        .optional()?
        .map(|row| {
            Ok::<_, StorageError>(RfidTagProjection {
                id: tag_id,
                workspace_id,
                epc: row.0,
                tid: row.1,
                tag_type: enum_from_sql("rfid_tags_view.tag_type", &row.2)?,
                target_type: enum_from_sql("rfid_tags_view.target_type", &row.3)?,
                item_id: row.4.as_deref().map(|s| parse_uuid("rfid_tags_view.item_id", s)).transpose()?,
                item_uom_id: row.5.as_deref().map(|s| parse_uuid("rfid_tags_view.item_uom_id", s)).transpose()?,
                batch_id: row.6.as_deref().map(|s| parse_uuid("rfid_tags_view.batch_id", s)).transpose()?,
                location_id: row.7.as_deref().map(|s| parse_uuid("rfid_tags_view.location_id", s)).transpose()?,
                status: enum_from_sql("rfid_tags_view.status", &row.8)?,
                assigned_at: row.9,
                last_seen_at: row.10,
                version: row.11,
                updated_at: row.12,
            })
        })
        .transpose()?;

    let mut latest: Option<(Uuid, RfidTagProjection)> = None;
    for (op_id, intent) in load_active_entity_intents(conn)? {
        if let EntityUpsertIntent::RfidTag {
            id,
            workspace_id: ws,
            epc,
            tid,
            tag_type,
            target_type,
            item_id,
            item_uom_id,
            batch_id,
            location_id,
            status,
            assigned_at,
            last_seen_at,
            version,
            updated_at,
        } = intent
            && ws == workspace_id
            && id == tag_id
        {
            latest = Some((
                op_id,
                RfidTagProjection {
                    id,
                    workspace_id: ws,
                    epc,
                    tid,
                    tag_type,
                    target_type,
                    item_id,
                    item_uom_id,
                    batch_id,
                    location_id,
                    status,
                    assigned_at,
                    last_seen_at,
                    version,
                    updated_at,
                },
            ));
        }
    }

    match (latest, view_tag) {
        (Some((op_id, tag)), _) => Ok((tag, Some(op_id))),
        (None, Some(tag)) => Ok((tag, None)),
        (None, None) => Err(StorageError::NotFound {
            entity: "rfid_tags_view",
            id: tag_id.to_string(),
        }),
    }
}

/// Wire line payload nested inside `SubmitCycleCount` (`CycleCountLineInput`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CycleCountLineInputPayload {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<Uuid>,
    pub item_id: Uuid,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location_id: Option<Uuid>,
    pub counted_qty: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capture_method: Option<CaptureMethod>,
}

/// Wire payload for `SubmitCycleCount` (`SyncSubmitCycleCountPayload`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubmitCycleCountPayload {
    pub cycle_count_id: Uuid,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub abc_scope: Option<CycleCountAbcScope>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub lines: Vec<CycleCountLineInputPayload>,
}

/// Wire payload for `CreateIncident` (`SyncCreateIncidentPayload`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateIncidentPayload {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<Uuid>,
    pub incident_type: IncidentType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restock_order_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scan_session_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unknown_epc: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub photo_media_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
}

/// Wire payload for `ResolveIncident` (`SyncResolveIncidentPayload`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolveIncidentPayload {
    pub incident_id: Uuid,
    pub status: IncidentStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolution_note: Option<String>,
}

/// Signed delta per `(item_id, location_id)` persisted in `cycle_count_submit` local intent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CycleCountLineDelta {
    pub item_id: Uuid,
    pub location_id: Uuid,
    pub delta: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CycleCountSubmitIntent {
    workspace_id: Uuid,
    cycle_count_id: Uuid,
    deltas: Vec<CycleCountLineDelta>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct IncidentUpsertIntent {
    pub incident: IncidentProjection,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct IncidentResolveIntent {
    pub workspace_id: Uuid,
    pub incident_id: Uuid,
    pub status: IncidentStatus,
    pub notes: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolution_note: Option<String>,
    pub resolved_at: String,
}

/// Single counted item input passed to [`Storage::enqueue_submit_cycle_count`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EnqueueCycleCountLineInput {
    pub id: Option<Uuid>,
    pub item_id: Uuid,
    pub location_id: Option<Uuid>,
    pub counted_qty: u32,
    pub capture_method: Option<CaptureMethod>,
}

/// Input to atomically validate and enqueue a `SubmitCycleCount` offline operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnqueueSubmitCycleCountInput {
    pub workspace_id: Uuid,
    pub cycle_count_id: Option<Uuid>,
    pub location_id: Option<Uuid>,
    pub abc_scope: Option<CycleCountAbcScope>,
    pub reason: Option<String>,
    pub lines: Vec<EnqueueCycleCountLineInput>,
}

/// Input to atomically enqueue a `CreateIncident` offline operation (with optional local photo).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnqueueCreateIncidentInput {
    pub workspace_id: Uuid,
    pub id: Option<Uuid>,
    pub incident_type: IncidentType,
    pub item_id: Option<Uuid>,
    pub batch_id: Option<Uuid>,
    pub location_id: Option<Uuid>,
    pub restock_order_id: Option<Uuid>,
    pub scan_session_id: Option<Uuid>,
    pub unknown_epc: Option<String>,
    pub photo_media_id: Option<Uuid>,
    pub notes: Option<String>,
}

/// Input to atomically enqueue a `ResolveIncident` offline operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnqueueResolveIncidentInput {
    pub workspace_id: Uuid,
    pub incident_id: Uuid,
    pub status: IncidentStatus,
    pub resolution_note: Option<String>,
}

impl Storage {
    /// Atomically evaluates all lines via [`magatzem_core::evaluate_cycle_count_line`], aborts cleanly
    /// with [`StorageError::BatchRequiredForPositiveAdjustment`] if any `ExpirableConsumable` line has
    /// `counted_qty > folded_qty`, and enqueues `SubmitCycleCount` + `cycle_count_submit` inside `BEGIN IMMEDIATE`.
    pub fn enqueue_submit_cycle_count(
        &mut self,
        input: EnqueueSubmitCycleCountInput,
    ) -> StorageResult<EnqueuedEntityOperation> {
        if input.lines.is_empty() {
            return Err(StorageError::InvalidInput {
                message: "SubmitCycleCount requires at least one counted line".to_string(),
            });
        }
        let cycle_count_id = resolve_client_uuid_v7(input.cycle_count_id, "cycle_count_id")?;
        let reason = clean_optional(input.reason);
        if let Some(ref r) = reason
            && r.chars().count() > 500
        {
            return Err(StorageError::InvalidInput {
                message: "cycle count reason exceeds 500 characters".to_string(),
            });
        }

        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        require_use_in_tx(&tx, input.workspace_id)?;

        let mut deps = Vec::new();
        if let Some(session_loc) = input.location_id
            && let Some(op) =
                resolve_active_entity_with_op(&tx, "locations_view", input.workspace_id, session_loc)?
        {
            push_unique_dep(&mut deps, op)?;
        }

        let mut seen_pairs: HashSet<(Uuid, Uuid)> = HashSet::with_capacity(input.lines.len());
        let mut wire_lines = Vec::with_capacity(input.lines.len());
        let mut deltas = Vec::new();

        for line in input.lines {
            let line_id = line
                .id
                .map(|id| resolve_client_uuid_v7(Some(id), "cycle_count line id"))
                .transpose()?;
            let effective_loc = line.location_id.or(input.location_id).ok_or_else(|| {
                StorageError::InvalidInput {
                    message: "cycle count line requires location_id or session location_id"
                        .to_string(),
                }
            })?;
            if !seen_pairs.insert((line.item_id, effective_loc)) {
                return Err(StorageError::InvalidInput {
                    message: format!(
                        "duplicate cycle count line for item {} at location {}",
                        line.item_id, effective_loc
                    ),
                });
            }

            let (item_kind, item_op) =
                resolve_active_item_with_op(&tx, input.workspace_id, line.item_id)?;
            if let Some(op) = item_op {
                push_unique_dep(&mut deps, op)?;
            }
            if let Some(op) =
                resolve_active_entity_with_op(&tx, "locations_view", input.workspace_id, effective_loc)?
            {
                push_unique_dep(&mut deps, op)?;
            }

            let (_, _, system_qty) =
                read_folded_balance_parts(&tx, input.workspace_id, line.item_id, effective_loc)?;
            let eval = evaluate_cycle_count_line(
                item_kind,
                i64::from(system_qty),
                i64::from(line.counted_qty),
            )
            .map_err(|err| StorageError::InvalidInput {
                message: err.to_string(),
            })?;

            if eval.requires_batch_intake() {
                return Err(StorageError::BatchRequiredForPositiveAdjustment {
                    item_id: line.item_id,
                    location_id: effective_loc,
                });
            }
            if eval.delta() != 0 {
                deltas.push(CycleCountLineDelta {
                    item_id: line.item_id,
                    location_id: effective_loc,
                    delta: eval.delta(),
                });
            }

            wire_lines.push(CycleCountLineInputPayload {
                id: line_id,
                item_id: line.item_id,
                location_id: Some(effective_loc),
                counted_qty: line.counted_qty,
                capture_method: line.capture_method,
            });
        }

        let now = now_rfc3339_utc();
        let payload = SubmitCycleCountPayload {
            cycle_count_id,
            location_id: input.location_id,
            abc_scope: input.abc_scope,
            reason,
            lines: wire_lines,
        };
        let intent = CycleCountSubmitIntent {
            workspace_id: input.workspace_id,
            cycle_count_id,
            deltas,
        };

        let op_id = insert_outbox_with_intent_in_tx(
            &tx,
            OutboxTarget {
                action: "SubmitCycleCount",
                entity_type: "cycle_count",
                entity_id: cycle_count_id,
                now: &now,
            },
            &payload,
            &deps,
            Some(("cycle_count_submit", &intent)),
        )?;
        tx.commit()?;
        Ok(EnqueuedEntityOperation {
            operation_id: op_id,
            entity_id: cycle_count_id,
            updated_at: now,
        })
    }

    /// Atomically enqueues `CreateIncident` + `incident_upsert` inside `BEGIN IMMEDIATE`,
    /// auto-chaining any pending `media_cache_queue` upload and offline item/location creations.
    pub fn enqueue_create_incident(
        &mut self,
        input: EnqueueCreateIncidentInput,
    ) -> StorageResult<EnqueuedEntityOperation> {
        let incident_id = resolve_client_uuid_v7(input.id, "incident id")?;
        let unknown_epc = clean_optional(input.unknown_epc);
        let notes = clean_optional(input.notes);
        if let Some(ref n) = notes
            && n.chars().count() > 2000
        {
            return Err(StorageError::InvalidInput {
                message: "incident notes exceed 2000 characters".to_string(),
            });
        }

        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        require_use_in_tx(&tx, input.workspace_id)?;

        let mut deps = Vec::new();
        if let Some(item_id) = input.item_id {
            let (_kind, item_op) = resolve_active_item_with_op(&tx, input.workspace_id, item_id)?;
            if let Some(op) = item_op {
                push_unique_dep(&mut deps, op)?;
            }
        }
        if let Some(loc_id) = input.location_id
            && let Some(op) =
                resolve_active_entity_with_op(&tx, "locations_view", input.workspace_id, loc_id)?
        {
            push_unique_dep(&mut deps, op)?;
        }
        if let Some(media_id) = input.photo_media_id {
            append_pending_media_dep_in_tx(&tx, &mut deps, media_id)?;
        }

        let now = now_rfc3339_utc();
        let payload = CreateIncidentPayload {
            id: Some(incident_id),
            incident_type: input.incident_type,
            item_id: input.item_id,
            batch_id: input.batch_id,
            location_id: input.location_id,
            restock_order_id: input.restock_order_id,
            scan_session_id: input.scan_session_id,
            unknown_epc: unknown_epc.clone(),
            photo_media_id: input.photo_media_id,
            notes: notes.clone(),
        };
        let intent = IncidentUpsertIntent {
            incident: IncidentProjection {
                id: incident_id,
                workspace_id: input.workspace_id,
                incident_type: input.incident_type,
                item_id: input.item_id,
                location_id: input.location_id,
                restock_order_id: input.restock_order_id,
                batch_id: input.batch_id,
                scan_session_id: input.scan_session_id,
                unknown_epc,
                photo_media_id: input.photo_media_id,
                notes,
                resolution_note: None,
                status: IncidentStatus::Open,
                actor_user_id: None,
                resolved_by_user_id: None,
                created_at: now.clone(),
                resolved_at: None,
            },
        };

        let op_id = insert_outbox_with_intent_in_tx(
            &tx,
            OutboxTarget {
                action: "CreateIncident",
                entity_type: "incident",
                entity_id: incident_id,
                now: &now,
            },
            &payload,
            &deps,
            Some(("incident_upsert", &intent)),
        )?;
        tx.commit()?;
        Ok(EnqueuedEntityOperation {
            operation_id: op_id,
            entity_id: incident_id,
            updated_at: now,
        })
    }

    /// Atomically enqueues `ResolveIncident` + `incident_resolve` inside `BEGIN IMMEDIATE`.
    pub fn enqueue_resolve_incident(
        &mut self,
        input: EnqueueResolveIncidentInput,
    ) -> StorageResult<EnqueuedEntityOperation> {
        if !matches!(
            input.status,
            IncidentStatus::Resolved | IncidentStatus::Dismissed
        ) {
            return Err(StorageError::InvalidInput {
                message: "ResolveIncident requires status 'resolved' or 'dismissed'".to_string(),
            });
        }
        let resolution_note = clean_optional(input.resolution_note);
        if let Some(ref note) = resolution_note
            && note.chars().count() > 2000
        {
            return Err(StorageError::InvalidInput {
                message: "La nota de resolución no puede superar 2000 caracteres.".to_string(),
            });
        }

        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        require_manage_in_tx(&tx, input.workspace_id)?;

        let mut deps = Vec::new();
        let view_status_raw: Option<String> = tx
            .query_row(
                "SELECT status FROM incidents_view WHERE workspace_id = ?1 AND id = ?2",
                params![input.workspace_id.to_string(), input.incident_id.to_string()],
                |r| r.get(0),
            )
            .optional()?;
        let mut current_status: Option<IncidentStatus> = view_status_raw
            .as_deref()
            .map(|raw| enum_from_sql("incidents_view.status", raw))
            .transpose()?;

        for (op_id, intent) in load_active_incident_upsert_intents(&tx)? {
            if intent.incident.workspace_id == input.workspace_id
                && intent.incident.id == input.incident_id
            {
                current_status = Some(intent.incident.status);
                if view_status_raw.is_none() {
                    push_unique_dep(&mut deps, op_id)?;
                }
            }
        }
        for (op_id, recv) in load_active_restock_receive_intents_with_ops(&tx)? {
            if recv.workspace_id == input.workspace_id
                && let Some(disc) = recv.discrepancies.iter().find(|d| d.id == input.incident_id)
            {
                current_status = Some(disc.status);
                if view_status_raw.is_none() {
                    push_unique_dep(&mut deps, op_id)?;
                }
            }
        }
        for res in load_active_incident_resolve_intents(&tx)? {
            if res.workspace_id == input.workspace_id && res.incident_id == input.incident_id {
                current_status = Some(res.status);
            }
        }

        let Some(status_now) = current_status else {
            return Err(StorageError::NotFound {
                entity: "incidents_view",
                id: input.incident_id.to_string(),
            });
        };
        if status_now != IncidentStatus::Open {
            return Err(StorageError::InvalidInput {
                message: format!("incident {} is already closed", input.incident_id),
            });
        }

        let now = now_rfc3339_utc();
        let payload = ResolveIncidentPayload {
            incident_id: input.incident_id,
            status: input.status,
            notes: None,
            resolution_note: resolution_note.clone(),
        };
        let intent = IncidentResolveIntent {
            workspace_id: input.workspace_id,
            incident_id: input.incident_id,
            status: input.status,
            notes: None,
            resolution_note,
            resolved_at: now.clone(),
        };
        let op_id = insert_outbox_with_intent_in_tx(
            &tx,
            OutboxTarget {
                action: "ResolveIncident",
                entity_type: "incident",
                entity_id: input.incident_id,
                now: &now,
            },
            &payload,
            &deps,
            Some(("incident_resolve", &intent)),
        )?;
        tx.commit()?;
        Ok(EnqueuedEntityOperation {
            operation_id: op_id,
            entity_id: input.incident_id,
            updated_at: now,
        })
    }
}

pub(crate) fn load_cycle_count_submit_deltas(
    conn: &Connection,
    workspace_id: Uuid,
) -> StorageResult<Vec<CycleCountLineDelta>> {
    let mut stmt = conn.prepare(
        "SELECT i.delta_json
         FROM local_intents i
         INNER JOIN sync_outbox o ON o.operation_id = i.operation_id
         WHERE i.active = 1 AND i.intent_kind = 'cycle_count_submit'
         ORDER BY o.created_at ASC, o.operation_id ASC",
    )?;
    let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
    let mut out = Vec::new();
    for raw in rows {
        let intent: CycleCountSubmitIntent =
            serde_json::from_str(&raw?).map_err(|err| StorageError::InvalidStoredData {
                context: "local_intents.delta_json",
                detail: err.to_string(),
            })?;
        if intent.workspace_id == workspace_id {
            out.extend(intent.deltas);
        }
    }
    Ok(out)
}

pub(crate) fn load_active_incident_upsert_intents(
    conn: &Connection,
) -> StorageResult<Vec<(Uuid, IncidentUpsertIntent)>> {
    let mut stmt = conn.prepare(
        "SELECT o.operation_id, i.delta_json
         FROM local_intents i
         INNER JOIN sync_outbox o ON o.operation_id = i.operation_id
         WHERE i.active = 1 AND i.intent_kind = 'incident_upsert'
         ORDER BY o.created_at ASC, o.operation_id ASC",
    )?;
    let rows = stmt.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))?;
    let mut out = Vec::new();
    for r in rows {
        let (op_raw, json_raw) = r?;
        let op_id = parse_uuid("sync_outbox.operation_id", &op_raw)?;
        let intent: IncidentUpsertIntent =
            serde_json::from_str(&json_raw).map_err(|err| StorageError::InvalidStoredData {
                context: "local_intents.delta_json",
                detail: err.to_string(),
            })?;
        out.push((op_id, intent));
    }
    Ok(out)
}

pub(crate) fn load_active_incident_resolve_intents(
    conn: &Connection,
) -> StorageResult<Vec<IncidentResolveIntent>> {
    let mut stmt = conn.prepare(
        "SELECT i.delta_json
         FROM local_intents i
         INNER JOIN sync_outbox o ON o.operation_id = i.operation_id
         WHERE i.active = 1 AND i.intent_kind = 'incident_resolve'
         ORDER BY o.created_at ASC, o.operation_id ASC",
    )?;
    let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
    let mut out = Vec::new();
    for r in rows {
        let intent: IncidentResolveIntent =
            serde_json::from_str(&r?).map_err(|err| StorageError::InvalidStoredData {
                context: "local_intents.delta_json",
                detail: err.to_string(),
            })?;
        out.push(intent);
    }
    Ok(out)
}

/// Nested item input in `UpsertRestockOrder` (`RestockOrderItemInput` in `schemas.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RestockOrderItemInputPayload {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<Uuid>,
    pub item_id: Uuid,
    pub requested_qty: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destination_location_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit_cost: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub currency: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<NaiveDate>,
}

/// Wire payload for `UpsertRestockOrder` (`SyncUpsertRestockOrderPayload`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpsertRestockOrderPayload {
    pub order_id: Uuid,
    #[serde(default, skip_serializing_if = "Option::is_none", with = "double_option")]
    pub supplier_id: Option<Option<Uuid>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blind_receiving: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none", with = "double_option")]
    pub notes: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<RestockOrderStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_version: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub items: Option<Vec<RestockOrderItemInputPayload>>,
}

/// Wire payload for `SendRestockOrder` (`SyncSendRestockOrderPayload`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SendRestockOrderPayload {
    pub order_id: Uuid,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_version: Option<i64>,
}

/// Receive line input nested in `ReceiveRestockOrder` (`ReceiveRestockLineInput` in `schemas.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReceiveRestockLineInputPayload {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order_item_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destination_location_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub counted_qty: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub received_qty: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<NaiveDate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit_cost: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub currency: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capture_method: Option<CaptureMethod>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discrepancy_incident_id: Option<Uuid>,
}

/// Wire payload for `ReceiveRestockOrder` (`SyncReceiveRestockOrderPayload`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReceiveRestockOrderPayload {
    pub order_id: Uuid,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_version: Option<i64>,
    pub lines: Vec<ReceiveRestockLineInputPayload>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RestockOrderUpsertIntent {
    pub order: RestockOrderProjection,
    pub items: Option<Vec<RestockOrderItemProjection>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RestockReceiveBatchRecord {
    pub item_id: Uuid,
    pub location_id: Uuid,
    pub batch_code: String,
    pub expires_at: NaiveDate,
    pub qty: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RestockReceiveItemReceipt {
    pub order_item_id: Uuid,
    pub counted_qty: u32,
    pub received_qty: u32,
    pub discrepancy_qty: i32,
    pub destination_location_id: Uuid,
    pub unit_cost: Option<String>,
    pub currency: Option<String>,
    pub batch_code: Option<String>,
    pub expires_at: Option<NaiveDate>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RestockReceiveIntent {
    pub workspace_id: Uuid,
    pub order_id: Uuid,
    pub received_at: String,
    pub line_receipts: Vec<RestockReceiveItemReceipt>,
    pub stock_deltas: Vec<CycleCountLineDelta>,
    pub new_batches: Vec<RestockReceiveBatchRecord>,
    pub discrepancies: Vec<IncidentProjection>,
}

/// Line item input for creating or updating a restock order offline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnqueueRestockOrderItemInput {
    pub id: Option<Uuid>,
    pub item_id: Uuid,
    pub requested_qty: u32,
    pub destination_location_id: Option<Uuid>,
    pub unit_cost: Option<String>,
    pub currency: Option<String>,
    pub batch_code: Option<String>,
    pub expires_at: Option<NaiveDate>,
}

/// Input to atomically create, edit, or cancel a restock order (`UpsertRestockOrder`).
/// Nullable fields `supplier_id` and `notes` use tri-state semantics (`None` = unchanged,
/// `Some(None)` = clear to `null`, `Some(Some(v))` = set value).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnqueueUpsertRestockOrderInput {
    pub workspace_id: Uuid,
    pub order_id: Option<Uuid>,
    pub supplier_id: Option<Option<Uuid>>,
    pub blind_receiving: Option<bool>,
    pub notes: Option<Option<String>>,
    pub status: Option<RestockOrderStatus>,
    pub expected_version: Option<i64>,
    pub items: Option<Vec<EnqueueRestockOrderItemInput>>,
}

/// Input to mark a draft restock order as sent (`SendRestockOrder`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EnqueueSendRestockOrderInput {
    pub workspace_id: Uuid,
    pub order_id: Uuid,
    pub expected_version: Option<i64>,
}

/// Single counted receiving line passed to [`Storage::enqueue_receive_restock_order`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnqueueReceiveRestockLineInput {
    pub order_item_id: Option<Uuid>,
    pub item_id: Option<Uuid>,
    pub destination_location_id: Option<Uuid>,
    pub counted_qty: u32,
    pub batch_code: Option<String>,
    pub expires_at: Option<NaiveDate>,
    pub unit_cost: Option<String>,
    pub currency: Option<String>,
    pub capture_method: Option<CaptureMethod>,
}

/// Input to receive (blind or standard) a `sent`/`receiving` restock order offline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnqueueReceiveRestockOrderInput {
    pub workspace_id: Uuid,
    pub order_id: Uuid,
    pub expected_version: Option<i64>,
    pub lines: Vec<EnqueueReceiveRestockLineInput>,
}

impl Storage {
    /// Atomically creates or updates an offline restock order draft (`UpsertRestockOrder`)
    /// inside `BEGIN IMMEDIATE`, auto-chaining offline supplier/item/location dependencies.
    pub fn enqueue_upsert_restock_order(
        &mut self,
        input: EnqueueUpsertRestockOrderInput,
    ) -> StorageResult<EnqueuedEntityOperation> {
        let order_id = resolve_client_uuid_v7(input.order_id, "restock order_id")?;
        if let Some(ev) = input.expected_version {
            validate_expected_version(ev)?;
        }
        if let Some(st) = input.status
            && !matches!(st, RestockOrderStatus::Draft | RestockOrderStatus::Cancelled)
        {
            return Err(StorageError::InvalidInput {
                message: format!(
                    "UpsertRestockOrder solo admite estado 'draft' o 'cancelled' (recibido {st:?})."
                ),
            });
        }
        let notes_patch = clean_optional_patch(input.notes);
        if let Some(Some(ref n)) = notes_patch
            && n.len() > 2000
        {
            return Err(StorageError::InvalidInput {
                message: "Las notas del pedido de reposición no pueden superar 2000 bytes."
                    .to_string(),
            });
        }

        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        require_manage_in_tx(&tx, input.workspace_id)?;

        let existing = load_folded_restock_orders(&tx, input.workspace_id)?
            .into_iter()
            .find(|o| o.order.id == order_id);

        let mut deps = Vec::new();
        if let Some(ref ex) = existing {
            let Some(ev) = input.expected_version else {
                return Err(StorageError::InvalidInput {
                    message: "Falta expectedVersion para actualizar el pedido de reposición."
                        .to_string(),
                });
            };
            if ev != ex.order.version {
                return Err(StorageError::InvalidInput {
                    message: format!(
                        "Versión desactualizada del pedido (recibida {ev}, actual {}). Recarga e intenta de nuevo.",
                        ex.order.version
                    ),
                });
            }
            match ex.order.status {
                RestockOrderStatus::Draft => {}
                RestockOrderStatus::Sent => {
                    let is_cancel_only = input.status == Some(RestockOrderStatus::Cancelled)
                        && input.supplier_id.is_none()
                        && input.blind_receiving.is_none()
                        && notes_patch.is_none()
                        && input.items.is_none();
                    if !is_cancel_only {
                        return Err(StorageError::InvalidInput {
                            message: "Un pedido enviado solo puede cancelarse (sin modificar líneas ni proveedor)."
                                .to_string(),
                        });
                    }
                }
                _ => {
                    return Err(StorageError::InvalidInput {
                        message: format!(
                            "El pedido de reposición {order_id} ya no es editable ni cancelable."
                        ),
                    });
                }
            }
            if let Some(&last_op) = ex.pending_ops.last() {
                push_unique_dep(&mut deps, last_op)?;
            }
        } else {
            if input.expected_version.is_some() {
                return Err(StorageError::InvalidInput {
                    message: "No se debe enviar expectedVersion al crear un pedido de reposición."
                        .to_string(),
                });
            }
            if input.status == Some(RestockOrderStatus::Cancelled) {
                return Err(StorageError::InvalidInput {
                    message: "No se puede crear un pedido de reposición ya cancelado."
                        .to_string(),
                });
            }
            if input.items.is_none() {
                return Err(StorageError::InvalidInput {
                    message: "Debes incluir al menos un artículo para crear un pedido de reposición."
                        .to_string(),
                });
            }
        }

        let effective_supplier = match input.supplier_id {
            Some(sup_opt) => sup_opt,
            None => existing.as_ref().and_then(|e| e.order.supplier_id),
        };
        if let Some(Some(sup_id)) = input.supplier_id
            && let Some(op) =
                resolve_active_entity_with_op(&tx, "suppliers_view", input.workspace_id, sup_id)?
        {
            push_unique_dep(&mut deps, op)?;
        }

        let now = now_rfc3339_utc();
        let mut wire_items = None;
        let mut intent_items = None;
        if let Some(raw_items) = input.items {
            if raw_items.is_empty() {
                return Err(StorageError::InvalidInput {
                    message: "restock order items list cannot be empty".to_string(),
                });
            }
            let mut seen_items = HashSet::with_capacity(raw_items.len());
            let mut w_list = Vec::with_capacity(raw_items.len());
            let mut i_list = Vec::with_capacity(raw_items.len());
            for item in raw_items {
                if item.requested_qty == 0 || item.requested_qty > MAX_BASE_QTY {
                    return Err(StorageError::InvalidInput {
                        message: format!(
                            "requested_qty must be in 1..={MAX_BASE_QTY}, got {}",
                            item.requested_qty
                        ),
                    });
                }
                if !seen_items.insert(item.item_id) {
                    return Err(StorageError::InvalidInput {
                        message: format!("duplicate item {} in restock order", item.item_id),
                    });
                }
                let (_kind, item_op) =
                    resolve_active_item_with_op(&tx, input.workspace_id, item.item_id)?;
                if let Some(op) = item_op {
                    push_unique_dep(&mut deps, op)?;
                }
                if let Some(loc_id) = item.destination_location_id
                    && let Some(op) = resolve_active_entity_with_op(
                        &tx,
                        "locations_view",
                        input.workspace_id,
                        loc_id,
                    )?
                {
                    push_unique_dep(&mut deps, op)?;
                }
                let (unit_cost, currency) =
                    validate_optional_cost_currency(item.unit_cost, item.currency)?;
                let line_id = resolve_client_uuid_v7(item.id, "restock order item id")?;
                let batch_code = clean_optional(item.batch_code);
                if let Some(ref bc) = batch_code
                    && bc.len() > 64
                {
                    return Err(StorageError::InvalidInput {
                        message: "El código de lote no puede superar 64 bytes.".to_string(),
                    });
                }
                if batch_code.is_some() != item.expires_at.is_some() {
                    return Err(StorageError::InvalidInput {
                        message: "batch_code y expires_at deben enviarse juntos o ambos vacíos."
                            .to_string(),
                    });
                }

                w_list.push(RestockOrderItemInputPayload {
                    id: Some(line_id),
                    item_id: item.item_id,
                    requested_qty: item.requested_qty,
                    destination_location_id: item.destination_location_id,
                    unit_cost: unit_cost.clone(),
                    currency: currency.clone(),
                    batch_code: batch_code.clone(),
                    expires_at: item.expires_at,
                });
                i_list.push(RestockOrderItemProjection {
                    id: line_id,
                    workspace_id: input.workspace_id,
                    order_id,
                    item_id: item.item_id,
                    destination_location_id: item.destination_location_id,
                    requested_qty: item.requested_qty,
                    counted_qty: None,
                    received_qty: 0,
                    discrepancy_qty: None,
                    unit_cost,
                    currency,
                    batch_code,
                    expires_at: item.expires_at,
                });
            }
            wire_items = Some(w_list);
            intent_items = Some(i_list);
        }

        let next_status = input
            .status
            .or_else(|| existing.as_ref().map(|e| e.order.status))
            .unwrap_or(RestockOrderStatus::Draft);
        let next_blind = input
            .blind_receiving
            .or_else(|| existing.as_ref().map(|e| e.order.blind_receiving))
            .unwrap_or(true);
        let next_notes = match notes_patch {
            Some(ref inner) => inner.clone(),
            None => existing.as_ref().and_then(|e| e.order.notes.clone()),
        };
        let next_version = existing.as_ref().map_or(1, |e| {
            input
                .expected_version
                .unwrap_or(e.order.version)
                .max(e.order.version)
                .saturating_add(1)
        });

        let payload = UpsertRestockOrderPayload {
            order_id,
            supplier_id: input.supplier_id,
            blind_receiving: input.blind_receiving,
            notes: notes_patch,
            status: input.status,
            expected_version: input.expected_version,
            items: wire_items,
        };
        let intent = RestockOrderUpsertIntent {
            order: RestockOrderProjection {
                id: order_id,
                workspace_id: input.workspace_id,
                supplier_id: effective_supplier,
                status: next_status,
                blind_receiving: next_blind,
                notes: next_notes,
                ordered_at: existing.as_ref().and_then(|e| e.order.ordered_at.clone()),
                received_at: None,
                created_by_user_id: existing.as_ref().and_then(|e| e.order.created_by_user_id),
                version: next_version,
                updated_at: now.clone(),
            },
            items: intent_items,
        };

        let op_id = insert_outbox_with_intent_in_tx(
            &tx,
            OutboxTarget {
                action: "UpsertRestockOrder",
                entity_type: "restock_order",
                entity_id: order_id,
                now: &now,
            },
            &payload,
            &deps,
            Some(("restock_order_upsert", &intent)),
        )?;
        tx.commit()?;
        Ok(EnqueuedEntityOperation {
            operation_id: op_id,
            entity_id: order_id,
            updated_at: now,
        })
    }

    /// Atomically transitions a draft restock order to `sent` (`SendRestockOrder`) inside `BEGIN IMMEDIATE`.
    pub fn enqueue_send_restock_order(
        &mut self,
        input: EnqueueSendRestockOrderInput,
    ) -> StorageResult<EnqueuedEntityOperation> {
        if let Some(ev) = input.expected_version {
            validate_expected_version(ev)?;
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        require_manage_in_tx(&tx, input.workspace_id)?;

        let existing = load_folded_restock_orders(&tx, input.workspace_id)?
            .into_iter()
            .find(|o| o.order.id == input.order_id)
            .ok_or_else(|| StorageError::NotFound {
                entity: "restock_orders_view",
                id: input.order_id.to_string(),
            })?;
        if existing.order.status != RestockOrderStatus::Draft {
            return Err(StorageError::InvalidInput {
                message: format!("restock order {} must be in draft status to send", input.order_id),
            });
        }
        if existing.items.is_empty() {
            return Err(StorageError::InvalidInput {
                message: format!("restock order {} has no items to send", input.order_id),
            });
        }

        let mut deps = Vec::new();
        if let Some(&last_op) = existing.pending_ops.last() {
            push_unique_dep(&mut deps, last_op)?;
        }

        let now = now_rfc3339_utc();
        let payload = SendRestockOrderPayload {
            order_id: input.order_id,
            expected_version: input.expected_version,
        };
        let mut updated_order = existing.order;
        updated_order.status = RestockOrderStatus::Sent;
        updated_order.ordered_at = Some(now.clone());
        updated_order.version = updated_order.version.saturating_add(1);
        updated_order.updated_at = now.clone();
        let intent = RestockOrderUpsertIntent {
            order: updated_order,
            items: None,
        };

        let op_id = insert_outbox_with_intent_in_tx(
            &tx,
            OutboxTarget {
                action: "SendRestockOrder",
                entity_type: "restock_order",
                entity_id: input.order_id,
                now: &now,
            },
            &payload,
            &deps,
            Some(("restock_order_upsert", &intent)),
        )?;
        tx.commit()?;
        Ok(EnqueuedEntityOperation {
            operation_id: op_id,
            entity_id: input.order_id,
            updated_at: now,
        })
    }

    /// Atomically enqueues `ReceiveRestockOrder` + `restock_receive` inside `BEGIN IMMEDIATE`.
    ///
    /// Enforces `Sent | Receiving` order status, `batch_code` + `expires_at` on `ExpirableConsumable`
    /// positive intake lines, and folds stock deltas, new batches, and optimistic `quantity_mismatch`
    /// discrepancies locally without emitting a duplicate `CreateIncident` outbox row (the server
    /// automatically creates `quantity_mismatch` incidents inside `RestockService.ReceiveTx`).
    pub fn enqueue_receive_restock_order(
        &mut self,
        input: EnqueueReceiveRestockOrderInput,
    ) -> StorageResult<EnqueuedEntityOperation> {
        if let Some(ev) = input.expected_version {
            validate_expected_version(ev)?;
        }
        if input.lines.is_empty() {
            return Err(StorageError::InvalidInput {
                message: "ReceiveRestockOrder requires at least one line".to_string(),
            });
        }

        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        require_use_in_tx(&tx, input.workspace_id)?;

        let existing = load_folded_restock_orders(&tx, input.workspace_id)?
            .into_iter()
            .find(|o| o.order.id == input.order_id)
            .ok_or_else(|| StorageError::NotFound {
                entity: "restock_orders_view",
                id: input.order_id.to_string(),
            })?;
        if !matches!(
            existing.order.status,
            RestockOrderStatus::Sent | RestockOrderStatus::Receiving
        ) {
            return Err(StorageError::InvalidInput {
                message: format!(
                    "only sent or receiving restock orders can be received (got {:?})",
                    existing.order.status
                ),
            });
        }
        if existing.items.is_empty() {
            return Err(StorageError::InvalidInput {
                message: format!("restock order {} has no items to receive", input.order_id),
            });
        }

        let mut deps = Vec::new();
        if let Some(&last_op) = existing.pending_ops.last() {
            push_unique_dep(&mut deps, last_op)?;
        }

        let folded_items = crate::queries::load_folded_items_map(&tx, input.workspace_id)?;
        let now = now_rfc3339_utc();
        let mut seen_order_items = HashSet::with_capacity(input.lines.len());
        let mut wire_lines = Vec::with_capacity(input.lines.len());
        let mut line_receipts = Vec::with_capacity(input.lines.len());
        let mut stock_deltas = Vec::new();
        let mut new_batches = Vec::new();
        let mut discrepancies = Vec::new();

        for line in input.lines {
            if line.counted_qty > MAX_BASE_QTY {
                return Err(StorageError::InvalidInput {
                    message: format!("counted_qty {} exceeds MAX_BASE_QTY", line.counted_qty),
                });
            }
            let order_item = match (line.order_item_id, line.item_id) {
                (Some(oi_id), _) => existing
                    .items
                    .iter()
                    .find(|oi| oi.id == oi_id)
                    .ok_or_else(|| StorageError::NotFound {
                        entity: "restock_order_items_view",
                        id: oi_id.to_string(),
                    })?,
                (None, Some(it_id)) => existing
                    .items
                    .iter()
                    .find(|oi| oi.item_id == it_id)
                    .ok_or_else(|| StorageError::NotFound {
                        entity: "restock_order_items_view",
                        id: it_id.to_string(),
                    })?,
                (None, None) => {
                    return Err(StorageError::InvalidInput {
                        message: "receive line requires order_item_id or item_id".to_string(),
                    });
                }
            };
            if !seen_order_items.insert(order_item.id) {
                return Err(StorageError::InvalidInput {
                    message: format!("duplicate receive line for order_item {}", order_item.id),
                });
            }

            let item_meta = folded_items.get(&order_item.item_id).ok_or_else(|| {
                StorageError::NotFound {
                    entity: "items_view",
                    id: order_item.item_id.to_string(),
                }
            })?;
            let dest_loc = line
                .destination_location_id
                .or(order_item.destination_location_id)
                .or(item_meta.default_location_id)
                .ok_or_else(|| StorageError::InvalidInput {
                    message: format!(
                        "receive line for item {} requires destination_location_id",
                        order_item.item_id
                    ),
                })?;

            if let Some(op) =
                resolve_active_entity_with_op(&tx, "locations_view", input.workspace_id, dest_loc)?
            {
                push_unique_dep(&mut deps, op)?;
            }

            let (unit_cost, currency) = validate_optional_cost_currency(
                line.unit_cost.or_else(|| order_item.unit_cost.clone()),
                line.currency.or_else(|| order_item.currency.clone()),
            )?;
            let batch_code = clean_optional(line.batch_code.or_else(|| order_item.batch_code.clone()));
            let expires_at = line.expires_at.or(order_item.expires_at);

            if line.counted_qty > 0 && item_meta.item_kind == ItemKind::ExpirableConsumable {
                let Some(ref code) = batch_code else {
                    return Err(StorageError::BatchRequiredForPositiveAdjustment {
                        item_id: order_item.item_id,
                        location_id: dest_loc,
                    });
                };
                let Some(exp) = expires_at else {
                    return Err(StorageError::BatchRequiredForPositiveAdjustment {
                        item_id: order_item.item_id,
                        location_id: dest_loc,
                    });
                };
                new_batches.push(RestockReceiveBatchRecord {
                    item_id: order_item.item_id,
                    location_id: dest_loc,
                    batch_code: code.clone(),
                    expires_at: exp,
                    qty: line.counted_qty,
                });
            }

            if line.counted_qty > 0 {
                let (_, _, current_qty) = read_folded_balance_parts(
                    &tx,
                    input.workspace_id,
                    order_item.item_id,
                    dest_loc,
                )?;
                let resulting = i64::from(current_qty) + i64::from(line.counted_qty);
                if resulting > i64::from(MAX_BASE_QTY) {
                    return Err(StorageError::QuantityOverflow {
                        item_id: order_item.item_id,
                        location_id: dest_loc,
                        resulting_qty: resulting,
                    });
                }
                stock_deltas.push(CycleCountLineDelta {
                    item_id: order_item.item_id,
                    location_id: dest_loc,
                    delta: i64::from(line.counted_qty),
                });
            }

            let discrepancy = i32::try_from(line.counted_qty).unwrap_or(i32::MAX)
                - i32::try_from(order_item.requested_qty).unwrap_or(i32::MAX);
            let discrepancy_incident_id = if discrepancy != 0 {
                let inc_id = Uuid::now_v7();
                let prefix = if existing.order.blind_receiving {
                    "Recepción a ciegas"
                } else {
                    "Recepción de reposición"
                };
                discrepancies.push(IncidentProjection {
                    id: inc_id,
                    workspace_id: input.workspace_id,
                    incident_type: IncidentType::QuantityMismatch,
                    item_id: Some(order_item.item_id),
                    location_id: Some(dest_loc),
                    restock_order_id: Some(input.order_id),
                    batch_id: None,
                    scan_session_id: None,
                    unknown_epc: None,
                    photo_media_id: None,
                    notes: Some(format!(
                        "{prefix}: diferencia de cantidad (contado {} vs solicitado {}, diferencia {:+}).",
                        line.counted_qty, order_item.requested_qty, discrepancy
                    )),
                    resolution_note: None,
                    status: IncidentStatus::Open,
                    actor_user_id: None,
                    resolved_by_user_id: None,
                    created_at: now.clone(),
                    resolved_at: None,
                });
                Some(inc_id)
            } else {
                None
            };

            let line_op_id = Uuid::now_v7();
            wire_lines.push(ReceiveRestockLineInputPayload {
                order_item_id: Some(order_item.id),
                item_id: Some(order_item.item_id),
                destination_location_id: Some(dest_loc),
                counted_qty: Some(line.counted_qty),
                received_qty: None,
                batch_code: batch_code.clone(),
                expires_at,
                unit_cost: unit_cost.clone(),
                currency: currency.clone(),
                capture_method: line.capture_method,
                operation_id: Some(line_op_id),
                discrepancy_incident_id,
            });
            line_receipts.push(RestockReceiveItemReceipt {
                order_item_id: order_item.id,
                counted_qty: line.counted_qty,
                received_qty: line.counted_qty,
                discrepancy_qty: discrepancy,
                destination_location_id: dest_loc,
                unit_cost,
                currency,
                batch_code,
                expires_at,
            });
        }

        let payload = ReceiveRestockOrderPayload {
            order_id: input.order_id,
            expected_version: input.expected_version,
            lines: wire_lines,
        };
        let intent = RestockReceiveIntent {
            workspace_id: input.workspace_id,
            order_id: input.order_id,
            received_at: now.clone(),
            line_receipts,
            stock_deltas,
            new_batches,
            discrepancies,
        };

        let op_id = insert_outbox_with_intent_in_tx(
            &tx,
            OutboxTarget {
                action: "ReceiveRestockOrder",
                entity_type: "restock_order",
                entity_id: input.order_id,
                now: &now,
            },
            &payload,
            &deps,
            Some(("restock_receive", &intent)),
        )?;
        tx.commit()?;
        Ok(EnqueuedEntityOperation {
            operation_id: op_id,
            entity_id: input.order_id,
            updated_at: now,
        })
    }
}

pub(crate) struct FoldedRestockOrderInternal {
    pub order: RestockOrderProjection,
    pub items: Vec<RestockOrderItemProjection>,
    pub pending_ops: Vec<Uuid>,
}

pub(crate) fn load_folded_restock_orders(
    conn: &Connection,
    workspace_id: Uuid,
) -> StorageResult<Vec<FoldedRestockOrderInternal>> {
    use std::collections::HashMap;

    let mut orders: HashMap<Uuid, RestockOrderProjection> = HashMap::new();
    let mut items_by_order: HashMap<Uuid, Vec<RestockOrderItemProjection>> = HashMap::new();
    let mut ops_by_order: HashMap<Uuid, Vec<Uuid>> = HashMap::new();

    let mut o_stmt = conn.prepare(
        "SELECT id, supplier_id, status, blind_receiving, notes, ordered_at,
                received_at, created_by_user_id, version, updated_at
         FROM restock_orders_view
         WHERE workspace_id = ?1",
    )?;
    let o_rows = o_stmt.query_map(params![workspace_id.to_string()], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, Option<String>>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, i64>(3)?,
            r.get::<_, Option<String>>(4)?,
            r.get::<_, Option<String>>(5)?,
            r.get::<_, Option<String>>(6)?,
            r.get::<_, Option<String>>(7)?,
            r.get::<_, i64>(8)?,
            r.get::<_, String>(9)?,
        ))
    })?;
    for r in o_rows {
        let row = r?;
        let id = parse_uuid("restock_orders_view.id", &row.0)?;
        orders.insert(
            id,
            RestockOrderProjection {
                id,
                workspace_id,
                supplier_id: row.1.as_deref().map(|s| parse_uuid("restock_orders_view.supplier_id", s)).transpose()?,
                status: enum_from_sql("restock_orders_view.status", &row.2)?,
                blind_receiving: row.3 != 0,
                notes: row.4,
                ordered_at: row.5,
                received_at: row.6,
                created_by_user_id: row.7.as_deref().map(|s| parse_uuid("restock_orders_view.created_by_user_id", s)).transpose()?,
                version: row.8,
                updated_at: row.9,
            },
        );
    }

    let mut i_stmt = conn.prepare(
        "SELECT id, order_id, item_id, destination_location_id, requested_qty, counted_qty,
                received_qty, discrepancy_qty, unit_cost, currency, batch_code, expires_at
         FROM restock_order_items_view
         WHERE workspace_id = ?1",
    )?;
    let i_rows = i_stmt.query_map(params![workspace_id.to_string()], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, Option<String>>(3)?,
            r.get::<_, i64>(4)?,
            r.get::<_, Option<i64>>(5)?,
            r.get::<_, i64>(6)?,
            r.get::<_, Option<i32>>(7)?,
            r.get::<_, Option<String>>(8)?,
            r.get::<_, Option<String>>(9)?,
            r.get::<_, Option<String>>(10)?,
            r.get::<_, Option<String>>(11)?,
        ))
    })?;
    for r in i_rows {
        let row = r?;
        let id = parse_uuid("restock_order_items_view.id", &row.0)?;
        let order_id = parse_uuid("restock_order_items_view.order_id", &row.1)?;
        let item_id = parse_uuid("restock_order_items_view.item_id", &row.2)?;
        let expires_at = row
            .11
            .as_deref()
            .map(|d| {
                NaiveDate::parse_from_str(d, "%Y-%m-%d").map_err(|err| {
                    StorageError::InvalidStoredData {
                        context: "restock_order_items_view.expires_at",
                        detail: err.to_string(),
                    }
                })
            })
            .transpose()?;
        items_by_order.entry(order_id).or_default().push(RestockOrderItemProjection {
            id,
            workspace_id,
            order_id,
            item_id,
            destination_location_id: row.3.as_deref().map(|s| parse_uuid("restock_order_items_view.destination_location_id", s)).transpose()?,
            requested_qty: u32::try_from(row.4).unwrap_or(0),
            counted_qty: row.5.and_then(|v| u32::try_from(v).ok()),
            received_qty: u32::try_from(row.6).unwrap_or(0),
            discrepancy_qty: row.7,
            unit_cost: row.8,
            currency: row.9,
            batch_code: row.10,
            expires_at,
        });
    }

    let mut u_stmt = conn.prepare(
        "SELECT o.operation_id, i.delta_json
         FROM local_intents i
         INNER JOIN sync_outbox o ON o.operation_id = i.operation_id
         WHERE i.active = 1 AND i.intent_kind = 'restock_order_upsert'
         ORDER BY o.created_at ASC, o.operation_id ASC",
    )?;
    let u_rows = u_stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    for r in u_rows {
        let (op_raw, json_raw) = r?;
        let op_id = parse_uuid("sync_outbox.operation_id", &op_raw)?;
        let upsert: RestockOrderUpsertIntent = serde_json::from_str(&json_raw).map_err(|err| {
            StorageError::InvalidStoredData {
                context: "local_intents.delta_json",
                detail: err.to_string(),
            }
        })?;
        if upsert.order.workspace_id != workspace_id {
            continue;
        }
        let oid = upsert.order.id;
        orders.insert(oid, upsert.order);
        if let Some(items) = upsert.items {
            items_by_order.insert(oid, items);
        }
        ops_by_order.entry(oid).or_default().push(op_id);
    }

    for recv in load_active_restock_receive_intents(conn)? {
        if recv.workspace_id != workspace_id {
            continue;
        }
        if let Some(order) = orders.get_mut(&recv.order_id) {
            order.status = RestockOrderStatus::Received;
            order.received_at = Some(recv.received_at.clone());
            order.updated_at = recv.received_at.clone();
        }
        if let Some(items) = items_by_order.get_mut(&recv.order_id) {
            for rc in recv.line_receipts {
                if let Some(it) = items.iter_mut().find(|x| x.id == rc.order_item_id) {
                    it.counted_qty = Some(rc.counted_qty);
                    it.received_qty = rc.received_qty;
                    it.discrepancy_qty = Some(rc.discrepancy_qty);
                    it.destination_location_id = Some(rc.destination_location_id);
                    it.unit_cost = rc.unit_cost;
                    it.currency = rc.currency;
                    it.batch_code = rc.batch_code;
                    it.expires_at = rc.expires_at;
                }
            }
        }
    }

    let mut out: Vec<FoldedRestockOrderInternal> = orders
        .into_values()
        .map(|order| {
            let mut items = items_by_order.remove(&order.id).unwrap_or_default();
            items.sort_by_key(|a| a.id);
            let pending_ops = ops_by_order.remove(&order.id).unwrap_or_default();
            FoldedRestockOrderInternal {
                order,
                items,
                pending_ops,
            }
        })
        .collect();
    out.sort_by(|a, b| b.order.updated_at.cmp(&a.order.updated_at).then_with(|| b.order.id.cmp(&a.order.id)));
    Ok(out)
}

pub(crate) fn load_active_restock_receive_intents_with_ops(
    conn: &Connection,
) -> StorageResult<Vec<(Uuid, RestockReceiveIntent)>> {
    let mut stmt = conn.prepare(
        "SELECT o.operation_id, i.delta_json
         FROM local_intents i
         INNER JOIN sync_outbox o ON o.operation_id = i.operation_id
         WHERE i.active = 1 AND i.intent_kind = 'restock_receive'
         ORDER BY o.created_at ASC, o.operation_id ASC",
    )?;
    let rows = stmt.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))?;
    let mut out = Vec::new();
    for r in rows {
        let (op_raw, json_raw) = r?;
        let op_id = parse_uuid("sync_outbox.operation_id", &op_raw)?;
        let intent: RestockReceiveIntent =
            serde_json::from_str(&json_raw).map_err(|err| StorageError::InvalidStoredData {
                context: "local_intents.delta_json",
                detail: err.to_string(),
            })?;
        out.push((op_id, intent));
    }
    Ok(out)
}

pub(crate) fn load_active_restock_receive_intents(
    conn: &Connection,
) -> StorageResult<Vec<RestockReceiveIntent>> {
    Ok(load_active_restock_receive_intents_with_ops(conn)?
        .into_iter()
        .map(|(_, intent)| intent)
        .collect())
}

/// Shared aggregation across all multi-item local intent deltas (`cycle_count_submit` + `restock_receive`).
pub(crate) fn load_extra_stock_deltas(
    conn: &Connection,
    workspace_id: Uuid,
) -> StorageResult<Vec<CycleCountLineDelta>> {
    let mut out = load_cycle_count_submit_deltas(conn, workspace_id)?;
    for recv in load_active_restock_receive_intents(conn)? {
        if recv.workspace_id == workspace_id {
            out.extend(recv.stock_deltas);
        }
    }
    Ok(out)
}

pub(crate) fn load_restock_receive_batches_for_item(
    conn: &Connection,
    workspace_id: Uuid,
    item_id: Uuid,
) -> StorageResult<Vec<(Uuid, RestockReceiveBatchRecord)>> {
    let mut stmt = conn.prepare(
        "SELECT o.operation_id, i.delta_json
         FROM local_intents i
         INNER JOIN sync_outbox o ON o.operation_id = i.operation_id
         WHERE i.active = 1 AND i.intent_kind = 'restock_receive'
         ORDER BY o.created_at ASC, o.operation_id ASC",
    )?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    let mut out = Vec::new();
    for r in rows {
        let (op_raw, json_raw) = r?;
        let op_id = parse_uuid("sync_outbox.operation_id", &op_raw)?;
        let recv: RestockReceiveIntent = serde_json::from_str(&json_raw).map_err(|err| {
            StorageError::InvalidStoredData {
                context: "local_intents.delta_json",
                detail: err.to_string(),
            }
        })?;
        if recv.workspace_id == workspace_id {
            for b in recv.new_batches {
                if b.item_id == item_id {
                    out.push((op_id, b));
                }
            }
        }
    }
    Ok(out)
}

pub(crate) fn load_restock_receive_discrepancies(
    conn: &Connection,
    workspace_id: Uuid,
) -> StorageResult<Vec<IncidentProjection>> {
    let mut out = Vec::new();
    for recv in load_active_restock_receive_intents(conn)? {
        if recv.workspace_id == workspace_id {
            out.extend(recv.discrepancies);
        }
    }
    Ok(out)
}

fn validate_optional_cost_currency(
    unit_cost: Option<String>,
    currency: Option<String>,
) -> StorageResult<(Option<String>, Option<String>)> {
    let clean_cost = clean_optional_decimal_money(unit_cost, "costo unitario", false)?;
    let clean_cur = clean_optional_currency(currency)?;
    match (clean_cost, clean_cur) {
        (None, None) => Ok((None, None)),
        (Some(cost), Some(cur)) => Ok((Some(cost), Some(cur))),
        _ => Err(StorageError::InvalidInput {
            message: "unit_cost and currency must either both be provided or both omitted"
                .to_string(),
        }),
    }
}
