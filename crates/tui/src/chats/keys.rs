//! The keys of Chats: the list, an archive of threads, one conversation, the message box, and
//! what lies over them.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use zerohead_core::{
    Agent, AgentId, BotChatsSettingsParams, BotConversation, BotEntry, BotEntryKind, BotThread,
    BotWait, ChatSettingFrom, ContextSource, RunId, StartChange, SummaryState, ThreadFrom,
    ThreadState,
};

use super::calls::{Ask, Place, WhyWhole};
use super::forms::{Act, Item, ModelChoices, Over, Pressed, item, settings};
use super::render::ItemId;
use super::words::{self, Fix};
use super::{Anchor, Archived, Chats, Facts, Find, OutState, Outside, Quote, RowId, Step};
use crate::models::{effort_label, resolve_model};

/// Rows a long entry moves with one press.
const SCROLL_ROWS: usize = 3;

/// `/model`, `/effort` and their short names open the form, which asks before it changes anything.
fn is_model_command(text: &str) -> bool {
    text.strip_prefix('/').is_some_and(|rest| {
        let name = rest.split_whitespace().next().unwrap_or("");
        matches!(
            name.to_ascii_lowercase().as_str(),
            "model" | "m" | "effort" | "thinking"
        )
    })
}

/// The models of the bot's tool, or of OpenRouter when it runs through that, with their levels.
pub(super) fn model_choices(
    agent: &Agent,
    chat: &BotConversation,
    facts: &Facts<'_>,
) -> ModelChoices {
    let adapter = chat
        .adapter_override
        .filter(|_| facts.parity())
        .unwrap_or(agent.adapter);
    let own_tool = adapter == agent.adapter;
    let slug = crate::openrouter::model_slug(adapter, &agent.adapter_config).filter(|_| own_tool);
    let text = |key: &str| {
        agent
            .adapter_config
            .get(key)
            .filter(|_| own_tool)
            .and_then(serde_json::Value::as_str)
    };
    let catalog = if slug.is_some() {
        facts.catalogs.openrouter_models()
    } else {
        facts.catalogs.harness_catalog(adapter).models
    };
    // With the provider set apart, the model is the bare name.
    let bare = slug.is_none() || text("provider") == Some("openrouter");
    let own = slug.or(text("model")).unwrap_or("");
    let own_name = if slug.is_some() {
        crate::models::openrouter_display_label(&catalog, own)
    } else {
        crate::models::model_display_label(adapter, &catalog, own)
    };
    let own_effort = text("effort")
        .or(text("thinking"))
        .and_then(crate::models::effort_str_label);
    let chosen = |from, value: &Option<String>| match from {
        ChatSettingFrom::Chat => value.clone(),
        ChatSettingFrom::Bot => None,
    };
    let saved_model = chosen(chat.model.model_from, &chat.model.model);
    let saved_effort = chosen(chat.model.effort_from, &chat.model.effort);
    let levels_of = |id: Option<&str>| {
        let model = id.map_or(own, |id| {
            if bare {
                id
            } else {
                id.strip_prefix("openrouter/").unwrap_or(id)
            }
        });
        let mut levels = vec![(
            None,
            match own_effort {
                Some(level) => format!("{}’s own: {level}", agent.name),
                None if !own_tool => "Tool default".into(),
                None => format!("{}’s own", agent.name),
            },
        )];
        if let Some((option, _)) = resolve_model(&catalog, model) {
            levels.extend(option.effort_levels.iter().map(|level| {
                (
                    Some(level.as_str().to_owned()),
                    effort_label(*level).to_owned(),
                )
            }));
        }
        // What is saved and on no list stays, so opening the form never loses it.
        if let Some(saved) = &saved_effort
            && saved_model.as_deref() == id
            && !levels
                .iter()
                .any(|(level, _)| level.as_ref() == Some(saved))
        {
            levels.push((Some(saved.clone()), saved.clone()));
        }
        levels
    };
    let default = if own_tool {
        format!("{}’s own: {own_name}", agent.name)
    } else {
        format!("{} default", crate::team::adapter_label(adapter))
    };
    let mut models = vec![(None, default)];
    let mut levels = vec![levels_of(None)];
    for option in &catalog {
        let id = if bare {
            option.id.clone()
        } else {
            format!("openrouter/{}", option.id)
        };
        let label = if option.label.trim().is_empty() {
            option.id.clone()
        } else {
            option.label.clone()
        };
        levels.push(levels_of(Some(&id)));
        models.push((Some(id), label));
    }
    if let Some(saved) = &saved_model
        && !models.iter().any(|(id, _)| id.as_ref() == Some(saved))
    {
        levels.push(levels_of(Some(saved)));
        models.push((
            Some(saved.clone()),
            words::model_name(adapter, saved, facts.catalogs),
        ));
    }
    ModelChoices { models, levels }
}

fn old_chats(agent: &AgentId) -> Item {
    item(
        'L',
        "New thread from an old chat…",
        Act::Do(Box::new(Ask::OldChats(agent.clone()))),
    )
}

fn has_words(entry: &BotEntry) -> bool {
    entry
        .text
        .as_deref()
        .is_some_and(|text| !text.trim().is_empty())
}

impl Chats {
    pub(crate) fn held_overlay_key(&mut self, code: KeyCode) -> bool {
        crate::keys::held_confirm(&mut self.held, code)
    }

    /// `None` when the key is not for this screen.
    pub fn key(&mut self, key: KeyEvent, facts: &Facts<'_>) -> Option<Step> {
        let ctrl = key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
        if self.over.is_some() {
            if matches!(self.over, Some(Over::Menu(_)))
                && crate::keys::held_confirm(&mut self.held, key.code)
            {
                return Some(Step::default());
            }
            return Some(self.over_key(key, facts));
        }
        if self.writing {
            return Some(self.write_key(key, facts));
        }
        if self.find.as_ref().is_some_and(|find| find.typing) && self.open.is_none() {
            return Some(self.find_key(key));
        }
        if ctrl {
            return None;
        }
        if crate::keys::held_confirm(&mut self.held, key.code) {
            return Some(Step::default());
        }
        let step = if self.open.is_some() {
            self.chat_key(key.code, facts)
        } else if self.archived.is_some() {
            self.archive_key(key.code)
        } else {
            self.list_key(key.code, facts)
        };
        if step.is_some() && matches!(key.code, KeyCode::Enter | KeyCode::Char(' ')) {
            // The same press, held, must not go on into what it opened.
            self.held = true;
        }
        step
    }

