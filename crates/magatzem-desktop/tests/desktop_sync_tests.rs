use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::{AppContext, Modifiers, VisualTestContext};
use magatzem_core::{
    ApiErrorCode, CountingUnit, ItemKind, LocationRole, LocationType, PermissionGrant,
    StockThresholds, WorkspacePermissions, WorkspaceRole,
};
use magatzem_desktop::app_service::DesktopSyncConfig;
use magatzem_desktop::shell::{DesktopRootView, UrlOpenHandler};
use magatzem_storage::{
    EntityStatus, MediaPurpose, MediaUploadStatus, OfflineMediaInput, Storage,
};
use magatzem_sync::contracts::{
    AuthPublicConfigDto, ConfirmMediaResponse, ConflictResolutionKind, ItemDto, LocationDto,
    OidcDiscoveryDocument, OidcTokenResponse, PresignUploadResponse,
    ResolveEscalatedConflictRequest, ResolveEscalatedConflictResponse, StockBalanceDto,
    SyncAudienceDto, SyncChangeKindDto, SyncChangeLogDto, SyncChangesResponse,
    SyncOperationsResponse, SyncSnapshotResponse, UserProfileDto, WorkspaceCurrentDto,
    WorkspaceSummaryDto,
};
use magatzem_sync::{
    InMemorySessionStore, SessionAuthMode, SessionStore, SseConfig, StoredSession, SyncEngineConfig,
    SyncOperationReceipt, SyncOperationStatus, compute_file_digest,
};
use magatzem_ui::QUICK_ACTION_MIN_PX;
use uuid::Uuid;

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("magatzem-desktop-e2e-{prefix}-{}", Uuid::now_v7()));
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

#[derive(Default)]
struct MockServerState {
    server_qty: u32,
    cursor: i64,
    restocked: bool,
    extra_workspace_id: Option<Uuid>,
    phase1_resolve_404: bool,
    require_token_v2: bool,
    force_401: bool,
    oidc_exchange_calls: usize,
    oidc_refresh_calls: usize,
    auth_me_saw_workspace_header: bool,
    workspaces_current_headers: Vec<Option<String>>,
    pushed_op_ids: Vec<Uuid>,
    resolve_calls: usize,
    discard_calls: usize,
    presign_upload_calls: usize,
    presign_download_calls: usize,
    confirm_media_calls: usize,
    garage_put_calls: usize,
    garage_get_calls: usize,
    garage_leaked_auth: bool,
    download_bytes: Vec<u8>,
}

struct MockApiServer {
    base_url: String,
    state: Arc<Mutex<MockServerState>>,
    stop: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
    garage_handle: Option<std::thread::JoinHandle<()>>,
}

impl MockApiServer {
    fn spawn(ws_id: Uuid, loc_id: Uuid, item_id: Uuid) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();

        let garage_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        garage_listener.set_nonblocking(true).unwrap();
        let garage_addr = garage_listener.local_addr().unwrap();
        let garage_base_url = format!("http://{garage_addr}");

        let state = Arc::new(Mutex::new(MockServerState {
            server_qty: 1,
            cursor: 10,
            ..MockServerState::default()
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
                        if let Some(req) = read_http_request(&stream) {
                            let mut st = g_state.lock().unwrap();
                            if req.headers.contains_key("authorization")
                                || req.headers.contains_key("x-workspace-id")
                                || req.headers.contains_key("x-device-id")
                            {
                                st.garage_leaked_auth = true;
                            }
                            if req.method == "GET" {
                                st.garage_get_calls += 1;
                                let payload = if st.download_bytes.is_empty() {
                                    b"\x89PNG\r\n\x1a\nMOCKPNG".to_vec()
                                } else {
                                    st.download_bytes.clone()
                                };
                                let hdr = format!(
                                    "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                    payload.len()
                                );
                                let _ = stream.write_all(hdr.as_bytes());
                                let _ = stream.write_all(&payload);
                            } else {
                                st.garage_put_calls += 1;
                                let _ = stream.write_all(
                                    b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                                );
                            }
                            let _ = stream.flush();
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => break,
                }
            }
        });

        let srv_state = Arc::clone(&state);
        let srv_stop = Arc::clone(&stop);
        let srv_garage_url = garage_base_url;
        let issuer_url = format!("http://{addr}/application/o/magatzem/");

