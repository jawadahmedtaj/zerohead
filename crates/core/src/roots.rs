//! Owner controls for all the runs that follow from one start.
use crate::{CompanyId, RootId, TaskId};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

pub const AUTOMATION_CHANGE_KIND: &str = "automation_change";

macro_rules! kinds {
    ($name:ident { $($variant:ident),+ }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
        #[serde(rename_all="snake_case")]
        #[ts(export)]
        pub enum $name { $($variant),+ }
    };
}
kinds!(RootKind {
    OwnerMessage,
    OwnerTask,
    OwnerInstruction,
    Routine,
    Trigger,
    Heartbeat,
    Legacy
});
kinds!(Origin {
    Owner,
    Occurrence,
    Intro,
    Assignment,
    Comment,
    Report,
    Approval,
    Unblocked,
    ChildrenDone,
    Manual,
    Schedule,
    Reopened,
    Retry,
    Fallback,
    Summary,
    StartWork,
    AskBot,
    Delivery,
    StartThread,
    ThreadSend,
    StartingSummary,
    Release,
    Legacy
});
kinds!(Purpose {
    Work,
    Chat,
    Summary
});
kinds!(RateClass {
    OwnerMessage,
    Automatic
});
kinds!(Lane { Work, Talk });

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, optional_fields)]
pub struct RootView {
    pub id: RootId,
    pub kind: RootKind,
    pub used: i64,
    pub allowed: i64,
    pub bounded: bool,
    pub held: bool,
    pub revision: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub return_task_id: Option<TaskId>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct RootsGetParams {
    pub company_id: CompanyId,
    pub root_id: RootId,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct RootsContinueParams {
    pub company_id: CompanyId,
    pub root_id: RootId,
    pub expected_revision: i64,
    pub request_id: String,
}
