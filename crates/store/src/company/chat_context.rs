//! What a run of a conversation may be given of it (`plan/51` §4.2 and §7, appendices C and H).
//!
//! Everything is read from the conversation's entries, by the generation they were written in and
//! the trust their writer had then. The words of a prompt are the engine's.

use std::collections::HashMap;

use rusqlite::{Connection, OptionalExtension, Row, params};
use zerohead_core::{AgentId, HandoffReply, RunId, SlashInvocation, TaskId, TaskStatus};

use super::attachments::{StoredAttachment, read_stored_attachment};
use super::bot_chats::{BotChat, BotChatEntry, ContextSource, chat_in, entry_from_row};
use super::chat_summaries::START_MAX_CHARS;
use super::{CompanyDb, tasks};
use crate::db::{get_enum, get_id, get_opt_id};
use crate::{Result, StoreError};

/// The newest messages a prompt shows, whichever is reached first (`plan/51` §7).
pub const WINDOW_MESSAGES: usize = 24;
pub const WINDOW_CHARS: usize = 24_000;

/// One message of a conversation with its words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatLine {
    pub entry: BotChatEntry,
    pub text: String,
    /// The agent that said it. Empty for the owner's words.
    pub agent: Option<AgentId>,
    /// The bot of this chat said it, and not another agent.
    pub own: bool,
    /// The number of the thread these words were brought over from.
    pub source_number: Option<i64>,
    /// The number of the task a result is from.
    pub work_number: Option<i64>,
    /// Another bot was asked for this result, and what for.
    pub reply: Option<HandoffReply>,
    /// The `/` command the owner sent it with.
    pub invocation: Option<SlashInvocation>,
}

/// What a thread starts from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChatStart {
    /// A summary, the bot's own brief, or the owner's words, as `source` says. `at` is when the
    /// summarised talk ended.
    Text {
        source: ContextSource,
        text: String,
        at: Option<i64>,
    },
    /// There is no summary, so these are the newest messages up to the fixed place, oldest first.
    /// The oldest one can be longer than [`START_MAX_CHARS`].
    Messages { lines: Vec<ChatLine>, at: i64 },
}

/// A conversation as one of its runs may know it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatForRun {
    pub chat: BotChat,
    pub number: i64,
    pub start: Option<ChatStart>,
    /// What the run was started for, in order. Empty when no message started it.
    pub inputs: Vec<ChatLine>,
    /// The newest messages before that, oldest first. When there is only one, it can be longer
    /// than [`WINDOW_CHARS`].
    pub older: Vec<ChatLine>,
    /// Messages of this generation are missing between the summary and `older`.
    pub left_out: bool,
    /// The messages the inputs reply to, by their place.
    pub quoted: HashMap<i64, ChatLine>,
}

/// One task the bot still has to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenWork {
    pub number: i64,
    /// Empty for work of another conversation: its title could say what was said there.
    pub title: Option<String>,
    pub status: TaskStatus,
    pub running: bool,
}

/// What a thread does, in one word.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThreadStatus {
    NotSent,
    Working,
    /// An approval or a question for the owner is open.
    NeedsOwner,
    /// Something waits there to run.
    Waiting,
    Failed,
    Stopped,
    Done,
}

/// A thread as the main chat may know it. Nothing that was said in it is in here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThreadView {
    pub task_id: TaskId,
    pub number: i64,
    /// Only a name the bot gave itself.
    pub name: Option<String>,
    pub status: ThreadStatus,
    pub last_at: i64,
    /// What its runs cost so far, estimates included.
    pub cost_e7: i64,
    /// Some of its runs have no price.
    pub unpriced: bool,
    pub archived: bool,
    /// Its run that is going.
    pub running: Option<RunId>,
    /// The bot waits until the owner brings its result over or dismisses it.
    pub held: bool,
}

/// The kinds a model is given as things that were said.
const SAID: &str = "('owner', 'reply', 'message', 'brought', 'result')";

