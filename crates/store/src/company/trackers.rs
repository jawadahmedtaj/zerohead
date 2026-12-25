//! Company-owned tracker records. Only the vault can open the opaque sealed columns.
use super::{CompanyDb, NewTask, TaskPatch, approvals::approval_from_row, get_actor, inbox, tasks};
use crate::{
    Result, StoreError,
    db::{bad_value, get_enum, get_id, get_opt_id},
};
use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};
use serde_json::json;
use zerohead_core::*;

/// Server-only. Deliberately neither Debug nor Serialize. Path tokens are stored as digests.
pub struct StoredTracker {
    pub integration: TrackerIntegration,
    pub sealed_credentials: String,
    pub sealed_webhook_secret: Option<String>,
    pub cursor: Option<String>,
}

fn status_map(text: &str) -> rusqlite::Result<Vec<TrackerStatusMapping>> {
    serde_json::from_str(text).map_err(|_| bad_value("status_map", "invalid JSON"))
}

fn encode<T: serde::Serialize>(value: &T) -> Result<String> {
    serde_json::to_string(value).map_err(|_| StoreError::Invalid("invalid tracker record".into()))
}

fn integration(r: &Row<'_>) -> rusqlite::Result<TrackerIntegration> {
    let enabled = r.get("webhook_enabled")?;
    Ok(TrackerIntegration {
        id: get_id(r, "id")?,
        kind: get_enum(r, "kind")?,
        name: r.get("name")?,
        auth_kind: get_enum(r, "auth_kind")?,
        workspace_id: r.get("workspace_id")?,
        workspace_name: r.get("workspace_name")?,
        has_credentials: !r.get_ref("sealed_credentials")?.as_str()?.is_empty(),
        has_webhook_secret: !matches!(
            r.get_ref("sealed_webhook_secret")?,
            rusqlite::types::ValueRef::Null
        ),
        webhook_enabled: enabled,
        webhook_path_hint: enabled.then(|| "/api/webhooks/trackers/••••".into()),
        sync_mode: get_enum(r, "sync_mode")?,
        poll_interval_s: r.get("poll_interval_s")?,
        pull_enabled: r.get("pull_enabled")?,
        push_status_enabled: r.get("push_status_enabled")?,
        push_comments_enabled: r.get("push_comments_enabled")?,
        status_map: status_map(&r.get::<_, String>("status_map_json")?)?,
        last_synced_at: r.get("last_synced_at")?,
        last_sync_status: get_enum(r, "last_sync_status")?,
        last_error: r.get("last_error")?,
        created_at: r.get("created_at")?,
        updated_at: r.get("updated_at")?,
    })
}

fn mapping(r: &Row<'_>) -> rusqlite::Result<TrackerMapping> {
    Ok(TrackerMapping {
        id: get_id(r, "id")?,
        integration_id: get_id(r, "integration_id")?,
        external_container_id: r.get("external_container_id")?,
        external_container_name: r.get("external_container_name")?,
        external_container_kind: r.get("external_container_kind")?,
        project_id: get_opt_id(r, "project_id")?,
        assignee_agent_id: get_opt_id(r, "assignee_agent_id")?,
        assignee_team_id: get_opt_id(r, "assignee_team_id")?,
        default_priority: get_enum(r, "default_priority")?,
        status_map_override: r
            .get::<_, Option<String>>("status_map_override_json")?
            .as_deref()
            .map(status_map)
            .transpose()?,
        created_at: r.get("created_at")?,
        updated_at: r.get("updated_at")?,
    })
}

fn link(r: &Row<'_>) -> rusqlite::Result<TrackerTaskLink> {
    Ok(TrackerTaskLink {
        id: get_id(r, "id")?,
        integration_id: get_id(r, "integration_id")?,
        task_id: get_id(r, "task_id")?,
        external_id: r.get("external_id")?,
        external_key: r.get("external_key")?,
        external_url: r.get("external_url")?,
        external_container_id: r.get("external_container_id")?,
        external_status: r.get("external_status")?,
        external_updated_at: r.get("external_updated_at")?,
        last_inbound_hash: r.get("last_inbound_hash")?,
        last_outbound_hash: r.get("last_outbound_hash")?,
        last_pushed_status: r.get("last_pushed_status")?,
        last_pushed_comment_id: get_opt_id(r, "last_pushed_comment_id")?,
        last_pushed_at: r.get("last_pushed_at")?,
        sync_state: get_enum(r, "sync_state")?,
        last_error: r.get("last_error")?,
        last_synced_at: r.get("last_synced_at")?,
        created_at: r.get("created_at")?,
        updated_at: r.get("updated_at")?,
    })
}

fn changed(n: usize) -> Result<()> {
    if n == 1 {
        Ok(())
    } else {
        Err(StoreError::Conflict(
            "tracker record changed or removed".into(),
        ))
    }
}

impl CompanyDb {
    /// Insert or edit settings without overwriting the poller's cursor or result.
    /// The kind and workspace are immutable. A replacement target needs a new integration.
    pub fn save_tracker(&self, stored: &StoredTracker, new_token: Option<&str>) -> Result<()> {
        self.configure_tracker(stored, new_token, None, false)
    }

