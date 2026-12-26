//! The scheduler: turns pending wakeups into runs, pumps each run's events to its log and to
//! subscribers, and cleans up when a run ends. Also restart recovery.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use serde_json::json;
use tokio::sync::mpsc::{self, Receiver};
use tokio_util::sync::CancellationToken;
use zerohead_core::{
    Actor, Agent, AgentId, AgentStatus, AgentTrust, Approval, CompanyId, Event, Project, Purpose,
    Run, RunEvent, RunId, RunOutcome, RunStatus, SandboxMode, SkillScope, Task, now_ms,
};
use zerohead_runner::{CancelHandle, McpEndpoint, RunHandle, RunPolicy, RunSpec, RunnerError};
use zerohead_store::{
    Admission, CompanyDb, RunFinish, RunRefusal, RunTargetInfo, StoredAttachment, SummaryKind,
    SummaryProblem, new_token,
};

use crate::agent_config;
use crate::chat_context;
use crate::fallback::{Resolution, ResolvedTarget};
use crate::memory::truncate_chars;
use crate::prompt::{self, LastRun, PROMPT_LAST_RUN_MAX_CHARS, TaskBrief};
use crate::run_lanes::{RunWait, Slot, StartCheck, has_own_copy};
use crate::run_log::RunLog;
use crate::{ActiveRun, Engine, EngineError, Result, RunContext, lock};

pub(crate) const HOUR_MS: i64 = 60 * 60 * 1000;

/// A run that has been claimed and is ready to start.
struct Planned {
    context: RunContext,
    token: String,
    cancel: CancelHandle,
    /// How long the agent may take.
    time_limit: Duration,
    agent: Agent,
    target: ResolvedTarget,
    prompt: String,
    /// Owner decisions in the prompt. They count as shown once the agent has started.
    decisions: Vec<Approval>,
    /// Where the agent runs, or why it can't.
    cwd: std::result::Result<PathBuf, String>,
    /// When the task should run in a per-task git worktree, prepared in `launch()` before
    /// `start_adapter` and `mark_started` (`plan/34` §2.4).
    worktree_target: Option<(Project, Task)>,
    /// The task's project, if any, used to select `DockerDriver` / `SshDriver` and enforce
    /// `low_trust_requires_sandbox` (`plan/34` §4).
    sandbox_project: Option<Project>,
    /// Disable native slash command parsing on Antigravity when a skill or command was expanded
    /// server-side.
    disable_slash_commands: bool,
    /// Invoked skill to log once the adapter actually starts (never before launch succeeds).
    invoked_skill_ref: Option<(String, SkillScope)>,
    /// What the run may do besides writing.
    policy: RunPolicy,
}

/// What [`Engine::brief`] works out for a run.
struct Brief {
    prompt: String,
    /// The working folder, or why there is none.
    cwd: std::result::Result<PathBuf, String>,
    worktree_target: Option<(Project, Task)>,
    sandbox_project: Option<Project>,
    disable_slash_commands: bool,
    invoked_skill_ref: Option<(String, SkillScope)>,
    policy: RunPolicy,
}

/// Why no agent was started.
struct StartError {
    words: String,
    refusal: Option<RunRefusal>,
}

impl From<String> for StartError {
    fn from(words: String) -> Self {
        Self {
            words,
            refusal: None,
        }
    }
}

impl Engine {
    /// One scheduler pass: creates heartbeat wakeups that are due, then starts a run for each
    /// active agent that has a pending wakeup and no run, up to the concurrent-run limit.
    pub async fn tick(&self) -> Result<()> {
        self.tick_at(now_ms()).await
    }

    /// Deterministic scheduler pass used by tests and administrative tooling that advances a
    /// virtual clock. Production callers should use [`Engine::tick`].
    pub async fn tick_at(&self, now: i64) -> Result<()> {
        let (launches, result) = self.pass(now).await;
        for launch in launches {
            launch.cancelled().await;
        }
        result
    }

    /// One scheduler pass without waiting for the launches it began. Each is over when its token
    /// is cancelled. Preparing a copy of a project or a container can take minutes, and the
    /// owner's next message must not wait for that. The claimed runs are in `active` before the
    /// lock is free, so whoever has it next counts them.
    pub(crate) async fn pass(&self, now: i64) -> (Vec<CancellationToken>, Result<()>) {
        let _one_at_a_time = self.inner.tick_lock.lock().await;
        let engine = self.clone();
        match tokio::task::spawn_blocking(move || engine.plan(now)).await {
            Ok((planned, error)) => (
                planned
                    .into_iter()
                    .map(|run| self.spawn_launch(run))
                    .collect(),
                error.map_or(Ok(()), Err),
            ),
            Err(error) => {
                self.abandon_unlaunched().await;
                (Vec::new(), Err(EngineError::Internal(error.to_string())))
            }
        }
    }

    /// Waits for the launches that are going on now.
    pub(crate) async fn launched(&self) {
        let launches = lock(&self.inner.launches).clone();
        for launch in launches {
            launch.cancelled().await;
        }
    }

    /// Launches a claimed run beside the scheduler. Whatever goes wrong in there, the run ends.
    fn spawn_launch(&self, planned: Planned) -> CancellationToken {
        let over = CancellationToken::new();
        {
            let mut launches = lock(&self.inner.launches);
            launches.retain(|launch| !launch.is_cancelled());
            launches.push(over.clone());
        }
        if let Some(active) = lock(&self.inner.active).get_mut(&planned.context.run_id) {
            active.launching = true;
        }
        let ends = over.clone().drop_guard();
        let engine = self.clone();
        tokio::spawn(async move {
            let _ends = ends;
            let (context, target) = (planned.context.clone(), planned.target.clone());
            let launch = engine.clone();
            let launched = tokio::spawn(async move { launch.launch(planned).await }).await;
            if let Err(error) = launched {
                let _ = tokio::task::spawn_blocking(move || {
                    let error = failed(format!("the launch broke off: {error}"));
                    let ended = (|| {
                        let db = engine.inner.store.company(&context.company_id)?;
                        engine.finish(&context, &target, &db, error, false, false)
                    })();
                    if let Err(error) = ended {
                        tracing::error!(run = %context.run_id, %error, "could not finish run");
                        lock(&engine.inner.active).remove(&context.run_id);
                    }
                })
                .await;
            }
        });
        over
    }

