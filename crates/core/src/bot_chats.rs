//! Chats with a bot: its main chat and its threads (`plan/51` §4 and §4.2, API level 73).
//!
//! Every agent that can talk is a bot. A conversation is a task of kind `chat`, and what is said
//! in it is numbered from 1 without gaps. The numbers are places for paging, reading and linking.
//! A client never sends the generation a run gets, how far a run read, or an epoch.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::attachments::Attachment;
use crate::fallback::FallbackReason;
use crate::governance::{Approval, BudgetScope};
use crate::ids::*;
use crate::inbox::{InboxItem, InboxItemKind};
use crate::model::{AdapterKind, RunStatus, TaskKind, TaskStatus};
use crate::roots::{Purpose, RootView};
use crate::slash::SlashInvocation;
use crate::ui_blocks::UiBlockRecord;

/// The longest message of the owner. A longer one is refused and never cut.
pub const CHAT_MESSAGE_CHARS: usize = 64_000;
/// The longest text that goes from a thread to the main chat, and the longest start of a thread.
pub const BRING_CHARS: usize = 2_000;
pub const THREAD_START_CHARS: usize = 2_000;
/// The longest name of a thread.
pub const THREAD_TITLE_CHARS: usize = 60;
/// How much of an entry's words a page carries. The rest comes with `bot_chats.content`.
pub const ENTRY_TEXT_BYTES: usize = 16 * 1024;
/// The longest answer of a `bot_chats.*` method, so it fits a frame of zerohead Connect.
pub const CHAT_ANSWER_BYTES: usize = 512 * 1024;
pub const CHAT_PAGE_ENTRIES: u32 = 50;
pub const CHAT_PAGE_MAX_ENTRIES: u32 = 200;

/// What an entry is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum BotEntryKind {
    /// The owner's message.
    Owner,
    /// The bot's own words: a run that succeeded (its text can be empty) or its comment.
    Reply,
    /// Words sent into this chat by an agent: from the bot's main chat, or by another agent.
    Message,
    /// A text the owner brought over from a thread.
    Brought,
    /// Something the owner decides.
    Request,
    /// A card a run showed.
    Card,
    /// Work started from here, a hand-off, and what came back.
    Work,
    Handoff,
    Result,
    /// Older messages were summarised up to here.
    Summary,
    /// The bot was told to start fresh here.
    Reset,
    /// What zerohead says about this chat.
    Notice,
    /// A line about another conversation. It is never given to the model.
    Note,
    /// A run that failed, timed out or was stopped.
    Failure,
    /// The place of a message the owner took back before a run had it. Nothing is drawn.
    TakenBack,
}

/// Where the text a conversation starts from comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum ContextSource {
    None,
    /// A summary of the source chat, up to the fixed entry. No text means it was not made yet.
    Summary,
    /// The bot's own brief.
    Brief,
    /// The owner wrote it or changed it.
    Owner,
}

/// Who gave a thread its name. The bot is told only names it gave itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum TitleSource {
    /// Made from the first message, or still a placeholder.
    Auto,
    Owner,
    Bot,
}

/// How the answers of threads a bot started come back to its main chat.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum ThreadsReturn {
    Ask,
    Always,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum SummaryKind {
    /// Messages that left the window.
    Older,
    /// The main chat, for a thread that starts from it.
    Start,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum SummaryState {
    Waiting,
    Running,
    Done,
    Failed,
    /// The owner stopped it, or the conversation it was for.
    Stopped,
    /// The bot was told to start fresh meanwhile. The text is there to read and is never used.
    Late,
}

/// Why there is no summary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum SummaryProblem {
    /// The bot's tool, or its version, cannot promise a run without tools.
    ToolUnsupported,
    /// The bot had no run left this hour, and the owner's message did not wait for the next one.
    HourLimit,
    /// The messages do not fit what the tool takes.
    TooLong,
    /// The tool wrote nothing.
    Empty,
    /// It reached ten minutes.
    TimedOut,
    Stopped,
    Failed,
}

/// Why a run ended without starting an agent. The message it was for stays where it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum RunRefusal {
    /// What must be in the prompt is more than the tool takes.
    PromptTooLong,
    /// A summary, and the tool cannot promise a run without tools.
    ToolUnsupported,
}

/// What a bot does now, first match from the top: it is archived; something waits for the owner;
/// a run is going; the owner paused it; a budget or a limit stops it; nothing. It is about the
/// main chat and the bot's ordinary work. Each thread has a state of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum BotState {
    Archived,
    Needs,
    Working,
    Paused,
    Held,
    Idle,
}

/// What a thread and everything that came from it does, first match from the top.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum ThreadState {
    /// It waits for the owner: a question, an approval, a change to accept, a budget that is used
    /// up, or the limit of runs.
    Needs,
    Working,
    /// It waits for its turn, for room, or for a usage window.
    Waiting,
    /// Its last run failed.
    Failed,
    Stopped,
    /// Nothing was written in it yet.
    NotSent,
    Done,
}

