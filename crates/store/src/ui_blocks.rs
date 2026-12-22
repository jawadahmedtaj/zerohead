//! Standalone cards and shared SQLite codecs.
use crate::{
    Result, Store, StoreError,
    db::{bad_value, get_enum, get_id},
};
use rusqlite::{Connection, Row, params};
use zerohead_core::*;

pub(crate) fn decode<T: serde::de::DeserializeOwned>(
    r: &Row<'_>,
    key: &str,
) -> rusqlite::Result<T> {
    let raw: String = r.get(key)?;
    serde_json::from_str(&raw).map_err(|_| bad_value(key, "invalid card data"))
}

pub(crate) fn resolution(r: &Row<'_>) -> rusqlite::Result<Option<UiBlockResolution>> {
    if r.get_ref("resolution_json")? == rusqlite::types::ValueRef::Null {
        Ok(None)
    } else {
        decode(r, "resolution_json")
    }
}

pub(crate) fn missing(e: rusqlite::Error) -> StoreError {
    match e {
        rusqlite::Error::QueryReturnedNoRows => StoreError::NotFound("Active UI block".into()),
        other => other.into(),
    }
}

pub(crate) fn changed(n: usize) -> Result<()> {
    if n == 1 {
        Ok(())
    } else {
        Err(StoreError::Conflict(
            "Card already handled or in progress.".into(),
        ))
    }
}

pub(crate) fn toggle_json(payload: &mut UiBlockPayload, i: u32, value: bool) -> Result<String> {
    if let UiBlockPayload::ChecklistCard {
        interactive: true,
        items,
        ..
    } = payload
        && let Some(item) = items.get_mut(i as usize)
    {
        item.checked = value;
        // Changing true to false grows the JSON by one byte.
        let json = serde_json::json!(payload).to_string();
        if json.len() > UI_BLOCK_BYTES {
            return Err(StoreError::Invalid("Card exceeds 32 KiB.".into()));
        }
        Ok(json)
    } else {
        Err(StoreError::Invalid(
            "Expected an interactive checklist item.".into(),
        ))
    }
}

pub(crate) fn insert_cards(
    conn: &Connection,
    chat: &StandaloneChatId,
    turn: &StandaloneChatMessageId,
    blocks: &[StandaloneChatUiBlockRecord],
) -> Result<()> {
    if blocks.len() > MAX_UI_BLOCKS {
        return Err(StoreError::Invalid("At most four cards per turn.".into()));
    }
    for b in blocks {
        conn.execute(
            "INSERT INTO standalone_chat_ui_blocks(
                id, chat_id, turn_id, kind, status, payload_json, created_at
             ) VALUES(?,?,?,?,'active',?,?)",
            params![
                b.id.as_str(),
                chat.as_str(),
                turn.as_str(),
                enum_str(&b.payload.kind()),
                serde_json::json!(b.payload).to_string(),
                b.created_at,
            ],
        )?;
    }
    Ok(())
}

fn read(r: &Row<'_>) -> rusqlite::Result<StandaloneChatUiBlockRecord> {
    Ok(StandaloneChatUiBlockRecord {
        id: get_id(r, "id")?,
        chat_id: get_id(r, "chat_id")?,
        turn_id: get_id(r, "turn_id")?,
        kind: get_enum(r, "kind")?,
        status: get_enum(r, "status")?,
        payload: decode(r, "payload_json")?,
        resolution: resolution(r)?,
        created_at: r.get("created_at")?,
        resolved_at: r.get("resolved_at")?,
    })
}

pub(crate) fn finish(
    conn: &Connection,
    chat: &StandaloneChatId,
    b: &StandaloneChatUiBlockRecord,
) -> Result<()> {
    changed(conn.execute(
        "UPDATE standalone_chat_ui_blocks SET status=?, resolution_json=?, resolved_at=?
         WHERE chat_id=? AND id=? AND status='active'",
        params![
            enum_str(&b.status),
            serde_json::json!(b.resolution).to_string(),
            b.resolved_at,
            chat.as_str(),
            b.id.as_str()
        ],
    )?)
}

