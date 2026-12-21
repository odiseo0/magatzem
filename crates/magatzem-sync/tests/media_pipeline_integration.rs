use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use magatzem_core::{
    LocationRole, LocationType, PermissionGrant, WorkspacePermissions, WorkspaceRole,
};
use magatzem_storage::{
    EnqueueOutboxInput, EntityStatus, LocationProjection, MediaPurpose, MediaUploadStatus,
    OfflineMediaInput, SnapshotProjection, Storage, WorkspaceContextProjection,
};
use magatzem_sync::contracts::{
    ConfirmMediaResponse, PresignDownloadResponse, PresignUploadResponse,
};
use magatzem_sync::{
    ApiClientConfig, ApiHttpClient, AuthManager, GarageMediaClient, InMemorySessionStore,
    MediaDrainReport, MediaQueueWorker, MediaWorkerConfig, SessionAuthMode, StopSignal,
    StoredSession, SyncError,
};
use sha2::{Digest, Sha256};
use uuid::Uuid;

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let path = std::env::temp_dir().join(format!("magatzem-media-{label}-{}", Uuid::now_v7()));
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

fn seed_storage(ws_id: Uuid) -> Storage {
    let mut storage = Storage::open_in_memory().unwrap();
    storage.bind_workspace(ws_id).unwrap();
    let ts = "2026-12-18T03:00:00Z".to_string();
    storage
        .apply_snapshot(&SnapshotProjection {
            workspace: WorkspaceContextProjection {
                workspace_id: ws_id,
                name: "Almacen Garage".to_string(),
                time_zone: "UTC".to_string(),
                default_currency: "USD".to_string(),
                role: WorkspaceRole::Owner,
                permissions: WorkspacePermissions {
                    inventory_read: PermissionGrant::Granted,
                    inventory_use: PermissionGrant::Granted,
                    inventory_manage: PermissionGrant::Granted,
                    analytics_read: PermissionGrant::Granted,
                },
                updated_at: ts.clone(),
            },
            cursor: 10,
            snapshot_at: ts.clone(),
            locations: vec![LocationProjection {
                id: Uuid::now_v7(),
                workspace_id: ws_id,
                parent_id: None,
                name: "Muelle 1".to_string(),
                code: "M-1".to_string(),
                location_type: LocationType::Zone,
                location_role: LocationRole::PickFace,
                qr_token: "qr-m1".to_string(),
                rfid_epc: None,
                map_x: None,
                map_y: None,
                status: EntityStatus::Active,
                version: 1,
                updated_at: ts,
            }],
            suppliers: vec![],
            categories: Vec::new(),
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
        })
        .unwrap();
    storage
}

fn build_worker(api_url: &str, cache_dir: &TempDir, ws_id: Uuid, dev_id: Uuid) -> MediaQueueWorker {
    let store = Arc::new(InMemorySessionStore::with_session(StoredSession {
        auth_mode: SessionAuthMode::Oidc,
        access_token: "api-jwt-token".to_string(),
        refresh_token: Some("api-rt".to_string()),
        expires_at: None,
        workspace_id: Some(ws_id),
        user_email: Some("op@magatzem.local".to_string()),
        user_full_name: None,
        issuer_url: None,
        token_endpoint: None,
        client_id: None,
    }));
    let auth = Arc::new(AuthManager::new(store));
    let http = ApiHttpClient::new(ApiClientConfig::new(api_url, dev_id).unwrap(), auth);
    let media_client = GarageMediaClient::new(http);
    MediaQueueWorker::new(
        media_client,
        cache_dir.path.clone(),
        MediaWorkerConfig {
            batch_size: 8,
            max_transient_retries: 1,
            retry_backoff: Duration::from_millis(10),
        },
    )
}

