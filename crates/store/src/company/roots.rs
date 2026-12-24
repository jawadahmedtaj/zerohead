//! Run authority is looked up on the connection doing the write. In particular a
//! task's current assignee, and the last run of an agent, are never authority.
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use zerohead_core::{AgentId, CommentId, InboxItemId, RunId, TaskId, WakeupId, now_ms};

use super::CompanyDb;
use crate::{Result, StoreError, db::get_opt_id};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunRoot {
    pub id: String,
    pub kind: String,
    pub used: i64,
    pub allowed: i64,
    pub bounded: bool,
    pub held: bool,
    pub revision: i64,
    pub return_task_id: Option<TaskId>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunCause {
    pub root_id: String,
    pub origin: String,
    pub purpose: String,
    pub rate_class: String,
    pub parent_run_id: Option<RunId>,
    pub chain_id: Option<String>,
    pub origin_chat_id: Option<TaskId>,
    pub origin_chat_generation: Option<i64>,
    pub final_answer: bool,
}

#[derive(Clone, Copy)]
pub(super) enum Start<'a> {
    OwnerTask,
    Message(&'a CommentId),
    Instruction,
    Routine(&'a str, i64),
    Trigger(&'a str, &'a str),
    Heartbeat(i64, i64),
    Run(&'a RunId),
    Request(&'a RunId),
    TaskEdge(&'a TaskId),
    Unknown,
}

#[derive(Default)]
pub(super) struct Lineage {
    pub root: Option<String>,
    pub parent: Option<String>,
    pub chain: Option<String>,
    pub chat: Option<String>,
    pub generation: Option<i64>,
}

impl Start<'_> {
    pub(super) fn resolve(
        self,
        db: &Connection,
        agent: Option<&AgentId>,
        task: Option<&TaskId>,
        now: i64,
    ) -> Result<Lineage> {
        let agent = agent.map(AgentId::as_str);
        let task = task.map(TaskId::as_str);
        let read = |row: &rusqlite::Row<'_>| {
            Ok(Lineage {
                root: row.get(0)?,
                parent: row.get(1)?,
                chain: row.get(2)?,
                chat: row.get(3)?,
                generation: row.get(4)?,
            })
        };
        let (kind, key) = match self {
            Self::Run(id) | Self::Request(id) => {
                let line = db.query_row(
                    "SELECT root_id,id,chain_id,origin_chat_id,origin_chat_generation,final_answer
                     FROM runs WHERE id=?", [id.as_str()], |r| Ok((read(r)?,r.get::<_,bool>(5)?))
                ).optional()?;
                return match line {
                    Some((_, true)) => Err(StoreError::Conflict(
                        "A final answer cannot start work.".into(),
                    )),
                    Some((line, false)) => Ok(line),
                    None => Ok(Lineage::default()),
                };
            }
            Self::TaskEdge(id) => return Ok(db
                .query_row(
                    "SELECT root_id,source_run_id,chain_id,origin_chat_id,origin_chat_generation
                 FROM task_causes JOIN tasks ON tasks.id=task_id WHERE task_id=?",
                    [id.as_str()],
                    read,
                )
                .optional()?
                .unwrap_or_default()),
            Self::Unknown => return Ok(Lineage::default()),
            Self::OwnerTask => (
                "owner_task",
                task.ok_or_else(|| StoreError::Invalid("Missing task.".into()))?
                    .to_owned(),
            ),
            Self::Instruction => ("owner_instruction", WakeupId::new().to_string()),
            Self::Message(id) => ("owner_message", id.to_string()),
            Self::Routine(id, slot) => ("routine", format!("{id}:{slot}")),
            Self::Trigger(id, event) => ("trigger", format!("{id}:{event}")),
            Self::Heartbeat(version, due) => {
                let agent =
                    agent.ok_or_else(|| StoreError::Invalid("Missing heartbeat agent.".into()))?;
                ("heartbeat", format!("{agent}:{version}:{due}"))
            }
        };
        db.execute(
            "INSERT INTO roots(id,kind,source_key,owner_agent_id,return_task_id,created_at)
             VALUES(?,?,?,?,?,?) ON CONFLICT(kind,source_key) DO NOTHING",
            params![WakeupId::new().as_str(), kind, key, agent, task, now],
        )?;
        let id = db.query_row(
            "SELECT id FROM roots WHERE kind=? AND source_key=?",
            params![kind, key],
            |r| r.get(0),
        )?;
        Ok(Lineage {
            root: Some(id),
            ..Default::default()
        })
    }
}

pub(super) fn record_task(
    db: &Connection,
    task: &TaskId,
    start: Start<'_>,
    now: i64,
) -> Result<()> {
    let agent: Option<AgentId> = db.query_row(
        "SELECT coalesce(assignee_agent_id,asked_agent_id) AS agent_id FROM tasks WHERE id=?",
        [task.as_str()],
        |r| get_opt_id(r, "agent_id"),
    )?;
    let line = start.resolve(db, agent.as_ref(), Some(task), now)?;
    db.execute(
        "INSERT INTO task_causes(task_id,root_id,source_run_id,chain_id) VALUES(?,?,?,?)
         ON CONFLICT(task_id) DO UPDATE SET root_id=excluded.root_id, source_run_id=excluded.source_run_id,
             chain_id=excluded.chain_id, revision=revision+1",
        params![task.as_str(), line.root, line.parent, line.chain],
    )?;
    if line.chat.is_some() {
        db.execute(
            "UPDATE tasks SET origin_chat_id=?,origin_chat_generation=? WHERE id=?",
            params![line.chat, line.generation, task.as_str()],
        )?;
    }
    Ok(())
}

pub(super) fn owner_comment<'a>(
    db: &Connection,
    task: &'a TaskId,
    comment: &'a CommentId,
    request: &'a mut Option<RunId>,
) -> Result<Start<'a>> {
    let open = db.query_row(
        "SELECT run_id FROM inbox_items WHERE task_id=? AND done_at IS NULL
         AND kind IN ('question','action_needed','decision') ORDER BY updated_at DESC,id DESC LIMIT 1",
        [task.as_str()], |r| get_opt_id(r,"run_id"),
    ).optional()?;
    Ok(match open {
        Some(Some(run)) => Start::Request(request.insert(run)),
        Some(None) => Start::TaskEdge(task),
        None => Start::Message(comment),
    })
}

fn root(db: &Connection, id: &str) -> Result<RunRoot> {
    db.query_row("SELECT * FROM roots WHERE id=?", [id], |r| {
        Ok(RunRoot {
            id: r.get("id")?,
            kind: r.get("kind")?,
            used: r.get("used")?,
            allowed: r.get("allowed")?,
            bounded: r.get("bounded")?,
            held: r.get("held")?,
            revision: r.get("revision")?,
            return_task_id: get_opt_id(r, "return_task_id")?,
        })
    })
    .optional()?
    .ok_or_else(|| StoreError::NotFound(format!("root {id}")))
}

fn refresh_markers(db: &Connection, id: &str) -> Result<()> {
    let mut stmt = db.prepare(
        "SELECT DISTINCT wakeup_id FROM wake_causes WHERE root_id=? AND state='pending'",
    )?;
    let wakes = stmt
        .query_map([id], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for wake in wakes {
        super::wakeups::project(db, &wake)?;
    }
    Ok(())
}

pub(super) fn hold(db: &Connection, root_id: Option<&str>, wake: &str) -> Result<()> {
    let (key, title, reopen) = if let Some(id) = root_id {
        let changed = db.execute(
            "UPDATE roots SET held=1,revision=revision+1 WHERE id=? AND held=0",
            [id],
        )? == 1;
        if changed {
            refresh_markers(db, id)?;
        }
        (
            format!("run_limit:{id}"),
            "Work paused at the run limit.",
            changed,
        )
    } else {
        let cause:Option<i64>=db.query_row(
            "SELECT coalesce((SELECT min(id) FROM wake_causes WHERE wakeup_id=?1 AND state='pending'
             AND root_id IS NULL),cause_id) FROM wakeups WHERE id=?1",[wake],|r|r.get(0),
        )?;
        (
            format!(
                "unknown_start:{}",
                cause.map_or_else(|| wake.to_owned(), |id| id.to_string())
            ),
            "Work paused because its start could not be verified.",
            false,
        )
    };
    db.execute(
        "INSERT INTO inbox_items(id,cause_key,kind,source,title,agent_id,task_id,created_at,updated_at)
        SELECT ?1,?2,'note','system',?3,agent_id,task_id,?4,?4 FROM wakeups WHERE id=?5
        ON CONFLICT(cause_key) DO UPDATE SET done_at=NULL,read_at=NULL,updated_at=excluded.updated_at
         WHERE ?6 AND inbox_items.done_at IS NOT NULL",
        params![InboxItemId::new().as_str(),key,title,now_ms(),wake,reopen],
    )?;
    Ok(())
}