/// Everything a model may be given of a conversation as `e`, with its words. Another agent's words
/// from a time of low trust are never in it. A message of the owner can be only its files. An owner's message that still waits, also in a retry,
/// belongs to a later run.
fn said_sql(columns: &str) -> String {
    format!(
        "SELECT {columns} FROM bot_chat_entries e
         JOIN bot_chats c ON c.task_id = e.chat_task_id
         LEFT JOIN task_comments m ON e.ref_type = 'comment' AND m.id = e.ref_id
         LEFT JOIN runs r ON e.ref_type = 'run' AND r.id = e.ref_id
         WHERE (e.kind IN {SAID} OR (e.kind = 'failure' AND r.status = 'cancelled'))
           AND (e.kind = 'owner' OR trim({WORDS}, ' ' || char(9, 10, 13)) <> '')
           AND (e.low_trust = 0 OR e.kind = 'result'
               OR (e.kind IN ('reply', 'message', 'failure') AND {AGENT} IS c.agent_id))
           AND NOT EXISTS (SELECT 1 FROM wake_causes w
               WHERE w.source_kind IN ('comment', 'report') AND w.source_id = m.id
                 AND (w.state = 'pending' OR EXISTS (SELECT 1 FROM run_causes rc
                     JOIN wake_causes again ON again.parent_run_id = rc.run_id
                     WHERE rc.cause_id = w.id AND again.state = 'pending'
                       AND again.origin IN ('fallback', 'retry'))))"
    )
}

/// Of another bot with low trust only that it has finished. Otherwise the bot that asked would wait
/// for an answer that is there.
const WORDS: &str = "iif(e.kind = 'result' AND e.low_trust AND r.agent_id IS NOT c.agent_id,
    'It is done. The answer is not given to you, because that bot has low trust. The owner sees it in this chat.',
    coalesce(e.text, m.body, r.result_text, ''))";
/// A message a bot sent into its thread has only the run it was sent from.
const AGENT: &str = "coalesce(r.agent_id, iif(m.author LIKE 'agent:%', substr(m.author, 7), NULL),
    iif(e.kind = 'message', (SELECT agent_id FROM runs WHERE id = e.run_id), NULL))";

fn line_columns() -> String {
    format!(
        "e.*, 0 AS starred, {WORDS} AS words, {AGENT} AS agent, c.agent_id AS bot,
         m.invocation_json AS invocation, (SELECT number FROM tasks WHERE id = e.source_chat_id)
         AS source_number,
         iif(e.kind = 'result', (SELECT t.number FROM runs w JOIN tasks t ON t.id = w.task_id
             WHERE w.id = e.run_id), NULL) AS work_number,
         iif(e.kind = 'result', (SELECT a.reply FROM handoff_asks a WHERE a.id = CASE e.ref_type
             WHEN 'run' THEN (SELECT h.id FROM handoffs h WHERE h.task_id = r.task_id
                 AND h.kind = 'ask' AND h.state != 'replaced')
             WHEN 'handoff' THEN substr(e.ref_id, 1, instr(e.ref_id, ':') - 1)
             WHEN 'ask' THEN e.ref_id END), NULL) AS asked_reply"
    )
}

fn line_from_row(row: &Row<'_>) -> rusqlite::Result<ChatLine> {
    let agent: Option<AgentId> = get_opt_id(row, "agent")?;
    let bot: AgentId = get_id(row, "bot")?;
    let entry = entry_from_row(row)?;
    Ok(ChatLine {
        own: agent.as_ref() == Some(&bot),
        text: row.get("words")?,
        source_number: row.get("source_number")?,
        work_number: row.get("work_number")?,
        reply: row
            .get::<_, Option<String>>("asked_reply")?
            .as_deref()
            .and_then(zerohead_core::parse_enum),
        invocation: tasks::parse_invocation(row.get("invocation")?, "invocation")?,
        agent,
        entry,
    })
}

/// A stretch of one generation of a conversation: after `after`, up to and with `through`.
#[derive(Clone, Copy)]
pub(super) struct Stretch<'a> {
    pub chat: &'a TaskId,
    pub generation: i64,
    pub after: i64,
    pub through: i64,
    /// Without the bot's own words from a time of low trust. They stay in their conversation.
    pub shared: bool,
}

