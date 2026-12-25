-- Only chat tasks have a tool choice. Capture the permission at admission, so a later
-- switch cannot grant tools to a run that started with Answer only.
ALTER TABLE bot_chats ADD COLUMN adapter_override TEXT;
ALTER TABLE bot_chats ADD COLUMN answer_only INTEGER NOT NULL DEFAULT 0;
ALTER TABLE runs ADD COLUMN answer_only INTEGER NOT NULL DEFAULT 0;

CREATE TRIGGER inherit_answer_only AFTER INSERT ON bot_chats
WHEN NEW.main_task_id IS NOT NULL
BEGIN
    UPDATE bot_chats SET answer_only = (SELECT answer_only FROM bot_chats
        WHERE task_id = NEW.main_task_id) WHERE task_id = NEW.task_id;
END;

CREATE TRIGGER admit_answer_only AFTER INSERT ON runs
WHEN EXISTS (SELECT 1 FROM bot_chats WHERE task_id = NEW.task_id AND answer_only = 1)
BEGIN
    UPDATE runs SET answer_only = 1 WHERE id = NEW.id;
END;

CREATE TABLE chat_tasks (
    chat_task_id TEXT NOT NULL REFERENCES bot_chats(task_id),
    key TEXT NOT NULL,
    seq INTEGER NOT NULL,
    task_id TEXT NOT NULL,
    PRIMARY KEY(chat_task_id, key)
) WITHOUT ROWID;

-- Frozen text only, never a session, an invocation, a file path or an old tool grant.
ALTER TABLE bot_chats ADD COLUMN starting_words TEXT;
CREATE TRIGGER forget_start AFTER UPDATE OF generation, deleted_at, context_text ON bot_chats
WHEN OLD.starting_words IS NOT NULL AND (NEW.deleted_at IS NOT NULL OR NEW.context_text IS NOT NULL
    OR OLD.generation != NEW.generation)
BEGIN
    UPDATE bot_chats SET starting_words = NULL WHERE task_id = NEW.task_id;
END;

-- Keep only safe storage names until the unlink succeeds, including across a restart.
CREATE TABLE chat_file_removals (
    kind TEXT NOT NULL, name TEXT NOT NULL,
    PRIMARY KEY(kind,name)
) WITHOUT ROWID;

-- Reconciliation also visits old approvals and pre-epoch runs. A retained
-- accounting record cannot make its entry come back on the next restart.
ALTER TABLE runs ADD COLUMN chat_cleared INTEGER NOT NULL DEFAULT 0;
CREATE TRIGGER keep_chat_cleared BEFORE INSERT ON bot_chat_entries
WHEN NEW.run_id IS NOT NULL AND EXISTS (
    SELECT 1 FROM runs WHERE id=NEW.run_id AND task_id=NEW.chat_task_id AND chat_cleared=1
)
BEGIN
    SELECT RAISE(IGNORE);
END;
