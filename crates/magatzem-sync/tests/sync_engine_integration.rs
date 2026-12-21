use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::NaiveDate;
use magatzem_core::{
    ApiErrorCode, CaptureMethod, CountingUnit, ItemKind, LocationRole, LocationType, MovementKind,
    OutboxStatus, PermissionGrant, StockThresholds, WorkspacePermissions, WorkspaceRole,
};
use magatzem_storage::{
    DashboardQuery, DiscardDependentsPolicy, EnqueueMovementInput, EnqueueOutboxInput,
    EntityStatus, MediaPurpose, MediaUploadStatus, OfflineMediaInput, SnapshotProjection,
    StockBalanceProjection, Storage, StorageError, WorkspaceContextProjection,
};
use magatzem_sync::contracts::{
    ConfirmMediaResponse, ConflictResolutionKind, ItemDto, LocationDto, MovementDto,
    PresignUploadResponse, ResolveEscalatedConflictRequest, ResolveEscalatedConflictResponse,
    StockBalanceDto, SyncAudienceDto, SyncChangeKindDto, SyncChangeLogDto, SyncChangesResponse,
    SyncOperationsRequest, SyncOperationsResponse, SyncSnapshotResponse, UserProfileDto,
    WorkspaceCurrentDto, WorkspaceSummaryDto,
};
use magatzem_sync::{
    ApiClientConfig, ApiHttpClient, AuthManager, ConflictDiscardOptions, ConflictReconciler,
    ConflictRetryOptions, GarageMediaClient, InMemorySessionStore, MediaQueueWorker,
    MediaWorkerConfig, SessionAuthMode, StoredSession, SyncEngine, SyncEngineConfig, SyncError,
    SyncOperationReceipt, SyncOperationStatus,
};
use sha2::{Digest, Sha256};
use uuid::Uuid;

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let path = std::env::temp_dir().join(format!("magatzem-sync-e2e-{label}-{}", Uuid::now_v7()));
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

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

fn write_response(
    stream: &mut TcpStream,
    status: u16,
    reason: &str,
    content_type: &str,
    body: &[u8],
) {
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body);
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

fn build_engine(
    api_url: &str,
    cache_dir: &TempDir,
    ws_id: Uuid,
    dev_id: Uuid,
) -> SyncEngine {
    build_engine_with_config(api_url, cache_dir, ws_id, dev_id, SyncEngineConfig::default())
}

fn build_engine_with_config(
    api_url: &str,
    cache_dir: &TempDir,
    ws_id: Uuid,
    dev_id: Uuid,
    config: SyncEngineConfig,
) -> SyncEngine {
    let store = Arc::new(InMemorySessionStore::with_session(StoredSession {
        auth_mode: SessionAuthMode::Oidc,
        access_token: "sync-jwt".to_string(),
        refresh_token: Some("sync-rt".to_string()),
        expires_at: None,
        workspace_id: Some(ws_id),
        user_email: Some("op@magatzem.local".to_string()),
        user_full_name: Some("Operador Sync".to_string()),
        issuer_url: None,
        token_endpoint: None,
        client_id: None,
    }));
    let auth = Arc::new(AuthManager::new(store));
    let http = ApiHttpClient::new(ApiClientConfig::new(api_url, dev_id).unwrap(), auth);
    let media_client = GarageMediaClient::new(http.clone());
    let media_worker = MediaQueueWorker::new(
        media_client,
        cache_dir.path.clone(),
        MediaWorkerConfig {
            batch_size: 8,
            max_transient_retries: 0,
            retry_backoff: Duration::from_millis(5),
        },
    );
    SyncEngine::new(http, media_worker, config)
}

fn sample_user_profile(workspaces: Vec<WorkspaceSummaryDto>) -> UserProfileDto {
    UserProfileDto {
        user_id: Uuid::now_v7(),
        email: "op@magatzem.local".to_string(),
        full_name: "Operador Sync".to_string(),
        status: "active".to_string(),
        workspaces,
    }
}

fn sample_workspace_summary(ws_id: Uuid, name: &str, status: &str) -> WorkspaceSummaryDto {
    WorkspaceSummaryDto {
        workspace_id: ws_id,
        name: name.to_string(),
        time_zone: "UTC".to_string(),
        default_currency: "USD".to_string(),
        status: status.to_string(),
        role: WorkspaceRole::Owner,
        inventory_read: PermissionGrant::Granted,
        inventory_use: PermissionGrant::Granted,
        inventory_manage: PermissionGrant::Granted,
        analytics_read: PermissionGrant::Granted,
    }
}

fn sample_workspace_dto(ws_id: Uuid, perms: WorkspacePermissions) -> WorkspaceCurrentDto {
    WorkspaceCurrentDto {
        workspace_id: ws_id,
        name: "Almacen E2E".to_string(),
        time_zone: "UTC".to_string(),
        default_currency: "USD".to_string(),
        status: Some("active".to_string()),
        role: WorkspaceRole::Member,
        permissions: perms,
        updated_at: Some("2026-12-18T03:00:00Z".to_string()),
    }
}

fn sample_item_dto(ws_id: Uuid, item_id: Uuid, loc_id: Uuid, version: i64) -> ItemDto {
    ItemDto {
        id: item_id,
        workspace_id: ws_id,
        sku: Some("SKU-E2E".to_string()),
        barcode: Some("75000099".to_string()),
        qr_token: "qr-e2e".to_string(),
        name: "Botas Dielectricas".to_string(),
        photo_media_id: None,
        template_item_code: None,
        item_kind: ItemKind::Consumable,
        category: "Seguridad".to_string(),
        custom_attributes: serde_json::json!({"talla": 42}),
        base_unit: CountingUnit::Unit,
        pack_size_note: None,
        thresholds: StockThresholds::new(2, 10).unwrap(),
        safety_stock_days: 3,
        ordering_cost: Some("10.00".to_string()),
        holding_cost_annual: Some("1.00".to_string()),
        preferred_supplier_id: None,
        default_location_id: Some(loc_id),
        asset_status: None,
        maintenance_notes: None,
        next_maintenance_date: None,
        last_unit_cost: Some("25.00".to_string()),
        last_sale_price: Some("40.00".to_string()),
        currency: Some("USD".to_string()),
        notes: None,
        status: EntityStatus::Active,
        version,
        updated_at: "2026-12-18T03:00:00Z".to_string(),
    }
}

fn sample_location_dto(ws_id: Uuid, loc_id: Uuid) -> LocationDto {
    LocationDto {
        id: loc_id,
        workspace_id: ws_id,
        parent_id: None,
        name: "Pasillo A".to_string(),
        code: "PA-1".to_string(),
        location_type: LocationType::Zone,
        location_role: LocationRole::PickFace,
        qr_token: "qr-pa1".to_string(),
        rfid_epc: None,
        map_x: None,
        map_y: None,
        status: EntityStatus::Active,
        version: 1,
        updated_at: "2026-12-18T03:00:00Z".to_string(),
    }
}

