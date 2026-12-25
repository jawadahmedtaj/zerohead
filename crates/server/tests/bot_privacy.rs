//! What a run may see and send from its conversation (`plan/51` §4.2, appendix H). Each place holds
//! a made-up word, and every tool is called from every kind of run, so a leak shows as that word.
//! The tools come from `tools/list`: one that is added later without a decision here fails.

mod common;
#[path = "../../connectors/tests/standin/mod.rs"]
mod standin;

use std::collections::BTreeMap;
use std::sync::Arc;

use async_trait::async_trait;
use common::{Client, PATIENCE, TestServer, post};
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot};
use zerohead_core::{AdapterKind, AgentId, CompanyId, TaskId};
use zerohead_runner::{
    AgentAdapter, CancelHandle, RunEvent, RunHandle, RunOutcome, RunSpec, RunnerError,
};
use zerohead_store::{ChatSend, CompanyDb, NewThread, ThreadStart};

/// Each run reports itself, writes every made-up word of its prompt into its log, and goes on until
/// the test ends it with an answer.
struct Stage(mpsc::UnboundedSender<Held>);

struct Held {
    run: String,
    task: Option<String>,
    token: String,
    prompt: String,
    end: oneshot::Sender<String>,
}

#[async_trait]
impl AgentAdapter for Stage {
    fn kind(&self) -> AdapterKind {
        AdapterKind::ClaudeCode
    }

    async fn start(&self, spec: RunSpec) -> Result<RunHandle, RunnerError> {
        let (end, ended) = oneshot::channel();
        let read: Vec<String> = spec
            .prompt
            .split(|c: char| !c.is_alphanumeric())
            .filter(|word| word.starts_with("zq"))
            .map(str::to_owned)
            .collect();
        let _ = self.0.send(Held {
            run: spec.run_id,
            task: spec.task_id,
            token: spec.mcp.map(|mcp| mcp.token).unwrap_or_default(),
            prompt: spec.prompt,
            end,
        });
        let (events, received) = mpsc::channel(4);
        let cancel = CancelHandle::new();
        let cancelled = cancel.clone();
        tokio::spawn(async move {
            let _ = events.send(RunEvent::Started { pid: 1 }).await;
            let text = format!("I read {}", read.join(" "));
            let _ = events.send(RunEvent::Text { text }).await;
            let (outcome, result) = tokio::select! {
                Ok(answer) = ended => (RunOutcome::Succeeded, Some(answer)),
                () = cancelled.cancelled() => (RunOutcome::Cancelled, None),
            };
            let finished = RunEvent::Finished {
                outcome,
                exit_code: None,
                error: result.is_none().then(|| "stopped".into()),
                result_text: result,
            };
            let _ = events.send(finished).await;
        });
        Ok(RunHandle {
            events: received,
            cancel,
        })
    }
}

struct World {
    server: TestServer,
    client: Client,
    started: mpsc::UnboundedReceiver<Held>,
    waiting: Vec<Held>,
    company: String,
    db: Arc<CompanyDb>,
    boss: String,
    ada: String,
    max: String,
    keys: u32,
}

const EVERY_TASK: &str = "SELECT id, coalesce(origin_chat_id, '') FROM tasks";

impl World {
    /// Boss, then Ada, then Max below each other, all with full control over those below.
    async fn new(chats: bool) -> Self {
        let mut started = None;
        let server = TestServer::start_with(|config| {
            let (sender, receiver) = mpsc::unbounded_channel();
            started = Some(receiver);
            let stage = Arc::new(Stage(sender));
            config.engine.adapters = Arc::new(move |_| Ok(stage.clone() as Arc<dyn AgentAdapter>));
            config.engine.max_runs = 16;
            config.engine.runs_per_hour = 200;
        })
        .await;
        let mut client = server.client().await;
        // Made past the server, a company has no chats, as one where they could not be prepared.
        let company = server
            .server
            .store()
            .create_company("Acme")
            .unwrap()
            .id
            .to_string();
        client
            .ok("events.subscribe", json!({"company_id": company}))
            .await;
        let db = server
            .server
            .store()
            .company(&CompanyId::from(company.as_str()))
            .unwrap();
        let mut w = Self {
            server,
            client,
            started: started.unwrap(),
            waiting: Vec::new(),
            company,
            db,
            boss: String::new(),
            ada: String::new(),
            max: String::new(),
            keys: 0,
        };
        w.boss = w.agent("Boss", json!({})).await;
        // Only a bot on its own can be written to before the chats are published.
        w.ada = w.agent("Ada", json!({"independent": true})).await;
        w.max = w.agent("Max", json!({})).await;
        if chats {
            w.db.reconcile_bot_chats(true).unwrap();
        }
        w
    }