    /// A pass that broke off leaves the runs it claimed. They would hold their places and an
    /// update until the next start, so they end here. None of them started an agent.
    async fn abandon_unlaunched(&self) {
        let engine = self.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let left: Vec<ActiveRun> = lock(&engine.inner.active)
                .extract_if(|_, run| !run.launching)
                .map(|(_, run)| run)
                .collect();
            for run in left {
                let RunContext {
                    company_id, run_id, ..
                } = &run.context;
                let ended = (|| {
                    let db = engine.inner.store.company(company_id)?;
                    let why = failed("the scheduler broke off".into());
                    let (run, _) = db.finish_and_settle(run_id, why, false)?;
                    engine.after_run(company_id, &db, &run, false)
                })();
                if let Err(error) = ended {
                    tracing::error!(run = %run_id, %error, "could not finish run");
                }
            }
        })
        .await;
    }

    /// Restart recovery. Call once before `start`. A run the previous server left `queued` or
    /// `running` has its recorded process tree killed when that same process is still alive,
    /// then becomes `failed` with error `orphaned`. A kill that fails is written onto the error
    /// and does not stop recovery. Checkouts are released and tasks get a system comment.
    /// Pending wakeups are kept.
    pub fn recover(&self) -> Result<()> {
        // A routine's due time that passed while the server was off is not made up.
        self.routines_after_start(now_ms())?;
        for company in self.inner.store.list_companies()? {
            let db = self.inner.store.company(&company.id)?;
            for id in db.interrupted_automations()? {
                self.finish_approval(
                    &company.id,
                    &id,
                    zerohead_core::ApprovalDecision::Approved,
                    None,
                    Some(zerohead_store::Provisioned::Interrupted),
                )?;
            }
            self.kill_orphaned_processes(&db);
            self.kill_orphaned_runtimes(&db);
            // A run lost in a crash may have spent money without reporting it. It is charged
            // before it is marked failed, so a second crash cannot lose the charge, and the
            // charge is written once however often recovery runs. A run that was only queued
            // never started an agent.
            for run in db.unfinished_runs()? {
                if run.started_at.is_some() {
                    self.estimate_unreported(
                        &company.id,
                        &db,
                        &run.id,
                        &run.agent_id,
                        run.effective_adapter,
                        run.effective_model.as_deref(),
                    );
                }
            }
            for run in db.fail_orphaned_runs()? {
                tracing::warn!(run = %run.id, "run was orphaned by a restart");
                self.after_run(&company.id, &db, &run, false)?;
            }
        }
        Ok(())
    }

    /// Kills processes a crash left behind. One failure is recorded on that run and recovery
    /// moves on to the next process and then to marking the runs failed.
    fn kill_orphaned_processes(&self, db: &CompanyDb) {
        let recorded = match db.orphaned_processes() {
            Ok(recorded) => recorded,
            Err(error) => {
                tracing::error!(%error, "could not list agent processes left by a restart");
                return;
            }
        };
        for process in recorded {
            let Some(started) =
                zerohead_runner::platform::ProcessStartedAt::from_persist(&process.started_at)
            else {
                let note = format!(
                    "could not kill process {}: start time \"{}\" is not a process start time",
                    process.pid, process.started_at
                );
                record_kill_failure(db, &process.run_id, &note);
                continue;
            };
            match zerohead_runner::platform::kill_process_tree(process.pid, started) {
                Ok(true) => tracing::warn!(
                    run = %process.run_id,
                    pid = process.pid,
                    "killed an agent process left behind by a restart"
                ),
                Ok(false) => tracing::info!(
                    run = %process.run_id,
                    pid = process.pid,
                    "agent process left by a restart was already gone"
                ),
                Err(error) => {
                    let note = format!("could not kill process {}: {error}", process.pid);
                    tracing::error!(
                        run = %process.run_id,
                        pid = process.pid,
                        %error,
                        "could not kill an agent process left behind by a restart"
                    );
                    record_kill_failure(db, &process.run_id, &note);
                }
            }
        }
    }

    /// Kills external sandbox runtimes (e.g. Docker containers) left behind by a crash (`plan/34` §4.2).
    fn kill_orphaned_runtimes(&self, db: &CompanyDb) {
        let recorded = match db.orphaned_runtimes() {
            Ok(recorded) => recorded,
            Err(error) => {
                tracing::error!(%error, "could not list sandbox runtimes left by a restart");
                return;
            }
        };
        for rt in recorded {
            if rt.kind == "docker" {
                match std::process::Command::new("docker")
                    .args(["rm", "-f", &rt.handle])
                    .output()
                {
                    Ok(out) if out.status.success() => tracing::warn!(
                        run = %rt.run_id,
                        container = %rt.handle,
                        "removed an orphaned Docker container left behind by a restart"
                    ),
                    Ok(out) => {
                        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
                        if !stderr.contains("No such container") {
                            let note =
                                format!("could not remove container {}: {stderr}", rt.handle);
                            record_kill_failure(db, &rt.run_id, &note);
                        }
                    }
                    Err(error) => {
                        let note = format!("could not remove container {}: {error}", rt.handle);
                        record_kill_failure(db, &rt.run_id, &note);
                    }
                }
            }
        }
    }

    fn plan(&self, now: i64) -> (Vec<Planned>, Option<EngineError>) {
        // Spend that could not be recorded is recorded whenever it can be, held or not.
        self.store_pending_faults();
        // Held by an update, or on trial after one: the pass claims nothing and changes no
        // wakeup (`update.rs`). It runs under `tick_lock`, as does the hold, so this cannot
        // change mid-pass.
        if self.start_blocked() {
            // A routine due now makes nothing and says why; it starts no run.
            self.run_routines(now, true);
            return (vec![], None);
        }
        let transitions = match self.sync_usage_limits(now) {
            Ok(transitions) => transitions,
            Err(error) => {
                tracing::error!(%error, "could not read subscription usage; no runs will start");
                return (vec![], None);
            }
        };
        if let Err(error) = self.publish_usage_transitions(&transitions) {
            tracing::error!(%error, "could not publish a usage limit; no runs will start");
            return (vec![], None);
        }
        // Before the companies' runs, and whatever room there is for runs: a routine's task only
        // makes a wakeup, which the pass below plans under every rule.
        self.run_routines(now, false);
        self.detect_spend_anomalies(now);
        let mut planned = Vec::new();
        let companies = match self.inner.store.list_companies() {
            Ok(companies) => companies,
            Err(error) => return (planned, Some(error.into())),
        };
        for company in companies {
            let db = match self.inner.store.company(&company.id) {
                Ok(db) => db,
                Err(error) => return (planned, Some(error.into())),
            };
            // Whatever room there is, so nothing that ended is forgotten.
            self.sweep_work(&company.id, &db, now);
            match db.bot_chats_on() {
                // With no place left the pass still looks for a message of the owner, whichever
                // company it is in.
                Ok(chats_on) if self.slot(chats_on).is_some() => {
                    if let Err(error) =
                        self.plan_company(&company.id, &db, now, chats_on, &mut planned)
                    {
                        return (planned, Some(error));
                    }
                }
                Ok(_) => {}
                Err(error) => tracing::error!(
                    company = %company.id,
                    %error,
                    "could not read whether chats are on; no runs will start for this company"
                ),
            }
            self.publish_root_updates(&company.id, &db);
            self.announce_changed_chats(&company.id, &db);
        }
        (planned, None)
    }

    pub(crate) fn publish_root_updates(&self, company: &CompanyId, db: &CompanyDb) {
        match db.take_root_updates() {
            Ok(updates) => {
                for (root, item) in updates {
                    self.publish(company, Event::RootUpdated { root });
                    if let Some(item) = item {
                        self.publish(
                            company,
                            Event::InboxUpdated {
                                item: Box::new(item),
                            },
                        );
                    }
                }
            }
            Err(error) => tracing::warn!(%error,"Could not announce a run limit"),
        }
    }

    pub fn continue_root(
        &self,
        p: zerohead_core::RootsContinueParams,
    ) -> Result<zerohead_core::RootView> {
        let db = self.inner.store.company(&p.company_id)?;
        let view = db
            .extend_run_root(p.root_id.as_str(), p.expected_revision, &p.request_id)?
            .view()?;
        self.publish_root_updates(&p.company_id, &db);
        self.inner.wake_scheduler.notify_one();
        Ok(view)
    }

    fn plan_company(
        &self,
        company_id: &CompanyId,
        db: &CompanyDb,
        now: i64,
        chats_on: bool,
        planned: &mut Vec<Planned>,
    ) -> Result<()> {
        let mut agents: HashMap<AgentId, Agent> = HashMap::new();
        let limit = i64::from(self.runs_per_hour());
        for mut agent in db.list_agents()? {
            let since = now - HOUR_MS;
            let run_count = db.count_runs_since(&agent.id, since)?;
            if run_count >= limit {
                // A limit of zero counts no runs, so there is no oldest run to pin `until` to.
                // Keep a stamp that is still in the future; otherwise every tick would write a
                // new `agent.rate_limited` row. When that stamp passes, one new hour is recorded.
                let until = match db.nth_run_since(&agent.id, since, 0)? {
                    Some(oldest) => oldest + HOUR_MS,
                    None => match agent.limited_until {
                        Some(existing) if existing > now => existing,
                        _ => now + HOUR_MS,
                    },
                };
                if agent.limited_until != Some(until) {
                    agent = db.record_rate_limit(&agent.id, until, limit)?;
                    self.publish(
                        company_id,
                        Event::AgentUpdated {
                            agent: agent.clone(),
                        },
                    );
                }
            } else if agent.limited_until.is_some() {
                agent = db.set_agent_limited_until(&agent.id, None)?;
                self.publish(
                    company_id,
                    Event::AgentUpdated {
                        agent: agent.clone(),
                    },
                );
            }
            // Never during a run: a run longer than the interval must not queue the next one.
            // Where chats are on, only ordinary work counts: talking does not put a check-in off.
            let last = match agent.heartbeat_interval_s {
                Some(_) if chats_on => db.last_worked_at(&agent.id)?,
                Some(_) => db.last_run_at(&agent.id)?,
                None => None,
            };
            let version = db.heartbeat_set_at(&agent.id)?;
            if heartbeat_due(&agent, last, version, now)
                && !if chats_on {
                    db.is_working(&agent.id)?
                } else {
                    db.has_active_run(&agent.id)?
                }
                && let Some(interval) = agent.heartbeat_interval_s
            {
                db.heartbeat(
                    &agent.id,
                    version,
                    last.unwrap_or(agent.created_at).max(version) + interval * 1000,
                )?;
            }
            let agent = match self.apply_holds(company_id, db, &agent, now) {
                Ok(agent) => agent,
                Err(error) => {
                    tracing::error!(
                        company = %company_id,
                        %error,
                        "could not check budgets; no runs will start for this company"
                    );
                    return Ok(());
                }
            };
            agents.insert(agent.id.clone(), agent);
        }

        // While spend could not be recorded nothing starts here; every agent shows why.
        match self.fault_in(company_id, db) {
            Ok(None) => {}
            Ok(Some(_)) => return Ok(()),
            Err(error) => {
                tracing::error!(
                    company = %company_id,
                    %error,
                    "could not read the spend fault; no runs will start for this company"
                );
                return Ok(());
            }
        }

        self.plan_wakeups(company_id, db, now, chats_on, planned, &agents)
    }

    /// One run per wakeup, oldest first. An agent's other wakeups wait for its next run, or where
    /// chats are on for the next run in their lane. `agents` is the list read at the start of this
    /// pass; the wakeups are read now.
    fn plan_wakeups(
        &self,
        company_id: &CompanyId,
        db: &CompanyDb,
        now: i64,
        chats_on: bool,
        planned: &mut Vec<Planned>,
        agents: &HashMap<AgentId, Agent>,
    ) -> Result<()> {
        // Then the last run of a start, which is kept for telling the owner what came out.
        let ready = db
            .ready_wakeups()?
            .into_iter()
            .map(|wakeup| (wakeup, false));
        let last = db
            .ready_final_answers()?
            .into_iter()
            .map(|wakeup| (wakeup, true));
        for (wakeup, last_run) in ready.chain(last) {
            if self.slot(chats_on).is_none() {
                break;
            }
            let Some(agent) = agents.get(&wakeup.agent_id).cloned() else {
                // An agent created, and woken, after this pass listed the agents is missing from
                // the list but not gone: its wakeup waits for the next pass. Only a wakeup whose
                // agent no longer exists is dropped.
                // An archived or deleted agent's wakeup is dropped too: nothing runs it.
                match db.get_agent(&wakeup.agent_id) {
                    Ok(agent) if agent.archived_at.is_some() || agent.deleted_at.is_some() => {
                        db.drop_wakeup(&wakeup.id)?
                    }
                    Ok(_) => {}
                    Err(zerohead_store::StoreError::NotFound(_)) => db.drop_wakeup(&wakeup.id)?,
                    Err(error) => return Err(error.into()),
                }
                continue;
            };
            let task = match &wakeup.task_id {
                Some(task_id) => match db.get_task(task_id) {
                    Ok(task) => Some(task),
                    Err(zerohead_store::StoreError::NotFound(_)) => {
                        db.drop_wakeup(&wakeup.id)?;
                        continue;
                    }
                    Err(error) => return Err(error.into()),
                },
                None => None,
            };
            if task.as_ref().is_some_and(|task| {
                task.kind == zerohead_core::TaskKind::Personal
                    || matches!(
                        task.status,
                        zerohead_core::TaskStatus::Done | zerohead_core::TaskStatus::Cancelled
                    )
            }) {
                db.drop_wakeup(&wakeup.id)?;
                continue;
            }
            if let Some(task) = &task
                && task.assignee_agent_id.as_ref() != Some(&agent.id)
                && !asked_about_team_task(db, task, &agent.id)?
            {
                // The task went to someone else before the agent got to it. A team's task runs
                // only for the agent asked about it, while it is still the agent above
                // (`plan/22` milestone 3); nobody else up the chain is woken in its place.
                db.drop_wakeup(&wakeup.id)?;
                continue;
            }
            let Some(input) = db.waiting_input(&wakeup.id)? else {
                continue;
            };
            let Some(slot) = self.slot(input.for_owner()) else {
                continue;
            };
            let tools = match crate::chat_options::for_task(db, &agent, task.as_ref()) {
                Ok(tools) => tools,
                Err(error) => {
                    tracing::error!(%error, wakeup = %wakeup.id, "could not read chat options, leaving this input waiting");
                    continue;
                }
            };
            let check =
                self.check_start(company_id, db, &tools, task.as_ref(), &wakeup, &input, now);
            if let Some(kind) = input.summary
                && let Some(problem) = summary_problem(kind, &check)
            {
                // It ends here, without a run. A reply that waited for it is next.
                db.skip_summary(&wakeup.id, problem)?;
                self.inner.wake_scheduler.notify_one();
                continue;
            }
            let (target, folder) = match check {
                Ok(StartCheck::Go { target, .. })
                    if input.summary.is_some() && !can_summarise(target.adapter) =>
                {
                    // Only the bot's fallback tool cannot. Its own one is back later.
                    continue;
                }
                Ok(StartCheck::Go { target, folder }) => (*target, folder),
                Ok(StartCheck::Wait(why)) => {
                    self.note_wait(company_id, db, &agent, &why, now);
                    continue;
                }
                Ok(StartCheck::Exhausted) => {
                    if !wakeup.attempted_fallbacks.is_empty() {
                        let last_run = db.finalize_exhausted_wakeup(&wakeup)?;
                        if last_run.is_none() {
                            continue;
                        }
                        if let Some(task_id) = &wakeup.task_id {
                            let error_text = last_run
                                .as_ref()
                                .and_then(|r| r.error.as_deref())
                                .unwrap_or("all fallback models failed or were unavailable");
                            let body = format!(
                                "Run failed: {error_text}. It will not be retried automatically."
                            );
                            let _ = self.add_comment(company_id, &Actor::System, task_id, &body);
                            if let Ok(task) = db.get_task(task_id) {
                                self.publish(company_id, Event::TaskUpdated { task });
                            }
                        }
                    } else {
                        db.drop_wakeup(&wakeup.id)?;
                    }
                    continue;
                }
                Err(error) => {
                    tracing::error!(
                        %error,
                        agent = %agent.id,
                        "could not check whether a run may start; it does not start"
                    );
                    continue;
                }
            };
            let target_info = RunTargetInfo {
                target_key: target.target_key.clone(),
                effective_adapter: Some(target.adapter),
                effective_model: target.model.clone(),
                effective_effort: target.effort.clone(),
                fallback_reason: target.fallback_reason,
                fallback_index: target.fallback_index,
                model_source: Some(target.model_source),
            };
            let (_, from, to) = crate::budgets::month_bounds(now);
            let admission = Admission {
                now,
                month: (from, to),
                runs_per_hour: i64::from(self.runs_per_hour()),
                run_timeout_ms: i64::try_from(self.inner.config.run_timeout.as_millis())
                    .unwrap_or(i64::MAX),
                owner_slot: slot == Slot::Owner,
                shared_folder: folder.as_deref(),
            };
            // Checks everything once more and the task out. `None` means that something changed or
            // another run still holds the task: try again later.
            let admitted = {
                // Held meanwhile, so a fault that only memory knows cannot come in between.
                let faults = lock(&self.inner.spend_faults);
                if faults.contains_key(company_id) {
                    return Ok(());
                }
                if let Some(chat) = task
                    .as_ref()
                    .filter(|t| chats_on && t.kind == zerohead_core::TaskKind::Chat)
                {
                    db.admit_chat(
                        &wakeup,
                        &target_info,
                        &admission,
                        last_run,
                        tools.selected.adapter,
                        chat,
                    )?
                } else if last_run {
                    db.admit_final_answer(&wakeup, &target_info, &admission)?
                } else {
                    db.admit_run(&wakeup, &target_info, &admission)?
                }
            };
            let Some(admitted) = admitted else {
                continue;
            };
            let run = admitted.run;
            if target.fallback_index.is_some() {
                let _ = db.add_activity(
                    &Actor::System,
                    "run.fallback_selected",
                    "run",
                    run.id.as_str(),
                    json!({
                        "agent_id": agent.id,
                        "primary_adapter": tools.selected.adapter,
                        "effective_adapter": target.adapter,
                        "effective_model": target.model,
                        "effective_effort": target.effort,
                        "fallback_reason": target.fallback_reason,
                        "fallback_index": target.fallback_index,
                        "model_source": target.model_source,
                    }),
                );
            }
            let cause = match db.run_cause(&run.id) {
                Ok(cause) => cause.into(),
                Err(error) => {
                    // Claimed and not in `active` yet, so nobody else would ever end it.
                    db.finish_run(&run.id, failed(error.to_string()))?;
                    return Err(error.into());
                }
            };
            let mut context = RunContext {
                thread: None,
                cause,
                company_id: company_id.clone(),
                run_id: run.id,
                agent_id: agent.id.clone(),
                task_id: wakeup.task_id,
                source_note_path: None,
                cwd: None,
            };
            // From here it has its place, can be stopped, and holds an update.
            let (token, cancel) = (new_token(), CancelHandle::new());
            lock(&self.inner.active).insert(
                context.run_id.clone(),
                ActiveRun {
                    reply: (chats_on && context.cause.purpose == "chat")
                        .then(crate::chat_stream::Reply::default),
                    context: context.clone(),
                    token: token.clone(),
                    cancel: cancel.clone(),
                    started: false,
                    clock: now,
                    owner_slot: slot == Slot::Owner,
                    launching: false,
                    step: zerohead_core::WorkStep::Thinking,
                    asking: false,
                    told: (zerohead_core::WorkStep::Thinking, false),
                    step_told: 0,
                },
            );
            // A stop between the admission and the line above found no run to cancel. One from here
            // on does. Nothing was prepared yet, so this costs nothing.
            let called_off = match db.is_called_off(&context.run_id) {
                Ok(false) => None,
                Ok(true) => Some(RunFinish {
                    status: RunStatus::Cancelled,
                    exit_code: None,
                    error: Some("cancelled".into()),
                    result_text: None,
                }),
                Err(error) => Some(failed(error.to_string())),
            };
            if let Some(finish) = called_off {
                self.finish(&context, &target, db, finish, false, false)?;
                continue;
            }
            // Without an answer the run could write a thread's words where the whole bot reads them.
            let known =
                crate::bot_files::RunThread::of_run(db, &context.run_id).and_then(|thread| {
                    context.thread = thread;
                    Ok(db.claimed_approval_notes(&context.run_id)?)
                });
            let notes = match known {
                Ok(notes) => notes,
                Err(error) => {
                    self.finish(
                        &context,
                        &target,
                        db,
                        failed(error.to_string()),
                        false,
                        false,
                    )?;
                    continue;
                }
            };
            let brief = if input.summary.is_some() {
                self.summary_brief(&context, db, &agent, target.adapter)
            } else {
                self.brief(
                    &mut context,
                    db,
                    &agent,
                    target.adapter,
                    task,
                    &notes,
                    chats_on,
                )
            };
            match brief {
                Ok(Brief {
                    prompt,
                    cwd,
                    worktree_target,
                    sandbox_project,
                    disable_slash_commands,
                    invoked_skill_ref,
                    policy,
                }) => {
                    // What the run is, for its tools. It has its folder once that is ready.
                    if let Some(active) = lock(&self.inner.active).get_mut(&context.run_id) {
                        active.context = context.clone();
                    }
                    planned.push(Planned {
                        context,
                        token,
                        cancel,
                        time_limit: Duration::from_millis(
                            u64::try_from(admitted.time_limit_ms).unwrap_or_default(),
                        ),
                        agent,
                        target,
                        prompt,
                        decisions: notes,
                        cwd,
                        worktree_target,
                        sandbox_project,
                        disable_slash_commands,
                        invoked_skill_ref,
                        policy,
                    });
                }
                // The run is already claimed, so it must not be left queued.
                Err(error) => self.finish(
                    &context,
                    &target,
                    db,
                    failed(error.to_string()),
                    false,
                    false,
                )?,
            }
        }
        Ok(())
    }

    /// Shows on the agent what a pass found in the way of its next run.
    fn note_wait(
        &self,
        company_id: &CompanyId,
        db: &CompanyDb,
        agent: &Agent,
        why: &RunWait,
        now: i64,
    ) {
        let stopped = matches!(why, RunWait::BudgetReached { .. });
        let shown = match why {
            RunWait::BudgetReached { .. } => agent.budget_blocked,
            RunWait::BudgetReserved { .. } | RunWait::SandboxRequired => false,
            _ => true,
        };
        if !shown && let Err(error) = self.apply_holds(company_id, db, agent, now) {
            tracing::error!(%error, agent = %agent.id, "could not show why an agent waits");
        }
        if stopped && let Err(error) = self.note_budget_blocks(company_id, db, agent, now) {
            tracing::error!(%error, agent = %agent.id, "could not record a budget block");
        }
    }

    /// What the run of a summary gets: the messages, and nothing of the bot's own.
    fn summary_brief(
        &self,
        context: &RunContext,
        db: &CompanyDb,
        agent: &Agent,
        adapter: zerohead_core::AdapterKind,
    ) -> Result<Brief> {
        let work = db.summary_work(&context.run_id)?;
        let Some(prompt) = chat_context::summary_prompt(db, &work, adapter) else {
            db.refuse_run(&context.run_id, RunRefusal::PromptTooLong)?;
            return Err(EngineError::Invalid(
                "The messages are too long for a summary.".into(),
            ));
        };
        Ok(Brief {
            prompt,
            // The runner makes an empty folder of its own for it.
            cwd: self.own_folder(context, agent),
            worktree_target: None,
            sandbox_project: None,
            disable_slash_commands: true,
            invoked_skill_ref: None,
            policy: RunPolicy::Summary,
        })
    }

    /// The folder an agent works in without a project, and each of its threads in one under it.
    /// The name is the thread's ID from the database.
    fn own_folder(
        &self,
        context: &RunContext,
        agent: &Agent,
    ) -> std::result::Result<PathBuf, String> {
        let company_dir = self.inner.store.company_dir(&context.company_id);
        let mut folder = company_dir.join("agents").join(agent.id.as_str());
        if let Some(thread) = &context.thread {
            folder = folder
                .join("threads")
                .join(zerohead_memory::ThreadIdentity::thread_id(thread));
        }
        match std::fs::create_dir_all(&folder) {
            Ok(()) => Ok(folder),
            Err(error) => Err(format!("could not create {}: {error}", folder.display())),
        }
    }

    /// The prompt, working folder, optional worktree target, and invoked-skill metadata for a run.
    #[allow(clippy::too_many_arguments)]
    fn brief(
        &self,
        context: &mut RunContext,
        db: &CompanyDb,
        agent: &Agent,
        effective_adapter: zerohead_core::AdapterKind,
        task: Option<Task>,
        approvals: &[Approval],
        chats_on: bool,
    ) -> Result<Brief> {
        let company_id = &context.company_id;
        let run_id = &context.run_id;
        let project = match task.as_ref().and_then(|task| task.project_id.as_ref()) {
            Some(project_id) => Some(db.get_project(project_id)?),
            None => None,
        };
        let worktree_target = match (&project, &task) {
            (Some(project), Some(task)) if has_own_copy(task, agent, project) => {
                Some((project.clone(), task.clone()))
            }
            _ => None,
        };
        let cwd = match &project {
            Some(project) => {
                if project.path.trim().is_empty() {
                    Err(format!(
                        "project \"{}\" has no local folder set yet; attach one in Projects",
                        project.name
                    ))
                } else {
                    let folder = PathBuf::from(&project.path);
                    if folder.is_dir() {
                        Ok(folder)
                    } else {
                        Err(format!(
                            "the project folder {} does not exist",
                            project.path
                        ))
                    }
                }
            }
            // Without a project the agent works in its own folder.
            None => self.own_folder(context, agent),
        };
        let talk = match &task {
            Some(task) if chats_on && task.kind == zerohead_core::TaskKind::Chat => {
                Some(db.chat_for_run(run_id)?)
            }
            _ => None,
        };
        let brief = match task {
            Some(mut task) => {
                // With chats on a bot is given its chat by the entries, and a captured note
                // belongs only to the work its message caused.
                let mut comments = match &talk {
                    Some(talk) => chat_context::commands(talk),
                    None => db.prompt_comments(&task.id)?,
                };
                // The owner gave it work that a bot with low trust did for it. It gets what was
                // asked, and what the owner and it wrote itself.
                let kept = db
                    .kept_back(run_id, std::slice::from_ref(&task.id))?
                    .remove(&task.id);
                if let Some(kept) = &kept {
                    task.title = kept
                        .title
                        .clone()
                        .unwrap_or_else(|| "Work of another bot".into());
                    task.description = kept.brief.clone().unwrap_or_default();
                    comments.retain(|comment| {
                        comment.author.agent_id().is_none_or(|by| by == &agent.id)
                    });
                }
                context.source_note_path = if chats_on {
                    crate::action_policy::source_note_of_run(db, run_id, &task)?
                } else {
                    crate::action_policy::source_note_path(&task, &comments)
                };
                let is_chat = task.kind == zerohead_core::TaskKind::Chat;
                let chat_turns = if is_chat && talk.is_none() {
                    build_chat_turns(db, &task.id, &agent.id, &comments)
                } else {
                    Vec::new()
                };
                let sandboxed = project
                    .as_ref()
                    .is_some_and(|project| project.sandbox_mode != SandboxMode::Local);
                let files = match &talk {
                    Some(_) => db.chat_files_for_run(run_id)?,
                    None => {
                        let mut files = db.list_attachments(&task.id, None)?;
                        if kept.is_some() {
                            files.retain(|file| {
                                file.attachment.run_id.is_none()
                                    || file.attachment.agent_id.as_ref() == Some(&agent.id)
                            });
                        }
                        // A reply that goes on as this task had the files of its chat.
                        if chats_on && let Some(reply) = db.continued_reply(&task.id)? {
                            files.extend(db.chat_files_for_run(&reply)?);
                        }
                        files
                    }
                };
                let task_attachments =
                    load_task_attachments(self, company_id, db, files, sandboxed);
                Some(TaskBrief {
                    comments,
                    blockers: if is_chat {
                        Vec::new()
                    } else {
                        let mut blockers = db.blockers_of(&task.id)?;
                        blockers.retain(|b| b.kind != zerohead_core::TaskKind::Personal);
                        // A title of another conversation stays there, as in `task_get`.
                        let ids: Vec<_> = blockers.iter().map(|b| b.id.clone()).collect();
                        let hidden = db.hidden_tasks(run_id, &ids)?;
                        for blocker in &mut blockers {
                            if hidden.contains(&blocker.id) {
                                blocker.title = "Work from another conversation".into();
                            }
                        }
                        blockers
                    },
                    last_run: if is_chat || kept.is_some() {
                        None
                    } else {
                        last_run(db, &task)
                    },
                    team: if is_chat {
                        None
                    } else {
                        team_task_brief(db, &task, &agent.id)?
                    },
                    chat_turns,
                    task_attachments,
                    task,
                })
            }
            None => None,
        };
        // The files of the agent are compared before every run. The run gets the approved texts
        // whatever is found.
        self.compare_bot_files(company_id, &agent.id);
        // The team folders of memory it reaches (`plan/22` §6). When they cannot be read the
        // prompt shows no team's page, and the run still starts.
        let team_memory = match crate::memory::TeamMemory::for_agent(db, agent) {
            Ok(team_memory) => Some(team_memory),
            Err(error) => {
                tracing::warn!(%error, agent = %agent.id, "could not read the teams of a memory");
                None
            }
        };
        let said = talk.as_ref().map(chat_context::what_was_said);
        let last_consumed_run_at = if talk.is_some() {
            // The run has its own messages and no others, so none of their commands is used up.
            Some(i64::MIN)
        } else {
            brief
                .as_ref()
                .and_then(|b| db.last_consumed_run_at(&b.task.id, run_id).ok().flatten())
        };
        let memory = self.memory_brief(
            company_id,
            db,
            agent,
            effective_adapter,
            brief.as_ref().map(|b| &b.task),
            brief.as_ref().map_or(&[], |b| b.comments.as_slice()),
            team_memory.as_ref(),
            last_consumed_run_at,
            said.as_ref(),
        );
        let invoked_skill_ref = memory.as_ref().and_then(|m| m.invoked_skill_ref.clone());
        let disable_slash_commands = memory.as_ref().is_some_and(|m| m.invoked_skill.is_some());
        // A grant (explicit or from the company setting) is read once per run, for the standing
        // line about outside tools. A failure leaves no line, never a failed run.
        let connectors = db
            .effective_connector_grants(Some(&agent.id))
            .is_ok_and(|grants| !grants.is_empty());
        let notes = context.thread.as_ref().map_or_else(String::new, |thread| {
            self.thread_notes(company_id, &agent.id, thread)
                .unwrap_or_else(|error| {
                    tracing::warn!(%error, agent = %agent.id, "could not read the notes of a thread");
                    String::new()
                })
        });
        let can_ask = chats_on && !context.cause.final_answer && {
            let settings = db.handoff_settings()?;
            settings.mode != zerohead_core::HandoffMode::Off && !settings.paused
        };
        if let (Some(talk), Some(brief)) = (&talk, &brief) {
            let answer_only = db.answer_only(run_id)?;
            let main = talk.chat.is_main && !answer_only;
            let (threads, work) = if main {
                (
                    self.threads_for_prompt(company_id, db, talk)?,
                    Self::work_for_prompt(db, talk)?,
                )
            } else {
                (Vec::new(), Vec::new())
            };
            let teams = team_briefs(db, &agent.id).unwrap_or_default();
            let has_reports = !teams.is_empty()
                || db
                    .agents_below(&agent.id)
                    .is_ok_and(|below| !below.is_empty());
            // Only a new bot's introduction has one. It is over when older messages are.
            let new = talk.chat.generation == 1 && !talk.left_out && talk.chat.summary.is_none();
            let named = if main {
                db.threads_named_in(&talk.chat.task_id, &chat_context::owner_words(talk))?
            } else {
                Vec::new()
            };
            let prompt = chat_context::Conversation {
                voice: &db.bot(&agent.id)?.voice,
                answer_only,
                agent,
                read: talk,
                last_run: context.cause.final_answer,
                named: &named,
                about: if new { &brief.task.description } else { "" },
                approvals,
                memory: memory.as_ref(),
                connectors,
                notes: &notes,
                files: &brief.task_attachments,
                work: &work,
                threads: &threads,
                teams: &teams,
                has_reports,
                full_subagent_control: db
                    .effective_full_subagent_control(&agent.id)
                    .unwrap_or(false),
                asks: &db.asks_of_chat(&talk.chat.task_id)?,
                can_ask,
            }
            .prompt(db, effective_adapter);
            let Some(prompt) = prompt else {
                db.refuse_run(run_id, RunRefusal::PromptTooLong)?;
                return Err(EngineError::Invalid(chat_context::too_long(
                    effective_adapter,
                )));
            };
            return Ok(Brief {
                prompt,
                cwd,
                worktree_target,
                sandbox_project: project,
                disable_slash_commands,
                invoked_skill_ref,
                policy: if answer_only {
                    RunPolicy::BotAnswerOnly
                } else {
                    RunPolicy::Normal
                },
            });
        }
        // The teams it is the agent above of (`plan/22`), so it knows whom it may move. Read
        // once per run; a failure leaves the section out, never fails the run.
        let teams = team_briefs(db, &agent.id).unwrap_or_default();
        let has_reports = if teams.is_empty() {
            db.agents_below(&agent.id)
                .is_ok_and(|below| !below.is_empty())
        } else {
            true
        };
        let attached_projects = if brief
            .as_ref()
            .is_some_and(|b| b.task.kind == zerohead_core::TaskKind::Chat)
        {
            Vec::new()
        } else {
            attached_project_briefs(db, agent)
        };
        let full_subagent_control = db
            .effective_full_subagent_control(&agent.id)
            .unwrap_or(false);
        let voice = db.bot(&agent.id)?.voice;
        let mut prompt = prompt::build_with_managing(
            agent,
            &voice,
            brief.as_ref(),
            approvals,
            memory.as_ref(),
            connectors,
            &teams,
            has_reports,
            &attached_projects,
            full_subagent_control,
        );
        // Work a thread made. There is none while chats are off.
        prompt::thread_notes_section(&mut prompt, &notes);
        if chats_on && let Some(brief) = &brief {
            if let Some(asked) = db.asked_for(&brief.task.id)? {
                prompt::asked_section(&mut prompt, &asked);
            }
            if can_ask {
                prompt.push_str(prompt::ASK_NOTE);
            }
            // Its only place: a task has no timeline that could hold the answers.
            prompt::asks_section(&mut prompt, &db.asks_of_task(&brief.task.id)?, true);
        }
        Ok(Brief {
            prompt,
            cwd,
            worktree_target,
            sandbox_project: project,
            disable_slash_commands,
            invoked_skill_ref,
            policy: RunPolicy::Normal,
        })
    }

    /// Starts the agent and a thread that pumps its events.
    async fn launch(&self, planned: Planned) {
        let Planned {
            context,
            token,
            cancel,
            time_limit,
            agent,
            target,
            mut prompt,
            decisions,
            mut cwd,
            worktree_target,
            sandbox_project,
            disable_slash_commands,
            invoked_skill_ref,
            policy,
        } = planned;
        // A shutdown cancels the runs only once the scheduler's pass is over. Nothing starts between.
        let stopped = || cancel.is_cancelled() || self.inner.stop.is_cancelled();
        let mut worktree_branch: Option<String> = None;
        // Prepare or reuse per-task git worktree off the async threads, before `start_adapter`
        // and `mark_started`, so a failed worktree setup never records spend (`plan/34` §2.4).
        if let (Ok(_), Some((project, task))) = (&cwd, worktree_target) {
            let engine = self.clone();
            let company_id = context.company_id.clone();
            let run_id = context.run_id.clone();
            let prepared = tokio::task::spawn_blocking(move || {
                let wt = engine.prepare_task_worktree(&company_id, &project, &task)?;
                if let Ok(db) = engine.inner.store.company(&company_id) {
                    let _ = db.set_run_worktree_branch(&run_id, &wt.branch);
                }
                Ok::<_, EngineError>(wt)
            })
            .await;
            match prepared {
                Ok(Ok(wt)) => {
                    worktree_branch = Some(wt.branch.clone());
                    cwd = Ok(PathBuf::from(&wt.path));
                    prompt.push_str(&prompt::worktree_notice(&wt.branch, &wt.base_branch));
                }
                Ok(Err(err)) => {
                    cwd = Err(err.to_string());
                }
                Err(join_err) => {
                    cwd = Err(format!("worktree preparation failed: {join_err}"));
                }
            }
        }
        // Fail-closed enforcement before starting on the host: never run a low-trust agent on
        // the host when `low_trust_requires_sandbox` is enabled or unreadable.
        let sandbox_mode = sandbox_project
            .as_ref()
            .map(|p| p.sandbox_mode)
            .unwrap_or(SandboxMode::Local);
        if cwd.is_ok() && sandbox_mode == SandboxMode::Local && agent.trust == AgentTrust::Low {
            let engine = self.clone();
            let company_id = context.company_id.clone();
            let requires_sandbox = tokio::task::spawn_blocking(move || {
                engine
                    .inner
                    .store
                    .company(&company_id)
                    .and_then(|db| db.company_settings())
                    .map(|s| s.low_trust_requires_sandbox)
                    .unwrap_or(true)
            })
            .await
            .unwrap_or(true);
            if requires_sandbox {
                cwd = Err(
                    "low-trust agent requires a Docker or SSH sandbox; refusing to start on host"
                        .to_owned(),
                );
            }
        }
        // Prepare Docker/SSH sandbox driver, MCP bridge endpoint, and runtime handle (`plan/34` §4).
        let mut run_env: Option<zerohead_runner::env::RunEnvironment> = None;
        let mut mcp_url_override: Option<String> = None;
        if let (Ok(host_workspace), Some(project)) =
            (cwd.as_ref().cloned(), sandbox_project.as_ref())
            && project.sandbox_mode != SandboxMode::Local
            && !stopped()
        {
            match zerohead_runner::env::driver_for(
                project.sandbox_mode,
                project.environment_config.as_ref(),
            ) {
                Ok(driver) => {
                    let bridge_res = match &self.inner.config.mcp_bridge {
                        Some(starter) => match (starter)(project.sandbox_mode).await {
                            Ok(endpoint) => Ok(Some(endpoint)),
                            Err(err) => Err(err),
                        },
                        None => Ok(None),
                    };
                    match bridge_res {
                        // Stopped while the bridge was made: nothing more is prepared.
                        Ok(_) if stopped() => {}
                        Ok(bridge) => {
                            let mcp_local_port = bridge.as_ref().map(|b| b.local_port);
                            if let Some(ep) = bridge {
                                mcp_url_override = Some(ep.url);
                            }
                            let staging_root = self
                                .inner
                                .store
                                .company_dir(&context.company_id)
                                .join("sandbox-staging");
                            let ws_ctx = zerohead_runner::env::WorkspaceCtx {
                                run_id: context.run_id.to_string(),
                                company_id: context.company_id.to_string(),
                                host_workspace,
                                worktree_branch: worktree_branch.clone(),
                                staging_root,
                                mcp_local_port,
                            };
                            match driver.prepare_workspace(&ws_ctx).await {
                                Ok(workspace) => {
                                    if let Some(handle) = workspace.runtime_handle.clone() {
                                        let engine = self.clone();
                                        let company_id = context.company_id.clone();
                                        let run_id = context.run_id.clone();
                                        let kind = zerohead_core::enum_str(&project.sandbox_mode)
                                            .to_owned();
                                        let _ = tokio::task::spawn_blocking(move || {
                                            if let Ok(db) = engine.inner.store.company(&company_id)
                                            {
                                                let _ =
                                                    db.record_run_runtime(&run_id, &kind, &handle);
                                            }
                                        })
                                        .await;
                                    }
                                    run_env = Some(zerohead_runner::env::RunEnvironment {
                                        driver,
                                        workspace,
                                        company_id: Some(context.company_id.to_string()),
                                    });
                                }
                                Err(err) => {
                                    cwd = Err(err.to_string());
                                }
                            }
                        }
                        Err(err) => {
                            cwd = Err(format!("could not start sandbox MCP bridge: {err}"));
                        }
                    }
                }
                Err(err) => {
                    cwd = Err(err.to_string());
                }
            }
        }
        // The run's tools and files go by this folder, before its first tool call.
        let mut context = context;
        if let Ok(ref dir) = cwd {
            context.cwd = Some(dir.clone());
            if let Some(active) = lock(&self.inner.active).get_mut(&context.run_id) {
                active.context.cwd = Some(dir.clone());
            }
        }
        let sync_env = run_env
            .as_ref()
            .map(|e| (e.driver.clone(), e.workspace.clone()));
        let _one_cursor = match target.adapter {
            zerohead_core::AdapterKind::Cursor => Some(self.inner.cursor_start.lock().await),
            _ => None,
        };
        let started = match cwd {
            // Stopped while it was only launching. No agent saw the copy made for a container.
            _ if stopped() => {
                if let Some(copy) = sync_env
                    .as_ref()
                    .and_then(|(_, workspace)| workspace.isolated_clone_path.clone())
                {
                    let _ = tokio::fs::remove_dir_all(copy).await;
                }
                Err((RunOutcome::Cancelled, "cancelled".to_owned()))
            }
            Ok(cwd) => {
                let engine = self.clone();
                let run_id = context.run_id.clone();
                let task_id = context.task_id.as_ref().map(ToString::to_string);
                let mut start_target = target.clone();
                if disable_slash_commands
                    && start_target.adapter == zerohead_core::AdapterKind::Antigravity
                {
                    if !start_target.config.is_object() {
                        start_target.config = json!({});
                    }
                    if let Some(obj) = start_target.config.as_object_mut() {
                        obj.insert("disable_slash_commands".into(), json!(true));
                    }
                }
                let start = tokio::spawn(async move {
                    engine
                        .start_adapter(
                            &run_id,
                            task_id,
                            &agent,
                            &start_target,
                            cwd,
                            prompt,
                            token,
                            mcp_url_override,
                            run_env,
                            time_limit,
                            policy,
                        )
                        .await
                })
                .await;
                match start {
                    Ok(Err(StartError {
                        words,
                        refusal: Some(why),
                    })) => {
                        self.keep_refusal(&context, why).await;
                        Err((RunOutcome::Failed, words))
                    }
                    Ok(result) => result.map_err(|error| (RunOutcome::Failed, error.words)),
                    Err(error) => {
                        // A panicking adapter may have partially started work. Revoke the token
                        // and run the normal durable failure path; the run's cancel handle is
                        // also signalled below before the pump records completion.
                        cancel.cancel();
                        Err((
                            RunOutcome::Failed,
                            format!("adapter panicked while starting: {error}"),
                        ))
                    }
                }
            }
            Err(error) => Err((RunOutcome::Failed, error)),
        };
        let run_did_start = started.is_ok();
        let events = match started {
            Ok(run) => {
                let engine = self.clone();
                let started_context = context.clone();
                // A database write, so off the async threads.
                let _ = tokio::task::spawn_blocking(move || {
                    engine.mark_started(&started_context, &decisions, invoked_skill_ref.as_ref());
                })
                .await;
                // Pass a cancel on to the adapter. `finish` also cancels, which ends this task.
                let adapter_cancel = run.cancel;
                tokio::spawn(async move {
                    cancel.cancelled().await;
                    adapter_cancel.cancel();
                });
                run.events
            }
            // The run never started: report that as its only event.
            Err((outcome, error)) => {
                let (sender, events) = mpsc::channel(1);
                let _ = sender.try_send(RunEvent::Finished {
                    outcome,
                    exit_code: None,
                    result_text: None,
                    error: Some(error),
                });
                events
            }
        };
        let sync_for_pump = if run_did_start { sync_env } else { None };
        let engine = self.clone();
        let pump = tokio::task::spawn_blocking(move || {
            engine.pump(&context, &target, events, sync_for_pump)
        });
        let mut pumps = lock(&self.inner.pumps);
        pumps.retain(|pump| !pump.is_finished());
        pumps.push(pump);
    }

    /// The agent started: from here it may spend, and the owner decisions in its prompt count as
    /// shown. `started_at` is persisted immediately so a crash before `pump_events` runs still
    /// charges an estimate on recovery. A launch that failed leaves decisions for the next run.
    fn mark_started(
        &self,
        context: &RunContext,
        decisions: &[Approval],
        invoked_skill_ref: Option<&(String, SkillScope)>,
    ) {
        if let Some(active) = lock(&self.inner.active).get_mut(&context.run_id) {
            active.started = true;
        }
        let db = match self.inner.store.company(&context.company_id) {
            Ok(db) => db,
            Err(error) => {
                tracing::error!(run = %context.run_id, %error, "could not reopen company database after starting run");
                return;
            }
        };
        if let Some((path, skill_scope)) = invoked_skill_ref {
            if matches!(
                skill_scope,
                SkillScope::Personal | SkillScope::PersonalExternal
            ) {
                if let Err(error) = self.inner.store.record_personal_skill_use(path, None, None) {
                    tracing::warn!(
                        run = %context.run_id,
                        skill = %path,
                        %error,
                        "could not record personal skill use after run start"
                    );
                }
            } else if let Err(error) = db.record_skill_use(
                (*skill_scope == SkillScope::Agent).then_some(&context.agent_id),
                path,
                &context.run_id,
                context.task_id.as_ref(),
                &context.agent_id,
            ) {
                tracing::warn!(
                    run = %context.run_id,
                    skill = %path,
                    %error,
                    "could not record skill use after run start"
                );
            }
        }
        if let Err(error) = db.mark_run_running(&context.run_id) {
            tracing::error!(run = %context.run_id, %error, "could not persist run start time");
        }
        if decisions.is_empty() {
            return;
        }
        if let Err(error) = db.mark_approvals_included(decisions, &context.run_id) {
            // The run has the decisions in its prompt; the next one may repeat them.
            tracing::error!(run = %context.run_id, %error, "could not mark approval decisions as shown");
        }
    }

    async fn keep_refusal(&self, context: &RunContext, why: RunRefusal) {
        let (engine, context) = (self.clone(), context.clone());
        let kept = tokio::task::spawn_blocking(move || {
            let db = engine.inner.store.company(&context.company_id)?;
            db.refuse_run(&context.run_id, why)
        })
        .await;
        if !matches!(kept, Ok(Ok(()))) {
            tracing::error!("could not keep why no agent was started");
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn start_adapter(
        &self,
        run_id: &RunId,
        task_id: Option<String>,
        agent: &Agent,
        target: &ResolvedTarget,
        cwd: PathBuf,
        prompt: String,
        token: String,
        mcp_url_override: Option<String>,
        run_env: Option<zerohead_runner::env::RunEnvironment>,
        timeout: Duration,
        policy: RunPolicy,
    ) -> std::result::Result<RunHandle, StartError> {
        let config = &self.inner.config;
        let saved = &target.config;
        let adapter = (config.adapters)(target.adapter)
            .map_err(|error| agent_config::redact(&error.to_string(), saved))?;
        let mut run_config = agent_config::config_for_run(saved);
        // The install's OpenRouter key, only in the run's environment and on its list of values
        // kept out of output (`plan/15` §4). An agent's own `OPENROUTER_API_KEY` wins.
        let mut env = Vec::new();
        if let Some(key) = self.openrouter_key_for_target(target.adapter, saved)? {
            if !run_config.is_object() {
                run_config = json!({});
            }
            if let Some(object) = run_config.as_object_mut() {
                let list = object.entry("secrets").or_insert_with(|| json!([]));
                if !list.is_array() {
                    *list = json!([]);
                }
                if let Some(list) = list.as_array_mut() {
                    list.push(serde_json::Value::String(key.to_string()));
                }
            }
            env.push((crate::openrouter::KEY_VAR.to_owned(), key.to_string()));
        }
        // The connected program, unless the agent names its own.
        if let Some(program) = self.connected_program(target.adapter) {
            if run_config.is_null() {
                run_config = json!({});
            }
            if let Some(object) = run_config.as_object_mut() {
                object
                    .entry("command")
                    .or_insert_with(|| serde_json::Value::String(program));
            }
        }
        // For Cursor, resolve `(model, effort)` through the cached catalog's `effort_model_ids`
        // so `cursor-agent --model` always receives a concrete CLI ID rather than bracket syntax.
        // When `model` is unset (Default) and `effort` is set, resolve against the catalog's
        // `is_default` model.
        if target.adapter == zerohead_core::AdapterKind::Cursor
            && let Some(object) = run_config.as_object_mut()
        {
            let saved_model = object
                .get("model")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned);
            let effort = object
                .get("effort")
                .and_then(serde_json::Value::as_str)
                .and_then(zerohead_core::EffortLevel::from_name);
            if (saved_model.is_some() || effort.is_some())
                && let Ok(Some(cached)) = self.inner.store.model_catalog("cursor")
            {
                let base_model = saved_model.as_deref().or_else(|| {
                    cached
                        .models
                        .iter()
                        .find(|m| m.is_default)
                        .map(|m| m.id.as_str())
                });
                if let Some(model) = base_model {
                    let resolved = zerohead_runner::models::resolve_cursor_model(
                        &cached.models,
                        model,
                        effort,
                    );
                    if saved_model.as_deref() != Some(resolved.as_str()) {
                        object.insert(
                            "resolved_model".to_owned(),
                            serde_json::Value::String(resolved),
                        );
                    }
                }
            }
        }
        if let Some(program) = &config.zerohead_bin
            && policy != RunPolicy::Summary
        {
            env.push((
                zerohead_runner::BIN_VAR.to_owned(),
                program.to_string_lossy().into_owned(),
            ));
        }
        let run_config_for_errors = run_config.clone();
        let spec = RunSpec {
            run_id: run_id.to_string(),
            agent_id: agent.id.to_string(),
            task_id,
            adapter: target.adapter,
            config: run_config,
            cwd,
            prompt,
            system_append: None,
            // A summary has no tools, so it gets no way to call any.
            mcp: mcp_url_override
                .or_else(|| config.mcp_url.clone())
                .filter(|_| policy != RunPolicy::Summary)
                .map(|url| McpEndpoint { url, token }),
            env,
            resume_session: None,
            timeout,
            policy,
        };
        adapter
            .start_in_environment(spec, run_env)
            .await
            .map_err(|error| StartError {
                refusal: matches!(error, RunnerError::PolicyUnsupported { .. })
                    .then_some(RunRefusal::ToolUnsupported),
                words: agent_config::redact(&error.to_string(), &run_config_for_errors),
            })
    }

    /// Runs on a blocking thread for the life of the run.
    fn pump(
        &self,
        context: &RunContext,
        target: &ResolvedTarget,
        events: Receiver<RunEvent>,
        sync_env: Option<(
            std::sync::Arc<dyn zerohead_runner::env::EnvironmentDriver>,
            zerohead_runner::env::PreparedWorkspace,
        )>,
    ) {
        let db = match self.inner.store.company(&context.company_id) {
            Ok(db) => db,
            Err(error) => {
                if let Some(active) = lock(&self.inner.active).remove(&context.run_id) {
                    active.cancel.cancel();
                }
                tracing::error!(run = %context.run_id, %error, "could not reopen company database to finish run");
                return;
            }
        };
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            match self.pump_events(context, target, &db, events) {
                Ok((mut finish, had_tool, obs_full)) => {
                    if let Some((driver, workspace)) = sync_env
                        && let Err(err) =
                            tokio::runtime::Handle::current().block_on(driver.sync_back(&workspace))
                    {
                        tracing::error!(
                            run = %context.run_id,
                            %err,
                            "sandbox sync_back failed after run completion"
                        );
                        let msg = format!("sandbox sync_back failed: {err}");
                        finish.error = Some(match finish.error.take() {
                            Some(prev) => format!("{prev}; {msg}"),
                            None => msg,
                        });
                        if finish.status == zerohead_core::RunStatus::Succeeded {
                            finish.status = zerohead_core::RunStatus::Failed;
                        }
                    }
                    self.finish(context, target, &db, finish, had_tool, obs_full)
                }
                // Dropping `events` above has already told the adapter to kill the process.
                Err(error) => self.finish(
                    context,
                    target,
                    &db,
                    failed(error.to_string()),
                    false,
                    false,
                ),
            }
        }));
        let outcome = match outcome {
            Ok(outcome) => outcome,
            Err(_) => {
                // The ActiveRun remains installed until finish removes it, so cancellation kills
                // the adapter tree and revokes the run token before recording the panic.
                if let Some(active) = lock(&self.inner.active).get(&context.run_id) {
                    active.cancel.cancel();
                }
                self.finish(
                    context,
                    target,
                    &db,
                    failed("run event pump panicked".into()),
                    false,
                    false,
                )
            }
        };
        if let Err(error) = outcome {
            tracing::error!(run = %context.run_id, %error, "could not finish run");
            lock(&self.inner.active).remove(&context.run_id);
        }
    }

    /// Writes each event to the run's log, the database and subscribers until the run reports
    /// how it ended. Returns `(RunFinish, had_successful_tool, observed_usage_full)`.
    fn pump_events(
        &self,
        context: &RunContext,
        target: &ResolvedTarget,
        db: &CompanyDb,
        mut events: Receiver<RunEvent>,
    ) -> Result<(RunFinish, bool, bool)> {
        let company_id = &context.company_id;
        let run = db.mark_run_running(&context.run_id)?;
        self.publish(company_id, Event::RunStarted { run });
        self.publish_task(context, db)?;
        let mut log = RunLog::create(&self.run_log_path(company_id, &context.run_id))?;

        let mut finish = None;
        let mut had_successful_tool = false;
        let mut observed_usage_full = false;
        while finish.is_none()
            && let Some(event) = events.blocking_recv()
        {
            match &event {
                RunEvent::Text { text } => self.reply_piece(context, text),
                RunEvent::HarnessMeta { slash_commands } => {
                    if let Some(observe) = &self.inner.config.harness_commands {
                        observe(target.adapter, slash_commands);
                    }
                    continue;
                }
                RunEvent::Session { id } => db.set_run_session(&context.run_id, id)?,
                RunEvent::ToolResult { ok: true, .. } => {
                    had_successful_tool = true;
                }
                RunEvent::ToolCall { name, .. } => self.note_step(context, db, name),
                RunEvent::Usage {
                    input_tokens,
                    output_tokens,
                    cost_e7,
                } => self.record_usage(
                    company_id,
                    db,
                    &context.run_id,
                    &context.agent_id,
                    target.adapter,
                    target.model.as_deref(),
                    (*input_tokens, *output_tokens, *cost_e7),
                ),
                RunEvent::UsageWindow {
                    label,
                    used_pct,
                    resets_at,
                } => {
                    self.record_usage_window(target.adapter, label, *used_pct, *resets_at);
                    if *used_pct >= 100.0 {
                        observed_usage_full = true;
                    }
                }
                RunEvent::Finished {
                    outcome,
                    exit_code,
                    result_text,
                    error,
                } => {
                    finish = Some(RunFinish {
                        status: (*outcome).into(),
                        exit_code: *exit_code,
                        error: error.clone(),
                        result_text: result_text.clone(),
                    });
                }
                // A pid without a start time is not stored: recovery must not kill whatever
                // later reuses that id. Failing to read the start time leaves this run's own
                // tree to kill the process when the run ends; only a hard crash would strand it.
                RunEvent::Started { pid } => {
                    match zerohead_runner::platform::process_start_time(*pid) {
                        Ok(started) => {
                            db.set_run_process(&context.run_id, *pid, &started.to_persist())?
                        }
                        Err(error) => tracing::warn!(
                            run = %context.run_id,
                            pid,
                            %error,
                            "could not read the agent process start time; it will not be killed after a crash"
                        ),
                    }
                }
                _ => {}
            }
            let entry = log.append(event)?;
            let run_id = context.run_id.clone();
            self.publish(company_id, Event::RunEvent { run_id, entry });
        }
        Ok((
            finish.unwrap_or_else(|| failed("the agent stopped without reporting a result".into())),
            had_successful_tool,
            observed_usage_full,
        ))
    }

    /// Ends a run: its token stops working, its checkout is released and its wakeup is done
    /// (or re-queued once for the next untried fallback target when an early provider failure
    /// occurred with zero successful tool calls, `plan/32`).
    fn finish(
        &self,
        context: &RunContext,
        target: &ResolvedTarget,
        db: &CompanyDb,
        finish: RunFinish,
        had_successful_tool: bool,
        observed_usage_full: bool,
    ) -> Result<()> {
        // The run is counted as going until its end is recorded, below.
        let (active, _ending) = {
            let mut runs = lock(&self.inner.active);
            let active = runs.remove(&context.run_id);
            let ending = active
                .is_some()
                .then(|| crate::update::Ending::begin(&self.inner));
            (active, ending)
        };
        let mut finish = finish;
        if let Some(reply) = active.as_ref().and_then(|a| a.reply.as_ref()) {
            self.flush_reply(context, reply);
            if finish.status == RunStatus::Cancelled && !reply.text.is_empty() {
                finish.result_text = Some(reply.text.clone());
            }
        }
        let started = active.as_ref().is_some_and(|active| active.started);
        let clock = active
            .as_ref()
            .map_or_else(now_ms, |active| now_ms().max(active.clock));
        if let Some(active) = active {
            active.cancel.cancel();
        }
        // Charged before the run is recorded as ended, so its reservation is never released
        // without the charge being in place. A run that never started an agent spent nothing.
        if started {
            self.estimate_unreported(
                &context.company_id,
                db,
                &context.run_id,
                &context.agent_id,
                Some(target.adapter),
                target.model.as_deref(),
            );
        }

        // Classify provider availability failures before finishing the run so cooldowns are in
        // place and we can decide whether to hand off the wakeup to the next fallback target.
        // HTTP and Process adapters are never classified, cooled down, or usage-windowed.
        let mut requeue_wakeup = false;
        let refused = db.run_refusal(&context.run_id)?.is_some();
        if crate::fallback::is_harness_adapter(target.adapter) && !refused {
            if finish.status == RunStatus::Succeeded {
                self.clear_auth_cooldown_for_adapter(target.adapter);
            } else if finish.status == RunStatus::Failed
                && let Some(reason) = crate::fallback::classify_failure(
                    target.adapter,
                    finish.error.as_deref(),
                    observed_usage_full,
                )
            {
                match reason {
                    zerohead_core::FallbackReason::UsageWindow => {
                        if !observed_usage_full {
                            self.record_usage_window(target.adapter, "window", 100.0, None);
                        }
                        if let Ok(transitions) = self.sync_usage_limits(clock) {
                            let _ = self.publish_usage_transitions(&transitions);
                        }
                    }
                    zerohead_core::FallbackReason::AuthExpired
                    | zerohead_core::FallbackReason::QuotaOverloaded => {
                        let mk = crate::fallback::model_key_from_config(&target.config);
                        let is_or =
                            crate::openrouter::uses_openrouter(target.adapter, &target.config);
                        self.record_adapter_cooldown(
                            target.adapter,
                            &mk,
                            is_or,
                            reason,
                            finish.error.as_deref().unwrap_or(""),
                            clock,
                        );
                    }
                }
                // Same-wakeup handoff ONLY when 0 tool calls succeeded and another untried target is
                // available right now (`plan/32` §2). A thread it started is there also when the
                // tool failed before it could say so.
                if !had_successful_tool
                    && !db.has_handed_off(&context.run_id).unwrap_or(true)
                    && let Ok(agent) = db.get_agent(&context.agent_id)
                    && let Ok(task) = context
                        .task_id
                        .as_ref()
                        .map(|id| db.get_task(id))
                        .transpose()
                    && let Ok(tools) = crate::chat_options::for_task(db, &agent, task.as_ref())
                    && let Ok(attempted) = db.wakeup_attempted_for_run(&context.run_id)
                    && matches!(
                        self.resolve_target(db, &tools, task.as_ref(), &attempted, clock),
                        Ok(Resolution::Use(_))
                    )
                {
                    requeue_wakeup = true;
                }
            }
        }

        let summary = context.cause.purpose == "summary";
        requeue_wakeup &= !context.cause.final_answer && !summary;
        let (run, comment) = db.finish_and_settle(&context.run_id, finish, requeue_wakeup)?;
        if let Err(error) = self.refresh_holds(&context.company_id, db, clock) {
            tracing::error!(run = %context.run_id, %error, "could not refresh budget holds after finishing run");
        }
        self.after_run(&context.company_id, db, &run, requeue_wakeup)?;
        if let Some(comment) = comment {
            self.publish(&context.company_id, Event::CommentCreated { comment });
        }
        if summary {
            // The owner's message may have waited for it.
            self.inner.wake_scheduler.notify_one();
        }
        self.publish_task(context, db)
    }

    /// What follows every ended run: an activity entry, the `run.finished` event and, when the
    /// run failed (and is not handing off to a fallback), a system comment on its task.
    fn after_run(
        &self,
        company_id: &CompanyId,
        db: &CompanyDb,
        run: &Run,
        requeued_for_fallback: bool,
    ) -> Result<()> {
        db.add_activity(
            &Actor::System,
            "run.finished",
            "run",
            run.id.as_str(),
            json!({
                "agent_id": run.agent_id,
                "status": run.status,
                "error": run.error,
                "effective_model": run.effective_model,
                "effective_effort": run.effective_effort,
                "model_source": run.model_source,
            }),
        )?;
        self.publish(company_id, Event::RunFinished { run: run.clone() });
        // How a summary ended is kept with it, and the chat goes on without one.
        if requeued_for_fallback || run.purpose == Some(Purpose::Summary) {
            return Ok(());
        }
        let how = match run.status {
            RunStatus::Failed => "failed",
            RunStatus::TimedOut => "timed out",
            _ => return Ok(()),
        };
        if db.outlived_its_chat(&run.id)? {
            return Ok(());
        }
        if let Some(task_id) = &run.task_id {
            let error = run.error.as_deref().unwrap_or("no error was reported");
            let body = format!("Run {how}: {error}. It will not be retried automatically.");
            self.add_comment(company_id, &Actor::System, task_id, &body)?;
        }
        Ok(())
    }

    /// Tells subscribers the run's task changed (it was checked out or released).
    fn publish_task(&self, context: &RunContext, db: &CompanyDb) -> Result<()> {
        if let Some(task_id) = &context.task_id {
            let task = db.get_task(task_id)?;
            self.publish(&context.company_id, Event::TaskUpdated { task });
        }
        Ok(())
    }

    pub(crate) fn run_log_path(&self, company_id: &CompanyId, run_id: &RunId) -> PathBuf {
        let runs = self.inner.store.company_dir(company_id).join("runs");
        runs.join(format!("{run_id}.ndjson"))
    }
}

