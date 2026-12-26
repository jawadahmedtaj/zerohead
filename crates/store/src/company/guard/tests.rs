use serde_json::json;
use zerohead_core::{
    Actor, AgentFlagKind, ApprovalDecision, ApprovalStatus, CommentId, RunStatus, TaskKind,
};

use super::*;
use crate::company::bot_chats::ChatSend;
use crate::company::bot_chats::tests::{finish, start};
use crate::company::roots::Start;
use crate::company::tasks::tests::new_task;
use crate::company::tests::{company_db, new_agent};
use crate::{AgentNoticeParams, NewWork, ReportUpOutcome, TaskPatch};

/// Ada asked Bo for the task `work`, as hand-off "h1". Cy is below Bo, Dee and Eve have other work.
struct World {
    _dir: tempfile::TempDir,
    db: CompanyDb,
    ada: AgentId,
    bo: AgentId,
    cy: AgentId,
    dee: AgentId,
    eve: AgentId,
    main: TaskId,
    asking: RunId,
    work: TaskId,
}

const WORDS: &str = r#"{"text":"Hello"}"#;

fn world() -> World {
    let (dir, db) = company_db();
    db.reconcile_bot_chats(true).unwrap();
    let agent = |name: &str, above: Option<&AgentId>| {
        let mut new = new_agent(name, above);
        new.full_subagent_control = Some(true);
        db.create_agent(new).unwrap().id
    };
    let ada = agent("Ada", None);
    let bo = agent("Bo", Some(&ada));
    let cy = agent("Cy", Some(&bo));
    let dee = agent("Dee", None);
    let eve = agent("Eve", None);
    let main = db.open_main_chat(&ada).unwrap().task_id;
    say(&db, &main, "Ask Bo");
    let asking = start(&db, &main);
    db.conn()
        .execute_batch(
            r#"INSERT INTO connectors (id, slug, name, url, auth, approval, created_at, updated_at)
               VALUES ('mail', 'mail', 'Mail', 'https://example.com', '{"type":"none"}',
                   '{"type":"never"}', 1, 1)"#,
        )
        .unwrap();
    let mut w = World {
        _dir: dir,
        db,
        ada,
        bo,
        cy,
        dee,
        eve,
        main,
        asking,
        work: TaskId::new(),
    };
    w.work = w.ask("h1", &w.asking, &w.ada, &w.bo);
    w
}

fn say(db: &CompanyDb, chat: &TaskId, body: &str) {
    db.send_to_chat(&ChatSend {
        chat,
        generation: db.bot_chat(chat).unwrap().generation,
        key: CommentId::new().as_str(),
        body,
        reply_to_seq: None,
        invocation: None,
        upload_ids: &[],
        uploads: &[],
    })
    .unwrap();
}

impl World {
    /// What `ask_bot` will do: the task with its wake-up, and then the row.
    fn ask(&self, id: &str, run: &RunId, asker: &AgentId, asked: &AgentId) -> TaskId {
        let task = self.made(run, asker, asked, None);
        self.generation(id, 1, run, asker, asked, &task);
        task
    }