#[test]
fn sync_engine_e2e_snapshot_offline_movement_media_chain_and_atomic_cursor_swap() {
    let ws_id = Uuid::now_v7();
    let dev_id = Uuid::now_v7();
    let loc_id = Uuid::now_v7();
    let item_id = Uuid::now_v7();
    let temp = TempDir::new("e2e-photo");
    let cache_dir = TempDir::new("e2e-cache");

    let photo_bytes = b"WEBP-E2E-INCIDENT-PHOTO";
    let photo_sha = hex::encode(Sha256::digest(photo_bytes));
    let photo_path = temp.path.join("inc.webp");
    fs::write(&photo_path, photo_bytes).unwrap();

    let garage_puts = Arc::new(AtomicUsize::new(0));
    let garage_puts_srv = Arc::clone(&garage_puts);
    let garage = MockServer::spawn(move |req, mut stream| {
        assert_eq!(req.method, "PUT");
        assert!(req.header("authorization").is_none());
        assert!(req.header("x-workspace-id").is_none());
        assert!(req.header("x-device-id").is_none());
        garage_puts_srv.fetch_add(1, Ordering::SeqCst);
        write_response(&mut stream, 200, "OK", "text/plain", b"");
    });

    let changes_cursors = Arc::new(Mutex::new(Vec::<String>::new()));
    let changes_cursors_srv = Arc::clone(&changes_cursors);
    let server_cursor = Arc::new(AtomicUsize::new(10));
    let server_cursor_srv = Arc::clone(&server_cursor);
    let server_qty = Arc::new(AtomicUsize::new(5));
    let server_qty_srv = Arc::clone(&server_qty);
    let pending_changes = Arc::new(Mutex::new(Vec::<SyncChangeLogDto>::new()));
    let pending_changes_srv = Arc::clone(&pending_changes);
    let garage_url = garage.base_url.clone();

    let api = MockServer::spawn(move |req, mut stream| {
        let (path, query) = req
            .target
            .split_once('?')
            .map_or((req.target.as_str(), ""), |(p, q)| (p, q));

        match (req.method.as_str(), path) {
            ("GET", "/v1/auth/me") => {
                assert!(req.header("x-workspace-id").is_none());
                let profile = sample_user_profile(vec![sample_workspace_summary(
                    ws_id,
                    "Almacen E2E",
                    "active",
                )]);
                write_response(
                    &mut stream,
                    200,
                    "OK",
                    "application/json",
                    serde_json::to_string(&profile).unwrap().as_bytes(),
                );
            }
            ("GET", "/v1/workspaces/current") => {
                let ws = sample_workspace_dto(ws_id, WorkspacePermissions::owner_all());
                write_response(
                    &mut stream,
                    200,
                    "OK",
                    "application/json",
                    serde_json::to_string(&ws).unwrap().as_bytes(),
                );
            }
            ("GET", "/v1/sync/snapshot") => {
                let snap = SyncSnapshotResponse {
                    cursor: 10,
                    generated_at: "2026-12-18T03:00:00Z".to_string(),
                    workspace: sample_workspace_dto(ws_id, WorkspacePermissions::owner_all()),
                    locations: vec![sample_location_dto(ws_id, loc_id)],
                    suppliers: vec![],
                    categories: Vec::new(),
                    items: vec![sample_item_dto(ws_id, item_id, loc_id, 1)],
                    item_uoms: vec![],
                    stock_balances: vec![StockBalanceDto {
                        workspace_id: ws_id,
                        item_id,
                        location_id: loc_id,
                        qty_on_hand: u32::try_from(server_qty_srv.load(Ordering::SeqCst)).unwrap(),
                        updated_at: "2026-12-18T03:00:00Z".to_string(),
                    }],
                    batches: vec![],
                    rfid_tags: vec![],
                    movements: vec![],
                    restock_orders: vec![],
                    restock_order_items: vec![],
                    cycle_counts: vec![],
                    incidents: vec![],
                };
                write_response(
                    &mut stream,
                    200,
                    "OK",
                    "application/json",
                    serde_json::to_string(&snap).unwrap().as_bytes(),
                );
            }
            ("POST", "/v1/media/presign-upload") => {
                let body: serde_json::Value = serde_json::from_slice(&req.body).unwrap();
                let media_id: Uuid = serde_json::from_value(body["mediaId"].clone()).unwrap();
                let mut required_headers = BTreeMap::new();
                required_headers.insert("Content-Type".to_string(), "image/webp".to_string());
                let resp = PresignUploadResponse {
                    media_id,
                    upload_url: format!("{garage_url}/bucket/{media_id}.webp"),
                    expires_at: "2026-12-18T04:00:00Z".to_string(),
                    required_headers,
                };
                write_response(
                    &mut stream,
                    201,
                    "Created",
                    "application/json",
                    serde_json::to_string(&resp).unwrap().as_bytes(),
                );
            }
            ("POST", p) if p.ends_with("/confirm") => {
                let id_seg = p.strip_prefix("/v1/media/").unwrap().strip_suffix("/confirm").unwrap();
                let media_id = Uuid::parse_str(id_seg).unwrap();
                let resp = ConfirmMediaResponse {
                    media_id,
                    status: "ready".to_string(),
                    confirmed_at: Some("2026-12-18T03:02:00Z".to_string()),
                };
                write_response(
                    &mut stream,
                    200,
                    "OK",
                    "application/json",
                    serde_json::to_string(&resp).unwrap().as_bytes(),
                );
            }
            ("POST", "/v1/sync/operations") => {
                let payload: SyncOperationsRequest = serde_json::from_slice(&req.body).unwrap();
                let mut receipts = Vec::new();
                let mut queue = pending_changes_srv.lock().unwrap();
                for op in payload.operations {
                    let next_seq = i64::try_from(server_cursor_srv.fetch_add(1, Ordering::SeqCst) + 1)
                        .unwrap();
                    if op.action == "RecordMovement" {
                        let before = server_qty_srv.load(Ordering::SeqCst);
                        server_qty_srv.store(before - 1, Ordering::SeqCst);
                        let after = before - 1;
                        queue.push(SyncChangeLogDto {
                            seq: next_seq,
                            audience: SyncAudienceDto::Inventory,
                            entity_type: "stock_balance".to_string(),
                            entity_id: item_id,
                            change_kind: SyncChangeKindDto::Upsert,
                            payload: serde_json::to_value(StockBalanceDto {
                                workspace_id: ws_id,
                                item_id,
                                location_id: loc_id,
                                qty_on_hand: u32::try_from(after).unwrap(),
                                updated_at: "2026-12-18T03:03:00Z".to_string(),
                            })
                            .unwrap(),
                            occurred_at: "2026-12-18T03:03:00Z".to_string(),
                        });
                        queue.push(SyncChangeLogDto {
                            seq: next_seq,
                            audience: SyncAudienceDto::Inventory,
                            entity_type: "inventory_movement".to_string(),
                            entity_id: Uuid::now_v7(),
                            change_kind: SyncChangeKindDto::Upsert,
                            payload: serde_json::to_value(MovementDto {
                                id: Uuid::now_v7(),
                                workspace_id: ws_id,
                                item_id,
                                location_id: loc_id,
                                target_location_id: None,
                                batch_id: None,
                                rfid_tag_id: None,
                                restock_order_id: None,
                                cycle_count_id: None,
                                scan_session_id: None,
                                movement_kind: MovementKind::UsageOut,
                                capture_method: CaptureMethod::Qr,
                                qty_delta: -1,
                                qty_before: u32::try_from(before).unwrap(),
                                qty_after: u32::try_from(after).unwrap(),
                                unit_cost: None,
                                unit_sale_price: None,
                                currency: None,
                                reason: None,
                                actor_user_id: Some(Uuid::now_v7()),
                                integration_token_id: None,
                                operation_id: Some(op.operation_id),
                                occurred_at: op.occurred_at.clone(),
                                created_at: "2026-12-18T03:03:00Z".to_string(),
                            })
                            .unwrap(),
                            occurred_at: "2026-12-18T03:03:00Z".to_string(),
                        });
                    }
                    receipts.push(
                        SyncOperationReceipt::new(
                            op.operation_id,
                            SyncOperationStatus::Applied,
                            Some(next_seq),
                            None,
                            None,
                            None,
                        )
                        .unwrap(),
                    );
                }
                let resp = SyncOperationsResponse { results: receipts };
                write_response(
                    &mut stream,
                    200,
                    "OK",
                    "application/json",
                    serde_json::to_string(&resp).unwrap().as_bytes(),
                );
            }
            ("GET", "/v1/sync/changes") => {
                changes_cursors_srv.lock().unwrap().push(query.to_string());
                let cursor_param: i64 = query
                    .split('&')
                    .find_map(|p| p.strip_prefix("cursor="))
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0);
                let changes: Vec<SyncChangeLogDto> = pending_changes_srv
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|c| c.seq > cursor_param)
                    .cloned()
                    .collect();
                let next_c = i64::try_from(server_cursor_srv.load(Ordering::SeqCst)).unwrap();
                let resp = SyncChangesResponse {
                    cursor: cursor_param,
                    next_cursor: next_c,
                    has_more: false,
                    requires_snapshot: false,
                    changes,
                };
                write_response(
                    &mut stream,
                    200,
                    "OK",
                    "application/json",
                    serde_json::to_string(&resp).unwrap().as_bytes(),
                );
            }
            _ => write_response(&mut stream, 404, "Not Found", "application/json", b"{}"),
        }
    });

    let db_mutex = Mutex::new(Storage::open_in_memory().unwrap());
    let engine = build_engine(&api.base_url, &cache_dir, ws_id, dev_id);

    // 1. Initial sync bootstraps workspace & snapshot (`cursor = 10`).
    let first = engine.sync_once(&db_mutex, None, None).unwrap();
    assert!(first.snapshot_applied);
    assert_eq!(first.cursor_after, 10);

    // 2. Record offline `-1` movement + offline photo + dependent `CreateIncident` (`depends_on: [media_id]`)
    //    + second-hop outbox chain `ResolveIncident` (`depends_on: [inc.operation_id]`) drained in Round 2.
    let (mv_op_id, inc_op_id, chain_op_id, media_id) = {
        let mut db = db_mutex.lock().unwrap();
        let mv = db
            .enqueue_stock_movement(EnqueueMovementInput {
                workspace_id: ws_id,
                item_id,
                location_id: loc_id,
                movement_kind: MovementKind::UsageOut,
                capture_method: CaptureMethod::Qr,
                qty_delta: -1,
                batch_id: None,
                reason: None,
                depends_on: vec![],
            })
            .unwrap();
        assert_eq!(db.folded_balance_at(ws_id, item_id, loc_id).unwrap().folded_qty, 4);

        let media = db
            .enqueue_offline_media(OfflineMediaInput {
                media_id: None,
                purpose: MediaPurpose::IncidentPhoto,
                local_path: photo_path.to_string_lossy().into_owned(),
                mime_type: "image/webp".to_string(),
                byte_size: i64::try_from(photo_bytes.len()).unwrap(),
                sha256: photo_sha,
            })
            .unwrap();
        let inc_id = Uuid::now_v7();
        let inc = db
            .enqueue_outbox_operation(EnqueueOutboxInput {
                action: "CreateIncident".to_string(),
                entity_type: "incident".to_string(),
                entity_id: inc_id.to_string(),
                payload_json: serde_json::json!({
                    "incidentId": inc_id,
                    "photoMediaId": media.media_id
                })
                .to_string(),
                depends_on: vec![media.media_id],
                intent: None,
            })
            .unwrap();
        let chain = db
            .enqueue_outbox_operation(EnqueueOutboxInput {
                action: "ResolveIncident".to_string(),
                entity_type: "incident".to_string(),
                entity_id: inc_id.to_string(),
                payload_json: serde_json::json!({
                    "incidentId": inc_id,
                    "resolution": "resolved"
                })
                .to_string(),
                depends_on: vec![inc.operation_id],
                intent: None,
            })
            .unwrap();
        (mv.operation_id, inc.operation_id, chain.operation_id, media.media_id)
    };

    // 3. `sync_once`: changes(10) -> Garage upload -> Round 1 pushes [mv, inc] -> changes(10) swap ->
    //    Round 2 pushes unblocked [chain] -> changes(12) swap!
    let second = engine.sync_once(&db_mutex, Some(ws_id), None).unwrap();
    assert_eq!(second.media_report.confirmed, 1);
    assert_eq!(second.operations_applied, 3);
    assert_eq!(second.cursor_after, 13);
    assert_eq!(garage_puts.load(Ordering::SeqCst), 1);

    let cursors_seen = changes_cursors.lock().unwrap();
    assert_eq!(cursors_seen.len(), 3);
    assert!(cursors_seen[0].starts_with("cursor=10&"));
    assert!(
        cursors_seen[1].starts_with("cursor=10&"),
        "Round 1 swap must pull starting from C_prev=10, got {:?}",
        cursors_seen[1]
    );
    assert!(
        cursors_seen[2].starts_with("cursor=12&"),
        "Round 2 swap must pull starting from C_prev=12, got {:?}",
        cursors_seen[2]
    );

    let db = db_mutex.lock().unwrap();
    assert!(db.list_outbox_pending().unwrap().is_empty());
    assert!(!db.has_local_intent(mv_op_id).unwrap());
    assert!(!db.has_local_intent(inc_op_id).unwrap());
    assert!(!db.has_local_intent(chain_op_id).unwrap());
    assert_eq!(
        db.get_media_entry(media_id).unwrap().unwrap().upload_status,
        MediaUploadStatus::Confirmed
    );
    let folded = db.folded_balance_at(ws_id, item_id, loc_id).unwrap();
    assert_eq!(folded.accepted_qty, 4);
    assert_eq!(folded.pending_delta, 0);
    assert_eq!(folded.folded_qty, 4);
}

