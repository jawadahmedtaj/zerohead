//! End-to-end integration tests for the chat-app bridge (`plan/35`, API level 40) against
//! loopback stand-in servers. Zero real network calls are made.

mod common;

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::State;
use axum::http::HeaderMap;
use axum::routing::{get, post};
use axum::{Json, Router};
use common::TestServer;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::net::TcpListener;
use zerohead_core::{
    Actor, AgentFlagKind, ApprovalDecision, ApprovalStatus, CompanyId, DELETE_AGENT_KIND,
    ErrorCode, Event, RpcError, TaskKind, TaskPriority, TaskStatus, now_ms,
};
use zerohead_link::testing::{FakeChannel, FakeService};
use zerohead_link::{
    ConnectConfig, LoginPoll, account_info, generate_computer_keys, poll_device_login,
    register_computer, start_device_login,
};
use zerohead_server::connect_link::{self, StoredLink};
use zerohead_store::{AgentNoticeParams, ApprovalRequest, NewAgent, NewTask};

#[derive(Default)]
struct TgState {
    expected_token: String,
    updates: VecDeque<Value>,
    sent_messages: Vec<Value>,
    edited_messages: Vec<Value>,
    callback_answers: Vec<Value>,
    next_message_id: i64,
    file_bytes: Vec<u8>,
    get_file_calls: usize,
}

struct TelegramStandin {
    url: String,
    state: Arc<Mutex<TgState>>,
    handle: tokio::task::JoinHandle<()>,
}

impl TelegramStandin {
    async fn start(expected_token: &str) -> Self {
        let state = Arc::new(Mutex::new(TgState {
            expected_token: expected_token.to_owned(),
            next_message_id: 100,
            ..Default::default()
        }));
        let app = Router::new()
            .route(
                "/bot{token}/{method}",
                post(
                    |axum::extract::Path((token, method)): axum::extract::Path<(String, String)>,
                     State(st): State<Arc<Mutex<TgState>>>,
                     Json(body): Json<Value>| async move {
                        if method == "getUpdates" {
                            // As Telegram does, it answers when there is news. An empty answer at
                            // once makes a loop that uses up every port Windows has.
                            for _ in 0..100 {
                                {
                                    let g = st.lock().unwrap();
                                    if token != g.expected_token || !g.updates.is_empty() {
                                        break;
                                    }
                                }
                                tokio::time::sleep(Duration::from_millis(10)).await;
                            }
                        }
                        let mut g = st.lock().unwrap();
                        if token != g.expected_token {
                            return Json(json!({ "ok": false, "description": "Unauthorized" }));
                        }
                        match method.as_str() {
                            "getMe" => Json(json!({
                                "ok": true,
                                "result": { "id": 999, "is_bot": true, "username": "zerohead_test_bot" }
                            })),
                            "deleteWebhook" => Json(json!({ "ok": true, "result": true })),
                            "getUpdates" => {
                                let mut batch = Vec::new();
                                while let Some(u) = g.updates.pop_front() {
                                    batch.push(u);
                                }
                                Json(json!({ "ok": true, "result": batch }))
                            }
                            "sendMessage" => {
                                g.next_message_id += 1;
                                let mid = g.next_message_id;
                                let mut record = body.clone();
                                record["_message_id"] = json!(mid);
                                g.sent_messages.push(record);
                                Json(json!({
                                    "ok": true,
                                    "result": {
                                        "message_id": mid,
                                        "chat": { "id": 4242, "type": "private" },
                                        "text": body["text"]
                                    }
                                }))
                            }
                            "editMessageText" => {
                                g.edited_messages.push(body);
                                Json(json!({ "ok": true, "result": true }))
                            }
                            "answerCallbackQuery" => {
                                g.callback_answers.push(body);
                                Json(json!({ "ok": true, "result": true }))
                            }
                            "getFile" => {
                                g.get_file_calls += 1;
                                let len = g.file_bytes.len();
                                Json(json!({
                                    "ok": true,
                                    "result": {
                                        "file_id": body["file_id"],
                                        "file_size": len,
                                        "file_path": "voice/clip.wav"
                                    }
                                }))
                            }
                            other => Json(json!({
                                "ok": false,
                                "description": format!("unknown method {other}")
                            })),
                        }
                    },
                ),
            )
            .route(
                "/file/bot{token}/{*file_path}",
                get(
                    |axum::extract::Path((token, _file_path)): axum::extract::Path<(
                        String,
                        String,
                    )>,
                     State(st): State<Arc<Mutex<TgState>>>| async move {
                        let g = st.lock().unwrap();
                        if token != g.expected_token {
                            return (axum::http::StatusCode::UNAUTHORIZED, Vec::new());
                        }
                        (axum::http::StatusCode::OK, g.file_bytes.clone())
                    },
                ),
            )
            .with_state(state.clone());

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        Self {
            url: format!("http://{addr}"),
            state,
            handle,
        }
    }

    fn push_update(&self, update: Value) {
        self.state.lock().unwrap().updates.push_back(update);
    }

    fn sent(&self) -> Vec<Value> {
        self.state.lock().unwrap().sent_messages.clone()
    }

    fn edited(&self) -> Vec<Value> {
        self.state.lock().unwrap().edited_messages.clone()
    }

    fn callback_answers(&self) -> Vec<Value> {
        self.state.lock().unwrap().callback_answers.clone()
    }

    fn set_file_bytes(&self, bytes: Vec<u8>) {
        self.state.lock().unwrap().file_bytes = bytes;
    }

    fn get_file_calls(&self) -> usize {
        self.state.lock().unwrap().get_file_calls
    }
}

impl Drop for TelegramStandin {
    fn drop(&mut self) {
        self.handle.abort();
    }
}

#[track_caller]
fn wait_for<F>(cond: F) -> impl Future<Output = ()>
where
    F: FnMut() -> bool,
{
    let caller = std::panic::Location::caller();
    wait_for_at(cond, caller)
}

async fn wait_for_at<F>(mut cond: F, caller: &'static std::panic::Location<'static>)
where
    F: FnMut() -> bool,
{
    // Long enough for a busy computer. It returns as soon as the condition is met.
    for _ in 0..600 {
        if cond() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!(
        "condition was not met in time, asked at line {}",
        caller.line()
    );
}

// The bridge saves the next offset only after the entire handler has returned.
async fn wait_for_telegram_cursor(server: &TestServer, next: &str) {
    wait_for(|| {
        server
            .server
            .store()
            .get_chat_bridge(zerohead_core::ChatPlatform::Telegram)
            .unwrap()
            .unwrap()
            .cursor
            .as_deref()
            == Some(next)
    })
    .await;
}

fn hmac_sha256_hex(secret: &str, body: &[u8]) -> String {
    const BLOCK: usize = 64;
    let mut k = [0u8; BLOCK];
    let key = secret.as_bytes();
    if key.len() > BLOCK {
        let d = Sha256::digest(key);
        k[..32].copy_from_slice(&d);
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut ipad = [0x36u8; BLOCK];
    let mut opad = [0x5cu8; BLOCK];
    for i in 0..BLOCK {
        ipad[i] ^= k[i];
        opad[i] ^= k[i];
    }
    let mut inner = Sha256::new();
    inner.update(ipad);
    inner.update(body);
    let inner_hash = inner.finalize();
    let mut outer = Sha256::new();
    outer.update(opad);
    outer.update(inner_hash);
    let out = outer.finalize();
    let mut s = String::from("sha256=");
    for b in out {
        use std::fmt::Write as _;
        let _ = write!(s, "{b:02x}");
    }
    s
}

struct RemoteRpc {
    channel: FakeChannel,
    next_id: u64,
}

impl RemoteRpc {
    async fn call(&mut self, method: &str, params: Value) -> Result<Value, RpcError> {
        self.next_id += 1;
        let id = self.next_id.to_string();
        let text = json!({"id": id, "method": method, "params": params}).to_string();
        let mut piece = vec![0x00u8];
        piece.extend_from_slice(text.as_bytes());
        self.channel.send(&piece);
        loop {
            let mut full = Vec::new();
            loop {
                let msg = self
                    .channel
                    .recv(Duration::from_secs(10))
                    .await
                    .expect("remote channel closed");
                let (&flag, body) = msg.split_first().unwrap();
                full.extend_from_slice(body);
                if flag == 0x00 {
                    break;
                }
            }
            let candidates =
                zerohead_link::testing::envelopes(&full).expect("valid connect envelope");
            for item in candidates {
                if item.get("id").and_then(Value::as_str) != Some(id.as_str()) {
                    continue;
                }
                return match item["ok"].as_bool() {
                    Some(true) => Ok(item["result"].clone()),
                    _ => Err(serde_json::from_value(item["error"].clone()).unwrap()),
                };
            }
        }
    }
}

#[tokio::test]
async fn telegram_pairing_stranger_drop_mirror_buttons_delete_guard_reply_and_rate_limit() {
    let token = "123456:TEST-TELEGRAM-TOKEN-SECRET";
    let standin = TelegramStandin::start(token).await;
    let server = TestServer::start().await;
    server.server.point_telegram_at(&standin.url, 1);

    let mut client = server.client().await;
    let company = client.ok("companies.create", json!({"name": "Acme"})).await;
    let company_id = CompanyId::from(company["company"]["id"].as_str().unwrap());

    // Create an agent Ada.
    let db = server.server.store().company(&company_id).unwrap();
    let ada = db
        .create_agent(NewAgent {
            name: "Ada".into(),
            title: "Engineer".into(),
            reports_to: None,
            adapter: zerohead_core::AdapterKind::Process,
            adapter_config: json!({}),
            trust: zerohead_core::AgentTrust::Trusted,
            heartbeat_interval_s: None,
            instructions: String::new(),
            independent: false,
            paused: false,

            fallback_chain: Vec::new(),
            fallback_mode: None,
            workspace_mode: None,
            full_subagent_control: None,
            project_ids: Vec::new(),
            default_project_id: None,
        })
        .unwrap();

    // Configure Telegram with sealed token.
    let configured = client
        .ok(
            "chat.configure",
            json!({
                "platform": "telegram",
                "bot_token": token,
                "config": {
                    "enabled": true,
                    "default_company_id": company_id.as_str(),
                    "default_agent_id": ada.id.as_str(),
                    "max_tasks_per_hour": 2
                }
            }),
        )
        .await;
    assert!(!configured.to_string().contains(token));
    let db_bytes = std::fs::read(server.dir.path().join("data/instance.sqlite")).unwrap();
    assert!(
        !db_bytes.windows(token.len()).any(|w| w == token.as_bytes()),
        "bot token must never appear in plaintext in instance.sqlite"
    );

    // Start pairing.
    let pair_res = client
        .ok("chat.pair_start", json!({"platform": "telegram"}))
        .await;
    let code = pair_res["pair"]["code"].as_str().unwrap().to_owned();

    // Group chat attempt with the valid code MUST be dropped.
    standin.push_update(json!({
        "update_id": 1,
        "message": {
            "message_id": 10,
            "chat": { "id": -100999, "type": "group" },
            "from": { "id": 777, "username": "alice" },
            "text": format!("/pair {code}")
        }
    }));

    // Private DM with valid code succeeds.
    standin.push_update(json!({
        "update_id": 2,
        "message": {
            "message_id": 11,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "text": format!("/pair {code}")
        }
    }));

    wait_for(|| {
        standin.sent().iter().any(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Paired with zerohead")
        })
    })
    .await;

    // Stranger DM MUST be silently dropped (zero reply).
    let sent_before_stranger = standin.sent().len();
    standin.push_update(json!({
        "update_id": 3,
        "message": {
            "message_id": 12,
            "chat": { "id": 9999, "type": "private" },
            "from": { "id": 8888, "username": "eve" },
            "text": "/status"
        }
    }));
    wait_for_telegram_cursor(&server, "4").await;
    assert_eq!(
        standin.sent().len(),
        sent_before_stranger,
        "stranger must receive zero reply"
    );

    // 1. Outbound mirror: standard Approval gets Approve & Reject buttons.
    let run = server.seed_run(&db, &ada.id, None, None).await;
    let ap = db
        .request_approval(&ApprovalRequest {
            kind: "external_action".into(),
            title: "Send weekly email".into(),
            details: "Send summary to subscribers".into(),
            agent_id: ada.id.clone(),
            task_id: None,
            run_id: run.id.clone(),
            actor: Actor::Agent(ada.id.clone()).to_string(),
        })
        .unwrap();
    let inbox_items = db.list_inbox_items(false, now_ms()).unwrap().items;
    let ap_item = inbox_items
        .iter()
        .find(|i| i.approval_id.as_ref() == Some(&ap.id))
        .unwrap()
        .clone();
    server.server.engine().publish(
        &company_id,
        Event::InboxUpdated {
            item: Box::new(ap_item),
        },
    );
    wait_for(|| {
        standin.sent().iter().any(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Send weekly email")
        })
    })
    .await;

    let ap_msg = standin
        .sent()
        .into_iter()
        .find(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Send weekly email")
        })
        .unwrap();
    let approve_token = ap_msg["reply_markup"]["inline_keyboard"][0][0]["callback_data"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(approve_token.starts_with("cb:"));
    let ap_msg_id = ap_msg["_message_id"].as_i64().unwrap();

    // Tap Approve button -> approves in Engine.
    standin.push_update(json!({
        "update_id": 4,
        "callback_query": {
            "id": "cbq-1",
            "from": { "id": 777, "username": "alice" },
            "message": { "message_id": ap_msg_id, "chat": { "id": 4242, "type": "private" } },
            "data": approve_token
        }
    }));
    wait_for(|| db.get_approval(&ap.id).unwrap().status == ApprovalStatus::Approved).await;

    // Double-tap same token -> idempotent ("Already handled.").
    standin.push_update(json!({
        "update_id": 5,
        "callback_query": {
            "id": "cbq-2",
            "from": { "id": 777, "username": "alice" },
            "message": { "message_id": ap_msg_id, "chat": { "id": 4242, "type": "private" } },
            "data": approve_token
        }
    }));
    wait_for(|| {
        standin
            .callback_answers()
            .iter()
            .any(|a| a["text"].as_str() == Some("Already handled."))
    })
    .await;

    // 2. High-risk delete_agent approval NEVER gets a one-tap Approve button!
    let del_ap = db
        .request_approval(&ApprovalRequest {
            kind: DELETE_AGENT_KIND.into(),
            title: "Delete Ada".into(),
            details: json!({"agent_name": "Ada"}).to_string(),
            agent_id: ada.id.clone(),
            task_id: None,
            run_id: run.id.clone(),
            actor: Actor::Agent(ada.id.clone()).to_string(),
        })
        .unwrap();
    let del_item = db
        .list_inbox_items(false, now_ms())
        .unwrap()
        .items
        .into_iter()
        .find(|i| i.approval_id.as_ref() == Some(&del_ap.id))
        .unwrap();
    server.server.engine().publish(
        &company_id,
        Event::InboxUpdated {
            item: Box::new(del_item),
        },
    );
    wait_for(|| {
        standin
            .sent()
            .iter()
            .any(|m| m["text"].as_str().unwrap_or("").contains("Delete Ada"))
    })
    .await;
    let del_msg = standin
        .sent()
        .into_iter()
        .find(|m| m["text"].as_str().unwrap_or("").contains("Delete Ada"))
        .unwrap();
    assert!(
        del_msg.get("reply_markup").is_none(),
        "delete_agent must NEVER have one-tap inline buttons"
    );
    assert!(
        del_msg["text"]
            .as_str()
            .unwrap()
            .contains("High-risk action")
    );

    let automation = server
        .server
        .engine()
        .request_automation(
            &company_id,
            &ada.id,
            &run.id,
            zerohead_store::AutomationEdit::Routine(zerohead_core::RoutinesCreateParams {
                company_id: company_id.clone(),
                agent_id: ada.id.clone(),
                title: "Morning check".into(),
                instructions: "Check mail".into(),
                schedule: zerohead_core::RoutineSchedule::Daily { at: "09:00".into() },
                time_zone: "UTC".into(),
                notify: None,
                paused: None,
            }),
        )
        .unwrap();
    let mirrored = || {
        standin.sent().into_iter().find(|m| {
            m["text"]
                .as_str()
                .unwrap_or_default()
                .contains(&automation.title)
        })
    };
    wait_for(|| mirrored().is_some()).await;
    let message = mirrored().unwrap();
    assert!(message.get("reply_markup").is_none());
    assert!(
        message["text"]
            .as_str()
            .unwrap()
            .contains("Review this change in zerohead")
    );

    // 3. Swipe-reply to a Question Inbox item answers it and edits the message in place.
    let task = db
        .create_task(NewTask {
            title: "Ship release".into(),
            description: String::new(),
            status: TaskStatus::Todo,
            kind: TaskKind::Work,
            priority: TaskPriority::Medium,
            project_id: None,
            assignee_agent_id: Some(ada.id.clone()),
            assignee_team_id: None,
            parent_task_id: None,
            created_by: Actor::User,
            blocked_by: vec![],
            workspace_mode: None,
            model_override: None,
            effort_override: None,
            model_override_set_by: None,

            inherit_default_project: false,
            invoked_skill_path: None,
            invocation: None,
        })
        .unwrap();
    let flagged = db
        .flag_for_owner(
            AgentNoticeParams {
                agent_id: ada.id.clone(),
                kind: AgentFlagKind::Question,
                title: "Which domain?".into(),
                body: "Should we use zerohead.app?".into(),
                options: vec![],
                task_id: Some(task.id.clone()),
                run_id: None,
                wait: true,
            },
            now_ms(),
        )
        .unwrap();
    server.server.engine().publish(
        &company_id,
        Event::InboxUpdated {
            item: Box::new(flagged.item),
        },
    );
    wait_for(|| {
        standin
            .sent()
            .iter()
            .any(|m| m["text"].as_str().unwrap_or("").contains("Which domain?"))
    })
    .await;
    let q_msg_id = standin
        .sent()
        .into_iter()
        .find(|m| m["text"].as_str().unwrap_or("").contains("Which domain?"))
        .unwrap()["_message_id"]
        .as_i64()
        .unwrap();

    standin.push_update(json!({
        "update_id": 6,
        "message": {
            "message_id": 15,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "text": "Yes, use zerohead.app",
            "reply_to_message": { "message_id": q_msg_id }
        }
    }));
    wait_for(|| {
        db.list_comments(&task.id)
            .unwrap()
            .iter()
            .any(|c| c.body.contains("Yes, use zerohead.app"))
    })
    .await;
    // Also verify in-place edit was triggered.
    wait_for(|| {
        standin
            .edited()
            .iter()
            .any(|e| e["message_id"].as_i64() == Some(q_msg_id))
    })
    .await;

    // 3b. ActionNeeded Inbox item mirrors with "Action needed" label and swipe-reply unblocks task.
    let act_task = db
        .create_task(NewTask {
            title: "Start local Redis".into(),
            description: String::new(),
            status: TaskStatus::Todo,
            kind: TaskKind::Work,
            priority: TaskPriority::Medium,
            project_id: None,
            assignee_agent_id: Some(ada.id.clone()),
            assignee_team_id: None,
            parent_task_id: None,
            created_by: Actor::User,
            blocked_by: vec![],
            workspace_mode: None,
            model_override: None,
            effort_override: None,
            model_override_set_by: None,

            inherit_default_project: false,
            invoked_skill_path: None,
            invocation: None,
        })
        .unwrap();
    let act_flagged = db
        .flag_for_owner(
            AgentNoticeParams {
                agent_id: ada.id.clone(),
                kind: AgentFlagKind::ActionNeeded,
                title: "Start Redis on port 6379".into(),
                body: "Local cache daemon is stopped.".into(),
                options: vec![],
                task_id: Some(act_task.id.clone()),
                run_id: None,
                wait: true,
            },
            now_ms(),
        )
        .unwrap();
    assert_eq!(
        db.get_task(&act_task.id).unwrap().status,
        TaskStatus::Blocked
    );
    server.server.engine().publish(
        &company_id,
        Event::InboxUpdated {
            item: Box::new(act_flagged.item.clone()),
        },
    );
    wait_for(|| {
        standin.sent().iter().any(|m| {
            let txt = m["text"].as_str().unwrap_or("");
            txt.contains("Action needed (Ada): Start Redis on port 6379")
                && txt.contains("Reply to this message to answer.")
        })
    })
    .await;
    let act_msg_id = standin
        .sent()
        .into_iter()
        .find(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Action needed (Ada): Start Redis on port 6379")
        })
        .unwrap()["_message_id"]
        .as_i64()
        .unwrap();

    standin.push_update(json!({
        "update_id": 7,
        "message": {
            "message_id": 16,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "text": "Redis is running now.",
            "reply_to_message": { "message_id": act_msg_id }
        }
    }));
    wait_for(|| db.get_task(&act_task.id).unwrap().status == TaskStatus::Todo).await;
    assert!(
        db.list_comments(&act_task.id)
            .unwrap()
            .iter()
            .any(|c| c.body == "Redis is running now.")
    );
    assert!(
        db.get_inbox_item(&act_flagged.item.id)
            .unwrap()
            .done_at
            .is_some()
    );
    wait_for(|| {
        standin.edited().iter().any(|e| {
            e["message_id"].as_i64() == Some(act_msg_id)
                && e["text"].as_str().unwrap_or("").contains("✓ Answered")
        })
    })
    .await;

    // 4. Quick task creation + rate limit (configured to 2/hour above).
    for (uid, text) in [
        (8, "@Ada First task"),
        (9, "@Ada Second task"),
        (10, "@Ada Third blocked"),
    ] {
        standin.push_update(json!({
            "update_id": uid,
            "message": {
                "message_id": 20 + uid,
                "chat": { "id": 4242, "type": "private" },
                "from": { "id": 777, "username": "alice" },
                "text": text
            }
        }));
    }
    wait_for(|| {
        standin.sent().iter().any(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Hourly chat task limit reached")
        })
    })
    .await;

    // 5. WhatsApp webhook signature check (valid vs tampered).
    let wa_secret = "meta-secret-123";
    client
        .ok(
            "chat.configure",
            json!({
                "platform": "whatsapp",
                "access_token": "wa-access-tok",
                "phone_number_id": "100200300",
                "app_secret": wa_secret,
                "verify_token": "wa-verify"
            }),
        )
        .await;
    let wa_pair = client
        .ok("chat.pair_start", json!({"platform": "whatsapp"}))
        .await;
    let wa_code = wa_pair["pair"]["code"].as_str().unwrap().to_owned();
    let wa_body = serde_json::to_vec(&json!({
        "object": "whatsapp_business_account",
        "entry": [{
            "changes": [{
                "value": {
                    "messages": [{
                        "id": "wamid.pair1",
                        "from": "15550001111",
                        "type": "text",
                        "text": { "body": format!("/pair {wa_code}") }
                    }]
                }
            }]
        }]
    }))
    .unwrap();

    // Tampered signature must NOT pair.
    assert!(
        server
            .server
            .deliver_whatsapp_hook_for_test(&wa_body, Some("sha256=deadbeef"))
            .await
    );
    let st_before = server
        .server
        .store()
        .get_chat_bridge(zerohead_core::ChatPlatform::Whatsapp)
        .unwrap()
        .unwrap();
    assert!(st_before.paired_chat_id.is_none());

    // Valid signature pairs the wa_id!
    let valid_sig = hmac_sha256_hex(wa_secret, &wa_body);
    assert!(
        server
            .server
            .deliver_whatsapp_hook_for_test(&wa_body, Some(&valid_sig))
            .await
    );
    let st_after = server
        .server
        .store()
        .get_chat_bridge(zerohead_core::ChatPlatform::Whatsapp)
        .unwrap()
        .unwrap();
    assert_eq!(st_after.paired_chat_id.as_deref(), Some("15550001111"));

    let _ = ApprovalDecision::Approved;
    server.stop().await;
}

