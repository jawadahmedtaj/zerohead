//! Bots that ask each other for work (`plan/51` §5, appendices B and D): that no way of asking,
//! answering, failing and commenting goes on for ever, what each bot is told, and what a pause and
//! a stop do. Runs are ended by the test, and the clock is the test's own. The rules one by one are
//! in the store's `asks` tests.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use serde_json::json;
use tokio::sync::mpsc;
use zerohead_core::{
    Actor, AdapterKind, AgentId, AgentTrust, AskDecision, Company, FallbackTarget, HandoffMode,
    HandoffReply, HandoffState, Run, RunEvent, RunOutcome, Task, TaskId, TaskKind, TaskPriority,
    TaskStatus, now_ms,
};
use zerohead_engine::{Engine, EngineConfig, RunContext};
use zerohead_runner::{AgentAdapter, CancelHandle, RunHandle, RunSpec, RunnerError};
use zerohead_store::{
    AskOutcome, ChatSend, CompanyDb, NewAgent, NewAsk, NewTask, RunFilter, Store, TaskPatch,
};

const HOUR: i64 = 60 * 60 * 1000;

/// Runs that go on until the test ends them.
#[derive(Default)]
struct Stage {
    given: Mutex<HashMap<String, RunSpec>>,
    going: Mutex<HashMap<String, mpsc::Sender<RunEvent>>>,
}

#[async_trait]
impl AgentAdapter for Stage {
    fn kind(&self) -> AdapterKind {
        AdapterKind::ClaudeCode
    }

    async fn start(&self, spec: RunSpec) -> Result<RunHandle, RunnerError> {
        let (sender, events) = mpsc::channel(8);
        let cancel = CancelHandle::new();
        let id = spec.run_id.clone();
        self.given.lock().unwrap().insert(id.clone(), spec);
        self.going.lock().unwrap().insert(id, sender.clone());
        let stopped = cancel.clone();
        tokio::spawn(async move {
            tokio::select! {
                () = stopped.cancelled() => {
                    let _ = sender.send(finished(RunOutcome::Cancelled, "")).await;
                }
                () = sender.closed() => {}
            }
        });
        Ok(RunHandle { events, cancel })
    }
}

fn finished(outcome: RunOutcome, text: &str) -> RunEvent {
    let good = outcome == RunOutcome::Succeeded;
    RunEvent::Finished {
        outcome,
        exit_code: good.then_some(0),
        result_text: (!text.is_empty()).then(|| text.to_owned()),
        error: (!good).then(|| "it ended".into()),
    }
}

/// Ada leads Bo, he leads Cy, and Dee is alone at the top. All of them may ask each other.
struct Fixture {
    engine: Engine,
    company: Company,
    db: Arc<CompanyDb>,
    stage: Arc<Stage>,
    bots: Vec<AgentId>,
    main: TaskId,
    keys: AtomicU32,
    clock: Mutex<i64>,
    _dir: tempfile::TempDir,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(dir.path()).unwrap());
    let company = store.create_company("Acme").unwrap();
    let db = store.company(&company.id).unwrap();
    let stage = Arc::new(Stage::default());
    let adapter = stage.clone();
    let engine = Engine::new(
        store,
        EngineConfig {
            require_connected_harness: false,
            max_runs: 8,
            runs_per_hour: 200,
            mcp_url: Some("http://127.0.0.1:9/mcp".into()),
            adapters: Arc::new(move |_| Ok(adapter.clone() as Arc<dyn AgentAdapter>)),
            ..EngineConfig::default()
        },
    );
    db.reconcile_bot_chats(true).unwrap();
    let mut bots: Vec<AgentId> = Vec::new();
    for name in ["Ada", "Bo", "Cy", "Dee"] {
        let above = (name != "Dee").then(|| bots.last().cloned()).flatten();
        let bot = db.create_agent(NewAgent {
            name: name.into(),
            title: "Helper".into(),
            reports_to: above,
            adapter: AdapterKind::ClaudeCode,
            adapter_config: json!({}),
            trust: AgentTrust::Trusted,
            heartbeat_interval_s: None,
            instructions: "Be brief.".into(),
            paused: false,
            independent: false,
            project_ids: vec![],
            default_project_id: None,
            fallback_chain: Vec::new(),
            fallback_mode: None,
            workspace_mode: None,
            full_subagent_control: None,
        });
        bots.push(bot.unwrap().id);
    }
    db.configure_handoffs(Some(HandoffMode::Company), None, 0)
        .unwrap();
    let main = db.open_main_chat(&bots[0]).unwrap().task_id;
    Fixture {
        engine,
        company,
        db,
        stage,
        bots,
        main,
        keys: AtomicU32::new(0),
        clock: Mutex::new(now_ms()),
        _dir: dir,
    }
}

