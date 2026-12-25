//! Bots that ask each other for work (`plan/51` §5 and appendix D, company migration `0053`).
//!
//! What was asked is a row here. Once it is sent it is also a row of `handoffs` of kind `ask` with a
//! normal task, and `handoffs.rs` settles that one as it settles a bot's own work. This decides who
//! may ask whom, asks the owner, sends, and gives results back: into the chat that asked as an
//! entry, or to the task that asked by waking its agent once all parts are over. Never both.
//!
//! Nothing here can go round in a circle. A bot that is in the chain already is never asked again,
//! the chain has three bots at most, and every run belongs to the start of the first request, which
//! has twelve.

use std::collections::{HashMap, HashSet};

use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};
use serde_json::json;
use zerohead_core::{
    ASK_BOT_KIND, Actor, Agent, AgentId, AgentTrust, Approval, ApprovalId, ApprovalStatus,
    AskBecause, AskDecision, AskFile, AskRequest, AttachmentId, BotAsk, BotRun, BotTask,
    HandoffAbove, HandoffFrom, HandoffMode, HandoffNeed, HandoffPair, HandoffReply,
    HandoffSettings, HandoffState, MAX_ASKS_PER_RUN, MAX_BOTS_DEEP, RunId, RunStatus, Task,
    TaskComment, TaskId, TaskKind, TaskPriority, TaskStatus, WakeReason, enum_str,
    first_hidden_char,
};

use super::approvals::{ApprovalRequest, approval_from_row, retire_in};
use super::attachments::{StoredAttachment, read_stored_attachment};
use super::bot_chats::{
    self, BotEntryKind, BotEntryRef, EndedWork, NewEntry, append_in, chat_opt, end_task_in,
};
use super::guard;
use super::handoffs::{self, MAX_BRIEF_CHARS, State, Within, WorkEnd};
use super::roots::{self, Start};
use super::tasks::{NewTask, get_task, insert_activity};
use super::wakeups::Input;
use super::{CompanyDb, teams};
use crate::db::{bad_value, get_enum, get_id, get_opt_id};
use crate::{Result, StoreError};

const WHAT_CHARS: usize = 80;
const DONE_WHEN_CHARS: usize = 1_000;
const MAX_FILES: usize = 10;
/// How many results a prompt or a screen shows at most.
const SHOWN: i64 = 20;

/// The row of `handoff_asks` a hand-off belongs to, as the condition that it still holds up what
/// waits for it. One that wants no answer holds up nothing.
const BLOCKS: &str = "a.reply != 'none' AND (a.state = 'waiting' OR (a.state = 'sent'
    AND EXISTS (SELECT 1 FROM handoffs o WHERE o.id = a.id AND o.state = 'open')))";

/// The approval as it is now, the task that was made, and the task that asked when it is done now.
pub type DecidedAsk = (Approval, Option<Task>, Option<(Task, TaskComment)>);

/// What a bot asks another one for.
#[derive(Debug, Clone)]
pub struct NewAsk<'a> {
    pub bot: &'a AgentId,
    pub brief: &'a str,
    pub done_when: Option<&'a str>,
    pub reply: HandoffReply,
    pub files: &'a [AttachmentId],
}

/// What became of a request.
#[derive(Debug, Clone)]
pub enum AskOutcome {
    /// The other bot has it.
    Sent(Box<Task>),
    /// The owner is asked first.
    Asked(Box<Approval>),
}

#[derive(Debug, Clone)]
pub struct AskedBot {
    pub id: String,
    pub outcome: AskOutcome,
}

/// A line about a request, and what only the engine can add to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AskView {
    pub ask: BotAsk,
    /// An input of it waits to run, so the engine can say why.
    pub waits: bool,
}

/// Everything about one request.
#[derive(Debug, Clone, PartialEq)]
pub struct HandoffDetail {
    pub view: AskView,
    pub brief: String,
    pub done_when: Option<String>,
    pub files: Vec<StoredAttachment>,
    pub above: Vec<HandoffAbove>,
    pub runs: Vec<BotRun>,
    pub asked: Vec<AskView>,
    pub result: Option<String>,
}

/// What a bot may be told of work whose words are kept from it: the request as it was sent.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KeptWork {
    pub title: Option<String>,
    pub brief: Option<String>,
}

/// What the bot that was asked is told besides the brief.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AskedFor {
    /// The bot that asked, then the one that asked that one.
    pub by: Vec<String>,
    pub done_when: Option<String>,
    pub reply: HandoffReply,
}

/// What a bot asked for, as it is told itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AskLine {
    pub bot: String,
    pub what: String,
    pub number: Option<i64>,
    pub state: HandoffState,
    pub reply: HandoffReply,
    /// The words that came back. Never those of a bot with low trust.
    pub result: Option<String>,
    /// There are words, and they are kept back because that bot has low trust.
    pub kept_back: bool,
    /// It is over, and what came of it was not given back yet.
    pub pending: bool,
    /// It was not begun, because that bot runs the owner's script or web service now.
    pub program: bool,
    /// Files the other bot made for it: their IDs and names.
    pub files: Vec<(AttachmentId, String)>,
}

/// A request as it is stored.
#[derive(Debug, Clone)]
pub(super) struct Ask {
    pub id: String,
    asking_run: RunId,
    pub from: AgentId,
    pub to: AgentId,
    /// The chat or the task it was asked in.
    pub source: TaskId,
    source_generation: i64,
    pub in_chat: bool,
    root: String,
    pub what: String,
    brief: String,
    done_when: Option<String>,
    pub reply: HandoffReply,
    files: Vec<AttachmentId>,
    approval: Option<ApprovalId>,
    /// The owner was asked about a script or a web service.
    to_program: bool,
    state: AskState,
    why: Option<Why>,
    created_at: i64,
    answered_at: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
enum AskState {
    Waiting,
    Sent,
    Refused,
    Told,
}

/// Why something was never sent, or ended before its time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Why {
    Owner,
    Stopped,
    Archived,
    /// The bot runs the owner's script or web service since then, and he did not agree to that.
    Program,
}

impl Ask {
    pub(super) fn archived(&self) -> bool {
        self.why == Some(Why::Archived)
    }

    pub(super) fn was_stopped(&self) -> bool {
        !matches!(self.why, Some(Why::Owner | Why::Archived))
    }

    /// It was sent and then not started, because the bot runs a script or a web service now.
    pub(super) fn is_program(&self) -> bool {
        self.why == Some(Why::Program)
    }

    pub(super) fn source_generation(&self) -> i64 {
        self.source_generation
    }

    pub(super) fn root(&self) -> &str {
        &self.root
    }

    /// The chat was told to forget it, so nobody is told.
    pub(super) fn forget(&mut self, tx: &Transaction<'_>, now: i64) -> Result<()> {
        let why = self.why.unwrap_or(Why::Stopped);
        close(tx, self, AskState::Told, why, now).map(|_| ())
    }
}

fn from_row(row: &Row<'_>) -> rusqlite::Result<Ask> {
    let files: String = row.get("files")?;
    let why: Option<String> = row.get("why")?;
    Ok(Ask {
        id: row.get("id")?,
        asking_run: get_id(row, "asking_run_id")?,
        from: get_id(row, "asking_agent_id")?,
        to: get_id(row, "target_agent_id")?,
        source: get_id(row, "source_id")?,
        source_generation: row.get("source_generation")?,
        in_chat: row.get("in_chat")?,
        root: row.get("root_id")?,
        what: row.get("what")?,
        brief: row.get("brief")?,
        done_when: row.get("done_when")?,
        reply: get_enum(row, "reply")?,
        files: serde_json::from_str(&files).map_err(|_| bad_value("files", "not JSON"))?,
        approval: get_opt_id(row, "approval_id")?,
        to_program: row.get("to_program")?,
        state: get_enum(row, "state")?,
        why: why.as_deref().and_then(zerohead_core::parse_enum),
        created_at: row.get("created_at")?,
        answered_at: row.get("answered_at")?,
    })
}