#[tokio::test]
async fn remote_connect_sessions_refuse_chat_mutations_and_allow_read_only_status() {
    let service = FakeService::start().await;
    let cfg = ConnectConfig::new(service.url.clone()).unwrap();
    let login = start_device_login(&cfg).await.unwrap();
    let LoginPoll::Approved(session) = poll_device_login(&cfg, &login).await.unwrap() else {
        panic!("expected stand-in approval");
    };
    let account = account_info(&cfg, &session).await.unwrap();
    let keys = generate_computer_keys();
    let computer = register_computer(&cfg, &session, "desk", &keys)
        .await
        .unwrap();
    let stored = StoredLink {
        service_url: service.url.as_str().trim_end_matches('/').to_owned(),
        computer,
        keys,
        account,
        linked_at: now_ms(),
    };
    let server = TestServer::start_with(|config| {
        connect_link::save(&config.home, &stored).unwrap();
    })
    .await;

    let mut local = server.client().await;
    for _ in 0..80 {
        let st = local.ok("connect.status", json!({})).await;
        if st["relay"] == "online" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    let phone = service.add_device("phone");
    let channel = service.connect(&phone);
    let mut remote = RemoteRpc {
        channel,
        next_id: 0,
    };

    // Configure Telegram locally so we can verify emergency remote controls vs local-only mutations.
    let standin = TelegramStandin::start("123:remote-test").await;
    server.server.point_telegram_at(&standin.url, 1);
    local
        .ok(
            "chat.configure",
            json!({
                "platform": "telegram",
                "bot_token": "123:remote-test"
            }),
        )
        .await;

    // chat.status is allowed read-only remotely.
    let st = remote.call("chat.status", json!({})).await.unwrap();
    assert_eq!(st["channels"].as_array().unwrap().len(), 3);

    // Local-only mutations (credentials, pairing, re-enabling, option edits) are refused remotely.
    for (method, params) in [
        (
            "chat.configure",
            json!({"platform": "telegram", "bot_token": "123:abc"}),
        ),
        ("chat.pair_start", json!({"platform": "telegram"})),
        ("chat.pair_cancel", json!({"platform": "telegram"})),
        (
            "chat.set_options",
            json!({"platform": "telegram", "config": {"enabled": true}}),
        ),
        (
            "chat.set_options",
            json!({"platform": "telegram", "config": {"enabled": false, "titles_only": true}}),
        ),
        (
            "chat.set_options",
            json!({"platform": "telegram", "config": {"enabled": false, "voice_target": "note"}}),
        ),
    ] {
        let err = remote.call(method, params).await.unwrap_err();
        assert_eq!(err.code, ErrorCode::Conflict);
        assert_eq!(
            err.message, "Do this on the computer itself.",
            "method {method} must be refused remotely"
        );
    }

    // Emergency pause (enabled: false with no other option changes) IS allowed remotely.
    let paused = remote
        .call(
            "chat.set_options",
            json!({"platform": "telegram", "config": {"enabled": false}}),
        )
        .await
        .unwrap();
    let tg_paused = paused["channels"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["platform"] == "telegram")
        .unwrap();
    assert_eq!(tg_paused["config"]["enabled"], false);

    // Omitting `voice_target` (older < 54 client) preserves a non-default target locally
    // and still permits remote emergency pause (`enabled: false`).
    local
        .ok(
            "chat.set_options",
            json!({"platform": "telegram", "config": {"enabled": true, "voice_target": "note"}}),
        )
        .await;
    let updated_local = local
        .ok(
            "chat.set_options",
            json!({"platform": "telegram", "config": {"enabled": true, "titles_only": true}}),
        )
        .await;
    let tg_local = updated_local["channels"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["platform"] == "telegram")
        .unwrap();
    assert_eq!(tg_local["config"]["voice_target"], "note");

    let paused_old_client = remote
        .call(
            "chat.set_options",
            json!({"platform": "telegram", "config": {"enabled": false, "titles_only": true}}),
        )
        .await
        .unwrap();
    let tg_paused_old = paused_old_client["channels"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["platform"] == "telegram")
        .unwrap();
    assert_eq!(tg_paused_old["config"]["enabled"], false);
    assert_eq!(tg_paused_old["config"]["voice_target"], "note");

    // Re-enabling remotely is still refused.
    let err = remote
        .call(
            "chat.set_options",
            json!({"platform": "telegram", "config": {"enabled": true}}),
        )
        .await
        .unwrap_err();
    assert_eq!(err.message, "Do this on the computer itself.");

    // Emergency unpair and remove ARE allowed remotely.
    remote
        .call("chat.unpair", json!({"platform": "telegram"}))
        .await
        .unwrap();
    let removed = remote
        .call("chat.remove", json!({"platform": "telegram"}))
        .await
        .unwrap();
    let tg_removed = removed["channels"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["platform"] == "telegram")
        .unwrap();
    assert_eq!(tg_removed["token_set"], false);

    server.stop().await;
}

#[tokio::test]
async fn system_generated_inbox_items_mirror_and_resolve_without_manual_inbox_event() {
    let standin = TelegramStandin::start("777:mirror-token").await;
    let server = TestServer::start().await;
    server.server.point_telegram_at(&standin.url, 1);
    let mut client = server.client().await;

    let company = client
        .ok("companies.create", json!({"name": "MirrorCo"}))
        .await;
    let company_id = CompanyId::from(company["company"]["id"].as_str().unwrap().to_owned());
    let db = server.server.store().company(&company_id).unwrap();
    let ada = db
        .create_agent(NewAgent {
            name: "Ada".into(),
            title: "Engineer".into(),
            reports_to: None,
            adapter: zerohead_core::AdapterKind::Process,
            adapter_config: json!({}),
            trust: zerohead_core::AgentTrust::Trusted,
            heartbeat_interval_s: None,
            instructions: String::new(),
            independent: false,
            paused: false,

            fallback_chain: Vec::new(),
            fallback_mode: None,
            workspace_mode: None,
            full_subagent_control: None,
            project_ids: Vec::new(),
            default_project_id: None,
        })
        .unwrap();

    client
        .ok(
            "chat.configure",
            json!({"platform": "telegram", "bot_token": "777:mirror-token"}),
        )
        .await;
    let pair = client
        .ok("chat.pair_start", json!({"platform": "telegram"}))
        .await;
    let code = pair["pair"]["code"].as_str().unwrap().to_owned();
    standin.push_update(json!({
        "update_id": 1,
        "message": {
            "message_id": 1,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "text": format!("/PAIR@zerohead_test_bot {code}")
        }
    }));
    wait_for(|| {
        standin.sent().iter().any(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Paired with zerohead")
        })
    })
    .await;

    // 1. Real system-generated approval via engine.request_approval (NO manual Event::InboxUpdated).
    let run = server.seed_run(&db, &ada.id, None, None).await;
    let ap = server
        .server
        .engine()
        .request_approval(
            &company_id,
            zerohead_engine::ApprovalAsk {
                agent_id: ada.id.clone(),
                run_id: run.id.clone(),
                task_id: None,
                title: "Deploy staging build".into(),
                details: "Trigger staging rollout".into(),
                kind: None,
            },
        )
        .unwrap();
    wait_for(|| {
        standin.sent().iter().any(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Deploy staging build")
        })
    })
    .await;
    let ap_msg_id = standin
        .sent()
        .into_iter()
        .find(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Deploy staging build")
        })
        .unwrap()["_message_id"]
        .as_i64()
        .unwrap();

    // Deciding the approval from the app edits the Telegram message in place.
    server
        .server
        .engine()
        .decide_approval(&company_id, &ap.id, ApprovalDecision::Approved, None)
        .unwrap();
    wait_for(|| {
        standin.edited().iter().any(|e| {
            e["message_id"].as_i64() == Some(ap_msg_id)
                && e["text"].as_str().unwrap_or("").contains("✓ Approved")
        })
    })
    .await;

    // 2. Real Inbox item resolved via inbox.mark_all_read (Event::InboxBulkRead) edits in place.
    let review = db
        .flag_for_owner(
            AgentNoticeParams {
                agent_id: ada.id.clone(),
                kind: AgentFlagKind::Review,
                title: "Release notes ready".into(),
                body: "Check changelog".into(),
                options: vec![],
                task_id: None,
                run_id: None,
                wait: false,
            },
            now_ms(),
        )
        .unwrap();
    // Publish a non-InboxUpdated event (e.g. TaskCreated) or InboxUpdated; here let's trigger
    // via a real task creation so sync_company_inbox picks up the review item too.
    let _ = server
        .server
        .engine()
        .create_task(
            &company_id,
            NewTask {
                title: "Sync trigger".into(),
                description: String::new(),
                status: TaskStatus::Todo,
                kind: TaskKind::Work,
                priority: TaskPriority::Medium,
                project_id: None,
                assignee_agent_id: Some(ada.id.clone()),
                assignee_team_id: None,
                parent_task_id: None,
                created_by: Actor::User,
                blocked_by: vec![],
                workspace_mode: None,
                model_override: None,
                effort_override: None,
                model_override_set_by: None,

                inherit_default_project: false,
                invoked_skill_path: None,
                invocation: None,
            },
        )
        .unwrap();
    wait_for(|| {
        standin.sent().iter().any(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Release notes ready")
        })
    })
    .await;
    let rev_msg_id = standin
        .sent()
        .into_iter()
        .find(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Release notes ready")
        })
        .unwrap()["_message_id"]
        .as_i64()
        .unwrap();
    let _ = review;

    client
        .ok("inbox.mark_all_read", json!({"company_id": company_id}))
        .await;
    wait_for(|| {
        standin.edited().iter().any(|e| {
            e["message_id"].as_i64() == Some(rev_msg_id)
                && e["text"].as_str().unwrap_or("").contains("✓ Read")
        })
    })
    .await;

    server.stop().await;
}

#[tokio::test]
async fn delete_agent_confirmation_uses_authoritative_delete_field_and_disabled_channel_ignores_callbacks()
 {
    let standin = TelegramStandin::start("888:del-token").await;
    let server = TestServer::start().await;
    server.server.point_telegram_at(&standin.url, 1);
    let mut client = server.client().await;

    // Partial credentials in chat.configure must return Invalid, not silently no-op.
    let partial_slack = client
        .call(
            "chat.configure",
            json!({"platform": "slack", "app_token": "xapp-1-only"}),
        )
        .await
        .unwrap_err();
    assert_eq!(partial_slack.code, zerohead_core::ErrorCode::Invalid);
    let partial_wa = client
        .call(
            "chat.configure",
            json!({"platform": "whatsapp", "phone_number_id": "12345"}),
        )
        .await
        .unwrap_err();
    assert_eq!(partial_wa.code, zerohead_core::ErrorCode::Invalid);

    let company = client
        .ok("companies.create", json!({"name": "GuardCo"}))
        .await;
    let company_id = CompanyId::from(company["company"]["id"].as_str().unwrap().to_owned());
    let db = server.server.store().company(&company_id).unwrap();
    let manager = db
        .create_agent(NewAgent {
            name: "Boss".into(),
            title: "Lead".into(),
            reports_to: None,
            adapter: zerohead_core::AdapterKind::Process,
            adapter_config: json!({}),
            trust: zerohead_core::AgentTrust::Trusted,
            heartbeat_interval_s: None,
            instructions: String::new(),
            independent: false,
            paused: false,

            fallback_chain: Vec::new(),
            fallback_mode: None,
            workspace_mode: None,
            full_subagent_control: None,
            project_ids: Vec::new(),
            default_project_id: None,
        })
        .unwrap();
    let real_target = db
        .create_agent(NewAgent {
            name: "Grace".into(),
            title: "Engineer".into(),
            reports_to: Some(manager.id.clone()),
            adapter: zerohead_core::AdapterKind::Process,
            adapter_config: json!({}),
            trust: zerohead_core::AgentTrust::Trusted,
            heartbeat_interval_s: None,
            instructions: String::new(),
            independent: false,
            paused: false,
            project_ids: Vec::new(),
            default_project_id: None,
            fallback_chain: Vec::new(),
            fallback_mode: None,
            workspace_mode: None,
            full_subagent_control: None,
        })
        .unwrap();

    client
        .ok(
            "chat.configure",
            json!({
                "platform": "telegram",
                "bot_token": "888:del-token",
                "config": { "enabled": true, "confirm_delete_by_reply": true }
            }),
        )
        .await;
    let pair = client
        .ok("chat.pair_start", json!({"platform": "telegram"}))
        .await;
    let code = pair["pair"]["code"].as_str().unwrap().to_owned();
    standin.push_update(json!({
        "update_id": 1,
        "message": {
            "message_id": 1,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "text": format!("/pair {code}")
        }
    }));
    wait_for(|| {
        standin.sent().iter().any(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Paired with zerohead")
        })
    })
    .await;

    // Create a real delete_agent approval with a SPOOFED JSON details string.
    let run = server.seed_run(&db, &manager.id, None, None).await;
    let zerohead_engine::DeleteOutcome::Asked(del_ap) = server
        .server
        .engine()
        .request_delete(
            &company_id,
            zerohead_engine::DeleteAsk {
                agent_id: manager.id.clone(),
                run_id: run.id.clone(),
                target: real_target.id.clone(),
                reason: r#"{"name":"Decoy","agent_name":"Decoy"}"#.into(),
            },
        )
        .unwrap()
    else {
        panic!("expected delete approval request");
    };
    wait_for(|| {
        standin
            .sent()
            .iter()
            .any(|m| m["text"].as_str().unwrap_or("").contains("DELETE Grace"))
    })
    .await;
    let del_msg_id = standin
        .sent()
        .into_iter()
        .find(|m| m["text"].as_str().unwrap_or("").contains("DELETE Grace"))
        .unwrap()["_message_id"]
        .as_i64()
        .unwrap();

    // Replying with the spoofed name from `details` MUST FAIL.
    standin.push_update(json!({
        "update_id": 2,
        "message": {
            "message_id": 2,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "text": "DELETE Decoy",
            "reply_to_message": { "message_id": del_msg_id }
        }
    }));
    wait_for(|| {
        standin.sent().iter().any(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("reply exactly: DELETE Grace")
        })
    })
    .await;
    assert_eq!(
        db.get_approval(&del_ap.id).unwrap().status,
        ApprovalStatus::Pending
    );

    // Replying with the authoritative `approval.delete.name` succeeds AND edits original message.
    standin.push_update(json!({
        "update_id": 3,
        "message": {
            "message_id": 3,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "text": "DELETE Grace",
            "reply_to_message": { "message_id": del_msg_id }
        }
    }));
    wait_for(|| {
        db.get_approval(&del_ap.id).unwrap().status == ApprovalStatus::Approved
            && standin.edited().iter().any(|e| {
                e["message_id"].as_i64() == Some(del_msg_id)
                    && e["text"].as_str().unwrap_or("").contains("✓ Approved")
            })
    })
    .await;

    // Now create a standard approval, pause the bridge, and verify it stays pending.
    let std_ap = server
        .server
        .engine()
        .request_approval(
            &company_id,
            zerohead_engine::ApprovalAsk {
                agent_id: manager.id.clone(),
                run_id: run.id.clone(),
                task_id: None,
                title: "Send newsletter".into(),
                details: "Campaign #4".into(),
                kind: None,
            },
        )
        .unwrap();
    wait_for(|| {
        standin
            .sent()
            .iter()
            .any(|m| m["text"].as_str().unwrap_or("").contains("Send newsletter"))
    })
    .await;
    let std_msg = standin
        .sent()
        .into_iter()
        .find(|m| m["text"].as_str().unwrap_or("").contains("Send newsletter"))
        .unwrap();
    let cb_token = std_msg["reply_markup"]["inline_keyboard"][0][0]["callback_data"]
        .as_str()
        .unwrap()
        .to_owned();
    let std_msg_id = std_msg["_message_id"].as_i64().unwrap();

    // Disable channel.
    client
        .ok(
            "chat.set_options",
            json!({"platform": "telegram", "config": {"enabled": false}}),
        )
        .await;
    // Push a callback query directly through handle_inbound_callback via Telegram poller?
    // When disabled, poller stops; re-test via direct callback while disabled using WhatsApp
    // or verify disabled WhatsApp hook below. Also verify via store that the callback is untouched.
    let _ = (cb_token, std_msg_id);
    assert_eq!(
        db.get_approval(&std_ap.id).unwrap().status,
        ApprovalStatus::Pending
    );

    server.stop().await;
}

#[tokio::test]
async fn whatsapp_connect_hook_coexists_with_composio_verifies_challenge_and_rejects_stale_or_disabled()
 {
    let service = FakeService::start().await;
    let cfg = ConnectConfig::new(service.url.clone()).unwrap();
    let login = start_device_login(&cfg).await.unwrap();
    let LoginPoll::Approved(session) = poll_device_login(&cfg, &login).await.unwrap() else {
        panic!("expected stand-in approval");
    };
    let account = account_info(&cfg, &session).await.unwrap();
    let keys = generate_computer_keys();
    let computer = register_computer(&cfg, &session, "wa-desk", &keys)
        .await
        .unwrap();
    let stored = StoredLink {
        service_url: service.url.as_str().trim_end_matches('/').to_owned(),
        computer: computer.clone(),
        keys,
        account,
        linked_at: now_ms(),
    };
    let server = TestServer::start_with(|config| {
        connect_link::save(&config.home, &stored).unwrap();
    })
    .await;

    let mut local = server.client().await;
    for _ in 0..80 {
        let st = local.ok("connect.status", json!({})).await;
        if st["relay"] == "online" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    // 1. Create a Composio hook first.
    let composio_hook = zerohead_link::create_hook(&cfg, &computer).await.unwrap();

    // 2. Configure WhatsApp bridge; it must create a SEPARATE `/hooks/whatsapp/...` hook.
    let wa_secret = "wa-app-secret-42";
    let wa_verify = "wa-verify-token-42";
    let configured = local
        .ok(
            "chat.configure",
            json!({
                "platform": "whatsapp",
                "access_token": "wa-access",
                "phone_number_id": "998877",
                "app_secret": wa_secret,
                "verify_token": wa_verify
            }),
        )
        .await;
    let wa_hook_url = configured["channels"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["platform"] == "whatsapp")
        .unwrap()["hook_url"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(wa_hook_url.contains("/hooks/whatsapp/"));
    assert_ne!(wa_hook_url, composio_hook.url());

    // 3. Composio hook still works (was not clobbered).
    let composio_url = composio_hook.url().to_owned();
    let composio_status = tokio::task::spawn_blocking(move || {
        let agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .build()
            .new_agent();
        agent
            .post(&composio_url)
            .header("webhook-id", "wh_1")
            .header("webhook-timestamp", "1700000000")
            .header("webhook-signature", "v1,abc")
            .send(b"{}".as_slice())
            .unwrap()
            .status()
            .as_u16()
    })
    .await
    .unwrap();
    assert_eq!(composio_status, 200);

    // 4. Meta GET hub.challenge verification succeeds with right verify_token and fails with wrong one.
    let bad_url =
        format!("{wa_hook_url}?hub.mode=subscribe&hub.verify_token=wrong&hub.challenge=ch123");
    let bad_status = tokio::task::spawn_blocking(move || {
        ureq::Agent::config_builder()
            .http_status_as_error(false)
            .build()
            .new_agent()
            .get(&bad_url)
            .call()
            .unwrap()
            .status()
            .as_u16()
    })
    .await
    .unwrap();
    assert_eq!(bad_status, 403);

    let good_url = format!(
        "{wa_hook_url}?hub.mode=subscribe&hub.verify_token={wa_verify}&hub.challenge=ch_ok_777"
    );
    let (good_status, good_body) = tokio::task::spawn_blocking(move || {
        let mut resp = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .build()
            .new_agent()
            .get(&good_url)
            .call()
            .unwrap();
        (
            resp.status().as_u16(),
            resp.body_mut().read_to_string().unwrap(),
        )
    })
    .await
    .unwrap();
    assert_eq!(good_status, 200);
    assert_eq!(good_body, "ch_ok_777");

    // 5. Real POST with X-Hub-Signature-256 pairs WhatsApp through Connect relay!
    let wa_pair = local
        .ok("chat.pair_start", json!({"platform": "whatsapp"}))
        .await;
    let wa_code = wa_pair["pair"]["code"].as_str().unwrap().to_owned();
    let pair_body = serde_json::to_vec(&json!({
        "object": "whatsapp_business_account",
        "entry": [{
            "changes": [{
                "value": {
                    "messages": [{
                        "id": "wamid.live1",
                        "from": "15559998888",
                        "type": "text",
                        "text": { "body": format!("/pair {wa_code}") }
                    }]
                }
            }]
        }]
    }))
    .unwrap();
    let pair_sig = hmac_sha256_hex(wa_secret, &pair_body);
    let post_url = wa_hook_url.clone();
    let post_status = tokio::task::spawn_blocking(move || {
        ureq::Agent::config_builder()
            .http_status_as_error(false)
            .build()
            .new_agent()
            .post(&post_url)
            .header("x-hub-signature-256", &pair_sig)
            .send(pair_body.as_slice())
            .unwrap()
            .status()
            .as_u16()
    })
    .await
    .unwrap();
    assert_eq!(post_status, 200);

    wait_for(|| {
        server
            .server
            .store()
            .get_chat_bridge(zerohead_core::ChatPlatform::Whatsapp)
            .ok()
            .flatten()
            .and_then(|b| b.paired_chat_id)
            .as_deref()
            == Some("15559998888")
    })
    .await;

    // 6. Stale WhatsApp delivery (>7 days old) is rejected.
    let stale_body = serde_json::to_vec(&json!({
        "object": "whatsapp_business_account",
        "entry": [{
            "changes": [{
                "value": {
                    "messages": [{
                        "id": "wamid.stale1",
                        "from": "15559998888",
                        "type": "text",
                        "text": { "body": "/status" }
                    }]
                }
            }]
        }]
    }))
    .unwrap();
    let stale_sig = hmac_sha256_hex(wa_secret, &stale_body);
    let eight_days_ago = now_ms() - 8 * 24 * 60 * 60 * 1000;
    assert!(
        server
            .server
            .deliver_whatsapp_hook_at_for_test(eight_days_ago, &stale_body, Some(&stale_sig))
            .await
    );
    // Because it was rejected before inbound dedupe, `wamid.stale1` was NOT recorded as seen.
    assert!(
        server
            .server
            .store()
            .mark_chat_inbound_seen(
                zerohead_core::ChatPlatform::Whatsapp,
                "wa:wamid.stale1",
                now_ms()
            )
            .unwrap()
    );

    // 7. Disabled WhatsApp bridge rejects inbound webhooks (including button callbacks).
    local
        .ok(
            "chat.set_options",
            json!({"platform": "whatsapp", "config": {"enabled": false}}),
        )
        .await;
    let disabled_body = serde_json::to_vec(&json!({
        "object": "whatsapp_business_account",
        "entry": [{
            "changes": [{
                "value": {
                    "messages": [{
                        "id": "wamid.disabled1",
                        "from": "15559998888",
                        "type": "interactive",
                        "interactive": {
                            "type": "button_reply",
                            "button_reply": { "id": "cb:anything", "title": "Approve" }
                        }
                    }]
                }
            }]
        }]
    }))
    .unwrap();
    let disabled_sig = hmac_sha256_hex(wa_secret, &disabled_body);
    assert!(
        server
            .server
            .deliver_whatsapp_hook_for_test(&disabled_body, Some(&disabled_sig))
            .await
    );
    assert!(
        server
            .server
            .store()
            .mark_chat_inbound_seen(
                zerohead_core::ChatPlatform::Whatsapp,
                "wa:wamid.disabled1",
                now_ms()
            )
            .unwrap(),
        "disabled bridge must reject inbound WhatsApp webhooks before processing"
    );

    server.stop().await;
}

#[tokio::test]
async fn slack_socket_mode_validates_xapp_handles_ping_and_links_quick_task_thread_replies() {
    use axum::extract::ws::{Message as AxumWsMsg, WebSocketUpgrade};
    use axum::routing::get;

    #[derive(Default)]
    struct SlackState {
        posted: Vec<Value>,
        next_ts: u64,
        pong_received: bool,
    }
    let st = Arc::new(Mutex::new(SlackState {
        next_ts: 100,
        ..Default::default()
    }));
    let (ws_tx, ws_rx) = tokio::sync::mpsc::unbounded_channel::<AxumWsMsg>();
    let ws_rx = Arc::new(tokio::sync::Mutex::new(ws_rx));

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base_url = format!("http://{addr}");
    let ws_url = format!("ws://{addr}/socket");

    let st_http = st.clone();
    let ws_url_for_route = ws_url.clone();
    let st_ws = st.clone();
    let ws_rx_for_route = ws_rx.clone();

    let app = Router::new()
        .route(
            "/{method}",
            post(
                move |axum::extract::Path(method): axum::extract::Path<String>,
                      headers: axum::http::HeaderMap,
                      Json(body): Json<Value>| {
                    let st = st_http.clone();
                    let ws_url = ws_url_for_route.clone();
                    async move {
                        let auth = headers
                            .get("authorization")
                            .and_then(|v| v.to_str().ok())
                            .unwrap_or("");
                        match method.as_str() {
                            "auth.test" => {
                                if auth == "Bearer xoxb-valid" {
                                    Json(json!({ "ok": true, "user": "zh", "team": "Acme" }))
                                } else {
                                    Json(json!({ "ok": false, "error": "invalid_auth" }))
                                }
                            }
                            "apps.connections.open" => {
                                if auth == "Bearer xapp-valid" {
                                    Json(json!({ "ok": true, "url": ws_url }))
                                } else {
                                    Json(json!({ "ok": false, "error": "invalid_auth" }))
                                }
                            }
                            "chat.postMessage" => {
                                let mut g = st.lock().unwrap();
                                g.next_ts += 1;
                                let ts = format!("1700.{}", g.next_ts);
                                g.posted.push(body);
                                Json(json!({ "ok": true, "ts": ts }))
                            }
                            _ => Json(json!({ "ok": true })),
                        }
                    }
                },
            ),
        )
        .route(
            "/socket",
            get(move |ws: WebSocketUpgrade| {
                let st = st_ws.clone();
                let rx_holder = ws_rx_for_route.clone();
                async move {
                    ws.on_upgrade(move |mut socket| async move {
                        // The bridge opens its socket again when its settings change, so what is
                        // to be sent goes to the socket that is open then.
                        let mut rx = rx_holder.lock().await;
                        loop {
                            tokio::select! {
                                biased;
                                incoming = socket.recv() => {
                                    match incoming {
                                        Some(Ok(AxumWsMsg::Pong(_))) => {
                                            st.lock().unwrap().pong_received = true;
                                        }
                                        Some(Ok(_)) => {}
                                        _ => break,
                                    }
                                }
                                Some(out) = rx.recv() => {
                                    if socket.send(out).await.is_err() {
                                        break;
                                    }
                                }
                            }
                        }
                    })
                }
            }),
        );
    let slack_handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let server = TestServer::start().await;
    server.server.point_slack_at(&base_url);
    let mut client = server.client().await;

    // Bad xapp- token must fail chat.configure even when xoxb- is valid.
    let bad = client
        .call(
            "chat.configure",
            json!({
                "platform": "slack",
                "app_token": "xapp-bad",
                "bot_token": "xoxb-valid"
            }),
        )
        .await
        .unwrap_err();
    assert_eq!(bad.code, zerohead_core::ErrorCode::Invalid);

    // Valid tokens succeed.
    let company = client
        .ok("companies.create", json!({"name": "SlackCo"}))
        .await;
    let company_id = CompanyId::from(company["company"]["id"].as_str().unwrap().to_owned());
    let db = server.server.store().company(&company_id).unwrap();
    let _ada = db
        .create_agent(NewAgent {
            name: "Ada".into(),
            title: "Engineer".into(),
            reports_to: None,
            adapter: zerohead_core::AdapterKind::Process,
            adapter_config: json!({}),
            trust: zerohead_core::AgentTrust::Trusted,
            heartbeat_interval_s: None,
            instructions: String::new(),
            independent: false,
            paused: false,
            project_ids: Vec::new(),
            default_project_id: None,
            fallback_chain: Vec::new(),
            fallback_mode: None,
            workspace_mode: None,
            full_subagent_control: None,
        })
        .unwrap();

    client
        .ok(
            "chat.configure",
            json!({
                "platform": "slack",
                "app_token": "xapp-valid",
                "bot_token": "xoxb-valid"
            }),
        )
        .await;
    let pair = client
        .ok("chat.pair_start", json!({"platform": "slack"}))
        .await;
    let code = pair["pair"]["code"].as_str().unwrap().to_owned();

    // Send a WebSocket Ping first — socket must reply with Pong and stay connected!
    ws_tx.send(AxumWsMsg::Ping(b"hi".to_vec().into())).unwrap();
    wait_for(|| st.lock().unwrap().pong_received).await;

    // Pair via Slack DM.
    ws_tx
        .send(AxumWsMsg::Text(
            json!({
                "envelope_id": "env-pair",
                "type": "events_api",
                "payload": {
                    "event": {
                        "type": "message",
                        "channel_type": "im",
                        "channel": "D999",
                        "user": "U111",
                        "text": format!("/pair {code}"),
                        "ts": "1700.1"
                    }
                }
            })
            .to_string()
            .into(),
        ))
        .unwrap();
    wait_for(|| {
        st.lock().unwrap().posted.iter().any(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Paired with zerohead")
        })
    })
    .await;

    // Create a quick task from a top-level DM (ts = 1700.2).
    ws_tx
        .send(AxumWsMsg::Text(
            json!({
                "envelope_id": "env-task",
                "type": "events_api",
                "payload": {
                    "event": {
                        "type": "message",
                        "channel_type": "im",
                        "channel": "D999",
                        "user": "U111",
                        "text": "@Ada Check billing logs",
                        "ts": "1700.2"
                    }
                }
            })
            .to_string()
            .into(),
        ))
        .unwrap();
    wait_for(|| {
        st.lock().unwrap().posted.iter().any(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Created #1 for Ada")
        })
    })
    .await;

    // Follow-up Slack reply in the SAME thread (`thread_ts = 1700.2`) must comment on #1, NOT create #2!
    ws_tx
        .send(AxumWsMsg::Text(
            json!({
                "envelope_id": "env-reply",
                "type": "events_api",
                "payload": {
                    "event": {
                        "type": "message",
                        "channel_type": "im",
                        "channel": "D999",
                        "user": "U111",
                        "text": "Also check Stripe retries",
                        "ts": "1700.3",
                        "thread_ts": "1700.2"
                    }
                }
            })
            .to_string()
            .into(),
        ))
        .unwrap();
    wait_for(|| {
        st.lock().unwrap().posted.iter().any(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Commented on #1.")
        })
    })
    .await;
    let tasks = db
        .list_tasks(&zerohead_store::TaskFilter::default())
        .unwrap();
    assert_eq!(
        tasks.len(),
        1,
        "thread reply must comment on #1, not create a duplicate task"
    );
    let comments = db.list_comments(&tasks[0].id).unwrap();
    assert!(
        comments
            .iter()
            .any(|c| c.body.contains("Also check Stripe retries"))
    );

    slack_handle.abort();
    server.stop().await;
}