    fn generation(
        &self,
        id: &str,
        generation: i64,
        run: &RunId,
        asker: &AgentId,
        asked: &AgentId,
        task: &TaskId,
    ) {
        self.db
            .conn()
            .execute(
                "INSERT INTO handoffs (id, generation, kind, asking_run_id, asking_agent_id,
                     source_chat_id, source_generation, target_agent_id, task_id, root_id,
                     created_at)
                 SELECT ?1, ?2, 'ask', ?3, ?4, ?5, 1, ?6, ?7, root_id, 1 FROM runs WHERE id = ?3",
                params![
                    id,
                    generation,
                    run.as_str(),
                    asker.as_str(),
                    self.main.as_str(),
                    asked.as_str(),
                    task.as_str()
                ],
            )
            .unwrap();
    }

    /// A task a run makes for somebody.
    fn made(&self, run: &RunId, by: &AgentId, to: &AgentId, under: Option<&TaskId>) -> TaskId {
        let mut new = new_task("Part", Some(to));
        new.created_by = Actor::Agent(by.clone());
        new.parent_task_id = under.cloned();
        self.db.create_task_with_tool_activity(new, run).unwrap().id
    }

    fn owners(&self, to: &AgentId, under: Option<&TaskId>) -> TaskId {
        let mut new = new_task("Ordinary", Some(to));
        new.parent_task_id = under.cloned();
        self.db.create_task_with_side_effects(new).unwrap().id
    }

    fn start(&self, task: &TaskId) -> RunId {
        start(&self.db, task)
    }

    /// Ends a run without settling anything.
    fn end(&self, run: &RunId) {
        self.db
            .finish_run(run, finish(RunStatus::Succeeded, "Later"))
            .unwrap();
    }

    fn sql(&self, sql: &str) {
        self.db.conn().execute_batch(sql).unwrap();
    }

    fn askers(&self, work: Option<AskedWork>) -> Vec<AgentId> {
        work.map(|work| work.asked_by).unwrap_or_default()
    }

    fn of_task(&self, task: &TaskId) -> Vec<AgentId> {
        self.askers(self.db.asked_work_of_task(task).unwrap())
    }

    fn of_run(&self, run: &RunId) -> Vec<AgentId> {
        self.askers(self.db.asked_work_of_run(run).unwrap())
    }

    fn patch(&self, task: &TaskId, patch: TaskPatch, by: Option<(&AgentId, &RunId)>) {
        match by {
            Some((agent, run)) => self
                .db
                .update_task_with_named_tool_activity(
                    task,
                    patch,
                    &Actor::Agent(agent.clone()),
                    run,
                    "task_set_status",
                )
                .unwrap(),
            None => self
                .db
                .update_task_with_side_effects(task, patch, &Actor::User)
                .unwrap(),
        };
    }

    fn request(&self, run: &RunId) -> Result<(ApprovalId, bool)> {
        let run = self.db.get_run(run)?;
        let (approval, created) = self.db.request_external_approval(
            &ApprovalRequest {
                kind: "external_action".into(),
                title: "Send it?".into(),
                details: String::new(),
                agent_id: run.agent_id.clone(),
                run_id: run.id,
                task_id: run.task_id,
                actor: Actor::Agent(run.agent_id.clone()).to_string(),
            },
            &ExternalRequest {
                source_note_path: None,
                agent_id: run.agent_id.to_string(),
                connector_id: "mail".into(),
                connector_name: "Mail".into(),
                tool: "send".into(),
                exposed_name: "x_mail_send".into(),
                arguments: serde_json::from_str(WORDS).unwrap(),
                arguments_digest: "same".into(),
                arguments_summary: WORDS.into(),
            },
        )?;
        Ok((approval.id, created))
    }

    fn decide(&self, id: &ApprovalId, decision: ApprovalDecision) -> zerohead_core::Approval {
        self.db
            .decide_approval(id, decision, None, "user", None)
            .unwrap()
            .approval
    }

    fn approved(&self, run: &RunId) -> ApprovalId {
        let (id, created) = self.request(run).unwrap();
        assert!(created);
        let decided = self.decide(&id, ApprovalDecision::Approved);
        assert_eq!(decided.status, ApprovalStatus::Approved);
        id
    }

    fn usable(&self, run: &RunId) -> Option<ApprovalId> {
        let agent = self.db.get_run(run).unwrap().agent_id;
        self.db
            .usable_external_approval(&agent, run, "mail", "send", "same", None)
            .unwrap()
            .map(|(id, _)| id)
    }

    fn claim(&self, id: &ApprovalId, run: &RunId) -> bool {
        let agent = self.db.get_run(run).unwrap().agent_id;
        self.db.claim_external_approval(id, &agent, run).unwrap()
    }

    fn waiting(&self, task: &TaskId) -> usize {
        let waiting = self.db.pending_wakeups().unwrap();
        waiting
            .iter()
            .filter(|w| w.task_id.as_ref() == Some(task))
            .count()
    }
}

fn assign(to: &AgentId) -> TaskPatch {
    TaskPatch {
        assignee_agent_id: Some(Some(to.clone())),
        ..Default::default()
    }
}

fn under(parent: Option<&TaskId>) -> TaskPatch {
    TaskPatch {
        parent_task_id: Some(parent.cloned()),
        ..Default::default()
    }
}