    /// Commit the settings, optional full mapping replacement, revocation and audit together.
    pub fn configure_tracker(
        &self,
        stored: &StoredTracker,
        new_token: Option<&str>,
        mappings: Option<&[TrackerMapping]>,
        revoke: bool,
    ) -> Result<()> {
        let i = &stored.integration;
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let token = match new_token {
            Some(token) if !token.is_empty() => crate::secret::hash_token(token),
            _ => tx.query_row(
                "SELECT webhook_token FROM tracker_integrations WHERE id=?",
                [i.id.as_str()],
                |r| r.get(0),
            )?,
        };
        let previous = tx
            .query_row(
                "SELECT sealed_credentials FROM tracker_integrations WHERE id=?",
                [i.id.as_str()],
                |r| r.get::<_, String>(0),
            )
            .optional()?;
        if previous
            .as_ref()
            .is_some_and(|old| revoke || *old != stored.sealed_credentials)
        {
            revoke_writes(&tx, &i.id)?;
        }
        changed(tx.execute(
            "INSERT INTO tracker_integrations
            (id,kind,name,auth_kind,sealed_credentials,sealed_webhook_secret,workspace_id,workspace_name,
             sync_mode,poll_interval_s,pull_enabled,push_status_enabled,push_comments_enabled,webhook_enabled,webhook_token,
             status_map_json,created_at,updated_at)
            VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?17)
            ON CONFLICT(id) DO UPDATE SET name=?3,auth_kind=?4,sealed_credentials=?5,sealed_webhook_secret=?6,
            workspace_name=?8,sync_mode=?9,poll_interval_s=?10,pull_enabled=?11,push_status_enabled=?12,
            push_comments_enabled=?13,webhook_enabled=?14,webhook_token=?15,status_map_json=?16,updated_at=max(updated_at+1,?17)
            WHERE kind=?2 AND workspace_id=?7",
            params![
                i.id.as_str(),
                enum_str(&i.kind),
                i.name,
                enum_str(&i.auth_kind),
                stored.sealed_credentials,
                stored.sealed_webhook_secret,
                i.workspace_id,
                i.workspace_name,
                enum_str(&i.sync_mode),
                i.poll_interval_s,
                i.pull_enabled,
                i.push_status_enabled,
                i.push_comments_enabled,
                i.webhook_enabled,
                token,
                encode(&i.status_map)?,
                now_ms()
            ],
        )?)?;
        if let Some(rows) = mappings {
            tx.execute(
                "DELETE FROM tracker_mappings WHERE integration_id=?",
                [i.id.as_str()],
            )?;
            for row in rows {
                if row.integration_id != i.id {
                    return Err(StoreError::Invalid("wrong tracker mapping".into()));
                }
                Self::upsert_mapping(&tx, row)?;
            }
        }
        tasks::insert_activity(
            &tx,
            &Actor::User,
            if previous.is_some() {
                "tracker.updated"
            } else {
                "tracker.created"
            },
            "tracker",
            i.id.as_str(),
            json!({}),
            now_ms(),
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn list_trackers(&self) -> Result<Vec<TrackerIntegration>> {
        let conn = self.conn();
        Ok(conn
            .prepare("SELECT * FROM tracker_integrations ORDER BY id")?
            .query_map([], integration)?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// One query per company and tick. A malformed integration must not hide its peers.
    pub fn tracker_schedule(&self) -> Result<Vec<(TrackerIntegration, bool)>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT i.*, EXISTS(SELECT 1 FROM tracker_task_links l JOIN tracker_outbox o
                ON o.link_id=l.id WHERE l.integration_id=i.id) AS has_edits
             FROM tracker_integrations i
             WHERE pull_enabled OR push_status_enabled OR push_comments_enabled ORDER BY id",
        )?;
        let rows = stmt.query_map([], |r| Ok((integration(r)?, r.get("has_edits")?)))?;
        Ok(rows.filter_map(std::result::Result::ok).collect())
    }

    pub fn stored_tracker(&self, id: &TrackerIntegrationId) -> Result<StoredTracker> {
        Ok(self.conn().query_row(
            "SELECT * FROM tracker_integrations WHERE id=?",
            [id.as_str()],
            |r| {
                Ok(StoredTracker {
                    integration: integration(r)?,
                    sealed_credentials: r.get("sealed_credentials")?,
                    sealed_webhook_secret: r.get("sealed_webhook_secret")?,
                    cursor: r.get("sync_cursor")?,
                })
            },
        )?)
    }

    pub fn tracker_by_webhook(&self, token: &str) -> Result<Option<TrackerIntegration>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT * FROM tracker_integrations WHERE webhook_token=? AND webhook_enabled=1",
                [crate::secret::hash_token(token)],
                integration,
            )
            .optional()?)
    }

    pub fn delete_tracker(&self, id: &TrackerIntegrationId) -> Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        changed(tx.execute("DELETE FROM tracker_integrations WHERE id=?", [id.as_str()])?)?;
        tasks::insert_activity(
            &tx,
            &Actor::User,
            "tracker.deleted",
            "tracker",
            id.as_str(),
            json!({}),
            now_ms(),
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn tracker_views(&self, id: Option<&TrackerIntegrationId>) -> Result<Vec<TrackerView>> {
        let conn = self.conn();
        let mut views = std::collections::BTreeMap::new();
        let id = id.map(TrackerIntegrationId::as_str);
        let mut query = conn.prepare(
            "SELECT i.*, count(l.id) AS linked,
                count(*) FILTER (WHERE l.sync_state='pending_approval') AS pending,
                count(*) FILTER (WHERE l.last_error IS NOT NULL) AS failed
             FROM tracker_integrations i LEFT JOIN tracker_task_links l ON l.integration_id=i.id
             WHERE ?1 IS NULL OR i.id=?1 GROUP BY i.id ORDER BY i.id",
        )?;
        for row in query.query_map([id], |r| {
            let integration = integration(r)?;
            Ok(TrackerView {
                enabled: integration.enabled(),
                linked_task_count: r.get("linked")?,
                pending_task_count: r.get("pending")?,
                failed_task_count: r.get("failed")?,
                last_report: None,
                webhook_path: integration.webhook_path_hint.clone(),
                integration,
                mappings: vec![],
            })
        })? {
            let view = row?;
            views.insert(view.integration.id.clone(), view);
        }
        let mut query = conn.prepare(
            "SELECT * FROM tracker_mappings WHERE ?1 IS NULL OR integration_id=?1 ORDER BY id",
        )?;
        for row in query.query_map([id], mapping)? {
            let m = row?;
            if let Some(view) = views.get_mut(&m.integration_id) {
                view.mappings.push(m);
            }
        }
        Ok(views.into_values().collect())
    }

    pub fn record_tracker_pull(
        &self,
        id: &TrackerIntegrationId,
        revision: i64,
        result: std::result::Result<&str, &str>,
    ) -> Result<()> {
        let (cursor, status, error) = match result {
            Ok(c) => (Some(c), "ok", None),
            Err(e) => (None, "error", Some(e)),
        };
        changed(self.conn().execute(
            "UPDATE tracker_integrations SET sync_cursor=coalesce(?2,sync_cursor),
            last_synced_at=?3,last_sync_status=CASE WHEN ?5 IS NULL AND EXISTS
                (SELECT 1 FROM tracker_task_links WHERE integration_id=?1 AND last_error IS NOT NULL)
                THEN 'error' ELSE ?4 END,
            last_error=coalesce(?5,(SELECT last_error FROM tracker_task_links WHERE integration_id=?1 AND last_error IS NOT NULL LIMIT 1))
            WHERE id=?1 AND updated_at=?6",
            params![id.as_str(), cursor, now_ms(), status, error, revision],
        )?)
    }

    pub fn save_tracker_mapping(&self, m: &TrackerMapping) -> Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        Self::upsert_mapping(&tx, m)?;
        tx.commit()?;
        Ok(())
    }

    fn upsert_mapping(tx: &Connection, m: &TrackerMapping) -> Result<()> {
        changed(tx.execute(
            "INSERT INTO tracker_mappings(id,integration_id,external_container_id,external_container_name,
            external_container_kind,project_id,assignee_agent_id,assignee_team_id,default_priority,status_map_override_json,created_at,updated_at)
            VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?11)
            ON CONFLICT(id) DO UPDATE SET external_container_name=?4,project_id=?6,assignee_agent_id=?7,
            assignee_team_id=?8,default_priority=?9,status_map_override_json=?10,updated_at=?11
            WHERE integration_id=?2 AND external_container_id=?3 AND external_container_kind=?5",
            params![
                m.id.as_str(),
                m.integration_id.as_str(),
                m.external_container_id,
                m.external_container_name,
                m.external_container_kind,
                m.project_id.as_ref().map(ProjectId::as_str),
                m.assignee_agent_id.as_ref().map(AgentId::as_str),
                m.assignee_team_id.as_ref().map(TeamId::as_str),
                enum_str(&m.default_priority),
                m.status_map_override.as_ref().map(encode).transpose()?,
                now_ms()
            ],
        )?)?;
        tx.execute(
            "UPDATE tracker_integrations SET sync_cursor=NULL,last_synced_at=NULL,updated_at=updated_at+1 WHERE id=?",
            [m.integration_id.as_str()],
        )?;

        Ok(())
    }

    pub fn tracker_mappings(&self, id: &TrackerIntegrationId) -> Result<Vec<TrackerMapping>> {
        let conn = self.conn();
        Ok(conn
            .prepare("SELECT * FROM tracker_mappings WHERE integration_id=? ORDER BY id")?
            .query_map([id.as_str()], mapping)?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn delete_tracker_mapping(&self, id: &TrackerMappingId) -> Result<()> {
        changed(
            self.conn()
                .execute("DELETE FROM tracker_mappings WHERE id=?", [id.as_str()])?,
        )
    }

    pub fn tracker_excluded(&self, id: &TrackerIntegrationId, external: &str) -> Result<bool> {
        Ok(self.conn().query_row(
            "SELECT EXISTS(SELECT 1 FROM tracker_exclusions WHERE integration_id=? AND external_id=?)",
            params![id.as_str(), external],
            |r| r.get(0),
        )?)
    }

    pub fn tracker_link(&self, id: &TrackerTaskLinkId) -> Result<TrackerTaskLink> {
        Ok(self.conn().query_row(
            "SELECT * FROM tracker_task_links WHERE id=?",
            [id.as_str()],
            link,
        )?)
    }

    pub fn tracker_link_by_external(
        &self,
        id: &TrackerIntegrationId,
        external: &str,
    ) -> Result<Option<TrackerTaskLink>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT * FROM tracker_task_links WHERE integration_id=? AND external_id=?",
                params![id.as_str(), external],
                link,
            )
            .optional()?)
    }

    pub fn tracker_summaries(&self, task: &TaskId) -> Result<Vec<TaskTrackerLinkSummary>> {
        Ok(self
            .tracker_links(Some(std::slice::from_ref(task)))?
            .links
            .remove(task)
            .unwrap_or_default())
    }

    pub fn tracker_links(&self, ids: Option<&[TaskId]>) -> Result<TrackerLinksResult> {
        let conn = self.conn();
        let filter = ids.map(|v| encode(&v)).transpose()?;
        if let Some(ids) = ids {
            let count: i64 = conn.query_row(
                "SELECT count(*) FROM tasks WHERE id IN (SELECT value FROM json_each(?))",
                [&filter],
                |r| r.get(0),
            )?;
            if count != ids.iter().collect::<std::collections::HashSet<_>>().len() as i64 {
                return Err(StoreError::Invalid("Unknown task".into()));
            }
        }
        let mut links = std::collections::BTreeMap::new();
        // Keep the filtered query indexable even for a single task in a large company.
        let predicate = if filter.is_some() {
            "l.task_id IN (SELECT value FROM json_each(?1))"
        } else {
            "?1 IS NULL"
        };
        let mut stmt=conn.prepare(&format!(
            "SELECT l.*,coalesce(l.last_pushed_status,l.external_status) AS effective_status,i.name,i.kind FROM tracker_task_links l JOIN tracker_integrations i ON i.id=l.integration_id
             WHERE {predicate} ORDER BY l.id LIMIT 5001"
        ))?;
        for (index, row) in stmt
            .query_map([filter], |r| {
                Ok((
                    get_id(r, "task_id")?,
                    TaskTrackerLinkSummary {
                        integration_id: get_id(r, "integration_id")?,
                        kind: get_enum(r, "kind")?,
                        integration_name: r.get("name")?,
                        external_id: r.get("external_id")?,
                        external_key: r.get("external_key")?,
                        external_url: r.get("external_url")?,
                        external_status: r.get("effective_status")?,
                        sync_state: get_enum(r, "sync_state")?,
                        last_error: r.get("last_error")?,
                        last_synced_at: r.get("last_synced_at")?,
                    },
                ))
            })?
            .enumerate()
        {
            if index >= 5000 {
                return Err(StoreError::Invalid("Request fewer tasks".into()));
            }
            let (id, summary) = row?;
            links.entry(id).or_insert_with(Vec::new).push(summary);
        }
        Ok(TrackerLinksResult { links })
    }

    pub fn save_tracker_link(&self, l: &TrackerTaskLink) -> Result<()> {
        save_link(&self.conn(), l)
    }

    pub fn delete_tracker_link(&self, id: &TrackerTaskLinkId) -> Result<()> {
        changed(
            self.conn()
                .execute("DELETE FROM tracker_task_links WHERE id=?", [id.as_str()])?,
        )
    }

    pub fn tracker_echo(
        &self,
        id: &TrackerTaskLinkId,
        external: Option<&str>,
        hash: &str,
    ) -> Result<bool> {
        echo(&self.conn(), id, external, hash)
    }
}