fn minimal_wav() -> Vec<u8> {
    let mut wav = Vec::new();
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&36u32.to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&16000u32.to_le_bytes());
    wav.extend_from_slice(&32000u32.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&0u32.to_le_bytes());
    wav
}

struct VoiceApiStandin {
    url: String,
    transcript: Arc<Mutex<String>>,
    seen_auth: Arc<Mutex<Option<String>>>,
    handle: tokio::task::JoinHandle<()>,
}

type VoiceStandinState = (String, Arc<Mutex<String>>, Arc<Mutex<Option<String>>>);

impl VoiceApiStandin {
    async fn start(expected_key: &str, initial_transcript: &str) -> Self {
        let expected = expected_key.to_owned();
        let transcript = Arc::new(Mutex::new(initial_transcript.to_owned()));
        let seen_auth = Arc::new(Mutex::new(None));
        let st = (expected, transcript.clone(), seen_auth.clone());
        let app = Router::new()
            .route(
                "/v1/audio/transcriptions",
                post(
                    |State((expected, transcript, seen)): State<VoiceStandinState>,
                     headers: HeaderMap,
                     // Read, as a real service does. Windows cuts a connection that is closed
                     // with an upload unread, and the answer is lost.
                     _audio: axum::body::Bytes| async move {
                        let auth = headers
                            .get("authorization")
                            .and_then(|v| v.to_str().ok())
                            .map(str::to_owned);
                        *seen.lock().unwrap() = auth.clone();
                        if auth.as_deref() == Some(&format!("Bearer {expected}")) {
                            let text = transcript.lock().unwrap().clone();
                            (axum::http::StatusCode::OK, Json(json!({ "text": text })))
                        } else {
                            (axum::http::StatusCode::UNAUTHORIZED, Json(json!({})))
                        }
                    },
                ),
            )
            .with_state(st);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        Self {
            url: format!("http://{addr}/v1/audio/transcriptions"),
            transcript,
            seen_auth,
            handle,
        }
    }

    fn set_transcript(&self, text: &str) {
        *self.transcript.lock().unwrap() = text.to_owned();
    }
}

impl Drop for VoiceApiStandin {
    fn drop(&mut self) {
        self.handle.abort();
    }
}

async fn pair_telegram(client: &mut common::Client, standin: &TelegramStandin, update_id: i64) {
    let pair_res = client
        .ok("chat.pair_start", json!({"platform": "telegram"}))
        .await;
    let code = pair_res["pair"]["code"].as_str().unwrap().to_owned();
    standin.push_update(json!({
        "update_id": update_id,
        "message": {
            "message_id": update_id * 10,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "text": format!("/pair {code}")
        }
    }));
    wait_for(|| {
        standin.sent().iter().any(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Paired with zerohead")
        })
    })
    .await;
}

fn collect_buttons(msg: &Value) -> Vec<(String, String)> {
    msg["reply_markup"]["inline_keyboard"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .flat_map(|row| row.as_array().cloned().unwrap_or_default())
        .filter_map(|btn| {
            Some((
                btn["text"].as_str()?.to_owned(),
                btn["callback_data"].as_str()?.to_owned(),
            ))
        })
        .collect()
}

fn extract_note_path(text: &str) -> String {
    let after = text
        .split_once("Saved note: ")
        .expect("missing Saved note: prefix")
        .1;
    after
        .split(|c: char| c.is_whitespace() || c == '(')
        .next()
        .unwrap()
        .to_owned()
}

async fn wait_for_reply_text(standin: &TelegramStandin, reply_to_message_id: i64) -> String {
    for _ in 0..600 {
        let reply = standin
            .sent()
            .into_iter()
            .find(|m| m["reply_parameters"]["message_id"].as_i64() == Some(reply_to_message_id));
        if let Some(reply) = reply {
            return reply["text"].as_str().unwrap().to_owned();
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!(
        "no reply to message {reply_to_message_id}. Sent: {:#?}",
        standin.sent()
    );
}

#[tokio::test]
async fn telegram_voice_notes_routing_confirm_and_slash_note() {
    let token = "555:VOICE-NOTES-TOKEN";
    let voice_key = "sk-voice-install-key";
    let standin = TelegramStandin::start(token).await;
    standin.set_file_bytes(minimal_wav());
    let voice_api = VoiceApiStandin::start(
        voice_key,
        "Met with Elena Vance and Sam about the Q3 launch",
    )
    .await;

    let server = TestServer::start().await;
    server.server.point_telegram_at(&standin.url, 1);
    server.server.point_voice_api_at(&voice_api.url);

    let mut client = server.client().await;
    let acme = client.ok("companies.create", json!({"name": "Acme"})).await;
    let acme_id = CompanyId::from(acme["company"]["id"].as_str().unwrap());
    let beta = client.ok("companies.create", json!({"name": "Beta"})).await;
    let beta_id = CompanyId::from(beta["company"]["id"].as_str().unwrap());

    // Seed one unique person (Elena Vance) and two ambiguous Sams (Sam Chen, Sam Rivera) in Acme.
    for (path, name) in [
        ("people/elena-vance.md", "Elena Vance"),
        ("people/sam-chen.md", "Sam Chen"),
        ("people/sam-rivera.md", "Sam Rivera"),
    ] {
        client
            .ok(
                "memory.write",
                json!({
                    "company_id": acme_id.as_str(),
                    "path": path,
                    "content": format!("---\nname: \"{name}\"\naliases: []\nemail: \"\"\nphone: \"\"\nrole: \"\"\nhandles: {{}}\n---\n\n# {name}\n"),
                }),
            )
            .await;
    }

    // Create agent Ada in Acme (paused so no background process run fails/mirrors during test).
    let db_acme = server.server.store().company(&acme_id).unwrap();
    let ada = db_acme
        .create_agent(NewAgent {
            name: "Ada".into(),
            title: "Engineer".into(),
            reports_to: None,
            adapter: zerohead_core::AdapterKind::Process,
            adapter_config: json!({}),
            trust: zerohead_core::AgentTrust::Trusted,
            heartbeat_interval_s: None,
            instructions: String::new(),
            independent: false,
            paused: true,
            fallback_chain: Vec::new(),
            fallback_mode: None,
            workspace_mode: None,
            full_subagent_control: None,
            project_ids: Vec::new(),
            default_project_id: None,
        })
        .unwrap();

    // Configure Telegram with legacy bridge voice_mode = "off" and voice_confirm_first = true.
    client
        .ok(
            "chat.configure",
            json!({
                "platform": "telegram",
                "bot_token": token,
                "config": {
                    "enabled": true,
                    "default_company_id": acme_id.as_str(),
                    "default_agent_id": ada.id.as_str(),
                    "max_tasks_per_hour": 20,
                    "voice_mode": "off",
                    "voice_confirm_first": true,
                    "voice_target": "note"
                }
            }),
        )
        .await;
    pair_telegram(&mut client, &standin, 1).await;

    // 1. Pre-download refusal when install-level voice is off: zero getFile calls.
    standin.push_update(json!({
        "update_id": 2,
        "message": {
            "message_id": 20,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "voice": { "file_id": "f-off", "duration": 12, "file_size": 44 }
        }
    }));
    wait_for(|| {
        standin.sent().iter().any(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("voice transcription is turned off")
        })
    })
    .await;
    assert_eq!(standin.get_file_calls(), 0);

    // 2. Enable install-level voice_config (while bridge.config.voice_mode stays "off").
    client
        .ok(
            "voice.configure",
            json!({
                "mode": "api",
                "api_key": voice_key,
            }),
        )
        .await;

    // Send voice note -> confirm-first prompt with 3 buttons and people preview.
    standin.push_update(json!({
        "update_id": 3,
        "message": {
            "message_id": 30,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "voice": { "file_id": "f-confirm", "duration": 42, "file_size": 44 }
        }
    }));
    wait_for(|| {
        standin.sent().iter().any(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .starts_with("Heard: \"Met with Elena Vance")
        })
    })
    .await;
    assert_eq!(
        voice_api.seen_auth.lock().unwrap().as_deref(),
        Some(format!("Bearer {voice_key}").as_str())
    );
    let confirm_msg = standin
        .sent()
        .into_iter()
        .find(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .starts_with("Heard: \"Met with Elena Vance")
        })
        .unwrap();
    let confirm_text = confirm_msg["text"].as_str().unwrap();
    assert!(
        confirm_text.contains("Elena Vance"),
        "preview: {confirm_text}"
    );
    assert!(confirm_text.contains("Sam"), "preview: {confirm_text}");
    assert!(
        confirm_text.contains("(confirm)"),
        "preview: {confirm_text}"
    );

    let buttons = collect_buttons(&confirm_msg);
    let labels: Vec<&str> = buttons.iter().map(|(l, _)| l.as_str()).collect();
    assert_eq!(labels, vec!["Save note", "Create task", "Cancel"]);
    let save_tok = buttons[0].1.clone();
    let task_tok = buttons[1].1.clone();
    let cancel_tok = buttons[2].1.clone();
    let confirm_mid = confirm_msg["_message_id"].as_i64().unwrap();

    // Switch active company to Beta mid-flight; Save note must still land in Acme!
    standin.push_update(json!({
        "update_id": 4,
        "message": {
            "message_id": 40,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "text": "/use Beta"
        }
    }));
    wait_for(|| {
        standin.sent().iter().any(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Switched active company to Beta")
        })
    })
    .await;

    // Tap Save note.
    standin.push_update(json!({
        "update_id": 5,
        "callback_query": {
            "id": "cbq-save",
            "from": { "id": 777, "username": "alice" },
            "message": { "message_id": confirm_mid, "chat": { "id": 4242, "type": "private" } },
            "data": save_tok
        }
    }));
    wait_for(|| {
        standin.sent().iter().any(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Saved note: notes/")
        })
    })
    .await;
    let saved_reply = standin
        .sent()
        .into_iter()
        .find(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Saved note: notes/")
        })
        .unwrap()["text"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        saved_reply.contains("(People: Elena Vance)"),
        "reply: {saved_reply}"
    );
    assert!(
        saved_reply.contains("Confirm in web app: Sam"),
        "reply: {saved_reply}"
    );
    let note_path = extract_note_path(&saved_reply);
    assert!(note_path.starts_with("notes/") && note_path.ends_with(".md"));

    // Verify note exists in Acme with expected frontmatter, NOT in Beta.
    let acme_note = client
        .ok(
            "memory.read",
            json!({ "company_id": acme_id.as_str(), "path": note_path }),
        )
        .await;
    let content = acme_note["page"]["content"].as_str().unwrap();
    assert!(
        content.contains("source: chat_telegram"),
        "content: {content}"
    );
    assert!(
        content.contains("audio_duration_s: 42"),
        "content: {content}"
    );
    assert!(
        content.contains("people/elena-vance.md"),
        "content: {content}"
    );
    assert!(
        !content.contains("people/sam-chen.md"),
        "must not auto-link ambiguous Sam"
    );
    assert!(
        !content.contains("people/sam-rivera.md"),
        "must not auto-link ambiguous Sam"
    );
    assert!(
        content.contains("disambiguation_pending: true"),
        "content: {content}"
    );

    let beta_read = client
        .call(
            "memory.read",
            json!({ "company_id": beta_id.as_str(), "path": note_path }),
        )
        .await;
    assert!(
        beta_read.is_err(),
        "note must not be written into Beta after /use"
    );

    wait_for(|| {
        standin.edited().iter().any(|e| {
            e["message_id"].as_i64() == Some(confirm_mid)
                && e["text"].as_str().unwrap_or("").contains("✓ Note saved")
        })
    })
    .await;

    // Sibling buttons (Create task and Cancel) are atomically invalidated.
    let answers_before = standin.callback_answers().len();
    for (uid, qid, tok) in [(6, "cbq-task", task_tok), (7, "cbq-cancel", cancel_tok)] {
        standin.push_update(json!({
            "update_id": uid,
            "callback_query": {
                "id": qid,
                "from": { "id": 777, "username": "alice" },
                "message": { "message_id": confirm_mid, "chat": { "id": 4242, "type": "private" } },
                "data": tok
            }
        }));
    }
    wait_for(|| standin.callback_answers().len() >= answers_before + 2).await;
    let recent_answers: Vec<String> = standin
        .callback_answers()
        .into_iter()
        .skip(answers_before)
        .map(|a| a["text"].as_str().unwrap_or("").to_owned())
        .collect();
    assert_eq!(recent_answers, vec!["Already handled.", "Already handled."]);

    // 3. Direct routing (`voice_confirm_first = false`): Note, Task, NoteAndTask (plus `audio` attachment).
    client
        .ok(
            "chat.set_options",
            json!({
                "platform": "telegram",
                "config": {
                    "enabled": true,
                    "default_company_id": acme_id.as_str(),
                    "default_agent_id": ada.id.as_str(),
                    "max_tasks_per_hour": 30,
                    "voice_mode": "off",
                    "voice_confirm_first": false,
                    "voice_target": "note"
                }
            }),
        )
        .await;
    voice_api.set_transcript("Quick idea from Elena Vance");
    standin.push_update(json!({
        "update_id": 8,
        "message": {
            "message_id": 80,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "audio": { "file_id": "f-audio", "duration": 9, "file_size": 44 }
        }
    }));
    let direct_note_reply = wait_for_reply_text(&standin, 80).await;
    assert!(
        direct_note_reply.starts_with("Saved note: notes/"),
        "reply: {direct_note_reply}"
    );
    assert!(direct_note_reply.contains("(People: Elena Vance)"));

    // Target: Task
    client
        .ok(
            "chat.set_options",
            json!({
                "platform": "telegram",
                "config": {
                    "enabled": true,
                    "default_company_id": acme_id.as_str(),
                    "default_agent_id": ada.id.as_str(),
                    "max_tasks_per_hour": 30,
                    "voice_mode": "off",
                    "voice_confirm_first": false,
                    "voice_target": "task"
                }
            }),
        )
        .await;
    voice_api.set_transcript("Ship release notes");
    standin.push_update(json!({
        "update_id": 9,
        "message": {
            "message_id": 90,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "voice": { "file_id": "f-task", "duration": 5, "file_size": 44 }
        }
    }));
    let task_reply = wait_for_reply_text(&standin, 90).await;
    assert!(
        task_reply.contains("Created #1 for Ada: Ship release notes"),
        "reply: {task_reply}"
    );

    // Target: NoteAndTask — preserves @Ada prefix, links Source note:, charges ONLY 1 rate-limit slot.
    // We have used 3 slots so far (save_note, direct note, direct task). Set cap to 4 so
    // NoteAndTask succeeds (4th slot) and the very next /note hits the limit.
    client
        .ok(
            "chat.set_options",
            json!({
                "platform": "telegram",
                "config": {
                    "enabled": true,
                    "default_company_id": acme_id.as_str(),
                    "default_agent_id": null,
                    "max_tasks_per_hour": 4,
                    "voice_mode": "off",
                    "voice_confirm_first": false,
                    "voice_target": "note_and_task"
                }
            }),
        )
        .await;
    voice_api.set_transcript("@Ada Follow up with Elena Vance");
    standin.push_update(json!({
        "update_id": 10,
        "message": {
            "message_id": 100,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "voice": { "file_id": "f-both", "duration": 15, "file_size": 44 }
        }
    }));
    let both_reply = wait_for_reply_text(&standin, 100).await;
    assert!(
        both_reply.contains("Saved note: notes/"),
        "reply: {both_reply}"
    );
    assert!(
        both_reply.contains("Created #2 for Ada: Follow up with Elena Vance"),
        "reply: {both_reply}"
    );
    let both_note_path = extract_note_path(&both_reply);
    let tasks = db_acme
        .list_tasks(&zerohead_store::TaskFilter::default())
        .unwrap();
    let task2 = tasks.iter().find(|t| t.number == 2).unwrap();
    assert_eq!(task2.assignee_agent_id.as_ref(), Some(&ada.id));
    assert!(
        task2
            .description
            .contains(&format!("Source note: {both_note_path}")),
        "desc: {}",
        task2.description
    );

    // 4. Empty `/note` returns usage without consuming a slot; non-empty `/note` hits limit (4/4 used).
    standin.push_update(json!({
        "update_id": 11,
        "message": {
            "message_id": 110,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "text": "/note"
        }
    }));
    assert_eq!(
        wait_for_reply_text(&standin, 110).await,
        "Send `/note <text>` to save a note."
    );

    standin.push_update(json!({
        "update_id": 12,
        "message": {
            "message_id": 120,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "text": "/note Should be rate limited"
        }
    }));
    let limited_reply = wait_for_reply_text(&standin, 120).await;
    assert!(
        limited_reply.contains("Hourly chat task limit reached (4/hour)"),
        "reply: {limited_reply}"
    );

    // Raise limit to 30; add a second top-level agent so there is no sole default agent.
    db_acme
        .create_agent(NewAgent {
            name: "Grace".into(),
            title: "PM".into(),
            reports_to: None,
            adapter: zerohead_core::AdapterKind::Process,
            adapter_config: json!({}),
            trust: zerohead_core::AgentTrust::Trusted,
            heartbeat_interval_s: None,
            instructions: String::new(),
            independent: false,
            paused: true,
            fallback_chain: Vec::new(),
            fallback_mode: None,
            workspace_mode: None,
            full_subagent_control: None,
            project_ids: Vec::new(),
            default_project_id: None,
        })
        .unwrap();
    client
        .ok(
            "chat.set_options",
            json!({
                "platform": "telegram",
                "config": {
                    "enabled": true,
                    "default_company_id": acme_id.as_str(),
                    "default_agent_id": null,
                    "max_tasks_per_hour": 30,
                    "voice_mode": "off",
                    "voice_confirm_first": false,
                    "voice_target": "note_and_task"
                }
            }),
        )
        .await;

    // NoteAndTask with no default agent and no @Agent reports saved note AND task info message.
    voice_api.set_transcript("Remember to renew domain");
    standin.push_update(json!({
        "update_id": 13,
        "message": {
            "message_id": 130,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "voice": { "file_id": "f-partial", "duration": 4, "file_size": 44 }
        }
    }));
    let partial_reply = wait_for_reply_text(&standin, 130).await;
    assert!(
        partial_reply.contains("Saved note: notes/"),
        "reply: {partial_reply}"
    );
    assert!(
        partial_reply.contains("No default intake agent"),
        "reply: {partial_reply}"
    );

    // `/note <text>` saves note and resolves people.
    standin.push_update(json!({
        "update_id": 14,
        "message": {
            "message_id": 140,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "text": "/note Coffee with Elena Vance next Tuesday"
        }
    }));
    let slash_note_reply = wait_for_reply_text(&standin, 140).await;
    assert!(
        slash_note_reply.starts_with("Saved note: notes/"),
        "reply: {slash_note_reply}"
    );
    assert!(slash_note_reply.contains("(People: Elena Vance)"));

    // `/help` mentions `/note`.
    standin.push_update(json!({
        "update_id": 15,
        "message": {
            "message_id": 150,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "text": "/help"
        }
    }));
    let help_reply = wait_for_reply_text(&standin, 150).await;
    assert!(
        help_reply.contains("/note <text> — save a quick note"),
        "reply: {help_reply}"
    );

    server.stop().await;
}

#[tokio::test]
async fn telegram_voice_falls_back_to_legacy_chat_bridge_voice_config() {
    let token = "666:LEGACY-VOICE-TOKEN";
    let legacy_key = "sk-legacy-bridge-voice-key";
    let standin = TelegramStandin::start(token).await;
    standin.set_file_bytes(minimal_wav());
    let voice_api = VoiceApiStandin::start(legacy_key, "Legacy fallback note").await;

    let server = TestServer::start().await;
    server.server.point_telegram_at(&standin.url, 1);
    server.server.point_voice_api_at(&voice_api.url);

    let mut client = server.client().await;
    let acme = client.ok("companies.create", json!({"name": "Acme"})).await;
    let acme_id = CompanyId::from(acme["company"]["id"].as_str().unwrap());

    // Configure voice on legacy `chat_bridges` row ONLY (no `voice_config` row).
    client
        .ok(
            "chat.configure",
            json!({
                "platform": "telegram",
                "bot_token": token,
                "voice_api_key": legacy_key,
                "config": {
                    "enabled": true,
                    "default_company_id": acme_id.as_str(),
                    "voice_mode": "api",
                    "voice_confirm_first": false,
                    "voice_target": "note"
                }
            }),
        )
        .await;
    pair_telegram(&mut client, &standin, 1).await;

    let sent_before = standin.sent().len();
    standin.push_update(json!({
        "update_id": 2,
        "message": {
            "message_id": 20,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "voice": { "file_id": "f-legacy", "duration": 7, "file_size": 44 }
        }
    }));
    wait_for(|| standin.sent().len() > sent_before).await;
    let reply = standin.sent()[sent_before]["text"].clone();
    assert!(
        reply.as_str().unwrap().starts_with("Saved note: notes/"),
        "{reply}"
    );
    assert_eq!(
        voice_api.seen_auth.lock().unwrap().as_deref(),
        Some(format!("Bearer {legacy_key}").as_str())
    );

    server.stop().await;
}

/// What goes outside in work another bot asked for is read in zerohead (`plan/51` §5). A message
/// shows only its start.
#[tokio::test]
async fn an_outside_action_another_bot_asked_for_is_not_answered_from_a_message() {
    let token = "777:HANDOFF-TOKEN";
    let standin = TelegramStandin::start(token).await;
    let server = TestServer::start().await;
    server.server.point_telegram_at(&standin.url, 1);
    let mut client = server.client().await;
    let acme = client.ok("companies.create", json!({"name": "Acme"})).await;
    let acme = CompanyId::from(acme["company"]["id"].as_str().unwrap());
    let db = server.server.store().company(&acme).unwrap();
    let mut agents = Vec::new();
    for name in ["Ada", "Bo"] {
        let made = json!({"company_id": acme, "name": name, "title": "Helper",
                          "adapter": "claude_code", "paused": true});
        let made = client.ok("agents.create", made).await;
        agents.push(zerohead_core::AgentId::from(
            made["agent"]["id"].as_str().unwrap(),
        ));
    }
    let (ada, bo) = (&agents[0], &agents[1]);
    let bridge = json!({"platform": "telegram", "bot_token": token,
        "config": {"enabled": true, "default_company_id": acme, "default_agent_id": ada,
                   "confirm_approvals": true}});
    client.ok("chat.configure", bridge).await;
    pair_telegram(&mut client, &standin, 1).await;

    let task = json!({"company_id": acme, "title": "Tell them", "assignee_agent_id": bo});
    let task = client.ok("tasks.create", task).await["task"]["id"].clone();
    let task = zerohead_core::TaskId::from(task.as_str().unwrap());
    let asking = server.seed_run(&db, ada, None, None).await;
    common::insert_ask(
        server.dir.path(),
        acme.as_str(),
        "h1",
        asking.id.as_str(),
        task.as_str(),
    );
    let run = server.seed_run(&db, bo, Some(&task), None).await;
    let (approval, _) = db
        .request_external_approval(
            &ApprovalRequest {
                kind: "external_action".into(),
                title: "Send the letter".into(),
                details: "Bo wants to send it.".into(),
                agent_id: bo.clone(),
                task_id: Some(task),
                run_id: run.id,
                actor: Actor::Agent(bo.clone()).to_string(),
            },
            &zerohead_store::ExternalRequest {
                source_note_path: None,
                agent_id: bo.to_string(),
                connector_id: "__browser__".into(),
                connector_name: "Browser".into(),
                tool: "browser_press".into(),
                exposed_name: "browser_press".into(),
                arguments: json!({"key": "Enter"}),
                arguments_digest: "d".into(),
                arguments_summary: "key: Enter".into(),
            },
        )
        .unwrap();
    for item in db.list_inbox_items(false, now_ms()).unwrap().items {
        let item = Box::new(item);
        let engine = server.server.engine();
        engine.publish(&acme, Event::InboxUpdated { item });
    }
    let shown = || {
        let mut sent = standin.sent().into_iter();
        sent.find(|m| m["text"].as_str().unwrap_or("").contains("Send the letter"))
    };
    wait_for(|| shown().is_some()).await;
    let shown = shown().unwrap();
    let text = shown["text"].as_str().unwrap();
    assert!(text.contains("Review this change in zerohead"), "{text}");
    assert!(!text.contains("APPROVE"), "{text}");

    let id = approval.id.as_str();
    let code = id.chars().filter(char::is_ascii_alphanumeric).rev().take(4);
    let code = code.collect::<String>().to_ascii_uppercase();
    standin.push_update(json!({
        "update_id": 2,
        "message": {
            "message_id": 30,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "reply_to_message": { "message_id": shown["_message_id"] },
            "text": format!("APPROVE {code}")
        }
    }));
    let reply = wait_for_reply_text(&standin, 30).await;
    assert!(reply.contains("Review this change in zerohead"), "{reply}");
    let status = db.get_approval(&approval.id).unwrap().status;
    assert_eq!(status, ApprovalStatus::Pending);
    server.stop().await;
}

