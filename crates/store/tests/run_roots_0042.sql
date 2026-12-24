-- A pre-0043 company with two interrupted runs, one pending input, a waiting
-- decision and an open dependency. The finished run has no task.
INSERT INTO agents(id,name,title,adapter,created_at,updated_at) VALUES
    ('a','Ada','Lead','claude_code',1,1),('b','Bo','Eng','claude_code',1,1);
INSERT INTO tasks(id,number,title,status,kind,priority,assignee_agent_id,created_by,created_at,updated_at) VALUES
    ('t',1,'Work','todo','work','medium','a','user',1,1),
    ('s',2,'Pending','todo','work','medium','b','user',1,1),
    ('child',3,'Child','todo','work','medium','b','user',1,1);
UPDATE tasks SET checkout_run_id='r' WHERE id='t';
INSERT INTO task_blockers VALUES('t','child',1);
INSERT INTO runs(id,agent_id,task_id,status,created_at,updated_at) VALUES
    ('r','a','t','running',2,2),('old','a',NULL,'succeeded',1,1),('orphan','b',NULL,'queued',1,1);
INSERT INTO wakeups(id,agent_id,task_id,reason,status,run_id,created_at,updated_at) VALUES
    ('w','a','t','assignment','claimed','r',1,1),
    ('p','b','s','comment','pending',NULL,1,1),
    ('z','a',NULL,'manual','done','old',1,1);
INSERT INTO approvals(id,kind,title,details,agent_id,run_id,status,created_at,updated_at)
    VALUES ('ask','plan','Ship?','','a','old','pending',1,1);
