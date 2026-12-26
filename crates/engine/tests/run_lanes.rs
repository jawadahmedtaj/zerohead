//! Several runs of one bot (`plan/51` §4 and §4.2, appendix C): lanes, the place kept for the
//! owner's messages, the two limits per hour, and launches that take long. Scripted adapters
//! decide when a run starts and ends. The fake agent runs where a real process matters.

use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use rusqlite::Connection;
use serde_json::json;
use tokio::sync::{Semaphore, mpsc};
use zerohead_core::{
    Actor, AdapterKind, Agent, AgentFlagKind, AgentHold, AgentStatus, AgentTrust, BudgetScope,
    BudgetsSetParams, Company, ProjectId, RateClass, Run, RunEvent, RunId, RunOutcome, RunStatus,
    SandboxMode, Task, TaskId, TaskKind, TaskPriority, TaskStatus, WorkspaceMode, now_ms,
};
use zerohead_engine::{Engine, EngineConfig, EngineError, RunWait, SandboxMcpEndpoint};
use zerohead_runner::{AgentAdapter, CancelHandle, RunHandle, RunSpec, RunnerError};
use zerohead_store::{
    Admission, AgentNoticeParams, BotChat, BotPatch, ChatSend, CompanyDb, NewAgent, NewTask,
    NewThread, RunFilter, RunLane, RunTargetInfo, Store, TALK_LIMIT_MS, ThreadStart,
};

const PATIENCE: Duration = Duration::from_secs(30);
const HOUR: i64 = 60 * 60 * 1000;
const MONTH: (i64, i64) = (0, i64::MAX);

/// Runs that go on until the test ends or stops them.
#[derive(Default)]
struct Stage {
    going: Mutex<Vec<(RunSpec, mpsc::Sender<RunEvent>)>>,
    refuse_next: AtomicBool,
}

#[async_trait]
impl AgentAdapter for Stage {
    fn kind(&self) -> AdapterKind {
        AdapterKind::ClaudeCode
    }

    async fn start(&self, spec: RunSpec) -> Result<RunHandle, RunnerError> {
        if self.refuse_next.swap(false, Ordering::SeqCst) {
            return Err(RunnerError::InvalidConfig("no such program".into()));
        }
        let (sender, events) = mpsc::channel(8);
        let cancel = CancelHandle::new();
        sender.try_send(RunEvent::Started { pid: 1 }).unwrap();
        self.going.lock().unwrap().push((spec, sender.clone()));
        let stopped = cancel.clone();
        tokio::spawn(async move {
            tokio::select! {
                () = stopped.cancelled() => {
                    let _ = sender.send(finished(RunOutcome::Cancelled)).await;
                }
                () = sender.closed() => {}
            }
        });
        Ok(RunHandle { events, cancel })
    }
}

fn finished(outcome: RunOutcome) -> RunEvent {
    let good = outcome == RunOutcome::Succeeded;
    RunEvent::Finished {
        outcome,
        exit_code: good.then_some(0),
        result_text: good.then(|| "done".into()),
        error: (!good).then(|| "it ended".into()),
    }
}

/// Holds the setup of a sandbox, which is one of the slow parts of a launch.
struct Gate {
    entered: Semaphore,
    open: Semaphore,
}

struct Fixture {
    engine: Engine,
    store: Arc<Store>,
    company: Company,
    db: Arc<CompanyDb>,
    stage: Arc<Stage>,
    gate: Arc<Gate>,
    keys: AtomicU32,
    _dir: tempfile::TempDir,
}

fn fixture(configure: impl FnOnce(&mut EngineConfig)) -> Fixture {
    let f = switched_off(configure);
    f.db.reconcile_bot_chats(true).unwrap();
    f
}

fn switched_off(configure: impl FnOnce(&mut EngineConfig)) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(dir.path()).unwrap());
    let company = store.create_company("Acme").unwrap();
    let db = store.company(&company.id).unwrap();
    let stage = Arc::new(Stage::default());
    let gate = Arc::new(Gate {
        entered: Semaphore::new(0),
        open: Semaphore::new(0),
    });
    let (adapter, bridge) = (stage.clone(), gate.clone());
    let mut config = EngineConfig {
        require_connected_harness: false,
        max_runs: 8,
        adapters: Arc::new(move |_| Ok(adapter.clone() as Arc<dyn AgentAdapter>)),
        mcp_bridge: Some(Arc::new(move |_| {
            let gate = bridge.clone();
            Box::pin(async move {
                gate.entered.add_permits(1);
                gate.open.acquire().await.unwrap().forget();
                Ok(SandboxMcpEndpoint {
                    url: "http://127.0.0.1:9/mcp".into(),
                    local_port: 9,
                })
            })
        })),
        ..EngineConfig::default()
    };
    configure(&mut config);
    Fixture {
        engine: Engine::new(store.clone(), config),
        store,
        company,
        db,
        stage,
        gate,
        keys: AtomicU32::new(0),
        _dir: dir,
    }
}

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

fn new_task(title: &str, agent: &Agent, project: Option<&ProjectId>, by: Actor) -> NewTask {
    NewTask {
        title: title.to_owned(),
        description: String::new(),
        status: TaskStatus::Todo,
        kind: TaskKind::Work,
        priority: TaskPriority::Medium,
        project_id: project.cloned(),
        inherit_default_project: true,
        assignee_agent_id: Some(agent.id.clone()),
        assignee_team_id: None,
        parent_task_id: None,
        created_by: by,
        blocked_by: Vec::new(),
        workspace_mode: None,
        model_override: None,
        effort_override: None,
        model_override_set_by: None,
        invoked_skill_path: None,
        invocation: None,
    }
}

fn say_in(db: &CompanyDb, chat: &BotChat, key: u32) {
    let send = ChatSend {
        chat: &chat.task_id,
        generation: db.bot_chat(&chat.task_id).unwrap().generation,
        key: &format!("key-{key}"),
        body: "How is it going?",
        reply_to_seq: None,
        invocation: None,
        upload_ids: &[],
        uploads: &[],
    };
    db.send_to_chat(&send).unwrap();
}

impl Fixture {
    fn bot(&self, name: &str) -> Agent {
        self.db.create_agent(new_agent(name)).unwrap()
    }

    fn main(&self, bot: &Agent) -> BotChat {
        self.db.open_main_chat(&bot.id).unwrap()
    }

    fn thread(&self, bot: &Agent) -> BotChat {
        self.db
            .make_thread(&NewThread {
                agent_id: &bot.id,
                title: None,
                start: ThreadStart::Without,
                key: None,
            })
            .unwrap()
    }

    fn say(&self, chat: &BotChat) {
        say_in(&self.db, chat, self.keys.fetch_add(1, Ordering::SeqCst));
    }

    fn task(&self, title: &str, bot: &Agent, project: Option<&ProjectId>) -> Task {
        self.engine
            .create_task(&self.company.id, new_task(title, bot, project, Actor::User))
            .unwrap()
    }

    /// A task that a run made, and that the owner then writes on, so it waits for its bot.
    fn task_of(&self, run: &Run, bot: &Agent, project: Option<&ProjectId>) -> Task {
        let task = self
            .engine
            .create_task_for_tool(
                &self.company.id,
                new_task("From here", bot, project, Actor::Agent(bot.id.clone())),
                &run.id,
            )
            .unwrap();
        self.engine
            .add_comment(&self.company.id, &Actor::User, &task.id, "Go on")
            .unwrap();
        task
    }

    async fn tick(&self) {
        self.engine.tick().await.unwrap();
    }

    fn runs(&self) -> Vec<Run> {
        let mut runs = self.db.list_runs(&RunFilter::default(), 500).unwrap();
        runs.reverse();
        runs
    }

