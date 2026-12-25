//! Owner choices for one conversation. All writes hold the same lock as admission.
use rusqlite::{OptionalExtension, params};
use zerohead_core::{
    Actor, AdapterKind, RunId, Task, TaskId, TaskKind, TaskPriority, TaskStatus, enum_str,
};

use super::{
    CompanyDb, NewTask,
    bot_chats::{BotChat, chat_in, talking_agent},
    bot_views::{WORDS, WORDS_FROM},
    roots::Start,
    tasks::{get_task, insert_task_bundle},
};
use crate::{Result, StoreError, db::get_id};

impl CompanyDb {
    pub fn answer_only(&self, run: &RunId) -> Result<bool> {
        Ok(self.conn().query_row(
            "SELECT answer_only FROM runs WHERE id = ?",
            [run.as_str()],
            |r| r.get(0),
        )?)
    }

    pub fn change_chat_options(
        &self,
        before: &BotChat,
        task: &Task,
        bot_tool: AdapterKind,
        adapter: Option<AdapterKind>,
        answer_only: bool,
        (clear_model, clear_effort): (bool, bool),
    ) -> Result<()> {
        self.chat_tx(|tx, now| {
            let id = before.task_id.as_str();
            let current = chat_in(tx, &before.task_id)?;
            talking_agent(tx, &current.agent_id)?;
            if current.adapter_override != before.adapter_override
                || current.answer_only != before.answer_only
                || super::get_working_agent_in(tx, &current.agent_id)?.adapter != bot_tool
                || get_task(tx, &before.task_id)? != *task
            {
                return Err(StoreError::Conflict(
                    "This chat changed. Choose again.".into(),
                ));
            }
            if adapter.is_some_and(super::bot_chats::is_program) {
                return Err(StoreError::Invalid("Choose a connected agent tool.".into()));
            }
            if task.checkout_run_id.is_some() {
                return Err(StoreError::Conflict(
                    "Stop the reply before changing these settings.".into(),
                ));
            }
            if clear_model || clear_effort {
                tx.execute(
                    "UPDATE tasks SET model_override = iif(?3, NULL, model_override),
                         effort_override = iif(?4, NULL, effort_override),
                         model_override_set_by = CASE WHEN NOT ?3 AND model_override IS NOT NULL
                             THEN model_override_set_by END, updated_at = ?2 WHERE id = ?1",
                    params![id, now, clear_model, clear_effort],
                )?;
            }
            tx.execute(
                "UPDATE bot_chats SET adapter_override = ?2, answer_only = ?3 WHERE task_id = ?1",
                params![id, adapter.as_ref().map(enum_str), answer_only],
            )?;
            Ok(())
        })
    }

    /// Quoting is an explicit transfer by the owner. Leave the task unassigned.
    pub fn make_chat_task(&self, chat: &TaskId, seq: i64, key: &str) -> Result<(Task, bool)> {
        if key.trim().is_empty() || key.len() > 200 {
            return Err(StoreError::Invalid("Missing request key.".into()));
        }
        self.chat_tx(|tx, now| {
            chat_in(tx, chat)?;
            let existing = tx
                .query_row(
                    "SELECT seq, task_id FROM chat_tasks WHERE chat_task_id = ? AND key = ?",
                    params![chat.as_str(), key],
                    |row| Ok((row.get::<_, i64>(0)?, get_id(row, "task_id")?)),
                )
                .optional()?;
            if let Some((old, id)) = existing {
                if old != seq {
                    return Err(StoreError::Conflict(
                        "This key was used for a different message.".into(),
                    ));
                }
                return Ok((get_task(tx, &id)?, false));
            }
            let sql = format!(
                "SELECT coalesce({WORDS}, '') FROM {WORDS_FROM}
                WHERE e.chat_task_id = ? AND e.seq = ?
                AND e.kind IN ('owner','reply','message','brought','result','failure')"
            );
            let text = tx
                .query_row(&sql, params![chat.as_str(), seq], |r| r.get::<_, String>(0))
                .optional()?
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| StoreError::Invalid("Choose a message with text.".into()))?;
            let task = NewTask {
                title: text
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
                    .chars()
                    .take(100)
                    .collect(),
                description: format!("Quoted from a chat:\n\n> {}", text.replace('\n', "\n> ")),
                kind: TaskKind::Work,
                status: TaskStatus::Todo,
                priority: TaskPriority::Medium,
                created_by: Actor::User,
                assignee_agent_id: None,
                assignee_team_id: None,
                project_id: None,
                inherit_default_project: false,
                parent_task_id: None,
                blocked_by: vec![],
                workspace_mode: None,
                model_override: None,
                effort_override: None,
                model_override_set_by: None,
                invoked_skill_path: None,
                invocation: None,
            };
            let id = insert_task_bundle(tx, &task, Start::OwnerTask, now)?;
            tx.execute(
                "INSERT INTO chat_tasks(chat_task_id,key,seq,task_id) VALUES(?,?,?,?)",
                params![chat.as_str(), key, seq, id.as_str()],
            )?;
            Ok((get_task(tx, &id)?, true))
        })
    }
}

