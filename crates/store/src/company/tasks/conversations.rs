//! What the agent tools ask about conversations (`plan/51` appendix H): which tasks and runs of a
//! list a run may only know the state of, and what must wait for the owner because it comes from a
//! thread. One task is asked with [`CompanyDb::sight_of_task`], and the rules here are the same.
//! Until chats are switched on nothing is hidden and nothing waits.

use std::collections::{HashMap, HashSet};

use rusqlite::{Connection, OptionalExtension, Transaction, params};
use zerohead_core::{Actor, AgentId, RunId, TaskId};

use super::super::inbox::validate_agent_notice;
use super::super::run_lanes::chats_on;
use super::super::{AgentNoticeParams, CompanyDb, KeptWork, get_actor};
use crate::db::{get_id, get_opt_id};
use crate::{Result, StoreError};

/// The whole text of a message of a chat, and which agent wrote it when another row says so.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatWords {
    pub text: String,
    pub author: Option<Actor>,
}

/// The conversation a run is in, its own talk or work that came from there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunChat {
    pub chat: TaskId,
    /// It is a chat of the run's own agent. In work another bot handed over it is not.
    pub own: bool,
    pub thread: bool,
    /// Nobody started it fresh, stopped or deleted it since the run began.
    pub current: bool,
}

struct Asker {
    agent: AgentId,
    chat: Option<TaskId>,
    generation: Option<i64>,
}

fn asker(conn: &Connection, run: &RunId) -> Result<Asker> {
    conn.query_row(
        "SELECT agent_id, origin_chat_generation, coalesce(origin_chat_id,
             (SELECT task_id FROM bot_chats WHERE task_id = runs.task_id)) AS chat
         FROM runs WHERE id = ?1",
        [run.as_str()],
        |row| {
            Ok(Asker {
                agent: get_id(row, "agent_id")?,
                chat: get_opt_id(row, "chat")?,
                generation: row.get("origin_chat_generation")?,
            })
        },
    )
    .optional()?
    .ok_or_else(|| StoreError::NotFound(format!("run {run}")))
}

fn as_json<'a>(ids: impl Iterator<Item = &'a str>) -> String {
    serde_json::json!(ids.collect::<Vec<_>>()).to_string()
}

/// The tasks of `ids` that belong to another conversation than the run's, and those that are not
/// there. A chat is seen only by its own bot, also when another bot's run came from it.
pub(in crate::company) fn hidden_tasks_in(
    conn: &Connection,
    run: &RunId,
    ids: &[TaskId],
) -> Result<HashSet<TaskId>> {
    if ids.is_empty() || !chats_on(conn)? {
        return Ok(HashSet::new());
    }
    let me = asker(conn, run)?;
    let mut hidden: HashSet<TaskId> = ids.iter().cloned().collect();
    // The bot of the conversation sees all of its work. One that was asked sees its own request.
    let mut seen = conn.prepare_cached(&format!(
        "SELECT t.id FROM tasks t LEFT JOIN bot_chats c ON c.task_id = t.origin_chat_id
         WHERE t.id IN (SELECT value FROM json_each(?1)) AND iif(t.kind = 'chat',
             t.origin_chat_id = ?3 AND t.assignee_agent_id = ?2,
             t.origin_chat_id IS NULL
             OR (t.origin_chat_id = ?3 AND (c.agent_id = ?2 OR {}))
             OR (coalesce(t.assignee_agent_id, t.asked_agent_id) = ?2 AND c.agent_id != ?2))",
        super::super::guard::of_same_request("t", "?4")
    ))?;
    let seen = seen.query_map(
        params![
            as_json(ids.iter().map(TaskId::as_str)),
            me.agent.as_str(),
            me.chat.as_ref().map(TaskId::as_str),
            super::super::guard::chain_of_run(conn, run)?,
        ],
        |row| get_id::<TaskId>(row, "id"),
    )?;
    for id in seen {
        hidden.remove(&id?);
    }
    hidden.extend(super::super::asks::kept_tasks(conn, &me.agent, ids)?.into_keys());
    Ok(hidden)
}

