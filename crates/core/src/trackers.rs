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

impl TrackerIntegration {
    pub fn enabled(&self) -> bool {
        self.pull_enabled || self.push_status_enabled || self.push_comments_enabled
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TrackerWorkspaceInfo {
    pub id: String,
    pub name: String,
    pub viewer_label: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TrackerTargetState {
    pub id: String,
    pub name: String,
    pub state_type: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TrackerContainer {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub workspace_id: String,
    pub states: Vec<TrackerTargetState>,
    // Workspace, space and optional folder for a ClickUp list.
    pub parents: Vec<TrackerParent>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TrackerParent {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TrackerSyncReport {
    pub pulled_created: u32,
    pub pulled_updated: u32,
    pub pushed_count: u32,
    pub queued_approvals: u32,
    pub skipped_echoes: u32,
    pub synced_at: i64,
    pub error: Option<String>,
}

#[derive(Deserialize, TS)]
#[ts(export)]
#[serde(deny_unknown_fields)]
pub struct TrackerParams {
    pub company_id: CompanyId,
    pub integration_id: TrackerIntegrationId,
}

#[derive(Deserialize, TS)]
#[ts(export, optional_fields)]
pub struct TrackerMappingInput {
    pub external_container_id: String,
    pub external_container_name: String,
    pub external_container_kind: String,
    pub project_id: Option<ProjectId>,
    pub assignee_agent_id: Option<AgentId>,
    pub assignee_team_id: Option<TeamId>,
    pub default_priority: Option<TaskPriority>,
    pub status_map_override: Option<Vec<TrackerStatusMapping>>,
}

#[derive(Deserialize, TS)]
#[ts(export, optional_fields)]
pub struct TrackerSettingsInput {
    pub name: Option<String>,
    pub enabled: Option<bool>,
    pub sync_mode: Option<TrackerSyncMode>,
    pub poll_interval_s: Option<u32>,
    pub pull_enabled: Option<bool>,
    pub push_status_enabled: Option<bool>,
    pub push_comments_enabled: Option<bool>,
    pub status_map: Option<Vec<TrackerStatusMapping>>,
    pub webhook_enabled: Option<bool>,
    pub webhook_secret: Option<String>,
    pub mappings: Option<Vec<TrackerMappingInput>>,
}

#[derive(Deserialize, TS)]
#[ts(export)]
pub struct TrackersCreateParams {
    pub company_id: CompanyId,
    pub kind: TrackerKind,
    pub auth_kind: TrackerAuthKind,
    pub credential: String,
    #[serde(flatten)]
    #[ts(flatten)]
    pub settings: TrackerSettingsInput,
}

#[derive(Deserialize, TS)]
#[ts(export, optional_fields)]
pub struct TrackersUpdateParams {
    pub company_id: CompanyId,
    pub integration_id: TrackerIntegrationId,
    pub credential: Option<String>,
    pub auth_kind: Option<TrackerAuthKind>,
    pub rotate_webhook_token: Option<bool>,
    #[serde(flatten)]
    #[ts(flatten)]
    pub settings: TrackerSettingsInput,
}

#[derive(Deserialize, TS)]
#[ts(export, optional_fields)]
#[serde(deny_unknown_fields)]
pub struct TrackersTestParams {
    pub company_id: CompanyId,
    pub integration_id: Option<TrackerIntegrationId>,
    pub kind: Option<TrackerKind>,
    pub auth_kind: Option<TrackerAuthKind>,
    pub credential: Option<String>,
}

#[derive(Deserialize, TS)]
#[ts(export, optional_fields)]
pub struct TrackerLinksParams {
    pub company_id: CompanyId,
    pub task_ids: Option<Vec<TaskId>>,
}

#[derive(Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TrackerLinksResult {
    pub links: std::collections::BTreeMap<TaskId, Vec<TaskTrackerLinkSummary>>,
}

#[derive(Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TrackerView {
    pub integration: TrackerIntegration,
    pub enabled: bool,
    pub linked_task_count: u32,
    pub pending_task_count: u32,
    pub failed_task_count: u32,
    // Last completed pass on this server. Persisted timestamps and errors live on the integration.
    pub last_report: Option<TrackerSyncReport>,
    pub mappings: Vec<TrackerMapping>,
    // Masked on reads. Only local setup and rotation include a usable path.
    pub webhook_path: Option<String>,
}

#[derive(Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TrackersListResult {
    pub integrations: Vec<TrackerView>,
}
