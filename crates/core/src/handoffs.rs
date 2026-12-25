//! Bots that ask each other for work (`plan/51` §5 and appendix D, API level 78).
//!
//! One hand-off is one bot asking one other bot once. It is named `<id>:<generation>`, where the
//! generation is the try. Before the owner said yes there is no task, and the name is the same.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::attachments::Attachment;
use crate::bot_chats::{BotRun, BotTask, BotWait, WorkStep};
use crate::governance::Approval;
use crate::ids::*;
use crate::inbox::InboxItemKind;

/// The kind of an approval that asks whether one bot may ask another. Only `handoffs.decide`
/// answers it: `approvals.decide` refuses it with words.
pub const ASK_BOT_KIND: &str = "ask_bot";

/// How many bots one run may ask, those the owner is still asked about included.
pub const MAX_ASKS_PER_RUN: usize = 4;
/// How many bots deep a request may go, the first bot included.
pub const MAX_BOTS_DEEP: usize = 3;

/// Whom an agent may ask without the owner's yes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum HandoffMode {
    /// Nobody, and the pairs do not count either.
    Off,
    /// The agents below it and in its own team.
    #[default]
    Team,
    /// Every agent of the company but those that work on their own, and those that run the owner's
    /// own script or web service.
    Company,
}

/// What the bot that asked wants back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum HandoffReply {
    #[default]
    Result,
    Advice,
    /// Only a line in the chat. The bot that asked is not woken.
    None,
}

/// One agent that may always ask one other for work, in this direction.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct HandoffPair {
    pub from_id: AgentId,
    pub to_id: AgentId,
}

/// `handoffs.settings`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct HandoffSettings {
    pub mode: HandoffMode,
    /// **Pause all**: nothing new is asked, and results wait. Work under way goes on.
    pub paused: bool,
    /// The oldest first.
    pub pairs: Vec<HandoffPair>,
    /// Goes up with every change. Send it back with one.
    pub revision: i64,
    /// Results that wait because it is paused.
    pub held: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct HandoffsSettingsParams {
    pub company_id: CompanyId,
}

/// Changes what is given. An older `expected_revision` is a conflict, and nothing changes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, optional_fields)]
pub struct HandoffsConfigureParams {
    pub company_id: CompanyId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<HandoffMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paused: Option<bool>,
    pub expected_revision: i64,
}

/// Removes a pair. Work that was started goes on. A pair that is gone already changes nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct HandoffsRevokeParams {
    pub company_id: CompanyId,
    pub from_id: AgentId,
    pub to_id: AgentId,
    pub expected_revision: i64,
}

/// The owner's answer to whether one bot may ask another.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum AskDecision {
    Once,
    /// This bot may always ask that one for work. It never allows an action outside.
    Always,
    No,
}

/// The same answer again changes nothing and is no error. Another one is a conflict.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct HandoffsDecideParams {
    pub company_id: CompanyId,
    pub approval_id: ApprovalId,
    pub decision: AskDecision,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct HandoffsDecideResult {
    pub approval: Approval,
    pub handoff: BotAsk,
}

/// `handoffs.get` and `handoffs.stop`. `handoff_id` is `BotAsk.id`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct HandoffParams {
    pub company_id: CompanyId,
    pub handoff_id: String,
}

/// What an approval of kind `ask_bot` asks about, as it was when it was asked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, optional_fields)]
pub struct AskRequest {
    /// For `handoffs.get`.
    pub handoff_id: String,
    /// The bot that would be asked. `Approval.agent_id` is the one that asks.
    pub bot_id: AgentId,
    pub bot_name: String,
    /// Every word it would get.
    pub brief: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub done_when: Option<String>,
    pub reply: HandoffReply,
    /// The files that go with it, with everything that is sent of them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(as = "Option<Vec<AskFile>>")]
    pub files: Vec<AskFile>,
    /// Why the owner is asked.
    pub because: AskBecause,
    /// `false`: it is asked about every time, so there is no **Always allow**.
    pub can_always: bool,
    /// The owner's answer. Left out while it waits, and when it was closed without one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<AskDecision>,
}

