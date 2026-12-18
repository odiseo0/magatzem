use rusqlite::{OptionalExtension, Row, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::db::{Storage, enum_from_sql, enum_to_sql, now_rfc3339_utc, parse_uuid};
use crate::error::{StorageError, StorageResult};

/// Purpose classification for locally queued or cached Garage media (`docs/database-schema.md` §2.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaPurpose {
    ItemPhoto,
    IncidentPhoto,
    Document,
}

/// Local lifecycle state for `media_cache_queue` (`docs/database-schema.md` §4.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaUploadStatus {
    LocalPending,
    Uploading,
    Confirmed,
    CachedOnly,
    Failed,
}

/// Input to register an offline captured photo or document in `media_cache_queue`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfflineMediaInput {
    pub media_id: Option<Uuid>,
    pub purpose: MediaPurpose,
    pub local_path: String,
    pub mime_type: String,
    pub byte_size: i64,
    pub sha256: String,
}

/// Persisted record from `media_cache_queue`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaCacheRecord {
    pub media_id: Uuid,
    pub purpose: MediaPurpose,
    pub local_path: String,
    pub mime_type: String,
    pub byte_size: i64,
    pub sha256: String,
    pub upload_status: MediaUploadStatus,
    pub last_error: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

impl Storage {
    /// Registers an offline media asset inside `BEGIN IMMEDIATE` with status `local_pending`.
    ///
    /// Uses `Uuid::now_v7()` when `media_id` is omitted.
    /// Source: https://docs.rs/uuid/1.29.3/uuid/struct.Uuid.html#method.now_v7
    pub fn enqueue_offline_media(
        &mut self,
        input: OfflineMediaInput,
    ) -> StorageResult<MediaCacheRecord> {
        let media_id = input.media_id.unwrap_or_else(Uuid::now_v7);
        validate_media_fields(
            media_id,
            &input.local_path,
            &input.mime_type,
            input.byte_size,
            &input.sha256,
        )?;

        let now = now_rfc3339_utc();
        let purpose_sql = enum_to_sql(&input.purpose)?;
        let status_sql = enum_to_sql(&MediaUploadStatus::LocalPending)?;

        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO media_cache_queue (
                media_id, purpose, local_path, mime_type, byte_size, sha256,
                upload_status, last_error, created_at, updated_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL, ?8, ?9)",
            params![
                media_id.to_string(),
                purpose_sql,
                input.local_path,
                input.mime_type,
                input.byte_size,
                input.sha256,
                status_sql,
                now,
                now,
            ],
        )?;
        tx.commit()?;