#[test]
fn sync_engine_handles_410_resync_transient_503_release_403_pause_and_disk_crash_recovery() {
    let ws_id = Uuid::now_v7();
    let dev_id = Uuid::now_v7();
    let loc_id = Uuid::now_v7();
    let item_id = Uuid::now_v7();
    let temp = TempDir::new("crash-db");
    let cache_dir = TempDir::new("crash-cache");
    let db_path = temp.path.join("client.sqlite");

    // 1. Create a file-backed DB with crashed `sending` outbox + `uploading` media rows.
    let (crashed_op_id, crashed_media_id) = {
        let mut storage = Storage::open(&db_path).unwrap();
        storage.bind_workspace(ws_id).unwrap();
        let ts = "2026-12-18T03:00:00Z".to_string();
        storage
            .apply_snapshot(&SnapshotProjection {
                workspace: WorkspaceContextProjection {
                    workspace_id: ws_id,
                    name: "Crash Recovery".to_string(),
                    time_zone: "UTC".to_string(),
                    default_currency: "USD".to_string(),
                    role: WorkspaceRole::Owner,
                    permissions: WorkspacePermissions::owner_all(),
                    updated_at: ts.clone(),
                },
                cursor: 20,
                snapshot_at: ts.clone(),
                locations: vec![magatzem_storage::LocationProjection {
                    id: loc_id,
                    workspace_id: ws_id,
                    parent_id: None,
                    name: "Z1".to_string(),
                    code: "Z1".to_string(),
                    location_type: LocationType::Zone,
                    location_role: LocationRole::PickFace,
                    qr_token: "qr-z1".to_string(),
                    rfid_epc: None,
                    map_x: None,
                    map_y: None,
                    status: EntityStatus::Active,
                    version: 1,
                    updated_at: ts.clone(),
                }],
                suppliers: vec![],
                categories: Vec::new(),
                items: vec![magatzem_storage::ItemProjection {
                    id: item_id,
                    workspace_id: ws_id,
                    sku: Some("S1".to_string()),
                    barcode: None,
                    qr_token: "qr-s1".to_string(),
                    name: "Tornillo".to_string(),
                    photo_media_id: None,
                    template_item_code: None,
                    item_kind: ItemKind::Consumable,
                    category: "Ferreteria".to_string(),
                    custom_attributes_json: "{}".to_string(),
                    base_unit: CountingUnit::Unit,
                    pack_size_note: None,
                    thresholds: StockThresholds::new(1, 5).unwrap(),
                    safety_stock_days: 1,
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
                    updated_at: ts.clone(),
                }],
                item_uoms: vec![],
                stock_balances: vec![StockBalanceProjection {
                    workspace_id: ws_id,
                    item_id,
                    location_id: loc_id,
                    qty_on_hand: 10,
                    updated_at: ts,
                }],
                batches: vec![],
                rfid_tags: vec![],
                movements: vec![],
                restock_orders: vec![],
                restock_order_items: vec![],
                cycle_counts: vec![],
                incidents: vec![],
            })
            .unwrap();

        let mv = storage
            .enqueue_stock_movement(EnqueueMovementInput {
                workspace_id: ws_id,
                item_id,
                location_id: loc_id,
                movement_kind: MovementKind::UsageOut,
                capture_method: CaptureMethod::Manual,
                qty_delta: -1,
                batch_id: None,
                reason: None,
                depends_on: vec![],
            })
            .unwrap();
        let claimed_ops = storage.claim_ready_outbox_batch(10).unwrap();
        assert_eq!(claimed_ops.len(), 1);
        assert_eq!(claimed_ops[0].record.operation_id, mv.operation_id);

        let missing_file = temp.path.join("broken_upload.webp");
        fs::write(&missing_file, b"bytes").unwrap();
        let media = storage
            .enqueue_offline_media(OfflineMediaInput {
                media_id: None,
                purpose: MediaPurpose::ItemPhoto,
                local_path: missing_file.to_string_lossy().into_owned(),
                mime_type: "image/webp".to_string(),
                byte_size: 5,
                sha256: hex::encode(Sha256::digest(b"bytes")),
            })
            .unwrap();
        let claimed_media = storage.claim_pending_media_batch(10).unwrap();
        assert_eq!(claimed_media.len(), 1);
        // Simulate crash: `sending` outbox and `uploading` media persisted on disk.
        (mv.operation_id, media.media_id)
    };

    // Modes: 0 => changes 410 + snapshot(25) + operations 503; 1 => 403 revoked;
    //        2 => 200 read=None; 3 => 200 read=Granted, use=None + operations 403
    let mode = Arc::new(AtomicUsize::new(0));
    let mode_srv = Arc::clone(&mode);
    let sync_calls_when_revoked = Arc::new(AtomicUsize::new(0));
    let sync_calls_when_revoked_srv = Arc::clone(&sync_calls_when_revoked);
    let garage = MockServer::spawn(|_, mut stream| {
        write_response(&mut stream, 200, "OK", "text/plain", b"");
    });
    let garage_url = garage.base_url.clone();

    let api = MockServer::spawn(move |req, mut stream| {
        let m = mode_srv.load(Ordering::SeqCst);
        let path = req.target.split('?').next().unwrap();

        if m == 1 && path != "/v1/auth/refresh" {
            write_response(
                &mut stream,
                403,
                "Forbidden",
                "application/json",
                br#"{"error":{"code":"FORBIDDEN_PERMISSION","message":"Permiso revocado"}}"#,
            );
            return;
        }
        if path != "/v1/workspaces/current" && m == 2 {
            sync_calls_when_revoked_srv.fetch_add(1, Ordering::SeqCst);
        }

        match (req.method.as_str(), path) {
            ("GET", "/v1/workspaces/current") => {
                let perms = match m {
                    2 => WorkspacePermissions::none(),
                    3 => WorkspacePermissions {
                        inventory_read: PermissionGrant::Granted,
                        inventory_use: PermissionGrant::None,
                        inventory_manage: PermissionGrant::None,
                        analytics_read: PermissionGrant::None,
                    },
                    _ => WorkspacePermissions::owner_all(),
                };
                let ws = sample_workspace_dto(ws_id, perms);
                write_response(
                    &mut stream,
                    200,
                    "OK",
                    "application/json",
                    serde_json::to_string(&ws).unwrap().as_bytes(),
                );
            }
            ("GET", "/v1/sync/changes") => {
                if m == 3 {
                    let resp = SyncChangesResponse {
                        cursor: 25,
                        next_cursor: 25,
                        has_more: false,
                        requires_snapshot: false,
                        changes: vec![],
                    };
                    write_response(
                        &mut stream,
                        200,
                        "OK",
                        "application/json",
                        serde_json::to_string(&resp).unwrap().as_bytes(),
                    );
                } else {
                    write_response(
                        &mut stream,
                        410,
                        "Gone",
                        "application/json",
                        br#"{"error":{"code":"VALIDATION_ERROR","message":"Cursor purged"}}"#,
                    );
                }
            }
            ("GET", "/v1/sync/snapshot") => {
                let snap = SyncSnapshotResponse {
                    cursor: 25,
                    generated_at: "2026-12-18T03:05:00Z".to_string(),
                    workspace: sample_workspace_dto(ws_id, WorkspacePermissions::owner_all()),
                    locations: vec![sample_location_dto(ws_id, loc_id)],
                    suppliers: vec![],
                    categories: Vec::new(),
                    items: vec![sample_item_dto(ws_id, item_id, loc_id, 2)],
                    item_uoms: vec![],
                    stock_balances: vec![StockBalanceDto {
                        workspace_id: ws_id,
                        item_id,
                        location_id: loc_id,
                        qty_on_hand: 10,
                        updated_at: "2026-12-18T03:05:00Z".to_string(),
                    }],
                    batches: vec![],
                    rfid_tags: vec![],
                    movements: vec![],
                    restock_orders: vec![],
                    restock_order_items: vec![],
                    cycle_counts: vec![],
                    incidents: vec![],
                };
                write_response(
                    &mut stream,
                    200,
                    "OK",
                    "application/json",
                    serde_json::to_string(&snap).unwrap().as_bytes(),
                );
            }
            ("POST", "/v1/media/presign-upload") => {
                let body: serde_json::Value = serde_json::from_slice(&req.body).unwrap();
                let id: Uuid = serde_json::from_value(body["mediaId"].clone()).unwrap();
                let resp = PresignUploadResponse {
                    media_id: id,
                    upload_url: format!("{garage_url}/b/{id}.webp"),
                    expires_at: "2026-12-18T04:00:00Z".to_string(),
                    required_headers: BTreeMap::new(),
                };
                write_response(
                    &mut stream,
                    201,
                    "Created",
                    "application/json",
                    serde_json::to_string(&resp).unwrap().as_bytes(),
                );
            }
            ("POST", p) if p.ends_with("/confirm") => {
                let id_seg = p.strip_prefix("/v1/media/").unwrap().strip_suffix("/confirm").unwrap();
                let resp = ConfirmMediaResponse {
                    media_id: Uuid::parse_str(id_seg).unwrap(),
                    status: "ready".to_string(),
                    confirmed_at: Some("2026-12-18T03:06:00Z".to_string()),
                };
                write_response(
                    &mut stream,
                    200,
                    "OK",
                    "application/json",
                    serde_json::to_string(&resp).unwrap().as_bytes(),
                );
            }
            ("POST", "/v1/sync/operations") => {
                if m == 3 {
                    write_response(
                        &mut stream,
                        403,
                        "Forbidden",
                        "application/json",
                        br#"{"error":{"code":"FORBIDDEN_PERMISSION","message":"Requires inventory_use"}}"#,
                    );
                } else {
                    write_response(
                        &mut stream,
                        503,
                        "Unavailable",
                        "application/json",
                        br#"{"error":{"code":"VALIDATION_ERROR","message":"temporarily unavailable"}}"#,
                    );
                }
            }
            _ => write_response(&mut stream, 404, "Not Found", "application/json", b"{}"),
        }
    });

    // Reopen disk DB in a fresh engine instance.
    let reopened = Storage::open(&db_path).unwrap();
    let db_mutex = Mutex::new(reopened);
    let engine = build_engine(&api.base_url, &cache_dir, ws_id, dev_id);

    let r0 = engine.sync_once(&db_mutex, Some(ws_id), None).unwrap();
    assert_eq!(r0.recovered_outbox, 1);
    assert_eq!(r0.recovered_media, 1);
    assert!(r0.snapshot_applied);
    assert_eq!(r0.cursor_after, 25);
    assert_eq!(r0.media_report.confirmed, 1);
    assert_eq!(r0.operations_deferred, 1);
    assert!(!r0.paused_permission_revoked);

    {
        let db = db_mutex.lock().unwrap();
        let entry = db.get_outbox_entry(crashed_op_id).unwrap().unwrap();
        assert_eq!(entry.status, OutboxStatus::Pending);
        assert_eq!(entry.attempts, 1);
        assert!(db.has_local_intent(crashed_op_id).unwrap());
        assert_eq!(
            db.get_media_entry(crashed_media_id).unwrap().unwrap().upload_status,
            MediaUploadStatus::Confirmed
        );
    }

    // `403 FORBIDDEN_PERMISSION` on `/v1/sync/operations` while member still retains
    // `inventory_read = granted` preserves read-only dashboard access without wiping `inventory_read`.
    mode.store(3, Ordering::SeqCst);
    let r_read_only = engine.sync_once(&db_mutex, Some(ws_id), None).unwrap();
    assert!(!r_read_only.paused_permission_revoked);
    {
        let db = db_mutex.lock().unwrap();
        let dash = db
            .query_dashboard(&DashboardQuery {
                workspace_id: ws_id,
                local_civil_date: NaiveDate::from_ymd_opt(2026, 12, 18).unwrap(),
                location_id: None,
                item_kind: None,
                search: None,
            })
            .unwrap();
        assert_eq!(dash.items.len(), 1);
    }

    // `403 FORBIDDEN_PERMISSION` pauses cleanly without erroring out and persists revoked context.
    mode.store(1, Ordering::SeqCst);
    let r_403 = engine.sync_once(&db_mutex, Some(ws_id), None).unwrap();
    assert!(r_403.paused_permission_revoked);
    {
        let db = db_mutex.lock().unwrap();
        let err = db
            .query_dashboard(&DashboardQuery {
                workspace_id: ws_id,
                local_civil_date: NaiveDate::from_ymd_opt(2026, 12, 18).unwrap(),
                location_id: None,
                item_kind: None,
                search: None,
            })
            .unwrap_err();
        assert!(matches!(
            err,
            StorageError::ForbiddenPermission {
                permission: "inventory_read"
            }
        ));
    }

    // Revoked `inventory_read = none` on `/v1/workspaces/current` skips `/v1/sync/*` cleanly.
    mode.store(2, Ordering::SeqCst);
    let r_none = engine.sync_once(&db_mutex, Some(ws_id), None).unwrap();
    assert!(r_none.paused_permission_revoked);
    assert_eq!(sync_calls_when_revoked.load(Ordering::SeqCst), 0);
}

