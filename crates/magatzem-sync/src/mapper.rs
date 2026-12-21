//! Pure mappings from `api-v1` HTTP/Sync DTOs into `magatzem-storage` projections
//! and outbox wire envelopes. No I/O or `Storage` locking happens here.

use magatzem_storage::{
    BatchProjection, CategoryProjection, ClaimedOutboxOperation, CycleCountAbcScope,
    CycleCountProjection, CycleCountStatus, IncidentProjection, ItemProjection, ItemUomProjection,
    LocationProjection, MovementProjection, RestockOrderItemProjection, RestockOrderProjection,
    RestockOrderStatus, RfidTagProjection, SnapshotProjection, StockBalanceProjection,
    SupplierProjection, SyncChangeEntity, WorkspaceContextProjection,
};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use uuid::Uuid;

use crate::contracts::{
    BatchDto, CategoryDto, CycleCountAbcScopeDto, CycleCountDto, CycleCountStatusDto, IncidentDto,
    ItemDto, ItemUomDto, LocationDto, MovementDto, RestockOrderDto, RestockOrderItemDto,
    RestockOrderStatusDto, RfidTagDto, StockBalanceDto, SupplierDto, SyncChangeKindDto,
    SyncChangeLogDto, SyncOperationEnvelope, SyncSnapshotResponse, WorkspaceCurrentDto,
};
use crate::error::{SyncError, SyncResult};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StockBalanceDeletePayload {
    #[serde(default)]
    workspace_id: Option<Uuid>,
    item_id: Uuid,
    location_id: Uuid,
}

/// Converts a `WorkspaceCurrentDto` into `WorkspaceContextProjection`, using `fallback_updated_at`
/// when `/v1/workspaces/current` omits `updatedAt`.
pub fn map_workspace_context(
    dto: WorkspaceCurrentDto,
    fallback_updated_at: &str,
) -> SyncResult<WorkspaceContextProjection> {
    let updated_at = dto
        .updated_at
        .filter(|ts| !ts.trim().is_empty())
        .unwrap_or_else(|| fallback_updated_at.trim().to_string());
    if updated_at.is_empty() {
        return Err(SyncError::Serialization {
            message: "workspace updatedAt timestamp must not be blank".to_string(),
        });
    }
    Ok(WorkspaceContextProjection {
        workspace_id: dto.workspace_id,
        name: dto.name,
        time_zone: dto.time_zone,
        default_currency: dto.default_currency,
        role: dto.role,
        permissions: dto.permissions,
        updated_at,
    })
}

/// Maps a full `GET /v1/sync/snapshot` response into `SnapshotProjection` across all 13 `*_view`
/// tables, verifying every entity belongs to `resp.workspace.workspace_id`.
pub fn map_snapshot(resp: SyncSnapshotResponse) -> SyncResult<SnapshotProjection> {
    let ws_id = resp.workspace.workspace_id;
    let workspace = map_workspace_context(resp.workspace, &resp.generated_at)?;

    let mut locations = Vec::with_capacity(resp.locations.len());
    for dto in resp.locations {
        ensure_workspace(ws_id, dto.workspace_id, "location")?;
        locations.push(map_location(dto)?);
    }

    let mut categories = Vec::with_capacity(resp.categories.len());
    for dto in resp.categories {
        ensure_workspace(ws_id, dto.workspace_id, "category")?;
        categories.push(map_category(dto));
    }

    let mut suppliers = Vec::with_capacity(resp.suppliers.len());
    for dto in resp.suppliers {
        ensure_workspace(ws_id, dto.workspace_id, "supplier")?;
        suppliers.push(map_supplier(dto));
    }

    let mut items = Vec::with_capacity(resp.items.len());
    for dto in resp.items {
        ensure_workspace(ws_id, dto.workspace_id, "item")?;
        items.push(map_item(dto)?);
    }

    let mut item_uoms = Vec::with_capacity(resp.item_uoms.len());
    for dto in resp.item_uoms {
        ensure_workspace(ws_id, dto.workspace_id, "item_uom")?;
        item_uoms.push(map_item_uom(dto));
    }

    let mut stock_balances = Vec::with_capacity(resp.stock_balances.len());
    for dto in resp.stock_balances {
        ensure_workspace(ws_id, dto.workspace_id, "stock_balance")?;
        stock_balances.push(map_stock_balance(dto));
    }

    let mut batches = Vec::with_capacity(resp.batches.len());
    for dto in resp.batches {
        ensure_workspace(ws_id, dto.workspace_id, "batch")?;
        batches.push(map_batch(dto));
    }

    let mut rfid_tags = Vec::with_capacity(resp.rfid_tags.len());
    for dto in resp.rfid_tags {
        ensure_workspace(ws_id, dto.workspace_id, "rfid_tag")?;
        rfid_tags.push(map_rfid_tag(dto));
    }

    let mut movements = Vec::with_capacity(resp.movements.len());
    for dto in resp.movements {
        ensure_workspace(ws_id, dto.workspace_id, "movement")?;
        movements.push(map_movement(dto));
    }

    let mut restock_orders = Vec::with_capacity(resp.restock_orders.len());
    for dto in resp.restock_orders {
        ensure_workspace(ws_id, dto.workspace_id, "restock_order")?;
        restock_orders.push(map_restock_order(dto));
    }

    let mut restock_order_items = Vec::with_capacity(resp.restock_order_items.len());
    for dto in resp.restock_order_items {
        ensure_workspace(ws_id, dto.workspace_id, "restock_order_item")?;
        restock_order_items.push(map_restock_order_item(dto));
    }

    let mut cycle_counts = Vec::with_capacity(resp.cycle_counts.len());
    for dto in resp.cycle_counts {
        ensure_workspace(ws_id, dto.workspace_id, "cycle_count")?;
        cycle_counts.push(map_cycle_count(dto));
    }

    let mut incidents = Vec::with_capacity(resp.incidents.len());
    for dto in resp.incidents {
        ensure_workspace(ws_id, dto.workspace_id, "incident")?;
        incidents.push(map_incident(dto));
    }

    Ok(SnapshotProjection {
        workspace,
        cursor: resp.cursor,
        snapshot_at: resp.generated_at,
        locations,
        categories,
        suppliers,
        items,
        item_uoms,
        stock_balances,
        batches,
        rfid_tags,
        movements,
        restock_orders,
        restock_order_items,
        cycle_counts,
        incidents,
    })
}

