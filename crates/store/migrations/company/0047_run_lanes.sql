-- Runs of one agent side by side (plan 51 §4 and §4.2, appendix C). Nothing is switched on: while
-- `company_settings.bot_chats_on` is 0 an agent has one run at a time, as before.
--
-- `lane_key` is what the run takes while it is queued or running: 'talk' (the main chat), 'work',
-- or the ID of a thread, which its talk, its summary and its tasks share.
-- `shared_folder` is the project folder a run works in itself, and empty when it has a copy of its
-- own. `time_limit_ms` is how long the run may take. With status 'timed_out' it says that the run
-- ended for that reason, so nobody has to read the error text.
--
-- Rows from before have none of the three. The runs among them that were still going are failed
-- when the server starts, before anything is admitted.
ALTER TABLE runs ADD COLUMN lane_key TEXT;
ALTER TABLE runs ADD COLUMN shared_folder TEXT;
ALTER TABLE runs ADD COLUMN time_limit_ms INTEGER;

CREATE UNIQUE INDEX runs_one_in_lane ON runs (agent_id, lane_key)
    WHERE status IN ('queued', 'running') AND lane_key IS NOT NULL;
CREATE UNIQUE INDEX runs_one_in_folder ON runs (agent_id, shared_folder)
    WHERE status IN ('queued', 'running') AND shared_folder IS NOT NULL;
CREATE INDEX runs_going ON runs (agent_id) WHERE status IN ('queued', 'running');

-- `owner_per_hour` may be 0: then the bot answers none of the owner's messages. The table is made
-- again because a check cannot be changed. Nothing points to it.
CREATE TABLE bots_new (
    agent_id       TEXT PRIMARY KEY REFERENCES agents(id) ON DELETE CASCADE,
    pinned         INTEGER NOT NULL DEFAULT 0 CHECK (pinned IN (0, 1)),
    muted          INTEGER NOT NULL DEFAULT 0 CHECK (muted IN (0, 1)),
    lead           INTEGER NOT NULL DEFAULT 0 CHECK (lead IN (0, 1)),
    threads_return TEXT NOT NULL DEFAULT 'ask' CHECK (threads_return IN ('ask', 'always')),
    owner_per_hour INTEGER NOT NULL DEFAULT 60 CHECK (owner_per_hour >= 0)
);
INSERT INTO bots_new (agent_id, pinned, muted, lead, threads_return, owner_per_hour)
SELECT agent_id, pinned, muted, lead, threads_return, owner_per_hour FROM bots;
DROP TABLE bots;
ALTER TABLE bots_new RENAME TO bots;
CREATE UNIQUE INDEX bots_one_lead ON bots (lead) WHERE lead = 1;
