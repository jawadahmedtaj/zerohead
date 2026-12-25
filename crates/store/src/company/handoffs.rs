//! Work a chat hands off, and what comes back (`plan/51` §4.2 and §5, appendices C and D, company
//! migration `0049`).
//!
//! A bot starts threads from its main chat and work from a thread. Each is a normal task of the
//! same bot. Its end is settled in the transaction of whatever ended it: a run, the owner, an
//! archive. The state only moves by compare and swap, so a result comes back once, however many
//! presses, devices and restarts there are.
//!
//! Every wake-up made here belongs to the start of the message that asked for the work, so its 12
//! runs end a circle. Nothing here wakes a bot that was told to start fresh or was stopped.

use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};
use zerohead_core::{
    Actor, AgentId, AgentTrust, BRING_CHARS, BotTask, HandoffReply, ProjectId, Purpose, Run, RunId,
    RunStatus, THREAD_TITLE_CHARS, Task, TaskId, TaskKind, TaskPriority, TaskStatus, ThreadsReturn,
    TitleSource, WakeReason, WorkAnswer, enum_str, parse_enum,
};

use super::CompanyDb;
use super::asks;
use super::bot_chats::{
    self, BotChat, BotEntryKind, BotEntryRef, EndedWork, NewEntry, NewThread, ThreadStart,
    append_in, chat_in, chat_opt, digest, end_task_in, remember_send, sent_before,
    set_thread_status,
};
use super::roots::{self, RunRoot, Start};
use super::run_lanes::TALK_LIMIT_MS;
use super::tasks::{NewTask, get_task};
use super::wakeups::Input;
use crate::db::{get_enum, get_id, get_opt_id};
use crate::{Result, StoreError};

/// How many threads and how many pieces of work one reply may start.
pub const MAX_THREADS_PER_RUN: usize = 3;
pub const MAX_WORK_PER_RUN: usize = 4;
/// The longest brief, and the longest message a bot sends into one of its threads.
pub const MAX_BRIEF_CHARS: usize = 8_000;
const WORK_TITLE_CHARS: usize = 120;
/// How long work may go on before the owner is told, once.
const STALL_MS: i64 = 24 * 60 * 60 * 1000;
/// How many pieces of work one pass of the scheduler settles, at most.
const SETTLED_AT_ONCE: i64 = 100;
/// How long the end of work is news for a notification.
const NEWS_MS: i64 = 60 * 60 * 1000;

/// What a bot asks of itself. It was checked against the bot's tool and projects before.
#[derive(Debug, Clone, Default)]
pub struct NewWork<'a> {
    pub title: &'a str,
    pub brief: &'a str,
    pub project: Option<&'a ProjectId>,
    pub model: Option<&'a str>,
    pub effort: Option<&'a str>,
}

#[derive(Debug, Clone)]
pub struct StartedWork {
    pub id: String,
    pub task: Task,
    /// The thread that was made for it.
    pub thread: Option<Task>,
}

/// What a bot can do with one of its threads from its main chat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ThreadControl<'a> {
    Send(&'a str),
    Stop,
    Archive,
    Restore,
    Rename(&'a str),
}

/// The bot's request, or its start when that one has no runs left. Then only the hold was stored.
pub type Within<T> = std::result::Result<T, RunRoot>;

/// How work ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkEnd {
    Done,
    Failed,
    Stopped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum State {
    Open,
    Ended,
    Held,
    Released,
    Dismissed,
    Replaced,
}

#[derive(Debug, Clone)]
pub(super) struct Handoff {
    id: String,
    generation: i64,
    /// Another bot asked for it (`asks.rs`). Otherwise it is a bot's own work.
    ask: bool,
    asking_run: RunId,
    source: TaskId,
    source_generation: i64,
    agent: AgentId,
    thread: Option<TaskId>,
    pub(super) task: TaskId,
    root: String,
    pub(super) state: State,
    pub(super) ended: Option<WorkEnd>,
    pub(super) result_run: Option<RunId>,
    /// Runs up to this one belong to an earlier try.
    pub(super) after: Option<RunId>,
    pub(super) created_at: i64,
    pub(super) ended_at: Option<i64>,
    /// It took more than a day, and the owner was told.
    pub(super) stalled: bool,
}

/// One thread or piece of work, for its line on a card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkView {
    /// Names this try of it. Empty for a thread the owner started.
    pub id: Option<String>,
    /// The work itself. A thread the owner started has none.
    pub task: Option<BotTask>,
    pub thread: Option<TaskId>,
    pub ended: Option<WorkEnd>,
    /// The bot waits until the owner brings the result over or dismisses it.
    pub held: bool,
    pub answer: Option<WorkAnswer>,
    /// It failed or was stopped, and can be tried again.
    pub can_retry: bool,
    /// Its run that is going.
    pub running: Option<RunId>,
    /// Something in it waits for the owner.
    pub asks: bool,
    /// An input of it waits to run.
    pub waits: bool,
    /// How its last run ended, and which one that was.
    pub last: Option<(RunId, RunStatus)>,
    pub cost_e7: i64,
    pub unpriced: bool,
}

/// The end of work the owner may be told about on his phone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkAlert {
    /// The same for the same end, so it is said once.
    pub id: String,
    pub agent_id: AgentId,
    /// The conversation it is told in, and the one it can be read in.
    pub chat: TaskId,
    pub open: TaskId,
    /// Whether `open` is a thread.
    pub thread: bool,
    /// `None`: it has not ended after a day.
    pub ended: Option<WorkEnd>,
    pub muted: bool,
    /// `agent_id` asked another bot for it.
    pub asked: bool,
}

fn from_row(row: &Row<'_>) -> rusqlite::Result<Handoff> {
    let ended: Option<String> = row.get("ended")?;
    let stalled: Option<i64> = row.get("stalled_at")?;
    Ok(Handoff {
        id: row.get("id")?,
        generation: row.get("generation")?,
        ask: row.get::<_, String>("kind")? == "ask",
        asking_run: get_id(row, "asking_run_id")?,
        source: get_id(row, "source_chat_id")?,
        source_generation: row.get("source_generation")?,
        agent: get_id(row, "target_agent_id")?,
        thread: get_opt_id(row, "thread_id")?,
        task: get_id(row, "task_id")?,
        root: row.get("root_id")?,
        state: get_enum(row, "state")?,
        ended: ended.as_deref().and_then(parse_enum),
        result_run: get_opt_id(row, "result_run_id")?,
        after: get_opt_id(row, "after_run_id")?,
        created_at: row.get("created_at")?,
        ended_at: row.get("ended_at")?,
        stalled: stalled.is_some(),
    })
}

fn read(conn: &Connection, filter: &str, values: &[&str]) -> Result<Vec<Handoff>> {
    let mut statement = conn.prepare_cached(&format!(
        "SELECT * FROM handoffs WHERE {filter} ORDER BY created_at, id"
    ))?;
    let rows = statement.query_map(rusqlite::params_from_iter(values), from_row)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// The row that counts for a task.
fn of_task(conn: &Connection, task: &TaskId) -> Result<Option<Handoff>> {
    Ok(read(
        conn,
        "task_id = ?1 AND state != 'replaced'",
        &[task.as_str()],
    )?
    .pop())
}

impl Handoff {
    /// Its ID with the try, so an old screen cannot settle a newer one.
    pub(super) fn name(&self) -> String {
        format!("{}:{}", self.id, self.generation)
    }

    fn named(conn: &Connection, name: &str) -> Result<Self> {
        let known = name.rsplit_once(':').and_then(|(id, generation)| {
            let generation: i64 = generation.parse().ok()?;
            Some((id, generation))
        });
        let Some((id, generation)) = known else {
            return Err(StoreError::NotFound(format!("work {name}")));
        };
        conn.query_row(
            "SELECT * FROM handoffs WHERE id = ?1 AND generation = ?2",
            params![id, generation],
            from_row,
        )
        .optional()?
        .ok_or_else(|| StoreError::NotFound(format!("work {name}")))
    }

    /// The same for what the owner does with a bot's own work. What another bot was asked for is
    /// stopped as a request, and it is never tried again or dismissed from here.
    fn own(conn: &Connection, name: &str) -> Result<Self> {
        let work = Self::named(conn, name)?;
        if work.ask {
            return Err(StoreError::Invalid(
                "Another bot was asked for this work, so it is stopped as a request.".into(),
            ));
        }
        Ok(work)
    }

    /// Moves it on. `false`: somebody else was first.
    fn swap(&mut self, tx: &Transaction<'_>, from: State, to: State) -> Result<bool> {
        let moved = tx.execute(
            "UPDATE handoffs SET state = ?4 WHERE id = ?1 AND generation = ?2 AND state = ?3",
            params![self.id, self.generation, enum_str(&from), enum_str(&to)],
        )? == 1;
        if moved {
            self.state = to;
            changed(tx, &self.source)?;
            if let Some(thread) = &self.thread {
                changed(tx, thread)?;
            }
        }
        Ok(moved)
    }

    fn end(
        &mut self,
        tx: &Transaction<'_>,
        ended: WorkEnd,
        run: Option<RunId>,
        now: i64,
    ) -> Result<()> {
        tx.execute(
            "UPDATE handoffs SET ended = ?3, result_run_id = ?4, ended_at = ?5
             WHERE id = ?1 AND generation = ?2",
            params![
                self.id,
                self.generation,
                enum_str(&ended),
                run.as_ref().map(RunId::as_str),
                now
            ],
        )?;
        self.ended = Some(ended);
        self.result_run = run;
        Ok(())
    }

    /// Begins the next try of it, which counts only the runs from now on. The caller has replaced
    /// this one.
    fn again(&self, tx: &Transaction<'_>, root: &str, now: i64) -> Result<()> {
        tx.execute(
            "INSERT INTO handoffs (id, generation, kind, asking_run_id, asking_agent_id,
                 source_chat_id, source_generation, target_agent_id, thread_id, task_id,
                 root_id, after_run_id, created_at)
             SELECT id, generation + 1, kind, asking_run_id, asking_agent_id, source_chat_id,
                 source_generation, target_agent_id, thread_id, task_id, ?3,
                 (SELECT id FROM runs WHERE task_id = handoffs.task_id ORDER BY id DESC LIMIT 1), ?4
             FROM handoffs WHERE id = ?1 AND generation = ?2",
            params![self.id, self.generation, root, now],
        )?;
        Ok(())
    }

    /// The conversation the work belongs to.
    fn home(&self) -> &TaskId {
        self.thread.as_ref().unwrap_or(&self.source)
    }
}

