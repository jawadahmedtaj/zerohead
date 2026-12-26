//! The questions of Chats: a menu, a confirmation, Stop with its two ways, and small forms. Each
//! sends once per press. Enter in a field never reaches a button that writes; Tab does.

use crossterm::event::{KeyCode, KeyEvent};
use zerohead_core::{
    AgentId, BRING_CHARS, BotChatsBringParams, BotChatsSettingsParams, BotConversation,
    BotOpenWork, BotStart, ChatSettingFrom, CompanyId, InboxItem, InboxItemId, RunId, StartChange,
    THREAD_START_CHARS, THREAD_TITLE_CHARS, TaskId, ThreadFrom,
};

use super::calls::{Ask, WhyWhole};
use super::edit::Edit;
use super::words;
use crate::confirm::{Confirm, ConfirmKey};

/// How many of his messages a bot may answer in an hour, at most.
const PER_HOUR_MAX: i64 = 600;
const TASK_TITLE_CHARS: usize = 200;

/// What a line of a menu does.
#[derive(Debug, Clone)]
pub(crate) enum Act {
    Do(Box<Ask>),
    Show(Box<Over>),
    Reply(i64),
    NewThread(AgentId, ThreadFrom),
    Archived(AgentId),
    Whole(i64, WhyWhole),
    Bring,
    OpenThread(AgentId, TaskId),
    Outside(Box<super::Outside>),
    ReadStart,
    /// What one bot asked another, by its ID.
    OpenAsk(String),
    AnswerAsk(String),
    FixAsk(String),
}

#[derive(Debug, Clone)]
pub(crate) struct Item {
    pub key: char,
    pub label: String,
    pub act: Act,
}