fn read(conn: &Connection, filter: &str, values: &[&str]) -> Result<Vec<Ask>> {
    let mut statement = conn.prepare_cached(&format!(
        "SELECT * FROM handoff_asks a WHERE {filter} ORDER BY created_at, id"
    ))?;
    let rows = statement.query_map(rusqlite::params_from_iter(values), from_row)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// What a hand-off was asked with. `None` for a bot's own work.
pub(super) fn of_handoff(conn: &Connection, id: &str) -> Result<Option<Ask>> {
    Ok(read(conn, "id = ?1", &[id])?.pop())
}

pub(super) fn settings_in(conn: &Connection) -> Result<HandoffSettings> {
    let (mode, paused, revision) = conn.query_row(
        "SELECT mode, paused, revision FROM handoff_settings WHERE id = 1",
        [],
        |row| {
            Ok((
                get_enum(row, "mode")?,
                row.get("paused")?,
                row.get("revision")?,
            ))
        },
    )?;
    let pairs = conn
        .prepare_cached(
            "SELECT from_agent_id, to_agent_id FROM handoff_pairs
             ORDER BY created_at, from_agent_id, to_agent_id",
        )?
        .query_map([], |row| {
            Ok(HandoffPair {
                from_id: get_id(row, "from_agent_id")?,
                to_id: get_id(row, "to_agent_id")?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    let held = conn.query_row(
        "SELECT (SELECT count(*) FROM handoffs h JOIN handoff_asks a ON a.id = h.id
                 WHERE h.state = 'ended')
             + (SELECT count(*) FROM handoff_asks WHERE state = 'refused')",
        [],
        |row| row.get(0),
    )?;
    Ok(HandoffSettings {
        mode,
        paused,
        pairs,
        revision,
        held: if paused { held } else { 0 },
    })
}

pub(super) fn paused(conn: &Connection) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT paused FROM handoff_settings WHERE id = 1",
        [],
        |row| row.get(0),
    )?)
}

fn check_revision(conn: &Connection, expected: i64) -> Result<HandoffSettings> {
    let now = settings_in(conn)?;
    if now.revision != expected {
        return Err(StoreError::Conflict(
            "This setting changed on another device. Look at it again.".into(),
        ));
    }
    Ok(now)
}

fn settings_changed(tx: &Transaction<'_>, details: serde_json::Value, now: i64) -> Result<()> {
    tx.execute(
        "UPDATE handoff_settings SET revision = revision + 1 WHERE id = 1",
        [],
    )?;
    insert_activity(
        tx,
        &Actor::User,
        "handoffs.settings",
        "company",
        "handoffs",
        details,
        now,
    )?;
    Ok(())
}

/// The run that asks, and where the answer goes.
struct Asker {
    agent: AgentId,
    source: TaskId,
    source_generation: i64,
    in_chat: bool,
    root: String,
}

/// A run asks from the chat it talks in, or from its task. One that has neither has nowhere to get
/// an answer.
fn asker(conn: &Connection, run: &RunId) -> Result<Asker> {
    let (talks, task): (bool, Option<TaskId>) = conn
        .query_row(
            "SELECT purpose IS 'chat' AS talks, task_id FROM runs WHERE id = ?1",
            [run.as_str()],
            |row| Ok((row.get("talks")?, get_opt_id(row, "task_id")?)),
        )
        .optional()?
        .ok_or_else(|| StoreError::NotFound(format!("run {run}")))?;
    if talks {
        let from = handoffs::asking(conn, run)?;
        return Ok(Asker {
            agent: from.agent,
            source: from.chat.task_id,
            source_generation: from.chat.generation,
            in_chat: true,
            root: from.root,
        });
    }
    let Some(task) = task else {
        return Err(StoreError::Invalid(
            "A check-in has no place for an answer. Make a task for yourself first, and ask from \
             there."
                .into(),
        ));
    };
    let (agent, root, last, going): (AgentId, Option<String>, bool, bool) = conn.query_row(
        "SELECT agent_id, root_id, final_answer, status IN ('queued', 'running')
         FROM runs WHERE id = ?1",
        [run.as_str()],
        |row| {
            Ok((
                get_id(row, "agent_id")?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
            ))
        },
    )?;
    if last {
        return Err(StoreError::Conflict(
            "A final answer cannot start work.".into(),
        ));
    }
    let root = root.ok_or_else(|| {
        StoreError::Conflict("What started this run is unknown, so it starts nothing.".into())
    })?;
    bot_chats::refuse_ended(conn, run)?;
    let asking = get_task(conn, &task)?;
    if !super::run_lanes::chats_on(conn)?
        || !going
        || asking.status.is_closed()
        || matches!(asking.kind, TaskKind::Chat | TaskKind::Personal)
        || asking.assignee_agent_id.as_ref() != Some(&agent)
    {
        return Err(StoreError::Conflict(
            "Your task ended or belongs to somebody else now, so nothing new starts from it."
                .into(),
        ));
    }
    Ok(Asker {
        agent,
        source: task,
        source_generation: 0,
        in_chat: false,
        root,
    })
}

/// Whether "Always allow" can answer it.
fn can_always(because: AskBecause) -> bool {
    !matches!(because, AskBecause::Program | AskBecause::LowTrust)
}

/// Whether one bot may ask another one now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum May {
    Yes,
    /// Only with the owner's yes.
    Ask(AskBecause),
}

fn may_ask(conn: &Connection, from: &Agent, to: &Agent) -> Result<May> {
    let settings = settings_in(conn)?;
    if settings.paused {
        return Err(StoreError::Conflict(
            "The owner paused bots that ask each other, so nothing was sent. Do it yourself or \
             tell the owner."
                .into(),
        ));
    }
    if settings.mode == HandoffMode::Off {
        return Err(StoreError::Conflict(
            "The owner does not let bots ask each other, so nothing was sent. Do it yourself or \
             tell the owner."
                .into(),
        ));
    }
    // Both come before the pairs, so no "Always allow" from before counts for them.
    if from.trust == AgentTrust::Low {
        return Ok(May::Ask(AskBecause::LowTrust));
    }
    if guard::always_asks(to) {
        return Ok(May::Ask(AskBecause::Program));
    }
    let pair = settings
        .pairs
        .iter()
        .any(|pair| pair.from_id == from.id && pair.to_id == to.id);
    if pair {
        return Ok(May::Yes);
    }
    if from.independent || to.independent {
        return Ok(May::Ask(AskBecause::OnItsOwn));
    }
    let near = settings.mode == HandoffMode::Company
        || (from.team_id.is_some() && from.team_id == to.team_id)
        || teams::reach(conn, &from.id)?.has_agent(&to.id);
    Ok(if near {
        May::Yes
    } else {
        May::Ask(AskBecause::OtherTeam)
    })
}

/// Refuses a circle, and a chain that is too long. `run` is the one that asks.
fn check_chain(conn: &Connection, run: &RunId, from: &AgentId, to: &AgentId) -> Result<()> {
    let mut bots = HashSet::from([from.clone()]);
    if let Some(chain) = guard::chain_of_run(conn, run)? {
        let links = guard::links(conn, &chain)?;
        if let Some(over) = guard::over(&links, guard::run_born(conn, run)?) {
            return Err(StoreError::Conflict(over.into()));
        }
        for link in links {
            bots.extend([link.asker, link.asked]);
        }
    }
    if from == to {
        return Err(StoreError::Invalid(
            "You cannot ask yourself. For longer work of your own use start_work or start_thread \
             in a chat."
                .into(),
        ));
    }
    if bots.contains(to) {
        return Err(StoreError::Conflict(
            "That bot is waiting for this work already. Finish it, and your answer goes back."
                .into(),
        ));
    }
    if bots.len() >= MAX_BOTS_DEEP {
        return Err(StoreError::Conflict(format!(
            "At most {MAX_BOTS_DEEP} bots work on one request, one after the other. Do it \
             yourself, or say in your answer what is missing."
        )));
    }
    Ok(())
}

/// Refuses more than one run may ask for, and what is open already in the same place. The answer
/// goes only there, so another conversation asks for itself.
fn check_more(conn: &Connection, run: &RunId, from: &Asker, new: &NewAsk<'_>) -> Result<()> {
    let open: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM handoff_asks a WHERE a.asking_agent_id = ?1
             AND a.target_agent_id = ?2 AND a.brief = ?3 AND a.done_when IS ?4
             AND a.source_id = ?5 AND a.source_generation = ?6
             AND (a.state = 'waiting' OR EXISTS (SELECT 1 FROM handoffs h WHERE h.id = a.id
                 AND h.state IN ('open', 'ended'))))",
        params![
            from.agent.as_str(),
            new.bot.as_str(),
            new.brief,
            new.done_when,
            from.source.as_str(),
            from.source_generation
        ],
        |row| row.get(0),
    )?;
    if open {
        return Err(StoreError::Conflict(
            "You asked exactly this already, and it is not over. Its answer comes by itself."
                .into(),
        ));
    }
    let asked: i64 = conn.query_row(
        "SELECT count(*) FROM handoff_asks WHERE asking_run_id = ?1",
        [run.as_str()],
        |row| row.get(0),
    )?;
    if usize::try_from(asked).unwrap_or(MAX_ASKS_PER_RUN) >= MAX_ASKS_PER_RUN {
        return Err(StoreError::Conflict(format!(
            "One run asks at most {MAX_ASKS_PER_RUN} times. End your run. The answers come by \
             themselves."
        )));
    }
    Ok(())
}

/// The files a run may pass on: those of the conversation or the task it is in, what it attached
/// itself, and what came back from bots it asked there.
fn files_in(
    conn: &Connection,
    run: &RunId,
    source: &TaskId,
    in_chat: bool,
) -> Result<Vec<StoredAttachment>> {
    let mut statement = conn.prepare(
        "SELECT f.* FROM attachments f
         LEFT JOIN bot_chat_entries e ON e.chat_task_id = ?2 AND e.ref_type = 'comment'
             AND e.ref_id = f.comment_id
         LEFT JOIN runs r ON r.id = f.run_id
         LEFT JOIN runs own ON own.id = ?1
         LEFT JOIN bot_chats c ON c.task_id = ?2
         WHERE f.run_id = ?1
            OR (f.task_id = ?2 AND (?3 = 0 OR CASE
                WHEN f.comment_id IS NOT NULL THEN e.generation = c.generation
                    AND e.seq <= coalesce(own.chat_through_seq, c.last_seq)
                WHEN f.run_id IS NOT NULL THEN r.origin_chat_generation = c.generation
                ELSE 0 END))
            OR (f.run_id IS NOT NULL AND f.task_id IN (SELECT h.task_id FROM handoffs h JOIN handoff_asks a ON a.id = h.id
                JOIN agents other ON other.id = a.target_agent_id
                WHERE a.source_id = ?2 AND h.state = 'released' AND other.trust != 'low'
                  AND (?3 = 0 OR a.source_generation = c.generation)))
         ORDER BY f.created_at, f.id",
    )?;
    let rows = statement.query_map(
        params![run.as_str(), source.as_str(), in_chat],
        read_stored_attachment,
    )?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn chosen(
    conn: &Connection,
    run: &RunId,
    from: &Asker,
    files: &[AttachmentId],
) -> Result<Vec<StoredAttachment>> {
    if files.is_empty() {
        return Ok(Vec::new());
    }
    if files.len() > MAX_FILES {
        return Err(StoreError::Invalid(format!(
            "At most {MAX_FILES} files go with one request."
        )));
    }
    let known = files_in(conn, run, &from.source, from.in_chat)?;
    let mut seen = HashSet::new();
    files
        .iter()
        .filter(|id| seen.insert(*id))
        .map(|id| {
            known
                .iter()
                .find(|file| &file.attachment.id == id)
                .cloned()
                .ok_or_else(|| {
                    StoreError::Invalid(format!(
                        "File {id} is not one of this conversation or task. Name files by the IDs \
                         you were given."
                    ))
                })
        })
        .collect()
}

/// Gives the files to the new task. Only the rows are new: a file on disk stays as long as a row
/// names it.
fn copy_files(
    tx: &Transaction<'_>,
    files: &[AttachmentId],
    task: &TaskId,
    now: i64,
) -> Result<Vec<AttachmentId>> {
    let mut copies = Vec::new();
    for file in files {
        let copy = AttachmentId::new();
        let added = tx.execute(
            "INSERT INTO attachments (id, task_id, run_id, comment_id, agent_id, kind, title,
                 caption, mime_type, file_name, bytes, sha256, url, created_at)
             SELECT ?1, ?2, NULL, NULL, agent_id, kind, title, caption, mime_type, file_name, bytes,
                 sha256, url, ?4 FROM attachments WHERE id = ?3",
            params![copy.as_str(), task.as_str(), file.as_str(), now],
        )?;
        // One the owner deleted since then does not go along.
        if added == 1 {
            copies.push(copy);
        }
    }
    Ok(copies)
}

