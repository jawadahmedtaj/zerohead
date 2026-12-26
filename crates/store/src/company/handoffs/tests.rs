use super::*;
use crate::company::bot_chats::tests::{answer, ask, finish, kinds, start};
use crate::company::bot_chats::{BotPatch, ChatCursor, ChatSend, ThreadStart as From};
use crate::company::tests::{company_db, new_agent};
use crate::{BotChatEntry, StoreError, TaskPatch};
use zerohead_core::{ApprovalDecision, CommentId, now_ms};

struct Company {
    dir: tempfile::TempDir,
    db: CompanyDb,
    ada: AgentId,
    main: TaskId,
}

fn company() -> Company {
    let (dir, db) = company_db();
    db.reconcile_bot_chats(true).unwrap();
    let ada = db.create_agent(new_agent("Ada", None)).unwrap().id;
    let main = db.open_main_chat(&ada).unwrap().task_id;
    Company { dir, db, ada, main }
}

fn work<'a>(title: &'a str, brief: &'a str) -> NewWork<'a> {
    NewWork {
        title,
        brief,
        ..NewWork::default()
    }
}

impl Company {
    fn say(&self, chat: &TaskId, body: &str) {
        self.db
            .send_to_chat(&ChatSend {
                chat,
                generation: self.db.bot_chat(chat).unwrap().generation,
                key: CommentId::new().as_str(),
                body,
                reply_to_seq: None,
                invocation: None,
                upload_ids: &[],
                uploads: &[],
            })
            .unwrap();
    }

    /// The owner writes in the main chat, and the reply starts these threads and ends.
    fn threads(&self, titles: &[&str]) -> Vec<StartedWork> {
        self.say(&self.main, "Look into these");
        let run = start(&self.db, &self.main);
        let made = titles
            .iter()
            .map(|title| {
                let thread = self.db.start_thread(&run, &work(title, "Find out."));
                thread.unwrap().unwrap()
            })
            .collect();
        self.end(&run, RunStatus::Succeeded, "On it");
        made
    }

    fn end(&self, run: &RunId, status: RunStatus, text: &str) {
        self.db
            .finish_and_settle(run, finish(status, text), false)
            .unwrap();
    }

    /// Runs the waiting work of a task to its end.
    fn run(&self, task: &TaskId, status: RunStatus, text: &str) -> RunId {
        let run = start(&self.db, task);
        self.end(&run, status, text);
        run
    }

    fn work(&self, thread: &StartedWork) -> WorkView {
        let chat = &thread.thread.as_ref().unwrap().id;
        self.db.work_of_thread(chat).unwrap().unwrap()
    }

    fn waiting(&self) -> Vec<Option<TaskId>> {
        let waiting = self.db.pending_wakeups().unwrap();
        waiting.into_iter().map(|wakeup| wakeup.task_id).collect()
    }

    fn entries(&self, chat: &TaskId) -> Vec<BotChatEntry> {
        let page = self.db.chat_entries(chat, ChatCursor::Newest, 1_000);
        page.unwrap().entries
    }

    fn count(&self, sql: &str) -> i64 {
        self.db.conn().query_row(sql, [], |row| row.get(0)).unwrap()
    }

    fn sql(&self, sql: &str) {
        self.db.conn().execute_batch(sql).unwrap();
    }

    /// The runs one start had, and what it may have.
    fn used(&self, run: &RunId) -> (i64, i64) {
        let root = self.db.run_cause(run).unwrap().root_id;
        let root = self.db.run_root(&root).unwrap();
        (root.used, root.allowed)
    }
}

fn thread(started: &StartedWork) -> &TaskId {
    &started.thread.as_ref().unwrap().id
}

fn conflict<T: std::fmt::Debug>(result: Result<T>) {
    assert!(matches!(result, Err(StoreError::Conflict(_))), "{result:?}");
}

fn invalid<T: std::fmt::Debug>(result: Result<T>) {
    assert!(matches!(result, Err(StoreError::Invalid(_))), "{result:?}");
}

const DONE: RunStatus = RunStatus::Succeeded;
const FAILED: RunStatus = RunStatus::Failed;

#[test]
fn a_thread_is_made_with_its_work_its_cards_and_one_wake_up() {
    let c = company();
    c.say(&c.main, "Plan the party");
    let run = start(&c.db, &c.main);
    let party = c.db.start_thread(&run, &work(" Party ", " Book a room. "));
    let party = party.unwrap().unwrap();
    let chat = c.db.bot_chat(thread(&party)).unwrap();
    assert_eq!(chat.brief.as_deref(), Some("Book a room."));
    assert_eq!(chat.started_by_run_id.as_ref(), Some(&run));
    assert_eq!(chat.title_source, TitleSource::Bot);
    assert_eq!(party.task.title, "Party");
    assert_eq!(party.task.assignee_agent_id.as_ref(), Some(&c.ada));
    assert_eq!(c.waiting(), [Some(party.task.id.clone())]);
    assert_eq!(kinds(&c.db, thread(&party)), [BotEntryKind::Work]);

    // The second one is on the same card.
    c.db.start_thread(&run, &work("Print", "Find a printer."))
        .unwrap()
        .unwrap();
    assert_eq!(
        kinds(&c.db, &c.main),
        [BotEntryKind::Owner, BotEntryKind::Work]
    );
    let entries = c.entries(&c.main);
    let main = c.db.bot_chat(&c.main).unwrap();
    let card = c.db.entry_views(&main, entries).unwrap().remove(1);
    let titles = card
        .work
        .iter()
        .map(|(_, thread)| thread.as_ref().unwrap().title.as_str());
    assert_eq!(titles.collect::<Vec<_>>(), ["Party", "Print"]);

    // The work belongs to the thread and to the message that asked for it.
    let work_run = start(&c.db, &party.task.id);
    let cause = c.db.run_cause(&work_run).unwrap();
    assert_eq!(cause.origin_chat_id.as_ref(), Some(thread(&party)));
    assert_eq!(cause.root_id, c.db.run_cause(&run).unwrap().root_id);
    assert_eq!(c.used(&run), (2, 12));
}

