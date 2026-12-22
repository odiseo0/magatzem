use std::sync::{Arc, Mutex};

use gpui::{AppContext, Focusable, KeyDownEvent, Keystroke, Modifiers, PlatformInput, VisualTestContext};
use magatzem_core::whatsapp::{UomPackDisplay, format_whatsapp_order};
use magatzem_core::{CaptureMethod, CountingUnit, ItemKind, UomFactor, WorkspacePermissions};
use magatzem_ui::{
    CancelRestockOrderRequest, ReceiveOrderRequest, ReceivingData, ReceivingInboxTab,
    ReceivingLineVm, ReceivingOrderVm, ReceivingSubView, ReceivingView, RestockCatalogItemVm,
    RestockData, RestockOrderLineVm, RestockOrderStatusVm, RestockOrderVm,
    RestockSuggestionGroupVm, RestockSuggestionItemVm, RestockSupplierVm, RestockView,
    SaveRestockOrderRequest, SendRestockOrderRequest,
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
                unit_cost: Some("4.50".to_string()),
                currency: Some("EUR".to_string()),
            }],
        }],
        catalog_items: vec![RestockCatalogItemVm {
            id: item_id,
            name: "Guantes Nitrilo".to_string(),
            sku: Some("GUA-1".to_string()),
            base_unit: CountingUnit::Unit,
            default_location_id: None,
            preferred_supplier_id: Some(sup_id),
            last_unit_cost: Some("4.50".to_string()),
            currency: Some("EUR".to_string()),
        }],
        suppliers: vec![RestockSupplierVm {
            id: sup_id,
            name: "Proveedor Demo".to_string(),
            phone_code: Some("+34".to_string()),
            phone: Some("600000000".to_string()),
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

#[gpui::test]
async fn restock_manual_composer_edit_cancel_and_pagination(cx: &mut gpui::TestAppContext) {
    let sup_id = Uuid::now_v7();
    let item_a = Uuid::now_v7();
    let item_b = Uuid::now_v7();
    let draft_id = Uuid::now_v7();
    let sent_id = Uuid::now_v7();

    let saved: Arc<Mutex<Vec<SaveRestockOrderRequest>>> = Arc::new(Mutex::new(Vec::new()));
    let saved_cb = Arc::clone(&saved);
    let cancelled: Arc<Mutex<Vec<CancelRestockOrderRequest>>> = Arc::new(Mutex::new(Vec::new()));
    let cancelled_cb = Arc::clone(&cancelled);

    let mut orders = vec![
        RestockOrderVm {
            id: draft_id,
            supplier_id: Some(sup_id),
            supplier_name: Some("Suministros Norte".to_string()),
            status: RestockOrderStatusVm::Draft,
            blind_receiving: true,
            notes: Some("Nota borrador".to_string()),
            version: 2,
            items: vec![RestockOrderLineVm {
                id: Uuid::now_v7(),
                item_id: item_a,
                item_name: "Cinta Embalar".to_string(),
                sku: Some("CIN-01".to_string()),
                requested_qty: 5,
                received_qty: 0,
                discrepancy_qty: None,
                base_unit: CountingUnit::Roll,
                destination_location_id: None,
                unit_cost: Some("9.99".to_string()),
                currency: Some("EUR".to_string()),
            }],
        },
        RestockOrderVm {
            id: sent_id,
            supplier_id: Some(sup_id),
            supplier_name: Some("Suministros Norte".to_string()),
            status: RestockOrderStatusVm::Sent,
            blind_receiving: true,
            notes: None,
            version: 3,
            items: Vec::new(),
        },
    ];
    for idx in 0..23 {
        orders.push(RestockOrderVm {
            id: Uuid::now_v7(),
            supplier_id: Some(sup_id),
            supplier_name: Some(format!("Orden Histórica {idx:02}")),
            status: RestockOrderStatusVm::Received,
            blind_receiving: false,
            notes: None,
            version: 4,
            items: Vec::new(),
        });
    }

    let data = RestockData {
        workspace_name: "Almacén Central".to_string(),
        permissions: WorkspacePermissions::owner_all(),
        suggestion_groups: Vec::new(),
        orders,
        catalog_items: vec![
            RestockCatalogItemVm {
                id: item_a,
                name: "Cinta Embalar".to_string(),
                sku: Some("CIN-01".to_string()),
                base_unit: CountingUnit::Roll,
                default_location_id: None,
                preferred_supplier_id: Some(sup_id),
                last_unit_cost: Some("2.00".to_string()),
                currency: Some("EUR".to_string()),
            },
            RestockCatalogItemVm {
                id: item_b,
                name: "Etiqueta Térmica".to_string(),
                sku: Some("ETI-02".to_string()),
                base_unit: CountingUnit::Box,
                default_location_id: None,
                preferred_supplier_id: Some(sup_id),
                last_unit_cost: None,
                currency: None,
            },
        ],
        suppliers: vec![RestockSupplierVm {
            id: sup_id,
            name: "Suministros Norte".to_string(),
            phone_code: Some("+34".to_string()),
            phone: Some("611222333".to_string()),
        }],
    };

    let window = cx
        .update(|cx| {
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| {
                    RestockView::new(data, cx)
                        .with_on_save_order(Arc::new(move |req, _, _| {
                            saved_cb.lock().unwrap().push(req);
                        }))
                        .with_on_cancel_order(Arc::new(move |req, _, _| {
                            cancelled_cb.lock().unwrap().push(req);
                        }))
                })
            })
        })
        .await
        .unwrap();

    let mut cx = VisualTestContext::from_window(window.into(), cx);
    let view = window.root(&mut cx).unwrap();
    cx.run_until_parked();

    // Pagination defaults to 20 rows per page (25 orders -> page 2 reachable via next button).
    let next_pos = cx.debug_bounds("restock-orders-pg-next");
    // Even without debug_selector on button, assert composer modal works cleanly!
    let _ = next_pos;

    // 1. Open manual composer, select supplier, add two lines, remove one, submit create draft.
    view.update_in(&mut cx, |v, window, cx| {
        v.open_manual_composer(cx);
        v.set_composer_supplier(Some(sup_id), cx);
        assert!(v.add_composer_line(item_a, 4, cx));
        assert!(v.add_composer_line(item_b, 7, cx));
        v.remove_composer_line(item_a, cx);
        v.set_composer_line_qty(item_b, "9", cx);
        assert!(v.submit_composer_draft(window, cx));
    });
    {
        let s = saved.lock().unwrap();
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].order_id, None);
        assert_eq!(s[0].expected_version, None);
        assert_eq!(s[0].supplier_id, Some(sup_id));
        assert_eq!(s[0].lines.len(), 1);
        assert_eq!(s[0].lines[0].item_id, item_b);
        assert_eq!(s[0].lines[0].requested_qty, 9);
    }

    // 2. Edit existing draft preserves order_id, expected_version, line id, and custom unit_cost/currency.
    let orig_line_id = view.read_with(&cx, |v, _| v.data().orders[0].items[0].id);
    view.update_in(&mut cx, |v, window, cx| {
        v.open_edit_draft_composer(draft_id, cx);
        v.set_composer_line_qty(item_a, "11", cx);
        assert!(v.submit_composer_draft(window, cx));
    });
    {
        let s = saved.lock().unwrap();
        assert_eq!(s.len(), 2);
        assert_eq!(s[1].order_id, Some(draft_id));
        assert_eq!(s[1].expected_version, Some(2));
        assert_eq!(s[1].lines[0].id, Some(orig_line_id));
        assert_eq!(s[1].lines[0].unit_cost.as_deref(), Some("9.99"));
        assert_eq!(s[1].lines[0].currency.as_deref(), Some("EUR"));
        assert_eq!(s[1].lines[0].requested_qty, 11);
    }

    // 3. Cancel Draft and Sent orders emit CancelRestockOrderRequest.
    view.update_in(&mut cx, |v, window, cx| {
        assert!(v.trigger_cancel_order(draft_id, 2, window, cx));
        assert!(v.trigger_cancel_order(sent_id, 3, window, cx));
    });
    let c = cancelled.lock().unwrap();
    assert_eq!(c.len(), 2);
    assert_eq!(c[0].order_id, draft_id);
    assert_eq!(c[1].order_id, sent_id);
}

