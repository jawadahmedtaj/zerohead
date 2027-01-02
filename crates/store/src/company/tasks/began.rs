//! Where the work began that a task belongs to (`plan/72` §3), read from what was kept anyway.

use rusqlite::{Connection, OptionalExtension};
use zerohead_core::TaskId;
use zerohead_core::rpc::{TaskBegan, TaskBeganKind};

use crate::Result;
use crate::company::CompanyDb;
use crate::db::{get_id, get_opt_id};

/// How much of the owner's message is shown.
const WORDS: usize = 160;

impl CompanyDb {
    /// `None` when it began with a task, or before this was kept.
    pub fn task_began_in(&self, task: &TaskId) -> Result<Option<TaskBegan>> {
        let conn = self.conn();
        let top: TaskId = conn.query_row(
            "WITH RECURSIVE up(id, depth) AS (SELECT ?1, 0 UNION ALL
                 SELECT p.id, u.depth + 1 FROM up u JOIN tasks t ON t.id = u.id
                 JOIN tasks p ON p.id = t.parent_task_id
                 WHERE p.kind NOT IN ('chat', 'personal') AND u.depth < 50)
             SELECT id FROM up ORDER BY depth DESC LIMIT 1",
            [task.as_str()],
            |row| get_id(row, "id"),
        )?;
        if let Some(began) = by_itself(&conn, &top)? {
            return Ok(Some(began));
        }
        in_chat(&conn, &top)
    }
}

/// A routine or a trigger, also for a later step of it.
fn by_itself(conn: &Connection, top: &TaskId) -> Result<Option<TaskBegan>> {
    Ok(conn
        .query_row(
            "WITH o AS (SELECT o.routine_id, o.trigger_id FROM occasions o
                 JOIN occasion_steps s ON s.occasion_id = o.id WHERE s.task_id = ?1)
             SELECT 'routine' AS kind, id, title FROM routines WHERE id = coalesce(
                 (SELECT routine_id FROM tasks WHERE id = ?1), (SELECT routine_id FROM o))
             UNION ALL
             SELECT 'trigger', id, name FROM triggers WHERE id = coalesce(
                 (SELECT trigger_id FROM o), (SELECT trigger_id FROM trigger_events
                     WHERE task_id = ?1 AND outcome = 'created_task' LIMIT 1))
             LIMIT 1",
            [top.as_str()],
            |row| {
                Ok(TaskBegan {
                    kind: if row.get::<_, String>("kind")? == "routine" {
                        TaskBeganKind::Routine
                    } else {
                        TaskBeganKind::Trigger
                    },
                    id: row.get("id")?,
                    title: row.get("title")?,
                    agent_id: None,
                    words: None,
                })
            },
        )
        .optional()?)
}

fn in_chat(conn: &Connection, top: &TaskId) -> Result<Option<TaskBegan>> {
    let began = conn
        .query_row(
            "SELECT c.task_id AS id, c.agent_id, CASE WHEN c.is_main THEN '' ELSE t.title END AS title
             FROM bot_chats c JOIN tasks t ON t.id = c.task_id
             WHERE c.deleted_at IS NULL AND c.task_id = coalesce(
                 (SELECT b.task_id FROM handoffs h JOIN bot_chats b ON b.task_id = h.source_chat_id
                     WHERE h.task_id = ?1 AND h.state != 'replaced'),
                 (SELECT chat_task_id FROM chat_tasks WHERE task_id = ?1 LIMIT 1),
                 (SELECT thread_id FROM task_marks WHERE task_id = ?1),
                 (SELECT coalesce(origin_chat_id, promoted_from_task_id) FROM tasks WHERE id = ?1),
                 (SELECT p.id FROM tasks t JOIN tasks p ON p.id = t.parent_task_id
                     WHERE t.id = ?1 AND p.kind = 'chat'))",
            [top.as_str()],
            |row| {
                Ok(TaskBegan {
                    kind: TaskBeganKind::Chat,
                    id: row.get("id")?,
                    title: row.get("title")?,
                    agent_id: get_opt_id(row, "agent_id")?,
                    words: None,
                })
            },
        )
        .optional()?;
    let Some(mut began) = began else {
        return Ok(None);
    };
    // The message it was made from, or the last one before the reply that handed it on.
    let words: Option<String> = conn
        .query_row(
            "SELECT coalesce(e.text, c.body) FROM bot_chat_entries e
             LEFT JOIN task_comments c ON e.ref_type = 'comment' AND c.id = e.ref_id
             WHERE e.chat_task_id = ?2 AND e.kind = 'owner' AND e.seq = coalesce(
                 (SELECT nullif(seq, 0) FROM chat_tasks WHERE task_id = ?1 AND chat_task_id = ?2),
                 (SELECT max(o.seq) FROM handoffs h JOIN runs r ON r.id = h.asking_run_id
                     JOIN bot_chat_entries o ON o.chat_task_id = ?2 AND o.kind = 'owner'
                         AND o.seq <= r.chat_through_seq
                     WHERE h.task_id = ?1 AND h.state != 'replaced'))",
            [top.as_str(), began.id.as_str()],
            |row| row.get(0),
        )
        .optional()?
        .flatten();
    began.words = words
        .map(|words| words.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|words| !words.is_empty())
        .map(|words| match words.char_indices().nth(WORDS) {
            Some((at, _)) => format!("{}…", words[..at].trim_end()),
            None => words,
        });
    Ok(Some(began))
}
