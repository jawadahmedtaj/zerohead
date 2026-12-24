//! Company skills store: `skill_uses`, `run_feedback`, `skill_sources`, and skill-proposal
//! Inbox helpers (`plan/33`, company migration `0028`).

use std::collections::HashMap;

use rusqlite::{OptionalExtension, Row, TransactionBehavior, params};
use serde_json::json;
use zerohead_core::{
    Actor, AgentId, InboxItem, InboxItemId, InboxItemKind, InboxItemSource, MemoryPlace, ProjectId,
    RunFeedback, RunFeedbackId, RunFeedbackRating, RunId, SkillSource, SkillSourceId, SkillStats,
    SkillUse, SkillUseId, TaskId, TeamId, enum_str, now_ms,
};

use super::CompanyDb;
use super::inbox::{close_by_cause, upsert_skill_proposal_item};
use super::tasks::insert_activity;
use crate::db::{get_enum, get_id, get_opt_id};
use crate::{Result, StoreError};

/// Maximum open skill-proposal Inbox items per agent so a low-trust agent cannot flood the Inbox.
pub const MAX_OPEN_SKILL_PROPOSALS_PER_AGENT: i64 = 3;

/// Maximum length of a run feedback note.
pub const MAX_FEEDBACK_NOTE_CHARS: usize = 2_000;

/// Input for `CompanyDb::upsert_run_feedback`.
#[derive(Debug, Clone)]
pub struct NewRunFeedback {
    pub run_id: RunId,
    pub rating: RunFeedbackRating,
    pub note: String,
    pub skill_path: Option<String>,
    /// Which memory `skill_path` is in. `None` when the caller cannot say.
    pub skill_memory: Option<MemoryPlace>,
    pub inbox_item_id: Option<InboxItemId>,
}

/// Input for `CompanyDb::add_skill_source`.
#[derive(Debug, Clone)]
pub struct NewSkillSource {
    pub slug: String,
    pub name: String,
    pub path: String,
    pub project_id: Option<ProjectId>,
    pub team_id: Option<TeamId>,
}

/// The key of the memory a skill is in: an agent's own, or the company's.
fn repo_key(memory: Option<&AgentId>) -> String {
    match memory {
        Some(agent) => format!("agent:{agent}"),
        None => "company".to_owned(),
    }
}

/// What a stored key says on the wire: whose own memory, and whether an old row cannot say.
fn read_repo_key(key: Option<String>) -> (Option<AgentId>, bool) {
    match key.as_deref() {
        None | Some("company") => (None, false),
        Some(key) => match key.strip_prefix("agent:") {
            Some(agent) => (Some(AgentId::from(agent)), false),
            None => (None, true),
        },
    }
}

