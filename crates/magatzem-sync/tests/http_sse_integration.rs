use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Barrier};
use std::time::{Duration, Instant};

use magatzem_core::{
    ApiErrorCode, PermissionGrant, RfidTagStatus, RfidTagType, RfidTargetType,
    WorkspacePermissions, WorkspaceRole,
};
use magatzem_sync::contracts::{
    AbcClassificationDto, AbcSkuEntryDto, AuthLoginRequestDto, AuthLogoutRequestDto,
    AuthPublicConfigDto, AuthRefreshRequestDto, AuthTokenPairDto, CreateIntegrationTokenRequestDto,
    CreatedIntegrationTokenDto, IntegrationTokenListResponseDto, IntegrationTokenViewDto,
    MemberListResponseDto, OidcDiscoveryDocument, OidcTokenResponse,
    ReplenishmentRecommendationDto, ReplenishmentRecommendationsDto, RfidTagDto, SyncAudienceDto,
    SyncChangeKindDto, SyncChangeLogDto, SyncChangesResponse, SyncOperationEnvelope,
    SyncOperationsResponse, SyncSnapshotResponse, UpdateMemberPermissionsRequestDto,
    UserProfileDto, WeeklyKpisDto, WorkspaceCurrentDto, WorkspaceMemberDto, WorkspaceSummaryDto,
};
use magatzem_sync::{
    ApiClientConfig, ApiHttpClient, AuthManager, BackoffPolicy, InMemorySessionStore,
    OidcFlowConfig, PreparedOidcLogin, SessionAuthMode, SessionStore, SseClient, SseConfig,
    SseEvent, SseExitReason, StopSignal, StoredSession, SyncError, SyncOperationReceipt,
    SyncOperationStatus, validate_api_base_url,
};
use uuid::Uuid;

struct ParsedRequest {
    method: String,
    target: String,
    headers: BTreeMap<String, String>,
    body: Vec<u8>,
}

impl ParsedRequest {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .get(&name.to_ascii_lowercase())
            .map(String::as_str)
    }
}

fn read_http_request(stream: &TcpStream) -> Option<ParsedRequest> {
    let mut reader = BufReader::new(stream);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).ok()? == 0 {
        return None;
    }
    let mut parts = request_line.trim_end_matches(['\r', '\n']).split_whitespace();
    let method = parts.next()?.to_string();
    let target = parts.next()?.to_string();

    let mut headers = BTreeMap::new();
    let mut content_length = 0_usize;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).ok()? == 0 {
            break;
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim().to_string();
            if key == "content-length" {
                content_length = val.parse().unwrap_or(0);
            }
            headers.insert(key, val);
        }
    }

    let mut body = vec![0_u8; content_length];
    if content_length > 0 {
        reader.read_exact(&mut body).ok()?;
    }

    Some(ParsedRequest {
        method,
        target,
        headers,
        body,
    })
}

fn write_json_response(stream: &mut TcpStream, status: u16, reason: &str, body: &str) {
    let resp = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(resp.as_bytes());
    let _ = stream.flush();
}

struct MockServer {
    base_url: String,
    stop: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl MockServer {
    fn spawn<F>(handler: F) -> Self
    where
        F: Fn(ParsedRequest, TcpStream) + Send + Sync + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = Arc::clone(&stop);
        let handler = Arc::new(handler);

        let handle = std::thread::spawn(move || {
            while !stop_bg.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                        let h = Arc::clone(&handler);
                        std::thread::spawn(move || {
                            if let Some(req) = read_http_request(&stream) {
                                h(req, stream);
                            }
                        });
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });

        Self {
            base_url: format!("http://127.0.0.1:{}", addr.port()),
            stop,
            handle: Some(handle),
        }
    }
}

impl Drop for MockServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn sample_workspace(ws_id: Uuid) -> WorkspaceCurrentDto {
    WorkspaceCurrentDto {
        workspace_id: ws_id,
        name: "Almacen Integracion".to_string(),
        time_zone: "UTC".to_string(),
        default_currency: "USD".to_string(),
        status: Some("active".to_string()),
        role: WorkspaceRole::Owner,
        permissions: WorkspacePermissions {
            inventory_read: PermissionGrant::Granted,
            inventory_use: PermissionGrant::Granted,
            inventory_manage: PermissionGrant::Granted,
            analytics_read: PermissionGrant::Granted,
        },
        updated_at: Some("2026-12-18T03:00:00Z".to_string()),
    }
}

fn sample_stored_session(
    access_token: &str,
    refresh_token: &str,
    ws_id: Uuid,
    token_endpoint: Option<String>,
) -> StoredSession {
    StoredSession {
        auth_mode: SessionAuthMode::Oidc,
        access_token: access_token.to_string(),
        refresh_token: Some(refresh_token.to_string()),
        expires_at: None,
        workspace_id: Some(ws_id),
        user_email: Some("op@magatzem.local".to_string()),
        user_full_name: Some("Operador Test".to_string()),
        issuer_url: Some("http://127.0.0.1/application/o/magatzem/".to_string()),
        token_endpoint,
        client_id: Some("magatzem-desktop".to_string()),
    }
}

fn query_param(url: &str, name: &str) -> Option<String> {
    let query = url.split_once('?')?.1;
    for pair in query.split('&') {
        let (k, v) = pair.split_once('=')?;
        if k == name {
            return Some(percent_decode(v));
        }
    }
    None
}