/// Why something does not run yet. Each says the one thing that has to change first. Times are
/// Unix milliseconds. What was written is kept, and starts by itself once this is over.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case", tag = "why")]
#[ts(export, optional_fields)]
pub enum BotWait {
    /// Nothing is in the way. It starts in a moment.
    NextPass,
    /// The runs of its start are used up. Send `root` with `roots.continue`.
    RunLimit {
        root: RootView,
    },
    /// Nobody can say what started it, so it does not run.
    UnknownStart,
    /// zerohead is updating.
    Updating,
    Paused,
    /// This run is the one before it.
    LaneBusy {
        run_id: RunId,
    },
    /// These threads of the bot are going, and no more go at once.
    ThreadsBusy {
        threads: Vec<TaskId>,
    },
    /// This run of the same bot works in the project's folder.
    FolderInUse {
        run_id: RunId,
    },
    /// The bot answered as many of the owner's messages as it may in an hour.
    OwnerLimit {
        per_hour: i64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        until: Option<i64>,
    },
    /// The agent used up its runs per hour.
    AutomaticLimit {
        per_hour: i64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        until: Option<i64>,
    },
    /// What was spent could not be recorded. The owner has to acknowledge it.
    SpendFault,
    /// No budget is named when the budgets could not be checked.
    BudgetReached {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        budget_id: Option<BudgetId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scope: Option<BudgetScope>,
    },
    /// There is room again when a running run ends.
    BudgetReserved {
        budget_id: BudgetId,
    },
    /// The bot has low trust and the company wants such agents in a sandbox. A chat has none.
    SandboxRequired,
    NotConnected {
        adapter: AdapterKind,
    },
    /// The tool is connected and the OpenRouter key it needs is not set.
    KeyMissing,
    /// Every model it could use is out of usage or signed out.
    UsageFull {
        adapter: AdapterKind,
        until: i64,
    },
    /// The computer has as many runs going as the owner allows.
    ComputerFull {
        max_runs: u32,
    },
    /// It could not be checked, so it does not start. The next pass checks again.
    Unknown,
}

impl BotWait {
    /// Only the owner can end it, by allowing more or by acknowledging something.
    pub fn needs_owner(&self) -> bool {
        matches!(
            self,
            Self::RunLimit { .. }
                | Self::UnknownStart
                | Self::SpendFault
                | Self::BudgetReached { .. }
        )
    }

    /// A budget or a limit stops the bot, and not its turn, room, or its tool.
    pub fn holds(&self) -> bool {
        self.needs_owner()
            || matches!(
                self,
                Self::OwnerLimit { .. } | Self::AutomaticLimit { .. } | Self::UsageFull { .. }
            )
    }
}

/// What the state of a conversation follows from.
#[derive(Debug, Clone, Copy, Default)]
pub struct ThreadFacts<'a> {
    /// Something waits for the owner's answer.
    pub asks: bool,
    pub running: bool,
    /// An input waits, and why it does when that is known.
    pub waits: bool,
    pub wait: Option<&'a BotWait>,
    /// How its last run ended, since the bot was last told to start fresh.
    pub last: Option<RunStatus>,
    /// Something was written in it.
    pub written: bool,
}

impl ThreadState {
    pub fn of(facts: ThreadFacts<'_>) -> Self {
        match facts {
            ThreadFacts { asks: true, .. } => Self::Needs,
            ThreadFacts { running: true, .. } => Self::Working,
            ThreadFacts {
                wait: Some(wait), ..
            } if wait.needs_owner() => Self::Needs,
            ThreadFacts { waits: true, .. } => Self::Waiting,
            ThreadFacts {
                last: Some(RunStatus::Failed | RunStatus::TimedOut),
                ..
            } => Self::Failed,
            ThreadFacts {
                last: Some(RunStatus::Cancelled),
                ..
            } => Self::Stopped,
            ThreadFacts {
                last: None,
                written: false,
                ..
            } => Self::NotSent,
            _ => Self::Done,
        }
    }
}

/// What the state of a bot follows from.
#[derive(Debug, Clone, Copy, Default)]
pub struct BotFacts {
    pub archived: bool,
    /// Something waits for the owner's answer, a change to one of its files included.
    pub asks: bool,
    pub running: bool,
    pub paused: bool,
    /// A budget or a limit stops it.
    pub held: bool,
}

impl BotState {
    pub fn of(facts: BotFacts) -> Self {
        match facts {
            BotFacts { archived: true, .. } => Self::Archived,
            BotFacts { asks: true, .. } => Self::Needs,
            BotFacts { running: true, .. } => Self::Working,
            BotFacts { paused: true, .. } => Self::Paused,
            BotFacts { held: true, .. } => Self::Held,
            _ => Self::Idle,
        }
    }
}

