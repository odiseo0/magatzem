use std::sync::{Arc, Mutex};

use gpui::{
    AppContext, ClipboardItem, Focusable, KeyDownEvent, Keystroke, Modifiers, PlatformInput,
    VisualTestContext,
};
use magatzem_core::{
    AssetStatus, CountingUnit, ItemKind, PermissionGrant, WorkspacePermissions, WorkspaceRole,
};
use magatzem_ui::{
    AppSection, CatalogData, CatalogFocusField, CatalogModal, CatalogSaveItemRequest,
    CatalogSaveLocationRequest, CatalogSaveSupplierRequest, CatalogTab, CatalogView,
    visible_sections,
};
use uuid::Uuid;

fn send_char(cx: &mut VisualTestContext, window: gpui::AnyWindowHandle, ch: &str) {
    cx.update_window(window, |_, window, cx| {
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
    cx.run_until_parked();
}

fn special_key(key: &str, modifiers: Modifiers) -> KeyDownEvent {
    KeyDownEvent {
        keystroke: Keystroke {
            modifiers,
            key: key.to_string(),
            key_char: None,
        },
        is_held: false,
        prefer_character_input: false,
    }
}

#[test]
fn navigation_permissions_isolate_owner_from_integration_and_member() {
    // Integration with all permissions is STILL never Owner, so Admin is hidden.
    let all = WorkspacePermissions::owner_all();
    let owner_tabs = visible_sections(WorkspaceRole::Owner, all, 0);
    assert!(owner_tabs.contains(&AppSection::Admin));
    assert!(owner_tabs.contains(&AppSection::Analytics));

    let integration_tabs = visible_sections(WorkspaceRole::Integration, all, 0);
    assert!(!integration_tabs.contains(&AppSection::Admin));
    assert!(integration_tabs.contains(&AppSection::Analytics));

    let reader_only = WorkspacePermissions {
        inventory_read: PermissionGrant::Granted,
        ..WorkspacePermissions::none()
    };
    let reader_tabs = visible_sections(WorkspaceRole::Member, reader_only, 0);
    assert!(reader_tabs.contains(&AppSection::Dashboard));
    assert!(reader_tabs.contains(&AppSection::Catalog));
    assert!(!reader_tabs.contains(&AppSection::CycleCount));
    assert!(!reader_tabs.contains(&AppSection::Receiving));
    assert!(!reader_tabs.contains(&AppSection::Analytics));
    assert!(!reader_tabs.contains(&AppSection::Admin));
}

#[gpui::test]
async fn catalog_view_discloses_fields_by_item_kind_and_emits_callbacks(
    cx: &mut gpui::TestAppContext,
) {
    let saved_items: Arc<Mutex<Vec<CatalogSaveItemRequest>>> = Arc::new(Mutex::new(Vec::new()));
    let saved_locs: Arc<Mutex<Vec<CatalogSaveLocationRequest>>> =
        Arc::new(Mutex::new(Vec::new()));
    let saved_sups: Arc<Mutex<Vec<CatalogSaveSupplierRequest>>> =
        Arc::new(Mutex::new(Vec::new()));

    let items_cb = Arc::clone(&saved_items);
    let locs_cb = Arc::clone(&saved_locs);
    let sups_cb = Arc::clone(&saved_sups);

    let data = CatalogData {
        role: WorkspaceRole::Owner,
        permissions: WorkspacePermissions::owner_all(),
        items: Vec::new(),
        locations: Vec::new(),
        suppliers: Vec::new(),
    };

    let window = cx
        .update(|cx| {
            cx.open_window(Default::default(), |window, cx| {
                let view = cx.new(|cx| {
                    CatalogView::new(data, cx)
                        .with_on_save_item(Arc::new(move |req, _, _| {
                            items_cb.lock().unwrap().push(req);
                        }))
                        .with_on_save_location(Arc::new(move |req, _, _| {
                            locs_cb.lock().unwrap().push(req);
                        }))
                        .with_on_save_supplier(Arc::new(move |req, _, _| {
                            sups_cb.lock().unwrap().push(req);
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

    // Modals start closed; opening the item modal reveals adaptive fields inside it.
    view.read_with(&cx, |cat, _| assert_eq!(cat.active_modal(), None));
    assert!(cx.debug_bounds("catalog-item-modal").is_none());
    assert!(cx.debug_bounds("fefo-expiry-hint").is_none());
    assert!(cx.debug_bounds("reusable-asset-fields").is_none());

    let new_item_btn = cx.debug_bounds("btn-new-item").unwrap().center();
    cx.simulate_click(new_item_btn, Modifiers::none());
    cx.run_until_parked();
    assert!(cx.debug_bounds("catalog-item-modal").is_some());
    assert!(cx.debug_bounds("fefo-expiry-hint").is_none());
    assert!(cx.debug_bounds("reusable-asset-fields").is_none());

    // Switching to ExpirableConsumable discloses FEFO hint and hides ReusableAsset fields.
    view.update(&mut cx, |cat, cx| {
        assert_eq!(cat.active_modal(), Some(CatalogModal::Item));
        cat.set_item_kind(ItemKind::ExpirableConsumable, cx);
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("fefo-expiry-hint").is_some());
    assert!(cx.debug_bounds("reusable-asset-fields").is_none());

    // Switching to ReusableAsset discloses maintenance fields and attaches photo + UOMs.
    let media_id = Uuid::now_v7();
    view.update(&mut cx, |cat, cx| {
        cat.set_item_kind(ItemKind::ReusableAsset, cx);
        cat.set_focus_field(CatalogFocusField::ItemName, cx);
        assert!(cat.is_text_input_focused());
    });
    cx.run_until_parked();
    for ch in ["B", "o", "m", "b", "a"] {
        send_char(&mut cx, window.into(), ch);
    }
    view.update(&mut cx, |cat, cx| {
        cat.set_focus_field(CatalogFocusField::UomCode, cx);
    });
    cx.run_until_parked();
    for ch in ["C", "J", "2"] {
        send_char(&mut cx, window.into(), ch);
    }
    view.update(&mut cx, |cat, cx| {
        cat.set_focus_field(CatalogFocusField::UomLabel, cx);
    });
    cx.run_until_parked();
    for ch in ["P", "a", "q"] {
        send_char(&mut cx, window.into(), ch);
    }
    view.update(&mut cx, |cat, cx| {
        assert!(cat.add_draft_uom(cx));
        assert_eq!(cat.draft_uoms().len(), 1);
        cat.set_attached_photo(media_id, "bomba.jpg".to_string(), cx);
        cat.set_asset_status(AssetStatus::Operational, cx);
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("fefo-expiry-hint").is_none());
    assert!(cx.debug_bounds("reusable-asset-fields").is_some());

    // Submit item, then open location and supplier modals (including email & notes) and verify payloads.
    view.update_in(&mut cx, |cat, window, cx| {
        assert!(cat.submit_item(window, cx));
        assert_eq!(cat.active_modal(), None);
        cat.open_new_location_modal(cx);
        assert_eq!(cat.active_modal(), Some(CatalogModal::Location));
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("catalog-location-modal").is_some());
    for ch in ["A", "l", "a"] {
        send_char(&mut cx, window.into(), ch);
    }
    view.update(&mut cx, |cat, cx| {
        cat.set_focus_field(CatalogFocusField::LocationCode, cx);
    });
    cx.run_until_parked();
    for ch in ["A", "1"] {
        send_char(&mut cx, window.into(), ch);
    }
    view.update_in(&mut cx, |cat, window, cx| {
        assert!(cat.submit_location(window, cx));
        assert_eq!(cat.active_modal(), None);
        cat.open_new_supplier_modal(cx);
        assert_eq!(cat.active_modal(), Some(CatalogModal::Supplier));
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("catalog-supplier-modal").is_some());
    for ch in ["S", "u", "p"] {
        send_char(&mut cx, window.into(), ch);
    }
    view.update(&mut cx, |cat, cx| {
        cat.set_focus_field(CatalogFocusField::SupplierEmail, cx);
    });
    cx.run_until_parked();
    for ch in ["a", "@", "b", ".", "c"] {
        send_char(&mut cx, window.into(), ch);
    }
    view.update(&mut cx, |cat, cx| {
        cat.set_focus_field(CatalogFocusField::SupplierNotes, cx);
    });
    cx.run_until_parked();
    for ch in ["O", "K"] {
        send_char(&mut cx, window.into(), ch);
    }
    view.update_in(&mut cx, |cat, window, cx| {
        assert!(cat.submit_supplier(window, cx));
        assert_eq!(cat.active_modal(), None);
    });
    cx.run_until_parked();

    {
        let items = saved_items.lock().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].name, "Bomba");
        assert_eq!(items[0].base_unit, CountingUnit::Unit);
        assert_eq!(items[0].item_kind, ItemKind::ReusableAsset);
        assert_eq!(items[0].asset_status, Some(AssetStatus::Operational));
        assert_eq!(items[0].photo_media_id, Some(media_id));
        assert_eq!(items[0].uoms.len(), 1);

        assert_eq!(saved_locs.lock().unwrap().len(), 1);
        let sups = saved_sups.lock().unwrap();
        assert_eq!(sups.len(), 1);
        assert_eq!(sups[0].email.as_deref(), Some("a@b.c"));
        assert_eq!(sups[0].notes.as_deref(), Some("OK"));
    }

    // Verify search resets on tab switch, numeric filter rejects letters, Tab cycles fields,
    // Ctrl+V pastes clipboard text, and restore_failed_submission preserves draft.
    view.update(&mut cx, |cat, cx| {
        cat.set_search_query("filtro", cx);
        cat.set_active_tab(CatalogTab::Locations, cx);
        assert_eq!(cat.search_query(), "");
        cat.open_new_item_modal(cx);
    });
    cx.run_until_parked();
    cx.update(|_window, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string("Mascara".to_string()));
    });
    cx.update_window(window.into(), |_, window, cx| {
        window.dispatch_event(
            PlatformInput::KeyDown(special_key("v", Modifiers::control())),
            cx,
        );
        window.dispatch_event(
            PlatformInput::KeyDown(special_key("tab", Modifiers::none())),
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();
    view.read_with(&cx, |cat, _| {
        assert_eq!(cat.draft_item_name(), "Mascara");
        assert_eq!(cat.focus_field(), CatalogFocusField::ItemSku);
    });

    view.update(&mut cx, |cat, cx| {
        cat.set_focus_field(CatalogFocusField::ItemMinStock, cx);
    });
    cx.run_until_parked();
    for ch in ["a", "b", "7"] {
        send_char(&mut cx, window.into(), ch);
    }
    view.read_with(&cx, |cat, _| {
        assert_eq!(cat.draft_item_min_stock(), "17");
    });

    // Bump par_level from "5" to "50" so par_level >= min_stock ("17") succeeds.
    view.update(&mut cx, |cat, cx| {
        cat.set_focus_field(CatalogFocusField::ItemParLevel, cx);
    });
    cx.run_until_parked();
    send_char(&mut cx, window.into(), "0");

    view.update_in(&mut cx, |cat, window, cx| {
        assert!(cat.submit_item(window, cx));
        assert_eq!(cat.active_modal(), None);
        cat.restore_failed_submission("SKU duplicado".into(), cx);
        assert_eq!(cat.active_modal(), Some(CatalogModal::Item));
        assert_eq!(cat.draft_item_name(), "Mascara");
        assert_eq!(cat.feedback(), Some("SKU duplicado"));
    });
}

#[gpui::test]
async fn catalog_view_sku_copy_button_writes_clipboard(cx: &mut gpui::TestAppContext) {
    let item_id = Uuid::now_v7();
    let data = CatalogData {
        role: WorkspaceRole::Owner,
        permissions: WorkspacePermissions::owner_all(),
        items: vec![magatzem_ui::CatalogItemVm {
            id: item_id,
            sku: Some("GUA-NIT-M".to_string()),
            barcode: None,
            name: "Guantes nitrilo M".to_string(),
            photo_media_id: None,
            item_kind: ItemKind::Consumable,
            category: "EPP".to_string(),
            base_unit: CountingUnit::Box,
            min_stock: 2,
            par_level: 10,
            preferred_supplier_id: None,
            default_location_id: None,
            asset_status: None,
            maintenance_notes: None,
            next_maintenance_date: None,
            version: 1,
            uoms: Vec::new(),
        }],
        locations: Vec::new(),
        suppliers: Vec::new(),
    };

    let window = cx
        .update(|cx| {
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| CatalogView::new(data, cx))
            })
        })
        .await
        .unwrap();
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    cx.run_until_parked();
    let view = window.root(&mut cx).unwrap();

    let copy_sel: &'static str = Box::leak(format!("cat-sku-{item_id}-copy").into_boxed_str());
    let btn = cx
        .debug_bounds(copy_sel)
        .expect("catalog SKU row must render compact copy button")
        .center();
    cx.simulate_click(btn, Modifiers::none());
    cx.run_until_parked();

    let copied = cx.update(|_window, cx| cx.read_from_clipboard().and_then(|c| c.text()));
    assert_eq!(copied.as_deref(), Some("GUA-NIT-M"));
    view.read_with(&cx, |cat, _| {
        assert_eq!(cat.feedback(), Some("SKU copiado: GUA-NIT-M"));
    });
}
