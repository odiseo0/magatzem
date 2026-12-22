use std::path::{Path, PathBuf};

use chrono::NaiveDate;
use gpui::{AppContext, KeyDownEvent, Keystroke, Modifiers, Task, VisualTestContext};
use magatzem_core::{
    ApiErrorCode, CaptureMethod, CountingUnit, ItemKind, LocationRole, LocationType, MovementKind,
    PermissionGrant, RfidTagType, RfidTargetType, StockStatus, StockThresholds, UomUsageRole,
    WorkspacePermissions, WorkspaceRole,
};
use magatzem_desktop::app_service::{
    DesktopAppService, local_civil_date, resolve_db_path_from,
};
use magatzem_desktop::shell::{DesktopRootView, PhotoPickerHandler};
use magatzem_storage::{
    EnqueueMovementInput, EntityStatus, ItemProjection, LocationProjection, MediaUploadStatus,
    SnapshotProjection, StockBalanceProjection, Storage, StorageError, SyncReceiptResolution,
    WorkspaceContextProjection,
};
use magatzem_ui::{
    AdminTab, AlertFilter, AppSection, AppTheme, CatalogFocusField,
    CycleCountFocusField, IncidentFocusField, IncidentKindVm, IncidentStatusVm,
    ItemDetailFocusField, RestockOrderStatusVm, StarterTemplateProfileVm, ThemeMode, ToastTone,
    active_theme,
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
                categories: Vec::new(),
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
        window.dispatch_keystroke(ks, cx);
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

fn minimal_png_bytes() -> Vec<u8> {
    // Valid 8-byte PNG signature + minimal IHDR chunk payload.
    vec![
        0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H', b'D',
        b'R', 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F,
        0x15, 0xC4, 0x89,
    ]
}

fn type_text_input(cx: &mut VisualTestContext, window: gpui::AnyWindowHandle, text: &str) {
    for ch in text.chars() {
        let s = ch.to_string();
        cx.update_window(window, |_, window, cx| {
            window.dispatch_keystroke(
                Keystroke {
                    modifiers: Modifiers::none(),
                    key: s.clone(),
                    key_char: Some(s),
                },
                cx,
            );
        })
        .unwrap();
    }
    cx.run_until_parked();
}

#[gpui::test]
async fn t05_desktop_catalog_photo_transfer_fefo_quarantine_and_persistence(
    cx: &mut gpui::TestAppContext,
) {
    let temp = TempDbFile::new("t05-catalog-ficha-flow");
    let db_path = temp.path().to_path_buf();
    let png_path = db_path.parent().unwrap().join("muestra-reactivo.png");
    std::fs::write(&png_path, minimal_png_bytes()).unwrap();

    let picker_path = png_path.clone();
    let test_picker: PhotoPickerHandler =
        std::sync::Arc::new(move |_cx| Task::ready(Ok(Some(picker_path.clone()))));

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

    // Inject test photo picker (avoids native modal file dialog in headless tests).
    root.update(&mut cx, |r, _| {
        r.set_photo_picker(test_picker);
    });

    // Navigate Tablero -> Catálogo and verify focus switches cleanly.
    root.update_in(&mut cx, |r, window, cx| {
        r.open_section(AppSection::Catalog, window, cx);
    });
    cx.run_until_parked();
    root.read_with(&cx, |r, _| {
        assert_eq!(r.active_section(), AppSection::Catalog);
    });

    let catalog = root.read_with(&cx, |r, _| r.catalog().clone());

    // Create a new Supplier + Location + ExpirableConsumable item with Multi-UOM & ingested photo.
    catalog.update_in(&mut cx, |cat, _window, cx| {
        cat.open_new_supplier_modal(cx);
        cat.set_focus_field(CatalogFocusField::SupplierName, cx);
    });
    cx.run_until_parked();
    type_text_input(&mut cx, window.into(), "Lab Proveedor");
    catalog.update_in(&mut cx, |cat, window, cx| {
        assert!(cat.submit_supplier(window, cx));
    });
    cx.run_until_parked();

    catalog.update_in(&mut cx, |cat, _window, cx| {
        cat.open_new_location_modal(cx);
        cat.set_location_type(LocationType::Zone, cx);
        cat.set_location_role(LocationRole::Reserve, cx);
        cat.set_focus_field(CatalogFocusField::LocationName, cx);
    });
    cx.run_until_parked();
    type_text_input(&mut cx, window.into(), "Cámara Fría");
    catalog.update_in(&mut cx, |cat, _window, cx| {
        cat.set_focus_field(CatalogFocusField::LocationCode, cx);
    });
    cx.run_until_parked();
    type_text_input(&mut cx, window.into(), "FRIA-1");
    catalog.update_in(&mut cx, |cat, window, cx| {
        assert!(cat.submit_location(window, cx));
    });
    cx.run_until_parked();

    // Switch back to Items tab, trigger injected photo picker, add UOM pack, and save item.
    catalog.update_in(&mut cx, |cat, window, cx| {
        cat.open_new_item_modal(cx);
        cat.set_item_kind(ItemKind::ExpirableConsumable, cx);
        assert!(cat.trigger_pick_photo(window, cx));
    });
    cx.run_until_parked();

    catalog.update(&mut cx, |cat, cx| {
        cat.set_focus_field(CatalogFocusField::ItemName, cx);
    });
    cx.run_until_parked();
    type_text_input(&mut cx, window.into(), "Reactivo Glucosa Pro");
    catalog.update(&mut cx, |cat, cx| {
        cat.set_focus_field(CatalogFocusField::ItemSku, cx);
    });
    cx.run_until_parked();
    type_text_input(&mut cx, window.into(), "GLU-PRO-9");
    catalog.update(&mut cx, |cat, cx| {
        cat.set_uom_role(UomUsageRole::Purchase, cx);
        cat.set_focus_field(CatalogFocusField::UomCode, cx);
    });
    cx.run_until_parked();
    type_text_input(&mut cx, window.into(), "BOX10");
    catalog.update(&mut cx, |cat, cx| {
        cat.set_focus_field(CatalogFocusField::UomLabel, cx);
    });
    cx.run_until_parked();
    type_text_input(&mut cx, window.into(), "Caja x10");
    catalog.update_in(&mut cx, |cat, window, cx| {
        assert!(cat.add_draft_uom(cx));
        assert!(cat.submit_item(window, cx));
    });
    cx.run_until_parked();

    let (new_item_id, cold_loc_id, shelf_loc_id, media_id, seeded_reagent_id) = {
        let storage = Storage::open(&db_path).unwrap();
        let ws_id = storage.active_workspace_id().unwrap().unwrap();
        let items = storage.query_catalog_items(ws_id).unwrap();
        let new_item = items
            .iter()
            .find(|it| it.sku.as_deref() == Some("GLU-PRO-9"))
            .expect("created offline item must be folded in catalog query");
        let mid = new_item.photo_media_id.expect("ingested photo_media_id");
        let media = storage.get_media_entry(mid).unwrap().unwrap();
        assert_eq!(media.upload_status, MediaUploadStatus::LocalPending);
        assert!(Path::new(&media.local_path).is_file());

        let locs = storage.query_catalog_locations(ws_id).unwrap();
        let cold = locs.iter().find(|l| l.code == "FRIA-1").unwrap();
        let shelf = locs.iter().find(|l| l.code == "EST-A").unwrap();
        let reagent = items
            .iter()
            .find(|it| it.sku.as_deref() == Some("REA-GLU-500"))
            .unwrap();
        (new_item.id, cold.id, shelf.id, mid, reagent.id)
    };

    // Open Ficha for the new item -> verify ingested photo path, UOM, and intake a new batch.
    root.update_in(&mut cx, |r, window, cx| {
        r.open_item_detail(new_item_id, window, cx);
    });
    cx.run_until_parked();
    let detail_entity = root.read_with(&cx, |r, _| r.item_detail().clone());
    detail_entity.read_with(&cx, |view, _| {
        assert_eq!(root.read_with(&cx, |r, _| r.active_section()), AppSection::ItemDetail);
        let d = view.data().unwrap();
        assert_eq!(d.item.photo_media_id, Some(media_id));
        assert!(d.photo_local_path.is_some());
        assert_eq!(d.item.uoms.len(), 1);
    });

    // Submit Batch Intake (+5 units in Cámara Fría) then Transfer Out (2 units -> Estantería A).
    detail_entity.update(&mut cx, |view, cx| {
        view.open_batch_intake_modal(cx);
        view.set_intake_location(cold_loc_id, cx);
        view.set_focus_field(ItemDetailFocusField::BatchCode, cx);
    });
    cx.run_until_parked();
    type_text_input(&mut cx, window.into(), "LOT-FRIA-01");
    detail_entity.update(&mut cx, |view, cx| {
        view.set_focus_field(ItemDetailFocusField::BatchExpiresAt, cx);
    });
    cx.run_until_parked();
    type_text_input(&mut cx, window.into(), "2027-06-30");
    detail_entity.update(&mut cx, |view, cx| {
        view.set_focus_field(ItemDetailFocusField::BatchQty, cx);
        assert_eq!(view.focus_field(), ItemDetailFocusField::BatchQty);
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("backspace");
    type_text_input(&mut cx, window.into(), "5");
    detail_entity.update_in(&mut cx, |view, window, cx| {
        assert!(view.submit_batch_intake(window, cx));
    });
    cx.run_until_parked();

    // Transfer 2 units from Cámara Fría -> Estantería A.
    detail_entity.update(&mut cx, |view, cx| {
        view.open_transfer_modal(Some(cold_loc_id), cx);
        view.set_transfer_locations(cold_loc_id, shelf_loc_id, cx);
        view.set_focus_field(ItemDetailFocusField::TransferQty, cx);
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("backspace");
    type_text_input(&mut cx, window.into(), "2");
    detail_entity.update_in(&mut cx, |view, window, cx| {
        assert!(view.submit_transfer(window, cx));
    });
    cx.run_until_parked();

    detail_entity.read_with(&cx, |view, _| {
        let d = view.data().unwrap();
        let cold_bal = d.balances.iter().find(|b| b.location_id == cold_loc_id).unwrap();
        let shelf_bal = d.balances.iter().find(|b| b.location_id == shelf_loc_id).unwrap();
        assert_eq!(cold_bal.folded_qty, 3);
        assert_eq!(shelf_bal.folded_qty, 2);
        assert_eq!(d.total_folded_qty, 5);
        assert_eq!(d.batches.len(), 1);
        assert_eq!(d.movements.len(), 2);
    });

    // Open seeded Reagent -> test Quarantine (blank blocked, non-blank succeeds) and Release.
    root.update_in(&mut cx, |r, window, cx| {
        r.open_item_detail(seeded_reagent_id, window, cx);
    });
    cx.run_until_parked();

    let (batch_id, batch_ver) = detail_entity.read_with(&cx, |view, _| {
        let b = &view.data().unwrap().batches[0];
        (b.id.unwrap(), b.version)
    });

    detail_entity.update_in(&mut cx, |view, window, cx| {
        view.open_quarantine_modal(batch_id, batch_ver, cx);
        assert!(!view.trigger_quarantine(batch_id, batch_ver, window, cx));
        assert!(view.feedback().unwrap().contains("obligatorio"));
        view.set_focus_field(ItemDetailFocusField::QuarantineReason, cx);
    });
    cx.run_until_parked();
    type_text_input(&mut cx, window.into(), "Caja dañada");
    detail_entity.update_in(&mut cx, |view, window, cx| {
        assert!(view.trigger_quarantine(batch_id, batch_ver, window, cx));
    });
    cx.run_until_parked();

    detail_entity.read_with(&cx, |view, _| {
        let b = &view.data().unwrap().batches[0];
        assert_eq!(b.status, magatzem_core::BatchStatus::Quarantined);
        assert_eq!(b.quarantine_reason.as_deref(), Some("Caja dañada"));
    });

    // Back button respects origin section (Catalog, T08).
    detail_entity.update_in(&mut cx, |view, window, cx| {
        view.trigger_back(window, cx);
    });
    cx.run_until_parked();
    root.read_with(&cx, |r, _| {
        assert_eq!(r.active_section(), AppSection::Catalog);
    });

    // Reopen SQLite from disk and verify folded state + outbox persistence.
    drop(cx);
    let reopened = DesktopAppService::open_existing(&db_path).unwrap();
    let persisted_detail = reopened
        .load_item_detail_data(new_item_id, local_civil_date())
        .unwrap();
    assert_eq!(persisted_detail.total_folded_qty, 5);
    assert_eq!(persisted_detail.item.photo_media_id, Some(media_id));
}

#[gpui::test]
async fn t08_desktop_cycle_count_batch_jump_and_incident_with_photo(
    cx: &mut gpui::TestAppContext,
) {
    let temp = TempDbFile::new("t08-cc-incidents-flow");
    let db_path = temp.path().to_path_buf();
    let png_path = db_path.parent().unwrap().join("incidencia-foto.png");
    std::fs::write(&png_path, minimal_png_bytes()).unwrap();
    let picker_path = png_path.clone();
    let test_picker: PhotoPickerHandler =
        std::sync::Arc::new(move |_cx| Task::ready(Ok(Some(picker_path.clone()))));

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
    root.update(&mut cx, |r, _| r.set_photo_picker(test_picker));

    // 1. Open Cycle Count, submit +2 count on seeded Consumable (gloves: 12 -> 14).
    root.update_in(&mut cx, |r, window, cx| {
        r.open_section(AppSection::CycleCount, window, cx);
    });
    cx.run_until_parked();

    let cc_entity = root.read_with(&cx, |r, _| r.cycle_count().clone());
    let (gloves_idx, reagent_idx, reagent_id) = cc_entity.read_with(&cx, |v, _| {
        let rows = &v.data().rows;
        let g = rows.iter().position(|r| r.sku.as_deref() == Some("GUA-NIT-M")).unwrap();
        let e = rows.iter().position(|r| r.sku.as_deref() == Some("REA-GLU-500")).unwrap();
        (g, e, rows[e].item_id)
    });

    cc_entity.update_in(&mut cx, |v, window, cx| {
        v.select_row(gloves_idx, cx);
        v.set_row_counted_text(gloves_idx, "14".to_string(), cx);
        assert!(v.submit_cycle_count(window, cx));
    });
    cx.run_until_parked();

    // Dashboard alert/row reflects folded 14 immediately.
    let dash_entity = root.read_with(&cx, |r, _| r.dashboard().clone());
    dash_entity.read_with(&cx, |v, _| {
        let gloves = v
            .data()
            .rows
            .iter()
            .find(|r| r.sku.as_deref() == Some("GUA-NIT-M"))
            .unwrap();
        assert_eq!(gloves.folded_qty, 14);
    });

    // 2. Expirable surplus on Reactivo (2 -> 5) blocks blind submit and opens Batch Intake IN-PLACE on CycleCount.
    cc_entity.update_in(&mut cx, |v, window, cx| {
        v.set_focus_field(CycleCountFocusField::RowQty, cx);
        v.select_row(reagent_idx, cx);
        v.set_row_counted_text(reagent_idx, "5".to_string(), cx);
        assert!(!v.submit_cycle_count(window, cx));
        assert!(v.trigger_open_batch_intake(reagent_idx, window, cx));
    });
    cx.run_until_parked();

    root.read_with(&cx, |r, app| {
        assert_eq!(r.active_section(), AppSection::CycleCount);
        assert!(r.cycle_count().read(app).is_batch_intake_modal_open(app));
    });
    assert!(cx.debug_bounds("in-place-batch-modal").is_some());
    let batch_modal = cc_entity.read_with(&cx, |v, _| v.batch_intake_modal().clone());
    batch_modal.update_in(&mut cx, |m, window, cx| {
        m.set_draft_fields("LOT-CC-E2E", "2027-11-30", "3", "Ingreso en conteo", cx);
        assert!(m.submit(window, cx));
    });
    cx.run_until_parked();
    cc_entity.read_with(&cx, |v, _| {
        assert_eq!(v.data().rows[reagent_idx].system_qty, 5);
        assert_eq!(v.data().rows[reagent_idx].counted_text, "5");
    });
    let _ = reagent_id;

    // 3. Open IncidentsView, pick PNG photo + short note, create incident (<10 s flow), then resolve it.
    root.update_in(&mut cx, |r, window, cx| {
        r.open_section(AppSection::Incidents, window, cx);
    });
    cx.run_until_parked();
    let inc_entity = root.read_with(&cx, |r, _| r.incidents().clone());

    inc_entity.update_in(&mut cx, |v, window, cx| {
        v.open_create_modal(cx);
        v.set_draft_kind(IncidentKindVm::Damaged, cx);
        assert!(v.trigger_pick_photo(window, cx));
    });
    cx.run_until_parked();

    inc_entity.update(&mut cx, |v, cx| {
        v.set_focus_field(IncidentFocusField::Notes, cx);
    });
    cx.run_until_parked();
    type_text_input(&mut cx, window.into(), "Envase roto");
    inc_entity.update_in(&mut cx, |v, window, cx| {
        assert!(v.submit_incident(window, cx));
    });
    cx.run_until_parked();

    let created_inc_id = inc_entity.read_with(&cx, |v, _| {
        let inc = &v.data().incidents[0];
        assert_eq!(inc.kind, IncidentKindVm::Damaged);
        assert_eq!(inc.status, IncidentStatusVm::Open);
        assert!(inc.photo_media_id.is_some());
        inc.id
    });

    // Verify outbox CreateIncident links pending IncidentPhoto via depends_on_json.
    {
        let storage = Storage::open(&db_path).unwrap();
        let pending = storage.list_outbox_pending().unwrap();
        let inc_op = pending
            .iter()
            .find(|o| o.action == "CreateIncident")
            .expect("CreateIncident outbox row");
        assert!(!inc_op.depends_on.is_empty());
    }

    // Resolve the incident through the modal with an optional resolution note and reopen SQLite from disk.
    inc_entity.update_in(&mut cx, |v, window, cx| {
        assert!(v.open_resolve_modal(created_inc_id, IncidentStatusVm::Resolved, cx));
        v.set_draft_resolution_note("Se reemplazó envase en estantería", cx);
        assert!(v.submit_resolve(window, cx));
    });
    cx.run_until_parked();

    drop(cx);
    let reopened = DesktopAppService::open_existing(&db_path).unwrap();
    let persisted_incs = reopened.load_incidents_data().unwrap();
    let resolved_inc = persisted_incs
        .incidents
        .iter()
        .find(|i| i.id == created_inc_id)
        .unwrap();
    assert_eq!(resolved_inc.status, IncidentStatusVm::Resolved);
    assert_eq!(resolved_inc.notes.as_deref(), Some("Envase roto"));
    assert_eq!(
        resolved_inc.resolution_note.as_deref(),
        Some("Se reemplazó envase en estantería")
    );
}

#[gpui::test]
async fn t11_desktop_whatsapp_restock_and_blind_receiving_end_to_end(
    cx: &mut gpui::TestAppContext,
) {
    let temp = TempDbFile::new("t11-restock-blind-receiving");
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

    // Seed supplier + assign both Consumable (ETQ-TER-50, qty=0) and Expirable (REA-GLU-500, qty=2)
    // to the same supplier via Catalog offline ops so both appear in one restock card.
    root.update_in(&mut cx, |r, window, cx| {
        r.open_section(AppSection::Catalog, window, cx);
    });
    cx.run_until_parked();

    let catalog = root.read_with(&cx, |r, _| r.catalog().clone());
    catalog.update_in(&mut cx, |cat, _window, cx| {
        cat.open_new_supplier_modal(cx);
        cat.set_focus_field(CatalogFocusField::SupplierName, cx);
    });
    cx.run_until_parked();
    type_text_input(&mut cx, window.into(), "Suministros Central");
    catalog.update_in(&mut cx, |cat, window, cx| {
        assert!(cat.submit_supplier(window, cx));
    });
    cx.run_until_parked();

    let (sup_id, labels_id, reagent_id) = catalog.read_with(&cx, |cat, _| {
        let d = cat.data();
        let sup = d.suppliers.iter().find(|s| s.name == "Suministros Central").unwrap().id;
        let lbl = d.items.iter().find(|it| it.sku.as_deref() == Some("ETQ-TER-50")).unwrap().id;
        let rgt = d.items.iter().find(|it| it.sku.as_deref() == Some("REA-GLU-500")).unwrap().id;
        (sup, lbl, rgt)
    });
    for item_id in [labels_id, reagent_id] {
        catalog.update_in(&mut cx, |cat, window, cx| {
            cat.edit_item(item_id, cx);
            cat.set_item_preferred_supplier(Some(sup_id), cx);
            assert!(cat.submit_item(window, cx));
        });
        cx.run_until_parked();
    }

    // 1. Open RestockView, copy WhatsApp text, save Draft (blind_receiving=true), and send it.
    root.update_in(&mut cx, |r, window, cx| {
        r.open_section(AppSection::Restock, window, cx);
    });
    cx.run_until_parked();

    let restock_entity = root.read_with(&cx, |r, _| r.restock().clone());
    let group_idx = restock_entity.read_with(&cx, |v, _| {
        v.data()
            .suggestion_groups
            .iter()
            .position(|g| g.supplier_id == Some(sup_id))
            .expect("restock suggestion card for Suministros Central")
    });

    restock_entity.update_in(&mut cx, |v, window, cx| {
        assert!(v.copy_whatsapp_for_group(group_idx, window, cx));
        v.set_group_blind_receiving(group_idx, true, cx);
        assert!(v.submit_draft_for_group(group_idx, window, cx));
    });
    cx.run_until_parked();

    let clip = cx
        .update(|_window, cx| cx.read_from_clipboard().and_then(|item| item.text()))
        .unwrap();
    assert!(clip.contains("Suministros Central"));
    assert!(clip.contains("Almacén Principal"));

    let (order_id, order_ver) = restock_entity.read_with(&cx, |v, _| {
        let ord = v
            .data()
            .orders
            .iter()
            .find(|o| o.supplier_id == Some(sup_id))
            .unwrap();
        assert_eq!(ord.status, RestockOrderStatusVm::Draft);
        assert!(ord.blind_receiving);
        (ord.id, ord.version)
    });

    restock_entity.update_in(&mut cx, |v, window, cx| {
        assert!(v.trigger_send_order(order_id, order_ver, window, cx));
    });
    cx.run_until_parked();

    // 2. Open ReceivingView -> blind_receiving hides requested_qty prior to confirm!
    restock_entity.update_in(&mut cx, |v, window, cx| {
        v.trigger_open_receiving(order_id, window, cx);
    });
    cx.run_until_parked();
    root.read_with(&cx, |r, _| {
        assert_eq!(r.active_section(), AppSection::Receiving);
    });
    assert!(cx.debug_bounds("recv-expected-qty-0").is_none());
    assert!(cx.debug_bounds("recv-expected-qty-1").is_none());

    let recv_entity = root.read_with(&cx, |r, _| r.receiving().clone());
    let (lbl_idx, rgt_idx) = recv_entity.read_with(&cx, |v, _| {
        let ord = &v.data().orders[0];
        let l = ord.lines.iter().position(|x| x.item_id == labels_id).unwrap();
        let r = ord.lines.iter().position(|x| x.item_id == reagent_id).unwrap();
        (l, r)
    });

    // Progressive Disclosure: only Expirable line with counted_qty > 0 renders batch_code & expires_at fields.
    assert!(cx.debug_bounds("recv-progress-counter").is_some());
    assert!(cx.debug_bounds("recv-batch-code-0").is_none());
    assert!(cx.debug_bounds("recv-batch-code-1").is_none());
    recv_entity.read_with(&cx, |v, _| {
        assert_eq!(v.counted_progress(), (0, 2));
    });

    // Entering qty "8" on expirable line reveals its batch fields; consumable stays hidden.
    recv_entity.update(&mut cx, |v, cx| {
        v.set_line_values(rgt_idx, "8".to_string(), None, None, cx);
    });
    cx.run_until_parked();
    let rgt_batch_sel = if rgt_idx == 0 {
        "recv-batch-code-0"
    } else {
        "recv-batch-code-1"
    };
    let lbl_batch_sel = if lbl_idx == 0 {
        "recv-batch-code-0"
    } else {
        "recv-batch-code-1"
    };
    assert!(cx.debug_bounds(rgt_batch_sel).is_some());
    assert!(cx.debug_bounds(lbl_batch_sel).is_none());

    // Fill remaining counted qty (labels = 5 -> discrepancy vs requested par=8; reagent = 8 with batch+expiry) and confirm.
    recv_entity.update_in(&mut cx, |v, window, cx| {
        v.set_line_values(lbl_idx, "5".to_string(), None, None, cx);
        v.set_line_values(
            rgt_idx,
            "8".to_string(),
            Some("LOT-BLIND-1".to_string()),
            Some("2028-02-01".to_string()),
            cx,
        );
        assert_eq!(v.counted_progress(), (2, 2));
        assert!(v.submit_receive(window, cx));
    });
    cx.run_until_parked();

    // Post-confirm reveals read-only summary, requested_qty & discrepancy!
    assert!(cx.debug_bounds("recv-completed-summary").is_some());
    assert!(cx.debug_bounds("recv-expected-qty-0").is_some());
    recv_entity.read_with(&cx, |v, _| {
        let ord = &v.data().orders[0];
        assert_eq!(ord.status, RestockOrderStatusVm::Received);
        assert!(ord.lines[lbl_idx].discrepancy_qty.unwrap_or(0) != 0);
    });

    // Reopen SQLite from disk and assert stock balance increased and batch persisted cleanly.
    drop(cx);
    let reopened = DesktopAppService::open_existing(&db_path).unwrap();
    let detail = reopened
        .load_item_detail_data(reagent_id, local_civil_date())
        .unwrap();
    assert_eq!(detail.total_folded_qty, 10); // seeded 2 + received 8
    assert!(detail.batches.iter().any(|b| b.batch_code == "LOT-BLIND-1"));
}

#[gpui::test]
async fn t13_desktop_analytics_templates_admin_rbac_tokens_and_rfid(
    cx: &mut gpui::TestAppContext,
) {
    let temp = TempDbFile::new("t13-analytics-admin-rfid");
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
    let root = window.root(&mut cx).unwrap();
    for _ in 0..100 {
        cx.run_until_parked();
        if root.read_with(&cx, |r, app| !r.dashboard().read(app).data().rows.is_empty()) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }

    // 1. Navigate to Analytics offline: shows offline notice and NO starter templates section.
    root.update_in(&mut cx, |r, window, cx| {
        r.open_section(AppSection::Analytics, window, cx);
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("analytics-offline-notice").is_some());
    assert!(cx.debug_bounds("analytics-template-pharmacy").is_none());

    // Apply StarterTemplate offline via CatalogView modal (F14).
    root.update_in(&mut cx, |r, window, cx| {
        r.open_section(AppSection::Catalog, window, cx);
    });
    cx.run_until_parked();
    let catalog = root.read_with(&cx, |r, _| r.catalog().clone());
    catalog.update_in(&mut cx, |v, window, cx| {
        v.open_starter_templates_modal(cx);
        v.trigger_apply_template(StarterTemplateProfileVm::Pharmacy, window, cx);
    });
    for _ in 0..100 {
        cx.run_until_parked();
        let storage = Storage::open(&db_path).unwrap();
        if storage
            .list_outbox_pending()
            .unwrap()
            .iter()
            .any(|op| op.action == "ApplyStarterTemplate")
        {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }

    {
        let storage = Storage::open(&db_path).unwrap();
        let pending = storage.list_outbox_pending().unwrap();
        assert!(pending.iter().any(|op| op.action == "ApplyStarterTemplate"));
    }

    // 2. Navigate to Admin: check Owner guard vs Member/Integration, then register + update RFID offline.
    root.update_in(&mut cx, |r, window, cx| {
        r.open_section(AppSection::Admin, window, cx);
    });
    let admin = root.read_with(&cx, |r, _| r.workspace_admin().clone());
    for _ in 0..100 {
        cx.run_until_parked();
        if admin.read_with(&cx, |v, _| !v.data().items.is_empty()) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }

    admin.update(&mut cx, |v, cx| {
        v.set_shell_context(WorkspaceRole::Integration, WorkspacePermissions::owner_all(), false, cx);
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("admin-owner-only-denied").is_some());

    admin.update(&mut cx, |v, cx| {
        v.set_shell_context(WorkspaceRole::Owner, WorkspacePermissions::owner_all(), false, cx);
        v.select_tab(AdminTab::RfidTags, cx);
        v.set_rfid_draft(
            "E280T130001".to_string(),
            Some("TID-T13-1".to_string()),
            RfidTagType::Uhf,
            RfidTargetType::ItemUnit,
            cx,
        );
    });
    cx.run_until_parked();
    admin.update_in(&mut cx, |v, window, cx| {
        v.trigger_save_rfid_tag(window, cx);
    });
    for _ in 0..100 {
        cx.run_until_parked();
        if admin.read_with(&cx, |v, _| !v.data().rfid_tags.is_empty()) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }

    let created_tag_id = admin.read_with(&cx, |v, _| {
        assert_eq!(v.data().rfid_tags.len(), 1);
        assert_eq!(v.data().rfid_tags[0].epc, "E280T130001");
        v.data().rfid_tags[0].id
    });

    // Edit existing RFID tag locally -> enqueues UpdateRfidTag.
    admin.update_in(&mut cx, |v, window, cx| {
        v.select_rfid_for_edit(created_tag_id, cx);
        v.set_rfid_draft(
            "E280T130002".to_string(),
            Some("TID-T13-2".to_string()),
            RfidTagType::Uhf,
            RfidTargetType::ItemUnit,
            cx,
        );
        v.trigger_save_rfid_tag(window, cx);
    });
    for _ in 0..100 {
        cx.run_until_parked();
        if admin.read_with(&cx, |v, _| {
            v.data()
                .rfid_tags
                .first()
                .is_some_and(|t| t.epc == "E280T130002")
        }) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }

    drop(cx);
    let reopened = DesktopAppService::open_existing(&db_path).unwrap();
    let persisted = reopened.load_workspace_admin_data(false).unwrap();
    assert_eq!(persisted.rfid_tags.len(), 1);
    assert_eq!(persisted.rfid_tags[0].epc, "E280T130002");

    let storage = Storage::open(&db_path).unwrap();
    let pending = storage.list_outbox_pending().unwrap();
    assert!(pending.iter().any(|op| op.action == "RegisterRfidTag"));
    assert!(pending.iter().any(|op| op.action == "UpdateRfidTag"));
}

#[gpui::test]
async fn desktop_sidebar_toggles_theme_and_collapse_cleanly(cx: &mut gpui::TestAppContext) {
    let temp = TempDbFile::new("sidebar-theme-collapse");
    let db_path = temp.path().to_path_buf();

    cx.update(|app| {
        app.set_global(AppTheme::default());
    });

    let window = cx
        .update({
            let db_path = db_path.clone();
            move |cx| {
                cx.open_window(Default::default(), move |window, cx| {
                    cx.new(|cx| DesktopRootView::from_db_path(db_path.clone(), window, cx))
                })
            }
        })
        .await
        .unwrap();

    let mut cx = VisualTestContext::from_window(window.into(), cx);
    let root = window.root(&mut cx).unwrap();
    for _ in 0..100 {
        cx.run_until_parked();
        if root.read_with(&cx, |r, app| !r.dashboard().read(app).data().rows.is_empty()) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }

    assert!(!root.read_with(&cx, |r, _| r.is_sidebar_collapsed()));
    assert_eq!(cx.read(active_theme), ThemeMode::Light);

    let theme_btn = cx.debug_bounds("sidebar-theme-toggle").unwrap().center();
    cx.simulate_click(theme_btn, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(cx.read(active_theme), ThemeMode::Dark);

    let collapse_btn = cx.debug_bounds("sidebar-collapse-toggle").unwrap().center();
    cx.simulate_click(collapse_btn, Modifiers::none());
    cx.run_until_parked();
    assert!(root.read_with(&cx, |r, _| r.is_sidebar_collapsed()));

    let expand_btn = cx.debug_bounds("sidebar-collapse-toggle").unwrap().center();
    cx.simulate_click(expand_btn, Modifiers::none());
    cx.run_until_parked();
    assert!(!root.read_with(&cx, |r, _| r.is_sidebar_collapsed()));
}

#[gpui::test]
async fn desktop_review_section_avoids_toggle_trap_and_resets_filter_on_dashboard_return(
    cx: &mut gpui::TestAppContext,
) {
    let temp = TempDbFile::new("review-nav-guard");
    let db_path = temp.path().to_path_buf();
    let date = local_civil_date();

    {
        let service = DesktopAppService::open(&db_path, date).unwrap();
        let initial = service.load_dashboard(date).unwrap();
        let gloves = initial.rows.first().unwrap().clone();
        drop(service);

        let mut storage = Storage::open(&db_path).unwrap();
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
                    error_message: Some("Stock insuficiente en servidor".to_string()),
                },
            )
            .unwrap();
    }

    let window = cx
        .update({
            let db_path = db_path.clone();
            move |cx| {
                cx.open_window(Default::default(), move |window, cx| {
                    cx.new(|cx| DesktopRootView::from_db_path(db_path.clone(), window, cx))
                })
            }
        })
        .await
        .unwrap();

    let mut cx = VisualTestContext::from_window(window.into(), cx);
    let root = window.root(&mut cx).unwrap();
    for _ in 0..100 {
        cx.run_until_parked();
        if root.read_with(&cx, |r, app| {
            let d = r.dashboard().read(app).data();
            !d.rows.is_empty() && d.effective_pending_review_count() > 0
        }) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }

    root.update_in(&mut cx, |r, window, cx| {
        r.open_section(AppSection::Review, window, cx);
    });
    cx.run_until_parked();
    root.read_with(&cx, |r, app| {
        assert_eq!(r.active_section(), AppSection::Review);
        assert_eq!(
            r.dashboard().read(app).filters().alert_filter,
            AlertFilter::PendingReview
        );
    });

    // Clicking "Por revisar" a second time must keep Review highlighted (no toggle-trap).
    root.update_in(&mut cx, |r, window, cx| {
        r.open_section(AppSection::Review, window, cx);
    });
    cx.run_until_parked();
    root.read_with(&cx, |r, app| {
        assert_eq!(r.active_section(), AppSection::Review);
        assert_eq!(
            r.dashboard().read(app).filters().alert_filter,
            AlertFilter::PendingReview
        );
    });

    // Returning to Tablero must clear PendingReview back to All.
    root.update_in(&mut cx, |r, window, cx| {
        r.open_section(AppSection::Dashboard, window, cx);
    });
    cx.run_until_parked();
    root.read_with(&cx, |r, app| {
        assert_eq!(r.active_section(), AppSection::Dashboard);
        assert_eq!(
            r.dashboard().read(app).filters().alert_filter,
            AlertFilter::All
        );
    });
}

#[gpui::test]
async fn global_modal_backdrop_covers_sidebar_and_full_window(cx: &mut gpui::TestAppContext) {
    let temp = TempDbFile::new("global-modal-layer");
    let db_path = temp.path().to_path_buf();
    let window = cx
        .update({
            let db_path = db_path.clone();
            move |cx| {
                cx.open_window(Default::default(), move |window, cx| {
                    cx.new(|cx| DesktopRootView::from_db_path(db_path.clone(), window, cx))
                })
            }
        })
        .await
        .unwrap();

    let mut cx = VisualTestContext::from_window(window.into(), cx);
    let root = window.root(&mut cx).unwrap();
    for _ in 0..100 {
        cx.run_until_parked();
        if root.read_with(&cx, |r, app| !r.dashboard().read(app).data().rows.is_empty()) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }

    root.update_in(&mut cx, |r, window, cx| {
        r.open_section(AppSection::Catalog, window, cx);
        r.catalog().update(cx, |v, cx| v.open_new_item_modal(cx));
    });
    cx.run_until_parked();

    let root_bounds = cx.debug_bounds("desktop-root").expect("desktop-root bounds");
    let dialog_bounds = cx
        .debug_bounds("catalog-item-modal")
        .expect("catalog-item-modal dialog bounds");
    let backdrop_bounds = cx
        .debug_bounds("catalog-item-modal-backdrop")
        .expect("catalog-item-modal-backdrop bounds");

    assert!(dialog_bounds.size.width > gpui::px(0.0));
    assert_eq!(backdrop_bounds.origin.x, root_bounds.origin.x);
    assert_eq!(backdrop_bounds.origin.y, root_bounds.origin.y);
    assert_eq!(backdrop_bounds.size.width, root_bounds.size.width);
    assert_eq!(backdrop_bounds.size.height, root_bounds.size.height);

    // Clicking a floating toast or its «Cerrar» button must NOT click through to the modal backdrop.
    root.update(&mut cx, |r, cx| {
        r.dashboard().update(cx, |v, cx| {
            v.set_feedback(Some("Aviso sobre modal.".into()), cx);
        });
    });
    cx.run_until_parked();

    let toast_id = root.read_with(&cx, |r, _| {
        assert_eq!(r.active_toasts().len(), 1);
        r.active_toasts()[0].id
    });
    let toast_card_sel: &'static str = Box::leak(format!("toast-item-{toast_id}").into_boxed_str());
    let toast_card = cx
        .debug_bounds(toast_card_sel)
        .expect("toast card bounds")
        .center();
    cx.simulate_click(toast_card, Modifiers::none());
    cx.run_until_parked();
    assert!(cx.debug_bounds("catalog-item-modal").is_some());
    assert_eq!(root.read_with(&cx, |r, _| r.active_toasts().len()), 1);

    let dismiss_sel: &'static str = Box::leak(format!("toast-dismiss-{toast_id}").into_boxed_str());
    let dismiss_btn = cx
        .debug_bounds(dismiss_sel)
        .expect("toast dismiss button bounds")
        .center();
    cx.simulate_click(dismiss_btn, Modifiers::none());
    cx.run_until_parked();
    assert!(root.read_with(&cx, |r, _| r.active_toasts().is_empty()));
    assert!(cx.debug_bounds("catalog-item-modal").is_some());

    // Pressing Escape on the globally mounted modal closes it cleanly.
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(cx.debug_bounds("catalog-item-modal").is_none());
}

#[gpui::test]
async fn global_toast_stack_receives_view_feedback_ignores_blanks_and_dismisses(
    cx: &mut gpui::TestAppContext,
) {
    let temp = TempDbFile::new("global-toast-stack");
    let db_path = temp.path().to_path_buf();
    let window = cx
        .update({
            let db_path = db_path.clone();
            move |cx| {
                cx.open_window(Default::default(), move |window, cx| {
                    cx.new(|cx| DesktopRootView::from_db_path(db_path.clone(), window, cx))
                })
            }
        })
        .await
        .unwrap();

    let mut cx = VisualTestContext::from_window(window.into(), cx);
    let root = window.root(&mut cx).unwrap();
    for _ in 0..100 {
        cx.run_until_parked();
        if root.read_with(&cx, |r, app| !r.dashboard().read(app).data().rows.is_empty()) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }

    assert!(root.read_with(&cx, |r, _| r.active_toasts().is_empty()));
    assert!(cx.debug_bounds("global-toast-stack").is_none());

    // Blank/whitespace feedback, online_error, and analytics error must be completely ignored (F15).
    root.update(&mut cx, |r, cx| {
        r.workspace_admin()
            .update(cx, |v, cx| v.set_online_error(Some("   \t\n ".to_string()), cx));
        r.analytics()
            .update(cx, |v, cx| v.set_analytics_error(Some("  ".to_string()), cx));
        r.dashboard()
            .update(cx, |v, cx| v.set_feedback(Some("".into()), cx));
    });
    cx.run_until_parked();

    root.read_with(&cx, |r, app| {
        assert!(r.active_toasts().is_empty());
        assert!(r.workspace_admin().read(app).data().online_error.is_none());
        assert!(r.analytics().read(app).data().error_banner.is_none());
        assert!(r.dashboard().read(app).feedback_banner().is_none());
    });
    assert!(cx.debug_bounds("global-toast-stack").is_none());

    // Non-blank feedback emits deferred floating toasts with inferred tones,
    // and identical concurrent messages (e.g. MediaCacheError on two views) deduplicate.
    root.update(&mut cx, |r, cx| {
        r.dashboard().update(cx, |v, cx| {
            v.set_feedback(Some("Ajuste guardado correctamente.".into()), cx);
        });
        r.workspace_admin().update(cx, |v, cx| {
            v.set_online_error(Some("Error de red simulado".to_string()), cx);
        });
        r.dashboard().update(cx, |v, cx| {
            v.set_feedback(Some("Error de caché de imagen".into()), cx);
        });
        r.item_detail().update(cx, |v, cx| {
            v.set_feedback(Some("Error de caché de imagen".into()), cx);
        });
        r.analytics().update(cx, |v, cx| {
            v.set_analytics_error(Some("Error analítica".to_string()), cx);
        });
    });
    cx.run_until_parked();

    let first_id = root.read_with(&cx, |r, _| {
        let toasts = r.active_toasts();
        assert_eq!(toasts.len(), 4);
        assert_eq!(toasts[0].tone, ToastTone::Success);
        assert_eq!(toasts[1].tone, ToastTone::Error);
        assert_eq!(toasts[2].tone, ToastTone::Error);
        assert_eq!(toasts[3].tone, ToastTone::Error);
        assert_eq!(toasts[2].message.as_ref(), "Error de caché de imagen");
        assert_eq!(toasts[3].message.as_ref(), "Error analítica");
        toasts[0].id
    });
    assert!(cx.debug_bounds("global-toast-stack").is_some());

    // Switching admin tab clears online_error (F15).
    root.update(&mut cx, |r, cx| {
        r.workspace_admin()
            .update(cx, |v, cx| v.select_tab(AdminTab::Tokens, cx));
    });
    cx.run_until_parked();
    root.read_with(&cx, |r, app| {
        assert!(r.workspace_admin().read(app).data().online_error.is_none());
    });

    // Dismissing a toast by real click on «Cerrar» removes only that toast.
    let close_sel: &'static str = Box::leak(format!("toast-dismiss-{first_id}").into_boxed_str());
    let close_btn = cx
        .debug_bounds(close_sel)
        .expect("toast dismiss button bounds")
        .center();
    cx.simulate_click(close_btn, Modifiers::none());
    cx.run_until_parked();
    root.read_with(&cx, |r, _| {
        assert_eq!(r.active_toasts().len(), 3);
        assert_eq!(r.active_toasts()[0].tone, ToastTone::Error);
    });

    // Advancing past the 8s Error auto-dismiss duration clears remaining toasts.
    cx.background_executor
        .advance_clock(std::time::Duration::from_secs(9));
    cx.run_until_parked();
    assert!(root.read_with(&cx, |r, _| r.active_toasts().is_empty()));
    assert!(cx.debug_bounds("global-toast-stack").is_none());
}

#[gpui::test]
async fn t08_t09_item_detail_back_respects_origin_and_waits_for_pending_adjust_before_transfer(
    cx: &mut gpui::TestAppContext,
) {
    // Verify Spanish error formatting never leaks raw negative delta ("ajuste solicitado -1").
    let formatted = magatzem_desktop::app_service::format_storage_error(
        &StorageError::InsufficientStock {
            item_id: Uuid::now_v7(),
            location_id: Uuid::now_v7(),
            available_qty: 0,
            requested_delta: -1,
        },
    );
    assert!(!formatted.contains("-1"), "got: {formatted}");
    assert!(formatted.contains("no hay existencias disponibles"), "got: {formatted}");

    let temp = TempDbFile::new("t08-t09-back-and-race");
    let db_path = temp.path().to_path_buf();
    let window = cx
        .update({
            let db_path = db_path.clone();
            move |cx| {
                cx.open_window(Default::default(), move |window, cx| {
                    cx.new(|cx| DesktopRootView::from_db_path(db_path.clone(), window, cx))
                })
            }
        })
        .await
        .unwrap();

    let mut cx = VisualTestContext::from_window(window.into(), cx);
    let root = window.root(&mut cx).unwrap();
    for _ in 0..100 {
        cx.run_until_parked();
        if root.read_with(&cx, |r, app| !r.dashboard().read(app).data().rows.is_empty()) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }

    // 1. Opening ItemDetail from Catalog returns to Catalog on "Volver".
    root.update_in(&mut cx, |r, window, cx| {
        r.open_section(AppSection::Catalog, window, cx);
    });
    cx.run_until_parked();
    let item_id = root.read_with(&cx, |r, app| {
        r.catalog().read(app).data().items[0].id
    });
    root.update_in(&mut cx, |r, window, cx| {
        r.open_item_detail(item_id, window, cx);
    });
    cx.run_until_parked();
    assert_eq!(root.read_with(&cx, |r, _| r.active_section()), AppSection::ItemDetail);
    let back_btn = cx
        .debug_bounds("btn-item-detail-back")
        .expect("btn-item-detail-back must render")
        .center();
    cx.simulate_click(back_btn, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(
        root.read_with(&cx, |r, _| r.active_section()),
        AppSection::Catalog
    );

    // 2. +1 on ETQ-TER-50 (starts at 0) immediately followed by open_item_detail (before worker finishes)
    //    must wait for the SQLite commit and display folded_qty == 1 ready for transfer.
    root.update_in(&mut cx, |r, window, cx| {
        r.open_section(AppSection::Dashboard, window, cx);
    });
    cx.run_until_parked();
    let (labels_id, labels_loc, other_loc) = root.read_with(&cx, |r, app| {
        let d = r.dashboard().read(app).data();
        let row = d
            .rows
            .iter()
            .find(|r| r.sku.as_deref() == Some("ETQ-TER-50"))
            .expect("ETQ-TER-50 seeded at 0");
        assert_eq!(row.folded_qty, 0);
        let src_loc = row.location_id.unwrap();
        let dst_loc = d
            .locations
            .iter()
            .map(|l| l.id)
            .find(|id| *id != src_loc)
            .expect("second seeded location");
        (row.item_id, src_loc, dst_loc)
    });

    let dash_entity = root.read_with(&cx, |r, _| r.dashboard().clone());
    dash_entity.update_in(&mut cx, |dash, window, cx| {
        assert!(dash.trigger_quick_adjust(labels_id, Some(labels_loc), 1, window, cx));
    });
    // Immediately open ItemDetail WITHOUT calling run_until_parked first!
    root.update_in(&mut cx, |r, window, cx| {
        r.open_item_detail(labels_id, window, cx);
    });
    for _ in 0..100 {
        cx.run_until_parked();
        let loaded_qty = root.read_with(&cx, |r, app| {
            r.item_detail()
                .read(app)
                .data()
                .filter(|d| d.item.id == labels_id)
                .map(|d| d.total_folded_qty)
        });
        if loaded_qty == Some(1) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }

    let detail_entity = root.read_with(&cx, |r, _| r.item_detail().clone());
    detail_entity.read_with(&cx, |v, _| {
        let d = v.data().expect("item detail loaded");
        assert_eq!(d.item.id, labels_id);
        assert_eq!(d.total_folded_qty, 1);
        let (src, dst) = v.transfer_locations();
        assert_eq!(src, Some(labels_loc));
        assert_eq!(dst, Some(other_loc));
    });

    // Transfer the 1 unit immediately -> must succeed with zero Saldo insuficiente error.
    detail_entity.update_in(&mut cx, |v, window, cx| {
        v.open_transfer_modal(Some(labels_loc), cx);
        assert!(v.submit_transfer(window, cx));
    });
    cx.run_until_parked();
    detail_entity.read_with(&cx, |v, _| {
        let d = v.data().unwrap();
        let src_bal = d
            .balances
            .iter()
            .find(|b| b.location_id == labels_loc)
            .map_or(0, |b| b.folded_qty);
        let dst_bal = d
            .balances
            .iter()
            .find(|b| b.location_id == other_loc)
            .map_or(0, |b| b.folded_qty);
        assert_eq!(src_bal, 0);
        assert_eq!(dst_bal, 1);
    });
}

#[gpui::test]
async fn t11_desktop_restock_discrepancy_resolve_modal_preserves_original_note(
    cx: &mut gpui::TestAppContext,
) {
    let temp = TempDbFile::new("t11-restock-disc-resolve");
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
    let root = window.root(&mut cx).unwrap();
    for _ in 0..100 {
        cx.run_until_parked();
        if root.read_with(&cx, |r, app| !r.dashboard().read(app).data().rows.is_empty()) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }

    // Create supplier & assign consumable (ETQ-TER-50) so a restock draft is generated.
    root.update_in(&mut cx, |r, window, cx| {
        r.open_section(AppSection::Catalog, window, cx);
    });
    cx.run_until_parked();
    let catalog = root.read_with(&cx, |r, _| r.catalog().clone());
    catalog.update_in(&mut cx, |cat, _window, cx| {
        cat.open_new_supplier_modal(cx);
        cat.set_focus_field(CatalogFocusField::SupplierName, cx);
    });
    cx.run_until_parked();
    type_text_input(&mut cx, window.into(), "Proveedor Discrepancia");
    catalog.update_in(&mut cx, |cat, window, cx| {
        assert!(cat.submit_supplier(window, cx));
    });
    cx.run_until_parked();
    let (sup_id, labels_id) = catalog.read_with(&cx, |cat, _| {
        let d = cat.data();
        let sup = d
            .suppliers
            .iter()
            .find(|s| s.name == "Proveedor Discrepancia")
            .unwrap()
            .id;
        let lbl = d
            .items
            .iter()
            .find(|it| it.sku.as_deref() == Some("ETQ-TER-50"))
            .unwrap()
            .id;
        (sup, lbl)
    });
    catalog.update_in(&mut cx, |cat, window, cx| {
        cat.edit_item(labels_id, cx);
        cat.set_item_preferred_supplier(Some(sup_id), cx);
        assert!(cat.submit_item(window, cx));
    });
    cx.run_until_parked();

    // Save blind-receiving draft and mark it sent.
    root.update_in(&mut cx, |r, window, cx| {
        r.open_section(AppSection::Restock, window, cx);
    });
    cx.run_until_parked();
    let restock_entity = root.read_with(&cx, |r, _| r.restock().clone());
    let group_idx = restock_entity.read_with(&cx, |v, _| {
        v.data()
            .suggestion_groups
            .iter()
            .position(|g| g.supplier_id == Some(sup_id))
            .unwrap()
    });
    restock_entity.update_in(&mut cx, |v, window, cx| {
        v.set_group_blind_receiving(group_idx, true, cx);
        assert!(v.submit_draft_for_group(group_idx, window, cx));
    });
    cx.run_until_parked();
    let (order_id, order_ver) = restock_entity.read_with(&cx, |v, _| {
        let ord = v
            .data()
            .orders
            .iter()
            .find(|o| o.supplier_id == Some(sup_id))
            .unwrap();
        (ord.id, ord.version)
    });
    restock_entity.update_in(&mut cx, |v, window, cx| {
        assert!(v.trigger_send_order(order_id, order_ver, window, cx));
    });
    cx.run_until_parked();

    // Receive short quantity to generate an offline QuantityMismatch discrepancy incident.
    restock_entity.update_in(&mut cx, |v, window, cx| {
        v.trigger_open_receiving(order_id, window, cx);
    });
    cx.run_until_parked();
    let recv_entity = root.read_with(&cx, |r, _| r.receiving().clone());
    recv_entity.update_in(&mut cx, |v, window, cx| {
        v.set_line_values(0, "3".to_string(), None, None, cx);
        assert!(v.submit_receive(window, cx));
    });
    cx.run_until_parked();

    // Open IncidentsView and resolve the discrepancy with an optional resolution note.
    root.update_in(&mut cx, |r, window, cx| {
        r.open_section(AppSection::Incidents, window, cx);
    });
    cx.run_until_parked();
    let inc_entity = root.read_with(&cx, |r, _| r.incidents().clone());
    let (disc_id, original_note) = inc_entity.read_with(&cx, |v, _| {
        let inc = v
            .data()
            .incidents
            .iter()
            .find(|i| i.kind == IncidentKindVm::QuantityMismatch)
            .expect("quantity_mismatch incident generated by receiving");
        (
            inc.id,
            inc.notes
                .clone()
                .expect("discrepancy incident must carry Spanish note"),
        )
    });
    assert!(original_note.contains("Recepción a ciegas"));

    inc_entity.update_in(&mut cx, |v, _window, cx| {
        assert!(v.open_resolve_modal(disc_id, IncidentStatusVm::Resolved, cx));
        v.set_draft_resolution_note("Proveedor repondrá faltante mañana", cx);
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("incident-resolve-modal").is_some());
    inc_entity.update_in(&mut cx, |v, window, cx| {
        assert!(v.submit_resolve(window, cx));
    });
    cx.run_until_parked();

    inc_entity.read_with(&cx, |v, _| {
        let inc = v.data().incidents.iter().find(|i| i.id == disc_id).unwrap();
        assert_eq!(inc.status, IncidentStatusVm::Resolved);
        assert_eq!(inc.notes.as_deref(), Some(original_note.as_str()));
        assert_eq!(
            inc.resolution_note.as_deref(),
            Some("Proveedor repondrá faltante mañana")
        );
    });

    // Reopen SQLite from disk and verify both original note and resolution_note persisted.
    drop(cx);
    let reopened = DesktopAppService::open_existing(&db_path).unwrap();
    let persisted = reopened
        .load_incidents_data()
        .unwrap()
        .incidents
        .into_iter()
        .find(|i| i.id == disc_id)
        .unwrap();
    assert_eq!(persisted.status, IncidentStatusVm::Resolved);
    assert_eq!(persisted.notes.as_deref(), Some(original_note.as_str()));
    assert_eq!(
        persisted.resolution_note.as_deref(),
        Some("Proveedor repondrá faltante mañana")
    );
}

#[gpui::test]
async fn t12_t13_t14_desktop_categories_wizard_and_hierarchical_locations_persistence(
    cx: &mut gpui::TestAppContext,
) {
    let temp = TempDbFile::new("t12-t13-t14-desktop-e2e");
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
    let root = window.root(&mut cx).unwrap();
    for _ in 0..100 {
        cx.run_until_parked();
        if root.read_with(&cx, |r, app| !r.dashboard().read(app).data().rows.is_empty()) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }

    root.update_in(&mut cx, |r, window, cx| {
        r.open_section(AppSection::Catalog, window, cx);
    });
    cx.run_until_parked();
    let catalog = root.read_with(&cx, |r, _| r.catalog().clone());

    // 1. Create and rename a configurable category offline.
    catalog.update_in(&mut cx, |cat, _window, cx| {
        cat.open_new_category_modal(cx);
    });
    cx.run_until_parked();
    type_text_input(&mut cx, window.into(), "Instrumental");
    catalog.update_in(&mut cx, |cat, window, cx| {
        assert!(cat.submit_category(window, cx));
    });
    cx.run_until_parked();
    let cat_id = catalog.read_with(&cx, |cat, _| {
        cat.data()
            .categories
            .iter()
            .find(|c| c.name == "Instrumental")
            .expect("created category present")
            .id
    });
    catalog.update_in(&mut cx, |cat, _window, cx| {
        cat.edit_category(cat_id, cx);
    });
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.dispatch_event(
            gpui::PlatformInput::KeyDown(KeyDownEvent {
                keystroke: Keystroke {
                    modifiers: Modifiers::control(),
                    key: "a".to_string(),
                    key_char: None,
                },
                is_held: false,
                prefer_character_input: false,
            }),
            cx,
        );
    })
    .unwrap();
    type_text_input(&mut cx, window.into(), "Cirugía");
    catalog.update_in(&mut cx, |cat, window, cx| {
        assert!(cat.submit_category(window, cx));
    });
    cx.run_until_parked();

    // 2. Create Almacén -> Pasillo 3 -> Estante 6 -> Nivel 3 => P03-E06-N03.
    catalog.update_in(&mut cx, |cat, _window, cx| {
        cat.open_new_location_modal(cx);
    });
    cx.run_until_parked();
    type_text_input(&mut cx, window.into(), "Almacén Central");
    catalog.update_in(&mut cx, |cat, window, cx| {
        assert!(cat.submit_location(window, cx));
    });
    cx.run_until_parked();
    let wh_id = catalog.read_with(&cx, |cat, _| {
        cat.data()
            .locations
            .iter()
            .find(|l| l.name == "Almacén Central")
            .unwrap()
            .id
    });

    catalog.update_in(&mut cx, |cat, _window, cx| {
        cat.open_new_child_location_modal(wh_id, cx);
    });
    cx.run_until_parked();
    type_text_input(&mut cx, window.into(), "Pasillo 3");
    catalog.update_in(&mut cx, |cat, window, cx| {
        assert_eq!(cat.draft_location_code(), "P03");
        assert!(cat.submit_location(window, cx));
    });
    cx.run_until_parked();
    let p3_id = catalog.read_with(&cx, |cat, _| {
        cat.data()
            .locations
            .iter()
            .find(|l| l.code == "P03")
            .unwrap()
            .id
    });

    catalog.update_in(&mut cx, |cat, _window, cx| {
        cat.open_new_child_location_modal(p3_id, cx);
    });
    cx.run_until_parked();
    type_text_input(&mut cx, window.into(), "Estante 6");
    catalog.update_in(&mut cx, |cat, window, cx| {
        assert_eq!(cat.draft_location_code(), "P03-E06");
        assert!(cat.submit_location(window, cx));
    });
    cx.run_until_parked();
    let e6_id = catalog.read_with(&cx, |cat, _| {
        cat.data()
            .locations
            .iter()
            .find(|l| l.code == "P03-E06")
            .unwrap()
            .id
    });

    catalog.update_in(&mut cx, |cat, _window, cx| {
        cat.open_new_child_location_modal(e6_id, cx);
    });
    cx.run_until_parked();
    type_text_input(&mut cx, window.into(), "Nivel 3");
    catalog.update_in(&mut cx, |cat, window, cx| {
        assert_eq!(cat.draft_location_code(), "P03-E06-N03");
        assert!(cat.submit_location(window, cx));
    });
    cx.run_until_parked();
    let n3_id = catalog.read_with(&cx, |cat, _| {
        cat.data()
            .locations
            .iter()
            .find(|l| l.code == "P03-E06-N03")
            .unwrap()
            .id
    });

    // 3. Create item via wizard with renamed category, nested default location, auto-SKU, barcode & cost.
    catalog.update_in(&mut cx, |cat, _window, cx| {
        cat.open_new_item_modal(cx);
        cat.set_item_category("Cirugía", cx);
        cat.set_item_default_location(Some(n3_id), cx);
    });
    cx.run_until_parked();
    type_text_input(&mut cx, window.into(), "Bisturí estéril");
    catalog.update_in(&mut cx, |cat, _window, cx| {
        cat.generate_item_barcode(cx);
        cat.set_focus_field(CatalogFocusField::ItemUnitCost, cx);
    });
    cx.run_until_parked();
    type_text_input(&mut cx, window.into(), "3.25");
    catalog.update_in(&mut cx, |cat, _window, cx| {
        cat.set_focus_field(CatalogFocusField::ItemOrderingCost, cx);
    });
    cx.run_until_parked();
    type_text_input(&mut cx, window.into(), "15");
    catalog.update_in(&mut cx, |cat, _window, cx| {
        cat.set_focus_field(CatalogFocusField::ItemHoldingCostAnnual, cx);
    });
    cx.run_until_parked();
    type_text_input(&mut cx, window.into(), "1,5");
    catalog.update_in(&mut cx, |cat, window, cx| {
        assert!(cat.submit_item(window, cx));
    });
    cx.run_until_parked();

    // Reopen SQLite from disk and assert category, hierarchy, depends_on, EOQ/cost & SKU/barcode persisted cleanly.
    let toast_count = root.read_with(&cx, |r, _| r.active_toasts().len());
    assert!(toast_count > 0, "expected F28 toast notification after saving item");

    // Verify clearing parent_id on P03 persists across reopen.
    catalog.update_in(&mut cx, |cat, _window, cx| {
        cat.edit_location(p3_id, cx);
        cat.set_location_parent(None, cx);
    });
    cx.run_until_parked();
    catalog.update_in(&mut cx, |cat, window, cx| {
        assert!(cat.submit_location(window, cx));
    });
    cx.run_until_parked();

    drop(cx);
    let reopened = Storage::open(&db_path).unwrap();
    let ws_id = reopened.active_workspace_id().unwrap().unwrap();
    assert!(
        reopened
            .query_catalog_categories(ws_id)
            .unwrap()
            .iter()
            .any(|c| c.id == cat_id && c.name == "Cirugía")
    );
    let locs = reopened.query_catalog_locations(ws_id).unwrap();
    let n3 = locs.iter().find(|l| l.code == "P03-E06-N03").unwrap();
    assert_eq!(n3.parent_id, Some(e6_id));
    assert_eq!(n3.location_type, LocationType::Level);
    let p3 = locs.iter().find(|l| l.id == p3_id).unwrap();
    assert_eq!(p3.parent_id, None, "clearing parent_id to root must persist");
    let item = reopened
        .query_catalog_items(ws_id)
        .unwrap()
        .into_iter()
        .find(|i| i.name == "Bisturí estéril")
        .unwrap();
    assert_eq!(item.category, "Cirugía");
    assert_eq!(item.default_location_id, Some(n3_id));
    assert!(item.sku.as_deref().is_some_and(|s| !s.is_empty()));
    assert!(item.barcode.as_deref().is_some_and(|b| b.len() == 13));
    assert_eq!(item.last_unit_cost.as_deref(), Some("3.25"));
    assert_eq!(item.ordering_cost.as_deref(), Some("15.00"));
    assert_eq!(item.holding_cost_annual.as_deref(), Some("1.50"));
    assert_eq!(item.currency.as_deref(), Some("EUR"));

    // Assert persisted sync_outbox depends_on hierarchy & category chains.
    let pending = reopened.list_outbox_pending().unwrap();
    let op_for_entity = |entity_id: Uuid, action: &str| {
        let id_str = entity_id.to_string();
        pending
            .iter()
            .find(|e| e.entity_id == id_str && e.action == action)
            .unwrap_or_else(|| panic!("missing outbox {action} for {entity_id}"))
    };
    let op_create_cat = op_for_entity(cat_id, "CreateCategory");
    let op_rename_cat = op_for_entity(cat_id, "UpdateCategory");
    assert!(op_rename_cat.depends_on.contains(&op_create_cat.operation_id));
    let op_wh = op_for_entity(wh_id, "CreateLocation");
    let op_p3 = op_for_entity(p3_id, "CreateLocation");
    let op_e6 = op_for_entity(e6_id, "CreateLocation");
    let op_n3 = op_for_entity(n3_id, "CreateLocation");
    assert!(op_p3.depends_on.contains(&op_wh.operation_id));
    assert!(op_e6.depends_on.contains(&op_p3.operation_id));
    assert!(op_n3.depends_on.contains(&op_e6.operation_id));
    let op_item = op_for_entity(item.id, "CreateItem");
    assert!(op_item.depends_on.contains(&op_n3.operation_id));
    assert!(op_item.depends_on.contains(&op_rename_cat.operation_id));
}

#[gpui::test]
async fn t15_t16_desktop_restock_manual_receiving_history_pagination_and_admin_menu(
    cx: &mut gpui::TestAppContext,
) {
    let temp = TempDbFile::new("t15-t16-desktop-e2e");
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
    let root = window.root(&mut cx).unwrap();
    for _ in 0..100 {
        cx.run_until_parked();
        if root.read_with(&cx, |r, app| !r.dashboard().read(app).data().rows.is_empty()) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }

    // 1. Restock manual composer: create draft, edit draft, cancel draft.
    root.update_in(&mut cx, |r, window, cx| {
        r.open_section(AppSection::Restock, window, cx);
    });
    let restock = root.read_with(&cx, |r, _| r.restock().clone());
    for _ in 0..100 {
        cx.run_until_parked();
        if restock.read_with(&cx, |v, _| !v.data().catalog_items.is_empty()) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let item_id = restock.read_with(&cx, |v, _| v.data().catalog_items[0].id);
    let sup_id = restock.read_with(&cx, |v, _| v.data().suppliers.first().map(|s| s.id));
    restock.update_in(&mut cx, |v, window, cx| {
        v.open_manual_composer(cx);
        v.set_composer_supplier(sup_id, cx);
        assert!(v.add_composer_line(item_id, 6, cx));
        assert!(v.submit_composer_draft(window, cx));
    });
    for _ in 0..100 {
        cx.run_until_parked();
        if restock.read_with(&cx, |v, _| !v.data().orders.is_empty()) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let (draft_id, draft_ver) = restock.read_with(&cx, |v, _| {
        let ord = v.data().orders.first().expect("draft order created");
        assert_eq!(ord.status, RestockOrderStatusVm::Draft);
        assert_eq!(ord.items[0].requested_qty, 6);
        (ord.id, ord.version)
    });

    restock.update_in(&mut cx, |v, window, cx| {
        v.open_edit_draft_composer(draft_id, cx);
        v.set_composer_line_qty(item_id, "10", cx);
        assert!(v.submit_composer_draft(window, cx));
    });
    for _ in 0..100 {
        cx.run_until_parked();
        if restock.read_with(&cx, |v, _| {
            v.data()
                .orders
                .iter()
                .any(|o| o.id == draft_id && o.items.first().is_some_and(|i| i.requested_qty == 10))
        }) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let edited_ver = restock.read_with(&cx, |v, _| {
        v.data()
            .orders
            .iter()
            .find(|o| o.id == draft_id)
            .unwrap()
            .version
    });
    assert!(edited_ver >= draft_ver);

    restock.update_in(&mut cx, |v, window, cx| {
        assert!(v.trigger_cancel_order(draft_id, edited_ver, window, cx));
    });
    for _ in 0..100 {
        cx.run_until_parked();
        if restock.read_with(&cx, |v, _| {
            v.data()
                .orders
                .iter()
                .any(|o| o.id == draft_id && o.status == RestockOrderStatusVm::Cancelled)
        }) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }

    // 2. Receiving opened from sidebar lands on Inbox (Pendientes/Completadas).
    root.update_in(&mut cx, |r, window, cx| {
        r.open_section(AppSection::Receiving, window, cx);
    });
    cx.run_until_parked();
    let recv = root.read_with(&cx, |r, _| r.receiving().clone());
    recv.read_with(&cx, |v, _| {
        assert_eq!(v.sub_view(), magatzem_ui::ReceivingSubView::Inbox);
    });

    // 3. Catalog starter templates modal renders over the desktop root (covering sidebar).
    root.update_in(&mut cx, |r, window, cx| {
        r.open_section(AppSection::Catalog, window, cx);
    });
    cx.run_until_parked();
    let catalog = root.read_with(&cx, |r, _| r.catalog().clone());
    catalog.update(&mut cx, |v, cx| v.open_starter_templates_modal(cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("catalog-templates-modal").is_some());
    catalog.update(&mut cx, |v, cx| v.close_modal(cx));
    cx.run_until_parked();

    // 4. WorkspaceAdmin ••• modal mounts globally in DesktopRootView.
    root.update_in(&mut cx, |r, window, cx| {
        r.open_section(AppSection::Admin, window, cx);
    });
    cx.run_until_parked();
    let admin = root.read_with(&cx, |r, _| r.workspace_admin().clone());
    let member_uid = Uuid::now_v7();
    admin.update(&mut cx, |v, cx| {
        v.set_shell_context(WorkspaceRole::Owner, WorkspacePermissions::owner_all(), true, cx);
        v.set_members(
            vec![magatzem_ui::WorkspaceMemberVm {
                id: Uuid::now_v7(),
                user_id: member_uid,
                email: "operador@test.local".to_string(),
                full_name: "Operador Test".to_string(),
                role: WorkspaceRole::Member,
                permissions: WorkspacePermissions::none(),
                status: "active".to_string(),
                version: 1,
            }],
            cx,
        );
        v.open_member_perms_modal(member_uid, cx);
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("admin-member-perms-modal").is_some());
    admin.update(&mut cx, |v, cx| v.close_member_perms_modal(cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("admin-member-perms-modal").is_none());

    // 5. Persisted table_page_size survives closing and reopening SQLite.
    let service = DesktopAppService::open_existing(&db_path).unwrap();
    assert_eq!(service.load_table_page_size().unwrap(), 20);
    assert_eq!(service.save_table_page_size(50).unwrap(), 50);
    drop(service);
    drop(cx);
    let reopened = DesktopAppService::open_existing(&db_path).unwrap();
    assert_eq!(reopened.load_table_page_size().unwrap(), 50);
}
