CREATE TABLE standalone_chat_attachments_new (
    id          TEXT PRIMARY KEY,
    chat_id     TEXT NOT NULL REFERENCES standalone_chats(id) ON DELETE CASCADE,
    message_id  TEXT NOT NULL REFERENCES standalone_chat_messages(id) ON DELETE CASCADE,
    kind        TEXT NOT NULL CHECK (kind IN ('image', 'video', 'audio', 'link')),
    title       TEXT NOT NULL,
    caption     TEXT,
    mime_type   TEXT,
    file_name   TEXT,
    bytes       INTEGER,
    sha256      TEXT,
    url         TEXT,
    created_at  INTEGER NOT NULL,
    CHECK (
        (kind = 'link' AND url IS NOT NULL AND file_name IS NULL AND mime_type IS NULL AND bytes IS NULL)
        OR
        (kind IN ('image', 'video', 'audio') AND url IS NULL AND file_name IS NOT NULL AND mime_type IS NOT NULL AND bytes > 0)
    )
);

INSERT INTO standalone_chat_attachments_new SELECT * FROM standalone_chat_attachments;
DROP TABLE standalone_chat_attachments;
ALTER TABLE standalone_chat_attachments_new RENAME TO standalone_chat_attachments;

CREATE INDEX idx_standalone_chat_attachments_chat
    ON standalone_chat_attachments (chat_id, created_at ASC, id ASC);

CREATE INDEX idx_standalone_chat_attachments_message
    ON standalone_chat_attachments (message_id, created_at ASC, id ASC);