        Ok(MediaCacheRecord {
            media_id,
            purpose: input.purpose,
            local_path: input.local_path,
            mime_type: input.mime_type,
            byte_size: input.byte_size,
            sha256: input.sha256,
            upload_status: MediaUploadStatus::LocalPending,
            last_error: None,
            created_at: now.clone(),
            updated_at: now,
        })
    }

    /// Updates `upload_status` and optional `last_error` inside `BEGIN IMMEDIATE`.
    pub fn update_media_upload_status(
        &mut self,
        media_id: Uuid,
        status: MediaUploadStatus,
        last_error: Option<&str>,
    ) -> StorageResult<()> {
        if status == MediaUploadStatus::Failed {
            if last_error.is_none_or(|msg| msg.trim().is_empty()) {
                return Err(StorageError::InvalidInput {
                    message: "failed media upload status requires a non-empty last_error"
                        .to_string(),
                });
            }
        } else if last_error.is_some() {
            return Err(StorageError::InvalidInput {
                message: format!(
                    "last_error is only allowed when upload_status is failed, got {status:?}"
                ),
            });
        }

        let status_sql = enum_to_sql(&status)?;
        let now = now_rfc3339_utc();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let affected = tx.execute(
            "UPDATE media_cache_queue
             SET upload_status = ?2, last_error = ?3, updated_at = ?4
             WHERE media_id = ?1",
            params![media_id.to_string(), status_sql, last_error, now],
        )?;
        if affected == 0 {
            return Err(StorageError::NotFound {
                entity: "media_cache_queue",
                id: media_id.to_string(),
            });
        }
        tx.commit()?;
        Ok(())
    }

    /// Fetches a single entry from `media_cache_queue` by `media_id`.
    pub fn get_media_entry(&self, media_id: Uuid) -> StorageResult<Option<MediaCacheRecord>> {
        self.conn
            .query_row(
                "SELECT media_id, purpose, local_path, mime_type, byte_size, sha256,
                        upload_status, last_error, created_at, updated_at
                 FROM media_cache_queue
                 WHERE media_id = ?1",
                params![media_id.to_string()],
                map_media_row,
            )
            .optional()
            .map_err(StorageError::from)
            .and_then(|opt| opt.transpose())
    }

    /// Lists `media_cache_queue` rows matching `status` ordered chronologically.
    pub fn list_media_by_status(
        &self,
        status: MediaUploadStatus,
    ) -> StorageResult<Vec<MediaCacheRecord>> {
        let status_sql = enum_to_sql(&status)?;
        let mut stmt = self.conn.prepare(
            "SELECT media_id, purpose, local_path, mime_type, byte_size, sha256,
                    upload_status, last_error, created_at, updated_at
             FROM media_cache_queue
             WHERE upload_status = ?1
             ORDER BY created_at ASC, media_id ASC",
        )?;
        let rows = stmt.query_map(params![status_sql], map_media_row)?;
        let mut records = Vec::new();
        for row in rows {
            records.push(row??);
        }
        Ok(records)
    }

    /// Records a downloaded Garage asset in `media_cache_queue` with status `cached_only`.
    ///
    /// Rejects overwriting entries that still have unsynced upload state (`local_pending`,
    /// `uploading`, or `failed`).
    pub fn record_cached_media_download(
        &mut self,
        input: OfflineMediaInput,
    ) -> StorageResult<MediaCacheRecord> {
        let media_id = input.media_id.ok_or_else(|| StorageError::InvalidInput {
            message: "cached media download requires an explicit UUIDv7 media_id".to_string(),
        })?;
        validate_media_fields(
            media_id,
            &input.local_path,
            &input.mime_type,
            input.byte_size,
            &input.sha256,
        )?;

        let now = now_rfc3339_utc();
        let purpose_sql = enum_to_sql(&input.purpose)?;
        let id_str = media_id.to_string();

        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let existing: Option<(String, String)> = tx
            .query_row(
                "SELECT upload_status, created_at FROM media_cache_queue WHERE media_id = ?1",
                params![id_str],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;

        let (target_status, created_at) = if let Some((existing_status_raw, existing_created_at)) =
            existing
        {
            let existing_status: MediaUploadStatus =
                enum_from_sql("media_cache_queue.upload_status", &existing_status_raw)?;
            match existing_status {
                MediaUploadStatus::LocalPending
                | MediaUploadStatus::Uploading
                | MediaUploadStatus::Failed => {
                    return Err(StorageError::InvalidInput {
                        message: format!(
                            "cannot overwrite unsynced media {media_id} in status {existing_status:?}"
                        ),
                    });
                }
                MediaUploadStatus::Confirmed => (MediaUploadStatus::Confirmed, existing_created_at),
                MediaUploadStatus::CachedOnly => {
                    (MediaUploadStatus::CachedOnly, existing_created_at)
                }
            }
        } else {
            (MediaUploadStatus::CachedOnly, now.clone())
        };
        let status_sql = enum_to_sql(&target_status)?;

        tx.execute(
            "INSERT INTO media_cache_queue (
                media_id, purpose, local_path, mime_type, byte_size, sha256,
                upload_status, last_error, created_at, updated_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL, ?8, ?9)
            ON CONFLICT(media_id) DO UPDATE SET
                purpose = excluded.purpose,
                local_path = excluded.local_path,
                mime_type = excluded.mime_type,
                byte_size = excluded.byte_size,
                sha256 = excluded.sha256,
                upload_status = excluded.upload_status,
                last_error = NULL,
                updated_at = excluded.updated_at",
            params![
                id_str,
                purpose_sql,
                input.local_path,
                input.mime_type,
                input.byte_size,
                input.sha256,
                status_sql,
                created_at,
                now,
            ],
        )?;
        tx.commit()?;

        Ok(MediaCacheRecord {
            media_id,
            purpose: input.purpose,
            local_path: input.local_path,
            mime_type: input.mime_type,
            byte_size: input.byte_size,
            sha256: input.sha256,
            upload_status: target_status,
            last_error: None,
            created_at,
            updated_at: now,
        })
    }

    /// Requeues a `failed` upload back to `local_pending` and clears `last_error` inside `BEGIN IMMEDIATE`.
    pub fn requeue_failed_media(&mut self, media_id: Uuid) -> StorageResult<()> {
        let id_str = media_id.to_string();
        let now = now_rfc3339_utc();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let status_raw: Option<String> = tx
            .query_row(
                "SELECT upload_status FROM media_cache_queue WHERE media_id = ?1",
                params![id_str],
                |row| row.get(0),
            )
            .optional()?;
        let Some(status_raw) = status_raw else {
            return Err(StorageError::NotFound {
                entity: "media_cache_queue",
                id: id_str,
            });
        };
        let status: MediaUploadStatus =
            enum_from_sql("media_cache_queue.upload_status", &status_raw)?;
        if status != MediaUploadStatus::Failed {
            return Err(StorageError::InvalidInput {
                message: format!(
                    "only failed media can be requeued, got {status:?} for {media_id}"
                ),
            });
        }
        tx.execute(
            "UPDATE media_cache_queue
             SET upload_status = 'local_pending', last_error = NULL, updated_at = ?2
             WHERE media_id = ?1",
            params![id_str, now],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Removes older `cached_only` entries beyond `max_keep` and returns the evicted records.
    ///
    /// Never deletes `local_pending`, `uploading`, `confirmed`, or `failed` records.
    pub fn purge_cached_only_media(
        &mut self,
        max_keep: usize,
    ) -> StorageResult<Vec<MediaCacheRecord>> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let cached = {
            let mut stmt = tx.prepare(
                "SELECT media_id, purpose, local_path, mime_type, byte_size, sha256,
                        upload_status, last_error, created_at, updated_at
                 FROM media_cache_queue
                 WHERE upload_status = 'cached_only'
                 ORDER BY updated_at DESC, media_id DESC",
            )?;
            let rows = stmt.query_map([], map_media_row)?;
            let mut all = Vec::new();
            for row in rows {
                all.push(row??);
            }
            all
        };

        if cached.len() <= max_keep {
            return Ok(Vec::new());
        }

        let evicted = cached[max_keep..].to_vec();
        for rec in &evicted {
            tx.execute(
                "DELETE FROM media_cache_queue WHERE media_id = ?1 AND upload_status = 'cached_only'",
                params![rec.media_id.to_string()],
            )?;
        }
        tx.commit()?;
        Ok(evicted)
    }

    /// Claims up to `limit` `local_pending` rows ordered FIFO, transitioning them to `uploading`
    /// atomically inside `BEGIN IMMEDIATE` before any file hashing or Garage network call.
    pub fn claim_pending_media_batch(
        &mut self,
        limit: usize,
    ) -> StorageResult<Vec<MediaCacheRecord>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let now = now_rfc3339_utc();
        let uploading_sql = enum_to_sql(&MediaUploadStatus::Uploading)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut candidates = {
            let mut stmt = tx.prepare(
                "SELECT media_id, purpose, local_path, mime_type, byte_size, sha256,
                        upload_status, last_error, created_at, updated_at
                 FROM media_cache_queue
                 WHERE upload_status = 'local_pending'
                 ORDER BY created_at ASC, media_id ASC
                 LIMIT ?1",
            )?;
            let rows = stmt.query_map(params![i64::try_from(limit).unwrap_or(i64::MAX)], map_media_row)?;
            let mut list = Vec::new();
            for row in rows {
                list.push(row??);
            }
            list
        };
        for rec in &mut candidates {
            tx.execute(
                "UPDATE media_cache_queue
                 SET upload_status = ?2, last_error = NULL, updated_at = ?3
                 WHERE media_id = ?1",
                params![rec.media_id.to_string(), uploading_sql, now],
            )?;
            rec.upload_status = MediaUploadStatus::Uploading;
            rec.last_error = None;
            rec.updated_at = now.clone();
        }
        tx.commit()?;
        Ok(candidates)
    }

    /// Releases an interrupted `uploading` entry back to `local_pending` inside `BEGIN IMMEDIATE`.
    pub fn release_uploading_media(&mut self, media_id: Uuid) -> StorageResult<bool> {
        Ok(self.release_uploading_media_batch(&[media_id])? > 0)
    }

    /// Releases multiple interrupted `uploading` entries back to `local_pending` inside one
    /// `BEGIN IMMEDIATE` transaction.
    pub fn release_uploading_media_batch(&mut self, media_ids: &[Uuid]) -> StorageResult<usize> {
        if media_ids.is_empty() {
            return Ok(0);
        }
        let now = now_rfc3339_utc();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut released = 0_usize;
        for media_id in media_ids {
            released += tx.execute(
                "UPDATE media_cache_queue
                 SET upload_status = 'local_pending', last_error = NULL, updated_at = ?2
                 WHERE media_id = ?1 AND upload_status = 'uploading'",
                params![media_id.to_string(), now],
            )?;
        }
        tx.commit()?;
        Ok(released)
    }
}

