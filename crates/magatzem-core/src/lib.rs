//! Pure offline-first warehouse domain rules and API v1 contract types for `magatzem`.

pub mod catalog_codes;
pub mod cycle_count;
pub mod fefo;
pub mod stock;
pub mod types;
pub mod uom;
pub mod whatsapp;

pub use catalog_codes::{
    LocationHierarchyNode, build_location_index, ean13_check_digit, format_location_breadcrumb,
    format_location_breadcrumb_with_index, generate_internal_barcode, generate_item_sku,
    location_type_prefix, normalize_decimal_money, sort_locations_as_tree, suggest_location_code,
    suggested_child_location_type,
};

pub use cycle_count::{
    CycleCountError, CycleCountEvaluation, CycleCountResolution, evaluate_cycle_count_line,
};
pub use fefo::{
    ExpiryBand, FefoAllocation, FefoBatch, FefoError, allocate_fefo, classify_expiry_band,
};
pub use stock::{StockStatus, derive_stock_status, suggested_restock_qty};
pub use types::{
    ApiErrorCode, AssetFieldsInput, AssetStatus, BatchStatus, CaptureMethod, CountingUnit,
    DomainError, ItemKind, LocationRole, LocationType, MAX_BASE_QTY, MovementKind, OutboxStatus,
    PermissionGrant, RfidTagStatus, RfidTagType, RfidTargetType, StockThresholds, UomUsageRole,
    WorkspacePermissions, WorkspaceRole, validate_asset_fields, validate_owner_permissions,
};
pub use uom::{PackBreakdown, UomError, UomFactor, from_base_units, to_base_units};
pub use whatsapp::{
    RestockLineInput, RestockOrderLine, SupplierRestockGroup, UNASSIGNED_SUPPLIER_LABEL,
    UNNAMED_SUPPLIER_LABEL, UomPackDisplay, format_counting_unit_es, format_whatsapp_order,
    group_restock_by_supplier,
};