/// Why nothing can be written in a conversation. It can still be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum ChatClosed {
    /// The bot is archived.
    Archived,
    /// The agent runs on the owner's own script or web service now.
    Program,
    /// The bot has low trust and the company wants such agents in a sandbox. A chat has none.
    Sandbox,
}

/// The task a run works on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BotTask {
    pub id: TaskId,
    pub number: i64,
    pub title: String,
    pub kind: TaskKind,
    pub status: TaskStatus,
}

/// The body of a bot's character.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum BotShape {
    Puff,
    Bear,
    Cat,
    Bunny,
    Cloud,
    Ghost,
    Loaf,
    Drop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum BotColor {
    Coral,
    Tangerine,
    Honey,
    Moss,
    Lagoon,
    Sky,
    Violet,
    Pink,
    Cream,
    Ash,
}

/// How a bot looks. Each gets one when it is made, and the owner can choose another.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BotLook {
    pub shape: BotShape,
    pub color: BotColor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum BotTone {
    Warm,
    Cheerful,
    Dry,
    Direct,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum BotAnswerLength {
    Short,
    Detailed,
}

/// The longest own words of a [`BotVoice`], in characters.
pub const MAX_VOICE_WORDS: usize = 1000;

/// How a bot talks to the owner. With nothing in it, the bot talks as it does by itself.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, optional_fields)]
pub struct BotVoice {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tone: Option<BotTone>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length: Option<BotAnswerLength>,
    /// The owner's own words. Empty when there are none.
    #[serde(default)]
    pub words: String,
}

impl BotVoice {
    pub fn is_empty(&self) -> bool {
        self.tone.is_none() && self.length.is_none() && self.words.trim().is_empty()
    }
}

/// What a bot's line says next to its state, as parts and not as a sentence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case", tag = "is")]
#[ts(export, optional_fields)]
pub enum BotDoing {
    /// A run is going. No task: a check-in.
    Run {
        run_id: RunId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        purpose: Option<Purpose>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        task: Option<BotTask>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        started_at: Option<i64>,
        /// What it does at this moment. From API level 79.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        step: Option<WorkStep>,
        /// It asks another bot at this moment.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        #[ts(as = "Option<bool>")]
        asking: bool,
    },
    /// The oldest thing that waits for the owner. `item_id` is its Inbox item.
    Ask {
        kind: InboxItemKind,
        item_id: InboxItemId,
        title: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        task_id: Option<TaskId>,
    },
    /// Its next input does not run yet.
    Waits { wait: BotWait },
}

/// The last line of a chat.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BotPreview {
    pub kind: BotEntryKind,
    /// One line, shortened. Empty for an entry without words, such as an approval or a card.
    pub text: String,
}

/// What work does right now, as a fixed word. What it reads or writes is not said.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum WorkStep {
    Reading,
    Searching,
    Writing,
    /// It runs a command.
    Running,
    Browsing,
    /// It looks something up on the web.
    LookingUp,
    /// It uses an app the owner connected.
    UsingApp,
    /// It uses its memory.
    Remembering,
    /// It works with tasks.
    Planning,
    /// Anything else, or nothing yet.
    Thinking,
}

/// What became of the result of work a bot started.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum WorkAnswer {
    /// It is there, and the bot waits until the owner brings it over or dismisses it.
    Ready,
    /// The same, and it is longer than what may go over.
    TooLong,
    /// The conversation that asked has it.
    Brought,
    Dismissed,
}

/// One line of the card about work: a thread, or work a bot gave itself in one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, optional_fields)]
pub struct BotWork {
    /// For `bot_chats.stop_work`, `retry_work` and `dismiss_result`, and `result_id` of
    /// `bot_chats.bring`. It names one try. Left out for a thread the owner started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// The work itself. Left out for a thread the owner started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<BotTask>,
    /// The thread that was made for it. Without one it belongs to the conversation the card is in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread: Option<BotSourceChat>,
    pub archived: bool,
    /// The state of the thread, or of the task when there is none.
    pub state: ThreadState,
    /// The run that is going, and what it does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<WorkStep>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait: Option<BotWait>,
    /// The bot waits for its result: bring it over, or dismiss it. Also when it failed.
    pub held: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<WorkAnswer>,
    /// `bot_chats.retry_work` can run it again now.
    pub can_retry: bool,
    /// Why it failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed: Option<BotRun>,
    /// So far, estimates included, and whether some of it has no known price.
    pub cost_e7: i64,
    pub unpriced: bool,
}