pub(super) fn reference(conn: &rusqlite::Connection, id: &TaskId) -> Result<Option<String>> {
    Ok(conn.query_row(
        "SELECT starting_words FROM bot_chats WHERE task_id = ?",
        [id.as_str()],
        |r| r.get(0),
    )?)
}

/// Takes the words of a conversation out of what its runs left behind: requests, approvals, errors,
/// feedback and the log. The rows stay for costs and history. Its open requests are over by now.
pub(super) fn forget_words(
    tx: &rusqlite::Transaction<'_>,
    chat: &TaskId,
    title: &str,
) -> Result<()> {
    super::asks::forget_words(tx, chat)?;
    for sql in [
        "UPDATE run_feedback SET note='' WHERE run_id IN (SELECT id FROM runs WHERE task_id=?1)",
        "UPDATE activity SET details='{}' WHERE (entity_type='task' AND entity_id=?1)
          OR (entity_type='run' AND entity_id IN (SELECT id FROM runs WHERE task_id=?1))
          OR (entity_type='approval' AND entity_id IN (SELECT id FROM approvals WHERE task_id=?1
              OR run_id IN (SELECT id FROM runs WHERE task_id=?1)))",
        "UPDATE runs SET result_text=NULL,error=NULL,session_id=NULL,chat_cleared=1 WHERE task_id=?1",
    ] {
        tx.execute(sql, [chat.as_str()])?;
    }
    tx.execute(
        "UPDATE approvals SET title=?2, details='', reason=NULL, external=NULL, hire=NULL,
             delete_agent=NULL, handoff=NULL
         WHERE status!='pending' AND (task_id=?1 OR run_id IN (SELECT id FROM runs WHERE task_id=?1))",
        params![chat.as_str(), title],
    )?;
    Ok(())
}

impl CompanyDb {
    /// End the epoch before cancellation. A late send or a second confirmation
    /// invalidates the snapshot, so new messages are never swept up.
    pub fn stop_for_clear(
        &self,
        id: &TaskId,
        generation: i64,
    ) -> Result<(BotChat, super::EndedWork)> {
        self.chat_tx(|tx, now| {
            if chat_in(tx, id)?.generation != generation {
                return Err(StoreError::Conflict(
                    "This chat changed. Check it again first.".into(),
                ));
            }
            let ended = super::bot_chats::end_epoch_in(
                tx,
                id,
                super::bot_chats::End::Close("The owner cleared this chat."),
                true,
                now,
            )?;
            Ok((chat_in(tx, id)?, ended))
        })
    }

