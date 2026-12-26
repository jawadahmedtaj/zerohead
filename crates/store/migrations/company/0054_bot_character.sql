-- How a bot looks and how it talks to the owner (plan 51). Every agent gets a look of its own, one
-- after another, so that no two of the first 80 are alike and none changes when another one does.
-- Nothing is set for how it talks: it talks as it did.
CREATE TABLE bot_looks (
    agent_id TEXT PRIMARY KEY REFERENCES agents(id) ON DELETE CASCADE,
    shape TEXT NOT NULL,
    color TEXT NOT NULL
) WITHOUT ROWID;

INSERT INTO bot_looks (agent_id, shape, color)
SELECT id, json_extract('["bear","cat","cloud","bunny","ghost","puff","drop","loaf"]', '$[' || ((n + n / 40) % 8) || ']'),
    json_extract('["tangerine","violet","sky","pink","moss","honey","lagoon","coral","cream","ash"]', '$[' || (n % 10) || ']')
FROM (SELECT id, row_number() OVER (ORDER BY created_at, id) - 1 AS n FROM agents);

CREATE TRIGGER give_look AFTER INSERT ON agents
BEGIN
    INSERT OR IGNORE INTO bot_looks (agent_id, shape, color)
    SELECT NEW.id, json_extract('["bear","cat","cloud","bunny","ghost","puff","drop","loaf"]', '$[' || ((n + n / 40) % 8) || ']'),
        json_extract('["tangerine","violet","sky","pink","moss","honey","lagoon","coral","cream","ash"]', '$[' || (n % 10) || ']')
    FROM (SELECT count(*) AS n FROM bot_looks);
END;

ALTER TABLE bots ADD COLUMN tone TEXT;
ALTER TABLE bots ADD COLUMN answer_length TEXT;
ALTER TABLE bots ADD COLUMN voice_words TEXT NOT NULL DEFAULT '';
