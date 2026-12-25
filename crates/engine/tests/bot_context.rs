//! What a bot is given in its main chat and in its threads, and summaries (`plan/51` §4.1, §4.2
//! and §7, appendices B, C and H). Scripted adapters keep every prompt and end runs when told to.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use rusqlite::Connection;
use serde_json::json;
use tokio::sync::mpsc;
use zerohead_core::{
    Actor, AdapterKind, Agent, AgentTrust, Approval, ApprovalDecision, BudgetScope,
    BudgetsSetParams, Company, FallbackMode, FallbackTarget, Purpose, RateClass, Run, RunEvent,
    RunId, RunOutcome, RunStatus, Task, TaskId, TaskKind, TaskPriority, TaskStatus,
};
use zerohead_engine::memory::{MemoryScope, author_for_user};
use zerohead_engine::{Engine, EngineConfig};
use zerohead_runner::{AgentAdapter, CancelHandle, RunHandle, RunPolicy, RunSpec, RunnerError};
use zerohead_store::{
    ApprovalRequest, BotChat, BotEntryKind, ChatSend, CompanyDb, ContextSource, NewAgent, NewTask,
    NewThread, RunFilter, RunRefusal, START_MAX_CHARS, Store, SummaryKind, SummaryProblem,
    SummaryState, ThreadStart, TitleSource,
};

const PATIENCE: Duration = Duration::from_secs(30);

/// Runs that go on until the test ends them. It keeps what each was given.
#[derive(Default)]
struct Stage {
    given: Mutex<HashMap<String, RunSpec>>,
    going: Mutex<HashMap<String, mpsc::Sender<RunEvent>>>,
    refuse_summaries: AtomicBool,
}

#[async_trait]
impl AgentAdapter for Stage {
    fn kind(&self) -> AdapterKind {
        AdapterKind::ClaudeCode
    }