    fn over_key(&mut self, key: KeyEvent, facts: &Facts<'_>) -> Step {
        let Some(over) = self.over.as_mut() else {
            return Step::default();
        };
        match over.key(key, facts.company_id) {
            Pressed::Stay => Step::default(),
            Pressed::Close => {
                self.over = None;
                self.held = true;
                Step::default()
            }
            Pressed::Send(ask) => {
                self.held = true;
                self.said = None;
                self.trouble = None;
                Step::ask(*ask)
            }
            Pressed::Act(act) => {
                self.over = None;
                self.act(act, facts)
            }
        }
    }

    fn act(&mut self, act: Act, facts: &Facts<'_>) -> Step {
        match act {
            Act::OpenThread(agent, task) => Step::asks(self.follow_to(agent, Some(task))),
            Act::Outside(outside) => Step::go(*outside),
            Act::Do(ask) => self.small(*ask),
            Act::Show(over) => {
                self.held = true;
                self.over = Some(*over);
                Step::default()
            }
            Act::Reply(seq) => {
                self.reply_to(seq);
                Step::default()
            }
            Act::NewThread(agent, from) => self.new_thread(agent, from),
            Act::Archived(agent) => {
                self.archived = Some(Archived {
                    agent: agent.clone(),
                    threads: None,
                    at: 0,
                    trouble: None,
                });
                let mut asks = self.leave_chat();
                self.back.clear();
                asks.push(Ask::Archived(agent));
                Step::asks(asks)
            }
            Act::Whole(seq, why) => self.whole(seq, why, facts),
            Act::Bring => self.bring(),
            Act::ReadStart => Step::asks(self.read_start()),
            act @ (Act::OpenAsk(_) | Act::AnswerAsk(_) | Act::FixAsk(_)) => {
                self.act_on_ask(act, facts)
            }
        }
    }

    // ---- The list ----

    fn list_key(&mut self, code: KeyCode, facts: &Facts<'_>) -> Option<Step> {
        let rows = self.rows();
        let chosen = self.chosen_row();
        let at = chosen
            .as_ref()
            .and_then(|row| rows.iter().position(|known| known == row))
            .unwrap_or(0);
        self.said = None;
        match code {
            KeyCode::Down | KeyCode::Char('j') => {
                self.row = rows
                    .get((at + 1).min(rows.len().saturating_sub(1)))
                    .cloned();
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.row = rows.get(at.saturating_sub(1)).cloned();
            }
            KeyCode::Char('/') => {
                self.find.get_or_insert_with(Find::default).typing = true;
            }
            KeyCode::Esc => {
                self.find.take()?;
            }
            KeyCode::Char(' ') if !matches!(chosen, Some(RowId::More(_))) => return None,
            KeyCode::Enter | KeyCode::Char(' ') => match chosen? {
                RowId::Bot(agent) => {
                    self.back.clear();
                    return Some(Step::asks(self.open_chat(&agent, None, None)));
                }
                RowId::Thread(agent, task) => {
                    self.back.clear();
                    return Some(Step::asks(self.open_chat(&agent, Some(task), None)));
                }
                RowId::More(agent) => {
                    if !self.unfolded.remove(&agent) {
                        self.unfolded.insert(agent);
                    }
                }
                RowId::Hit(at) => {
                    let hit = self.find.as_ref()?.hits.get(at)?.clone();
                    self.row = Some(RowId::Hit(at));
                    self.back.clear();
                    return Some(Step::asks(self.open_chat(
                        &hit.agent_id,
                        Some(hit.task_id),
                        Some(hit.seq),
                    )));
                }
                RowId::MoreHits => return Some(self.search(true)),
            },
            KeyCode::Char('n') => {
                let agent = self.row_agent(&chosen?)?;
                if self.bot(&agent).is_some_and(|bot| bot.closed.is_some()) {
                    return Some(Step::default());
                }
                return Some(self.new_thread(agent, ThreadFrom::Now));
            }
            KeyCode::Char('.') => {
                self.over = self.row_menu(&chosen?, facts);
            }
            _ => return None,
        }
        Some(Step::default())
    }

    fn row_agent(&self, row: &RowId) -> Option<AgentId> {
        match row {
            RowId::Bot(agent) | RowId::Thread(agent, _) | RowId::More(agent) => Some(agent.clone()),
            RowId::Hit(at) => Some(self.find.as_ref()?.hits.get(*at)?.agent_id.clone()),
            RowId::MoreHits => None,
        }
    }

    fn row_menu(&self, row: &RowId, facts: &Facts<'_>) -> Option<Over> {
        if let RowId::Thread(_, task) = row {
            let (_, thread) = self.thread(task)?;
            return Some(Over::menu(
                thread.title.clone(),
                self.thread_items(thread, facts),
            ));
        }
        let agent = self.row_agent(row)?;
        Some(Over::menu(
            self.bot_name(&agent),
            self.bot_items(&agent, facts),
        ))
    }

    fn thread_items(&self, thread: &BotThread, facts: &Facts<'_>) -> Vec<Item> {
        let task = thread.task_id.clone();
        let mut items = Vec::new();
        // The last reply may be older than the last entry, so the computer checks the place.
        if let Some(id) = thread
            .work
            .as_ref()
            .filter(|w| facts.work() && w.can_retry)
            .and_then(|w| w.id.as_ref())
        {
            items.push(item(
                'y',
                "Try again",
                Act::Do(Box::new(Ask::RetryWork {
                    work: id.clone(),
                    key: super::new_key(),
                })),
            ));
        } else if thread.state == ThreadState::Failed {
            items.push(item(
                'y',
                "Try again",
                Act::Do(Box::new(Ask::Retry {
                    task: task.clone(),
                    seq: thread.last_seq,
                    key: super::new_key(),
                })),
            ));
        }
        if matches!(
            thread.state,
            ThreadState::Working | ThreadState::Waiting | ThreadState::Needs
        ) {
            items.push(item(
                'x',
                "Stop…",
                Act::Show(Box::new(Over::stop(task.clone(), None))),
            ));
        }
        items.push(item(
            'r',
            "Rename…",
            Act::Show(Box::new(Over::rename(task.clone(), &thread.title))),
        ));
        items.push(item(
            'z',
            "Archive",
            Act::Do(Box::new(Ask::Archive {
                task,
                confirm: false,
            })),
        ));
        items
    }