/// Makes what this run just changed on a task wait for the owner before it goes to a project
/// tracker, also where edits are sent by themselves. Only for a run in a thread, and for one of work
/// another bot asked for. An edit of the same agent that was not sent yet waits with it.
pub(super) fn hold_tracker_edits(tx: &Transaction<'_>, run: &RunId, task: &TaskId) -> Result<()> {
    tx.execute(
        "UPDATE tracker_outbox SET requires_approval = 1
         WHERE requires_approval = 0
           AND link_id IN (SELECT id FROM tracker_task_links WHERE task_id = ?2)
           AND actor = (SELECT 'agent:' || r.agent_id FROM runs r
               JOIN bot_chats c ON c.task_id = r.origin_chat_id AND c.agent_id = r.agent_id
               JOIN company_settings s ON s.id = 1 AND s.bot_chats_on = 1
               WHERE r.id = ?1 AND c.is_main = 0)",
        params![run.as_str(), task.as_str()],
    )?;
    super::super::guard::hold_tracker_edits(tx, run, task)
}

impl CompanyDb {
    /// The conversation of a run, or `None` for ordinary work and until chats are switched on.
    pub fn chat_of_run(&self, run: &RunId) -> Result<Option<RunChat>> {
        let conn = self.conn();
        if !chats_on(&conn)? {
            return Ok(None);
        }
        let me = asker(&conn, run)?;
        let Some(chat) = me.chat else {
            return Ok(None);
        };
        Ok(Some(conn.query_row(
            "SELECT c.agent_id = ?2 AS own, c.is_main = 0 AS thread,
                 c.generation = coalesce(r.origin_chat_generation, c.generation)
                 AND c.epoch = coalesce(r.origin_chat_epoch, c.epoch)
                 AND c.deleted_at IS NULL AS current
             FROM bot_chats c JOIN runs r ON r.id = ?3 WHERE c.task_id = ?1",
            params![chat.as_str(), me.agent.as_str(), run.as_str()],
            |row| {
                Ok(RunChat {
                    own: row.get("own")?,
                    thread: row.get("thread")?,
                    current: row.get("current")?,
                    chat: chat.clone(),
                })
            },
        )?))
    }

    /// The tasks of `ids` this run may only know the number, the state and the assignee of. An
    /// unknown run is an error, so nothing is shown.
    pub fn hidden_tasks(&self, run: &RunId, ids: &[TaskId]) -> Result<HashSet<TaskId>> {
        hidden_tasks_in(&self.conn(), run, ids)
    }

