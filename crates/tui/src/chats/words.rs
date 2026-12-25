//! The words of Chats, as the web app says them (`web/src/components/bots/chatWords.ts`,
//! `web/src/lib/botChats/`). No state and nothing drawn. The owner never reads "run", "lane",
//! "generation" or "token" here.

use jiff::Unit;
use jiff::tz::TimeZone;
use zerohead_core::{
    AdapterKind, Approval, ApprovalStatus, BotDoing, BotEntryKind, BotOpenWork, BotPreview, BotRow,
    BotRun, BotState, BotThread, BotWait, BudgetScope, ChatClosed, ContextSource, InboxItemKind,
    Purpose, RunRefusal, SummaryProblem, TaskKind, TaskStatus, ThreadState,
};

use crate::state::format_money_e7;
use crate::team::adapter_label;

/// How much more **Continue** allows (`roots.continue`).
pub const CONTINUE_ALLOWS: i64 = 12;
/// A bot with more threads than this gets the toggle.
pub const THREADS_SHOWN: usize = 3;

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const DAYS: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];

/// A moment on the owner's clock.
#[derive(Clone, Copy)]
pub struct Clock<'a> {
    pub now: i64,
    pub zone: &'a TimeZone,
}

impl Clock<'_> {
    fn at(&self, ms: i64) -> Option<jiff::ZonedDateTime> {
        jiff::Timestamp::from_millisecond(ms)
            .ok()
            .map(|at| at.to_zoned_datetime(self.zone.clone()))
    }

    /// Whole days from `ms` to now, by the calendar.
    pub fn days_ago(&self, ms: i64) -> i64 {
        let (Some(at), Some(now)) = (self.at(ms), self.at(self.now)) else {
            return 0;
        };
        at.date()
            .until((Unit::Day, now.date()))
            .map_or(0, |span| i64::from(span.get_days()))
    }

    /// "9:41".
    pub fn time(&self, ms: i64) -> String {
        self.at(ms).map_or_else(String::new, |at| {
            format!("{}:{:02}", at.hour(), at.minute())
        })
    }

    /// "9:41" today, "Tue" within a week, then "12 Dec", with the year when it is another one.
    pub fn when(&self, ms: i64) -> String {
        let (Some(at), Some(now)) = (self.at(ms), self.at(self.now)) else {
            return String::new();
        };
        match self.days_ago(ms) {
            ..=0 => self.time(ms),
            1..=6 => weekday(&at)[..3].to_owned(),
            _ => {
                let day = format!("{} {}", at.day(), &month(&at)[..3]);
                if at.year() == now.year() {
                    day
                } else {
                    format!("{day} {}", at.year())
                }
            }
        }
    }

    /// "Today", "Yesterday", "Tuesday" within a week, then "12 December".
    pub fn day(&self, ms: i64) -> String {
        let (Some(at), Some(now)) = (self.at(ms), self.at(self.now)) else {
            return String::new();
        };
        match self.days_ago(ms) {
            0 => "Today".into(),
            1 => "Yesterday".into(),
            2..=6 => weekday(&at).into(),
            _ if at.year() == now.year() => format!("{} {}", at.day(), month(&at)),
            _ => format!("{} {} {}", at.day(), month(&at), at.year()),
        }
    }

    /// "9:41", or "Monday, 10:02" on another day.
    pub fn point(&self, ms: i64) -> String {
        match self.day(ms).as_str() {
            "Today" => self.time(ms),
            "Yesterday" => format!("yesterday, {}", self.time(ms)),
            day => format!("{day}, {}", self.time(ms)),
        }
    }
}

fn weekday(at: &jiff::ZonedDateTime) -> &'static str {
    DAYS[usize::try_from(at.weekday().to_monday_zero_offset()).unwrap_or(0) % 7]
}

fn month(at: &jiff::ZonedDateTime) -> &'static str {
    MONTHS[usize::try_from(at.month() - 1).unwrap_or(0) % 12]
}