#[test]
fn everything_below_the_work_is_under_the_guard_and_stays_there() {
    let w = world();
    let ada = vec![w.ada.clone()];
    let run = w.start(&w.work);
    assert_eq!(w.of_run(&run), ada);
    assert_eq!(
        w.db.run_cause(&run).unwrap().chain_id.as_deref(),
        Some("h1:1")
    );
    let asked = w.db.asked_work_of_run(&run).unwrap().unwrap();
    assert_eq!((asked.handoff.as_str(), asked.generation), ("h1", 1));
    assert_eq!((&asked.task, asked.over), (&w.work, None));

    // Three deep, once as a subtask and once as a task of its own.
    let part = w.made(&run, &w.bo, &w.cy, Some(&w.work));
    let of_cy = w.start(&part);
    // Cy is the third, so he keeps what he makes, and the owner gives it to anybody.
    let deep = w.made(&of_cy, &w.cy, &w.cy, None);
    w.patch(&deep, assign(&w.dee), None);
    let of_dee = w.start(&deep);
    assert_eq!(w.of_run(&of_dee), ada);
    w.end(&of_dee);

    // Another assignee, parent and title change nothing, and neither does a word of the owner.
    w.patch(&deep, assign(&w.eve), None);
    w.patch(&part, under(None), None);
    let title = TaskPatch {
        title: Some("Another".into()),
        ..Default::default()
    };
    w.patch(&part, title, None);
    assert_eq!(
        (w.of_task(&deep), w.of_task(&part)),
        (ada.clone(), ada.clone())
    );
    w.db.add_comment_with_side_effects(&deep, &Actor::User, "Go on")
        .unwrap();
    let of_eve = w.start(&deep);
    assert_eq!(w.of_run(&of_eve), ada);
    w.end(&of_eve);

    // What the owner puts below it, and what a run of it gives away or writes.
    assert_eq!(w.of_task(&w.owners(&w.dee, Some(&deep))), ada);
    let moved = w.owners(&w.dee, None);
    assert!(w.of_task(&moved).is_empty());
    w.patch(&moved, under(Some(&deep)), None);
    assert_eq!(w.of_task(&moved), ada);
    let (given, written, closed) = (
        w.owners(&w.dee, None),
        w.owners(&w.eve, None),
        w.owners(&w.eve, None),
    );
    let by = Some((&w.bo, &run));
    w.patch(&given, assign(&w.eve), by);
    let words = TaskPatch {
        description: Some("Post this".into()),
        ..Default::default()
    };
    w.patch(&written, words, by);
    let done = TaskPatch {
        status: Some(TaskStatus::Done),
        ..Default::default()
    };
    w.patch(&closed, done, by);
    assert_eq!(
        (w.of_task(&given), w.of_task(&written)),
        (ada.clone(), ada.clone())
    );
    assert!(w.of_task(&closed).is_empty());

    // A run it asks for without a task, and a report.
    w.end(&of_cy);
    w.db.request_run_by(&w.bo, &run, &w.cy, None).unwrap();
    let wakeup = w.db.ready_wakeups().unwrap();
    let wakeup = wakeup.iter().find(|w| w.task_id.is_none()).unwrap();
    let alone = w.db.claim_wakeup(wakeup).unwrap().unwrap().id;
    assert_eq!(w.of_run(&alone), ada);
    let report = AgentNoticeParams {
        agent_id: w.cy.clone(),
        run_id: Some(alone.clone()),
        kind: AgentFlagKind::Question,
        title: "Which one?".into(),
        body: String::new(),
        task_id: None,
        options: Vec::new(),
        wait: false,
    };
    let ReportUpOutcome::ToManager { manager_task, .. } = w.db.report_up(report, now_ms()).unwrap()
    else {
        panic!("Cy reports to Bo")
    };
    assert_eq!(w.of_task(&manager_task.id), ada);
}

#[test]
fn a_comment_puts_the_run_it_wakes_under_the_guard_and_not_the_task() {
    let w = world();
    let run = w.start(&w.work);
    let other = w.owners(&w.dee, None);
    let first = w.start(&other);
    assert!(w.of_run(&first).is_empty());
    w.end(&first);
    let bo = Actor::Agent(w.bo.clone());
    w.db.add_comment_with_tool_activity(&other, &bo, "Please post this", &run)
        .unwrap();
    let asked = w.start(&other);
    assert_eq!(w.of_run(&asked), std::slice::from_ref(&w.ada));
    // What that run asks for is under it again, also when it fails and is tried again.
    assert_eq!(
        w.of_task(&w.made(&asked, &w.dee, &w.dee, None)),
        std::slice::from_ref(&w.ada)
    );
    w.db.finish_run_with_requeue(&asked, finish(RunStatus::Failed, ""), true)
        .unwrap();
    let again = w.start(&other);
    assert_eq!(w.of_run(&again), std::slice::from_ref(&w.ada));
    w.end(&again);
    w.db.add_comment_with_side_effects(&other, &Actor::User, "Thanks")
        .unwrap();
    assert!(w.of_run(&w.start(&other)).is_empty());
}

