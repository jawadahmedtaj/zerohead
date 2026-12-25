//! Chats (`plan/51` §3 to §4.2, API level 73): the bots with their threads, one conversation, and
//! everything the owner does there. `words.rs` says it, `calls.rs` asks for it, `keys.rs` takes the
//! keys, `forms.rs` has the questions and `render.rs` draws.
//!
//! The computer sends IDs and numbers when something changed. Chats then asks for that bot alone,
//! and an open conversation for its newest entries. Only the visibility notice is renewed.

mod asked;
mod asked_words;
mod calls;
mod edit;
mod forms;
mod keys;
mod live;
mod render;
#[cfg(test)]
mod tests;
mod words;
mod work;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};

use zerohead_core::{
    Agent, AgentId, Approval, BotChatsListResult, BotChatsSendParams, BotConversation,
    BotEntriesPage, BotEntry, BotEntryKind, BotRow, BotSearchHit, BotState, BotThread, BudgetId,
    BudgetScope, CHAT_MESSAGE_CHARS, CompanyId, ErrorCode, InboxItem, RunId, RunLogEntry, TaskId,
    ThreadFrom, ThreadState, TitleSource, UiBlockRecord,
};

use calls::WhyWhole;
pub use calls::{Answer, Ask, Got, Place, Request, Trouble, execute};
use edit::Edit;
pub use edit::is_new_line;
pub(crate) use forms::Over;
use render::{ItemId, Laid};
pub use render::{keybar, render};
pub use words::Clock;
pub(crate) use words::grouped;
use words::{Hold, THREADS_SHOWN};

pub const BOT_CHATS_API_LEVEL: u32 = zerohead_core::BOT_CHATS_API_LEVEL;

/// Counts screens, so an answer for one that is gone finds nobody.
static SCREENS: AtomicU64 = AtomicU64::new(1);

/// How many unread entries may lie before the end and still be on the first page.
const NEWEST_HOLDS: i64 = 40;

/// What else the screen needs to know. It is read and never changed here.
#[derive(Clone, Copy)]
pub struct Facts<'a> {
    pub api_level: u32,
    pub company_id: &'a CompanyId,
    pub harnesses: &'a [zerohead_core::harness::HarnessInfo],
    pub agents: &'a [Agent],
    pub catalogs: &'a crate::models::ModelCatalogs,
    pub run_logs: &'a HashMap<RunId, Vec<RunLogEntry>>,
    /// The names of agents, archived and deleted ones included.
    pub company: &'a crate::state::CompanyData,
    pub connected: bool,
    pub clock: Clock<'a>,
}

impl Facts<'_> {
    fn work(&self) -> bool {
        self.api_level >= zerohead_core::CHAT_WORK_API_LEVEL
    }
    fn parity(&self) -> bool {
        self.api_level >= zerohead_core::CHAT_PARITY_API_LEVEL
    }
    fn handoffs(&self) -> bool {
        self.api_level >= crate::handoffs::HANDOFFS_API_LEVEL
    }
    fn name(&self, id: &AgentId) -> String {
        self.company
            .known()
            .find(|agent| &agent.id == id)
            .map_or_else(
                || "Another bot".into(),
                |agent| crate::memory_ui::clean(&agent.name),
            )
    }
}

/// What a key or an answer leads to.
#[derive(Debug, Default, PartialEq)]
pub struct Step {
    pub asks: Vec<Ask>,
    pub outside: Option<Outside>,
}

impl Step {
    fn ask(ask: Ask) -> Self {
        Self {
            asks: vec![ask],
            outside: None,
        }
    }

    fn asks(asks: Vec<Ask>) -> Self {
        Self {
            asks,
            outside: None,
        }
    }

    fn go(outside: Outside) -> Self {
        Self {
            asks: Vec::new(),
            outside: Some(outside),
        }
    }
}

/// A place or a dialog of another screen.
#[derive(Debug, Clone, PartialEq)]
pub enum Outside {
    /// Today's dialog with its confirmation.
    Approve(Box<Approval>),
    Budget {
        scope: BudgetScope,
        budget: Option<BudgetId>,
        agent: AgentId,
    },
    Task(TaskId),
    Spending,
    AgentTools,
    OpenRouter,
    /// Settings: who may ask whom.
    Handoffs,
    /// The log of a reply, to say what the bot did.
    Log(RunId),
    /// The same for all runs of what one bot asked another.
    Logs(Vec<RunId>),
    /// Today's overlays for cards and files.
    Cards,
    Files,
}

/// A line of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RowId {
    Bot(AgentId),
    Thread(AgentId, TaskId),
    /// The toggle of a bot with more than three threads.
    More(AgentId),
    Hit(usize),
    MoreHits,
}

/// What is looked for: names at once, and messages when Enter is pressed.
#[derive(Debug, Clone, Default)]
pub struct Find {
    pub text: Edit,
    pub typing: bool,
    /// The words the messages were searched for.
    pub asked: Option<String>,
    pub hits: Vec<BotSearchHit>,
    pub next: Option<String>,
    pub busy: bool,
    pub trouble: Option<String>,
}

/// The archived threads of a bot.
#[derive(Debug, Clone)]
pub struct Archived {
    pub agent: AgentId,
    pub threads: Option<Vec<BotThread>>,
    pub at: usize,
    pub trouble: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Quote {
    pub seq: i64,
    pub from_owner: bool,
    pub text: String,
}

/// What was written in a conversation and not sent.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Draft {
    pub text: Edit,
    pub quote: Option<Quote>,
}

impl Draft {
    fn is_empty(&self) -> bool {
        self.text.is_empty() && self.quote.is_none()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutState {
    /// It goes when the one before it is there.
    Queued,
    Sending,
    Failed(String),
}

/// A message on its way. It keeps its key for its whole life, so sending it again after a lost
/// answer never writes it twice.
#[derive(Debug, Clone)]
pub struct Out {
    pub key: String,
    pub task: TaskId,
    pub generation: i64,
    pub body: String,
    pub quote: Option<Quote>,
    pub at: i64,
    /// The last entry when it was sent: its own comes after this one.
    pub after: i64,
    pub state: OutState,
}

/// Where the first row on the screen is, so nothing above or below it moves the line being read.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Anchor {
    item: ItemId,
    /// Rows from the start of its words. Negative: in the day or the space above them.
    offset: isize,
}

/// The conversation on the screen.
#[derive(Debug, Clone)]
pub struct Open {
    pub agent: AgentId,
    /// Unset until the main chat was made.
    pub task: Option<TaskId>,
    pub chat: Option<BotConversation>,
    pub entries: Vec<BotEntry>,
    pub has_before: bool,
    pub has_after: bool,
    revision: i64,
    /// The first page is here.
    pub loaded: bool,
    /// Where to look once it is.
    at: Option<i64>,
    asking_newest: bool,
    /// Something changed while the newest entries were on their way.
    again: bool,
    asking_older: bool,
    asking_newer: bool,
    /// The place of the "New" line, fixed while the chat is open.
    first_new: Option<i64>,
    /// The entry the keys are about.
    pub(crate) chosen: Option<ItemId>,
    anchor: Option<Anchor>,
    follow: bool,
    /// The last entry that was on the screen.
    seen: i64,
    /// What the computer was told of that.
    told: i64,
    /// All words of long entries that were asked for.
    whole: HashMap<i64, String>,
    /// Folded lines that are open: summaries, and the start of a thread.
    unfolded: HashSet<ItemId>,
    /// The reply whose steps are shown.
    steps: Option<RunId>,
    /// The last entry when he changed what the thread starts from.
    changed_at: Option<i64>,
    /// There is nothing to show any more, and why.
    pub gone: Option<String>,
    live: live::Live,
}

impl Open {
    fn has_messages(&self) -> bool {
        self.entries
            .iter()
            .any(|entry| entry.kind != BotEntryKind::Reset)
    }