/// A thread in the list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, optional_fields)]
pub struct BotThread {
    pub task_id: TaskId,
    pub number: i64,
    pub title: String,
    pub title_source: TitleSource,
    pub state: ThreadState,
    /// Why its next input does not run yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait: Option<BotWait>,
    /// The run that is going in it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    /// The bot started it from its main chat.
    pub by_bot: bool,
    pub last_at: i64,
    /// Entries the owner has not read. His own do not count.
    pub unread: i64,
    pub generation: i64,
    pub last_seq: i64,
    pub last_read_seq: i64,
    /// What its runs and the work from it cost so far, estimates included.
    pub cost_e7: i64,
    /// Some of that has no known price.
    pub unpriced: bool,
    /// The owner brought something of it to the main chat since its last reply.
    pub brought: bool,
    /// What the bot started it for (API level 75). Its state is in `state` above.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work: Option<Box<BotWork>>,
}

/// Who chose a setting of a chat.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum ChatSettingFrom {
    /// The bot's own, which its tasks use too.
    Bot,
    /// Only this conversation (`bot_chats.set_model`).
    Chat,
}

/// The model and thinking level the next reply of a conversation asks for. A fallback model can
/// still take its place, and then the run says so. A value left out is the tool's own default.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, optional_fields)]
pub struct BotChatModel {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    pub model_from: ChatSettingFrom,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    pub effort_from: ChatSettingFrom,
}

/// A bot in the list, with its settings and its threads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, optional_fields)]
pub struct BotRow {
    pub agent_id: AgentId,
    pub name: String,
    pub title: String,
    pub adapter: AdapterKind,
    pub state: BotState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doing: Option<BotDoing>,
    /// Its main chat. Left out until it is first opened or written to: `bot_chats.open` makes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<TaskId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<BotPreview>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_at: Option<i64>,
    /// Entries of the main chat the owner has not read. His own do not count.
    pub unread: i64,
    pub generation: i64,
    pub last_seq: i64,
    pub last_read_seq: i64,
    pub pinned: bool,
    pub muted: bool,
    /// At most one bot of a company.
    pub lead: bool,
    pub threads_return: ThreadsReturn,
    /// How many of the owner's messages it answers in an hour. `0` answers none.
    pub owner_per_hour: i64,
    /// Left out by a computer below API level 79.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look: Option<BotLook>,
    /// How the owner wants it to talk to him.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice: Option<BotVoice>,
    /// Set when nothing can be written to it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed: Option<ChatClosed>,
    /// Without the archived ones, the newest first.
    pub threads: Vec<BotThread>,
    /// Older threads, over and read, that did not fit into the answer. Ask for this bot alone to
    /// get more of them.
    #[serde(default, skip_serializing_if = "is_zero")]
    #[ts(as = "Option<i64>")]
    pub more_threads: i64,
    pub archived_threads: i64,
}

fn is_zero(value: &i64) -> bool {
    *value == 0
}

/// A summary, or that there is none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, optional_fields)]
pub struct BotSummary {
    /// Ask for one that failed or was stopped again with `bot_chats.ask_summary`.
    pub id: i64,
    pub kind: SummaryKind,
    pub state: SummaryState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<SummaryProblem>,
    /// The last entry it is about, in the chat that was summarised.
    pub through_seq: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    pub at: i64,
}

/// What a thread starts from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, optional_fields)]
pub struct BotStart {
    /// `none`: the owner turned the start off. `summary` without a text: it was not made yet.
    pub source: ContextSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// The chat it is about, and the fixed place: nothing said later is in it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_task_id: Option<TaskId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub through_seq: Option<i64>,
    /// When the last entry before that place was written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub up_to: Option<i64>,
    /// The summary that was asked for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<BotSummary>,
    /// The start that was turned off can be used again (`bot_chats.set_start` with `with`).
    pub can_return: bool,
}

/// One conversation: what its screen needs besides the entries.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, optional_fields)]
pub struct BotConversation {
    pub task_id: TaskId,
    pub agent_id: AgentId,
    pub number: i64,
    pub title: String,
    pub title_source: TitleSource,
    pub is_main: bool,
    /// The main chat of a thread.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub main_task_id: Option<TaskId>,
    pub by_bot: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archived_at: Option<i64>,
    /// Goes up with Start fresh. Send it with a message.
    pub generation: i64,
    pub last_seq: i64,
    pub last_read_seq: i64,
    pub unread: i64,
    pub state: ThreadState,
    /// Why the next input does not run yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait: Option<BotWait>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed: Option<ChatClosed>,
    pub model: BotChatModel,
    /// The tool chosen just for this chat. Otherwise use the bot's tool.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adapter_override: Option<AdapterKind>,
    /// Only read memory and the files sent here. New threads inherit this choice.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(as = "Option<bool>")]
    pub answer_only: bool,
    /// The reply being written. Its words come with `run.event`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply: Option<BotRun>,
    /// Open questions and requests of this conversation and of the work from it, oldest first.
    pub asks: Vec<InboxItem>,
    /// The place of the last reply, when it failed or was stopped and `bot_chats.retry` can run it
    /// again now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_seq: Option<i64>,
    /// Only in a thread.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<BotStart>,
    /// The newest summary of its older messages.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<BotSummary>,
    /// What the bot started this thread for (API level 75).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work: Option<Box<BotWork>>,
    /// The final answer of a thread this bot starts goes to its main chat by itself (level 75).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(as = "Option<bool>")]
    pub returns_by_itself: bool,
}