/// Maps one `sync_change_log` delta into a storage `SyncChangeEntity`.
///
/// Returns `Ok(None)` for forward-compatible entity types not locally projected (such as
/// `workspace_member` permission pings that trigger `/v1/workspaces/current` refresh instead).
pub fn map_change_log(
    change: SyncChangeLogDto,
    expected_workspace_id: Uuid,
) -> SyncResult<Option<SyncChangeEntity>> {
    let entity = change.entity_type.trim().to_ascii_lowercase();
    let entity_id = change.entity_id;
    let occurred_at = change.occurred_at;
    let payload = change.payload;

    match (entity.as_str(), change.change_kind) {
        ("workspace" | "workspace_context" | "workspaces", SyncChangeKindDto::Upsert) => {
            let dto: WorkspaceCurrentDto = decode_payload(payload, &entity)?;
            ensure_workspace(expected_workspace_id, dto.workspace_id, &entity)?;
            Ok(Some(SyncChangeEntity::UpsertWorkspaceContext(
                map_workspace_context(dto, &occurred_at)?,
            )))
        }
        ("location" | "locations", SyncChangeKindDto::Upsert) => {
            let dto: LocationDto = decode_payload(payload, &entity)?;
            ensure_workspace(expected_workspace_id, dto.workspace_id, &entity)?;
            Ok(Some(SyncChangeEntity::UpsertLocation(map_location(dto)?)))
        }
        ("location" | "locations", SyncChangeKindDto::Delete) => {
            Ok(Some(SyncChangeEntity::DeleteLocation { id: entity_id }))
        }
        ("category" | "categories", SyncChangeKindDto::Upsert) => {
            let dto: CategoryDto = decode_payload(payload, &entity)?;
            ensure_workspace(expected_workspace_id, dto.workspace_id, &entity)?;
            Ok(Some(SyncChangeEntity::UpsertCategory(map_category(dto))))
        }
        ("category" | "categories", SyncChangeKindDto::Delete) => {
            Ok(Some(SyncChangeEntity::DeleteCategory { id: entity_id }))
        }
        ("supplier" | "suppliers", SyncChangeKindDto::Upsert) => {
            let dto: SupplierDto = decode_payload(payload, &entity)?;
            ensure_workspace(expected_workspace_id, dto.workspace_id, &entity)?;
            Ok(Some(SyncChangeEntity::UpsertSupplier(map_supplier(dto))))
        }
        ("supplier" | "suppliers", SyncChangeKindDto::Delete) => {
            Ok(Some(SyncChangeEntity::DeleteSupplier { id: entity_id }))
        }
        ("item" | "items", SyncChangeKindDto::Upsert) => {
            let dto: ItemDto = decode_payload(payload, &entity)?;
            ensure_workspace(expected_workspace_id, dto.workspace_id, &entity)?;
            Ok(Some(SyncChangeEntity::UpsertItem(map_item(dto)?)))
        }
        ("item" | "items", SyncChangeKindDto::Delete) => {
            Ok(Some(SyncChangeEntity::DeleteItem { id: entity_id }))
        }
        ("item_uom" | "item_uoms", SyncChangeKindDto::Upsert) => {
            let dto: ItemUomDto = decode_payload(payload, &entity)?;
            ensure_workspace(expected_workspace_id, dto.workspace_id, &entity)?;
            Ok(Some(SyncChangeEntity::UpsertItemUom(map_item_uom(dto))))
        }
        ("item_uom" | "item_uoms", SyncChangeKindDto::Delete) => {
            Ok(Some(SyncChangeEntity::DeleteItemUom { id: entity_id }))
        }
        ("stock_balance" | "stock_balances", SyncChangeKindDto::Upsert) => {
            let dto: StockBalanceDto = decode_payload(payload, &entity)?;
            ensure_workspace(expected_workspace_id, dto.workspace_id, &entity)?;
            Ok(Some(SyncChangeEntity::UpsertStockBalance(
                map_stock_balance(dto),
            )))
        }
        ("stock_balance" | "stock_balances", SyncChangeKindDto::Delete) => {
            let key: StockBalanceDeletePayload = decode_payload(payload, &entity)?;
            if let Some(ws) = key.workspace_id {
                ensure_workspace(expected_workspace_id, ws, &entity)?;
            }
            Ok(Some(SyncChangeEntity::DeleteStockBalance {
                item_id: key.item_id,
                location_id: key.location_id,
            }))
        }
        ("batch" | "batches", SyncChangeKindDto::Upsert) => {
            let dto: BatchDto = decode_payload(payload, &entity)?;
            ensure_workspace(expected_workspace_id, dto.workspace_id, &entity)?;
            Ok(Some(SyncChangeEntity::UpsertBatch(map_batch(dto))))
        }
        ("batch" | "batches", SyncChangeKindDto::Delete) => {
            Ok(Some(SyncChangeEntity::DeleteBatch { id: entity_id }))
        }
        ("rfid_tag" | "rfid_tags", SyncChangeKindDto::Upsert) => {
            let dto: RfidTagDto = decode_payload(payload, &entity)?;
            ensure_workspace(expected_workspace_id, dto.workspace_id, &entity)?;
            Ok(Some(SyncChangeEntity::UpsertRfidTag(map_rfid_tag(dto))))
        }
        ("rfid_tag" | "rfid_tags", SyncChangeKindDto::Delete) => {
            Ok(Some(SyncChangeEntity::DeleteRfidTag { id: entity_id }))
        }
        (
            "movement" | "movements" | "inventory_movement" | "inventory_movements",
            SyncChangeKindDto::Upsert,
        ) => {
            let dto: MovementDto = decode_payload(payload, &entity)?;
            ensure_workspace(expected_workspace_id, dto.workspace_id, &entity)?;
            Ok(Some(SyncChangeEntity::UpsertMovement(map_movement(dto))))
        }
        (
            "movement" | "movements" | "inventory_movement" | "inventory_movements",
            SyncChangeKindDto::Delete,
        ) => Ok(Some(SyncChangeEntity::DeleteMovement { id: entity_id })),
        ("restock_order" | "restock_orders", SyncChangeKindDto::Upsert) => {
            let dto: RestockOrderDto = decode_payload(payload, &entity)?;
            ensure_workspace(expected_workspace_id, dto.workspace_id, &entity)?;
            Ok(Some(SyncChangeEntity::UpsertRestockOrder(
                map_restock_order(dto),
            )))
        }
        ("restock_order" | "restock_orders", SyncChangeKindDto::Delete) => {
            Ok(Some(SyncChangeEntity::DeleteRestockOrder { id: entity_id }))
        }
        ("restock_order_item" | "restock_order_items", SyncChangeKindDto::Upsert) => {
            let dto: RestockOrderItemDto = decode_payload(payload, &entity)?;
            ensure_workspace(expected_workspace_id, dto.workspace_id, &entity)?;
            Ok(Some(SyncChangeEntity::UpsertRestockOrderItem(
                map_restock_order_item(dto),
            )))
        }
        ("restock_order_item" | "restock_order_items", SyncChangeKindDto::Delete) => Ok(Some(
            SyncChangeEntity::DeleteRestockOrderItem { id: entity_id },
        )),
        ("cycle_count" | "cycle_counts", SyncChangeKindDto::Upsert) => {
            let dto: CycleCountDto = decode_payload(payload, &entity)?;
            ensure_workspace(expected_workspace_id, dto.workspace_id, &entity)?;
            Ok(Some(SyncChangeEntity::UpsertCycleCount(map_cycle_count(
                dto,
            ))))
        }
        ("cycle_count" | "cycle_counts", SyncChangeKindDto::Delete) => {
            Ok(Some(SyncChangeEntity::DeleteCycleCount { id: entity_id }))
        }
        ("incident" | "incidents", SyncChangeKindDto::Upsert) => {
            let dto: IncidentDto = decode_payload(payload, &entity)?;
            ensure_workspace(expected_workspace_id, dto.workspace_id, &entity)?;
            Ok(Some(SyncChangeEntity::UpsertIncident(map_incident(dto))))
        }
        ("incident" | "incidents", SyncChangeKindDto::Delete) => {
            Ok(Some(SyncChangeEntity::DeleteIncident { id: entity_id }))
        }
        _ => Ok(None),
    }
}

