use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use gpui::{AppContext, Focusable, Keystroke, Modifiers, VisualTestContext};
use magatzem_core::{
    ApiErrorCode, CountingUnit, ItemKind, OutboxStatus, StockStatus, WorkspacePermissions,
    WorkspaceRole,
};
use magatzem_ui::{
    AlertFilter, BatchIntakeRequest, ConflictDiscardRequest, DailyDashboardView,
    DashboardAlertCounts, DashboardData, DashboardLocationOption, DashboardRowViewModel,
    FailedMediaViewModel, FocusTarget, PendingReviewViewModel, QUICK_ACTION_MIN_PX,
    QuickAdjustRequest, WorkspaceOptionViewModel, conflict_badge, failed_media_badge,
    status_badge, tabular_nums,
};
use uuid::Uuid;

fn test_id(byte: u8) -> Uuid {
    Uuid::from_bytes([0, 0, 0, 0, 0, 0, 0x70, 0, 0x80, 0, 0, 0, 0, 0, 0, byte])
}

fn sample_dashboard_data(pending_review: usize) -> (Uuid, Uuid, Uuid, Uuid, DashboardData) {
    let loc_a = test_id(1);
    let loc_b = test_id(2);
    let item_gloves = test_id(3);
    let item_alcohol = test_id(4);
    let item_drill = test_id(5);

    let data = DashboardData {
        workspace_name: "Almacén Central".to_string(),
        role: WorkspaceRole::Owner,
        permissions: WorkspacePermissions::owner_all(),
        locations: vec![
            DashboardLocationOption {
                id: loc_a,
                name: "Pasillo A".to_string(),
            },
            DashboardLocationOption {
                id: loc_b,
                name: "Reserva B".to_string(),
            },
        ],
        alerts: DashboardAlertCounts {
            out_of_stock: 1,
            low_stock: 1,
            expired: 0,
            expiring_30d: 1,
            open_incidents: 0,
            pending_review,
        },
        pending_review_item_ids: if pending_review > 0 {
            vec![item_gloves]
        } else {
            Vec::new()
        },
        pending_review_summary: (pending_review > 0).then(|| {
            format!("Por revisar ({pending_review}): INSUFFICIENT_STOCK en Guantes Nitrilo M")
        }),
        pending_review: Vec::new(),
        failed_media: Vec::new(),
        rows: vec![
            DashboardRowViewModel {
                item_id: item_gloves,
                sku: Some("GLV-M".to_string()),
                barcode: Some("7500001".to_string()),
                name: "Guantes Nitrilo M".to_string(),
                item_kind: ItemKind::Consumable,
                category: "EPP".to_string(),
                base_unit: CountingUnit::Box,
                location_id: Some(loc_a),
                location_name: Some("Pasillo A".to_string()),
                accepted_qty: 3,
                pending_delta: 0,
                folded_qty: 3,
                item_total_folded_qty: 3,
                min_stock: 3,
                par_level: 10,
                stock_status: StockStatus::LowStock,
                suggested_restock_qty: 7,
                has_expired_batch: false,
                has_expiring_30d_batch: false,
            },
            DashboardRowViewModel {
                item_id: item_alcohol,
                sku: Some("ALC-70".to_string()),
                barcode: Some("7500002".to_string()),
                name: "Alcohol Antiséptico".to_string(),
                item_kind: ItemKind::ExpirableConsumable,
                category: "Salud".to_string(),
                base_unit: CountingUnit::Bottle,
                location_id: Some(loc_b),
                location_name: Some("Reserva B".to_string()),
                accepted_qty: 8,
                pending_delta: 0,
                folded_qty: 8,
                item_total_folded_qty: 8,
                min_stock: 4,
                par_level: 12,
                stock_status: StockStatus::Ok,
                suggested_restock_qty: 4,
                has_expired_batch: false,
                has_expiring_30d_batch: true,
            },
            DashboardRowViewModel {
                item_id: item_drill,
                sku: Some("DRL-18V".to_string()),
                barcode: None,
                name: "Taladro Industrial".to_string(),
                item_kind: ItemKind::ReusableAsset,
                category: "Herramientas".to_string(),
                base_unit: CountingUnit::Unit,
                location_id: Some(loc_a),
                location_name: Some("Pasillo A".to_string()),
                accepted_qty: 0,
                pending_delta: 0,
                folded_qty: 0,
                item_total_folded_qty: 0,
                min_stock: 1,
                par_level: 2,
                stock_status: StockStatus::OutOfStock,
                suggested_restock_qty: 2,
                has_expired_batch: false,
                has_expiring_30d_batch: false,
            },
        ],
    };

    (loc_a, loc_b, item_gloves, item_drill, data)
}

