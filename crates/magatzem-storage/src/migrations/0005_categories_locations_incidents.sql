-- Migration 0005: add categories_view, expand locations_view.location_type CHECK
-- to include 'level' and 'position', and add incidents_view.resolution_note.
-- Note: migrations.rs executes this script inside BEGIN IMMEDIATE ... COMMIT.

CREATE TABLE IF NOT EXISTS categories_view (
    id TEXT PRIMARY KEY,
    workspace_id TEXT NOT NULL,
    name TEXT NOT NULL CHECK (trim(name) <> ''),
    status TEXT NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'inactive')),
    version INTEGER NOT NULL DEFAULT 1 CHECK (version >= 1),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    UNIQUE (workspace_id, id)
);

CREATE INDEX IF NOT EXISTS ix_cat_ws_status
    ON categories_view (workspace_id, status);

CREATE UNIQUE INDEX IF NOT EXISTS uq_cat_ws_name
    ON categories_view (workspace_id, lower(trim(name)));

CREATE TABLE locations_view_new (
    id TEXT PRIMARY KEY,
    workspace_id TEXT NOT NULL,
    parent_id TEXT,
    name TEXT NOT NULL CHECK (trim(name) <> ''),
    code TEXT NOT NULL CHECK (trim(code) <> ''),
    location_type TEXT NOT NULL CHECK (location_type IN ('warehouse', 'zone', 'aisle', 'rack', 'level', 'position', 'bin')),
    location_role TEXT NOT NULL DEFAULT 'reserve' CHECK (location_role IN ('pick_face', 'reserve', 'dock', 'quarantine', 'transit')),
    qr_token TEXT NOT NULL CHECK (trim(qr_token) <> ''),
    rfid_epc TEXT CHECK (rfid_epc IS NULL OR trim(rfid_epc) <> ''),
    map_x REAL,
    map_y REAL,
    status TEXT NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'inactive')),
    version INTEGER NOT NULL DEFAULT 1 CHECK (version >= 1),
    updated_at TEXT NOT NULL,
    CHECK (parent_id IS NULL OR parent_id <> id),
    UNIQUE (workspace_id, id),
    UNIQUE (workspace_id, qr_token)
);

INSERT INTO locations_view_new (
    id, workspace_id, parent_id, name, code, location_type, location_role,
    qr_token, rfid_epc, map_x, map_y, status, version, updated_at
)
SELECT
    id, workspace_id, parent_id, name, code, location_type, location_role,
    qr_token, rfid_epc, map_x, map_y, status, version, updated_at
FROM locations_view;

DROP TABLE locations_view;
ALTER TABLE locations_view_new RENAME TO locations_view;

CREATE INDEX IF NOT EXISTS ix_loc_ws_status
    ON locations_view (workspace_id, status, parent_id);

CREATE UNIQUE INDEX IF NOT EXISTS uq_loc_ws_code
    ON locations_view (workspace_id, lower(trim(code)));

CREATE UNIQUE INDEX IF NOT EXISTS uq_loc_ws_rfid_epc
    ON locations_view (workspace_id, rfid_epc)
    WHERE rfid_epc IS NOT NULL;

ALTER TABLE incidents_view ADD COLUMN resolution_note TEXT;

-- Backend migration 0010 backfills categories without emitting sync_change_log rows;
-- reset sync_state so upgraded v4 clients pull a clean REPEATABLE READ snapshot on
-- next online sync while preserving sync_outbox, local_intents, and offline *_view data.
DELETE FROM sync_state;