/// Makes the task of a request and wakes its bot once. The row of `handoffs` puts both under the
/// guard, so nothing the bot does outside goes without the owner.
fn send(tx: &Transaction<'_>, ask: &Ask, now: i64) -> Result<Task> {
    let mut description = ask.brief.clone();
    if let Some(done_when) = &ask.done_when {
        description.push_str(&format!("\n\nDone when: {done_when}"));
    }
    let (task, _) = super::tasks::insert_task_bundle_with_uploads(
        tx,
        &NewTask {
            title: ask.what.clone(),
            description,
            status: TaskStatus::Todo,
            kind: TaskKind::Work,
            priority: TaskPriority::Medium,
            project_id: None,
            // The other bot works where it always works.
            inherit_default_project: true,
            assignee_agent_id: Some(ask.to.clone()),
            assignee_team_id: None,
            // A part of the task that asked, which waits for it. In a chat the result comes back as
            // an entry, and a parent would wake the bot a second time.
            parent_task_id: (!ask.in_chat && ask.reply != HandoffReply::None)
                .then(|| ask.source.clone()),
            created_by: Actor::Agent(ask.from.clone()),
            blocked_by: Vec::new(),
            workspace_mode: None,
            model_override: None,
            effort_override: None,
            model_override_set_by: None,
            invoked_skill_path: None,
            invocation: None,
        },
        None,
        Start::Run(&ask.asking_run),
        now,
        &[],
    )?;
    if ask.in_chat {
        bot_chats::adopt_task(tx, &ask.source, &task.id)?;
    }
    tx.execute(
        "INSERT INTO handoffs (id, kind, asking_run_id, asking_agent_id, source_chat_id,
             source_generation, target_agent_id, task_id, root_id, created_at)
         VALUES (?1, 'ask', ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            ask.id,
            ask.asking_run.as_str(),
            ask.from.as_str(),
            ask.source.as_str(),
            ask.source_generation,
            ask.to.as_str(),
            task.id.as_str(),
            ask.root,
            now
        ],
    )?;
    let files = copy_files(tx, &ask.files, &task.id, now)?;
    let files = serde_json::to_string(&files).map_err(|e| StoreError::Conflict(e.to_string()))?;
    tx.execute(
        "UPDATE handoff_asks SET state = 'sent', files = ?2, answered_at = ?3 WHERE id = ?1",
        params![ask.id, files, now],
    )?;
    tell_chat(tx, ask)?;
    get_task(tx, &task.id)
}

fn tell_chat(tx: &Transaction<'_>, ask: &Ask) -> Result<()> {
    if ask.in_chat {
        handoffs::changed(tx, &ask.source)?;
    }
    Ok(())
}

/// The line "Ada asked Bo" in the chat it was asked in.
fn show(tx: &Transaction<'_>, ask: &Ask, now: i64) -> Result<()> {
    if !ask.in_chat {
        return Ok(());
    }
    append_in(
        tx,
        &ask.source,
        &NewEntry {
            points_to: Some(BotEntryRef::Other(ASK.into(), ask.id.clone())),
            text: Some(&ask.what),
            run_id: Some(&ask.asking_run),
            ..NewEntry::of(BotEntryKind::Handoff)
        },
        now,
    )?;
    tell_chat(tx, ask)
}

/// Takes the words of what was asked in a chat away, also from the question to the owner. The rows
/// stay, because the work they made points to them.
pub(super) fn forget_words(tx: &Transaction<'_>, chat: &TaskId) -> Result<()> {
    tx.execute(
        "UPDATE handoff_asks SET what = '', brief = '', done_when = NULL WHERE source_id = ?1",
        [chat.as_str()],
    )?;
    tx.execute(
        "UPDATE approvals SET details = '', ask = json_set(ask, '$.brief', '',
             '$.done_when', NULL, '$.files', json('[]'))
         WHERE task_id = ?1 AND ask IS NOT NULL",
        [chat.as_str()],
    )?;
    Ok(())
}

/// What an entry about a request points to.
pub(super) const ASK: &str = "ask";

/// Asks the owner whether it may be sent. Nothing else can answer it than `decide_ask`.
fn ask_owner(
    tx: &Transaction<'_>,
    ask: &Ask,
    from: &Agent,
    to: &Agent,
    because: AskBecause,
    files: Vec<AskFile>,
) -> Result<Approval> {
    let request = AskRequest {
        handoff_id: format!("{}:1", ask.id),
        bot_id: to.id.clone(),
        bot_name: to.name.clone(),
        brief: ask.brief.clone(),
        done_when: ask.done_when.clone(),
        reply: ask.reply,
        files,
        because,
        can_always: can_always(because),
        answer: None,
    };
    let program = format!(
        "{} runs your own script or web service, and zerohead does not see what that does.",
        to.name
    );
    let mut why = match because {
        AskBecause::OtherTeam => format!("{} is not in the team of {}.", to.name, from.name),
        AskBecause::OnItsOwn => "One of them works on its own.".to_owned(),
        AskBecause::Program => program.clone(),
        AskBecause::LowTrust => format!(
            "{} has low trust, so you are asked every time. Read what it wants to send.",
            from.name
        ),
    };
    if ask.to_program && because != AskBecause::Program {
        why = format!("{why} {program}");
    }
    let mut details = format!("{why}\n\n{}", ask.brief);
    if let Some(done_when) = &ask.done_when {
        details.push_str(&format!("\n\nDone when: {done_when}"));
    }
    for file in &request.files {
        let more = [&file.caption, &file.url].into_iter().flatten();
        details.push_str(&format!("\n\nWith it: {}", file.title));
        for more in more {
            details.push_str(&format!("\n{more}"));
        }
    }
    let (approval, _) = CompanyDb::insert_approval_in(
        tx,
        &ApprovalRequest {
            kind: ASK_BOT_KIND.into(),
            title: format!("{} wants to ask {}", from.name, to.name),
            details,
            agent_id: from.id.clone(),
            run_id: ask.asking_run.clone(),
            task_id: Some(ask.source.clone()),
            actor: Actor::Agent(from.id.clone()).to_string(),
        },
        None,
        None,
        None,
    )?;
    let json = serde_json::to_string(&request).map_err(|e| StoreError::Conflict(e.to_string()))?;
    tx.execute(
        "UPDATE approvals SET ask = ?2 WHERE id = ?1",
        params![approval.id.as_str(), json],
    )?;
    get_approval(tx, &approval.id)
}

fn get_approval(conn: &Connection, id: &ApprovalId) -> Result<Approval> {
    conn.query_row(
        "SELECT * FROM approvals WHERE id = ?1",
        [id.as_str()],
        approval_from_row,
    )
    .optional()?
    .ok_or_else(|| StoreError::NotFound(format!("approval {id}")))
}

/// The first line of a brief, for a title.
fn what_of(brief: &str) -> String {
    let line = brief
        .lines()
        .map(|line| line.trim().trim_start_matches('#').trim())
        .find(|line| !line.is_empty())
        .unwrap_or("Work for another bot");
    if line.chars().count() <= WHAT_CHARS {
        return line.to_owned();
    }
    let short: String = line.chars().take(WHAT_CHARS - 1).collect();
    format!("{}…", short.trim_end())
}

fn working(conn: &Connection, bot: &AgentId) -> Result<Agent> {
    super::get_working_agent_in(conn, bot)
}

/// Moves a request that was never sent on. `false`: somebody else was first.
fn close(tx: &Transaction<'_>, ask: &mut Ask, to: AskState, why: Why, now: i64) -> Result<bool> {
    let moved = tx.execute(
        "UPDATE handoff_asks SET state = ?2, why = ?3, answered_at = coalesce(answered_at, ?4)
         WHERE id = ?1 AND state = ?5",
        params![
            ask.id,
            enum_str(&to),
            enum_str(&why),
            now,
            enum_str(&ask.state)
        ],
    )? == 1;
    if moved {
        ask.state = to;
        ask.why = Some(why);
        tell_chat(tx, ask)?;
    }
    Ok(moved)
}

/// The question about a request was closed without an answer, because what asked it is over. Whoever
/// closed it knows why, so nobody is woken.
pub(super) fn question_closed(tx: &Transaction<'_>, approval: &ApprovalId, now: i64) -> Result<()> {
    for mut ask in read(
        tx,
        "approval_id = ?1 AND state = 'waiting'",
        &[approval.as_str()],
    )? {
        close(tx, &mut ask, AskState::Told, Why::Stopped, now)?;
    }
    Ok(())
}

