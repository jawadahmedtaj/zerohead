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
