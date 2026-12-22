use std::path::PathBuf;

use chrono::NaiveDate;
use magatzem_core::{
    ApiErrorCode, AssetStatus, BatchStatus, CaptureMethod, CountingUnit, ItemKind, LocationRole,
    LocationType, MAX_BASE_QTY, MovementKind, OutboxStatus, PermissionGrant, RfidTagStatus,
    RfidTagType, RfidTargetType, StockStatus, StockThresholds, UomUsageRole, WorkspacePermissions,
    WorkspaceRole,
};
use magatzem_storage::{
    BatchProjection, CategoryProjection, CycleCountAbcScope, CycleCountProjection,
    CycleCountStatus, DashboardQuery,
    EnqueueCreateCategoryInput, EnqueueCreateIncidentInput, EnqueueCreateItemInput,
    EnqueueCreateLocationInput, EnqueueCreateSupplierInput, EnqueueCycleCountLineInput,
    EnqueueMovementInput, EnqueueOutboxInput, EnqueueReceiveRestockLineInput,
    EnqueueReceiveRestockOrderInput, EnqueueResolveIncidentInput, EnqueueRestockOrderItemInput,
    EnqueueSendRestockOrderInput, EnqueueSubmitCycleCountInput, EnqueueUpdateCategoryInput,
    EnqueueUpdateItemInput, EnqueueUpdateLocationInput, EnqueueUpdateSupplierInput,
    EnqueueUpsertRestockOrderInput, EntityStatus, IncidentProjection, IncidentStatus, IncidentType,
    ItemProjection, ItemUomProjection, LocationProjection, META_BOUND_WORKSPACE_ID,
    META_DEVICE_ID, META_LAST_SSE_EVENT_ID, META_TABLE_PAGE_SIZE, MediaPurpose, MediaUploadStatus, MovementProjection,
    OfflineMediaInput, RestockOrderItemProjection, RestockOrderProjection, RestockOrderStatus,
    RfidTagProjection, SnapshotProjection, StockBalanceProjection, Storage, StorageError,
    SupplierProjection, SyncChangeEntity, SyncReceiptResolution, WorkspaceContextProjection,
};
use uuid::Uuid;

struct TempDb {
    path: PathBuf,
}

impl TempDb {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("magatzem-persist-{name}-{}.db", Uuid::now_v7()));
        Self { path }
    }
}

impl Drop for TempDb {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
        for suffix in ["-wal", "-shm"] {
            let mut sidecar = self.path.as_os_str().to_os_string();
            sidecar.push(suffix);
            let _ = std::fs::remove_file(PathBuf::from(sidecar));
        }
    }
}

struct FixtureIds {
    ws_a: Uuid,
    ws_b: Uuid,
    loc_a1: Uuid,
    loc_a2: Uuid,
    loc_b1: Uuid,
    item_gloves: Uuid,
    item_alcohol: Uuid,
    item_drill: Uuid,
    item_b: Uuid,
    quarantined_batch: Uuid,
}

fn build_fixture_ids() -> FixtureIds {
    FixtureIds {
        ws_a: Uuid::now_v7(),
        ws_b: Uuid::now_v7(),
        loc_a1: Uuid::now_v7(),
        loc_a2: Uuid::now_v7(),
        loc_b1: Uuid::now_v7(),
        item_gloves: Uuid::now_v7(),
        item_alcohol: Uuid::now_v7(),
        item_drill: Uuid::now_v7(),
        item_b: Uuid::now_v7(),
        quarantined_batch: Uuid::now_v7(),
    }
}

fn seed_workspace_a(storage: &mut Storage, ids: &FixtureIds) {
    let ts = "2026-12-18T00:00:00Z".to_string();
    let snapshot = SnapshotProjection {
        workspace: WorkspaceContextProjection {
            workspace_id: ids.ws_a,
            name: "Almacen Principal".to_string(),
            time_zone: "America/Caracas".to_string(),
            default_currency: "USD".to_string(),
            role: WorkspaceRole::Owner,
            permissions: WorkspacePermissions::owner_all(),
            updated_at: ts.clone(),
        },
        cursor: 100,
        snapshot_at: ts.clone(),
        locations: vec![
            LocationProjection {
                id: ids.loc_a1,
                workspace_id: ids.ws_a,
                parent_id: None,
                name: "Pasillo A".to_string(),
                code: "PAS-A".to_string(),
                location_type: LocationType::Aisle,
                location_role: LocationRole::PickFace,
                qr_token: "qr-loc-a1".to_string(),
                rfid_epc: None,
                map_x: None,
                map_y: None,
                status: EntityStatus::Active,
                version: 1,
                updated_at: ts.clone(),
            },
            LocationProjection {
                id: ids.loc_a2,
                workspace_id: ids.ws_a,
                parent_id: None,
                name: "Reserva B".to_string(),
                code: "RES-B".to_string(),
                location_type: LocationType::Zone,
                location_role: LocationRole::Reserve,
                qr_token: "qr-loc-a2".to_string(),
                rfid_epc: None,
                map_x: None,
                map_y: None,
                status: EntityStatus::Active,
                version: 1,
                updated_at: ts.clone(),
            },
        ],
        categories: Vec::new(),
        suppliers: Vec::new(),
        items: vec![
            ItemProjection {
                id: ids.item_gloves,
                workspace_id: ids.ws_a,
                sku: Some("GLV-M".to_string()),
                barcode: Some("7500001".to_string()),
                qr_token: "qr-glv".to_string(),
                name: "Guantes Nitrilo M".to_string(),
                photo_media_id: None,
                template_item_code: None,
                item_kind: ItemKind::Consumable,
                category: "EPP".to_string(),
                custom_attributes_json: "{}".to_string(),
                base_unit: CountingUnit::Box,
                pack_size_note: None,
                thresholds: StockThresholds::new(3, 10).unwrap(),
                safety_stock_days: 0,
                ordering_cost: None,
                holding_cost_annual: None,
                preferred_supplier_id: None,
                default_location_id: Some(ids.loc_a1),
                asset_status: None,
                maintenance_notes: None,
                next_maintenance_date: None,
                last_unit_cost: None,
                last_sale_price: None,
                currency: None,
                notes: None,
                status: EntityStatus::Active,
                version: 1,
                updated_at: ts.clone(),
            },
            ItemProjection {
                id: ids.item_alcohol,
                workspace_id: ids.ws_a,
                sku: Some("ALC-70".to_string()),
                barcode: Some("7500002".to_string()),
                qr_token: "qr-alc".to_string(),
                name: "Alcohol Antiseptico".to_string(),
                photo_media_id: None,
                template_item_code: None,
                item_kind: ItemKind::ExpirableConsumable,
                category: "Salud".to_string(),
                custom_attributes_json: "{}".to_string(),
                base_unit: CountingUnit::Bottle,
                pack_size_note: None,
                thresholds: StockThresholds::new(4, 12).unwrap(),
                safety_stock_days: 0,
                ordering_cost: None,
                holding_cost_annual: None,
                preferred_supplier_id: None,
                default_location_id: Some(ids.loc_a2),
                asset_status: None,
                maintenance_notes: None,
                next_maintenance_date: None,
                last_unit_cost: None,
                last_sale_price: None,
                currency: None,
                notes: None,
                status: EntityStatus::Active,
                version: 1,
                updated_at: ts.clone(),
            },
            ItemProjection {
                id: ids.item_drill,
                workspace_id: ids.ws_a,
                sku: Some("DRL-18V".to_string()),
                barcode: None,
                qr_token: "qr-drl".to_string(),
                name: "Taladro Industrial".to_string(),
                photo_media_id: None,
                template_item_code: None,
                item_kind: ItemKind::ReusableAsset,
                category: "Herramientas".to_string(),
                custom_attributes_json: "{}".to_string(),
                base_unit: CountingUnit::Unit,
                pack_size_note: None,
                thresholds: StockThresholds::new(1, 2).unwrap(),
                safety_stock_days: 0,
                ordering_cost: None,
                holding_cost_annual: None,
                preferred_supplier_id: None,
                default_location_id: Some(ids.loc_a1),
                asset_status: Some(AssetStatus::Operational),
                maintenance_notes: Some("Revision trimestral".to_string()),
                next_maintenance_date: Some(NaiveDate::from_ymd_opt(2027, 3, 1).unwrap()),
                last_unit_cost: None,
                last_sale_price: None,
                currency: None,
                notes: None,
                status: EntityStatus::Active,
                version: 1,
                updated_at: ts.clone(),
            },
        ],
        item_uoms: Vec::new(),
        stock_balances: vec![
            StockBalanceProjection {
                workspace_id: ids.ws_a,
                item_id: ids.item_gloves,
                location_id: ids.loc_a1,
                qty_on_hand: 4,
                updated_at: ts.clone(),
            },
            StockBalanceProjection {
                workspace_id: ids.ws_a,
                item_id: ids.item_alcohol,
                location_id: ids.loc_a2,
                qty_on_hand: 8,
                updated_at: ts.clone(),
            },
        ],
        batches: vec![
            BatchProjection {
                id: Uuid::now_v7(),
                workspace_id: ids.ws_a,
                item_id: ids.item_alcohol,
                location_id: ids.loc_a2,
                batch_code: "LOTE-VENCIDO".to_string(),
                expires_at: NaiveDate::from_ymd_opt(2026, 12, 10).unwrap(),
                qty_remaining: 2,
                status: BatchStatus::Active,
                quarantine_reason: None,
                version: 1,
                updated_at: ts.clone(),
            },
            BatchProjection {
                id: Uuid::now_v7(),
                workspace_id: ids.ws_a,
                item_id: ids.item_alcohol,
                location_id: ids.loc_a2,
                batch_code: "LOTE-30D".to_string(),
                expires_at: NaiveDate::from_ymd_opt(2027, 1, 5).unwrap(),
                qty_remaining: 6,
                status: BatchStatus::Active,
                quarantine_reason: None,
                version: 1,
                updated_at: ts.clone(),
            },
            BatchProjection {
                id: ids.quarantined_batch,
                workspace_id: ids.ws_a,
                item_id: ids.item_alcohol,
                location_id: ids.loc_a2,
                batch_code: "LOTE-CUARENTENA".to_string(),
                expires_at: NaiveDate::from_ymd_opt(2027, 6, 1).unwrap(),
                qty_remaining: 3,
                status: BatchStatus::Quarantined,
                quarantine_reason: Some("Sello danado".to_string()),
                version: 1,
                updated_at: ts.clone(),
            },
        ],
        rfid_tags: Vec::new(),
        movements: Vec::new(),
        restock_orders: Vec::new(),
        restock_order_items: Vec::new(),
        cycle_counts: Vec::new(),
        incidents: vec![IncidentProjection {
            id: Uuid::now_v7(),
            workspace_id: ids.ws_a,
            incident_type: IncidentType::Damaged,
            item_id: Some(ids.item_alcohol),
            location_id: Some(ids.loc_a2),
            restock_order_id: None,
            batch_id: None,
            scan_session_id: None,
            unknown_epc: None,
            photo_media_id: None,
            notes: Some("Caja golpeada en muelle".to_string()),
            resolution_note: None,
            status: IncidentStatus::Open,
            actor_user_id: None,
            resolved_by_user_id: None,
            created_at: ts,
            resolved_at: None,
        }],
    };
    storage.apply_snapshot(&snapshot).unwrap();
}

fn seed_workspace_b(storage: &mut Storage, ids: &FixtureIds) {
    let ts = "2026-12-18T00:00:00Z".to_string();
    let snapshot = SnapshotProjection {
        workspace: WorkspaceContextProjection {
            workspace_id: ids.ws_b,
            name: "Sucursal Norte".to_string(),
            time_zone: "UTC".to_string(),
            default_currency: "USD".to_string(),
            role: WorkspaceRole::Owner,
            permissions: WorkspacePermissions::owner_all(),
            updated_at: ts.clone(),
        },
        cursor: 50,
        snapshot_at: ts.clone(),
        locations: vec![LocationProjection {
            id: ids.loc_b1,
            workspace_id: ids.ws_b,
            parent_id: None,
            name: "Estante 1".to_string(),
            code: "EST-1".to_string(),
            location_type: LocationType::Rack,
            location_role: LocationRole::PickFace,
            qr_token: "qr-loc-b1".to_string(),
            rfid_epc: None,
            map_x: None,
            map_y: None,
            status: EntityStatus::Active,
            version: 1,
            updated_at: ts.clone(),
        }],
        suppliers: Vec::new(),
        categories: Vec::new(),
        items: vec![ItemProjection {
            id: ids.item_b,
            workspace_id: ids.ws_b,
            sku: Some("B-01".to_string()),
            barcode: None,
            qr_token: "qr-b".to_string(),
            name: "Cinta Embalar".to_string(),
            photo_media_id: None,
            template_item_code: None,
            item_kind: ItemKind::Consumable,
            category: "Empaque".to_string(),
            custom_attributes_json: "{}".to_string(),
            base_unit: CountingUnit::Roll,
            pack_size_note: None,
            thresholds: StockThresholds::new(2, 6).unwrap(),
            safety_stock_days: 0,
            ordering_cost: None,
            holding_cost_annual: None,
            preferred_supplier_id: None,
            default_location_id: Some(ids.loc_b1),
            asset_status: None,
            maintenance_notes: None,
            next_maintenance_date: None,
            last_unit_cost: None,
            last_sale_price: None,
            currency: None,
            notes: None,
            status: EntityStatus::Active,
            version: 1,
            updated_at: ts.clone(),
        }],
        item_uoms: Vec::new(),
        stock_balances: vec![StockBalanceProjection {
            workspace_id: ids.ws_b,
            item_id: ids.item_b,
            location_id: ids.loc_b1,
            qty_on_hand: 10,
            updated_at: ts,
        }],
        batches: Vec::new(),
        rfid_tags: Vec::new(),
        movements: Vec::new(),
        restock_orders: Vec::new(),
        restock_order_items: Vec::new(),
        cycle_counts: Vec::new(),
        incidents: Vec::new(),
    };
    storage.apply_snapshot(&snapshot).unwrap();
}

#[test]
fn disk_wal_and_offline_minus_plus_one_survive_close_and_reopen() {
    let temp = TempDb::new("offline-restart");
    let ids = build_fixture_ids();

    {
        let mut storage = Storage::open(&temp.path).unwrap();
        let pragmas = storage.pragma_status().unwrap();
        assert!(pragmas.journal_mode.eq_ignore_ascii_case("wal"));
        assert!(pragmas.foreign_keys);
        assert_eq!(pragmas.synchronous, 1);
        assert_eq!(pragmas.busy_timeout_ms, 5000);

        seed_workspace_a(&mut storage, &ids);

        // Using a quarantined batch explicitly must be blocked.
        let quarantined_err = storage
            .enqueue_stock_movement(EnqueueMovementInput {
                workspace_id: ids.ws_a,
                item_id: ids.item_alcohol,
                location_id: ids.loc_a2,
                movement_kind: MovementKind::UsageOut,
                capture_method: CaptureMethod::Manual,
                qty_delta: -1,
                batch_id: Some(ids.quarantined_batch),
                reason: None,
                depends_on: Vec::new(),
            })
            .unwrap_err();
        assert!(matches!(quarantined_err, StorageError::InvalidInput { .. }));

        // -1 on gloves (4 -> 3) and +2 with batch/expiry on alcohol (8 -> 10)
        storage
            .enqueue_stock_movement(EnqueueMovementInput {
                workspace_id: ids.ws_a,
                item_id: ids.item_gloves,
                location_id: ids.loc_a1,
                movement_kind: MovementKind::UsageOut,
                capture_method: CaptureMethod::Manual,
                qty_delta: -1,
                batch_id: None,
                reason: None,
                depends_on: Vec::new(),
            })
            .unwrap();
        storage
            .enqueue_extended_movement(magatzem_storage::EnqueueExtendedMovementInput {
                base: EnqueueMovementInput {
                    workspace_id: ids.ws_a,
                    item_id: ids.item_alcohol,
                    location_id: ids.loc_a2,
                    movement_kind: MovementKind::PurchaseIn,
                    capture_method: CaptureMethod::Qr,
                    qty_delta: 2,
                    batch_id: None,
                    reason: None,
                    depends_on: Vec::new(),
                },
                target_location_id: None,
                batch_code: Some("LOT-ALC-NEW".to_string()),
                expires_at: NaiveDate::from_ymd_opt(2027, 6, 1),
                rfid_tag_id: None,
                unit_cost: None,
                unit_sale_price: None,
                currency: None,
                new_asset_status: None,
            })
            .unwrap();
    }

    let reopened = Storage::open(&temp.path).unwrap();
    let gloves_bal = reopened
        .folded_balance_at(ids.ws_a, ids.item_gloves, ids.loc_a1)
        .unwrap();
    assert_eq!(gloves_bal.accepted_qty, 4);
    assert_eq!(gloves_bal.pending_delta, -1);
    assert_eq!(gloves_bal.folded_qty, 3);

    let dashboard = reopened
        .query_dashboard(&DashboardQuery {
            workspace_id: ids.ws_a,
            local_civil_date: NaiveDate::from_ymd_opt(2026, 12, 18).unwrap(),
            location_id: None,
            item_kind: None,
            search: None,
        })
        .unwrap();
    assert_eq!(dashboard.alerts.pending_review_count, 0);
    assert_eq!(dashboard.alerts.low_stock_count, 1);
    assert_eq!(dashboard.alerts.out_of_stock_count, 1);
    assert_eq!(dashboard.alerts.expired_count, 1);
    assert_eq!(dashboard.alerts.expiring_30d_count, 1);
    assert_eq!(dashboard.alerts.open_incidents_count, 1);
}

#[test]
fn applied_receipt_updates_view_cursor_and_clears_outbox_across_restart() {
    let temp = TempDb::new("applied-receipt");
    let ids = build_fixture_ids();

    let op_id = {
        let mut storage = Storage::open(&temp.path).unwrap();
        seed_workspace_a(&mut storage, &ids);
        let enqueued = storage
            .enqueue_stock_movement(EnqueueMovementInput {
                workspace_id: ids.ws_a,
                item_id: ids.item_gloves,
                location_id: ids.loc_a1,
                movement_kind: MovementKind::UsageOut,
                capture_method: CaptureMethod::Manual,
                qty_delta: -1,
                batch_id: None,
                reason: None,
                depends_on: Vec::new(),
            })
            .unwrap();
        storage
            .apply_sync_receipt(
                enqueued.operation_id,
                SyncReceiptResolution::Applied {
                    workspace_id: ids.ws_a,
                    cursor: 145,
                    updated_balances: vec![StockBalanceProjection {
                        workspace_id: ids.ws_a,
                        item_id: ids.item_gloves,
                        location_id: ids.loc_a1,
                        qty_on_hand: 3,
                        updated_at: "2026-12-18T00:05:00Z".to_string(),
                    }],
                },
            )
            .unwrap();
        enqueued.operation_id
    };

    let reopened = Storage::open(&temp.path).unwrap();
    let bal = reopened
        .folded_balance_at(ids.ws_a, ids.item_gloves, ids.loc_a1)
        .unwrap();
    assert_eq!(bal.accepted_qty, 3);
    assert_eq!(bal.pending_delta, 0);
    assert_eq!(bal.folded_qty, 3);

    assert!(reopened.list_outbox_pending().unwrap().is_empty());
    assert!(reopened.list_pending_review().unwrap().is_empty());

    let sync_state = reopened.sync_state(ids.ws_a).unwrap().unwrap();
    assert_eq!(sync_state.last_cursor, 145);

    assert!(!reopened.has_local_intent(op_id).unwrap());
}