pub(super) fn changed(tx: &Transaction<'_>, chat: &TaskId) -> Result<()> {
    tx.execute(
        "INSERT OR IGNORE INTO changed_chats (id) VALUES (?1)",
        [chat.as_str()],
    )?;
    Ok(())
}

/// A line about another conversation. No bot is ever given it.
fn note(
    tx: &Transaction<'_>,
    chat: &TaskId,
    words: &str,
    about: Option<&TaskId>,
    task: Option<&TaskId>,
    now: i64,
) -> Result<()> {
    if chat_opt(tx, chat)?.is_none_or(|chat| chat.deleted_at.is_some()) {
        return Ok(());
    }
    // A task can have several lines, and the same reference cannot be there twice.
    let points_to = match task {
        Some(task)
            if !tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM bot_chat_entries WHERE chat_task_id = ?1
                     AND ref_type = 'task' AND ref_id = ?2 AND kind = 'note')",
                [chat.as_str(), task.as_str()],
                |row| row.get::<_, bool>(0),
            )? =>
        {
            Some(BotEntryRef::Task(task.clone()))
        }
        _ => None,
    };
    append_in(
        tx,
        chat,
        &NewEntry {
            text: Some(words),
            source_chat: about,
            points_to,
            ..NewEntry::of(BotEntryKind::Note)
        },
        now,
    )?;
    changed(tx, chat)
}

/// Puts the card about work into a conversation, once for each thing it is about.
fn card(
    tx: &Transaction<'_>,
    chat: &TaskId,
    about: (&str, &str),
    run: Option<&RunId>,
    source: Option<&TaskId>,
    now: i64,
) -> Result<()> {
    let there: bool = tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM bot_chat_entries WHERE chat_task_id = ?1 AND ref_type = ?2
             AND ref_id = ?3 AND kind = 'work')",
        params![chat.as_str(), about.0, about.1],
        |row| row.get(0),
    )?;
    if !there {
        append_in(
            tx,
            chat,
            &NewEntry {
                points_to: Some(BotEntryRef::Other(about.0.into(), about.1.into())),
                run_id: run,
                source_chat: source,
                ..NewEntry::of(BotEntryKind::Work)
            },
            now,
        )?;
    }
    changed(tx, chat)
}

/// What a card points to: everything one run started, one piece of work, or a thread of the owner.
const OF_RUN: &str = "handoffs";
const ONE: &str = "handoff";
const THREAD: &str = "thread";

/// The owner's first message in a thread of his own puts its card into the main chat, where he
/// started it. He did it himself, so it is not new to him.
pub(super) fn show_thread_in_main(tx: &Transaction<'_>, thread: &BotChat, now: i64) -> Result<()> {
    let (Some(main), None) = (&thread.main_task_id, &thread.started_by_run_id) else {
        return Ok(());
    };
    let first: bool = tx.query_row(
        "SELECT NOT EXISTS (SELECT 1 FROM bot_chat_entries WHERE chat_task_id = ?1
             AND kind IN ('owner', 'reply', 'failure'))",
        [thread.task_id.as_str()],
        |row| row.get(0),
    )?;
    if !first {
        return Ok(());
    }
    let before = chat_in(tx, main)?.last_seq;
    let id = thread.task_id.as_str();
    card(tx, main, (THREAD, id), None, Some(&thread.task_id), now)?;
    tx.execute(
        "UPDATE bot_chats SET last_read_seq = last_seq WHERE task_id = ?1 AND last_read_seq >= ?2",
        params![main.as_str(), before],
    )?;
    Ok(())
}

/// The conversation a run may start work from, and what the run is.
pub(super) struct Asking {
    pub(super) chat: BotChat,
    pub(super) agent: AgentId,
    pub(super) root: String,
}

/// The run must still be going and talk in the conversation as it is now.
pub(super) fn asking(conn: &Connection, run: &RunId) -> Result<Asking> {
    let gone = || {
        StoreError::Conflict(
            "This conversation was started fresh or ended, so nothing new starts from it.".into(),
        )
    };
    struct Facts {
        agent: AgentId,
        task: Option<TaskId>,
        root: Option<String>,
        generation: Option<i64>,
        talks: bool,
        going: bool,
        last: bool,
    }
    let facts = conn
        .query_row(
            "SELECT agent_id, task_id, root_id, origin_chat_generation, final_answer,
                 status IN ('queued', 'running') AS going, purpose IS 'chat' AS talks
             FROM runs WHERE id = ?1",
            [run.as_str()],
            |row| {
                Ok(Facts {
                    agent: get_id(row, "agent_id")?,
                    task: get_opt_id(row, "task_id")?,
                    root: row.get("root_id")?,
                    generation: row.get("origin_chat_generation")?,
                    talks: row.get("talks")?,
                    going: row.get("going")?,
                    last: row.get("final_answer")?,
                })
            },
        )
        .optional()?
        .ok_or_else(|| StoreError::NotFound(format!("run {run}")))?;
    if facts.last {
        return Err(StoreError::Conflict(
            "A final answer cannot start work.".into(),
        ));
    }
    let root = facts.root.ok_or_else(|| {
        StoreError::Conflict("What started this run is unknown, so it starts nothing.".into())
    })?;
    let chat = match &facts.task {
        Some(task) if facts.talks => chat_opt(conn, task)?,
        _ => None,
    };
    let chat = chat
        .filter(|chat| chat.agent_id == facts.agent)
        .ok_or_else(|| StoreError::Invalid("This works only in a chat with the owner.".into()))?;
    if !super::run_lanes::chats_on(conn)?
        || !facts.going
        || chat.archived_at.is_some()
        || chat.deleted_at.is_some()
        || facts.generation != Some(chat.generation)
        || bot_chats::was_ended(conn, run)?
    {
        return Err(gone());
    }
    Ok(Asking {
        chat,
        agent: facts.agent,
        root,
    })
}

fn checked<'a>(work: &NewWork<'a>, title_chars: usize) -> Result<(&'a str, &'a str)> {
    let (title, brief) = (work.title.trim(), work.brief.trim());
    if title.is_empty() || title.chars().count() > title_chars {
        return Err(StoreError::Invalid(format!(
            "The title has 1 to {title_chars} characters."
        )));
    }
    if brief.is_empty() || brief.chars().count() > MAX_BRIEF_CHARS {
        return Err(StoreError::Invalid(format!(
            "The brief has 1 to {MAX_BRIEF_CHARS} characters."
        )));
    }
    Ok((title, brief))
}

/// Whether a run started or wrote to something that goes on without it. Its message is not given to
/// another tool then, also when the tool failed before it reported the call.
pub(super) fn has_handed_off(conn: &Connection, run: &RunId) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM handoffs WHERE asking_run_id = ?1)
             OR EXISTS (SELECT 1 FROM handoff_asks WHERE asking_run_id = ?1)
             OR EXISTS (SELECT 1 FROM wake_causes WHERE source_kind = 'entry'
                 AND parent_run_id = ?1)",
        [run.as_str()],
        |row| row.get(0),
    )?)
}

/// Refuses more than one reply may start, and the same request twice. A reply that is tried again
/// also counts what the tries before it started, unless that failed or was stopped.
fn check_more(
    conn: &Connection,
    run: &RunId,
    title: &str,
    brief: &str,
    most: usize,
    what: &str,
) -> Result<()> {
    let same: Option<i64> = conn
        .query_row(
            "WITH RECURSIVE tries(id) AS (SELECT ?1 UNION
                 SELECT b.id FROM tries JOIN runs r ON r.id = tries.id
                 JOIN runs b ON b.id = r.parent_run_id AND b.task_id = r.task_id)
             SELECT t.number FROM tries JOIN handoffs h ON h.asking_run_id = tries.id
             JOIN tasks t ON t.id = h.task_id
             WHERE t.title = ?2 AND t.description = ?3 AND h.state != 'replaced'
               AND (h.asking_run_id = ?1 OR coalesce(h.ended, 'done') = 'done') LIMIT 1",
            params![run.as_str(), title, brief],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(number) = same {
        return Err(StoreError::Conflict(format!(
            "You started exactly this already, as task #{number}."
        )));
    }
    let started: i64 = conn.query_row(
        "SELECT count(*) FROM handoffs WHERE asking_run_id = ?1 AND generation = 1
             AND kind = 'self_work'",
        [run.as_str()],
        |row| row.get(0),
    )?;
    if usize::try_from(started).unwrap_or(most) >= most {
        return Err(StoreError::Conflict(format!(
            "One reply starts at most {most} {what}. Tell the owner what is left."
        )));
    }
    Ok(())
}