#[test]
fn reconcile_handles_insufficient_stock_version_conflict_forbidden_dependents_and_failed_media() {
    let ws_id = Uuid::now_v7();
    let dev_id = Uuid::now_v7();
    let loc_id = Uuid::now_v7();
    let item_id = Uuid::now_v7();
    let temp = TempDir::new("reconcile-media");
    let cache_dir = TempDir::new("reconcile-cache");

    let media_bytes = b"RETRY-MEDIA-PAYLOAD";
    let media_sha = hex::encode(Sha256::digest(media_bytes));
    let media_path = temp.path.join("broken_then_fixed.webp");
    fs::write(&media_path, media_bytes).unwrap();

    #[derive(Clone)]
    struct ServerState {
        qty: u32,
        item_version: i64,
        cursor: i64,
        can_manage: bool,
        garage_ok: bool,
        changes: Vec<SyncChangeLogDto>,
        resolved_requests: Vec<ResolveEscalatedConflictRequest>,
        seen_op_ids: HashMap<Uuid, SyncOperationStatus>,
    }

    let state = Arc::new(Mutex::new(ServerState {
        qty: 1,
        item_version: 2,
        cursor: 30,
        can_manage: true,
        garage_ok: false,
        changes: Vec::new(),
        resolved_requests: Vec::new(),
        seen_op_ids: HashMap::new(),
    }));
    let state_garage = Arc::clone(&state);
    let garage = MockServer::spawn(move |_req, mut stream| {
        if state_garage.lock().unwrap().garage_ok {
            write_response(&mut stream, 200, "OK", "text/plain", b"");
        } else {
            write_response(&mut stream, 400, "Bad Request", "text/plain", b"expired presign");
        }
    });
    let garage_url = garage.base_url.clone();
    let state_api = Arc::clone(&state);

    let api = MockServer::spawn(move |req, mut stream| {
        let (path, query) = req
            .target
            .split_once('?')
            .map_or((req.target.as_str(), ""), |(p, q)| (p, q));

        match (req.method.as_str(), path) {
            ("GET", "/v1/auth/me") => {
                assert!(req.header("x-workspace-id").is_none());
                let profile = sample_user_profile(vec![sample_workspace_summary(
                    ws_id,
                    "Almacen E2E",
                    "active",
                )]);
                write_response(
                    &mut stream,
                    200,
                    "OK",
                    "application/json",
                    serde_json::to_string(&profile).unwrap().as_bytes(),
                );
            }
            ("GET", "/v1/workspaces/current") => {
                let st = state_api.lock().unwrap();
                let perms = WorkspacePermissions {
                    inventory_read: PermissionGrant::Granted,
                    inventory_use: PermissionGrant::Granted,
                    inventory_manage: if st.can_manage {
                        PermissionGrant::Granted
                    } else {
                        PermissionGrant::None
                    },
                    analytics_read: PermissionGrant::Granted,
                };
                let ws = sample_workspace_dto(ws_id, perms);
                write_response(
                    &mut stream,
                    200,
                    "OK",
                    "application/json",
                    serde_json::to_string(&ws).unwrap().as_bytes(),
                );
            }
            ("GET", "/v1/sync/snapshot") => {
                let st = state_api.lock().unwrap();
                let snap = SyncSnapshotResponse {
                    cursor: st.cursor,
                    generated_at: "2026-12-18T03:00:00Z".to_string(),
                    workspace: sample_workspace_dto(ws_id, WorkspacePermissions::owner_all()),
                    locations: vec![sample_location_dto(ws_id, loc_id)],
                    suppliers: vec![],
                    categories: Vec::new(),
                    items: vec![sample_item_dto(ws_id, item_id, loc_id, st.item_version)],
                    item_uoms: vec![],
                    stock_balances: vec![StockBalanceDto {
                        workspace_id: ws_id,
                        item_id,
                        location_id: loc_id,
                        qty_on_hand: st.qty,
                        updated_at: "2026-12-18T03:00:00Z".to_string(),
                    }],
                    batches: vec![],
                    rfid_tags: vec![],
                    movements: vec![],
                    restock_orders: vec![],
                    restock_order_items: vec![],
                    cycle_counts: vec![],
                    incidents: vec![],
                };
                write_response(
                    &mut stream,
                    200,
                    "OK",
                    "application/json",
                    serde_json::to_string(&snap).unwrap().as_bytes(),
                );
            }
            ("GET", "/v1/sync/changes") => {
                let cursor_param: i64 = query
                    .split('&')
                    .find_map(|p| p.strip_prefix("cursor="))
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0);
                let st = state_api.lock().unwrap();
                let changes: Vec<SyncChangeLogDto> = st
                    .changes
                    .iter()
                    .filter(|c| c.seq > cursor_param)
                    .cloned()
                    .collect();
                let resp = SyncChangesResponse {
                    cursor: cursor_param,
                    next_cursor: st.cursor,
                    has_more: false,
                    requires_snapshot: false,
                    changes,
                };
                write_response(
                    &mut stream,
                    200,
                    "OK",
                    "application/json",
                    serde_json::to_string(&resp).unwrap().as_bytes(),
                );
            }
            ("POST", "/v1/media/presign-upload") => {
                let body: serde_json::Value = serde_json::from_slice(&req.body).unwrap();
                let id: Uuid = serde_json::from_value(body["mediaId"].clone()).unwrap();
                let resp = PresignUploadResponse {
                    media_id: id,
                    upload_url: format!("{garage_url}/b/{id}.webp"),
                    expires_at: "2026-12-18T04:00:00Z".to_string(),
                    required_headers: BTreeMap::new(),
                };
                write_response(
                    &mut stream,
                    201,
                    "Created",
                    "application/json",
                    serde_json::to_string(&resp).unwrap().as_bytes(),
                );
            }
            ("POST", p) if p.ends_with("/confirm") => {
                let id_seg = p.strip_prefix("/v1/media/").unwrap().strip_suffix("/confirm").unwrap();
                let resp = ConfirmMediaResponse {
                    media_id: Uuid::parse_str(id_seg).unwrap(),
                    status: "ready".to_string(),
                    confirmed_at: Some("2026-12-18T03:09:00Z".to_string()),
                };
                write_response(
                    &mut stream,
                    200,
                    "OK",
                    "application/json",
                    serde_json::to_string(&resp).unwrap().as_bytes(),
                );
            }
            ("POST", "/v1/sync/operations") => {
                let payload: SyncOperationsRequest = serde_json::from_slice(&req.body).unwrap();
                let mut st = state_api.lock().unwrap();
                let mut receipts = Vec::new();
                for op in payload.operations {
                    // Enforce server receipt cache invariant: re-submitting an earlier conflicted ID
                    // returns the cached Conflict rather than applying.
                    if let Some(prev) = st.seen_op_ids.get(&op.operation_id).copied() {
                        assert_ne!(prev, SyncOperationStatus::Conflict, "retry reused conflict operationId");
                    }
                    match op.action.as_str() {
                        "RecordMovement" => {
                            let delta = i32::try_from(op.payload["qtyDelta"].as_i64().unwrap()).unwrap();
                            let resulting = i64::from(st.qty) + i64::from(delta);
                            if resulting < 0 {
                                st.seen_op_ids.insert(op.operation_id, SyncOperationStatus::Conflict);
                                receipts.push(
                                    SyncOperationReceipt::new(
                                        op.operation_id,
                                        SyncOperationStatus::Conflict,
                                        None,
                                        Some(ApiErrorCode::InsufficientStock),
                                        Some("Saldo insuficiente en servidor".to_string()),
                                        None,
                                    )
                                    .unwrap(),
                                );
                            } else {
                                st.qty = u32::try_from(resulting).unwrap();
                                st.cursor += 1;
                                let seq = st.cursor;
                                let qty_now = st.qty;
                                st.changes.push(SyncChangeLogDto {
                                    seq,
                                    audience: SyncAudienceDto::Inventory,
                                    entity_type: "stock_balance".to_string(),
                                    entity_id: item_id,
                                    change_kind: SyncChangeKindDto::Upsert,
                                    payload: serde_json::to_value(StockBalanceDto {
                                        workspace_id: ws_id,
                                        item_id,
                                        location_id: loc_id,
                                        qty_on_hand: qty_now,
                                        updated_at: "2026-12-18T03:07:00Z".to_string(),
                                    })
                                    .unwrap(),
                                    occurred_at: "2026-12-18T03:07:00Z".to_string(),
                                });
                                st.seen_op_ids.insert(op.operation_id, SyncOperationStatus::Applied);
                                receipts.push(
                                    SyncOperationReceipt::new(
                                        op.operation_id,
                                        SyncOperationStatus::Applied,
                                        Some(seq),
                                        None,
                                        None,
                                        None,
                                    )
                                    .unwrap(),
                                );
                            }
                        }
                        "UpdateItem" => {
                            let expected_ver = op.payload["expectedVersion"].as_i64().unwrap();
                            if expected_ver != st.item_version {
                                st.seen_op_ids.insert(op.operation_id, SyncOperationStatus::Conflict);
                                receipts.push(
                                    SyncOperationReceipt::new(
                                        op.operation_id,
                                        SyncOperationStatus::Conflict,
                                        None,
                                        Some(ApiErrorCode::VersionConflict),
                                        Some("Version obsoleta".to_string()),
                                        None,
                                    )
                                    .unwrap(),
                                );
                            } else {
                                st.item_version += 1;
                                st.cursor += 1;
                                let seq = st.cursor;
                                let ver_now = st.item_version;
                                st.changes.push(SyncChangeLogDto {
                                    seq,
                                    audience: SyncAudienceDto::Inventory,
                                    entity_type: "item".to_string(),
                                    entity_id: item_id,
                                    change_kind: SyncChangeKindDto::Upsert,
                                    payload: serde_json::to_value(sample_item_dto(
                                        ws_id, item_id, loc_id, ver_now,
                                    ))
                                    .unwrap(),
                                    occurred_at: "2026-12-18T03:08:00Z".to_string(),
                                });
                                st.seen_op_ids.insert(op.operation_id, SyncOperationStatus::Applied);
                                receipts.push(
                                    SyncOperationReceipt::new(
                                        op.operation_id,
                                        SyncOperationStatus::Applied,
                                        Some(seq),
                                        None,
                                        None,
                                        None,
                                    )
                                    .unwrap(),
                                );
                            }
                        }
                        _ => {
                            st.cursor += 1;
                            let seq = st.cursor;
                            st.seen_op_ids.insert(op.operation_id, SyncOperationStatus::Applied);
                            receipts.push(
                                SyncOperationReceipt::new(
                                    op.operation_id,
                                    SyncOperationStatus::Applied,
                                    Some(seq),
                                    None,
                                    None,
                                    None,
                                )
                                .unwrap(),
                            );
                        }
                    }
                }
                let resp = SyncOperationsResponse { results: receipts };
                write_response(
                    &mut stream,
                    200,
                    "OK",
                    "application/json",
                    serde_json::to_string(&resp).unwrap().as_bytes(),
                );
            }
            ("POST", p) if p.starts_with("/v1/sync/conflicts/") && p.ends_with("/resolve") => {
                let path_op_id = p
                    .strip_prefix("/v1/sync/conflicts/")
                    .and_then(|s| s.strip_suffix("/resolve"))
                    .and_then(|id| Uuid::parse_str(id).ok())
                    .unwrap();
                let body_val: serde_json::Value = serde_json::from_slice(&req.body).unwrap();
                assert!(
                    body_val.get("operationId").is_none(),
                    "ResolveSyncConflictRequest must not serialize operationId in JSON body"
                );
                let mut parsed: ResolveEscalatedConflictRequest =
                    serde_json::from_slice(&req.body).unwrap();
                parsed.operation_id = path_op_id;
                assert!(req.header("idempotency-key").is_some());
                let mut st = state_api.lock().unwrap();
                if !st.can_manage {
                    write_response(
                        &mut stream,
                        403,
                        "Forbidden",
                        "application/json",
                        br#"{"error":{"code":"FORBIDDEN_PERMISSION","message":"Requires inventory_manage"}}"#,
                    );
                    return;
                }
                if parsed.resolution == ConflictResolutionKind::Retry {
                    assert_ne!(parsed.replacement_operation_id, Some(parsed.operation_id));
                }
                let ack = ResolveEscalatedConflictResponse {
                    operation_id: parsed.operation_id,
                    resolution: parsed.resolution,
                    resolved_at: "2026-12-18T03:07:30Z".to_string(),
                    action: Some("RecordMovement".to_string()),
                    status: Some("conflict".to_string()),
                    resolved_by_user_id: Some(Uuid::now_v7()),
                    pending_review_count: Some(0),
                    note: parsed.note.clone(),
                    replacement_operation_id: parsed.replacement_operation_id,
                };
                st.resolved_requests.push(parsed);
                write_response(
                    &mut stream,
                    200,
                    "OK",
                    "application/json",
                    serde_json::to_string(&ack).unwrap().as_bytes(),
                );
            }
            _ => write_response(&mut stream, 404, "Not Found", "application/json", b"{}"),
        }
    });

    let db_mutex = Mutex::new(Storage::open_in_memory().unwrap());
    let engine = build_engine(&api.base_url, &cache_dir, ws_id, dev_id);
    let reconciler = ConflictReconciler::new(&engine);

    // Bootstrap snapshot (`qty = 1, version = 2, cursor = 30`).
    engine.sync_once(&db_mutex, Some(ws_id), None).unwrap();

    // Enqueue: (a) offline `-3` after raising local accepted view briefly or direct outbox?
    // Test realistic race: locally client has `qty=1` when enqueuing `UpdateItem(expectedVersion=1)`
    // AND `-1` + child? Even better: test both `INSUFFICIENT_STOCK` (server drops stock 5->1 remotely)
    // and `VERSION_CONFLICT` (`expectedVersion = 1` vs server `2`) + child `depends_on` + failed media!
    // First push remote +4 restock so client sees qty=5 before conflict race:
    {
        let mut st = state.lock().unwrap();
        st.qty = 5;
        st.cursor += 1;
        let seq = st.cursor;
        st.changes.push(SyncChangeLogDto {
            seq,
            audience: SyncAudienceDto::Inventory,
            entity_type: "stock_balance".to_string(),
            entity_id: item_id,
            change_kind: SyncChangeKindDto::Upsert,
            payload: serde_json::to_value(StockBalanceDto {
                workspace_id: ws_id,
                item_id,
                location_id: loc_id,
                qty_on_hand: 5,
                updated_at: "2026-12-18T03:01:00Z".to_string(),
            })
            .unwrap(),
            occurred_at: "2026-12-18T03:01:00Z".to_string(),
        });
    }
    engine.sync_once(&db_mutex, Some(ws_id), None).unwrap();
    // Now another client depletes server qty back to 1 before this client syncs.
    state.lock().unwrap().qty = 1;

    let (mv_op_id, update_op_id, parent_op_id, child_op_id, failed_media_id, incident_after_media_op_id) = {
        let mut db = db_mutex.lock().unwrap();
        let mv = db
            .enqueue_stock_movement(EnqueueMovementInput {
                workspace_id: ws_id,
                item_id,
                location_id: loc_id,
                movement_kind: MovementKind::UsageOut,
                capture_method: CaptureMethod::Qr,
                qty_delta: -3,
                batch_id: None,
                reason: None,
                depends_on: vec![],
            })
            .unwrap();
        let upd = db
            .enqueue_outbox_operation(EnqueueOutboxInput {
                action: "UpdateItem".to_string(),
                entity_type: "item".to_string(),
                entity_id: item_id.to_string(),
                payload_json: serde_json::json!({
                    "itemId": item_id,
                    "expectedVersion": 1
                })
                .to_string(),
                depends_on: vec![],
                intent: None,
            })
            .unwrap();
        let parent = db
            .enqueue_stock_movement(EnqueueMovementInput {
                workspace_id: ws_id,
                item_id,
                location_id: loc_id,
                movement_kind: MovementKind::UsageOut,
                capture_method: CaptureMethod::Manual,
                qty_delta: -2,
                batch_id: None,
                reason: None,
                depends_on: vec![],
            })
            .unwrap();
        let child = db
            .enqueue_outbox_operation(EnqueueOutboxInput {
                action: "CreateIncident".to_string(),
                entity_type: "incident".to_string(),
                entity_id: Uuid::now_v7().to_string(),
                payload_json: "{}".to_string(),
                depends_on: vec![parent.operation_id],
                intent: None,
            })
            .unwrap();
        let media = db
            .enqueue_offline_media(OfflineMediaInput {
                media_id: None,
                purpose: MediaPurpose::IncidentPhoto,
                local_path: media_path.to_string_lossy().into_owned(),
                mime_type: "image/webp".to_string(),
                byte_size: i64::try_from(media_bytes.len()).unwrap(),
                sha256: media_sha,
            })
            .unwrap();
        let inc_media = db
            .enqueue_outbox_operation(EnqueueOutboxInput {
                action: "CreateIncident".to_string(),
                entity_type: "incident".to_string(),
                entity_id: Uuid::now_v7().to_string(),
                payload_json: serde_json::json!({ "photoMediaId": media.media_id }).to_string(),
                depends_on: vec![media.media_id],
                intent: None,
            })
            .unwrap();
        (
            mv.operation_id,
            upd.operation_id,
            parent.operation_id,
            child.operation_id,
            media.media_id,
            inc_media.operation_id,
        )
    };

    let conflict_cycle = engine.sync_once(&db_mutex, Some(ws_id), None).unwrap();
    assert_eq!(conflict_cycle.operations_conflicted, 3);
    assert_eq!(conflict_cycle.media_report.failed, 1);

    {
        let db = db_mutex.lock().unwrap();
        let review = db.list_pending_review().unwrap();
        assert_eq!(review.len(), 3);
        assert_eq!(db.list_failed_media().unwrap().len(), 1);
        assert!(db.list_dependent_outbox_ids(parent_op_id).unwrap().contains(&child_op_id));
        // `incident_after_media_op_id` stays pending blocked by failed media.
        assert_eq!(
            db.get_outbox_entry(incident_after_media_op_id).unwrap().unwrap().status,
            OutboxStatus::Pending
        );
    }

    // 1. Retrying `INSUFFICIENT_STOCK` before remote restock sees server qty=1 and blocks locally before calling `/resolve`!
    {
        let mut st = state.lock().unwrap();
        st.cursor += 1;
        let seq = st.cursor;
        st.changes.push(SyncChangeLogDto {
            seq,
            audience: SyncAudienceDto::Inventory,
            entity_type: "stock_balance".to_string(),
            entity_id: item_id,
            change_kind: SyncChangeKindDto::Upsert,
            payload: serde_json::to_value(StockBalanceDto {
                workspace_id: ws_id,
                item_id,
                location_id: loc_id,
                qty_on_hand: 1,
                updated_at: "2026-12-18T03:04:00Z".to_string(),
            })
            .unwrap(),
            occurred_at: "2026-12-18T03:04:00Z".to_string(),
        });
    }
    let still_insufficient = reconciler
        .retry_conflict(
            &db_mutex,
            ws_id,
            mv_op_id,
            ConflictRetryOptions::default(),
            None,
        )
        .unwrap_err();
    assert!(matches!(
        still_insufficient,
        SyncError::Storage(ref e) if matches!(**e, StorageError::InsufficientStock { .. })
    ));
    assert!(state.lock().unwrap().resolved_requests.is_empty());

    // 2. Without `inventory_manage` permission (`FORBIDDEN_PERMISSION`), retry & discard fail before mutating!
    state.lock().unwrap().can_manage = false;
    assert!(matches!(
        reconciler.discard_conflict(
            &db_mutex,
            ws_id,
            parent_op_id,
            ConflictDiscardOptions::default(),
            None,
        ),
        Err(SyncError::ForbiddenPermission { .. })
    ));
    state.lock().unwrap().can_manage = true;

    // 3. Discarding `parent_op_id` with `BlockIfDependentsExist` fails BEFORE calling `/resolve`;
    //    `CascadeAtomic` calls `/resolve` and removes parent + child cleanly while keeping `*_view` intact!
    assert!(matches!(
        reconciler.discard_conflict(
            &db_mutex,
            ws_id,
            parent_op_id,
            ConflictDiscardOptions {
                note: None,
                dependents_policy: DiscardDependentsPolicy::BlockIfDependentsExist,
            },
            None,
        ),
        Err(SyncError::Storage(ref e)) if matches!(**e, StorageError::InvalidInput { .. })
    ));
    assert!(state.lock().unwrap().resolved_requests.is_empty());

    let discard_res = reconciler
        .discard_conflict(
            &db_mutex,
            ws_id,
            parent_op_id,
            ConflictDiscardOptions {
                note: Some("Descartado tras verificar muelle".to_string()),
                dependents_policy: DiscardDependentsPolicy::CascadeAtomic,
            },
            None,
        )
        .unwrap();
    assert_eq!(discard_res.operation_id, parent_op_id);
    assert_eq!(discard_res.cascaded_operation_ids, vec![child_op_id]);

    // 4. Server restocks to 5 -> retry `INSUFFICIENT_STOCK` emits NEW UUIDv7 and applies!
    {
        let mut st = state.lock().unwrap();
        st.qty = 5;
        st.cursor += 1;
        let seq = st.cursor;
        st.changes.push(SyncChangeLogDto {
            seq,
            audience: SyncAudienceDto::Inventory,
            entity_type: "stock_balance".to_string(),
            entity_id: item_id,
            change_kind: SyncChangeKindDto::Upsert,
            payload: serde_json::to_value(StockBalanceDto {
                workspace_id: ws_id,
                item_id,
                location_id: loc_id,
                qty_on_hand: 5,
                updated_at: "2026-12-18T03:06:00Z".to_string(),
            })
            .unwrap(),
            occurred_at: "2026-12-18T03:06:00Z".to_string(),
        });
    }
    let retry_mv = reconciler
        .retry_conflict(
            &db_mutex,
            ws_id,
            mv_op_id,
            ConflictRetryOptions {
                note: Some("Reintentado tras reposicion".to_string()),
                updated_payload_json: None,
                push_immediately: true,
            },
            None,
        )
        .unwrap();
    assert_ne!(retry_mv.new_operation_id, mv_op_id);
    assert_eq!(retry_mv.new_operation_id.get_version_num(), 7);
    assert_eq!(retry_mv.sync_report.unwrap().operations_applied, 1);

    // 5. Retry `VERSION_CONFLICT` with fresh `expectedVersion = 2` -> succeeds!
    let retry_upd = reconciler
        .retry_conflict(
            &db_mutex,
            ws_id,
            update_op_id,
            ConflictRetryOptions {
                note: None,
                updated_payload_json: Some(
                    serde_json::json!({
                        "itemId": item_id,
                        "expectedVersion": 2
                    })
                    .to_string(),
                ),
                push_immediately: true,
            },
            None,
        )
        .unwrap();
    assert_ne!(retry_upd.new_operation_id, update_op_id);
    assert_eq!(retry_upd.sync_report.unwrap().operations_applied, 1);

    // 6. Requeue failed media once Garage presigned upload works -> confirms media & unblocks CreateIncident!
    state.lock().unwrap().garage_ok = true;
    let media_retry_report = reconciler
        .retry_failed_media(&db_mutex, ws_id, failed_media_id, true, None)
        .unwrap()
        .unwrap();
    assert_eq!(media_retry_report.media_report.confirmed, 1);
    assert_eq!(media_retry_report.operations_applied, 1);

    let db = db_mutex.lock().unwrap();
    assert!(db.list_pending_review().unwrap().is_empty());
    assert!(db.list_failed_media().unwrap().is_empty());
    assert!(db.list_outbox_pending().unwrap().is_empty());
    assert_eq!(db.folded_balance_at(ws_id, item_id, loc_id).unwrap().folded_qty, 2);
    assert_eq!(
        db.get_media_entry(failed_media_id)
            .unwrap()
            .unwrap()
            .upload_status,
        MediaUploadStatus::Confirmed
    );
}

