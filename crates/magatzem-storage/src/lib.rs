use rusqlite::Connection;

/// Opens an in-memory SQLite connection with baseline client PRAGMAs enabled.
///
/// Configures `foreign_keys = ON`, `synchronous = NORMAL`, and `busy_timeout = 5000`;
/// file-backed `WAL` mode and schema migrations are implemented in T09.
/// Source: https://docs.rs/rusqlite/0.44.0/rusqlite/struct.Connection.html#method.pragma_update
pub fn open_in_memory() -> rusqlite::Result<Connection> {
    let conn = Connection::open_in_memory()?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    conn.pragma_update(None, "busy_timeout", 5000)?;
    Ok(conn)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn in_memory_sqlite_enables_required_pragmas() {
        let conn = open_in_memory().unwrap();
        let fk_enabled: i64 = conn
            .pragma_query_value(None, "foreign_keys", |row| row.get(0))
            .unwrap();
        let sync_mode: i64 = conn
            .pragma_query_value(None, "synchronous", |row| row.get(0))
            .unwrap();
        let busy_timeout: i64 = conn
            .pragma_query_value(None, "busy_timeout", |row| row.get(0))
            .unwrap();

        assert_eq!(fk_enabled, 1);
        assert_eq!(sync_mode, 1); // NORMAL
        assert_eq!(busy_timeout, 5000);
        assert!(rusqlite::version_number() >= 3_045_000);
    }
}
