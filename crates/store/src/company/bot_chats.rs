//! The conversations of a bot (`plan/51` §4 and §4.2, company migration `0046`): one main chat,
//! the threads under it, their entries, and which conversation a task or a run belongs to.
//!
//! Messages, results, requests and cards get their entry from the migration's triggers, in the
//! transaction of the row they point to. The functions here do the rest. Nothing calls most of
//! them yet: until [`CompanyDb::reconcile_bot_chats`] switches chats on, the Assistants screens
//! are the only ones that write, and they work as before.

use rusqlite::{Connection, OptionalExtension, Row, Transaction, TransactionBehavior, params};
use serde_json::json;
use sha2::{Digest, Sha256};
use zerohead_core::{
    Actor, AgentId, Approval, Attachment, BRING_CHARS, BotLook, BotOpenWork, BotVoice,
    CHAT_MESSAGE_CHARS, ChatClosed, CommentId, InboxItem, RunId, SlashInvocation, StartChange,
    THREAD_START_CHARS, THREAD_TITLE_CHARS, Task, TaskComment, TaskId, TaskKind, TaskPriority,
    TaskStatus, UiBlockId, enum_str, now_ms, parse_enum,
};
pub use zerohead_core::{BotEntryKind, ContextSource, ThreadsReturn, TitleSource};

use super::CompanyDb;
use super::approvals::{approval_from_row, retire_in};
use super::attachments::{
    OwnerUpload, StoredAttachment, insert_owner_uploads, read_stored_attachment,
};
use super::tasks::{get_task, insert_activity};
use crate::db::{get_enum, get_id, get_opt_id};
use crate::{Result, StoreError};

#[cfg(test)]
mod on_tests;
#[cfg(test)]
pub(super) mod tests;

pub(super) const MIGRATION: &str = include_str!("../../migrations/company/0046_bot_timeline.sql");

/// The part of the migration that fills the tables. It is kept once, so the last reconciliation
/// does exactly what the update did.
fn fill() -> &'static str {
    MIGRATION
        .split_once("\n-- fill\n")
        .expect("the migration marks its fill")
        .1
}

const MAX_KEY_BYTES: usize = 128;
const MAX_TITLE_CHARS: usize = THREAD_TITLE_CHARS;
/// How much of a message a search result shows before the match, and in all.
const SNIPPET_BEFORE: usize = 40;
const SNIPPET_CHARS: usize = 160;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BotEntryRef {
    Comment(CommentId),
    Run(RunId),
    Approval(zerohead_core::ApprovalId),
    UiBlock(UiBlockId),
    Task(TaskId),
    /// A row of a table a later package adds: its name and ID.
    Other(String, String),
}

impl BotEntryRef {
    fn parts(&self) -> (&str, &str) {
        match self {
            Self::Comment(id) => ("comment", id.as_str()),
            Self::Run(id) => ("run", id.as_str()),
            Self::Approval(id) => ("approval", id.as_str()),
            Self::UiBlock(id) => ("ui_block", id.as_str()),
            Self::Task(id) => ("task", id.as_str()),
            Self::Other(kind, id) => (kind, id),
        }
    }

    fn read(kind: String, id: String) -> Self {
        match kind.as_str() {
            "comment" => Self::Comment(id.into()),
            "run" => Self::Run(id.into()),
            "approval" => Self::Approval(id.into()),
            "ui_block" => Self::UiBlock(id.into()),
            "task" => Self::Task(id.into()),
            _ => Self::Other(kind, id),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotChatEntry {
    pub chat: TaskId,
    pub seq: i64,
    pub generation: i64,
    pub kind: BotEntryKind,
    pub points_to: Option<BotEntryRef>,
    /// Only for words that have no other row.
    pub text: Option<String>,
    /// The other conversation, when the entry is about one.
    pub source_chat: Option<TaskId>,
    pub run_id: Option<RunId>,
    pub reply_to_seq: Option<i64>,
    /// Written by an agent that had low trust at that moment.
    pub low_trust: bool,
    pub starred: bool,
    pub created_at: i64,
}

impl NewEntry<'_> {
    /// An entry without words or a reference of its own.
    pub(super) fn of(kind: BotEntryKind) -> Self {
        Self {
            kind,
            points_to: None,
            text: None,
            source_chat: None,
            run_id: None,
            low_trust: false,
        }
    }
}

/// What [`append_in`] writes. Its number and generation come from the chat.
pub(super) struct NewEntry<'a> {
    pub kind: BotEntryKind,
    pub points_to: Option<BotEntryRef>,
    pub text: Option<&'a str>,
    pub source_chat: Option<&'a TaskId>,
    pub run_id: Option<&'a RunId>,
    pub low_trust: bool,
}

/// The fixed place a thread's starting summary ends at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotChatPlace {
    pub chat: TaskId,
    pub generation: i64,
    pub through_seq: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotChat {
    pub adapter_override: Option<zerohead_core::AdapterKind>,
    pub answer_only: bool,
    pub task_id: TaskId,
    pub agent_id: AgentId,
    pub is_main: bool,
    /// Empty for a main chat, and for old threads of a bot that has no main chat yet.
    pub main_task_id: Option<TaskId>,
    pub context_source: ContextSource,
    pub context_text: Option<String>,
    pub source: Option<BotChatPlace>,
    pub title_source: TitleSource,
    pub archived_at: Option<i64>,
    pub deleted_at: Option<i64>,
    pub last_seq: i64,
    pub last_read_seq: i64,
    /// The newest entry the model was given as an input. It says nothing about earlier ones that
    /// still wait; `bot_chat_run_inputs` does.
    pub delivered_seq: i64,
    /// The model is given nothing before this entry.
    pub context_from_seq: i64,
    pub summary: Option<String>,
    pub summary_through_seq: i64,
    pub generation: i64,
    pub epoch: i64,
    pub started_by_run_id: Option<RunId>,
    pub brief: Option<String>,
    pub created_at: i64,
}

/// The owner's settings of a bot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bot {
    pub agent_id: AgentId,
    pub pinned: bool,
    pub muted: bool,
    /// At most one in a company.
    pub lead: bool,
    pub threads_return: ThreadsReturn,
    pub owner_per_hour: i64,
    pub look: Option<BotLook>,
    pub voice: BotVoice,
}

#[derive(Debug, Clone, Default)]
pub struct BotPatch {
    pub pinned: Option<bool>,
    pub muted: Option<bool>,
    /// `true` takes it from the bot that has it now.
    pub lead: Option<bool>,
    pub threads_return: Option<ThreadsReturn>,
    pub owner_per_hour: Option<i64>,
    pub look: Option<BotLook>,
    /// Replaces all of it.
    pub voice: Option<BotVoice>,
}

/// How a thread starts.
#[derive(Debug, Clone)]
pub enum ThreadStart<'a> {
    /// The owner opened it: a summary of the main chat up to this entry, or up to now.
    Summary { through_seq: Option<i64> },
    /// The owner opened it without one.
    Without,
    /// An old conversation chosen by the owner. Only its text goes to the summary.
    Reference { key: &'a str, words: &'a str },
    /// A run of the main chat opened it with this brief.
    Brief { run: &'a RunId, brief: &'a str },
}

#[derive(Debug, Clone)]
pub struct NewThread<'a> {
    pub agent_id: &'a AgentId,
    /// Left out, the thread is named after its first message.
    pub title: Option<&'a str>,
    pub start: ThreadStart<'a>,
    /// The same key gives the same thread.
    pub key: Option<&'a str>,
}

/// One message of the owner.
#[derive(Clone)]
pub struct ChatSend<'a> {
    pub chat: &'a TaskId,
    /// What the sender's screen showed. A chat that started fresh since then refuses it.
    pub generation: i64,
    pub key: &'a str,
    pub body: &'a str,
    pub reply_to_seq: Option<i64>,
    pub invocation: Option<&'a SlashInvocation>,
    /// The uploads the client named. They are part of what the key stands for.
    pub upload_ids: &'a [String],
    /// The same files, placed.
    pub uploads: &'a [OwnerUpload],
}

impl ChatSend<'_> {
    fn payload(&self) -> String {
        digest(&[
            "send",
            self.chat.as_str(),
            self.body,
            &format!("{:?}", self.reply_to_seq),
            &self.upload_ids.join(" "),
        ])
    }
}

/// What a send did.
#[derive(Debug, Clone)]
pub struct SentToChat {
    pub seq: i64,
    /// It was there already, and nothing else is in here.
    pub duplicate: bool,
    pub task: Option<Task>,
    pub comment: Option<TaskComment>,
    pub attachments: Vec<Attachment>,
}

impl SentToChat {
    fn line(seq: i64) -> Self {
        Self {
            seq,
            duplicate: false,
            task: None,
            comment: None,
            attachments: Vec::new(),
        }
    }

