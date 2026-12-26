//! Wakeups, the scheduler, task checkout and the run lifecycle (design section 7).
//!
//! Everything here is synchronous and meant for blocking threads, except [`Engine::tick`],
//! [`Engine::start`] and [`Engine::shutdown`].

pub mod action_policy;
pub mod agent_config;
mod anomaly;
mod approvals;
mod archive;
mod bot_chats;
pub mod bot_files;
mod budgets;
mod chat_context;
mod chat_options;
pub mod chat_stream;
mod chat_work;
pub use chat_work::{ThreadLine, WorkRequest};
pub mod fallback;
mod handoffs;
mod harness;
pub mod hiring;
pub mod managers;
pub mod memory;
pub mod openrouter;
pub mod operator;
mod prompt;
pub use prompt::SKILLS_NOTICE;
mod routines;
mod run_lanes;
mod run_log;
mod scheduler;
pub mod skills;
mod tasks;
pub mod templates;
pub mod trackers;
pub mod tree;
mod triggers;
mod update;
mod usage;
pub mod worktrees;

pub use approvals::ApprovalAsk;
pub use archive::ARCHIVE_KEEP_MS;
pub use harness::not_connected_message;
pub use hiring::{HireAsk, Hired};
pub use managers::{AgentUpdate, DeleteAsk, DeleteOutcome};
pub use prompt::quote_memory;
pub use routines::{ROUTINE_LATE_MS, next_due, task_title, zone_of};
pub use run_lanes::RunWait;
pub use triggers::{OWN_ACTION_WINDOW_MS, TriggerDelivery};
pub use update::{UPDATING, UpdateHold};

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::sync::{Notify, broadcast};
use tokio::task::JoinHandle;
use tokio::time::MissedTickBehavior;
use tokio_util::sync::CancellationToken;
use zerohead_core::{
    AgentId, CompanyId, Event, RunId, RunLogEntry, SpendFault, TaskId, UsageWindow,
};
use zerohead_runner::{AdapterKind, AgentAdapter, CancelHandle, RunnerError};
use zerohead_store::{Store, StoreError};

/// Gives the engine the install's OpenRouter key (`plan/15`): `Ok(None)` when none is set, an
/// error when it cannot be read (then no run that needs it starts). The server opens the sealed
/// key; the engine never stores it.
pub type OpenRouterKeySource =
    Arc<dyn Fn() -> std::result::Result<Option<zeroize::Zeroizing<String>>, String> + Send + Sync>;

/// Gives the engine the adapter for a kind of agent. Tests swap in their own.
pub type AdapterSource = Arc<
    dyn Fn(AdapterKind) -> std::result::Result<Arc<dyn AgentAdapter>, RunnerError> + Send + Sync,
>;

/// MCP-only bridge endpoint returned for a sandboxed run (`plan/34` §4.3).
#[derive(Debug, Clone)]
pub struct SandboxMcpEndpoint {
    /// URL reachable from inside the sandbox (never `0.0.0.0` or `::`).
    pub url: String,
    /// Ephemeral local port on the host (used for SSH `-R` forwarding).
    pub local_port: u16,
}

/// Lazy starter for the dedicated MCP-only bridge listener used by Docker and SSH sandboxes.
pub type McpBridgeStarter = Arc<
    dyn Fn(
            zerohead_core::SandboxMode,
        ) -> std::pin::Pin<
            Box<
                dyn std::future::Future<Output = std::result::Result<SandboxMcpEndpoint, String>>
                    + Send,
            >,
        > + Send
        + Sync,
>;

pub type HarnessCommandObserver = Arc<dyn Fn(AdapterKind, &[String]) + Send + Sync>;

/// Reads a disk-discovered harness command's raw Markdown prompt on wakeup (`plan/47` §5).
pub type HarnessCommandPromptSource =
    Arc<dyn Fn(AdapterKind, &str) -> Option<String> + Send + Sync>;

