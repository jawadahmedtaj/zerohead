//! Chat compatibility on the ordinary bot scheduler. Only scripted adapters are used.
mod common;
#[cfg(unix)]
#[path = "../../connectors/tests/openrouter_standin/mod.rs"]
mod openrouter_standin;

use common::{Client, HoldingAdapter, TestServer, next_run};
use serde_json::{Value, json};
use zerohead_core::{AdapterKind, CompanyId};
use zerohead_runner::RunPolicy;

struct Chat {
    server: TestServer,
    c: Client,
    company: Value,
    bot: Value,
    main: Value,
    specs: tokio::sync::mpsc::UnboundedReceiver<zerohead_runner::RunSpec>,
}
impl Chat {
    async fn open() -> Self {
        let mut specs = None;
        let server = TestServer::start_with(|cfg| specs = Some(HoldingAdapter::install(cfg))).await;
        let mut c = server.client().await;
        let company =
            c.ok("companies.create", json!({"name":"Acme"})).await["company"]["id"].clone();
        c.ok("events.subscribe", json!({"company_id":company}))
            .await;
        let bot = c
            .ok(
                "agents.create",
                json!({"company_id":company,"name":"Ada","title":"Lead","adapter":"claude_code"}),
            )
            .await["agent"]["id"]
            .clone();
        let main = c
            .ok(
                "bot_chats.open",
                json!({"company_id":company,"agent_id":bot}),
            )
            .await["chat"]["task_id"]
            .clone();
        Self {
            server,
            c,
            company,
            bot,
            main,
            specs: specs.unwrap(),
        }
    }
    fn at(&self, mut p: Value) -> Value {
        p["company_id"] = self.company.clone();
        p["task_id"] = self.main.clone();
        p
    }
    async fn ok(&mut self, method: &str, p: Value) -> Value {
        let p = self.at(p);
        self.c.ok(method, p).await
    }
    async fn send(&mut self, key: &str, body: &str) -> Value {
        self.ok(
            "bot_chats.send",
            json!({"generation":1,"key":key,"body":body}),
        )
        .await
    }
    async fn stop(&mut self) {
        self.ok("bot_chats.stop", json!({})).await;
        self.c.event_named("run.finished").await;
    }
    async fn thread(&mut self, key: &str, from: Value) -> Value {
        self.c
            .ok(
                "bot_chats.create_thread",
                json!({"company_id":self.company,"agent_id":self.bot,"key":key,"from":from}),
            )
            .await["chat"]["task_id"]
            .clone()
    }
}

#[tokio::test]
async fn open_chat_streams_and_stop_keeps_the_text_and_price_facts() {
    let mut w = Chat::open().await;
    let mut peer = w.server.client().await;
    peer.ok("events.subscribe", json!({"company_id":w.company}))
        .await;
    // An older device can be looking at the same chat without asking for text.
    peer.ok("bot_chats.looking", w.at(json!({}))).await;
    w.ok("bot_chats.looking", json!({"live":true})).await;
    w.send("first", "Please answer").await;
    let spec = next_run(&mut w.specs).await;
    let delta = w.c.event_named("bot_chat.delta").await;
    assert_eq!(delta["data"]["text"], "holding");
    assert_eq!(delta["data"]["seq"], 7);
    let live = w
        .ok("bot_chats.live", json!({"run_id":spec.run_id,"offset":4}))
        .await;
    assert_eq!(live["text"], "ing");
    assert_eq!(live["seq"], 7);
    w.stop().await;
    loop {
        let frame = peer.event().await;
        assert_ne!(frame["event"], "bot_chat.delta");
        if frame["event"] == "run.finished" {
            break;
        }
    }
    let page = w.ok("bot_chats.entries", json!({})).await;
    let reply = &page["entries"][1];
    assert_eq!(reply["text"], "holding");
    assert_eq!(reply["run"]["status"], "cancelled");
    assert_eq!(reply["run"]["adapter"], "claude_code");
    assert!(reply["run"]["cost_e7"].is_number() || reply["run"]["unpriced"] == true);
    w.send("continue", "Go on").await;
    let next = next_run(&mut w.specs).await;
    assert!(next.prompt.contains("reply that was stopped"));
    assert!(next.prompt.contains("> holding"));
    w.stop().await;
    w.server.stop().await;
}

#[tokio::test]
async fn queued_send_is_retractable_without_cancelling_the_active_reply() {
    let mut w = Chat::open().await;
    w.send("first", "Keep going").await;
    next_run(&mut w.specs).await;
    let second = w.send("second", "Take back").await;
    assert_eq!(second["entry"]["waiting"], true);
    w.ok("bot_chats.take_back", json!({"seq":second["entry"]["seq"]}))
        .await;
    assert!(w.specs.try_recv().is_err());
    w.stop().await;
    w.server.stop().await;
}