fn save_link(conn: &Connection, l: &TrackerTaskLink) -> Result<()> {
    changed(conn.execute(
        "INSERT INTO tracker_task_links(id,integration_id,task_id,external_id,external_key,external_url,external_container_id,
        external_status,external_updated_at,last_inbound_hash,last_outbound_hash,last_pushed_status,last_pushed_comment_id,last_pushed_at,
        sync_state,last_error,last_synced_at,created_at,updated_at)
        VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?18)
        ON CONFLICT(id) DO UPDATE SET external_key=?5,external_url=?6,external_container_id=?7,external_status=?8,external_updated_at=?9,
        last_inbound_hash=?10,last_outbound_hash=?11,last_pushed_status=?12,last_pushed_comment_id=?13,last_pushed_at=?14,
        sync_state=?15,last_error=?16,last_synced_at=?17,updated_at=?18 WHERE integration_id=?2 AND task_id=?3 AND external_id=?4",
        params![
            l.id.as_str(),
            l.integration_id.as_str(),
            l.task_id.as_str(),
            l.external_id,
            l.external_key,
            l.external_url,
            l.external_container_id,
            l.external_status,
            l.external_updated_at,
            l.last_inbound_hash,
            l.last_outbound_hash,
            l.last_pushed_status,
            l.last_pushed_comment_id.as_ref().map(CommentId::as_str),
            l.last_pushed_at,
            enum_str(&l.sync_state),
            l.last_error,
            l.last_synced_at,
            now_ms()
        ],
    )?)
}

