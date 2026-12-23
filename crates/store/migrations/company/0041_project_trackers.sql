CREATE TABLE tracker_integrations (
    id TEXT PRIMARY KEY,
    kind TEXT NOT NULL,
    name TEXT NOT NULL,
    auth_kind TEXT NOT NULL,
    sealed_credentials TEXT NOT NULL CHECK(sealed_credentials GLOB 'v1.?*'),
    sealed_webhook_secret TEXT CHECK(sealed_webhook_secret GLOB 'v1.?*'),
    workspace_id TEXT NOT NULL,
    workspace_name TEXT NOT NULL,
    sync_mode TEXT NOT NULL DEFAULT 'approval_required' CHECK(sync_mode IN ('approval_required','auto_sync')),
    poll_interval_s INTEGER NOT NULL DEFAULT 120 CHECK (poll_interval_s BETWEEN 30 AND 3600),
    pull_enabled INTEGER NOT NULL DEFAULT 1,
    push_status_enabled INTEGER NOT NULL DEFAULT 1,
    push_comments_enabled INTEGER NOT NULL DEFAULT 1,
    webhook_enabled INTEGER NOT NULL DEFAULT 0,
    webhook_token TEXT NOT NULL UNIQUE,
    status_map_json TEXT NOT NULL DEFAULT '[]',
    sync_cursor TEXT,
    last_synced_at INTEGER,
    last_sync_status TEXT NOT NULL DEFAULT 'idle',
    last_error TEXT,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    CHECK(webhook_enabled = 0 OR sealed_webhook_secret IS NOT NULL)
);

CREATE TABLE tracker_mappings (
    id TEXT PRIMARY KEY,
    integration_id TEXT NOT NULL REFERENCES tracker_integrations(id) ON DELETE CASCADE,
    external_container_id TEXT NOT NULL,
    external_container_name TEXT NOT NULL,
    external_container_kind TEXT NOT NULL,
    project_id TEXT REFERENCES projects(id) ON DELETE SET NULL,
    assignee_agent_id TEXT REFERENCES agents(id) ON DELETE SET NULL,
    assignee_team_id TEXT REFERENCES teams(id) ON DELETE SET NULL,
    default_priority TEXT NOT NULL DEFAULT 'medium',
    status_map_override_json TEXT,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    CHECK(assignee_agent_id IS NULL OR assignee_team_id IS NULL),
    UNIQUE(integration_id, external_container_id)
);

CREATE TRIGGER tracker_mapping_removed AFTER DELETE ON tracker_mappings
BEGIN
    UPDATE tracker_integrations SET updated_at = updated_at + 1 WHERE id = OLD.integration_id;
END;

CREATE TABLE tracker_task_links (
    id TEXT PRIMARY KEY,
    integration_id TEXT NOT NULL REFERENCES tracker_integrations(id) ON DELETE CASCADE,
    task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    external_id TEXT NOT NULL,
    external_key TEXT NOT NULL,
    external_url TEXT NOT NULL,
    external_container_id TEXT NOT NULL,
    external_status TEXT NOT NULL,
    external_updated_at INTEGER NOT NULL,
    last_inbound_hash TEXT,
    last_outbound_hash TEXT,
    last_pushed_status TEXT,
    last_pushed_comment_id TEXT,
    last_pushed_at INTEGER,
    sync_state TEXT NOT NULL DEFAULT 'synced',
    last_synced_at INTEGER,
    last_error TEXT,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    UNIQUE(integration_id, external_id),
    UNIQUE(integration_id, task_id)
);
CREATE INDEX idx_tracker_task_links_task_id ON tracker_task_links(task_id);

CREATE TRIGGER tracker_work_only BEFORE INSERT ON tracker_task_links
WHEN NOT EXISTS(SELECT 1 FROM tasks WHERE id = NEW.task_id AND kind = 'work')
BEGIN
    SELECT RAISE(ABORT, 'only work tasks can have tracker links');
END;
CREATE TRIGGER tracker_link_identity BEFORE UPDATE OF integration_id, task_id, external_id ON tracker_task_links
BEGIN
    SELECT RAISE(ABORT, 'tracker link identity is immutable');
END;
-- A cursor overlap after conversion must not recreate the ticket and wake its former assignee.
-- Keep only the remote identity. No reference to the personal task survives.
CREATE TABLE tracker_exclusions (
    integration_id TEXT NOT NULL REFERENCES tracker_integrations(id) ON DELETE CASCADE,
    external_id TEXT NOT NULL,
    PRIMARY KEY(integration_id, external_id)
);
CREATE TRIGGER tracker_detach AFTER UPDATE OF kind ON tasks WHEN NEW.kind <> 'work'
BEGIN
    INSERT OR IGNORE INTO tracker_exclusions(integration_id, external_id)
        SELECT integration_id, external_id FROM tracker_task_links WHERE task_id = NEW.id;
    DELETE FROM tracker_task_links WHERE task_id = NEW.id;
