//! Outside actions in work one bot asked another for (`plan/51` §5, appendix D). Every setting of
//! the owner that lets calls through is on, and still nothing goes out before he read it. Most rows
//! of the hand-offs are written by hand, and one test asks with `ask_bot`. The rules one by one
//! are in the store's `guard` tests, the browser in `managed_browser.rs`, trackers in
//! `project_trackers.rs` and triggers in `triggers.rs`.

mod common;
#[path = "../../connectors/tests/standin/mod.rs"]
mod standin;

use std::sync::Arc;

use async_trait::async_trait;
use common::{Client, PATIENCE, TestServer, insert_ask, post};
use serde_json::{Value, json};
use standin::{Era, Standin};
use tokio::sync::{mpsc, oneshot};
use zerohead_core::{AdapterKind, AgentId, CompanyId, RunId};
use zerohead_runner::{
    AgentAdapter, CancelHandle, RunEvent, RunHandle, RunOutcome, RunSpec, RunnerError,
};
use zerohead_store::{ChatSend, CompanyDb};

/// Each run reports itself and goes on until the test ends it.
struct Stage(mpsc::UnboundedSender<Held>);

struct Held {
    run: String,
    task: String,
    token: String,
    end: oneshot::Sender<()>,
}

#[async_trait]
impl AgentAdapter for Stage {
    fn kind(&self) -> AdapterKind {
        AdapterKind::ClaudeCode
    }

    async fn start(&self, spec: RunSpec) -> Result<RunHandle, RunnerError> {
        let (end, ended) = oneshot::channel();
        let _ = self.0.send(Held {
            run: spec.run_id,
            task: spec.task_id.unwrap_or_default(),
            token: spec.mcp.map(|mcp| mcp.token).unwrap_or_default(),
            end,
        });
        let (events, received) = mpsc::channel(4);
        let cancel = CancelHandle::new();
        let cancelled = cancel.clone();
        tokio::spawn(async move {
            let _ = events.send(RunEvent::Started { pid: 1 }).await;
            let outcome = tokio::select! {
                Ok(()) = ended => RunOutcome::Succeeded,
                () = cancelled.cancelled() => RunOutcome::Cancelled,
            };
            let finished = RunEvent::Finished {
                outcome,
                exit_code: None,
                error: None,
                result_text: Some("I wait".into()),
            };
            let _ = events.send(finished).await;
        });
        Ok(RunHandle {
            events: received,
            cancel,
        })
    }
}

async fn server(home: Option<&tempfile::TempDir>) -> (TestServer, mpsc::UnboundedReceiver<Held>) {
    let (sender, started) = mpsc::unbounded_channel();
    let server = TestServer::start_with(|config| {
        if let Some(home) = home {
            config.home = home.path().join("data");
        }
        let stage = Arc::new(Stage(sender));
        config.engine.adapters = Arc::new(move |_| Ok(stage.clone() as Arc<dyn AgentAdapter>));
        config.engine.max_runs = 16;
        config.engine.runs_per_hour = 200;
    })
    .await;
    (server, started)
}

/// Ada has Bo below her, he has Cy, and she has Dee. A run of Ada in her chat goes on for the whole
/// test. The connector is called "stand", asks for nothing and may be used by everybody.
struct World {
    server: TestServer,
    client: Client,
    started: mpsc::UnboundedReceiver<Held>,
    waiting: Vec<Held>,
    company: String,
    db: Arc<CompanyDb>,
    bo: String,
    cy: String,
    dee: String,
    asking: Held,
    connector: Value,
    outside: Standin,
}

