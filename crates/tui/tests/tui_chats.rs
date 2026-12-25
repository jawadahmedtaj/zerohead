//! Chats (`plan/51`, API level 73) against a real local server in a temporary home, with the fake
//! agent. Every key goes through the app's own key handling and every call is sent as the
//! program's loop sends it.

use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;
use std::time::Duration;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use serde_json::{Value, json};
use tokio::sync::mpsc;
use zerohead_core::{AdapterKind, CompanyId};
use zerohead_engine::EngineConfig;
use zerohead_server::{Config, PushMessage, PushTransport, Server};
use zerohead_tui::browse::Call;
use zerohead_tui::client::{RpcClient, ServerMessage};
use zerohead_tui::state::{
    ActionPostEffect, ActionResult, AppState, ConnectionStatus, KeyAction, Screen,
};
use zerohead_tui::theme::ColorMode;

struct NoPush;

impl PushTransport for NoPush {
    fn send(&self, _: &PushMessage) -> Result<u16, String> {
        Err("tests do not contact push services".into())
    }
}

struct World {
    app: AppState,
    client: RpcClient,
    events: mpsc::Receiver<ServerMessage>,
    company: CompanyId,
    server: Server,
    _dir: tempfile::TempDir,
}

impl World {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("data");
        let server = Server::start(Config {
            home: home.clone(),
            bind: IpAddr::V4(Ipv4Addr::LOCALHOST),
            port: 0,
            web_dir: Some(dir.path().join("no-web-app")),
            allowed_hosts: Vec::new(),
            engine: EngineConfig {
                tick: Duration::from_millis(20),
                ..EngineConfig::default()
            },
            max_runs_override: None,
            runs_per_hour_override: None,
            push: Some(Arc::new(NoPush)),
            connect_url: None,
            update: Default::default(),
            composio_cli: Default::default(),
            harness: zerohead_server::harness::HarnessOptions {
                home: Some(dir.path().join("home")),
                search: Some(Vec::new()),
                ..Default::default()
            },
        })
        .await
        .unwrap();
        server
            .harnesses()
            .connect(
                AdapterKind::ClaudeCode,
                zerohead_fake_agent::binary_path().to_str(),
            )
            .await
            .unwrap();
        let (client, login, events, _flags) = RpcClient::connect_local(&home, server.address())
            .await
            .unwrap();
        let made: Value = client
            .call("companies.create", &json!({"name": "Acme"}))
            .await
            .unwrap();
        let company = CompanyId::from(made["company"]["id"].as_str().unwrap());
        client.subscribe_company(&company).await.unwrap();
        for (name, scenario) in [("Ada", "text_only"), ("Bo", "hang")] {
            let _: Value = client
                .call(
                    "agents.create",
                    &json!({
                        "company_id": company, "name": name, "title": "Helper",
                        "adapter": "claude_code", "introduce": false, "trust": "trusted",
                        "adapter_config": {"env": {"ZEROHEAD_FAKE_SCENARIO": scenario}},
                    }),
                )
                .await
                .unwrap();
        }
        let api_level = login.server.as_ref().map_or(0, |server| server.api_level);
        let harnesses = client.load_harnesses(api_level).await.unwrap();
        let data = client
            .load_company_snapshot(&company, api_level, harnesses.as_deref())
            .await
            .unwrap();
        let app = AppState {
            server_info: login.server,
            connection: ConnectionStatus::Connected,
            companies: client.load_companies().await.unwrap(),
            active_company_id: Some(company.clone()),
            company_data: data,
            harnesses,
            api_level,
            ..AppState::default()
        };
        Self {
            app,
            client,
            events,
            company,
            server,
            _dir: dir,
        }
    }

    fn see(&self) -> String {
        let mut terminal = Terminal::new(TestBackend::new(120, 40)).unwrap();
        terminal
            .draw(|frame| {
                zerohead_tui::ui::render(
                    frame,
                    &self.app,
                    zerohead_core::now_ms(),
                    ColorMode::Plain,
                )
            })
            .unwrap();
        let buffer = terminal.backend().buffer();
        (0..40)
            .map(|y| {
                let row: String = (0..120).map(|x| buffer[(x, y)].symbol()).collect();
                format!("{}\n", row.trim_end())
            })
            .collect()
    }

    async fn send(&mut self, first: Vec<Call>) {
        let mut queue = first;
        loop {
            queue.append(&mut self.app.chat_calls);
            if queue.is_empty() {
                return;
            }
            for call in std::mem::take(&mut queue) {
                let result = match call {
                    Call::Chats(request) => ActionResult::Chats(Box::new(
                        zerohead_tui::chats::execute(&self.client, *request).await,
                    )),
                    Call::Slash(call) => ActionResult::Slash(Box::new(
                        zerohead_tui::slash::execute(&self.client, call).await,
                    )),
                    Call::LoadRunLog { company_id, run_id } => {
                        let entries = self.client.load_run_log(&company_id, &run_id).await;
                        let log = self.app.company_data.run_logs.entry(run_id).or_default();
                        zerohead_tui::state::merge_run_log(log, entries.unwrap());
                        continue;
                    }
                    other => panic!("unexpected call {other:?}"),
                };
                match self.app.apply_action_result(result) {
                    ActionPostEffect::Calls(more) | ActionPostEffect::RefreshAndCalls(more) => {
                        queue.extend(more);
                    }
                    _ => {}
                }
            }
        }
    }

    async fn press(&mut self, code: KeyCode) {
        self.see();
        let calls = match self.app.handle_key(KeyEvent::new(code, KeyModifiers::NONE)) {
            KeyAction::Calls(calls) => calls,
            _ => Vec::new(),
        };
        self.send(calls).await;
    }

    async fn key(&mut self, ch: char) {
        self.press(KeyCode::Char(ch)).await;
    }

    /// Writes and sends one message.
    async fn say(&mut self, text: &str) {
        if !self.app.chats.writing {
            self.key('c').await;
        }
        for ch in text.chars() {
            self.key(ch).await;
        }
        self.press(KeyCode::Enter).await;
    }

    /// Follows the events until the screen says this.
    async fn until(&mut self, words: &str) -> String {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
        loop {
            let seen = self.see();
            if seen.contains(words) {
                return seen;
            }
            let message = tokio::time::timeout_at(deadline, self.events.recv())
                .await
                .unwrap_or_else(|_| panic!("never saw {words:?}:\n{seen}"))
                .expect("the connection closed");
            if let ServerMessage::Event(frame) = message {
                self.app.apply_event(&frame);
                self.send(Vec::new()).await;
            }
        }
    }

    async fn ok(&self, method: &str, mut params: Value) -> Value {
        params["company_id"] = json!(self.company);
        self.client.call(method, &params).await.unwrap()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_talk_a_thread_and_what_goes_back_to_the_main_chat() {
    let mut w = World::new().await;
    w.key('A').await;
    assert_eq!(w.app.screen, Screen::Chats);
    let seen = w.see();
    assert!(seen.contains("Ada") && seen.contains("Bo"), "{seen}");
    while w.app.chats.open.is_none() {
        // The order of two bots that never spoke is the computer's.
        w.press(KeyCode::Enter).await;
        let name = w.app.chats.open.as_ref().unwrap().agent.clone();
        if w.app.chats.bot(&name).unwrap().name != "Ada" {
            w.press(KeyCode::Esc).await;
            w.press(KeyCode::Down).await;
        }
    }
    assert!(w.see().contains("Say hello to Ada"));
    let agent = w.app.chats.open.as_ref().unwrap().agent.clone();
    let main = w.app.chats.active_task().unwrap().clone();

    w.say("Hello Ada").await;
    let replies = |w: &World| {
        let open = w.app.chats.open.as_ref().unwrap();
        open.entries
            .iter()
            .filter(|entry| entry.kind == zerohead_core::BotEntryKind::Reply)
            .count()
    };
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    while replies(&w) == 0 {
        let message = tokio::time::timeout_at(deadline, w.events.recv())
            .await
            .expect("no reply")
            .unwrap();
        if let ServerMessage::Event(frame) = message {
            w.app.apply_event(&frame);
            w.send(Vec::new()).await;
        }
    }
    let seen = w.see();
    assert!(
        seen.contains("You · ") && seen.contains("Hello Ada"),
        "{seen}"
    );

    // What was on the screen is read, on the computer too.
    w.app.poll_chats();
    w.send(Vec::new()).await;
    let page = w.ok("bot_chats.entries", json!({"task_id": main})).await;
    assert_eq!(page["chat"]["unread"], 0);
    assert_eq!(page["chat"]["last_read_seq"], page["chat"]["last_seq"]);

    // A thread that starts from nothing, so no summary is made.
    w.press(KeyCode::Esc).await;
    w.key('a').await;
    w.key('e').await;
    assert!(w.app.chats.writing, "{}", w.see());
    let thread = w.app.chats.active_task().unwrap().clone();
    assert_ne!(thread, main);
    w.say("Think of a name").await;
    w.until("This stays in the thread.").await;
    w.press(KeyCode::Esc).await;
    w.key('b').await;
    assert!(w.see().contains("Exactly this text goes to the main chat"));
    for _ in 0..3 {
        w.press(KeyCode::Tab).await;
    }
    w.press(KeyCode::Enter).await;
    assert!(w.see().contains("It is in the main chat."), "{}", w.see());
    w.key('h').await;
    w.until("You brought this over from").await;

    // Renamed and archived on this screen, gone from the list, and found in the archive.
    w.press(KeyCode::Esc).await;
    assert_eq!(w.app.chats.active_task(), Some(&thread));
    w.key('a').await;
    w.key('z').await;
    let seen = w.until("is archived.").await;
    assert!(!seen.contains("└ ✓"), "{seen}");
    w.press(KeyCode::Esc).await;
    w.key('.').await;
    w.key('a').await;
    assert!(w.see().contains("Archived threads"));
    w.key('u').await;
    assert_eq!(w.app.chats.active_task(), Some(&thread));

    // Pinned here, pinned there.
    w.key('.').await;
    w.key('p').await;
    let list = w.ok("bot_chats.list", json!({"agent_ids": [agent]})).await;
    assert_eq!(list["bots"][0]["pinned"], true);
    w.server.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reply_that_goes_on_is_stopped_and_words_are_found() {
    let mut w = World::new().await;
    w.key('A').await;
    // Finding by name, then opening it.
    w.key('/').await;
    w.key('b').await;
    w.key('o').await;
    w.press(KeyCode::Down).await;
    w.press(KeyCode::Enter).await;
    let task = w.app.chats.active_task().unwrap().clone();
    w.say("Count the marmots").await;
    w.press(KeyCode::Esc).await;
    w.until("You can keep writing.").await;
    w.key('x').await;
    w.press(KeyCode::Tab).await;
    w.press(KeyCode::Tab).await;
    assert!(w.see().contains("▸ [ Stop everything ]"), "{}", w.see());
    w.press(KeyCode::Enter).await;
    w.until("You stopped this answer.").await;
    let runs = w.ok("runs.list", json!({"task_id": task})).await;
    assert_eq!(runs["runs"].as_array().unwrap().len(), 1);

    w.press(KeyCode::Esc).await;
    w.key('/').await;
    w.press(KeyCode::Backspace).await;
    w.press(KeyCode::Backspace).await;
    for ch in "marmots".chars() {
        w.key(ch).await;
    }
    w.press(KeyCode::Enter).await;
    let seen = w.see();
    assert!(
        seen.contains("Messages") && seen.contains("Count the marmots"),
        "{seen}"
    );
    w.press(KeyCode::Down).await;
    w.press(KeyCode::Enter).await;
    assert_eq!(w.app.chats.active_task(), Some(&task));
    w.server.shutdown().await;
}