impl Store {
    pub fn standalone_ui_blocks(
        &self,
        chat: &StandaloneChatId,
    ) -> Result<Vec<StandaloneChatUiBlockRecord>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT * FROM standalone_chat_ui_blocks WHERE chat_id=? ORDER BY created_at,rowid",
        )?;
        Ok(stmt
            .query_map([chat.as_str()], read)?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn standalone_ui_block(
        &self,
        chat: &StandaloneChatId,
        id: &UiBlockId,
    ) -> Result<StandaloneChatUiBlockRecord> {
        self.conn()
            .query_row(
                "SELECT * FROM standalone_chat_ui_blocks WHERE chat_id=? AND id=?",
                params![chat.as_str(), id.as_str()],
                read,
            )
            .map_err(missing)
    }

    pub fn dismiss_standalone_ui_block(&self, b: &StandaloneChatUiBlockRecord) -> Result<()> {
        self.writable()?;
        finish(&self.conn(), &b.chat_id, b)
    }

    pub fn toggle_standalone_check(
        &self,
        chat: &StandaloneChatId,
        id: &UiBlockId,
        index: u32,
        checked: bool,
    ) -> Result<StandaloneChatUiBlockRecord> {
        self.writable()?;
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let mut b = tx
            .query_row(
                "SELECT * FROM standalone_chat_ui_blocks
             WHERE chat_id=? AND id=? AND status='active'",
                params![chat.as_str(), id.as_str()],
                read,
            )
            .map_err(missing)?;
        let payload_json = toggle_json(&mut b.payload, index, checked)?;
        tx.execute(
            "UPDATE standalone_chat_ui_blocks SET payload_json=? WHERE id=?",
            params![payload_json, id.as_str()],
        )?;
        tx.commit()?;
        Ok(b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{company, db, instance};

    #[test]
    fn migration_0039_upgrades_company_and_restart_expires_only_claimed_proposals() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("company.sqlite");
        drop(db::open(&path, &company::MIGRATIONS[..38]).unwrap());
        let db = company::CompanyDb::open(dir.path()).unwrap();
        let mut card = UiBlockRecord {
            id: UiBlockId::new(),
            company_id: CompanyId::new(),
            run_id: RunId::new(),
            agent_id: AgentId::new(),
            task_id: Some(TaskId::new()),
            comment_id: None,
            assistant_thread_id: None,
            assistant_message_id: None,
            inbox_item_id: None,
            state_hash: Some("hash".to_owned()),
            kind: UiBlockKind::ActionProposal,
            status: UiBlockStatus::Active,
            created_at: now_ms(),
            resolved_at: None,
            resolution: None,
            payload: UiBlockPayload::ActionProposal {
                title: "Create".into(),
                rationale: None,
                operations: vec![ProposedAction::CreateTeam {
                    name: "Review".into(),
                    parent_team_id: None,
                    manager_agent_id: None,
                }],
                impact_notes: vec![],
            },
        };
        db.insert_ui_block(&mut card, &Default::default(), false)
            .unwrap();
        let claimed = card.id.clone();
        db.claim_ui_proposal(&claimed).unwrap();
        card.id = UiBlockId::new();
        db.insert_ui_block(&mut card, &Default::default(), false)
            .unwrap();
        drop(db);
        let db = company::CompanyDb::open(dir.path()).unwrap();
        db.fail_orphaned_runs().unwrap();
        assert_eq!(
            db.ui_block(&claimed).unwrap().0.status,
            UiBlockStatus::Expired
        );
        assert!(db.claim_ui_proposal(&claimed).is_err());
        assert_eq!(db.ui_block(&card.id).unwrap().0, card);
    }

    #[test]
    fn migration_0025_upgrades_existing_chats_and_cascades() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("instance.sqlite");
        let conn = db::open(&path, &instance::MIGRATIONS[..24]).unwrap();
        conn.execute(
            "INSERT INTO standalone_chats(id,title,adapter,created_at,updated_at,last_message_at)
                     VALUES('c','Existing','claude_code',0,0,0)",
            [],
        )
        .unwrap();
        drop(conn);
        let conn = db::open(&path, instance::MIGRATIONS).unwrap();
        let insert = "INSERT INTO standalone_chat_ui_blocks(
                         id,chat_id,turn_id,kind,status,payload_json,created_at
                      ) VALUES('b','c','t',?,'active','{}',1)";
        for forbidden in ["action_proposal", "entity_snapshot"] {
            assert!(conn.execute(insert, [forbidden]).is_err());
        }
        conn.execute(insert, ["decision_card"]).unwrap();
        conn.execute("DELETE FROM standalone_chats WHERE id='c'", [])
            .unwrap();
        assert_eq!(
            conn.query_row("SELECT count(*) FROM standalone_chat_ui_blocks", [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap(),
            0
        );
    }
}
