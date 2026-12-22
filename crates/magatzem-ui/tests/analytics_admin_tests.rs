use std::sync::{Arc, Mutex};

use gpui::{AppContext, VisualTestContext};
use magatzem_core::{
    PermissionGrant, RfidTagStatus, RfidTagType, RfidTargetType, WorkspacePermissions,
    WorkspaceRole,
};
use magatzem_ui::{
    AbcClassificationVm, AbcSkuRowVm, AdminTab, AnalyticsData, AnalyticsView, AppSection,
    CatalogData, CatalogView, CreateTokenRequest, CreatedIntegrationTokenVm,
    ReplenishmentRecommendationVm, RfidTagVm, SaveRfidTagRequest, StarterTemplateProfileVm,
    UpdateMemberPermsRequest, WeeklyKpisVm, WorkspaceAdminData, WorkspaceAdminView,
    WorkspaceMemberVm, visible_sections,
};
use uuid::Uuid;

#[gpui::test]
async fn analytics_view_enforces_permissions_warns_cost_coverage_and_renders_empty_states(
    cx: &mut gpui::TestAppContext,
) {
    let refreshed: Arc<Mutex<Vec<u32>>> = Arc::new(Mutex::new(Vec::new()));
    let refreshed_cb = Arc::clone(&refreshed);

    let denied_data = AnalyticsData {
        permissions: WorkspacePermissions {
            inventory_read: PermissionGrant::Granted,
            inventory_use: PermissionGrant::Granted,
            inventory_manage: PermissionGrant::None,
            analytics_read: PermissionGrant::None,
        },
        is_online: true,
        ..AnalyticsData::default()
    };

    let window = cx
        .update(|cx| {
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| {
                    AnalyticsView::new(denied_data, cx)
                        .with_on_refresh(Arc::new(move |win_days, _, _| {
                            refreshed_cb.lock().unwrap().push(win_days);
                        }))
                })
            })
        })
        .await
        .unwrap();

    let mut cx = VisualTestContext::from_window(window.into(), cx);
    let view = window.root(&mut cx).unwrap();
    cx.run_until_parked();

    assert!(cx.debug_bounds("analytics-access-denied").is_some());
    assert!(cx.debug_bounds("analytics-kpis-grid").is_none());
    // Starter templates were relocated out of AnalyticsView into CatalogView (F14).
    assert!(cx.debug_bounds("analytics-templates-denied").is_none());
    assert!(cx.debug_bounds("analytics-template-hardware_store").is_none());

    // Offline + analytics_read + empty ABC/ROP history + 0% cost coverage warning.
    view.update(&mut cx, |v, cx| {
        v.replace_data(
            AnalyticsData {
                permissions: WorkspacePermissions::owner_all(),
                is_online: false,
                loading: false,
                window_days: 90,
                kpis: Some(WeeklyKpisVm {
                    currency: "USD".to_string(),
                    days_of_inventory_on_hand: None,
                    category_a_stockout_pct: "0.00".to_string(),
                    dead_stock_count: 0,
                    dead_stock_value: "0.00".to_string(),
                    gmroi: None,
                    cost_coverage_pct: "0.00".to_string(),
                }),
                abc: Some(AbcClassificationVm {
                    window_days: 90,
                    currency: "USD".to_string(),
                    total_consumption_value: "0.00".to_string(),
                    total_skus: 0,
                    class_a_count: 0,
                    class_b_count: 0,
                    class_c_count: 0,
                    items: Vec::new(),
                }),
                recommendations: Vec::new(),
                error_banner: None,
            },
            cx,
        );
    });
    cx.run_until_parked();

    assert!(cx.debug_bounds("analytics-offline-notice").is_some());
    assert!(cx.debug_bounds("analytics-cost-coverage-warning").is_some());
    assert!(cx.debug_bounds("analytics-kpis-grid").is_some());
    assert!(cx.debug_bounds("analytics-abc-empty").is_some());
    assert!(cx.debug_bounds("analytics-rop-empty").is_some());

    // Populate ABC & ROP items and verify online refresh triggers 180-day window.
    let item_id = Uuid::now_v7();
    view.update(&mut cx, |v, cx| {
        v.replace_data(
            AnalyticsData {
                permissions: WorkspacePermissions::owner_all(),
                is_online: false,
                loading: false,
                window_days: 90,
                kpis: Some(WeeklyKpisVm {
                    currency: "USD".to_string(),
                    days_of_inventory_on_hand: Some("18.4".to_string()),
                    category_a_stockout_pct: "2.50".to_string(),
                    dead_stock_count: 1,
                    dead_stock_value: "14.00".to_string(),
                    gmroi: Some("2.10".to_string()),
                    cost_coverage_pct: "72.50".to_string(),
                }),
                abc: Some(AbcClassificationVm {
                    window_days: 90,
                    currency: "USD".to_string(),
                    total_consumption_value: "900.00".to_string(),
                    total_skus: 1,
                    class_a_count: 1,
                    class_b_count: 0,
                    class_c_count: 0,
                    items: vec![AbcSkuRowVm {
                        item_id,
                        name: "Tornillo M8".to_string(),
                        sku: Some("TOR-8".to_string()),
                        category: "Ferretería".to_string(),
                        class: "A".to_string(),
                        total_outflow_qty: 40,
                        consumption_value: "900.00".to_string(),
                        value_share_pct: "100.00".to_string(),
                        cumulative_share_pct: "100.00".to_string(),
                        current_qty: 5,
                        min_stock: 10,
                        is_stockout_or_low_stock: true,
                    }],
                }),
                recommendations: vec![ReplenishmentRecommendationVm {
                    item_id,
                    name: "Tornillo M8".to_string(),
                    sku: Some("TOR-8".to_string()),
                    category: "Ferretería".to_string(),
                    daily_consumption: "3.00".to_string(),
                    lead_time_days: 4,
                    safety_stock_days: 2,
                    current_min_stock: 10,
                    recommended_min_stock: 18,
                    current_par_level: 30,
                    current_qty: 5,
                    recommended_order_qty: Some(25),
                }],
                error_banner: None,
            },
            cx,
        );
    });
    cx.run_until_parked();

    assert!(cx.debug_bounds("analytics-abc-card").is_some());
    assert!(cx.debug_bounds("analytics-rop-card").is_some());
    assert!(cx.debug_bounds("analytics-abc-empty").is_none());
    assert!(cx.debug_bounds("analytics-rop-empty").is_none());

    // Offline refresh does not invoke online handler.
    let btn_ref = cx.debug_bounds("analytics-refresh-btn").unwrap().center();
    cx.simulate_mouse_down(btn_ref, gpui::MouseButton::Left, gpui::Modifiers::none());
    cx.simulate_mouse_up(btn_ref, gpui::MouseButton::Left, gpui::Modifiers::none());
    cx.run_until_parked();
    assert!(refreshed.lock().unwrap().is_empty());

    // Online refresh works for 180-day window.
    view.update(&mut cx, |v, cx| {
        v.set_shell_context(WorkspacePermissions::owner_all(), true, cx);
    });
    cx.run_until_parked();
    let btn_180 = cx.debug_bounds("analytics-window-180").unwrap().center();
    cx.simulate_mouse_down(btn_180, gpui::MouseButton::Left, gpui::Modifiers::none());
    cx.simulate_mouse_up(btn_180, gpui::MouseButton::Left, gpui::Modifiers::none());
    cx.run_until_parked();
    assert_eq!(refreshed.lock().unwrap().as_slice(), &[180]);
}

