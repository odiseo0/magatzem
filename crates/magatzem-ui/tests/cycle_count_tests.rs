use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};

use gpui::{
    AppContext, Focusable, KeyDownEvent, Keystroke, Modifiers, PlatformInput, VisualTestContext,
};
use magatzem_core::{CaptureMethod, CountingUnit, ItemKind, WorkspacePermissions};
use magatzem_ui::{
    BatchIntakeRequest, CycleCountBatchIntakeTarget, CycleCountData, CycleCountFocusField,
    CycleCountLineVm, CycleCountView, SubmitCycleCountRequest,
};
use uuid::Uuid;

fn press_key(
    cx: &mut VisualTestContext,
    window: gpui::AnyWindowHandle,
    key: &str,
    key_char: Option<&str>,
    shift: bool,
) {
    cx.update_window(window, |_, window, cx| {
        let ks = Keystroke {
            modifiers: Modifiers {
                shift,
                ..Modifiers::none()
            },
            key: key.to_string(),
            key_char: key_char.map(str::to_string),
        };
        if key_char.is_some() {
            window.dispatch_keystroke(ks, cx);
        } else {
            window.dispatch_event(
                PlatformInput::KeyDown(KeyDownEvent {
                    keystroke: ks,
                    is_held: false,
                    prefer_character_input: false,
                }),
                cx,
            );
        }
    })
    .unwrap();
    cx.run_until_parked();
}