#[test]
fn garage_three_step_upload_isolates_credentials_and_unblocks_depends_on_outbox() {
    let ws_id = Uuid::now_v7();
    let dev_id = Uuid::now_v7();
    let temp = TempDir::new("upload-ok");
    let cache_dir = TempDir::new("cache-ok");
    let payload = b"RIFF-WEBP-INCIDENT-PHOTO-BYTES-123456";
    let sha = hex::encode(Sha256::digest(payload));
    let local_photo = temp.path.join("dock_damage.webp");
    fs::write(&local_photo, payload).unwrap();

    let garage_put_bytes = Arc::new(Mutex::new(Vec::<u8>::new()));
    let garage_put_bytes_srv = Arc::clone(&garage_put_bytes);
    let garage_saw_forbidden = Arc::new(AtomicBool::new(false));
    let garage_saw_forbidden_srv = Arc::clone(&garage_saw_forbidden);
    let garage_put_content_type = Arc::new(Mutex::new(None::<String>));
    let garage_put_content_type_srv = Arc::clone(&garage_put_content_type);

    let garage = MockServer::spawn(move |req, mut stream| {
        for forbidden in [
            "authorization",
            "x-workspace-id",
            "x-device-id",
            "idempotency-key",
            "cookie",
        ] {
            if req.header(forbidden).is_some() {
                garage_saw_forbidden_srv.store(true, Ordering::SeqCst);
            }
        }
        assert_eq!(req.method, "PUT");
        assert!(req.target.starts_with("/magatzem-media/"));
        *garage_put_content_type_srv.lock().unwrap() =
            req.header("content-type").map(str::to_string);
        *garage_put_bytes_srv.lock().unwrap() = req.body;
        write_response(&mut stream, 200, "OK", "text/plain", b"");
    });

    let garage_url = garage.base_url.clone();
    let confirm_calls = Arc::new(AtomicUsize::new(0));
    let confirm_calls_srv = Arc::clone(&confirm_calls);

    let api = MockServer::spawn(move |req, mut stream| {
        assert_eq!(req.header("authorization"), Some("Bearer api-jwt-token"));
        assert_eq!(req.header("x-workspace-id"), Some(ws_id.to_string().as_str()));
        assert_eq!(req.header("x-device-id"), Some(dev_id.to_string().as_str()));

        if req.method == "POST" && req.target == "/v1/media/presign-upload" {
            let body: serde_json::Value = serde_json::from_slice(&req.body).unwrap();
            let media_id: Uuid = serde_json::from_value(body["mediaId"].clone()).unwrap();
            let mut required_headers = BTreeMap::new();
            required_headers.insert("Content-Type".to_string(), "image/webp".to_string());
            let resp = PresignUploadResponse {
                media_id,
                upload_url: format!("{garage_url}/magatzem-media/obj/{media_id}.webp?X-Amz-Sig=ok"),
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
            return;
        }

        if req.method == "POST" && req.target.ends_with("/confirm") {
            confirm_calls_srv.fetch_add(1, Ordering::SeqCst);
            let id_seg = req
                .target
                .strip_prefix("/v1/media/")
                .unwrap()
                .strip_suffix("/confirm")
                .unwrap();
            let media_id = Uuid::parse_str(id_seg).unwrap();
            let idem_key = Uuid::parse_str(req.header("idempotency-key").unwrap()).unwrap();
            assert_eq!(idem_key.get_version_num(), 7);
            let resp = ConfirmMediaResponse {
                media_id,
                status: "ready".to_string(),
                confirmed_at: Some("2026-12-18T03:05:00Z".to_string()),
            };
            write_response(
                &mut stream,
                200,
                "OK",
                "application/json",
                serde_json::to_string(&resp).unwrap().as_bytes(),
            );
            return;
        }

        write_response(&mut stream, 404, "Not Found", "application/json", b"{}");
    });

    let mut storage = seed_storage(ws_id);
    let media = storage
        .enqueue_offline_media(OfflineMediaInput {
            media_id: None,
            purpose: MediaPurpose::IncidentPhoto,
            local_path: local_photo.to_string_lossy().into_owned(),
            mime_type: "image/webp".to_string(),
            byte_size: i64::try_from(payload.len()).unwrap(),
            sha256: sha,
        })
        .unwrap();

    let inc_id = Uuid::now_v7();
    let op_inc = storage
        .enqueue_outbox_operation(EnqueueOutboxInput {
            action: "CreateIncident".to_string(),
            entity_type: "incident".to_string(),
            entity_id: inc_id.to_string(),
            payload_json: serde_json::json!({
                "incidentId": inc_id,
                "incidentType": "damaged",
                "photoMediaId": media.media_id
            })
            .to_string(),
            depends_on: vec![media.media_id],
            intent: None,
        })
        .unwrap();

    // Dependent outbox op stays blocked until media reaches `Confirmed`.
    assert!(storage.claim_ready_outbox_batch(10).unwrap().is_empty());

    let db_mutex = Mutex::new(storage);
    let worker = build_worker(&api.base_url, &cache_dir, ws_id, dev_id);
    let report = worker.drain_pending_uploads(&db_mutex, ws_id, None).unwrap();
    assert_eq!(
        report,
        MediaDrainReport {
            confirmed: 1,
            failed: 0,
            deferred_transient: 0,
        }
    );

    assert!(!garage_saw_forbidden.load(Ordering::SeqCst));
    assert_eq!(
        garage_put_content_type.lock().unwrap().as_deref(),
        Some("image/webp")
    );
    assert_eq!(garage_put_bytes.lock().unwrap().as_slice(), payload);
    assert_eq!(confirm_calls.load(Ordering::SeqCst), 1);

    let mut db = db_mutex.lock().unwrap();
    assert_eq!(
        db.get_media_entry(media.media_id)
            .unwrap()
            .unwrap()
            .upload_status,
        MediaUploadStatus::Confirmed
    );
    let claimed_ops = db.claim_ready_outbox_batch(10).unwrap();
    assert_eq!(claimed_ops.len(), 1);
    assert_eq!(claimed_ops[0].record.operation_id, op_inc.operation_id);
}

#[test]
fn garage_failures_block_dependent_outbox_and_allow_requeue_recovery() {
    let ws_id = Uuid::now_v7();
    let dev_id = Uuid::now_v7();
    let temp = TempDir::new("upload-fail");
    let cache_dir = TempDir::new("cache-fail");
    let payload = b"good-photo-bytes";
    let sha = hex::encode(Sha256::digest(payload));

    let good_path = temp.path.join("good.webp");
    fs::write(&good_path, payload).unwrap();

    let garage_mode = Arc::new(AtomicUsize::new(0)); // 0 => 500, 1 => 200
    let garage_mode_srv = Arc::clone(&garage_mode);
    let garage_puts = Arc::new(AtomicUsize::new(0));
    let garage_puts_srv = Arc::clone(&garage_puts);

    let garage = MockServer::spawn(move |_req, mut stream| {
        garage_puts_srv.fetch_add(1, Ordering::SeqCst);
        if garage_mode_srv.load(Ordering::SeqCst) == 0 {
            write_response(&mut stream, 500, "Internal", "text/plain", b"s3 down");
        } else {
            write_response(&mut stream, 200, "OK", "text/plain", b"");
        }
    });

    let confirm_mode = Arc::new(AtomicUsize::new(0)); // 0 => 409, 1 => 200
    let confirm_mode_srv = Arc::clone(&confirm_mode);
    // 0 => valid, 1 => forbidden Authorization, 2 => forbidden Host, 3 => CRLF header injection
    let bad_header_mode = Arc::new(AtomicUsize::new(0));
    let bad_header_mode_srv = Arc::clone(&bad_header_mode);
    let confirm_calls = Arc::new(AtomicUsize::new(0));
    let confirm_calls_srv = Arc::clone(&confirm_calls);
    let confirm_idem_keys = Arc::new(Mutex::new(Vec::<Uuid>::new()));
    let confirm_idem_keys_srv = Arc::clone(&confirm_idem_keys);
    let garage_url = garage.base_url.clone();

    let api = MockServer::spawn(move |req, mut stream| {
        if req.method == "POST" && req.target == "/v1/media/presign-upload" {
            let body: serde_json::Value = serde_json::from_slice(&req.body).unwrap();
            let media_id: Uuid = serde_json::from_value(body["mediaId"].clone()).unwrap();
            let mut required_headers = BTreeMap::new();
            required_headers.insert("Content-Type".to_string(), "image/webp".to_string());
            match bad_header_mode_srv.load(Ordering::SeqCst) {
                1 => {
                    required_headers.insert("Authorization".to_string(), "Bearer leak".to_string());
                }
                2 => {
                    required_headers.insert("Host".to_string(), "evil.example.com".to_string());
                }
                3 => {
                    required_headers.insert(
                        "X-Custom-Meta".to_string(),
                        "ok\r\nAuthorization: Bearer evil".to_string(),
                    );
                }
                _ => {}
            }
            let resp = PresignUploadResponse {
                media_id,
                upload_url: format!("{garage_url}/b/{media_id}.webp"),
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
            return;
        }
        if req.method == "POST" && req.target.ends_with("/confirm") {
            confirm_calls_srv.fetch_add(1, Ordering::SeqCst);
            let idem_key = Uuid::parse_str(req.header("idempotency-key").unwrap()).unwrap();
            assert_eq!(idem_key.get_version_num(), 7);
            confirm_idem_keys_srv.lock().unwrap().push(idem_key);
            if confirm_mode_srv.load(Ordering::SeqCst) == 0 {
                write_response(
                    &mut stream,
                    409,
                    "Conflict",
                    "application/json",
                    br#"{"error":{"code":"MEDIA_NOT_CONFIRMED","message":"HeadObject missing"}}"#,
                );
            } else {
                let id_seg = req
                    .target
                    .strip_prefix("/v1/media/")
                    .unwrap()
                    .strip_suffix("/confirm")
                    .unwrap();
                let media_id = Uuid::parse_str(id_seg).unwrap();
                let resp = ConfirmMediaResponse {
                    media_id,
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
            return;
        }
        write_response(&mut stream, 404, "Not Found", "application/json", b"{}");
    });

    let mut storage = seed_storage(ws_id);
    // Case A: missing local file & SHA mismatch never hit network.
    let missing_media = storage
        .enqueue_offline_media(OfflineMediaInput {
            media_id: None,
            purpose: MediaPurpose::IncidentPhoto,
            local_path: temp.path.join("missing.webp").to_string_lossy().into_owned(),
            mime_type: "image/webp".to_string(),
            byte_size: 10,
            sha256: "b".repeat(64),
        })
        .unwrap();
    let mismatch_media = storage
        .enqueue_offline_media(OfflineMediaInput {
            media_id: None,
            purpose: MediaPurpose::ItemPhoto,
            local_path: good_path.to_string_lossy().into_owned(),
            mime_type: "image/webp".to_string(),
            byte_size: i64::try_from(payload.len()).unwrap(),
            sha256: "c".repeat(64),
        })
        .unwrap();
    // Case B: valid file fails Garage PUT 500 -> `/confirm` NOT called -> stays Failed -> requeues.
    let recoverable = storage
        .enqueue_offline_media(OfflineMediaInput {
            media_id: None,
            purpose: MediaPurpose::IncidentPhoto,
            local_path: good_path.to_string_lossy().into_owned(),
            mime_type: "image/webp".to_string(),
            byte_size: i64::try_from(payload.len()).unwrap(),
            sha256: sha,
        })
        .unwrap();

    storage
        .enqueue_outbox_operation(EnqueueOutboxInput {
            action: "CreateIncident".to_string(),
            entity_type: "incident".to_string(),
            entity_id: Uuid::now_v7().to_string(),
            payload_json: "{}".to_string(),
            depends_on: vec![recoverable.media_id],
            intent: None,
        })
        .unwrap();

    let db_mutex = Mutex::new(storage);
    let worker = build_worker(&api.base_url, &cache_dir, ws_id, dev_id);
    let r1 = worker.drain_pending_uploads(&db_mutex, ws_id, None).unwrap();
    assert_eq!(r1.failed, 3);
    assert_eq!(confirm_calls.load(Ordering::SeqCst), 0);
    // Retried once for Garage 500 (2 PUTs total) while missing/SHA never reached Garage.
    assert_eq!(garage_puts.load(Ordering::SeqCst), 2);

    {
        let mut db = db_mutex.lock().unwrap();
        assert_eq!(
            db.get_media_entry(missing_media.media_id)
                .unwrap()
                .unwrap()
                .upload_status,
            MediaUploadStatus::Failed
        );
        assert_eq!(
            db.get_media_entry(mismatch_media.media_id)
                .unwrap()
                .unwrap()
                .upload_status,
            MediaUploadStatus::Failed
        );
        let rec_entry = db.get_media_entry(recoverable.media_id).unwrap().unwrap();
        assert_eq!(rec_entry.upload_status, MediaUploadStatus::Failed);
        assert!(rec_entry.last_error.unwrap().contains("500"));
        assert!(db.claim_ready_outbox_batch(10).unwrap().is_empty());

        // Requeue recoverable with forbidden header (`Authorization`), transport header (`Host`),
        // and malformed header value (`\r\n`) -> all fail immediately without hitting Garage.
        bad_header_mode.store(1, Ordering::SeqCst);
        db.requeue_failed_media(recoverable.media_id).unwrap();
    }

    let puts_before_forbidden = garage_puts.load(Ordering::SeqCst);
    let r_forbid = worker.drain_pending_uploads(&db_mutex, ws_id, None).unwrap();
    assert_eq!(r_forbid.failed, 1);
    assert_eq!(r_forbid.deferred_transient, 0);
    assert_eq!(garage_puts.load(Ordering::SeqCst), puts_before_forbidden);

    for bad_mode in [2_usize, 3] {
        bad_header_mode.store(bad_mode, Ordering::SeqCst);
        db_mutex
            .lock()
            .unwrap()
            .requeue_failed_media(recoverable.media_id)
            .unwrap();
        let report = worker.drain_pending_uploads(&db_mutex, ws_id, None).unwrap();
        assert_eq!(report.failed, 1);
        assert_eq!(report.deferred_transient, 0);
        assert_eq!(garage_puts.load(Ordering::SeqCst), puts_before_forbidden);
    }

    // Fix presign headers, allow PUT 200, keep /confirm 409 -> Failed & outbox still blocked.
    bad_header_mode.store(0, Ordering::SeqCst);
    garage_mode.store(1, Ordering::SeqCst);
    {
        db_mutex
            .lock()
            .unwrap()
            .requeue_failed_media(recoverable.media_id)
            .unwrap();
    }
    let r_409 = worker.drain_pending_uploads(&db_mutex, ws_id, None).unwrap();
    assert_eq!(r_409.failed, 1);
    assert_eq!(confirm_calls.load(Ordering::SeqCst), 1);
    assert!(db_mutex.lock().unwrap().claim_ready_outbox_batch(10).unwrap().is_empty());

    // Now allow /confirm 200 after requeue -> distinct Idempotency-Key sent, Confirmed & unblocks!
    confirm_mode.store(1, Ordering::SeqCst);
    {
        db_mutex
            .lock()
            .unwrap()
            .requeue_failed_media(recoverable.media_id)
            .unwrap();
    }
    let r_ok = worker.drain_pending_uploads(&db_mutex, ws_id, None).unwrap();
    assert_eq!(r_ok.confirmed, 1);
    {
        let keys = confirm_idem_keys.lock().unwrap();
        assert_eq!(keys.len(), 2);
        assert_ne!(
            keys[0], keys[1],
            "requeued /confirm must use a fresh Idempotency-Key"
        );
    }
    assert_eq!(
        db_mutex
            .lock()
            .unwrap()
            .claim_ready_outbox_batch(10)
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn garage_download_writes_atomically_hits_cache_and_purges_only_cached_only() {
    let ws_id = Uuid::now_v7();
    let dev_id = Uuid::now_v7();
    let cache_dir = TempDir::new("download-cache");
    let media_id = Uuid::now_v7();
    let confirmed_id = Uuid::now_v7();
    let binary = b"WEBP-REMOTE-IMAGE-DATA-987654321";

    let garage_gets = Arc::new(AtomicUsize::new(0));
    let garage_gets_srv = Arc::clone(&garage_gets);
    let garage = MockServer::spawn(move |req, mut stream| {
        assert_eq!(req.method, "GET");
        assert!(req.header("authorization").is_none());
        assert!(req.header("x-workspace-id").is_none());
        assert!(req.header("x-device-id").is_none());
        garage_gets_srv.fetch_add(1, Ordering::SeqCst);
        write_response(&mut stream, 200, "OK", "image/webp", binary);
    });

    let presign_calls = Arc::new(AtomicUsize::new(0));
    let presign_calls_srv = Arc::clone(&presign_calls);
    let garage_url = garage.base_url.clone();

    let api = MockServer::spawn(move |req, mut stream| {
        if req.method == "GET" && req.target.ends_with("/presign-download") {
            presign_calls_srv.fetch_add(1, Ordering::SeqCst);
            let id_seg = req
                .target
                .strip_prefix("/v1/media/")
                .unwrap()
                .strip_suffix("/presign-download")
                .unwrap();
            let id = Uuid::parse_str(id_seg).unwrap();
            let resp = PresignDownloadResponse {
                media_id: id,
                download_url: format!("{garage_url}/bucket/{id}.webp?X-Amz-Sig=dl"),
                expires_at: "2026-12-18T04:00:00Z".to_string(),
            };
            write_response(
                &mut stream,
                200,
                "OK",
                "application/json",
                serde_json::to_string(&resp).unwrap().as_bytes(),
            );
            return;
        }
        write_response(&mut stream, 404, "Not Found", "application/json", b"{}");
    });

    let mut storage = seed_storage(ws_id);
    // Keep a confirmed file inside cache_dir to prove purge_cached_media never removes it.
    let confirmed_file = cache_dir.path.join(format!("{confirmed_id}.webp"));
    fs::write(&confirmed_file, b"confirmed-bytes").unwrap();
    storage
        .enqueue_offline_media(OfflineMediaInput {
            media_id: Some(confirmed_id),
            purpose: MediaPurpose::ItemPhoto,
            local_path: confirmed_file.to_string_lossy().into_owned(),
            mime_type: "image/webp".to_string(),
            byte_size: 15,
            sha256: hex::encode(Sha256::digest(b"confirmed-bytes")),
        })
        .unwrap();
    storage
        .update_media_upload_status(confirmed_id, MediaUploadStatus::Confirmed, None)
        .unwrap();

    let db_mutex = Mutex::new(storage);
    let worker = build_worker(&api.base_url, &cache_dir, ws_id, dev_id);

    let rec1 = worker
        .ensure_cached_download(&db_mutex, ws_id, media_id, MediaPurpose::ItemPhoto, None)
        .unwrap();
    assert_eq!(rec1.upload_status, MediaUploadStatus::CachedOnly);
    assert_eq!(
        PathBuf::from(&rec1.local_path).file_name().unwrap(),
        format!("{media_id}.webp").as_str()
    );
    assert_eq!(fs::read(&rec1.local_path).unwrap().as_slice(), binary);
    assert_eq!(garage_gets.load(Ordering::SeqCst), 1);
    assert_eq!(presign_calls.load(Ordering::SeqCst), 1);

    // No `.part` temp files remain inside cache_dir.
    for entry in fs::read_dir(&cache_dir.path).unwrap() {
        let name = entry.unwrap().file_name().to_string_lossy().into_owned();
        assert!(!name.ends_with(".part"), "leftover temp file {name}");
    }

    // Second call is an immediate local cache hit with zero extra HTTP requests.
    let rec2 = worker
        .ensure_cached_download(&db_mutex, ws_id, media_id, MediaPurpose::ItemPhoto, None)
        .unwrap();
    assert_eq!(rec2.media_id, media_id);
    assert_eq!(garage_gets.load(Ordering::SeqCst), 1);
    assert_eq!(presign_calls.load(Ordering::SeqCst), 1);

    // Truncating the cached file on disk triggers a miss + verified re-download restoring bytes.
    fs::write(&rec1.local_path, b"").unwrap();
    let rec_restored = worker
        .ensure_cached_download(&db_mutex, ws_id, media_id, MediaPurpose::ItemPhoto, None)
        .unwrap();
    assert_eq!(rec_restored.byte_size, i64::try_from(binary.len()).unwrap());
    assert_eq!(fs::read(&rec_restored.local_path).unwrap().as_slice(), binary);
    assert_eq!(garage_gets.load(Ordering::SeqCst), 2);
    assert_eq!(presign_calls.load(Ordering::SeqCst), 2);

    // Non-UUIDv7 media_id fails fast before hitting API/Garage.
    assert!(matches!(
        worker.ensure_cached_download(&db_mutex, ws_id, Uuid::nil(), MediaPurpose::ItemPhoto, None),
        Err(SyncError::InvalidInput { .. })
    ));
    assert_eq!(presign_calls.load(Ordering::SeqCst), 2);

    // Purging cached_only(0) deletes the cached download file + row while keeping Confirmed intact.
    let purged = worker.purge_cached_media(&db_mutex, 0).unwrap();
    assert_eq!(purged, 1);
    assert!(!PathBuf::from(&rec1.local_path).exists());
    assert!(confirmed_file.exists());
    let db = db_mutex.lock().unwrap();
    assert!(db.get_media_entry(media_id).unwrap().is_none());
    assert!(db.get_media_entry(confirmed_id).unwrap().is_some());
}

#[test]
fn media_worker_handles_transport_stop_401_release_octet_stream_hint_and_safe_purge() {
    let ws_id = Uuid::now_v7();
    let dev_id = Uuid::now_v7();
    let temp = TempDir::new("worker-edge");
    let cache_dir = TempDir::new("worker-cache");
    let outside_dir = TempDir::new("outside-cache");

    let payload = b"edge-case-webp-bytes";
    let sha = hex::encode(Sha256::digest(payload));
    let file_a = cache_dir.path.join("queued_a.webp");
    let file_b = cache_dir.path.join("queued_b.webp");
    let file_failed = cache_dir.path.join("failed_keep.webp");
    let outside_cached = outside_dir.path.join("outside_cached.webp");
    fs::write(&file_a, payload).unwrap();
    fs::write(&file_b, payload).unwrap();
    fs::write(&file_failed, payload).unwrap();
    fs::write(&outside_cached, payload).unwrap();

    // 1. Transport error (closed loopback port) defers `local_pending` cleanly without marking Failed.
    let closed_port = {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let mut storage = seed_storage(ws_id);
    let rec_a = storage
        .enqueue_offline_media(OfflineMediaInput {
            media_id: None,
            purpose: MediaPurpose::IncidentPhoto,
            local_path: file_a.to_string_lossy().into_owned(),
            mime_type: "image/webp".to_string(),
            byte_size: i64::try_from(payload.len()).unwrap(),
            sha256: sha.clone(),
        })
        .unwrap();
    let rec_b = storage
        .enqueue_offline_media(OfflineMediaInput {
            media_id: None,
            purpose: MediaPurpose::ItemPhoto,
            local_path: file_b.to_string_lossy().into_owned(),
            mime_type: "image/webp".to_string(),
            byte_size: i64::try_from(payload.len()).unwrap(),
            sha256: sha.clone(),
        })
        .unwrap();

    let db_mutex = Mutex::new(storage);
    let offline_worker = build_worker(
        &format!("http://127.0.0.1:{closed_port}"),
        &cache_dir,
        ws_id,
        dev_id,
    );
    let deferred = offline_worker
        .drain_pending_uploads(&db_mutex, ws_id, None)
        .unwrap();
    assert_eq!(deferred.deferred_transient, 2);
    assert_eq!(deferred.failed, 0);
    {
        let db = db_mutex.lock().unwrap();
        assert_eq!(
            db.get_media_entry(rec_a.media_id).unwrap().unwrap().upload_status,
            MediaUploadStatus::LocalPending
        );
        assert_eq!(
            db.get_media_entry(rec_b.media_id).unwrap().unwrap().upload_status,
            MediaUploadStatus::LocalPending
        );
    }

    // 2. Cooperative StopSignal during retry backoff releases remaining `uploading` rows back to `local_pending`.
    let slow_stop = StopSignal::new();
    let slow_stop_srv = slow_stop.clone();
    let api_503 = MockServer::spawn(move |_, mut stream| {
        slow_stop_srv.stop();
        write_response(&mut stream, 503, "Unavailable", "application/json", b"{}");
    });
    let store_stop = Arc::new(InMemorySessionStore::with_session(StoredSession {
        auth_mode: SessionAuthMode::Oidc,
        access_token: "tok".to_string(),
        refresh_token: Some("rt".to_string()),
        expires_at: None,
        workspace_id: Some(ws_id),
        user_email: None,
        user_full_name: None,
        issuer_url: None,
        token_endpoint: None,
        client_id: None,
    }));
    let http_stop = ApiHttpClient::new(
        ApiClientConfig::new(&api_503.base_url, dev_id).unwrap(),
        Arc::new(AuthManager::new(store_stop)),
    );
    let worker_stop = MediaQueueWorker::new(
        GarageMediaClient::new(http_stop),
        cache_dir.path.clone(),
        MediaWorkerConfig {
            batch_size: 8,
            max_transient_retries: 1,
            retry_backoff: Duration::from_secs(2),
        },
    );
    let stopped_report = worker_stop
        .drain_pending_uploads(&db_mutex, ws_id, Some(&slow_stop))
        .unwrap();
    assert_eq!(stopped_report.deferred_transient, 2);
    assert_eq!(stopped_report.failed, 0);

    // 3. 401 SessionExpired releases `uploading` entries back to `local_pending` cleanly.
    let api_401 = MockServer::spawn(move |_, mut stream| {
        write_response(
            &mut stream,
            401,
            "Unauthorized",
            "application/json",
            br#"{"error":{"code":"UNAUTHORIZED","message":"expired"}}"#,
        );
    });
    let worker_401 = build_worker(&api_401.base_url, &cache_dir, ws_id, dev_id);
    let err_401 = worker_401
        .drain_pending_uploads(&db_mutex, ws_id, None)
        .unwrap_err();
    assert!(matches!(err_401, SyncError::SessionExpired { .. }));
    assert_eq!(
        db_mutex
            .lock()
            .unwrap()
            .get_media_entry(rec_a.media_id)
            .unwrap()
            .unwrap()
            .upload_status,
        MediaUploadStatus::LocalPending
    );

    // 4. `ensure_cached_download` fast-fails before network when an unsynced row is missing its local file,
    //    and uses `mime_type_hint` when Garage returns `application/octet-stream`.
    let missing_unsynced = {
        let mut db = db_mutex.lock().unwrap();
        let rec = db
            .enqueue_offline_media(OfflineMediaInput {
                media_id: None,
                purpose: MediaPurpose::IncidentPhoto,
                local_path: temp.path.join("deleted_local.webp").to_string_lossy().into_owned(),
                mime_type: "image/webp".to_string(),
                byte_size: 10,
                sha256: "d".repeat(64),
            })
            .unwrap();
        db.enqueue_offline_media(OfflineMediaInput {
            media_id: None,
            purpose: MediaPurpose::ItemPhoto,
            local_path: file_failed.to_string_lossy().into_owned(),
            mime_type: "image/webp".to_string(),
            byte_size: i64::try_from(payload.len()).unwrap(),
            sha256: sha.clone(),
        })
        .unwrap();
        rec
    };

    let garage_octet = MockServer::spawn(move |_req, mut stream| {
        write_response(&mut stream, 200, "OK", "application/octet-stream", payload);
    });
    let garage_url = garage_octet.base_url.clone();
    let api_calls = Arc::new(AtomicUsize::new(0));
    let api_calls_srv = Arc::clone(&api_calls);
    let api_octet = MockServer::spawn(move |req, mut stream| {
        api_calls_srv.fetch_add(1, Ordering::SeqCst);
        let id_seg = req
            .target
            .strip_prefix("/v1/media/")
            .unwrap()
            .strip_suffix("/presign-download")
            .unwrap();
        let id = Uuid::parse_str(id_seg).unwrap();
        let resp = PresignDownloadResponse {
            media_id: id,
            download_url: format!("{garage_url}/bucket/{id}"),
            expires_at: "2026-12-18T04:00:00Z".to_string(),
        };
        write_response(
            &mut stream,
            200,
            "OK",
            "application/json",
            serde_json::to_string(&resp).unwrap().as_bytes(),
        );
    });
    let worker_octet = build_worker(&api_octet.base_url, &cache_dir, ws_id, dev_id);
    assert!(matches!(
        worker_octet.ensure_cached_download(
            &db_mutex,
            ws_id,
            missing_unsynced.media_id,
            MediaPurpose::IncidentPhoto,
            Some("image/webp"),
        ),
        Err(SyncError::InvalidInput { .. })
    ));
    assert_eq!(api_calls.load(Ordering::SeqCst), 0);

    let dl_id = Uuid::now_v7();
    let dl = worker_octet
        .ensure_cached_download(&db_mutex, ws_id, dl_id, MediaPurpose::ItemPhoto, Some("image/webp"))
        .unwrap();
    assert_eq!(
        PathBuf::from(&dl.local_path).file_name().unwrap(),
        format!("{dl_id}.webp").as_str()
    );

    // 5. `purge_cached_media(0)` removes inside-cache CachedOnly, preserves LocalPending/Failed inside
    //    cache_dir, and never deletes a CachedOnly file located outside cache_dir.
    {
        let mut db = db_mutex.lock().unwrap();
        db.record_cached_media_download(OfflineMediaInput {
            media_id: Some(Uuid::now_v7()),
            purpose: MediaPurpose::Document,
            local_path: outside_cached.to_string_lossy().into_owned(),
            mime_type: "image/webp".to_string(),
            byte_size: i64::try_from(payload.len()).unwrap(),
            sha256: sha,
        })
        .unwrap();
    }
    let purged = worker_octet.purge_cached_media(&db_mutex, 0).unwrap();
    assert_eq!(purged, 2);
    assert!(!PathBuf::from(&dl.local_path).exists());
    assert!(outside_cached.exists());
    assert!(file_a.exists());
    assert!(file_failed.exists());
}
