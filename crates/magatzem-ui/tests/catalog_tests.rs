use std::sync::{Arc, Mutex};

use gpui::{
    AppContext, Focusable, KeyDownEvent, Keystroke, Modifiers, PlatformInput, VisualTestContext,
};
use magatzem_core::{
    AssetStatus, CountingUnit, ItemKind, PermissionGrant, WorkspacePermissions, WorkspaceRole,
};
use magatzem_ui::{
    AppSection, CatalogData, CatalogFocusField, CatalogSaveItemRequest,
    CatalogSaveLocationRequest, CatalogSaveSupplierRequest, CatalogTab, CatalogView,
    visible_sections,
};
use uuid::Uuid;

fn char_key(ch: &str) -> KeyDownEvent {
    KeyDownEvent {
        keystroke: Keystroke {
            modifiers: Modifiers::none(),
            key: ch.to_string(),
            key_char: Some(ch.to_string()),
        },
        is_held: false,
        prefer_character_input: true,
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

    // Default Consumable hides both FEFO hint and ReusableAsset fields.
    assert!(cx.debug_bounds("fefo-expiry-hint").is_none());
    assert!(cx.debug_bounds("reusable-asset-fields").is_none());

    // Switching to ExpirableConsumable discloses FEFO hint and hides ReusableAsset fields.
    view.update(&mut cx, |cat, cx| {
        cat.set_item_kind(ItemKind::ExpirableConsumable, cx);
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("fefo-expiry-hint").is_some());
    assert!(cx.debug_bounds("reusable-asset-fields").is_none());

    // Switching to ReusableAsset discloses maintenance fields and attaches photo + UOMs.
    let media_id = Uuid::now_v7();
    view.update(&mut cx, |cat, cx| {
        cat.set_item_kind(ItemKind::ReusableAsset, cx);
        assert!(cat.focus_field() == CatalogFocusField::None);
        cat.set_focus_field(CatalogFocusField::ItemName, cx);
        assert!(cat.is_text_input_focused());
    });
    for ch in ["B", "o", "m", "b", "a"] {
        cx.update_window(window.into(), |_, window, cx| {
            window.dispatch_event(PlatformInput::KeyDown(char_key(ch)), cx);
        })
        .unwrap();
    }
    view.update(&mut cx, |cat, cx| {
        cat.set_focus_field(CatalogFocusField::UomCode, cx);
    });
    for ch in ["C", "J", "2"] {
        cx.update_window(window.into(), |_, window, cx| {
            window.dispatch_event(PlatformInput::KeyDown(char_key(ch)), cx);
        })
        .unwrap();
    }
    view.update(&mut cx, |cat, cx| {
        cat.set_focus_field(CatalogFocusField::UomLabel, cx);
    });
    for ch in ["P", "a", "q"] {
        cx.update_window(window.into(), |_, window, cx| {
            window.dispatch_event(PlatformInput::KeyDown(char_key(ch)), cx);
        })
        .unwrap();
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

    // Submit item, location, and supplier and verify callback payloads.
    view.update_in(&mut cx, |cat, window, cx| {
        assert!(cat.submit_item(window, cx));
        cat.set_active_tab(CatalogTab::Locations, cx);
        cat.set_focus_field(CatalogFocusField::LocationName, cx);
    });
    for ch in ["A", "l", "a"] {
        cx.update_window(window.into(), |_, window, cx| {
            window.dispatch_event(PlatformInput::KeyDown(char_key(ch)), cx);
        })
        .unwrap();
    }
    view.update(&mut cx, |cat, cx| {
        cat.set_focus_field(CatalogFocusField::LocationCode, cx);
    });
    for ch in ["A", "1"] {
        cx.update_window(window.into(), |_, window, cx| {
            window.dispatch_event(PlatformInput::KeyDown(char_key(ch)), cx);
        })
        .unwrap();
    }
    view.update_in(&mut cx, |cat, window, cx| {
        assert!(cat.submit_location(window, cx));
        cat.set_active_tab(CatalogTab::Suppliers, cx);
        cat.set_focus_field(CatalogFocusField::SupplierName, cx);
    });
    for ch in ["S", "u", "p"] {
        cx.update_window(window.into(), |_, window, cx| {
            window.dispatch_event(PlatformInput::KeyDown(char_key(ch)), cx);
        })
        .unwrap();
    }
    view.update_in(&mut cx, |cat, window, cx| {
        assert!(cat.submit_supplier(window, cx));
    });
    cx.run_until_parked();

    let items = saved_items.lock().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].name, "Bomba");
    assert_eq!(items[0].base_unit, CountingUnit::Unit);
    assert_eq!(items[0].item_kind, ItemKind::ReusableAsset);
    assert_eq!(items[0].asset_status, Some(AssetStatus::Operational));
    assert_eq!(items[0].photo_media_id, Some(media_id));
    assert_eq!(items[0].uoms.len(), 1);

    assert_eq!(saved_locs.lock().unwrap().len(), 1);
    assert_eq!(saved_sups.lock().unwrap().len(), 1);
}
