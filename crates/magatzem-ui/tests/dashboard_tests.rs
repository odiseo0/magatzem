use std::sync::{Arc, Mutex};

use gpui::{AppContext, VisualTestContext};
use magatzem_core::{CountingUnit, ItemKind, StockStatus};
use magatzem_ui::{
    AlertFilter, DailyDashboardView, DashboardAlertCounts, DashboardData, DashboardLocationOption,
    DashboardRowViewModel, QUICK_ACTION_MIN_PX, QuickAdjustRequest, status_badge, tabular_nums,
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
