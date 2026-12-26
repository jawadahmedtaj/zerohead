-- The first agent of a company is its lead (plan 51, section 11), however it is made. "First" means
-- that no other agent can chat: archived, deleted and program agents do not count. The owner can
-- still give the lead to another bot, and that choice stays.
CREATE TRIGGER first_is_lead AFTER INSERT ON agents
WHEN NEW.adapter NOT IN ('http', 'process') AND NOT EXISTS (
    SELECT 1 FROM agents WHERE id != NEW.id AND adapter NOT IN ('http', 'process')
        AND archived_at IS NULL AND deleted_at IS NULL)
BEGIN
    UPDATE bots SET lead = 0 WHERE lead = 1;
    INSERT INTO bots (agent_id, lead) VALUES (NEW.id, 1);
END;

-- Companies from before: the oldest one, where the owner chose none.
INSERT INTO bots (agent_id, lead)
SELECT id, 1 FROM (SELECT id FROM agents
    WHERE adapter NOT IN ('http', 'process') AND archived_at IS NULL AND deleted_at IS NULL
    ORDER BY created_at, id LIMIT 1)
WHERE NOT EXISTS (SELECT 1 FROM bots WHERE lead = 1)
ON CONFLICT (agent_id) DO UPDATE SET lead = 1;