    /// The runs of `ids` that belong to another conversation, by their own mark or their task's.
    /// Of its own conversation a run also does not see the talk from before it started fresh.
    pub fn hidden_runs(&self, run: &RunId, ids: &[RunId]) -> Result<HashSet<RunId>> {
        let conn = self.conn();
        if ids.is_empty() || !chats_on(&conn)? {
            return Ok(HashSet::new());
        }
        let me = asker(&conn, run)?;
        let mut hidden: HashSet<RunId> = ids.iter().cloned().collect();
        let mut seen = conn.prepare_cached(&format!(
            "SELECT id FROM (
                 SELECT r.id, r.agent_id, {} AS same, r.origin_chat_generation AS generation,
                     coalesce(r.origin_chat_id, t.origin_chat_id) AS chat,
                     r.task_id IS NOT NULL AND t.kind != 'chat' AS work,
                     coalesce(t.kind = 'chat', 0) AS talk
                 FROM runs r LEFT JOIN tasks t ON t.id = r.task_id
                 WHERE r.id IN (SELECT value FROM json_each(?1))) x
             LEFT JOIN bot_chats c ON c.task_id = x.chat
             WHERE iif(x.chat IS NULL, NOT x.talk,
                 (x.chat = ?3 AND ((x.work AND (c.agent_id = ?2 OR x.same))
                     OR (x.agent_id = ?2 AND x.generation IS ?4)))
                 OR (NOT x.talk AND x.agent_id = ?2 AND c.agent_id != ?2))",
            super::super::guard::of_same_request("t", "?5")
        ))?;
        let seen = seen.query_map(
            params![
                as_json(ids.iter().map(RunId::as_str)),
                me.agent.as_str(),
                me.chat.as_ref().map(TaskId::as_str),
                me.generation,
                super::super::guard::chain_of_run(&conn, run)?,
            ],
            |row| get_id::<RunId>(row, "id"),
        )?;
        for id in seen {
            hidden.remove(&id?);
        }
        for id in ids {
            if hidden.contains(id) {
                continue;
            }
            // A run without a task can come from such work too.
            let by: AgentId = conn.query_row(
                "SELECT agent_id FROM runs WHERE id = ?1",
                [id.as_str()],
                |row| get_id(row, "agent_id"),
            )?;
            let chain = super::super::guard::chain_of_run(&conn, id)?;
            if by != me.agent
                && super::super::asks::keeps_words(&conn, &me.agent, chain.as_deref(), Some(&by))?
            {
                hidden.insert(id.clone());
            }
        }
        Ok(hidden)
    }

    /// Those of `ids` whose words are kept from this run's agent, because a bot with low trust did
    /// them for it, and what may be told of them. All of them are among [`Self::hidden_tasks`].
    pub fn kept_back(&self, run: &RunId, ids: &[TaskId]) -> Result<HashMap<TaskId, KeptWork>> {
        let conn = self.conn();
        let me = asker(&conn, run)?;
        super::super::asks::kept_tasks(&conn, &me.agent, ids)
    }

    /// Whether a task belongs to a chat: the chat itself, or work that came from there.
    pub fn task_is_of_chat(&self, task: &TaskId, chat: &TaskId) -> Result<bool> {
        Ok(self.conn().query_row(
            "SELECT origin_chat_id IS ?2 FROM tasks WHERE id = ?1",
            params![task.as_str(), chat.as_str()],
            |row| row.get(0),
        )?)
    }

    /// When a message of a chat was written, or `None` when there is no such message.
    pub fn chat_entry_time(&self, chat: &TaskId, seq: i64) -> Result<Option<i64>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT created_at FROM bot_chat_entries WHERE chat_task_id = ?1 AND seq = ?2",
                params![chat.as_str(), seq],
                |row| row.get(0),
            )
            .optional()?)
    }

    /// Refuses what `report_up` and `flag_for_owner` would refuse for its words alone.
    pub fn check_agent_notice(&self, notice: &AgentNoticeParams) -> Result<()> {
        validate_agent_notice(notice).map(drop)
    }

    /// The words of some messages of a chat. A search result holds only the part that matched.
    pub fn chat_words(&self, chat: &TaskId, seqs: &[i64]) -> Result<HashMap<i64, ChatWords>> {
        let conn = self.conn();
        let mut words = conn.prepare_cached(
            "SELECT e.seq, coalesce(e.text, m.body, r.result_text, '') AS text,
                 coalesce(m.author, iif(e.kind = 'result' AND r.agent_id != c.agent_id,
                     'agent:' || r.agent_id, NULL)) AS author
             FROM bot_chat_entries e JOIN bot_chats c ON c.task_id = e.chat_task_id
             LEFT JOIN task_comments m ON e.ref_type = 'comment' AND m.id = e.ref_id
             LEFT JOIN runs r ON e.ref_type = 'run' AND r.id = e.ref_id
             WHERE e.chat_task_id = ?1 AND e.seq IN (SELECT value FROM json_each(?2))",
        )?;
        let words = words.query_map(
            params![chat.as_str(), serde_json::json!(seqs).to_string()],
            |row| {
                let author = match row.get::<_, Option<String>>("author")? {
                    Some(_) => Some(get_actor(row, "author")?),
                    None => None,
                };
                Ok((
                    row.get("seq")?,
                    ChatWords {
                        text: row.get("text")?,
                        author,
                    },
                ))
            },
        )?;
        Ok(words.collect::<rusqlite::Result<_>>()?)
    }
}

