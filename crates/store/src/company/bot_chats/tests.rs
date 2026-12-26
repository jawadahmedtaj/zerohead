use std::collections::BTreeMap;

use rusqlite::params;
use zerohead_core::{
    Actor, AdapterKind, AgentTrust, ApprovalDecision, ApprovalStatus, HireRequest, RunStatus,
    TaskStatus, WakeReason,
};

use super::*;
use crate::company::roots::Start;
use crate::company::tasks::tests::new_task;
use crate::company::tests::{company_db, new_agent};
use crate::company::wakeups::{self, Eligibility, Input};
use crate::company::{ApprovalRequest, ExternalRequest, MIGRATIONS, NewCost, RunFinish, TaskPatch};

pub(super) fn assistant(db: &CompanyDb, name: &str) -> AgentId {
    let mut new = new_agent(name, None);
    new.independent = true;
    db.create_agent(new).unwrap().id
}

pub(in crate::company) fn finish(status: RunStatus, text: &str) -> RunFinish {
    RunFinish {
        status,
        exit_code: None,
        error: None,
        result_text: Some(text.into()),
    }
}

/// Starts the run of the oldest waiting input of `task`.
pub(in crate::company) fn start(db: &CompanyDb, task: &TaskId) -> RunId {
    let wakeup = db
        .ready_wakeups()
        .unwrap()
        .into_iter()
        .find(|w| w.task_id.as_ref() == Some(task))
        .expect("something waits for this task");
    db.claim_wakeup(&wakeup).unwrap().expect("admitted").id
}

pub(in crate::company) fn answer(db: &CompanyDb, task: &TaskId, text: &str) -> RunId {
    let run = start(db, task);
    db.finish_run(&run, finish(RunStatus::Succeeded, text))
        .unwrap();
    run
}

pub(in crate::company) fn kinds(db: &CompanyDb, chat: &TaskId) -> Vec<BotEntryKind> {
    let page = db.chat_entries(chat, ChatCursor::Newest, 1_000).unwrap();
    let seqs: Vec<i64> = page.entries.iter().map(|e| e.seq).collect();
    assert_eq!(
        seqs,
        (1..=page.chat.last_seq).collect::<Vec<_>>(),
        "no gaps"
    );
    page.entries.iter().map(|e| e.kind).collect()
}

pub(in crate::company) fn ask(
    db: &CompanyDb,
    run: &RunId,
    agent: &AgentId,
    task: Option<&TaskId>,
) -> Approval {
    db.request_approval(&request(run, agent, task)).unwrap()
}

fn request(run: &RunId, agent: &AgentId, task: Option<&TaskId>) -> ApprovalRequest {
    ApprovalRequest {
        kind: "plan".into(),
        title: "Ship?".into(),
        details: String::new(),
        agent_id: agent.clone(),
        run_id: run.clone(),
        task_id: task.cloned(),
        actor: Actor::Agent(agent.clone()).to_string(),
    }
}