#[test]
fn what_may_not_start_a_thread_starts_nothing() {
    let c = company();
    c.say(&c.main, "Go");
    let run = start(&c.db, &c.main);
    let before = c.count("SELECT count(*) FROM tasks");
    invalid(c.db.start_thread(&run, &work("", "Brief")));
    invalid(c.db.start_thread(&run, &work(&"x".repeat(61), "Brief")));
    invalid(c.db.start_thread(&run, &work("Title", "  ")));
    invalid(c.db.start_thread(&run, &work("Title", &"x".repeat(8_001))));
    invalid(c.db.start_work(&run, &work("Title", "Brief")));
    assert_eq!(c.count("SELECT count(*) FROM tasks"), before);

    for title in ["A", "B", "C"] {
        c.db.start_thread(&run, &work(title, "Brief"))
            .unwrap()
            .unwrap();
        conflict(c.db.start_thread(&run, &work(title, "Brief")));
    }
    conflict(c.db.start_thread(&run, &work("D", "Brief")));
    assert_eq!(c.count("SELECT count(*) FROM handoffs"), 3);

    // Neither from a thread, nor from its work, nor after the end or a fresh start.
    c.end(&run, DONE, "Ok");
    conflict(c.db.start_thread(&run, &work("E", "Brief")));
    let party = c.db.bot_chats(&c.ada).unwrap().remove(1).task_id;
    c.say(&party, "And?");
    let talk = start(&c.db, &party);
    invalid(c.db.start_thread(&talk, &work("F", "Brief")));
    c.say(&c.main, "Again");
    let run = start(&c.db, &c.main);
    c.db.start_chat_fresh(&c.main, 1, "fresh").unwrap();
    conflict(c.db.start_thread(&run, &work("G", "Brief")));
    assert_eq!(c.count("SELECT count(*) FROM handoffs"), 3);
}

#[test]
fn a_start_without_runs_left_starts_no_thread_and_is_only_held() {
    let c = company();
    c.say(&c.main, "Go");
    let run = start(&c.db, &c.main);
    c.sql("UPDATE roots SET used = 11");
    let held = c.db.start_thread(&run, &work("Party", "Brief")).unwrap();
    assert!(held.unwrap_err().held);
    assert_eq!(c.count("SELECT count(*) FROM handoffs"), 0);
    assert_eq!(c.count("SELECT count(*) FROM bot_chats"), 1);
    assert_eq!(
        c.count("SELECT count(*) FROM inbox_items WHERE kind = 'run_limit'"),
        1
    );
}

#[test]
fn a_result_waits_until_the_owner_brings_it_over_and_makes_one_reply() {
    let c = company();
    let made = c.threads(&["Party", "Print"]);
    c.run(&made[0].task.id, DONE, "The room is booked.");
    // It does not wait for the other one, and wakes nobody.
    assert_eq!(c.waiting(), [Some(made[1].task.id.clone())]);
    let held = c.work(&made[0]);
    assert!(held.held && held.answer == Some(WorkAnswer::Ready));
    assert_eq!(
        kinds(&c.db, thread(&made[0])),
        [BotEntryKind::Work, BotEntryKind::Result]
    );
    assert!(
        c.entries(&c.main)
            .iter()
            .all(|e| e.kind != BotEntryKind::Brought)
    );

    let id = held.id.unwrap();
    let bring = |result: Option<&str>, key: &str| {
        c.db.bring_over(thread(&made[0]), "Booked.", false, None, result, key)
    };
    conflict(c.db.bring_over(thread(&made[1]), "No", false, None, Some(&id), "x"));
    let (_, seq, again) = bring(Some(&id), "press").unwrap();
    assert!(!again);
    assert!(bring(Some(&id), "press").unwrap().2, "the same press");
    conflict(bring(Some(&id), "second"));
    conflict(c.db.dismiss_result(&id));
    assert_eq!(c.work(&made[0]).answer, Some(WorkAnswer::Brought));
    assert_eq!(c.waiting().len(), 2);

    let reply = start(&c.db, &c.main);
    let inputs = c.db.run_chat_inputs(&reply).unwrap();
    assert_eq!(inputs.iter().map(|e| e.seq).collect::<Vec<_>>(), [seq]);
    assert_eq!(inputs[0].text.as_deref(), Some("Booked."));
    // The reply is charged to the owner's one message.
    assert_eq!(c.used(&reply), (3, 12));
    c.end(&reply, DONE, "Great");

    // Something else of the thread is only an entry.
    bring(None, "third").unwrap();
    assert_eq!(c.waiting(), [Some(made[1].task.id.clone())]);
}

#[test]
fn a_dismissed_result_is_over_and_nothing_runs() {
    let c = company();
    let made = c.threads(&["Party"]);
    c.run(&made[0].task.id, DONE, "Booked");
    let id = c.work(&made[0]).id.unwrap();
    c.db.dismiss_result(&id).unwrap();
    c.db.dismiss_result(&id).unwrap();
    assert_eq!(c.work(&made[0]).answer, Some(WorkAnswer::Dismissed));
    conflict(c.db.bring_over(thread(&made[0]), "x", false, None, Some(&id), "k"));
    assert!(c.waiting().is_empty());
}