#[test]
fn ux_invariants_tabular_nums_and_non_color_status_badges() {
    const { assert!(QUICK_ACTION_MIN_PX >= 36.0) };
    assert_eq!(tabular_nums().tag_value_list(), &[("tnum".to_string(), 1)]);

    for status in [
        StockStatus::OutOfStock,
        StockStatus::LowStock,
        StockStatus::Ok,
    ] {
        let badge = status_badge(status);
        assert!(!badge.icon.is_empty());
        assert!(!badge.label.is_empty());
    }
}

#[gpui::test]
async fn dashboard_filters_and_conditional_pending_review_render_cleanly(
    cx: &mut gpui::TestAppContext,
) {
    let (loc_a, _loc_b, item_gloves, _item_drill, data_quiet) = sample_dashboard_data(0);
    let window = cx
        .update(|cx| {
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| DailyDashboardView::new(data_quiet, cx))
            })
        })
        .await
        .unwrap();

    let mut cx = VisualTestContext::from_window(window.into(), cx);
    cx.run_until_parked();
    let view = window.root(&mut cx).unwrap();

    // When pending_review == 0 and expired == 0, those alert cards must NOT appear in rendered tree.
    assert!(cx.debug_bounds("alert-pending-review").is_none());
    assert!(cx.debug_bounds("alert-expired").is_none());
    assert!(cx.debug_bounds("alert-out-of-stock").is_some());

    // Collapsible filter drawer starts collapsed inside the unified search/filter component and expands on click.
    view.read_with(&cx, |dash, _| assert!(!dash.filters_expanded()));
    assert!(cx.debug_bounds("dashboard-search-filter-card").is_some());
    assert!(cx.debug_bounds("dashboard-filters-drawer").is_none());
    let filter_toggle = cx.debug_bounds("dashboard-filters-toggle").unwrap().center();
    cx.simulate_click(filter_toggle, Modifiers::none());
    cx.run_until_parked();
    view.read_with(&cx, |dash, _| assert!(dash.filters_expanded()));
    let drawer_bounds = cx.debug_bounds("dashboard-filters-drawer").unwrap();
    let card_bounds = cx.debug_bounds("dashboard-search-filter-card").unwrap();
    assert!(drawer_bounds.origin.y >= card_bounds.origin.y);
    assert!(drawer_bounds.bottom() < card_bounds.bottom());

    // Filter by location + item_kind + search.
    view.update(&mut cx, |dash, cx| {
        assert_eq!(dash.filtered_rows().len(), 3);
        dash.set_location_filter(Some(loc_a), cx);
        assert_eq!(dash.filtered_rows().len(), 2);

        dash.set_item_kind_filter(Some(ItemKind::ReusableAsset), cx);
        assert_eq!(dash.filtered_rows().len(), 1);

        dash.set_item_kind_filter(None, cx);
        dash.set_search_query("7500001", cx);
        assert_eq!(dash.filtered_rows().len(), 1);
        assert_eq!(dash.filtered_rows()[0].item_id, item_gloves);

        // Expiring30d vs Expired: Alcohol has only expiring_30d.
        dash.set_search_query("", cx);
        dash.set_location_filter(None, cx);
        dash.set_alert_filter(AlertFilter::Expiring30d, cx);
        assert_eq!(dash.filtered_rows().len(), 1);

        // Update with pending_review > 0 -> «Por revisar» card appears and filters affected rows.
        let (_, _, _, _, mut with_conflicts) = sample_dashboard_data(2);
        with_conflicts.alerts.expired = 1;
        with_conflicts.rows[0].has_expired_batch = true;
        dash.replace_data(with_conflicts, cx);
        dash.set_alert_filter(AlertFilter::Expired, cx);
        assert_eq!(dash.filtered_rows().len(), 1);
        assert_eq!(dash.filtered_rows()[0].item_id, item_gloves);

        dash.set_alert_filter(AlertFilter::PendingReview, cx);
        assert_eq!(dash.filtered_rows().len(), 1);
        assert_eq!(dash.filtered_rows()[0].item_id, item_gloves);

        // Non-item conflicts (empty pending_review_item_ids) must NOT leak unrelated items.
        let mut non_item_conflict = dash.data().clone();
        non_item_conflict.pending_review_item_ids.clear();
        dash.replace_data(non_item_conflict, cx);
        assert!(dash.filtered_rows().is_empty());
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("alert-pending-review").is_some());
    assert!(cx.debug_bounds("alert-expired").is_some());
}