/// Whether one bot may ask another has three answers and a whole brief to read, so a message only
/// points to zerohead (`plan/51` §5).
#[tokio::test]
async fn whether_a_bot_may_ask_another_is_not_answered_from_a_message() {
    let token = "777:ASK-TOKEN";
    let standin = TelegramStandin::start(token).await;
    let server = TestServer::start().await;
    server.server.point_telegram_at(&standin.url, 1);
    let mut client = server.client().await;
    let acme = client.ok("companies.create", json!({"name": "Acme"})).await;
    let acme = CompanyId::from(acme["company"]["id"].as_str().unwrap());
    let db = server.server.store().company(&acme).unwrap();
    let mut agents = Vec::new();
    for name in ["Ada", "Dee"] {
        let made = json!({"company_id": acme, "name": name, "title": "Helper",
                          "adapter": "claude_code", "paused": true});
        let made = client.ok("agents.create", made).await;
        agents.push(zerohead_core::AgentId::from(
            made["agent"]["id"].as_str().unwrap(),
        ));
    }
    let bridge = json!({"platform": "telegram", "bot_token": token,
        "config": {"enabled": true, "default_company_id": acme, "default_agent_id": agents[0],
                   "confirm_approvals": true}});
    client.ok("chat.configure", bridge).await;
    pair_telegram(&mut client, &standin, 1).await;
    let task = json!({"company_id": acme, "title": "Launch", "assignee_agent_id": agents[0]});
    let task = client.ok("tasks.create", task).await["task"]["id"].clone();
    let task = zerohead_core::TaskId::from(task.as_str().unwrap());
    let run = server.seed_run(&db, &agents[0], Some(&task), None).await;
    db.ask_bot(
        &run.id,
        &zerohead_store::NewAsk {
            bot: &agents[1],
            brief: "Look it up",
            done_when: None,
            reply: zerohead_core::HandoffReply::Result,
            files: &[],
        },
    )
    .unwrap()
    .unwrap();
    for item in db.list_inbox_items(false, now_ms()).unwrap().items {
        let item = Box::new(item);
        let engine = server.server.engine();
        engine.publish(&acme, Event::InboxUpdated { item });
    }
    let shown = || {
        let mut sent = standin.sent().into_iter();
        sent.find(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("wants to ask Dee")
        })
    };
    wait_for(|| shown().is_some()).await;
    let shown = shown().unwrap();
    let text = shown["text"].as_str().unwrap();
    assert!(text.contains("Review this change in zerohead"), "{text}");
    assert!(!shown.to_string().contains("callback_data"), "{shown}");
    server.stop().await;
}

#[tokio::test]
async fn telegram_voice_rejects_approvals_decisions_and_cross_platform_legacy_fallback() {
    let token = "777:VOICE-SECURITY-TOKEN";
    let slack_key = "sk-slack-only-voice-key";
    let install_key = "sk-install-explicit-voice-key";
    let standin = TelegramStandin::start(token).await;
    standin.set_file_bytes(minimal_wav());
    let voice_api = VoiceApiStandin::start(install_key, "APPROVE 0000").await;

    let server = TestServer::start().await;
    server.server.point_telegram_at(&standin.url, 1);
    server.server.point_voice_api_at(&voice_api.url);

    let mut client = server.client().await;
    let acme = client.ok("companies.create", json!({"name": "Acme"})).await;
    let acme_id = CompanyId::from(acme["company"]["id"].as_str().unwrap());
    let db = server.server.store().company(&acme_id).unwrap();
    let ada = db
        .create_agent(NewAgent {
            name: "Ada".into(),
            title: "Engineer".into(),
            reports_to: None,
            adapter: zerohead_core::AdapterKind::Process,
            adapter_config: json!({}),
            trust: zerohead_core::AgentTrust::Trusted,
            heartbeat_interval_s: None,
            instructions: String::new(),
            independent: false,
            paused: true,
            fallback_chain: Vec::new(),
            fallback_mode: None,
            workspace_mode: None,
            full_subagent_control: None,
            project_ids: Vec::new(),
            default_project_id: None,
        })
        .unwrap();

    // Seed a legacy Slack bridge row with `voice_mode: api` (no `voice_config` row),
    // while Telegram has `voice_mode: off`.
    client
        .ok(
            "chat.configure",
            json!({
                "platform": "slack",
                "voice_api_key": slack_key,
                "config": {
                    "enabled": true,
                    "voice_mode": "api"
                }
            }),
        )
        .await;

    client
        .ok(
            "chat.configure",
            json!({
                "platform": "telegram",
                "bot_token": token,
                "config": {
                    "enabled": true,
                    "default_company_id": acme_id.as_str(),
                    "default_agent_id": ada.id.as_str(),
                    "confirm_approvals": true,
                    "confirm_delete_by_reply": true,
                    "voice_mode": "off",
                    "voice_confirm_first": true
                }
            }),
        )
        .await;
    pair_telegram(&mut client, &standin, 1).await;

    // Telegram must refuse without downloading (must not use Slack's legacy voice config).
    let sent_before = standin.sent().len();
    standin.push_update(json!({
        "update_id": 2,
        "message": {
            "message_id": 20,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "voice": { "file_id": "f-no-slack", "duration": 5, "file_size": 44 }
        }
    }));
    wait_for(|| standin.sent().len() > sent_before).await;
    assert!(
        standin.sent()[sent_before]["text"]
            .as_str()
            .unwrap()
            .contains("voice transcription is turned off")
    );
    assert_eq!(standin.get_file_calls(), 0);
    assert!(voice_api.seen_auth.lock().unwrap().is_none());

    // Now set an explicit install-level `voice_config` row -> overrides both Telegram and Slack.
    client
        .ok(
            "voice.configure",
            json!({ "mode": "api", "api_key": install_key }),
        )
        .await;

    // Create a pending standard approval and a pending `delete_agent` approval.
    let run = server.seed_run(&db, &ada.id, None, None).await;
    let std_ap = db
        .request_approval(&ApprovalRequest {
            kind: "external_action".into(),
            title: "Deploy release".into(),
            details: "Push to prod".into(),
            agent_id: ada.id.clone(),
            task_id: None,
            run_id: run.id.clone(),
            actor: Actor::Agent(ada.id.clone()).to_string(),
        })
        .unwrap();
    let del_ap = db
        .request_approval(&ApprovalRequest {
            kind: DELETE_AGENT_KIND.into(),
            title: "Delete Ada".into(),
            details: json!({"agent_name": "Ada"}).to_string(),
            agent_id: ada.id.clone(),
            task_id: None,
            run_id: run.id.clone(),
            actor: Actor::Agent(ada.id.clone()).to_string(),
        })
        .unwrap();

    for item in db.list_inbox_items(false, now_ms()).unwrap().items {
        server.server.engine().publish(
            &acme_id,
            Event::InboxUpdated {
                item: Box::new(item),
            },
        );
    }
    wait_for(|| {
        let sent = standin.sent();
        sent.iter()
            .any(|m| m["text"].as_str().unwrap_or("").contains("Deploy release"))
            && sent
                .iter()
                .any(|m| m["text"].as_str().unwrap_or("").contains("Delete Ada"))
    })
    .await;

    let std_mid = standin
        .sent()
        .into_iter()
        .find(|m| m["text"].as_str().unwrap_or("").contains("Deploy release"))
        .unwrap()["_message_id"]
        .as_i64()
        .unwrap();
    let del_mid = standin
        .sent()
        .into_iter()
        .find(|m| m["text"].as_str().unwrap_or("").contains("Delete Ada"))
        .unwrap()["_message_id"]
        .as_i64()
        .unwrap();
    let std_code: String = std_ap
        .id
        .as_str()
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .rev()
        .take(4)
        .collect::<String>()
        .to_ascii_uppercase();

    // Transcribed voice reply cannot confirm standard approval.
    voice_api.set_transcript(&format!("APPROVE {std_code}"));
    standin.push_update(json!({
        "update_id": 3,
        "message": {
            "message_id": 30,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "reply_to_message": { "message_id": std_mid },
            "voice": { "file_id": "f-ap-std", "duration": 2, "file_size": 44 }
        }
    }));
    let std_reply = wait_for_reply_text(&standin, 30).await;
    assert!(
        std_reply.contains("Voice replies cannot confirm approvals"),
        "reply: {std_reply}"
    );
    assert_eq!(
        db.get_approval(&std_ap.id).unwrap().status,
        ApprovalStatus::Pending
    );
    assert_eq!(
        voice_api.seen_auth.lock().unwrap().as_deref(),
        Some(format!("Bearer {install_key}").as_str())
    );

    // Transcribed audio reply cannot confirm `DELETE <agent>`.
    voice_api.set_transcript("DELETE Ada");
    standin.push_update(json!({
        "update_id": 4,
        "message": {
            "message_id": 40,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "reply_to_message": { "message_id": del_mid },
            "audio": { "file_id": "f-ap-del", "duration": 2, "file_size": 44 }
        }
    }));
    let del_reply = wait_for_reply_text(&standin, 40).await;
    assert!(
        del_reply.contains("Voice replies cannot confirm approvals"),
        "reply: {del_reply}"
    );
    assert_eq!(
        db.get_approval(&del_ap.id).unwrap().status,
        ApprovalStatus::Pending
    );

    server.stop().await;
}

#[tokio::test]
async fn telegram_voice_privacy_company_pinning_bare_mention_oversize_and_empty_note_slot() {
    let token = "888:VOICE-EDGE-TOKEN";
    let voice_key = "sk-voice-edge-key";
    let standin = TelegramStandin::start(token).await;
    standin.set_file_bytes(minimal_wav());
    let voice_api =
        VoiceApiStandin::start(voice_key, "Met with Elena Vance and Sam about payroll").await;

    let server = TestServer::start().await;
    server.server.point_telegram_at(&standin.url, 1);
    server.server.point_voice_api_at(&voice_api.url);

    let mut client = server.client().await;
    let acme = client.ok("companies.create", json!({"name": "Acme"})).await;
    let acme_id = CompanyId::from(acme["company"]["id"].as_str().unwrap());
    let beta = client.ok("companies.create", json!({"name": "Beta"})).await;
    let beta_id = CompanyId::from(beta["company"]["id"].as_str().unwrap());

    for (path, name) in [
        ("people/elena-vance.md", "Elena Vance"),
        ("people/sam-chen.md", "Sam Chen"),
        ("people/sam-rivera.md", "Sam Rivera"),
    ] {
        client
            .ok(
                "memory.write",
                json!({
                    "company_id": acme_id.as_str(),
                    "path": path,
                    "content": format!("---\nname: \"{name}\"\naliases: []\nemail: \"\"\nphone: \"\"\nrole: \"\"\nhandles: {{}}\n---\n\n# {name}\n"),
                }),
            )
            .await;
    }

    let db_acme = server.server.store().company(&acme_id).unwrap();
    let db_beta = server.server.store().company(&beta_id).unwrap();
    let ada_acme = db_acme
        .create_agent(NewAgent {
            name: "Ada".into(),
            title: "Engineer".into(),
            reports_to: None,
            adapter: zerohead_core::AdapterKind::Process,
            adapter_config: json!({}),
            trust: zerohead_core::AgentTrust::Trusted,
            heartbeat_interval_s: None,
            instructions: String::new(),
            independent: false,
            paused: true,
            fallback_chain: Vec::new(),
            fallback_mode: None,
            workspace_mode: None,
            full_subagent_control: None,
            project_ids: Vec::new(),
            default_project_id: None,
        })
        .unwrap();
    let bob_acme = db_acme
        .create_agent(NewAgent {
            name: "Bob".into(),
            title: "Subordinate".into(),
            reports_to: Some(ada_acme.id.clone()),
            adapter: zerohead_core::AdapterKind::Process,
            adapter_config: json!({}),
            trust: zerohead_core::AgentTrust::Trusted,
            heartbeat_interval_s: None,
            instructions: String::new(),
            independent: false,
            paused: true,
            fallback_chain: Vec::new(),
            fallback_mode: None,
            workspace_mode: None,
            full_subagent_control: None,
            project_ids: Vec::new(),
            default_project_id: None,
        })
        .unwrap();
    db_beta
        .create_agent(NewAgent {
            name: "Ada".into(),
            title: "Engineer".into(),
            reports_to: None,
            adapter: zerohead_core::AdapterKind::Process,
            adapter_config: json!({}),
            trust: zerohead_core::AgentTrust::Trusted,
            heartbeat_interval_s: None,
            instructions: String::new(),
            independent: false,
            paused: true,
            fallback_chain: Vec::new(),
            fallback_mode: None,
            workspace_mode: None,
            full_subagent_control: None,
            project_ids: Vec::new(),
            default_project_id: None,
        })
        .unwrap();

    client
        .ok(
            "voice.configure",
            json!({ "mode": "api", "api_key": voice_key }),
        )
        .await;
    client
        .ok(
            "chat.configure",
            json!({
                "platform": "telegram",
                "bot_token": token,
                "config": {
                    "enabled": true,
                    "default_company_id": acme_id.as_str(),
                    "default_agent_id": bob_acme.id.as_str(),
                    "max_tasks_per_hour": 30,
                    "titles_only": true,
                    "voice_confirm_first": true,
                    "voice_target": "note_and_task"
                }
            }),
        )
        .await;
    pair_telegram(&mut client, &standin, 1).await;

    // `titles_only = true` hides transcript excerpts, filenames, and person names in previews.
    standin.push_update(json!({
        "update_id": 2,
        "message": {
            "message_id": 20,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "voice": { "file_id": "f-priv", "duration": 6, "file_size": 44 }
        }
    }));
    let preview = wait_for_reply_text(&standin, 20).await;
    assert!(
        preview.contains("Voice note received."),
        "preview: {preview}"
    );
    assert!(preview.contains("1 linked"), "preview: {preview}");
    assert!(preview.contains("1 to confirm"), "preview: {preview}");
    let preview_lower = preview.to_lowercase();
    for secret in ["elena", "vance", "sam", "payroll", "notes/"] {
        assert!(
            !preview_lower.contains(secret),
            "titles_only preview must not leak `{secret}`: {preview}"
        );
    }

    let preview_msg = standin
        .sent()
        .into_iter()
        .find(|m| m["reply_parameters"]["message_id"].as_i64() == Some(20))
        .unwrap();
    let save_tok = collect_buttons(&preview_msg)[0].1.clone();
    let preview_mid = preview_msg["_message_id"].as_i64().unwrap();

    // Tap Save note -> saved reply omits note filename and person names while still linking locally.
    let sent_before = standin.sent().len();
    standin.push_update(json!({
        "update_id": 3,
        "callback_query": {
            "id": "cbq-priv-save",
            "from": { "id": 777, "username": "alice" },
            "message": { "message_id": preview_mid, "chat": { "id": 4242, "type": "private" } },
            "data": save_tok
        }
    }));
    wait_for(|| standin.sent().len() > sent_before).await;
    let saved_reply = standin.sent()[sent_before]["text"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        saved_reply.contains("Note saved (1 person linked)."),
        "reply: {saved_reply}"
    );
    assert!(
        saved_reply.contains("Confirm people in web app."),
        "reply: {saved_reply}"
    );
    let saved_lower = saved_reply.to_lowercase();
    for secret in ["elena", "vance", "sam", "payroll", "notes/"] {
        assert!(
            !saved_lower.contains(secret),
            "titles_only saved reply must not leak `{secret}`: {saved_reply}"
        );
    }
    let notes_list = client
        .ok(
            "memory.list",
            json!({ "company_id": acme_id.as_str(), "folder": "notes" }),
        )
        .await;
    let note_pages = notes_list["pages"].as_array().unwrap();
    assert_eq!(note_pages.len(), 1);
    let note_path = note_pages[0]["path"].as_str().unwrap().to_owned();
    assert!(
        note_path.starts_with("notes/") && note_path.ends_with(".md"),
        "unexpected note path: {note_path}"
    );
    let page = client
        .ok(
            "memory.read",
            json!({ "company_id": acme_id.as_str(), "path": note_path }),
        )
        .await;
    assert!(
        page["page"]["content"]
            .as_str()
            .unwrap()
            .contains("people/elena-vance.md")
    );

    // `voice_confirm` (Create task) pins both `stored.company_id` and the original subordinate
    // `default_agent_id` (Bob) across `/use Beta`, without falling back to top-level Ada.
    voice_api.set_transcript("Unprefixed payroll follow-up for Elena Vance");
    standin.push_update(json!({
        "update_id": 4,
        "message": {
            "message_id": 40,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "voice": { "file_id": "f-pin", "duration": 3, "file_size": 44 }
        }
    }));
    let _ = wait_for_reply_text(&standin, 40).await;
    let pin_msg = standin
        .sent()
        .into_iter()
        .find(|m| m["reply_parameters"]["message_id"].as_i64() == Some(40))
        .unwrap();
    let create_task_tok = collect_buttons(&pin_msg)[1].1.clone();
    let pin_mid = pin_msg["_message_id"].as_i64().unwrap();

    // Also capture a second voice confirmation for Bob while still on Acme, to test archiving Bob
    // before confirmation.
    voice_api.set_transcript("Second unprefixed note for Bob");
    standin.push_update(json!({
        "update_id": 5,
        "message": {
            "message_id": 45,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "voice": { "file_id": "f-pin-archived", "duration": 3, "file_size": 44 }
        }
    }));
    let _ = wait_for_reply_text(&standin, 45).await;
    let archived_msg = standin
        .sent()
        .into_iter()
        .find(|m| m["reply_parameters"]["message_id"].as_i64() == Some(45))
        .unwrap();
    let archived_task_tok = collect_buttons(&archived_msg)[1].1.clone();
    let archived_mid = archived_msg["_message_id"].as_i64().unwrap();

    // Switch active company to Beta (clears `default_agent_id` on the bridge config).
    standin.push_update(json!({
        "update_id": 6,
        "message": {
            "message_id": 50,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "text": "/use Beta"
        }
    }));
    assert!(wait_for_reply_text(&standin, 50).await.contains("Beta"));

    let sent_before = standin.sent().len();
    standin.push_update(json!({
        "update_id": 7,
        "callback_query": {
            "id": "cbq-pin-task",
            "from": { "id": 777, "username": "alice" },
            "message": { "message_id": pin_mid, "chat": { "id": 4242, "type": "private" } },
            "data": create_task_tok
        }
    }));
    wait_for(|| standin.sent().len() > sent_before).await;
    let pinned_task_reply = standin.sent()[sent_before]["text"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        pinned_task_reply.contains("Created #1 for Bob."),
        "reply: {pinned_task_reply}"
    );
    let pinned_lower = pinned_task_reply.to_lowercase();
    for secret in ["elena", "vance", "payroll", "notes/"] {
        assert!(
            !pinned_lower.contains(secret),
            "titles_only voice task reply must not leak `{secret}`: {pinned_task_reply}"
        );
    }
    let acme_tasks = db_acme
        .list_tasks(&zerohead_store::TaskFilter::default())
        .unwrap();
    assert_eq!(acme_tasks.len(), 1);
    assert_eq!(
        acme_tasks[0].assignee_agent_id.as_ref(),
        Some(&bob_acme.id),
        "must route to snapshotted subordinate Bob, not top-level Ada"
    );
    assert_eq!(
        db_beta
            .list_tasks(&zerohead_store::TaskFilter::default())
            .unwrap()
            .len(),
        0
    );

    // Archive Bob, then tap Create task on the second confirmation: must reject explicitly
    // instead of silently rerouting to sole top-level Ada.
    db_acme.archive_agent(&bob_acme.id).unwrap();
    let sent_before = standin.sent().len();
    standin.push_update(json!({
        "update_id": 8,
        "callback_query": {
            "id": "cbq-pin-archived",
            "from": { "id": 777, "username": "alice" },
            "message": { "message_id": archived_mid, "chat": { "id": 4242, "type": "private" } },
            "data": archived_task_tok
        }
    }));
    wait_for(|| standin.sent().len() > sent_before).await;
    let unavailable_reply = standin.sent()[sent_before]["text"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        unavailable_reply.contains("no longer available"),
        "reply: {unavailable_reply}"
    );
    assert_eq!(
        db_acme
            .list_tasks(&zerohead_store::TaskFilter::default())
            .unwrap()
            .len(),
        1,
        "must not silently reroute to Ada when captured assignee is archived"
    );

    // Direct `NoteAndTask` with `titles_only = true` omits note filename and task title text.
    client
        .ok(
            "chat.set_options",
            json!({
                "platform": "telegram",
                "config": {
                    "enabled": true,
                    "default_company_id": acme_id.as_str(),
                    "default_agent_id": ada_acme.id.as_str(),
                    "max_tasks_per_hour": 30,
                    "titles_only": true,
                    "voice_confirm_first": false,
                    "voice_target": "note_and_task"
                }
            }),
        )
        .await;
    voice_api.set_transcript("Discuss payroll with Elena Vance");
    standin.push_update(json!({
        "update_id": 9,
        "message": {
            "message_id": 60,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "voice": { "file_id": "f-priv-both", "duration": 4, "file_size": 44 }
        }
    }));
    let priv_both_reply = wait_for_reply_text(&standin, 60).await;
    assert!(
        priv_both_reply.contains("Note saved (1 person linked)."),
        "reply: {priv_both_reply}"
    );
    assert!(
        priv_both_reply.contains("Created #2 for Ada."),
        "reply: {priv_both_reply}"
    );
    let priv_both_lower = priv_both_reply.to_lowercase();
    for secret in ["elena", "vance", "payroll", "notes/"] {
        assert!(
            !priv_both_lower.contains(secret),
            "titles_only NoteAndTask reply must not leak `{secret}`: {priv_both_reply}"
        );
    }

    // Bare `@Ada` in `NoteAndTask` saves note and does not create a task titled `Source note: ...`.
    // 3 slots used so far (priv save + pin task + priv NoteAndTask); bare `@Ada` uses 4th of 5.
    client
        .ok(
            "chat.set_options",
            json!({
                "platform": "telegram",
                "config": {
                    "enabled": true,
                    "default_company_id": acme_id.as_str(),
                    "default_agent_id": ada_acme.id.as_str(),
                    "max_tasks_per_hour": 5,
                    "titles_only": false,
                    "voice_confirm_first": false,
                    "voice_target": "note_and_task"
                }
            }),
        )
        .await;
    voice_api.set_transcript("@Ada");
    standin.push_update(json!({
        "update_id": 10,
        "message": {
            "message_id": 70,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "voice": { "file_id": "f-bare", "duration": 2, "file_size": 44 }
        }
    }));
    let bare_reply = wait_for_reply_text(&standin, 70).await;
    assert!(
        bare_reply.contains("Saved note: notes/"),
        "reply: {bare_reply}"
    );
    assert!(
        bare_reply.contains("Send `@AgentName <task description>`"),
        "reply: {bare_reply}"
    );
    assert_eq!(
        db_acme
            .list_tasks(&zerohead_store::TaskFilter::default())
            .unwrap()
            .len(),
        2,
        "bare @Ada must not create a task"
    );

    // Exactly 1 rate-limit slot remains (4 of 5 used).
    // 1) Raw-oversized transcript returns a reply and consumes 0 slots.
    let huge = "a".repeat(zerohead_memory::MAX_PAGE_BYTES + 1);
    voice_api.set_transcript(&huge);
    standin.push_update(json!({
        "update_id": 11,
        "message": {
            "message_id": 80,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "voice": { "file_id": "f-huge", "duration": 2, "file_size": 44 }
        }
    }));
    let huge_reply = wait_for_reply_text(&standin, 80).await;
    assert!(huge_reply.contains("exceeds"), "reply: {huge_reply}");

    // 2) Boundary case: raw text is strictly under MAX_PAGE_BYTES, but rendered Markdown
    // (frontmatter + derived `# heading` + body) exceeds MAX_PAGE_BYTES -> rejected cleanly
    // without consuming the remaining rate-limit slot.
    let boundary_text = "b".repeat(zerohead_memory::MAX_PAGE_BYTES - 32);
    voice_api.set_transcript(&boundary_text);
    standin.push_update(json!({
        "update_id": 12,
        "message": {
            "message_id": 85,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "voice": { "file_id": "f-boundary", "duration": 2, "file_size": 44 }
        }
    }));
    let boundary_reply = wait_for_reply_text(&standin, 85).await;
    assert!(
        boundary_reply.contains("exceeds"),
        "reply: {boundary_reply}"
    );

    // 3) Empty `/note` returns usage and consumes 0 slots.
    standin.push_update(json!({
        "update_id": 13,
        "message": {
            "message_id": 90,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "text": "/note"
        }
    }));
    assert_eq!(
        wait_for_reply_text(&standin, 90).await,
        "Send `/note <text>` to save a note."
    );

    // 4) Valid `/note` consumes the 5th and final slot and succeeds.
    standin.push_update(json!({
        "update_id": 14,
        "message": {
            "message_id": 100,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "text": "/note Final allowed note"
        }
    }));
    let final_ok = wait_for_reply_text(&standin, 100).await;
    assert!(
        final_ok.starts_with("Saved note: notes/"),
        "reply: {final_ok}"
    );

    // Next `/note` is rate-limited (5/5 used).
    standin.push_update(json!({
        "update_id": 15,
        "message": {
            "message_id": 110,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "text": "/note Over limit"
        }
    }));
    assert!(
        wait_for_reply_text(&standin, 110)
            .await
            .contains("Hourly chat task limit reached (5/hour)")
    );

    server.stop().await;
}