#[test]
fn with_always_only_a_whole_answer_goes_over_by_itself_and_once() {
    let c = company();
    let always = BotPatch {
        threads_return: Some(ThreadsReturn::Always),
        ..BotPatch::default()
    };
    c.db.update_bot(&c.ada, &always).unwrap();
    let made = c.threads(&["Good", "Long", "Bad"]);
    c.run(&made[0].task.id, DONE, "Found it.");
    c.run(&made[1].task.id, DONE, &"x".repeat(2_001));
    c.run(&made[2].task.id, FAILED, "Half of it");
    assert_eq!(c.work(&made[0]).answer, Some(WorkAnswer::Brought));
    assert_eq!(c.work(&made[1]).answer, Some(WorkAnswer::TooLong));
    let bad = c.work(&made[2]);
    assert!(bad.held && bad.answer.is_none() && bad.can_retry);
    let brought: Vec<_> = c.entries(&c.main);
    let brought: Vec<_> = brought
        .iter()
        .filter(|e| e.kind == BotEntryKind::Brought)
        .collect();
    assert_eq!(brought.len(), 1);
    assert_eq!(brought[0].text.as_deref(), Some("Found it."));
    assert!(brought[0].run_id.is_some(), "nobody pressed");
    assert_eq!(c.waiting(), [Some(c.main.clone())]);
    // What it says in the thread afterwards stays there.
    c.db.sweep_work(now_ms()).unwrap();
    c.say(thread(&made[0]), "Sure?");
    answer(&c.db, thread(&made[0]), "Yes.");
    assert_eq!(c.waiting(), [Some(c.main.clone())]);
}

#[test]
fn several_answers_that_end_close_together_make_one_reply() {
    let c = company();
    c.sql("INSERT OR REPLACE INTO bots (agent_id, threads_return) SELECT id, 'always' FROM agents");
    let made = c.threads(&["A", "B", "C"]);
    for one in &made {
        c.run(&one.task.id, DONE, "Found it.");
    }
    let reply = start(&c.db, &c.main);
    assert_eq!(c.db.run_chat_inputs(&reply).unwrap().len(), 3);
    assert_eq!(c.used(&reply), (5, 12));
    assert!(c.waiting().is_empty());
}

#[test]
fn the_answer_of_a_low_trust_bot_never_goes_over_by_itself() {
    let c = company();
    c.sql(
        "INSERT OR REPLACE INTO bots (agent_id, threads_return) SELECT id, 'always' FROM agents;
         UPDATE agents SET trust = 'low';",
    );
    let made = c.threads(&["Party"]);
    c.run(&made[0].task.id, DONE, "Booked");
    assert_eq!(c.work(&made[0]).answer, Some(WorkAnswer::Ready));
    // In its thread it has its own words back.
    c.say(thread(&made[0]), "And?");
    let talk = start(&c.db, thread(&made[0]));
    let read = c.db.chat_for_run(&talk).unwrap();
    assert!(
        read.older
            .iter()
            .any(|line| line.text == "Booked" && line.own)
    );
}

#[test]
fn work_of_a_thread_returns_there_together_and_makes_one_reply() {
    let c = company();
    let party = c.threads(&["Party"]).remove(0);
    c.run(&party.task.id, DONE, "Booked");
    c.say(thread(&party), "Compare three caterers");
    let talk = start(&c.db, thread(&party));
    let one =
        c.db.start_work(&talk, &work("One", "Brief"))
            .unwrap()
            .unwrap();
    let two =
        c.db.start_work(&talk, &work("Two", "Brief"))
            .unwrap()
            .unwrap();
    assert!(one.thread.is_none());
    // The first is over while the reply that asked still goes: nothing comes back yet.
    c.end(&talk, DONE, "Working on it");
    c.run(&one.task.id, DONE, "Cheap");
    assert_eq!(c.waiting(), [Some(two.task.id.clone())]);
    c.run(&two.task.id, FAILED, "");
    assert_eq!(c.waiting(), [Some(thread(&party).clone())]);
    let reply = start(&c.db, thread(&party));
    let inputs = c.db.chat_for_run(&reply).unwrap().inputs;
    assert_eq!(inputs.len(), 2);
    assert_eq!(inputs[0].text, "Cheap");
    assert_eq!(inputs[0].work_number, Some(one.task.number));
    assert!(inputs[1].text.contains("failed"), "{}", inputs[1].text);
    assert!(c.waiting().is_empty());
    // Nothing of it is in the main chat.
    assert!(
        !c.entries(&c.main)
            .iter()
            .any(|e| e.kind == BotEntryKind::Result)
    );
}

#[test]
fn waiting_for_the_owner_is_not_an_end() {
    let c = company();
    let party = c.threads(&["Party"]).remove(0);
    let run = start(&c.db, &party.task.id);
    let approval = ask(&c.db, &run, &c.ada, Some(&party.task.id));
    c.end(&run, DONE, "Asked");
    assert_eq!(c.work(&party).ended, None);
    assert!(c.work(&party).asks);
    // Its main chat says so, and the bot is not woken for it.
    let notes: Vec<_> = c.entries(&c.main);
    assert!(
        notes
            .iter()
            .any(|e| e.text.as_deref() == Some("This thread needs you."))
    );
    assert!(c.waiting().is_empty());
    c.db.sweep_work(now_ms()).unwrap();
    assert_eq!(c.work(&party).ended, None);
    c.db.decide_approval(&approval.id, ApprovalDecision::Approved, None, "user", None)
        .unwrap();
    c.run(&party.task.id, DONE, "Booked");
    assert_eq!(c.work(&party).ended, Some(WorkEnd::Done));
}

