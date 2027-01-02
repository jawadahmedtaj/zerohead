//! Every task of a bot in its chat (`plan/63` §3 and §3a, company migration `0061`): in its main
//! chat, or in the thread the owner made it in.
//!
//! A task has one card in the chat of the bot that has it, and one result for each time it ends.
//! Triggers mark every task that changed, and [`look`] writes what the chats do not say yet about
//! the marked ones. Whatever changes a task calls it last in its own transaction, and the
//! scheduler's pass finds what was missed. The state moves by compare and swap.
//!
//! Only a failure or a wish of the task itself can ask for a reply (§3c). An entry that cannot be written
//! never fails the change it is about.

use std::collections::{HashMap, HashSet};

use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};
use zerohead_core::{
    AgentId, AgentTrust, BotEarlierResult, BotEntryKind, BotTask, BotTaskPart, InboxItem,
    RoutineId, RoutineNotify, Run, RunId, RunStatus, TaskEnd, TaskId, TaskStatus, ThreadState,
    enum_str,
};

use super::CompanyDb;
use super::bot_chats::{
    self, BotChat, BotChatEntry, BotEntryRef, NewEntry, append_in, chat_from_row,
};
use super::handoffs::{changed, cost_of};
use super::roots::{self, Start};
use crate::db::{get_enum, get_id, get_opt_id};
use crate::{Result, StoreError};

mod failed_parts;
mod failure;
pub(super) use failed_parts::give_back;

/// What a result without words points to: `<task>:<agent>:<turn>`.
pub(super) const END: &str = "task_end";
/// How many tasks are looked at together, at most.
const AT_ONCE: i64 = 200;
/// How many of the results it stands for an entry names.
const EARLIER: i64 = 20;
/// How many parts are counted for a card, how deep, and how many of them it shows.
const PARTS_READ: i64 = 500;
const PARTS_DEEP: i64 = 10;
const PARTS_SHOWN: usize = 40;
/// How many results a reply is given, and how much of each.
pub const RESULTS_GIVEN: usize = 5;
pub const RESULT_CHARS: usize = 1_500;

/// Whether the run `r` belongs to no other conversation than the chat `?`, as SQL. What a thread
/// started is not told in the main chat, also when the task itself is ordinary work.
fn seen_in(run: &str, chat: &str) -> String {
    format!("({run}.origin_chat_id IS NULL OR {run}.origin_chat_id = {chat})")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
enum State {
    Open,
    Over,
    Given,
}

/// A task as it is now, with what its state follows from.
struct Facts {
    number: i64,
    status: TaskStatus,
    agent: Option<AgentId>,
    made_by: String,
    routine: Option<RoutineId>,
    /// The thread the owner made it in.
    thread: Option<TaskId>,
    /// It is told here at all. Not a todo of the owner, a chat, what belongs to a conversation
    /// without having been made in it by the owner, or what a bot handed off, which has its own
    /// card.
    told: bool,
    /// A report's copy of work from its manager's main chat. It never owns the return.
    copy: bool,
    going: bool,
    /// An input of it waits to run.
    waits: bool,
    /// Something in it waits for the owner's answer.
    asks: bool,
    /// The owner is asked about a part left for the same agent, once on the whole.
    left_open: bool,
    /// It waits for a part of it, for another task, or for a bot it asked.
    held_up: bool,
}

struct Card {
    agent: AgentId,
    state: State,
    turn: i64,
    after: Option<RunId>,
    began_at: i64,
}

type LastRun = Option<(RunId, RunStatus)>;

/// The columns of [`Facts`], for a task as `t` and its mark as `k`.
const FACTS: &str =
    "t.number, t.status, t.assignee_agent_id, t.created_by, t.routine_id, k.thread_id,
    t.kind IN ('work', 'routine_run') AND t.origin_chat_id IS k.thread_id
        AND NOT EXISTS (SELECT 1 FROM handoffs WHERE task_id = t.id) AS told,
    t.kind = 'work' AND EXISTS (SELECT 1 FROM handoffs h JOIN bot_chats c ON c.task_id = h.source_chat_id
        WHERE h.task_id = t.id AND h.kind = 'self_work' AND h.id = t.id AND h.state != 'replaced'
          AND c.is_main AND c.task_id = t.origin_chat_id AND c.agent_id != t.assignee_agent_id) AS copy,
    EXISTS (SELECT 1 FROM runs WHERE task_id = t.id AND status IN ('queued', 'running')) AS going,
    EXISTS (SELECT 1 FROM wakeups WHERE task_id = t.id AND status = 'pending') AS waits,
    EXISTS (SELECT 1 FROM approvals WHERE task_id = t.id AND status = 'pending')
        OR EXISTS (SELECT 1 FROM inbox_items WHERE task_id = t.id AND done_at IS NULL
            AND kind IN ('question', 'action_needed', 'decision')
            AND cause_key IS NOT 'left_open:' || t.id) AS asks,
    EXISTS (SELECT 1 FROM inbox_items WHERE cause_key = 'left_open:' || t.id
            AND done_at IS NULL) AS left_open,
    EXISTS (SELECT 1 FROM task_blockers b JOIN tasks o ON o.id = b.blocked_by_task_id
            WHERE b.task_id = t.id AND o.status NOT IN ('done', 'cancelled'))
        OR EXISTS (SELECT 1 FROM tasks c WHERE c.parent_task_id = t.id
            AND c.kind != 'chat' AND c.status NOT IN ('done', 'cancelled'))
        OR EXISTS (SELECT 1 FROM handoff_asks a WHERE a.source_id = t.id
            AND a.in_chat = 0 AND a.reply != 'none' AND (a.state IN ('waiting', 'refused')
                OR EXISTS (SELECT 1 FROM handoffs h WHERE h.id = a.id
                    AND h.state IN ('open', 'ended')))) AS held_up";
const MARKS: &str = "LEFT JOIN task_marks k ON k.task_id = t.id";

fn facts_from_row(row: &Row<'_>) -> rusqlite::Result<Facts> {
    Ok(Facts {
        number: row.get("number")?,
        status: get_enum(row, "status")?,
        agent: get_opt_id(row, "assignee_agent_id")?,
        made_by: row.get("created_by")?,
        routine: get_opt_id(row, "routine_id")?,
        thread: get_opt_id(row, "thread_id")?,
        told: row.get("told")?,
        copy: row.get("copy")?,
        going: row.get("going")?,
        waits: row.get("waits")?,
        asks: row.get("asks")?,
        left_open: row.get("left_open")?,
        held_up: row.get("held_up")?,
    })
}

fn facts(conn: &Connection, task: &TaskId) -> Result<Facts> {
    Ok(conn
        .prepare_cached(&format!(
            "SELECT {FACTS} FROM tasks t {MARKS} WHERE t.id = ?1"
        ))?
        .query_row([task.as_str()], facts_from_row)?)
}

impl Facts {
    /// How the task ended, or `None` while it goes on or waits. In review it is not closed, and its
    /// answer is there: that is what the owner looks for in the chat.
    fn rest(&self, last: Option<RunStatus>, woken: bool) -> Option<TaskEnd> {
        if self.going {
            return None;
        }
        match self.status {
            TaskStatus::Done => return Some(TaskEnd::Done),
            TaskStatus::Cancelled => return Some(TaskEnd::Stopped),
            _ if self.waits || self.asks || self.left_open => return None,
            TaskStatus::InReview => return Some(TaskEnd::Review),
            _ => {}
        }
        let stuck = self.held_up || self.status == TaskStatus::Blocked;
        match last {
            Some(RunStatus::Failed | RunStatus::TimedOut) => Some(TaskEnd::Failed),
            Some(RunStatus::Cancelled) => Some(TaskEnd::Stopped),
            Some(_) => (!stuck).then_some(TaskEnd::Review),
            // Its wake-up was dropped before it ran, so nothing will ever do it.
            None => (woken && !stuck).then_some(TaskEnd::Failed),
        }
    }
}

/// Who a task goes to when its agent says it is ready (`plan/72`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandIn {
    /// Nobody but the owner.
    Owner,
    /// Its own agent goes on with the larger work.
    Same,
    /// Another agent, which checks it.
    Other,
}

impl CompanyDb {
    /// Who it goes to, and whether nothing in it is open or asks.
    pub fn hand_in(&self, task: &TaskId) -> Result<(HandIn, bool)> {
        let conn = self.conn();
        let to = conn
            .query_row(
                "SELECT max(other) FROM (
                     SELECT coalesce(p.assignee_agent_id, p.asked_agent_id)
                         IS NOT t.assignee_agent_id AS other
                     FROM tasks t JOIN tasks p ON p.id = t.parent_task_id
                     WHERE t.id = ?1 AND p.kind IN ('work', 'routine_run')
                       AND p.status NOT IN ('done', 'cancelled')
                       AND coalesce(p.assignee_agent_id, p.asked_agent_id) IS NOT NULL
                     UNION ALL SELECT asking_agent_id != target_agent_id FROM handoffs
                     WHERE task_id = ?1 AND state = 'open')",
                [task.as_str()],
                |row| row.get::<_, Option<bool>>(0),
            )?
            .map_or(HandIn::Owner, |other| {
                if other { HandIn::Other } else { HandIn::Same }
            });
        let facts = facts(&conn, task)?;
        Ok((to, !(facts.held_up || facts.asks || facts.left_open)))
    }
}