/// A file or a link one bot wants to send to another.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, optional_fields)]
pub struct AskFile {
    pub kind: crate::AttachmentKind,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caption: Option<String>,
    /// The address of a link.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

/// Whether `c`, coming after `last`, would hide words or turn them around, so that the owner does
/// not see what is sent.
pub fn is_hidden_char(last: Option<char>, c: char) -> bool {
    // The sign for a coloured emoji (U+FE0F) goes before a joiner.
    let joins = |c: char| {
        matches!(c, '\u{200C}' | '\u{200D}' | '\u{FE00}'..='\u{FE0E}') || c.is_whitespace()
    };
    (c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
        || matches!(c, '\u{00AD}' | '\u{034F}' | '\u{061C}' | '\u{115F}' | '\u{1160}'
            | '\u{17B4}' | '\u{17B5}' | '\u{180B}'..='\u{180F}' | '\u{200B}'
            | '\u{200E}' | '\u{200F}' | '\u{2028}'..='\u{202E}' | '\u{2060}'..='\u{206F}'
            | '\u{3164}' | '\u{FEFF}' | '\u{FFA0}' | '\u{FFF9}'..='\u{FFFB}'
            | '\u{E0000}'..='\u{E0FFF}')
        // Emoji, Persian and Indic words are written with these, one at a time. Several in a row
        // can only hide something.
        || (matches!(c, '\u{200C}' | '\u{200D}' | '\u{FE00}'..='\u{FE0F}')
            && last.is_none_or(joins))
}

/// The first such character of a text.
pub fn first_hidden_char(text: &str) -> Option<char> {
    let mut last = None;
    text.chars().find(|c| is_hidden_char(last.replace(*c), *c))
}

/// Why the owner is asked whether one bot may ask another.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum AskBecause {
    /// It is not in the team of the bot that asks, nor below it.
    OtherTeam,
    /// One of the two works on its own.
    OnItsOwn,
    /// It runs the owner's own script or web service, and zerohead does not see what that does.
    Program,
    /// The bot that asks has low trust, so the owner reads its words every time.
    LowTrust,
}

/// How a hand-off stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum HandoffState {
    /// The owner is asked whether it may be sent.
    Asking,
    /// It starts by itself. `wait` says what is in the way.
    Waiting,
    Working,
    /// The owner is asked something in the work. `needs` says what.
    Needs,
    /// Money, usage or the limit of one message. `wait` says which.
    Held,
    /// The bot that was asked put its work up for review.
    Review,
    Done,
    Failed,
    Stopped,
    /// The owner said no.
    Refused,
    /// The bot that was asked was archived before it ended.
    Archived,
    Deleted,
}

impl HandoffState {
    pub fn is_over(self) -> bool {
        matches!(
            self,
            Self::Done
                | Self::Failed
                | Self::Stopped
                | Self::Refused
                | Self::Archived
                | Self::Deleted
        )
    }
}

/// What the owner is asked in the work. It is the same request as in **Needs you**.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, optional_fields)]
pub struct HandoffNeed {
    pub kind: InboxItemKind,
    pub item_id: InboxItemId,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_id: Option<ApprovalId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<TaskId>,
}

/// One bot that asked another one for something: a line in the chat.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, optional_fields)]
pub struct BotAsk {
    /// Names this try of it.
    pub id: String,
    pub asked_by: AgentId,
    /// The bot that was asked.
    pub bot: AgentId,
    /// The first line of the brief, shortened.
    pub what: String,
    pub reply: HandoffReply,
    pub state: HandoffState,
    /// The task it became. Left out until it was sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<BotTask>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait: Option<BotWait>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub needs: Option<HandoffNeed>,
    /// The question whether it may be sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_id: Option<ApprovalId>,
    /// It is over, and its result waits because the owner paused bots that ask each other.
    pub result_held: bool,
    /// The run that is going, and what it does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<WorkStep>,
    pub sent_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<i64>,
    /// The run that failed, with why.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed: Option<BotRun>,
    /// So far, estimates included. With `unpriced` some of it has no known price: say so, and never
    /// show $0.
    pub cost_e7: i64,
    pub unpriced: bool,
    /// Some of `cost_e7` is zerohead's estimate.
    pub estimated: bool,
    /// The bot that stopped it. Left out when the owner did, or zerohead with something above it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stopped_by: Option<AgentId>,
    /// A day went by without an end.
    pub late: bool,
    /// Its task was opened again after its result had gone back.
    pub reopened: bool,
}

/// What a request comes from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case", tag = "is")]
#[ts(export)]
pub enum HandoffFrom {
    Owner,
    Bot {
        agent_id: AgentId,
    },
    Routine {
        title: String,
    },
    Trigger {
        title: String,
    },
    /// A check-in, or something from before zerohead kept it.
    Other,
}

/// One step on the way to a request, from the start down to the bot that asked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, optional_fields)]
pub struct HandoffAbove {
    pub by: HandoffFrom,
    pub bot: AgentId,
    /// The chat or the task it was said in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<BotTask>,
    /// The hand-off of this step, when one bot asked the other.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handoff_id: Option<String>,
}

/// Everything about one hand-off, for **Open**.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, optional_fields)]
pub struct HandoffView {
    pub handoff: BotAsk,
    /// The exact words that were sent.
    pub brief: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub done_when: Option<String>,
    pub files: Vec<Attachment>,
    pub above: Vec<HandoffAbove>,
    /// The runs of this try, the oldest first. `runs.get` and `runs.log` have the rest.
    pub runs: Vec<BotRun>,
    /// The bots its work asked in turn, the oldest first.
    pub asked: Vec<BotAsk>,
    /// What came back, in full, as Markdown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct HandoffResult {
    pub handoff: BotAsk,
}
