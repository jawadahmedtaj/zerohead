-- Outside actions in work that one bot asked another for always need the owner (plan 51 §5,
-- appendix D).
--
-- `chain_id` of `task_causes`, `wake_causes`, `wakeups` and `runs` exists since 0043 and was always
-- empty. It names the hand-off the work belongs to, as '<handoffs.id>:<generation>'. Only a
-- hand-off of kind 'ask' gives one. Everything below the work gets it when it is made, and it is
-- never taken away again. `company/guard.rs` reads it.
CREATE TRIGGER handoff_asked AFTER INSERT ON handoffs WHEN NEW.kind = 'ask'
BEGIN
    INSERT INTO task_causes (task_id, chain_id) VALUES (NEW.task_id, NEW.id || ':' || NEW.generation)
    ON CONFLICT (task_id) DO UPDATE SET chain_id = excluded.chain_id;
    -- The task's first wake-up can be there already.
    UPDATE wake_causes SET chain_id = NEW.id || ':' || NEW.generation
    WHERE state = 'pending' AND wakeup_id IN
        (SELECT id FROM wakeups WHERE task_id = NEW.task_id AND status = 'pending');
    UPDATE wakeups SET chain_id = NEW.id || ':' || NEW.generation
    WHERE task_id = NEW.task_id AND status = 'pending';
END;

-- The hand-off an approval was asked in, and what the owner is shown about it (JSON).
ALTER TABLE approvals ADD COLUMN chain_id TEXT;
ALTER TABLE approvals ADD COLUMN handoff TEXT;

-- What a bot changes on such a task waits for the owner before it goes to a project tracker, also
-- where changes are sent by themselves.
ALTER TABLE tracker_outbox ADD COLUMN chain_id TEXT;
CREATE TRIGGER handoff_tracker_edit AFTER INSERT ON tracker_outbox WHEN NEW.actor LIKE 'agent:%'
BEGIN
    UPDATE tracker_outbox SET requires_approval = 1, chain_id =
        (SELECT c.chain_id FROM tracker_task_links l JOIN task_causes c ON c.task_id = l.task_id
         WHERE l.id = NEW.link_id)
    WHERE id = NEW.id AND EXISTS
        (SELECT 1 FROM tracker_task_links l JOIN task_causes c ON c.task_id = l.task_id
         WHERE l.id = NEW.link_id AND c.chain_id IS NOT NULL);
END;
CREATE TRIGGER handoff_tracker_waiting AFTER UPDATE OF chain_id ON task_causes
WHEN NEW.chain_id IS NOT NULL AND NEW.chain_id IS NOT OLD.chain_id
BEGIN
    UPDATE tracker_outbox SET requires_approval = 1, chain_id = NEW.chain_id
    WHERE actor LIKE 'agent:%'
      AND link_id IN (SELECT id FROM tracker_task_links WHERE task_id = NEW.task_id);
END;
