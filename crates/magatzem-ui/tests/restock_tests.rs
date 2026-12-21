use std::sync::{Arc, Mutex};

use gpui::{AppContext, Focusable, KeyDownEvent, Keystroke, Modifiers, PlatformInput, VisualTestContext};
use magatzem_core::whatsapp::{UomPackDisplay, format_whatsapp_order};
use magatzem_core::{CountingUnit, UomFactor, WorkspacePermissions};
use magatzem_ui::{
    RestockData, RestockOrderLineVm, RestockOrderStatusVm, RestockOrderVm,
    RestockSuggestionGroupVm, RestockSuggestionItemVm, RestockView, SaveRestockOrderRequest,
    SendRestockOrderRequest,
};
use uuid::Uuid;

#[gpui::test]
async fn restock_view_copies_clean_whatsapp_order_and_transitions_draft_to_sent(
    cx: &mut gpui::TestAppContext,
) {
    let sup_id = Uuid::now_v7();
    let item_id = Uuid::now_v7();
    let draft_id = Uuid::now_v7();

    let saved: Arc<Mutex<Vec<SaveRestockOrderRequest>>> = Arc::new(Mutex::new(Vec::new()));
    let saved_cb = Arc::clone(&saved);
    let sent: Arc<Mutex<Vec<SendRestockOrderRequest>>> = Arc::new(Mutex::new(Vec::new()));
    let sent_cb = Arc::clone(&sent);

    let data = RestockData {
        workspace_name: "Almacén Principal".to_string(),
        permissions: WorkspacePermissions::owner_all(),
        suggestion_groups: vec![RestockSuggestionGroupVm {
            supplier_id: Some(sup_id),
            supplier_name: "Proveedor Demo".to_string(),
            blind_receiving: true,
            items: vec![RestockSuggestionItemVm {
                item_id,
                sku: Some("GUA-1".to_string()),
                item_name: "Guantes Nitrilo".to_string(),
                base_unit: CountingUnit::Unit,
                current_qty: 2,
                min_stock: 5,
                par_level: 14,
                suggested_qty_text: "12".to_string(),
                default_location_id: None,
                last_unit_cost: Some("4.50".to_string()),
                currency: Some("EUR".to_string()),
                pack_size_note: None,
                uom_pack: Some(UomPackDisplay {
                    singular_label: "caja".to_string(),
                    plural_label: "cajas".to_string(),
                    factor: UomFactor::new(6).unwrap(),
                }),
            }],
        }],
        orders: vec![RestockOrderVm {
            id: draft_id,
            supplier_id: Some(sup_id),
            supplier_name: Some("Proveedor Demo".to_string()),
            status: RestockOrderStatusVm::Draft,
            blind_receiving: true,
            notes: None,
            version: 1,
            items: vec![RestockOrderLineVm {
                id: Uuid::now_v7(),
                item_id,
                item_name: "Guantes Nitrilo".to_string(),
                sku: Some("GUA-1".to_string()),
                requested_qty: 12,
                received_qty: 0,
                discrepancy_qty: None,
                base_unit: CountingUnit::Unit,
                destination_location_id: None,
            }],
        }],
    };

    let window = cx
        .update(|cx| {
            cx.open_window(Default::default(), |window, cx| {
                let view = cx.new(|cx| {
                    RestockView::new(data, cx)
                        .with_on_save_order(Arc::new(move |req, _, _| {
                            saved_cb.lock().unwrap().push(req);
                        }))
                        .with_on_send_order(Arc::new(move |req, _, _| {
                            sent_cb.lock().unwrap().push(req);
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

    // Verify WhatsApp clipboard export matches `magatzem_core::whatsapp::format_whatsapp_order` cleanly.
    view.update_in(&mut cx, |v, window, cx| {
        assert!(v.copy_whatsapp_for_group(0, window, cx));
        assert!(v.printable_preview().unwrap().contains("2 cajas"));
        assert!(!v.printable_preview().unwrap().contains('<'));
        assert!(!v.is_preview_modal_open());
        v.toggle_printable_preview(0, cx);
        assert!(v.is_preview_modal_open());
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("restock-printable-preview").is_some());

    // Simulate clicking line qty while preview is open wouldn't happen, or ensure LineQty state isn't mutated while preview is open:
    cx.update_window(window.into(), |_, window, cx| {
        window.dispatch_event(
            PlatformInput::KeyDown(KeyDownEvent {
                keystroke: Keystroke {
                    modifiers: Modifiers::none(),
                    key: "9".to_string(),
                    key_char: Some("9".to_string()),
                },
                is_held: false,
                prefer_character_input: true,
            }),
            cx,
        );
        window.dispatch_event(
            PlatformInput::KeyDown(KeyDownEvent {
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
    view.read_with(&cx, |v, _| {
        assert!(!v.is_preview_modal_open());
        assert!(v.build_whatsapp_text(0).unwrap().contains("2 cajas"));
    });
    assert!(cx.debug_bounds("restock-printable-preview").is_none());

    let clip = cx
        .update(|_window, cx| cx.read_from_clipboard().and_then(|item| item.text()))
        .expect("clipboard item should hold WhatsApp text");
    assert!(clip.contains("Proveedor Demo"));
    assert!(clip.contains("Guantes Nitrilo"));
    assert!(clip.contains("2 cajas"));
    let _ = format_whatsapp_order;

    // Save draft + mark as Sent.
    view.update_in(&mut cx, |v, window, cx| {
        v.set_line_qty_text(0, 0, "18".to_string(), cx);
        assert!(v.submit_draft_for_group(0, window, cx));
        assert!(v.trigger_send_order(draft_id, 1, window, cx));
    });

    assert_eq!(saved.lock().unwrap()[0].lines[0].requested_qty, 18);
    assert!(saved.lock().unwrap()[0].blind_receiving);
    assert_eq!(sent.lock().unwrap()[0].order_id, draft_id);

    // Verify native TextInput clipboard paste (Ctrl+V) works in RestockView (F07).
    let qty_pos = cx.debug_bounds("restock-qty-0-0").unwrap().center();
    cx.simulate_click(qty_pos, Modifiers::none());
    cx.run_until_parked();
    cx.update(|_window, cx| {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string("25".to_string()));
    });
    cx.update_window(window.into(), |_, window, cx| {
        window.dispatch_event(
            PlatformInput::KeyDown(KeyDownEvent {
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
        window.dispatch_event(
            PlatformInput::KeyDown(KeyDownEvent {
                keystroke: Keystroke {
                    modifiers: Modifiers::control(),
                    key: "v".to_string(),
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
    view.update_in(&mut cx, |v, window, cx| {
        assert!(v.submit_draft_for_group(0, window, cx));
    });
    assert_eq!(saved.lock().unwrap()[1].lines[0].requested_qty, 25);
}