/// Writes the task of work a bot gave itself, its one wake-up and its row. The caller has bound
/// the start and says which conversation it belongs to.
fn hand_off(
    tx: &Transaction<'_>,
    run: &RunId,
    from: &Asking,
    work: &NewWork<'_>,
    (title, brief): (&str, &str),
    thread: Option<&TaskId>,
    now: i64,
) -> Result<(String, Task)> {
    let actor = Actor::Agent(from.agent.clone());
    let own = work.model.is_some() || work.effort.is_some();
    if let Some(project) = work.project {
        super::tasks::check_tool_project(tx, &from.agent, None, project)?;
    }
    let (task, _) = super::tasks::insert_task_bundle_with_uploads(
        tx,
        &NewTask {
            title: title.to_owned(),
            description: brief.to_owned(),
            status: TaskStatus::Todo,
            kind: TaskKind::Work,
            priority: TaskPriority::Medium,
            project_id: work.project.cloned(),
            // The brief says where the work is done, and a default could be another project.
            inherit_default_project: false,
            assignee_agent_id: Some(from.agent.clone()),
            assignee_team_id: None,
            parent_task_id: None,
            created_by: actor.clone(),
            blocked_by: Vec::new(),
            workspace_mode: None,
            model_override: work.model.map(ToOwned::to_owned),
            effort_override: work.effort.map(ToOwned::to_owned),
            model_override_set_by: own.then_some(actor),
            invoked_skill_path: None,
            invocation: None,
        },
        None,
        Start::Run(run),
        now,
        &[],
    )?;
    let home = thread.unwrap_or(&from.chat.task_id);
    bot_chats::adopt_task(tx, home, &task.id)?;
    let id = TaskId::new().to_string();
    // A task an agent gives itself wakes nobody, so this one is asked for by itself.
    super::tasks::insert_wakeup(
        tx,
        &from.agent,
        Some(&task.id),
        WakeReason::Assignment,
        now,
        Input::new(Start::Run(run), "handoff", &id),
    )?;
    insert_row(tx, &id, run, &from.chat, thread, &task.id, &from.root, now)?;
    Ok((id, get_task(tx, &task.id)?))
}

#[allow(clippy::too_many_arguments)]
fn insert_row(
    tx: &Transaction<'_>,
    id: &str,
    run: &RunId,
    source: &BotChat,
    thread: Option<&TaskId>,
    task: &TaskId,
    root: &str,
    now: i64,
) -> Result<()> {
    tx.execute(
        "INSERT INTO handoffs (id, kind, asking_run_id, asking_agent_id, source_chat_id,
             source_generation, target_agent_id, thread_id, task_id, root_id, created_at)
         VALUES (?1, 'self_work', ?2, ?3, ?4, ?5, ?3, ?6, ?7, ?8, ?9)",
        params![
            id,
            run.as_str(),
            source.agent_id.as_str(),
            source.task_id.as_str(),
            source.generation,
            thread.map(TaskId::as_str),
            task.as_str(),
            root,
            now
        ],
    )?;
    Ok(())
}

/// Whether work is over, and the run whose words are its result: the last one of this try, and only
/// when that one succeeded. Waiting for the owner, for money, for a review, for its turn or for
/// another bot it asked is not an end. `DUE` finds the same work with a query.
fn end_of(conn: &Connection, work: &Handoff) -> Result<Option<(WorkEnd, Option<RunId>)>> {
    struct Facts {
        status: TaskStatus,
        theirs: bool,
        going: bool,
        waits: bool,
        asks: bool,
        woken: bool,
    }
    let facts = conn
        .prepare_cached(
            "SELECT t.status, t.assignee_agent_id IS ?2 AS theirs,
                 EXISTS (SELECT 1 FROM runs WHERE task_id = t.id
                     AND status IN ('queued', 'running')) AS going,
                 EXISTS (SELECT 1 FROM wakeups WHERE task_id = t.id AND status = 'pending') AS waits,
                 EXISTS (SELECT 1 FROM approvals WHERE task_id = t.id AND status = 'pending')
                     OR EXISTS (SELECT 1 FROM inbox_items WHERE task_id = t.id AND done_at IS NULL
                         AND kind IN ('question', 'action_needed', 'decision'))
                     OR EXISTS (SELECT 1 FROM handoff_asks a WHERE a.source_id = t.id
                         AND a.in_chat = 0 AND a.reply != 'none' AND (a.state = 'refused'
                             OR EXISTS (SELECT 1 FROM handoffs o WHERE o.id = a.id
                                 AND o.state IN ('open', 'ended')))) AS asks,
                 EXISTS (SELECT 1 FROM wakeups w JOIN handoffs h ON h.task_id = w.task_id
                     WHERE w.task_id = t.id AND h.id = ?3 AND h.generation = ?4
                       AND w.created_at >= h.created_at) AS woken
             FROM tasks t WHERE t.id = ?1",
        )?
        .query_row(
            params![
                work.task.as_str(),
                work.agent.as_str(),
                work.id,
                work.generation
            ],
            |row| {
                Ok(Facts {
                    status: get_enum(row, "status")?,
                    theirs: row.get("theirs")?,
                    going: row.get("going")?,
                    waits: row.get("waits")?,
                    asks: row.get("asks")?,
                    woken: row.get("woken")?,
                })
            },
        )?;
    if facts.going {
        return Ok(None);
    }
    let last = last_run(conn, &work.task, work.after.as_ref())?;
    let run = last.clone().map(|(run, _)| run);
    if facts.status == TaskStatus::Done {
        // The words of an earlier run are no result when the last one failed.
        let good = last.filter(|(_, status)| *status == RunStatus::Succeeded);
        return Ok(Some((WorkEnd::Done, good.map(|(run, _)| run))));
    }
    if facts.status == TaskStatus::Cancelled || !facts.theirs {
        return Ok(Some((WorkEnd::Stopped, run)));
    }
    // In review it waits for the owner, however its last run ended.
    if facts.waits || facts.asks || facts.status == TaskStatus::InReview {
        return Ok(None);
    }
    Ok(match last {
        // Its wake-up was dropped before it ran, so nothing will ever do it. Opened again by
        // somebody who woke nobody, it waits.
        None => facts.woken.then_some((WorkEnd::Failed, None)),
        Some((_, RunStatus::Failed | RunStatus::TimedOut)) => Some((WorkEnd::Failed, run)),
        Some((_, RunStatus::Cancelled)) => Some((WorkEnd::Stopped, run)),
        Some(_) => None,
    })
}

/// The newest run of a task, of those after `after`.
fn last_run(
    conn: &Connection,
    task: &TaskId,
    after: Option<&RunId>,
) -> Result<Option<(RunId, RunStatus)>> {
    Ok(conn
        .prepare_cached(
            "SELECT id, status FROM runs WHERE task_id = ?1 AND id > ?2 ORDER BY id DESC LIMIT 1",
        )?
        .query_row(
            params![task.as_str(), after.map_or("", RunId::as_str)],
            |row| Ok((get_id(row, "id")?, get_enum(row, "status")?)),
        )
        .optional()?)
}

/// Does something about a hand-off next to a change that must not fail because of it, such as the
/// end of a run. When it fails, only its own writes are taken back and the error is returned
/// inside. The work stays open, so the next pass of the scheduler does it and says what is wrong.
fn apart(
    tx: &Transaction<'_>,
    act: impl FnOnce() -> Result<()>,
) -> Result<std::result::Result<(), StoreError>> {
    tx.execute_batch("SAVEPOINT handoff")?;
    let done = act();
    tx.execute_batch(if done.is_ok() {
        "RELEASE handoff"
    } else {
        "ROLLBACK TO handoff; RELEASE handoff"
    })?;
    Ok(done)
}

/// Looks whether the work on this task is over, and does what follows. Call it in the transaction
/// of anything that can end work, which never fails because of it. A task nobody handed off, and
/// one that is settled, changes nothing.
pub(super) fn settle(tx: &Transaction<'_>, task: &TaskId, now: i64) -> Result<()> {
    let _ = apart(tx, || settle_in(tx, task, now))?;
    Ok(())
}

fn settle_in(tx: &Transaction<'_>, task: &TaskId, now: i64) -> Result<()> {
    let Some(mut work) = of_task(tx, task)?.filter(|work| work.state == State::Open) else {
        return Ok(());
    };
    let Some((ended, run)) = end_of(tx, &work)? else {
        return Ok(());
    };
    work.end(tx, ended, run, now)?;
    if work.thread.is_none() {
        work.swap(tx, State::Open, State::Ended)?;
        return came_back(tx, work, now);
    }
    work.swap(tx, State::Open, State::Held)?;
    if !still_known(tx, &work)? {
        // The thread was told to forget this. The main chat was not, so the owner decides.
        note(tx, work.home(), FORGOTTEN, None, Some(&work.task), now)?;
        return Ok(());
    }
    show_result(tx, &work, now)?;
    give_over_by_itself(tx, work, now)
}

const FORGOTTEN: &str = "Work from before the fresh start is over.";

/// Whether the conversation the work belongs to is the one it was given in, and did not start
/// fresh since.
fn still_known(conn: &Connection, work: &Handoff) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM tasks t JOIN bot_chats c ON c.task_id = t.origin_chat_id
             WHERE t.id = ?1 AND c.task_id = ?2 AND c.generation = t.origin_chat_generation)",
        params![work.task.as_str(), work.home().as_str()],
        |row| row.get(0),
    )?)
}

/// The run has ended: its own work may be over, and what it asked for can come back now.
pub(super) fn after_run(tx: &Transaction<'_>, run: &Run, now: i64) -> Result<()> {
    if let Some(task) = &run.task_id {
        settle(tx, task, now)?;
    }
    let _ = apart(tx, || give_back(tx, &run.id, now))?;
    let _ = apart(tx, || asks::return_to_task(tx, &run.id, now))?;
    Ok(())
}

