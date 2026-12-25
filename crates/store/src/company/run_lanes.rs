//! Which runs of one agent can go on side by side (`plan/51` §4 and §4.2, appendix C, company
//! migration `0047`).
//!
//! A bot talks in its main chat, works on one task, and has up to three threads going, each in a
//! lane of its own. All of it is on only where [`CompanyDb::bot_chats_on`] is. Everywhere else an
//! agent has one run at a time, whatever the lanes say.

use rusqlite::{Connection, OptionalExtension, Transaction, params};
use zerohead_core::{AgentId, Run, RunId, RunStatus, TaskId, Wakeup, WakeupId};

use super::CompanyDb;
use super::chat_summaries::SummaryKind;
use super::costs::budgets_have_room;
use super::runs::FINAL_ANSWER;
use super::wakeups::START_KIND;
use crate::db::get_id;
use crate::{Result, StoreError};

/// How many threads of one bot work or answer at the same time.
pub const MAX_THREADS_AT_ONCE: usize = 3;
/// How long talking and a summary may take.
pub const TALK_LIMIT_MS: i64 = 10 * 60 * 1000;
const HOUR_MS: i64 = 60 * 60 * 1000;
/// What a bot without a row in `bots` has.
const OWNER_PER_HOUR: i64 = 60;

/// What a run takes while it is queued or running.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunLane {
    /// Talking in the bot's main chat.
    Talk,
    /// Tasks, routines, hand-offs and check-ins, also those the main chat started.
    Work,
    /// One thread: its talk, its summary and the tasks it made.
    Thread(TaskId),
}

impl RunLane {
    pub(super) fn key(&self) -> &str {
        match self {
            Self::Talk => "talk",
            Self::Work => "work",
            Self::Thread(id) => id.as_str(),
        }
    }

    fn read(key: String) -> Self {
        match key.as_str() {
            "talk" => Self::Talk,
            "work" => Self::Work,
            _ => Self::Thread(key.into()),
        }
    }
}

/// What of the same agent is in the way of an input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaneBlock {
    /// This run has the lane. Where chats are off, any run of the agent has.
    Busy(RunId),
    /// This run works in the same project folder.
    Folder(RunId),
    /// As many threads as may go on at once already do.
    Threads(Vec<TaskId>),
}

/// The next input of a wakeup, as the scheduler has to judge it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaitingInput {
    pub chats_on: bool,
    pub lane: RunLane,
    /// The owner wrote it in a chat or a thread himself. Only where chats are on.
    pub owner_message: bool,
    /// It asks for a summary, and not for a reply or work.
    pub summary: Option<SummaryKind>,
    /// `None` when nobody can say what started it. Then it never runs.
    pub root_id: Option<String>,
    /// Its start used up its runs and waits for the owner.
    pub root_held: bool,
    /// It is a result, and the one run its start keeps for the answer is for it.
    pub final_answer: bool,
}

impl WaitingInput {
    /// Whether the owner is waiting for this, so it may use the place that is kept for him. The
    /// summary a thread starts from is made between his first message and its answer.
    pub fn for_owner(&self) -> bool {
        self.owner_message || self.summary == Some(SummaryKind::Start)
    }
}

/// What must still be true in the transaction that admits a run.
#[derive(Debug, Clone, Copy)]
pub struct Admission<'a> {
    /// The scheduler's clock.
    pub now: i64,
    /// Start and end of the month budgets count.
    pub month: (i64, i64),
    /// The limit for everything the owner did not write himself.
    pub runs_per_hour: i64,
    pub run_timeout_ms: i64,
    /// The run would use the slot that is kept for the owner's messages.
    pub owner_slot: bool,
    /// The project folder it would work in itself.
    pub shared_folder: Option<&'a str>,
}

#[derive(Debug, Clone)]
pub struct Admitted {
    pub run: Run,
    pub time_limit_ms: i64,
}

/// The owner's messages a bot answered in the last hour, and how many it may.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OwnerLimit {
    pub used: i64,
    /// `0` answers none.
    pub per_hour: i64,
    /// When the next one can be answered. Empty below the limit, and when it is `0`.
    pub until: Option<i64>,
}

impl OwnerLimit {
    pub fn reached(&self) -> bool {
        self.used >= self.per_hour
    }
}

/// Runs that count toward the limit of runs per hour. Where chats are on, the owner's own
/// messages have a limit of their own.
const AUTOMATIC: &str = "(rate_class IS NOT 'owner_message'
    OR NOT (SELECT bot_chats_on FROM company_settings WHERE id = 1))";
const OWNERS: &str = "rate_class = 'owner_message'";

