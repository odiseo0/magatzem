use std::path::Path;

use chrono::{SecondsFormat, Utc};
use magatzem_core::{MAX_BASE_QTY, WorkspacePermissions};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Serialize, de::DeserializeOwned};
use uuid::Uuid;

use crate::error::{StorageError, StorageResult};
use crate::migrations::apply_migrations;

/// Key in `local_meta` storing the persistent client device UUIDv7 (`X-Device-Id`).
pub const META_DEVICE_ID: &str = "device_id";
/// Key in `local_meta` storing the latest processed SSE `id:` cursor (`Last-Event-ID`).
pub const META_LAST_SSE_EVENT_ID: &str = "last_sse_event_id";
/// Key in `local_meta` binding this SQLite store to a single authoritative remote workspace.
pub const META_BOUND_WORKSPACE_ID: &str = "bound_workspace_id";
/// Key in `local_meta` storing the user's preferred table page size (`20`, `50`, or `100`).
pub const META_TABLE_PAGE_SIZE: &str = "table_page_size";

const BUSY_TIMEOUT_MS: i64 = 5000;
// SQLite maps `synchronous = NORMAL` to integer code `1` in PRAGMA synchronous queries.
const SYNCHRONOUS_NORMAL_CODE: i64 = 1;

/// Verified connection PRAGMA state for `magatzem-storage`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PragmaStatus {
    pub journal_mode: String,
    pub foreign_keys: bool,
    pub synchronous: i64,
    pub busy_timeout_ms: i64,
}

/// Local-first SQLite storage handle configured with WAL, foreign keys, and schema migrations.
#[derive(Debug)]
pub struct Storage {
    pub(crate) conn: Connection,
}

impl Storage {
    /// Opens (or creates) a file-backed SQLite database with WAL + `foreign_keys = ON` and v1 migrations.
    pub fn open(path: impl AsRef<Path>) -> StorageResult<Self> {
        let path = path.as_ref();
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        let mut conn = Connection::open(path)?;
        configure_connection(&conn, true)?;
        apply_migrations(&mut conn)?;
        Ok(Self { conn })
    }

    /// Opens an isolated in-memory SQLite database with required PRAGMAs and v1 migrations.
    pub fn open_in_memory() -> StorageResult<Self> {
        let mut conn = Connection::open_in_memory()?;
        configure_connection(&conn, false)?;
        apply_migrations(&mut conn)?;
        Ok(Self { conn })
    }

    /// Reads the active PRAGMA configuration directly from SQLite for diagnostics and verification.
    pub fn pragma_status(&self) -> StorageResult<PragmaStatus> {
        read_pragma_status(&self.conn)
    }

    /// Returns the highest applied migration version from `schema_migrations`.
    pub fn schema_version(&self) -> StorageResult<i64> {
        let version: Option<i64> = self
            .conn
            .query_row("SELECT MAX(version) FROM schema_migrations", [], |row| row.get(0))
            .optional()?
            .flatten();
        Ok(version.unwrap_or(0))
    }

    /// Reads a non-secret client metadata value from `local_meta`.
    pub fn get_local_meta(&self, key: &str) -> StorageResult<Option<String>> {
        self.conn
            .query_row(
                "SELECT value FROM local_meta WHERE key = ?1",
                params![key],
                |row| row.get(0),
            )
            .optional()
            .map_err(StorageError::from)
    }