/// What the owner can press when something is in the way. The key is always the same one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fix {
    Continue,
    Resume,
    Restore,
    /// Today's budget form, for this scope.
    Budget(BudgetScope, Option<zerohead_core::BudgetId>),
    Spending,
    AgentTools,
    OpenRouter,
    PerHour,
    /// Who may ask whom, where the owner paused it.
    Handoffs,
}

impl Fix {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Continue => "Continue",
            Self::Resume => "Resume",
            Self::Restore => "Restore",
            Self::Budget(..) => "Raise budget",
            Self::Spending => "Open Spending",
            Self::AgentTools => "Open Agent tools",
            Self::OpenRouter => "Set it up",
            Self::PerHour => "Change the limit",
            Self::Handoffs => "Open the setting",
        }
    }
}

/// Why there is no answer, and what to press.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hold {
    pub words: String,
    /// It waits for the owner. Everything else ends by itself.
    pub needs_you: bool,
    /// Nothing can be written.
    pub closed: bool,
    pub fix: Option<Fix>,
}

impl Hold {
    fn new(words: impl Into<String>) -> Self {
        Self {
            words: words.into(),
            needs_you: false,
            closed: false,
            fix: None,
        }
    }

    fn needs(mut self, fix: Option<Fix>) -> Self {
        self.needs_you = true;
        self.fix = fix;
        self
    }

    fn with(mut self, fix: Fix) -> Self {
        self.fix = Some(fix);
        self
    }

    pub fn paused(bot: &str) -> Self {
        Self::new(format!(
            "{bot} is paused. It answers what you write once you resume it."
        ))
        .with(Fix::Resume)
    }

    pub fn archived_thread() -> Self {
        Self::new("This thread is archived. Writing in it restores it.").with(Fix::Restore)
    }

    pub fn summing(bot: &str) -> Self {
        Self::new(format!(
            "{bot} sums up older messages. You can keep writing."
        ))
    }

    pub fn closed(closed: ChatClosed, bot: &str) -> Self {
        let mut hold = Self::new(match closed {
            ChatClosed::Archived => {
                format!("{bot} is archived. You can read this chat, but not write in it.")
            }
            ChatClosed::Program => format!(
                "{bot} runs a program or a web service now, and those can’t chat. You can still read this."
            ),
            ChatClosed::Sandbox => sandbox_words(bot),
        });
        hold.closed = true;
        hold
    }
}

fn sandbox_words(bot: &str) -> String {
    format!(
        "{bot} can’t chat. This company lets bots you trust less work only in a sandbox, and a chat has none."
    )
}

const KEPT: &str = "Your message is kept";

