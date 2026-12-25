//! Summaries of a conversation (`plan/51` §4.2 and §7, appendix C, company migration `0048`).
//!
//! There are two: of messages that left the window of a prompt, and of the main chat for the start
//! of a thread. Each is one run without tools for one range of messages. The range is tried once,
//! and only the owner can ask for it again, so a summary that keeps failing costs one run.
//!
//! None is made while chats are off, and what was said before they were switched on never asks for
//! one. A summary makes no other one, wakes nobody and is nobody's answer.

use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};
use zerohead_core::{Purpose, Run, RunId, RunStatus, TaskId, WakeReason, WakeupId, enum_str};
pub use zerohead_core::{RunRefusal, SummaryKind, SummaryProblem, SummaryState};

use super::CompanyDb;
use super::bot_chats::{
    self, BotChat, BotEntryKind, BotEntryRef, ContextSource, NewEntry, append_in, chat_in, chat_opt,
};
use super::chat_context::{ChatLine, Stretch, WINDOW_CHARS, Window, lengths, up_to};
use super::roots::Start;
use super::run_lanes::chats_on;
use super::wakeups::{self, Eligibility, Input, START_KIND};
use crate::db::{get_enum, get_id, get_opt_id};
use crate::{Result, StoreError};

/// How much must have left the window before it is summarised.
const NEW_CHARS: usize = 12_000;
/// How much one summary reads at most. What is left waits for the next one.
const RANGE_CHARS: usize = WINDOW_CHARS;
/// The longest summary of older messages, and of the start of a thread.
pub const SUMMARY_MAX_CHARS: usize = 4_000;
pub const START_MAX_CHARS: usize = 2_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatSummary {
    pub id: i64,
    /// The conversation that uses it.
    pub chat: TaskId,
    pub kind: SummaryKind,
    /// The conversation it is about.
    pub source: TaskId,
    pub generation: i64,
    pub from_seq: i64,
    pub through_seq: i64,
    pub covers_seq: Option<i64>,
    pub root_id: Option<String>,
    pub run_id: Option<RunId>,
    pub state: SummaryState,
    pub problem: Option<SummaryProblem>,
    pub text: Option<String>,
    pub created_at: i64,
    pub ended_at: Option<i64>,
}

/// What the run of a summary reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SummaryWork {
    pub kind: SummaryKind,
    /// The summary that is there already and goes into the new one.
    pub before: Option<String>,
    /// Oldest first. A single one can be longer than what a summary normally reads.
    pub lines: Vec<ChatLine>,
    /// There are messages between `before` and `lines` that are not in here.
    pub left_out: bool,
    pub max_chars: usize,
}

fn from_row(row: &Row<'_>) -> rusqlite::Result<ChatSummary> {
    let problem: Option<String> = row.get("reason")?;
    Ok(ChatSummary {
        id: row.get("id")?,
        chat: get_id(row, "chat_task_id")?,
        kind: get_enum(row, "kind")?,
        source: get_id(row, "source_chat_id")?,
        generation: row.get("generation")?,
        from_seq: row.get("from_seq")?,
        through_seq: row.get("through_seq")?,
        covers_seq: row.get("covers_seq")?,
        root_id: row.get("root_id")?,
        run_id: get_opt_id(row, "run_id")?,
        state: get_enum(row, "state")?,
        problem: problem.and_then(|problem| zerohead_core::parse_enum(&problem)),
        text: row.get("text")?,
        created_at: row.get("created_at")?,
        ended_at: row.get("ended_at")?,
    })
}

fn by_id(conn: &Connection, id: i64) -> Result<ChatSummary> {
    conn.query_row("SELECT * FROM chat_summaries WHERE id = ?1", [id], from_row)
        .optional()?
        .ok_or_else(|| StoreError::NotFound(format!("summary {id}")))
}

fn has_open(conn: &Connection, chat: &TaskId) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM chat_summaries
             WHERE chat_task_id = ?1 AND state IN ('waiting', 'running'))",
        [chat.as_str()],
        |row| row.get(0),
    )?)
}

/// One range somebody wants summarised.
struct Wanted<'a> {
    chat: &'a BotChat,
    kind: SummaryKind,
    source: &'a TaskId,
    generation: i64,
    from_seq: i64,
    through_seq: i64,
}