/// Converts a claimed SQLite outbox row into a `POST /v1/sync/operations` wire envelope.
pub fn map_claimed_outbox_to_envelope(
    op: &ClaimedOutboxOperation,
) -> SyncResult<SyncOperationEnvelope> {
    let payload: serde_json::Value =
        serde_json::from_str(&op.record.payload_json).map_err(|err| SyncError::Serialization {
            message: format!(
                "invalid outbox payload_json for operation {}: {err}",
                op.record.operation_id
            ),
        })?;
    Ok(SyncOperationEnvelope {
        operation_id: op.record.operation_id,
        action: op.record.action.clone(),
        occurred_at: op.occurred_at.clone(),
        payload,
    })
}

fn ensure_workspace(expected: Uuid, actual: Uuid, entity: &str) -> SyncResult<()> {
    if expected != actual {
        return Err(SyncError::InvalidInput {
            message: format!(
                "cross-workspace {entity} rejected: expected workspace {expected}, got {actual}"
            ),
        });
    }
    Ok(())
}

fn decode_payload<T: DeserializeOwned>(payload: serde_json::Value, entity: &str) -> SyncResult<T> {
    serde_json::from_value(payload).map_err(|err| SyncError::Serialization {
        message: format!("failed to decode sync_change_log payload for '{entity}': {err}"),
    })
}