/// Why the next message is not answered yet, for the line above the message box and the cards.
pub fn wait_hold(wait: &BotWait, bot: &str, clock: Clock<'_>) -> Hold {
    match wait {
        BotWait::NextPass => Hold::new(format!("{bot} starts in a moment.")),
        BotWait::RunLimit { root } => Hold::new(format!(
            "{bot} worked {} times on one message, which is the limit. Continue allows {CONTINUE_ALLOWS} more.",
            root.used
        ))
        .needs(Some(Fix::Continue)),
        BotWait::UnknownStart => Hold::new(format!(
            "zerohead can’t tell what started this, so it does not begin. Write to {bot} again."
        ))
        .needs(None),
        BotWait::Updating => {
            Hold::new("zerohead is being updated. It starts by itself after that.")
        }
        BotWait::Paused => Hold::paused(bot),
        BotWait::LaneBusy { .. } => Hold::new(format!(
            "Waiting for what {bot} does before it. It starts by itself."
        )),
        BotWait::ThreadsBusy { .. } => {
            Hold::new("Waiting: three threads are working already. It starts by itself.")
        }
        BotWait::FolderInUse { .. } => Hold::new(format!(
            "Waiting: {bot} already works in the folder of this project. It starts by itself."
        )),
        BotWait::OwnerLimit { per_hour: 0, .. } => Hold::new(format!(
            "{bot} is set to answer no messages. {KEPT}."
        ))
        .needs(Some(Fix::PerHour)),
        BotWait::OwnerLimit { per_hour, until } => Hold::new(format!(
            "You sent {bot} {per_hour} messages in an hour, which is the limit. {KEPT} and answered {}.",
            after(*until, clock)
        )),
        BotWait::AutomaticLimit { per_hour, until } => Hold::new(format!(
            "{bot} worked {per_hour} times by itself in an hour, which is the limit. It goes on {}.",
            after(*until, clock)
        )),
        BotWait::SpendFault => Hold::new(
            "What was spent could not be recorded, so nothing starts until you have looked at it.",
        )
        .needs(Some(Fix::Spending)),
        BotWait::BudgetReached {
            budget_id: None, ..
        } => Hold::new(
            "The budget could not be checked, so nothing starts. It is tried again by itself.",
        ),
        BotWait::BudgetReached { budget_id, scope } => {
            let scope = scope.unwrap_or(BudgetScope::Agent);
            let whose = match scope {
                BudgetScope::Company => "The company’s monthly budget".to_owned(),
                BudgetScope::Team => "The team’s monthly budget".to_owned(),
                BudgetScope::Agent => format!("{bot}’s monthly budget"),
            };
            Hold::new(format!("{whose} is used up. {KEPT}."))
                .needs(Some(Fix::Budget(scope, budget_id.clone())))
        }
        BotWait::BudgetReserved { .. } => Hold::new(
            "Waiting for room in the budget. It starts when something else has ended.",
        ),
        BotWait::SandboxRequired => {
            let mut hold = Hold::new(sandbox_words(bot));
            hold.closed = true;
            hold
        }
        BotWait::NotConnected { adapter } => Hold::new(format!(
            "{} is not connected, so {bot} can’t answer. {KEPT}.",
            adapter_label(*adapter)
        ))
        .needs(Some(Fix::AgentTools)),
        BotWait::KeyMissing => Hold::new(format!(
            "OpenRouter is not set up on this computer, so {bot} can’t answer. {KEPT}."
        ))
        .needs(Some(Fix::OpenRouter)),
        BotWait::UsageFull { adapter, until } => Hold::new(format!(
            "{} has no usage left until {}. {KEPT} and answered then.",
            adapter_label(*adapter),
            clock.point(*until)
        )),
        BotWait::ComputerFull { .. } => Hold::new(
            "Waiting: this computer already runs as much at once as you allow. It starts by itself. You can change that in the app, under Settings, General.",
        ),
        BotWait::Unknown => Hold::new(
            "It could not be checked whether this may start. It is tried again by itself.",
        ),
    }
}

fn after(until: Option<i64>, clock: Clock<'_>) -> String {
    until.map_or_else(
        || "a little later".into(),
        |at| format!("after {}", clock.point(at)),
    )
}

/// The same in a few words, for the line under a bot's name.
pub fn wait_line(wait: &BotWait, clock: Clock<'_>) -> String {
    let until = |at: Option<i64>, words: &str| match at {
        Some(at) => format!("Waits until {}, {words}", clock.point(at)),
        None => format!("Waits, {words}"),
    };
    match wait {
        BotWait::NextPass => "Starts in a moment".into(),
        BotWait::RunLimit { .. } => "Stopped at its limit, waiting on you".into(),
        BotWait::UnknownStart => "Waiting on you".into(),
        BotWait::Updating => "Waits for the update".into(),
        BotWait::Paused => "Paused".into(),
        BotWait::LaneBusy { .. } => "Waits for its turn".into(),
        BotWait::ThreadsBusy { .. } | BotWait::ComputerFull { .. } => "Waits for room".into(),
        BotWait::FolderInUse { .. } => "Waits for the project folder".into(),
        BotWait::OwnerLimit { per_hour: 0, .. } => "Set to answer no messages".into(),
        BotWait::OwnerLimit { until: at, .. } => until(*at, "message limit"),
        BotWait::AutomaticLimit { until: at, .. } => until(*at, "hourly limit"),
        BotWait::SpendFault => "Held until you look at Spending".into(),
        BotWait::BudgetReached {
            budget_id: None, ..
        } => "Held, budget not checked".into(),
        BotWait::BudgetReached { scope, .. } => match scope {
            Some(BudgetScope::Company) => "Held, company budget used up".into(),
            Some(BudgetScope::Team) => "Held, team budget used up".into(),
            _ => "Held, budget used up".into(),
        },
        BotWait::BudgetReserved { .. } => "Waits for room in the budget".into(),
        BotWait::SandboxRequired => "Can’t chat without a sandbox".into(),
        BotWait::NotConnected { adapter } => {
            format!("{} is not connected", adapter_label(*adapter))
        }
        BotWait::KeyMissing => "OpenRouter is not set up".into(),
        BotWait::UsageFull { until: at, .. } => until(Some(*at), "no usage left"),
        BotWait::Unknown => "Waits, tried again soon".into(),
    }
}