#[test]
fn conflicts_and_media_failures_disable_folding_and_persist_in_por_revisar() {
    let temp = TempDb::new("conflicts-and-media");
    let ids = build_fixture_ids();

    let (op_stock_conflict, op_version_conflict, op_forbidden, media_id) = {
        let mut storage = Storage::open(&temp.path).unwrap();
        seed_workspace_a(&mut storage, &ids);

        let m1 = storage
            .enqueue_stock_movement(EnqueueMovementInput {
                workspace_id: ids.ws_a,
                item_id: ids.item_gloves,
                location_id: ids.loc_a1,
                movement_kind: MovementKind::UsageOut,
                capture_method: CaptureMethod::Manual,
                qty_delta: -1,
                batch_id: None,
                reason: None,
                depends_on: Vec::new(),
            })
            .unwrap();

        let m2 = storage
            .enqueue_outbox_operation(EnqueueOutboxInput {
                action: "UpdateItem".to_string(),
                entity_type: "item".to_string(),
                entity_id: ids.item_gloves.to_string(),
                payload_json: r#"{"expectedVersion":1,"name":"Guantes Nitrilo M v2"}"#.to_string(),
                depends_on: Vec::new(),
                intent: None,
            })
            .unwrap();

        let media = storage
            .enqueue_offline_media(OfflineMediaInput {
                media_id: None,
                purpose: MediaPurpose::IncidentPhoto,
                local_path: "cache/media/inc-99.webp".to_string(),
                mime_type: "image/webp".to_string(),
                byte_size: 98_000,
                sha256: "c".repeat(64),
            })
            .unwrap();
        let m3 = storage
            .enqueue_outbox_operation(EnqueueOutboxInput {
                action: "CreateIncident".to_string(),
                entity_type: "incident".to_string(),
                entity_id: Uuid::now_v7().to_string(),
                payload_json: format!(
                    r#"{{"incidentType":"damaged","photoMediaId":"{}"}}"#,
                    media.media_id
                ),
                depends_on: vec![media.media_id],
                intent: None,
            })
            .unwrap();

        storage
            .update_media_upload_status(
                media.media_id,
                MediaUploadStatus::Failed,
                Some("503 Garage temporarily unavailable"),
            )
            .unwrap();

        storage
            .apply_sync_receipt(
                m1.operation_id,
                SyncReceiptResolution::Conflict {
                    error_code: ApiErrorCode::InsufficientStock,
                    error_message: Some("Stock remoto ya fue consumido".to_string()),
                },
            )
            .unwrap();
        storage
            .apply_sync_receipt(
                m2.operation_id,
                SyncReceiptResolution::Conflict {
                    error_code: ApiErrorCode::VersionConflict,
                    error_message: Some("Version 2 vigente en servidor".to_string()),
                },
            )
            .unwrap();
        storage
            .apply_sync_receipt(
                m3.operation_id,
                SyncReceiptResolution::Rejected {
                    error_code: ApiErrorCode::ForbiddenPermission,
                    error_message: Some("Permiso inventory_use revocado".to_string()),
                },
            )
            .unwrap();

        (m1.operation_id, m2.operation_id, m3.operation_id, media.media_id)
    };

    let reopened = Storage::open(&temp.path).unwrap();

    let gloves_bal = reopened
        .folded_balance_at(ids.ws_a, ids.item_gloves, ids.loc_a1)
        .unwrap();
    assert_eq!(gloves_bal.accepted_qty, 4);
    assert_eq!(gloves_bal.pending_delta, 0);
    assert_eq!(gloves_bal.folded_qty, 4);

    let review = reopened.list_pending_review().unwrap();
    assert_eq!(review.len(), 3);

    let stock_entry = review
        .iter()
        .find(|e| e.operation_id == op_stock_conflict)
        .unwrap();
    assert_eq!(stock_entry.status, OutboxStatus::Conflict);
    assert_eq!(stock_entry.error_code, Some(ApiErrorCode::InsufficientStock));
    assert_eq!(stock_entry.intent_active, Some(false));

    let version_entry = review
        .iter()
        .find(|e| e.operation_id == op_version_conflict)
        .unwrap();
    assert_eq!(version_entry.status, OutboxStatus::Conflict);
    assert_eq!(version_entry.error_code, Some(ApiErrorCode::VersionConflict));

    let forbidden_entry = review
        .iter()
        .find(|e| e.operation_id == op_forbidden)
        .unwrap();
    assert_eq!(forbidden_entry.status, OutboxStatus::Rejected);
    assert_eq!(
        forbidden_entry.error_code,
        Some(ApiErrorCode::ForbiddenPermission)
    );

    let media_entry = reopened.get_media_entry(media_id).unwrap().unwrap();
    assert_eq!(media_entry.upload_status, MediaUploadStatus::Failed);
    assert_eq!(
        media_entry.last_error.as_deref(),
        Some("503 Garage temporarily unavailable")
    );

    let dashboard = reopened
        .query_dashboard(&DashboardQuery {
            workspace_id: ids.ws_a,
            local_civil_date: NaiveDate::from_ymd_opt(2026, 12, 18).unwrap(),
            location_id: None,
            item_kind: None,
            search: None,
        })
        .unwrap();
    assert_eq!(dashboard.alerts.pending_review_count, 3);
    assert_eq!(dashboard.alerts.failed_media_count, 1);
}

#[test]
fn workspace_isolation_dashboard_filters_and_read_permission_behave_accurately() {
    let mut storage = Storage::open_in_memory().unwrap();
    let ids = build_fixture_ids();
    seed_workspace_a(&mut storage, &ids);
    seed_workspace_b(&mut storage, &ids);

    // Offline -2 in workspace A must never affect workspace B.
    storage
        .enqueue_stock_movement(EnqueueMovementInput {
            workspace_id: ids.ws_a,
            item_id: ids.item_gloves,
            location_id: ids.loc_a1,
            movement_kind: MovementKind::UsageOut,
            capture_method: CaptureMethod::Manual,
            qty_delta: -2,
            batch_id: None,
            reason: None,
            depends_on: Vec::new(),
        })
        .unwrap();

    let bal_b = storage
        .folded_balance_at(ids.ws_b, ids.item_b, ids.loc_b1)
        .unwrap();
    assert_eq!(bal_b.folded_qty, 10);

    let expirable_only = storage
        .query_dashboard(&DashboardQuery {
            workspace_id: ids.ws_a,
            local_civil_date: NaiveDate::from_ymd_opt(2026, 12, 18).unwrap(),
            location_id: None,
            item_kind: Some(ItemKind::ExpirableConsumable),
            search: None,
        })
        .unwrap();
    assert_eq!(expirable_only.items.len(), 1);
    assert_eq!(expirable_only.items[0].item_id, ids.item_alcohol);
    assert!(expirable_only.items[0].has_expired_batch);
    assert!(expirable_only.items[0].has_expiring_30d_batch);
    assert_eq!(expirable_only.items[0].stock_status, StockStatus::Ok);

    let search_gloves = storage
        .query_dashboard(&DashboardQuery {
            workspace_id: ids.ws_a,
            local_civil_date: NaiveDate::from_ymd_opt(2026, 12, 18).unwrap(),
            location_id: Some(ids.loc_a1),
            item_kind: None,
            search: Some("glv".to_string()),
        })
        .unwrap();
    assert_eq!(search_gloves.items.len(), 1);
    assert_eq!(search_gloves.items[0].item_id, ids.item_gloves);
    assert_eq!(search_gloves.items[0].folded_qty, 2);
    assert_eq!(search_gloves.items[0].stock_status, StockStatus::LowStock);
    assert_eq!(search_gloves.items[0].suggested_restock_qty, 8);

    // Revoking inventory_read via projector blocks dashboard reads without raw SQL.
    let no_read_perms = WorkspacePermissions {
        inventory_read: PermissionGrant::None,
        ..WorkspacePermissions::none()
    };
    storage
        .apply_workspace_context(&WorkspaceContextProjection {
            workspace_id: ids.ws_b,
            name: "Sucursal Norte".to_string(),
            time_zone: "UTC".to_string(),
            default_currency: "USD".to_string(),
            role: WorkspaceRole::Member,
            permissions: no_read_perms,
            updated_at: "2026-12-18T01:00:00.000000Z".to_string(),
        })
        .unwrap();
    let denied = storage
        .query_dashboard(&DashboardQuery {
            workspace_id: ids.ws_b,
            local_civil_date: NaiveDate::from_ymd_opt(2026, 12, 18).unwrap(),
            location_id: None,
            item_kind: None,
            search: None,
        })
        .unwrap_err();
    assert!(matches!(
        denied,
        StorageError::ForbiddenPermission {
            permission: "inventory_read"
        }
    ));
}

#[test]
fn multi_location_unlocated_zero_stock_and_inactive_batches_remain_consistent() {
    let mut storage = Storage::open_in_memory().unwrap();
    let ws = Uuid::now_v7();
    let loc_pick = Uuid::now_v7();
    let loc_res = Uuid::now_v7();
    let loc_inactive = Uuid::now_v7();
    let item_multi = Uuid::now_v7();
    let item_unlocated = Uuid::now_v7();
    let item_archived = Uuid::now_v7();
    let ts = "2026-12-18T00:00:00.000000Z".to_string();

    let snapshot = SnapshotProjection {
        workspace: WorkspaceContextProjection {
            workspace_id: ws,
            name: "Multi Loc WS".to_string(),
            time_zone: "UTC".to_string(),
            default_currency: "USD".to_string(),
            role: WorkspaceRole::Owner,
            permissions: WorkspacePermissions::owner_all(),
            updated_at: ts.clone(),
        },
        cursor: 10,
        snapshot_at: ts.clone(),
        locations: vec![
            LocationProjection {
                id: loc_pick,
                workspace_id: ws,
                parent_id: None,
                name: "Pick Face".to_string(),
                code: "PF-1".to_string(),
                location_type: LocationType::Bin,
                location_role: LocationRole::PickFace,
                qr_token: "qr-pf".to_string(),
                rfid_epc: None,
                map_x: None,
                map_y: None,
                status: EntityStatus::Active,
                version: 1,
                updated_at: ts.clone(),
            },
            LocationProjection {
                id: loc_res,
                workspace_id: ws,
                parent_id: None,
                name: "Reserva".to_string(),
                code: "RES-1".to_string(),
                location_type: LocationType::Zone,
                location_role: LocationRole::Reserve,
                qr_token: "qr-res".to_string(),
                rfid_epc: None,
                map_x: None,
                map_y: None,
                status: EntityStatus::Active,
                version: 1,
                updated_at: ts.clone(),
            },
            LocationProjection {
                id: loc_inactive,
                workspace_id: ws,
                parent_id: None,
                name: "Estante Cerrado".to_string(),
                code: "OLD-1".to_string(),
                location_type: LocationType::Rack,
                location_role: LocationRole::Reserve,
                qr_token: "qr-old".to_string(),
                rfid_epc: None,
                map_x: None,
                map_y: None,
                status: EntityStatus::Inactive,
                version: 1,
                updated_at: ts.clone(),
            },
        ],
        categories: Vec::new(),
        suppliers: Vec::new(),
        items: vec![
            // Multi-location item: 1 in PickFace + 5 in Reserve = 6 total (> min_stock 3, par_level 10)
            ItemProjection {
                id: item_multi,
                workspace_id: ws,
                sku: Some("MULTI-1".to_string()),
                barcode: None,
                qr_token: "qr-multi".to_string(),
                name: "Cinta Industrial".to_string(),
                photo_media_id: None,
                template_item_code: None,
                item_kind: ItemKind::ExpirableConsumable,
                category: "Empaque".to_string(),
                custom_attributes_json: "{}".to_string(),
                base_unit: CountingUnit::Roll,
                pack_size_note: None,
                thresholds: StockThresholds::new(3, 10).unwrap(),
                safety_stock_days: 0,
                ordering_cost: None,
                holding_cost_annual: None,
                preferred_supplier_id: None,
                default_location_id: Some(loc_pick),
                asset_status: None,
                maintenance_notes: None,
                next_maintenance_date: None,
                last_unit_cost: None,
                last_sale_price: None,
                currency: None,
                notes: None,
                status: EntityStatus::Active,
                version: 1,
                updated_at: ts.clone(),
            },
            // Active item with no stock_balances_view row and default_location_id = None
            ItemProjection {
                id: item_unlocated,
                workspace_id: ws,
                sku: Some("UNLOC-0".to_string()),
                barcode: None,
                qr_token: "qr-unloc".to_string(),
                name: "Sellador Nuevo".to_string(),
                photo_media_id: None,
                template_item_code: None,
                item_kind: ItemKind::Consumable,
                category: "Quimicos".to_string(),
                custom_attributes_json: "{}".to_string(),
                base_unit: CountingUnit::Bottle,
                pack_size_note: None,
                thresholds: StockThresholds::new(2, 6).unwrap(),
                safety_stock_days: 0,
                ordering_cost: None,
                holding_cost_annual: None,
                preferred_supplier_id: None,
                default_location_id: None,
                asset_status: None,
                maintenance_notes: None,
                next_maintenance_date: None,
                last_unit_cost: None,
                last_sale_price: None,
                currency: None,
                notes: None,
                status: EntityStatus::Active,
                version: 1,
                updated_at: ts.clone(),
            },
            // Inactive item with an expired batch that must not trigger alerts
            ItemProjection {
                id: item_archived,
                workspace_id: ws,
                sku: Some("ARC-1".to_string()),
                barcode: None,
                qr_token: "qr-arc".to_string(),
                name: "Item Archivado".to_string(),
                photo_media_id: None,
                template_item_code: None,
                item_kind: ItemKind::ExpirableConsumable,
                category: "Archivo".to_string(),
                custom_attributes_json: "{}".to_string(),
                base_unit: CountingUnit::Unit,
                pack_size_note: None,
                thresholds: StockThresholds::new(1, 2).unwrap(),
                safety_stock_days: 0,
                ordering_cost: None,
                holding_cost_annual: None,
                preferred_supplier_id: None,
                default_location_id: None,
                asset_status: None,
                maintenance_notes: None,
                next_maintenance_date: None,
                last_unit_cost: None,
                last_sale_price: None,
                currency: None,
                notes: None,
                status: EntityStatus::Inactive,
                version: 1,
                updated_at: ts.clone(),
            },
        ],
        item_uoms: Vec::new(),
        stock_balances: vec![
            StockBalanceProjection {
                workspace_id: ws,
                item_id: item_multi,
                location_id: loc_pick,
                qty_on_hand: 1,
                updated_at: ts.clone(),
            },
            StockBalanceProjection {
                workspace_id: ws,
                item_id: item_multi,
                location_id: loc_res,
                qty_on_hand: 5,
                updated_at: ts.clone(),
            },
        ],
        batches: vec![
            // Expired batch belonging to inactive item -> must be excluded
            BatchProjection {
                id: Uuid::now_v7(),
                workspace_id: ws,
                item_id: item_archived,
                location_id: loc_pick,
                batch_code: "ARC-EXP".to_string(),
                expires_at: NaiveDate::from_ymd_opt(2026, 12, 1).unwrap(),
                qty_remaining: 4,
                status: BatchStatus::Active,
                quarantine_reason: None,
                version: 1,
                updated_at: ts.clone(),
            },
            // Expiring 30d batch at inactive location -> must be excluded
            BatchProjection {
                id: Uuid::now_v7(),
                workspace_id: ws,
                item_id: item_multi,
                location_id: loc_inactive,
                batch_code: "OLD-LOC".to_string(),
                expires_at: NaiveDate::from_ymd_opt(2026, 12, 25).unwrap(),
                qty_remaining: 2,
                status: BatchStatus::Active,
                quarantine_reason: None,
                version: 1,
                updated_at: ts.clone(),
            },
        ],
        rfid_tags: Vec::new(),
        movements: Vec::new(),
        restock_orders: Vec::new(),
        restock_order_items: Vec::new(),
        cycle_counts: Vec::new(),
        incidents: Vec::new(),
    };
    storage.apply_snapshot(&snapshot).unwrap();

    let dash = storage
        .query_dashboard(&DashboardQuery {
            workspace_id: ws,
            local_civil_date: NaiveDate::from_ymd_opt(2026, 12, 18).unwrap(),
            location_id: None,
            item_kind: None,
            search: None,
        })
        .unwrap();

    assert_eq!(dash.alerts.out_of_stock_count, 1);
    assert_eq!(dash.alerts.low_stock_count, 0);
    assert_eq!(dash.alerts.expired_count, 0);
    assert_eq!(dash.alerts.expiring_30d_count, 0);

    // Unlocated zero-stock item appears in items with location_id = None and OutOfStock status.
    let unloc_row = dash
        .items
        .iter()
        .find(|r| r.item_id == item_unlocated)
        .unwrap();
    assert_eq!(unloc_row.location_id, None);
    assert_eq!(unloc_row.location_name, None);
    assert_eq!(unloc_row.folded_qty, 0);
    assert_eq!(unloc_row.item_total_folded_qty, 0);
    assert_eq!(unloc_row.stock_status, StockStatus::OutOfStock);
    assert_eq!(unloc_row.suggested_restock_qty, 6);

    // Multi-location rows share item_total_folded_qty = 6, StockStatus::Ok, suggested_restock_qty = 4.
    let multi_rows: Vec<_> = dash
        .items
        .iter()
        .filter(|r| r.item_id == item_multi)
        .collect();
    assert_eq!(multi_rows.len(), 2);
    for row in multi_rows {
        assert_eq!(row.item_total_folded_qty, 6);
        assert_eq!(row.stock_status, StockStatus::Ok);
        assert_eq!(row.suggested_restock_qty, 4);
    }
}

#[test]
fn schema_version_receipt_workspace_guard_and_duplicate_location_name_tie_breaker() {
    let mut storage = Storage::open_in_memory().unwrap();
    assert_eq!(storage.schema_version().unwrap(), 6);

    let ids = build_fixture_ids();
    seed_workspace_a(&mut storage, &ids);
    seed_workspace_b(&mut storage, &ids);

    // Enqueue movement in workspace A and try to mark it Applied under workspace B -> must reject.
    let mv = storage
        .enqueue_stock_movement(EnqueueMovementInput {
            workspace_id: ids.ws_a,
            item_id: ids.item_gloves,
            location_id: ids.loc_a1,
            movement_kind: MovementKind::UsageOut,
            capture_method: CaptureMethod::Manual,
            qty_delta: -1,
            batch_id: None,
            reason: None,
            depends_on: Vec::new(),
        })
        .unwrap();

    let mismatch = storage
        .apply_sync_receipt(
            mv.operation_id,
            SyncReceiptResolution::Applied {
                workspace_id: ids.ws_b,
                cursor: 99,
                updated_balances: Vec::new(),
            },
        )
        .unwrap_err();
    assert!(matches!(mismatch, StorageError::InvalidInput { .. }));
    assert!(storage.has_local_intent(mv.operation_id).unwrap());

    // Two active locations with identical display name sort deterministically by location_id.
    let ts = "2026-12-18T00:00:00.000000Z".to_string();
    let loc_1 = Uuid::from_bytes([0, 0, 0, 0, 0, 0, 0x70, 0, 0x80, 0, 0, 0, 0, 0, 0, 0x01]);
    let loc_2 = Uuid::from_bytes([0, 0, 0, 0, 0, 0, 0x70, 0, 0x80, 0, 0, 0, 0, 0, 0, 0x02]);
    let ws_dup = Uuid::now_v7();
    let item_dup = Uuid::now_v7();
    storage
        .apply_snapshot(&SnapshotProjection {
            workspace: WorkspaceContextProjection {
                workspace_id: ws_dup,
                name: "Dup Loc WS".to_string(),
                time_zone: "UTC".to_string(),
                default_currency: "USD".to_string(),
                role: WorkspaceRole::Owner,
                permissions: WorkspacePermissions::owner_all(),
                updated_at: ts.clone(),
            },
            cursor: 1,
            snapshot_at: ts.clone(),
            locations: vec![
                LocationProjection {
                    id: loc_2,
                    workspace_id: ws_dup,
                    parent_id: None,
                    name: "Estante Comun".to_string(),
                    code: "EST-2".to_string(),
                    location_type: LocationType::Rack,
                    location_role: LocationRole::PickFace,
                    qr_token: "qr-dup-2".to_string(),
                    rfid_epc: None,
                    map_x: None,
                    map_y: None,
                    status: EntityStatus::Active,
                    version: 1,
                    updated_at: ts.clone(),
                },
                LocationProjection {
                    id: loc_1,
                    workspace_id: ws_dup,
                    parent_id: None,
                    name: "Estante Comun".to_string(),
                    code: "EST-1".to_string(),
                    location_type: LocationType::Rack,
                    location_role: LocationRole::Reserve,
                    qr_token: "qr-dup-1".to_string(),
                    rfid_epc: None,
                    map_x: None,
                    map_y: None,
                    status: EntityStatus::Active,
                    version: 1,
                    updated_at: ts.clone(),
                },
            ],
            categories: Vec::new(),
            suppliers: Vec::new(),
            items: vec![ItemProjection {
                id: item_dup,
                workspace_id: ws_dup,
                sku: Some("DUP-1".to_string()),
                barcode: None,
                qr_token: "qr-item-dup".to_string(),
                name: "Tornillo".to_string(),
                photo_media_id: None,
                template_item_code: None,
                item_kind: ItemKind::Consumable,
                category: "Ferreteria".to_string(),
                custom_attributes_json: "{}".to_string(),
                base_unit: CountingUnit::Unit,
                pack_size_note: None,
                thresholds: StockThresholds::new(1, 5).unwrap(),
                safety_stock_days: 0,
                ordering_cost: None,
                holding_cost_annual: None,
                preferred_supplier_id: None,
                default_location_id: Some(loc_1),
                asset_status: None,
                maintenance_notes: None,
                next_maintenance_date: None,
                last_unit_cost: None,
                last_sale_price: None,
                currency: None,
                notes: None,
                status: EntityStatus::Active,
                version: 1,
                updated_at: ts.clone(),
            }],
            item_uoms: Vec::new(),
            stock_balances: vec![
                StockBalanceProjection {
                    workspace_id: ws_dup,
                    item_id: item_dup,
                    location_id: loc_2,
                    qty_on_hand: 3,
                    updated_at: ts.clone(),
                },
                StockBalanceProjection {
                    workspace_id: ws_dup,
                    item_id: item_dup,
                    location_id: loc_1,
                    qty_on_hand: 4,
                    updated_at: ts,
                },
            ],
            batches: Vec::new(),
            rfid_tags: Vec::new(),
            movements: Vec::new(),
            restock_orders: Vec::new(),
            restock_order_items: Vec::new(),
            cycle_counts: Vec::new(),
            incidents: Vec::new(),
        })
        .unwrap();

    let dash = storage
        .query_dashboard(&DashboardQuery {
            workspace_id: ws_dup,
            local_civil_date: NaiveDate::from_ymd_opt(2026, 12, 18).unwrap(),
            location_id: None,
            item_kind: None,
            search: None,
        })
        .unwrap();
    assert_eq!(dash.items.len(), 2);
    assert_eq!(dash.items[0].location_id, Some(loc_1));
    assert_eq!(dash.items[1].location_id, Some(loc_2));
}