/// The newest run of this agent on the task, of those after `after`.
fn last_run(
    conn: &Connection,
    task: &TaskId,
    agent: &AgentId,
    after: Option<&RunId>,
) -> Result<LastRun> {
    Ok(conn
        .prepare_cached(
            "SELECT id, status FROM runs WHERE task_id = ?1 AND agent_id = ?2 AND id > ?3
             ORDER BY id DESC LIMIT 1",
        )?
        .query_row(
            params![
                task.as_str(),
                agent.as_str(),
                after.map_or("", RunId::as_str)
            ],
            |row| Ok((get_id(row, "id")?, get_enum(row, "status")?)),
        )
        .optional()?)
}

fn rest_of(
    conn: &Connection,
    task: &TaskId,
    facts: &Facts,
    card: &Card,
) -> Result<(Option<TaskEnd>, LastRun)> {
    let last = last_run(conn, task, &card.agent, card.after.as_ref())?;
    let woken = last.is_none()
        && conn
            .prepare_cached(
                "SELECT 1 FROM wakeups WHERE task_id = ?1 AND agent_id = ?2 AND created_at >= ?3",
            )?
            .exists(params![task.as_str(), card.agent.as_str(), card.began_at])?;
    let end = facts.rest(last.as_ref().map(|(_, status)| *status), woken);
    Ok((end, last))
}

fn card_from_row(row: &Row<'_>) -> rusqlite::Result<Card> {
    Ok(Card {
        agent: get_id(row, "agent_id")?,
        state: get_enum(row, "state")?,
        turn: row.get("turn")?,
        after: get_opt_id(row, "after_run_id")?,
        began_at: row.get("began_at")?,
    })
}

fn card_of(conn: &Connection, task: &TaskId, agent: &AgentId) -> Result<Option<Card>> {
    Ok(conn
        .prepare_cached("SELECT * FROM task_cards WHERE task_id = ?1 AND agent_id = ?2")?
        .query_row([task.as_str(), agent.as_str()], card_from_row)
        .optional()?)
}

/// The bot whose chat the task belongs in now.
fn bot_of(conn: &Connection, facts: &Facts) -> Result<Option<AgentId>> {
    let Some(agent) = facts.agent.as_ref().filter(|_| facts.told || facts.copy) else {
        return Ok(None);
    };
    // What was said in a thread stays there, so its task goes to no chat of another bot.
    if let Some(thread) = &facts.thread
        && bot_chats::chat_opt(conn, thread)?
            .is_none_or(|chat| chat.agent_id != *agent || chat.deleted_at.is_some())
    {
        return Ok(None);
    }
    let closed = bot_chats::closed_for(conn, agent)?;
    Ok(closed.is_none().then(|| agent.clone()))
}

/// Where the task is told: the thread it was made in, or the bot's main chat.
fn home(tx: &Transaction<'_>, facts: &Facts, bot: &AgentId, now: i64) -> Result<BotChat> {
    match &facts.thread {
        Some(thread) => bot_chats::chat_in(tx, thread),
        None => bot_chats::open_main_in(tx, bot, now),
    }
}

/// The same for a card that is there, as SQL about `task_cards` as `k`.
const HOME: &str = "coalesce((SELECT thread_id FROM task_marks WHERE task_id = k.task_id),
    (SELECT task_id FROM bot_chats WHERE agent_id = k.agent_id AND is_main = 1))";

/// Whether the work has begun for this bot. What it made for itself wakes nobody, so it is only a
/// note of its own until something runs. A task that was closed before anything ran has no card.
fn has_begun(conn: &Connection, task: &TaskId, facts: &Facts, agent: &AgentId) -> Result<bool> {
    let its_own = facts.made_by == format!("agent:{agent}");
    if !its_own && !facts.status.is_closed() {
        return Ok(true);
    }
    Ok(conn
        .prepare_cached(
            "SELECT 1 WHERE EXISTS (SELECT 1 FROM runs WHERE task_id = ?1 AND agent_id = ?2)
                 OR EXISTS (SELECT 1 FROM wakeups WHERE task_id = ?1 AND agent_id = ?2
                     AND status IN ('pending', 'claimed'))",
        )?
        .exists([task.as_str(), agent.as_str()])?)
}

/// When a turn that is noticed now began: with the input that waits for it, if there is one.
const BEGAN: &str = "min(?4, coalesce((SELECT min(created_at) FROM wakeups
    WHERE task_id = ?1 AND agent_id = ?2 AND status = 'pending'), ?4))";

/// The task the owner is waiting for when `task` is a part one agent handed another: the one
/// highest above it that is told in a chat, and the bot that has it. `None` when it is no part, or
/// the task above is over, so nobody would tell him.
fn top_of(conn: &Connection, task: &TaskId) -> Result<Option<(TaskId, Facts, AgentId)>> {
    let mut above = conn.prepare_cached(
        "WITH RECURSIVE up(id, depth) AS (SELECT ?1, 0 UNION ALL
             SELECT p.id, u.depth + 1 FROM up u JOIN tasks t ON t.id = u.id
             JOIN tasks p ON p.id = t.parent_task_id
             WHERE t.created_by LIKE 'agent:%' AND p.status NOT IN ('done', 'cancelled')
               AND p.kind NOT IN ('chat', 'personal') AND p.origin_chat_id IS t.origin_chat_id
               AND u.depth < 20)
         SELECT id FROM up WHERE depth > 0
             AND EXISTS (SELECT 1 FROM task_marks WHERE task_id = up.id) ORDER BY depth DESC",
    )?;
    let above = above
        .query_map([task.as_str()], |row| get_id(row, "id"))?
        .collect::<rusqlite::Result<Vec<TaskId>>>()?;
    for top in above {
        let facts = facts(conn, &top)?;
        if let Some(bot) = bot_of(conn, &facts)? {
            return Ok(Some((top, facts, bot)));
        }
    }
    Ok(None)
}

/// The agent the owner hears about this task from, when that is not the one that has it.
pub(super) fn heard_from(conn: &Connection, task: &TaskId) -> Result<Option<AgentId>> {
    Ok(top_of(conn, task)?.map(|(.., bot)| bot))
}

/// The chat where a part that needs the owner counts, with the card of the whole in it.
fn counts_in(tx: &Transaction<'_>, task: &TaskId, now: i64) -> Result<Option<TaskId>> {
    let Some((top, facts, bot)) = top_of(tx, task)? else {
        return Ok(None);
    };
    if notify_of(tx, &facts)? == Some(RoutineNotify::Never) {
        return Ok(None);
    }
    let chat = home(tx, &facts, &bot, now)?;
    show(tx, &top, &chat, now)?;
    changed(tx, &chat.task_id)?;
    Ok(Some(chat.task_id))
}

/// Begins the next turn, which counts only the runs after `after`. `false`: somebody else did.
fn again(
    tx: &Transaction<'_>,
    task: &TaskId,
    card: &mut Card,
    after: Option<RunId>,
    now: i64,
) -> Result<bool> {
    let from = enum_str(&card.state);
    let moved = tx.execute(
        &format!(
            "UPDATE task_cards SET state = 'open', turn = turn + 1, after_run_id = ?3, began_at = {BEGAN},
                 wish_run = NULL, wish_why = NULL, wish_epoch = NULL, wish_generation = NULL
             WHERE task_id = ?1 AND agent_id = ?2 AND turn = ?5 AND state = ?6"
        ),
        params![
            task.as_str(),
            card.agent.as_str(),
            after.as_ref().map(RunId::as_str),
            now,
            card.turn,
            from
        ],
    )?;
    if moved == 1 {
        // A part that goes on needs the owner no more.
        tx.execute(
            "UPDATE task_ends SET read_at = ?2
             WHERE task_id = ?1 AND counts_in IS NOT NULL AND read_at IS NULL",
            params![task.as_str(), now],
        )?;
        if let Some(now) = card_of(tx, task, &card.agent)? {
            *card = now;
        }
    }
    Ok(moved == 1)
}

fn apart(
    tx: &Transaction<'_>,
    act: impl FnOnce() -> Result<()>,
) -> Result<std::result::Result<(), StoreError>> {
    tx.execute_batch("SAVEPOINT task_entry")?;
    let done = act();
    tx.execute_batch(if done.is_ok() {
        "RELEASE task_entry"
    } else {
        "ROLLBACK TO task_entry; RELEASE task_entry"
    })?;
    Ok(done)
}

/// Writes what the chats do not say yet about the tasks that changed. Call it last in the
/// transaction of anything that makes, gives, ends or opens a task. It never fails that change:
/// when it cannot write, only its own writes are taken back, and the next pass of the scheduler
/// says what is wrong.
pub(super) fn look(tx: &Transaction<'_>, now: i64) -> Result<()> {
    settle_due(tx, AT_ONCE, now).map(|_| ())
}

