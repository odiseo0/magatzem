//! Isolated Garage S3 presigned media client (`presign-upload` -> `PUT` -> `confirm` and
//! `presign-download` -> atomic temp-file + rename cache under `media_cache/`).
//!
//! Security boundary: the `ureq::Agent` used to talk to Garage S3 never receives
//! `Authorization`, `Proxy-Authorization`, `X-Workspace-Id`, `X-Device-Id`,
//! `Idempotency-Key`, `Cookie`, `Host`, `Content-Length`, or `Transfer-Encoding`,
//! and the client never holds Garage S3 static credentials.
//!
//! Sources:
//! - https://docs.rs/ureq/3.6.0/ureq/struct.SendBody.html
//! - https://docs.rs/sha2/0.11.3/sha2/
//! - https://docs.rs/hex/0.4.3/hex/

use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use magatzem_storage::MediaPurpose;
use sha2::{Digest, Sha256};
use url::Url;
use uuid::Uuid;

use crate::contracts::{ConfirmMediaResponse, PresignDownloadResponse, PresignUploadRequest};
use crate::error::{SyncError, SyncResult};
use crate::http_client::{
    ApiHttpClient, build_native_tls_agent, map_ureq_error, read_error_body_string,
    truncate_error_snippet, validate_https_or_loopback_url,
};

/// Maximum binary payload size accepted for offline/cached media transfers (50 MiB).
pub const MAX_MEDIA_TRANSFER_BYTES: i64 = 50 * 1024 * 1024;
const DEFAULT_MEDIA_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const DEFAULT_MEDIA_TRANSFER_TIMEOUT: Duration = Duration::from_secs(120);
const MEDIA_IO_CHUNK_BYTES: usize = 64 * 1024;

const FORBIDDEN_GARAGE_HEADERS: [&str; 9] = [
    "authorization",
    "proxy-authorization",
    "x-workspace-id",
    "x-device-id",
    "idempotency-key",
    "cookie",
    "host",
    "content-length",
    "transfer-encoding",
];

/// Validates a presigned Garage S3 upload/download URL (HTTPS required outside loopback).
pub fn validate_garage_presigned_url(raw: &str) -> SyncResult<Url> {
    validate_https_or_loopback_url(raw, "presigned media URL", true)
}

/// Maps `media_id` and MIME type to a traversal-free `<media_id>.<ext>` filename.
#[must_use]
pub fn sanitized_cache_filename(media_id: Uuid, mime_type: &str) -> String {
    let essence = mime_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let ext = match essence.as_str() {
        "image/webp" => "webp",
        "image/jpeg" | "image/jpg" => "jpg",
        "image/png" => "png",
        "application/pdf" => "pdf",
        _ => "bin",
    };
    format!("{media_id}.{ext}")
}

/// Resolves the local `media_cache/` directory honoring `MAGATZEM_MEDIA_CACHE_DIR`.
#[must_use]
pub fn resolve_media_cache_dir() -> PathBuf {
    if let Some(raw) = std::env::var_os("MAGATZEM_MEDIA_CACHE_DIR") {
        let trimmed = raw.to_string_lossy().trim().to_string();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    if let Some(local_app_data) = std::env::var_os("LOCALAPPDATA")
        && !local_app_data.is_empty()
    {
        return PathBuf::from(local_app_data)
            .join("magatzem")
            .join("media_cache");
    }
    if let Some(xdg) = std::env::var_os("XDG_DATA_HOME")
        && !xdg.is_empty()
    {
        return PathBuf::from(xdg).join("magatzem").join("media_cache");
    }
    if let Some(home) = std::env::var_os("HOME")
        && !home.is_empty()
    {
        return PathBuf::from(home)
            .join(".local")
            .join("share")
            .join("magatzem")
            .join("media_cache");
    }
    std::env::temp_dir().join("magatzem-media-cache")
}

/// Verified byte size and lowercase hex SHA-256 of a local media file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalFileDigest {
    pub byte_size: i64,
    pub sha256: String,
}