/// The tasks of open work that is over, the oldest first. The same conditions as in `end_of`: a
/// row it finds in vain would keep its place in every pass.
const DUE: &str = "SELECT h.task_id FROM handoffs h JOIN tasks t ON t.id = h.task_id
    WHERE h.state = 'open'
      AND NOT EXISTS (SELECT 1 FROM runs WHERE task_id = t.id AND status IN ('queued', 'running'))
      AND (t.status IN ('done', 'cancelled') OR t.assignee_agent_id IS NOT h.target_agent_id
        OR (t.status != 'in_review'
          AND NOT EXISTS (SELECT 1 FROM wakeups WHERE task_id = t.id AND status = 'pending')
          AND NOT EXISTS (SELECT 1 FROM approvals WHERE task_id = t.id AND status = 'pending')
          AND NOT EXISTS (SELECT 1 FROM inbox_items WHERE task_id = t.id AND done_at IS NULL
              AND kind IN ('question', 'action_needed', 'decision'))
          AND NOT EXISTS (SELECT 1 FROM handoff_asks a WHERE a.source_id = t.id AND a.in_chat = 0
              AND a.reply != 'none' AND (a.state = 'refused' OR EXISTS (SELECT 1 FROM handoffs o
                  WHERE o.id = a.id AND o.state IN ('open', 'ended'))))
          AND coalesce(
              (SELECT status IN ('failed', 'timed_out', 'cancelled') FROM runs
                   WHERE task_id = t.id AND id > coalesce(h.after_run_id, '')
                   ORDER BY id DESC LIMIT 1),
              EXISTS (SELECT 1 FROM wakeups w WHERE w.task_id = t.id
                  AND w.created_at >= h.created_at))))
    ORDER BY h.created_at LIMIT ?1";

/// The runs of chats whose work is all over and was not given back. The same conditions as in
/// `give_back`. Results of other bots wait while the owner paused that. What a task asked for is
/// looked for by `asks::due_runs`.
const DUE_GROUPS: &str = "SELECT DISTINCT g.run FROM (
        SELECT h.asking_run_id AS run FROM handoffs h WHERE h.state = 'ended'
            AND NOT EXISTS (SELECT 1 FROM handoff_asks a WHERE a.id = h.id AND a.in_chat = 0)
        UNION SELECT asking_run_id FROM handoff_asks WHERE state = 'refused' AND in_chat = 1) g
    WHERE NOT EXISTS (SELECT 1 FROM handoffs o LEFT JOIN handoff_asks a ON a.id = o.id
          WHERE o.asking_run_id = g.run AND o.thread_id IS NULL AND o.state = 'open'
            AND a.reply IS NOT 'none')
      AND NOT EXISTS (SELECT 1 FROM handoff_asks a WHERE a.asking_run_id = g.run
          AND a.state = 'waiting' AND a.reply != 'none')
      AND NOT EXISTS (SELECT 1 FROM runs WHERE id = g.run AND status IN ('queued', 'running'))
      AND NOT (EXISTS (SELECT 1 FROM handoff_settings WHERE paused = 1)
          AND EXISTS (SELECT 1 FROM handoff_asks a WHERE a.asking_run_id = g.run
              AND a.reply != 'none' AND a.state IN ('sent', 'refused')))
    ORDER BY g.run LIMIT ?1";

/// Up to `most` of what ended and is not settled. -1 is all of it.
fn due(conn: &Connection, most: i64) -> Result<(Vec<TaskId>, Vec<RunId>)> {
    let tasks = conn
        .prepare_cached(DUE)?
        .query_map([most], |row| get_id(row, "task_id"))?
        .collect::<rusqlite::Result<_>>()?;
    let groups = conn
        .prepare_cached(DUE_GROUPS)?
        .query_map([most], |row| get_id(row, "run"))?
        .collect::<rusqlite::Result<_>>()?;
    Ok((tasks, groups))
}

/// Settles whatever ended without anybody noticing. Repeating it changes nothing.
pub(super) fn settle_all(tx: &Transaction<'_>, now: i64) -> Result<()> {
    settle_due(tx, -1, now).map(|_| ())
}

/// Returns what went wrong first. The other work is settled all the same.
fn settle_due(tx: &Transaction<'_>, most: i64, now: i64) -> Result<Option<StoreError>> {
    let (tasks, _) = due(tx, most)?;
    let mut wrong = None;
    for task in tasks {
        let done = apart(tx, || settle_in(tx, &task, now))?;
        wrong = wrong.or(done.err());
    }
    // After the tasks, because their ends can complete a group.
    let (_, groups) = due(tx, most)?;
    for run in groups {
        let done = apart(tx, || give_back(tx, &run, now))?;
        wrong = wrong.or(done.err());
    }
    for run in asks::due_runs(tx, most)? {
        let done = apart(tx, || asks::return_to_task(tx, &run, now))?;
        wrong = wrong.or(done.err());
    }
    Ok(wrong)
}

/// The words of a result, when there are any.
pub(super) fn words_of(conn: &Connection, work: &Handoff) -> Result<Option<String>> {
    let Some(run) = &work.result_run else {
        return Ok(None);
    };
    if work.ended != Some(WorkEnd::Done) {
        return Ok(None);
    }
    let words: Option<String> = conn.query_row(
        "SELECT result_text FROM runs WHERE id = ?1",
        [run.as_str()],
        |row| row.get(0),
    )?;
    Ok(words.filter(|words| !words.trim().is_empty()))
}

/// Whether an agent's words are kept to its own conversation.
fn low_trust(conn: &Connection, agent: &AgentId) -> Result<bool> {
    Ok(super::teams::read_agent(conn, agent)?.trust == AgentTrust::Low)
}

/// Writes how the work ended into the conversation it belongs to, as information for the bot.
fn show_result(tx: &Transaction<'_>, work: &Handoff, now: i64) -> Result<i64> {
    let number = get_task(tx, &work.task)?.number;
    let has_words = words_of(tx, work)?.is_some();
    let asked = if work.ask {
        asks::of_handoff(tx, &work.id)?
    } else {
        None
    };
    let text = match work.ended {
        Some(WorkEnd::Done) if has_words => None,
        _ if asked.is_some() => {
            let name = plain_name(tx, &work.agent)?;
            Some(match work.ended {
                Some(WorkEnd::Done) => {
                    format!("{name} finished task #{number} and left no answer.")
                }
                Some(WorkEnd::Stopped) if asked.as_ref().is_some_and(|ask| ask.archived()) => {
                    format!("{name} was archived before task #{number} was over. It has no result.")
                }
                Some(WorkEnd::Stopped) => {
                    format!("Task #{number} of {name} was stopped. It has no result.")
                }
                _ if asked.is_some_and(|ask| ask.is_program()) => format!(
                    "{name} runs the owner's own script or web service now, so nothing more of task \
                     #{number} was started. Ask again, and the owner decides."
                ),
                _ => format!("{name} could not do task #{number}. It has no result."),
            })
        }
        Some(WorkEnd::Done) => Some(format!("Task #{number} is done. It left no answer.")),
        Some(WorkEnd::Stopped) => Some(format!("Task #{number} was stopped. It has no result.")),
        _ => Some(format!(
            "Task #{number} failed. It has no result, and only the owner can try it again."
        )),
    };
    let points_to = match (&text, &work.result_run) {
        (None, Some(run)) => BotEntryRef::Run(run.clone()),
        _ => BotEntryRef::Other(ONE.into(), work.name()),
    };
    let seq = append_in(
        tx,
        work.home(),
        &NewEntry {
            points_to: Some(points_to),
            // What zerohead says about the end is not the bot's own word.
            low_trust: has_words && low_trust(tx, &work.agent)?,
            text: text.as_deref(),
            run_id: work.result_run.as_ref(),
            ..NewEntry::of(BotEntryKind::Result)
        },
        now,
    )?;
    tx.execute(
        "UPDATE tasks SET last_message_at = ?2, updated_at = ?2 WHERE id = ?1",
        params![work.home().as_str(), now],
    )?;
    changed(tx, work.home())?;
    Ok(seq)
}

/// Asks the bot for one reply about an entry of its chat, under the start of the request.
fn wake(
    tx: &Transaction<'_>,
    agent: &AgentId,
    chat: &TaskId,
    seq: i64,
    start: Start<'_>,
    now: i64,
) -> Result<()> {
    super::tasks::insert_wakeup(
        tx,
        agent,
        Some(chat),
        WakeReason::Comment,
        now,
        Input::new(start, "entry", &format!("{chat}:{seq}")),
    )
}

/// Work without a thread of its own has just ended. Where it goes depends on where it was asked.
fn came_back(tx: &Transaction<'_>, mut work: Handoff, now: i64) -> Result<()> {
    let asked = if work.ask {
        asks::of_handoff(tx, &work.id)?
    } else {
        None
    };
    match asked {
        // Nobody waits for it. The owner reads in the chat that it is over.
        Some(ask) if ask.reply == HandoffReply::None => {
            if work.swap(tx, State::Ended, State::Released)? && ask.in_chat {
                let name = plain_name(tx, &work.agent)?;
                let line = match work.ended {
                    Some(WorkEnd::Done) => format!("{name} did it: {}", ask.what),
                    Some(WorkEnd::Stopped) => format!("Stopped for {name}: {}", ask.what),
                    _ => format!("{name} could not do it: {}", ask.what),
                };
                note(tx, &work.source, &line, None, Some(&work.task), now)?;
            }
            Ok(())
        }
        Some(ask) if !ask.in_chat => asks::return_to_task(tx, &work.asking_run, now),
        _ => give_back(tx, &work.asking_run, now),
    }
}

