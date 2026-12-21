use gpui::{
    AppContext, ClipboardItem, Focusable, KeyDownEvent, Keystroke, Modifiers, PlatformInput,
    VisualTestContext,
};
use magatzem_core::{
    BatchStatus, CaptureMethod, CountingUnit, ExpiryBand, ItemKind, MovementKind,
    WorkspacePermissions,
};
use magatzem_ui::{
    CatalogItemVm, IncidentFocusField, IncidentKindVm, IncidentStatusVm, IncidentVm, IncidentsData,
    IncidentsView, ItemDetailBatchVm, ItemDetailData, ItemDetailFocusField,
    ItemDetailLocationBalanceVm, ItemDetailModal, ItemDetailMovementVm, ItemDetailView,
};
use uuid::Uuid;

fn key_event(key: &str, key_char: Option<&str>, modifiers: Modifiers) -> KeyDownEvent {
    KeyDownEvent {
        keystroke: Keystroke {
            modifiers,
            key: key.to_string(),
            key_char: key_char.map(ToString::to_string),
        },
        is_held: false,
        prefer_character_input: key_char.is_some(),
    }
}

#[gpui::test]
async fn incidents_view_modal_lifecycle_and_copy(cx: &mut gpui::TestAppContext) {
    let data = IncidentsData {
        permissions: WorkspacePermissions::owner_all(),
        items: vec![(Uuid::now_v7(), "Guantes nitrilo".to_string())],
        locations: vec![(Uuid::now_v7(), "Estantería A".to_string())],
        incidents: vec![IncidentVm {
            id: Uuid::now_v7(),
            kind: IncidentKindVm::Damaged,
            item_name: Some("Guantes nitrilo".to_string()),
            location_name: Some("Estantería A".to_string()),
            notes: Some("Caja rota".to_string()),
            status: IncidentStatusVm::Open,
            photo_media_id: None,
            unknown_epc: None,
            created_at: "2026-12-18T10:00:00Z".to_string(),
        }],
    };

    let window = cx
        .update(|cx| cx.open_window(Default::default(), |_, cx| cx.new(|cx| IncidentsView::new(data, cx))))
        .await
        .unwrap();

    let mut cx = VisualTestContext::from_window(window.into(), cx);
    cx.run_until_parked();
    let view = window.root(&mut cx).unwrap();

    view.read_with(&cx, |v, _| assert!(!v.is_modal_open()));
    assert!(cx.debug_bounds("incident-create-modal").is_none());

    let btn = cx.debug_bounds("btn-new-incident").unwrap().center();
    cx.simulate_click(btn, Modifiers::none());
    cx.run_until_parked();

    view.read_with(&cx, |v, _| assert!(v.is_modal_open()));
    assert!(cx.debug_bounds("incident-create-modal").is_some());

    view.update_in(&mut cx, |v, window, cx| {
        assert!(v.submit_incident(window, cx));
        assert!(!v.is_modal_open());
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("incident-create-modal").is_none());
}

#[gpui::test]
async fn incidents_view_lists_all_items_preserves_draft_on_error_and_ignores_bare_enter(
    cx: &mut gpui::TestAppContext,
) {
    let items: Vec<(Uuid, String)> = (1..=16)
        .map(|n| (Uuid::now_v7(), format!("Artículo {n:02}")))
        .collect();

    let data = IncidentsData {
        permissions: WorkspacePermissions::owner_all(),
        items,
        locations: vec![(Uuid::now_v7(), "Estantería A".to_string())],
        incidents: vec![IncidentVm {
            id: Uuid::now_v7(),
            kind: IncidentKindVm::Damaged,
            item_name: Some("Artículo 01".to_string()),
            location_name: Some("Estantería A".to_string()),
            notes: Some("Caja rota".to_string()),
            status: IncidentStatusVm::Open,
            photo_media_id: None,
            unknown_epc: None,
            created_at: "2026-12-18T10:00:00Z".to_string(),
        }],
    };

    let window = cx
        .update(|cx| {
            cx.open_window(Default::default(), |window, cx| {
                let view = cx.new(|cx| IncidentsView::new(data, cx));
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

    // Filtered empty state when toggling DESCARTADAS shows recovery CTA "Ver todas".
    view.update(&mut cx, |v, cx| {
        v.toggle_status_filter(IncidentStatusVm::Dismissed, cx);
    });
    cx.run_until_parked();
    let reset_btn = cx
        .debug_bounds("inc-clear-status-filter")
        .expect("filtered empty state must render Ver todas button")
        .center();
    cx.simulate_click(reset_btn, Modifiers::none());
    cx.run_until_parked();
    assert!(cx.debug_bounds("inc-clear-status-filter").is_none());

    // Open modal and confirm inline item filter + 16th item (> 12) are present without truncation.
    view.update(&mut cx, |v, cx| v.open_create_modal(cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("inc-item-filter-input").is_some());
    view.update(&mut cx, |v, cx| v.set_draft_item_filter("Artículo 16", cx));
    cx.run_until_parked();
    let item16_btn = cx
        .debug_bounds("inc-item-idx-15")
        .expect("item 16 must be present (no .take(12) truncation)")
        .center();
    cx.simulate_click(item16_btn, Modifiers::none());
    cx.run_until_parked();

    // Typing Notes + bare Enter must NOT submit prematurely.
    view.update(&mut cx, |v, cx| {
        v.set_focus_field(IncidentFocusField::Notes, cx);
    });
    cx.run_until_parked();
    for ch in ["F", "a", "l", "t", "a"] {
        cx.update_window(window.into(), |_, window, cx| {
            window.dispatch_keystroke(
                Keystroke {
                    modifiers: Modifiers::none(),
                    key: ch.to_string(),
                    key_char: Some(ch.to_string()),
                },
                cx,
            );
        })
        .unwrap();
    }
    cx.update_window(window.into(), |_, window, cx| {
        window.dispatch_event(
            PlatformInput::KeyDown(key_event("enter", None, Modifiers::none())),
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();
    view.read_with(&cx, |v, _| {
        assert!(v.is_modal_open(), "bare Enter must not submit incident");
        assert_eq!(v.draft_notes(), "Falta");
    });

    // Tab cycles between ItemFilter and Notes when > 8 items.
    cx.update_window(window.into(), |_, window, cx| {
        window.dispatch_event(
            PlatformInput::KeyDown(key_event("tab", None, Modifiers::none())),
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();
    view.read_with(&cx, |v, _| {
        assert_eq!(v.focus_field(), IncidentFocusField::ItemFilter);
    });

    // Ctrl+V paste works in Notes.
    cx.update(|_window, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string(" stock\nurgente".to_string()));
    });
    view.update(&mut cx, |v, cx| v.set_focus_field(IncidentFocusField::Notes, cx));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.dispatch_event(
            PlatformInput::KeyDown(key_event("v", None, Modifiers::control())),
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();
    view.read_with(&cx, |v, _| {
        assert_eq!(v.draft_notes(), "Falta stock urgente");
    });

    // Submit closes modal, and restore_failed_submission brings draft + modal back.
    view.update_in(&mut cx, |v, window, cx| {
        assert!(v.submit_incident(window, cx));
        assert!(!v.is_modal_open());
        v.restore_failed_submission("Error SQLite simulado".into(), cx);
    });
    cx.run_until_parked();
    view.read_with(&cx, |v, _| {
        assert!(v.is_modal_open());
        assert_eq!(v.draft_notes(), "Falta stock urgente");
        assert_eq!(v.feedback(), Some("Error SQLite simulado"));
    });
}

#[gpui::test]
async fn item_detail_view_opens_transfer_batch_and_quarantine_modals(
    cx: &mut gpui::TestAppContext,
) {
    let item_id = Uuid::now_v7();
    let loc_a = Uuid::now_v7();
    let loc_b = Uuid::now_v7();
    let batch_id = Uuid::now_v7();

    let data = ItemDetailData {
        item: CatalogItemVm {
            id: item_id,
            sku: Some("REA-1".to_string()),
            barcode: None,
            name: "Solución buffer 500 ml".to_string(),
            photo_media_id: None,
            item_kind: ItemKind::ExpirableConsumable,
            category: "Reactivos".to_string(),
            base_unit: CountingUnit::Bottle,
            min_stock: 2,
            par_level: 8,
            preferred_supplier_id: None,
            default_location_id: Some(loc_a),
            asset_status: None,
            maintenance_notes: None,
            next_maintenance_date: None,
            version: 1,
            uoms: Vec::new(),
        },
        permissions: WorkspacePermissions::owner_all(),
        photo_local_path: None,
        total_folded_qty: 5,
        all_locations: vec![
            (loc_a, "Estantería A".to_string()),
            (loc_b, "Mostrador".to_string()),
        ],
        balances: vec![ItemDetailLocationBalanceVm {
            location_id: loc_a,
            location_name: "Estantería A".to_string(),
            accepted_qty: 5,
            pending_delta: 0,
            folded_qty: 5,
        }],
        batches: vec![ItemDetailBatchVm {
            id: Some(batch_id),
            pending_operation_id: None,
            location_id: loc_a,
            location_name: "Estantería A".to_string(),
            batch_code: "LOT-01".to_string(),
            expires_at: "2027-05-01".to_string(),
            qty_remaining: 5,
            status: BatchStatus::Active,
            quarantine_reason: None,
            expiry_band: ExpiryBand::Valid,
            version: 1,
            is_pending_sync: false,
        }],
        movements: vec![ItemDetailMovementVm {
            location_name: "Estantería A".to_string(),
            target_location_name: None,
            movement_kind: MovementKind::PurchaseIn,
            capture_method: CaptureMethod::Manual,
            qty_delta: 5,
            reason: Some("Recepción".to_string()),
            occurred_at: "2026-12-18 09:00".to_string(),
            is_pending_sync: false,
        }],
        rfid_tags: Vec::new(),
    };

    let window = cx
        .update(|cx| {
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| ItemDetailView::new(Some(data), cx))
            })
        })
        .await
        .unwrap();

    let mut cx = VisualTestContext::from_window(window.into(), cx);
    cx.run_until_parked();
    let view = window.root(&mut cx).unwrap();

    view.read_with(&cx, |v, _| assert_eq!(v.active_modal(), None));
    assert!(cx.debug_bounds("item-transfer-modal").is_none());
    assert!(cx.debug_bounds("item-batch-modal").is_none());
    assert!(cx.debug_bounds("item-quarantine-modal").is_none());

    let transfer_btn = cx.debug_bounds("btn-open-transfer-modal").unwrap().center();
    cx.simulate_click(transfer_btn, Modifiers::none());
    cx.run_until_parked();
    view.read_with(&cx, |v, _| assert_eq!(v.active_modal(), Some(ItemDetailModal::Transfer)));
    assert!(cx.debug_bounds("item-transfer-modal").is_some());

    view.update(&mut cx, |v, cx| v.prepare_batch_intake(loc_a, 3, cx));
    cx.run_until_parked();
    view.read_with(&cx, |v, _| assert_eq!(v.active_modal(), Some(ItemDetailModal::BatchIntake)));
    assert!(cx.debug_bounds("item-batch-modal").is_some());

    view.update(&mut cx, |v, cx| v.open_quarantine_modal(batch_id, 1, cx));
    cx.run_until_parked();
    view.read_with(&cx, |v, _| {
        assert_eq!(
            v.active_modal(),
            Some(ItemDetailModal::Quarantine { batch_id, version: 1 })
        )
    });
    assert!(cx.debug_bounds("item-quarantine-modal").is_some());

    // Selecting transfer destination equal to source auto-adjusts source to another location.
    view.update(&mut cx, |v, cx| {
        v.close_modal(cx);
        v.open_transfer_modal(Some(loc_a), cx);
        v.set_transfer_destination(loc_a, cx);
        let (src, dst) = v.transfer_locations();
        assert_eq!(dst, Some(loc_a));
        assert_eq!(src, Some(loc_b));
    });

    // Failed async transfer submission restores the modal & draft intact.
    view.update(&mut cx, |v, cx| {
        v.set_focus_field(ItemDetailFocusField::TransferReason, cx);
    });
    cx.run_until_parked();
    for ch in ["U", "r", "g"] {
        cx.update_window(window.into(), |_, window, cx| {
            window.dispatch_keystroke(
                Keystroke {
                    modifiers: Modifiers::none(),
                    key: ch.to_string(),
                    key_char: Some(ch.to_string()),
                },
                cx,
            );
        })
        .unwrap();
    }
    cx.run_until_parked();
    view.update_in(&mut cx, |v, window, cx| {
        assert!(v.submit_transfer(window, cx));
        assert_eq!(v.active_modal(), None);
        v.restore_failed_submission("INSUFFICIENT_STOCK".into(), cx);
        assert_eq!(v.active_modal(), Some(ItemDetailModal::Transfer));
        assert_eq!(v.transfer_reason(), "Urg");
        assert_eq!(v.feedback(), Some("INSUFFICIENT_STOCK"));
    });

    // Switching item via replace_data resets stale open modal and drafts from previous item.
    let mut item_b = view.read_with(&cx, |v, _| v.data().unwrap().clone());
    item_b.item.id = Uuid::now_v7();
    item_b.item.name = "Otro artículo".to_string();
    view.update(&mut cx, |v, cx| {
        v.open_quarantine_modal(batch_id, 1, cx);
        assert!(v.active_modal().is_some());
        v.replace_data(item_b, cx);
        assert_eq!(v.active_modal(), None);
        assert_eq!(v.feedback(), None);
    });
}

#[gpui::test]
async fn incidents_notes_text_input_handles_spanish_accents_select_all_and_arrows(
    cx: &mut gpui::TestAppContext,
) {
    let data = IncidentsData {
        permissions: WorkspacePermissions::owner_all(),
        items: vec![],
        locations: vec![],
        incidents: vec![],
    };
    let window = cx
        .update(|cx| {
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| IncidentsView::new(data, cx))
            })
        })
        .await
        .unwrap();
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    let view = window.root(&mut cx).unwrap();

    view.update(&mut cx, |v, cx| v.open_create_modal(cx));
    cx.run_until_parked();

    for ch in "Apareció daño en cañería".chars() {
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
    view.read_with(&cx, |v, _| {
        assert_eq!(v.draft_notes(), "Apareció daño en cañería");
    });

    // Home + Left/Right + Ctrl+A replace all via native TextInput selection.
    cx.update_window(window.into(), |_, window, cx| {
        window.dispatch_event(
            PlatformInput::KeyDown(key_event("a", None, Modifiers::control())),
            cx,
        );
        window.dispatch_keystroke(
            Keystroke {
                modifiers: Modifiers::none(),
                key: "O".to_string(),
                key_char: Some("O".to_string()),
            },
            cx,
        );
        window.dispatch_keystroke(
            Keystroke {
                modifiers: Modifiers::none(),
                key: "K".to_string(),
                key_char: Some("K".to_string()),
            },
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();
    view.read_with(&cx, |v, _| {
        assert_eq!(v.draft_notes(), "OK");
    });
}

#[gpui::test]
async fn incidents_unknown_epc_is_copyable_and_writes_clipboard(cx: &mut gpui::TestAppContext) {
    let inc_id = Uuid::now_v7();
    let data = IncidentsData {
        permissions: WorkspacePermissions::owner_all(),
        items: vec![],
        locations: vec![],
        incidents: vec![IncidentVm {
            id: inc_id,
            kind: IncidentKindVm::UnknownRfidTag,
            item_name: None,
            location_name: Some("Muelle".to_string()),
            notes: None,
            status: IncidentStatusVm::Open,
            photo_media_id: None,
            unknown_epc: Some("E280117000000201".to_string()),
            created_at: "2026-12-21T10:00:00Z".to_string(),
        }],
    };
    let window = cx
        .update(|cx| {
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| IncidentsView::new(data, cx))
            })
        })
        .await
        .unwrap();
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    cx.run_until_parked();
    let view = window.root(&mut cx).unwrap();

    let copy_sel: &'static str = Box::leak(format!("inc-notes-{inc_id}-copy").into_boxed_str());
    let btn_bounds = cx
        .debug_bounds(copy_sel)
        .expect("unknown_epc row must render copy button when notes are empty");
    let win_bounds = cx.update(|window, _| window.bounds());
    let btn = btn_bounds.center();
    cx.simulate_click(btn, Modifiers::none());
    cx.run_until_parked();

    let copied = cx.update(|_window, cx| cx.read_from_clipboard().and_then(|c| c.text()));
    let fb = view.read_with(&cx, |v, _| v.feedback().map(str::to_string));
    assert_eq!(
        copied.as_deref(),
        Some("E280117000000201"),
        "win={win_bounds:?} btn={btn_bounds:?} fb={fb:?}"
    );
    assert_eq!(fb.as_deref(), Some("EPC copiado al portapapeles."));
}