/// Computes SHA-256 and byte count in streaming 64 KiB chunks, rewinding `file` to byte 0.
pub fn compute_file_digest(file: &mut File) -> SyncResult<LocalFileDigest> {
    file.seek(SeekFrom::Start(0))
        .map_err(|err| SyncError::InvalidInput {
            message: format!("failed to rewind local media file: {err}"),
        })?;

    let mut hasher = Sha256::new();
    let mut buf = [0_u8; MEDIA_IO_CHUNK_BYTES];
    let mut total_bytes: i64 = 0;

    loop {
        let read = file
            .read(&mut buf)
            .map_err(|err| SyncError::InvalidInput {
                message: format!("failed to read local media file: {err}"),
            })?;
        if read == 0 {
            break;
        }
        let chunk_i64 = i64::try_from(read).map_err(|_| SyncError::InvalidInput {
            message: "media read chunk exceeded i64 bounds".to_string(),
        })?;
        total_bytes = total_bytes
            .checked_add(chunk_i64)
            .ok_or_else(|| SyncError::InvalidInput {
                message: "media file size overflowed i64".to_string(),
            })?;
        if total_bytes > MAX_MEDIA_TRANSFER_BYTES {
            return Err(SyncError::InvalidInput {
                message: format!(
                    "media file exceeds MAX_MEDIA_TRANSFER_BYTES ({MAX_MEDIA_TRANSFER_BYTES} bytes)"
                ),
            });
        }
        hasher.update(&buf[..read]);
    }

    if total_bytes <= 0 {
        return Err(SyncError::InvalidInput {
            message: "media file must not be empty".to_string(),
        });
    }

    file.seek(SeekFrom::Start(0))
        .map_err(|err| SyncError::InvalidInput {
            message: format!("failed to rewind local media file after hashing: {err}"),
        })?;

    let sha256 = hex::encode(hasher.finalize());
    Ok(LocalFileDigest {
        byte_size: total_bytes,
        sha256,
    })
}

/// Input parameters to upload and confirm a queued local media asset via Garage S3.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaUploadTask {
    pub workspace_id: Uuid,
    pub media_id: Uuid,
    pub purpose: MediaPurpose,
    pub local_path: PathBuf,
    pub mime_type: String,
    pub expected_byte_size: i64,
    pub expected_sha256: String,
}

/// Metadata returned after atomically downloading and verifying a remote media object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadedMedia {
    pub media_id: Uuid,
    pub local_path: PathBuf,
    pub mime_type: String,
    pub byte_size: i64,
    pub sha256: String,
}

struct TempPartFileGuard {
    path: PathBuf,
    armed: bool,
}

