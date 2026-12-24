-- A company of 0042: `a` has two open chats that were used at the same time and an archived one,
-- `b` only an archived one, `low` is not trusted, `s` is a script and `m` is in the team.
INSERT INTO agents(id,name,title,adapter,trust,independent,created_at,updated_at) VALUES
  ('a','Ada','','claude_code','trusted',1,1,1), ('b','Bo','','claude_code','trusted',1,1,1),
  ('low','Lu','','claude_code','low',1,1,1), ('s','Sh','','process','trusted',1,1,1),
  ('m','Max','','claude_code','trusted',0,1,1);
INSERT INTO tasks(id,number,title,status,kind,priority,assignee_agent_id,created_by,created_at,updated_at,last_message_at) VALUES
  ('a1',1,'Meet Ada','in_progress','chat','medium','a','user',10,50,50),
  ('a2',2,'Trip','in_progress','chat','medium','a','user',20,50,50),
  ('a3',3,'Old','done','chat','medium','a','user',5,90,90),
  ('b1',4,'Done','done','chat','medium','b','user',5,60,60),
  ('l1',5,'Hi','in_progress','chat','medium','low','user',5,60,60),
  ('s1',6,'Script','in_progress','chat','medium','s','user',5,60,60),
  ('w1',7,'Work','todo','work','medium','m','user',5,60,60);
INSERT INTO task_comments(id,task_id,author,body,created_at) VALUES
  ('c1','a1','user','Hello',30), ('c2','a1','agent:a','Hi',30), ('c3','a1','user','More',30),
  ('c4','a1','system','Run failed: x.',40), ('c5','a1','agent:m','A word from Max',41),
  ('c6','a2','user','Waits',50), ('c7','l1','agent:low','Low words',30), ('c8','w1','user','No chat',30),
  ('c9','a3','user','Archived',30);
INSERT INTO runs(id,agent_id,task_id,status,finished_at,result_text,created_at,updated_at) VALUES
  ('r1','a','a1','failed',40,NULL,31,40), ('r2','a','a1','succeeded',45,'All good',42,45),
  ('r3','low','l1','succeeded',35,'Low result',31,35), ('r4','a','a2','running',NULL,NULL,50,50),
  ('r5','m','w1','succeeded',35,'Work',31,35);
INSERT INTO approvals(id,kind,title,details,agent_id,run_id,task_id,status,created_at,updated_at) VALUES
  ('p1','plan','Ship?','','a','r1','a1','pending',40,40), ('p2','plan','W?','','m','r5','w1','pending',34,34);
INSERT INTO ui_blocks(id,company_id,run_id,assistant_thread_id,agent_id,kind,status,payload_json,entity_hashes_json,created_at)
  VALUES ('u1','x','r1','a1','a','table','active','{}','{}',40);
UPDATE agents SET intro_task_id='a1' WHERE id='a';
INSERT INTO wakeups(id,agent_id,task_id,reason,status,created_at,updated_at) VALUES
  ('k1','a','a2','comment','pending',50,50);