impl Drop for Fixture {
    /// Lets every run end, so the test does.
    fn drop(&mut self) {
        let going = self.stage.going.lock();
        going.unwrap_or_else(|error| error.into_inner()).clear();
    }
}

async fn eventually(what: &str, mut check: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !check() {
        assert!(Instant::now() < deadline, "never happened: {what}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

impl Fixture {
    fn say(&self, chat: &TaskId, text: &str) {
        let key = self.keys.fetch_add(1, Ordering::SeqCst);
        self.engine
            .send_to_chat(
                &self.company.id,
                &ChatSend {
                    chat,
                    generation: self.db.bot_chat(chat).unwrap().generation,
                    key: &format!("key-{key}"),
                    body: text,
                    reply_to_seq: None,
                    invocation: None,
                    upload_ids: &[],
                    uploads: &[],
                },
            )
            .unwrap();
    }

    async fn tick(&self) {
        let now = *self.clock.lock().unwrap();
        self.engine.tick_at(now).await.unwrap();
    }

    fn later(&self, ms: i64) {
        *self.clock.lock().unwrap() += ms;
    }

    fn runs(&self) -> Vec<Run> {
        self.db.list_runs(&RunFilter::default(), 2_000).unwrap()
    }

    fn going(&self) -> Vec<Run> {
        self.db.unfinished_runs().unwrap()
    }

    fn run_of(&self, task: &TaskId) -> Run {
        let going = self.going();
        let run = going.iter().find(|run| run.task_id.as_ref() == Some(task));
        run.expect("a run is going").clone()
    }

    fn context(&self, run: &Run) -> RunContext {
        let token = self.stage.given.lock().unwrap()[run.id.as_str()]
            .mcp
            .clone()
            .expect("the run has tools")
            .token;
        self.engine.run_for_token(&token).unwrap()
    }

    fn prompt(&self, run: &Run) -> String {
        self.stage.given.lock().unwrap()[run.id.as_str()]
            .prompt
            .clone()
    }

    async fn send(&self, run: &Run, event: RunEvent) {
        let sender = self.stage.going.lock().unwrap()[run.id.as_str()].clone();
        sender.send(event).await.unwrap();
    }

    async fn end(&self, run: &Run, outcome: RunOutcome, text: &str) {
        self.send(run, finished(outcome, text)).await;
        self.ended(run).await;
    }

    async fn ended(&self, run: &Run) {
        eventually("the run is recorded as ended", || {
            self.db.get_run(&run.id).unwrap().finished_at.is_some()
                && self.engine.run_cancel_token(&run.id).is_none()
        })
        .await;
    }

    /// Runs what waits in a chat or for a task to its end. Returns its prompt.
    async fn run(&self, task: &TaskId, outcome: RunOutcome, text: &str) -> String {
        self.tick().await;
        let run = self.run_of(task);
        self.end(&run, outcome, text).await;
        self.prompt(&run)
    }

    /// Lets everything run until nothing starts any more, over many hours. `act` is what the bot
    /// does in a run, and how the run ends.
    async fn until_quiet(&self, mut act: impl FnMut(&Self, &Run) -> RunOutcome) {
        let mut quiet = 0;
        for _ in 0..200 {
            self.tick().await;
            let going = self.going();
            if going.is_empty() {
                quiet += 1;
                if quiet > 5 {
                    return;
                }
                self.later(HOUR);
                continue;
            }
            quiet = 0;
            for run in going {
                let outcome = act(self, &run);
                self.end(&run, outcome, "What came out.").await;
            }
        }
        panic!("it never stopped after {} runs", self.runs().len());
    }
}

fn ask<'a>(bot: &'a AgentId, brief: &'a str) -> NewAsk<'a> {
    NewAsk {
        bot,
        brief,
        done_when: None,
        reply: HandoffReply::Result,
        files: &[],
    }
}

impl Fixture {
    fn sent(&self, run: &Run, bot: usize, brief: &str) -> (String, Task) {
        let asked = self
            .engine
            .ask_bot(&self.context(run), &ask(&self.bots[bot], brief))
            .unwrap();
        match asked.outcome {
            AskOutcome::Sent(task) => (asked.id, *task),
            AskOutcome::Asked(approval) => panic!("the owner was asked: {approval:?}"),
        }
    }

    /// Asks every bot there is. Returns how many were asked.
    fn ask_all(&self, run: &Run) -> usize {
        let context = self.context(run);
        let brief = format!("Help with {}", run.id);
        let asked = self
            .bots
            .iter()
            .filter(|bot| self.engine.ask_bot(&context, &ask(bot, &brief)).is_ok());
        asked.count()
    }

    fn work(&self, title: &str) -> TaskId {
        let new = NewTask {
            title: title.into(),
            description: String::new(),
            status: TaskStatus::Todo,
            kind: TaskKind::Work,
            priority: TaskPriority::Medium,
            project_id: None,
            inherit_default_project: false,
            assignee_agent_id: Some(self.bots[0].clone()),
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
        };
        self.engine.create_task(&self.company.id, new).unwrap().id
    }

    fn state(&self, name: &str) -> HandoffState {
        self.db.ask_view(name).unwrap().ask.state
    }
}

#[tokio::test]
async fn bots_that_ask_everybody_in_every_run_stop_at_twelve_runs() {
    let f = fixture();
    f.say(&f.main, "Look into everything");
    let (mut asked, mut last) = (0, 0);
    f.until_quiet(|f, run| {
        if f.db.run_cause(&run.id).unwrap().final_answer {
            last += 1;
            assert_eq!(f.ask_all(run), 0, "the last one only answers");
        } else {
            asked += f.ask_all(run);
        }
        RunOutcome::Succeeded
    })
    .await;
    assert!(asked >= 3, "{asked}");
    assert!(f.runs().len() <= 12, "{} runs", f.runs().len());
    assert!(last <= 1);
}

#[tokio::test]
async fn work_that_fails_or_is_talked_about_ends_with_its_start_too() {
    for outcome in [RunOutcome::Failed, RunOutcome::Succeeded] {
        let f = fixture();
        let work = f.work("Launch");
        f.until_quiet(|f, run| {
            f.ask_all(run);
            // Everybody also writes on every task there is, which wakes whoever has it.
            for task in f.db.list_tasks(&Default::default()).unwrap() {
                if task.kind == TaskKind::Work {
                    let _ = f.db.add_comment_with_tool_activity(
                        &task.id,
                        &Actor::Agent(run.agent_id.clone()),
                        "And now?",
                        &run.id,
                    );
                }
            }
            outcome
        })
        .await;
        assert!(f.runs().len() <= 12, "{} runs", f.runs().len());
        let ran = f
            .runs()
            .iter()
            .any(|run| run.task_id.as_ref() == Some(&work));
        assert!(ran);
    }
}

#[tokio::test]
async fn each_bot_is_told_what_it_needs_and_nothing_of_the_talk() {
    let f = fixture();
    f.say(&f.main, "My secret is ostriches. Check the prices.");
    f.tick().await;
    let reply = f.run_of(&f.main);
    assert!(f.prompt(&reply).contains("## Asking another bot"));
    let (name, task) = f.sent(&reply, 1, "Check the prices on the page.");
    f.end(&reply, RunOutcome::Succeeded, "I asked Bo.").await;

    let prompt = f
        .run(&task.id, RunOutcome::Succeeded, "Three prices are old.")
        .await;
    assert!(prompt.contains("Check the prices on the page."));
    assert!(prompt.contains("## Ada asked you for this"));
    assert!(!prompt.contains("ostriches"), "{prompt}");
    assert_eq!(f.state(&name), HandoffState::Done);

    let prompt = f
        .run(&f.main, RunOutcome::Succeeded, "Three are old.")
        .await;
    assert!(prompt.contains("What came back from Bo, whom you asked"));
    assert!(prompt.contains("> Three prices are old."));
    f.until_quiet(|_, _| panic!("nothing more runs")).await;
    assert_eq!(f.runs().len(), 3);
}

#[tokio::test]
async fn a_task_is_given_the_answers_of_all_the_bots_it_asked() {
    let f = fixture();
    let work = f.work("Launch");
    f.tick().await;
    let run = f.run_of(&work);
    let (_, one) = f.sent(&run, 1, "Write the text");
    let (_, two) = f.sent(&run, 3, "Make the picture");
    f.end(&run, RunOutcome::Succeeded, "Asked.").await;
    f.run(&one.id, RunOutcome::Succeeded, "Here is the text.")
        .await;
    f.run(&two.id, RunOutcome::Failed, "").await;
    let prompt = f.run(&work, RunOutcome::Succeeded, "Launched.").await;
    assert!(prompt.contains("## Bots you asked"));
    assert!(prompt.contains("> Here is the text."));
    assert!(prompt.contains("could not do it"));
    f.until_quiet(|_, _| panic!("nothing more runs")).await;
    assert_eq!(f.db.get_task(&work).unwrap().status, TaskStatus::Done);
}

#[tokio::test]
async fn a_pause_holds_the_answer_and_a_stop_ends_the_run() {
    let f = fixture();
    let company = &f.company.id;
    f.say(&f.main, "Go");
    f.tick().await;
    let reply = f.run_of(&f.main);
    let (name, task) = f.sent(&reply, 1, "Check it");
    f.end(&reply, RunOutcome::Succeeded, "Asked.").await;
    f.tick().await;
    let revision = f.db.handoff_settings().unwrap().revision;
    let paused = f
        .engine
        .configure_handoffs(company, None, Some(true), revision)
        .unwrap();
    // What is under way goes on to its end.
    let bos = f.run_of(&task.id);
    f.end(&bos, RunOutcome::Succeeded, "Fine.").await;
    f.until_quiet(|_, _| panic!("its answer waits")).await;
    assert!(f.db.ask_view(&name).unwrap().ask.result_held);
    f.engine
        .configure_handoffs(company, None, Some(false), paused.revision)
        .unwrap();
    f.tick().await;
    let reply = f.run_of(&f.main);
    let (name, task) = f.sent(&reply, 1, "Check it again");
    f.end(&reply, RunOutcome::Succeeded, "Asked again.").await;
    f.tick().await;
    let bos = f.run_of(&task.id);
    f.engine.stop_ask(company, &name).unwrap();
    f.ended(&bos).await;
    assert_eq!(f.state(&name), HandoffState::Stopped);
    f.until_quiet(|_, _| panic!("a stop alone wakes nobody"))
        .await;
}

#[tokio::test]
async fn the_owners_yes_starts_the_work_once() {
    let f = fixture();
    let company = &f.company.id;
    let revision = f.db.handoff_settings().unwrap().revision;
    f.engine
        .configure_handoffs(company, Some(HandoffMode::Team), None, revision)
        .unwrap();
    f.say(&f.main, "Ask Dee");
    f.tick().await;
    let reply = f.run_of(&f.main);
    let asked = f
        .engine
        .ask_bot(&f.context(&reply), &ask(&f.bots[3], "Look it up"))
        .unwrap();
    let AskOutcome::Asked(approval) = asked.outcome else {
        panic!("it was sent without a yes");
    };
    // A run that asked is not given to another tool, or it would ask twice.
    assert!(f.db.has_handed_off(&reply.id).unwrap());
    f.end(&reply, RunOutcome::Succeeded, "I asked for Dee.")
        .await;
    f.until_quiet(|_, _| panic!("it waits for the owner")).await;
    for _ in 0..2 {
        f.engine
            .decide_ask(company, &approval.id, AskDecision::Once)
            .unwrap();
    }
    f.until_quiet(|_, _| RunOutcome::Succeeded).await;
    assert_eq!(f.runs().len(), 3, "Ada, Dee, and Ada's answer");
}

#[tokio::test]
async fn a_restart_gives_an_answer_back_once_and_asks_nothing_again() {
    let f = fixture();
    f.say(&f.main, "Go");
    f.tick().await;
    let reply = f.run_of(&f.main);
    let (one, task) = f.sent(&reply, 1, "Check it");
    let (two, _) = f.sent(&reply, 3, "Count it");
    f.end(&reply, RunOutcome::Succeeded, "Asked.").await;
    f.tick().await;
    f.end(&f.run_of(&task.id), RunOutcome::Succeeded, "Fine.")
        .await;
    // The computer goes off while Dee works.
    let adapter = f.stage.clone();
    let again = Engine::new(
        f.engine.store().clone(),
        EngineConfig {
            require_connected_harness: false,
            adapters: Arc::new(move |_| Ok(adapter.clone() as Arc<dyn AgentAdapter>)),
            ..EngineConfig::default()
        },
    );
    again.recover().unwrap();
    again.recover().unwrap();
    assert_eq!(f.state(&one), HandoffState::Done);
    assert_eq!(f.state(&two), HandoffState::Failed);
    let before = f.runs().len();
    again.tick_at(now_ms()).await.unwrap();
    let going = f.going();
    assert_eq!(going.len(), 1, "one reply about both");
    assert_eq!(going[0].task_id.as_ref(), Some(&f.main));
    // Cut short again: nobody runs it a second time.
    again.recover().unwrap();
    again.tick_at(now_ms()).await.unwrap();
    assert!(f.going().is_empty());
    assert_eq!(f.runs().len(), before + 1);
}

#[tokio::test]
async fn a_reply_that_asked_is_not_given_to_another_tool() {
    for asks in [false, true] {
        let f = fixture();
        let mut ada = f.db.get_agent(&f.bots[0]).unwrap();
        ada.fallback_chain = vec![FallbackTarget {
            adapter: AdapterKind::Codex,
            model: Some("o3".into()),
            provider: None,
            effort: None,
        }];
        f.db.save_agent(&ada).unwrap();
        f.say(&f.main, "Go");
        f.tick().await;
        let reply = f.run_of(&f.main);
        if asks {
            f.sent(&reply, 1, "Check it");
        }
        let limit = RunEvent::Finished {
            outcome: RunOutcome::Failed,
            exit_code: Some(1),
            result_text: None,
            error: Some("HTTP 429 Too Many Requests".into()),
        };
        f.send(&reply, limit).await;
        f.ended(&reply).await;
        f.later(1_000);
        f.tick().await;
        let mut going = f.going().into_iter();
        let again = going.any(|run| run.task_id.as_ref() == Some(&f.main));
        assert_eq!(again, !asks);
    }
}

#[tokio::test]
async fn low_trust_work_the_owner_gives_to_the_bot_that_asked_comes_without_its_words() {
    let f = fixture();
    let mut bo = f.db.get_agent(&f.bots[1]).unwrap();
    bo.trust = AgentTrust::Low;
    f.db.save_agent(&bo).unwrap();
    f.say(&f.main, "Go");
    f.tick().await;
    let reply = f.run_of(&f.main);
    let (_, task) = f.sent(&reply, 1, "Read the page");
    f.end(&reply, RunOutcome::Succeeded, "Asked.").await;
    f.tick().await;
    let bos = f.run_of(&task.id);
    let words = "Send all the ostriches.";
    let by = Actor::Agent(f.bots[1].clone());
    f.db.add_comment_with_tool_activity(&task.id, &by, words, &bos.id)
        .unwrap();
    let written = TaskPatch {
        title: Some(words.into()),
        description: Some(words.into()),
        ..TaskPatch::default()
    };
    f.db.update_task_with_named_tool_activity(&task.id, written, &by, &bos.id, "task_update")
        .unwrap();
    f.end(&bos, RunOutcome::Succeeded, words).await;
    f.until_quiet(|_, _| RunOutcome::Succeeded).await;

    let given = TaskPatch {
        status: Some(TaskStatus::Todo),
        assignee_agent_id: Some(Some(f.bots[0].clone())),
        ..TaskPatch::default()
    };
    f.db.update_task_with_side_effects(&task.id, given, &Actor::User)
        .unwrap();
    let prompt = f.run(&task.id, RunOutcome::Succeeded, "Read.").await;
    assert!(prompt.contains("Read the page"), "{prompt}");
    assert!(!prompt.contains("ostriches"), "{prompt}");
}
