-- Summaries of a bot's conversations (plan 51 §4.2 and §7, appendix C). Nothing is switched on:
-- while `company_settings.bot_chats_on` is 0 no row is made.
--
-- One row is one range of messages and one run at most. A range that failed or was stopped stays
-- so until the owner asks again.
-- `chat_task_id` is the conversation that uses the summary, `source_chat_id` the one that was
-- summarised. They differ for the start of a thread. `generation` is the source's.
-- `covers_seq` is the last message whose words can be in `text`. It can be after `through_seq`,
-- because a new summary takes the one before it along.
-- `reason` says why there is no text (`SummaryProblem`).
CREATE TABLE chat_summaries (
    id             INTEGER PRIMARY KEY,
    chat_task_id   TEXT NOT NULL REFERENCES bot_chats(task_id) ON DELETE CASCADE,
    kind           TEXT NOT NULL CHECK (kind IN ('older', 'start')),
    source_chat_id TEXT NOT NULL,
    generation     INTEGER NOT NULL,
    from_seq       INTEGER NOT NULL,
    through_seq    INTEGER NOT NULL,
    covers_seq     INTEGER,
    root_id        TEXT,
    run_id         TEXT,
    state          TEXT NOT NULL
        CHECK (state IN ('waiting', 'running', 'done', 'failed', 'stopped', 'late')),
    reason         TEXT,
    text           TEXT,
    created_at     INTEGER NOT NULL,
    ended_at       INTEGER,
    UNIQUE (chat_task_id, source_chat_id, generation, from_seq, through_seq),
    CHECK (from_seq <= through_seq),
    CHECK (state != 'done' OR (text IS NOT NULL AND covers_seq IS NOT NULL))
);
CREATE UNIQUE INDEX chat_summaries_one_open ON chat_summaries (chat_task_id)
    WHERE state IN ('waiting', 'running');
CREATE INDEX chat_summaries_source ON chat_summaries (source_chat_id, generation, covers_seq)
    WHERE state = 'done';
CREATE INDEX chat_summaries_run ON chat_summaries (run_id) WHERE run_id IS NOT NULL;

-- Whatever closes the input of a summary that waits (Stop, Start fresh, an archived bot) ends the
-- summary too.
CREATE TRIGGER chat_summary_withdrawn AFTER UPDATE OF state ON wake_causes
WHEN NEW.state = 'cancelled' AND NEW.source_kind IN ('summary', 'starting_summary')
BEGIN
    UPDATE chat_summaries SET state = 'stopped', reason = 'stopped',
        ended_at = CAST((julianday('now') - 2440587.5) * 86400000 AS INTEGER)
    WHERE id = CAST(NEW.source_id AS INTEGER) AND state = 'waiting';
END;

-- `chat_through_seq` is the last entry its conversation had when the run was admitted. What came
-- later is not in its prompt.
-- `refusal` says why no agent was started, so nobody has to read the error text.
ALTER TABLE runs ADD COLUMN chat_through_seq INTEGER;
ALTER TABLE runs ADD COLUMN refusal TEXT;
CREATE INDEX runs_conversation ON runs (origin_chat_id) WHERE origin_chat_id IS NOT NULL;

-- As in 0046, but a summary is not a reply. Its own row says how it ended.
DROP TRIGGER bot_chat_run;
CREATE TRIGGER bot_chat_run AFTER UPDATE OF status ON runs
WHEN OLD.status IN ('queued', 'running') AND NEW.status NOT IN ('queued', 'running')
    AND NEW.purpose IS NOT 'summary'
    AND EXISTS (SELECT 1 FROM bot_chats WHERE task_id = NEW.task_id AND deleted_at IS NULL
        AND epoch = coalesce(NEW.origin_chat_epoch, epoch))
BEGIN
    UPDATE bot_chats SET last_seq = last_seq + 1 WHERE task_id = NEW.task_id;
    INSERT INTO bot_chat_entries
        (chat_task_id, seq, generation, kind, ref_type, ref_id, run_id, low_trust, created_at)
    SELECT c.task_id, c.last_seq, coalesce(NEW.origin_chat_generation, c.generation),
           CASE NEW.status WHEN 'succeeded' THEN 'reply' ELSE 'failure' END, 'run', NEW.id, NEW.id,
           EXISTS (SELECT 1 FROM agents WHERE id = NEW.agent_id AND trust = 'low'),
           coalesce(NEW.finished_at, NEW.updated_at)
    FROM bot_chats c WHERE c.task_id = NEW.task_id;
END;