/// Amber is for what needs the owner, so a wait that ends by itself is plain.
pub fn wait_needs_you(wait: &BotWait) -> bool {
    match wait {
        BotWait::RunLimit { .. }
        | BotWait::UnknownStart
        | BotWait::SpendFault
        | BotWait::SandboxRequired
        | BotWait::NotConnected { .. }
        | BotWait::KeyMissing => true,
        BotWait::BudgetReached { budget_id, .. } => budget_id.is_some(),
        BotWait::OwnerLimit { per_hour, .. } => *per_hour == 0,
        _ => false,
    }
}

/// How a line is marked: amber, water, finished or plain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Needs,
    Working,
    Done,
    Still,
}

pub fn thread_tone(state: ThreadState) -> Tone {
    match state {
        ThreadState::Needs | ThreadState::Failed => Tone::Needs,
        ThreadState::Working => Tone::Working,
        ThreadState::Done => Tone::Done,
        ThreadState::Waiting | ThreadState::Stopped | ThreadState::NotSent => Tone::Still,
    }
}

pub fn thread_word(state: ThreadState, unread: i64) -> &'static str {
    match state {
        ThreadState::Needs => "Needs you",
        ThreadState::Failed => "Failed",
        ThreadState::Working => "Working",
        ThreadState::Waiting => "Waiting",
        ThreadState::Stopped => "Stopped",
        ThreadState::NotSent => "Not sent",
        ThreadState::Done if unread > 0 => "Done, new",
        ThreadState::Done => "Done",
    }
}

/// Needs you and failed, working, waiting, stopped, done, and the newest first in each.
pub fn order_threads(threads: &mut [&BotThread]) {
    let rank = |state| match state {
        ThreadState::Needs | ThreadState::Failed => 0,
        ThreadState::Working => 1,
        // A draft waits too: it needs only the owner's Send.
        ThreadState::Waiting | ThreadState::NotSent => 2,
        ThreadState::Stopped => 3,
        ThreadState::Done => 4,
    };
    threads.sort_by_key(|thread| (rank(thread.state), std::cmp::Reverse(thread.last_at)));
}

/// "2 more · 1 needs you · 1 working".
pub fn hidden_words(hidden: &[&BotThread]) -> String {
    let count = |tone| {
        hidden
            .iter()
            .filter(|thread| thread_tone(thread.state) == tone)
            .count()
    };
    let mut parts = vec![format!("{} more", hidden.len())];
    match count(Tone::Needs) {
        0 => {}
        1 => parts.push("1 needs you".into()),
        more => parts.push(format!("{more} need you")),
    }
    match count(Tone::Working) {
        0 => {}
        more => parts.push(format!("{more} working")),
    }
    parts.join(" · ")
}

pub fn bot_tone(bot: &BotRow) -> Tone {
    match (bot.state, &bot.doing) {
        (BotState::Working, _) => Tone::Working,
        (BotState::Needs, _) => Tone::Needs,
        (BotState::Held, Some(BotDoing::Waits { wait })) if !wait_needs_you(wait) => Tone::Still,
        (BotState::Held, _) => Tone::Needs,
        _ => Tone::Still,
    }
}

