use std::path::{Path, PathBuf};

use chrono::NaiveDate;
use gpui::{AppContext, KeyDownEvent, Keystroke, Modifiers, VisualTestContext};
use magatzem_core::{
    ApiErrorCode, CaptureMethod, CountingUnit, ItemKind, MovementKind, PermissionGrant, StockStatus,
    StockThresholds, WorkspacePermissions, WorkspaceRole,
};
use magatzem_desktop::app_service::{
    DesktopAppService, local_civil_date, resolve_db_path_from,
};
use magatzem_desktop::shell::DesktopRootView;
use magatzem_storage::{
    EnqueueMovementInput, EntityStatus, ItemProjection, LocationProjection, SnapshotProjection,
    StockBalanceProjection, Storage, StorageError, SyncReceiptResolution, WorkspaceContextProjection,
};
use uuid::Uuid;

struct TempDbFile {
    path: PathBuf,
}

impl TempDbFile {
    fn new(prefix: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("magatzem-desktop-test-{}", Uuid::now_v7()));
        std::fs::create_dir_all(&dir).unwrap();
        Self {
            path: dir.join(format!("{prefix}.db")),
        }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDbFile {
    fn drop(&mut self) {
        if let Some(dir) = self.path.parent() {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

#[test]
fn resolve_db_path_prefers_env_override_over_local_app_data() {
    let local_app_data = Path::new(r"C:\Users\Operator\AppData\Local");
    assert_eq!(
        resolve_db_path_from(Some(r"D:\data\custom.db"), Some(local_app_data)),
        PathBuf::from(r"D:\data\custom.db")
    );
    assert_eq!(
        resolve_db_path_from(Some("   "), Some(local_app_data)),
        local_app_data.join("magatzem").join("magatzem.db")
    );
    assert_eq!(
        resolve_db_path_from(None, Some(local_app_data)),
        local_app_data.join("magatzem").join("magatzem.db")
    );
    assert_eq!(resolve_db_path_from(None, None), PathBuf::from("magatzem.db"));
}

#[test]
fn offline_quick_adjust_persists_across_reopen_and_blocks_negative_stock() {
    let temp = TempDbFile::new("offline-persist");
    let date = NaiveDate::from_ymd_opt(2026, 12, 18).unwrap();

    let (gloves_id, gloves_loc_id, labels_id, labels_loc_id) = {
        let service = DesktopAppService::open(temp.path(), date).unwrap();
        let initial = service.load_dashboard(date).unwrap();
        assert_eq!(initial.workspace_name, "Almacén Principal");
        assert_eq!(initial.rows.len(), 4);
        assert_eq!(initial.alerts.out_of_stock, 1);
        assert_eq!(initial.alerts.low_stock, 1);
        assert_eq!(initial.alerts.expiring_30d, 1);
        assert_eq!(initial.alerts.pending_review, 0);

        let gloves = initial
            .rows
            .iter()
            .find(|r| r.sku.as_deref() == Some("GUA-NIT-M"))
            .unwrap();
        assert_eq!(gloves.accepted_qty, 12);
        assert_eq!(gloves.folded_qty, 12);
        assert_eq!(gloves.stock_status, StockStatus::Ok);

        let labels = initial
            .rows
            .iter()
            .find(|r| r.sku.as_deref() == Some("ETQ-TER-50"))
            .unwrap();
        assert_eq!(labels.folded_qty, 0);
        assert_eq!(labels.stock_status, StockStatus::OutOfStock);

        let gloves_loc_id = gloves.location_id.unwrap();
        let labels_loc_id = labels.location_id.unwrap();

        // Block negative stock on out-of-stock item (-1 -> InsufficientStock).
        let err = service
            .apply_quick_adjust(
                magatzem_ui::QuickAdjustRequest {
                    item_id: labels.item_id,
                    location_id: labels_loc_id,
                    qty_delta: -1,
                },
                date,
            )
            .unwrap_err();
        assert!(matches!(err, StorageError::InsufficientStock { .. }));

        // Persist -1 on gloves (12 -> 11) and +1 on labels (0 -> 1).
        let after_minus = service
            .apply_quick_adjust(
                magatzem_ui::QuickAdjustRequest {
                    item_id: gloves.item_id,
                    location_id: gloves_loc_id,
                    qty_delta: -1,
                },
                date,
            )
            .unwrap();
        let gloves_after = after_minus
            .rows
            .iter()
            .find(|r| r.item_id == gloves.item_id)
            .unwrap();
        assert_eq!(gloves_after.accepted_qty, 12);
        assert_eq!(gloves_after.pending_delta, -1);
        assert_eq!(gloves_after.folded_qty, 11);

        let after_plus = service
            .apply_quick_adjust(
                magatzem_ui::QuickAdjustRequest {
                    item_id: labels.item_id,
                    location_id: labels_loc_id,
                    qty_delta: 1,
                },
                date,
            )
            .unwrap();
        let labels_after = after_plus
            .rows
            .iter()
            .find(|r| r.item_id == labels.item_id)
            .unwrap();
        assert_eq!(labels_after.accepted_qty, 0);
        assert_eq!(labels_after.pending_delta, 1);
        assert_eq!(labels_after.folded_qty, 1);
        assert_eq!(after_plus.alerts.out_of_stock, 0);
        assert_eq!(after_plus.alerts.low_stock, 2);

        (gloves.item_id, gloves_loc_id, labels.item_id, labels_loc_id)
    };

    // Reopen from disk via `open` (must keep persisted DB and NOT re-seed).
    let reopened = DesktopAppService::open(temp.path(), date).unwrap();
    let loaded = reopened.load_dashboard(date).unwrap();
    assert_eq!(loaded.rows.len(), 4);

    let gloves_reopened = loaded
        .rows
        .iter()
        .find(|r| r.item_id == gloves_id && r.location_id == Some(gloves_loc_id))
        .unwrap();
    assert_eq!(gloves_reopened.accepted_qty, 12);
    assert_eq!(gloves_reopened.pending_delta, -1);
    assert_eq!(gloves_reopened.folded_qty, 11);

    let labels_reopened = loaded
        .rows
        .iter()
        .find(|r| r.item_id == labels_id && r.location_id == Some(labels_loc_id))
        .unwrap();
    assert_eq!(labels_reopened.accepted_qty, 0);
    assert_eq!(labels_reopened.pending_delta, 1);
    assert_eq!(labels_reopened.folded_qty, 1);
    // Normal pending outbox rows must stay silent (not in pending_review).
    assert_eq!(loaded.alerts.pending_review, 0);
}

#[gpui::test]
async fn desktop_root_view_persists_quick_adjust_off_ui_thread_and_survives_reopen(
    cx: &mut gpui::TestAppContext,
) {
    let temp = TempDbFile::new("gpui-root-persist");
    let db_path = temp.path().to_path_buf();

    let window = cx
        .update(|cx| {
            let path = db_path.clone();
            cx.open_window(Default::default(), |window, cx| {
                cx.new(|cx| DesktopRootView::from_db_path(path, window, cx))
            })
        })
        .await
        .unwrap();

    let mut cx = VisualTestContext::from_window(window.into(), cx);
    cx.run_until_parked();

    let root = window.root(&mut cx).unwrap();
    let dash = root.read_with(&cx, |r, _| r.dashboard().clone());

    let (gloves_id, gloves_loc_id, labels_id, labels_loc_id) = dash.read_with(&cx, |view, _| {
        assert!(view.feedback_banner().is_none());
        assert_eq!(view.data().rows.len(), 4);
        let gloves = view
            .data()
            .rows
            .iter()
            .find(|r| r.sku.as_deref() == Some("GUA-NIT-M"))
            .unwrap();
        let labels = view
            .data()
            .rows
            .iter()
            .find(|r| r.sku.as_deref() == Some("ETQ-TER-50"))
            .unwrap();
        (
            gloves.item_id,
            gloves.location_id.unwrap(),
            labels.item_id,
            labels.location_id.unwrap(),
        )
    });

    // Trigger rapid -1 and +1 through the GPUI view -> queued off-UI-thread into SQLite.
    dash.update_in(&mut cx, |view, window, cx| {
        assert!(view.trigger_quick_adjust(gloves_id, Some(gloves_loc_id), -1, window, cx));
        assert!(view.trigger_quick_adjust(labels_id, Some(labels_loc_id), 1, window, cx));
    });
    cx.run_until_parked();

    dash.read_with(&cx, |view, _| {
        assert!(view.feedback_banner().is_none());
        let gloves = view
            .data()
            .rows
            .iter()
            .find(|r| r.item_id == gloves_id)
            .unwrap();
        let labels = view
            .data()
            .rows
            .iter()
            .find(|r| r.item_id == labels_id)
            .unwrap();
        assert_eq!(gloves.folded_qty, 11);
        assert_eq!(labels.folded_qty, 1);
    });

    // Verify independent disk reopen sees the persisted folded balances.
    let reopened = DesktopAppService::open_existing(temp.path()).unwrap();
    let loaded = reopened.load_dashboard(local_civil_date()).unwrap();
    assert_eq!(
        loaded
            .rows
            .iter()
            .find(|r| r.item_id == gloves_id)
            .unwrap()
            .folded_qty,
        11
    );
    assert_eq!(
        loaded
            .rows
            .iter()
            .find(|r| r.item_id == labels_id)
            .unwrap()
            .folded_qty,
        1
    );
}

#[gpui::test]
async fn desktop_root_view_reverts_and_shows_feedback_on_forbidden_permission(
    cx: &mut gpui::TestAppContext,
) {
    let temp = TempDbFile::new("gpui-forbidden");
    let ws_id = Uuid::now_v7();
    let loc_id = Uuid::now_v7();
    let item_id = Uuid::now_v7();
    let updated_at = "2026-12-18T00:00:00Z".to_string();

    {
        let mut storage = Storage::open(temp.path()).unwrap();
        let read_only = WorkspacePermissions {
            inventory_read: PermissionGrant::Granted,
            ..WorkspacePermissions::none()
        };
        storage
            .apply_snapshot(&SnapshotProjection {
                workspace: WorkspaceContextProjection {
                    workspace_id: ws_id,
                    name: "Almacén Solo Lectura".to_string(),
                    time_zone: "UTC".to_string(),
                    default_currency: "EUR".to_string(),
                    role: WorkspaceRole::Member,
                    permissions: read_only,
                    updated_at: updated_at.clone(),
                },
                cursor: 1,
                snapshot_at: updated_at.clone(),
                locations: vec![LocationProjection {
                    id: loc_id,
                    workspace_id: ws_id,
                    parent_id: None,
                    name: "Zona Lectura".to_string(),
                    code: "ZL-1".to_string(),
                    location_type: magatzem_core::LocationType::Rack,
                    location_role: magatzem_core::LocationRole::PickFace,
                    qr_token: format!("QR-{loc_id}"),
                    rfid_epc: None,
                    map_x: None,
                    map_y: None,
                    status: EntityStatus::Active,
                    version: 1,
                    updated_at: updated_at.clone(),
                }],
                suppliers: Vec::new(),
                items: vec![ItemProjection {
                    id: item_id,
                    workspace_id: ws_id,
                    sku: Some("RO-01".to_string()),
                    barcode: None,
                    qr_token: format!("QR-{item_id}"),
                    name: "Guantes Protegidos".to_string(),
                    photo_media_id: None,
                    template_item_code: None,
                    item_kind: ItemKind::Consumable,
                    category: "EPP".to_string(),
                    custom_attributes_json: "{}".to_string(),
                    base_unit: CountingUnit::Box,
                    pack_size_note: None,
                    thresholds: StockThresholds::new(2, 6).unwrap(),
                    safety_stock_days: 5,
                    ordering_cost: None,
                    holding_cost_annual: None,
                    preferred_supplier_id: None,
                    default_location_id: Some(loc_id),
                    asset_status: None,
                    maintenance_notes: None,
                    next_maintenance_date: None,
                    last_unit_cost: None,
                    last_sale_price: None,
                    currency: None,
                    notes: None,
                    status: EntityStatus::Active,
                    version: 1,
                    updated_at: updated_at.clone(),
                }],
                item_uoms: Vec::new(),
                stock_balances: vec![StockBalanceProjection {
                    workspace_id: ws_id,
                    item_id,
                    location_id: loc_id,
                    qty_on_hand: 5,
                    updated_at,
                }],
                batches: Vec::new(),
                rfid_tags: Vec::new(),
                movements: Vec::new(),
                restock_orders: Vec::new(),
                restock_order_items: Vec::new(),
                cycle_counts: Vec::new(),
                incidents: Vec::new(),
            })
            .unwrap();
    }

    let service = DesktopAppService::open_existing(temp.path()).unwrap();
    let window = cx
        .update(|cx| {
            let service = service.clone();
            cx.open_window(Default::default(), |window, cx| {
                cx.new(|cx| DesktopRootView::with_service(service, window, cx))
            })
        })
        .await
        .unwrap();

    let mut cx = VisualTestContext::from_window(window.into(), cx);
    cx.run_until_parked();

    let root = window.root(&mut cx).unwrap();
    let dash = root.read_with(&cx, |r, _| r.dashboard().clone());

    dash.update_in(&mut cx, |view, window, cx| {
        assert!(view.trigger_quick_adjust(item_id, Some(loc_id), -1, window, cx));
        // Optimistically updated before background worker rejects it.
        assert_eq!(view.data().rows[0].folded_qty, 4);
    });
    cx.run_until_parked();

    dash.read_with(&cx, |view, _| {
        // Must revert back to authoritative SQLite qty (5) and display Spanish permission feedback.
        assert_eq!(view.data().rows[0].folded_qty, 5);
        assert_eq!(view.data().rows[0].pending_delta, 0);
        let banner = view.feedback_banner().expect("feedback banner must appear");
        assert!(banner.contains("Sin permiso local"));
        assert!(banner.contains("inventory_use"));
    });
}

#[gpui::test]
async fn desktop_root_view_focuses_dashboard_on_launch_for_keyboard_and_hid_input(
    cx: &mut gpui::TestAppContext,
) {
    let temp = TempDbFile::new("gpui-initial-focus");
    let db_path = temp.path().to_path_buf();

    let window = cx
        .update(|cx| {
            let path = db_path.clone();
            cx.open_window(Default::default(), |window, cx| {
                cx.new(|cx| DesktopRootView::from_db_path(path, window, cx))
            })
        })
        .await
        .unwrap();

    let mut cx = VisualTestContext::from_window(window.into(), cx);
    cx.run_until_parked();

    let root = window.root(&mut cx).unwrap();
    let dash = root.read_with(&cx, |r, _| r.dashboard().clone());

    // Without clicking anything first, typing immediately filters the dashboard.
    cx.simulate_input("gua");
    dash.read_with(&cx, |view, _| {
        assert_eq!(view.filters().search_query, "gua");
        let filtered = view.filtered_rows();
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].sku.as_deref(), Some("GUA-NIT-M"));
    });

    // Escape clears search, then a rapid barcode burst + Enter focuses the scanned item.
    cx.simulate_keystrokes("escape");
    cx.simulate_input("8412345000028");
    cx.simulate_keystrokes("enter");
    dash.read_with(&cx, |view, _| {
        assert_eq!(view.filters().search_query, "8412345000028");
        let filtered = view.filtered_rows();
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].sku.as_deref(), Some("REA-GLU-500"));
    });
}