impl World {
    async fn new() -> Self {
        let (server, mut started) = server(None).await;
        let mut client = server.client().await;
        let made = client.ok("companies.create", json!({"name": "Acme"})).await;
        let company = made["company"]["id"].as_str().unwrap().to_owned();
        let mut agents: Vec<String> = Vec::new();
        for name in ["Ada", "Bo", "Cy", "Dee"] {
            let params = json!({"company_id": company, "name": name, "title": "Helper",
                                "adapter": "claude_code", "reports_to": agents.last()});
            let made = client.ok("agents.create", params).await;
            agents.push(made["agent"]["id"].as_str().unwrap().to_owned());
        }
        let outside = Standin::start_with(
            Era::Modern,
            ["echo", "list_notes"]
                .map(|name| standin::tool(name, name))
                .into(),
        )
        .await;
        let connector = client
            .ok(
                "connectors.create",
                json!({"company_id": company, "slug": "stand", "name": "Stand",
                       "url": outside.url, "auth": {"type": "none"}}),
            )
            .await["connector"]["id"]
            .clone();
        client
            .ok(
                "connectors.update",
                json!({"company_id": company, "connector_id": connector,
                       "approval": {"type": "never"}}),
            )
            .await;
        client
            .ok(
                "companies.update_settings",
                json!({"company_id": company, "outside_calls_need_approval": false}),
            )
            .await;
        let db = server
            .server
            .store()
            .company(&CompanyId::from(company.as_str()))
            .unwrap();
        let ada = AgentId::from(agents[0].as_str());
        let main = db.open_main_chat(&ada).unwrap();
        db.send_to_chat(&ChatSend {
            chat: &main.task_id,
            generation: main.generation,
            key: "1",
            body: "Ask Bo",
            reply_to_seq: None,
            invocation: None,
            upload_ids: &[],
            uploads: &[],
        })
        .unwrap();
        let asking = tokio::time::timeout(PATIENCE, started.recv())
            .await
            .expect("Ada answers")
            .unwrap();
        let [_, bo, cy, dee] = <[String; 4]>::try_from(agents).unwrap();
        Self {
            server,
            client,
            started,
            waiting: Vec::new(),
            company,
            db,
            bo,
            cy,
            dee,
            asking,
            connector,
            outside,
        }
    }

    async fn ok(&mut self, method: &str, mut params: Value) -> Value {
        params["company_id"] = json!(self.company);
        self.client.ok(method, params).await
    }

    async fn run(&mut self, task: &str) -> Held {
        loop {
            if let Some(at) = self.waiting.iter().position(|held| held.task == task) {
                return self.waiting.remove(at);
            }
            let held = tokio::time::timeout(PATIENCE, self.started.recv())
                .await
                .unwrap_or_else(|_| panic!("no run of {task}"))
                .unwrap();
            self.waiting.push(held);
        }
    }