/// Gives all work one run of a chat asked for back to that chat, once the run and all of the work
/// are over: its own work, that of other bots, and what the owner did not allow to be asked. It
/// makes one reply. Work that was only stopped makes none.
pub(super) fn give_back(tx: &Transaction<'_>, asking_run: &RunId, now: i64) -> Result<()> {
    let mut group = read(
        tx,
        "asking_run_id = ?1 AND thread_id IS NULL AND state IN ('open', 'ended')
             AND NOT EXISTS (SELECT 1 FROM handoff_asks a WHERE a.id = handoffs.id
                 AND (a.reply = 'none' OR a.in_chat = 0))",
        &[asking_run.as_str()],
    )?;
    // One still waits for the owner's yes.
    let Some(mut unsent) = asks::unsent(tx, asking_run)? else {
        return Ok(());
    };
    if (group.is_empty() && unsent.is_empty())
        || group.iter().any(|work| work.state == State::Open)
        || ((!unsent.is_empty() || group.iter().any(|work| work.ask)) && asks::paused(tx)?)
    {
        return Ok(());
    }
    let going: bool = tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM runs WHERE id = ?1 AND status IN ('queued', 'running'))",
        [asking_run.as_str()],
        |row| row.get(0),
    )?;
    if going {
        return Ok(());
    }
    let (source, generation, agent) = match (group.first(), unsent.first()) {
        (Some(work), _) => {
            let asker: AgentId = tx.query_row(
                "SELECT asking_agent_id FROM handoffs WHERE id = ?1 AND generation = ?2",
                params![work.id, work.generation],
                |row| get_id(row, "asking_agent_id"),
            )?;
            (work.source.clone(), work.source_generation, asker)
        }
        (None, Some(ask)) => (
            ask.source.clone(),
            ask.source_generation(),
            ask.from.clone(),
        ),
        (None, None) => return Ok(()),
    };
    let chat = chat_opt(tx, &source)?.filter(|chat| chat.deleted_at.is_none());
    let current =
        chat.is_some_and(|chat| chat.generation == generation && chat.archived_at.is_none());
    // The entries, and whether each is worth a reply.
    let mut shown = Vec::new();
    for work in &mut group {
        if current {
            let archived =
                work.ask && asks::of_handoff(tx, &work.id)?.is_some_and(|ask| ask.archived());
            if work.swap(tx, State::Ended, State::Released)? {
                let news = work.ended != Some(WorkEnd::Stopped) || archived;
                shown.push((show_result(tx, work, now)?, news, work.root.clone()));
            }
        } else if work.swap(tx, State::Ended, State::Dismissed)? {
            // The bot was told to forget what it asked for. Its work is there for the owner.
            note(tx, &source, FORGOTTEN, None, Some(&work.task), now)?;
        }
    }
    for ask in &mut unsent {
        let news = !ask.was_stopped();
        if !current {
            ask.forget(tx, now)?;
        } else if let Some(seq) = asks::tell_unsent(tx, ask, now)? {
            shown.push((seq, news, ask.root().to_owned()));
        }
    }
    if !shown.iter().any(|(_, news, _)| *news) {
        return Ok(());
    }
    for (seq, _, root) in shown {
        let start = Start::Back(&root, asking_run);
        wake(tx, &agent, &source, seq, start, now)?;
    }
    Ok(())
}

/// Takes the final answer of a thread over when the owner chose "always". Only whole answers he
/// would not have to shorten go, never the words of a bot with low trust, and never to a main chat
/// that started fresh since.
fn give_over_by_itself(tx: &Transaction<'_>, mut work: Handoff, now: i64) -> Result<()> {
    if bot_chats::read_bot(tx, &work.agent)?.threads_return != ThreadsReturn::Always
        || low_trust(tx, &work.agent)?
    {
        return Ok(());
    }
    let main = chat_in(tx, &work.source)?;
    let (Some(thread), Some(words)) = (work.thread.clone(), words_of(tx, &work)?) else {
        return Ok(());
    };
    let words = words.trim();
    if main.generation != work.source_generation
        || words.chars().count() > BRING_CHARS
        || !work.swap(tx, State::Held, State::Released)?
    {
        return Ok(());
    }
    let seq = hand_over(tx, &main, &thread, words, work.result_run.as_ref(), now)?;
    wake(
        tx,
        &work.agent,
        &main.task_id,
        seq,
        Start::Back(&work.root, &work.asking_run),
        now,
    )
}

/// Writes words of a thread into the main chat, and a line about it into the thread. `by_itself`
/// is the run whose answer went over without a press.
fn hand_over(
    tx: &Transaction<'_>,
    main: &BotChat,
    thread: &TaskId,
    words: &str,
    by_itself: Option<&RunId>,
    now: i64,
) -> Result<i64> {
    let seq = append_in(
        tx,
        &main.task_id,
        &NewEntry {
            text: Some(words),
            source_chat: Some(thread),
            run_id: by_itself,
            ..NewEntry::of(BotEntryKind::Brought)
        },
        now,
    )?;
    let line = if by_itself.is_some() {
        "The final answer went to the main chat by itself."
    } else {
        "Brought over to the main chat."
    };
    note(tx, thread, line, Some(&main.task_id), None, now)?;
    changed(tx, &main.task_id)?;
    Ok(seq)
}

/// The owner brings words of a thread over. With the result the bot waits for, they answer it: the
/// entry, the end of the waiting and the one reply are one step.
pub(super) fn bring_in(
    tx: &Transaction<'_>,
    main: &BotChat,
    thread: &TaskId,
    words: &str,
    result: Option<&str>,
    now: i64,
) -> Result<i64> {
    let Some(result) = result else {
        return hand_over(tx, main, thread, words, None, now);
    };
    let mut work = Handoff::named(tx, result)?;
    if work.thread.as_ref() != Some(thread) || !work.swap(tx, State::Held, State::Released)? {
        return Err(StoreError::Conflict(
            "This result went over already, or was dismissed.".into(),
        ));
    }
    let seq = hand_over(tx, main, thread, words, None, now)?;
    // A bot that started fresh reads it with the owner's next message, as anything else.
    if work.source == main.task_id && work.source_generation == main.generation {
        wake(
            tx,
            &work.agent,
            &main.task_id,
            seq,
            Start::Back(&work.root, &work.asking_run),
            now,
        )?;
    }
    Ok(seq)
}

/// Whether this is work whose result went back, or that nobody waits for any more. Opening it again
/// leaves a line and wakes nobody (`plan/51` §5). The owner can write to the task, or try it again
/// from its card. Given to another agent it is ordinary work of that one.
pub(super) fn is_settled(conn: &Connection, task: &TaskId, assignee: &AgentId) -> Result<bool> {
    Ok(of_task(conn, task)?.is_some_and(|work| {
        work.agent == *assignee && matches!(work.state, State::Released | State::Dismissed)
    }))
}

/// A task was opened again after it was closed. While its result is still here, a new try begins
/// and the bot waits for that one's result. One that went back stays there, and only a line says so.
pub(super) fn opened_again(tx: &Transaction<'_>, task: &TaskId, now: i64) -> Result<()> {
    let Some(mut work) = of_task(tx, task)? else {
        return Ok(());
    };
    match work.state {
        State::Held | State::Ended => {
            let from = work.state;
            if work.swap(tx, from, State::Replaced)? {
                work.again(tx, &work.root, now)?;
            }
        }
        State::Released | State::Dismissed => {
            let number = get_task(tx, task)?.number;
            note(
                tx,
                &work.source,
                &format!("Task #{number} was opened again."),
                work.thread.as_ref(),
                Some(task),
                now,
            )?;
        }
        State::Open | State::Replaced => {}
    }
    Ok(())
}

/// What becomes of the work of a conversation that is stopped or closed. Its own tasks end with
/// it. Work of its threads goes on when the main chat is stopped. Closed, a result that waited is
/// not waited for any more. Returns the tasks that were ended.
pub(super) fn end_of_chat(
    tx: &Transaction<'_>,
    chat: &TaskId,
    end: bot_chats::End<'_>,
    because: &str,
    tell: bool,
    now: i64,
) -> Result<Vec<Task>> {
    let (close, end_tasks) = match end {
        bot_chats::End::Stop => (false, true),
        bot_chats::End::Close(_) => (true, true),
        bot_chats::End::AgentGone(_) => (true, false),
    };
    let mut tasks = Vec::new();
    let mut told = false;
    for mut work in read(
        tx,
        "coalesce(thread_id, source_chat_id) = ?1 AND state IN ('open', 'ended', 'held')",
        &[chat.as_str()],
    )? {
        let from = work.state;
        if from == State::Held && !close {
            continue;
        }
        if from == State::Open {
            work.end(tx, WorkEnd::Stopped, None, now)?;
        }
        if !work.swap(tx, from, State::Dismissed)? {
            continue;
        }
        // Another bot does it only for this conversation, so nobody takes it over.
        if from == State::Open && (end_tasks || work.ask) {
            tasks.extend(cancel(tx, &work.task, now)?);
        }
        if work.thread.is_some() && tell && !told {
            note(tx, &work.source, because, work.thread.as_ref(), None, now)?;
            told = true;
        }
    }
    // What the bots that were asked asked in turn.
    tasks.extend(asks::end_below(
        tx,
        chat,
        "(SELECT id FROM tasks WHERE id = ?1 OR origin_chat_id = ?1)",
        now,
    )?);
    Ok(tasks)
}

/// A request in the try `generation`, or in its newest one. `None`: it was not sent.
pub(super) fn try_of(
    conn: &Connection,
    id: &str,
    generation: Option<i64>,
) -> Result<Option<Handoff>> {
    Ok(conn
        .prepare_cached(
            "SELECT * FROM handoffs WHERE id = ?1 AND kind = 'ask'
                 AND generation = coalesce(?2, generation) ORDER BY generation DESC LIMIT 1",
        )?
        .query_row(params![id, generation], from_row)
        .optional()?)
}

/// What a task asked for is over and its agent is told now. Returns the name of the try, or `None`
/// when somebody else was first. With `waits` false nobody is there to be told.
pub(super) fn return_ended(tx: &Transaction<'_>, id: &str, waits: bool) -> Result<Option<String>> {
    let Some(mut work) = try_of(tx, id, None)? else {
        return Ok(None);
    };
    let to = if waits {
        State::Released
    } else {
        State::Dismissed
    };
    Ok(work.swap(tx, State::Ended, to)?.then(|| work.name()))
}

/// The owner stopped a request, so it is over without a result. The caller ends its work.
pub(super) fn stop_ask(tx: &Transaction<'_>, mut work: Handoff, now: i64) -> Result<Option<Task>> {
    work.end(tx, WorkEnd::Stopped, None, now)?;
    work.swap(tx, State::Open, State::Ended)?;
    let task = cancel(tx, &work.task, now)?;
    // One that wants no answer is told at once.
    if asks::of_handoff(tx, &work.id)?.is_some_and(|ask| ask.reply == HandoffReply::None) {
        came_back(tx, work, now)?;
    }
    Ok(task)
}

