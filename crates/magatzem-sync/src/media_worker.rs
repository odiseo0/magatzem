//! Background processor for `media_cache_queue` coordinating SQLite claims/status updates
//! outside `Mutex<Storage>` during Garage S3 network and file I/O.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use magatzem_storage::{
    MediaCacheRecord, MediaPurpose, MediaUploadStatus, OfflineMediaInput, Storage,
};
use uuid::Uuid;

use crate::error::{SyncError, SyncResult, lock_storage};
use crate::http_client::truncate_error_snippet;
use crate::media_client::{GarageMediaClient, MediaUploadTask};
use crate::sse::StopSignal;

const MAX_MEDIA_ERROR_LEN: usize = 512;
const MAX_MEDIA_DRAIN_ROUNDS: usize = 64;

/// Tuning parameters for [`MediaQueueWorker`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MediaWorkerConfig {
    pub batch_size: usize,
    pub max_transient_retries: u32,
    pub retry_backoff: Duration,
}

impl Default for MediaWorkerConfig {
    fn default() -> Self {
        Self {
            batch_size: 8,
            max_transient_retries: 1,
            retry_backoff: Duration::from_millis(250),
        }
    }
}

/// Summary counts returned by [`MediaQueueWorker::drain_pending_uploads`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MediaDrainReport {
    pub confirmed: usize,
    pub failed: usize,
    pub deferred_transient: usize,
}

/// Orchestrates `media_cache_queue` uploads (`presign-upload` -> Garage `PUT` -> `confirm`),
/// cached downloads, and safe cache pruning without ever holding `Mutex<Storage>` across I/O.
#[derive(Debug, Clone)]
pub struct MediaQueueWorker {
    client: GarageMediaClient,
    cache_dir: PathBuf,
    config: MediaWorkerConfig,
}

enum UploadAttemptOutcome {
    Confirmed,
    Stopped,
    Failed(SyncError),
}

struct ClaimedBatchGuard<'a> {
    storage: &'a Mutex<Storage>,
    ids: Vec<Uuid>,
    next_index: usize,
    armed: bool,
}

impl<'a> ClaimedBatchGuard<'a> {
    fn new(storage: &'a Mutex<Storage>, claimed: &[MediaCacheRecord]) -> Self {
        Self {
            storage,
            ids: claimed.iter().map(|rec| rec.media_id).collect(),
            next_index: 0,
            armed: true,
        }
    }

    fn advance(&mut self) {
        self.next_index = self.next_index.saturating_add(1);
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for ClaimedBatchGuard<'_> {
    fn drop(&mut self) {
        if self.armed
            && self.next_index < self.ids.len()
            && let Ok(mut db) = self.storage.lock()
        {
            let _ = db.release_uploading_media_batch(&self.ids[self.next_index..]);
        }
    }
}

impl MediaQueueWorker {
    /// Creates a [`MediaQueueWorker`] using `cache_dir` for local downloads and pruning.
    #[must_use]
    pub fn new(client: GarageMediaClient, cache_dir: PathBuf, config: MediaWorkerConfig) -> Self {
        Self {
            client,
            cache_dir,
            config,
        }
    }

    /// Returns the configured local `media_cache/` root directory.
    #[must_use]
    pub fn cache_dir(&self) -> &Path {
        &self.cache_dir
    }