/// Marks the requests to a bot that is archived now, and closes the questions about new ones. The
/// caller settles the tasks it returns once they are unassigned.
pub(super) fn target_gone(
    tx: &Transaction<'_>,
    agent: &AgentId,
    because: &str,
    now: i64,
) -> Result<(Vec<Approval>, Vec<TaskId>)> {
    tx.execute(
        "UPDATE handoff_asks SET why = 'archived' WHERE target_agent_id = ?1 AND state = 'sent'
           AND EXISTS (SELECT 1 FROM handoffs h WHERE h.id = handoff_asks.id AND h.state = 'open')",
        [agent.as_str()],
    )?;
    let mut retired = Vec::new();
    let mut unblocked = Vec::new();
    for mut ask in read(
        tx,
        "target_agent_id = ?1 AND state = 'waiting'",
        &[agent.as_str()],
    )? {
        // Before the question is closed, so that it does not count as stopped.
        let to = if ask.reply == HandoffReply::None {
            AskState::Told
        } else {
            AskState::Refused
        };
        close(tx, &mut ask, to, Why::Archived, now)?;
        if let Some(approval) = &ask.approval {
            let pending = [get_approval(tx, approval)?];
            let (approvals, tasks) = retire_in(tx, &pending, because, now)?;
            retired.extend(approvals);
            unblocked.extend(tasks);
        }
        give_back(tx, &ask, now)?;
        unblocked.extend(finish_late(tx, &ask, now)?.map(|(task, _)| task.id));
    }
    Ok((retired, unblocked))
}

/// Ends what a bot that is archived now asked other bots for from its tasks. Its chats end what was
/// asked there. Nobody waits for any of it. The caller cancels the runs.
pub(super) fn asker_gone(
    tx: &Transaction<'_>,
    agent: &AgentId,
    because: &str,
    now: i64,
) -> Result<EndedWork> {
    let mut ended = EndedWork::default();
    for ask in read(
        tx,
        "asking_agent_id = ?1 AND in_chat = 0 AND state = 'sent'",
        &[agent.as_str()],
    )? {
        let Some(work) = handoffs::try_of(tx, &ask.id, None)? else {
            continue;
        };
        if work.state == State::Open {
            ended.add(end_work(tx, &work.task, because, now)?);
        }
        ended.keep_tasks(handoffs::drop_ask(tx, &ask.id, now)?);
    }
    Ok(ended)
}

/// Ends the work on the task of a request and everything below it. The caller says how the request
/// itself ended, and cancels the runs.
fn end_work(tx: &Transaction<'_>, task: &TaskId, because: &str, now: i64) -> Result<EndedWork> {
    let below = end_below(tx, task, bot_chats::BELOW, now)?;
    let mut ended = end_task_in(tx, task, because, now)?;
    ended.keep_tasks(below);
    Ok(ended)
}

/// The work of another bot's request a run belongs to. A run nobody knows has none, and starts
/// nothing.
fn asked_chain(conn: &Connection, run: &RunId) -> Result<Option<String>> {
    match guard::chain_of_run(conn, run) {
        Err(StoreError::NotFound(_)) => Ok(None),
        chain => chain,
    }
}

/// Looks whether a bot may give a task to another one. In work another bot asked for, that is a
/// request too, so the same circle and the same length are refused. Whoever gets the task counts
/// when it goes on from there, because the chain of the task stays with it.
pub(super) fn check_given(
    conn: &Connection,
    run: &RunId,
    from: &AgentId,
    to: &AgentId,
) -> Result<()> {
    if from == to || asked_chain(conn, run)?.is_none() {
        return Ok(());
    }
    check_program(conn, run, to, None)?;
    check_chain(conn, run, from, to)
}

/// Tells a bot at once that it cannot start the owner's script or web service in work another bot
/// asked for. `hold_program` is what makes sure of it.
pub(super) fn check_program(
    conn: &Connection,
    run: &RunId,
    to: &AgentId,
    task: Option<&TaskId>,
) -> Result<()> {
    let asked = asked_chain(conn, run)?.is_some()
        || match task {
            Some(task) => guard::chain_of_task(conn, task)?.is_some(),
            None => false,
        };
    if !asked {
        return Ok(());
    }
    let bot = teams::read_agent(conn, to)?;
    if guard::always_asks(&bot) {
        return Err(StoreError::Invalid(format!(
            "{} runs the owner's own script or web service. In work one bot asked another for, only \
             the owner starts it. Ask with ask_bot, and he is asked.",
            bot.name
        )));
    }
    Ok(())
}

/// Ends the inputs that would start the owner's script or web service in work another bot asked
/// for, when it is about to run. It starts only by his own message or press, or when he agreed to
/// exactly this request. No question is asked by itself. `true`: something was ended, so nothing
/// starts in this pass.
pub(super) fn hold_program(
    tx: &Transaction<'_>,
    wakeup: &str,
    agent: &AgentId,
    task: Option<&TaskId>,
    now: i64,
) -> Result<bool> {
    if !guard::always_asks(&teams::read_agent(tx, agent)?) {
        return Ok(false);
    }
    let ask = match task {
        Some(task) => of_task(tx, task)?.filter(|ask| ask.to == *agent),
        None => None,
    };
    let agreed = ask.as_ref().is_some_and(|ask| ask.to_program);
    let ended: Vec<i64> = tx
        .prepare_cached(
            "SELECT c.id FROM wake_causes c LEFT JOIN roots r ON r.id = c.root_id
             WHERE c.wakeup_id = ?1 AND c.state = 'pending'
               AND coalesce(c.chain_id, (SELECT g.chain_id FROM task_causes g
                   JOIN tasks t ON t.id = g.task_id WHERE t.id = ?2 AND t.kind != 'chat'))
                   IS NOT NULL
               -- The owner's own press, his words and his decisions.
               AND NOT (c.parent_run_id IS NULL
                   AND c.source_kind NOT IN ('unblocked', 'children_done')
                   AND coalesce(r.kind, '') IN ('owner_message', 'owner_task', 'owner_instruction'))
               AND c.source_kind NOT IN ('approval', 'retry')
               AND NOT (c.source_kind = 'comment' AND EXISTS (SELECT 1 FROM task_comments m
                   WHERE m.id = c.source_id AND m.author = 'user'))
               -- The request he agreed to, and what follows from it. Not what a bot adds later.
               AND NOT (?3 AND c.source_kind IN
                   ('assignment', 'fallback', 'unblocked', 'children_done'))",
        )?
        .query_map(params![wakeup, task.map(TaskId::as_str), agreed], |row| {
            row.get(0)
        })?
        .collect::<rusqlite::Result<_>>()?;
    if ended.is_empty() {
        return Ok(false);
    }
    for cause in ended {
        tx.execute(
            "UPDATE wake_causes SET state = 'cancelled' WHERE id = ?1",
            [cause],
        )?;
    }
    bot_chats::settle_marker(tx, wakeup, now)?;
    insert_activity(
        tx,
        &Actor::System,
        "wakeup.dropped",
        "agent",
        agent.as_str(),
        json!({"reason": "Only the owner starts his own script or web service in work one bot \
               asked another for.", "task_id": task, "wakeup_id": wakeup}),
        now,
    )?;
    let Some(task) = task else {
        return Ok(true);
    };
    let waits: bool = tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM wakeups WHERE task_id = ?1 AND status = 'pending')
             OR EXISTS (SELECT 1 FROM runs WHERE task_id = ?1 AND status IN ('queued', 'running'))",
        [task.as_str()],
        |row| row.get(0),
    )?;
    if let Some(ask) = ask.filter(|_| !agreed && !waits)
        && let Some(work) = handoffs::try_of(tx, &ask.id, None)?
        && work.state == State::Open
    {
        tx.execute(
            "UPDATE handoff_asks SET why = 'program' WHERE id = ?1",
            [&ask.id],
        )?;
        handoffs::not_begun(tx, work, now)?;
    } else {
        handoffs::settle(tx, task, now)?;
    }
    Ok(true)
}