    /// Persists a mutable non-secret client metadata value in `local_meta` inside `BEGIN IMMEDIATE`.
    pub fn set_local_meta(&mut self, key: &str, value: &str) -> StorageResult<()> {
        validate_mutable_meta_key(key)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO local_meta (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Deletes a mutable metadata entry from `local_meta` inside `BEGIN IMMEDIATE`.
    pub fn delete_local_meta(&mut self, key: &str) -> StorageResult<()> {
        validate_mutable_meta_key(key)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute("DELETE FROM local_meta WHERE key = ?1", params![key])?;
        tx.commit()?;
        Ok(())
    }

    /// Returns the persistent client `X-Device-Id`, generating and storing a UUIDv7 on first call.
    pub fn get_or_create_device_id(&mut self) -> StorageResult<Uuid> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some(raw) = tx
            .query_row(
                "SELECT value FROM local_meta WHERE key = ?1",
                params![META_DEVICE_ID],
                |row| row.get::<_, String>(0),
            )
            .optional()?
        {
            return parse_uuid("local_meta.device_id", &raw);
        }
        let device_id = Uuid::now_v7();
        tx.execute(
            "INSERT INTO local_meta (key, value) VALUES (?1, ?2)",
            params![META_DEVICE_ID, device_id.to_string()],
        )?;
        tx.commit()?;
        Ok(device_id)
    }

    /// Returns the bound remote `workspace_id`, if this store has been bound to a remote workspace.
    pub fn bound_workspace_id(&self) -> StorageResult<Option<Uuid>> {
        self.get_local_meta(META_BOUND_WORKSPACE_ID)?
            .as_deref()
            .map(|raw| parse_uuid("local_meta.bound_workspace_id", raw))
            .transpose()
    }

    /// Binds this local SQLite store to a single remote `workspace_id`, rejecting cross-workspace
    /// switching when already bound to a different workspace or when outbox operations belong to
    /// another workspace.
    pub fn bind_workspace(&mut self, workspace_id: Uuid) -> StorageResult<()> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some(existing_raw) = tx
            .query_row(
                "SELECT value FROM local_meta WHERE key = ?1",
                params![META_BOUND_WORKSPACE_ID],
                |row| row.get::<_, String>(0),
            )
            .optional()?
        {
            let existing = parse_uuid("local_meta.bound_workspace_id", &existing_raw)?;
            if existing != workspace_id {
                return Err(StorageError::WorkspaceMismatch {
                    expected: existing,
                    actual: workspace_id,
                });
            }
            return Ok(());
        }

        // If any other workspace is already projected locally, refuse binding to a different workspace.
        if let Some(prev_raw) = tx
            .query_row(
                "SELECT workspace_id FROM workspace_context_view WHERE workspace_id <> ?1 LIMIT 1",
                params![workspace_id.to_string()],
                |row| row.get::<_, String>(0),
            )
            .optional()?
        {
            let prev = parse_uuid("workspace_context_view.workspace_id", &prev_raw)?;
            return Err(StorageError::WorkspaceMismatch {
                expected: prev,
                actual: workspace_id,
            });
        }

        tx.execute(
            "INSERT INTO local_meta (key, value) VALUES (?1, ?2)",
            params![META_BOUND_WORKSPACE_ID, workspace_id.to_string()],
        )?;
        tx.commit()?;
        Ok(())
    }
}

fn validate_mutable_meta_key(key: &str) -> StorageResult<()> {
    match key {
        META_LAST_SSE_EVENT_ID | META_TABLE_PAGE_SIZE => Ok(()),
        META_DEVICE_ID | META_BOUND_WORKSPACE_ID => Err(StorageError::InvalidInput {
            message: format!(
                "local_meta key '{key}' is managed exclusively by dedicated storage helpers"
            ),
        }),
        _ => Err(StorageError::InvalidInput {
            message: format!(
                "local_meta key '{key}' is not in the non-secret allowlist (device_id, last_sse_event_id, bound_workspace_id, table_page_size)"
            ),
        }),
    }
}

pub(crate) fn check_bound_workspace_in_tx(
    conn: &Connection,
    workspace_id: Uuid,
) -> StorageResult<()> {
    if let Some(raw) = conn
        .query_row(
            "SELECT value FROM local_meta WHERE key = ?1",
            params![META_BOUND_WORKSPACE_ID],
            |row| row.get::<_, String>(0),
        )
        .optional()?
    {
        let bound = parse_uuid("local_meta.bound_workspace_id", &raw)?;
        if bound != workspace_id {
            return Err(StorageError::WorkspaceMismatch {
                expected: bound,
                actual: workspace_id,
            });
        }
    }
    Ok(())
}

/// Configures and verifies required SQLite PRAGMAs on every opened connection.
///
/// Sources:
/// - https://docs.rs/rusqlite/0.44.0/rusqlite/struct.Connection.html#method.pragma_update_and_check
/// - https://www.sqlite.org/wal.html
fn configure_connection(conn: &Connection, is_file_backed: bool) -> StorageResult<()> {
    conn.pragma_update(None, "busy_timeout", BUSY_TIMEOUT_MS)?;

    let journal_mode: String = if is_file_backed {
        set_wal_journal_mode(conn)?
    } else {
        conn.pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get(0))?
    };
    if is_file_backed {
        if !journal_mode.eq_ignore_ascii_case("wal") {
            return Err(StorageError::InvalidPragma {
                pragma: "journal_mode",
                expected: "wal",
                actual: journal_mode,
            });
        }
    } else if !journal_mode.eq_ignore_ascii_case("wal")
        && !journal_mode.eq_ignore_ascii_case("memory")
    {
        return Err(StorageError::InvalidPragma {
            pragma: "journal_mode",
            expected: "memory or wal",
            actual: journal_mode,
        });
    }

    conn.pragma_update(None, "foreign_keys", "ON")?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;

    let status = read_pragma_status(conn)?;
    if !status.foreign_keys {
        return Err(StorageError::InvalidPragma {
            pragma: "foreign_keys",
            expected: "1",
            actual: "0".to_string(),
        });
    }
    if status.synchronous != SYNCHRONOUS_NORMAL_CODE {
        return Err(StorageError::InvalidPragma {
            pragma: "synchronous",
            expected: "1 (NORMAL)",
            actual: status.synchronous.to_string(),
        });
    }
    if status.busy_timeout_ms != BUSY_TIMEOUT_MS {
        return Err(StorageError::InvalidPragma {
            pragma: "busy_timeout",
            expected: "5000",
            actual: status.busy_timeout_ms.to_string(),
        });
    }

    Ok(())
}

