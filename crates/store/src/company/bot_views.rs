//! What the owner's screens show of the bots' conversations (`plan/51` §4, API level 73).
//!
//! It only reads. What is going, what waits and what is asked is read once for the whole company
//! and then given to the conversation it belongs to, so a list costs the same few queries however
//! many bots there are.

use std::cell::OnceCell;

use rusqlite::{Connection, OptionalExtension, Row, params, params_from_iter};
use zerohead_core::{
    Agent, AgentId, Attachment, BotDoing, BotEntry, BotOpenWork, BotPreview, BotQuote,
    BotResultItem, BotResultKind, BotRun, BotSourceChat, BotSummary, BotTask, ChatClosed,
    ENTRY_TEXT_BYTES, InboxItem, Run, RunId, RunStatus, TaskId, enum_str, parse_enum,
};

use super::asks::{self, AskView};
use super::bot_chats::{
    self, Bot, BotChat, BotChatEntry, BotEntryKind, BotEntryRef, chat_from_row, chat_in,
};
use super::handoffs::{self, WorkView};
use super::{CompanyDb, agent_from_row};
use crate::db::{get_enum, get_id, get_opt_id};
use crate::{Result, StoredAttachment};

const QUOTE_CHARS: usize = 200;
const PREVIEW_CHARS: usize = 120;
/// How much of a message is read for one line of it. Far more than is shown, so that a pair of
/// Markdown marks is whole when it is taken out.
const READ_CHARS: usize = 8_000;
const BLANK: &str = "' ' || char(9, 10, 13)";
/// What the owner did not write himself and zerohead does not only note. The card of a thread he
/// started himself (`ref_type` 'thread') is not new to him either.
const NEW_TO_HIM: &str = "('reply', 'message', 'brought', 'request', 'card', 'work', 'handoff',
    'result', 'failure')";

/// One conversation with what its line and its screen need.
#[derive(Debug, Clone)]
pub struct ChatView {
    pub chat: BotChat,
    pub number: i64,
    pub title: String,
    pub last_at: i64,
    pub unread: i64,
    /// Something was written in it, and not only taken back.
    pub written: bool,
    /// Only for a main chat.
    pub preview: Option<BotPreview>,
    /// The runs of it and of everything that came from it. Its own reply is first.
    pub running: Vec<RunId>,
    /// The reply being written.
    pub reply: Option<RunId>,
    /// What waits for the owner, oldest first.
    pub asks: Vec<InboxItem>,
    /// Where its next input waits: in the chat itself, or else in work that came from it.
    pub waits_in: Option<TaskId>,
    /// How its last run ended, since the bot was last told to start fresh.
    pub last: Option<RunStatus>,
    /// Only for a thread.
    pub cost_e7: i64,
    pub unpriced: bool,
    pub brought: bool,
    /// What the bot started this thread for.
    pub work: Option<WorkView>,
}

/// A bot with its conversations. Its own part is about its main chat and its ordinary work.
#[derive(Debug, Clone)]
pub struct BotView {
    pub agent: Agent,
    pub bot: Bot,
    pub closed: Option<ChatClosed>,
    pub main: Option<ChatView>,
    /// Without the archived ones, the newest first.
    pub threads: Vec<ChatView>,
    pub archived_threads: i64,
    pub running: Option<BotDoing>,
    /// The oldest first.
    pub asks: Vec<InboxItem>,
    /// A change to one of its files waits for the owner.
    pub file_change: bool,
    pub waits_in: Option<TaskId>,
}

/// An entry as the screens get it, and its files as they are stored.
#[derive(Debug, Clone)]
pub struct EntryView {
    pub entry: BotEntry,
    pub files: Vec<StoredAttachment>,
    /// The lines of a card about work, each with its thread as it is now. One whose thread was
    /// deleted is left out.
    pub work: Vec<(WorkView, Option<ChatView>)>,
    /// `entry.handoff` waits for something the engine knows.
    pub asked_waits: bool,
}

/// A main chat has the name of its bot, whatever its task was called when it was made.
const NAME: &str = "iif(c.is_main, (SELECT name FROM agents WHERE id = c.agent_id), t.title)";

struct Going {
    run: RunId,
    agent: AgentId,
    task: Option<TaskId>,
    chat: Option<TaskId>,
    summary: bool,
    doing: BotDoing,
}

struct Waiting {
    agent: AgentId,
    task: TaskId,
    chat: Option<TaskId>,
}

/// Everything open in the company, oldest first.
struct Open {
    going: Vec<Going>,
    asks: Vec<(InboxItem, Option<TaskId>)>,
    waiting: Vec<Waiting>,
}

fn task_from_row(row: &Row<'_>) -> rusqlite::Result<BotTask> {
    Ok(BotTask {
        id: get_id(row, "task_id")?,
        number: row.get("number")?,
        title: row.get("title")?,
        kind: get_enum(row, "kind")?,
        status: get_enum(row, "task_status")?,
    })
}

const TASK: &str = "t.number, t.title, t.kind, t.status AS task_status";