fn percent_decode(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                if let Ok(hex_str) = std::str::from_utf8(&bytes[i + 1..i + 3])
                    && let Ok(val) = u8::from_str_radix(hex_str, 16)
                {
                    out.push(val);
                    i += 3;
                    continue;
                }
                out.push(bytes[i]);
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn send_loopback_callback(redirect_uri: &str, code: &str, state: &str) {
    let stripped = redirect_uri.strip_prefix("http://").unwrap();
    let (host_port, path) = stripped.split_once('/').unwrap();
    let mut stream = TcpStream::connect(host_port).unwrap();
    let req = format!(
        "GET /{path}?code={code}&state={state} HTTP/1.1\r\nHost: {host_port}\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(req.as_bytes()).unwrap();
    stream.flush().unwrap();
    let mut sink = Vec::new();
    let _ = stream.read_to_end(&mut sink);
}

#[test]
fn http_client_end_to_end_login_workspace_sync_and_errors() {
    let ws_id = Uuid::now_v7();
    let dev_id = Uuid::now_v7();
    let op_applied = Uuid::now_v7();
    let op_conflict = Uuid::now_v7();
    let change_id = Uuid::now_v7();
    let ws_header_states = Arc::new(std::sync::Mutex::new(Vec::<Option<String>>::new()));
    let ws_header_states_srv = Arc::clone(&ws_header_states);

    let oidc_issuer_holder = Arc::new(std::sync::Mutex::new(String::new()));
    let oidc_issuer_srv = Arc::clone(&oidc_issuer_holder);
    let oidc_server = MockServer::spawn(move |req, mut stream| {
        let issuer = oidc_issuer_srv.lock().unwrap().clone();
        match (req.method.as_str(), req.target.as_str()) {
            ("GET", "/.well-known/openid-configuration") => {
                let doc = OidcDiscoveryDocument {
                    issuer: issuer.clone(),
                    authorization_endpoint: format!("{issuer}/application/o/authorize/"),
                    token_endpoint: format!("{issuer}/application/o/token/"),
                    end_session_endpoint: None,
                };
                write_json_response(&mut stream, 200, "OK", &serde_json::to_string(&doc).unwrap());
            }
            ("POST", "/application/o/token/") => {
                let form = String::from_utf8_lossy(&req.body);
                assert!(form.contains("grant_type=authorization_code"));
                assert!(form.contains("code=auth-code-1"));
                assert!(form.contains("client_id=magatzem-desktop"));
                assert!(form.contains("code_verifier="));
                let tok = OidcTokenResponse {
                    access_token: "tok-live-1".to_string(),
                    token_type: Some("Bearer".to_string()),
                    expires_in: Some(900),
                    refresh_token: Some("rt-live-1".to_string()),
                    id_token: None,
                    scope: Some("openid profile email offline_access".to_string()),
                };
                write_json_response(&mut stream, 200, "OK", &serde_json::to_string(&tok).unwrap());
            }
            _ => write_json_response(&mut stream, 404, "Not Found", "{}"),
        }
    });
    *oidc_issuer_holder.lock().unwrap() = oidc_server.base_url.clone();
    let oidc_issuer_url = oidc_server.base_url.clone();

    let server = MockServer::spawn(move |req, mut stream| {
        assert_eq!(req.header("x-device-id"), Some(dev_id.to_string().as_str()));

        match (req.method.as_str(), req.target.as_str()) {
            ("GET", "/v1/auth/config") => {
                assert!(req.header("authorization").is_none());
                assert!(req.header("x-workspace-id").is_none());
                let cfg = AuthPublicConfigDto {
                    provider: "authentik".to_string(),
                    issuer_url: oidc_issuer_url.clone(),
                    audience: "magatzem-desktop".to_string(),
                    client_id: Some("magatzem-desktop".to_string()),
                    native_login_enabled: true,
                };
                write_json_response(&mut stream, 200, "OK", &serde_json::to_string(&cfg).unwrap());
            }
            ("GET", "/v1/auth/me") => {
                assert_eq!(req.header("authorization"), Some("Bearer tok-live-1"));
                assert!(req.header("x-workspace-id").is_none());
                let me = UserProfileDto {
                    user_id: Uuid::now_v7(),
                    email: "admin@magatzem.local".to_string(),
                    full_name: "Admin Magatzem".to_string(),
                    status: "active".to_string(),
                    workspaces: vec![WorkspaceSummaryDto {
                        workspace_id: ws_id,
                        name: "Almacen Integracion".to_string(),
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
                write_json_response(&mut stream, 200, "OK", &serde_json::to_string(&me).unwrap());
            }
            ("GET", "/v1/workspaces/current") => {
                assert_eq!(req.header("authorization"), Some("Bearer tok-live-1"));
                ws_header_states_srv
                    .lock()
                    .unwrap()
                    .push(req.header("x-workspace-id").map(str::to_string));
                let body = serde_json::to_string(&sample_workspace(ws_id)).unwrap();
                write_json_response(&mut stream, 200, "OK", &body);
            }
            ("GET", "/v1/sync/snapshot") => {
                assert_eq!(req.header("x-workspace-id"), Some(ws_id.to_string().as_str()));
                let snap = SyncSnapshotResponse {
                    cursor: 10,
                    generated_at: "2026-12-18T03:00:00Z".to_string(),
                    workspace: sample_workspace(ws_id),
                    locations: vec![],
categories: vec![],
                    suppliers: vec![],
                    items: vec![],
                    item_uoms: vec![],
                    stock_balances: vec![],
                    batches: vec![],
                    rfid_tags: vec![],
                    movements: vec![],
                    restock_orders: vec![],
                    restock_order_items: vec![],
                    cycle_counts: vec![],
                    incidents: vec![],
                };
                write_json_response(&mut stream, 200, "OK", &serde_json::to_string(&snap).unwrap());
            }
            ("GET", "/v1/sync/changes?cursor=5&limit=200") => {
                let changes = SyncChangesResponse {
                    cursor: 5,
                    next_cursor: 12,
                    has_more: false,
                    requires_snapshot: false,
                    changes: vec![SyncChangeLogDto {
                        seq: 12,
                        audience: SyncAudienceDto::Inventory,
                        entity_type: "stock_balance".to_string(),
                        entity_id: change_id,
                        change_kind: SyncChangeKindDto::Upsert,
                        payload: serde_json::json!({ "qtyOnHand": 7 }),
                        occurred_at: "2026-12-18T03:01:00Z".to_string(),
                    }],
                };
                write_json_response(
                    &mut stream,
                    200,
                    "OK",
                    &serde_json::to_string(&changes).unwrap(),
                );
            }
            ("GET", "/v1/sync/changes?cursor=0&limit=50") => {
                write_json_response(
                    &mut stream,
                    410,
                    "Gone",
                    r#"{"error":{"code":"NOT_FOUND","message":"Cursor expirado","requestId":"req-410"}}"#,
                );
            }
            ("POST", "/v1/sync/operations") => {
                assert_eq!(req.header("x-workspace-id"), Some(ws_id.to_string().as_str()));
                let payload_val: serde_json::Value = serde_json::from_slice(&req.body).unwrap();
                assert_eq!(payload_val["deviceId"], dev_id.to_string());
                let action = payload_val["operations"][0]["action"].as_str().unwrap();
                if action == "ForbiddenOp" {
                    write_json_response(
                        &mut stream,
                        403,
                        "Forbidden",
                        r#"{"error":{"code":"FORBIDDEN_PERMISSION","message":"Sin permiso"}}"#,
                    );
                    return;
                }
                if action == "ConflictEnvelope" {
                    write_json_response(
                        &mut stream,
                        409,
                        "Conflict",
                        r#"{"error":{"code":"INSUFFICIENT_STOCK","message":"Stock insuficiente"}}"#,
                    );
                    return;
                }
                let ops_resp = SyncOperationsResponse {
                    results: vec![
                        SyncOperationReceipt::new(
                            op_applied,
                            SyncOperationStatus::Applied,
                            Some(13),
                            None,
                            None,
                            None,
                        )
                        .unwrap(),
                        SyncOperationReceipt::new(
                            op_conflict,
                            SyncOperationStatus::Conflict,
                            None,
                            Some(ApiErrorCode::InsufficientStock),
                            Some("Sin stock".to_string()),
                            None,
                        )
                        .unwrap(),
                    ],
                };
                write_json_response(
                    &mut stream,
                    200,
                    "OK",
                    &serde_json::to_string(&ops_resp).unwrap(),
                );
            }
            _ => write_json_response(&mut stream, 404, "Not Found", "{}"),
        }
    });

    assert!(validate_api_base_url("http://192.168.1.50:8080").is_err());

    let store = Arc::new(InMemorySessionStore::new());
    let auth = Arc::new(AuthManager::new(store.clone()));
    let cfg = ApiClientConfig::new(&server.base_url, dev_id).unwrap();
    let client = ApiHttpClient::new(cfg, Arc::clone(&auth));

    let auth_cfg = client.fetch_auth_config().unwrap();
    assert_eq!(auth_cfg.provider, "authentik");
    let prepared = PreparedOidcLogin::prepare(&auth_cfg, &OidcFlowConfig::default()).unwrap();
    let auth_url = prepared.authorize_url().to_string();
    let redirect_uri = query_param(&auth_url, "redirect_uri").unwrap();
    let state = query_param(&auth_url, "state").unwrap();
    assert_eq!(
        query_param(&auth_url, "code_challenge_method").as_deref(),
        Some("S256")
    );
    let cb_thread = std::thread::spawn(move || {
        send_loopback_callback(&redirect_uri, "auth-code-1", &state);
    });
    let session = prepared.complete(&StopSignal::new()).unwrap();
    cb_thread.join().unwrap();
    assert_eq!(session.user_email, None);
    assert!(!format!("{session:?}").contains("tok-live-1"));
    auth.store_session(session).unwrap();
    assert!(!format!("{client:?}").contains("tok-live-1"));

    // Discover workspace via /v1/auth/me (without X-Workspace-Id) and load /v1/workspaces/current with X-Workspace-Id.
    let profile = client.fetch_auth_me().unwrap();
    assert_eq!(profile.workspaces[0].workspace_id, ws_id);
    assert_eq!(client.current_workspace(ws_id).unwrap().workspace_id, ws_id);
    assert_eq!(*ws_header_states.lock().unwrap(), vec![Some(ws_id.to_string())]);

    let snap = client.fetch_sync_snapshot(ws_id).unwrap();
    assert_eq!(snap.cursor, 10);

    let changes = client.fetch_sync_changes(ws_id, 5, 200).unwrap();
    assert_eq!(changes.cursor, 5);
    assert_eq!(changes.next_cursor, 12);
    assert_eq!(changes.changes.len(), 1);

    assert!(matches!(
        client.fetch_sync_changes(ws_id, 0, 50).unwrap_err(),
        SyncError::CursorExpired { .. }
    ));

    let batch = client
        .push_sync_operations(
            ws_id,
            vec![
                SyncOperationEnvelope {
                    operation_id: op_applied,
                    action: "RecordMovement".to_string(),
                    occurred_at: "2026-12-18T03:02:00Z".to_string(),
                    payload: serde_json::json!({"qtyDelta": -1}),
                },
                SyncOperationEnvelope {
                    operation_id: op_conflict,
                    action: "RecordMovement".to_string(),
                    occurred_at: "2026-12-18T03:02:01Z".to_string(),
                    payload: serde_json::json!({"qtyDelta": -99}),
                },
            ],
        )
        .unwrap();
    assert_eq!(batch.results.len(), 2);
    assert_eq!(batch.results[0].status(), SyncOperationStatus::Applied);
    assert_eq!(batch.results[1].status(), SyncOperationStatus::Conflict);

    assert!(matches!(
        client
            .push_sync_operations(
                ws_id,
                vec![SyncOperationEnvelope {
                    operation_id: Uuid::now_v7(),
                    action: "ForbiddenOp".to_string(),
                    occurred_at: "2026-12-18T03:03:00Z".to_string(),
                    payload: serde_json::json!({}),
                }],
            )
            .unwrap_err(),
        SyncError::ForbiddenPermission {
            code: ApiErrorCode::ForbiddenPermission,
            ..
        }
    ));

    assert!(matches!(
        client
            .push_sync_operations(
                ws_id,
                vec![SyncOperationEnvelope {
                    operation_id: Uuid::now_v7(),
                    action: "ConflictEnvelope".to_string(),
                    occurred_at: "2026-12-18T03:03:05Z".to_string(),
                    payload: serde_json::json!({}),
                }],
            )
            .unwrap_err(),
        SyncError::Api {
            status: 409,
            code: Some(ApiErrorCode::InsufficientStock),
            ..
        }
    ));
}

#[test]
fn http_client_concurrent_401_refreshes_once_and_clears_on_persistent_401() {
    let ws_id = Uuid::now_v7();
    let dev_id = Uuid::now_v7();
    let refresh_calls = Arc::new(AtomicUsize::new(0));
    let refresh_calls_srv = Arc::clone(&refresh_calls);

    let server = MockServer::spawn(move |req, mut stream| {
        match (req.method.as_str(), req.target.as_str()) {
            ("POST", "/application/o/token/") => {
                let n = refresh_calls_srv.fetch_add(1, Ordering::SeqCst);
                let form = String::from_utf8_lossy(&req.body);
                if form.contains("grant_type=refresh_token")
                    && form.contains("refresh_token=rt-valid")
                    && form.contains("client_id=magatzem-desktop")
                    && n == 0
                {
                    std::thread::sleep(Duration::from_millis(50));
                    let resp = OidcTokenResponse {
                        access_token: "fresh-tok".to_string(),
                        token_type: Some("Bearer".to_string()),
                        expires_in: Some(900),
                        refresh_token: Some("rt-rotated".to_string()),
                        id_token: None,
                        scope: None,
                    };
                    write_json_response(
                        &mut stream,
                        200,
                        "OK",
                        &serde_json::to_string(&resp).unwrap(),
                    );
                } else {
                    write_json_response(
                        &mut stream,
                        401,
                        "Unauthorized",
                        r#"{"error":"invalid_grant","error_description":"Refresh revocado"}"#,
                    );
                }
            }
            ("GET", "/v1/workspaces/current") => {
                if req.header("authorization") == Some("Bearer fresh-tok") {
                    write_json_response(
                        &mut stream,
                        200,
                        "OK",
                        &serde_json::to_string(&sample_workspace(ws_id)).unwrap(),
                    );
                } else {
                    write_json_response(
                        &mut stream,
                        401,
                        "Unauthorized",
                        r#"{"error":{"code":"UNAUTHORIZED","message":"Token expirado"}}"#,
                    );
                }
            }
            ("GET", "/v1/sync/snapshot") => {
                write_json_response(
                    &mut stream,
                    401,
                    "Unauthorized",
                    r#"{"error":{"code":"UNAUTHORIZED","message":"Sigue invalido"}}"#,
                );
            }
            _ => write_json_response(&mut stream, 404, "Not Found", "{}"),
        }
    });

    let token_ep = format!("{}/application/o/token/", server.base_url);
    let store = Arc::new(InMemorySessionStore::with_session(sample_stored_session(
        "stale-tok",
        "rt-valid",
        ws_id,
        Some(token_ep),
    )));
    let auth = Arc::new(AuthManager::new(store.clone()));
    let client = ApiHttpClient::new(ApiClientConfig::new(&server.base_url, dev_id).unwrap(), auth);

    let barrier = Arc::new(Barrier::new(2));
    let mut handles = Vec::new();
    for _ in 0..2 {
        let c = client.clone();
        let b = Arc::clone(&barrier);
        handles.push(std::thread::spawn(move || {
            b.wait();
            c.current_workspace(ws_id)
        }));
    }
    for h in handles {
        let dto = h.join().unwrap().unwrap();
        assert_eq!(dto.workspace_id, ws_id);
    }
    assert_eq!(refresh_calls.load(Ordering::SeqCst), 1);

    // Persistent 401 triggers refresh -> 401 on refresh -> clears SessionStore.
    let err = client.fetch_sync_snapshot(ws_id).unwrap_err();
    assert!(matches!(err, SyncError::SessionExpired { .. }));
    assert!(store.load().unwrap().is_none());

    // Even if Authentik token endpoint succeeds (200), if the single retried protected HTTP call
    // still returns 401, ApiHttpClient stops after 1 retry (2 protected attempts total) and
    // clears SessionStore.
    let always_401_calls = Arc::new(AtomicUsize::new(0));
    let always_401_calls_srv = Arc::clone(&always_401_calls);
    let always_401_refresh_calls = Arc::new(AtomicUsize::new(0));
    let always_401_refresh_calls_srv = Arc::clone(&always_401_refresh_calls);
    let always_401_srv = MockServer::spawn(move |req, mut stream| {
        match (req.method.as_str(), req.target.as_str()) {
            ("POST", "/application/o/token/") => {
                always_401_refresh_calls_srv.fetch_add(1, Ordering::SeqCst);
                let resp = OidcTokenResponse {
                    access_token: "still-rejected-tok".to_string(),
                    token_type: Some("Bearer".to_string()),
                    expires_in: Some(900),
                    refresh_token: Some("rt-new".to_string()),
                    id_token: None,
                    scope: None,
                };
                write_json_response(&mut stream, 200, "OK", &serde_json::to_string(&resp).unwrap());
            }
            ("GET", "/v1/workspaces/current") => {
                always_401_calls_srv.fetch_add(1, Ordering::SeqCst);
                write_json_response(
                    &mut stream,
                    401,
                    "Unauthorized",
                    r#"{"error":{"code":"UNAUTHORIZED","message":"Rechazado tras refresh"}}"#,
                );
            }
            _ => write_json_response(&mut stream, 404, "Not Found", "{}"),
        }
    });
    let always_401_ep = format!("{}/application/o/token/", always_401_srv.base_url);
    let store_retry_401 = Arc::new(InMemorySessionStore::with_session(sample_stored_session(
        "initial-401-tok",
        "rt-ok",
        ws_id,
        Some(always_401_ep),
    )));
    let client_retry_401 = ApiHttpClient::new(
        ApiClientConfig::new(&always_401_srv.base_url, dev_id).unwrap(),
        Arc::new(AuthManager::new(store_retry_401.clone())),
    );
    let retry_err = client_retry_401.current_workspace(ws_id).unwrap_err();
    assert!(matches!(retry_err, SyncError::SessionExpired { .. }));
    assert_eq!(always_401_refresh_calls.load(Ordering::SeqCst), 1);
    assert_eq!(always_401_calls.load(Ordering::SeqCst), 2);
    assert!(store_retry_401.load().unwrap().is_none());
}

#[test]
fn sse_client_handles_reconnect_last_event_id_401_fallback_and_fast_stop() {
    let ws_id = Uuid::now_v7();
    let dev_id = Uuid::now_v7();
    let sse_attempt = Arc::new(AtomicUsize::new(0));
    let sse_attempt_srv = Arc::clone(&sse_attempt);
    let saw_last_event_id = Arc::new(AtomicBool::new(false));
    let saw_last_event_id_srv = Arc::clone(&saw_last_event_id);
    let auth_headers = Arc::new(std::sync::Mutex::new(Vec::<Option<String>>::new()));
    let auth_headers_srv = Arc::clone(&auth_headers);
    let last_event_ids = Arc::new(std::sync::Mutex::new(Vec::<Option<String>>::new()));
    let last_event_ids_srv = Arc::clone(&last_event_ids);

    // 1. Reconnect + Last-Event-ID + 401 refresh + cooperative stop during idle open stream.
    let server = MockServer::spawn(move |req, mut stream| {
        match (req.method.as_str(), req.target.as_str()) {
            ("POST", "/application/o/token/") => {
                let resp = OidcTokenResponse {
                    access_token: "sse-tok-2".to_string(),
                    token_type: Some("Bearer".to_string()),
                    expires_in: Some(900),
                    refresh_token: Some("sse-rt-2".to_string()),
                    id_token: None,
                    scope: None,
                };
                write_json_response(&mut stream, 200, "OK", &serde_json::to_string(&resp).unwrap());
            }
            ("GET", "/v1/sync/stream") => {
                let idx = sse_attempt_srv.fetch_add(1, Ordering::SeqCst);
                if idx == 0 {
                    // First attempt sees 401 to test transparent SSE refresh.
                    write_json_response(
                        &mut stream,
                        401,
                        "Unauthorized",
                        r#"{"error":{"code":"UNAUTHORIZED","message":"expired"}}"#,
                    );
                    return;
                }
                auth_headers_srv
                    .lock()
                    .unwrap()
                    .push(req.header("authorization").map(str::to_string));
                let last_id = req.header("last-event-id").map(str::to_string);
                last_event_ids_srv.lock().unwrap().push(last_id.clone());
                if idx == 1 {
                    let headers = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n";
                    let body = ": keep-alive\r\nretry: 30\r\nid: evt-99\r\nevent: sync\r\ndata: {\"seq\":99\r\ndata: }\r\n\r\n";
                    let _ = stream.write_all(headers.as_bytes());
                    let _ = stream.write_all(body.as_bytes());
                    let _ = stream.flush();
                    // Close cleanly to simulate network drop before evt-100.
                    return;
                }
                if last_id.as_deref() == Some("evt-99") {
                    saw_last_event_id_srv.store(true, Ordering::SeqCst);
                }
                if idx == 2 {
                    // Send a frame WITHOUT `id:`, then close socket cleanly to confirm `evt-99`
                    // is still preserved on the next reconnect instead of wiped to None.
                    let headers = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n";
                    let body = "data: transient-no-id\n\n";
                    let _ = stream.write_all(headers.as_bytes());
                    let _ = stream.write_all(body.as_bytes());
                    let _ = stream.flush();
                    return;
                }
                // On attempt 3+, deliver `evt-100` cleanly without panicking the server thread.
                let headers = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n";
                let body = "id: evt-100\ndata: catchup\n\n";
                let _ = stream.write_all(headers.as_bytes());
                let _ = stream.write_all(body.as_bytes());
                let _ = stream.flush();
                // Keep socket open idle to verify cooperative timeout_per_read stop.
                std::thread::sleep(Duration::from_secs(2));
            }
            _ => write_json_response(&mut stream, 404, "Not Found", "{}"),
        }
    });

    let sse_token_ep = format!("{}/application/o/token/", server.base_url);
    let store = Arc::new(InMemorySessionStore::with_session(sample_stored_session(
        "sse-tok-1",
        "sse-rt-1",
        ws_id,
        Some(sse_token_ep),
    )));
    let auth = Arc::new(AuthManager::new(store));
    let http = ApiHttpClient::new(ApiClientConfig::new(&server.base_url, dev_id).unwrap(), auth);
    let sse = SseClient::new(
        http,
        SseConfig {
            connect_timeout: Duration::from_secs(2),
            response_header_timeout: Duration::from_secs(2),
            read_poll_interval: Duration::from_millis(60),
            max_stream_duration: Duration::from_secs(10),
            backoff: BackoffPolicy {
                initial: Duration::from_millis(20),
                max: Duration::from_millis(100),
                multiplier: 2,
            },
        },
    );

    let stop = StopSignal::new();
    let stop_for_cb = stop.clone();
    let seen_events = Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen_cb = Arc::clone(&seen_events);

    let watchdog_stop = stop.clone();
    let watchdog = std::thread::spawn(move || {
        let _ = watchdog_stop.wait_interruptible(Duration::from_secs(10));
        watchdog_stop.stop();
    });

    let exit = sse
        .run(ws_id, None, &stop, move |ev| {
            if let SseEvent::ChangeAvailable(ref frame) = ev
                && frame.id.as_deref() == Some("evt-100")
            {
                stop_for_cb.stop();
            }
            seen_cb.lock().unwrap().push(ev);
        })
        .unwrap();
    stop.stop();
    let _ = watchdog.join();
    assert_eq!(exit, SseExitReason::Stopped);
    assert!(saw_last_event_id.load(Ordering::SeqCst));
    assert!(
        auth_headers
            .lock()
            .unwrap()
            .iter()
            .all(|h| h.as_deref() == Some("Bearer sse-tok-2"))
    );
    let recorded_ids = last_event_ids.lock().unwrap();
    assert_eq!(recorded_ids.last().and_then(|v| v.as_deref()), Some("evt-99"));
    drop(recorded_ids);
    let events = seen_events.lock().unwrap();
    assert!(events.contains(&SseEvent::Connected { reconnected: false }));
    assert!(events.contains(&SseEvent::Connected { reconnected: true }));

    // 2. Cooperative fast stop while waiting on an idle socket.
    let idle_server = MockServer::spawn(|_, mut stream| {
        let headers = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";
        let _ = stream.write_all(headers.as_bytes());
        let _ = stream.flush();
        std::thread::sleep(Duration::from_secs(3));
    });
    let store2 = Arc::new(InMemorySessionStore::with_session(sample_stored_session(
        "idle-tok",
        "idle-rt",
        ws_id,
        None,
    )));
    let http2 = ApiHttpClient::new(
        ApiClientConfig::new(&idle_server.base_url, dev_id).unwrap(),
        Arc::new(AuthManager::new(store2)),
    );
    let sse2 = SseClient::new(
        http2,
        SseConfig {
            read_poll_interval: Duration::from_millis(60),
            ..SseConfig::default()
        },
    );
    let stop2 = StopSignal::new();
    let stop2_bg = stop2.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(80));
        stop2_bg.stop();
    });
    let started = Instant::now();
    let exit2 = sse2.run(ws_id, None, &stop2, |_| {}).unwrap();
    assert_eq!(exit2, SseExitReason::Stopped);
    assert!(started.elapsed() < Duration::from_millis(500));

    // 3. Terminal 404 fallback and 403 permission revocation.
    for (status, expected_exit) in [
        (404_u16, SseExitReason::UnsupportedFallback { status: 404 }),
        (405_u16, SseExitReason::UnsupportedFallback { status: 405 }),
        (403_u16, SseExitReason::PermissionRevoked),
    ] {
        let term_server = MockServer::spawn(move |_, mut stream| {
            write_json_response(&mut stream, status, "Err", "{}");
        });
        let store_t = Arc::new(InMemorySessionStore::with_session(sample_stored_session(
            "t",
            "r",
            ws_id,
            None,
        )));
        let http_t = ApiHttpClient::new(
            ApiClientConfig::new(&term_server.base_url, dev_id).unwrap(),
            Arc::new(AuthManager::new(store_t)),
        );
        let sse_t = SseClient::new(http_t, SseConfig::default());
        let exit_t = sse_t
            .run(ws_id, None, &StopSignal::new(), |_| {})
            .unwrap();
        assert_eq!(exit_t, expected_exit);
    }

    // 4. Cooperative fast stop while waiting in exponential backoff after 503.
    let backoff_server = MockServer::spawn(|_, mut stream| {
        write_json_response(&mut stream, 503, "Service Unavailable", "{}");
    });
    let store_b = Arc::new(InMemorySessionStore::with_session(sample_stored_session(
        "b",
        "r",
        ws_id,
        None,
    )));
    let http_b = ApiHttpClient::new(
        ApiClientConfig::new(&backoff_server.base_url, dev_id).unwrap(),
        Arc::new(AuthManager::new(store_b)),
    );
    let sse_b = SseClient::new(
        http_b,
        SseConfig {
            backoff: BackoffPolicy {
                initial: Duration::from_secs(5),
                max: Duration::from_secs(5),
                multiplier: 2,
            },
            ..SseConfig::default()
        },
    );
    let stop_b = StopSignal::new();
    let stop_b_cb = stop_b.clone();
    let started_b = Instant::now();
    let exit_b = sse_b
        .run(ws_id, None, &stop_b, move |ev| {
            if matches!(ev, SseEvent::Disconnected { .. }) {
                stop_b_cb.stop();
            }
        })
        .unwrap();
    assert_eq!(exit_b, SseExitReason::Stopped);
    assert!(started_b.elapsed() < Duration::from_millis(500));

    // 5. SSE OIDC refresh returns 200, but retried GET /v1/sync/stream still returns 401:
    // stops cleanly with SessionExpired after 1 retry (2 stream calls) and clears SessionStore.
    let sse_401_stream_calls = Arc::new(AtomicUsize::new(0));
    let sse_401_stream_calls_srv = Arc::clone(&sse_401_stream_calls);
    let sse_401_last_ids = Arc::new(std::sync::Mutex::new(Vec::<Option<String>>::new()));
    let sse_401_last_ids_srv = Arc::clone(&sse_401_last_ids);
    let sse_401_server = MockServer::spawn(move |req, mut stream| {
        match (req.method.as_str(), req.target.as_str()) {
            ("POST", "/application/o/token/") => {
                let resp = OidcTokenResponse {
                    access_token: "sse-still-bad".to_string(),
                    token_type: Some("Bearer".to_string()),
                    expires_in: Some(900),
                    refresh_token: Some("sse-rt-next".to_string()),
                    id_token: None,
                    scope: None,
                };
                write_json_response(&mut stream, 200, "OK", &serde_json::to_string(&resp).unwrap());
            }
            ("GET", "/v1/sync/stream") => {
                sse_401_last_ids_srv
                    .lock()
                    .unwrap()
                    .push(req.header("last-event-id").map(str::to_string));
                sse_401_stream_calls_srv.fetch_add(1, Ordering::SeqCst);
                write_json_response(
                    &mut stream,
                    401,
                    "Unauthorized",
                    r#"{"error":{"code":"UNAUTHORIZED","message":"Still unauthorized"}}"#,
                );
            }
            _ => write_json_response(&mut stream, 404, "Not Found", "{}"),
        }
    });
    let sse_401_ep = format!("{}/application/o/token/", sse_401_server.base_url);
    let store_sse_401 = Arc::new(InMemorySessionStore::with_session(sample_stored_session(
        "sse-initial-bad",
        "sse-rt-ok",
        ws_id,
        Some(sse_401_ep),
    )));
    let http_sse_401 = ApiHttpClient::new(
        ApiClientConfig::new(&sse_401_server.base_url, dev_id).unwrap(),
        Arc::new(AuthManager::new(store_sse_401.clone())),
    );
    let sse_401_events = Arc::new(std::sync::Mutex::new(Vec::new()));
    let sse_401_events_cb = Arc::clone(&sse_401_events);
    let exit_401 = SseClient::new(http_sse_401, SseConfig::default())
        .run(
            ws_id,
            Some("evt-café-ñ".to_string()),
            &StopSignal::new(),
            move |ev| {
                sse_401_events_cb.lock().unwrap().push(ev);
            },
        )
        .unwrap();
    assert_eq!(exit_401, SseExitReason::SessionExpired);
    assert_eq!(sse_401_stream_calls.load(Ordering::SeqCst), 2);
    assert!(
        sse_401_last_ids
            .lock()
            .unwrap()
            .iter()
            .all(Option::is_none)
    );
    assert!(sse_401_events.lock().unwrap().iter().any(|ev| {
        matches!(ev, SseEvent::SessionExpired { reason } if !reason.trim().is_empty())
    }));
    assert!(store_sse_401.load().unwrap().is_none());
}

#[test]
fn http_client_executes_phase2_online_only_routes_headers_and_403_503() {
    let ws_id = Uuid::now_v7();
    let dev_id = Uuid::now_v7();
    let user_id = Uuid::now_v7();
    let member_id = Uuid::now_v7();
    let item_id = Uuid::now_v7();
    let token_id = Uuid::now_v7();
    let tag_id = Uuid::now_v7();
    let observed_targets = Arc::new(std::sync::Mutex::new(Vec::<(String, Option<String>)>::new()));
    let observed_srv = Arc::clone(&observed_targets);
    let force_mode = Arc::new(AtomicUsize::new(0)); // 0=ok, 1=403, 2=503
    let force_srv = Arc::clone(&force_mode);

    let server = MockServer::spawn(move |req, mut stream| {
        let ws_hdr = req.header("x-workspace-id").map(str::to_string);
        observed_srv
            .lock()
            .unwrap()
            .push((format!("{} {}", req.method, req.target), ws_hdr));

        match force_srv.load(Ordering::SeqCst) {
            1 => {
                write_json_response(
                    &mut stream,
                    403,
                    "Forbidden",
                    r#"{"error":{"code":"FORBIDDEN_PERMISSION","message":"Owner required"}}"#,
                );
                return;
            }
            2 => {
                write_json_response(
                    &mut stream,
                    503,
                    "Service Unavailable",
                    r#"{"error":{"code":"INTERNAL_ERROR","message":"Temporary outage"}}"#,
                );
                return;
            }
            _ => {}
        }

        match (req.method.as_str(), req.target.as_str()) {
            ("GET", "/v1/analytics/weekly-kpis") => {
                let kpis = WeeklyKpisDto {
                    currency: "USD".to_string(),
                    days_of_inventory_on_hand: Some("14.2".to_string()),
                    category_a_stockout_pct: "0.00".to_string(),
                    dead_stock_count: 1,
                    dead_stock_value: "12.50".to_string(),
                    gmroi: Some("3.10".to_string()),
                    cost_coverage_pct: "92.50".to_string(),
                };
                write_json_response(&mut stream, 200, "OK", &serde_json::to_string(&kpis).unwrap());
            }
            ("GET", "/v1/analytics/abc?windowDays=180") => {
                let abc = AbcClassificationDto {
                    window_days: 180,
                    currency: "USD".to_string(),
                    total_consumption_value: "500.00".to_string(),
                    total_skus: 1,
                    class_a_count: 1,
                    class_b_count: 0,
                    class_c_count: 0,
                    items: vec![AbcSkuEntryDto {
                        item_id,
                        name: "Filtro HEPA".to_string(),
                        sku: Some("FIL-01".to_string()),
                        category: "Mantenimiento".to_string(),
                        class: "A".to_string(),
                        total_outflow_qty: 20,
                        consumption_value: "500.00".to_string(),
                        value_share_pct: "100.00".to_string(),
                        cumulative_share_pct: "100.00".to_string(),
                        current_qty: 4,
                        min_stock: 5,
                        is_stockout_or_low_stock: true,
                    }],
                };
                write_json_response(&mut stream, 200, "OK", &serde_json::to_string(&abc).unwrap());
            }
            ("GET", "/v1/analytics/replenishment-recommendations") => {
                let recs = ReplenishmentRecommendationsDto {
                    items: vec![ReplenishmentRecommendationDto {
                        item_id,
                        name: "Filtro HEPA".to_string(),
                        sku: Some("FIL-01".to_string()),
                        category: "Mantenimiento".to_string(),
                        daily_consumption: "1.20".to_string(),
                        lead_time_days: 5,
                        safety_stock_days: 3,
                        current_min_stock: 5,
                        recommended_min_stock: 10,
                        current_par_level: 20,
                        current_qty: 4,
                        recommended_order_qty: Some(16),
                    }],
                };
                write_json_response(&mut stream, 200, "OK", &serde_json::to_string(&recs).unwrap());
            }
            ("GET", "/v1/workspace/members") => {
                let list = MemberListResponseDto {
                    items: vec![WorkspaceMemberDto {
                        id: member_id,
                        workspace_id: ws_id,
                        user_id,
                        email: "op@magatzem.test".to_string(),
                        full_name: "Operador".to_string(),
                        user_status: "active".to_string(),
                        role: WorkspaceRole::Member,
                        permissions: WorkspacePermissions {
                            inventory_read: PermissionGrant::Granted,
                            inventory_use: PermissionGrant::Granted,
                            inventory_manage: PermissionGrant::None,
                            analytics_read: PermissionGrant::None,
                        },
                        status: "active".to_string(),
                        version: 1,
                        created_at: "2026-12-18T00:00:00Z".to_string(),
                        updated_at: "2026-12-18T00:00:00Z".to_string(),
                    }],
                };
                write_json_response(&mut stream, 200, "OK", &serde_json::to_string(&list).unwrap());
            }
            ("PUT", target) if target == format!("/v1/workspace/members/{user_id}/permissions") => {
                let req_dto: UpdateMemberPermissionsRequestDto =
                    serde_json::from_slice(&req.body).unwrap();
                assert_eq!(req_dto.analytics_read, PermissionGrant::Granted);
                let updated = WorkspaceMemberDto {
                    id: member_id,
                    workspace_id: ws_id,
                    user_id,
                    email: "op@magatzem.test".to_string(),
                    full_name: "Operador".to_string(),
                    user_status: "active".to_string(),
                    role: WorkspaceRole::Member,
                    permissions: WorkspacePermissions {
                        inventory_read: req_dto.inventory_read,
                        inventory_use: req_dto.inventory_use,
                        inventory_manage: req_dto.inventory_manage,
                        analytics_read: req_dto.analytics_read,
                    },
                    status: "active".to_string(),
                    version: 2,
                    created_at: "2026-12-18T00:00:00Z".to_string(),
                    updated_at: "2026-12-18T01:00:00Z".to_string(),
                };
                write_json_response(
                    &mut stream,
                    200,
                    "OK",
                    &serde_json::to_string(&updated).unwrap(),
                );
            }
            ("GET", "/v1/integration-tokens") => {
                let tokens = IntegrationTokenListResponseDto {
                    items: vec![IntegrationTokenViewDto {
                        id: token_id,
                        workspace_id: ws_id,
                        name: "Arco UHF".to_string(),
                        token_prefix: "mgtz_uhf_1".to_string(),
                        scopes: vec!["rfid:ingest".to_string()],
                        status: "active".to_string(),
                        created_by_user_id: user_id,
                        created_at: "2026-12-18T00:00:00Z".to_string(),
                        updated_at: "2026-12-18T00:00:00Z".to_string(),
                        expires_at: None,
                        last_used_at: None,
                    }],
                };
                write_json_response(
                    &mut stream,
                    200,
                    "OK",
                    &serde_json::to_string(&tokens).unwrap(),
                );
            }
            ("POST", "/v1/integration-tokens") => {
                let req_dto: CreateIntegrationTokenRequestDto =
                    serde_json::from_slice(&req.body).unwrap();
                assert_eq!(req_dto.name, "Portal RFID");
                let created = CreatedIntegrationTokenDto {
                    id: token_id,
                    workspace_id: ws_id,
                    name: req_dto.name,
                    token_prefix: "mgtz_uhf_2".to_string(),
                    scopes: req_dto.scopes,
                    status: "active".to_string(),
                    created_by_user_id: user_id,
                    created_at: "2026-12-18T00:00:00Z".to_string(),
                    updated_at: "2026-12-18T00:00:00Z".to_string(),
                    expires_at: req_dto.expires_at,
                    last_used_at: None,
                    token: "mgtz_uhf_2_plaintext_only_once_987".to_string(),
                };
                write_json_response(
                    &mut stream,
                    201,
                    "Created",
                    &serde_json::to_string(&created).unwrap(),
                );
            }
            ("DELETE", target) if target == format!("/v1/integration-tokens/{token_id}") => {
                let resp = "HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                let _ = stream.write_all(resp.as_bytes());
                let _ = stream.flush();
            }
            ("GET", "/v1/rfid/tags/E280%20TAG-01") => {
                let tag = RfidTagDto {
                    id: tag_id,
                    workspace_id: ws_id,
                    epc: "E280 TAG-01".to_string(),
                    tid: None,
                    tag_type: RfidTagType::Uhf,
                    target_type: RfidTargetType::ItemUnit,
                    item_id: Some(item_id),
                    item_uom_id: None,
                    batch_id: None,
                    location_id: None,
                    status: RfidTagStatus::Active,
                    assigned_at: "2026-12-18T00:00:00Z".to_string(),
                    last_seen_at: None,
                    version: 1,
                    updated_at: "2026-12-18T00:00:00Z".to_string(),
                };
                write_json_response(&mut stream, 200, "OK", &serde_json::to_string(&tag).unwrap());
            }
            _ => write_json_response(&mut stream, 404, "Not Found", "{}"),
        }
    });

    let store = Arc::new(InMemorySessionStore::with_session(sample_stored_session(
        "phase2-tok",
        "phase2-rt",
        ws_id,
        None,
    )));
    let http = ApiHttpClient::new(
        ApiClientConfig::new(&server.base_url, dev_id).unwrap(),
        Arc::new(AuthManager::new(store)),
    );

    let kpis = http.fetch_weekly_kpis(ws_id).unwrap();
    assert_eq!(kpis.cost_coverage_pct, "92.50");
    let abc = http.fetch_abc_classification(ws_id, Some(180)).unwrap();
    assert_eq!(abc.items[0].name, "Filtro HEPA");
    assert!(http.fetch_abc_classification(ws_id, Some(30)).is_err());

    let recs = http.fetch_replenishment_recommendations(ws_id).unwrap();
    assert_eq!(recs.items[0].recommended_order_qty, Some(16));

    let members = http.fetch_workspace_members(ws_id).unwrap();
    assert_eq!(members.items.len(), 1);
    let updated_member = http
        .update_member_permissions(
            ws_id,
            user_id,
            &UpdateMemberPermissionsRequestDto {
                inventory_read: PermissionGrant::Granted,
                inventory_use: PermissionGrant::Granted,
                inventory_manage: PermissionGrant::None,
                analytics_read: PermissionGrant::Granted,
                expected_version: Some(1),
            },
        )
        .unwrap();
    assert_eq!(updated_member.version, 2);

    let list = http.fetch_integration_tokens(ws_id).unwrap();
    assert_eq!(list.items[0].token_prefix, "mgtz_uhf_1");
    let created = http
        .create_integration_token(
            ws_id,
            &CreateIntegrationTokenRequestDto {
                name: "Portal RFID".to_string(),
                scopes: vec!["rfid:ingest".to_string()],
                expires_at: None,
            },
        )
        .unwrap();
    assert_eq!(created.token, "mgtz_uhf_2_plaintext_only_once_987");
    assert!(!format!("{created:?}").contains("plaintext_only_once_987"));
    http.revoke_integration_token(ws_id, token_id).unwrap();

    let tag = http.lookup_rfid_tag_by_epc(ws_id, "E280 TAG-01").unwrap();
    assert_eq!(tag.id, tag_id);

    let seen = observed_targets.lock().unwrap();
    assert!(!seen.iter().any(|(req, _)| req == "GET /v1/rfid/tags"));
    let expected_ws = Some(ws_id.to_string());
    assert!(seen.iter().all(|(_, hdr)| hdr == &expected_ws));
    drop(seen);

    force_mode.store(1, Ordering::SeqCst);
    assert!(matches!(
        http.fetch_workspace_members(ws_id),
        Err(SyncError::ForbiddenPermission { .. })
    ));

    force_mode.store(2, Ordering::SeqCst);
    assert!(matches!(
        http.fetch_weekly_kpis(ws_id),
        Err(SyncError::Api { status: 503, .. })
    ));
}

#[test]
fn native_login_refresh_and_logout_flow_preserves_session_on_503() {
    let ws_id = Uuid::now_v7();
    let user_id = Uuid::now_v7();
    let dev_id = Uuid::now_v7();
    let refresh_mode = Arc::new(AtomicUsize::new(0)); // 0=ok, 1=503, 2=401
    let rm_srv = Arc::clone(&refresh_mode);
    let logout_calls = Arc::new(AtomicUsize::new(0));
    let lc_srv = Arc::clone(&logout_calls);
    let seen_logout_rt: Arc<std::sync::Mutex<Option<String>>> =
        Arc::new(std::sync::Mutex::new(None));
    let rt_srv = Arc::clone(&seen_logout_rt);

    let profile = UserProfileDto {
        user_id,
        email: "op@magatzem.local".to_string(),
        full_name: "Operador Nativo".to_string(),
        status: "active".to_string(),
        workspaces: vec![WorkspaceSummaryDto {
            workspace_id: ws_id,
            name: "Almacén Central".to_string(),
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
    let profile_srv = profile.clone();

    let server = MockServer::spawn(move |req, mut stream| {
        match (req.method.as_str(), req.target.as_str()) {
            ("POST", "/v1/auth/login") => {
                assert!(req.header("x-workspace-id").is_none());
                let body: AuthLoginRequestDto = serde_json::from_slice(&req.body).unwrap();
                assert_eq!(body.identifier, "op@magatzem.local");
                assert_eq!(body.password, "pw-secret-1");
                let pair = AuthTokenPairDto {
                    token_type: "Bearer".to_string(),
                    access_token: "nat-at-1".to_string(),
                    refresh_token: "nat-rt-1".to_string(),
                    expires_at: "2099-01-01T00:00:00Z".to_string(),
                    expires_in: 900,
                    user: profile_srv.clone(),
                };
                write_json_response(&mut stream, 200, "OK", &serde_json::to_string(&pair).unwrap());
            }
            ("POST", "/v1/auth/refresh") => {
                let body: AuthRefreshRequestDto = serde_json::from_slice(&req.body).unwrap();
                match rm_srv.load(Ordering::SeqCst) {
                    1 => {
                        assert_eq!(body.refresh_token, "nat-rt-1");
                        write_json_response(
                            &mut stream,
                            503,
                            "Service Unavailable",
                            r#"{"error":{"code":"INTERNAL_ERROR","message":"db unavailable"}}"#,
                        );
                    }
                    2 => {
                        assert_eq!(body.refresh_token, "nat-rt-2");
                        write_json_response(
                            &mut stream,
                            401,
                            "Unauthorized",
                            r#"{"error":{"code":"UNAUTHORIZED","message":"revoked"}}"#,
                        );
                    }
                    _ => {
                        assert_eq!(body.refresh_token, "nat-rt-1");
                        let pair = AuthTokenPairDto {
                            token_type: "Bearer".to_string(),
                            access_token: "nat-at-2".to_string(),
                            refresh_token: "nat-rt-2".to_string(),
                            expires_at: "2099-01-01T01:00:00Z".to_string(),
                            expires_in: 900,
                            user: profile_srv.clone(),
                        };
                        write_json_response(
                            &mut stream,
                            200,
                            "OK",
                            &serde_json::to_string(&pair).unwrap(),
                        );
                    }
                }
            }
            ("POST", "/v1/auth/logout") => {
                lc_srv.fetch_add(1, Ordering::SeqCst);
                let body: AuthLogoutRequestDto = serde_json::from_slice(&req.body).unwrap();
                *rt_srv.lock().unwrap() = body.refresh_token;
                write_json_response(&mut stream, 200, "OK", r#"{"revoked":true}"#);
            }
            _ => write_json_response(&mut stream, 404, "Not Found", "{}"),
        }
    });

    let store = Arc::new(InMemorySessionStore::new());
    let auth = Arc::new(AuthManager::new(store.clone()));
    let http = ApiHttpClient::new(
        ApiClientConfig::new(&server.base_url, dev_id).unwrap(),
        Arc::clone(&auth),
    );

    let pair = http
        .login_with_credentials("op@magatzem.local", "pw-secret-1")
        .unwrap();
    let stored = StoredSession::from_native_token_pair(pair, Some(ws_id));
    auth.store_session(stored).unwrap();
    assert_eq!(store.load().unwrap().unwrap().auth_mode, SessionAuthMode::Native);

    // 503 during refresh must NOT clear the stored session.
    refresh_mode.store(1, Ordering::SeqCst);
    let err = auth.refresh_after_unauthorized("nat-at-1", &http).unwrap_err();
    assert!(matches!(err, SyncError::Api { status: 503, .. }));
    assert!(store.load().unwrap().is_some());

    // 200 rotates tokens and preserves Native auth_mode.
    refresh_mode.store(0, Ordering::SeqCst);
    let refreshed = auth.refresh_after_unauthorized("nat-at-1", &http).unwrap();
    assert_eq!(refreshed.access_token, "nat-at-2");
    assert_eq!(refreshed.refresh_token.as_deref(), Some("nat-rt-2"));
    assert_eq!(refreshed.auth_mode, SessionAuthMode::Native);

    // 401 during refresh must clear the stored session and return SessionExpired.
    refresh_mode.store(2, Ordering::SeqCst);
    let err_401 = auth.refresh_after_unauthorized("nat-at-2", &http);
    assert!(matches!(err_401, Err(SyncError::SessionExpired { .. })));
    assert!(store.load().unwrap().is_none());

    // Re-seed native session to verify logout() clears local store even when server is unreachable.
    let dead_http = ApiHttpClient::new(
        ApiClientConfig::new("http://127.0.0.1:1", dev_id).unwrap(),
        Arc::clone(&auth),
    );
    let stored_again = StoredSession::from_native_token_pair(
        http.login_with_credentials("op@magatzem.local", "pw-secret-1")
            .unwrap(),
        Some(ws_id),
    );
    auth.store_session(stored_again).unwrap();
    dead_http.logout().unwrap();
    assert!(store.load().unwrap().is_none());

    // Re-seed and verify logout() against live server posts rotated refresh token and clears local store.
    let pair_for_logout = http
        .login_with_credentials("op@magatzem.local", "pw-secret-1")
        .unwrap();
    auth.store_session(StoredSession::from_native_token_pair(
        pair_for_logout,
        Some(ws_id),
    ))
    .unwrap();
    http.logout().unwrap();
    assert_eq!(logout_calls.load(Ordering::SeqCst), 1);
    assert_eq!(seen_logout_rt.lock().unwrap().as_deref(), Some("nat-rt-1"));
    assert!(store.load().unwrap().is_none());
}

#[test]
fn http_client_maps_forbidden_permission_mfa_required_reason() {
    let dev_id = Uuid::now_v7();
    let server = MockServer::spawn(|req, mut stream| {
        if req.method == "POST" && req.target == "/v1/auth/login" {
            write_json_response(
                &mut stream,
                403,
                "Forbidden",
                r#"{"error":{"code":"FORBIDDEN_PERMISSION","message":"MFA required","details":{"reason":"mfa_required"},"requestId":"req_mfa"}}"#,
            );
        } else {
            write_json_response(&mut stream, 404, "Not Found", "{}");
        }
    });
    let auth = Arc::new(AuthManager::new(Arc::new(InMemorySessionStore::new())));
    let http = ApiHttpClient::new(ApiClientConfig::new(&server.base_url, dev_id).unwrap(), auth);
    let err = http
        .login_with_credentials("op@magatzem.local", "pw-secret-1")
        .unwrap_err();
    assert!(matches!(
        err,
        SyncError::ForbiddenPermission {
            code: ApiErrorCode::ForbiddenPermission,
            reason: Some(ref r),
            request_id: Some(ref rid),
            ..
        } if r == "mfa_required" && rid == "req_mfa"
    ));
}

#[test]
fn sse_repeated_token_revoked_applies_backoff_instead_of_spin_loop() {
    let ws_id = Uuid::now_v7();
    let user_id = Uuid::now_v7();
    let dev_id = Uuid::now_v7();
    let sse_calls = Arc::new(AtomicUsize::new(0));
    let sc_srv = Arc::clone(&sse_calls);
    let stop = StopSignal::new();

    let profile = UserProfileDto {
        user_id,
        email: "op@magatzem.local".to_string(),
        full_name: "Operador Loop".to_string(),
        status: "active".to_string(),
        workspaces: vec![],
    };

    let server = MockServer::spawn(move |req, mut stream| match (req.method.as_str(), req.target.as_str()) {
        ("POST", "/v1/auth/refresh") => {
            let pair = AuthTokenPairDto {
                token_type: "Bearer".to_string(),
                access_token: "loop-at-next".to_string(),
                refresh_token: "loop-rt-1".to_string(),
                expires_at: "2099-01-01T01:00:00Z".to_string(),
                expires_in: 900,
                user: profile.clone(),
            };
            write_json_response(&mut stream, 200, "OK", &serde_json::to_string(&pair).unwrap());
        }
        ("GET", "/v1/sync/stream") => {
            sc_srv.fetch_add(1, Ordering::SeqCst);
            let resp = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\nevent: revoked\ndata: {\"reason\":\"token_expired\"}\n\n";
            let _ = stream.write_all(resp.as_bytes());
            let _ = stream.flush();
        }
        _ => write_json_response(&mut stream, 404, "Not Found", "{}"),
    });

    let store = Arc::new(InMemorySessionStore::with_session(StoredSession {
        auth_mode: SessionAuthMode::Native,
        access_token: "loop-at-1".to_string(),
        refresh_token: Some("loop-rt-1".to_string()),
        expires_at: None,
        workspace_id: Some(ws_id),
        user_email: None,
        user_full_name: None,
        issuer_url: None,
        token_endpoint: None,
        client_id: None,
    }));
    let http = ApiHttpClient::new(
        ApiClientConfig::new(&server.base_url, dev_id).unwrap(),
        Arc::new(AuthManager::new(store)),
    );
    let sse = SseClient::new(
        http,
        SseConfig {
            connect_timeout: Duration::from_secs(2),
            response_header_timeout: Duration::from_secs(2),
            read_poll_interval: Duration::from_millis(100),
            max_stream_duration: Duration::from_secs(5),
            backoff: BackoffPolicy {
                initial: Duration::from_millis(20),
                max: Duration::from_millis(80),
                multiplier: 2,
            },
        },
    );

    let mut events = Vec::new();
    let exit = sse
        .run(ws_id, None, &stop, |ev| {
            if matches!(&ev, SseEvent::Disconnected { message, .. } if message.contains("repeatedly"))
            {
                stop.stop();
            }
            events.push(ev);
        })
        .unwrap();
    assert_eq!(exit, SseExitReason::Stopped);
    assert!(sse_calls.load(Ordering::SeqCst) >= 2);
    assert!(events.iter().any(|ev| {
        matches!(ev, SseEvent::Disconnected { message, .. } if message.contains("repeatedly"))
    }));
}

#[test]
fn sse_revoked_token_expired_triggers_refresh_and_reconnects_and_forbidden_exits() {
    let ws_id = Uuid::now_v7();
    let user_id = Uuid::now_v7();
    let dev_id = Uuid::now_v7();
    let sse_attempt = Arc::new(AtomicUsize::new(0));
    let sa_srv = Arc::clone(&sse_attempt);
    let refresh_calls = Arc::new(AtomicUsize::new(0));
    let rc_srv = Arc::clone(&refresh_calls);

    let profile = UserProfileDto {
        user_id,
        email: "op@magatzem.local".to_string(),
        full_name: "Operador SSE".to_string(),
        status: "active".to_string(),
        workspaces: vec![],
    };

    let server = MockServer::spawn(move |req, mut stream| {
        match (req.method.as_str(), req.target.as_str()) {
            ("POST", "/v1/auth/refresh") => {
                rc_srv.fetch_add(1, Ordering::SeqCst);
                let body: AuthRefreshRequestDto = serde_json::from_slice(&req.body).unwrap();
                assert_eq!(body.refresh_token, "sse-rt-1");
                let pair = AuthTokenPairDto {
                    token_type: "Bearer".to_string(),
                    access_token: "sse-at-2".to_string(),
                    refresh_token: "sse-rt-2".to_string(),
                    expires_at: "2099-01-01T01:00:00Z".to_string(),
                    expires_in: 900,
                    user: profile.clone(),
                };
                write_json_response(&mut stream, 200, "OK", &serde_json::to_string(&pair).unwrap());
            }
            ("GET", "/v1/sync/stream") => {
                let n = sa_srv.fetch_add(1, Ordering::SeqCst);
                let auth_hdr = req.header("authorization").unwrap_or_default().to_string();
                let payload = if n == 0 {
                    assert_eq!(auth_hdr, "Bearer sse-at-1");
                    "event: revoked\ndata: {\"reason\":\"token_expired\"}\n\n"
                } else {
                    assert_eq!(auth_hdr, "Bearer sse-at-2");
                    "event: revoked\ndata: {\"code\":\"FORBIDDEN_PERMISSION\"}\n\n"
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n{payload}"
                );
                let _ = stream.write_all(resp.as_bytes());
                let _ = stream.flush();
            }
            _ => write_json_response(&mut stream, 404, "Not Found", "{}"),
        }
    });

    let store = Arc::new(InMemorySessionStore::with_session(StoredSession {
        auth_mode: SessionAuthMode::Native,
        access_token: "sse-at-1".to_string(),
        refresh_token: Some("sse-rt-1".to_string()),
        expires_at: None,
        workspace_id: Some(ws_id),
        user_email: Some("op@magatzem.local".to_string()),
        user_full_name: Some("Operador SSE".to_string()),
        issuer_url: None,
        token_endpoint: None,
        client_id: None,
    }));
    let auth = Arc::new(AuthManager::new(store.clone()));
    let http = ApiHttpClient::new(
        ApiClientConfig::new(&server.base_url, dev_id).unwrap(),
        auth,
    );
    let sse = SseClient::new(
        http,
        SseConfig {
            connect_timeout: Duration::from_secs(2),
            response_header_timeout: Duration::from_secs(2),
            read_poll_interval: Duration::from_millis(100),
            max_stream_duration: Duration::from_secs(5),
            backoff: BackoffPolicy {
                initial: Duration::from_millis(10),
                max: Duration::from_millis(50),
                multiplier: 2,
            },
        },
    );

    let mut events = Vec::new();
    let stop = StopSignal::new();
    let exit = sse.run(ws_id, None, &stop, |ev| {
        events.push(ev);
    }).unwrap();

    assert_eq!(exit, SseExitReason::PermissionRevoked);
    assert_eq!(refresh_calls.load(Ordering::SeqCst), 1);
    assert_eq!(sse_attempt.load(Ordering::SeqCst), 2);
    assert!(events.iter().any(|e| matches!(e, SseEvent::PermissionRevoked)));
    assert_eq!(store.load().unwrap().unwrap().access_token, "sse-at-2");
}
