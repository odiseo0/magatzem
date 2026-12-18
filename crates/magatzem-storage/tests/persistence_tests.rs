use std::path::PathBuf;

use chrono::NaiveDate;
use magatzem_core::{
    ApiErrorCode, AssetStatus, BatchStatus, CaptureMethod, CountingUnit, ItemKind, LocationRole,
    LocationType, MAX_BASE_QTY, MovementKind, OutboxStatus, PermissionGrant, RfidTagStatus,
    RfidTagType, RfidTargetType, StockStatus, StockThresholds, UomUsageRole, WorkspacePermissions,
    WorkspaceRole,
};
use magatzem_storage::{
    BatchProjection, CycleCountAbcScope, CycleCountProjection, CycleCountStatus, DashboardQuery,
    EnqueueMovementInput, EnqueueOutboxInput, EntityStatus, IncidentProjection, IncidentStatus,
    IncidentType, ItemProjection, ItemUomProjection, LocationProjection, META_BOUND_WORKSPACE_ID,
    META_DEVICE_ID, META_LAST_SSE_EVENT_ID, MediaPurpose, MediaUploadStatus, MovementProjection,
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

        // -1 on gloves (4 -> 3) and +2 on alcohol (8 -> 10)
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
            .enqueue_stock_movement(EnqueueMovementInput {
                workspace_id: ids.ws_a,
                item_id: ids.item_alcohol,
                location_id: ids.loc_a2,
                movement_kind: MovementKind::PurchaseIn,
                capture_method: CaptureMethod::Qr,
                qty_delta: 2,
                batch_id: None,
                reason: None,
                depends_on: Vec::new(),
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
    assert_eq!(storage.schema_version().unwrap(), 2);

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
                    movement_kind: MovementKind::UsageOut,
                    capture_method: CaptureMethod::Manual,
                    qty_delta: -1,
                    batch_id: None,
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
