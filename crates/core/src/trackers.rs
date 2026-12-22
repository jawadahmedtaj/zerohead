//! Public tracker records. Credentials, signing keys, path tokens and cursors stay server-side.
use crate::{TaskPriority, TaskStatus, ids::*};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export)]
pub enum TrackerKind {
    Linear,
    ClickUp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum TrackerAuthKind {
    ApiToken,
    #[serde(rename = "oauth_token")]
    OAuthToken,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum TrackerSyncMode {
    #[default]
    ApprovalRequired,
    AutoSync,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum TrackerSyncStatus {
    Idle,
    Ok,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum TrackerLinkSyncState {
    Synced,
    PendingApproval,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TrackerStatusMapping {
    pub task_status: TaskStatus,
    pub external_state_id: String,
    pub external_state_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub external_state_type: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TrackerIntegration {
    pub id: TrackerIntegrationId,
    pub kind: TrackerKind,
    pub name: String,
    pub auth_kind: TrackerAuthKind,
    pub has_credentials: bool,
    pub has_webhook_secret: bool,
    pub webhook_enabled: bool,
    pub webhook_path_hint: Option<String>,
    pub workspace_id: String,
    pub workspace_name: String,
    #[serde(default)]
    pub sync_mode: TrackerSyncMode,
    pub poll_interval_s: u32,
    pub pull_enabled: bool,
    pub push_status_enabled: bool,
    pub push_comments_enabled: bool,
    pub status_map: Vec<TrackerStatusMapping>,
    pub last_synced_at: Option<i64>,
    pub last_sync_status: TrackerSyncStatus,
    pub last_error: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TrackerMapping {
    pub id: TrackerMappingId,
    pub integration_id: TrackerIntegrationId,
    pub external_container_id: String,
    pub external_container_name: String,
    pub external_container_kind: String,
    pub project_id: Option<ProjectId>,
    pub assignee_agent_id: Option<AgentId>,
    pub assignee_team_id: Option<TeamId>,
    pub default_priority: TaskPriority,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub status_map_override: Option<Vec<TrackerStatusMapping>>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TrackerTaskLink {
    pub id: TrackerTaskLinkId,
    pub integration_id: TrackerIntegrationId,
    pub task_id: TaskId,
    pub external_id: String,
    pub external_key: String,
    pub external_url: String,
    pub external_container_id: String,
    pub external_status: String,
    pub external_updated_at: i64,
    pub last_inbound_hash: Option<String>,
    pub last_outbound_hash: Option<String>,
    pub last_pushed_status: Option<String>,
    pub last_pushed_comment_id: Option<CommentId>,
    pub last_pushed_at: Option<i64>,
    pub sync_state: TrackerLinkSyncState,
    pub last_synced_at: Option<i64>,
    pub last_error: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TaskTrackerLinkSummary {
    pub integration_id: TrackerIntegrationId,
    pub kind: TrackerKind,
    pub integration_name: String,
    pub external_id: String,
    pub external_key: String,
    pub external_url: String,
    pub external_status: String,
    pub sync_state: TrackerLinkSyncState,
    pub last_synced_at: Option<i64>,
    pub last_error: Option<String>,
}
