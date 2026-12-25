//! Work one bot asked another for (`plan/51` §5, appendix D, company migration `0051`). An outside
//! action through zerohead in such work always needs the owner, at any depth and whatever the
//! settings allow. A bot's own threads and work (`self_work`) keep the settings.
//!
//! Work is known by its chain, `<hand-off>:<generation>`. A task gets it with the hand-off, or when
//! a run of such work makes it, gives it to somebody or writes what it asks for, or when it is put
//! under such a task. A run gets it from its task or from what woke it. A task keeps it with
//! another assignee, parent or title. Every question here is asked on the connection that acts on
//! the answer, and an answer that cannot be read is an error, so nothing is sent.

use rusqlite::{Connection, OptionalExtension, Transaction, params};
use zerohead_core::{
    AdapterKind, Agent, AgentId, ApprovalAsker, ApprovalHandoff, ApprovalId, ConnectorGrantScope,
    ConnectorId, RunId, TRACKER_WRITE_KIND, TaskId, TaskStatus, WakeReason, now_ms,
};

use super::{ApprovalRequest, CompanyDb, ExternalRequest};
use crate::db::{get_enum, get_id, get_opt_id};
use crate::{Result, StoreError};

/// The most the owner is ever asked to read. A request that is longer is refused.
pub const MAX_OUTSIDE_BYTES: usize = 256 * 1024;
/// Far above the depth hand-offs may have. More is a circle.
const MAX_LINKS: usize = 16;

/// The connector IDs of requests that go to no connector.
const BROWSER: &str = "__browser__";
const THREAD_WORDS: &str = "__thread__";

const STOPPED: &str =
    "The work this belongs to was stopped, so nothing of it goes outside any more. End your run.";
const REPLACED: &str = "The work this belongs to was started again, and this is the earlier try. \
     Nothing of it goes outside any more. End your run.";
const OTHER_WORK: &str = "The owner agreed to that for other work. Work another bot asked for \
     needs its own yes, for its own task. Make the call again to ask the owner.";
const GIVEN_AWAY: &str = "The task of this request belongs to somebody else now.";
const NO_CONNECTOR: &str = "The app of this request was removed or switched off.";
const NO_TOOL: &str = "The tool of this request is switched off.";
const NO_GRANT: &str = "This bot may not use the tool of this request any more.";
const NO_BROWSER: &str = "This bot may not use the browser any more.";

/// Work another bot asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AskedWork {
    pub handoff: String,
    pub generation: i64,
    /// The task that was handed over. What was asked can be a task below it.
    pub task: TaskId,
    /// The bot that asked, then the one that asked that bot, and so on.
    pub asked_by: Vec<AgentId>,
    /// Why nothing of it goes outside any more, in words for the bot.
    pub over: Option<&'static str>,
}

/// Whether work for this agent is asked about every time, whatever was allowed before. It is the
/// owner's own script or web service, and zerohead does not see what those do. No other agent falls
/// back to one (`validate_fallback_chain`). Hand-offs ask this (`ask_bot`).
pub fn always_asks(agent: &Agent) -> bool {
    matches!(agent.adapter, AdapterKind::Http | AdapterKind::Process)
}

/// The chain of the run in the row `run`, as SQL. A chat is a conversation with the owner and never
/// has one of its own, so a run in it has only what woke it.
pub(super) fn run_chain(run: &str) -> String {
    format!(
        "coalesce({run}.chain_id, (SELECT gc.chain_id FROM task_causes gc
             JOIN tasks gt ON gt.id = gc.task_id
             WHERE gc.task_id = {run}.task_id AND gt.kind != 'chat'))"
    )
}

pub(super) fn chain_of_run(conn: &Connection, run: &RunId) -> Result<Option<String>> {
    conn.prepare_cached(&format!(
        "SELECT {} FROM runs r WHERE r.id = ?1",
        run_chain("r")
    ))?
    .query_row([run.as_str()], |row| row.get(0))
    .optional()?
    .ok_or_else(|| StoreError::NotFound(format!("run {run}")))
}

