//! Several runs of one agent, and what an input that does not run yet waits for (`plan/51` §4 and
//! §4.2, appendix C). The lanes themselves are the store's (`run_lanes.rs` there): they are kept
//! by the transaction that admits a run. Here is what only the engine knows: how many runs the
//! computer has going, and which model can be used.

use std::sync::atomic::Ordering;

use zerohead_core::{
    AdapterKind, Agent, AgentStatus, BudgetId, CompanyId, Project, RunId, SandboxMode, Task,
    TaskId, TaskKind, Wakeup, WorkspaceMode,
};
use zerohead_store::{BudgetRoom, CompanyDb, LaneBlock, StoreError, SummaryKind, WaitingInput};

use crate::fallback::{Resolution, ResolvedTarget};
use crate::scheduler::HOUR_MS;
use crate::{Engine, Result, lock};

/// Why an input does not run yet. Each says one thing, the one that has to change first. Times are
/// Unix milliseconds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunWait {
    /// Nothing is in the way. The next pass starts it.
    NextPass,
    /// The runs of its start are used up. The owner can continue it (`roots.continue`).
    RunLimit {
        root: String,
    },
    /// Nobody can say what started it, so it does not run.
    UnknownStart,
    /// zerohead is updating.
    Updating,
    Paused,
    /// This run is the one before it: in the same conversation, on the same task, or in the bot's
    /// other work.
    LaneBusy {
        run: RunId,
    },
    /// These threads of the bot are going, and no more go at once.
    ThreadsBusy {
        threads: Vec<TaskId>,
    },
    /// This run of the same bot works in the project's folder.
    FolderInUse {
        run: RunId,
    },
    /// The bot answered as many of the owner's messages as it may in an hour. No time when the
    /// limit is 0.
    OwnerLimit {
        until: Option<i64>,
    },
    /// The agent used up its runs per hour. No time when the limit is 0.
    AutomaticLimit {
        until: Option<i64>,
    },
    /// What was spent could not be recorded. The owner has to acknowledge it.
    SpendFault,
    /// No budget is named when the budgets could not be checked.
    BudgetReached {
        budget: Option<BudgetId>,
    },
    /// There is room again when a running run ends.
    BudgetReserved {
        budget: BudgetId,
    },
    /// The agent has low trust and the company wants such agents in a sandbox.
    SandboxRequired,
    /// The agent's tool is not connected.
    NotConnected {
        adapter: AdapterKind,
    },
    /// The tool is connected and the OpenRouter key it needs is not set.
    KeyMissing,
    /// Every model it could use is out of usage or signed out.
    UsageFull {
        until: i64,
    },
    /// The computer has as many runs going as the owner allows.
    ComputerFull {
        max_runs: usize,
    },
}

/// Where a run counts among those going on this computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Slot {
    Normal,
    /// The one extra place, for what the owner waits for: his message, or the summary a thread
    /// makes before it answers his first one.
    Owner,
}

/// Whether an input can start, as far as its own agent goes.
pub(crate) enum StartCheck {
    Go {
        target: Box<ResolvedTarget>,
        /// The project folder the run would work in itself.
        folder: Option<String>,
    },
    Wait(RunWait),
    /// Every model was tried for this input.
    Exhausted,
}

/// Whether the task works in a copy of the project instead of the project's own folder.
pub(crate) fn has_own_copy(task: &Task, agent: &Agent, project: &Project) -> bool {
    task.kind != TaskKind::Chat
        && crate::worktrees::resolve_workspace_mode(task, agent, project) == WorkspaceMode::Worktree
}