fn parse_decimal_coord(raw: Option<String>, field: &'static str) -> SyncResult<Option<f64>> {
    let Some(text) = raw else {
        return Ok(None);
    };
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(SyncError::Serialization {
            message: format!("{field} DecimalCoord must not be blank"),
        });
    }
    let parsed: f64 = trimmed.parse().map_err(|err| SyncError::Serialization {
        message: format!("invalid {field} DecimalCoord '{trimmed}': {err}"),
    })?;
    if !parsed.is_finite() {
        return Err(SyncError::Serialization {
            message: format!("{field} DecimalCoord must be finite, got '{trimmed}'"),
        });
    }
    Ok(Some(parsed))
}

fn map_location(dto: LocationDto) -> SyncResult<LocationProjection> {
    Ok(LocationProjection {
        id: dto.id,
        workspace_id: dto.workspace_id,
        parent_id: dto.parent_id,
        name: dto.name,
        code: dto.code,
        location_type: dto.location_type,
        location_role: dto.location_role,
        qr_token: dto.qr_token,
        rfid_epc: dto.rfid_epc,
        map_x: parse_decimal_coord(dto.map_x, "location.mapX")?,
        map_y: parse_decimal_coord(dto.map_y, "location.mapY")?,
        status: dto.status,
        version: dto.version,
        updated_at: dto.updated_at,
    })
}

fn map_supplier(dto: SupplierDto) -> SupplierProjection {
    SupplierProjection {
        id: dto.id,
        workspace_id: dto.workspace_id,
        name: dto.name,
        phone_code: dto.phone_code,
        phone: dto.phone,
        email: dto.email,
        avg_lead_time_days: dto.avg_lead_time_days,
        notes: dto.notes,
        status: dto.status,
        version: dto.version,
        updated_at: dto.updated_at,
    }
}

fn map_item(dto: ItemDto) -> SyncResult<ItemProjection> {
    let custom_attributes_json =
        serde_json::to_string(&dto.custom_attributes).map_err(|err| SyncError::Serialization {
            message: format!("failed to serialize customAttributes for item {}: {err}", dto.id),
        })?;
    Ok(ItemProjection {
        id: dto.id,
        workspace_id: dto.workspace_id,
        sku: dto.sku,
        barcode: dto.barcode,
        qr_token: dto.qr_token,
        name: dto.name,
        photo_media_id: dto.photo_media_id,
        template_item_code: dto.template_item_code,
        item_kind: dto.item_kind,
        category: dto.category,
        custom_attributes_json,
        base_unit: dto.base_unit,
        pack_size_note: dto.pack_size_note,
        thresholds: dto.thresholds,
        safety_stock_days: dto.safety_stock_days,
        ordering_cost: dto.ordering_cost,
        holding_cost_annual: dto.holding_cost_annual,
        preferred_supplier_id: dto.preferred_supplier_id,
        default_location_id: dto.default_location_id,
        asset_status: dto.asset_status,
        maintenance_notes: dto.maintenance_notes,
        next_maintenance_date: dto.next_maintenance_date,
        last_unit_cost: dto.last_unit_cost,
        last_sale_price: dto.last_sale_price,
        currency: dto.currency,
        notes: dto.notes,
        status: dto.status,
        version: dto.version,
        updated_at: dto.updated_at,
    })
}

fn map_item_uom(dto: ItemUomDto) -> ItemUomProjection {
    ItemUomProjection {
        id: dto.id,
        workspace_id: dto.workspace_id,
        item_id: dto.item_id,
        uom_code: dto.uom_code,
        uom_label: dto.uom_label,
        factor_to_base: dto.factor_to_base,
        barcode: dto.barcode,
        usage_role: dto.usage_role,
        version: dto.version,
        updated_at: dto.updated_at,
    }
}

fn map_stock_balance(dto: StockBalanceDto) -> StockBalanceProjection {
    StockBalanceProjection {
        workspace_id: dto.workspace_id,
        item_id: dto.item_id,
        location_id: dto.location_id,
        qty_on_hand: dto.qty_on_hand,
        updated_at: dto.updated_at,
    }
}

