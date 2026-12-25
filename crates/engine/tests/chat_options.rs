//! A change of tool cannot take the previous tool's settings with it.
use serde_json::json;
use std::sync::Arc;
use zerohead_core::{AdapterKind, AgentTrust, BotChatsOptionsParams};
use zerohead_engine::{Engine, EngineConfig, chat_stream};
use zerohead_store::{NewAgent, NewThread, Store, ThreadStart};

fn new_agent(name: &str) -> NewAgent {
    NewAgent {
        name: name.to_owned(),
        title: "Assistant".to_owned(),
        reports_to: None,
        adapter: AdapterKind::ClaudeCode,
        adapter_config: json!({}),
        trust: AgentTrust::Trusted,
        heartbeat_interval_s: None,
        instructions: String::new(),
        paused: false,
        independent: true,
        project_ids: vec![],
        default_project_id: None,
        fallback_chain: Vec::new(),
        fallback_mode: None,
        workspace_mode: None,
        full_subagent_control: None,
    }
}

#[test]
fn chat_choices_are_local_and_only_answer_only_is_inherited() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(dir.path()).unwrap());
    let company = store.create_company("Acme").unwrap();
    let db = store.company(&company.id).unwrap();
    db.reconcile_bot_chats(true).unwrap();
    let mut new = new_agent("Ada");
    new.adapter_config = json!({"command":"private","model":"opus"});
    let bot = db.create_agent(new).unwrap();
    let main = db.open_main_chat(&bot.id).unwrap();
    let engine = Engine::new(
        store,
        EngineConfig {
            require_connected_harness: false,
            ..EngineConfig::default()
        },
    );
    let mut p = BotChatsOptionsParams {
        company_id: company.id,
        task_id: main.task_id,
        adapter_override: None,
        answer_only: Some(true),
    };
    for adapter in [
        AdapterKind::Http,
        AdapterKind::Process,
        AdapterKind::Cursor,
        AdapterKind::Antigravity,
    ] {
        p.adapter_override = Some(Some(adapter));
        assert!(engine.set_chat_options(&p).is_err());
        assert!(!db.bot_chat(&p.task_id).unwrap().answer_only);
    }
    p.adapter_override = Some(Some(AdapterKind::Codex));
    assert!(engine.set_chat_options(&p).unwrap());
    let chosen = engine.chat_agent(&db, &p.task_id).unwrap();
    assert_eq!(chosen.adapter, AdapterKind::Codex);
    assert_eq!(chosen.adapter_config, json!({}));
    let child = db
        .make_thread(&NewThread {
            agent_id: &bot.id,
            title: None,
            key: None,
            start: ThreadStart::Without,
        })
        .unwrap();
    assert!(db.bot_chat(&child.task_id).unwrap().answer_only);
    assert_eq!(child.adapter_override, None);
    p.adapter_override = Some(None);
    p.answer_only = Some(false);
    engine.set_chat_options(&p).unwrap();
    assert_eq!(
        engine.chat_agent(&db, &p.task_id).unwrap().adapter_config,
        bot.adapter_config
    );
    assert!(db.bot_chat(&child.task_id).unwrap().answer_only);
}

#[test]
fn both_chats_flush_large_unicode_events_in_bounded_pieces() {
    let text = "漢🦀".repeat(60000);
    let mut seen = String::new();
    chat_stream::flush(&text, |piece| {
        assert!(piece.len() <= 32768);
        seen.push_str(piece);
    });
    assert_eq!(seen, text);
    assert!(
        chat_stream::assemble_transcript_with_summary(None, &[], &text, 64000, Some(20000))
            .is_err()
    );
}