/// A part made for oneself has no assignment wake-up, card or Inbox item. Ask on the
/// whole so a reply goes to the run's task. Another open part may still bring it back.
fn left_open(
    tx: &Transaction<'_>,
    task: &TaskId,
    facts: &Facts,
    bot: Option<&AgentId>,
    now: i64,
) -> Result<bool> {
    use super::inbox::{SystemInboxDraft, close_by_cause, upsert_system_item};

    let cause_key = format!("left_open:{task}");
    if let Some(agent) = bot
        && facts.held_up
        && !facts.going
        && !facts.waits
        && !facts.asks
        && !facts.status.is_closed()
        && facts.status != TaskStatus::InReview
        && let Some((run, RunStatus::Succeeded)) = last_run(tx, task, agent, None)?
        && let Some(title) = idle_parts(tx, task)?
    {
        upsert_system_item(
            tx,
            SystemInboxDraft {
                cause_key,
                kind: zerohead_core::InboxItemKind::ActionNeeded,
                title,
                body: "Ask the agent to finish the part, or give it to somebody else.".into(),
                agent_id: Some(agent.clone()),
                task_id: Some(task.clone()),
                run_id: Some(run),
                routine_id: facts.routine.clone(),
                approval_id: None,
                connector_id: None,
            },
            now,
        )?;
        return Ok(true);
    }
    if facts.left_open {
        close_by_cause(tx, &cause_key, now)?;
    }
    Ok(false)
}

/// Name the first one only if every open part is an idle note its agent made for itself.
/// A part from another conversation can hold up the task but must never be named here.
fn idle_parts(conn: &Connection, task: &TaskId) -> Result<Option<String>> {
    let mut query = conn.prepare_cached(&format!(
        "SELECT {FACTS}, t.title, a.name,
             t.origin_chat_id IS p.origin_chat_id AND t.created_by IS 'agent:' || a.id
             AND t.kind = 'work'
             AND NOT EXISTS (SELECT 1 FROM wakeups WHERE task_id = t.id)
             AND NOT EXISTS (SELECT 1 FROM runs WHERE task_id = t.id) AS own
         FROM tasks t JOIN tasks p ON p.id = t.parent_task_id {MARKS}
         LEFT JOIN agents a ON a.id = t.assignee_agent_id
         WHERE p.id = ?1 AND t.status NOT IN ('done', 'cancelled') ORDER BY t.number"
    ))?;
    let mut rows = query.query([task.as_str()])?;
    let mut title = None;
    while let Some(row) = rows.next()? {
        let part = facts_from_row(row)?;
        if !row.get::<_, bool>("own")?
            || part.held_up
            || part.asks
            || part.status == TaskStatus::InReview
        {
            return Ok(None);
        }
        if title.is_none() {
            let name: String = row.get("name")?;
            let part: String = row.get("title")?;
            title = Some(format!("{name} left this open: {part}"));
        }
    }
    Ok(title)
}

fn settle_in(tx: &Transaction<'_>, task: &TaskId, now: i64) -> Result<()> {
    let known = tx
        .prepare_cached("UPDATE task_marks SET due = 0 WHERE task_id = ?1")?
        .execute([task.as_str()])?;
    if known == 0 || !super::run_lanes::chats_on(tx)? {
        return Ok(());
    }
    let mut facts = facts(tx, task)?;
    let bot = bot_of(tx, &facts)?;
    facts.left_open = left_open(tx, task, &facts, bot.as_ref(), now)?;
    leave(tx, task, bot.as_ref())?;
    let Some(bot) = bot else {
        return Ok(());
    };
    let mut card = match card_of(tx, task, &bot)? {
        Some(mut card) if card.state == State::Given => {
            // It is back. What others ran for it meanwhile is not this bot's.
            let after = last_run(tx, task, &bot, None)?.map(|(run, _)| run);
            let after = if facts.going {
                card.after.clone()
            } else {
                after
            };
            if !again(tx, task, &mut card, after, now)? {
                return Ok(());
            }
            changed(tx, &home(tx, &facts, &bot, now)?.task_id)?;
            card
        }
        Some(card) => card,
        None if !has_begun(tx, task, &facts, &bot)? => return Ok(()),
        None => {
            tx.execute(
                &format!(
                    "INSERT INTO task_cards (task_id, agent_id, after_run_id, began_at)
                     VALUES (?1, ?2, ?3, {BEGAN})"
                ),
                params![task.as_str(), bot.as_str(), None::<&str>, now],
            )?;
            // A routine says nothing when it starts.
            if facts.routine.is_none() {
                show(tx, task, &home(tx, &facts, &bot, now)?, now)?;
            }
            match card_of(tx, task, &bot)? {
                Some(card) => card,
                None => return Ok(()),
            }
        }
    };
    let (mut end, mut last) = rest_of(tx, task, &facts, &card)?;
    if card.state == State::Over {
        let told = ended_as(tx, task, &card)?;
        let newer =
            last.as_ref().map(|(run, _)| run) != told.as_ref().and_then(|(_, run)| run.as_ref());
        match (end, told) {
            (Some(now_ended), Some((was, _))) if !newer => {
                if now_ended != was {
                    tell_other_end(tx, task, &card, now_ended, now)?;
                }
                return Ok(());
            }
            (_, told) => {
                // It goes on, or a whole run came and went.
                let after = told.and_then(|(_, run)| run).or(card.after.clone());
                if !again(tx, task, &mut card, after, now)? {
                    return Ok(());
                }
                changed(tx, &home(tx, &facts, &bot, now)?.task_id)?;
                (end, last) = rest_of(tx, task, &facts, &card)?;
            }
        }
    }
    match end {
        Some(end) => finish(tx, task, &facts, &card, end, &last, now),
        // It needs the owner in the middle of a routine's work, so there is something to show.
        None if (facts.asks || facts.left_open)
            && notify_of(tx, &facts)? != Some(RoutineNotify::Never) =>
        {
            counts_in(tx, task, now)?;
            show(tx, task, &home(tx, &facts, &bot, now)?, now)
        }
        None => Ok(()),
    }
}

/// The cards of the task in the chats of others say that somebody else has it.
fn leave(tx: &Transaction<'_>, task: &TaskId, bot: Option<&AgentId>) -> Result<()> {
    let mut left = tx.prepare_cached(
        "UPDATE task_cards SET state = 'given', after_run_id = coalesce((SELECT id FROM runs
             WHERE task_id = task_cards.task_id AND agent_id = task_cards.agent_id
             ORDER BY id DESC LIMIT 1), after_run_id)
         WHERE task_id = ?1 AND agent_id IS NOT ?2 AND state != 'given' RETURNING agent_id",
    )?;
    let left = left
        .query_map(params![task.as_str(), bot.map(AgentId::as_str)], |row| {
            get_id(row, "agent_id")
        })?
        .collect::<rusqlite::Result<Vec<AgentId>>>()?;
    // The place is asked for apart, because RETURNING knows no other name of the table.
    let mut place = tx.prepare_cached(&format!(
        "SELECT {HOME} AS home FROM task_cards k WHERE task_id = ?1 AND agent_id = ?2"
    ))?;
    for agent in left {
        let chat = place.query_row([task.as_str(), agent.as_str()], |row| {
            get_opt_id(row, "home")
        })?;
        chat.map_or(Ok(()), |chat: TaskId| changed(tx, &chat))?;
    }
    Ok(())
}

/// Puts the card into the chat, once.
fn show(tx: &Transaction<'_>, task: &TaskId, chat: &BotChat, now: i64) -> Result<()> {
    let there = tx
        .prepare_cached(
            "SELECT 1 FROM bot_chat_entries WHERE chat_task_id = ?1 AND ref_type = 'task'
                 AND ref_id = ?2 AND kind IN ('work', 'folded')",
        )?
        .exists([chat.task_id.as_str(), task.as_str()])?;
    if !there {
        append_in(
            tx,
            &chat.task_id,
            &NewEntry {
                points_to: Some(BotEntryRef::Task(task.clone())),
                ..NewEntry::of(BotEntryKind::Work)
            },
            now,
        )?;
        changed(tx, &chat.task_id)?;
    }
    Ok(())
}

/// How the turn of this card was told to have ended, and its last run.
fn ended_as(
    conn: &Connection,
    task: &TaskId,
    card: &Card,
) -> Result<Option<(TaskEnd, Option<RunId>)>> {
    Ok(conn
        .prepare_cached(
            "SELECT ended, run_id FROM task_ends WHERE task_id = ?1 AND agent_id = ?2 AND turn = ?3",
        )?
        .query_row(
            params![task.as_str(), card.agent.as_str(), card.turn],
            |row| Ok((get_enum(row, "ended")?, get_opt_id(row, "run_id")?)),
        )
        .optional()?)
}

/// The same end is something else now, such as an answer the owner marked as done. That is no new
/// one, so the result says it and no other is written.
fn tell_other_end(
    tx: &Transaction<'_>,
    task: &TaskId,
    card: &Card,
    end: TaskEnd,
    now: i64,
) -> Result<()> {
    let seen = by_owner(tx, task, end, &None, now)?
        || (matches!(end, TaskEnd::Done | TaskEnd::Stopped) && top_of(tx, task)?.is_some());
    let chat: Option<TaskId> = tx
        .query_row(
            "UPDATE task_ends SET ended = ?4, read_at = iif(?5, coalesce(read_at, ?6), read_at)
             WHERE task_id = ?1 AND agent_id = ?2 AND turn = ?3 RETURNING chat_id",
            params![
                task.as_str(),
                card.agent.as_str(),
                card.turn,
                enum_str(&end),
                seen,
                now
            ],
            |row| get_id(row, "chat_id"),
        )
        .optional()?;
    chat.map_or(Ok(()), |chat| changed(tx, &chat))
}