        let handle = std::thread::spawn(move || {
            while !srv_stop.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                        let Some(ParsedHttpRequest {
                            method,
                            path,
                            headers,
                            body: body_buf,
                        }) = read_http_request(&stream)
                        else {
                            continue;
                        };

                        let (status, json) =
                            if method == "GET" && path == "/v1/auth/config" {
                                let cfg = AuthPublicConfigDto {
                                    provider: "authentik".to_string(),
                                    issuer_url: issuer_url.clone(),
                                    audience: "magatzem-desktop".to_string(),
                                    client_id: Some("magatzem-desktop".to_string()),
                                    native_login_enabled: true,
                                };
                                ("200 OK", serde_json::to_string(&cfg).unwrap())
                            } else if method == "GET"
                                && path
                                    == "/application/o/magatzem/.well-known/openid-configuration"
                            {
                                let doc = OidcDiscoveryDocument {
                                    issuer: issuer_url.clone(),
                                    authorization_endpoint: format!(
                                        "http://{addr}/application/o/authorize/"
                                    ),
                                    token_endpoint: format!("http://{addr}/application/o/token/"),
                                    end_session_endpoint: None,
                                };
                                ("200 OK", serde_json::to_string(&doc).unwrap())
                            } else if method == "POST" && path == "/application/o/token/" {
                                let form = String::from_utf8_lossy(&body_buf);
                                let mut st = srv_state.lock().unwrap();
                                if form.contains("grant_type=refresh_token") {
                                    st.oidc_refresh_calls += 1;
                                }
                                if st.force_401 {
                                    (
                                        "401 Unauthorized",
                                        r#"{"error":"invalid_grant","error_description":"revoked"}"#
                                            .to_string(),
                                    )
                                } else if form.contains("grant_type=refresh_token") {
                                    let tok = OidcTokenResponse {
                                        access_token: "e2e-access-token-v2".to_string(),
                                        token_type: Some("Bearer".to_string()),
                                        expires_in: Some(900),
                                        refresh_token: Some("e2e-refresh-token-v2".to_string()),
                                        id_token: None,
                                        scope: Some("openid profile email offline_access".to_string()),
                                    };
                                    ("200 OK", serde_json::to_string(&tok).unwrap())
                                } else {
                                    st.oidc_exchange_calls += 1;
                                    assert!(form.contains("grant_type=authorization_code"));
                                    assert!(form.contains("code_verifier="));
                                    let tok = OidcTokenResponse {
                                        access_token: "e2e-access-token".to_string(),
                                        token_type: Some("Bearer".to_string()),
                                        expires_in: Some(900),
                                        refresh_token: Some("e2e-refresh-token".to_string()),
                                        id_token: None,
                                        scope: Some("openid profile email offline_access".to_string()),
                                    };
                                    ("200 OK", serde_json::to_string(&tok).unwrap())
                                }
                            } else if !is_authorized(&headers, &srv_state) {
                                (
                                    "401 Unauthorized",
                                    r#"{"error":{"code":"UNAUTHORIZED","message":"token expired"}}"#
                                        .to_string(),
                                )
                            } else if method == "GET" && path == "/v1/auth/me" {
                                let mut st = srv_state.lock().unwrap();
                                if headers.contains_key("x-workspace-id") {
                                    st.auth_me_saw_workspace_header = true;
                                }
                                let mut workspaces = vec![WorkspaceSummaryDto {
                                    workspace_id: ws_id,
                                    name: "Almacén Norte".to_string(),
                                    time_zone: "UTC".to_string(),
                                    default_currency: "EUR".to_string(),
                                    status: "active".to_string(),
                                    role: WorkspaceRole::Owner,
                                    inventory_read: PermissionGrant::Granted,
                                    inventory_use: PermissionGrant::Granted,
                                    inventory_manage: PermissionGrant::Granted,
                                    analytics_read: PermissionGrant::Granted,
                                }];
                                if let Some(extra_id) = st.extra_workspace_id {
                                    workspaces.push(WorkspaceSummaryDto {
                                        workspace_id: extra_id,
                                        name: "Almacén Sur".to_string(),
                                        time_zone: "UTC".to_string(),
                                        default_currency: "EUR".to_string(),
                                        status: "active".to_string(),
                                        role: WorkspaceRole::Member,
                                        inventory_read: PermissionGrant::Granted,
                                        inventory_use: PermissionGrant::Granted,
                                        inventory_manage: PermissionGrant::Granted,
                                        analytics_read: PermissionGrant::Granted,
                                    });
                                }
                                let me = UserProfileDto {
                                    user_id: Uuid::now_v7(),
                                    email: "operador@magatzem.local".to_string(),
                                    full_name: "Operador E2E".to_string(),
                                    status: "active".to_string(),
                                    workspaces,
                                };
                                ("200 OK", serde_json::to_string(&me).unwrap())
                            } else if method == "GET" && path == "/v1/workspaces/current" {
                                let mut st = srv_state.lock().unwrap();
                                let header_ws = headers.get("x-workspace-id").cloned();
                                st.workspaces_current_headers.push(header_ws.clone());
                                let active_ws = header_ws
                                    .as_deref()
                                    .and_then(|raw| Uuid::parse_str(raw).ok())
                                    .unwrap_or(ws_id);
                                let name = if Some(active_ws) == st.extra_workspace_id {
                                    "Almacén Sur"
                                } else {
                                    "Almacén Norte"
                                };
                                let ws_dto = sample_workspace_dto(active_ws, name);
                                ("200 OK", serde_json::to_string(&ws_dto).unwrap())
                            } else if method == "GET" && path == "/v1/sync/snapshot" {
                                let st = srv_state.lock().unwrap();
                                let active_ws = headers
                                    .get("x-workspace-id")
                                    .and_then(|raw| Uuid::parse_str(raw).ok())
                                    .unwrap_or(ws_id);
                                let name = if Some(active_ws) == st.extra_workspace_id {
                                    "Almacén Sur"
                                } else {
                                    "Almacén Norte"
                                };
                                let snap = SyncSnapshotResponse {
                                    cursor: st.cursor,
                                    generated_at: "2026-12-18T10:00:00Z".to_string(),
                                    workspace: sample_workspace_dto(active_ws, name),
                                    locations: vec![LocationDto {
                                        id: loc_id,
                                        workspace_id: active_ws,
                                        parent_id: None,
                                        name: "Estantería A".to_string(),
                                        code: "EST-A".to_string(),
                                        location_type: LocationType::Rack,
                                        location_role: LocationRole::PickFace,
                                        qr_token: "QR-LOC-A".to_string(),
                                        rfid_epc: None,
                                        map_x: Some("12.5000".to_string()),
                                        map_y: Some("4.2500".to_string()),
                                        status: EntityStatus::Active,
                                        version: 1,
                                        updated_at: "2026-12-18T10:00:00Z".to_string(),
                                    }],
                                    suppliers: Vec::new(),
                                    categories: Vec::new(),
                                    items: vec![ItemDto {
                                        id: item_id,
                                        workspace_id: active_ws,
                                        sku: Some("GLV-E2E".to_string()),
                                        barcode: Some("7509901".to_string()),
                                        qr_token: "QR-ITEM-GLV".to_string(),
                                        name: "Guantes nitrilo E2E".to_string(),
                                        photo_media_id: None,
                                        template_item_code: None,
                                        item_kind: ItemKind::Consumable,
                                        category: "EPP".to_string(),
                                        custom_attributes: serde_json::json!({}),
                                        base_unit: CountingUnit::Box,
                                        pack_size_note: None,
                                        thresholds: StockThresholds::new(2, 10).unwrap(),
                                        safety_stock_days: 5,
                                        ordering_cost: None,
                                        holding_cost_annual: None,
                                        preferred_supplier_id: None,
                                        default_location_id: Some(loc_id),
                                        asset_status: None,
                                        maintenance_notes: None,
                                        next_maintenance_date: None,
                                        last_unit_cost: None,
                                        last_sale_price: None,
                                        currency: None,
                                        notes: None,
                                        status: EntityStatus::Active,
                                        version: 1,
                                        updated_at: "2026-12-18T10:00:00Z".to_string(),
                                    }],
                                    item_uoms: Vec::new(),
                                    stock_balances: vec![StockBalanceDto {
                                        workspace_id: active_ws,
                                        item_id,
                                        location_id: loc_id,
                                        qty_on_hand: st.server_qty,
                                        updated_at: "2026-12-18T10:00:00Z".to_string(),
                                    }],
                                    batches: Vec::new(),
                                    rfid_tags: Vec::new(),
                                    movements: Vec::new(),
                                    restock_orders: Vec::new(),
                                    restock_order_items: Vec::new(),
                                    cycle_counts: Vec::new(),
                                    incidents: Vec::new(),
                                };
                                ("200 OK", serde_json::to_string(&snap).unwrap())
                            } else if method == "POST" && path == "/v1/sync/operations" {
                                let req_val: serde_json::Value =
                                    serde_json::from_slice(&body_buf).unwrap();
                                let op_id = Uuid::parse_str(
                                    req_val["operations"][0]["operationId"].as_str().unwrap(),
                                )
                                .unwrap();
                                let mut st = srv_state.lock().unwrap();
                                st.pushed_op_ids.push(op_id);
                                let receipt = if st.restocked || st.server_qty >= 5 {
                                    st.server_qty = st.server_qty.saturating_sub(1);
                                    st.cursor += 1;
                                    SyncOperationReceipt::new(
                                        op_id,
                                        SyncOperationStatus::Applied,
                                        Some(st.cursor),
                                        None,
                                        None,
                                        None,
                                    )
                                    .unwrap()
                                } else {
                                    SyncOperationReceipt::new(
                                        op_id,
                                        SyncOperationStatus::Conflict,
                                        None,
                                        Some(ApiErrorCode::InsufficientStock),
                                        Some("Saldo insuficiente remoto".to_string()),
                                        Some(serde_json::json!({ "availableQty": st.server_qty })),
                                    )
                                    .unwrap()
                                };
                                let resp = SyncOperationsResponse {
                                    results: vec![receipt],
                                };
                                ("200 OK", serde_json::to_string(&resp).unwrap())
                            } else if method == "POST"
                                && path.starts_with("/v1/sync/conflicts/")
                                && path.ends_with("/resolve")
                            {
                                let path_op_id = path
                                    .strip_prefix("/v1/sync/conflicts/")
                                    .and_then(|s| s.strip_suffix("/resolve"))
                                    .and_then(|id| Uuid::parse_str(id).ok())
                                    .unwrap();
                                let mut req: ResolveEscalatedConflictRequest =
                                    serde_json::from_slice(&body_buf).unwrap();
                                req.operation_id = path_op_id;
                                let mut st = srv_state.lock().unwrap();
                                if st.phase1_resolve_404 {
                                    (
                                        "404 Not Found",
                                        r#"{"error":{"code":"NOT_FOUND","message":"Endpoint habilitado en Fase 2"}}"#
                                            .to_string(),
                                    )
                                } else {
                                    match req.resolution {
                                        ConflictResolutionKind::Retry => {
                                            st.resolve_calls += 1;
                                        }
                                        ConflictResolutionKind::Discard => {
                                            st.discard_calls += 1;
                                        }
                                    }
                                    let ack = ResolveEscalatedConflictResponse {
                                        operation_id: req.operation_id,
                                        resolution: req.resolution,
                                        resolved_at: "2026-12-18T10:05:00Z".to_string(),
                                        action: Some("RecordMovement".to_string()),
                                        status: Some("conflict".to_string()),
                                        resolved_by_user_id: Some(Uuid::now_v7()),
                                        pending_review_count: Some(0),
                                        note: req.note,
                                        replacement_operation_id: req.replacement_operation_id,
                                    };
                                    ("200 OK", serde_json::to_string(&ack).unwrap())
                                }
                            } else if method == "POST" && path == "/v1/media/presign-upload" {
                                let req_val: serde_json::Value =
                                    serde_json::from_slice(&body_buf).unwrap();
                                let media_id = Uuid::parse_str(
                                    req_val["mediaId"].as_str().unwrap(),
                                )
                                .unwrap();
                                srv_state.lock().unwrap().presign_upload_calls += 1;
                                let mut required_headers = BTreeMap::new();
                                required_headers
                                    .insert("Content-Type".to_string(), "image/jpeg".to_string());
                                let resp = PresignUploadResponse {
                                    media_id,
                                    upload_url: format!("{srv_garage_url}/upload/{media_id}"),
                                    expires_at: "2026-12-18T11:00:00Z".to_string(),
                                    required_headers,
                                };
                                ("201 Created", serde_json::to_string(&resp).unwrap())
                            } else if method == "GET"
                                && path.starts_with("/v1/media/")
                                && path.ends_with("/presign-download")
                            {
                                srv_state.lock().unwrap().presign_download_calls += 1;
                                let id_str = path
                                    .trim_start_matches("/v1/media/")
                                    .trim_end_matches("/presign-download");
                                let media_id = Uuid::parse_str(id_str).unwrap();
                                let resp = magatzem_sync::contracts::PresignDownloadResponse {
                                    media_id,
                                    download_url: format!("{srv_garage_url}/download/{media_id}"),
                                    expires_at: "2026-12-18T11:00:00Z".to_string(),
                                };
                                ("200 OK", serde_json::to_string(&resp).unwrap())
                            } else if method == "POST"
                                && path.starts_with("/v1/media/")
                                && path.ends_with("/confirm")
                            {
                                let id_str = path
                                    .trim_start_matches("/v1/media/")
                                    .trim_end_matches("/confirm");
                                let media_id = Uuid::parse_str(id_str).unwrap();
                                srv_state.lock().unwrap().confirm_media_calls += 1;
                                let resp = ConfirmMediaResponse {
                                    media_id,
                                    status: "ready".to_string(),
                                    confirmed_at: Some("2026-12-18T10:06:00Z".to_string()),
                                };
                                ("200 OK", serde_json::to_string(&resp).unwrap())
                            } else if method == "GET" && path.starts_with("/v1/sync/changes") {
                                let cursor_param: i64 = path
                                    .split("cursor=")
                                    .nth(1)
                                    .and_then(|s| s.split('&').next())
                                    .and_then(|s| s.parse().ok())
                                    .unwrap_or(0);
                                let st = srv_state.lock().unwrap();
                                let changes = if st.cursor > cursor_param {
                                    SyncChangesResponse {
                                        cursor: cursor_param,
                                        next_cursor: st.cursor,
                                        has_more: false,
                                        requires_snapshot: false,
                                        changes: vec![SyncChangeLogDto {
                                            seq: st.cursor,
                                            audience: SyncAudienceDto::Inventory,
                                            entity_type: "stock_balance".to_string(),
                                            entity_id: Uuid::now_v7(),
                                            change_kind: SyncChangeKindDto::Upsert,
                                            payload: serde_json::to_value(StockBalanceDto {
                                                workspace_id: ws_id,
                                                item_id,
                                                location_id: loc_id,
                                                qty_on_hand: st.server_qty,
                                                updated_at: "2026-12-18T10:02:00Z".to_string(),
                                            })
                                            .unwrap(),
                                            occurred_at: "2026-12-18T10:02:00Z".to_string(),
                                        }],
                                    }
                                } else {
                                    SyncChangesResponse {
                                        cursor: st.cursor,
                                        next_cursor: st.cursor,
                                        has_more: false,
                                        requires_snapshot: false,
                                        changes: Vec::new(),
                                    }
                                };
                                ("200 OK", serde_json::to_string(&changes).unwrap())
                            } else if method == "GET" && path == "/v1/sync/stream" {
                                (
                                    "404 Not Found",
                                    r#"{"error":{"code":"NOT_FOUND","message":"sse disabled"}}"#
                                        .to_string(),
                                )
                            } else {
                                (
                                    "404 Not Found",
                                    r#"{"error":{"code":"NOT_FOUND","message":"not found"}}"#
                                        .to_string(),
                                )
                            };

                        let resp = format!(
                            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{json}",
                            json.len()
                        );
                        let _ = stream.write_all(resp.as_bytes());
                        let _ = stream.flush();
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => break,
                }
            }
        });

        Self {
            base_url: format!("http://{addr}"),
            state,
            stop,
            handle: Some(handle),
            garage_handle: Some(garage_handle),
        }
    }
}

