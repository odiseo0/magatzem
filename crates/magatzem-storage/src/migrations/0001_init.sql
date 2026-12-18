-- Local-first SQLite schema v1 aligned with docs/database-schema.md §4.
-- Note: migrations.rs wraps this script in BEGIN IMMEDIATE ... COMMIT.

-- ---------------------------------------------------------------------------
-- §4.1 Accepted Projected Views (*_view) — written only by sync projector
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS workspace_context_view (
    workspace_id TEXT PRIMARY KEY,
    name TEXT NOT NULL CHECK (trim(name) <> ''),
    time_zone TEXT NOT NULL CHECK (trim(time_zone) <> ''),
    default_currency TEXT NOT NULL CHECK (length(trim(default_currency)) = 3 AND default_currency NOT GLOB '*[^A-Z]*'),
    role TEXT NOT NULL CHECK (role IN ('owner', 'member')),
    permissions_json TEXT NOT NULL CHECK (json_valid(permissions_json) AND json_type(permissions_json) = 'object'),
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS locations_view (
    id TEXT PRIMARY KEY,
    workspace_id TEXT NOT NULL,
    parent_id TEXT,
    name TEXT NOT NULL CHECK (trim(name) <> ''),
    code TEXT NOT NULL CHECK (trim(code) <> ''),
    location_type TEXT NOT NULL CHECK (location_type IN ('warehouse', 'zone', 'aisle', 'rack', 'bin')),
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

CREATE INDEX IF NOT EXISTS ix_loc_ws_status
    ON locations_view (workspace_id, status, parent_id);

CREATE UNIQUE INDEX IF NOT EXISTS uq_loc_ws_code
    ON locations_view (workspace_id, lower(trim(code)));

CREATE UNIQUE INDEX IF NOT EXISTS uq_loc_ws_rfid_epc
    ON locations_view (workspace_id, rfid_epc)
    WHERE rfid_epc IS NOT NULL;

CREATE TABLE IF NOT EXISTS suppliers_view (
    id TEXT PRIMARY KEY,
    workspace_id TEXT NOT NULL,
    name TEXT NOT NULL CHECK (trim(name) <> ''),
    phone_code TEXT,
    phone TEXT CHECK (phone IS NULL OR trim(phone) <> ''),
    email TEXT CHECK (email IS NULL OR trim(email) <> ''),
    avg_lead_time_days INTEGER CHECK (avg_lead_time_days IS NULL OR avg_lead_time_days >= 0),
    notes TEXT,
    status TEXT NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'inactive')),
    version INTEGER NOT NULL DEFAULT 1 CHECK (version >= 1),
    updated_at TEXT NOT NULL,
    UNIQUE (workspace_id, id)
);

CREATE INDEX IF NOT EXISTS ix_sup_ws_status
    ON suppliers_view (workspace_id, status);

CREATE UNIQUE INDEX IF NOT EXISTS uq_sup_ws_name
    ON suppliers_view (workspace_id, lower(trim(name)));

