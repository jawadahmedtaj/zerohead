//! Owner choices for one conversation. All writes hold the same lock as admission.
use rusqlite::{OptionalExtension, params};
use zerohead_core::{Actor, AdapterKind, RunId, Task, TaskId, TaskKind, TaskPriority, TaskStatus, enum_str};

use super::{CompanyDb, NewTask, bot_chats::{BotChat, chat_in, talking_agent}, bot_views::{WORDS, WORDS_FROM}, roots::Start, tasks::{get_task, insert_task_bundle}};
use crate::{Result, StoreError, db::get_id};

impl CompanyDb {
    pub fn answer_only(&self, run: &RunId) -> Result<bool> {
        Ok(self.conn().query_row("SELECT answer_only FROM runs WHERE id = ?", [run.as_str()], |r| r.get(0))?)
    }

    pub fn change_chat_options(&self, before: &BotChat, task: &Task, bot_tool: AdapterKind,
        adapter: Option<AdapterKind>, answer_only: bool, clear_model: bool) -> Result<()> {
        self.chat_tx(|tx, now| {
            let id = before.task_id.as_str();
            let current = chat_in(tx, &before.task_id)?;
            talking_agent(tx, &current.agent_id)?;
            if current.adapter_override != before.adapter_override || current.answer_only != before.answer_only
                || super::get_working_agent_in(tx, &current.agent_id)?.adapter != bot_tool
                || get_task(tx, &before.task_id)? != *task {
                return Err(StoreError::Conflict("This chat changed. Choose again.".into()));
            }
            if adapter.is_some_and(super::bot_chats::is_program) {
                return Err(StoreError::Invalid("Choose a connected agent tool.".into()));
            }
            if task.checkout_run_id.is_some() {
                return Err(StoreError::Conflict("Stop the reply before changing these settings.".into()));
            }
            if clear_model {
                tx.execute("UPDATE tasks SET model_override = NULL, effort_override = NULL,
                    model_override_set_by = NULL, updated_at = ?2 WHERE id = ?1", params![id, now])?;
            }
            tx.execute("UPDATE bot_chats SET adapter_override = ?2, answer_only = ?3 WHERE task_id = ?1",
                params![id, adapter.as_ref().map(enum_str), answer_only])?;
            Ok(())
        })
    }

    /// Quoting is an explicit transfer by the owner. Leave the task unassigned.
    pub fn make_chat_task(&self, chat: &TaskId, seq: i64, key: &str) -> Result<(Task,bool)> {
        if key.trim().is_empty() || key.len() > 200 {
            return Err(StoreError::Invalid("Missing request key.".into()));
        }
        self.chat_tx(|tx, now| {
            chat_in(tx, chat)?;
            if let Some((old, id)) = tx.query_row("SELECT seq, task_id FROM chat_tasks WHERE chat_task_id = ? AND key = ?",
                params![chat.as_str(),key], |row| Ok((row.get::<_,i64>(0)?,get_id(row,"task_id")?))).optional()? {
                if old != seq {return Err(StoreError::Conflict("This key was used for a different message.".into()));}
                return Ok((get_task(tx,&id)?,false));
            }
            let text: String = tx.query_row(&format!("SELECT coalesce({WORDS}, '') FROM {WORDS_FROM}
                WHERE e.chat_task_id = ? AND e.seq = ? AND e.kind IN ('owner','reply','message','brought','result','failure')"),
                params![chat.as_str(),seq], |r| r.get(0)).optional()?.filter(|s:&String| !s.trim().is_empty())
                .ok_or_else(|| StoreError::Invalid("Choose a message with text.".into()))?;
            let task = NewTask {
                title: text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(100).collect(),
                description: format!("Quoted from a chat:\n\n> {}", text.replace('\n', "\n> ")),
                kind: TaskKind::Work, status: TaskStatus::Todo, priority: TaskPriority::Medium,
                created_by: Actor::User, assignee_agent_id: None, assignee_team_id: None,
                project_id: None, inherit_default_project: false, parent_task_id: None, blocked_by: vec![],
                workspace_mode: None, model_override: None, effort_override: None, model_override_set_by: None,
                invoked_skill_path: None, invocation: None,
            };
            let id = insert_task_bundle(tx, &task, Start::OwnerTask, now)?;
            tx.execute("INSERT INTO chat_tasks(chat_task_id,key,seq,task_id) VALUES(?,?,?,?)",
                params![chat.as_str(),key,seq,id.as_str()])?;
            Ok((get_task(tx,&id)?,true))
        })
    }
}

pub(super) fn reference(conn:&rusqlite::Connection, id:&TaskId) -> Result<Option<String>> {
    Ok(conn.query_row("SELECT starting_words FROM bot_chats WHERE task_id = ?",[id.as_str()], |r|r.get(0))?)
}