    fn going(&self) -> Vec<Run> {
        let mut runs = self.db.unfinished_runs().unwrap();
        runs.sort_by(|a, b| a.id.cmp(&b.id));
        runs
    }

    /// The run that is going for a chat or task.
    fn run_of(&self, task: &TaskId) -> Option<Run> {
        self.going()
            .into_iter()
            .find(|run| run.task_id.as_ref() == Some(task))
    }

    async fn send_finished(&self, run: &RunId, outcome: RunOutcome) {
        let sender = {
            let going = self.stage.going.lock().unwrap();
            going
                .iter()
                .find(|(spec, _)| spec.run_id == run.as_str())
                .map(|(_, sender)| sender.clone())
                .expect("the agent of this run was started")
        };
        sender.send(finished(outcome)).await.unwrap();
    }

    async fn end(&self, run: &RunId, outcome: RunOutcome) {
        self.send_finished(run, outcome).await;
        self.ended(run).await;
    }

    async fn ended(&self, run: &RunId) {
        eventually("the run is recorded as ended", || {
            !self.going().iter().any(|going| going.id == *run)
                && self.engine.run_cancel_token(run).is_none()
        })
        .await;
    }

    fn why(&self, task: &TaskId) -> Option<RunWait> {
        self.engine
            .why_waiting(&self.company.id, task, now_ms())
            .unwrap()
    }

    fn cwd(&self, run: &RunId) -> std::path::PathBuf {
        let going = self.stage.going.lock().unwrap();
        let (spec, _) = going
            .iter()
            .find(|(spec, _)| spec.run_id == run.as_str())
            .unwrap();
        spec.cwd.clone()
    }

    fn sql(&self, sql: &str) {
        let path = self
            .store
            .company_dir(&self.company.id)
            .join("company.sqlite");
        Connection::open(path).unwrap().execute_batch(sql).unwrap();
    }

    fn budget(&self, limit_e7: i64, reservation_e7: i64) {
        self.engine
            .set_budget(
                &self.company.id,
                BudgetsSetParams {
                    company_id: self.company.id.clone(),
                    scope: BudgetScope::Company,
                    agent_id: None,
                    team_id: None,
                    limit_e7,
                    warn_percent: None,
                    hard_stop: Some(true),
                    reservation_e7: Some(reservation_e7),
                },
            )
            .unwrap();
    }

    async fn stop_all(&self) {
        for run in self.going() {
            let _ = self.engine.cancel_run(&self.company.id, &run.id);
        }
        tokio::time::timeout(PATIENCE, self.engine.idle())
            .await
            .expect("runs never finished");
        assert!(self.going().is_empty());
        assert_eq!(self.engine.runs_going(), 0);
    }
}

