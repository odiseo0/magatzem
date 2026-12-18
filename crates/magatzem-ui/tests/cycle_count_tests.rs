use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};

use gpui::{
    AppContext, Focusable, KeyDownEvent, Keystroke, Modifiers, PlatformInput, VisualTestContext,
};
use magatzem_core::{CaptureMethod, CountingUnit, ItemKind, WorkspacePermissions};
use magatzem_ui::{
    CycleCountBatchIntakeTarget, CycleCountData, CycleCountFocusField, CycleCountLineVm,
    CycleCountView, SubmitCycleCountRequest,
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
        window.dispatch_event(
            PlatformInput::KeyDown(KeyDownEvent {
                keystroke: Keystroke {
                    modifiers: Modifiers {
                        shift,
                        ..Modifiers::none()
                    },
                    key: key.to_string(),
                    key_char: key_char.map(str::to_string),
                },
                is_held: false,
                prefer_character_input: key_char.is_some(),
            }),
            cx,
        );
    })
    .unwrap();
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