fn record_kill_failure(db: &CompanyDb, run_id: &RunId, note: &str) {
    if let Err(error) = db.note_run_error(run_id, note) {
        tracing::error!(run = %run_id, %error, "could not record the kill failure");
    }
}

fn failed(error: String) -> RunFinish {
    RunFinish {
        status: RunStatus::Failed,
        exit_code: None,
        error: Some(error),
        result_text: None,
    }
}

/// Whether an active agent's heartbeat interval has passed since its last run ended (or since it
/// was created).
fn heartbeat_due(agent: &Agent, last_run_at: Option<i64>, heartbeat_set_at: i64, now: i64) -> bool {
    let Some(interval_s) = agent.heartbeat_interval_s else {
        return false;
    };
    let since = last_run_at
        .unwrap_or(agent.created_at)
        .max(heartbeat_set_at);
    agent.status == AgentStatus::Active && now - since >= interval_s * 1000
}

/// Assembles chronological owner messages and finished assistant replies for a `TaskKind::Chat`
/// prompt (`plan/31` §5). System notes and low-trust runs' replies are omitted so low-trust
/// output never enters another prompt without owner approval.
fn build_chat_turns(
    db: &CompanyDb,
    task_id: &zerohead_core::TaskId,
    current_agent_id: &AgentId,
    comments: &[zerohead_core::TaskComment],
) -> Vec<prompt::ChatTurn> {
    let mut agents_cache: HashMap<AgentId, Option<Agent>> = HashMap::new();
    let mut lookup_agent = |id: &AgentId| -> Option<Agent> {
        agents_cache
            .entry(id.clone())
            .or_insert_with(|| db.get_agent(id).ok())
            .clone()
    };

    let mut turns: Vec<prompt::ChatTurn> = Vec::new();
    for c in comments {
        if c.body.trim().is_empty() {
            continue;
        }
        match &c.author {
            zerohead_core::Actor::System => {}
            zerohead_core::Actor::User => {
                turns.push(prompt::ChatTurn {
                    from_owner: true,
                    speaker: "Owner".to_owned(),
                    created_at: c.created_at,
                    body: c.body.clone(),
                });
            }
            zerohead_core::Actor::Agent(author_id) => {
                let speaker = if author_id == current_agent_id {
                    "You".to_owned()
                } else {
                    lookup_agent(author_id).map_or_else(|| "Another agent".to_owned(), |a| a.name)
                };
                turns.push(prompt::ChatTurn {
                    from_owner: false,
                    speaker,
                    created_at: c.created_at,
                    body: c.body.clone(),
                });
            }
        }
    }
    if let Ok(runs) = db.list_runs(
        &zerohead_store::RunFilter {
            task_id: Some(task_id.clone()),
            ..Default::default()
        },
        100,
    ) {
        for run in runs {
            if run.status != RunStatus::Succeeded {
                continue;
            }
            let Some(run_agent) = lookup_agent(&run.agent_id) else {
                continue;
            };
            if run_agent.trust == zerohead_core::AgentTrust::Low {
                continue;
            }
            let Some(text) = run.result_text.as_deref().map(str::trim) else {
                continue;
            };
            if text.is_empty() {
                continue;
            }
            let speaker = if &run.agent_id == current_agent_id {
                "You".to_owned()
            } else {
                run_agent.name
            };
            turns.push(prompt::ChatTurn {
                from_owner: false,
                speaker,
                created_at: run.finished_at.unwrap_or(run.updated_at),
                body: text.to_owned(),
            });
        }
    }
    // Oldest first; on equal millisecond timestamps, owner messages sort before assistant replies.
    turns.sort_by_key(|turn| (turn.created_at, !turn.from_owner));
    turns
}