    fn bot_items(&self, agent: &AgentId, facts: &Facts<'_>) -> Vec<Item> {
        let Some(bot) = self.bot(agent) else {
            return Vec::new();
        };
        let change = |params: BotChatsSettingsParams| Act::Do(Box::new(Ask::Settings(params)));
        let base = || settings(facts.company_id, agent);
        let mut items = Vec::new();
        if bot.closed.is_none() {
            items.push(item(
                'n',
                "New thread",
                Act::NewThread(agent.clone(), ThreadFrom::Now),
            ));
            if facts.parity() {
                items.push(old_chats(agent));
            }
            items.push(item(
                'e',
                "New thread that starts from nothing",
                Act::NewThread(agent.clone(), ThreadFrom::Nothing),
            ));
        }
        items.push(item(
            'p',
            if bot.pinned { "Unpin" } else { "Pin" },
            change(BotChatsSettingsParams {
                pinned: Some(!bot.pinned),
                ..base()
            }),
        ));
        items.push(item(
            'm',
            if bot.muted {
                "Notify me again"
            } else {
                "Mute: no notifications for its answers"
            },
            change(BotChatsSettingsParams {
                muted: Some(!bot.muted),
                ..base()
            }),
        ));
        if bot.closed.is_none() || bot.lead {
            items.push(item(
                'l',
                if bot.lead {
                    "Not the lead any more"
                } else {
                    "Make it the lead"
                },
                change(BotChatsSettingsParams {
                    lead: Some(!bot.lead),
                    ..base()
                }),
            ));
        }
        items.push(item(
            'h',
            format!("Messages an hour: {}…", bot.owner_per_hour),
            Act::Show(Box::new(Over::per_hour(
                agent.clone(),
                &bot.name,
                bot.owner_per_hour,
            ))),
        ));
        if facts.work() && bot.closed.is_none() {
            items.push(super::work::returns(
                agent,
                bot.threads_return == zerohead_core::ThreadsReturn::Always,
                facts,
            ));
        }
        if bot.archived_threads > 0 {
            items.push(item(
                'a',
                format!("Archived threads ({})", bot.archived_threads),
                Act::Archived(agent.clone()),
            ));
        }
        if let Some(task) = bot.task_id.as_ref().filter(|_| bot.closed.is_none()) {
            items.push(item(
                'f',
                "Start fresh…",
                Act::Show(Box::new(Over::fresh(
                    task.clone(),
                    bot.generation,
                    &bot.name,
                ))),
            ));
        }
        items
    }

    fn find_key(&mut self, key: KeyEvent) -> Step {
        let Some(find) = self.find.as_mut() else {
            return Step::default();
        };
        match key.code {
            KeyCode::Esc => self.find = None,
            KeyCode::Down | KeyCode::Tab => {
                find.typing = false;
                self.row = self.rows().first().cloned();
            }
            KeyCode::Enter => {
                self.held = true;
                return self.search(false);
            }
            _ => {
                let before = find.text.text.clone();
                find.text.key(key, false);
                if find.text.text != before {
                    // What was found was for other words.
                    find.asked = None;
                    find.hits.clear();
                    find.next = None;
                    find.busy = false;
                    find.trouble = None;
                    self.row = self.rows().first().cloned();
                }
            }
        }
        Step::default()
    }

    /// Looks through all messages for the words, or for the next page of what was found.
    fn search(&mut self, more: bool) -> Step {
        let Some(find) = self.find.as_mut() else {
            return Step::default();
        };
        let query = find.text.text.trim().to_owned();
        if query.is_empty() || find.busy {
            return Step::default();
        }
        let cursor = if more { find.next.clone() } else { None };
        find.busy = true;
        find.typing = false;
        find.trouble = None;
        find.asked = Some(query.clone());
        Step::ask(Ask::Search { query, cursor })
    }

    fn archive_key(&mut self, code: KeyCode) -> Option<Step> {
        let archived = self.archived.as_mut()?;
        let threads = archived.threads.as_deref().unwrap_or(&[]);
        let thread = threads.get(archived.at).cloned();
        match code {
            KeyCode::Down | KeyCode::Char('j') => {
                archived.at = (archived.at + 1).min(threads.len().saturating_sub(1));
            }
            KeyCode::Up | KeyCode::Char('k') => archived.at = archived.at.saturating_sub(1),
            KeyCode::Esc => {
                self.row = Some(RowId::Bot(archived.agent.clone()));
                self.archived = None;
            }
            KeyCode::Enter => {
                let agent = archived.agent.clone();
                return Some(Step::asks(self.open_chat(
                    &agent,
                    Some(thread?.task_id),
                    None,
                )));
            }
            KeyCode::Char('u') => return Some(self.small(Ask::Restore(thread?.task_id))),
            KeyCode::Char('D') => {
                let thread = thread?;
                self.over = Some(Over::delete(thread.task_id, &thread.title));
            }
            _ => return None,
        }
        Some(Step::default())
    }

    // ---- One conversation ----