/// Uses recorded before 0045 name a path only. For an agent in a team that is a company skill,
/// unless the agent has a memory of its own on disk: then it once worked on its own, and the row
/// cannot say which of the two was read.
pub(super) fn settle_skill_memories(
    conn: &rusqlite::Connection,
    dir: &std::path::Path,
) -> Result<()> {
    let agents: Vec<String> = {
        let mut stmt = conn.prepare(
            "SELECT agent_id FROM skill_uses WHERE repo_key = 'unsure'
             UNION
             SELECT r.agent_id FROM run_feedback rf JOIN runs r ON r.id = rf.run_id
             WHERE rf.skill_repo_key = 'unsure'",
        )?;
        let rows = stmt.query_map([], |row| row.get(0))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    for agent in agents {
        let own = dir.join("agents").join(&agent).join("memory/.git");
        let key = if own.is_dir() { "legacy" } else { "company" };
        conn.execute(
            "UPDATE skill_uses SET repo_key = ?2 WHERE repo_key = 'unsure' AND agent_id = ?1",
            params![agent, key],
        )?;
        conn.execute(
            "UPDATE run_feedback SET skill_repo_key = ?2 WHERE skill_repo_key = 'unsure'
               AND run_id IN (SELECT id FROM runs WHERE agent_id = ?1)",
            params![agent, key],
        )?;
    }
    Ok(())
}

fn skill_use_from_row(row: &Row<'_>) -> rusqlite::Result<SkillUse> {
    let (memory_agent_id, legacy) = read_repo_key(row.get("repo_key")?);
    Ok(SkillUse {
        memory_agent_id,
        legacy,
        id: get_id(row, "id")?,
        skill_path: row.get("skill_path")?,
        run_id: get_id(row, "run_id")?,
        task_id: get_opt_id(row, "task_id")?,
        agent_id: get_id(row, "agent_id")?,
        created_at: row.get("created_at")?,
    })
}

fn run_feedback_from_row(row: &Row<'_>) -> rusqlite::Result<RunFeedback> {
    let (memory_agent_id, legacy) = read_repo_key(row.get("skill_repo_key")?);
    Ok(RunFeedback {
        memory_agent_id,
        legacy,
        id: get_id(row, "id")?,
        run_id: get_id(row, "run_id")?,
        task_id: get_opt_id(row, "task_id")?,
        inbox_item_id: get_opt_id(row, "inbox_item_id")?,
        rating: get_enum(row, "rating")?,
        note: row.get("note")?,
        skill_path: row.get("skill_path")?,
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
    })
}

fn skill_source_from_row(row: &Row<'_>) -> rusqlite::Result<SkillSource> {
    Ok(SkillSource {
        id: get_id(row, "id")?,
        slug: row.get("slug")?,
        name: row.get("name")?,
        path: row.get("path")?,
        project_id: get_opt_id(row, "project_id")?,
        team_id: get_opt_id(row, "team_id")?,
        skill_count: 0,
        last_synced_at: row.get("last_synced_at")?,
        last_error: row.get("last_error")?,
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
    })
}

/// The memory a skill named in feedback is in. An app that does not say (before API level 72)
/// gets the one the run read that path from. When the run read it from both, nobody can tell.
fn feedback_memory(
    conn: &rusqlite::Connection,
    run_id: &RunId,
    path: &str,
    place: Option<MemoryPlace>,
) -> Result<String> {
    let (agent, independent): (String, bool) = conn.query_row(
        "SELECT a.id, a.independent FROM runs r JOIN agents a ON a.id = r.agent_id
         WHERE r.id = ?1",
        [run_id.as_str()],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let own = repo_key(Some(&AgentId::from(agent)));
    if path.starts_with("external/") {
        return Ok(repo_key(None));
    }
    Ok(match place {
        Some(MemoryPlace::Mine) => own,
        Some(MemoryPlace::Company) => repo_key(None),
        None => {
            let mut stmt = conn
                .prepare("SELECT repo_key FROM skill_uses WHERE run_id = ?1 AND skill_path = ?2")?;
            let mut keys: Vec<String> = stmt
                .query_map(params![run_id.as_str(), path], |row| row.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            match keys.len() {
                0 if independent => own,
                0 => repo_key(None),
                1 => keys.remove(0),
                _ => "legacy".to_owned(),
            }
        }
    })
}

impl CompanyDb {
    /// Records that `agent_id` read `skill_path` during `run_id`, in the own memory of `memory`
    /// or else the company's. Deduplicated per run, memory and path.
    pub fn record_skill_use(
        &self,
        memory: Option<&AgentId>,
        skill_path: &str,
        run_id: &RunId,
        task_id: Option<&TaskId>,
        agent_id: &AgentId,
    ) -> Result<()> {
        let id = SkillUseId::new();
        let now = now_ms();
        self.conn().execute(
            "INSERT OR IGNORE INTO skill_uses
                 (id, skill_path, run_id, task_id, agent_id, created_at, repo_key)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                id.as_str(),
                skill_path,
                run_id.as_str(),
                task_id.map(TaskId::as_str),
                agent_id.as_str(),
                now,
                repo_key(memory),
            ],
        )?;
        Ok(())
    }

    /// Skills read during one run.
    pub fn list_skill_uses_for_run(&self, run_id: &RunId) -> Result<Vec<SkillUse>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT * FROM skill_uses WHERE run_id = ?1 ORDER BY created_at ASC, id ASC",
        )?;
        let rows = stmt.query_map([run_id.as_str()], skill_use_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Recent uses of one skill, newest first: in the own memory of `memory`, or else the
    /// company's. The same path in the other memory is another skill.
    pub fn list_skill_uses_for_path(
        &self,
        skill_path: &str,
        memory: Option<&AgentId>,
        limit: usize,
    ) -> Result<Vec<SkillUse>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT * FROM skill_uses WHERE skill_path = ?1 AND repo_key = ?2
             ORDER BY created_at DESC, id DESC LIMIT ?3",
        )?;
        let rows = stmt.query_map(
            params![skill_path, repo_key(memory), limit as i64],
            skill_use_from_row,
        )?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Saves or updates the owner's thumbs-up / thumbs-down feedback for a run.
    /// Never wakes or starts any run.
    pub fn upsert_run_feedback(&self, input: NewRunFeedback) -> Result<RunFeedback> {
        let note = input.note.trim();
        if note.chars().count() > MAX_FEEDBACK_NOTE_CHARS {
            return Err(StoreError::Invalid(format!(
                "Feedback note is at most {MAX_FEEDBACK_NOTE_CHARS} characters."
            )));
        }
        let now = now_ms();
        let mut conn = self.conn();
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(StoreError::from)?;
        let (task_id, summary): (Option<String>, bool) = tx
            .query_row(
                "SELECT task_id, purpose IS 'summary' FROM runs WHERE id = ?1",
                [input.run_id.as_str()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?
            .ok_or_else(|| StoreError::NotFound(format!("run {}", input.run_id)))?;
        if summary {
            return Err(StoreError::Invalid(
                "A summary is not an answer, so it takes no feedback.".into(),
            ));
        }
        let existing: Option<String> = tx
            .query_row(
                "SELECT id FROM run_feedback WHERE run_id = ?1",
                [input.run_id.as_str()],
                |row| row.get(0),
            )
            .optional()?;
        let rating_str = enum_str(&input.rating);
        let skill_key = match input.skill_path.as_deref() {
            Some(path) => Some(feedback_memory(
                &tx,
                &input.run_id,
                path,
                input.skill_memory,
            )?),
            None => None,
        };
        let id = match existing {
            Some(existing_id) => {
                tx.execute(
                    "UPDATE run_feedback
                     SET rating = ?2,
                         note = ?3,
                         skill_path = COALESCE(?4, skill_path),
                         skill_repo_key = CASE WHEN ?4 IS NULL THEN skill_repo_key ELSE ?7 END,
                         inbox_item_id = COALESCE(?5, inbox_item_id),
                         updated_at = ?6
                     WHERE id = ?1",
                    params![
                        existing_id,
                        rating_str,
                        note,
                        input.skill_path.as_deref(),
                        input.inbox_item_id.as_ref().map(InboxItemId::as_str),
                        now,
                        skill_key,
                    ],
                )?;
                existing_id
            }
            None => {
                let new_id = RunFeedbackId::new().to_string();
                tx.execute(
                    "INSERT INTO run_feedback (
                         id, run_id, task_id, inbox_item_id, rating, note, skill_path,
                         created_at, updated_at, skill_repo_key
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8, ?9)",
                    params![
                        new_id,
                        input.run_id.as_str(),
                        task_id.as_deref(),
                        input.inbox_item_id.as_ref().map(InboxItemId::as_str),
                        rating_str,
                        note,
                        input.skill_path.as_deref(),
                        now,
                        skill_key,
                    ],
                )?;
                new_id
            }
        };
        insert_activity(
            &tx,
            &Actor::User,
            "run.feedback",
            "run",
            input.run_id.as_str(),
            json!({
                "rating": rating_str,
                "skill_path": input.skill_path,
            }),
            now,
        )?;
        let feedback = tx.query_row(
            "SELECT * FROM run_feedback WHERE id = ?1",
            [id.as_str()],
            run_feedback_from_row,
        )?;
        tx.commit()?;
        Ok(feedback)
    }

    /// Existing owner feedback for one run, if any.
    pub fn get_run_feedback(&self, run_id: &RunId) -> Result<Option<RunFeedback>> {
        let conn = self.conn();
        Ok(conn
            .query_row(
                "SELECT * FROM run_feedback WHERE run_id = ?1",
                [run_id.as_str()],
                run_feedback_from_row,
            )
            .optional()?)
    }

    /// Recent feedback on one skill, newest first: the skill the feedback names, otherwise each
    /// skill the run read. `memory` as in [`CompanyDb::list_skill_uses_for_path`].
    pub fn list_feedback_for_skill(
        &self,
        skill_path: &str,
        memory: Option<&AgentId>,
        limit: usize,
    ) -> Result<Vec<RunFeedback>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT DISTINCT rf.* FROM run_feedback rf
             LEFT JOIN skill_uses su ON su.run_id = rf.run_id
             WHERE (rf.skill_path = ?1 AND rf.skill_repo_key = ?2)
                OR (rf.skill_path IS NULL AND su.skill_path = ?1 AND su.repo_key = ?2)
             ORDER BY rf.updated_at DESC, rf.id DESC LIMIT ?3",
        )?;
        let rows = stmt.query_map(
            params![skill_path, repo_key(memory), limit as i64],
            run_feedback_from_row,
        )?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Local stats of every skill in one memory that has recorded uses or feedback: the own
    /// memory of `memory`, or else the company's.
    pub fn skill_stats_map(&self, memory: Option<&AgentId>) -> Result<HashMap<String, SkillStats>> {
        let conn = self.conn();
        let key = repo_key(memory);
        let mut out: HashMap<String, SkillStats> = HashMap::new();

        {
            let mut stmt = conn.prepare(
                "SELECT su.skill_path,
                        COUNT(*) AS uses,
                        COUNT(DISTINCT su.run_id) AS runs_used,
                        SUM(CASE WHEN r.status = 'succeeded' THEN 1 ELSE 0 END) AS runs_succeeded,
                        MAX(su.created_at) AS last_used_at
                 FROM skill_uses su
                 LEFT JOIN runs r ON r.id = su.run_id
                 WHERE su.repo_key = ?1
                 GROUP BY su.skill_path",
            )?;
            let rows: Vec<_> = stmt
                .query_map([&key], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, i64>(1)? as u32,
                        row.get::<_, i64>(2)? as u32,
                        row.get::<_, i64>(3)? as u32,
                        row.get::<_, Option<i64>>(4)?,
                    ))
                })?
                .collect::<rusqlite::Result<_>>()?;
            for (path, uses, runs_used, runs_succeeded, last_used_at) in rows {
                out.insert(
                    path,
                    SkillStats {
                        uses,
                        runs_used,
                        runs_succeeded,
                        thumbs_up: 0,
                        thumbs_down: 0,
                        last_used_at,
                    },
                );
            }
        }

        // Thumbs up and down, attributed as in `list_feedback_for_skill`.
        {
            let mut stmt = conn.prepare(
                "SELECT path, rating, COUNT(*) FROM (
                     SELECT DISTINCT rf.run_id, rf.rating,
                            COALESCE(rf.skill_path, su.skill_path) AS path
                     FROM run_feedback rf
                     LEFT JOIN skill_uses su
                       ON su.run_id = rf.run_id AND rf.skill_path IS NULL
                     WHERE COALESCE(rf.skill_path, su.skill_path) IS NOT NULL
                       AND CASE WHEN rf.skill_path IS NULL THEN su.repo_key
                                ELSE rf.skill_repo_key END = ?1
                 )
                 GROUP BY path, rating",
            )?;
            let rows: Vec<_> = stmt
                .query_map([&key], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, i64>(2)? as u32,
                    ))
                })?
                .collect::<rusqlite::Result<_>>()?;
            for (path, rating, count) in rows {
                let entry = out.entry(path).or_default();
                match rating.as_str() {
                    "up" => entry.thumbs_up += count,
                    "down" => entry.thumbs_down += count,
                    _ => {}
                }
            }
        }

        Ok(out)
    }

    // Skill sources (`skill_sources`)

    pub fn list_skill_sources(&self) -> Result<Vec<SkillSource>> {
        let conn = self.conn();
        let mut stmt = conn.prepare("SELECT * FROM skill_sources ORDER BY name ASC, id ASC")?;
        let rows = stmt.query_map([], skill_source_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn get_skill_source(&self, id: &SkillSourceId) -> Result<SkillSource> {
        self.conn()
            .query_row(
                "SELECT * FROM skill_sources WHERE id = ?1",
                [id.as_str()],
                skill_source_from_row,
            )
            .optional()?
            .ok_or_else(|| StoreError::NotFound(format!("skill source {id}")))
    }

    pub fn get_skill_source_by_slug(&self, slug: &str) -> Result<Option<SkillSource>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT * FROM skill_sources WHERE slug = ?1",
                [slug],
                skill_source_from_row,
            )
            .optional()?)
    }

    pub fn add_skill_source(&self, new: NewSkillSource) -> Result<SkillSource> {
        let id = SkillSourceId::new();
        let now = now_ms();
        let mut conn = self.conn();
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(StoreError::from)?;
        tx.execute(
            "INSERT INTO skill_sources (
                 id, slug, name, path, project_id, team_id,
                 last_synced_at, last_error, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, NULL, ?7, ?7)",
            params![
                id.as_str(),
                new.slug,
                new.name,
                new.path,
                new.project_id.as_ref().map(ProjectId::as_str),
                new.team_id.as_ref().map(TeamId::as_str),
                now,
            ],
        )
        .map_err(|err| {
            if let rusqlite::Error::SqliteFailure(code, _) = &err
                && code.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE
            {
                StoreError::Conflict(format!(
                    "A skill source named `{}` already exists.",
                    new.slug
                ))
            } else {
                StoreError::from(err)
            }
        })?;
        insert_activity(
            &tx,
            &Actor::User,
            "skill_source.added",
            "skill_source",
            id.as_str(),
            json!({ "name": new.name, "slug": new.slug, "path": new.path }),
            now,
        )?;
        let source = tx.query_row(
            "SELECT * FROM skill_sources WHERE id = ?1",
            [id.as_str()],
            skill_source_from_row,
        )?;
        tx.commit()?;
        Ok(source)
    }

    pub fn remove_skill_source(&self, id: &SkillSourceId) -> Result<()> {
        let now = now_ms();
        let mut conn = self.conn();
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(StoreError::from)?;
        let changed = tx.execute("DELETE FROM skill_sources WHERE id = ?1", [id.as_str()])?;
        if changed == 0 {
            return Err(StoreError::NotFound(format!("skill source {id}")));
        }
        insert_activity(
            &tx,
            &Actor::User,
            "skill_source.removed",
            "skill_source",
            id.as_str(),
            json!({}),
            now,
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn mark_skill_source_synced(
        &self,
        id: &SkillSourceId,
        last_error: Option<&str>,
    ) -> Result<SkillSource> {
        let now = now_ms();
        self.conn().execute(
            "UPDATE skill_sources
             SET last_synced_at = ?2, last_error = ?3, updated_at = ?2
             WHERE id = ?1",
            params![id.as_str(), now, last_error],
        )?;
        self.get_skill_source(id)
    }

    /// Creates a `needs_you` Inbox item for a pending skill proposal, capped at
    /// [`MAX_OPEN_SKILL_PROPOSALS_PER_AGENT`] open skill proposals per agent.
    /// Returns `Ok(None)` if the agent is already at the cap.
    pub fn open_skill_proposal_inbox_item(
        &self,
        proposal_id: &str,
        agent_id: &AgentId,
        run_id: Option<&RunId>,
        task_id: Option<&TaskId>,
        title: &str,
        body: &str,
    ) -> Result<Option<InboxItem>> {
        let now = now_ms();
        let mut conn = self.conn();
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(StoreError::from)?;
        let open_count: i64 = tx.query_row(
            "SELECT COUNT(*) FROM inbox_items
             WHERE agent_id = ?1 AND source = ?2 AND done_at IS NULL",
            params![agent_id.as_str(), enum_str(&InboxItemSource::SkillProposal)],
            |row| row.get(0),
        )?;
        if open_count >= MAX_OPEN_SKILL_PROPOSALS_PER_AGENT {
            return Ok(None);
        }
        let cause_key = format!("skill_proposal:{proposal_id}");
        let item = upsert_skill_proposal_item(
            &tx,
            &cause_key,
            proposal_id,
            InboxItemKind::SkillProposal,
            InboxItemSource::SkillProposal,
            title,
            body,
            agent_id,
            task_id,
            run_id,
            now,
        )?;
        tx.commit()?;
        Ok(Some(item))
    }

    /// The agent whose open Inbox item asks about `proposal_id`.
    pub fn skill_proposal_agent(&self, proposal_id: &str) -> Result<Option<AgentId>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT agent_id FROM inbox_items WHERE cause_key = ?1 AND done_at IS NULL",
                [format!("skill_proposal:{proposal_id}")],
                |row| get_opt_id(row, "agent_id"),
            )
            .optional()?
            .flatten())
    }

    /// Closes the Inbox item linked to `proposal_id` when the proposal is approved or rejected.
    pub fn close_skill_proposal_inbox_item(&self, proposal_id: &str) -> Result<Option<InboxItem>> {
        let now = now_ms();
        let mut conn = self.conn();
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(StoreError::from)?;
        let cause_key = format!("skill_proposal:{proposal_id}");
        let closed = close_by_cause(&tx, &cause_key, now)?;
        tx.commit()?;
        Ok(closed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Store;
    use crate::company::{NewAgent, NewTask};
    use zerohead_core::{AdapterKind, AgentTrust, TaskKind, TaskPriority, TaskStatus, WakeReason};

    fn make_agent(db: &CompanyDb, name: &str, independent: bool) -> AgentId {
        db.create_agent(NewAgent {
            name: name.into(),
            title: "Engineer".into(),
            reports_to: None,
            project_ids: Vec::new(),
            default_project_id: None,
            adapter: AdapterKind::Process,
            adapter_config: serde_json::json!({"command": "true"}),
            trust: AgentTrust::Trusted,
            heartbeat_interval_s: None,
            instructions: String::new(),
            independent,
            paused: false,
            fallback_chain: Vec::new(),
            fallback_mode: None,
            workspace_mode: None,
            full_subagent_control: None,
        })
        .unwrap()
        .id
    }

    fn make_run(db: &CompanyDb, agent_id: &AgentId) -> (RunId, TaskId) {
        let task = db
            .create_task(NewTask {
                title: "Work".into(),
                description: String::new(),
                status: TaskStatus::Todo,
                priority: TaskPriority::Medium,
                project_id: None,
                inherit_default_project: false,
                parent_task_id: None,
                blocked_by: Vec::new(),
                assignee_agent_id: Some(agent_id.clone()),
                assignee_team_id: None,
                kind: TaskKind::Work,
                created_by: Actor::User,
                workspace_mode: None,
                model_override: None,
                effort_override: None,
                model_override_set_by: None,
                invoked_skill_path: None,
                invocation: None,
            })
            .unwrap();
        let _ = db
            .add_wakeup(agent_id, Some(&task.id), WakeReason::Assignment)
            .unwrap();
        let wakeup = db
            .pending_wakeups()
            .unwrap()
            .into_iter()
            .find(|w| w.agent_id == *agent_id && w.task_id.as_ref() == Some(&task.id))
            .unwrap();
        let run = db.claim_wakeup(&wakeup).unwrap().unwrap();
        db.finish_run(
            &run.id,
            crate::RunFinish {
                status: zerohead_core::RunStatus::Succeeded,
                exit_code: Some(0),
                error: None,
                result_text: None,
            },
        )
        .unwrap();
        (run.id, task.id)
    }

    #[test]
    fn skill_stats_map_respects_explicit_skill_path_and_independent_scope() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let company = store.create_company("Acme").unwrap();
        let db = store.company(&company.id).unwrap();

        let team_agent = make_agent(&db, "Ada", false);
        let indie_agent = make_agent(&db, "Solo", true);

        // Run 1 (company agent): reads skills/a.md, owner gives thumbs down explicitly for skills/b.md.
        let (run1, task1) = make_run(&db, &team_agent);
        db.record_skill_use(None, "skills/a.md", &run1, Some(&task1), &team_agent)
            .unwrap();
        db.upsert_run_feedback(NewRunFeedback {
            run_id: run1.clone(),
            rating: RunFeedbackRating::Down,
            note: "Actually about skill B".into(),
            skill_path: Some("skills/b.md".into()),
            skill_memory: None,
            inbox_item_id: None,
        })
        .unwrap();

        // Run 2 (company agent): reads skills/a.md, owner gives thumbs up with no explicit skill_path.
        let (run2, task2) = make_run(&db, &team_agent);
        db.record_skill_use(None, "skills/a.md", &run2, Some(&task2), &team_agent)
            .unwrap();
        db.upsert_run_feedback(NewRunFeedback {
            run_id: run2.clone(),
            rating: RunFeedbackRating::Up,
            note: "Great".into(),
            skill_path: None,
            skill_memory: None,
            inbox_item_id: None,
        })
        .unwrap();

        // Run 3 (independent agent): reads its own skills/a.md and gets thumbs down.
        let (run3, task3) = make_run(&db, &indie_agent);
        db.record_skill_use(
            Some(&indie_agent),
            "skills/a.md",
            &run3,
            Some(&task3),
            &indie_agent,
        )
        .unwrap();
        db.upsert_run_feedback(NewRunFeedback {
            run_id: run3.clone(),
            rating: RunFeedbackRating::Down,
            note: "Independent note".into(),
            skill_path: None,
            skill_memory: None,
            inbox_item_id: None,
        })
        .unwrap();

        // Company stats: skills/a.md has 2 uses, 1 up, 0 down (run1 went to skills/b.md; run3 is independent).
        let company_stats = db.skill_stats_map(None).unwrap();
        let a_stats = company_stats.get("skills/a.md").unwrap();
        assert_eq!(a_stats.uses, 2);
        assert_eq!(a_stats.thumbs_up, 1);
        assert_eq!(a_stats.thumbs_down, 0);

        let b_stats = company_stats.get("skills/b.md").unwrap();
        assert_eq!(b_stats.thumbs_up, 0);
        assert_eq!(b_stats.thumbs_down, 1);

        // `list_feedback_for_skill` matches `skill_stats_map` exactly.
        let a_fb = db.list_feedback_for_skill("skills/a.md", None, 20).unwrap();
        assert_eq!(a_fb.len(), 1);
        assert_eq!(a_fb[0].run_id, run2);
        let b_fb = db.list_feedback_for_skill("skills/b.md", None, 20).unwrap();
        assert_eq!(b_fb.len(), 1);
        assert_eq!(b_fb[0].run_id, run1);

        // Independent agent stats only see its own run3.
        let indie_stats = db.skill_stats_map(Some(&indie_agent)).unwrap();
        let indie_a = indie_stats.get("skills/a.md").unwrap();
        assert_eq!(indie_a.uses, 1);
        assert_eq!(indie_a.thumbs_up, 0);
        assert_eq!(indie_a.thumbs_down, 1);
        assert!(!indie_stats.contains_key("skills/b.md"));
        let indie_uses = db
            .list_skill_uses_for_path("skills/a.md", Some(&indie_agent), 20)
            .unwrap();
        assert_eq!(indie_uses.len(), 1);
        assert_eq!(indie_uses[0].run_id, run3);
    }

    /// Rows from before 0045 name a path only. They are told apart where that is certain, and
    /// never counted as a company skill where it is not.
    #[test]
    fn old_skill_uses_get_the_memory_they_can_prove() {
        let dir = tempfile::tempdir().unwrap();
        let old = crate::db::open(
            &dir.path().join("company.sqlite"),
            &super::super::MIGRATIONS[..44],
        )
        .unwrap();
        // Ada was always in the team. Bo is on its own. Cy once was: its folder is still there.
        for (agent, independent) in [("ada", 0), ("bo", 1), ("cy", 0)] {
            old.execute(
                "INSERT INTO agents (id, name, title, adapter, independent, created_at, updated_at)
                 VALUES (?1, ?1, '', 'process', ?2, 1, 1)",
                params![agent, independent],
            )
            .unwrap();
            old.execute(
                "INSERT INTO runs (id, agent_id, status, created_at, updated_at)
                 VALUES ('r-' || ?1, ?1, 'succeeded', 1, 1)",
                [agent],
            )
            .unwrap();
            for path in ["skills/a.md", "external/x/a.md"] {
                old.execute(
                    "INSERT INTO skill_uses (id, skill_path, run_id, agent_id, created_at)
                     VALUES (?1 || ?2, ?2, 'r-' || ?1, ?1, 1)",
                    [agent, path],
                )
                .unwrap();
            }
            old.execute(
                "INSERT INTO run_feedback (id, run_id, rating, skill_path, created_at, updated_at)
                 VALUES ('f-' || ?1, 'r-' || ?1, 'up', 'skills/a.md', 1, 1)",
                [agent],
            )
            .unwrap();
        }
        drop(old);
        std::fs::create_dir_all(dir.path().join("agents/cy/memory/.git")).unwrap();

        // Twice: what was settled stays as it is, also when a folder appears later.
        for _ in 0..2 {
            let db = CompanyDb::open(dir.path()).unwrap();
            let company = db.skill_stats_map(None).unwrap();
            let own = db.skill_stats_map(Some(&AgentId::from("bo"))).unwrap();
            let count = |stats: &HashMap<String, SkillStats>, path: &str| {
                stats.get(path).map_or((0, 0), |s| (s.uses, s.thumbs_up))
            };
            assert_eq!(count(&company, "skills/a.md"), (1, 1), "Ada's only");
            assert_eq!(count(&company, "external/x/a.md"), (3, 0));
            assert_eq!(count(&own, "skills/a.md"), (1, 1));
            let cy = db.list_skill_uses_for_run(&RunId::from("r-cy")).unwrap();
            assert_eq!(cy.len(), 2, "nothing is lost");
            for used in &cy {
                assert_eq!(used.legacy, used.skill_path == "skills/a.md");
            }
            let feedback = db.get_run_feedback(&RunId::from("r-cy")).unwrap().unwrap();
            assert!(feedback.legacy);
            drop(db);
            std::fs::create_dir_all(dir.path().join("agents/ada/memory/.git")).unwrap();
        }
    }
}