/// Every row of the chat tables, to compare whole states.
fn dump(db: &CompanyDb) -> BTreeMap<&'static str, Vec<String>> {
    let conn = db.conn();
    [
        ("bot_chats", "task_id"),
        ("bot_chat_entries", "chat_task_id, seq"),
    ]
    .into_iter()
    .map(|(table, order)| {
        let columns: Vec<String> = conn
            .prepare(&format!("SELECT name FROM pragma_table_info('{table}')"))
            .unwrap()
            .query_map([], |row| Ok(format!("quote({})", row.get::<_, String>(0)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        let rows = conn
            .prepare(&format!(
                "SELECT {} FROM {table} ORDER BY {order}",
                columns.join(" || '|' || ")
            ))
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        (table, rows)
    })
    .collect()
}

const OLD: &str = include_str!("../../../tests/bot_timeline_0042.sql");

fn old_company(sql: &str) -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("company.sqlite");
    // The rest of this history is what 0043 to 0045 make of a company of 0042.
    let conn = crate::db::open(&path, &MIGRATIONS[..42]).unwrap();
    conn.execute_batch(sql).unwrap();
    drop(conn);
    drop(crate::db::open(&path, &MIGRATIONS[..45]).unwrap());
    (dir, path)
}

#[test]
fn an_update_makes_one_main_chat_and_keeps_every_other_one_as_a_thread() {
    let (dir, _) = old_company(OLD);
    let db = CompanyDb::open(dir.path()).unwrap();
    assert!(!db.bot_chats_on().unwrap());
    let chats = |agent: &str| -> Vec<(String, bool, Option<String>, bool)> {
        db.bot_chats(&AgentId::from(agent))
            .unwrap()
            .into_iter()
            .map(|c| {
                (
                    c.task_id.to_string(),
                    c.is_main,
                    c.main_task_id.map(|id| id.to_string()),
                    c.archived_at.is_some(),
                )
            })
            .collect()
    };
    // Equal times: the higher ID, on every computer.
    assert_eq!(
        chats("a"),
        [
            ("a2".into(), true, None, false),
            ("a3".into(), false, Some("a2".into()), true),
            ("a1".into(), false, Some("a2".into()), false),
        ]
    );
    assert_eq!(
        chats("b"),
        [("b1".into(), false, None, true)],
        "no main chat yet"
    );
    assert_eq!(chats("s"), [("s1".into(), true, None, false)]);
    assert!(chats("m").is_empty());

    let page = db
        .chat_entries(&"a1".into(), ChatCursor::Newest, 50)
        .unwrap();
    let seen: Vec<(&str, BotEntryKind)> = page
        .entries
        .iter()
        .map(|e| (e.points_to.as_ref().unwrap().parts().1, e.kind))
        .collect();
    assert_eq!(
        seen,
        [
            ("c1", BotEntryKind::Owner),
            ("c2", BotEntryKind::Reply),
            ("c3", BotEntryKind::Owner),
            ("p1", BotEntryKind::Request),
            ("u1", BotEntryKind::Card),
            ("r1", BotEntryKind::Failure),
            ("c4", BotEntryKind::Notice),
            ("c5", BotEntryKind::Message),
            ("r2", BotEntryKind::Reply),
        ]
    );
    let chat = &page.chat;
    assert_eq!(
        (chat.last_seq, chat.last_read_seq, chat.delivered_seq),
        (9, 9, 9)
    );
    assert!(chat.context_text.is_none() && chat.summary.is_none());
    assert!(
        page.entries
            .iter()
            .all(|e| e.text.is_none() && !e.low_trust)
    );

    // Low trust stays with the words when the agent is trusted later.
    db.conn()
        .execute("UPDATE agents SET trust='trusted' WHERE id='low'", [])
        .unwrap();
    let low = db
        .chat_entries(&"l1".into(), ChatCursor::Newest, 50)
        .unwrap();
    assert_eq!(low.entries.len(), 2);
    assert!(low.entries.iter().all(|e| e.low_trust));

    // Nothing was woken, and the message that waited still does and still starts.
    assert_eq!(db.pending_wakeups().unwrap().len(), 1);
    assert_eq!(db.fail_orphaned_runs().unwrap().len(), 1);
    let run = start(&db, &"a2".into());
    assert_eq!(
        db.run_cause(&run).unwrap().origin_chat_id,
        Some(TaskId::from("a2"))
    );
    // The introduction stays where it is, and its right to write the first instructions too.
    let wrote = db
        .set_agent_instructions_from_tool(&"a".into(), Some(&"a1".into()), &run, "Be kind", None)
        .unwrap();
    assert!(wrote.is_some());
    // An old request on a thread is answered there.
    db.finish_run(&run, finish(RunStatus::Succeeded, "ok"))
        .unwrap();
    db.decide_approval(&"p1".into(), ApprovalDecision::Approved, None, "user", None)
        .unwrap();
    let run = answer(&db, &"a1".into(), "Shipped");
    assert_eq!(db.claimed_approval_notes(&run).unwrap().len(), 1);
}

#[test]
fn an_update_that_is_cut_short_leaves_nothing_and_a_second_one_changes_nothing() {
    let (dir, path) = old_company(OLD);
    // A failure at the very end of the migration takes all of it back.
    let broken = format!("{MIGRATION}\nINSERT INTO bot_chats(task_id) VALUES ('nobody');");
    let mut steps = MIGRATIONS[..45].to_vec();
    steps.push(&broken);
    assert!(crate::db::open(&path, &steps).is_err());
    let conn = crate::db::open(&path, &MIGRATIONS[..45]).unwrap();
    let tables: i64 = conn
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE name LIKE 'bot_chat%'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(tables, 0);
    drop(conn);

    let db = CompanyDb::open(dir.path()).unwrap();
    let first = dump(&db);
    assert_eq!(first["bot_chats"].len(), 6);
    drop(db);
    let db = CompanyDb::open(dir.path()).unwrap();
    assert_eq!(dump(&db), first);
    assert_eq!(
        db.reconcile_bot_chats(false).unwrap(),
        Reconciled::default()
    );
    assert_eq!(dump(&db), first);

    // The reconciliation alone makes the same rows as the migration did.
    db.conn()
        .execute_batch(
            "UPDATE bot_chats SET main_task_id=NULL; DELETE FROM bot_chats;
             UPDATE tasks SET origin_chat_id=NULL, origin_chat_generation=NULL;",
        )
        .unwrap();
    assert_eq!(db.reconcile_bot_chats(false).unwrap().chats, 6);
    assert_eq!(dump(&db), first);
    let violations: i64 = db
        .conn()
        .query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(violations, 0);
}

#[test]
fn todays_assistants_write_the_timeline_too() {
    let (_dir, db) = company_db();
    let bo = assistant(&db, "Bo");
    let (chat, _) = db.create_chat_thread(&bo, "Hello", None).unwrap();
    let run = start(&db, &chat.id);
    let inputs = db.run_chat_inputs(&run).unwrap();
    assert_eq!(inputs.len(), 1);
    assert_eq!(inputs[0].kind, BotEntryKind::Owner);
    ask(&db, &run, &bo, Some(&chat.id));
    db.finish_run(&run, finish(RunStatus::Failed, "")).unwrap();
    db.send_chat_message(&chat.id, "Again").unwrap();
    db.send_chat_message(&chat.id, "And this").unwrap();
    let run = answer(&db, &chat.id, "Done");
    let inputs: Vec<i64> = db
        .run_chat_inputs(&run)
        .unwrap()
        .iter()
        .map(|e| e.seq)
        .collect();
    assert_eq!(inputs, [4, 5], "the exact messages, in order");
    use BotEntryKind::{Failure, Owner, Reply, Request};
    assert_eq!(
        kinds(&db, &chat.id),
        [Owner, Request, Failure, Owner, Owner, Reply]
    );

    let second = db
        .create_chat_thread(&bo, "Trip", Some("Lisbon"))
        .unwrap()
        .0;
    let view = db.bot_chat(&second.id).unwrap();
    assert!(!view.is_main);
    assert_eq!(view.main_task_id, Some(chat.id.clone()));
    assert_eq!(view.title_source, TitleSource::Owner);
    db.update_chat_thread(&second.id, None, Some(true)).unwrap();
    assert!(db.bot_chat(&second.id).unwrap().archived_at.is_some());
    db.update_chat_thread(&second.id, None, Some(false))
        .unwrap();
    assert!(db.bot_chat(&second.id).unwrap().archived_at.is_none());

    // Before chats are switched on the newest open one is chosen again. Afterwards never.
    db.reconcile_bot_chats(false).unwrap();
    assert_eq!(db.main_chat(&bo).unwrap().unwrap().task_id, second.id);
    db.reconcile_bot_chats(true).unwrap();
    db.conn()
        .execute(
            "UPDATE tasks SET last_message_at=last_message_at+10000 WHERE id=?",
            [chat.id.as_str()],
        )
        .unwrap();
    db.reconcile_bot_chats(true).unwrap();
    let main = db.main_chat(&bo).unwrap().unwrap();
    assert_eq!(main.task_id, second.id);
    let old = db.bot_chat(&chat.id).unwrap();
    assert_eq!(
        (old.last_read_seq, old.delivered_seq),
        (old.last_seq, old.last_seq)
    );

    // An entry that cannot be written takes the message with it.
    db.conn()
        .execute_batch(
            "CREATE TRIGGER no_entry BEFORE INSERT ON bot_chat_entries
             BEGIN SELECT RAISE(ABORT, 'full'); END;",
        )
        .unwrap();
    assert!(db.send_chat_message(&chat.id, "Lost?").is_err());
    assert_eq!(db.list_comments(&chat.id).unwrap().len(), 3);
    assert_eq!(db.bot_chat(&chat.id).unwrap().last_seq, old.last_seq);
    assert!(db.pending_wakeups().unwrap().is_empty());
}

#[test]
fn two_openers_get_the_same_main_chat() {
    let (dir, db) = company_db();
    let ada = db.create_agent(new_agent("Ada", None)).unwrap().id;
    let other = CompanyDb::open(dir.path()).unwrap();
    let barrier = std::sync::Barrier::new(2);
    let open = |db: &CompanyDb| {
        barrier.wait();
        db.open_main_chat(&ada).unwrap().task_id
    };
    let (one, two) = std::thread::scope(|s| {
        let second = s.spawn(|| open(&other));
        (open(&db), second.join().unwrap())
    });
    assert_eq!(one, two);
    assert_eq!(db.bot_chats(&ada).unwrap().len(), 1);
    assert!(db.pending_wakeups().unwrap().is_empty());

    let mut script = new_agent("Script", None);
    script.adapter = zerohead_core::AdapterKind::Process;
    let script = db.create_agent(script).unwrap().id;
    assert!(matches!(
        db.open_main_chat(&script),
        Err(StoreError::Invalid(_))
    ));
}

#[test]
fn a_send_happens_once_for_each_key_and_not_into_a_chat_that_started_fresh() {
    let (_dir, db) = company_db();
    let bo = assistant(&db, "Bo");
    let chat = db.open_main_chat(&bo).unwrap().task_id;
    let send = |body: &str, key: &str, generation: i64, reply: Option<i64>| {
        db.send_to_chat(&ChatSend {
            chat: &chat,
            generation,
            key,
            body,
            reply_to_seq: reply,
            invocation: None,
            upload_ids: &[],
            uploads: &[],
        })
    };
    let first = send("Hello", "k", 1, None).unwrap();
    assert!(!first.duplicate);
    let seq = first.seq;
    let repeated = send("Hello", "k", 1, None).unwrap();
    assert!(repeated.duplicate);
    assert_eq!(repeated.seq, seq);
    assert!(matches!(
        send("Other", "k", 1, None),
        Err(StoreError::Conflict(_))
    ));
    assert!(matches!(
        send("Hello", " ", 1, None),
        Err(StoreError::Invalid(_))
    ));
    let quoting = send("About that", "k2", 1, Some(seq)).unwrap().seq;
    let page = db.chat_entries(&chat, ChatCursor::Newest, 1).unwrap();
    assert_eq!(page.entries[0].seq, quoting);
    assert_eq!(page.entries[0].reply_to_seq, Some(seq));
    assert_eq!(db.list_comments(&chat).unwrap().len(), 2);
    assert_eq!(db.pending_wakeups().unwrap().len(), 1);

    let run = start(&db, &chat);
    let asked = ask(&db, &run, &bo, Some(&chat));
    send("Still waiting", "k3", 1, None).unwrap();
    let (fresh, line, ended) = db.start_chat_fresh(&chat, 1, "f").unwrap();
    assert_eq!((fresh.generation, fresh.context_from_seq), (2, line));
    assert_eq!(ended.runs, std::slice::from_ref(&run));
    assert_eq!(ended.approvals[0].id, asked.id);
    assert_eq!(ended.approvals[0].status, ApprovalStatus::Rejected);
    assert!(
        db.pending_wakeups().unwrap().is_empty(),
        "nothing waits, nobody is woken"
    );
    // The same press again is the same line.
    let (_, repeated, _) = db.start_chat_fresh(&chat, 1, "f").unwrap();
    assert_eq!(repeated, line);
    assert!(matches!(
        db.start_chat_fresh(&chat, 1, "g"),
        Err(StoreError::Conflict(_))
    ));
    // But what was sent before it is still recognised.
    assert!(send("Hello", "k", 1, None).unwrap().duplicate);
    assert!(matches!(
        send("Late", "k4", 1, None),
        Err(StoreError::Conflict(_))
    ));
    assert!(matches!(
        send("Late", "k4", 2, Some(seq)),
        Err(StoreError::Invalid(_))
    ));

    // A request the old reply still made is decided without waking the bot that forgot it.
    let late = ask(&db, &run, &bo, Some(&chat));
    db.decide_approval(&late.id, ApprovalDecision::Approved, None, "user", None)
        .unwrap();
    assert!(db.pending_wakeups().unwrap().is_empty());
    // Its end is shown, belongs to the old part, and is not tried again.
    db.finish_run_with_requeue(&run, finish(RunStatus::Failed, ""), true)
        .unwrap();
    assert!(db.pending_wakeups().unwrap().is_empty());
    let page = db.chat_entries(&chat, ChatCursor::Newest, 1).unwrap();
    assert_eq!(
        (page.entries[0].kind, page.entries[0].generation),
        (BotEntryKind::Failure, 1)
    );
    send("New start", "k5", 2, None).unwrap();
    let run = answer(&db, &chat, "Hi");
    assert_eq!(db.run_cause(&run).unwrap().origin_chat_generation, Some(2));
}

/// A run in a thread, the thread, and work it made for the same bot.
fn thread_with_work(db: &CompanyDb, bo: &AgentId) -> (TaskId, TaskId, RunId, Task) {
    let main = db.open_main_chat(bo).unwrap().task_id;
    let thread = db
        .make_thread(&NewThread {
            agent_id: bo,
            title: Some("Printer"),
            start: ThreadStart::Without,
            key: None,
        })
        .unwrap()
        .task_id;
    db.send_chat_message(&thread, "Find one").unwrap();
    let run = start(db, &thread);
    let mut work = new_task("Look around", Some(bo));
    work.created_by = Actor::Agent(bo.clone());
    let work = db.create_task_with_tool_activity(work, &run).unwrap();
    (main, thread, run, work)
}

fn origin(db: &CompanyDb, table: &str, id: &str) -> (Option<String>, Option<i64>) {
    db.conn()
        .query_row(
            &format!("SELECT origin_chat_id, origin_chat_generation FROM {table} WHERE id=?"),
            [id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap()
}

#[test]
fn work_keeps_its_conversation_through_every_change_and_level() {
    let (_dir, db) = company_db();
    let bo = assistant(&db, "Bo");
    let max = db.create_agent(new_agent("Max", None)).unwrap().id;
    let boss = db.create_task(new_task("Big thing", Some(&max))).unwrap();
    let (main, thread, run, work) = thread_with_work(&db, &bo);
    let from_thread = run.clone();
    let here = (Some(thread.to_string()), Some(1));
    assert_eq!(origin(&db, "tasks", work.id.as_str()), here);
    assert_eq!(origin(&db, "runs", run.as_str()), here);

    // A request without a task knows its conversation, and shows in it.
    let asked = db
        .request_hire(
            &request(&run, &max, None),
            &serde_json::from_value::<HireRequest>(serde_json::json!({
                "name": "Eve", "title": "", "adapter": "claude_code", "reason": "", "instructions": "",
            }))
            .unwrap(),
        )
        .unwrap();
    assert_eq!(origin(&db, "approvals", asked.id.as_str()), here);
    assert_eq!(
        kinds(&db, &thread),
        [BotEntryKind::Owner, BotEntryKind::Request]
    );
    db.finish_run(&run, finish(RunStatus::Succeeded, "On it"))
        .unwrap();

    db.update_task_with_side_effects(
        &work.id,
        TaskPatch {
            assignee_agent_id: Some(Some(max.clone())),
            parent_task_id: Some(Some(boss.id.clone())),
            ..Default::default()
        },
        &Actor::User,
    )
    .unwrap();
    assert_eq!(origin(&db, "tasks", work.id.as_str()), here);
    let run = start(&db, &work.id);
    assert_eq!(origin(&db, "runs", run.as_str()), here);
    let child = db
        .create_task_with_tool_activity(new_task("Part", Some(&max)), &run)
        .unwrap();
    assert_eq!(origin(&db, "tasks", child.id.as_str()), here);
    let asked = ask(&db, &run, &max, Some(&work.id));
    assert_eq!(origin(&db, "approvals", asked.id.as_str()), here);
    db.decide_approval(&asked.id, ApprovalDecision::Approved, None, "user", None)
        .unwrap();
    db.finish_run(&run, finish(RunStatus::Succeeded, "ok"))
        .unwrap();
    assert_eq!(origin(&db, "tasks", boss.id.as_str()), (None, None));

    // Who may see the words: the conversation itself, and the other bot that got the work.
    let see = |run: &RunId, task: &TaskId| db.sight_of_task(run, task).unwrap();
    assert_eq!(see(&run, &child.id), Sight::All);
    assert_eq!(see(&run, &thread), Sight::State, "another bot's chat");
    assert_eq!(
        see(&run, &boss.id),
        Sight::All,
        "ordinary work is as before"
    );
    db.send_chat_message(&main, "What now?").unwrap();
    let from_main = start(&db, &main);
    assert_eq!(see(&from_main, &main), Sight::All);
    assert_eq!(see(&from_thread, &thread), Sight::All);
    for task in [&thread, &work.id, &child.id] {
        assert_eq!(see(&from_main, task), Sight::State);
    }
    db.finish_run(&from_main, finish(RunStatus::Succeeded, "ok"))
        .unwrap();
    db.update_task(
        &child.id,
        TaskPatch {
            assignee_agent_id: Some(Some(bo.clone())),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        see(&from_main, &child.id),
        Sight::State,
        "the same bot, elsewhere"
    );
    db.request_owner_run(&max, Some(&boss.id)).unwrap();
    let elsewhere = start(&db, &boss.id);
    assert_eq!(
        see(&elsewhere, &work.id),
        Sight::All,
        "it was handed the work"
    );
    assert_eq!(see(&elsewhere, &child.id), Sight::State);
    assert_eq!(see(&elsewhere, &thread), Sight::State);
    assert!(db.sight_of_task(&RunId::new(), &thread).is_err());
    assert!(db.sight_of_task(&run, &TaskId::new()).is_err());
}

#[test]
fn a_task_made_from_a_chat_by_the_owner_belongs_to_it_and_still_starts() {
    let (_dir, db) = company_db();
    let bo = assistant(&db, "Bo");
    let max = db.create_agent(new_agent("Max", None)).unwrap().id;
    let (chat, _) = db.create_chat_thread(&bo, "Plan", None).unwrap();
    let task = db
        .promote_chat_to_task(&chat.id, new_task("Do it", Some(&max)))
        .unwrap();
    let run = start(&db, &task.id);
    assert_eq!(
        origin(&db, "runs", run.as_str()),
        (Some(chat.id.to_string()), Some(1))
    );

    // A manager's press on work of another chat carries that chat.
    let (other, _) = db.create_chat_thread(&bo, "Second", None).unwrap();
    let elsewhere = db
        .promote_chat_to_task(&other.id, new_task("Else", Some(&bo)))
        .unwrap();
    wakeups::insert(
        &db.conn(),
        &bo,
        Some(&elsewhere.id),
        WakeReason::Manual,
        now_ms(),
        Eligibility::Live,
        Input::new(Start::Run(&run), "manual", "press"),
    )
    .unwrap();
    let pressed: String = db
        .conn()
        .query_row(
            "SELECT origin_chat_id FROM wake_causes WHERE source_kind='manual'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(pressed, other.id.to_string());
}

#[test]
fn ending_a_threads_work_closes_everything_and_wakes_nobody() {
    let (_dir, db) = company_db();
    let bo = assistant(&db, "Bo");
    let max = db.create_agent(new_agent("Max", None)).unwrap().id;
    let (main, thread, run, _) = thread_with_work(&db, &bo);
    let mut handed = new_task("For Max", Some(&max));
    handed.created_by = Actor::Agent(bo.clone());
    let handed = db.create_task_with_tool_activity(handed, &run).unwrap();
    let working = start(&db, &handed.id);
    let mut later = new_task("Later", Some(&max));
    later.created_by = Actor::Agent(bo.clone());
    let blocker = db.create_task(new_task("Blocker", None)).unwrap();
    later.blocked_by = vec![blocker.id.clone()];
    let later = db.create_task_with_tool_activity(later, &run).unwrap();
    let external = ExternalRequest {
        source_note_path: None,
        agent_id: bo.to_string(),
        connector_id: "mail".into(),
        connector_name: "Mail".into(),
        tool: "send".into(),
        exposed_name: "x_mail_send".into(),
        arguments: serde_json::json!({}),
        arguments_digest: "d".into(),
        arguments_summary: String::new(),
    };
    let (permit, _) = db
        .request_external_approval(&request(&run, &bo, Some(&thread)), &external)
        .unwrap();
    db.decide_approval(&permit.id, ApprovalDecision::Approved, None, "user", None)
        .unwrap();
    let asked = ask(&db, &working, &max, Some(&handed.id));
    // The main chat waits for something of its own.
    db.send_chat_message(&main, "Meanwhile").unwrap();
    let held: String = db
        .conn()
        .query_row(
            "SELECT root_id FROM wake_causes WHERE state='pending' AND origin_chat_id=? LIMIT 1",
            [thread.as_str()],
            |row| row.get(0),
        )
        .unwrap();
    db.conn()
        .execute("UPDATE roots SET used=12 WHERE id=?", [&held])
        .unwrap();
    assert!(db.bound_run_root(&held).unwrap().held);

    let ended = db.end_chat_work(&thread).unwrap();
    let mut going = vec![run.clone(), working.clone()];
    going.sort();
    assert_eq!(ended.runs, going);
    let closed: Vec<_> = ended.approvals.iter().map(|a| (&a.id, a.status)).collect();
    assert!(closed.contains(&(&permit.id, ApprovalStatus::Rejected)));
    assert!(closed.contains(&(&asked.id, ApprovalStatus::Rejected)));
    assert!(!db.claim_external_approval(&permit.id, &bo, &run).unwrap());
    assert!(
        db.usable_external_approval(&bo, &run, "mail", "send", "d", None)
            .unwrap()
            .is_none()
    );
    let waiting = db.pending_wakeups().unwrap();
    assert_eq!(waiting.len(), 1);
    assert_eq!(
        waiting[0].task_id.as_ref(),
        Some(&main),
        "only the main chat's"
    );
    assert!(!db.run_root(&held).unwrap().held);
    assert_eq!(db.get_task(&handed.id).unwrap().status, TaskStatus::Todo);

    // What the runs do before they are stopped starts nothing. Their end is only their cost.
    let before = kinds(&db, &thread);
    let mut more = new_task("One more", Some(&max));
    more.created_by = Actor::Agent(bo.clone());
    assert!(matches!(
        db.create_task_with_tool_activity(more, &run),
        Err(StoreError::Conflict(_))
    ));
    // A request nobody could answer any more is not made.
    assert!(matches!(
        db.request_approval(&request(&run, &bo, Some(&thread))),
        Err(StoreError::Conflict(_))
    ));
    let question = crate::AgentNoticeParams {
        agent_id: bo.clone(),
        task_id: Some(thread.clone()),
        run_id: Some(run.clone()),
        kind: zerohead_core::AgentFlagKind::Question,
        wait: false,
        title: "Which one?".into(),
        body: String::new(),
        options: vec![],
    };
    assert!(matches!(
        db.flag_for_owner(question, now_ms()),
        Err(StoreError::Conflict(_))
    ));
    assert!(matches!(
        db.add_comment_with_tool_activity(&thread, &Actor::Agent(bo.clone()), "Late", &run),
        Err(StoreError::Conflict(_))
    ));
    db.finish_and_settle(&run, finish(RunStatus::Failed, "half"), true)
        .unwrap();
    assert!(db.outlived_its_chat(&run).unwrap());
    let (_, note) = db
        .finish_and_settle(&working, finish(RunStatus::Succeeded, "late"), false)
        .unwrap();
    assert!(note.is_none());
    assert_eq!(db.get_task(&handed.id).unwrap().status, TaskStatus::Todo);
    assert_eq!(kinds(&db, &thread), before);
    // Another task closing does not start stopped work again.
    db.update_task_with_side_effects(
        &blocker.id,
        TaskPatch {
            status: Some(TaskStatus::Done),
            ..Default::default()
        },
        &Actor::User,
    )
    .unwrap();
    assert_eq!(db.pending_wakeups().unwrap(), waiting);
    let failed: i64 = db
        .conn()
        .query_row(
            "SELECT count(*) FROM inbox_items WHERE kind='failed_run'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(failed, 0);

    // The owner can go on in both places.
    db.add_comment_with_side_effects(&later.id, &Actor::User, "Do it after all")
        .unwrap();
    answer(&db, &later.id, "Did it");
    db.send_chat_message(&thread, "Try again").unwrap();
    answer(&db, &thread, "Sure");
    assert_eq!(*kinds(&db, &thread).last().unwrap(), BotEntryKind::Reply);
    db.reconcile_bot_chats(true).unwrap();
    assert_eq!(
        kinds(&db, &thread).len(),
        before.len() + 2,
        "a late end is not added afterwards either"
    );
}

#[test]
fn a_thread_starts_at_a_fixed_place_or_from_the_bots_own_brief() {
    let (_dir, db) = company_db();
    let bo = assistant(&db, "Bo");
    let main = db.open_main_chat(&bo).unwrap().task_id;
    db.send_chat_message(&main, "One").unwrap();
    let run = start(&db, &main);
    let make = |start: ThreadStart<'_>, title: Option<&str>, key: Option<&str>| {
        db.make_thread(&NewThread {
            agent_id: &bo,
            title,
            start,
            key,
        })
    };
    let thread = make(ThreadStart::Summary { through_seq: None }, None, Some("t")).unwrap();
    db.send_chat_message(&main, "Too late").unwrap();
    let again = make(ThreadStart::Summary { through_seq: None }, None, Some("t")).unwrap();
    assert_eq!(again, thread, "the same press, the same place");
    assert_eq!(thread.title_source, TitleSource::Auto);
    assert_eq!(thread.context_source, ContextSource::Summary);
    assert_eq!(
        thread.source,
        Some(BotChatPlace {
            chat: main.clone(),
            generation: 1,
            through_seq: 1
        })
    );
    assert!(make(ThreadStart::Without, None, Some("t")).is_err());
    let far = ThreadStart::Summary {
        through_seq: Some(9),
    };
    assert!(matches!(make(far, None, None), Err(StoreError::Invalid(_))));

    let brief = || ThreadStart::Brief {
        run: &run,
        brief: "Compare three printers.",
    };
    let own = make(brief(), Some("Printers"), None).unwrap();
    assert_eq!(own.title_source, TitleSource::Bot);
    assert_eq!(own.context_text.as_deref(), Some("Compare three printers."));
    assert_eq!(own.started_by_run_id.as_ref(), Some(&run));
    assert!(own.source.is_none());
    db.finish_run(&run, finish(RunStatus::Succeeded, "ok"))
        .unwrap();
    db.send_chat_message(&own.task_id, "Hi").unwrap();
    let inside = start(&db, &own.task_id);
    let nested = ThreadStart::Brief {
        run: &inside,
        brief: "x",
    };
    assert!(
        make(nested, None, None).is_err(),
        "a thread starts no threads"
    );

    // An entry without a row of its own can still be a run's exact input.
    {
        let mut conn = db.conn();
        let tx = conn.transaction().unwrap();
        let seq = append_in(
            &tx,
            &thread.task_id,
            &NewEntry {
                kind: BotEntryKind::Message,
                points_to: None,
                text: Some("Also look at toner"),
                source_chat: Some(&main),
                run_id: Some(&run),
                low_trust: false,
            },
            now_ms(),
        )
        .unwrap();
        wakeups::insert(
            &tx,
            &bo,
            Some(&thread.task_id),
            WakeReason::Comment,
            now_ms(),
            Eligibility::Live,
            Input::new(
                Start::Run(&run),
                "entry",
                &format!("{}:{seq}", thread.task_id),
            ),
        )
        .unwrap();
        tx.commit().unwrap();
    }
    db.finish_run(&inside, finish(RunStatus::Succeeded, "ok"))
        .unwrap();
    let told = start(&db, &thread.task_id);
    let inputs = db.run_chat_inputs(&told).unwrap();
    assert_eq!(inputs.len(), 1);
    assert_eq!(inputs[0].text.as_deref(), Some("Also look at toner"));
    assert_eq!(
        db.bot_chat(&thread.task_id).unwrap().delivered_seq,
        inputs[0].seq
    );
}

#[test]
fn deleting_a_thread_removes_the_talk_and_keeps_tasks_files_and_costs() {
    let (_dir, db) = company_db();
    let bo = assistant(&db, "Bo");
    let (_, thread, run, work) = thread_with_work(&db, &bo);
    db.star_entry(&thread, 1, true).unwrap();
    db.insert_cost(&NewCost {
        run_id: &run,
        agent_id: &bo,
        adapter: zerohead_core::AdapterKind::ClaudeCode,
        model: None,
        input_tokens: 1,
        output_tokens: 1,
        cost_e7: Some(5),
    })
    .unwrap();
    db.insert_attachment(crate::NewCompanyAttachment {
        id: zerohead_core::AttachmentId::new(),
        task_id: thread.clone(),
        run_id: Some(run.clone()),
        comment_id: Some(db.list_comments(&thread).unwrap()[0].id.clone()),
        agent_id: Some(bo.clone()),
        kind: zerohead_core::AttachmentKind::Link,
        title: "Shop".into(),
        caption: None,
        mime_type: None,
        file_name: None,
        bytes: None,
        sha256: None,
        url: Some("https://example.com".into()),
    })
    .unwrap();
    assert!(matches!(
        db.delete_thread(&thread),
        Err(StoreError::Conflict(_))
    ));
    let (task, ended) = db.archive_thread(&thread).unwrap();
    assert_eq!(task.status, TaskStatus::Done);
    assert_eq!(ended.runs, std::slice::from_ref(&run));
    assert!(
        matches!(db.delete_thread(&thread), Err(StoreError::Conflict(_))),
        "still stopping"
    );
    db.finish_run(&run, finish(RunStatus::Cancelled, "half a secret"))
        .unwrap();
    assert_eq!(
        db.restore_thread(&thread).unwrap().status,
        TaskStatus::InProgress
    );
    assert!(db.pending_wakeups().unwrap().is_empty());
    db.archive_thread(&thread).unwrap();

    assert_eq!(
        db.delete_thread(&thread).unwrap(),
        std::slice::from_ref(&run)
    );
    assert!(matches!(db.bot_chat(&thread), Err(StoreError::NotFound(_))));
    assert!(db.list_comments(&thread).unwrap().is_empty());
    assert_eq!(db.get_run(&run).unwrap().result_text, None);
    assert_eq!(db.get_task(&thread).unwrap().title, "Deleted thread");
    assert!(
        db.list_chat_threads(Some(&bo), true)
            .unwrap()
            .iter()
            .all(|t| t.id != thread)
    );
    assert_eq!(db.get_task(&work.id).unwrap().title, "Look around");
    let log = serde_json::to_string(&db.list_activity(1_000).unwrap()).unwrap();
    assert!(!log.contains("Printer"), "{log}");
    assert_eq!(
        origin(&db, "tasks", work.id.as_str()).0,
        Some(thread.to_string())
    );
    assert_eq!(db.list_attachments(&thread, None).unwrap().len(), 1);
    assert_eq!(db.entity_cost_totals(None, None).unwrap().priced_count, 1);
    db.reconcile_bot_chats(false).unwrap();
    assert!(matches!(db.bot_chat(&thread), Err(StoreError::NotFound(_))));
    let main = db.main_chat(&bo).unwrap().unwrap().task_id;
    assert!(db.archive_thread(&main).is_err() && db.delete_thread(&main).is_err());
}

#[test]
fn reading_paging_and_searching() {
    let (_dir, db) = company_db();
    let bo = assistant(&db, "Bo");
    let cy = assistant(&db, "Cy");
    let main = db.open_main_chat(&bo).unwrap().task_id;
    for n in 1..=10 {
        db.add_comment(&main, &Actor::User, &format!("Message {n} about ТОНЕР"))
            .unwrap();
    }
    assert_eq!(db.read_chat(&main, 4).unwrap(), 4);
    assert_eq!(db.read_chat(&main, 2).unwrap(), 4, "it never goes back");
    assert_eq!(db.read_chat(&main, 99).unwrap(), 10);
    db.star_entry(&main, 5, true).unwrap();
    db.star_entry(&main, 5, true).unwrap();
    assert!(db.star_entry(&main, 11, true).is_err());
    let page = |cursor, limit| {
        let page = db.chat_entries(&main, cursor, limit).unwrap();
        let seqs: Vec<i64> = page.entries.iter().map(|e| e.seq).collect();
        (seqs, page.has_before, page.has_after)
    };
    assert_eq!(page(ChatCursor::Newest, 3), (vec![8, 9, 10], true, false));
    assert_eq!(page(ChatCursor::Before(4), 9), (vec![1, 2, 3], false, true));
    assert_eq!(page(ChatCursor::After(8), 9), (vec![9, 10], true, false));
    assert_eq!(
        page(ChatCursor::Around(5), 4),
        (vec![3, 4, 5, 6], true, true)
    );
    assert_eq!(page(ChatCursor::Before(1), 4), (vec![], false, true));
    let around = db.chat_entries(&main, ChatCursor::Around(5), 1).unwrap();
    assert!(around.entries[0].starred);

    let search = |scope, words: &str, before: Option<&BotChatHit>, limit| {
        db.search_chats(scope, words, before, limit).unwrap()
    };
    let first = search(ChatSearch::Owner(None), "тонер message", None, 6);
    assert_eq!(first.len(), 6);
    let rest = search(ChatSearch::Owner(None), "тонер message", first.last(), 6);
    let mut all: Vec<i64> = first.iter().chain(&rest).map(|hit| hit.seq).collect();
    all.sort_unstable();
    assert_eq!(all, (1..=10).collect::<Vec<_>>());
    assert!(first[0].snippet.contains("ТОНЕР"));
    assert!(search(ChatSearch::Owner(Some(&cy)), "тонер", None, 6).is_empty());

    // A bot finds only what its own conversation may still tell it.
    let thread = db
        .make_thread(&NewThread {
            agent_id: &bo,
            title: None,
            start: ThreadStart::Without,
            key: None,
        })
        .unwrap()
        .task_id;
    db.add_comment(&thread, &Actor::User, "Zebrafish").unwrap();
    assert!(search(ChatSearch::Within(&main), "zebrafish", None, 6).is_empty());
    assert_eq!(
        search(ChatSearch::Within(&thread), "zebrafish", None, 6).len(),
        1
    );
    let mut low = new_agent("Lu", None);
    low.trust = AgentTrust::Low;
    let low = db.create_agent(low).unwrap().id;
    db.add_comment(&thread, &Actor::Agent(low), "Zebrafish too")
        .unwrap();
    assert_eq!(
        search(ChatSearch::Within(&thread), "zebrafish", None, 6).len(),
        1
    );
    db.archive_thread(&thread).unwrap();
    let hits = search(ChatSearch::Owner(None), "zebrafish", None, 6);
    assert_eq!(hits.len(), 2);
    assert!(hits[0].archived);
    db.start_chat_fresh(&main, 1, "f").unwrap();
    assert!(search(ChatSearch::Within(&main), "тонер", None, 6).is_empty());
    assert_eq!(search(ChatSearch::Owner(None), "тонер", None, 99).len(), 10);
}

#[test]
fn a_captured_note_belongs_to_the_work_of_its_own_message() {
    let (_dir, db) = company_db();
    let bo = assistant(&db, "Bo");
    let chat = db.open_main_chat(&bo).unwrap().task_id;
    let (_, message) = db.send_chat_message(&chat, "Captured").unwrap();
    db.record_capture(&chat, &message.id, "notes/call.md")
        .unwrap();
    assert!(
        db.record_capture(&chat, &CommentId::new(), "notes/x.md")
            .is_err()
    );
    let run = start(&db, &chat);
    assert_eq!(
        db.capture_of_run(&run).unwrap().as_deref(),
        Some("notes/call.md")
    );
    db.finish_run(&run, finish(RunStatus::Succeeded, "ok"))
        .unwrap();
    db.send_chat_message(&chat, "Something else").unwrap();
    let run = start(&db, &chat);
    assert_eq!(db.capture_of_run(&run).unwrap(), None);
}

#[test]
fn the_first_agent_is_the_lead() {
    let (_dir, db) = company_db();
    let lead = || db.lead_bot().unwrap();
    let mut program = new_agent("Script", None);
    program.adapter = AdapterKind::Process;
    db.create_agent(program).unwrap();
    assert_eq!(lead(), None, "a program has no chat");
    let bo = db
        .create_agent_with_introduction(new_agent("Bo", None), "Meet Bo", "")
        .unwrap()
        .0
        .id;
    assert_eq!(lead(), Some(bo.clone()));
    let cy = assistant(&db, "Cy");
    assert_eq!(lead(), Some(bo.clone()), "the second one takes nothing");

    // The owner's choice stays.
    db.update_bot(
        &cy,
        &BotPatch {
            lead: Some(true),
            ..Default::default()
        },
    )
    .unwrap();
    assistant(&db, "Dee");
    assert_eq!(lead(), Some(cy.clone()));

    // With all of them archived, the next one is the first again.
    for agent in db.list_agents().unwrap() {
        if agent.adapter != AdapterKind::Process {
            db.archive_agent(&agent.id).unwrap();
        }
    }
    let eve = assistant(&db, "Eve");
    assert_eq!(lead(), Some(eve));
}

#[test]
fn an_update_makes_the_oldest_agent_the_lead_where_there_is_none() {
    let upgraded = |bots: &str| {
        let dir = tempfile::tempdir().unwrap();
        let before = &crate::company::MIGRATIONS[..54];
        let conn = crate::db::open(&dir.path().join("company.sqlite"), before).unwrap();
        conn.execute_batch(&format!(
            "INSERT INTO agents (id, name, title, adapter, adapter_config, instructions,
                 created_at, updated_at, archived_at)
             VALUES ('old', 'Old', '', 'claude_code', '{{}}', '', 1, 1, 9),
                 ('run', 'Run', '', 'process', '{{}}', '', 2, 2, NULL),
                 ('ada', 'Ada', '', 'claude_code', '{{}}', '', 3, 3, NULL),
                 ('bo', 'Bo', '', 'claude_code', '{{}}', '', 4, 4, NULL);
             {bots}"
        ))
        .unwrap();
        drop(conn);
        let db = CompanyDb::open(dir.path()).unwrap();
        let lead = db.lead_bot().unwrap().unwrap();
        (lead.to_string(), db.bot(&"ada".into()).unwrap().pinned)
    };
    assert_eq!(upgraded(""), ("ada".into(), false));
    let pinned = "INSERT INTO bots (agent_id, pinned) VALUES ('ada', 1);";
    assert_eq!(upgraded(pinned), ("ada".into(), true));
    let chosen = "INSERT INTO bots (agent_id, lead) VALUES ('bo', 1);";
    assert_eq!(upgraded(chosen), ("bo".into(), false));
}

#[test]
fn a_company_has_one_lead() {
    let (_dir, db) = company_db();
    let (bo, cy) = (assistant(&db, "Bo"), assistant(&db, "Cy"));
    assert_eq!(db.bot(&bo).unwrap().threads_return, ThreadsReturn::Ask);
    let look = |agent: &AgentId| db.bot(agent).unwrap().look.unwrap();
    assert!(look(&bo).color != look(&cy).color && look(&bo).shape != look(&cy).shape);
    let lead = |yes| BotPatch {
        lead: Some(yes),
        ..Default::default()
    };
    db.update_bot(&bo, &lead(true)).unwrap();
    let changed = db
        .update_bot(
            &cy,
            &BotPatch {
                threads_return: Some(ThreadsReturn::Always),
                owner_per_hour: Some(5),
                ..lead(true)
            },
        )
        .unwrap();
    assert!(changed.lead && changed.owner_per_hour == 5);
    assert!(!db.bot(&bo).unwrap().lead);
    let below = BotPatch {
        owner_per_hour: Some(-1),
        ..Default::default()
    };
    assert!(db.update_bot(&bo, &below).is_err());
    db.archive_agent(&cy).unwrap();
    db.delete_agent(&cy).unwrap();
    assert!(!db.bot(&cy).unwrap().lead);
}

#[test]
fn a_chat_that_moves_to_another_assistant_joins_its_chats() {
    let (_dir, db) = company_db();
    let (bo, cy) = (assistant(&db, "Bo"), assistant(&db, "Cy"));
    let first = db.create_empty_chat_thread(&bo).unwrap().id;
    let second = db.create_empty_chat_thread(&bo).unwrap().id;
    let move_to = |chat: &TaskId, agent: &AgentId| {
        db.update_task(
            chat,
            TaskPatch {
                assignee_agent_id: Some(Some(agent.clone())),
                ..Default::default()
            },
        )
        .unwrap();
        db.bot_chat(chat).unwrap()
    };
    let moved = move_to(&first, &cy);
    assert!(moved.is_main && moved.agent_id == cy);
    assert_eq!(db.bot_chat(&second).unwrap().main_task_id, None);
    let moved = move_to(&second, &cy);
    assert!(!moved.is_main && moved.main_task_id == Some(first));
}

/// `cargo test -p zerohead-store --lib --release -- --ignored --nocapture a_big_company`.
#[test]
#[ignore = "a measurement"]
fn a_big_company_updates_fast() {
    let sql = "
WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<20)
INSERT INTO agents(id,name,title,adapter,trust,independent,created_at,updated_at)
SELECT 'agent-'||i,'Bot '||i,'','claude_code','trusted',1,1,1 FROM n;
WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<100)
INSERT INTO tasks(id,number,title,status,kind,priority,assignee_agent_id,created_by,created_at,updated_at,last_message_at)
SELECT 'chat-'||i,i,'Chat '||i,'in_progress','chat','medium','agent-'||(i%20+1),'user',i,i,i FROM n;
WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<20000)
INSERT INTO task_comments(id,task_id,author,body,created_at)
SELECT printf('comment-%08d',i),'chat-'||(i%100+1),'user',hex(zeroblob(300)),i*10 FROM n;
WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<20000)
INSERT INTO runs(id,agent_id,task_id,status,finished_at,result_text,created_at,updated_at)
SELECT printf('run-%08d',i),'agent-'||(i%100%20+1),'chat-'||(i%100+1),'succeeded',i*10+5,hex(zeroblob(1000)),i*10+1,i*10+5 FROM n;";
    let (_dir, path) = old_company(sql);
    let before = std::time::Instant::now();
    let conn = crate::db::open(&path, &MIGRATIONS[..46]).unwrap();
    let took = before.elapsed();
    let entries: i64 = conn
        .query_row("SELECT count(*) FROM bot_chat_entries", [], |r| r.get(0))
        .unwrap();
    assert_eq!(entries, 40_000);
    let db = CompanyDb::from_conn(conn);
    let time = |name: &str, work: &dyn Fn()| {
        let before = std::time::Instant::now();
        work();
        println!("{name}: {:?}", before.elapsed());
    };
    println!("migration of 100 chats, 20,000 comments and 20,000 runs: {took:?}");
    time("reconcile again", &|| {
        db.reconcile_bot_chats(false).unwrap();
    });
    time("newest page of 50", &|| {
        db.chat_entries(&"chat-7".into(), ChatCursor::Newest, 50)
            .unwrap();
    });
    time("owner search with no hit", &|| {
        assert!(
            db.search_chats(ChatSearch::Owner(None), "zebra", None, 20)
                .unwrap()
                .is_empty()
        );
    });
    time("one comment", &|| {
        db.add_comment(&"chat-7".into(), &Actor::User, "x").unwrap();
    });
    assert_eq!(
        db.conn()
            .query_row(
                "SELECT count(*) FROM bot_chats WHERE is_main=1",
                params![],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        20
    );
}
