CREATE INDEX idx_tasks_personal ON tasks (status, updated_at DESC) WHERE kind = 'personal';

-- Keep kind open-ended. Even direct writes cannot give an owner todo an execution target.
CREATE TRIGGER personal_task_insert BEFORE INSERT ON tasks
WHEN NEW.kind = 'personal' AND (
    NEW.assignee_agent_id IS NOT NULL OR NEW.assignee_team_id IS NOT NULL OR
    NEW.asked_agent_id IS NOT NULL OR NEW.routine_id IS NOT NULL OR
    NEW.workspace_mode IS NOT NULL OR NEW.checkout_run_id IS NOT NULL OR
    NEW.model_override IS NOT NULL OR NEW.effort_override IS NOT NULL OR
    NEW.model_override_set_by IS NOT NULL)
BEGIN
    SELECT RAISE(ABORT, 'personal tasks cannot run agents');
END;

CREATE TRIGGER personal_task_update BEFORE UPDATE ON tasks
WHEN NEW.kind = 'personal' AND (
    NEW.assignee_agent_id IS NOT NULL OR NEW.assignee_team_id IS NOT NULL OR
    NEW.asked_agent_id IS NOT NULL OR NEW.routine_id IS NOT NULL OR
    NEW.workspace_mode IS NOT NULL OR NEW.checkout_run_id IS NOT NULL OR
    NEW.model_override IS NOT NULL OR NEW.effort_override IS NOT NULL OR
    NEW.model_override_set_by IS NOT NULL)
BEGIN
    SELECT RAISE(ABORT, 'personal tasks cannot run agents');
END;

CREATE TRIGGER personal_wakeup BEFORE INSERT ON wakeups
WHEN EXISTS (SELECT 1 FROM tasks WHERE id = NEW.task_id AND kind = 'personal')
BEGIN
    SELECT RAISE(ABORT, 'personal tasks cannot wake agents');
END;