#[test]
fn local_meta_device_id_workspace_binding_and_secret_key_guard() {
    let temp = TempDb::new("local-meta-bind");
    let ids = build_fixture_ids();

    let device_id = {
        let mut storage = Storage::open(&temp.path).unwrap();
        let dev_1 = storage.get_or_create_device_id().unwrap();
        let dev_2 = storage.get_or_create_device_id().unwrap();
        assert_eq!(dev_1, dev_2);
        assert_eq!(dev_1.get_version_num(), 7);

        storage.set_local_meta(META_LAST_SSE_EVENT_ID, "evt-42").unwrap();
        assert_eq!(
            storage.get_local_meta(META_LAST_SSE_EVENT_ID).unwrap().as_deref(),
            Some("evt-42")
        );

        // Non-allowlisted and exclusively-managed keys must be rejected by set_local_meta and delete_local_meta.
        for bad_key in [
            META_DEVICE_ID,
            META_BOUND_WORKSPACE_ID,
            "access_token",
            "refreshToken",
            "user_password",
            "api_secret",
            "access",
            "refresh",
            "bearer",
            "session",
            "api_key",
        ] {
            let set_err = storage.set_local_meta(bad_key, "sensitive").unwrap_err();
            assert!(matches!(set_err, StorageError::InvalidInput { .. }));
            let del_err = storage.delete_local_meta(bad_key).unwrap_err();
            assert!(matches!(del_err, StorageError::InvalidInput { .. }));
        }

        storage.bind_workspace(ids.ws_a).unwrap();
        assert_eq!(storage.bound_workspace_id().unwrap(), Some(ids.ws_a));

        // Re-binding same workspace is idempotent; different workspace returns WorkspaceMismatch.
        storage.bind_workspace(ids.ws_a).unwrap();
        let mismatch = storage.bind_workspace(ids.ws_b).unwrap_err();
        assert!(matches!(
            mismatch,
            StorageError::WorkspaceMismatch {
                expected,
                actual,
            } if expected == ids.ws_a && actual == ids.ws_b
        ));

        // Applying incremental changes for another workspace must also fail with WorkspaceMismatch.
        let change_err = storage
            .apply_sync_changes(ids.ws_b, &[], 5, "2026-12-18T00:10:00Z")
            .unwrap_err();
        assert!(matches!(change_err, StorageError::WorkspaceMismatch { .. }));

        dev_1
    };

    let mut reopened = Storage::open(&temp.path).unwrap();
    assert_eq!(reopened.get_or_create_device_id().unwrap(), device_id);
    assert_eq!(reopened.bound_workspace_id().unwrap(), Some(ids.ws_a));
    assert_eq!(
        reopened.get_local_meta(META_LAST_SSE_EVENT_ID).unwrap().as_deref(),
        Some("evt-42")
    );
    reopened.delete_local_meta(META_LAST_SSE_EVENT_ID).unwrap();
    assert_eq!(reopened.get_local_meta(META_LAST_SSE_EVENT_ID).unwrap(), None);

    // Even with an empty sync_outbox, bind_workspace rejects switching over an already projected workspace,
    // including when multiple workspace_context_view rows exist with another workspace having an older timestamp.
    let mut projected_only = Storage::open_in_memory().unwrap();
    seed_workspace_a(&mut projected_only, &ids);
    let err = projected_only.bind_workspace(ids.ws_b).unwrap_err();
    assert!(matches!(
        err,
        StorageError::WorkspaceMismatch {
            expected,
            actual,
        } if expected == ids.ws_a && actual == ids.ws_b
    ));

    let multi_ws_temp = TempDb::new("multi-ws-bind");
    {
        let mut storage = Storage::open(&multi_ws_temp.path).unwrap();
        seed_workspace_a(&mut storage, &ids);
    }
    {
        let raw = rusqlite::Connection::open(&multi_ws_temp.path).unwrap();
        raw.execute(
            "INSERT INTO workspace_context_view (
                workspace_id, name, time_zone, default_currency, role, permissions_json, updated_at
             ) VALUES (?1, 'Otro Almacen', 'UTC', 'USD', 'owner', '{\"inventory_read\":\"granted\",\"inventory_use\":\"granted\",\"inventory_manage\":\"granted\",\"analytics_read\":\"granted\"}', '2026-12-17T00:00:00Z')",
            rusqlite::params![ids.ws_b.to_string()],
        )
        .unwrap();
        raw.execute("DELETE FROM local_meta WHERE key = ?1", rusqlite::params![META_BOUND_WORKSPACE_ID])
            .unwrap();
    }
    let mut multi_storage = Storage::open(&multi_ws_temp.path).unwrap();
    let multi_err = multi_storage.bind_workspace(ids.ws_a).unwrap_err();
    assert!(matches!(
        multi_err,
        StorageError::WorkspaceMismatch {
            expected,
            actual,
        } if expected == ids.ws_b && actual == ids.ws_a
    ));
}

#[test]
fn snapshot_and_incremental_changes_cover_all_13_views_and_preserve_pending_outbox() {
    let temp = TempDb::new("all-13-views");
    let ids = build_fixture_ids();
    let ts = "2026-12-18T01:00:00.000000Z".to_string();
    let sup_id = Uuid::now_v7();
    let uom_id = Uuid::now_v7();
    let tag_id = Uuid::now_v7();
    let mv_id = Uuid::now_v7();
    let order_id = Uuid::now_v7();
    let order_line_id = Uuid::now_v7();
    let cc_id = Uuid::now_v7();
    let user_id = Uuid::now_v7();

    let pending_op_id = {
        let mut storage = Storage::open(&temp.path).unwrap();
        storage.bind_workspace(ids.ws_a).unwrap();

        let snapshot = SnapshotProjection {
            workspace: WorkspaceContextProjection {
                workspace_id: ids.ws_a,
                name: "Almacen Completo".to_string(),
                time_zone: "UTC".to_string(),
                default_currency: "USD".to_string(),
                role: WorkspaceRole::Owner,
                permissions: WorkspacePermissions::owner_all(),
                updated_at: ts.clone(),
            },
            cursor: 20,
            snapshot_at: ts.clone(),
            locations: vec![LocationProjection {
                id: ids.loc_a1,
                workspace_id: ids.ws_a,
                parent_id: None,
                name: "Rack 1".to_string(),
                code: "RCK-1".to_string(),
                location_type: LocationType::Rack,
                location_role: LocationRole::PickFace,
                qr_token: "qr-rck-1".to_string(),
                rfid_epc: None,
                map_x: Some(1.5),
                map_y: Some(2.5),
                status: EntityStatus::Active,
                version: 1,
                updated_at: ts.clone(),
            }],
            categories: Vec::new(),
            suppliers: vec![SupplierProjection {
                id: sup_id,
                workspace_id: ids.ws_a,
                name: "Proveedor Uno".to_string(),
                phone_code: Some("+58".to_string()),
                phone: Some("4120001122".to_string()),
                email: Some("ventas@prov.test".to_string()),
                avg_lead_time_days: Some(3),
                notes: None,
                status: EntityStatus::Active,
                version: 1,
                updated_at: ts.clone(),
            }],
            items: vec![ItemProjection {
                id: ids.item_gloves,
                workspace_id: ids.ws_a,
                sku: Some("GLV-1".to_string()),
                barcode: Some("750999".to_string()),
                qr_token: "qr-glv-1".to_string(),
                name: "Guantes Caja".to_string(),
                photo_media_id: None,
                template_item_code: None,
                item_kind: ItemKind::Consumable,
                category: "EPP".to_string(),
                custom_attributes_json: "{}".to_string(),
                base_unit: CountingUnit::Unit,
                pack_size_note: None,
                thresholds: StockThresholds::new(5, 20).unwrap(),
                safety_stock_days: 3,
                ordering_cost: Some("10.00".to_string()),
                holding_cost_annual: Some("1.50".to_string()),
                preferred_supplier_id: Some(sup_id),
                default_location_id: Some(ids.loc_a1),
                asset_status: None,
                maintenance_notes: None,
                next_maintenance_date: None,
                last_unit_cost: Some("4.50".to_string()),
                last_sale_price: Some("7.00".to_string()),
                currency: Some("USD".to_string()),
                notes: None,
                status: EntityStatus::Active,
                version: 1,
                updated_at: ts.clone(),
            }],
            item_uoms: vec![ItemUomProjection {
                id: uom_id,
                workspace_id: ids.ws_a,
                item_id: ids.item_gloves,
                uom_code: "BOX10".to_string(),
                uom_label: "Caja x10".to_string(),
                factor_to_base: 10,
                barcode: Some("75099910".to_string()),
                usage_role: UomUsageRole::Purchase,
                version: 1,
                updated_at: ts.clone(),
            }],
            stock_balances: vec![StockBalanceProjection {
                workspace_id: ids.ws_a,
                item_id: ids.item_gloves,
                location_id: ids.loc_a1,
                qty_on_hand: 15,
                updated_at: ts.clone(),
            }],
            batches: Vec::new(),
            rfid_tags: vec![RfidTagProjection {
                id: tag_id,
                workspace_id: ids.ws_a,
                epc: "E28011700000020A12345678".to_string(),
                tid: Some("E28011702000".to_string()),
                tag_type: RfidTagType::Uhf,
                target_type: RfidTargetType::ItemUnit,
                item_id: Some(ids.item_gloves),
                item_uom_id: None,
                batch_id: None,
                location_id: None,
                status: RfidTagStatus::Active,
                assigned_at: ts.clone(),
                last_seen_at: None,
                version: 1,
                updated_at: ts.clone(),
            }],
            movements: vec![MovementProjection {
                id: mv_id,
                workspace_id: ids.ws_a,
                item_id: ids.item_gloves,
                location_id: ids.loc_a1,
                target_location_id: None,
                batch_id: None,
                rfid_tag_id: Some(tag_id),
                restock_order_id: None,
                cycle_count_id: None,
                scan_session_id: None,
                movement_kind: MovementKind::PurchaseIn,
                capture_method: CaptureMethod::RfidUhf,
                qty_delta: 15,
                qty_before: 0,
                qty_after: 15,
                unit_cost: Some("4.50".to_string()),
                unit_sale_price: None,
                currency: Some("USD".to_string()),
                reason: Some("Alta inicial".to_string()),
                actor_user_id: Some(user_id),
                integration_token_id: None,
                operation_id: None,
                occurred_at: ts.clone(),
                created_at: ts.clone(),
            }],
            restock_orders: vec![RestockOrderProjection {
                id: order_id,
                workspace_id: ids.ws_a,
                supplier_id: Some(sup_id),
                status: RestockOrderStatus::Sent,
                blind_receiving: true,
                notes: None,
                ordered_at: Some(ts.clone()),
                received_at: None,
                created_by_user_id: Some(user_id),
                version: 1,
                updated_at: ts.clone(),
            }],
            restock_order_items: vec![RestockOrderItemProjection {
                id: order_line_id,
                workspace_id: ids.ws_a,
                order_id,
                item_id: ids.item_gloves,
                destination_location_id: Some(ids.loc_a1),
                requested_qty: 20,
                counted_qty: None,
                received_qty: 0,
                discrepancy_qty: None,
                unit_cost: Some("4.50".to_string()),
                currency: Some("USD".to_string()),
                batch_code: None,
                expires_at: None,
            }],
            cycle_counts: vec![CycleCountProjection {
                id: cc_id,
                workspace_id: ids.ws_a,
                location_id: Some(ids.loc_a1),
                abc_scope: CycleCountAbcScope::A,
                status: CycleCountStatus::InProgress,
                started_by_user_id: Some(user_id),
                completed_at: None,
                version: 1,
                updated_at: ts.clone(),
            }],
            incidents: Vec::new(),
        };
        storage.apply_snapshot(&snapshot).unwrap();

        // Queue offline -1 before incremental changes + snapshot resync.
        let enq = storage
            .enqueue_stock_movement(EnqueueMovementInput {
                workspace_id: ids.ws_a,
                item_id: ids.item_gloves,
                location_id: ids.loc_a1,
                movement_kind: MovementKind::UsageOut,
                capture_method: CaptureMethod::Manual,
                qty_delta: -1,
                batch_id: None,
                reason: None,
                depends_on: Vec::new(),
            })
            .unwrap();

        // Incremental delta upserts balance (15 -> 18) and deletes the cycle count.
        storage
            .apply_sync_changes(
                ids.ws_a,
                &[
                    SyncChangeEntity::UpsertStockBalance(StockBalanceProjection {
                        workspace_id: ids.ws_a,
                        item_id: ids.item_gloves,
                        location_id: ids.loc_a1,
                        qty_on_hand: 18,
                        updated_at: "2026-12-18T01:05:00.000000Z".to_string(),
                    }),
                    SyncChangeEntity::DeleteCycleCount { id: cc_id },
                ],
                25,
                "2026-12-18T01:05:00.000000Z",
            )
            .unwrap();

        // Re-applying snapshot (e.g. after 410 resync) preserves pending outbox/local_intents.
        storage.apply_snapshot(&snapshot).unwrap();
        enq.operation_id
    };

    let reopened = Storage::open(&temp.path).unwrap();
    assert!(reopened.has_local_intent(pending_op_id).unwrap());
    assert_eq!(reopened.list_outbox_pending().unwrap().len(), 1);
    let bal = reopened
        .folded_balance_at(ids.ws_a, ids.item_gloves, ids.loc_a1)
        .unwrap();
    assert_eq!(bal.accepted_qty, 15);
    assert_eq!(bal.pending_delta, -1);
    assert_eq!(bal.folded_qty, 14);
}

#[test]
fn apply_changes_and_clear_applied_ops_updates_views_outbox_and_cursor_atomically() {
    let temp = TempDb::new("atomic-swap");
    let ids = build_fixture_ids();

    let (op_applied, op_pending) = {
        let mut storage = Storage::open(&temp.path).unwrap();
        seed_workspace_a(&mut storage, &ids);
        let first = storage
            .enqueue_stock_movement(EnqueueMovementInput {
                workspace_id: ids.ws_a,
                item_id: ids.item_gloves,
                location_id: ids.loc_a1,
                movement_kind: MovementKind::UsageOut,
                capture_method: CaptureMethod::Manual,
                qty_delta: -1,
                batch_id: None,
                reason: None,
                depends_on: Vec::new(),
            })
            .unwrap();
        let second = storage
            .enqueue_stock_movement(EnqueueMovementInput {
                workspace_id: ids.ws_a,
                item_id: ids.item_gloves,
                location_id: ids.loc_a1,
                movement_kind: MovementKind::UsageOut,
                capture_method: CaptureMethod::Manual,
                qty_delta: -1,
                batch_id: None,
                reason: None,
                depends_on: Vec::new(),
            })
            .unwrap();

        // Only `first` was applied remotely; `second` stays pending locally while view becomes 3.
        storage
            .apply_changes_and_clear_applied_ops(
                ids.ws_a,
                &[SyncChangeEntity::UpsertStockBalance(
                    StockBalanceProjection {
                        workspace_id: ids.ws_a,
                        item_id: ids.item_gloves,
                        location_id: ids.loc_a1,
                        qty_on_hand: 3,
                        updated_at: "2026-12-18T02:00:00.000000Z".to_string(),
                    },
                )],
                &[first.operation_id],
                150,
                "2026-12-18T02:00:00.000000Z",
            )
            .unwrap();
        (first.operation_id, second.operation_id)
    };

    let reopened = Storage::open(&temp.path).unwrap();
    assert!(!reopened.has_local_intent(op_applied).unwrap());
    assert!(reopened.has_local_intent(op_pending).unwrap());
    let pending = reopened.list_outbox_pending().unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].operation_id, op_pending);

    let bal = reopened
        .folded_balance_at(ids.ws_a, ids.item_gloves, ids.loc_a1)
        .unwrap();
    assert_eq!(bal.accepted_qty, 3);
    assert_eq!(bal.pending_delta, -1);
    assert_eq!(bal.folded_qty, 2);
    assert_eq!(reopened.sync_state(ids.ws_a).unwrap().unwrap().last_cursor, 150);
}