/// Switches a file-backed SQLite database to WAL mode, retrying transient `SQLITE_BUSY` /
/// `SQLITE_LOCKED` errors when multiple connections call `Storage::open` on a newly created
/// file at once (SQLite may bypass `busy_timeout` during the initial `DELETE -> WAL` handshake).
fn set_wal_journal_mode(conn: &Connection) -> StorageResult<String> {
    const MAX_WAL_SWITCH_ATTEMPTS: usize = 40;
    const RETRY_DELAY_MS: u64 = 25;

    for attempt in 0..MAX_WAL_SWITCH_ATTEMPTS {
        let mode_res = match conn
            .pragma_query_value(None, "journal_mode", |row| row.get::<_, String>(0))
        {
            Ok(current) if current.eq_ignore_ascii_case("wal") => Ok(current),
            Ok(_) => conn.pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get(0)),
            Err(err) => Err(err),
        };
        match mode_res {
            Ok(mode) => return Ok(mode),
            Err(rusqlite::Error::SqliteFailure(err, _))
                if matches!(
                    err.code,
                    rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked
                ) && attempt + 1 < MAX_WAL_SWITCH_ATTEMPTS =>
            {
                std::thread::sleep(std::time::Duration::from_millis(RETRY_DELAY_MS));
            }
            Err(err) => return Err(err.into()),
        }
    }

    conn.pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get(0))
        .map_err(StorageError::from)
}

fn read_pragma_status(conn: &Connection) -> StorageResult<PragmaStatus> {
    let journal_mode: String = conn.pragma_query_value(None, "journal_mode", |row| row.get(0))?;
    let fk: i64 = conn.pragma_query_value(None, "foreign_keys", |row| row.get(0))?;
    let synchronous: i64 = conn.pragma_query_value(None, "synchronous", |row| row.get(0))?;
    let busy_timeout_ms: i64 = conn.pragma_query_value(None, "busy_timeout", |row| row.get(0))?;

    Ok(PragmaStatus {
        journal_mode,
        foreign_keys: fk == 1,
        synchronous,
        busy_timeout_ms,
    })
}

/// Converts any serde string enum to its canonical SQL text representation.
pub(crate) fn enum_to_sql<T: Serialize>(value: &T) -> StorageResult<String> {
    match serde_json::to_value(value)? {
        serde_json::Value::String(text) => Ok(text),
        other => Err(StorageError::InvalidInput {
            message: format!("expected string enum serialization, got {other}"),
        }),
    }
}

/// Parses a canonical SQL text value back into a serde string enum.
pub(crate) fn enum_from_sql<T: DeserializeOwned>(
    context: &'static str,
    raw: &str,
) -> StorageResult<T> {
    serde_json::from_value(serde_json::Value::String(raw.to_owned())).map_err(|err| {
        StorageError::InvalidStoredData {
            context,
            detail: format!("value '{raw}': {err}"),
        }
    })
}

/// Parses a UUID string stored in SQLite with contextual error reporting.
pub(crate) fn parse_uuid(context: &'static str, raw: &str) -> StorageResult<Uuid> {
    Uuid::parse_str(raw).map_err(|err| StorageError::InvalidStoredData {
        context,
        detail: err.to_string(),
    })
}

/// Validates and converts an `i64` quantity into `0..=MAX_BASE_QTY`.
pub(crate) fn parse_base_qty(context: &'static str, value: i64) -> StorageResult<u32> {
    if value < 0 || value > i64::from(MAX_BASE_QTY) {
        return Err(StorageError::InvalidStoredData {
            context,
            detail: format!("out-of-range quantity {value}"),
        });
    }
    Ok(u32::try_from(value).expect("validated range 0..=MAX_BASE_QTY"))
}

