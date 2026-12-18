use std::path::PathBuf;

use chrono::NaiveDate;
use magatzem_core::{
    ApiErrorCode, AssetStatus, BatchStatus, CaptureMethod, CountingUnit, ItemKind, LocationRole,
    LocationType, MovementKind, OutboxStatus, PermissionGrant, StockStatus, StockThresholds,
    WorkspacePermissions, WorkspaceRole,
};
use magatzem_storage::{
    BatchProjection, DashboardQuery, EnqueueMovementInput, EnqueueOutboxInput, EntityStatus,
    IncidentProjection, IncidentStatus, IncidentType, ItemProjection, LocationProjection,
    MediaPurpose, MediaUploadStatus, OfflineMediaInput, SnapshotProjection, StockBalanceProjection,
    Storage, StorageError, SyncReceiptResolution, WorkspaceContextProjection,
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
                preferred_supplier_id: None,
                default_location_id: Some(ids.loc_a1),
                asset_status: None,
                maintenance_notes: None,
                next_maintenance_date: None,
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
                preferred_supplier_id: None,
                default_location_id: Some(ids.loc_a2),
                asset_status: None,
                maintenance_notes: None,
                next_maintenance_date: None,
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
                preferred_supplier_id: None,
                default_location_id: Some(ids.loc_a1),
                asset_status: Some(AssetStatus::Operational),
                maintenance_notes: Some("Revision trimestral".to_string()),
                next_maintenance_date: Some(NaiveDate::from_ymd_opt(2027, 3, 1).unwrap()),
                notes: None,
                status: EntityStatus::Active,
                version: 1,
                updated_at: ts.clone(),
            },
        ],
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
            preferred_supplier_id: None,
            default_location_id: Some(ids.loc_b1),
            asset_status: None,
            maintenance_notes: None,
            next_maintenance_date: None,
            notes: None,
            status: EntityStatus::Active,
            version: 1,
            updated_at: ts.clone(),
        }],
        stock_balances: vec![StockBalanceProjection {
            workspace_id: ids.ws_b,
            item_id: ids.item_b,
            location_id: ids.loc_b1,
            qty_on_hand: 10,
            updated_at: ts,
        }],
        batches: Vec::new(),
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
                preferred_supplier_id: None,
                default_location_id: Some(loc_pick),
                asset_status: None,
                maintenance_notes: None,
                next_maintenance_date: None,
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
                preferred_supplier_id: None,
                default_location_id: None,
                asset_status: None,
                maintenance_notes: None,
                next_maintenance_date: None,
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
                preferred_supplier_id: None,
                default_location_id: None,
                asset_status: None,
                maintenance_notes: None,
                next_maintenance_date: None,
                notes: None,
                status: EntityStatus::Inactive,
                version: 1,
                updated_at: ts.clone(),
            },
        ],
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
    assert_eq!(storage.schema_version().unwrap(), 1);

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
                preferred_supplier_id: None,
                default_location_id: Some(loc_1),
                asset_status: None,
                maintenance_notes: None,
                next_maintenance_date: None,
                notes: None,
                status: EntityStatus::Active,
                version: 1,
                updated_at: ts.clone(),
            }],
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