    async fn agent(&mut self, name: &str, extra: Value) -> String {
        let mut params = json!({"name": name, "title": "Helper", "adapter": "claude_code",
                                "full_subagent_control": true, "browser_enabled": true});
        params
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        self.ok("agents.create", params).await["agent"]["id"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    async fn ok(&mut self, method: &str, mut params: Value) -> Value {
        params["company_id"] = json!(self.company);
        self.client.ok(method, params).await
    }

    fn sql(&self) -> rusqlite::Connection {
        let path = self
            .server
            .dir
            .path()
            .join("data/companies")
            .join(&self.company)
            .join("company.sqlite");
        let conn = rusqlite::Connection::open(path).unwrap();
        conn.busy_timeout(std::time::Duration::from_secs(10))
            .unwrap();
        conn
    }

    /// Ada joins the team: below Boss and above Max.
    fn join_team(&self) {
        let sql = self.sql();
        for (agent, above) in [(&self.ada, &self.boss), (&self.max, &self.ada)] {
            sql.execute(
                "UPDATE agents SET independent = 0, reports_to = ?2, full_subagent_control = 1
                 WHERE id = ?1",
                [agent, above],
            )
            .unwrap();
        }
    }

    fn main(&self) -> TaskId {
        let ada = AgentId::from(self.ada.as_str());
        self.db.open_main_chat(&ada).unwrap().task_id
    }

    fn thread(&self, title: &str) -> TaskId {
        self.db
            .make_thread(&NewThread {
                agent_id: &AgentId::from(self.ada.as_str()),
                title: Some(title),
                start: ThreadStart::Without,
                key: None,
            })
            .unwrap()
            .task_id
    }

    fn say(&mut self, chat: &TaskId, words: &str) {
        self.keys += 1;
        self.db
            .send_to_chat(&ChatSend {
                chat,
                generation: self.db.bot_chat(chat).unwrap().generation,
                key: &self.keys.to_string(),
                body: words,
                reply_to_seq: None,
                invocation: None,
                upload_ids: &[],
                uploads: &[],
            })
            .unwrap();
    }

    /// The next run of a task.
    async fn run(&mut self, task: &str) -> Held {
        loop {
            let found = |held: &Held| held.task.as_deref() == Some(task);
            if let Some(at) = self.waiting.iter().position(found) {
                return self.waiting.remove(at);
            }
            let held = tokio::time::timeout(PATIENCE, self.started.recv())
                .await
                .unwrap_or_else(|_| panic!("no run of {task}"))
                .unwrap();
            self.waiting.push(held);
        }
    }

    async fn talk(&mut self, chat: &TaskId, words: &str) -> Held {
        self.say(chat, words);
        self.run(chat.as_str()).await
    }

    async fn assign(&mut self, agent: &str, title: &str) -> String {
        let task = json!({"title": title, "description": title, "assignee_agent_id": agent});
        self.ok("tasks.create", task).await["task"]["id"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    /// Ends a run with an answer, and waits until that is recorded.
    async fn end(&self, held: Held, answer: &str) {
        let run = zerohead_core::RunId::from(held.run);
        held.end.send(answer.to_owned()).unwrap();
        tokio::time::timeout(PATIENCE, async {
            while self.db.get_run(&run).unwrap().finished_at.is_none() {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the run did not end");
    }

    async fn mcp(&self, token: &str, method: &str, params: Value) -> Value {
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
        post(&self.server.url("/mcp"), Some(token), body).await.1
    }

    async fn tools(&self, token: &str) -> Vec<String> {
        let listed = self.mcp(token, "tools/list", json!({})).await;
        let tools = listed["result"]["tools"].as_array().unwrap();
        tools
            .iter()
            .map(|tool| tool["name"].as_str().unwrap().to_owned())
            .collect()
    }

    async fn tool(&self, token: &str, name: &str, arguments: Value) -> Result<String, String> {
        let params = json!({"name": name, "arguments": arguments});
        let answer = self.mcp(token, "tools/call", params).await;
        if let Some(refused) = answer.get("error") {
            return Err(refused["message"].as_str().unwrap().to_owned());
        }
        let text = answer["result"]["content"][0]["text"].as_str().unwrap();
        if answer["result"]["isError"] == true {
            Err(text.to_owned())
        } else {
            Ok(text.to_owned())
        }
    }

    async fn json(&self, token: &str, name: &str, arguments: Value) -> Value {
        let text = self.tool(token, name, arguments).await.unwrap();
        serde_json::from_str(&text).unwrap()
    }

    async fn pending(&mut self) -> Vec<Value> {
        let listed = self
            .ok("approvals.list", json!({"status": "pending"}))
            .await;
        listed["approvals"].as_array().unwrap().clone()
    }

    async fn decide(&mut self, id: &str, decision: &str) {
        let params = json!({"approval_id": id, "decision": decision, "reason": "zqwhy"});
        self.ok("approvals.decide", params).await;
    }

    fn pairs(&self, sql: &str) -> Vec<(String, String)> {
        let conn = self.sql();
        let mut rows = conn.prepare(sql).unwrap();
        rows.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }
}

fn approval_id(answer: &str) -> String {
    let (_, id) = answer
        .split_once("Approval ID: ")
        .unwrap_or_else(|| panic!("no approval in {answer}"));
    id.trim().to_owned()
}

/// What a walk calls a tool with. `None` is a tool nobody has decided about.
struct Places {
    tasks: Vec<String>,
    /// Those of another conversation than the run's.
    closed: Vec<String>,
    runs: Vec<String>,
    closed_runs: Vec<String>,
    approvals: Vec<String>,
}

fn calls(tool: &str, p: &Places) -> Option<Vec<Value>> {
    let each =
        |ids: &[String], with: &dyn Fn(&str) -> Value| ids.iter().map(|id| with(id)).collect();
    let words = || WORDS.iter().map(|word| json!({"query": word})).collect();
    let nobody = json!({"agent_id": "nobody", "reason": "x", "connector_id": "none"});
    Some(match tool {
        "task_get" => each(&p.tasks, &|id| json!({"task_id": id})),
        "task_list_mine" => ["todo", "in_progress", "blocked", "done", "cancelled"]
            .iter()
            .map(|status| json!({"status": status}))
            .chain([json!({})])
            .collect(),
        "task_list_below" => {
            let mut calls: Vec<Value> = each(&p.tasks, &|id| json!({"parent_task_id": id}));
            for status in ["todo", "in_progress", "blocked", "done"] {
                calls.push(json!({"status": status}));
            }
            calls.push(json!({}));
            calls
        }
        "run_list_recent" => {
            let mut calls: Vec<Value> = each(&p.tasks, &|id| json!({"task_id": id}));
            calls.push(json!({"limit": 100}));
            calls
        }
        "run_get" => each(&p.runs, &|id| json!({"run_id": id})),
        // What changes something is tried on what the run may not touch.
        "run_cancel" => each(&p.closed_runs, &|id| json!({"run_id": id})),
        "task_comment" => each(&p.closed, &|id| json!({"task_id": id, "body": "Hello"})),
        "task_set_status" => {
            let mut calls: Vec<Value> =
                each(&p.closed, &|id| json!({"task_id": id, "status": "done"}));
            calls.extend::<Vec<Value>>(each(
                &p.closed,
                &|id| json!({"task_id": id, "status": "done", "include_subtasks": true}),
            ));
            calls
        }
        "task_create" => {
            let mut calls: Vec<Value> =
                each(&p.closed, &|id| json!({"title": "x", "parent_task_id": id}));
            calls.extend::<Vec<Value>>(each(
                &p.closed,
                &|id| json!({"title": "x", "blocked_by": [id]}),
            ));
            calls
        }
        "task_update" => each(&p.closed, &|id| json!({"task_id": id, "priority": "high"})),
        "task_assign" => each(
            &p.closed,
            &|id| json!({"task_id": id, "agent_id": "nobody"}),
        ),
        "agent_run_now" => each(
            &p.closed,
            &|id| json!({"agent_id": "nobody", "task_id": id}),
        ),
        "flag_for_owner" | "report_up" => each(
            &p.closed,
            &|id| json!({"kind": "note", "title": "x", "task_id": id}),
        ),
        "attach_media" => each(
            &p.closed,
            &|id| json!({"kind": "link", "url": "https://example.com/a", "task_id": id}),
        ),
        "present_ui" => {
            let mut calls: Vec<Value> = each(
                &p.closed,
                &|id| json!({"block": {"kind": "entity_snapshot", "refs": [{"kind": "task", "id": id}]}}),
            );
            calls.extend::<Vec<Value>>(each(&p.closed, &|id| {
                json!({"block": {"kind": "action_proposal", "title": "x", "operations":
                    [{"op": "update_task", "task_id": id, "status": "done"}]}})
            }));
            calls
        }
        "approval_request" => each(
            &p.closed,
            &|id| json!({"title": "x", "details": "x", "task_id": id}),
        ),
        "approval_run" => each(&p.approvals, &|id| json!({"approval_id": id})),
        "chat_search" => words(),
        // Numbers, states and names the bot gave. A test of its own says what they may not do.
        "thread_list" => vec![json!({}), json!({"archived": true})],
        "start_thread" | "start_work" => vec![json!({"title": "", "brief": ""})],
        // Names and titles of bots, and the files of this conversation or task alone.
        "bot_directory" => vec![json!({})],
        "ask_bot" => vec![json!({"bot": "nobody", "brief": "x"})],
        "thread_send" => vec![json!({"thread": 9999, "message": "x"})],
        "thread_stop" | "thread_archive" | "thread_restore" => vec![json!({"thread": 9999})],
        "thread_rename" => vec![json!({"thread": 9999, "title": "x"})],
        "memory_search" | "people_resolve" => words(),
        "memory_list" => vec![json!({})],
        "memory_read" => {
            let mut calls: Vec<Value> = each(
                &p.tasks,
                &|id| json!({"path": format!("threads/{id}.md"), "scope": "mine"}),
            );
            for path in ["thread.md", "soul.md", "memory.md"] {
                calls.push(json!({"path": path}));
            }
            calls
        }
        "memory_write" => each(&p.closed, &|id| {
            json!({"path": format!("threads/{id}.md"), "content": "x", "message": "x",
                   "scope": "mine"})
        }),
        "action_check_policy" => {
            vec![json!({"connector_slug": "none", "tool": "send", "arguments": {}})]
        }
        "set_my_instructions" => vec![json!({"instructions": ""})],
        "hire_agent" => vec![json!({"name": "", "title": "", "adapter": "none",
                                    "instructions": "", "reason": ""})],
        // About agents, teams, budgets, apps and automatic work, and never about a conversation.
        "agent_list" | "team_list" | "project_list" | "skill_list" | "connector_list"
        | "budget_list" | "routine_list" | "trigger_list" | "trigger_events" => vec![json!({})],
        "agent_get"
        | "agent_update"
        | "move_to_team"
        | "agent_pause"
        | "agent_resume"
        | "agent_archive"
        | "agent_restore"
        | "delete_agent"
        | "agent_connector_grants"
        | "agent_connector_grant"
        | "agent_connector_revoke"
        | "trigger_types" => vec![nobody],
        "budget_set" => vec![json!({"agent_id": "nobody", "limit_e7": 1})],
        "budget_delete" => vec![json!({"budget_id": "none"})],
        "team_create" => vec![json!({"name": "x", "parent_agent_id": "nobody"})],
        "team_update" | "team_delete" => vec![json!({"team_id": "none"})],
        "routine_update" | "routine_pause" | "routine_resume" | "routine_delete"
        | "routine_run_now" => vec![json!({"routine_id": "none"})],
        "routine_create" => vec![
            json!({"title": "x", "agent_id": "nobody", "time_zone": "UTC",
                                        "schedule": {"kind": "daily", "at": "09:00"}}),
        ],
        "trigger_create" => vec![json!({"connector_id": "none", "slug": "x"})],
        "trigger_update" | "trigger_delete" => vec![json!({"trigger_id": "none"})],
        // They show a web page, not zerohead's own records. These two also name a task.
        "browser_screenshot" => each(&p.closed, &|id| json!({"task_id": id})),
        "browser_request_takeover" => each(&p.closed, &|id| json!({"task_id": id, "reason": "x"})),
        "browser_open" | "browser_snapshot" | "browser_click" | "browser_type"
        | "browser_press" | "browser_select" | "browser_scroll" | "browser_wait"
        | "browser_tabs" | "browser_console" | "browser_close" => Vec::new(),
        _ => return None,
    })
}

const WORDS: [&str; 7] = [
    "zqmain", "zqone", "zqtwo", "zqhanded", "zqplain", "zqboss", "zqother",
];

impl World {
    /// Calls every tool the run has with everything there is, and checks that no word comes back
    /// but `allowed`, and that those do.
    async fn walk(&mut self, who: &str, held: &Held, allowed: &[&str]) {
        // A task and its runs belong to the place whose word its title or its chat has.
        let titles: BTreeMap<String, String> = self
            .pairs(
                "SELECT t.id, t.title || ' ' || coalesce((SELECT group_concat(body, ' ')
                     FROM task_comments WHERE task_id = t.id), '') FROM tasks t",
            )
            .into_iter()
            .collect();
        let open = |task: &str| {
            let words = &titles[task];
            allowed.iter().any(|word| words.contains(word))
        };
        let tasks: Vec<String> = titles.keys().cloned().collect();
        let runs = self.pairs("SELECT id, coalesce(task_id, '') FROM runs");
        let places = Places {
            closed: tasks.iter().filter(|id| !open(id)).cloned().collect(),
            closed_runs: runs
                .iter()
                .filter(|(_, task)| !task.is_empty() && !open(task))
                .map(|(run, _)| run.clone())
                .collect(),
            runs: runs.into_iter().map(|(run, _)| run).collect(),
            approvals: self
                .pairs("SELECT id, id FROM approvals")
                .into_iter()
                .map(|(id, _)| id)
                .collect(),
            tasks,
        };
        assert!(!places.closed.is_empty() && !places.closed_runs.is_empty());
        let mut seen = String::new();
        for tool in self.tools(&held.token).await {
            let calls = calls(&tool, &places)
                .unwrap_or_else(|| panic!("decide what {tool} may show, and add it to `calls`"));
            for arguments in calls {
                let named = arguments["task_id"].as_str().map(str::to_owned);
                let answer = self.tool(&held.token, &tool, arguments.clone()).await;
                let text = answer.as_ref().unwrap_or_else(|refused| refused);
                // Some answers repeat what was asked.
                let asked = format!(r#""query":{}"#, arguments["query"]);
                let text = &text.replace(&asked, "");
                for word in WORDS {
                    assert!(
                        allowed.contains(&word) || !text.contains(word),
                        "{who} got {word} from {tool} {arguments}: {text}"
                    );
                }
                let about_closed = named.is_some_and(|task| places.closed.contains(&task));
                if about_closed && tool != "task_get" {
                    assert!(answer.is_err(), "{who}: {tool} {arguments} did {text}");
                }
                if tool == "run_cancel" {
                    assert!(answer.is_err(), "{who}: {tool} {arguments} did {text}");
                }
                if tool.starts_with("task_") || tool.starts_with("run_") {
                    seen.push_str(text);
                }
            }
        }
        for word in allowed {
            assert!(seen.contains(word), "{who} never saw {word}");
        }
    }
}

/// From a held run: a task for `assignee`, a comment, a file and a card, all with the word.
async fn leave_words(w: &World, held: &Held, word: &str, assignee: Option<&str>) -> String {
    let mut task = json!({"title": format!("{word} task"), "description": word});
    if let Some(assignee) = assignee {
        task["assignee_agent_id"] = json!(assignee);
    }
    let task = w.json(&held.token, "task_create", task).await["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let comment = json!({"task_id": task, "body": format!("{word} comment")});
    w.tool(&held.token, "task_comment", comment).await.unwrap();
    let link = json!({"kind": "link", "url": format!("https://example.com/{word}"),
                      "title": word, "task_id": task});
    w.tool(&held.token, "attach_media", link).await.unwrap();
    let card = json!({"block": {"kind": "checklist_card", "title": word,
                                "items": [{"label": word, "checked": false}]}});
    w.tool(&held.token, "present_ui", card).await.unwrap();
    task
}

#[tokio::test]
async fn a_word_is_only_where_it_may_be() {
    let mut w = World::new(true).await;
    let (main, one, two) = (w.main(), w.thread("First"), w.thread("Second"));
    // Another bot with a chat of its own.
    let other = w.agent("Otto", json!({"independent": true})).await;
    let other_chat =
        w.db.open_main_chat(&AgentId::from(other.as_str()))
            .unwrap()
            .task_id;
    let in_other = w.talk(&other_chat, "Hello zqother").await;
    w.end(in_other, "Yes, zqother.").await;
    let mut talks = Vec::new();
    for (chat, word) in [(&main, "zqmain"), (&one, "zqone"), (&two, "zqtwo")] {
        // One finished answer, then a run that goes on.
        let first = w.talk(chat, &format!("Hello {word}")).await;
        w.end(first, &format!("Yes, {word}.")).await;
        talks.push((w.talk(chat, &format!("And {word}?")).await, word));
    }
    w.join_team();
    let mut works = Vec::new();
    for (held, word) in &talks {
        works.push(leave_words(&w, held, word, None).await);
        let ask = json!({"title": format!("{word}?"), "details": word});
        w.tool(&held.token, "approval_request", ask).await.unwrap();
    }
    let max = w.max.clone();
    let handed = leave_words(&w, &talks[1].0, "zqhanded", Some(&max)).await;
    let (ada, boss) = (w.ada.clone(), w.boss.clone());
    let plain = w.assign(&ada, "zqplain").await;
    let top = w.assign(&boss, "zqboss").await;

    // Ordinary work of Ada is hers in every conversation.
    for (held, word) in &talks {
        let mut allowed = vec![*word, "zqplain"];
        if *word == "zqone" {
            allowed.push("zqhanded");
        }
        w.walk(&format!("the talk of {word}"), held, &allowed).await;
    }
    let plain_run = w.run(&plain).await;
    w.walk("ordinary work", &plain_run, &["zqplain"]).await;
    w.end(plain_run, "zqplain done").await;
    let handed_run = w.run(&handed).await;
    w.walk(
        "the bot that was handed the work",
        &handed_run,
        &["zqhanded"],
    )
    .await;
    let boss_run = w.run(&top).await;
    let tools = w.tools(&boss_run.token).await;
    assert!(tools.contains(&"run_get".into()), "Boss has full control");
    w.walk("a manager", &boss_run, &["zqboss", "zqplain"]).await;
    // Work of a thread, in the place of the thread's talk.
    let (one_talk, _) = talks.remove(1);
    w.end(one_talk, "Yes, zqone again.").await;
    w.db.request_owner_run(
        &AgentId::from(ada.as_str()),
        Some(&TaskId::from(works[1].as_str())),
    )
    .unwrap();
    let work = w.run(&works[1]).await;
    w.walk("work of a thread", &work, &["zqone", "zqhanded", "zqplain"])
        .await;
    w.server.stop().await;
}

/// The words of a thread, its result and a name the owner gave are in none of what the main chat's
/// run gets, and in none of what the owner's list and card say of the thread.
#[tokio::test]
async fn what_a_thread_finds_out_stays_in_it_until_it_is_brought_over() {
    let mut w = World::new(true).await;
    let main = w.main();
    let named = w.thread("zqtitle");
    let inside = w.talk(&named, "Hello zqsaid").await;
    w.end(inside, "Yes, zqanswer.").await;

    let held = w.talk(&main, "Look into the party").await;
    let ask = json!({"title": "Party", "brief": "Find a room."});
    let made = w.json(&held.token, "start_thread", ask).await;
    let (thread, work) = {
        let number = made["task"].as_i64().unwrap();
        let ids = w.pairs(&format!(
            "SELECT t.id, h.thread_id FROM tasks t JOIN handoffs h ON h.task_id = t.id
             WHERE t.number = {number}"
        ));
        (TaskId::from(ids[0].1.as_str()), ids[0].0.clone())
    };
    w.end(held, "On it").await;
    let run = w.run(&work).await;
    assert!(
        !run.prompt.contains("Look into the party"),
        "{}",
        run.prompt
    );
    for tool in ["start_thread", "start_work", "thread_list", "thread_send"] {
        assert!(!w.tools(&run.token).await.contains(&tool.into()), "{tool}");
    }
    w.end(run, "The room is zqresult.").await;

    let secrets = ["zqtitle", "zqsaid", "zqanswer", "zqresult"];
    let hold = |text: &str, what: &str| {
        for secret in secrets {
            assert!(!text.contains(secret), "{what} says {secret}: {text}");
        }
    };
    let held = w.talk(&main, "How is it going?").await;
    hold(&held.prompt, "the prompt");
    let listed = w.tool(&held.token, "thread_list", json!({})).await.unwrap();
    hold(&listed, "thread_list");
    assert!(
        listed.contains("\"name\":\"Party\"") && listed.contains("done"),
        "{listed}"
    );
    for secret in secrets {
        let found = w
            .json(&held.token, "chat_search", json!({"query": secret}))
            .await;
        assert_eq!(found["messages"], json!([]));
        let found = w
            .json(&held.token, "memory_search", json!({"query": secret}))
            .await;
        assert_eq!(found["hits"], json!([]));
    }
    for (task, _) in w.pairs(EVERY_TASK) {
        if let Ok(shown) = w
            .tool(&held.token, "task_get", json!({"task_id": task}))
            .await
        {
            hold(&shown, "task_get");
        }
    }
    // What the owner is shown in the main chat names the thread and gives nothing of it away.
    let page = w.ok("bot_chats.entries", json!({"task_id": main})).await;
    let entries = page["entries"].to_string();
    for secret in ["zqsaid", "zqanswer", "zqresult"] {
        assert!(!entries.contains(secret), "{entries}");
    }

    // The thread's own bot cannot look after threads, and nobody reaches another bot's.
    let talk = w.talk(&thread, "Sure?").await;
    assert!(talk.prompt.contains("zqresult"), "its own result");
    let tools = w.tools(&talk.token).await;
    assert!(tools.contains(&"start_work".into()));
    assert!(!tools.contains(&"thread_list".into()));
    let other = w.agent("Otto", json!({"independent": true})).await;
    let otto = w.db.open_main_chat(&AgentId::from(other.as_str())).unwrap();
    let strange = w.talk(&otto.task_id, "Stop the party").await;
    let number = made["thread"].as_i64().unwrap();
    for (tool, more) in [
        ("thread_stop", json!({})),
        ("thread_archive", json!({})),
        ("thread_send", json!({"message": "Hi"})),
        ("thread_rename", json!({"title": "Mine"})),
    ] {
        let mut arguments = more;
        arguments["thread"] = json!(number);
        let refused = w.tool(&strange.token, tool, arguments).await;
        assert!(refused.unwrap_err().contains("not found"), "{tool}");
    }
    // Nor does the bot delete one or change what it may do: there is no such tool.
    assert!(
        !w.tools(&held.token)
            .await
            .iter()
            .any(|t| t == "thread_delete")
    );

    // Only the line the owner brings over is in the main chat.
    w.end(held, "It is done.").await;
    let result = w.db.work_of_thread(&thread).unwrap().unwrap().id;
    let bring = json!({"task_id": thread, "text": "It is zqbrought.", "key": "b",
                       "result_id": result});
    w.ok("bot_chats.bring", bring).await;
    let told = w.run(main.as_str()).await;
    assert!(told.prompt.contains("zqbrought"));
    hold(&told.prompt, "the prompt after it");
    w.server.stop().await;
}

/// A low-trust bot gets its own words back in its own conversation, and they go nowhere else.
#[tokio::test]
async fn the_words_of_a_low_trust_bot_stay_where_it_said_them() {
    let mut w = World::new(true).await;
    let ada = w.ada.clone();
    w.ok("agents.update", json!({"agent_id": ada, "trust": "low"}))
        .await;
    let always = json!({"agent_id": ada, "threads_return": "always"});
    w.ok("bot_chats.settings", always).await;
    let main = w.main();
    let held = w.talk(&main, "Look into the party").await;
    let ask = json!({"title": "Party", "brief": "Find a room."});
    let made = w.json(&held.token, "start_thread", ask).await;
    w.end(held, "On it").await;
    let ids = w.pairs("SELECT task_id, thread_id FROM handoffs");
    let run = w.run(&ids[0].0).await;
    w.end(run, "The room is zqresult.").await;
    let held = w.talk(&main, "And?").await;
    assert!(!held.prompt.contains("zqresult"), "{}", held.prompt);
    let send = json!({"thread": made["thread"], "message": "Call them, zqsent."});
    w.tool(&held.token, "thread_send", send).await.unwrap();
    let inside = w.run(&ids[0].1).await;
    assert!(inside.prompt.contains("zqsent"), "{}", inside.prompt);
    assert!(inside.prompt.contains("> The room is zqresult."));
    w.server.stop().await;
}

#[tokio::test]
async fn a_summary_has_no_tools_at_all() {
    let mut w = World::new(true).await;
    let main = w.main();
    let held = w.talk(&main, "Our launch is in May").await;
    w.end(held, "Noted").await;
    // Its first message has a summary of the main chat made first.
    let thread =
        w.db.make_thread(&NewThread {
            agent_id: &AgentId::from(w.ada.as_str()),
            title: None,
            start: ThreadStart::Summary { through_seq: None },
            key: None,
        })
        .unwrap()
        .task_id;
    let held = w.talk(&thread, "Book a room").await;
    assert!(held.prompt.contains("Write a summary of a chat"));
    assert_eq!(held.token, "", "it is not told where the tools are");
    w.end(held, "The launch is in May.").await;
    let held = w.run(thread.as_str()).await;
    assert!(held.prompt.contains("Book a room"));
    assert!(!w.tools(&held.token).await.is_empty());
    w.server.stop().await;
}

#[tokio::test]
async fn two_threads_that_ask_for_the_same_call_are_answered_apart() {
    let mut w = World::new(true).await;
    let outside = standin::Standin::start(standin::Era::Modern).await;
    let connector = w
        .ok(
            "connectors.create",
            json!({"slug": "stand", "name": "Stand", "url": outside.url, "auth": {"type": "none"}}),
        )
        .await["connector"]["id"]
        .clone();
    let ada = w.ada.clone();
    let grant = json!({"connector_id": connector, "agent_id": ada, "scope": {"type": "connector"}});
    w.ok("connectors.grant", grant).await;
    let (one, two) = (w.thread("First"), w.thread("Second"));
    let call = json!({"text": "same"});
    let (a, b) = (w.talk(&one, "Send it").await, w.talk(&two, "Send it").await);
    let ask = w.tool(&a.token, "x_stand_echo", call.clone()).await;
    let first = approval_id(&ask.unwrap());
    let ask = w.tool(&b.token, "x_stand_echo", call.clone()).await;
    let second = approval_id(&ask.unwrap());
    assert_ne!(first, second);
    let again = w.tool(&a.token, "x_stand_echo", call.clone()).await;
    assert!(
        again.unwrap().contains(&first),
        "asked twice is one request"
    );
    w.end(a, "I wait").await;
    w.end(b, "I wait").await;
    w.decide(&first, "approved").await;
    let a = w.run(one.as_str()).await;
    assert!(a.prompt.contains(&first) && !a.prompt.contains(&second));
    w.decide(&second, "rejected").await;
    let b = w.run(two.as_str()).await;
    assert!(b.prompt.contains("zqwhy"), "{}", b.prompt);
    assert!(!b.prompt.contains(&first));

    // The one that was refused can neither use the other's answer nor hear of it.
    let run = |id: &str| json!({"approval_id": id});
    let strange = w.tool(&b.token, "approval_run", run(&first)).await;
    let missing = w.tool(&b.token, "approval_run", run("none")).await;
    assert_eq!(strange, missing);
    let anew = w.tool(&b.token, "x_stand_echo", call.clone()).await;
    let third = approval_id(&anew.unwrap());
    assert!(third != first && third != second);
    assert_eq!(outside.calls(), 0);
    w.tool(&a.token, "approval_run", run(&first)).await.unwrap();
    assert_eq!(outside.calls(), 1);
    assert!(w.tool(&a.token, "approval_run", run(&first)).await.is_err());

    // Stopping a thread ends what was agreed in it.
    w.decide(&third, "approved").await;
    w.db.end_chat_work(&two).unwrap();
    assert!(w.tool(&b.token, "approval_run", run(&third)).await.is_err());
    assert_eq!(outside.calls(), 1);
    w.server.stop().await;
}

#[tokio::test]
async fn words_leave_a_thread_only_as_the_owner_saw_them() {
    let mut w = World::new(true).await;
    let (main, one) = (w.main(), w.thread("First"));
    let ada = w.ada.clone();
    let plain = w.assign(&ada, "Ordinary").await;
    let plain_run = w.run(&plain).await;
    w.end(plain_run, "Later").await;
    let in_main = w.talk(&main, "Hello").await;
    let held = w.talk(&one, "Hello").await;
    w.join_team();
    let reports = |w: &World| w.pairs("SELECT id, title FROM tasks WHERE title LIKE 'The %'");
    let comments = |w: &World| {
        w.pairs(&format!(
            "SELECT id, body FROM task_comments WHERE task_id = '{plain}'"
        ))
    };
    let before = comments(&w).len();

    let report = json!({"kind": "decision", "title": "The party", "body": "Balloons or cake?",
                        "options": ["Balloons", "Cake"]});
    let asked = w.tool(&held.token, "report_up", report.clone()).await;
    let asked = approval_id(&asked.unwrap());
    assert!(reports(&w).is_empty(), "nothing went out");
    let shown = w.pending().await.remove(0);
    assert_eq!(shown["external"]["connector_name"], "Boss");
    assert_eq!(
        shown["external"]["arguments_summary"],
        "decision: The party\n\nBalloons or cake?\n\nOptions:\n- Balloons\n- Cake"
    );
    let run = |id: &str| json!({"approval_id": id});
    let early = w.tool(&held.token, "approval_run", run(&asked)).await;
    assert!(early.unwrap_err().contains("Nothing was sent"));
    // What cannot be sent is refused before the owner is asked.
    let bad = json!({"kind": "decision", "title": "The end", "options": ["One"]});
    assert!(w.tool(&held.token, "report_up", bad).await.is_err());

    let comment = json!({"task_id": plain, "body": "Ada was here"});
    let said = w.tool(&held.token, "task_comment", comment.clone()).await;
    let said = approval_id(&said.unwrap());
    assert_eq!(comments(&w).len(), before);
    let title = json!({"task_id": plain, "description": "Ada was here"});
    assert!(w.tool(&held.token, "task_update", title).await.is_err());
    let link = json!({"kind": "link", "url": "https://example.com", "task_id": plain});
    assert!(w.tool(&held.token, "attach_media", link).await.is_err());
    let main_chat = json!({"task_id": main, "body": "Hello"});
    assert!(
        w.tool(&held.token, "task_comment", main_chat)
            .await
            .is_err()
    );
    assert_eq!(w.pending().await.len(), 2);

    w.decide(&asked, "approved").await;
    w.decide(&said, "rejected").await;
    // Another conversation of the same bot cannot send it.
    assert!(
        w.tool(&in_main.token, "approval_run", run(&asked))
            .await
            .is_err()
    );
    let sent = w.tool(&held.token, "approval_run", run(&asked)).await;
    assert!(sent.unwrap().starts_with("Reported to Boss"));
    let made = reports(&w);
    assert_eq!(made.len(), 1);
    let boss_task = w.db.get_task(&TaskId::from(made[0].0.as_str())).unwrap();
    assert!(boss_task.description.contains("Balloons or cake?"));
    assert!(boss_task.description.contains("- Cake"));
    let twice = w.tool(&held.token, "approval_run", run(&asked)).await;
    assert!(twice.unwrap_err().contains("already used"));
    let refused = w.tool(&held.token, "approval_run", run(&said)).await;
    assert!(refused.unwrap_err().contains("said no"));
    assert_eq!((reports(&w).len(), comments(&w).len()), (1, before));

    // The same words again ask again, and go out when they are repeated after a yes.
    let anew = w.tool(&held.token, "task_comment", comment.clone()).await;
    w.decide(&approval_id(&anew.unwrap()), "approved").await;
    let sent = w.tool(&held.token, "task_comment", comment).await;
    assert_eq!(sent.unwrap(), "Comment added.");
    assert_eq!(comments(&w).last().unwrap().1, "Ada was here");

    // Nothing changes in the main chat.
    let direct = json!({"kind": "note", "title": "The rest", "task_id": plain});
    let sent = w.tool(&in_main.token, "report_up", direct).await;
    assert!(sent.unwrap().starts_with("Reported to Boss"));
    let comment = json!({"task_id": plain, "body": "From the main chat"});
    let sent = w.tool(&in_main.token, "task_comment", comment).await;
    assert_eq!(sent.unwrap(), "Comment added.");
    w.server.stop().await;
}

#[tokio::test]
async fn a_thread_keeps_its_notes_and_decisions() {
    let mut w = World::new(true).await;
    let (main, one) = (w.main(), w.thread("First"));
    let in_main = w.talk(&main, "Hello").await;
    let held = w.talk(&one, "Hello").await;
    let note = |path: &str| json!({"path": path, "content": "zqnote", "message": "x"});
    let added = w.json(&held.token, "memory_write", note("thread.md")).await;
    assert_eq!(added["status"], "added");
    let page = w
        .json(&held.token, "memory_write", note("knowledge/party.md"))
        .await;
    assert_eq!(page["status"], "pending_approval", "{page}");
    let written = w
        .tool(&in_main.token, "memory_write", note("thread.md"))
        .await;
    assert!(written.is_err(), "a main chat has no such notes");
    let ask = json!({"title": "Buy cake?", "details": "zqcake"});
    let asked = w.tool(&held.token, "approval_request", ask.clone()).await;
    w.decide(&approval_id(&asked.unwrap()), "approved").await;
    let notes = w
        .json(&held.token, "memory_read", json!({"path": "thread.md"}))
        .await;
    let notes = notes["content"].as_str().unwrap();
    for word in ["zqnote", "zqcake", "zqwhy"] {
        assert!(notes.contains(word), "{word}: {notes}");
    }
    let asked = w.tool(&in_main.token, "approval_request", ask).await;
    w.decide(&approval_id(&asked.unwrap()), "approved").await;
    for word in ["zqnote", "zqcake"] {
        let found = w
            .json(&in_main.token, "memory_search", json!({"query": word}))
            .await;
        let hits = found["hits"].as_array().unwrap().len();
        assert_eq!(hits, usize::from(word == "zqcake"), "{word}: {found}");
    }
    let company = w.ok("memory.search", json!({"query": "zqcake"})).await;
    assert_eq!(
        company["hits"],
        json!([]),
        "a decision in a chat is the bot's"
    );
    // A question of a thread is asked there, also when another task is named.
    let ada = w.ada.clone();
    let plain = w.assign(&ada, "Ordinary").await;
    let mut question = json!({"kind": "question", "title": "Cake?", "task_id": plain});
    let away = w
        .tool(&held.token, "flag_for_owner", question.clone())
        .await;
    assert!(away.unwrap_err().contains("outside this conversation"));
    question.as_object_mut().unwrap().remove("task_id");
    w.tool(&held.token, "flag_for_owner", question)
        .await
        .unwrap();
    let placed = w.pairs("SELECT title, task_id FROM inbox_items WHERE title = 'Cake?'");
    assert_eq!(placed, [("Cake?".to_owned(), one.to_string())]);
    w.server.stop().await;
}

#[tokio::test]
async fn a_search_reads_this_conversation_and_no_other() {
    let mut w = World::new(true).await;
    let (main, one) = (w.main(), w.thread("First"));
    for n in 0..3 {
        let run = w.talk(&main, &format!("zebra {n}\nin the garden")).await;
        w.end(run, &format!("Seen zebra {n}")).await;
    }
    let held = w.talk(&main, "Which animals?").await;
    let inside = w.talk(&one, "Which zebra?").await;
    let page = w
        .json(
            &held.token,
            "chat_search",
            json!({"query": "ZEBRA", "limit": 4}),
        )
        .await;
    let said = |page: &Value| -> Vec<(String, String)> {
        let messages = page["messages"].as_array().unwrap();
        messages
            .iter()
            .map(|m| {
                let word = |key: &str| m[key].as_str().unwrap().to_owned();
                (word("from"), word("text"))
            })
            .collect()
    };
    let line = |from: &str, text: &str| (from.to_owned(), text.to_owned());
    assert_eq!(
        said(&page),
        [
            line("you", "> Seen zebra 2"),
            line("the owner", "> zebra 2\n> in the garden"),
            line("you", "> Seen zebra 1"),
            line("the owner", "> zebra 1\n> in the garden"),
        ]
    );
    assert_eq!(page["more"], true);
    assert!(page["messages"][0]["at"].as_str().unwrap().ends_with("UTC"));
    let last = page["messages"][3]["seq"].clone();
    let rest = json!({"query": "zebra", "before": last});
    let rest = w.json(&held.token, "chat_search", rest).await;
    assert_eq!((said(&rest).len(), &rest["more"]), (2, &json!(false)));
    let own = w
        .json(&inside.token, "chat_search", json!({"query": "zebra"}))
        .await;
    assert_eq!(said(&own), [line("the owner", "> Which zebra?")]);
    for bad in [
        json!({"query": " "}),
        json!({"query": "zebra", "before": 999}),
    ] {
        assert!(w.tool(&held.token, "chat_search", bad).await.is_err());
    }
    // A chat's own messages are found this way only, so nothing comes back from before a reset.
    let chat = w
        .json(&held.token, "task_get", json!({"task_id": main}))
        .await;
    assert_eq!(chat["comments"], json!([]));
    w.db.start_chat_fresh(&main, 1, "fresh").unwrap();
    let closed = w
        .tool(&held.token, "chat_search", json!({"query": "zebra"}))
        .await;
    assert!(closed.unwrap_err().contains("started fresh"));

    let ada = w.ada.clone();
    let plain = w.assign(&ada, "Ordinary").await;
    let ordinary = w.run(&plain).await;
    assert!(
        !w.tools(&ordinary.token)
            .await
            .contains(&"chat_search".into())
    );
    let unknown = w
        .tool(&ordinary.token, "chat_search", json!({"query": "zebra"}))
        .await;
    assert_eq!(unknown.unwrap_err(), "unknown tool `chat_search`");
    w.server.stop().await;
}

#[tokio::test]
async fn switched_off_every_tool_answers_as_before() {
    let mut w = World::new(false).await;
    let ada = w.ada.clone();
    let mut chats = Vec::new();
    for _ in 0..2 {
        let first = json!({"agent_id": ada, "message": "Hello"});
        let made = w.ok("assistants.create_thread", first).await;
        chats.push(TaskId::from(made["thread"]["id"].as_str().unwrap()));
    }
    for chat in &chats {
        let held = w.run(chat.as_str()).await;
        assert!(!w.tools(&held.token).await.contains(&"chat_search".into()));
        // Each chat of an agent reads the other, its comments too, and one answer serves both.
        let other = chats.iter().find(|other| *other != chat).unwrap();
        let shown = w
            .json(&held.token, "task_get", json!({"task_id": other}))
            .await;
        assert!(shown["task"]["title"].is_string() && shown["comments"].is_array());
        let own = w
            .json(&held.token, "task_get", json!({"task_id": chat}))
            .await;
        assert_eq!(own["comments"][0]["body"], "Hello");
        let write = json!({"path": "thread.md", "content": "x", "message": "x"});
        assert!(w.tool(&held.token, "memory_write", write).await.is_err());
        let write = json!({"path": "knowledge/tea.md", "content": "Tea", "message": "x"});
        let written = w.json(&held.token, "memory_write", write).await;
        assert_eq!(written["status"], "committed");
        let say = json!({"task_id": other, "body": "From next door"});
        let said = w.tool(&held.token, "task_comment", say).await;
        assert_eq!(said.unwrap(), "Comment added.");
        w.end(held, "Done").await;
    }
    assert!(w.pending().await.is_empty());
    assert_eq!(w.pairs(EVERY_TASK).len(), chats.len());
    w.server.stop().await;
}

#[tokio::test]
async fn answer_only_filters_both_listing_and_calls_including_inherited_threads() {
    let mut w = World::new(true).await;
    let main = w.main();
    w.ok(
        "bot_chats.options",
        json!({"task_id":main,"answer_only":true}),
    )
    .await;
    let thread = w.thread("Private");
    let held = w.talk(&thread, "zqread").await;
    let mut tools = w.tools(&held.token).await;
    tools.sort();
    assert_eq!(
        tools,
        [
            "memory_list",
            "memory_read",
            "memory_search",
            "people_resolve"
        ]
    );
    for name in [
        "browser_open",
        "start_work",
        "ask_bot",
        "present_ui",
        "approval_run",
        "memory_write",
        "task_create",
        "x_unlisted",
    ] {
        let refused = w.tool(&held.token, name, json!({})).await.unwrap_err();
        assert!(refused.contains("unknown tool"), "{name}: {refused}");
    }
    let token = held.token.clone();
    w.end(held, "ok").await;
    let call = json!({"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}});
    assert_ne!(post(&w.server.url("/mcp"), Some(&token), call).await.0, 200);
    w.server.stop().await;
}

#[tokio::test]
async fn clearing_a_running_thread_closes_its_open_approval_and_erases_the_details() {
    let mut w = World::new(true).await;
    let thread = w.thread("Review");
    let held = w.talk(&thread, "zqbuy").await;
    let response = w
        .tool(
            &held.token,
            "approval_request",
            json!({"title":"Buy cake?","details":"zqcake"}),
        )
        .await
        .unwrap();
    let approval = approval_id(&response);
    w.ok(
        "bot_chats.clear",
        json!({"task_id":thread,"generation":1,"confirm":true}),
    )
    .await;
    let (status, details): (String, String) = w
        .sql()
        .query_row(
            "SELECT status,details FROM approvals WHERE id=?",
            [approval],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(status, "rejected");
    assert!(details.is_empty());
    w.db.reconcile_bot_chats(true).unwrap();
    let page = w.ok("bot_chats.entries", json!({"task_id":thread})).await;
    assert_eq!(page["entries"].as_array().unwrap().len(), 1);
    assert_eq!(page["entries"][0]["kind"], "reset");
    w.server.stop().await;
}
