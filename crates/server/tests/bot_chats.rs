//! Chats with bots over the protocol (`plan/51` §4, API level 73): every method, what a message
//! starts and what it never starts, two devices, and switching chats on.

mod common;

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use base64::Engine as _;
use common::{Client, PATIENCE, TestServer};
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot};
use zerohead_core::{AdapterKind, CHAT_ANSWER_BYTES, CompanyId, RunId, TaskId};
use zerohead_runner::{
    AgentAdapter, CancelHandle, RunEvent, RunHandle, RunOutcome, RunSpec, RunnerError,
};
use zerohead_store::CompanyDb;

/// Runs that go on until the test ends them.
struct Stage(mpsc::UnboundedSender<Held>);

struct Held {
    run: RunId,
    task: String,
    prompt: String,
    end: oneshot::Sender<Result<String, String>>,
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
            prompt: spec.prompt,
            end,
        });
        let (events, received) = mpsc::channel(4);
        let cancel = CancelHandle::new();
        let cancelled = cancel.clone();
        tokio::spawn(async move {
            let (outcome, result, error) = tokio::select! {
                Ok(end) = ended => match end {
                    Ok(text) => (RunOutcome::Succeeded, Some(text), None),
                    Err(error) => (RunOutcome::Failed, None, Some(error)),
                },
                () = cancelled.cancelled() => (RunOutcome::Cancelled, None, None),
            };
            let _ = events
                .send(RunEvent::Finished {
                    outcome,
                    exit_code: None,
                    error,
                    result_text: result,
                })
                .await;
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
    ada: String,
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
        let company = client.ok("companies.create", json!({"name": "Acme"})).await["company"]["id"]
            .as_str()
            .unwrap()
            .to_owned();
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
            ada: String::new(),
            main: String::new(),
            keys: 0,
        };
        w.ada = w.agent("Ada", json!({})).await;
        let opened = w
            .ok("bot_chats.open", json!({"agent_id": w.ada.clone()}))
            .await;
        w.main = opened["chat"]["task_id"].as_str().unwrap().to_owned();
        w
    }

    async fn agent(&mut self, name: &str, extra: Value) -> String {
        let mut params = json!({"name": name, "title": "Helper", "adapter": "claude_code"});
        params
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        self.ok("agents.create", params).await["agent"]["id"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    fn with_company(&self, mut params: Value) -> Value {
        params["company_id"] = json!(self.company);
        params
    }

    async fn ok(&mut self, method: &str, params: Value) -> Value {
        let params = self.with_company(params);
        self.client.ok(method, params).await
    }

    async fn fails(&mut self, method: &str, params: Value) -> String {
        let params = self.with_company(params);
        self.client.fails(method, params).await
    }

    fn sending(&mut self, chat: &str, body: &str) -> Value {
        self.keys += 1;
        let generation = self.db.bot_chat(&TaskId::from(chat)).unwrap().generation;
        json!({"task_id": chat, "generation": generation, "key": format!("key-{}", self.keys),
               "body": body})
    }

    async fn say(&mut self, chat: &str, body: &str) -> Value {
        let params = self.sending(chat, body);
        self.ok("bot_chats.send", params).await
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

    async fn ended(&self, run: &RunId) {
        tokio::time::timeout(PATIENCE, async {
            while self.db.get_run(run).unwrap().finished_at.is_none() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the run did not end");
    }

    async fn answer(&self, held: Held, end: Result<&str, &str>) {
        held.end
            .send(end.map(str::to_owned).map_err(str::to_owned))
            .unwrap();
        self.ended(&held.run).await;
    }

    /// A message and its answer.
    async fn turn(&mut self, chat: &str, body: &str, answer: &str) {
        self.say(chat, body).await;
        let held = self.run(chat).await;
        self.answer(held, Ok(answer)).await;
    }

    async fn thread(&mut self, from: Value) -> String {
        self.keys += 1;
        let params = json!({"agent_id": self.ada, "key": format!("thread-{}", self.keys),
                            "from": from});
        self.ok("bot_chats.create_thread", params).await["chat"]["task_id"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    async fn page(&mut self, chat: &str) -> Value {
        self.ok("bot_chats.entries", json!({"task_id": chat})).await
    }

    async fn bot(&mut self, agent: &str) -> Value {
        let listed = self
            .ok("bot_chats.list", json!({"agent_ids": [agent]}))
            .await;
        listed["bots"][0].clone()
    }

    fn runs(&self) -> usize {
        self.db
            .list_runs(&zerohead_store::RunFilter::default(), 1_000)
            .unwrap()
            .len()
    }

    /// Long enough for the scheduler to start whatever it would.
    async fn settle(&self) {
        tokio::time::sleep(Duration::from_millis(300)).await;
    }

    async fn upload(&mut self, name: &str) -> String {
        let png = base64::engine::general_purpose::STANDARD
            .decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==")
            .unwrap();
        let started = self
            .ok(
                "attachments.upload_start",
                json!({"kind": "image", "file_name": name, "total_bytes": png.len()}),
            )
            .await;
        let id = started["upload_id"].as_str().unwrap().to_owned();
        let data = base64::engine::general_purpose::STANDARD.encode(&png);
        self.client
            .ok(
                "attachments.upload_chunk",
                json!({"upload_id": id, "offset": 0, "data_base64": data}),
            )
            .await;
        id
    }

    fn files(&self) -> usize {
        fn count(dir: &std::path::Path) -> usize {
            let Ok(found) = std::fs::read_dir(dir) else {
                return 0;
            };
            found
                .flatten()
                .map(|entry| {
                    let hidden = entry.file_name().to_string_lossy().starts_with('.');
                    if entry.path().is_dir() {
                        if hidden { 0 } else { count(&entry.path()) }
                    } else {
                        1
                    }
                })
                .sum()
        }
        count(
            &self
                .server
                .server
                .store()
                .company_attachments_dir(&CompanyId::from(self.company.as_str())),
        )
    }
}

fn kinds(page: &Value) -> Vec<&str> {
    page["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["kind"].as_str().unwrap())
        .collect()
}

#[tokio::test]
async fn a_message_is_answered_once_and_the_list_and_the_page_say_so() {
    let mut w = World::new().await;
    let ada = w.ada.clone();
    let main = w.main.clone();
    let bo = w.agent("Bo", json!({})).await;
    let listed = w.ok("bot_chats.list", json!({})).await;
    assert_eq!(listed["ready"], true);
    let bots = listed["bots"].as_array().unwrap();
    assert_eq!(bots.len(), 2);
    let quiet = bots.iter().find(|bot| bot["agent_id"] == bo).unwrap();
    assert!(quiet["task_id"].is_null(), "listing makes no chat");
    assert_eq!(quiet["state"], "idle");

    let params = w.sending(&main, "Hello");
    let sent = w.ok("bot_chats.send", params.clone()).await;
    assert_eq!(
        (&sent["duplicate"], &sent["entry"]["seq"]),
        (&json!(false), &json!(1))
    );
    let held = w.run(&main).await;
    assert!(held.prompt.contains("Hello"), "{}", held.prompt);
    // The same key again: the same place, and no second run.
    let again = w.ok("bot_chats.send", params.clone()).await;
    assert_eq!(
        (&again["duplicate"], &again["entry"]["seq"]),
        (&json!(true), &json!(1))
    );
    let mut other = params;
    other["body"] = json!("Something else");
    assert_eq!(w.fails("bot_chats.send", other).await, "conflict");

    let bot = w.bot(&ada).await;
    assert_eq!(bot["state"], "working");
    assert_eq!(bot["doing"]["is"], "run");
    assert_eq!(bot["doing"]["run_id"], held.run.as_str());
    let page = w.page(&main).await;
    assert_eq!(page["chat"]["state"], "working");
    assert_eq!(page["chat"]["reply"]["id"], held.run.as_str());
    assert!(page["entries"][0]["waiting"].is_null());
    w.answer(held, Ok("Hi there")).await;

    let page = w.page(&main).await;
    assert_eq!(kinds(&page), ["owner", "reply"]);
    assert_eq!(page["entries"][1]["text"], "Hi there");
    assert_eq!(page["entries"][1]["run"]["status"], "succeeded");
    assert_eq!(page["entries"][1]["run"]["unpriced"], true);
    assert!(page["entries"][1]["run"]["cost_e7"].is_null());
    assert_eq!(
        (&page["chat"]["state"], &page["chat"]["unread"]),
        (&json!("done"), &json!(1))
    );
    let bot = w.bot(&ada).await;
    assert_eq!(bot["preview"], json!({"kind": "reply", "text": "Hi there"}));
    let read = w
        .ok("bot_chats.read", json!({"task_id": main, "through_seq": 2}))
        .await;
    assert_eq!(read, json!({"last_read_seq": 2, "unread": 0}));
    let read = w
        .ok("bot_chats.read", json!({"task_id": main, "through_seq": 1}))
        .await;
    assert_eq!(read["last_read_seq"], 2, "it never goes back");
    w.settle().await;
    assert_eq!(w.runs(), 1);
    w.server.stop().await;
}

#[tokio::test]
async fn events_name_the_chat_and_hold_no_words() {
    let mut w = World::new().await;
    let main = w.main.clone();
    let mut second = w.server.client().await;
    second
        .ok("events.subscribe", json!({"company_id": w.company}))
        .await;
    w.say(&main, "zqsecret").await;
    let mut last = 0;
    for _ in 0..2 {
        let event = second.event_named("bot_chat.changed").await;
        let data = &event["data"];
        assert_eq!(data["agent_id"], w.ada);
        assert_eq!(data["task_id"], main);
        assert!(!event.to_string().contains("zqsecret"));
        let revision = data["revision"].as_i64().unwrap();
        assert!(revision > last);
        last = revision;
    }
    let listed = w.ok("bot_chats.list", json!({})).await;
    assert!(listed["revision"].as_i64().unwrap() >= last);
    let held = w.run(&main).await;
    w.answer(held, Ok("Done")).await;
    loop {
        let event = second.event_named("bot_chat.changed").await;
        if event["data"]["last_seq"] == 2 {
            break;
        }
    }
    // The other device reads, and this one hears it.
    second
        .ok(
            "bot_chats.read",
            json!({"company_id": w.company, "task_id": main, "through_seq": 2}),
        )
        .await;
    loop {
        let event = w.client.event_named("bot_chat.changed").await;
        if event["data"]["last_read_seq"] == 2 {
            break;
        }
    }
    w.server.stop().await;
}

#[tokio::test]
async fn files_come_with_a_message_and_go_when_it_is_taken_back() {
    let mut w = World::new().await;
    let main = w.main.clone();
    w.say(&main, "First").await;
    let held = w.run(&main).await;
    let upload = w.upload("shot.png").await;
    let mut params = w.sending(&main, "");
    params["staged_upload_ids"] = json!([upload]);
    let sent = w.ok("bot_chats.send", params.clone()).await;
    let seq = sent["entry"]["seq"].clone();
    assert_eq!(sent["entry"]["attachments"][0]["title"], "shot.png");
    assert!(sent["entry"]["attachments"][0]["local_path"].is_string());
    assert_eq!(sent["entry"]["waiting"], true);
    assert_eq!(sent["chat"]["wait"]["why"], "lane_busy");
    assert_eq!(w.files(), 1);
    // The files are placed once, also when the answer got lost on the way.
    assert_eq!(w.ok("bot_chats.send", params).await["duplicate"], true);
    assert_eq!(w.files(), 1);
    // A command with files does nothing.
    let upload = w.upload("other.png").await;
    let mut command = w.sending(&main, "/new");
    command["staged_upload_ids"] = json!([upload]);
    assert_eq!(w.fails("bot_chats.send", command).await, "invalid");
    assert_eq!(w.page(&main).await["chat"]["generation"], 1);

    let taken = w
        .ok("bot_chats.take_back", json!({"task_id": main, "seq": seq}))
        .await;
    assert_eq!(taken["body"], "");
    assert_eq!(w.files(), 0);
    assert_eq!(
        w.fails("bot_chats.take_back", json!({"task_id": main, "seq": 1}))
            .await,
        "conflict",
        "the bot has the first one"
    );
    w.answer(held, Ok("Yes")).await;
    w.settle().await;
    assert_eq!(w.runs(), 1);
    assert_eq!(
        kinds(&w.page(&main).await),
        ["owner", "taken_back", "reply"]
    );
    w.server.stop().await;
}

#[tokio::test]
async fn long_messages_are_whole_and_every_answer_fits_a_frame() {
    let mut w = World::new().await;
    let main = w.main.clone();
    // Control characters are the longest thing to send: six bytes for one.
    let long = "\u{1}".repeat(64_000);
    let mut last = Value::Null;
    for _ in 0..4 {
        last = w.say(&main, &long).await["entry"].clone();
    }
    let too_long = w.sending(&main, &"x".repeat(64_001));
    assert_eq!(w.fails("bot_chats.send", too_long).await, "invalid");
    assert_eq!(last["more"], true);

    let mut text = String::new();
    let mut offset = 0;
    loop {
        let part = w
            .ok(
                "bot_chats.content",
                json!({"task_id": main, "seq": last["seq"], "offset": offset}),
            )
            .await;
        assert!(part.to_string().len() < CHAT_ANSWER_BYTES);
        text.push_str(part["text"].as_str().unwrap());
        match part["next_offset"].as_u64() {
            Some(next) => offset = next,
            None => break,
        }
    }
    assert!(text == long);
    assert_eq!(
        w.fails(
            "bot_chats.content",
            json!({"task_id": main, "seq": last["seq"], "offset": 1_000_000}),
        )
        .await,
        "invalid"
    );

    let company = CompanyId::from(w.company.as_str());
    let engine = w.server.server.engine().clone();
    for at in 0..40 {
        // Written past the bot, which has enough to do.
        engine
            .add_comment(
                &company,
                &zerohead_core::Actor::System,
                &TaskId::from(main.as_str()),
                &format!("{at}{}", "\u{1}".repeat(16_000)),
            )
            .unwrap();
    }
    for place in [
        json!({}),
        json!({"before_seq": 30}),
        json!({"after_seq": 5}),
        json!({"around_seq": 20}),
    ] {
        let mut params = place.clone();
        params["task_id"] = json!(main);
        params["limit"] = json!(200);
        let page = w.ok("bot_chats.entries", params).await;
        assert!(page.to_string().len() < CHAT_ANSWER_BYTES, "{place}");
        let seqs: Vec<i64> = page["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry["seq"].as_i64().unwrap())
            .collect();
        assert!(seqs.len() > 1 && seqs.windows(2).all(|two| two[1] == two[0] + 1));
        match place {
            _ if place["before_seq"].is_number() => assert_eq!(seqs.last(), Some(&29)),
            _ if place["after_seq"].is_number() => assert_eq!(seqs[0], 6),
            _ if place["around_seq"].is_number() => assert!(seqs.contains(&20)),
            _ => assert_eq!(seqs.last(), Some(&44)),
        }
        assert_eq!(page["has_before"], seqs[0] > 1);
        assert_eq!(page["has_after"], *seqs.last().unwrap() < 44);
    }
    assert_eq!(
        w.fails(
            "bot_chats.entries",
            json!({"task_id": main, "before_seq": 3, "after_seq": 1}),
        )
        .await,
        "invalid"
    );
    w.server.stop().await;
}

#[tokio::test]
async fn threads_run_side_by_side_and_only_three_at_once() {
    let mut w = World::new().await;
    let ada = w.ada.clone();
    let mut threads = Vec::new();
    for name in ["One", "Two", "Three", "Four"] {
        let thread = w.thread(json!({"at": "nothing"})).await;
        w.say(&thread, name).await;
        threads.push(thread);
    }
    w.say(&w.main.clone(), "And you?").await;
    let mut held = Vec::new();
    for thread in threads[..3].iter().chain([&w.main.clone()]) {
        held.push(w.run(thread).await);
    }
    w.settle().await;
    assert_eq!(w.runs(), 4);
    let bot = w.bot(&ada).await;
    let states: Vec<_> = threads
        .iter()
        .map(|id| {
            let rows = bot["threads"].as_array().unwrap();
            let row = rows.iter().find(|row| row["task_id"] == *id).unwrap();
            row["state"].as_str().unwrap().to_owned()
        })
        .collect();
    assert_eq!(states, ["working", "working", "working", "waiting"]);
    let waits = w.page(&threads[3]).await["chat"]["wait"].clone();
    assert_eq!(waits["why"], "threads_busy");
    assert_eq!(waits["threads"].as_array().unwrap().len(), 3);
    for run in held {
        w.answer(run, Ok("Done")).await;
    }
    let last = w.run(&threads[3]).await;
    w.answer(last, Ok("Done")).await;
    assert_eq!(w.runs(), 5);

    // Running runs are in the list however many came after them.
    let slow = w.thread(json!({"at": "nothing"})).await;
    w.say(&slow, "Take your time").await;
    let slow = w.run(&slow).await;
    let main = w.main.clone();
    w.turn(&main, "Quick", "Yes").await;
    w.turn(&main, "Quick", "Yes").await;
    let listed = w.ok("runs.list", json!({"limit": 1})).await["runs"].clone();
    let ids: Vec<_> = listed
        .as_array()
        .unwrap()
        .iter()
        .map(|run| run["id"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(ids.len(), 2);
    assert!(ids.contains(&slow.run.to_string()));
    w.server.stop().await;
}

#[tokio::test]
async fn stop_ends_everything_and_the_last_reply_can_be_asked_for_again() {
    let mut w = World::new().await;
    let main = w.main.clone();
    // Nothing goes: nothing happens.
    let quiet = w.ok("bot_chats.stop", json!({"task_id": main})).await;
    assert_eq!(quiet["stopped"], 0);
    assert_eq!(quiet["chat"]["last_seq"], 0);

    w.say(&main, "Go").await;
    let held = w.run(&main).await;
    w.say(&main, "And this").await;
    let stopped = w.ok("bot_chats.stop", json!({"task_id": main})).await;
    assert_eq!(stopped["stopped"], 1);
    w.ended(&held.run).await;
    w.settle().await;
    assert_eq!(w.runs(), 1, "what waited is gone too");
    let page = w.page(&main).await;
    assert_eq!(kinds(&page), ["owner", "owner", "failure"]);
    assert_eq!(page["entries"][2]["run"]["status"], "cancelled");
    assert_eq!(page["chat"]["state"], "stopped");
    assert_eq!(page["chat"]["retry_seq"], 3);

    let press = json!({"task_id": main, "seq": 3, "key": "press"});
    w.ok("bot_chats.retry", press.clone()).await;
    let held = w.run(&main).await;
    assert!(held.prompt.contains("Go") && !held.prompt.contains("There is no new message"));
    w.ok("bot_chats.retry", press).await;
    w.answer(held, Err("It broke")).await;
    w.settle().await;
    assert_eq!(w.runs(), 2, "nothing is tried again by itself");
    let page = w.page(&main).await;
    assert_eq!(page["chat"]["state"], "failed");
    assert_eq!(page["entries"][3]["run"]["error"], "It broke");
    assert_eq!(page["chat"]["retry_seq"], 4);
    assert_eq!(
        w.fails(
            "bot_chats.retry",
            json!({"task_id": main, "seq": 3, "key": "late"}),
        )
        .await,
        "conflict"
    );
    // Reading it here is what makes this failed run seen.
    let unseen = json!({"unseen_failed": true});
    let failed = w.ok("runs.list", unseen.clone()).await["runs"].clone();
    assert_eq!(failed.as_array().unwrap().len(), 1);
    w.ok("bot_chats.read", json!({"task_id": main, "through_seq": 4}))
        .await;
    assert_eq!(w.ok("runs.list", unseen).await["runs"], json!([]));

    // `/stop` is the same press.
    w.say(&main, "Once more").await;
    let held = w.run(&main).await;
    let told = w.say(&main, "/stop").await;
    assert_eq!(told["entry"]["kind"], "notice");
    assert_eq!(told["entry"]["text"], "Stopped.");
    w.ended(&held.run).await;
    w.server.stop().await;
}

#[tokio::test]
async fn starting_fresh_and_commands_leave_a_line_and_run_nothing() {
    let mut w = World::new().await;
    let main = w.main.clone();
    w.turn(&main, "My cat is called Miso", "Noted").await;
    let old = w.sending(&main, "Too late");
    let fresh = json!({"task_id": main, "generation": 1, "key": "fresh"});
    let started = w.ok("bot_chats.start_fresh", fresh.clone()).await;
    assert_eq!(started["seq"], 3);
    assert_eq!(started["chat"]["generation"], 2);
    assert_eq!(w.ok("bot_chats.start_fresh", fresh).await["seq"], 3);
    assert_eq!(w.fails("bot_chats.send", old).await, "conflict");

    let told = w.say(&main, "/new").await;
    assert_eq!(told["entry"]["kind"], "reset");
    assert_eq!(told["chat"]["generation"], 3);
    let told = w.say(&main, "/compact").await;
    assert_eq!(told["entry"]["text"], "There is nothing new to summarise.");
    let told = w.say(&main, "/cost").await;
    assert_eq!(told["entry"]["kind"], "notice");
    assert_eq!(told["chat"]["unread"], 0, "he asked for it");
    w.settle().await;
    assert_eq!(w.runs(), 1);

    w.say(&main, "What is my cat called?").await;
    let held = w.run(&main).await;
    assert!(!held.prompt.contains("Miso"), "{}", held.prompt);
    w.answer(held, Ok("I do not know")).await;
    w.say(&main, "/compact").await;
    let summary = w.run(&main).await;
    assert!(summary.prompt.contains("Write a summary"));
    w.answer(summary, Ok("They asked about a cat.")).await;
    let page = w.page(&main).await;
    let entries = page["entries"].as_array().unwrap();
    let last = entries.last().unwrap();
    assert_eq!(
        (&last["kind"], &last["text"]),
        (&json!("summary"), &json!("They asked about a cat."))
    );
    assert_eq!(page["chat"]["summary"]["state"], "done");
    assert_eq!(w.runs(), 3);
    w.server.stop().await;
}

#[tokio::test]
async fn a_thread_has_a_start_a_name_and_an_end() {
    let mut w = World::new().await;
    let main = w.main.clone();
    w.turn(&main, "We launch in May", "Good").await;
    let thread = w.thread(json!({"at": "now"})).await;
    w.settle().await;
    assert_eq!(w.runs(), 1, "a new thread starts nothing");
    let chat = w.page(&thread).await["chat"].clone();
    assert_eq!(chat["state"], "not_sent");
    assert_eq!(chat["title"], "New thread");
    assert_eq!(chat["main_task_id"], main);
    assert_eq!(chat["start"]["source"], "summary");
    assert_eq!(chat["start"]["through_seq"], 2);

    w.say(&thread, "Plan the party").await;
    let summary = w.run(&thread).await;
    let chat = w.page(&thread).await["chat"].clone();
    assert_eq!(chat["start"]["summary"]["state"], "running");
    w.answer(summary, Err("No")).await;
    let reply = w.run(&thread).await;
    assert!(
        reply.prompt.contains("We launch in May"),
        "the messages instead"
    );
    let chat = w.page(&thread).await["chat"].clone();
    assert_eq!(chat["title"], "Plan the party");
    let failed = chat["start"]["summary"].clone();
    assert_eq!(failed["state"], "failed");
    w.answer(reply, Ok("Cake for 20")).await;
    let ask = json!({"task_id": thread, "summary_id": failed["id"]});
    let asked = w.ok("bot_chats.ask_summary", ask.clone()).await;
    // The scheduler may have taken it before the answer was read.
    let state = asked["chat"]["start"]["summary"]["state"].as_str().unwrap();
    assert!(["waiting", "running"].contains(&state), "{state}");
    let elsewhere = json!({"task_id": main, "summary_id": failed["id"]});
    assert_eq!(
        w.fails("bot_chats.ask_summary", elsewhere).await,
        "not_found"
    );
    let summary = w.run(&thread).await;
    w.answer(summary, Ok("The launch is in May.")).await;
    let set = |to: Value| json!({"task_id": thread, "start": to});
    let chat = w.page(&thread).await["chat"].clone();
    assert_eq!(chat["start"]["text"], "The launch is in May.");
    let chat = w
        .ok("bot_chats.set_start", set(json!({"to": "without"})))
        .await["chat"]["start"]
        .clone();
    assert_eq!(
        (&chat["source"], &chat["can_return"]),
        (&json!("none"), &json!(true))
    );
    assert!(chat["text"].is_null());
    let chat = w
        .ok("bot_chats.set_start", set(json!({"to": "with"})))
        .await["chat"]["start"]
        .clone();
    assert_eq!(chat["text"], "The launch is in May.");
    let own = set(json!({"to": "text", "text": "Only the party"}));
    let chat = w.ok("bot_chats.set_start", own).await["chat"]["start"].clone();
    assert_eq!(
        (&chat["source"], &chat["text"]),
        (&json!("owner"), &json!("Only the party"))
    );

    let seen = w.page(&thread).await["chat"]["last_seq"].clone();
    let bring = json!({"task_id": thread, "text": "Cake for 20", "key": "b", "to_memory": true,
                       "expected_last_seq": seen});
    let brought = w.ok("bot_chats.bring", bring.clone()).await;
    assert_eq!(brought["in_memory"], true, "{brought}");
    assert_eq!(brought["entry"]["kind"], "brought");
    assert_eq!(brought["entry"]["source"]["title"], "Plan the party");
    assert_eq!(w.ok("bot_chats.bring", bring).await["duplicate"], true);
    let ada = zerohead_core::AgentId::from(w.ada.as_str());
    assert_eq!(
        w.db.bot_notes(&ada).unwrap().matches("Cake for 20").count(),
        1
    );

    w.ok(
        "bot_chats.rename",
        json!({"task_id": thread, "title": "Party"}),
    )
    .await;
    w.say(&thread, "More").await;
    let held = w.run(&thread).await;
    let refused = w.ok("bot_chats.archive", json!({"task_id": thread})).await;
    assert_eq!(refused["archived"], false);
    assert_eq!(
        refused["open"],
        json!({"running": 1, "waiting": 0, "asks": 0})
    );
    assert_eq!(
        w.fails("bot_chats.delete", json!({"task_id": thread}))
            .await,
        "conflict"
    );
    let archived = w
        .ok(
            "bot_chats.archive",
            json!({"task_id": thread, "confirm": true}),
        )
        .await;
    assert_eq!(archived["archived"], true);
    w.ended(&held.run).await;
    assert_eq!(
        w.fails("bot_chats.archive", json!({"task_id": main})).await,
        "invalid"
    );
    let bot = w.bot(&w.ada.clone()).await;
    assert_eq!(
        (&bot["threads"], &bot["archived_threads"]),
        (&json!([]), &json!(1))
    );
    let agent = json!({"agent_id": w.ada});
    let old = w.ok("bot_chats.archived_threads", agent).await;
    assert_eq!(old["threads"][0]["title"], "Party");
    w.ok("bot_chats.restore", json!({"task_id": thread})).await;
    w.settle().await;
    let before = w.runs();
    w.ok("bot_chats.archive", json!({"task_id": thread})).await;

    // Everything of it goes, and nothing beside it.
    let company = w
        .server
        .server
        .store()
        .company_dir(&CompanyId::from(w.company.as_str()));
    let threads = company.join("agents").join(&w.ada).join("threads");
    let log = company.join("runs").join(format!("{}.ndjson", held.run));
    assert!(threads.join(&thread).is_dir() && log.is_file());
    std::fs::create_dir_all(threads.join("another")).unwrap();
    w.ok("bot_chats.delete", json!({"task_id": thread})).await;
    assert!(!threads.join(&thread).exists() && !log.exists());
    assert!(threads.join("another").is_dir());
    assert_eq!(
        w.fails("bot_chats.entries", json!({"task_id": thread}))
            .await,
        "not_found"
    );
    let found = w.ok("bot_chats.search", json!({"query": "cake"})).await;
    let hits = found["hits"].as_array().unwrap();
    assert_eq!(hits.len(), 1, "only what went to the main chat");
    assert_eq!(w.runs(), before);
    w.server.stop().await;
}

#[tokio::test]
async fn search_results_stars_and_settings() {
    let mut w = World::new().await;
    let (ada, main) = (w.ada.clone(), w.main.clone());
    for at in 0..3 {
        w.turn(&main, &format!("Paris {at}"), "Paris it is").await;
    }
    let mut seen = Vec::new();
    let mut params = json!({"query": "paris", "limit": 4});
    loop {
        let found = w.ok("bot_chats.search", params.clone()).await;
        for hit in found["hits"].as_array().unwrap() {
            assert_eq!(hit["bot"], "Ada");
            seen.push(hit["seq"].as_i64().unwrap());
        }
        match found["next"].as_str() {
            Some(next) => params["cursor"] = json!(next),
            None => break,
        }
    }
    assert_eq!(seen, [6, 5, 4, 3, 2, 1]);
    params["cursor"] = json!("nonsense");
    assert_eq!(w.fails("bot_chats.search", params).await, "invalid");

    let star = json!({"task_id": main, "seq": 2, "starred": true});
    w.ok("bot_chats.star", star).await;
    assert_eq!(w.page(&main).await["entries"][1]["starred"], true);
    let results = w.ok("bot_chats.results", json!({"agent_id": ada})).await;
    assert_eq!(results["items"].as_array().unwrap().len(), 1);
    assert_eq!(results["items"][0]["kind"], "star");
    assert_eq!(results["items"][0]["title"], "Paris it is");

    let bo = w.agent("Bo", json!({})).await;
    let lead = |agent: &str| {
        json!({"agent_id": agent, "lead": true, "pinned": true, "muted": true,
                                   "threads_return": "always", "owner_per_hour": 600})
    };
    w.ok("bot_chats.settings", lead(&ada)).await;
    let set = w.ok("bot_chats.settings", lead(&bo)).await["bot"].clone();
    assert_eq!(
        (&set["lead"], &set["owner_per_hour"]),
        (&json!(true), &json!(600))
    );
    let listed = w.ok("bot_chats.list", json!({})).await["bots"].clone();
    assert_eq!(
        (&listed[0]["name"], &listed[1]["lead"]),
        (&json!("Bo"), &json!(false))
    );
    for wrong in [-1, 601] {
        let params = json!({"agent_id": ada, "owner_per_hour": wrong});
        assert_eq!(w.fails("bot_chats.settings", params).await, "invalid");
    }

    // Its look and how it talks: kept, shown in the list, and taken away again.
    let look = json!({"shape": "bunny", "color": "sky"});
    let voice = json!({"tone": "dry", "length": "short", "words": "Call me boss."});
    w.ok(
        "bot_chats.settings",
        json!({"agent_id": ada, "look": look, "voice": voice}),
    )
    .await;
    let bot = w.bot(&ada).await;
    assert_eq!((&bot["look"], &bot["voice"]), (&look, &voice));
    let long = json!({"agent_id": ada, "voice": {"words": "a".repeat(1001)}});
    assert_eq!(w.fails("bot_chats.settings", long).await, "invalid");
    w.ok(
        "bot_chats.settings",
        json!({"agent_id": ada, "voice": {"words": " "}}),
    )
    .await;
    let bot = w.bot(&ada).await;
    assert_eq!((&bot["look"], &bot["voice"]), (&look, &json!(null)));

    // A limit of 0 answers nothing, and says that it does.
    w.ok(
        "bot_chats.settings",
        json!({"agent_id": ada, "owner_per_hour": 0}),
    )
    .await;
    let before = w.runs();
    let sent = w.say(&main, "Anybody?").await;
    assert_eq!(
        sent["chat"]["wait"],
        json!({"why": "owner_limit", "per_hour": 0})
    );
    assert_eq!(sent["chat"]["state"], "waiting");
    assert_eq!(w.bot(&ada).await["state"], "held");
    w.settle().await;
    assert_eq!(w.runs(), before);
    w.ok(
        "bot_chats.settings",
        json!({"agent_id": ada, "owner_per_hour": 60}),
    )
    .await;
    let held = w.run(&main).await;
    w.answer(held, Ok("Yes")).await;
    w.server.stop().await;
}

#[tokio::test]
async fn an_older_app_writes_into_the_same_chats() {
    let mut w = World::new().await;
    let (ada, main) = (w.ada.clone(), w.main.clone());
    let made = w
        .ok(
            "assistants.create_thread",
            json!({"agent_id": ada, "message": "An old question"}),
        )
        .await;
    let thread = made["thread"]["id"].as_str().unwrap().to_owned();
    assert_eq!(made["comment"]["body"], "An old question");
    let held = w.run(&thread).await;
    assert!(!held.prompt.contains("Where this thread starts"));
    w.answer(held, Ok("An answer")).await;
    let listed = w
        .ok("assistants.list_threads", json!({"agent_id": ada}))
        .await["threads"]
        .clone();
    assert_eq!(listed.as_array().unwrap().len(), 2);

    let sent = w
        .ok("tasks.comment", json!({"task_id": main, "body": "Hello"}))
        .await;
    assert_eq!(sent["comment"]["body"], "Hello");
    let held = w.run(&main).await;
    let root = w.db.run_cause(&held.run).unwrap().root_id;
    assert!(w.db.run_root(&root).unwrap().bounded);
    w.answer(held, Ok("Hi")).await;
    let sent = w
        .ok(
            "assistants.send_message",
            json!({"thread_id": thread, "body": "/new"}),
        )
        .await;
    assert_eq!(sent["comment"]["body"], "This chat started fresh.");
    assert_eq!(w.page(&thread).await["chat"]["generation"], 2);
    for (id, answer) in [(&main, "conflict"), (&main, "invalid")] {
        let (method, params) = if answer == "conflict" {
            ("tasks.update", json!({"task_id": id, "status": "done"}))
        } else {
            (
                "assistants.update_thread",
                json!({"thread_id": id, "archived": true}),
            )
        };
        assert_eq!(w.fails(method, params).await, answer);
    }
    w.ok(
        "assistants.update_thread",
        json!({"thread_id": thread, "archived": true}),
    )
    .await;
    w.settle().await;
    assert_eq!(w.runs(), 2);
    w.server.stop().await;
}

#[tokio::test]
async fn an_archived_bot_is_read_only_and_its_work_ends() {
    let mut w = World::new().await;
    let (ada, main) = (w.ada.clone(), w.main.clone());
    w.turn(&main, "Hello", "Hi").await;
    w.ok("agents.archive", json!({"agent_id": ada})).await;
    let bot = w.bot(&ada).await;
    assert_eq!(
        (&bot["state"], &bot["closed"]),
        (&json!("archived"), &json!("archived"))
    );
    assert_eq!(kinds(&w.page(&main).await), ["owner", "reply"]);
    let message = w.sending(&main, "Still there?");
    assert_eq!(w.fails("bot_chats.send", message).await, "conflict");
    w.ok("agents.restore", json!({"agent_id": ada})).await;
    let sent = w.say(&main, "Back?").await;
    assert_eq!(sent["chat"]["wait"]["why"], "paused");
    w.settle().await;
    assert_eq!(w.runs(), 1);
    w.server.stop().await;
}

/// Opens an install with two companies whose chats are off, one of them damaged so that its chats
/// cannot be prepared. The other is ready, and nothing runs in either.
#[tokio::test]
async fn one_company_that_cannot_be_prepared_does_not_hold_up_the_others() {
    let mut made = None;
    let mut started = None;
    let TestServer { server, dir } = TestServer::start_unconnected_with(|config| {
        std::fs::create_dir_all(&config.home).unwrap();
        let store = zerohead_store::Store::open(&config.home).unwrap();
        let good = store.create_company("Good").unwrap().id;
        let bad = store.create_company("Bad").unwrap().id;
        for id in [&good, &bad] {
            let db = store.company(id).unwrap();
            let bot = db.create_agent(new_agent("Bo")).unwrap().id;
            db.create_chat_thread(&bot, "Waiting from before", None)
                .unwrap();
            assert!(!db.bot_chats_on().unwrap());
        }
        let sql =
            rusqlite::Connection::open(store.company_dir(&bad).join("company.sqlite")).unwrap();
        sql.execute_batch(
            "CREATE TRIGGER no_chats BEFORE UPDATE OF bot_chats_on ON company_settings
             BEGIN SELECT RAISE(ABORT, 'broken off'); END;",
        )
        .unwrap();
        made = Some((good, bad));
        let (sender, receiver) = mpsc::unbounded_channel();
        started = Some(receiver);
        let stage = Arc::new(Stage(sender));
        config.engine.adapters = Arc::new(move |_| Ok(stage.clone() as Arc<dyn AgentAdapter>));
        config.engine.require_connected_harness = false;
    })
    .await;
    let (good, bad) = made.unwrap();
    let ready = |id| server.store().company(id).unwrap().bot_chats_on().unwrap();
    assert!(ready(&good) && !ready(&bad));
    // The message from before runs once in each, in its own conversation, and nothing else does.
    let mut started = started.unwrap();
    let first = started.recv().await.unwrap();
    let second = started.recv().await.unwrap();
    assert_ne!(first.task, second.task);
    first.end.send(Ok("One".into())).unwrap();
    second.end.send(Ok("Two".into())).unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    for id in [&good, &bad] {
        let db = server.store().company(id).unwrap();
        let runs = db
            .list_runs(&zerohead_store::RunFilter::default(), 9)
            .unwrap();
        assert_eq!(runs.len(), 1);
        assert!(db.pending_wakeups().unwrap().is_empty());
    }
    server.shutdown().await;

    // Repaired, the next start does it.
    let data = dir.path().join("data");
    let store = Arc::new(zerohead_store::Store::open(&data).unwrap());
    rusqlite::Connection::open(store.company_dir(&bad).join("company.sqlite"))
        .unwrap()
        .execute_batch("DROP TRIGGER no_chats;")
        .unwrap();
    let engine = zerohead_engine::Engine::new(store.clone(), Default::default());
    engine.prepare_bot_chats().unwrap();
    engine.prepare_bot_chats().unwrap();
    let db = store.company(&bad).unwrap();
    assert!(db.bot_chats_on().unwrap());
    assert!(db.pending_wakeups().unwrap().is_empty());
}

fn new_agent(name: &str) -> zerohead_store::NewAgent {
    zerohead_store::NewAgent {
        name: name.into(),
        title: "Helper".into(),
        reports_to: None,
        adapter: AdapterKind::ClaudeCode,
        adapter_config: json!({}),
        trust: zerohead_core::AgentTrust::Trusted,
        heartbeat_interval_s: None,
        instructions: String::new(),
        independent: true,
        paused: false,
        project_ids: Vec::new(),
        default_project_id: None,
        fallback_chain: Vec::new(),
        fallback_mode: None,
        workspace_mode: None,
        full_subagent_control: None,
    }
}

#[tokio::test]
async fn a_model_is_chosen_for_one_chat_and_a_retry_uses_it() {
    let mut w = World::new().await;
    let (ada, main) = (w.ada.clone(), w.main.clone());
    w.ok(
        "agents.update",
        json!({"agent_id": ada, "adapter_config": {"model": "sonnet"}}),
    )
    .await;
    let thread = w.thread(json!({"at": "nothing"})).await;
    let model = w.page(&main).await["chat"]["model"].clone();
    assert_eq!(
        model,
        json!({"model": "sonnet", "model_from": "bot", "effort_from": "bot"})
    );
    let chosen = w
        .ok(
            "bot_chats.set_model",
            json!({"task_id": main, "model": "opus", "effort": "high"}),
        )
        .await["chat"]["model"]
        .clone();
    assert_eq!(
        chosen,
        json!({"model": "opus", "model_from": "chat", "effort": "high", "effort_from": "chat"})
    );
    assert_eq!(
        w.page(&thread).await["chat"]["model"]["model"],
        "sonnet",
        "each conversation has its own"
    );
    for wrong in [
        json!({"task_id": main, "effort": "enormous"}),
        json!({"task_id": main, "model": " "}),
    ] {
        assert_eq!(w.fails("bot_chats.set_model", wrong).await, "invalid");
    }

    let used = |w: &World, held: &Held| {
        let run = w.db.get_run(&held.run).unwrap();
        (
            run.effective_model.unwrap_or_default(),
            run.effective_effort.unwrap_or_default(),
        )
    };
    w.say(&main, "Hello").await;
    let held = w.run(&main).await;
    assert_eq!(used(&w, &held), ("opus".into(), "high".into()));
    w.answer(held, Err("broken")).await;
    let seq = w.page(&main).await["chat"]["retry_seq"].clone();
    w.ok(
        "bot_chats.retry",
        json!({"task_id": main, "seq": seq, "key": "again"}),
    )
    .await;
    let held = w.run(&main).await;
    assert_eq!(used(&w, &held).0, "opus");
    w.answer(held, Ok("Hi")).await;
    w.say(&thread, "Hello").await;
    let held = w.run(&thread).await;
    assert_eq!(used(&w, &held).0, "sonnet");
    w.answer(held, Ok("Hi")).await;
    let task = w
        .ok(
            "tasks.create",
            json!({"title": "Work", "assignee_agent_id": ada}),
        )
        .await["task"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let held = w.run(&task).await;
    assert_eq!(used(&w, &held).0, "sonnet", "its work keeps the bot's own");
    w.answer(held, Ok("Done")).await;

    let back = w.ok("bot_chats.set_model", json!({"task_id": main})).await;
    assert_eq!(back["chat"]["model"]["model"], "sonnet");
    assert_eq!(back["chat"]["model"]["model_from"], "bot");
}