    fn before(seq: i64) -> Self {
        Self {
            duplicate: true,
            ..Self::line(seq)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatCursor {
    Newest,
    Before(i64),
    After(i64),
    Around(i64),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotChatPage {
    /// Oldest first.
    pub entries: Vec<BotChatEntry>,
    pub has_before: bool,
    pub has_after: bool,
    pub chat: BotChat,
}

/// Where a search looks.
#[derive(Debug, Clone, Copy)]
pub enum ChatSearch<'a> {
    /// The owner's: every conversation, or those of one bot, archived ones too.
    Owner(Option<&'a AgentId>),
    /// A bot's: the conversation it is in and what it may still know of it.
    Within(&'a TaskId),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotChatHit {
    pub chat: TaskId,
    pub agent_id: AgentId,
    pub seq: i64,
    pub kind: BotEntryKind,
    pub archived: bool,
    pub created_at: i64,
    pub snippet: String,
}

/// What ending a conversation's work closed. Nobody was woken.
#[derive(Debug, Clone, Default)]
pub struct EndedWork {
    /// Still going: the caller cancels them. Whatever they still write is only their cost.
    pub runs: Vec<RunId>,
    pub approvals: Vec<Approval>,
    pub inbox: Vec<InboxItem>,
    pub cards: Vec<UiBlockId>,
    /// Tasks that no longer wait for one of the requests.
    pub tasks: Vec<Task>,
}

impl EndedWork {
    pub(super) fn add(&mut self, other: Self) {
        self.runs.extend(other.runs);
        self.approvals.extend(other.approvals);
        self.inbox.extend(other.inbox);
        self.cards.extend(other.cards);
        self.keep_tasks(other.tasks);
    }

    /// A task can change twice with one end. Only what it is in the end is told.
    pub(super) fn keep_tasks(&mut self, tasks: impl IntoIterator<Item = Task>) {
        for task in tasks {
            self.tasks.retain(|known| known.id != task.id);
            self.tasks.push(task);
        }
    }
}

/// What a run may be told about a task.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sight {
    All,
    /// The task belongs to another conversation: its number, its state and who has it.
    State,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Reconciled {
    pub chats: usize,
    pub entries: usize,
}

pub(super) fn chat_from_row(row: &Row<'_>) -> rusqlite::Result<BotChat> {
    let source: Option<TaskId> = get_opt_id(row, "source_chat_id")?;
    Ok(BotChat {
        adapter_override: row
            .get::<_, Option<String>>("adapter_override")?
            .map(|name| {
                zerohead_core::parse_enum(&name)
                    .ok_or_else(|| crate::db::bad_value("adapter_override", &name))
            })
            .transpose()?,
        answer_only: row.get("answer_only")?,
        task_id: get_id(row, "task_id")?,
        agent_id: get_id(row, "agent_id")?,
        is_main: row.get("is_main")?,
        main_task_id: get_opt_id(row, "main_task_id")?,
        context_source: get_enum(row, "context_source")?,
        context_text: row.get("context_text")?,
        source: match source {
            Some(chat) => Some(BotChatPlace {
                chat,
                generation: row.get("source_generation")?,
                through_seq: row.get("source_through_seq")?,
            }),
            None => None,
        },
        title_source: get_enum(row, "title_source")?,
        archived_at: row.get("archived_at")?,
        deleted_at: row.get("deleted_at")?,
        last_seq: row.get("last_seq")?,
        last_read_seq: row.get("last_read_seq")?,
        delivered_seq: row.get("delivered_seq")?,
        context_from_seq: row.get("context_from_seq")?,
        summary: row.get("summary")?,
        summary_through_seq: row.get("summary_through_seq")?,
        generation: row.get("generation")?,
        epoch: row.get("epoch")?,
        started_by_run_id: get_opt_id(row, "started_by_run_id")?,
        brief: row.get("brief")?,
        created_at: row.get("created_at")?,
    })
}

pub(super) fn entry_from_row(row: &Row<'_>) -> rusqlite::Result<BotChatEntry> {
    let kind: Option<String> = row.get("ref_type")?;
    let id: Option<String> = row.get("ref_id")?;
    Ok(BotChatEntry {
        chat: get_id(row, "chat_task_id")?,
        seq: row.get("seq")?,
        generation: row.get("generation")?,
        kind: get_enum(row, "kind")?,
        points_to: kind.zip(id).map(|(kind, id)| BotEntryRef::read(kind, id)),
        text: row.get("text")?,
        source_chat: get_opt_id(row, "source_chat_id")?,
        run_id: get_opt_id(row, "run_id")?,
        reply_to_seq: row.get("reply_to_seq")?,
        low_trust: row.get("low_trust")?,
        starred: row.get("starred")?,
        created_at: row.get("created_at")?,
    })
}

pub(super) fn chat_opt(conn: &Connection, chat: &TaskId) -> Result<Option<BotChat>> {
    Ok(conn
        .query_row(
            "SELECT * FROM bot_chats WHERE task_id = ?1",
            [chat.as_str()],
            chat_from_row,
        )
        .optional()?)
}

pub(super) fn chat_in(conn: &Connection, chat: &TaskId) -> Result<BotChat> {
    chat_opt(conn, chat)?
        .filter(|chat| chat.deleted_at.is_none())
        .ok_or_else(|| StoreError::NotFound(format!("chat {chat}")))
}

pub(super) fn thread_in(conn: &Connection, thread: &TaskId) -> Result<BotChat> {
    let chat = chat_in(conn, thread)?;
    if chat.is_main {
        return Err(StoreError::Invalid(
            "A bot's main chat is permanent.".into(),
        ));
    }
    Ok(chat)
}

pub(super) fn main_in(conn: &Connection, agent: &AgentId) -> Result<Option<BotChat>> {
    Ok(conn
        .query_row(
            "SELECT * FROM bot_chats WHERE agent_id = ?1 AND is_main = 1",
            [agent.as_str()],
            chat_from_row,
        )
        .optional()?)
}

/// The owner's own script or web service. It takes tasks and does not talk.
pub(super) fn is_program(adapter: zerohead_core::AdapterKind) -> bool {
    matches!(
        adapter,
        zerohead_core::AdapterKind::Http | zerohead_core::AdapterKind::Process
    )
}

/// Why nothing can be written to an agent's chats. They can still be read.
pub(super) fn closed_for(conn: &Connection, agent: &AgentId) -> Result<Option<ChatClosed>> {
    let agent = super::teams::read_agent(conn, agent)?;
    Ok(
        if agent.archived_at.is_some() || agent.deleted_at.is_some() {
            Some(ChatClosed::Archived)
        } else if is_program(agent.adapter) {
            Some(ChatClosed::Program)
        } else if agent.trust == zerohead_core::AgentTrust::Low
            && super::company_settings(conn)?.low_trust_requires_sandbox
        {
            Some(ChatClosed::Sandbox)
        } else {
            None
        },
    )
}

/// A bot that can hold a conversation: it exists, is not archived, and is not the owner's own
/// script or web service.
pub(super) fn talking_agent(conn: &Connection, agent: &AgentId) -> Result<()> {
    let agent = super::get_working_agent_in(conn, agent)?;
    if is_program(agent.adapter) {
        return Err(StoreError::Invalid(format!(
            "{} is a program. It takes tasks and does not chat.",
            agent.name
        )));
    }
    Ok(())
}

/// Makes a conversation. The migration's trigger adds its row, as for every other chat.
fn insert_chat(conn: &Connection, agent: &AgentId, title: &str, now: i64) -> Result<TaskId> {
    let id = TaskId::new();
    conn.execute(
        "INSERT INTO tasks (id, number, title, status, kind, priority, assignee_agent_id,
             created_by, created_at, updated_at, last_message_at)
         VALUES (?1, (SELECT COALESCE(MAX(number), 0) + 1 FROM tasks), ?2, ?3, ?4, ?5, ?6, ?7,
             ?8, ?8, ?8)",
        params![
            id.as_str(),
            title,
            enum_str(&TaskStatus::InProgress),
            enum_str(&TaskKind::Chat),
            enum_str(&TaskPriority::Medium),
            agent.as_str(),
            Actor::User.to_string(),
            now,
        ],
    )?;
    insert_activity(
        conn,
        &Actor::User,
        "task.created",
        "task",
        id.as_str(),
        json!({"title": title, "assignee_agent_id": agent, "kind": "chat"}),
        now,
    )?;
    Ok(id)
}

fn open_main_in(tx: &Transaction<'_>, agent: &AgentId, now: i64) -> Result<BotChat> {
    if let Some(main) = main_in(tx, agent)? {
        return Ok(main);
    }
    talking_agent(tx, agent)?;
    let name: String = tx.query_row(
        "SELECT name FROM agents WHERE id = ?1",
        [agent.as_str()],
        |row| row.get(0),
    )?;
    let id = insert_chat(tx, agent, &name, now)?;
    chat_in(tx, &id)
}

/// An empty thread that starts from nothing. It wakes nobody.
pub(super) fn empty_thread_in(
    tx: &Transaction<'_>,
    agent: &AgentId,
    title: Option<&str>,
    now: i64,
) -> Result<TaskId> {
    talking_agent(tx, agent)?;
    open_main_in(tx, agent, now)?;
    let title = title.map(str::trim).filter(|title| !title.is_empty());
    let shown: String = title
        .unwrap_or(super::assistants::NEW_THREAD)
        .chars()
        .take(MAX_TITLE_CHARS)
        .collect();
    let thread = insert_chat(tx, agent, &shown, now)?;
    if title.is_some() {
        named_by_owner(tx, &thread)?;
    }
    Ok(thread)
}

/// Names a thread that has no name yet after the first message of the owner.
pub(super) fn name_after_first(
    tx: &Transaction<'_>,
    chat: &BotChat,
    body: &str,
    now: i64,
) -> Result<()> {
    tx.execute(
        "UPDATE tasks SET title = ?2, updated_at = ?3 WHERE id = ?1 AND EXISTS
             (SELECT 1 FROM bot_chats WHERE task_id = ?1 AND is_main = 0 AND title_source = 'auto')
         AND NOT EXISTS (SELECT 1 FROM bot_chat_entries WHERE chat_task_id = ?1 AND kind = 'owner')",
        params![
            chat.task_id.as_str(),
            super::assistants::derive_chat_title(body),
            now
        ],
    )?;
    Ok(())
}

/// Adds an entry that no other row makes by itself. Its number is taken in the same transaction.
pub(super) fn append_in(
    tx: &Transaction<'_>,
    chat: &TaskId,
    new: &NewEntry<'_>,
    now: i64,
) -> Result<i64> {
    let seq: i64 = tx
        .query_row(
            "UPDATE bot_chats SET last_seq = last_seq + 1
             WHERE task_id = ?1 AND deleted_at IS NULL RETURNING last_seq",
            [chat.as_str()],
            |row| row.get(0),
        )
        .optional()?
        .ok_or_else(|| StoreError::NotFound(format!("chat {chat}")))?;
    let parts = new.points_to.as_ref().map(BotEntryRef::parts);
    tx.execute(
        "INSERT INTO bot_chat_entries (chat_task_id, seq, generation, kind, ref_type, ref_id, text,
             source_chat_id, run_id, low_trust, created_at)
         SELECT task_id, ?2, generation, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10
         FROM bot_chats WHERE task_id = ?1",
        params![
            chat.as_str(),
            seq,
            enum_str(&new.kind),
            parts.map(|p| p.0),
            parts.map(|p| p.1),
            new.text,
            new.source_chat.map(TaskId::as_str),
            new.run_id.map(RunId::as_str),
            new.low_trust,
            now,
        ],
    )?;
    Ok(seq)
}

/// Whether the conversation of this run was ended (stopped, archived or deleted) since it began, or
/// its own work was (`end_task_in`), which can belong to no conversation.
pub(super) fn was_ended(conn: &Connection, run: &RunId) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM runs r LEFT JOIN bot_chats c ON c.task_id = r.origin_chat_id
             WHERE r.id = ?1 AND (r.origin_chat_epoch = 0 OR r.origin_chat_epoch != c.epoch))",
        [run.as_str()],
        |row| row.get(0),
    )?)
}

/// Refuses what a run still asks for after its conversation was ended. Nobody could answer it,
/// because an answer would have to start the work again.
pub(super) fn refuse_ended(conn: &Connection, run: &RunId) -> Result<()> {
    if was_ended(conn, run)? {
        return Err(StoreError::Conflict(
            "This conversation was stopped, so nothing new starts from it.".into(),
        ));
    }
    Ok(())
}

/// Whether a failed run must not be tried again: its conversation was ended, or was told to start
/// fresh, so its cause can no longer be admitted.
pub(super) fn was_left_behind(conn: &Connection, run: &RunId) -> Result<bool> {
    Ok(was_ended(conn, run)?
        || conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM runs r JOIN tasks t ON t.id = r.task_id
                 WHERE r.id = ?1 AND r.origin_chat_id IS NOT NULL AND t.origin_chat_id IS NOT NULL
                   AND (r.origin_chat_id, r.origin_chat_generation)
                       IS NOT (t.origin_chat_id, t.origin_chat_generation))",
            [run.as_str()],
            |row| row.get(0),
        )?)
}

pub(super) fn named_by_owner(conn: &Connection, chat: &TaskId) -> Result<()> {
    conn.execute(
        "UPDATE bot_chats SET title_source = 'owner' WHERE task_id = ?1",
        [chat.as_str()],
    )?;
    Ok(())
}

/// A task the owner made from words of a chat belongs to that conversation, and so does the
/// input that already waits for it.
pub(super) fn adopt_task(conn: &Connection, chat: &TaskId, task: &TaskId) -> Result<()> {
    conn.execute(
        "UPDATE tasks SET (origin_chat_id, origin_chat_generation, origin_chat_epoch) =
             (SELECT task_id, generation, epoch FROM bot_chats WHERE task_id = ?2)
         WHERE id = ?1",
        params![task.as_str(), chat.as_str()],
    )?;
    conn.execute(
        "UPDATE wake_causes SET (origin_chat_id, origin_chat_generation) =
             (SELECT origin_chat_id, origin_chat_generation FROM tasks WHERE id = ?1)
         WHERE state = 'pending' AND wakeup_id IN (SELECT id FROM wakeups WHERE task_id = ?1)",
        [task.as_str()],
    )?;
    Ok(())
}

/// Records which entries of its chat a run was started for. Admission calls it, after the run's
/// causes are stored, and also keeps how far the chat was. An input named `entry` is `<chat>:<seq>`, for entries that point nowhere.
pub(super) fn claim_inputs(tx: &Transaction<'_>, run: &RunId) -> Result<()> {
    for matches in [
        "e.ref_id = i.source_id AND e.ref_type =
             CASE i.source_kind WHEN 'report' THEN 'comment' ELSE i.source_kind END",
        "i.source_kind = 'entry' AND e.seq = CAST(substr(i.source_id, length(r.task_id) + 2) AS INTEGER)
             AND i.source_id = e.chat_task_id || ':' || e.seq",
    ] {
        tx.execute(
            &format!(
                "INSERT OR IGNORE INTO bot_chat_run_inputs
                     (run_id, chat_task_id, seq, root_id, generation)
                 SELECT r.id, e.chat_task_id, e.seq, i.root_id, e.generation
                 FROM runs r JOIN run_causes rc ON rc.run_id = r.id
                 JOIN wake_causes i ON i.id = rc.cause_id
                 JOIN bot_chat_entries e ON e.chat_task_id = r.task_id AND {matches}
                 WHERE r.id = ?1"
            ),
            [run.as_str()],
        )?;
    }
    tx.execute(
        "UPDATE bot_chats AS c SET delivered_seq = max(delivered_seq, coalesce(
             (SELECT max(seq) FROM bot_chat_run_inputs
              WHERE run_id = ?1 AND chat_task_id = c.task_id), 0))
         WHERE task_id = (SELECT task_id FROM runs WHERE id = ?1)",
        [run.as_str()],
    )?;
    tx.execute(
        "UPDATE runs SET chat_through_seq =
             (SELECT last_seq FROM bot_chats WHERE task_id = runs.task_id) WHERE id = ?1",
        [run.as_str()],
    )?;
    Ok(())
}

