//! Work a bot starts from a chat, over the protocol (`plan/51` §4.2 and §5, API level 74): the card,
//! what the owner can press, two devices at once, and what his phone is told.

mod common;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use common::{Client, PATIENCE, TestServer, post};
use ct_codecs::{Base64UrlSafeNoPadding, Decoder, Encoder};
use p256::elliptic_curve::sec1::ToSec1Point;
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot};
use zerohead_core::{AdapterKind, CompanyId, RunId, TaskId};
use zerohead_runner::{
    AgentAdapter, CancelHandle, RunEvent, RunHandle, RunOutcome, RunSpec, RunnerError,
};
use zerohead_server::{PushMessage, PushTransport};
use zerohead_store::CompanyDb;

struct Stage(mpsc::UnboundedSender<Held>);

/// What every run writes first.
const SAID: &str = "I think about ostriches.";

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
            let text = SAID.to_owned();
            let _ = events.send(RunEvent::Text { text }).await;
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

#[derive(Default)]
struct Recorder(Mutex<Vec<PushMessage>>);

impl PushTransport for Recorder {
    fn send(&self, message: &PushMessage) -> Result<u16, String> {
        self.0.lock().unwrap().push(message.clone());
        Ok(201)
    }
}

const AUTH: &[u8] = b"0123456789abcdef";

fn phone() -> p256::SecretKey {
    let scalar =
        Base64UrlSafeNoPadding::decode_to_vec("IQ9Ur0ykXoHS9gzfYX0aBjy9lvdrjx_PFUXmie9YRcY", None)
            .unwrap();
    p256::SecretKey::from_slice(&scalar).unwrap()
}

/// What the phone reads (RFC 8291).
fn read(body: &[u8]) -> Value {
    use aes_gcm::aead::Aead;
    use aes_gcm::{Aes128Gcm, KeyInit, Nonce};
    use hkdf::Hkdf;
    use p256::ecdh::diffie_hellman;
    use sha2::Sha256;

    let phone = phone();
    let (salt, sender, sealed) = (&body[0..16], &body[21..86], &body[86..]);
    let public = p256::PublicKey::from_sec1_bytes(sender).unwrap();
    let shared = diffie_hellman(phone.to_nonzero_scalar(), public.as_affine());
    let mut info = b"WebPush: info\0".to_vec();
    info.extend(phone.public_key().to_sec1_point(false).as_bytes());
    info.extend(sender);
    let mut ikm = [0u8; 32];
    Hkdf::<Sha256>::new(Some(AUTH), shared.raw_secret_bytes().as_slice())
        .expand(&info, &mut ikm)
        .unwrap();
    let key = Hkdf::<Sha256>::new(Some(salt), &ikm);
    let (mut cek, mut nonce) = ([0u8; 16], [0u8; 12]);
    key.expand(b"Content-Encoding: aes128gcm\0", &mut cek)
        .unwrap();
    key.expand(b"Content-Encoding: nonce\0", &mut nonce)
        .unwrap();
    let nonce = Nonce::try_from(nonce.as_slice()).unwrap();
    let plain = Aes128Gcm::new_from_slice(&cek)
        .unwrap()
        .decrypt(&nonce, sealed)
        .unwrap();
    serde_json::from_slice(&plain[..plain.len() - 1]).unwrap()
}

struct World {
    server: TestServer,
    client: Client,
    started: mpsc::UnboundedReceiver<Held>,
    waiting: Vec<Held>,
    pushes: Arc<Recorder>,
    company: String,
    db: Arc<CompanyDb>,
    ada: String,
    main: String,
    keys: u32,
}

