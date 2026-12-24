//! While chats are switched off every prompt is byte for byte what it was before `plan/51` gave
//! bots their chats. The fixture was written by the program of before. When a prompt changes on
//! purpose, write it again with `ZEROHEAD_UPDATE_FIXTURES=1` and read the difference.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use serde_json::json;
use tokio::sync::mpsc;
use zerohead_core::{
    Actor, AdapterKind, Agent, AgentTrust, RunEvent, RunOutcome, TaskKind, TaskPriority, TaskStatus,
};
use zerohead_engine::{Engine, EngineConfig};
use zerohead_runner::{AgentAdapter, CancelHandle, RunHandle, RunSpec, RunnerError};
use zerohead_store::{NewAgent, NewTask, Store};

#[derive(Default)]
struct Echo {
    prompts: Mutex<Vec<String>>,
}

#[async_trait]
impl AgentAdapter for Echo {
    fn kind(&self) -> AdapterKind {
        AdapterKind::ClaudeCode
    }

    async fn start(&self, spec: RunSpec) -> Result<RunHandle, RunnerError> {
        let mut prompts = self.prompts.lock().unwrap();
        prompts.push(spec.prompt);
        let (sender, events) = mpsc::channel(2);
        sender
            .try_send(RunEvent::Finished {
                outcome: RunOutcome::Succeeded,
                exit_code: Some(0),
                result_text: Some(format!("Answer {}.\n## Not a heading", prompts.len())),
                error: None,
            })
            .unwrap();
        Ok(RunHandle {
            events,
            cancel: CancelHandle::new(),
        })
    }
}

fn agent(name: &str, independent: bool, trust: AgentTrust) -> NewAgent {
    NewAgent {
        name: name.to_owned(),
        title: "Assistant".to_owned(),
        reports_to: None,
        adapter: AdapterKind::ClaudeCode,
        adapter_config: json!({}),
        trust,
        heartbeat_interval_s: None,
        instructions: "Be brief.".to_owned(),
        paused: false,
        independent,
        project_ids: vec![],
        default_project_id: None,
        fallback_chain: Vec::new(),
        fallback_mode: None,
        workspace_mode: None,
        full_subagent_control: None,
    }
}

fn task(title: &str, agent: &Agent) -> NewTask {
    NewTask {
        title: title.to_owned(),
        description: "Look at the prices page.".to_owned(),
        status: TaskStatus::Todo,
        kind: TaskKind::Work,
        priority: TaskPriority::Medium,
        project_id: None,
        inherit_default_project: true,
        assignee_agent_id: Some(agent.id.clone()),
        assignee_team_id: None,
        parent_task_id: None,
        created_by: Actor::User,
        blocked_by: Vec::new(),
        workspace_mode: None,
        model_override: None,
        effort_override: None,
        model_override_set_by: None,
        invoked_skill_path: None,
        invocation: None,
    }
}

/// Every ID and time as a fixed word.
fn plain(prompt: &str) -> String {
    let chars: Vec<char> = prompt.chars().collect();
    let shape = |at: usize, shape: &str| {
        shape.chars().enumerate().all(|(i, want)| {
            chars.get(at + i).is_some_and(|c| match want {
                'x' => c.is_ascii_hexdigit(),
                '9' => c.is_ascii_digit(),
                _ => *c == want,
            })
        })
    };
    let mut out = String::new();
    let mut at = 0;
    while at < chars.len() {
        if shape(at, "xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx") {
            out.push_str("<id>");
            at += 36;
        } else if shape(at, "9999-99-99 99:99 UTC") {
            out.push_str("<time>");
            at += 20;
        } else {
            out.push(chars[at]);
            at += 1;
        }
    }
    out
}

#[tokio::test]
async fn with_chats_off_every_prompt_is_what_it_was() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(dir.path()).unwrap());
    let company = store.create_company("Acme").unwrap();
    let db = store.company(&company.id).unwrap();
    let echo = Arc::new(Echo::default());
    let adapter = echo.clone();
    let engine = Engine::new(
        store.clone(),
        EngineConfig {
            require_connected_harness: false,
            max_runs: 1,
            runs_per_hour: 60,
            adapters: Arc::new(move |_| Ok(adapter.clone() as Arc<dyn AgentAdapter>)),
            ..EngineConfig::default()
        },
    );
    let run = async || {
        engine.tick().await.unwrap();
        tokio::time::timeout(Duration::from_secs(30), engine.idle())
            .await
            .unwrap();
    };

    for (name, trust) in [("Ada", AgentTrust::Trusted), ("Bo", AgentTrust::Low)] {
        let bot = db.create_agent(agent(name, true, trust)).unwrap();
        let (chat, _) = db
            .create_chat_thread(&bot.id, "Are our prices right?", None)
            .unwrap();
        run().await;
        // One long chat, so the old limits are in the fixture too.
        for n in 0..12 {
            db.send_chat_message(&chat.id, &format!("Message {n}. {}", "word ".repeat(200)))
                .unwrap();
            run().await;
        }
        let note = "Captured note: `notes/call.md`\n\nCall Sam.";
        db.send_chat_message(&chat.id, note).unwrap();
        run().await;
        engine
            .create_task(&company.id, task("Check the prices", &bot))
            .unwrap();
        run().await;
    }
    let cy = db
        .create_agent(agent("Cy", false, AgentTrust::Trusted))
        .unwrap();
    let work = engine
        .create_task(&company.id, task("Plan the launch", &cy))
        .unwrap();
    engine
        .add_comment(&company.id, &Actor::User, &work.id, "And the dates")
        .unwrap();
    run().await;
    db.request_owner_run(&cy.id, None).unwrap();
    run().await;

    let prompts = echo.prompts.lock().unwrap();
    // The first and the last prompt of each chat, and all others.
    let kept = [0, 1, 12, 13, 14, 15, 16, 28, 29, 30, 31];
    assert_eq!(prompts.len(), 32);
    let text: String = kept
        .iter()
        .map(|at| format!("=== {at}\n{}", plain(&prompts[*at])))
        .collect();
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/prompts_today.txt"
    );
    if std::env::var_os("ZEROHEAD_UPDATE_FIXTURES").is_some() {
        std::fs::create_dir_all(std::path::Path::new(path).parent().unwrap()).unwrap();
        std::fs::write(path, &text).unwrap();
    }
    let before = std::fs::read_to_string(path).unwrap();
    for (now, before) in text.lines().zip(before.lines()) {
        assert_eq!(now, before);
    }
    assert_eq!(text, before);
}