/// What the last finished run on the task ended with, for the next run's prompt. It replaces
/// the handoff pages older versions wrote into memory. A read that fails is only logged.
fn last_run(db: &CompanyDb, task: &Task) -> Option<LastRun> {
    let run = match db.last_run_with_result(&task.id) {
        Ok(run) => run?,
        Err(error) => {
            tracing::warn!(task = %task.id, %error, "could not read the task's last run for the prompt");
            return None;
        }
    };
    let agent = db
        .get_agent(&run.agent_id)
        .map_or_else(|_| "another agent".to_owned(), |agent| agent.name);
    Some(LastRun {
        agent,
        status: run.status,
        result: truncate_chars(
            run.result_text.as_deref().unwrap_or_default().trim(),
            PROMPT_LAST_RUN_MAX_CHARS,
        ),
    })
}

/// For the agent asked about a team's task: the team and the people it may give it to.
fn team_task_brief(
    db: &zerohead_store::CompanyDb,
    task: &Task,
    agent: &zerohead_core::AgentId,
) -> zerohead_store::Result<Option<prompt::TeamTaskBrief>> {
    let Some(team_id) = &task.assignee_team_id else {
        return Ok(None);
    };
    if task.asked_agent_id.as_ref() != Some(agent) {
        return Ok(None);
    }
    let team = db.get_team(team_id)?;
    let ids = db.team_people(team_id)?;
    let people = db
        .list_agents()?
        .into_iter()
        .filter(|a| ids.contains(&a.id))
        .collect();
    Ok(Some(prompt::TeamTaskBrief { team, people }))
}