#[gpui::test]
async fn cycle_count_keyboard_nav_hid_isolation_and_expirable_block(cx: &mut gpui::TestAppContext) {
    let loc_id = Uuid::now_v7();
    let item_gloves = Uuid::now_v7();
    let item_reagent = Uuid::now_v7();

    let submitted: Arc<Mutex<Vec<SubmitCycleCountRequest>>> = Arc::new(Mutex::new(Vec::new()));
    let submitted_cb = Arc::clone(&submitted);
    let intake_targets: Arc<Mutex<Vec<CycleCountBatchIntakeTarget>>> =
        Arc::new(Mutex::new(Vec::new()));
    let intake_cb = Arc::clone(&intake_targets);
    let hid_calls = Arc::new(AtomicUsize::new(0));
    let hid_calls_cb = Arc::clone(&hid_calls);

    let data = CycleCountData {
        permissions: WorkspacePermissions::owner_all(),
        locations: vec![(loc_id, "Estantería A".to_string())],
        selected_location_id: Some(loc_id),
        rows: vec![
            CycleCountLineVm {
                item_id: item_gloves,
                sku: Some("GUA-1".to_string()),
                barcode: Some("8410001".to_string()),
                name: "Guantes Nitrilo".to_string(),
                item_kind: ItemKind::Consumable,
                base_unit: CountingUnit::Box,
                location_id: loc_id,
                system_qty: 10,
                counted_text: "10".to_string(),
                confirmed: false,
                capture_method: CaptureMethod::Manual,
            },
            CycleCountLineVm {
                item_id: item_reagent,
                sku: Some("REA-2".to_string()),
                barcode: Some("8410002".to_string()),
                name: "Reactivo Glucosa".to_string(),
                item_kind: ItemKind::ExpirableConsumable,
                base_unit: CountingUnit::Bottle,
                location_id: loc_id,
                system_qty: 5,
                counted_text: "5".to_string(),
                confirmed: false,
                capture_method: CaptureMethod::Manual,
            },
        ],
    };

    let window = cx
        .update(|cx| {
            cx.open_window(Default::default(), |window, cx| {
                let view = cx.new(|cx| {
                    CycleCountView::new(data, cx)
                        .with_on_submit(Arc::new(move |req, _, _| {
                            submitted_cb.lock().unwrap().push(req);
                        }))
                        .with_on_open_batch_intake(Arc::new(move |target, _, _| {
                            intake_cb.lock().unwrap().push(target);
                        }))
                        .with_on_hid_key(Arc::new(move |ev| {
                            hid_calls_cb.fetch_add(1, Ordering::SeqCst);
                            if ev.keystroke.key == "enter" {
                                Some("8410001".to_string())
                            } else {
                                None
                            }
                        }))
                });
                let fh = view.focus_handle(cx);
                window.focus(&fh, cx);
                view
            })
        })
        .await
        .unwrap();

    let mut cx = VisualTestContext::from_window(window.into(), cx);
    cx.run_until_parked();
    let view = window.root(&mut cx).unwrap();

    // 1. Typing digits inside RowQty updates counted_text and NEVER triggers HID handler.
    press_key(&mut cx, window.into(), "backspace", None, false);
    press_key(&mut cx, window.into(), "backspace", None, false);
    press_key(&mut cx, window.into(), "1", Some("1"), false);
    press_key(&mut cx, window.into(), "2", Some("2"), false);
    assert_eq!(hid_calls.load(Ordering::SeqCst), 0);

    // 2. Enter confirms row 0 ("12", +2) and advances to row 1 (Reactivo Glucosa).
    press_key(&mut cx, window.into(), "enter", None, false);
    view.read_with(&cx, |v, _| {
        assert_eq!(v.data().rows[0].counted_text, "12");
        assert!(v.data().rows[0].confirmed);
        assert_eq!(v.selected_index(), 1);
    });

    // 3. Enter "7" on ExpirableConsumable (system=5 -> +2 surplus) renders batch-intake button and blocks blind submit.
    press_key(&mut cx, window.into(), "backspace", None, false);
    press_key(&mut cx, window.into(), "7", Some("7"), false);
    cx.run_until_parked();
    assert!(cx.debug_bounds("cc-open-batch-1").is_some());

    view.update_in(&mut cx, |v, window, cx| {
        assert!(!v.submit_cycle_count(window, cx));
        assert!(v.feedback().unwrap().contains("Ingresar lote con vencimiento"));
    });

    // 4. Escape exits text edit mode so HID burst scans can jump back to Guantes ("8410001").
    press_key(&mut cx, window.into(), "escape", None, false);
    view.read_with(&cx, |v, _| assert_eq!(v.focus_field(), CycleCountFocusField::None));
    press_key(&mut cx, window.into(), "enter", None, false);
    assert!(hid_calls.load(Ordering::SeqCst) >= 1);
    view.read_with(&cx, |v, _| {
        assert_eq!(v.selected_index(), 0);
        assert_eq!(v.data().rows[0].capture_method, CaptureMethod::Barcode);
    });

    // 5. Lower ExpirableConsumable from 5 -> 3 (negative shortage allowed) and submit successfully.
    view.update(&mut cx, |v, cx| {
        v.select_row(1, cx);
    });
    cx.run_until_parked();
    press_key(&mut cx, window.into(), "backspace", None, false);
    press_key(&mut cx, window.into(), "3", Some("3"), false);
    cx.run_until_parked();
    assert!(cx.debug_bounds("cc-open-batch-1").is_none());

    view.update_in(&mut cx, |v, window, cx| {
        assert!(v.submit_cycle_count(window, cx));
    });
    let sent = submitted.lock().unwrap();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].lines[0].counted_qty, 12);
    assert_eq!(sent[0].lines[1].counted_qty, 3);
    assert!(intake_targets.lock().unwrap().is_empty());
}

