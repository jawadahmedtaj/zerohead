//! Run authority is looked up on the connection doing the write. In particular a
//! task's current assignee, and the last run of an agent, are never authority.
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use zerohead_core::{AgentId, CommentId, InboxItemId, RunId, TaskId, WakeupId, now_ms};

use super::CompanyDb;
use crate::{Result, StoreError, db::get_opt_id};

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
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

impl RunRoot {
    pub fn view(self) -> Result<zerohead_core::RootView> {
        Ok(zerohead_core::RootView {
            id: self.id.into(),
            kind: zerohead_core::parse_enum(&self.kind)
                .ok_or_else(|| StoreError::Conflict("The start of this work is unknown.".into()))?,
            used: self.used,
            allowed: self.allowed,
            bounded: self.bounded,
            held: self.held,
            revision: self.revision,
            return_task_id: self.return_task_id,
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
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
    /// A start that exists already, by its ID.
    Root(&'a str),
    /// What came of a request goes back under the start of the request, by its ID, and into the
    /// work of the run that asked.
    Back(&'a str, &'a RunId),
    /// The owner asks for the messages of this run once more, with the key of his press.
    Again(&'a RunId, &'a str),
    /// The owner lets a reply that ran out of time go on as a task, once.
    GoOn(&'a RunId),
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
                    &format!("SELECT root_id,id,{},origin_chat_id,origin_chat_generation,final_answer
                     FROM runs r WHERE id=?", super::guard::run_chain("r")),
                    [id.as_str()], |r| Ok((read(r)?,r.get::<_,bool>(5)?))
                ).optional()?;
                return match line {
                    Some((_, true)) => Err(StoreError::Conflict(
                        "A final answer cannot start work.".into(),
                    )),
                    Some((line, false)) => {
                        // A run can still call a tool in the moment before it is stopped.
                        super::bot_chats::refuse_ended(db, id)?;
                        Ok(line)
                    }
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
            Self::Root(id) => {
                return Ok(Lineage {
                    root: Some(id.to_owned()),
                    ..Default::default()
                });
            }
            Self::Back(id, run) => {
                return Ok(Lineage {
                    root: Some(id.to_owned()),
                    chain: super::guard::chain_of_run(db, run)?,
                    ..Default::default()
                });
            }
            Self::Unknown => return Ok(Lineage::default()),
            Self::Again(run, key) => ("owner_instruction", format!("again:{run}:{key}")),
            Self::GoOn(run) => ("owner_instruction", format!("go_on:{run}")),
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
        // What the owner writes or asks for in a bot's chat may start 12 runs, counted from the
        // first (`plan/51` appendix B). It is bounded when it is made, so no run of it was free.
        // So is work that came from a chat and is tried again.
        let of_chat = matches!(self, Self::Again(..));
        let bounded: bool = (of_chat || matches!(self, Self::Message(_) | Self::Instruction))
            && db.query_row(
                "SELECT EXISTS (SELECT 1 FROM tasks t JOIN company_settings s ON s.id=1
                     WHERE t.id=? AND s.bot_chats_on=1
                       AND (t.kind='chat' OR (? AND t.origin_chat_id IS NOT NULL)))",
                params![task, of_chat],
                |r| r.get(0),
            )?;
        db.execute(
            "INSERT INTO roots(id,kind,source_key,owner_agent_id,return_task_id,created_at,bounded)
             VALUES(?,?,?,?,?,?,?) ON CONFLICT(kind,source_key) DO NOTHING",
            params![
                WakeupId::new().as_str(),
                kind,
                key,
                agent,
                task,
                now,
                bounded
            ],
        )?;
        let id = db.query_row(
            "SELECT id FROM roots WHERE kind=? AND source_key=?",
            params![kind, key],
            |r| r.get(0),
        )?;
        if let Self::Again(run, _) = self {
            // Its parent is the run that failed, so it takes the same messages.
            return Ok(db.query_row(
                &format!(
                    "SELECT ?2,id,{},origin_chat_id,origin_chat_generation FROM runs r WHERE id=?1",
                    super::guard::run_chain("r")
                ),
                params![run.as_str(), id],
                read,
            )?);
        }
        Ok(Lineage {
            root: Some(id),
            chain: match self {
                Self::GoOn(run) => super::guard::chain_of_run(db, run)?,
                _ => None,
            },
            ..Default::default()
        })
    }
}

/// Whether something new can still be started from here: the run was not a final answer, its
/// conversation was not stopped, and there are runs left.
pub(super) fn can_go_on(db: &Connection, start: Start<'_>) -> Result<bool> {
    if !matches!(
        start,
        Start::Run(_) | Start::Request(_) | Start::TaskEdge(_)
    ) {
        return Ok(true);
    }
    let line = match start.resolve(db, None, None, 0) {
        Ok(line) => line,
        Err(StoreError::Conflict(_)) => return Ok(false),
        Err(error) => return Err(error),
    };
    let Some(root) = line.root else {
        return Ok(false);
    };
    let root = root_view(db, &root)?;
    Ok(!root.held && (!root.bounded || root.used < root.allowed - 1))
}

/// The start a run or task belongs to, also when nothing can be started from it any more.
pub(super) fn root_of(db: &Connection, start: Start<'_>) -> Result<Option<String>> {
    let (sql, id) = match start {
        Start::Run(run) | Start::Request(run) => {
            ("SELECT root_id FROM runs WHERE id = ?1", run.as_str())
        }
        Start::TaskEdge(task) => (
            "SELECT root_id FROM task_causes WHERE task_id = ?1",
            task.as_str(),
        ),
        _ => return Ok(None),
    };
    Ok(db
        .query_row(sql, [id], |row| row.get(0))
        .optional()?
        .flatten())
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
             chain_id=coalesce(excluded.chain_id,iif((SELECT kind FROM tasks WHERE id=task_causes.task_id)='chat',NULL,task_causes.chain_id)),
             revision=revision+1",
        params![task.as_str(), line.root, line.parent, line.chain],
    )?;
    super::guard::take_from_parent(db, task)?;
    if line.chat.is_some() {
        db.execute(
            // A chat is its own conversation, whoever made it.
            "UPDATE tasks SET origin_chat_id=?1,origin_chat_generation=?2,
                 origin_chat_epoch=(SELECT epoch FROM bot_chats WHERE task_id=?1)
             WHERE id=?3 AND kind!='chat'",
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
    let open = db
        .query_row(
            &format!(
                "SELECT run_id FROM inbox_items WHERE task_id=? AND done_at IS NULL
         AND kind IN {} ORDER BY updated_at DESC,id DESC LIMIT 1",
                super::inbox::answered_by_words(db, task)?
            ),
            [task.as_str()],
            |r| get_opt_id(r, "run_id"),
        )
        .optional()?;
    Ok(match open {
        Some(Some(run)) => Start::Request(request.insert(run)),
        Some(None) => Start::TaskEdge(task),
        None => Start::Message(comment),
    })
}

fn root_view(db: &Connection, id: &str) -> Result<RunRoot> {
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
    if let Some(id) = root_id {
        let changed = db.execute(
            "UPDATE roots SET held=1,revision=revision+1 WHERE id=? AND held=0",
            [id],
        )? == 1;
        if changed {
            refresh_markers(db, id)?;
        }
        let view = root_view(db, id)?;
        let title = if view.used == view.allowed - 1 {
            format!(
                "{} of {} runs used. One is saved for the final answer.",
                view.used, view.allowed
            )
        } else {
            format!("Work paused after {} runs.", view.used)
        };
        db.execute("INSERT INTO inbox_items(id,cause_key,kind,source,title,body,agent_id,task_id,created_at,updated_at,root_id,root_revision)
          SELECT ?1,'run_limit:'||r.id,'run_limit','system',?2,
              coalesce((SELECT 'Task '||number||': '||title||char(10) FROM tasks WHERE id=coalesce(w.task_id,r.return_task_id)),'')||'Continue allows 12 more runs.',
              coalesce(w.agent_id,r.owner_agent_id),coalesce(w.task_id,r.return_task_id),?3,?3,r.id,r.revision
          FROM roots r LEFT JOIN wakeups w ON w.id=?4 WHERE r.id=?5
          ON CONFLICT(cause_key) DO UPDATE SET done_at=NULL,read_at=NULL,updated_at=excluded.updated_at,title=excluded.title,
          body=excluded.body,agent_id=excluded.agent_id,task_id=excluded.task_id,root_revision=excluded.root_revision
          WHERE inbox_items.root_revision IS NOT excluded.root_revision",
          params![InboxItemId::new().as_str(),title,now_ms(),wake,id])?;
        return Ok(());
    }
    let cause: Option<i64> = db.query_row(
        "SELECT coalesce((SELECT min(id) FROM wake_causes WHERE wakeup_id=?1 AND state='pending'
             AND root_id IS NULL),cause_id) FROM wakeups WHERE id=?1",
        [wake],
        |r| r.get(0),
    )?;
    let key = format!(
        "unknown_start:{}",
        cause.map_or_else(|| wake.to_owned(), |id| id.to_string())
    );
    db.execute(
        "INSERT INTO inbox_items(id,cause_key,kind,source,title,agent_id,task_id,created_at,updated_at)
        SELECT ?1,?2,'note','system',?3,agent_id,task_id,?4,?4 FROM wakeups WHERE id=?5
        ON CONFLICT(cause_key) DO NOTHING",
        params![InboxItemId::new().as_str(),key,"Work paused because its start could not be verified.",now_ms(),wake],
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
        root_view(&self.conn(), id)
    }

    pub fn take_root_updates(
        &self,
    ) -> Result<Vec<(zerohead_core::RootView, Option<zerohead_core::InboxItem>)>> {
        let mut conn = self.conn();
        if !conn
            .prepare_cached("SELECT 1 FROM changed_roots LIMIT 1")?
            .exists([])?
        {
            return Ok(vec![]);
        }
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let ids = tx
            .prepare("DELETE FROM changed_roots RETURNING id")?
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut updates = Vec::new();
        for id in ids {
            updates.push((
                root_view(&tx, &id)?.view()?,
                tx.query_row(
                    "SELECT * FROM inbox_items WHERE cause_key=?",
                    [format!("run_limit:{id}")],
                    super::inbox::inbox_item_from_row,
                )
                .optional()?,
            ));
        }
        tx.commit()?;
        Ok(updates)
    }

    pub fn bound_run_root(&self, id: &str) -> Result<RunRoot> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let view = match bound_in(&tx, id)? {
            Ok(view) | Err(view) => view,
        };
        tx.commit()?;
        Ok(view)
    }
}

/// Call before writing any work. On an inner Err commit only the hold and
/// refuse the work. An outer Err rolls back the entire transaction.
pub(super) fn bound_in(
    tx: &rusqlite::Transaction<'_>,
    id: &str,
) -> Result<std::result::Result<RunRoot, RunRoot>> {
    let changed = tx.execute(
        "UPDATE roots SET bounded=1,revision=revision+1
             WHERE id=? AND bounded=0",
        [id],
    )?;
    let view = root_view(tx, id)?;
    if view.held || view.used >= view.allowed - 1 {
        // A bound may be applied during a run, before its next input exists.
        let wake: Option<String> = tx
            .query_row(
                "SELECT wakeup_id FROM wake_causes WHERE root_id=?
             ORDER BY state='pending' DESC,id DESC LIMIT 1",
                [id],
                |r| r.get(0),
            )
            .optional()?;
        hold(tx, Some(id), wake.as_deref().unwrap_or_default())?;
        return Ok(Err(root_view(tx, id)?));
    } else if changed == 1 {
        refresh_markers(tx, id)?;
    }
    Ok(Ok(view))
}

impl CompanyDb {
    pub fn extend_run_root(&self, id: &str, revision: i64, request: &str) -> Result<RunRoot> {
        if request.trim().is_empty() || request.len() > 128 {
            return Err(StoreError::Invalid("Missing request ID.".into()));
        }
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some(prior) = tx
            .query_row(
                "SELECT from_revision,response FROM root_extensions WHERE root_id=? AND request_id=?",
                params![id, request],
                |r| Ok((r.get::<_, i64>(0)?,r.get::<_,Option<String>>(1)?)),
            )
            .optional()?
        {
            if prior.0 == revision {
                return match prior.1 {
                    Some(response)=>serde_json::from_str(&response).map_err(|_| {
                        StoreError::Conflict("Could not read the previous answer.".into())
                    }),
                    None=>root_view(&tx,id)
                };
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
        let view = root_view(&tx, id)?;
        tx.execute(
            "INSERT INTO root_extensions VALUES(?,?,?,?)",
            params![id, request, revision, serde_json::json!(view).to_string()],
        )?;
        tx.execute(
            "UPDATE inbox_items SET done_at=?1,read_at=?1,updated_at=?1 WHERE cause_key=?2",
            params![now_ms(), format!("run_limit:{id}")],
        )?;
        refresh_markers(&tx, id)?;
        tx.commit()?;
        Ok(view)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::company::tests::{company_db, new_agent};

    #[test]
    fn a_hold_and_its_receipt_survive_reopening_without_creating_work() {
        let (dir, db) = company_db();
        let agent = db.create_agent(new_agent("Ada", None)).unwrap();
        db.request_owner_run(&agent.id, None).unwrap();
        let root: String = db
            .conn()
            .query_row("SELECT id FROM roots", [], |r| r.get(0))
            .unwrap();
        db.conn().execute("UPDATE roots SET used=12", []).unwrap();
        let held = db.bound_run_root(&root).unwrap();
        drop(db);
        let db = CompanyDb::open(dir.path()).unwrap();
        assert!(db.ready_wakeups().unwrap().is_empty());
        assert!(
            db.extend_run_root(&root, held.revision - 1, "stale")
                .is_err()
        );
        let receipt = db.extend_run_root(&root, held.revision, "ok").unwrap();
        assert_eq!(receipt.allowed, 24);
        drop(db);
        let db = CompanyDb::open(dir.path()).unwrap();
        assert_eq!(
            db.extend_run_root(&root, held.revision, "ok").unwrap(),
            receipt
        );
        assert_eq!(db.ready_wakeups().unwrap().len(), 1);
        assert_eq!(db.list_inbox_items(false, now_ms()).unwrap().needs_count, 0);
    }
}