/// The work of a request does not go on, so it is over as not done.
pub(super) fn not_begun(tx: &Transaction<'_>, mut work: Handoff, now: i64) -> Result<()> {
    tx.execute(
        "UPDATE wakeups SET status = 'done', updated_at = ?2
         WHERE task_id = ?1 AND status = 'pending'",
        params![work.task.as_str(), now],
    )?;
    work.end(tx, WorkEnd::Failed, None, now)?;
    work.swap(tx, State::Open, State::Ended)?;
    came_back(tx, work, now)
}

/// Ends a request nobody waits for any more, because what asked for it was stopped.
pub(super) fn drop_ask(tx: &Transaction<'_>, id: &str, now: i64) -> Result<Option<Task>> {
    let Some(mut work) = try_of(tx, id, None)? else {
        return Ok(None);
    };
    let from = work.state;
    if from == State::Open {
        work.end(tx, WorkEnd::Stopped, None, now)?;
    }
    if !matches!(from, State::Open | State::Ended) || !work.swap(tx, from, State::Dismissed)? {
        return Ok(None);
    }
    if from == State::Open {
        return cancel(tx, &work.task, now);
    }
    Ok(None)
}

fn cancel(tx: &Transaction<'_>, task: &TaskId, now: i64) -> Result<Option<Task>> {
    if get_task(tx, task)?.status.is_closed() {
        return Ok(None);
    }
    set_thread_status(tx, task, TaskStatus::Cancelled, &Actor::System, now).map(Some)
}

pub(super) fn cost_of(conn: &Connection, task: &TaskId) -> Result<(i64, bool)> {
    Ok(conn
        .prepare_cached(
            "SELECT coalesce(sum(coalesce(cost_e7, estimated_cost_e7, 0)), 0),
                 coalesce(max(started_at IS NOT NULL AND finished_at IS NOT NULL
                     AND cost_e7 IS NULL AND estimated_cost_e7 IS NULL), 0)
             FROM runs WHERE task_id = ?1",
        )?
        .query_row([task.as_str()], |row| Ok((row.get(0)?, row.get(1)?)))?)
}

fn view(conn: &Connection, work: Handoff) -> Result<WorkView> {
    let id = work.task.as_str();
    let task = conn
        .prepare_cached("SELECT id, number, title, kind, status FROM tasks WHERE id = ?1")?
        .query_row([id], |row| {
            Ok(BotTask {
                id: get_id(row, "id")?,
                number: row.get("number")?,
                title: row.get("title")?,
                kind: get_enum(row, "kind")?,
                status: get_enum(row, "status")?,
            })
        })?;
    let running = conn
        .prepare_cached(
            "SELECT id FROM runs WHERE task_id = ?1 AND status IN ('queued', 'running')
             ORDER BY id LIMIT 1",
        )?
        .query_row([id], |row| get_id(row, "id"))
        .optional()?;
    let (asks, waits): (bool, bool) = conn
        .prepare_cached(
            "SELECT t.status IN ('in_review', 'blocked')
                 OR EXISTS (SELECT 1 FROM approvals WHERE task_id = t.id AND status = 'pending')
                 OR EXISTS (SELECT 1 FROM inbox_items WHERE task_id = t.id AND done_at IS NULL
                     AND kind IN ('question', 'action_needed', 'decision')),
                 EXISTS (SELECT 1 FROM wakeups WHERE task_id = t.id AND status = 'pending')
             FROM tasks t WHERE t.id = ?1",
        )?
        .query_row([id], |row| Ok((row.get(0)?, row.get(1)?)))?;
    let answer = match work.state {
        State::Released => Some(WorkAnswer::Brought),
        State::Dismissed if work.ended == Some(WorkEnd::Done) => Some(WorkAnswer::Dismissed),
        State::Held => words_of(conn, &work)?.map(|words| {
            if words.trim().chars().count() > BRING_CHARS {
                WorkAnswer::TooLong
            } else {
                WorkAnswer::Ready
            }
        }),
        _ => None,
    };
    let (cost_e7, unpriced) = cost_of(conn, &work.task)?;
    Ok(WorkView {
        id: Some(work.name()),
        can_retry: can_retry(conn, &work)?,
        last: last_run(conn, &work.task, work.after.as_ref())?,
        thread: work.thread,
        ended: work.ended,
        held: work.state == State::Held,
        task: Some(task),
        answer,
        running,
        asks: asks && work.ended.is_none(),
        waits,
        cost_e7,
        unpriced,
    })
}

/// Work that failed or was stopped, in a conversation that is still there, that nobody opened
/// again meanwhile.
fn can_retry(conn: &Connection, work: &Handoff) -> Result<bool> {
    if !matches!(work.ended, Some(WorkEnd::Failed | WorkEnd::Stopped))
        || work.state == State::Replaced
    {
        return Ok(false);
    }
    let theirs: bool = conn.query_row(
        "SELECT assignee_agent_id IS ?2 AND NOT EXISTS (SELECT 1 FROM runs WHERE task_id = t.id
             AND status IN ('queued', 'running'))
             AND NOT EXISTS (SELECT 1 FROM wakeups WHERE task_id = t.id AND status = 'pending')
         FROM tasks t WHERE id = ?1",
        params![work.task.as_str(), work.agent.as_str()],
        |row| row.get(0),
    )?;
    let home = chat_opt(conn, work.home())?;
    Ok(theirs && home.is_some_and(|c| c.archived_at.is_none() && c.deleted_at.is_none()))
}

/// The lines of a card, by what it points to.
pub(super) fn views(conn: &Connection, about: &BotEntryRef) -> Result<Vec<WorkView>> {
    let BotEntryRef::Other(kind, id) = about else {
        return Ok(Vec::new());
    };
    match kind.as_str() {
        OF_RUN => read(
            conn,
            "asking_run_id = ?1 AND kind = 'self_work' AND state != 'replaced'",
            &[id],
        )?,
        ONE => read(conn, "id = ?1 AND state != 'replaced'", &[id])?,
        THREAD => {
            return Ok(vec![WorkView {
                id: None,
                task: None,
                thread: Some(id.as_str().into()),
                ended: None,
                held: false,
                answer: None,
                can_retry: false,
                running: None,
                asks: false,
                waits: false,
                last: None,
                cost_e7: 0,
                unpriced: false,
            }]);
        }
        _ => Vec::new(),
    }
    .into_iter()
    .map(|work| view(conn, work))
    .collect()
}

/// The work a thread was started for.
pub(super) fn of_thread(conn: &Connection, thread: &TaskId) -> Result<Option<WorkView>> {
    read(
        conn,
        "thread_id = ?1 AND state != 'replaced'",
        &[thread.as_str()],
    )?
    .into_iter()
    .next()
    .map(|work| view(conn, work))
    .transpose()
}

/// Whether the reply of this run ran out of its ten minutes and can go on as a task. One the owner
/// already tried again cannot: a retry has the source `<run>:<key>`.
pub(super) fn can_go_on_as_work(conn: &Connection, run: &RunId) -> Result<bool> {
    Ok(conn
        .prepare_cached(
            "SELECT EXISTS (SELECT 1 FROM runs r JOIN bot_chats c ON c.task_id = r.task_id
                 WHERE r.id = ?1 AND r.status = 'timed_out' AND r.time_limit_ms = ?2
                   AND r.purpose = ?3 AND r.origin_chat_generation = c.generation
                   AND c.archived_at IS NULL AND c.deleted_at IS NULL)
                 AND NOT EXISTS (SELECT 1 FROM handoffs WHERE id = ?1)
                 AND NOT EXISTS (SELECT 1 FROM wake_causes WHERE source_kind = 'retry'
                     AND source_id >= ?1 || ':' AND source_id < ?1 || ';'
                     AND state != 'cancelled')",
        )?
        .query_row(
            params![run.as_str(), TALK_LIMIT_MS, enum_str(&Purpose::Chat)],
            |row| row.get(0),
        )?)
}

/// Whether `name` is in `words` and not only a part of longer ones.
fn whole(words: &str, name: &str) -> bool {
    words.match_indices(name).any(|(at, _)| {
        let before = words[..at].chars().next_back();
        let after = words[at + name.len()..].chars().next();
        !before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric)
    })
}

fn plain_name(conn: &Connection, agent: &AgentId) -> Result<String> {
    Ok(super::teams::read_agent(conn, agent)?.name)
}

impl CompanyDb {
    /// A bot starts a thread from its main chat, with the task that is its work. The bot is waiting
    /// for the result until the owner brings it over or dismisses it.
    pub fn start_thread(&self, run: &RunId, work: &NewWork<'_>) -> Result<Within<StartedWork>> {
        self.chat_tx(|tx, now| {
            let from = asking(tx, run)?;
            if !from.chat.is_main {
                return Err(StoreError::Invalid(
                    "A thread cannot start threads. Use start_work for longer work here.".into(),
                ));
            }
            let words = checked(work, THREAD_TITLE_CHARS)?;
            check_more(tx, run, words.0, words.1, MAX_THREADS_PER_RUN, "threads")?;
            if let Err(held) = roots::bound_in(tx, &from.root)? {
                return Ok(Err(held));
            }
            let thread = bot_chats::make_thread_in(
                tx,
                &NewThread {
                    agent_id: &from.agent,
                    title: Some(words.0),
                    start: ThreadStart::Brief {
                        run,
                        brief: words.1,
                    },
                    key: None,
                },
                now,
            )?
            .task_id;
            let (id, task) = hand_off(tx, run, &from, work, words, Some(&thread), now)?;
            card(tx, &thread, (ONE, &id), Some(run), None, now)?;
            let main = &from.chat.task_id;
            card(tx, main, (OF_RUN, run.as_str()), Some(run), None, now)?;
            Ok(Ok(StartedWork {
                id,
                task,
                thread: Some(get_task(tx, &thread)?),
            }))
        })
    }

