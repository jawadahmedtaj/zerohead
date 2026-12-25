use super::roots::{self, Start};
use crate::{Result, StoreError};
use rusqlite::{Connection, OptionalExtension, params};
use zerohead_core::{AgentId, RunId, TaskId, WakeReason, WakeupId, enum_str};

/// The input that asks for the summary a thread starts from. The thread's first reply waits for it,
/// so it goes before every other input of the thread.
pub(super) const START_KIND: &str = "starting_summary";

#[derive(Clone, Copy)]
pub(super) struct Input<'a> {
    pub start: Start<'a>,
    pub kind: &'static str,
    pub id: &'a str,
}

impl<'a> Input<'a> {
    pub fn new(start: Start<'a>, kind: &'static str, id: &'a str) -> Self {
        Self { start, kind, id }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Eligibility {
    /// A paused agent can have work waiting for it when it resumes.
    Live,
    /// Closing a blocker or the last child only wakes an active agent.
    ActiveOnly,
}

/// The partial unique index is on the marker, not the inputs. A second input
/// keeps its own authority even when there is no room for another marker.
pub(super) fn insert(
    conn: &Connection,
    agent_id: &AgentId,
    task_id: Option<&TaskId>,
    reason: WakeReason,
    now: i64,
    eligibility: Eligibility,
    input: Input<'_>,
) -> Result<bool> {
    let (wake, added) = marker(conn, agent_id, task_id, reason, now, eligibility)?;
    let Some(wake) = wake else { return Ok(false) };
    let mut line = input.start.resolve(conn, Some(agent_id), task_id, now)?;
    let mut purpose = "work";
    let summary = matches!(input.kind, "summary" | START_KIND);
    if let Some(t) = task_id {
        let (chat, id, generation, ended): (bool, Option<String>, Option<i64>, bool) = conn
            .query_row(
                "SELECT t.kind='chat',t.origin_chat_id,t.origin_chat_generation,
                     coalesce(t.origin_chat_epoch=0 OR t.origin_chat_epoch!=c.epoch,0)
                 FROM tasks t LEFT JOIN bot_chats c ON c.task_id=t.origin_chat_id WHERE t.id=?",
                [t.as_str()],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )?;
        let nobody = || -> Result<bool> {
            if added {
                conn.execute("DELETE FROM wakeups WHERE id=?", [&wake])?;
            }
            Ok(false)
        };
        if chat {
            purpose = "chat";
        }
        if summary {
            purpose = "summary";
        }
        if ended {
            // The owner stopped the conversation this task came from, or its work. Another task closing does
            // not start it again. A new instruction does.
            if matches!(reason, WakeReason::Unblocked | WakeReason::ChildrenDone) {
                return nobody();
            }
            conn.execute(
                "UPDATE tasks SET origin_chat_epoch=(SELECT epoch FROM bot_chats WHERE task_id=origin_chat_id)
                 WHERE id=?",
                [t.as_str()],
            )?;
        }
        if id.is_some() {
            // An indirect edge carries the cause's budget into the destination's
            // conversation. A retry or decision must still match its own generation.
            let retry = matches!(input.kind, "fallback" | "retry");
            let indirect = line.chat != id
                || matches!(
                    reason,
                    WakeReason::Assignment
                        | WakeReason::Unblocked
                        | WakeReason::ChildrenDone
                        | WakeReason::Comment
                        | WakeReason::Manual
                );
            if line.chat.is_some()
                && (retry || !indirect)
                && (line.chat != id || line.generation != generation)
            {
                // The bot was told to forget what it asked for. The decision is kept.
                if input.kind == "approval" {
                    return nobody();
                }
                return Err(StoreError::Conflict("Conversation changed.".into()));
            }
            line.chat = id;
            line.generation = generation;
        }
        line.chain = super::guard::chain_of_input(conn, t, reason, line.chain)?;
    }
    let owner = matches!(input.start, Start::Message(_) | Start::Again(..));
    let origin = match input.kind {
        "intro" | "report" | "occurrence" | "approval" | "retry" | "fallback" | "summary"
        | START_KIND => input.kind,
        _ if owner => "owner",
        _ if matches!(input.start, Start::Heartbeat(..)) => "occurrence",
        _ => &enum_str(&reason),
    };
    let class = if owner && purpose == "chat" {
        "owner_message"
    } else {
        "automatic"
    };
    let inserted=conn.execute(
        "INSERT INTO wake_causes(wakeup_id,root_id,origin,parent_run_id,source_kind,source_id,
            chain_id,origin_chat_id,origin_chat_generation,reason,purpose,rate_class,state,created_at)
         VALUES(?,?,?,?,?,?,?,?,?,?,?,?,'pending',?) ON CONFLICT DO NOTHING",
        params![wake,line.root,origin,line.parent,input.kind,input.id,line.chain,line.chat,
            line.generation,enum_str(&reason),purpose,class,now],
    )?;
    if inserted == 0 {
        if added {
            conn.execute("DELETE FROM wakeups WHERE id=?", [wake])?;
        }
        return Ok(false);
    }
    if input.kind == "fallback" {
        conn.execute(
            "UPDATE wake_causes SET attempted_fallbacks=(SELECT attempted_fallbacks FROM wakeups WHERE run_id=?1),
             purpose=(SELECT purpose FROM runs WHERE id=?1) WHERE source_kind='fallback' AND source_id=?1",
            [input.id],
        )?;
    }
    project(conn, &wake)?;
    match line.root.as_deref() {
        None => roots::hold(conn, None, &wake)?,
        Some(id)
            if conn.query_row(
                "SELECT bounded AND (held OR used>=allowed-1) FROM roots WHERE id=?",
                [id],
                |r| r.get(0),
            )? =>
        {
            roots::hold(conn, Some(id), &wake)?
        }
        _ => {}
    }
    if purpose == "chat"
        && let (Some(chat), Some(root)) = (task_id, &line.root)
    {
        super::chat_summaries::before_first_reply(conn, chat, root, now)?;
    }
    Ok(added)
}

fn marker(
    conn: &Connection,
    agent_id: &AgentId,
    task_id: Option<&TaskId>,
    reason: WakeReason,
    now: i64,
    eligibility: Eligibility,
) -> Result<(Option<String>, bool)> {
    let eligible: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM agents WHERE id=?1 AND archived_at IS NULL
            AND deleted_at IS NULL AND (?3 OR status='active'))
            AND NOT EXISTS (SELECT 1 FROM tasks WHERE id=?2 AND kind='personal')",
        params![
            agent_id.as_str(),
            task_id.map(TaskId::as_str),
            eligibility == Eligibility::Live
        ],
        |r| r.get(0),
    )?;
    if !eligible {
        return Ok((None, false));
    }
    let added = conn.execute(
        "INSERT INTO wakeups (id, agent_id, task_id, reason, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?5) ON CONFLICT DO NOTHING",
        params![
            WakeupId::new().as_str(),
            agent_id.as_str(),
            task_id.map(TaskId::as_str),
            enum_str(&reason),
            now,
        ],
    )?;
    let id = conn.query_row(
        "SELECT id FROM wakeups WHERE agent_id=? AND task_id IS ? AND status='pending'",
        params![agent_id.as_str(), task_id.map(TaskId::as_str)],
        |r| r.get(0),
    )?;
    Ok((Some(id), added == 1))
}