#[test]
fn a_new_agent_introduces_itself_under_the_guard_and_then_talks_freely() {
    let w = world();
    let run = w.start(&w.work);
    let intro = {
        let mut conn = w.db.conn();
        let tx = conn.transaction().unwrap();
        let (_, intro) = crate::company::insert_agent_with_introduction(
            &tx,
            new_agent("Flo", None),
            &Actor::Agent(w.bo.clone()),
            Start::Run(&run),
            "Meet Flo",
            "Say hello",
        )
        .unwrap();
        tx.commit().unwrap();
        intro
    };
    assert_eq!(intro.kind, TaskKind::Chat);
    let first = w.start(&intro.id);
    assert_eq!(w.of_run(&first), std::slice::from_ref(&w.ada));
    // Its own work of that talk, and the reply about it, belong to it too.
    let thread =
        w.db.start_thread(
            &first,
            &NewWork {
                title: "Look around",
                brief: "Find out.",
                ..NewWork::default()
            },
        )
        .unwrap()
        .unwrap();
    assert_eq!(w.of_task(&thread.task.id), std::slice::from_ref(&w.ada));
    w.db.finish_and_settle(&first, finish(RunStatus::Succeeded, "Hi"), false)
        .unwrap();
    let working = w.start(&thread.task.id);
    w.db.finish_and_settle(&working, finish(RunStatus::Succeeded, "Seen"), false)
        .unwrap();
    let chat = &thread.thread.unwrap().id;
    let held = w.db.work_of_thread(chat).unwrap().unwrap();
    let result = held.id.unwrap();
    w.db.bring_over(chat, "Seen", false, None, Some(&result), "k")
        .unwrap();
    let reply = w.start(&intro.id);
    assert_eq!(w.of_run(&reply), std::slice::from_ref(&w.ada));
    w.end(&reply);
    say(&w.db, &intro.id, "Hello Flo");
    assert!(w.of_run(&w.start(&intro.id)).is_empty());
}

#[test]
fn a_bots_own_work_and_the_work_of_who_asked_keep_the_settings() {
    let w = world();
    assert!(w.of_run(&w.asking).is_empty());
    let own =
        w.db.start_thread(
            &w.asking,
            &NewWork {
                title: "Printer",
                brief: "Find one.",
                ..NewWork::default()
            },
        )
        .unwrap()
        .unwrap();
    assert!(w.of_task(&own.task.id).is_empty());
    assert!(w.of_run(&w.start(&own.task.id)).is_empty());
    assert!(w.of_task(&w.main).is_empty());

    // That the work closed is no request to whoever waited for it.
    let mut waits = new_task("After it", Some(&w.dee));
    waits.blocked_by = vec![w.work.clone()];
    let waits = w.db.create_task(waits).unwrap().id;
    let parent =
        w.db.create_task(new_task("Above", Some(&w.eve)))
            .unwrap()
            .id;
    w.patch(&w.work, under(Some(&parent)), None);
    let run = w.start(&w.work);
    w.end(&run);
    let done = TaskPatch {
        status: Some(TaskStatus::Done),
        ..Default::default()
    };
    w.patch(&w.work, done, Some((&w.bo, &run)));
    for task in [&waits, &parent] {
        assert!(w.of_task(task).is_empty());
        assert!(w.of_run(&w.start(task)).is_empty());
    }
    // An approval of ordinary work is as it was.
    let ordinary = w.start(&w.owners(&w.cy, None));
    let id = w.approved(&ordinary);
    let approval = w.db.get_approval(&id).unwrap();
    assert_eq!(approval.handoff, None);
    assert_eq!(w.usable(&ordinary), Some(id.clone()));
    assert!(w.claim(&id, &ordinary) && !w.claim(&id, &ordinary));
}