    fn chat_key(&mut self, code: KeyCode, facts: &Facts<'_>) -> Option<Step> {
        if !self.asked.is_empty() {
            return self.page_key(code, facts);
        }
        if code == KeyCode::Esc {
            self.said = None;
            return Some(Step::asks(self.go_back()));
        }
        let open = self.open.as_ref()?;
        let agent = open.agent.clone();
        if open.gone.is_some() {
            return None;
        }
        let chat = open.chat.clone();
        let task = open.task.clone();
        let closed = self.is_closed();
        let moved = match code {
            KeyCode::Down | KeyCode::Char('j') => Some(self.step(true)),
            KeyCode::Up | KeyCode::Char('k') => Some(self.step(false)),
            KeyCode::PageDown => Some(self.leaf(true)),
            KeyCode::PageUp => Some(self.leaf(false)),
            KeyCode::Char('p') => Some(self.older()),
            KeyCode::Char('n') => Some(self.newer()),
            KeyCode::Char('G') | KeyCode::End => Some(self.go_to_end()),
            KeyCode::Char('g') | KeyCode::Home => {
                self.show_row(0);
                self.choose_visible();
                Some(Vec::new())
            }
            _ => None,
        };
        if let Some(asks) = moved {
            return Some(Step::asks(asks));
        }
        match code {
            KeyCode::Char('c') => {
                if chat.is_some() && !closed {
                    self.writing = true;
                    self.said = None;
                }
            }
            KeyCode::Char('*') if facts.parity() => {
                let entry = self.chosen_entry()?;
                return Some(self.small(Ask::Star {
                    task: task?,
                    seq: entry.seq,
                    starred: !entry.starred,
                }));
            }
            KeyCode::Char('R') => {
                if let Some(seq) = self
                    .chosen_entry()
                    .filter(|entry| has_words(entry) && !closed)
                    .map(|entry| entry.seq)
                {
                    self.reply_to(seq);
                }
            }
            KeyCode::Char('t') if !closed => return Some(self.new_thread(agent, ThreadFrom::Now)),
            KeyCode::Char('T') if !closed => {
                let seq = self.chosen_entry().map(|entry| entry.seq);
                let Some(seq) = seq.filter(|_| chat.as_ref().is_some_and(|chat| chat.is_main))
                else {
                    self.said =
                        Some("A thread can start from a message of the main chat only.".into());
                    return Some(Step::default());
                };
                return Some(self.new_thread(agent, ThreadFrom::Entry { seq }));
            }
            KeyCode::Enter => return Some(self.enter_chosen(facts)),
            KeyCode::Char('e') => return Some(self.unfold(facts)),
            KeyCode::Char('a') => {
                let title = chat.as_ref()?.title.clone();
                let name = self.bot_name(&agent);
                let main = chat.as_ref()?.is_main;
                self.over = Some(Over::menu(
                    if main { name } else { title },
                    self.chat_items(facts),
                ));
            }
            KeyCode::Char('o') => return Some(self.fix(facts)),
            KeyCode::Char('x') => {
                let chat = chat?;
                let going = chat.reply.is_some()
                    || matches!(
                        chat.state,
                        ThreadState::Working | ThreadState::Waiting | ThreadState::Needs
                    );
                if going {
                    self.over = Some(Over::stop(chat.task_id, chat.reply.map(|reply| reply.id)));
                } else {
                    self.said = Some("Nothing is going on here.".into());
                }
            }
            KeyCode::Char('y') => return Some(self.again(facts)),
            KeyCode::Char('b') if chat.as_ref().is_some_and(|chat| !chat.is_main) => {
                return Some(self.bring());
            }
            KeyCode::Char('s') if chat.as_ref().is_some_and(|chat| !chat.is_main) => {
                let items = self.start_items();
                if items.is_empty() {
                    self.said = Some("This thread started from nothing.".into());
                } else {
                    self.over = Some(Over::menu("What this thread starts from", items));
                }
            }
            KeyCode::Char('M') if !closed => self.show_model(facts),
            KeyCode::Char('u') => return Some(Step::go(Outside::Cards)),
            KeyCode::Char('v') => {
                if self.attachments().is_empty() {
                    self.said = Some("There are no files here.".into());
                } else {
                    return Some(Step::go(Outside::Files));
                }
            }
            KeyCode::Char('d') => return Some(self.details(facts)),
            KeyCode::Char('h') => {
                let main = self.bot(&agent).and_then(|bot| bot.task_id.clone());
                if main.is_some() && main != task {
                    return Some(Step::asks(self.follow_to(agent, main)));
                }
            }
            KeyCode::Char('.') => {
                self.over = Some(Over::menu(
                    self.bot_name(&agent),
                    self.bot_items(&agent, facts),
                ));
            }
            _ => return None,
        }
        Some(Step::default())
    }

    fn reply_to(&mut self, seq: i64) {
        let Some(open) = &self.open else {
            return;
        };
        let (Some(task), Some(entry)) = (open.task.clone(), open.entry(seq)) else {
            return;
        };
        let quote = Quote {
            seq,
            from_owner: entry.kind == BotEntryKind::Owner,
            text: super::quote_words(entry.text.as_deref().unwrap_or("")),
        };
        self.drafts.entry(task).or_default().quote = Some(quote);
        self.writing = true;
    }

    pub(super) fn chosen_item(&self) -> Option<ItemId> {
        let laid = self.laid.borrow();
        let chosen = self.open.as_ref()?.chosen.as_ref();
        chosen
            .filter(|item| laid.blocks.iter().any(|block| &&block.id == item))
            .cloned()
            .or_else(|| {
                laid.blocks
                    .iter()
                    .rfind(|block| block.id.can_be_chosen() && block.rows > 0)
                    .map(|block| block.id.clone())
            })
    }

    fn chosen_entry(&self) -> Option<&BotEntry> {
        match self.chosen_item()? {
            ItemId::Entry(seq) => self.open.as_ref()?.entry(seq),
            _ => None,
        }
    }

