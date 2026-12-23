CREATE TABLE ui_blocks (
    id TEXT PRIMARY KEY,
    company_id TEXT NOT NULL,
    run_id TEXT,
    task_id TEXT,
    comment_id TEXT,
    assistant_thread_id TEXT,
    assistant_message_id TEXT,
    agent_id TEXT,
    inbox_item_id TEXT,
    kind TEXT NOT NULL,
    status TEXT NOT NULL,
    payload_json TEXT NOT NULL CHECK(length(CAST(payload_json AS BLOB)) <= 32768),
    resolution_json TEXT,
    state_hash TEXT,
    entity_hashes_json TEXT NOT NULL,
    claimed INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL,
    resolved_at INTEGER
);
CREATE INDEX ui_blocks_task ON ui_blocks(task_id, created_at);
CREATE INDEX ui_blocks_thread ON ui_blocks(assistant_thread_id, created_at);
CREATE INDEX ui_blocks_status ON ui_blocks(status);
CREATE INDEX ui_blocks_run ON ui_blocks(run_id);
CREATE INDEX ui_blocks_inbox ON ui_blocks(inbox_item_id) WHERE inbox_item_id IS NOT NULL;

-- An ordinary Inbox reply, replacement flag or task closure also retires the card.
CREATE TRIGGER expire_inbox_ui_block AFTER UPDATE ON inbox_items
WHEN NEW.done_at IS NOT NULL OR NEW.run_id IS NOT OLD.run_id OR NEW.kind <> OLD.kind
BEGIN
    UPDATE ui_blocks SET status = 'expired', resolved_at = NEW.updated_at
    WHERE inbox_item_id = NEW.id AND status = 'active';
END;