impl World {
    async fn new() -> Self {
        let mut started = None;
        let pushes = Arc::new(Recorder::default());
        let push = pushes.clone();
        let server = TestServer::start_with(|config| {
            let (sender, receiver) = mpsc::unbounded_channel();
            started = Some(receiver);
            let stage = Arc::new(Stage(sender));
            config.engine.adapters = Arc::new(move |_| Ok(stage.clone() as Arc<dyn AgentAdapter>));
            config.engine.max_runs = 8;
            config.push = Some(push);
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
        let key = phone().public_key().to_sec1_point(false);
        let keys = json!({
            "p256dh": Base64UrlSafeNoPadding::encode_to_string(key.as_bytes()).unwrap(),
            "auth": Base64UrlSafeNoPadding::encode_to_string(AUTH).unwrap(),
        });
        let subscription = json!({"endpoint": "https://push.example.com/a", "keys": keys});
        client
            .ok("push.subscribe", json!({"subscription": subscription}))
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
            pushes,
            company,
            db,
            ada: String::new(),
            main: String::new(),
            keys: 0,
        };
        let ada = json!({"name": "Ada", "title": "Helper", "adapter": "claude_code"});
        w.ada = w.ok("agents.create", ada).await["agent"]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let opened = json!({"agent_id": w.ada});
        w.main = w.ok("bot_chats.open", opened).await["chat"]["task_id"]
            .as_str()
            .unwrap()
            .to_owned();
        w
    }

    async fn ok(&mut self, method: &str, mut params: Value) -> Value {
        params["company_id"] = json!(self.company);
        self.client.ok(method, params).await
    }

    async fn fails(&mut self, method: &str, mut params: Value) -> String {
        params["company_id"] = json!(self.company);
        self.client.fails(method, params).await
    }

    async fn say(&mut self, chat: &str, body: &str) {
        self.keys += 1;
        let generation = self.db.bot_chat(&TaskId::from(chat)).unwrap().generation;
        let key = format!("key-{}", self.keys);
        let params = json!({"task_id": chat, "generation": generation, "key": key, "body": body});
        self.ok("bot_chats.send", params).await;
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

    async fn end(&self, held: Held, outcome: RunOutcome, text: &str) {
        let _ = held.end.send((outcome, text.to_owned()));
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

    async fn tool(&self, token: &str, name: &str, arguments: Value) -> Result<Value, String> {
        let params = json!({"name": name, "arguments": arguments});
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": params});
        let answer = post(&self.server.url("/mcp"), Some(token), body).await.1;
        let text = answer["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or_else(|| panic!("{answer}"));
        if answer["result"]["isError"] == true {
            Err(text.to_owned())
        } else {
            Ok(serde_json::from_str(text).unwrap_or_else(|_| json!(text)))
        }
    }

    /// The owner asks, and the reply starts these threads. Returns their tasks and threads.
    async fn threads(&mut self, titles: &[&str]) -> Vec<(String, String)> {
        let main = self.main.clone();
        self.say(&main, "Look into these").await;
        let held = self.run(&main).await;
        for title in titles {
            let ask = json!({"title": title, "brief": format!("Find out about {title}.")});
            self.tool(&held.token, "start_thread", ask).await.unwrap();
        }
        self.end(held, RunOutcome::Succeeded, "On it").await;
        let card = self.card().await;
        let rows = card.as_array().unwrap();
        rows.iter()
            .map(|row| (text(&row["task"]["id"]), text(&row["thread"]["task_id"])))
            .collect()
    }

    async fn entries(&mut self, chat: &str) -> Vec<Value> {
        let page = self.ok("bot_chats.entries", json!({"task_id": chat})).await;
        page["entries"].as_array().unwrap().clone()
    }

    /// The rows of the last card in the main chat.
    async fn card(&mut self) -> Value {
        let main = self.main.clone();
        let entries = self.entries(&main).await;
        let card = entries.into_iter().rfind(|entry| entry["kind"] == "work");
        card.expect("a card")["work"].clone()
    }

    fn told(&self) -> Vec<(String, String, String)> {
        let sent = self.pushes.0.lock().unwrap();
        sent.iter()
            .map(|message| {
                let notice = read(&message.body)["notification"].clone();
                (
                    text(&notice["title"]),
                    text(&notice["body"]),
                    text(&notice["navigate"]),
                )
            })
            .collect()
    }

    async fn told_of(&self, title: &str) -> (String, String, String) {
        let deadline = Instant::now() + PATIENCE;
        loop {
            if let Some(found) = self.told().into_iter().find(|(t, ..)| t == title) {
                return found;
            }
            assert!(
                Instant::now() < deadline,
                "no push {title:?}: {:?}",
                self.told()
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    fn sql(&self, sql: &str) {
        let path = self.server.dir.path().join("data/companies");
        let path = path.join(&self.company).join("company.sqlite");
        let conn = rusqlite::Connection::open(path).unwrap();
        conn.busy_timeout(Duration::from_secs(10)).unwrap();
        conn.execute_batch(sql).unwrap();
    }
}

fn text(value: &Value) -> String {
    value
        .as_str()
        .unwrap_or_else(|| panic!("no text: {value}"))
        .to_owned()
}

const GOOD: RunOutcome = RunOutcome::Succeeded;
const BAD: RunOutcome = RunOutcome::Failed;

#[tokio::test]
async fn a_card_says_what_each_thread_does_and_the_owner_brings_a_result_over() {
    let mut w = World::new().await;
    let made = w.threads(&["Party", "Print"]).await;
    let (task, thread) = made[0].clone();
    let going = w.run(&task).await;
    let rows = w.card().await;
    assert_eq!(rows[0]["thread"]["title"], "Party");
    assert_eq!(rows[0]["state"], "working");
    assert_eq!(rows[0]["step"], "thinking");
    assert_eq!(rows[0]["held"], false);
    let chat = w.ok("bot_chats.entries", json!({"task_id": thread})).await["chat"].clone();
    assert_eq!(chat["start"]["source"], "brief");
    assert_eq!(chat["start"]["text"], "Find out about Party.");
    assert_eq!(chat["work"]["task"]["id"], json!(task));
    assert_eq!(chat["by_bot"], true);

    w.end(going, GOOD, "The room is booked.").await;
    let rows = w.card().await;
    assert_eq!(rows[0]["state"], "done");
    assert_eq!(
        (&rows[0]["held"], &rows[0]["answer"]),
        (&json!(true), &json!("ready"))
    );
    let inside = w.entries(&thread).await;
    let result = inside.last().unwrap();
    assert_eq!(
        (&result["kind"], &result["text"]),
        (&json!("result"), &json!("The room is booked."))
    );
    assert_eq!(result["task"]["id"], json!(task));

    // Two devices press at the same moment, each with its own key.
    let id = rows[0]["id"].clone();
    let bring = |key: &str| {
        json!({"company_id": w.company, "task_id": thread, "text": "Booked.", "key": key,
               "result_id": id})
    };
    let (first, second) = (bring("one"), bring("two"));
    let mut other = w.server.client().await;
    let (a, b) = tokio::join!(
        w.client.call("bot_chats.bring", first),
        other.call("bot_chats.bring", second)
    );
    assert_eq!(usize::from(a.is_ok()) + usize::from(b.is_ok()), 1);
    let main = w.main.clone();
    let reply = w.run(&main).await;
    assert!(reply.prompt.contains("> Booked."), "{}", reply.prompt);
    w.end(reply, GOOD, "Good").await;
    let brought: Vec<Value> = w.entries(&main).await;
    let brought: Vec<&Value> = brought.iter().filter(|e| e["kind"] == "brought").collect();
    assert_eq!(brought.len(), 1);
    assert!(brought[0].get("by_itself").is_none());
    assert_eq!(w.card().await[0]["answer"], "brought");
    w.server.stop().await;
}

#[tokio::test]
async fn work_is_stopped_tried_again_and_dismissed_by_a_press() {
    let mut w = World::new().await;
    let (task, thread) = w.threads(&["Party"]).await.remove(0);
    let going = w.run(&task).await;
    let id = w.card().await[0]["id"].clone();
    let stopped = w.ok("bot_chats.stop_work", json!({"work_id": id})).await;
    assert_eq!(stopped["stopped"], 1);
    assert_eq!(stopped["chat"]["task_id"], json!(thread));
    w.ended(&going.run).await;
    let row = w.card().await[0].clone();
    assert_eq!(
        (&row["state"], &row["can_retry"]),
        (&json!("stopped"), &json!(true))
    );
    let gone = w.fails("bot_chats.dismiss_result", json!({"work_id": "none:1"}));
    assert_eq!(gone.await, "not_found");

    let retry = json!({"work_id": id, "key": "again"});
    w.ok("bot_chats.retry_work", retry.clone()).await;
    w.ok("bot_chats.retry_work", retry).await;
    let second = w.run(&task).await;
    let other = json!({"work_id": id, "key": "other"});
    assert_eq!(w.fails("bot_chats.retry_work", other).await, "conflict");
    w.end(second, BAD, "").await;
    let row = w.card().await[0].clone();
    assert_eq!(
        (&row["state"], &row["held"]),
        (&json!("failed"), &json!(true))
    );
    assert_eq!(row["failed"]["error"], "it broke");
    assert!(row.get("answer").is_none());

    let dismiss = json!({"work_id": row["id"]});
    w.ok("bot_chats.dismiss_result", dismiss.clone()).await;
    w.ok("bot_chats.dismiss_result", dismiss).await;
    assert_eq!(w.card().await[0]["held"], false);
    assert!(w.db.pending_wakeups().unwrap().is_empty());
    w.server.stop().await;
}

#[tokio::test]
async fn with_always_the_answer_comes_by_itself_and_says_so() {
    let mut w = World::new().await;
    let always = json!({"agent_id": w.ada, "threads_return": "always"});
    w.ok("bot_chats.settings", always).await;
    let (task, thread) = w.threads(&["Party"]).await.remove(0);
    let chat = w.ok("bot_chats.entries", json!({"task_id": thread})).await["chat"].clone();
    assert_eq!(chat["returns_by_itself"], true);
    let going = w.run(&task).await;
    w.end(going, GOOD, "Booked").await;
    let main = w.main.clone();
    let reply = w.run(&main).await;
    assert!(
        reply.prompt.contains("The final answer of Thread"),
        "{}",
        reply.prompt
    );
    let entries = w.entries(&main).await;
    let brought = entries.iter().find(|e| e["kind"] == "brought").unwrap();
    assert_eq!(brought["by_itself"], true);
    assert_eq!(brought["source"]["title"], "Party");
    w.end(reply, GOOD, "Good").await;
    w.server.stop().await;
}

#[tokio::test]
async fn work_of_a_thread_is_on_a_card_there() {
    let mut w = World::new().await;
    let (task, thread) = w.threads(&["Party"]).await.remove(0);
    let going = w.run(&task).await;
    w.end(going, GOOD, "Booked").await;
    w.say(&thread, "Now the cake").await;
    let talk = w.run(&thread).await;
    let ask = json!({"title": "Cake", "brief": "Find a baker."});
    let made = w
        .tool(&talk.token, "start_work", ask.clone())
        .await
        .unwrap();
    let twice = w.tool(&talk.token, "start_work", ask).await;
    assert!(twice.unwrap_err().contains("already"));
    w.end(talk, GOOD, "On it").await;
    let cake = text(&made["task_id"]);
    let going = w.run(&cake).await;
    let entries = w.entries(&thread).await;
    let card = entries.iter().rfind(|e| e["kind"] == "work").unwrap();
    assert_eq!(card["work"][0]["task"]["title"], "Cake");
    assert_eq!(card["work"][0]["state"], "working");
    assert!(card["work"][0].get("thread").is_none());
    w.end(going, GOOD, "Baker found").await;
    let reply = w.run(&thread).await;
    assert!(reply.prompt.contains("> Baker found"), "{}", reply.prompt);
    w.end(reply, GOOD, "Done").await;
    w.server.stop().await;
}

#[tokio::test]
async fn a_reply_out_of_time_becomes_a_task_once() {
    let mut w = World::new().await;
    let main = w.main.clone();
    w.say(&main, "Read all of it").await;
    let held = w.run(&main).await;
    w.end(held, RunOutcome::TimedOut, "").await;
    let last = w.entries(&main).await;
    let last = last
        .iter()
        .find(|e| e["kind"] == "failure")
        .unwrap()
        .clone();
    assert_eq!(last["as_work"], true, "{last}");
    let params = json!({"task_id": main, "seq": last["seq"]});
    w.ok("bot_chats.continue_as_work", params.clone()).await;
    assert_eq!(
        w.fails("bot_chats.continue_as_work", params).await,
        "conflict"
    );
    let row = w.card().await[0].clone();
    assert_eq!(row["task"]["title"], "Go on with a reply");
    let work = w.run(&text(&row["task"]["id"])).await;
    assert!(work.prompt.contains("Read all of it"));
    w.end(work, GOOD, "Read it").await;
    let reply = w.run(&main).await;
    assert!(reply.prompt.contains("> Read it"));
    w.end(reply, GOOD, "There").await;
    w.server.stop().await;
}

#[tokio::test]
async fn the_phone_hears_once_that_work_ended_and_nothing_of_what_came_out() {
    let mut w = World::new().await;
    let made = w.threads(&["Party", "Print"]).await;
    let going = w.run(&made[0].0).await;
    w.end(going, GOOD, "The secret is zebra.").await;
    let (_, body, navigate) = w.told_of("Work finished").await;
    assert_eq!(body, "Ada finished work from your chat.");
    assert_eq!(navigate, format!("/chats/{}/{}", w.ada, made[0].1));

    let going = w.run(&made[1].0).await;
    w.end(going, BAD, "").await;
    let (_, body, _) = w.told_of("Work failed").await;
    assert_eq!(body, "Work from your chat with Ada failed.");
    // An ordinary reply is no news, and the end of the same work is said once.
    let main = w.main.clone();
    w.say(&main, "Thanks").await;
    let reply = w.run(&main).await;
    w.end(reply, GOOD, "Welcome").await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    let told = w.told();
    assert_eq!(told.len(), 2, "{told:?}");
    assert!(told.iter().all(|(_, body, _)| !body.contains("zebra")));
    w.server.stop().await;
}

#[tokio::test]
async fn the_phone_is_quiet_about_a_chat_that_is_looked_at_and_a_muted_bot() {
    let mut w = World::new().await;
    let made = w.threads(&["Party", "Print", "Cake"]).await;
    let main = w.main.clone();
    w.ok("bot_chats.looking", json!({"task_id": main})).await;
    let going = w.run(&made[0].0).await;
    w.end(going, GOOD, "Booked").await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    w.ok("bot_chats.looking", json!({})).await;
    let mute = |on: bool| json!({"agent_id": w.ada, "muted": on});
    let (on, off) = (mute(true), mute(false));
    w.ok("bot_chats.settings", on).await;
    let going = w.run(&made[1].0).await;
    // What needs the owner is told all the same.
    let ask = json!({"title": "Print in colour?", "details": "It costs more."});
    let asked = w.tool(&going.token, "approval_request", ask).await;
    asked.unwrap();
    let (_, body, _) = w.told_of("Approval needed").await;
    assert_eq!(body, "Ada needs you in your chat.");
    let approval = w.ok("approvals.list", json!({"status": "pending"})).await;
    let id = approval["approvals"][0]["id"].clone();
    w.ok(
        "approvals.decide",
        json!({"approval_id": id, "decision": "approved"}),
    )
    .await;
    w.end(going, GOOD, "Asked").await;
    let going = w.run(&made[1].0).await;
    w.end(going, GOOD, "Printed").await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    w.ok("bot_chats.settings", off).await;
    let going = w.run(&made[2].0).await;
    w.end(going, GOOD, "Baked").await;
    let (_, _, navigate) = w.told_of("Work finished").await;
    assert_eq!(navigate, format!("/chats/{}/{}", w.ada, made[2].1));
    let finished = w
        .told()
        .iter()
        .filter(|(t, ..)| t == "Work finished")
        .count();
    assert_eq!(finished, 1, "{:?}", w.told());
    w.server.stop().await;
}

#[tokio::test]
async fn work_that_takes_a_day_is_told_once() {
    let mut w = World::new().await;
    let (task, _) = w.threads(&["Party"]).await.remove(0);
    let going = w.run(&task).await;
    w.sql("UPDATE handoffs SET created_at = created_at - 90000000");
    let (_, body, _) = w.told_of("Work takes long").await;
    assert_eq!(
        body,
        "Work from your chat with Ada has not ended after a day."
    );
    w.end(going, GOOD, "At last").await;
    w.told_of("Work finished").await;
    let main = w.main.clone();
    let notes = w.entries(&main).await;
    let notes = notes.iter().filter(|e| e["kind"] == "note").count();
    assert_eq!(notes, 1);
    w.server.stop().await;
}

#[tokio::test]
async fn the_live_status_says_nothing_of_a_chat_and_leaves_out_a_muted_bot() {
    let mut w = World::new().await;
    w.client.ok("push.set_live", json!({"live": true})).await;
    let made = w.threads(&["Giraffes"]).await;
    let going = w.run(&made[0].0).await;
    let live = |w: &World| -> Vec<Value> {
        let sent = w.pushes.0.lock().unwrap();
        let read = sent.iter().map(|message| read(&message.body));
        read.filter(|message| message["live"] == true).collect()
    };
    let until = Instant::now() + PATIENCE;
    let shown = "Ada · Answering";
    while !live(&w)
        .iter()
        .any(|m| m["notification"]["body"].as_str() == Some(shown))
    {
        assert!(Instant::now() < until, "{:?}", live(&w));
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    for message in live(&w) {
        let words = message.to_string();
        assert!(
            !words.contains("ostrich") && !words.contains("Giraffes"),
            "{words}"
        );
    }
    let mute = json!({"agent_id": w.ada, "muted": true});
    w.ok("bot_chats.settings", mute).await;
    // The next thing that happens takes it away.
    let main = w.main.clone();
    w.say(&main, "Hello").await;
    let reply = w.run(&main).await;
    while !live(&w).last().is_some_and(|m| m["close"] == true) {
        assert!(Instant::now() < until, "{:?}", live(&w));
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    w.end(reply, GOOD, "Hi").await;
    w.end(going, GOOD, "Done").await;
    w.server.stop().await;
}