#[derive(Clone)]
pub struct EngineConfig {
    /// How often the scheduler looks for work.
    pub tick: Duration,
    /// How many runs may be active at once, across all companies.
    pub max_runs: usize,
    /// A run is killed after this long.
    pub run_timeout: Duration,
    /// How many runs an agent may start in a rolling hour. At the limit it stays active and no
    /// further run starts until the window opens. `0` starts no runs. In a company with chats
    /// switched on, answers to the owner's own messages have a limit of their own
    /// (`CompanyDb::owner_limit`) and start also at `0`, because then nothing starts by itself.
    pub runs_per_hour: u32,
    /// The tool endpoint agents are given, such as `http://127.0.0.1:4747/mcp`.
    pub mcp_url: Option<String>,
    /// Optional lazy MCP-only bridge starter for Docker/SSH sandboxed runs (`plan/34` §4.3).
    pub mcp_bridge: Option<McpBridgeStarter>,
    /// Only an agent whose harness the owner connected starts a run (HTTP and process agents have
    /// no harness). On unless a test of the engine itself swaps in its own adapters.
    pub require_connected_harness: bool,
    pub adapters: AdapterSource,
    /// Passive discovery metadata is consumed before the event reaches a company log.
    pub harness_commands: Option<HarnessCommandObserver>,
    /// Reads disk-discovered harness command prompts when expanding them on task/assistant wakeups.
    pub harness_command_prompt: Option<HarnessCommandPromptSource>,
    /// The install's OpenRouter key. The default has none, so an agent that needs it waits.
    pub openrouter_key: OpenRouterKeySource,
    /// The zerohead program a run is given as `ZEROHEAD_BIN`, for the zerohead CLI. `None` (the
    /// default) is the running program; a test names the built `zerohead`.
    pub zerohead_bin: Option<std::path::PathBuf>,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            tick: Duration::from_millis(2000),
            max_runs: zerohead_core::DEFAULT_MAX_RUNS as usize,
            run_timeout: Duration::from_secs(30 * 60),
            runs_per_hour: zerohead_core::DEFAULT_RUNS_PER_HOUR,
            mcp_url: None,
            mcp_bridge: None,
            require_connected_harness: true,
            adapters: Arc::new(zerohead_runner::adapter),
            harness_commands: None,
            harness_command_prompt: None,
            openrouter_key: Arc::new(|| Ok(None)),
            zerohead_bin: None,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error("{0}")]
    Invalid(String),
    #[error("{0}")]
    Conflict(String),
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Memory(#[from] zerohead_memory::MemoryError),
    #[error("file error: {0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Internal(String),
    #[error("{0}")]
    BudgetExceeded(String),
    /// Spend could not be recorded for the company; its owner must acknowledge it.
    #[error("{0}")]
    SpendFault(String),
}

pub type Result<T> = std::result::Result<T, EngineError>;

/// An event on its way to subscribers.
#[derive(Debug, Clone)]
pub struct Published {
    pub company_id: CompanyId,
    pub event: Event,
}

/// The run behind a tool-endpoint token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunContext {
    pub cause: Arc<zerohead_store::RunCause>,
    pub company_id: CompanyId,
    pub run_id: RunId,
    pub agent_id: AgentId,
    pub task_id: Option<TaskId>,
    /// Untrusted capture marker from this run’s task or chat turn. Validate before use.
    pub source_note_path: Option<String>,
    /// The thread this run is in. Its notes are reached only through this.
    pub thread: Option<bot_files::RunThread>,
    /// Resolved working directory of the run (agent home, project path, or per-task worktree).
    pub cwd: Option<std::path::PathBuf>,
}

struct ActiveRun {
    reply: Option<chat_stream::Reply>,
    context: RunContext,
    /// The bearer token of the run's tool endpoint.
    token: String,
    cancel: CancelHandle,
    /// The adapter started the agent. Until then no spend can have happened.
    started: bool,
    /// The scheduler clock when the run was planned, so virtual-clock runs stay in their month.
    clock: i64,
    /// It has the one place that is kept for the owner's messages (`run_lanes.rs`).
    owner_slot: bool,
    /// Its launch began, and ends it if anything goes wrong. A run without one was left behind by
    /// a pass that broke off.
    launching: bool,
    /// What it does now, and when a card was last told.
    step: zerohead_core::WorkStep,
    /// It asks another bot.
    asking: bool,
    /// What the apps were told last, and when.
    told: (zerohead_core::WorkStep, bool),
    step_told: i64,
}

#[derive(Clone)]
pub struct Engine {
    inner: Arc<Inner>,
}