fn echo(
    conn: &Connection,
    id: &TrackerTaskLinkId,
    external: Option<&str>,
    hash: &str,
) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM tracker_comment_echoes WHERE link_id=?1 AND (external_comment_id=?2 OR content_hash=?3))",
        params![id.as_str(), external, hash],
        |r| r.get(0),
    )?)
}

fn insert_echo(
    conn: &Connection,
    id: &TrackerTaskLinkId,
    external: Option<&str>,
    hash: &str,
    source: &CommentId,
) -> Result<()> {
    conn.execute(
        "INSERT INTO tracker_comment_echoes(link_id,external_comment_id,content_hash,source_comment_id,created_at)
        VALUES(?,?,?,?,?)",
        params![id.as_str(), external, hash, source.as_str(), now_ms()],
    )?;
    Ok(())
}

const UNCONFIRMED_COMMENT: &str = "Tracker comment delivery unconfirmed";

/// A pull can supply a lost receipt. Bind the provider ID once so subsequent
/// edits to the same remote comment are still recognized as echoes.
fn reconcile_comment(
    conn: &Connection,
    link: &TrackerTaskLinkId,
    external: &str,
    hash: &str,
) -> Result<()> {
    let recovered = conn.query_row(
        "UPDATE tracker_comment_echoes SET external_comment_id=?2
         WHERE link_id=?1 AND content_hash=?3 AND external_comment_id IS NULL
         AND NOT EXISTS (SELECT 1 FROM tracker_comment_echoes WHERE link_id=?1 AND external_comment_id=?2)
         RETURNING id,source_comment_id,created_at",
        params![link.as_str(),external,hash],
        |r| Ok((r.get::<_,i64>(0)?, r.get::<_,String>(1)?, r.get::<_,i64>(2)?)),
    ).optional()?;
    if let Some((id, source, claimed_at)) = recovered {
        // A late receipt must not clear a newer failure or replace a later success.
        let changed = conn.execute(
            "UPDATE tracker_task_links SET last_pushed_comment_id=?2,last_pushed_at=?3,
             last_error=NULL WHERE id=?1 AND last_error=?4
             AND NOT EXISTS (SELECT 1 FROM tracker_comment_echoes
                WHERE link_id=?1 AND external_comment_id IS NULL AND id>?5)",
            params![link.as_str(), source, claimed_at, UNCONFIRMED_COMMENT, id],
        )?;
        if changed != 0 {
            refresh_tracker_state(conn, link)?;
        }
    }
    Ok(())
}