pub(super) fn digest(parts: &[&str]) -> String {
    let mut hash = Sha256::new();
    for part in parts {
        hash.update((part.len() as u64).to_le_bytes());
        hash.update(part.as_bytes());
    }
    hash.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// The answer an earlier request with this key got. Another request under the same key is refused.
pub(super) fn sent_before(
    conn: &Connection,
    agent: &AgentId,
    key: &str,
    payload: &str,
) -> Result<Option<(TaskId, i64)>> {
    if key.trim().is_empty() || key.len() > MAX_KEY_BYTES {
        return Err(StoreError::Invalid("Missing request key.".into()));
    }
    let found: Option<(String, TaskId, i64)> = conn
        .query_row(
            "SELECT payload, task_id, seq FROM bot_chat_sends WHERE agent_id = ?1 AND key = ?2",
            params![agent.as_str(), key],
            |row| Ok((row.get(0)?, get_id(row, "task_id")?, row.get(2)?)),
        )
        .optional()?;
    match found {
        Some((before, ..)) if before != payload => Err(StoreError::Conflict(
            "This request key was already used for something else.".into(),
        )),
        Some((_, chat, seq)) => Ok(Some((chat, seq))),
        None => Ok(None),
    }
}

pub(super) fn remember_send(
    conn: &Connection,
    agent: &AgentId,
    key: &str,
    payload: &str,
    (chat, seq): (&TaskId, i64),
    now: i64,
) -> Result<()> {
    conn.execute(
        "INSERT INTO bot_chat_sends (agent_id, key, payload, task_id, seq, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![agent.as_str(), key, payload, chat.as_str(), seq, now],
    )?;
    Ok(())
}

fn check_generation(chat: &BotChat, expected: i64) -> Result<()> {
    if chat.generation != expected {
        return Err(StoreError::Conflict(
            "This chat started fresh in the meantime. Look at it again.".into(),
        ));
    }
    Ok(())
}

/// A chat whose send could be written, or the place an earlier send with the same key has.
fn check_send_in(conn: &Connection, send: &ChatSend<'_>) -> Result<(BotChat, Option<i64>)> {
    let chat = chat_in(conn, send.chat)?;
    if let Some((_, seq)) = sent_before(conn, &chat.agent_id, send.key, &send.payload())? {
        let kind: String = conn.query_row(
            "SELECT kind FROM bot_chat_entries WHERE chat_task_id = ?1 AND seq = ?2",
            params![send.chat.as_str(), seq],
            |row| row.get(0),
        )?;
        if kind == enum_str(&BotEntryKind::TakenBack) {
            return Err(StoreError::Conflict("This message was taken back.".into()));
        }
        return Ok((chat, Some(seq)));
    }
    check_generation(&chat, send.generation)?;
    if send.body.trim().is_empty() && send.upload_ids.is_empty() {
        return Err(StoreError::Invalid(
            "A message needs some text or a file.".into(),
        ));
    }
    let chars = send.body.chars().count();
    if chars > CHAT_MESSAGE_CHARS {
        return Err(StoreError::Invalid(format!(
            "A message has at most {CHAT_MESSAGE_CHARS} characters. This one has {chars}."
        )));
    }
    if let Some(quoted) = send.reply_to_seq {
        let known: bool = conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM bot_chat_entries
                 WHERE chat_task_id = ?1 AND seq = ?2 AND generation = ?3)",
            params![send.chat.as_str(), quoted, chat.generation],
            |row| row.get(0),
        )?;
        if !known {
            return Err(StoreError::Invalid(
                "The message you reply to is not part of this chat any more.".into(),
            ));
        }
    }
    super::assistants::ensure_can_chat(conn, &chat.agent_id)?;
    Ok((chat, None))
}

/// Ends a marker nothing waits behind any more, or points it at the next input.
pub(super) fn settle_marker(tx: &Transaction<'_>, marker: &str, now: i64) -> Result<()> {
    let empty = tx.execute(
        "UPDATE wakeups SET status = 'done', updated_at = ?2 WHERE id = ?1
         AND status = 'pending' AND NOT EXISTS (SELECT 1 FROM wake_causes
             WHERE wakeup_id = ?1 AND state = 'pending')",
        params![marker, now],
    )?;
    if empty == 0 {
        super::wakeups::project(tx, marker)?;
    }
    Ok(())
}

/// Closes the input that asks for a thread's starting summary while no run has it, and forgets
/// that it was asked for. The next message can ask for it again.
pub(super) fn withdraw_start_summary(tx: &Transaction<'_>, thread: &TaskId) -> Result<()> {
    let waiting: Vec<(i64, String)> = {
        let mut statement = tx.prepare(
            "SELECT i.id, i.wakeup_id FROM wake_causes i JOIN wakeups w ON w.id = i.wakeup_id
             WHERE w.task_id = ?1 AND i.state = 'pending' AND i.source_kind = 'starting_summary'",
        )?;
        let rows = statement.query_map([thread.as_str()], |row| Ok((row.get(0)?, row.get(1)?)))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    for (cause, marker) in waiting {
        tx.execute(
            "UPDATE wake_causes SET state = 'cancelled' WHERE id = ?1",
            [cause],
        )?;
        settle_marker(tx, &marker, now_ms())?;
        tx.execute(
            "DELETE FROM chat_summaries WHERE id =
                 (SELECT CAST(source_id AS INTEGER) FROM wake_causes WHERE id = ?1)",
            [cause],
        )?;
    }
    Ok(())
}

/// What a thread whose start is turned off would go back to.
pub(super) fn turned_off_start(conn: &Connection, chat: &BotChat) -> Result<Option<ContextSource>> {
    if chat.is_main || chat.context_source != ContextSource::None {
        return Ok(None);
    }
    let Some(text) = &chat.context_text else {
        return Ok((chat.source.is_some()
            || super::chat_parity::reference(conn, &chat.task_id)?.is_some())
        .then_some(ContextSource::Summary));
    };
    if chat.brief.as_ref() == Some(text) {
        return Ok(Some(ContextSource::Brief));
    }
    let summary: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM chat_summaries WHERE state = 'done' AND text = ?2
             AND (chat_task_id = ?1 OR source_chat_id = ?3))",
        params![
            chat.task_id.as_str(),
            text,
            chat.source.as_ref().map(|place| place.chat.as_str())
        ],
        |row| row.get(0),
    )?;
    Ok(Some(if summary {
        ContextSource::Summary
    } else {
        ContextSource::Owner
    }))
}

/// The failed or stopped reply the owner can ask for again: the newest one since Start fresh, with
/// no reply after it and nothing going or waiting in its chat.
pub(super) fn retry_seq(conn: &Connection, chat: &BotChat) -> Result<Option<i64>> {
    let last: Option<(i64, String)> = conn
        .query_row(
            "SELECT seq, kind FROM bot_chat_entries WHERE chat_task_id = ?1 AND generation = ?2
                 AND ref_type = 'run' ORDER BY seq DESC LIMIT 1",
            params![chat.task_id.as_str(), chat.generation],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let Some((seq, _)) = last.filter(|(_, kind)| kind == "failure") else {
        return Ok(None);
    };
    // One that went on as a task is not also done again.
    let busy: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM runs WHERE task_id = ?1 AND status IN ('queued', 'running'))
             OR EXISTS (SELECT 1 FROM wakeups WHERE task_id = ?1 AND status = 'pending')
             OR EXISTS (SELECT 1 FROM handoffs h JOIN bot_chat_entries e ON e.ref_id = h.id
                 WHERE e.chat_task_id = ?1 AND e.seq = ?2)",
        params![chat.task_id.as_str(), seq],
        |row| row.get(0),
    )?;
    Ok((!busy).then_some(seq))
}

fn start_fresh_in(
    tx: &Transaction<'_>,
    chat: &TaskId,
    expected_generation: i64,
    key: &str,
    payload: &str,
    now: i64,
) -> Result<(BotChat, i64, EndedWork)> {
    let view = chat_in(tx, chat)?;
    if let Some((_, seq)) = sent_before(tx, &view.agent_id, key, payload)? {
        return Ok((view, seq, EndedWork::default()));
    }
    check_generation(&view, expected_generation)?;
    let ended = close_waiting(tx, chat, &TALK, "This chat started fresh.", now)?;
    tx.execute(
        "UPDATE bot_chats SET generation = generation + 1, context_source = 'none',
                     context_text = NULL, summary = NULL WHERE task_id = ?1",
        [chat.as_str()],
    )?;
    tx.execute(
        "UPDATE tasks SET origin_chat_generation =
                     (SELECT generation FROM bot_chats WHERE task_id = ?1) WHERE id = ?1",
        [chat.as_str()],
    )?;
    let seq = append_in(
        tx,
        chat,
        &NewEntry {
            kind: BotEntryKind::Reset,
            points_to: None,
            text: None,
            source_chat: None,
            run_id: None,
            low_trust: false,
        },
        now,
    )?;
    tx.execute(
        "UPDATE bot_chats SET context_from_seq = ?2, summary_through_seq = ?2,
                     delivered_seq = ?2, last_read_seq = ?2 WHERE task_id = ?1",
        params![chat.as_str(), seq],
    )?;
    remember_send(tx, &view.agent_id, key, payload, (chat, seq), now)?;
    Ok((chat_in(tx, chat)?, seq, ended))
}

/// Writes what a `/` command answered as a line of the chat, under the key it was sent with.
fn answer_in(
    tx: &Transaction<'_>,
    chat: &BotChat,
    send: &ChatSend<'_>,
    notice: &str,
    now: i64,
) -> Result<SentToChat> {
    let comment = TaskComment {
        id: CommentId::new(),
        task_id: send.chat.clone(),
        author: Actor::System,
        body: notice.to_owned(),
        invocation: send.invocation.cloned(),
        created_at: now,
    };
    tx.execute(
        "INSERT INTO task_comments (id, task_id, author, body, created_at, invocation_json)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            comment.id.as_str(),
            send.chat.as_str(),
            comment.author.to_string(),
            comment.body,
            now,
            super::tasks::serialize_invocation(send.invocation)?,
        ],
    )?;
    let seq: i64 = tx.query_row(
        "SELECT seq FROM bot_chat_entries
                 WHERE chat_task_id = ?1 AND ref_type = 'comment' AND ref_id = ?2",
        params![send.chat.as_str(), comment.id.as_str()],
        |row| row.get(0),
    )?;
    remember_send(
        tx,
        &chat.agent_id,
        send.key,
        &send.payload(),
        (send.chat, seq),
        now,
    )?;
    Ok(SentToChat {
        comment: Some(comment),
        ..SentToChat::line(seq)
    })
}

/// What ending work covers. Each is a set of tasks, of runs, of inputs and of approvals, by `?1`.
struct Reach {
    tasks: &'static str,
    runs: &'static str,
    inputs: &'static str,
    approvals: &'static str,
}

/// What the talk itself waits for. Work it started goes on.
const TALK: Reach = Reach {
    tasks: "(SELECT ?1)",
    // A run without a task belongs to the talk.
    runs: "(SELECT id FROM runs WHERE task_id = ?1 OR (origin_chat_id = ?1 AND task_id IS NULL))",
    inputs: "(wakeup_id IN (SELECT id FROM wakeups WHERE task_id = ?1)
        OR origin_chat_id = ?1 AND wakeup_id IN (SELECT id FROM wakeups WHERE task_id IS NULL))",
    approvals: "(task_id = ?1 OR (origin_chat_id = ?1 AND task_id IS NULL))",
};