fn validate_media_fields(
    media_id: Uuid,
    local_path: &str,
    mime_type: &str,
    byte_size: i64,
    sha256: &str,
) -> StorageResult<()> {
    if media_id.get_version_num() != 7 {
        return Err(StorageError::InvalidInput {
            message: format!("media_id {media_id} must be UUIDv7"),
        });
    }
    if local_path.trim().is_empty() {
        return Err(StorageError::InvalidInput {
            message: "local_path must not be empty".to_string(),
        });
    }
    if mime_type.trim().is_empty() {
        return Err(StorageError::InvalidInput {
            message: "mime_type must not be empty".to_string(),
        });
    }
    if byte_size <= 0 {
        return Err(StorageError::InvalidInput {
            message: format!("byte_size must be > 0, got {byte_size}"),
        });
    }
    if !is_valid_sha256_hex(sha256) {
        return Err(StorageError::InvalidInput {
            message: "sha256 must be 64 lowercase hexadecimal characters".to_string(),
        });
    }
    Ok(())
}

pub(crate) fn map_media_row(row: &Row<'_>) -> rusqlite::Result<StorageResult<MediaCacheRecord>> {
    let media_id_raw: String = row.get(0)?;
    let purpose_raw: String = row.get(1)?;
    let local_path: String = row.get(2)?;
    let mime_type: String = row.get(3)?;
    let byte_size: i64 = row.get(4)?;
    let sha256: String = row.get(5)?;
    let upload_status_raw: String = row.get(6)?;
    let last_error: Option<String> = row.get(7)?;
    let created_at: String = row.get(8)?;
    let updated_at: String = row.get(9)?;

    Ok((|| {
        let media_id = parse_uuid("media_cache_queue.media_id", &media_id_raw)?;
        let purpose = enum_from_sql("media_cache_queue.purpose", &purpose_raw)?;
        let upload_status = enum_from_sql("media_cache_queue.upload_status", &upload_status_raw)?;
        Ok(MediaCacheRecord {
            media_id,
            purpose,
            local_path,
            mime_type,
            byte_size,
            sha256,
            upload_status,
            last_error,
            created_at,
            updated_at,
        })
    })())
}

