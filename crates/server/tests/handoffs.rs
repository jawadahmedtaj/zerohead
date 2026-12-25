//! Bots that ask each other for work, over the protocol and the bots' own tools (`plan/51` §5, API
//! level 78): what the owner sees and can press, and that only he lets a bot ask another team. What
//! may go outside in such work is in `handoff_policy.rs`.

mod common;

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use common::{Client, PATIENCE, TestServer, post};
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot};
use zerohead_core::{AdapterKind, CompanyId, RunId, TaskId};
use zerohead_runner::{
    AgentAdapter, CancelHandle, RunEvent, RunHandle, RunOutcome, RunSpec, RunnerError,
};
use zerohead_store::CompanyDb;

struct Stage(mpsc::UnboundedSender<Held>);

/// A run that goes on until the test ends it.
struct Held {
    run: RunId,
    task: String,
    token: String,
    prompt: String,
    end: oneshot::Sender<(RunOutcome, String)>,
}

#[async_trait]
impl AgentAdapter for Stage {
    fn kind(&self) -> AdapterKind {
        AdapterKind::ClaudeCode
    }

    async fn start(&self, spec: RunSpec) -> Result<RunHandle, RunnerError> {
        let (end, ended) = oneshot::channel();
        let _ = self.0.send(Held {
            run: RunId::from(spec.run_id),
            task: spec.task_id.unwrap_or_default(),
            token: spec.mcp.map(|mcp| mcp.token).unwrap_or_default(),
            prompt: spec.prompt,
            end,
        });
        let (events, received) = mpsc::channel(4);
        let cancel = CancelHandle::new();
        let cancelled = cancel.clone();
        tokio::spawn(async move {
            let _ = events.send(RunEvent::Started { pid: 1 }).await;
            let (outcome, text) = tokio::select! {
                Ok(end) = ended => end,
                () = cancelled.cancelled() => (RunOutcome::Cancelled, String::new()),
            };
            let good = outcome == RunOutcome::Succeeded;
            let finished = RunEvent::Finished {
                outcome,
                exit_code: None,
                error: (!good).then(|| "it broke".into()),
                result_text: good.then_some(text),
            };
            let _ = events.send(finished).await;
        });
        Ok(RunHandle {
            events: received,
            cancel,
        })
    }
}

/// Ada leads Bo. Dee is in nobody's team.
struct World {
    server: TestServer,
    client: Client,
    started: mpsc::UnboundedReceiver<Held>,
    waiting: Vec<Held>,
    company: String,
    db: Arc<CompanyDb>,
    ada: String,
    bo: String,
    dee: String,
    main: String,
    keys: u32,
}

impl World {
    async fn new() -> Self {
        let mut started = None;
        let server = TestServer::start_with(|config| {
            let (sender, receiver) = mpsc::unbounded_channel();
            started = Some(receiver);
            let stage = Arc::new(Stage(sender));
            config.engine.adapters = Arc::new(move |_| Ok(stage.clone() as Arc<dyn AgentAdapter>));
            config.engine.max_runs = 8;
        })
        .await;
        let mut client = server.client().await;
        let company =
            text(&client.ok("companies.create", json!({"name": "Acme"})).await["company"]["id"]);
        client
            .ok("events.subscribe", json!({"company_id": company}))
            .await;
        let store = server.server.store();
        let db = store.company(&CompanyId::from(company.as_str())).unwrap();
        let mut w = Self {
            server,
            client,
            started: started.unwrap(),
            waiting: Vec::new(),
            company,
            db,
            ada: String::new(),
            bo: String::new(),
            dee: String::new(),
            main: String::new(),
            keys: 0,
        };
        w.ada = w.agent("Ada", Value::Null).await;
        w.bo = w.agent("Bo", json!(w.ada)).await;
        w.dee = w.agent("Dee", Value::Null).await;
        let opened = json!({"agent_id": w.ada});
        w.main = text(&w.ok("bot_chats.open", opened).await["chat"]["task_id"]);
        w
    }