/// Whether what `by` wrote in the work of a chain is kept from `reader`. A bot is never given the
/// words of a bot with low trust it asked, nor of one further down its request (`plan/51` §5). It
/// learns the state, and the owner reads the words.
pub(super) fn keeps_words(
    conn: &Connection,
    reader: &AgentId,
    chain: Option<&str>,
    by: Option<&AgentId>,
) -> Result<bool> {
    let Some(chain) = chain else {
        return Ok(false);
    };
    let links = match guard::links(conn, chain) {
        Ok(links) => links,
        // Nobody can tell who did it and for whom.
        Err(StoreError::Conflict(_)) => return Ok(true),
        Err(error) => return Err(error),
    };
    let Some(mine) = links.iter().rposition(|link| link.asker == *reader) else {
        return Ok(false);
    };
    for agent in links[..=mine].iter().map(|link| &link.asked).chain(by) {
        if agent != reader && teams::read_agent(conn, agent)?.trust == AgentTrust::Low {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Those of `tasks` whose words are kept from this agent, with what may be told of them.
pub(super) fn kept_tasks<'t>(
    conn: &Connection,
    reader: &AgentId,
    tasks: impl IntoIterator<Item = &'t TaskId>,
) -> Result<HashMap<TaskId, KeptWork>> {
    let mut kept = HashMap::new();
    for task in tasks {
        let Some(chain) = guard::chain_of_task(conn, task)? else {
            continue;
        };
        let by: Option<AgentId> = conn
            .prepare_cached("SELECT assignee_agent_id FROM tasks WHERE id = ?1")?
            .query_row([task.as_str()], |row| get_opt_id(row, "assignee_agent_id"))?;
        if !keeps_words(conn, reader, Some(&chain), by.as_ref())? {
            continue;
        }
        let mut known = KeptWork::default();
        // The first words of the request are those of whoever asked, and can be kept back too.
        if let Some(ask) = of_task(conn, task)?
            && (ask.from == *reader || teams::read_agent(conn, &ask.from)?.trust != AgentTrust::Low)
        {
            known.title = Some(ask.what);
            known.brief = Some(ask.brief);
        }
        kept.insert(task.clone(), known);
    }
    Ok(kept)
}

/// Does what the end of a run could not do while a question of it was open. For a request that
/// wants an answer the answer does it. One that wants none wakes nobody, and its task would stay
/// open for ever.
fn finish_late(tx: &Transaction<'_>, ask: &Ask, now: i64) -> Result<Option<(Task, TaskComment)>> {
    if ask.in_chat || ask.reply != HandoffReply::None {
        return Ok(None);
    }
    let last: Option<RunId> = tx
        .query_row(
            "SELECT id FROM runs WHERE task_id = ?1 ORDER BY id DESC LIMIT 1",
            [ask.source.as_str()],
            |row| get_id(row, "id"),
        )
        .optional()?;
    let mut done = None;
    if let Some(last) = last {
        let run = super::runs::get_run(tx, &last)?;
        if run.status == RunStatus::Succeeded && !bot_chats::was_ended(tx, &last)? {
            done = CompanyDb::auto_done_in(tx, &run)?;
        }
    }
    handoffs::settle(tx, &ask.source, now)?;
    Ok(done)
}

/// Something about a request is over: what waits for it may go on now.
fn give_back(tx: &Transaction<'_>, ask: &Ask, now: i64) -> Result<()> {
    if ask.in_chat {
        handoffs::give_back(tx, &ask.asking_run, now)
    } else {
        return_to_task(tx, &ask.asking_run, now)
    }
}

/// The requests of a run that were never sent, for the reply that gets everything of that run.
/// `None`: one of them still waits for the owner.
pub(super) fn unsent(conn: &Connection, run: &RunId) -> Result<Option<Vec<Ask>>> {
    let asks = read(
        conn,
        "asking_run_id = ?1 AND in_chat = 1 AND reply != 'none' AND state IN ('waiting', 'refused')",
        &[run.as_str()],
    )?;
    Ok((!asks.iter().any(|ask| ask.state == AskState::Waiting)).then_some(asks))
}

/// Tells the chat that a request was not sent, as information for its bot. Returns the entry, or
/// `None` when somebody else was first.
pub(super) fn tell_unsent(tx: &Transaction<'_>, ask: &mut Ask, now: i64) -> Result<Option<i64>> {
    let why = ask.why.unwrap_or(Why::Stopped);
    if !close(tx, ask, AskState::Told, why, now)? {
        return Ok(None);
    }
    let name = teams::read_agent(tx, &ask.to)?.name;
    let words = match why {
        Why::Owner => format!("The owner does not want {name} to be asked. Nothing was sent."),
        Why::Archived => format!("{name} was archived before it was asked. Nothing was sent."),
        Why::Stopped | Why::Program => {
            format!("The request to {name} was stopped. Nothing was sent.")
        }
    };
    let seq = append_in(
        tx,
        &ask.source,
        &NewEntry {
            points_to: Some(BotEntryRef::Other(ASK.into(), ask.id.clone())),
            text: Some(&words),
            ..NewEntry::of(BotEntryKind::Result)
        },
        now,
    )?;
    Ok(Some(seq))
}

/// What has to be over before what a run asked for from a task goes back: the run itself, and all
/// it asked for. `run` is SQL. What other runs of the task asked for has a start of its own, so
/// neither waits for the other.
fn can_return(run: &str) -> String {
    format!(
        "NOT EXISTS (SELECT 1 FROM handoff_settings WHERE paused = 1)
         AND NOT EXISTS (SELECT 1 FROM handoff_asks a WHERE a.asking_run_id = {run} AND {BLOCKS})
         AND NOT EXISTS (SELECT 1 FROM runs WHERE id = {run} AND status IN ('queued', 'running'))"
    )
}

/// Whether the part `task` (SQL) of a task is one another bot was asked for and that ended without
/// being closed, such as one that failed. Nobody waits for it any more.
pub(super) fn part_is_over(task: &str) -> String {
    format!(
        "EXISTS (SELECT 1 FROM handoffs over WHERE over.task_id = {task} AND over.kind = 'ask'
             AND over.state NOT IN ('open', 'replaced'))"
    )
}

/// Whether `task` was asked for from `source` and its answer goes back there. That alone wakes the
/// agent of `source`, so closing the task does not.
pub(super) fn answers(conn: &Connection, task: &TaskId, source: &TaskId) -> Result<bool> {
    Ok(conn
        .prepare_cached(
            "SELECT EXISTS (SELECT 1 FROM handoffs h JOIN handoff_asks a ON a.id = h.id
                 WHERE h.task_id = ?1 AND a.source_id = ?2 AND a.reply != 'none')",
        )?
        .query_row([task.as_str(), source.as_str()], |row| row.get(0))?)
}

/// The runs that asked from a task, wait for nothing any more and were not answered, for the
/// scheduler. The same conditions as in `return_to_task`.
pub(super) fn due_runs(conn: &Connection, most: i64) -> Result<Vec<RunId>> {
    let mut statement = conn.prepare_cached(&format!(
        "SELECT DISTINCT q.asking_run_id FROM handoff_asks q
         WHERE q.in_chat = 0 AND q.reply != 'none'
           AND (q.state = 'refused' OR (q.state = 'sent' AND EXISTS (SELECT 1 FROM handoffs h
               WHERE h.id = q.id AND h.state = 'ended')))
           AND {} ORDER BY q.asking_run_id LIMIT ?1",
        can_return("q.asking_run_id")
    ))?;
    let rows = statement.query_map([most], |row| get_id(row, "asking_run_id"))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Whether the task in the row `task` (SQL) has asked other bots and was not told how that ended.
/// It must not be closed by itself, or the answer would find nobody.
pub(super) fn has_untold(task: &str) -> String {
    format!(
        "EXISTS (SELECT 1 FROM handoff_asks a WHERE a.source_id = {task}.id AND a.in_chat = 0
             AND a.reply != 'none' AND (a.state IN ('waiting', 'refused') OR EXISTS (
                 SELECT 1 FROM handoffs h WHERE h.id = a.id AND h.state IN ('open', 'ended'))))"
    )
}

/// Wakes the agent of a task once with everything one of its runs asked other bots for, when all of
/// that is over. Its prompt has what came back. A task that was closed or given away meanwhile is
/// not woken.
pub(super) fn return_to_task(tx: &Transaction<'_>, run: &RunId, now: i64) -> Result<()> {
    let asks = read(
        tx,
        "a.asking_run_id = ?1 AND a.in_chat = 0 AND a.reply != 'none' AND (a.state = 'refused'
             OR EXISTS (SELECT 1 FROM handoffs h WHERE h.id = a.id AND h.state = 'ended'))",
        &[run.as_str()],
    )?;
    let Some(first) = asks.first().cloned() else {
        return Ok(());
    };
    let ready: bool = tx.query_row(
        &format!("SELECT {}", can_return("?1")),
        [run.as_str()],
        |row| row.get(0),
    )?;
    if !ready {
        return Ok(());
    }
    let waiting = get_task(tx, &first.source)?;
    let waits =
        !waiting.status.is_closed() && waiting.assignee_agent_id.as_ref() == Some(&first.from);
    let mut told = Vec::new();
    for mut ask in asks {
        if ask.state == AskState::Refused {
            let why = ask.why.unwrap_or(Why::Stopped);
            if close(tx, &mut ask, AskState::Told, why, now)? {
                told.push(ask.id);
            }
        } else if let Some(name) = handoffs::return_ended(tx, &ask.id, waits)? {
            told.push(name);
        }
    }
    if waits && !told.is_empty() {
        super::tasks::insert_wakeup(
            tx,
            &first.from,
            Some(&first.source),
            WakeReason::ChildrenDone,
            now,
            Input::new(
                Start::Back(&first.root, run),
                "children_done",
                &told.join(","),
            ),
        )?;
    }
    Ok(())
}

