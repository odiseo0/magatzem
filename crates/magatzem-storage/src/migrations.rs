use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};

use crate::db::now_rfc3339_utc;
use crate::error::StorageResult;

struct Migration {
    version: i64,
    name: &'static str,
    sql: &'static str,
}

const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        name: "0001_init",
        sql: include_str!("migrations/0001_init.sql"),
    },
    Migration {
        version: 2,
        name: "0002_local_meta",
        sql: include_str!("migrations/0002_local_meta.sql"),
    },
    Migration {
        version: 3,
        name: "0003_workspace_role_integration",
        sql: include_str!("migrations/0003_workspace_role_integration.sql"),
    },
    Migration {
        version: 4,
        name: "0004_movements_view_op_index",
        sql: include_str!("migrations/0004_movements_view_op_index.sql"),
    },
];

/// Applies pending SQLite migrations idempotently inside a single `BEGIN IMMEDIATE` transaction
/// covering both schema-table initialization and version checks to eliminate open races.
///
/// Source: https://docs.rs/rusqlite/0.44.0/rusqlite/struct.Connection.html#method.transaction_with_behavior
pub(crate) fn apply_migrations(conn: &mut Connection) -> StorageResult<()> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_migrations (
            version INTEGER PRIMARY KEY,
            name TEXT NOT NULL,
            applied_at TEXT NOT NULL
        );",
    )?;

    for migration in MIGRATIONS {
        let already_applied: Option<i64> = tx
            .query_row(
                "SELECT version FROM schema_migrations WHERE version = ?1",
                params![migration.version],
                |row| row.get(0),
            )
            .optional()?;

        if already_applied.is_some() {
            continue;
        }

        tx.execute_batch(migration.sql)?;
        let applied_at = now_rfc3339_utc();
        tx.execute(
            "INSERT INTO schema_migrations (version, name, applied_at) VALUES (?1, ?2, ?3)",
            params![migration.version, migration.name, applied_at],
        )?;
    }

    tx.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use uuid::Uuid;

    use super::*;
    use crate::db::Storage;

    struct TempMigrationDb(PathBuf);

    impl TempMigrationDb {
        fn new(label: &str) -> Self {
            Self(std::env::temp_dir().join(format!("magatzem-mig-{label}-{}.db", Uuid::now_v7())))
        }
    }

    impl Drop for TempMigrationDb {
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
    fn migrations_are_idempotent_and_create_all_expected_tables() {
        let mut storage = Storage::open_in_memory().unwrap();
        // Calling apply_migrations repeatedly must succeed as a no-op.
        apply_migrations(&mut storage.conn).unwrap();
        apply_migrations(&mut storage.conn).unwrap();

        let version_count: i64 = storage
            .conn
            .query_row("SELECT COUNT(*) FROM schema_migrations", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version_count, 4);

        let expected_tables = [
            "schema_migrations",
            "local_meta",
            "workspace_context_view",
            "locations_view",
            "suppliers_view",
            "items_view",
            "item_uoms_view",
            "stock_balances_view",
            "batches_view",
            "rfid_tags_view",
            "movements_view",
            "restock_orders_view",
            "restock_order_items_view",
            "cycle_counts_view",
            "incidents_view",
            "sync_state",
            "sync_outbox",
            "local_intents",
            "media_cache_queue",
        ];

        for table in expected_tables {
            let exists: Option<String> = storage
                .conn
                .query_row(
                    "SELECT name FROM sqlite_master WHERE type = 'table' AND name = ?1",
                    params![table],
                    |row| row.get(0),
                )
                .optional()
                .unwrap();
            assert_eq!(
                exists.as_deref(),
                Some(table),
                "missing expected table {table}"
            );
        }
    }

    #[test]
    fn concurrent_file_opens_migrate_safely_without_primary_key_race() {
        let temp = TempMigrationDb::new("concurrent-open");
        let path_a = temp.0.clone();
        let path_b = temp.0.clone();

        let t1 = std::thread::spawn(move || Storage::open(&path_a));
        let t2 = std::thread::spawn(move || Storage::open(&path_b));

        let s1 = t1.join().unwrap().unwrap();
        let s2 = t2.join().unwrap().unwrap();
        assert_eq!(s1.pragma_status().unwrap().journal_mode.to_lowercase(), "wal");
        assert_eq!(s2.pragma_status().unwrap().journal_mode.to_lowercase(), "wal");
    }

    #[test]
    fn local_intents_cascades_on_outbox_delete_and_checks_reject_invalid_rows() {
        let storage = Storage::open_in_memory().unwrap();
        let conn = &storage.conn;

        conn.execute(
            "INSERT INTO sync_outbox (
                operation_id, action, entity_type, entity_id, payload_json,
                depends_on_json, status, attempts, created_at, updated_at
            ) VALUES (?1, 'RecordMovement', 'stock_balance', 'item-1', '{}', '[]', 'pending', 0, '2026-12-18T00:00:00.000000Z', '2026-12-18T00:00:00.000000Z')",
            params!["op-1"],
        )
        .unwrap();

        conn.execute(
            "INSERT INTO local_intents (
                operation_id, entity_type, entity_id, intent_kind, delta_json, active, occurred_at
            ) VALUES (?1, 'stock_balance', 'item-1', 'stock_delta', '{\"qtyDelta\":-1}', 1, '2026-12-18T00:00:00.000000Z')",
            params!["op-1"],
        )
        .unwrap();

        conn.execute("DELETE FROM sync_outbox WHERE operation_id = ?1", params!["op-1"])
            .unwrap();

        let remaining_intents: i64 = conn
            .query_row("SELECT COUNT(*) FROM local_intents", [], |r| r.get(0))
            .unwrap();
        assert_eq!(remaining_intents, 0);

        // CHECK constraint rejects invalid outbox status.
        let invalid_status = conn.execute(
            "INSERT INTO sync_outbox (
                operation_id, action, entity_type, entity_id, payload_json,
                depends_on_json, status, attempts, created_at, updated_at
            ) VALUES ('op-bad', 'RecordMovement', 'stock_balance', 'item-1', '{}', '[]', 'applied', 0, '2026-12-18T00:00:00.000000Z', '2026-12-18T00:00:00.000000Z')",
            [],
        );
        assert!(invalid_status.is_err());

        // CHECK constraint rejects pending row with non-null error_code.
        let pending_with_err = conn.execute(
            "INSERT INTO sync_outbox (
                operation_id, action, entity_type, entity_id, payload_json,
                depends_on_json, status, error_code, attempts, created_at, updated_at
            ) VALUES ('op-bad-err', 'RecordMovement', 'stock_balance', 'item-1', '{}', '[]', 'pending', 'INSUFFICIENT_STOCK', 0, '2026-12-18T00:00:00.000000Z', '2026-12-18T00:00:00.000000Z')",
            [],
        );
        assert!(pending_with_err.is_err());

        // FK rejects orphan local_intents without parent sync_outbox row.
        let orphan_intent = conn.execute(
            "INSERT INTO local_intents (
                operation_id, entity_type, entity_id, intent_kind, delta_json, active, occurred_at
            ) VALUES ('missing-op', 'stock_balance', 'item-1', 'stock_delta', '{}', 1, '2026-12-18T00:00:00.000000Z')",
            [],
        );
        assert!(orphan_intent.is_err());
    }

    #[test]
    fn migration_0003_preserves_existing_rows_and_allows_integration_role() {
        let temp = TempMigrationDb::new("role-integration");
        // Seed a v2 database before applying migration 0003.
        let mut conn = rusqlite::Connection::open(&temp.0).unwrap();
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .unwrap();
        tx.execute_batch(
            "CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at TEXT NOT NULL);",
        )
        .unwrap();
        tx.execute_batch(MIGRATIONS[0].sql).unwrap();
        tx.execute_batch(MIGRATIONS[1].sql).unwrap();
        tx.execute(
            "INSERT INTO schema_migrations (version, name, applied_at) VALUES (1, '0001_init', '2026-12-18T00:00:00Z'), (2, '0002_local_meta', '2026-12-18T00:00:00Z')",
            [],
        )
        .unwrap();
        tx.execute(
            "INSERT INTO workspace_context_view (workspace_id, name, time_zone, default_currency, role, permissions_json, updated_at)
             VALUES ('019b2d00-0001-7000-8000-000000000001', 'Almacen V2', 'UTC', 'USD', 'owner', '{\"inventoryRead\":\"granted\",\"inventoryUse\":\"granted\",\"inventoryManage\":\"granted\",\"analyticsRead\":\"granted\"}', '2026-12-18T00:00:00Z')",
            [],
        )
        .unwrap();
        tx.commit().unwrap();
        drop(conn);

        let mut storage = Storage::open(&temp.0).unwrap();
        assert_eq!(storage.schema_version().unwrap(), MIGRATIONS.len() as i64);
        apply_migrations(&mut storage.conn).unwrap();

        let existing_name: String = storage
            .conn
            .query_row(
                "SELECT name FROM workspace_context_view WHERE workspace_id = '019b2d00-0001-7000-8000-000000000001'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(existing_name, "Almacen V2");

        storage
            .conn
            .execute(
                "INSERT INTO workspace_context_view (workspace_id, name, time_zone, default_currency, role, permissions_json, updated_at)
                 VALUES ('019b2d00-0001-7000-8000-000000000002', 'Scanner RFID', 'UTC', 'USD', 'integration', '{\"inventoryRead\":\"granted\",\"inventoryUse\":\"granted\",\"inventoryManage\":\"none\",\"analyticsRead\":\"none\"}', '2026-12-18T00:00:00Z')",
                [],
            )
            .unwrap();

        let bad_role = storage.conn.execute(
            "INSERT INTO workspace_context_view (workspace_id, name, time_zone, default_currency, role, permissions_json, updated_at)
             VALUES ('019b2d00-0001-7000-8000-000000000003', 'Invalido', 'UTC', 'USD', 'superadmin', '{}', '2026-12-18T00:00:00Z')",
            [],
        );
        assert!(bad_role.is_err());
    }

    #[test]
    fn migration_0004_recreates_movements_index_with_batch_and_rfid() {
        let temp = TempMigrationDb::new("movements-op-index");
        // Seed a v3 database containing an existing Kardex row before applying migration 0004.
        let mut conn = rusqlite::Connection::open(&temp.0).unwrap();
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .unwrap();
        tx.execute_batch(
            "CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at TEXT NOT NULL);",
        )
        .unwrap();
        tx.execute_batch(MIGRATIONS[0].sql).unwrap();
        tx.execute_batch(MIGRATIONS[1].sql).unwrap();
        tx.execute_batch(MIGRATIONS[2].sql).unwrap();
        tx.execute(
            "INSERT INTO schema_migrations (version, name, applied_at) VALUES
             (1, '0001_init', '2026-12-18T00:00:00Z'),
             (2, '0002_local_meta', '2026-12-18T00:00:00Z'),
             (3, '0003_workspace_role_integration', '2026-12-18T00:00:00Z')",
            [],
        )
        .unwrap();
        tx.execute(
            "INSERT INTO movements_view (
                id, workspace_id, item_id, location_id, movement_kind, capture_method,
                qty_delta, qty_before, qty_after, actor_user_id, operation_id,
                occurred_at, created_at
             ) VALUES (
                '019b2d00-0010-7000-8000-000000000001',
                '019b2d00-0001-7000-8000-000000000001',
                '019b2d00-0002-7000-8000-000000000001',
                '019b2d00-0003-7000-8000-000000000001',
                'usage_out', 'manual', -1, 10, 9,
                '019b2d00-0004-7000-8000-000000000001',
                '019b2d00-0005-7000-8000-000000000001',
                '2026-12-18T00:00:00Z', '2026-12-18T00:00:00Z'
             )",
            [],
        )
        .unwrap();
        tx.commit().unwrap();
        drop(conn);

        let mut storage = Storage::open(&temp.0).unwrap();
        assert_eq!(storage.schema_version().unwrap(), 4);
        apply_migrations(&mut storage.conn).unwrap();

        let index_sql: String = storage
            .conn
            .query_row(
                "SELECT sql FROM sqlite_master WHERE type = 'index' AND name = 'uq_mov_ws_op_sub'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(index_sql.contains("batch_id"), "expected batch_id in {index_sql}");
        assert!(
            index_sql.contains("rfid_tag_id"),
            "expected rfid_tag_id in {index_sql}"
        );

        let count: i64 = storage
            .conn
            .query_row("SELECT COUNT(*) FROM movements_view", [], |row| row.get(0))
            .unwrap();
        assert_eq!(count, 1);
    }
}