#[gpui::test]
async fn dashboard_quick_adjust_emits_requests_and_blocks_negative_stock(
    cx: &mut gpui::TestAppContext,
) {
    let (loc_a, _loc_b, item_gloves, item_drill, data) = sample_dashboard_data(0);
    let emitted: Arc<Mutex<Vec<QuickAdjustRequest>>> = Arc::new(Mutex::new(Vec::new()));
    let emitted_cb = emitted.clone();

    let window = cx
        .update(|cx| {
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| {
                    DailyDashboardView::new(data, cx).with_on_adjust(Arc::new(move |req, _, _| {
                        emitted_cb.lock().unwrap().push(req);
                    }))
                })
            })
        })
        .await
        .unwrap();

    let mut cx = VisualTestContext::from_window(window.into(), cx);
    cx.run_until_parked();
    let view = window.root(&mut cx).unwrap();

    // Verify rendered Fitts's Law >= 36px target bounds on -1 / +1 buttons and click +1 via mouse.
    let plus_selector: &'static str =
        Box::leak(format!("row-{item_gloves}-{loc_a}-plus").into_boxed_str());
    let minus_selector: &'static str =
        Box::leak(format!("row-{item_drill}-{loc_a}-minus").into_boxed_str());

    let plus_bounds = cx.debug_bounds(plus_selector).unwrap();
    assert!(plus_bounds.size.width >= gpui::px(QUICK_ACTION_MIN_PX));
    assert!(plus_bounds.size.height >= gpui::px(QUICK_ACTION_MIN_PX));
    let minus_bounds = cx.debug_bounds(minus_selector).unwrap();
    assert!(minus_bounds.size.width >= gpui::px(QUICK_ACTION_MIN_PX));
    assert!(minus_bounds.size.height >= gpui::px(QUICK_ACTION_MIN_PX));

    // Real mouse click on +1 (gloves: 3 -> 4, LowStock -> Ok), then click -1 on drill (0 -> blocked).
    cx.simulate_click(plus_bounds.center(), gpui::Modifiers::none());
    cx.run_until_parked();
    view.read_with(&cx, |dash, _| {
        assert_eq!(dash.data().rows[0].folded_qty, 4);
        assert_eq!(dash.data().rows[0].stock_status, StockStatus::Ok);
        assert_eq!(dash.data().alerts.low_stock, 0);
    });

    cx.simulate_click(minus_bounds.center(), gpui::Modifiers::none());
    cx.run_until_parked();
    view.read_with(&cx, |dash, _| {
        assert!(dash.feedback_banner().is_some());
        assert_eq!(dash.data().rows[2].folded_qty, 0);
    });

    let requests = emitted.lock().unwrap();
    assert_eq!(
        *requests,
        vec![QuickAdjustRequest {
            item_id: item_gloves,
            location_id: loc_a,
            qty_delta: 1,
        }]
    );
}

#[gpui::test]
async fn blocks_plus_one_on_expirable_and_handles_multiloc_above_max_base_qty(
    cx: &mut gpui::TestAppContext,
) {
    let (loc_a, loc_b, item_gloves, _item_drill, mut data) = sample_dashboard_data(0);
    let item_alcohol = data.rows[1].item_id;
    let total_sum = 2_000_000_000u32 + 1_500_000_000u32;

    // Split item_gloves across two locations whose sum exceeds i32::MAX while each location fits.
    let mut loc_b_row = data.rows[0].clone();
    loc_b_row.location_id = Some(loc_b);
    loc_b_row.location_name = Some("Reserva B".to_string());
    loc_b_row.folded_qty = 1_500_000_000;
    loc_b_row.accepted_qty = 1_500_000_000;
    loc_b_row.item_total_folded_qty = total_sum;
    loc_b_row.stock_status = StockStatus::Ok;
    data.rows[0].folded_qty = 2_000_000_000;
    data.rows[0].accepted_qty = 2_000_000_000;
    data.rows[0].item_total_folded_qty = total_sum;
    data.rows[0].stock_status = StockStatus::Ok;
    data.rows.push(loc_b_row);

    let emitted: Arc<Mutex<Vec<QuickAdjustRequest>>> = Arc::new(Mutex::new(Vec::new()));
    let emitted_cb = emitted.clone();

    let window = cx
        .update(|cx| {
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| {
                    DailyDashboardView::new(data, cx).with_on_adjust(Arc::new(move |req, _, _| {
                        emitted_cb.lock().unwrap().push(req);
                    }))
                })
            })
        })
        .await
        .unwrap();

    let mut cx = VisualTestContext::from_window(window.into(), cx);
    cx.run_until_parked();
    let view = window.root(&mut cx).unwrap();

    view.update_in(&mut cx, |dash, window, cx| {
        // +1 on ExpirableConsumable must be blocked locally with Spanish explanation.
        assert!(!dash.trigger_quick_adjust(item_alcohol, Some(loc_b), 1, window, cx));
        assert!(dash.feedback_banner().unwrap().contains("lote y fecha"));

        // Both -1 and +1 on multi-location Consumable whose total exceeds MAX_BASE_QTY must succeed.
        assert!(dash.trigger_quick_adjust(item_gloves, Some(loc_a), -1, window, cx));
        assert!(dash.trigger_quick_adjust(item_gloves, Some(loc_b), 1, window, cx));
        assert_eq!(dash.data().rows[0].folded_qty, 1_999_999_999);
        assert_eq!(dash.data().rows[3].folded_qty, 1_500_000_001);
        assert_eq!(dash.data().rows[0].item_total_folded_qty, total_sum);
    });

    assert_eq!(emitted.lock().unwrap().len(), 2);
}

