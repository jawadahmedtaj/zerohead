CREATE TABLE roots (
    id TEXT PRIMARY KEY,
    kind TEXT NOT NULL CHECK (kind IN ('legacy','owner_message','owner_task','owner_instruction','routine','trigger','heartbeat')),
    source_key TEXT NOT NULL,
    used INTEGER NOT NULL DEFAULT 0 CHECK (used >= 0),
    allowed INTEGER NOT NULL DEFAULT 12 CHECK (allowed >= 12),
    bounded INTEGER NOT NULL DEFAULT 0 CHECK (bounded IN (0,1)),
    held INTEGER NOT NULL DEFAULT 0,
    revision INTEGER NOT NULL DEFAULT 0,
    owner_agent_id TEXT,
    return_task_id TEXT,
    created_at INTEGER NOT NULL,
    UNIQUE(kind, source_key)
);
CREATE TABLE root_extensions (
    root_id TEXT NOT NULL REFERENCES roots(id), request_id TEXT NOT NULL, from_revision INTEGER NOT NULL,
    PRIMARY KEY(root_id, request_id), UNIQUE(root_id, from_revision)
);
ALTER TABLE tasks ADD COLUMN origin_chat_id TEXT;
ALTER TABLE tasks ADD COLUMN origin_chat_generation INTEGER;
ALTER TABLE agent_reports ADD COLUMN source_run_id TEXT;
CREATE TABLE task_causes (
    task_id TEXT PRIMARY KEY REFERENCES tasks(id) ON DELETE CASCADE,
    root_id TEXT REFERENCES roots(id), source_run_id TEXT, chain_id TEXT,
    revision INTEGER NOT NULL DEFAULT 0
);
ALTER TABLE runs ADD COLUMN root_id TEXT REFERENCES roots(id);
ALTER TABLE runs ADD COLUMN origin TEXT;
ALTER TABLE runs ADD COLUMN purpose TEXT;
ALTER TABLE runs ADD COLUMN rate_class TEXT;
ALTER TABLE runs ADD COLUMN parent_run_id TEXT;
ALTER TABLE runs ADD COLUMN chain_id TEXT;
ALTER TABLE runs ADD COLUMN origin_chat_id TEXT;
ALTER TABLE runs ADD COLUMN origin_chat_generation INTEGER;
ALTER TABLE runs ADD COLUMN final_answer INTEGER NOT NULL DEFAULT 0;
CREATE INDEX runs_root ON runs(root_id);
ALTER TABLE wakeups ADD COLUMN root_id TEXT REFERENCES roots(id);
ALTER TABLE wakeups ADD COLUMN origin TEXT;
ALTER TABLE wakeups ADD COLUMN purpose TEXT;
ALTER TABLE wakeups ADD COLUMN rate_class TEXT;
ALTER TABLE wakeups ADD COLUMN parent_run_id TEXT;
ALTER TABLE wakeups ADD COLUMN chain_id TEXT;
ALTER TABLE wakeups ADD COLUMN cause_id INTEGER;
CREATE TABLE wake_causes (
    id INTEGER PRIMARY KEY,
    wakeup_id TEXT NOT NULL REFERENCES wakeups(id),
    root_id TEXT REFERENCES roots(id), origin TEXT NOT NULL, parent_run_id TEXT,
    source_kind TEXT NOT NULL, source_id TEXT NOT NULL,
    chain_id TEXT, origin_chat_id TEXT, origin_chat_generation INTEGER,
    reason TEXT NOT NULL, purpose TEXT NOT NULL, rate_class TEXT NOT NULL,
    state TEXT NOT NULL CHECK (state IN ('pending','claimed','done','interrupted','cancelled')),
    attempted_fallbacks TEXT NOT NULL DEFAULT '[]', created_at INTEGER NOT NULL,
    UNIQUE(source_kind,source_id,origin,root_id)
);
CREATE INDEX wake_inputs ON wake_causes(wakeup_id,state,id);
CREATE INDEX pending_root ON wake_causes(root_id) WHERE state='pending';
CREATE INDEX pending_retry ON wake_causes(parent_run_id) WHERE state='pending';
CREATE TABLE run_causes (
    run_id TEXT NOT NULL REFERENCES runs(id), cause_id INTEGER NOT NULL REFERENCES wake_causes(id),
    attempted_fallbacks TEXT NOT NULL, PRIMARY KEY(run_id,cause_id)
);
CREATE TABLE run_approvals (
    run_id TEXT NOT NULL REFERENCES runs(id), approval_id TEXT NOT NULL,
    PRIMARY KEY(run_id,approval_id)
);
CREATE INDEX claims_by_input ON run_causes(cause_id);