impl TempPartFileGuard {
    fn new(path: PathBuf) -> Self {
        Self { path, armed: true }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for TempPartFileGuard {
    fn drop(&mut self) {
        if self.armed {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// Client coordinating 3-step Garage S3 uploads and atomic local-cache downloads.
#[derive(Clone)]
pub struct GarageMediaClient {
    api_client: ApiHttpClient,
    garage_agent: ureq::Agent,
}

impl fmt::Debug for GarageMediaClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GarageMediaClient")
            .field("api_client", &self.api_client)
            .finish()
    }
}

impl GarageMediaClient {
    /// Creates a [`GarageMediaClient`] with a default 120s binary transfer timeout and isolated
    /// `NativeTls` Garage S3 `ureq::Agent`.
    #[must_use]
    pub fn new(api_client: ApiHttpClient) -> Self {
        Self::with_transfer_timeout(api_client, DEFAULT_MEDIA_TRANSFER_TIMEOUT)
    }

    /// Creates a [`GarageMediaClient`] with a custom transfer timeout (useful in tests).
    #[must_use]
    pub fn with_transfer_timeout(api_client: ApiHttpClient, transfer_timeout: Duration) -> Self {
        let garage_agent = build_native_tls_agent(
            false,
            DEFAULT_MEDIA_CONNECT_TIMEOUT,
            Some(transfer_timeout),
            None,
            None,
            None,
        );
        Self {
            api_client,
            garage_agent,
        }
    }

    /// Returns a reference to the underlying authenticated API client.
    #[must_use]
    pub const fn api_client(&self) -> &ApiHttpClient {
        &self.api_client
    }

    /// Executes the full 3-step Garage upload flow:
    /// 1. Open and verify regular local file, size, and SHA-256 before any network call.
    /// 2. `POST /v1/media/presign-upload`.
    /// 3. Direct `PUT` to Garage S3 with ONLY validated `requiredHeaders` (zero API credentials).
    /// 4. `POST /v1/media/{mediaId}/confirm` (with a fresh per-attempt UUIDv7 `Idempotency-Key`).
    pub fn upload_and_confirm(&self, task: &MediaUploadTask) -> SyncResult<ConfirmMediaResponse> {
        if task.mime_type.trim().is_empty() {
            return Err(SyncError::InvalidInput {
                message: format!("mime_type must not be blank for media {}", task.media_id),
            });
        }
        let mut file = File::open(&task.local_path).map_err(|err| SyncError::InvalidInput {
            message: format!(
                "local media file '{}' unavailable: {err}",
                task.local_path.display()
            ),
        })?;
        let meta = file.metadata().map_err(|err| SyncError::InvalidInput {
            message: format!(
                "failed to inspect local media file '{}': {err}",
                task.local_path.display()
            ),
        })?;
        if !meta.is_file() {
            return Err(SyncError::InvalidInput {
                message: format!(
                    "local media path '{}' is not a regular file",
                    task.local_path.display()
                ),
            });
        }
        if meta.len() == 0 {
            return Err(SyncError::InvalidInput {
                message: "media file must not be empty".to_string(),
            });
        }
        let max_bytes_u64 = u64::try_from(MAX_MEDIA_TRANSFER_BYTES).unwrap_or(u64::MAX);
        if meta.len() > max_bytes_u64 {
            return Err(SyncError::InvalidInput {
                message: format!(
                    "media file exceeds MAX_MEDIA_TRANSFER_BYTES ({MAX_MEDIA_TRANSFER_BYTES} bytes)"
                ),
            });
        }

        let digest = compute_file_digest(&mut file)?;
        if digest.byte_size != task.expected_byte_size {
            return Err(SyncError::InvalidInput {
                message: format!(
                    "local media size mismatch for {}: queued {}, actual {}",
                    task.media_id, task.expected_byte_size, digest.byte_size
                ),
            });
        }
        let expected_sha = task.expected_sha256.trim().to_ascii_lowercase();
        if digest.sha256 != expected_sha {
            return Err(SyncError::InvalidInput {
                message: format!(
                    "local media SHA-256 mismatch for {}: expected {}, actual {}",
                    task.media_id, expected_sha, digest.sha256
                ),
            });
        }

        let presign = self.api_client.presign_media_upload(
            task.workspace_id,
            &PresignUploadRequest {
                media_id: Some(task.media_id),
                purpose: task.purpose,
                mime_type: task.mime_type.clone(),
                byte_size: digest.byte_size,
                sha256: digest.sha256,
            },
        )?;
        if presign.media_id != task.media_id {
            return Err(SyncError::Serialization {
                message: format!(
                    "presign-upload returned mismatched mediaId: expected {}, got {}",
                    task.media_id, presign.media_id
                ),
            });
        }

        let upload_url = validate_garage_presigned_url(&presign.upload_url)?;
        for (header_name, header_value) in &presign.required_headers {
            validate_garage_header(header_name, header_value)?;
        }

        let mut put_req = self.garage_agent.put(upload_url.as_str());
        for (name, value) in &presign.required_headers {
            put_req = put_req.header(name.trim(), value.as_str());
        }
        let mut put_resp = put_req.send(&file).map_err(map_ureq_error)?;
        let put_status = put_resp.status().as_u16();
        if !(200..=299).contains(&put_status) {
            return Err(garage_http_error("PUT", put_status, &mut put_resp));
        }

        let confirm_idempotency_key = Uuid::now_v7();
        let confirm = self.api_client.confirm_media_upload(
            task.workspace_id,
            task.media_id,
            confirm_idempotency_key,
        )?;
        if confirm.media_id != task.media_id {
            return Err(SyncError::Serialization {
                message: format!(
                    "media confirm returned mismatched mediaId: expected {}, got {}",
                    task.media_id, confirm.media_id
                ),
            });
        }
        if !confirm.status.eq_ignore_ascii_case("ready") {
            return Err(SyncError::Serialization {
                message: format!(
                    "media confirm returned non-ready status '{}' for {}",
                    confirm.status, task.media_id
                ),
            });
        }

        Ok(confirm)
    }

    /// Downloads a Garage media asset via `GET /v1/media/{mediaId}/presign-download` and writes
    /// it atomically inside `cache_dir` using `<media_id>.<ext>` + SHA-256 verification.
    pub fn download_to_cache(
        &self,
        workspace_id: Uuid,
        media_id: Uuid,
        cache_dir: &Path,
        mime_type_hint: Option<&str>,
        expected_sha256: Option<&str>,
        expected_byte_size: Option<i64>,
    ) -> SyncResult<DownloadedMedia> {
        let presign: PresignDownloadResponse =
            self.api_client.presign_media_download(workspace_id, media_id)?;
        if presign.media_id != media_id {
            return Err(SyncError::Serialization {
                message: format!(
                    "presign-download returned mismatched mediaId: expected {media_id}, got {}",
                    presign.media_id
                ),
            });
        }
        let download_url = validate_garage_presigned_url(&presign.download_url)?;

        let mut get_resp = self
            .garage_agent
            .get(download_url.as_str())
            .call()
            .map_err(map_ureq_error)?;
        let get_status = get_resp.status().as_u16();
        if !(200..=299).contains(&get_status) {
            return Err(garage_http_error("GET", get_status, &mut get_resp));
        }

        let mime_type = resolve_download_mime_type(&get_resp, mime_type_hint);
        let final_name = sanitized_cache_filename(media_id, &mime_type);
        let final_path = cache_dir.join(final_name);

        fs::create_dir_all(cache_dir).map_err(|err| SyncError::InvalidInput {
            message: format!(
                "failed to create media cache directory '{}': {err}",
                cache_dir.display()
            ),
        })?;

        let tmp_path = cache_dir.join(format!(".{media_id}.{}.part", Uuid::now_v7()));
        let mut part_guard = TempPartFileGuard::new(tmp_path.clone());

        let (byte_size, sha256) = stream_body_to_part_file(get_resp, &tmp_path)?;

        if let Some(expected_len) = expected_byte_size
            && byte_size != expected_len
        {
            return Err(SyncError::InvalidInput {
                message: format!(
                    "downloaded media size mismatch for {media_id}: expected {expected_len}, got {byte_size}"
                ),
            });
        }
        if let Some(expected_hash) = expected_sha256 {
            let normalized = expected_hash.trim().to_ascii_lowercase();
            if sha256 != normalized {
                return Err(SyncError::InvalidInput {
                    message: format!(
                        "downloaded media SHA-256 mismatch for {media_id}: expected {normalized}, got {sha256}"
                    ),
                });
            }
        }

        fs::rename(&tmp_path, &final_path).map_err(|err| SyncError::InvalidInput {
            message: format!(
                "failed to finalize atomic media cache file '{}': {err}",
                final_path.display()
            ),
        })?;
        part_guard.disarm();

        Ok(DownloadedMedia {
            media_id,
            local_path: final_path,
            mime_type,
            byte_size,
            sha256,
        })
    }
}

fn garage_http_error(
    op: &str,
    status: u16,
    resp: &mut ureq::http::Response<ureq::Body>,
) -> SyncError {
    let body = read_error_body_string(resp).unwrap_or_default();
    let snippet = truncate_error_snippet(&body, 512);
    let message = if snippet.is_empty() {
        format!("Garage presigned {op} failed with HTTP {status}")
    } else {
        format!("Garage presigned {op} failed with HTTP {status}: {snippet}")
    };
    SyncError::Api {
        status,
        code: None,
        message,
        details: None,
        request_id: None,
    }
}

fn validate_garage_header(name: &str, value: &str) -> SyncResult<()> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(SyncError::InvalidInput {
            message: "presign-upload requiredHeaders contains an empty header name".to_string(),
        });
    }
    let lower = trimmed.to_ascii_lowercase();
    if FORBIDDEN_GARAGE_HEADERS.contains(&lower.as_str()) {
        return Err(SyncError::InvalidInput {
            message: format!(
                "forbidden API/transport header '{trimmed}' cannot be forwarded in Garage S3 PUT"
            ),
        });
    }
    ureq::http::header::HeaderName::from_bytes(trimmed.as_bytes()).map_err(|err| {
        SyncError::InvalidInput {
            message: format!("invalid Garage header name '{trimmed}': {err}"),
        }
    })?;
    ureq::http::header::HeaderValue::from_str(value).map_err(|err| SyncError::InvalidInput {
        message: format!("invalid Garage header value for '{trimmed}': {err}"),
    })?;
    Ok(())
}

fn resolve_download_mime_type(
    resp: &ureq::http::Response<ureq::Body>,
    mime_type_hint: Option<&str>,
) -> String {
    let resp_essence = resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .and_then(|ct| ct.split(';').next())
        .map(str::trim)
        .filter(|s| !s.is_empty());

    if let Some(essence) = resp_essence
        && !essence.eq_ignore_ascii_case("application/octet-stream")
        && !essence.eq_ignore_ascii_case("binary/octet-stream")
    {
        return essence.to_string();
    }
    if let Some(hint) = mime_type_hint
        && let Some(essence) = hint.split(';').next().map(str::trim).filter(|s| !s.is_empty())
    {
        return essence.to_string();
    }
    resp_essence.unwrap_or("application/octet-stream").to_string()
}

fn stream_body_to_part_file(
    resp: ureq::http::Response<ureq::Body>,
    tmp_path: &Path,
) -> SyncResult<(i64, String)> {
    let mut tmp_file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(tmp_path)
        .map_err(|err| SyncError::InvalidInput {
            message: format!(
                "failed to create temp media cache file '{}': {err}",
                tmp_path.display()
            ),
        })?;

    let mut reader = resp.into_body().into_reader();
    let mut hasher = Sha256::new();
    let mut buf = [0_u8; MEDIA_IO_CHUNK_BYTES];
    let mut total_bytes: i64 = 0;

    loop {
        let read = reader.read(&mut buf).map_err(|err| SyncError::Transport {
            message: format!("failed to stream Garage response body: {err}"),
        })?;
        if read == 0 {
            break;
        }
        let chunk_i64 = i64::try_from(read).map_err(|_| SyncError::InvalidInput {
            message: "downloaded media chunk exceeded i64 bounds".to_string(),
        })?;
        total_bytes = total_bytes
            .checked_add(chunk_i64)
            .ok_or_else(|| SyncError::InvalidInput {
                message: "downloaded media byte size overflowed i64".to_string(),
            })?;
        if total_bytes > MAX_MEDIA_TRANSFER_BYTES {
            return Err(SyncError::InvalidInput {
                message: format!(
                    "downloaded media exceeds MAX_MEDIA_TRANSFER_BYTES ({MAX_MEDIA_TRANSFER_BYTES} bytes)"
                ),
            });
        }
        hasher.update(&buf[..read]);
        tmp_file
            .write_all(&buf[..read])
            .map_err(|err| SyncError::InvalidInput {
                message: format!(
                    "failed to write temp media cache file '{}': {err}",
                    tmp_path.display()
                ),
            })?;
    }

    if total_bytes <= 0 {
        return Err(SyncError::InvalidInput {
            message: "downloaded media body must not be empty".to_string(),
        });
    }

    tmp_file.flush().map_err(|err| SyncError::InvalidInput {
        message: format!("failed to flush temp media file: {err}"),
    })?;
    tmp_file.sync_all().map_err(|err| SyncError::InvalidInput {
        message: format!("failed to sync temp media file to disk: {err}"),
    })?;

    Ok((total_bytes, hex::encode(hasher.finalize())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn garage_presigned_url_and_filename_sanitization_enforce_security_boundaries() {
        assert!(validate_garage_presigned_url("https://garage.example.com/b/k?X-Amz-Signature=abc").is_ok());
        assert!(validate_garage_presigned_url("http://127.0.0.1:9000/bucket/obj?sig=1").is_ok());
        assert!(validate_garage_presigned_url("http://localhost:9000/bucket/obj").is_ok());

        for bad in [
            "",
            "http://garage.example.com/b/k",
            "ftp://garage.example.com/b/k",
            "https://user:pass@garage.example.com/b/k",
            "https://garage.example.com/b/k#frag",
        ] {
            assert!(matches!(
                validate_garage_presigned_url(bad),
                Err(SyncError::InvalidBaseUrl { .. })
            ));
        }

        for forbidden in [
            "Authorization",
            "authorization",
            "Proxy-Authorization",
            "X-Workspace-Id",
            "X-Device-Id",
            "Idempotency-Key",
            "Cookie",
            "Host",
            "Content-Length",
            "Transfer-Encoding",
            "Bad Header",
            "",
        ] {
            assert!(matches!(
                validate_garage_header(forbidden, "value"),
                Err(SyncError::InvalidInput { .. })
            ));
        }
        assert!(matches!(
            validate_garage_header("Content-Type", "image/webp\r\nX-Evil: 1"),
            Err(SyncError::InvalidInput { .. })
        ));
        assert!(validate_garage_header("Content-Type", "image/webp").is_ok());

        let id = Uuid::now_v7();
        assert_eq!(sanitized_cache_filename(id, "image/webp"), format!("{id}.webp"));
        assert_eq!(
            sanitized_cache_filename(id, "image/jpeg; charset=binary"),
            format!("{id}.jpg")
        );
        assert_eq!(sanitized_cache_filename(id, "image/png"), format!("{id}.png"));
        assert_eq!(sanitized_cache_filename(id, "application/pdf"), format!("{id}.pdf"));
        assert_eq!(sanitized_cache_filename(id, "../../etc/passwd"), format!("{id}.bin"));
    }

    #[test]
    fn compute_file_digest_hashes_and_rewinds_without_reopen() {
        let dir = std::env::temp_dir().join(format!("magatzem-digest-test-{}", Uuid::now_v7()));
        fs::create_dir_all(&dir).unwrap();
        let file_path = dir.join("sample.webp");
        let payload = b"RIFF....WEBP-sample-payload";
        fs::write(&file_path, payload).unwrap();

        let mut file = File::open(&file_path).unwrap();
        let digest = compute_file_digest(&mut file).unwrap();
        assert_eq!(digest.byte_size, i64::try_from(payload.len()).unwrap());
        let expected = hex::encode(Sha256::digest(payload));
        assert_eq!(digest.sha256, expected);

        let mut reread = Vec::new();
        file.read_to_end(&mut reread).unwrap();
        assert_eq!(reread.as_slice(), payload);

        drop(file);
        let _ = fs::remove_dir_all(&dir);
    }
}