/// Also every task and run that came from the conversation, at any depth.
const EVERYTHING: Reach = Reach {
    tasks: "(SELECT id FROM tasks WHERE id = ?1 OR origin_chat_id = ?1)",
    runs: "(SELECT id FROM runs WHERE task_id = ?1 OR origin_chat_id = ?1)",
    inputs: "(origin_chat_id = ?1 OR wakeup_id IN (SELECT id FROM wakeups WHERE task_id = ?1))",
    approvals: "(task_id IN (SELECT id FROM tasks WHERE id = ?1 OR origin_chat_id = ?1)
        OR origin_chat_id = ?1)",
};

/// One task of a conversation with every task its runs made and every task under it.
macro_rules! below {
    () => {
        "(WITH RECURSIVE below(id) AS (SELECT ?1 UNION SELECT t.id FROM below b JOIN tasks t
              ON t.parent_task_id = b.id OR t.id IN (SELECT c.task_id FROM task_causes c
                  JOIN runs r ON r.id = c.source_run_id WHERE r.task_id = b.id)
              WHERE t.kind NOT IN ('chat', 'personal')
                AND t.origin_chat_id IS (SELECT origin_chat_id FROM tasks WHERE id = ?1))
          SELECT id FROM below)"
    };
}
pub(super) const BELOW: &str = below!();
const ONE_TASK: Reach = Reach {
    tasks: BELOW,
    runs: concat!("(SELECT id FROM runs WHERE task_id IN ", below!(), ")"),
    // A request to hire, and the input that tells of its decision, have no task. Only their run
    // says where they came from.
    inputs: concat!(
        "(wakeup_id IN (SELECT id FROM wakeups WHERE task_id IN ",
        below!(),
        ") OR (parent_run_id IN (SELECT id FROM runs WHERE task_id IN ",
        below!(),
        ") AND wakeup_id IN (SELECT id FROM wakeups WHERE task_id IS NULL)))"
    ),
    approvals: concat!(
        "(task_id IN ",
        below!(),
        " OR (task_id IS NULL AND run_id IN (SELECT id FROM runs WHERE task_id IN ",
        below!(),
        ")))"
    ),
};