#[tokio::test]
async fn disconnected_tool_and_programs_refuse_before_the_choice_is_saved() {
    let mut w = Chat::open().await;
    w.server
        .server
        .harnesses()
        .disconnect(AdapterKind::Codex)
        .unwrap();
    for tool in ["codex", "http", "process"] {
        w.c.fails("bot_chats.options", w.at(json!({"adapter_override":tool})))
            .await;
    }
    let chat = w.ok("bot_chats.entries", json!({})).await;
    assert!(chat["chat"]["adapter_override"].is_null());
    w.server.stop().await;
}

#[tokio::test]
async fn tool_change_discards_incompatible_model_and_never_resumes_a_session() {
    let mut w = Chat::open().await;
    w.ok("bot_chats.set_model", json!({"model":"opus"})).await;
    w.send("a", "First").await;
    let first = next_run(&mut w.specs).await;
    assert!(first.resume_session.is_none());
    w.stop().await;
    let changed = w
        .ok(
            "bot_chats.options",
            json!({"adapter_override":"codex","answer_only":true}),
        )
        .await;
    assert_eq!(changed["model_cleared"], true);
    w.send("b", "Second").await;
    let second = next_run(&mut w.specs).await;
    assert_eq!(second.adapter, AdapterKind::Codex);
    assert_eq!(second.policy, RunPolicy::BotAnswerOnly);
    assert!(second.resume_session.is_none());
    assert!(!second.config.to_string().contains("opus"));
    w.stop().await;
    w.server.stop().await;
}

#[tokio::test]
async fn limits_apply_to_the_selected_tool_before_any_message_or_run() {
    let mut w = Chat::open().await;
    for (key, body) in [("blank", " ".to_owned()), ("long", "a".repeat(64001))] {
        w.c.fails(
            "bot_chats.send",
            w.at(json!({"body":body,"generation":1,"key":key})),
        )
        .await;
    }
    w.ok("bot_chats.options", json!({"adapter_override":"opencode"}))
        .await;
    w.c.fails(
        "bot_chats.send",
        w.at(json!({"body":"雪".repeat(6667),"generation":1,"key":"unicode"})),
    )
    .await;
    w.c.fails(
        "bot_chats.send",
        w.at(json!({"body":"a".repeat(19990),"generation":1,"key":"framing"})),
    )
    .await;
    assert_eq!(
        w.ok("bot_chats.entries", json!({})).await["chat"]["last_seq"],
        0
    );
    w.ok("bot_chats.options", json!({"adapter_override":null}))
        .await;
    let body = "a".repeat(63997) + "END";
    w.send("fits", &body).await;
    assert!(next_run(&mut w.specs).await.prompt.contains(&body));
    w.stop().await;
    w.server.stop().await;
}

#[tokio::test]
async fn a_thread_page_at_the_limit_is_removed_with_its_chat() {
    let mut w = Chat::open().await;
    w.main = w.thread("thread", json!({"at":"nothing"})).await;
    let store = w.server.server.store().clone();
    w.send("page", "Show a page").await;
    let spec = next_run(&mut w.specs).await;
    let text = "x".repeat(zerohead_core::PAGE_BYTES);
    std::fs::write(spec.cwd.join("sample.html"), &text).unwrap();
    let body = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"present_ui","arguments":{"block":{"kind":"page","title":"A","about":"B","path":"sample.html"}}}});
    let (_, result) =
        common::post(&w.server.url("/mcp"), Some(&spec.mcp.unwrap().token), body).await;
    assert_eq!(result["result"]["isError"], false, "{result}");
    assert!(result.to_string().contains("Presented card"));
    let card = w.c.event_named("ui_block.created").await["data"]["block"].clone();
    assert_eq!(card["assistant_thread_id"], w.main);
    assert!(card["payload"].get("pictures").is_none());
    let dir = store
        .company_attachments_dir(&CompanyId::from(w.company.as_str().unwrap()))
        .join("pages")
        .join(card["id"].as_str().unwrap());
    assert_eq!(std::fs::read_to_string(dir.join("source")).unwrap(), text);
    // A later cleanup must remove both sets of pictures even when the metadata is gone.
    for look in ["", "photocopy-"] {
        for width in [360, 728] {
            for theme in ["light", "dark"] {
                std::fs::write(dir.join(format!("{look}{width}-{theme}.png")), b"preview").unwrap();
            }
        }
    }
    w.ok("bot_chats.clear", json!({"generation":1,"confirm":true}))
        .await;
    assert!(!dir.exists());
    w.c.fails(
        "ui_blocks.read_page",
        json!({"company_id":w.company,"block_id":card["id"],"offset":0}),
    )
    .await;
}