CREATE TABLE IF NOT EXISTS items_view (
    id TEXT PRIMARY KEY,
    workspace_id TEXT NOT NULL,
    sku TEXT,
    barcode TEXT,
    qr_token TEXT NOT NULL CHECK (trim(qr_token) <> ''),
    name TEXT NOT NULL CHECK (trim(name) <> ''),
    photo_media_id TEXT,
    template_item_code TEXT,
    item_kind TEXT NOT NULL CHECK (item_kind IN ('consumable', 'expirable_consumable', 'reusable_asset')),
    category TEXT NOT NULL CHECK (trim(category) <> ''),
    custom_attributes_json TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(custom_attributes_json) AND json_type(custom_attributes_json) = 'object'),
    base_unit TEXT NOT NULL CHECK (base_unit IN ('unit', 'box', 'pack', 'bottle', 'roll', 'set', 'kit', 'tray')),
    pack_size_note TEXT,
    min_stock INTEGER NOT NULL DEFAULT 0 CHECK (min_stock >= 0),
    par_level INTEGER NOT NULL DEFAULT 0 CHECK (par_level >= min_stock),
    safety_stock_days INTEGER NOT NULL DEFAULT 0 CHECK (safety_stock_days >= 0),
    ordering_cost TEXT,
    holding_cost_annual TEXT,
    preferred_supplier_id TEXT,
    default_location_id TEXT,
    asset_status TEXT CHECK (
        (item_kind = 'reusable_asset' AND asset_status IN ('operational', 'maintenance', 'damaged', 'retired', 'in_sterilization'))
        OR (item_kind <> 'reusable_asset' AND asset_status IS NULL)
    ),
    maintenance_notes TEXT CHECK (maintenance_notes IS NULL OR item_kind = 'reusable_asset'),
    next_maintenance_date TEXT CHECK (next_maintenance_date IS NULL OR item_kind = 'reusable_asset'),
    last_unit_cost TEXT,
    last_sale_price TEXT,
    currency TEXT CHECK (currency IS NULL OR (length(trim(currency)) = 3 AND currency NOT GLOB '*[^A-Z]*')),
    notes TEXT,
    status TEXT NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'inactive')),
    version INTEGER NOT NULL DEFAULT 1 CHECK (version >= 1),
    updated_at TEXT NOT NULL,
    CHECK (
        (ordering_cost IS NULL AND holding_cost_annual IS NULL AND last_unit_cost IS NULL AND last_sale_price IS NULL AND currency IS NULL)
        OR ((ordering_cost IS NOT NULL OR holding_cost_annual IS NOT NULL OR last_unit_cost IS NOT NULL OR last_sale_price IS NOT NULL) AND currency IS NOT NULL)
    ),
    UNIQUE (workspace_id, id),
    UNIQUE (workspace_id, qr_token)
);

CREATE INDEX IF NOT EXISTS ix_items_ws_status
    ON items_view (workspace_id, status, item_kind);

CREATE UNIQUE INDEX IF NOT EXISTS uq_items_ws_sku
    ON items_view (workspace_id, lower(trim(sku)))
    WHERE sku IS NOT NULL;

CREATE UNIQUE INDEX IF NOT EXISTS uq_items_ws_barcode
    ON items_view (workspace_id, barcode)
    WHERE barcode IS NOT NULL;

CREATE UNIQUE INDEX IF NOT EXISTS uq_items_ws_tpl
    ON items_view (workspace_id, template_item_code)
    WHERE template_item_code IS NOT NULL;

CREATE TABLE IF NOT EXISTS item_uoms_view (
    id TEXT PRIMARY KEY,
    workspace_id TEXT NOT NULL,
    item_id TEXT NOT NULL,
    uom_code TEXT NOT NULL CHECK (trim(uom_code) <> ''),
    uom_label TEXT NOT NULL CHECK (trim(uom_label) <> ''),
    factor_to_base INTEGER NOT NULL CHECK (factor_to_base > 0),
    barcode TEXT,
    usage_role TEXT NOT NULL CHECK (usage_role IN ('purchase', 'storage', 'dispatch')),
    version INTEGER NOT NULL DEFAULT 1 CHECK (version >= 1),
    updated_at TEXT NOT NULL,
    UNIQUE (workspace_id, id),
    UNIQUE (workspace_id, item_id, uom_code)
);

CREATE UNIQUE INDEX IF NOT EXISTS uq_uoms_ws_barcode
    ON item_uoms_view (workspace_id, barcode)
    WHERE barcode IS NOT NULL;

CREATE TABLE IF NOT EXISTS stock_balances_view (
    workspace_id TEXT NOT NULL,
    item_id TEXT NOT NULL,
    location_id TEXT NOT NULL,
    qty_on_hand INTEGER NOT NULL DEFAULT 0 CHECK (qty_on_hand >= 0),
    updated_at TEXT NOT NULL,
    PRIMARY KEY (workspace_id, item_id, location_id)
);

CREATE INDEX IF NOT EXISTS ix_bal_ws_loc
    ON stock_balances_view (workspace_id, location_id, item_id);