/// The chain a task has itself. `None` for a chat, whose causes are those of its last message.
pub(super) fn chain_of_task(conn: &Connection, task: &TaskId) -> Result<Option<String>> {
    Ok(conn
        .prepare_cached(
            "SELECT c.chain_id FROM task_causes c JOIN tasks t ON t.id = c.task_id
             WHERE c.task_id = ?1 AND t.kind != 'chat'",
        )?
        .query_row([task.as_str()], |row| row.get(0))
        .optional()?
        .flatten())
}

/// Whether a run and a task belong to the same request of one bot to another, or both to none. A
/// part of a task belongs to what that task belongs to, also when another bot was asked for it.
pub(super) fn same_request(conn: &Connection, run: &RunId, task: &TaskId) -> Result<bool> {
    Ok(conn
        .prepare_cached(&format!(
            "SELECT {} FROM tasks t, runs r WHERE t.id = ?1 AND r.id = ?2",
            of_same_request("t", &run_chain("r"))
        ))?
        .query_row([task.as_str(), run.as_str()], |row| row.get(0))
        .optional()?
        .unwrap_or(false))
}

/// The same for the task in the row `task`, as SQL. `chain` is that of the run.
pub(super) fn of_same_request(task: &str, chain: &str) -> String {
    format!(
        "((SELECT chain_id FROM task_causes WHERE task_id = {task}.id) IS {chain}
          OR ({task}.parent_task_id IS NOT NULL AND
              (SELECT chain_id FROM task_causes WHERE task_id = {task}.parent_task_id) IS {chain}))"
    )
}

/// The chain an input of a task runs under. A task's own always counts. That another task closed
/// asks for nothing, so it brings none along: a result does not put the work of the bot that
/// asked under the guard.
pub(super) fn chain_of_input(
    conn: &Connection,
    task: &TaskId,
    reason: WakeReason,
    cause: Option<String>,
) -> Result<Option<String>> {
    let brings = !matches!(reason, WakeReason::Unblocked | WakeReason::ChildrenDone);
    Ok(chain_of_task(conn, task)?.or(cause.filter(|_| brings)))
}

/// Puts a task under a chain. The task of a hand-off keeps its own.
fn put_under(conn: &Connection, task: &TaskId, chain: &str) -> Result<()> {
    conn.prepare_cached(
        "INSERT INTO task_causes (task_id, chain_id)
         SELECT id, ?2 FROM tasks WHERE id = ?1 AND kind NOT IN ('chat', 'personal')
         ON CONFLICT (task_id) DO UPDATE SET chain_id = excluded.chain_id
         WHERE NOT EXISTS (SELECT 1 FROM handoffs h WHERE h.task_id = excluded.task_id
             AND h.kind = 'ask' AND h.state != 'replaced')",
    )?
    .execute(params![task.as_str(), chain])?;
    Ok(())
}

/// A task that has no chain gets the one of the task it is under.
pub(super) fn take_from_parent(conn: &Connection, task: &TaskId) -> Result<()> {
    if chain_of_task(conn, task)?.is_some() {
        return Ok(());
    }
    let parent: Option<TaskId> = conn.query_row(
        "SELECT parent_task_id FROM tasks WHERE id = ?1",
        [task.as_str()],
        |row| get_opt_id(row, "parent_task_id"),
    )?;
    if let Some(parent) = parent
        && let Some(chain) = chain_of_task(conn, &parent)?
    {
        put_under(conn, task, &chain)?;
    }
    Ok(())
}

/// A run gave this task to somebody, or wrote what it asks for.
pub(super) fn asked_by_run(conn: &Connection, run: &RunId, task: &TaskId) -> Result<()> {
    if let Some(chain) = chain_of_run(conn, run)? {
        put_under(conn, task, &chain)?;
    }
    Ok(())
}