/// What a bot does or waits for.
pub fn doing_words(doing: Option<&BotDoing>, clock: Clock<'_>) -> Option<String> {
    match doing? {
        BotDoing::Run { purpose, task, .. } => Some(match (purpose, task) {
            (Some(Purpose::Summary), _) => "Summing up older messages".into(),
            (Some(Purpose::Chat), _) => "Answering".into(),
            (_, Some(task)) if task.kind == TaskKind::Chat => "Answering".into(),
            (_, Some(task)) if !task.title.trim().is_empty() => task.title.trim().into(),
            _ => "Checking in".into(),
        }),
        BotDoing::Ask { title, .. } if title.trim().is_empty() => Some("Waiting on you".into()),
        BotDoing::Ask { title, .. } => Some(format!("Waiting on you: {}", title.trim())),
        BotDoing::Waits { wait } => Some(wait_line(wait, clock)),
    }
}

/// The state of a bot in words, for the top line of its chat.
pub fn bot_doing(bot: &BotRow, clock: Clock<'_>) -> String {
    doing_words(bot.doing.as_ref(), clock).unwrap_or_else(|| {
        match bot.state {
            BotState::Idle => "Idle",
            BotState::Working => "Working",
            // Without a request the only thing that waits is a change to one of its files.
            BotState::Needs => "Waiting on you: a change to its files, in the app",
            BotState::Held => "Held",
            BotState::Paused => "Paused",
            BotState::Archived => "Archived",
        }
        .into()
    })
}

fn preview_words(preview: Option<&BotPreview>) -> Option<String> {
    let preview = preview?;
    let text = preview.text.trim();
    if text.is_empty() {
        return match preview.kind {
            BotEntryKind::Owner => Some("You sent files"),
            BotEntryKind::Reply => Some("Answered"),
            BotEntryKind::Message => Some("Got a message"),
            BotEntryKind::Brought => Some("You brought something over"),
            BotEntryKind::Request => Some("Asks for your approval"),
            BotEntryKind::Card => Some("Shows a card"),
            BotEntryKind::Work => Some("Started work"),
            BotEntryKind::Handoff => Some("Asked another bot"),
            BotEntryKind::Result => Some("Got a result"),
            BotEntryKind::Summary => Some("Older messages summarised"),
            BotEntryKind::Reset => Some("Fresh start"),
            BotEntryKind::Failure => Some("Could not answer"),
            BotEntryKind::Notice | BotEntryKind::Note | BotEntryKind::TakenBack => None,
        }
        .map(str::to_owned);
    }
    Some(match preview.kind {
        BotEntryKind::Owner => format!("You: {text}"),
        BotEntryKind::Failure => format!("Could not answer: {text}"),
        _ => text.to_owned(),
    })
}

/// The line under a bot's name: what it does or waits for, or else the last thing said.
pub fn bot_line(bot: &BotRow, clock: Clock<'_>) -> String {
    let said = preview_words(bot.preview.as_ref());
    let word = match bot.state {
        BotState::Working | BotState::Needs | BotState::Held => return bot_doing(bot, clock),
        BotState::Paused => "Paused",
        BotState::Archived => "Archived",
        BotState::Idle if bot.closed.is_some() => "Read only",
        BotState::Idle => return said.unwrap_or_else(|| "Say hello".into()),
    };
    match said {
        Some(said) => format!("{word} · {said}"),
        None => word.into(),
    }
}

pub fn count_words(count: i64) -> String {
    if count > 99 {
        "99+".into()
    } else {
        count.to_string()
    }
}

/// "$0.02", "About $0.02", "At least $0.02" or "Price not known". Never $0 without a price.
pub fn cost_words(cost_e7: Option<i64>, unpriced: bool, estimated: bool) -> Option<String> {
    match cost_e7 {
        None => Some("Price not known".into()),
        Some(0) => unpriced.then(|| "Price not known".into()),
        Some(cost) => {
            let money = format_money_e7(cost);
            Some(if unpriced {
                format!("At least {money}")
            } else if estimated {
                format!("About {money}")
            } else {
                money
            })
        }
    }
}