/// The messages of a stretch, newest first, for as long as `more` takes them. Not among them is
/// what `except` was started for.
pub(super) fn newest_lines(
    conn: &Connection,
    stretch: Stretch<'_>,
    except: Option<&RunId>,
    mut more: impl FnMut(&ChatLine) -> bool,
) -> Result<Vec<ChatLine>> {
    let mut statement = conn.prepare_cached(&format!(
        "{} AND e.chat_task_id = ?1 AND e.generation = ?2 AND e.seq > ?3 AND e.seq <= ?4
           AND (?5 = 0 OR e.low_trust = 0)
           AND NOT EXISTS (SELECT 1 FROM bot_chat_run_inputs i WHERE i.run_id = ?6
               AND i.chat_task_id = e.chat_task_id AND i.seq = e.seq)
         ORDER BY e.seq DESC",
        said_sql(&line_columns())
    ))?;
    let mut rows = statement.query(params![
        stretch.chat.as_str(),
        stretch.generation,
        stretch.after,
        stretch.through,
        stretch.shared,
        except.map(RunId::as_str),
    ])?;
    let mut lines = Vec::new();
    while let Some(row) = rows.next()? {
        let line = line_from_row(row)?;
        if !more(&line) {
            break;
        }
        lines.push(line);
    }
    Ok(lines)
}