/// Makes what a run of such work just changed on a task wait for the owner before it goes to a
/// project tracker. The task itself can be ordinary work. For one under the guard the table's own
/// trigger does it.
pub(super) fn hold_tracker_edits(tx: &Transaction<'_>, run: &RunId, task: &TaskId) -> Result<()> {
    let chain = match chain_of_run(tx, run) {
        Ok(Some(chain)) => chain,
        Ok(None) => return Ok(()),
        // Nobody can tell what this was written for, so the owner is asked.
        Err(StoreError::NotFound(_)) => {
            tx.execute(
                "UPDATE tracker_outbox SET requires_approval = 1 WHERE actor LIKE 'agent:%'
                   AND link_id IN (SELECT id FROM tracker_task_links WHERE task_id = ?1)",
                [task.as_str()],
            )?;
            return Ok(());
        }
        Err(error) => return Err(error),
    };
    tx.execute(
        "UPDATE tracker_outbox SET requires_approval = 1, chain_id = coalesce(chain_id, ?3)
         WHERE link_id IN (SELECT id FROM tracker_task_links WHERE task_id = ?2)
           AND actor = (SELECT 'agent:' || agent_id FROM runs WHERE id = ?1)",
        params![run.as_str(), task.as_str(), chain],
    )?;
    Ok(())
}

pub(super) struct Link {
    pub(super) handoff: String,
    pub(super) generation: i64,
    pub(super) asker: AgentId,
    /// The bot that was asked.
    pub(super) asked: AgentId,
    pub(super) task: TaskId,
    asking_run: RunId,
    replaced: bool,
    stopped_at: Option<i64>,
    closed: bool,
}

/// The hand-off of a chain and those it came from, the nearest first.
pub(super) fn links(conn: &Connection, chain: &str) -> Result<Vec<Link>> {
    let unread =
        || StoreError::Conflict("It cannot be told who asked for this work, so it stops.".into());
    let mut links: Vec<Link> = Vec::new();
    let mut next = Some(chain.to_owned());
    while let Some(chain) = next {
        let (id, generation) = chain.rsplit_once(':').ok_or_else(unread)?;
        let generation: i64 = generation.parse().map_err(|_| unread())?;
        if links.len() == MAX_LINKS {
            return Err(unread());
        }
        let link = conn
            .prepare_cached(
                "SELECT h.asking_agent_id, h.target_agent_id, h.task_id, h.asking_run_id, h.state = 'replaced' AS replaced,
                     iif(h.ended = 'stopped', coalesce(h.ended_at, 0), NULL) AS stopped_at, t.status
                 FROM handoffs h JOIN tasks t ON t.id = h.task_id
                 WHERE h.id = ?1 AND h.generation = ?2 AND h.kind = 'ask'",
            )?
            .query_row(params![id, generation], |row| {
                let status: TaskStatus = get_enum(row, "status")?;
                Ok(Link {
                    handoff: id.to_owned(),
                    generation,
                    asker: get_id(row, "asking_agent_id")?,
                    asked: get_id(row, "target_agent_id")?,
                    task: get_id(row, "task_id")?,
                    asking_run: get_id(row, "asking_run_id")?,
                    replaced: row.get("replaced")?,
                    stopped_at: row.get("stopped_at")?,
                    closed: status.is_closed(),
                })
            })
            .optional()?
            .ok_or_else(unread)?;
        next = chain_of_run(conn, &link.asking_run)?;
        links.push(link);
    }
    Ok(links)
}

/// Why something that was `born` in this work goes nowhere any more. Work the owner opened again
/// after a stop goes on, with nothing from before.
pub(super) fn over(links: &[Link], born: i64) -> Option<&'static str> {
    links.iter().find_map(|link| {
        let stopped = link.stopped_at.is_some_and(|at| link.closed || born <= at);
        if link.replaced {
            Some(REPLACED)
        } else if stopped {
            Some(STOPPED)
        } else {
            None
        }
    })
}

fn asked_work(conn: &Connection, chain: Option<String>, born: i64) -> Result<Option<AskedWork>> {
    let Some(chain) = chain else {
        return Ok(None);
    };
    let links = links(conn, &chain)?;
    Ok(Some(AskedWork {
        handoff: links[0].handoff.clone(),
        generation: links[0].generation,
        task: links[0].task.clone(),
        over: over(&links, born),
        asked_by: links.into_iter().map(|link| link.asker).collect(),
    }))
}

pub(super) fn run_born(conn: &Connection, run: &RunId) -> Result<i64> {
    Ok(conn.query_row(
        "SELECT created_at FROM runs WHERE id = ?1",
        [run.as_str()],
        |row| row.get(0),
    )?)
}