    fn new(agent: AgentId, task: Option<TaskId>, at: Option<i64>) -> Self {
        Self {
            agent,
            task,
            chat: None,
            entries: Vec::new(),
            has_before: false,
            has_after: false,
            revision: 0,
            loaded: false,
            at,
            asking_newest: false,
            again: false,
            asking_older: false,
            asking_newer: false,
            first_new: None,
            chosen: None,
            anchor: None,
            follow: true,
            seen: 0,
            told: 0,
            whole: HashMap::new(),
            unfolded: HashSet::new(),
            steps: None,
            changed_at: None,
            gone: None,
            live: live::Live::default(),
        }
    }

    pub fn entry(&self, seq: i64) -> Option<&BotEntry> {
        self.entries.iter().find(|entry| entry.seq == seq)
    }

    fn is_main(&self) -> bool {
        self.chat.as_ref().is_none_or(|chat| chat.is_main)
    }

    fn last_seq(&self) -> i64 {
        self.chat.as_ref().map_or(0, |chat| chat.last_seq)
    }

    /// All the words that are here of an entry.
    fn words_of<'a>(&'a self, entry: &'a BotEntry) -> &'a str {
        self.whole
            .get(&entry.seq)
            .map(String::as_str)
            .or(entry.text.as_deref())
            .unwrap_or("")
    }

    /// Puts a page next to what is there. They touch, or the page takes its place.
    fn join(&mut self, page: BotEntriesPage, replace: bool) {
        let newer = page.revision >= self.revision;
        let ends = |list: &[BotEntry]| Some((list.first()?.seq, list.last()?.seq));
        let touch = match (ends(&self.entries), ends(&page.entries)) {
            (Some((from, to)), Some((first, last))) => first <= to + 1 && last >= from - 1,
            _ => false,
        };
        if !touch {
            if replace || self.entries.is_empty() {
                self.entries = page.entries;
                self.has_before = page.has_before;
                self.has_after = page.has_after;
            } else if !page.entries.is_empty() {
                self.has_after = true;
            }
        } else if let (Some((from, to)), Some((first, last))) =
            (ends(&self.entries), ends(&page.entries))
        {
            if first <= from {
                self.has_before = page.has_before;
            }
            if last >= to {
                self.has_after = page.has_after;
            }
            self.merge(page.entries);
        }
        if newer {
            self.revision = page.revision;
            self.set_chat(page.chat);
        }
    }

    fn merge(&mut self, entries: Vec<BotEntry>) {
        for entry in entries {
            match self
                .entries
                .binary_search_by_key(&entry.seq, |known| known.seq)
            {
                Ok(at) => self.entries[at] = entry,
                Err(at) => self.entries.insert(at, entry),
            }
        }
    }

    fn set_chat(&mut self, chat: BotConversation) {
        if self.task.as_ref() == Some(&chat.task_id)
            && self
                .chat
                .as_ref()
                .is_none_or(|current| chat.generation >= current.generation)
        {
            if self
                .chat
                .as_ref()
                .and_then(|current| current.reply.as_ref())
                .map(|r| &r.id)
                != chat.reply.as_ref().map(|r| &r.id)
            {
                self.live = live::Live::default();
            }
            self.told = self.told.max(chat.last_read_seq);
            self.chat = Some(chat);
        }
    }
}

#[derive(Debug, Clone)]
pub struct Chats {
    screen: u64,
    looking: live::Looking,
    pub loaded: bool,
    /// `false`: the computer could not prepare chats.
    pub ready: bool,
    pub bots: Vec<BotRow>,
    revision: i64,
    asking_list: bool,
    /// Bots that changed since they were asked for.
    stale: HashSet<AgentId>,
    stale_all: bool,
    pub list_trouble: Option<String>,
    pub row: Option<RowId>,
    unfolded: HashSet<AgentId>,
    pub find: Option<Find>,
    pub archived: Option<Archived>,
    pub open: Option<Open>,
    /// What one bot asked another, opened over the chat. The last one is on the screen.
    asked: Vec<asked::Page>,
    /// Where Esc leads from an opened thread.
    back: Vec<(AgentId, Option<TaskId>, Option<i64>)>,
    drafts: HashMap<TaskId, Draft>,
    out: Vec<Out>,
    /// The message box has the keys.
    pub writing: bool,
    pub(crate) over: Option<Over>,
    pub said: Option<String>,
    pub trouble: Option<String>,
    /// Enter and Space do nothing until another key: they are still the press that did something.
    held: bool,
    pub(crate) sent_by_enter: bool,
    /// Something small was sent and not answered.
    busy: bool,
    /// Wait until the computer has applied the tool and Answer only before sending.
    saving_options: Option<TaskId>,
    laid: RefCell<Laid>,
}

impl Default for Chats {
    fn default() -> Self {
        Self {
            looking: live::Looking::default(),
            screen: SCREENS.fetch_add(1, Ordering::Relaxed),
            loaded: false,
            ready: true,
            bots: Vec::new(),
            revision: 0,
            asking_list: false,
            stale: HashSet::new(),
            stale_all: false,
            list_trouble: None,
            row: None,
            unfolded: HashSet::new(),
            find: None,
            archived: None,
            open: None,
            asked: Vec::new(),
            back: Vec::new(),
            drafts: HashMap::new(),
            out: Vec::new(),
            writing: false,
            over: None,
            said: None,
            trouble: None,
            held: false,
            sent_by_enter: false,
            busy: false,
            saving_options: None,
            laid: RefCell::default(),
        }
    }
}

fn new_key() -> String {
    zerohead_core::CommentId::new().to_string()
}

/// The lead, then the pinned ones, then the newest, as the computer sorts them.
fn sort_bots(bots: &mut [BotRow]) {
    bots.sort_by(|a, b| {
        (b.lead, b.pinned, b.last_at.unwrap_or(0))
            .cmp(&(a.lead, a.pinned, a.last_at.unwrap_or(0)))
            .then_with(|| a.name.cmp(&b.name))
    });
}

/// One line of a message, short enough for a quote.
fn quote_words(text: &str) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() {
        "Your files".into()
    } else {
        text.chars().take(200).collect()
    }
}

/// What stands above the message box.
struct Status {
    words: String,
    tone: words::Tone,
    fix: Option<words::Fix>,
}

impl Chats {
    pub fn request(&self, company_id: &CompanyId, ask: Ask) -> Request {
        Request {
            screen: self.screen,
            company_id: company_id.clone(),
            ask,
        }
    }

    /// The owner types here, so no key may leave the screen.
    pub fn is_capturing_text(&self) -> bool {
        self.writing || self.over.is_some() || self.find.as_ref().is_some_and(|find| find.typing)
    }

    pub fn bot(&self, agent: &AgentId) -> Option<&BotRow> {
        self.bots.iter().find(|bot| &bot.agent_id == agent)
    }

    fn thread(&self, task: &TaskId) -> Option<(&BotRow, &BotThread)> {
        self.bots.iter().find_map(|bot| {
            bot.threads
                .iter()
                .find(|thread| &thread.task_id == task)
                .map(|thread| (bot, thread))
        })
    }

    fn bot_name(&self, agent: &AgentId) -> String {
        self.bot(agent)
            .map_or_else(|| "The bot".into(), |bot| bot.name.clone())
    }

    // ---- Loading ----

    /// What opening the screen asks for. Only what changed while it was not looked at.
    pub fn enter(&mut self) -> Vec<Ask> {
        if !self.loaded {
            self.stale_all = true;
        }
        let mut asks = self.ask_list();
        asks.extend(self.ask_newest_if_stale());
        asks.extend(self.ask_page_if_stale());
        asks
    }

    /// Everything on the screen once more: `r`, or after events were lost.
    pub fn reload(&mut self) -> Vec<Ask> {
        self.lost_subscription();
        // What was on its way when the connection went will not come.
        self.asking_list = false;
        self.stale_all = true;
        self.busy = false;
        self.saving_options = None;
        self.list_trouble = None;
        let mut asks = self.ask_list();
        if let Some(open) = self.open.as_mut() {
            open.asking_newest = false;
            open.asking_older = false;
            open.asking_newer = false;
            if open.gone.is_none() {
                asks.extend(self.load_open());
            }
        }
        if let Some(archived) = &self.archived {
            asks.push(Ask::Archived(archived.agent.clone()));
        }
        self.lost_pages();
        asks.extend(self.ask_page_if_stale());
        asks
    }

