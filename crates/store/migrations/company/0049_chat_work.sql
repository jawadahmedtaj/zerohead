-- Work a chat hands off, and what comes back (plan 51 §4, §4.2 and §5, appendices C and D).
--
-- One row is one hand-off and one `generation`, which is one try. It is over when its result was
-- given back, or when nobody waits for it any more. The owner's Retry makes the next one, and so
-- does opening the task again before its result went back. A result comes back once for each.
--
-- `kind` is 'self_work' for work a bot gives itself (`start_thread`, `start_work`, Continue as
-- work). 'ask' is for another bot, which comes later and needs no second table.
-- `source_chat_id` is the conversation that asked. `thread_id` is the thread that was made for the
-- work, and empty when the work belongs to the conversation that asked.
-- `state`:
--   open       it is not over. Waiting for the owner, for money or for a review is not an end.
--   ended      it is over, and other work of the same run is not. All of it returns together.
--   held       it is over, and waits until the owner brings it over or dismisses it.
--   released   the result is in the conversation that asked, with the wake-up for one reply.
--   dismissed  nobody waits for it: the owner said so, or it was stopped.
--   replaced   it was tried or opened again, and the next generation is what counts.
-- `ended` says how it ended. `result_run_id` is the run whose words are the result.
-- `after_run_id` is the newest run of the task when this try began. Only newer ones belong to it.
CREATE TABLE handoffs (
    id                TEXT NOT NULL,
    generation        INTEGER NOT NULL DEFAULT 1,
    kind              TEXT NOT NULL CHECK (kind IN ('self_work', 'ask')),
    asking_run_id     TEXT NOT NULL,
    asking_agent_id   TEXT NOT NULL REFERENCES agents(id),
    source_chat_id    TEXT NOT NULL,
    source_generation INTEGER NOT NULL,
    target_agent_id   TEXT NOT NULL REFERENCES agents(id),
    thread_id         TEXT,
    task_id           TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    root_id           TEXT NOT NULL REFERENCES roots(id),
    state             TEXT NOT NULL DEFAULT 'open' CHECK (state IN
        ('open', 'ended', 'held', 'released', 'dismissed', 'replaced')),
    ended             TEXT CHECK (ended IN ('done', 'failed', 'stopped')),
    result_run_id     TEXT,
    after_run_id      TEXT,
    ended_at          INTEGER,
    stalled_at        INTEGER,
    created_at        INTEGER NOT NULL,
    PRIMARY KEY (id, generation)
) WITHOUT ROWID;
CREATE UNIQUE INDEX handoffs_of_task ON handoffs (task_id) WHERE state != 'replaced';
CREATE INDEX handoffs_of_run ON handoffs (asking_run_id);
CREATE INDEX handoffs_of_thread ON handoffs (thread_id) WHERE thread_id IS NOT NULL;
-- The scheduler looks at these in every pass, so it must find only what could be over.
CREATE INDEX handoffs_open ON handoffs (created_at) WHERE state = 'open';
CREATE INDEX handoffs_ended ON handoffs (asking_run_id) WHERE state = 'ended';
CREATE INDEX wakeups_task ON wakeups (task_id) WHERE task_id IS NOT NULL;
CREATE INDEX approvals_waiting ON approvals (task_id) WHERE status = 'pending';
CREATE INDEX handoffs_news ON handoffs (ended_at) WHERE ended_at IS NOT NULL;

-- Conversations that changed in a transaction about something else, as `changed_roots` keeps for
-- starts. Whoever announces that transaction takes them, and the next pass of the scheduler takes
-- what a crash left.
CREATE TABLE changed_chats (id TEXT PRIMARY KEY) WITHOUT ROWID;

-- A thread the bot started needs the owner: its main chat says so. The line has no words of the
-- thread, and a line is never given to the bot.
CREATE TRIGGER thread_needs_owner AFTER INSERT ON inbox_items
WHEN NEW.done_at IS NULL
    AND NEW.kind IN ('approval', 'question', 'action_needed', 'decision', 'run_limit')
BEGIN
    INSERT OR IGNORE INTO changed_chats
    SELECT main_task_id FROM bot_chats
    WHERE started_by_run_id IS NOT NULL AND archived_at IS NULL AND deleted_at IS NULL
      AND main_task_id IS NOT NULL AND task_id = coalesce(
        (SELECT origin_chat_id FROM runs WHERE id = NEW.run_id),
        (SELECT origin_chat_id FROM approvals WHERE id = NEW.approval_id),
        (SELECT origin_chat_id FROM tasks WHERE id = NEW.task_id));
    UPDATE bot_chats SET last_seq = last_seq + 1 WHERE task_id = (
        SELECT main_task_id FROM bot_chats
        WHERE started_by_run_id IS NOT NULL AND archived_at IS NULL AND deleted_at IS NULL
          AND task_id = coalesce(
            (SELECT origin_chat_id FROM runs WHERE id = NEW.run_id),
            (SELECT origin_chat_id FROM approvals WHERE id = NEW.approval_id),
            (SELECT origin_chat_id FROM tasks WHERE id = NEW.task_id)));
    INSERT INTO bot_chat_entries
        (chat_task_id, seq, generation, kind, text, source_chat_id, created_at)
    SELECT m.task_id, m.last_seq, m.generation, 'note', 'This thread needs you.', c.task_id,
        NEW.created_at
    FROM bot_chats c JOIN bot_chats m ON m.task_id = c.main_task_id
    WHERE c.started_by_run_id IS NOT NULL AND c.archived_at IS NULL AND c.deleted_at IS NULL
      AND c.task_id = coalesce(
        (SELECT origin_chat_id FROM runs WHERE id = NEW.run_id),
        (SELECT origin_chat_id FROM approvals WHERE id = NEW.approval_id),
        (SELECT origin_chat_id FROM tasks WHERE id = NEW.task_id));
END;