    /// A bot starts longer work in one of its threads. The result comes back there by itself.
    pub fn start_work(&self, run: &RunId, work: &NewWork<'_>) -> Result<Within<StartedWork>> {
        self.chat_tx(|tx, now| {
            let from = asking(tx, run)?;
            if from.chat.is_main {
                return Err(StoreError::Invalid(
                    "start_work is for threads. In your main chat use start_thread.".into(),
                ));
            }
            let words = checked(work, WORK_TITLE_CHARS)?;
            check_more(
                tx,
                run,
                words.0,
                words.1,
                MAX_WORK_PER_RUN,
                "pieces of work",
            )?;
            if let Err(held) = roots::bound_in(tx, &from.root)? {
                return Ok(Err(held));
            }
            let (id, task) = hand_off(tx, run, &from, work, words, None, now)?;
            let chat = &from.chat.task_id;
            card(tx, chat, (OF_RUN, run.as_str()), Some(run), None, now)?;
            Ok(Ok(StartedWork {
                id,
                task,
                thread: None,
            }))
        })
    }

    /// The main chat a run may look after threads from.
    pub fn threads_from(&self, run: &RunId) -> Result<TaskId> {
        let from = asking(&self.conn(), run)?;
        if !from.chat.is_main {
            return Err(StoreError::Invalid(
                "Threads are looked after from your main chat.".into(),
            ));
        }
        Ok(from.chat.task_id)
    }

    /// A bot does something with one of its threads, named by its number, from its main chat. Both
    /// conversations get a line. The caller cancels the runs that end with it.
    pub fn control_thread(
        &self,
        run: &RunId,
        number: i64,
        control: &ThreadControl<'_>,
    ) -> Result<Within<(Task, EndedWork)>> {
        self.chat_tx(|tx, now| {
            let from = asking(tx, run)?;
            if !from.chat.is_main {
                return Err(StoreError::Invalid(
                    "Threads are looked after from your main chat.".into(),
                ));
            }
            let main = &from.chat.task_id;
            let id: TaskId = tx
                .query_row(
                    "SELECT c.task_id FROM bot_chats c JOIN tasks t ON t.id = c.task_id
                     WHERE t.number = ?1 AND c.main_task_id = ?2 AND c.deleted_at IS NULL",
                    params![number, main.as_str()],
                    |row| get_id(row, "task_id"),
                )
                .optional()?
                .ok_or_else(|| StoreError::NotFound(format!("Thread {number} of yours")))?;
            let thread = chat_in(tx, &id)?;
            let archived = thread.archived_at.is_some();
            if archived != (*control == ThreadControl::Restore)
                && !matches!(control, ThreadControl::Rename(_))
            {
                return Err(StoreError::Conflict(if archived {
                    format!("Thread {number} is archived. Restore it first.")
                } else {
                    format!("Thread {number} is not archived.")
                }));
            }
            let actor = Actor::Agent(from.agent.clone());
            let name = plain_name(tx, &from.agent)?;
            let mut ended = EndedWork::default();
            let did = match control {
                ThreadControl::Send(text) => {
                    let text = text.trim();
                    if text.is_empty() || text.chars().count() > MAX_BRIEF_CHARS {
                        return Err(StoreError::Invalid(format!(
                            "A message to a thread has 1 to {MAX_BRIEF_CHARS} characters."
                        )));
                    }
                    if let Err(held) = roots::bound_in(tx, &from.root)? {
                        return Ok(Err(held));
                    }
                    let seq = append_in(
                        tx,
                        &id,
                        &NewEntry {
                            text: Some(text),
                            source_chat: Some(main),
                            run_id: Some(run),
                            low_trust: low_trust(tx, &from.agent)?,
                            ..NewEntry::of(BotEntryKind::Message)
                        },
                        now,
                    )?;
                    tx.execute(
                        "UPDATE tasks SET last_message_at = ?2, updated_at = ?2 WHERE id = ?1",
                        params![id.as_str(), now],
                    )?;
                    wake(tx, &from.agent, &id, seq, Start::Run(run), now)?;
                    changed(tx, &id)?;
                    note(
                        tx,
                        main,
                        &format!("{name} wrote to this thread."),
                        Some(&id),
                        None,
                        now,
                    )?;
                    return Ok(Ok((get_task(tx, &id)?, ended)));
                }
                ThreadControl::Stop => {
                    ended = bot_chats::stop_in(tx, &id, false, now)?;
                    "stopped"
                }
                ThreadControl::Archive => {
                    if super::bot_views::open_in(tx, &id)?.asks > 0 {
                        return Err(StoreError::Conflict(format!(
                            "Thread {number} waits for the owner's answer. Only the owner can \
                             archive it now."
                        )));
                    }
                    ended = bot_chats::archive_in(tx, &id, &actor, false, now)?.1;
                    "archived"
                }
                ThreadControl::Restore => {
                    set_thread_status(tx, &id, TaskStatus::InProgress, &actor, now)?;
                    "restored"
                }
                ThreadControl::Rename(title) => {
                    bot_chats::rename_in(tx, &id, title, TitleSource::Bot, now)?;
                    "renamed"
                }
            };
            let line = format!("{name} {did} this thread.");
            note(tx, main, &line, Some(&id), None, now)?;
            note(tx, &id, &line, Some(main), None, now)?;
            Ok(Ok((get_task(tx, &id)?, ended)))
        })
    }

    /// The conversation a piece of work belongs to, and its task.
    pub fn work_place(&self, work: &str) -> Result<(TaskId, TaskId)> {
        let work = Handoff::named(&self.conn(), work)?;
        Ok((work.home().clone(), work.task))
    }

    /// The owner stops one piece of work and everything it started. Its conversation goes on. The
    /// caller cancels the runs. Work that is over already changes nothing.
    pub fn stop_work(&self, work: &str) -> Result<EndedWork> {
        self.chat_tx(|tx, now| {
            let mut work = Handoff::own(tx, work)?;
            if work.state != State::Open {
                return Ok(EndedWork::default());
            }
            let below = asks::end_below(tx, &work.task, bot_chats::BELOW, now)?;
            let mut ended = end_task_in(tx, &work.task, "This work was stopped.", now)?;
            ended.keep_tasks(below);
            work.end(tx, WorkEnd::Stopped, None, now)?;
            // The bot of a thread still waits for an answer of that thread, and gets none.
            work.swap(tx, State::Open, State::Dismissed)?;
            ended.keep_tasks(cancel(tx, &work.task, now)?);
            give_back(tx, &work.asking_run, now)?;
            Ok(ended)
        })
    }

    /// The owner tries failed or stopped work once more. It is his press, so it has a start of its
    /// own, and its result comes back once more. `false`: this press was there already.
    pub fn retry_work(&self, work: &str, key: &str) -> Result<bool> {
        self.chat_tx(|tx, now| {
            let mut work = Handoff::own(tx, work)?;
            let payload = digest(&["retry_work", &work.name()]);
            if sent_before(tx, &work.agent, key, &payload)?.is_some() {
                return Ok(false);
            }
            let before = work.state;
            if !can_retry(tx, &work)? || !work.swap(tx, before, State::Replaced)? {
                return Err(StoreError::Conflict(
                    "This work cannot be tried again now. Look at it again.".into(),
                ));
            }
            super::get_working_agent_in(tx, &work.agent)?;
            let last = last_run(tx, &work.task, None)?;
            let task = set_thread_status(tx, &work.task, TaskStatus::Todo, &Actor::User, now)?;
            let marker = format!("{}:{key}", work.name());
            let (start, kind) = match &last {
                // The messages of the run that failed are the messages of this one.
                Some((run, _)) => (Start::Again(run, key), "retry"),
                None => (Start::Instruction, "request"),
            };
            super::tasks::insert_wakeup(
                tx,
                &work.agent,
                Some(&task.id),
                WakeReason::Manual,
                now,
                Input::new(start, kind, &marker),
            )?;
            let root: String = tx
                .query_row(
                    "SELECT root_id FROM wake_causes WHERE source_kind = ?1 AND source_id = ?2
                         AND state = 'pending'",
                    params![kind, marker],
                    |row| row.get(0),
                )
                .optional()?
                .ok_or_else(|| {
                    StoreError::Conflict("This bot cannot be woken for it now.".into())
                })?;
            if roots::bound_in(tx, &root)?.is_err() {
                return Err(StoreError::Conflict("This work has no runs left.".into()));
            }
            // What the task starts from now on belongs to this press.
            tx.execute(
                "UPDATE task_causes SET root_id = ?2, revision = revision + 1 WHERE task_id = ?1",
                params![task.id.as_str(), root],
            )?;
            work.again(tx, &root, now)?;
            remember_send(tx, &work.agent, key, &payload, (work.home(), 0), now)?;
            Ok(true)
        })
    }

    /// The owner does not want this result in the main chat. The bot stops waiting for it, and
    /// nothing runs. Doing it again changes nothing.
    pub fn dismiss_result(&self, result: &str) -> Result<()> {
        self.chat_tx(|tx, _| {
            let mut work = Handoff::own(tx, result)?;
            if work.state != State::Dismissed && !work.swap(tx, State::Held, State::Dismissed)? {
                return Err(StoreError::Conflict(
                    "This result is not waiting any more. Look at it again.".into(),
                ));
            }
            Ok(())
        })
    }

    /// Whether the reply at this place can go on as a task, and its run.
    pub fn reply_out_of_time(&self, chat: &TaskId, seq: i64) -> Result<Option<RunId>> {
        let conn = self.conn();
        chat_in(&conn, chat)?;
        let run: Option<RunId> = conn
            .query_row(
                "SELECT ref_id FROM bot_chat_entries WHERE chat_task_id = ?1 AND seq = ?2
                     AND kind = 'failure' AND ref_type = 'run'",
                params![chat.as_str(), seq],
                |row| get_id(row, "ref_id"),
            )
            .optional()?;
        Ok(match run {
            Some(run) if can_go_on_as_work(&conn, &run)? => Some(run),
            _ => None,
        })
    }