/// The work a request is made in: its chain, and what the owner is shown about it. Refuses what
/// belongs to work that is over, and what is too long for him to read.
pub(super) fn request_in(
    conn: &Connection,
    request: &ApprovalRequest,
    external: Option<&ExternalRequest>,
) -> Result<Option<(String, ApprovalHandoff)>> {
    let Some(chain) = chain_of_run(conn, &request.run_id)? else {
        return Ok(None);
    };
    let links = links(conn, &chain)?;
    if let Some(over) = over(&links, run_born(conn, &request.run_id)?) {
        return Err(StoreError::Conflict(over.into()));
    }
    if external.is_some_and(|call| call.arguments.to_string().len() > MAX_OUTSIDE_BYTES) {
        return Err(StoreError::Invalid(
            "The owner has to read everything that goes out. Send less at once.".into(),
        ));
    }
    let destination = external.map(|call| {
        // The browser's request names its page last (`server/src/browser.rs`).
        let page = (call.connector_id == BROWSER)
            .then(|| request.details.rsplit_once("\nURL: "))
            .flatten();
        page.map_or_else(|| call.connector_name.clone(), |(_, url)| url.to_owned())
    });
    let shown = shown(conn, &links, destination)?;
    Ok(Some((chain, shown)))
}

fn shown(
    conn: &Connection,
    links: &[Link],
    destination: Option<String>,
) -> Result<ApprovalHandoff> {
    let first = &links[0];
    let (task_number, task_title) = conn.query_row(
        "SELECT number, title FROM tasks WHERE id = ?1",
        [first.task.as_str()],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let asked_by = links
        .iter()
        .map(|link| {
            Ok(ApprovalAsker {
                agent_id: link.asker.clone(),
                name: conn.query_row(
                    "SELECT name FROM agents WHERE id = ?1",
                    [link.asker.as_str()],
                    |row| row.get(0),
                )?,
            })
        })
        .collect::<Result<_>>()?;
    Ok(ApprovalHandoff {
        handoff_id: first.handoff.clone(),
        generation: first.generation,
        asked_by,
        task_id: first.task.clone(),
        task_number,
        task_title,
        destination,
    })
}

/// The same for a change that goes to a tracker, which no run asks for.
pub(super) fn tracker_request(
    conn: &Connection,
    chain: &str,
    destination: String,
) -> Result<ApprovalHandoff> {
    shown(conn, &links(conn, chain)?, Some(destination))
}

/// Whether the work an approval was asked in is over, or cannot be told, so that its decision wakes
/// nobody.
pub(super) fn is_over(conn: &Connection, id: &ApprovalId) -> Result<bool> {
    let (chain, born): (Option<String>, i64) = conn.query_row(
        "SELECT chain_id, created_at FROM approvals WHERE id = ?1",
        [id.as_str()],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    Ok(match chain {
        Some(chain) => match links(conn, &chain) {
            Ok(links) => over(&links, born).is_some(),
            Err(StoreError::Conflict(_)) => true,
            Err(error) => return Err(error),
        },
        None => false,
    })
}

/// Why an approval of such work cannot be given, or used by the run `by`, in words. Its hand-off
/// and generation, its task, its agent and what the agent may use all have to be as they were.
/// `None` for an approval of other work, unless a run of such work wants to use it.
pub(super) fn refusal(
    conn: &Connection,
    id: &ApprovalId,
    by: Option<&RunId>,
) -> Result<Option<String>> {
    struct Asked {
        chain: Option<String>,
        kind: String,
        agent: Option<AgentId>,
        task: Option<TaskId>,
        connector: Option<String>,
        tool: Option<String>,
        born: i64,
    }
    let asked = conn
        .query_row(
            "SELECT chain_id, kind, agent_id, task_id, external_connector_id, external_tool,
                 created_at
             FROM approvals WHERE id = ?1",
            [id.as_str()],
            |row| {
                Ok(Asked {
                    chain: row.get("chain_id")?,
                    kind: row.get("kind")?,
                    agent: get_opt_id(row, "agent_id")?,
                    task: get_opt_id(row, "task_id")?,
                    connector: row.get("external_connector_id")?,
                    tool: row.get("external_tool")?,
                    born: row.get("created_at")?,
                })
            },
        )
        .optional()?
        .ok_or_else(|| StoreError::NotFound(format!("approval {id}")))?;
    if let Some(run) = by {
        if chain_of_run(conn, run)? != asked.chain {
            return Ok(Some(OTHER_WORK.into()));
        }
        let task: Option<TaskId> = conn.query_row(
            "SELECT task_id FROM runs WHERE id = ?1",
            [run.as_str()],
            |row| get_opt_id(row, "task_id"),
        )?;
        if asked.chain.is_some() && task != asked.task {
            return Ok(Some(OTHER_WORK.into()));
        }
    }
    let Some(chain) = &asked.chain else {
        return Ok(None);
    };
    let links = links(conn, chain)?;
    let born = match by {
        Some(run) => asked.born.min(run_born(conn, run)?),
        None => asked.born,
    };
    if let Some(over) = over(&links, born) {
        return Ok(Some(over.into()));
    }
    let Some(agent) = &asked.agent else {
        return Ok(None);
    };
    // A tracker change is about what was written, whoever has the task now.
    if let Some(task) = &asked.task
        && asked.kind != TRACKER_WRITE_KIND
    {
        let theirs: bool = conn.query_row(
            // A team's task waits for the owner once its agent has answered.
            "SELECT coalesce(assignee_agent_id, asked_agent_id,
                 iif(assignee_team_id IS NULL, '', ?2)) = ?2 FROM tasks WHERE id = ?1",
            params![task.as_str(), agent.as_str()],
            |row| row.get(0),
        )?;
        if !theirs {
            return Ok(Some(GIVEN_AWAY.into()));
        }
    }
    let (Some(connector), Some(tool)) = (&asked.connector, &asked.tool) else {
        return Ok(None);
    };
    Ok(may_use(conn, agent, connector, tool)?.map(str::to_owned))
}

/// Why this agent cannot use a tool now.
fn may_use(
    conn: &Connection,
    agent: &AgentId,
    connector: &str,
    tool: &str,
) -> Result<Option<&'static str>> {
    if connector == THREAD_WORDS {
        return Ok(None);
    }
    if connector == BROWSER {
        let on: bool = conn.query_row(
            "SELECT browser_enabled FROM agents WHERE id = ?1",
            [agent.as_str()],
            |row| row.get(0),
        )?;
        return Ok((!on).then_some(NO_BROWSER));
    }
    let connector = ConnectorId::from(connector);
    let stored: Option<(bool, bool)> = conn
        .query_row(
            "SELECT enabled, EXISTS (SELECT 1 FROM json_each(disabled_tools_json) WHERE value = ?2)
             FROM connectors WHERE id = ?1",
            params![connector.as_str(), tool],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    match stored {
        Some((true, false)) => {}
        Some((true, true)) => return Ok(Some(NO_TOOL)),
        _ => return Ok(Some(NO_CONNECTOR)),
    }
    let granted = CompanyDb::effective_grants_in(conn, Some(agent))?
        .into_iter()
        .any(|grant| {
            grant.connector_id == connector
                && match grant.scope {
                    ConnectorGrantScope::Connector => true,
                    ConnectorGrantScope::Tools(tools) => tools.contains(tool),
                }
        });
    Ok((!granted).then_some(NO_GRANT))
}

impl CompanyDb {
    /// Who asked for the work of this run, when another bot did. `None` is ordinary work. An error
    /// means that it cannot be told, and then nothing may go outside.
    pub fn asked_work_of_run(&self, run: &RunId) -> Result<Option<AskedWork>> {
        let conn = self.conn();
        asked_work(&conn, chain_of_run(&conn, run)?, run_born(&conn, run)?)
    }

    /// The same for a task, as it is now.
    pub fn asked_work_of_task(&self, task: &TaskId) -> Result<Option<AskedWork>> {
        let conn = self.conn();
        asked_work(&conn, chain_of_task(&conn, task)?, now_ms())
    }

    /// Why this run cannot use this approval because of the work it belongs to. What spends an
    /// approval asks again in its own transaction.
    pub fn approval_refusal(&self, id: &ApprovalId, run: &RunId) -> Result<Option<String>> {
        refusal(&self.conn(), id, Some(run))
    }
}

#[cfg(test)]
mod tests;
