use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::NaiveDate;
use gpui::{AppContext, Task, VisualTestContext};
use magatzem_core::{
    BatchStatus, CountingUnit, ItemKind, LocationRole, LocationType, PermissionGrant,
    RfidTagStatus, RfidTagType, RfidTargetType, StockThresholds, WorkspacePermissions,
    WorkspaceRole,
};
use magatzem_desktop::app_service::DesktopSyncConfig;
use magatzem_desktop::shell::{DesktopRootView, PhotoPickerHandler, UrlOpenHandler};
use magatzem_storage::EntityStatus;
use magatzem_sync::contracts::{
    AbcClassificationDto, AbcSkuEntryDto, AuthPublicConfigDto, BatchDto, ConflictResolutionKind,
    CreatedIntegrationTokenDto, ItemDto, LocationDto, MemberListResponseDto,
    OidcDiscoveryDocument, OidcTokenResponse, PresignUploadResponse,
    ReplenishmentRecommendationDto, ReplenishmentRecommendationsDto, ResolveEscalatedConflictRequest,
    RestockOrderDto, RestockOrderItemDto, RestockOrderStatusDto, RfidTagDto, StockBalanceDto,
    SupplierDto, SyncAudienceDto, SyncChangeKindDto, SyncChangeLogDto,
    SyncChangesResponse, SyncOperationsRequest, SyncOperationsResponse, SyncSnapshotResponse,
    UserProfileDto, WeeklyKpisDto, WorkspaceCurrentDto, WorkspaceMemberDto, WorkspaceSummaryDto,
};
use magatzem_sync::{
    InMemorySessionStore, SseConfig, SyncEngineConfig, SyncOperationReceipt, SyncOperationStatus,
};
use magatzem_ui::{
    AdminTab, AppSection, ConflictDiscardRequest, IncidentFocusField, IncidentKindVm,
    RestockOrderStatusVm,
};
use uuid::Uuid;

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("magatzem-e2e-v1-{prefix}-{}", Uuid::now_v7()));
        std::fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn db_path(&self) -> PathBuf {
        self.path.join("remote.db")
    }

    fn cache_dir(&self) -> PathBuf {
        self.path.join("media_cache")
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

struct ParsedHttpRequest {
    method: String,
    path: String,
    headers: BTreeMap<String, String>,
    body: Vec<u8>,
}

fn read_http_request(stream: &TcpStream) -> Option<ParsedHttpRequest> {
    let mut reader = BufReader::new(stream);
    let mut req_line = String::new();
    if reader.read_line(&mut req_line).ok()? == 0 {
        return None;
    }
    let mut parts = req_line.split_whitespace();
    let method = parts.next()?.to_string();
    let path = parts.next()?.to_string();
    let mut headers = BTreeMap::new();
    let mut content_len = 0usize;
    loop {
        let mut h = String::new();
        if reader.read_line(&mut h).ok()? == 0 {
            break;
        }
        let t = h.trim_end_matches(['\r', '\n']);
        if t.is_empty() {
            break;
        }
        if let Some((k, v)) = t.split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim().to_string();
            if key == "content-length" {
                content_len = val.parse().unwrap_or(0);
            }
            headers.insert(key, val);
        }
    }
    let mut body = vec![0u8; content_len];
    if content_len > 0 {
        reader.read_exact(&mut body).ok()?;
    }
    Some(ParsedHttpRequest {
        method,
        path,
        headers,
        body,
    })
}

fn write_http_response(stream: &mut TcpStream, status: &str, body: &str) {
    let resp = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(resp.as_bytes());
    let _ = stream.flush();
}

#[derive(Default)]
struct FullE2eServerState {
    saw_auth_me_workspace_hdr: bool,
    token_exchange_client_id_ok: bool,
    server_qty: u32,
    cursor: i64,
    force_insufficient_stock: bool,
    pushed_actions: Vec<String>,
    resolve_calls: usize,
    resolve_saw_operation_id_in_body: bool,
    garage_put_calls: usize,
    garage_leaked_auth: bool,
    confirm_media_calls: usize,
    restock_orders: BTreeMap<Uuid, RestockOrderDto>,
    restock_order_items: BTreeMap<Uuid, Vec<RestockOrderItemDto>>,
    pending_changes: Vec<SyncChangeLogDto>,
}

struct FullE2eMockServer {
    base_url: String,
    state: Arc<Mutex<FullE2eServerState>>,
    stop: Arc<AtomicBool>,
    api_handle: Option<std::thread::JoinHandle<()>>,
    garage_handle: Option<std::thread::JoinHandle<()>>,
}

impl FullE2eMockServer {
    fn spawn(
        ws_id: Uuid,
        loc_id: Uuid,
        sup_id: Uuid,
        consumable_id: Uuid,
        expirable_id: Uuid,
        batch_id: Uuid,
    ) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();

        let garage_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        garage_listener.set_nonblocking(true).unwrap();
        let garage_addr = garage_listener.local_addr().unwrap();
        let garage_url = format!("http://{garage_addr}");

        let state = Arc::new(Mutex::new(FullE2eServerState {
            server_qty: 2,
            cursor: 1,
            ..FullE2eServerState::default()
        }));
        let stop = Arc::new(AtomicBool::new(false));