    /// The items for the menu of a conversation: about the chosen entry, then about the chat.
    fn chat_items(&self, facts: &Facts<'_>) -> Vec<Item> {
        let Some((open, chat)) = self
            .open
            .as_ref()
            .and_then(|open| Some((open, open.chat.as_ref()?)))
        else {
            return Vec::new();
        };
        let closed = self.is_closed();
        let task = chat.task_id.clone();
        let mut items = Vec::new();
        if facts.handoffs()
            && let Some(ask) = self
                .chosen_entry()
                .and_then(|entry| entry.handoff.as_deref())
        {
            items.push(item(
                'W',
                format!("What {} was asked…", facts.name(&ask.bot)),
                Act::Show(Box::new(self.ask_menu(ask, facts))),
            ));
        }
        if facts.work()
            && let Some(entry) = self.chosen_entry()
        {
            if !closed && entry.as_work {
                items.push(item(
                    'C',
                    "Continue as work",
                    Act::Do(Box::new(Ask::AsWork {
                        task: task.clone(),
                        seq: entry.seq,
                    })),
                ));
            }
            if !entry.work.is_empty()
                && let Some(menu) = self.work_menu(&entry.work, facts)
            {
                items.push(item('W', "Threads and work…", Act::Show(Box::new(menu))));
            }
        }
        if let Some(entry) = self
            .chosen_entry()
            .filter(|entry| has_words(entry) || (facts.parity() && !entry.attachments.is_empty()))
        {
            let seq = entry.seq;
            if !closed && has_words(entry) {
                items.push(item('R', "Reply to this message", Act::Reply(seq)));
            }
            if entry.waiting {
                items.push(item(
                    'k',
                    "Take it back",
                    Act::Do(Box::new(Ask::TakeBack {
                        task: task.clone(),
                        seq,
                    })),
                ));
            }
            items.push(item(
                '*',
                if entry.starred {
                    "Remove the star"
                } else {
                    "Star it"
                },
                Act::Do(Box::new(Ask::Star {
                    task: task.clone(),
                    seq,
                    starred: !entry.starred,
                })),
            ));
            if !closed && chat.is_main {
                items.push(item(
                    'T',
                    "New thread from here",
                    Act::NewThread(open.agent.clone(), ThreadFrom::Entry { seq }),
                ));
            }
            if super::work::finished_answer(entry) && !chat.is_main {
                items.push(item(
                    'v',
                    "Bring this over…",
                    Act::Whole(seq, WhyWhole::Bring),
                ));
            }
            let turn_into_task = if facts.parity() {
                Act::Show(Box::new(Over::confirm(
                    Ask::FromMessage {
                        task: task.clone(),
                        seq,
                        key: super::new_key(),
                    },
                    "Turn into a task?",
                    "This quotes the whole message in a Workspace task where others can see it. Nobody starts work until you assign it.",
                    "Make the task",
                    "Making…",
                )))
            } else {
                Act::Whole(seq, WhyWhole::Task)
            };
            if has_words(entry) {
                items.push(item('w', "Turn into a task…", turn_into_task));
            }
        }
        if !chat.is_main && facts.work() && !closed {
            if let Some(work) = chat.work.as_deref() {
                items.extend(self.work_items(work, &open.agent, facts));
            }
            if chat.by_bot {
                items.push(super::work::returns(
                    &open.agent,
                    chat.returns_by_itself,
                    facts,
                ));
            }
        }
        if !chat.is_main {
            items.push(item('b', "Bring the last answer over…", Act::Bring));
        }
        if closed {
            return items;
        }
        if facts.parity() && open.has_messages() {
            items.push(item(
                'X',
                "Delete the messages…",
                Act::Show(Box::new(Over::clear(chat))),
            ));
        }
        if chat.archived_at.is_some() {
            items.push(item(
                'u',
                "Restore the thread",
                Act::Do(Box::new(Ask::Restore(task.clone()))),
            ));
            items.push(item(
                'D',
                "Delete the thread…",
                Act::Show(Box::new(Over::delete(task, &chat.title))),
            ));
            return items;
        }
        if facts.parity() {
            let on = chat.answer_only;
            let ask = Ask::Options(zerohead_core::BotChatsOptionsParams {
                company_id: facts.company_id.clone(),
                task_id: task.clone(),
                adapter_override: None,
                answer_only: Some(!on),
            });
            items.push(item(
                'A',
                if on {
                    "Answer only · turn off"
                } else {
                    "Answer only · turn on"
                },
                Act::Do(Box::new(ask)),
            ));
            if let Some(tools) = self.tool_menu(chat, facts) {
                items.push(item('l', "Tool for this chat…", Act::Show(Box::new(tools))));
            }
            if chat.is_main {
                items.push(old_chats(&open.agent));
            }
        }
        if let Some(over) = self.model_over(facts) {
            items.push(item('M', "Model of this chat…", Act::Show(Box::new(over))));
        }
        let name = self.bot_name(&open.agent);
        items.push(item(
            'f',
            "Start fresh…",
            Act::Show(Box::new(Over::fresh(task.clone(), chat.generation, &name))),
        ));
        if chat.is_main {
            items.push(item(
                't',
                "New thread",
                Act::NewThread(open.agent.clone(), ThreadFrom::Now),
            ));
            items.push(item(
                'e',
                "New thread that starts from nothing",
                Act::NewThread(open.agent.clone(), ThreadFrom::Nothing),
            ));
        } else {
            items.push(item(
                'r',
                "Rename the thread…",
                Act::Show(Box::new(Over::rename(task.clone(), &chat.title))),
            ));
            items.push(item(
                'z',
                "Archive the thread",
                Act::Do(Box::new(Ask::Archive {
                    task,
                    confirm: false,
                })),
            ));
        }
        items
    }

    fn start_items(&self) -> Vec<Item> {
        let Some(chat) = self.open.as_ref().and_then(|open| open.chat.as_ref()) else {
            return Vec::new();
        };
        let Some(start) = &chat.start else {
            return Vec::new();
        };
        let task = chat.task_id.clone();
        let closed = self.is_closed();
        let mut items = Vec::new();
        if start.text.is_some() {
            items.push(item('e', "Read it", Act::ReadStart));
        }
        if closed {
            return items;
        }
        if let Some(summary) = start
            .summary
            .as_ref()
            .filter(|summary| matches!(summary.state, SummaryState::Failed | SummaryState::Stopped))
            .filter(|_| start.source == ContextSource::Summary && start.text.is_none())
        {
            items.push(item(
                'y',
                "Ask for the summary again",
                Act::Do(Box::new(Ask::AskSummary {
                    task: task.clone(),
                    summary: summary.id,
                })),
            ));
        }
        if start.source != ContextSource::None {
            items.push(item(
                'c',
                "Change it…",
                Act::Show(Box::new(Over::start(task.clone(), Some(start)))),
            ));
            items.push(item(
                'w',
                "Go on without it",
                Act::Do(Box::new(Ask::SetStart {
                    task,
                    start: StartChange::Without,
                })),
            ));
        } else if start.can_return {
            items.push(item(
                'u',
                "Use it again",
                Act::Do(Box::new(Ask::SetStart {
                    task,
                    start: StartChange::With,
                })),
            ));
        }
        items
    }