/// The place and length of each message of a stretch, newest first, without reading its words.
pub(super) fn lengths(conn: &Connection, stretch: Stretch<'_>) -> Result<Vec<(i64, usize, bool)>> {
    let mut statement = conn.prepare_cached(&format!(
        "{} AND e.chat_task_id = ?1 AND e.generation = ?2 AND e.seq > ?3 AND e.seq <= ?4
         ORDER BY e.seq DESC",
        said_sql(&format!("e.seq, length({WORDS}), e.low_trust"))
    ))?;
    let rows = statement.query_map(
        params![
            stretch.chat.as_str(),
            stretch.generation,
            stretch.after,
            stretch.through
        ],
        |row| {
            let chars: i64 = row.get(1)?;
            Ok((
                row.get(0)?,
                usize::try_from(chars).unwrap_or(usize::MAX),
                row.get(2)?,
            ))
        },
    )?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Counts what of a conversation is still in the window, newest first.
#[derive(Default)]
pub(super) struct Window {
    messages: usize,
    chars: usize,
}

impl Window {
    /// Whether a message of this length is still in it, whole.
    pub(super) fn takes(&mut self, chars: usize) -> bool {
        if self.messages >= WINDOW_MESSAGES || self.chars.saturating_add(chars) > WINDOW_CHARS {
            // What is older than a message that is out is out too.
            self.messages = WINDOW_MESSAGES;
            return false;
        }
        self.messages += 1;
        self.chars += chars;
        true
    }
}

/// The newest messages of a stretch whose lengths fit `limit`, oldest first. When not even the
/// newest fits, it is the only one and the caller shortens it.
pub(super) fn up_to(
    conn: &Connection,
    stretch: Stretch<'_>,
    limit: usize,
) -> Result<(Vec<ChatLine>, bool)> {
    let (mut used, mut cut) = (0, false);
    let mut lines = newest_lines(conn, stretch, None, |line| {
        let first = used == 0;
        let chars = line.text.chars().count();
        used += chars;
        cut = used > limit && !first;
        !cut
    })?;
    lines.reverse();
    Ok((lines, cut))
}

/// When an entry was written. An empty chat has none.
pub(super) fn said_at(conn: &Connection, chat: &TaskId, seq: i64) -> Result<Option<i64>> {
    Ok(conn
        .query_row(
            "SELECT created_at FROM bot_chat_entries WHERE chat_task_id = ?1 AND seq = ?2",
            params![chat.as_str(), seq],
            |row| row.get(0),
        )
        .optional()?)
}

fn start_of(conn: &Connection, chat: &BotChat) -> Result<Option<ChatStart>> {
    let at = match &chat.source {
        Some(place) => said_at(conn, &place.chat, place.through_seq)?,
        None => None,
    };
    let text = chat.context_text.as_deref().map(str::trim);
    if let Some(text) = text.filter(|text| !text.is_empty())
        && chat.context_source != ContextSource::None
    {
        return Ok(Some(ChatStart::Text {
            source: chat.context_source,
            text: text.to_owned(),
            at,
        }));
    }
    if chat.context_source == ContextSource::Summary
        && chat.source.is_none()
        && let Some(words) = super::chat_parity::reference(conn, &chat.task_id)?
    {
        let mut newest: Vec<_> = words.chars().rev().take(START_MAX_CHARS).collect();
        newest.reverse();
        return Ok(Some(ChatStart::Text {
            source: ContextSource::Summary,
            text: newest.into_iter().collect(),
            at: None,
        }));
    }
    let (ContextSource::Summary, Some(place), Some(at)) = (chat.context_source, &chat.source, at)
    else {
        return Ok(None);
    };
    let (lines, _) = up_to(
        conn,
        Stretch {
            chat: &place.chat,
            generation: place.generation,
            after: 0,
            through: place.through_seq,
            shared: true,
        },
        START_MAX_CHARS,
    )?;
    Ok((!lines.is_empty()).then_some(ChatStart::Messages { lines, at }))
}

impl CompanyDb {
    /// Mandatory input for a single message, before accepting it. The same renderer
    /// will check the final prompt again at launch, including any other waiting input.
    pub fn chat_draft(&self, send: &super::ChatSend<'_>) -> Result<ChatForRun> {
        let conn = self.conn();
        let chat = chat_in(&conn, send.chat)?;
        let number = conn.query_row(
            "SELECT number FROM tasks WHERE id=?",
            [send.chat.as_str()],
            |r| r.get(0),
        )?;
        let mut quoted = HashMap::new();
        if let Some(seq) = send.reply_to_seq {
            let one = Stretch {
                chat: send.chat,
                generation: send.generation,
                after: seq.saturating_sub(1),
                through: seq,
                shared: false,
            };
            if let Some(line) = newest_lines(&conn, one, None, |_| true)?.pop() {
                quoted.insert(seq, line);
            }
        }
        let entry = super::BotChatEntry {
            chat: send.chat.clone(),
            seq: chat.last_seq + 1,
            generation: send.generation,
            kind: zerohead_core::BotEntryKind::Owner,
            points_to: None,
            text: None,
            source_chat: None,
            run_id: None,
            reply_to_seq: send.reply_to_seq,
            low_trust: false,
            starred: false,
            created_at: zerohead_core::now_ms(),
        };
        let line = ChatLine {
            entry,
            text: send.body.to_owned(),
            agent: None,
            own: false,
            source_number: None,
            work_number: None,
            reply: None,
            invocation: send.invocation.cloned(),
        };
        Ok(ChatForRun {
            start: start_of(&conn, &chat)?,
            chat,
            number,
            inputs: vec![line],
            older: vec![],
            left_out: false,
            quoted,
        })
    }

    /// The conversation a run talks in, as it was when the run was admitted. An error means that
    /// the run cannot know what it may say, so it must not start.
    pub fn chat_for_run(&self, run: &RunId) -> Result<ChatForRun> {
        let mut conn = self.conn();
        // One moment for all of it.
        let conn = conn.transaction()?;
        let (id, through): (TaskId, Option<i64>) = conn
            .query_row(
                "SELECT task_id, chat_through_seq FROM runs WHERE id = ?1 AND task_id IS NOT NULL",
                [run.as_str()],
                |row| Ok((get_id(row, "task_id")?, row.get(1)?)),
            )
            .optional()?
            .ok_or_else(|| StoreError::NotFound(format!("conversation of run {run}")))?;
        let chat = chat_in(&conn, &id)?;
        let through = through.unwrap_or(chat.last_seq);
        let number: i64 = conn.query_row(
            "SELECT number FROM tasks WHERE id = ?1",
            [id.as_str()],
            |row| row.get(0),
        )?;

        let mut statement = conn.prepare(&format!(
            "{} AND EXISTS (SELECT 1 FROM bot_chat_run_inputs i WHERE i.run_id = ?1
                AND i.chat_task_id = e.chat_task_id AND i.seq = e.seq)
             AND e.chat_task_id = ?2 AND e.generation = ?3 ORDER BY e.seq",
            said_sql(&line_columns())
        ))?;
        let inputs = statement
            .query_map(
                params![run.as_str(), id.as_str(), chat.generation],
                line_from_row,
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        drop(statement);

        let now = Stretch {
            chat: &id,
            generation: chat.generation,
            after: chat.context_from_seq,
            through,
            shared: false,
        };
        let mut window = Window::default();
        let mut oldest_out = None;
        let mut older = newest_lines(&conn, now, Some(run), |line| {
            let inside = window.takes(line.text.chars().count());
            if !inside {
                oldest_out = Some(line.clone());
            }
            inside
        })?;
        let out = oldest_out.as_ref().map(|line| line.entry.seq);
        if older.is_empty() {
            older.extend(oldest_out);
        }
        older.reverse();

        let mut quoted = HashMap::new();
        for seq in inputs.iter().filter_map(|line| line.entry.reply_to_seq) {
            let one = Stretch {
                after: seq.max(chat.context_from_seq + 1) - 1,
                through: seq,
                ..now
            };
            if let Some(line) = newest_lines(&conn, one, None, |_| true)?.pop() {
                quoted.insert(seq, line);
            }
        }
        Ok(ChatForRun {
            start: start_of(&conn, &chat)?,
            left_out: out
                .is_some_and(|seq| chat.summary.is_none() || seq > chat.summary_through_seq),
            chat,
            number,
            inputs,
            older,
            quoted,
        })
    }

    /// The files of a conversation that a run of it may know: those of its generation, and none
    /// that came with a message for a later run.
    pub fn chat_files_for_run(&self, run: &RunId) -> Result<Vec<StoredAttachment>> {
        self.chat_files(Some(run), None)
    }

    /// An ordinary reply also sees earlier files from the same generation.
    /// Answer only gets just the new uploads, still staged on the server.
    pub fn chat_files_for_draft(&self, chat: &BotChat) -> Result<Vec<StoredAttachment>> {
        if chat.answer_only {
            return Ok(Vec::new());
        }
        self.chat_files(None, Some(&chat.task_id))
    }

    fn chat_files(
        &self,
        run: Option<&RunId>,
        draft: Option<&TaskId>,
    ) -> Result<Vec<StoredAttachment>> {
        let conn = self.conn();
        let mut statement = conn.prepare(
            "WITH own AS (
                SELECT id, task_id, answer_only, chat_through_seq FROM runs WHERE id=?1
                UNION ALL SELECT NULL, ?2, 0, NULL WHERE ?1 IS NULL
             )
             SELECT a.* FROM own JOIN bot_chats c ON c.task_id = own.task_id
             JOIN attachments a ON a.task_id = c.task_id
             LEFT JOIN bot_chat_entries e ON e.chat_task_id = c.task_id
                 AND e.ref_type = 'comment' AND e.ref_id = a.comment_id
             LEFT JOIN runs r ON r.id = a.run_id
             WHERE (NOT own.answer_only OR EXISTS (
                 SELECT 1 FROM bot_chat_run_inputs i WHERE i.run_id = own.id
                    AND i.chat_task_id = c.task_id AND i.seq = e.seq)) AND CASE
                 WHEN a.comment_id IS NOT NULL THEN e.generation = c.generation
                     AND e.seq <= coalesce(own.chat_through_seq, c.last_seq)
                 WHEN a.run_id IS NOT NULL
                     THEN coalesce(r.origin_chat_generation, c.generation) = c.generation
                 ELSE a.created_at >= coalesce((SELECT created_at FROM bot_chat_entries
                     WHERE chat_task_id = c.task_id AND seq = c.context_from_seq), 0) END
             ORDER BY a.created_at, a.id",
        )?;
        let files = statement.query_map(
            params![run.map(RunId::as_str), draft.map(TaskId::as_str)],
            read_stored_attachment,
        )?;
        Ok(files.collect::<rusqlite::Result<_>>()?)
    }

    /// The newest open tasks of a bot, for its main chat. Of work that belongs to another
    /// conversation only the number and the state are in it.
    pub fn open_work(&self, agent: &AgentId, chat: &TaskId, limit: usize) -> Result<Vec<OpenWork>> {
        let conn = self.conn();
        let mut statement = conn.prepare(
            "SELECT number, iif(coalesce(origin_chat_id, ?2) = ?2, title, NULL) AS title, status,
                 checkout_run_id IS NOT NULL AS running
             FROM tasks WHERE assignee_agent_id = ?1 AND kind NOT IN ('chat', 'personal')
               AND status NOT IN ('done', 'cancelled')
             ORDER BY updated_at DESC, id DESC LIMIT ?3",
        )?;
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let work = statement.query_map(params![agent.as_str(), chat.as_str(), limit], |row| {
            Ok(OpenWork {
                number: row.get("number")?,
                title: row.get("title")?,
                status: get_enum(row, "status")?,
                running: row.get("running")?,
            })
        })?;
        Ok(work.collect::<rusqlite::Result<_>>()?)
    }

    /// The newest threads under a main chat that are not archived, or those that are, and what
    /// they do.
    pub fn thread_views(
        &self,
        main: &TaskId,
        archived: bool,
        limit: usize,
    ) -> Result<Vec<ThreadView>> {
        let conn = self.conn();
        // Its own talk, and everything that came from it.
        const ITS_RUNS: &str = "SELECT * FROM runs WHERE task_id = c.task_id
            OR origin_chat_id = c.task_id";
        const ITS_TASKS: &str = "SELECT id FROM tasks WHERE id = c.task_id
            OR origin_chat_id = c.task_id";
        let mut statement = conn.prepare(&format!(
            "SELECT c.task_id, t.number, iif(c.title_source = 'bot', t.title, NULL) AS name,
                 coalesce(t.last_message_at, t.updated_at) AS last_at,
                 CASE
                     WHEN EXISTS (SELECT 1 FROM ({ITS_RUNS}) WHERE status IN ('queued', 'running'))
                         THEN 'working'
                     WHEN EXISTS (SELECT 1 FROM approvals WHERE status = 'pending'
                             AND (origin_chat_id = c.task_id OR task_id = c.task_id))
                         OR EXISTS (SELECT 1 FROM inbox_items WHERE done_at IS NULL
                             AND kind IN ('question', 'action_needed', 'decision')
                             AND task_id IN ({ITS_TASKS}))
                         THEN 'owner'
                     WHEN EXISTS (SELECT 1 FROM wakeups WHERE status = 'pending'
                             AND task_id IN ({ITS_TASKS}))
                         THEN 'waiting'
                     ELSE coalesce((SELECT status FROM ({ITS_RUNS}) WHERE purpose IS NOT 'summary'
                         ORDER BY id DESC LIMIT 1), iif(c.last_seq = 0, 'not_sent', 'succeeded'))
                 END AS state,
                 (SELECT coalesce(sum(coalesce(cost_e7, estimated_cost_e7, 0)), 0)
                  FROM ({ITS_RUNS})) AS cost_e7,
                 EXISTS (SELECT 1 FROM ({ITS_RUNS}) WHERE started_at IS NOT NULL
                     AND finished_at IS NOT NULL AND cost_e7 IS NULL
                     AND estimated_cost_e7 IS NULL) AS unpriced,
                 (SELECT id FROM ({ITS_RUNS}) WHERE status IN ('queued', 'running')
                  ORDER BY id LIMIT 1) AS running,
                 EXISTS (SELECT 1 FROM handoffs WHERE thread_id = c.task_id AND state = 'held')
                     AS held
             FROM bot_chats c JOIN tasks t ON t.id = c.task_id
             WHERE c.main_task_id = ?1 AND (c.archived_at IS NOT NULL) = ?3
               AND c.deleted_at IS NULL
             ORDER BY last_at DESC, t.id DESC LIMIT ?2"
        ))?;
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let threads = statement.query_map(params![main.as_str(), limit, archived], |row| {
            let state: String = row.get("state")?;
            Ok(ThreadView {
                task_id: get_id(row, "task_id")?,
                number: row.get("number")?,
                name: row.get("name")?,
                status: match state.as_str() {
                    "not_sent" => ThreadStatus::NotSent,
                    "working" => ThreadStatus::Working,
                    "owner" => ThreadStatus::NeedsOwner,
                    "waiting" => ThreadStatus::Waiting,
                    "succeeded" => ThreadStatus::Done,
                    "cancelled" => ThreadStatus::Stopped,
                    _ => ThreadStatus::Failed,
                },
                last_at: row.get("last_at")?,
                cost_e7: row.get("cost_e7")?,
                unpriced: row.get("unpriced")?,
                archived,
                running: get_opt_id(row, "running")?,
                held: row.get("held")?,
            })
        })?;
        Ok(threads.collect::<rusqlite::Result<_>>()?)
    }
}