    pub fn clear_messages(
        &self,
        before: &BotChat,
    ) -> Result<(
        Vec<zerohead_core::AttachmentId>,
        Vec<zerohead_core::InboxItem>,
    )> {
        use super::bot_chats::{NewEntry, append_in};
        self.chat_tx(|tx,now| {
            let chat = &before.task_id;
            let current = chat_in(tx,chat)?;
            let id = chat.as_str();
            let active:bool=tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM runs WHERE task_id=? AND status IN ('queued','running'))",
                [id],|row|row.get(0))?;
            if active || current.epoch != before.epoch || current.generation != before.generation
                || current.last_seq != before.last_seq {
                return Err(StoreError::Conflict("This chat changed. Check it again before deleting messages.".into()));
            }
            let ids = tx.prepare("SELECT id FROM attachments WHERE task_id=?")?
                .query_map([id], |row|get_id(row,"id"))?.collect::<rusqlite::Result<Vec<_>>>()?;
            tx.execute("INSERT OR IGNORE INTO chat_file_removals SELECT kind,file_name FROM attachments a
                WHERE task_id=?1 AND file_name IS NOT NULL AND NOT EXISTS(
                    SELECT 1 FROM attachments b WHERE b.task_id<>?1 AND b.file_name=a.file_name)", [id])?;
            tx.execute("INSERT OR IGNORE INTO chat_file_removals SELECT 'log',id FROM runs WHERE task_id=?",[id])?;
            // A waiting start shares its marker with the owner's first message. Leave
            // that message runnable. A finished thread keeps its own context_text.
            let waiting = tx.prepare("SELECT chat_task_id FROM chat_summaries WHERE
                source_chat_id=?1 AND chat_task_id<>?1 AND state='waiting'")?
                .query_map([id], |row|get_id(row,"chat_task_id"))?.collect::<rusqlite::Result<Vec<TaskId>>>()?;
            for thread in waiting {
                super::bot_chats::withdraw_start_summary(tx, &thread)?;
            }
            // Return only closed, redacted items for the live Inbox. A run in the chat can
            // also have reported on a separate task, which owns its own Inbox items.
            let removed = tx.prepare("DELETE FROM inbox_items WHERE task_id=?1 OR
                (task_id IS NULL AND run_id IN (SELECT id FROM runs WHERE task_id=?1)) RETURNING *")?
                .query_map([id], |row| {
                    let mut item = super::inbox::inbox_item_from_row(row)?;
                    item.title = "Cleared chat".into();
                    item.body.clear();
                    item.options.clear();
                    item.read_at = Some(now);
                    item.done_at = Some(now);
                    item.updated_at = now;
                    Ok(item)
                })?.collect::<rusqlite::Result<Vec<_>>>()?;
            for sql in [
                "DELETE FROM attachments WHERE task_id=?1",
                "DELETE FROM bot_chat_entries WHERE chat_task_id=?1",
                "DELETE FROM bot_chat_sends WHERE task_id=?1 AND seq>0",
                // Detach the old references before SQLite can reuse a summary row number.
                "UPDATE bot_chat_entries SET ref_type=NULL,ref_id=NULL WHERE ref_type='summary'
                    AND CAST(ref_id AS INTEGER) IN (SELECT id FROM chat_summaries WHERE source_chat_id=?1)",
                "UPDATE bot_chats SET context_text=NULL WHERE source_chat_id=?1
                    AND (context_source='summary' OR (context_source='none' AND EXISTS (
                        SELECT 1 FROM chat_summaries s WHERE s.source_chat_id=?1 AND s.text=bot_chats.context_text)))
                    AND NOT EXISTS
                    (SELECT 1 FROM bot_chat_entries e WHERE e.chat_task_id=bot_chats.task_id
                     AND e.kind IN ('owner','message','reply'))",
                "UPDATE bot_chats SET source_chat_id=NULL,source_generation=NULL,source_through_seq=NULL,
                    context_source=CASE WHEN context_source='summary' AND context_text IS NULL THEN 'none' ELSE context_source END
                    WHERE source_chat_id=?1",
                "DELETE FROM chat_summaries WHERE chat_task_id=?1 OR source_chat_id=?1",
                "DELETE FROM ui_blocks WHERE coalesce(assistant_thread_id,task_id)=?1 OR run_id IN (SELECT id FROM runs WHERE task_id=?1)",
                "DELETE FROM task_comments WHERE task_id=?1",
                "UPDATE bot_chats SET generation=generation+1, context_text=NULL, context_source='none',
                    source_chat_id=NULL,source_generation=NULL,source_through_seq=NULL,summary=NULL,brief=NULL,
                    starting_words=NULL WHERE task_id=?1",
            ] { tx.execute(sql,[id])?; }
            forget_words(tx, chat, "Cleared chat")?;
            let title=(current.title_source==super::TitleSource::Auto)
                .then_some(if current.is_main {"Chat"} else {"New thread"});
            tx.execute("UPDATE tasks SET description='', invocation_json=NULL,
                title=coalesce(?2,title), origin_chat_generation=?3,updated_at=?4 WHERE id=?1",
                params![id,title,current.generation+1,now])?;
            // Never reuse entry numbers, including after reconnecting an older screen.
            let seq = append_in(tx,chat,&NewEntry::of(zerohead_core::BotEntryKind::Reset),now)?;
            tx.execute("UPDATE bot_chats SET context_from_seq=?2,summary_through_seq=?2,
                delivered_seq=?2,last_read_seq=?2 WHERE task_id=?1",params![id,seq])?;
            super::tasks::insert_activity(tx,&Actor::User,"chat.cleared","task",id,serde_json::json!({}),now)?;
            Ok((ids,removed))
        })
    }

    pub fn pending_chat_files(&self) -> Result<Vec<(String, String)>> {
        let conn = self.conn();
        let mut rows = conn.prepare("SELECT kind,name FROM chat_file_removals")?;
        Ok(rows
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn removed_chat_file(&self, kind: &str, name: &str) -> Result<()> {
        self.conn().execute(
            "DELETE FROM chat_file_removals WHERE kind=? AND name=?",
            [kind, name],
        )?;
        Ok(())
    }
}
