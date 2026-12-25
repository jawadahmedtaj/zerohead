//! Wakeups and runs.

use rusqlite::{Connection, OptionalExtension, Row, ToSql, TransactionBehavior, params};
use zerohead_core::model::ModelSource;
use zerohead_core::{
    AdapterKind, AgentId, FallbackReason, Purpose, Run, RunId, RunStatus, TaskId, WakeReason,
    Wakeup, WakeupId, enum_str, now_ms, parse_enum,
};

use super::CompanyDb;
use super::roots::{self, Start};
use super::run_lanes::{self, Admission, Admitted};
use super::tasks::checkout;
use super::wakeups::{self, Eligibility, Input};
use crate::db::{bad_value, get_enum, get_id, get_opt_id};
use crate::{Result, StoreError};

/// Target metadata recorded on a claimed run (`plan/32`, extended in `plan/49`).
#[derive(Debug, Clone)]
pub struct RunTargetInfo {
    /// Canonical identity key for this target (e.g. `"claude_code:claude-opus-4-6"`).
    pub target_key: String,
    pub effective_adapter: Option<AdapterKind>,
    pub effective_model: Option<String>,
    pub effective_effort: Option<String>,
    pub fallback_reason: Option<FallbackReason>,
    /// 1-based index in the fallback chain (`None` for primary).
    pub fallback_index: Option<i64>,
    /// Where the model came from: the agent's own setting, a task override, or the fallback chain
    /// (`plan/49`).
    pub model_source: Option<ModelSource>,
}

/// Which runs `list_runs` returns. Empty means all of them.
#[derive(Debug, Clone, Default)]
pub struct RunFilter {
    pub agent_id: Option<AgentId>,
    pub task_id: Option<TaskId>,
    /// Only failed runs the owner has not opened yet: the ones that need them.
    pub unseen_failed: bool,
    /// Only runs in this status. Left out, every status.
    pub status: Option<RunStatus>,
}

/// How a run ended.
#[derive(Debug, Clone)]
pub struct RunFinish {
    pub status: RunStatus,
    pub exit_code: Option<i32>,
    pub error: Option<String>,
    pub result_text: Option<String>,
}

/// An agent process recorded on a run that a crash may have left alive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedProcess {
    pub run_id: RunId,
    pub pid: u32,
    /// Decimal process start time. Empty when the row has a pid and no start time.
    pub started_at: String,
}

/// A sandbox runtime (e.g. Docker container ID) recorded on a run for crash recovery (`plan/34`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedRuntime {
    pub run_id: RunId,
    pub kind: String,
    pub handle: String,
}

/// Whether the next input of the wakeup `w` is a result, and its start has only the one run left
/// that is kept for the final answer.
pub(super) const FINAL_ANSWER: &str = "EXISTS (SELECT 1 FROM wake_causes c
    JOIN roots r ON r.id = c.root_id WHERE c.id = w.cause_id AND c.source_kind = 'entry'
        AND c.purpose = 'chat' AND r.bounded = 1 AND r.used = r.allowed - 1
        AND r.return_task_id = w.task_id)";

impl CompanyDb {
    // Wakeups

    /// Seed a task edge or owner press in fixtures. Scheduler and tool requests
    /// have dedicated writers and must supply the actual occurrence or run.
    #[doc(hidden)]
    pub fn add_wakeup(
        &self,
        agent_id: &AgentId,
        task_id: Option<&TaskId>,
        reason: WakeReason,
    ) -> Result<bool> {
        let start = match reason {
            WakeReason::Manual => return self.request_owner_run(agent_id, task_id),
            WakeReason::Assignment
            | WakeReason::Comment
            | WakeReason::Reopened
            | WakeReason::Unblocked
            | WakeReason::ChildrenDone => task_id.map_or(Start::Unknown, Start::TaskEdge),
            WakeReason::Approval | WakeReason::Schedule => Start::Unknown,
        };
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let added = wakeups::insert(
            &tx,
            agent_id,
            task_id,
            reason,
            now_ms(),
            Eligibility::Live,
            Input::new(start, "edge", WakeupId::new().as_str()),
        )?;
        tx.commit()?;
        Ok(added)
    }