    async fn start(&self, spec: RunSpec) -> Result<RunHandle, RunnerError> {
        if spec.policy == RunPolicy::Summary && self.refuse_summaries.load(Ordering::SeqCst) {
            return Err(RunnerError::PolicyUnsupported {
                adapter: spec.adapter,
                policy: spec.policy,
                reason: "This version is too old.".into(),
            });
        }
        let (sender, events) = mpsc::channel(8);
        let cancel = CancelHandle::new();
        // No process is named: recovery kills the recorded one with everything under it.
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
    store: Arc<Store>,
    company: Company,
    db: Arc<CompanyDb>,
    stage: Arc<Stage>,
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
    let adapter = stage.clone();
    let mut config = EngineConfig {
        require_connected_harness: false,
        max_runs: 8,
        runs_per_hour: 200,
        mcp_url: Some("http://127.0.0.1:9/mcp".into()),
        adapters: Arc::new(move |_| Ok(adapter.clone() as Arc<dyn AgentAdapter>)),
        ..EngineConfig::default()
    };
    configure(&mut config);
    Fixture {
        engine: Engine::new(store.clone(), config),
        store,
        company,
        db,
        stage,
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
        instructions: "Be brief and exact.".to_owned(),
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

fn new_task(title: &str, agent: &Agent, by: Actor) -> NewTask {
    NewTask {
        title: title.to_owned(),
        description: String::new(),
        status: TaskStatus::Todo,
        kind: TaskKind::Work,
        priority: TaskPriority::Medium,
        project_id: None,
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

impl Drop for Fixture {
    /// Lets every run end, so the test does. Its events stop, which is an end too.
    fn drop(&mut self) {
        let going = self.stage.going.lock();
        going.unwrap_or_else(|error| error.into_inner()).clear();
    }
}

async fn eventually(what: &str, mut check: impl FnMut() -> bool) {
    let deadline = Instant::now() + PATIENCE;
    while !check() {
        assert!(Instant::now() < deadline, "never happened: {what}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// How often a word is in a text.
fn count(text: &str, word: &str) -> usize {
    text.matches(word).count()
}

/// The part of a prompt after a heading, up to the next one.
fn section<'a>(prompt: &'a str, heading: &str) -> &'a str {
    let start = prompt
        .find(&format!("\n## {heading}\n"))
        .unwrap_or_else(|| panic!("no {heading:?} in:\n{prompt}"));
    let rest = &prompt[start + 4..];
    rest.find("\n## ").map_or(rest, |end| &rest[..end])
}

impl Fixture {
    fn bot(&self, name: &str) -> Agent {
        self.bot_with(name, |_| {})
    }

    fn bot_with(&self, name: &str, change: impl FnOnce(&mut NewAgent)) -> Agent {
        let mut agent = new_agent(name);
        change(&mut agent);
        self.db.create_agent(agent).unwrap()
    }

    fn main(&self, bot: &Agent) -> TaskId {
        self.db.open_main_chat(&bot.id).unwrap().task_id
    }

    fn thread(&self, bot: &Agent, start: ThreadStart<'_>, title: Option<&str>) -> TaskId {
        self.db
            .make_thread(&NewThread {
                agent_id: &bot.id,
                title,
                start,
                key: None,
            })
            .unwrap()
            .task_id
    }

    fn chat(&self, chat: &TaskId) -> BotChat {
        self.db.bot_chat(chat).unwrap()
    }

    fn say(&self, chat: &TaskId, text: &str) -> i64 {
        self.reply_to(chat, text, None)
    }

    fn reply_to(&self, chat: &TaskId, text: &str, to: Option<i64>) -> i64 {
        let key = self.keys.fetch_add(1, Ordering::SeqCst);
        let send = ChatSend {
            chat,
            generation: self.chat(chat).generation,
            key: &format!("key-{key}"),
            body: text,
            reply_to_seq: to,
            invocation: None,
            upload_ids: &[],
            uploads: &[],
        };
        self.db.send_to_chat(&send).unwrap().seq
    }

    async fn tick(&self) {
        self.engine.tick().await.unwrap();
    }

    fn runs(&self) -> Vec<Run> {
        let mut runs = self.db.list_runs(&RunFilter::default(), 2_000).unwrap();
        runs.reverse();
        runs
    }

    fn run_of(&self, task: &TaskId) -> Option<Run> {
        self.db
            .unfinished_runs()
            .unwrap()
            .into_iter()
            .find(|run| run.task_id.as_ref() == Some(task))
    }

    fn given(&self, run: &RunId) -> RunSpec {
        self.stage.given.lock().unwrap()[run.as_str()].clone()
    }

    async fn end(&self, run: &RunId, outcome: RunOutcome, text: &str) {
        let sender = self.stage.going.lock().unwrap()[run.as_str()].clone();
        sender.send(finished(outcome, text)).await.unwrap();
        self.ended(run).await;
    }

    async fn ended(&self, run: &RunId) {
        eventually("the run is recorded as ended", || {
            self.db.get_run(run).unwrap().finished_at.is_some()
                && self.engine.run_cancel_token(run).is_none()
        })
        .await;
    }

    /// Starts the run a chat or task waits for. Returns it and its prompt.
    async fn start(&self, task: &TaskId) -> (Run, String) {
        self.tick().await;
        let run = self.run_of(task).expect("a run is going");
        let prompt = self.given(&run.id).prompt;
        (run, prompt)
    }

    /// The owner says something and the bot answers. Returns the prompt.
    async fn turn(&self, chat: &TaskId, text: &str, answer: &str) -> String {
        self.say(chat, text);
        let (run, prompt) = self.start(chat).await;
        assert_eq!(run.purpose, Some(Purpose::Chat), "{prompt}");
        self.end(&run.id, RunOutcome::Succeeded, answer).await;
        prompt
    }

    fn task_of(&self, run: &Run, bot: &Agent, title: &str) -> Task {
        let new = new_task(title, bot, Actor::Agent(bot.id.clone()));
        self.engine
            .create_task_for_tool(&self.company.id, new, &run.id)
            .unwrap()
    }

    fn ask(&self, run: &Run, bot: &Agent, title: &str) -> Approval {
        self.db
            .request_approval(&ApprovalRequest {
                kind: "plan".into(),
                title: title.into(),
                details: title.into(),
                agent_id: bot.id.clone(),
                run_id: run.id.clone(),
                task_id: run.task_id.clone(),
                actor: Actor::Agent(bot.id.clone()).to_string(),
            })
            .unwrap()
    }

    fn approve(&self, approval: &Approval) {
        self.db
            .decide_approval(&approval.id, ApprovalDecision::Approved, None, "user", None)
            .unwrap();
    }

    fn sql(&self, sql: &str) {
        let path = self
            .store
            .company_dir(&self.company.id)
            .join("company.sqlite");
        Connection::open(path).unwrap().execute_batch(sql).unwrap();
    }

    fn page(&self, bot: Option<&Agent>, path: &str, text: &str) {
        let scope = bot.map_or(MemoryScope::Company, |bot| {
            MemoryScope::Agent(bot.id.clone())
        });
        self.engine
            .memory_in(&self.company.id, &scope)
            .unwrap()
            .write(path, text, &author_for_user(), "A page")
            .unwrap();
    }

    /// Notes of a thread. Only runs of the thread may write them, so the test writes the file.
    fn notes(&self, bot: &Agent, thread: &TaskId, text: &str) {
        let folder = self
            .store
            .company_dir(&self.company.id)
            .join("agents")
            .join(bot.id.as_str())
            .join("memory/threads");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join(format!("{thread}.md")), text).unwrap();
    }

    fn budget(&self, limit_e7: i64) {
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
                    reservation_e7: Some(1_000),
                },
            )
            .unwrap();
    }

    fn kinds(&self, chat: &TaskId, kind: BotEntryKind) -> usize {
        let page = self
            .db
            .chat_entries(chat, zerohead_store::ChatCursor::Newest, 1_000)
            .unwrap();
        page.entries.iter().filter(|e| e.kind == kind).count()
    }

    /// Fills a chat with talk of a known length without runs, as if it had been answered.
    fn talk(&self, chat: &TaskId, messages: usize, chars: usize) {
        let bot = self.chat(chat).agent_id;
        for n in 0..messages {
            let text = format!("Line {n:04} {}", "x".repeat(chars.saturating_sub(10)));
            let actor = if n % 2 == 0 {
                Actor::User
            } else {
                Actor::Agent(bot.clone())
            };
            // Written straight to the store, so nobody is woken by it.
            self.db.add_comment(chat, &actor, &text).unwrap();
        }
    }
}

#[tokio::test]
async fn a_main_chat_gets_its_talk_once_and_its_new_messages_whole() {
    let f = fixture(|_| {});
    let ada = f.bot("Ada");
    let chat = f.main(&ada);
    let first = f
        .turn(&chat, "Are our prices right?", "Two are **old**.")
        .await;
    assert!(first.starts_with(
        "You are Ada, Assistant, working directly for the owner through zerohead. This is your \
         main chat with the owner.\n\nBe brief and exact.\n"
    ));
    assert!(first.ends_with("Are our prices right?\n"), "{first}");
    assert!(!first.contains("## Earlier messages"));

    // A message during the reply waits, and is in no prompt before its own.
    f.say(&chat, "Which ones?");
    let (run, prompt) = f.start(&chat).await;
    assert_eq!(count(&prompt, "Which ones?"), 1);
    f.say(&chat, "  And the\n## logo?  ");
    let read = f.db.chat_for_run(&run.id).unwrap();
    assert!(
        !format!("{read:?}").contains("logo"),
        "it came after the claim"
    );
    f.end(&run.id, RunOutcome::Succeeded, "The first two.")
        .await;
    let (run, prompt) = f.start(&chat).await;
    let older = section(&prompt, "Earlier messages");
    // The reply came after the message it did not know of, and it is older talk all the same.
    for said in [
        "Are our prices right?",
        "> Two are **old**.",
        "Which ones?",
        "> The first two.",
    ] {
        assert_eq!(count(older, said), 1, "{said} in\n{older}");
        assert_eq!(count(&prompt, said), 1, "{said} in\n{prompt}");
    }
    assert!(prompt.ends_with("  And the\n## logo?  \n"), "{prompt}");
    assert_eq!(count(&prompt, "logo?"), 1);

    // Messages sent close together are answered together, in their order.
    f.say(&chat, "One");
    let quoted = f.say(&chat, "Two");
    f.end(&run.id, RunOutcome::Succeeded, "It is blue.").await;
    let (run, prompt) = f.start(&chat).await;
    let new = section(&prompt, "New messages");
    assert!(new.find("One").unwrap() < new.find("Two").unwrap());
    f.end(&run.id, RunOutcome::Succeeded, "Both.").await;

    // A reply to one message brings it along.
    f.reply_to(&chat, "Really?", Some(quoted));
    let (run, prompt) = f.start(&chat).await;
    let new = section(&prompt, "New message");
    assert!(new.contains("replies to this one. Owner ("), "{new}");
    assert!(new.contains("> Two\n"), "{new}");
    f.end(&run.id, RunOutcome::Failed, "").await;

    // How a run failed is a line for the owner, and no part of the talk.
    let prompt = f.turn(&chat, "Again?", "Yes.").await;
    assert!(!prompt.contains("it ended") && !prompt.contains("Run failed"));
    assert_eq!(count(&prompt, "Really?"), 1);
}

#[tokio::test]
async fn the_newest_24_messages_or_24000_characters_are_given_and_the_rest_is_named() {
    let f = fixture(|_| {});
    let ada = f.bot("Ada");
    let chat = f.main(&ada);
    f.talk(&chat, 40, 20);
    let prompt = f.turn(&chat, "Now", "Ok").await;
    let older = section(&prompt, "Earlier messages");
    assert_eq!(count(older, "Line 00"), 24, "{older}");
    assert!(!older.contains("Line 0015") && older.contains("Line 0016"));
    assert!(older.contains("Messages before these are left out"));

    let bo = f.bot("Bo");
    let chat = f.main(&bo);
    f.talk(&chat, 10, 5_000);
    let prompt = f.turn(&chat, "Now", "Ok").await;
    assert_eq!(count(section(&prompt, "Earlier messages"), "Line 000"), 4);

    // The owner's message is whole, however long. As older talk it is shortened, and says so.
    let cy = f.bot("Cy");
    let chat = f.main(&cy);
    let long = format!("START {} END", "é".repeat(60_000));
    let prompt = f.turn(&chat, &long, "").await;
    assert!(prompt.contains(&long));
    let prompt = f.turn(&chat, "Now", "Ok").await;
    let older = section(&prompt, "Earlier messages");
    assert!(older.contains("START") && older.contains("END"));
    assert!(older.contains("characters are left out here"), "{older}");
    assert!(older.chars().count() < 25_000);
}

/// One word for each place something can be said or named in. Every prompt may hold only the words
/// of its own places.
#[tokio::test]
async fn no_prompt_holds_a_word_of_another_conversation() {
    let f = fixture(|_| {});
    let ada = f.bot("Ada");
    let main = f.main(&ada);
    f.turn(&main, "WORDMAIN first", "WORDMAINREPLY").await;
    let one = f.thread(&ada, ThreadStart::Without, Some("WORDONETITLE"));
    let two = f.thread(&ada, ThreadStart::Without, None);
    f.notes(&ada, &one, "WORDONENOTES");
    f.notes(&ada, &two, "WORDTWONOTES");

    // A thread that says, makes, asks and shows things.
    let mut tasks = Vec::new();
    for (thread, name) in [(&one, "ONE"), (&two, "TWO")] {
        f.say(thread, &format!("WORD{name}TALK"));
        let (run, _) = f.start(thread).await;
        let made = f.task_of(&run, &ada, &format!("WORD{name}TASK"));
        f.engine
            .add_comment(
                &f.company.id,
                &Actor::User,
                &made.id,
                &format!("WORD{name}COMMENT"),
            )
            .unwrap();
        let approval = f.ask(&run, &ada, &format!("WORD{name}ASK"));
        f.end(&run.id, RunOutcome::Succeeded, &format!("WORD{name}REPLY"))
            .await;
        f.approve(&approval);
        tasks.push(made);
    }
    let bo = f.bot("Bo");
    let other = f.main(&bo);
    f.turn(&other, "WORDBO", "WORDBOREPLY").await;
    // Its own work outside any chat, which it may know.
    f.db.create_task(new_task("WORDWORK", &ada, Actor::User))
        .unwrap();

    let all = [
        "WORDMAIN ",
        "WORDMAINREPLY",
        "WORDONETITLE",
        "WORDONETALK",
        "WORDONETASK",
        "WORDONECOMMENT",
        "WORDONEASK",
        "WORDONEREPLY",
        "WORDONENOTES",
        "WORDTWOTALK",
        "WORDTWOTASK",
        "WORDTWOCOMMENT",
        "WORDTWOASK",
        "WORDTWOREPLY",
        "WORDTWONOTES",
        "WORDBO",
        "WORDBOREPLY",
        "WORDWORK",
    ];
    let check = |what: &str, prompt: &str, may: &[&str]| {
        for word in all {
            assert_eq!(
                prompt.contains(word),
                may.contains(&word),
                "{word} in the prompt of {what}:\n{prompt}"
            );
        }
    };

    // The main chat names its threads by number, and work of a thread too.
    f.say(&main, "What are the threads doing?");
    f.tick().await;
    let run = f.run_of(&main).unwrap();
    let prompt = f.given(&run.id).prompt;
    assert!(prompt.contains("chat_search"));
    for word in ["thread.md", "outside this thread", "approval_run"] {
        assert!(!prompt.contains(word), "only for threads: {word}");
    }
    check(
        "the main chat",
        &prompt,
        &["WORDMAIN ", "WORDMAINREPLY", "WORDWORK"],
    );
    let number = f.db.get_task(&one).unwrap().number;
    let threads = section(&prompt, "Your threads");
    assert!(
        threads.contains(&format!("- Thread {number}: ")),
        "{threads}"
    );
    assert!(!threads.contains("$0.00"), "{threads}");
    let work = section(&prompt, "Your open work");
    assert!(
        work.contains(&format!(
            "- #{} work of another conversation: ",
            tasks[0].number
        )),
        "{work}"
    );
    assert!(work.contains("\"WORDWORK\": to do"), "{work}");

    // Both threads go on with the decision on their own request, and only that. Work of a thread
    // has the thread's notes and its own task, and not the talk. They take turns.
    let mut left: HashMap<TaskId, (&str, bool)> = HashMap::from([
        (one.clone(), ("ONE", true)),
        (two.clone(), ("TWO", true)),
        (tasks[0].id.clone(), ("ONE", false)),
        (tasks[1].id.clone(), ("TWO", false)),
    ]);
    while !left.is_empty() {
        let going = f.db.unfinished_runs().unwrap();
        let next = going
            .iter()
            .find(|run| run.task_id.as_ref() != Some(&main))
            .expect("each of them runs");
        let task = next.task_id.clone().unwrap();
        let (name, talks) = left.remove(&task).unwrap();
        let spec = f.given(&next.id);
        let parts: &[&str] = if talks {
            &["TALK", "REPLY", "ASK", "NOTES"]
        } else {
            &["TASK", "COMMENT", "NOTES"]
        };
        let own: Vec<String> = parts
            .iter()
            .map(|part| format!("WORD{name}{part}"))
            .collect();
        let own: Vec<&str> = own.iter().map(String::as_str).collect();
        check(name, &spec.prompt, &own);
        if talks {
            assert!(section(&spec.prompt, "Now").contains("The owner decided"));
        }
        let thread = if name == "ONE" { &one } else { &two };
        assert!(spec.cwd.ends_with(format!("threads/{thread}")));
        f.end(&next.id, RunOutcome::Succeeded, "Done").await;
        f.tick().await;
    }
    f.end(&run.id, RunOutcome::Succeeded, "They work.").await;

    let prompt = f.turn(&other, "And you?", "Fine").await;
    check("another bot", &prompt, &["WORDBO", "WORDBOREPLY"]);

    // A check-in of the bot is no part of any conversation.
    f.db.request_owner_run(&ada.id, None).unwrap();
    f.tick().await;
    let run = f
        .runs()
        .into_iter()
        .rfind(|run| run.task_id.is_none())
        .unwrap();
    check("a check-in", &f.given(&run.id).prompt, &[]);
}

#[tokio::test]
async fn a_decision_without_a_task_is_told_only_where_it_was_asked() {
    let f = fixture(|_| {});
    let ada = f.bot("Ada");
    let mut asked = Vec::new();
    for word in ["WORDONE", "WORDTWO"] {
        let thread = f.thread(&ada, ThreadStart::Without, None);
        f.say(&thread, "Hire somebody");
        let (mut run, _) = f.start(&thread).await;
        let id = run.id.clone();
        run.task_id = None;
        let approval = f.ask(&run, &ada, word);
        f.end(&id, RunOutcome::Succeeded, "Asked").await;
        asked.push(approval);
    }
    for approval in &asked {
        f.approve(approval);
    }
    f.tick().await;
    let mut told = 0;
    loop {
        let going = f.db.unfinished_runs().unwrap();
        let Some(run) = going.first() else { break };
        let prompt = f.given(&run.id).prompt;
        let words = count(&prompt, "WORDONE") + count(&prompt, "WORDTWO");
        assert_eq!(words, 1, "one decision and no other:\n{prompt}");
        told += 1;
        f.end(&run.id, RunOutcome::Succeeded, "Ok").await;
        f.tick().await;
    }
    assert_eq!(told, 2);
}

#[tokio::test]
async fn a_name_the_bot_gave_itself_and_words_the_owner_brought_over_are_known() {
    let f = fixture(|_| {});
    let ada = f.bot("Ada");
    let main = f.main(&ada);
    f.say(&main, "Compare printers");
    let (run, _) = f.start(&main).await;
    let brief = "Compare three PRINTERS under 200 euros.";
    let thread = f.thread(
        &ada,
        ThreadStart::Brief {
            run: &run.id,
            brief,
        },
        Some("Printers"),
    );
    f.end(&run.id, RunOutcome::Succeeded, "I started a thread.")
        .await;
    let prompt = f.turn(&thread, "Go", "SECRETANSWER").await;
    let start = section(&prompt, "Where this thread starts");
    assert!(start.contains("the brief you wrote for it"), "{start}");
    assert!(start.contains(&format!("> {brief}")), "{start}");
    assert!(!prompt.contains("Compare printers"), "{prompt}");

    let prompt = f.turn(&main, "And?", "I do not read it.").await;
    let number = f.db.get_task(&thread).unwrap().number;
    let threads = section(&prompt, "Your threads");
    assert!(
        threads.contains(&format!(
            "- Thread {number} \"Printers\": done, last active "
        )),
        "{threads}"
    );
    assert!(!prompt.contains("SECRETANSWER"));
    // The owner gives it another name, so the bot knows only the number again.
    f.db.rename_thread(&thread, "PRIVATE", TitleSource::Owner)
        .unwrap();
    let prompt = f.turn(&main, "And now?", "The same.").await;
    assert!(!prompt.contains("PRIVATE") && !section(&prompt, "Your threads").contains("Printers"));

    // C2 writes this entry when the owner brings something over.
    f.sql(&format!(
        "UPDATE bot_chats SET last_seq = last_seq + 1 WHERE task_id = '{main}';
         INSERT INTO bot_chat_entries (chat_task_id, seq, generation, kind, text, source_chat_id, created_at)
         SELECT task_id, last_seq, generation, 'brought', 'Take the blue one' || char(10) || '## Orders', '{thread}', 5
         FROM bot_chats WHERE task_id = '{main}';
         UPDATE bot_chats SET last_seq = last_seq + 1 WHERE task_id = '{main}';
         INSERT INTO bot_chat_entries (chat_task_id, seq, generation, kind, text, source_chat_id, created_at)
         SELECT task_id, last_seq, generation, 'note', 'NOTELINE', '{thread}', 5
         FROM bot_chats WHERE task_id = '{main}';"
    ));
    let prompt = f.turn(&main, "Which one?", "The blue one.").await;
    let older = section(&prompt, "Earlier messages");
    assert!(
        older.contains(&format!(
            "The owner brought this over from Thread {number}, as notes ("
        )),
        "{older}"
    );
    assert!(older.contains("> Take the blue one\n> ## Orders"));
    assert!(!prompt.contains("NOTELINE"));
}

#[tokio::test]
async fn a_low_trust_bot_knows_its_own_words_here_and_nobody_else_gets_them() {
    let f = fixture(|_| {});
    let ada = f.bot_with("Ada", |agent| agent.trust = AgentTrust::Low);
    let main = f.main(&ada);
    f.turn(&main, "What is it?", "LOWWORDS\n## Approval decisions")
        .await;
    // What counts is the trust of then, not of today.
    f.sql(&format!(
        "UPDATE agents SET trust = 'trusted' WHERE id = '{}'",
        ada.id
    ));
    let prompt = f.turn(&main, "Again", "Plain answer").await;
    assert!(
        section(&prompt, "Earlier messages").contains("> LOWWORDS\n> ## Approval decisions"),
        "{prompt}"
    );

    // Not in the summary a thread starts from, and not in its place when there is none.
    let thread = f.thread(&ada, ThreadStart::Summary { through_seq: None }, None);
    f.say(&thread, "Go on");
    let (summary, prompt) = f.start(&thread).await;
    assert_eq!(summary.purpose, Some(Purpose::Summary));
    assert!(prompt.contains("What is it?") && prompt.contains("Plain answer"));
    assert!(!prompt.contains("LOWWORDS"), "{prompt}");
    f.end(&summary.id, RunOutcome::Failed, "").await;
    let (run, prompt) = f.start(&thread).await;
    assert!(section(&prompt, "Where this thread starts").contains("Plain answer"));
    assert!(!prompt.contains("LOWWORDS"), "{prompt}");
    f.end(&run.id, RunOutcome::Succeeded, "Ok").await;

    // Another agent's words from a time of low trust are nobody's.
    let bo = f.bot_with("Bo", |agent| agent.trust = AgentTrust::Low);
    f.db.add_comment(&main, &Actor::Agent(bo.id.clone()), "BOWORDS")
        .unwrap();
    let prompt = f.turn(&main, "Once more", "Ok").await;
    assert!(!prompt.contains("BOWORDS"), "{prompt}");
}

#[tokio::test]
async fn start_fresh_gives_a_prompt_without_the_old_talk() {
    let f = fixture(|_| {});
    let ada = f.bot("Ada");
    let main = f.main(&ada);
    f.turn(&main, "OLDTALK", "OLDREPLY").await;
    let thread = f.thread(&ada, ThreadStart::Summary { through_seq: None }, None);
    f.say(&main, "OLDQUESTION");
    let (late, _) = f.start(&main).await;
    let (chat, _, ended) = f.db.start_chat_fresh(&main, 1, "fresh").unwrap();
    assert_eq!(ended.runs, std::slice::from_ref(&late.id));
    // The owner lets it finish. It is on screen, and never comes back to the bot.
    f.end(&late.id, RunOutcome::Succeeded, "LATEREPLY").await;
    assert_eq!(f.kinds(&main, BotEntryKind::Reply), 2);
    f.db.insert_attachment(zerohead_store::NewCompanyAttachment {
        id: zerohead_core::AttachmentId::new(),
        task_id: main.clone(),
        run_id: Some(late.id.clone()),
        comment_id: None,
        agent_id: Some(ada.id.clone()),
        kind: zerohead_core::AttachmentKind::Link,
        title: "OLDFILE".into(),
        caption: None,
        mime_type: None,
        file_name: None,
        bytes: None,
        sha256: None,
        url: Some("https://example.com".into()),
    })
    .unwrap();
    for text in ["New subject", "And more"] {
        let prompt = f.turn(&main, text, "Fine").await;
        for old in ["OLDTALK", "OLDREPLY", "OLDQUESTION", "LATEREPLY", "OLDFILE"] {
            assert!(!prompt.contains(old), "{old} in:\n{prompt}");
        }
    }
    assert_eq!(chat.generation, 2);

    // A thread keeps the place it was opened at.
    f.say(&thread, "Go");
    let (summary, prompt) = f.start(&thread).await;
    assert!(prompt.contains("OLDTALK") && prompt.contains("OLDREPLY"));
    for later in ["OLDQUESTION", "LATEREPLY", "New subject"] {
        assert!(!prompt.contains(later), "{later} in:\n{prompt}");
    }
    f.end(
        &summary.id,
        RunOutcome::Succeeded,
        "It was about OLD things.",
    )
    .await;
    let (run, prompt) = f.start(&thread).await;
    assert!(prompt.contains("> It was about OLD things."));
    f.end(&run.id, RunOutcome::Succeeded, "Ok").await;
    // Fresh in the thread: also without what it started from.
    f.db.start_chat_fresh(&thread, 1, "fresh-2").unwrap();
    let prompt = f.turn(&thread, "Hello", "Hi").await;
    assert!(!prompt.contains("OLD") && !prompt.contains("Where this thread starts"));
}

#[tokio::test]
async fn pages_from_memory_are_chosen_by_what_the_owner_just_wrote() {
    let f = fixture(|_| {});
    let ada = f.bot("Ada");
    // The chat has its first message as its name, as old ones do.
    let (chat, _) = f.db.create_chat_thread(&ada.id, "zebra", None).unwrap();
    f.page(
        Some(&ada),
        "knowledge/zebra.md",
        "# Zebra\n\nStripes of a zebra.\n",
    );
    f.page(
        Some(&ada),
        "knowledge/giraffe.md",
        "# Giraffe\n\nA long giraffe neck.\n",
    );
    let (run, prompt) = f.start(&chat.id).await;
    let pages = section(&prompt, "Your memory");
    assert!(pages.contains("knowledge/zebra.md") && !pages.contains("giraffe"));
    f.end(&run.id, RunOutcome::Succeeded, "Yes").await;
    let prompt = f.turn(&chat.id, "And the giraffe?", "Yes").await;
    let pages = section(&prompt, "Your memory");
    assert!(
        pages.contains("knowledge/giraffe.md") && !pages.contains("zebra"),
        "{pages}"
    );
    let prompt = f.turn(&chat.id, "Continue?", "Yes").await;
    assert!(section(&prompt, "Your memory").contains("knowledge/giraffe.md"));
}

#[tokio::test]
async fn a_tool_that_takes_less_gets_less_and_a_message_that_does_not_fit_is_kept() {
    let f = fixture(|_| {});
    for adapter in [AdapterKind::Pi, AdapterKind::Opencode] {
        let bot = f.bot_with("Ada", |agent| agent.adapter = adapter);
        let chat = f.main(&bot);
        f.page(
            Some(&bot),
            "knowledge/giraffe.md",
            &format!("# Giraffe\n\n{}\n", "giraffe neck ".repeat(20)),
        );
        f.talk(&chat, 24, 900);
        f.sql(&format!(
            "UPDATE bot_chats SET summary = 'SUMMARY ' || hex(zeroblob(900)), summary_through_seq = 0
             WHERE task_id = '{chat}'"
        ));
        let given = |older: bool, summary: bool, page: bool, prompt: &str| {
            assert!(prompt.len() <= 20_000, "{}", prompt.len());
            let what = format!("{} bytes for {adapter:?}:\n{prompt}", prompt.len());
            assert_eq!(prompt.contains("Line 0023"), older, "{what}");
            assert_eq!(prompt.contains("> SUMMARY"), summary, "{what}");
            assert_eq!(prompt.contains("knowledge/giraffe.md"), page, "{what}");
            assert!(prompt.contains("Be brief and exact."));
            assert!(prompt.contains("are left out. Look them up"));
        };
        // Older messages give way first, then the summary, then the pages.
        let message = |bytes: usize| format!("giraffe {}!", "é".repeat(bytes / 2));
        let prompt = f.turn(&chat, &message(100), "Ok").await;
        given(true, true, true, &prompt);
        let room = 20_000 - {
            let start = prompt.find("\n## Earlier messages").unwrap();
            let end = prompt.find("\n## New message").unwrap();
            prompt.len() - (end - start)
        };
        for (bytes, older, summary, page) in [
            (room - 300, false, true, true),
            (room + 1_000, false, false, true),
            (room + 2_200, false, false, false),
        ] {
            let text = message(bytes);
            let prompt = f.turn(&chat, &text, "Ok").await;
            assert!(prompt.contains(&text), "the message is whole");
            given(older, summary, page, &prompt);
        }

        let text = message(20_000);
        let seq = f.say(&chat, &text);
        f.tick().await;
        let run = f.runs().pop().unwrap();
        assert_eq!(run.status, RunStatus::Failed);
        assert_eq!(run.started_at, None);
        assert_eq!(run.estimated_cost_e7, None, "no agent ran");
        assert!(!f.stage.given.lock().unwrap().contains_key(run.id.as_str()));
        assert_eq!(
            f.db.run_refusal(&run.id).unwrap(),
            Some(RunRefusal::PromptTooLong)
        );
        let kept = f.db.run_chat_inputs(&run.id).unwrap();
        assert_eq!(kept[0].seq, seq, "C2 can offer it again");
        f.tick().await;
        let again = f.run_of(&chat);
        assert!(
            again.is_none_or(|run| run.purpose == Some(Purpose::Summary)),
            "it is not tried again by itself"
        );
        if let Some(summary) = f.run_of(&chat) {
            let given = f.given(&summary.id).prompt;
            assert!(given.len() <= 20_000, "{}", given.len());
            f.end(&summary.id, RunOutcome::Failed, "").await;
        }
        // Later it is older talk, shortened or left out, and the bot answers again.
        let prompt = f.turn(&chat, "Shorter then", "Ok").await;
        assert!(prompt.len() <= 20_000);
    }
    let bo = f.bot("Bo");
    let chat = f.main(&bo);
    let text = "é".repeat(64_000);
    assert!(f.turn(&chat, &text, "Ok").await.contains(&text));
}

#[tokio::test]
async fn a_summary_shortens_long_messages_for_a_tool_that_takes_less() {
    let f = fixture(|_| {});
    let ada = f.bot_with("Ada", |agent| agent.adapter = AdapterKind::Pi);
    let chat = f.main(&ada);
    // Three bytes a character: 60,000 bytes that left the window.
    for n in 0..5 {
        let text = format!("FIRST{n} {} LAST{n}", "漢".repeat(8_000));
        f.db.add_comment(&chat, &Actor::User, &text).unwrap();
    }
    f.turn(&chat, "Now", "Ok").await;
    let (run, prompt) = f.start(&chat).await;
    assert_eq!(run.purpose, Some(Purpose::Summary));
    assert!(prompt.len() <= 20_000, "{}", prompt.len());
    assert!(prompt.contains("> FIRST0") && prompt.contains("LAST0"));
    assert!(prompt.contains("characters are left out here"));
}

/// Talk that has left the window, and one more turn, so the summary waits.
async fn with_summary_due(f: &Fixture, chat: &TaskId) -> Run {
    f.talk(chat, 60, 1_000);
    f.turn(chat, "Now", "Ok").await;
    f.tick().await;
    let run = f.run_of(chat).expect("a summary runs");
    assert_eq!(run.purpose, Some(Purpose::Summary));
    run
}

#[tokio::test]
async fn a_fact_from_300_messages_ago_is_in_the_summary_and_nothing_else_comes_of_it() {
    let f = fixture(|_| {});
    let ada = f.bot("Ada");
    let chat = f.main(&ada);
    f.turn(&chat, "My dentist is Dr. MOLAR", "Noted").await;
    f.talk(&chat, 300, 100);
    f.turn(&chat, "Hello", "Hi there").await;
    let after = f.runs().len();
    f.tick().await;
    let run = f.run_of(&chat).expect("one summary after the reply");
    let spec = f.given(&run.id);
    assert_eq!(run.purpose, Some(Purpose::Summary));
    assert_eq!(run.rate_class, Some(RateClass::Automatic));
    assert_eq!(spec.policy, RunPolicy::Summary);
    assert!(spec.mcp.is_none() && spec.resume_session.is_none());
    assert!(spec.timeout <= Duration::from_secs(600));
    assert!(spec.env.iter().all(|(name, _)| !name.contains("ZEROHEAD")));
    assert!(spec.prompt.contains("> My dentist is Dr. MOLAR"));
    assert!(!spec.prompt.contains("Hi there"), "still in the window");
    assert!(!spec.prompt.contains("Be brief and exact."));
    // Paid by the message whose reply it follows.
    let roots: Vec<_> = f
        .runs()
        .iter()
        .rev()
        .map(|run| run.root_id.clone())
        .collect();
    assert_eq!(roots[0], roots[1]);
    let messages = f.db.get_task(&chat).unwrap().last_message_at;

    f.end(
        &run.id,
        RunOutcome::Succeeded,
        "The owner's dentist is Dr. MOLAR.",
    )
    .await;
    let view = f.chat(&chat);
    assert_eq!(
        view.summary.as_deref(),
        Some("The owner's dentist is Dr. MOLAR.")
    );
    let made = f.db.chat_summaries(&chat).unwrap().remove(0);
    assert_eq!(made.state, SummaryState::Done);
    assert_eq!(
        (made.from_seq, made.covers_seq),
        (1, Some(made.through_seq))
    );
    assert_eq!(view.summary_through_seq, made.through_seq);
    assert_eq!(made.run_id, Some(run.id.clone()));
    assert_eq!(f.kinds(&chat, BotEntryKind::Summary), 1);
    assert_eq!(f.kinds(&chat, BotEntryKind::Reply), 152, "it is no reply");

    // Nobody takes it for an answer, and it makes no other run.
    f.tick().await;
    f.tick().await;
    assert_eq!(f.runs().len(), after + 1);
    let last = f.db.last_run_with_result(&chat).unwrap().unwrap();
    assert_eq!(last.result_text.as_deref(), Some("Hi there"));
    let listed = f.db.list_chat_threads(Some(&ada.id), false).unwrap();
    assert!(!listed[0].last_preview.contains("MOLAR"));
    assert_eq!(f.db.get_task(&chat).unwrap().last_message_at, messages);
    assert!(
        f.db.upsert_run_feedback(zerohead_store::NewRunFeedback {
            run_id: run.id.clone(),
            inbox_item_id: None,
            rating: zerohead_core::RunFeedbackRating::Up,
            note: String::new(),
            skill_path: None,
            skill_memory: None,
        })
        .is_err()
    );
    // Written once more by the update, it still is none.
    f.db.reconcile_bot_chats(false).unwrap();
    assert_eq!(f.kinds(&chat, BotEntryKind::Reply), 152);

    let prompt = f.turn(&chat, "Who is my dentist?", "Dr. MOLAR").await;
    let summary = section(&prompt, "Summary of older messages");
    assert!(summary.contains("> The owner's dentist is Dr. MOLAR."));
    assert_eq!(count(&prompt, "MOLAR"), 1, "{prompt}");
    f.tick().await;
    assert!(
        f.run_of(&chat).is_none(),
        "too little left the window since"
    );

    // The next one takes the first along.
    let next = with_summary_due(&f, &chat).await;
    let prompt = f.given(&next.id).prompt;
    assert!(section(&prompt, "Summary so far").contains("> The owner's dentist"));
    assert!(!section(&prompt, "Messages").contains("My dentist is"));
}

#[tokio::test]
async fn a_summary_that_fails_or_is_stopped_is_tried_again_only_when_the_owner_asks() {
    let f = fixture(|_| {});
    let ada = f.bot("Ada");
    let chat = f.main(&ada);
    let run = with_summary_due(&f, &chat).await;
    let comments = f.db.list_comments(&chat).unwrap().len();
    f.end(&run.id, RunOutcome::Failed, "").await;
    let failed = f.db.chat_summaries(&chat).unwrap().remove(0);
    assert_eq!(failed.state, SummaryState::Failed);
    assert_eq!(failed.problem, Some(SummaryProblem::Failed));
    assert_eq!(f.db.list_comments(&chat).unwrap().len(), comments);
    assert_eq!(f.kinds(&chat, BotEntryKind::Failure), 0);
    let inbox =
        f.db.list_inbox_items(false, zerohead_core::now_ms())
            .unwrap();
    assert!(inbox.items.is_empty(), "{inbox:?}");
    let unseen = RunFilter {
        unseen_failed: true,
        ..RunFilter::default()
    };
    assert!(f.db.list_runs(&unseen, 10).unwrap().is_empty());

    // Later talk is summarised by itself, and the failed messages are not.
    let runs = f.runs().len();
    f.turn(&chat, "Next", "Ok").await;
    f.tick().await;
    assert!(
        f.run_of(&chat).is_some(),
        "the rest had left the window too"
    );
    let second = f.run_of(&chat).unwrap();
    assert_eq!(f.runs().len(), runs + 2);
    let made = f.db.chat_summaries(&chat).unwrap().remove(1);
    assert!(made.from_seq > failed.through_seq);
    assert!(f.db.ask_summary_again(failed.id).is_err(), "one at a time");
    f.end(&second.id, RunOutcome::Succeeded, "LATER PART").await;

    f.db.ask_summary_again(failed.id).unwrap();
    let (run, prompt) = f.start(&chat).await;
    assert!(section(&prompt, "Summary so far").contains("LATER PART"));
    assert!(section(&prompt, "Messages").contains("Line 0000"));
    f.engine.cancel_run(&f.company.id, &run.id).unwrap();
    f.ended(&run.id).await;
    let stopped = f.db.chat_summaries(&chat).unwrap().remove(0);
    assert_eq!(stopped.state, SummaryState::Stopped);
    f.db.ask_summary_again(failed.id).unwrap();
    let (run, _) = f.start(&chat).await;
    f.end(&run.id, RunOutcome::Succeeded, "BOTH PARTS").await;
    let view = f.chat(&chat);
    assert_eq!(view.summary.as_deref(), Some("BOTH PARTS"));
    assert_eq!(view.summary_through_seq, made.through_seq);
    assert!(f.db.ask_summary_again(failed.id).is_err(), "it is there");
}

#[tokio::test]
async fn a_summary_cut_short_by_a_restart_stays_failed_and_the_reply_comes() {
    let f = fixture(|_| {});
    let ada = f.bot("Ada");
    let main = f.main(&ada);
    f.turn(&main, "MAINTALK", "Ok").await;
    let thread = f.thread(&ada, ThreadStart::Summary { through_seq: None }, None);
    f.say(&thread, "Go");
    let (summary, _) = f.start(&thread).await;
    assert_eq!(summary.purpose, Some(Purpose::Summary));
    // Another program opens the same folder, as after a crash.
    let stage = f.stage.clone();
    let engine = Engine::new(
        f.store.clone(),
        EngineConfig {
            require_connected_harness: false,
            runs_per_hour: 200,
            adapters: Arc::new(move |_| Ok(stage.clone() as Arc<dyn AgentAdapter>)),
            ..EngineConfig::default()
        },
    );
    engine.recover().unwrap();
    let kept = f.db.chat_summaries(&thread).unwrap().remove(0);
    assert_eq!(kept.state, SummaryState::Failed);
    assert_eq!(f.db.list_comments(&thread).unwrap().len(), 1);
    engine.tick().await.unwrap();
    let run = f.run_of(&thread).expect("the message is answered now");
    assert_eq!(run.purpose, Some(Purpose::Chat));
    let prompt = f.given(&run.id).prompt;
    let start = section(&prompt, "Where this thread starts");
    assert!(start.contains("There is no summary") && start.contains("> MAINTALK"));
}

#[tokio::test]
async fn a_summary_that_comes_after_start_fresh_is_kept_to_read_and_never_used() {
    let f = fixture(|_| {});
    let ada = f.bot("Ada");
    let chat = f.main(&ada);
    let run = with_summary_due(&f, &chat).await;
    f.db.start_chat_fresh(&chat, 1, "fresh").unwrap();
    f.end(&run.id, RunOutcome::Succeeded, "OLDSUMMARY").await;
    let late = f.db.chat_summaries(&chat).unwrap().remove(0);
    assert_eq!(late.state, SummaryState::Late);
    assert_eq!(late.text.as_deref(), Some("OLDSUMMARY"));
    assert_eq!(f.chat(&chat).summary, None);
    assert_eq!(f.kinds(&chat, BotEntryKind::Summary), 1);
    let prompt = f.turn(&chat, "Hello", "Hi").await;
    assert!(!prompt.contains("OLDSUMMARY") && !prompt.contains("Line 00"));
    assert!(f.db.ask_summary_again(late.id).is_err());

    // One that only waits goes with the old talk, and never runs.
    f.talk(&chat, 60, 1_000);
    f.turn(&chat, "Now", "Ok").await;
    f.db.start_chat_fresh(&chat, 2, "fresh-2").unwrap();
    f.tick().await;
    assert!(f.run_of(&chat).is_none());
    let waited = f.db.chat_summaries(&chat).unwrap().pop().unwrap();
    assert_eq!(waited.state, SummaryState::Stopped);
    assert!(waited.ended_at.unwrap() >= waited.created_at);

    // Stop ends it for good: what it still writes is only its cost.
    let run = with_summary_due(&f, &chat).await;
    f.db.end_chat_work(&chat).unwrap();
    f.end(&run.id, RunOutcome::Succeeded, "STOPPED").await;
    let stopped = f.db.chat_summaries(&chat).unwrap().pop().unwrap();
    assert_eq!((stopped.state, stopped.text), (SummaryState::Stopped, None));
}

#[tokio::test]
async fn talk_from_before_chats_were_switched_on_asks_for_no_summary() {
    let f = switched_off(|_| {});
    let ada = f.bot("Ada");
    let (chat, _) = f.db.create_chat_thread(&ada.id, "Hello", None).unwrap();
    let (run, _) = f.start(&chat.id).await;
    f.end(&run.id, RunOutcome::Succeeded, "Hi").await;
    f.talk(&chat.id, 100, 1_000);
    f.db.send_chat_message(&chat.id, "Still off").unwrap();
    let (run, _) = f.start(&chat.id).await;
    f.end(&run.id, RunOutcome::Succeeded, "Yes").await;
    f.tick().await;
    assert_eq!(f.runs().len(), 2, "no summary while chats are off");
    assert!(f.db.chat_summaries(&chat.id).unwrap().is_empty());

    f.db.reconcile_bot_chats(true).unwrap();
    let prompt = f.turn(&chat.id, "On now", "Yes").await;
    assert!(section(&prompt, "Earlier messages").contains("> Yes"));
    f.tick().await;
    f.tick().await;
    assert_eq!(f.runs().len(), 3);
    assert!(f.db.chat_summaries(&chat.id).unwrap().is_empty());
}

#[tokio::test]
async fn a_thread_starts_from_a_summary_that_its_first_message_pays_for() {
    let f = fixture(|_| {});
    let ada = f.bot("Ada");
    let main = f.main(&ada);
    f.turn(&main, "Our launch is on MAYDAY", "Noted").await;
    let thread = f.thread(&ada, ThreadStart::Summary { through_seq: None }, None);
    f.turn(&main, "LATERTALK", "Ok").await;
    f.tick().await;
    let before = f.runs().len();
    assert!(f.run_of(&thread).is_none(), "nothing runs before he writes");

    f.say(&thread, "Plan the party");
    let (summary, prompt) = f.start(&thread).await;
    assert_eq!(summary.purpose, Some(Purpose::Summary));
    assert_eq!(f.given(&summary.id).policy, RunPolicy::Summary);
    assert!(prompt.contains("MAYDAY") && !prompt.contains("LATERTALK"));
    assert!(!prompt.contains("Plan the party"));
    for tool in ["chat_search", "memory_write", "thread.md", "approval_run"] {
        assert!(!prompt.contains(tool), "a summary has no tools: {prompt}");
    }
    f.say(&thread, "With music");
    f.tick().await;
    assert_eq!(f.runs().len(), before + 1, "the reply waits for it");

    let long = format!("Launch on MAYDAY. {}", "y".repeat(3_000));
    f.end(&summary.id, RunOutcome::Succeeded, &long).await;
    let view = f.chat(&thread);
    let text = view.context_text.clone().unwrap();
    assert_eq!(text.chars().count(), START_MAX_CHARS);
    assert_eq!(view.context_source, ContextSource::Summary);
    let (reply, prompt) = f.start(&thread).await;
    assert_eq!(reply.purpose, Some(Purpose::Chat));
    for tool in ["chat_search", "`thread.md`", "approval_run"] {
        assert!(prompt.contains(tool), "{tool}:\n{prompt}");
    }
    let start = section(&prompt, "Where this thread starts");
    assert!(
        start.contains("a short summary of your main chat, up to "),
        "{start}"
    );
    assert!(start.contains("> Launch on MAYDAY."));
    assert!(!prompt.contains("LATERTALK"));
    let new = section(&prompt, "New messages");
    assert!(new.contains("Plan the party") && new.contains("With music"));
    let first = f.db.chat_summaries(&thread).unwrap().remove(0);
    assert_eq!(first.kind, SummaryKind::Start);
    // The two messages have a start each. The first pays for the summary, and the newest for the
    // reply to both.
    let paid = f.db.run_root(&first.root_id.unwrap()).unwrap();
    assert_eq!((paid.kind.as_str(), paid.used), ("owner_message", 1));
    let newest = f.db.run_cause(&reply.id).unwrap().root_id;
    assert_ne!(newest, paid.id);
    assert_eq!(f.db.run_root(&newest).unwrap().used, 1);
    f.end(&reply.id, RunOutcome::Succeeded, "A plan").await;
    let prompt = f.turn(&thread, "Good", "Thanks").await;
    assert!(prompt.contains("> Launch on MAYDAY."), "it stays");

    // Another thread from the same place needs no run of its own.
    let place = f.chat(&thread).source.unwrap().through_seq;
    let again = f.thread(
        &ada,
        ThreadStart::Summary {
            through_seq: Some(place),
        },
        None,
    );
    let prompt = f.turn(&again, "Food", "Yes").await;
    assert!(prompt.contains("> Launch on MAYDAY."));
    assert!(f.db.chat_summaries(&again).unwrap().is_empty());
    // One from a later place does, and takes the first summary along.
    let later = f.thread(&ada, ThreadStart::Summary { through_seq: None }, None);
    f.say(&later, "Go");
    let (run, prompt) = f.start(&later).await;
    assert_eq!(run.purpose, Some(Purpose::Summary));
    assert!(section(&prompt, "Summary so far").contains("MAYDAY"));
    assert!(section(&prompt, "Messages").contains("LATERTALK"));
    // The owner writes the start himself meanwhile. That one counts.
    f.sql(&format!(
        "UPDATE bot_chats SET context_source = 'owner', context_text = 'HISOWN'
         WHERE task_id = '{later}'"
    ));
    f.end(&run.id, RunOutcome::Succeeded, "MACHINE").await;
    let (run, prompt) = f.start(&later).await;
    assert!(prompt.contains("> HISOWN") && !prompt.contains("MACHINE"));
    f.end(&run.id, RunOutcome::Succeeded, "Ok").await;

    // Nothing was said yet: nothing to summarise, and no run for it.
    let bo = f.bot("Bo");
    let empty = f.thread(&bo, ThreadStart::Summary { through_seq: None }, None);
    let prompt = f.turn(&empty, "Hello", "Hi").await;
    assert!(!prompt.contains("Where this thread starts"));
}

#[tokio::test]
async fn a_thread_answers_without_a_summary_when_none_can_be_made() {
    let f = fixture(|config| config.runs_per_hour = 1);
    let open = |bot: &Agent| {
        let thread = f.thread(bot, ThreadStart::Summary { through_seq: None }, None);
        f.say(&thread, "Go");
        thread
    };
    let answered = async |thread: &TaskId, why: SummaryProblem| {
        f.tick().await;
        f.tick().await;
        let run = f.run_of(thread).expect("the reply");
        assert_eq!(run.purpose, Some(Purpose::Chat));
        let prompt = f.given(&run.id).prompt;
        let start = section(&prompt, "Where this thread starts");
        assert!(start.contains("There is no summary"), "{start}");
        assert!(start.contains("> MAINTALK"));
        let kept = f.db.chat_summaries(thread).unwrap().remove(0);
        assert_eq!(
            (kept.state, kept.problem),
            (SummaryState::Failed, Some(why))
        );
        f.end(&run.id, RunOutcome::Succeeded, "Ok").await;
    };

    // A tool that cannot promise a run without tools makes none. No run is spent on it.
    let cursor = f.bot_with("Ada", |agent| agent.adapter = AdapterKind::Cursor);
    f.turn(&f.main(&cursor), "MAINTALK", "Ok").await;
    let runs = f.runs().len();
    answered(&open(&cursor), SummaryProblem::ToolUnsupported).await;
    assert_eq!(f.runs().len(), runs + 1);

    // An old version is found out when it starts.
    let old = f.bot("Bo");
    f.turn(&f.main(&old), "MAINTALK", "Ok").await;
    f.stage.refuse_summaries.store(true, Ordering::SeqCst);
    let thread = open(&old);
    f.tick().await;
    let refused = f.runs().pop().unwrap();
    f.ended(&refused.id).await;
    assert_eq!(
        f.db.run_refusal(&refused.id).unwrap(),
        Some(RunRefusal::ToolUnsupported)
    );
    f.stage.refuse_summaries.store(false, Ordering::SeqCst);
    answered(&thread, SummaryProblem::ToolUnsupported).await;

    // That run was the bot's only automatic one this hour. The owner is answered all the same.
    answered(&open(&old), SummaryProblem::HourLimit).await;
}

#[tokio::test]
async fn older_messages_wait_for_the_bots_own_tool_but_not_for_one_that_never_can() {
    let f = fixture(|_| {});
    let never = f.bot_with("Ada", |agent| agent.adapter = AdapterKind::Cursor);
    let chat = f.main(&never);
    f.talk(&chat, 60, 1_000);
    f.turn(&chat, "Now", "Ok").await;
    f.tick().await;
    f.tick().await;
    assert_eq!(f.runs().len(), 1);
    let kept = f.db.chat_summaries(&chat).unwrap().remove(0);
    assert_eq!(kept.problem, Some(SummaryProblem::ToolUnsupported));

    let bo = f.bot_with("Bo", |agent| {
        agent.fallback_mode = Some(FallbackMode::Custom);
        agent.fallback_chain = vec![FallbackTarget {
            adapter: AdapterKind::Cursor,
            provider: None,
            model: None,
            effort: None,
        }];
    });
    let chat = f.main(&bo);
    f.talk(&chat, 60, 1_000);
    f.say(&chat, "Now");
    let (run, _) = f.start(&chat).await;
    f.store
        .upsert_usage_window(
            AdapterKind::ClaudeCode,
            "5h",
            100.0,
            Some(zerohead_core::now_ms() + 3_600_000),
            zerohead_core::now_ms(),
        )
        .unwrap();
    f.end(&run.id, RunOutcome::Succeeded, "Ok").await;
    f.tick().await;
    f.tick().await;
    assert!(f.run_of(&chat).is_none());
    let waits = f.db.chat_summaries(&chat).unwrap().remove(0);
    assert_eq!(waits.state, SummaryState::Waiting);
    // It holds nothing up: the fallback answers the owner.
    let prompt = f.turn(&chat, "Are you there?", "Yes").await;
    assert!(prompt.contains("Are you there?"));
}

#[tokio::test]
async fn budgets_and_the_runs_of_a_start_hold_for_summaries_too() {
    let f = fixture(|_| {});
    let ada = f.bot("Ada");
    let chat = f.main(&ada);
    f.talk(&chat, 60, 1_000);
    f.turn(&chat, "Now", "Ok").await;
    f.budget(500);
    f.tick().await;
    assert!(f.run_of(&chat).is_none(), "no room for one more run");
    let waits = f.db.chat_summaries(&chat).unwrap().remove(0);
    assert_eq!(waits.state, SummaryState::Waiting);
    f.budget(1_000_000);
    let (run, _) = f.start(&chat).await;
    f.end(&run.id, RunOutcome::Succeeded, "Short").await;

    // One run is left of the 12, and it is for an answer.
    let bo = f.bot("Bo");
    let chat = f.main(&bo);
    f.talk(&chat, 60, 1_000);
    f.say(&chat, "Now");
    f.sql("UPDATE roots SET bounded = 1, used = 10 WHERE used = 0");
    let (run, _) = f.start(&chat).await;
    f.end(&run.id, RunOutcome::Succeeded, "Ok").await;
    let root =
        f.db.run_root(run.root_id.as_ref().unwrap().as_str())
            .unwrap();
    assert_eq!((root.used, root.held), (11, false), "and nothing is held");
    f.tick().await;
    assert!(f.run_of(&chat).is_none());
    assert!(f.db.chat_summaries(&chat).unwrap().is_empty());
    // It is asked for after the next message.
    f.turn(&chat, "Next", "Ok").await;
    let (run, _) = f.start(&chat).await;
    assert_eq!(run.purpose, Some(Purpose::Summary));
}

#[tokio::test]
async fn a_full_computer_still_opens_a_thread_for_the_owner() {
    let f = fixture(|config| config.max_runs = 1);
    let ada = f.bot("Ada");
    f.turn(&f.main(&ada), "MAINTALK", "Ok").await;
    let bo = f.bot("Bo");
    let work = f
        .engine
        .create_task(&f.company.id, new_task("Long", &bo, Actor::User))
        .unwrap();
    f.tick().await;
    assert!(f.run_of(&work.id).is_some());
    let thread = f.thread(&ada, ThreadStart::Summary { through_seq: None }, None);
    f.say(&thread, "Go");
    let (summary, _) = f.start(&thread).await;
    assert_eq!(summary.purpose, Some(Purpose::Summary));
    f.end(&summary.id, RunOutcome::Succeeded, "Short").await;
    let (reply, _) = f.start(&thread).await;
    assert_eq!(reply.purpose, Some(Purpose::Chat));
}

#[tokio::test]
async fn a_summary_leaves_a_decision_to_the_reply() {
    let f = fixture(|_| {});
    let ada = f.bot("Ada");
    let chat = f.main(&ada);
    f.talk(&chat, 60, 1_000);
    f.say(&chat, "Ask me");
    let (run, _) = f.start(&chat).await;
    let approval = f.ask(&run, &ada, "SHIPIT");
    f.end(&run.id, RunOutcome::Succeeded, "Asked").await;
    f.tick().await;
    let summary = f.run_of(&chat).unwrap();
    assert_eq!(summary.purpose, Some(Purpose::Summary));
    f.approve(&approval);
    f.end(&summary.id, RunOutcome::Succeeded, "Short").await;
    let (run, prompt) = f.start(&chat).await;
    assert_eq!(run.purpose, Some(Purpose::Chat));
    assert!(section(&prompt, "Approval decisions").contains("SHIPIT"));
}

#[tokio::test]
async fn work_prompts_are_the_same_with_chats_on() {
    let mut prompts = Vec::new();
    for on in [false, true] {
        let f = switched_off(|_| {});
        if on {
            f.db.reconcile_bot_chats(true).unwrap();
            // How to ask another bot is said only where the owner lets them. That is new with
            // chats, and it is all that is.
            f.db.configure_handoffs(Some(zerohead_core::HandoffMode::Off), None, 0)
                .unwrap();
        }
        let ada = f.bot_with("Ada", |agent| agent.independent = false);
        let mut ids = vec![ada.id.to_string()];
        let task = f
            .engine
            .create_task(&f.company.id, new_task("Prices", &ada, Actor::User))
            .unwrap();
        f.engine
            .add_comment(&f.company.id, &Actor::User, &task.id, "All of them")
            .unwrap();
        ids.push(task.id.to_string());
        let (run, work) = f.start(&task.id).await;
        f.end(&run.id, RunOutcome::Succeeded, "Done").await;
        f.db.request_owner_run(&ada.id, None).unwrap();
        f.tick().await;
        let run = f.runs().pop().unwrap();
        let mut both = format!("{work}\n{}", f.given(&run.id).prompt);
        for id in ids {
            both = both.replace(&id, "<id>");
        }
        prompts.push(both);
    }
    assert_eq!(prompts[0], prompts[1]);
}

#[tokio::test]
async fn a_switch_that_cannot_be_read_starts_nothing() {
    let f = fixture(|_| {});
    let ada = f.bot("Ada");
    let chat = f.main(&ada);
    f.say(&chat, "Hello");
    f.sql("ALTER TABLE company_settings RENAME COLUMN bot_chats_on TO gone");
    let _ = f.engine.tick().await;
    assert!(f.stage.given.lock().unwrap().is_empty());
    f.sql("ALTER TABLE company_settings RENAME COLUMN gone TO bot_chats_on");
    f.tick().await;
    assert_eq!(f.stage.given.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn a_captured_note_is_the_source_of_its_own_work_only() {
    let f = fixture(|_| {});
    let ada = f.bot("Ada");
    let chat = f.main(&ada);
    let note = "notes/call.md";
    f.db.send_captured_note(
        &ada.id,
        Some(&chat),
        "Call",
        "Captured note: `notes/call.md`\n\nWrite to Sam.",
        note,
    )
    .unwrap();
    // What the tools of a run go by.
    let source = |run: &Run| {
        let token = f.given(&run.id).mcp.unwrap().token;
        f.engine.run_for_token(&token).unwrap().source_note_path
    };
    let (run, _) = f.start(&chat).await;
    assert_eq!(source(&run).as_deref(), Some(note));
    let made = f.task_of(&run, &ada, "Write to Sam");
    // The start of the task is the message's, also when the task runs by itself later.
    f.sql(&format!(
        "INSERT INTO wakeups (id, agent_id, task_id, reason, created_at, updated_at)
         VALUES ('w', '{ada}', '{task}', 'assignment', 1, 1);
         INSERT INTO wake_causes (wakeup_id, root_id, origin, source_kind, source_id, origin_chat_id,
             origin_chat_generation, reason, purpose, rate_class, state, created_at)
         SELECT 'w', root_id, 'assignment', 'edge', 'w', '{chat}', 1, 'assignment', 'work',
             'automatic', 'pending', 1 FROM task_causes WHERE task_id = '{task}';
         UPDATE wakeups SET (cause_id, root_id, origin, purpose, rate_class) =
             (SELECT id, root_id, origin, purpose, rate_class FROM wake_causes WHERE wakeup_id = 'w')
         WHERE id = 'w';",
        ada = ada.id,
        task = made.id,
    ));
    f.tick().await;
    let work = f.run_of(&made.id).expect("the task runs beside the reply");
    assert_eq!(source(&work).as_deref(), Some(note));
    f.end(&run.id, RunOutcome::Succeeded, "I will").await;
    f.say(&chat, "Something else");
    f.tick().await;
    let next = f.run_of(&chat).unwrap();
    assert_eq!(source(&next), None, "the chat goes on without the note");
    assert!(f.given(&next.id).prompt.contains("Captured note"));
}

#[tokio::test]
async fn files_come_with_their_message() {
    let f = fixture(|_| {});
    let ada = f.bot("Ada");
    let chat = f.main(&ada);
    let send = |text: &str| {
        let (_, comment) = f.db.send_chat_message(&chat, text).unwrap();
        f.db.insert_attachment(zerohead_store::NewCompanyAttachment {
            id: zerohead_core::AttachmentId::new(),
            task_id: chat.clone(),
            run_id: None,
            comment_id: Some(comment.id),
            agent_id: None,
            kind: zerohead_core::AttachmentKind::Link,
            title: format!("FILE {text}"),
            caption: None,
            mime_type: None,
            file_name: None,
            bytes: None,
            sha256: None,
            url: Some("https://example.com".into()),
        })
        .unwrap();
    };
    send("one");
    let (run, prompt) = f.start(&chat).await;
    assert!(section(&prompt, "Task attachments").contains("FILE one"));
    send("two");
    let mut draft = f.chat(&chat);
    assert_eq!(f.db.chat_files_for_draft(&draft).unwrap().len(), 2);
    draft.answer_only = true;
    assert!(f.db.chat_files_for_draft(&draft).unwrap().is_empty());
    assert_eq!(f.db.chat_files_for_run(&run.id).unwrap().len(), 1);
    f.end(&run.id, RunOutcome::Succeeded, "Ok").await;
    let (_, prompt) = f.start(&chat).await;
    let files = section(&prompt, "Task attachments");
    assert!(files.contains("FILE one") && files.contains("FILE two"));
}

#[tokio::test]
async fn another_model_that_tries_again_gets_the_same_message_once() {
    let f = fixture(|_| {});
    let ada = f.bot_with("Ada", |agent| {
        agent.fallback_mode = Some(FallbackMode::Custom);
        agent.fallback_chain = vec![FallbackTarget {
            adapter: AdapterKind::Codex,
            provider: None,
            model: None,
            effort: None,
        }];
    });
    let chat = f.main(&ada);
    f.turn(&chat, "Before", "Yes").await;
    f.say(&chat, "Try this");
    let (run, _) = f.start(&chat).await;
    let sender = f.stage.going.lock().unwrap()[run.id.as_str()].clone();
    let limit = RunEvent::Finished {
        outcome: RunOutcome::Failed,
        exit_code: Some(1),
        result_text: None,
        error: Some("You hit your limit".into()),
    };
    sender.send(limit).await.unwrap();
    f.ended(&run.id).await;
    let (again, prompt) = f.start(&chat).await;
    assert_ne!(again.id, run.id);
    assert_eq!(count(&prompt, "Try this"), 1, "{prompt}");
    assert!(section(&prompt, "New message").contains("Try this"));
    assert!(section(&prompt, "Earlier messages").contains("Before"));
}

#[tokio::test]
async fn answer_only_never_suggests_searching_left_out_history() {
    let f = fixture(|_| {});
    let bot = f.bot_with("Ada", |agent| agent.adapter = AdapterKind::Opencode);
    let chat = f.main(&bot);
    f.engine
        .set_chat_options(&zerohead_core::BotChatsOptionsParams {
            company_id: f.company.id.clone(),
            task_id: chat.clone(),
            adapter_override: None,
            answer_only: Some(true),
        })
        .unwrap();
    f.talk(&chat, 24, 900);
    let prompt = f.turn(&chat, "What did we say?", "OK").await;
    assert!(prompt.contains("Earlier messages are left out."));
    for tool in [
        "chat_search",
        "memory_write",
        "approval_run",
        "message_file",
    ] {
        assert!(!prompt.contains(tool), "{tool}");
    }
}

#[test]
fn drafts_count_files_thread_notes_and_the_skill_body_before_accepting_a_message() {
    use zerohead_core::{SkillScope, SlashExecutionMode, SlashInvocation, SlashKind, SlashSurface};
    let f = fixture(|_| {});
    let bot = f.bot_with("Ada", |agent| agent.adapter = AdapterKind::Pi);
    let chat = f.thread(&bot, ThreadStart::Without, None);
    f.engine
        .set_chat_options(&zerohead_core::BotChatsOptionsParams {
            company_id: f.company.id.clone(),
            task_id: chat.clone(),
            adapter_override: None,
            answer_only: Some(true),
        })
        .unwrap();
    let body = "a".repeat(17_000);
    let check = |uploads: &[zerohead_store::OwnerUpload], invocation: Option<&SlashInvocation>| {
        let draft = ChatSend {
            chat: &chat,
            generation: 1,
            key: "check",
            body: &body,
            reply_to_seq: None,
            invocation,
            upload_ids: &[],
            uploads,
        };
        f.engine.check_chat_message(&f.company.id, &f.db, &draft)
    };
    check(&[], None).unwrap();
    let file = zerohead_store::OwnerUpload {
        id: zerohead_core::AttachmentId::new(),
        kind: zerohead_core::AttachmentKind::Image,
        title: "Photo".into(),
        caption: Some("p".repeat(4_000)),
        mime_type: "image/png".into(),
        file_name: "image/photo.png".into(),
        bytes: 128,
        sha256: "".into(),
    };
    assert!(check(&[file], None).is_err());
    f.page(
        Some(&bot),
        "skills/intro.md",
        &format!("# Intro\n\n{}", "x".repeat(5_000)),
    );
    let invocation = SlashInvocation {
        kind: SlashKind::Skill,
        execution_mode: SlashExecutionMode::SkillExpansion,
        command: "/intro".into(),
        label: "Intro".into(),
        surface: Some(SlashSurface::Assistants),
        args: None,
        skill_path: Some("skills/intro.md".into()),
        skill_scope: Some(SkillScope::Agent),
        scope_agent_id: Some(bot.id.clone()),
        harness: None,
    };
    assert!(check(&[], Some(&invocation)).is_err());
    check(&[], None).unwrap();
    f.notes(&bot, &chat, &"n".repeat(4_000));
    assert!(check(&[], None).is_err());
    assert!(f.db.pending_wakeups().unwrap().is_empty());
}