/// One ticket and its bounded comments, committed with all deduplication records.
pub struct TrackerImport {
    pub revision: i64,
    pub task: NewTask,
    pub link: TrackerTaskLink,
    pub create: bool,
    pub update: bool,
    /// External ID, normalized fingerprint, quoted body.
    pub comments: Vec<(String, String, String)>,
}

pub struct TrackerImportResult {
    pub task: Task,
    pub comments: Vec<TaskComment>,
}

impl CompanyDb {
    pub fn import_tracker_ticket(&self, mut input: TrackerImport) -> Result<TrackerImportResult> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let now = now_ms();
        let l = &mut input.link;
        let new = input.task;
        let mapped: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM tracker_mappings m JOIN tracker_integrations i ON i.id=m.integration_id
             WHERE i.id=? AND m.external_container_id=? AND i.pull_enabled=1 AND i.updated_at=?)",
            params![
                l.integration_id.as_str(),
                l.external_container_id,
                input.revision
            ],
            |r| r.get(0),
        )?;
        if new.kind != TaskKind::Work || new.created_by != Actor::System || !mapped {
            return Err(StoreError::Invalid("invalid tracker import".into()));
        }
        if input.create {
            l.task_id = tasks::insert_task_bundle(
                &tx,
                &new,
                super::roots::Start::Trigger(l.integration_id.as_str(), l.id.as_str()),
                now,
            )?;
        } else {
            let current = tasks::get_task(&tx, &l.task_id)?;
            if current.kind != TaskKind::Work
                || !tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM tracker_task_links WHERE id=? AND task_id=?)",
                    params![l.id.as_str(), current.id.as_str()],
                    |r| r.get::<_, bool>(0),
                )?
            {
                return Err(StoreError::Conflict("tracker link removed".into()));
            }
            if input.update {
                let patch = TaskPatch {
                    title: Some(new.title),
                    description: Some(new.description),
                    priority: Some(new.priority),
                    status: Some(new.status),
                    ..Default::default()
                };
                let (before, after) = tasks::update_task_inner(&tx, &current.id, patch)?;
                tasks::insert_activity(
                    &tx,
                    &Actor::System,
                    "task.updated",
                    "task",
                    after.id.as_str(),
                    json!({"tracker":l.integration_id,"status":{"from":before.status,"to":after.status}}),
                    now,
                )?;
                tasks::emit_closure_wakeups(&tx, &before, &after, &Actor::System, None, now)?;
                inbox::sync_task_inbox(&tx, Some(&before), &after, &Actor::System, now)?;
            }
        }
        let task = tasks::get_task(&tx, &l.task_id)?;
        if (input.create || input.update) && task.status.is_closed() {
            tx.execute(
                "UPDATE wakeups SET status='done',updated_at=? WHERE task_id=? AND status='pending'",
                params![now, task.id.as_str()],
            )?;
        }
        save_link(&tx, l)?;
        let mut comments = Vec::new();
        for (external, hash, body) in input.comments {
            if echo(&tx, &l.id, Some(&external), &hash)? {
                reconcile_comment(&tx, &l.id, &external, &hash)?;
                continue;
            }
            let comment = TaskComment {
                id: CommentId::new(),
                task_id: task.id.clone(),
                author: Actor::System,
                body,
                created_at: now,
                invocation: None,
            };
            tx.execute(
                "INSERT INTO task_comments(id,task_id,author,body,created_at) VALUES(?,?,'system',?,?)",
                params![comment.id.as_str(), task.id.as_str(), comment.body, now],
            )?;
            insert_echo(&tx, &l.id, Some(&external), &hash, &comment.id)?;
            tasks::insert_activity(
                &tx,
                &Actor::System,
                "comment.created",
                "task",
                task.id.as_str(),
                json!({"comment_id":comment.id,"tracker":l.integration_id}),
                now,
            )?;
            comments.push(comment);
        }
        tx.commit()?;
        Ok(TrackerImportResult { task, comments })
    }
}