fn map_batch(dto: BatchDto) -> BatchProjection {
    BatchProjection {
        id: dto.id,
        workspace_id: dto.workspace_id,
        item_id: dto.item_id,
        location_id: dto.location_id,
        batch_code: dto.batch_code,
        expires_at: dto.expires_at,
        qty_remaining: dto.qty_remaining,
        status: dto.status,
        quarantine_reason: dto.quarantine_reason,
        version: dto.version,
        updated_at: dto.updated_at,
    }
}

fn map_rfid_tag(dto: RfidTagDto) -> RfidTagProjection {
    RfidTagProjection {
        id: dto.id,
        workspace_id: dto.workspace_id,
        epc: dto.epc,
        tid: dto.tid,
        tag_type: dto.tag_type,
        target_type: dto.target_type,
        item_id: dto.item_id,
        item_uom_id: dto.item_uom_id,
        batch_id: dto.batch_id,
        location_id: dto.location_id,
        status: dto.status,
        assigned_at: dto.assigned_at,
        last_seen_at: dto.last_seen_at,
        version: dto.version,
        updated_at: dto.updated_at,
    }
}

fn map_movement(dto: MovementDto) -> MovementProjection {
    MovementProjection {
        id: dto.id,
        workspace_id: dto.workspace_id,
        item_id: dto.item_id,
        location_id: dto.location_id,
        target_location_id: dto.target_location_id,
        batch_id: dto.batch_id,
        rfid_tag_id: dto.rfid_tag_id,
        restock_order_id: dto.restock_order_id,
        cycle_count_id: dto.cycle_count_id,
        scan_session_id: dto.scan_session_id,
        movement_kind: dto.movement_kind,
        capture_method: dto.capture_method,
        qty_delta: dto.qty_delta,
        qty_before: dto.qty_before,
        qty_after: dto.qty_after,
        unit_cost: dto.unit_cost,
        unit_sale_price: dto.unit_sale_price,
        currency: dto.currency,
        reason: dto.reason,
        actor_user_id: dto.actor_user_id,
        integration_token_id: dto.integration_token_id,
        operation_id: dto.operation_id,
        occurred_at: dto.occurred_at,
        created_at: dto.created_at,
    }
}

fn map_restock_order(dto: RestockOrderDto) -> RestockOrderProjection {
    let status = match dto.status {
        RestockOrderStatusDto::Draft => RestockOrderStatus::Draft,
        RestockOrderStatusDto::Sent => RestockOrderStatus::Sent,
        RestockOrderStatusDto::Receiving => RestockOrderStatus::Receiving,
        RestockOrderStatusDto::Received => RestockOrderStatus::Received,
        RestockOrderStatusDto::Cancelled => RestockOrderStatus::Cancelled,
    };
    RestockOrderProjection {
        id: dto.id,
        workspace_id: dto.workspace_id,
        supplier_id: dto.supplier_id,
        status,
        blind_receiving: dto.blind_receiving,
        notes: dto.notes,
        ordered_at: dto.ordered_at,
        received_at: dto.received_at,
        created_by_user_id: dto.created_by_user_id,
        version: dto.version,
        updated_at: dto.updated_at,
    }
}

fn map_restock_order_item(dto: RestockOrderItemDto) -> RestockOrderItemProjection {
    RestockOrderItemProjection {
        id: dto.id,
        workspace_id: dto.workspace_id,
        order_id: dto.order_id,
        item_id: dto.item_id,
        destination_location_id: dto.destination_location_id,
        requested_qty: dto.requested_qty,
        counted_qty: dto.counted_qty,
        received_qty: dto.received_qty,
        discrepancy_qty: dto.discrepancy_qty,
        unit_cost: dto.unit_cost,
        currency: dto.currency,
        batch_code: dto.batch_code,
        expires_at: dto.expires_at,
    }
}

fn map_cycle_count(dto: CycleCountDto) -> CycleCountProjection {
    let abc_scope = match dto.abc_scope {
        CycleCountAbcScopeDto::All => CycleCountAbcScope::All,
        CycleCountAbcScopeDto::A => CycleCountAbcScope::A,
        CycleCountAbcScopeDto::B => CycleCountAbcScope::B,
        CycleCountAbcScopeDto::C => CycleCountAbcScope::C,
    };
    let status = match dto.status {
        CycleCountStatusDto::InProgress => CycleCountStatus::InProgress,
        CycleCountStatusDto::Completed => CycleCountStatus::Completed,
        CycleCountStatusDto::Cancelled => CycleCountStatus::Cancelled,
    };
    CycleCountProjection {
        id: dto.id,
        workspace_id: dto.workspace_id,
        location_id: dto.location_id,
        abc_scope,
        status,
        started_by_user_id: dto.started_by_user_id,
        completed_at: dto.completed_at,
        version: dto.version,
        updated_at: dto.updated_at,
    }
}

