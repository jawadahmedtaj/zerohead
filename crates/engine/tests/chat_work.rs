//! Work a bot starts from a chat (`plan/51` §4.2 and §5, appendices B, C and D): what comes back,
//! what a stop ends, and that no circle of threads, failures and results goes on for ever. Runs are
//! ended by the test, and the clock is the test's own.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use serde_json::json;
use tokio::sync::mpsc;
use zerohead_core::{
    AdapterKind, Agent, AgentTrust, Company, Event, Purpose, Run, RunEvent, RunOutcome, RunStatus,
    TaskId, TaskStatus, ThreadsReturn, WorkStep, now_ms,
};
use zerohead_engine::{Engine, EngineConfig, EngineError, RunContext, WorkRequest};
use zerohead_runner::{AgentAdapter, CancelHandle, RunHandle, RunSpec, RunnerError};
use zerohead_store::{
    BotEntryKind, BotPatch, ChatCursor, ChatSend, CompanyDb, NewAgent, RunFilter, StartedWork,
    Store, ThreadControl, WorkView,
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

struct Fixture {
    engine: Engine,
    company: Company,
    db: Arc<CompanyDb>,
    stage: Arc<Stage>,
    ada: Agent,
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
    let ada = db
        .create_agent(NewAgent {
            name: "Ada".into(),
            title: "Assistant".into(),
            reports_to: None,
            adapter: AdapterKind::ClaudeCode,
            adapter_config: json!({}),
            trust: AgentTrust::Trusted,
            heartbeat_interval_s: None,
            instructions: "Be brief.".into(),
            paused: false,
            independent: true,
            project_ids: vec![],
            default_project_id: None,
            fallback_chain: Vec::new(),
            fallback_mode: None,
            workspace_mode: None,
            full_subagent_control: None,
        })
        .unwrap();
    let main = db.open_main_chat(&ada.id).unwrap().task_id;
    Fixture {
        engine,
        company,
        db,
        stage,
        ada,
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

fn ask(title: &str, brief: &str) -> WorkRequest {
    WorkRequest {
        title: title.into(),
        brief: brief.into(),
        ..WorkRequest::default()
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

    fn always(&self) {
        let patch = BotPatch {
            threads_return: Some(ThreadsReturn::Always),
            ..BotPatch::default()
        };
        self.db.update_bot(&self.ada.id, &patch).unwrap();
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

    /// The owner writes in the main chat, and the reply starts these threads.
    async fn threads(&self, titles: &[&str]) -> Vec<StartedWork> {
        self.say(&self.main, "Look into these");
        self.tick().await;
        let reply = self.run_of(&self.main);
        let context = self.context(&reply);
        let made = titles
            .iter()
            .map(|title| {
                let brief = format!("Find out about {title}.");
                self.engine
                    .start_thread(&context, &ask(title, &brief))
                    .unwrap()
            })
            .collect();
        self.end(&reply, RunOutcome::Succeeded, "On it").await;
        made
    }

    fn work(&self, started: &StartedWork) -> WorkView {
        let thread = &started.thread.as_ref().unwrap().id;
        self.db.work_of_thread(thread).unwrap().unwrap()
    }

    fn kinds(&self, chat: &TaskId, kind: BotEntryKind) -> usize {
        let page = self.db.chat_entries(chat, ChatCursor::Newest, 1_000);
        let entries = page.unwrap().entries;
        entries.iter().filter(|entry| entry.kind == kind).count()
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

fn thread(started: &StartedWork) -> &TaskId {
    &started.thread.as_ref().unwrap().id
}

#[tokio::test]
async fn a_bot_that_starts_three_threads_in_every_reply_stops_at_twelve_runs() {
    let f = fixture();
    f.always();
    f.say(&f.main, "Look into everything");
    let mut started = 0;
    let mut last = 0;
    f.until_quiet(|f, run| {
        let cause = f.db.run_cause(&run.id).unwrap();
        last += usize::from(cause.final_answer);
        if run.purpose == Some(Purpose::Chat) && !cause.final_answer {
            for n in 0..3 {
                let more = ask(&format!("Part {n}"), &format!("Of {}", run.id));
                started += usize::from(f.engine.start_thread(&f.context(run), &more).is_ok());
            }
        }
        RunOutcome::Succeeded
    })
    .await;
    assert!(started >= 3, "{started}");
    assert_eq!(f.runs().len(), 12);
    assert_eq!(last, 1, "the twelfth only answers");
    let answer = f.runs().remove(0);
    assert!(f.prompt(&answer).contains("This is the last run"));

    // Continue allows twelve more, and then it stops again.
    let root = f.db.run_cause(&f.runs()[0].id).unwrap().root_id;
    let held = f.db.run_root(&root).unwrap();
    assert!(held.held);
    f.db.extend_run_root(&root, held.revision, "more").unwrap();
    f.until_quiet(|_, _| RunOutcome::Succeeded).await;
    assert!(f.runs().len() <= 24, "{}", f.runs().len());
}

#[tokio::test]
async fn threads_that_fail_are_not_tried_again_by_anybody() {
    let f = fixture();
    f.always();
    let made = f.threads(&["Party", "Print"]).await;
    f.until_quiet(|_, _| RunOutcome::Failed).await;
    assert_eq!(f.runs().len(), 3, "one reply and one run for each");
    for one in &made {
        let work = f.work(one);
        assert!(work.held && work.can_retry && work.answer.is_none());
    }
    assert_eq!(f.kinds(&f.main, BotEntryKind::Brought), 0);
}

#[tokio::test]
async fn a_result_that_starts_work_again_ends_with_its_start() {
    let f = fixture();
    let party = f.threads(&["Party"]).await.remove(0);
    let chat = thread(&party).clone();
    f.run(&party.task.id, RunOutcome::Succeeded, "Booked").await;
    f.say(&chat, "Now the cake");
    let before = f.runs().len();
    f.until_quiet(|f, run| {
        let cause = f.db.run_cause(&run.id).unwrap();
        if run.purpose == Some(Purpose::Chat) && !cause.final_answer {
            let more = ask("More", &format!("After {}", run.id));
            let _ = f.engine.start_work(&f.context(run), &more);
        }
        RunOutcome::Succeeded
    })
    .await;
    // The eleventh is a reply. What it asks for is refused, so it says itself what is left.
    assert_eq!(f.runs().len() - before, 11);
    let root = f.db.run_cause(&f.runs()[0].id).unwrap().root_id;
    assert!(f.db.run_root(&root).unwrap().held);
}

#[tokio::test]
async fn a_thread_knows_its_brief_and_the_main_chat_only_what_comes_over() {
    let f = fixture();
    let party = f.threads(&["Party"]).await.remove(0);
    let chat = thread(&party).clone();
    let work = f
        .run(
            &party.task.id,
            RunOutcome::Succeeded,
            "The secret is zebra.",
        )
        .await;
    assert!(work.contains("Find out about Party."), "{work}");
    assert!(!work.contains("Look into these"), "{work}");

    // The bot sees the thread and not its result.
    f.say(&f.main, "How is it going?");
    let asked = f.run(&f.main, RunOutcome::Succeeded, "It is done.").await;
    assert!(asked.contains("\"Party\": done"), "{asked}");
    assert!(!asked.contains("zebra"), "{asked}");

    // In the thread the bot has its brief and its own result, as information.
    f.say(&chat, "Sure?");
    let inside = f.run(&chat, RunOutcome::Succeeded, "Yes.").await;
    let number = party.task.number;
    assert!(inside.contains("> Find out about Party."), "{inside}");
    assert!(inside.contains(&format!("Result of task #{number}, your own work")));
    assert!(inside.contains("> The secret is zebra."), "{inside}");

    // The owner brings a line over, and the bot answers that line once.
    let id = f.work(&party).id.unwrap();
    f.db.bring_over(&chat, "It is an animal.", false, None, Some(&id), "press")
        .unwrap();
    let told = f.run(&f.main, RunOutcome::Succeeded, "Thanks").await;
    assert!(
        told.contains("The owner brought this over from Thread"),
        "{told}"
    );
    assert!(told.contains("> It is an animal."), "{told}");
    assert!(!told.contains("zebra"), "{told}");
    f.tick().await;
    assert!(f.going().is_empty());
}

#[tokio::test]
async fn the_owner_can_call_a_thread_by_a_name_the_bot_does_not_know() {
    let f = fixture();
    let made = f
        .engine
        .store()
        .company(&f.company.id)
        .unwrap()
        .make_thread(&zerohead_store::NewThread {
            agent_id: &f.ada.id,
            title: Some("Divorce papers"),
            start: zerohead_store::ThreadStart::Without,
            key: None,
        })
        .unwrap()
        .task_id;
    let number = f.db.get_task(&made).unwrap().number;
    f.say(&f.main, "What are the threads doing?");
    let prompt = f.run(&f.main, RunOutcome::Succeeded, "One is quiet.").await;
    assert!(prompt.contains(&format!("- Thread {number}: not sent yet")));
    assert!(!prompt.contains("Divorce"), "{prompt}");
    assert!(!prompt.contains("The owner names"), "{prompt}");
    f.say(&f.main, "Stop the divorce papers thread");
    let prompt = f.run(&f.main, RunOutcome::Succeeded, "Done").await;
    assert!(prompt.contains(&format!("The owner names Thread {number} here.")));
}

#[tokio::test]
async fn work_inside_a_thread_comes_back_as_one_reply() {
    let f = fixture();
    let party = f.threads(&["Party"]).await.remove(0);
    let chat = thread(&party).clone();
    f.run(&party.task.id, RunOutcome::Succeeded, "Booked").await;
    f.say(&chat, "Compare two caterers");
    f.tick().await;
    let talk = f.run_of(&chat);
    let context = f.context(&talk);
    let refused = f.engine.start_thread(&context, &ask("X", "Y"));
    assert!(refused.unwrap_err().to_string().contains("start_work"));
    let one = f
        .engine
        .start_work(&context, &ask("One", "Call one"))
        .unwrap();
    let two = f
        .engine
        .start_work(&context, &ask("Two", "Call two"))
        .unwrap();
    f.end(&talk, RunOutcome::Succeeded, "I will call both")
        .await;

    // They share the lane of the thread, so one is after the other.
    f.run(&one.task.id, RunOutcome::Succeeded, "One is cheap")
        .await;
    assert_eq!(
        f.db.get_task(&one.task.id).unwrap().status,
        TaskStatus::Done
    );
    f.run(&two.task.id, RunOutcome::Succeeded, "Two is good")
        .await;
    let told = f.run(&chat, RunOutcome::Succeeded, "Take two").await;
    assert!(
        told.contains("Reply to all of these in one answer."),
        "{told}"
    );
    assert!(told.contains("> One is cheap") && told.contains("> Two is good"));
    f.tick().await;
    assert!(f.going().is_empty());
}

#[tokio::test]
async fn stopping_work_ends_its_run_and_what_waits_for_it() {
    let f = fixture();
    let party = f.threads(&["Party"]).await.remove(0);
    f.tick().await;
    let run = f.run_of(&party.task.id);
    let id = f.work(&party).id.unwrap();
    let (chat, stopped) = f.engine.stop_work(&f.company.id, &id).unwrap();
    assert_eq!((&chat, stopped), (thread(&party), 1));
    f.ended(&run).await;
    assert_eq!(f.db.get_run(&run.id).unwrap().status, RunStatus::Cancelled);
    f.tick().await;
    assert!(f.going().is_empty());
    assert_eq!(f.kinds(&chat, BotEntryKind::Result), 0);

    f.engine.retry_work(&f.company.id, &id, "press").unwrap();
    f.engine.retry_work(&f.company.id, &id, "press").unwrap();
    f.run(&party.task.id, RunOutcome::Succeeded, "Booked").await;
    assert!(f.work(&party).held);
    f.tick().await;
    assert!(f.going().is_empty());
}

#[tokio::test]
async fn a_main_chat_can_write_to_a_thread_and_stop_it() {
    let f = fixture();
    let party = f.threads(&["Party"]).await.remove(0);
    let chat = thread(&party).clone();
    f.run(&party.task.id, RunOutcome::Succeeded, "Booked").await;
    f.say(&f.main, "Tell it to order cake");
    f.tick().await;
    let reply = f.run_of(&f.main);
    let context = f.context(&reply);
    let number = party.thread.as_ref().unwrap().number;
    let act = |control: ThreadControl<'_>| f.engine.control_thread(&context, number, &control);
    act(ThreadControl::Send("Order cake.")).unwrap();
    f.tick().await;
    let inside = f.run_of(&chat);
    let prompt = f.prompt(&inside);
    assert!(prompt.contains("You, from your main chat"), "{prompt}");
    assert!(prompt.contains("> Order cake."), "{prompt}");
    act(ThreadControl::Stop).unwrap();
    f.ended(&inside).await;
    f.end(&reply, RunOutcome::Succeeded, "Stopped it").await;
    f.tick().await;
    assert!(f.going().is_empty());
}

#[tokio::test]
async fn a_limit_says_so_and_only_the_owner_goes_on() {
    let f = fixture();
    f.say(&f.main, "Go");
    f.tick().await;
    let reply = f.run_of(&f.main);
    let root = f.db.run_cause(&reply.id).unwrap().root_id;
    let mut events = f.engine.subscribe();
    let path = f.engine.store().company_dir(&f.company.id);
    rusqlite::Connection::open(path.join("company.sqlite"))
        .unwrap()
        .execute_batch("UPDATE roots SET used = 11")
        .unwrap();
    let refused = f.engine.start_thread(&f.context(&reply), &ask("A", "B"));
    assert!(matches!(refused, Err(EngineError::Conflict(_))));
    let mut told = false;
    while let Ok(published) = events.try_recv() {
        told |= matches!(published.event, Event::RootUpdated { root: r } if r.id.as_str() == root);
    }
    assert!(told, "the owner sees the limit at once");
}

#[tokio::test]
async fn work_that_never_ends_is_told_once_and_starts_nothing() {
    let f = fixture();
    let party = f.threads(&["Party"]).await.remove(0);
    f.tick().await;
    let before = f.runs().len();
    let notes = f.kinds(&f.main, BotEntryKind::Note);
    f.later(25 * HOUR);
    for _ in 0..3 {
        f.tick().await;
        f.later(HOUR);
    }
    assert_eq!(f.kinds(&f.main, BotEntryKind::Note), notes + 1);
    assert_eq!(f.runs().len(), before);
    f.end(&f.run_of(&party.task.id), RunOutcome::Succeeded, "At last")
        .await;
    assert!(f.work(&party).held);
}

#[tokio::test]
async fn a_restart_gives_a_result_back_once_and_replays_no_reply() {
    let f = fixture();
    f.always();
    let made = f.threads(&["A", "B"]).await;
    f.tick().await;
    f.end(&f.run_of(&made[0].task.id), RunOutcome::Succeeded, "Found")
        .await;
    // The computer goes off while B works and before the main chat answers A.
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
    assert!(f.work(&made[1]).ended.is_some());
    again.tick_at(now_ms()).await.unwrap();
    let going = f.going();
    assert_eq!(going.len(), 1, "one reply about A");
    assert_eq!(going[0].task_id.as_ref(), Some(&f.main));
    // Cut short again: it failed, and nobody runs it a second time.
    again.recover().unwrap();
    again.tick_at(now_ms()).await.unwrap();
    assert!(f.going().is_empty());
}

#[tokio::test]
async fn a_reply_out_of_time_goes_on_with_its_messages_and_words() {
    let f = fixture();
    f.say(&f.main, "Read all forty reports and compare them");
    f.tick().await;
    let reply = f.run_of(&f.main);
    let text = "Twelve are read.".to_owned();
    f.send(&reply, RunEvent::Text { text }).await;
    f.end(&reply, RunOutcome::TimedOut, "").await;
    let seq = f.db.retry_seq(&f.main).unwrap().unwrap();
    for _ in 0..2 {
        let done = f.engine.continue_as_work(&f.company.id, &f.main, seq);
        // The second press finds that it was done.
        let _ = done;
    }
    let waiting = f.db.pending_wakeups().unwrap();
    assert_eq!(waiting.len(), 1);
    let task = waiting[0].task_id.clone().unwrap();
    let prompt = f.run(&task, RunOutcome::Succeeded, "All compared").await;
    assert!(prompt.contains("Read all forty reports and compare them"));
    assert!(prompt.contains("Twelve are read."), "{prompt}");
    let told = f.run(&f.main, RunOutcome::Succeeded, "Here it is").await;
    assert!(told.contains("> All compared"), "{told}");
}

#[tokio::test]
async fn a_card_is_told_what_its_run_does_as_a_fixed_word() {
    let f = fixture();
    let party = f.threads(&["Party"]).await.remove(0);
    f.tick().await;
    let run = f.run_of(&party.task.id);
    let mut events = f.engine.subscribe();
    let call = RunEvent::ToolCall {
        name: "Read".into(),
        summary: "/home/me/secret.txt".into(),
    };
    f.send(&run, call).await;
    eventually("the step is known", || {
        f.engine.step_of_run(&run.id) == Some(WorkStep::Reading)
    })
    .await;
    let mut chats = Vec::new();
    eventually("both chats changed", || {
        while let Ok(published) = events.try_recv() {
            if let Event::BotChatChanged {
                task_id: Some(id), ..
            } = published.event
            {
                chats.push(id);
            }
        }
        chats.contains(&f.main) && chats.contains(thread(&party))
    })
    .await;
}

#[tokio::test]
async fn a_stop_right_after_the_admission_starts_no_agent() {
    // What ends the run in the same moment as it is admitted, before it can be found and cancelled.
    for ends in [
        "UPDATE bot_chats SET epoch = epoch + 1 WHERE task_id = NEW.origin_chat_id",
        "UPDATE agents SET archived_at = 1 WHERE id = NEW.agent_id",
    ] {
        let f = fixture();
        let file = f._dir.path().join("companies").join(f.company.id.as_str());
        let sql = |text: &str| {
            let db = rusqlite::Connection::open(file.join("company.sqlite")).unwrap();
            db.execute_batch(text).unwrap();
        };
        sql(&format!(
            "CREATE TRIGGER stops AFTER INSERT ON runs BEGIN {ends}; END"
        ));
        f.say(&f.main, "Hello");
        f.tick().await;
        let run = f.runs().remove(0);
        assert_eq!(run.status, RunStatus::Cancelled, "{ends}");
        assert_eq!((run.started_at, run.cost_e7), (None, None));
        assert_eq!(run.estimated_cost_e7, None);
        assert!(f.stage.given.lock().unwrap().is_empty(), "no agent");
        assert!(f.db.pending_wakeups().unwrap().is_empty());
        sql("DROP TRIGGER stops");
        assert_eq!(f.runs().len(), 1);
    }
}
