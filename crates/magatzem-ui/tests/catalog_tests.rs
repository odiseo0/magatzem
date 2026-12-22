use std::sync::{Arc, Mutex};

use gpui::{
    AppContext, ClipboardItem, Focusable, KeyDownEvent, Keystroke, Modifiers, PlatformInput,
    VisualTestContext,
};
use magatzem_core::{
    AssetStatus, CountingUnit, ItemKind, LocationType, PermissionGrant, WorkspacePermissions,
    WorkspaceRole, ean13_check_digit,
};
use magatzem_ui::{
    AppSection, CatalogCategoryVm, CatalogData, CatalogFocusField, CatalogLocationVm,
    CatalogModal, CatalogSaveCategoryRequest, CatalogSaveItemRequest, CatalogSaveLocationRequest,
    CatalogSaveSupplierRequest, CatalogTab, CatalogView, ItemWizardStep, visible_sections,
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
        default_currency: "EUR".to_string(),
        items: Vec::new(),
        categories: Vec::new(),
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

    // Switching to ExpirableConsumable discloses FEFO hint on Step 3 and hides ReusableAsset fields.
    view.update(&mut cx, |cat, cx| {
        assert_eq!(cat.active_modal(), Some(CatalogModal::Item));
        cat.set_item_kind(ItemKind::ExpirableConsumable, cx);
        cat.set_item_wizard_step(ItemWizardStep::RulesMediaAndUom, cx);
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
        default_currency: "EUR".to_string(),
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
            ordering_cost: None,
            holding_cost_annual: None,
            last_unit_cost: None,
            last_sale_price: None,
            currency: None,
            version: 1,
            uoms: Vec::new(),
        }],
        categories: Vec::new(),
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

#[gpui::test]
async fn t12_catalog_categories_tab_and_item_combobox(cx: &mut gpui::TestAppContext) {
    let cat_id = Uuid::now_v7();
    let saved_cats: Arc<Mutex<Vec<CatalogSaveCategoryRequest>>> = Arc::new(Mutex::new(Vec::new()));
    let saved_cats_cb = Arc::clone(&saved_cats);

    let data = CatalogData {
        role: WorkspaceRole::Owner,
        permissions: WorkspacePermissions::owner_all(),
        default_currency: "EUR".to_string(),
        items: Vec::new(),
        categories: vec![CatalogCategoryVm {
            id: cat_id,
            name: "Protección".to_string(),
            version: 1,
        }],
        locations: Vec::new(),
        suppliers: Vec::new(),
    };

    let window = cx
        .update(|cx| {
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| {
                    CatalogView::new(data, cx).with_on_save_category(Arc::new(move |req, _, _| {
                        saved_cats_cb.lock().unwrap().push(req);
                    }))
                })
            })
        })
        .await
        .unwrap();
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    let view = window.root(&mut cx).unwrap();
    cx.run_until_parked();

    // Switch to Categories tab, create a new category, then rename existing one.
    view.update(&mut cx, |cat, cx| {
        cat.set_active_tab(CatalogTab::Categories, cx);
        cat.open_new_category_modal(cx);
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("catalog-category-modal").is_some());
    for ch in ["F", "a", "r", "m", "a", "c", "i", "a"] {
        send_char(&mut cx, window.into(), ch);
    }
    view.update_in(&mut cx, |cat, window, cx| {
        assert!(cat.submit_category(window, cx));
    });
    cx.run_until_parked();

    view.update(&mut cx, |cat, cx| {
        cat.edit_category(cat_id, cx);
    });
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.dispatch_event(
            PlatformInput::KeyDown(special_key("a", Modifiers::control())),
            cx,
        );
    })
    .unwrap();
    for ch in ["E", "P", "P"] {
        send_char(&mut cx, window.into(), ch);
    }
    view.update_in(&mut cx, |cat, window, cx| {
        assert!(cat.submit_category(window, cx));
    });
    cx.run_until_parked();

    let cats = saved_cats.lock().unwrap();
    assert_eq!(cats.len(), 2);
    assert_eq!(cats[0].existing_category_id, None);
    assert_eq!(cats[0].name, "Farmacia");
    assert_eq!(cats[1].existing_category_id, Some(cat_id));
    assert_eq!(cats[1].expected_version, Some(1));
    assert_eq!(cats[1].name, "EPP");

    // New item modal defaults to first configured category ("Protección"), Step 2 shows item-category-combobox.
    view.update(&mut cx, |cat, cx| {
        cat.open_new_item_modal(cx);
        cat.set_item_wizard_step(ItemWizardStep::StockAndCategory, cx);
        assert_eq!(cat.draft_item_category(), "Protección");
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("item-category-combobox-trigger").is_some());
    view.update(&mut cx, |cat, cx| {
        cat.set_item_category("protección", cx);
        assert_eq!(cat.draft_item_category(), "Protección");
    });
}