/// The run behind an entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, optional_fields)]
pub struct BotRun {
    pub id: RunId,
    pub status: RunStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub purpose: Option<Purpose>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adapter: Option<AdapterKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback_reason: Option<FallbackReason>,
    pub created_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<i64>,
    /// In units of $0.0000001. Left out when there is no price: say so, and never show $0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_e7: Option<i64>,
    /// `cost_e7` is zerohead's estimate, because the run reported no usage.
    pub estimated: bool,
    /// Some of its usage has no known price.
    pub unpriced: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The time limit that ended it, in milliseconds. Talking has ten minutes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_by_time: Option<i64>,
    /// No agent was started, and why.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refusal: Option<RunRefusal>,
    /// It failed and zerohead tried again with another model.
    pub retried: bool,
}

/// Another conversation an entry is about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BotSourceChat {
    pub task_id: TaskId,
    pub number: i64,
    pub title: String,
    pub is_main: bool,
}

/// The message an owner's message replies to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BotQuote {
    pub seq: i64,
    pub kind: BotEntryKind,
    /// The start of its words.
    pub text: String,
}

/// One line of a conversation with everything its screen draws.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, optional_fields)]
pub struct BotEntry {
    pub task_id: TaskId,
    pub seq: i64,
    pub generation: i64,
    pub kind: BotEntryKind,
    pub at: i64,
    pub starred: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// `text` is only the start. `bot_chats.content` has all of it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(as = "Option<bool>")]
    pub more: bool,
    /// The agent that said it, when that is not this bot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_agent_id: Option<AgentId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment_id: Option<CommentId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<BotQuote>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invocation: Option<SlashInvocation>,
    /// The owner's message that no run has yet. `BotConversation.wait` says why, and
    /// `bot_chats.take_back` takes it back.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(as = "Option<bool>")]
    pub waiting: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<BotRun>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_id: Option<ApprovalId>,
    /// Left out when it is too long for a page. `approvals.get` has it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval: Option<Box<Approval>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub card: Option<Box<UiBlockRecord>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<BotSummary>,
    /// The other conversation this is about, such as the thread a text was brought over from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<BotSourceChat>,
    /// The task it is about.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<BotTask>,
    /// The lines of a card about work (API level 75): everything one reply started, or one thread.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(as = "Option<Vec<BotWork>>")]
    pub work: Vec<BotWork>,
    /// One bot that was asked, in an entry of kind `handoff`, and in one of kind `result` that says
    /// what came back from it (API level 78).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handoff: Option<Box<crate::handoffs::BotAsk>>,
    /// A final answer that came over without a press (API level 75).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(as = "Option<bool>")]
    pub by_itself: bool,
    /// This reply reached its ten minutes and `bot_chats.continue_as_work` can make it a task.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(as = "Option<bool>")]
    pub as_work: bool,
    /// The files that came with the message, or that the run attached.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(as = "Option<Vec<Attachment>>")]
    pub attachments: Vec<Attachment>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, optional_fields)]
pub struct BotChatsListParams {
    pub company_id: CompanyId,
    /// Only these bots. One that is gone or does not talk is left out of the answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_ids: Option<Vec<AgentId>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BotChatsListResult {
    /// `false`: chats could not be prepared when zerohead started. It tries again at the next
    /// start, and until then there are no bots here and nothing else changed.
    pub ready: bool,
    /// The lead, then the pinned ones, then the newest first.
    pub bots: Vec<BotRow>,
    /// Goes up with every change. An event with a lower one is already in here.
    pub revision: i64,
}

/// `bot_chats.open` makes the main chat when there is none. It starts nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BotChatsOpenParams {
    pub company_id: CompanyId,
    pub agent_id: AgentId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BotChatsOpenResult {
    pub bot: BotRow,
    pub chat: BotConversation,
}

/// `bot_chats.archived_threads`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BotChatsArchivedParams {
    pub company_id: CompanyId,
    pub agent_id: AgentId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BotChatsArchivedResult {
    /// The last archived first.
    pub threads: Vec<BotThread>,
}

/// A page of a conversation. Give one place at most. Without one: the newest entries.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, optional_fields)]
pub struct BotChatsEntriesParams {
    pub company_id: CompanyId,
    pub task_id: TaskId,
    /// Entries before this one, without it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before_seq: Option<i64>,
    /// Entries after this one, without it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_seq: Option<i64>,
    /// This entry with those around it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub around_seq: Option<i64>,
    /// 50 unless given, at most 200. A page can hold fewer when they are long.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BotEntriesPage {
    pub chat: BotConversation,
    /// Oldest first.
    pub entries: Vec<BotEntry>,
    pub has_before: bool,
    pub has_after: bool,
    pub revision: i64,
}

