//! Company cards. The run cap and optional owner question are one write transaction.
use super::{CompanyDb, OwnerFlagOutcome, inbox};
use crate::{
    Result, StoreError,
    db::{get_enum, get_id, get_opt_id},
};
use rusqlite::{Connection, Row, TransactionBehavior, params};
use std::collections::BTreeMap;
use zerohead_core::*;

type Hashes = BTreeMap<String, String>;

pub(super) fn read(row: &Row<'_>) -> rusqlite::Result<UiBlockRecord> {
    Ok(UiBlockRecord {
        id: get_id(row, "id")?,
        company_id: get_id(row, "company_id")?,
        run_id: get_id(row, "run_id")?,
        task_id: get_opt_id(row, "task_id")?,
        comment_id: get_opt_id(row, "comment_id")?,
        assistant_thread_id: get_opt_id(row, "assistant_thread_id")?,
        assistant_message_id: get_opt_id(row, "assistant_message_id")?,
        agent_id: get_id(row, "agent_id")?,
        inbox_item_id: get_opt_id(row, "inbox_item_id")?,
        kind: get_enum(row, "kind")?,
        status: get_enum(row, "status")?,
        payload: crate::ui_blocks::decode(row, "payload_json")?,
        resolution: crate::ui_blocks::resolution(row)?,
        state_hash: row.get("state_hash")?,
        created_at: row.get("created_at")?,
        resolved_at: row.get("resolved_at")?,
    })
}