#[gpui::test]
async fn t13_item_wizard_fixed_height_auto_sku_barcode_hid_enter_and_copy(
    cx: &mut gpui::TestAppContext,
) {
    let saved_items: Arc<Mutex<Vec<CatalogSaveItemRequest>>> = Arc::new(Mutex::new(Vec::new()));
    let saved_items_cb = Arc::clone(&saved_items);

    let data = CatalogData {
        role: WorkspaceRole::Owner,
        permissions: WorkspacePermissions::owner_all(),
        default_currency: "USD".to_string(),
        items: Vec::new(),
        categories: vec![CatalogCategoryVm {
            id: Uuid::now_v7(),
            name: "Reactivos".to_string(),
            version: 1,
        }],
        locations: Vec::new(),
        suppliers: Vec::new(),
    };

    let window = cx
        .update(|cx| {
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| {
                    CatalogView::new(data, cx).with_on_save_item(Arc::new(move |req, _, _| {
                        saved_items_cb.lock().unwrap().push(req);
                    }))
                })
            })
        })
        .await
        .unwrap();
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    let view = window.root(&mut cx).unwrap();
    cx.run_until_parked();

    view.update(&mut cx, |cat, cx| cat.open_new_item_modal(cx));
    cx.run_until_parked();
    let h_step1_cons = cx.debug_bounds("catalog-item-modal").unwrap().size.height;

    // Switching item kind on step 1 keeps exact modal height.
    view.update(&mut cx, |cat, cx| {
        cat.set_item_kind(ItemKind::ExpirableConsumable, cx);
    });
    cx.run_until_parked();
    let h_step1_exp = cx.debug_bounds("catalog-item-modal").unwrap().size.height;
    assert_eq!(h_step1_cons, h_step1_exp);

    // Type item name -> auto-SKU updates dynamically.
    for ch in ["G", "l", "u", "c", "o", "s", "a"] {
        send_char(&mut cx, window.into(), ch);
    }
    view.read_with(&cx, |cat, _| {
        assert_eq!(cat.draft_item_sku(), "REA-GLUC-01");
    });

    // Generate valid EAN-13 internal barcode and press Enter inside ItemBarcode (HID scan) -> must NOT submit!
    view.update(&mut cx, |cat, cx| {
        cat.generate_item_barcode(cx);
        cat.set_focus_field(CatalogFocusField::ItemBarcode, cx);
    });
    cx.run_until_parked();
    let barcode = view.read_with(&cx, |cat, _| cat.draft_item_barcode().to_string());
    assert_eq!(barcode.len(), 13);
    assert_eq!(
        ean13_check_digit(&barcode[..12]),
        barcode.as_bytes()[12] - b'0'
    );
    cx.update_window(window.into(), |_, window, cx| {
        window.dispatch_event(PlatformInput::KeyDown(special_key("enter", Modifiers::none())), cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(saved_items.lock().unwrap().is_empty());
    view.read_with(&cx, |cat, _| {
        assert_eq!(cat.active_modal(), Some(CatalogModal::Item));
    });

    // Step 2: same fixed height, enter optional unit cost & sale price.
    view.update(&mut cx, |cat, cx| {
        cat.set_item_wizard_step(ItemWizardStep::StockAndCategory, cx);
    });
    cx.run_until_parked();
    let h_step2 = cx.debug_bounds("catalog-item-modal").unwrap().size.height;
    assert_eq!(h_step1_cons, h_step2);

    view.update(&mut cx, |cat, cx| {
        cat.set_focus_field(CatalogFocusField::ItemUnitCost, cx);
    });
    cx.run_until_parked();
    for ch in ["1", "2", ",", "5"] {
        send_char(&mut cx, window.into(), ch);
    }
    view.update(&mut cx, |cat, cx| {
        cat.set_focus_field(CatalogFocusField::ItemSalePrice, cx);
    });
    cx.run_until_parked();
    for ch in ["1", "9", ".", "9", "0"] {
        send_char(&mut cx, window.into(), ch);
    }
    view.update(&mut cx, |cat, cx| {
        cat.set_focus_field(CatalogFocusField::ItemOrderingCost, cx);
    });
    cx.run_until_parked();
    for ch in ["2", "5"] {
        send_char(&mut cx, window.into(), ch);
    }
    view.update(&mut cx, |cat, cx| {
        cat.set_focus_field(CatalogFocusField::ItemHoldingCostAnnual, cx);
    });
    cx.run_until_parked();
    for ch in ["1", ".", "2", "0"] {
        send_char(&mut cx, window.into(), ch);
    }

    // Step 3: same fixed height across Consumable & ReusableAsset, shows UOM equivalence hint.
    view.update(&mut cx, |cat, cx| {
        cat.set_item_wizard_step(ItemWizardStep::RulesMediaAndUom, cx);
        cat.set_item_kind(ItemKind::ReusableAsset, cx);
    });
    cx.run_until_parked();
    let h_step3_asset = cx.debug_bounds("catalog-item-modal").unwrap().size.height;
    assert_eq!(h_step1_cons, h_step3_asset);
    assert!(cx.debug_bounds("reusable-asset-fields").is_some());
    assert!(cx.debug_bounds("uom-equivalence-hint").is_some());

    // Pressing Enter on Step 3 when UOM fields are empty MUST submit the item (not fail UOM validation!).
    view.update(&mut cx, |cat, cx| {
        cat.set_focus_field(CatalogFocusField::UomCode, cx);
    });
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.dispatch_event(PlatformInput::KeyDown(special_key("enter", Modifiers::none())), cx);
    })
    .unwrap();
    cx.run_until_parked();
    let items = saved_items.lock().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].sku.as_deref(), Some("REA-GLUC-01"));
    assert_eq!(items[0].barcode.as_deref(), Some(barcode.as_str()));
    assert_eq!(items[0].ordering_cost.as_deref(), Some("25.00"));
    assert_eq!(items[0].holding_cost_annual.as_deref(), Some("1.20"));
    assert_eq!(items[0].last_unit_cost.as_deref(), Some("12.50"));
    assert_eq!(items[0].last_sale_price.as_deref(), Some("19.90"));
    // Uses workspace default currency ("USD") when currency input is blank.
    assert_eq!(items[0].currency.as_deref(), Some("USD"));
}