#[cfg(test)]
mod tests {
    use zerohead_core::{AgentId, ApprovalDecision, RunStatus};

    use super::super::tests::new_task;
    use super::*;
    use crate::company::tests::{company_db, new_agent};
    use crate::{
        ApprovalRequest, ChatSearch, ChatSend, ExternalRequest, NewThread, Sight, ThreadStart,
    };

    struct World {
        _dir: tempfile::TempDir,
        db: CompanyDb,
        ada: AgentId,
        max: AgentId,
        main: TaskId,
        threads: [TaskId; 2],
    }

    /// Ada with a main chat and two threads, and Max.
    fn world() -> World {
        let (dir, db) = company_db();
        let mut ada = new_agent("Ada", None);
        ada.independent = true;
        let ada = db.create_agent(ada).unwrap().id;
        let max = db.create_agent(new_agent("Max", None)).unwrap().id;
        db.reconcile_bot_chats(true).unwrap();
        let main = db.open_main_chat(&ada).unwrap().task_id;
        let threads = ["Printer", "Party"].map(|title| {
            db.make_thread(&NewThread {
                agent_id: &ada,
                title: Some(title),
                start: ThreadStart::Without,
                key: None,
            })
            .unwrap()
            .task_id
        });
        World {
            _dir: dir,
            db,
            ada,
            max,
            main,
            threads,
        }
    }

    impl World {
        fn start(&self, task: &TaskId) -> RunId {
            let wakeup = self
                .db
                .ready_wakeups()
                .unwrap()
                .into_iter()
                .find(|w| w.task_id.as_ref() == Some(task))
                .expect("something waits for this task");
            self.db.claim_wakeup(&wakeup).unwrap().expect("a run").id
        }

        fn talk(&self, chat: &TaskId, words: &str) -> RunId {
            self.db
                .send_to_chat(&ChatSend {
                    chat,
                    generation: 1,
                    key: RunId::new().as_str(),
                    body: words,
                    reply_to_seq: None,
                    invocation: None,
                    upload_ids: &[],
                    uploads: &[],
                })
                .unwrap();
            self.start(chat)
        }

        fn work(&self, run: Option<&RunId>, title: &str, agent: &AgentId) -> TaskId {
            let mut new = new_task(title, Some(agent));
            match run {
                Some(run) => {
                    new.created_by = Actor::Agent(self.ada.clone());
                    self.db.create_task_with_tool_activity(new, run)
                }
                None => {
                    let task = self.db.create_task(new).unwrap();
                    self.db.request_owner_run(agent, Some(&task.id)).unwrap();
                    Ok(task)
                }
            }
            .unwrap()
            .id
        }

        fn ask(&self, run: &RunId, task: Option<&TaskId>) -> (zerohead_core::ApprovalId, bool) {
            let request = ApprovalRequest {
                kind: "external_action".into(),
                title: "Send it?".into(),
                details: String::new(),
                agent_id: self.ada.clone(),
                run_id: run.clone(),
                task_id: task.cloned(),
                actor: Actor::Agent(self.ada.clone()).to_string(),
            };
            let external = ExternalRequest {
                source_note_path: None,
                agent_id: self.ada.to_string(),
                connector_id: "mail".into(),
                connector_name: "Mail".into(),
                tool: "send".into(),
                exposed_name: "x_mail_send".into(),
                arguments: serde_json::json!({}),
                arguments_digest: "same".into(),
                arguments_summary: String::new(),
            };
            let (approval, created) = self
                .db
                .request_external_approval(&request, &external)
                .unwrap();
            (approval.id, created)
        }

        fn usable(&self, run: &RunId) -> Option<zerohead_core::ApprovalId> {
            self.db
                .usable_external_approval(&self.ada, run, "mail", "send", "same", None)
                .unwrap()
                .map(|(id, _)| id)
        }
    }