#[gpui::test]
async fn actionable_review_panel_renders_conflicts_and_failed_media_and_emits_callbacks(
    cx: &mut gpui::TestAppContext,
) {
    assert_eq!(
        conflict_badge(Some(ApiErrorCode::InsufficientStock), OutboxStatus::Conflict).label,
        "Saldo insuficiente"
    );
    assert_eq!(failed_media_badge().label, "Error de subida");

    let (_loc_a, _loc_b, item_gloves, _item_drill, mut data) = sample_dashboard_data(2);
    let op_id = test_id(10);
    let media_id = test_id(11);
    data.pending_review_item_ids = vec![item_gloves];
    data.pending_review = vec![PendingReviewViewModel {
        operation_id: op_id,
        action: "RecordMovement".to_string(),
        entity_type: "stock_balance".to_string(),
        entity_id: item_gloves.to_string(),
        status: OutboxStatus::Conflict,
        error_code: Some(ApiErrorCode::InsufficientStock),
        error_message: Some("Saldo insuficiente en servidor".to_string()),
        attempts: 1,
        created_at: "2026-12-18T10:00:00Z".to_string(),
        has_dependents: true,
    }];
    data.failed_media = vec![FailedMediaViewModel {
        media_id,
        purpose_label: "Foto de incidencia".to_string(),
        local_path: "/tmp/foto-roto.jpg".to_string(),
        byte_size: 2048,
        last_error: Some("503 Garage temporal".to_string()),
        updated_at: "2026-12-18T10:01:00Z".to_string(),
    }];

    let retried_ops: Arc<Mutex<Vec<Uuid>>> = Arc::new(Mutex::new(Vec::new()));
    let discarded_ops: Arc<Mutex<Vec<ConflictDiscardRequest>>> = Arc::new(Mutex::new(Vec::new()));
    let retried_media: Arc<Mutex<Vec<Uuid>>> = Arc::new(Mutex::new(Vec::new()));

    let r_ops = retried_ops.clone();
    let d_ops = discarded_ops.clone();
    let r_med = retried_media.clone();

    let window = cx
        .update(|cx| {
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| {
                    DailyDashboardView::new(data, cx)
                        .with_on_retry_conflict(Arc::new(move |id, _, _| {
                            r_ops.lock().unwrap().push(id);
                        }))
                        .with_on_discard_conflict(Arc::new(move |req, _, _| {
                            d_ops.lock().unwrap().push(req);
                        }))
                        .with_on_retry_failed_media(Arc::new(move |id, _, _| {
                            r_med.lock().unwrap().push(id);
                        }))
                })
            })
        })
        .await
        .unwrap();

    let mut cx = VisualTestContext::from_window(window.into(), cx);
    cx.run_until_parked();
    let view = window.root(&mut cx).unwrap();

    // Panel stays hidden until the user opens the «Por revisar» alert card.
    assert!(cx.debug_bounds("alert-pending-review").is_some());
    assert!(cx.debug_bounds("review-panel").is_none());

    let review_card = cx.debug_bounds("alert-pending-review").unwrap();
    cx.simulate_click(review_card.center(), Modifiers::none());
    cx.run_until_parked();

    assert!(cx.debug_bounds("review-panel").is_some());
    let retry_sel: &'static str = Box::leak(format!("review-retry-{op_id}").into_boxed_str());
    let discard_sel: &'static str = Box::leak(format!("review-discard-{op_id}").into_boxed_str());
    let media_sel: &'static str =
        Box::leak(format!("review-media-retry-{media_id}").into_boxed_str());

    let retry_bounds = cx.debug_bounds(retry_sel).unwrap();
    let discard_bounds = cx.debug_bounds(discard_sel).unwrap();
    let media_bounds = cx.debug_bounds(media_sel).unwrap();
    assert!(retry_bounds.size.height >= gpui::px(QUICK_ACTION_MIN_PX));
    assert!(discard_bounds.size.height >= gpui::px(QUICK_ACTION_MIN_PX));
    assert!(media_bounds.size.height >= gpui::px(QUICK_ACTION_MIN_PX));

    cx.simulate_click(retry_bounds.center(), Modifiers::none());
    cx.run_until_parked();
    assert_eq!(*retried_ops.lock().unwrap(), vec![op_id]);

    view.update(&mut cx, |dash, cx| dash.clear_reconciling(cx));
    cx.run_until_parked();
    cx.simulate_click(discard_bounds.center(), Modifiers::none());
    cx.run_until_parked();
    assert_eq!(
        *discarded_ops.lock().unwrap(),
        vec![ConflictDiscardRequest {
            operation_id: op_id,
            cascade_dependents: true,
        }]
    );

    cx.simulate_click(media_bounds.center(), Modifiers::none());
    cx.run_until_parked();
    assert_eq!(*retried_media.lock().unwrap(), vec![media_id]);
}