/// Closes what a conversation still waits for and wakes nobody: inputs no run took yet, questions,
/// requests, and permissions that were given and not used.
fn close_waiting(
    tx: &Transaction<'_>,
    of: &TaskId,
    reach: &Reach,
    because: &str,
    now: i64,
) -> Result<EndedWork> {
    let ids = |sql: &str| -> Result<Vec<String>> {
        let mut statement = tx.prepare(sql)?;
        let rows = statement.query_map([of.as_str()], |row| row.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    };

    let Reach {
        tasks: its_tasks,
        runs: its_runs,
        inputs,
        approvals,
    } = reach;
    let its_inputs = format!("state = 'pending' AND {inputs}");
    let markers = ids(&format!(
        "SELECT DISTINCT wakeup_id FROM wake_causes WHERE {its_inputs}"
    ))?;
    let roots = ids(&format!(
        "SELECT DISTINCT root_id FROM wake_causes WHERE {its_inputs} AND root_id IS NOT NULL"
    ))?;
    tx.execute(
        &format!("UPDATE wake_causes SET state = 'cancelled' WHERE {its_inputs}"),
        [of.as_str()],
    )?;
    for marker in markers {
        // Another conversation's input can share the marker, and it still waits.
        settle_marker(tx, &marker, now)?;
    }
    let mut ended = EndedWork::default();
    for root in roots {
        // Nothing is left that Continue could let through. The next input is checked again.
        let released = tx.execute(
            "UPDATE roots SET held = 0, revision = revision + 1 WHERE id = ?1 AND held = 1
             AND NOT EXISTS (SELECT 1 FROM wake_causes WHERE root_id = ?1 AND state = 'pending')",
            [&root],
        )?;
        if released == 1 {
            ended.inbox.extend(super::inbox::close_by_cause(
                tx,
                &format!("run_limit:{root}"),
                now,
            )?);
        }
    }

    let its_approvals = format!("kind != 'tracker_write' AND {approvals}");
    // Decisions first, so the ones made below are still told to a later run.
    tx.execute(
        &format!(
            "UPDATE approvals SET included_in_run_id = run_id, updated_at = ?2
             WHERE status != 'pending' AND included_in_run_id IS NULL AND {its_approvals}"
        ),
        params![of.as_str(), now],
    )?;
    let unused = ids(&format!(
        "SELECT id FROM approvals WHERE status = 'approved' AND used_at IS NULL
         AND external IS NOT NULL AND {its_approvals} ORDER BY id"
    ))?;
    for id in unused {
        tx.execute(
            "UPDATE approvals SET status = 'rejected', used_at = ?2, reason = ?3, updated_at = ?2
             WHERE id = ?1",
            params![id, now, because],
        )?;
        insert_activity(
            tx,
            &Actor::System,
            "approval.withdrawn",
            "approval",
            &id,
            json!({"reason": because}),
            now,
        )?;
        ended.approvals.push(tx.query_row(
            "SELECT * FROM approvals WHERE id = ?1",
            [&id],
            approval_from_row,
        )?);
    }
    let pending: Vec<Approval> = {
        let mut statement = tx.prepare(&format!(
            "SELECT * FROM approvals WHERE status = 'pending' AND {its_approvals} ORDER BY id"
        ))?;
        let rows = statement.query_map([of.as_str()], approval_from_row)?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    let (retired, unblocked) = retire_in(tx, &pending, because, now)?;
    for approval in &retired {
        let mut items = tx.prepare_cached("SELECT * FROM inbox_items WHERE approval_id = ?1")?;
        let items = items.query_map([approval.id.as_str()], super::inbox::inbox_item_from_row)?;
        ended
            .inbox
            .extend(items.collect::<rusqlite::Result<Vec<_>>>()?);
    }
    ended.approvals.extend(retired);
    for task in unblocked {
        ended.tasks.push(get_task(tx, &task)?);
    }

    // A decision card with a question goes with its question (`expire_inbox_ui_block`).
    ended.cards = ids(&format!(
        "SELECT id FROM ui_blocks WHERE status = 'active' AND claimed = 0
         AND kind IN ('decision_card', 'action_proposal')
         AND (coalesce(assistant_thread_id, task_id) IN {its_tasks} OR run_id IN {its_runs})"
    ))?
    .into_iter()
    .map(UiBlockId::from)
    .collect();
    for card in &ended.cards {
        tx.execute(
            "UPDATE ui_blocks SET status = 'expired', resolved_at = ?2 WHERE id = ?1",
            params![card.as_str(), now],
        )?;
    }
    let questions = ids(&format!(
        "SELECT id FROM inbox_items WHERE done_at IS NULL
         AND kind IN ('question', 'action_needed', 'decision')
         AND (task_id IN {its_tasks} OR (task_id IS NULL AND run_id IN {its_runs}))"
    ))?;
    for id in questions {
        ended
            .inbox
            .push(super::inbox::close_item(tx, &id.into(), now)?);
    }
    tx.execute(
        &format!(
            "UPDATE agent_reports SET answered_at = ?2, updated_at = ?2
             WHERE answered_at IS NULL
               AND (source_task_id IN {its_tasks} OR source_run_id IN {its_runs})"
        ),
        params![of.as_str(), now],
    )?;
    ended.runs = ids(&format!(
        "SELECT id FROM runs WHERE status IN ('queued', 'running') AND id IN {its_runs} ORDER BY id"
    ))?
    .into_iter()
    .map(RunId::from)
    .collect();
    Ok(ended)
}

/// Why a conversation's work is ended.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum End<'a> {
    /// It was stopped. A result that is there already still waits for the owner.
    Stop,
    /// It was archived or deleted. Nobody waits for its results any more.
    Close(&'a str),
    /// Its bot was archived. As closed, but its tasks stay for somebody else to do.
    AgentGone(&'a str),
}

/// Ends the current epoch: nothing that came from this conversation goes on by itself, and a run
/// that is still going leaves only its cost. `tell` leaves a line in the conversation that waited
/// for its work.
pub(super) fn end_epoch_in(
    tx: &Transaction<'_>,
    chat: &TaskId,
    end: End<'_>,
    tell: bool,
    now: i64,
) -> Result<EndedWork> {
    let thread = !chat_in(tx, chat)?.is_main;
    let because = match end {
        End::Close(because) | End::AgentGone(because) => because,
        End::Stop if thread => "This thread was stopped.",
        End::Stop => "This conversation was stopped.",
    };
    let mut ended = close_waiting(tx, chat, &EVERYTHING, because, now)?;
    tx.execute(
        "UPDATE bot_chats SET epoch = epoch + 1 WHERE task_id = ?1",
        [chat.as_str()],
    )?;
    // The chat itself can be written in again. Tasks it made stay marked as ended.
    tx.execute(
        "UPDATE tasks SET origin_chat_epoch = (SELECT epoch FROM bot_chats WHERE task_id = ?1)
         WHERE id = ?1",
        [chat.as_str()],
    )?;
    let closed = super::handoffs::end_of_chat(tx, chat, end, because, tell, now)?;
    ended.keep_tasks(closed);
    Ok(ended)
}

/// Ends one piece of work and everything below it, and leaves the conversation it belongs to as it
/// is. An epoch counts from 1, so with 0 a late run is known to have been ended.
pub(super) fn end_task_in(
    tx: &Transaction<'_>,
    task: &TaskId,
    because: &str,
    now: i64,
) -> Result<EndedWork> {
    let ended = close_waiting(tx, task, &ONE_TASK, because, now)?;
    tx.execute(
        &format!(
            "UPDATE runs SET origin_chat_epoch = 0
             WHERE status IN ('queued', 'running') AND id IN {}",
            ONE_TASK.runs
        ),
        [task.as_str()],
    )?;
    tx.execute(
        &format!(
            "UPDATE tasks SET origin_chat_epoch = 0 WHERE id IN {}",
            ONE_TASK.tasks
        ),
        [task.as_str()],
    )?;
    Ok(ended)
}

/// Ends every conversation of an agent that is archived.
pub(super) fn end_all_of(
    tx: &Transaction<'_>,
    agent: &AgentId,
    because: &str,
    now: i64,
) -> Result<EndedWork> {
    let mut ended = EndedWork::default();
    if !super::run_lanes::chats_on(tx)? {
        return Ok(ended);
    }
    let chats: Vec<TaskId> = {
        let mut statement = tx.prepare(
            "SELECT task_id FROM bot_chats WHERE agent_id = ?1 AND deleted_at IS NULL
             ORDER BY task_id",
        )?;
        let rows = statement.query_map([agent.as_str()], |row| get_id(row, "task_id"))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    for chat in chats {
        ended.add(end_epoch_in(
            tx,
            &chat,
            End::AgentGone(because),
            false,
            now,
        )?);
    }
    Ok(ended)
}

/// Changes the status of a thread, or of work that is stopped, and wakes nobody.
pub(super) fn set_thread_status(
    tx: &Transaction<'_>,
    thread: &TaskId,
    status: TaskStatus,
    actor: &Actor,
    now: i64,
) -> Result<Task> {
    let before = get_task(tx, thread)?;
    tx.execute(
        "UPDATE tasks SET status = ?2, status_version = status_version + 1, updated_at = ?3
         WHERE id = ?1 AND status != ?2",
        params![thread.as_str(), enum_str(&status), now],
    )?;
    let after = get_task(tx, thread)?;
    if before.status != after.status {
        insert_activity(
            tx,
            actor,
            "task.updated",
            "task",
            thread.as_str(),
            json!({"status": {"from": before.status, "to": after.status}}),
            now,
        )?;
        super::inbox::sync_task_inbox(tx, Some(&before), &after, actor, now)?;
    }
    Ok(after)
}

fn record_capture_in(
    tx: &Transaction<'_>,
    chat: &TaskId,
    message: &CommentId,
    note: &str,
    now: i64,
) -> Result<()> {
    let added = tx.execute(
        "INSERT OR IGNORE INTO bot_chat_captures
             (chat_task_id, seq, root_id, note_path, created_at)
         SELECT e.chat_task_id, e.seq, i.root_id, ?3, ?4 FROM bot_chat_entries e
         JOIN wake_causes i ON i.source_kind = 'comment' AND i.source_id = e.ref_id
         WHERE e.chat_task_id = ?1 AND e.ref_type = 'comment' AND e.ref_id = ?2
           AND i.root_id IS NOT NULL ORDER BY i.id LIMIT 1",
        params![chat.as_str(), message.as_str(), note, now],
    )?;
    if added == 0 {
        return Err(StoreError::NotFound(format!("message {message}")));
    }
    Ok(())
}

/// An answer that got a start of its own still answers the same question. When that question came
/// from a captured note, what follows from the answer comes from the note too, or an outside write
/// would no longer be checked against it.
pub(super) fn keep_capture(
    tx: &Transaction<'_>,
    chat: &TaskId,
    answer: &CommentId,
    root: Option<&str>,
    now: i64,
) -> Result<()> {
    let note: Option<String> = tx
        .query_row(
            "SELECT note_path FROM bot_chat_captures WHERE chat_task_id = ?1 AND root_id = ?2
             ORDER BY seq DESC LIMIT 1",
            params![chat.as_str(), root],
            |row| row.get(0),
        )
        .optional()?;
    match note {
        Some(note) => record_capture_in(tx, chat, answer, &note, now),
        None => Ok(()),
    }
}

/// The words around the first match, on one line.
fn snippet(text: &str, word: &str) -> String {
    let line: Vec<char> = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .collect();
    // Lower case can change the length of a word, so the place is searched in characters.
    let at = (0..line.len())
        .find(|&at| {
            let mut rest = line[at..].iter().flat_map(|c| c.to_lowercase());
            word.chars().all(|c| rest.next() == Some(c))
        })
        .unwrap_or(0);
    let from = at.saturating_sub(SNIPPET_BEFORE);
    let to = (from + SNIPPET_CHARS).min(line.len());
    let mut out: String = line[from..to].iter().collect();
    if from > 0 {
        out.insert(0, '…');
    }
    if to < line.len() {
        out.push('…');
    }
    out
}

/// Makes a thread, for [`CompanyDb::make_thread`] and for work that starts with one.
pub(super) fn make_thread_in(
    tx: &Transaction<'_>,
    new: &NewThread<'_>,
    now: i64,
) -> Result<BotChat> {
    let title = new.title.map(str::trim).filter(|title| !title.is_empty());
    let payload = match &new.start {
        ThreadStart::Summary { through_seq } => {
            digest(&["summary", title.unwrap_or(""), &format!("{through_seq:?}")])
        }
        ThreadStart::Reference { key, .. } => digest(&["reference", title.unwrap_or(""), key]),
        ThreadStart::Without => digest(&["without", title.unwrap_or("")]),
        ThreadStart::Brief { run, brief } => {
            digest(&["brief", title.unwrap_or(""), run.as_str(), brief])
        }
    };
    if let Some(key) = new.key
        && let Some((chat, _)) = sent_before(tx, new.agent_id, key, &payload)?
    {
        return chat_in(tx, &chat);
    }
    talking_agent(tx, new.agent_id)?;
    let main = open_main_in(tx, new.agent_id, now)?;
    if let ThreadStart::Brief { run, .. } = &new.start {
        let from_main: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM runs WHERE id = ?1 AND agent_id = ?2
                 AND task_id = ?3)",
            params![run.as_str(), new.agent_id.as_str(), main.task_id.as_str()],
            |row| row.get(0),
        )?;
        if !from_main || was_ended(tx, run)? {
            return Err(StoreError::Conflict(
                "Only a bot's main chat can start its threads.".into(),
            ));
        }
    }
    let shown: String = title
        .unwrap_or("New thread")
        .chars()
        .take(MAX_TITLE_CHARS)
        .collect();
    let thread = insert_chat(tx, new.agent_id, &shown, now)?;
    let named = match (&new.start, title) {
        (_, None) => TitleSource::Auto,
        (ThreadStart::Brief { .. }, _) => TitleSource::Bot,
        _ => TitleSource::Owner,
    };
    let through = match &new.start {
        ThreadStart::Summary { through_seq } => {
            let through = through_seq.unwrap_or(main.last_seq);
            if through < 0 || through > main.last_seq {
                return Err(StoreError::Invalid(
                    "There is no such message in the main chat.".into(),
                ));
            }
            Some(through)
        }
        _ => None,
    };
    let source = match &new.start {
        ThreadStart::Summary { .. } | ThreadStart::Reference { .. } => ContextSource::Summary,
        ThreadStart::Without => ContextSource::None,
        ThreadStart::Brief { .. } => ContextSource::Brief,
    };
    let (run, brief) = match &new.start {
        ThreadStart::Brief { run, brief } => (Some(run.as_str()), Some(*brief)),
        _ => (None, None),
    };
    // An old message has the generation it was written in, so a thread that starts there
    // is not mixed with what the bot was told to forget.
    tx.execute(
        "UPDATE bot_chats SET title_source = ?2, context_source = ?3, context_text = ?4,
             brief = ?4, started_by_run_id = ?5,
             source_chat_id = CASE WHEN ?6 IS NOT NULL THEN ?7 END,
             source_through_seq = ?6,
             source_generation = CASE WHEN ?6 IS NOT NULL THEN coalesce(
                 (SELECT generation FROM bot_chat_entries
                  WHERE chat_task_id = ?7 AND seq = ?6), ?8) END
         WHERE task_id = ?1",
        params![
            thread.as_str(),
            enum_str(&named),
            enum_str(&source),
            brief,
            run,
            through,
            main.task_id.as_str(),
            main.generation,
        ],
    )?;
    if let ThreadStart::Reference { words, .. } = new.start {
        if words.trim().is_empty() {
            return Err(StoreError::Invalid(
                "There are no messages to summarise.".into(),
            ));
        }
        tx.execute(
            "UPDATE bot_chats SET starting_words = ?2 WHERE task_id = ?1",
            params![thread.as_str(), words],
        )?;
    }
    if let Some(key) = new.key {
        remember_send(tx, new.agent_id, key, &payload, (&thread, 0), now)?;
    }
    chat_in(tx, &thread)
}

const ARCHIVED: End<'static> = End::Close("This thread was archived.");

/// Ends everything a conversation started, and leaves a line for the reply that is cut off.
pub(super) fn stop_in(
    tx: &Transaction<'_>,
    chat: &TaskId,
    tell: bool,
    now: i64,
) -> Result<EndedWork> {
    let ended = end_epoch_in(tx, chat, End::Stop, tell, now)?;
    for run in &ended.runs {
        // Its late end does not make this line any more.
        let trust = tx
            .query_row(
                "SELECT a.trust = 'low' FROM runs r JOIN agents a ON a.id = r.agent_id
             WHERE r.id = ?1 AND r.task_id = ?2 AND r.purpose IS NOT 'summary'",
                params![run.as_str(), chat.as_str()],
                |row| row.get::<_, bool>(0),
            )
            .optional()?;
        if let Some(low_trust) = trust {
            append_in(
                tx,
                chat,
                &NewEntry {
                    points_to: Some(BotEntryRef::Run(run.clone())),
                    run_id: Some(run),
                    low_trust,
                    ..NewEntry::of(BotEntryKind::Failure)
                },
                now,
            )?;
        }
    }
    Ok(ended)
}

/// The card in the main chat says whether the thread is archived.
fn tell_main(tx: &Transaction<'_>, thread: &TaskId) -> Result<()> {
    match chat_in(tx, thread)?.main_task_id {
        Some(main) => super::handoffs::changed(tx, &main),
        None => Ok(()),
    }
}

/// Ends a thread's work and takes it off the list.
pub(super) fn archive_in(
    tx: &Transaction<'_>,
    thread: &TaskId,
    actor: &Actor,
    tell: bool,
    now: i64,
) -> Result<(Task, EndedWork)> {
    let ended = end_epoch_in(tx, thread, ARCHIVED, tell, now)?;
    let task = set_thread_status(tx, thread, TaskStatus::Done, actor, now)?;
    tell_main(tx, thread)?;
    Ok((task, ended))
}

pub(super) fn rename_in(
    tx: &Transaction<'_>,
    thread: &TaskId,
    title: &str,
    by: TitleSource,
    now: i64,
) -> Result<Task> {
    let title = title.trim();
    if title.is_empty() || title.chars().count() > MAX_TITLE_CHARS {
        return Err(StoreError::Invalid(format!(
            "A name has 1 to {MAX_TITLE_CHARS} characters."
        )));
    }
    tx.execute(
        "UPDATE tasks SET title = ?2, updated_at = ?3 WHERE id = ?1",
        params![thread.as_str(), title, now],
    )?;
    tx.execute(
        "UPDATE bot_chats SET title_source = ?2 WHERE task_id = ?1",
        params![thread.as_str(), enum_str(&by)],
    )?;
    get_task(tx, thread)
}

impl CompanyDb {
    pub(super) fn chat_tx<T>(
        &self,
        work: impl FnOnce(&Transaction<'_>, i64) -> Result<T>,
    ) -> Result<T> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let done = work(&tx, now_ms())?;
        tx.commit()?;
        Ok(done)
    }

    /// Whether chats are switched on in this company. Until then an assistant's chats are all
    /// alike, and none of them is a thread to its runs.
    pub fn bot_chats_on(&self) -> Result<bool> {
        super::run_lanes::chats_on(&self.conn())
    }

    /// Adds every chat and entry that is missing, and until chats are switched on also chooses
    /// each bot's main chat again. It can run any number of times. With `switch_on` it does so a
    /// last time, marks everything there as read, as given to the model and as not to be
    /// summarised, and switches on. Old talk must not start runs.
    pub fn reconcile_bot_chats(&self, switch_on: bool) -> Result<Reconciled> {
        self.chat_tx(|tx, _| {
            let count = |table: &str| -> Result<i64> {
                Ok(
                    tx.query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
                        row.get(0)
                    })?,
                )
            };
            let (chats, entries) = (count("bot_chats")?, count("bot_chat_entries")?);
            tx.execute_batch(fill())?;
            if switch_on {
                tx.execute_batch(
                    "UPDATE bot_chats SET last_read_seq = last_seq, delivered_seq = last_seq,
                         summary_through_seq = last_seq
                     WHERE (SELECT bot_chats_on FROM company_settings WHERE id = 1) = 0;
                     UPDATE company_settings SET bot_chats_on = 1 WHERE id = 1;",
                )?;
            }
            Ok(Reconciled {
                chats: usize::try_from(count("bot_chats")? - chats).unwrap_or_default(),
                entries: usize::try_from(count("bot_chat_entries")? - entries).unwrap_or_default(),
            })
        })
    }

    pub fn bot_chat(&self, chat: &TaskId) -> Result<BotChat> {
        chat_in(&self.conn(), chat)
    }

    /// The bot's main chat, if it has one. Looking makes none.
    pub fn main_chat(&self, agent: &AgentId) -> Result<Option<BotChat>> {
        main_in(&self.conn(), agent)
    }

    /// The bot's conversations, its main chat first and then the newest.
    pub fn bot_chats(&self, agent: &AgentId) -> Result<Vec<BotChat>> {
        let conn = self.conn();
        let mut statement = conn.prepare(
            "SELECT c.* FROM bot_chats c JOIN tasks t ON t.id = c.task_id
             WHERE c.agent_id = ?1 AND c.deleted_at IS NULL
             ORDER BY c.is_main DESC, coalesce(t.last_message_at, t.updated_at) DESC, t.id DESC",
        )?;
        let chats = statement.query_map([agent.as_str()], chat_from_row)?;
        Ok(chats.collect::<rusqlite::Result<_>>()?)
    }

    /// Opens the bot's main chat and makes it when there is none. It wakes nobody.
    pub fn open_main_chat(&self, agent: &AgentId) -> Result<BotChat> {
        self.chat_tx(|tx, now| open_main_in(tx, agent, now))
    }

    /// Makes a thread under the bot's main chat. Its starting point is fixed now, so nothing said
    /// later in the main chat gets in. It wakes nobody.
    pub fn make_thread(&self, new: &NewThread<'_>) -> Result<BotChat> {
        self.chat_tx(|tx, now| make_thread_in(tx, new, now))
    }

    /// What a send with this key did before, or `None` when it is new and could be written now.
    /// Ask before anything else has an effect: uploads that are placed, or a `/` command.
    pub fn check_send(&self, send: &ChatSend<'_>) -> Result<Option<i64>> {
        check_send_in(&self.conn(), send).map(|(_, before)| before)
    }

    /// Writes the owner's message with its files and wakes the bot, once for each key. Writing in
    /// an archived thread restores it.
    pub fn send_to_chat(&self, send: &ChatSend<'_>) -> Result<SentToChat> {
        self.chat_tx(|tx, now| {
            let (chat, before) = check_send_in(tx, send)?;
            if let Some(seq) = before {
                return Ok(SentToChat::before(seq));
            }
            let (task, comment) = super::assistants::owner_message_in(
                tx,
                send.chat,
                send.body,
                send.invocation,
                None,
                now,
            )?;
            let attachments = insert_owner_uploads(tx, send.uploads, send.chat, Some(&comment.id))?;
            let seq: i64 = tx.query_row(
                "UPDATE bot_chat_entries SET reply_to_seq = ?3 WHERE chat_task_id = ?1
                 AND ref_type = 'comment' AND ref_id = ?2 RETURNING seq",
                params![send.chat.as_str(), comment.id.as_str(), send.reply_to_seq],
                |row| row.get(0),
            )?;
            remember_send(
                tx,
                &chat.agent_id,
                send.key,
                &send.payload(),
                (send.chat, seq),
                now,
            )?;
            Ok(SentToChat {
                seq,
                duplicate: false,
                task: Some(task),
                comment: Some(comment),
                attachments,
            })
        })
    }

    /// Writes what a `/` command answered as a line of the chat, under the key it was sent with.
    /// It wakes nobody. A command whose answer is there already is a duplicate.
    pub fn answer_command(&self, send: &ChatSend<'_>, notice: &str) -> Result<SentToChat> {
        self.chat_tx(|tx, now| {
            let chat = chat_in(tx, send.chat)?;
            if let Some((_, seq)) = sent_before(tx, &chat.agent_id, send.key, &send.payload())? {
                return Ok(SentToChat::before(seq));
            }
            answer_in(tx, &chat, send, notice, now)
        })
    }

    /// Takes back a message of the owner that no run has yet: its words and files are gone, and
    /// its place stays empty. Returns the words and the files, whose bytes the caller removes.
    pub fn take_back(&self, chat: &TaskId, seq: i64) -> Result<(String, Vec<StoredAttachment>)> {
        self.chat_tx(|tx, now| {
            let view = chat_in(tx, chat)?;
            let message: Option<(String, String)> = tx
                .query_row(
                    "SELECT m.id, m.body FROM bot_chat_entries e
                     JOIN task_comments m ON e.ref_type = 'comment' AND m.id = e.ref_id
                     WHERE e.chat_task_id = ?1 AND e.seq = ?2 AND e.kind = 'owner'",
                    params![chat.as_str(), seq],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?;
            let Some((comment, body)) = message else {
                return Err(StoreError::NotFound(format!("message {seq}")));
            };
            let waits: Option<(i64, String)> = tx
                .query_row(
                    "SELECT id, wakeup_id FROM wake_causes WHERE source_kind = 'comment'
                         AND source_id = ?1 AND state = 'pending'",
                    [&comment],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?;
            let Some((cause, marker)) = waits else {
                return Err(StoreError::Conflict(
                    "The bot has this message already, so it cannot be taken back.".into(),
                ));
            };
            tx.execute("DELETE FROM wake_causes WHERE id = ?1", [cause])?;
            let others: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM wake_causes WHERE wakeup_id = ?1
                     AND state = 'pending' AND source_kind != 'starting_summary')",
                [&marker],
                |row| row.get(0),
            )?;
            if !others {
                // Nothing is left that the summary of a thread's start would be for. The next
                // first message asks for it again.
                withdraw_start_summary(tx, chat)?;
            }
            settle_marker(tx, &marker, now)?;

            let mut files = tx.prepare("SELECT * FROM attachments WHERE comment_id = ?1")?;
            let files = files
                .query_map([&comment], read_stored_attachment)?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            tx.execute("DELETE FROM attachments WHERE comment_id = ?1", [&comment])?;
            tx.execute(
                "UPDATE bot_chat_entries SET kind = 'taken_back', ref_type = NULL, ref_id = NULL,
                     reply_to_seq = NULL WHERE chat_task_id = ?1 AND seq = ?2",
                params![chat.as_str(), seq],
            )?;
            tx.execute(
                "DELETE FROM bot_chat_stars WHERE chat_task_id = ?1 AND seq = ?2",
                params![chat.as_str(), seq],
            )?;
            tx.execute("DELETE FROM task_comments WHERE id = ?1", [&comment])?;
            // A thread that got its name from these words has none again.
            tx.execute(
                "UPDATE tasks SET title = ?2 WHERE id = ?1 AND ?3 = 0
                     AND EXISTS (SELECT 1 FROM bot_chats WHERE task_id = ?1
                         AND title_source = 'auto')
                     AND NOT EXISTS (SELECT 1 FROM bot_chat_entries
                         WHERE chat_task_id = ?1 AND kind = 'owner')",
                params![chat.as_str(), super::assistants::NEW_THREAD, view.is_main],
            )?;
            Ok((body, files))
        })
    }

    /// Runs once more for the messages a failed or stopped reply was for. Only the newest reply
    /// of what the bot still knows, and only while nothing goes or waits here. It is the owner's
    /// press, so it has a start of its own. The same key does it once.
    pub fn retry_reply(&self, chat: &TaskId, seq: i64, key: &str) -> Result<bool> {
        self.chat_tx(|tx, now| {
            let view = chat_in(tx, chat)?;
            let payload = digest(&["retry", chat.as_str(), &seq.to_string()]);
            if sent_before(tx, &view.agent_id, key, &payload)?.is_some() {
                return Ok(false);
            }
            super::assistants::ensure_can_chat(tx, &view.agent_id)?;
            // The list knows only the last line, which can be a note under the reply.
            let last = retry_seq(tx, &view)?
                .filter(|last| view.archived_at.is_none() && [*last, view.last_seq].contains(&seq));
            let Some(seq) = last else {
                return Err(StoreError::Conflict(
                    "This reply cannot be tried again now. Look at the chat again.".into(),
                ));
            };
            let run: RunId = tx.query_row(
                "SELECT ref_id FROM bot_chat_entries WHERE chat_task_id = ?1 AND seq = ?2",
                params![chat.as_str(), seq],
                |row| get_id(row, "ref_id"),
            )?;
            super::tasks::insert_wakeup(
                tx,
                &view.agent_id,
                Some(chat),
                zerohead_core::WakeReason::Comment,
                now,
                super::wakeups::Input::new(
                    super::roots::Start::Again(&run, key),
                    "retry",
                    &format!("{run}:{key}"),
                ),
            )?;
            remember_send(tx, &view.agent_id, key, &payload, (chat, seq), now)?;
            Ok(true)
        })
    }

    /// Sets the model and thinking level of one conversation, which its runs use instead of the
    /// bot's own. `checked_for` is the tool they were checked for.
    pub fn set_chat_model(
        &self,
        chat: &TaskId,
        model: Option<&str>,
        effort: Option<&str>,
        checked_for: zerohead_core::AdapterKind,
    ) -> Result<Task> {
        self.chat_tx(|tx, now| {
            let view = chat_in(tx, chat)?;
            let agent = super::get_working_agent_in(tx, &view.agent_id)?;
            if view.adapter_override.unwrap_or(agent.adapter) != checked_for {
                return Err(StoreError::Conflict(format!(
                    "{} was moved to another tool. Choose again.",
                    agent.name
                )));
            }
            let before = get_task(tx, chat)?;
            if (
                before.model_override.as_deref(),
                before.effort_override.as_deref(),
            ) == (model, effort)
            {
                return Ok(before);
            }
            let by = (model.is_some() || effort.is_some()).then(|| Actor::User.to_string());
            tx.execute(
                "UPDATE tasks SET model_override = ?2, effort_override = ?3,
                     model_override_set_by = ?4, updated_at = ?5 WHERE id = ?1",
                params![chat.as_str(), model, effort, by, now],
            )?;
            insert_activity(
                tx,
                &Actor::User,
                "task.updated",
                "task",
                chat.as_str(),
                json!({
                    "model_override": {"from": before.model_override, "to": model},
                    "effort_override": {"from": before.effort_override, "to": effort},
                }),
                now,
            )?;
            get_task(tx, chat)
        })
    }

    /// Changes what a thread starts from. It counts from the next message. Returns the runs that
    /// are making a summary nobody will use: the caller cancels them.
    pub fn set_thread_start(&self, thread: &TaskId, change: &StartChange) -> Result<Vec<RunId>> {
        self.chat_tx(|tx, _| {
            let chat = thread_in(tx, thread)?;
            let set = |source: ContextSource, text: Option<&str>| -> Result<()> {
                tx.execute(
                    "UPDATE bot_chats SET context_source = ?2, context_text = ?3 WHERE task_id = ?1",
                    params![thread.as_str(), enum_str(&source), text],
                )?;
                Ok(())
            };
            match change {
                StartChange::Text { text } => {
                    let text = text.trim();
                    if text.is_empty() || text.chars().count() > THREAD_START_CHARS {
                        return Err(StoreError::Invalid(format!(
                            "The start of a thread has 1 to {THREAD_START_CHARS} characters."
                        )));
                    }
                    set(ContextSource::Owner, Some(text))?;
                }
                // The text is kept beside it, so the owner can go back. Nothing reads it.
                StartChange::Without => set(ContextSource::None, chat.context_text.as_deref())?,
                StartChange::With => {
                    if chat.context_source != ContextSource::None {
                        return Ok(Vec::new());
                    }
                    let source = turned_off_start(tx, &chat)?.ok_or_else(|| {
                        StoreError::Conflict("This thread has no start to go back to.".into())
                    })?;
                    set(source, chat.context_text.as_deref())?;
                    return Ok(Vec::new());
                }
            }
            withdraw_start_summary(tx, thread)?;
            let mut going = tx.prepare(
                "SELECT run_id FROM chat_summaries
                 WHERE chat_task_id = ?1 AND kind = 'start' AND state = 'running'",
            )?;
            let going = going.query_map([thread.as_str()], |row| get_id(row, "run_id"))?;
            Ok(going.collect::<rusqlite::Result<_>>()?)
        })
    }

    /// Writes a text of a thread into the bot's main chat as one entry, and a line about it into
    /// the thread. It wakes nobody: the bot reads it with the owner's next message. With `result`,
    /// the work the bot waits for, it is what the bot waited for, and it answers once. Returns the
    /// main chat, the entry's place, and whether it was there already.
    pub fn bring_over(
        &self,
        thread: &TaskId,
        text: &str,
        to_memory: bool,
        expected_last_seq: Option<i64>,
        result: Option<&str>,
        key: &str,
    ) -> Result<(TaskId, i64, bool)> {
        self.chat_tx(|tx, now| {
            let chat = thread_in(tx, thread)?;
            let text = text.trim();
            let payload = digest(&[
                "bring",
                thread.as_str(),
                text,
                &to_memory.to_string(),
                result.unwrap_or_default(),
            ]);
            if let Some((main, seq)) = sent_before(tx, &chat.agent_id, key, &payload)? {
                return Ok((main, seq, true));
            }
            if text.is_empty() || text.chars().count() > BRING_CHARS {
                return Err(StoreError::Invalid(format!(
                    "What goes to the main chat has 1 to {BRING_CHARS} characters."
                )));
            }
            if expected_last_seq.is_some_and(|seen| seen < chat.last_seq) {
                return Err(StoreError::Conflict(
                    "Something new was said in this thread. Look at it again.".into(),
                ));
            }
            talking_agent(tx, &chat.agent_id)?;
            let main = open_main_in(tx, &chat.agent_id, now)?;
            let seq = super::handoffs::bring_in(tx, &main, thread, text, result, now)?;
            // He did both himself, so neither is new to him.
            for (chat, before) in [(&main.task_id, main.last_seq), (thread, chat.last_seq)] {
                tx.execute(
                    "UPDATE bot_chats SET last_read_seq = last_seq
                     WHERE task_id = ?1 AND last_read_seq >= ?2",
                    params![chat.as_str(), before],
                )?;
            }
            tx.execute(
                "UPDATE tasks SET last_message_at = ?2, updated_at = ?2 WHERE id = ?1",
                params![main.task_id.as_str(), now],
            )?;
            remember_send(tx, &chat.agent_id, key, &payload, (&main.task_id, seq), now)?;
            Ok((main.task_id, seq, false))
        })
    }

    /// Marks entries as read up to `through_seq`. It never goes back. Returns the last read one.
    pub fn read_chat(&self, chat: &TaskId, through_seq: i64) -> Result<i64> {
        self.conn()
            .query_row(
                "UPDATE bot_chats SET last_read_seq = max(last_read_seq, min(?2, last_seq))
                 WHERE task_id = ?1 AND deleted_at IS NULL RETURNING last_read_seq",
                params![chat.as_str(), through_seq],
                |row| row.get(0),
            )
            .optional()?
            .ok_or_else(|| StoreError::NotFound(format!("chat {chat}")))
    }

    /// Up to `limit` entries. Around an entry, half of them are before it.
    pub fn chat_entries(
        &self,
        chat: &TaskId,
        cursor: ChatCursor,
        limit: usize,
    ) -> Result<BotChatPage> {
        let conn = self.conn();
        let view = chat_in(&conn, chat)?;
        let limit = i64::try_from(limit.max(1)).unwrap_or(i64::MAX);
        let read = |order: &str, from: i64, many: i64| -> Result<Vec<BotChatEntry>> {
            let compare = if order == "DESC" { "<" } else { ">" };
            let mut statement = conn.prepare_cached(&format!(
                "SELECT e.*, s.seq IS NOT NULL AS starred FROM bot_chat_entries e
                 LEFT JOIN bot_chat_stars s ON s.chat_task_id = e.chat_task_id AND s.seq = e.seq
                 WHERE e.chat_task_id = ?1 AND e.seq {compare} ?2 ORDER BY e.seq {order} LIMIT ?3"
            ))?;
            let rows = statement.query_map(params![chat.as_str(), from, many], entry_from_row)?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        };
        let mut entries = match cursor {
            ChatCursor::Newest => read("DESC", i64::MAX, limit)?,
            ChatCursor::Before(seq) => read("DESC", seq, limit)?,
            ChatCursor::After(_) => Vec::new(),
            ChatCursor::Around(seq) => read("DESC", seq, limit / 2)?,
        };
        entries.reverse();
        match cursor {
            ChatCursor::After(seq) => entries = read("ASC", seq, limit)?,
            ChatCursor::Around(seq) => {
                entries.extend(read("ASC", seq.saturating_sub(1), limit - limit / 2)?);
            }
            _ => {}
        }
        // Numbers have no gaps, so the ends say whether there is more.
        let (first, last) = match (entries.first(), entries.last()) {
            (Some(first), Some(last)) => (first.seq, last.seq),
            _ => match cursor {
                ChatCursor::Before(seq) => (1, seq - 1),
                ChatCursor::After(seq) => (seq + 1, view.last_seq),
                _ => (1, view.last_seq),
            },
        };
        Ok(BotChatPage {
            has_before: first > 1,
            has_after: last < view.last_seq,
            entries,
            chat: view,
        })
    }

    /// Messages that hold every word of `query`, newest first, in upper or lower case.
    /// `before` is the last hit of the page before.
    pub fn search_chats(
        &self,
        scope: ChatSearch<'_>,
        query: &str,
        before: Option<&BotChatHit>,
        limit: usize,
    ) -> Result<Vec<BotChatHit>> {
        let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        if words.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let (agent, chat) = match scope {
            ChatSearch::Owner(agent) => (agent, None),
            ChatSearch::Within(chat) => (None, Some(chat)),
        };
        let conn = self.conn();
        // The words stay out of the sort, which would otherwise hold every message at once. A bot
        // finds nothing it was told to forget and no words of a low-trust agent but its own.
        let mut places = conn.prepare(
            "SELECT e.chat_task_id, e.seq, e.kind, e.created_at, c.agent_id,
                 c.archived_at IS NOT NULL AS archived
             FROM bot_chat_entries e JOIN bot_chats c ON c.task_id = e.chat_task_id
             JOIN agents a ON a.id = c.agent_id
             WHERE (?1 IS NULL OR c.agent_id = ?1) AND (?2 IS NULL OR c.task_id = ?2)
               AND a.deleted_at IS NULL
               AND e.kind IN ('owner', 'reply', 'message', 'brought', 'result')
               AND (?2 IS NULL OR (e.generation = c.generation AND e.seq > c.context_from_seq
                   AND (e.low_trust = 0 OR e.kind = 'reply'
                       OR (e.kind = 'result' AND EXISTS (SELECT 1 FROM runs own
                           WHERE own.id = e.run_id AND own.agent_id = c.agent_id))
                       OR (e.kind = 'message' AND e.run_id IS NOT NULL))))
               AND (?3 IS NULL OR (e.created_at, e.chat_task_id, e.seq) < (?3, ?4, ?5))
             ORDER BY e.created_at DESC, e.chat_task_id DESC, e.seq DESC",
        )?;
        let mut text = conn.prepare(
            "SELECT coalesce(e.text, m.body, r.result_text, '') FROM bot_chat_entries e
             LEFT JOIN task_comments m ON e.ref_type = 'comment' AND m.id = e.ref_id
             LEFT JOIN runs r ON e.ref_type = 'run' AND r.id = e.ref_id
             WHERE e.chat_task_id = ?1 AND e.seq = ?2",
        )?;
        let mut rows = places.query(params![
            agent.map(AgentId::as_str),
            chat.map(TaskId::as_str),
            before.map(|hit| hit.created_at),
            before.map(|hit| hit.chat.as_str()),
            before.map(|hit| hit.seq),
        ])?;
        let mut hits = Vec::new();
        while let Some(row) = rows.next()? {
            let chat: TaskId = get_id(row, "chat_task_id")?;
            let seq: i64 = row.get("seq")?;
            let body: String = text.query_row(params![chat.as_str(), seq], |row| row.get(0))?;
            let lower = body.to_lowercase();
            if !words.iter().all(|word| lower.contains(word)) {
                continue;
            }
            hits.push(BotChatHit {
                agent_id: get_id(row, "agent_id")?,
                kind: get_enum(row, "kind")?,
                archived: row.get("archived")?,
                created_at: row.get("created_at")?,
                snippet: snippet(&body, &words[0]),
                chat,
                seq,
            });
            if hits.len() == limit {
                break;
            }
        }
        Ok(hits)
    }

    pub fn star_entry(&self, chat: &TaskId, seq: i64, starred: bool) -> Result<()> {
        self.chat_tx(|tx, now| {
            chat_in(tx, chat)?;
            let found: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM bot_chat_entries WHERE chat_task_id = ?1 AND seq = ?2)",
                params![chat.as_str(), seq],
                |row| row.get(0),
            )?;
            if !found {
                return Err(StoreError::NotFound(format!("message {seq}")));
            }
            if starred {
                tx.execute(
                    "INSERT OR IGNORE INTO bot_chat_stars (chat_task_id, seq, created_at)
                     VALUES (?1, ?2, ?3)",
                    params![chat.as_str(), seq, now],
                )?;
            } else {
                tx.execute(
                    "DELETE FROM bot_chat_stars WHERE chat_task_id = ?1 AND seq = ?2",
                    params![chat.as_str(), seq],
                )?;
            }
            Ok(())
        })
    }

    /// Makes the bot forget the chat. The messages stay above a line. What the talk itself still
    /// waits for is closed, because its answer would reach a bot that no longer knows the
    /// question. Work it started goes on. Returns the chat, the line's place and what was closed.
    pub fn start_chat_fresh(
        &self,
        chat: &TaskId,
        expected_generation: i64,
        key: &str,
    ) -> Result<(BotChat, i64, EndedWork)> {
        self.chat_tx(|tx, now| {
            let payload = digest(&["fresh", chat.as_str(), &expected_generation.to_string()]);
            start_fresh_in(tx, chat, expected_generation, key, &payload, now)
        })
    }

    /// `/new`: starts the chat fresh. The line it leaves is the answer, under the key of the
    /// message, so a repeated one starts nothing twice.
    pub fn send_start_fresh(&self, send: &ChatSend<'_>) -> Result<(SentToChat, EndedWork)> {
        self.chat_tx(|tx, now| {
            if let (_, Some(seq)) = check_send_in(tx, send)? {
                return Ok((SentToChat::before(seq), EndedWork::default()));
            }
            let (_, seq, ended) = start_fresh_in(
                tx,
                send.chat,
                send.generation,
                send.key,
                &send.payload(),
                now,
            )?;
            Ok((SentToChat::line(seq), ended))
        })
    }

    /// `/compact`: asks for a summary of what the last one does not have, and says so in the chat.
    pub fn send_compact(&self, send: &ChatSend<'_>) -> Result<SentToChat> {
        self.chat_tx(|tx, now| {
            let (chat, before) = check_send_in(tx, send)?;
            if let Some(seq) = before {
                return Ok(SentToChat::before(seq));
            }
            let notice = if super::chat_summaries::ask_now(tx, &chat, now)? {
                "Making a summary of the older messages. The bot goes on from it."
            } else {
                "There is nothing new to summarise."
            };
            answer_in(tx, &chat, send, notice, now)
        })
    }

    /// Stop: ends everything this conversation started. The caller cancels the runs it returns.
    pub fn end_chat_work(&self, chat: &TaskId) -> Result<EndedWork> {
        self.chat_tx(|tx, now| stop_in(tx, chat, true, now))
    }

    /// Ends a thread's work and takes it off the list. What was written stays.
    pub fn archive_thread(&self, thread: &TaskId) -> Result<(Task, EndedWork)> {
        self.chat_tx(|tx, now| {
            thread_in(tx, thread)?;
            archive_in(tx, thread, &Actor::User, true, now)
        })
    }

    /// As [`Self::archive_thread`], but a thread that still has something going stays as it is
    /// unless the owner knows (`confirm`). Then what is open is the answer.
    pub fn archive_thread_unless_open(
        &self,
        thread: &TaskId,
        confirm: bool,
    ) -> Result<std::result::Result<(Task, EndedWork), BotOpenWork>> {
        self.chat_tx(|tx, now| {
            thread_in(tx, thread)?;
            let open = super::bot_views::open_in(tx, thread)?;
            if !confirm && open != BotOpenWork::default() {
                return Ok(Err(open));
            }
            Ok(Ok(archive_in(tx, thread, &Actor::User, true, now)?))
        })
    }

    /// Brings an archived thread back. It starts nothing.
    pub fn restore_thread(&self, thread: &TaskId) -> Result<Task> {
        self.chat_tx(|tx, now| {
            thread_in(tx, thread)?;
            tell_main(tx, thread)?;
            set_thread_status(tx, thread, TaskStatus::InProgress, &Actor::User, now)
        })
    }

    pub fn rename_thread(&self, thread: &TaskId, title: &str, by: TitleSource) -> Result<Task> {
        self.chat_tx(|tx, now| {
            thread_in(tx, thread)?;
            rename_in(tx, thread, title, by, now)
        })
    }

    /// Deletes what was said in an archived thread. Its task row stays, without name and text,
    /// because runs, costs, files and the tasks it made point to it. Returns its runs: the caller
    /// removes their logs and the thread's notes.
    pub fn delete_thread(&self, thread: &TaskId) -> Result<Vec<RunId>> {
        self.chat_tx(|tx, now| {
            let chat = thread_in(tx, thread)?;
            if chat.archived_at.is_none() {
                return Err(StoreError::Conflict("Archive this thread first.".into()));
            }
            let id = thread.as_str();
            let going: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM runs WHERE task_id = ?1
                     AND status IN ('queued', 'running'))",
                [id],
                |row| row.get(0),
            )?;
            if going {
                return Err(StoreError::Conflict(
                    "This thread is still stopping. Try again in a moment.".into(),
                ));
            }
            // Also what was written since it was archived in the Assistants screen.
            end_epoch_in(
                tx,
                thread,
                End::Close("This thread was deleted."),
                true,
                now,
            )?;
            for table in [
                "bot_chat_entries WHERE chat_task_id",
                "bot_chat_sends WHERE task_id",
                "chat_summaries WHERE chat_task_id",
            ] {
                tx.execute(&format!("DELETE FROM {table} = ?1"), [id])?;
            }
            tx.execute("DELETE FROM task_comments WHERE task_id = ?1", [id])?;
            super::chat_parity::forget_words(tx, thread, "Deleted thread")?;
            tx.execute(
                "DELETE FROM ui_blocks WHERE coalesce(assistant_thread_id, task_id) = ?1",
                [id],
            )?;
            // A run in the thread can also have reported on another task, which has its own items.
            tx.execute(
                "DELETE FROM inbox_items WHERE task_id = ?1 OR (task_id IS NULL
                     AND run_id IN (SELECT id FROM runs WHERE task_id = ?1))",
                [id],
            )?;
            tx.execute(
                "UPDATE tasks SET title = 'Deleted thread', description = '',
                     invocation_json = NULL, updated_at = ?2 WHERE id = ?1",
                params![id, now],
            )?;
            tx.execute(
                "UPDATE bot_chats SET deleted_at = ?2, title_source = 'auto', brief = NULL,
                     context_source = 'none', context_text = NULL, summary = NULL
                 WHERE task_id = ?1",
                params![id, now],
            )?;
            insert_activity(
                tx,
                &Actor::User,
                "chat.deleted",
                "task",
                id,
                json!({"agent_id": chat.agent_id}),
                now,
            )?;
            let mut runs = tx.prepare("SELECT id FROM runs WHERE task_id = ?1 ORDER BY id")?;
            let runs = runs.query_map([id], |row| get_id(row, "id"))?;
            Ok(runs.collect::<rusqlite::Result<_>>()?)
        })
    }

    /// Keeps a captured note with the message that brought it. Only work that comes from that
    /// message gets it as its source ([`Self::capture_of_run`]).
    pub fn record_capture(&self, chat: &TaskId, message: &CommentId, note: &str) -> Result<()> {
        self.chat_tx(|tx, now| record_capture_in(tx, chat, message, note, now))
    }

    /// Writes a captured note into a chat as the owner's message, or into a new one. Where chats
    /// are on, the note is recorded in the same transaction, so the bot cannot start on the
    /// message before zerohead knows that it came from a note.
    pub fn send_captured_note(
        &self,
        agent: &AgentId,
        chat: Option<&TaskId>,
        title: &str,
        body: &str,
        note: &str,
    ) -> Result<(Task, TaskComment)> {
        self.chat_tx(|tx, now| {
            let on = super::run_lanes::chats_on(tx)?;
            // Where chats are on a note goes to the bot's main chat, whatever was named.
            let main = if on {
                Some(open_main_in(tx, agent, now)?.task_id)
            } else {
                None
            };
            let (task, comment) = match main.as_ref().or(chat) {
                Some(chat) => super::assistants::owner_message_in(tx, chat, body, None, None, now)?,
                None => super::assistants::new_chat_in(tx, agent, body, Some(title), None, now)?,
            };
            if on {
                record_capture_in(tx, &task.id, &comment.id, note, now)?;
            }
            Ok((task, comment))
        })
    }

    /// The newest captured note among the starts this run belongs to.
    pub fn capture_of_run(&self, run: &RunId) -> Result<Option<String>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT k.note_path FROM runs r JOIN bot_chat_captures k
                     ON k.chat_task_id = coalesce(r.origin_chat_id, r.task_id)
                 WHERE r.id = ?1 AND (k.root_id = r.root_id OR k.root_id IN
                     (SELECT i.root_id FROM run_causes rc JOIN wake_causes i ON i.id = rc.cause_id
                      WHERE rc.run_id = r.id))
                 ORDER BY k.seq DESC LIMIT 1",
                [run.as_str()],
                |row| row.get(0),
            )
            .optional()?)
    }

    /// The entries a run was started for, in order.
    pub fn run_chat_inputs(&self, run: &RunId) -> Result<Vec<BotChatEntry>> {
        let conn = self.conn();
        let mut statement = conn.prepare(
            "SELECT e.*, s.seq IS NOT NULL AS starred FROM bot_chat_run_inputs i
             JOIN bot_chat_entries e ON e.chat_task_id = i.chat_task_id AND e.seq = i.seq
             LEFT JOIN bot_chat_stars s ON s.chat_task_id = e.chat_task_id AND s.seq = e.seq
             WHERE i.run_id = ?1 ORDER BY e.chat_task_id, e.seq",
        )?;
        let entries = statement.query_map([run.as_str()], entry_from_row)?;
        Ok(entries.collect::<rusqlite::Result<_>>()?)
    }

    /// Whether this run's conversation was stopped, archived or deleted while it was going. Then
    /// nothing is said about how it ended.
    pub fn outlived_its_chat(&self, run: &RunId) -> Result<bool> {
        was_ended(&self.conn(), run)
    }

    /// Whether an admitted run must not begin after all: it was ended, its conversation or its work
    /// was stopped, or its agent went to the archive. Pausing an agent ends no run.
    pub fn is_called_off(&self, run: &RunId) -> Result<bool> {
        let conn = self.conn();
        let gone: bool = conn.query_row(
            "SELECT r.status NOT IN ('queued', 'running') OR a.archived_at IS NOT NULL
                 OR a.deleted_at IS NOT NULL
             FROM runs r JOIN agents a ON a.id = r.agent_id WHERE r.id = ?1",
            [run.as_str()],
            |row| row.get(0),
        )?;
        Ok(gone || was_ended(&conn, run)?)
    }

    /// The thread this run is in: its own talk, or work of the same bot that came from there.
    /// `None` in a main chat, in work of another bot, and until chats are switched on.
    pub fn thread_of_run(&self, run: &RunId) -> Result<Option<TaskId>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT c.task_id FROM runs r
                 JOIN bot_chats c ON c.task_id = coalesce(r.origin_chat_id, r.task_id)
                 JOIN company_settings s ON s.id = 1 AND s.bot_chats_on = 1
                 WHERE r.id = ?1 AND c.is_main = 0 AND c.agent_id = r.agent_id",
                [run.as_str()],
                |row| get_id(row, "task_id"),
            )
            .optional()?)
    }

    /// Whether this run may see what is said in a task. The task's place below the agent is
    /// another question, and the caller still asks it. A task of another conversation is only its
    /// state, also for a manager and for the same bot. The bot that another bot handed the work to
    /// sees it all. A chat itself is seen only by its own bot, also when the run of another bot came
    /// from it. A run or task that cannot be read is an error, so nothing is shown.
    pub fn sight_of_task(&self, run: &RunId, task: &TaskId) -> Result<Sight> {
        let conn = self.conn();
        let (agent, from): (AgentId, Option<TaskId>) = conn
            .query_row(
                "SELECT agent_id, coalesce(origin_chat_id, (SELECT task_id FROM bot_chats
                     WHERE task_id = runs.task_id)) AS chat FROM runs WHERE id = ?1",
                [run.as_str()],
                |row| Ok((get_id(row, "agent_id")?, get_opt_id(row, "chat")?)),
            )
            .optional()?
            .ok_or_else(|| StoreError::NotFound(format!("run {run}")))?;
        let (chat, of, bot, assignee): (bool, Option<TaskId>, Option<AgentId>, Option<AgentId>) =
            conn.query_row(
                "SELECT t.kind = 'chat', t.origin_chat_id, c.agent_id AS bot,
                     coalesce(t.assignee_agent_id, t.asked_agent_id) AS assignee
                 FROM tasks t LEFT JOIN bot_chats c ON c.task_id = t.origin_chat_id
                 WHERE t.id = ?1",
                [task.as_str()],
                |row| {
                    Ok((
                        row.get(0)?,
                        get_opt_id(row, "origin_chat_id")?,
                        get_opt_id(row, "bot")?,
                        get_opt_id(row, "assignee")?,
                    ))
                },
            )
            .optional()?
            .ok_or_else(|| StoreError::NotFound(format!("task {task}")))?;
        let seen = match of {
            // A chat always knows its conversation. One that does not is not shown.
            None => !chat,
            Some(of) => {
                let mine = assignee.as_ref() == Some(&agent);
                // A bot that works for this conversation because another bot asked it sees what
                // belongs to its own request, and not what else the conversation does.
                let here = from.as_ref() == Some(&of)
                    && (bot.as_ref() == Some(&agent)
                        || super::guard::same_request(&conn, run, task)?);
                if chat {
                    here && mine
                } else {
                    here || (mine && bot.is_some_and(|b| b != agent))
                }
            }
        };
        // The words of a bot with low trust go to the owner and not to the bot that asked for them.
        let seen = seen && super::asks::kept_tasks(&conn, &agent, [task])?.is_empty();
        Ok(if seen { Sight::All } else { Sight::State })
    }

    pub fn bot(&self, agent: &AgentId) -> Result<Bot> {
        read_bot(&self.conn(), agent)
    }

    pub fn update_bot(&self, agent: &AgentId, patch: &BotPatch) -> Result<Bot> {
        self.chat_tx(|tx, _| {
            super::get_working_agent_in(tx, agent)?;
            if patch.owner_per_hour.is_some_and(|limit| limit < 0) {
                return Err(StoreError::Invalid(
                    "A limit of messages an hour is 0 or more.".into(),
                ));
            }
            if patch.lead == Some(true) {
                tx.execute("UPDATE bots SET lead = 0 WHERE lead = 1", [])?;
            }
            tx.execute(
                "INSERT OR IGNORE INTO bots (agent_id) VALUES (?1)",
                [agent.as_str()],
            )?;
            tx.execute(
                "UPDATE bots SET pinned = coalesce(?2, pinned), muted = coalesce(?3, muted),
                     lead = coalesce(?4, lead), threads_return = coalesce(?5, threads_return),
                     owner_per_hour = coalesce(?6, owner_per_hour) WHERE agent_id = ?1",
                params![
                    agent.as_str(),
                    patch.pinned,
                    patch.muted,
                    patch.lead,
                    patch.threads_return.map(|value| enum_str(&value)),
                    patch.owner_per_hour,
                ],
            )?;
            if let Some(look) = patch.look {
                tx.execute(
                    "INSERT INTO bot_looks (agent_id, shape, color) VALUES (?1, ?2, ?3)
                     ON CONFLICT (agent_id) DO UPDATE
                         SET shape = excluded.shape, color = excluded.color",
                    params![agent.as_str(), enum_str(&look.shape), enum_str(&look.color)],
                )?;
            }
            if let Some(voice) = &patch.voice {
                tx.execute(
                    "UPDATE bots SET tone = ?2, answer_length = ?3, voice_words = ?4
                     WHERE agent_id = ?1",
                    params![
                        agent.as_str(),
                        voice.tone.map(|tone| enum_str(&tone)),
                        voice.length.map(|length| enum_str(&length)),
                        voice.words.trim(),
                    ],
                )?;
            }
            read_bot(tx, agent)
        })
    }
}