/// Whether `agent` was asked about this team's task and is still the agent above its team.
fn asked_about_team_task(
    db: &zerohead_store::CompanyDb,
    task: &Task,
    agent: &zerohead_core::AgentId,
) -> zerohead_store::Result<bool> {
    let Some(team) = &task.assignee_team_id else {
        return Ok(false);
    };
    if task.asked_agent_id.as_ref() != Some(agent) {
        return Ok(false);
    }
    Ok(db.agent_above_team(team)?.as_ref() == Some(agent))
}

/// The projects attached to `agent` (API level 50), its default first. A project that cannot
/// be read is left out: the prompt shows what can be shown, never fails the run.
fn attached_project_briefs(
    db: &zerohead_store::CompanyDb,
    agent: &zerohead_core::Agent,
) -> Vec<prompt::AttachedProjectBrief> {
    agent
        .project_ids
        .iter()
        .map(|id| db.get_project(id))
        .filter_map(std::result::Result::ok)
        .map(|project| {
            let id = project.id.clone();
            prompt::AttachedProjectBrief {
                name: project.name,
                id,
                is_default: agent.default_project_id.as_ref() == Some(&project.id),
                workspace_mode: project.workspace_mode,
                sandbox_mode: project.sandbox_mode,
            }
        })
        .collect()
}