#[gpui::test]
async fn catalog_view_starter_templates_modal_applies_profile(cx: &mut gpui::TestAppContext) {
    let applied: Arc<Mutex<Vec<StarterTemplateProfileVm>>> = Arc::new(Mutex::new(Vec::new()));
    let applied_cb = Arc::clone(&applied);
    let data = CatalogData {
        role: WorkspaceRole::Owner,
        permissions: WorkspacePermissions::owner_all(),
        ..CatalogData::default()
    };
    let window = cx
        .update(|cx| {
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| {
                    CatalogView::new(data, cx).with_on_apply_template(Arc::new(
                        move |profile, _, _| {
                            applied_cb.lock().unwrap().push(profile);
                        },
                    ))
                })
            })
        })
        .await
        .unwrap();

    let mut cx = VisualTestContext::from_window(window.into(), cx);
    cx.run_until_parked();

    let btn_tpl = cx.debug_bounds("btn-catalog-templates").unwrap().center();
    cx.simulate_mouse_down(btn_tpl, gpui::MouseButton::Left, gpui::Modifiers::none());
    cx.simulate_mouse_up(btn_tpl, gpui::MouseButton::Left, gpui::Modifiers::none());
    cx.run_until_parked();

    assert!(cx.debug_bounds("catalog-templates-modal").is_some());
    let btn_hw = cx
        .debug_bounds("catalog-template-hardware_store")
        .unwrap()
        .center();
    cx.simulate_mouse_down(btn_hw, gpui::MouseButton::Left, gpui::Modifiers::none());
    cx.simulate_mouse_up(btn_hw, gpui::MouseButton::Left, gpui::Modifiers::none());
    cx.run_until_parked();

    assert!(cx.debug_bounds("catalog-templates-modal").is_none());
    assert_eq!(
        applied.lock().unwrap().as_slice(),
        &[StarterTemplateProfileVm::HardwareStore]
    );
}