#[gpui::test]
async fn cycle_count_mouse_click_syncs_tab_and_ignores_stale_defer_after_replace_data(
    cx: &mut gpui::TestAppContext,
) {
    let loc_a = Uuid::now_v7();
    let loc_b = Uuid::now_v7();
    let make_row = |loc_id: Uuid, name: &str, counted: &str| CycleCountLineVm {
        item_id: Uuid::now_v7(),
        sku: Some(name.to_uppercase()),
        barcode: None,
        name: name.to_string(),
        item_kind: ItemKind::Consumable,
        base_unit: CountingUnit::Unit,
        location_id: loc_id,
        system_qty: 5,
        counted_text: counted.to_string(),
        confirmed: false,
        capture_method: CaptureMethod::Manual,
    };

    let data_a = CycleCountData {
        permissions: WorkspacePermissions::owner_all(),
        locations: vec![(loc_a, "Zona A".to_string()), (loc_b, "Zona B".to_string())],
        selected_location_id: Some(loc_a),
        rows: vec![
            make_row(loc_a, "Fila 0", "1"),
            make_row(loc_a, "Fila 1", "2"),
            make_row(loc_a, "Fila 2", "3"),
        ],
    };

    let window = cx
        .update(|cx| {
            cx.open_window(Default::default(), |window, cx| {
                let view = cx.new(|cx| CycleCountView::new(data_a, cx));
                let fh = view.focus_handle(cx);
                window.focus(&fh, cx);
                view
            })
        })
        .await
        .unwrap();

    let mut cx = VisualTestContext::from_window(window.into(), cx);
    cx.run_until_parked();
    let view = window.root(&mut cx).unwrap();

    // 1. Clicking row 1 input without typing updates selected_index and Tab advances to row 2.
    view.read_with(&cx, |v, _| assert_eq!(v.selected_index(), 0));
    let row1_center = cx.debug_bounds("cc-qty-input-1").unwrap().center();
    cx.simulate_click(row1_center, Modifiers::none());
    cx.run_until_parked();
    view.read_with(&cx, |v, _| assert_eq!(v.selected_index(), 1));

    press_key(&mut cx, window.into(), "tab", None, false);
    view.read_with(&cx, |v, _| assert_eq!(v.selected_index(), 2));

    // 2. Typing into row 0 and immediately replacing data before cx.defer drains must NEVER
    //    overwrite the new location's row 0 with the stale typed value.
    let row0_center = cx.debug_bounds("cc-qty-input-0").unwrap().center();
    cx.simulate_click(row0_center, Modifiers::none());
    cx.run_until_parked();

    let data_b = CycleCountData {
        permissions: WorkspacePermissions::owner_all(),
        locations: vec![(loc_a, "Zona A".to_string()), (loc_b, "Zona B".to_string())],
        selected_location_id: Some(loc_b),
        rows: vec![make_row(loc_b, "Nueva Fila 0", "4")],
    };
    cx.update_window(window.into(), |_, window, cx| {
        for ch in ["9", "9"] {
            window.dispatch_keystroke(
                Keystroke {
                    modifiers: Modifiers::none(),
                    key: ch.to_string(),
                    key_char: Some(ch.to_string()),
                },
                cx,
            );
        }
        view.update(cx, |v, cx| {
            v.replace_data(data_b, cx);
        });
    })
    .unwrap();
    cx.run_until_parked();

    view.read_with(&cx, |v, _| {
        assert_eq!(v.data().selected_location_id, Some(loc_b));
        assert_eq!(v.data().rows[0].counted_text, "4");
    });
}