/// Returns current UTC timestamp formatted with fixed-width 6 fractional digits (`Z`)
/// so SQLite `TEXT` `ORDER BY` matches chronological order.
///
/// Source: https://docs.rs/chrono/0.4.46/chrono/struct.DateTime.html#method.to_rfc3339_opts
pub(crate) fn now_rfc3339_utc() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true)
}

/// Folds `accepted_qty + pending_delta`, clamping `< 0` to `0` for display and rejecting `> MAX_BASE_QTY`.
pub(crate) fn fold_qty_u32(
    item_id: Uuid,
    location_id: Uuid,
    accepted_qty: u32,
    pending_delta: i64,
) -> StorageResult<u32> {
    let folded_i64 = i64::from(accepted_qty)
        .checked_add(pending_delta)
        .ok_or(StorageError::QuantityOverflow {
            item_id,
            location_id,
            resulting_qty: i64::MAX,
        })?;
    if folded_i64 <= 0 {
        Ok(0)
    } else if folded_i64 > i64::from(MAX_BASE_QTY) {
        Err(StorageError::QuantityOverflow {
            item_id,
            location_id,
            resulting_qty: folded_i64,
        })
    } else {
        Ok(u32::try_from(folded_i64).expect("validated range 0..=MAX_BASE_QTY"))
    }
}

/// Loads synced RBAC permissions for `workspace_id` from `workspace_context_view`.
pub(crate) fn load_workspace_permissions(
    conn: &Connection,
    workspace_id: Uuid,
) -> StorageResult<WorkspacePermissions> {
    let permissions_raw: String = conn
        .query_row(
            "SELECT permissions_json FROM workspace_context_view WHERE workspace_id = ?1",
            params![workspace_id.to_string()],
            |row| row.get(0),
        )
        .optional()?
        .ok_or_else(|| StorageError::NotFound {
            entity: "workspace_context_view",
            id: workspace_id.to_string(),
        })?;

    serde_json::from_str(&permissions_raw).map_err(|err| StorageError::InvalidStoredData {
        context: "workspace_context_view.permissions_json",
        detail: err.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use uuid::Uuid;

    struct TempDbPath(PathBuf);

    impl TempDbPath {
        fn new(label: &str) -> Self {
            let file_name = format!("magatzem-{label}-{}.db", Uuid::now_v7());
            Self(std::env::temp_dir().join(file_name))
        }
    }

    impl Drop for TempDbPath {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
            for suffix in ["-wal", "-shm"] {
                let mut sidecar = self.0.as_os_str().to_os_string();
                sidecar.push(suffix);
                let _ = std::fs::remove_file(PathBuf::from(sidecar));
            }
        }
    }

    #[test]
    fn in_memory_storage_enables_required_pragmas() {
        let storage = Storage::open_in_memory().unwrap();
        let status = storage.pragma_status().unwrap();
        assert!(status.foreign_keys);
        assert_eq!(status.synchronous, 1);
        assert_eq!(status.busy_timeout_ms, 5000);
        assert!(
            status.journal_mode.eq_ignore_ascii_case("memory")
                || status.journal_mode.eq_ignore_ascii_case("wal")
        );
    }

    #[test]
    fn file_backed_storage_enables_wal_and_reopens_idempotently() {
        let temp = TempDbPath::new("wal-reopen");

        {
            let storage = Storage::open(&temp.0).unwrap();
            let status = storage.pragma_status().unwrap();
            assert!(status.journal_mode.eq_ignore_ascii_case("wal"));
            assert!(status.foreign_keys);
            assert_eq!(status.synchronous, 1);
            assert_eq!(status.busy_timeout_ms, 5000);
        }

        let reopened = Storage::open(&temp.0).unwrap();
        let status = reopened.pragma_status().unwrap();
        assert!(status.journal_mode.eq_ignore_ascii_case("wal"));
        assert!(status.foreign_keys);
        assert_eq!(status.synchronous, 1);
        assert_eq!(status.busy_timeout_ms, 5000);
    }

    #[test]
    fn utc_rfc3339_timestamps_have_fixed_microsecond_width() {
        let ts = now_rfc3339_utc();
        // Example: "2026-12-18T00:00:00.123456Z" -> always 27 chars, fixed width for SQLite ORDER BY.
        assert_eq!(ts.len(), 27, "unexpected timestamp format: {ts}");
        assert!(ts.ends_with('Z'));
        assert_eq!(ts.as_bytes()[19], b'.');
    }
}