/// The words of one entry, from `offset` bytes on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, optional_fields)]
pub struct BotChatsContentParams {
    pub company_id: CompanyId,
    pub task_id: TaskId,
    pub seq: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, optional_fields)]
pub struct BotChatsContentResult {
    pub text: String,
    /// Ask again from here. Left out at the end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_offset: Option<u64>,
}

/// One message of the owner, or a `/` command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, optional_fields)]
pub struct BotChatsSendParams {
    pub company_id: CompanyId,
    pub task_id: TaskId,
    /// Of the chat as it was on the screen. A chat that started fresh since refuses the message.
    pub generation: i64,
    /// Made once for each message. The same key again gives the same answer and sends nothing.
    pub key: String,
    /// Up to 64,000 characters. May be empty with staged company uploads.
    pub body: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to_seq: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub staged_upload_ids: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BotChatsSendResult {
    /// The message, or what the command answered.
    pub entry: BotEntry,
    /// It was there already.
    pub duplicate: bool,
    pub chat: BotConversation,
}

/// Any method about one conversation without more to say.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BotChatParams {
    pub company_id: CompanyId,
    pub task_id: TaskId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BotChatResult {
    pub chat: BotConversation,
}

/// Marks everything up to an entry as read. It never goes back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BotChatsReadParams {
    pub company_id: CompanyId,
    pub task_id: TaskId,
    pub through_seq: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BotChatsReadResult {
    pub last_read_seq: i64,
    pub unread: i64,
}

/// Messages that hold every word, in every main chat and thread, archived ones too.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, optional_fields)]
pub struct BotChatsSearchParams {
    pub company_id: CompanyId,
    pub query: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<AgentId>,
    /// `next` of the page before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, optional_fields)]
pub struct BotSearchHit {
    pub agent_id: AgentId,
    pub bot: String,
    pub task_id: TaskId,
    /// The name of the thread it was said in. Left out for the main chat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread: Option<String>,
    pub archived: bool,
    pub seq: i64,
    pub kind: BotEntryKind,
    pub at: i64,
    /// The passage around the first word.
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, optional_fields)]
pub struct BotChatsSearchResult {
    /// Newest first.
    pub hits: Vec<BotSearchHit>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
}

/// What came out of a bot's chats: files, finished work and starred messages.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, optional_fields)]
pub struct BotChatsResultsParams {
    pub company_id: CompanyId,
    pub agent_id: AgentId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum BotResultKind {
    File,
    Work,
    Star,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, optional_fields)]
pub struct BotResultItem {
    pub kind: BotResultKind,
    pub at: i64,
    /// The file's name, the task's title, or the start of the message.
    pub title: String,
    /// The conversation it belongs to.
    pub task_id: TaskId,
    /// The name of the thread. Left out for the main chat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread: Option<String>,
    /// Its place there, when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seq: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachment: Option<Attachment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<BotTask>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, optional_fields)]
pub struct BotChatsResultsResult {
    /// Newest first.
    pub items: Vec<BotResultItem>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BotChatsStarParams {
    pub company_id: CompanyId,
    pub task_id: TaskId,
    pub seq: i64,
    pub starred: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BotChatsStarResult {
    pub starred: bool,
}

/// The owner's settings of a bot. What is left out stays.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, optional_fields)]
pub struct BotChatsSettingsParams {
    pub company_id: CompanyId,
    pub agent_id: AgentId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub muted: Option<bool>,
    /// `true` takes it from the bot that has it now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lead: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threads_return: Option<ThreadsReturn>,
    /// 0 to 600.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_per_hour: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look: Option<BotLook>,
    /// Replaces the whole of it. One with nothing in it takes it away.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice: Option<BotVoice>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BotResult {
    pub bot: BotRow,
}

/// The bot forgets the chat. The messages stay above a line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BotChatsStartFreshParams {
    pub company_id: CompanyId,
    pub task_id: TaskId,
    pub generation: i64,
    pub key: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BotChatsStartFreshResult {
    /// The place of the line.
    pub seq: i64,
    pub chat: BotConversation,
}

/// Where a new thread starts. The place is fixed when the thread is made.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case", tag = "at")]
#[ts(export)]
pub enum ThreadFrom {
    /// A summary of the main chat up to now.
    #[default]
    Now,
    /// A summary of the main chat up to and with this entry.
    Entry { seq: i64 },
    /// Nothing of the main chat.
    Nothing,
    /// The owner chose an old chat of this company or an independent one.
    OldChat { chat_id: StandaloneChatId },
}

/// A new thread is empty and starts nothing. Its summary is made with the first message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, optional_fields)]
pub struct BotChatsCreateThreadParams {
    pub company_id: CompanyId,
    pub agent_id: AgentId,
    pub key: String,
    /// Left out, it is named after its first message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<ThreadFrom>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BotChatsRenameParams {
    pub company_id: CompanyId,
    pub task_id: TaskId,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, optional_fields)]
pub struct BotChatsArchiveParams {
    pub company_id: CompanyId,
    pub task_id: TaskId,
    /// The owner was told what is open and archives it all the same.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm: Option<bool>,
}

/// What a thread still has going. Archiving stops all of it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BotOpenWork {
    /// Runs that are going.
    pub running: i64,
    /// Messages and other inputs that no run has yet.
    pub waiting: i64,
    /// Questions and requests for the owner.
    pub asks: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, optional_fields)]
pub struct BotChatsArchiveResult {
    /// `false`: something is open, and nothing changed. Ask the owner, then send `confirm`.
    pub archived: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open: Option<BotOpenWork>,
    pub chat: BotConversation,
}

/// The text goes to the main chat as one entry. Nothing starts from it: the bot reads it with the
/// owner's next message. With `result_id` it is what the bot waits for, and it answers once.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, optional_fields)]
pub struct BotChatsBringParams {
    pub company_id: CompanyId,
    /// The thread it comes from.
    pub task_id: TaskId,
    /// At most 2,000 characters.
    pub text: String,
    pub key: String,
    /// Adds it to the bot's `memory.md` too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_memory: Option<bool>,
    /// The `last_seq` of the thread the owner saw. When it has grown since, nothing goes over.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_last_seq: Option<i64>,
    /// `BotWork.id` of a thread the bot started, while it is `held` (API level 75).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_id: Option<String>,
}

/// `bot_chats.stop_work` and `bot_chats.dismiss_result` (API level 75). `work_id` is `BotWork.id`.
/// Stopping ends the work and everything it started. Dismissing ends only the bot's waiting.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BotChatsWorkParams {
    pub company_id: CompanyId,
    pub work_id: String,
}