/// Ends the requests that came from a task or from its parts, at any depth, with their tasks.
/// Nobody waits for them. `tasks` is SQL for the tasks, with `?1`. Also what the owner said No to
/// and nobody was told yet, or it would wake a bot after the stop.
pub(super) fn end_below(
    tx: &Transaction<'_>,
    of: &TaskId,
    tasks: &str,
    now: i64,
) -> Result<Vec<Task>> {
    let untold = format!("state = 'refused' AND source_id IN {tasks}");
    for mut ask in read(tx, &untold, &[of.as_str()])? {
        ask.forget(tx, now)?;
    }
    let names: Vec<String> = tx
        .prepare(&format!(
            "SELECT id FROM handoffs WHERE kind = 'ask' AND state IN ('open', 'ended')
             AND task_id IN {tasks} AND task_id != ?1 ORDER BY created_at, id"
        ))?
        .query_map([of.as_str()], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let mut ended = Vec::new();
    for id in names {
        ended.extend(handoffs::drop_ask(tx, &id, now)?);
    }
    Ok(ended)
}

fn start_of(conn: &Connection, root: &str) -> Result<HandoffFrom> {
    let (kind, key): (String, String) = conn.query_row(
        "SELECT kind, source_key FROM roots WHERE id = ?1",
        [root],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let id = key.split(':').next().unwrap_or_default();
    let named = |table: &str, column: &str| -> Result<Option<String>> {
        Ok(conn
            .query_row(
                &format!("SELECT {column} FROM {table} WHERE id = ?1"),
                [id],
                |row| row.get(0),
            )
            .optional()?)
    };
    Ok(match kind.as_str() {
        "owner_message" | "owner_task" | "owner_instruction" => HandoffFrom::Owner,
        "routine" => HandoffFrom::Routine {
            title: named("routines", "title")?.unwrap_or_else(|| "A deleted routine".into()),
        },
        "trigger" => HandoffFrom::Trigger {
            title: named("triggers", "name")?.unwrap_or_else(|| "A deleted trigger".into()),
        },
        _ => HandoffFrom::Other,
    })
}

fn task_line(conn: &Connection, task: &TaskId) -> Result<Option<BotTask>> {
    Ok(conn
        .prepare_cached("SELECT id, number, title, kind, status FROM tasks WHERE id = ?1")?
        .query_row([task.as_str()], |row| {
            Ok(BotTask {
                id: get_id(row, "id")?,
                number: row.get("number")?,
                title: row.get("title")?,
                kind: get_enum(row, "kind")?,
                status: get_enum(row, "status")?,
            })
        })
        .optional()?)
}

/// From the start down to the bot that asked.
fn above(conn: &Connection, ask: &Ask) -> Result<Vec<HandoffAbove>> {
    let links = match guard::chain_of_run(conn, &ask.asking_run)? {
        Some(chain) => guard::links(conn, &chain)?,
        None => Vec::new(),
    };
    let first = links.last();
    let (bot, place) = match first {
        Some(link) => {
            let asked_in = of_handoff(conn, &link.handoff)?.map(|ask| ask.source);
            (link.asker.clone(), asked_in)
        }
        None => (ask.from.clone(), Some(ask.source.clone())),
    };
    let mut steps = vec![HandoffAbove {
        by: start_of(conn, &ask.root)?,
        bot,
        task: match place {
            Some(place) => task_line(conn, &place)?,
            None => None,
        },
        handoff_id: None,
    }];
    for link in links.iter().rev() {
        steps.push(HandoffAbove {
            by: HandoffFrom::Bot {
                agent_id: link.asker.clone(),
            },
            bot: link.asked.clone(),
            task: task_line(conn, &link.task)?,
            handoff_id: Some(format!("{}:{}", link.handoff, link.generation)),
        });
    }
    Ok(steps)
}

/// The oldest thing the owner is asked in this work or in what it asked other bots for in turn, by
/// the chain of what asked it.
fn need_of(conn: &Connection, name: &str) -> Result<Option<HandoffNeed>> {
    Ok(conn
        .prepare_cached(
            "WITH RECURSIVE work(name) AS (SELECT ?1
                 UNION SELECT h.id || ':' || h.generation FROM work w
                     JOIN task_causes c ON c.chain_id = w.name
                     JOIN handoffs h ON h.source_chat_id = c.task_id
                     WHERE h.kind = 'ask' AND h.state = 'open')
             SELECT i.id, i.kind, i.title, i.approval_id, i.task_id FROM inbox_items i
             WHERE i.done_at IS NULL
               AND i.kind IN ('approval', 'question', 'action_needed', 'decision')
               AND i.task_id IN (SELECT task_id FROM task_causes
                   WHERE chain_id IN (SELECT name FROM work))
             ORDER BY i.created_at, i.id LIMIT 1",
        )?
        .query_row([name], |row| {
            Ok(HandoffNeed {
                kind: get_enum(row, "kind")?,
                item_id: get_id(row, "id")?,
                title: row.get("title")?,
                approval_id: get_opt_id(row, "approval_id")?,
                task_id: get_opt_id(row, "task_id")?,
            })
        })
        .optional()?)
}

/// The agent that ended a task by its own choice.
fn stopped_by(conn: &Connection, task: &TaskId) -> Result<Option<AgentId>> {
    let actor: Option<String> = conn
        .prepare_cached(
            "SELECT actor FROM activity WHERE entity_type = 'task' AND entity_id = ?1
               AND action = 'task.updated' AND json_extract(details, '$.status.to') = 'cancelled'
             ORDER BY created_at DESC, id DESC LIMIT 1",
        )?
        .query_row([task.as_str()], |row| row.get(0))
        .optional()?;
    Ok(actor.and_then(|actor| actor.strip_prefix("agent:").map(AgentId::from)))
}

/// One request as a line, of the try `generation` or of the newest one.
pub(super) fn view(conn: &Connection, ask: &Ask, generation: Option<i64>) -> Result<AskView> {
    let gone = |why: Option<Why>| -> Result<HandoffState> {
        Ok(match why {
            Some(Why::Owner) => HandoffState::Refused,
            Some(Why::Archived) => {
                if teams::read_agent(conn, &ask.to)?.deleted_at.is_some() {
                    HandoffState::Deleted
                } else {
                    HandoffState::Archived
                }
            }
            _ => HandoffState::Stopped,
        })
    };
    let mut line = BotAsk {
        id: format!("{}:1", ask.id),
        asked_by: ask.from.clone(),
        bot: ask.to.clone(),
        what: ask.what.clone(),
        reply: ask.reply,
        state: HandoffState::Asking,
        task: None,
        wait: None,
        needs: None,
        approval_id: ask.approval.clone(),
        result_held: false,
        run_id: None,
        step: None,
        sent_at: ask.created_at,
        ended_at: None,
        failed: None,
        cost_e7: 0,
        unpriced: false,
        estimated: false,
        stopped_by: None,
        late: false,
        reopened: false,
    };
    let Some(work) = handoffs::try_of(conn, &ask.id, generation)? else {
        if ask.state != AskState::Waiting {
            line.state = gone(ask.why)?;
            line.ended_at = ask.answered_at;
            line.result_held = ask.state == AskState::Refused && paused(conn)?;
        }
        return Ok(AskView {
            ask: line,
            waits: false,
        });
    };
    line.id = work.name();
    line.sent_at = work.created_at;
    line.ended_at = work.ended_at;
    line.approval_id = None;
    line.task = task_line(conn, &work.task)?;
    let status = line.task.as_ref().map(|task| task.status);
    let (cost, unpriced) = handoffs::cost_of(conn, &work.task)?;
    line.cost_e7 = cost;
    line.unpriced = unpriced;
    line.estimated = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM runs WHERE task_id = ?1 AND cost_e7 IS NULL
             AND estimated_cost_e7 IS NOT NULL)",
        [work.task.as_str()],
        |row| row.get(0),
    )?;
    let mut waits = false;
    if let Some(ended) = work.ended {
        line.state = match ended {
            WorkEnd::Done => HandoffState::Done,
            WorkEnd::Failed => HandoffState::Failed,
            WorkEnd::Stopped => {
                let state = gone(ask.why)?;
                if state == HandoffState::Stopped {
                    line.stopped_by = stopped_by(conn, &work.task)?;
                }
                state
            }
        };
        if ended == WorkEnd::Failed
            && let Some(run) = &work.result_run
        {
            let run = super::runs::get_run(conn, run)?;
            line.failed = Some(super::bot_views::run_view(conn, &run)?);
        }
        line.result_held = work.state == State::Ended && paused(conn)?;
        line.reopened = matches!(work.state, State::Released | State::Dismissed)
            && ended == WorkEnd::Done
            && status.is_some_and(|status| !status.is_closed());
        return Ok(AskView { ask: line, waits });
    }
    line.late = work.stalled;
    line.run_id = conn
        .prepare_cached(
            "SELECT id FROM runs WHERE task_id = ?1 AND status IN ('queued', 'running')
             ORDER BY id LIMIT 1",
        )?
        .query_row([work.task.as_str()], |row| get_id(row, "id"))
        .optional()?;
    line.needs = need_of(conn, &line.id)?;
    line.state = if line.needs.is_some() {
        HandoffState::Needs
    } else if line.run_id.is_some() {
        HandoffState::Working
    } else {
        waits = conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM wakeups WHERE task_id = ?1 AND status = 'pending')",
            [work.task.as_str()],
            |row| row.get(0),
        )?;
        match status {
            Some(TaskStatus::InReview) if !waits => HandoffState::Review,
            _ => HandoffState::Waiting,
        }
    };
    Ok(AskView { ask: line, waits })
}

/// The request an entry of a chat is about.
pub(super) fn view_of_entry(conn: &Connection, id: &str) -> Result<Option<AskView>> {
    let (id, generation) = match id.rsplit_once(':') {
        Some((id, generation)) => (id, generation.parse().ok()),
        None => (id, None),
    };
    of_handoff(conn, id)?
        .map(|ask| view(conn, &ask, generation))
        .transpose()
}

/// The request a result came from, in the try whose last run was `run`.
pub(super) fn view_of_result(
    conn: &Connection,
    task: &TaskId,
    run: &RunId,
) -> Result<Option<AskView>> {
    let Some(ask) = of_task(conn, task)? else {
        return Ok(None);
    };
    let generation = conn
        .prepare_cached("SELECT generation FROM handoffs WHERE id = ?1 AND result_run_id = ?2")?
        .query_row([ask.id.as_str(), run.as_str()], |row| row.get(0))
        .optional()?;
    view(conn, &ask, generation).map(Some)
}

/// The request whose task this is.
pub(super) fn of_task(conn: &Connection, task: &TaskId) -> Result<Option<Ask>> {
    Ok(read(
        conn,
        "id = (SELECT id FROM handoffs WHERE task_id = ?1 AND kind = 'ask' AND state != 'replaced')",
        &[task.as_str()],
    )?
    .pop())
}

fn named(conn: &Connection, name: &str) -> Result<(Ask, i64)> {
    let missing = || StoreError::NotFound(format!("hand-off {name}"));
    let (id, generation) = name.rsplit_once(':').ok_or_else(missing)?;
    let generation = generation.parse().map_err(|_| missing())?;
    Ok((of_handoff(conn, id)?.ok_or_else(missing)?, generation))
}