/// Why a reply failed, as the end of a sentence, without words only a developer knows.
pub fn failure_words(run: &BotRun) -> String {
    match run.refusal {
        Some(RunRefusal::PromptTooLong) => {
            return "the message is too long for this bot’s tool. Shorten it or send it in parts."
                .into();
        }
        Some(RunRefusal::ToolUnsupported) => return "this bot’s tool can’t do that.".into(),
        None => {}
    }
    if let Some(ms) = run.ended_by_time {
        let minutes = (ms + 30_000) / 60_000;
        let unit = if minutes == 1 { "minute" } else { "minutes" };
        return format!("it reached {minutes} {unit}, the most a reply may take.");
    }
    let error = run.error.as_deref().unwrap_or("").trim();
    // With output of the tool, its first line says more than that it stopped.
    let said = match error.split_once(": ") {
        Some((head, tail))
            if !tail.trim().is_empty()
                && (head.starts_with("exited with code ")
                    || head == "killed by a signal"
                    || head == "the agent exited before it finished") =>
        {
            tail
        }
        _ => error,
    };
    let line = said
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("");
    if line.is_empty() {
        return match run.adapter {
            Some(adapter) => format!("{} gave no reason.", adapter_label(adapter)),
            None => "no reason was given.".into(),
        };
    }
    if line.ends_with(['.', '!', '?']) {
        line.into()
    } else {
        format!("{line}.")
    }
}

/// What became of an approval, or `None` while it is open.
pub fn approval_closed(approval: &Approval) -> Option<String> {
    if approval.status == ApprovalStatus::Pending {
        return None;
    }
    let title = match approval.title.trim() {
        "" => "The request",
        title => title,
    };
    // Closed by the app, as when its thread was archived: nobody said yes or no.
    if approval.decided_by.as_deref() == Some("system") {
        return Some(format!("Not answered: {title}"));
    }
    let word = if approval.status == ApprovalStatus::Approved {
        "approved"
    } else {
        "said no to"
    };
    let why = approval
        .reason
        .as_deref()
        .map(str::trim)
        .filter(|why| !why.is_empty())
        .map_or_else(String::new, |why| format!(" ({why})"));
    Some(format!("You {word}: {title}{why}"))
}

/// Why there is no summary, as the end of a sentence.
pub fn summary_problem(problem: SummaryProblem) -> &'static str {
    match problem {
        SummaryProblem::ToolUnsupported => {
            "this bot’s tool can’t promise to use no tools while it does that"
        }
        SummaryProblem::HourLimit => "the bot has used up its limit for this hour",
        SummaryProblem::TooLong => "the messages are too long for this bot’s tool",
        SummaryProblem::Empty => "the tool wrote nothing",
        SummaryProblem::TimedOut => "it took longer than ten minutes",
        SummaryProblem::Stopped => "it was stopped",
        SummaryProblem::Failed => "the tool failed",
    }
}

/// What a task that came from the chat does.
pub fn task_word(status: TaskStatus) -> (&'static str, Tone) {
    match status {
        TaskStatus::Backlog | TaskStatus::Todo => ("Waiting", Tone::Still),
        TaskStatus::InProgress => ("Working", Tone::Working),
        TaskStatus::InReview => ("In review, waiting on you", Tone::Needs),
        TaskStatus::Blocked => ("Waiting on you", Tone::Needs),
        TaskStatus::Done => ("Finished", Tone::Still),
        TaskStatus::Cancelled => ("Stopped", Tone::Still),
    }
}

