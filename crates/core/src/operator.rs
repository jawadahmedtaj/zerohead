//! Private, connection-scoped operator conversations.
use crate::*;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(default, deny_unknown_fields)]
#[ts(export)]
pub struct OperatorConfig {
    pub enabled: bool,
    pub adapter: Option<AdapterKind>,
    pub model: Option<String>,
    pub effort: Option<EffortLevel>,
    pub max_turns_per_hour: u32,
}
impl Default for OperatorConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            adapter: None,
            model: None,
            effort: None,
            max_turns_per_hour: 30,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export, optional_fields)]
pub struct OperatorAdapterInfo {
    pub adapter: AdapterKind,
    pub eligible: bool,
    pub reason: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export, optional_fields)]
pub struct OperatorConfigView {
    pub config: OperatorConfig,
    pub adapters: Vec<OperatorAdapterInfo>,
    pub turns_last_hour: u32,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export, optional_fields)]
pub struct OperatorAskParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub company_id: Option<CompanyId>,
    pub prompt: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export, optional_fields)]
pub struct OperatorAskResult {
    pub session_id: String,
    pub turn_id: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export, optional_fields)]
pub struct OperatorCancelParams {
    pub session_id: String,
    pub turn_id: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export, optional_fields)]
pub struct OperatorApplyPlanParams {
    pub company_id: CompanyId,
    pub plan_id: UiBlockId,
    pub selected_op_indices: Vec<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub force_on_drift: Option<bool>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export, optional_fields)]
pub struct OperatorPromoteParams {
    /// Level 76. Return a thread with the lead bot. Omit for old Chat.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(as = "Option<bool>")]
    pub with_bot: bool,
    pub session_id: String,
    pub company_id: CompanyId,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export, optional_fields)]
pub struct OperatorDeltaEvent {
    pub session_id: String,
    pub turn_id: String,
    pub company_id: CompanyId,
    pub text: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export, optional_fields)]
pub struct OperatorCompletedEvent {
    pub session_id: String,
    pub turn_id: String,
    pub company_id: CompanyId,
    pub text: String,
    pub blocks: Vec<UiBlockRecord>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export, optional_fields)]
pub struct OperatorFailedEvent {
    pub session_id: String,
    pub turn_id: String,
    pub company_id: CompanyId,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(untagged)]
#[ts(export)]
pub enum OperatorPromoteResult {
    Thread(Box<BotChatResult>),
    Legacy(StandaloneChatSummary),
}