    #[test]
    fn a_list_hides_what_one_look_hides_and_a_chat_is_only_its_bots() {
        let w = world();
        let [one, two] = &w.threads;
        let runs = [&w.main, one, two].map(|chat| w.talk(chat, "Hello"));
        let mut tasks = vec![w.main.clone(), one.clone(), two.clone()];
        for run in &runs {
            tasks.push(w.work(Some(run), "Mine", &w.ada));
        }
        let handed = w.work(Some(&runs[1]), "For Max", &w.max);
        let plain = w.work(None, "Plain", &w.ada);
        tasks.extend([handed.clone(), plain.clone()]);
        let maxs = w.start(&handed);
        let ordinary = w.start(&plain);
        for run in runs.iter().chain([&maxs, &ordinary]) {
            let hidden = w.db.hidden_tasks(run, &tasks).unwrap();
            for task in &tasks {
                let alone = w.db.sight_of_task(run, task).unwrap() == Sight::State;
                // Max works for this thread and still does not read the talk in it.
                let alone = alone || (run == &maxs && task == one);
                assert_eq!(hidden.contains(task), alone, "{run} {task}");
            }
        }
        let hidden = |run: &RunId, of: &RunId| {
            !w.db
                .hidden_runs(run, std::slice::from_ref(of))
                .unwrap()
                .is_empty()
        };
        assert!(!hidden(&runs[1], &runs[1]) && !hidden(&runs[1], &maxs));
        assert!(!hidden(&runs[1], &ordinary) && !hidden(&maxs, &maxs));
        for (run, of) in [
            (&runs[1], &runs[0]),
            (&runs[0], &runs[1]),
            (&ordinary, &maxs),
            (&maxs, &runs[1]),
        ] {
            assert!(hidden(run, of), "{run} {of}");
        }
        // What is not there, and a run that is not there, show nothing.
        assert_eq!(w.db.hidden_tasks(&maxs, &[TaskId::new()]).unwrap().len(), 1);
        assert_eq!(w.db.hidden_runs(&maxs, &[RunId::new()]).unwrap().len(), 1);
        assert!(w.db.hidden_tasks(&RunId::new(), &tasks).is_err());
        assert!(w.db.chat_of_run(&RunId::new()).is_err());
        // Switched off, nothing is hidden.
        w.db.conn()
            .execute("UPDATE company_settings SET bot_chats_on = 0", [])
            .unwrap();
        assert!(w.db.hidden_tasks(&ordinary, &tasks).unwrap().is_empty());
        assert!(w.db.hidden_runs(&ordinary, &runs).unwrap().is_empty());
        assert_eq!(w.db.chat_of_run(&runs[1]).unwrap(), None);
    }

    #[test]
    fn each_conversation_has_its_own_approval_and_loses_it_when_it_ends() {
        let w = world();
        let [one, two] = &w.threads;
        let (first, second) = (w.talk(one, "Send it"), w.talk(two, "Send it"));
        let (a, _) = w.ask(&first, Some(one));
        assert_eq!(w.ask(&first, Some(one)), (a.clone(), false), "asked twice");
        let (b, created) = w.ask(&second, Some(two));
        assert!(created && a != b);
        w.db.decide_approval(&a, ApprovalDecision::Approved, None, "user", None)
            .unwrap();
        assert_eq!(w.usable(&first), Some(a.clone()));
        assert_eq!(w.usable(&second), None);
        assert!(!w.db.approval_is_of_run(&a, &second).unwrap());
        assert!(!w.db.claim_external_approval(&a, &w.ada, &second).unwrap());
        assert!(!w.db.approval_is_of_run(&a, &RunId::new()).unwrap());
        // Work of the thread is the same conversation. Ordinary work of the same bot is not.
        let task = w.work(Some(&first), "Mine", &w.ada);
        let end = |run: &RunId| {
            let end = crate::RunFinish {
                status: RunStatus::Succeeded,
                exit_code: None,
                error: None,
                result_text: Some("Later".into()),
            };
            w.db.finish_run(run, end).unwrap();
        };
        end(&first);
        // A task a bot makes for itself wakes nobody.
        w.db.request_owner_run(&w.ada, Some(&task)).unwrap();
        let working = w.start(&task);
        assert_eq!(w.usable(&working), Some(a.clone()));
        end(&working);
        let ordinary = w.start(&w.work(None, "Plain", &w.ada));
        assert_eq!(w.usable(&ordinary), None);
        let (c, created) = w.ask(&ordinary, None);
        assert!(created && c != a);
        // A stop ends what was agreed, also for a run that is still going.
        w.db.end_chat_work(one).unwrap();
        w.db.conn()
            .execute(
                "UPDATE approvals SET status = 'approved', used_at = NULL WHERE id = ?1",
                [a.as_str()],
            )
            .unwrap();
        assert_eq!(w.usable(&first), None);
        assert!(!w.db.claim_external_approval(&a, &w.ada, &first).unwrap());
        let again = w.talk(one, "Once more");
        assert_eq!(w.usable(&again), None, "from before the stop");
    }

