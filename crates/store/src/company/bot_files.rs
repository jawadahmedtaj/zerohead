//! The approved texts of a bot's `soul.md` and `memory.md`, what zerohead last wrote to the
//! files, and what the owner is asked about them (`plan/51` §6, company migration `0045`).

use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::json;
use zerohead_core::{Actor, Agent, AgentId, BotFileReviewId, RunId, enum_str, now_ms};

use super::tasks::insert_activity;
use super::{CompanyDb, read_agent_with_projects};
use crate::db::{get_enum, get_id, get_opt_id};
use crate::{Result, StoreError};

/// One of the two texts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BotText {
    /// `agents.instructions`.
    Soul,
    Notes,
}

impl BotText {
    pub const ALL: [Self; 2] = [Self::Soul, Self::Notes];

    pub fn path(self) -> &'static str {
        match self {
            Self::Soul => "soul.md",
            Self::Notes => "memory.md",
        }
    }

    fn written(self) -> &'static str {
        match self {
            Self::Soul => "soul_written_hash",
            Self::Notes => "notes_written_hash",
        }
    }

    fn writing(self) -> &'static str {
        match self {
            Self::Soul => "soul_writing_hash",
            Self::Notes => "notes_writing_hash",
        }
    }
}

/// An approved text and what is known of its file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotFileRow {
    pub text: String,
    pub author: Option<Actor>,
    pub updated_at: Option<i64>,
    /// The hash of what zerohead wrote last.
    pub written: Option<String>,
    /// The hash of what zerohead was about to write, until the write is recorded.
    pub writing: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BotReviewSource {
    Outside,
    Bot,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BotReviewState {
    Open,
    Used,
    Restored,
    Ignored,
    /// The question went away: the file was put right, or a newer question replaced it.
    Closed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotFileReview {
    pub id: BotFileReviewId,
    pub agent_id: AgentId,
    pub path: String,
    pub source: BotReviewSource,
    pub observed_hash: Option<String>,
    pub proposal_text: Option<String>,
    pub message: String,
    pub run_id: Option<RunId>,
    pub state: BotReviewState,
    pub created_at: i64,
}

fn review_from_row(row: &Row<'_>) -> rusqlite::Result<BotFileReview> {
    Ok(BotFileReview {
        id: get_id(row, "id")?,
        agent_id: get_id(row, "agent_id")?,
        path: row.get("path")?,
        source: get_enum(row, "source")?,
        observed_hash: row.get("observed_hash")?,
        proposal_text: row.get("proposal_text")?,
        message: row.get("message")?,
        run_id: get_opt_id(row, "run_id")?,
        state: get_enum(row, "state")?,
        created_at: row.get("created_at")?,
    })
}

fn revision(conn: &Connection, agent: &AgentId) -> Result<i64> {
    conn.query_row(
        "SELECT revision FROM bot_files WHERE agent_id = ?1",
        [agent.as_str()],
        |row| row.get(0),
    )
    .optional()?
    .ok_or_else(|| StoreError::NotFound(format!("agent {agent}")))
}

fn expect_revision(conn: &Connection, agent: &AgentId, expected: i64) -> Result<()> {
    if revision(conn, agent)? == expected {
        Ok(())
    } else {
        Err(StoreError::Conflict(
            "This changed in the meantime. Look at it again.".into(),
        ))
    }
}

/// Stores an approved text. The trigger on `agents.instructions` counts a new soul.
fn save_in(
    conn: &Connection,
    agent: &AgentId,
    file: BotText,
    text: &str,
    author: &Actor,
    now: i64,
) -> Result<()> {
    let changed = match file {
        BotText::Soul => conn.execute(
            "UPDATE agents SET instructions = ?2, instructions_author = ?3,
                 instructions_updated_at = ?4, updated_at = ?4
             WHERE id = ?1 AND deleted_at IS NULL",
            params![agent.as_str(), text, author.to_string(), now],
        )?,
        BotText::Notes => conn.execute(
            "UPDATE bot_files SET approved_notes = ?2, notes_author = ?3, notes_updated_at = ?4,
                 revision = revision + 1
             WHERE agent_id = ?1",
            params![agent.as_str(), text, author.to_string(), now],
        )?,
    };
    if changed == 0 {
        return Err(StoreError::NotFound(format!("agent {agent}")));
    }
    Ok(())
}

fn close_in(
    conn: &Connection,
    agent: &AgentId,
    file: BotText,
    source: BotReviewSource,
    now: i64,
) -> Result<bool> {
    Ok(conn.execute(
        "UPDATE bot_file_reviews SET state = 'closed', updated_at = ?4
         WHERE agent_id = ?1 AND path = ?2 AND source = ?3 AND state = 'open'",
        params![agent.as_str(), file.path(), enum_str(&source), now],
    )? > 0)
}

impl CompanyDb {
    /// The approved text of one file and what is known of the file on the computer.
    pub fn bot_file(&self, agent: &AgentId, file: BotText) -> Result<BotFileRow> {
        let sql = match file {
            BotText::Soul => {
                "SELECT a.instructions AS text, a.instructions_author AS author,
                        a.instructions_updated_at AS updated_at,
                        b.soul_written_hash AS written, b.soul_writing_hash AS writing
                 FROM bot_files b JOIN agents a ON a.id = b.agent_id WHERE b.agent_id = ?1"
            }
            BotText::Notes => {
                "SELECT approved_notes AS text, notes_author AS author,
                        notes_updated_at AS updated_at,
                        notes_written_hash AS written, notes_writing_hash AS writing
                 FROM bot_files WHERE agent_id = ?1"
            }
        };
        self.conn()
            .query_row(sql, [agent.as_str()], |row| {
                Ok(BotFileRow {
                    text: row.get("text")?,
                    author: row
                        .get::<_, Option<String>>("author")?
                        .and_then(|author| author.parse().ok()),
                    updated_at: row.get("updated_at")?,
                    written: row.get("written")?,
                    writing: row.get("writing")?,
                })
            })
            .optional()?
            .ok_or_else(|| StoreError::NotFound(format!("agent {agent}")))
    }

    /// The approved text of `memory.md`, for the bot's prompt.
    pub fn bot_notes(&self, agent: &AgentId) -> Result<String> {
        Ok(self.bot_file(agent, BotText::Notes)?.text)
    }

    /// The revision of the approved texts, and whether the owner lets the bot read company
    /// memory while it works on its own.
    pub fn bot_file_access(&self, agent: &AgentId) -> Result<(i64, bool)> {
        self.conn()
            .query_row(
                "SELECT revision, company_read FROM bot_files WHERE agent_id = ?1",
                [agent.as_str()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?
            .ok_or_else(|| StoreError::NotFound(format!("agent {agent}")))
    }

    pub fn set_bot_company_read(&self, agent: &AgentId, allow: bool, expected: i64) -> Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        expect_revision(&tx, agent, expected)?;
        let changed = tx.execute(
            "UPDATE bot_files SET company_read = ?2, revision = revision + 1
             WHERE agent_id = ?1 AND company_read <> ?2",
            params![agent.as_str(), allow],
        )?;
        if changed > 0 {
            insert_activity(
                &tx,
                &Actor::User,
                "bot_file.access_changed",
                "agent",
                agent.as_str(),
                json!({"company_read": allow}),
                now_ms(),
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Remembers what is about to be written to the file. What was being written before is
    /// forgotten, so a caller that finds it in the file records it first
    /// ([`CompanyDb::bot_file_written`]).
    pub fn bot_file_writing(&self, agent: &AgentId, file: BotText, hash: &str) -> Result<()> {
        self.conn().execute(
            &format!(
                "UPDATE bot_files SET {} = ?2 WHERE agent_id = ?1",
                file.writing()
            ),
            params![agent.as_str(), hash],
        )?;
        Ok(())
    }

    /// Records that the file holds what zerohead wrote.
    pub fn bot_file_written(&self, agent: &AgentId, file: BotText, hash: &str) -> Result<()> {
        self.conn().execute(
            &format!(
                "UPDATE bot_files SET {} = ?2, {} = NULL WHERE agent_id = ?1",
                file.written(),
                file.writing()
            ),
            params![agent.as_str(), hash],
        )?;
        Ok(())
    }

    /// Saves an approved text, before anything is written to the file. Returns the agent, whose
    /// instructions are the soul.
    pub fn save_bot_text(
        &self,
        agent: &AgentId,
        file: BotText,
        text: &str,
        author: &Actor,
    ) -> Result<Agent> {
        let now = now_ms();
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        save_in(&tx, agent, file, text, author, now)?;
        insert_activity(
            &tx,
            author,
            "bot_file.saved",
            "agent",
            agent.as_str(),
            json!({"path": file.path()}),
            now,
        )?;
        let saved = read_agent_with_projects(&tx, agent)?
            .ok_or_else(|| StoreError::NotFound(format!("agent {agent}")))?;
        tx.commit()?;
        Ok(saved)
    }

    /// The open questions about an agent's files.
    pub fn bot_file_reviews(&self, agent: &AgentId) -> Result<Vec<BotFileReview>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT * FROM bot_file_reviews WHERE agent_id = ?1 AND state = 'open'
             ORDER BY created_at, id",
        )?;
        let rows = stmt.query_map([agent.as_str()], review_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Asks the owner about a file changed outside zerohead. The same state is asked about once;
    /// another state replaces the question. Returns whether the question is new.
    pub fn ask_about_bot_file(
        &self,
        agent: &AgentId,
        file: BotText,
        observed: Option<&str>,
    ) -> Result<bool> {
        let now = now_ms();
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let same: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM bot_file_reviews WHERE agent_id = ?1 AND path = ?2
                 AND source = 'outside' AND state = 'open' AND observed_hash IS ?3)",
            params![agent.as_str(), file.path(), observed],
            |row| row.get(0),
        )?;
        if same {
            return Ok(false);
        }
        close_in(&tx, agent, file, BotReviewSource::Outside, now)?;
        tx.execute(
            "INSERT INTO bot_file_reviews
                 (id, agent_id, path, source, base_revision, observed_hash, created_at, updated_at)
             VALUES (?1, ?2, ?3, 'outside', ?4, ?5, ?6, ?6)",
            params![
                BotFileReviewId::new().as_str(),
                agent.as_str(),
                file.path(),
                revision(&tx, agent)?,
                observed,
                now
            ],
        )?;
        tx.commit()?;
        Ok(true)
    }

    /// Closes the question about the file on the computer, when it was put right by itself.
    pub fn close_bot_file_question(&self, agent: &AgentId, file: BotText) -> Result<bool> {
        close_in(
            &self.conn(),
            agent,
            file,
            BotReviewSource::Outside,
            now_ms(),
        )
    }

    /// Keeps a change a bot suggests until the owner decides. A newer one replaces it.
    pub fn propose_bot_text(
        &self,
        agent: &AgentId,
        run: Option<&RunId>,
        file: BotText,
        text: &str,
        message: &str,
    ) -> Result<BotFileReviewId> {
        let now = now_ms();
        let id = BotFileReviewId::new();
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        close_in(&tx, agent, file, BotReviewSource::Bot, now)?;
        tx.execute(
            "INSERT INTO bot_file_reviews (id, agent_id, path, source, base_revision,
                 proposal_text, message, run_id, created_at, updated_at)
             VALUES (?1, ?2, ?3, 'bot', ?4, ?5, ?6, ?7, ?8, ?8)",
            params![
                id.as_str(),
                agent.as_str(),
                file.path(),
                revision(&tx, agent)?,
                text,
                message,
                run.map(RunId::as_str),
                now
            ],
        )?;
        insert_activity(
            &tx,
            &Actor::Agent(agent.clone()),
            "bot_file.proposed",
            "agent",
            agent.as_str(),
            json!({"path": file.path()}),
            now,
        )?;
        tx.commit()?;
        Ok(id)
    }

    /// Closes an open question with the owner's decision. `text` is the text it approves, saved in
    /// the same transaction. `observed` is the file that text was read from: it counts as being
    /// written, so the next comparison finishes it, and what was written before is forgotten.
    ///
    /// Nothing changes unless the question is still open and `expected` is still the revision.
    #[allow(clippy::too_many_arguments)]
    pub fn resolve_bot_file(
        &self,
        agent: &AgentId,
        file: BotText,
        review: &BotFileReviewId,
        expected: i64,
        state: BotReviewState,
        text: Option<&str>,
        observed: Option<Option<&str>>,
    ) -> Result<Agent> {
        let now = now_ms();
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        expect_revision(&tx, agent, expected)?;
        let closed = tx.execute(
            "UPDATE bot_file_reviews SET state = ?4, updated_at = ?5
             WHERE id = ?1 AND agent_id = ?2 AND path = ?3 AND state = 'open'",
            params![
                review.as_str(),
                agent.as_str(),
                file.path(),
                enum_str(&state),
                now
            ],
        )?;
        if closed == 0 {
            return Err(StoreError::Conflict(
                "This was already decided. Look at it again.".into(),
            ));
        }
        if let Some(text) = text {
            save_in(&tx, agent, file, text, &Actor::User, now)?;
        }
        if let Some(observed) = observed {
            tx.execute(
                &format!(
                    "UPDATE bot_files SET {} = NULL, {} = ?2 WHERE agent_id = ?1",
                    file.written(),
                    file.writing()
                ),
                params![agent.as_str(), observed],
            )?;
        }
        insert_activity(
            &tx,
            &Actor::User,
            "bot_file.decided",
            "agent",
            agent.as_str(),
            json!({"path": file.path(), "decision": enum_str(&state)}),
            now,
        )?;
        let saved = read_agent_with_projects(&tx, agent)?
            .ok_or_else(|| StoreError::NotFound(format!("agent {agent}")))?;
        tx.commit()?;
        Ok(saved)
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{company_db, new_agent};
    use super::*;

    #[test]
    fn every_way_the_instructions_change_counts_a_revision() {
        let (_dir, db) = company_db();
        let mut ada = db.create_agent(new_agent("Ada", None)).unwrap();
        assert_eq!(db.bot_file_access(&ada.id).unwrap(), (0, false));
        ada.instructions = "Be brief.".into();
        let ada = db.save_agent(&ada).unwrap();
        assert_eq!(db.bot_file_access(&ada.id).unwrap().0, 1);
        // The same text again, or another field, is no change of the soul.
        let ada = db.save_agent(&ada).unwrap();
        assert_eq!(db.bot_file_access(&ada.id).unwrap().0, 1);
        db.save_bot_text(&ada.id, BotText::Notes, "Likes tea.", &Actor::User)
            .unwrap();
        db.save_bot_text(&ada.id, BotText::Soul, "Be kind.", &Actor::User)
            .unwrap();
        assert_eq!(db.bot_file_access(&ada.id).unwrap().0, 3);
        assert_eq!(db.get_agent(&ada.id).unwrap().instructions, "Be kind.");
        assert_eq!(db.bot_notes(&ada.id).unwrap(), "Likes tea.");
    }

    #[test]
    fn a_question_is_asked_once_and_a_decision_needs_the_revision_it_was_made_on() {
        let (_dir, db) = company_db();
        let ada = db.create_agent(new_agent("Ada", None)).unwrap().id;
        assert!(
            db.ask_about_bot_file(&ada, BotText::Soul, Some("a"))
                .unwrap()
        );
        assert!(
            !db.ask_about_bot_file(&ada, BotText::Soul, Some("a"))
                .unwrap()
        );
        assert!(
            db.ask_about_bot_file(&ada, BotText::Soul, Some("b"))
                .unwrap()
        );
        let open = db.bot_file_reviews(&ada).unwrap();
        assert_eq!(open.len(), 1);
        assert_eq!(open[0].observed_hash.as_deref(), Some("b"));
        let resolve = |revision, state, text| {
            db.resolve_bot_file(
                &ada,
                BotText::Soul,
                &open[0].id,
                revision,
                state,
                text,
                None,
            )
        };
        assert!(resolve(7, BotReviewState::Used, Some("new")).is_err());
        assert_eq!(db.get_agent(&ada).unwrap().instructions, "");
        resolve(0, BotReviewState::Used, Some("new")).unwrap();
        assert_eq!(db.get_agent(&ada).unwrap().instructions, "new");
        assert!(resolve(1, BotReviewState::Restored, None).is_err());
        // The same outside text can be asked about again later.
        assert!(
            db.ask_about_bot_file(&ada, BotText::Soul, Some("b"))
                .unwrap()
        );
    }
}