pub struct TrackerEdit {
    pub id: i64,
    pub link_id: TrackerTaskLinkId,
    pub actor: Actor,
    pub from_status: Option<TaskStatus>,
    pub status_version: i64,
    pub comment_id: Option<CommentId>,
    pub requires_approval: bool,
}

fn revoke_writes(tx: &rusqlite::Transaction<'_>, id: &TrackerIntegrationId) -> Result<()> {
    tx.execute(
        "DELETE FROM tracker_outbox WHERE link_id IN (SELECT id FROM tracker_task_links WHERE integration_id=?)",
        [id.as_str()],
    )?;
    let now = now_ms();
    tx.execute(
        "UPDATE inbox_items SET done_at=?1,updated_at=?1 WHERE approval_id IN
        (SELECT id FROM approvals WHERE status='pending' AND tracker_link_id IN (SELECT id FROM tracker_task_links WHERE integration_id=?2))",
        params![now, id.as_str()],
    )?;
    tx.execute(
        "UPDATE approvals SET used_at=?1,status='rejected',decided_at=?1,updated_at=?1,decided_by='system',reason='Tracker configuration changed'
        WHERE used_at IS NULL AND status IN ('pending','approved') AND tracker_link_id IN (SELECT id FROM tracker_task_links WHERE integration_id=?2)",
        params![now, id.as_str()],
    )?;
    tx.execute(
        "UPDATE tracker_task_links SET sync_state='synced' WHERE integration_id=? AND sync_state='pending_approval'",
        [id.as_str()],
    )?;
    Ok(())
}

pub(super) fn refresh_tracker_state(conn: &Connection, id: &TrackerTaskLinkId) -> Result<()> {
    conn.execute(
        "UPDATE tracker_task_links SET sync_state=CASE
        WHEN EXISTS(SELECT 1 FROM approvals WHERE tracker_link_id=?1 AND status IN ('pending','approved') AND used_at IS NULL)
        THEN 'pending_approval' WHEN last_error IS NOT NULL THEN 'error' ELSE 'synced' END,updated_at=?2 WHERE id=?1",
        params![id.as_str(), now_ms()],
    )?;
    Ok(())
}