/// The teams below `agent` (`plan/23`), with where each sits and its members, for its prompt.
fn team_briefs(
    db: &zerohead_store::CompanyDb,
    agent: &zerohead_core::AgentId,
) -> zerohead_store::Result<Vec<prompt::TeamBrief>> {
    let below = db.teams_below(agent)?;
    if below.is_empty() {
        return Ok(Vec::new());
    }
    let agents = db.list_agents()?;
    let name_of =
        |id: &zerohead_core::AgentId| agents.iter().find(|a| &a.id == id).map(|a| a.name.clone());
    Ok(below
        .iter()
        .map(|team| prompt::TeamBrief {
            inside: match (&team.parent_team_id, &team.parent_agent_id) {
                (Some(parent), _) => below
                    .iter()
                    .find(|t| &t.id == parent)
                    .map(|t| format!("inside {}", t.name)),
                (None, Some(boss)) if boss != agent => name_of(boss).map(|n| format!("under {n}")),
                _ => None,
            },
            members: agents
                .iter()
                .filter(|a| a.team_id.as_ref() == Some(&team.id))
                .cloned()
                .collect(),
            team: team.clone(),
        })
        .collect())
}

/// Attachments already on the task. Local runs include the on-disk path; a Docker or SSH
/// sandbox does not, because that run cannot read the host data directory.
pub(crate) fn load_task_attachments(
    engine: &Engine,
    company_id: &CompanyId,
    db: &CompanyDb,
    stored: Vec<StoredAttachment>,
    sandboxed: bool,
) -> Vec<prompt::PromptAttachment> {
    let attachments_dir = engine.inner.store.company_attachments_dir(company_id);
    let mut names: HashMap<AgentId, Option<String>> = HashMap::new();
    let mut out = Vec::with_capacity(stored.len());
    for row in stored {
        let attached_by_owner = row.attachment.agent_id.is_none();
        let agent_name = match &row.attachment.agent_id {
            None => None,
            Some(agent_id) => names
                .entry(agent_id.clone())
                .or_insert_with(|| db.get_agent(agent_id).ok().map(|agent| agent.name))
                .clone(),
        };
        let local_path = if sandboxed {
            None
        } else {
            row.file_name
                .as_ref()
                .map(|name| attachments_dir.join(name).display().to_string())
        };
        out.push(prompt::PromptAttachment {
            kind: row.attachment.kind,
            title: row.attachment.title,
            caption: row.attachment.caption,
            mime_type: row.attachment.mime_type,
            bytes: row.attachment.bytes,
            url: row.attachment.url,
            local_path,
            attached_by_owner,
            agent_name,
        });
    }
    out
}