#[test]
fn the_owner_can_end_reassign_and_open_the_work_again() {
    let c = company();
    let made = c.threads(&["A", "B", "C"]);
    let status = |status| TaskPatch {
        status: Some(status),
        ..TaskPatch::default()
    };
    let set = |task: &TaskId, patch| {
        c.db.update_task_with_side_effects(task, patch, &Actor::User)
            .unwrap();
    };
    set(&made[0].task.id, status(TaskStatus::Cancelled));
    assert_eq!(c.work(&made[0]).ended, Some(WorkEnd::Stopped));
    set(&made[1].task.id, status(TaskStatus::Done));
    let done = c.work(&made[1]);
    assert_eq!((done.ended, done.answer), (Some(WorkEnd::Done), None));
    let bo = c.db.create_agent(new_agent("Bo", None)).unwrap().id;
    set(
        &made[2].task.id,
        TaskPatch {
            assignee_agent_id: Some(Some(bo)),
            ..TaskPatch::default()
        },
    );
    assert_eq!(c.work(&made[2]).ended, Some(WorkEnd::Stopped));

    // A result that is still here waits for the new end. One that went over stays.
    set(&made[1].task.id, status(TaskStatus::Todo));
    c.db.request_owner_run(&c.ada, Some(&made[1].task.id))
        .unwrap();
    assert_eq!(c.work(&made[1]).ended, None);
    c.run(&made[1].task.id, DONE, "Found it.");
    let id = c.work(&made[1]).id.unwrap();
    c.db.bring_over(thread(&made[1]), "Found.", false, None, Some(&id), "k")
        .unwrap();
    answer(&c.db, &c.main, "Good");
    set(&made[1].task.id, status(TaskStatus::Todo));
    let last = c.entries(&c.main).pop().unwrap();
    assert_eq!(last.kind, BotEntryKind::Note);
    assert!(last.text.unwrap().ends_with("was opened again."));
    let again = Some(made[1].task.id.clone());
    assert!(!c.waiting().contains(&again), "a line, and nobody is woken");
    set(&made[1].task.id, status(TaskStatus::Done));
    assert!(!c.waiting().contains(&Some(c.main.clone())));
}

#[test]
fn stopped_work_ends_everything_below_it_and_is_tried_again_only_by_a_press() {
    let c = company();
    let party = c.threads(&["Party"]).remove(0);
    let run = start(&c.db, &party.task.id);
    ask(&c.db, &run, &c.ada, Some(&party.task.id));
    let id = c.work(&party).id.unwrap();
    let ended = c.db.stop_work(&id).unwrap();
    assert_eq!(ended.runs, std::slice::from_ref(&run));
    assert_eq!(ended.approvals.len(), 1);
    assert_eq!(ended.tasks[0].status, TaskStatus::Cancelled);
    assert!(c.db.stop_work(&id).unwrap().runs.is_empty(), "once");
    // The late end leaves its cost and nothing else.
    let before = c.entries(thread(&party)).len();
    c.end(&run, DONE, "Too late");
    assert_eq!(c.entries(thread(&party)).len(), before);
    assert!(c.waiting().is_empty());
    let stopped = c.work(&party);
    assert!(stopped.can_retry && !stopped.held);

    assert!(c.db.retry_work(&id, "press").unwrap());
    assert!(!c.db.retry_work(&id, "press").unwrap(), "the same press");
    conflict(c.db.retry_work(&id, "other"));
    let again = c.run(&party.task.id, DONE, "Booked");
    assert_eq!(c.used(&again), (1, 12), "a start of its own");
    let now = c.work(&party);
    assert_eq!(now.answer, Some(WorkAnswer::Ready));
    assert_ne!(now.id.as_ref(), Some(&id));
    conflict(c.db.dismiss_result(&id));
    c.db.bring_over(thread(&party), "Ok", false, None, now.id.as_deref(), "b")
        .unwrap();
    let reply = start(&c.db, &c.main);
    assert_eq!(c.used(&reply), (2, 12));
}

#[test]
fn stopping_and_archiving_a_conversation_settles_its_work() {
    let c = company();
    let made = c.threads(&["A", "B", "C"]);
    c.run(&made[0].task.id, DONE, "Found");
    let going = start(&c.db, &made[1].task.id);
    // Stop of the main chat leaves its threads alone.
    c.db.end_chat_work(&c.main).unwrap();
    assert_eq!(c.work(&made[1]).ended, None);

    // A finished result waits also when its thread is stopped. Unfinished work ends.
    c.db.end_chat_work(thread(&made[0])).unwrap();
    assert!(c.work(&made[0]).held);
    let ended = c.db.end_chat_work(thread(&made[1])).unwrap();
    assert_eq!(ended.runs, [going]);
    assert_eq!(ended.tasks.len(), 1);
    assert_eq!(c.work(&made[1]).ended, Some(WorkEnd::Stopped));

    c.db.archive_thread(thread(&made[0])).unwrap();
    assert!(!c.work(&made[0]).held);
    c.db.archive_thread(thread(&made[2])).unwrap();
    assert_eq!(c.work(&made[2]).ended, Some(WorkEnd::Stopped));
    assert!(!c.work(&made[2]).can_retry, "archived");
    assert!(c.waiting().is_empty());
    c.db.delete_thread(thread(&made[2])).unwrap();
    let main = c.db.bot_chat(&c.main).unwrap();
    let entries = c.entries(&c.main);
    let cards = c.db.entry_views(&main, entries).unwrap();
    let card = cards.iter().find(|e| e.entry.kind == BotEntryKind::Work);
    assert_eq!(card.unwrap().work.len(), 2, "the deleted one is gone");
}