        let g_state = Arc::clone(&state);
        let g_stop = Arc::clone(&stop);
        let garage_handle = std::thread::spawn(move || {
            while !g_stop.load(Ordering::SeqCst) {
                match garage_listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                        let Some(req) = read_http_request(&stream) else {
                            continue;
                        };
                        let mut st = g_state.lock().unwrap();
                        if req.headers.contains_key("authorization") {
                            st.garage_leaked_auth = true;
                        }
                        if req.method == "PUT" {
                            st.garage_put_calls += 1;
                            let resp = "HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                            let _ = stream.write_all(resp.as_bytes());
                            let _ = stream.flush();
                        } else {
                            write_http_response(&mut stream, "404 Not Found", "{}");
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });

        let a_state = Arc::clone(&state);
        let a_stop = Arc::clone(&stop);
        let issuer = format!("http://{addr}/application/o/magatzem/");
        let user_id = Uuid::now_v7();
        let token_id = Uuid::now_v7();
        let tag_id = Uuid::now_v7();
        let ws_dto = WorkspaceCurrentDto {
            workspace_id: ws_id,
            name: "Almacén E2E v1".to_string(),
            time_zone: "UTC".to_string(),
            default_currency: "USD".to_string(),
            status: Some("active".to_string()),
            role: WorkspaceRole::Owner,
            permissions: WorkspacePermissions::owner_all(),
            updated_at: Some("2026-12-18T10:00:00Z".to_string()),
        };

        let api_handle = std::thread::spawn(move || {
            while !a_stop.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                        let Some(req) = read_http_request(&stream) else {
                            continue;
                        };
                        let (status, json) = match (req.method.as_str(), req.path.as_str()) {
                            ("GET", "/v1/auth/config") => {
                                let cfg = AuthPublicConfigDto {
                                    provider: "authentik".to_string(),
                                    issuer_url: issuer.clone(),
                                    audience: "magatzem-api".to_string(),
                                    client_id: Some("magatzem-desktop-public-v2".to_string()),
                                    native_login_enabled: true,
                                };
                                ("200 OK", serde_json::to_string(&cfg).unwrap())
                            }
                            (
                                "GET",
                                "/application/o/magatzem/.well-known/openid-configuration",
                            ) => {
                                let doc = OidcDiscoveryDocument {
                                    issuer: issuer.clone(),
                                    authorization_endpoint: format!(
                                        "http://{addr}/application/o/authorize/"
                                    ),
                                    token_endpoint: format!("http://{addr}/application/o/token/"),
                                    end_session_endpoint: None,
                                };
                                ("200 OK", serde_json::to_string(&doc).unwrap())
                            }
                            ("POST", "/application/o/token/") => {
                                let form = String::from_utf8_lossy(&req.body);
                                if form.contains("client_id=magatzem-desktop-public-v2") {
                                    a_state.lock().unwrap().token_exchange_client_id_ok = true;
                                }
                                let tok = OidcTokenResponse {
                                    access_token: "e2e-v1-access-token".to_string(),
                                    token_type: Some("Bearer".to_string()),
                                    expires_in: Some(900),
                                    refresh_token: Some("e2e-v1-refresh-token".to_string()),
                                    id_token: None,
                                    scope: Some(
                                        "openid profile email offline_access".to_string(),
                                    ),
                                };
                                ("200 OK", serde_json::to_string(&tok).unwrap())
                            }
                            ("GET", "/v1/auth/me") => {
                                if req.headers.contains_key("x-workspace-id") {
                                    a_state.lock().unwrap().saw_auth_me_workspace_hdr = true;
                                }
                                let me = UserProfileDto {
                                    user_id,
                                    email: "owner@magatzem.local".to_string(),
                                    full_name: "Propietario E2E".to_string(),
                                    status: "active".to_string(),
                                    workspaces: vec![WorkspaceSummaryDto {
                                        workspace_id: ws_id,
                                        name: "Almacén E2E v1".to_string(),
                                        time_zone: "UTC".to_string(),
                                        default_currency: "USD".to_string(),
                                        status: "active".to_string(),
                                        role: WorkspaceRole::Owner,
                                        inventory_read: PermissionGrant::Granted,
                                        inventory_use: PermissionGrant::Granted,
                                        inventory_manage: PermissionGrant::Granted,
                                        analytics_read: PermissionGrant::Granted,
                                    }],
                                };
                                ("200 OK", serde_json::to_string(&me).unwrap())
                            }
                            ("GET", "/v1/workspaces/current") => {
                                ("200 OK", serde_json::to_string(&ws_dto).unwrap())
                            }
                            ("GET", "/v1/sync/snapshot") => {
                                let st = a_state.lock().unwrap();
                                let snap = SyncSnapshotResponse {
                                    cursor: st.cursor,
                                    generated_at: "2026-12-18T12:00:00Z".to_string(),
                                    workspace: ws_dto.clone(),
                                    locations: vec![LocationDto {
                                        id: loc_id,
                                        workspace_id: ws_id,
                                        parent_id: None,
                                        name: "Muelle Central".to_string(),
                                        code: "MUE-01".to_string(),
                                        location_type: LocationType::Warehouse,
                                        location_role: LocationRole::PickFace,
                                        qr_token: "QR-MUE-01".to_string(),
                                        rfid_epc: None,
                                        map_x: None,
                                        map_y: None,
                                        status: EntityStatus::Active,
                                        version: 1,
                                        updated_at: "2026-12-18T12:00:00Z".to_string(),
                                    }],
                                    categories: Vec::new(),
                                    suppliers: vec![SupplierDto {
                                        id: sup_id,
                                        workspace_id: ws_id,
                                        name: "Suministros Norte".to_string(),
                                        phone_code: Some("+34".to_string()),
                                        phone: Some("600111222".to_string()),
                                        email: None,
                                        avg_lead_time_days: Some(2),
                                        notes: None,
                                        status: EntityStatus::Active,
                                        version: 1,
                                        updated_at: "2026-12-18T12:00:00Z".to_string(),
                                    }],
                                    items: vec![
                                        ItemDto {
                                            id: consumable_id,
                                            workspace_id: ws_id,
                                            sku: Some("E2E-GUA".to_string()),
                                            barcode: Some("8410000001".to_string()),
                                            qr_token: "QR-E2E-GUA".to_string(),
                                            name: "Guantes E2E".to_string(),
                                            photo_media_id: None,
                                            template_item_code: None,
                                            item_kind: ItemKind::Consumable,
                                            category: "EPP".to_string(),
                                            custom_attributes: serde_json::json!({}),
                                            base_unit: CountingUnit::Box,
                                            pack_size_note: None,
                                            thresholds: StockThresholds::new(3, 8).unwrap(),
                                            safety_stock_days: 3,
                                            ordering_cost: Some("10.00".to_string()),
                                            holding_cost_annual: Some("2.00".to_string()),
                                            preferred_supplier_id: Some(sup_id),
                                            default_location_id: Some(loc_id),
                                            asset_status: None,
                                            maintenance_notes: None,
                                            next_maintenance_date: None,
                                            last_unit_cost: Some("5.00".to_string()),
                                            last_sale_price: None,
                                            currency: Some("USD".to_string()),
                                            notes: None,
                                            status: EntityStatus::Active,
                                            version: 1,
                                            updated_at: "2026-12-18T12:00:00Z".to_string(),
                                        },
                                        ItemDto {
                                            id: expirable_id,
                                            workspace_id: ws_id,
                                            sku: Some("E2E-REA".to_string()),
                                            barcode: Some("8410000002".to_string()),
                                            qr_token: "QR-E2E-REA".to_string(),
                                            name: "Reactivo E2E".to_string(),
                                            photo_media_id: None,
                                            template_item_code: None,
                                            item_kind: ItemKind::ExpirableConsumable,
                                            category: "Laboratorio".to_string(),
                                            custom_attributes: serde_json::json!({}),
                                            base_unit: CountingUnit::Bottle,
                                            pack_size_note: None,
                                            thresholds: StockThresholds::new(2, 6).unwrap(),
                                            safety_stock_days: 3,
                                            ordering_cost: None,
                                            holding_cost_annual: None,
                                            preferred_supplier_id: Some(sup_id),
                                            default_location_id: Some(loc_id),
                                            asset_status: None,
                                            maintenance_notes: None,
                                            next_maintenance_date: None,
                                            last_unit_cost: Some("12.00".to_string()),
                                            last_sale_price: None,
                                            currency: Some("USD".to_string()),
                                            notes: None,
                                            status: EntityStatus::Active,
                                            version: 1,
                                            updated_at: "2026-12-18T12:00:00Z".to_string(),
                                        },
                                    ],
                                    item_uoms: vec![],
                                    stock_balances: vec![
                                        StockBalanceDto {
                                            workspace_id: ws_id,
                                            item_id: consumable_id,
                                            location_id: loc_id,
                                            qty_on_hand: st.server_qty,
                                            updated_at: "2026-12-18T12:00:00Z".to_string(),
                                        },
                                        StockBalanceDto {
                                            workspace_id: ws_id,
                                            item_id: expirable_id,
                                            location_id: loc_id,
                                            qty_on_hand: 4,
                                            updated_at: "2026-12-18T12:00:00Z".to_string(),
                                        },
                                    ],
                                    batches: vec![BatchDto {
                                        id: batch_id,
                                        workspace_id: ws_id,
                                        item_id: expirable_id,
                                        location_id: loc_id,
                                        batch_code: "LOT-INIT-1".to_string(),
                                        expires_at: NaiveDate::from_ymd_opt(2027, 10, 1).unwrap(),
                                        qty_remaining: 4,
                                        status: BatchStatus::Active,
                                        quarantine_reason: None,
                                        version: 1,
                                        updated_at: "2026-12-18T12:00:00Z".to_string(),
                                    }],
                                    rfid_tags: vec![],
                                    movements: vec![],
                                    restock_orders: vec![],
                                    restock_order_items: vec![],
                                    cycle_counts: vec![],
                                    incidents: vec![],
                                };
                                ("200 OK", serde_json::to_string(&snap).unwrap())
                            }
                            ("GET", p) if p.starts_with("/v1/sync/changes") => {
                                let cursor_param: i64 = p
                                    .split("cursor=")
                                    .nth(1)
                                    .and_then(|s| s.split('&').next())
                                    .and_then(|s| s.parse().ok())
                                    .unwrap_or(0);
                                let mut st = a_state.lock().unwrap();
                                let emitted: Vec<_> = st
                                    .pending_changes
                                    .iter()
                                    .filter(|c| c.seq > cursor_param)
                                    .cloned()
                                    .collect();
                                if !emitted.is_empty() {
                                    st.pending_changes.clear();
                                }
                                let resp = SyncChangesResponse {
                                    cursor: cursor_param,
                                    next_cursor: st.cursor,
                                    has_more: false,
                                    requires_snapshot: false,
                                    changes: emitted,
                                };
                                ("200 OK", serde_json::to_string(&resp).unwrap())
                            }
                            ("POST", "/v1/sync/operations") => {
                                let req_ops: SyncOperationsRequest =
                                    serde_json::from_slice(&req.body).unwrap();
                                let mut st = a_state.lock().unwrap();
                                let mut results = Vec::new();
                                for op in req_ops.operations {
                                    st.pushed_actions.push(op.action.clone());
                                    if op.action == "RecordMovement" && st.force_insufficient_stock
                                    {
                                        results.push(
                                            SyncOperationReceipt::new(
                                                op.operation_id,
                                                SyncOperationStatus::Conflict,
                                                None,
                                                Some(magatzem_core::ApiErrorCode::InsufficientStock),
                                                Some("Saldo agotado en servidor".to_string()),
                                                None,
                                            )
                                            .unwrap(),
                                        );
                                        continue;
                                    }

                                    if op.action == "RecordMovement"
                                        && let Some(delta) =
                                            op.payload["qtyDelta"].as_i64()
                                    {
                                        st.server_qty = (st.server_qty as i64 + delta).max(0) as u32;
                                        st.cursor += 1;
                                        let seq = st.cursor;
                                        let new_qty = st.server_qty;
                                        st.pending_changes.push(SyncChangeLogDto {
                                            seq,
                                            audience: SyncAudienceDto::Inventory,
                                            entity_type: "stock_balance".to_string(),
                                            entity_id: Uuid::now_v7(),
                                            change_kind: SyncChangeKindDto::Upsert,
                                            payload: serde_json::to_value(StockBalanceDto {
                                                workspace_id: ws_id,
                                                item_id: consumable_id,
                                                location_id: loc_id,
                                                qty_on_hand: new_qty,
                                                updated_at: "2026-12-18T12:05:00Z".to_string(),
                                            })
                                            .unwrap(),
                                            occurred_at: "2026-12-18T12:05:00Z".to_string(),
                                        });
                                    } else if op.action == "SubmitCycleCount" {
                                        st.server_qty = op.payload["lines"][0]["countedQty"]
                                            .as_u64()
                                            .unwrap_or(2)
                                            as u32;
                                        st.cursor += 1;
                                    } else if op.action == "UpsertRestockOrder" {
                                        let order_id = Uuid::parse_str(
                                            op.payload["orderId"].as_str().unwrap(),
                                        )
                                        .unwrap();
                                        let supplier_id = op.payload["supplierId"]
                                            .as_str()
                                            .and_then(|s| Uuid::parse_str(s).ok());
                                        let blind_receiving = op.payload["blindReceiving"]
                                            .as_bool()
                                            .unwrap_or(true);
                                        let notes = op.payload["notes"]
                                            .as_str()
                                            .map(str::to_string);
                                        let order = st
                                            .restock_orders
                                            .entry(order_id)
                                            .and_modify(|o| {
                                                o.version += 1;
                                                if supplier_id.is_some() {
                                                    o.supplier_id = supplier_id;
                                                }
                                                o.blind_receiving = blind_receiving;
                                                if notes.is_some() {
                                                    o.notes = notes.clone();
                                                }
                                            })
                                            .or_insert_with(|| RestockOrderDto {
                                                id: order_id,
                                                workspace_id: ws_id,
                                                supplier_id,
                                                status: RestockOrderStatusDto::Draft,
                                                blind_receiving,
                                                notes: notes.clone(),
                                                ordered_at: None,
                                                received_at: None,
                                                created_by_user_id: Some(user_id),
                                                version: 1,
                                                updated_at: "2026-12-18T12:07:00Z".to_string(),
                                            })
                                            .clone();
                                        st.cursor += 1;
                                        let seq = st.cursor;
                                        st.pending_changes.push(SyncChangeLogDto {
                                            seq,
                                            audience: SyncAudienceDto::Inventory,
                                            entity_type: "restock_order".to_string(),
                                            entity_id: order_id,
                                            change_kind: SyncChangeKindDto::Upsert,
                                            payload: serde_json::to_value(&order).unwrap(),
                                            occurred_at: "2026-12-18T12:07:00Z".to_string(),
                                        });
                                        if let Some(raw_items) = op.payload["items"].as_array() {
                                            let mut item_dtos = Vec::with_capacity(raw_items.len());
                                            for raw in raw_items {
                                                let line_id = raw["id"]
                                                    .as_str()
                                                    .and_then(|s| Uuid::parse_str(s).ok())
                                                    .unwrap_or_else(Uuid::now_v7);
                                                let item_id = Uuid::parse_str(
                                                    raw["itemId"].as_str().unwrap(),
                                                )
                                                .unwrap();
                                                let dest_loc = raw["destinationLocationId"]
                                                    .as_str()
                                                    .and_then(|s| Uuid::parse_str(s).ok());
                                                let requested_qty = raw["requestedQty"]
                                                    .as_u64()
                                                    .unwrap()
                                                    as u32;
                                                let dto = RestockOrderItemDto {
                                                    id: line_id,
                                                    workspace_id: ws_id,
                                                    order_id,
                                                    item_id,
                                                    destination_location_id: dest_loc,
                                                    requested_qty,
                                                    counted_qty: None,
                                                    received_qty: 0,
                                                    discrepancy_qty: None,
                                                    unit_cost: raw["unitCost"]
                                                        .as_str()
                                                        .map(str::to_string),
                                                    currency: raw["currency"]
                                                        .as_str()
                                                        .map(str::to_string),
                                                    batch_code: raw["batchCode"]
                                                        .as_str()
                                                        .map(str::to_string),
                                                    expires_at: raw["expiresAt"]
                                                        .as_str()
                                                        .and_then(|s| {
                                                            NaiveDate::parse_from_str(s, "%Y-%m-%d")
                                                                .ok()
                                                        }),
                                                };
                                                st.cursor += 1;
                                                let line_seq = st.cursor;
                                                st.pending_changes.push(SyncChangeLogDto {
                                                    seq: line_seq,
                                                    audience: SyncAudienceDto::Inventory,
                                                    entity_type: "restock_order_item".to_string(),
                                                    entity_id: line_id,
                                                    change_kind: SyncChangeKindDto::Upsert,
                                                    payload: serde_json::to_value(&dto).unwrap(),
                                                    occurred_at: "2026-12-18T12:07:00Z".to_string(),
                                                });
                                                item_dtos.push(dto);
                                            }
                                            st.restock_order_items.insert(order_id, item_dtos);
                                        }
                                    } else if op.action == "SendRestockOrder" {
                                        let order_id = Uuid::parse_str(
                                            op.payload["orderId"].as_str().unwrap(),
                                        )
                                        .unwrap();
                                        let updated = st
                                            .restock_orders
                                            .get_mut(&order_id)
                                            .map(|o| {
                                                o.status = RestockOrderStatusDto::Sent;
                                                o.ordered_at =
                                                    Some("2026-12-18T12:08:00Z".to_string());
                                                o.version += 1;
                                                o.updated_at = "2026-12-18T12:08:00Z".to_string();
                                                o.clone()
                                            });
                                        st.cursor += 1;
                                        if let Some(order) = updated {
                                            let seq = st.cursor;
                                            st.pending_changes.push(SyncChangeLogDto {
                                                seq,
                                                audience: SyncAudienceDto::Inventory,
                                                entity_type: "restock_order".to_string(),
                                                entity_id: order_id,
                                                change_kind: SyncChangeKindDto::Upsert,
                                                payload: serde_json::to_value(&order).unwrap(),
                                                occurred_at: "2026-12-18T12:08:00Z".to_string(),
                                            });
                                        }
                                    } else if op.action == "ReceiveRestockOrder" {
                                        let order_id = Uuid::parse_str(
                                            op.payload["orderId"].as_str().unwrap(),
                                        )
                                        .unwrap();
                                        let updated = st
                                            .restock_orders
                                            .get_mut(&order_id)
                                            .map(|o| {
                                                o.status = RestockOrderStatusDto::Received;
                                                o.received_at =
                                                    Some("2026-12-18T12:09:00Z".to_string());
                                                o.version += 1;
                                                o.updated_at = "2026-12-18T12:09:00Z".to_string();
                                                o.clone()
                                            });
                                        st.cursor += 1;
                                        if let Some(order) = updated {
                                            let seq = st.cursor;
                                            st.pending_changes.push(SyncChangeLogDto {
                                                seq,
                                                audience: SyncAudienceDto::Inventory,
                                                entity_type: "restock_order".to_string(),
                                                entity_id: order_id,
                                                change_kind: SyncChangeKindDto::Upsert,
                                                payload: serde_json::to_value(&order).unwrap(),
                                                occurred_at: "2026-12-18T12:09:00Z".to_string(),
                                            });
                                        }
                                        if let Some(raw_lines) = op.payload["lines"].as_array()
                                            && let Some(items) =
                                                st.restock_order_items.get_mut(&order_id)
                                        {
                                            let mut changed_items = Vec::new();
                                            for raw in raw_lines {
                                                let oi_id = raw["orderItemId"]
                                                    .as_str()
                                                    .and_then(|s| Uuid::parse_str(s).ok());
                                                let it_id = raw["itemId"]
                                                    .as_str()
                                                    .and_then(|s| Uuid::parse_str(s).ok());
                                                let counted = raw["countedQty"]
                                                    .as_u64()
                                                    .unwrap_or(0)
                                                    as u32;
                                                if let Some(line) = items.iter_mut().find(|l| {
                                                    oi_id == Some(l.id) || it_id == Some(l.item_id)
                                                }) {
                                                    line.counted_qty = Some(counted);
                                                    line.received_qty = counted;
                                                    line.discrepancy_qty = Some(
                                                        counted as i32 - line.requested_qty as i32,
                                                    );
                                                    changed_items.push(line.clone());
                                                }
                                            }
                                            for dto in changed_items {
                                                st.cursor += 1;
                                                let seq = st.cursor;
                                                st.pending_changes.push(SyncChangeLogDto {
                                                    seq,
                                                    audience: SyncAudienceDto::Inventory,
                                                    entity_type: "restock_order_item".to_string(),
                                                    entity_id: dto.id,
                                                    change_kind: SyncChangeKindDto::Upsert,
                                                    payload: serde_json::to_value(&dto).unwrap(),
                                                    occurred_at: "2026-12-18T12:09:00Z".to_string(),
                                                });
                                            }
                                        }
                                    } else {
                                        st.cursor += 1;
                                    }

                                    results.push(
                                        SyncOperationReceipt::new(
                                            op.operation_id,
                                            SyncOperationStatus::Applied,
                                            Some(st.cursor),
                                            None,
                                            None,
                                            None,
                                        )
                                        .unwrap(),
                                    );
                                }
                                let resp = SyncOperationsResponse { results };
                                ("200 OK", serde_json::to_string(&resp).unwrap())
                            }
                            ("POST", p)
                                if p.starts_with("/v1/sync/conflicts/") && p.ends_with("/resolve") =>
                            {
                                let path_op_id = p
                                    .strip_prefix("/v1/sync/conflicts/")
                                    .and_then(|s| s.strip_suffix("/resolve"))
                                    .and_then(|id| Uuid::parse_str(id).ok())
                                    .unwrap();
                                let raw_val: serde_json::Value =
                                    serde_json::from_slice(&req.body).unwrap();
                                let parsed: ResolveEscalatedConflictRequest =
                                    serde_json::from_slice(&req.body).unwrap();
                                let mut st = a_state.lock().unwrap();
                                st.resolve_calls += 1;
                                if raw_val.get("operationId").is_some() {
                                    st.resolve_saw_operation_id_in_body = true;
                                }
                                let ack = serde_json::json!({
                                    "operationId": path_op_id,
                                    "action": "RecordMovement",
                                    "status": "conflict",
                                    "resolution": match parsed.resolution {
                                        ConflictResolutionKind::Retry => "retry",
                                        ConflictResolutionKind::Discard => "discard",
                                    },
                                    "resolvedByUserId": user_id,
                                    "resolvedAt": "2026-12-18T12:06:00Z",
                                    "pendingReviewCount": 0
                                });
                                ("200 OK", ack.to_string())
                            }
                            ("POST", "/v1/media/presign-upload") => {
                                let body_val: serde_json::Value =
                                    serde_json::from_slice(&req.body).unwrap();
                                let media_id =
                                    Uuid::parse_str(body_val["mediaId"].as_str().unwrap()).unwrap();
                                let mut required_headers = BTreeMap::new();
                                required_headers
                                    .insert("Content-Type".to_string(), "image/png".to_string());
                                let resp = PresignUploadResponse {
                                    media_id,
                                    upload_url: format!("{garage_url}/upload/{media_id}"),
                                    expires_at: "2026-12-18T12:30:00Z".to_string(),
                                    required_headers,
                                };
                                ("201 Created", serde_json::to_string(&resp).unwrap())
                            }
                            ("POST", p)
                                if p.starts_with("/v1/media/") && p.ends_with("/confirm") =>
                            {
                                let id_str = p
                                    .trim_start_matches("/v1/media/")
                                    .trim_end_matches("/confirm");
                                let media_id = Uuid::parse_str(id_str).unwrap();
                                a_state.lock().unwrap().confirm_media_calls += 1;
                                // Return Phase 2 MediaAsset (`id`, not `mediaId`) to prove alias decoding.
                                let asset_json = serde_json::json!({
                                    "id": media_id,
                                    "workspaceId": ws_id,
                                    "purpose": "incident_photo",
                                    "mimeType": "image/png",
                                    "byteSize": 24,
                                    "status": "ready",
                                    "createdByUserId": user_id,
                                    "createdAt": "2026-12-18T12:06:00Z",
                                    "updatedAt": "2026-12-18T12:06:01Z",
                                    "confirmedAt": "2026-12-18T12:06:01Z"
                                });
                                ("200 OK", asset_json.to_string())
                            }
                            ("GET", "/v1/analytics/weekly-kpis") => {
                                let k = WeeklyKpisDto {
                                    currency: "USD".to_string(),
                                    days_of_inventory_on_hand: Some("16.5".to_string()),
                                    category_a_stockout_pct: "0.00".to_string(),
                                    dead_stock_count: 0,
                                    dead_stock_value: "0.00".to_string(),
                                    gmroi: Some("2.75".to_string()),
                                    cost_coverage_pct: "82.50".to_string(),
                                };
                                ("200 OK", serde_json::to_string(&k).unwrap())
                            }
                            ("GET", "/v1/analytics/abc?windowDays=90") => {
                                let a = AbcClassificationDto {
                                    window_days: 90,
                                    currency: "USD".to_string(),
                                    total_consumption_value: "400.00".to_string(),
                                    total_skus: 1,
                                    class_a_count: 1,
                                    class_b_count: 0,
                                    class_c_count: 0,
                                    items: vec![AbcSkuEntryDto {
                                        item_id: consumable_id,
                                        name: "Guantes E2E".to_string(),
                                        sku: Some("E2E-GUA".to_string()),
                                        category: "EPP".to_string(),
                                        class: "A".to_string(),
                                        total_outflow_qty: 20,
                                        consumption_value: "400.00".to_string(),
                                        value_share_pct: "100.00".to_string(),
                                        cumulative_share_pct: "100.00".to_string(),
                                        current_qty: 2,
                                        min_stock: 3,
                                        is_stockout_or_low_stock: true,
                                    }],
                                };
                                ("200 OK", serde_json::to_string(&a).unwrap())
                            }
                            ("GET", "/v1/analytics/replenishment-recommendations") => {
                                let r = ReplenishmentRecommendationsDto {
                                    items: vec![ReplenishmentRecommendationDto {
                                        item_id: consumable_id,
                                        name: "Guantes E2E".to_string(),
                                        sku: Some("E2E-GUA".to_string()),
                                        category: "EPP".to_string(),
                                        daily_consumption: "2.00".to_string(),
                                        lead_time_days: 2,
                                        safety_stock_days: 3,
                                        current_min_stock: 3,
                                        recommended_min_stock: 10,
                                        current_par_level: 8,
                                        current_qty: 2,
                                        recommended_order_qty: Some(8),
                                    }],
                                };
                                ("200 OK", serde_json::to_string(&r).unwrap())
                            }
                            ("GET", "/v1/workspace/members") => {
                                let m = MemberListResponseDto {
                                    items: vec![WorkspaceMemberDto {
                                        id: Uuid::now_v7(),
                                        workspace_id: ws_id,
                                        user_id,
                                        email: "owner@magatzem.local".to_string(),
                                        full_name: "Propietario E2E".to_string(),
                                        user_status: "active".to_string(),
                                        role: WorkspaceRole::Owner,
                                        permissions: WorkspacePermissions::owner_all(),
                                        status: "active".to_string(),
                                        version: 1,
                                        created_at: "2026-12-18T00:00:00Z".to_string(),
                                        updated_at: "2026-12-18T00:00:00Z".to_string(),
                                    }],
                                };
                                ("200 OK", serde_json::to_string(&m).unwrap())
                            }
                            ("GET", "/v1/integration-tokens") => {
                                ("200 OK", r#"{"items":[]}"#.to_string())
                            }
                            ("POST", "/v1/integration-tokens") => {
                                let tok = CreatedIntegrationTokenDto {
                                    id: token_id,
                                    workspace_id: ws_id,
                                    name: "Arco E2E".to_string(),
                                    token_prefix: "mgtz_e2e".to_string(),
                                    scopes: vec!["rfid:ingest".to_string()],
                                    status: "active".to_string(),
                                    created_by_user_id: user_id,
                                    created_at: "2026-12-18T12:00:00Z".to_string(),
                                    updated_at: "2026-12-18T12:00:00Z".to_string(),
                                    expires_at: None,
                                    last_used_at: None,
                                    token: "mgtz_e2e_secret_v1_never_persist".to_string(),
                                };
                                ("201 Created", serde_json::to_string(&tok).unwrap())
                            }
                            ("GET", "/v1/rfid/tags/E280E2EV1") => {
                                let tag = RfidTagDto {
                                    id: tag_id,
                                    workspace_id: ws_id,
                                    epc: "E280E2EV1".to_string(),
                                    tid: Some("TID-E2E-1".to_string()),
                                    tag_type: RfidTagType::Uhf,
                                    target_type: RfidTargetType::ItemUnit,
                                    item_id: Some(consumable_id),
                                    item_uom_id: None,
                                    batch_id: None,
                                    location_id: Some(loc_id),
                                    status: RfidTagStatus::Active,
                                    assigned_at: "2026-12-18T12:00:00Z".to_string(),
                                    last_seen_at: None,
                                    version: 1,
                                    updated_at: "2026-12-18T12:00:00Z".to_string(),
                                };
                                ("200 OK", serde_json::to_string(&tag).unwrap())
                            }
                            ("GET", "/v1/sync/stream") => {
                                ("404 Not Found", r#"{"error":{"code":"NOT_FOUND","message":"poll mode"}}"#.to_string())
                            }
                            _ => ("404 Not Found", "{}".to_string()),
                        };
                        write_http_response(&mut stream, status, &json);
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });

        Self {
            base_url: format!("http://{addr}"),
            state,
            stop,
            api_handle: Some(api_handle),
            garage_handle: Some(garage_handle),
        }
    }
}

impl Drop for FullE2eMockServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.api_handle.take() {
            let _ = h.join();
        }
        if let Some(h) = self.garage_handle.take() {
            let _ = h.join();
        }
    }
}

fn query_param(url: &str, name: &str) -> Option<String> {
    let query = url.split_once('?')?.1;
    for pair in query.split('&') {
        let (k, v) = pair.split_once('=')?;
        if k == name {
            return Some(v.replace("%3A", ":").replace("%2F", "/"));
        }
    }
    None
}

fn drive_oidc_callback(authorize_url: &str) {
    let redirect_uri = query_param(authorize_url, "redirect_uri").unwrap();
    let state = query_param(authorize_url, "state").unwrap();
    let stripped = redirect_uri.strip_prefix("http://").unwrap();
    let (host_port, path) = stripped.split_once('/').unwrap();
    let mut stream = TcpStream::connect(host_port).unwrap();
    let req = format!(
        "GET /{path}?code=e2e-v1-code&state={state} HTTP/1.1\r\nHost: {host_port}\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(req.as_bytes()).unwrap();
    stream.flush().unwrap();
}

#[track_caller]
fn wait_until<F>(cx: &mut VisualTestContext, timeout: Duration, mut pred: F)
where
    F: FnMut(&mut VisualTestContext) -> bool,
{
    let loc = std::panic::Location::caller();
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        cx.run_until_parked();
        if pred(cx) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("timed out waiting for E2E desktop v1 condition at {loc}");
}

#[gpui::test]
async fn e2e_desktop_v1_authentik_four_moments_media_conflicts_analytics_rbac_rfid(
    cx: &mut gpui::TestAppContext,
) {
    cx.executor().allow_parking();
    let temp = TempDir::new("full-flow");
    let ws_id = Uuid::now_v7();
    let loc_id = Uuid::now_v7();
    let sup_id = Uuid::now_v7();
    let consumable_id = Uuid::now_v7();
    let expirable_id = Uuid::now_v7();
    let batch_id = Uuid::now_v7();

    let server =
        FullE2eMockServer::spawn(ws_id, loc_id, sup_id, consumable_id, expirable_id, batch_id);

    // Prepare real local PNG for incident media upload -> Garage PUT -> Phase 2 MediaAsset confirm.
    let img_path = temp.path.join("e2e-incident.png");
    std::fs::write(&img_path, b"\x89PNG\r\n\x1a\nE2EV1PNGPAYLOAD").unwrap();
    let test_picker: PhotoPickerHandler = Arc::new({
        let p = img_path.clone();
        move |_cx| Task::ready(Ok(Some(p.clone())))
    });

    let seen_authorize_urls: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let urls_cb = Arc::clone(&seen_authorize_urls);
    let opener: UrlOpenHandler = Arc::new(move |url, _app| {
        urls_cb.lock().unwrap().push(url.to_string());
        let owned = url.to_string();
        std::thread::spawn(move || drive_oidc_callback(&owned));
    });

    let cfg = DesktopSyncConfig {
        api_base_url: server.base_url.clone(),
        media_cache_dir: temp.cache_dir(),
        oidc_client_id: None,
        oidc_redirect_uri: None,
        preferred_workspace_id: None,
        poll_interval: Duration::from_secs(60),
        sse_config: SseConfig::default(),
        engine_config: SyncEngineConfig::default(),
    };
    let db_path = temp.db_path();
    let db_for_win = db_path.clone();
    let session_store = Arc::new(InMemorySessionStore::new());

    let window = cx
        .update(move |cx| {
            cx.open_window(Default::default(), move |window, cx| {
                cx.new(|cx| {
                    DesktopRootView::from_remote_config_with_url_opener(
                        db_for_win,
                        cfg,
                        session_store,
                        opener,
                        window,
                        cx,
                    )
                })
            })
        })
        .await
        .unwrap();

    let mut cx = VisualTestContext::from_window(window.into(), cx);
    let root = window.root(&mut cx).unwrap();
    root.update(&mut cx, |r, _| r.set_photo_picker(test_picker));
    let dash = root.read_with(&cx, |r, _| r.dashboard().clone());

    // 1. Authentik PKCE login using clientId from /v1/auth/config -> snapshot loads items.
    wait_until(&mut cx, Duration::from_secs(8), |cx| {
        dash.read_with(cx, |v, _| v.auth_prompt_visible())
    });
    dash.update_in(&mut cx, |v, window, cx| {
        assert!(v.trigger_start_auth(window, cx));
    });
    wait_until(&mut cx, Duration::from_secs(8), |cx| {
        dash.read_with(cx, |v, _| {
            !v.auth_prompt_visible() && v.data().rows.len() == 2
        })
    });
    {
        let auth_urls = seen_authorize_urls.lock().unwrap();
        assert!(
            auth_urls[0].contains("client_id=magatzem-desktop-public-v2"),
            "authorize URL must use clientId from GET /v1/auth/config"
        );
        let st = server.state.lock().unwrap();
        assert!(st.token_exchange_client_id_ok);
        assert!(!st.saw_auth_me_workspace_hdr);
    }

    // 2. Moment 1 (-1 quick adjust) syncs to accepted_qty = 1.
    dash.update_in(&mut cx, |v, window, cx| {
        v.trigger_quick_adjust(consumable_id, Some(loc_id), -1, window, cx);
    });
    wait_until(&mut cx, Duration::from_secs(8), |cx| {
        dash.read_with(cx, |v, _| {
            v.data()
                .rows
                .iter()
                .find(|r| r.item_id == consumable_id)
                .is_some_and(|r| r.accepted_qty == 1 && r.pending_delta == 0)
        })
    });

    // 3. Escalated conflict -> "Por revisar" -> Discard hits POST /v1/sync/conflicts/{id}/resolve (200).
    server.state.lock().unwrap().force_insufficient_stock = true;
    dash.update_in(&mut cx, |v, window, cx| {
        v.trigger_quick_adjust(consumable_id, Some(loc_id), -1, window, cx);
    });
    wait_until(&mut cx, Duration::from_secs(8), |cx| {
        dash.read_with(cx, |v, _| v.data().pending_review.len() == 1)
    });
    let conflict_op_id = dash.read_with(&cx, |v, _| v.data().pending_review[0].operation_id);
    server.state.lock().unwrap().force_insufficient_stock = false;
    dash.update_in(&mut cx, |v, window, cx| {
        v.trigger_discard_conflict(
            ConflictDiscardRequest {
                operation_id: conflict_op_id,
                cascade_dependents: false,
            },
            window,
            cx,
        );
    });
    wait_until(&mut cx, Duration::from_secs(8), |cx| {
        dash.read_with(cx, |v, _| v.data().pending_review.is_empty())
    });
    {
        let st = server.state.lock().unwrap();
        assert_eq!(st.resolve_calls, 1);
        assert!(
            !st.resolve_saw_operation_id_in_body,
            "POST /resolve body must conform to ResolveSyncConflictRequest"
        );
    }

    // 4. Incident + Garage 3-step media upload (confirm returns Phase 2 MediaAsset with id).
    root.update_in(&mut cx, |r, window, cx| r.open_section(AppSection::Incidents, window, cx));
    let inc = root.read_with(&cx, |r, _| r.incidents().clone());
    wait_until(&mut cx, Duration::from_secs(5), |cx| {
        inc.read_with(cx, |v, _| !v.data().items.is_empty())
    });
    inc.update_in(&mut cx, |v, window, cx| {
        assert!(v.trigger_pick_photo(window, cx));
    });
    wait_until(&mut cx, Duration::from_secs(5), |cx| {
        inc.read_with(cx, |v, _| v.draft_photo_media_id().is_some())
    });
    inc.update_in(&mut cx, |v, window, cx| {
        v.open_create_modal(cx);
        v.set_draft_kind(IncidentKindVm::Damaged, cx);
        v.set_draft_item(Some(consumable_id), cx);
        v.set_draft_location(Some(loc_id), cx);
        v.set_focus_field(IncidentFocusField::Notes, cx);
        let _ = window;
    });
    cx.run_until_parked();
    cx.simulate_input("Caja rota");
    cx.run_until_parked();
    inc.update_in(&mut cx, |v, window, cx| {
        assert!(v.submit_incident(window, cx));
    });
    wait_until(&mut cx, Duration::from_secs(8), |_| {
        let st = server.state.lock().unwrap();
        st.garage_put_calls >= 1
            && st.confirm_media_calls >= 1
            && st.pushed_actions.iter().any(|a| a == "CreateIncident")
    });
    assert!(!server.state.lock().unwrap().garage_leaked_auth);

    // 5. Moment 2 (Cycle Count): submit verified +1 count on Consumable (1 -> 2).
    root.update_in(&mut cx, |r, window, cx| r.open_section(AppSection::CycleCount, window, cx));
    let cc = root.read_with(&cx, |r, _| r.cycle_count().clone());
    wait_until(&mut cx, Duration::from_secs(5), |cx| {
        cc.read_with(cx, |v, _| !v.data().rows.is_empty())
    });
    cc.update_in(&mut cx, |v, window, cx| {
        let idx = v
            .data()
            .rows
            .iter()
            .position(|r| r.item_id == consumable_id)
            .unwrap();
        v.set_row_counted_text(idx, "2".to_string(), cx);
        assert!(v.submit_cycle_count(window, cx));
    });
    wait_until(&mut cx, Duration::from_secs(8), |_| {
        server
            .state
            .lock()
            .unwrap()
            .pushed_actions
            .iter()
            .any(|a| a == "SubmitCycleCount")
    });

    // 6. Moments 3 & 4 (WhatsApp Restock Draft->Sent + Blind Receiving hidden->revealed).
    root.update_in(&mut cx, |r, window, cx| r.open_section(AppSection::Restock, window, cx));
    let restock = root.read_with(&cx, |r, _| r.restock().clone());
    wait_until(&mut cx, Duration::from_secs(5), |cx| {
        restock.read_with(cx, |v, _| !v.data().suggestion_groups.is_empty())
    });
    restock.update_in(&mut cx, |v, window, cx| {
        v.set_group_blind_receiving(0, true, cx);
        assert!(v.copy_whatsapp_for_group(0, window, cx));
        assert!(v.submit_draft_for_group(0, window, cx));
    });
    wait_until(&mut cx, Duration::from_secs(5), |cx| {
        restock.read_with(cx, |v, _| !v.data().orders.is_empty())
    });
    let order_id = restock.read_with(&cx, |v, _| v.data().orders[0].id);
    restock.update_in(&mut cx, |v, window, cx| {
        let ver = v.data().orders[0].version;
        assert!(v.trigger_send_order(order_id, ver, window, cx));
    });
    wait_until(&mut cx, Duration::from_secs(5), |cx| {
        restock.read_with(cx, |v, _| {
            v.data().orders[0].status == RestockOrderStatusVm::Sent
        })
    });

    root.update_in(&mut cx, |r, window, cx| {
        r.open_receiving_order(order_id, window, cx);
    });
    let recv = root.read_with(&cx, |r, _| r.receiving().clone());
    wait_until(&mut cx, Duration::from_secs(5), |cx| {
        recv.read_with(cx, |v, _| !v.data().orders.is_empty())
    });
    assert!(cx.debug_bounds("recv-progress-counter").is_some());
    assert!(cx.debug_bounds("recv-expected-qty-0").is_none());
    recv.update_in(&mut cx, |v, window, cx| {
        v.set_line_values(0, "5".to_string(), None, None, cx);
        assert!(v.submit_receive(window, cx));
    });
    wait_until(&mut cx, Duration::from_secs(5), |cx| {
        recv.read_with(cx, |v, _| v.feedback().is_some())
    });
    let recv_fb = recv.read_with(&cx, |v, _| v.feedback().map(str::to_string));
    assert_eq!(
        recv_fb.as_deref(),
        Some("Recepción confirmada localmente y stock actualizado.")
    );
    let recv_deadline = Instant::now() + Duration::from_secs(8);
    loop {
        cx.run_until_parked();
        if server
            .state
            .lock()
            .unwrap()
            .pushed_actions
            .iter()
            .any(|a| a == "ReceiveRestockOrder")
        {
            break;
        }
        if Instant::now() >= recv_deadline {
            let pushed = server.state.lock().unwrap().pushed_actions.clone();
            let storage = magatzem_storage::Storage::open(&db_path).unwrap();
            let pending: Vec<_> = storage
                .list_outbox_pending()
                .unwrap()
                .into_iter()
                .map(|o| (o.action, o.status, o.depends_on))
                .collect();
            panic!(
                "timed out waiting for ReceiveRestockOrder push; pushed={pushed:?}; pending_outbox={pending:?}"
            );
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    cx.run_until_parked();
    assert!(cx.debug_bounds("recv-completed-summary").is_some());
    assert!(cx.debug_bounds("recv-expected-qty-0").is_some());

    // 7. Online-only Analítica (4 KPIs + partial costCoveragePct warning + ABC + ROP).
    root.update_in(&mut cx, |r, window, cx| r.open_section(AppSection::Analytics, window, cx));
    let analytics = root.read_with(&cx, |r, _| r.analytics().clone());
    wait_until(&mut cx, Duration::from_secs(8), |cx| {
        analytics.read_with(cx, |v, _| {
            v.data().kpis.is_some() && v.data().abc.is_some()
        })
    });
    assert!(cx.debug_bounds("analytics-cost-coverage-warning").is_some());
    assert!(cx.debug_bounds("analytics-kpis-grid").is_some());

    // 8. Online-only Owner Admin: Members, CreateIntegrationToken (secret once & never in SQLite), EPC lookup.
    root.update_in(&mut cx, |r, window, cx| r.open_section(AppSection::Admin, window, cx));
    let admin = root.read_with(&cx, |r, _| r.workspace_admin().clone());
    wait_until(&mut cx, Duration::from_secs(8), |cx| {
        admin.read_with(cx, |v, _| !v.data().members.is_empty())
    });
    admin.update_in(&mut cx, |v, window, cx| {
        v.select_tab(AdminTab::Tokens, cx);
        v.set_token_name_and_scopes(
            "Arco E2E".to_string(),
            vec!["rfid:ingest".to_string()],
            cx,
        );
        v.trigger_create_token(window, cx);
    });
    wait_until(&mut cx, Duration::from_secs(8), |cx| {
        admin.read_with(cx, |v, _| v.created_token().is_some())
    });
    assert!(cx.debug_bounds("admin-token-once-banner").is_some());

    admin.update_in(&mut cx, |v, window, cx| {
        v.select_tab(AdminTab::RfidTags, cx);
        v.trigger_lookup_epc(Some("E280E2EV1".to_string()), window, cx);
    });
    wait_until(&mut cx, Duration::from_secs(8), |cx| {
        admin.read_with(cx, |v, _| v.data().online_epc_result.is_some())
    });
    assert!(cx.debug_bounds("admin-epc-lookup-ok").is_some());

    // Verify plaintext integration token secret never touched SQLite on disk.
    drop(cx);
    let db_bytes = std::fs::read(&db_path).unwrap();
    assert!(
        !db_bytes
            .windows(b"mgtz_e2e_secret_v1_never_persist".len())
            .any(|w| w == b"mgtz_e2e_secret_v1_never_persist")
    );
}
