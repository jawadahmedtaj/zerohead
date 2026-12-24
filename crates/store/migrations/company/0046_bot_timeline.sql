-- Chats and threads of a bot (plan 51 §4, §4.2, appendices B, C and H). Nothing is switched on:
-- `company_settings.bot_chats_on` stays 0, and today's Assistants work as before.
--
-- A conversation is a task of kind `chat`. What is said in it stays where it is: a message in
-- `task_comments`, a reply in `runs.result_text`, a request in `approvals`, a card in `ui_blocks`.
-- An entry only points there. `bot_chat_entries.text` holds words that have no other row, such as
-- a text the owner brought over from a thread. `low_trust` is copied, because the trust of an
-- agent can change later and must not change what its old words are.
ALTER TABLE company_settings ADD COLUMN bot_chats_on INTEGER NOT NULL DEFAULT 0;

-- The owner's settings of a bot. No row means the start values.
CREATE TABLE bots (
    agent_id       TEXT PRIMARY KEY REFERENCES agents(id) ON DELETE CASCADE,
    pinned         INTEGER NOT NULL DEFAULT 0 CHECK (pinned IN (0, 1)),
    muted          INTEGER NOT NULL DEFAULT 0 CHECK (muted IN (0, 1)),
    lead           INTEGER NOT NULL DEFAULT 0 CHECK (lead IN (0, 1)),
    threads_return TEXT NOT NULL DEFAULT 'ask' CHECK (threads_return IN ('ask', 'always')),
    owner_per_hour INTEGER NOT NULL DEFAULT 60 CHECK (owner_per_hour > 0)
);
CREATE UNIQUE INDEX bots_one_lead ON bots (lead) WHERE lead = 1;

-- `is_main` is its own column because a bot can have old threads and no main chat yet. Then
-- `main_task_id` is empty in both.
-- `generation` goes up with Start fresh: what came before is not given to the model any more.
-- `epoch` goes up when everything the conversation started is ended (stop, archive, delete).
CREATE TABLE bot_chats (
    task_id             TEXT PRIMARY KEY REFERENCES tasks(id) ON DELETE CASCADE,
    agent_id            TEXT NOT NULL REFERENCES agents(id),
    is_main             INTEGER NOT NULL DEFAULT 0 CHECK (is_main IN (0, 1)),
    main_task_id        TEXT REFERENCES bot_chats(task_id),
    -- What the conversation starts from. The source is fixed when the thread is made.
    context_source      TEXT NOT NULL DEFAULT 'none',
    context_text        TEXT,
    source_chat_id      TEXT,
    source_generation   INTEGER,
    source_through_seq  INTEGER,
    title_source        TEXT NOT NULL DEFAULT 'auto',
    archived_at         INTEGER,
    deleted_at          INTEGER,
    last_seq            INTEGER NOT NULL DEFAULT 0,
    last_read_seq       INTEGER NOT NULL DEFAULT 0,
    delivered_seq       INTEGER NOT NULL DEFAULT 0,
    context_from_seq    INTEGER NOT NULL DEFAULT 0,
    summary             TEXT,
    summary_through_seq INTEGER NOT NULL DEFAULT 0,
    generation          INTEGER NOT NULL DEFAULT 1,
    epoch               INTEGER NOT NULL DEFAULT 1,
    started_by_run_id   TEXT,
    brief               TEXT,
    created_at          INTEGER NOT NULL,
    CHECK (is_main = 0 OR main_task_id IS NULL),
    CHECK (last_read_seq <= last_seq AND delivered_seq <= last_seq)
);
CREATE UNIQUE INDEX bot_chats_one_main ON bot_chats (agent_id) WHERE is_main = 1;
CREATE INDEX bot_chats_agent ON bot_chats (agent_id);