/// The marker mirrors the next input for scheduler planning. A changed head
/// invalidates an old plan even when two writes share a millisecond.
pub(super) fn project(db: &Connection, wake: &str) -> Result<()> {
    db.execute("UPDATE wakeups AS w SET (cause_id,root_id,origin,purpose,rate_class,parent_run_id,chain_id,reason,attempted_fallbacks,updated_at)=
        (SELECT c.id,c.root_id,c.origin,c.purpose,c.rate_class,c.parent_run_id,c.chain_id,c.reason,c.attempted_fallbacks,
            CASE WHEN w.cause_id IS NULL OR w.cause_id=c.id THEN w.updated_at ELSE max(w.updated_at+1,c.created_at) END
         FROM wake_causes c LEFT JOIN roots r ON r.id=c.root_id WHERE c.wakeup_id=w.id AND c.state='pending'
         ORDER BY r.id IS NULL, c.source_kind!='starting_summary', r.held OR (r.bounded AND r.used>=r.allowed-1),
            c.origin='owner' DESC, c.attempted_fallbacks!='[]',
            CASE WHEN c.origin='owner' THEN -c.id ELSE c.id END LIMIT 1)
        WHERE w.id=? AND w.status='pending'",[wake])?;
    Ok(())
}

/// Called after validating the head under IMMEDIATE. Only the newly pending
/// inputs count here: historical IDs copied from retries are for audit only.
pub(super) fn claim_inputs(
    tx: &rusqlite::Transaction<'_>,
    wake: &str,
    head_root: &str,
    bounded: bool,
    final_answer: bool,
    attempts: &str,
) -> Result<String> {
    tx.execute(
        "UPDATE wake_causes AS c SET state='claimed',attempted_fallbacks=?2
         FROM wakeups w JOIN wake_causes h ON h.id=w.cause_id, roots r
         WHERE w.id=?1 AND c.wakeup_id=w.id AND c.state='pending' AND c.root_id=r.id
           AND c.chain_id IS h.chain_id AND c.origin_chat_id IS h.origin_chat_id
           AND c.origin_chat_generation IS h.origin_chat_generation AND c.purpose=h.purpose
           AND (c.id=h.id OR (?4 AND c.root_id=h.root_id AND c.source_kind='entry')
                OR (r.bounded=?3 AND r.held=0 AND (
                r.bounded=0 OR (r.used<r.allowed-1 AND (
                    (h.origin='owner' AND c.origin='owner') OR
                    (h.origin!='owner' AND c.origin!='owner' AND c.root_id=h.root_id)
                ))
           )))",
        params![wake, attempts, bounded, final_answer],
    )?;
    // A bounded owner's newest message pays for the group. Ordinary inputs
    // share one launch, but none of their roots gets a free run.
    if bounded {
        tx.execute(
            "UPDATE roots SET used=used+1,revision=revision+1 WHERE id=?",
            [head_root],
        )?;
        return Ok(head_root.to_owned());
    }
    let inherited = tx.query_row(
        "SELECT r.id FROM wake_causes c JOIN roots r ON r.id=c.root_id
         WHERE c.wakeup_id=? AND c.state='claimed'
         ORDER BY r.used DESC,r.created_at,r.rowid LIMIT 1",
        [wake],
        |r| r.get(0),
    )?;
    tx.execute(
        "UPDATE roots SET used=used+1,revision=revision+1 WHERE id IN
         (SELECT root_id FROM wake_causes WHERE wakeup_id=? AND state='claimed')",
        [wake],
    )?;
    Ok(inherited)
}

/// Move the unclaimed partition before retiring the old marker. All of this
/// commits with the debit, so recovery cannot see a gap between markers.
pub(super) fn split(db: &Connection, w: &zerohead_core::Wakeup, now: i64) -> Result<()> {
    let pending: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM wake_causes WHERE wakeup_id=? AND state='pending')",
        [w.id.as_str()],
        |r| r.get(0),
    )?;
    if pending {
        let (id, _) = marker(
            db,
            &w.agent_id,
            w.task_id.as_ref(),
            w.reason,
            now,
            Eligibility::Live,
        )?;
        let id = id.ok_or_else(|| StoreError::Conflict("Wakeup target changed.".into()))?;
        db.execute(
            "UPDATE wake_causes SET wakeup_id=? WHERE wakeup_id=? AND state='pending'",
            params![id, w.id.as_str()],
        )?;
        project(db, &id)?;
    }
    Ok(())
}

