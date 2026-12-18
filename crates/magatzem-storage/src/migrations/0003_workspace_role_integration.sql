-- Migration 0003: expand workspace_context_view.role CHECK to include 'integration'
-- matching WorkspaceRole (owner | member | integration) in contracts/api-v1/schemas.json.
-- Note: migrations.rs executes this script inside BEGIN IMMEDIATE ... COMMIT.

CREATE TABLE workspace_context_view_new (
    workspace_id TEXT PRIMARY KEY,
    name TEXT NOT NULL CHECK (trim(name) <> ''),
    time_zone TEXT NOT NULL CHECK (trim(time_zone) <> ''),
    default_currency TEXT NOT NULL CHECK (length(trim(default_currency)) = 3 AND default_currency NOT GLOB '*[^A-Z]*'),
    role TEXT NOT NULL CHECK (role IN ('owner', 'member', 'integration')),
    permissions_json TEXT NOT NULL CHECK (json_valid(permissions_json) AND json_type(permissions_json) = 'object'),
    updated_at TEXT NOT NULL
);

INSERT INTO workspace_context_view_new (
    workspace_id, name, time_zone, default_currency, role, permissions_json, updated_at
)
SELECT
    workspace_id, name, time_zone, default_currency, role, permissions_json, updated_at
FROM workspace_context_view;

DROP TABLE workspace_context_view;
ALTER TABLE workspace_context_view_new RENAME TO workspace_context_view;
