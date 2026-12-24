//! A bot's own files, `soul.md` and `memory.md` (`plan/51` §6, API level 72).

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::ids::*;

/// Which of the two memories a bot can use: its own, or the company's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum MemoryPlace {
    Mine,
    Company,
}

/// How a bot's file compares with the approved text, which is the only text runs use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum BotFileState {
    /// The file holds the approved text.
    Saved,
    /// The approved text is not in the file yet. It is written the next time zerohead can.
    Waiting,
    /// The file was changed outside zerohead, or was there before zerohead wrote it. The owner
    /// decides, and nothing changes until then.
    Changed,
    /// The file was deleted outside zerohead. The owner decides.
    Deleted,
    /// Something that is not readable text is at the file's place. The owner decides.
    Unusable,
    /// The approved text is over 256 KiB. It is used as it is, and no file is written.
    TooLarge,
    /// The bot's folder cannot be opened. The approved text is still used.
    Unavailable,
}

/// A change a bot suggests to one of its files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, optional_fields)]
pub struct BotFileProposal {
    pub review_id: BotFileReviewId,
    pub text: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, optional_fields)]
pub struct BotFileInfo {
    /// `soul.md` or `memory.md`.
    pub path: String,
    /// The text runs use.
    pub approved: String,
    pub state: BotFileState,
    /// Stands for exactly what is on the computer now. Send it back with a decision.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_hash: Option<String>,
    /// What the file holds, when that differs from `approved` and is text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed: Option<String>,
    /// From `approved` to `observed`, as a unified diff.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff: Option<String>,
    /// `observed` or `diff` was too long to send.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(as = "Option<bool>")]
    pub shortened: bool,
    /// The open question about the file on the computer, answered with `use` or `restore`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_id: Option<BotFileReviewId>,
    /// The bot's open suggestion, answered with `use` or `ignore`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposal: Option<BotFileProposal>,
    /// Over 8,000 characters. A warning only, nothing is cut.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(as = "Option<bool>")]
    pub long: bool,
    /// Files beside it whose names only look the same. They are never read.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(as = "Option<Vec<String>>")]
    pub lookalikes: Vec<String>,
    /// Why the file is not saved, in plain words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

/// The answer of every `bot_files.*` method.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BotFilesView {
    pub agent_id: AgentId,
    /// Goes up with every change of an approved text or of the company access.
    pub revision: i64,
    /// Whether the owner lets this bot read company memory while it works on its own. A bot in a
    /// team reads and writes company memory whatever this says.
    pub company_read: bool,
    pub files: Vec<BotFileInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BotFilesGetParams {
    pub company_id: CompanyId,
    pub agent_id: AgentId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum BotFileDecision {
    /// Approve the text of the file, or the bot's suggestion.
    Use,
    /// Write the approved text back over the file.
    Restore,
    /// Drop the bot's suggestion.
    Ignore,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, optional_fields)]
pub struct BotFilesResolveParams {
    pub company_id: CompanyId,
    pub agent_id: AgentId,
    pub review_id: BotFileReviewId,
    /// The `revision` the owner was shown. Another one is a conflict: show the files again.
    pub expected_revision: i64,
    /// The `observed_hash` the owner was shown. Left out for a suggestion and a deleted file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_hash: Option<String>,
    pub decision: BotFileDecision,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BotFilesSetAccessParams {
    pub company_id: CompanyId,
    pub agent_id: AgentId,
    pub company_read: bool,
    pub expected_revision: i64,
}