#[test]
fn an_archived_agent_leaves_its_work_for_others_and_waits_for_nothing() {
    let c = company();
    let party = c.threads(&["Party"]).remove(0);
    c.db.archive_agent(&c.ada).unwrap();
    let task = c.db.get_task(&party.task.id).unwrap();
    assert_eq!(task.assignee_agent_id, None);
    assert!(!task.status.is_closed());
    assert_eq!(c.work(&party).ended, Some(WorkEnd::Stopped));
    assert!(c.waiting().is_empty());
}

#[test]
fn a_fresh_start_forgets_the_request_and_the_owner_still_has_the_result() {
    let c = company();
    c.sql("INSERT OR REPLACE INTO bots (agent_id, threads_return) SELECT id, 'always' FROM agents");
    let party = c.threads(&["Party"]).remove(0);
    c.db.start_chat_fresh(&c.main, 1, "fresh").unwrap();
    c.run(&party.task.id, DONE, "Booked");
    let held = c.work(&party);
    assert_eq!(held.answer, Some(WorkAnswer::Ready));
    c.db.bring_over(
        thread(&party),
        "Booked",
        false,
        None,
        held.id.as_deref(),
        "k",
    )
    .unwrap();
    assert!(c.waiting().is_empty());

    // Work inside a thread that started fresh says it is over, and wakes nobody.
    c.say(thread(&party), "Compare");
    let talk = start(&c.db, thread(&party));
    let one =
        c.db.start_work(&talk, &work("One", "Brief"))
            .unwrap()
            .unwrap();
    c.end(&talk, DONE, "Ok");
    c.db.start_chat_fresh(thread(&party), 1, "fresh2").unwrap();
    c.run(&one.task.id, DONE, "Cheap");
    assert!(c.waiting().is_empty());
    let last = c.entries(thread(&party)).pop().unwrap();
    assert_eq!(last.kind, BotEntryKind::Note);
}

#[test]
fn a_restart_settles_what_ended_and_replays_nothing() {
    let mut c = company();
    c.sql("INSERT OR REPLACE INTO bots (agent_id, threads_return) SELECT id, 'always' FROM agents");
    let made = c.threads(&["A", "B"]);
    // One is cut short. The other ended, and the settling was lost.
    start(&c.db, &made[0].task.id);
    let ended = start(&c.db, &made[1].task.id);
    let task = made[1].task.id.as_str();
    c.sql(&format!(
        "UPDATE runs SET status = 'succeeded', result_text = 'Found', finished_at = 1
             WHERE id = '{ended}';
         UPDATE wakeups SET status = 'done' WHERE run_id = '{ended}';
         UPDATE tasks SET status = 'done', checkout_run_id = NULL WHERE id = '{task}';"
    ));
    c.db = CompanyDb::open(c.dir.path()).unwrap();
    for _ in 0..2 {
        c.db.fail_orphaned_runs().unwrap();
        c.db.sweep_work(now_ms()).unwrap();
        assert_eq!(c.work(&made[0]).ended, Some(WorkEnd::Failed));
        assert_eq!(c.work(&made[1]).answer, Some(WorkAnswer::Brought));
        assert_eq!(c.waiting(), [Some(c.main.clone())], "one reply, once");
    }
    // The reply itself is cut short: it failed, and does not run again.
    start(&c.db, &c.main);
    c.db.fail_orphaned_runs().unwrap();
    c.db.sweep_work(now_ms()).unwrap();
    assert!(c.waiting().is_empty());
}

#[test]
fn work_that_does_not_end_is_told_once_after_a_day() {
    let c = company();
    let party = c.threads(&["Party"]).remove(0);
    let day = 24 * 60 * 60 * 1000;
    let created = c.count("SELECT created_at FROM handoffs");
    c.db.sweep_work(created + day - 1).unwrap();
    assert!(c.db.work_alerts(created + day - 1).unwrap().is_empty());
    let before = c.entries(&c.main).len();
    for later in [0, 1, day] {
        c.db.sweep_work(created + day + later).unwrap();
    }
    assert_eq!(c.entries(&c.main).len(), before + 1);
    assert_eq!(c.count("SELECT count(*) FROM runs"), 1);
    let alerts = c.db.work_alerts(created + day).unwrap();
    assert_eq!(alerts.len(), 1);
    assert_eq!((alerts[0].ended, &alerts[0].open), (None, thread(&party)));

    c.run(&party.task.id, DONE, "Booked");
    let alerts = c.db.work_alerts(now_ms()).unwrap();
    assert_eq!(alerts[0].ended, Some(WorkEnd::Done));
}

#[test]
fn the_main_chat_looks_after_the_threads_and_both_say_so() {
    let c = company();
    let party = c.threads(&["Party"]).remove(0);
    let number = party.thread.as_ref().unwrap().number;
    c.run(&party.task.id, DONE, "Booked");
    c.say(&c.main, "Tell it to bring cake, then put it away");
    let run = start(&c.db, &c.main);
    let act = |control: ThreadControl<'_>| c.db.control_thread(&run, number, &control);
    let last = |chat: &TaskId| c.entries(chat).pop().unwrap();

    act(ThreadControl::Send("Bring cake.")).unwrap().unwrap();
    let sent = last(thread(&party));
    assert_eq!(sent.kind, BotEntryKind::Message);
    assert_eq!(sent.source_chat.as_ref(), Some(&c.main));
    assert_eq!(c.waiting(), [Some(thread(&party).clone())]);
    let talk = start(&c.db, thread(&party));
    let input = c.db.chat_for_run(&talk).unwrap().inputs.remove(0);
    assert!(input.own && input.text == "Bring cake.");
    assert_eq!(c.db.run_cause(&talk).unwrap().rate_class, "automatic");

    let (_, ended) = act(ThreadControl::Stop).unwrap().unwrap();
    assert_eq!(ended.runs, std::slice::from_ref(&talk));
    c.end(&talk, RunStatus::Cancelled, "");
    act(ThreadControl::Rename("Cake")).unwrap().unwrap();
    assert_eq!(c.db.get_task(thread(&party)).unwrap().title, "Cake");
    act(ThreadControl::Archive).unwrap().unwrap();
    conflict(act(ThreadControl::Send("Hello?")));
    conflict(act(ThreadControl::Archive));
    act(ThreadControl::Restore).unwrap().unwrap();
    conflict(act(ThreadControl::Restore));
    for chat in [&c.main, thread(&party)] {
        assert_eq!(last(chat).kind, BotEntryKind::Note);
        assert_eq!(
            last(chat).text.as_deref(),
            Some("Ada restored this thread.")
        );
    }
    assert!(c.waiting().is_empty());

    // Only from the main chat, and only its own threads.
    c.say(thread(&party), "Hi");
    let inside = start(&c.db, thread(&party));
    invalid(c.db.control_thread(&inside, number, &ThreadControl::Stop));
    let main = c.db.get_task(&c.main).unwrap().number;
    let other = c.db.control_thread(&run, main, &ThreadControl::Stop);
    assert!(matches!(other, Err(StoreError::NotFound(_))));
}

