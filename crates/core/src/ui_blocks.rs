//! Bounded, declarative data for the built-in card renderers. There is no executable content.
use crate::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use ts_rs::TS;

pub const MAX_UI_BLOCKS: usize = 4;
pub const UI_BLOCK_BYTES: usize = 32768;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum UiBlockStatus {
    Active,
    Resolved,
    Dismissed,
    Expired,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum UiBlockKind {
    DecisionCard,
    ActionProposal,
    EntitySnapshot,
    MetricTable,
    ChecklistCard,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case", tag = "kind", deny_unknown_fields)]
#[ts(export)]
pub enum UiBlockPayload {
    DecisionCard {
        title: String,
        summary: Option<String>,
        fields: Vec<DecisionField>,
        submit_label: Option<String>,
    },
    ActionProposal {
        title: String,
        rationale: Option<String>,
        operations: Vec<ProposedAction>,
        #[serde(default)]
        impact_notes: Vec<String>,
    },
    EntitySnapshot {
        title: Option<String>,
        refs: Vec<EntityRef>,
    },
    MetricTable {
        title: String,
        columns: Vec<String>,
        rows: Vec<Vec<String>>,
        footnote: Option<String>,
    },
    ChecklistCard {
        title: String,
        items: Vec<ChecklistItem>,
        #[serde(default)]
        interactive: bool,
    },
}

impl UiBlockPayload {
    pub fn kind(&self) -> UiBlockKind {
        match self {
            Self::DecisionCard { .. } => UiBlockKind::DecisionCard,
            Self::ActionProposal { .. } => UiBlockKind::ActionProposal,
            Self::EntitySnapshot { .. } => UiBlockKind::EntitySnapshot,
            Self::MetricTable { .. } => UiBlockKind::MetricTable,
            Self::ChecklistCard { .. } => UiBlockKind::ChecklistCard,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case", tag = "input", deny_unknown_fields)]
#[ts(export)]
pub enum DecisionField {
    SingleChoice {
        key: String,
        label: String,
        options: Vec<ChoiceOption>,
        default_value: Option<String>,
        #[serde(default)]
        required: bool,
    },
    MultiChoice {
        key: String,
        label: String,
        options: Vec<ChoiceOption>,
        #[serde(default)]
        required: bool,
    },
    Text {
        key: String,
        label: String,
        placeholder: Option<String>,
        #[serde(default)]
        multiline: bool,
        max_len: Option<u32>,
        #[serde(default)]
        required: bool,
    },
    Toggle {
        key: String,
        label: String,
        #[serde(default)]
        default_value: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ChoiceOption {
    pub value: String,
    pub label: String,
    pub hint: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ChecklistItem {
    pub label: String,
    #[serde(default)]
    pub checked: bool,
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case", tag = "kind", deny_unknown_fields)]
#[ts(export)]
pub enum EntityRef {
    Task { id: TaskId },
    Agent { id: AgentId },
    Team { id: TeamId },
    Routine { id: RoutineId },
    Connector { id: ConnectorId },
    Budget { id: BudgetId },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum CompanyPolicyField {
    AgentsEditOwnInstructions,
    GranularConnectorAccess,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export, optional_fields)]
pub struct ProposedAgentPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instructions: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<EffortLevel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team_id: Option<TeamId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paused: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case", tag = "op", deny_unknown_fields)]
#[ts(export)]
pub enum ProposedAction {
    SaveLens {
        title: String,
        description: Option<String>,
        sections: Vec<LensSection>,
    },
    CreateTeam {
        name: String,
        parent_team_id: Option<TeamId>,
        manager_agent_id: Option<AgentId>,
    },
    CreateAgent {
        name: String,
        role: String,
        adapter: AdapterKind,
        model: Option<String>,
        effort: Option<EffortLevel>,
        manager_agent_id: Option<AgentId>,
        team_id: Option<TeamId>,
        instructions: String,
        #[serde(default)]
        paused: bool,
    },
    UpdateAgent {
        agent_id: AgentId,
        patch: ProposedAgentPatch,
    },
    CreateTask {
        title: String,
        description: Option<String>,
        assignee_agent_id: Option<AgentId>,
        assignee_team_id: Option<TeamId>,
        project_id: Option<ProjectId>,
        priority: Option<TaskPriority>,
    },
    UpdateTask {
        task_id: TaskId,
        status: Option<TaskStatus>,
        assignee_agent_id: Option<AgentId>,
        assignee_team_id: Option<TeamId>,
    },
    CreateRoutine {
        name: String,
        schedule: RoutineSchedule,
        prompt: String,
        assignee_agent_id: AgentId,
        notify: Option<RoutineNotify>,
    },
    ToggleRoutine {
        routine_id: RoutineId,
        paused: bool,
    },
    SetBudget {
        scope: BudgetScope,
        target_id: Option<String>,
        monthly_limit_cents: i64,
    },
    ToggleConnectorTool {
        connector_id: ConnectorId,
        tool_name: String,
        disabled: bool,
    },
    UpdateCompanyPolicy {
        field: CompanyPolicyField,
        enabled: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(untagged)]
#[ts(export)]
pub enum DecisionAnswer {
    Text(String),
    Choices(Vec<String>),
    Toggle(bool),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(transparent)]
#[ts(export)]
pub struct DecisionAnswers(pub BTreeMap<String, DecisionAnswer>);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum ProposedActionStepStatus {
    Succeeded,
    Failed,
    Skipped,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ProposedActionStepResult {
    pub index: u32,
    pub status: ProposedActionStepStatus,
    pub entity: Option<EntityRef>,
    pub approval_id: Option<ApprovalId>,
    pub message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ActionProposalExecutionResult {
    pub steps: Vec<ProposedActionStepResult>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case", tag = "action", deny_unknown_fields)]
#[ts(export)]
pub enum UiBlockResolution {
    Submit {
        answers: DecisionAnswers,
    },
    Apply {
        result: ActionProposalExecutionResult,
    },
    Dismiss,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct UiBlockDriftEntry {
    pub entity: String,
    pub missing: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct UiBlockDriftSummary {
    pub entries: Vec<UiBlockDriftEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct UiBlockRecord {
    pub id: UiBlockId,
    pub company_id: CompanyId,
    pub run_id: RunId,
    pub task_id: Option<TaskId>,
    pub comment_id: Option<CommentId>,
    pub assistant_thread_id: Option<TaskId>,
    pub assistant_message_id: Option<CommentId>,
    pub agent_id: AgentId,
    pub inbox_item_id: Option<InboxItemId>,
    pub state_hash: Option<String>,
    pub kind: UiBlockKind,
    pub status: UiBlockStatus,
    pub payload: UiBlockPayload,
    pub resolution: Option<UiBlockResolution>,
    pub created_at: i64,
    pub resolved_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct StandaloneChatUiBlockRecord {
    pub id: UiBlockId,
    pub chat_id: StandaloneChatId,
    pub turn_id: StandaloneChatMessageId,
    pub kind: UiBlockKind,
    pub status: UiBlockStatus,
    pub payload: UiBlockPayload,
    pub resolution: Option<UiBlockResolution>,
    pub created_at: i64,
    pub resolved_at: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum UiBlockAction {
    Submit,
    Apply,
    Dismiss,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum StandaloneChatUiBlockAction {
    Submit,
    Dismiss,
    ToggleCheck,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export, optional_fields)]
pub struct UiBlocksListParams {
    pub company_id: CompanyId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<TaskId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assistant_thread_id: Option<TaskId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<UiBlockStatus>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export, optional_fields)]
pub struct UiBlocksResolveParams {
    pub company_id: CompanyId,
    pub block_id: UiBlockId,
    pub action: UiBlockAction,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answers: Option<DecisionAnswers>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_op_indices: Option<Vec<u32>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub force_on_drift: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct UiBlocksResolveResult {
    pub block: UiBlockRecord,
    pub drifted: bool,
    pub drift: Option<UiBlockDriftSummary>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct UiBlocksToggleCheckParams {
    pub company_id: CompanyId,
    pub block_id: UiBlockId,
    pub item_index: u32,
    pub checked: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct StandaloneChatUiBlocksParams {
    pub chat_id: StandaloneChatId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export, optional_fields)]
pub struct StandaloneChatResolveUiBlockParams {
    pub chat_id: StandaloneChatId,
    pub block_id: UiBlockId,
    pub action: StandaloneChatUiBlockAction,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answers: Option<DecisionAnswers>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_index: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked: Option<bool>,
}