    async fn end(&self, held: Held) {
        let run = RunId::from(held.run);
        held.end.send(()).unwrap();
        tokio::time::timeout(PATIENCE, async {
            while self.db.get_run(&run).unwrap().finished_at.is_none() {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the run did not end");
    }

    /// Ordinary work the owner gives, and its run.
    async fn ordinary(&mut self, agent: &str) -> Held {
        let task = json!({"title": "Ordinary", "assignee_agent_id": agent});
        let task = self.ok("tasks.create", task).await;
        self.run(task["task"]["id"].as_str().unwrap()).await
    }

    /// The run of a hand-off asks another bot, and that one starts.
    async fn ask(&mut self, id: &str, from: &str, token: &str, bot: &str) -> Held {
        let hold = self.server.server.engine().hold_for_update().await;
        let task = json!({"title": "Tell the team", "assignee_agent_id": bot});
        let task = self.json(token, "task_create", task).await;
        let task = task["id"].as_str().unwrap().to_owned();
        insert_ask(self.server.dir.path(), &self.company, id, from, &task);
        drop(hold);
        self.run(&task).await
    }

    /// Ada asks Bo.
    async fn ask_bo(&mut self) -> Held {
        let (run, token) = (self.asking.run.clone(), self.asking.token.clone());
        let bo = self.bo.clone();
        self.ask("h1", &run, &token, &bo).await
    }

    fn sql(&self, sql: &str) {
        let path = format!("data/companies/{}/company.sqlite", self.company);
        let conn = rusqlite::Connection::open(self.server.dir.path().join(path)).unwrap();
        conn.busy_timeout(PATIENCE).unwrap();
        conn.execute_batch(sql).unwrap();
    }

    async fn mcp(&self, token: &str, method: &str, params: Value) -> Value {
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
        post(&self.server.url("/mcp"), Some(token), body).await.1
    }

    async fn tool(&self, token: &str, name: &str, arguments: Value) -> Result<String, String> {
        let params = json!({"name": name, "arguments": arguments});
        let answer = self.mcp(token, "tools/call", params).await;
        let text = answer["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or_else(|| panic!("{name}: {answer}"))
            .to_owned();
        if answer["result"]["isError"] == true {
            Err(text)
        } else {
            Ok(text)
        }
    }

    async fn json(&self, token: &str, name: &str, arguments: Value) -> Value {
        serde_json::from_str(&self.tool(token, name, arguments).await.unwrap()).unwrap()
    }

    async fn send(&self, held: &Held, arguments: Value) -> Result<String, String> {
        self.tool(&held.token, "x_stand_echo", arguments).await
    }

    async fn use_yes(&self, held: &Held, id: &str) -> Result<String, String> {
        self.tool(&held.token, "approval_run", json!({"approval_id": id}))
            .await
    }

    async fn pending(&mut self) -> Vec<Value> {
        let listed = self
            .ok("approvals.list", json!({"status": "pending"}))
            .await;
        listed["approvals"].as_array().unwrap().clone()
    }

    async fn decide(&mut self, id: &str) -> Value {
        let params = json!({"approval_id": id, "decision": "approved"});
        self.ok("approvals.decide", params).await["approval"].clone()
    }
}

fn approval_id(answer: Result<String, String>) -> String {
    let answer = answer.unwrap();
    let (_, id) = answer
        .split_once("Approval ID: ")
        .unwrap_or_else(|| panic!("no approval in {answer}"));
    id.trim().to_owned()
}

fn refused(answer: Result<String, String>, words: &str) {
    let answer = answer.unwrap_err();
    assert!(answer.contains(words), "{answer}");
}

#[tokio::test]
async fn nothing_goes_out_before_the_owner_read_it_whatever_the_settings_allow() {
    let mut w = World::new().await;
    let bo = w.bo.clone();
    // The same calls in ordinary work, and in work Ada gives herself, are made at once.
    let ordinary = w.ordinary(&bo).await;
    w.send(&ordinary, json!({"text": "Hello"})).await.unwrap();
    w.end(ordinary).await;
    w.send(&w.asking, json!({"text": "Hello"})).await.unwrap();
    assert_eq!(w.outside.calls(), 2);
    assert!(w.pending().await.is_empty());

    let run = w.ask_bo().await;
    let listed = w.mcp(&run.token, "tools/list", json!({})).await;
    let asks = |name: &str| {
        let tools = listed["result"]["tools"].as_array().unwrap();
        let tool = tools.iter().find(|tool| tool["name"] == name).unwrap();
        let text = tool["description"].as_str().unwrap();
        text.contains("needs the owner's approval")
    };
    assert!(asks("x_stand_echo") && !asks("x_stand_list_notes"));
    // Reading keeps the settings.
    w.tool(&run.token, "x_stand_list_notes", json!({}))
        .await
        .unwrap();
    assert_eq!(w.outside.calls(), 3);

    let body = format!("Dear all, {} zqtail", "a".repeat(7_000));
    let call = json!({"text": body, "to": "team@example.com\u{202e}"});
    let id = approval_id(w.send(&run, call.clone()).await);
    assert_eq!(approval_id(w.send(&run, call.clone()).await), id);
    assert_eq!(w.outside.calls(), 3);
    let shown = w.pending().await;
    assert_eq!(shown.len(), 1);
    let handoff = &shown[0]["handoff"];
    assert_eq!(handoff["asked_by"][0]["name"], "Ada");
    assert_eq!(handoff["handoff_id"], "h1");
    assert_eq!(handoff["generation"], 1);
    assert_eq!(handoff["task_title"], "Tell the team");
    assert_eq!(handoff["destination"], "Stand");

    // The owner can read every character. Nobody else is told more than the start.
    let cut = w.ok("approvals.payload", json!({"approval_id": id})).await;
    assert_eq!(
        (&cut["more"], &cut["hidden"]),
        (&json!(true), &json!(false))
    );
    assert!(!cut.to_string().contains("zqtail"));
    let whole = json!({"approval_id": id, "whole": true});
    let whole = w.ok("approvals.payload", whole).await;
    assert_eq!(whole["more"], false);
    assert_eq!(whole["parts"][0], json!({"label": "text", "text": body}));
    assert_eq!(
        whole["parts"][1],
        json!({"label": "to", "text": "team@example.com⟨U+202E⟩"})
    );
    let mut told = shown[0].to_string();
    for method in ["activity.list", "inbox.list", "connectors.calls"] {
        told.push_str(&w.ok(method, json!({})).await.to_string());
    }
    assert!(told.contains("Dear all") && !told.contains("zqtail"));

    // Other words are another request.
    let other = json!({"text": "Hello"});
    let second = approval_id(w.send(&run, other.clone()).await);
    assert_ne!(second, id);
    assert_eq!(w.decide(&id).await["status"], "approved");
    refused(w.use_yes(&run, &second).await, "waiting for the owner");
    w.use_yes(&run, &id).await.unwrap();
    assert_eq!(w.outside.calls(), 4);
    let sent = w.outside.seen();
    let sent = sent.iter().rfind(|seen| seen.tool.is_some()).unwrap();
    assert_eq!(sent.body["params"]["arguments"], call);
    refused(w.use_yes(&run, &id).await, "already used");

    // Two at once are one call, and the same call later is asked about anew.
    w.decide(&second).await;
    let (a, b) = tokio::join!(w.use_yes(&run, &second), w.use_yes(&run, &second));
    assert_ne!(a.is_ok(), b.is_ok(), "{a:?} {b:?}");
    assert_eq!(w.outside.calls(), 5);
    assert_ne!(approval_id(w.send(&run, other).await), second);
    assert_eq!(w.outside.calls(), 5);
    w.server.stop().await;
}

#[tokio::test]
async fn a_yes_counts_for_its_own_work_and_bot() {
    let mut w = World::new().await;
    let (bo, cy) = (w.bo.clone(), w.cy.clone());
    // The owner agreed to the same call in other work of the same bot.
    w.ok(
        "companies.update_settings",
        json!({"outside_calls_need_approval": true}),
    )
    .await;
    let connector = w.connector.clone();
    let always = json!({"connector_id": connector, "approval": {"type": "always"}});
    w.ok("connectors.update", always).await;
    let call = json!({"text": "Hello"});
    let ordinary = w.ordinary(&bo).await;
    let outside = approval_id(w.send(&ordinary, call.clone()).await);
    w.end(ordinary).await;
    let run = w.ask_bo().await;
    assert_eq!(w.decide(&outside).await["status"], "approved");
    // It was asked in another conversation too, so he is not told more.
    refused(w.use_yes(&run, &outside).await, "no approval of yours");
    let id = approval_id(w.send(&run, call.clone()).await);
    assert_ne!(id, outside);
    assert_eq!(w.outside.calls(), 0);
    assert_eq!(w.decide(&id).await["status"], "approved");

    // Another bot of the same work, and another task of the same bot.
    let part = json!({"title": "Part", "assignee_agent_id": cy, "parent_task_id": run.task});
    let part = w.json(&run.token, "task_create", part).await;
    let of_cy = w.run(part["id"].as_str().unwrap()).await;
    refused(w.use_yes(&of_cy, &id).await, "no approval of yours");
    let more = json!({"title": "More", "assignee_agent_id": bo, "parent_task_id": run.task});
    w.json(&run.token, "task_create", more).await;
    w.use_yes(&run, &id).await.unwrap();
    assert_eq!(w.outside.calls(), 1);
    w.server.stop().await;
}

#[tokio::test]
async fn work_three_deep_stays_under_the_guard_with_another_assignee_and_parent() {
    let mut w = World::new().await;
    let (bo, cy, dee) = (w.bo.clone(), w.cy.clone(), w.dee.clone());
    let run = w.ask_bo().await;
    let part = json!({"title": "Part", "assignee_agent_id": cy, "parent_task_id": run.task});
    let part = w.json(&run.token, "task_create", part).await;
    let of_cy = w.run(part["id"].as_str().unwrap()).await;
    // Cy is the third bot, so he gives nothing on. The owner does.
    let deep = json!({"title": "Deep", "assignee_agent_id": dee, "parent_task_id": of_cy.task});
    refused(
        w.tool(&of_cy.token, "task_create", deep).await,
        "At most 3 bots",
    );
    let deep = json!({"title": "Deep", "assignee_agent_id": cy, "parent_task_id": of_cy.task});
    let deep = w.json(&of_cy.token, "task_create", deep).await;
    let deep = deep["id"].as_str().unwrap().to_owned();
    let give = json!({"task_id": deep, "assignee_agent_id": dee});
    w.ok("tasks.update", give).await;
    let of_dee = w.run(&deep).await;
    let call = json!({"text": "Hello"});
    let first = approval_id(w.send(&of_dee, call.clone()).await);
    let shown = w.pending().await.remove(0);
    assert_eq!(shown["handoff"]["task_id"], json!(run.task));
    assert_eq!(shown["task_id"], json!(deep));
    w.end(of_dee).await;

    // The owner moves it. Its old request ends with that, and the new bot asks for itself.
    w.end(run).await;
    let moved = json!({"task_id": deep, "assignee_agent_id": bo, "parent_task_id": null,
                       "title": "Something else"});
    w.ok("tasks.update", moved).await;
    let decided = w.decide(&first).await;
    assert_eq!(decided["status"], "rejected");
    assert!(
        decided["reason"]
            .as_str()
            .unwrap()
            .contains("somebody else")
    );
    let of_bo = w.run(&deep).await;
    refused(w.use_yes(&of_bo, &first).await, "no approval of yours");
    approval_id(w.send(&of_bo, call).await);
    assert_eq!(w.outside.calls(), 0);
    w.server.stop().await;
}

#[tokio::test]
async fn what_was_taken_back_since_the_yes_is_seen_and_a_restart_changes_nothing() {
    let mut w = World::new().await;
    let run = w.ask_bo().await;
    let call = json!({"text": "Hello"});
    let id = approval_id(w.send(&run, call.clone()).await);
    assert_eq!(w.decide(&id).await["status"], "approved");
    let connector = w.connector.clone();

    let granular = json!({"granular_connector_access": true, "agents_use_all_connectors": false});
    w.ok("companies.update_settings", granular).await;
    refused(w.use_yes(&run, &id).await, "may not use the tool");
    let everybody = json!({"granular_connector_access": false});
    w.ok("companies.update_settings", everybody).await;
    let off = json!({"connector_id": connector, "disabled_tools": ["echo"]});
    w.ok("connectors.update", off).await;
    refused(w.use_yes(&run, &id).await, "switched off");
    let on = json!({"connector_id": connector, "disabled_tools": []});
    w.ok("connectors.update", on).await;

    w.sql("UPDATE handoffs SET state = 'dismissed', ended = 'stopped', ended_at = 1e15");
    refused(w.use_yes(&run, &id).await, "was stopped");
    refused(
        w.send(&run, json!({"text": "Another"})).await,
        "was stopped",
    );
    assert_eq!(w.outside.calls(), 0);
    w.tool(&run.token, "x_stand_list_notes", json!({}))
        .await
        .unwrap();
    w.sql("UPDATE handoffs SET state = 'replaced', ended = NULL, ended_at = NULL");
    refused(w.use_yes(&run, &id).await, "started again");
    w.sql("UPDATE handoffs SET state = 'open'");

    // The yes outlives the computer, for one call.
    let World {
        server: old,
        client,
        company,
        outside,
        ..
    } = w;
    drop(client);
    let home = old.dir;
    old.server.shutdown().await;
    let (server, mut started) = server(Some(&home)).await;
    let again = loop {
        let held = tokio::time::timeout(PATIENCE, started.recv())
            .await
            .expect("the decision still wakes Bo")
            .unwrap();
        if held.task == run.task {
            break held;
        }
    };
    let calls = outside.calls();
    for ok in [true, false] {
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                          "params": {"name": "approval_run", "arguments": {"approval_id": id}}});
        let answer = post(&server.url("/mcp"), Some(&again.token), body).await.1;
        assert_ne!(answer["result"]["isError"] == true, ok, "{answer}");
    }
    assert_eq!(outside.calls(), calls + 1);
    let mut client = server.client().await;
    let listed = json!({"company_id": company, "status": "pending"});
    let listed = client.ok("approvals.list", listed).await;
    assert_eq!(listed["approvals"], json!([]));
    server.stop().await;
}

#[tokio::test]
async fn work_asked_for_with_the_tool_is_under_the_guard_and_always_allow_is_not_about_it() {
    let mut w = World::new().await;
    let token = w.asking.token.clone();
    // Dee is far below Ada, so nobody has to say yes to the work.
    let ask = json!({"bot": w.dee, "brief": "Tell the team"});
    let sent = w.json(&token, "ask_bot", ask).await;
    let id = json!({"handoff_id": sent["id"]});
    let open = w.ok("handoffs.get", id).await;
    let task = open["handoff"]["task"]["id"].as_str().unwrap().to_owned();
    let run = w.run(&task).await;
    w.send(&run, json!({"text": "Hello"})).await.unwrap();
    assert_eq!(w.outside.calls(), 0);
    let waiting = w.pending().await;
    assert_eq!(waiting.len(), 1);
    assert_eq!(waiting[0]["handoff"]["asked_by"][0]["name"], "Ada");
    let id = waiting[0]["id"].as_str().unwrap().to_owned();
    w.decide(&id).await;
    w.use_yes(&run, &id).await.unwrap();
    assert_eq!(w.outside.calls(), 1);
    // The decision wakes Dee once more, and only then is the work over.
    w.end(run).await;
    let decided = w.run(&task).await;
    w.end(decided).await;
    // Her own answer afterwards is ordinary work again.
    let asking = std::mem::replace(
        &mut w.asking,
        Held {
            run: String::new(),
            task: String::new(),
            token: String::new(),
            end: oneshot::channel().0,
        },
    );
    let main = asking.task.clone();
    w.end(asking).await;
    let answer = w.run(&main).await;
    w.send(&answer, json!({"text": "Hello"})).await.unwrap();
    assert_eq!(w.outside.calls(), 2);
}