#[tokio::test]
async fn star_quote_and_confirmed_deletion_are_scoped_to_one_thread() {
    let mut w = Chat::open().await;
    let main = w.main.clone();
    w.main = w.thread("thread", json!({"at":"nothing"})).await;
    let sent = w.send("words", "zqprivate\nsecond").await;
    let spec = next_run(&mut w.specs).await;
    let note = w
        .server
        .server
        .store()
        .company(&CompanyId::from(w.company.as_str().unwrap()))
        .unwrap()
        .flag_for_owner(
            zerohead_store::AgentNoticeParams {
                agent_id: w.bot.as_str().unwrap().into(),
                run_id: Some(spec.run_id.as_str().into()),
                task_id: Some(w.main.as_str().unwrap().into()),
                kind: zerohead_core::AgentFlagKind::Note,
                title: "zqprivate".into(),
                body: "Private note".into(),
                options: vec![],
                wait: false,
            },
            zerohead_core::now_ms(),
        )
        .unwrap()
        .item;
    let seq = &sent["entry"]["seq"];
    w.ok("bot_chats.star", json!({"seq":seq,"starred":true}))
        .await;
    assert_eq!(
        w.ok("bot_chats.entries", json!({})).await["entries"][0]["starred"],
        true
    );
    let press = json!({"seq":seq,"key":"make"});
    let made = w.ok("bot_chats.make_task", press.clone()).await;
    assert!(made["task"]["assignee_agent_id"].is_null());
    let read = json!({"company_id": w.company, "task_id": made["task"]["id"]});
    let began = w.c.ok("tasks.get", read).await["began_in"].clone();
    assert_eq!(began["kind"], "chat");
    assert_eq!(began["words"], "zqprivate second");
    assert!(
        made["task"]["description"]
            .as_str()
            .unwrap()
            .contains("> zqprivate\n> second")
    );
    assert_eq!(w.ok("bot_chats.make_task", press).await, made);
    for (generation, confirm) in [(1, false), (2, true)] {
        w.c.fails(
            "bot_chats.clear",
            w.at(json!({"generation":generation,"confirm":confirm})),
        )
        .await;
    }
    let cleared = w
        .ok("bot_chats.clear", json!({"generation":1,"confirm":true}))
        .await;
    assert_eq!(cleared["chat"]["generation"], 2);
    let removed = w.c.event_named("inbox.updated").await;
    assert_eq!(removed["data"]["item"]["id"], note.id.as_str());
    assert!(removed["data"]["item"]["done_at"].is_number());
    assert!(!removed.to_string().contains("zqprivate"));
    assert!(
        !w.ok("bot_chats.entries", json!({}))
            .await
            .to_string()
            .contains("zqprivate")
    );
    let db = w
        .server
        .server
        .store()
        .company(&CompanyId::from(w.company.as_str().unwrap()))
        .unwrap();
    let run = db
        .get_run(&zerohead_core::RunId::from(spec.run_id))
        .unwrap();
    assert!(run.finished_at.is_some() && run.result_text.is_none());
    w.main = main;
    assert!(
        !w.ok("bot_chats.entries", json!({}))
            .await
            .to_string()
            .contains("zqprivate")
    );
    w.server.stop().await;
}

#[tokio::test]
async fn old_chat_is_quoted_only_by_choice_and_never_across_companies() {
    let mut w = Chat::open().await;
    let store = w.server.server.store();
    let other = store.create_company("Other").unwrap();
    let old = |company_id| {
        store
            .create_chat_with_reference(
                zerohead_store::NewStandaloneChat {
                    company_id,
                    adapter: AdapterKind::Codex,
                    title: "Notes".into(),
                    model: None,
                    effort: None,
                },
                Some("zqold"),
            )
            .unwrap()
            .id
    };
    let foreign = old(Some(other.id));
    let independent = old(None);
    let here = old(Some(CompanyId::from(w.company.as_str().unwrap())));
    w.c.fails("bot_chats.create_thread",json!({"company_id":w.company,"agent_id":w.bot,"key":"bad","from":{"at":"old_chat","chat_id":foreign}})).await;
    w.thread("here", json!({"at":"old_chat","chat_id":here}))
        .await;
    w.main = w
        .thread("old", json!({"at":"old_chat","chat_id":independent}))
        .await;
    assert!(w.specs.try_recv().is_err());
    w.send("continue", "Continue please").await;
    let summary = next_run(&mut w.specs).await;
    assert_eq!(summary.policy, RunPolicy::Summary);
    assert!(summary.mcp.is_none() && summary.resume_session.is_none());
    assert!(summary.prompt.contains("zqold"));
    w.stop().await;
    w.server.stop().await;
}