    fn ask_list(&mut self) -> Vec<Ask> {
        if self.asking_list || (!self.stale_all && self.stale.is_empty()) {
            return Vec::new();
        }
        self.asking_list = true;
        // A company without chats is asked for whole: there is nothing to add to.
        if std::mem::take(&mut self.stale_all) || !self.loaded || !self.ready {
            self.stale.clear();
            return vec![Ask::List(None)];
        }
        let mut agents: Vec<AgentId> = self.stale.drain().collect();
        agents.sort();
        vec![Ask::List(Some(agents))]
    }

    /// The first page of the open conversation, or its newest entries when it has one.
    fn load_open(&mut self) -> Vec<Ask> {
        let Some(open) = self.open.as_mut() else {
            return Vec::new();
        };
        let Some(task) = open.task.clone() else {
            open.asking_newest = true;
            return vec![Ask::Open(open.agent.clone())];
        };
        if open.asking_newest {
            open.again = true;
            return Vec::new();
        }
        open.asking_newest = true;
        let place = if open.loaded {
            Place::Newest {
                // Read further back: only what is here is looked at again.
                known_to: open
                    .entries
                    .last()
                    .filter(|_| !open.has_after)
                    .map(|entry| entry.seq),
            }
        } else if let Some(seq) = open.at {
            Place::Around(seq)
        } else {
            Place::Newest { known_to: None }
        };
        vec![Ask::Page { task, place }]
    }

    fn ask_newest_if_stale(&mut self) -> Vec<Ask> {
        let Some(open) = self.open.as_mut().filter(|open| open.again) else {
            return Vec::new();
        };
        // It is asked again when the answer that is on its way has come.
        if open.asking_newest {
            return Vec::new();
        }
        open.again = false;
        self.load_open()
    }

    // ---- What the computer says ----

    /// One bot changed. It is asked for again, now or when the screen is opened.
    pub fn hear_bot(&mut self, agent: &AgentId, shown: bool) -> Vec<Ask> {
        if !self.loaded && !self.asking_list {
            return Vec::new();
        }
        self.stale.insert(agent.clone());
        if shown { self.ask_list() } else { Vec::new() }
    }

    /// An agent changed: its row, and what its open chat says about the model and writing.
    pub fn hear_agent(&mut self, agent: &AgentId, shown: bool) -> Vec<Ask> {
        let mut asks = self.hear_bot(agent, shown);
        if let Some(open) = self
            .open
            .as_mut()
            .filter(|open| &open.agent == agent && open.gone.is_none() && open.task.is_some())
        {
            open.again = true;
            if shown {
                asks.extend(self.ask_newest_if_stale());
            }
        }
        asks
    }

    /// Something that can hold or free any bot.
    pub fn hear_all(&mut self, shown: bool) -> Vec<Ask> {
        if !self.loaded && !self.asking_list {
            return Vec::new();
        }
        self.stale_all = true;
        if shown { self.ask_list() } else { Vec::new() }
    }

    /// Events were lost while another screen was open.
    pub fn lost_events(&mut self) {
        self.lost_subscription();
        self.asking_list = false;
        self.busy = false;
        self.saving_options = None;
        self.stale_all = true;
        self.lost_pages();
        if let Some(open) = self.open.as_mut() {
            open.asking_newest = false;
            open.asking_older = false;
            open.asking_newer = false;
            open.again = open.gone.is_none();
        }
    }

    pub fn hear_chat(
        &mut self,
        agent: &AgentId,
        task: Option<&TaskId>,
        revision: i64,
        shown: bool,
    ) -> Vec<Ask> {
        let mut asks = Vec::new();
        if revision > self.revision || self.asking_list {
            asks.extend(self.hear_bot(agent, shown));
        }
        if let Some(open) = self.open.as_mut()
            && task.is_some()
            && open.task.as_ref() == task
            && open.gone.is_none()
            && (revision > open.revision || open.asking_newest)
        {
            open.again = true;
            if shown {
                asks.extend(self.ask_newest_if_stale());
            }
        }
        asks
    }

    pub fn hear_approval(&mut self, approval: &Approval) {
        let Some(open) = self.open.as_mut() else {
            return;
        };
        for entry in &mut open.entries {
            if entry.approval_id.as_ref() == Some(&approval.id) {
                entry.approval = Some(Box::new(approval.clone()));
            }
        }
    }

    pub fn hear_card(&mut self, block: &UiBlockRecord) {
        let Some(open) = self.open.as_mut() else {
            return;
        };
        for entry in &mut open.entries {
            if let Some(card) = entry.card.as_mut().filter(|card| card.id == block.id) {
                **card = block.clone();
            }
        }
    }

    pub fn active_task(&self) -> Option<&TaskId> {
        self.open.as_ref().and_then(|open| open.task.as_ref())
    }

    /// The files of the open conversation, the newest first.
    pub fn attachments(&self) -> Vec<zerohead_core::Attachment> {
        self.open
            .iter()
            .flat_map(|open| open.entries.iter().rev())
            .flat_map(|entry| entry.attachments.iter().cloned())
            .collect()
    }

    /// The cards of the open conversation: the chosen one first, then the newest.
    pub fn cards(&self) -> Vec<UiBlockRecord> {
        let Some(open) = &self.open else {
            return Vec::new();
        };
        let chosen = match open.chosen {
            Some(ItemId::Entry(seq)) => open.entry(seq).and_then(|entry| entry.card.as_deref()),
            _ => None,
        };
        chosen
            .into_iter()
            .chain(
                open.entries
                    .iter()
                    .rev()
                    .filter_map(|entry| entry.card.as_deref())
                    .filter(|card| chosen.is_none_or(|first| first.id != card.id)),
            )
            .cloned()
            .collect()
    }

    /// What was on the screen long enough to count as read. Called by the clock of the program;
    /// it only looks at what was drawn, and asks when there is something new to tell.
    pub fn poll(&mut self) -> Vec<Ask> {
        let shown = std::mem::take(&mut self.laid.get_mut().read_through);
        let Some(open) = self.open.as_mut() else {
            return Vec::new();
        };
        open.seen = open.seen.max(shown);
        let (Some(task), Some(chat)) = (&open.task, &open.chat) else {
            return Vec::new();
        };
        if shown <= open.told.max(chat.last_read_seq) {
            return Vec::new();
        }
        open.told = shown;
        vec![Ask::Read {
            task: task.clone(),
            through: shown,
        }]
    }

    // ---- Opening and leaving ----

    fn open_chat(&mut self, agent: &AgentId, task: Option<TaskId>, at: Option<i64>) -> Vec<Ask> {
        let mut asks = self.leave_chat();
        self.archived = None;
        let row = self.bot(agent);
        let task = task.or_else(|| row.and_then(|bot| bot.task_id.clone()));
        if task.is_none()
            && let Some(bot) = row.filter(|bot| bot.closed.is_some())
        {
            self.said = Some(format!("Nothing was said with {} here.", bot.name));
            return asks;
        }
        // Unread messages further back than a page: it starts where they do.
        let (unread, last, read) = task
            .as_ref()
            .and_then(|task| {
                let thread = self.thread(task).map(|(_, thread)| thread);
                match (thread, row.filter(|bot| bot.task_id.as_ref() == Some(task))) {
                    (Some(thread), _) => {
                        Some((thread.unread, thread.last_seq, thread.last_read_seq))
                    }
                    (None, Some(bot)) => Some((bot.unread, bot.last_seq, bot.last_read_seq)),
                    _ => None,
                }
            })
            .unwrap_or((0, 0, 0));
        let first_unread = (unread > 0 && last - read > NEWEST_HOLDS).then_some(read + 1);
        let mut open = Open::new(agent.clone(), task, at.or(first_unread));
        open.follow = at.is_none();
        self.open = Some(open);
        // Only a place he asked for is shown as found.
        if at.is_none()
            && let Some(open) = self.open.as_mut()
        {
            open.first_new = first_unread;
        }
        asks.extend(self.load_open());
        asks
    }