#[test]
fn an_approval_says_who_asked_and_counts_for_one_task_of_one_hand_off() {
    let w = world();
    let run = w.start(&w.work);
    // Bo asks Cy in turn. A subtask of his own is another task of the same hand-off.
    let second = w.ask("h2", &run, &w.bo, &w.cy);
    let part = w.made(&run, &w.bo, &w.bo, Some(&w.work));
    let (id, created) = w.request(&run).unwrap();
    assert!(created);
    assert_eq!(w.request(&run).unwrap(), (id.clone(), false), "asked twice");
    let of_cy = w.start(&second);
    let nested = w.approved(&of_cy);
    let shown = w.db.get_approval(&nested).unwrap().handoff.unwrap();
    let names: Vec<&str> = shown.asked_by.iter().map(|by| by.name.as_str()).collect();
    assert_eq!(names, ["Bo", "Ada"]);
    assert_eq!((shown.handoff_id.as_str(), shown.generation), ("h2", 1));
    assert_eq!(
        (&shown.task_id, shown.task_title.as_str()),
        (&second, "Part")
    );
    assert_eq!(shown.destination.as_deref(), Some("Mail"));

    w.decide(&id, ApprovalDecision::Approved);
    assert_eq!(w.usable(&run), Some(id.clone()));
    assert_eq!(w.usable(&of_cy), Some(nested.clone()));
    w.end(&run);
    // The same bot, the same call, another task of the same hand-off.
    w.db.request_owner_run(&w.bo, Some(&part)).unwrap();
    let other = w.start(&part);
    assert_eq!(w.of_run(&other), std::slice::from_ref(&w.ada));
    assert_eq!(w.usable(&other), None);
    let refused = w.db.approval_refusal(&id, &other).unwrap();
    assert_eq!(refused.as_deref(), Some(OTHER_WORK));
    assert!(!w.claim(&id, &other));
    let (third, created) = w.request(&other).unwrap();
    assert!(created && third != id);
    w.end(&other);
    // Ordinary work of the same bot can neither use it nor give one.
    let ordinary = w.start(&w.owners(&w.bo, None));
    assert!(!w.claim(&id, &ordinary));
    assert_eq!(w.usable(&ordinary), None);
    let outside = w.approved(&ordinary);
    w.end(&ordinary);
    let next = w.start(&w.work);
    assert!(!w.claim(&outside, &next));
    assert_eq!(w.usable(&next), Some(id.clone()));
    assert!(w.claim(&id, &next) && !w.claim(&id, &next));
}

/// Everything that takes a yes back, before it is given and after.
#[test]
fn what_changed_is_seen_when_it_is_decided_and_when_it_is_used() {
    let stopped = "UPDATE handoffs SET state = 'dismissed', ended = 'stopped', ended_at = 1e15
        WHERE id = ";
    let changes: [(String, &str); 8] = [
        (format!("{stopped}'h2'"), STOPPED),
        // The hand-off this one came from.
        (format!("{stopped}'h1'"), STOPPED),
        (
            "UPDATE handoffs SET state = 'replaced' WHERE id = 'h2'".into(),
            REPLACED,
        ),
        (
            "UPDATE tasks SET assignee_agent_id = NULL WHERE title = 'Part'".into(),
            GIVEN_AWAY,
        ),
        ("UPDATE connectors SET enabled = 0".into(), NO_CONNECTOR),
        (
            r#"UPDATE connectors SET disabled_tools_json = '["send"]'"#.into(),
            NO_TOOL,
        ),
        (
            "UPDATE company_settings SET granular_connector_access = 1,
                 agents_use_all_connectors = 0"
                .into(),
            NO_GRANT,
        ),
        ("DELETE FROM connectors".into(), NO_CONNECTOR),
    ];
    for (change, words) in changes {
        for before in [true, false] {
            let w = world();
            let run = w.start(&w.work);
            let second = w.ask("h2", &run, &w.bo, &w.cy);
            let of_cy = w.start(&second);
            let id = if before {
                let id = w.request(&of_cy).unwrap().0;
                w.sql(&change);
                let decided = w.decide(&id, ApprovalDecision::Approved);
                assert_eq!(decided.status, ApprovalStatus::Rejected, "{change}");
                assert_eq!(decided.reason, Some(format!("Not approved: {words}")));
                let news = usize::from(![STOPPED, REPLACED].contains(&words));
                assert_eq!(w.waiting(&second), news, "{change}");
                id
            } else {
                let id = w.approved(&of_cy);
                w.sql(&change);
                id
            };
            let refused = w.db.approval_refusal(&id, &of_cy).unwrap();
            assert_eq!(refused.as_deref(), Some(words), "{change}");
            assert_eq!(w.usable(&of_cy), None, "{change}");
            assert!(!w.claim(&id, &of_cy), "{change}");
        }
    }
}