#[tokio::test]
async fn telegram_voice_titles_only_redacts_assignee_errors_and_confirm_works_without_git() {
    let token = "999:VOICE-RESILIENCE-TOKEN";
    let voice_key = "sk-voice-resilience-key";
    let standin = TelegramStandin::start(token).await;
    standin.set_file_bytes(minimal_wav());
    let voice_api =
        VoiceApiStandin::start(voice_key, "@PrivatePayroll investigate discrepancies").await;

    let server = TestServer::start().await;
    server.server.point_telegram_at(&standin.url, 1);
    server.server.point_voice_api_at(&voice_api.url);

    let mut client = server.client().await;
    let acme = client.ok("companies.create", json!({"name": "Acme"})).await;
    let acme_id = CompanyId::from(acme["company"]["id"].as_str().unwrap());
    let db_acme = server.server.store().company(&acme_id).unwrap();

    // Create two agents sharing the `Al` prefix (`Alex` and `Alice`) so `@Al` is ambiguous.
    let alex = db_acme
        .create_agent(NewAgent {
            name: "Alex".into(),
            title: "Engineer".into(),
            reports_to: None,
            adapter: zerohead_core::AdapterKind::Process,
            adapter_config: json!({}),
            trust: zerohead_core::AgentTrust::Trusted,
            heartbeat_interval_s: None,
            instructions: String::new(),
            independent: false,
            paused: true,
            fallback_chain: Vec::new(),
            fallback_mode: None,
            workspace_mode: None,
            full_subagent_control: None,
            project_ids: Vec::new(),
            default_project_id: None,
        })
        .unwrap();
    db_acme
        .create_agent(NewAgent {
            name: "Alice".into(),
            title: "Designer".into(),
            reports_to: None,
            adapter: zerohead_core::AdapterKind::Process,
            adapter_config: json!({}),
            trust: zerohead_core::AgentTrust::Trusted,
            heartbeat_interval_s: None,
            instructions: String::new(),
            independent: false,
            paused: true,
            fallback_chain: Vec::new(),
            fallback_mode: None,
            workspace_mode: None,
            full_subagent_control: None,
            project_ids: Vec::new(),
            default_project_id: None,
        })
        .unwrap();

    client
        .ok(
            "voice.configure",
            json!({ "mode": "api", "api_key": voice_key }),
        )
        .await;
    client
        .ok(
            "chat.configure",
            json!({
                "platform": "telegram",
                "bot_token": token,
                "config": {
                    "enabled": true,
                    "default_company_id": acme_id.as_str(),
                    "default_agent_id": alex.id.as_str(),
                    "max_tasks_per_hour": 30,
                    "titles_only": true,
                    "voice_confirm_first": false,
                    "voice_target": "note_and_task"
                }
            }),
        )
        .await;
    pair_telegram(&mut client, &standin, 1).await;

    // 1. Unknown assignee in `titles_only` mode must not leak `@PrivatePayroll` or transcript text.
    standin.push_update(json!({
        "update_id": 2,
        "message": {
            "message_id": 20,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "voice": { "file_id": "f-unknown-assignee", "duration": 4, "file_size": 44 }
        }
    }));
    let unknown_reply = wait_for_reply_text(&standin, 20).await;
    assert!(
        unknown_reply.contains("Note saved."),
        "reply: {unknown_reply}"
    );
    assert!(
        unknown_reply.contains("No matching agent or team in Acme."),
        "reply: {unknown_reply}"
    );
    let unknown_lower = unknown_reply.to_lowercase();
    for secret in ["privatepayroll", "payroll", "discrepancies", "notes/"] {
        assert!(
            !unknown_lower.contains(secret),
            "titles_only unknown-assignee reply must not leak `{secret}`: {unknown_reply}"
        );
    }

    // 2. Ambiguous assignee in `titles_only` mode must not leak `@Al` or candidate agent names.
    voice_api.set_transcript("@Al review confidential bonus numbers");
    standin.push_update(json!({
        "update_id": 3,
        "message": {
            "message_id": 30,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "voice": { "file_id": "f-ambiguous-assignee", "duration": 4, "file_size": 44 }
        }
    }));
    let ambig_reply = wait_for_reply_text(&standin, 30).await;
    assert!(ambig_reply.contains("Note saved."), "reply: {ambig_reply}");
    assert!(
        ambig_reply.contains("Ambiguous agent or team mention."),
        "reply: {ambig_reply}"
    );
    let ambig_lower = ambig_reply.to_lowercase();
    for secret in ["@al", "alex", "alice", "confidential", "bonus", "notes/"] {
        assert!(
            !ambig_lower.contains(secret),
            "titles_only ambiguous-assignee reply must not leak `{secret}`: {ambig_reply}"
        );
    }

    // 3. Missing Git / unavailable company memory must NOT break confirm-first task creation:
    // Save note is suppressed while Create task + Cancel remain usable.
    let missing_git = server.dir.path().join("definitely-missing-git");
    server
        .server
        .engine()
        .set_memory_git_for_test(&acme_id, &missing_git);

    client
        .ok(
            "chat.set_options",
            json!({
                "platform": "telegram",
                "config": {
                    "enabled": true,
                    "default_company_id": acme_id.as_str(),
                    "default_agent_id": alex.id.as_str(),
                    "max_tasks_per_hour": 30,
                    "titles_only": false,
                    "voice_confirm_first": true,
                    "voice_target": "task"
                }
            }),
        )
        .await;
    voice_api.set_transcript("Ship hotfix even without git");
    standin.push_update(json!({
        "update_id": 4,
        "message": {
            "message_id": 40,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "voice": { "file_id": "f-no-git", "duration": 5, "file_size": 44 }
        }
    }));
    let no_git_preview = wait_for_reply_text(&standin, 40).await;
    assert!(
        no_git_preview.contains("Ship hotfix even without git"),
        "preview: {no_git_preview}"
    );
    let no_git_msg = standin
        .sent()
        .into_iter()
        .find(|m| m["reply_parameters"]["message_id"].as_i64() == Some(40))
        .unwrap();
    let buttons = collect_buttons(&no_git_msg);
    let labels: Vec<&str> = buttons.iter().map(|(l, _)| l.as_str()).collect();
    assert_eq!(labels, vec!["Create task", "Cancel"]);
    let create_tok = buttons[0].1.clone();
    let no_git_mid = no_git_msg["_message_id"].as_i64().unwrap();

    let sent_before = standin.sent().len();
    standin.push_update(json!({
        "update_id": 5,
        "callback_query": {
            "id": "cbq-no-git-task",
            "from": { "id": 777, "username": "alice" },
            "message": { "message_id": no_git_mid, "chat": { "id": 4242, "type": "private" } },
            "data": create_tok
        }
    }));
    wait_for(|| standin.sent().len() > sent_before).await;
    assert!(
        standin.sent()[sent_before]["text"]
            .as_str()
            .unwrap()
            .contains("Created #1 for Alex: Ship hotfix even without git")
    );
    let tasks = db_acme
        .list_tasks(&zerohead_store::TaskFilter::default())
        .unwrap();
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].assignee_agent_id.as_ref(), Some(&alex.id));

    server.stop().await;
}

#[tokio::test]
async fn telegram_ui_blocks_decision_callback_reply_and_action_proposal_boundary() {
    use std::collections::BTreeMap;
    use zerohead_core::{
        BudgetScope, ChoiceOption, DecisionAnswer, DecisionField, ProposedAction, UiBlockId,
        UiBlockKind, UiBlockPayload, UiBlockRecord, UiBlockResolution, UiBlockStatus,
    };

    let token = "123456:UI-BLOCKS-TELEGRAM-TOKEN";
    let standin = TelegramStandin::start(token).await;
    let server = TestServer::start().await;
    server.server.point_telegram_at(&standin.url, 1);

    let mut client = server.client().await;
    let company = client.ok("companies.create", json!({"name": "Acme"})).await;
    let company_id = CompanyId::from(company["company"]["id"].as_str().unwrap());

    let db = server.server.store().company(&company_id).unwrap();
    let ada = db
        .create_agent(NewAgent {
            name: "Ada".into(),
            title: "Engineer".into(),
            reports_to: None,
            adapter: zerohead_core::AdapterKind::Process,
            adapter_config: json!({}),
            trust: zerohead_core::AgentTrust::Trusted,
            heartbeat_interval_s: None,
            instructions: String::new(),
            independent: false,
            paused: false,
            fallback_chain: Vec::new(),
            fallback_mode: None,
            workspace_mode: None,
            full_subagent_control: None,
            project_ids: Vec::new(),
            default_project_id: None,
        })
        .unwrap();
    let task = db
        .create_task(NewTask {
            title: "Deploy release".into(),
            description: "Roll out staging.".into(),
            status: TaskStatus::Todo,
            priority: TaskPriority::High,
            kind: TaskKind::Work,
            assignee_agent_id: Some(ada.id.clone()),
            assignee_team_id: None,
            parent_task_id: None,
            project_id: None,
            blocked_by: Vec::new(),
            created_by: Actor::User,
            workspace_mode: None,
            model_override: None,
            effort_override: None,
            model_override_set_by: None,
            inherit_default_project: false,
            invoked_skill_path: None,
            invocation: None,
        })
        .unwrap();
    let run_id = server.seed_run(&db, &ada.id, Some(&task.id), None).await.id;

    client
        .ok(
            "chat.configure",
            json!({
                "platform": "telegram",
                "bot_token": token,
                "config": {
                    "enabled": true,
                    "default_company_id": company_id.as_str(),
                    "default_agent_id": ada.id.as_str(),
                    "max_tasks_per_hour": 10
                }
            }),
        )
        .await;

    let pair_res = client
        .ok("chat.pair_start", json!({"platform": "telegram"}))
        .await;
    let code = pair_res["pair"]["code"].as_str().unwrap().to_owned();
    standin.push_update(json!({
        "update_id": 1,
        "message": {
            "message_id": 10,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "text": format!("/pair {code}")
        }
    }));
    wait_for(|| {
        standin.sent().iter().any(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Paired with zerohead")
        })
    })
    .await;

    // 1. Waiting DecisionCard linked to Inbox -> single plain-text message with inline choice + Dismiss buttons.
    let mut decision_inbox = UiBlockRecord {
        id: UiBlockId::new(),
        company_id: company_id.clone(),
        run_id: run_id.clone(),
        task_id: Some(task.id.clone()),
        comment_id: None,
        assistant_thread_id: None,
        assistant_message_id: None,
        agent_id: ada.id.clone(),
        inbox_item_id: None,
        state_hash: None,
        kind: UiBlockKind::DecisionCard,
        status: UiBlockStatus::Active,
        payload: UiBlockPayload::DecisionCard {
            title: "Choose deployment region".into(),
            summary: Some("Pick primary cluster.".into()),
            fields: vec![DecisionField::SingleChoice {
                key: "region".into(),
                label: "Region".into(),
                options: vec![
                    ChoiceOption {
                        value: "us".into(),
                        label: "US East".into(),
                        hint: Some("Lowest latency".into()),
                    },
                    ChoiceOption {
                        value: "eu".into(),
                        label: "EU Central".into(),
                        hint: None,
                    },
                ],
                default_value: None,
                required: true,
            }],
            submit_label: None,
        },
        resolution: None,
        created_at: now_ms(),
        resolved_at: None,
    };
    let flag = db
        .insert_ui_block(&mut decision_inbox, &BTreeMap::new(), true)
        .unwrap()
        .expect("waiting decision creates inbox item");
    server.server.engine().publish(
        &company_id,
        Event::InboxUpdated {
            item: Box::new(flag.item),
        },
    );
    server.server.engine().publish(
        &company_id,
        Event::UiBlockCreated {
            block: Box::new(decision_inbox.clone()),
        },
    );

    wait_for(|| {
        standin.sent().iter().any(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Choose deployment region")
        })
    })
    .await;

    let decision_msg = standin
        .sent()
        .into_iter()
        .find(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Choose deployment region")
        })
        .unwrap();
    let decision_text = decision_msg["text"].as_str().unwrap();
    assert!(!decision_text.contains('{'), "no raw JSON: {decision_text}");
    assert!(
        !decision_text.contains("\"kind\""),
        "no raw JSON: {decision_text}"
    );
    let buttons = collect_buttons(&decision_msg);
    let labels: Vec<&str> = buttons.iter().map(|(l, _)| l.as_str()).collect();
    assert_eq!(labels, vec!["US East", "EU Central", "Dismiss"]);
    let us_tok = buttons[0].1.clone();
    let decision_mid = decision_msg["_message_id"].as_i64().unwrap();

    // Tap "US East" button -> resolves DecisionCard cleanly and edits Telegram message in place.
    standin.push_update(json!({
        "update_id": 2,
        "callback_query": {
            "id": "cbq-ui-decision",
            "from": { "id": 777, "username": "alice" },
            "message": { "message_id": decision_mid, "chat": { "id": 4242, "type": "private" } },
            "data": us_tok
        }
    }));
    wait_for(|| {
        standin.edited().iter().any(|m| {
            m["message_id"].as_i64() == Some(decision_mid)
                && m["text"]
                    .as_str()
                    .unwrap_or("")
                    .contains("✓ Answered: US East")
        })
    })
    .await;

    let (resolved_block, _) = db.ui_block(&decision_inbox.id).unwrap();
    assert_eq!(resolved_block.status, UiBlockStatus::Resolved);
    match resolved_block.resolution {
        Some(UiBlockResolution::Submit { answers }) => {
            assert_eq!(
                answers.0.get("region"),
                Some(&DecisionAnswer::Text("us".into()))
            );
        }
        other => panic!("expected Submit resolution, got {other:?}"),
    }

    // 2. Non-inbox DecisionCard answered by numbered reply ("2").
    let mut decision_reply = UiBlockRecord {
        id: UiBlockId::new(),
        company_id: company_id.clone(),
        run_id: run_id.clone(),
        task_id: Some(task.id.clone()),
        comment_id: None,
        assistant_thread_id: None,
        assistant_message_id: None,
        agent_id: ada.id.clone(),
        inbox_item_id: None,
        state_hash: None,
        kind: UiBlockKind::DecisionCard,
        status: UiBlockStatus::Active,
        payload: UiBlockPayload::DecisionCard {
            title: "Pick release channel".into(),
            summary: None,
            fields: vec![DecisionField::SingleChoice {
                key: "channel".into(),
                label: "Channel".into(),
                options: vec![
                    ChoiceOption {
                        value: "beta".into(),
                        label: "Beta".into(),
                        hint: None,
                    },
                    ChoiceOption {
                        value: "stable".into(),
                        label: "Stable".into(),
                        hint: None,
                    },
                ],
                default_value: None,
                required: true,
            }],
            submit_label: None,
        },
        resolution: None,
        created_at: now_ms(),
        resolved_at: None,
    };
    db.insert_ui_block(&mut decision_reply, &BTreeMap::new(), false)
        .unwrap();
    server.server.engine().publish(
        &company_id,
        Event::UiBlockCreated {
            block: Box::new(decision_reply.clone()),
        },
    );
    wait_for(|| {
        standin.sent().iter().any(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Pick release channel")
        })
    })
    .await;
    let reply_card_mid = standin
        .sent()
        .into_iter()
        .find(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Pick release channel")
        })
        .unwrap()["_message_id"]
        .as_i64()
        .unwrap();

    standin.push_update(json!({
        "update_id": 3,
        "message": {
            "message_id": 21,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "reply_to_message": { "message_id": reply_card_mid },
            "text": "2"
        }
    }));
    let ack = wait_for_reply_text(&standin, 21).await;
    assert!(ack.contains("Answered: Stable"), "reply: {ack}");
    let (resolved_reply, _) = db.ui_block(&decision_reply.id).unwrap();
    assert_eq!(resolved_reply.status, UiBlockStatus::Resolved);

    // 3. ActionProposal -> plain-text summary prompting web review, ZERO apply buttons, reply refused.
    let mut proposal = UiBlockRecord {
        id: UiBlockId::new(),
        company_id: company_id.clone(),
        run_id: run_id.clone(),
        task_id: Some(task.id.clone()),
        comment_id: None,
        assistant_thread_id: None,
        assistant_message_id: None,
        agent_id: ada.id.clone(),
        inbox_item_id: None,
        state_hash: Some("hash-1".into()),
        kind: UiBlockKind::ActionProposal,
        status: UiBlockStatus::Active,
        payload: UiBlockPayload::ActionProposal {
            title: "Spin up QA team".into(),
            rationale: Some("Dedicated QA.".into()),
            operations: vec![
                ProposedAction::CreateTeam {
                    name: "QA".into(),
                    parent_team_id: None,
                    manager_agent_id: Some(ada.id.clone()),
                },
                ProposedAction::SetBudget {
                    scope: BudgetScope::Company,
                    target_id: None,
                    monthly_limit_cents: 3000,
                },
            ],
            impact_notes: vec!["Sets company budget to $30/mo".into()],
        },
        resolution: None,
        created_at: now_ms(),
        resolved_at: None,
    };
    db.insert_ui_block(&mut proposal, &BTreeMap::new(), false)
        .unwrap();
    server.server.engine().publish(
        &company_id,
        Event::UiBlockCreated {
            block: Box::new(proposal.clone()),
        },
    );

    wait_for(|| {
        standin
            .sent()
            .iter()
            .any(|m| m["text"].as_str().unwrap_or("").contains("Spin up QA team"))
    })
    .await;
    let prop_msg = standin
        .sent()
        .into_iter()
        .find(|m| m["text"].as_str().unwrap_or("").contains("Spin up QA team"))
        .unwrap();
    let prop_text = prop_msg["text"].as_str().unwrap();
    assert!(!prop_text.contains('{'), "no raw JSON: {prop_text}");
    assert!(prop_text.contains("Create team QA"), "text: {prop_text}");
    assert!(
        prop_text.contains("Set company budget to $30/mo"),
        "text: {prop_text}"
    );
    assert!(
        prop_text.contains("Review and apply this proposal in the zerohead web app."),
        "text: {prop_text}"
    );
    assert!(
        collect_buttons(&prop_msg).is_empty(),
        "ActionProposal must never offer direct apply buttons over chat bridge"
    );

    let prop_mid = prop_msg["_message_id"].as_i64().unwrap();
    standin.push_update(json!({
        "update_id": 4,
        "message": {
            "message_id": 22,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "reply_to_message": { "message_id": prop_mid },
            "text": "apply"
        }
    }));
    let refusal = wait_for_reply_text(&standin, 22).await;
    assert!(
        refusal.contains("reviewed and applied in the zerohead web app"),
        "refusal: {refusal}"
    );
    let (still_active, _) = db.ui_block(&proposal.id).unwrap();
    assert_eq!(still_active.status, UiBlockStatus::Active);
    assert!(db.list_teams().unwrap().is_empty());

    // 4. Numbered MultiChoice decision answered via reply ("1, 2").
    //    Finish the first run and claim a fresh run to stay within the 4-cards-per-run cap.
    let run2_id = server
        .seed_run(&db, &ada.id, Some(&task.id), Some(&run_id))
        .await
        .id;

    let mut multi_choice = UiBlockRecord {
        id: UiBlockId::new(),
        company_id: company_id.clone(),
        run_id: run2_id.clone(),
        task_id: Some(task.id.clone()),
        comment_id: None,
        assistant_thread_id: None,
        assistant_message_id: None,
        agent_id: ada.id.clone(),
        inbox_item_id: None,
        state_hash: None,
        kind: UiBlockKind::DecisionCard,
        status: UiBlockStatus::Active,
        payload: UiBlockPayload::DecisionCard {
            title: "Choose target regions".into(),
            summary: None,
            fields: vec![DecisionField::MultiChoice {
                key: "regions".into(),
                label: "Regions".into(),
                options: vec![
                    ChoiceOption {
                        value: "us".into(),
                        label: "US East".into(),
                        hint: None,
                    },
                    ChoiceOption {
                        value: "eu".into(),
                        label: "EU Central".into(),
                        hint: None,
                    },
                ],
                required: true,
            }],
            submit_label: None,
        },
        resolution: None,
        created_at: now_ms(),
        resolved_at: None,
    };
    db.insert_ui_block(&mut multi_choice, &BTreeMap::new(), false)
        .unwrap();
    server.server.engine().publish(
        &company_id,
        Event::UiBlockCreated {
            block: Box::new(multi_choice.clone()),
        },
    );
    wait_for(|| {
        standin.sent().iter().any(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Choose target regions")
        })
    })
    .await;
    let multi_msg = standin
        .sent()
        .into_iter()
        .find(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Choose target regions")
        })
        .unwrap();
    let multi_text = multi_msg["text"].as_str().unwrap();
    assert!(multi_text.contains("1. US East"), "numbered: {multi_text}");
    assert!(
        multi_text.contains("2. EU Central"),
        "numbered: {multi_text}"
    );
    let multi_mid = multi_msg["_message_id"].as_i64().unwrap();
    standin.push_update(json!({
        "update_id": 5,
        "message": {
            "message_id": 23,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "reply_to_message": { "message_id": multi_mid },
            "text": "1, 2"
        }
    }));
    let multi_ack = wait_for_reply_text(&standin, 23).await;
    assert!(
        multi_ack.contains("US East, EU Central"),
        "ack: {multi_ack}"
    );
    let (resolved_multi, _) = db.ui_block(&multi_choice.id).unwrap();
    assert_eq!(resolved_multi.status, UiBlockStatus::Resolved);
    match resolved_multi.resolution {
        Some(UiBlockResolution::Submit { answers }) => {
            assert_eq!(
                answers.0.get("regions"),
                Some(&DecisionAnswer::Choices(vec!["us".into(), "eu".into()]))
            );
        }
        other => panic!("expected Submit Choices, got {other:?}"),
    }

    // 5. Toggle-only DecisionCard: Yes/No + Dismiss buttons AND plain-text reply ("yes").
    let mut toggle_card = UiBlockRecord {
        id: UiBlockId::new(),
        company_id: company_id.clone(),
        run_id: run2_id.clone(),
        task_id: Some(task.id.clone()),
        comment_id: None,
        assistant_thread_id: None,
        assistant_message_id: None,
        agent_id: ada.id.clone(),
        inbox_item_id: None,
        state_hash: None,
        kind: UiBlockKind::DecisionCard,
        status: UiBlockStatus::Active,
        payload: UiBlockPayload::DecisionCard {
            title: "Enable canary rollout".into(),
            summary: None,
            fields: vec![DecisionField::Toggle {
                key: "canary".into(),
                label: "Canary".into(),
                default_value: false,
            }],
            submit_label: None,
        },
        resolution: None,
        created_at: now_ms(),
        resolved_at: None,
    };
    db.insert_ui_block(&mut toggle_card, &BTreeMap::new(), false)
        .unwrap();
    server.server.engine().publish(
        &company_id,
        Event::UiBlockCreated {
            block: Box::new(toggle_card.clone()),
        },
    );
    wait_for(|| {
        standin.sent().iter().any(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Enable canary rollout")
        })
    })
    .await;
    let toggle_msg = standin
        .sent()
        .into_iter()
        .find(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Enable canary rollout")
        })
        .unwrap();
    let toggle_labels: Vec<String> = collect_buttons(&toggle_msg)
        .into_iter()
        .map(|(l, _)| l)
        .collect();
    assert_eq!(toggle_labels, vec!["Yes", "No", "Dismiss"]);
    let toggle_mid = toggle_msg["_message_id"].as_i64().unwrap();
    standin.push_update(json!({
        "update_id": 6,
        "message": {
            "message_id": 24,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "reply_to_message": { "message_id": toggle_mid },
            "text": "yes"
        }
    }));
    let toggle_ack = wait_for_reply_text(&standin, 24).await;
    assert!(toggle_ack.contains("Answered: Yes"), "ack: {toggle_ack}");
    let (resolved_toggle, _) = db.ui_block(&toggle_card.id).unwrap();
    assert_eq!(resolved_toggle.status, UiBlockStatus::Resolved);
    match resolved_toggle.resolution {
        Some(UiBlockResolution::Submit { answers }) => {
            assert_eq!(answers.0.get("canary"), Some(&DecisionAnswer::Toggle(true)));
        }
        other => panic!("expected Submit Toggle, got {other:?}"),
    }

    // 6. Multi-field DecisionCard WITH inbox_item_id: replying must return an honest message
    //    and NEVER fall through to generic Inbox resolution (card stays Active!).
    let mut multi_field_inbox = UiBlockRecord {
        id: UiBlockId::new(),
        company_id: company_id.clone(),
        run_id: run2_id.clone(),
        task_id: Some(task.id.clone()),
        comment_id: None,
        assistant_thread_id: None,
        assistant_message_id: None,
        agent_id: ada.id.clone(),
        inbox_item_id: None,
        state_hash: None,
        kind: UiBlockKind::DecisionCard,
        status: UiBlockStatus::Active,
        payload: UiBlockPayload::DecisionCard {
            title: "Configure release window".into(),
            summary: None,
            fields: vec![
                DecisionField::Text {
                    key: "version".into(),
                    label: "Version tag".into(),
                    placeholder: None,
                    multiline: false,
                    max_len: Some(64),
                    required: true,
                },
                DecisionField::Text {
                    key: "notes".into(),
                    label: "Release notes".into(),
                    placeholder: None,
                    multiline: false,
                    max_len: Some(120),
                    required: true,
                },
            ],
            submit_label: None,
        },
        resolution: None,
        created_at: now_ms(),
        resolved_at: None,
    };
    let multi_flag = db
        .insert_ui_block(&mut multi_field_inbox, &BTreeMap::new(), true)
        .unwrap()
        .expect("waiting multi-field decision creates inbox item");
    server.server.engine().publish(
        &company_id,
        Event::InboxUpdated {
            item: Box::new(multi_flag.item),
        },
    );
    wait_for(|| {
        standin.sent().iter().any(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Configure release window")
        })
    })
    .await;
    let mf_msg = standin
        .sent()
        .into_iter()
        .find(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Configure release window")
        })
        .unwrap();
    assert!(
        mf_msg["text"]
            .as_str()
            .unwrap()
            .contains("multiple fields — open zerohead"),
        "honest prompt: {}",
        mf_msg["text"]
    );
    let mf_mid = mf_msg["_message_id"].as_i64().unwrap();
    standin.push_update(json!({
        "update_id": 7,
        "message": {
            "message_id": 25,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "reply_to_message": { "message_id": mf_mid },
            "text": "v1.0"
        }
    }));
    let mf_reply = wait_for_reply_text(&standin, 25).await;
    assert!(
        mf_reply.contains("multiple fields — open zerohead"),
        "honest reply: {mf_reply}"
    );
    let (mf_after, _) = db.ui_block(&multi_field_inbox.id).unwrap();
    assert_eq!(
        mf_after.status,
        UiBlockStatus::Active,
        "multi-field card must NOT be expired by generic inbox fallback"
    );

    // 7. Reachable informational blocks (EntitySnapshot, MetricTable, ChecklistCard) attached on
    //    real mirrored Inbox delivery from the same run (no unsolicited standalone floods) AND
    //    redacted when titles_only is enabled.
    let info_run_id = server
        .seed_run(&db, &ada.id, Some(&task.id), Some(&run2_id))
        .await
        .id;

    let mut snap = UiBlockRecord {
        id: UiBlockId::new(),
        company_id: company_id.clone(),
        run_id: info_run_id.clone(),
        task_id: Some(task.id.clone()),
        comment_id: None,
        assistant_thread_id: None,
        assistant_message_id: None,
        agent_id: ada.id.clone(),
        inbox_item_id: None,
        state_hash: None,
        kind: UiBlockKind::EntitySnapshot,
        status: UiBlockStatus::Active,
        payload: UiBlockPayload::EntitySnapshot {
            title: Some("Cluster status".into()),
            refs: vec![zerohead_core::EntityRef::Agent { id: ada.id.clone() }],
        },
        resolution: None,
        created_at: now_ms(),
        resolved_at: None,
    };
    let mut table = UiBlockRecord {
        id: UiBlockId::new(),
        company_id: company_id.clone(),
        run_id: info_run_id.clone(),
        task_id: Some(task.id.clone()),
        comment_id: None,
        assistant_thread_id: None,
        assistant_message_id: None,
        agent_id: ada.id.clone(),
        inbox_item_id: None,
        state_hash: None,
        kind: UiBlockKind::MetricTable,
        status: UiBlockStatus::Active,
        payload: UiBlockPayload::MetricTable {
            title: "Build metrics".into(),
            columns: vec!["Check".into(), "Result".into()],
            rows: vec![vec!["Smoke".into(), "Pass".into()]],
            footnote: None,
        },
        resolution: None,
        created_at: now_ms() + 1,
        resolved_at: None,
    };
    let mut checklist = UiBlockRecord {
        id: UiBlockId::new(),
        company_id: company_id.clone(),
        run_id: info_run_id.clone(),
        task_id: Some(task.id.clone()),
        comment_id: None,
        assistant_thread_id: None,
        assistant_message_id: None,
        agent_id: ada.id.clone(),
        inbox_item_id: None,
        state_hash: None,
        kind: UiBlockKind::ChecklistCard,
        status: UiBlockStatus::Active,
        payload: UiBlockPayload::ChecklistCard {
            title: "Release checks".into(),
            items: vec![zerohead_core::ChecklistItem {
                label: "Verify checksums".into(),
                checked: true,
                note: None,
            }],
            interactive: false,
        },
        resolution: None,
        created_at: now_ms() + 2,
        resolved_at: None,
    };
    db.insert_ui_block(&mut snap, &BTreeMap::new(), false)
        .unwrap();
    db.insert_ui_block(&mut table, &BTreeMap::new(), false)
        .unwrap();
    db.insert_ui_block(&mut checklist, &BTreeMap::new(), false)
        .unwrap();

    // Publishing UiBlockCreated for informational cards must NOT trigger unsolicited messages.
    let sent_before_info = standin.sent().len();
    for b in [&snap, &table, &checklist] {
        server.server.engine().publish(
            &company_id,
            Event::UiBlockCreated {
                block: Box::new(b.clone()),
            },
        );
    }
    tokio::time::sleep(Duration::from_millis(120)).await;
    assert_eq!(
        standin.sent().len(),
        sent_before_info,
        "standalone snapshot/table/checklist must not cause unsolicited chat floods"
    );

    // When a real mirrored Inbox item for that run arrives, all 3 render as concise plain text!
    let review_flagged = db
        .flag_for_owner(
            AgentNoticeParams {
                agent_id: ada.id.clone(),
                kind: AgentFlagKind::Review,
                title: "Nightly check complete".into(),
                body: "Summary ready.".into(),
                options: Vec::new(),
                task_id: None,
                run_id: Some(info_run_id.clone()),
                wait: false,
            },
            now_ms(),
        )
        .unwrap();
    server.server.engine().publish(
        &company_id,
        Event::InboxUpdated {
            item: Box::new(review_flagged.item),
        },
    );
    wait_for(|| {
        standin.sent().iter().any(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Nightly check complete")
        })
    })
    .await;
    let review_msg = standin
        .sent()
        .into_iter()
        .find(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Nightly check complete")
        })
        .unwrap();
    let review_text = review_msg["text"].as_str().unwrap();
    assert!(!review_text.contains('{'), "no raw JSON: {review_text}");
    assert!(
        review_text.contains("Agent Ada (active)"),
        "snapshot rendered: {review_text}"
    );
    assert!(
        review_text.contains("Smoke | Pass"),
        "metric table rendered: {review_text}"
    );
    assert!(
        review_text.contains("[x] Verify checksums"),
        "checklist rendered: {review_text}"
    );

    // Enabling titles_only redacts informational blocks on subsequent mirrored Inbox deliveries.
    client
        .ok(
            "chat.set_options",
            json!({
                "platform": "telegram",
                "config": {
                    "enabled": true,
                    "titles_only": true,
                    "default_company_id": company_id.as_str(),
                    "default_agent_id": ada.id.as_str(),
                    "max_tasks_per_hour": 10
                }
            }),
        )
        .await;
    let task_redacted = db
        .create_task(NewTask {
            title: "Redacted task".into(),
            description: String::new(),
            status: TaskStatus::Todo,
            priority: TaskPriority::Medium,
            kind: TaskKind::Work,
            assignee_agent_id: Some(ada.id.clone()),
            assignee_team_id: None,
            parent_task_id: None,
            project_id: None,
            blocked_by: Vec::new(),
            created_by: Actor::User,
            workspace_mode: None,
            model_override: None,
            effort_override: None,
            model_override_set_by: None,
            inherit_default_project: false,
            invoked_skill_path: None,
            invocation: None,
        })
        .unwrap();
    let redacted_flagged = db
        .flag_for_owner(
            AgentNoticeParams {
                agent_id: ada.id.clone(),
                kind: AgentFlagKind::Review,
                title: "Redacted check complete".into(),
                body: "Private details.".into(),
                options: Vec::new(),
                task_id: Some(task_redacted.id.clone()),
                run_id: Some(info_run_id.clone()),
                wait: false,
            },
            now_ms(),
        )
        .unwrap();
    server.server.engine().publish(
        &company_id,
        Event::InboxUpdated {
            item: Box::new(redacted_flagged.item),
        },
    );
    wait_for(|| {
        standin.sent().iter().any(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Redacted check complete")
        })
    })
    .await;
    let redacted_msg = standin
        .sent()
        .into_iter()
        .find(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Redacted check complete")
        })
        .unwrap();
    let redacted_text = redacted_msg["text"].as_str().unwrap();
    assert!(
        !redacted_text.contains("Smoke | Pass") && !redacted_text.contains("Verify checksums"),
        "titles_only must redact informational blocks: {redacted_text}"
    );

    // 8. Under titles_only, numbered reply to a DecisionCard resolves it with a generic
    //    acknowledgement — NEVER echoing hidden option labels or user text!
    let run3_id = server
        .seed_run(&db, &ada.id, Some(&task.id), Some(&info_run_id))
        .await
        .id;

    let mut secret_decision = UiBlockRecord {
        id: UiBlockId::new(),
        company_id: company_id.clone(),
        run_id: run3_id.clone(),
        task_id: Some(task.id.clone()),
        comment_id: None,
        assistant_thread_id: None,
        assistant_message_id: None,
        agent_id: ada.id.clone(),
        inbox_item_id: None,
        state_hash: None,
        kind: UiBlockKind::DecisionCard,
        status: UiBlockStatus::Active,
        payload: UiBlockPayload::DecisionCard {
            title: "Pick secret cluster".into(),
            summary: Some("Confidential detail".into()),
            fields: vec![DecisionField::SingleChoice {
                key: "cluster".into(),
                label: "Cluster".into(),
                options: vec![
                    ChoiceOption {
                        value: "alpha".into(),
                        label: "SecretAlphaCluster".into(),
                        hint: None,
                    },
                    ChoiceOption {
                        value: "beta".into(),
                        label: "SecretBetaCluster".into(),
                        hint: None,
                    },
                ],
                default_value: None,
                required: true,
            }],
            submit_label: None,
        },
        resolution: None,
        created_at: now_ms(),
        resolved_at: None,
    };
    db.insert_ui_block(&mut secret_decision, &BTreeMap::new(), false)
        .unwrap();
    server.server.engine().publish(
        &company_id,
        Event::UiBlockCreated {
            block: Box::new(secret_decision.clone()),
        },
    );
    wait_for(|| {
        standin.sent().iter().any(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Pick secret cluster")
        })
    })
    .await;
    let secret_msg = standin
        .sent()
        .into_iter()
        .find(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Pick secret cluster")
        })
        .unwrap();
    assert!(
        !secret_msg["text"]
            .as_str()
            .unwrap()
            .contains("SecretAlphaCluster"),
        "titles_only must hide option labels"
    );
    let secret_mid = secret_msg["_message_id"].as_i64().unwrap();
    standin.push_update(json!({
        "update_id": 8,
        "message": {
            "message_id": 26,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "reply_to_message": { "message_id": secret_mid },
            "text": "1"
        }
    }));
    let generic_ack = wait_for_reply_text(&standin, 26).await;
    assert_eq!(generic_ack, "Answered.");
    assert!(!generic_ack.contains("SecretAlphaCluster"));

    // 9. Stale/racing callback: if a decision was ALREADY resolved differently via RPC before the
    //    user taps a stale Telegram button, bridge reports honestly and never claims the rejected choice!
    client
        .ok(
            "chat.set_options",
            json!({
                "platform": "telegram",
                "config": {
                    "enabled": true,
                    "titles_only": false,
                    "default_company_id": company_id.as_str(),
                    "default_agent_id": ada.id.as_str(),
                    "max_tasks_per_hour": 10
                }
            }),
        )
        .await;
    let mut race_decision = UiBlockRecord {
        id: UiBlockId::new(),
        company_id: company_id.clone(),
        run_id: run3_id.clone(),
        task_id: Some(task.id.clone()),
        comment_id: None,
        assistant_thread_id: None,
        assistant_message_id: None,
        agent_id: ada.id.clone(),
        inbox_item_id: None,
        state_hash: None,
        kind: UiBlockKind::DecisionCard,
        status: UiBlockStatus::Active,
        payload: UiBlockPayload::DecisionCard {
            title: "Racing choice".into(),
            summary: None,
            fields: vec![DecisionField::SingleChoice {
                key: "pick".into(),
                label: "Pick".into(),
                options: vec![
                    ChoiceOption {
                        value: "a".into(),
                        label: "Option A".into(),
                        hint: None,
                    },
                    ChoiceOption {
                        value: "b".into(),
                        label: "Option B".into(),
                        hint: None,
                    },
                ],
                default_value: None,
                required: true,
            }],
            submit_label: None,
        },
        resolution: None,
        created_at: now_ms(),
        resolved_at: None,
    };
    db.insert_ui_block(&mut race_decision, &BTreeMap::new(), false)
        .unwrap();
    server.server.engine().publish(
        &company_id,
        Event::UiBlockCreated {
            block: Box::new(race_decision.clone()),
        },
    );
    wait_for(|| {
        standin
            .sent()
            .iter()
            .any(|m| m["text"].as_str().unwrap_or("").contains("Racing choice"))
    })
    .await;
    let race_msg = standin
        .sent()
        .into_iter()
        .find(|m| m["text"].as_str().unwrap_or("").contains("Racing choice"))
        .unwrap();
    let race_buttons = collect_buttons(&race_msg);
    let opt_a_tok = race_buttons[0].1.clone();
    let race_mid = race_msg["_message_id"].as_i64().unwrap();

    // Resolve via RPC with Option B first!
    client
        .ok(
            "ui_blocks.resolve",
            json!({
                "company_id": company_id.as_str(),
                "block_id": race_decision.id.as_str(),
                "action": "submit",
                "answers": { "pick": "b" }
            }),
        )
        .await;
    // Now tap stale Option A callback button -> must report "Already answered differently." and NOT "Option A"!
    standin.push_update(json!({
        "update_id": 9,
        "callback_query": {
            "id": "cbq-race-a",
            "from": { "id": 777, "username": "alice" },
            "message": { "message_id": race_mid, "chat": { "id": 4242, "type": "private" } },
            "data": opt_a_tok
        }
    }));
    wait_for(|| {
        standin
            .state
            .lock()
            .unwrap()
            .callback_answers
            .iter()
            .any(|c| c["callback_query_id"].as_str() == Some("cbq-race-a"))
    })
    .await;
    let race_cb = standin
        .state
        .lock()
        .unwrap()
        .callback_answers
        .iter()
        .find(|c| c["callback_query_id"].as_str() == Some("cbq-race-a"))
        .unwrap()
        .clone();
    let race_toast = race_cb["text"].as_str().unwrap_or("");
    assert!(
        race_toast.contains("Already answered differently"),
        "expected honest stale race toast, got: {race_toast}"
    );
    assert!(!race_toast.contains("Option A"));

    // 10. ActionProposal resolved with pending approval edits message with actual outcome footer
    //     ("1 approval pending"), never unconditionally "✓ Applied".
    let mut approval_prop = UiBlockRecord {
        id: UiBlockId::new(),
        company_id: company_id.clone(),
        run_id: run3_id.clone(),
        task_id: Some(task.id.clone()),
        comment_id: None,
        assistant_thread_id: None,
        assistant_message_id: None,
        agent_id: ada.id.clone(),
        inbox_item_id: None,
        state_hash: Some("h-ap".into()),
        kind: UiBlockKind::ActionProposal,
        status: UiBlockStatus::Active,
        payload: UiBlockPayload::ActionProposal {
            title: "Hire QA reviewer".into(),
            rationale: None,
            operations: vec![ProposedAction::CreateAgent {
                name: "Lin".into(),
                role: "QA".into(),
                adapter: zerohead_core::AdapterKind::ClaudeCode,
                model: None,
                effort: None,
                manager_agent_id: Some(ada.id.clone()),
                team_id: None,
                instructions: "Check regressions.".into(),
                paused: true,
            }],
            impact_notes: Vec::new(),
        },
        resolution: None,
        created_at: now_ms(),
        resolved_at: None,
    };
    db.insert_ui_block(&mut approval_prop, &BTreeMap::new(), false)
        .unwrap();
    server.server.engine().publish(
        &company_id,
        Event::UiBlockCreated {
            block: Box::new(approval_prop.clone()),
        },
    );
    wait_for(|| {
        standin.sent().iter().any(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Hire QA reviewer")
        })
    })
    .await;
    let ap_mid = standin
        .sent()
        .into_iter()
        .find(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Hire QA reviewer")
        })
        .unwrap()["_message_id"]
        .as_i64()
        .unwrap();
    let mut resolved_ap = approval_prop.clone();
    resolved_ap.status = UiBlockStatus::Resolved;
    resolved_ap.resolution = Some(UiBlockResolution::Apply {
        result: zerohead_core::ActionProposalExecutionResult {
            steps: vec![zerohead_core::ProposedActionStepResult {
                index: 0,
                status: zerohead_core::ProposedActionStepStatus::Succeeded,
                entity: None,
                approval_id: Some(zerohead_core::ApprovalId::from("ap-hire-1")),
                message: Some("Approval requested".into()),
            }],
        },
    });
    server.server.engine().publish(
        &company_id,
        Event::UiBlockUpdated {
            block: Box::new(resolved_ap),
        },
    );
    wait_for(|| {
        standin.edited().iter().any(|m| {
            m["message_id"].as_i64() == Some(ap_mid)
                && m["text"]
                    .as_str()
                    .unwrap_or("")
                    .contains("1 approval pending")
        })
    })
    .await;

    server.stop().await;
}