-- Freeze the old authority once. A task's existing edges, including a waiting
-- report, survive even if the creation wake has long since been consumed.
INSERT INTO roots(id,kind,source_key,return_task_id,created_at)
SELECT 'legacy:task:'||id,'legacy','task:'||id,id,created_at FROM tasks WHERE kind!='personal';
INSERT INTO task_causes(task_id,root_id)
SELECT return_task_id,id FROM roots;
UPDATE task_causes AS tc SET root_id='legacy:task:'||(
    SELECT source_task_id FROM agent_reports WHERE manager_task_id=tc.task_id LIMIT 1)
WHERE EXISTS (SELECT 1 FROM agent_reports a JOIN tasks t ON a.source_task_id=t.id
              WHERE a.manager_task_id=tc.task_id AND t.kind!='personal');
INSERT INTO roots(id,kind,source_key,created_at)
SELECT 'legacy:run:'||id,'legacy','run:'||id,created_at FROM runs
WHERE task_id IS NULL AND (status IN ('queued','running') OR id IN (SELECT run_id FROM approvals)
    OR id IN (SELECT run_id FROM ui_blocks WHERE status='active')
    OR id IN (SELECT run_id FROM wakeups WHERE status='claimed')
    OR id IN (SELECT run_id FROM inbox_items WHERE done_at IS NULL));
UPDATE runs SET root_id=CASE WHEN task_id IS NULL THEN 'legacy:run:'||id
    ELSE (SELECT root_id FROM task_causes WHERE task_id=runs.task_id) END,
    origin='legacy',rate_class='automatic',purpose=CASE WHEN (SELECT kind FROM tasks WHERE id=runs.task_id)='chat' THEN 'chat' ELSE 'work' END
WHERE status IN ('queued','running') OR id IN (SELECT run_id FROM approvals)
    OR id IN (SELECT run_id FROM ui_blocks WHERE status='active')
    OR id IN (SELECT run_id FROM wakeups WHERE status='claimed')
    OR id IN (SELECT run_id FROM inbox_items WHERE done_at IS NULL);
UPDATE roots SET used=(SELECT count(*) FROM runs WHERE root_id=roots.id);
INSERT INTO roots(id,kind,source_key,created_at)
SELECT 'legacy:wake:'||id,'legacy','wake:'||id,created_at FROM wakeups
WHERE task_id IS NULL AND status IN ('pending','claimed') AND run_id IS NULL;
UPDATE wakeups SET root_id=CASE WHEN run_id IS NOT NULL THEN (SELECT root_id FROM runs WHERE id=wakeups.run_id)
    WHEN task_id IS NOT NULL THEN (SELECT root_id FROM task_causes WHERE task_id=wakeups.task_id)
    ELSE 'legacy:wake:'||id END,
    origin='legacy',rate_class='automatic',purpose=CASE WHEN (SELECT kind FROM tasks WHERE id=wakeups.task_id)='chat' THEN 'chat' ELSE 'work' END
WHERE status IN ('pending','claimed');
INSERT INTO wake_causes(wakeup_id,root_id,origin,source_kind,source_id,reason,purpose,rate_class,state,attempted_fallbacks,created_at)
SELECT id,root_id,origin,'legacy',id,reason,purpose,rate_class,status,attempted_fallbacks,created_at
FROM wakeups WHERE status IN ('pending','claimed');
UPDATE wakeups SET cause_id=(SELECT id FROM wake_causes WHERE wakeup_id=wakeups.id)
WHERE status IN ('pending','claimed');
INSERT INTO run_causes SELECT r.id,w.cause_id,w.attempted_fallbacks FROM wakeups w JOIN runs r ON r.id=w.run_id WHERE w.status='claimed';
CREATE TABLE legacy_decisions (
    cause_id INTEGER NOT NULL REFERENCES wake_causes(id), approval_id TEXT NOT NULL,
    PRIMARY KEY(cause_id,approval_id)
);
INSERT INTO legacy_decisions SELECT w.cause_id,a.id FROM wakeups w JOIN approvals a
    ON w.agent_id=a.agent_id AND w.task_id IS a.task_id
    WHERE w.status='pending' AND a.status IN ('approved','rejected') AND a.included_in_run_id IS NULL;

-- All existing cancellation paths retire their pending inputs in the same write.
CREATE TRIGGER retire_wake_inputs AFTER UPDATE OF status ON wakeups WHEN NEW.status='done'
BEGIN
    UPDATE wake_causes SET state=CASE WHEN state='claimed' THEN 'done' ELSE 'cancelled' END
    WHERE wakeup_id=NEW.id AND state IN ('pending','claimed');
END;
