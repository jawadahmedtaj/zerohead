ALTER TABLE root_extensions ADD COLUMN response TEXT;
ALTER TABLE inbox_items ADD COLUMN root_id TEXT REFERENCES roots(id);
ALTER TABLE inbox_items ADD COLUMN root_revision INTEGER;

-- A hold can be made by any enqueue transaction, including a fallback. The
-- scheduler publishes the latest committed view even when all slots are busy.
CREATE TABLE changed_roots (id TEXT PRIMARY KEY REFERENCES roots(id));
CREATE TRIGGER root_changed AFTER UPDATE ON roots WHEN NEW.bounded AND
    (NEW.bounded != OLD.bounded OR NEW.held != OLD.held OR NEW.held AND NEW.revision != OLD.revision)
BEGIN
    INSERT OR IGNORE INTO changed_roots VALUES(NEW.id);
END;

-- The live row is the authorized configuration. A proposal lives elsewhere.
-- Firing a routine or receiving an event does not invalidate pending edits.
ALTER TABLE routines ADD COLUMN authority_revision INTEGER NOT NULL DEFAULT 0;
ALTER TABLE triggers ADD COLUMN authority_revision INTEGER NOT NULL DEFAULT 0;
ALTER TABLE agents ADD COLUMN authority_revision INTEGER NOT NULL DEFAULT 0;
ALTER TABLE routines ADD COLUMN authorized INTEGER NOT NULL DEFAULT 1;
ALTER TABLE triggers ADD COLUMN authorized INTEGER NOT NULL DEFAULT 1;
UPDATE routines SET authorized=0 WHERE paused;
UPDATE triggers SET authorized=0 WHERE paused;
CREATE TRIGGER routine_revision AFTER UPDATE OF title,instructions,agent_id,kind,at_minute,days,every_hours,time_zone,anchor_at,paused,notify ON routines
BEGIN
    UPDATE routines SET authority_revision=authority_revision+1 WHERE id=NEW.id;
END;
CREATE TRIGGER trigger_revision AFTER UPDATE OF connector_id,slug,config,rule,agent_id,template,per_hour,per_day,resume,paused ON triggers
BEGIN
    UPDATE triggers SET authority_revision=authority_revision+1 WHERE id=NEW.id;
END;
CREATE TRIGGER agent_revision AFTER UPDATE ON agents WHEN
    OLD.name IS NOT NEW.name OR OLD.title IS NOT NEW.title OR OLD.status IS NOT NEW.status OR
    OLD.archived_at IS NOT NEW.archived_at OR OLD.deleted_at IS NOT NEW.deleted_at OR
    OLD.reports_to IS NOT NEW.reports_to OR OLD.team_id IS NOT NEW.team_id OR
    OLD.adapter IS NOT NEW.adapter OR OLD.adapter_config IS NOT NEW.adapter_config OR
    OLD.instructions IS NOT NEW.instructions OR OLD.trust IS NOT NEW.trust OR
    OLD.heartbeat_interval_s IS NOT NEW.heartbeat_interval_s
BEGIN
    UPDATE agents SET authority_revision=authority_revision+1 WHERE id=NEW.id;
END;
-- Before 71 agents could choose this word for ordinary approval requests.
UPDATE approvals SET kind='approval' WHERE lower(trim(kind))='automation_change';
CREATE TABLE automation_requests (
    id INTEGER PRIMARY KEY, approval_id TEXT NOT NULL UNIQUE REFERENCES approvals(id) ON DELETE CASCADE,
    actor_id TEXT NOT NULL, run_id TEXT NOT NULL REFERENCES runs(id), root_id TEXT NOT NULL REFERENCES roots(id),
    kind TEXT NOT NULL, destination TEXT NOT NULL, expected_revision INTEGER NOT NULL,
    payload TEXT NOT NULL, state TEXT NOT NULL CHECK(state IN ('pending','claimed','applied','rejected','interrupted')),
    created_at INTEGER NOT NULL, claimed_at INTEGER
);
CREATE UNIQUE INDEX provisioning_once ON automation_requests(destination) WHERE state='claimed';
CREATE INDEX automation_applied ON automation_requests(destination) WHERE state='applied';
CREATE TRIGGER retire_automation AFTER UPDATE OF status ON approvals WHEN NEW.kind='automation_change' AND NEW.status!='pending'
BEGIN
    UPDATE automation_requests SET state='rejected' WHERE approval_id=NEW.id AND state IN ('pending','claimed');
END;