/// Runs failed or stopped work once more. It is a start of the owner's own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BotChatsRetryWorkParams {
    pub company_id: CompanyId,
    pub work_id: String,
    /// Made once for each press. The same key again starts nothing.
    pub key: String,
}

/// Lets a reply that reached its ten minutes go on as a task, once. `seq` is an entry with
/// `as_work`. The task has the same messages and what was written so far, and its result comes
/// back into this conversation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BotChatsContinueAsWorkParams {
    pub company_id: CompanyId,
    pub task_id: TaskId,
    pub seq: i64,
}

/// Which conversation this app shows and the owner looks at, so he gets no push about work in it
/// (API level 75). Send it when it opens, about every 25 seconds while it is in front, and without
/// `task_id` when it is not any more. It is kept for a minute and stored nowhere.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, optional_fields)]
pub struct BotChatsLookingParams {
    /// Subscribe this connection to bot_chat.delta while looking (level 77).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(as = "Option<bool>")]
    pub live: bool,
    pub company_id: CompanyId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<TaskId>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, optional_fields)]
pub struct BotChatsBringResult {
    /// The entry in the main chat.
    pub entry: BotEntry,
    pub duplicate: bool,
    pub in_memory: bool,
    /// It went over, and why it is not in `memory.md`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_problem: Option<String>,
}

/// What a thread starts from, as the owner wants it. It counts from his next message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case", tag = "to")]
#[ts(export)]
pub enum StartChange {
    /// These words, at most 2,000 characters.
    Text { text: String },
    /// Nothing of the main chat.
    Without,
    /// The start that was turned off.
    With,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BotChatsSetStartParams {
    pub company_id: CompanyId,
    pub task_id: TaskId,
    pub start: StartChange,
}

/// Sets the model and thinking level of one conversation. A value left out or null is the bot's
/// own again. It counts from the next reply, stays with Start fresh, and is gone when the bot
/// moves to another tool. The tool is always the bot's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BotChatsSetModelParams {
    pub company_id: CompanyId,
    pub task_id: TaskId,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub model: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub effort: Option<String>,
}

/// Asks again for a summary that failed or was stopped.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BotChatsAskSummaryParams {
    pub company_id: CompanyId,
    pub task_id: TaskId,
    pub summary_id: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BotChatsStopResult {
    /// Runs that were told to stop. Each is an entry of its own only outside this conversation.
    pub stopped: i64,
    pub chat: BotConversation,
}

/// Runs once more for the messages a failed or stopped reply was for. `seq` is
/// `BotConversation.retry_seq`, or the conversation's `last_seq` for one that is retried from the
/// list. Anything else is a conflict. It counts as a message of the owner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BotChatsRetryParams {
    pub company_id: CompanyId,
    pub task_id: TaskId,
    pub seq: i64,
    /// Made once for each press. The same key again starts nothing.
    pub key: String,
}