    #[test]
    fn a_search_reads_whole_messages_and_knows_when_the_chat_moved_on() {
        let w = world();
        let run = w.talk(&w.main, "The zebra is late");
        let chat = w.db.chat_of_run(&run).unwrap().unwrap();
        assert!(chat.own && !chat.thread && chat.current);
        let hits =
            w.db.search_chats(ChatSearch::Within(&w.main), "zebra", None, 5)
                .unwrap();
        let seq = hits[0].seq;
        let words = w.db.chat_words(&w.main, &[seq]).unwrap();
        assert_eq!(words[&seq].text, "The zebra is late");
        assert_eq!(words[&seq].author, Some(Actor::User));
        assert_eq!(
            w.db.chat_entry_time(&w.main, seq).unwrap(),
            Some(hits[0].created_at)
        );
        assert_eq!(w.db.chat_entry_time(&w.main, 99).unwrap(), None);
        w.db.conn()
            .execute("UPDATE bot_chats SET generation = generation + 1", [])
            .unwrap();
        assert!(!w.db.chat_of_run(&run).unwrap().unwrap().current);
    }

    #[test]
    fn what_a_thread_writes_waits_for_the_owner_before_a_tracker_gets_it() {
        let w = world();
        w.db.conn()
            .execute_batch("PRAGMA foreign_keys = OFF; PRAGMA ignore_check_constraints = ON;")
            .unwrap();
        let task = w.work(None, "Plain", &w.ada);
        let link = "link-1";
        w.db.conn()
            .execute(
                "INSERT INTO tracker_task_links
                     (id, integration_id, task_id, external_id, external_key, external_url,
                      external_container_id, external_status, external_updated_at,
                      created_at, updated_at)
                 VALUES (?1, 'i', ?2, 'e', 'E-1', 'https://example.com', 'c', 'Todo', 1, 1, 1)",
                params![link, task.as_str()],
            )
            .unwrap();
        let queued = |run: &RunId| -> bool {
            w.db.conn()
                .execute("DELETE FROM tracker_outbox", [])
                .unwrap();
            w.db.conn()
                .execute(
                    "INSERT INTO tracker_outbox
                         (link_id, actor, from_status, status_version, requires_approval)
                     VALUES (?1, ?2, 'todo', 1, 0)",
                    params![link, Actor::Agent(w.ada.clone()).to_string()],
                )
                .unwrap();
            let mut conn = w.db.conn();
            let tx = conn.transaction().unwrap();
            hold_tracker_edits(&tx, run, &task).unwrap();
            tx.commit().unwrap();
            conn.query_row("SELECT requires_approval FROM tracker_outbox", [], |row| {
                row.get(0)
            })
            .unwrap()
        };
        let main = w.talk(&w.main, "Hello");
        let thread = w.talk(&w.threads[0], "Hello");
        let ordinary = w.start(&task);
        assert!(queued(&thread));
        assert!(!queued(&main) && !queued(&ordinary));
    }
}