    /// Closes the conversation. Its draft stays, and what was read is told.
    fn leave_chat(&mut self) -> Vec<Ask> {
        let asks = self.poll();
        self.open = None;
        self.asked.clear();
        self.writing = false;
        self.sent_by_enter = false;
        self.over = None;
        self.said = None;
        self.trouble = None;
        *self.laid.get_mut() = Laid::default();
        asks
    }

    /// The list, from wherever he is.
    pub fn show_list(&mut self) -> Vec<Ask> {
        self.back.clear();
        self.archived = None;
        if self.open.is_some() {
            self.go_back()
        } else {
            self.find = None;
            Vec::new()
        }
    }

    fn go_back(&mut self) -> Vec<Ask> {
        match self.back.pop() {
            Some((agent, task, at)) => self.open_chat(&agent, task, at),
            None => {
                if let Some(open) = &self.open {
                    let main = self.bot(&open.agent).and_then(|bot| bot.task_id.as_ref());
                    let row = match &open.task {
                        Some(task) if Some(task) != main && self.thread(task).is_some() => {
                            RowId::Thread(open.agent.clone(), task.clone())
                        }
                        _ => RowId::Bot(open.agent.clone()),
                    };
                    // A found message is still what he was looking at.
                    if !matches!(self.row, Some(RowId::Hit(_))) {
                        self.row = Some(row);
                    }
                }
                self.leave_chat()
            }
        }
    }

    /// Opens a conversation from this one, with the way back.
    fn follow_to(&mut self, agent: AgentId, task: Option<TaskId>) -> Vec<Ask> {
        if let Some(open) = &self.open {
            let at = match open.chosen {
                Some(ItemId::Entry(seq)) if !open.follow => Some(seq),
                _ => None,
            };
            self.back.push((open.agent.clone(), open.task.clone(), at));
        }
        self.open_chat(&agent, task, None)
    }

    // ---- The list ----

    /// Whether a thread is in the list. An empty one is there while it is open or holds a draft,
    /// so a new thread that led to nothing leaves nothing behind.
    fn is_listed(&self, thread: &BotThread) -> bool {
        thread.state != ThreadState::NotSent
            || thread.title_source == TitleSource::Owner
            || self.active_task() == Some(&thread.task_id)
            || self
                .drafts
                .get(&thread.task_id)
                .is_some_and(|draft| !draft.is_empty())
    }