/// The lane of a run or an input, from its agent, its task and the conversation it belongs to.
/// Another bot's work for a thread is that bot's ordinary work.
fn lane_sql(agent: &str, task: &str, chat: &str) -> String {
    format!(
        "coalesce((SELECT c.task_id FROM bot_chats c WHERE c.task_id = coalesce({chat}, {task})
             AND c.is_main = 0 AND c.agent_id = {agent}),
         iif((SELECT kind FROM tasks WHERE id = {task}) = 'chat', 'talk', 'work'))"
    )
}

pub(super) fn chats_on(conn: &Connection) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT bot_chats_on FROM company_settings WHERE id = 1",
        [],
        |row| row.get(0),
    )?)
}

/// `None` when the wakeup is gone or no longer waits.
pub(super) fn waiting_input(conn: &Connection, wake: &str) -> Result<Option<WaitingInput>> {
    let chats_on = chats_on(conn)?;
    Ok(conn
        .query_row(
            // An answer to a question the bot asked carries the start of that question, and it is
            // the owner's own message all the same.
            &format!(
                "SELECT {} AS lane, {FINAL_ANSWER} AS last, r.id AS root, coalesce(r.held, 0) AS held, h.source_kind AS source,
                     coalesce(h.rate_class = 'owner_message' OR (h.purpose = 'chat'
                         AND h.source_kind = 'comment' AND EXISTS (SELECT 1 FROM task_comments m
                             WHERE m.id = h.source_id AND m.task_id = w.task_id
                               AND m.author = 'user')), 0) AS owner
                 FROM wakeups w LEFT JOIN wake_causes h ON h.id = w.cause_id
                 LEFT JOIN roots r ON r.id = w.root_id
                 WHERE w.id = ?1 AND w.status = 'pending'",
                lane_sql("w.agent_id", "w.task_id", "h.origin_chat_id")
            ),
            [wake],
            |row| {
                let source: Option<String> = row.get("source")?;
                Ok(WaitingInput {
                    summary: match source.as_deref() {
                        Some("summary") => Some(SummaryKind::Older),
                        Some(START_KIND) => Some(SummaryKind::Start),
                        _ => None,
                    },
                    chats_on,
                    lane: RunLane::read(row.get("lane")?),
                    owner_message: chats_on && row.get("owner")?,
                    root_id: row.get("root")?,
                    root_held: row.get("held")?,
                    final_answer: row.get("last")?,
                })
            },
        )
        .optional()?)
}

struct Going {
    run: RunId,
    lane: RunLane,
    folder: Option<String>,
}

