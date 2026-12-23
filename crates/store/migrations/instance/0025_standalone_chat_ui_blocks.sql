CREATE TABLE standalone_chat_ui_blocks (
    id TEXT PRIMARY KEY,
    chat_id TEXT NOT NULL REFERENCES standalone_chats(id) ON DELETE CASCADE,
    turn_id TEXT NOT NULL,
    kind TEXT NOT NULL CHECK(kind IN ('decision_card','metric_table','checklist_card')),
    status TEXT NOT NULL,
    payload_json TEXT NOT NULL CHECK(length(CAST(payload_json AS BLOB)) <= 32768),
    resolution_json TEXT,
    created_at INTEGER NOT NULL,
    resolved_at INTEGER
);
CREATE INDEX standalone_ui_chat ON standalone_chat_ui_blocks(chat_id, created_at);
CREATE INDEX standalone_ui_turn ON standalone_chat_ui_blocks(turn_id);