#[tokio::test]
async fn compact_uses_a_single_metered_summary_for_a_repeated_press() {
    let mut w = Chat::open().await;
    w.send("a", "zqearlier").await;
    next_run(&mut w.specs).await;
    w.stop().await;
    w.send("press", "/compact").await;
    let run = next_run(&mut w.specs).await;
    assert_eq!(run.policy, RunPolicy::Summary);
    assert!(run.prompt.contains("zqearlier"));
    assert_eq!(w.send("press", "/compact").await["duplicate"], true);
    assert!(w.specs.try_recv().is_err());
    w.stop().await;
    let db = w
        .server
        .server
        .store()
        .company(&CompanyId::from(w.company.as_str().unwrap()))
        .unwrap();
    assert_eq!(db.list_runs(&Default::default(), 10).unwrap().len(), 2);
    w.server.stop().await;
}

#[cfg(unix)]
fn write_executable_script(dir: &std::path::Path, name: &str, body: &str) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join(name);
    std::fs::write(&path, body).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

#[cfg(unix)]
#[tokio::test]
async fn openrouter_requires_a_key_and_redacts_the_stream_and_stored_reply() {
    use openrouter_standin::OpenRouterStandin;
    let key = "sk-or-test-standalone-secret-99887766";
    let standin = OpenRouterStandin::start(key.to_owned()).await;
    let server = TestServer::start_unconnected().await;
    server.server.point_openrouter_at(&standin.url).unwrap();

    let script = write_executable_script(
        server.dir.path(),
        "fake-pi-openrouter.sh",
        r#"#!/bin/sh
if [ "$1" = "--version" ]; then
  echo "pi 1.7.0"
  exit 0
fi
printf '{"type":"message_update","assistantMessageEvent":{"type":"text_delta","delta":"Key seen: %s"}}\n' "${OPENROUTER_API_KEY:-MISSING}"
printf '{"type":"agent_end","messages":[{"role":"assistant","content":[{"type":"text","text":"Key seen: %s"}]}],"willRetry":false}\n' "${OPENROUTER_API_KEY:-MISSING}"
printf '{"type":"agent_settled","aborted":false}\n'
"#,
    );

    server
        .server
        .harnesses()
        .connect(AdapterKind::Pi, script.to_str())
        .await
        .unwrap();

    let mut c = server.client().await;
    let company = c.ok("companies.create", json!({"name":"Acme"})).await["company"]["id"].clone();
    c.ok("events.subscribe", json!({"company_id":company}))
        .await;
    let bot = c
        .ok(
            "agents.create",
            json!({"company_id":company,"name":"Ada","title":"Lead","adapter":"pi"}),
        )
        .await["agent"]["id"]
        .clone();
    let main = c
        .ok(
            "bot_chats.open",
            json!({"company_id":company,"agent_id":bot}),
        )
        .await["chat"]["task_id"]
        .clone();
    let model =
        json!({"company_id":company,"task_id":main,"model":"openrouter/anthropic/claude-sonnet-4"});
    c.fails("bot_chats.set_model", model.clone()).await;
    c.ok("openrouter.set_key", json!({"api_key":key})).await;
    c.ok("bot_chats.set_model", model).await;
    c.ok(
        "bot_chats.looking",
        json!({"company_id":company,"task_id":main,"live":true}),
    )
    .await;
    c.ok(
        "bot_chats.send",
        json!({"company_id":company,"task_id":main,"generation":1,"key":"pi","body":"Echo key"}),
    )
    .await;
    let delta = c.event_named("bot_chat.delta").await;
    assert!(!delta.to_string().contains(key));
    assert!(delta.to_string().contains("[redacted]"));
    c.event_named("run.finished").await;
    let page = c
        .ok(
            "bot_chats.entries",
            json!({"company_id":company,"task_id":main}),
        )
        .await;
    assert!(!page.to_string().contains(key));
    assert!(page.to_string().contains("[redacted]"));
    server.stop().await;
}

// A page from a stopped run must not come into a cleared chat.
#[tokio::test]
async fn review2_a_page_of_a_stopped_run_does_not_come_into_a_cleared_chat() {
    let mut w = Chat::open().await;

    w.send("page", "Show a page").await;
    let spec = next_run(&mut w.specs).await;
    let body = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"present_ui","arguments":{"block":{"kind":"page","title":"Private title","about":"B","html":"<p>private</p>"}}}});
    let (url, token) = (w.server.url("/mcp"), spec.mcp.unwrap().token);
    w.c.ok(
        "runs.cancel",
        json!({"company_id":w.company,"run_id":spec.run_id}),
    )
    .await;
    w.c.event_named("run.finished").await;
    w.ok("bot_chats.clear", json!({"generation":1,"confirm":true}))
        .await;
    let (_, result) = common::post(&url, Some(&token), body).await;
    let cards =
        w.c.ok("ui_blocks.list", json!({"company_id":w.company}))
            .await;
    assert_eq!(cards, json!([]), "after {result}");
}