#[test]
fn recover_claim_depends_on_and_release_outbox_survive_disk_restart() {
    let temp = TempDb::new("queue-recovery-depends");
    let ids = build_fixture_ids();
    let sha = "b".repeat(64);

    let (media_id, parent_op_id, child_op_id) = {
        let mut storage = Storage::open(&temp.path).unwrap();
        seed_workspace_a(&mut storage, &ids);

        let media = storage
            .enqueue_offline_media(OfflineMediaInput {
                media_id: None,
                purpose: MediaPurpose::ItemPhoto,
                local_path: "media_cache/item.webp".to_string(),
                mime_type: "image/webp".to_string(),
                byte_size: 12_345,
                sha256: sha,
            })
            .unwrap();

        let parent = storage
            .enqueue_outbox_operation(EnqueueOutboxInput {
                action: "CreateItem".to_string(),
                entity_type: "item".to_string(),
                entity_id: ids.item_gloves.to_string(),
                payload_json: serde_json::json!({ "photoMediaId": media.media_id }).to_string(),
                depends_on: vec![media.media_id],
                intent: None,
            })
            .unwrap();

        let child = storage
            .enqueue_stock_movement(EnqueueMovementInput {
                workspace_id: ids.ws_a,
                item_id: ids.item_gloves,
                location_id: ids.loc_a1,
                movement_kind: MovementKind::UsageOut,
                capture_method: CaptureMethod::Manual,
                qty_delta: -1,
                batch_id: None,
                reason: None,
                depends_on: vec![parent.operation_id],
            })
            .unwrap();

        // While media is local_pending, nothing is claimable.
        assert!(storage.claim_ready_outbox_batch(10).unwrap().is_empty());

        // Simulate crash mid-upload by marking media as Uploading and closing DB.
        storage
            .update_media_upload_status(media.media_id, MediaUploadStatus::Uploading, None)
            .unwrap();

        (media.media_id, parent.operation_id, child.operation_id)
    };

    let mut reopened = Storage::open(&temp.path).unwrap();
    let recovered = reopened.recover_in_flight_sync_queues().unwrap();
    assert_eq!(recovered.media_requeued, 1);
    assert_eq!(recovered.outbox_requeued, 0);

    // Still blocked while media is local_pending, and if media fails it remains blocked.
    reopened
        .update_media_upload_status(media_id, MediaUploadStatus::Failed, Some("network down"))
        .unwrap();
    assert!(reopened.claim_ready_outbox_batch(10).unwrap().is_empty());

    // Requeue -> upload -> confirm unblocks parent, while child stays blocked until parent is applied.
    reopened.requeue_failed_media(media_id).unwrap();
    reopened
        .update_media_upload_status(media_id, MediaUploadStatus::Confirmed, None)
        .unwrap();

    let claimed_round_1 = reopened.claim_ready_outbox_batch(10).unwrap();
    assert_eq!(claimed_round_1.len(), 1);
    assert_eq!(claimed_round_1[0].record.operation_id, parent_op_id);
    assert_eq!(claimed_round_1[0].record.status, OutboxStatus::Sending);

    // Simulate transient 5xx on parent -> release back to pending with attempts incremented.
    assert_eq!(
        reopened
            .release_sending_outbox_batch(&[parent_op_id], true)
            .unwrap(),
        1
    );
    let pending_after_release = reopened.list_outbox_pending().unwrap();
    assert_eq!(pending_after_release[0].status, OutboxStatus::Pending);
    assert_eq!(pending_after_release[0].attempts, 1);

    // Claim again and clear parent via atomic apply_changes_and_clear_applied_ops -> child unblocks!
    let claimed_round_2 = reopened.claim_ready_outbox_batch(10).unwrap();
    assert_eq!(claimed_round_2[0].record.operation_id, parent_op_id);
    reopened
        .apply_changes_and_clear_applied_ops(
            ids.ws_a,
            &[],
            &[parent_op_id],
            120,
            "2026-12-18T02:10:00.000000Z",
        )
        .unwrap();

    let claimed_child = reopened.claim_ready_outbox_batch(10).unwrap();
    assert_eq!(claimed_child.len(), 1);
    assert_eq!(claimed_child[0].record.operation_id, child_op_id);
    assert!(reopened.has_local_intent(child_op_id).unwrap());

    // Simulate crash while child is `sending`, reopen, and recover back to `pending`.
    drop(reopened);
    let mut after_crash = Storage::open(&temp.path).unwrap();
    let recovered_2 = after_crash.recover_in_flight_sync_queues().unwrap();
    assert_eq!(recovered_2.outbox_requeued, 1);
    assert_eq!(after_crash.list_outbox_pending().unwrap()[0].status, OutboxStatus::Pending);
}

#[test]
fn media_cache_download_purge_and_failed_media_bundle_preserve_unsynced_entries() {
    let mut storage = Storage::open_in_memory().unwrap();
    let ids = build_fixture_ids();
    seed_workspace_a(&mut storage, &ids);

    let sha = "c".repeat(64);
    let unsynced = storage
        .enqueue_offline_media(OfflineMediaInput {
            media_id: None,
            purpose: MediaPurpose::IncidentPhoto,
            local_path: "media_cache/unsynced.webp".to_string(),
            mime_type: "image/webp".to_string(),
            byte_size: 1000,
            sha256: sha.clone(),
        })
        .unwrap();
    let failed = storage
        .enqueue_offline_media(OfflineMediaInput {
            media_id: None,
            purpose: MediaPurpose::ItemPhoto,
            local_path: "media_cache/failed.webp".to_string(),
            mime_type: "image/webp".to_string(),
            byte_size: 2000,
            sha256: sha.clone(),
        })
        .unwrap();
    storage
        .update_media_upload_status(failed.media_id, MediaUploadStatus::Failed, Some("HTTP 502"))
        .unwrap();

    // Cannot overwrite unsynced or failed uploads with cached_only download.
    let overwrite_err = storage
        .record_cached_media_download(OfflineMediaInput {
            media_id: Some(unsynced.media_id),
            purpose: MediaPurpose::IncidentPhoto,
            local_path: "media_cache/other.webp".to_string(),
            mime_type: "image/webp".to_string(),
            byte_size: 1000,
            sha256: sha.clone(),
        })
        .unwrap_err();
    assert!(matches!(overwrite_err, StorageError::InvalidInput { .. }));

    // Record 3 cached_only downloads and purge keeping max 1 -> only 2 cached_only evicted.
    let mut cached_ids = Vec::new();
    for idx in 0..3 {
        let id = Uuid::now_v7();
        let rec = storage
            .record_cached_media_download(OfflineMediaInput {
                media_id: Some(id),
                purpose: MediaPurpose::Document,
                local_path: format!("media_cache/{id}.pdf"),
                mime_type: "application/pdf".to_string(),
                byte_size: 500 + idx,
                sha256: sha.clone(),
            })
            .unwrap();
        assert_eq!(rec.upload_status, MediaUploadStatus::CachedOnly);
        cached_ids.push(id);
    }

    let evicted = storage.purge_cached_only_media(1).unwrap();
    assert_eq!(evicted.len(), 2);
    assert_eq!(
        storage
            .list_media_by_status(MediaUploadStatus::CachedOnly)
            .unwrap()
            .len(),
        1
    );
    // Unsynced and failed rows are untouched.
    assert!(storage.get_media_entry(unsynced.media_id).unwrap().is_some());
    assert!(storage.get_media_entry(failed.media_id).unwrap().is_some());

    // DashboardBundle surfaces failed_media alongside pending_review.
    let bundle = storage
        .query_dashboard_bundle(&DashboardQuery {
            workspace_id: ids.ws_a,
            local_civil_date: NaiveDate::from_ymd_opt(2026, 12, 18).unwrap(),
            location_id: None,
            item_kind: None,
            search: None,
        })
        .unwrap();
    assert_eq!(bundle.failed_media.len(), 1);
    assert_eq!(bundle.failed_media[0].media_id, failed.media_id);
    assert_eq!(bundle.snapshot.alerts.failed_media_count, 1);

    // Requeuing failed media clears failed_media list and moves it back to local_pending.
    storage.requeue_failed_media(failed.media_id).unwrap();
    assert!(storage.list_failed_media().unwrap().is_empty());
    assert_eq!(
        storage
            .get_media_entry(failed.media_id)
            .unwrap()
            .unwrap()
            .upload_status,
        MediaUploadStatus::LocalPending
    );

    // Downloading/caching an already-confirmed media entry preserves `Confirmed` status
    // and keeps dependent outbox operations unblocked (alongside `CachedOnly` dependencies).
    let confirmed = storage
        .enqueue_offline_media(OfflineMediaInput {
            media_id: None,
            purpose: MediaPurpose::IncidentPhoto,
            local_path: "media_cache/confirmed.webp".to_string(),
            mime_type: "image/webp".to_string(),
            byte_size: 1200,
            sha256: sha.clone(),
        })
        .unwrap();
    storage
        .update_media_upload_status(confirmed.media_id, MediaUploadStatus::Confirmed, None)
        .unwrap();

    let recached = storage
        .record_cached_media_download(OfflineMediaInput {
            media_id: Some(confirmed.media_id),
            purpose: MediaPurpose::IncidentPhoto,
            local_path: "media_cache/confirmed-redownloaded.webp".to_string(),
            mime_type: "image/webp".to_string(),
            byte_size: 1200,
            sha256: sha,
        })
        .unwrap();
    assert_eq!(recached.upload_status, MediaUploadStatus::Confirmed);

    let dep_confirmed = storage
        .enqueue_stock_movement(EnqueueMovementInput {
            workspace_id: ids.ws_a,
            item_id: ids.item_gloves,
            location_id: ids.loc_a1,
            movement_kind: MovementKind::UsageOut,
            capture_method: CaptureMethod::Manual,
            qty_delta: -1,
            batch_id: None,
            reason: None,
            depends_on: vec![confirmed.media_id, cached_ids[2]],
        })
        .unwrap();
    let ready = storage.claim_ready_outbox_batch(10).unwrap();
    assert_eq!(ready.len(), 1);
    assert_eq!(ready[0].record.operation_id, dep_confirmed.operation_id);
}


#[test]
fn projector_rejects_invalid_or_negative_monetary_strings_and_zero_holding_cost() {
    let mut storage = Storage::open_in_memory().unwrap();
    let ids = build_fixture_ids();
    seed_workspace_a(&mut storage, &ids);
    let ts = "2026-12-18T02:20:00.000000Z".to_string();

    let base_item = |holding_cost: Option<&str>, last_unit_cost: Option<&str>| ItemProjection {
        id: Uuid::now_v7(),
        workspace_id: ids.ws_a,
        sku: Some("MON-1".to_string()),
        barcode: None,
        qr_token: format!("qr-mon-{}", Uuid::now_v7()),
        name: "Item Moneda".to_string(),
        photo_media_id: None,
        template_item_code: None,
        item_kind: ItemKind::Consumable,
        category: "Test".to_string(),
        custom_attributes_json: "{}".to_string(),
        base_unit: CountingUnit::Unit,
        pack_size_note: None,
        thresholds: StockThresholds::new(1, 5).unwrap(),
        safety_stock_days: 0,
        ordering_cost: None,
        holding_cost_annual: holding_cost.map(str::to_string),
        preferred_supplier_id: None,
        default_location_id: Some(ids.loc_a1),
        asset_status: None,
        maintenance_notes: None,
        next_maintenance_date: None,
        last_unit_cost: last_unit_cost.map(str::to_string),
        last_sale_price: None,
        currency: Some("USD".to_string()),
        notes: None,
        status: EntityStatus::Active,
        version: 1,
        updated_at: ts.clone(),
    };

    for bad_cost in ["-1.00", "12.5", "abc.00", "12"] {
        let err = storage
            .apply_sync_changes(
                ids.ws_a,
                &[SyncChangeEntity::UpsertItem(base_item(None, Some(bad_cost)))],
                121,
                &ts,
            )
            .unwrap_err();
        assert!(matches!(err, StorageError::InvalidInput { .. }));
    }

    let zero_holding_err = storage
        .apply_sync_changes(
            ids.ws_a,
            &[SyncChangeEntity::UpsertItem(base_item(Some("0.00"), None))],
            122,
            &ts,
        )
        .unwrap_err();
    assert!(matches!(zero_holding_err, StorageError::InvalidInput { .. }));
}

#[test]
fn projector_blocks_cross_workspace_id_hijack_preserves_conflicts_and_checks_restock_bounds() {
    let ids = build_fixture_ids();
    let ts = "2026-12-18T02:25:00.000000Z".to_string();

    // 1. Blank snapshot_at must be rejected.
    let mut snap_storage = Storage::open_in_memory().unwrap();
    let blank_snap = SnapshotProjection {
        workspace: WorkspaceContextProjection {
            workspace_id: ids.ws_a,
            name: "Almacen".to_string(),
            time_zone: "UTC".to_string(),
            default_currency: "USD".to_string(),
            role: WorkspaceRole::Owner,
            permissions: WorkspacePermissions::owner_all(),
            updated_at: ts.clone(),
        },
        cursor: 1,
        snapshot_at: "   ".to_string(),
        locations: Vec::new(),
categories: vec![],
        suppliers: Vec::new(),
        items: Vec::new(),
        item_uoms: Vec::new(),
        stock_balances: Vec::new(),
        batches: Vec::new(),
        rfid_tags: Vec::new(),
        movements: Vec::new(),
        restock_orders: Vec::new(),
        restock_order_items: Vec::new(),
        cycle_counts: Vec::new(),
        incidents: Vec::new(),
    };
    assert!(matches!(
        snap_storage.apply_snapshot(&blank_snap).unwrap_err(),
        StorageError::InvalidInput { .. }
    ));

    // 2. Restock order item bounds (`counted_qty` and `received_qty` <= MAX_BASE_QTY) and
    // conflict preservation when `apply_changes_and_clear_applied_ops` runs.
    seed_workspace_a(&mut snap_storage, &ids);
    let base_line = |counted_qty: Option<u32>, received_qty: u32| RestockOrderItemProjection {
        id: Uuid::now_v7(),
        workspace_id: ids.ws_a,
        order_id: Uuid::now_v7(),
        item_id: ids.item_gloves,
        destination_location_id: Some(ids.loc_a1),
        requested_qty: 10,
        counted_qty,
        received_qty,
        discrepancy_qty: None,
        unit_cost: None,
        currency: None,
        batch_code: None,
        expires_at: None,
    };
    assert!(matches!(
        snap_storage
            .apply_sync_changes(
                ids.ws_a,
                &[SyncChangeEntity::UpsertRestockOrderItem(base_line(
                    Some(MAX_BASE_QTY + 1),
                    0
                ))],
                123,
                &ts,
            )
            .unwrap_err(),
        StorageError::InvalidInput { .. }
    ));
    assert!(matches!(
        snap_storage
            .apply_sync_changes(
                ids.ws_a,
                &[SyncChangeEntity::UpsertRestockOrderItem(base_line(
                    None,
                    MAX_BASE_QTY + 1
                ))],
                124,
                &ts,
            )
            .unwrap_err(),
        StorageError::InvalidInput { .. }
    ));

    // Conflict outbox entries must NOT be deleted if echoed in `applied_operation_ids`.
    let conflicted = snap_storage
        .enqueue_stock_movement(EnqueueMovementInput {
            workspace_id: ids.ws_a,
            item_id: ids.item_gloves,
            location_id: ids.loc_a1,
            movement_kind: MovementKind::UsageOut,
            capture_method: CaptureMethod::Manual,
            qty_delta: -1,
            batch_id: None,
            reason: None,
            depends_on: Vec::new(),
        })
        .unwrap();
    snap_storage
        .apply_sync_receipt(
            conflicted.operation_id,
            SyncReceiptResolution::Conflict {
                error_code: ApiErrorCode::InsufficientStock,
                error_message: Some("Conflicto remoto".to_string()),
            },
        )
        .unwrap();
    snap_storage
        .apply_changes_and_clear_applied_ops(ids.ws_a, &[], &[conflicted.operation_id], 125, &ts)
        .unwrap();
    assert_eq!(snap_storage.list_pending_review().unwrap().len(), 1);

    // 3. Cross-workspace ID hijack via `UpsertLocation` and mismatched `local_intents` are blocked.
    let hijack_temp = TempDb::new("ws-hijack");
    {
        let mut s = Storage::open(&hijack_temp.path).unwrap();
        s.bind_workspace(ids.ws_b).unwrap();
    }
    let foreign_op_id = Uuid::now_v7();
    {
        let raw = rusqlite::Connection::open(&hijack_temp.path).unwrap();
        raw.execute(
            "INSERT INTO locations_view (
                id, workspace_id, parent_id, name, code, location_type, location_role,
                qr_token, rfid_epc, map_x, map_y, status, version, updated_at
             ) VALUES (?1, ?2, NULL, 'Ubicacion A', 'LOC-A', 'rack', 'pick_face', 'qr-loc-a', NULL, NULL, NULL, 'active', 1, ?3)",
            rusqlite::params![ids.loc_a1.to_string(), ids.ws_a.to_string(), ts],
        )
        .unwrap();
        raw.execute(
            "INSERT INTO sync_outbox (
                operation_id, action, entity_type, entity_id, payload_json,
                depends_on_json, status, error_code, error_message, attempts, created_at, updated_at
             ) VALUES (?1, 'RecordMovement', 'stock_balance', ?2, '{}', '[]', 'sending', NULL, NULL, 1, ?3, ?3)",
            rusqlite::params![foreign_op_id.to_string(), ids.item_gloves.to_string(), ts],
        )
        .unwrap();
        raw.execute(
            "INSERT INTO local_intents (
                operation_id, entity_type, entity_id, intent_kind, delta_json, active, occurred_at
             ) VALUES (?1, 'stock_balance', ?2, 'stock_delta', ?3, 1, ?4)",
            rusqlite::params![
                foreign_op_id.to_string(),
                ids.item_gloves.to_string(),
                serde_json::to_string(&magatzem_storage::StockDeltaIntent {
                    workspace_id: ids.ws_a,
                    item_id: ids.item_gloves,
                    location_id: ids.loc_a1,
                    target_location_id: None,
                    movement_kind: MovementKind::UsageOut,
                    capture_method: CaptureMethod::Manual,
                    qty_delta: -1,
                    batch_id: None,
                    batch_code: None,
                    expires_at: None,
                    new_asset_status: None,
                })
                .unwrap(),
                ts
            ],
        )
        .unwrap();
    }

    let mut ws_b_storage = Storage::open(&hijack_temp.path).unwrap();
    let hijack_err = ws_b_storage
        .apply_sync_changes(
            ids.ws_b,
            &[SyncChangeEntity::UpsertLocation(LocationProjection {
                id: ids.loc_a1,
                workspace_id: ids.ws_b,
                parent_id: None,
                name: "Secuestrado".to_string(),
                code: "HIJ-1".to_string(),
                location_type: LocationType::Rack,
                location_role: LocationRole::PickFace,
                qr_token: "qr-hij".to_string(),
                rfid_epc: None,
                map_x: None,
                map_y: None,
                status: EntityStatus::Active,
                version: 9,
                updated_at: ts.clone(),
            })],
            1,
            &ts,
        )
        .unwrap_err();
    assert!(matches!(hijack_err, StorageError::InvalidInput { .. }));

    let intent_err = ws_b_storage
        .apply_changes_and_clear_applied_ops(ids.ws_b, &[], &[foreign_op_id], 2, &ts)
        .unwrap_err();
    assert!(matches!(intent_err, StorageError::InvalidInput { .. }));

    drop(ws_b_storage);
    let raw = rusqlite::Connection::open(&hijack_temp.path).unwrap();
    let (owner_ws, loc_name): (String, String) = raw
        .query_row(
            "SELECT workspace_id, name FROM locations_view WHERE id = ?1",
            rusqlite::params![ids.loc_a1.to_string()],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(owner_ws, ids.ws_a.to_string());
    assert_eq!(loc_name, "Ubicacion A");
}