#[gpui::test]
async fn t08_cycle_count_opens_batch_intake_in_place_and_merges_without_losing_counts(
    cx: &mut gpui::TestAppContext,
) {
    let loc_id = Uuid::now_v7();
    let item_gloves = Uuid::now_v7();
    let item_reagent = Uuid::now_v7();
    let submitted_batches: Arc<Mutex<Vec<BatchIntakeRequest>>> = Arc::new(Mutex::new(Vec::new()));
    let submitted_cb = Arc::clone(&submitted_batches);

    let data = CycleCountData {
        permissions: WorkspacePermissions::owner_all(),
        locations: vec![(loc_id, "Estantería A".to_string())],
        selected_location_id: Some(loc_id),
        rows: vec![
            CycleCountLineVm {
                item_id: item_gloves,
                sku: Some("GUA-1".to_string()),
                barcode: None,
                name: "Guantes".to_string(),
                item_kind: ItemKind::Consumable,
                base_unit: CountingUnit::Box,
                location_id: loc_id,
                system_qty: 10,
                counted_text: "10".to_string(),
                confirmed: false,
                capture_method: CaptureMethod::Manual,
            },
            CycleCountLineVm {
                item_id: item_reagent,
                sku: Some("REA-2".to_string()),
                barcode: None,
                name: "Reactivo".to_string(),
                item_kind: ItemKind::ExpirableConsumable,
                base_unit: CountingUnit::Bottle,
                location_id: loc_id,
                system_qty: 2,
                counted_text: "5".to_string(),
                confirmed: false,
                capture_method: CaptureMethod::Manual,
            },
        ],
    };

    let window = cx
        .update(|cx| {
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| {
                    CycleCountView::new(data, cx).with_on_batch_intake(Arc::new(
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

    // Operator edits row 0 to "13" and confirms it.
    view.update(&mut cx, |v, cx| {
        v.set_row_counted_text(0, "13".to_string(), cx);
    });
    cx.run_until_parked();

    // Click "Ingresar lote" on expirable row 1 (system=2, counted=5 -> suggested=3).
    let btn = cx
        .debug_bounds("cc-open-batch-1")
        .expect("cc-open-batch-1 must render")
        .center();
    cx.simulate_click(btn, Modifiers::none());
    cx.run_until_parked();

    assert!(cx.debug_bounds("in-place-batch-modal").is_some());
    let batch_modal = view.read_with(&cx, |v, app| {
        assert!(v.is_batch_intake_modal_open(app));
        v.batch_intake_modal().clone()
    });
    batch_modal.update_in(&mut cx, |m, window, cx| {
        m.set_draft_fields("LOT-CC-1", "2027-10-01", "3", "Sobrante conteo", cx);
        assert!(m.submit(window, cx));
    });
    cx.run_until_parked();

    let sent = submitted_batches.lock().unwrap();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].item_id, item_reagent);
    assert_eq!(sent[0].qty, 3);
    assert_eq!(sent[0].batch_code, "LOT-CC-1");
    drop(sent);

    // Simulate reload after batch intake: reagent system_qty rises 2 -> 5.
    let mut fresh = view.read_with(&cx, |v, _| v.data().clone());
    fresh.rows[0].counted_text = "10".to_string(); // fresh DB still says 10
    fresh.rows[1].system_qty = 5;
    fresh.rows[1].counted_text = "5".to_string();

    view.update(&mut cx, |v, cx| {
        v.merge_after_batch_intake(fresh, item_reagent, loc_id, cx);
    });
    cx.run_until_parked();

    view.read_with(&cx, |v, _| {
        assert_eq!(v.data().rows[0].counted_text, "13", "other row edits must be preserved");
        assert_eq!(v.data().rows[1].system_qty, 5);
        assert_eq!(v.data().rows[1].counted_text, "5");
    });
    assert!(cx.debug_bounds("cc-open-batch-1").is_none());
}

#[gpui::test]
async fn t16_cycle_count_paginates_preserves_absolute_index_and_blocks_off_page_surplus(
    cx: &mut gpui::TestAppContext,
) {
    let loc_id = Uuid::now_v7();
    let rows: Vec<CycleCountLineVm> = (0..25)
        .map(|i| CycleCountLineVm {
            item_id: Uuid::now_v7(),
            sku: Some(format!("SKU-{i:02}")),
            barcode: None,
            name: format!("Producto {i:02}"),
            item_kind: if i == 22 {
                ItemKind::ExpirableConsumable
            } else {
                ItemKind::Consumable
            },
            base_unit: CountingUnit::Unit,
            location_id: loc_id,
            system_qty: 5,
            counted_text: if i == 22 { "9".to_string() } else { "5".to_string() },
            confirmed: false,
            capture_method: CaptureMethod::Manual,
        })
        .collect();
    let data = CycleCountData {
        permissions: WorkspacePermissions::owner_all(),
        locations: vec![(loc_id, "Pasillo 1".to_string())],
        selected_location_id: Some(loc_id),
        rows,
    };
    let window = cx
        .update(|cx| cx.open_window(Default::default(), |_, cx| cx.new(|cx| CycleCountView::new(data, cx))))
        .await
        .unwrap();

    let mut cx = VisualTestContext::from_window(window.into(), cx);
    let view = window.root(&mut cx).unwrap();
    cx.run_until_parked();

    // Default page size = 20: row 0 visible, row 22 hidden on page 2.
    assert!(cx.debug_bounds("cc-qty-input-0").is_some());
    assert!(cx.debug_bounds("cc-qty-input-22").is_none());

    // Selecting row 22 auto-advances to page 2 and preserves absolute debug selector index 22.
    view.update(&mut cx, |v, cx| v.select_row(22, cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("cc-qty-input-0").is_none());
    assert!(cx.debug_bounds("cc-qty-input-22").is_some());
    assert!(cx.debug_bounds("cc-open-batch-22").is_some());

    // Returning to page 1 must STILL block submit due to expirable surplus on page 2!
    view.update_in(&mut cx, |v, window, cx| {
        v.select_row(0, cx);
        assert!(!v.submit_cycle_count(window, cx));
    });
}
