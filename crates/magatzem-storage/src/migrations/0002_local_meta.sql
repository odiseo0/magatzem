-- Strictly non-secret local client metadata (persistent device_id, last_sse_event_id, bound_workspace_id).
-- Never store JWT access/refresh tokens or passwords in SQLite; use OS keyring via magatzem-sync::SessionStore.
CREATE TABLE IF NOT EXISTS local_meta (
    key TEXT PRIMARY KEY CHECK (key IN ('device_id', 'last_sse_event_id', 'bound_workspace_id')),
    value TEXT NOT NULL
);