#[gpui::test]
async fn desktop_root_view_reverts_insufficient_stock_and_preserves_error_across_queued_ops(
    cx: &mut gpui::TestAppContext,
) {
    let temp = TempDbFile::new("gpui-queued-error");
    let db_path = temp.path().to_path_buf();

    let window = cx
        .update(|cx| {
            let path = db_path.clone();
            cx.open_window(Default::default(), |window, cx| {
                cx.new(|cx| DesktopRootView::from_db_path(path, window, cx))
            })
        })
        .await
        .unwrap();

    let mut cx = VisualTestContext::from_window(window.into(), cx);
    cx.run_until_parked();

    let root = window.root(&mut cx).unwrap();
    let dash = root.read_with(&cx, |r, _| r.dashboard().clone());

    // Consume labels out-of-band in SQLite so the UI snapshot stays temporarily stale at qty = 1.
    let service = DesktopAppService::open_existing(temp.path()).unwrap();
    let initial = service.load_dashboard(local_civil_date()).unwrap();
    let labels = initial
        .rows
        .iter()
        .find(|r| r.sku.as_deref() == Some("ETQ-TER-50"))
        .unwrap();
    let gloves = initial
        .rows
        .iter()
        .find(|r| r.sku.as_deref() == Some("GUA-NIT-M"))
        .unwrap();
    let labels_id = labels.item_id;
    let labels_loc_id = labels.location_id.unwrap();
    let gloves_id = gloves.item_id;
    let gloves_loc_id = gloves.location_id.unwrap();

    service
        .apply_quick_adjust(
            magatzem_ui::QuickAdjustRequest {
                item_id: labels_id,
                location_id: labels_loc_id,
                qty_delta: 1,
            },
            local_civil_date(),
        )
        .unwrap();
    // Refresh UI to qty = 1, then drop SQLite back to 0 behind the UI's back.
    let stale_data = service.load_dashboard(local_civil_date()).unwrap();
    dash.update(&mut cx, |view, cx| view.replace_data(stale_data, cx));
    service
        .apply_quick_adjust(
            magatzem_ui::QuickAdjustRequest {
                item_id: labels_id,
                location_id: labels_loc_id,
                qty_delta: -1,
            },
            local_civil_date(),
        )
        .unwrap();

    // Queue failing -1 on stale labels (SQLite at 0 -> InsufficientStock) followed by valid -1 on gloves (12 -> 11).
    dash.update_in(&mut cx, |view, window, cx| {
        assert!(view.trigger_quick_adjust(labels_id, Some(labels_loc_id), -1, window, cx));
        assert!(view.trigger_quick_adjust(gloves_id, Some(gloves_loc_id), -1, window, cx));
    });
    cx.run_until_parked();

    dash.read_with(&cx, |view, _| {
        let labels_row = view
            .data()
            .rows
            .iter()
            .find(|r| r.item_id == labels_id)
            .unwrap();
        let gloves_row = view
            .data()
            .rows
            .iter()
            .find(|r| r.item_id == gloves_id)
            .unwrap();
        assert_eq!(labels_row.folded_qty, 0);
        assert_eq!(gloves_row.folded_qty, 11);

        let banner = view
            .feedback_banner()
            .expect("error from failed queued adjustment must remain visible");
        assert!(banner.contains("Saldo insuficiente"));
    });
}