#[test]
fn review_conflict_badge_maps_internal_error_with_icon_and_text() {
    let badge = conflict_badge(Some(ApiErrorCode::InternalError), OutboxStatus::Conflict);
    assert!(!badge.icon.is_empty());
    assert_eq!(badge.label, "Error del servidor");
}

#[gpui::test]
async fn authentik_panel_start_cancel_workspace_selector_and_search_focus_isolation(
    cx: &mut gpui::TestAppContext,
) {
    let (_loc_a, _loc_b, _item_gloves, _item_drill, data) = sample_dashboard_data(0);
    let hid_calls = Arc::new(AtomicUsize::new(0));
    let auth_starts = Arc::new(AtomicUsize::new(0));
    let auth_cancels = Arc::new(AtomicUsize::new(0));
    let selected_ws: Arc<Mutex<Vec<Uuid>>> = Arc::new(Mutex::new(Vec::new()));

    let hid_cb = hid_calls.clone();
    let start_cb = auth_starts.clone();
    let cancel_cb = auth_cancels.clone();
    let ws_cb = selected_ws.clone();

    let window = cx
        .update(|cx| {
            cx.open_window(Default::default(), |window, cx| {
                let view = cx.new(|cx| {
                    DailyDashboardView::new(data, cx)
                        .with_on_hid_key(Arc::new(move |_| {
                            hid_cb.fetch_add(1, Ordering::SeqCst);
                            None
                        }))
                        .with_on_auth_start(Arc::new(move |_, _| {
                            start_cb.fetch_add(1, Ordering::SeqCst);
                        }))
                        .with_on_auth_cancel(Arc::new(move |_, _| {
                            cancel_cb.fetch_add(1, Ordering::SeqCst);
                        }))
                        .with_on_workspace_select(Arc::new(move |ws_id, _, _| {
                            ws_cb.lock().unwrap().push(ws_id);
                        }))
                });
                let focus_handle = view.focus_handle(cx);
                window.focus(&focus_handle, cx);
                view
            })
        })
        .await
        .unwrap();

    let mut cx = VisualTestContext::from_window(window.into(), cx);
    cx.run_until_parked();
    let view = window.root(&mut cx).unwrap();

    // 1. Offline/idle default: auth panel hidden and typing routes to Search/HID.
    assert!(cx.debug_bounds("auth-panel").is_none());
    cx.update_window(window.into(), |_, window, cx| {
        window.dispatch_keystroke(
            Keystroke {
                modifiers: Modifiers::none(),
                key: "g".to_string(),
                key_char: Some("g".to_string()),
            },
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();
    view.read_with(&cx, |dash, _| {
        assert_eq!(dash.focus_target(), FocusTarget::Search);
        assert_eq!(dash.filters().search_query, "g");
    });
    assert_eq!(hid_calls.load(Ordering::SeqCst), 1);

    // 2. Show Authentik panel -> start button >= 36px -> click starts browser wait -> Cancel >= 36px.
    view.update(&mut cx, |dash, cx| {
        dash.show_auth_prompt(Some("Inicia sesión para continuar".into()), cx);
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("auth-panel").is_some());
    assert!(cx.debug_bounds("auth-identifier-input").is_some());
    assert!(cx.debug_bounds("auth-password-input").is_some());
    assert!(cx.debug_bounds("auth-login-submit-btn").is_some());
    assert!(cx.debug_bounds("auth-start-btn").is_some());

    let start_bounds = cx.debug_bounds("auth-start-btn").unwrap();
    assert!(start_bounds.size.height >= gpui::px(QUICK_ACTION_MIN_PX));
    cx.simulate_click(start_bounds.center(), Modifiers::none());
    cx.run_until_parked();
    assert_eq!(auth_starts.load(Ordering::SeqCst), 1);

    let cancel_bounds = cx.debug_bounds("auth-cancel-btn").unwrap();
    assert!(cancel_bounds.size.height >= gpui::px(QUICK_ACTION_MIN_PX));
    cx.simulate_click(cancel_bounds.center(), Modifiers::none());
    cx.run_until_parked();
    assert_eq!(auth_cancels.load(Ordering::SeqCst), 1);

    // 3. Multi-workspace selector renders >= 36px choice buttons and emits selected UUID.
    let ws_1 = test_id(31);
    let ws_2 = test_id(32);
    view.update(&mut cx, |dash, cx| {
        dash.show_workspace_selector(
            vec![
                WorkspaceOptionViewModel {
                    workspace_id: ws_1,
                    name: "Almacén Norte".to_string(),
                    role_label: "Propietario".to_string(),
                },
                WorkspaceOptionViewModel {
                    workspace_id: ws_2,
                    name: "Almacén Sur".to_string(),
                    role_label: "Miembro".to_string(),
                },
            ],
            cx,
        );
    });
    cx.run_until_parked();
    let ws2_sel: &'static str = Box::leak(format!("ws-choice-{ws_2}").into_boxed_str());
    let ws2_bounds = cx.debug_bounds(ws2_sel).unwrap();
    assert!(ws2_bounds.size.height >= gpui::px(QUICK_ACTION_MIN_PX));
    cx.simulate_click(ws2_bounds.center(), Modifiers::none());
    cx.run_until_parked();
    assert_eq!(*selected_ws.lock().unwrap(), vec![ws_2]);

    // 4. Hiding auth panel restores Search focus cleanly.
    view.update(&mut cx, |dash, cx| dash.hide_auth_prompt(cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("auth-panel").is_none());
    view.read_with(&cx, |dash, _| {
        assert_eq!(dash.focus_target(), FocusTarget::Search);
    });
}

#[gpui::test]
async fn failed_media_surfaces_pending_review_even_when_alert_count_is_zero(
    cx: &mut gpui::TestAppContext,
) {
    let (_loc_a, _loc_b, _item_gloves, _item_drill, mut data) = sample_dashboard_data(0);
    data.alerts.pending_review = 0;
    data.failed_media.push(FailedMediaViewModel {
        media_id: test_id(21),
        purpose_label: "Foto de artículo".to_string(),
        local_path: "/tmp/item.jpg".to_string(),
        byte_size: 512,
        last_error: Some("503 temporal".to_string()),
        updated_at: "2026-12-18T11:00:00Z".to_string(),
    });

    let window = cx
        .update(|cx| {
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| DailyDashboardView::new(data, cx))
            })
        })
        .await
        .unwrap();

    let mut cx = VisualTestContext::from_window(window.into(), cx);
    cx.run_until_parked();
    assert!(cx.debug_bounds("alert-pending-review").is_some());
}

#[gpui::test]
async fn dashboard_clicking_search_while_auth_visible_routes_keys_to_search(
    cx: &mut gpui::TestAppContext,
) {
    let (_loc_a, _loc_b, _item_gloves, _item_drill, data) = sample_dashboard_data(0);
    let auth_starts = Arc::new(AtomicUsize::new(0));
    let auth_starts_cb = auth_starts.clone();

    let window = cx
        .update(|cx| {
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| {
                    let mut view = DailyDashboardView::new(data, cx).with_on_auth_start(Arc::new(
                        move |_, _| {
                            auth_starts_cb.fetch_add(1, Ordering::SeqCst);
                        },
                    ));
                    view.show_auth_prompt(Some("Sesión expirada".into()), cx);
                    view
                })
            })
        })
        .await
        .unwrap();

    let mut cx = VisualTestContext::from_window(window.into(), cx);
    cx.run_until_parked();
    let view = window.root(&mut cx).unwrap();

    view.read_with(&cx, |dash, _| {
        assert_eq!(dash.focus_target(), FocusTarget::AuthPanel);
    });

    // Clicking the search input while the auth panel is visible must switch focus_target
    // so Enter never starts Authentik and Escape clears search instead of auth state.
    let search_center = cx.debug_bounds("search-filter-box").unwrap().center();
    cx.simulate_click(search_center, Modifiers::none());
    cx.run_until_parked();

    view.read_with(&cx, |dash, _| {
        assert_eq!(dash.focus_target(), FocusTarget::Search);
    });

    for ch in "guantes".chars() {
        let s = ch.to_string();
        cx.update_window(window.into(), |_, window, cx| {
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
    view.read_with(&cx, |dash, _| {
        assert_eq!(dash.filters().search_query, "guantes");
    });

    cx.update_window(window.into(), |_, window, cx| {
        window.dispatch_event(
            gpui::PlatformInput::KeyDown(gpui::KeyDownEvent {
                keystroke: Keystroke {
                    modifiers: Modifiers::none(),
                    key: "enter".to_string(),
                    key_char: None,
                },
                is_held: false,
                prefer_character_input: false,
            }),
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(auth_starts.load(Ordering::SeqCst), 0);

    cx.update_window(window.into(), |_, window, cx| {
        window.dispatch_event(
            gpui::PlatformInput::KeyDown(gpui::KeyDownEvent {
                keystroke: Keystroke {
                    modifiers: Modifiers::none(),
                    key: "escape".to_string(),
                    key_char: None,
                },
                is_held: false,
                prefer_character_input: false,
            }),
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();
    view.read_with(&cx, |dash, _| {
        assert_eq!(dash.filters().search_query, "");
        assert_eq!(dash.focus_target(), FocusTarget::Search);
    });
}

#[gpui::test]
async fn native_login_form_masks_password_validates_blank_and_submits_without_browser(
    cx: &mut gpui::TestAppContext,
) {
    let (_loc_a, _loc_b, _item_gloves, _item_drill, data) = sample_dashboard_data(0);
    let submitted: Arc<Mutex<Vec<magatzem_ui::NativeLoginRequest>>> =
        Arc::new(Mutex::new(Vec::new()));
    let submitted_cb = submitted.clone();
    let sso_starts = Arc::new(AtomicUsize::new(0));
    let sso_starts_cb = sso_starts.clone();

    let window = cx
        .update(|cx| {
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| {
                    let mut view = DailyDashboardView::new(data, cx)
                        .with_on_native_login(Arc::new(move |req, _, _| {
                            submitted_cb.lock().unwrap().push(req);
                        }))
                        .with_on_auth_start(Arc::new(move |_, _| {
                            sso_starts_cb.fetch_add(1, Ordering::SeqCst);
                        }));
                    view.show_auth_prompt(Some("Inicia sesión para continuar".into()), cx);
                    view
                })
            })
        })
        .await
        .unwrap();

    let mut cx = VisualTestContext::from_window(window.into(), cx);
    cx.run_until_parked();
    let view = window.root(&mut cx).unwrap();

    // Blank submission must fail validation locally and never invoke SSO or login handler.
    let submit_bounds = cx.debug_bounds("auth-login-submit-btn").unwrap();
    assert!(submit_bounds.size.height >= gpui::px(QUICK_ACTION_MIN_PX));
    cx.simulate_click(submit_bounds.center(), Modifiers::none());
    cx.run_until_parked();
    assert!(submitted.lock().unwrap().is_empty());
    assert_eq!(sso_starts.load(Ordering::SeqCst), 0);
    view.read_with(&cx, |dash, _| {
        assert!(!dash.auth_submitting());
    });

    // Type identifier, Tab to password, type secret, submit via Enter (no browser SSO).
    let id_bounds = cx.debug_bounds("auth-identifier-input").unwrap();
    cx.simulate_click(id_bounds.center(), Modifiers::none());
    cx.run_until_parked();
    for ch in "operador@almacen.local".chars() {
        let s = ch.to_string();
        cx.update_window(window.into(), |_, window, cx| {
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

    // Submit with blank password should focus password without firing handler.
    cx.simulate_click(submit_bounds.center(), Modifiers::none());
    cx.run_until_parked();
    assert!(submitted.lock().unwrap().is_empty());

    // Return focus to identifier and advance via real Tab keystroke into password field.
    cx.simulate_click(id_bounds.center(), Modifiers::none());
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.dispatch_event(
            gpui::PlatformInput::KeyDown(gpui::KeyDownEvent {
                keystroke: Keystroke {
                    modifiers: Modifiers::none(),
                    key: "tab".to_string(),
                    key_char: None,
                },
                is_held: false,
                prefer_character_input: false,
            }),
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();
    for ch in "S3cr3t!".chars() {
        let s = ch.to_string();
        cx.update_window(window.into(), |_, window, cx| {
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
    view.read_with(&cx, |dash, cx| {
        assert_eq!(dash.auth_password_len(cx), "S3cr3t!".len());
    });

    // Press Enter while password field is focused -> submits native login, never SSO browser.
    cx.update_window(window.into(), |_, window, cx| {
        window.dispatch_event(
            gpui::PlatformInput::KeyDown(gpui::KeyDownEvent {
                keystroke: Keystroke {
                    modifiers: Modifiers::none(),
                    key: "enter".to_string(),
                    key_char: None,
                },
                is_held: false,
                prefer_character_input: false,
            }),
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();

    let calls = submitted.lock().unwrap().clone();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].identifier, "operador@almacen.local");
    assert_eq!(calls[0].password, "S3cr3t!");
    assert!(!format!("{:?}", calls[0]).contains("S3cr3t!"));
    assert_eq!(sso_starts.load(Ordering::SeqCst), 0);
    view.read_with(&cx, |dash, _| {
        assert!(dash.auth_submitting());
    });

    // Workspace selector wipes password and selecting a workspace does NOT show browser-waiting UI.
    let ws_choice = test_id(77);
    view.update(&mut cx, |dash, cx| {
        dash.show_workspace_selector(
            vec![WorkspaceOptionViewModel {
                workspace_id: ws_choice,
                name: "Almacén Norte".to_string(),
                role_label: "Propietario".to_string(),
            }],
            cx,
        );
    });
    cx.run_until_parked();
    view.read_with(&cx, |dash, cx| {
        assert_eq!(dash.auth_password_len(cx), 0);
        assert!(!dash.auth_submitting());
    });
    let choice_sel: &'static str = Box::leak(format!("ws-choice-{ws_choice}").into_boxed_str());
    let choice_bounds = cx.debug_bounds(choice_sel).unwrap();
    cx.simulate_click(choice_bounds.center(), Modifiers::none());
    cx.run_until_parked();
    view.read_with(&cx, |dash, _| {
        assert!(!dash.auth_waiting_browser());
        assert!(dash.auth_selecting_workspace());
    });
    assert!(cx.debug_bounds("auth-cancel-btn").is_none());

    // Disabling native login hides credential inputs/submit button and keeps SSO button primary.
    view.update(&mut cx, |dash, cx| {
        dash.set_native_login_enabled(false, cx);
        dash.show_auth_prompt(Some("Inicia sesión con SSO".into()), cx);
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("auth-identifier-input").is_none());
    assert!(cx.debug_bounds("auth-password-input").is_none());
    assert!(cx.debug_bounds("auth-login-submit-btn").is_none());
    assert!(cx.debug_bounds("auth-start-btn").is_some());

    // Starting SSO clears any retained password; hiding prompt restores clean state.
    view.update(&mut cx, |dash, cx| {
        dash.set_native_login_enabled(true, cx);
        dash.hide_auth_prompt(cx);
    });
    cx.run_until_parked();
    view.read_with(&cx, |dash, cx| {
        assert_eq!(dash.auth_password_len(cx), 0);
        assert!(!dash.auth_submitting());
    });
}

#[gpui::test]
async fn t08_expirable_row_renders_add_batch_button_and_submits_in_place(
    cx: &mut gpui::TestAppContext,
) {
    let (_loc_a, loc_b, _item_gloves, _item_drill, data) = sample_dashboard_data(0);
    let item_alcohol = data.rows[1].item_id;
    let submitted: Arc<Mutex<Vec<BatchIntakeRequest>>> = Arc::new(Mutex::new(Vec::new()));
    let submitted_cb = Arc::clone(&submitted);

    let window = cx
        .update(|cx| {
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| {
                    DailyDashboardView::new(data, cx).with_on_batch_intake(Arc::new(
                        move |req, _, _| {
                            submitted_cb.lock().unwrap().push(req);
                        },
                    ))
                })
            })
        })
        .await
        .unwrap();

    let mut cx = VisualTestContext::from_window(window.into(), cx);
    cx.run_until_parked();
    let view = window.root(&mut cx).unwrap();

    let plus_sel: &'static str =
        Box::leak(format!("row-{item_alcohol}-{loc_b}-plus").into_boxed_str());
    let add_batch_sel: &'static str =
        Box::leak(format!("row-{item_alcohol}-{loc_b}-add-batch").into_boxed_str());
    assert!(
        cx.debug_bounds(plus_sel).is_none(),
        "ExpirableConsumable must NOT render misleading +1 button"
    );
    let btn_center = cx
        .debug_bounds(add_batch_sel)
        .expect("ExpirableConsumable must render + Lote button")
        .center();
    cx.simulate_click(btn_center, Modifiers::none());
    cx.run_until_parked();

    view.read_with(&cx, |dash, cx| {
        assert!(dash.is_batch_intake_modal_open(cx));
        assert!(dash.feedback_banner().is_none());
    });
    assert!(cx.debug_bounds("in-place-batch-modal").is_some());

    // Fill fields and submit in-place.
    let batch_modal = view.read_with(&cx, |dash, _| dash.batch_intake_modal().clone());
    batch_modal.update_in(&mut cx, |m, window, cx| {
        m.set_draft_fields("LOT-2027-A", "2027-08-15", "4", "Reposición rápida", cx);
        assert!(m.submit(window, cx));
    });
    cx.run_until_parked();

    view.read_with(&cx, |dash, cx| {
        assert!(!dash.is_batch_intake_modal_open(cx));
    });
    let sent = submitted.lock().unwrap();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].item_id, item_alcohol);
    assert_eq!(sent[0].location_id, loc_b);
    assert_eq!(sent[0].batch_code, "LOT-2027-A");
    assert_eq!(sent[0].expires_at, "2027-08-15");
    assert_eq!(sent[0].qty, 4);
}
