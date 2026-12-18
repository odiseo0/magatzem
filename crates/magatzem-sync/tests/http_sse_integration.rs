use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Barrier};
use std::time::{Duration, Instant};

use chrono::Utc;
use magatzem_core::{ApiErrorCode, PermissionGrant, WorkspacePermissions, WorkspaceRole};
use magatzem_sync::contracts::{
    AuthTokensResponse, SyncAudienceDto, SyncChangeKindDto, SyncChangeLogDto, SyncChangesResponse,
    SyncOperationEnvelope, SyncOperationsResponse, SyncSnapshotResponse, WorkspaceCurrentDto,
};
use magatzem_sync::{
    ApiClientConfig, ApiHttpClient, AuthManager, BackoffPolicy, InMemorySessionStore, SessionStore,
    SseClient, SseConfig, SseEvent, SseExitReason, StopSignal, StoredSession, SyncError,
    SyncOperationReceipt, SyncOperationStatus, validate_api_base_url,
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

#[test]
fn http_client_end_to_end_login_workspace_sync_and_errors() {
    let ws_id = Uuid::now_v7();
    let dev_id = Uuid::now_v7();
    let op_applied = Uuid::now_v7();
    let op_conflict = Uuid::now_v7();
    let change_id = Uuid::now_v7();
    let ws_header_states = Arc::new(std::sync::Mutex::new(Vec::<Option<String>>::new()));
    let ws_header_states_srv = Arc::clone(&ws_header_states);

    let server = MockServer::spawn(move |req, mut stream| {
        assert_eq!(req.header("x-device-id"), Some(dev_id.to_string().as_str()));

        match (req.method.as_str(), req.target.as_str()) {
            ("POST", "/v1/auth/login") => {
                assert!(req.header("authorization").is_none());
                assert!(req.header("x-workspace-id").is_none());
                let resp = AuthTokensResponse {
                    access_token: "tok-live-1".to_string(),
                    refresh_token: "rt-live-1".to_string(),
                    expires_at: Some((Utc::now() + chrono::Duration::minutes(15)).to_rfc3339()),
                    workspace_id: Some(ws_id),
                };
                write_json_response(&mut stream, 200, "OK", &serde_json::to_string(&resp).unwrap());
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
                    snapshot_at: "2026-12-18T03:00:00Z".to_string(),
                    workspace: sample_workspace(ws_id),
                    locations: vec![],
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
                    cursor: 12,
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
                        )
                        .unwrap(),
                        SyncOperationReceipt::new(
                            op_conflict,
                            SyncOperationStatus::Conflict,
                            None,
                            Some(ApiErrorCode::InsufficientStock),
                            Some("Sin stock".to_string()),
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
    let client = ApiHttpClient::new(cfg, auth);

    let session = client.login("admin@magatzem.local", "secreto-123").unwrap();
    assert_eq!(session.workspace_id, Some(ws_id));
    assert!(!format!("{session:?}").contains("tok-live-1"));
    assert!(!format!("{client:?}").contains("tok-live-1"));

    // Bootstrap workspace with None and subsequent call with Some(ws_id).
    assert_eq!(client.current_workspace(None).unwrap().workspace_id, ws_id);
    assert_eq!(
        client.current_workspace(Some(ws_id)).unwrap().workspace_id,
        ws_id
    );
    assert_eq!(
        *ws_header_states.lock().unwrap(),
        vec![None, Some(ws_id.to_string())]
    );

    let snap = client.fetch_sync_snapshot(ws_id).unwrap();
    assert_eq!(snap.cursor, 10);

    let changes = client.fetch_sync_changes(ws_id, 5, 200).unwrap();
    assert_eq!(changes.cursor, 12);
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
            ("POST", "/v1/auth/refresh") => {
                let n = refresh_calls_srv.fetch_add(1, Ordering::SeqCst);
                let body: serde_json::Value = serde_json::from_slice(&req.body).unwrap();
                if body["refreshToken"] == "rt-valid" && n == 0 {
                    std::thread::sleep(Duration::from_millis(50));
                    let resp = AuthTokensResponse {
                        access_token: "fresh-tok".to_string(),
                        refresh_token: "rt-rotated".to_string(),
                        expires_at: Some(
                            (Utc::now() + chrono::Duration::minutes(15)).to_rfc3339(),
                        ),
                        workspace_id: Some(ws_id),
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
                        r#"{"error":{"code":"UNAUTHORIZED","message":"Refresh revocado"}}"#,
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

    let store = Arc::new(InMemorySessionStore::with_session(StoredSession {
        access_token: "stale-tok".to_string(),
        refresh_token: "rt-valid".to_string(),
        expires_at: None,
        workspace_id: Some(ws_id),
        user_email: Some("op@magatzem.local".to_string()),
    }));
    let auth = Arc::new(AuthManager::new(store.clone()));
    let client = ApiHttpClient::new(ApiClientConfig::new(&server.base_url, dev_id).unwrap(), auth);

    let barrier = Arc::new(Barrier::new(2));
    let mut handles = Vec::new();
    for _ in 0..2 {
        let c = client.clone();
        let b = Arc::clone(&barrier);
        handles.push(std::thread::spawn(move || {
            b.wait();
            c.current_workspace(Some(ws_id))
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

    // Even if /v1/auth/refresh succeeds (200), if the single retried protected HTTP call
    // still returns 401, ApiHttpClient stops after 1 retry (2 protected attempts total) and
    // clears SessionStore.
    let always_401_calls = Arc::new(AtomicUsize::new(0));
    let always_401_calls_srv = Arc::clone(&always_401_calls);
    let always_401_refresh_calls = Arc::new(AtomicUsize::new(0));
    let always_401_refresh_calls_srv = Arc::clone(&always_401_refresh_calls);
    let always_401_srv = MockServer::spawn(move |req, mut stream| {
        match (req.method.as_str(), req.target.as_str()) {
            ("POST", "/v1/auth/refresh") => {
                always_401_refresh_calls_srv.fetch_add(1, Ordering::SeqCst);
                let resp = AuthTokensResponse {
                    access_token: "still-rejected-tok".to_string(),
                    refresh_token: "rt-new".to_string(),
                    expires_at: None,
                    workspace_id: Some(ws_id),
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
    let store_retry_401 = Arc::new(InMemorySessionStore::with_session(StoredSession {
        access_token: "initial-401-tok".to_string(),
        refresh_token: "rt-ok".to_string(),
        expires_at: None,
        workspace_id: Some(ws_id),
        user_email: None,
    }));
    let client_retry_401 = ApiHttpClient::new(
        ApiClientConfig::new(&always_401_srv.base_url, dev_id).unwrap(),
        Arc::new(AuthManager::new(store_retry_401.clone())),
    );
    let retry_err = client_retry_401.current_workspace(Some(ws_id)).unwrap_err();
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

    // 1. Reconnect + Last-Event-ID + 401 refresh + cooperative stop during idle open stream.
    let server = MockServer::spawn(move |req, mut stream| {
        match (req.method.as_str(), req.target.as_str()) {
            ("POST", "/v1/auth/refresh") => {
                let resp = AuthTokensResponse {
                    access_token: "sse-tok-2".to_string(),
                    refresh_token: "sse-rt-2".to_string(),
                    expires_at: None,
                    workspace_id: Some(ws_id),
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
                assert_eq!(req.header("authorization"), Some("Bearer sse-tok-2"));
                if idx == 1 {
                    let headers = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n";
                    let body = ": keep-alive\r\nretry: 30\r\nid: evt-99\r\nevent: sync\r\ndata: {\"seq\":99\r\ndata: }\r\n\r\n";
                    let _ = stream.write_all(headers.as_bytes());
                    let _ = stream.write_all(body.as_bytes());
                    let _ = stream.flush();
                    // Close cleanly to simulate network drop before evt-100.
                    return;
                }
                if req.header("last-event-id") == Some("evt-99") {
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
                // On attempt 3, `Last-Event-ID` must STILL equal `evt-99` before `evt-100` arrives.
                assert_eq!(req.header("last-event-id"), Some("evt-99"));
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

    let store = Arc::new(InMemorySessionStore::with_session(StoredSession {
        access_token: "sse-tok-1".to_string(),
        refresh_token: "sse-rt-1".to_string(),
        expires_at: None,
        workspace_id: Some(ws_id),
        user_email: None,
    }));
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
    assert_eq!(exit, SseExitReason::Stopped);
    assert!(saw_last_event_id.load(Ordering::SeqCst));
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
    let store2 = Arc::new(InMemorySessionStore::with_session(StoredSession {
        access_token: "idle-tok".to_string(),
        refresh_token: "idle-rt".to_string(),
        expires_at: None,
        workspace_id: Some(ws_id),
        user_email: None,
    }));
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
        let store_t = Arc::new(InMemorySessionStore::with_session(StoredSession {
            access_token: "t".to_string(),
            refresh_token: "r".to_string(),
            expires_at: None,
            workspace_id: Some(ws_id),
            user_email: None,
        }));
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
    let store_b = Arc::new(InMemorySessionStore::with_session(StoredSession {
        access_token: "b".to_string(),
        refresh_token: "r".to_string(),
        expires_at: None,
        workspace_id: Some(ws_id),
        user_email: None,
    }));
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

    // 5. SSE /v1/auth/refresh returns 200, but retried GET /v1/sync/stream still returns 401:
    // stops cleanly with SessionExpired after 1 retry (2 stream calls) and clears SessionStore.
    let sse_401_stream_calls = Arc::new(AtomicUsize::new(0));
    let sse_401_stream_calls_srv = Arc::clone(&sse_401_stream_calls);
    let sse_401_server = MockServer::spawn(move |req, mut stream| {
        match (req.method.as_str(), req.target.as_str()) {
            ("POST", "/v1/auth/refresh") => {
                let resp = AuthTokensResponse {
                    access_token: "sse-still-bad".to_string(),
                    refresh_token: "sse-rt-next".to_string(),
                    expires_at: None,
                    workspace_id: Some(ws_id),
                };
                write_json_response(&mut stream, 200, "OK", &serde_json::to_string(&resp).unwrap());
            }
            ("GET", "/v1/sync/stream") => {
                assert!(req.header("last-event-id").is_none());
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
    let store_sse_401 = Arc::new(InMemorySessionStore::with_session(StoredSession {
        access_token: "sse-initial-bad".to_string(),
        refresh_token: "sse-rt-ok".to_string(),
        expires_at: None,
        workspace_id: Some(ws_id),
        user_email: None,
    }));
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
    assert!(sse_401_events.lock().unwrap().contains(&SseEvent::SessionExpired));
    assert!(store_sse_401.load().unwrap().is_none());
}