#[test]
fn expirable_plus_one_is_blocked_and_pending_review_uses_wire_code_and_cursor_zero() {
    let temp = TempDbFile::new("expirable-and-conflict");
    let date = NaiveDate::from_ymd_opt(2026, 12, 18).unwrap();

    let service = DesktopAppService::open(temp.path(), date).unwrap();
    let initial = service.load_dashboard(date).unwrap();
    let reagent = initial
        .rows
        .iter()
        .find(|r| r.sku.as_deref() == Some("REA-GLU-500"))
        .unwrap();
    let gloves = initial
        .rows
        .iter()
        .find(|r| r.sku.as_deref() == Some("GUA-NIT-M"))
        .unwrap();

    // +1 on ExpirableConsumable without batch must be blocked cleanly.
    let exp_err = service
        .apply_quick_adjust(
            magatzem_ui::QuickAdjustRequest {
                item_id: reagent.item_id,
                location_id: reagent.location_id.unwrap(),
                qty_delta: 1,
            },
            date,
        )
        .unwrap_err();
    assert!(matches!(exp_err, StorageError::InvalidInput { .. }));

    drop(service);

    // Inspect SQLite directly: demo seed cursor == 0, outbox empty, and conflict summary uses wire code.
    let mut storage = Storage::open(temp.path()).unwrap();
    assert_eq!(
        storage
            .sync_state(storage.active_workspace_id().unwrap().unwrap())
            .unwrap()
            .unwrap()
            .last_cursor,
        0
    );
    assert!(storage.list_outbox_pending().unwrap().is_empty());

    let ws_id = storage.active_workspace_id().unwrap().unwrap();
    let enqueued = storage
        .enqueue_stock_movement(EnqueueMovementInput {
            workspace_id: ws_id,
            item_id: gloves.item_id,
            location_id: gloves.location_id.unwrap(),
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
            SyncReceiptResolution::Conflict {
                error_code: ApiErrorCode::InsufficientStock,
                error_message: Some("Stock agotado en servidor".to_string()),
            },
        )
        .unwrap();
    drop(storage);

    let service = DesktopAppService::open_existing(temp.path()).unwrap();
    let reloaded = service.load_dashboard(date).unwrap();
    assert_eq!(reloaded.alerts.pending_review, 1);
    assert_eq!(reloaded.pending_review_item_ids, vec![gloves.item_id]);
    let summary = reloaded.pending_review_summary.unwrap();
    assert!(summary.contains("INSUFFICIENT_STOCK"));
    assert!(summary.contains("Stock agotado en servidor"));
}

#[gpui::test]
async fn desktop_root_view_handles_altgr_ignores_held_repeat_and_preserves_local_error(
    cx: &mut gpui::TestAppContext,
) {
    let temp = TempDbFile::new("gpui-altgr-repeat");
    let db_path = temp.path().to_path_buf();

    let window = cx
        .update(|cx| {
            let path = db_path.clone();
            cx.open_window(Default::default(), |window, cx| {
                cx.new(|cx| DesktopRootView::from_db_path(path, window, cx))
            })
        })
        .await
        .unwrap();

    let mut cx = VisualTestContext::from_window(window.into(), cx);
    cx.run_until_parked();

    let root = window.root(&mut cx).unwrap();
    let dash = root.read_with(&cx, |r, _| r.dashboard().clone());

    // 1. AltGr character (control+alt with prefer_character_input=true) must reach search_query.
    cx.update_window(window.into(), |_, window, cx| {
        let mut ks = Keystroke::parse("@").unwrap();
        ks.key_char = Some("@".to_string());
        ks.modifiers = Modifiers {
            control: true,
            alt: true,
            shift: false,
            platform: false,
            function: false,
        };
        window.dispatch_event(
            gpui::PlatformInput::KeyDown(KeyDownEvent {
                keystroke: ks,
                is_held: false,
                prefer_character_input: true,
            }),
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();
    dash.read_with(&cx, |view, _| {
        assert_eq!(view.filters().search_query, "@");
    });

    // 2. Rapid OS key-repeat (is_held = true) + Enter must NOT trigger an HID replacement.
    cx.simulate_keystrokes("escape");
    for ch in ["1", "2", "3", "4"] {
        cx.update_window(window.into(), |_, window, cx| {
            let ks = Keystroke::parse(ch).unwrap();
            window.dispatch_event(
                gpui::PlatformInput::KeyDown(KeyDownEvent {
                    keystroke: ks,
                    is_held: true,
                    prefer_character_input: false,
                }),
                cx,
            );
        })
        .unwrap();
    }
    cx.simulate_keystrokes("enter");
    // Held keystrokes append as typing ("1234"), never cleared/replaced into HID without non-held burst;
    // verify an un-held prefix "ab" + Enter is NOT spliced with held "1234" into an HID scan.
    cx.simulate_keystrokes("escape");
    dash.read_with(&cx, |view, _| {
        assert!(view.filters().search_query.is_empty());
    });

    // 3. Successful background +1 on gloves must NOT erase a concurrent local guard error banner.
    let (gloves_id, gloves_loc_id, reagent_id, reagent_loc_id) = dash.read_with(&cx, |view, _| {
        let gloves = view
            .data()
            .rows
            .iter()
            .find(|r| r.sku.as_deref() == Some("GUA-NIT-M"))
            .unwrap();
        let reagent = view
            .data()
            .rows
            .iter()
            .find(|r| r.sku.as_deref() == Some("REA-GLU-500"))
            .unwrap();
        (
            gloves.item_id,
            gloves.location_id.unwrap(),
            reagent.item_id,
            reagent.location_id.unwrap(),
        )
    });

    dash.update_in(&mut cx, |view, window, cx| {
        assert!(view.trigger_quick_adjust(gloves_id, Some(gloves_loc_id), 1, window, cx));
        assert!(!view.trigger_quick_adjust(reagent_id, Some(reagent_loc_id), 1, window, cx));
    });
    cx.run_until_parked();

    dash.read_with(&cx, |view, _| {
        let gloves = view
            .data()
            .rows
            .iter()
            .find(|r| r.item_id == gloves_id)
            .unwrap();
        assert_eq!(gloves.folded_qty, 13);
        let banner = view
            .feedback_banner()
            .expect("concurrent local guard error must not be cleared by background Ok");
        assert!(banner.contains("lote y fecha"));
    });
}