CREATE TABLE IF NOT EXISTS batches_view (
    id TEXT PRIMARY KEY,
    workspace_id TEXT NOT NULL,
    item_id TEXT NOT NULL,
    location_id TEXT NOT NULL,
    batch_code TEXT NOT NULL CHECK (trim(batch_code) <> ''),
    expires_at TEXT NOT NULL,
    qty_remaining INTEGER NOT NULL DEFAULT 0 CHECK (qty_remaining >= 0),
    status TEXT NOT NULL DEFAULT 'active' CHECK (
        (status = 'depleted' AND qty_remaining = 0)
        OR (status = 'active' AND qty_remaining > 0)
        OR (status = 'quarantined')
    ),
    quarantine_reason TEXT CHECK (quarantine_reason IS NULL OR trim(quarantine_reason) <> ''),
    version INTEGER NOT NULL DEFAULT 1 CHECK (version >= 1),
    updated_at TEXT NOT NULL,
    UNIQUE (workspace_id, id),
    UNIQUE (workspace_id, item_id, location_id, batch_code, expires_at)
);

CREATE INDEX IF NOT EXISTS ix_batches_fefo
    ON batches_view (workspace_id, item_id, status, expires_at, id);

CREATE TABLE IF NOT EXISTS rfid_tags_view (
    id TEXT PRIMARY KEY,
    workspace_id TEXT NOT NULL,
    epc TEXT NOT NULL CHECK (trim(epc) <> ''),
    tid TEXT CHECK (tid IS NULL OR trim(tid) <> ''),
    tag_type TEXT NOT NULL CHECK (tag_type IN ('uhf', 'nfc')),
    target_type TEXT NOT NULL CHECK (target_type IN ('item_unit', 'item_uom_pack', 'batch', 'reusable_asset', 'location')),
    item_id TEXT,
    item_uom_id TEXT,
    batch_id TEXT,
    location_id TEXT,
    status TEXT NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'dispatched', 'detached', 'damaged', 'lost')),
    assigned_at TEXT NOT NULL,
    last_seen_at TEXT,
    version INTEGER NOT NULL DEFAULT 1 CHECK (version >= 1),
    updated_at TEXT NOT NULL,
    CHECK (
        (target_type IN ('item_unit', 'reusable_asset') AND item_id IS NOT NULL AND batch_id IS NULL AND item_uom_id IS NULL)
        OR (target_type = 'item_uom_pack' AND item_id IS NOT NULL AND item_uom_id IS NOT NULL)
        OR (target_type = 'batch' AND item_id IS NOT NULL AND batch_id IS NOT NULL)
        OR (target_type = 'location' AND location_id IS NOT NULL AND item_id IS NULL)
    ),
    UNIQUE (workspace_id, id)
);

CREATE UNIQUE INDEX IF NOT EXISTS uq_rfid_ws_epc
    ON rfid_tags_view (workspace_id, upper(trim(epc)));

CREATE UNIQUE INDEX IF NOT EXISTS uq_rfid_ws_tid
    ON rfid_tags_view (workspace_id, upper(trim(tid)))
    WHERE tid IS NOT NULL;

CREATE INDEX IF NOT EXISTS ix_rfid_ws_item
    ON rfid_tags_view (workspace_id, item_id, status);

CREATE TABLE IF NOT EXISTS movements_view (
    id TEXT PRIMARY KEY,
    workspace_id TEXT NOT NULL,
    item_id TEXT NOT NULL,
    location_id TEXT NOT NULL,
    target_location_id TEXT,
    batch_id TEXT,
    rfid_tag_id TEXT,
    restock_order_id TEXT,
    cycle_count_id TEXT,
    scan_session_id TEXT,
    movement_kind TEXT NOT NULL CHECK (movement_kind IN (
        'purchase_in', 'usage_out', 'sale_out', 'transfer_out', 'transfer_in',
        'cycle_count_adjustment', 'waste_expired', 'waste_damaged', 'shrinkage',
        'return_in', 'asset_status_change'
    )),
    capture_method TEXT NOT NULL DEFAULT 'manual' CHECK (capture_method IN (
        'manual', 'barcode', 'qr', 'rfid_uhf', 'rfid_nfc', 'external_api'
    )),
    qty_delta INTEGER NOT NULL CHECK (
        (movement_kind = 'asset_status_change' AND qty_delta = 0)
        OR (movement_kind <> 'asset_status_change' AND qty_delta <> 0)
    ),
    qty_before INTEGER NOT NULL CHECK (qty_before >= 0),
    qty_after INTEGER NOT NULL CHECK (qty_after >= 0 AND qty_after = qty_before + qty_delta),
    unit_cost TEXT,
    unit_sale_price TEXT,
    currency TEXT CHECK (currency IS NULL OR (length(trim(currency)) = 3 AND currency NOT GLOB '*[^A-Z]*')),
    reason TEXT CHECK (reason IS NULL OR trim(reason) <> ''),
    actor_user_id TEXT,
    integration_token_id TEXT,
    operation_id TEXT,
    occurred_at TEXT NOT NULL,
    created_at TEXT NOT NULL,
    CHECK (
        (unit_cost IS NULL AND unit_sale_price IS NULL AND currency IS NULL)
        OR ((unit_cost IS NOT NULL OR unit_sale_price IS NOT NULL) AND currency IS NOT NULL)
    ),
    CHECK (actor_user_id IS NOT NULL OR integration_token_id IS NOT NULL),
    UNIQUE (workspace_id, id)
);