    /// The owner lets a reply that reached its ten minutes go on as a task, once. It is his press,
    /// so it has a start of its own. `brief` holds the messages and what was written so far.
    /// `None`: it was done before.
    pub fn continue_as_work(
        &self,
        run: &RunId,
        title: &str,
        brief: &str,
    ) -> Result<Option<StartedWork>> {
        self.chat_tx(|tx, now| {
            let id = run.as_str();
            let there: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM handoffs WHERE id = ?1)",
                [id],
                |row| row.get(0),
            )?;
            if there {
                return Ok(None);
            }
            if !can_go_on_as_work(tx, run)? {
                return Err(StoreError::Conflict(
                    "This reply cannot go on as a task now. Look at the chat again.".into(),
                ));
            }
            let chat: TaskId =
                tx.query_row("SELECT task_id FROM runs WHERE id = ?1", [id], |row| {
                    get_id(row, "task_id")
                })?;
            let chat = chat_in(tx, &chat)?;
            super::assistants::ensure_can_chat(tx, &chat.agent_id)?;
            let (task, _) = super::tasks::insert_task_bundle_with_uploads(
                tx,
                &NewTask {
                    title: title.to_owned(),
                    description: brief.to_owned(),
                    status: TaskStatus::Todo,
                    kind: TaskKind::Work,
                    priority: TaskPriority::Medium,
                    project_id: None,
                    inherit_default_project: false,
                    assignee_agent_id: Some(chat.agent_id.clone()),
                    assignee_team_id: None,
                    parent_task_id: None,
                    created_by: Actor::User,
                    blocked_by: Vec::new(),
                    workspace_mode: None,
                    model_override: None,
                    effort_override: None,
                    model_override_set_by: None,
                    invoked_skill_path: None,
                    invocation: None,
                },
                None,
                Start::GoOn(run),
                now,
                &[],
            )?;
            bot_chats::adopt_task(tx, &chat.task_id, &task.id)?;
            let root = roots::root_of(tx, Start::TaskEdge(&task.id))?
                .ok_or_else(|| StoreError::Conflict("This work has no start.".into()))?;
            if roots::bound_in(tx, &root)?.is_err() {
                return Err(StoreError::Conflict("This work has no runs left.".into()));
            }
            insert_row(tx, id, run, &chat, None, &task.id, &root, now)?;
            card(tx, &chat.task_id, (ONE, id), None, None, now)?;
            Ok(Some(StartedWork {
                id: id.to_owned(),
                task: get_task(tx, &task.id)?,
                thread: None,
            }))
        })
    }

    /// Settles what ended without being noticed, and tells the owner once about work that has not
    /// ended after a day. It starts no run by itself. What it cannot settle is an error after
    /// everything else is stored.
    pub fn sweep_work(&self, now: i64) -> Result<()> {
        // Every pass asks this, so nothing is locked for writing while there is nothing to do.
        {
            let conn = self.conn();
            let (tasks, groups) = due(&conn, 1)?;
            let asked = asks::due_runs(&conn, 1)?;
            let late = conn
                .prepare_cached(
                    "SELECT 1 FROM handoffs WHERE state = 'open' AND stalled_at IS NULL
                         AND created_at <= ?1 LIMIT 1",
                )?
                .exists([now - STALL_MS])?;
            if tasks.is_empty() && groups.is_empty() && asked.is_empty() && !late {
                return Ok(());
            }
        }
        let wrong = self.chat_tx(|tx, _| {
            let wrong = settle_due(tx, SETTLED_AT_ONCE, now)?;
            let late: Vec<Handoff> = {
                let mut statement = tx.prepare(
                    "UPDATE handoffs SET stalled_at = ?1 WHERE (id, generation) IN
                         (SELECT id, generation FROM handoffs WHERE state = 'open'
                              AND stalled_at IS NULL AND created_at <= ?2
                              ORDER BY created_at LIMIT ?3) RETURNING *",
                )?;
                let limits = params![now, now - STALL_MS, SETTLED_AT_ONCE];
                let rows = statement.query_map(limits, from_row)?;
                rows.collect::<rusqlite::Result<_>>()?
            };
            for work in late {
                let number = get_task(tx, &work.task)?.number;
                if work.ask && chat_opt(tx, &work.source)?.is_none() {
                    // Asked from a task, so there is no chat to say it in.
                    let name = plain_name(tx, &work.agent)?;
                    super::inbox::note_late_work(tx, &work.name(), &name, &work.task, now)?;
                    continue;
                }
                note(
                    tx,
                    &work.source,
                    &format!("Task #{number} has not ended after a day."),
                    work.thread.as_ref(),
                    work.thread.is_none().then_some(&work.task),
                    now,
                )?;
            }
            Ok(wrong)
        })?;
        wrong.map_or(Ok(()), Err)
    }

    /// The conversations that changed with something else, each once.
    pub fn take_changed_chats(&self) -> Result<Vec<BotChat>> {
        {
            let conn = self.conn();
            if !conn
                .prepare_cached("SELECT 1 FROM changed_chats LIMIT 1")?
                .exists([])?
            {
                return Ok(Vec::new());
            }
        }
        self.chat_tx(|tx, _| {
            let mut statement = tx.prepare("DELETE FROM changed_chats RETURNING id")?;
            let ids = statement
                .query_map([], |row| get_id(row, "id"))?
                .collect::<rusqlite::Result<Vec<TaskId>>>()?;
            let mut chats = Vec::new();
            for id in ids {
                chats.extend(chat_opt(tx, &id)?.filter(|chat| chat.deleted_at.is_none()));
            }
            Ok(chats)
        })
    }

    /// Work whose end or whose first day without one is news now. What the owner stopped himself
    /// is not among them.
    pub fn work_alerts(&self, now: i64) -> Result<Vec<WorkAlert>> {
        let conn = self.conn();
        let mut statement = conn.prepare_cached(
            "SELECT h.*, coalesce(b.muted, 0) AS muted, h.ended_at IS NULL AS stalled
             FROM handoffs h LEFT JOIN bots b ON b.agent_id = h.asking_agent_id
             WHERE (h.id, h.generation) IN (
                 SELECT id, generation FROM handoffs
                     WHERE ended_at > ?1 AND ended IN ('done', 'failed')
                 UNION ALL SELECT id, generation FROM handoffs
                     WHERE state = 'open' AND stalled_at > ?1)
               -- What a task asked for is told by that task, and an answer by the reply it makes.
               AND NOT EXISTS (SELECT 1 FROM handoff_asks a WHERE a.id = h.id
                   AND (a.in_chat = 0 OR h.ended = 'done'))
             ORDER BY h.created_at, h.id",
        )?;
        let alerts = statement.query_map([now - NEWS_MS], |row| {
            let muted: bool = row.get("muted")?;
            let stalled: bool = row.get("stalled")?;
            let asker = get_id(row, "asking_agent_id")?;
            let work = from_row(row)?;
            Ok(WorkAlert {
                id: format!("{}:{}", work.name(), if stalled { "late" } else { "end" }),
                ended: work.ended.filter(|_| !stalled),
                open: work.home().clone(),
                thread: work.thread.is_some(),
                agent_id: asker,
                chat: work.source,
                muted,
                asked: work.ask,
            })
        })?;
        Ok(alerts.collect::<rusqlite::Result<_>>()?)
    }

    /// Whether a run started something that goes on without it, so it is not run once more by
    /// itself.
    pub fn has_handed_off(&self, run: &RunId) -> Result<bool> {
        has_handed_off(&self.conn(), run)
    }

    /// Whether a run belongs to work a bot handed off, whose end is told as that.
    pub fn is_handed_off(&self, task: &TaskId) -> Result<bool> {
        Ok(of_task(&self.conn(), task)?.is_some())
    }

    /// The conversations that show this work: the one that asked, and its thread. None for a task
    /// nobody handed off.
    pub fn chats_of_work(&self, task: &TaskId) -> Result<Vec<TaskId>> {
        let conn = self.conn();
        let Some(work) = of_task(&conn, task)? else {
            return Ok(Vec::new());
        };
        // Another bot can have asked for it from a task.
        let source = chat_opt(&conn, &work.source)?.map(|chat| chat.task_id);
        Ok(source.into_iter().chain(work.thread).collect())
    }

    /// The reply that goes on as this task because its time ran out.
    pub fn continued_reply(&self, task: &TaskId) -> Result<Option<RunId>> {
        let work = of_task(&self.conn(), task)?;
        Ok(work
            .filter(|work| work.id == work.asking_run.as_str())
            .map(|work| work.asking_run))
    }

    /// The numbers of the threads of a main chat whose names are in these words. The bot knows only
    /// the names it gave itself.
    pub fn threads_named_in(&self, main: &TaskId, words: &str) -> Result<Vec<i64>> {
        let words = words.to_lowercase();
        let conn = self.conn();
        let mut statement = conn.prepare_cached(
            "SELECT t.number, t.title FROM bot_chats c JOIN tasks t ON t.id = c.task_id
             WHERE c.main_task_id = ?1 AND c.deleted_at IS NULL AND c.title_source != 'bot'
             ORDER BY t.number",
        )?;
        let threads = statement.query_map([main.as_str()], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })?;
        let mut named = Vec::new();
        for thread in threads {
            let (number, title) = thread?;
            // A name made from a long first message is cut, and he writes it without the dots.
            let title = title.trim_end_matches('…').trim().to_lowercase();
            if title.chars().count() >= 3
                && title != super::assistants::NEW_THREAD.to_lowercase()
                && whole(&words, &title)
            {
                named.push(number);
            }
        }
        Ok(named)
    }

    /// The work a thread was started for.
    pub fn work_of_thread(&self, thread: &TaskId) -> Result<Option<WorkView>> {
        of_thread(&self.conn(), thread)
    }
}

#[cfg(test)]
mod tests;