/// What is still open in a thread, as the end of "It still has ...".
pub fn open_words(open: &BotOpenWork) -> String {
    let part = |count: i64, one: &str, more: &str| {
        (count > 0).then(|| format!("{count} {}", if count == 1 { one } else { more }))
    };
    let parts: Vec<String> = [
        part(
            open.running,
            "answer or piece of work going",
            "answers or pieces of work going",
        ),
        part(
            open.waiting,
            "message waiting for an answer",
            "messages waiting for an answer",
        ),
        part(open.asks, "question for you", "questions for you"),
    ]
    .into_iter()
    .flatten()
    .collect();
    match parts.as_slice() {
        [] => "something open".into(),
        [one] => one.clone(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

/// One point on each line, without the marks of a list.
pub fn start_points(text: &str) -> Vec<String> {
    text.lines()
        .map(|line| {
            let line = line.trim();
            let bare = line
                .strip_prefix(['-', '*', '•'])
                .filter(|rest| rest.starts_with(char::is_whitespace));
            let numbered = || {
                let digits = line.bytes().take_while(u8::is_ascii_digit).count();
                line[digits..]
                    .strip_prefix(['.', ')'])
                    .filter(|rest| digits > 0 && rest.starts_with(char::is_whitespace))
            };
            bare.or_else(numbered).unwrap_or(line).trim().to_owned()
        })
        .filter(|line| !line.is_empty())
        .collect()
}

/// The start of a thread, as its screen shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Start {
    /// The bot started it with this brief.
    Brief(String),
    /// It starts with a summary once something is written.
    Unsent,
    Writing,
    Ready(Vec<String>),
    Failed(&'static str),
    Without,
}

pub fn thread_start(start: &zerohead_core::BotStart, written: bool) -> Option<Start> {
    use zerohead_core::SummaryState;
    let text = start.text.as_deref().unwrap_or("").trim();
    match start.source {
        ContextSource::Brief => return Some(Start::Brief(text.into())),
        ContextSource::None => return start.can_return.then_some(Start::Without),
        ContextSource::Summary | ContextSource::Owner if !text.is_empty() => {
            return Some(Start::Ready(start_points(text)));
        }
        ContextSource::Summary | ContextSource::Owner => {}
    }
    Some(match &start.summary {
        Some(summary)
            if matches!(
                summary.state,
                SummaryState::Failed | SummaryState::Stopped | SummaryState::Late
            ) =>
        {
            let problem = summary.problem.unwrap_or(match summary.state {
                SummaryState::Stopped => SummaryProblem::Stopped,
                _ => SummaryProblem::Failed,
            });
            Start::Failed(summary_problem(problem))
        }
        None if !written => Start::Unsent,
        _ => Start::Writing,
    })
}

/// Whether the owner can answer this in the chat with words or one of its options.
pub fn is_question(kind: InboxItemKind) -> bool {
    matches!(
        kind,
        InboxItemKind::Question | InboxItemKind::Decision | InboxItemKind::ActionNeeded
    )
}

/// The first line of a message, as the name of the task made from it.
pub fn task_title(text: &str) -> String {
    let line = text
        .lines()
        .map(|line| {
            line.trim()
                .trim_start_matches(|ch: char| "#>*-".contains(ch) || ch.is_whitespace())
        })
        .find(|line| !line.is_empty())
        .unwrap_or("Follow up from the chat");
    if line.chars().count() > 80 {
        format!("{}…", line.chars().take(79).collect::<String>())
    } else {
        line.into()
    }
}

/// "64,000".
pub fn grouped(count: usize) -> String {
    let digits = count.to_string();
    let mut out = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// "Claude Code · Opus 5.6", from the run that answered.
pub fn run_model(run: &BotRun, catalogs: &crate::models::ModelCatalogs) -> String {
    let mut parts = Vec::new();
    if let Some(adapter) = run.adapter {
        parts.push(adapter_label(adapter).to_owned());
        if let Some(model) = &run.model {
            parts.push(model_name(adapter, model, catalogs));
        }
    }
    parts.join(" · ")
}

pub fn model_name(
    adapter: AdapterKind,
    model: &str,
    catalogs: &crate::models::ModelCatalogs,
) -> String {
    let models = catalogs.harness_catalog(adapter).models;
    if crate::models::resolve_model(&models, model).is_none()
        && let Some(slug) = model.strip_prefix("openrouter/")
    {
        return crate::models::openrouter_display_label(&catalogs.openrouter_models(), slug);
    }
    crate::models::model_display_label(adapter, &models, model)
}

/// "8 seconds", "3 minutes".
pub fn duration(ms: i64) -> String {
    let seconds = (ms.max(0) + 500) / 1000;
    let (count, unit) = if seconds < 60 {
        (seconds, "second")
    } else {
        ((seconds + 30) / 60, "minute")
    };
    let end = if count == 1 { "" } else { "s" };
    format!("{count} {unit}{end}")
}