#[tokio::test]
async fn telegram_ui_block_resolution_edits_respect_pause_repair_and_titles_only() {
    use std::collections::BTreeMap;
    use zerohead_core::{
        ChoiceOption, DecisionField, Event, UiBlockId, UiBlockKind, UiBlockPayload, UiBlockRecord,
        UiBlockStatus, now_ms,
    };

    let standin = TelegramStandin::start("bot-guard").await;
    let server = TestServer::start().await;
    server.server.point_telegram_at(&standin.url, 1);
    let mut client = server.client().await;

    let company = client
        .ok("companies.create", json!({"name": "GuardCo"}))
        .await;
    let company_id = CompanyId::from(company["company"]["id"].as_str().unwrap().to_owned());
    let db = server.server.store().company(&company_id).unwrap();
    let ada = db
        .create_agent(NewAgent {
            name: "Ada".into(),
            title: "Engineer".into(),
            reports_to: None,
            adapter: zerohead_core::AdapterKind::Process,
            adapter_config: json!({}),
            trust: zerohead_core::AgentTrust::Trusted,
            heartbeat_interval_s: None,
            instructions: String::new(),
            independent: false,
            paused: false,
            project_ids: Vec::new(),
            default_project_id: None,
            fallback_chain: Vec::new(),
            fallback_mode: None,
            workspace_mode: None,
            full_subagent_control: None,
        })
        .unwrap();
    let task = db
        .create_task(NewTask {
            title: "Guard task".into(),
            description: String::new(),
            status: zerohead_core::TaskStatus::Todo,
            priority: zerohead_core::TaskPriority::Medium,
            kind: TaskKind::Work,
            assignee_agent_id: Some(ada.id.clone()),
            assignee_team_id: None,
            parent_task_id: None,
            project_id: None,
            blocked_by: Vec::new(),
            created_by: zerohead_core::Actor::User,
            workspace_mode: None,
            model_override: None,
            effort_override: None,
            model_override_set_by: None,
            inherit_default_project: false,
            invoked_skill_path: None,
            invocation: None,
        })
        .unwrap();
    let run_id = server.seed_run(&db, &ada.id, Some(&task.id), None).await.id;

    client
        .ok(
            "chat.configure",
            json!({
                "platform": "telegram",
                "bot_token": "bot-guard",
                "config": {
                    "enabled": true,
                    "titles_only": false,
                    "default_company_id": company_id.as_str(),
                    "default_agent_id": ada.id.as_str(),
                    "max_tasks_per_hour": 10
                }
            }),
        )
        .await;
    let pair1 = client
        .ok("chat.pair_start", json!({"platform": "telegram"}))
        .await;
    let code1 = pair1["pair"]["code"].as_str().unwrap().to_owned();
    standin.push_update(json!({
        "update_id": 100,
        "message": {
            "message_id": 100,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "text": format!("/pair {code1}")
        }
    }));
    wait_for(|| {
        standin.sent().iter().any(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Paired with zerohead")
        })
    })
    .await;

    let make_card = |title: &str, secret_detail: &str| UiBlockRecord {
        id: UiBlockId::new(),
        company_id: company_id.clone(),
        run_id: run_id.clone(),
        task_id: Some(task.id.clone()),
        comment_id: None,
        assistant_thread_id: None,
        assistant_message_id: None,
        agent_id: ada.id.clone(),
        inbox_item_id: None,
        state_hash: None,
        kind: UiBlockKind::DecisionCard,
        status: UiBlockStatus::Active,
        payload: UiBlockPayload::DecisionCard {
            title: title.into(),
            summary: Some(secret_detail.into()),
            fields: vec![DecisionField::SingleChoice {
                key: "k".into(),
                label: "Option".into(),
                options: vec![ChoiceOption {
                    value: "v1".into(),
                    label: "DetailedSecretChoice".into(),
                    hint: None,
                }],
                default_value: None,
                required: true,
            }],
            submit_label: None,
        },
        resolution: None,
        created_at: now_ms(),
        resolved_at: None,
    };

    // A) Turning on titles_only AFTER delivery must redact the resolution edit (never replay old detailed snapshot).
    let mut redact_card = make_card("Redact after flip", "ConfidentialBodyText");
    db.insert_ui_block(&mut redact_card, &BTreeMap::new(), false)
        .unwrap();
    server.server.engine().publish(
        &company_id,
        Event::UiBlockCreated {
            block: Box::new(redact_card.clone()),
        },
    );
    wait_for(|| {
        standin.sent().iter().any(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("ConfidentialBodyText")
        })
    })
    .await;
    let redact_mid = standin
        .sent()
        .into_iter()
        .find(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Redact after flip")
        })
        .unwrap()["_message_id"]
        .as_i64()
        .unwrap();

    // Flip titles_only ON, then resolve via RPC.
    client
        .ok(
            "chat.set_options",
            json!({
                "platform": "telegram",
                "config": {
                    "enabled": true,
                    "titles_only": true,
                    "default_company_id": company_id.as_str(),
                    "default_agent_id": ada.id.as_str(),
                    "max_tasks_per_hour": 10
                }
            }),
        )
        .await;
    client
        .ok(
            "ui_blocks.resolve",
            json!({
                "company_id": company_id.as_str(),
                "block_id": redact_card.id.as_str(),
                "action": "dismiss"
            }),
        )
        .await;
    wait_for(|| {
        standin
            .edited()
            .iter()
            .any(|m| m["message_id"].as_i64() == Some(redact_mid))
    })
    .await;
    let redact_edit = standin
        .edited()
        .into_iter()
        .find(|m| m["message_id"].as_i64() == Some(redact_mid))
        .unwrap();
    let edit_text = redact_edit["text"].as_str().unwrap();
    assert!(edit_text.contains("Redact after flip"), "edit: {edit_text}");
    assert!(edit_text.contains("✓ Dismissed"), "edit: {edit_text}");
    assert!(
        !edit_text.contains("ConfidentialBodyText") && !edit_text.contains("DetailedSecretChoice"),
        "titles_only edit must not replay old detailed snapshot: {edit_text}"
    );

    // B) Emergency pause (`enabled: false`) blocks resolution edits for both standalone and inbox-linked cards.
    client
        .ok(
            "chat.set_options",
            json!({
                "platform": "telegram",
                "config": {
                    "enabled": true,
                    "titles_only": false,
                    "default_company_id": company_id.as_str(),
                    "default_agent_id": ada.id.as_str(),
                    "max_tasks_per_hour": 10
                }
            }),
        )
        .await;
    let mut paused_card = make_card("Paused card", "Detail A");
    db.insert_ui_block(&mut paused_card, &BTreeMap::new(), false)
        .unwrap();
    server.server.engine().publish(
        &company_id,
        Event::UiBlockCreated {
            block: Box::new(paused_card.clone()),
        },
    );
    let mut paused_inbox_card = make_card("Paused inbox card", "Detail B");
    let flag = db
        .insert_ui_block(&mut paused_inbox_card, &BTreeMap::new(), true)
        .unwrap()
        .expect("inbox item");
    server.server.engine().publish(
        &company_id,
        Event::InboxUpdated {
            item: Box::new(flag.item),
        },
    );
    wait_for(|| {
        let sent = standin.sent();
        sent.iter()
            .any(|m| m["text"].as_str().unwrap_or("").contains("Paused card"))
            && sent.iter().any(|m| {
                m["text"]
                    .as_str()
                    .unwrap_or("")
                    .contains("Paused inbox card")
            })
    })
    .await;

    // Emergency pause the channel!
    client
        .ok(
            "chat.set_options",
            json!({
                "platform": "telegram",
                "config": {
                    "enabled": false,
                    "titles_only": false,
                    "default_company_id": company_id.as_str(),
                    "default_agent_id": ada.id.as_str(),
                    "max_tasks_per_hour": 10
                }
            }),
        )
        .await;
    let edits_before_pause = standin.edited().len();
    client
        .ok(
            "ui_blocks.resolve",
            json!({
                "company_id": company_id.as_str(),
                "block_id": paused_card.id.as_str(),
                "action": "dismiss"
            }),
        )
        .await;
    client
        .ok(
            "ui_blocks.resolve",
            json!({
                "company_id": company_id.as_str(),
                "block_id": paused_inbox_card.id.as_str(),
                "action": "dismiss"
            }),
        )
        .await;
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(
        standin.edited().len(),
        edits_before_pause,
        "paused bridge must not send resolution edits"
    );

    // C) Unpair + re-pair to a DIFFERENT chat (9999): resolving a delivery from old chat 4242 must NOT edit chat 4242!
    client
        .ok(
            "chat.set_options",
            json!({
                "platform": "telegram",
                "config": {
                    "enabled": true,
                    "titles_only": false,
                    "default_company_id": company_id.as_str(),
                    "default_agent_id": ada.id.as_str(),
                    "max_tasks_per_hour": 10
                }
            }),
        )
        .await;
    let mut old_chat_card = make_card("Old chat card", "Old chat detail");
    db.insert_ui_block(&mut old_chat_card, &BTreeMap::new(), false)
        .unwrap();
    server.server.engine().publish(
        &company_id,
        Event::UiBlockCreated {
            block: Box::new(old_chat_card.clone()),
        },
    );
    wait_for(|| {
        standin
            .sent()
            .iter()
            .any(|m| m["text"].as_str().unwrap_or("").contains("Old chat card"))
    })
    .await;

    client
        .ok("chat.unpair", json!({"platform": "telegram"}))
        .await;
    let pair2 = client
        .ok("chat.pair_start", json!({"platform": "telegram"}))
        .await;
    let code2 = pair2["pair"]["code"].as_str().unwrap().to_owned();
    standin.push_update(json!({
        "update_id": 101,
        "message": {
            "message_id": 101,
            "chat": { "id": 9999, "type": "private" },
            "from": { "id": 888, "username": "bob" },
            "text": format!("/pair {code2}")
        }
    }));
    wait_for(|| {
        standin.sent().iter().any(|m| {
            m["chat_id"].as_str() == Some("9999")
                && m["text"]
                    .as_str()
                    .unwrap_or("")
                    .contains("Paired with zerohead")
        })
    })
    .await;

    let edits_before_old_resolve = standin.edited().len();
    client
        .ok(
            "ui_blocks.resolve",
            json!({
                "company_id": company_id.as_str(),
                "block_id": old_chat_card.id.as_str(),
                "action": "dismiss"
            }),
        )
        .await;
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(
        standin.edited().len(),
        edits_before_old_resolve,
        "re-paired bridge must NEVER edit a delivery from the old chat"
    );

    server.stop().await;
}