impl Drop for MockApiServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
        if let Some(handle) = self.garage_handle.take() {
            let _ = handle.join();
        }
    }
}

fn is_authorized(headers: &BTreeMap<String, String>, state: &Mutex<MockServerState>) -> bool {
    let st = state.lock().unwrap();
    if st.force_401 {
        return false;
    }
    let Some(auth) = headers.get("authorization") else {
        return false;
    };
    if st.require_token_v2 {
        auth == "Bearer e2e-access-token-v2"
    } else {
        auth == "Bearer e2e-access-token" || auth == "Bearer e2e-access-token-v2"
    }
}

fn sample_workspace_dto(ws_id: Uuid, name: &str) -> WorkspaceCurrentDto {
    WorkspaceCurrentDto {
        workspace_id: ws_id,
        name: name.to_string(),
        time_zone: "UTC".to_string(),
        default_currency: "EUR".to_string(),
        status: Some("active".to_string()),
        role: WorkspaceRole::Owner,
        permissions: WorkspacePermissions::owner_all(),
        updated_at: Some("2026-12-18T10:00:00Z".to_string()),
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
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).unwrap_or(0) == 0 {
        return None;
    }
    let mut headers = BTreeMap::new();
    let mut content_len = 0usize;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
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
        let _ = reader.read_exact(&mut body);
    }
    let mut parts = request_line.split_whitespace();
    let method = parts.next()?.to_string();
    let path = parts.next()?.to_string();
    Some(ParsedHttpRequest {
        method,
        path,
        headers,
        body,
    })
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