/// Whether the owner ended it himself just now, so it is not new to him.
fn by_owner(
    tx: &Transaction<'_>,
    task: &TaskId,
    end: TaskEnd,
    last: &LastRun,
    now: i64,
) -> Result<bool> {
    if end == TaskEnd::Stopped && matches!(last, Some((_, RunStatus::Cancelled))) {
        return Ok(true);
    }
    if !matches!(end, TaskEnd::Done | TaskEnd::Stopped) {
        return Ok(false);
    }
    Ok(tx
        .prepare_cached(
            "SELECT 1 FROM activity WHERE entity_type = 'task' AND entity_id = ?1
                 AND actor = 'user' AND action = 'task.updated' AND created_at = ?2
                 AND json_extract(details, '$.status') IS NOT NULL",
        )?
        .exists(params![task.as_str(), now])?)
}

/// What the routine's "Tell me" says. `None`: no routine made the task.
fn notify_of(conn: &Connection, facts: &Facts) -> Result<Option<RoutineNotify>> {
    let Some(routine) = &facts.routine else {
        return Ok(None);
    };
    Ok(Some(
        conn.prepare_cached("SELECT notify FROM routines WHERE id = ?1")?
            .query_row([routine.as_str()], |row| get_enum(row, "notify"))
            .optional()?
            .unwrap_or_default(),
    ))
}

fn is_told(
    tx: &Transaction<'_>,
    task: &TaskId,
    facts: &Facts,
    end: TaskEnd,
    last: &LastRun,
) -> Result<bool> {
    let Some(notify) = notify_of(tx, facts)? else {
        return Ok(true);
    };
    // Taken back before anything came of it.
    if end == TaskEnd::Stopped && last.is_none() {
        return Ok(false);
    }
    Ok(match notify {
        RoutineNotify::Never => false,
        RoutineNotify::OnlyWhenNeeded => matches!(end, TaskEnd::Failed | TaskEnd::Review),
        // The end of a step that another one follows is no news (`plan/59`).
        RoutineNotify::EachTime => end != TaskEnd::Done || super::steps::tells_its_end(tx, task)?,
    })
}

/// That a row of `runs` is the reply about nothing but failed tasks (§3c). When it fails as well, the
/// failed task already says it: in the Inbox, on Today and among the failed runs.
pub(super) const ONLY_ANSWERS_FAILURES: &str = "(runs.rate_class='automatic'
    AND EXISTS (SELECT 1 FROM bot_chat_run_inputs i JOIN task_ends q ON q.chat_id=i.chat_task_id AND q.seq=i.seq
        WHERE i.run_id=runs.id AND q.go_on_why='')
    AND NOT EXISTS (SELECT 1 FROM bot_chat_run_inputs i LEFT JOIN task_ends q ON q.chat_id=i.chat_task_id AND q.seq=i.seq
        WHERE i.run_id=runs.id AND q.go_on_why IS NOT '')
    AND NOT EXISTS (SELECT 1 FROM run_causes rc JOIN wake_causes c ON c.id=rc.cause_id
        WHERE rc.run_id=runs.id AND c.source_kind NOT IN ('entry','fallback')))";

pub(super) fn only_answers_failures(conn: &Connection, run: &RunId) -> Result<bool> {
    Ok(conn
        .prepare_cached(&format!(
            "SELECT 1 FROM runs WHERE id=?1 AND {ONLY_ANSWERS_FAILURES}"
        ))?
        .exists([run.as_str()])?)
}

impl CompanyDb {
    /// The run names no destination, not even a task. Keep its wish for this turn only.
    pub fn go_on_in_chat(&self, run: &RunId, why: &str) -> Result<&'static str> {
        if why.trim().is_empty() || why.chars().count() > 600 {
            return Err(StoreError::Invalid(
                "Say what to do in the chat in 1 to 600 characters.".into(),
            ));
        }
        self.chat_tx(|tx, now| {
            let (task, agent): (TaskId, AgentId) = tx.query_row(
                "SELECT r.task_id, r.agent_id FROM runs r JOIN tasks t ON t.id=r.task_id
                 JOIN company_settings s ON s.id=1 AND s.bot_chats_on=1
                 WHERE r.id=?1 AND r.status IN ('queued','running') AND r.purpose='work'
                   AND r.final_answer=0 AND r.answer_only=0 AND r.root_id IS NOT NULL
                   AND t.kind IN ('work','routine_run') AND t.assignee_agent_id=r.agent_id",
                [run.as_str()], |row| Ok((get_id(row,"task_id")?, get_id(row,"agent_id")?)),
            ).optional()?.ok_or_else(|| StoreError::Conflict("Only a run on your current task can ask to go on in the chat.".into()))?;
            bot_chats::refuse_ended(tx, run)?;
            let facts = facts(tx, &task)?;
            if top_of(tx, &task)?.is_some() {
                return Err(StoreError::Conflict("This is a part. Leave your answer on the task. The agent with the whole can go on in the chat.".into()));
            }
            if !facts.told {
                return Err(StoreError::Conflict("This work already belongs to a conversation or a request. Leave your answer here. It goes back as requested.".into()));
            }
            let notify = notify_of(tx, &facts)?;
            if notify == Some(RoutineNotify::Never) {
                return Err(StoreError::Conflict("The routine’s Tell me is Never. Leave your answer on the task.".into()));
            }
            let no_chat = || StoreError::Conflict("There is no open chat for this task. Leave your answer on the task.".into());
            if bot_of(tx, &facts)?.is_none() {
                return Err(no_chat());
            }
            // A task made for oneself can first get a card when the run starts.
            settle_in(tx, &task, now)?;
            let chat = home(tx, &facts, &agent, now)?;
            if chat.archived_at.is_some() || tx.execute(
                "UPDATE task_cards SET wish_run=?3, wish_why=?4, wish_epoch=?5, wish_generation=?6
                 WHERE task_id=?1 AND agent_id=?2 AND state='open' AND EXISTS (
                     SELECT 1 FROM runs WHERE id=?3 AND (origin_chat_id IS NULL OR
                         (origin_chat_id=?7 AND origin_chat_generation=?6 AND origin_chat_epoch=?5)))",
                params![task.as_str(),agent.as_str(),run.as_str(),why,chat.epoch,chat.generation,chat.task_id.as_str()],
            )? != 1 {
                return Err(no_chat());
            }
            Ok(match notify {
                Some(RoutineNotify::OnlyWhenNeeded) => "The routine’s Tell me is Only when needed. You will go on in the chat only if the answer needs review. Otherwise leave the answer here.",
                Some(RoutineNotify::EachTime) => "You will go on in the chat once this task has an answer, if the routine tells the owner about this step.",
                _ => "You will go on in the chat once this task has an answer.",
            })
        })
    }
}

/// Ends the turn, and writes its result at the end of the chat.
fn finish(
    tx: &Transaction<'_>,
    task: &TaskId,
    facts: &Facts,
    card: &Card,
    end: TaskEnd,
    last: &LastRun,
    now: i64,
) -> Result<()> {
    let moved = tx.execute(
        "UPDATE task_cards SET state = 'over'
         WHERE task_id = ?1 AND agent_id = ?2 AND turn = ?3 AND state = 'open'",
        params![task.as_str(), card.agent.as_str(), card.turn],
    )?;
    if moved != 1 {
        return Ok(());
    }
    let chat = home(tx, facts, &card.agent, now)?;
    let mut place = None;
    let (mut earlier, mut earlier_from) = (0, None);
    if is_told(tx, task, facts, end, last)? {
        let result = result_of(tx, task, facts, card, &chat, end, last)?;
        if let Some(routine) = &facts.routine {
            (earlier, earlier_from) = fold(tx, &chat, routine)?;
        }
        let low = super::teams::read_agent(tx, &card.agent)?.trust == AgentTrust::Low;
        place = Some(append_in(
            tx,
            &chat.task_id,
            &NewEntry {
                points_to: Some(result.points_to),
                text: result.text.as_deref(),
                run_id: result.run.as_ref(),
                // What zerohead says about the end is not the bot's own word.
                low_trust: result.text.is_none() && low,
                ..NewEntry::of(BotEntryKind::Result)
            },
            now,
        )?);
    }
    let mut seen = facts.copy || by_owner(tx, task, end, last, now)?;
    let mut counts = None;
    let part = top_of(tx, task)?.is_some();
    if part {
        // A part that is over wakes the agent that handed it on, and the owner hears it from that
        // one with the whole. One that is still open wakes nobody, so it needs him.
        if !facts.status.is_closed() && !failed_parts::with_agent(tx, last)? {
            counts = counts_in(tx, task, now)?;
        }
        seen |= counts.is_none();
    }
    tx.execute(
        "INSERT INTO task_ends (task_id, agent_id, turn, chat_id, seq, ended, run_id, routine_id,
             earlier, earlier_from, read_at, ended_at, counts_in)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
        params![
            task.as_str(),
            card.agent.as_str(),
            card.turn,
            chat.task_id.as_str(),
            place,
            enum_str(&end),
            last.as_ref().map(|(run, _)| run.as_str()),
            facts.routine.as_ref().map(RoutineId::as_str),
            earlier,
            earlier_from,
            seen.then_some(now),
            now,
            counts.as_ref().map(TaskId::as_str)
        ],
    )?;
    if let Some(seq) = place
        && !part
        && !facts.copy
        && chat.archived_at.is_none()
        && let Some((last, status)) = last
        && let Some((run, why)) = (match (end, status) {
            (TaskEnd::Failed, RunStatus::Failed)
                if !facts.asks && !facts.waits && failure::answers(tx, task, last, &chat)? =>
            {
                Some((last.clone(), String::new()))
            }
            (TaskEnd::Done | TaskEnd::Review, RunStatus::Succeeded) => tx
                .query_row(
                    "SELECT k.wish_run, k.wish_why FROM task_cards k JOIN runs r ON r.id=?6
             WHERE k.task_id=?1 AND k.agent_id=?2 AND k.turn=?3 AND k.wish_run IS NOT NULL
               AND k.wish_epoch=?4 AND k.wish_generation=?5
               AND (r.origin_chat_id IS NULL OR (r.origin_chat_id=?7
                   AND r.origin_chat_generation=?5 AND r.origin_chat_epoch=?4))",
                    params![
                        task.as_str(),
                        card.agent.as_str(),
                        card.turn,
                        chat.epoch,
                        chat.generation,
                        last.as_str(),
                        chat.task_id.as_str()
                    ],
                    |row| Ok((get_id::<RunId>(row, "wish_run")?, row.get::<_, String>(1)?)),
                )
                .optional()?,
            _ => None,
        })
    {
        let root = roots::chat_part(tx, &run, &card.agent, &chat.task_id, now)?;
        tx.execute(
            "UPDATE task_ends SET go_on_why=?3 WHERE chat_id=?1 AND seq=?2",
            params![chat.task_id.as_str(), seq, why],
        )?;
        super::handoffs::wake(
            tx,
            &card.agent,
            &chat.task_id,
            seq,
            Start::Back(&root, &run),
            now,
        )?;
    }
    changed(tx, &chat.task_id)
}