async fn eventually(what: &str, mut check: impl FnMut() -> bool) {
    let deadline = Instant::now() + PATIENCE;
    while !check() {
        assert!(Instant::now() < deadline, "never happened: {what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn a_bot_answers_while_it_works_and_keeps_its_other_work_waiting() {
    let f = fixture(|_| {});
    let ada = f.bot("Ada");
    let first = f.task("Long work", &ada, None);
    let second = f.task("More work", &ada, None);
    f.tick().await;
    let work = f.run_of(&first.id).expect("the first task runs");
    assert_eq!(f.going().len(), 1, "ordinary work is one at a time");

    let chat = f.main(&ada);
    f.say(&chat);
    f.tick().await;
    let talk = f.run_of(&chat.task_id).expect("the bot answers meanwhile");
    assert_eq!(f.going().len(), 2);
    assert_eq!(f.db.run_lane(&work.id).unwrap(), Some(RunLane::Work));
    assert_eq!(f.db.run_lane(&talk.id).unwrap(), Some(RunLane::Talk));
    assert_eq!(talk.rate_class, Some(RateClass::OwnerMessage));
    assert_eq!(f.cwd(&talk.id), f.cwd(&work.id), "the bot's own folder");

    // Work the main chat caused is ordinary work.
    let caused = f.task_of(&talk, &ada, None);
    f.tick().await;
    assert_eq!(
        f.why(&caused.id),
        Some(RunWait::LaneBusy {
            run: work.id.clone()
        })
    );

    // A message during the reply waits for it, and says so.
    f.say(&chat);
    f.tick().await;
    assert_eq!(f.going().len(), 2);
    assert_eq!(
        f.why(&chat.task_id),
        Some(RunWait::LaneBusy {
            run: talk.id.clone()
        })
    );
    assert_eq!(
        f.why(&second.id),
        Some(RunWait::LaneBusy {
            run: work.id.clone()
        })
    );
    f.end(&talk.id, RunOutcome::Succeeded).await;
    assert_eq!(f.why(&chat.task_id), Some(RunWait::NextPass));
    f.tick().await;
    assert!(f.run_of(&chat.task_id).is_some());
    assert!(f.run_of(&first.id).is_some(), "and the work goes on");
    assert_eq!(f.why(&chat.task_id), None, "nothing waits there");
    f.stop_all().await;
}

#[tokio::test]
async fn with_chats_off_an_agent_has_one_run_and_one_limit_as_before() {
    let f = switched_off(|config| config.runs_per_hour = 2);
    let ada = f.bot("Ada");
    f.task("Long work", &ada, None);
    f.tick().await;
    let work = f.going().remove(0);
    let (chat, _) = f.db.create_chat_thread(&ada.id, "Hello?", None).unwrap();
    f.tick().await;
    assert_eq!(f.going().len(), 1, "the message waits for the task");
    assert_eq!(
        f.why(&chat.id),
        Some(RunWait::LaneBusy {
            run: work.id.clone()
        })
    );
    f.end(&work.id, RunOutcome::Succeeded).await;
    f.tick().await;
    let talk = f.run_of(&chat.id).unwrap();
    f.end(&talk.id, RunOutcome::Succeeded).await;
    // Both runs count toward the one limit, and the bars say so.
    f.db.send_chat_message(&chat.id, "And now?").unwrap();
    f.tick().await;
    assert!(f.going().is_empty());
    let agent = f.db.get_agent(&ada.id).unwrap();
    assert_eq!(agent.limited_until, Some(f.runs()[0].created_at + HOUR));
    assert_eq!(f.engine.run_usage(now_ms()).unwrap()[0].runs, 2);
    assert_eq!(f.db.ended_by_time(&talk.id).unwrap(), None);

    // The place for the owner's messages is not there either.
    let f = switched_off(|config| config.max_runs = 1);
    let (ada, bo) = (f.bot("Ada"), f.bot("Bo"));
    f.task("Long work", &ada, None);
    f.tick().await;
    let (chat, _) = f.db.create_chat_thread(&bo.id, "Hello?", None).unwrap();
    f.tick().await;
    assert_eq!(f.going().len(), 1);
    assert_eq!(f.why(&chat.id), Some(RunWait::ComputerFull { max_runs: 1 }));
    f.stop_all().await;
}

#[tokio::test]
async fn a_waiting_script_chat_is_admitted_without_blocking_another_bot_at_upgrade() {
    let f = switched_off(|_| {});
    let script =
        f.db.create_agent(NewAgent {
            adapter: AdapterKind::Process,
            adapter_config: json!({"command":"unused-by-stage"}),
            ..new_agent("Script")
        })
        .unwrap();
    let (legacy, _) =
        f.db.create_chat_thread(&script.id, "Waiting", None)
            .unwrap();
    f.db.reconcile_bot_chats(true).unwrap();
    // The old conversation can be read, and nobody can write to it any more.
    f.db.bot_chat(&legacy.id).unwrap();
    assert_eq!(
        f.db.chat_closed(&script.id).unwrap(),
        Some(zerohead_core::ChatClosed::Program)
    );
    let chat = f.main(&f.bot("Ada"));
    f.say(&chat);

    let waiting = f.db.ready_wakeups().unwrap();
    assert_eq!(waiting[0].task_id.as_ref(), Some(&legacy.id));
    f.tick().await;
    assert!(
        f.run_of(&chat.task_id).is_some(),
        "planning reached the bot"
    );
    // A script has no bot transcript to prepare. Check the claim, even if the run
    // ended before launch, and ensure the old wake-up cannot block the next pass.
    let runs = f.runs();
    assert_eq!(
        runs.iter()
            .filter(|run| run.task_id.as_ref() == Some(&legacy.id))
            .count(),
        1
    );
    assert!(f.db.ready_wakeups().unwrap().is_empty());
    f.stop_all().await;
}

#[tokio::test]
async fn a_switch_that_cannot_be_read_starts_nothing() {
    let f = fixture(|_| {});
    let ada = f.bot("Ada");
    f.task("Work", &ada, None);
    f.sql("ALTER TABLE company_settings RENAME COLUMN bot_chats_on TO gone");
    f.tick().await;
    assert!(f.going().is_empty());
    f.sql("ALTER TABLE company_settings RENAME COLUMN gone TO bot_chats_on");
    f.tick().await;
    assert_eq!(f.going().len(), 1);
    f.stop_all().await;
}

#[tokio::test]
async fn three_threads_go_on_at_once_and_a_fourth_waits() {
    let f = fixture(|_| {});
    let ada = f.bot("Ada");
    let main = f.main(&ada);
    let threads: Vec<BotChat> = (0..4).map(|_| f.thread(&ada)).collect();
    for chat in &threads {
        f.say(chat);
    }
    f.tick().await;
    assert_eq!(f.going().len(), 3);
    let last = &threads[3].task_id;
    let waits = f.why(last);
    let Some(RunWait::ThreadsBusy { threads: busy }) = waits else {
        panic!("{waits:?}");
    };
    let first_three: Vec<TaskId> = threads[..3].iter().map(|c| c.task_id.clone()).collect();
    assert_eq!(busy, first_three);
    let one = f.run_of(&threads[0].task_id).unwrap();
    assert!(
        f.cwd(&one.id)
            .ends_with(Path::new("threads").join(threads[0].task_id.as_str())),
        "a thread has its own folder"
    );

    // Its main chat and its work go on beside them.
    f.say(&main);
    let task = f.task("Work", &ada, None);
    f.tick().await;
    assert!(f.run_of(&main.task_id).is_some() && f.run_of(&task.id).is_some());

    // The tasks a thread made share its lane, and so do not make it four.
    let own = f.task_of(&one, &ada, None);
    f.tick().await;
    assert_eq!(
        f.why(&own.id),
        Some(RunWait::LaneBusy {
            run: one.id.clone()
        })
    );
    f.end(&one.id, RunOutcome::Succeeded).await;
    f.tick().await;
    // The fourth thread waited longer than the task did.
    assert!(f.run_of(last).is_some());
    f.end(&f.run_of(last).unwrap().id, RunOutcome::Failed).await;
    f.tick().await;
    let work = f.run_of(&own.id).expect("the thread's task runs");
    assert_eq!(
        f.db.run_lane(&work.id).unwrap(),
        Some(RunLane::Thread(threads[0].task_id.clone()))
    );
    assert_eq!(f.cwd(&work.id), f.cwd(&one.id), "in the thread's folder");
    f.say(&threads[0]);
    f.tick().await;
    assert_eq!(
        f.why(&threads[0].task_id),
        Some(RunWait::LaneBusy { run: work.id })
    );
    f.stop_all().await;
}

fn target() -> RunTargetInfo {
    RunTargetInfo {
        target_key: "claude_code:".into(),
        effective_adapter: Some(AdapterKind::ClaudeCode),
        effective_model: None,
        effective_effort: None,
        fallback_reason: None,
        fallback_index: None,
        model_source: None,
    }
}

fn admission(now: i64) -> Admission<'static> {
    Admission {
        now,
        month: MONTH,
        runs_per_hour: 12,
        run_timeout_ms: 30 * 60 * 1000,
        owner_slot: false,
        shared_folder: None,
    }
}

/// Every waiting input tries to get in at the same moment, each through its own connection.
fn race(f: &Fixture, admission: Admission<'static>) -> usize {
    let tries: Vec<_> =
        f.db.ready_wakeups()
            .unwrap()
            .into_iter()
            .map(|wakeup| {
                let store = Store::open(f.store.root()).unwrap();
                (wakeup, store.company(&f.company.id).unwrap())
            })
            .collect();
    let start = std::sync::Barrier::new(tries.len());
    std::thread::scope(|scope| {
        let tries: Vec<_> = tries
            .iter()
            .map(|(wakeup, db)| {
                let start = &start;
                scope.spawn(move || {
                    start.wait();
                    db.admit_run(wakeup, &target(), &admission)
                        .unwrap()
                        .is_some()
                })
            })
            .collect();
        tries
            .into_iter()
            .map(|one| usize::from(one.join().unwrap()))
            .sum()
    })
}

#[tokio::test]
async fn one_lane_admits_one_run_however_many_try_at_once() {
    let f = fixture(|_| {});
    let ada = f.bot("Ada");
    for n in 0..4 {
        f.task(&format!("Work {n}"), &ada, None);
    }
    for _ in 0..4 {
        let thread = f.thread(&ada);
        f.say(&thread);
    }
    assert_eq!(race(&f, admission(now_ms())), 4, "one task, three threads");
    let refused = f.db.ready_wakeups().unwrap();
    assert_eq!(refused.len(), 4);
    // Not even a write that skips the checks can put a second run into a lane.
    let path = f.store.company_dir(&f.company.id).join("company.sqlite");
    let second = Connection::open(path).unwrap().execute(
        "INSERT INTO runs (id, agent_id, status, created_at, updated_at, lane_key)
         VALUES ('x', ?1, 'queued', 1, 1, 'work')",
        [ada.id.as_str()],
    );
    assert!(second.unwrap_err().to_string().contains("UNIQUE"));
}

#[tokio::test]
async fn the_last_run_of_a_start_and_the_last_room_in_a_budget_go_to_one_lane() {
    let f = fixture(|_| {});
    let ada = f.bot("Ada");
    let thread = f.thread(&ada);
    f.say(&thread);
    f.tick().await;
    let talk = f.run_of(&thread.task_id).unwrap();
    // Work for another bot from the same start: another lane, the same twelve runs.
    let (bo, cy) = (f.bot("Bo"), f.bot("Cy"));
    for bot in [&bo, &cy] {
        f.engine
            .create_task_for_tool(
                &f.company.id,
                new_task("Check", bot, None, Actor::Agent(ada.id.clone())),
                &talk.id,
            )
            .unwrap();
    }
    f.sql("UPDATE roots SET bounded = 1, used = allowed - 2");
    assert_eq!(f.db.ready_wakeups().unwrap().len(), 2);
    assert_eq!(race(&f, admission(now_ms())), 1);
    let handed = f.going().pop().unwrap();
    assert_ne!(handed.agent_id, ada.id);
    assert_eq!(f.db.run_lane(&handed.id).unwrap(), Some(RunLane::Work));
    let root = talk.root_id.clone().unwrap();
    let root = f.db.run_root(root.as_str()).unwrap();
    assert_eq!((root.used, root.allowed, root.held), (11, 12, true));
    f.end(&talk.id, RunOutcome::Succeeded).await;

    let f = fixture(|_| {});
    let ada = f.bot("Ada");
    let main = f.main(&ada);
    f.budget(100, 60);
    f.task("Work", &ada, None);
    f.say(&main);
    assert_eq!(race(&f, admission(now_ms())), 1, "there is room for one");
}

#[tokio::test]
async fn the_owner_has_one_extra_place_in_the_whole_install() {
    let f = fixture(|config| config.max_runs = 2);
    let other = f.store.create_company("Second").unwrap();
    let second = f.store.company(&other.id).unwrap();
    second.reconcile_bot_chats(true).unwrap();
    let (ada, bo) = (f.bot("Ada"), f.bot("Bo"));
    let cy = second.create_agent(new_agent("Cy")).unwrap();
    let dee = second.create_agent(new_agent("Dee")).unwrap();
    f.task("Long", &ada, None);
    f.task("Long", &bo, None);
    let more = f.task("More", &f.bot("Eve"), None);
    f.tick().await;
    assert_eq!(f.going().len(), 2);
    assert_eq!(f.why(&more.id), Some(RunWait::ComputerFull { max_runs: 2 }));

    // Full, and the message is in the second company: the work of the first one does not take
    // the place.
    let (first_chat, second_chat) = (
        second.open_main_chat(&cy.id).unwrap(),
        second.open_main_chat(&dee.id).unwrap(),
    );
    say_in(&second, &first_chat, 900);
    f.tick().await;
    assert_eq!(f.going().len(), 2);
    let answer = second.unfinished_runs().unwrap().remove(0);
    assert_eq!(answer.task_id.as_ref(), Some(&first_chat.task_id));
    assert_eq!(f.engine.runs_going(), 3);

    // There is one such place. The next message waits, also in the other company.
    say_in(&second, &second_chat, 901);
    let ada_chat = f.main(&ada);
    f.say(&ada_chat);
    f.tick().await;
    assert_eq!(f.engine.runs_going(), 3);
    for (company, chat) in [
        (&other.id, &second_chat.task_id),
        (&f.company.id, &ada_chat.task_id),
    ] {
        assert_eq!(
            f.engine.why_waiting(company, chat, now_ms()).unwrap(),
            Some(RunWait::ComputerFull { max_runs: 2 })
        );
    }

    // It is free again however the run ends: stopped, failed, refused at the start.
    f.engine.cancel_run(&other.id, &answer.id).unwrap();
    eventually("the place is free", || f.engine.runs_going() == 2).await;
    f.stage.refuse_next.store(true, Ordering::SeqCst);
    f.tick().await;
    eventually("the refused launch gave its place back", || {
        f.engine.runs_going() == 2
    })
    .await;
    let refused = f.runs().pop().unwrap();
    assert_eq!(refused.task_id.as_ref(), Some(&ada_chat.task_id));
    assert_eq!(refused.status, RunStatus::Failed);
    f.tick().await;
    let next = second.unfinished_runs().unwrap().remove(0);
    assert_eq!(next.task_id.as_ref(), Some(&second_chat.task_id));

    // The limit went down meanwhile: no message starts before the runs are down to it.
    f.engine.set_max_runs(1);
    f.engine.cancel_run(&other.id, &next.id).unwrap();
    eventually("the place is free", || f.engine.runs_going() == 2).await;
    f.say(&ada_chat);
    f.tick().await;
    assert_eq!(f.engine.runs_going(), 2);
    let one = f.going().remove(0);
    f.end(&one.id, RunOutcome::Succeeded).await;
    f.tick().await;
    assert_eq!(f.engine.runs_going(), 2, "one normal run and the message");
    assert!(f.run_of(&ada_chat.task_id).is_some());
    f.stop_all().await;
}

#[tokio::test]
async fn the_extra_place_is_free_after_every_answer() {
    let f = fixture(|config| config.max_runs = 1);
    let (ada, bo) = (f.bot("Ada"), f.bot("Bo"));
    f.task("Long", &bo, None);
    f.tick().await;
    let chat = f.main(&ada);
    for outcome in [
        RunOutcome::Succeeded,
        RunOutcome::Failed,
        RunOutcome::TimedOut,
        RunOutcome::Succeeded,
    ] {
        f.say(&chat);
        f.tick().await;
        assert_eq!(f.engine.runs_going(), 2);
        let answer = f.run_of(&chat.task_id).expect("there is a place");
        f.end(&answer.id, outcome).await;
        eventually("the place is free", || f.engine.runs_going() == 1).await;
    }
    f.stop_all().await;
}

#[tokio::test]
async fn only_a_message_the_owner_wrote_gets_the_extra_place() {
    let f = fixture(|config| config.max_runs = 1);
    let (ada, bo) = (f.bot("Ada"), f.bot("Bo"));
    let chat = f.main(&ada);
    f.say(&chat);
    f.tick().await;
    let talk = f.run_of(&chat.task_id).unwrap();
    // The bot asks, so the answer continues what the question came from.
    f.db.flag_for_owner(
        AgentNoticeParams {
            agent_id: ada.id.clone(),
            run_id: Some(talk.id.clone()),
            task_id: Some(chat.task_id.clone()),
            kind: AgentFlagKind::Question,
            title: "Which one?".into(),
            body: String::new(),
            options: Vec::new(),
            wait: false,
        },
        now_ms(),
    )
    .unwrap();
    f.end(&talk.id, RunOutcome::Succeeded).await;
    f.task("Long", &bo, None);
    f.tick().await;
    assert_eq!(f.going().len(), 1);
    f.say(&chat);
    f.tick().await;
    let answer = f.run_of(&chat.task_id).expect("his answer is his message");
    assert_eq!(answer.rate_class, Some(RateClass::OwnerMessage));
    assert_eq!(answer.root_id, talk.root_id, "and the same start");
    f.end(&answer.id, RunOutcome::Succeeded).await;

    // Asking a bot to run its chat is no message.
    f.engine
        .run_now(&f.company.id, &ada.id, Some(&chat.task_id))
        .unwrap();
    f.tick().await;
    assert!(f.run_of(&chat.task_id).is_none());
    assert_eq!(
        f.why(&chat.task_id),
        Some(RunWait::ComputerFull { max_runs: 1 })
    );
    f.stop_all().await;
}

#[tokio::test]
async fn sixty_messages_and_twelve_other_runs_are_counted_apart() {
    let f = fixture(|_| {});
    // Only one run at a time here, so we can join its event pump directly.
    let finish = async |run: &RunId| {
        f.send_finished(run, RunOutcome::Succeeded).await;
        tokio::time::timeout(PATIENCE, f.engine.idle())
            .await
            .unwrap();
        assert!(f.going().is_empty());
        assert!(f.engine.run_cancel_token(run).is_none());
    };
    let ada = f.bot("Ada");
    let chat = f.main(&ada);
    f.db.update_bot(
        &ada.id,
        &BotPatch {
            owner_per_hour: Some(3),
            ..Default::default()
        },
    )
    .unwrap();
    for _ in 0..2 {
        f.say(&chat);
        f.tick().await;
        finish(&f.run_of(&chat.task_id).unwrap().id).await;
    }
    for _ in 0..12 {
        f.engine.run_now(&f.company.id, &ada.id, None).unwrap();
        f.tick().await;
        finish(&f.going()[0].id).await;
    }
    // The thirteenth waits, and a message is still answered: the third of three.
    let task = f.task("Work", &ada, None);
    f.say(&chat);
    f.tick().await;
    let answer = f.run_of(&chat.task_id).expect("still answers");
    assert_eq!(f.going().len(), 1);
    let until = f.runs()[2].created_at + HOUR;
    assert_eq!(
        f.why(&task.id),
        Some(RunWait::AutomaticLimit { until: Some(until) })
    );
    let agent = f.db.get_agent(&ada.id).unwrap();
    assert_eq!(agent.limited_until, Some(until));
    let bars = f.engine.run_usage(now_ms()).unwrap();
    assert_eq!((bars[0].runs, bars[0].next_start_at), (12, Some(until)));
    finish(&answer.id).await;

    // The fourth message waits for the first one to leave the hour, and only that is said.
    f.say(&chat);
    f.tick().await;
    assert!(f.going().is_empty());
    let first = f.runs()[0].created_at + HOUR;
    assert_eq!(
        f.why(&chat.task_id),
        Some(RunWait::OwnerLimit { until: Some(first) })
    );
    assert_eq!(f.db.owner_limit(&ada.id, now_ms()).unwrap().used, 3);
    let limited =
        f.db.list_activity(100)
            .unwrap()
            .into_iter()
            .filter(|entry| entry.action == "agent.rate_limited")
            .count();
    assert_eq!(limited, 1, "the owner's limit has no such row");
    // At its edge.
    f.engine.tick_at(first - 1).await.unwrap();
    assert!(f.going().is_empty());
    f.engine.tick_at(first).await.unwrap();
    assert!(f.run_of(&chat.task_id).is_some());
    assert_eq!(f.going().len(), 1);
    f.stop_all().await;
}

#[tokio::test]
async fn a_bot_at_the_owners_limit_still_works_and_the_start_value_is_sixty() {
    let f = fixture(|_| {});
    let ada = f.bot("Ada");
    let chat = f.main(&ada);
    let limit = f.db.owner_limit(&ada.id, now_ms()).unwrap();
    assert_eq!((limit.used, limit.per_hour, limit.until), (0, 60, None));
    let now = now_ms();
    for n in 0..60 {
        f.sql(&format!(
            "INSERT INTO runs (id, agent_id, status, rate_class, created_at, updated_at)
             VALUES ('old-{n}', '{}', 'succeeded', 'owner_message', {now}, {now})",
            ada.id
        ));
    }
    f.say(&chat);
    let task = f.task("Work", &ada, None);
    f.tick().await;
    assert!(f.run_of(&task.id).is_some());
    assert!(f.run_of(&chat.task_id).is_none());
    f.sql("DELETE FROM runs WHERE id = 'old-0'");
    f.tick().await;
    assert!(f.run_of(&chat.task_id).is_some(), "the sixtieth");
    f.stop_all().await;
}

#[tokio::test]
async fn with_no_runs_per_hour_only_the_owner_starts_something() {
    let f = fixture(|config| config.runs_per_hour = 0);
    let ada = f.bot("Ada");
    let task = f.task("Work", &ada, None);
    let chat = f.main(&ada);
    f.say(&chat);
    f.tick().await;
    assert_eq!(f.going().len(), 1);
    assert!(f.run_of(&chat.task_id).is_some());
    assert_eq!(
        f.why(&task.id),
        Some(RunWait::AutomaticLimit { until: None })
    );
    // His own limit can be 0 too. Then nothing is answered.
    let none = BotPatch {
        owner_per_hour: Some(0),
        ..Default::default()
    };
    f.db.update_bot(&ada.id, &none).unwrap();
    f.end(&f.going()[0].id, RunOutcome::Succeeded).await;
    f.say(&chat);
    f.tick().await;
    assert!(f.going().is_empty());
    assert_eq!(
        f.why(&chat.task_id),
        Some(RunWait::OwnerLimit { until: None })
    );
    f.stop_all().await;
}

#[tokio::test]
async fn a_reservation_holds_the_other_lane_and_shows_there() {
    let f = fixture(|_| {});
    let ada = f.bot("Ada");
    f.budget(100, 60);
    f.task("Work", &ada, None);
    f.tick().await;
    let work = f.going().remove(0);
    let agent = f.db.get_agent(&ada.id).unwrap();
    assert!(agent.holds.is_empty(), "nothing waits: {:?}", agent.holds);

    let chat = f.main(&ada);
    f.engine
        .set_chat_options(&zerohead_core::BotChatsOptionsParams {
            company_id: f.company.id.clone(),
            task_id: chat.task_id.clone(),
            adapter_override: Some(Some(AdapterKind::Codex)),
            answer_only: None,
        })
        .unwrap();
    let now = now_ms();
    f.store
        .upsert_usage_window(AdapterKind::Codex, "5-hour", 100.0, Some(now + HOUR), now)
        .unwrap();
    f.say(&chat);
    f.tick().await;
    assert_eq!(f.going().len(), 1, "two reservations do not fit");
    assert!(matches!(
        f.why(&chat.task_id),
        Some(RunWait::BudgetReserved { .. })
    ));
    let agent = f.db.get_agent(&ada.id).unwrap();
    assert!(
        matches!(&agent.holds[..], [AgentHold::BudgetReserved { .. }]),
        "{:?}",
        agent.holds
    );
    assert!(!agent.budget_blocked);
    assert_eq!(
        agent.usage_limited_until, None,
        "Codex is full, the bot's Claude Code isn't"
    );
    // The run ends with no report, so it is charged 60. Then the budget is used up for both.
    f.end(&work.id, RunOutcome::Succeeded).await;
    f.tick().await;
    assert!(f.going().is_empty());
    assert!(matches!(
        f.why(&chat.task_id),
        Some(RunWait::BudgetReached { budget: Some(_) })
    ));
    f.store
        .upsert_usage_window(
            AdapterKind::Codex,
            "5-hour",
            10.0,
            Some(now + HOUR),
            now + 1,
        )
        .unwrap();
    f.budget(1_000, 60);
    f.tick().await;
    assert!(f.run_of(&chat.task_id).is_some(), "it answers by itself");
    f.stop_all().await;
}

#[tokio::test]
async fn a_hold_a_pause_and_a_missing_sandbox_stop_every_lane() {
    let f = fixture(|_| {});
    let ada = f.bot("Ada");
    let chat = f.main(&ada);
    let thread = f.thread(&ada);
    let task = f.task("Work", &ada, None);
    f.say(&chat);
    f.say(&thread);
    let waits = |why: RunWait| {
        for id in [&chat.task_id, &thread.task_id, &task.id] {
            assert_eq!(f.why(id), Some(why.clone()));
        }
    };
    f.db.set_agent_status(&ada.id, AgentStatus::Paused).unwrap();
    f.tick().await;
    assert!(f.going().is_empty());
    waits(RunWait::Paused);
    f.db.set_agent_status(&ada.id, AgentStatus::Active).unwrap();

    f.db.raise_spend_fault(&zerohead_core::SpendFault {
        raised_at: now_ms(),
        run_id: None,
        detail: "full".into(),
    })
    .unwrap();
    f.tick().await;
    assert!(f.going().is_empty());
    waits(RunWait::SpendFault);
    f.engine.acknowledge_spend_fault(&f.company.id).unwrap();

    f.sql("UPDATE company_settings SET low_trust_requires_sandbox = 1; UPDATE agents SET trust = 'low'");
    f.tick().await;
    assert!(f.going().is_empty());
    waits(RunWait::SandboxRequired);
    f.sql("UPDATE agents SET trust = 'trusted'");

    let hold = f.engine.hold_for_update().await;
    f.tick().await;
    assert!(f.going().is_empty());
    waits(RunWait::Updating);
    drop(hold);
    f.tick().await;
    assert_eq!(f.going().len(), 3, "each once it can");
    f.stop_all().await;
}

#[tokio::test]
async fn a_start_out_of_runs_says_so() {
    let f = fixture(|_| {});
    let ada = f.bot("Ada");
    let thread = f.thread(&ada);
    f.say(&thread);
    f.sql("UPDATE roots SET bounded = 1, used = allowed - 1");
    f.tick().await;
    assert!(f.going().is_empty());
    let Some(RunWait::RunLimit { root }) = f.why(&thread.task_id) else {
        panic!("{:?}", f.why(&thread.task_id));
    };
    let root = f.db.run_root(&root).unwrap();
    f.db.extend_run_root(&root.id, root.revision, "go on")
        .unwrap();
    f.tick().await;
    assert!(f.run_of(&thread.task_id).is_some());
    f.stop_all().await;
}

fn docker(f: &Fixture, folder: &Path) -> ProjectId {
    f.db.create_project_with_options(
        "Boxed",
        folder.to_str().unwrap(),
        WorkspaceMode::InPlace,
        None,
        SandboxMode::Docker,
        Some(&json!({"image": "zerohead-agent:latest"})),
    )
    .unwrap()
    .id
}

#[tokio::test]
async fn a_slow_launch_does_not_keep_the_owner_waiting() {
    let f = fixture(|config| {
        config.max_runs = 1;
        config.tick = Duration::from_millis(20);
    });
    let ada = f.bot("Ada");
    let folder = tempfile::tempdir().unwrap();
    let project = docker(&f, folder.path());
    let task = f.task("In a box", &ada, Some(&project));
    f.engine.start();
    f.gate.entered.acquire().await.unwrap().forget();
    let slow = f.run_of(&task.id).unwrap();
    assert_eq!(slow.status, RunStatus::Queued);
    assert_eq!(f.engine.runs_going(), 1, "it has its place already");

    let chat = f.main(&ada);
    f.say(&chat);
    eventually("the message is answered", || {
        f.run_of(&chat.task_id)
            .is_some_and(|run| run.status == RunStatus::Running)
    })
    .await;
    assert_eq!(f.run_of(&task.id).unwrap().status, RunStatus::Queued);

    // Pausing changes nothing for a run that has begun, and an archive says that it has.
    f.db.set_agent_status(&ada.id, AgentStatus::Paused).unwrap();
    let archived = f.engine.archive_agent(&f.company.id, &ada.id);
    assert!(archived.unwrap_err().to_string().contains("is working"));
    f.db.set_agent_status(&ada.id, AgentStatus::Active).unwrap();

    // Stopped while it only launches: no agent starts, and it is no failure.
    f.engine.cancel_run(&f.company.id, &slow.id).unwrap();
    f.gate.open.add_permits(1);
    f.ended(&slow.id).await;
    let run = f.db.get_run(&slow.id).unwrap();
    assert_eq!(run.status, RunStatus::Cancelled);
    assert_eq!(f.stage.going.lock().unwrap().len(), 1, "only the answer");
    assert!(f.db.get_task(&task.id).unwrap().checkout_run_id.is_none());
    f.engine.shutdown().await;
    assert!(f.going().is_empty());
}

#[tokio::test]
async fn what_breaks_off_in_a_launch_or_a_pass_gives_its_place_back() {
    let f = fixture(|config| {
        config.mcp_bridge = Some(Arc::new(|_| Box::pin(async { panic!("injected") })));
        config.openrouter_key = Arc::new(|| panic!("injected"));
    });
    let ada = f.bot("Ada");
    let folder = tempfile::tempdir().unwrap();
    let project = docker(&f, folder.path());
    let task = f.task("In a box", &ada, Some(&project));
    f.tick().await;
    eventually("the run ended", || f.engine.runs_going() == 0).await;
    let run = f.runs().remove(0);
    assert_eq!(run.status, RunStatus::Failed);
    assert!(run.error.unwrap().contains("broke off"));
    assert!(f.db.get_task(&task.id).unwrap().checkout_run_id.is_none());

    // The pass claims Ada's run and then breaks off at the agent after her.
    f.task("Fine", &ada, None);
    let bo = f.db.create_agent(NewAgent {
        adapter: AdapterKind::Pi,
        adapter_config: json!({"model": "openrouter/some/model"}),
        ..new_agent("Bo")
    });
    let bo = bo.unwrap();
    let broken = f.task("Breaks the pass", &bo, None);
    assert!(f.engine.tick().await.is_err());
    assert_eq!(f.runs().len(), 2);
    assert!(f.going().is_empty());
    assert_eq!(f.engine.runs_going(), 0);
    assert!(f.stage.going.lock().unwrap().is_empty());
    // The next pass is a normal one.
    f.sql(&format!(
        "UPDATE wakeups SET status = 'done' WHERE task_id = '{}'",
        broken.id
    ));
    let again = f.task("Again", &ada, None);
    f.tick().await;
    assert!(f.run_of(&again.id).is_some());
    f.stop_all().await;
}

#[tokio::test]
async fn an_update_waits_for_a_launch_and_nothing_new_starts_meanwhile() {
    let f = fixture(|config| config.tick = Duration::from_millis(20));
    let ada = f.bot("Ada");
    let folder = tempfile::tempdir().unwrap();
    let project = docker(&f, folder.path());
    let task = f.task("In a box", &ada, Some(&project));
    f.engine.start();
    f.gate.entered.acquire().await.unwrap().forget();
    let engine = f.engine.clone();
    let hold = tokio::spawn(async move { engine.hold_for_update().await });
    eventually("the hold is on", || {
        matches!(
            f.engine.run_now(&f.company.id, &ada.id, None),
            Err(EngineError::Conflict(_))
        )
    })
    .await;
    let chat = f.main(&ada);
    f.say(&chat);
    tokio::time::timeout(PATIENCE, f.tick()).await.unwrap();
    assert!(!hold.is_finished(), "a run is still launching");
    assert!(f.run_of(&chat.task_id).is_none());
    f.gate.open.add_permits(1);
    let hold = hold.await.unwrap();
    assert_eq!(hold.runs_going(), 1);
    f.end(&f.run_of(&task.id).unwrap().id, RunOutcome::Succeeded)
        .await;
    eventually("nothing is going", || hold.runs_going() == 0).await;
    drop(hold);
    eventually("the message is answered", || {
        f.run_of(&chat.task_id).is_some()
    })
    .await;
    f.engine.shutdown().await;
}

#[tokio::test]
async fn a_shutdown_ends_a_run_that_is_only_launching() {
    let f = fixture(|config| config.tick = Duration::from_millis(20));
    let ada = f.bot("Ada");
    let folder = tempfile::tempdir().unwrap();
    let project = docker(&f, folder.path());
    f.task("In a box", &ada, Some(&project));
    f.engine.start();
    f.gate.entered.acquire().await.unwrap().forget();
    let engine = f.engine.clone();
    let token = f.engine.run_cancel_token(&f.going()[0].id).unwrap();
    let down = tokio::spawn(async move { engine.shutdown().await });
    tokio::time::timeout(PATIENCE, token.cancelled())
        .await
        .unwrap();
    assert!(!down.is_finished());
    f.gate.open.add_permits(1);
    tokio::time::timeout(PATIENCE, down).await.unwrap().unwrap();
    assert_eq!(f.runs()[0].status, RunStatus::Cancelled);
    assert!(f.stage.going.lock().unwrap().is_empty());
    assert_eq!(f.engine.runs_going(), 0);
}

#[tokio::test]
async fn talking_does_not_put_a_check_in_off() {
    let f = fixture(|_| {});
    let ada = f.db.create_agent(NewAgent {
        heartbeat_interval_s: Some(3600),
        ..new_agent("Ada")
    });
    let ada = ada.unwrap();
    let chat = f.main(&ada);
    let thread = f.thread(&ada);
    f.say(&chat);
    f.say(&thread);
    f.tick().await;
    assert_eq!(f.going().len(), 2);
    // Both still talk, and one ended much later than the check-in was due.
    let due = ada.created_at + HOUR;
    f.engine.tick_at(due - 1).await.unwrap();
    assert_eq!(f.going().len(), 2);
    f.engine.tick_at(due).await.unwrap();
    let check_in = f.going().pop().unwrap();
    assert_eq!((check_in.task_id.clone(), f.going().len()), (None, 3));
    assert_eq!(f.db.run_lane(&check_in.id).unwrap(), Some(RunLane::Work));

    // While it works no other one is due, and the next counts from its end.
    f.engine.tick_at(due + 2 * HOUR).await.unwrap();
    assert!(f.db.pending_wakeups().unwrap().is_empty());
    f.end(&check_in.id, RunOutcome::Succeeded).await;
    let ended = f.db.last_worked_at(&ada.id).unwrap().unwrap();
    f.end(&f.run_of(&chat.task_id).unwrap().id, RunOutcome::Succeeded)
        .await;
    assert_eq!(f.db.last_worked_at(&ada.id).unwrap(), Some(ended));
    f.engine.tick_at(ended + HOUR - 1).await.unwrap();
    assert_eq!(f.going().len(), 1);
    f.engine.tick_at(ended + HOUR).await.unwrap();
    assert_eq!(f.going().len(), 2);
    f.stop_all().await;
}

#[tokio::test]
async fn talking_ends_after_ten_minutes_and_work_as_configured() {
    let f = fixture(|_| {});
    let ada = f.bot("Ada");
    let chat = f.main(&ada);
    f.say(&chat);
    let task = f.task("Work", &ada, None);
    f.tick().await;
    let limit_of = |run: &RunId| {
        let going = f.stage.going.lock().unwrap();
        let spec = &going
            .iter()
            .find(|(s, _)| s.run_id == run.as_str())
            .unwrap()
            .0;
        spec.timeout
    };
    let talk = f.run_of(&chat.task_id).unwrap();
    let work = f.run_of(&task.id).unwrap();
    assert_eq!(limit_of(&talk.id), Duration::from_secs(600));
    assert_eq!(limit_of(&work.id), Duration::from_secs(1800));
    f.end(&talk.id, RunOutcome::TimedOut).await;
    assert_eq!(f.db.ended_by_time(&talk.id).unwrap(), Some(TALK_LIMIT_MS));
    f.end(&work.id, RunOutcome::Failed).await;
    assert_eq!(f.db.ended_by_time(&work.id).unwrap(), None);

    // A shorter limit wins, and a real process is stopped by it.
    let f = fixture(|config| {
        config.adapters = Arc::new(zerohead_runner::adapter);
        config.run_timeout = Duration::from_secs(1);
    });
    let hang = json!({
        "command": zerohead_fake_agent::binary_path(),
        "env": {"ZEROHEAD_FAKE_SCENARIO": "hang"},
    });
    let bo = f.db.create_agent(NewAgent {
        adapter_config: hang,
        ..new_agent("Bo")
    });
    let chat = f.main(&bo.unwrap());
    f.say(&chat);
    f.tick().await;
    f.engine.idle().await;
    let run = f.runs().remove(0);
    assert_eq!(run.status, RunStatus::TimedOut);
    assert_eq!(f.db.ended_by_time(&run.id).unwrap(), Some(1_000));
}

#[tokio::test]
async fn real_processes_a_bot_answers_while_its_task_goes_on() {
    let f = fixture(|config| config.adapters = Arc::new(zerohead_runner::adapter));
    let config = |scenario: &str| {
        json!({
            "command": zerohead_fake_agent::binary_path(),
            "env": {"ZEROHEAD_FAKE_SCENARIO": scenario},
        })
    };
    let ada =
        f.db.create_agent(NewAgent {
            adapter_config: config("hang"),
            ..new_agent("Ada")
        })
        .unwrap();
    let task = f.task("Never ends", &ada, None);
    f.tick().await;
    let mut now = f.db.get_agent(&ada.id).unwrap();
    now.adapter_config = config("text_only");
    f.db.save_agent(&now).unwrap();
    let chat = f.main(&ada);
    f.say(&chat);
    f.tick().await;
    eventually("the reply is there", || {
        f.runs().iter().any(|run| {
            run.task_id.as_ref() == Some(&chat.task_id) && run.status == RunStatus::Succeeded
        })
    })
    .await;
    assert_eq!(f.run_of(&task.id).unwrap().status, RunStatus::Running);
    f.stop_all().await;
}

fn git(folder: &Path, args: &[&str]) {
    let done = Command::new("git")
        .current_dir(folder)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .output()
        .unwrap();
    assert!(done.status.success(), "{done:?}");
}

#[tokio::test]
async fn two_lanes_take_turns_in_a_project_folder_and_not_in_copies_of_it() {
    let f = fixture(|_| {});
    let (ada, bo) = (f.bot("Ada"), f.bot("Bo"));
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().to_str().unwrap();
    let project = f.db.create_project("Site", path).unwrap().id;
    // The same folder under another name.
    let again =
        f.db.create_project("Site again", &format!("{path}/."))
            .unwrap()
            .id;
    let thread = f.thread(&ada);
    f.say(&thread);
    let first = f.task("One", &ada, Some(&project));
    f.tick().await;
    let work = f.run_of(&first.id).unwrap();
    let talk = f.run_of(&thread.task_id).unwrap();
    let second = f.task_of(&talk, &ada, Some(&again));
    f.end(&talk.id, RunOutcome::Succeeded).await;
    // Another agent shares the folder today, and that stays.
    let others = f.task("Three", &bo, Some(&project));
    f.tick().await;
    assert!(f.run_of(&others.id).is_some());
    assert!(f.run_of(&second.id).is_none());
    assert_eq!(
        f.why(&second.id),
        Some(RunWait::FolderInUse {
            run: work.id.clone()
        })
    );
    f.end(&work.id, RunOutcome::Succeeded).await;
    f.tick().await;
    assert!(f.run_of(&second.id).is_some());
    f.stop_all().await;

    let repo = tempfile::tempdir().unwrap();
    git(repo.path(), &["init", "-b", "main"]);
    git(repo.path(), &["commit", "--allow-empty", "-m", "one"]);
    let copies =
        f.db.create_project_with_options(
            "Copies",
            repo.path().to_str().unwrap(),
            WorkspaceMode::Worktree,
            None,
            SandboxMode::Local,
            None,
        )
        .unwrap()
        .id;
    f.say(&thread);
    let first = f.task("One", &ada, Some(&copies));
    f.tick().await;
    let talk = f.run_of(&thread.task_id).unwrap();
    let second = f.task_of(&talk, &ada, Some(&copies));
    f.end(&talk.id, RunOutcome::Succeeded).await;
    f.tick().await;
    let (one, two) = (f.run_of(&first.id).unwrap(), f.run_of(&second.id).unwrap());
    assert_ne!(f.cwd(&one.id), f.cwd(&two.id));
    f.stop_all().await;

    // On another computer all work happens in the one folder there, also with copies on here.
    let remote = f.db.update_project_with_options(
        &copies,
        None,
        None,
        None,
        None,
        Some(SandboxMode::Ssh),
        Some(Some(
            &json!({"host": "dev.example", "remote_path": "/srv/site"}),
        )),
    );
    remote.unwrap();
    f.gate.open.add_permits(8);
    f.say(&thread);
    f.tick().await;
    let talk = f.run_of(&thread.task_id).unwrap();
    let first = f.task("Three", &ada, Some(&copies));
    f.tick().await;
    let work = f.run_of(&first.id).unwrap();
    let second = f.task_of(&talk, &ada, Some(&copies));
    f.end(&talk.id, RunOutcome::Succeeded).await;
    f.tick().await;
    assert_eq!(
        f.why(&second.id),
        Some(RunWait::FolderInUse { run: work.id })
    );
    f.stop_all().await;
}

#[tokio::test]
async fn a_restart_ends_every_lane_and_what_waits_runs_once() {
    let f = fixture(|_| {});
    let ada = f.bot("Ada");
    let chat = f.main(&ada);
    let thread = f.thread(&ada);
    f.task("Work", &ada, None);
    f.say(&chat);
    f.say(&thread);
    assert_eq!(race(&f, admission(now_ms())), 3);
    f.say(&chat);
    // What the next server finds, with rows from before lanes were kept.
    f.sql("UPDATE runs SET lane_key = NULL WHERE status = 'queued'");
    f.tick().await;
    assert_eq!(f.going().len(), 3, "a run with no key still has its lane");
    f.engine.recover().unwrap();
    assert!(f.going().is_empty());
    assert!(f.runs().iter().all(|run| run.status == RunStatus::Failed));
    f.tick().await;
    assert_eq!(f.going().len(), 1, "only the message that still waited");
    assert!(f.run_of(&chat.task_id).is_some());
    f.stop_all().await;
}

/// A model that is out of quota, and then another that answers.
#[tokio::test]
async fn another_model_takes_over_in_the_same_lane() {
    let f = fixture(|_| {});
    let ada =
        f.db.create_agent(NewAgent {
            fallback_chain: vec![zerohead_core::FallbackTarget {
                adapter: AdapterKind::Codex,
                model: None,
                provider: None,
                effort: None,
            }],
            fallback_mode: Some(zerohead_core::FallbackMode::Custom),
            ..new_agent("Ada")
        })
        .unwrap();
    let chat = f.main(&ada);
    f.say(&chat);
    let task = f.task("Work", &ada, None);
    f.tick().await;
    let talk = f.run_of(&chat.task_id).unwrap();
    let sender = f.stage.going.lock().unwrap()[0].1.clone();
    assert_eq!(f.stage.going.lock().unwrap()[0].0.run_id, talk.id.as_str());
    sender
        .send(RunEvent::Finished {
            outcome: RunOutcome::Failed,
            exit_code: Some(1),
            result_text: None,
            error: Some("HTTP 429 too many requests".into()),
        })
        .await
        .unwrap();
    f.ended(&talk.id).await;
    f.tick().await;
    let retry = f.run_of(&chat.task_id).expect("the other model answers");
    assert_eq!(retry.effective_adapter, Some(AdapterKind::Codex));
    assert_eq!(f.db.run_lane(&retry.id).unwrap(), Some(RunLane::Talk));
    assert_eq!(
        retry.rate_class,
        Some(RateClass::Automatic),
        "it is a retry"
    );
    assert!(f.run_of(&task.id).is_some());
    f.stop_all().await;
}

#[tokio::test]
async fn a_chats_tool_and_permission_do_not_change_the_bots_work_lane() {
    let f = fixture(|_| {});
    let bot = f.bot("Ada");
    let chat = f.main(&bot);
    f.engine
        .set_chat_options(&zerohead_core::BotChatsOptionsParams {
            company_id: f.company.id.clone(),
            task_id: chat.task_id.clone(),
            adapter_override: Some(Some(AdapterKind::Codex)),
            answer_only: Some(true),
        })
        .unwrap();
    let task = f.task("Work", &bot, None);
    f.say(&chat);
    f.tick().await;
    let work = f.run_of(&task.id).unwrap();
    let reply = f.run_of(&chat.task_id).unwrap();
    {
        let going = f.stage.going.lock().unwrap();
        for (run, tool, policy) in [
            (
                &work,
                AdapterKind::ClaudeCode,
                zerohead_runner::RunPolicy::Normal,
            ),
            (
                &reply,
                AdapterKind::Codex,
                zerohead_runner::RunPolicy::BotAnswerOnly,
            ),
        ] {
            let (spec, _) = going
                .iter()
                .find(|(spec, _)| spec.run_id == run.id.as_str())
                .unwrap();
            assert_eq!((spec.adapter, spec.policy), (tool, policy));
            assert_eq!(
                f.db.answer_only(&run.id).unwrap(),
                policy == zerohead_runner::RunPolicy::BotAnswerOnly
            );
        }
    }
    f.end(&reply.id, RunOutcome::Succeeded).await;
    f.end(&work.id, RunOutcome::Succeeded).await;
}

#[tokio::test]
async fn a_fallback_from_a_chat_tool_back_to_the_bot_keeps_its_restrictions() {
    let f = fixture(|_| {});
    let bot =
        f.db.create_agent(NewAgent {
            adapter_config: json!({
               "permission_mode":"plan", "disallowed_tools":"Bash",
               "env":{"CUSTOM_MODE":"safe"}, "model":"opus"
            }),
            fallback_chain: vec![zerohead_core::FallbackTarget {
                adapter: AdapterKind::ClaudeCode,
                model: Some("sonnet".into()),
                provider: None,
                effort: None,
            }],
            fallback_mode: Some(zerohead_core::FallbackMode::Custom),
            ..new_agent("Ada")
        })
        .unwrap();
    let chat = f.main(&bot);
    f.engine
        .set_chat_options(&zerohead_core::BotChatsOptionsParams {
            company_id: f.company.id.clone(),
            task_id: chat.task_id.clone(),
            adapter_override: Some(Some(AdapterKind::Codex)),
            answer_only: None,
        })
        .unwrap();
    let now = now_ms();
    f.store
        .upsert_usage_window(AdapterKind::Codex, "5-hour", 100.0, Some(now + HOUR), now)
        .unwrap();
    f.say(&chat);
    assert_eq!(f.why(&chat.task_id), Some(RunWait::NextPass));
    f.tick().await;
    {
        let going = f.stage.going.lock().unwrap();
        let spec = &going[0].0;
        assert_eq!(spec.adapter, AdapterKind::ClaudeCode);
        assert_eq!(spec.config["model"], "sonnet");
        assert_eq!(spec.config["permission_mode"], "plan");
        assert_eq!(spec.config["disallowed_tools"], "Bash");
        assert_eq!(spec.config["env"]["CUSTOM_MODE"], "safe");
    }
    f.stop_all().await;
}

#[tokio::test]
async fn one_unreadable_chat_choice_leaves_its_input_waiting_and_the_next_runs() {
    let f = fixture(|_| {});
    let bot = f.bot("Ada");
    let chat = f.main(&bot);
    f.say(&chat);
    let work = f.task("Independent work", &bot, None);
    f.sql("UPDATE bot_chats SET adapter_override='unknown'");
    f.tick().await;
    assert!(f.run_of(&chat.task_id).is_none());
    assert!(f.db.pending_wakeup_of(&chat.task_id).unwrap().is_some());
    assert!(f.run_of(&work.id).is_some());
    f.stop_all().await;
}

#[tokio::test]
async fn answer_only_skips_a_fallback_that_could_start_other_servers() {
    let f = fixture(|_| {});
    let bot =
        f.db.create_agent(NewAgent {
            fallback_chain: [AdapterKind::Cursor, AdapterKind::Codex]
                .into_iter()
                .map(|adapter| zerohead_core::FallbackTarget {
                    adapter,
                    model: None,
                    provider: None,
                    effort: None,
                })
                .collect(),
            fallback_mode: Some(zerohead_core::FallbackMode::Custom),
            ..new_agent("Ada")
        })
        .unwrap();
    let chat = f.main(&bot);
    f.engine
        .set_chat_options(&zerohead_core::BotChatsOptionsParams {
            company_id: f.company.id.clone(),
            task_id: chat.task_id.clone(),
            adapter_override: None,
            answer_only: Some(true),
        })
        .unwrap();
    let now = now_ms();
    f.store
        .upsert_usage_window(
            AdapterKind::ClaudeCode,
            "5-hour",
            100.0,
            Some(now + HOUR),
            now,
        )
        .unwrap();
    f.say(&chat);
    f.tick().await;
    assert_eq!(
        f.run_of(&chat.task_id).unwrap().effective_adapter,
        Some(AdapterKind::Codex)
    );
    f.stop_all().await;
}