fn map_category(dto: CategoryDto) -> CategoryProjection {
    CategoryProjection {
        id: dto.id,
        workspace_id: dto.workspace_id,
        name: dto.name,
        status: dto.status,
        version: dto.version,
        created_at: dto.created_at,
        updated_at: dto.updated_at,
    }
}

fn map_incident(dto: IncidentDto) -> IncidentProjection {
    IncidentProjection {
        id: dto.id,
        workspace_id: dto.workspace_id,
        incident_type: dto.incident_type,
        item_id: dto.item_id,
        location_id: dto.location_id,
        restock_order_id: dto.restock_order_id,
        batch_id: dto.batch_id,
        scan_session_id: dto.scan_session_id,
        unknown_epc: dto.unknown_epc,
        photo_media_id: dto.photo_media_id,
        notes: dto.notes,
        resolution_note: dto.resolution_note,
        status: dto.status,
        actor_user_id: dto.actor_user_id,
        resolved_by_user_id: dto.resolved_by_user_id,
        created_at: dto.created_at,
        resolved_at: dto.resolved_at,
    }
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;
    use magatzem_core::{
        BatchStatus, CaptureMethod, CountingUnit, ItemKind, LocationRole, LocationType,
        MovementKind, OutboxStatus, PermissionGrant, RfidTagStatus, RfidTagType, RfidTargetType,
        StockThresholds, UomUsageRole, WorkspacePermissions, WorkspaceRole,
    };
    use magatzem_storage::{EntityStatus, IncidentStatus, IncidentType, OutboxRecord};

    use super::*;
    use crate::contracts::SyncAudienceDto;

    fn sample_workspace(ws_id: Uuid, updated_at: Option<&str>) -> WorkspaceCurrentDto {
        WorkspaceCurrentDto {
            workspace_id: ws_id,
            name: "Almacen Mapper".to_string(),
            time_zone: "UTC".to_string(),
            default_currency: "USD".to_string(),
            status: Some("active".to_string()),
            role: WorkspaceRole::Owner,
            permissions: WorkspacePermissions {
                inventory_read: PermissionGrant::Granted,
                inventory_use: PermissionGrant::Granted,
                inventory_manage: PermissionGrant::Granted,
                analytics_read: PermissionGrant::Granted,
            },
            updated_at: updated_at.map(str::to_string),
        }
    }

    #[test]
    fn maps_all_13_snapshot_collections_and_rejects_cross_workspace_items() {
        let ws_id = Uuid::now_v7();
        let loc_id = Uuid::now_v7();
        let sup_id = Uuid::now_v7();
        let item_id = Uuid::now_v7();
        let uom_id = Uuid::now_v7();
        let batch_id = Uuid::now_v7();
        let tag_id = Uuid::now_v7();
        let mv_id = Uuid::now_v7();
        let order_id = Uuid::now_v7();
        let line_id = Uuid::now_v7();
        let cc_id = Uuid::now_v7();
        let inc_id = Uuid::now_v7();
        let ts = "2026-12-18T03:00:00Z".to_string();

        let snap = SyncSnapshotResponse {
            cursor: 99,
            generated_at: ts.clone(),
            workspace: sample_workspace(ws_id, None),
            locations: vec![LocationDto {
                id: loc_id,
                workspace_id: ws_id,
                parent_id: None,
                name: "Bodega".to_string(),
                code: "B-1".to_string(),
                location_type: LocationType::Warehouse,
                location_role: LocationRole::PickFace,
                qr_token: "qr-b1".to_string(),
                rfid_epc: None,
                map_x: Some("12.50".to_string()),
                map_y: Some("-3.25".to_string()),
                status: EntityStatus::Active,
                version: 1,
                updated_at: ts.clone(),
            }],
            categories: vec![CategoryDto {
                id: Uuid::now_v7(),
                workspace_id: ws_id,
                name: "EPP".to_string(),
                status: EntityStatus::Active,
                version: 1,
                created_at: ts.clone(),
                updated_at: ts.clone(),
            }],
            suppliers: vec![SupplierDto {
                id: sup_id,
                workspace_id: ws_id,
                name: "Prov Norte".to_string(),
                phone_code: Some("+58".to_string()),
                phone: Some("412000111".to_string()),
                email: None,
                avg_lead_time_days: Some(3),
                notes: None,
                status: EntityStatus::Active,
                version: 1,
                updated_at: ts.clone(),
            }],
            items: vec![ItemDto {
                id: item_id,
                workspace_id: ws_id,
                sku: Some("SKU-1".to_string()),
                barcode: Some("7501".to_string()),
                qr_token: "qr-i1".to_string(),
                name: "Guantes".to_string(),
                photo_media_id: None,
                template_item_code: None,
                item_kind: ItemKind::ExpirableConsumable,
                category: "EPP".to_string(),
                custom_attributes: serde_json::json!({"size": "M"}),
                base_unit: CountingUnit::Unit,
                pack_size_note: None,
                thresholds: StockThresholds::new(2, 10).unwrap(),
                safety_stock_days: 5,
                ordering_cost: Some("10.00".to_string()),
                holding_cost_annual: Some("1.50".to_string()),
                preferred_supplier_id: Some(sup_id),
                default_location_id: Some(loc_id),
                asset_status: None,
                maintenance_notes: None,
                next_maintenance_date: None,
                last_unit_cost: Some("2.00".to_string()),
                last_sale_price: Some("5.00".to_string()),
                currency: Some("USD".to_string()),
                notes: None,
                status: EntityStatus::Active,
                version: 1,
                updated_at: ts.clone(),
            }],
            item_uoms: vec![ItemUomDto {
                id: uom_id,
                workspace_id: ws_id,
                item_id,
                uom_code: "BOX10".to_string(),
                uom_label: "Caja x10".to_string(),
                factor_to_base: 10,
                barcode: None,
                usage_role: UomUsageRole::Purchase,
                version: 1,
                updated_at: ts.clone(),
            }],
            stock_balances: vec![StockBalanceDto {
                workspace_id: ws_id,
                item_id,
                location_id: loc_id,
                qty_on_hand: 25,
                updated_at: ts.clone(),
            }],
            batches: vec![BatchDto {
                id: batch_id,
                workspace_id: ws_id,
                item_id,
                location_id: loc_id,
                batch_code: "LOT-1".to_string(),
                expires_at: NaiveDate::from_ymd_opt(2027, 8, 1).unwrap(),
                qty_remaining: 25,
                status: BatchStatus::Active,
                quarantine_reason: None,
                version: 1,
                updated_at: ts.clone(),
            }],
            rfid_tags: vec![RfidTagDto {
                id: tag_id,
                workspace_id: ws_id,
                epc: "E2801170".to_string(),
                tid: None,
                tag_type: RfidTagType::Uhf,
                target_type: RfidTargetType::Batch,
                item_id: Some(item_id),
                item_uom_id: None,
                batch_id: Some(batch_id),
                location_id: Some(loc_id),
                status: RfidTagStatus::Active,
                assigned_at: ts.clone(),
                last_seen_at: None,
                version: 1,
                updated_at: ts.clone(),
            }],
            movements: vec![MovementDto {
                id: mv_id,
                workspace_id: ws_id,
                item_id,
                location_id: loc_id,
                target_location_id: None,
                batch_id: Some(batch_id),
                rfid_tag_id: Some(tag_id),
                restock_order_id: None,
                cycle_count_id: None,
                scan_session_id: None,
                movement_kind: MovementKind::PurchaseIn,
                capture_method: CaptureMethod::Manual,
                qty_delta: 25,
                qty_before: 0,
                qty_after: 25,
                unit_cost: Some("2.00".to_string()),
                unit_sale_price: None,
                currency: Some("USD".to_string()),
                reason: None,
                actor_user_id: None,
                integration_token_id: None,
                operation_id: None,
                occurred_at: ts.clone(),
                created_at: ts.clone(),
            }],
            restock_orders: vec![RestockOrderDto {
                id: order_id,
                workspace_id: ws_id,
                supplier_id: Some(sup_id),
                status: RestockOrderStatusDto::Sent,
                blind_receiving: true,
                notes: None,
                ordered_at: Some(ts.clone()),
                received_at: None,
                created_by_user_id: None,
                version: 1,
                updated_at: ts.clone(),
            }],
            restock_order_items: vec![RestockOrderItemDto {
                id: line_id,
                workspace_id: ws_id,
                order_id,
                item_id,
                destination_location_id: Some(loc_id),
                requested_qty: 10,
                counted_qty: None,
                received_qty: 0,
                discrepancy_qty: None,
                unit_cost: Some("2.00".to_string()),
                currency: Some("USD".to_string()),
                batch_code: None,
                expires_at: None,
            }],
            cycle_counts: vec![CycleCountDto {
                id: cc_id,
                workspace_id: ws_id,
                location_id: Some(loc_id),
                abc_scope: CycleCountAbcScopeDto::A,
                status: CycleCountStatusDto::InProgress,
                started_by_user_id: None,
                completed_at: None,
                version: 1,
                updated_at: ts.clone(),
            }],
            incidents: vec![IncidentDto {
                id: inc_id,
                workspace_id: ws_id,
                incident_type: IncidentType::Damaged,
                item_id: Some(item_id),
                location_id: Some(loc_id),
                restock_order_id: None,
                batch_id: None,
                scan_session_id: None,
                unknown_epc: None,
                photo_media_id: None,
                notes: Some("Leve".to_string()),
                resolution_note: Some("Sustituido".to_string()),
                status: IncidentStatus::Open,
                actor_user_id: None,
                resolved_by_user_id: None,
                created_at: ts.clone(),
                resolved_at: None,
            }],
        };

        let projected = map_snapshot(snap.clone()).unwrap();
        assert_eq!(projected.workspace.updated_at, ts);
        assert_eq!(projected.locations[0].map_x, Some(12.5));
        assert_eq!(projected.locations[0].map_y, Some(-3.25));
        assert_eq!(projected.locations.len(), 1);
        assert_eq!(projected.categories.len(), 1);
        assert_eq!(projected.categories[0].name, "EPP");
        assert_eq!(projected.suppliers.len(), 1);
        assert_eq!(projected.items.len(), 1);
        assert_eq!(projected.item_uoms.len(), 1);
        assert_eq!(projected.stock_balances.len(), 1);
        assert_eq!(projected.batches.len(), 1);
        assert_eq!(projected.rfid_tags.len(), 1);
        assert_eq!(projected.movements.len(), 1);
        assert_eq!(projected.restock_orders.len(), 1);
        assert_eq!(projected.restock_order_items.len(), 1);
        assert_eq!(projected.cycle_counts.len(), 1);
        assert_eq!(projected.incidents.len(), 1);
        assert_eq!(
            projected.incidents[0].resolution_note.as_deref(),
            Some("Sustituido")
        );

        let mut bad_snap = snap;
        bad_snap.locations[0].workspace_id = Uuid::now_v7();
        assert!(matches!(
            map_snapshot(bad_snap),
            Err(SyncError::InvalidInput { .. })
        ));
    }

    #[test]
    fn maps_incremental_upserts_composite_stock_delete_forward_entities_and_envelopes() {
        let ws_id = Uuid::now_v7();
        let item_id = Uuid::now_v7();
        let loc_id = Uuid::now_v7();

        let upsert = map_change_log(
            SyncChangeLogDto {
                seq: 5,
                audience: SyncAudienceDto::Inventory,
                entity_type: "stock_balance".to_string(),
                entity_id: item_id,
                change_kind: SyncChangeKindDto::Upsert,
                payload: serde_json::json!({
                    "workspaceId": ws_id,
                    "itemId": item_id,
                    "locationId": loc_id,
                    "qtyOnHand": 14,
                    "updatedAt": "2026-12-18T03:10:00Z"
                }),
                occurred_at: "2026-12-18T03:10:00Z".to_string(),
            },
            ws_id,
        )
        .unwrap();
        assert!(matches!(
            upsert,
            Some(SyncChangeEntity::UpsertStockBalance(StockBalanceProjection {
                qty_on_hand: 14,
                ..
            }))
        ));

        let delete_bal = map_change_log(
            SyncChangeLogDto {
                seq: 6,
                audience: SyncAudienceDto::Inventory,
                entity_type: "stock_balances".to_string(),
                entity_id: item_id,
                change_kind: SyncChangeKindDto::Delete,
                payload: serde_json::json!({
                    "itemId": item_id,
                    "locationId": loc_id
                }),
                occurred_at: "2026-12-18T03:11:00Z".to_string(),
            },
            ws_id,
        )
        .unwrap();
        assert_eq!(
            delete_bal,
            Some(SyncChangeEntity::DeleteStockBalance { item_id, location_id: loc_id })
        );

        let forward_member = map_change_log(
            SyncChangeLogDto {
                seq: 7,
                audience: SyncAudienceDto::Members,
                entity_type: "workspace_member".to_string(),
                entity_id: Uuid::now_v7(),
                change_kind: SyncChangeKindDto::Upsert,
                payload: serde_json::json!({}),
                occurred_at: "2026-12-18T03:12:00Z".to_string(),
            },
            ws_id,
        )
        .unwrap();
        assert_eq!(forward_member, None);

        let claimed = ClaimedOutboxOperation {
            record: OutboxRecord {
                operation_id: Uuid::now_v7(),
                action: "RecordMovement".to_string(),
                entity_type: "stock_balance".to_string(),
                entity_id: item_id.to_string(),
                payload_json: serde_json::json!({
                    "itemId": item_id,
                    "locationId": loc_id,
                    "movementKind": "usage_out",
                    "captureMethod": "qr",
                    "qtyDelta": -1
                })
                .to_string(),
                depends_on: vec![],
                status: OutboxStatus::Sending,
                error_code: None,
                error_message: None,
                attempts: 0,
                created_at: "2026-12-18T03:12:00Z".to_string(),
                updated_at: "2026-12-18T03:12:00Z".to_string(),
            },
            occurred_at: "2026-12-18T03:12:00Z".to_string(),
        };
        let env = map_claimed_outbox_to_envelope(&claimed).unwrap();
        assert_eq!(env.operation_id, claimed.record.operation_id);
        assert_eq!(env.action, "RecordMovement");
        assert_eq!(env.payload["qtyDelta"], -1);
    }

    #[test]
    fn decimal_coord_rejects_blank_non_numeric_and_non_finite_values() {
        assert_eq!(parse_decimal_coord(Some("0".to_string()), "x").unwrap(), Some(0.0));
        assert_eq!(
            parse_decimal_coord(Some("12.50".to_string()), "x").unwrap(),
            Some(12.5)
        );
        for bad in ["", "   ", "abc", "NaN", "inf", "-inf", "Infinity"] {
            assert!(
                matches!(
                    parse_decimal_coord(Some(bad.to_string()), "location.mapX"),
                    Err(SyncError::Serialization { .. })
                ),
                "expected Serialization error for '{bad}'"
            );
        }
    }
}