    pub fn request_owner_run(&self, agent_id: &AgentId, task_id: Option<&TaskId>) -> Result<bool> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let added = wakeups::insert(
            &tx,
            agent_id,
            task_id,
            WakeReason::Manual,
            now_ms(),
            Eligibility::Live,
            Input::new(Start::Instruction, "request", WakeupId::new().as_str()),
        )?;
        tx.commit()?;
        Ok(added)
    }

    pub fn heartbeat(&self, agent: &AgentId, version: i64, due: i64) -> Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !tx
            .prepare(
                "SELECT 1 FROM agents WHERE id=? AND heartbeat_interval_s>0 AND heartbeat_set_at=?",
            )?
            .exists(params![agent.as_str(), version])?
        {
            return Ok(());
        }
        // A delayed heartbeat is one occurrence, however often the scheduler checks it. One
        // that was dropped before it ran (its agent tool was connected late, say) is asked
        // again: nothing else would ever move its due time.
        let asked: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM wake_causes c JOIN roots r ON r.id=c.root_id
             WHERE r.kind='heartbeat' AND r.source_key=? AND c.state!='cancelled')",
            [format!("{agent}:{version}:{due}")],
            |r| r.get(0),
        )?;
        if !asked {
            wakeups::insert(
                &tx,
                agent,
                None,
                WakeReason::Schedule,
                now_ms(),
                Eligibility::ActiveOnly,
                Input::new(
                    Start::Heartbeat(version, due),
                    "heartbeat",
                    WakeupId::new().as_str(),
                ),
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn request_run_by(
        &self,
        caller: &AgentId,
        run: &RunId,
        agent_id: &AgentId,
        task_id: Option<&TaskId>,
    ) -> Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let reach = super::teams::full_control_reach(&tx, caller)?;
        super::teams::require_subordinate(&reach, agent_id)?;
        if let Some(task_id) = task_id {
            let task = super::tasks::get_task(&tx, task_id)?;
            if task.kind == zerohead_core::TaskKind::Personal
                || task.assignee_agent_id.as_ref() != Some(agent_id)
            {
                return Err(StoreError::Invalid(format!(
                    "task #{} is not assigned to {agent_id}",
                    task.number
                )));
            }
        }
        super::asks::check_program(&tx, run, agent_id, task_id)?;
        let now = now_ms();
        super::tasks::insert_wakeup(
            &tx,
            agent_id,
            task_id,
            WakeReason::Manual,
            now,
            Input::new(Start::Run(run), "manual", WakeupId::new().as_str()),
        )?;
        super::tasks::insert_activity(
            &tx,
            &zerohead_core::Actor::Agent(caller.clone()),
            "agent.run_requested",
            "agent",
            agent_id.as_str(),
            serde_json::json!({"task_id": task_id}),
            now,
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Delivers cancellation while authorization is held. The callback must not use this DB.
    pub fn cancel_run_by<E: From<StoreError>>(
        &self,
        caller: &AgentId,
        run_id: &RunId,
        cancel: impl FnOnce(&Run) -> std::result::Result<(), E>,
    ) -> std::result::Result<(), E> {
        let mut conn = self.conn();
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(StoreError::from)?;
        let run = get_run(&tx, run_id)?;
        let reach = super::teams::full_control_reach(&tx, caller)?;
        super::teams::require_subordinate(&reach, &run.agent_id)?;
        cancel(&run)
    }

    /// Pending wakeups, oldest first.
    pub fn pending_wakeups(&self) -> Result<Vec<Wakeup>> {
        let conn = self.conn();
        let mut statement =
            conn.prepare("SELECT * FROM wakeups WHERE status = 'pending' ORDER BY id")?;
        let wakeups = statement.query_map([], wakeup_from_row)?;
        Ok(wakeups.collect::<rusqlite::Result<_>>()?)
    }

    /// Held inputs stay queued without repeatedly planning a target or writing
    /// a notice. A hold or extension reselects the head of every affected marker.
    pub fn ready_wakeups(&self) -> Result<Vec<Wakeup>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT w.* FROM wakeups w JOIN roots r ON r.id=w.root_id
             WHERE w.status='pending' AND r.held=0 ORDER BY w.id",
        )?;
        Ok(stmt
            .query_map([], wakeup_from_row)?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn get_wakeup(&self, id: &WakeupId) -> Result<Wakeup> {
        self.conn()
            .query_row(
                "SELECT * FROM wakeups WHERE id = ?1",
                [id.as_str()],
                wakeup_from_row,
            )
            .optional()?
            .ok_or_else(|| StoreError::NotFound(format!("wakeup {id}")))
    }

    /// Marks a pending wakeup done without running anything.
    pub fn drop_wakeup(&self, id: &WakeupId) -> Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let now = now_ms();
        let task: Option<Option<TaskId>> = tx
            .query_row(
                "UPDATE wakeups SET status = 'done', updated_at = ?2
                 WHERE id = ?1 AND status='pending' RETURNING task_id",
                params![id.as_str(), now],
                |row| get_opt_id(row, "task_id"),
            )
            .optional()?;
        if let Some(Some(task)) = task {
            super::handoffs::settle(&tx, &task, now)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Marks an exhausted handed-off wakeup done and runs the deferred failed-run Inbox and
    /// chat-timestamp recording for its latest run, returning that run so the engine can post
    /// the failure comment. A legacy retry has no recorded predecessor.
    pub fn finalize_exhausted_wakeup(&self, wakeup: &Wakeup) -> Result<Option<Run>> {
        let now = now_ms();
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let id = wakeup.id.as_str();
        let Some((cause, last_run_id)) = tx
            .query_row(
                "SELECT cause_id,parent_run_id FROM wakeups WHERE id=? AND status='pending'
             AND updated_at=? AND attempted_fallbacks!='[]'",
                params![id, wakeup.updated_at],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<String>>(1)?)),
            )
            .optional()?
        else {
            return Ok(None);
        };
        tx.execute("UPDATE wake_causes SET state='done' WHERE id=?", [cause])?;
        tx.execute("UPDATE wakeups SET status='claimed' WHERE id=?", [id])?;
        wakeups::split(&tx, wakeup, now)?;
        tx.execute(
            "UPDATE wakeups SET status='done',updated_at=? WHERE id=?",
            params![now, id],
        )?;
        if let Some(task) = &wakeup.task_id {
            Self::release_ask(&tx, task, &wakeup.agent_id, now)?;
        }
        let last_run = match last_run_id {
            Some(rid) => {
                let run = get_run(&tx, &RunId::from(rid))?;
                if let Some(tid) = &run.task_id {
                    tx.execute(
                        "UPDATE tasks SET last_message_at = ?2, updated_at = ?2
                         WHERE id = ?1 AND kind = 'chat'",
                        params![tid.as_str(), now],
                    )?;
                }
                super::inbox::record_failed_run_inbox(&tx, &run, now)?;
                super::inbox::sync_blocked_task_after_run(&tx, &run, now)?;
                Some(run)
            }
            None => None,
        };
        if let Some(task) = &wakeup.task_id {
            super::handoffs::settle(&tx, task, now)?;
        }
        tx.commit()?;
        Ok(last_run)
    }

    /// Turns a pending wakeup into a queued run, in one transaction: checks the wakeup's task out
    /// for the new run, creates the run and marks the wakeup claimed. Returns `None`, changing
    /// nothing, when another run has the task checked out or the wakeup is no longer pending.
    pub fn claim_wakeup(&self, wakeup: &Wakeup) -> Result<Option<Run>> {
        self.claim_wakeup_with_target(wakeup, None)
    }

    /// Same as [`Self::claim_wakeup`], additionally recording effective fallback target details on
    /// the run and appending `target_index` to `wakeups.attempted_fallbacks` (`plan/32`).
    pub fn claim_wakeup_with_target(
        &self,
        wakeup: &Wakeup,
        target: Option<&RunTargetInfo>,
    ) -> Result<Option<Run>> {
        Ok(self
            .admit(wakeup, target, false, None, None)?
            .map(|admitted| admitted.run))
    }

    /// Admits a run for the scheduler. Everything the scheduler looked at before is checked again
    /// here, in the transaction that writes the run, so two lanes cannot both take the last slot
    /// in an hour, the last run of a start or the last room in a budget.
    pub fn admit_run(
        &self,
        wakeup: &Wakeup,
        target: &RunTargetInfo,
        admission: &Admission<'_>,
    ) -> Result<Option<Admitted>> {
        self.admit(wakeup, Some(target), false, Some(admission), None)
    }

    /// As [`Self::admit_run`], for the last run of a start ([`Self::ready_final_answers`]). It may
    /// answer and starts nothing.
    pub fn admit_final_answer(
        &self,
        wakeup: &Wakeup,
        target: &RunTargetInfo,
        admission: &Admission<'_>,
    ) -> Result<Option<Admitted>> {
        self.admit(wakeup, Some(target), true, Some(admission), None)
    }

    /// Results that returned to the conversation the owner wrote in, when their start has one run
    /// left. That run is kept for telling him what came out.
    pub fn ready_final_answers(&self) -> Result<Vec<Wakeup>> {
        let conn = self.conn();
        let mut statement = conn.prepare(&format!(
            "SELECT w.* FROM wakeups w WHERE w.status = 'pending' AND {FINAL_ANSWER} ORDER BY w.id"
        ))?;
        let wakeups = statement.query_map([], wakeup_from_row)?;
        Ok(wakeups.collect::<rusqlite::Result<_>>()?)
    }

    /// The same without a clock or a target, for tests.
    pub fn claim_final_answer(&self, wakeup: &Wakeup) -> Result<Option<Run>> {
        Ok(self
            .admit(wakeup, None, true, None, None)?
            .map(|admitted| admitted.run))
    }

    /// Reject a stale tool selection, including a fallback selected for the previous tool.
    pub fn admit_chat(
        &self,
        wakeup: &Wakeup,
        target: &RunTargetInfo,
        admission: &Admission<'_>,
        final_answer: bool,
        tool: AdapterKind,
        task: &zerohead_core::Task,
    ) -> Result<Option<Admitted>> {
        self.admit(
            wakeup,
            Some(target),
            final_answer,
            Some(admission),
            Some((tool, task)),
        )
    }

    fn admit(
        &self,
        wakeup: &Wakeup,
        target: Option<&RunTargetInfo>,
        final_answer: bool,
        admission: Option<&Admission<'_>>,
        chat: Option<(AdapterKind, &zerohead_core::Task)>,
    ) -> Result<Option<Admitted>> {
        let run_id = RunId::new();
        let now = now_ms();
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let wid = wakeup.id.as_str();
        let current=tx.query_row(
            "SELECT w.* FROM wakeups w JOIN agents a ON a.id=w.agent_id
            LEFT JOIN tasks t ON t.id=w.task_id WHERE w.id=? AND w.status='pending'
            AND a.status='active' AND a.archived_at IS NULL AND a.deleted_at IS NULL
            AND (w.task_id IS NULL OR (t.status NOT IN ('done','cancelled') AND t.kind!='personal'
                AND (t.assignee_agent_id=a.id OR (t.assignee_team_id IS NOT NULL AND t.asked_agent_id=a.id))))",
            [wid],wakeup_from_row,
        ).optional()?;
        if let Some((tool, task)) = chat {
            // Without a row it is an old conversation with a script or a web service.
            let options = super::bot_chats::chat_opt(&tx, &task.id)?;
            if options
                .as_ref()
                .is_some_and(|chat| chat.deleted_at.is_some())
            {
                return Ok(None);
            }
            let agent = super::get_working_agent_in(&tx, &wakeup.agent_id)?;
            let fresh = super::tasks::get_task(&tx, &task.id)?;
            let own = options.and_then(|chat| chat.adapter_override);
            if own.unwrap_or(agent.adapter) != tool
                || task.model_override != fresh.model_override
                || task.effort_override != fresh.effort_override
            {
                return Ok(None);
            }
        }
        if current.as_ref() != Some(wakeup) {
            return Ok(None);
        }
        if super::asks::hold_program(&tx, wid, &wakeup.agent_id, wakeup.task_id.as_ref(), now)? {
            tx.commit()?;
            return Ok(None);
        }
        let Some(input) = run_lanes::waiting_input(&tx, wid)? else {
            return Ok(None);
        };
        let folder = admission.and_then(|admission| admission.shared_folder);
        if run_lanes::lane_block(&tx, &wakeup.agent_id, &input, folder)?.is_some() {
            return Ok(None);
        }
        if let Some(admission) = admission
            && !admission.allows(&tx, self.ledger.as_ref(), &wakeup.agent_id, &input)?
        {
            return Ok(None);
        }
        if let Some(task) = &wakeup.task_id
            && let Some(team) = super::tasks::get_task(&tx, task)?.assignee_team_id
            && super::teams::agent_to_ask(&tx, &team)?.as_ref() != Some(&wakeup.agent_id)
        {
            return Ok(None);
        }
        let head = tx.query_row(
            "SELECT r.id,r.bounded,r.held,r.used,r.allowed,c.purpose FROM wakeups w JOIN wake_causes c ON c.id=w.cause_id AND c.wakeup_id=w.id
            JOIN roots r ON r.id=c.root_id AND r.id=w.root_id WHERE w.id=? AND c.state='pending'
            AND c.attempted_fallbacks=w.attempted_fallbacks AND c.origin=w.origin AND c.purpose=w.purpose
            AND c.rate_class=w.rate_class AND c.parent_run_id IS w.parent_run_id AND c.chain_id IS w.chain_id
            AND (c.origin_chat_id IS NULL)=(c.origin_chat_generation IS NULL)
            AND NOT EXISTS(SELECT 1 FROM tasks t WHERE t.id=w.task_id AND t.origin_chat_id IS NOT NULL
                AND (t.origin_chat_id IS NOT c.origin_chat_id OR t.origin_chat_generation IS NOT c.origin_chat_generation))",
            [wid],|r|Ok((r.get::<_,String>(0)?,r.get::<_,bool>(1)?,r.get::<_,bool>(2)?,r.get::<_,i64>(3)?,r.get::<_,i64>(4)?,r.get::<_,String>(5)?)),
        ).optional()?;
        let Some((head_root, bounded, held, used, allowed, purpose)) = head else {
            roots::hold(&tx, None, wid)?;
            tx.commit()?;
            return Ok(None);
        };
        if final_answer && (!bounded || used != allowed - 1) {
            return Ok(None);
        }
        if !final_answer && (held || (bounded && used >= allowed - 1)) {
            roots::hold(&tx, Some(&head_root), wid)?;
            tx.commit()?;
            return Ok(None);
        }
        if let Some(task_id) = &wakeup.task_id
            && !checkout(&tx, task_id, &run_id)?
        {
            return Ok(None);
        }
        let mut attempted = wakeup.attempted_fallbacks.clone();
        if let Some(info) = target {
            if attempted.contains(&info.target_key) {
                return Ok(None);
            }
            attempted.push(info.target_key.clone());
        }
        let attempted_json =
            serde_json::to_string(&attempted).map_err(|e| StoreError::Conflict(e.to_string()))?;
        let root_id =
            wakeups::claim_inputs(&tx, wid, &head_root, bounded, final_answer, &attempted_json)?;
        let eff_adapter = target
            .and_then(|t| t.effective_adapter)
            .map(|a| enum_str(&a));
        let eff_model = target.and_then(|t| t.effective_model.as_deref());
        let eff_effort = target.and_then(|t| t.effective_effort.as_deref());
        let fb_reason = target.and_then(|t| t.fallback_reason).map(|r| enum_str(&r));
        let fb_index = target.and_then(|t| t.fallback_index);
        let model_source = target.and_then(|t| t.model_source).map(|s| enum_str(&s));
        let time_limit_ms = admission.map(|a| a.time_limit_ms(input.chats_on, &purpose));
        tx.execute(
            "INSERT INTO runs (
                 id, agent_id, task_id, status,
                 effective_adapter, effective_model, effective_effort,
                 fallback_reason, fallback_index, model_source,
                 created_at, updated_at,root_id,origin,purpose,rate_class,parent_run_id,chain_id,origin_chat_id,origin_chat_generation,final_answer,origin_chat_epoch,
                 lane_key,shared_folder,time_limit_ms
             ) SELECT ?1, ?2, ?3, 'queued', ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?10,
                ?13,origin,purpose,iif(?16,'owner_message',rate_class),parent_run_id,chain_id,origin_chat_id,origin_chat_generation,?11,
                (SELECT epoch FROM bot_chats WHERE task_id=origin_chat_id),?14,?15,?17
                FROM wake_causes WHERE id=(SELECT cause_id FROM wakeups WHERE id=?12)",
            params![
                run_id.as_str(),
                wakeup.agent_id.as_str(),
                wakeup.task_id.as_ref().map(TaskId::as_str),
                eff_adapter,
                eff_model,
                eff_effort,
                fb_reason,
                fb_index,
                model_source,
                now,
                final_answer,wid,root_id,
                input.lane.key(),
                folder,
                input.owner_message,
                time_limit_ms,
            ],
        )?;
        // A wakeup dropped since it was read (its agent archived, say) is not claimed.
        let claimed = tx.execute(
            "UPDATE wakeups
             SET status = 'claimed', run_id = ?2, attempted_fallbacks = ?3, updated_at = ?4
             WHERE id = ?1 AND status = 'pending'",
            params![wakeup.id.as_str(), run_id.as_str(), attempted_json, now],
        )?;
        if claimed != 1 {
            return Ok(None);
        }
        tx.execute(
            "INSERT INTO run_causes SELECT ?1,id,attempted_fallbacks FROM wake_causes
             WHERE wakeup_id=?2 AND state='claimed'",
            params![run_id.as_str(), wid],
        )?;
        // A retry owns a new attempt, but also claims the original input IDs.
        tx.execute(
            "INSERT OR IGNORE INTO run_causes SELECT ?1,rc.cause_id,?2 FROM wake_causes c
             JOIN run_causes rc ON rc.run_id=c.parent_run_id WHERE c.wakeup_id=?3
             AND c.state='claimed' AND c.origin IN ('fallback','retry')",
            params![run_id.as_str(), attempted_json, wid],
        )?;
        super::bot_chats::claim_inputs(&tx, &run_id)?;
        let summary = purpose == "summary";
        if summary && !super::chat_summaries::claimed(&tx, wid, &run_id)? {
            return Ok(None);
        }
        // A failed launch can leave an unshown decision with no waiting input.
        // A pending decision (including one in a retry) still belongs to its partition.
        // Where chats are on, a decision without a task belongs to the conversation that asked.
        // A summary answers nobody, so it takes no decision away from the reply.
        if !summary {
            tx.execute(
                "INSERT INTO run_approvals SELECT ?1,a.id FROM approvals a
                 WHERE a.status IN ('approved','rejected') AND a.kind!='tracker_write'
                   AND a.agent_id=?2 AND ((a.task_id IS ?3 AND (NOT ?5 OR a.task_id IS NOT NULL
                         OR a.origin_chat_id IS (SELECT origin_chat_id FROM runs WHERE id=?1)))
                     OR (?5 AND a.task_id IS NULL AND a.origin_chat_id=?3))
                   AND (EXISTS (SELECT 1 FROM wake_causes f JOIN run_approvals ra ON ra.run_id=f.parent_run_id
                         WHERE f.wakeup_id=?4 AND f.state='claimed' AND f.origin='fallback' AND ra.approval_id=a.id)
                     OR (a.included_in_run_id IS NULL AND NOT EXISTS (
                       SELECT 1 FROM wake_causes c WHERE c.state='pending' AND (
                     (c.source_kind='approval' AND c.source_id=a.id) OR
                     EXISTS (SELECT 1 FROM legacy_decisions l WHERE l.cause_id=c.id AND l.approval_id=a.id) OR
                     (c.origin IN ('fallback','retry') AND EXISTS (SELECT 1 FROM run_approvals ra
                         WHERE ra.run_id=c.parent_run_id AND ra.approval_id=a.id))))))",
                params![run_id.as_str(),wakeup.agent_id.as_str(),wakeup.task_id.as_ref().map(TaskId::as_str),wid,input.chats_on],
            )?;
        }
        wakeups::split(&tx, wakeup, now)?;
        if final_answer
            || (bounded
                && used + 1 >= allowed - 1
                && tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM wake_causes WHERE root_id=? AND state='pending')",
                    [&root_id],
                    |r| r.get::<_, bool>(0),
                )?)
        {
            roots::hold(&tx, Some(&root_id), wid)?;
        }
        tx.commit()?;
        Ok(Some(Admitted {
            run: get_run(&conn, &run_id)?,
            time_limit_ms: time_limit_ms.unwrap_or_default(),
        }))
    }

    // Runs

    pub fn get_run(&self, id: &RunId) -> Result<Run> {
        get_run(&self.conn(), id)
    }

    /// The newest `limit` runs, newest first.
    pub fn list_runs(&self, filter: &RunFilter, limit: u32) -> Result<Vec<Run>> {
        let conn = self.conn();
        let mut statement = conn.prepare(
            "SELECT * FROM runs
             WHERE (?1 IS NULL OR agent_id = ?1) AND (?2 IS NULL OR task_id = ?2)
               AND (?4 = 0 OR (status = 'failed' AND seen_at IS NULL AND purpose IS NOT 'summary'))
               AND (?5 IS NULL OR status = ?5)
             ORDER BY id DESC LIMIT ?3",
        )?;
        let status = filter.status.map(|status| enum_str(&status).to_owned());
        let runs = statement.query_map(
            params![
                filter.agent_id.as_ref().map(AgentId::as_str),
                filter.task_id.as_ref().map(TaskId::as_str),
                limit,
                filter.unseen_failed,
                status,
            ],
            run_from_row,
        )?;
        Ok(runs.collect::<rusqlite::Result<_>>()?)
    }

    /// As [`Self::list_runs`], and every run that is queued or running besides, however many
    /// short replies came after it.
    pub fn list_runs_and_going(&self, filter: &RunFilter, limit: u32) -> Result<Vec<Run>> {
        let mut runs = self.list_runs(filter, limit)?;
        for status in [RunStatus::Queued, RunStatus::Running] {
            if filter.unseen_failed || filter.status.is_some() {
                break;
            }
            let going = self.list_runs(
                &RunFilter {
                    status: Some(status),
                    ..filter.clone()
                },
                u32::MAX,
            )?;
            runs.extend(going);
        }
        runs.sort_by(|a, b| b.id.cmp(&a.id));
        runs.dedup_by(|a, b| a.id == b.id);
        Ok(runs)
    }

    /// The newest `limit` runs for agents in `agent_ids`, newest first.
    /// Filtering happens in SQL before `LIMIT` so runs outside `agent_ids` never crowd out
    /// in-scope runs.
    pub fn list_runs_for_agents(
        &self,
        agent_ids: &[AgentId],
        task_id: Option<&TaskId>,
        status: Option<RunStatus>,
        limit: u32,
    ) -> Result<Vec<Run>> {
        if agent_ids.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let placeholders = (0..agent_ids.len())
            .map(|i| format!("?{}", i + 4))
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            "SELECT * FROM runs
             WHERE (?1 IS NULL OR task_id = ?1)
               AND (?2 IS NULL OR status = ?2)
               AND agent_id IN ({placeholders})
             ORDER BY id DESC LIMIT ?3"
        );
        let status_str = status.map(|s| enum_str(&s).to_owned());
        let task_str = task_id.map(TaskId::as_str);
        let id_strs: Vec<&str> = agent_ids.iter().map(AgentId::as_str).collect();
        let mut bound: Vec<&dyn ToSql> = Vec::with_capacity(id_strs.len() + 3);
        bound.push(&task_str);
        bound.push(&status_str);
        bound.push(&limit);
        for id in &id_strs {
            bound.push(id);
        }
        let conn = self.conn();
        let mut statement = conn.prepare(&sql)?;
        let runs = statement.query_map(bound.as_slice(), run_from_row)?;
        Ok(runs.collect::<rusqlite::Result<_>>()?)
    }

    /// Timestamp (`started_at`, falling back to `finished_at`) of the newest run on `task_id`
    /// that consumed its skill invocation (`succeeded` or `cancelled`), excluding `exclude_run_id`.
    /// Filtering happens in SQL before `LIMIT 1` so an arbitrary number of failed fallback retries
    /// never crowd out an earlier consumed run.
    pub fn last_consumed_run_at(
        &self,
        task_id: &TaskId,
        exclude_run_id: &RunId,
    ) -> Result<Option<i64>> {
        let conn = self.conn();
        let row: Option<(Option<i64>, Option<i64>)> = conn
            .query_row(
                "SELECT started_at, finished_at
                 FROM runs
                 WHERE task_id = ?1
                   AND id != ?2
                   AND status IN ('succeeded', 'cancelled')
                   AND purpose IS NOT 'summary'
                 ORDER BY id DESC
                 LIMIT 1",
                params![task_id.as_str(), exclude_run_id.as_str()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        Ok(row.and_then(|(started, finished)| started.or(finished)))
    }

    /// The newest finished run on a task that left a result, for the next run's prompt. A run
    /// by a low-trust agent is skipped, so its output never reaches another prompt without the
    /// owner's approval.
    pub fn last_run_with_result(&self, task_id: &TaskId) -> Result<Option<Run>> {
        let conn = self.conn();
        let mut statement = conn.prepare(
            "SELECT runs.* FROM runs JOIN agents ON agents.id = runs.agent_id
             WHERE runs.task_id = ?1 AND runs.status NOT IN ('queued', 'running')
               AND agents.trust <> 'low' AND runs.purpose IS NOT 'summary'
               AND TRIM(COALESCE(runs.result_text, ''), ' ' || char(9, 10, 13)) <> ''
             ORDER BY runs.id DESC LIMIT 1",
        )?;
        let mut runs = statement.query_map(params![task_id.as_str()], run_from_row)?;
        Ok(runs.next().transpose()?)
    }

    /// Records that the owner opened a finished run: sets `seen_at` once and never changes it
    /// again. Returns the run and whether this call changed it. A run that has not finished is
    /// left alone (it can still fail, and then it must need the owner). Touches nothing else:
    /// not `updated_at`, no wakeup, no checkout.
    pub fn mark_run_seen(&self, id: &RunId) -> Result<(Run, bool)> {
        let now = now_ms();
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let changed = tx.execute(
            "UPDATE runs SET seen_at = ?2
             WHERE id = ?1 AND seen_at IS NULL AND status NOT IN ('queued', 'running')",
            params![id.as_str(), now],
        )? == 1;
        if changed {
            super::inbox::mark_failed_run_inbox_seen(&tx, id, now)?;
        }
        let run = get_run(&tx, id)?;
        tx.commit()?;
        Ok((run, changed))
    }

    /// Runs that were claimed and have not finished, oldest first.
    pub fn unfinished_runs(&self) -> Result<Vec<Run>> {
        let conn = self.conn();
        let mut statement =
            conn.prepare("SELECT * FROM runs WHERE status IN ('queued', 'running') ORDER BY id")?;
        let runs = statement.query_map([], run_from_row)?;
        Ok(runs.collect::<rusqlite::Result<_>>()?)
    }

    /// Records the process that is running this run. Both values are required: a pid with no
    /// start time must not be stored, because a later restart would not know which process it was.
    pub fn set_run_process(&self, id: &RunId, pid: u32, started_at: &str) -> Result<()> {
        let updated = self.conn().execute(
            "UPDATE runs SET pid = ?2, process_started_at = ?3, updated_at = ?4 WHERE id = ?1",
            params![id.as_str(), i64::from(pid), started_at, now_ms()],
        )?;
        if updated != 1 {
            return Err(StoreError::NotFound(format!("run {id}")));
        }
        Ok(())
    }

    /// The recorded process, or `None` when this run has no pid and no start time.
    pub fn run_process(&self, id: &RunId) -> Result<Option<(u32, String)>> {
        let found = self
            .conn()
            .query_row(
                "SELECT pid, process_started_at FROM runs WHERE id = ?1",
                [id.as_str()],
                |row| {
                    Ok((
                        row.get::<_, Option<i64>>(0)?,
                        row.get::<_, Option<String>>(1)?,
                    ))
                },
            )
            .optional()?;
        let Some((pid, started_at)) = found else {
            return Err(StoreError::NotFound(format!("run {id}")));
        };
        match (pid, started_at) {
            (Some(pid), Some(started_at)) => {
                let pid = u32::try_from(pid).map_err(|_| {
                    StoreError::Conflict(format!("run {id} has a pid that is not a process id"))
                })?;
                Ok(Some((pid, started_at)))
            }
            (None, None) => Ok(None),
            _ => Ok(None),
        }
    }

    /// Queued or running runs that have a pid. Recovery uses this before it fails those runs.
    /// A missing start time is an empty string, which the caller must not treat as a real one.
    pub fn orphaned_processes(&self) -> Result<Vec<RecordedProcess>> {
        let conn = self.conn();
        let mut statement = conn.prepare(
            "SELECT id, pid, process_started_at FROM runs
             WHERE status IN ('queued', 'running') AND pid IS NOT NULL",
        )?;
        let rows = statement.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, Option<String>>(2)?,
            ))
        })?;
        let mut recorded = Vec::new();
        for row in rows {
            let (id, pid, started_at) = row?;
            let Ok(pid) = u32::try_from(pid) else {
                continue;
            };
            recorded.push(RecordedProcess {
                run_id: RunId::from(id),
                pid,
                started_at: started_at.unwrap_or_default(),
            });
        }
        Ok(recorded)
    }

    /// Records the git worktree branch used by this run.
    pub fn set_run_worktree_branch(&self, id: &RunId, branch: &str) -> Result<()> {
        self.conn().execute(
            "UPDATE runs SET worktree_branch = ?2, updated_at = ?3 WHERE id = ?1",
            params![id.as_str(), branch, now_ms()],
        )?;
        Ok(())
    }

    /// Records an external sandbox runtime handle (e.g. `docker` container ID) for crash recovery.
    pub fn record_run_runtime(&self, id: &RunId, kind: &str, handle: &str) -> Result<()> {
        self.conn().execute(
            "UPDATE runs SET runtime_kind = ?2, runtime_handle = ?3, updated_at = ?4 WHERE id = ?1",
            params![id.as_str(), kind, handle, now_ms()],
        )?;
        Ok(())
    }

    /// Queued or running runs that have an external runtime handle (e.g. Docker container).
    pub fn orphaned_runtimes(&self) -> Result<Vec<RecordedRuntime>> {
        let conn = self.conn();
        let mut statement = conn.prepare(
            "SELECT id, runtime_kind, runtime_handle FROM runs
             WHERE status IN ('queued', 'running')
               AND runtime_kind != 'local'
               AND runtime_handle IS NOT NULL
               AND runtime_handle != ''",
        )?;
        let rows = statement.query_map([], |row| {
            Ok(RecordedRuntime {
                run_id: RunId::from(row.get::<_, String>(0)?),
                kind: row.get(1)?,
                handle: row.get(2)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Appends `note` to the run's error without changing its status.
    pub fn note_run_error(&self, id: &RunId, note: &str) -> Result<()> {
        let updated = self.conn().execute(
            "UPDATE runs SET error = CASE
                 WHEN error IS NULL OR error = '' THEN ?2
                 ELSE error || '; ' || ?2
             END,
             updated_at = ?3
             WHERE id = ?1",
            params![id.as_str(), note, now_ms()],
        )?;
        if updated != 1 {
            return Err(StoreError::NotFound(format!("run {id}")));
        }
        Ok(())
    }

    /// The agent process has started. Preserves `started_at` if already set. A run that ended
    /// meanwhile stays ended.
    pub fn mark_run_running(&self, id: &RunId) -> Result<Run> {
        let conn = self.conn();
        conn.execute(
            "UPDATE runs SET status = 'running', started_at = COALESCE(started_at, ?2),
                 updated_at = ?2
             WHERE id = ?1 AND status IN ('queued', 'running')",
            params![id.as_str(), now_ms()],
        )?;
        get_run(&conn, id)
    }

    pub fn set_run_session(&self, id: &RunId, session_id: &str) -> Result<()> {
        self.conn().execute(
            "UPDATE runs SET session_id = ?2, updated_at = ?3 WHERE id = ?1",
            params![id.as_str(), session_id, now_ms()],
        )?;
        Ok(())
    }

    pub fn set_run_usage(
        &self,
        id: &RunId,
        input_tokens: i64,
        output_tokens: i64,
        cost_e7: Option<i64>,
    ) -> Result<()> {
        self.conn().execute(
            "UPDATE runs SET input_tokens = ?2, output_tokens = ?3, cost_e7 = ?4, updated_at = ?5
             WHERE id = ?1",
            params![id.as_str(), input_tokens, output_tokens, cost_e7, now_ms()],
        )?;
        Ok(())
    }

    /// Ends a run in one transaction: records the outcome, releases its task checkout and marks
    /// its wakeup done.
    pub fn finish_run(&self, id: &RunId, finish: RunFinish) -> Result<Run> {
        self.finish_run_with_requeue(id, finish, false)
    }

    /// Ends a run in one transaction. When `requeue_wakeup` is `true` (early-failure fallback
    /// handoff, `plan/32`), a new input carries the same root and attempt history,
    /// and no failed-run Inbox item is raised yet.
    pub fn finish_run_with_requeue(
        &self,
        id: &RunId,
        finish: RunFinish,
        requeue_wakeup: bool,
    ) -> Result<Run> {
        Ok(self.finish_inner(id, finish, requeue_wakeup, false)?.0)
    }

    /// The scheduler's success and any fan-in it releases are one commit.
    pub fn finish_and_settle(
        &self,
        id: &RunId,
        finish: RunFinish,
        requeue: bool,
    ) -> Result<(Run, Option<zerohead_core::TaskComment>)> {
        self.finish_inner(id, finish, requeue, true)
    }

    fn finish_inner(
        &self,
        id: &RunId,
        finish: RunFinish,
        requeue_wakeup: bool,
        settle: bool,
    ) -> Result<(Run, Option<zerohead_core::TaskComment>)> {
        let now = now_ms();
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let updated = tx.execute(
            "UPDATE runs SET status = ?2, exit_code = ?3, error = ?4, result_text = ?5,
                 finished_at = ?6, updated_at = ?6
             WHERE id = ?1 AND status IN ('queued','running')",
            params![
                id.as_str(),
                enum_str(&finish.status),
                finish.exit_code,
                finish.error,
                finish.result_text,
                now,
            ],
        )?;
        if updated == 0 {
            return Ok((get_run(&tx, id)?, None));
        }
        tx.execute(
            "UPDATE tasks SET checkout_run_id = NULL, updated_at = ?2 WHERE checkout_run_id = ?1",
            params![id.as_str(), now],
        )?;
        let run = get_run(&tx, id)?;
        // A summary is tried once. Only the owner asks for it again.
        let summary = run.purpose == Some(Purpose::Summary);
        let requeue_wakeup = requeue_wakeup && !summary && wakeups::retry(&tx, id, now)?;
        tx.execute(
            "UPDATE wakeups SET status = 'done', updated_at = ?2 WHERE run_id = ?1",
            params![id.as_str(), now],
        )?;
        if summary {
            // It is not an answer: it changes no list, asks for nothing and settles no task.
            super::chat_summaries::settle(&tx, &run, now)?;
            tx.commit()?;
            return Ok((run, None));
        }
        if super::bot_chats::was_ended(&tx, id)? {
            // Its conversation was stopped meanwhile. What it cost is recorded, and nothing else
            // comes from it. A team's task must not go on saying that somebody was asked.
            if let Some(task_id) = &run.task_id {
                Self::release_ask(&tx, task_id, &run.agent_id, now)?;
            }
            tx.commit()?;
            return Ok((run, None));
        }
        if !requeue_wakeup {
            if let Some(task_id) = &run.task_id {
                if settle {
                    Self::release_ask(&tx, task_id, &run.agent_id, now)?;
                }
                tx.execute(
                    "UPDATE tasks SET last_message_at = ?2, updated_at = ?2
                     WHERE id = ?1 AND kind = 'chat'",
                    params![task_id.as_str(), now],
                )?;
            }
            super::inbox::record_failed_run_inbox(&tx, &run, now)?;
            super::inbox::sync_blocked_task_after_run(&tx, &run, now)?;
            super::chat_summaries::after_reply(&tx, &run, now)?;
        }
        let comment = if settle && run.status == RunStatus::Succeeded {
            Self::auto_done_in(&tx, &run)?.map(|(_, comment)| comment)
        } else {
            None
        };
        super::handoffs::after_run(&tx, &run, now)?;
        tx.commit()?;
        Ok((run, comment))
    }

    /// Reads the `attempted_fallbacks` list of the wakeup that owns `run_id`, if any.
    pub fn wakeup_attempted_for_run(&self, run_id: &RunId) -> Result<Vec<String>> {
        let raw: Option<String> = self
            .conn()
            .query_row(
                "SELECT attempted_fallbacks FROM wakeups WHERE run_id = ?1",
                [run_id.as_str()],
                |row| row.get(0),
            )
            .optional()?;
        match raw {
            Some(text) => {
                Ok(serde_json::from_str(&text)
                    .map_err(|_| bad_value("attempted_fallbacks", &text))?)
            }
            None => Ok(Vec::new()),
        }
    }

    /// Whether the agent has a run that is queued or running.
    pub fn has_active_run(&self, agent_id: &AgentId) -> Result<bool> {
        let found = self.conn().query_row(
            "SELECT 1 FROM runs WHERE agent_id = ?1 AND status IN ('queued', 'running') LIMIT 1",
            [agent_id.as_str()],
            |_| Ok(()),
        );
        Ok(found.optional()?.is_some())
    }

    /// When the agent last ran: the end of its latest run, or the start of one still going.
    pub fn last_run_at(&self, agent_id: &AgentId) -> Result<Option<i64>> {
        Ok(self.conn().query_row(
            "SELECT MAX(COALESCE(finished_at, created_at)) FROM runs WHERE agent_id = ?1",
            [agent_id.as_str()],
            |row| row.get(0),
        )?)
    }

    /// Restart recovery. Nothing is running when the server starts, so in one transaction: runs
    /// still queued or running become `failed` with error `orphaned`, every task checkout is
    /// released and claimed wakeups are marked done. Pending wakeups are kept. A note already
    /// stored on the run (a process that could not be killed) is kept after `orphaned`. Returns
    /// the runs it failed.
    pub fn fail_orphaned_runs(&self) -> Result<Vec<Run>> {
        let now = now_ms();
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        // A claimed proposal may already have committed some owner changes. Never
        // offer to apply it again after a restart. Its activity records remain available.
        tx.execute(
            "UPDATE ui_blocks SET status='expired', resolved_at=?, claimed=0
             WHERE claimed=1 AND status='active'",
            [now],
        )?;
        let orphans: Vec<String> = {
            let mut statement =
                tx.prepare("SELECT id FROM runs WHERE status IN ('queued', 'running')")?;
            let ids = statement.query_map([], |row| row.get(0))?;
            ids.collect::<rusqlite::Result<_>>()?
        };
        // A team's task whose asked agent's run is cut short: the ask is spent, as when the run
        // ends (`plan/22` milestone 3), so the owner is asked and nobody is woken again.
        let released_team_tasks: Vec<TaskId> = {
            let mut stmt = tx.prepare(
                "SELECT id FROM tasks
                 WHERE assignee_team_id IS NOT NULL AND EXISTS (
                     SELECT 1 FROM runs WHERE runs.task_id = tasks.id
                         AND runs.agent_id = tasks.asked_agent_id
                         AND runs.status IN ('queued', 'running'))",
            )?;
            let ids = stmt.query_map([], |row| get_id(row, "id"))?;
            ids.collect::<rusqlite::Result<_>>()?
        };
        tx.execute(
            "UPDATE tasks SET asked_agent_id = NULL, updated_at = ?1
             WHERE assignee_team_id IS NOT NULL AND EXISTS (
                 SELECT 1 FROM runs WHERE runs.task_id = tasks.id
                     AND runs.agent_id = tasks.asked_agent_id
                     AND runs.status IN ('queued', 'running'))",
            [now],
        )?;
        tx.execute(
            "UPDATE runs SET status = 'failed',
                 error = CASE
                     WHEN error IS NULL OR error = '' THEN 'orphaned'
                     ELSE 'orphaned; ' || error
                 END,
                 finished_at = ?1, updated_at = ?1
             WHERE status IN ('queued', 'running')",
            [now],
        )?;
        tx.execute(
            "UPDATE tasks SET checkout_run_id = NULL, updated_at = ?1
             WHERE checkout_run_id IS NOT NULL",
            [now],
        )?;
        tx.execute(
            "UPDATE wake_causes SET state='interrupted' WHERE state='claimed'",
            [],
        )?;
        tx.execute(
            "UPDATE wakeups SET status = 'done', updated_at = ?1 WHERE status = 'claimed'",
            [now],
        )?;
        let mut failed_runs = Vec::with_capacity(orphans.len());
        for id in orphans {
            let run = get_run(&tx, &RunId::from(id))?;
            if run.purpose == Some(Purpose::Summary) {
                super::chat_summaries::settle(&tx, &run, now)?;
            } else if !super::bot_chats::was_ended(&tx, &run.id)? {
                super::inbox::record_failed_run_inbox(&tx, &run, now)?;
            }
            failed_runs.push(run);
        }
        for tid in released_team_tasks {
            super::inbox::sync_team_task_inbox_by_id(&tx, &tid, now)?;
        }
        // Work that ended without anybody noticing, and what this restart ended.
        super::handoffs::settle_all(&tx, now)?;
        tx.commit()?;
        Ok(failed_runs)
    }
}

pub(super) fn get_run(conn: &Connection, id: &RunId) -> Result<Run> {
    conn.query_row(
        "SELECT * FROM runs WHERE id = ?1",
        [id.as_str()],
        run_from_row,
    )
    .optional()?
    .ok_or_else(|| StoreError::NotFound(format!("run {id}")))
}

pub(super) fn wakeup_from_row(row: &Row<'_>) -> rusqlite::Result<Wakeup> {
    let attempted_raw: String = row.get("attempted_fallbacks")?;
    let attempted_fallbacks = serde_json::from_str(&attempted_raw)
        .map_err(|_| bad_value("attempted_fallbacks", &attempted_raw))?;
    Ok(Wakeup {
        id: get_id(row, "id")?,
        agent_id: get_id(row, "agent_id")?,
        task_id: get_opt_id(row, "task_id")?,
        reason: get_enum(row, "reason")?,
        status: get_enum(row, "status")?,
        run_id: get_opt_id(row, "run_id")?,
        attempted_fallbacks,
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
    })
}

fn run_from_row(row: &Row<'_>) -> rusqlite::Result<Run> {
    fn optional<T: serde::de::DeserializeOwned>(
        row: &Row<'_>,
        column: &str,
    ) -> rusqlite::Result<Option<T>> {
        row.get::<_, Option<String>>(column)?
            .map(|s| parse_enum(&s).ok_or_else(|| bad_value(column, &s)))
            .transpose()
    }
    let eff_adapter_raw: Option<String> = row.get("effective_adapter")?;
    let effective_adapter = match eff_adapter_raw {
        Some(raw) => Some(parse_enum(&raw).ok_or_else(|| bad_value("effective_adapter", &raw))?),
        None => None,
    };
    let fb_reason_raw: Option<String> = row.get("fallback_reason")?;
    let fallback_reason = match fb_reason_raw {
        Some(raw) => Some(parse_enum(&raw).ok_or_else(|| bad_value("fallback_reason", &raw))?),
        None => None,
    };
    let model_source_raw: Option<String> = row.get("model_source")?;
    let model_source = match model_source_raw {
        Some(raw) => Some(parse_enum(&raw).ok_or_else(|| bad_value("model_source", &raw))?),
        None => None,
    };
    Ok(Run {
        root_id: get_opt_id(row, "root_id")?,
        origin: optional(row, "origin")?,
        purpose: optional(row, "purpose")?,
        rate_class: optional(row, "rate_class")?,
        id: get_id(row, "id")?,
        agent_id: get_id(row, "agent_id")?,
        task_id: get_opt_id(row, "task_id")?,
        status: get_enum(row, "status")?,
        started_at: row.get("started_at")?,
        finished_at: row.get("finished_at")?,
        exit_code: row.get("exit_code")?,
        error: row.get("error")?,
        session_id: row.get("session_id")?,
        result_text: row.get("result_text")?,
        input_tokens: row.get("input_tokens")?,
        output_tokens: row.get("output_tokens")?,
        cost_e7: row.get("cost_e7")?,
        estimated_cost_e7: row.get("estimated_cost_e7")?,
        seen_at: row.get("seen_at")?,
        effective_adapter,
        effective_model: row.get("effective_model")?,
        effective_effort: row.get("effective_effort")?,
        fallback_reason,
        fallback_index: row.get("fallback_index")?,
        model_source,
        worktree_branch: row.get("worktree_branch")?,
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::company::tasks::tests::new_task;
    use crate::company::tests::{company_db, new_agent};
    use zerohead_core::{TaskStatus, WakeupStatus};

    fn finish(status: RunStatus) -> RunFinish {
        RunFinish {
            status,
            exit_code: Some(0),
            error: None,
            result_text: Some("done".into()),
        }
    }

    #[test]
    fn pending_wakeups_for_the_same_agent_and_task_collapse() {
        let (_dir, db) = company_db();
        let agent = db.create_agent(new_agent("A", None)).unwrap();
        let other = db.create_agent(new_agent("B", None)).unwrap();
        let task = db.create_task(new_task("t", Some(&agent.id))).unwrap();
        let second_task = db.create_task(new_task("u", Some(&agent.id))).unwrap();

        assert!(
            db.add_wakeup(&agent.id, Some(&task.id), WakeReason::Assignment)
                .unwrap()
        );
        assert!(
            !db.add_wakeup(&agent.id, Some(&task.id), WakeReason::Comment)
                .unwrap()
        );
        // no task is its own slot, and also collapses
        assert!(db.add_wakeup(&agent.id, None, WakeReason::Manual).unwrap());
        assert!(
            !db.add_wakeup(&agent.id, None, WakeReason::Schedule)
                .unwrap()
        );
        // another task or another agent does not collapse
        assert!(
            db.add_wakeup(&agent.id, Some(&second_task.id), WakeReason::Comment)
                .unwrap()
        );
        assert!(
            db.add_wakeup(&other.id, Some(&task.id), WakeReason::Comment)
                .unwrap()
        );

        let pending = db.pending_wakeups().unwrap();
        assert_eq!(pending.len(), 4);
        assert_eq!(
            pending[0].reason,
            WakeReason::Assignment,
            "the first one is kept"
        );
        assert!(
            pending
                .iter()
                .all(|wakeup| wakeup.status == WakeupStatus::Pending)
        );
    }

    #[test]
    fn a_claimed_wakeup_and_a_pending_one_are_cancelled_separately() {
        let (_dir, db) = company_db();
        let agent = db.create_agent(new_agent("A", None)).unwrap();
        let task = db.create_task(new_task("t", Some(&agent.id))).unwrap();
        db.add_wakeup(&agent.id, Some(&task.id), WakeReason::Assignment)
            .unwrap();
        let wakeup = db.pending_wakeups().unwrap().remove(0);
        let run = db.claim_wakeup(&wakeup).unwrap().unwrap();
        assert!(
            db.add_wakeup(&agent.id, Some(&task.id), WakeReason::Comment)
                .unwrap()
        );
        let pending = db.pending_wakeups().unwrap();
        assert_eq!(pending.len(), 1);
        assert_ne!(pending[0].id, wakeup.id);
        assert_eq!(
            db.get_wakeup(&wakeup.id).unwrap().status,
            WakeupStatus::Claimed
        );
        db.finish_run(&run.id, finish(RunStatus::Cancelled))
            .unwrap();
        assert_eq!(
            db.get_wakeup(&wakeup.id).unwrap().status,
            WakeupStatus::Done
        );
        assert_eq!(db.pending_wakeups().unwrap(), pending);

        db.update_task_with_side_effects(
            &task.id,
            crate::TaskPatch {
                status: Some(TaskStatus::Cancelled),
                ..Default::default()
            },
            &zerohead_core::Actor::User,
        )
        .unwrap();
        assert_eq!(
            db.get_wakeup(&pending[0].id).unwrap().status,
            WakeupStatus::Done
        );
        assert!(db.pending_wakeups().unwrap().is_empty());
    }

    #[test]
    fn claiming_a_wakeup_checks_the_task_out_and_finishing_releases_it() {
        let (_dir, db) = company_db();
        let agent = db.create_agent(new_agent("A", None)).unwrap();
        let task = db.create_task(new_task("t", Some(&agent.id))).unwrap();
        db.add_wakeup(&agent.id, Some(&task.id), WakeReason::Assignment)
            .unwrap();
        let wakeup = db.pending_wakeups().unwrap().remove(0);

        let run = db.claim_wakeup(&wakeup).unwrap().unwrap();
        assert_eq!(run.status, RunStatus::Queued);
        assert_eq!(run.task_id, Some(task.id.clone()));
        assert_eq!(
            db.get_task(&task.id).unwrap().checkout_run_id,
            Some(run.id.clone())
        );
        assert!(db.pending_wakeups().unwrap().is_empty());
        assert!(db.has_active_run(&agent.id).unwrap());

        let running = db.mark_run_running(&run.id).unwrap();
        assert_eq!(running.status, RunStatus::Running);
        assert!(running.started_at.is_some());
        db.set_run_session(&run.id, "s1").unwrap();
        db.set_run_usage(&run.id, 10, 5, Some(123_000)).unwrap();

        let finished = db
            .finish_run(&run.id, finish(RunStatus::Succeeded))
            .unwrap();
        assert_eq!(finished.status, RunStatus::Succeeded);
        assert_eq!(finished.session_id.as_deref(), Some("s1"));
        assert_eq!(
            (finished.input_tokens, finished.output_tokens),
            (Some(10), Some(5))
        );
        assert_eq!(finished.cost_e7, Some(123_000));
        assert_eq!(finished.result_text.as_deref(), Some("done"));
        assert!(finished.finished_at.is_some());
        assert_eq!(db.get_task(&task.id).unwrap().checkout_run_id, None);
        assert!(!db.has_active_run(&agent.id).unwrap());
    }

    #[test]
    fn the_last_run_with_a_result_skips_runs_going_low_trust_runs_and_runs_with_no_result() {
        let (_dir, db) = company_db();
        let agent = db.create_agent(new_agent("A", None)).unwrap();
        let task = db.create_task(new_task("t", Some(&agent.id))).unwrap();
        let mut low = new_agent("Low", None);
        low.trust = zerohead_core::AgentTrust::Low;
        let low = db.create_agent(low).unwrap();
        let run_by = |agent: &AgentId, result: Option<&str>| {
            db.update_task(
                &task.id,
                crate::TaskPatch {
                    assignee_agent_id: Some(Some(agent.clone())),
                    ..Default::default()
                },
            )
            .unwrap();
            db.add_wakeup(agent, Some(&task.id), WakeReason::Assignment)
                .unwrap();
            let wakeup = db.pending_wakeups().unwrap().remove(0);
            let run = db.claim_wakeup(&wakeup).unwrap().unwrap();
            if let Some(result) = result {
                let mut end = finish(RunStatus::Failed);
                end.result_text = Some(result.into());
                db.finish_run(&run.id, end).unwrap();
            }
            run
        };
        let run = |result: Option<&str>| run_by(&agent.id, result);
        assert!(db.last_run_with_result(&task.id).unwrap().is_none());
        let first = run(Some("first"));
        run(Some("  \n"));
        let last = db.last_run_with_result(&task.id).unwrap().unwrap();
        assert_eq!(last.id, first.id, "a blank result is no result");
        assert_eq!(last.status, RunStatus::Failed);
        // A low-trust agent's result never reaches another prompt (`plan/05` §8).
        run_by(&low.id, Some("low"));
        assert_eq!(
            db.last_run_with_result(&task.id).unwrap().unwrap().id,
            first.id,
            "a low-trust agent's run is skipped"
        );
        // Another task's run is never this task's last run.
        let other = db.create_task(new_task("other", Some(&agent.id))).unwrap();
        db.add_wakeup(&agent.id, Some(&other.id), WakeReason::Assignment)
            .unwrap();
        let wakeup = db.pending_wakeups().unwrap().remove(0);
        let elsewhere = db.claim_wakeup(&wakeup).unwrap().unwrap();
        let mut end = finish(RunStatus::Succeeded);
        end.result_text = Some("elsewhere".into());
        db.finish_run(&elsewhere.id, end).unwrap();
        assert_eq!(
            db.last_run_with_result(&task.id).unwrap().unwrap().id,
            first.id,
            "another task's run is skipped"
        );
        run(None); // still queued
        assert_eq!(
            db.last_run_with_result(&task.id).unwrap().unwrap().id,
            first.id,
            "a run still going is not the last run"
        );
    }

    #[test]
    fn a_wakeup_is_not_claimed_while_another_run_holds_the_task() {
        let (_dir, db) = company_db();
        let agent = db.create_agent(new_agent("A", None)).unwrap();
        let task = db.create_task(new_task("t", Some(&agent.id))).unwrap();
        let holder = RunId::new();
        assert!(db.checkout_task(&task.id, &holder).unwrap());
        db.add_wakeup(&agent.id, Some(&task.id), WakeReason::Assignment)
            .unwrap();
        let wakeup = db.pending_wakeups().unwrap().remove(0);

        assert!(db.claim_wakeup(&wakeup).unwrap().is_none());
        assert_eq!(
            db.pending_wakeups().unwrap().len(),
            1,
            "the wakeup stays pending"
        );
        assert!(db.list_runs(&RunFilter::default(), 10).unwrap().is_empty());
        assert_eq!(db.get_task(&task.id).unwrap().checkout_run_id, Some(holder));
    }

    #[test]
    fn runs_are_listed_newest_first_and_counted_per_agent() {
        let (_dir, db) = company_db();
        let agent = db.create_agent(new_agent("A", None)).unwrap();
        let other = db.create_agent(new_agent("B", None)).unwrap();
        assert_eq!(db.last_run_at(&agent.id).unwrap(), None);
        let mut run_ids = Vec::new();
        for owner in [&agent, &agent, &other] {
            db.add_wakeup(&owner.id, None, WakeReason::Manual).unwrap();
            let wakeup = db.pending_wakeups().unwrap().remove(0);
            let run = db.claim_wakeup(&wakeup).unwrap().unwrap();
            db.finish_run(&run.id, finish(RunStatus::Succeeded))
                .unwrap();
            run_ids.push(run.id);
        }
        let all = db.list_runs(&RunFilter::default(), 10).unwrap();
        let listed: Vec<_> = all.iter().map(|run| run.id.clone()).collect();
        run_ids.reverse();
        assert_eq!(listed, run_ids);
        assert_eq!(db.list_runs(&RunFilter::default(), 1).unwrap().len(), 1);
        let by_agent = RunFilter {
            agent_id: Some(agent.id.clone()),
            ..Default::default()
        };
        assert_eq!(db.list_runs(&by_agent, 10).unwrap().len(), 2);
        assert_eq!(db.count_runs_since(&agent.id, 0).unwrap(), 2);
        assert_eq!(db.count_runs_since(&agent.id, now_ms() + 1000).unwrap(), 0);
        let newest = &db.list_runs(&by_agent, 1).unwrap()[0];
        assert_eq!(
            db.last_run_at(&agent.id).unwrap(),
            newest.finished_at,
            "when it ended"
        );

        // A run that is still going counts from its start.
        db.add_wakeup(&other.id, None, WakeReason::Manual).unwrap();
        let wakeup = db.pending_wakeups().unwrap().remove(0);
        let going = db.claim_wakeup(&wakeup).unwrap().unwrap();
        assert_eq!(db.last_run_at(&other.id).unwrap(), Some(going.created_at));
    }

    #[test]
    fn restart_recovery_fails_orphans_and_keeps_pending_wakeups() {
        let (_dir, db) = company_db();
        let agent = db.create_agent(new_agent("A", None)).unwrap();
        let task = db.create_task(new_task("t", Some(&agent.id))).unwrap();
        let later = db.create_task(new_task("later", Some(&agent.id))).unwrap();
        db.add_wakeup(&agent.id, Some(&task.id), WakeReason::Assignment)
            .unwrap();
        let wakeup = db.pending_wakeups().unwrap().remove(0);
        let run = db.claim_wakeup(&wakeup).unwrap().unwrap();
        db.mark_run_running(&run.id).unwrap();
        db.add_wakeup(&agent.id, Some(&later.id), WakeReason::Assignment)
            .unwrap();

        let orphans = db.fail_orphaned_runs().unwrap();
        assert_eq!(orphans.len(), 1);
        assert_eq!(orphans[0].id, run.id);
        assert_eq!(orphans[0].status, RunStatus::Failed);
        assert_eq!(orphans[0].error.as_deref(), Some("orphaned"));
        let late = db.mark_run_running(&orphans[0].id).unwrap();
        assert_eq!(
            late.status,
            RunStatus::Failed,
            "a late start brings no run back"
        );
        assert!(orphans[0].finished_at.is_some());
        assert_eq!(db.get_task(&task.id).unwrap().checkout_run_id, None);
        let pending = db.pending_wakeups().unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].task_id, Some(later.id));
        assert!(
            db.fail_orphaned_runs().unwrap().is_empty(),
            "nothing left to recover"
        );
    }

    #[test]
    fn restart_recovery_closes_the_claimed_but_not_started_crash_window() {
        let (_dir, db) = company_db();
        let agent = db.create_agent(new_agent("A", None)).unwrap();
        let task = db.create_task(new_task("queued", Some(&agent.id))).unwrap();
        db.add_wakeup(&agent.id, Some(&task.id), WakeReason::Assignment)
            .unwrap();
        let wakeup = db.pending_wakeups().unwrap().remove(0);
        let run = db.claim_wakeup(&wakeup).unwrap().unwrap();
        assert_eq!(run.status, RunStatus::Queued);

        let orphans = db.fail_orphaned_runs().unwrap();
        assert_eq!(orphans.len(), 1);
        assert_eq!(orphans[0].status, RunStatus::Failed);
        assert_eq!(db.get_task(&task.id).unwrap().checkout_run_id, None);
        assert!(db.pending_wakeups().unwrap().is_empty());
        assert_eq!(
            db.get_wakeup(&wakeup.id).unwrap().status,
            WakeupStatus::Done
        );
    }

    #[test]
    fn a_recorded_process_is_kept_on_the_orphan_error_when_it_could_not_be_killed() {
        let (_dir, db) = company_db();
        let agent = db.create_agent(new_agent("A", None)).unwrap();
        db.add_wakeup(&agent.id, None, WakeReason::Manual).unwrap();
        let wakeup = db.pending_wakeups().unwrap().remove(0);
        let run = db.claim_wakeup(&wakeup).unwrap().unwrap();
        db.mark_run_running(&run.id).unwrap();
        assert_eq!(db.run_process(&run.id).unwrap(), None);
        db.set_run_process(&run.id, 4242, "99").unwrap();
        assert_eq!(
            db.run_process(&run.id).unwrap(),
            Some((4242, "99".to_owned()))
        );
        let recorded = db.orphaned_processes().unwrap();
        assert_eq!(recorded.len(), 1);
        assert_eq!(recorded[0].run_id, run.id);
        assert_eq!(recorded[0].pid, 4242);
        assert_eq!(recorded[0].started_at, "99");

        db.note_run_error(&run.id, "could not kill process 4242: permission denied")
            .unwrap();
        let orphans = db.fail_orphaned_runs().unwrap();
        assert_eq!(
            orphans[0].error.as_deref(),
            Some("orphaned; could not kill process 4242: permission denied")
        );
        assert!(
            db.orphaned_processes().unwrap().is_empty(),
            "a finished run is not killed again"
        );
    }

    #[test]
    fn a_dropped_wakeup_is_no_longer_pending() {
        let (_dir, db) = company_db();
        let agent = db.create_agent(new_agent("A", None)).unwrap();
        db.add_wakeup(&agent.id, None, WakeReason::Manual).unwrap();
        let wakeup = db.pending_wakeups().unwrap().remove(0);
        db.drop_wakeup(&wakeup.id).unwrap();
        assert!(db.pending_wakeups().unwrap().is_empty());
    }

    #[test]
    fn a_finished_run_is_marked_seen_once_and_a_running_one_is_left_alone() {
        let (_dir, db) = company_db();
        let agent = db.create_agent(new_agent("A", None)).unwrap();
        db.add_wakeup(&agent.id, None, WakeReason::Manual).unwrap();
        let wakeup = db.pending_wakeups().unwrap().remove(0);
        let run = db.claim_wakeup(&wakeup).unwrap().unwrap();
        assert_eq!(run.seen_at, None, "a new run is unseen");

        let (still, changed) = db.mark_run_seen(&run.id).unwrap();
        assert!(
            (still.seen_at, changed) == (None, false),
            "queued: left alone"
        );
        db.mark_run_running(&run.id).unwrap();
        assert!(!db.mark_run_seen(&run.id).unwrap().1, "running: left alone");

        let failed = db.finish_run(&run.id, finish(RunStatus::Failed)).unwrap();
        assert_eq!(failed.seen_at, None, "a failed run is unseen");

        let (seen, changed) = db.mark_run_seen(&run.id).unwrap();
        let first = seen.seen_at.expect("set now");
        assert!(changed);
        assert_eq!(seen.updated_at, failed.updated_at, "nothing else changes");
        let (again, changed) = db.mark_run_seen(&run.id).unwrap();
        assert!(!changed, "a second call changes nothing");
        assert_eq!(again.seen_at, Some(first));
        assert!(db.pending_wakeups().unwrap().is_empty(), "wakes nothing");

        assert!(matches!(
            db.mark_run_seen(&RunId::from("nope".to_owned())),
            Err(StoreError::NotFound(_))
        ));
    }

    #[test]
    fn only_unseen_failed_runs_are_listed_with_that_filter() {
        let (_dir, db) = company_db();
        let agent = db.create_agent(new_agent("A", None)).unwrap();
        let other = db.create_agent(new_agent("B", None)).unwrap();
        let mut ids = Vec::new();
        for (owner, status) in [
            (&agent, Some(RunStatus::Failed)),
            (&agent, Some(RunStatus::Succeeded)),
            (&agent, Some(RunStatus::Cancelled)),
            (&other, Some(RunStatus::TimedOut)),
            (&agent, Some(RunStatus::Failed)),
            (&agent, None),
        ] {
            db.add_wakeup(&owner.id, None, WakeReason::Manual).unwrap();
            let wakeup = db.pending_wakeups().unwrap().remove(0);
            let run = db.claim_wakeup(&wakeup).unwrap().unwrap();
            if let Some(status) = status {
                db.finish_run(&run.id, finish(status)).unwrap();
            }
            ids.push(run.id);
        }
        // The newer failure has been opened; the older one has not.
        db.mark_run_seen(&ids[4]).unwrap();

        let unseen = RunFilter {
            unseen_failed: true,
            ..Default::default()
        };
        let listed: Vec<_> = db
            .list_runs(&unseen, 10)
            .unwrap()
            .into_iter()
            .map(|run| run.id)
            .collect();
        assert_eq!(listed, vec![ids[0].clone()], "only failed, not timed out");

        let of_agent = RunFilter {
            agent_id: Some(agent.id.clone()),
            unseen_failed: true,
            ..Default::default()
        };
        let listed: Vec<_> = db
            .list_runs(&of_agent, 10)
            .unwrap()
            .into_iter()
            .map(|run| run.id)
            .collect();
        assert_eq!(listed, vec![ids[0].clone()], "with the other filters");
        // A second unseen failure: newest first, and the limit applies.
        db.add_wakeup(&other.id, None, WakeReason::Manual).unwrap();
        let wakeup = db.pending_wakeups().unwrap().remove(0);
        let newest = db.claim_wakeup(&wakeup).unwrap().unwrap();
        db.finish_run(&newest.id, finish(RunStatus::Failed))
            .unwrap();
        let listed: Vec<_> = db
            .list_runs(&unseen, 10)
            .unwrap()
            .into_iter()
            .map(|run| run.id)
            .collect();
        assert_eq!(
            listed,
            vec![newest.id.clone(), ids[0].clone()],
            "newest first"
        );
        assert_eq!(db.list_runs(&unseen, 1).unwrap().len(), 1, "with the limit");
        assert_eq!(db.list_runs(&RunFilter::default(), 10).unwrap().len(), 7);
    }

    #[test]
    fn task_costs_add_priced_usage_and_never_turn_an_unknown_price_into_zero() {
        use crate::company::costs::{NewCost, NewEstimate};
        use zerohead_core::AdapterKind;

        let (_dir, db) = company_db();
        let agent = db.create_agent(new_agent("A", None)).unwrap();
        let run_for = |title: &str| {
            let task = db.create_task(new_task(title, Some(&agent.id))).unwrap();
            db.add_wakeup(&agent.id, Some(&task.id), WakeReason::Assignment)
                .unwrap();
            let wakeup = db.pending_wakeups().unwrap().remove(0);
            let run = db.claim_wakeup(&wakeup).unwrap().unwrap();
            db.finish_run(&run.id, finish(RunStatus::Succeeded))
                .unwrap();
            (task, run)
        };
        let cost = |run: &Run, cost_e7: Option<i64>| {
            db.insert_cost(&NewCost {
                run_id: &run.id,
                agent_id: &agent.id,
                adapter: AdapterKind::ClaudeCode,
                model: None,
                input_tokens: 10,
                output_tokens: 5,
                cost_e7,
            })
            .unwrap();
        };
        let (priced, priced_run) = run_for("priced");
        cost(&priced_run, Some(1_000_000));
        cost(&priced_run, Some(2_500_000));
        let (mixed, mixed_run) = run_for("mixed");
        cost(&mixed_run, Some(500_000));
        cost(&mixed_run, None);
        let (unpriced, unpriced_run) = run_for("unpriced");
        cost(&unpriced_run, None);
        let (estimated, estimated_run) = run_for("estimated");
        db.insert_estimate_if_unreported(&NewEstimate {
            run_id: &estimated_run.id,
            agent_id: &agent.id,
            adapter: AdapterKind::ClaudeCode,
            model: None,
            cost_e7: 9_000_000,
        })
        .unwrap();
        let (silent, _) = run_for("no usage at all");
        // A run with no task has no row either.
        db.add_wakeup(&agent.id, None, WakeReason::Manual).unwrap();
        let wakeup = db.pending_wakeups().unwrap().remove(0);
        let loose = db.claim_wakeup(&wakeup).unwrap().unwrap();
        cost(&loose, Some(7_000_000));

        let rows = db.task_costs().unwrap();
        let of = |id: &zerohead_core::TaskId| rows.iter().find(|row| &row.task_id == id);
        assert_eq!(rows.len(), 4, "{rows:?}");
        let row = of(&priced.id).unwrap();
        assert_eq!((row.cost_e7, row.unpriced), (Some(3_500_000), false));
        let row = of(&mixed.id).unwrap();
        assert_eq!((row.cost_e7, row.unpriced), (Some(500_000), true));
        let row = of(&unpriced.id).unwrap();
        assert_eq!((row.cost_e7, row.unpriced), (None, true));
        // An estimate is a charge, not a price.
        let row = of(&estimated.id).unwrap();
        assert_eq!((row.cost_e7, row.unpriced), (None, true));
        assert!(of(&silent.id).is_none());
    }

    /// A later run for the task that failed keeps it open, even when the earlier run that
    /// succeeded asks to close it afterwards (its `finish` is not under the tick's lock).
    #[test]
    fn only_the_newest_run_for_a_task_can_close_it() {
        let (_dir, db) = company_db();
        let agent = db.create_agent(new_agent("A", None)).unwrap();
        let task = db.create_task(new_task("t", Some(&agent.id))).unwrap();
        let claim = || {
            let wakeup = db.pending_wakeups().unwrap().remove(0);
            db.claim_wakeup(&wakeup).unwrap().unwrap()
        };
        db.add_wakeup(&agent.id, Some(&task.id), WakeReason::Assignment)
            .unwrap();
        let first = claim();
        let first = db
            .finish_run(&first.id, finish(RunStatus::Succeeded))
            .unwrap();
        db.add_wakeup(&agent.id, Some(&task.id), WakeReason::Comment)
            .unwrap();
        let second = claim();
        db.finish_run(&second.id, finish(RunStatus::Failed))
            .unwrap();

        assert!(db.auto_done_task(&first).unwrap().is_none());
        assert_eq!(db.get_task(&task.id).unwrap().status, TaskStatus::Todo);
    }

    #[test]
    fn the_done_note_comes_after_the_run_ended() {
        let (_dir, db) = company_db();
        let agent = db.create_agent(new_agent("A", None)).unwrap();
        let task = db.create_task(new_task("t", Some(&agent.id))).unwrap();
        db.add_wakeup(&agent.id, Some(&task.id), WakeReason::Assignment)
            .unwrap();
        let wakeup = db.pending_wakeups().unwrap().remove(0);
        let run = db.claim_wakeup(&wakeup).unwrap().unwrap();
        let mut run = db
            .finish_run(&run.id, finish(RunStatus::Succeeded))
            .unwrap();
        // A run whose end is recorded in the future stands in for one in the same millisecond.
        let finished = now_ms() + 60_000;
        run.finished_at = Some(finished);
        let (_task, note) = db.auto_done_task(&run).unwrap().unwrap();
        assert_eq!(note.created_at, finished + 1);
    }

    #[test]
    fn last_consumed_run_at_survives_more_than_twenty_failed_runs() {
        let (_dir, db) = company_db();
        let agent = db.create_agent(new_agent("A", None)).unwrap();
        for consumed_status in [RunStatus::Succeeded, RunStatus::Cancelled] {
            let task = db.create_task(new_task("t", Some(&agent.id))).unwrap();
            db.add_wakeup(&agent.id, Some(&task.id), WakeReason::Assignment)
                .unwrap();
            let w0 = db.pending_wakeups().unwrap().remove(0);
            let consumed = db.claim_wakeup(&w0).unwrap().unwrap();
            db.mark_run_running(&consumed.id).unwrap();
            let consumed = db
                .finish_run(&consumed.id, finish(consumed_status))
                .unwrap();
            let expected_ts = consumed.started_at.or(consumed.finished_at);
            assert!(expected_ts.is_some());

            // 25 subsequent failed runs must not crowd out the consumed run in SQL.
            for _ in 0..25 {
                db.add_wakeup(&agent.id, Some(&task.id), WakeReason::Manual)
                    .unwrap();
                let w = db.pending_wakeups().unwrap().remove(0);
                let r = db.claim_wakeup(&w).unwrap().unwrap();
                db.finish_run(&r.id, finish(RunStatus::Failed)).unwrap();
            }

            assert_eq!(
                db.last_consumed_run_at(&task.id, &RunId::new()).unwrap(),
                expected_ts
            );
            // Excluding the consumed run itself returns None when no earlier consumed run exists.
            assert_eq!(
                db.last_consumed_run_at(&task.id, &consumed.id).unwrap(),
                None
            );
        }
    }
}