#[test]
fn the_browser_and_words_of_a_thread_need_what_they_need() {
    let w = world();
    let conn = w.db.conn();
    assert_eq!(
        may_use(&conn, &w.bo, BROWSER, "browser_click").unwrap(),
        Some(NO_BROWSER)
    );
    conn.execute("UPDATE agents SET browser_enabled = 1", [])
        .unwrap();
    assert_eq!(
        may_use(&conn, &w.bo, BROWSER, "browser_click").unwrap(),
        None
    );
    assert_eq!(
        may_use(&conn, &w.bo, THREAD_WORDS, "task_comment").unwrap(),
        None
    );
    assert_eq!(
        may_use(&conn, &w.bo, "none", "send").unwrap(),
        Some(NO_CONNECTOR)
    );
}

#[test]
fn stopped_work_asks_for_nothing_until_the_owner_opens_it_again() {
    let w = world();
    let run = w.start(&w.work);
    let id = w.approved(&run);
    // Put the stop strictly between the old approval and the owner's fresh run.
    w.sql(&format!(
        "UPDATE runs SET created_at = 1 WHERE id = '{run}';
         UPDATE approvals SET created_at = 2 WHERE id = '{id}';
         UPDATE handoffs SET state = 'dismissed', ended = 'stopped', ended_at = 3;
         UPDATE tasks SET status = 'cancelled' WHERE title = 'Part'"
    ));
    let over = |run: &RunId| w.db.asked_work_of_run(run).unwrap().unwrap().over;
    assert_eq!(over(&run), Some(STOPPED));
    assert!(w.request(&run).is_err());
    assert_eq!(
        w.db.asked_work_of_task(&w.work).unwrap().unwrap().over,
        Some(STOPPED)
    );
    w.end(&run);
    let todo = TaskPatch {
        status: Some(TaskStatus::Todo),
        ..Default::default()
    };
    w.patch(&w.work, todo, None);
    let again = w.start(&w.work);
    // The guard stays, and nothing from before the stop comes back.
    assert_eq!(
        (w.of_run(&again), over(&again)),
        (vec![w.ada.clone()], None)
    );
    assert!(!w.claim(&id, &again));
    assert_eq!(w.usable(&again), None);
    let new = w.approved(&again);
    assert!(w.claim(&new, &again));
}

#[test]
fn a_new_try_is_another_generation() {
    let w = world();
    let run = w.start(&w.work);
    let id = w.approved(&run);
    let part = w.made(&run, &w.bo, &w.cy, Some(&w.work));
    w.end(&run);
    w.sql("UPDATE handoffs SET state = 'replaced', ended = 'failed', ended_at = 1");
    w.generation("h1", 2, &w.asking, &w.ada, &w.bo, &w.work);
    // The wake-up of the yes waited since before the new try, and belongs to it now.
    let again = w.start(&w.work);
    assert_eq!(
        w.db.run_cause(&again).unwrap().chain_id.as_deref(),
        Some("h1:2")
    );
    assert_eq!(w.db.asked_work_of_run(&again).unwrap().unwrap().over, None);
    assert!(!w.claim(&id, &again));
    let of_cy = w.start(&part);
    let left = w.db.asked_work_of_run(&of_cy).unwrap().unwrap();
    assert_eq!((left.generation, left.over), (1, Some(REPLACED)));
}

#[test]
fn work_nobody_can_name_sends_nothing() {
    let w = world();
    let run = w.start(&w.work);
    let id = w.approved(&run);
    let (waiting, _) = w
        .request(&w.start(&w.made(&run, &w.bo, &w.cy, None)))
        .unwrap();
    w.sql("DELETE FROM handoffs");
    assert!(w.db.asked_work_of_run(&run).is_err());
    assert!(w.db.asked_work_of_run(&RunId::new()).is_err());
    assert!(w.db.approval_refusal(&id, &run).is_err());
    assert!(w.db.claim_external_approval(&id, &w.bo, &run).is_err());
    assert!(w.request(&run).is_err());
    let yes = ApprovalDecision::Approved;
    assert!(
        w.db.decide_approval(&waiting, yes, None, "user", None)
            .is_err()
    );
    // The owner can still put it away.
    let no = w.decide(&waiting, ApprovalDecision::Rejected);
    assert_eq!(no.status, ApprovalStatus::Rejected);
}