fn simulate_loopback_browser_redirect(authorize_url: &str) {
    assert_eq!(
        query_param(authorize_url, "code_challenge_method").as_deref(),
        Some("S256")
    );
    let redirect_uri = query_param(authorize_url, "redirect_uri").unwrap();
    let state = query_param(authorize_url, "state").unwrap();
    let stripped = redirect_uri.strip_prefix("http://").unwrap();
    let (host_port, path) = stripped.split_once('/').unwrap();
    let mut stream = TcpStream::connect(host_port).unwrap();
    let req = format!(
        "GET /{path}?code=auth-code-e2e&state={state} HTTP/1.1\r\nHost: {host_port}\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(req.as_bytes()).unwrap();
    stream.flush().unwrap();
}

async fn wait_until<F>(cx: &mut VisualTestContext, timeout: Duration, mut cond: F)
where
    F: FnMut(&mut VisualTestContext) -> bool,
{
    let deadline = Instant::now() + timeout;
    loop {
        cx.run_until_parked();
        if cond(cx) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for async UI condition"
        );
        std::thread::sleep(Duration::from_millis(15));
    }
}

#[gpui::test]
async fn authentik_pkce_login_bootstrap_silent_sync_and_token_refresh_e2e(
    cx: &mut gpui::TestAppContext,
) {
    // Allow OS-thread SyncWorker + TCP server I/O to wake GPUI's test executor deterministically.
    // Source: https://docs.rs/gpui/0.3.0/gpui/struct.BackgroundExecutor.html#method.allow_parking
    cx.executor().allow_parking();

    let temp = TempDir::new("authentik-e2e");
    let db_path = temp.db_path();
    let ws_id = Uuid::now_v7();
    let loc_id = Uuid::now_v7();
    let item_id = Uuid::now_v7();
    let server = MockApiServer::spawn(ws_id, loc_id, item_id);
    let session_store = Arc::new(InMemorySessionStore::new());
    let opened_urls: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let opened_urls_cb = Arc::clone(&opened_urls);

    let url_opener: UrlOpenHandler = Arc::new(move |url, _cx| {
        opened_urls_cb.lock().unwrap().push(url.to_string());
        let url_owned = url.to_string();
        std::thread::spawn(move || {
            simulate_loopback_browser_redirect(&url_owned);
        });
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

    let window = cx
        .update(move |cx| {
            cx.open_window(Default::default(), move |window, cx| {
                cx.new(|cx| {
                    DesktopRootView::from_remote_config_with_url_opener(
                        db_path,
                        cfg,
                        session_store,
                        url_opener,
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
    let dash = root.read_with(&cx, |r, _| r.dashboard().clone());

    // 1. Empty DB without session opens goauthentik PKCE panel cleanly without legacy password inputs.
    wait_until(&mut cx, Duration::from_secs(5), |cx| {
        dash.read_with(cx, |v, _| v.auth_prompt_visible())
    })
    .await;
    cx.run_until_parked();
    assert!(cx.debug_bounds("auth-panel").is_some());
    assert!(cx.debug_bounds("login-email-input").is_none());
    let start_bounds = cx.debug_bounds("auth-start-btn").unwrap();
    assert!(start_bounds.size.height >= gpui::px(QUICK_ACTION_MIN_PX));
    cx.simulate_click(start_bounds.center(), Modifiers::none());

    // 2. PKCE loopback completes -> /v1/auth/me (no X-Workspace-Id) -> /v1/workspaces/current (with X-Workspace-Id) -> snapshot.
    wait_until(&mut cx, Duration::from_secs(5), |cx| {
        dash.read_with(cx, |v, _| {
            !v.auth_prompt_visible()
                && v.data().rows.len() == 1
                && v.data().rows[0].accepted_qty == 1
        })
    })
    .await;
    assert_eq!(opened_urls.lock().unwrap().len(), 1);

    // 3. Require v2 token + restock to 5, trigger -1 -> single-flight OIDC refresh_token upgrades cleanly + pushes -1 -> qty 4!
    {
        let mut st = server.state.lock().unwrap();
        st.server_qty = 5;
        st.cursor += 1;
        st.restocked = true;
        st.require_token_v2 = true;
    }
    dash.update_in(&mut cx, |v, window, cx| {
        assert!(v.trigger_quick_adjust(item_id, Some(loc_id), -1, window, cx));
    });
    wait_until(&mut cx, Duration::from_secs(5), |cx| {
        dash.read_with(cx, |v, _| {
            v.data().rows[0].accepted_qty == 4 && v.data().rows[0].pending_delta == 0
        })
    })
    .await;

    // 4. Persistent 401 refresh failure opens auth prompt cleanly.
    server.state.lock().unwrap().force_401 = true;
    dash.update_in(&mut cx, |v, window, cx| {
        assert!(v.trigger_quick_adjust(item_id, Some(loc_id), -1, window, cx));
    });
    wait_until(&mut cx, Duration::from_secs(5), |cx| {
        dash.read_with(cx, |v, _| v.auth_prompt_visible())
    })
    .await;

    let st = server.state.lock().unwrap();
    assert_eq!(st.oidc_exchange_calls, 1);
    assert_eq!(st.oidc_refresh_calls, 2);
    assert!(!st.auth_me_saw_workspace_header);
    assert!(st.workspaces_current_headers.iter().all(|h| h.is_some()));
}

#[gpui::test]
async fn authentik_cancel_and_multi_workspace_selector_e2e(cx: &mut gpui::TestAppContext) {
    cx.executor().allow_parking();

    let temp = TempDir::new("authentik-cancel-multi");
    let db_path = temp.db_path();
    let ws_1 = Uuid::now_v7();
    let ws_2 = Uuid::now_v7();
    let loc_id = Uuid::now_v7();
    let item_id = Uuid::now_v7();
    let server = MockApiServer::spawn(ws_1, loc_id, item_id);
    server.state.lock().unwrap().extra_workspace_id = Some(ws_2);

    let session_store = Arc::new(InMemorySessionStore::new());
    let respond_redirect = Arc::new(AtomicBool::new(false));
    let respond_redirect_cb = Arc::clone(&respond_redirect);
    let url_opener: UrlOpenHandler = Arc::new(move |url, _cx| {
        if respond_redirect_cb.load(Ordering::SeqCst) {
            let url_owned = url.to_string();
            std::thread::spawn(move || {
                simulate_loopback_browser_redirect(&url_owned);
            });
        }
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

    let window = cx
        .update(move |cx| {
            cx.open_window(Default::default(), move |window, cx| {
                cx.new(|cx| {
                    DesktopRootView::from_remote_config_with_url_opener(
                        db_path,
                        cfg,
                        session_store,
                        url_opener,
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
    let dash = root.read_with(&cx, |r, _| r.dashboard().clone());

    // 1. Start Authentik login without browser redirect -> cancel must unblock immediately.
    wait_until(&mut cx, Duration::from_secs(5), |cx| {
        dash.read_with(cx, |v, _| v.auth_prompt_visible())
    })
    .await;
    cx.run_until_parked();
    let start_bounds = cx.debug_bounds("auth-start-btn").unwrap();
    cx.simulate_click(start_bounds.center(), Modifiers::none());

    wait_until(&mut cx, Duration::from_secs(5), |cx| {
        dash.read_with(cx, |v, _| v.auth_waiting_browser())
    })
    .await;
    cx.run_until_parked();
    let cancel_bounds = cx.debug_bounds("auth-cancel-btn").unwrap();
    assert!(cancel_bounds.size.height >= gpui::px(QUICK_ACTION_MIN_PX));
    cx.simulate_click(cancel_bounds.center(), Modifiers::none());

    wait_until(&mut cx, Duration::from_secs(5), |cx| {
        dash.read_with(cx, |v, _| !v.auth_waiting_browser() && v.auth_prompt_visible())
    })
    .await;

    // 2. Retry with redirect enabled -> /v1/auth/me returns 2 workspaces -> pick ws_2 -> loads Almacén Sur!
    respond_redirect.store(true, Ordering::SeqCst);
    cx.run_until_parked();
    let start_bounds = cx.debug_bounds("auth-start-btn").unwrap();
    cx.simulate_click(start_bounds.center(), Modifiers::none());

    wait_until(&mut cx, Duration::from_secs(5), |cx| {
        dash.read_with(cx, |v, _| v.workspace_choices().len() == 2)
    })
    .await;
    cx.run_until_parked();
    let ws2_sel: &'static str = Box::leak(format!("ws-choice-{ws_2}").into_boxed_str());
    let ws2_bounds = cx.debug_bounds(ws2_sel).unwrap();
    assert!(ws2_bounds.size.height >= gpui::px(QUICK_ACTION_MIN_PX));
    cx.simulate_click(ws2_bounds.center(), Modifiers::none());

    wait_until(&mut cx, Duration::from_secs(5), |cx| {
        dash.read_with(cx, |v, _| {
            !v.auth_prompt_visible() && v.data().workspace_name == "Almacén Sur"
        })
    })
    .await;
}

#[gpui::test]
async fn phase1_404_resolve_allows_retry_discard_and_media_garage_with_clear_notice_e2e(
    cx: &mut gpui::TestAppContext,
) {
    cx.executor().allow_parking();

    let temp = TempDir::new("phase1-reconcile-media");
    let db_path = temp.db_path();
    let ws_id = Uuid::now_v7();
    let loc_id = Uuid::now_v7();
    let item_id = Uuid::now_v7();
    let server = MockApiServer::spawn(ws_id, loc_id, item_id);
    server.state.lock().unwrap().phase1_resolve_404 = true;

    let photo_path = temp.path.join("broken_rack.jpg");
    std::fs::write(&photo_path, b"JPEG-PHOTO-E2E").unwrap();
    let digest = compute_file_digest(&mut std::fs::File::open(&photo_path).unwrap()).unwrap();

    let media_id = {
        let mut storage = Storage::open(&db_path).unwrap();
        let rec = storage
            .enqueue_offline_media(OfflineMediaInput {
                media_id: None,
                purpose: MediaPurpose::IncidentPhoto,
                local_path: photo_path.to_string_lossy().into_owned(),
                mime_type: "image/jpeg".to_string(),
                byte_size: digest.byte_size,
                sha256: digest.sha256,
            })
            .unwrap();
        storage
            .update_media_upload_status(
                rec.media_id,
                MediaUploadStatus::Failed,
                Some("503 Garage temporal"),
            )
            .unwrap();
        rec.media_id
    };

    let session_store = Arc::new(InMemorySessionStore::new());
    session_store
        .save(&StoredSession {
            auth_mode: SessionAuthMode::Oidc,
            access_token: "e2e-access-token".to_string(),
            refresh_token: Some("e2e-refresh-token".to_string()),
            expires_at: None,
            workspace_id: Some(ws_id),
            user_email: Some("operador@magatzem.local".to_string()),
            user_full_name: Some("Operador E2E".to_string()),
            issuer_url: Some(server.base_url.clone()),
            token_endpoint: Some(format!("{}/application/o/token/", server.base_url)),
            client_id: Some("magatzem-desktop".to_string()),
        })
        .unwrap();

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

    let window = cx
        .update(move |cx| {
            cx.open_window(Default::default(), move |window, cx| {
                cx.new(|cx| {
                    DesktopRootView::from_remote_config_with_url_opener(
                        db_path,
                        cfg,
                        session_store,
                        Arc::new(|_, _| {}),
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
    let dash = root.read_with(&cx, |r, _| r.dashboard().clone());

    // 1. Wait for initial snapshot + failed media badge in «Por revisar».
    wait_until(&mut cx, Duration::from_secs(5), |cx| {
        dash.read_with(cx, |v, _| {
            !v.auth_prompt_visible()
                && v.data().rows.len() == 1
                && v.data().failed_media.len() == 1
                && v.data().effective_pending_review_count() == 1
        })
    })
    .await;

    // 2. Trigger -1 -> server returns INSUFFICIENT_STOCK with `message` -> tray shows 2 entries.
    dash.update_in(&mut cx, |v, window, cx| {
        assert!(v.trigger_quick_adjust(item_id, Some(loc_id), -1, window, cx));
    });
    wait_until(&mut cx, Duration::from_secs(5), |cx| {
        dash.read_with(cx, |v, _| v.data().effective_pending_review_count() == 2)
    })
    .await;

    let review_card = cx.debug_bounds("alert-pending-review").unwrap();
    cx.simulate_click(review_card.center(), Modifiers::none());
    cx.run_until_parked();
    let op_discard = dash.read_with(&cx, |v, _| v.data().pending_review[0].operation_id);
    let discard_sel: &'static str =
        Box::leak(format!("review-discard-{op_discard}").into_boxed_str());
    let discard_bounds = cx.debug_bounds(discard_sel).unwrap();
    assert!(discard_bounds.size.height >= gpui::px(QUICK_ACTION_MIN_PX));
    cx.simulate_click(discard_bounds.center(), Modifiers::none());

    // Discard succeeds locally even with Phase 1 HTTP 404 on /resolve, showing clear Spanish notice.
    wait_until(&mut cx, Duration::from_secs(5), |cx| {
        dash.read_with(cx, |v, _| {
            v.data().pending_review.is_empty()
                && v.data().failed_media.len() == 1
                && v.feedback_banner()
                    .is_some_and(|b| b.contains("Fase 1") && b.contains("404"))
        })
    })
    .await;

    // 3. Trigger another conflict, restock server to 5, and retry via Phase 1 fallback!
    dash.update_in(&mut cx, |v, window, cx| {
        assert!(v.trigger_quick_adjust(item_id, Some(loc_id), -1, window, cx));
    });
    wait_until(&mut cx, Duration::from_secs(5), |cx| {
        dash.read_with(cx, |v, _| v.data().pending_review.len() == 1)
    })
    .await;
    {
        let mut st = server.state.lock().unwrap();
        st.server_qty = 5;
        st.cursor += 1;
        st.restocked = true;
    }
    cx.run_until_parked();
    let op_retry = dash.read_with(&cx, |v, _| v.data().pending_review[0].operation_id);
    let retry_sel: &'static str = Box::leak(format!("review-retry-{op_retry}").into_boxed_str());
    let retry_bounds = cx.debug_bounds(retry_sel).unwrap();
    assert!(retry_bounds.size.height >= gpui::px(QUICK_ACTION_MIN_PX));
    cx.simulate_click(retry_bounds.center(), Modifiers::none());

    wait_until(&mut cx, Duration::from_secs(5), |cx| {
        dash.read_with(cx, |v, _| {
            v.data().pending_review.is_empty()
                && v.data().rows[0].accepted_qty == 4
                && v.feedback_banner()
                    .is_some_and(|b| b.contains("Fase 1"))
        })
    })
    .await;

    // 4. Retry failed media -> presign -> Garage isolated PUT -> confirm -> tray clears.
    let media_sel: &'static str =
        Box::leak(format!("review-media-retry-{media_id}").into_boxed_str());
    cx.run_until_parked();
    let media_bounds = cx.debug_bounds(media_sel).unwrap();
    assert!(media_bounds.size.height >= gpui::px(QUICK_ACTION_MIN_PX));
    cx.simulate_click(media_bounds.center(), Modifiers::none());

    wait_until(&mut cx, Duration::from_secs(5), |cx| {
        dash.read_with(cx, |v, _| v.data().effective_pending_review_count() == 0)
    })
    .await;
    cx.run_until_parked();
    assert!(cx.debug_bounds("review-panel").is_none());
    assert!(cx.debug_bounds("alert-pending-review").is_none());

    let st = server.state.lock().unwrap();
    assert_eq!(st.presign_upload_calls, 1);
    assert_eq!(st.garage_put_calls, 1);
    assert_eq!(st.confirm_media_calls, 1);
    assert!(!st.garage_leaked_auth);
}

#[gpui::test]
async fn offline_desktop_config_never_prompts_login(cx: &mut gpui::TestAppContext) {
    let temp = TempDir::new("offline-config");
    let db_path = temp.db_path();

    let window = cx
        .update(|cx| {
            cx.open_window(Default::default(), |window, cx| {
                cx.new(|cx| DesktopRootView::from_desktop_config(db_path, None, window, cx))
            })
        })
        .await
        .unwrap();

    let mut cx = VisualTestContext::from_window(window.into(), cx);
    let root = window.root(&mut cx).unwrap();
    let dash = root.read_with(&cx, |r, _| r.dashboard().clone());

    wait_until(&mut cx, Duration::from_secs(5), |cx| {
        dash.read_with(cx, |v, _| !v.data().rows.is_empty())
    })
    .await;

    dash.read_with(&cx, |v, _| {
        assert!(!v.auth_prompt_visible());
        assert!(v.fatal_error().is_none());
    });
}

#[test]
fn ensure_cached_media_downloads_via_garage_off_ui_thread_and_preserves_auth_isolation() {
    use magatzem_desktop::app_service::DesktopAppService;
    use magatzem_desktop::sync_worker::{SyncUiEvent, SyncWorkerHandle};
    use magatzem_sync::{InMemorySessionStore, SessionStore, StoredSession};

    let temp = TempDir::new("ensure-cached-media");
    let ws_id = Uuid::now_v7();
    let loc_id = Uuid::now_v7();
    let item_id = Uuid::now_v7();
    let remote_media_id = Uuid::now_v7();
    let server = MockApiServer::spawn(ws_id, loc_id, item_id);
    let expected_bytes = b"\x89PNG\r\n\x1a\nDOWNLOADED".to_vec();
    server.state.lock().unwrap().download_bytes = expected_bytes.clone();

    let session_store = Arc::new(InMemorySessionStore::new());
    session_store
        .save(&StoredSession {
            auth_mode: SessionAuthMode::Oidc,
            access_token: "e2e-access-token".to_string(),
            refresh_token: Some("e2e-refresh-token".to_string()),
            expires_at: Some("2099-01-01T00:00:00Z".to_string()),
            workspace_id: Some(ws_id),
            user_email: Some("operador@magatzem.local".to_string()),
            user_full_name: Some("Operador E2E".to_string()),
            issuer_url: Some(format!("{}/application/o/magatzem/", server.base_url)),
            token_endpoint: Some(format!("{}/application/o/token/", server.base_url)),
            client_id: Some("magatzem-desktop".to_string()),
        })
        .unwrap();

    let cfg = DesktopSyncConfig {
        api_base_url: server.base_url.clone(),
        media_cache_dir: temp.cache_dir(),
        oidc_client_id: None,
        oidc_redirect_uri: None,
        preferred_workspace_id: Some(ws_id),
        poll_interval: Duration::from_secs(60),
        sse_config: SseConfig::default(),
        engine_config: SyncEngineConfig::default(),
    };
    let service = DesktopAppService::open_for_remote(temp.db_path()).unwrap();
    let (mut worker, rx) =
        SyncWorkerHandle::spawn(service.storage_handle(), cfg, session_store).unwrap();

    // Wait for initial snapshot so workspace_id is bootstrapped before downloading media.
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut ready = false;
    while Instant::now() < deadline && !ready {
        if let Ok(SyncUiEvent::DashboardRefreshed(d)) = rx.try_recv()
            && !d.rows.is_empty()
        {
            ready = true;
        } else {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    assert!(ready);

    worker.ensure_cached_media(
        remote_media_id,
        magatzem_storage::MediaPurpose::ItemPhoto,
        Some("image/png".to_string()),
    );

    let mut cached_path = None;
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline && cached_path.is_none() {
        if let Ok(SyncUiEvent::MediaCached {
            media_id,
            local_path,
        }) = rx.try_recv()
            && media_id == remote_media_id
        {
            cached_path = Some(local_path);
        } else {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    let path = cached_path.expect("expected SyncUiEvent::MediaCached");
    assert_eq!(std::fs::read(&path).unwrap(), expected_bytes);

    let st = server.state.lock().unwrap();
    assert_eq!(st.presign_download_calls, 1);
    assert_eq!(st.garage_get_calls, 1);
    assert!(!st.garage_leaked_auth);

    drop(st);
    worker.shutdown();
}

#[gpui::test]
async fn native_login_refresh_sse_revoked_and_logout_without_browser_e2e(
    cx: &mut gpui::TestAppContext,
) {
    // Allow OS-thread SyncWorker + TCP server I/O to wake GPUI's test executor deterministically.
    // Source: https://docs.rs/gpui/0.3.0/gpui/struct.BackgroundExecutor.html#method.allow_parking
    cx.executor().allow_parking();

    use magatzem_sync::contracts::{
        AuthLoginRequestDto, AuthLogoutRequestDto, AuthRefreshRequestDto, AuthTokenPairDto,
    };

    let temp = TempDir::new("native-auth-e2e");
    let ws_id = Uuid::now_v7();
    let loc_id = Uuid::now_v7();
    let item_id = Uuid::now_v7();
    let user_id = Uuid::now_v7();

    let login_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let refresh_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let logout_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let sse_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let stop = Arc::new(AtomicBool::new(false));

    let lc_srv = Arc::clone(&login_calls);
    let rc_srv = Arc::clone(&refresh_calls);
    let lo_srv = Arc::clone(&logout_calls);
    let sc_srv = Arc::clone(&sse_calls);
    let stop_srv = Arc::clone(&stop);

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let addr = listener.local_addr().unwrap();
    let base_url = format!("http://{addr}");

    let handle = std::thread::spawn(move || {
        let profile = UserProfileDto {
            user_id,
            email: "operador@magatzem.local".to_string(),
            full_name: "Operador Nativo".to_string(),
            status: "active".to_string(),
            workspaces: vec![WorkspaceSummaryDto {
                workspace_id: ws_id,
                name: "Almacén Nativo".to_string(),
                time_zone: "UTC".to_string(),
                default_currency: "EUR".to_string(),
                status: "active".to_string(),
                role: WorkspaceRole::Owner,
                inventory_read: PermissionGrant::Granted,
                inventory_use: PermissionGrant::Granted,
                inventory_manage: PermissionGrant::Granted,
                analytics_read: PermissionGrant::Granted,
            }],
        };

        while !stop_srv.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                    let Some(req) = read_http_request(&stream) else {
                        continue;
                    };
                    if req.method == "GET" && req.path == "/v1/sync/stream" {
                        let n = sc_srv.fetch_add(1, Ordering::SeqCst);
                        let body = if n == 0 {
                            "event: revoked\ndata: {\"reason\":\"token_expired\"}\n\n"
                        } else {
                            "event: revoked\ndata: {\"code\":\"FORBIDDEN_PERMISSION\"}\n\n"
                        };
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n{body}"
                        );
                        let _ = stream.write_all(resp.as_bytes());
                        let _ = stream.flush();
                        continue;
                    }

                    let (status, json) = if req.method == "GET" && req.path == "/v1/auth/config" {
                        let cfg = AuthPublicConfigDto {
                            provider: "authentik".to_string(),
                            issuer_url: format!("http://{addr}/application/o/magatzem/"),
                            audience: "magatzem-desktop".to_string(),
                            client_id: Some("magatzem-desktop".to_string()),
                            native_login_enabled: true,
                        };
                        ("200 OK", serde_json::to_string(&cfg).unwrap())
                    } else if req.method == "POST" && req.path == "/v1/auth/login" {
                        lc_srv.fetch_add(1, Ordering::SeqCst);
                        let body: AuthLoginRequestDto = serde_json::from_slice(&req.body).unwrap();
                        assert_eq!(body.identifier, "operador@magatzem.local");
                        assert_eq!(body.password, "pw-nativa-1");
                        let pair = AuthTokenPairDto {
                            token_type: "Bearer".to_string(),
                            access_token: "nat-e2e-at-1".to_string(),
                            refresh_token: "nat-e2e-rt-1".to_string(),
                            expires_at: "2099-01-01T00:00:00Z".to_string(),
                            expires_in: 900,
                            user: profile.clone(),
                        };
                        ("200 OK", serde_json::to_string(&pair).unwrap())
                    } else if req.method == "POST" && req.path == "/v1/auth/refresh" {
                        rc_srv.fetch_add(1, Ordering::SeqCst);
                        let body: AuthRefreshRequestDto =
                            serde_json::from_slice(&req.body).unwrap();
                        assert_eq!(body.refresh_token, "nat-e2e-rt-1");
                        let pair = AuthTokenPairDto {
                            token_type: "Bearer".to_string(),
                            access_token: "nat-e2e-at-2".to_string(),
                            refresh_token: "nat-e2e-rt-2".to_string(),
                            expires_at: "2099-01-01T01:00:00Z".to_string(),
                            expires_in: 900,
                            user: profile.clone(),
                        };
                        ("200 OK", serde_json::to_string(&pair).unwrap())
                    } else if req.method == "POST" && req.path == "/v1/auth/logout" {
                        lo_srv.fetch_add(1, Ordering::SeqCst);
                        let body: AuthLogoutRequestDto =
                            serde_json::from_slice(&req.body).unwrap();
                        assert_eq!(body.refresh_token.as_deref(), Some("nat-e2e-rt-2"));
                        ("204 No Content", String::new())
                    } else if req.method == "GET" && req.path == "/v1/auth/me" {
                        ("200 OK", serde_json::to_string(&profile).unwrap())
                    } else if req.method == "GET" && req.path == "/v1/workspaces/current" {
                        (
                            "200 OK",
                            serde_json::to_string(&sample_workspace_dto(ws_id, "Almacén Nativo"))
                                .unwrap(),
                        )
                    } else if req.method == "GET" && req.path == "/v1/sync/snapshot" {
                        let snap = SyncSnapshotResponse {
                            cursor: 5,
                            generated_at: "2026-12-20T10:00:00Z".to_string(),
                            workspace: sample_workspace_dto(ws_id, "Almacén Nativo"),
                            locations: vec![LocationDto {
                                id: loc_id,
                                workspace_id: ws_id,
                                parent_id: None,
                                name: "Estantería A".to_string(),
                                code: "EST-A".to_string(),
                                location_type: LocationType::Rack,
                                location_role: LocationRole::PickFace,
                                qr_token: "QR-NAT-A".to_string(),
                                rfid_epc: None,
                                map_x: None,
                                map_y: None,
                                status: EntityStatus::Active,
                                version: 1,
                                updated_at: "2026-12-20T10:00:00Z".to_string(),
                            }],
                            suppliers: Vec::new(),
                            categories: Vec::new(),
                            items: vec![ItemDto {
                                id: item_id,
                                workspace_id: ws_id,
                                sku: Some("NAT-01".to_string()),
                                barcode: Some("7501122".to_string()),
                                qr_token: "QR-NAT-ITEM".to_string(),
                                name: "Mascarilla FFP2".to_string(),
                                photo_media_id: None,
                                template_item_code: None,
                                item_kind: ItemKind::Consumable,
                                category: "EPP".to_string(),
                                custom_attributes: serde_json::json!({}),
                                base_unit: CountingUnit::Box,
                                pack_size_note: None,
                                thresholds: StockThresholds::new(2, 10).unwrap(),
                                safety_stock_days: 5,
                                ordering_cost: None,
                                holding_cost_annual: None,
                                preferred_supplier_id: None,
                                default_location_id: Some(loc_id),
                                asset_status: None,
                                maintenance_notes: None,
                                next_maintenance_date: None,
                                last_unit_cost: None,
                                last_sale_price: None,
                                currency: None,
                                notes: None,
                                status: EntityStatus::Active,
                                version: 1,
                                updated_at: "2026-12-20T10:00:00Z".to_string(),
                            }],
                            item_uoms: Vec::new(),
                            stock_balances: vec![StockBalanceDto {
                                workspace_id: ws_id,
                                item_id,
                                location_id: loc_id,
                                qty_on_hand: 12,
                                updated_at: "2026-12-20T10:00:00Z".to_string(),
                            }],
                            batches: Vec::new(),
                            rfid_tags: Vec::new(),
                            movements: Vec::new(),
                            restock_orders: Vec::new(),
                            restock_order_items: Vec::new(),
                            cycle_counts: Vec::new(),
                            incidents: Vec::new(),
                        };
                        ("200 OK", serde_json::to_string(&snap).unwrap())
                    } else if req.method == "GET" && req.path.starts_with("/v1/sync/changes") {
                        let changes = SyncChangesResponse {
                            cursor: 5,
                            next_cursor: 5,
                            has_more: false,
                            requires_snapshot: false,
                            changes: Vec::new(),
                        };
                        ("200 OK", serde_json::to_string(&changes).unwrap())
                    } else {
                        (
                            "404 Not Found",
                            r#"{"error":{"code":"NOT_FOUND","message":"not found"}}"#.to_string(),
                        )
                    };
                    let resp = format!(
                        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{json}",
                        json.len()
                    );
                    let _ = stream.write_all(resp.as_bytes());
                    let _ = stream.flush();
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(_) => break,
            }
        }
    });

    let opened_urls: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let urls_cb = Arc::clone(&opened_urls);
    let url_opener: UrlOpenHandler = Arc::new(move |url, _cx| {
        urls_cb.lock().unwrap().push(url.to_string());
    });

    let session_store = Arc::new(InMemorySessionStore::new());
    let sync_cfg = DesktopSyncConfig {
        api_base_url: base_url,
        media_cache_dir: temp.cache_dir(),
        oidc_client_id: None,
        oidc_redirect_uri: None,
        preferred_workspace_id: None,
        poll_interval: Duration::from_secs(60),
        sse_config: SseConfig {
            connect_timeout: Duration::from_secs(2),
            response_header_timeout: Duration::from_secs(2),
            read_poll_interval: Duration::from_millis(100),
            max_stream_duration: Duration::from_secs(5),
            backoff: magatzem_sync::BackoffPolicy {
                initial: Duration::from_millis(10),
                max: Duration::from_millis(50),
                multiplier: 2,
            },
        },
        engine_config: SyncEngineConfig::default(),
    };

    let db_path = temp.db_path();
    let store_for_view = session_store.clone();
    let window = cx
        .update(|cx| {
            cx.open_window(Default::default(), |window, cx| {
                cx.new(|cx| {
                    DesktopRootView::from_remote_config_with_url_opener(
                        db_path,
                        sync_cfg,
                        store_for_view,
                        url_opener,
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

    // Wait until auth prompt appears (no session stored yet).
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        cx.run_until_parked();
        let visible = root.read_with(&cx, |r, cx| r.dashboard().read(cx).auth_prompt_visible());
        if visible {
            break;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    assert!(root.read_with(&cx, |r, cx| r.dashboard().read(cx).auth_prompt_visible()));

    // Drive the actual inline native login UI (never opens browser).
    let id_bounds = cx.debug_bounds("auth-identifier-input").unwrap();
    cx.simulate_click(id_bounds.center(), Modifiers::none());
    cx.run_until_parked();
    for ch in "operador@magatzem.local".chars() {
        let s = ch.to_string();
        cx.update_window(window.into(), |_, window, cx| {
            window.dispatch_keystroke(
                gpui::Keystroke {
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

    let pw_bounds = cx.debug_bounds("auth-password-input").unwrap();
    cx.simulate_click(pw_bounds.center(), Modifiers::none());
    cx.run_until_parked();
    for ch in "pw-nativa-1".chars() {
        let s = ch.to_string();
        cx.update_window(window.into(), |_, window, cx| {
            window.dispatch_keystroke(
                gpui::Keystroke {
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

    let submit_bounds = cx.debug_bounds("auth-login-submit-btn").unwrap();
    cx.simulate_click(submit_bounds.center(), Modifiers::none());

    // Wait for bootstrap + snapshot + SSE revoked -> refresh -> reconnect.
    let deadline = Instant::now() + Duration::from_secs(8);
    while Instant::now() < deadline {
        cx.run_until_parked();
        let (rows, rc, sc) = root.read_with(&cx, |r, cx| {
            (
                r.dashboard().read(cx).data().rows.len(),
                refresh_calls.load(Ordering::SeqCst),
                sse_calls.load(Ordering::SeqCst),
            )
        });
        if rows > 0 && rc >= 1 && sc >= 2 {
            break;
        }
        std::thread::sleep(Duration::from_millis(15));
    }

    assert_eq!(login_calls.load(Ordering::SeqCst), 1);
    assert_eq!(refresh_calls.load(Ordering::SeqCst), 1);
    assert!(sse_calls.load(Ordering::SeqCst) >= 2);
    assert!(opened_urls.lock().unwrap().is_empty());
    assert_eq!(
        session_store.load().unwrap().unwrap().auth_mode,
        SessionAuthMode::Native
    );
    assert_eq!(
        session_store.load().unwrap().unwrap().access_token,
        "nat-e2e-at-2"
    );

    // Switch to Catalog first to verify logout & AuthRequired return to Dashboard with visible login panel.
    root.update_in(&mut cx, |r, window, cx| {
        r.open_section(magatzem_ui::AppSection::Catalog, window, cx);
    });
    cx.run_until_parked();
    assert_eq!(
        root.read_with(&cx, |r, _| r.active_section()),
        magatzem_ui::AppSection::Catalog
    );

    // Click the real sidebar logout button -> POST /v1/auth/logout -> clears session -> shows login panel.
    let logout_bounds = cx.debug_bounds("sidebar-logout-btn").unwrap();
    assert!(logout_bounds.size.height >= gpui::px(QUICK_ACTION_MIN_PX));
    cx.simulate_click(logout_bounds.center(), Modifiers::none());
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        cx.run_until_parked();
        let done = logout_calls.load(Ordering::SeqCst) >= 1
            && session_store.load().unwrap().is_none()
            && root.read_with(&cx, |r, cx| {
                r.active_section() == magatzem_ui::AppSection::Dashboard
                    && r.dashboard().read(cx).auth_prompt_visible()
            });
        if done {
            break;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    assert_eq!(logout_calls.load(Ordering::SeqCst), 1);
    assert!(session_store.load().unwrap().is_none());
    assert!(cx.debug_bounds("auth-panel").is_some());
    assert!(opened_urls.lock().unwrap().is_empty());

    stop.store(true, Ordering::SeqCst);
    let _ = handle.join();
}