/// `None` for a body or a colour this version does not know.
fn read_look(conn: &Connection, agent: &AgentId) -> Result<Option<BotLook>> {
    Ok(conn
        .query_row(
            "SELECT shape, color FROM bot_looks WHERE agent_id = ?1",
            [agent.as_str()],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
        )
        .optional()?
        .and_then(|(shape, color)| {
            Some(BotLook {
                shape: parse_enum(&shape)?,
                color: parse_enum(&color)?,
            })
        }))
}

pub(super) fn read_bot(conn: &Connection, agent: &AgentId) -> Result<Bot> {
    let look = read_look(conn, agent)?;
    let found = conn
        .query_row(
            "SELECT * FROM bots WHERE agent_id = ?1",
            [agent.as_str()],
            |row| {
                // A tone this version does not know counts as not chosen.
                let word = |column: &str| row.get::<_, Option<String>>(column);
                Ok(Bot {
                    look,
                    voice: BotVoice {
                        tone: word("tone")?.as_deref().and_then(parse_enum),
                        length: word("answer_length")?.as_deref().and_then(parse_enum),
                        words: row.get("voice_words")?,
                    },
                    agent_id: agent.clone(),
                    pinned: row.get("pinned")?,
                    muted: row.get("muted")?,
                    lead: row.get("lead")?,
                    threads_return: get_enum(row, "threads_return")?,
                    owner_per_hour: row.get("owner_per_hour")?,
                })
            },
        )
        .optional()?;
    Ok(found.unwrap_or_else(|| Bot {
        agent_id: agent.clone(),
        pinned: false,
        muted: false,
        lead: false,
        threads_return: ThreadsReturn::Ask,
        owner_per_hour: 60,
        look,
        voice: BotVoice::default(),
    }))
}