pub(super) fn retry(db: &Connection, run: &RunId, now: i64) -> Result<bool> {
    if super::bot_chats::was_left_behind(db, run)? || super::handoffs::has_handed_off(db, run)? {
        return Ok(false);
    }
    let Some(w) = db
        .query_row(
            "SELECT * FROM wakeups WHERE run_id=? AND status='claimed'
             AND EXISTS(SELECT 1 FROM runs WHERE id=wakeups.run_id AND final_answer=0)",
            [run.as_str()],
            super::runs::wakeup_from_row,
        )
        .optional()?
    else {
        return Ok(false);
    };
    insert(
        db,
        &w.agent_id,
        w.task_id.as_ref(),
        w.reason,
        now,
        Eligibility::Live,
        Input::new(Start::Run(run), "fallback", run.as_str()),
    )?;
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM wake_causes WHERE source_kind='fallback' AND source_id=? AND state='pending')",
        [run.as_str()], |r|r.get(0),
    )?)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    use super::Eligibility::{ActiveOnly, Live};
    use super::*;
    use crate::company::tasks::tests::new_task;
    use crate::company::tests::{company_db, new_agent};
    use crate::company::{CompanyDb, MIGRATIONS};
    use crate::{RunFilter, RunFinish, RunTargetInfo, TaskPatch};
    use zerohead_core::{Actor, ApprovalDecision, ApprovalId, RunStatus, TaskStatus};
    use zerohead_core::{AgentStatus, TaskKind};

    fn finish(status: RunStatus) -> RunFinish {
        RunFinish {
            status,
            exit_code: None,
            error: None,
            result_text: None,
        }
    }

    fn head_root(db: &CompanyDb) -> String {
        db.conn()
            .query_row(
                "SELECT root_id FROM wakeups WHERE status='pending'",
                [],
                |r| r.get(0),
            )
            .unwrap()
    }

    fn claim(db: &CompanyDb) -> zerohead_core::Run {
        let wakes = db.ready_wakeups().unwrap();
        assert_eq!(wakes.len(), 1);
        db.claim_wakeup(&wakes[0]).unwrap().unwrap()
    }

    fn inputs(db: &CompanyDb, run: &RunId) -> i64 {
        db.conn()
            .query_row(
                "SELECT count(*) FROM run_causes WHERE run_id=?",
                [run.as_str()],
                |r| r.get(0),
            )
            .unwrap()
    }

    #[test]
    fn three_child_reports_and_run_now_share_one_ordinary_run() {
        let (_dir, db) = company_db();
        let lead = db.create_agent(new_agent("Ada", None)).unwrap();
        let task = db.create_task(new_task("Review", Some(&lead.id))).unwrap();
        db.request_owner_run(&lead.id, Some(&task.id)).unwrap();
        let mut roots = vec![head_root(&db)];
        for name in ["Bo", "Cy", "Dee"] {
            let child = db.create_agent(new_agent(name, Some(&lead.id))).unwrap();
            db.request_owner_run(&child.id, None).unwrap();
            let w = db
                .ready_wakeups()
                .unwrap()
                .into_iter()
                .find(|w| w.agent_id == child.id)
                .unwrap();
            let run = db.claim_wakeup(&w).unwrap().unwrap();
            roots.push(db.run_cause(&run.id).unwrap().root_id);
            db.add_comment_with_tool_activity(&task.id, &Actor::Agent(child.id), "Ready", &run.id)
                .unwrap();
            db.finish_run(&run.id, finish(RunStatus::Succeeded))
                .unwrap();
        }
        let run = claim(&db);
        assert_eq!(inputs(&db, &run.id), 4);
        assert_eq!(db.run_root(&roots[0]).unwrap().used, 1);
        for id in &roots[1..] {
            assert_eq!(db.run_root(id).unwrap().used, 2);
        }
        let cause = db.run_cause(&run.id).unwrap();
        assert_eq!(cause.root_id, roots[1], "oldest among the most used");
        assert_eq!(cause.origin, "manual");
        assert!(db.pending_wakeups().unwrap().is_empty());
    }

    #[test]
    fn fresh_input_resets_attempts_but_inherits_the_more_used_unbounded_root() {
        let (_dir, db) = company_db();
        let ada = db.create_agent(new_agent("Ada", None)).unwrap();
        let task = db
            .create_task_with_side_effects(new_task("Work", Some(&ada.id)))
            .unwrap();
        let target = RunTargetInfo {
            target_key: "primary".into(),
            effective_adapter: None,
            effective_model: None,
            effective_effort: None,
            fallback_index: None,
            fallback_reason: None,
            model_source: None,
        };
        let first = db
            .claim_wakeup_with_target(&db.ready_wakeups().unwrap()[0], Some(&target))
            .unwrap()
            .unwrap();
        let old = db.run_cause(&first.id).unwrap().root_id;
        db.finish_run_with_requeue(&first.id, finish(RunStatus::Failed), true)
            .unwrap();
        db.add_comment_with_side_effects(&task.id, &Actor::User, "Again")
            .unwrap();
        let fresh = head_root(&db);
        assert_ne!(old, fresh);
        let w = &db.ready_wakeups().unwrap()[0];
        assert!(w.attempted_fallbacks.is_empty());
        let merged = db
            .claim_wakeup_with_target(w, Some(&target))
            .unwrap()
            .unwrap();
        let cause = db.run_cause(&merged.id).unwrap();
        assert_eq!(cause.root_id, old);
        assert_eq!(cause.origin, "owner");
        assert_eq!(inputs(&db, &merged.id), 3, "including the original input");
        assert_eq!(db.run_root(&old).unwrap().used, 2);
        assert_eq!(db.run_root(&fresh).unwrap().used, 1);
        assert!(db.pending_wakeups().unwrap().is_empty());
    }

    #[test]
    fn three_automatic_inputs_share_one_bounded_debit_beside_ordinary_work() {
        let (_dir, db) = company_db();
        let ada = db.create_agent(new_agent("Ada", None)).unwrap();
        let bo = db.create_agent(new_agent("Bo", Some(&ada.id))).unwrap();
        db.request_owner_run(&bo.id, None).unwrap();
        let first = claim(&db);
        let id = db.run_cause(&first.id).unwrap().root_id;
        db.bound_run_root(&id).unwrap();
        let work = db.create_task(new_task("Check", Some(&ada.id))).unwrap();
        for text in ["a", "b", "c"] {
            db.add_comment_with_tool_activity(
                &work.id,
                &Actor::Agent(bo.id.clone()),
                text,
                &first.id,
            )
            .unwrap();
        }
        db.add_comment_with_side_effects(&work.id, &Actor::User, "New request")
            .unwrap();
        let owner = claim(&db);
        assert_ne!(db.run_cause(&owner.id).unwrap().root_id, id);
        assert_eq!(inputs(&db, &owner.id), 1);
        assert_eq!(db.run_root(&id).unwrap().used, 1);
        db.finish_run(&owner.id, finish(RunStatus::Succeeded))
            .unwrap();
        let automatic = claim(&db);
        assert_eq!(inputs(&db, &automatic.id), 3);
        assert_eq!(db.run_cause(&automatic.id).unwrap().root_id, id);
        assert_eq!(db.run_root(&id).unwrap().used, 2);
        assert!(db.pending_wakeups().unwrap().is_empty());
    }

    #[test]
    fn exhausted_work_and_its_decision_wait_beside_a_fresh_message() {
        let (_dir, db) = company_db();
        let ada = db.create_agent(new_agent("Ada", None)).unwrap();
        let task = db
            .create_task_with_side_effects(new_task("Work", Some(&ada.id)))
            .unwrap();
        let first = claim(&db);
        let root = db.run_cause(&first.id).unwrap().root_id;
        let decision = db
            .request_approval(&crate::ApprovalRequest {
                kind: "plan".into(),
                title: "Ship?".into(),
                details: String::new(),
                task_id: Some(task.id.clone()),
                agent_id: ada.id.clone(),
                run_id: first.id.clone(),
                actor: Actor::Agent(ada.id.clone()).to_string(),
            })
            .unwrap();
        db.finish_run(&first.id, finish(RunStatus::Succeeded))
            .unwrap();
        db.conn()
            .execute("UPDATE roots SET used=12 WHERE id=?", [&root])
            .unwrap();
        let held = db.bound_run_root(&root).unwrap();
        db.decide_approval(&decision.id, ApprovalDecision::Approved, None, "user", None)
            .unwrap();
        db.add_comment_with_side_effects(&task.id, &Actor::User, "New question")
            .unwrap();
        db.bound_run_root(&head_root(&db)).unwrap();
        let run = claim(&db);
        assert_eq!(inputs(&db, &run.id), 1);
        assert!(db.claimed_approval_notes(&run.id).unwrap().is_empty());
        db.finish_run(&run.id, finish(RunStatus::Succeeded))
            .unwrap();
        assert_eq!(db.run_root(&root).unwrap(), held);
        assert!(db.ready_wakeups().unwrap().is_empty());
        assert_eq!(head_root(&db), root);
        let extended = db.extend_run_root(&root, held.revision, "go").unwrap();
        let resumed = claim(&db);
        assert_eq!(
            db.extend_run_root(&root, held.revision, "go").unwrap(),
            extended
        );
        assert_eq!(
            db.claimed_approval_notes(&resumed.id).unwrap()[0].id,
            decision.id
        );
    }

    #[test]
    fn closing_a_blocker_across_threads_preserves_the_target_conversation() {
        let (_dir, db) = company_db();
        let ada = db.create_agent(new_agent("Ada", None)).unwrap();
        let bo = db.create_agent(new_agent("Bo", Some(&ada.id))).unwrap();
        let blocker = db.create_task(new_task("Blocker", Some(&bo.id))).unwrap();
        let mut work = new_task("Blocked", Some(&ada.id));
        work.blocked_by = vec![blocker.id.clone()];
        let task = db.create_task(work).unwrap();
        for (id, chat, generation) in [(&blocker.id, "X", 1), (&task.id, "Y", 3)] {
            db.conn()
                .execute(
                    "UPDATE tasks SET origin_chat_id=?,origin_chat_generation=? WHERE id=?",
                    params![chat, generation, id.as_str()],
                )
                .unwrap();
        }
        db.request_owner_run(&bo.id, Some(&blocker.id)).unwrap();
        let run = claim(&db);
        let source = db.run_cause(&run.id).unwrap();
        assert_eq!(source.origin_chat_id, Some(TaskId::from("X")));
        db.finish_and_settle(&run.id, finish(RunStatus::Succeeded), false)
            .unwrap();
        assert_eq!(db.get_task(&blocker.id).unwrap().status, TaskStatus::Done);
        let released = claim(&db);
        let cause = db.run_cause(&released.id).unwrap();
        assert_eq!(cause.root_id, source.root_id);
        assert_eq!(cause.origin_chat_id, Some(TaskId::from("Y")));
        assert_eq!(cause.origin_chat_generation, Some(3));
    }

    #[test]
    fn a_heartbeat_has_one_occurrence_and_descendants_keep_their_conversation() {
        let (_dir, db) = company_db();
        let ada = db.create_agent(new_agent("Ada", None)).unwrap();
        let bo = db.create_agent(new_agent("Bo", Some(&ada.id))).unwrap();
        db.conn()
            .execute(
                "UPDATE agents SET heartbeat_interval_s=60,heartbeat_set_at=10 WHERE id=?",
                [ada.id.as_str()],
            )
            .unwrap();
        db.heartbeat(&ada.id, 10, 70).unwrap();
        db.heartbeat(&ada.id, 10, 70).unwrap();
        let first = db
            .claim_wakeup(&db.pending_wakeups().unwrap()[0])
            .unwrap()
            .unwrap();
        let root = db.run_cause(&first.id).unwrap().root_id;
        assert_eq!(db.run_root(&root).unwrap().kind, "heartbeat");
        db.conn()
            .execute(
                "UPDATE runs SET origin_chat_id='thread',origin_chat_generation=7 WHERE id=?",
                [first.id.as_str()],
            )
            .unwrap();
        let mut task = new_task("work", Some(&bo.id));
        task.created_by = Actor::Agent(ada.id.clone());
        let child = db.create_task_with_tool_activity(task, &first.id).unwrap();
        db.finish_run(&first.id, finish(RunStatus::Succeeded))
            .unwrap();
        db.heartbeat(&ada.id, 10, 70).unwrap();
        let queue = db.pending_wakeups().unwrap();
        assert_eq!(queue.len(), 1);
        let second = db.claim_wakeup(&queue[0]).unwrap().unwrap();
        let cause = db.run_cause(&second.id).unwrap();
        assert_eq!(cause.root_id, root);
        assert_eq!(cause.origin_chat_id, Some(TaskId::from("thread")));
        assert_eq!(cause.origin_chat_generation, Some(7));
        db.finish_run(&second.id, finish(RunStatus::Succeeded))
            .unwrap();
        db.update_task_with_side_effects(
            &child.id,
            TaskPatch {
                assignee_agent_id: Some(Some(ada.id)),
                ..Default::default()
            },
            &Actor::User,
        )
        .unwrap();
        let third = db
            .claim_wakeup(&db.pending_wakeups().unwrap()[0])
            .unwrap()
            .unwrap();
        let cause = db.run_cause(&third.id).unwrap();
        assert_eq!(cause.origin_chat_id, Some(TaskId::from("thread")));
        assert_eq!(cause.origin_chat_generation, Some(7));
    }

    #[test]
    fn a_heartbeat_dropped_before_it_ran_is_asked_again() {
        let (_dir, db) = company_db();
        let ada = db.create_agent(new_agent("Ada", None)).unwrap();
        db.heartbeat(&ada.id, 10, 70).unwrap();
        assert!(db.pending_wakeups().unwrap().is_empty());
        db.conn()
            .execute(
                "UPDATE agents SET heartbeat_interval_s=60,heartbeat_set_at=10 WHERE id=?",
                [ada.id.as_str()],
            )
            .unwrap();
        db.heartbeat(&ada.id, 10, 70).unwrap();
        let root = head_root(&db);
        db.drop_wakeup(&db.pending_wakeups().unwrap()[0].id)
            .unwrap();
        for _ in 0..2 {
            db.heartbeat(&ada.id, 10, 70).unwrap();
        }
        let run = claim(&db);
        assert_eq!(inputs(&db, &run.id), 1);
        assert_eq!(db.run_cause(&run.id).unwrap().root_id, root);
        assert_eq!(db.run_root(&root).unwrap().used, 1);
        db.finish_run(&run.id, finish(RunStatus::Succeeded))
            .unwrap();
        db.heartbeat(&ada.id, 10, 70).unwrap();
        assert!(db.pending_wakeups().unwrap().is_empty());
    }

    #[test]
    fn competing_connections_charge_once_and_recovery_never_replays_a_claim() {
        let (dir, db) = company_db();
        let ada = db.create_agent(new_agent("Ada", None)).unwrap();
        db.add_wakeup(&ada.id, None, WakeReason::Manual).unwrap();
        let w = db.pending_wakeups().unwrap().remove(0);
        let other = CompanyDb::open(dir.path()).unwrap();
        let barrier = std::sync::Barrier::new(2);
        let attempt = |db: &CompanyDb| {
            barrier.wait();
            db.claim_wakeup(&w).unwrap()
        };
        let claims = std::thread::scope(|s| {
            let second = s.spawn(|| attempt(&other));
            [attempt(&db), second.join().unwrap()]
        });
        let runs = claims.into_iter().flatten().collect::<Vec<_>>();
        assert_eq!(runs.len(), 1);
        let id = db.run_cause(&runs[0].id).unwrap().root_id;
        assert_eq!(db.run_root(&id).unwrap().used, 1);
        assert_eq!(other.fail_orphaned_runs().unwrap().len(), 1);
        assert!(db.fail_orphaned_runs().unwrap().is_empty());
        assert!(db.claim_wakeup(&w).unwrap().is_none());
        assert_eq!(db.run_root(&id).unwrap().used, 1);
    }

    #[test]
    fn messages_outrank_but_never_swallow_automatic_work_or_its_attempts() {
        let (dir, db) = company_db();
        let mut ada = new_agent("Ada", None);
        ada.independent = true;
        let ada = db.create_agent(ada).unwrap();
        let (chat, _) = db.create_chat_thread(&ada.id, "one", None).unwrap();
        let wake = db.pending_wakeups().unwrap().remove(0);
        let first = db
            .claim_wakeup_with_target(
                &wake,
                Some(&RunTargetInfo {
                    target_key: "primary".into(),
                    effective_adapter: None,
                    effective_model: None,
                    effective_effort: None,
                    fallback_index: None,
                    fallback_reason: None,
                    model_source: None,
                }),
            )
            .unwrap()
            .unwrap();
        let first_root = db.run_cause(&first.id).unwrap().root_id;
        db.bound_run_root(&first_root).unwrap();
        db.send_chat_message(&chat.id, "two").unwrap();
        db.bound_run_root(&head_root(&db)).unwrap();
        let stale = db.pending_wakeups().unwrap().remove(0);
        db.finish_run_with_requeue(&first.id, finish(RunStatus::Failed), true)
            .unwrap();
        let (_, last) = db.send_chat_message(&chat.id, "three").unwrap();
        db.bound_run_root(&head_root(&db)).unwrap();
        assert!(db.claim_wakeup(&stale).unwrap().is_none());
        let wake = db.pending_wakeups().unwrap().remove(0);
        assert!(wake.attempted_fallbacks.is_empty());
        let merged = db.claim_wakeup(&wake).unwrap().unwrap();
        let cause = db.run_cause(&merged.id).unwrap();
        assert_eq!(cause.rate_class, "owner_message");
        assert_ne!(cause.root_id, first_root);
        assert_eq!(
            db.conn()
                .query_row(
                    "SELECT source_key FROM roots WHERE id=?",
                    [&cause.root_id],
                    |r| r.get::<_, String>(0)
                )
                .unwrap(),
            last.id.as_str()
        );
        assert_eq!(
            db.conn()
                .query_row(
                    "SELECT count(*) FROM run_causes WHERE run_id=?",
                    [merged.id.as_str()],
                    |r| r.get::<_, i64>(0)
                )
                .unwrap(),
            2
        );
        drop(db);
        let db = CompanyDb::open(dir.path()).unwrap();
        assert_eq!(db.fail_orphaned_runs().unwrap().len(), 1);
        let remaining = db.pending_wakeups().unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].attempted_fallbacks, ["primary"]);
        let retry = db.claim_wakeup(&remaining[0]).unwrap().unwrap();
        let cause = db.run_cause(&retry.id).unwrap();
        assert_eq!(cause.root_id, first_root);
        assert_eq!(cause.parent_run_id, Some(first.id));
        assert_eq!(cause.rate_class, "automatic");
        assert_eq!(db.run_root(&first_root).unwrap().used, 2);
        assert!(db.pending_wakeups().unwrap().is_empty());
    }

    #[test]
    fn an_unknown_start_waits_visibly_even_after_restart() {
        let (dir, db) = company_db();
        let ada = db.create_agent(new_agent("Ada", None)).unwrap();
        let task = db.create_task(new_task("check", Some(&ada.id))).unwrap();
        db.add_comment_with_tool_activity(
            &task.id,
            &Actor::Agent(AgentId::new()),
            "check",
            &RunId::new(),
        )
        .unwrap();
        let w = db.pending_wakeups().unwrap().remove(0);
        assert!(db.claim_wakeup(&w).unwrap().is_none());
        drop(db);
        let db = CompanyDb::open(dir.path()).unwrap();
        db.fail_orphaned_runs().unwrap();
        assert!(db.claim_wakeup(&w).unwrap().is_none());
        assert_eq!(db.pending_wakeups().unwrap(), [w]);
        assert_eq!(
            db.conn()
                .query_row(
                    "SELECT count(*) FROM inbox_items WHERE cause_key LIKE 'unknown_start:%'",
                    [],
                    |r| r.get::<_, i64>(0)
                )
                .unwrap(),
            1
        );
        assert!(db.list_runs(&RunFilter::default(), 10).unwrap().is_empty());
    }

    #[test]
    fn a_filled_42_upgrades_once_without_replaying_work() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("company.sqlite");
        let old = crate::db::open(&path, &MIGRATIONS[..42]).unwrap();
        old.execute_batch(include_str!("../../tests/run_roots_0042.sql"))
            .unwrap();
        drop(old);
        let db = CompanyDb::open(dir.path()).unwrap();
        let before = db.pending_wakeups().unwrap();
        assert_eq!(before.len(), 1);
        let root = db.run_cause(&RunId::from("old")).unwrap().root_id;
        assert_eq!(db.run_root(&root).unwrap().kind, "legacy");
        assert_eq!(db.fail_orphaned_runs().unwrap().len(), 2);
        drop(db);
        assert!(crate::db::open(&path, &MIGRATIONS[..42]).is_err());
        let db = CompanyDb::open(dir.path()).unwrap();
        assert_eq!(db.pending_wakeups().unwrap(), before);
        assert!(db.fail_orphaned_runs().unwrap().is_empty());
        assert_eq!(db.list_runs(&RunFilter::default(), 10).unwrap().len(), 3);
        let pending = db.claim_wakeup(&before[0]).unwrap().unwrap();
        assert_eq!(db.run_cause(&pending.id).unwrap().origin, "legacy");
        db.decide_approval(
            &ApprovalId::from("ask"),
            ApprovalDecision::Approved,
            None,
            "user",
            None,
        )
        .unwrap();
        let decision = db
            .claim_wakeup(&db.pending_wakeups().unwrap()[0])
            .unwrap()
            .unwrap();
        assert_eq!(db.run_cause(&decision.id).unwrap().root_id, root);
        db.finish_run(&decision.id, finish(RunStatus::Succeeded))
            .unwrap();
        db.update_task_with_side_effects(
            &TaskId::from("child"),
            TaskPatch {
                status: Some(TaskStatus::Done),
                ..Default::default()
            },
            &Actor::User,
        )
        .unwrap();
        let released = db
            .claim_wakeup(&db.pending_wakeups().unwrap()[0])
            .unwrap()
            .unwrap();
        assert_eq!(
            db.run_root(&db.run_cause(&released.id).unwrap().root_id)
                .unwrap()
                .kind,
            "legacy"
        );
    }

    #[test]
    fn insertion_checks_eligibility_and_rolls_back_with_the_caller() {
        let (_dir, db) = company_db();
        let active = db.create_agent(new_agent("Active", None)).unwrap();
        let paused = db.create_agent(new_agent("Paused", None)).unwrap();
        db.set_agent_status(&paused.id, AgentStatus::Paused)
            .unwrap();
        let archived = db.create_agent(new_agent("Archived", None)).unwrap();
        db.archive_agent(&archived.id).unwrap();
        let deleted = db.create_agent(new_agent("Deleted", None)).unwrap();
        db.archive_agent(&deleted.id).unwrap();
        db.delete_agent(&deleted.id).unwrap();
        let task = db.create_task(new_task("Work", Some(&active.id))).unwrap();
        let mut personal = new_task("Reminder", None);
        personal.kind = TaskKind::Personal;
        let personal = db.create_task(personal).unwrap();

        for (agent, task_id, live, active_only) in [
            (&active, None, true, true),
            (&active, Some(&task.id), true, true),
            (&paused, Some(&task.id), true, false),
            (&archived, Some(&task.id), false, false),
            (&deleted, Some(&task.id), false, false),
            (&active, Some(&personal.id), false, false),
        ] {
            for (eligibility, expected) in [(Live, live), (ActiveOnly, active_only)] {
                let reason = if task_id.is_none() {
                    WakeReason::Schedule
                } else {
                    WakeReason::Assignment
                };
                let enqueue = |reason, now| {
                    insert(
                        &db.conn(),
                        &agent.id,
                        task_id,
                        reason,
                        now,
                        eligibility,
                        Input::new(Start::Instruction, "test", "input"),
                    )
                    .unwrap()
                };
                assert_eq!(
                    enqueue(reason, 42),
                    expected,
                    "{} {task_id:?} {eligibility:?}",
                    agent.name
                );
                assert!(!enqueue(WakeReason::Manual, 43));
                let pending = db.pending_wakeups().unwrap();
                assert_eq!(pending.len(), usize::from(expected));
                if let [wake] = pending.as_slice() {
                    assert_eq!(wake.agent_id, agent.id);
                    assert_eq!(wake.task_id.as_ref(), task_id);
                    assert_eq!(wake.reason, reason);
                    assert_eq!((wake.created_at, wake.updated_at), (42, 42));
                    db.drop_wakeup(&wake.id).unwrap();
                }
            }
        }

        let mut conn = db.conn();
        let tx = conn.transaction().unwrap();
        assert!(
            insert(
                &tx,
                &active.id,
                None,
                WakeReason::Manual,
                44,
                Live,
                Input::new(Start::Instruction, "test", "input")
            )
            .unwrap()
        );
        tx.rollback().unwrap();
        drop(conn);
        assert!(db.pending_wakeups().unwrap().is_empty());
    }

    #[test]
    fn only_one_wakeup_insert_in_the_workspace() {
        fn collect(dir: &Path, writers: &mut Vec<PathBuf>) {
            for entry in fs::read_dir(dir).unwrap() {
                let entry = entry.unwrap();
                let path = entry.path();
                if entry.file_type().unwrap().is_dir() {
                    if entry.file_name() != "tests" {
                        collect(&path, writers);
                    }
                } else if matches!(
                    path.extension().and_then(|s| s.to_str()),
                    Some("rs" | "sql")
                ) {
                    let source = fs::read_to_string(&path).unwrap().to_ascii_lowercase();
                    if !source.contains("wakeups") {
                        continue;
                    }
                    // Match the target even with INSERT OR IGNORE, quotes or line breaks.
                    let mut words = source
                        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                        .filter(|s| !s.is_empty())
                        .peekable();
                    while let Some(word) = words.next() {
                        if word == "into" && words.peek() == Some(&"wakeups") {
                            writers.push(path.clone());
                        }
                    }
                }
            }
        }

        let store = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut writers = Vec::new();
        collect(store.parent().unwrap(), &mut writers);
        assert_eq!(writers, [store.join("src/company/wakeups.rs")]);
    }
}