pub(crate) fn item(key: char, label: impl Into<String>, act: Act) -> Item {
    Item {
        key,
        label: label.into(),
        act,
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Menu {
    pub title: String,
    pub items: Vec<Item>,
    pub at: usize,
}

/// Stop has two ways when more than the reply is going.
#[derive(Debug, Clone)]
pub(crate) struct Stop {
    pub task: TaskId,
    pub run: Option<RunId>,
    /// 0 Go back, then Stop the reply when there is one, then Stop everything.
    pub at: usize,
    pub busy: bool,
    pub held: bool,
    pub error: Option<String>,
}

impl Stop {
    pub fn buttons(&self) -> Vec<&'static str> {
        let mut buttons = vec!["Go back"];
        if self.run.is_some() {
            buttons.push("Stop the reply");
        }
        buttons.push("Stop everything");
        buttons
    }
}

#[derive(Debug, Clone)]
pub(crate) enum Kind {
    Line,
    Lines,
    Check(bool),
    Pick {
        choices: Vec<(Option<String>, String)>,
        at: usize,
        /// Letters typed to jump to a choice.
        find: String,
    },
}

#[derive(Debug, Clone)]
pub(crate) struct Field {
    pub label: String,
    pub kind: Kind,
    pub text: Edit,
    pub most: usize,
}

impl Field {
    fn text(label: &str, kind: Kind, text: impl Into<String>, most: usize) -> Self {
        Self {
            label: label.into(),
            kind,
            text: Edit::new(text),
            most,
        }
    }

    fn check(label: &str, on: bool) -> Self {
        Self::text(label, Kind::Check(on), "", 0)
    }

    fn pick(label: &str, choices: Vec<(Option<String>, String)>, at: usize) -> Self {
        let kind = Kind::Pick {
            choices,
            at,
            find: String::new(),
        };
        Self::text(label, kind, "", 0)
    }

    fn is_on(&self) -> bool {
        matches!(self.kind, Kind::Check(true))
    }

    fn picked(&self) -> Option<String> {
        match &self.kind {
            Kind::Pick { choices, at, .. } => choices.get(*at).and_then(|(id, _)| id.clone()),
            _ => None,
        }
    }
}

type Choices = Vec<(Option<String>, String)>;

#[derive(Debug, Clone)]
enum What {
    Rename(TaskId),
    Bring {
        task: TaskId,
        expected: Option<i64>,
        result_id: Option<String>,
        key: String,
    },
    Start(TaskId),
    Answer(TaskId, InboxItemId),
    Task(TaskId),
    OldChat(AgentId, String),
    PerHour(AgentId),
    /// The thinking levels of each model, in the order of the models.
    Model(TaskId, Vec<Choices>),
}

#[derive(Debug, Clone)]
pub(crate) struct Form {
    what: What,
    pub title: String,
    pub note: String,
    pub fields: Vec<Field>,
    /// The field, then Go back, then the button that sends.
    pub focus: usize,
    pub save: &'static str,
    pub busy: bool,
    held: bool,
    typed: bool,
    /// Esc was pressed once with words in the form.
    pub armed: bool,
    pub error: Option<String>,
}

impl Form {
    fn new(what: What, title: &str, note: impl Into<String>, save: &'static str) -> Self {
        Self {
            what,
            title: title.into(),
            note: note.into(),
            fields: Vec::new(),
            focus: 0,
            save,
            busy: false,
            held: false,
            typed: false,
            armed: false,
            error: None,
        }
    }

    fn with(mut self, field: Field) -> Self {
        self.fields.push(field);
        self
    }

    fn said(&self, at: usize) -> String {
        self.fields
            .get(at)
            .map_or_else(String::new, |field| field.text.text.trim().to_owned())
    }

    /// The request, or why it cannot go.
    fn request(&self, company_id: &CompanyId) -> Result<Ask, String> {
        for field in &self.fields {
            if matches!(field.kind, Kind::Line | Kind::Lines)
                && field.text.text.trim().chars().count() > field.most
            {
                return Err(format!(
                    "This is too long. The most is {} characters.",
                    words::grouped(field.most)
                ));
            }
        }
        let first = self.said(0);
        let need = |words: &str| {
            if first.is_empty() {
                Err(words.to_owned())
            } else {
                Ok(first.clone())
            }
        };
        Ok(match &self.what {
            What::OldChat(agent, key) => Ask::NewThread {
                agent: agent.clone(),
                key: key.clone(),
                from: ThreadFrom::OldChat {
                    chat_id: self.fields[0]
                        .picked()
                        .ok_or("Choose a chat first.")?
                        .into(),
                },
            },
            What::Rename(task) => Ask::Rename {
                task: task.clone(),
                title: need("Give it a name.")?,
            },
            What::Bring {
                task,
                expected,
                result_id,
                key,
            } => Ask::Bring(BotChatsBringParams {
                company_id: company_id.clone(),
                task_id: task.clone(),
                text: need("There is nothing to bring over yet.")?,
                key: key.clone(),
                to_memory: self.fields[1].is_on().then_some(true),
                expected_last_seq: *expected,
                result_id: result_id.clone(),
            }),
            What::Start(task) => Ask::SetStart {
                task: task.clone(),
                start: StartChange::Text {
                    text: need(
                        "Write what the thread starts from, or choose to start without it.",
                    )?,
                },
            },
            What::Answer(task, item) => {
                let picks = self.fields.len() > 1;
                let choice = picks.then(|| self.fields[0].picked()).flatten();
                let body = self.said(usize::from(picks));
                if choice.is_none() && body.is_empty() {
                    return Err(if picks {
                        "Choose one, or write your answer."
                    } else {
                        "Write your answer."
                    }
                    .into());
                }
                Ask::Answer {
                    task: task.clone(),
                    item: item.clone(),
                    choice,
                    body: Some(body).filter(|body| !body.is_empty()),
                }
            }
            What::Task(task) => Ask::MakeTask {
                task: task.clone(),
                title: need("Give the task a title.")?,
                description: self.said(1),
            },
            What::PerHour(agent) => {
                let count = first
                    .parse::<i64>()
                    .ok()
                    .filter(|count| (0..=PER_HOUR_MAX).contains(count))
                    .ok_or_else(|| format!("Write a number from 0 to {PER_HOUR_MAX}."))?;
                Ask::Settings(BotChatsSettingsParams {
                    owner_per_hour: Some(count),
                    ..settings(company_id, agent)
                })
            }
            What::Model(task, _) => Ask::SetModel {
                task: task.clone(),
                model: self.fields[0].picked(),
                effort: self.fields[1].picked(),
            },
        })
    }

    /// Another model has other thinking levels. One that both have stays.
    fn follow_model(&mut self) {
        let What::Model(_, levels) = &self.what else {
            return;
        };
        let Some(Kind::Pick { at, .. }) = self.fields.first().map(|field| &field.kind) else {
            return;
        };
        let next = levels.get(*at).cloned().unwrap_or_default();
        let kept = self.fields[1].picked();
        let at = next.iter().position(|(id, _)| *id == kept).unwrap_or(0);
        self.fields[1] = Field::pick("Thinking", next, at);
    }

    fn key(&mut self, key: KeyEvent, company_id: &CompanyId) -> Pressed {
        if self.busy {
            return Pressed::Stay;
        }
        let press = matches!(key.code, KeyCode::Enter | KeyCode::Char(' '));
        let buttons = self.focus >= self.fields.len();
        if self.held && press && buttons {
            return Pressed::Stay;
        }
        self.held = false;
        if key.code == KeyCode::Esc {
            if self.typed && !self.armed {
                self.armed = true;
                return Pressed::Stay;
            }
            return Pressed::Close;
        }
        self.armed = false;
        let count = self.fields.len() + 2;
        match key.code {
            KeyCode::Tab => self.focus = (self.focus + 1) % count,
            KeyCode::BackTab => self.focus = (self.focus + count - 1) % count,
            _ if buttons => match key.code {
                KeyCode::Left | KeyCode::Right => {
                    self.focus = if self.focus == count - 1 {
                        count - 2
                    } else {
                        count - 1
                    };
                }
                KeyCode::Up => self.focus = self.fields.len() - 1,
                _ if press && self.focus == count - 2 => return Pressed::Close,
                _ if press => {
                    self.held = true;
                    match self.request(company_id) {
                        Ok(ask) => {
                            self.busy = true;
                            self.error = None;
                            return Pressed::Send(Box::new(ask));
                        }
                        Err(words) => self.error = Some(words),
                    }
                }
                _ => {}
            },
            _ => {
                let last = self.focus + 1 == self.fields.len();
                let field = &mut self.fields[self.focus];
                match &mut field.kind {
                    Kind::Check(on) => match key.code {
                        _ if press => *on = !*on,
                        KeyCode::Up => self.focus = self.focus.saturating_sub(1),
                        _ => {}
                    },
                    Kind::Pick { choices, at, find } => {
                        let len = choices.len().max(1);
                        match key.code {
                            KeyCode::Left => *at = (*at + len - 1) % len,
                            KeyCode::Right => *at = (*at + 1) % len,
                            KeyCode::Down if !last => self.focus += 1,
                            KeyCode::Up => self.focus = self.focus.saturating_sub(1),
                            KeyCode::Backspace => {
                                find.pop();
                            }
                            KeyCode::Char(ch) => {
                                find.push(ch);
                                let wanted = find.to_lowercase();
                                match choices
                                    .iter()
                                    .position(|(_, label)| label.to_lowercase().contains(&wanted))
                                {
                                    Some(found) => *at = found,
                                    None => {
                                        find.pop();
                                    }
                                }
                            }
                            _ => return Pressed::Stay,
                        }
                        if self.focus == 0 {
                            self.follow_model();
                        }
                    }
                    Kind::Lines => {
                        if key.code == KeyCode::Enter {
                            field.text.insert("\n", true);
                            self.typed = true;
                        } else {
                            let before = field.text.text.len();
                            field.text.key(key, true);
                            self.typed |= field.text.text.len() != before;
                        }
                    }
                    Kind::Line => {
                        if key.code == KeyCode::Enter {
                            // To the next field, and never onto a button.
                            if !last {
                                self.focus += 1;
                            }
                        } else {
                            let before = field.text.text.len();
                            field.text.key(key, false);
                            self.typed |= field.text.text.len() != before;
                        }
                    }
                }
            }
        }
        Pressed::Stay
    }
}

pub(crate) fn settings(company_id: &CompanyId, agent: &AgentId) -> BotChatsSettingsParams {
    BotChatsSettingsParams {
        company_id: company_id.clone(),
        agent_id: agent.clone(),
        pinned: None,
        muted: None,
        lead: None,
        threads_return: None,
        owner_per_hour: None,
        look: None,
        voice: None,
    }
}

/// What lies over the screen and has the keys.
#[derive(Debug, Clone)]
pub(crate) enum Over {
    Menu(Menu),
    Confirm(Box<Confirm<Ask>>),
    Stop(Stop),
    Form(Box<Form>),
}

pub(crate) enum Pressed {
    Stay,
    Close,
    Send(Box<Ask>),
    Act(Act),
}

/// The models and thinking levels that can be chosen for a chat.
pub(crate) struct ModelChoices {
    /// The bot's own first.
    pub models: Choices,
    pub levels: Vec<Choices>,
}

impl Over {
    pub fn menu(title: impl Into<String>, items: Vec<Item>) -> Self {
        Self::Menu(Menu {
            title: title.into(),
            items,
            at: 0,
        })
    }

    pub fn confirm(
        ask: Ask,
        title: impl Into<String>,
        body: impl Into<String>,
        label: &'static str,
        busy: &'static str,
    ) -> Self {
        Self::Confirm(Box::new(Confirm::new(ask, title, body, label, busy)))
    }

    pub fn stop(task: TaskId, run: Option<RunId>) -> Self {
        Self::Stop(Stop {
            task,
            run,
            at: 0,
            busy: false,
            held: false,
            error: None,
        })
    }

    pub fn old_chats(
        agent: AgentId,
        name: &str,
        list: &[zerohead_core::StandaloneChatSummary],
        facts: &super::Facts<'_>,
    ) -> Option<Self> {
        let mut choices = vec![(None, "Choose a chat".into())];
        for chat in list.iter().filter(|c| {
            c.company_id
                .as_ref()
                .is_none_or(|id| id == facts.company_id)
        }) {
            let scope = if chat.company_id.is_none() {
                "Independent"
            } else {
                "This company"
            };
            let when = facts.clock.point(chat.last_message_at);
            choices.push((
                Some(chat.id.to_string()),
                format!("{scope} · {when} · {}", chat.title),
            ));
        }
        (choices.len() > 1).then(|| Self::Form(Box::new(
            Form::new(What::OldChat(agent, super::new_key()), "New thread from an old chat",
                format!("With your first message, {name} gets a summary of the chat you choose, even if it was independent. Its tools stay behind."), "Make thread")
                .with(Field::pick("Old chat", choices, 0))
        )))
    }

    pub fn clear(chat: &BotConversation) -> Self {
        Self::confirm(
            Ask::Clear {
                task: chat.task_id.clone(),
                generation: chat.generation,
            },
            "Delete the messages?",
            "This permanently removes the messages and files in this conversation. It stops the work and closes open requests. The conversation and its spending stay. Only threads you’ve written in keep their starting summaries.",
            "Delete messages",
            "Deleting…",
        )
    }

    pub fn fresh(task: TaskId, generation: i64, bot: &str) -> Self {
        Self::confirm(
            Ask::Fresh {
                task,
                generation,
                key: super::new_key(),
            },
            "Start fresh?",
            format!(
                "{bot} forgets what was said here. You keep the messages, above a line. Its files and its other chats stay as they are."
            ),
            "Start fresh",
            "Starting fresh…",
        )
    }

    pub fn delete(task: TaskId, title: &str) -> Self {
        Self::confirm(
            Ask::Delete(task),
            "Delete this thread?",
            format!("“{title}” and its messages are gone for good. Work that came from it stays."),
            "Delete it",
            "Deleting…",
        )
    }

    pub fn archive_all_the_same(task: TaskId, open: &BotOpenWork) -> Self {
        Self::confirm(
            Ask::Archive {
                task,
                confirm: true,
            },
            "Archive it all the same?",
            format!(
                "It still has {}. Archiving stops all of it. You can restore the thread later.",
                words::open_words(open)
            ),
            "Stop and archive",
            "Archiving…",
        )
    }

    pub fn rename(task: TaskId, title: &str) -> Self {
        Self::Form(Box::new(
            Form::new(What::Rename(task), "Rename the thread", "", "Rename").with(Field::text(
                "Name",
                Kind::Line,
                title,
                THREAD_TITLE_CHARS,
            )),
        ))
    }

    /// `expected` is the last entry the owner saw, so he never sends what he has not read.
    pub fn bring(
        task: TaskId,
        text: String,
        expected: Option<i64>,
        result_id: Option<String>,
    ) -> Self {
        let cut = text.trim().chars().count() > BRING_CHARS;
        let text: String = text.trim().chars().take(BRING_CHARS).collect();
        let mut note = String::from(if result_id.is_some() {
            "Exactly this text goes to the main chat. The bot is waiting for it and will answer once. To send future answers automatically, choose Always do this in the bot’s menu (.)."
        } else {
            "Exactly this text goes to the main chat. The bot reads it with your next message there, and nothing starts now."
        });
        if cut {
            note.push_str(&format!(
                " Only the first {} characters fit, so read it before you send it.",
                words::grouped(BRING_CHARS)
            ));
        }
        Self::Form(Box::new(
            Form::new(
                What::Bring {
                    task,
                    expected,
                    result_id,
                    key: super::new_key(),
                },
                "Bring over to the main chat",
                note,
                "Bring over",
            )
            .with(Field::text("Text", Kind::Lines, text, BRING_CHARS))
            .with(Field::check("Also remember it, in memory.md", false)),
        ))
    }

    pub fn task(task: TaskId, text: String) -> Self {
        Self::Form(Box::new(
            Form::new(
                What::Task(task),
                "Turn into a task",
                "It is made without anybody on it, so nothing starts.",
                "Make the task",
            )
            .with(Field::text(
                "Title",
                Kind::Line,
                words::task_title(&text),
                TASK_TITLE_CHARS,
            ))
            .with(Field::text("What to do", Kind::Lines, text, usize::MAX)),
        ))
    }

    pub fn start(task: TaskId, start: Option<&BotStart>) -> Self {
        let text = start
            .and_then(|start| start.text.clone())
            .unwrap_or_default();
        Self::Form(Box::new(
            Form::new(
                What::Start(task),
                "What this thread starts from",
                "It counts from your next message.",
                "Save",
            )
            .with(Field::text("Text", Kind::Lines, text, THREAD_START_CHARS)),
        ))
    }

    pub fn answer(task: TaskId, item: &InboxItem) -> Self {
        let mut note = item.title.trim().to_owned();
        if !item.body.trim().is_empty() && item.body.trim() != note {
            note.push_str("\n\n");
            note.push_str(item.body.trim());
        }
        let mut form = Form::new(
            What::Answer(task, item.id.clone()),
            "Your answer",
            note,
            "Send",
        );
        if !item.options.is_empty() {
            // Nothing is chosen for him.
            let mut choices: Choices = vec![(None, "Choose one".into())];
            choices.extend(
                item.options
                    .iter()
                    .map(|option| (Some(option.clone()), option.clone())),
            );
            form = form.with(Field::pick("Answer", choices, 0));
        }
        let label = if item.options.is_empty() {
            "Answer"
        } else {
            "Something to add (optional)"
        };
        Self::Form(Box::new(form.with(Field::text(
            label,
            Kind::Lines,
            "",
            4_000,
        ))))
    }

    pub fn per_hour(agent: AgentId, bot: &str, now: i64) -> Self {
        Self::Form(Box::new(
            Form::new(
                What::PerHour(agent),
                "Messages an hour",
                format!(
                    "How many of your messages {bot} answers in an hour. 0 answers none. What it does by itself has its own limit."
                ),
                "Save",
            )
            .with(Field::text("Number", Kind::Line, now.to_string(), 4)),
        ))
    }

    pub fn model(chat: &BotConversation, bot: &str, choices: ModelChoices) -> Self {
        let ModelChoices { models, levels } = choices;
        let own = |from, value: &Option<String>| match from {
            ChatSettingFrom::Chat => value.clone(),
            ChatSettingFrom::Bot => None,
        };
        let model = own(chat.model.model_from, &chat.model.model);
        let effort = own(chat.model.effort_from, &chat.model.effort);
        let at = models.iter().position(|(id, _)| *id == model).unwrap_or(0);
        let efforts = levels.get(at).cloned().unwrap_or_default();
        let effort_at = efforts
            .iter()
            .position(|(id, _)| *id == effort)
            .unwrap_or(0);
        Self::Form(Box::new(
            Form::new(
                What::Model(chat.task_id.clone(), levels),
                "Model of this chat",
                format!(
                    "Only for this chat, from the next answer on. {bot}’s other chats and its tasks keep theirs."
                ),
                "Save",
            )
            .with(Field::pick("Model", models, at))
            .with(Field::pick("Thinking", efforts, effort_at)),
        ))
    }

    /// It was sent and waits for the answer.
    pub fn is_busy(&self) -> bool {
        match self {
            Self::Menu(_) => false,
            Self::Confirm(confirm) => confirm.submitting,
            Self::Stop(stop) => stop.busy,
            Self::Form(form) => form.busy,
        }
    }

    pub fn fail(&mut self, words: String) {
        match self {
            Self::Menu(_) => {}
            Self::Confirm(confirm) => confirm.fail(&words),
            Self::Stop(stop) => {
                stop.busy = false;
                stop.error = Some(words);
            }
            Self::Form(form) => {
                form.busy = false;
                form.error = Some(words);
            }
        }
    }

    pub fn paste(&mut self, text: &str) -> bool {
        let Self::Form(form) = self else {
            return true;
        };
        if form.busy {
            return true;
        }
        let at = form.focus;
        if let Some(field) = form.fields.get_mut(at) {
            match field.kind {
                Kind::Lines => field.text.insert(text, true),
                Kind::Line => field.text.insert(text, false),
                _ => return true,
            }
            form.typed = true;
        }
        true
    }

    pub fn key(&mut self, key: KeyEvent, company_id: &CompanyId) -> Pressed {
        match self {
            Self::Menu(menu) => {
                let len = menu.items.len().max(1);
                match key.code {
                    KeyCode::Esc => return Pressed::Close,
                    KeyCode::Down => menu.at = (menu.at + 1) % len,
                    KeyCode::Up => menu.at = (menu.at + len - 1) % len,
                    KeyCode::Enter => {
                        if let Some(item) = menu.items.get(menu.at) {
                            return Pressed::Act(item.act.clone());
                        }
                    }
                    KeyCode::Char(ch) => {
                        if let Some(item) = menu.items.iter().find(|item| item.key == ch) {
                            return Pressed::Act(item.act.clone());
                        }
                    }
                    _ => {}
                }
                Pressed::Stay
            }
            Self::Confirm(confirm) => match confirm.key(key) {
                ConfirmKey::Stay => Pressed::Stay,
                ConfirmKey::Close => Pressed::Close,
                ConfirmKey::Send => Pressed::Send(Box::new(confirm.kind.clone())),
            },
            Self::Stop(stop) => {
                if stop.busy {
                    return Pressed::Stay;
                }
                let press = matches!(key.code, KeyCode::Enter | KeyCode::Char(' '));
                if stop.held && press {
                    return Pressed::Stay;
                }
                stop.held = false;
                let len = stop.buttons().len();
                match key.code {
                    KeyCode::Esc => return Pressed::Close,
                    KeyCode::Tab | KeyCode::Right | KeyCode::Down => stop.at = (stop.at + 1) % len,
                    KeyCode::BackTab | KeyCode::Left | KeyCode::Up => {
                        stop.at = (stop.at + len - 1) % len;
                    }
                    _ if press && stop.at == 0 => return Pressed::Close,
                    _ if press => {
                        stop.busy = true;
                        stop.held = true;
                        stop.error = None;
                        let ask = match &stop.run {
                            Some(run) if stop.at == 1 => Ask::StopReply {
                                task: stop.task.clone(),
                                run: run.clone(),
                            },
                            _ => Ask::Stop(stop.task.clone()),
                        };
                        return Pressed::Send(Box::new(ask));
                    }
                    _ => {}
                }
                Pressed::Stay
            }
            Self::Form(form) => form.key(key, company_id),
        }
    }
}