#[gpui::test]
async fn t14_hierarchical_locations_guided_code_p03_e06_n03_and_tree(
    cx: &mut gpui::TestAppContext,
) {
    let wh_id = Uuid::now_v7();
    let p3_id = Uuid::now_v7();
    let e6_id = Uuid::now_v7();
    let saved_locs: Arc<Mutex<Vec<CatalogSaveLocationRequest>>> =
        Arc::new(Mutex::new(Vec::new()));
    let saved_locs_cb = Arc::clone(&saved_locs);

    // Deliberately seed OUT OF ORDER ([e6, wh, p3]) to verify real tree sorting (not input order)!
    let data = CatalogData {
        role: WorkspaceRole::Owner,
        permissions: WorkspacePermissions::owner_all(),
        default_currency: "EUR".to_string(),
        items: Vec::new(),
        categories: Vec::new(),
        locations: vec![
            CatalogLocationVm {
                id: e6_id,
                parent_id: Some(p3_id),
                name: "Estante 6".to_string(),
                code: "P03-E06".to_string(),
                location_type: LocationType::Rack,
                location_role: magatzem_core::LocationRole::PickFace,
                version: 1,
            },
            CatalogLocationVm {
                id: wh_id,
                parent_id: None,
                name: "Almacén Central".to_string(),
                code: "ALM-CEN".to_string(),
                location_type: LocationType::Warehouse,
                location_role: magatzem_core::LocationRole::Reserve,
                version: 1,
            },
            CatalogLocationVm {
                id: p3_id,
                parent_id: Some(wh_id),
                name: "Pasillo 3".to_string(),
                code: "P03".to_string(),
                location_type: LocationType::Aisle,
                location_role: magatzem_core::LocationRole::Reserve,
                version: 1,
            },
        ],
        suppliers: Vec::new(),
    };

    let window = cx
        .update(|cx| {
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| {
                    CatalogView::new(data, cx).with_on_save_location(Arc::new(move |req, _, _| {
                        saved_locs_cb.lock().unwrap().push(req);
                    }))
                })
            })
        })
        .await
        .unwrap();
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    let view = window.root(&mut cx).unwrap();
    cx.run_until_parked();

    view.update(&mut cx, |cat, cx| {
        cat.set_active_tab(CatalogTab::Locations, cx);
    });
    cx.run_until_parked();

    // Verify hierarchy ordering: Almacén -> Pasillo 3 -> Estante 6.
    let y_wh = cx
        .debug_bounds(Box::leak(format!("cat-loc-{wh_id}").into_boxed_str()))
        .unwrap()
        .origin
        .y;
    let y_p3 = cx
        .debug_bounds(Box::leak(format!("cat-loc-{p3_id}").into_boxed_str()))
        .unwrap()
        .origin
        .y;
    let y_e6 = cx
        .debug_bounds(Box::leak(format!("cat-loc-{e6_id}").into_boxed_str()))
        .unwrap()
        .origin
        .y;
    assert!(y_wh < y_p3 && y_p3 < y_e6);

    // Click "+ Sub" / open child modal under Estante 6 -> auto-selects Level and suggests P03-E06-N03 for "Nivel 3".
    view.update(&mut cx, |cat, cx| {
        cat.open_new_child_location_modal(e6_id, cx);
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("loc-hierarchy-preview").is_some());
    for ch in ["N", "i", "v", "e", "l", " ", "3"] {
        send_char(&mut cx, window.into(), ch);
    }
    view.update_in(&mut cx, |cat, window, cx| {
        assert_eq!(cat.draft_location_parent(), Some(e6_id));
        assert_eq!(cat.draft_location_code(), "P03-E06-N03");
        assert!(cat.submit_location(window, cx));
    });
    cx.run_until_parked();

    let locs = saved_locs.lock().unwrap();
    assert_eq!(locs.len(), 1);
    assert_eq!(locs[0].parent_id, Some(e6_id));
    assert_eq!(locs[0].location_type, LocationType::Level);
    assert_eq!(locs[0].code, "P03-E06-N03");
}