#[test]
fn a_request_nobody_could_read_is_refused() {
    let w = world();
    let run = w.start(&w.work);
    let request = |size: usize| ExternalRequest {
        source_note_path: None,
        agent_id: w.bo.to_string(),
        connector_id: "mail".into(),
        connector_name: "Mail".into(),
        tool: "send".into(),
        exposed_name: "x_mail_send".into(),
        arguments: json!({"text": "a".repeat(size)}),
        arguments_digest: size.to_string(),
        arguments_summary: String::new(),
    };
    let ask = ApprovalRequest {
        kind: "external_action".into(),
        title: "Send it?".into(),
        details: String::new(),
        agent_id: w.bo.clone(),
        run_id: run,
        task_id: Some(w.work.clone()),
        actor: Actor::Agent(w.bo.clone()).to_string(),
    };
    let long =
        w.db.request_external_approval(&ask, &request(MAX_OUTSIDE_BYTES));
    assert!(matches!(long, Err(StoreError::Invalid(_))));
    assert!(w.db.request_external_approval(&ask, &request(1000)).is_ok());
}

#[test]
fn the_owners_own_scripts_are_asked_about_every_time() {
    let w = world();
    let mut agent = w.db.get_agent(&w.bo).unwrap();
    assert!(!always_asks(&agent));
    for adapter in [AdapterKind::Http, AdapterKind::Process] {
        agent.adapter = adapter;
        assert!(always_asks(&agent));
    }
}

/// Where edits go to a tracker by themselves, those of such work wait all the same.
#[test]
fn what_such_work_changes_waits_before_a_tracker_gets_it() {
    let w = world();
    w.sql("PRAGMA foreign_keys = OFF; PRAGMA ignore_check_constraints = ON;");
    let linked = |task: &TaskId| {
        w.sql(&format!(
            "INSERT INTO tracker_task_links
                 (id, integration_id, task_id, external_id, external_key, external_url,
                  external_container_id, external_status, external_updated_at, created_at,
                  updated_at)
             VALUES ('{task}', 'i', '{task}', '{task}', 'E-1', 'https://example.com', 'c', 'Todo',
                 1, 1, 1)"
        ));
    };
    let edit = |task: &TaskId, actor: &Actor| {
        w.sql(&format!(
            "DELETE FROM tracker_outbox;
             INSERT INTO tracker_outbox
                 (link_id, actor, from_status, status_version, requires_approval)
             VALUES ('{task}', '{actor}', 'todo', 1, 0)"
        ));
    };
    let waits = || -> (bool, Option<String>) {
        w.db.conn()
            .query_row(
                "SELECT requires_approval, chain_id FROM tracker_outbox",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap()
    };
    let bo = Actor::Agent(w.bo.clone());
    let chain = Some("h1:1".to_owned());
    linked(&w.work);
    edit(&w.work, &bo);
    assert_eq!(waits(), (true, chain.clone()));
    edit(&w.work, &Actor::User);
    assert_eq!(waits(), (false, None));

    // A run of such work changes an ordinary task, and an ordinary run does.
    let ordinary = w.owners(&w.dee, None);
    linked(&ordinary);
    let hold = |run: &RunId| {
        let mut conn = w.db.conn();
        let tx = conn.transaction().unwrap();
        hold_tracker_edits(&tx, run, &ordinary).unwrap();
        tx.commit().unwrap();
    };
    edit(&ordinary, &bo);
    hold(&w.asking);
    assert_eq!(waits(), (false, None));
    hold(&w.start(&w.work));
    assert_eq!(waits(), (true, chain));
    // A run nobody can find.
    edit(&ordinary, &bo);
    hold(&RunId::new());
    assert_eq!(waits(), (true, None));
    // What was written before somebody asked for the task, and was not sent yet.
    let later = w.owners(&w.cy, None);
    linked(&later);
    edit(&later, &Actor::Agent(w.cy.clone()));
    assert_eq!(waits(), (false, None));
    w.sql(&format!(
        "UPDATE task_causes SET chain_id = 'h1:1' WHERE task_id = '{later}'"
    ));
    assert!(waits().0);
}