    fn tool_menu(&self, chat: &BotConversation, facts: &Facts<'_>) -> Option<Over> {
        let bot = self.bot(&chat.agent_id)?;
        let mut items = Vec::new();
        for tool in facts.harnesses.iter().filter(|h| {
            h.state == zerohead_core::harness::HarnessState::Connected
                && !h.missing
                && crate::state::is_harness_adapter(h.harness)
        }) {
            let adapter = (tool.harness != bot.adapter).then_some(tool.harness);
            let mut label = crate::team::adapter_label(tool.harness).to_owned();
            if adapter.is_none() {
                label.push_str(" · bot’s own");
            }
            if adapter == chat.adapter_override {
                label.push_str(" · current");
            }
            let ask = Ask::Options(zerohead_core::BotChatsOptionsParams {
                company_id: facts.company_id.clone(),
                task_id: chat.task_id.clone(),
                adapter_override: Some(adapter),
                answer_only: None,
            });
            let key = char::from_digit((items.len() + 1) as u32, 10).unwrap_or('·');
            items.push(item(key, label, Act::Do(Box::new(ask))));
        }
        (!items.is_empty()).then(|| Over::menu("Tool for this chat", items))
    }

    fn model_over(&self, facts: &Facts<'_>) -> Option<Over> {
        let open = self.open.as_ref()?;
        let chat = open.chat.as_ref()?;
        let agent = facts.agents.iter().find(|agent| agent.id == open.agent)?;
        Some(Over::model(
            chat,
            &agent.name,
            model_choices(agent, chat, facts),
        ))
    }

    fn show_model(&mut self, facts: &Facts<'_>) {
        self.over = self.model_over(facts);
        self.writing &= self.over.is_none();
    }

    /// The bring-over form needs all words of the answer, so they are fetched first.
    fn bring(&mut self) -> Step {
        let Some(chat) = self.open.as_ref().and_then(|open| open.chat.as_ref()) else {
            return Step::default();
        };
        if chat.is_main {
            return Step::default();
        }
        let task = chat.task_id.clone();
        self.small(Ask::LastReply { task })
    }

    fn whole(&mut self, seq: i64, why: WhyWhole, facts: &Facts<'_>) -> Step {
        let Some((open, task)) = self
            .open
            .as_ref()
            .and_then(|open| Some((open, open.task.clone()?)))
        else {
            return Step::default();
        };
        let Some(entry) = open.entry(seq) else {
            return Step::default();
        };
        if entry.more && !open.whole.contains_key(&seq) {
            return self.small(Ask::Whole { task, seq, why });
        }
        let text = open.words_of(entry).to_owned();
        let last = open.last_seq();
        match why {
            WhyWhole::Show => {}
            WhyWhole::Bring => self.bring_form(task, text, Some(last), facts),
            WhyWhole::Task => self.over = Some(Over::task(task, text)),
        }
        Step::default()
    }

    /// The place, dialog or words an entry is about.
    fn enter_chosen(&mut self, facts: &Facts<'_>) -> Step {
        let Some(chosen) = self.chosen_item() else {
            return Step::default();
        };
        let Some(open) = &self.open else {
            return Step::default();
        };
        let agent = open.agent.clone();
        match &chosen {
            ItemId::Older => return Step::asks(self.older()),
            ItemId::Newer => return Step::asks(self.newer()),
            ItemId::Start => return self.unfold(facts),
            ItemId::Out(_) | ItemId::Live => return Step::default(),
            ItemId::Ask(id) => {
                let Some(ask) = self.asks().into_iter().find(|ask| &ask.id == id).cloned() else {
                    return Step::default();
                };
                if let Some(approval) = ask.approval_id {
                    return self.small(Ask::Approval(approval));
                }
                if words::is_question(ask.kind) {
                    if let Some(task) = open.task.clone() {
                        self.over = Some(Over::answer(task, &ask));
                    }
                    return Step::default();
                }
                return ask
                    .task_id
                    .map_or_else(Step::default, |task| Step::go(Outside::Task(task)));
            }
            ItemId::Entry(_) => {}
        }
        let Some(entry) = self.chosen_entry() else {
            return Step::default();
        };
        if facts.handoffs()
            && let Some(ask) = entry.handoff.as_deref().cloned()
        {
            return self.enter_ask(&ask, facts);
        }
        if facts.work() && !entry.work.is_empty() {
            self.over = self.work_menu(&entry.work, facts);
            return Step::default();
        }
        if let Some(id) = entry.approval_id.clone() {
            return match &entry.approval {
                Some(approval) if words::approval_closed(approval).is_none() => {
                    Step::go(Outside::Approve(approval.clone()))
                }
                Some(_) => Step::default(),
                None => self.small(Ask::Approval(id)),
            };
        }
        if entry.card.is_some() {
            return Step::go(Outside::Cards);
        }
        if let Some(source) = &entry.source
            && !matches!(entry.kind, BotEntryKind::Owner | BotEntryKind::Reply)
        {
            let source = source.task_id.clone();
            return Step::asks(self.follow_to(agent, Some(source)));
        }
        if let Some(task) = &entry.task
            && task.kind != zerohead_core::TaskKind::Chat
        {
            return Step::go(Outside::Task(task.id.clone()));
        }
        if !entry.attachments.is_empty() {
            return Step::go(Outside::Files);
        }
        self.unfold(facts)
    }

    /// All words of a long entry, or a folded one opened or closed.
    fn unfold(&mut self, facts: &Facts<'_>) -> Step {
        let Some(chosen) = self.chosen_item() else {
            return Step::default();
        };
        if let ItemId::Out(key) = &chosen {
            // Back into the message box, to change it.
            if let Some(at) = self
                .out
                .iter()
                .position(|out| &out.key == key && matches!(out.state, OutState::Failed(_)))
            {
                let out = self.out.remove(at);
                self.put_back(&out.task, out.body, out.quote);
            }
            return Step::default();
        }
        let folds = match &chosen {
            ItemId::Start => true,
            ItemId::Entry(_) => self
                .chosen_entry()
                .is_some_and(|entry| entry.kind == BotEntryKind::Summary),
            _ => false,
        };
        if folds && let Some(open) = self.open.as_mut() {
            if !open.unfolded.remove(&chosen) {
                open.unfolded.insert(chosen.clone());
            } else {
                return Step::default();
            }
        }
        match chosen {
            ItemId::Entry(seq) => self.whole(seq, WhyWhole::Show, facts),
            _ => Step::default(),
        }
    }