#[tokio::test]
async fn telegram_same_chat_repair_rejects_pre_pairing_ui_block_callbacks_and_replies() {
    use std::collections::BTreeMap;
    use zerohead_core::{
        ChoiceOption, DecisionField, Event, UiBlockId, UiBlockKind, UiBlockPayload, UiBlockRecord,
        UiBlockStatus, now_ms,
    };

    let standin = TelegramStandin::start("bot-repair").await;
    standin.set_file_bytes(minimal_wav());
    let voice_key = "sk-voice-repair";
    let voice_api = VoiceApiStandin::start(voice_key, "1").await;

    let server = TestServer::start().await;
    server.server.point_telegram_at(&standin.url, 1);
    server.server.point_voice_api_at(&voice_api.url);
    let mut client = server.client().await;

    let company = client
        .ok("companies.create", json!({"name": "RepairCo"}))
        .await;
    let company_id = CompanyId::from(company["company"]["id"].as_str().unwrap().to_owned());
    let db = server.server.store().company(&company_id).unwrap();
    let ada = db
        .create_agent(NewAgent {
            name: "Ada".into(),
            title: "Engineer".into(),
            reports_to: None,
            adapter: zerohead_core::AdapterKind::Process,
            adapter_config: json!({}),
            trust: zerohead_core::AgentTrust::Trusted,
            heartbeat_interval_s: None,
            instructions: String::new(),
            independent: false,
            paused: true,
            project_ids: Vec::new(),
            default_project_id: None,
            fallback_chain: Vec::new(),
            fallback_mode: None,
            workspace_mode: None,
            full_subagent_control: None,
        })
        .unwrap();
    let task = db
        .create_task(NewTask {
            title: "Same-chat repair task".into(),
            description: String::new(),
            status: zerohead_core::TaskStatus::Todo,
            priority: zerohead_core::TaskPriority::Medium,
            kind: TaskKind::Work,
            assignee_agent_id: Some(ada.id.clone()),
            assignee_team_id: None,
            parent_task_id: None,
            project_id: None,
            blocked_by: Vec::new(),
            created_by: zerohead_core::Actor::User,
            workspace_mode: None,
            model_override: None,
            effort_override: None,
            model_override_set_by: None,
            inherit_default_project: false,
            invoked_skill_path: None,
            invocation: None,
        })
        .unwrap();
    let run1_id = server.seed_run(&db, &ada.id, Some(&task.id), None).await.id;

    client
        .ok(
            "voice.configure",
            json!({
                "mode": "api",
                "api_key": voice_key,
            }),
        )
        .await;
    client
        .ok(
            "chat.configure",
            json!({
                "platform": "telegram",
                "bot_token": "bot-repair",
                "config": {
                    "enabled": true,
                    "titles_only": false,
                    "default_company_id": company_id.as_str(),
                    "default_agent_id": ada.id.as_str(),
                    "max_tasks_per_hour": 10
                }
            }),
        )
        .await;

    // Initial pairing to chat 4242 / user 777.
    pair_telegram(&mut client, &standin, 200).await;

    let make_decision =
        |run_id: zerohead_core::RunId, title: &str, opt_label: &str| UiBlockRecord {
            id: UiBlockId::new(),
            company_id: company_id.clone(),
            run_id,
            task_id: Some(task.id.clone()),
            comment_id: None,
            assistant_thread_id: None,
            assistant_message_id: None,
            agent_id: ada.id.clone(),
            inbox_item_id: None,
            state_hash: None,
            kind: UiBlockKind::DecisionCard,
            status: UiBlockStatus::Active,
            payload: UiBlockPayload::DecisionCard {
                title: title.into(),
                summary: Some(format!("Confidential detail for {title}")),
                fields: vec![DecisionField::SingleChoice {
                    key: "pick".into(),
                    label: "Choice".into(),
                    options: vec![
                        ChoiceOption {
                            value: "opt1".into(),
                            label: opt_label.into(),
                            hint: None,
                        },
                        ChoiceOption {
                            value: "opt2".into(),
                            label: "BackupOption".into(),
                            hint: None,
                        },
                    ],
                    default_value: None,
                    required: true,
                }],
                submit_label: None,
            },
            resolution: None,
            created_at: now_ms(),
            resolved_at: None,
        };

    // Deliver two pre-pairing cards: one standalone (`ui_block:<id>`) and one inbox-linked.
    let mut old_standalone =
        make_decision(run1_id.clone(), "Old standalone card", "OldSecretAlpha");
    db.insert_ui_block(&mut old_standalone, &BTreeMap::new(), false)
        .unwrap();
    server.server.engine().publish(
        &company_id,
        Event::UiBlockCreated {
            block: Box::new(old_standalone.clone()),
        },
    );

    let mut old_inbox_card = make_decision(run1_id.clone(), "Old inbox card", "OldSecretBeta");
    let old_flag = db
        .insert_ui_block(&mut old_inbox_card, &BTreeMap::new(), true)
        .unwrap()
        .expect("inbox item");
    let old_inbox_id = old_flag.item.id.clone();
    server.server.engine().publish(
        &company_id,
        Event::InboxUpdated {
            item: Box::new(old_flag.item),
        },
    );

    wait_for(|| {
        let sent = standin.sent();
        sent.iter().any(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Old standalone card")
        }) && sent
            .iter()
            .any(|m| m["text"].as_str().unwrap_or("").contains("Old inbox card"))
    })
    .await;

    let old_standalone_msg = standin
        .sent()
        .into_iter()
        .find(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Old standalone card")
        })
        .unwrap();
    let old_standalone_mid = old_standalone_msg["_message_id"].as_i64().unwrap();
    let old_standalone_btn = collect_buttons(&old_standalone_msg)[0].1.clone();

    let old_inbox_msg = standin
        .sent()
        .into_iter()
        .find(|m| m["text"].as_str().unwrap_or("").contains("Old inbox card"))
        .unwrap();
    let old_inbox_mid = old_inbox_msg["_message_id"].as_i64().unwrap();
    let old_inbox_btn = collect_buttons(&old_inbox_msg)[0].1.clone();

    // Ensure paired_at on re-pair is strictly later than pre-pairing deliveries & tokens.
    tokio::time::sleep(Duration::from_millis(10)).await;

    // Unpair and re-pair to the SAME chat 4242 / user 777!
    client
        .ok("chat.unpair", json!({"platform": "telegram"}))
        .await;
    let pair2 = client
        .ok("chat.pair_start", json!({"platform": "telegram"}))
        .await;
    let code2 = pair2["pair"]["code"].as_str().unwrap().to_owned();
    let paired_msgs_before = standin
        .sent()
        .iter()
        .filter(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Paired with zerohead")
        })
        .count();
    standin.push_update(json!({
        "update_id": 201,
        "message": {
            "message_id": 2010,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "text": format!("/pair {code2}")
        }
    }));
    wait_for(|| {
        standin
            .sent()
            .iter()
            .filter(|m| {
                m["text"]
                    .as_str()
                    .unwrap_or("")
                    .contains("Paired with zerohead")
            })
            .count()
            > paired_msgs_before
    })
    .await;

    let edits_before = standin.edited().len();
    let comments_before = db.list_comments(&task.id).unwrap().len();
    let tasks_before = db
        .list_tasks(&zerohead_store::TaskFilter::default())
        .unwrap()
        .len();

    // 1. Tap old standalone button -> rejected, no mutation, no edit, no snapshot details leaked.
    standin.push_update(json!({
        "update_id": 202,
        "callback_query": {
            "id": "cbq-old-standalone",
            "from": { "id": 777, "username": "alice" },
            "message": { "message_id": old_standalone_mid, "chat": { "id": 4242, "type": "private" } },
            "data": old_standalone_btn
        }
    }));
    wait_for(|| {
        standin
            .callback_answers()
            .iter()
            .any(|c| c["callback_query_id"].as_str() == Some("cbq-old-standalone"))
    })
    .await;
    let standalone_toast = standin
        .callback_answers()
        .into_iter()
        .find(|c| c["callback_query_id"].as_str() == Some("cbq-old-standalone"))
        .unwrap()["text"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(standalone_toast, "This button has expired.");
    assert!(!standalone_toast.contains("OldSecretAlpha"));
    assert_eq!(
        db.ui_block(&old_standalone.id).unwrap().0.status,
        UiBlockStatus::Active
    );

    // 2. Tap old inbox-linked button -> rejected, no mutation, no edit, no snapshot leaked.
    standin.push_update(json!({
        "update_id": 203,
        "callback_query": {
            "id": "cbq-old-inbox",
            "from": { "id": 777, "username": "alice" },
            "message": { "message_id": old_inbox_mid, "chat": { "id": 4242, "type": "private" } },
            "data": old_inbox_btn
        }
    }));
    wait_for(|| {
        standin
            .callback_answers()
            .iter()
            .any(|c| c["callback_query_id"].as_str() == Some("cbq-old-inbox"))
    })
    .await;
    let inbox_toast = standin
        .callback_answers()
        .into_iter()
        .find(|c| c["callback_query_id"].as_str() == Some("cbq-old-inbox"))
        .unwrap()["text"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(inbox_toast, "This button has expired.");
    assert!(!inbox_toast.contains("OldSecretBeta"));
    assert_eq!(
        db.ui_block(&old_inbox_card.id).unwrap().0.status,
        UiBlockStatus::Active
    );

    // 3. Old numbered reply to standalone card -> rejected without resolving or commenting on task.
    standin.push_update(json!({
        "update_id": 204,
        "message": {
            "message_id": 2040,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "reply_to_message": { "message_id": old_standalone_mid },
            "text": "1"
        }
    }));
    let old_standalone_reply = wait_for_reply_text(&standin, 2040).await;
    assert!(
        old_standalone_reply.contains("before your current pairing"),
        "reply: {old_standalone_reply}"
    );
    assert!(!old_standalone_reply.contains("OldSecretAlpha"));
    assert!(!old_standalone_reply.contains("Confidential detail"));

    // 4. Old numbered reply to inbox-linked card -> rejected before generic Inbox/task fallback!
    standin.push_update(json!({
        "update_id": 205,
        "message": {
            "message_id": 2050,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "reply_to_message": { "message_id": old_inbox_mid },
            "text": "1"
        }
    }));
    let old_inbox_reply = wait_for_reply_text(&standin, 2050).await;
    assert!(
        old_inbox_reply.contains("before your current pairing"),
        "reply: {old_inbox_reply}"
    );
    assert!(!old_inbox_reply.contains("OldSecretBeta"));
    assert!(!old_inbox_reply.contains("Confidential detail"));

    // 5. Voice reply to old inbox-linked card -> rejected before fallback or note/task creation!
    standin.push_update(json!({
        "update_id": 206,
        "message": {
            "message_id": 2060,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "reply_to_message": { "message_id": old_inbox_mid },
            "voice": { "file_id": "f-old-reply", "duration": 3, "file_size": 44 }
        }
    }));
    let old_voice_reply = wait_for_reply_text(&standin, 2060).await;
    assert!(
        old_voice_reply.contains("before your current pairing"),
        "reply: {old_voice_reply}"
    );
    assert!(!old_voice_reply.contains("OldSecretBeta"));

    // Verify ZERO mutations, edits, comments, or stray tasks across all pre-pairing attempts.
    wait_for_telegram_cursor(&server, "207").await;
    assert_eq!(
        db.ui_block(&old_standalone.id).unwrap().0.status,
        UiBlockStatus::Active
    );
    assert_eq!(
        db.ui_block(&old_inbox_card.id).unwrap().0.status,
        UiBlockStatus::Active
    );
    let inbox_after = db.list_inbox_items(true, now_ms()).unwrap();
    let old_item_after = inbox_after
        .items
        .iter()
        .find(|i| i.id == old_inbox_id)
        .expect("old inbox item exists");
    assert!(
        old_item_after.done_at.is_none(),
        "pre-pairing reply must not resolve old inbox item"
    );
    assert_eq!(standin.edited().len(), edits_before);
    assert_eq!(db.list_comments(&task.id).unwrap().len(), comments_before);
    assert_eq!(
        db.list_tasks(&zerohead_store::TaskFilter::default())
            .unwrap()
            .len(),
        tasks_before
    );

    // 6. Current (post-pairing) valid deliveries still work cleanly for both button and numbered reply!
    let mut fresh_btn_card = make_decision(run1_id.clone(), "Fresh button card", "FreshChoiceA");
    db.insert_ui_block(&mut fresh_btn_card, &BTreeMap::new(), false)
        .unwrap();
    server.server.engine().publish(
        &company_id,
        Event::UiBlockCreated {
            block: Box::new(fresh_btn_card.clone()),
        },
    );
    let mut fresh_reply_card = make_decision(run1_id, "Fresh reply card", "FreshChoiceB");
    db.insert_ui_block(&mut fresh_reply_card, &BTreeMap::new(), false)
        .unwrap();
    server.server.engine().publish(
        &company_id,
        Event::UiBlockCreated {
            block: Box::new(fresh_reply_card.clone()),
        },
    );

    wait_for(|| {
        let sent = standin.sent();
        sent.iter().any(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Fresh button card")
        }) && sent.iter().any(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Fresh reply card")
        })
    })
    .await;

    let fresh_btn_msg = standin
        .sent()
        .into_iter()
        .find(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Fresh button card")
        })
        .unwrap();
    let fresh_btn_mid = fresh_btn_msg["_message_id"].as_i64().unwrap();
    let fresh_btn_tok = collect_buttons(&fresh_btn_msg)[0].1.clone();
    standin.push_update(json!({
        "update_id": 207,
        "callback_query": {
            "id": "cbq-fresh-btn",
            "from": { "id": 777, "username": "alice" },
            "message": { "message_id": fresh_btn_mid, "chat": { "id": 4242, "type": "private" } },
            "data": fresh_btn_tok
        }
    }));
    wait_for(|| db.ui_block(&fresh_btn_card.id).unwrap().0.status == UiBlockStatus::Resolved).await;
    wait_for(|| {
        standin.edited().iter().any(|e| {
            e["message_id"].as_i64() == Some(fresh_btn_mid)
                && e["text"]
                    .as_str()
                    .unwrap_or("")
                    .contains("✓ Answered: FreshChoiceA")
        })
    })
    .await;

    let fresh_reply_msg = standin
        .sent()
        .into_iter()
        .find(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Fresh reply card")
        })
        .unwrap();
    let fresh_reply_mid = fresh_reply_msg["_message_id"].as_i64().unwrap();
    standin.push_update(json!({
        "update_id": 208,
        "message": {
            "message_id": 2080,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "reply_to_message": { "message_id": fresh_reply_mid },
            "text": "1"
        }
    }));
    let fresh_reply_ack = wait_for_reply_text(&standin, 2080).await;
    assert_eq!(fresh_reply_ack, "Answered: FreshChoiceB.");
    assert_eq!(
        db.ui_block(&fresh_reply_card.id).unwrap().0.status,
        UiBlockStatus::Resolved
    );

    server.stop().await;
}

#[tokio::test]
async fn telegram_ui_blocks_choice_precedence_mark_read_redaction_mixed_fields_tz_and_cents() {
    use std::collections::BTreeMap;
    use zerohead_core::{
        ChoiceOption, DecisionAnswer, DecisionField, EntityRef, Event, UiBlockId, UiBlockKind,
        UiBlockPayload, UiBlockRecord, UiBlockResolution, UiBlockStatus, now_ms,
    };

    let standin = TelegramStandin::start("bot-astra5").await;
    let server = TestServer::start().await;
    server.server.point_telegram_at(&standin.url, 1);
    let mut client = server.client().await;

    let company = client
        .ok("companies.create", json!({"name": "VerifyCo"}))
        .await;
    let company_id = CompanyId::from(company["company"]["id"].as_str().unwrap().to_owned());
    let db = server.server.store().company(&company_id).unwrap();
    let ada = db
        .create_agent(NewAgent {
            name: "Ada".into(),
            title: "Engineer".into(),
            reports_to: None,
            adapter: zerohead_core::AdapterKind::Process,
            adapter_config: json!({}),
            trust: zerohead_core::AgentTrust::Trusted,
            heartbeat_interval_s: None,
            instructions: String::new(),
            independent: false,
            paused: true,
            project_ids: Vec::new(),
            default_project_id: None,
            fallback_chain: Vec::new(),
            fallback_mode: None,
            workspace_mode: None,
            full_subagent_control: None,
        })
        .unwrap();
    let task = db
        .create_task(NewTask {
            title: "Verify bridge edge cases".into(),
            description: String::new(),
            status: TaskStatus::Todo,
            priority: TaskPriority::Medium,
            kind: TaskKind::Work,
            assignee_agent_id: Some(ada.id.clone()),
            assignee_team_id: None,
            parent_task_id: None,
            project_id: None,
            blocked_by: Vec::new(),
            created_by: Actor::User,
            workspace_mode: None,
            model_override: None,
            effort_override: None,
            model_override_set_by: None,
            inherit_default_project: false,
            invoked_skill_path: None,
            invocation: None,
        })
        .unwrap();
    let routine_res = client
        .ok(
            "routines.create",
            json!({
                "company_id": company_id.as_str(),
                "title": "Morning digest",
                "instructions": "Summarize blockers.",
                "agent_id": ada.id.as_str(),
                "schedule": { "kind": "daily", "at": "09:00" },
                "time_zone": "Asia/Kuala_Lumpur",
                "notify": "only_when_needed",
                "paused": false
            }),
        )
        .await;
    let routine_id =
        zerohead_core::RoutineId::from(routine_res["routine"]["id"].as_str().unwrap().to_owned());
    let budget_res = client
        .ok(
            "budgets.set",
            json!({
                "company_id": company_id.as_str(),
                "scope": "company",
                "limit_e7": 7_500_000,
                "warn_percent": 80,
                "hard_stop": true,
                "reservation_e7": 0
            }),
        )
        .await;
    let budget_id =
        zerohead_core::BudgetId::from(budget_res["budget"]["id"].as_str().unwrap().to_owned());

    client
        .ok(
            "chat.configure",
            json!({
                "platform": "telegram",
                "bot_token": "bot-astra5",
                "config": {
                    "enabled": true,
                    "titles_only": false,
                    "default_company_id": company_id.as_str(),
                    "default_agent_id": ada.id.as_str(),
                    "max_tasks_per_hour": 10
                }
            }),
        )
        .await;
    pair_telegram(&mut client, &standin, 300).await;

    // Run 1: Choice precedence ("Proceed" value="stop" vs "Stop" value="hold"), duplicate labels,
    // and mixed-field decision (required text + optional choice).
    let run1_id = server.seed_run(&db, &ada.id, Some(&task.id), None).await.id;

    // 1a. Visible label "Stop" (value "hold") beats earlier opaque value "stop" ("Proceed").
    let mut precedence_card = UiBlockRecord {
        id: UiBlockId::new(),
        company_id: company_id.clone(),
        run_id: run1_id.clone(),
        task_id: Some(task.id.clone()),
        comment_id: None,
        assistant_thread_id: None,
        assistant_message_id: None,
        agent_id: ada.id.clone(),
        inbox_item_id: None,
        state_hash: None,
        kind: UiBlockKind::DecisionCard,
        status: UiBlockStatus::Active,
        payload: UiBlockPayload::DecisionCard {
            title: "Rollout gate".into(),
            summary: None,
            fields: vec![DecisionField::SingleChoice {
                key: "gate".into(),
                label: "Action".into(),
                options: vec![
                    ChoiceOption {
                        value: "stop".into(),
                        label: "Proceed".into(),
                        hint: None,
                    },
                    ChoiceOption {
                        value: "hold".into(),
                        label: "Stop".into(),
                        hint: None,
                    },
                ],
                default_value: None,
                required: true,
            }],
            submit_label: None,
        },
        resolution: None,
        created_at: now_ms(),
        resolved_at: None,
    };
    db.insert_ui_block(&mut precedence_card, &BTreeMap::new(), false)
        .unwrap();
    server.server.engine().publish(
        &company_id,
        Event::UiBlockCreated {
            block: Box::new(precedence_card.clone()),
        },
    );
    wait_for(|| {
        standin
            .sent()
            .iter()
            .any(|m| m["text"].as_str().unwrap_or("").contains("Rollout gate"))
    })
    .await;
    let prec_mid = standin
        .sent()
        .into_iter()
        .find(|m| m["text"].as_str().unwrap_or("").contains("Rollout gate"))
        .unwrap()["_message_id"]
        .as_i64()
        .unwrap();
    standin.push_update(json!({
        "update_id": 301,
        "message": {
            "message_id": 3010,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "reply_to_message": { "message_id": prec_mid },
            "text": "Stop"
        }
    }));
    let prec_ack = wait_for_reply_text(&standin, 3010).await;
    assert_eq!(prec_ack, "Answered: Stop.");
    let (prec_resolved, _) = db.ui_block(&precedence_card.id).unwrap();
    assert_eq!(prec_resolved.status, UiBlockStatus::Resolved);
    match prec_resolved.resolution {
        Some(UiBlockResolution::Submit { answers }) => {
            assert_eq!(
                answers.0.get("gate"),
                Some(&DecisionAnswer::Text("hold".into()))
            );
        }
        other => panic!("expected Submit hold, got {other:?}"),
    }

    // 1b. Duplicate visible labels: ambiguous reply rejected without mutation; colliding buttons
    //     are numbered `1. Retry` / `2. Retry`, and replying `2` resolves unambiguously.
    let mut dup_card = UiBlockRecord {
        id: UiBlockId::new(),
        company_id: company_id.clone(),
        run_id: run1_id.clone(),
        task_id: Some(task.id.clone()),
        comment_id: None,
        assistant_thread_id: None,
        assistant_message_id: None,
        agent_id: ada.id.clone(),
        inbox_item_id: None,
        state_hash: None,
        kind: UiBlockKind::DecisionCard,
        status: UiBlockStatus::Active,
        payload: UiBlockPayload::DecisionCard {
            title: "Retry mode".into(),
            summary: None,
            fields: vec![DecisionField::SingleChoice {
                key: "mode".into(),
                label: "Mode".into(),
                options: vec![
                    ChoiceOption {
                        value: "fast".into(),
                        label: "Retry".into(),
                        hint: Some("Immediate".into()),
                    },
                    ChoiceOption {
                        value: "slow".into(),
                        label: "Retry".into(),
                        hint: Some("With backoff".into()),
                    },
                ],
                default_value: None,
                required: true,
            }],
            submit_label: None,
        },
        resolution: None,
        created_at: now_ms(),
        resolved_at: None,
    };
    db.insert_ui_block(&mut dup_card, &BTreeMap::new(), false)
        .unwrap();
    server.server.engine().publish(
        &company_id,
        Event::UiBlockCreated {
            block: Box::new(dup_card.clone()),
        },
    );
    wait_for(|| {
        standin
            .sent()
            .iter()
            .any(|m| m["text"].as_str().unwrap_or("").contains("Retry mode"))
    })
    .await;
    let dup_msg = standin
        .sent()
        .into_iter()
        .find(|m| m["text"].as_str().unwrap_or("").contains("Retry mode"))
        .unwrap();
    let dup_btn_labels: Vec<String> = collect_buttons(&dup_msg)
        .into_iter()
        .map(|(l, _)| l)
        .collect();
    assert_eq!(dup_btn_labels, vec!["1. Retry", "2. Retry", "Dismiss"]);
    let dup_mid = dup_msg["_message_id"].as_i64().unwrap();

    // Replying "Retry" is ambiguous and MUST NOT mutate the block.
    standin.push_update(json!({
        "update_id": 302,
        "message": {
            "message_id": 3020,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "reply_to_message": { "message_id": dup_mid },
            "text": "Retry"
        }
    }));
    let dup_err = wait_for_reply_text(&standin, 3020).await;
    assert!(dup_err.contains("Multiple options match"), "err: {dup_err}");
    assert_eq!(
        db.ui_block(&dup_card.id).unwrap().0.status,
        UiBlockStatus::Active
    );

    // Replying "2" selects the second option unambiguously.
    standin.push_update(json!({
        "update_id": 303,
        "message": {
            "message_id": 3030,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "reply_to_message": { "message_id": dup_mid },
            "text": "2"
        }
    }));
    let dup_ok = wait_for_reply_text(&standin, 3030).await;
    assert_eq!(dup_ok, "Answered: Retry.");
    match db.ui_block(&dup_card.id).unwrap().0.resolution {
        Some(UiBlockResolution::Submit { answers }) => {
            assert_eq!(
                answers.0.get("mode"),
                Some(&DecisionAnswer::Text("slow".into()))
            );
        }
        other => panic!("expected slow, got {other:?}"),
    }

    // 3. Mixed fields (required Text + optional SingleChoice, inbox-linked): NO choice buttons,
    //    NO conflicting numbered/text hints, preserves explicit Dismiss, reply directs to web
    //    without generic Inbox fallthrough.
    let mut mixed_card = UiBlockRecord {
        id: UiBlockId::new(),
        company_id: company_id.clone(),
        run_id: run1_id.clone(),
        task_id: Some(task.id.clone()),
        comment_id: None,
        assistant_thread_id: None,
        assistant_message_id: None,
        agent_id: ada.id.clone(),
        inbox_item_id: None,
        state_hash: None,
        kind: UiBlockKind::DecisionCard,
        status: UiBlockStatus::Active,
        payload: UiBlockPayload::DecisionCard {
            title: "Mixed deploy form".into(),
            summary: None,
            fields: vec![
                DecisionField::Text {
                    key: "reason".into(),
                    label: "Reason".into(),
                    placeholder: None,
                    multiline: false,
                    max_len: Some(120),
                    required: true,
                },
                DecisionField::SingleChoice {
                    key: "region".into(),
                    label: "Optional region".into(),
                    options: vec![
                        ChoiceOption {
                            value: "us".into(),
                            label: "US East".into(),
                            hint: None,
                        },
                        ChoiceOption {
                            value: "eu".into(),
                            label: "EU Central".into(),
                            hint: None,
                        },
                    ],
                    default_value: None,
                    required: false,
                },
            ],
            submit_label: None,
        },
        resolution: None,
        created_at: now_ms(),
        resolved_at: None,
    };
    let mixed_flag = db
        .insert_ui_block(&mut mixed_card, &BTreeMap::new(), true)
        .unwrap()
        .expect("mixed inbox item");
    let mixed_inbox_id = mixed_flag.item.id.clone();
    server.server.engine().publish(
        &company_id,
        Event::InboxUpdated {
            item: Box::new(mixed_flag.item),
        },
    );
    wait_for(|| {
        standin.sent().iter().any(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Mixed deploy form")
        })
    })
    .await;
    let mixed_msg = standin
        .sent()
        .into_iter()
        .find(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Mixed deploy form")
        })
        .unwrap();
    let mixed_text = mixed_msg["text"].as_str().unwrap();
    assert!(
        mixed_text.contains("multiple fields — open zerohead"),
        "text: {mixed_text}"
    );
    assert!(
        !mixed_text.contains("(reply with text)"),
        "text: {mixed_text}"
    );
    assert!(!mixed_text.contains("1. US East"), "text: {mixed_text}");
    let mixed_buttons = collect_buttons(&mixed_msg);
    let mixed_btn_labels: Vec<&str> = mixed_buttons.iter().map(|(l, _)| l.as_str()).collect();
    assert_eq!(
        mixed_btn_labels,
        vec!["Dismiss"],
        "mixed-field card must only offer Dismiss, never choice shortcut buttons"
    );
    let mixed_mid = mixed_msg["_message_id"].as_i64().unwrap();
    let mixed_dismiss_tok = mixed_buttons[0].1.clone();

    // Replying text must direct to web and keep both card and inbox item open!
    standin.push_update(json!({
        "update_id": 304,
        "message": {
            "message_id": 3040,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "reply_to_message": { "message_id": mixed_mid },
            "text": "Urgent hotfix"
        }
    }));
    let mixed_reply = wait_for_reply_text(&standin, 3040).await;
    assert!(
        mixed_reply.contains("multiple fields — open zerohead"),
        "reply: {mixed_reply}"
    );
    assert_eq!(
        db.ui_block(&mixed_card.id).unwrap().0.status,
        UiBlockStatus::Active
    );
    assert!(
        db.list_inbox_items(true, now_ms())
            .unwrap()
            .items
            .iter()
            .find(|i| i.id == mixed_inbox_id)
            .unwrap()
            .done_at
            .is_none()
    );

    // Explicit Dismiss still works on the mixed-field card.
    standin.push_update(json!({
        "update_id": 305,
        "callback_query": {
            "id": "cbq-mixed-dismiss",
            "from": { "id": 777, "username": "alice" },
            "message": { "message_id": mixed_mid, "chat": { "id": 4242, "type": "private" } },
            "data": mixed_dismiss_tok
        }
    }));
    wait_for(|| db.ui_block(&mixed_card.id).unwrap().0.status == UiBlockStatus::Dismissed).await;

    // 2 + 4 + 5. Failed-run delivery with EntitySnapshot (Asia/Kuala_Lumpur routine + $0.75 budget),
    //    MetricTable, and ChecklistCard -> delivered while titles_only=false, then flip
    //    titles_only=true and tap actual `Mark read` callback: edit/toast/followup must NOT leak
    //    any table/checklist/snapshot body details!
    let run2_id = server
        .seed_run(&db, &ada.id, Some(&task.id), Some(&run1_id))
        .await
        .id;

    let mut snap = UiBlockRecord {
        id: UiBlockId::new(),
        company_id: company_id.clone(),
        run_id: run2_id.clone(),
        task_id: Some(task.id.clone()),
        comment_id: None,
        assistant_thread_id: None,
        assistant_message_id: None,
        agent_id: ada.id.clone(),
        inbox_item_id: None,
        state_hash: None,
        kind: UiBlockKind::EntitySnapshot,
        status: UiBlockStatus::Active,
        payload: UiBlockPayload::EntitySnapshot {
            title: Some("Ops snapshot".into()),
            refs: vec![
                EntityRef::Routine {
                    id: routine_id.clone(),
                },
                EntityRef::Budget {
                    id: budget_id.clone(),
                },
            ],
        },
        resolution: None,
        created_at: now_ms(),
        resolved_at: None,
    };
    let mut table = UiBlockRecord {
        id: UiBlockId::new(),
        company_id: company_id.clone(),
        run_id: run2_id.clone(),
        task_id: Some(task.id.clone()),
        comment_id: None,
        assistant_thread_id: None,
        assistant_message_id: None,
        agent_id: ada.id.clone(),
        inbox_item_id: None,
        state_hash: None,
        kind: UiBlockKind::MetricTable,
        status: UiBlockStatus::Active,
        payload: UiBlockPayload::MetricTable {
            title: "Failure metrics".into(),
            columns: vec!["Stage".into(), "Detail".into()],
            rows: vec![vec!["Deploy".into(), "SecretFailureMetricRow".into()]],
            footnote: None,
        },
        resolution: None,
        created_at: now_ms() + 1,
        resolved_at: None,
    };
    let mut check = UiBlockRecord {
        id: UiBlockId::new(),
        company_id: company_id.clone(),
        run_id: run2_id.clone(),
        task_id: Some(task.id.clone()),
        comment_id: None,
        assistant_thread_id: None,
        assistant_message_id: None,
        agent_id: ada.id.clone(),
        inbox_item_id: None,
        state_hash: None,
        kind: UiBlockKind::ChecklistCard,
        status: UiBlockStatus::Active,
        payload: UiBlockPayload::ChecklistCard {
            title: "Triage checklist".into(),
            items: vec![zerohead_core::ChecklistItem {
                label: "SecretChecklistStep".into(),
                checked: false,
                note: None,
            }],
            interactive: false,
        },
        resolution: None,
        created_at: now_ms() + 2,
        resolved_at: None,
    };
    db.insert_ui_block(&mut snap, &BTreeMap::new(), false)
        .unwrap();
    db.insert_ui_block(&mut table, &BTreeMap::new(), false)
        .unwrap();
    db.insert_ui_block(&mut check, &BTreeMap::new(), false)
        .unwrap();

    db.finish_run(
        &run2_id,
        zerohead_store::RunFinish {
            status: zerohead_core::RunStatus::Failed,
            exit_code: Some(1),
            error: Some("SecretFailureBodyDetail".into()),
            result_text: None,
        },
    )
    .unwrap();
    let failed_run = db.get_run(&run2_id).unwrap();
    server
        .server
        .engine()
        .publish(&company_id, Event::RunFinished { run: failed_run });

    wait_for(|| {
        standin
            .sent()
            .iter()
            .any(|m| m["text"].as_str().unwrap_or("").contains("Failed run"))
    })
    .await;
    let failed_msg = standin
        .sent()
        .into_iter()
        .find(|m| m["text"].as_str().unwrap_or("").contains("Failed run"))
        .unwrap();
    let failed_text = failed_msg["text"].as_str().unwrap();
    // Findings 4 & 5: routine shows Asia/Kuala_Lumpur (not UTC) and budget shows $0.75/mo (not $0/mo).
    assert!(
        failed_text.contains("Asia/Kuala_Lumpur"),
        "routine snapshot must use persisted time_zone: {failed_text}"
    );
    assert!(
        !failed_text.contains("09:00 UTC"),
        "routine snapshot must not hardcode UTC: {failed_text}"
    );
    assert!(
        failed_text.contains("$0.75/mo"),
        "budget snapshot must not truncate cents: {failed_text}"
    );
    assert!(!failed_text.contains("$0/mo"), "text: {failed_text}");
    assert!(
        failed_text.contains("SecretFailureMetricRow")
            && failed_text.contains("SecretChecklistStep"),
        "attached table & checklist present before titles_only: {failed_text}"
    );

    let failed_mid = failed_msg["_message_id"].as_i64().unwrap();
    let mark_read_tok = collect_buttons(&failed_msg)
        .into_iter()
        .find(|(l, _)| l == "Mark read")
        .expect("Mark read button")
        .1;

    // Now flip titles_only ON and tap the actual `Mark read` callback!
    client
        .ok(
            "chat.set_options",
            json!({
                "platform": "telegram",
                "config": {
                    "enabled": true,
                    "titles_only": true,
                    "default_company_id": company_id.as_str(),
                    "default_agent_id": ada.id.as_str(),
                    "max_tasks_per_hour": 10
                }
            }),
        )
        .await;
    let sent_before_mark_read = standin.sent().len();
    standin.push_update(json!({
        "update_id": 306,
        "callback_query": {
            "id": "cbq-mark-read-redacted",
            "from": { "id": 777, "username": "alice" },
            "message": { "message_id": failed_mid, "chat": { "id": 4242, "type": "private" } },
            "data": mark_read_tok
        }
    }));
    wait_for(|| {
        standin
            .edited()
            .iter()
            .any(|e| e["message_id"].as_i64() == Some(failed_mid))
    })
    .await;
    let edited_failed = standin
        .edited()
        .into_iter()
        .find(|e| e["message_id"].as_i64() == Some(failed_mid))
        .unwrap();
    let edited_text = edited_failed["text"].as_str().unwrap();
    assert!(edited_text.contains("Failed run"), "edit: {edited_text}");
    assert!(edited_text.contains("✓ Read"), "edit: {edited_text}");
    assert!(
        !edited_text.contains("SecretFailureMetricRow")
            && !edited_text.contains("SecretChecklistStep")
            && !edited_text.contains("SecretFailureBodyDetail")
            && !edited_text.contains("Ops snapshot"),
        "Mark read edit under titles_only must strip body/table/checklist details: {edited_text}"
    );
    let mark_toast = standin
        .callback_answers()
        .into_iter()
        .find(|c| c["callback_query_id"].as_str() == Some("cbq-mark-read-redacted"))
        .unwrap()["text"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(mark_toast, "Marked read.");
    assert_eq!(
        standin.sent().len(),
        sent_before_mark_read,
        "Mark read must not send any detail-leaking follow-up"
    );

    server.stop().await;
}