impl CompanyDb {
    pub fn run_cause(&self, run: &RunId) -> Result<RunCause> {
        Ok(self
            .conn()
            .query_row("SELECT * FROM runs WHERE id=?", [run.as_str()], |r| {
                Ok(RunCause {
                    root_id: r.get("root_id")?,
                    origin: r.get("origin")?,
                    purpose: r.get("purpose")?,
                    rate_class: r.get("rate_class")?,
                    parent_run_id: get_opt_id(r, "parent_run_id")?,
                    chain_id: r.get("chain_id")?,
                    origin_chat_id: get_opt_id(r, "origin_chat_id")?,
                    origin_chat_generation: r.get("origin_chat_generation")?,
                    final_answer: r.get("final_answer")?,
                })
            })?)
    }

    pub fn run_root(&self, id: &str) -> Result<RunRoot> {
        root(&self.conn(), id)
    }

    /// Future work tools must use this same update inside the transaction accepting work.
    pub fn bound_run_root(&self, id: &str) -> Result<RunRoot> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let changed = tx.execute(
            "UPDATE roots SET bounded=1,revision=revision+1
             WHERE id=? AND bounded=0",
            [id],
        )?;
        if changed == 1 {
            let view = root(&tx, id)?;
            if view.used >= view.allowed - 1 {
                // A bound may be applied during a run, before its next input exists.
                let wake:Option<String>=tx.query_row(
                    "SELECT id FROM wakeups WHERE root_id=? ORDER BY status='pending' DESC,id LIMIT 1",
                    [id],|r|r.get(0),
                ).optional()?;
                hold(&tx, Some(id), wake.as_deref().unwrap_or_default())?;
            } else {
                refresh_markers(&tx, id)?;
            }
        }
        let view = root(&tx, id)?;
        tx.commit()?;
        Ok(view)
    }

    pub fn extend_run_root(&self, id: &str, revision: i64, request: &str) -> Result<RunRoot> {
        if request.trim().is_empty() {
            return Err(StoreError::Invalid("Missing request ID.".into()));
        }
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some(prior) = tx
            .query_row(
                "SELECT from_revision FROM root_extensions WHERE root_id=? AND request_id=?",
                params![id, request],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
        {
            if prior == revision {
                return root(&tx, id);
            }
            return Err(StoreError::Conflict("Request already used.".into()));
        }
        if tx.execute(
            "UPDATE roots SET allowed=allowed+12,revision=revision+1,held=0
             WHERE id=? AND bounded=1 AND held=1 AND revision=?",
            params![id, revision],
        )? != 1
        {
            return Err(StoreError::Conflict(
                "The run limit changed or is not on hold.".into(),
            ));
        }
        tx.execute(
            "INSERT INTO root_extensions VALUES(?,?,?)",
            params![id, request, revision],
        )?;
        tx.execute(
            "UPDATE inbox_items SET done_at=?1,read_at=?1,updated_at=?1 WHERE cause_key=?2",
            params![now_ms(), format!("run_limit:{id}")],
        )?;
        refresh_markers(&tx, id)?;
        let view = root(&tx, id)?;
        tx.commit()?;
        Ok(view)
    }
}