/// Whether a tool can promise a run without tools. For Pi its version decides too, which is looked
/// at when the run starts.
fn can_summarise(adapter: zerohead_core::AdapterKind) -> bool {
    zerohead_runner::policy_support(adapter, RunPolicy::Summary).is_ok()
}

/// Why a summary that is next ends without a run, or `None` when it runs or waits like any input.
fn summary_problem(kind: SummaryKind, check: &Result<StartCheck>) -> Option<SummaryProblem> {
    match check {
        // Older messages can wait for the bot's own tool. The owner waits for a thread's start.
        Ok(StartCheck::Go { target, .. }) => (!can_summarise(target.adapter)
            && (kind == SummaryKind::Start || target.fallback_index.is_none()))
        .then_some(SummaryProblem::ToolUnsupported),
        Ok(StartCheck::Exhausted) => Some(SummaryProblem::Failed),
        // The bot may answer the owner although its other runs of this hour are used up. An hour
        // without an answer would be worse than a thread that starts without a summary.
        Ok(StartCheck::Wait(RunWait::AutomaticLimit { .. })) if kind == SummaryKind::Start => {
            Some(SummaryProblem::HourLimit)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zerohead_core::WakeReason;
    use zerohead_core::{AdapterKind, AgentTrust};

    #[test]
    fn a_heartbeat_is_due_once_the_interval_has_passed() {
        let mut agent = Agent {
            id: AgentId::from("a1"),
            name: "Ada".into(),
            title: "Engineer".into(),
            reports_to: None,
            adapter: AdapterKind::ClaudeCode,
            adapter_config: json!({}),
            status: AgentStatus::Active,
            trust: AgentTrust::Trusted,
            heartbeat_interval_s: None,
            limited_until: None,
            budget_blocked: false,
            usage_limited_until: None,
            hold_reason: None,
            holds: Vec::new(),
            instructions: String::new(),
            instructions_author: None,
            instructions_updated_at: None,
            independent: false,
            can_edit_own_instructions: None,
            use_all_connectors: None,
            team_id: None,
            archived_at: None,
            deleted_at: None,
            fallback_chain: Vec::new(),
            fallback_mode: None,
            workspace_mode: None,
            full_subagent_control: None,
            browser_enabled: false,
            project_ids: vec![],
            default_project_id: None,
            created_at: 1_000_000,
            updated_at: 1_000_000,
        };
        assert!(
            !heartbeat_due(&agent, None, 1_000_000, i64::MAX),
            "no interval, no heartbeat"
        );

        agent.heartbeat_interval_s = Some(60);
        assert!(
            !heartbeat_due(&agent, None, 1_000_000, 1_059_999),
            "counted from creation"
        );
        assert!(heartbeat_due(&agent, None, 1_000_000, 1_060_000));
        assert!(
            !heartbeat_due(&agent, Some(2_000_000), 1_000_000, 2_059_999),
            "counted from the last run"
        );
        assert!(heartbeat_due(&agent, Some(2_000_000), 1_000_000, 2_060_000));

        agent.status = AgentStatus::Paused;
        assert!(
            !heartbeat_due(&agent, None, 1_000_000, i64::MAX),
            "paused agents have no heartbeat"
        );
    }

    #[test]
    fn a_wakeup_for_an_agent_created_after_the_pass_listed_agents_waits_for_the_next_pass() {
        let dir = tempfile::tempdir().unwrap();
        let store = std::sync::Arc::new(zerohead_store::Store::open(dir.path()).unwrap());
        let engine = Engine::new(
            store.clone(),
            crate::EngineConfig {
                require_connected_harness: false,
                ..crate::EngineConfig::default()
            },
        );
        let company = store.create_company("Acme").unwrap();
        let db = store.company(&company.id).unwrap();
        let new_agent = |name: &str| zerohead_store::NewAgent {
            name: name.into(),
            title: "Engineer".into(),
            reports_to: None,
            adapter: AdapterKind::ClaudeCode,
            adapter_config: json!({}),
            trust: AgentTrust::Trusted,
            heartbeat_interval_s: None,
            instructions: String::new(),
            paused: false,
            independent: false,
            project_ids: vec![],
            default_project_id: None,
            fallback_chain: Vec::new(),
            fallback_mode: None,
            workspace_mode: None,
            full_subagent_control: None,
        };
        // The pass listed the agents before "Late" was created and woken.
        let early = db.create_agent(new_agent("Early")).unwrap();
        let listed: HashMap<AgentId, Agent> = HashMap::from([(early.id.clone(), early)]);
        let late = db.create_agent(new_agent("Late")).unwrap();
        db.add_wakeup(&late.id, None, WakeReason::Manual).unwrap();

        let mut planned = Vec::new();
        engine
            .plan_wakeups(&company.id, &db, 0, false, &mut planned, &listed)
            .unwrap();
        assert_eq!(db.pending_wakeups().unwrap().len(), 1, "it waits");
        assert!(planned.is_empty());

        // The next pass lists it and starts a run for it.
        let listed = HashMap::from([(late.id.clone(), late.clone())]);
        engine
            .plan_wakeups(&company.id, &db, 0, false, &mut planned, &listed)
            .unwrap();
        assert_eq!(planned.len(), 1);
        assert_eq!(planned[0].agent.id, late.id);
    }

    #[test]
    fn mark_started_persists_started_at_before_pump_events_so_recovery_charges_an_estimate() {
        let dir = tempfile::tempdir().unwrap();
        let store = std::sync::Arc::new(zerohead_store::Store::open(dir.path()).unwrap());
        let engine = Engine::new(
            store.clone(),
            crate::EngineConfig {
                require_connected_harness: false,
                ..crate::EngineConfig::default()
            },
        );
        let company = store.create_company("Acme").unwrap();
        let db = store.company(&company.id).unwrap();
        let agent = db
            .create_agent(zerohead_store::NewAgent {
                name: "Ada".into(),
                title: "Engineer".into(),
                reports_to: None,
                adapter: AdapterKind::ClaudeCode,
                adapter_config: json!({}),
                trust: AgentTrust::Trusted,
                heartbeat_interval_s: None,
                instructions: String::new(),
                paused: false,
                independent: false,
                project_ids: vec![],
                default_project_id: None,
                fallback_chain: Vec::new(),
                fallback_mode: None,
                workspace_mode: None,
                full_subagent_control: None,
            })
            .unwrap();
        engine
            .set_budget(
                &company.id,
                zerohead_core::BudgetsSetParams {
                    company_id: company.id.clone(),
                    scope: zerohead_core::BudgetScope::Company,
                    agent_id: None,
                    team_id: None,
                    limit_e7: 100_000_000,
                    warn_percent: None,
                    hard_stop: Some(true),
                    reservation_e7: Some(5_000_000),
                },
            )
            .unwrap();
        db.add_wakeup(&agent.id, None, WakeReason::Manual).unwrap();
        let wakeup = db.pending_wakeups().unwrap().remove(0);
        let run = db.claim_wakeup(&wakeup).unwrap().unwrap();
        assert_eq!(run.status, RunStatus::Queued);
        assert_eq!(run.started_at, None);

        let context = RunContext {
            thread: None,
            cause: db.run_cause(&run.id).unwrap().into(),
            company_id: company.id.clone(),
            run_id: run.id.clone(),
            agent_id: agent.id.clone(),
            task_id: None,
            source_note_path: None,
            cwd: None,
        };
        engine.mark_started(&context, &[], None);

        let after_start = db.get_run(&run.id).unwrap();
        assert_eq!(after_start.status, RunStatus::Running);
        assert!(
            after_start.started_at.is_some(),
            "started_at must be persisted right after adapter.start"
        );

        // Simulate a crash immediately after mark_started, before pump_events ever runs.
        engine.recover().unwrap();
        let recovered = db.get_run(&run.id).unwrap();
        assert_eq!(recovered.status, RunStatus::Failed);
        assert_eq!(
            recovered.estimated_cost_e7,
            Some(5_000_000),
            "recovery must charge an estimate once adapter.start succeeded"
        );
    }

    fn openrouter_rig(
        key: crate::OpenRouterKeySource,
    ) -> (
        tempfile::TempDir,
        Engine,
        CompanyId,
        std::sync::Arc<CompanyDb>,
        Agent,
        Agent,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let store = std::sync::Arc::new(zerohead_store::Store::open(dir.path()).unwrap());
        let engine = Engine::new(
            store.clone(),
            crate::EngineConfig {
                require_connected_harness: false,
                openrouter_key: key,
                ..crate::EngineConfig::default()
            },
        );
        let company = store.create_company("Acme").unwrap();
        let db = store.company(&company.id).unwrap();
        let new_agent = |name: &str, config: serde_json::Value| zerohead_store::NewAgent {
            name: name.into(),
            title: "Engineer".into(),
            reports_to: None,
            adapter: AdapterKind::Pi,
            adapter_config: config,
            trust: AgentTrust::Trusted,
            heartbeat_interval_s: None,
            instructions: String::new(),
            paused: false,
            independent: false,
            project_ids: vec![],
            default_project_id: None,
            fallback_chain: Vec::new(),
            fallback_mode: None,
            workspace_mode: None,
            full_subagent_control: None,
        };
        let routed = db
            .create_agent(new_agent(
                "Ada",
                json!({"provider": "openrouter", "model": "a/b"}),
            ))
            .unwrap();
        let own_key = db
            .create_agent(new_agent(
                "Bo",
                json!({"model": "openrouter/a/b", "env": {"OPENROUTER_API_KEY": "own-key-12345"}}),
            ))
            .unwrap();
        db.add_wakeup(&routed.id, None, WakeReason::Manual).unwrap();
        db.add_wakeup(&own_key.id, None, WakeReason::Manual)
            .unwrap();
        let company_id = company.id.clone();
        (dir, engine, company_id, db, routed, own_key)
    }

    fn plan(
        engine: &Engine,
        company_id: &CompanyId,
        db: &CompanyDb,
        agents: &[&Agent],
    ) -> Vec<AgentId> {
        let listed: HashMap<AgentId, Agent> = agents
            .iter()
            .map(|agent| (agent.id.clone(), (*agent).clone()))
            .collect();
        let mut planned = Vec::new();
        engine
            .plan_wakeups(company_id, db, 0, false, &mut planned, &listed)
            .unwrap();
        planned.into_iter().map(|p| p.agent.id).collect()
    }

    #[test]
    fn an_agent_on_openrouter_with_no_key_waits_and_run_now_says_why() {
        let none: crate::OpenRouterKeySource = std::sync::Arc::new(|| Ok(None));
        let (_dir, engine, company_id, db, routed, own_key) = openrouter_rig(none);
        // Only the agent with its own key starts; the other's wakeup stays, with no run.
        assert_eq!(
            plan(&engine, &company_id, &db, &[&routed, &own_key]),
            std::slice::from_ref(&own_key.id)
        );
        assert!(
            db.pending_wakeups()
                .unwrap()
                .iter()
                .any(|w| w.agent_id == routed.id)
        );
        assert!(!db.has_active_run(&routed.id).unwrap());
        match engine.run_now(&company_id, &routed.id, None) {
            Err(EngineError::Conflict(words)) => assert_eq!(
                words,
                "Add your OpenRouter key first. Open Settings, then OpenRouter, and paste your key."
            ),
            other => panic!("expected a conflict, got {other:?}"),
        }
    }

    fn task_with_overrides(assignee: Option<AgentId>) -> zerohead_store::NewTask {
        zerohead_store::NewTask {
            title: "Write the report".into(),
            description: String::new(),
            status: zerohead_core::TaskStatus::Todo,
            kind: zerohead_core::TaskKind::Work,
            priority: zerohead_core::TaskPriority::Medium,
            project_id: None,
            inherit_default_project: false,
            assignee_agent_id: assignee,
            assignee_team_id: None,
            parent_task_id: None,
            created_by: Actor::User,
            blocked_by: vec![],
            workspace_mode: None,
            model_override: Some("openrouter/vendor/model".into()),
            effort_override: Some("high".into()),
            model_override_set_by: None,
            invoked_skill_path: None,
            invocation: None,
        }
    }

    #[test]
    fn scheduling_uses_agent_defaults_for_team_routing_and_self_authored_overrides() {
        use zerohead_core::{TeamPlace, model::ModelSource};

        let (_dir, engine, company_id, db, mut worker, mut lead) =
            openrouter_rig(std::sync::Arc::new(|| Ok(None)));
        lead.adapter_config = json!({"model": "native-model", "effort": "low"});
        worker.adapter_config = lead.adapter_config.clone();
        let lead = db.save_agent(&lead).unwrap();
        let worker = db.save_agent(&worker).unwrap();
        for wakeup in db.pending_wakeups().unwrap() {
            db.drop_wakeup(&wakeup.id).unwrap();
        }

        let team = db
            .create_team(
                "Design",
                &TeamPlace {
                    agent_id: Some(lead.id.clone()),
                    team_id: None,
                },
            )
            .unwrap();
        let mut routed = task_with_overrides(None);
        routed.assignee_team_id = Some(team.id);
        let routed = db.create_task_with_side_effects(routed).unwrap();
        let mut authored = task_with_overrides(Some(worker.id.clone()));
        authored.model_override_set_by = Some(Actor::Agent(worker.id.clone()));
        let authored = db.create_task_with_side_effects(authored).unwrap();

        let listed = HashMap::from([(lead.id.clone(), lead), (worker.id.clone(), worker)]);
        let mut planned = Vec::new();
        engine
            .plan_wakeups(&company_id, &db, 0, false, &mut planned, &listed)
            .unwrap();
        assert_eq!(planned.len(), 2);
        for task in [&routed, &authored] {
            let run = planned
                .iter()
                .find(|p| p.context.task_id.as_ref() == Some(&task.id))
                .unwrap();
            let row = db.get_run(&run.context.run_id).unwrap();
            assert_eq!(row.model_source, Some(ModelSource::AgentDefault));
            assert_eq!(row.effective_model.as_deref(), Some("native-model"));
            assert_eq!(row.effective_effort.as_deref(), Some("low"));
        }
    }

    #[test]
    fn a_task_with_a_stale_openrouter_override_can_be_closed_edited_and_cleared() {
        use zerohead_core::TaskStatus;
        use zerohead_store::TaskPatch;

        let (_dir, engine, company_id, db, routed, _) =
            openrouter_rig(std::sync::Arc::new(|| Ok(None)));
        let task = db
            .create_task_with_side_effects(task_with_overrides(Some(routed.id)))
            .unwrap();

        let updated = engine
            .update_task(
                &company_id,
                &Actor::User,
                &task.id,
                TaskPatch {
                    title: Some("Close the report".into()),
                    status: Some(TaskStatus::Done),
                    ..TaskPatch::default()
                },
            )
            .unwrap();
        assert_eq!(updated.status, TaskStatus::Done);
        assert_eq!(updated.title, "Close the report");
        assert_eq!(updated.model_override, task.model_override);

        let updated = engine
            .update_task(
                &company_id,
                &Actor::User,
                &task.id,
                TaskPatch {
                    effort_override: Some(None),
                    ..TaskPatch::default()
                },
            )
            .unwrap();
        assert_eq!(updated.model_override, task.model_override);
        assert_eq!(updated.effort_override, None);

        assert!(matches!(
            engine.update_task(&company_id, &Actor::User, &task.id, TaskPatch {
                model_override: Some(Some("openrouter/vendor/other".into())),
                ..TaskPatch::default()
            }),
            Err(EngineError::Conflict(words)) if words == crate::openrouter::MISSING_KEY
        ));
    }

    #[test]
    fn run_now_checks_the_tasks_effective_openrouter_model() {
        let (_dir, engine, company_id, db, mut agent, _) =
            openrouter_rig(std::sync::Arc::new(|| Ok(None)));
        agent.adapter_config = json!({"model": "native-model"});
        db.save_agent(&agent).unwrap();
        let input = task_with_overrides(Some(agent.id.clone()));
        let task = db.create_task(input.clone()).unwrap();
        assert!(matches!(
            engine.run_now(&company_id, &agent.id, Some(&task.id)),
            Err(EngineError::Conflict(words)) if words == crate::openrouter::MISSING_KEY
        ));

        agent.adapter_config = json!({"model": "openrouter/vendor/model"});
        db.save_agent(&agent).unwrap();
        let task = db
            .create_task(zerohead_store::NewTask {
                model_override: Some("native-model".into()),
                ..input
            })
            .unwrap();
        engine
            .run_now(&company_id, &agent.id, Some(&task.id))
            .unwrap();
        assert!(
            db.pending_wakeups()
                .unwrap()
                .iter()
                .any(|w| w.task_id.as_ref() == Some(&task.id))
        );
    }

    #[test]
    fn a_key_that_cannot_be_read_starts_nothing() {
        let broken: crate::OpenRouterKeySource =
            std::sync::Arc::new(|| Err("the key file is unreadable".to_owned()));
        let (_dir, engine, company_id, db, routed, _own_key) = openrouter_rig(broken);
        assert!(plan(&engine, &company_id, &db, &[&routed]).is_empty());
        assert!(!db.has_active_run(&routed.id).unwrap());
        assert!(engine.run_now(&company_id, &routed.id, None).is_err());
    }

    #[test]
    fn with_a_key_an_agent_on_openrouter_starts() {
        let set: crate::OpenRouterKeySource = std::sync::Arc::new(|| {
            Ok(Some(zeroize::Zeroizing::new(
                "made-up-openrouter-key".to_owned(),
            )))
        });
        let (_dir, engine, company_id, db, routed, _own_key) = openrouter_rig(set);
        assert_eq!(
            plan(&engine, &company_id, &db, &[&routed]),
            std::slice::from_ref(&routed.id)
        );
    }

    #[tokio::test]
    async fn a_key_gone_between_planning_and_launch_fails_the_launch_and_starts_nothing() {
        let none: crate::OpenRouterKeySource = std::sync::Arc::new(|| Ok(None));
        let (dir, engine, _company_id, _db, routed, _own_key) = openrouter_rig(none);
        // The launch never reaches an adapter: it is the "never started" path, which charges
        // no estimate and is not retried.
        let target = ResolvedTarget {
            target_key: crate::fallback::target_attempt_key(routed.adapter, &routed.adapter_config),
            adapter: routed.adapter,
            model: None,
            effort: None,
            config: routed.adapter_config.clone(),
            fallback_reason: None,
            fallback_index: None,
            model_source: zerohead_core::model::ModelSource::AgentDefault,
        };
        let error = engine
            .start_adapter(
                &RunId::new(),
                None,
                &routed,
                &target,
                dir.path().to_path_buf(),
                String::new(),
                "token-0123456789".to_owned(),
                None,
                None,
                Duration::from_secs(60),
                RunPolicy::Normal,
            )
            .await
            .err()
            .expect("the launch fails");
        assert_eq!(error.words, crate::openrouter::MISSING_KEY);
    }

    #[test]
    fn a_run_prompt_includes_owner_attachments_and_hides_paths_in_a_sandbox() {
        let dir = tempfile::tempdir().unwrap();
        let store = std::sync::Arc::new(zerohead_store::Store::open(dir.path()).unwrap());
        let engine = Engine::new(
            store.clone(),
            crate::EngineConfig {
                require_connected_harness: false,
                ..crate::EngineConfig::default()
            },
        );
        let company = store.create_company("Acme").unwrap();
        let db = store.company(&company.id).unwrap();
        let new_agent = |name: &str| zerohead_store::NewAgent {
            name: name.into(),
            title: "Engineer".into(),
            reports_to: None,
            adapter: AdapterKind::ClaudeCode,
            adapter_config: json!({}),
            trust: AgentTrust::Trusted,
            heartbeat_interval_s: None,
            instructions: String::new(),
            paused: false,
            independent: false,
            project_ids: vec![],
            default_project_id: None,
            fallback_chain: Vec::new(),
            fallback_mode: None,
            workspace_mode: None,
            full_subagent_control: None,
        };
        let local_agent = db.create_agent(new_agent("Ada")).unwrap();
        let sandbox_agent = db.create_agent(new_agent("Bea")).unwrap();
        let task_for =
            |title: &str, agent: &Agent, project_id: Option<zerohead_core::ProjectId>| {
                db.create_task(zerohead_store::NewTask {
                    title: title.into(),
                    description: String::new(),
                    status: zerohead_core::TaskStatus::Todo,
                    priority: zerohead_core::TaskPriority::Medium,
                    kind: zerohead_core::TaskKind::Work,
                    project_id,
                    inherit_default_project: false,
                    assignee_agent_id: Some(agent.id.clone()),
                    assignee_team_id: None,
                    parent_task_id: None,
                    created_by: Actor::User,
                    blocked_by: vec![],
                    workspace_mode: None,
                    model_override: None,
                    effort_override: None,
                    model_override_set_by: None,
                    invoked_skill_path: None,
                    invocation: None,
                })
                .unwrap()
            };
        let local_task = task_for("Local report", &local_agent, None);
        db.insert_attachment(zerohead_store::NewCompanyAttachment {
            id: zerohead_core::AttachmentId::new(),
            task_id: local_task.id.clone(),
            run_id: None,
            comment_id: None,
            agent_id: None,
            kind: zerohead_core::AttachmentKind::Image,
            title: "Revenue chart".into(),
            caption: Some("Q4".into()),
            mime_type: Some("image/png".into()),
            file_name: Some("chart.png".into()),
            bytes: Some(2048),
            sha256: Some("abc".into()),
            url: None,
        })
        .unwrap();
        db.insert_attachment(zerohead_store::NewCompanyAttachment {
            id: zerohead_core::AttachmentId::new(),
            task_id: local_task.id.clone(),
            run_id: None,
            comment_id: None,
            agent_id: Some(local_agent.id.clone()),
            kind: zerohead_core::AttachmentKind::Image,
            title: "Ada sketch".into(),
            caption: None,
            mime_type: Some("image/png".into()),
            file_name: Some("sketch.png".into()),
            bytes: Some(100),
            sha256: Some("def".into()),
            url: None,
        })
        .unwrap();
        let project_dir = tempfile::tempdir().unwrap();
        let project = db
            .create_project_with_options(
                "Sand",
                project_dir.path().to_str().unwrap(),
                zerohead_core::WorkspaceMode::InPlace,
                None,
                SandboxMode::Docker,
                None,
            )
            .unwrap();
        let sandbox_task = task_for("Sandbox report", &sandbox_agent, Some(project.id.clone()));
        db.insert_attachment(zerohead_store::NewCompanyAttachment {
            id: zerohead_core::AttachmentId::new(),
            task_id: sandbox_task.id.clone(),
            run_id: None,
            comment_id: None,
            agent_id: None,
            kind: zerohead_core::AttachmentKind::Image,
            title: "Hidden chart".into(),
            caption: None,
            mime_type: Some("image/png".into()),
            file_name: Some("hidden.png".into()),
            bytes: Some(50),
            sha256: Some("aaa".into()),
            url: None,
        })
        .unwrap();
        db.add_wakeup(
            &local_agent.id,
            Some(&local_task.id),
            WakeReason::Assignment,
        )
        .unwrap();
        db.add_wakeup(
            &sandbox_agent.id,
            Some(&sandbox_task.id),
            WakeReason::Assignment,
        )
        .unwrap();
        let listed = HashMap::from([
            (local_agent.id.clone(), local_agent.clone()),
            (sandbox_agent.id.clone(), sandbox_agent.clone()),
        ]);
        let mut planned = Vec::new();
        engine
            .plan_wakeups(&company.id, &db, now_ms(), false, &mut planned, &listed)
            .unwrap();
        assert_eq!(planned.len(), 2, "both agents start");
        let local_prompt = planned
            .iter()
            .find(|planned| planned.agent.id == local_agent.id)
            .unwrap()
            .prompt
            .as_str();
        assert!(
            local_prompt.contains("## Task attachments"),
            "{local_prompt}"
        );
        assert!(
            local_prompt.contains("Image \"Revenue chart\" attached by Owner"),
            "{local_prompt}"
        );
        assert!(local_prompt.contains("Caption: Q4"), "{local_prompt}");
        assert!(
            local_prompt.contains("chart.png"),
            "a local run is given the file path:\n{local_prompt}"
        );
        assert!(
            local_prompt.contains("Image \"Ada sketch\" attached by Ada"),
            "{local_prompt}"
        );
        let sandbox_prompt = planned
            .iter()
            .find(|planned| planned.agent.id == sandbox_agent.id)
            .unwrap()
            .prompt
            .as_str();
        assert!(
            sandbox_prompt.contains("Image \"Hidden chart\" attached by Owner"),
            "{sandbox_prompt}"
        );
        assert!(
            !sandbox_prompt.contains("Path:"),
            "a sandboxed run is not given a host path:\n{sandbox_prompt}"
        );
    }
}