-- `kind`, `ref_type` and `context_source` have no CHECK, so a later kind needs no new table.
-- Rust is the only writer besides the triggers below (`BotEntryKind`, `BotEntryRef`).
CREATE TABLE bot_chat_entries (
    chat_task_id   TEXT NOT NULL REFERENCES bot_chats(task_id) ON DELETE CASCADE,
    seq            INTEGER NOT NULL,
    generation     INTEGER NOT NULL,
    kind           TEXT NOT NULL,
    ref_type       TEXT,
    ref_id         TEXT,
    text           TEXT,
    source_chat_id TEXT,
    run_id         TEXT,
    reply_to_seq   INTEGER,
    low_trust      INTEGER NOT NULL DEFAULT 0,
    created_at     INTEGER NOT NULL,
    PRIMARY KEY (chat_task_id, seq),
    CHECK ((ref_type IS NULL) = (ref_id IS NULL))
) WITHOUT ROWID;
CREATE UNIQUE INDEX bot_chat_entries_ref ON bot_chat_entries (chat_task_id, ref_type, ref_id, kind)
    WHERE ref_id IS NOT NULL;

-- A repeated request with the same key gets the first answer. `payload` is a hash of the request.
CREATE TABLE bot_chat_sends (
    agent_id   TEXT NOT NULL REFERENCES agents(id) ON DELETE CASCADE,
    key        TEXT NOT NULL,
    payload    TEXT NOT NULL,
    task_id    TEXT NOT NULL REFERENCES bot_chats(task_id) ON DELETE CASCADE,
    seq        INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (agent_id, key)
) WITHOUT ROWID;
CREATE INDEX bot_chat_sends_chat ON bot_chat_sends (task_id);

CREATE TABLE bot_chat_stars (
    chat_task_id TEXT NOT NULL,
    seq          INTEGER NOT NULL,
    created_at   INTEGER NOT NULL,
    PRIMARY KEY (chat_task_id, seq),
    FOREIGN KEY (chat_task_id, seq) REFERENCES bot_chat_entries(chat_task_id, seq) ON DELETE CASCADE
) WITHOUT ROWID;

-- Which entries a run was started for, and which start each of them belongs to.
CREATE TABLE bot_chat_run_inputs (
    run_id       TEXT NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
    chat_task_id TEXT NOT NULL,
    seq          INTEGER NOT NULL,
    root_id      TEXT,
    generation   INTEGER NOT NULL,
    PRIMARY KEY (run_id, chat_task_id, seq),
    FOREIGN KEY (chat_task_id, seq) REFERENCES bot_chat_entries(chat_task_id, seq) ON DELETE CASCADE
) WITHOUT ROWID;
CREATE INDEX bot_chat_run_inputs_entry ON bot_chat_run_inputs (chat_task_id, seq);

-- A captured note belongs to the work of its own message and not to the whole chat.
CREATE TABLE bot_chat_captures (
    chat_task_id TEXT NOT NULL,
    seq          INTEGER NOT NULL,
    root_id      TEXT NOT NULL,
    note_path    TEXT NOT NULL,
    created_at   INTEGER NOT NULL,
    PRIMARY KEY (chat_task_id, seq),
    FOREIGN KEY (chat_task_id, seq) REFERENCES bot_chat_entries(chat_task_id, seq) ON DELETE CASCADE
) WITHOUT ROWID;
CREATE INDEX bot_chat_captures_root ON bot_chat_captures (root_id);

-- `tasks`, `runs` and `wake_causes` have their conversation since 0043. The epoch tells a run that
-- was still going when its conversation was ended.
ALTER TABLE tasks ADD COLUMN origin_chat_epoch INTEGER;
ALTER TABLE runs ADD COLUMN origin_chat_epoch INTEGER;
ALTER TABLE approvals ADD COLUMN origin_chat_id TEXT;
ALTER TABLE approvals ADD COLUMN origin_chat_generation INTEGER;
CREATE INDEX tasks_conversation ON tasks (origin_chat_id) WHERE origin_chat_id IS NOT NULL;
CREATE INDEX approvals_conversation ON approvals (origin_chat_id) WHERE origin_chat_id IS NOT NULL;