impl Open {
    fn read(conn: &Connection) -> Result<Self> {
        let mut going = conn.prepare_cached(&format!(
            "SELECT r.id AS run_id, r.agent_id, r.task_id, r.purpose, r.started_at,
                 coalesce(r.origin_chat_id, t.origin_chat_id) AS chat, {TASK}
             FROM runs r LEFT JOIN tasks t ON t.id = r.task_id
             WHERE r.status IN ('queued', 'running') ORDER BY r.id"
        ))?;
        let going = going
            .query_map([], |row| {
                let run: RunId = get_id(row, "run_id")?;
                let task: Option<TaskId> = get_opt_id(row, "task_id")?;
                let purpose: Option<String> = row.get("purpose")?;
                Ok(Going {
                    agent: get_id(row, "agent_id")?,
                    chat: get_opt_id(row, "chat")?,
                    summary: purpose.as_deref() == Some("summary"),
                    doing: BotDoing::Run {
                        run_id: run.clone(),
                        purpose: purpose.as_deref().and_then(parse_enum),
                        task: task.is_some().then(|| task_from_row(row)).transpose()?,
                        started_at: row.get("started_at")?,
                        // Only the engine knows.
                        step: None,
                        asking: false,
                    },
                    run,
                    task,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;

        let mut asks = conn.prepare_cached(
            "SELECT i.*, coalesce(
                 (SELECT origin_chat_id FROM runs WHERE id = i.run_id),
                 (SELECT origin_chat_id FROM approvals WHERE id = i.approval_id),
                 (SELECT origin_chat_id FROM tasks WHERE id = i.task_id)) AS chat
             FROM inbox_items i WHERE i.done_at IS NULL ORDER BY i.created_at, i.id",
        )?;
        let (mut items, mut chats) = (Vec::new(), Vec::new());
        let mut rows = asks.query([])?;
        while let Some(row) = rows.next()? {
            let item = super::inbox::inbox_item_from_row(row)?;
            if item.kind.needs_answer() {
                items.push(item);
                chats.push(get_opt_id(row, "chat")?);
            }
        }
        super::inbox::sanitize_inbox_items(conn, &mut items)?;

        let mut waiting = conn.prepare_cached(
            "SELECT w.agent_id, w.task_id, coalesce(h.origin_chat_id, t.origin_chat_id) AS chat
             FROM wakeups w JOIN tasks t ON t.id = w.task_id
             LEFT JOIN wake_causes h ON h.id = w.cause_id
             WHERE w.status = 'pending' ORDER BY w.created_at, w.id",
        )?;
        let waiting = waiting
            .query_map([], |row| {
                Ok(Waiting {
                    agent: get_id(row, "agent_id")?,
                    task: get_id(row, "task_id")?,
                    chat: get_opt_id(row, "chat")?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(Self {
            going,
            asks: items.into_iter().zip(chats).collect(),
            waiting,
        })
    }
}

/// The conversations `filter` finds, the newest first.
fn chat_views(
    conn: &Connection,
    open: &Open,
    filter: &str,
    values: &[&str],
) -> Result<Vec<ChatView>> {
    // A run that only a fallback model made good again is not news, and neither is what the owner
    // stopped himself.
    let mut statement = conn.prepare_cached(&format!(
        "SELECT c.*, t.number, {NAME} AS title,
             coalesce((SELECT created_at FROM bot_chat_entries WHERE chat_task_id = c.task_id
                 ORDER BY seq DESC LIMIT 1), c.created_at) AS last_at,
             (SELECT count(*) FROM bot_chat_entries e
              LEFT JOIN runs r ON e.ref_type = 'run' AND r.id = e.ref_id
              WHERE e.chat_task_id = c.task_id AND e.seq > c.last_read_seq AND e.kind IN {NEW_TO_HIM}
                AND e.ref_type IS NOT 'thread'
                AND NOT (e.kind = 'reply' AND e.ref_type = 'run'
                    AND trim(coalesce(r.result_text, ''), {BLANK}) = '')
                AND NOT (e.kind = 'failure' AND (r.status NOT IN ('failed', 'timed_out')
                    OR EXISTS (SELECT 1 FROM wake_causes w WHERE w.source_kind = 'fallback'
                        AND w.source_id = r.id)))) AS unread,
             EXISTS (SELECT 1 FROM bot_chat_entries WHERE chat_task_id = c.task_id
                 AND kind != 'taken_back') AS written,
             (SELECT status FROM runs WHERE (origin_chat_id = c.task_id OR task_id = c.task_id)
                  AND coalesce(origin_chat_generation, c.generation) = c.generation
                  AND purpose IS NOT 'summary' AND status NOT IN ('queued', 'running')
              ORDER BY id DESC LIMIT 1) AS last_status,
             iif(c.is_main, 0, (SELECT coalesce(sum(coalesce(cost_e7, estimated_cost_e7, 0)), 0)
                 FROM runs WHERE origin_chat_id = c.task_id OR task_id = c.task_id)) AS cost_e7,
             NOT c.is_main AND EXISTS (SELECT 1 FROM runs
                 WHERE (origin_chat_id = c.task_id OR task_id = c.task_id)
                   AND started_at IS NOT NULL AND finished_at IS NOT NULL
                   AND cost_e7 IS NULL AND estimated_cost_e7 IS NULL) AS unpriced,
             NOT c.is_main AND EXISTS (SELECT 1 FROM bot_chat_entries n
                 WHERE n.chat_task_id = c.task_id AND n.kind = 'note'
                   AND n.source_chat_id = c.main_task_id
                   AND n.seq > coalesce((SELECT max(seq) FROM bot_chat_entries
                       WHERE chat_task_id = c.task_id AND kind IN ('reply', 'result')), 0)) AS brought
         FROM bot_chats c JOIN tasks t ON t.id = c.task_id
         WHERE c.deleted_at IS NULL AND {filter} ORDER BY last_at DESC, c.task_id DESC"
    ))?;
    let views = statement.query_map(params_from_iter(values), |row| {
        let last: Option<String> = row.get("last_status")?;
        Ok(ChatView {
            chat: chat_from_row(row)?,
            number: row.get("number")?,
            title: row.get("title")?,
            last_at: row.get("last_at")?,
            unread: row.get("unread")?,
            written: row.get("written")?,
            preview: None,
            running: Vec::new(),
            reply: None,
            asks: Vec::new(),
            waits_in: None,
            last: last.as_deref().and_then(parse_enum),
            cost_e7: row.get("cost_e7")?,
            unpriced: row.get("unpriced")?,
            brought: row.get("brought")?,
            work: None,
        })
    })?;
    let mut views = views.collect::<rusqlite::Result<Vec<_>>>()?;
    for view in &mut views {
        if view.chat.started_by_run_id.is_some() {
            view.work = handoffs::of_thread(conn, &view.chat.task_id)?;
        }
        let id = &view.chat.task_id;
        let its = |chat: &Option<TaskId>, task: Option<&TaskId>| {
            chat.as_ref() == Some(id) || task == Some(id)
        };
        let its_own = |task: Option<&TaskId>| task == Some(id);
        let mut runs: Vec<&Going> = open
            .going
            .iter()
            .filter(|run| its(&run.chat, run.task.as_ref()))
            .collect();
        runs.sort_by_key(|run| !its_own(run.task.as_ref()) || run.summary);
        view.reply = runs
            .first()
            .filter(|run| its_own(run.task.as_ref()) && !run.summary)
            .map(|run| run.run.clone());
        view.running = runs.into_iter().map(|run| run.run.clone()).collect();
        view.asks = open
            .asks
            .iter()
            .filter(|(item, chat)| its(chat, item.task_id.as_ref()))
            .map(|(item, _)| item.clone())
            .collect();
        view.waits_in = open
            .waiting
            .iter()
            .filter(|w| its(&w.chat, Some(&w.task)))
            .min_by_key(|w| w.task != *id)
            .map(|w| w.task.clone());
    }
    Ok(views)
}

/// The last line of a main chat that is worth a look in the list, without its Markdown marks.
fn preview(conn: &Connection, chat: &TaskId) -> Result<Option<BotPreview>> {
    Ok(conn
        .prepare_cached(&format!(
            "SELECT e.kind, substr(coalesce(e.text, m.body, r.result_text, ''), 1, {READ_CHARS}) AS words
             FROM bot_chat_entries e
             LEFT JOIN task_comments m ON e.ref_type = 'comment' AND m.id = e.ref_id
             LEFT JOIN runs r ON e.ref_type = 'run' AND r.id = e.ref_id
             WHERE e.chat_task_id = ?1 AND (e.kind = 'owner' OR e.kind IN {NEW_TO_HIM})
               AND e.ref_type IS NOT 'thread'
               AND NOT (e.kind = 'reply' AND trim(coalesce(e.text, m.body, r.result_text, ''),
                   {BLANK}) = '')
             ORDER BY e.seq DESC LIMIT 1"
        ))?
        .query_row([chat.as_str()], |row| {
            let kind: BotEntryKind = get_enum(row, "kind")?;
            let words: String = row.get("words")?;
            Ok(BotPreview {
                kind,
                text: one_line(
                    if kind == BotEntryKind::Failure {
                        ""
                    } else {
                        &words
                    },
                    PREVIEW_CHARS,
                ),
            })
        })
        .optional()?)
}

fn one_line(text: &str, max: usize) -> String {
    let end = text
        .char_indices()
        .nth(READ_CHARS)
        .map_or(text.len(), |(at, _)| at);
    let line = zerohead_core::plain_line(&text[..end]);
    if line.chars().count() <= max {
        return line;
    }
    let kept: String = line.chars().take(max - 1).collect();
    format!("{}…", kept.trim_end())
}

/// What a conversation still has going, as the owner is told before it is archived.
pub(super) fn open_in(conn: &Connection, chat: &TaskId) -> Result<BotOpenWork> {
    let open = Open::read(conn)?;
    let views = chat_views(conn, &open, "c.task_id = ?1", &[chat.as_str()])?;
    let waiting = conn.query_row(
        "SELECT count(*) FROM wake_causes WHERE state = 'pending' AND (origin_chat_id = ?1
             OR wakeup_id IN (SELECT id FROM wakeups WHERE task_id = ?1))",
        [chat.as_str()],
        |row| row.get(0),
    )?;
    let count = |many: usize| i64::try_from(many).unwrap_or(i64::MAX);
    Ok(BotOpenWork {
        running: count(views.first().map_or(0, |view| view.running.len())),
        waiting,
        asks: count(views.first().map_or(0, |view| view.asks.len())),
    })
}

pub(super) fn run_view(conn: &Connection, run: &Run) -> Result<BotRun> {
    let (limit, refusal, retried, unpriced): (Option<i64>, Option<String>, bool, bool) = conn
        .prepare_cached(
            "SELECT time_limit_ms, refusal, EXISTS (SELECT 1 FROM wake_causes
                 WHERE source_kind = 'fallback' AND source_id = runs.id),
             EXISTS (SELECT 1 FROM costs WHERE run_id = runs.id AND cost_e7 IS NULL)
             FROM runs WHERE id = ?1",
        )?
        .query_row([run.id.as_str()], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })?;
    Ok(BotRun {
        id: run.id.clone(),
        status: run.status,
        purpose: run.purpose,
        adapter: run.effective_adapter,
        model: run.effective_model.clone(),
        effort: run.effective_effort.clone(),
        fallback_reason: run.fallback_reason,
        created_at: run.created_at,
        started_at: run.started_at,
        finished_at: run.finished_at,
        cost_e7: run.cost_e7.or(run.estimated_cost_e7),
        estimated: run.cost_e7.is_none() && run.estimated_cost_e7.is_some(),
        unpriced: unpriced
            || (run.started_at.is_some()
                && run.finished_at.is_some()
                && run.cost_e7.is_none()
                && run.estimated_cost_e7.is_none()),
        error: run.error.clone(),
        ended_by_time: limit.filter(|_| run.status == RunStatus::TimedOut),
        refusal: refusal.as_deref().and_then(parse_enum),
        retried,
    })
}

fn summary_from_row(row: &Row<'_>) -> rusqlite::Result<BotSummary> {
    let problem: Option<String> = row.get("reason")?;
    let ended: Option<i64> = row.get("ended_at")?;
    Ok(BotSummary {
        id: row.get("id")?,
        kind: get_enum(row, "kind")?,
        state: get_enum(row, "state")?,
        problem: problem.as_deref().and_then(parse_enum),
        through_seq: row.get("through_seq")?,
        run_id: get_opt_id(row, "run_id")?,
        at: ended.unwrap_or(row.get("created_at")?),
    })
}

pub(super) const WORDS: &str = "coalesce(e.text, m.body, r.result_text, s.text)";
pub(super) const WORDS_FROM: &str = "bot_chat_entries e
    LEFT JOIN task_comments m ON e.ref_type = 'comment' AND m.id = e.ref_id
    LEFT JOIN runs r ON e.ref_type = 'run' AND r.id = e.ref_id
    LEFT JOIN chat_summaries s ON e.ref_type = 'summary' AND s.id = CAST(e.ref_id AS INTEGER)";

fn source_view(conn: &Connection, chat: &TaskId) -> Result<Option<BotSourceChat>> {
    Ok(conn
        .prepare_cached(
            "SELECT t.id AS task_id, t.number, coalesce(c.is_main, 0) AS is_main,
                 iif(c.is_main, (SELECT name FROM agents WHERE id = c.agent_id), t.title) AS title
             FROM tasks t LEFT JOIN bot_chats c ON c.task_id = t.id WHERE t.id = ?1",
        )?
        .query_row([chat.as_str()], |row| {
            Ok(BotSourceChat {
                task_id: get_id(row, "task_id")?,
                number: row.get("number")?,
                title: row.get("title")?,
                is_main: row.get("is_main")?,
            })
        })
        .optional()?)
}

fn task_view(conn: &Connection, task: &TaskId) -> Result<Option<BotTask>> {
    Ok(conn
        .prepare_cached(&format!(
            "SELECT t.id AS task_id, {TASK} FROM tasks t WHERE t.id = ?1"
        ))?
        .query_row([task.as_str()], task_from_row)
        .optional()?)
}

/// The files the runs of a task attached.
fn files_made_for(conn: &Connection, task: &TaskId) -> Result<Vec<StoredAttachment>> {
    let mut statement = conn.prepare_cached(
        "SELECT * FROM attachments WHERE task_id = ?1 AND run_id IS NOT NULL
         ORDER BY created_at, id LIMIT 20",
    )?;
    let rows = statement.query_map([task.as_str()], super::attachments::read_stored_attachment)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Puts an entry together with everything its screen draws.
fn entry_view(
    conn: &Connection,
    bot: &AgentId,
    entry: BotChatEntry,
    open: &OnceCell<Open>,
) -> Result<EntryView> {
    let (words, author): (Option<String>, Option<String>) = conn
        .prepare_cached(&format!(
            "SELECT {WORDS}, m.author FROM {WORDS_FROM} WHERE e.chat_task_id = ?1 AND e.seq = ?2"
        ))?
        .query_row(params![entry.chat.as_str(), entry.seq], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?;
    let mut text = words.filter(|words| !words.trim().is_empty());
    let more = text
        .as_ref()
        .is_some_and(|text| text.len() > ENTRY_TEXT_BYTES);
    if more && let Some(text) = &mut text {
        let end = (0..=ENTRY_TEXT_BYTES)
            .rev()
            .find(|&at| text.is_char_boundary(at))
            .unwrap_or(0);
        text.truncate(end);
    }
    let mut out = BotEntry {
        task_id: entry.chat.clone(),
        seq: entry.seq,
        generation: entry.generation,
        kind: entry.kind,
        at: entry.created_at,
        starred: entry.starred,
        text,
        more,
        from_agent_id: author
            .as_deref()
            .and_then(|author| author.strip_prefix("agent:"))
            .filter(|author| *author != bot.as_str())
            .map(Into::into),
        comment_id: None,
        reply_to: None,
        invocation: None,
        waiting: false,
        run: None,
        approval_id: None,
        approval: None,
        card: None,
        summary: None,
        source: None,
        task: None,
        work: Vec::new(),
        handoff: None,
        by_itself: entry.kind == BotEntryKind::Brought && entry.run_id.is_some(),
        as_work: false,
        attachments: Vec::new(),
    };
    let mut work = Vec::new();
    let mut asked = None;
    let mut files = Vec::new();
    let mut files_of = |column: &str, id: &str| -> Result<()> {
        let mut statement = conn.prepare_cached(&format!(
            "SELECT * FROM attachments WHERE {column} = ?1 AND task_id = ?2
             ORDER BY created_at, id"
        ))?;
        let rows = statement.query_map(
            params![id, entry.chat.as_str()],
            super::attachments::read_stored_attachment,
        )?;
        files = rows.collect::<rusqlite::Result<_>>()?;
        Ok(())
    };
    match &entry.points_to {
        Some(BotEntryRef::Comment(id)) => {
            files_of("comment_id", id.as_str())?;
            let (invocation, waiting): (Option<String>, bool) = conn
                .prepare_cached(
                    "SELECT invocation_json, EXISTS (SELECT 1 FROM wake_causes
                         WHERE source_kind = 'comment' AND source_id = task_comments.id
                           AND state = 'pending') FROM task_comments WHERE id = ?1",
                )?
                .query_row([id.as_str()], |row| Ok((row.get(0)?, row.get(1)?)))?;
            out.invocation = super::tasks::parse_invocation(invocation, "invocation_json")?;
            out.waiting = waiting && entry.kind == BotEntryKind::Owner;
            out.comment_id = Some(id.clone());
        }
        Some(BotEntryRef::Run(id)) => {
            files_of("run_id", id.as_str())?;
            let run = super::runs::get_run(conn, id)?;
            out.as_work =
                run.status == RunStatus::TimedOut && handoffs::can_go_on_as_work(conn, id)?;
            // The words of a result are its run's, and the task says what it was for.
            if entry.kind == BotEntryKind::Result
                && let Some(task) = &run.task_id
            {
                out.task = task_view(conn, task)?;
                asked = asks::view_of_result(conn, task, id)?;
                if asked.is_some() {
                    // What the other bot made for it.
                    files = files_made_for(conn, task)?;
                }
            }
            out.run = Some(run_view(conn, &run)?);
        }
        Some(BotEntryRef::Approval(id)) => {
            out.approval_id = Some(id.clone());
            out.approval = conn
                .prepare_cached("SELECT * FROM approvals WHERE id = ?1")?
                .query_row([id.as_str()], super::approvals::approval_from_row)
                .optional()?
                .map(Box::new);
        }
        Some(BotEntryRef::UiBlock(id)) => {
            out.card = conn
                .prepare_cached("SELECT * FROM ui_blocks WHERE id = ?1")?
                .query_row([id.as_str()], super::ui_blocks::read)
                .optional()?
                .map(Box::new);
        }
        Some(BotEntryRef::Task(id)) => {
            out.task = task_view(conn, id)?;
        }
        Some(BotEntryRef::Other(kind, id)) if kind == "summary" => {
            out.summary = conn
                .prepare_cached("SELECT * FROM chat_summaries WHERE id = CAST(?1 AS INTEGER)")?
                .query_row([id], summary_from_row)
                .optional()?;
        }
        Some(about) if entry.kind == BotEntryKind::Work => {
            for line in handoffs::views(conn, about)? {
                let Some(thread) = &line.thread else {
                    work.push((line, None));
                    continue;
                };
                let open = match open.get() {
                    Some(open) => open,
                    None => {
                        let read = Open::read(conn)?;
                        open.get_or_init(|| read)
                    }
                };
                let thread = chat_views(conn, open, "c.task_id = ?1", &[thread.as_str()])?.pop();
                if thread.is_some() {
                    work.push((line, thread));
                }
            }
        }
        Some(BotEntryRef::Other(kind, id))
            if entry.kind == BotEntryKind::Handoff
                || (entry.kind == BotEntryKind::Result && kind == asks::ASK) =>
        {
            asked = asks::view_of_entry(conn, id)?;
        }
        Some(BotEntryRef::Other(_, id)) if entry.kind == BotEntryKind::Result => {
            asked = asks::view_of_entry(conn, id)?;
            // Work without words. Its ID has the try it was.
            let id = id.rsplit_once(':').map_or(id.as_str(), |(id, _)| id);
            let about = BotEntryRef::Other("handoff".into(), id.to_owned());
            out.task = handoffs::views(conn, &about)?
                .pop()
                .and_then(|line| line.task);
        }
        _ => {}
    }
    let mut asked_waits = false;
    if let Some(AskView { ask, waits }) = asked {
        out.from_agent_id = Some(ask.bot.clone());
        out.task = ask.task.clone();
        out.handoff = Some(Box::new(ask));
        asked_waits = waits;
    }
    if let Some(seq) = entry.reply_to_seq {
        out.reply_to = conn
            .prepare_cached(&format!(
                "SELECT e.kind, coalesce({WORDS}, '') AS words FROM {WORDS_FROM}
                 WHERE e.chat_task_id = ?1 AND e.seq = ?2"
            ))?
            .query_row(params![entry.chat.as_str(), seq], |row| {
                Ok(BotQuote {
                    seq,
                    kind: get_enum(row, "kind")?,
                    text: one_line(&row.get::<_, String>("words")?, QUOTE_CHARS),
                })
            })
            .optional()?;
    }
    if let Some(chat) = &entry.source_chat {
        out.source = source_view(conn, chat)?;
    }
    Ok(EntryView {
        entry: out,
        files,
        work,
        asked_waits,
    })
}

impl CompanyDb {
    /// Every bot with its conversations, or those of `only`. An archived agent, and one that runs
    /// on a program now, is in it only while it has something to read.
    pub fn bot_views(&self, only: Option<&[AgentId]>) -> Result<Vec<BotView>> {
        let mut conn = self.conn();
        // One moment for all of it.
        let conn = conn.transaction()?;
        let open = Open::read(&conn)?;
        let mut agents: Vec<Agent> = conn
            .prepare("SELECT * FROM agents WHERE deleted_at IS NULL ORDER BY id")?
            .query_map([], agent_from_row)?
            .collect::<rusqlite::Result<_>>()?;
        if let Some(only) = only {
            agents.retain(|agent| only.contains(&agent.id));
        }
        super::hydrate_agents_projects(&conn, &mut agents)?;
        let mut chats = match only {
            Some([one]) => chat_views(
                &conn,
                &open,
                "c.agent_id = ?1 AND (c.is_main = 1 OR c.archived_at IS NULL)",
                &[one.as_str()],
            )?,
            _ => chat_views(
                &conn,
                &open,
                "(c.is_main = 1 OR c.archived_at IS NULL)",
                &[],
            )?,
        };
        // Threads of the agent they are asked for. Work of another bot that came from one of them
        // is that bot's ordinary work.
        let threads: std::collections::HashSet<(AgentId, TaskId)> = conn
            .prepare("SELECT agent_id, task_id FROM bot_chats WHERE is_main = 0")?
            .query_map([], |row| {
                Ok((get_id(row, "agent_id")?, get_id(row, "task_id")?))
            })?
            .collect::<rusqlite::Result<_>>()?;
        let in_thread = |agent: &AgentId, chat: &Option<TaskId>| {
            chat.as_ref()
                .is_some_and(|chat| threads.contains(&(agent.clone(), chat.clone())))
        };
        let mut views = Vec::with_capacity(agents.len());
        for agent in agents {
            let id = agent.id.clone();
            let (mut main, mut its) = (None, Vec::new());
            for chat in chats.extract_if(.., |view| view.chat.agent_id == id) {
                if chat.chat.is_main {
                    main = Some(chat);
                } else {
                    its.push(chat);
                }
            }
            if let Some(main) = &mut main {
                main.preview = preview(&conn, &main.chat.task_id)?;
            }
            let archived_threads: i64 = conn.query_row(
                "SELECT count(*) FROM bot_chats WHERE agent_id = ?1 AND is_main = 0
                     AND deleted_at IS NULL AND archived_at IS NOT NULL",
                [id.as_str()],
                |row| row.get(0),
            )?;
            let closed = bot_chats::closed_for(&conn, &id)?;
            if matches!(closed, Some(ChatClosed::Archived | ChatClosed::Program))
                && main.is_none()
                && its.is_empty()
                && archived_threads == 0
            {
                continue;
            }
            let file_change = conn.query_row(
                "SELECT EXISTS (SELECT 1 FROM bot_file_reviews
                     WHERE agent_id = ?1 AND state = 'open')",
                [id.as_str()],
                |row| row.get(0),
            )?;
            let own_chat = main.as_ref().map(|main| &main.chat.task_id);
            views.push(BotView {
                running: open
                    .going
                    .iter()
                    .filter(|run| run.agent == id && !in_thread(&id, &run.chat))
                    .min_by_key(|run| run.summary)
                    .map(|run| run.doing.clone()),
                asks: open
                    .asks
                    .iter()
                    .filter(|(item, chat)| {
                        !in_thread(&id, chat)
                            && (item.agent_id.as_ref() == Some(&id)
                                || (chat.is_some() && chat.as_ref() == own_chat))
                    })
                    .map(|(item, _)| item.clone())
                    .collect(),
                waits_in: open
                    .waiting
                    .iter()
                    .filter(|w| w.agent == id && !in_thread(&id, &w.chat))
                    .min_by_key(|w| Some(&w.task) != own_chat)
                    .map(|w| w.task.clone()),
                bot: bot_chats::read_bot(&conn, &id)?,
                agent,
                closed,
                main,
                threads: its,
                archived_threads,
                file_change,
            });
        }
        // The lead, the pinned ones, then the newest.
        views.sort_by(|a, b| {
            let key = |view: &BotView| {
                (
                    !view.bot.lead,
                    !view.bot.pinned,
                    std::cmp::Reverse(view.main.as_ref().map_or(0, |main| main.last_at)),
                )
            };
            key(a)
                .cmp(&key(b))
                .then_with(|| a.agent.name.cmp(&b.agent.name))
        });
        Ok(views)
    }

    pub fn chat_view(&self, chat: &TaskId) -> Result<ChatView> {
        let mut conn = self.conn();
        let conn = conn.transaction()?;
        let open = Open::read(&conn)?;
        chat_views(&conn, &open, "c.task_id = ?1", &[chat.as_str()])?
            .pop()
            .ok_or_else(|| crate::StoreError::NotFound(format!("chat {chat}")))
    }

    /// A bot's archived threads, the last archived first.
    pub fn archived_chat_views(&self, agent: &AgentId) -> Result<Vec<ChatView>> {
        let conn = self.conn();
        let open = Open::read(&conn)?;
        let mut views = chat_views(
            &conn,
            &open,
            "c.agent_id = ?1 AND c.is_main = 0 AND c.archived_at IS NOT NULL",
            &[agent.as_str()],
        )?;
        views.sort_by_key(|view| std::cmp::Reverse(view.chat.archived_at));
        Ok(views)
    }

    /// The conversation something belongs to, for the apps that show it. `None` while chats are
    /// off, and for what comes from no conversation.
    pub fn conversation_of(
        &self,
        task: Option<&TaskId>,
        run: Option<&RunId>,
        approval: Option<&zerohead_core::ApprovalId>,
    ) -> Result<Option<BotChat>> {
        Ok(self
            .conn()
            .prepare_cached(
                "SELECT c.* FROM bot_chats c JOIN company_settings s ON s.id = 1 AND s.bot_chats_on
                 WHERE c.deleted_at IS NULL AND c.task_id = coalesce(
                     (SELECT task_id FROM bot_chats WHERE task_id = ?1),
                     (SELECT origin_chat_id FROM runs WHERE id = ?2),
                     (SELECT origin_chat_id FROM approvals WHERE id = ?3),
                     (SELECT origin_chat_id FROM tasks WHERE id = ?1))",
            )?
            .query_row(
                params![
                    task.map(TaskId::as_str),
                    run.map(RunId::as_str),
                    approval.map(zerohead_core::ApprovalId::as_str)
                ],
                chat_from_row,
            )
            .optional()?)
    }

    /// Why nothing can be written to this agent's chats.
    pub fn chat_closed(&self, agent: &AgentId) -> Result<Option<ChatClosed>> {
        bot_chats::closed_for(&self.conn(), agent)
    }

    pub fn chat_run_view(&self, run: &RunId) -> Result<BotRun> {
        let conn = self.conn();
        run_view(&conn, &super::runs::get_run(&conn, run)?)
    }

    /// The last reply of a chat, when it failed or was stopped and can be asked for again now.
    pub fn retry_seq(&self, chat: &TaskId) -> Result<Option<i64>> {
        let conn = self.conn();
        let view = chat_in(&conn, chat)?;
        bot_chats::retry_seq(&conn, &view)
    }

    /// The newest summary of a kind a conversation has, and for the start of a thread whether a
    /// start that was turned off can be used again.
    pub fn chat_summary_view(
        &self,
        chat: &TaskId,
        kind: zerohead_core::SummaryKind,
    ) -> Result<Option<BotSummary>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT s.* FROM chat_summaries s JOIN bot_chats c ON c.task_id = s.chat_task_id
                 WHERE s.chat_task_id = ?1 AND s.kind = ?2
                   AND (s.kind = 'start' OR s.generation = c.generation)
                 ORDER BY s.id DESC LIMIT 1",
                params![chat.as_str(), enum_str(&kind)],
                summary_from_row,
            )
            .optional()?)
    }

    pub fn start_can_return(&self, chat: &BotChat) -> Result<bool> {
        Ok(bot_chats::turned_off_start(&self.conn(), chat)?.is_some())
    }

    /// When an entry was written.
    pub fn entry_time(&self, chat: &TaskId, seq: i64) -> Result<Option<i64>> {
        super::chat_context::said_at(&self.conn(), chat, seq)
    }

    /// The failed replies of a chat after one entry and up to another.
    pub fn failed_replies_between(
        &self,
        chat: &TaskId,
        after: i64,
        through: i64,
    ) -> Result<Vec<RunId>> {
        let conn = self.conn();
        let mut statement = conn.prepare(
            "SELECT ref_id FROM bot_chat_entries WHERE chat_task_id = ?1 AND seq > ?2 AND seq <= ?3
                 AND kind = 'failure' AND ref_type = 'run'",
        )?;
        let runs = statement.query_map(params![chat.as_str(), after, through], |row| {
            get_id(row, "ref_id")
        })?;
        Ok(runs.collect::<rusqlite::Result<_>>()?)
    }

    /// The bot that is the company's lead.
    pub fn lead_bot(&self) -> Result<Option<AgentId>> {
        Ok(self
            .conn()
            .query_row("SELECT agent_id FROM bots WHERE lead = 1", [], |row| {
                get_id(row, "agent_id")
            })
            .optional()?)
    }

    /// Entries with everything their screen draws, in the order given.
    pub fn entry_views(
        &self,
        chat: &BotChat,
        entries: Vec<BotChatEntry>,
    ) -> Result<Vec<EntryView>> {
        let conn = self.conn();
        // Read once for all cards, and only when there is one.
        let open = OnceCell::new();
        entries
            .into_iter()
            .map(|entry| entry_view(&conn, &chat.agent_id, entry, &open))
            .collect()
    }

    /// All words of an entry.
    pub fn entry_words(&self, chat: &TaskId, seq: i64) -> Result<String> {
        let conn = self.conn();
        chat_in(&conn, chat)?;
        conn.query_row(
            &format!(
                "SELECT coalesce({WORDS}, '') FROM {WORDS_FROM}
                 WHERE e.chat_task_id = ?1 AND e.seq = ?2"
            ),
            params![chat.as_str(), seq],
            |row| row.get(0),
        )
        .optional()?
        .ok_or_else(|| crate::StoreError::NotFound(format!("message {seq}")))
    }

    /// What came out of a bot's conversations, newest first: files its runs made, finished work
    /// and starred messages. `after` is the last one of the page before.
    pub fn bot_results(
        &self,
        agent: &AgentId,
        after: Option<(i64, &str)>,
        limit: usize,
    ) -> Result<Vec<(String, BotResultItem, Option<StoredAttachment>)>> {
        let conn = self.conn();
        let mut statement = conn.prepare(
            "SELECT * FROM (
                 SELECT a.created_at AS at, 'file:' || a.id AS key, c.task_id AS chat,
                     (SELECT seq FROM bot_chat_entries WHERE chat_task_id = c.task_id
                         AND ref_type = 'run' AND ref_id = a.run_id LIMIT 1) AS seq, a.id AS id
                 FROM bot_chats c JOIN tasks w ON w.origin_chat_id = c.task_id
                 JOIN attachments a ON a.task_id = w.id
                 WHERE c.agent_id = ?1 AND c.deleted_at IS NULL AND a.agent_id IS NOT NULL
                 UNION ALL
                 SELECT w.updated_at, 'work:' || w.id, c.task_id, NULL, w.id
                 FROM bot_chats c JOIN tasks w ON w.origin_chat_id = c.task_id
                 WHERE c.agent_id = ?1 AND c.deleted_at IS NULL AND w.kind != 'chat'
                     AND w.status = 'done'
                 UNION ALL
                 SELECT s.created_at, 'star:' || s.chat_task_id || ':' || s.seq, c.task_id, s.seq,
                     NULL
                 FROM bot_chats c JOIN bot_chat_stars s ON s.chat_task_id = c.task_id
                 WHERE c.agent_id = ?1 AND c.deleted_at IS NULL)
             WHERE ?2 IS NULL OR (at, key) < (?2, ?3)
             ORDER BY at DESC, key DESC LIMIT ?4",
        )?;
        let rows = statement
            .query_map(
                params![
                    agent.as_str(),
                    after.map(|(at, _)| at),
                    after.map(|(_, key)| key),
                    i64::try_from(limit).unwrap_or(i64::MAX)
                ],
                |row| {
                    Ok((
                        row.get::<_, i64>("at")?,
                        row.get::<_, String>("key")?,
                        get_id::<TaskId>(row, "chat")?,
                        row.get::<_, Option<i64>>("seq")?,
                        row.get::<_, Option<String>>("id")?,
                    ))
                },
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut items = Vec::with_capacity(rows.len());
        for (at, key, chat, seq, id) in rows {
            let thread = source_view(&conn, &chat)?
                .filter(|chat| !chat.is_main)
                .map(|chat| chat.title);
            let (mut file, mut task) = (None, None);
            let (kind, title) = if key.starts_with("file:") {
                let stored = conn.query_row(
                    "SELECT * FROM attachments WHERE id = ?1",
                    [&id],
                    super::attachments::read_stored_attachment,
                )?;
                let title = stored.attachment.title.clone();
                file = Some(stored);
                (BotResultKind::File, title)
            } else if key.starts_with("work:") {
                let found: BotTask = conn.query_row(
                    &format!("SELECT t.id AS task_id, {TASK} FROM tasks t WHERE t.id = ?1"),
                    [&id],
                    task_from_row,
                )?;
                let title = found.title.clone();
                task = Some(found);
                (BotResultKind::Work, title)
            } else {
                let words: String = conn.query_row(
                    &format!(
                        "SELECT coalesce({WORDS}, '') FROM {WORDS_FROM}
                         WHERE e.chat_task_id = ?1 AND e.seq = ?2"
                    ),
                    params![chat.as_str(), seq],
                    |row| row.get(0),
                )?;
                (BotResultKind::Star, one_line(&words, QUOTE_CHARS))
            };
            let attachment: Option<Attachment> = file.as_ref().map(|f| f.attachment.clone());
            items.push((
                key,
                BotResultItem {
                    kind,
                    at,
                    title,
                    task_id: chat,
                    thread,
                    seq,
                    attachment,
                    task,
                },
                file,
            ));
        }
        Ok(items)
    }
}
