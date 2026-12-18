use std::path::Path;

use chrono::{SecondsFormat, Utc};
use magatzem_core::{MAX_BASE_QTY, WorkspacePermissions};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Serialize, de::DeserializeOwned};
use uuid::Uuid;

use crate::error::{StorageError, StorageResult};
use crate::migrations::apply_migrations;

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
}

/// Configures and verifies required SQLite PRAGMAs on every opened connection.
///
/// Sources:
/// - https://docs.rs/rusqlite/0.44.0/rusqlite/struct.Connection.html#method.pragma_update_and_check
/// - https://www.sqlite.org/wal.html
fn configure_connection(conn: &Connection, is_file_backed: bool) -> StorageResult<()> {
    conn.pragma_update(None, "busy_timeout", BUSY_TIMEOUT_MS)?;

    let journal_mode: String =
        conn.pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get(0))?;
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