-- Many places write chats, messages, results, requests and cards. Triggers cover all of them, in
-- the transaction of the row itself, so an entry that cannot be written fails that row too.
CREATE TRIGGER bot_chat_made AFTER INSERT ON tasks
WHEN NEW.kind = 'chat' AND NEW.assignee_agent_id IS NOT NULL
BEGIN
    INSERT INTO bot_chats (task_id, agent_id, is_main, main_task_id, archived_at, created_at)
    SELECT NEW.id, NEW.assignee_agent_id, m.task_id IS NULL, m.task_id,
           CASE WHEN NEW.status IN ('done', 'cancelled') THEN NEW.updated_at END, NEW.created_at
    FROM (SELECT 1) LEFT JOIN bot_chats m ON m.agent_id = NEW.assignee_agent_id AND m.is_main = 1;
    UPDATE bot_chats SET main_task_id = NEW.id
    WHERE agent_id = NEW.assignee_agent_id AND is_main = 0 AND main_task_id IS NULL;
    UPDATE tasks SET origin_chat_id = NEW.id, origin_chat_generation = 1, origin_chat_epoch = 1
    WHERE id = NEW.id;
END;

CREATE TRIGGER bot_chat_closed AFTER UPDATE OF status ON tasks
WHEN NEW.kind = 'chat' AND NEW.status IS NOT OLD.status
BEGIN
    UPDATE bot_chats SET archived_at = CASE WHEN NEW.status IN ('done', 'cancelled')
        THEN coalesce(archived_at, NEW.updated_at) END
    WHERE task_id = NEW.id;
END;

-- A chat given to another agent becomes a thread there, or its main chat when it has none.
CREATE TRIGGER bot_chat_moved AFTER UPDATE OF assignee_agent_id ON tasks
WHEN NEW.kind = 'chat' AND NEW.assignee_agent_id IS NOT OLD.assignee_agent_id
    AND NEW.assignee_agent_id IS NOT NULL
BEGIN
    UPDATE bot_chats SET main_task_id = NULL WHERE main_task_id = NEW.id;
    UPDATE bot_chats SET agent_id = NEW.assignee_agent_id, is_main = 0, main_task_id =
        (SELECT task_id FROM bot_chats WHERE agent_id = NEW.assignee_agent_id AND is_main = 1)
    WHERE task_id = NEW.id;
    UPDATE bot_chats SET is_main = 1 WHERE task_id = NEW.id AND main_task_id IS NULL;
    UPDATE bot_chats SET main_task_id = NEW.id
    WHERE agent_id = NEW.assignee_agent_id AND is_main = 0 AND main_task_id IS NULL;
END;

CREATE TRIGGER bot_chat_comment AFTER INSERT ON task_comments
WHEN EXISTS (SELECT 1 FROM bot_chats WHERE task_id = NEW.task_id AND deleted_at IS NULL)
BEGIN
    UPDATE bot_chats SET last_seq = last_seq + 1 WHERE task_id = NEW.task_id;
    INSERT INTO bot_chat_entries
        (chat_task_id, seq, generation, kind, ref_type, ref_id, low_trust, created_at)
    SELECT c.task_id, c.last_seq, c.generation,
           CASE WHEN NEW.author = 'user' THEN 'owner'
                WHEN NEW.author = 'agent:' || c.agent_id THEN 'reply'
                WHEN NEW.author LIKE 'agent:%' THEN 'message'
                ELSE 'notice' END,
           'comment', NEW.id,
           NEW.author LIKE 'agent:%' AND EXISTS
               (SELECT 1 FROM agents WHERE id = substr(NEW.author, 7) AND trust = 'low'),
           NEW.created_at
    FROM bot_chats c WHERE c.task_id = NEW.task_id;
END;

-- Every run that ended is an entry, also one that a fallback model tried again: it cost something.
-- A run whose conversation was ended while it was going is none.
CREATE TRIGGER bot_chat_run AFTER UPDATE OF status ON runs
WHEN OLD.status IN ('queued', 'running') AND NEW.status NOT IN ('queued', 'running')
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