impl CompanyDb {
    pub fn tracker_edits(&self, id: &TrackerIntegrationId) -> Result<Vec<TrackerEdit>> {
        let conn = self.conn();
        Ok(conn
            // Filter before LIMIT so a capped agent cannot starve other actors.
            .prepare(
                "SELECT o.* FROM tracker_outbox o JOIN tracker_task_links l ON l.id=o.link_id
                JOIN tracker_integrations i ON i.id=l.integration_id
                WHERE l.integration_id=?1 AND (
                    (o.requires_approval=0 AND i.sync_mode='auto_sync') OR
                    o.actor NOT IN (SELECT 'agent:' || agent_id FROM approvals
                        WHERE status='pending' AND agent_id IS NOT NULL
                        GROUP BY agent_id HAVING count(*) >= ?2))
                ORDER BY o.id LIMIT 100",
            )?
            .query_map(params![id.as_str(), MAX_PENDING_APPROVALS], |r| {
                Ok(TrackerEdit {
                    id: r.get("id")?,
                    link_id: get_id(r, "link_id")?,
                    actor: get_actor(r, "actor")?,
                    from_status: if r.get::<_, Option<String>>("from_status")?.is_some() {
                        Some(get_enum(r, "from_status")?)
                    } else {
                        None
                    },
                    status_version: r.get("status_version")?,
                    comment_id: get_opt_id(r, "comment_id")?,
                    requires_approval: r.get("requires_approval")?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn discard_tracker_edit(&self, id: i64) -> Result<()> {
        self.conn()
            .execute("DELETE FROM tracker_outbox WHERE id=?", [id])?;
        Ok(())
    }

    pub fn tracker_comment(
        &self,
        task: &TaskId,
        id: &CommentId,
        actor: &Actor,
    ) -> Result<Option<String>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT body FROM task_comments WHERE task_id=? AND id=? AND author=? AND author <> 'system'",
                params![task.as_str(), id.as_str(), actor.to_string()],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn retire_tracker_write(&self, id: &ApprovalId, link: &TrackerTaskLinkId) -> Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        changed(tx.execute(
            "UPDATE approvals SET used_at=? WHERE id=? AND tracker_link_id=? AND status='approved' AND used_at IS NULL",
            params![now_ms(), id.as_str(), link.as_str()],
        )?)?;
        refresh_tracker_state(&tx, link)?;
        tx.commit()?;
        Ok(())
    }

    pub fn queue_tracker_approval(
        &self,
        edit: &TrackerEdit,
        request: &TrackerWriteRequest,
        fingerprint: &str,
    ) -> Result<Option<Approval>> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let now = now_ms();
        let id = ApprovalId::new();
        let details = encode(request)?;
        let link = edit.link_id.as_str();
        let version = edit.from_status.map(|_| edit.status_version);
        let chain: Option<String> = tx
            .query_row(
                "DELETE FROM tracker_outbox WHERE id=? AND link_id=? RETURNING chain_id",
                params![edit.id, link],
                |r| r.get(0),
            )
            .optional()?
            .ok_or_else(|| StoreError::Conflict("tracker record changed or removed".into()))?;
        let duplicate = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM approvals WHERE tracker_link_id=? AND status IN ('pending','approved')
            AND used_at IS NULL AND tracker_fingerprint=? AND tracker_version IS ? AND chain_id IS ?)",
            params![link, fingerprint, version, chain],
            |r| r.get::<_, bool>(0),
        )?;
        if duplicate {
            tx.commit()?;
            return Ok(None);
        }
        if let Some(agent) = request.actor.agent_id() {
            let count: i64 = tx.query_row(
                "SELECT count(*) FROM approvals WHERE agent_id=? AND status='pending'",
                [agent.as_str()],
                |r| r.get(0),
            )?;
            if count >= MAX_PENDING_APPROVALS {
                // An earlier edit in this batch may have taken the last slot.
                // Leave this intent queued until a decision frees capacity.
                tx.rollback()?;
                return Ok(None);
            }
        }
        let title = format!(
            "Write to {} · {}",
            request.integration_name, request.external_key
        );
        let handoff = chain
            .as_deref()
            .map(|chain| {
                let to = format!("{} · {}", request.integration_name, request.external_key);
                encode(&super::guard::tracker_request(&tx, chain, to)?)
            })
            .transpose()?;
        tx.execute(
            "INSERT INTO approvals(id,kind,title,details,agent_id,task_id,status,tracker_link_id,tracker_version,created_at,updated_at,tracker_fingerprint,chain_id,handoff)
            VALUES(?1,?2,?3,?4,?5,?6,'pending',?7,?8,?9,?9,?10,?11,?12)",
            params![
                id.as_str(),
                TRACKER_WRITE_KIND,
                title,
                details,
                request.actor.agent_id().map(AgentId::as_str),
                request.task_id.as_str(),
                link,
                version,
                now,
                fingerprint,
                chain,
                handoff
            ],
        )?;
        let approval = tx.query_row(
            "SELECT * FROM approvals WHERE id=?",
            [id.as_str()],
            approval_from_row,
        )?;
        inbox::record_approval_inbox(&tx, &approval, now)?;
        refresh_tracker_state(&tx, &edit.link_id)?;
        tasks::insert_activity(
            &tx,
            &request.actor,
            "tracker.write_requested",
            "task",
            request.task_id.as_str(),
            json!({"link_id":link,"approval_id":id}),
            now,
        )?;
        tx.commit()?;
        Ok(Some(approval))
    }

    pub fn approved_tracker_write(
        &self,
        id: &ApprovalId,
    ) -> Result<(TrackerTaskLinkId, Option<i64>, TrackerWriteRequest)> {
        Ok(self.conn().query_row(
            "SELECT tracker_link_id,tracker_version,details FROM approvals
            WHERE id=? AND kind='tracker_write' AND tracker_link_id IS NOT NULL AND status='approved' AND used_at IS NULL",
            [id.as_str()],
            |r| {
                Ok((
                    get_id(r, "tracker_link_id")?,
                    r.get("tracker_version")?,
                    serde_json::from_str(&r.get::<_, String>("details")?)
                        .map_err(|_| bad_value("details", "invalid tracker request"))?,
                ))
            },
        )?)
    }

    /// Claim before sending. An interrupted write is ambiguous and must never retry silently.
    pub fn claim_tracker_write(
        &self,
        id: &TrackerTaskLinkId,
        edit: Option<&TrackerEdit>,
        approval: Option<&ApprovalId>,
        status_version: Option<i64>,
        revision: i64,
        comment: Option<(&CommentId, &str)>,
    ) -> Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let now = now_ms();
        match (edit, approval) {
            (Some(edit), None) => changed(tx.execute(
                "DELETE FROM tracker_outbox WHERE id=? AND link_id=? AND requires_approval=0 AND EXISTS
                (SELECT 1 FROM tracker_task_links l JOIN tracker_integrations i ON i.id=l.integration_id WHERE l.id=tracker_outbox.link_id AND i.sync_mode='auto_sync')",
                params![edit.id, id.as_str()],
            )?)?,
            (None, Some(approval)) => {
                if let Some(words) = super::guard::refusal(&tx, approval, None)? {
                    return Err(StoreError::Conflict(words));
                }
                changed(tx.execute(
                    "UPDATE approvals SET used_at=? WHERE id=? AND tracker_link_id=? AND status='approved'
                    AND kind='tracker_write' AND used_at IS NULL",
                    params![now, approval.as_str(), id.as_str()],
                )?)?
            }
            _ => return Err(StoreError::Invalid("missing tracker authorization".into())),
        }
        let unknown = match (status_version, comment) {
            (None, Some((source, hash))) => {
                if echo(&tx, id, None, hash)? {
                    return Err(StoreError::Conflict(
                        "tracker comment already claimed".into(),
                    ));
                }
                insert_echo(&tx, id, None, hash, source)?;
                UNCONFIRMED_COMMENT
            }
            (Some(_), None) => "Tracker write outcome unknown",
            _ => return Err(StoreError::Invalid("invalid tracker write".into())),
        };
        changed(tx.execute(
            "UPDATE tracker_task_links SET sync_state='error',last_error=?5,updated_at=?1
            WHERE id=?2 AND EXISTS(SELECT 1 FROM tasks WHERE id=task_id AND kind='work' AND (?3 IS NULL OR status_version=?3))
            AND EXISTS(SELECT 1 FROM tracker_integrations i JOIN tracker_mappings m ON i.id=m.integration_id
                WHERE i.id=tracker_task_links.integration_id AND i.updated_at=?4
                AND m.external_container_id=tracker_task_links.external_container_id
                AND CASE WHEN ?3 IS NULL THEN i.push_comments_enabled ELSE i.push_status_enabled END=1)",
            params![now, id.as_str(), status_version, revision, unknown],
        )?)?;
        tx.commit()?;
        Ok(())
    }

    pub fn finish_tracker_write(
        &self,
        id: &TrackerTaskLinkId,
        request: &TrackerWriteRequest,
        hash: &str,
        approval: Option<&ApprovalId>,
        receipt: std::result::Result<Option<&str>, &str>,
        external_updated_at: Option<i64>,
    ) -> Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let now = now_ms();
        let action = match receipt {
            Ok(external) => {
                let (status, comment) = match &request.action {
                    TrackerWriteAction::UpdateStatus {
                        external_state_id, ..
                    } => (Some(external_state_id.as_str()), None),
                    TrackerWriteAction::PostComment { comment_id, .. } => {
                        changed(tx.execute(
                            "UPDATE tracker_comment_echoes SET external_comment_id=?1
                             WHERE link_id=?2 AND content_hash=?3 AND source_comment_id=?4 AND external_comment_id IS NULL",
                            params![external,id.as_str(),hash,comment_id.as_str()],
                        )?)?;
                        (None, Some(comment_id.as_str()))
                    }
                };
                changed(tx.execute(
                    "UPDATE tracker_task_links SET last_outbound_hash=coalesce(?2,last_outbound_hash),last_pushed_at=?3,last_synced_at=?3,
                    last_pushed_status=coalesce(?4,last_pushed_status),last_pushed_comment_id=coalesce(?5,last_pushed_comment_id),
                    external_updated_at=max(external_updated_at,coalesce(?6,external_updated_at)),
                    last_error=NULL WHERE id=?1",
                    params![id.as_str(), status.map(|_| hash), now, status, comment, external_updated_at],
                )?)?;
                refresh_tracker_state(&tx, id)?;
                "tracker.write_sent"
            }
            Err(error) => {
                let error = match request.action {
                    TrackerWriteAction::PostComment { .. } => UNCONFIRMED_COMMENT,
                    TrackerWriteAction::UpdateStatus { .. } => error,
                };
                changed(tx.execute(
                    "UPDATE tracker_task_links SET sync_state='error',last_error=?,updated_at=? WHERE id=?",
                    params![error, now, id.as_str()],
                )?)?;
                "tracker.write_failed"
            }
        };
        if receipt.is_err() {
            tx.execute("UPDATE tracker_integrations SET last_sync_status='error',last_error='Tracker write failed' WHERE id=?",[request.integration_id.as_str()])?;
        }
        tasks::insert_activity(
            &tx,
            &request.actor,
            action,
            "task",
            request.task_id.as_str(),
            json!({"link_id":id,"approval_id":approval}),
            now,
        )?;
        tx.commit()?;
        Ok(())
    }
}