#[test]
fn a_bot_cannot_archive_a_thread_that_asks_the_owner() {
    let c = company();
    let party = c.threads(&["Party"]).remove(0);
    let asked = start(&c.db, &party.task.id);
    let approval = ask(&c.db, &asked, &c.ada, Some(&party.task.id));
    c.end(&asked, DONE, "Asked");
    c.say(&c.main, "Archive it");
    let run = start(&c.db, &c.main);
    let number = party.thread.as_ref().unwrap().number;
    conflict(c.db.control_thread(&run, number, &ThreadControl::Archive));
    let status = c.db.get_approval(&approval.id).unwrap().status;
    assert_eq!(status, zerohead_core::ApprovalStatus::Pending);
}

#[test]
fn a_reply_out_of_time_goes_on_as_a_task_once() {
    let c = company();
    c.say(&c.main, "Read all of it");
    let run = start(&c.db, &c.main);
    c.sql(&format!("UPDATE runs SET time_limit_ms = {TALK_LIMIT_MS}"));
    c.end(&run, RunStatus::TimedOut, "");
    let seq = c.entries(&c.main).pop().unwrap().seq;
    let found = c.db.reply_out_of_time(&c.main, seq).unwrap();
    assert_eq!(found.as_ref(), Some(&run));
    assert_eq!(c.db.retry_seq(&c.main).unwrap(), Some(seq));
    let task =
        c.db.continue_as_work(&run, "Read all of it", "Brief")
            .unwrap();
    let task = task.unwrap().task;
    assert!(
        c.db.continue_as_work(&run, "Read", "Brief")
            .unwrap()
            .is_none()
    );
    assert_eq!(c.db.retry_seq(&c.main).unwrap(), None, "one or the other");
    assert_eq!(c.db.reply_out_of_time(&c.main, seq).unwrap(), None);

    let work = c.run(&task.id, DONE, "Read it.");
    assert_eq!(c.used(&work), (1, 12), "a start of its own");
    let reply = start(&c.db, &c.main);
    assert_eq!(
        c.db.chat_for_run(&reply).unwrap().inputs[0].text,
        "Read it."
    );
    assert_eq!(c.used(&reply), (2, 12));
}

#[test]
fn a_reply_that_failed_otherwise_does_not_go_on_as_a_task() {
    let c = company();
    c.say(&c.main, "Read");
    let run = start(&c.db, &c.main);
    c.end(&run, FAILED, "");
    conflict(c.db.continue_as_work(&run, "Read", "Brief"));
}

#[test]
fn the_twelfth_run_answers_and_starts_nothing() {
    let c = company();
    c.sql("INSERT OR REPLACE INTO bots (agent_id, threads_return) SELECT id, 'always' FROM agents");
    let party = c.threads(&["Party"]).remove(0);
    let run = start(&c.db, &party.task.id);
    c.sql("UPDATE roots SET used = 11");
    c.end(&run, DONE, "Booked");
    assert!(
        c.db.ready_wakeups().unwrap().is_empty(),
        "kept for the answer"
    );
    let ready = c.db.ready_final_answers().unwrap();
    assert_eq!(ready.len(), 1);
    let last = c.db.claim_final_answer(&ready[0]).unwrap().unwrap();
    assert!(c.db.run_cause(&last.id).unwrap().final_answer);
    assert_eq!(c.db.run_chat_inputs(&last.id).unwrap().len(), 1);
    conflict(c.db.start_thread(&last.id, &work("More", "Brief")));
    let number = party.thread.unwrap().number;
    conflict(c.db.control_thread(&last.id, number, &ThreadControl::Send("More")));
    c.end(&last.id, DONE, "Booked, and that was all");
    assert_eq!(c.used(&last.id), (12, 12));
    assert!(c.waiting().is_empty());
    assert!(c.db.ready_final_answers().unwrap().is_empty());
}

#[test]
fn a_thread_of_the_owner_has_a_card_and_returns_nothing() {
    let c = company();
    let made =
        c.db.make_thread(&NewThread {
            agent_id: &c.ada,
            title: None,
            start: From::Without,
            key: None,
        })
        .unwrap()
        .task_id;
    assert!(kinds(&c.db, &c.main).is_empty(), "not before he writes");
    c.say(&made, "Plan the party");
    c.say(&made, "And the cake");
    assert_eq!(kinds(&c.db, &c.main), [BotEntryKind::Work]);
    assert_eq!(c.db.chat_view(&c.main).unwrap().unread, 0);
    answer(&c.db, &made, "Done");
    c.db.sweep_work(now_ms()).unwrap();
    assert!(c.waiting().is_empty());
    assert_eq!(kinds(&c.db, &c.main), [BotEntryKind::Work]);
    assert!(c.db.work_of_thread(&made).unwrap().is_none());
}