CREATE INDEX IF NOT EXISTS ix_mov_ws_item
    ON movements_view (workspace_id, item_id, occurred_at DESC, id);

CREATE UNIQUE INDEX IF NOT EXISTS uq_mov_ws_op_sub
    ON movements_view (workspace_id, operation_id, item_id, location_id, movement_kind)
    WHERE operation_id IS NOT NULL;

CREATE TABLE IF NOT EXISTS restock_orders_view (
    id TEXT PRIMARY KEY,
    workspace_id TEXT NOT NULL,
    supplier_id TEXT,
    status TEXT NOT NULL DEFAULT 'draft' CHECK (status IN ('draft', 'sent', 'receiving', 'received', 'cancelled')),
    blind_receiving INTEGER NOT NULL DEFAULT 1 CHECK (blind_receiving IN (0, 1)),
    notes TEXT,
    ordered_at TEXT,
    received_at TEXT,
    created_by_user_id TEXT,
    version INTEGER NOT NULL DEFAULT 1 CHECK (version >= 1),
    updated_at TEXT NOT NULL,
    UNIQUE (workspace_id, id)
);

CREATE TABLE IF NOT EXISTS restock_order_items_view (
    id TEXT PRIMARY KEY,
    workspace_id TEXT NOT NULL,
    order_id TEXT NOT NULL,
    item_id TEXT NOT NULL,
    destination_location_id TEXT,
    requested_qty INTEGER NOT NULL CHECK (requested_qty > 0),
    counted_qty INTEGER CHECK (counted_qty IS NULL OR counted_qty >= 0),
    received_qty INTEGER NOT NULL DEFAULT 0 CHECK (received_qty >= 0),
    discrepancy_qty INTEGER,
    unit_cost TEXT,
    currency TEXT CHECK (currency IS NULL OR (length(trim(currency)) = 3 AND currency NOT GLOB '*[^A-Z]*')),
    batch_code TEXT,
    expires_at TEXT,
    CHECK ((unit_cost IS NULL AND currency IS NULL) OR (unit_cost IS NOT NULL AND currency IS NOT NULL)),
    UNIQUE (workspace_id, id),
    UNIQUE (order_id, item_id)
);

CREATE TABLE IF NOT EXISTS cycle_counts_view (
    id TEXT PRIMARY KEY,
    workspace_id TEXT NOT NULL,
    location_id TEXT,
    abc_scope TEXT NOT NULL DEFAULT 'all' CHECK (abc_scope IN ('all', 'A', 'B', 'C')),
    status TEXT NOT NULL DEFAULT 'in_progress' CHECK (status IN ('in_progress', 'completed', 'cancelled')),
    started_by_user_id TEXT,
    completed_at TEXT,
    version INTEGER NOT NULL DEFAULT 1 CHECK (version >= 1),
    updated_at TEXT NOT NULL,
    UNIQUE (workspace_id, id)
);