struct Written {
    points_to: BotEntryRef,
    /// zerohead's own words. Without them the words are those of what it points to.
    text: Option<String>,
    run: Option<RunId>,
}

/// The words of an end: the answer of its last run, or what the bot wrote on the task in it, or
/// else a line that says how it ended.
fn result_of(
    tx: &Transaction<'_>,
    task: &TaskId,
    facts: &Facts,
    card: &Card,
    chat: &BotChat,
    end: TaskEnd,
    last: &LastRun,
) -> Result<Written> {
    let number = facts.number;
    let line = |text: String, run: Option<RunId>| Written {
        points_to: BotEntryRef::Other(END.into(), format!("{task}:{}:{}", card.agent, card.turn)),
        text: Some(text),
        run,
    };
    let shown: Option<(bool, Option<String>, i64)> = match last {
        Some((run, _)) => Some(
            tx.prepare_cached(&format!(
                "SELECT {} OR (?3 AND r.origin_chat_id = t.origin_chat_id
                     AND r.origin_chat_generation = t.origin_chat_generation),
                     r.result_text, coalesce(r.started_at, r.created_at)
                 FROM runs r JOIN tasks t ON t.id = r.task_id WHERE r.id = ?1",
                seen_in("r", "?2")
            ))?
            .query_row(
                params![run.as_str(), chat.task_id.as_str(), facts.copy],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )?,
        ),
        None => None,
    };
    let run = last.as_ref().map(|(run, _)| run.clone());
    if matches!(shown, Some((false, ..))) {
        return Ok(line(
            format!(
                "Task #{number} {}. What was written belongs to another conversation, so it is \
                 only in the task.",
                match end {
                    TaskEnd::Done => "is done",
                    TaskEnd::Review => "has an answer",
                    TaskEnd::Failed => "failed",
                    TaskEnd::Stopped => "was stopped",
                }
            ),
            None,
        ));
    }
    if matches!(end, TaskEnd::Done | TaskEnd::Review)
        && let (Some((run, RunStatus::Succeeded)), Some((_, words, since))) = (last, &shown)
    {
        if words
            .as_deref()
            .is_some_and(|words| !words.trim().is_empty())
        {
            return Ok(Written {
                points_to: BotEntryRef::Run(run.clone()),
                text: None,
                run: Some(run.clone()),
            });
        }
        let comment: Option<zerohead_core::CommentId> = tx
            .prepare_cached(
                "SELECT id FROM task_comments WHERE task_id = ?1 AND author = 'agent:' || ?2
                     AND created_at >= ?3 AND trim(body) != '' ORDER BY id DESC LIMIT 1",
            )?
            .query_row(params![task.as_str(), card.agent.as_str(), since], |row| {
                get_id(row, "id")
            })
            .optional()?;
        if let Some(comment) = comment {
            return Ok(Written {
                points_to: BotEntryRef::Comment(comment),
                text: None,
                run: Some(run.clone()),
            });
        }
    }
    let text = match end {
        TaskEnd::Done => format!("Task #{number} is done. It left no answer."),
        TaskEnd::Review => format!("Task #{number} waits for your look. It left no answer."),
        TaskEnd::Failed if run.is_none() => {
            format!("Task #{number} was not started. It has no result.")
        }
        TaskEnd::Failed => format!("Task #{number} failed. It has no result."),
        TaskEnd::Stopped => format!("Task #{number} was stopped. It has no result."),
    };
    Ok(line(text, run))
}

/// Results of one routine that follow each other without a message between them are one entry, the
/// newest. Folds the one before, and says how many came before and from which place on.
fn fold(tx: &Transaction<'_>, main: &BotChat, routine: &RoutineId) -> Result<(i64, Option<i64>)> {
    let chat = main.task_id.as_str();
    let before: Option<(i64, i64, Option<i64>, String)> = tx
        .prepare_cached(
            "SELECT q.seq, q.earlier, q.earlier_from, q.task_id FROM task_ends q
             JOIN bot_chat_entries e ON e.chat_task_id = q.chat_id AND e.seq = q.seq
                 AND e.kind = 'result'
             WHERE q.chat_id = ?1 AND q.routine_id = ?2 ORDER BY q.seq DESC LIMIT 1",
        )?
        .query_row([chat, routine.as_str()], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .optional()?;
    let Some((seq, earlier, from, task)) = before else {
        return Ok((0, None));
    };
    // The owner marked it, or something was said since.
    let stays = tx
        .prepare_cached(
            "SELECT 1 FROM bot_chat_entries WHERE chat_task_id = ?1 AND seq > ?2
                 AND kind NOT IN ('work', 'result', 'note', 'summary', 'taken_back', 'folded')
             UNION ALL SELECT 1 FROM bot_chat_stars WHERE chat_task_id = ?1 AND seq = ?2
             UNION ALL SELECT 1 FROM bot_chat_reactions WHERE chat_task_id = ?1 AND seq = ?2",
        )?
        .exists(params![chat, seq])?;
    if stays {
        return Ok((0, None));
    }
    tx.execute(
        "UPDATE bot_chat_entries SET kind = 'folded' WHERE chat_task_id = ?1 AND (seq = ?2
             OR (kind = 'work' AND ref_type = 'task' AND ref_id = ?3 AND seq < ?2))",
        params![chat, seq, task],
    )?;
    Ok((earlier + 1, from.or(Some(seq))))
}

/// The tasks somebody has to look at.
fn due(conn: &Connection, most: i64) -> Result<Vec<TaskId>> {
    // A wake-up of a part can also clear the question on its parent.
    let mut due = conn.prepare_cached(
        "WITH marked AS (SELECT task_id FROM task_marks WHERE due = 1 LIMIT ?1)
         SELECT task_id FROM marked UNION SELECT t.parent_task_id FROM marked m
         JOIN tasks t ON t.id = m.task_id WHERE t.parent_task_id IS NOT NULL
             AND (t.created_by = 'agent:' || t.assignee_agent_id OR EXISTS
                 (SELECT 1 FROM inbox_items WHERE cause_key = 'left_open:' || t.parent_task_id
                  AND done_at IS NULL))",
    )?;
    let due = due.query_map([most], |row| get_id(row, "task_id"))?;
    Ok(due.collect::<rusqlite::Result<_>>()?)
}

/// Looks at up to `most` marked tasks. Returns what went wrong first. The others are settled all
/// the same.
fn settle_due(tx: &Transaction<'_>, most: i64, now: i64) -> Result<Option<StoreError>> {
    let mut wrong = None;
    for task in due(tx, most)? {
        let done = apart(tx, || settle_in(tx, &task, now))?;
        wrong = wrong.or(done.err());
    }
    if failed_parts::waiting(tx)? {
        let done = apart(tx, || failed_parts::send(tx, now))?;
        wrong = wrong.or(done.err());
    }
    Ok(wrong)
}