    /// Drains queued `local_pending` rows across bounded batches outside `Mutex<Storage>`.
    ///
    /// Confirmed entries unblock any waiting `sync_outbox` rows referencing `media_id` in
    /// `depends_on_json`. Transient transport errors or cooperative stop release remaining
    /// `uploading` entries back to `local_pending`.
    pub fn drain_pending_uploads(
        &self,
        storage: &Mutex<Storage>,
        workspace_id: Uuid,
        stop: Option<&StopSignal>,
    ) -> SyncResult<MediaDrainReport> {
        let mut report = MediaDrainReport::default();
        if self.config.batch_size == 0 {
            return Ok(report);
        }

        for _round in 0..MAX_MEDIA_DRAIN_ROUNDS {
            if stop.is_some_and(StopSignal::is_stopped) {
                break;
            }
            let claimed = {
                let mut db = lock_storage(storage)?;
                db.claim_pending_media_batch(self.config.batch_size)?
            };
            if claimed.is_empty() {
                break;
            }

            let mut guard = ClaimedBatchGuard::new(storage, &claimed);
            let mut stop_or_deferred = false;
            for (idx, record) in claimed.iter().enumerate() {
                if stop.is_some_and(StopSignal::is_stopped) {
                    release_remaining(storage, &claimed[idx..])?;
                    guard.disarm();
                    report.deferred_transient += claimed.len() - idx;
                    stop_or_deferred = true;
                    break;
                }

                let task = MediaUploadTask {
                    workspace_id,
                    media_id: record.media_id,
                    purpose: record.purpose,
                    local_path: PathBuf::from(&record.local_path),
                    mime_type: record.mime_type.clone(),
                    expected_byte_size: record.byte_size,
                    expected_sha256: record.sha256.clone(),
                };

                match self.upload_with_bounded_retry(&task, stop) {
                    UploadAttemptOutcome::Confirmed => {
                        let mut db = lock_storage(storage)?;
                        db.update_media_upload_status(
                            record.media_id,
                            MediaUploadStatus::Confirmed,
                            None,
                        )?;
                        guard.advance();
                        report.confirmed += 1;
                    }
                    UploadAttemptOutcome::Stopped => {
                        release_remaining(storage, &claimed[idx..])?;
                        guard.disarm();
                        report.deferred_transient += claimed.len() - idx;
                        stop_or_deferred = true;
                        break;
                    }
                    UploadAttemptOutcome::Failed(err) if err.is_auth_failure() => {
                        release_remaining(storage, &claimed[idx..])?;
                        guard.disarm();
                        return Err(err);
                    }
                    UploadAttemptOutcome::Failed(SyncError::Transport { .. }) => {
                        release_remaining(storage, &claimed[idx..])?;
                        guard.disarm();
                        report.deferred_transient += claimed.len() - idx;
                        stop_or_deferred = true;
                        break;
                    }
                    UploadAttemptOutcome::Failed(err) => {
                        let msg = format_media_error(&err);
                        let mut db = lock_storage(storage)?;
                        db.update_media_upload_status(
                            record.media_id,
                            MediaUploadStatus::Failed,
                            Some(&msg),
                        )?;
                        guard.advance();
                        report.failed += 1;
                    }
                }
            }
            guard.disarm();

            if stop_or_deferred || claimed.len() < self.config.batch_size {
                break;
            }
        }

        Ok(report)
    }

    /// Ensures `media_id` is present on disk, returning the local record on cache hit or
    /// downloading atomically via `presign-download` and recording `cached_only` (preserving
    /// `confirmed` if already uploaded).
    pub fn ensure_cached_download(
        &self,
        storage: &Mutex<Storage>,
        workspace_id: Uuid,
        media_id: Uuid,
        purpose: MediaPurpose,
        mime_type_hint: Option<&str>,
    ) -> SyncResult<MediaCacheRecord> {
        if media_id.get_version_num() != 7 {
            return Err(SyncError::InvalidInput {
                message: format!("media_id {media_id} must be UUIDv7"),
            });
        }
        let existing = {
            let db = lock_storage(storage)?;
            db.get_media_entry(media_id)?
        };

        let (expected_sha, expected_size) = if let Some(entry) = existing {
            let cache_intact = fs::metadata(&entry.local_path).is_ok_and(|meta| {
                meta.is_file()
                    && u64::try_from(entry.byte_size).is_ok_and(|expected| meta.len() == expected)
            });
            if cache_intact {
                return Ok(entry);
            }
            if matches!(
                entry.upload_status,
                MediaUploadStatus::LocalPending
                    | MediaUploadStatus::Uploading
                    | MediaUploadStatus::Failed
            ) {
                return Err(SyncError::InvalidInput {
                    message: format!(
                        "cannot overwrite unsynced media {media_id} in status {:?} while local file is missing or size-mismatched",
                        entry.upload_status
                    ),
                });
            }
            (Some(entry.sha256), Some(entry.byte_size))
        } else {
            (None, None)
        };

        let downloaded = self.client.download_to_cache(
            workspace_id,
            media_id,
            &self.cache_dir,
            mime_type_hint,
            expected_sha.as_deref(),
            expected_size,
        )?;

        let mut db = lock_storage(storage)?;
        match db.record_cached_media_download(OfflineMediaInput {
            media_id: Some(downloaded.media_id),
            purpose,
            local_path: downloaded.local_path.to_string_lossy().into_owned(),
            mime_type: downloaded.mime_type,
            byte_size: downloaded.byte_size,
            sha256: downloaded.sha256,
        }) {
            Ok(record) => Ok(record),
            Err(err) => {
                let _ = fs::remove_file(&downloaded.local_path);
                Err(err.into())
            }
        }
    }