/// The project folder a run of this task works in itself. Two names of one folder are the same.
/// On another computer every run uses the one folder there, also when it has a copy here.
fn shared_folder(db: &CompanyDb, agent: &Agent, task: Option<&Task>) -> Result<Option<String>> {
    let Some((task, project)) = task.and_then(|task| Some((task, task.project_id.as_ref()?)))
    else {
        return Ok(None);
    };
    let project = match db.get_project(project) {
        Ok(project) => project,
        // The run itself says that its project is gone.
        Err(StoreError::NotFound(_)) => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    if project.sandbox_mode == SandboxMode::Ssh {
        let part = |name| {
            let value = project.environment_config.as_ref()?.get(name)?;
            Some(value.as_str()?.trim_end_matches('/').to_owned())
        };
        return Ok(part("host")
            .zip(part("remote_path"))
            .map(|(host, path)| format!("ssh:{host}:{path}")));
    }
    if has_own_copy(task, agent, &project) || project.path.trim().is_empty() {
        return Ok(None);
    }
    let folder = std::fs::canonicalize(&project.path)
        .unwrap_or_else(|_| std::path::PathBuf::from(&project.path));
    Ok(Some(folder.to_string_lossy().into_owned()))
}

impl Engine {
    /// The place a run would take now. The extra one is only for what the owner waits for, only
    /// when every normal place is taken, and there is one in the whole install. After the limit
    /// was lowered, nothing starts until the runs going are down to it. Called under `tick_lock`,
    /// where every run is added, so the answer holds until the caller has added its run.
    pub(crate) fn slot(&self, for_owner: bool) -> Option<Slot> {
        let (going, extra) = {
            let active = lock(&self.inner.active);
            let extra = active.values().filter(|run| run.owner_slot).count();
            (active.len(), extra)
        };
        let going = going + self.inner.operators.load(Ordering::Acquire);
        let max = self.max_runs();
        if going - extra < max {
            Some(Slot::Normal)
        } else if for_owner && extra == 0 && going <= max {
            Some(Slot::Owner)
        } else {
            None
        }
    }

    /// Runs going in normal places, for a turn that needs one itself.
    pub(crate) fn normal_runs_going(&self) -> usize {
        let extra = lock(&self.inner.active)
            .values()
            .filter(|run| run.owner_slot)
            .count();
        self.runs_going().saturating_sub(extra)
    }

    /// Everything about one input but the computer's own limit, in the order the owner is told.
    /// It changes nothing. An input that cannot be checked is an error, and must not start.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn check_start(
        &self,
        company_id: &CompanyId,
        db: &CompanyDb,
        tools: &crate::chat_options::AgentTools<'_>,
        task: Option<&Task>,
        wakeup: &Wakeup,
        input: &WaitingInput,
        now: i64,
    ) -> Result<StartCheck> {
        let agent = tools.selected.as_ref();
        let wait = |why| Ok(StartCheck::Wait(why));
        if agent.status != AgentStatus::Active {
            return wait(RunWait::Paused);
        }
        if let Some(block) = db.lane_block(&agent.id, input, None)? {
            return wait(block.into());
        }
        if input.owner_message {
            let limit = db.owner_limit(&agent.id, now)?;
            if limit.reached() {
                return wait(RunWait::OwnerLimit { until: limit.until });
            }
        } else if agent.limited_until.is_some_and(|until| now < until) {
            return wait(RunWait::AutomaticLimit {
                until: agent.limited_until,
            });
        }
        if self.fault_in(company_id, db)?.is_some() {
            return wait(RunWait::SpendFault);
        }
        // Hard budgets ALWAYS run before fallback resolution so fallback never bypasses a
        // monthly budget or reservation (`plan/32` §4).
        if let Some(why) = self.budget_wait(db, agent, now)? {
            return wait(why);
        }
        // Optional low-trust sandbox policy (`plan/34` §4.2): fail-closed on DB read error. A
        // low-trust agent waits until its task is in a Docker or SSH project.
        if self.sandbox_required_for_task(db, agent, task) {
            return wait(RunWait::SandboxRequired);
        }
        // Pre-start target resolution (`plan/32` §2): walks [primary, fallback_1..N], skipping
        // targets whose usage window is full or on cooldown, while never routing around a
        // deliberately disconnected primary harness or missing primary OpenRouter key.
        let target = match self.resolve_target(db, tools, task, &wakeup.attempted_fallbacks, now)? {
            Resolution::Use(target) => target,
            Resolution::Exhausted => return Ok(StartCheck::Exhausted),
            Resolution::HoldUntil {
                earliest_retry_at, ..
            } => {
                return wait(RunWait::UsageFull {
                    until: earliest_retry_at,
                });
            }
            Resolution::PrimaryBlocked if self.harness_block(agent.adapter)?.is_some() => {
                return wait(RunWait::NotConnected {
                    adapter: agent.adapter,
                });
            }
            Resolution::PrimaryBlocked => return wait(RunWait::KeyMissing),
        };
        let folder = shared_folder(db, agent, task)?;
        if folder.is_some()
            && let Some(block) = db.lane_block(&agent.id, input, folder.as_deref())?
        {
            return wait(block.into());
        }
        // A task that changed hands can still have the run of the agent that had it before.
        if let Some(run) = task.and_then(|task| task.checkout_run_id.clone()) {
            return wait(RunWait::LaneBusy { run });
        }
        Ok(StartCheck::Go {
            target: Box::new(target),
            folder,
        })
    }

    /// What the budgets say about one more run of the agent.
    fn budget_wait(&self, db: &CompanyDb, agent: &Agent, now: i64) -> Result<Option<RunWait>> {
        let judged = self.judgements(db, &agent.id, now)?;
        let first = |room| {
            judged
                .iter()
                .find(|(_, _, found)| *found == room)
                .map(|(budget, _, _)| budget.id.clone())
        };
        let full = first(BudgetRoom::Full);
        // Held without a full budget: they could not be checked after something was spent.
        if full.is_some() || agent.budget_blocked {
            return Ok(Some(RunWait::BudgetReached { budget: full }));
        }
        Ok(first(BudgetRoom::WaitsForRuns).map(|budget| RunWait::BudgetReserved { budget }))
    }

    /// Why the next input of a conversation or task does not run yet. `None` when nothing waits
    /// there. It only looks: nothing is claimed, held or announced.
    pub fn why_waiting(
        &self,
        company_id: &CompanyId,
        task_id: &TaskId,
        now: i64,
    ) -> Result<Option<RunWait>> {
        let db = self.inner.store.company(company_id)?;
        let Some(wakeup) = db.pending_wakeup_of(task_id)? else {
            return Ok(None);
        };
        let Some(input) = db.waiting_input(&wakeup.id)? else {
            return Ok(None);
        };
        let Some(root) = input.root_id.clone() else {
            return Ok(Some(RunWait::UnknownStart));
        };
        if input.root_held && !input.final_answer {
            return Ok(Some(RunWait::RunLimit { root }));
        }
        if self.start_blocked() {
            return Ok(Some(RunWait::Updating));
        }
        let mut agent = db.get_agent(&wakeup.agent_id)?;
        // The stored stamp is as old as the last pass, and a full computer has none.
        let used = db.count_runs_since(&agent.id, now - HOUR_MS)?;
        let limit = i64::from(self.runs_per_hour());
        let automatic = used >= limit;
        let until = self.below_limit_at(&db, &agent, used, now)?;
        agent.limited_until = automatic.then(|| until.unwrap_or(i64::MAX));
        let task = db.get_task(task_id)?;
        let tools = crate::chat_options::for_task(&db, &agent, Some(&task))?;
        let check = self.check_start(company_id, &db, &tools, Some(&task), &wakeup, &input, now)?;
        Ok(Some(match check {
            // Nobody waits an hour for the summary a thread starts from. The next pass leaves it
            // out and answers.
            StartCheck::Wait(RunWait::AutomaticLimit { .. })
                if input.summary == Some(SummaryKind::Start) =>
            {
                RunWait::NextPass
            }
            StartCheck::Wait(RunWait::AutomaticLimit { .. }) => RunWait::AutomaticLimit { until },
            StartCheck::Wait(why) => why,
            StartCheck::Exhausted => RunWait::NextPass,
            StartCheck::Go { .. } if self.slot(input.for_owner()).is_none() => {
                RunWait::ComputerFull {
                    max_runs: self.max_runs(),
                }
            }
            StartCheck::Go { .. } => RunWait::NextPass,
        }))
    }

    /// When an agent with `used` runs in the last hour is below its limit again: once all but
    /// `limit - 1` of them left the hour. `None` below the limit and for a limit of 0.
    pub(crate) fn below_limit_at(
        &self,
        db: &CompanyDb,
        agent: &Agent,
        used: i64,
        now: i64,
    ) -> Result<Option<i64>> {
        let limit = i64::from(self.runs_per_hour());
        if limit == 0 || used < limit {
            return Ok(None);
        }
        Ok(db
            .nth_run_since(&agent.id, now - HOUR_MS, used - limit)?
            .map(|created_at| created_at + HOUR_MS))
    }
}

impl From<LaneBlock> for RunWait {
    fn from(block: LaneBlock) -> Self {
        match block {
            LaneBlock::Busy(run) => Self::LaneBusy { run },
            LaneBlock::Folder(run) => Self::FolderInUse { run },
            LaneBlock::Threads(threads) => Self::ThreadsBusy { threads },
        }
    }
}
