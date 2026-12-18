-- Migration 0004: include batch_id and rfid_tag_id in uq_mov_ws_op_sub so
-- multi-batch FEFO splits and multi-tag RFID bursts sharing an operation_id
-- project cleanly without UNIQUE constraint collisions.
-- Note: migrations.rs executes this script inside BEGIN IMMEDIATE ... COMMIT.

DROP INDEX IF EXISTS uq_mov_ws_op_sub;

CREATE UNIQUE INDEX uq_mov_ws_op_sub
    ON movements_view (
        workspace_id,
        operation_id,
        item_id,
        location_id,
        movement_kind,
        COALESCE(batch_id, ''),
        COALESCE(rfid_tag_id, '')
    )
    WHERE operation_id IS NOT NULL;