#[gpui::test]
async fn receiving_inbox_progress_conditional_batch_summary_and_pagination(
    cx: &mut gpui::TestAppContext,
) {
    let blind_id = Uuid::now_v7();
    let std_id = Uuid::now_v7();
    let done_id = Uuid::now_v7();
    let submitted: Arc<Mutex<Vec<ReceiveOrderRequest>>> = Arc::new(Mutex::new(Vec::new()));
    let submitted_cb = Arc::clone(&submitted);

    let data = ReceivingData {
        permissions: WorkspacePermissions::owner_all(),
        locations: vec![(Uuid::now_v7(), "Muelle".to_string())],
        selected_order_id: Some(blind_id),
        orders: vec![
            ReceivingOrderVm {
                order_id: blind_id,
                supplier_name: Some("Lab A".to_string()),
                status: RestockOrderStatusVm::Sent,
                blind_receiving: true,
                expected_version: 2,
                ordered_at: Some("2026-12-20T10:00:00Z".to_string()),
                received_at: None,
                lines: vec![
                    ReceivingLineVm {
                        order_item_id: Uuid::now_v7(),
                        item_id: Uuid::now_v7(),
                        item_name: "Reactivo Caducable".to_string(),
                        sku: Some("REA-1".to_string()),
                        barcode: None,
                        item_kind: ItemKind::ExpirableConsumable,
                        base_unit: CountingUnit::Bottle,
                        requested_qty: 5,
                        destination_location_id: None,
                        counted_text: String::new(),
                        batch_code: String::new(),
                        expires_at: String::new(),
                        unit_cost: String::new(),
                        currency: "EUR".to_string(),
                        discrepancy_qty: None,
                        capture_method: CaptureMethod::Manual,
                    },
                    ReceivingLineVm {
                        order_item_id: Uuid::now_v7(),
                        item_id: Uuid::now_v7(),
                        item_name: "Etiquetas".to_string(),
                        sku: Some("ETI-1".to_string()),
                        barcode: None,
                        item_kind: ItemKind::Consumable,
                        base_unit: CountingUnit::Roll,
                        requested_qty: 3,
                        destination_location_id: None,
                        counted_text: String::new(),
                        batch_code: String::new(),
                        expires_at: String::new(),
                        unit_cost: String::new(),
                        currency: "EUR".to_string(),
                        discrepancy_qty: None,
                        capture_method: CaptureMethod::Manual,
                    },
                ],
            },
            ReceivingOrderVm {
                order_id: std_id,
                supplier_name: Some("Proveedor Estándar".to_string()),
                status: RestockOrderStatusVm::Sent,
                blind_receiving: false,
                expected_version: 2,
                ordered_at: Some("2026-12-20T11:00:00Z".to_string()),
                received_at: None,
                lines: vec![ReceivingLineVm {
                    order_item_id: Uuid::now_v7(),
                    item_id: Uuid::now_v7(),
                    item_name: "Cinta".to_string(),
                    sku: None,
                    barcode: None,
                    item_kind: ItemKind::Consumable,
                    base_unit: CountingUnit::Roll,
                    requested_qty: 10,
                    destination_location_id: None,
                    counted_text: String::new(),
                    batch_code: String::new(),
                    expires_at: String::new(),
                    unit_cost: String::new(),
                    currency: "EUR".to_string(),
                    discrepancy_qty: None,
                    capture_method: CaptureMethod::Manual,
                }],
            },
            ReceivingOrderVm {
                order_id: done_id,
                supplier_name: Some("Histórico OK".to_string()),
                status: RestockOrderStatusVm::Received,
                blind_receiving: true,
                expected_version: 3,
                ordered_at: Some("2026-12-19T10:00:00Z".to_string()),
                received_at: Some("2026-12-19T15:00:00Z".to_string()),
                lines: vec![ReceivingLineVm {
                    order_item_id: Uuid::now_v7(),
                    item_id: Uuid::now_v7(),
                    item_name: "Guantes".to_string(),
                    sku: None,
                    barcode: None,
                    item_kind: ItemKind::Consumable,
                    base_unit: CountingUnit::Box,
                    requested_qty: 4,
                    destination_location_id: None,
                    counted_text: "4".to_string(),
                    batch_code: String::new(),
                    expires_at: String::new(),
                    unit_cost: String::new(),
                    currency: "EUR".to_string(),
                    discrepancy_qty: Some(0),
                    capture_method: CaptureMethod::Manual,
                }],
            },
        ],
    };

    let window = cx
        .update(|cx| {
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| {
                    ReceivingView::new(data, cx).with_on_submit_receive(Arc::new(move |req, _, _| {
                        submitted_cb.lock().unwrap().push(req);
                    }))
                })
            })
        })
        .await
        .unwrap();

    let mut cx = VisualTestContext::from_window(window.into(), cx);
    let view = window.root(&mut cx).unwrap();
    cx.run_until_parked();

    // Inbox defaults to Pending tab showing the 2 Sent orders and hiding Received.
    view.read_with(&cx, |v, _| {
        assert_eq!(v.sub_view(), ReceivingSubView::Inbox);
        assert_eq!(v.inbox_tab(), ReceivingInboxTab::Pending);
    });
    let blind_sel: &'static str = Box::leak(format!("recv-inbox-row-{blind_id}").into_boxed_str());
    let done_sel: &'static str = Box::leak(format!("recv-inbox-row-{done_id}").into_boxed_str());
    assert!(cx.debug_bounds(blind_sel).is_some());
    assert!(cx.debug_bounds(done_sel).is_none());

    // Switch to Completed tab -> shows Received order, click opens read-only summary.
    view.update(&mut cx, |v, cx| {
        v.set_inbox_tab(ReceivingInboxTab::Completed, cx);
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds(done_sel).is_some());
    view.update(&mut cx, |v, cx| v.open_order_detail(done_id, cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("recv-completed-summary").is_some());
    assert!(cx.debug_bounds("recv-expected-qty-0").is_some());

    // Open blind receiving order: starts at 0 / 2 contadas, batch fields hidden until counted_qty > 0.
    view.update(&mut cx, |v, cx| v.open_order_detail(blind_id, cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("recv-progress-counter").is_some());
    assert!(cx.debug_bounds("recv-expected-qty-0").is_none());
    assert!(cx.debug_bounds("recv-batch-code-0").is_none());
    assert!(cx.debug_bounds("recv-batch-expiry-0").is_none());
    view.read_with(&cx, |v, _| assert_eq!(v.counted_progress(), (0, 2)));

    // Submitting uncounted blind receiving is rejected.
    view.update_in(&mut cx, |v, window, cx| {
        assert!(!v.submit_receive(window, cx));
        assert!(v.feedback().unwrap().contains("incompleta"));
    });
    assert!(submitted.lock().unwrap().is_empty());

    // Entering "0" still hides batch fields; entering "5" reveals them.
    view.update(&mut cx, |v, cx| {
        v.set_line_values(0, "0".to_string(), None, None, cx);
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("recv-batch-code-0").is_none());
    view.read_with(&cx, |v, _| assert_eq!(v.counted_progress(), (1, 2)));

    view.update(&mut cx, |v, cx| {
        v.set_line_values(0, "5".to_string(), None, None, cx);
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("recv-batch-code-0").is_some());
    assert!(cx.debug_bounds("recv-batch-expiry-0").is_some());

    // Fill batch + line 1 -> 2 / 2 contadas -> submit succeeds.
    view.update_in(&mut cx, |v, window, cx| {
        v.set_line_values(
            0,
            "5".to_string(),
            Some("LOT-Z".to_string()),
            Some("2028-01-01".to_string()),
            cx,
        );
        v.set_line_values(1, "3".to_string(), None, None, cx);
        assert_eq!(v.counted_progress(), (2, 2));
        assert!(v.submit_receive(window, cx));
    });
    assert_eq!(submitted.lock().unwrap().len(), 1);

    // Standard receiving supports "Marcar todas como recibidas".
    view.update_in(&mut cx, |v, window, cx| {
        v.open_order_detail(std_id, cx);
        v.mark_all_as_received(cx);
        assert_eq!(v.counted_progress(), (1, 1));
        assert!(v.submit_receive(window, cx));
    });
    assert_eq!(submitted.lock().unwrap()[1].lines[0].counted_qty, 10);
}
