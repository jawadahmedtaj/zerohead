//! SQLite storage: `instance.sqlite` for the install and one `company.sqlite` per company under
//! `companies/<company-id>/`.
//!
//! Every call is synchronous. Async callers run them on blocking threads.

mod account;
mod attachments;
mod browser;
mod chat;
mod company;
mod composio;
mod connect;
mod db;
pub use db::check_backup_schema;
mod fallback;
mod harness;
mod instance;
mod models;
mod openrouter;
mod operator;
mod personal_skills;
mod push;
mod secret;
mod standalone_chat;
mod telemetry;
mod ui_blocks;
mod update;
mod usage;
mod voice;

pub use account::{
    AccountLast, AccountRow, AccountRowState, HoldChange, NewAccount, ServerIdentity, TrustStep,
};
pub use attachments::{
    MediaLibraryQuery, NewStandaloneChatAttachment, StandaloneLibraryAttachment,
};
pub use chat::{
    CHAT_CALLBACK_RETENTION_MS, CHAT_DELIVERY_RETENTION_MS, CHAT_KEPT_HOOK_LIFETIME_MS,
    CHAT_PAIR_CODE_LIFETIME_MS, CHAT_RATE_LIMIT_WINDOW_MS, ConsumeCallbackOutcome, KeptChatHook,
    NewChatCallback, NewChatDelivery, StoredChatBridge, StoredChatCallback, StoredChatDelivery,
    generate_callback_token, generate_chat_pair_code,
};
pub use company::{
    AboutTask, GivenResult, HandIn, MadeIn, Parts, RESULT_CHARS, RESULTS_GIVEN, TaskCardView,
};
pub use company::{
    Admission, Admitted, BudgetRoom, LaneBlock, MAX_THREADS_AT_ONCE, OwnerLimit, RunLane,
    TALK_LIMIT_MS, WaitingInput,
};
pub use company::{
    AgentNoticeParams, ApprovalRequest, Archived, BudgetPosition, ChangedOccasion, CompanyDb,
    CompanyLibraryRow, ComposioConnectorPatch, ConnectorPatch, Decided, Deleted, EntityCostTotals,
    ExternalRequest, HireDecision, MAX_FEEDBACK_NOTE_CHARS, MAX_OPEN_SKILL_PROPOSALS_PER_AGENT,
    NewAgent, NewCompanyAttachment, NewComposioConnector, NewConnector, NewConnectorCall, NewCost,
    NewEstimate, NewRoutine, NewRunFeedback, NewSkillSource, NewTask, OwnerFlagOutcome,
    OwnerUpload, RecordedProcess, RecordedRuntime, ReportReplyPropagation, ReportUpOutcome,
    RoutineFire, RoutineFired, RoutinePatch, RunAttachmentUsage, RunFilter, RunFinish,
    RunTargetInfo, StoredAttachment, StoredConnector, TaskFilter, TaskPatch, TaskUpdateOutcome,
    TeamsChanged, UpsertTaskWorktree, normalize_agent_projects,
};
pub use company::{
    AskLine, AskOutcome, AskView, AskedBot, AskedFor, HandoffDetail, KeptWork, NewAsk,
};
pub use company::{AskedWork, MAX_OUTSIDE_BYTES, always_asks};
pub use company::{AutomationEdit, Provision, Provisioned, RunCause, RunRoot};
pub use company::{
    Bot, BotChat, BotChatEntry, BotChatHit, BotChatPage, BotChatPlace, BotEntryKind, BotEntryRef,
    BotPatch, ChatCursor, ChatSearch, ChatSend, ContextSource, EndedWork, NewThread, Reconciled,
    SentToChat, Sight, ThreadStart, ThreadsReturn, TitleSource,
};
pub use company::{
    BotFileProblem, BotFileQuestionChange, BotFileReview, BotFileRow, BotReviewSource,
    BotReviewState, BotText,
};
pub use company::{BotView, ChatPageView, ChatView, EntryView};
pub use company::{
    ChatForRun, ChatLine, ChatStart, ChatSummary, OpenWork, RunRefusal, START_MAX_CHARS,
    SUMMARY_MAX_CHARS, SummaryKind, SummaryProblem, SummaryState, SummaryWork, ThreadStatus,
    ThreadView, WINDOW_CHARS, WINDOW_MESSAGES,
};
pub use company::{
    IncomingTriggerEvent, NewTrigger, TRIGGER_EVENTS_KEPT_MS, TRIGGER_NOTES_PER_TASK, TriggerPatch,
    TriggerRecord, TriggerWords,
};
pub use company::{LeftOut, TOOL_ACTION, ToolAnswer};
pub use company::{
    MAX_BRIEF_CHARS, MAX_THREADS_PER_RUN, MAX_WORK_PER_RUN, NewWork, StartedWork, ThreadControl,
    WorkAlert, WorkEnd, WorkView,
};
pub use company::{NewSignIn, StoredSignIn};
pub use company::{StoredTracker, TrackerEdit, TrackerImport, TrackerImportResult};
pub use composio::StoredComposioConfig;
pub use connect::{StoredConnectDevice, UNNAMED_CONNECT_DEVICE};
pub use instance::Store;
pub use models::CachedModelCatalog;
pub use openrouter::StoredOpenRouterConfig;
pub use operator::OperatorUsage;
pub use push::StoredSubscription;
pub use secret::{access_proof, hmac_sha256, new_token};
pub use standalone_chat::{
    ExpectedStandaloneChatCompaction, ExpectedStandaloneChatConfig, NewStandaloneChat,
    StandaloneChatCost, StandaloneChatFinish, StandaloneChatPatch, StoredStandaloneChat,
    derive_standalone_chat_title,
};
pub use telemetry::{TelemetryCounts, TelemetryState};
pub use update::{
    HelperOutcome, UpdateCheck, UpdateMode, UpdatePhase, UpdateState, copy_data, copy_data_ahead,
    data_copy_dir, prune_data_copies, restore_data, write_update_outcome,
};
pub use voice::{StoredVoiceConfig, VoiceConfigWrite};

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("{0} not found")]
    NotFound(String),
    #[error("{0}")]
    Conflict(String),
    /// A change the rules refuse, said in plain words (`plan/22`).
    #[error("{0}")]
    Invalid(String),
    #[error("database error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("file error: {0}")]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, StoreError>;