#[test]
fn sync_engine_guards_stalled_changes_cursor_and_does_not_skip_deltas() {
    let ws_id = Uuid::now_v7();
    let dev_id = Uuid::now_v7();
    let loc_id = Uuid::now_v7();
    let item_id = Uuid::now_v7();
    let cache_dir = TempDir::new("stalled-cache");

    let changes_calls = Arc::new(AtomicUsize::new(0));
    let changes_calls_srv = Arc::clone(&changes_calls);

    let api = MockServer::spawn(move |req, mut stream| {
        let path = req.target.split('?').next().unwrap();
        match (req.method.as_str(), path) {
            ("GET", "/v1/auth/me") => {
                assert!(req.header("x-workspace-id").is_none());
                let profile = sample_user_profile(vec![sample_workspace_summary(
                    ws_id,
                    "Almacen E2E",
                    "active",
                )]);
                write_response(
                    &mut stream,
                    200,
                    "OK",
                    "application/json",
                    serde_json::to_string(&profile).unwrap().as_bytes(),
                );
            }
            ("GET", "/v1/workspaces/current") => {
                let ws = sample_workspace_dto(ws_id, WorkspacePermissions::owner_all());
                write_response(
                    &mut stream,
                    200,
                    "OK",
                    "application/json",
                    serde_json::to_string(&ws).unwrap().as_bytes(),
                );
            }
            ("GET", "/v1/sync/snapshot") => {
                let snap = SyncSnapshotResponse {
                    cursor: 10,
                    generated_at: "2026-12-18T03:00:00Z".to_string(),
                    workspace: sample_workspace_dto(ws_id, WorkspacePermissions::owner_all()),
                    locations: vec![sample_location_dto(ws_id, loc_id)],
                    suppliers: vec![],
                    categories: Vec::new(),
                    items: vec![sample_item_dto(ws_id, item_id, loc_id, 1)],
                    item_uoms: vec![],
                    stock_balances: vec![StockBalanceDto {
                        workspace_id: ws_id,
                        item_id,
                        location_id: loc_id,
                        qty_on_hand: 5,
                        updated_at: "2026-12-18T03:00:00Z".to_string(),
                    }],
                    batches: vec![],
                    rfid_tags: vec![],
                    movements: vec![],
                    restock_orders: vec![],
                    restock_order_items: vec![],
                    cycle_counts: vec![],
                    incidents: vec![],
                };
                write_response(
                    &mut stream,
                    200,
                    "OK",
                    "application/json",
                    serde_json::to_string(&snap).unwrap().as_bytes(),
                );
            }
            ("POST", "/v1/sync/operations") => {
                let payload: SyncOperationsRequest = serde_json::from_slice(&req.body).unwrap();
                let receipts = payload
                    .operations
                    .into_iter()
                    .map(|op| {
                        SyncOperationReceipt::new(
                            op.operation_id,
                            SyncOperationStatus::Applied,
                            Some(15),
                            None,
                            None,
                            None,
                        )
                        .unwrap()
                    })
                    .collect();
                let resp = SyncOperationsResponse { results: receipts };
                write_response(
                    &mut stream,
                    200,
                    "OK",
                    "application/json",
                    serde_json::to_string(&resp).unwrap().as_bytes(),
                );
            }
            ("GET", "/v1/sync/changes") => {
                changes_calls_srv.fetch_add(1, Ordering::SeqCst);
                // Pathological server: returns hasMore=true with stalled nextCursor=10 (< receipt cursor=15).
                let resp = SyncChangesResponse {
                    cursor: 10,
                    next_cursor: 10,
                    has_more: true,
                    requires_snapshot: false,
                    changes: vec![SyncChangeLogDto {
                        seq: 10,
                        audience: SyncAudienceDto::Inventory,
                        entity_type: "stock_balance".to_string(),
                        entity_id: item_id,
                        change_kind: SyncChangeKindDto::Upsert,
                        payload: serde_json::to_value(StockBalanceDto {
                            workspace_id: ws_id,
                            item_id,
                            location_id: loc_id,
                            qty_on_hand: 5,
                            updated_at: "2026-12-18T03:00:00Z".to_string(),
                        })
                        .unwrap(),
                        occurred_at: "2026-12-18T03:00:00Z".to_string(),
                    }],
                };
                write_response(
                    &mut stream,
                    200,
                    "OK",
                    "application/json",
                    serde_json::to_string(&resp).unwrap().as_bytes(),
                );
            }
            _ => write_response(&mut stream, 404, "Not Found", "application/json", b"{}"),
        }
    });

    let db_mutex = Mutex::new(Storage::open_in_memory().unwrap());
    let engine = build_engine(&api.base_url, &cache_dir, ws_id, dev_id);
    assert!(engine.sync_once(&db_mutex, None, None).unwrap().snapshot_applied);

    let op_id = {
        let mut db = db_mutex.lock().unwrap();
        db.enqueue_stock_movement(EnqueueMovementInput {
            workspace_id: ws_id,
            item_id,
            location_id: loc_id,
            movement_kind: MovementKind::UsageOut,
            capture_method: CaptureMethod::Qr,
            qty_delta: -1,
            batch_id: None,
            reason: None,
            depends_on: vec![],
        })
        .unwrap()
        .operation_id
    };

    let report = engine.sync_once(&db_mutex, Some(ws_id), None).unwrap();
    // Stalled `changes` stops immediately per phase (1 pull before push + 1 pull after push = 2 calls, not 128),
    // defers `op_id`, and refuses to jump `last_cursor` to `15`.
    assert_eq!(changes_calls.load(Ordering::SeqCst), 2);
    assert_eq!(report.operations_applied, 0);
    assert_eq!(report.operations_deferred, 1);
    assert_eq!(report.cursor_after, 10);

    let db = db_mutex.lock().unwrap();
    assert_eq!(db.sync_state(ws_id).unwrap().unwrap().last_cursor, 10);
    assert_eq!(
        db.get_outbox_entry(op_id).unwrap().unwrap().status,
        OutboxStatus::Pending
    );
}