END;

CREATE TABLE tracker_comment_echoes (
    id INTEGER PRIMARY KEY,
    link_id TEXT NOT NULL REFERENCES tracker_task_links(id) ON DELETE CASCADE,
    external_comment_id TEXT,
    content_hash TEXT NOT NULL,
    source_comment_id TEXT,
    created_at INTEGER NOT NULL
);
CREATE UNIQUE INDEX tracker_echo_external ON tracker_comment_echoes(link_id, external_comment_id);
CREATE INDEX tracker_echo_content ON tracker_comment_echoes(link_id, content_hash);

-- Local edits commit their intent with the task. Inbound activity is authored by system.
CREATE TABLE tracker_outbox (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    link_id TEXT NOT NULL REFERENCES tracker_task_links(id) ON DELETE CASCADE,
    actor TEXT NOT NULL,
    from_status TEXT,
    status_version INTEGER,
    comment_id TEXT REFERENCES task_comments(id) ON DELETE CASCADE,
    requires_approval INTEGER NOT NULL,
    CHECK((from_status IS NULL) <> (comment_id IS NULL))
);
CREATE INDEX tracker_outbox_link ON tracker_outbox(link_id);
CREATE TRIGGER tracker_queue AFTER INSERT ON activity
WHEN NEW.entity_type = 'task' AND (
    (NEW.actor <> 'system' AND NEW.action IN ('task.updated','comment.created'))
    OR NEW.action = 'task.auto_done')
BEGIN
    INSERT INTO tracker_outbox(link_id, actor, from_status, status_version, comment_id, requires_approval)
    SELECT l.id, CASE WHEN NEW.action = 'task.auto_done' THEN
        'agent:' || (SELECT agent_id FROM runs WHERE id = json_extract(NEW.details,'$.run_id'))
        ELSE NEW.actor END,
        json_extract(NEW.details,'$.status.from'), t.status_version,
        json_extract(NEW.details,'$.comment_id'), i.sync_mode <> 'auto_sync'
    FROM tracker_task_links l JOIN tracker_integrations i ON i.id = l.integration_id
    JOIN tasks t ON t.id = l.task_id
    WHERE l.task_id = NEW.entity_id AND t.kind = 'work' AND (
        (NEW.action = 'comment.created' AND i.push_comments_enabled = 1)
        OR (json_extract(NEW.details,'$.status.from') IS NOT NULL AND i.push_status_enabled = 1));
END;

-- An owner edit can have neither a run nor an agent. Keep both mandatory for all other kinds.
ALTER TABLE approvals ALTER COLUMN agent_id DROP NOT NULL;
ALTER TABLE approvals ALTER COLUMN run_id DROP NOT NULL;
ALTER TABLE approvals ADD COLUMN tracker_link_id TEXT REFERENCES tracker_task_links(id) ON DELETE SET NULL;
ALTER TABLE approvals ADD COLUMN tracker_version INTEGER;
ALTER TABLE approvals ADD COLUMN tracker_fingerprint TEXT;
CREATE TRIGGER approval_origin BEFORE INSERT ON approvals
WHEN (NEW.kind = 'tracker_write' AND (NEW.tracker_link_id IS NULL OR NEW.tracker_fingerprint IS NULL))
  OR (NEW.kind <> 'tracker_write' AND (NEW.agent_id IS NULL OR NEW.run_id IS NULL OR NEW.tracker_link_id IS NOT NULL))
BEGIN
    SELECT RAISE(ABORT, 'invalid approval origin');
END;
CREATE INDEX tracker_pending ON approvals(tracker_link_id, status) WHERE tracker_link_id IS NOT NULL;
CREATE TRIGGER tracker_revoke BEFORE DELETE ON tracker_task_links
BEGIN
    UPDATE inbox_items SET done_at = CAST(unixepoch('subsec') * 1000 AS INTEGER),
        updated_at = CAST(unixepoch('subsec') * 1000 AS INTEGER)
        WHERE approval_id IN (SELECT id FROM approvals WHERE tracker_link_id = OLD.id AND status = 'pending');
    UPDATE approvals SET status = 'rejected', decided_by = 'system', decided_at = CAST(unixepoch('subsec') * 1000 AS INTEGER),
        updated_at = CAST(unixepoch('subsec') * 1000 AS INTEGER),
        reason = 'Tracker link removed' WHERE tracker_link_id = OLD.id AND status = 'pending';
END;
