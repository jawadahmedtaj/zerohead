//! The approved texts of a bot's `soul.md` and `memory.md`, what zerohead last wrote to the
//! files, and what the owner is asked about them (`plan/51` §6, company migration `0045`).

use rusqlite::{Connection, OptionalExtension, Row, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::json;
use zerohead_core::{
    Actor, Agent, AgentId, BotFileReviewId, INBOX_BODY_CHARS, INBOX_TITLE_CHARS, InboxItem,
    InboxItemKind, RunId, enum_str, now_ms,
};

use super::inbox::{
    SystemInboxDraft, bot_file_cause_key, clip_chars, close_by_cause, upsert_system_item,
};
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

/// Why a file on the computer differs from the approved text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BotFileProblem {
    Changed,
    Deleted,
    Unusable,
}

/// What asking or closing a question about a bot's file changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotFileQuestionChange {
    /// Whether the open review in `bot_file_reviews` changed.
    pub changed: bool,
    /// The Inbox item created, updated or closed in the same transaction, if any.
    pub inbox_item: Option<InboxItem>,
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

fn agent_name_in(conn: &Connection, agent: &AgentId) -> Result<String> {
    conn.query_row(
        "SELECT name FROM agents WHERE id = ?1",
        [agent.as_str()],
        |row| row.get(0),
    )
    .optional()?
    .ok_or_else(|| StoreError::NotFound(format!("agent {agent}")))
}

fn has_open_review(
    conn: &Connection,
    agent: &AgentId,
    file: BotText,
    source: BotReviewSource,
) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM bot_file_reviews
             WHERE agent_id = ?1 AND path = ?2 AND source = ?3 AND state = 'open')",
        params![agent.as_str(), file.path(), enum_str(&source)],
        |row| row.get(0),
    )?)
}

fn open_outside_observed_hash(
    conn: &Connection,
    agent: &AgentId,
    file: BotText,
) -> Result<Option<Option<String>>> {
    Ok(conn
        .query_row(
            "SELECT observed_hash FROM bot_file_reviews
             WHERE agent_id = ?1 AND path = ?2 AND source = 'outside' AND state = 'open'
             LIMIT 1",
            params![agent.as_str(), file.path()],
            |row| row.get(0),
        )
        .optional()?)
}

/// Plain-English Inbox words for an outside file conflict. Never contains words from the file.
fn outside_inbox_words(name: &str, file: BotText, problem: BotFileProblem) -> (String, String) {
    let what = match file {
        BotText::Soul => "instructions",
        BotText::Notes => "notes",
    };
    let title = match problem {
        BotFileProblem::Changed => format!("{name}'s {what} were changed outside zerohead"),
        BotFileProblem::Deleted => format!("{name}'s {what} were deleted outside zerohead"),
        BotFileProblem::Unusable => format!("{name}'s {what} file cannot be read"),
    };
    let body = format!("{name} keeps using the text saved in zerohead until you decide.");
    (title, body)
}

/// Plain-English Inbox words for a bot's suggested file change. Never contains words from the file.
fn proposal_inbox_words(name: &str, file: BotText) -> (String, String) {
    let what = match file {
        BotText::Soul => "instructions",
        BotText::Notes => "notes",
    };
    (
        format!("{name} suggested a change to its {what}"),
        "Nothing changes until you say so.".to_owned(),
    )
}

