-- Bots that ask each other for work (plan 51 §5, appendix D). A request that was sent is a row of
-- `handoffs` of kind 'ask' with a normal task. What was asked, and a request that still waits for
-- the owner or was refused, is here.

-- Who may ask whom without a question. `off` counts before the pairs.
CREATE TABLE handoff_settings (
    id       INTEGER PRIMARY KEY CHECK (id = 1),
    mode     TEXT NOT NULL DEFAULT 'team' CHECK (mode IN ('off', 'team', 'company')),
    -- Nothing new is asked, and results wait here until it is off again.
    paused   INTEGER NOT NULL DEFAULT 0,
    revision INTEGER NOT NULL DEFAULT 0
);
INSERT INTO handoff_settings (id) VALUES (1);

-- The owner chose "Always allow" for this direction. It is about work and never about an action
-- outside.
CREATE TABLE handoff_pairs (
    from_agent_id TEXT NOT NULL REFERENCES agents(id) ON DELETE CASCADE,
    to_agent_id   TEXT NOT NULL REFERENCES agents(id) ON DELETE CASCADE,
    created_at    INTEGER NOT NULL,
    PRIMARY KEY (from_agent_id, to_agent_id)
) WITHOUT ROWID;

-- `source_id` is the chat it was asked in (`in_chat`), whose result comes back as an entry, or the
-- task, which gets the new task as a part and is woken when all of its parts are over.
-- `state`:
--   waiting  the owner is asked (`approval_id`), and nothing was made.
--   sent     it became the task of the row of `handoffs` with the same ID.
--   refused  it was never sent, and the bot that asked was not told yet. `why` says why.
--   told     it was never sent, and there is nothing left to say.
-- `why` is also set on one that was sent, when the bot that was asked was archived before the end,
-- or runs the owner's script or web service now, so that nothing more is started (`program`).
CREATE TABLE handoff_asks (
    id                TEXT PRIMARY KEY,
    asking_run_id     TEXT NOT NULL,
    asking_agent_id   TEXT NOT NULL REFERENCES agents(id),
    target_agent_id   TEXT NOT NULL REFERENCES agents(id),
    source_id         TEXT NOT NULL,
    source_generation INTEGER NOT NULL,
    in_chat           INTEGER NOT NULL,
    root_id           TEXT NOT NULL REFERENCES roots(id),
    what              TEXT NOT NULL,
    brief             TEXT NOT NULL,
    done_when         TEXT,
    reply             TEXT NOT NULL CHECK (reply IN ('result', 'advice', 'none')),
    -- IDs of attachments: the originals until it is sent, and then the copies on its task.
    files             TEXT NOT NULL DEFAULT '[]',
    approval_id       TEXT,
    -- The question to the owner was about a script or a web service.
    to_program        INTEGER NOT NULL DEFAULT 0,
    state             TEXT NOT NULL CHECK (state IN ('waiting', 'sent', 'refused', 'told')),
    why               TEXT CHECK (why IN ('owner', 'stopped', 'archived', 'program')),
    created_at        INTEGER NOT NULL,
    answered_at       INTEGER
);
CREATE INDEX handoff_asks_run ON handoff_asks (asking_run_id);
CREATE INDEX handoff_asks_source ON handoff_asks (source_id);
CREATE UNIQUE INDEX handoff_asks_approval ON handoff_asks (approval_id) WHERE approval_id IS NOT NULL;
-- The scheduler looks for these in every pass.
CREATE INDEX handoff_asks_unsent ON handoff_asks (state) WHERE state IN ('waiting', 'refused');

-- An agent could name the kind of its request freely. This one is only zerohead's own from now on,
-- so an old one gets the ordinary kind and can still be answered.
UPDATE approvals SET kind = 'approval' WHERE lower(trim(kind)) = 'ask_bot';

-- The request an approval of kind `ask_bot` is about (JSON).
ALTER TABLE approvals ADD COLUMN ask TEXT;