/// Keeps the range as asked for and queues its one run.
fn ask(conn: &Connection, wanted: &Wanted<'_>, start: Start<'_>, now: i64) -> Result<()> {
    conn.execute(
        "INSERT INTO chat_summaries (chat_task_id, kind, source_chat_id, generation, from_seq,
             through_seq, state, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'waiting', ?7)",
        params![
            wanted.chat.task_id.as_str(),
            enum_str(&wanted.kind),
            wanted.source.as_str(),
            wanted.generation,
            wanted.from_seq,
            wanted.through_seq,
            now,
        ],
    )?;
    let id = conn.last_insert_rowid();
    if !queue(conn, wanted.chat, wanted.kind, id, start, now)? {
        // The bot cannot be woken at all, so nothing was tried.
        conn.execute("DELETE FROM chat_summaries WHERE id = ?1", [id])?;
    }
    Ok(())
}

fn queue(
    conn: &Connection,
    chat: &BotChat,
    kind: SummaryKind,
    id: i64,
    start: Start<'_>,
    now: i64,
) -> Result<bool> {
    let source = match kind {
        SummaryKind::Older => "summary",
        SummaryKind::Start => START_KIND,
    };
    let key = id.to_string();
    wakeups::insert(
        conn,
        &chat.agent_id,
        Some(&chat.task_id),
        WakeReason::Comment,
        now,
        Eligibility::Live,
        Input::new(start, source, &key),
    )?;
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM wake_causes
             WHERE source_kind = ?1 AND source_id = ?2 AND state = 'pending')",
        [source, &key],
        |row| row.get(0),
    )?)
}

/// After a reply that ended well: asks for a summary when enough left the window since the last
/// message a summary was asked for. It is made after the reply, so the owner does not wait for it.
pub(super) fn after_reply(tx: &Transaction<'_>, run: &Run, now: i64) -> Result<()> {
    if run.status != RunStatus::Succeeded || run.purpose != Some(Purpose::Chat) || !chats_on(tx)? {
        return Ok(());
    }
    let Some(chat) = run
        .task_id
        .as_ref()
        .map(|id| chat_opt(tx, id))
        .transpose()?
        .flatten()
    else {
        return Ok(());
    };
    // The last run of a start may only answer. A start with one run left keeps it for an answer.
    let may_ask: bool = tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM runs r JOIN roots o ON o.id = r.root_id
             WHERE r.id = ?1 AND r.final_answer = 0 AND r.origin_chat_generation = ?2
               AND NOT (o.bounded AND (o.held OR o.used >= o.allowed - 1)))",
        params![run.id.as_str(), chat.generation],
        |row| row.get(0),
    )?;
    if !may_ask || chat.archived_at.is_some() || has_open(tx, &chat.task_id)? {
        return Ok(());
    }
    let asked: i64 = tx.query_row(
        "SELECT coalesce(max(through_seq), 0) FROM chat_summaries
         WHERE chat_task_id = ?1 AND kind = 'older' AND generation = ?2",
        params![chat.task_id.as_str(), chat.generation],
        |row| row.get(0),
    )?;
    let after = asked
        .max(chat.summary_through_seq)
        .max(chat.context_from_seq);
    let mut window = Window::default();
    let mut left: Vec<(i64, usize)> = lengths(
        tx,
        Stretch {
            chat: &chat.task_id,
            generation: chat.generation,
            after,
            through: chat.last_seq,
            shared: false,
        },
    )?
    .into_iter()
    .filter(|(_, chars, _)| !window.takes(*chars))
    // A summary does not read them, so they do not ask for one either.
    .filter(|(_, _, low_trust)| !low_trust)
    .map(|(seq, chars, _)| (seq, chars))
    .collect();
    if left.iter().map(|(_, chars)| chars).sum::<usize>() < NEW_CHARS {
        return Ok(());
    }
    left.reverse();
    let mut chars = 0;
    let through = left
        .iter()
        .enumerate()
        .take_while(|(place, (_, more))| {
            chars += more;
            *place == 0 || chars <= RANGE_CHARS
        })
        .last()
        .map_or(after, |(_, (seq, _))| *seq);
    ask(
        tx,
        &Wanted {
            chat: &chat,
            kind: SummaryKind::Older,
            source: &chat.task_id,
            generation: chat.generation,
            from_seq: after + 1,
            through_seq: through,
        },
        Start::Run(&run.id),
        now,
    )
}