/// The agent's queued and running runs. One that was admitted before lanes were kept gets its
/// lane now.
fn going(conn: &Connection, agent: &AgentId) -> Result<Vec<Going>> {
    let mut statement = conn.prepare_cached(&format!(
        "SELECT r.id, coalesce(r.lane_key, {}) AS lane, r.shared_folder FROM runs r
         WHERE r.agent_id = ?1 AND r.status IN ('queued', 'running') ORDER BY r.id",
        lane_sql("r.agent_id", "r.task_id", "r.origin_chat_id")
    ))?;
    let rows = statement.query_map([agent.as_str()], |row| {
        Ok(Going {
            run: get_id(row, "id")?,
            lane: RunLane::read(row.get("lane")?),
            folder: row.get("shared_folder")?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub(super) fn lane_block(
    conn: &Connection,
    agent: &AgentId,
    input: &WaitingInput,
    folder: Option<&str>,
) -> Result<Option<LaneBlock>> {
    let going = going(conn, agent)?;
    let in_lane = |g: &&Going| !input.chats_on || g.lane == input.lane;
    if let Some(busy) = going.iter().find(in_lane) {
        return Ok(Some(LaneBlock::Busy(busy.run.clone())));
    }
    if let Some(other) = going
        .iter()
        .find(|g| folder.is_some() && g.folder.as_deref() == folder)
    {
        return Ok(Some(LaneBlock::Folder(other.run.clone())));
    }
    if matches!(input.lane, RunLane::Thread(_)) {
        let threads: Vec<TaskId> = going
            .into_iter()
            .filter_map(|g| match g.lane {
                RunLane::Thread(id) => Some(id),
                _ => None,
            })
            .collect();
        if threads.len() >= MAX_THREADS_AT_ONCE {
            return Ok(Some(LaneBlock::Threads(threads)));
        }
    }
    Ok(None)
}

fn count(conn: &Connection, agent: &AgentId, since: i64, which: &str) -> Result<i64> {
    Ok(conn.query_row(
        &format!("SELECT COUNT(*) FROM runs WHERE agent_id = ?1 AND created_at > ?2 AND {which}"),
        params![agent.as_str(), since],
        |row| row.get(0),
    )?)
}

/// When the run at `position` (0 is the oldest) of those since `since` was created.
fn nth(
    conn: &Connection,
    agent: &AgentId,
    since: i64,
    position: i64,
    which: &str,
) -> Result<Option<i64>> {
    Ok(conn
        .query_row(
            &format!(
                "SELECT created_at FROM runs WHERE agent_id = ?1 AND created_at > ?2 AND {which}
                 ORDER BY created_at LIMIT 1 OFFSET ?3"
            ),
            params![agent.as_str(), since, position],
            |row| row.get(0),
        )
        .optional()?)
}

fn owner_limit(conn: &Connection, agent: &AgentId, now: i64) -> Result<OwnerLimit> {
    let per_hour = conn
        .query_row(
            "SELECT owner_per_hour FROM bots WHERE agent_id = ?1",
            [agent.as_str()],
            |row| row.get(0),
        )
        .optional()?
        .unwrap_or(OWNER_PER_HOUR);
    let since = now - HOUR_MS;
    let used = count(conn, agent, since, OWNERS)?;
    // Below the limit again once all but `per_hour - 1` of them left the hour.
    let until = if per_hour > 0 && used >= per_hour {
        nth(conn, agent, since, used - per_hour, OWNERS)?.map(|at| at + HOUR_MS)
    } else {
        None
    };
    Ok(OwnerLimit {
        used,
        per_hour,
        until,
    })
}

impl Admission<'_> {
    /// Checks again what the scheduler read before this transaction: the kind of slot, the hour,
    /// the holds, and room in every budget next to the runs that are going.
    pub(super) fn allows(
        &self,
        tx: &Transaction<'_>,
        ledger: Option<&crate::operator::Ledger>,
        agent: &AgentId,
        input: &WaitingInput,
    ) -> Result<bool> {
        if self.owner_slot && !input.for_owner() {
            return Ok(false);
        }
        let spent = if input.owner_message {
            owner_limit(tx, agent, self.now)?.reached()
        } else {
            count(tx, agent, self.now - HOUR_MS, AUTOMATIC)? >= self.runs_per_hour
        };
        let held: bool = tx.query_row(
            "SELECT budget_blocked OR EXISTS (SELECT 1 FROM spend_fault) FROM agents WHERE id = ?1",
            [agent.as_str()],
            |row| row.get(0),
        )?;
        Ok(!spent && !held && budgets_have_room(tx, ledger, agent, self.month)?)
    }

    /// Talking and summaries end after ten minutes, work as configured.
    pub(super) fn time_limit_ms(&self, chats_on: bool, purpose: &str) -> i64 {
        if chats_on && matches!(purpose, "chat" | "summary") {
            self.run_timeout_ms.min(TALK_LIMIT_MS)
        } else {
            self.run_timeout_ms
        }
    }
}

impl CompanyDb {
    /// The next input of a pending wakeup.
    pub fn waiting_input(&self, wakeup: &WakeupId) -> Result<Option<WaitingInput>> {
        waiting_input(&self.conn(), wakeup.as_str())
    }

    /// What another run of the same agent has that this input needs. `folder` is the project
    /// folder it would work in itself.
    pub fn lane_block(
        &self,
        agent: &AgentId,
        input: &WaitingInput,
        folder: Option<&str>,
    ) -> Result<Option<LaneBlock>> {
        lane_block(&self.conn(), agent, input, folder)
    }

    /// The pending wakeup of a task or conversation.
    pub fn pending_wakeup_of(&self, task: &TaskId) -> Result<Option<Wakeup>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT * FROM wakeups WHERE task_id = ?1 AND status = 'pending' ORDER BY id LIMIT 1",
                [task.as_str()],
                super::runs::wakeup_from_row,
            )
            .optional()?)
    }

    /// Whether the agent has something that could start next to its running runs, as far as its
    /// lanes go. Never where chats are off.
    pub fn could_run_beside(&self, agent: &AgentId) -> Result<bool> {
        let conn = self.conn();
        if !chats_on(&conn)? {
            return Ok(false);
        }
        let mut statement = conn.prepare(
            "SELECT w.id FROM wakeups w JOIN roots r ON r.id = w.root_id
             WHERE w.agent_id = ?1 AND w.status = 'pending' AND r.held = 0 ORDER BY w.id",
        )?;
        let waiting = statement
            .query_map([agent.as_str()], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for wake in waiting {
            if let Some(input) = waiting_input(&conn, &wake)?
                && lane_block(&conn, agent, &input, None)?.is_none()
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Whether the agent's ordinary work is going on. Talking and threads do not count.
    pub fn is_working(&self, agent: &AgentId) -> Result<bool> {
        Ok(going(&self.conn(), agent)?
            .iter()
            .any(|g| g.lane == RunLane::Work))
    }

    /// When the agent last did ordinary work: the end of its latest such run, or the start of one
    /// still going. A run from before lanes were kept was work unless it answered in a chat.
    pub fn last_worked_at(&self, agent: &AgentId) -> Result<Option<i64>> {
        Ok(self.conn().query_row(
            "SELECT MAX(COALESCE(r.finished_at, r.created_at)) FROM runs r
             LEFT JOIN tasks t ON t.id = r.task_id
             WHERE r.agent_id = ?1 AND iif(r.lane_key IS NULL, t.kind IS NOT 'chat', r.lane_key = 'work')",
            [agent.as_str()],
            |row| row.get(0),
        )?)
    }

    /// The bot's limit for the owner's own messages at `now`.
    pub fn owner_limit(&self, agent: &AgentId, now: i64) -> Result<OwnerLimit> {
        owner_limit(&self.conn(), agent, now)
    }

    /// How many runs the agent started since `since` (Unix milliseconds) that count toward the
    /// limit of runs per hour. Where chats are on, answers to the owner's messages do not.
    pub fn count_runs_since(&self, agent: &AgentId, since: i64) -> Result<i64> {
        count(&self.conn(), agent, since, AUTOMATIC)
    }

    /// When the run at `position` (0 is the oldest) of those [`Self::count_runs_since`] counts
    /// was created.
    pub fn nth_run_since(&self, agent: &AgentId, since: i64, position: i64) -> Result<Option<i64>> {
        nth(&self.conn(), agent, since, position, AUTOMATIC)
    }

    /// The lane a run took. Empty for a run from before lanes were kept.
    pub fn run_lane(&self, run: &RunId) -> Result<Option<RunLane>> {
        let key: Option<String> = self
            .conn()
            .query_row(
                "SELECT lane_key FROM runs WHERE id = ?1",
                [run.as_str()],
                |row| row.get(0),
            )
            .optional()?
            .ok_or_else(|| StoreError::NotFound(format!("run {run}")))?;
        Ok(key.map(RunLane::read))
    }

    /// The time limit that ended this run, in milliseconds, or `None` when something else did.
    /// Talking that reached its ten minutes has [`TALK_LIMIT_MS`].
    pub fn ended_by_time(&self, run: &RunId) -> Result<Option<i64>> {
        let (status, limit): (String, Option<i64>) = self
            .conn()
            .query_row(
                "SELECT status, time_limit_ms FROM runs WHERE id = ?1",
                [run.as_str()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?
            .ok_or_else(|| StoreError::NotFound(format!("run {run}")))?;
        Ok(limit.filter(|_| status == zerohead_core::enum_str(&RunStatus::TimedOut)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::company::MIGRATIONS;

    #[test]
    fn an_update_keeps_the_settings_of_bots_and_runs_that_were_going() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("company.sqlite");
        let conn = crate::db::open(&path, &MIGRATIONS[..46]).unwrap();
        // Two runs of one agent cannot be there from before, but the update must not fail on it.
        conn.execute_batch(
            "INSERT INTO agents (id, name, title, adapter, adapter_config, instructions, created_at, updated_at)
             VALUES ('ada', 'Ada', '', 'claude_code', '{}', '', 1, 1);
             INSERT INTO bots (agent_id, pinned, lead, threads_return, owner_per_hour)
             VALUES ('ada', 1, 1, 'always', 7);
             INSERT INTO runs (id, agent_id, status, created_at, updated_at) VALUES
                 ('one', 'ada', 'running', 5, 5), ('two', 'ada', 'queued', 6, 6),
                 ('old', 'ada', 'succeeded', 2, 2);",
        )
        .unwrap();
        drop(conn);
        let db = CompanyDb::open(dir.path()).unwrap();
        let ada = AgentId::from("ada");
        let bot = db.bot(&ada).unwrap();
        assert!(bot.pinned && bot.lead);
        assert_eq!(bot.threads_return, crate::ThreadsReturn::Always);
        assert_eq!(db.owner_limit(&ada, 10).unwrap().per_hour, 7);
        assert_eq!(db.run_lane(&"one".into()).unwrap(), None);
        assert!(db.is_working(&ada).unwrap());
        assert_eq!(db.count_runs_since(&ada, 0).unwrap(), 3);
        assert_eq!(db.fail_orphaned_runs().unwrap().len(), 2);
        assert!(!db.is_working(&ada).unwrap());
        let errors: i64 = db
            .conn()
            .query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(errors, 0);
    }
}
