-- Allow persisting non-secret global UI table page size preference ('20' | '50' | '100') in local_meta.
CREATE TABLE local_meta_new (
    key TEXT PRIMARY KEY CHECK (key IN ('device_id', 'last_sse_event_id', 'bound_workspace_id', 'table_page_size')),
    value TEXT NOT NULL
);

INSERT INTO local_meta_new (key, value)
SELECT key, value FROM local_meta;

DROP TABLE local_meta;
ALTER TABLE local_meta_new RENAME TO local_meta;