/// The owner asks for a summary of everything since the last one. `false`: there is nothing. It is
/// an instruction of his, so it has a start of its own.
pub(super) fn ask_now(tx: &Transaction<'_>, chat: &BotChat, now: i64) -> Result<bool> {
    if has_open(tx, &chat.task_id)? {
        return Err(StoreError::Conflict(
            "A summary of this chat is being made already.".into(),
        ));
    }
    let after = chat.summary_through_seq.max(chat.context_from_seq);
    let newest = lengths(
        tx,
        Stretch {
            chat: &chat.task_id,
            generation: chat.generation,
            after,
            through: chat.last_seq,
            shared: false,
        },
    )?
    .into_iter()
    .find(|(_, chars, low_trust)| *chars > 0 && !low_trust);
    let Some((through, ..)) = newest else {
        return Ok(false);
    };
    // The same range may have failed before. This is the owner asking again.
    tx.execute(
        "DELETE FROM chat_summaries WHERE chat_task_id = ?1 AND source_chat_id = ?1
             AND generation = ?2 AND from_seq = ?3 AND through_seq = ?4
             AND state IN ('failed', 'stopped')",
        params![chat.task_id.as_str(), chat.generation, after + 1, through],
    )?;
    ask(
        tx,
        &Wanted {
            chat,
            kind: SummaryKind::Older,
            source: &chat.task_id,
            generation: chat.generation,
            from_seq: after + 1,
            through_seq: through,
        },
        Start::Instruction,
        now,
    )?;
    if has_open(tx, &chat.task_id)? {
        Ok(true)
    } else {
        Err(StoreError::Conflict(
            "This bot cannot make a summary now.".into(),
        ))
    }
}

/// The newest summary of the main chat that holds nothing said after the fixed place.
fn earlier_summary(
    conn: &Connection,
    source: &TaskId,
    generation: i64,
    through: i64,
    except: Option<i64>,
) -> Result<Option<(i64, String)>> {
    Ok(conn
        .query_row(
            "SELECT covers_seq, text FROM chat_summaries
             WHERE source_chat_id = ?1 AND generation = ?2 AND state = 'done'
               AND covers_seq <= ?3 AND id IS NOT ?4
             ORDER BY covers_seq DESC, id DESC LIMIT 1",
            params![source.as_str(), generation, through, except],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?)
}

/// Before the first reply of a thread the owner opened: asks for the summary it starts from,
/// unless there is one that fits. It is charged to `root`, the start of that first message. Every
/// input of a chat comes through here, so no way into a thread can forget it.
pub(super) fn before_first_reply(
    conn: &Connection,
    thread: &TaskId,
    root: &str,
    now: i64,
) -> Result<()> {
    if !chats_on(conn)? {
        return Ok(());
    }
    let Some(chat) = chat_opt(conn, thread)? else {
        return Ok(());
    };
    if chat.context_source != ContextSource::Summary || chat.context_text.is_some() {
        return Ok(());
    };
    let asked: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM chat_summaries WHERE chat_task_id = ?1 AND kind = 'start')",
        [thread.as_str()],
        |row| row.get(0),
    )?;
    // A start with two runs left needs them for the answer.
    let short: bool = conn.query_row(
        "SELECT bounded AND used >= allowed - 2 FROM roots WHERE id = ?1",
        [root],
        |row| row.get(0),
    )?;
    if asked || short || has_open(conn, thread)? {
        return Ok(());
    }
    let Some(place) = &chat.source else {
        if super::chat_parity::reference(conn, thread)?.is_some() {
            // Zero is reserved for a start outside the numbered timeline.
            ask(
                conn,
                &Wanted {
                    chat: &chat,
                    kind: SummaryKind::Start,
                    source: thread,
                    generation: chat.generation,
                    from_seq: 0,
                    through_seq: 0,
                },
                Start::Root(root),
                now,
            )?;
        }
        return Ok(());
    };
    let earlier = earlier_summary(conn, &place.chat, place.generation, place.through_seq, None)?;
    let after = earlier.as_ref().map_or(0, |(covers, _)| *covers);
    let (lines, _) = up_to(
        conn,
        Stretch {
            chat: &place.chat,
            generation: place.generation,
            after,
            through: place.through_seq,
            shared: true,
        },
        RANGE_CHARS,
    )?;
    let from_seq = match (lines.first(), &earlier) {
        (Some(first), _) => first.entry.seq,
        // Nothing was said, or nothing since that summary.
        (None, None) => return Ok(()),
        (None, Some((_, text))) if text.chars().count() <= START_MAX_CHARS => {
            conn.execute(
                "UPDATE bot_chats SET context_text = ?2 WHERE task_id = ?1",
                params![thread.as_str(), text],
            )?;
            return Ok(());
        }
        (None, Some((covers, _))) => *covers,
    };
    ask(
        conn,
        &Wanted {
            chat: &chat,
            kind: SummaryKind::Start,
            source: &place.chat,
            generation: place.generation,
            from_seq,
            through_seq: place.through_seq,
        },
        Start::Root(root),
        now,
    )
}