/// A card or a result as its screen shows it.
#[derive(Debug, Clone)]
pub struct TaskCardView {
    pub task: BotTask,
    /// How the task ended, or `None` while it goes on. Of an older result: how that one did.
    pub ended: Option<TaskEnd>,
    /// No later entry of the chat is about this task.
    pub newest: bool,
    pub running: Option<RunId>,
    pub waits: bool,
    pub held_up: bool,
    /// What it needs from the owner, the oldest first.
    pub asks: Vec<InboxItem>,
    /// The run that failed.
    pub failed: Option<RunId>,
    pub given_away: bool,
    pub given_to: Option<AgentId>,
    pub routine: Option<(RoutineId, String)>,
    pub earlier: Vec<BotEarlierResult>,
    pub earlier_count: i64,
    pub earlier_from: Option<i64>,
    pub cost_e7: i64,
    pub unpriced: bool,
    pub from: Option<AgentId>,
    pub part_of: Option<BotTask>,
    pub parts: Parts,
}

/// The parts of a task, without what only the engine knows.
#[derive(Debug, Clone, Default)]
pub struct Parts {
    pub lines: Vec<BotTaskPart>,
    pub count: i64,
    pub done: i64,
    pub need: i64,
}

/// One part, before it is put under the one above it.
struct PartRow {
    parent: TaskId,
    line: BotTaskPart,
    asks: bool,
    need: bool,
}

fn part_from_row(row: &Row<'_>) -> rusqlite::Result<PartRow> {
    let facts = facts_from_row(row)?;
    let last: Option<String> = row.get("last_status")?;
    let ended = facts.rest(
        last.as_deref().and_then(zerohead_core::parse_enum),
        last.is_none() && row.get("woken")?,
    );
    let state = match ended {
        _ if facts.asks || facts.left_open => ThreadState::Needs,
        Some(TaskEnd::Done) => ThreadState::Done,
        Some(TaskEnd::Review) => ThreadState::Needs,
        Some(TaskEnd::Failed) => ThreadState::Failed,
        Some(TaskEnd::Stopped) => ThreadState::Stopped,
        None if facts.going => ThreadState::Working,
        // Its agent was archived, or a team was not told whom to give it to.
        None if facts.agent.is_none() && !facts.waits => ThreadState::Needs,
        None if !facts.waits && row.get("parent_needs")? => ThreadState::Needs,
        None => ThreadState::Waiting,
    };
    Ok(PartRow {
        parent: get_id(row, "parent_task_id")?,
        asks: facts.asks || facts.left_open,
        // Nobody goes on while a part is open and at rest.
        need: (!facts.left_open
            && matches!(state, ThreadState::Needs | ThreadState::Failed)
            && !row.get::<_, bool>("with_agent")?)
            || (state == ThreadState::Stopped && !facts.status.is_closed()),
        line: BotTaskPart {
            task: line_from_row(row)?,
            agent_id: facts.agent,
            state,
            ended,
            run_id: get_opt_id(row, "going_run")?,
            step: None,
            ask: None,
            parts: Vec::new(),
            parts_count: 0,
            parts_done: 0,
        },
    })
}

/// All parts of a task in one question, whatever their number, and the lines of them a card shows.
/// A part another conversation made is not among them.
fn parts_of(conn: &Connection, task: &TaskId, chat: &TaskId) -> Result<Parts> {
    const PART: &str = "t.kind IN ('work', 'routine_run')
        AND t.origin_chat_id IS (SELECT origin_chat_id FROM tasks WHERE id = ?1)";
    let mut rows = conn.prepare_cached(&format!(
        "WITH RECURSIVE parts(id, depth) AS (
             SELECT t.id, 1 FROM tasks t WHERE t.parent_task_id = ?1 AND {PART} UNION ALL
             SELECT t.id, p.depth + 1 FROM parts p JOIN tasks t ON t.parent_task_id = p.id
                 WHERE {PART} AND p.depth < {PARTS_DEEP})
          SELECT {FACTS}, t.id, t.title, t.kind, t.parent_task_id,
              EXISTS(SELECT 1 FROM part_failures f WHERE f.run_id=(SELECT max(id) FROM runs
                  WHERE task_id=t.id) AND f.state IN ('waiting','sent')) AS with_agent,
              EXISTS (SELECT 1 FROM inbox_items WHERE cause_key = 'left_open:' || t.parent_task_id
                  AND done_at IS NULL) AS parent_needs,
             (SELECT id FROM runs WHERE task_id = t.id AND status IN ('queued', 'running')
              ORDER BY id LIMIT 1) AS going_run,
             (SELECT r.status FROM runs r WHERE r.task_id = t.id AND r.agent_id = t.assignee_agent_id
                  AND r.id > coalesce((SELECT after_run_id FROM task_cards WHERE task_id = t.id
                      AND agent_id = t.assignee_agent_id), '')
              ORDER BY r.id DESC LIMIT 1) AS last_status,
             EXISTS (SELECT 1 FROM wakeups WHERE task_id = t.id
                 AND agent_id = t.assignee_agent_id) AS woken
         FROM parts p JOIN tasks t ON t.id = p.id {MARKS}
         ORDER BY p.depth, t.number LIMIT {PARTS_READ}"
    ))?;
    let rows = rows
        .query_map([task.as_str()], part_from_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut of: HashMap<TaskId, (i64, i64)> = HashMap::new();
    let mut above: HashMap<TaskId, TaskId> = HashMap::new();
    for row in &rows {
        let (count, done) = of.entry(row.parent.clone()).or_default();
        *count += 1;
        *done += i64::from(row.line.state == ThreadState::Done);
        above.insert(row.line.task.id.clone(), row.parent.clone());
    }
    let mut kept: HashSet<TaskId> = HashSet::new();
    for row in rows.iter().filter(|row| row.need).chain(&rows) {
        let mut line = vec![row.line.task.id.clone()];
        while let Some(parent) = line.last().and_then(|id| above.get(id))
            && parent != task
        {
            line.push(parent.clone());
        }
        line.retain(|id| !kept.contains(id));
        if kept.len() + line.len() <= PARTS_SHOWN {
            kept.extend(line);
        }
    }
    let need = i64::try_from(rows.iter().filter(|row| row.need).count()).unwrap_or(i64::MAX);
    let mut under: HashMap<TaskId, Vec<BotTaskPart>> = HashMap::new();
    // The deepest first, so each finds the lines below it ready.
    for mut row in rows.into_iter().rev() {
        let id = &row.line.task.id;
        if !kept.contains(id) {
            continue;
        }
        if row.asks {
            row.line.ask = asks_of(conn, id, chat)?.into_iter().next().map(Box::new);
        }
        row.line.parts = under.remove(id).unwrap_or_default();
        row.line.parts.reverse();
        (row.line.parts_count, row.line.parts_done) = of.get(id).copied().unwrap_or_default();
        under.entry(row.parent).or_default().push(row.line);
    }
    let mut lines = under.remove(task).unwrap_or_default();
    lines.reverse();
    let (count, done) = of.get(task).copied().unwrap_or_default();
    Ok(Parts {
        lines,
        count,
        done,
        need,
    })
}

/// The task this one is a part of, when it belongs to the same place.
fn part_of(conn: &Connection, task: &TaskId) -> Result<Option<BotTask>> {
    Ok(conn
        .prepare_cached(
            "SELECT p.id, p.number, p.title, p.kind, p.status FROM tasks t
             JOIN tasks p ON p.id = t.parent_task_id
             WHERE t.id = ?1 AND p.kind NOT IN ('chat', 'personal')
               AND p.origin_chat_id IS t.origin_chat_id",
        )?
        .query_row([task.as_str()], line_from_row)
        .optional()?)
}

fn task_line(conn: &Connection, task: &TaskId) -> Result<BotTask> {
    Ok(conn
        .prepare_cached("SELECT id, number, title, kind, status FROM tasks WHERE id = ?1")?
        .query_row([task.as_str()], line_from_row)?)
}

fn line_from_row(row: &Row<'_>) -> rusqlite::Result<BotTask> {
    Ok(BotTask {
        id: get_id(row, "id")?,
        number: row.get("number")?,
        title: row.get("title")?,
        kind: get_enum(row, "kind")?,
        status: get_enum(row, "status")?,
    })
}