    /// What the chosen reply did, step by step, with its model and cost.
    fn details(&mut self, facts: &Facts<'_>) -> Step {
        let run: Option<RunId> = self
            .chosen_entry()
            .and_then(|entry| entry.run.as_ref())
            .map(|run| run.id.clone());
        let Some(open) = self.open.as_mut() else {
            return Step::default();
        };
        if run.is_none() || open.steps == run {
            open.steps = None;
            return Step::default();
        }
        open.steps.clone_from(&run);
        match run {
            Some(run) if !facts.run_logs.contains_key(&run) => Step::go(Outside::Log(run)),
            _ => Step::default(),
        }
    }

    /// What the line above the message box offers.
    fn fix(&mut self, facts: &Facts<'_>) -> Step {
        let fix = self.status(facts).and_then(|status| status.fix);
        let Some((open, chat)) = self
            .open
            .as_ref()
            .and_then(|open| Some((open, open.chat.as_ref()?)))
        else {
            return Step::default();
        };
        let agent = open.agent.clone();
        let task = chat.task_id.clone();
        let wait = chat.wait.clone();
        match fix {
            None => Step::default(),
            Some(fix) => self.press_fix(fix, &agent, task, wait.as_ref()),
        }
    }

    /// What a line offers, for this bot and what it waits for.
    pub(super) fn press_fix(
        &mut self,
        fix: Fix,
        agent: &AgentId,
        task: zerohead_core::TaskId,
        wait: Option<&BotWait>,
    ) -> Step {
        let agent = agent.clone();
        match fix {
            Fix::Continue => match wait {
                Some(BotWait::RunLimit { root }) => {
                    let ask = Ask::Continue {
                        task,
                        root: root.id.clone(),
                        revision: root.revision,
                    };
                    self.small(ask)
                }
                _ => Step::default(),
            },
            Fix::Resume => self.small(Ask::Resume(agent)),
            Fix::Restore => self.small(Ask::Restore(task)),
            Fix::Budget(scope, budget) => Step::go(Outside::Budget {
                scope,
                budget,
                agent,
            }),
            Fix::Spending => Step::go(Outside::Spending),
            Fix::AgentTools => Step::go(Outside::AgentTools),
            Fix::OpenRouter => Step::go(Outside::OpenRouter),
            Fix::Handoffs => Step::go(Outside::Handoffs),
            Fix::PerHour => {
                let now = self.bot(&agent).map_or(0, |bot| bot.owner_per_hour);
                self.over = Some(Over::per_hour(agent.clone(), &self.bot_name(&agent), now));
                Step::default()
            }
        }
    }

    /// A message that did not go, or a reply that failed, once more.
    fn again(&mut self, facts: &Facts<'_>) -> Step {
        let Some(task) = self.active_task().cloned() else {
            return Step::default();
        };
        // The one he chose, or all of them in the order they were written.
        let chosen = match self.open.as_ref().and_then(|open| open.chosen.as_ref()) {
            Some(ItemId::Out(key)) => Some(key.clone()),
            _ => None,
        };
        let failed: Vec<usize> = (0..self.out.len())
            .filter(|at| {
                let out = &self.out[*at];
                out.task == task
                    && matches!(out.state, OutState::Failed(_))
                    && chosen.as_ref().is_none_or(|key| &out.key == key)
            })
            .collect();
        if !failed.is_empty() {
            if !facts.connected {
                self.trouble = Some("There is no connection to zerohead.".into());
                return Step::default();
            }
            for at in failed {
                self.out[at].state = OutState::Queued;
            }
            return Step::asks(self.send_next(&task, facts.company_id));
        }
        // The chosen line about a summary that failed, and it is still the newest one.
        if let Some(summary) = self.failed_summary() {
            return self.small(Ask::AskSummary { task, summary });
        }
        match self.retry_seq() {
            Some(seq) => self.small(Ask::Retry {
                task,
                seq,
                key: super::new_key(),
            }),
            None => {
                self.said = Some("There is nothing to try again.".into());
                Step::default()
            }
        }
    }

    /// The chosen summary, when it failed and can be asked for again.
    pub(super) fn failed_summary(&self) -> Option<i64> {
        let id = self.chosen_entry()?.summary.as_ref()?.id;
        let newest = self.open.as_ref()?.chat.as_ref()?.summary.as_ref()?;
        (newest.id == id
            && matches!(newest.state, SummaryState::Failed | SummaryState::Stopped)
            && !self.is_closed())
        .then_some(id)
    }

    // ---- Moving through a conversation ----

    /// Puts this row of the conversation at the top.
    fn show_row(&mut self, top: usize) {
        let laid = self.laid.borrow();
        let Some(open) = self.open.as_mut() else {
            return;
        };
        let last = laid.total.saturating_sub(laid.height);
        let top = top.min(last);
        open.follow = top >= last && !open.has_after;
        open.anchor = laid
            .blocks
            .iter()
            .rfind(|block| block.start <= top)
            .map(|block| Anchor {
                item: block.id.clone(),
                offset: top.cast_signed() - (block.start + block.lead).cast_signed(),
            });
    }

    /// The first entry that is wholly on the screen becomes the chosen one.
    fn choose_visible(&mut self) {
        let laid = self.laid.borrow();
        let Some(open) = self.open.as_mut() else {
            return;
        };
        let last = laid.total.saturating_sub(laid.height);
        let top = match &open.anchor {
            _ if open.follow => last,
            Some(anchor) => laid
                .blocks
                .iter()
                .find(|block| block.id == anchor.item)
                .map_or(0, |block| {
                    (block.start + block.lead).saturating_add_signed(anchor.offset)
                }),
            None => laid.top,
        };
        open.chosen = laid
            .blocks
            .iter()
            .filter(|block| block.id.can_be_chosen() && block.rows > 0)
            .find(|block| block.start + block.lead >= top)
            .map(|block| block.id.clone())
            .or(open.chosen.take());
    }