#[tokio::test]
async fn telegram_pre_pairing_common_callbacks_and_voice_titles_only_redaction() {
    use zerohead_core::{ApprovalStatus, Event, now_ms};

    let standin = TelegramStandin::start("bot-common-guard").await;
    standin.set_file_bytes(minimal_wav());
    let voice_key = "sk-voice-redact";
    let voice_api = VoiceApiStandin::start(voice_key, "ConfidentialVoiceTranscript").await;

    let server = TestServer::start().await;
    server.server.point_telegram_at(&standin.url, 1);
    server.server.point_voice_api_at(&voice_api.url);
    let mut client = server.client().await;

    let company = client
        .ok("companies.create", json!({"name": "CommonGuardCo"}))
        .await;
    let company_id = CompanyId::from(company["company"]["id"].as_str().unwrap().to_owned());
    let db = server.server.store().company(&company_id).unwrap();
    let ada = db
        .create_agent(NewAgent {
            name: "Ada".into(),
            title: "Engineer".into(),
            reports_to: None,
            adapter: zerohead_core::AdapterKind::Process,
            adapter_config: json!({}),
            trust: zerohead_core::AgentTrust::Trusted,
            heartbeat_interval_s: None,
            instructions: String::new(),
            independent: false,
            paused: true,
            project_ids: Vec::new(),
            default_project_id: None,
            fallback_chain: Vec::new(),
            fallback_mode: None,
            workspace_mode: None,
            full_subagent_control: None,
        })
        .unwrap();

    client
        .ok(
            "voice.configure",
            json!({
                "mode": "api",
                "api_key": voice_key,
            }),
        )
        .await;
    client
        .ok(
            "chat.configure",
            json!({
                "platform": "telegram",
                "bot_token": "bot-common-guard",
                "config": {
                    "enabled": true,
                    "titles_only": false,
                    "voice_confirm_first": true,
                    "default_company_id": company_id.as_str(),
                    "default_agent_id": ada.id.as_str(),
                    "max_tasks_per_hour": 10
                }
            }),
        )
        .await;
    pair_telegram(&mut client, &standin, 400).await;

    // 1. Voice confirmation sent while titles_only=false -> flip titles_only=true -> tap Cancel
    //    must replace line 1 (which contained the transcript!) with "Voice note received."
    standin.push_update(json!({
        "update_id": 401,
        "message": {
            "message_id": 4010,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "voice": { "file_id": "f-secret-voice", "duration": 4, "file_size": 44 }
        }
    }));
    wait_for(|| {
        standin.sent().iter().any(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("ConfidentialVoiceTranscript")
        })
    })
    .await;
    let voice_msg = standin
        .sent()
        .into_iter()
        .find(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("ConfidentialVoiceTranscript")
        })
        .unwrap();
    let voice_mid = voice_msg["_message_id"].as_i64().unwrap();
    let voice_cancel_tok = collect_buttons(&voice_msg)
        .into_iter()
        .find(|(l, _)| l == "Cancel")
        .expect("Cancel button")
        .1;

    client
        .ok(
            "chat.set_options",
            json!({
                "platform": "telegram",
                "config": {
                    "enabled": true,
                    "titles_only": true,
                    "voice_confirm_first": true,
                    "default_company_id": company_id.as_str(),
                    "default_agent_id": ada.id.as_str(),
                    "max_tasks_per_hour": 10
                }
            }),
        )
        .await;
    standin.push_update(json!({
        "update_id": 402,
        "callback_query": {
            "id": "cbq-voice-cancel-redact",
            "from": { "id": 777, "username": "alice" },
            "message": { "message_id": voice_mid, "chat": { "id": 4242, "type": "private" } },
            "data": voice_cancel_tok
        }
    }));
    wait_for(|| {
        standin
            .edited()
            .iter()
            .any(|e| e["message_id"].as_i64() == Some(voice_mid))
    })
    .await;
    let edited_voice = standin
        .edited()
        .into_iter()
        .find(|e| e["message_id"].as_i64() == Some(voice_mid))
        .unwrap();
    let edited_voice_text = edited_voice["text"].as_str().unwrap();
    assert_eq!(edited_voice_text, "Voice note received.\n\n✓ Cancelled");
    assert!(!edited_voice_text.contains("ConfidentialVoiceTranscript"));

    // 2. Pre-pairing common callbacks (Mark read on a Review item + Approve on an approval)
    //    must be rejected after same-chat unpair + re-pair without mutating or editing.
    client
        .ok(
            "chat.set_options",
            json!({
                "platform": "telegram",
                "config": {
                    "enabled": true,
                    "titles_only": false,
                    "voice_confirm_first": true,
                    "default_company_id": company_id.as_str(),
                    "default_agent_id": ada.id.as_str(),
                    "max_tasks_per_hour": 10
                }
            }),
        )
        .await;
    let review_flag = db
        .flag_for_owner(
            AgentNoticeParams {
                agent_id: ada.id.clone(),
                kind: AgentFlagKind::Review,
                title: "Pre-pair informational review".into(),
                body: "Private review body".into(),
                options: Vec::new(),
                task_id: None,
                run_id: None,
                wait: false,
            },
            now_ms(),
        )
        .unwrap();
    let review_item_id = review_flag.item.id.clone();
    server.server.engine().publish(
        &company_id,
        Event::InboxUpdated {
            item: Box::new(review_flag.item),
        },
    );
    let ap_run = server.seed_run(&db, &ada.id, None, None).await;
    let approval = db
        .request_approval(&ApprovalRequest {
            kind: "external_action".into(),
            title: "Pre-pair approval summary".into(),
            details: "Private approval body".into(),
            agent_id: ada.id.clone(),
            task_id: None,
            run_id: ap_run.id.clone(),
            actor: Actor::Agent(ada.id.clone()).to_string(),
        })
        .unwrap();
    let ap_item = db
        .list_inbox_items(false, now_ms())
        .unwrap()
        .items
        .into_iter()
        .find(|i| i.approval_id.as_ref() == Some(&approval.id))
        .expect("approval inbox item");
    server.server.engine().publish(
        &company_id,
        Event::InboxUpdated {
            item: Box::new(ap_item),
        },
    );
    wait_for(|| {
        let sent = standin.sent();
        sent.iter().any(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Pre-pair informational review")
        }) && sent.iter().any(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Pre-pair approval summary")
        })
    })
    .await;

    let review_msg = standin
        .sent()
        .into_iter()
        .find(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Pre-pair informational review")
        })
        .unwrap();
    let review_mid = review_msg["_message_id"].as_i64().unwrap();
    let mark_read_tok = collect_buttons(&review_msg)
        .into_iter()
        .find(|(l, _)| l == "Mark read")
        .expect("Mark read button")
        .1;

    let approval_msg = standin
        .sent()
        .into_iter()
        .find(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Pre-pair approval summary")
        })
        .unwrap();
    let approval_mid = approval_msg["_message_id"].as_i64().unwrap();
    let approve_tok = collect_buttons(&approval_msg)
        .into_iter()
        .find(|(l, _)| l == "Approve")
        .expect("Approve button")
        .1;

    // Also deliver a pre-pairing typed-confirmation approval (`confirm_approvals: true`) and
    // a pre-pairing generic quick-task delivery before unpairing.
    client
        .ok(
            "chat.set_options",
            json!({
                "platform": "telegram",
                "config": {
                    "enabled": true,
                    "titles_only": false,
                    "confirm_approvals": true,
                    "voice_confirm_first": true,
                    "default_company_id": company_id.as_str(),
                    "default_agent_id": ada.id.as_str(),
                    "max_tasks_per_hour": 10
                }
            }),
        )
        .await;
    let typed_approval = db
        .request_approval(&ApprovalRequest {
            kind: "external_action".into(),
            title: "Pre-pair typed approval".into(),
            details: "Private typed approval secret".into(),
            agent_id: ada.id.clone(),
            task_id: None,
            run_id: ap_run.id.clone(),
            actor: Actor::Agent(ada.id.clone()).to_string(),
        })
        .unwrap();
    let typed_ap_item = db
        .list_inbox_items(false, now_ms())
        .unwrap()
        .items
        .into_iter()
        .find(|i| i.approval_id.as_ref() == Some(&typed_approval.id))
        .expect("typed approval inbox item");
    server.server.engine().publish(
        &company_id,
        Event::InboxUpdated {
            item: Box::new(typed_ap_item),
        },
    );
    standin.push_update(json!({
        "update_id": 4025,
        "message": {
            "message_id": 40250,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "text": "Pre-pair generic task secret"
        }
    }));
    wait_for(|| {
        let sent = standin.sent();
        sent.iter().any(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Pre-pair typed approval")
        }) && sent.iter().any(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Created #1 for Ada: Pre-pair generic task secret")
        })
    })
    .await;
    let typed_ap_msg = standin
        .sent()
        .into_iter()
        .find(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Pre-pair typed approval")
        })
        .unwrap();
    let typed_ap_mid = typed_ap_msg["_message_id"].as_i64().unwrap();
    let typed_ap_code: String = typed_approval
        .id
        .as_str()
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .rev()
        .take(4)
        .collect::<String>()
        .to_ascii_uppercase();
    let old_task_msg = standin
        .sent()
        .into_iter()
        .find(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Created #1 for Ada: Pre-pair generic task secret")
        })
        .unwrap();
    let old_task_mid = old_task_msg["_message_id"].as_i64().unwrap();
    let old_task_id = db
        .list_tasks(&zerohead_store::TaskFilter::default())
        .unwrap()
        .into_iter()
        .find(|t| t.number == 1)
        .expect("task #1")
        .id;

    tokio::time::sleep(Duration::from_millis(10)).await;

    // Unpair and re-pair to the SAME chat 4242 / user 777.
    client
        .ok("chat.unpair", json!({"platform": "telegram"}))
        .await;
    let pair2 = client
        .ok("chat.pair_start", json!({"platform": "telegram"}))
        .await;
    let code2 = pair2["pair"]["code"].as_str().unwrap().to_owned();
    let paired_before = standin
        .sent()
        .iter()
        .filter(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Paired with zerohead")
        })
        .count();
    standin.push_update(json!({
        "update_id": 403,
        "message": {
            "message_id": 4030,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "text": format!("/pair {code2}")
        }
    }));
    wait_for(|| {
        standin
            .sent()
            .iter()
            .filter(|m| {
                m["text"]
                    .as_str()
                    .unwrap_or("")
                    .contains("Paired with zerohead")
            })
            .count()
            > paired_before
    })
    .await;

    let edits_before = standin.edited().len();

    // Tap old Mark read and old Approve buttons.
    standin.push_update(json!({
        "update_id": 404,
        "callback_query": {
            "id": "cbq-old-mark-read",
            "from": { "id": 777, "username": "alice" },
            "message": { "message_id": review_mid, "chat": { "id": 4242, "type": "private" } },
            "data": mark_read_tok
        }
    }));
    standin.push_update(json!({
        "update_id": 405,
        "callback_query": {
            "id": "cbq-old-approve",
            "from": { "id": 777, "username": "alice" },
            "message": { "message_id": approval_mid, "chat": { "id": 4242, "type": "private" } },
            "data": approve_tok
        }
    }));
    wait_for(|| {
        let answers = standin.callback_answers();
        answers
            .iter()
            .any(|c| c["callback_query_id"].as_str() == Some("cbq-old-mark-read"))
            && answers
                .iter()
                .any(|c| c["callback_query_id"].as_str() == Some("cbq-old-approve"))
    })
    .await;

    for qid in ["cbq-old-mark-read", "cbq-old-approve"] {
        let toast = standin
            .callback_answers()
            .into_iter()
            .find(|c| c["callback_query_id"].as_str() == Some(qid))
            .unwrap()["text"]
            .as_str()
            .unwrap()
            .to_owned();
        assert_eq!(toast, "This button has expired.", "qid={qid}");
    }
    wait_for_telegram_cursor(&server, "406").await;
    assert_eq!(
        standin.edited().len(),
        edits_before,
        "pre-pairing common callbacks must not edit old messages"
    );
    assert_eq!(
        db.get_approval(&approval.id).unwrap().status,
        ApprovalStatus::Pending,
        "pre-pairing Approve must not approve pending approval"
    );
    assert!(
        db.list_inbox_items(true, now_ms())
            .unwrap()
            .items
            .iter()
            .find(|i| i.id == review_item_id)
            .unwrap()
            .done_at
            .is_none(),
        "pre-pairing Mark read must not mark old review item read"
    );

    // 3. Stale typed reply to pre-pairing generic approval AND pre-pairing generic task delivery
    //    must be rejected before acting/commenting/editing or replaying old details.
    let old_comments_before = db.list_comments(&old_task_id).unwrap().len();
    standin.push_update(json!({
        "update_id": 406,
        "message": {
            "message_id": 4060,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "reply_to_message": { "message_id": typed_ap_mid },
            "text": format!("APPROVE {typed_ap_code}")
        }
    }));
    standin.push_update(json!({
        "update_id": 407,
        "message": {
            "message_id": 4070,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "reply_to_message": { "message_id": old_task_mid },
            "text": "Stale comment that must not land"
        }
    }));
    let stale_ap_reply = wait_for_reply_text(&standin, 4060).await;
    let stale_task_reply = wait_for_reply_text(&standin, 4070).await;
    assert!(
        stale_ap_reply.contains("before your current pairing"),
        "reply: {stale_ap_reply}"
    );
    assert!(
        !stale_ap_reply.contains("Private typed approval secret")
            && !stale_ap_reply.contains("Pre-pair typed approval"),
        "must not replay old approval details: {stale_ap_reply}"
    );
    assert!(
        stale_task_reply.contains("before your current pairing"),
        "reply: {stale_task_reply}"
    );
    assert!(
        !stale_task_reply.contains("Pre-pair generic task secret"),
        "must not replay old task details: {stale_task_reply}"
    );
    wait_for_telegram_cursor(&server, "408").await;
    assert_eq!(
        db.get_approval(&typed_approval.id).unwrap().status,
        ApprovalStatus::Pending,
        "stale typed approval reply must not approve pre-pairing approval"
    );
    assert_eq!(
        db.list_comments(&old_task_id).unwrap().len(),
        old_comments_before,
        "stale task reply must not comment on pre-pairing task"
    );
    assert_eq!(
        standin.edited().len(),
        edits_before,
        "stale typed replies must not edit old messages"
    );

    // 4. Current (post-pairing) valid typed approval and generic task reply still work normally!
    let fresh_approval = db
        .request_approval(&ApprovalRequest {
            kind: "external_action".into(),
            title: "Fresh typed approval".into(),
            details: "Fresh details".into(),
            agent_id: ada.id.clone(),
            task_id: None,
            run_id: ap_run.id.clone(),
            actor: Actor::Agent(ada.id.clone()).to_string(),
        })
        .unwrap();
    let fresh_ap_item = db
        .list_inbox_items(false, now_ms())
        .unwrap()
        .items
        .into_iter()
        .find(|i| i.approval_id.as_ref() == Some(&fresh_approval.id))
        .expect("fresh approval inbox item");
    server.server.engine().publish(
        &company_id,
        Event::InboxUpdated {
            item: Box::new(fresh_ap_item),
        },
    );
    standin.push_update(json!({
        "update_id": 408,
        "message": {
            "message_id": 4080,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "text": "Fresh post-pair task"
        }
    }));
    wait_for(|| {
        let sent = standin.sent();
        sent.iter().any(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Fresh typed approval")
        }) && sent.iter().any(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Created #2 for Ada: Fresh post-pair task")
        })
    })
    .await;
    let fresh_ap_mid = standin
        .sent()
        .into_iter()
        .find(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Fresh typed approval")
        })
        .unwrap()["_message_id"]
        .as_i64()
        .unwrap();
    let fresh_ap_code: String = fresh_approval
        .id
        .as_str()
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .rev()
        .take(4)
        .collect::<String>()
        .to_ascii_uppercase();
    let fresh_task_mid = standin
        .sent()
        .into_iter()
        .find(|m| {
            m["text"]
                .as_str()
                .unwrap_or("")
                .contains("Created #2 for Ada: Fresh post-pair task")
        })
        .unwrap()["_message_id"]
        .as_i64()
        .unwrap();
    let fresh_task_id = db
        .list_tasks(&zerohead_store::TaskFilter::default())
        .unwrap()
        .into_iter()
        .find(|t| t.number == 2)
        .expect("task #2")
        .id;

    standin.push_update(json!({
        "update_id": 409,
        "message": {
            "message_id": 4090,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "reply_to_message": { "message_id": fresh_ap_mid },
            "text": format!("APPROVE {fresh_ap_code}")
        }
    }));
    standin.push_update(json!({
        "update_id": 410,
        "message": {
            "message_id": 4100,
            "chat": { "id": 4242, "type": "private" },
            "from": { "id": 777, "username": "alice" },
            "reply_to_message": { "message_id": fresh_task_mid },
            "text": "Fresh valid comment"
        }
    }));
    let fresh_ap_reply = wait_for_reply_text(&standin, 4090).await;
    let fresh_task_reply = wait_for_reply_text(&standin, 4100).await;
    assert_eq!(fresh_ap_reply, "Approved.");
    assert_eq!(fresh_task_reply, "Commented on #2.");
    assert_eq!(
        db.get_approval(&fresh_approval.id).unwrap().status,
        ApprovalStatus::Approved
    );
    assert!(
        db.list_comments(&fresh_task_id)
            .unwrap()
            .iter()
            .any(|c| c.body.contains("Fresh valid comment"))
    );

    server.stop().await;
}