/// The run of a summary was admitted. `false` when no range waits for it.
pub(super) fn claimed(tx: &Transaction<'_>, wake: &str, run: &RunId) -> Result<bool> {
    Ok(tx.execute(
        "UPDATE chat_summaries SET state = 'running', run_id = ?2,
             root_id = (SELECT root_id FROM runs WHERE id = ?2)
         WHERE state = 'waiting' AND id IN (SELECT CAST(source_id AS INTEGER) FROM wake_causes
             WHERE wakeup_id = ?1 AND state = 'claimed'
               AND source_kind IN ('summary', 'starting_summary'))",
        params![wake, run.as_str()],
    )? == 1)
}

fn cut(text: &str, max_chars: usize) -> String {
    let text = text.trim();
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    let kept: String = text.chars().take(max_chars - 1).collect();
    format!("{}…", kept.trim_end())
}

/// Ends the summary of a run that ended, in the same transaction. The text is used only when the
/// conversation is still the one it was made for.
pub(super) fn settle(tx: &Transaction<'_>, run: &Run, now: i64) -> Result<()> {
    let Some(summary) = tx
        .query_row(
            "SELECT * FROM chat_summaries WHERE run_id = ?1 AND state = 'running'",
            [run.id.as_str()],
            from_row,
        )
        .optional()?
    else {
        return Ok(());
    };
    let end = |state: SummaryState,
               problem: Option<SummaryProblem>,
               text: Option<&str>,
               covers: Option<i64>|
     -> Result<()> {
        tx.execute(
            "UPDATE chat_summaries SET state = ?2, reason = ?3, text = ?4, covers_seq = ?5,
                 ended_at = ?6 WHERE id = ?1",
            params![
                summary.id,
                enum_str(&state),
                problem.map(|problem| enum_str(&problem)),
                text,
                covers,
                now
            ],
        )?;
        Ok(())
    };
    let Some(chat) = chat_opt(tx, &summary.chat)?.filter(|chat| chat.deleted_at.is_none()) else {
        return end(
            SummaryState::Stopped,
            Some(SummaryProblem::Stopped),
            None,
            None,
        );
    };
    if run.status == RunStatus::Cancelled || bot_chats::was_ended(tx, &run.id)? {
        return end(
            SummaryState::Stopped,
            Some(SummaryProblem::Stopped),
            None,
            None,
        );
    }
    let (generation, refusal): (Option<i64>, Option<String>) = tx.query_row(
        "SELECT origin_chat_generation, refusal FROM runs WHERE id = ?1",
        [run.id.as_str()],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let max_chars = match summary.kind {
        SummaryKind::Older => SUMMARY_MAX_CHARS,
        SummaryKind::Start => START_MAX_CHARS,
    };
    let text = cut(run.result_text.as_deref().unwrap_or_default(), max_chars);
    if run.status != RunStatus::Succeeded || text.is_empty() {
        let problem = match refusal.and_then(|refusal| zerohead_core::parse_enum(&refusal)) {
            Some(RunRefusal::ToolUnsupported) => SummaryProblem::ToolUnsupported,
            Some(RunRefusal::PromptTooLong) => SummaryProblem::TooLong,
            None if run.status == RunStatus::TimedOut => SummaryProblem::TimedOut,
            None if run.status == RunStatus::Succeeded => SummaryProblem::Empty,
            None => SummaryProblem::Failed,
        };
        return end(SummaryState::Failed, Some(problem), None, None);
    }
    let late = generation != Some(chat.generation);
    let covers = match summary.kind {
        SummaryKind::Older if !late => summary.through_seq.max(chat.summary_through_seq),
        _ => summary.through_seq,
    };
    end(
        if late {
            SummaryState::Late
        } else {
            SummaryState::Done
        },
        None,
        Some(&text),
        Some(covers),
    )?;
    match summary.kind {
        _ if late => {}
        SummaryKind::Older => {
            tx.execute(
                "UPDATE bot_chats SET summary = ?2, summary_through_seq = ?3 WHERE task_id = ?1",
                params![chat.task_id.as_str(), text, covers],
            )?;
        }
        // The owner may have written the start himself meanwhile, or turned it off.
        SummaryKind::Start => {
            tx.execute(
                "UPDATE bot_chats SET context_text = ?2 WHERE task_id = ?1
                 AND context_source = 'summary' AND context_text IS NULL",
                params![chat.task_id.as_str(), text],
            )?;
        }
    }
    let seq = append_in(
        tx,
        &chat.task_id,
        &NewEntry {
            kind: BotEntryKind::Summary,
            points_to: Some(BotEntryRef::Other("summary".into(), summary.id.to_string())),
            text: None,
            source_chat: (summary.source != summary.chat).then_some(&summary.source),
            run_id: Some(&run.id),
            low_trust: false,
        },
        now,
    )?;
    if late {
        // It belongs to what was said before the line.
        tx.execute(
            "UPDATE bot_chat_entries SET generation = ?3 WHERE chat_task_id = ?1 AND seq = ?2",
            params![chat.task_id.as_str(), seq, generation],
        )?;
    }
    Ok(())
}

impl CompanyDb {
    /// Every summary made or asked for in a conversation, oldest first.
    pub fn chat_summaries(&self, chat: &TaskId) -> Result<Vec<ChatSummary>> {
        let conn = self.conn();
        let mut statement =
            conn.prepare("SELECT * FROM chat_summaries WHERE chat_task_id = ?1 ORDER BY id")?;
        let summaries = statement.query_map([chat.as_str()], from_row)?;
        Ok(summaries.collect::<rusqlite::Result<_>>()?)
    }

    /// What the run of a summary reads. An error means that it must not start.
    pub fn summary_work(&self, run: &RunId) -> Result<SummaryWork> {
        let mut conn = self.conn();
        let conn = conn.transaction()?;
        let summary = conn
            .query_row(
                "SELECT * FROM chat_summaries WHERE run_id = ?1 AND state = 'running'",
                [run.as_str()],
                from_row,
            )
            .optional()?
            .ok_or_else(|| StoreError::NotFound(format!("summary of run {run}")))?;
        let chat = chat_in(&conn, &summary.chat)?;
        if summary.kind == SummaryKind::Start && summary.source == summary.chat {
            let words = super::chat_parity::reference(&conn, &summary.chat)?
                .ok_or_else(|| StoreError::Conflict("The start changed.".into()))?;
            return Ok(SummaryWork {
                kind: summary.kind,
                before: Some(words),
                lines: Vec::new(),
                left_out: false,
                max_chars: START_MAX_CHARS,
            });
        }
        let (before, after, max_chars) = match summary.kind {
            SummaryKind::Older => (
                chat.summary
                    .filter(|_| summary.generation == chat.generation),
                summary.from_seq - 1,
                SUMMARY_MAX_CHARS,
            ),
            SummaryKind::Start => {
                let earlier = earlier_summary(
                    &conn,
                    &summary.source,
                    summary.generation,
                    summary.through_seq,
                    Some(summary.id),
                )?;
                let after = earlier.as_ref().map_or(0, |(covers, _)| *covers);
                (earlier.map(|(_, text)| text), after, START_MAX_CHARS)
            }
        };
        let (lines, left_out) = up_to(
            &conn,
            Stretch {
                chat: &summary.source,
                generation: summary.generation,
                after,
                through: summary.through_seq,
                shared: true,
            },
            RANGE_CHARS,
        )?;
        Ok(SummaryWork {
            kind: summary.kind,
            before,
            lines,
            left_out,
            max_chars,
        })
    }

    /// Ends the summary a wakeup asks for next without a run, and keeps the reason. Whatever else
    /// waits there goes on. Returns whether there was one.
    pub fn skip_summary(&self, wakeup: &WakeupId, problem: SummaryProblem) -> Result<bool> {
        self.chat_tx(|tx, now| {
            let head: Option<(i64, i64)> = tx
                .query_row(
                    "SELECT h.id, CAST(h.source_id AS INTEGER) FROM wakeups w
                     JOIN wake_causes h ON h.id = w.cause_id AND h.state = 'pending'
                     WHERE w.id = ?1 AND w.status = 'pending'
                       AND h.source_kind IN ('summary', 'starting_summary')",
                    [wakeup.as_str()],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?;
            let Some((cause, summary)) = head else {
                return Ok(false);
            };
            tx.execute(
                "UPDATE chat_summaries SET state = 'failed', reason = ?2, ended_at = ?3
                 WHERE id = ?1 AND state = 'waiting'",
                params![summary, enum_str(&problem), now],
            )?;
            tx.execute(
                "UPDATE wake_causes SET state = 'cancelled' WHERE id = ?1",
                [cause],
            )?;
            let empty = tx.execute(
                "UPDATE wakeups SET status = 'done', updated_at = ?2 WHERE id = ?1
                 AND NOT EXISTS (SELECT 1 FROM wake_causes
                     WHERE wakeup_id = ?1 AND state = 'pending')",
                params![wakeup.as_str(), now],
            )?;
            if empty == 0 {
                wakeups::project(tx, wakeup.as_str())?;
            }
            Ok(true)
        })
    }

    /// The owner asks again for a summary that was not made. It is a new instruction of his, so it
    /// has a start of its own. Nothing else ever tries a range twice.
    pub fn ask_summary_again(&self, id: i64) -> Result<ChatSummary> {
        self.chat_tx(|tx, now| {
            let summary = by_id(tx, id)?;
            let chat = chat_in(tx, &summary.chat)?;
            let conflict = |words: &str| Err(StoreError::Conflict(words.into()));
            if !matches!(summary.state, SummaryState::Failed | SummaryState::Stopped) {
                return conflict("This summary is not one that failed.");
            }
            let wanted = match summary.kind {
                SummaryKind::Older => summary.generation == chat.generation,
                SummaryKind::Start => {
                    chat.context_source == ContextSource::Summary && chat.context_text.is_none()
                }
            };
            if !wanted || !chats_on(tx)? {
                return conflict("This summary is not needed any more.");
            }
            if has_open(tx, &chat.task_id)? {
                return conflict("Another summary of this chat is being made. Try again after it.");
            }
            tx.execute(
                "UPDATE chat_summaries SET state = 'waiting', reason = NULL, run_id = NULL,
                     root_id = NULL, ended_at = NULL WHERE id = ?1",
                [id],
            )?;
            if !queue(tx, &chat, summary.kind, id, Start::Instruction, now)? {
                return conflict("This bot cannot make a summary now.");
            }
            by_id(tx, id)
        })
    }

    /// Keeps why a run ends without starting an agent. Call it before the run is ended.
    pub fn refuse_run(&self, run: &RunId, why: RunRefusal) -> Result<()> {
        self.conn().execute(
            "UPDATE runs SET refusal = ?2 WHERE id = ?1 AND status IN ('queued', 'running')",
            params![run.as_str(), enum_str(&why)],
        )?;
        Ok(())
    }

    /// Why no agent was started for a run, or `None` when something else ended it.
    pub fn run_refusal(&self, run: &RunId) -> Result<Option<RunRefusal>> {
        let refusal: Option<String> = self
            .conn()
            .query_row(
                "SELECT refusal FROM runs WHERE id = ?1",
                [run.as_str()],
                |row| row.get(0),
            )
            .optional()?
            .ok_or_else(|| StoreError::NotFound(format!("run {run}")))?;
        Ok(refusal.and_then(|refusal| zerohead_core::parse_enum(&refusal)))
    }
}