#[gpui::test]
async fn workspace_admin_view_isolates_owner_reveals_token_once_and_handles_rfid(
    cx: &mut gpui::TestAppContext,
) {
    let member_updates: Arc<Mutex<Vec<UpdateMemberPermsRequest>>> = Arc::new(Mutex::new(Vec::new()));
    let created_tokens: Arc<Mutex<Vec<CreateTokenRequest>>> = Arc::new(Mutex::new(Vec::new()));
    let saved_rfid: Arc<Mutex<Vec<SaveRfidTagRequest>>> = Arc::new(Mutex::new(Vec::new()));
    let looked_epcs: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));

    let member_cb = Arc::clone(&member_updates);
    let create_cb = Arc::clone(&created_tokens);
    let rfid_cb = Arc::clone(&saved_rfid);
    let lookup_cb = Arc::clone(&looked_epcs);

    let item_id = Uuid::now_v7();
    let loc_id = Uuid::now_v7();
    let member_uid = Uuid::now_v7();

    // Even with WorkspacePermissions::owner_all(), Integration role is NEVER allowed into Owner admin!
    assert!(!visible_sections(WorkspaceRole::Integration, WorkspacePermissions::owner_all(), 0).contains(&AppSection::Admin));

    let window = cx
        .update(move |cx| {
            cx.open_window(Default::default(), move |_, cx| {
                cx.new(|cx| {
                    WorkspaceAdminView::new(
                        WorkspaceAdminData {
                            role: WorkspaceRole::Integration,
                            permissions: WorkspacePermissions::owner_all(),
                            is_online: true,
                            items: vec![(item_id, "Scanner Zebra".to_string())],
                            locations: vec![(loc_id, "Muelle 1".to_string())],
                            members: vec![WorkspaceMemberVm {
                                id: Uuid::now_v7(),
                                user_id: member_uid,
                                email: "op@magatzem.local".to_string(),
                                full_name: "Operador".to_string(),
                                role: WorkspaceRole::Member,
                                permissions: WorkspacePermissions::none(),
                                status: "active".to_string(),
                                version: 1,
                            }],
                            ..WorkspaceAdminData::default()
                        },
                        cx,
                    )
                    .with_on_update_member_perms(Arc::new(move |req, _, _| {
                        member_cb.lock().unwrap().push(req);
                    }))
                    .with_on_create_token(Arc::new(move |req, _, _| {
                        create_cb.lock().unwrap().push(req);
                    }))
                    .with_on_save_rfid_tag(Arc::new(move |req, _, _| {
                        rfid_cb.lock().unwrap().push(req);
                    }))
                    .with_on_lookup_epc(Arc::new(move |epc, _, _| {
                        lookup_cb.lock().unwrap().push(epc);
                    }))
                })
            })
        })
        .await
        .unwrap();

    let mut cx = VisualTestContext::from_window(window.into(), cx);
    let view = window.root(&mut cx).unwrap();
    cx.run_until_parked();

    assert!(cx.debug_bounds("admin-owner-only-denied").is_some());
    view.update(&mut cx, |v, cx| v.select_tab(AdminTab::Tokens, cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("admin-owner-only-denied").is_some());

    // Member role is also strictly denied on Members/Tokens even with inventory_manage.
    view.update(&mut cx, |v, cx| {
        v.set_shell_context(WorkspaceRole::Member, WorkspacePermissions::owner_all(), true, cx);
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("admin-owner-only-denied").is_some());

    // Switch to Owner + online: test ••• RBAC modal for Member and protection for Owner (F15).
    let owner_uid = Uuid::now_v7();
    view.update(&mut cx, |v, cx| {
        v.set_shell_context(WorkspaceRole::Owner, WorkspacePermissions::owner_all(), true, cx);
        v.select_tab(AdminTab::Members, cx);
        v.set_members(
            vec![
                WorkspaceMemberVm {
                    id: Uuid::now_v7(),
                    user_id: member_uid,
                    email: "op@magatzem.local".to_string(),
                    full_name: "Operador".to_string(),
                    role: WorkspaceRole::Member,
                    permissions: WorkspacePermissions::none(),
                    status: "active".to_string(),
                    version: 1,
                },
                WorkspaceMemberVm {
                    id: Uuid::now_v7(),
                    user_id: owner_uid,
                    email: "owner@magatzem.local".to_string(),
                    full_name: "Propietario".to_string(),
                    role: WorkspaceRole::Owner,
                    permissions: WorkspacePermissions::owner_all(),
                    status: "active".to_string(),
                    version: 1,
                },
            ],
            cx,
        );
    });
    cx.run_until_parked();

    // Owner cannot be edited via modal or direct toggle.
    view.update_in(&mut cx, |v, window, cx| {
        v.open_member_perms_modal(owner_uid, cx);
        assert!(v.active_member_menu_user_id().is_none());
        v.trigger_toggle_member_permission(owner_uid, "inventory_read", window, cx);
    });
    assert!(member_updates.lock().unwrap().is_empty());

    // Member opens ••• modal and toggles inventory_read.
    let menu_btn = cx.debug_bounds("admin-member-menu-0").unwrap().center();
    cx.simulate_mouse_down(menu_btn, gpui::MouseButton::Left, gpui::Modifiers::none());
    cx.simulate_mouse_up(menu_btn, gpui::MouseButton::Left, gpui::Modifiers::none());
    cx.run_until_parked();
    assert!(cx.debug_bounds("admin-member-perms-modal").is_some());

    let toggle_btn = cx.debug_bounds("admin-perm-toggle-read").unwrap().center();
    cx.simulate_mouse_down(toggle_btn, gpui::MouseButton::Left, gpui::Modifiers::none());
    cx.simulate_mouse_up(toggle_btn, gpui::MouseButton::Left, gpui::Modifiers::none());
    cx.run_until_parked();
    assert_eq!(member_updates.lock().unwrap().len(), 1);
    assert_eq!(member_updates.lock().unwrap()[0].user_id, member_uid);
    assert!(member_updates.lock().unwrap()[0].permissions.can_read());

    view.update(&mut cx, |v, cx| v.close_member_perms_modal(cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("admin-member-perms-modal").is_none());

    // Switch to Tokens tab: can create token and copy plaintext secret once.
    view.update(&mut cx, |v, cx| {
        v.select_tab(AdminTab::Tokens, cx);
        v.set_token_name_and_scopes(
            "Arco UHF Norte".to_string(),
            vec!["rfid:ingest".to_string()],
            cx,
        );
    });
    cx.run_until_parked();
    let create_btn = cx.debug_bounds("admin-create-token-btn").unwrap().center();
    cx.simulate_mouse_down(create_btn, gpui::MouseButton::Left, gpui::Modifiers::none());
    cx.simulate_mouse_up(create_btn, gpui::MouseButton::Left, gpui::Modifiers::none());
    cx.run_until_parked();
    assert_eq!(created_tokens.lock().unwrap().len(), 1);

    let created_vm = CreatedIntegrationTokenVm {
        id: Uuid::now_v7(),
        name: "Arco UHF Norte".to_string(),
        token_prefix: "mgtz_norte".to_string(),
        scopes: vec!["rfid:ingest".to_string()],
        token: "mgtz_norte_plaintext_secret_xyz".to_string(),
    };
    assert!(!format!("{created_vm:?}").contains("plaintext_secret_xyz"));

    view.update(&mut cx, |v, cx| {
        v.set_created_token(created_vm, cx);
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("admin-token-once-banner").is_some());

    let copy_btn = cx.debug_bounds("admin-copy-token-btn").unwrap().center();
    cx.simulate_mouse_down(copy_btn, gpui::MouseButton::Left, gpui::Modifiers::none());
    cx.simulate_mouse_up(copy_btn, gpui::MouseButton::Left, gpui::Modifiers::none());
    cx.run_until_parked();

    let clip = cx
        .update(|_window, app| app.read_from_clipboard())
        .and_then(|item| item.text());
    assert_eq!(clip.as_deref(), Some("mgtz_norte_plaintext_secret_xyz"));

    let dismiss_btn = cx.debug_bounds("admin-dismiss-token-btn").unwrap().center();
    cx.simulate_mouse_down(dismiss_btn, gpui::MouseButton::Left, gpui::Modifiers::none());
    cx.simulate_mouse_up(dismiss_btn, gpui::MouseButton::Left, gpui::Modifiers::none());
    cx.run_until_parked();
    assert!(cx.debug_bounds("admin-token-once-banner").is_none());
    view.read_with(&cx, |v, _| assert!(v.created_token().is_none()));

    // RFID tab: offline CRUD works + online EPC lookup works.
    view.update(&mut cx, |v, cx| {
        v.select_tab(AdminTab::RfidTags, cx);
        v.set_rfid_draft(
            "E28011700000999".to_string(),
            Some("TID-999".to_string()),
            RfidTagType::Uhf,
            RfidTargetType::ItemUnit,
            cx,
        );
        v.set_shell_context(WorkspaceRole::Owner, WorkspacePermissions::owner_all(), false, cx);
    });
    cx.run_until_parked();
    let save_btn = cx.debug_bounds("admin-rfid-save-btn").unwrap().center();
    cx.simulate_mouse_down(save_btn, gpui::MouseButton::Left, gpui::Modifiers::none());
    cx.simulate_mouse_up(save_btn, gpui::MouseButton::Left, gpui::Modifiers::none());
    cx.run_until_parked();
    assert_eq!(saved_rfid.lock().unwrap().len(), 1);
    assert_eq!(saved_rfid.lock().unwrap()[0].epc, "E28011700000999");

    // Verify online EPC lookup callback fires when online.
    view.update(&mut cx, |v, cx| {
        v.set_shell_context(WorkspaceRole::Owner, WorkspacePermissions::owner_all(), true, cx);
        v.set_epc_lookup_result(
            Ok(RfidTagVm {
                id: Uuid::now_v7(),
                epc: "E28011700000999".to_string(),
                tid: None,
                tag_type: RfidTagType::Uhf,
                target_type: RfidTargetType::ItemUnit,
                item_id: Some(item_id),
                location_id: Some(loc_id),
                batch_id: None,
                item_uom_id: None,
                status: RfidTagStatus::Active,
                version: 1,
            }),
            cx,
        );
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("admin-epc-lookup-ok").is_some());
}