CREATE TRIGGER bot_chat_request AFTER INSERT ON approvals
BEGIN
    UPDATE approvals SET (origin_chat_id, origin_chat_generation) =
        (SELECT chat, generation FROM (
            SELECT 1 AS place, origin_chat_id AS chat, origin_chat_generation AS generation
            FROM runs WHERE id = NEW.run_id
            UNION ALL
            SELECT 2, origin_chat_id, origin_chat_generation FROM tasks WHERE id = NEW.task_id)
         WHERE chat IS NOT NULL ORDER BY place LIMIT 1)
    WHERE id = NEW.id;
    UPDATE bot_chats SET last_seq = last_seq + 1
    WHERE deleted_at IS NULL
      AND task_id = coalesce(NEW.task_id, (SELECT task_id FROM runs WHERE id = NEW.run_id));
    INSERT INTO bot_chat_entries
        (chat_task_id, seq, generation, kind, ref_type, ref_id, run_id, created_at)
    SELECT c.task_id, c.last_seq, coalesce(r.origin_chat_generation, c.generation), 'request',
           'approval', NEW.id, NEW.run_id, NEW.created_at
    FROM bot_chats c LEFT JOIN runs r ON r.id = NEW.run_id
    WHERE c.deleted_at IS NULL AND c.task_id = coalesce(NEW.task_id, r.task_id);
END;

CREATE TRIGGER bot_chat_card AFTER INSERT ON ui_blocks
WHEN EXISTS (SELECT 1 FROM bot_chats
    WHERE task_id = coalesce(NEW.assistant_thread_id, NEW.task_id) AND deleted_at IS NULL)
BEGIN
    UPDATE bot_chats SET last_seq = last_seq + 1
    WHERE task_id = coalesce(NEW.assistant_thread_id, NEW.task_id);
    INSERT INTO bot_chat_entries
        (chat_task_id, seq, generation, kind, ref_type, ref_id, run_id, low_trust, created_at)
    SELECT c.task_id, c.last_seq, coalesce(r.origin_chat_generation, c.generation), 'card',
           'ui_block', NEW.id, NEW.run_id,
           EXISTS (SELECT 1 FROM agents WHERE id = NEW.agent_id AND trust = 'low'), NEW.created_at
    FROM bot_chats c LEFT JOIN runs r ON r.id = NEW.run_id
    WHERE c.task_id = coalesce(NEW.assistant_thread_id, NEW.task_id);
END;

-- The owner lets a bot that works on its own read company memory. That ends when it joins the
-- team, or the access would be open again, unasked, when it leaves.
CREATE TRIGGER bot_company_read_ends AFTER UPDATE OF independent ON agents
WHEN OLD.independent = 1 AND NEW.independent = 0
BEGIN
    UPDATE bot_files SET company_read = 0, revision = revision + 1
    WHERE agent_id = NEW.id AND company_read = 1;
END;

-- fill
-- Everything below is also what `CompanyDb::reconcile_bot_chats` runs, so it adds only what is
-- missing and can run any number of times. It makes no wake-up and starts no run. Of the older
-- columns it fills only the conversation (0043) of chats and of the inputs that wait in them.
INSERT OR IGNORE INTO bot_chats (task_id, agent_id, archived_at, created_at)
SELECT id, assignee_agent_id, CASE WHEN status IN ('done', 'cancelled') THEN updated_at END, created_at
FROM tasks WHERE kind = 'chat' AND assignee_agent_id IS NOT NULL;

-- The newest open conversation is the main chat, and the ID settles equal times. Once chats are
-- switched on, a main chat is permanent and never chosen again.
UPDATE bot_chats SET is_main = 0
WHERE is_main = 1 AND (SELECT bot_chats_on FROM company_settings WHERE id = 1) = 0;
UPDATE bot_chats SET is_main = 1, main_task_id = NULL
WHERE (SELECT bot_chats_on FROM company_settings WHERE id = 1) = 0 AND task_id IN (
    SELECT task_id FROM (
        SELECT c.task_id, row_number() OVER (PARTITION BY c.agent_id
            ORDER BY coalesce(t.last_message_at, t.updated_at) DESC, t.id DESC) AS place
        FROM bot_chats c JOIN tasks t ON t.id = c.task_id
        WHERE c.archived_at IS NULL AND c.deleted_at IS NULL)
    WHERE place = 1);
UPDATE bot_chats AS c SET main_task_id =
    (SELECT m.task_id FROM bot_chats m WHERE m.agent_id = c.agent_id AND m.is_main = 1)
WHERE is_main = 0;