CREATE TABLE IF NOT EXISTS incidents_view (
    id TEXT PRIMARY KEY,
    workspace_id TEXT NOT NULL,
    incident_type TEXT NOT NULL CHECK (incident_type IN (
        'damaged', 'missing_barcode', 'unlisted_item', 'quantity_mismatch', 'expired', 'unknown_rfid_tag'
    )),
    item_id TEXT,
    location_id TEXT,
    restock_order_id TEXT,
    batch_id TEXT,
    scan_session_id TEXT,
    unknown_epc TEXT,
    photo_media_id TEXT,
    notes TEXT,
    status TEXT NOT NULL DEFAULT 'open' CHECK (status IN ('open', 'resolved', 'dismissed')),
    actor_user_id TEXT,
    resolved_by_user_id TEXT,
    created_at TEXT NOT NULL,
    resolved_at TEXT,
    UNIQUE (workspace_id, id)
);

CREATE INDEX IF NOT EXISTS ix_incidents_ws_status
    ON incidents_view (workspace_id, status, created_at DESC);

-- ---------------------------------------------------------------------------
-- §4.2 Local State, Outbox, Optimistic Intents & Media Cache Queue
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS sync_state (
    workspace_id TEXT PRIMARY KEY,
    last_cursor INTEGER NOT NULL DEFAULT 0 CHECK (last_cursor >= 0),
    last_snapshot_at TEXT,
    last_sync_at TEXT
);

CREATE TABLE IF NOT EXISTS sync_outbox (
    operation_id TEXT PRIMARY KEY,
    action TEXT NOT NULL CHECK (trim(action) <> ''),
    entity_type TEXT NOT NULL CHECK (trim(entity_type) <> ''),
    entity_id TEXT NOT NULL CHECK (trim(entity_id) <> ''),
    payload_json TEXT NOT NULL CHECK (json_valid(payload_json)),
    depends_on_json TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(depends_on_json) AND json_type(depends_on_json) = 'array'),
    status TEXT NOT NULL CHECK (status IN ('pending', 'sending', 'conflict', 'rejected')),
    error_code TEXT,
    error_message TEXT,
    attempts INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    CHECK (
        (status IN ('pending', 'sending') AND error_code IS NULL)
        OR (status IN ('conflict', 'rejected') AND error_code IS NOT NULL)
    )
);

CREATE INDEX IF NOT EXISTS ix_outbox_status_created
    ON sync_outbox (status, created_at, operation_id);

CREATE TABLE IF NOT EXISTS local_intents (
    operation_id TEXT PRIMARY KEY REFERENCES sync_outbox(operation_id) ON DELETE CASCADE,
    entity_type TEXT NOT NULL CHECK (trim(entity_type) <> ''),
    entity_id TEXT NOT NULL CHECK (trim(entity_id) <> ''),
    intent_kind TEXT NOT NULL CHECK (trim(intent_kind) <> ''),
    delta_json TEXT NOT NULL CHECK (json_valid(delta_json)),
    active INTEGER NOT NULL DEFAULT 1 CHECK (active IN (0, 1)),
    occurred_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS ix_intents_active_entity
    ON local_intents (active, intent_kind, entity_type, entity_id);

CREATE TABLE IF NOT EXISTS media_cache_queue (
    media_id TEXT PRIMARY KEY,
    purpose TEXT NOT NULL CHECK (purpose IN ('item_photo', 'incident_photo', 'document')),
    local_path TEXT NOT NULL CHECK (trim(local_path) <> ''),
    mime_type TEXT NOT NULL CHECK (trim(mime_type) <> ''),
    byte_size INTEGER NOT NULL CHECK (byte_size > 0),
    sha256 TEXT NOT NULL CHECK (length(sha256) = 64 AND sha256 NOT GLOB '*[^0-9a-f]*'),
    upload_status TEXT NOT NULL CHECK (upload_status IN ('local_pending', 'uploading', 'confirmed', 'cached_only', 'failed')),
    last_error TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    CHECK (
        (upload_status = 'failed' AND last_error IS NOT NULL AND trim(last_error) <> '')
        OR (upload_status <> 'failed' AND last_error IS NULL)
    )
);

CREATE INDEX IF NOT EXISTS ix_media_status
    ON media_cache_queue (upload_status, created_at);