/// Takes back a message of the owner that no run has yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BotChatsTakeBackParams {
    pub company_id: CompanyId,
    pub task_id: TaskId,
    pub seq: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BotChatsTakeBackResult {
    /// Its words, for the message box.
    pub body: String,
    pub chat: BotConversation,
}

/// Change just the fields supplied, for this conversation only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, optional_fields)]
pub struct BotChatsOptionsParams {
    pub company_id: CompanyId,
    pub task_id: TaskId,
    /// Null restores the bot's tool. Use set_model for model and thinking level.
    #[serde(
        default,
        deserialize_with = "crate::rpc::patch",
        skip_serializing_if = "Option::is_none"
    )]
    #[ts(optional = nullable, as = "Option<AdapterKind>")]
    pub adapter_override: Option<Option<AdapterKind>>,
    /// Applies from the next reply. Stop a running reply first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer_only: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BotChatsOptionsResult {
    pub chat: BotConversation,
    /// Tell the owner when a change of tool left the old model behind.
    pub model_cleared: bool,
}

/// Delete the messages and files, keeping the conversation and its spending.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BotChatsClearParams {
    pub company_id: CompanyId,
    pub task_id: TaskId,
    /// The generation on screen when the owner confirmed.
    pub generation: i64,
    /// Must be true. A stale confirmation cannot clear the next generation.
    pub confirm: bool,
}

/// Make one unassigned Workspace task from the quoted words of one entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BotChatsMakeTaskParams {
    pub company_id: CompanyId,
    pub task_id: TaskId,
    /// Entry number in this chat.
    pub seq: i64,
    /// One key per press. Reuse it if the response was lost.
    pub key: String,
}

/// Read a reply so far, on opening the chat or after a gap.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, optional_fields)]
pub struct BotChatsLiveParams {
    pub company_id: CompanyId,
    pub task_id: TaskId,
    /// The run in chat.reply.
    pub run_id: RunId,
    /// UTF-8 byte position from the last chunk, initially zero.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BotChatsLiveResult {
    /// Append at the requested offset.
    pub text: String,
    /// Next byte position. Discard deltas already included.
    pub seq: u64,
    /// Ask again at seq while true.
    pub more: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_state_of_a_conversation_is_the_first_that_matches() {
        let budget = BotWait::BudgetReached {
            budget_id: None,
            scope: None,
        };
        let turn = BotWait::LaneBusy { run_id: "r".into() };
        let quiet = ThreadFacts::default();
        let done = ThreadFacts {
            written: true,
            last: Some(RunStatus::Succeeded),
            ..quiet
        };
        let failed = ThreadFacts {
            last: Some(RunStatus::Failed),
            ..done
        };
        let waits = |wait| ThreadFacts {
            waits: true,
            wait,
            ..failed
        };
        for (facts, state) in [
            (quiet, ThreadState::NotSent),
            (
                ThreadFacts {
                    written: true,
                    ..quiet
                },
                ThreadState::Done,
            ),
            (done, ThreadState::Done),
            (failed, ThreadState::Failed),
            (
                ThreadFacts {
                    last: Some(RunStatus::TimedOut),
                    ..done
                },
                ThreadState::Failed,
            ),
            (
                ThreadFacts {
                    last: Some(RunStatus::Cancelled),
                    ..done
                },
                ThreadState::Stopped,
            ),
            (waits(None), ThreadState::Waiting),
            (waits(Some(&turn)), ThreadState::Waiting),
            (waits(Some(&BotWait::Paused)), ThreadState::Waiting),
            (waits(Some(&budget)), ThreadState::Needs),
            (
                ThreadFacts {
                    running: true,
                    ..waits(Some(&budget))
                },
                ThreadState::Working,
            ),
            (
                ThreadFacts {
                    asks: true,
                    running: true,
                    ..waits(None)
                },
                ThreadState::Needs,
            ),
        ] {
            assert_eq!(ThreadState::of(facts), state, "{facts:?}");
        }
    }

    #[test]
    fn the_state_of_a_bot_is_the_first_that_matches() {
        let mut facts = BotFacts {
            archived: true,
            asks: true,
            running: true,
            paused: true,
            held: true,
        };
        assert_eq!(BotState::of(facts), BotState::Archived);
        facts.archived = false;
        assert_eq!(BotState::of(facts), BotState::Needs);
        facts.asks = false;
        assert_eq!(BotState::of(facts), BotState::Working);
        facts.running = false;
        assert_eq!(BotState::of(facts), BotState::Paused);
        facts.paused = false;
        assert_eq!(BotState::of(facts), BotState::Held);
        facts.held = false;
        assert_eq!(BotState::of(facts), BotState::Idle);
    }
}