    /// Evicts older `cached_only` entries beyond `max_keep` and removes only files inside
    /// `self.cache_dir`, leaving `local_pending`, `uploading`, `confirmed`, and `failed` untouched.
    pub fn purge_cached_media(&self, storage: &Mutex<Storage>, max_keep: usize) -> SyncResult<usize> {
        let evicted = {
            let mut db = lock_storage(storage)?;
            db.purge_cached_only_media(max_keep)?
        };
        if evicted.is_empty() {
            return Ok(0);
        }

        let Ok(canon_root) = fs::canonicalize(&self.cache_dir) else {
            return Ok(evicted.len());
        };
        for record in &evicted {
            let path = Path::new(&record.local_path);
            if let Ok(canon_file) = fs::canonicalize(path)
                && canon_file != canon_root
                && canon_file.starts_with(&canon_root)
                && canon_file.is_file()
            {
                let _ = fs::remove_file(&canon_file);
            }
        }
        Ok(evicted.len())
    }

    fn upload_with_bounded_retry(
        &self,
        task: &MediaUploadTask,
        stop: Option<&StopSignal>,
    ) -> UploadAttemptOutcome {
        let mut attempts = 0_u32;
        loop {
            match self.client.upload_and_confirm(task) {
                Ok(_) => return UploadAttemptOutcome::Confirmed,
                Err(err) => {
                    let is_server_transient = matches!(
                        err,
                        SyncError::Api { status, .. } if status == 429 || status >= 500
                    );
                    if !is_server_transient || attempts >= self.config.max_transient_retries {
                        return UploadAttemptOutcome::Failed(err);
                    }
                    attempts = attempts.saturating_add(1);
                    if !self.config.retry_backoff.is_zero() {
                        if let Some(signal) = stop {
                            if signal.wait_interruptible(self.config.retry_backoff) {
                                return UploadAttemptOutcome::Stopped;
                            }
                        } else {
                            std::thread::sleep(self.config.retry_backoff);
                        }
                    }
                    if stop.is_some_and(StopSignal::is_stopped) {
                        return UploadAttemptOutcome::Stopped;
                    }
                }
            }
        }
    }
}

fn release_remaining(storage: &Mutex<Storage>, records: &[MediaCacheRecord]) -> SyncResult<()> {
    if records.is_empty() {
        return Ok(());
    }
    let ids: Vec<Uuid> = records.iter().map(|rec| rec.media_id).collect();
    let mut db = lock_storage(storage)?;
    db.release_uploading_media_batch(&ids)?;
    Ok(())
}

fn format_media_error(err: &SyncError) -> String {
    let raw = err.to_string();
    let snippet = truncate_error_snippet(&raw, MAX_MEDIA_ERROR_LEN);
    if snippet.is_empty() {
        "media upload failed".to_string()
    } else {
        snippet
    }
}