impl CompanyDb {
    pub fn insert_ui_block(
        &self,
        b: &mut UiBlockRecord,
        hashes: &Hashes,
        wait: bool,
    ) -> Result<Option<OwnerFlagOutcome>> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        super::bot_chats::refuse_ended(&tx, &b.run_id)?;
        let count: i64 = tx.query_row(
            "SELECT count(*) FROM ui_blocks WHERE run_id=?",
            [b.run_id.as_str()],
            |r| r.get(0),
        )?;
        if count >= MAX_UI_BLOCKS as i64 {
            return Err(StoreError::Invalid("At most four cards per run.".into()));
        }
        let flag = if wait {
            let UiBlockPayload::DecisionCard { title, summary, .. } = &b.payload else {
                return Err(StoreError::Invalid("Expected a decision card.".into()));
            };
            let task = b
                .task_id
                .as_ref()
                .ok_or_else(|| StoreError::Invalid("Expected a work task.".into()))?;
            let waiting = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM inbox_items
                 WHERE task_id=? AND source='agent' AND done_at IS NULL
                   AND kind IN ('question','decision','action_needed'))",
                [task.as_str()],
                |row| row.get::<_, bool>(0),
            )?;
            if waiting || super::tasks::get_task(&tx, task)?.status.is_closed() {
                return Err(StoreError::Conflict(
                    "Task closed or already waiting for an answer.".into(),
                ));
            }
            let params = super::AgentNoticeParams {
                agent_id: b.agent_id.clone(),
                task_id: Some(task.clone()),
                run_id: Some(b.run_id.clone()),
                kind: AgentFlagKind::Question,
                wait: true,
                title: title.chars().take(INBOX_TITLE_CHARS).collect(),
                body: summary.clone().unwrap_or_default(),
                options: vec![],
            };
            let (title, body, options) = inbox::validate_agent_notice(&params)?;
            super::get_working_agent_in(&tx, &b.agent_id)?;
            let outcome = inbox::flag_for_owner_in_tx(
                &tx,
                &params,
                &title,
                &body,
                &options,
                "tool.present_ui",
                b.created_at,
            )?;
            b.inbox_item_id = Some(outcome.item.id.clone());
            Some(outcome)
        } else {
            None
        };
        tx.execute(
            "INSERT INTO ui_blocks(
                id, company_id, run_id, task_id, comment_id, assistant_thread_id,
                assistant_message_id, agent_id, inbox_item_id, kind, status, payload_json,
                state_hash, entity_hashes_json, created_at
             ) VALUES(?,?,?,?,?,?,?,?,?,?,'active',?,?,?,?)",
            params![
                b.id.as_str(),
                b.company_id.as_str(),
                b.run_id.as_str(),
                b.task_id.as_ref().map(TaskId::as_str),
                b.comment_id.as_ref().map(CommentId::as_str),
                b.assistant_thread_id.as_ref().map(TaskId::as_str),
                b.assistant_message_id.as_ref().map(CommentId::as_str),
                b.agent_id.as_str(),
                b.inbox_item_id.as_ref().map(InboxItemId::as_str),
                enum_str(&b.kind),
                serde_json::json!(b.payload).to_string(),
                b.state_hash,
                serde_json::json!(hashes).to_string(),
                b.created_at,
            ],
        )?;
        tx.commit()?;
        Ok(flag)
    }

    pub fn list_ui_blocks(&self, p: &UiBlocksListParams) -> Result<Vec<UiBlockRecord>> {
        let conn = self.conn();
        let mut sql = String::from("SELECT * FROM ui_blocks WHERE company_id=?");
        let mut values = vec![p.company_id.to_string()];
        if let Some(id) = &p.task_id {
            sql.push_str(" AND task_id=?");
            values.push(id.to_string());
        }
        if let Some(id) = &p.assistant_thread_id {
            sql.push_str(" AND assistant_thread_id=?");
            values.push(id.to_string());
        }
        if let Some(status) = &p.status {
            sql.push_str(" AND status=?");
            values.push(enum_str(status));
        }
        sql.push_str(" ORDER BY created_at, rowid");
        Ok(conn
            .prepare(&sql)?
            .query_map(rusqlite::params_from_iter(values), read)?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn ui_block(&self, id: &UiBlockId) -> Result<(UiBlockRecord, Hashes)> {
        use rusqlite::OptionalExtension;
        self.conn()
            .query_row("SELECT * FROM ui_blocks WHERE id=?", [id.as_str()], |r| {
                Ok((read(r)?, crate::ui_blocks::decode(r, "entity_hashes_json")?))
            })
            .optional()?
            .ok_or_else(|| StoreError::NotFound("UI block".into()))
    }

    /// Persist the claim before entering independently committing services. Never replay a
    /// partially executed proposal, even after an unexpected process exit.
    pub fn claim_ui_proposal(&self, id: &UiBlockId) -> Result<()> {
        crate::ui_blocks::changed(self.conn().execute(
            "UPDATE ui_blocks SET claimed=1
             WHERE id=? AND kind='action_proposal' AND status='active' AND claimed=0",
            [id.as_str()],
        )?)
    }

    pub fn finish_ui_block(&self, b: &UiBlockRecord) -> Result<()> {
        finish(&self.conn(), b)
    }

    pub fn toggle_ui_check(&self, p: &UiBlocksToggleCheckParams) -> Result<UiBlockRecord> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut b = tx
            .query_row(
                "SELECT * FROM ui_blocks WHERE id=? AND status='active'",
                [p.block_id.as_str()],
                read,
            )
            .map_err(crate::ui_blocks::missing)?;
        let payload_json = crate::ui_blocks::toggle_json(&mut b.payload, p.item_index, p.checked)?;
        tx.execute(
            "UPDATE ui_blocks SET payload_json=? WHERE id=?",
            params![payload_json, b.id.as_str()],
        )?;
        tx.commit()?;
        Ok(b)
    }
}

pub(super) fn finish(conn: &Connection, b: &UiBlockRecord) -> Result<()> {
    let claimed = matches!(b.resolution, Some(UiBlockResolution::Apply { .. }));
    crate::ui_blocks::changed(conn.execute(
        "UPDATE ui_blocks SET status=?, resolution_json=?, resolved_at=?, claimed=0
         WHERE id=? AND status='active' AND claimed=?",
        params![
            enum_str(&b.status),
            serde_json::json!(b.resolution).to_string(),
            b.resolved_at,
            b.id.as_str(),
            claimed
        ],
    )?)
}