fn set(c: &Company, task: &TaskId, status: TaskStatus) {
    let patch = TaskPatch {
        status: Some(status),
        ..TaskPatch::default()
    };
    c.db.update_task_with_side_effects(task, patch, &Actor::User)
        .unwrap();
}

#[test]
fn opened_and_closed_again_without_a_run_is_a_new_try_without_words() {
    let c = company();
    let party = c.threads(&["Party"]).remove(0);
    c.run(&party.task.id, DONE, "Booked");
    let first = c.work(&party).id.unwrap();
    set(&c, &party.task.id, TaskStatus::Todo);
    assert_eq!(c.work(&party).ended, None);
    set(&c, &party.task.id, TaskStatus::Done);
    let again = c.work(&party);
    assert!(again.held && again.answer.is_none());
    assert_ne!(again.id.as_ref(), Some(&first));
    conflict(c.db.dismiss_result(&first));
    let results = kinds(&c.db, thread(&party));
    let results = results.iter().filter(|kind| **kind == BotEntryKind::Result);
    assert_eq!(results.count(), 2);

    // Once more, and this time it is done again: only the new words count.
    set(&c, &party.task.id, TaskStatus::Todo);
    c.run(&party.task.id, DONE, "Another room");
    let conn = c.db.conn();
    let words: String = conn
        .query_row(
            "SELECT r.result_text FROM handoffs h JOIN runs r ON r.id = h.result_run_id
             WHERE h.state = 'held'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(words, "Another room");
}

#[test]
fn an_agent_that_opens_a_task_again_ends_nothing() {
    let c = company();
    let party = c.threads(&["Party"]).remove(0);
    c.run(&party.task.id, DONE, "Booked");
    let patch = TaskPatch {
        status: Some(TaskStatus::Todo),
        ..TaskPatch::default()
    };
    let by = Actor::Agent(c.ada.clone());
    c.db.update_task_with_side_effects(&party.task.id, patch, &by)
        .unwrap();
    assert!(c.waiting().is_empty(), "it woke nobody");
    c.db.sweep_work(now_ms()).unwrap();
    assert_eq!(c.work(&party).ended, None);
}

#[test]
fn the_words_of_an_earlier_run_are_no_result_when_the_last_one_failed() {
    let c = company();
    let party = c.threads(&["Party"]).remove(0);
    let first = start(&c.db, &party.task.id);
    set(&c, &party.task.id, TaskStatus::InReview);
    c.end(&first, DONE, "A draft");
    assert_eq!(c.work(&party).ended, None);
    c.db.request_owner_run(&c.ada, Some(&party.task.id))
        .unwrap();
    let last = start(&c.db, &party.task.id);
    set(&c, &party.task.id, TaskStatus::Done);
    c.end(&last, FAILED, "");
    let done = c.work(&party);
    assert_eq!(done.ended, Some(WorkEnd::Done));
    assert_eq!(done.answer, None);
}

#[test]
fn a_thread_that_started_fresh_gets_only_a_line_about_its_old_work() {
    let c = company();
    c.sql("INSERT OR REPLACE INTO bots (agent_id, threads_return) SELECT id, 'always' FROM agents");
    let party = c.threads(&["Party"]).remove(0);
    c.db.start_chat_fresh(thread(&party), 1, "fresh").unwrap();
    c.run(&party.task.id, DONE, "The secret is zebra");
    let entries = c.entries(thread(&party));
    assert_eq!(entries.last().unwrap().text.as_deref(), Some(FORGOTTEN));
    assert!(entries.iter().all(|e| e.kind != BotEntryKind::Result));
    let main = kinds(&c.db, &c.main);
    assert!(!main.contains(&BotEntryKind::Brought), "not by itself");
    assert!(c.waiting().is_empty());
    assert!(c.work(&party).held, "the main chat still waits for him");
}

#[test]
fn a_hand_off_that_cannot_be_settled_keeps_no_run_and_no_task_open() {
    let c = company();
    let made = c.threads(&["Party", "Print"]);
    c.sql(
        "CREATE TRIGGER broken BEFORE INSERT ON bot_chat_entries
         WHEN NEW.kind = 'result' BEGIN SELECT RAISE(ABORT, 'broken'); END",
    );
    let run = c.run(&made[0].task.id, DONE, "Booked");
    set(&c, &made[1].task.id, TaskStatus::Done);
    assert_eq!(c.db.get_run(&run).unwrap().status, DONE);
    for one in &made {
        let task = c.db.get_task(&one.task.id).unwrap();
        assert_eq!(task.status, TaskStatus::Done);
        assert_eq!(c.work(one).ended, None, "nothing half done");
    }
    assert!(c.db.sweep_work(now_ms()).is_err(), "it is said");
    c.sql("DROP TRIGGER broken");
    c.db.sweep_work(now_ms()).unwrap();
    assert_eq!(c.work(&made[0]).answer, Some(WorkAnswer::Ready));
    assert!(c.work(&made[1]).held);
}

#[test]
fn a_pass_reads_only_work_that_is_over_and_not_all_of_it_at_once() {
    let c = company();
    let made = c.threads(&["A", "B", "C"]);
    let found = |most| due(&c.db.conn(), most).unwrap().0.len();
    assert_eq!(found(-1), 0, "all of it still waits for its turn");
    let run = start(&c.db, &made[0].task.id);
    ask(&c.db, &run, &c.ada, Some(&made[0].task.id));
    c.end(&run, DONE, "Asked");
    assert_eq!(found(-1), 0, "nor what waits for the owner");
    c.sql("UPDATE tasks SET status = 'done' WHERE id IN (SELECT task_id FROM handoffs)");
    assert_eq!((found(2), found(-1)), (2, 3));
    c.db.sweep_work(now_ms()).unwrap();
    assert_eq!(found(-1), 0);
}

#[test]
fn stopped_work_also_closes_what_its_runs_asked_for_without_a_task() {
    let c = company();
    let made = c.threads(&["Party", "Print"]);
    let run = start(&c.db, &made[0].task.id);
    // As a request to hire: it names no task, and its decision wakes the bot itself.
    let open = ask(&c.db, &run, &c.ada, None);
    let given = ask(&c.db, &run, &c.ada, None);
    c.db.decide_approval(&given.id, ApprovalDecision::Approved, None, "user", None)
        .unwrap();
    assert!(c.waiting().contains(&None));
    let other = start(&c.db, &made[1].task.id);
    let kept = ask(&c.db, &other, &c.ada, None);

    let ended = c.db.stop_work(&c.work(&made[0]).id.unwrap()).unwrap();
    assert!(ended.approvals.iter().any(|a| a.id == open.id));
    let status = |id| c.db.get_approval(id).unwrap().status;
    assert_eq!(status(&open.id), zerohead_core::ApprovalStatus::Rejected);
    assert_eq!(status(&kept.id), zerohead_core::ApprovalStatus::Pending);
    assert!(!c.waiting().contains(&None), "nothing of it goes on");
}

fn out_of_time(c: &Company) -> (RunId, i64) {
    c.say(&c.main, "Read all of it");
    let run = start(&c.db, &c.main);
    c.sql(&format!("UPDATE runs SET time_limit_ms = {TALK_LIMIT_MS}"));
    c.end(&run, RunStatus::TimedOut, "");
    let seq = c.db.retry_seq(&c.main).unwrap().unwrap();
    (run, seq)
}

#[test]
fn a_reply_is_tried_again_or_goes_on_as_work_and_never_both() {
    let c = company();
    let (run, seq) = out_of_time(&c);
    assert!(c.db.retry_reply(&c.main, seq, "press").unwrap());
    conflict(c.db.continue_as_work(&run, "Go on", "Brief"));
    assert_eq!(c.db.reply_out_of_time(&c.main, seq).unwrap(), None);
    assert_eq!(c.waiting(), [Some(c.main.clone())]);

    let c = company();
    let (run, seq) = out_of_time(&c);
    let task = c.db.continue_as_work(&run, "Go on", "Brief").unwrap();
    conflict(c.db.retry_reply(&c.main, seq, "press"));
    assert_eq!(c.waiting(), [Some(task.unwrap().task.id)]);
}

#[test]
fn a_reply_that_started_something_is_not_given_to_another_tool() {
    let c = company();
    c.say(&c.main, "Plan the party");
    let run = start(&c.db, &c.main);
    // The call is stored, and the tool fails before it says that it made one.
    let party = c.db.start_thread(&run, &work("Party", "Book a room."));
    let party = party.unwrap().unwrap();
    assert!(c.db.has_handed_off(&run).unwrap());
    c.db.finish_run_with_requeue(&run, finish(FAILED, ""), true)
        .unwrap();
    assert_eq!(c.waiting(), [Some(party.task.id.clone())]);

    // The owner can ask for it again. What is on its way is not started a second time.
    let seq = c.db.retry_seq(&c.main).unwrap().unwrap();
    c.db.retry_reply(&c.main, seq, "press").unwrap();
    let again = start(&c.db, &c.main);
    conflict(c.db.start_thread(&again, &work("Party", "Book a room.")));
    c.db.start_thread(&again, &work("Cake", "Order one."))
        .unwrap()
        .unwrap();
    c.end(&again, DONE, "Both are on their way");

    // A message to a thread counts too, and a reply that did nothing is tried elsewhere.
    c.say(&c.main, "Tell it to hurry");
    let run = start(&c.db, &c.main);
    assert!(!c.db.has_handed_off(&run).unwrap());
    let number = party.thread.as_ref().unwrap().number;
    c.db.control_thread(&run, number, &ThreadControl::Send("Hurry."))
        .unwrap()
        .unwrap();
    assert!(c.db.has_handed_off(&run).unwrap());
    c.end(&run, DONE, "Told");
    c.say(&c.main, "Thanks");
    let run = start(&c.db, &c.main);
    c.db.finish_run_with_requeue(&run, finish(FAILED, ""), true)
        .unwrap();
    assert!(c.waiting().contains(&Some(c.main.clone())));
}

#[test]
fn work_given_to_another_agent_is_opened_again_as_any_task() {
    let c = company();
    let party = c.threads(&["Party"]).remove(0);
    let bo = c.db.create_agent(new_agent("Bo", None)).unwrap().id;
    let patch = TaskPatch {
        assignee_agent_id: Some(Some(bo)),
        ..TaskPatch::default()
    };
    c.db.update_task_with_side_effects(&party.task.id, patch, &Actor::User)
        .unwrap();
    c.db.dismiss_result(&c.work(&party).id.unwrap()).unwrap();
    // What was meant for Ada starts nothing any more, and the scheduler drops it.
    let old = c.db.ready_wakeups().unwrap().remove(0);
    assert_eq!(old.agent_id, c.ada);
    assert!(c.db.claim_wakeup(&old).unwrap().is_none());
    c.db.drop_wakeup(&old.id).unwrap();
    c.run(&party.task.id, DONE, "Booked");
    assert!(c.waiting().is_empty());
    set(&c, &party.task.id, TaskStatus::Todo);
    assert_eq!(c.waiting(), [Some(party.task.id.clone())]);
}