struct Inner {
    store: Arc<Store>,
    config: EngineConfig,
    /// Effective concurrent run limit; initialized from `config.max_runs` and updated live via
    /// [`Engine::set_max_runs`].
    max_runs: AtomicUsize,
    /// Effective hourly run limit per agent; initialized from `config.runs_per_hour` and updated
    /// live via [`Engine::set_runs_per_hour`].
    runs_per_hour: AtomicU32,
    /// Wakes the scheduler loop early when a run limit is raised so waiting work starts right away.
    wake_scheduler: Notify,
    events: broadcast::Sender<Published>,
    /// Memory repositories, opened lazily on first use: each company's (`None`), and each
    /// agent's own.
    memory: Mutex<HashMap<(CompanyId, Option<AgentId>), memory::MemorySlot>>,
    /// One comparison, save or decision about a bot's own files at a time (`bot_files.rs`).
    bot_locks: Mutex<HashMap<(CompanyId, AgentId), bot_files::BotLock>>,
    /// Runs from the moment they are claimed until they finish.
    active: Mutex<HashMap<RunId, ActiveRun>>,
    /// Runs that left `active` and whose end is not yet recorded (`scheduler.rs` `finish`). An
    /// update counts them as going (`update.rs`).
    ending: std::sync::atomic::AtomicUsize,
    operators: AtomicUsize,
    /// One for each launch, cancelled when that launch is over. A launch can take long (a copy of
    /// a project, a container), so it runs outside `tick_lock`.
    launches: Mutex<Vec<CancellationToken>>,
    /// One start of Cursor at a time: each has Cursor's own program change its settings.
    cursor_start: tokio::sync::Mutex<()>,
    /// The threads pumping events of active runs.
    pumps: Mutex<Vec<JoinHandle<()>>>,
    /// One scheduler pass at a time. An update's hold is taken under it (`update.rs`).
    tick_lock: tokio::sync::Mutex<()>,
    /// The update's hold and trial.
    gate: Mutex<update::Gate>,
    ticker: Mutex<Option<JoinHandle<()>>>,
    trackers: trackers::TrackerRuntime,
    /// The number of the last `bot_chat.changed`.
    chat_revision: std::sync::atomic::AtomicI64,
    stop: CancellationToken,
    /// Spend faults that could not be stored in their company's database. Each one still holds
    /// its company, and is stored as soon as that database accepts a write.
    spend_faults: Mutex<HashMap<CompanyId, SpendFault>>,
    /// Companies whose current spend fault has already emitted `budget.fault_raised` in this
    /// process, so a second failure while `spend_fault` is unwritable does not announce twice.
    announced_faults: Mutex<HashSet<CompanyId>>,
    /// Exhausted windows that could not be stored. They hold their adapter until their reset
    /// time, a newer stored observation, or `usage.clear`. A restart forgets them.
    unsaved_windows: Mutex<HashMap<(AdapterKind, String), UsageWindow>>,
    /// Held while the usage limits are worked out from the windows, by one at a time.
    usage_sync: Mutex<()>,
    /// Ids that zerohead's own Composio calls returned in the last minutes, per company, for the
    /// triggers' loop check (`triggers.rs`). Kept in memory only.
    own_actions: Mutex<HashMap<CompanyId, Vec<(i64, String)>>>,
    /// Per-project mutexes serializing git worktree/merge operations (`plan/34` §2.4).
    project_git_locks: Mutex<HashMap<zerohead_core::ProjectId, Arc<Mutex<()>>>>,
    /// Last timestamp (Unix ms) the periodic worktree retention sweep ran.
    last_worktree_sweep_ms: Mutex<i64>,
    /// The `spend_anomaly:<agent>:<UTC day>` Inbox items already recorded in this process, so
    /// every scheduler pass does not read every agent's costs again. Past days are pruned on each
    /// pass; restarting forgets it and the store's `cause_key` dedupe still prevents duplicates.
    announced_anomalies: Mutex<HashSet<(zerohead_core::CompanyId, zerohead_core::AgentId, String)>>,
    /// The `now` of the last spend-anomaly detection pass (Unix ms), so the pass runs at most
    /// once every `anomaly::CHECK_INTERVAL_MS`.
    last_anomaly_check_ms: Mutex<Option<i64>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Engine {
    pub fn new(store: Arc<Store>, config: EngineConfig) -> Self {
        let max_runs = AtomicUsize::new(config.max_runs);
        let runs_per_hour = AtomicU32::new(config.runs_per_hour);
        let (events, _) = broadcast::channel(1024);
        Self {
            inner: Arc::new(Inner {
                store,
                config,
                max_runs,
                runs_per_hour,
                wake_scheduler: Notify::new(),
                events,
                memory: Mutex::default(),
                bot_locks: Mutex::default(),
                active: Mutex::default(),
                ending: std::sync::atomic::AtomicUsize::new(0),
                operators: AtomicUsize::new(0),
                launches: Mutex::default(),
                cursor_start: tokio::sync::Mutex::default(),
                pumps: Mutex::default(),
                tick_lock: tokio::sync::Mutex::default(),
                gate: Mutex::default(),
                ticker: Mutex::default(),
                trackers: trackers::TrackerRuntime::default(),
                chat_revision: std::sync::atomic::AtomicI64::new(0),
                stop: CancellationToken::new(),
                spend_faults: Mutex::default(),
                announced_faults: Mutex::default(),
                unsaved_windows: Mutex::default(),
                usage_sync: Mutex::default(),
                own_actions: Mutex::default(),
                project_git_locks: Mutex::default(),
                last_worktree_sweep_ms: Mutex::new(0),
                announced_anomalies: Mutex::default(),
                last_anomaly_check_ms: Mutex::new(None),
            }),
        }
    }

    pub fn store(&self) -> &Arc<Store> {
        &self.inner.store
    }

    /// The effective limit on concurrent runs across all companies.
    pub fn max_runs(&self) -> usize {
        self.inner.max_runs.load(Ordering::Acquire)
    }

    /// Updates the concurrent run limit live. Lowering never cancels already-running agents;
    /// new starts wait until active runs drop below the new limit. Raising wakes the scheduler
    /// immediately so queued work can start without waiting for the next tick.
    pub fn set_max_runs(&self, max_runs: usize) {
        let previous = self.inner.max_runs.swap(max_runs, Ordering::AcqRel);
        if max_runs > previous {
            self.inner.wake_scheduler.notify_one();
        }
    }

    /// How many runs one agent may start in a rolling hour.
    pub fn runs_per_hour(&self) -> u32 {
        self.inner.runs_per_hour.load(Ordering::Acquire)
    }

    /// How much of the hourly run limit each agent has used at `now`, across all companies. Where
    /// chats are on, answers to the owner's messages are not in it: they have another limit. Only
    /// agents with a run in the last hour, the most used first.
    pub fn run_usage(&self, now: i64) -> Result<Vec<zerohead_core::AgentRunUsage>> {
        let since = now - scheduler::HOUR_MS;
        let mut usage = Vec::new();
        for company in self.inner.store.list_companies()? {
            let db = self.inner.store.company(&company.id)?;
            for agent in db.list_agents()? {
                let runs = db.count_runs_since(&agent.id, since)?;
                if runs == 0 {
                    continue;
                }
                let next_start_at = self.below_limit_at(&db, &agent, runs, now)?;
                usage.push(zerohead_core::AgentRunUsage {
                    company_id: company.id.clone(),
                    company_name: company.name.clone(),
                    agent_id: agent.id,
                    agent_name: agent.name,
                    runs: u32::try_from(runs).unwrap_or(u32::MAX),
                    next_start_at,
                });
            }
        }
        usage.sort_by_key(|agent| std::cmp::Reverse(agent.runs));
        Ok(usage)
    }

    /// Updates the hourly run limit live. Lowering never cancels a running agent. Raising wakes
    /// the scheduler, whose next pass lifts the hold of every agent now below the limit.
    pub fn set_runs_per_hour(&self, runs_per_hour: u32) {
        let previous = self
            .inner
            .runs_per_hour
            .swap(runs_per_hour, Ordering::AcqRel);
        if runs_per_hour > previous {
            self.inner.wake_scheduler.notify_one();
        }
    }

    /// Every event from now on.
    pub fn subscribe(&self) -> broadcast::Receiver<Published> {
        self.inner.events.subscribe()
    }

    /// Sends an event, and after it that the conversation it belongs to changed. It is done here,
    /// so no way into a chat can forget it. Call it after the change is stored.
    pub fn publish(&self, company_id: &CompanyId, event: Event) {
        let place = bot_chats::Place::of(&event);
        self.send_event(company_id, event);
        if let Some(place) = place {
            self.publish_chat_of(company_id, &place);
        }
    }

    fn send_event(&self, company_id: &CompanyId, event: Event) {
        // An error only means nobody is subscribed.
        let _ = self.inner.events.send(Published {
            company_id: company_id.clone(),
            // Whatever is published reaches clients, so an agent's secrets are hidden here.
            event: agent_config::mask_event(event),
        });
    }

    /// The active run this tool-endpoint token belongs to. A token stops working the moment its
    /// run finishes.
    pub fn run_for_token(&self, token: &str) -> Option<RunContext> {
        lock(&self.inner.active)
            .values()
            .find(|run| run.token == token)
            .map(|run| run.context.clone())
    }

    /// A token that is cancelled when the run is cancelled or ends, whatever the reason (the
    /// owner, a timeout, a shutdown). A call to an outside server made for the run holds it, so
    /// the call cannot outlive the run. `None` when the run is not active. Cancel the token
    /// when done with it, or its watcher lives until the run ends. Needs a tokio runtime.
    pub fn run_cancel_token(&self, run_id: &RunId) -> Option<CancellationToken> {
        let run_cancel = lock(&self.inner.active).get(run_id)?.cancel.clone();
        let token = CancellationToken::new();
        let watcher = token.clone();
        tokio::spawn(async move {
            tokio::select! {
                () = run_cancel.cancelled() => watcher.cancel(),
                () = watcher.cancelled() => {}
            }
        });
        Some(token)
    }

    /// Stops a run: kills its process tree. The run then finishes as `cancelled`.
    pub fn cancel_run(&self, company_id: &CompanyId, run_id: &RunId) -> Result<()> {
        // Looked up first, so an unknown run is "not found" rather than "not running".
        let run = self.inner.store.company(company_id)?.get_run(run_id)?;
        self.cancel_active_run(&run)
    }

    pub fn cancel_run_by(
        &self,
        company_id: &CompanyId,
        caller: &AgentId,
        run_id: &RunId,
    ) -> Result<()> {
        self.inner
            .store
            .company(company_id)?
            .cancel_run_by(caller, run_id, |run| self.cancel_active_run(run))
    }

    fn cancel_active_run(&self, run: &zerohead_core::Run) -> Result<()> {
        match lock(&self.inner.active).get(&run.id) {
            Some(active) => {
                active.cancel.cancel();
                Ok(())
            }
            None => Err(EngineError::Conflict(format!(
                "run {} is not running (it is {})",
                run.id,
                zerohead_core::enum_str(&run.status)
            ))),
        }
    }

    /// The run's log entries after `after_seq`, from its NDJSON file.
    pub fn read_run_log(
        &self,
        company_id: &CompanyId,
        run_id: &RunId,
        after_seq: u64,
    ) -> Result<Vec<RunLogEntry>> {
        // Looked up first, so a path is never built from a run ID a client made up.
        let run = self.inner.store.company(company_id)?.get_run(run_id)?;
        Ok(run_log::read(
            &self.run_log_path(company_id, &run.id),
            after_seq,
        )?)
    }

    /// Streams entries from one run's log until the visitor stops.
    pub fn visit_run_log(
        &self,
        company_id: &CompanyId,
        run_id: &RunId,
        after_seq: u64,
        visitor: impl FnMut(RunLogEntry) -> bool,
    ) -> Result<()> {
        let run = self.inner.store.company(company_id)?.get_run(run_id)?;
        Ok(run_log::visit(
            &self.run_log_path(company_id, &run.id),
            after_seq,
            visitor,
        )?)
    }

    /// Starts the scheduler loop.
    pub fn start(&self) {
        self.start_trackers();
        let engine = self.clone();
        let ticker = tokio::spawn(async move {
            let mut interval = tokio::time::interval(engine.inner.config.tick);
            interval.set_missed_tick_behavior(MissedTickBehavior::Delay);
            loop {
                tokio::select! {
                    () = engine.inner.stop.cancelled() => break,
                    _ = interval.tick() => {}
                    () = engine.inner.wake_scheduler.notified() => {}
                }
                // Its launches go on beside the next pass.
                let (_, error) = engine.pass(zerohead_core::now_ms()).await;
                if let Err(error) = error {
                    tracing::error!(%error, "scheduler tick failed");
                }
            }
        });
        *lock(&self.inner.ticker) = Some(ticker);
    }

    /// Waits until every run that has started so far has finished and been recorded.
    pub async fn idle(&self) {
        self.launched().await;
        let pumps = std::mem::take(&mut *lock(&self.inner.pumps));
        for pump in pumps {
            let _ = pump.await;
        }
    }

    /// Stops the scheduler loop, cancels every active run and waits for them to finish.
    pub async fn shutdown(&self) {
        self.inner.stop.cancel();
        self.stop_trackers().await;
        let ticker = lock(&self.inner.ticker).take();
        if let Some(ticker) = ticker {
            let _ = ticker.await;
        }
        for run in lock(&self.inner.active).values() {
            run.cancel.cancel();
        }
        self.idle().await;
        while self.inner.operators.load(Ordering::Acquire) > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    }
}