-- A chat is its own conversation. Its waiting inputs must say the same, or they would be held.
UPDATE tasks SET (origin_chat_id, origin_chat_generation, origin_chat_epoch) =
    (SELECT task_id, generation, epoch FROM bot_chats WHERE task_id = tasks.id)
WHERE kind = 'chat' AND origin_chat_id IS NULL AND id IN (SELECT task_id FROM bot_chats);
UPDATE wake_causes SET (origin_chat_id, origin_chat_generation) =
    (SELECT c.task_id, c.generation FROM wakeups w JOIN bot_chats c ON c.task_id = w.task_id
     WHERE w.id = wake_causes.wakeup_id)
WHERE state = 'pending' AND origin_chat_id IS NULL AND wakeup_id IN (
    SELECT w.id FROM wakeups w JOIN bot_chats c ON c.task_id = w.task_id WHERE w.status = 'pending');

-- In order of time. In the same millisecond messages come first in the order they are listed today,
-- then what was asked and shown during a run, then the run, then what zerohead said about it.
-- What an agent was trusted with earlier is not recorded, so old words get its trust of today,
-- which is also what today's prompts go by.
INSERT INTO bot_chat_entries
    (chat_task_id, seq, generation, kind, ref_type, ref_id, run_id, low_trust, created_at)
SELECT c.task_id,
       c.last_seq + row_number() OVER (PARTITION BY c.task_id ORDER BY s.at, s.place, s.ref_id),
       coalesce(s.generation, c.generation),
       CASE WHEN s.kind != 'agent' THEN s.kind WHEN s.agent_id = c.agent_id THEN 'reply'
            ELSE 'message' END,
       s.ref_type, s.ref_id, s.run_id, coalesce(a.trust = 'low', 0), s.at
FROM (
    SELECT task_id AS chat, created_at AS at, iif(author = 'system', 4, 0) AS place,
           CASE author WHEN 'user' THEN 'owner' WHEN 'system' THEN 'notice' ELSE 'agent' END AS kind,
           'comment' AS ref_type, id AS ref_id, NULL AS run_id, NULL AS generation, NULL AS epoch,
           iif(author LIKE 'agent:%', substr(author, 7), NULL) AS agent_id
    FROM task_comments WHERE task_id IN (SELECT task_id FROM bot_chats)
    UNION ALL
    SELECT task_id, coalesce(finished_at, updated_at), 3, iif(status = 'succeeded', 'reply', 'failure'),
           'run', id, id, origin_chat_generation, origin_chat_epoch, agent_id
    FROM runs WHERE task_id IN (SELECT task_id FROM bot_chats) AND status NOT IN ('queued', 'running')
        AND purpose IS NOT 'summary'
    UNION ALL
    SELECT coalesce(p.task_id, r.task_id), p.created_at, 1, 'request', 'approval', p.id, p.run_id,
           r.origin_chat_generation, NULL, NULL
    FROM approvals p LEFT JOIN runs r ON r.id = p.run_id
    UNION ALL
    SELECT coalesce(b.assistant_thread_id, b.task_id), b.created_at, 2, 'card', 'ui_block', b.id,
           b.run_id, r.origin_chat_generation, NULL, b.agent_id
    FROM ui_blocks b LEFT JOIN runs r ON r.id = b.run_id
) s JOIN bot_chats c ON c.task_id = s.chat LEFT JOIN agents a ON a.id = s.agent_id
WHERE c.deleted_at IS NULL AND c.epoch = coalesce(s.epoch, c.epoch)
  AND NOT EXISTS (SELECT 1 FROM bot_chat_entries e
      WHERE e.chat_task_id = s.chat AND e.ref_type = s.ref_type AND e.ref_id = s.ref_id);

-- What was there before counts as read and as given to the model. A message that still waits keeps
-- its pending input, and the run that takes it records it in `bot_chat_run_inputs`.
UPDATE bot_chats AS c SET (last_seq, last_read_seq, delivered_seq) =
    (SELECT max(seq), max(seq), max(seq) FROM bot_chat_entries WHERE chat_task_id = c.task_id)
WHERE last_seq < (SELECT max(seq) FROM bot_chat_entries WHERE chat_task_id = c.task_id);