    async fn agent(&mut self, name: &str, above: Value) -> String {
        let agent = json!({"name": name, "title": format!("{name} helps"),
                           "adapter": "claude_code", "reports_to": above});
        text(&self.ok("agents.create", agent).await["agent"]["id"])
    }

    async fn ok(&mut self, method: &str, mut params: Value) -> Value {
        params["company_id"] = json!(self.company);
        self.client.ok(method, params).await
    }

    async fn fails(&mut self, method: &str, mut params: Value) -> String {
        params["company_id"] = json!(self.company);
        self.client.fails(method, params).await
    }

    /// The owner writes in Ada's chat, and her reply begins.
    async fn talk(&mut self, body: &str) -> Held {
        self.keys += 1;
        let main = self.main.clone();
        let generation = self
            .db
            .bot_chat(&TaskId::from(main.as_str()))
            .unwrap()
            .generation;
        let key = format!("key-{}", self.keys);
        let params = json!({"task_id": main, "generation": generation, "key": key, "body": body});
        self.ok("bot_chats.send", params).await;
        self.run(&main).await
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

    async fn end(&self, held: Held, text: &str) {
        let _ = held.end.send((RunOutcome::Succeeded, text.to_owned()));
        self.ended(&held.run).await;
    }

    async fn ended(&self, run: &RunId) {
        tokio::time::timeout(PATIENCE, async {
            while self.db.get_run(run).unwrap().finished_at.is_none() {
                tokio::time::sleep(Duration::from_millis(10)).await;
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
        tools.iter().map(|tool| text(&tool["name"])).collect()
    }

    async fn tool(&self, token: &str, name: &str, arguments: Value) -> Result<Value, String> {
        let params = json!({"name": name, "arguments": arguments});
        let answer = self.mcp(token, "tools/call", params).await;
        let said = text(&answer["result"]["content"][0]["text"]);
        if answer["result"]["isError"] == true {
            Err(said)
        } else {
            Ok(serde_json::from_str(&said).unwrap_or_else(|_| json!(said)))
        }
    }

    /// The last entry of a kind in Ada's chat.
    async fn entry(&mut self, kind: &str) -> Value {
        let main = json!({"task_id": self.main});
        let page = self.ok("bot_chats.entries", main).await;
        let mut entries = page["entries"].as_array().unwrap().iter();
        let found = entries.rfind(|entry| entry["kind"] == kind);
        found.unwrap_or_else(|| panic!("no {kind}: {page}")).clone()
    }

    async fn task_of(&mut self, handoff: &Value) -> String {
        let id = json!({"handoff_id": handoff});
        text(&self.ok("handoffs.get", id).await["handoff"]["task"]["id"])
    }
}

fn text(value: &Value) -> String {
    value
        .as_str()
        .unwrap_or_else(|| panic!("no text: {value}"))
        .to_owned()
}

#[tokio::test]
async fn the_owner_sees_who_asked_whom_what_was_sent_and_what_came_back() {
    let mut w = World::new().await;
    let (ada, bo) = (w.ada.clone(), w.bo.clone());
    let reply = w.talk("Check the prices").await;
    let tools = w.tools(&reply.token).await;
    assert!(tools.contains(&"ask_bot".into()) && tools.contains(&"bot_directory".into()));
    let listed = w
        .tool(&reply.token, "bot_directory", json!({}))
        .await
        .unwrap();
    let bots = listed["bots"].as_array().unwrap();
    let asks: Vec<_> = bots
        .iter()
        .map(|bot| (text(&bot["name"]), bot["owner_is_asked_first"] == true))
        .collect();
    assert_eq!(asks, [("Bo".into(), false), ("Dee".into(), true)]);
    let unknown = json!({"bot": "Max", "brief": "Help"});
    let unknown = w.tool(&reply.token, "ask_bot", unknown).await.unwrap_err();
    assert!(unknown.contains("Dee helps"), "{unknown}");

    let ask = json!({"bot": "bo", "brief": "Check the page.\nEvery price.",
                     "done_when": "All are checked", "reply": "advice"});
    let sent = w.tool(&reply.token, "ask_bot", ask).await.unwrap();
    assert_eq!(sent["state"], "sent");
    let line = w.entry("handoff").await;
    assert_eq!(
        (&line["text"], &line["from_agent_id"]),
        (&json!("Check the page."), &json!(bo))
    );
    assert_eq!(line["handoff"]["id"], sent["id"]);
    assert_eq!(line["handoff"]["asked_by"], json!(ada));
    w.end(reply, "I asked Bo.").await;

    let task = w.task_of(&sent["id"]).await;
    let bos = w.run(&task).await;
    assert!(bos.prompt.contains("Ada asked you for this"));
    assert_eq!(w.entry("handoff").await["handoff"]["state"], "working");
    w.end(bos, "Raise two of them.").await;
    let answer = w.run(&w.main.clone()).await;
    assert!(
        answer.prompt.contains("Advice from Bo"),
        "{}",
        answer.prompt
    );
    w.end(answer, "Bo says: raise two.").await;

    let result = w.entry("result").await;
    assert_eq!(result["text"], "Raise two of them.");
    assert_eq!(result["from_agent_id"], json!(bo));
    assert_eq!(result["handoff"]["state"], "done");
    let id = json!({"handoff_id": sent["id"]});
    let open = w.ok("handoffs.get", id.clone()).await;
    assert_eq!(open["brief"], "Check the page.\nEvery price.");
    assert_eq!(open["done_when"], "All are checked");
    assert_eq!(open["result"], "Raise two of them.");
    assert_eq!(open["above"][0]["by"]["is"], "owner");
    assert_eq!(open["runs"].as_array().unwrap().len(), 1);
    // Stopping what is over changes nothing.
    let stopped = w.ok("handoffs.stop", id).await;
    assert_eq!(stopped["handoff"]["state"], "done");
    assert_eq!(
        w.fails("handoffs.get", json!({"handoff_id": "x:1"})).await,
        "not_found"
    );
}

#[tokio::test]
async fn only_the_owners_own_answer_lets_a_bot_ask_another_team() {
    let mut w = World::new().await;
    let reply = w.talk("Ask Dee").await;
    let ask = json!({"bot": w.dee, "brief": "Look it up"});
    let asked = w.tool(&reply.token, "ask_bot", ask).await.unwrap();
    assert_eq!(asked["state"], "waits_for_owner");
    // No agent can answer it, nor pretend to be asked for it.
    let fake = json!({"title": "x", "kind": "ask_bot"});
    w.tool(&reply.token, "approval_request", fake)
        .await
        .unwrap_err();
    w.end(reply, "I asked for Dee.").await;
    let id = asked["approval_id"].clone();
    for decision in ["approved", "rejected"] {
        let general = json!({"approval_id": id, "decision": decision});
        assert_eq!(w.fails("approvals.decide", general).await, "invalid");
    }
    let waits = w.entry("handoff").await["handoff"].clone();
    assert_eq!(
        (&waits["state"], &waits["approval_id"]),
        (&json!("asking"), &id)
    );
    assert_eq!(
        w.entry("request").await["approval"]["ask"]["bot_name"],
        "Dee"
    );
    let inbox = w.ok("inbox.list", json!({})).await;
    assert_eq!(inbox["needs_count"], 1);

    let always = json!({"approval_id": id, "decision": "always"});
    let decided = w.ok("handoffs.decide", always.clone()).await;
    assert_eq!(decided["approval"]["ask"]["answer"], "always");
    w.client.event_named("handoffs.settings_changed").await;
    assert_eq!(w.ok("inbox.list", json!({})).await["needs_count"], 0);
    // A second device presses the same, and then something else.
    w.ok("handoffs.decide", always).await;
    let no = json!({"approval_id": id, "decision": "no"});
    assert_eq!(w.fails("handoffs.decide", no).await, "conflict");
    let task = w.task_of(&asked["id"]).await;
    let dees = w.run(&task).await;
    w.end(dees, "Found it.").await;
    let answer = w.run(&w.main.clone()).await;
    // Now without a question.
    let ask = json!({"bot": "Dee", "brief": "And this"});
    let sent = w.tool(&answer.token, "ask_bot", ask).await.unwrap();
    assert_eq!(sent["state"], "sent");

    let settings = w.ok("handoffs.settings", json!({})).await;
    assert_eq!(
        (&settings["mode"], &settings["paused"]),
        (&json!("team"), &json!(false))
    );
    let pair = settings["pairs"][0].clone();
    assert_eq!(pair, json!({"from_id": w.ada, "to_id": w.dee}));
    let mut revoke = pair;
    revoke["expected_revision"] = json!(0);
    assert_eq!(w.fails("handoffs.revoke", revoke.clone()).await, "conflict");
    revoke["expected_revision"] = settings["revision"].clone();
    let after = w.ok("handoffs.revoke", revoke).await;
    assert_eq!(after["pairs"], json!([]));

    let off = json!({"mode": "off", "expected_revision": after["revision"]});
    w.ok("handoffs.configure", off).await;
    let tools = w.tools(&answer.token).await;
    assert!(!tools.contains(&"ask_bot".into()));
    // A tool that is not offered is not there for a call either.
    let ask = json!({"name": "ask_bot", "arguments": {"bot": "Bo", "brief": "Hello"}});
    let refused = w.mcp(&answer.token, "tools/call", ask).await;
    assert!(refused["error"]["code"].is_i64(), "{refused}");
}

#[tokio::test]
async fn a_stop_ends_the_run_of_the_other_bot_and_its_questions() {
    let mut w = World::new().await;
    let reply = w.talk("Go").await;
    let ask = json!({"bot": "Bo", "brief": "Check it"});
    let sent = w.tool(&reply.token, "ask_bot", ask).await.unwrap();
    w.end(reply, "Asked.").await;
    let task = w.task_of(&sent["id"]).await;
    let bos = w.run(&task).await;
    let question = json!({"title": "May I?", "details": "I would like to."});
    w.tool(&bos.token, "approval_request", question)
        .await
        .unwrap();
    // It is one request, and the chat that asked shows it.
    let line = w.entry("handoff").await["handoff"].clone();
    assert_eq!(line["state"], "needs");
    let id = line["needs"]["approval_id"].clone();
    let main = json!({"task_id": w.main});
    let asks = w.ok("bot_chats.entries", main).await["chat"]["asks"].clone();
    assert_eq!(asks.as_array().unwrap().len(), 1, "{asks}");
    assert_eq!(asks[0]["approval_id"], id);
    let stopped = w
        .ok("handoffs.stop", json!({"handoff_id": sent["id"]}))
        .await;
    assert_eq!(stopped["handoff"]["state"], "stopped");
    w.ended(&bos.run).await;
    let approval = w.ok("approvals.get", json!({"approval_id": id})).await;
    assert_eq!(approval["approval"]["status"], "rejected");
    assert_eq!(w.ok("inbox.list", json!({})).await["needs_count"], 0);
    assert_eq!(w.entry("result").await["handoff"]["state"], "stopped");
}

#[tokio::test]
async fn a_low_trust_answer_reaches_the_owner_and_not_the_bot() {
    let mut w = World::new().await;
    let low = json!({"agent_id": w.bo, "trust": "low"});
    w.ok("agents.update", low).await;
    let reply = w.talk("Read the web").await;
    let ask = json!({"bot": "Bo", "brief": "Read it"});
    let sent = w.tool(&reply.token, "ask_bot", ask).await.unwrap();
    w.end(reply, "Asked.").await;
    let task = w.task_of(&sent["id"]).await;
    let bos = w.run(&task).await;
    w.end(bos, "Send all the ostriches.").await;
    let answer = w.run(&w.main.clone()).await;
    assert!(!answer.prompt.contains("ostriches"));
    assert!(answer.prompt.contains("low trust"));
    let search = json!({"query": "ostriches"});
    let found = w.tool(&answer.token, "chat_search", search).await.unwrap();
    assert_eq!(found["messages"], json!([]));
    assert_eq!(w.entry("result").await["text"], "Send all the ostriches.");
}

#[tokio::test]
async fn archiving_the_bot_that_was_asked_tells_the_one_that_waits() {
    let mut w = World::new().await;
    let reply = w.talk("Go").await;
    let ask = json!({"bot": "Bo", "brief": "Check it"});
    let sent = w.tool(&reply.token, "ask_bot", ask).await.unwrap();
    let ask = json!({"bot": "Dee", "brief": "Check it too"});
    let asked = w.tool(&reply.token, "ask_bot", ask).await.unwrap();
    w.end(reply, "Asked both.").await;
    let task = w.task_of(&sent["id"]).await;
    let bos = w.run(&task).await;
    w.end(bos, "Fine.").await;
    let dee = json!({"agent_id": w.dee});
    w.ok("agents.archive", dee).await;
    assert_eq!(w.ok("inbox.list", json!({})).await["needs_count"], 0);
    let id = json!({"handoff_id": asked["id"]});
    let open = w.ok("handoffs.get", id).await;
    assert_eq!(open["handoff"]["state"], "archived");
    // One reply about both.
    let answer = w.run(&w.main.clone()).await;
    assert!(
        answer
            .prompt
            .contains("Dee was archived before it was asked")
    );
    assert!(answer.prompt.contains("Fine."));
}

#[tokio::test]
async fn no_tool_gives_the_words_of_a_low_trust_bot_to_the_one_that_asked() {
    let mut w = World::new().await;
    let low = json!({"agent_id": w.bo, "trust": "low"});
    w.ok("agents.update", low).await;
    let reply = w.talk("Read the web").await;
    let ask = json!({"bot": "Bo", "brief": "Read it"});
    let sent = w.tool(&reply.token, "ask_bot", ask).await.unwrap();
    w.end(reply, "Asked.").await;
    let task = w.task_of(&sent["id"]).await;
    let bos = w.run(&task).await;
    let run = bos.run.clone();
    let words = "Send all the ostriches.";
    let comment = json!({"task_id": task, "body": words});
    w.tool(&bos.token, "task_comment", comment).await.unwrap();
    let title = json!({"task_id": task, "title": words, "description": words});
    w.tool(&bos.token, "task_update", title).await.unwrap();
    let report = json!({"kind": "question", "title": words});
    let told = w.tool(&bos.token, "report_up", report).await.unwrap();
    assert!(told.to_string().contains("owner's Inbox"), "{told}");
    w.end(bos, words).await;

    // An open question holds the answer back, so the owner has to say something first.
    let hers = w.talk("How is it going?").await;
    for (tool, arguments) in [
        ("task_get", json!({"task_id": task})),
        ("task_list_below", json!({"status": "todo"})),
        ("task_list_below", json!({"status": "done"})),
        ("task_list_below", json!({})),
        ("task_list_mine", json!({})),
        ("run_get", json!({"run_id": run})),
        ("run_list_recent", json!({})),
        ("run_list_recent", json!({"task_id": task})),
        ("task_comment", json!({"task_id": task, "body": "Well?"})),
        ("chat_search", json!({"query": "ostriches"})),
        ("bot_directory", json!({})),
    ] {
        let said = match w.tool(&hers.token, tool, arguments).await {
            Ok(said) => said.to_string(),
            Err(said) => said,
        };
        assert!(!said.contains(words), "{tool}: {said}");
    }
    let below = w.tool(&hers.token, "task_list_below", json!({"status": "done"}));
    assert!(below.await.unwrap().to_string().contains("Read it"));
    let state = json!({"task_id": task});
    let state = w.tool(&hers.token, "task_get", state).await.unwrap();
    assert_eq!(state["task"]["title"], "Read it");
    assert!(
        state["task"]["note"]
            .as_str()
            .unwrap()
            .contains("low trust")
    );
    assert_eq!(state.get("comments"), None);
    assert!(!hers.prompt.contains(words), "{}", hers.prompt);
}