fn files_of(conn: &Connection, ask: &Ask) -> Result<Vec<StoredAttachment>> {
    let ids = serde_json::to_string(&ask.files).map_err(|e| StoreError::Conflict(e.to_string()))?;
    let mut statement = conn.prepare_cached(
        "SELECT * FROM attachments WHERE id IN (SELECT value FROM json_each(?1))
         ORDER BY created_at, id",
    )?;
    let rows = statement.query_map([ids], read_stored_attachment)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// What the bot that asked is told about its requests from one place, the newest last.
fn lines(conn: &Connection, filter: &str, values: &[&str]) -> Result<Vec<AskLine>> {
    let mut asks = read(conn, filter, values)?;
    let extra = asks
        .len()
        .saturating_sub(usize::try_from(SHOWN).unwrap_or_default());
    asks.drain(..extra);
    asks.iter()
        .map(|ask| {
            let line = view(conn, ask, None)?.ask;
            let bot = teams::read_agent(conn, &ask.to)?;
            let work = handoffs::try_of(conn, &ask.id, None)?;
            // Others of the same run can still be open, or all of it is paused. Until it is given
            // back only its state is told.
            let pending = ask.state == AskState::Refused
                || (ask.reply != HandoffReply::None
                    && work.as_ref().is_some_and(|work| work.state == State::Ended));
            let words = match &work {
                Some(work) if !pending => handoffs::words_of(conn, work)?,
                _ => None,
            };
            let low = bot.trust == AgentTrust::Low;
            let files = match &line.task {
                // A title is made of its words too.
                Some(task) if line.state == HandoffState::Done && !low && !pending => conn
                    .prepare_cached(
                        "SELECT id, title FROM attachments WHERE task_id = ?1
                             AND run_id IS NOT NULL ORDER BY created_at, id LIMIT 10",
                    )?
                    .query_map([task.id.as_str()], |row| {
                        Ok((get_id(row, "id")?, row.get("title")?))
                    })?
                    .collect::<rusqlite::Result<_>>()?,
                _ => Vec::new(),
            };
            Ok(AskLine {
                bot: bot.name,
                what: ask.what.clone(),
                number: line.task.map(|task| task.number),
                state: line.state,
                reply: ask.reply,
                kept_back: low && words.is_some(),
                pending,
                program: line.state == HandoffState::Failed && ask.is_program(),
                result: words.filter(|_| !low),
                files,
            })
        })
        .collect()
}

impl CompanyDb {
    /// Who may ask whom without a question.
    pub fn handoff_settings(&self) -> Result<HandoffSettings> {
        settings_in(&self.conn())
    }

    /// Changes who may ask whom, or pauses all of it. Switched on again, every result that waited
    /// goes back, each once.
    pub fn configure_handoffs(
        &self,
        mode: Option<HandoffMode>,
        pause: Option<bool>,
        expected_revision: i64,
    ) -> Result<HandoffSettings> {
        self.chat_tx(|tx, now| {
            let before = check_revision(tx, expected_revision)?;
            let mode = mode.unwrap_or(before.mode);
            let pause = pause.unwrap_or(before.paused);
            if (mode, pause) == (before.mode, before.paused) {
                return Ok(before);
            }
            tx.execute(
                "UPDATE handoff_settings SET mode = ?1, paused = ?2 WHERE id = 1",
                params![enum_str(&mode), pause],
            )?;
            settings_changed(tx, json!({"mode": mode, "paused": pause}), now)?;
            if before.paused && !pause {
                handoffs::settle_all(tx, now)?;
            }
            settings_in(tx)
        })
    }

    /// Takes "Always allow" back. What was sent goes on.
    pub fn revoke_handoff_pair(
        &self,
        from: &AgentId,
        to: &AgentId,
        expected_revision: i64,
    ) -> Result<HandoffSettings> {
        self.chat_tx(|tx, now| {
            let there: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM handoff_pairs
                     WHERE from_agent_id = ?1 AND to_agent_id = ?2)",
                [from.as_str(), to.as_str()],
                |row| row.get(0),
            )?;
            if !there {
                return settings_in(tx);
            }
            check_revision(tx, expected_revision)?;
            tx.execute(
                "DELETE FROM handoff_pairs WHERE from_agent_id = ?1 AND to_agent_id = ?2",
                [from.as_str(), to.as_str()],
            )?;
            settings_changed(tx, json!({"removed": {"from": from, "to": to}}), now)?;
            settings_in(tx)
        })
    }

    /// A bot asks another one for work. Everything is checked and stored in one transaction: the
    /// request, its task with its files, the one wake-up and the line in the chat. When the owner
    /// has to say yes first, only the question is stored.
    pub fn ask_bot(&self, run: &RunId, new: &NewAsk<'_>) -> Result<Within<AskedBot>> {
        self.chat_tx(|tx, now| {
            let new = NewAsk {
                brief: new.brief.trim(),
                done_when: new.done_when.map(str::trim).filter(|text| !text.is_empty()),
                ..new.clone()
            };
            if new.brief.is_empty() || new.brief.chars().count() > MAX_BRIEF_CHARS {
                return Err(StoreError::Invalid(format!(
                    "The brief has 1 to {MAX_BRIEF_CHARS} characters."
                )));
            }
            if new
                .done_when
                .is_some_and(|text| text.chars().count() > DONE_WHEN_CHARS)
            {
                return Err(StoreError::Invalid(format!(
                    "done_when has at most {DONE_WHEN_CHARS} characters."
                )));
            }
            if let Some(odd) = [Some(new.brief), new.done_when]
                .into_iter()
                .flatten()
                .find_map(first_hidden_char)
            {
                return Err(StoreError::Invalid(format!(
                    "The text has a character nobody can see (U+{:04X}). Leave it out, so the \
                     owner reads all of what is sent.",
                    u32::from(odd)
                )));
            }
            let from = asker(tx, run)?;
            check_chain(tx, run, &from.agent, new.bot)?;
            let (me, other) = (working(tx, &from.agent)?, working(tx, new.bot)?);
            check_more(tx, run, &from, &new)?;
            let may = may_ask(tx, &me, &other)?;
            let files = chosen(tx, run, &from, new.files)?;
            // The last check: when the start has no runs left, only the hold is stored.
            if let Err(held) = roots::bound_in(tx, &from.root)? {
                return Ok(Err(held));
            }
            let mut ask = Ask {
                id: TaskId::new().to_string(),
                asking_run: run.clone(),
                from: from.agent,
                to: other.id.clone(),
                source: from.source,
                source_generation: from.source_generation,
                in_chat: from.in_chat,
                root: from.root,
                what: what_of(new.brief),
                brief: new.brief.to_owned(),
                done_when: new.done_when.map(str::to_owned),
                reply: new.reply,
                files: files.iter().map(|f| f.attachment.id.clone()).collect(),
                approval: None,
                to_program: may != May::Yes && guard::always_asks(&other),
                state: AskState::Waiting,
                why: None,
                created_at: now,
                answered_at: None,
            };
            let approval = match may {
                May::Yes => None,
                May::Ask(because) => {
                    let files = files.into_iter().map(|file| AskFile {
                        kind: file.attachment.kind,
                        title: file.attachment.title,
                        caption: file.attachment.caption,
                        url: file.attachment.url,
                    });
                    Some(ask_owner(tx, &ask, &me, &other, because, files.collect())?)
                }
            };
            ask.approval = approval.as_ref().map(|approval| approval.id.clone());
            let ids = serde_json::to_string(&ask.files)
                .map_err(|e| StoreError::Conflict(e.to_string()))?;
            tx.execute(
                "INSERT INTO handoff_asks (id, asking_run_id, asking_agent_id, target_agent_id,
                     source_id, source_generation, in_chat, root_id, what, brief, done_when, reply,
                     files, approval_id, state, created_at, to_program)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, 'waiting',
                     ?15, ?16)",
                params![
                    ask.id,
                    ask.asking_run.as_str(),
                    ask.from.as_str(),
                    ask.to.as_str(),
                    ask.source.as_str(),
                    ask.source_generation,
                    ask.in_chat,
                    ask.root,
                    ask.what,
                    ask.brief,
                    ask.done_when,
                    enum_str(&ask.reply),
                    ids,
                    ask.approval.as_ref().map(ApprovalId::as_str),
                    now,
                    ask.to_program
                ],
            )?;
            show(tx, &ask, now)?;
            let outcome = match approval {
                Some(approval) => AskOutcome::Asked(Box::new(approval)),
                None => AskOutcome::Sent(Box::new(send(tx, &ask, now)?)),
            };
            Ok(Ok(AskedBot {
                id: format!("{}:1", ask.id),
                outcome,
            }))
        })
    }

    /// The owner's answer to whether one bot may ask another. Everything is checked again now. The
    /// same answer twice changes nothing. Returns the approval, the task that was made, and the
    /// task that asked when it is done now.
    pub fn decide_ask(
        &self,
        id: &ApprovalId,
        decision: AskDecision,
        decided_by: &str,
    ) -> Result<Within<DecidedAsk>> {
        self.chat_tx(|tx, now| {
            let approval = get_approval(tx, id)?;
            let ask = read(tx, "approval_id = ?1", &[id.as_str()])?.pop();
            let (Some(request), Some(mut ask)) = (approval.ask.clone(), ask) else {
                return Err(StoreError::Invalid(
                    "This request is not about asking another bot.".into(),
                ));
            };
            if approval.status != ApprovalStatus::Pending || ask.state != AskState::Waiting {
                return if request.answer == Some(decision) {
                    Ok(Ok((approval, None, None)))
                } else {
                    Err(StoreError::Conflict(
                        "This was answered already. Look at it again.".into(),
                    ))
                };
            }
            if decision != AskDecision::No {
                if decision == AskDecision::Always && !request.can_always {
                    return Err(StoreError::Invalid(
                        "This one is asked about every time. Choose Allow once.".into(),
                    ));
                }
                let changed = |words: &str| StoreError::Conflict(words.into());
                let (me, other) = (working(tx, &ask.from)?, working(tx, &ask.to)?);
                check_chain(tx, &ask.asking_run, &ask.from, &ask.to)?;
                if guard::always_asks(&other) && !ask.to_program {
                    // He would agree to something the question does not say.
                    return Err(changed(
                        "This bot runs your own script or web service now, and the question does \
                         not say so. Say No, and it can be asked for again.",
                    ));
                }
                match may_ask(tx, &me, &other) {
                    // The trust can have changed since it was asked.
                    Ok(May::Ask(because))
                        if decision == AskDecision::Always && !can_always(because) =>
                    {
                        return Err(changed(
                            "This changed, and now it is asked about every time. Choose Allow once.",
                        ));
                    }
                    Ok(_) => {}
                    Err(StoreError::Conflict(_)) => {
                        return Err(changed(
                            "Bots do not ask each other now. Change that in Settings first, or \
                             say No.",
                        ));
                    }
                    Err(error) => return Err(error),
                }
                let still_there = if ask.in_chat {
                    chat_opt(tx, &ask.source)?.is_some_and(|chat| {
                        chat.generation == ask.source_generation
                            && chat.archived_at.is_none()
                            && chat.deleted_at.is_none()
                    })
                } else {
                    let task = get_task(tx, &ask.source)?;
                    !task.status.is_closed() && task.assignee_agent_id.as_ref() == Some(&ask.from)
                };
                if !still_there {
                    return Err(changed(
                        "What this was asked for is over, so it cannot be sent any more. Say No.",
                    ));
                }
                if let Err(held) = roots::bound_in(tx, &ask.root)? {
                    return Ok(Err(held));
                }
            }
            let status = if decision == AskDecision::No {
                ApprovalStatus::Rejected
            } else {
                ApprovalStatus::Approved
            };
            // Its bot is told by the result, and not a second time as a decision.
            tx.execute(
                "UPDATE approvals SET status = ?2, decided_by = ?3, decided_at = ?4,
                     updated_at = ?4, included_in_run_id = run_id,
                     ask = json_set(ask, '$.answer', ?5) WHERE id = ?1",
                params![
                    id.as_str(),
                    enum_str(&status),
                    decided_by,
                    now,
                    enum_str(&decision)
                ],
            )?;
            if approval.blocked_task {
                tx.execute(
                    "UPDATE tasks SET status = 'todo', status_version = status_version + 1,
                         updated_at = ?2 WHERE id = ?1 AND status = 'blocked'",
                    params![ask.source.as_str(), now],
                )?;
            }
            super::inbox::close_approval_inbox(tx, id, now)?;
            tx.execute(
                "INSERT INTO activity (id, actor, action, entity_type, entity_id, details, created_at)
                 VALUES (?1, ?2, 'approval.decided', 'approval', ?3, ?4, ?5)",
                params![
                    zerohead_core::ActivityId::new().as_str(),
                    decided_by,
                    id.as_str(),
                    json!({"decision": status, "answer": decision, "agent_id": ask.from,
                        "asked": ask.to})
                    .to_string(),
                    now
                ],
            )?;
            let task = if decision == AskDecision::No {
                let to = if ask.reply == HandoffReply::None {
                    AskState::Told
                } else {
                    AskState::Refused
                };
                close(tx, &mut ask, to, Why::Owner, now)?;
                give_back(tx, &ask, now)?;
                None
            } else {
                if decision == AskDecision::Always {
                    let added = tx.execute(
                        "INSERT OR IGNORE INTO handoff_pairs (from_agent_id, to_agent_id, created_at)
                         VALUES (?1, ?2, ?3)",
                        params![ask.from.as_str(), ask.to.as_str(), now],
                    )?;
                    if added == 1 {
                        let pair = json!({"added": {"from": ask.from, "to": ask.to}});
                        settings_changed(tx, pair, now)?;
                    }
                }
                Some(send(tx, &ask, now)?)
            };
            let done = finish_late(tx, &ask, now)?;
            Ok(Ok((get_approval(tx, id)?, task, done)))
        })
    }

    /// The owner stops one request with everything it started. The bot that asked is told with the
    /// other answers of the same run. Alone, it wakes nobody in a chat. The caller cancels the
    /// runs. One that is over already changes nothing.
    pub fn stop_ask(&self, name: &str) -> Result<EndedWork> {
        self.chat_tx(|tx, now| {
            let (mut ask, generation) = named(tx, name)?;
            if ask.state == AskState::Waiting {
                let mut ended = EndedWork::default();
                let to = if ask.reply == HandoffReply::None {
                    AskState::Told
                } else {
                    AskState::Refused
                };
                close(tx, &mut ask, to, Why::Stopped, now)?;
                if let Some(approval) = &ask.approval {
                    let pending = [get_approval(tx, approval)?];
                    let (approvals, tasks) =
                        retire_in(tx, &pending, "This request was stopped.", now)?;
                    ended.approvals.extend(approvals);
                    for task in tasks {
                        ended.keep_tasks([get_task(tx, &task)?]);
                    }
                }
                give_back(tx, &ask, now)?;
                ended.keep_tasks(finish_late(tx, &ask, now)?.map(|(task, _)| task));
                return Ok(ended);
            }
            let Some(work) = handoffs::try_of(tx, &ask.id, Some(generation))? else {
                return Ok(EndedWork::default());
            };
            if work.state != State::Open {
                return Ok(EndedWork::default());
            }
            let mut ended = end_work(tx, &work.task, "This work was stopped.", now)?;
            ended.keep_tasks(handoffs::stop_ask(tx, work, now)?);
            give_back(tx, &ask, now)?;
            Ok(ended)
        })
    }

    /// One request as a line.
    pub fn ask_view(&self, name: &str) -> Result<AskView> {
        let conn = self.conn();
        let (ask, generation) = named(&conn, name)?;
        view(&conn, &ask, Some(generation))
    }

    /// Everything about one request, for the owner.
    pub fn handoff_detail(&self, name: &str) -> Result<HandoffDetail> {
        let mut conn = self.conn();
        // One moment for all of it.
        let conn = conn.transaction()?;
        let (ask, generation) = named(&conn, name)?;
        let work = handoffs::try_of(&conn, &ask.id, Some(generation))?;
        let (mut runs, mut asked, mut result) = (Vec::new(), Vec::new(), None);
        if let Some(work) = &work {
            // A later try has its own runs.
            let until: Option<RunId> =
                handoffs::try_of(&conn, &ask.id, Some(generation + 1))?.and_then(|next| next.after);
            let ids: Vec<RunId> = conn
                .prepare(
                    "SELECT id FROM runs WHERE task_id = ?1 AND id > ?2 AND (?3 IS NULL OR id <= ?3)
                     ORDER BY id DESC LIMIT 50",
                )?
                .query_map(
                    params![
                        work.task.as_str(),
                        work.after.as_ref().map_or("", RunId::as_str),
                        until.as_ref().map(RunId::as_str)
                    ],
                    |row| get_id(row, "id"),
                )?
                .collect::<rusqlite::Result<_>>()?;
            for id in ids.into_iter().rev() {
                let run = super::runs::get_run(&conn, &id)?;
                runs.push(super::bot_views::run_view(&conn, &run)?);
            }
            for below in read(
                &conn,
                "source_id = ?1 AND in_chat = 0",
                &[work.task.as_str()],
            )? {
                asked.push(view(&conn, &below, None)?);
            }
            result = handoffs::words_of(&conn, work)?;
        }
        Ok(HandoffDetail {
            view: view(&conn, &ask, Some(generation))?,
            files: files_of(&conn, &ask)?,
            above: above(&conn, &ask)?,
            brief: ask.brief,
            done_when: ask.done_when,
            runs,
            asked,
            result,
        })
    }

    /// Who asked for this task, for the prompt of the bot that does it. `None` for other work.
    pub fn asked_for(&self, task: &TaskId) -> Result<Option<AskedFor>> {
        let conn = self.conn();
        let Some(ask) = of_task(&conn, task)? else {
            return Ok(None);
        };
        let Some(chain) = guard::chain_of_task(&conn, task)? else {
            return Ok(None);
        };
        let by = guard::links(&conn, &chain)?
            .into_iter()
            .map(|link| Ok(teams::read_agent(&conn, &link.asker)?.name))
            .collect::<Result<_>>()?;
        Ok(Some(AskedFor {
            by,
            done_when: ask.done_when,
            reply: ask.reply,
        }))
    }

    /// What the agent of a task asked other bots for from there, with what came back.
    pub fn asks_of_task(&self, task: &TaskId) -> Result<Vec<AskLine>> {
        lines(
            &self.conn(),
            "source_id = ?1 AND in_chat = 0",
            &[task.as_str()],
        )
    }

    /// The same for a chat, without anything from before it started fresh.
    pub fn asks_of_chat(&self, chat: &TaskId) -> Result<Vec<AskLine>> {
        lines(
            &self.conn(),
            "source_id = ?1 AND in_chat = 1 AND source_generation =
                 (SELECT generation FROM bot_chats WHERE task_id = ?1)",
            &[chat.as_str()],
        )
    }

    /// The bots an agent can ask, and whether the owner is asked first. Those that wait for this
    /// work already are left out.
    pub fn bots_to_ask(&self, run: &RunId, agent: &AgentId) -> Result<Vec<(Agent, bool)>> {
        let conn = self.conn();
        let me = working(&conn, agent)?;
        let mut bots = Vec::new();
        for other in teams::live_agents(&conn)? {
            if other.id == me.id || check_chain(&conn, run, &me.id, &other.id).is_err() {
                continue;
            }
            bots.push((other.clone(), may_ask(&conn, &me, &other)? != May::Yes));
        }
        Ok(bots)
    }

    /// The files this run may pass on with a request, or show.
    pub fn files_to_pass_on(&self, run: &RunId) -> Result<Vec<StoredAttachment>> {
        let conn = self.conn();
        let from = asker(&conn, run)?;
        files_in(&conn, run, &from.source, from.in_chat)
    }
}

#[cfg(test)]
mod tests;