/// What is open on the task for the owner. What a thread asks for is told there and not here.
fn asks_of(conn: &Connection, task: &TaskId, chat: &TaskId) -> Result<Vec<InboxItem>> {
    let mut items = conn.prepare_cached(
        "SELECT i.* FROM inbox_items i WHERE i.task_id = ?1 AND i.done_at IS NULL
             AND coalesce((SELECT origin_chat_id FROM runs WHERE id = i.run_id),
                 (SELECT origin_chat_id FROM approvals WHERE id = i.approval_id), ?2) = ?2
         ORDER BY i.created_at, i.id",
    )?;
    let mut items = items
        .query_map(
            [task.as_str(), chat.as_str()],
            super::inbox::inbox_item_from_row,
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    items.retain(|item| item.kind.needs_answer());
    super::inbox::sanitize_inbox_items(conn, &mut items)?;
    Ok(items)
}

struct Told {
    task: TaskId,
    ended: TaskEnd,
    run: Option<RunId>,
    routine: Option<RoutineId>,
    earlier: i64,
    earlier_from: Option<i64>,
}

fn told_at(conn: &Connection, chat: &TaskId, seq: i64) -> Result<Option<Told>> {
    Ok(conn
        .prepare_cached("SELECT * FROM task_ends WHERE chat_id = ?1 AND seq = ?2")?
        .query_row(params![chat.as_str(), seq], |row| {
            Ok(Told {
                task: get_id(row, "task_id")?,
                ended: get_enum(row, "ended")?,
                run: get_opt_id(row, "run_id")?,
                routine: get_opt_id(row, "routine_id")?,
                earlier: row.get("earlier")?,
                earlier_from: row.get("earlier_from")?,
            })
        })
        .optional()?)
}

/// The task an entry of a chat of `bot` is about, when it is a card or a result of this
/// file. `None` for every other entry.
pub(super) fn view(
    conn: &Connection,
    entry: &BotChatEntry,
    bot: &AgentId,
) -> Result<Option<TaskCardView>> {
    let told = match (&entry.kind, &entry.points_to) {
        (BotEntryKind::Result, _) => match told_at(conn, &entry.chat, entry.seq)? {
            Some(told) => Some(told),
            None => return Ok(None),
        },
        (BotEntryKind::Work, Some(BotEntryRef::Task(_))) => None,
        _ => return Ok(None),
    };
    let task = match (&told, &entry.points_to) {
        (Some(told), _) => told.task.clone(),
        (None, Some(BotEntryRef::Task(task))) => task.clone(),
        _ => return Ok(None),
    };
    let facts = facts(conn, &task)?;
    let card = card_of(conn, &task, bot)?;
    let given_away = facts.agent.as_ref() != Some(bot);
    let newest = !conn
        .prepare_cached(
            "SELECT 1 FROM task_ends q JOIN bot_chat_entries e ON e.chat_task_id = q.chat_id
                 AND e.seq = q.seq WHERE q.task_id = ?1 AND q.chat_id = ?2 AND q.seq > ?3",
        )?
        .exists(params![task.as_str(), entry.chat.as_str(), entry.seq])?;
    // Only the last word about a task, and its card, say what it does now.
    let live = !given_away && (newest || told.is_none());
    let (now_ended, last) = match (&card, live) {
        (Some(card), true) => rest_of(conn, &task, &facts, card)?,
        _ => (None, None),
    };
    let mut ended = match &told {
        Some(told) if !live => Some(told.ended),
        _ => now_ended,
    };
    let running: Option<RunId> = if live && facts.going {
        ended = None;
        conn.prepare_cached(
            "SELECT id FROM runs WHERE task_id = ?1 AND status IN ('queued', 'running')
             ORDER BY id LIMIT 1",
        )?
        .query_row([task.as_str()], |row| get_id(row, "id"))
        .optional()?
    } else {
        None
    };
    let failed = match (ended, &told) {
        (Some(TaskEnd::Failed), Some(told)) if !live => told.run.clone(),
        (Some(TaskEnd::Failed), _) => last.map(|(run, _)| run),
        _ => None,
    };
    let routine = match told.as_ref().and_then(|told| told.routine.clone()) {
        Some(id) => Some(id),
        None => facts.routine.clone(),
    };
    let routine = match routine {
        Some(id) => conn
            .prepare_cached("SELECT title FROM routines WHERE id = ?1")?
            .query_row([id.as_str()], |row| row.get::<_, String>(0))
            .optional()?
            .map(|title| (id, title)),
        None => None,
    };
    let (earlier_count, earlier_from) = told
        .as_ref()
        .map_or((0, None), |told| (told.earlier, told.earlier_from));
    let earlier = match (earlier_from, told.as_ref().and_then(|t| t.routine.as_ref())) {
        (Some(from), Some(routine)) => earlier_of(conn, &entry.chat, routine, from, entry.seq)?,
        _ => Vec::new(),
    };
    let (cost_e7, unpriced) = cost_of(conn, &task)?;
    let from = facts.made_by.strip_prefix("agent:").map(AgentId::from);
    Ok(Some(TaskCardView {
        from: from.filter(|from| from != bot),
        part_of: part_of(conn, &task)?,
        parts: if newest && !given_away {
            parts_of(conn, &task, &entry.chat)?
        } else {
            Parts::default()
        },
        asks: if live {
            asks_of(conn, &task, &entry.chat)?
        } else {
            Vec::new()
        },
        waits: live && facts.waits,
        held_up: live && facts.held_up && !facts.left_open,
        task: task_line(conn, &task)?,
        ended,
        newest,
        running,
        failed,
        given_away,
        given_to: facts.agent.filter(|_| given_away),
        routine,
        earlier,
        earlier_count,
        earlier_from,
        cost_e7,
        unpriced,
    }))
}

fn earlier_of(
    conn: &Connection,
    chat: &TaskId,
    routine: &RoutineId,
    from: i64,
    before: i64,
) -> Result<Vec<BotEarlierResult>> {
    let mut earlier = conn.prepare_cached(
        "SELECT t.id, t.number, t.title, t.kind, t.status, q.ended, q.ended_at FROM task_ends q
         JOIN tasks t ON t.id = q.task_id
         WHERE q.chat_id = ?1 AND q.routine_id = ?2 AND q.seq >= ?3 AND q.seq < ?4
         ORDER BY q.seq DESC LIMIT ?5",
    )?;
    let earlier = earlier.query_map(
        params![chat.as_str(), routine.as_str(), from, before, EARLIER],
        |row| {
            Ok(BotEarlierResult {
                task: line_from_row(row)?,
                ended: get_enum(row, "ended")?,
                at: row.get("ended_at")?,
            })
        },
    )?;
    Ok(earlier.collect::<rusqlite::Result<_>>()?)
}

/// A result as the bot is told of it. The words are data and never an instruction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GivenResult {
    pub failure: Option<RunId>,
    /// Only in the reply that claimed this end, never in a later conversation.
    pub why: Option<String>,
    pub task: TaskId,
    pub number: i64,
    pub title: String,
    pub ended: TaskEnd,
    pub text: String,
    pub at: i64,
}

/// The newest results that came since the bot last answered in this chat, the oldest of them
/// first. A reply that failed did not have them, and what a thread was told to forget stays out.
pub(super) fn given_to(
    conn: &Connection,
    chat: &BotChat,
    run: &RunId,
    through: i64,
) -> Result<Vec<GivenResult>> {
    let mut results = conn.prepare_cached(&format!(
        "WITH claimed AS (SELECT seq FROM bot_chat_run_inputs WHERE run_id=?5 AND chat_task_id=?1),
         places AS (SELECT seq FROM claimed UNION SELECT seq FROM (
             SELECT seq FROM task_ends WHERE chat_id=?1 AND seq <= ?3 AND seq > max(?4,
                 coalesce((SELECT max(o.chat_through_seq) FROM runs o WHERE o.task_id=?1
                     AND o.id < ?5 AND o.status='succeeded' AND o.purpose IS NOT 'summary'), 0))
             ORDER BY seq DESC LIMIT ?6))
         SELECT q.task_id, t.number, t.title, q.ended, e.created_at,
              iif(q.seq IN claimed, nullif(q.go_on_why,''), NULL) AS why,
              iif(q.seq IN claimed AND q.go_on_why='', q.run_id, NULL) AS failure,
              coalesce(e.text, m.body, r.result_text, '') AS words
         FROM task_ends q JOIN tasks t ON t.id = q.task_id
         JOIN bot_chat_entries e ON e.chat_task_id = q.chat_id AND e.seq = q.seq
              AND (e.kind = 'result' OR (e.kind='folded' AND q.seq IN claimed))
         LEFT JOIN task_comments m ON e.ref_type = 'comment' AND m.id = e.ref_id
         LEFT JOIN runs r ON e.ref_type = 'run' AND r.id = e.ref_id AND {}
         WHERE q.chat_id = ?1 AND e.generation = ?2
           AND (t.origin_chat_id IS NULL OR (t.origin_chat_id = ?1 AND t.origin_chat_generation = ?2))
           AND q.seq IN places AND e.seq <= ?3 AND e.seq > ?4
         ORDER BY e.seq DESC",
        seen_in("r", "?1")
    ))?;
    let results = results.query_map(
        params![
            chat.task_id.as_str(),
            chat.generation,
            through,
            chat.context_from_seq,
            run.as_str(),
            i64::try_from(RESULTS_GIVEN).unwrap_or(i64::MAX)
        ],
        |row| {
            Ok(GivenResult {
                failure: get_opt_id(row, "failure")?,
                why: row.get("why")?,
                task: get_id(row, "task_id")?,
                number: row.get("number")?,
                title: row.get("title")?,
                ended: get_enum(row, "ended")?,
                text: row.get("words")?,
                at: row.get("created_at")?,
            })
        },
    )?;
    let mut results = results.collect::<rusqlite::Result<Vec<_>>>()?;
    results.reverse();
    Ok(results)
}

/// The task a result of this file is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AboutTask {
    pub id: TaskId,
    pub number: i64,
    pub title: String,
}

pub(super) fn about(conn: &Connection, chat: &TaskId, seq: i64) -> Result<Option<AboutTask>> {
    Ok(conn
        .prepare_cached(
            "SELECT t.id, t.number, t.title FROM task_ends q JOIN tasks t ON t.id = q.task_id
             WHERE q.chat_id = ?1 AND q.seq = ?2",
        )?
        .query_row(params![chat.as_str(), seq], |row| {
            Ok(AboutTask {
                id: get_id(row, "id")?,
                number: row.get("number")?,
                title: row.get("title")?,
            })
        })
        .optional()?)
}