#[test]
fn sync_engine_bootstrap_discovers_multi_workspace_preferred_archived_and_mismatch() {
    let ws_1 = Uuid::now_v7();
    let ws_2 = Uuid::now_v7();
    let dev_id = Uuid::now_v7();
    let cache_dir = TempDir::new("ws-bootstrap-cache");
    let only_archived = Arc::new(AtomicBool::new(false));
    let only_archived_srv = Arc::clone(&only_archived);
    let current_calls = Arc::new(AtomicUsize::new(0));
    let current_calls_srv = Arc::clone(&current_calls);

    let api = MockServer::spawn(move |req, mut stream| {
        let path = req.target.split('?').next().unwrap();
        match (req.method.as_str(), path) {
            ("GET", "/v1/auth/me") => {
                assert!(req.header("x-workspace-id").is_none());
                let workspaces = if only_archived_srv.load(Ordering::SeqCst) {
                    vec![sample_workspace_summary(ws_1, "Archivado", "archived")]
                } else {
                    vec![
                        sample_workspace_summary(ws_1, "Almacen Norte", "active"),
                        sample_workspace_summary(ws_2, "Almacen Sur", "active"),
                    ]
                };
                let profile = sample_user_profile(workspaces);
                write_response(
                    &mut stream,
                    200,
                    "OK",
                    "application/json",
                    serde_json::to_string(&profile).unwrap().as_bytes(),
                );
            }
            ("GET", "/v1/workspaces/current") => {
                current_calls_srv.fetch_add(1, Ordering::SeqCst);
                assert_eq!(req.header("x-workspace-id"), Some(ws_2.to_string().as_str()));
                let mut ws = sample_workspace_dto(ws_2, WorkspacePermissions::owner_all());
                ws.name = "Almacen Sur".to_string();
                write_response(
                    &mut stream,
                    200,
                    "OK",
                    "application/json",
                    serde_json::to_string(&ws).unwrap().as_bytes(),
                );
            }
            ("GET", "/v1/sync/snapshot") => {
                assert_eq!(req.header("x-workspace-id"), Some(ws_2.to_string().as_str()));
                let mut ws = sample_workspace_dto(ws_2, WorkspacePermissions::owner_all());
                ws.name = "Almacen Sur".to_string();
                let snap = SyncSnapshotResponse {
                    cursor: 1,
                    generated_at: "2026-12-18T03:00:00Z".to_string(),
                    workspace: ws,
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
                write_response(
                    &mut stream,
                    200,
                    "OK",
                    "application/json",
                    serde_json::to_string(&snap).unwrap().as_bytes(),
                );
            }
            _ => write_response(&mut stream, 404, "Not Found", "application/json", b"{}"),
        }
    });

    let db_mutex = Mutex::new(Storage::open_in_memory().unwrap());

    // 1. Multiple active workspaces without preference -> WorkspaceSelectionRequired, no DB mutation.
    let engine_no_pref = build_engine(&api.base_url, &cache_dir, ws_2, dev_id);
    let err = engine_no_pref.sync_once(&db_mutex, None, None).unwrap_err();
    match err {
        SyncError::WorkspaceSelectionRequired { workspaces } => {
            assert_eq!(workspaces.len(), 2);
        }
        other => panic!("expected WorkspaceSelectionRequired, got {other:?}"),
    }
    assert_eq!(current_calls.load(Ordering::SeqCst), 0);
    assert_eq!(db_mutex.lock().unwrap().bound_workspace_id().unwrap(), None);

    // 2. Only archived workspaces -> NoActiveWorkspaces.
    only_archived.store(true, Ordering::SeqCst);
    assert!(matches!(
        engine_no_pref.sync_once(&db_mutex, None, None),
        Err(SyncError::NoActiveWorkspaces)
    ));
    only_archived.store(false, Ordering::SeqCst);

    // 3. Preferred workspace selects ws_2, binds DB, and applies snapshot.
    let engine_pref = build_engine_with_config(
        &api.base_url,
        &cache_dir,
        ws_2,
        dev_id,
        SyncEngineConfig {
            preferred_workspace_id: Some(ws_2),
            ..SyncEngineConfig::default()
        },
    );
    let report = engine_pref.sync_once(&db_mutex, None, None).unwrap();
    assert_eq!(report.workspace_id, ws_2);
    assert!(report.snapshot_applied);
    assert_eq!(db_mutex.lock().unwrap().bound_workspace_id().unwrap(), Some(ws_2));

    // 4. Subsequent sync with mismatched explicit workspace rejects cleanly.
    let mismatch = engine_pref.sync_once(&db_mutex, Some(ws_1), None).unwrap_err();
    assert!(matches!(
        mismatch,
        SyncError::Storage(ref err) if matches!(**err, StorageError::WorkspaceMismatch { .. })
    ));
}

#[test]
fn reconcile_phase1_404_resolve_allows_retry_and_discard_with_notice() {
    let ws_id = Uuid::now_v7();
    let dev_id = Uuid::now_v7();
    let loc_id = Uuid::now_v7();
    let item_id = Uuid::now_v7();
    let cache_dir = TempDir::new("phase1-reconcile-cache");

    let qty_srv = Arc::new(AtomicUsize::new(10));
    let qty_srv_api = Arc::clone(&qty_srv);
    let can_manage = Arc::new(AtomicBool::new(true));
    let can_manage_api = Arc::clone(&can_manage);

    let api = MockServer::spawn(move |req, mut stream| {
        let path = req.target.split('?').next().unwrap();
        match (req.method.as_str(), path) {
            ("GET", "/v1/workspaces/current") => {
                let mut perms = WorkspacePermissions::owner_all();
                if !can_manage_api.load(Ordering::SeqCst) {
                    perms.inventory_manage = PermissionGrant::None;
                }
                let ws = sample_workspace_dto(ws_id, perms);
                write_response(
                    &mut stream,
                    200,
                    "OK",
                    "application/json",
                    serde_json::to_string(&ws).unwrap().as_bytes(),
                );
            }
            ("GET", "/v1/sync/snapshot") => {
                let snap = SyncSnapshotResponse {
                    cursor: 10,
                    generated_at: "2026-12-18T03:00:00Z".to_string(),
                    workspace: sample_workspace_dto(ws_id, WorkspacePermissions::owner_all()),
                    locations: vec![sample_location_dto(ws_id, loc_id)],
                    suppliers: vec![],
                    categories: Vec::new(),
                    items: vec![sample_item_dto(ws_id, item_id, loc_id, 1)],
                    item_uoms: vec![],
                    stock_balances: vec![StockBalanceDto {
                        workspace_id: ws_id,
                        item_id,
                        location_id: loc_id,
                        qty_on_hand: u32::try_from(qty_srv_api.load(Ordering::SeqCst)).unwrap(),
                        updated_at: "2026-12-18T03:00:00Z".to_string(),
                    }],
                    batches: vec![],
                    rfid_tags: vec![],
                    movements: vec![],
                    restock_orders: vec![],
                    restock_order_items: vec![],
                    cycle_counts: vec![],
                    incidents: vec![],
                };
                write_response(
                    &mut stream,
                    200,
                    "OK",
                    "application/json",
                    serde_json::to_string(&snap).unwrap().as_bytes(),
                );
            }
            ("GET", "/v1/sync/changes") => {
                let req_cursor: i64 = req
                    .target
                    .split_once("cursor=")
                    .and_then(|(_, rest)| rest.split('&').next())
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(10);
                let q = u32::try_from(qty_srv_api.load(Ordering::SeqCst)).unwrap();
                let resp = if req_cursor < 11 {
                    SyncChangesResponse {
                        cursor: req_cursor,
                        next_cursor: 11,
                        has_more: false,
                        requires_snapshot: false,
                        changes: vec![SyncChangeLogDto {
                            seq: 11,
                            audience: SyncAudienceDto::Inventory,
                            entity_type: "stock_balance".to_string(),
                            entity_id: item_id,
                            change_kind: SyncChangeKindDto::Upsert,
                            payload: serde_json::to_value(StockBalanceDto {
                                workspace_id: ws_id,
                                item_id,
                                location_id: loc_id,
                                qty_on_hand: q,
                                updated_at: "2026-12-18T03:01:00Z".to_string(),
                            })
                            .unwrap(),
                            occurred_at: "2026-12-18T03:01:00Z".to_string(),
                        }],
                    }
                } else if q == 5 && req_cursor < 12 {
                    SyncChangesResponse {
                        cursor: req_cursor,
                        next_cursor: 12,
                        has_more: false,
                        requires_snapshot: false,
                        changes: vec![SyncChangeLogDto {
                            seq: 12,
                            audience: SyncAudienceDto::Inventory,
                            entity_type: "stock_balance".to_string(),
                            entity_id: item_id,
                            change_kind: SyncChangeKindDto::Upsert,
                            payload: serde_json::to_value(StockBalanceDto {
                                workspace_id: ws_id,
                                item_id,
                                location_id: loc_id,
                                qty_on_hand: 5,
                                updated_at: "2026-12-18T03:02:00Z".to_string(),
                            })
                            .unwrap(),
                            occurred_at: "2026-12-18T03:02:00Z".to_string(),
                        }],
                    }
                } else {
                    SyncChangesResponse {
                        cursor: req_cursor,
                        next_cursor: req_cursor,
                        has_more: false,
                        requires_snapshot: false,
                        changes: vec![],
                    }
                };
                write_response(
                    &mut stream,
                    200,
                    "OK",
                    "application/json",
                    serde_json::to_string(&resp).unwrap().as_bytes(),
                );
            }
            ("POST", "/v1/sync/operations") => {
                let payload: SyncOperationsRequest = serde_json::from_slice(&req.body).unwrap();
                let q = qty_srv_api.load(Ordering::SeqCst);
                let receipts = payload
                    .operations
                    .into_iter()
                    .map(|op| {
                        if q == 5 {
                            SyncOperationReceipt::new(
                                op.operation_id,
                                SyncOperationStatus::Applied,
                                Some(12),
                                None,
                                None,
                                None,
                            )
                            .unwrap()
                        } else {
                            SyncOperationReceipt::new(
                                op.operation_id,
                                SyncOperationStatus::Conflict,
                                None,
                                Some(ApiErrorCode::InsufficientStock),
                                Some("Stock insuficiente en servidor".to_string()),
                                None,
                            )
                            .unwrap()
                        }
                    })
                    .collect();
                let resp = SyncOperationsResponse { results: receipts };
                write_response(
                    &mut stream,
                    200,
                    "OK",
                    "application/json",
                    serde_json::to_string(&resp).unwrap().as_bytes(),
                );
            }
            ("POST", p) if p.starts_with("/v1/sync/conflicts/") && p.ends_with("/resolve") => {
                // Phase 1 magatzem-api omits /resolve and returns 404.
                write_response(
                    &mut stream,
                    404,
                    "Not Found",
                    "application/json",
                    br#"{"error":{"code":"NOT_FOUND","message":"Not implemented in Phase 1"}}"#,
                );
            }
            _ => write_response(&mut stream, 404, "Not Found", "application/json", b"{}"),
        }
    });

    let db_mutex = Mutex::new(Storage::open_in_memory().unwrap());
    let engine = build_engine(&api.base_url, &cache_dir, ws_id, dev_id);
    let reconciler = ConflictReconciler::new(&engine);

    // Initial snapshot brings qty=10 + items_view/locations_view; then server drops to 1 before push.
    engine.sync_once(&db_mutex, Some(ws_id), None).unwrap();
    qty_srv.store(1, Ordering::SeqCst);

    let (retry_op_id, discard_op_id) = {
        let mut db = db_mutex.lock().unwrap();
        let op1 = db
            .enqueue_stock_movement(EnqueueMovementInput {
                workspace_id: ws_id,
                item_id,
                location_id: loc_id,
                movement_kind: MovementKind::UsageOut,
                capture_method: CaptureMethod::Qr,
                qty_delta: -3,
                batch_id: None,
                reason: None,
                depends_on: vec![],
            })
            .unwrap();
        let op2 = db
            .enqueue_stock_movement(EnqueueMovementInput {
                workspace_id: ws_id,
                item_id,
                location_id: loc_id,
                movement_kind: MovementKind::UsageOut,
                capture_method: CaptureMethod::Manual,
                qty_delta: -2,
                batch_id: None,
                reason: None,
                depends_on: vec![],
            })
            .unwrap();
        (op1.operation_id, op2.operation_id)
    };
    engine.sync_once(&db_mutex, Some(ws_id), None).unwrap();
    assert_eq!(db_mutex.lock().unwrap().list_pending_review().unwrap().len(), 2);

    // Without inventory_manage, discard must still reject before local mutation.
    can_manage.store(false, Ordering::SeqCst);
    assert!(matches!(
        reconciler.discard_conflict(
            &db_mutex,
            ws_id,
            discard_op_id,
            ConflictDiscardOptions::default(),
            None,
        ),
        Err(SyncError::ForbiddenPermission { .. })
    ));
    can_manage.store(true, Ordering::SeqCst);

    // Discard against Phase 1 404 still cleans local DB and flags `phase1_fallback_notice`.
    let discarded = reconciler
        .discard_conflict(
            &db_mutex,
            ws_id,
            discard_op_id,
            ConflictDiscardOptions::default(),
            None,
        )
        .unwrap();
    assert!(discarded.phase1_fallback_notice);
    assert_eq!(discarded.operation_id, discard_op_id);

    // Restock server to 5 and retry against Phase 1 404: sets `phase1_fallback_notice` and pushes cleanly!
    qty_srv.store(5, Ordering::SeqCst);
    let retried = reconciler
        .retry_conflict(
            &db_mutex,
            ws_id,
            retry_op_id,
            ConflictRetryOptions {
                note: None,
                updated_payload_json: None,
                push_immediately: true,
            },
            None,
        )
        .unwrap();
    assert!(retried.phase1_fallback_notice);
    assert_eq!(retried.sync_report.unwrap().operations_applied, 1);
    assert!(db_mutex.lock().unwrap().list_pending_review().unwrap().is_empty());
}