    /// The next or the previous entry. A long one is read to its end first.
    fn step(&mut self, down: bool) -> Vec<Ask> {
        let Some(chosen) = self.chosen_item() else {
            return Vec::new();
        };
        let (blocks, top, height) = {
            let laid = self.laid.borrow();
            (laid.blocks.clone(), laid.top, laid.height.max(1))
        };
        let Some(at) = blocks.iter().position(|block| block.id == chosen) else {
            return Vec::new();
        };
        let block = &blocks[at];
        let end = block.start + block.rows;
        let can = |block: &&super::render::Placed| block.id.can_be_chosen() && block.rows > 0;
        if down {
            if end > top + height {
                self.show_row(top + SCROLL_ROWS.min(end - top - height));
                self.pick(chosen);
                return Vec::new();
            }
            match blocks[at + 1..].iter().find(can) {
                Some(next) => {
                    let end = next.start + next.rows;
                    let to = if next.rows > height {
                        next.start
                    } else {
                        top.max(end.saturating_sub(height))
                    };
                    self.show_row(to.max(top));
                    self.pick(next.id.clone());
                    Vec::new()
                }
                None if self.open.as_ref().is_some_and(|open| open.has_after) => self.newer(),
                None => self.go_to_end(),
            }
        } else {
            if block.start < top {
                self.show_row(top - SCROLL_ROWS.min(top - block.start));
                self.pick(chosen);
                return Vec::new();
            }
            match blocks[..at].iter().rfind(can) {
                Some(previous) => {
                    let end = previous.start + previous.rows;
                    let to = if previous.rows > height {
                        end - height
                    } else {
                        previous.start
                    };
                    self.show_row(to.min(top));
                    self.pick(previous.id.clone());
                    Vec::new()
                }
                None => {
                    self.show_row(0);
                    self.pick(chosen);
                    self.older()
                }
            }
        }
    }

    fn pick(&mut self, item: ItemId) {
        if let Some(open) = self.open.as_mut() {
            open.chosen = Some(item);
        }
    }

    /// A screen further.
    fn leaf(&mut self, down: bool) -> Vec<Ask> {
        let (top, height, total) = {
            let laid = self.laid.borrow();
            (laid.top, laid.height, laid.total)
        };
        let far = height.saturating_sub(2).max(1);
        if down {
            if top + height >= total {
                return if self.open.as_ref().is_some_and(|open| open.has_after) {
                    self.newer()
                } else {
                    self.go_to_end()
                };
            }
            self.show_row(top + far);
        } else {
            if top == 0 {
                return self.older();
            }
            self.show_row(top.saturating_sub(far));
        }
        self.choose_visible();
        Vec::new()
    }

    /// The page before the first entry. The line on the screen stays where it is.
    fn older(&mut self) -> Vec<Ask> {
        let top = self.laid.borrow().top;
        let first = match self.open.as_ref() {
            Some(open) if open.has_before && !open.asking_older && open.loaded => {
                open.entries.first().map(|entry| entry.seq)
            }
            _ => None,
        };
        let Some(first) = first else {
            return Vec::new();
        };
        self.show_row(top);
        // The mark for older messages goes away, so the entry below it holds the place.
        let next = {
            let laid = self.laid.borrow();
            laid.blocks
                .iter()
                .find(|block| block.id != ItemId::Older)
                .map(|block| (block.id.clone(), block.start + block.lead))
        };
        let Some(open) = self.open.as_mut() else {
            return Vec::new();
        };
        if open
            .anchor
            .as_ref()
            .is_none_or(|anchor| anchor.item == ItemId::Older)
            && let Some((item, start)) = next
        {
            open.anchor = Some(Anchor {
                item,
                offset: top.cast_signed() - start.cast_signed(),
            });
        }
        open.follow = false;
        open.asking_older = true;
        open.task
            .clone()
            .map(|task| Ask::Page {
                task,
                place: Place::Before(first),
            })
            .into_iter()
            .collect()
    }

    fn newer(&mut self) -> Vec<Ask> {
        let Some(open) = self.open.as_mut() else {
            return Vec::new();
        };
        let (Some(task), Some(last)) = (
            open.task.clone(),
            open.entries.last().map(|entry| entry.seq),
        ) else {
            return Vec::new();
        };
        if !open.has_after || open.asking_newer {
            return Vec::new();
        }
        open.asking_newer = true;
        vec![Ask::Page {
            task,
            place: Place::After(last),
        }]
    }

    /// Shows the start of a thread, unfolded, at the top.
    pub fn read_start(&mut self) -> Vec<Ask> {
        let Some(open) = self.open.as_mut() else {
            return Vec::new();
        };
        open.unfolded.insert(ItemId::Start);
        open.chosen = Some(ItemId::Start);
        open.follow = false;
        open.anchor = Some(Anchor {
            item: ItemId::Start,
            offset: 0,
        });
        if !open.has_before || open.asking_newest {
            return Vec::new();
        }
        open.asking_newest = true;
        open.task
            .clone()
            .map(|task| Ask::Page {
                task,
                place: Place::Around(1),
            })
            .into_iter()
            .collect()
    }

    // ---- The message box ----

    fn write_key(&mut self, key: KeyEvent, facts: &Facts<'_>) -> Step {
        let Some(task) = self.active_task().cloned() else {
            self.writing = false;
            return Step::default();
        };
        if key.code == KeyCode::Esc {
            self.writing = false;
            self.said = None;
            return Step::default();
        }
        if key.code == KeyCode::Enter && !super::edit::is_new_line(key) {
            let text = self
                .drafts
                .get(&task)
                .map_or_else(String::new, |draft| draft.text.text.clone());
            return self.submit(&text, facts);
        }
        let draft = self.drafts.entry(task).or_default();
        if key.code == KeyCode::Backspace && draft.text.text.is_empty() {
            draft.quote = None;
            return Step::default();
        }
        draft.text.key(key, true);
        Step::default()
    }

    /// Enter in the message box, or a command picked from the `/` menu.
    pub fn submit(&mut self, text: &str, facts: &Facts<'_>) -> Step {
        if facts.parity() && text.trim().eq_ignore_ascii_case("/clear") {
            if let Some(open) = &self.open
                && let Some(chat) = &open.chat
            {
                if open.has_messages() {
                    self.over = Some(Over::clear(chat));
                    self.held = true;
                } else {
                    self.said = Some("There are no messages to delete.".into());
                }
                self.writing = false;
                self.drafts.remove(&chat.task_id);
            }
            return Step::default();
        }
        if is_model_command(text.trim()) {
            if let Some(task) = self.active_task().cloned() {
                self.drafts.remove(&task);
            }
            self.held = true;
            self.show_model(facts);
            return Step::default();
        }
        let asks = self.send(text, facts);
        self.sent_by_enter = !text.trim().is_empty();
        Step::asks(asks)
    }
}