#[test]
fn workspace_role_integration_projects_and_reloads_with_non_owner_permissions() {
    let temp = TempDb::new("role-integration");
    let ws_id = Uuid::now_v7();
    let ts = "2026-12-18T05:00:00Z".to_string();
    let perms = WorkspacePermissions {
        inventory_read: PermissionGrant::Granted,
        inventory_use: PermissionGrant::Granted,
        inventory_manage: PermissionGrant::None,
        analytics_read: PermissionGrant::None,
    };
    assert_eq!(
        magatzem_core::validate_owner_permissions(WorkspaceRole::Integration, perms),
        Ok(())
    );

    {
        let mut storage = Storage::open(&temp.path).unwrap();
        storage
            .apply_workspace_context(&WorkspaceContextProjection {
                workspace_id: ws_id,
                name: "Almacen Integracion".to_string(),
                time_zone: "UTC".to_string(),
                default_currency: "USD".to_string(),
                role: WorkspaceRole::Integration,
                permissions: perms,
                updated_at: ts,
            })
            .unwrap();

        assert_eq!(
            storage.workspace_name(ws_id).unwrap().as_deref(),
            Some("Almacen Integracion")
        );
        let dash = storage
            .query_dashboard(&DashboardQuery {
                workspace_id: ws_id,
                local_civil_date: NaiveDate::from_ymd_opt(2026, 12, 18).unwrap(),
                location_id: None,
                item_kind: None,
                search: None,
            })
            .unwrap();
        assert!(dash.items.is_empty());
    }

    let raw = rusqlite::Connection::open(&temp.path).unwrap();
    let (role_raw, perms_raw): (String, String) = raw
        .query_row(
            "SELECT role, permissions_json FROM workspace_context_view WHERE workspace_id = ?1",
            rusqlite::params![ws_id.to_string()],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(role_raw, "integration");
    let decoded_perms: WorkspacePermissions = serde_json::from_str(&perms_raw).unwrap();
    assert_eq!(decoded_perms, perms);
    assert!(!decoded_perms.can_manage());
}

#[test]
fn migration_0004_allows_multi_batch_fefo_splits_and_rfid_bursts_per_operation() {
    let temp = TempDb::new("mov-op-index-splits");
    let ids = build_fixture_ids();
    let actor_user = Uuid::now_v7();
    let shared_op_fefo = Uuid::now_v7();
    let shared_op_rfid = Uuid::now_v7();
    let batch_1 = Uuid::now_v7();
    let batch_2 = Uuid::now_v7();
    let tag_1 = Uuid::now_v7();
    let tag_2 = Uuid::now_v7();
    let ts = "2026-12-18T06:00:00Z".to_string();

    {
        let mut storage = Storage::open(&temp.path).unwrap();
        seed_workspace_a(&mut storage, &ids);

        let changes = vec![
            // Multi-batch FEFO split sharing one operation_id, item_id, location_id, movement_kind
            SyncChangeEntity::UpsertMovement(MovementProjection {
                id: Uuid::now_v7(),
                workspace_id: ids.ws_a,
                item_id: ids.item_alcohol,
                location_id: ids.loc_a1,
                target_location_id: None,
                batch_id: Some(batch_1),
                rfid_tag_id: None,
                restock_order_id: None,
                cycle_count_id: None,
                scan_session_id: None,
                movement_kind: MovementKind::UsageOut,
                capture_method: CaptureMethod::Manual,
                qty_delta: -2,
                qty_before: 10,
                qty_after: 8,
                unit_cost: None,
                unit_sale_price: None,
                currency: None,
                reason: Some("FEFO split lote 1".to_string()),
                actor_user_id: Some(actor_user),
                integration_token_id: None,
                operation_id: Some(shared_op_fefo),
                occurred_at: ts.clone(),
                created_at: ts.clone(),
            }),
            SyncChangeEntity::UpsertMovement(MovementProjection {
                id: Uuid::now_v7(),
                workspace_id: ids.ws_a,
                item_id: ids.item_alcohol,
                location_id: ids.loc_a1,
                target_location_id: None,
                batch_id: Some(batch_2),
                rfid_tag_id: None,
                restock_order_id: None,
                cycle_count_id: None,
                scan_session_id: None,
                movement_kind: MovementKind::UsageOut,
                capture_method: CaptureMethod::Manual,
                qty_delta: -3,
                qty_before: 8,
                qty_after: 5,
                unit_cost: None,
                unit_sale_price: None,
                currency: None,
                reason: Some("FEFO split lote 2".to_string()),
                actor_user_id: Some(actor_user),
                integration_token_id: None,
                operation_id: Some(shared_op_fefo),
                occurred_at: ts.clone(),
                created_at: ts.clone(),
            }),
            // Multi-tag RFID burst sharing one operation_id, item_id, location_id, movement_kind
            SyncChangeEntity::UpsertMovement(MovementProjection {
                id: Uuid::now_v7(),
                workspace_id: ids.ws_a,
                item_id: ids.item_gloves,
                location_id: ids.loc_a1,
                target_location_id: None,
                batch_id: None,
                rfid_tag_id: Some(tag_1),
                restock_order_id: None,
                cycle_count_id: None,
                scan_session_id: Some(shared_op_rfid),
                movement_kind: MovementKind::UsageOut,
                capture_method: CaptureMethod::RfidUhf,
                qty_delta: -1,
                qty_before: 10,
                qty_after: 9,
                unit_cost: None,
                unit_sale_price: None,
                currency: None,
                reason: None,
                actor_user_id: None,
                integration_token_id: Some(Uuid::now_v7()),
                operation_id: Some(shared_op_rfid),
                occurred_at: ts.clone(),
                created_at: ts.clone(),
            }),
            SyncChangeEntity::UpsertMovement(MovementProjection {
                id: Uuid::now_v7(),
                workspace_id: ids.ws_a,
                item_id: ids.item_gloves,
                location_id: ids.loc_a1,
                target_location_id: None,
                batch_id: None,
                rfid_tag_id: Some(tag_2),
                restock_order_id: None,
                cycle_count_id: None,
                scan_session_id: Some(shared_op_rfid),
                movement_kind: MovementKind::UsageOut,
                capture_method: CaptureMethod::RfidUhf,
                qty_delta: -1,
                qty_before: 9,
                qty_after: 8,
                unit_cost: None,
                unit_sale_price: None,
                currency: None,
                reason: None,
                actor_user_id: None,
                integration_token_id: Some(Uuid::now_v7()),
                operation_id: Some(shared_op_rfid),
                occurred_at: ts.clone(),
                created_at: ts.clone(),
            }),
        ];

        storage
            .apply_sync_changes(ids.ws_a, &changes, 20, &ts)
            .unwrap();

        // Exact duplicate composite key (including batch_id and rfid_tag_id) with a new id still fails UNIQUE.
        let dup_err = storage
            .apply_sync_changes(
                ids.ws_a,
                &[SyncChangeEntity::UpsertMovement(MovementProjection {
                    id: Uuid::now_v7(),
                    workspace_id: ids.ws_a,
                    item_id: ids.item_alcohol,
                    location_id: ids.loc_a1,
                    target_location_id: None,
                    batch_id: Some(batch_1),
                    rfid_tag_id: None,
                    restock_order_id: None,
                    cycle_count_id: None,
                    scan_session_id: None,
                    movement_kind: MovementKind::UsageOut,
                    capture_method: CaptureMethod::Manual,
                    qty_delta: -2,
                    qty_before: 10,
                    qty_after: 8,
                    unit_cost: None,
                    unit_sale_price: None,
                    currency: None,
                    reason: Some("Duplicado exacto".to_string()),
                    actor_user_id: Some(actor_user),
                    integration_token_id: None,
                    operation_id: Some(shared_op_fefo),
                    occurred_at: ts.clone(),
                    created_at: ts.clone(),
                })],
                21,
                &ts,
            )
            .unwrap_err();
        assert!(matches!(dup_err, StorageError::Sqlite(_)));
    }

    // Reopen from disk to ensure rows and v4 index survive restart (current schema v6).
    let reopened = Storage::open(&temp.path).unwrap();
    assert_eq!(reopened.schema_version().unwrap(), 6);
    drop(reopened);

    let raw = rusqlite::Connection::open(&temp.path).unwrap();
    let fefo_rows: i64 = raw
        .query_row(
            "SELECT COUNT(*) FROM movements_view WHERE workspace_id = ?1 AND operation_id = ?2",
            rusqlite::params![ids.ws_a.to_string(), shared_op_fefo.to_string()],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(fefo_rows, 2);

    let rfid_rows: i64 = raw
        .query_row(
            "SELECT COUNT(*) FROM movements_view WHERE workspace_id = ?1 AND operation_id = ?2",
            rusqlite::params![ids.ws_a.to_string(), shared_op_rfid.to_string()],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(rfid_rows, 2);
}

#[test]
fn t02_transfers_offline_entity_chaining_batches_templates_and_rfid_fold_across_reopen() {
    use magatzem_core::{AssetStatus, UomUsageRole};
    use magatzem_storage::{
        EnqueueBatchTransitionInput, EnqueueCreateItemInput, EnqueueCreateLocationInput,
        EnqueueCreateSupplierInput, EnqueueExtendedMovementInput, EnqueueRegisterRfidTagInput,
        EnqueueUpdateRfidTagInput, ItemUomWritePayload, StarterTemplateProfile,
    };

    let temp = TempDb::new("t02-ops-fold");
    let ids = build_fixture_ids();
    let offline_loc_src = Uuid::now_v7();
    let offline_loc_dst = Uuid::now_v7();
    let offline_sup = Uuid::now_v7();
    let offline_item = Uuid::now_v7();
    let asset_item = Uuid::now_v7();
    let media_id = Uuid::now_v7();

    let (op_loc_src, op_loc_dst, op_sup, op_item, op_intake, op_transfer, op_quarantine, op_rfid) = {
        let mut storage = Storage::open(&temp.path).unwrap();
        seed_workspace_a(&mut storage, &ids);

        // 1. DashboardBundle exposes synced role and permissions.
        let bundle = storage
            .query_dashboard_bundle(&DashboardQuery {
                workspace_id: ids.ws_a,
                local_civil_date: NaiveDate::from_ymd_opt(2026, 12, 18).unwrap(),
                location_id: None,
                item_kind: None,
                search: None,
            })
            .unwrap();
        assert_eq!(bundle.role, WorkspaceRole::Owner);
        assert_eq!(bundle.permissions, WorkspacePermissions::owner_all());

        // 2. Offline photo + Location + Supplier -> CreateItem (auto depends_on all three).
        storage
            .enqueue_offline_media(OfflineMediaInput {
                media_id: Some(media_id),
                purpose: MediaPurpose::ItemPhoto,
                local_path: "media_cache/item-pic.png".to_string(),
                mime_type: "image/png".to_string(),
                byte_size: 2048,
                sha256: "a".repeat(64),
            })
            .unwrap();

        let loc_src = storage
            .enqueue_create_location(EnqueueCreateLocationInput {
                workspace_id: ids.ws_a,
                id: Some(offline_loc_src),
                parent_id: None,
                name: "Bodega Norte".to_string(),
                code: "BOD-N".to_string(),
                location_type: LocationType::Zone,
                location_role: Some(LocationRole::PickFace),
                qr_token: None,
                rfid_epc: None,
                map_x: Some("12.5".to_string()),
                map_y: Some("-4.25".to_string()),
            })
            .unwrap();
        let loc_dst = storage
            .enqueue_create_location(EnqueueCreateLocationInput {
                workspace_id: ids.ws_a,
                id: Some(offline_loc_dst),
                parent_id: None,
                name: "Sala Limpia".to_string(),
                code: "SAL-L".to_string(),
                location_type: LocationType::Bin,
                location_role: Some(LocationRole::Reserve),
                qr_token: None,
                rfid_epc: None,
                map_x: None,
                map_y: None,
            })
            .unwrap();
        let sup = storage
            .enqueue_create_supplier(EnqueueCreateSupplierInput {
                workspace_id: ids.ws_a,
                id: Some(offline_sup),
                name: "Proveeduría Médica S.A.".to_string(),
                phone_code: Some("+34".to_string()),
                phone: Some("600112233".to_string()),
                email: Some("pedidos@medica.test".to_string()),
                avg_lead_time_days: Some(3),
                notes: None,
            })
            .unwrap();

        let item = storage
            .enqueue_create_item(EnqueueCreateItemInput {
                workspace_id: ids.ws_a,
                id: Some(offline_item),
                sku: Some("VAC-5ML".to_string()),
                barcode: Some("8411112223334".to_string()),
                qr_token: None,
                name: "Viales estériles 5ml".to_string(),
                photo_media_id: Some(media_id),
                item_kind: ItemKind::ExpirableConsumable,
                category: "Farmacia".to_string(),
                base_unit: CountingUnit::Bottle,
                pack_size_note: Some("Caja x 10".to_string()),
                min_stock: 2,
                par_level: 10,
                safety_stock_days: 5,
                ordering_cost: None,
                holding_cost_annual: None,
                preferred_supplier_id: Some(offline_sup),
                default_location_id: Some(offline_loc_src),
                asset_status: None,
                maintenance_notes: None,
                next_maintenance_date: None,
                last_unit_cost: Some("1.50".to_string()),
                last_sale_price: Some("2.40".to_string()),
                currency: Some("EUR".to_string()),
                notes: None,
                uoms: vec![ItemUomWritePayload {
                    id: None,
                    uom_code: "CAJA10".to_string(),
                    uom_label: "Caja x10".to_string(),
                    factor_to_base: 10,
                    barcode: Some("8411112223399".to_string()),
                    usage_role: UomUsageRole::Purchase,
                }],
            })
            .unwrap();

        let item_outbox = storage.get_outbox_entry(item.operation_id).unwrap().unwrap();
        assert!(item_outbox.depends_on.contains(&sup.operation_id));
        assert!(item_outbox.depends_on.contains(&loc_src.operation_id));
        assert!(item_outbox.depends_on.contains(&media_id));

        // 3. Expirable PurchaseIn without batch_code/expires_at -> BatchRequiredForPositiveAdjustment.
        let missing_batch = storage
            .enqueue_stock_movement(EnqueueMovementInput {
                workspace_id: ids.ws_a,
                item_id: offline_item,
                location_id: offline_loc_src,
                movement_kind: MovementKind::PurchaseIn,
                capture_method: CaptureMethod::Manual,
                qty_delta: 4,
                batch_id: None,
                reason: None,
                depends_on: Vec::new(),
            })
            .unwrap_err();
        assert!(matches!(
            missing_batch,
            StorageError::BatchRequiredForPositiveAdjustment { .. }
        ));

        // 4. PurchaseIn with batch_code + expires_at succeeds and auto-depends on item + location.
        let intake = storage
            .enqueue_extended_movement(EnqueueExtendedMovementInput {
                base: EnqueueMovementInput {
                    workspace_id: ids.ws_a,
                    item_id: offline_item,
                    location_id: offline_loc_src,
                    movement_kind: MovementKind::PurchaseIn,
                    capture_method: CaptureMethod::Manual,
                    qty_delta: 6,
                    batch_id: None,
                    reason: Some("Ingreso inicial offline".to_string()),
                    depends_on: Vec::new(),
                },
                target_location_id: None,
                batch_code: Some("LOT-OFF-01".to_string()),
                expires_at: NaiveDate::from_ymd_opt(2026, 12, 30),
                rfid_tag_id: None,
                unit_cost: Some("1.50".to_string()),
                unit_sale_price: None,
                currency: Some("EUR".to_string()),
                new_asset_status: None,
            })
            .unwrap();
        assert_eq!(intake.folded_qty_after, 6);

        // 5. TransferOut uses wire movementKind = "transfer_out" + targetLocationId, never "transfer".
        let transfer = storage
            .enqueue_extended_movement(EnqueueExtendedMovementInput {
                base: EnqueueMovementInput {
                    workspace_id: ids.ws_a,
                    item_id: offline_item,
                    location_id: offline_loc_src,
                    movement_kind: MovementKind::TransferOut,
                    capture_method: CaptureMethod::Manual,
                    qty_delta: -2,
                    batch_id: None,
                    reason: Some("Mover a sala limpia".to_string()),
                    depends_on: Vec::new(),
                },
                target_location_id: Some(offline_loc_dst),
                batch_code: None,
                expires_at: None,
                rfid_tag_id: None,
                unit_cost: None,
                unit_sale_price: None,
                currency: None,
                new_asset_status: None,
            })
            .unwrap();
        assert_eq!(transfer.folded_qty_after, 4);
        let transfer_outbox = storage.get_outbox_entry(transfer.operation_id).unwrap().unwrap();
        let transfer_json: serde_json::Value =
            serde_json::from_str(&transfer_outbox.payload_json).unwrap();
        assert_eq!(transfer_json["movementKind"], "transfer_out");
        assert_eq!(
            transfer_json["targetLocationId"],
            serde_json::json!(offline_loc_dst)
        );
        assert!(transfer_outbox.depends_on.contains(&loc_dst.operation_id));

        // 6. Quarantine batch requires non-blank reason, removes expiry alert, and Release restores it.
        let blank_q = storage
            .enqueue_quarantine_batch(EnqueueBatchTransitionInput {
                workspace_id: ids.ws_a,
                batch_id: ids.quarantined_batch,
                expected_version: 1,
                reason: Some("   ".to_string()),
            })
            .unwrap_err();
        assert!(matches!(blank_q, StorageError::InvalidInput { .. }));

        // Release pre-seeded quarantined batch, then quarantine again using an active batch id.
        let _rel = storage
            .enqueue_release_batch(EnqueueBatchTransitionInput {
                workspace_id: ids.ws_a,
                batch_id: ids.quarantined_batch,
                expected_version: 1,
                reason: None,
            })
            .unwrap();
        let active_batch_id: Uuid = storage
            .query_item_detail(
                ids.ws_a,
                ids.item_alcohol,
                NaiveDate::from_ymd_opt(2026, 12, 18).unwrap(),
            )
            .unwrap()
            .batches
            .into_iter()
            .find(|b| b.status == BatchStatus::Active)
            .unwrap()
            .id
            .unwrap();
        let quarantine = storage
            .enqueue_quarantine_batch(EnqueueBatchTransitionInput {
                workspace_id: ids.ws_a,
                batch_id: active_batch_id,
                expected_version: 1,
                reason: Some("Envase abollado en inspección".to_string()),
            })
            .unwrap();

        // 7. Starter template & RFID registration/update + Duplicate EPC check.
        storage
            .enqueue_apply_starter_template(ids.ws_a, StarterTemplateProfile::Pharmacy)
            .unwrap();
        let rfid = storage
            .enqueue_register_rfid_tag(EnqueueRegisterRfidTagInput {
                workspace_id: ids.ws_a,
                id: None,
                epc: "E280-OFFLINE-001".to_string(),
                tid: Some("TID-01".to_string()),
                tag_type: RfidTagType::Uhf,
                target_type: RfidTargetType::ItemUnit,
                item_id: Some(offline_item),
                item_uom_id: None,
                batch_id: None,
                location_id: None,
            })
            .unwrap();
        let dup_epc = storage
            .enqueue_register_rfid_tag(EnqueueRegisterRfidTagInput {
                workspace_id: ids.ws_a,
                id: None,
                epc: "e280-offline-001".to_string(),
                tid: None,
                tag_type: RfidTagType::Uhf,
                target_type: RfidTargetType::ItemUnit,
                item_id: Some(offline_item),
                item_uom_id: None,
                batch_id: None,
                location_id: None,
            })
            .unwrap_err();
        assert!(matches!(dup_epc, StorageError::InvalidInput { .. }));

        storage
            .enqueue_update_rfid_tag(EnqueueUpdateRfidTagInput {
                workspace_id: ids.ws_a,
                tag_id: rfid.entity_id,
                expected_version: 1,
                epc: None,
                tid: None,
                tag_type: None,
                target_type: None,
                item_id: None,
                item_uom_id: None,
                batch_id: None,
                location_id: None,
                status: Some(RfidTagStatus::Damaged),
            })
            .unwrap();

        // 8. ReusableAsset status change folds into catalog item.
        storage
            .enqueue_create_item(EnqueueCreateItemInput {
                workspace_id: ids.ws_a,
                id: Some(asset_item),
                sku: Some("AST-99".to_string()),
                barcode: None,
                qr_token: None,
                name: "Bomba infusión".to_string(),
                photo_media_id: None,
                item_kind: ItemKind::ReusableAsset,
                category: "Equipos".to_string(),
                base_unit: CountingUnit::Unit,
                pack_size_note: None,
                min_stock: 1,
                par_level: 1,
                safety_stock_days: 0,
                ordering_cost: None,
                holding_cost_annual: None,
                preferred_supplier_id: None,
                default_location_id: Some(ids.loc_a1),
                asset_status: Some(AssetStatus::Operational),
                maintenance_notes: Some("Calibración anual".to_string()),
                next_maintenance_date: NaiveDate::from_ymd_opt(2027, 6, 1),
                last_unit_cost: None,
                last_sale_price: None,
                currency: None,
                notes: None,
                uoms: Vec::new(),
            })
            .unwrap();
        storage
            .enqueue_extended_movement(EnqueueExtendedMovementInput {
                base: EnqueueMovementInput {
                    workspace_id: ids.ws_a,
                    item_id: asset_item,
                    location_id: ids.loc_a1,
                    movement_kind: MovementKind::AssetStatusChange,
                    capture_method: CaptureMethod::Manual,
                    qty_delta: 0,
                    batch_id: None,
                    reason: Some("Mantenimiento preventivo".to_string()),
                    depends_on: Vec::new(),
                },
                target_location_id: None,
                batch_code: None,
                expires_at: None,
                rfid_tag_id: None,
                unit_cost: None,
                unit_sale_price: None,
                currency: None,
                new_asset_status: Some(AssetStatus::Maintenance),
            })
            .unwrap();

        (
            loc_src.operation_id,
            loc_dst.operation_id,
            sup.operation_id,
            item.operation_id,
            intake.operation_id,
            transfer.operation_id,
            quarantine.operation_id,
            rfid.operation_id,
        )
    };

    // Reopen from disk and assert every folded view matches without touching `*_view` tables.
    let reopened = Storage::open(&temp.path).unwrap();
    let _ = (op_loc_src, op_loc_dst, op_sup, op_item, op_intake, op_transfer, op_quarantine, op_rfid);

    assert_eq!(
        reopened.folded_balance_at(ids.ws_a, offline_item, offline_loc_src).unwrap().folded_qty,
        4
    );
    assert_eq!(
        reopened.folded_balance_at(ids.ws_a, offline_item, offline_loc_dst).unwrap().folded_qty,
        2
    );

    let detail = reopened
        .query_item_detail(
            ids.ws_a,
            offline_item,
            NaiveDate::from_ymd_opt(2026, 12, 18).unwrap(),
        )
        .unwrap();
    assert_eq!(detail.total_folded_qty, 6);
    assert_eq!(detail.uoms.len(), 1);
    assert_eq!(detail.uoms[0].uom_code, "CAJA10");
    assert_eq!(detail.batches.len(), 1);
    assert_eq!(detail.batches[0].batch_code, "LOT-OFF-01");
    assert!(detail.batches[0].is_pending_sync);
    assert_eq!(detail.movements.len(), 2);
    assert_eq!(detail.rfid_tags.len(), 1);
    assert_eq!(detail.rfid_tags[0].status, RfidTagStatus::Damaged);

    let cat_items = reopened.query_catalog_items(ids.ws_a).unwrap();
    let folded_asset = cat_items.iter().find(|it| it.id == asset_item).unwrap();
    assert_eq!(folded_asset.asset_status, Some(AssetStatus::Maintenance));
    assert_eq!(reopened.query_catalog_suppliers(ids.ws_a).unwrap().len(), 1);
}

#[test]
fn t06_cycle_count_folding_expirable_guard_and_incidents_with_photo() {
    let temp = TempDb::new("t06-cycle-count-incidents");
    let ids = build_fixture_ids();
    let today = NaiveDate::from_ymd_opt(2026, 12, 18).unwrap();

    let (gloves_start, alcohol_start, incident_id, media_id) = {
        let mut storage = Storage::open(&temp.path).unwrap();
        seed_workspace_a(&mut storage, &ids);

        let cc_items = storage.query_cycle_count_items(ids.ws_a, ids.loc_a1).unwrap();
        assert!(!cc_items.is_empty());

        let initial_open_incidents = storage
            .query_incidents(ids.ws_a)
            .unwrap()
            .into_iter()
            .filter(|i| i.status == IncidentStatus::Open)
            .count();

        let gloves_start = storage
            .folded_balance_at(ids.ws_a, ids.item_gloves, ids.loc_a1)
            .unwrap()
            .folded_qty;
        let alcohol_start = storage
            .folded_balance_at(ids.ws_a, ids.item_alcohol, ids.loc_a2)
            .unwrap()
            .folded_qty;
        assert!(alcohol_start >= 1, "seeded expirable item must have >= 1 to test negative count");

        // 1. Blind positive count on ExpirableConsumable must abort cleanly with zero partial writes.
        let outbox_before = storage.list_outbox_pending().unwrap().len();
        let err = storage
            .enqueue_submit_cycle_count(EnqueueSubmitCycleCountInput {
                workspace_id: ids.ws_a,
                cycle_count_id: None,
                location_id: Some(ids.loc_a1),
                abc_scope: Some(CycleCountAbcScope::All),
                reason: Some("Surplus expirable".to_string()),
                lines: vec![
                    EnqueueCycleCountLineInput {
                        id: None,
                        item_id: ids.item_gloves,
                        location_id: None,
                        counted_qty: gloves_start + 3,
                        capture_method: Some(CaptureMethod::Manual),
                    },
                    EnqueueCycleCountLineInput {
                        id: None,
                        item_id: ids.item_alcohol,
                        location_id: Some(ids.loc_a2),
                        counted_qty: alcohol_start + 1,
                        capture_method: Some(CaptureMethod::Manual),
                    },
                ],
            })
            .unwrap_err();
        assert!(matches!(
            err,
            StorageError::BatchRequiredForPositiveAdjustment {
                item_id,
                location_id,
            } if item_id == ids.item_alcohol && location_id == ids.loc_a2
        ));
        assert_eq!(storage.list_outbox_pending().unwrap().len(), outbox_before);

        // 2. Valid multi-item count (+3 on Consumable, reduce Expirable to 0) folds immediately.
        let cc_op = storage
            .enqueue_submit_cycle_count(EnqueueSubmitCycleCountInput {
                workspace_id: ids.ws_a,
                cycle_count_id: None,
                location_id: Some(ids.loc_a1),
                abc_scope: Some(CycleCountAbcScope::All),
                reason: Some("Conteo matinal".to_string()),
                lines: vec![
                    EnqueueCycleCountLineInput {
                        id: None,
                        item_id: ids.item_gloves,
                        location_id: None,
                        counted_qty: gloves_start + 3,
                        capture_method: Some(CaptureMethod::Manual),
                    },
                    EnqueueCycleCountLineInput {
                        id: None,
                        item_id: ids.item_alcohol,
                        location_id: Some(ids.loc_a2),
                        counted_qty: 0,
                        capture_method: Some(CaptureMethod::Manual),
                    },
                ],
            })
            .unwrap();
        assert!(cc_op.operation_id.get_version_num() == 7);

        // Both folded_balance_at AND Dashboard snapshot reflect new quantities without mutating *_view.
        assert_eq!(
            storage
                .folded_balance_at(ids.ws_a, ids.item_gloves, ids.loc_a1)
                .unwrap()
                .folded_qty,
            gloves_start + 3
        );
        assert_eq!(
            storage
                .folded_balance_at(ids.ws_a, ids.item_alcohol, ids.loc_a2)
                .unwrap()
                .folded_qty,
            0
        );

        // Manual check invariant: -1 on Dashboard after negative cycle count (to 0) hits InsufficientStock!
        let neg_after_cc = storage
            .enqueue_stock_movement(EnqueueMovementInput {
                workspace_id: ids.ws_a,
                item_id: ids.item_alcohol,
                location_id: ids.loc_a2,
                movement_kind: MovementKind::UsageOut,
                capture_method: CaptureMethod::Manual,
                qty_delta: -1,
                batch_id: None,
                reason: Some("Debe fallar contra saldo plegado a 0".to_string()),
                depends_on: Vec::new(),
            })
            .unwrap_err();
        assert!(matches!(
            neg_after_cc,
            StorageError::InsufficientStock {
                available_qty: 0,
                requested_delta: -1,
                ..
            }
        ));

        // Subsequent -1 on Consumable subtracts from (gloves_start + 3).
        let after_minus = storage
            .enqueue_stock_movement(EnqueueMovementInput {
                workspace_id: ids.ws_a,
                item_id: ids.item_gloves,
                location_id: ids.loc_a1,
                movement_kind: MovementKind::UsageOut,
                capture_method: CaptureMethod::Manual,
                qty_delta: -1,
                batch_id: None,
                reason: Some("Salida tras conteo".to_string()),
                depends_on: Vec::new(),
            })
            .unwrap();
        assert_eq!(after_minus.folded_qty_after, gloves_start + 2);

        // 3. CreateIncident with local photo chains depends_on_json -> media_id & updates open_incidents.
        let media = storage
            .enqueue_offline_media(OfflineMediaInput {
                media_id: None,
                purpose: MediaPurpose::IncidentPhoto,
                local_path: "/tmp/incidencia.jpg".to_string(),
                mime_type: "image/jpeg".to_string(),
                byte_size: 2048,
                sha256: "a".repeat(64),
            })
            .unwrap();
        let inc_op = storage
            .enqueue_create_incident(EnqueueCreateIncidentInput {
                workspace_id: ids.ws_a,
                id: None,
                incident_type: IncidentType::Damaged,
                item_id: Some(ids.item_gloves),
                batch_id: None,
                location_id: Some(ids.loc_a1),
                restock_order_id: None,
                scan_session_id: None,
                unknown_epc: None,
                photo_media_id: Some(media.media_id),
                notes: Some("Caja húmeda en pasillo A".to_string()),
            })
            .unwrap();

        let pending_ops = storage.list_outbox_pending().unwrap();
        let inc_outbox = pending_ops
            .iter()
            .find(|o| o.operation_id == inc_op.operation_id)
            .unwrap();
        assert!(inc_outbox.depends_on.contains(&media.media_id));

        let dash = storage
            .query_dashboard_bundle(&DashboardQuery {
                workspace_id: ids.ws_a,
                local_civil_date: today,
                location_id: None,
                item_kind: None,
                search: None,
            })
            .unwrap();
        assert_eq!(dash.snapshot.alerts.open_incidents_count, initial_open_incidents + 1);

        (gloves_start, initial_open_incidents, inc_op.entity_id, media.media_id)
    };

    // 4. Reopen from disk, verify persistence, resolve incident, and confirm open_incidents returns to baseline.
    let mut reopened = Storage::open(&temp.path).unwrap();
    assert_eq!(
        reopened
            .folded_balance_at(ids.ws_a, ids.item_gloves, ids.loc_a1)
            .unwrap()
            .folded_qty,
        gloves_start + 2
    );
    let list = reopened.query_incidents(ids.ws_a).unwrap();
    let created = list.iter().find(|i| i.id == incident_id).unwrap();
    assert_eq!(created.photo_media_id, Some(media_id));
    assert_eq!(created.status, IncidentStatus::Open);

    reopened
        .enqueue_resolve_incident(EnqueueResolveIncidentInput {
            workspace_id: ids.ws_a,
            incident_id,
            status: IncidentStatus::Resolved,
            resolution_note: Some("Merma separada".to_string()),
        })
        .unwrap();

    let resolved_list = reopened.query_incidents(ids.ws_a).unwrap();
    let resolved = resolved_list.iter().find(|i| i.id == incident_id).unwrap();
    assert_eq!(resolved.status, IncidentStatus::Resolved);
    assert_eq!(resolved.resolution_note.as_deref(), Some("Merma separada"));
    assert_eq!(resolved.notes.as_deref(), created.notes.as_deref());

    let dash_after = reopened
        .query_dashboard_bundle(&DashboardQuery {
            workspace_id: ids.ws_a,
            local_civil_date: today,
            location_id: None,
            item_kind: None,
            search: None,
        })
        .unwrap();
    assert_eq!(dash_after.snapshot.alerts.open_incidents_count, alcohol_start);
}

#[test]
fn t09_restock_suggestions_draft_sent_blind_receiving_and_reopen_persistence() {
    let temp = TempDb::new("t09-restock-blind-receiving");
    let ids = build_fixture_ids();
    let today = NaiveDate::from_ymd_opt(2026, 12, 18).unwrap();

    let (order_id, gloves_before, alcohol_before) = {
        let mut storage = Storage::open(&temp.path).unwrap();
        seed_workspace_a(&mut storage, &ids);

        let sup_op = storage
            .enqueue_create_supplier(EnqueueCreateSupplierInput {
                workspace_id: ids.ws_a,
                id: None,
                name: "Distribuidora Norte".to_string(),
                phone_code: Some("+34".to_string()),
                phone: Some("600111222".to_string()),
                email: None,
                avg_lead_time_days: Some(2),
                notes: None,
            })
            .unwrap();

        // Assign preferred supplier to item_gloves (current=4 <= min_stock, check below).
        let gloves_meta = storage
            .query_catalog_items(ids.ws_a)
            .unwrap()
            .into_iter()
            .find(|it| it.id == ids.item_gloves)
            .unwrap();
        storage
            .enqueue_update_item(EnqueueUpdateItemInput {
                workspace_id: ids.ws_a,
                item_id: ids.item_gloves,
                expected_version: gloves_meta.version,
                sku: None,
                barcode: None,
                name: None,
                photo_media_id: None,
                category: None,
                base_unit: None,
                pack_size_note: None,
                min_stock: Some(10),
                par_level: Some(20),
                safety_stock_days: None,
                ordering_cost: None,
                holding_cost_annual: None,
                preferred_supplier_id: Some(Some(sup_op.entity_id)),
                default_location_id: None,
                asset_status: None,
                maintenance_notes: None,
                next_maintenance_date: None,
                last_unit_cost: None,
                last_sale_price: None,
                currency: None,
                notes: None,
                status: None,
                uoms: None,
            })
            .unwrap();

        let suggestions = storage.query_restock_suggestions(ids.ws_a).unwrap();
        let sup_group = suggestions
            .iter()
            .find(|g| g.whatsapp_group.supplier_id == Some(sup_op.entity_id))
            .expect("gloves grouped under offline supplier");
        assert_eq!(sup_group.items[0].item_id, ids.item_gloves);
        assert!(sup_group.items[0].suggested_qty > 0);

        let gloves_before = storage
            .folded_balance_at(ids.ws_a, ids.item_gloves, ids.loc_a1)
            .unwrap()
            .folded_qty;
        let alcohol_before = storage
            .folded_balance_at(ids.ws_a, ids.item_alcohol, ids.loc_a2)
            .unwrap()
            .folded_qty;

        // 1. Draft order (Requested 10 gloves, 5 alcohol) with blind_receiving = true.
        let draft_op = storage
            .enqueue_upsert_restock_order(EnqueueUpsertRestockOrderInput {
                workspace_id: ids.ws_a,
                order_id: None,
                supplier_id: Some(Some(sup_op.entity_id)),
                blind_receiving: Some(true),
                notes: Some(Some("Pedido urgente".to_string())),
                status: Some(RestockOrderStatus::Draft),
                expected_version: None,
                items: Some(vec![
                    EnqueueRestockOrderItemInput {
                        id: None,
                        item_id: ids.item_gloves,
                        requested_qty: 10,
                        destination_location_id: Some(ids.loc_a1),
                        unit_cost: Some("4.50".to_string()),
                        currency: Some("EUR".to_string()),
                        batch_code: None,
                        expires_at: None,
                    },
                    EnqueueRestockOrderItemInput {
                        id: None,
                        item_id: ids.item_alcohol,
                        requested_qty: 5,
                        destination_location_id: Some(ids.loc_a2),
                        unit_cost: None,
                        currency: None,
                        batch_code: None,
                        expires_at: None,
                    },
                ]),
            })
            .unwrap();
        let order_id = draft_op.entity_id;

        // Cannot receive before Sent!
        let early_err = storage
            .enqueue_receive_restock_order(EnqueueReceiveRestockOrderInput {
                workspace_id: ids.ws_a,
                order_id,
                expected_version: None,
                lines: vec![EnqueueReceiveRestockLineInput {
                    order_item_id: None,
                    item_id: Some(ids.item_gloves),
                    destination_location_id: Some(ids.loc_a1),
                    counted_qty: 10,
                    batch_code: None,
                    expires_at: None,
                    unit_cost: None,
                    currency: None,
                    capture_method: Some(CaptureMethod::Manual),
                }],
            })
            .unwrap_err();
        assert!(matches!(early_err, StorageError::InvalidInput { .. }));

        // 2. Send order (`draft -> sent`).
        let send_op = storage
            .enqueue_send_restock_order(EnqueueSendRestockOrderInput {
                workspace_id: ids.ws_a,
                order_id,
                expected_version: None,
            })
            .unwrap();
        let send_outbox = storage
            .list_outbox_pending()
            .unwrap()
            .into_iter()
            .find(|o| o.operation_id == send_op.operation_id)
            .unwrap();
        assert!(send_outbox.depends_on.contains(&draft_op.operation_id));

        // 3. Blind receive requires batch_code + expires_at for expirable_consumable.
        let batch_err = storage
            .enqueue_receive_restock_order(EnqueueReceiveRestockOrderInput {
                workspace_id: ids.ws_a,
                order_id,
                expected_version: None,
                lines: vec![
                    EnqueueReceiveRestockLineInput {
                        order_item_id: None,
                        item_id: Some(ids.item_gloves),
                        destination_location_id: Some(ids.loc_a1),
                        counted_qty: 8, // discrepancy -2 -> optimistic incident only!
                        batch_code: None,
                        expires_at: None,
                        unit_cost: None,
                        currency: None,
                        capture_method: Some(CaptureMethod::Manual),
                    },
                    EnqueueReceiveRestockLineInput {
                        order_item_id: None,
                        item_id: Some(ids.item_alcohol),
                        destination_location_id: Some(ids.loc_a2),
                        counted_qty: 5,
                        batch_code: None,
                        expires_at: None,
                        unit_cost: None,
                        currency: None,
                        capture_method: Some(CaptureMethod::Manual),
                    },
                ],
            })
            .unwrap_err();
        assert!(matches!(
            batch_err,
            StorageError::BatchRequiredForPositiveAdjustment { .. }
        ));

        // 4. Receive cleanly with batch + expiry on alcohol and discrepancy (8 vs 10) on gloves.
        storage
            .enqueue_receive_restock_order(EnqueueReceiveRestockOrderInput {
                workspace_id: ids.ws_a,
                order_id,
                expected_version: None,
                lines: vec![
                    EnqueueReceiveRestockLineInput {
                        order_item_id: None,
                        item_id: Some(ids.item_gloves),
                        destination_location_id: Some(ids.loc_a1),
                        counted_qty: 8,
                        batch_code: None,
                        expires_at: None,
                        unit_cost: Some("4.50".to_string()),
                        currency: Some("EUR".to_string()),
                        capture_method: Some(CaptureMethod::Barcode),
                    },
                    EnqueueReceiveRestockLineInput {
                        order_item_id: None,
                        item_id: Some(ids.item_alcohol),
                        destination_location_id: Some(ids.loc_a2),
                        counted_qty: 5,
                        batch_code: Some("LOT-REC-9".to_string()),
                        expires_at: Some(NaiveDate::from_ymd_opt(2027, 9, 1).unwrap()),
                        unit_cost: None,
                        currency: None,
                        capture_method: Some(CaptureMethod::Manual),
                    },
                ],
            })
            .unwrap();

        // No duplicate CreateIncident outbox row emitted!
        let create_incident_count = storage
            .list_outbox_pending()
            .unwrap()
            .into_iter()
            .filter(|o| o.action == "CreateIncident")
            .count();
        assert_eq!(create_incident_count, 0);

        (order_id, gloves_before, alcohol_before)
    };

    // 5. Reopen SQLite and verify folded balances, order status, new batch, discrepancy incident, and untouched *_view.
    let reopened = Storage::open(&temp.path).unwrap();
    assert_eq!(
        reopened
            .folded_balance_at(ids.ws_a, ids.item_gloves, ids.loc_a1)
            .unwrap()
            .folded_qty,
        gloves_before + 8
    );
    assert_eq!(
        reopened
            .folded_balance_at(ids.ws_a, ids.item_alcohol, ids.loc_a2)
            .unwrap()
            .folded_qty,
        alcohol_before + 5
    );

    let orders = reopened.query_restock_orders(ids.ws_a).unwrap();
    let rec_order = orders.iter().find(|o| o.order.id == order_id).unwrap();
    assert_eq!(rec_order.order.status, RestockOrderStatus::Received);
    assert_eq!(rec_order.items[0].discrepancy_qty, Some(-2));

    let detail = reopened
        .query_item_detail(ids.ws_a, ids.item_alcohol, today)
        .unwrap();
    assert!(detail.batches.iter().any(|b| b.batch_code == "LOT-REC-9" && b.is_pending_sync));

    let incidents = reopened.query_incidents(ids.ws_a).unwrap();
    assert!(incidents.iter().any(|i| {
        i.incident_type == IncidentType::QuantityMismatch && i.restock_order_id == Some(order_id)
    }));
}

#[test]
fn t05_projects_categories_level_position_and_resolution_note() {
    let ids = build_fixture_ids();
    let mut storage = Storage::open_in_memory().unwrap();
    storage.bind_workspace(ids.ws_a).unwrap();
    seed_workspace_a(&mut storage, &ids);

    let ts = "2026-12-21T10:00:00.000000Z".to_string();
    let cat_epp = Uuid::now_v7();
    let cat_old = Uuid::now_v7();
    let loc_level = Uuid::now_v7();
    let loc_pos = Uuid::now_v7();
    let inc_id = Uuid::now_v7();

    storage
        .apply_sync_changes(
            ids.ws_a,
            &[
                SyncChangeEntity::UpsertCategory(CategoryProjection {
                    id: cat_epp,
                    workspace_id: ids.ws_a,
                    name: "EPP".to_string(),
                    status: EntityStatus::Active,
                    version: 1,
                    created_at: ts.clone(),
                    updated_at: ts.clone(),
                }),
                SyncChangeEntity::UpsertCategory(CategoryProjection {
                    id: cat_old,
                    workspace_id: ids.ws_a,
                    name: "Archivo".to_string(),
                    status: EntityStatus::Inactive,
                    version: 1,
                    created_at: ts.clone(),
                    updated_at: ts.clone(),
                }),
                SyncChangeEntity::UpsertLocation(LocationProjection {
                    id: loc_level,
                    workspace_id: ids.ws_a,
                    parent_id: Some(ids.loc_a1),
                    name: "Nivel 3".to_string(),
                    code: "P01-E01-N03".to_string(),
                    location_type: LocationType::Level,
                    location_role: LocationRole::PickFace,
                    qr_token: "qr-lvl-3".to_string(),
                    rfid_epc: None,
                    map_x: None,
                    map_y: None,
                    status: EntityStatus::Active,
                    version: 1,
                    updated_at: ts.clone(),
                }),
                SyncChangeEntity::UpsertLocation(LocationProjection {
                    id: loc_pos,
                    workspace_id: ids.ws_a,
                    parent_id: Some(loc_level),
                    name: "Posición A".to_string(),
                    code: "P01-E01-N03-A".to_string(),
                    location_type: LocationType::Position,
                    location_role: LocationRole::PickFace,
                    qr_token: "qr-pos-a".to_string(),
                    rfid_epc: None,
                    map_x: None,
                    map_y: None,
                    status: EntityStatus::Active,
                    version: 1,
                    updated_at: ts.clone(),
                }),
                SyncChangeEntity::UpsertIncident(IncidentProjection {
                    id: inc_id,
                    workspace_id: ids.ws_a,
                    incident_type: IncidentType::Damaged,
                    item_id: Some(ids.item_gloves),
                    location_id: Some(loc_pos),
                    restock_order_id: None,
                    batch_id: None,
                    scan_session_id: None,
                    unknown_epc: None,
                    photo_media_id: None,
                    notes: Some("Caja aplastada".to_string()),
                    resolution_note: Some("Repuesto por proveedor".to_string()),
                    status: IncidentStatus::Resolved,
                    actor_user_id: None,
                    resolved_by_user_id: None,
                    created_at: ts.clone(),
                    resolved_at: Some(ts.clone()),
                }),
            ],
            101,
            &ts,
        )
        .unwrap();

    let active_cats = storage.list_categories(ids.ws_a, false).unwrap();
    assert_eq!(active_cats.len(), 1);
    assert_eq!(active_cats[0].name, "EPP");

    let all_cats = storage.list_categories(ids.ws_a, true).unwrap();
    assert_eq!(all_cats.len(), 2);
    assert_eq!(all_cats[0].name, "Archivo");
    assert_eq!(all_cats[1].name, "EPP");

    let incidents = storage.query_incidents(ids.ws_a).unwrap();
    let inc = incidents.iter().find(|i| i.id == inc_id).unwrap();
    assert_eq!(
        inc.resolution_note.as_deref(),
        Some("Repuesto por proveedor")
    );

    // Deleting category removes it from categories_view atomically.
    storage
        .apply_sync_changes(
            ids.ws_a,
            &[SyncChangeEntity::DeleteCategory { id: cat_old }],
            102,
            &ts,
        )
        .unwrap();
    assert_eq!(storage.list_categories(ids.ws_a, true).unwrap().len(), 1);
}

#[test]
fn t11_restock_receive_discrepancy_uses_deterministic_uuid_resolves_offline_and_enforces_manage() {
    let temp = TempDb::new("t11-restock-discrepancy-resolve");
    let ids = build_fixture_ids();

    let (order_id, recv_op_id, disc_inc_id, original_note) = {
        let mut storage = Storage::open(&temp.path).unwrap();
        seed_workspace_a(&mut storage, &ids);

        let draft_op = storage
            .enqueue_upsert_restock_order(EnqueueUpsertRestockOrderInput {
                workspace_id: ids.ws_a,
                order_id: None,
                supplier_id: None,
                blind_receiving: Some(true),
                notes: None,
                status: Some(RestockOrderStatus::Draft),
                expected_version: None,
                items: Some(vec![EnqueueRestockOrderItemInput {
                    id: None,
                    item_id: ids.item_gloves,
                    requested_qty: 10,
                    destination_location_id: Some(ids.loc_a1),
                    unit_cost: None,
                    currency: None,
                    batch_code: None,
                    expires_at: None,
                }]),
            })
            .unwrap();
        let order_id = draft_op.entity_id;

        storage
            .enqueue_send_restock_order(EnqueueSendRestockOrderInput {
                workspace_id: ids.ws_a,
                order_id,
                expected_version: None,
            })
            .unwrap();

        let recv_op = storage
            .enqueue_receive_restock_order(EnqueueReceiveRestockOrderInput {
                workspace_id: ids.ws_a,
                order_id,
                expected_version: None,
                lines: vec![EnqueueReceiveRestockLineInput {
                    order_item_id: None,
                    item_id: Some(ids.item_gloves),
                    destination_location_id: Some(ids.loc_a1),
                    counted_qty: 7, // discrepancy -3
                    batch_code: None,
                    expires_at: None,
                    unit_cost: None,
                    currency: None,
                    capture_method: Some(CaptureMethod::Manual),
                }],
            })
            .unwrap();

        let outbox_row = storage
            .list_outbox_pending()
            .unwrap()
            .into_iter()
            .find(|o| o.operation_id == recv_op.operation_id)
            .unwrap();
        let payload_json: serde_json::Value =
            serde_json::from_str(&outbox_row.payload_json).unwrap();
        let wire_inc_id_str = payload_json["lines"][0]["discrepancyIncidentId"]
            .as_str()
            .expect("discrepancyIncidentId must be populated on discrepancy");
        let wire_inc_id = Uuid::parse_str(wire_inc_id_str).unwrap();
        assert_eq!(wire_inc_id.get_version_num(), 7);

        let disc = storage
            .query_incidents(ids.ws_a)
            .unwrap()
            .into_iter()
            .find(|i| i.id == wire_inc_id)
            .expect("discrepancy incident must fold with matching wire UUIDv7");
        let note = disc.notes.clone().expect("Spanish discrepancy note");
        assert!(note.contains("Recepción a ciegas"));
        assert!(note.contains("-3"));

        // Downgrade role permissions to inventory_use only -> resolving must fail with ForbiddenPermission(inventory_manage).
        storage
            .apply_sync_changes(
                ids.ws_a,
                &[SyncChangeEntity::UpsertWorkspaceContext(WorkspaceContextProjection {
                    workspace_id: ids.ws_a,
                    name: "Almacén Central".to_string(),
                    time_zone: "UTC".to_string(),
                    default_currency: "EUR".to_string(),
                    role: WorkspaceRole::Member,
                    permissions: WorkspacePermissions {
                        inventory_read: PermissionGrant::Granted,
                        inventory_use: PermissionGrant::Granted,
                        inventory_manage: PermissionGrant::None,
                        analytics_read: PermissionGrant::None,
                    },
                    updated_at: "2026-12-20T10:00:00Z".to_string(),
                })],
                99,
                "2026-12-20T10:00:00Z",
            )
            .unwrap();

        let forbidden = storage
            .enqueue_resolve_incident(EnqueueResolveIncidentInput {
                workspace_id: ids.ws_a,
                incident_id: wire_inc_id,
                status: IncidentStatus::Resolved,
                resolution_note: Some("No autorizado".to_string()),
            })
            .unwrap_err();
        assert!(matches!(
            forbidden,
            StorageError::ForbiddenPermission {
                permission: "inventory_manage"
            }
        ));

        // Restore inventory_manage permission and resolve offline discrepancy BEFORE sync.
        storage
            .apply_sync_changes(
                ids.ws_a,
                &[SyncChangeEntity::UpsertWorkspaceContext(WorkspaceContextProjection {
                    workspace_id: ids.ws_a,
                    name: "Almacén Central".to_string(),
                    time_zone: "UTC".to_string(),
                    default_currency: "EUR".to_string(),
                    role: WorkspaceRole::Owner,
                    permissions: WorkspacePermissions::owner_all(),
                    updated_at: "2026-12-20T10:01:00Z".to_string(),
                })],
                100,
                "2026-12-20T10:01:00Z",
            )
            .unwrap();

        let res_op = storage
            .enqueue_resolve_incident(EnqueueResolveIncidentInput {
                workspace_id: ids.ws_a,
                incident_id: wire_inc_id,
                status: IncidentStatus::Resolved,
                resolution_note: Some("Proveedor enviará 3 cajas mañana".to_string()),
            })
            .unwrap();

        let res_outbox = storage
            .list_outbox_pending()
            .unwrap()
            .into_iter()
            .find(|o| o.operation_id == res_op.operation_id)
            .unwrap();
        assert!(
            res_outbox.depends_on.contains(&recv_op.operation_id),
            "ResolveIncident on unsynced restock_receive discrepancy must depend on ReceiveRestockOrder op"
        );
        let res_payload: serde_json::Value = serde_json::from_str(&res_outbox.payload_json).unwrap();
        assert!(res_payload.get("notes").is_none());
        assert_eq!(
            res_payload["resolutionNote"].as_str(),
            Some("Proveedor enviará 3 cajas mañana")
        );

        (order_id, recv_op.operation_id, wire_inc_id, note)
    };

    // Reopen SQLite from disk and verify original Spanish note + resolution_note survive.
    let mut reopened = Storage::open(&temp.path).unwrap();
    let inc = reopened
        .query_incidents(ids.ws_a)
        .unwrap()
        .into_iter()
        .find(|i| i.id == disc_inc_id)
        .unwrap();
    assert_eq!(inc.status, IncidentStatus::Resolved);
    assert_eq!(inc.notes.as_deref(), Some(original_note.as_str()));
    assert_eq!(
        inc.resolution_note.as_deref(),
        Some("Proveedor enviará 3 cajas mañana")
    );

    // Also verify post-sync resolution (incident projected into incidents_view with the same UUIDv7).
    let synced_inc_id = Uuid::now_v7();
    reopened
        .apply_sync_changes(
            ids.ws_a,
            &[SyncChangeEntity::UpsertIncident(IncidentProjection {
                id: synced_inc_id,
                workspace_id: ids.ws_a,
                incident_type: IncidentType::QuantityMismatch,
                item_id: Some(ids.item_gloves),
                location_id: Some(ids.loc_a1),
                restock_order_id: Some(order_id),
                batch_id: None,
                scan_session_id: None,
                unknown_epc: None,
                photo_media_id: None,
                notes: Some("Recepción a ciegas: diferencia de cantidad (contado 7 vs solicitado 10, diferencia -3).".to_string()),
                resolution_note: None,
                status: IncidentStatus::Open,
                actor_user_id: None,
                resolved_by_user_id: None,
                created_at: "2026-12-20T10:02:00Z".to_string(),
                resolved_at: None,
            })],
            101,
            "2026-12-20T10:02:00Z",
        )
        .unwrap();
    let _ = recv_op_id;
    reopened
        .enqueue_resolve_incident(EnqueueResolveIncidentInput {
            workspace_id: ids.ws_a,
            incident_id: synced_inc_id,
            status: IncidentStatus::Dismissed,
            resolution_note: None,
        })
        .unwrap();
    let dismissed = reopened
        .query_incidents(ids.ws_a)
        .unwrap()
        .into_iter()
        .find(|i| i.id == synced_inc_id)
        .unwrap();
    assert_eq!(dismissed.status, IncidentStatus::Dismissed);
    assert!(dismissed.notes.as_deref().unwrap().contains("-3"));
    assert!(dismissed.resolution_note.is_none());
}

#[test]
fn query_supplier_name_folds_view_and_offline_intents() {
    let temp = TempDb::new("query-supplier-name");
    let ids = build_fixture_ids();
    let mut storage = Storage::open(&temp.path).unwrap();
    seed_workspace_a(&mut storage, &ids);

    let offline_sup_id = Uuid::now_v7();
    assert_eq!(
        storage
            .query_supplier_name(ids.ws_a, offline_sup_id)
            .unwrap(),
        None
    );

    let created = storage
        .enqueue_create_supplier(EnqueueCreateSupplierInput {
            workspace_id: ids.ws_a,
            id: Some(offline_sup_id),
            name: "Distribuidora Alfa".to_string(),
            phone_code: None,
            phone: None,
            email: None,
            avg_lead_time_days: Some(2),
            notes: None,
        })
        .unwrap();
    assert_eq!(
        storage
            .query_supplier_name(ids.ws_a, offline_sup_id)
            .unwrap()
            .as_deref(),
        Some("Distribuidora Alfa")
    );

    // UpdateSupplier intent must override the earlier CreateSupplier name.
    storage
        .enqueue_update_supplier(EnqueueUpdateSupplierInput {
            workspace_id: ids.ws_a,
            supplier_id: offline_sup_id,
            expected_version: 1,
            name: Some("Distribuidora Beta".to_string()),
            phone_code: None,
            phone: None,
            email: None,
            avg_lead_time_days: None,
            notes: None,
            status: None,
        })
        .unwrap();
    let _ = created;
    assert_eq!(
        storage
            .query_supplier_name(ids.ws_a, offline_sup_id)
            .unwrap()
            .as_deref(),
        Some("Distribuidora Beta")
    );

    // Synced supplier in suppliers_view resolves cleanly when no intents exist.
    let synced_sup_id = Uuid::now_v7();
    storage
        .apply_sync_changes(
            ids.ws_a,
            &[SyncChangeEntity::UpsertSupplier(SupplierProjection {
                id: synced_sup_id,
                workspace_id: ids.ws_a,
                name: "Suministros View".to_string(),
                phone_code: None,
                phone: None,
                email: None,
                avg_lead_time_days: Some(5),
                notes: None,
                status: EntityStatus::Active,
                version: 1,
                updated_at: "2026-12-21T10:00:00Z".to_string(),
            })],
            120,
            "2026-12-21T10:00:00Z",
        )
        .unwrap();
    assert_eq!(
        storage
            .query_supplier_name(ids.ws_a, synced_sup_id)
            .unwrap()
            .as_deref(),
        Some("Suministros View")
    );
    // Workspace isolation: ws_b must not see ws_a's supplier.
    assert_eq!(
        storage
            .query_supplier_name(ids.ws_b, synced_sup_id)
            .unwrap(),
        None
    );
}

#[test]
fn t12_t14_categories_crud_rename_folding_and_location_hierarchy_cycle_check() {
    let temp = TempDb::new("t12-t14-cats-locs");
    let ids = build_fixture_ids();
    let mut storage = Storage::open(&temp.path).unwrap();
    seed_workspace_a(&mut storage, &ids);

    // 1. Offline CreateCategory + Unicode case-insensitive duplicate guard + UTF-8 byte length limit.
    let create_cat = storage
        .enqueue_create_category(EnqueueCreateCategoryInput {
            workspace_id: ids.ws_a,
            id: None,
            name: "Óptica".to_string(),
        })
        .unwrap();
    let dup = storage.enqueue_create_category(EnqueueCreateCategoryInput {
        workspace_id: ids.ws_a,
        id: None,
        name: "óptica".to_string(),
    });
    assert!(matches!(dup, Err(StorageError::InvalidInput { .. })));
    let over_120_bytes = "é".repeat(61); // 61 chars, 122 UTF-8 bytes
    assert!(over_120_bytes.chars().count() < 120 && over_120_bytes.len() > 120);
    assert!(matches!(
        storage.enqueue_create_category(EnqueueCreateCategoryInput {
            workspace_id: ids.ws_a,
            id: None,
            name: over_120_bytes,
        }),
        Err(StorageError::InvalidInput { .. })
    ));

    // 2. Rename category offline -> chains depends_on, bumps affected item version,
    //    and subsequent UpdateItem chains onto UpdateCategory!
    let gloves = storage
        .query_catalog_items(ids.ws_a)
        .unwrap()
        .into_iter()
        .find(|i| i.id == ids.item_gloves)
        .unwrap();
    let orig_gloves_version = gloves.version;
    let old_cat = storage
        .enqueue_create_category(EnqueueCreateCategoryInput {
            workspace_id: ids.ws_a,
            id: None,
            name: gloves.category.clone(),
        })
        .unwrap();
    let rename_cat = storage
        .enqueue_update_category(EnqueueUpdateCategoryInput {
            workspace_id: ids.ws_a,
            category_id: old_cat.entity_id,
            expected_version: 1,
            name: Some("EPP Renombrado".to_string()),
            status: None,
        })
        .unwrap();
    let rename_outbox = storage
        .get_outbox_entry(rename_cat.operation_id)
        .unwrap()
        .unwrap();
    assert!(rename_outbox.depends_on.contains(&old_cat.operation_id));
    assert_eq!(rename_outbox.action, "UpdateCategory");
    assert!(
        storage
            .query_catalog_categories(ids.ws_a)
            .unwrap()
            .iter()
            .any(|c| c.id == create_cat.entity_id && c.name == "Óptica")
    );
    let gloves_after = storage
        .query_catalog_items(ids.ws_a)
        .unwrap()
        .into_iter()
        .find(|i| i.id == ids.item_gloves)
        .unwrap();
    assert_eq!(gloves_after.category, "EPP Renombrado");
    assert_eq!(gloves_after.version, orig_gloves_version + 1);

    // Chronological safety: creating a NEW category with the old name + item in it must NOT fold to "EPP Renombrado".
    let recreated_old_cat = storage
        .enqueue_create_category(EnqueueCreateCategoryInput {
            workspace_id: ids.ws_a,
            id: None,
            name: gloves.category.clone(),
        })
        .unwrap();
    let new_item_in_old = storage
        .enqueue_create_item(EnqueueCreateItemInput {
            workspace_id: ids.ws_a,
            id: None,
            sku: Some("CHR-01".to_string()),
            barcode: None,
            qr_token: None,
            name: "Item cronológico".to_string(),
            photo_media_id: None,
            item_kind: ItemKind::Consumable,
            category: gloves.category.clone(),
            base_unit: CountingUnit::Unit,
            pack_size_note: None,
            min_stock: 1,
            par_level: 2,
            safety_stock_days: 0,
            ordering_cost: Some("10".to_string()),
            holding_cost_annual: Some("1,5".to_string()),
            preferred_supplier_id: None,
            default_location_id: None,
            asset_status: None,
            maintenance_notes: None,
            next_maintenance_date: None,
            last_unit_cost: Some("5".to_string()),
            last_sale_price: Some("012.50".to_string()),
            currency: Some("eur".to_string()),
            notes: None,
            uoms: Vec::new(),
        })
        .unwrap();
    let new_item_outbox = storage
        .get_outbox_entry(new_item_in_old.operation_id)
        .unwrap()
        .unwrap();
    assert!(new_item_outbox.depends_on.contains(&recreated_old_cat.operation_id));
    let chron_item = storage
        .query_catalog_items(ids.ws_a)
        .unwrap()
        .into_iter()
        .find(|i| i.id == new_item_in_old.entity_id)
        .unwrap();
    assert_eq!(chron_item.category, gloves.category);
    assert_eq!(chron_item.ordering_cost.as_deref(), Some("10.00"));
    assert_eq!(chron_item.holding_cost_annual.as_deref(), Some("1.50"));
    assert_eq!(chron_item.last_unit_cost.as_deref(), Some("5.00"));
    assert_eq!(chron_item.last_sale_price.as_deref(), Some("12.50"));
    assert_eq!(chron_item.currency.as_deref(), Some("EUR"));

    // 3. Exact decimal validation + currency coherence rejects non-canonical/negative/zero holding cost.
    for bad in ["-1.00", "-0", "12.505", "1e3", "abc", "+5.00", "12..50", "12."] {
        assert!(
            storage
                .enqueue_update_item(EnqueueUpdateItemInput {
                    workspace_id: ids.ws_a,
                    item_id: ids.item_gloves,
                    expected_version: gloves_after.version,
                    sku: None,
                    barcode: None,
                    name: None,
                    photo_media_id: None,
                    category: None,
                    base_unit: None,
                    pack_size_note: None,
                    min_stock: None,
                    par_level: None,
                    safety_stock_days: None,
                    ordering_cost: None,
                    holding_cost_annual: None,
                    preferred_supplier_id: None,
                    default_location_id: None,
                    asset_status: None,
                    maintenance_notes: None,
                    next_maintenance_date: None,
                    last_unit_cost: Some(Some(bad.to_string())),
                    last_sale_price: None,
                    currency: Some(Some("EUR".to_string())),
                    notes: None,
                    status: None,
                    uoms: None,
                })
                .is_err(),
            "expected error for bad money input {bad}"
        );
    }
    assert!(
        storage
            .enqueue_update_item(EnqueueUpdateItemInput {
                workspace_id: ids.ws_a,
                item_id: ids.item_gloves,
                expected_version: gloves_after.version,
                sku: None,
                barcode: None,
                name: None,
                photo_media_id: None,
                category: None,
                base_unit: None,
                pack_size_note: None,
                min_stock: None,
                par_level: None,
                safety_stock_days: None,
                ordering_cost: None,
                holding_cost_annual: Some(Some("0.00".to_string())),
                preferred_supplier_id: None,
                default_location_id: None,
                asset_status: None,
                maintenance_notes: None,
                next_maintenance_date: None,
                last_unit_cost: None,
                last_sale_price: None,
                currency: Some(Some("EUR".to_string())),
                notes: None,
                status: None,
                uoms: None,
            })
            .is_err()
    );
    // Incoherent money without currency / currency without money rejected.
    assert!(
        storage
            .enqueue_update_item(EnqueueUpdateItemInput {
                workspace_id: ids.ws_a,
                item_id: ids.item_gloves,
                expected_version: gloves_after.version,
                sku: None,
                barcode: None,
                name: None,
                photo_media_id: None,
                category: None,
                base_unit: None,
                pack_size_note: None,
                min_stock: None,
                par_level: None,
                safety_stock_days: None,
                ordering_cost: None,
                holding_cost_annual: None,
                preferred_supplier_id: None,
                default_location_id: None,
                asset_status: None,
                maintenance_notes: None,
                next_maintenance_date: None,
                last_unit_cost: Some(Some("4.50".to_string())),
                last_sale_price: None,
                currency: None,
                notes: None,
                status: None,
                uoms: None,
            })
            .is_err()
    );

    // 4. Optional cost fields on UpdateItem persist, chain depends_on onto UpdateCategory, and can be cleared to null.
    let upd_cost = storage
        .enqueue_update_item(EnqueueUpdateItemInput {
            workspace_id: ids.ws_a,
            item_id: ids.item_gloves,
            expected_version: gloves_after.version,
            sku: None,
            barcode: None,
            name: None,
            photo_media_id: None,
            category: None,
            base_unit: None,
            pack_size_note: None,
            min_stock: None,
            par_level: None,
            safety_stock_days: None,
            ordering_cost: Some(Some("20".to_string())),
            holding_cost_annual: Some(Some("2,5".to_string())),
            preferred_supplier_id: None,
            default_location_id: None,
            asset_status: None,
            maintenance_notes: None,
            next_maintenance_date: None,
            last_unit_cost: Some(Some("4,5".to_string())),
            last_sale_price: Some(Some("7.90".to_string())),
            currency: Some(Some("eur".to_string())),
            notes: None,
            status: None,
            uoms: None,
        })
        .unwrap();
    let upd_cost_outbox = storage.get_outbox_entry(upd_cost.operation_id).unwrap().unwrap();
    assert!(upd_cost_outbox.depends_on.contains(&rename_cat.operation_id));

    let gloves_cost = storage
        .query_catalog_items(ids.ws_a)
        .unwrap()
        .into_iter()
        .find(|i| i.id == ids.item_gloves)
        .unwrap();
    assert_eq!(gloves_cost.ordering_cost.as_deref(), Some("20.00"));
    assert_eq!(gloves_cost.holding_cost_annual.as_deref(), Some("2.50"));
    assert_eq!(gloves_cost.last_unit_cost.as_deref(), Some("4.50"));
    assert_eq!(gloves_cost.last_sale_price.as_deref(), Some("7.90"));
    assert_eq!(gloves_cost.currency.as_deref(), Some("EUR"));

    // Clear all costs & currency + UOMs -> emits explicit JSON nulls and chains depends_on onto upd_cost.
    let clear_cost = storage
        .enqueue_update_item(EnqueueUpdateItemInput {
            workspace_id: ids.ws_a,
            item_id: ids.item_gloves,
            expected_version: gloves_cost.version,
            sku: None,
            barcode: None,
            name: None,
            photo_media_id: None,
            category: None,
            base_unit: None,
            pack_size_note: None,
            min_stock: None,
            par_level: None,
            safety_stock_days: None,
            ordering_cost: Some(None),
            holding_cost_annual: Some(None),
            preferred_supplier_id: None,
            default_location_id: None,
            asset_status: None,
            maintenance_notes: None,
            next_maintenance_date: None,
            last_unit_cost: Some(None),
            last_sale_price: Some(None),
            currency: Some(None),
            notes: None,
            status: None,
            uoms: Some(Vec::new()),
        })
        .unwrap();
    let clear_outbox = storage.get_outbox_entry(clear_cost.operation_id).unwrap().unwrap();
    assert!(clear_outbox.depends_on.contains(&upd_cost.operation_id));
    let clear_json: serde_json::Value = serde_json::from_str(&clear_outbox.payload_json).unwrap();
    assert_eq!(clear_json.get("lastUnitCost"), Some(&serde_json::Value::Null));
    assert_eq!(clear_json.get("currency"), Some(&serde_json::Value::Null));
    assert_eq!(clear_json.get("uoms"), Some(&serde_json::json!([])));

    // 5. Hierarchical locations offline + cycle rejection + clearing parent_id to null + reopen persistence!
    let wh = storage
        .enqueue_create_location(EnqueueCreateLocationInput {
            workspace_id: ids.ws_a,
            id: None,
            parent_id: None,
            name: "Almacén Central".to_string(),
            code: "ALM-CEN".to_string(),
            location_type: LocationType::Warehouse,
            location_role: Some(LocationRole::Reserve),
            qr_token: None,
            rfid_epc: None,
            map_x: None,
            map_y: None,
        })
        .unwrap();
    let p3 = storage
        .enqueue_create_location(EnqueueCreateLocationInput {
            workspace_id: ids.ws_a,
            id: None,
            parent_id: Some(wh.entity_id),
            name: "Pasillo 3".to_string(),
            code: "P03".to_string(),
            location_type: LocationType::Aisle,
            location_role: Some(LocationRole::PickFace),
            qr_token: None,
            rfid_epc: None,
            map_x: None,
            map_y: None,
        })
        .unwrap();
    let e6 = storage
        .enqueue_create_location(EnqueueCreateLocationInput {
            workspace_id: ids.ws_a,
            id: None,
            parent_id: Some(p3.entity_id),
            name: "Estante 6".to_string(),
            code: "P03-E06".to_string(),
            location_type: LocationType::Rack,
            location_role: Some(LocationRole::PickFace),
            qr_token: None,
            rfid_epc: None,
            map_x: None,
            map_y: None,
        })
        .unwrap();
    let p3_outbox = storage.get_outbox_entry(p3.operation_id).unwrap().unwrap();
    assert!(p3_outbox.depends_on.contains(&wh.operation_id));

    // Self-parent and 3-node cycle rejected.
    assert!(matches!(
        storage.enqueue_update_location(EnqueueUpdateLocationInput {
            workspace_id: ids.ws_a,
            location_id: wh.entity_id,
            expected_version: 1,
            parent_id: Some(Some(wh.entity_id)),
            name: None,
            code: None,
            location_type: None,
            location_role: None,
            rfid_epc: None,
            status: None,
        }),
        Err(StorageError::InvalidInput { .. })
    ));
    let cyc = storage.enqueue_update_location(EnqueueUpdateLocationInput {
        workspace_id: ids.ws_a,
        location_id: wh.entity_id,
        expected_version: 1,
        parent_id: Some(Some(e6.entity_id)),
        name: None,
        code: None,
        location_type: None,
        location_role: None,
        rfid_epc: None,
        status: None,
    });
    assert!(matches!(cyc, Err(StorageError::InvalidInput { .. })));

    // Clear parent_id back to root -> emits explicit "parentId": null.
    let unparent = storage
        .enqueue_update_location(EnqueueUpdateLocationInput {
            workspace_id: ids.ws_a,
            location_id: p3.entity_id,
            expected_version: 1,
            parent_id: Some(None),
            name: None,
            code: None,
            location_type: None,
            location_role: None,
            rfid_epc: None,
            status: None,
        })
        .unwrap();
    let unparent_outbox = storage.get_outbox_entry(unparent.operation_id).unwrap().unwrap();
    let unparent_json: serde_json::Value =
        serde_json::from_str(&unparent_outbox.payload_json).unwrap();
    assert_eq!(unparent_json.get("parentId"), Some(&serde_json::Value::Null));

    // Drop and reopen SQLite from disk to verify real persistence.
    drop(storage);
    let reopened = Storage::open(&temp.path).unwrap();
    let reopened_gloves = reopened
        .query_catalog_items(ids.ws_a)
        .unwrap()
        .into_iter()
        .find(|i| i.id == ids.item_gloves)
        .unwrap();
    assert_eq!(reopened_gloves.category, "EPP Renombrado");
    assert_eq!(reopened_gloves.last_unit_cost, None);
    assert_eq!(reopened_gloves.currency, None);
    let reopened_uoms = reopened.query_catalog_item_uoms(ids.ws_a).unwrap();
    assert!(
        reopened_uoms
            .get(&ids.item_gloves)
            .is_none_or(Vec::is_empty),
        "explicit uoms: [] must clear local UOMs"
    );
    assert!(reopened.query_workspace_default_currency(ids.ws_a).unwrap().is_some());
    let reopened_p3 = reopened
        .query_catalog_locations(ids.ws_a)
        .unwrap()
        .into_iter()
        .find(|l| l.id == p3.entity_id)
        .unwrap();
    assert_eq!(reopened_p3.parent_id, None);
}

#[test]
fn t15_t16_restock_draft_edit_clear_cancel_and_page_size_persistence() {
    let temp = TempDb::new("t15-t16-restock-cancel-pagesize");
    let ids = build_fixture_ids();
    let mut storage = Storage::open(&temp.path).unwrap();
    seed_workspace_a(&mut storage, &ids);

    // Create supplier + draft order with supplier and notes.
    let sup = storage
        .enqueue_create_supplier(EnqueueCreateSupplierInput {
            workspace_id: ids.ws_a,
            id: None,
            name: "Proveedor Fase 5".to_string(),
            phone_code: Some("+34".to_string()),
            phone: Some("600111222".to_string()),
            email: None,
            avg_lead_time_days: Some(3),
            notes: None,
        })
        .unwrap();
    let draft = storage
        .enqueue_upsert_restock_order(EnqueueUpsertRestockOrderInput {
            workspace_id: ids.ws_a,
            order_id: None,
            supplier_id: Some(Some(sup.entity_id)),
            blind_receiving: Some(true),
            notes: Some(Some("Nota inicial".to_string())),
            status: Some(RestockOrderStatus::Draft),
            expected_version: None,
            items: Some(vec![EnqueueRestockOrderItemInput {
                id: None,
                item_id: ids.item_gloves,
                requested_qty: 6,
                destination_location_id: Some(ids.loc_a1),
                unit_cost: Some("3.00".to_string()),
                currency: Some("EUR".to_string()),
                batch_code: None,
                expires_at: None,
            }]),
        })
        .unwrap();
    let order_id = draft.entity_id;

    // Edit draft: change qty, toggle blind_receiving off, and explicitly clear supplier_id + notes.
    let edited = storage
        .enqueue_upsert_restock_order(EnqueueUpsertRestockOrderInput {
            workspace_id: ids.ws_a,
            order_id: Some(order_id),
            supplier_id: Some(None),
            blind_receiving: Some(false),
            notes: Some(None),
            status: Some(RestockOrderStatus::Draft),
            expected_version: Some(1),
            items: Some(vec![EnqueueRestockOrderItemInput {
                id: None,
                item_id: ids.item_gloves,
                requested_qty: 12,
                destination_location_id: Some(ids.loc_a1),
                unit_cost: Some("3.00".to_string()),
                currency: Some("EUR".to_string()),
                batch_code: None,
                expires_at: None,
            }]),
        })
        .unwrap();
    let edit_entry = storage.get_outbox_entry(edited.operation_id).unwrap().unwrap();
    let edit_json: serde_json::Value = serde_json::from_str(&edit_entry.payload_json).unwrap();
    assert_eq!(edit_json.get("supplierId"), Some(&serde_json::Value::Null));
    assert_eq!(edit_json.get("notes"), Some(&serde_json::Value::Null));

    let folded = storage
        .query_restock_orders(ids.ws_a)
        .unwrap()
        .into_iter()
        .find(|o| o.order.id == order_id)
        .unwrap();
    assert_eq!(folded.order.supplier_id, None);
    assert_eq!(folded.order.notes, None);
    assert!(!folded.order.blind_receiving);
    assert_eq!(folded.order.version, 2);
    assert_eq!(folded.items[0].requested_qty, 12);

    // Cancel Draft succeeds.
    storage
        .enqueue_upsert_restock_order(EnqueueUpsertRestockOrderInput {
            workspace_id: ids.ws_a,
            order_id: Some(order_id),
            supplier_id: None,
            blind_receiving: None,
            notes: None,
            status: Some(RestockOrderStatus::Cancelled),
            expected_version: Some(2),
            items: None,
        })
        .unwrap();
    let cancelled_draft = storage
        .query_restock_orders(ids.ws_a)
        .unwrap()
        .into_iter()
        .find(|o| o.order.id == order_id)
        .unwrap();
    assert_eq!(cancelled_draft.order.status, RestockOrderStatus::Cancelled);

    // Create + Send a second order, reject cancel with patch fields, accept cancel with omitted fields.
    let draft2 = storage
        .enqueue_upsert_restock_order(EnqueueUpsertRestockOrderInput {
            workspace_id: ids.ws_a,
            order_id: None,
            supplier_id: Some(Some(sup.entity_id)),
            blind_receiving: Some(true),
            notes: None,
            status: Some(RestockOrderStatus::Draft),
            expected_version: None,
            items: Some(vec![EnqueueRestockOrderItemInput {
                id: None,
                item_id: ids.item_gloves,
                requested_qty: 4,
                destination_location_id: Some(ids.loc_a1),
                unit_cost: None,
                currency: None,
                batch_code: None,
                expires_at: None,
            }]),
        })
        .unwrap();
    let sent_id = draft2.entity_id;
    storage
        .enqueue_send_restock_order(EnqueueSendRestockOrderInput {
            workspace_id: ids.ws_a,
            order_id: sent_id,
            expected_version: Some(1),
        })
        .unwrap();

    let bad_cancel = storage.enqueue_upsert_restock_order(EnqueueUpsertRestockOrderInput {
        workspace_id: ids.ws_a,
        order_id: Some(sent_id),
        supplier_id: None,
        blind_receiving: None,
        notes: Some(Some("no permitido".to_string())),
        status: Some(RestockOrderStatus::Cancelled),
        expected_version: Some(2),
        items: None,
    });
    assert!(bad_cancel.is_err(), "Sent order cancel with patch fields must be rejected");

    storage
        .enqueue_upsert_restock_order(EnqueueUpsertRestockOrderInput {
            workspace_id: ids.ws_a,
            order_id: Some(sent_id),
            supplier_id: None,
            blind_receiving: None,
            notes: None,
            status: Some(RestockOrderStatus::Cancelled),
            expected_version: Some(2),
            items: None,
        })
        .unwrap();
    let cancelled_sent = storage
        .query_restock_orders(ids.ws_a)
        .unwrap()
        .into_iter()
        .find(|o| o.order.id == sent_id)
        .unwrap();
    assert_eq!(cancelled_sent.order.status, RestockOrderStatus::Cancelled);

    // Reject cancelling a Received order.
    let draft3 = storage
        .enqueue_upsert_restock_order(EnqueueUpsertRestockOrderInput {
            workspace_id: ids.ws_a,
            order_id: None,
            supplier_id: None,
            blind_receiving: Some(false),
            notes: None,
            status: Some(RestockOrderStatus::Draft),
            expected_version: None,
            items: Some(vec![EnqueueRestockOrderItemInput {
                id: None,
                item_id: ids.item_gloves,
                requested_qty: 2,
                destination_location_id: Some(ids.loc_a1),
                unit_cost: None,
                currency: None,
                batch_code: None,
                expires_at: None,
            }]),
        })
        .unwrap();
    let recv_id = draft3.entity_id;
    storage
        .enqueue_send_restock_order(EnqueueSendRestockOrderInput {
            workspace_id: ids.ws_a,
            order_id: recv_id,
            expected_version: Some(1),
        })
        .unwrap();
    let recv_order = storage
        .query_restock_orders(ids.ws_a)
        .unwrap()
        .into_iter()
        .find(|o| o.order.id == recv_id)
        .unwrap();
    storage
        .enqueue_receive_restock_order(EnqueueReceiveRestockOrderInput {
            workspace_id: ids.ws_a,
            order_id: recv_id,
            expected_version: Some(recv_order.order.version),
            lines: vec![EnqueueReceiveRestockLineInput {
                order_item_id: Some(recv_order.items[0].id),
                item_id: Some(ids.item_gloves),
                destination_location_id: Some(ids.loc_a1),
                counted_qty: 2,
                batch_code: None,
                expires_at: None,
                unit_cost: None,
                currency: None,
                capture_method: None,
            }],
        })
        .unwrap();
    let bad_recv_cancel = storage.enqueue_upsert_restock_order(EnqueueUpsertRestockOrderInput {
        workspace_id: ids.ws_a,
        order_id: Some(recv_id),
        supplier_id: None,
        blind_receiving: None,
        notes: None,
        status: Some(RestockOrderStatus::Cancelled),
        expected_version: Some(3),
        items: None,
    });
    assert!(bad_recv_cancel.is_err(), "Received order cannot be cancelled");

    // Persist META_TABLE_PAGE_SIZE across SQLite reopen.
    storage.set_local_meta(META_TABLE_PAGE_SIZE, "50").unwrap();
    drop(storage);
    let reopened = Storage::open(&temp.path).unwrap();
    assert_eq!(
        reopened.get_local_meta(META_TABLE_PAGE_SIZE).unwrap().as_deref(),
        Some("50")
    );

    // UTF-8 notes > 2000 bytes (even < 2000 chars) are rejected to match Go MaxNotesBytes.
    let mut storage = reopened;
    let utf8_notes = "é".repeat(1001); // 1001 chars, 2002 UTF-8 bytes
    assert!(
        storage
            .enqueue_upsert_restock_order(EnqueueUpsertRestockOrderInput {
                workspace_id: ids.ws_a,
                order_id: None,
                supplier_id: None,
                blind_receiving: Some(true),
                notes: Some(Some(utf8_notes)),
                status: Some(RestockOrderStatus::Draft),
                expected_version: None,
                items: Some(vec![EnqueueRestockOrderItemInput {
                    id: None,
                    item_id: ids.item_gloves,
                    requested_qty: 1,
                    destination_location_id: Some(ids.loc_a1),
                    unit_cost: None,
                    currency: None,
                    batch_code: None,
                    expires_at: None,
                }]),
            })
            .is_err(),
        "notes exceeding 2000 UTF-8 bytes must be rejected"
    );

    // Unpaired batch_code without expires_at is rejected.
    assert!(
        storage
            .enqueue_upsert_restock_order(EnqueueUpsertRestockOrderInput {
                workspace_id: ids.ws_a,
                order_id: None,
                supplier_id: None,
                blind_receiving: Some(true),
                notes: None,
                status: Some(RestockOrderStatus::Draft),
                expected_version: None,
                items: Some(vec![EnqueueRestockOrderItemInput {
                    id: None,
                    item_id: ids.item_gloves,
                    requested_qty: 1,
                    destination_location_id: Some(ids.loc_a1),
                    unit_cost: None,
                    currency: None,
                    batch_code: Some("LOT-ONLY".to_string()),
                    expires_at: None,
                }]),
            })
            .is_err(),
        "batch_code without expires_at must be rejected"
    );
}