fn open_inbox_words(tx: &Transaction<'_>, cause_key: &str) -> Result<Option<(String, String)>> {
    Ok(tx
        .query_row(
            "SELECT title, body FROM inbox_items WHERE cause_key = ?1 AND done_at IS NULL",
            [cause_key],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?)
}

fn upsert_bot_file_inbox(
    tx: &Transaction<'_>,
    agent: &AgentId,
    file: BotText,
    title: String,
    body: String,
    force_refresh: bool,
    now: i64,
) -> Result<Option<InboxItem>> {
    let cause_key = bot_file_cause_key(agent, file.path());
    let clipped_title = clip_chars(title.trim(), INBOX_TITLE_CHARS);
    let clipped_body = clip_chars(body.trim(), INBOX_BODY_CHARS);
    if !force_refresh
        && let Some((existing_title, existing_body)) = open_inbox_words(tx, &cause_key)?
        && existing_title == clipped_title
        && existing_body == clipped_body
    {
        return Ok(None);
    }
    let item = upsert_system_item(
        tx,
        SystemInboxDraft {
            cause_key,
            kind: InboxItemKind::BotFile,
            title,
            body,
            agent_id: Some(agent.clone()),
            task_id: None,
            run_id: None,
            routine_id: None,
            approval_id: None,
            connector_id: None,
        },
        now,
    )?;
    Ok(Some(item))
}

/// Closes every open bot-file review and Inbox item for `agent` when it is archived or deleted.
pub(super) fn close_agent_bot_file_questions(
    tx: &Transaction<'_>,
    agent: &AgentId,
    now: i64,
) -> Result<Vec<InboxItem>> {
    tx.execute(
        "UPDATE bot_file_reviews SET state = 'closed', updated_at = ?2
         WHERE agent_id = ?1 AND state = 'open'",
        params![agent.as_str(), now],
    )?;
    let mut closed = Vec::new();
    for file in BotText::ALL {
        let cause_key = bot_file_cause_key(agent, file.path());
        if let Some(item) = close_by_cause(tx, &cause_key, now)? {
            closed.push(item);
        }
    }
    Ok(closed)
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

    /// Asks the owner about a file changed outside zerohead, keeping the bot-file Inbox item in
    /// step inside the same transaction. The same state is asked about once; another state
    /// replaces the question. Questions that were already open before Inbox items existed get
    /// their item on this comparison.
    pub fn ask_about_bot_file(
        &self,
        agent: &AgentId,
        file: BotText,
        observed: Option<&str>,
        problem: BotFileProblem,
    ) -> Result<BotFileQuestionChange> {
        let now = now_ms();
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let same: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM bot_file_reviews WHERE agent_id = ?1 AND path = ?2
                 AND source = 'outside' AND state = 'open' AND observed_hash IS ?3)",
            params![agent.as_str(), file.path(), observed],
            |row| row.get(0),
        )?;
        if !same {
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
        }
        let name = agent_name_in(&tx, agent)?;
        let (title, body) = outside_inbox_words(&name, file, problem);
        let inbox_item = upsert_bot_file_inbox(&tx, agent, file, title, body, !same, now)?;
        tx.commit()?;
        Ok(BotFileQuestionChange {
            changed: !same,
            inbox_item,
        })
    }

    /// Closes the question about the file on the computer, when it was put right by itself, and
    /// closes or updates the file's Inbox item in the same transaction.
    pub fn close_bot_file_question(
        &self,
        agent: &AgentId,
        file: BotText,
    ) -> Result<BotFileQuestionChange> {
        let now = now_ms();
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let changed = close_in(&tx, agent, file, BotReviewSource::Outside, now)?;
        let inbox_item = if has_open_review(&tx, agent, file, BotReviewSource::Bot)? {
            let name = agent_name_in(&tx, agent)?;
            let (title, body) = proposal_inbox_words(&name, file);
            upsert_bot_file_inbox(&tx, agent, file, title, body, false, now)?
        } else {
            let cause_key = bot_file_cause_key(agent, file.path());
            close_by_cause(&tx, &cause_key, now)?
        };
        tx.commit()?;
        Ok(BotFileQuestionChange {
            changed,
            inbox_item,
        })
    }

    /// Keeps a change a bot suggests until the owner decides, keeping the file's Inbox item in
    /// step inside the same transaction. A newer one replaces it.
    pub fn propose_bot_text(
        &self,
        agent: &AgentId,
        run: Option<&RunId>,
        file: BotText,
        text: &str,
        message: &str,
    ) -> Result<(BotFileReviewId, Option<InboxItem>)> {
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
        let cause_key = bot_file_cause_key(agent, file.path());
        let keep_outside = has_open_review(&tx, agent, file, BotReviewSource::Outside)?
            && open_inbox_words(&tx, &cause_key)?.is_some();
        let inbox_item = if keep_outside {
            None
        } else {
            let name = agent_name_in(&tx, agent)?;
            let (title, body) = proposal_inbox_words(&name, file);
            upsert_bot_file_inbox(&tx, agent, file, title, body, true, now)?
        };
        tx.commit()?;
        Ok((id, inbox_item))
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
    ) -> Result<(Agent, Option<InboxItem>)> {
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
        let cause_key = bot_file_cause_key(agent, file.path());
        let inbox_item = if let Some(outside_obs) = open_outside_observed_hash(&tx, agent, file)? {
            if open_inbox_words(&tx, &cause_key)?.is_some() {
                None
            } else {
                let name = agent_name_in(&tx, agent)?;
                let problem = if outside_obs.is_some() {
                    BotFileProblem::Changed
                } else {
                    BotFileProblem::Deleted
                };
                let (title, body) = outside_inbox_words(&name, file, problem);
                upsert_bot_file_inbox(&tx, agent, file, title, body, false, now)?
            }
        } else if has_open_review(&tx, agent, file, BotReviewSource::Bot)? {
            let name = agent_name_in(&tx, agent)?;
            let (title, body) = proposal_inbox_words(&name, file);
            upsert_bot_file_inbox(&tx, agent, file, title, body, false, now)?
        } else {
            close_by_cause(&tx, &cause_key, now)?
        };
        let saved = read_agent_with_projects(&tx, agent)?
            .ok_or_else(|| StoreError::NotFound(format!("agent {agent}")))?;
        tx.commit()?;
        Ok((saved, inbox_item))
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
            db.ask_about_bot_file(&ada, BotText::Soul, Some("a"), BotFileProblem::Changed)
                .unwrap()
                .changed
        );
        assert!(
            !db.ask_about_bot_file(&ada, BotText::Soul, Some("a"), BotFileProblem::Changed)
                .unwrap()
                .changed
        );
        assert!(
            db.ask_about_bot_file(&ada, BotText::Soul, Some("b"), BotFileProblem::Changed)
                .unwrap()
                .changed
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
            db.ask_about_bot_file(&ada, BotText::Soul, Some("b"), BotFileProblem::Changed)
                .unwrap()
                .changed
        );
    }

    #[test]
    fn bot_file_questions_keep_inbox_items_in_step_and_close_with_the_agent() {
        let (_dir, db) = company_db();
        let ada = db.create_agent(new_agent("Ada", None)).unwrap().id;

        // Opening an outside question creates one `bot_file` Inbox item under Needs you.
        let asked = db
            .ask_about_bot_file(&ada, BotText::Soul, Some("h1"), BotFileProblem::Changed)
            .unwrap();
        assert!(asked.changed);
        let item = asked.inbox_item.expect("inbox item created");
        assert_eq!(item.kind, InboxItemKind::BotFile);
        assert!(item.kind.needs_answer());
        assert_eq!(item.agent_id.as_ref(), Some(&ada));
        assert_eq!(item.bot_file_path.as_deref(), Some("soul.md"));
        assert_eq!(
            item.title,
            "Ada's instructions were changed outside zerohead"
        );
        assert_eq!(
            item.body,
            "Ada keeps using the text saved in zerohead until you decide."
        );
        assert!(item.task_id.is_none());
        assert!(item.run_id.is_none());
        assert!(item.done_at.is_none());

        // Asking again about the same state is a no-op.
        let repeat = db
            .ask_about_bot_file(&ada, BotText::Soul, Some("h1"), BotFileProblem::Changed)
            .unwrap();
        assert!(!repeat.changed);
        assert!(repeat.inbox_item.is_none());

        // Marking read or mark_all_read leaves the item open under Needs you, and inbox.answer refuses it.
        let (marked, _) = db.mark_all_inbox_read(now_ms()).unwrap();
        assert_eq!(marked, 1);
        let list = db.list_inbox_items(false, now_ms()).unwrap();
        assert_eq!(list.needs_count, 1);
        assert_eq!(list.unread_count, 0);
        assert!(list.items[0].done_at.is_none());
        assert!(matches!(
            db.answer_inbox_item(&item.id, None, Some("ok"), now_ms()),
            Err(StoreError::Invalid(_))
        ));

        // A second file gets its own deduped item.
        let notes_asked = db
            .ask_about_bot_file(&ada, BotText::Notes, None, BotFileProblem::Deleted)
            .unwrap();
        let notes_item = notes_asked.inbox_item.expect("notes inbox item created");
        assert_ne!(notes_item.id, item.id);
        assert_eq!(notes_item.bot_file_path.as_deref(), Some("memory.md"));
        assert_eq!(
            notes_item.title,
            "Ada's notes were deleted outside zerohead"
        );
        assert_eq!(db.list_inbox_items(false, now_ms()).unwrap().needs_count, 2);

        // Changing the file again updates the same item in place.
        let updated = db
            .ask_about_bot_file(&ada, BotText::Soul, Some("h2"), BotFileProblem::Unusable)
            .unwrap();
        assert!(updated.changed);
        let updated_item = updated.inbox_item.expect("updated inbox item");
        assert_eq!(updated_item.id, item.id);
        assert_eq!(updated_item.title, "Ada's instructions file cannot be read");

        // A bot proposal on the same file keeps one item, never copies proposal text into Inbox,
        // and keeps the item open with suggestion words once the outside edit is settled.
        let (prop_id, prop_inbox) = db
            .propose_bot_text(
                &ada,
                None,
                BotText::Soul,
                "SECRET_PROPOSAL_BODY",
                "SECRET_WHY_MESSAGE",
            )
            .unwrap();
        assert!(prop_inbox.is_none());
        let outside_id = db
            .bot_file_reviews(&ada)
            .unwrap()
            .into_iter()
            .find(|r| r.path == "soul.md" && r.source == BotReviewSource::Outside)
            .unwrap()
            .id;
        let (_, after_outside) = db
            .resolve_bot_file(
                &ada,
                BotText::Soul,
                &outside_id,
                0,
                BotReviewState::Restored,
                None,
                None,
            )
            .unwrap();
        let switched = after_outside.expect("switched to suggestion words");
        assert_eq!(switched.id, item.id);
        assert!(switched.done_at.is_none());
        assert_eq!(switched.title, "Ada suggested a change to its instructions");
        assert!(!switched.title.contains("SECRET_"));
        assert!(!switched.body.contains("SECRET_"));

        // Settling the last open question on `soul.md` closes its Inbox item.
        let (_, closed_soul) = db
            .resolve_bot_file(
                &ada,
                BotText::Soul,
                &prop_id,
                0,
                BotReviewState::Ignored,
                None,
                None,
            )
            .unwrap();
        assert!(closed_soul.expect("closed soul item").done_at.is_some());
        assert_eq!(db.list_inbox_items(false, now_ms()).unwrap().needs_count, 1);

        // Pre-upgrade open question with no Inbox row gets its item on the next comparison.
        db.conn()
            .execute(
                "DELETE FROM inbox_items WHERE id = ?1",
                [notes_item.id.as_str()],
            )
            .unwrap();
        assert_eq!(db.list_inbox_items(false, now_ms()).unwrap().needs_count, 0);
        let backfilled = db
            .ask_about_bot_file(&ada, BotText::Notes, None, BotFileProblem::Deleted)
            .unwrap();
        assert!(!backfilled.changed);
        let backfilled_item = backfilled.inbox_item.expect("backfilled inbox item");
        assert_eq!(backfilled_item.bot_file_path.as_deref(), Some("memory.md"));
        assert_eq!(db.list_inbox_items(false, now_ms()).unwrap().needs_count, 1);

        // Archiving the agent closes remaining open bot-file questions and Inbox items.
        let archived = db.archive_agent(&ada).unwrap();
        assert_eq!(archived.inbox_items.len(), 1);
        assert!(archived.inbox_items[0].done_at.is_some());
        assert!(db.bot_file_reviews(&ada).unwrap().is_empty());
        assert_eq!(db.list_inbox_items(false, now_ms()).unwrap().needs_count, 0);

        // Nothing woke any agent.
        assert!(db.pending_wakeups().unwrap().is_empty());
    }
}