    /// The threads that are shown under a bot, and those behind the toggle.
    fn threads_of<'a>(&self, bot: &'a BotRow) -> (Vec<&'a BotThread>, Vec<&'a BotThread>) {
        let mut threads: Vec<&BotThread> =
            bot.threads.iter().filter(|t| self.is_listed(t)).collect();
        words::order_threads(&mut threads);
        let mut at = 0;
        let (shown, hidden): (Vec<_>, Vec<_>) = threads.into_iter().partition(|thread| {
            at += 1;
            at <= THREADS_SHOWN || self.active_task() == Some(&thread.task_id)
        });
        if self.unfolded.contains(&bot.agent_id) {
            let mut all: Vec<&BotThread> = shown.iter().chain(&hidden).copied().collect();
            words::order_threads(&mut all);
            return (all, hidden);
        }
        (shown, hidden)
    }

    /// The lines of the list that can be chosen, in order.
    pub fn rows(&self) -> Vec<RowId> {
        let mut rows = Vec::new();
        let wanted = self
            .find
            .as_ref()
            .map(|find| find.text.text.trim().to_lowercase())
            .filter(|text| !text.is_empty());
        for bot in &self.bots {
            let id = &bot.agent_id;
            let Some(wanted) = &wanted else {
                rows.push(RowId::Bot(id.clone()));
                let (shown, hidden) = self.threads_of(bot);
                rows.extend(
                    shown
                        .iter()
                        .map(|thread| RowId::Thread(id.clone(), thread.task_id.clone())),
                );
                if !hidden.is_empty() {
                    rows.push(RowId::More(id.clone()));
                }
                continue;
            };
            if bot.name.to_lowercase().contains(wanted) {
                rows.push(RowId::Bot(id.clone()));
            }
            let mut threads: Vec<&BotThread> = bot
                .threads
                .iter()
                .filter(|t| self.is_listed(t) && t.title.to_lowercase().contains(wanted))
                .collect();
            words::order_threads(&mut threads);
            rows.extend(
                threads
                    .iter()
                    .map(|thread| RowId::Thread(id.clone(), thread.task_id.clone())),
            );
        }
        if let Some(find) = &self.find {
            rows.extend((0..find.hits.len()).map(RowId::Hit));
            if find.next.is_some() {
                rows.push(RowId::MoreHits);
            }
        }
        rows
    }

    /// The chosen line, or the first one when it is gone.
    fn chosen_row(&self) -> Option<RowId> {
        let rows = self.rows();
        match &self.row {
            Some(row) if rows.contains(row) => Some(row.clone()),
            Some(RowId::Thread(agent, _) | RowId::More(agent)) => {
                let bot = RowId::Bot(agent.clone());
                rows.iter()
                    .find(|row| **row == bot)
                    .or(rows.first())
                    .cloned()
            }
            _ => rows.first().cloned(),
        }
    }

    fn apply_list(&mut self, asked: Option<Vec<AgentId>>, list: BotChatsListResult) {
        self.ready = list.ready;
        self.list_trouble = None;
        match asked {
            Some(asked) if self.loaded && list.ready => {
                // An answer that was overtaken says less than what is there.
                if list.revision < self.revision {
                    return;
                }
                let lead = list.bots.iter().any(|bot| bot.lead);
                self.bots.retain(|bot| !asked.contains(&bot.agent_id));
                if lead {
                    self.bots.iter_mut().for_each(|bot| bot.lead = false);
                }
                self.bots.extend(list.bots);
                sort_bots(&mut self.bots);
            }
            _ => self.bots = list.bots,
        }
        self.revision = self.revision.max(list.revision);
        self.loaded = true;
    }

    fn put_bot(&mut self, bot: BotRow) {
        if bot.lead {
            self.bots.iter_mut().for_each(|known| known.lead = false);
        }
        self.bots.retain(|known| known.agent_id != bot.agent_id);
        self.bots.push(bot);
        sort_bots(&mut self.bots);
    }

    // ---- Messages on their way ----

    fn draft(&self, task: &TaskId) -> Option<&Draft> {
        self.drafts.get(task).filter(|draft| !draft.is_empty())
    }

    /// Puts words back into the box, before what is written there now.
    fn put_back(&mut self, task: &TaskId, text: String, quote: Option<Quote>) {
        let draft = self.drafts.entry(task.clone()).or_default();
        let text = if draft.text.is_empty() {
            text
        } else {
            format!("{text}\n\n{}", draft.text.text)
        };
        draft.text = Edit::new(text);
        draft.quote = draft.quote.take().or(quote);
        self.writing = self.active_task() == Some(task);
    }

    /// Sends what is written in the open conversation. The draft stays when it cannot go.
    fn send(&mut self, text: &str, facts: &Facts<'_>) -> Vec<Ask> {
        let Some((task, generation, after)) = self.open.as_ref().and_then(|open| {
            let chat = open.chat.as_ref()?;
            Some((chat.task_id.clone(), chat.generation, chat.last_seq))
        }) else {
            return Vec::new();
        };
        let body = text.trim().to_owned();
        if body.is_empty() {
            return Vec::new();
        }
        self.said = None;
        self.trouble = None;
        if self.saving_options.as_ref() == Some(&task) {
            self.trouble = Some("Wait for this chat’s settings to be saved before sending.".into());
            return Vec::new();
        }
        let count = body.chars().count();
        if count > CHAT_MESSAGE_CHARS {
            self.trouble = Some(format!(
                "This message is {} characters too long. The most is {}.",
                words::grouped(count - CHAT_MESSAGE_CHARS),
                words::grouped(CHAT_MESSAGE_CHARS)
            ));
            return Vec::new();
        }
        if !facts.connected {
            self.trouble =
                Some("There is no connection to zerohead. What you wrote is kept.".into());
            return Vec::new();
        }
        let quote = self.drafts.remove(&task).and_then(|draft| draft.quote);
        self.out.push(Out {
            key: new_key(),
            task: task.clone(),
            generation,
            body,
            quote,
            at: facts.clock.now,
            after,
            state: OutState::Queued,
        });
        let mut asks = self.go_to_end();
        asks.extend(self.send_next(&task, facts.company_id));
        asks
    }

    /// One after the other, so they arrive in the order they were written.
    fn send_next(&mut self, task: &TaskId, company_id: &CompanyId) -> Vec<Ask> {
        let mine = |out: &&mut Out| &out.task == task;
        if self
            .out
            .iter()
            .any(|out| &out.task == task && out.state == OutState::Sending)
        {
            return Vec::new();
        }
        let Some(out) = self
            .out
            .iter_mut()
            .filter(mine)
            .find(|out| out.state == OutState::Queued)
        else {
            return Vec::new();
        };
        out.state = OutState::Sending;
        vec![Ask::Send(BotChatsSendParams {
            company_id: company_id.clone(),
            task_id: task.clone(),
            generation: out.generation,
            key: out.key.clone(),
            body: out.body.clone(),
            reply_to_seq: out.quote.as_ref().map(|quote| quote.seq),
            staged_upload_ids: None,
        })]
    }

    /// Messages whose answer was lost and that are among the entries after all.
    fn drop_arrived(&mut self) {
        let Some(open) = &self.open else {
            return;
        };
        let Some(task) = &open.task else {
            return;
        };
        let mut taken = HashSet::new();
        self.out.retain(|out| {
            if &out.task != task || !matches!(out.state, OutState::Failed(_)) {
                return true;
            }
            let found = open.entries.iter().find(|entry| {
                entry.kind == BotEntryKind::Owner
                    && entry.seq > out.after
                    && !taken.contains(&entry.seq)
                    && entry.text.as_deref().unwrap_or("").trim() == out.body
            });
            match found {
                Some(entry) => {
                    taken.insert(entry.seq);
                    false
                }
                None => true,
            }
        });
    }

    /// The messages of the open conversation that are not among its entries.
    fn outgoing(&self) -> impl Iterator<Item = &Out> {
        let task = self.active_task();
        self.out.iter().filter(move |out| Some(&out.task) == task)
    }

    // ---- What it says of itself ----

    /// The one line above the message box that matters most.
    fn status(&self, facts: &Facts<'_>) -> Option<Status> {
        let open = self.open.as_ref()?;
        let chat = open.chat.as_ref()?;
        let bot = self.bot(&open.agent);
        let name = self.bot_name(&open.agent);
        let hold = |hold: Hold| Status {
            words: hold.words,
            tone: if hold.needs_you {
                words::Tone::Needs
            } else {
                words::Tone::Still
            },
            fix: hold.fix,
        };
        if let Some(closed) = chat.closed.or(bot.and_then(|bot| bot.closed)) {
            return Some(hold(Hold::closed(closed, &name)));
        }
        if chat.archived_at.is_some() {
            return Some(hold(Hold::archived_thread()));
        }
        if let Some(reply) = &chat.reply {
            let step = facts
                .run_logs
                .get(&reply.id)
                .and_then(|log| crate::what_happened::live_reply(log, reply.adapter).step);
            let words = step.unwrap_or_else(|| format!("{name} is answering"));
            return Some(Status {
                words: format!("{words}. You can keep writing."),
                tone: words::Tone::Working,
                fix: None,
            });
        }
        // What is about to start in a moment is worth a line only while a message waits for it.
        if let Some(wait) = &chat.wait
            && (*wait != zerohead_core::BotWait::NextPass
                || open.entries.iter().any(|entry| entry.waiting))
        {
            return Some(hold(words::wait_hold(wait, &name, facts.clock)));
        }
        if bot.is_some_and(|bot| bot.state == BotState::Paused) {
            return Some(hold(Hold::paused(&name)));
        }
        let summing = chat.summary.as_ref().is_some_and(|summary| {
            matches!(
                summary.state,
                zerohead_core::SummaryState::Running | zerohead_core::SummaryState::Waiting
            )
        });
        if chat.is_main {
            return summing.then(|| hold(Hold::summing(&name)));
        }
        if facts.work() && chat.returns_by_itself {
            return None;
        }
        open.entries
            .iter()
            .any(|entry| entry.kind == BotEntryKind::Reply)
            .then(|| Status {
                words: "This stays in the thread. b brings something over to the main chat.".into(),
                tone: words::Tone::Still,
                fix: None,
            })
    }

    /// Nothing can be written in the open conversation.
    fn is_closed(&self) -> bool {
        self.open.as_ref().is_some_and(|open| {
            let closed = open.chat.as_ref().and_then(|chat| chat.closed);
            closed
                .or(self.bot(&open.agent).and_then(|bot| bot.closed))
                .is_some()
        })
    }

    /// Open requests that no entry shows: questions, and approvals of work from here.
    fn asks(&self) -> Vec<&InboxItem> {
        let Some(open) = &self.open else {
            return Vec::new();
        };
        let Some(chat) = &open.chat else {
            return Vec::new();
        };
        let limit = matches!(chat.wait, Some(zerohead_core::BotWait::RunLimit { .. }));
        chat.asks
            .iter()
            .filter(|ask| ask.done_at.is_none())
            .filter(|ask| {
                ask.approval_id.is_none()
                    || !open
                        .entries
                        .iter()
                        .any(|entry| entry.approval_id == ask.approval_id)
            })
            // The line above the message box offers it already.
            .filter(|ask| !(limit && ask.kind == zerohead_core::InboxItemKind::RunLimit))
            .filter(|ask| ask.kind.needs_answer())
            // Another bot's question stands on the line that says it was asked.
            .filter(|ask| !self.is_on_a_line(ask))
            .collect()
    }

    /// The reply that can be tried again. A message the tool cannot take fails the same way again.
    fn retry_seq(&self) -> Option<i64> {
        let open = self.open.as_ref()?;
        let seq = open.chat.as_ref()?.retry_seq?;
        let refused = open
            .entry(seq)
            .and_then(|entry| entry.run.as_ref())
            .is_some_and(|run| run.refusal.is_some());
        (!refused).then_some(seq)
    }

    /// `run_id` of a doing line, to load what it writes.
    fn live_run(&self) -> Option<&RunId> {
        self.open
            .as_ref()?
            .chat
            .as_ref()?
            .reply
            .as_ref()
            .map(|reply| &reply.id)
    }

    // ---- Answers ----

    pub fn apply(&mut self, answer: Answer, facts: &Facts<'_>) -> Step {
        if answer.screen != self.screen {
            return Step::default();
        }
        if let Ask::Options(params) = &answer.ask
            && self.saving_options.as_ref() == Some(&params.task_id)
        {
            self.saving_options = None;
        }
        let mut step = match answer.ask {
            Ask::Looking { .. } | Ask::Live { .. } => {
                self.stream_answer(&answer.ask, answer.result.ok())
            }
            ask => match answer.result {
                Ok(got) => self.done(ask, got, facts),
                Err(trouble) => self.failed(ask, trouble, facts),
            },
        };
        if facts.parity() {
            step.asks.extend(self.track_reply(facts));
            return step;
        }
        // The words of a reply that was going before the chat was opened.
        if step.outside.is_none()
            && let Some(run) = self.live_run()
            && self.laid.borrow().log_asked.as_ref() != Some(run)
        {
            let run = run.clone();
            self.laid.get_mut().log_asked = Some(run.clone());
            step.outside = Some(Outside::Log(run));
        }
        step
    }

    fn done(&mut self, ask: Ask, got: Got, facts: &Facts<'_>) -> Step {
        match (ask, got) {
            (Ask::List(asked), Got::List(list)) => {
                self.asking_list = false;
                self.apply_list(asked, list);
                Step::asks(self.ask_list())
            }
            (Ask::Archived(agent), Got::Archived(threads)) => {
                if let Some(archived) = self.archived.as_mut().filter(|a| a.agent == agent) {
                    archived.at = archived.at.min(threads.len().saturating_sub(1));
                    archived.threads = Some(threads);
                    archived.trouble = None;
                }
                Step::default()
            }
            (Ask::Search { query, cursor }, Got::Search(found)) => {
                if let Some(find) = self
                    .find
                    .as_mut()
                    .filter(|find| find.asked.as_deref() == Some(query.as_str()))
                {
                    find.busy = false;
                    if cursor.is_none() {
                        find.hits.clear();
                    }
                    find.hits.extend(found.hits);
                    find.next = found.next;
                }
                Step::default()
            }
            (Ask::Open(agent), Got::Opened(opened)) => {
                let task = opened.chat.task_id.clone();
                self.put_bot(opened.bot);
                let Some(open) = self
                    .open
                    .as_mut()
                    .filter(|open| open.agent == agent && open.task.is_none())
                else {
                    return Step::default();
                };
                open.task = Some(task);
                open.set_chat(opened.chat);
                open.asking_newest = false;
                Step::asks(self.load_open())
            }
            (Ask::Page { task, place }, Got::Page(page)) => {
                Step::asks(self.take_page(&task, place, *page))
            }
            (Ask::Whole { task, seq, why }, Got::Words(text)) => {
                self.busy = false;
                let Some(open) = self
                    .open
                    .as_mut()
                    .filter(|o| o.task.as_ref() == Some(&task))
                else {
                    return Step::default();
                };
                if open.entry(seq).is_none() {
                    return Step::default();
                }
                open.whole.insert(seq, text.clone());
                let last = open.last_seq();
                match why {
                    WhyWhole::Show => {}
                    WhyWhole::Bring => self.bring_form(task, text, Some(last), facts),
                    WhyWhole::Task => self.over = Some(Over::task(task, text)),
                }
                Step::default()
            }
            (Ask::LastReply { task }, Got::Preview { text, chat }) => {
                self.busy = false;
                if task == chat.task_id
                    && !self.is_capturing_text()
                    && !chat.is_main
                    && self.open.as_ref().is_some_and(|o| {
                        o.agent == chat.agent_id && (o.is_main() || o.task.as_ref() == Some(&task))
                    })
                {
                    let id = chat
                        .work
                        .filter(|work| facts.work() && work.held)
                        .and_then(|work| work.id);
                    self.over = Some(Over::bring(task, text, Some(chat.last_seq), id));
                }
                Step::default()
            }
            (Ask::Approval(_), Got::Approval(approval)) => {
                self.busy = false;
                Step::go(Outside::Approve(approval))
            }
            (Ask::Handoff { id, stop: true }, Got::Handoff(view)) => {
                self.busy = false;
                self.ask_to_stop(&id, Some(&view), facts);
                Step::default()
            }
            (Ask::Handoff { id, .. }, Got::Handoff(view)) => self.page_came(&id, *view, facts),
            (Ask::StopAsk(_), Got::Asked(ask)) => {
                self.busy = false;
                self.over = None;
                self.put_ask(&ask);
                self.said = Some(format!("{}’s work is stopped.", facts.name(&ask.bot)));
                Step::asks(self.ask_page_if_stale())
            }
            (Ask::Need { bot, .. }, Got::Need(item)) => {
                self.busy = false;
                self.need_came(item.as_deref(), &facts.name(&bot));
                Step::default()
            }
            (Ask::Read { task, .. }, Got::Read(read)) => {
                if let Some(chat) = self
                    .open
                    .as_mut()
                    .and_then(|open| open.chat.as_mut())
                    .filter(|chat| chat.task_id == task && chat.last_read_seq < read.last_read_seq)
                {
                    chat.last_read_seq = read.last_read_seq;
                    chat.unread = read.unread;
                }
                for bot in &mut self.bots {
                    if bot.task_id.as_ref() == Some(&task) {
                        bot.last_read_seq = read.last_read_seq;
                        bot.unread = read.unread;
                    }
                    for thread in bot.threads.iter_mut().filter(|t| t.task_id == task) {
                        thread.last_read_seq = read.last_read_seq;
                        thread.unread = read.unread;
                    }
                }
                Step::default()
            }
            (Ask::Send(params), Got::Sent(sent)) => {
                self.out.retain(|out| out.key != params.key);
                if let Some(open) = self
                    .open
                    .as_mut()
                    .filter(|open| open.task.as_ref() == Some(&params.task_id))
                {
                    if open
                        .chat
                        .as_ref()
                        .is_some_and(|chat| chat.generation > sent.chat.generation)
                    {
                        return Step::asks(self.send_next(&params.task_id, facts.company_id));
                    }
                    // Only next to what is there: a gap would hide what came between.
                    let touches = open
                        .entries
                        .last()
                        .map_or(sent.entry.seq <= 1, |last| sent.entry.seq <= last.seq + 1);
                    if touches && !open.has_after {
                        open.merge(vec![sent.entry]);
                    } else {
                        open.again = true;
                    }
                    open.set_chat(sent.chat);
                }
                let mut asks = self.send_next(&params.task_id, facts.company_id);
                asks.extend(self.ask_newest_if_stale());
                Step::asks(asks)
            }
            (Ask::TakeBack { task, .. }, Got::TakenBack(back)) => {
                self.busy = false;
                self.take_chat(back.chat);
                self.put_back(&task, back.body, None);
                Step::default()
            }
            (Ask::Continue { .. }, Got::Root(root)) => {
                self.busy = false;
                self.said = Some(format!(
                    "It may work {} more times on this message.",
                    (root.allowed - root.used).max(0)
                ));
                Step::default()
            }
            (Ask::Answer { .. }, Got::Done) => {
                self.busy = false;
                self.over = None;
                self.said = Some("Your answer was sent.".into());
                Step::default()
            }
            (Ask::NewThread { agent, .. }, Got::Chat(chat)) => {
                self.busy = false;
                self.over = None;
                let mut asks = Vec::new();
                if self.open.as_ref().is_some_and(|open| open.agent == agent) {
                    asks = self.follow_to(agent, Some(chat.task_id.clone()));
                    // It is new and empty, so there is nothing to ask for.
                    asks.retain(|ask| !matches!(ask, Ask::Page { .. }));
                } else {
                    asks.extend(self.leave_chat());
                    self.back.clear();
                    self.archived = None;
                    self.open = Some(Open::new(agent, Some(chat.task_id.clone()), None));
                }
                if let Some(open) = self.open.as_mut() {
                    open.asking_newest = false;
                    open.loaded = true;
                    open.set_chat(*chat);
                }
                self.writing = true;
                Step::asks(asks)
            }
            (
                Ask::StopWork(_) | Ask::RetryWork { .. } | Ask::Dismiss(_) | Ask::AsWork { .. },
                Got::Chat(chat),
            ) => {
                self.busy = false;
                self.over = None;
                self.take_chat(*chat);
                Step::default()
            }
            (Ask::SetStart { .. }, Got::Chat(chat)) => {
                self.busy = false;
                self.over = None;
                if let Some(open) = self.open.as_mut() {
                    open.changed_at = Some(chat.last_seq);
                }
                self.said = Some("Changed. It counts from your next message.".into());
                self.take_chat(*chat);
                Step::default()
            }
            (Ask::Options(_), Got::Options(result)) => {
                self.busy = false;
                if self.active_task() != Some(&result.chat.task_id) {
                    return Step::default();
                }
                self.trouble = None;
                self.said = Some(if result.model_cleared {
                    "The new tool does not have the previous model. Press M to choose another."
                        .into()
                } else if result.chat.answer_only {
                    "Answer only. The bot can read memory and your files, but cannot make changes or use your apps.".into()
                } else {
                    "Saved for this chat from the next answer on.".into()
                });
                self.take_chat(result.chat);
                Step::default()
            }
            (Ask::OldChats(agent), Got::OldChats(list)) => {
                self.busy = false;
                if self.is_capturing_text() || self.open.as_ref().is_some_and(|o| o.agent != agent)
                {
                    return Step::default();
                }
                let name = self.bot_name(&agent);
                self.over = Over::old_chats(agent, &name, &list, facts);
                if self.over.is_none() {
                    self.said = Some("There are no old chats here.".into());
                }
                Step::default()
            }
            (Ask::Clear { task, .. }, Got::Chat(chat)) => {
                self.busy = false;
                self.over = None;
                self.forgot_messages(&task);
                if self.active_task() == Some(&task) {
                    let mut open = Open::new(chat.agent_id.clone(), Some(task.clone()), None);
                    open.set_chat(*chat);
                    open.loaded = true;
                    self.open = Some(open);
                }
                self.said = Some("The messages and files are gone. Spending is kept.".into());
                Step::default()
            }
            (Ask::SetModel { .. }, Got::Chat(chat)) => {
                self.busy = false;
                self.over = None;
                self.said = Some("This counts from the next answer, and only here.".into());
                self.take_chat(*chat);
                Step::default()
            }
            (Ask::Fresh { task, .. }, Got::Chat(chat)) => {
                self.busy = false;
                self.over = None;
                let name = self.bot_name(&chat.agent_id);
                self.said = Some(format!("{name} forgot this chat. You keep the messages."));
                self.take_chat(*chat);
                if self.active_task() == Some(&task) {
                    return Step::asks(self.go_to_end());
                }
                Step::default()
            }
            (Ask::Restore(task), Got::Chat(chat)) => {
                self.busy = false;
                if self.archived.take().is_some() {
                    return Step::asks(self.open_chat(&chat.agent_id.clone(), Some(task), None));
                }
                self.take_chat(*chat);
                Step::default()
            }
            (Ask::Rename { task, title }, Got::Chat(chat)) => {
                self.over = None;
                self.busy = false;
                for bot in &mut self.bots {
                    for thread in bot.threads.iter_mut().filter(|t| t.task_id == task) {
                        thread.title.clone_from(&title);
                        thread.title_source = TitleSource::Owner;
                    }
                }
                self.take_chat(*chat);
                Step::default()
            }
            (Ask::Stop(_) | Ask::Retry { .. } | Ask::AskSummary { .. }, Got::Chat(chat)) => {
                self.busy = false;
                self.over = None;
                self.take_chat(*chat);
                Step::default()
            }
            (Ask::Archive { task, .. }, Got::Archive(done)) => {
                self.busy = false;
                if !done.archived {
                    let open = done.open.unwrap_or_default();
                    self.over = Some(Over::archive_all_the_same(task, &open));
                    return Step::default();
                }
                self.over = None;
                let title = done.chat.title.clone();
                // Unless the list knows it already.
                if let Some(bot) = self
                    .bots
                    .iter_mut()
                    .find(|bot| bot.threads.iter().any(|thread| thread.task_id == task))
                {
                    bot.archived_threads += 1;
                }
                self.forget_thread(&task);
                let asks = self.away_from(&task);
                self.said = Some(format!(
                    "“{title}” is archived. It is under Archived threads, in the menu of the main chat."
                ));
                Step::asks(asks)
            }
            (Ask::Delete(task), Got::Done) => {
                self.busy = false;
                self.over = None;
                self.drafts.remove(&task);
                self.out.retain(|out| out.task != task);
                self.forget_thread(&task);
                if let Some(archived) = self.archived.as_mut()
                    && let Some(threads) = archived.threads.as_mut()
                {
                    threads.retain(|thread| thread.task_id != task);
                    archived.at = archived.at.min(threads.len().saturating_sub(1));
                }
                let asks = self.away_from(&task);
                self.said = Some("The thread is deleted.".into());
                Step::asks(asks)
            }
            (Ask::Bring(params), Got::Brought(brought)) => {
                self.busy = false;
                self.over = None;
                self.said = Some(match (&brought.memory_problem, params.to_memory) {
                    (Some(problem), _) => {
                        format!("It is in the main chat, but not in memory.md: {problem}")
                    }
                    (None, Some(true)) => "It is in the main chat and in memory.md.".into(),
                    _ => "It is in the main chat.".into(),
                });
                Step::default()
            }
            (Ask::Star { task, seq, .. }, Got::Starred(starred)) => {
                self.busy = false;
                if let Some(entry) = self
                    .open
                    .as_mut()
                    .filter(|open| open.task.as_ref() == Some(&task))
                    .and_then(|open| open.entries.iter_mut().find(|entry| entry.seq == seq))
                {
                    entry.starred = starred;
                }
                Step::default()
            }
            (Ask::Settings(_), Got::Bot(bot)) => {
                self.busy = false;
                self.over = None;
                if let Some(chat) = self.open.as_mut().and_then(|open| open.chat.as_mut())
                    && chat.agent_id == bot.agent_id
                    && chat.by_bot
                {
                    chat.returns_by_itself =
                        bot.threads_return == zerohead_core::ThreadsReturn::Always;
                }
                self.put_bot(*bot);
                Step::default()
            }
            (Ask::MakeTask { .. } | Ask::FromMessage { .. }, Got::Task(task)) => {
                self.busy = false;
                self.over = None;
                self.said = Some(format!(
                    "Task {} is made. Nobody works on it until you give it to somebody.",
                    task.number
                ));
                Step::default()
            }
            // Stopped or resumed: what follows from it comes as an event.
            _ => {
                self.busy = false;
                self.over = None;
                Step::default()
            }
        }
    }

    fn failed(&mut self, ask: Ask, trouble: Trouble, facts: &Facts<'_>) -> Step {
        let words = trouble.words.clone();
        match ask {
            Ask::List(asked) => {
                self.asking_list = false;
                // They are asked for again with the next change, or with r.
                match asked {
                    Some(agents) => self.stale.extend(agents),
                    None => self.stale_all = true,
                }
                self.list_trouble = Some(words);
            }
            Ask::Archived(agent) => {
                if let Some(archived) = self.archived.as_mut().filter(|a| a.agent == agent) {
                    archived.trouble = Some(words);
                }
            }
            Ask::Search { query, .. } => {
                if let Some(find) = self
                    .find
                    .as_mut()
                    .filter(|find| find.asked.as_deref() == Some(query.as_str()))
                {
                    find.busy = false;
                    find.trouble = Some(words);
                }
            }
            Ask::Open(agent) => {
                if let Some(open) = self.open.as_mut().filter(|open| open.agent == agent) {
                    open.asking_newest = false;
                    self.trouble = Some(words);
                }
            }
            Ask::Page { task, place } => {
                let Some(open) = self
                    .open
                    .as_mut()
                    .filter(|o| o.task.as_ref() == Some(&task))
                else {
                    return Step::default();
                };
                match place {
                    Place::Before(_) => open.asking_older = false,
                    Place::After(_) | Place::End => open.asking_newer = false,
                    Place::Newest { .. } | Place::Around(_) => open.asking_newest = false,
                }
                if trouble.code == Some(ErrorCode::NotFound) {
                    let main = open.is_main();
                    open.gone = Some(if main {
                        "This chat is gone.".into()
                    } else {
                        "This thread is gone.".into()
                    });
                } else {
                    self.trouble = Some(words);
                }
            }
            Ask::Handoff { id, stop: false } => {
                self.page_failed(
                    &id,
                    if trouble.code == Some(ErrorCode::NotFound) {
                        "This work is not there any more.".into()
                    } else {
                        words
                    },
                );
            }
            // The question comes all the same, with what its line knows.
            Ask::Handoff { id, .. } => {
                self.busy = false;
                if trouble.code == Some(ErrorCode::NotFound) || trouble.is_lost() {
                    self.trouble = Some(words);
                } else {
                    self.ask_to_stop(&id, None, facts);
                }
            }
            // It is told again with the next message that is read.
            Ask::Read { through, .. } => {
                if let Some(open) = self.open.as_mut()
                    && open.told == through
                {
                    open.told = 0;
                }
            }
            Ask::Send(params) => {
                let lost = trouble.is_lost();
                if facts.parity()
                    && !lost
                    && let Some(at) = self.out.iter().position(|out| out.key == params.key)
                {
                    let out = self.out.remove(at);
                    let active = self.active_task() == Some(&out.task);
                    if self.draft(&out.task).is_none() {
                        self.drafts.insert(
                            out.task.clone(),
                            Draft {
                                text: Edit::new(out.body),
                                quote: out.quote,
                            },
                        );
                        if active {
                            self.trouble = Some(words);
                        }
                    } else {
                        self.out.insert(
                            at,
                            Out {
                                state: OutState::Failed(words),
                                ..out
                            },
                        );
                    }
                    return Step::asks(self.send_next(&params.task_id, facts.company_id));
                }
                if let Some(out) = self.out.iter_mut().find(|out| out.key == params.key) {
                    out.state = OutState::Failed(if lost {
                        "zerohead did not answer. It may have arrived, and sending it again does not write it twice.".into()
                    } else {
                        words
                    });
                }
                self.drop_arrived();
                // Without a connection the ones behind it would only fail too.
                if lost {
                    for out in &mut self.out {
                        if out.task == params.task_id && out.state == OutState::Queued {
                            out.state = OutState::Failed("It was not sent.".into());
                        }
                    }
                    return Step::default();
                }
                return Step::asks(self.send_next(&params.task_id, facts.company_id));
            }
            _ => {
                self.busy = false;
                match self.over.as_mut() {
                    Some(over) if over.is_busy() => over.fail(words),
                    _ => self.trouble = Some(words),
                }
            }
        }
        Step::default()
    }

    fn take_chat(&mut self, chat: BotConversation) {
        if let Some(open) = self.open.as_mut() {
            open.set_chat(chat);
        }
    }

    fn forgot_messages(&mut self, task: &TaskId) {
        if let Some(draft) = self.drafts.get_mut(task) {
            draft.quote = None;
        }
        if let Some(find) = &mut self.find {
            find.hits.retain(|hit| &hit.task_id != task);
            find.asked = None;
            find.busy = false;
            find.next = None;
        }
        if self.active_task() == Some(task) {
            *self.laid.get_mut() = Laid::default();
        }
    }

    fn forget_thread(&mut self, task: &TaskId) {
        for bot in &mut self.bots {
            bot.threads.retain(|thread| &thread.task_id != task);
        }
    }

    /// To the main chat, when this thread is on the screen.
    fn away_from(&mut self, task: &TaskId) -> Vec<Ask> {
        self.back
            .retain(|(_, there, _)| there.as_ref() != Some(task));
        if self.active_task() != Some(task) {
            return Vec::new();
        }
        let agent = self.open.as_ref().map(|open| open.agent.clone());
        match agent {
            Some(agent) if self.back.is_empty() => self.open_chat(&agent, None, None),
            _ => self.go_back(),
        }
    }

    fn take_page(&mut self, task: &TaskId, place: Place, page: BotEntriesPage) -> Vec<Ask> {
        let Some(open) = self.open.as_mut().filter(|o| o.task.as_ref() == Some(task)) else {
            return Vec::new();
        };
        match place {
            Place::Before(_) => open.asking_older = false,
            Place::After(_) | Place::End => open.asking_newer = false,
            Place::Newest { .. } | Place::Around(_) => open.asking_newest = false,
        }
        if let Some(chat) = &open.chat {
            if page.chat.generation < chat.generation {
                return self.ask_newest_if_stale();
            }
            if page.chat.generation > chat.generation
                && (page.chat.last_seq < chat.last_seq || page.entries.is_empty())
            {
                *open = Open::new(open.agent.clone(), Some(task.clone()), None);
                self.forgot_messages(task);
                return self.take_page(task, place, page);
            }
        }
        let first = !open.loaded;
        open.loaded = true;
        // Without a place it shows the end, and then nothing newer may be missing.
        open.join(
            page,
            first || matches!(place, Place::End | Place::Around(_)),
        );
        if first {
            let read = open.chat.as_ref().map_or(0, |chat| chat.last_read_seq);
            open.first_new = open
                .entries
                .iter()
                .find(|entry| entry.seq > read && entry.kind != BotEntryKind::Owner)
                .map(|entry| entry.seq);
            open.seen = read;
        }
        if first || matches!(place, Place::Around(_)) {
            // What is not drawn has no place on the screen.
            open.first_new = open
                .first_new
                .map(|seq| asked::drawn_seq(&open.entries, seq));
            let asked = open.at.take().filter(|_| !open.follow);
            let start = asked.or(open.first_new.filter(|_| first));
            let start = start.map(|seq| asked::drawn_seq(&open.entries, seq));
            match start.filter(|seq| open.entry(*seq).is_some()) {
                Some(seq) => {
                    open.chosen = Some(ItemId::Entry(seq));
                    open.follow = false;
                    // The day and the "New" line above it are on the screen too.
                    open.anchor = Some(Anchor {
                        item: ItemId::Entry(seq),
                        offset: -3,
                    });
                }
                None => {
                    if asked.is_some() {
                        self.trouble = Some("That message is not there any more.".into());
                    }
                    open.follow = !open.has_after;
                    open.chosen = open.entries.last().map(|entry| ItemId::Entry(entry.seq));
                }
            }
        }
        if place == Place::End {
            open.follow = true;
            open.chosen = open.entries.last().map(|entry| ItemId::Entry(entry.seq));
        }
        self.drop_arrived();
        self.ask_newest_if_stale()
    }

    /// The newest message, and from there on what comes.
    fn go_to_end(&mut self) -> Vec<Ask> {
        let Some(open) = self.open.as_mut() else {
            return Vec::new();
        };
        open.follow = true;
        open.anchor = None;
        open.chosen = None;
        match &open.task {
            Some(task) if open.has_after && !open.asking_newer => {
                open.asking_newer = true;
                vec![Ask::Page {
                    task: task.clone(),
                    place: Place::End,
                }]
            }
            _ => Vec::new(),
        }
    }

    /// Text from the clipboard. A line break in it never sends.
    pub fn paste(&mut self, text: &str) -> bool {
        if let Some(over) = self.over.as_mut() {
            return over.paste(text);
        }
        if let Some(find) = self.find.as_mut().filter(|find| find.typing) {
            find.text.insert(text, false);
            return true;
        }
        let Some(task) = self.active_task().filter(|_| self.writing).cloned() else {
            return false;
        };
        self.sent_by_enter = false;
        self.drafts.entry(task).or_default().text.insert(text, true);
        true
    }

    /// The text of the message box, for the `/` menu.
    pub fn composer(&self) -> Option<(&Open, &str)> {
        let open = self.open.as_ref().filter(|_| self.writing)?;
        let task = open.task.as_ref()?;
        Some((
            open,
            self.drafts
                .get(task)
                .map_or("", |draft| draft.text.text.as_str()),
        ))
    }

    pub fn set_composer(&mut self, text: String) {
        if let Some(task) = self.active_task().cloned() {
            self.drafts.entry(task).or_default().text = Edit::new(text);
        }
    }

    pub(crate) fn new_thread(&mut self, agent: AgentId, from: ThreadFrom) -> Step {
        self.small(Ask::NewThread {
            agent,
            from,
            key: new_key(),
        })
    }

    /// Something small that needs no question. One press, one call.
    fn small(&mut self, ask: Ask) -> Step {
        self.held = true;
        if self.busy {
            return Step::default();
        }
        self.busy = true;
        if let Ask::Options(params) = &ask {
            self.saving_options = Some(params.task_id.clone());
        }
        self.said = None;
        self.trouble = None;
        Step::ask(ask)
    }
}