fn is_valid_sha256_hex(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid_sha256() -> String {
        "a".repeat(64)
    }

    #[test]
    fn offline_media_enqueue_and_status_transitions() {
        let mut storage = Storage::open_in_memory().unwrap();
        let record = storage
            .enqueue_offline_media(OfflineMediaInput {
                media_id: None,
                purpose: MediaPurpose::IncidentPhoto,
                local_path: "cache/media/incident-1.webp".to_string(),
                mime_type: "image/webp".to_string(),
                byte_size: 42_100,
                sha256: valid_sha256(),
            })
            .unwrap();

        assert_eq!(record.media_id.get_version_num(), 7);
        assert_eq!(record.upload_status, MediaUploadStatus::LocalPending);

        storage
            .update_media_upload_status(
                record.media_id,
                MediaUploadStatus::Failed,
                Some("timeout uploading to Garage presigned URL"),
            )
            .unwrap();

        let failed = storage
            .list_media_by_status(MediaUploadStatus::Failed)
            .unwrap();
        assert_eq!(failed.len(), 1);
        assert_eq!(
            failed[0].last_error.as_deref(),
            Some("timeout uploading to Garage presigned URL")
        );

        // Non-failed status must reject a non-null last_error.
        let non_failed_err = storage
            .update_media_upload_status(
                record.media_id,
                MediaUploadStatus::Confirmed,
                Some("stale error"),
            )
            .unwrap_err();
        assert!(matches!(non_failed_err, StorageError::InvalidInput { .. }));

        // Transitioning Failed -> Confirmed with last_error: None succeeds and clears last_error.
        storage
            .update_media_upload_status(record.media_id, MediaUploadStatus::Confirmed, None)
            .unwrap();
        let confirmed = storage.get_media_entry(record.media_id).unwrap().unwrap();
        assert_eq!(confirmed.upload_status, MediaUploadStatus::Confirmed);
        assert_eq!(confirmed.last_error, None);
    }

    #[test]
    fn rejects_invalid_media_inputs_and_missing_updates() {
        let mut storage = Storage::open_in_memory().unwrap();
        let err = storage
            .enqueue_offline_media(OfflineMediaInput {
                media_id: Some(Uuid::nil()),
                purpose: MediaPurpose::ItemPhoto,
                local_path: "cache/a.webp".to_string(),
                mime_type: "image/webp".to_string(),
                byte_size: 10,
                sha256: valid_sha256(),
            })
            .unwrap_err();
        assert!(matches!(err, StorageError::InvalidInput { .. }));

        let bad_sha = storage
            .enqueue_offline_media(OfflineMediaInput {
                media_id: None,
                purpose: MediaPurpose::ItemPhoto,
                local_path: "cache/a.webp".to_string(),
                mime_type: "image/webp".to_string(),
                byte_size: 10,
                sha256: "not-hex".to_string(),
            })
            .unwrap_err();
        assert!(matches!(bad_sha, StorageError::InvalidInput { .. }));

        let missing = storage
            .update_media_upload_status(Uuid::now_v7(), MediaUploadStatus::Confirmed, None)
            .unwrap_err();
        assert!(matches!(missing, StorageError::NotFound { .. }));
    }

    #[test]
    fn claim_pending_media_batch_and_release_uploading_media_preserve_fifo() {
        let mut storage = Storage::open_in_memory().unwrap();
        let first = storage
            .enqueue_offline_media(OfflineMediaInput {
                media_id: None,
                purpose: MediaPurpose::IncidentPhoto,
                local_path: "cache/1.webp".to_string(),
                mime_type: "image/webp".to_string(),
                byte_size: 100,
                sha256: valid_sha256(),
            })
            .unwrap();
        let second = storage
            .enqueue_offline_media(OfflineMediaInput {
                media_id: None,
                purpose: MediaPurpose::ItemPhoto,
                local_path: "cache/2.webp".to_string(),
                mime_type: "image/webp".to_string(),
                byte_size: 200,
                sha256: valid_sha256(),
            })
            .unwrap();

        assert!(storage.claim_pending_media_batch(0).unwrap().is_empty());
        let claimed = storage.claim_pending_media_batch(1).unwrap();
        assert_eq!(claimed.len(), 1);
        assert_eq!(claimed[0].media_id, first.media_id);
        assert_eq!(claimed[0].upload_status, MediaUploadStatus::Uploading);

        assert!(storage.release_uploading_media(first.media_id).unwrap());
        assert!(!storage.release_uploading_media(first.media_id).unwrap());

        let claimed_all = storage.claim_pending_media_batch(5).unwrap();
        assert_eq!(claimed_all.len(), 2);
        assert_eq!(claimed_all[0].media_id, first.media_id);
        assert_eq!(claimed_all[1].media_id, second.media_id);
    }
}