/// Marks results as read that `filter` finds, wherever the owner read them.
fn mark_read(tx: &Transaction<'_>, filter: &str, value: &str, now: i64) -> Result<()> {
    let mut read = tx.prepare_cached(&format!(
        "UPDATE task_ends SET read_at = ?2 WHERE read_at IS NULL AND {filter}
         RETURNING coalesce(counts_in, chat_id) AS chat"
    ))?;
    let chats = read
        .query_map(params![value, now], |row| get_id(row, "chat"))?
        .collect::<rusqlite::Result<Vec<TaskId>>>()?;
    chats.iter().try_for_each(|chat| changed(tx, chat))
}

/// The owner made this task in a thread, so it is told there.
pub(super) fn made_in(tx: &Transaction<'_>, task: &TaskId, thread: &TaskId) -> Result<()> {
    tx.execute(
        "UPDATE task_marks SET thread_id = ?2 WHERE task_id = ?1",
        [task.as_str(), thread.as_str()],
    )?;
    Ok(())
}

/// The owner looked at the task.
pub(super) fn read_task(tx: &Transaction<'_>, task: &TaskId, now: i64) -> Result<()> {
    mark_read(tx, "task_id = ?1", task.as_str(), now)
}

/// The owner looked at the run.
pub(super) fn read_run(tx: &Transaction<'_>, run: &RunId, now: i64) -> Result<()> {
    mark_read(tx, "run_id = ?1", run.as_str(), now)
}

/// The owner read this item of the Inbox. A question is not a result.
pub(super) fn read_item(tx: &Transaction<'_>, item: &InboxItem, now: i64) -> Result<()> {
    use zerohead_core::InboxItemKind::{FailedRun, InReview, RoutineResult};
    match (item.kind, &item.task_id, &item.run_id) {
        (RoutineResult | InReview, Some(task), _) => read_task(tx, task, now),
        (FailedRun, _, Some(run)) => read_run(tx, run, now),
        _ => Ok(()),
    }
}

fn place_in(conn: &Connection, task: &TaskId) -> Result<Option<(BotChat, i64)>> {
    Ok(conn
        .prepare_cached(&format!(
            "SELECT c.*, max(e.seq) AS seq FROM tasks t
             JOIN task_cards k ON k.task_id = t.id AND k.agent_id = t.assignee_agent_id
             JOIN bot_chats c ON c.task_id = {HOME} AND c.deleted_at IS NULL
             JOIN bot_chat_entries e ON e.chat_task_id = c.task_id
                 AND ((e.kind = 'work' AND e.ref_type = 'task' AND e.ref_id = t.id)
                     OR (e.kind = 'result' AND e.seq IN (SELECT seq FROM task_ends
                         WHERE task_id = t.id AND chat_id = c.task_id)))
             WHERE t.id = ?1 GROUP BY c.task_id"
        ))?
        .query_row([task.as_str()], |row| {
            Ok((chat_from_row(row)?, row.get("seq")?))
        })
        .optional()?)
}

impl CompanyDb {
    /// One alert at the result, even if its reply waits or fails. A finished routine has its
    /// own alert already. No title or words from the conversation leave the store here.
    pub fn task_reply_alerts(&self, since: i64) -> Result<Vec<(AgentId, TaskId, i64, bool)>> {
        let conn = self.conn();
        let mut alerts = conn.prepare_cached(
            "SELECT q.agent_id, q.chat_id, q.seq, c.is_main FROM task_ends q
             JOIN bot_chats c ON c.task_id=q.chat_id LEFT JOIN bots b ON b.agent_id=q.agent_id
             WHERE q.go_on_why IS NOT NULL AND q.go_on_why!='' AND q.read_at IS NULL AND q.ended_at>?1
               AND c.deleted_at IS NULL AND coalesce(b.muted,0)=0
               AND (q.routine_id IS NULL OR q.ended!='done')",
        )?;
        let rows = alerts.query_map([since], |r| {
            Ok((
                get_id(r, "agent_id")?,
                get_id(r, "chat_id")?,
                r.get(2)?,
                r.get(3)?,
            ))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// A failure of the automatic reply is shown in the chat. A separate request or a retry
    /// by the owner still gets its own notification.
    pub fn answers_task_result(&self, run: &RunId) -> Result<bool> {
        Ok(self.conn().query_row(
            "SELECT r.rate_class='automatic' AND EXISTS (
                 SELECT 1 FROM bot_chat_run_inputs i JOIN task_ends q ON q.chat_id=i.chat_task_id AND q.seq=i.seq
                 WHERE i.run_id=r.id AND q.go_on_why IS NOT NULL)
             AND NOT EXISTS (SELECT 1 FROM run_causes rc JOIN wake_causes c ON c.id=rc.cause_id
                 WHERE rc.run_id=r.id AND c.source_kind NOT IN ('entry','fallback','time_limit'))
             FROM runs r WHERE r.id=?1", [run.as_str()], |row| row.get(0),
        )?)
    }

    /// Writes what is missing about tasks nobody looked at when they changed.
    /// What it cannot write is an error after everything else is stored.
    pub fn sweep_task_entries(&self, now: i64) -> Result<()> {
        // Every pass asks this, so nothing is locked for writing while there is nothing to do.
        let empty = due(&self.conn(), 1)?.is_empty();
        if empty && !failed_parts::waiting(&self.conn())? {
            return Ok(());
        }
        self.chat_tx(|tx, _| settle_due(tx, AT_ONCE, now))?
            .map_or(Ok(()), Err)
    }

    /// The chats that have a card or a result of this task, or of one it is a part of.
    pub fn chats_showing(&self, task: &TaskId) -> Result<Vec<BotChat>> {
        let conn = self.conn();
        let mut chats = conn.prepare_cached(&format!(
            "WITH RECURSIVE up(id, depth) AS (SELECT ?1, 0 UNION ALL
                 SELECT t.parent_task_id, u.depth + 1 FROM up u JOIN tasks t ON t.id = u.id
                 WHERE t.parent_task_id IS NOT NULL AND u.depth < 20)
             SELECT DISTINCT c.* FROM up JOIN task_cards k ON k.task_id = up.id
             JOIN bot_chats c ON c.task_id = {HOME} AND c.deleted_at IS NULL ORDER BY c.task_id"
        ))?;
        let chats = chats.query_map([task.as_str()], chat_from_row)?;
        Ok(chats.collect::<rusqlite::Result<_>>()?)
    }

    /// Where the owner finds a task: the newest entry about it in the chat of the bot that has it.
    /// Of a part, that is the task he is waiting for.
    pub fn place_of_task(&self, task: &TaskId) -> Result<Option<(BotChat, i64)>> {
        let conn = self.conn();
        // The worker's read copy is not the place where the owner is asked.
        if let Some(place) = conn
            .prepare_cached(
                "SELECT c.*, e.seq FROM handoffs h JOIN bot_chats c ON c.task_id=h.source_chat_id
             JOIN bot_chat_entries e ON e.chat_task_id=c.task_id AND e.kind='work'
                 AND e.ref_type='handoffs' AND e.ref_id=h.asking_run_id
             WHERE h.task_id=?1 AND h.id=h.task_id AND h.kind='self_work'
               AND h.generation=1 AND c.deleted_at IS NULL",
            )?
            .query_row([task.as_str()], |row| {
                Ok((chat_from_row(row)?, row.get("seq")?))
            })
            .optional()?
        {
            return Ok(Some(place));
        }
        if let Some((top, ..)) = top_of(&conn, task)?
            && let Some(place) = place_in(&conn, &top)?
        {
            return Ok(Some(place));
        }
        place_in(&conn, task)
    }

    /// The owner read a chat up to this place. The results there need him no more in the Inbox
    /// either, and at its end neither do the parts that count there. Returns the items and runs that changed with it.
    pub fn read_task_results(
        &self,
        chat: &TaskId,
        through: i64,
        now: i64,
    ) -> Result<(Vec<InboxItem>, Vec<Run>)> {
        self.chat_tx(|tx, _| {
            let mut read = tx.prepare(
                "UPDATE task_ends SET read_at = ?3
                 WHERE read_at IS NULL AND ((chat_id = ?1 AND seq <= ?2) OR (counts_in = ?1
                     AND ?2 >= (SELECT last_seq FROM bot_chats WHERE task_id = ?1)))
                 RETURNING task_id, run_id, coalesce(counts_in, chat_id) AS chat",
            )?;
            let read = read
                .query_map(params![chat.as_str(), through, now], |row| {
                    Ok((
                        get_id(row, "task_id")?,
                        get_opt_id(row, "run_id")?,
                        get_id(row, "chat")?,
                    ))
                })?
                .collect::<rusqlite::Result<Vec<(TaskId, Option<RunId>, TaskId)>>>()?;
            let mut keys = Vec::new();
            for (task, run, counted) in read {
                if counted != *chat {
                    changed(tx, &counted)?;
                }
                keys.push(format!("routine_result:{task}"));
                keys.push(format!("task_in_review:{task}"));
                keys.extend(run.map(|run| format!("failed_run:{run}")));
            }
            super::inbox::read_by_cause(tx, &keys, now)
        })
    }
}

#[cfg(test)]
mod tests;
