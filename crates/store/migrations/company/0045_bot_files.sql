-- A bot's own files (plan 51 §6). `agents.instructions` stays the approved text of soul.md, and
-- `approved_notes` is the approved text of memory.md. `*_written_hash` is what zerohead last wrote
-- to the file. `*_writing_hash` is set just before a write, so a stop between the file and the
-- database is not read as someone else's edit.
CREATE TABLE bot_files (
    agent_id           TEXT PRIMARY KEY REFERENCES agents(id) ON DELETE CASCADE,
    soul_written_hash  TEXT,
    soul_writing_hash  TEXT,
    approved_notes     TEXT NOT NULL DEFAULT '',
    notes_author       TEXT,
    notes_updated_at   INTEGER,
    notes_written_hash TEXT,
    notes_writing_hash TEXT,
    revision           INTEGER NOT NULL DEFAULT 0,
    company_read       INTEGER NOT NULL DEFAULT 0
);

INSERT INTO bot_files (agent_id) SELECT id FROM agents WHERE deleted_at IS NULL;

-- Every way an agent is made or its instructions are changed goes through these, so no writer can
-- leave out the row or the revision.
CREATE TRIGGER bot_files_made AFTER INSERT ON agents BEGIN
    INSERT OR IGNORE INTO bot_files (agent_id) VALUES (NEW.id);
END;
CREATE TRIGGER bot_files_soul_changed AFTER UPDATE OF instructions ON agents
WHEN NEW.instructions IS NOT OLD.instructions BEGIN
    UPDATE bot_files SET revision = revision + 1 WHERE agent_id = NEW.id;
END;

-- What the owner is asked: a file changed outside zerohead, or a change a bot proposes.
CREATE TABLE bot_file_reviews (
    id            TEXT PRIMARY KEY,
    agent_id      TEXT NOT NULL REFERENCES agents(id) ON DELETE CASCADE,
    path          TEXT NOT NULL CHECK (path IN ('soul.md', 'memory.md')),
    source        TEXT NOT NULL CHECK (source IN ('outside', 'bot')),
    base_revision INTEGER NOT NULL,
    observed_hash TEXT,
    proposal_text TEXT,
    message       TEXT NOT NULL DEFAULT '',
    run_id        TEXT REFERENCES runs(id) ON DELETE SET NULL,
    state         TEXT NOT NULL DEFAULT 'open'
                  CHECK (state IN ('open', 'used', 'restored', 'ignored', 'closed')),
    created_at    INTEGER NOT NULL,
    updated_at    INTEGER NOT NULL
);
CREATE UNIQUE INDEX bot_file_reviews_one_open
    ON bot_file_reviews (agent_id, path, source) WHERE state = 'open';

-- A skill is a memory and a path: `company`, `agent:<id>`, or `legacy` when an old row cannot say.
-- `unsure` only lasts until the store looks at the agent's folder (`settle_skill_memories`).
CREATE TABLE skill_uses_new (
    id         TEXT PRIMARY KEY,
    repo_key   TEXT NOT NULL,
    skill_path TEXT NOT NULL,
    run_id     TEXT NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
    task_id    TEXT REFERENCES tasks(id) ON DELETE SET NULL,
    agent_id   TEXT NOT NULL REFERENCES agents(id) ON DELETE CASCADE,
    created_at INTEGER NOT NULL,
    UNIQUE(run_id, repo_key, skill_path)
);
INSERT INTO skill_uses_new (id, repo_key, skill_path, run_id, task_id, agent_id, created_at)
SELECT su.id,
       CASE WHEN su.skill_path LIKE 'external/%' OR su.skill_path LIKE 'teams/%' THEN 'company'
            WHEN a.independent = 1 THEN 'agent:' || a.id
            ELSE 'unsure' END,
       su.skill_path, su.run_id, su.task_id, su.agent_id, su.created_at
FROM skill_uses su JOIN agents a ON a.id = su.agent_id;
DROP TABLE skill_uses;
ALTER TABLE skill_uses_new RENAME TO skill_uses;
CREATE INDEX idx_skill_uses_path ON skill_uses (repo_key, skill_path, created_at DESC);
CREATE INDEX idx_skill_uses_run ON skill_uses (run_id);

ALTER TABLE run_feedback ADD COLUMN skill_repo_key TEXT;
UPDATE run_feedback SET skill_repo_key = (
    SELECT CASE WHEN run_feedback.skill_path LIKE 'external/%'
                  OR run_feedback.skill_path LIKE 'teams/%' THEN 'company'
                WHEN a.independent = 1 THEN 'agent:' || a.id
                ELSE 'unsure' END
    FROM runs r JOIN agents a ON a.id = r.agent_id WHERE r.id = run_feedback.run_id)
WHERE skill_path IS NOT NULL;
