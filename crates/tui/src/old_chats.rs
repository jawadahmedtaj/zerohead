//! History kept on this computer. Reading uses the old paging and file calls. The only
//! ways out with a change are deleting the chosen chat and starting an empty bot thread.

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind};
use ratatui::{
    Frame,
    layout::Rect,
    style::{Modifier, Style},
    text::Line,
    widgets::Paragraph,
};
use zerohead_core::{AgentId, CompanyId, StandaloneChatId, StandaloneChatSummary, ThreadFrom};

use crate::{
    browse::Call,
    memory_ui::clean,
    standalone_chat::{
        StandaloneChatCall as Read, StandaloneChatEffect, StandaloneChatView as View,
    },
    state::{AppState, KeyAction, Screen},
    theme::Palette,
};

#[derive(Clone, Debug, Default)]
pub(crate) struct History {
    query: String,
    selected: usize,
    mode: Mode,
}

#[derive(Clone, Debug, Default)]
enum Mode {
    #[default]
    Browse,
    Search,
    Delete {
        id: StandaloneChatId,
        confirm: bool,
    },
    Switch {
        company: CompanyId,
        confirm: bool,
    },
    Bots {
        company: CompanyId,
        selected: Option<AgentId>,
    },
}

impl History {
    pub fn close(&mut self) {
        self.mode = Mode::Browse;
    }

    pub fn deleted(&mut self, chat_id: &StandaloneChatId) {
        if matches!(&self.mode, Mode::Delete { id, .. } if id == chat_id) {
            self.close();
        }
    }

    pub fn choosing_bot(&self) -> bool {
        matches!(self.mode, Mode::Bots { .. })
    }

    pub fn modal(&self) -> bool {
        !matches!(self.mode, Mode::Browse)
    }

    fn matches<'a>(
        &self,
        chats: &'a [StandaloneChatSummary],
    ) -> Vec<(usize, &'a StandaloneChatSummary)> {
        let query = self.query.trim().to_lowercase();
        chats
            .iter()
            .enumerate()
            .filter(|(_, chat)| {
                query.is_empty()
                    || [
                        Some(chat.title.as_str()),
                        chat.last_preview.as_deref(),
                        chat.company_name.as_deref(),
                    ]
                    .into_iter()
                    .flatten()
                    .any(|text| text.to_lowercase().contains(&query))
            })
            .collect()
    }
}

pub fn keybar(app: &AppState) -> &'static str {
    let state = &app.standalone_chat;
    match state.history.mode {
        Mode::Search => "Enter Finish search  Esc Clear",
        Mode::Delete { .. } | Mode::Switch { .. } => "Tab Choose  Enter Confirm  Esc Go back",
        Mode::Bots { .. } => "j/k Choose  Enter Start thread  Esc Go back",
        Mode::Browse if state.active_chat.is_some() => {
            "j/k Scroll  p Older  v Files  b Continue with a bot  d Delete  Esc Back"
        }
        Mode::Browse => "j/k Move  / Search  Enter Read  d Delete  Esc Back",
    }
}

fn moved(code: KeyCode, at: usize, len: usize) -> usize {
    let last = len.saturating_sub(1);
    match code {
        KeyCode::Down | KeyCode::Char('j') => (at + 1).min(last),
        KeyCode::Up | KeyCode::Char('k') => at.saturating_sub(1),
        KeyCode::Home => 0,
        KeyCode::End => last,
        _ => at.min(last),
    }
}

pub fn key(app: &mut AppState, key: KeyEvent) -> Option<KeyAction> {
    let state = &mut app.standalone_chat;
    let history = &mut state.history;
    let code = key.code;
    let handled = Some(KeyAction::None);
    match &mut history.mode {
        Mode::Search => {
            match code {
                KeyCode::Esc => {
                    history.query.clear();
                    history.mode = Mode::Browse;
                }
                KeyCode::Enter => history.mode = Mode::Browse,
                KeyCode::Backspace => {
                    history.query.pop();
                }
                KeyCode::Char(c) if !c.is_control() => history.query.push(c),
                _ => {}
            }
            history.selected = 0;
            return handled;
        }
        Mode::Delete { id, confirm } => {
            match code {
                KeyCode::Tab | KeyCode::BackTab | KeyCode::Left | KeyCode::Right => {
                    *confirm = !*confirm
                }
                KeyCode::Enter if key.kind == KeyEventKind::Press && *confirm => {
                    let chat_id = id.clone();
                    history.mode = Mode::Browse;
                    return Some(KeyAction::Calls(vec![Call::StandaloneChat(Read::Delete {
                        chat_id,
                    })]));
                }
                KeyCode::Esc | KeyCode::Enter => history.mode = Mode::Browse,
                _ => {}
            }
            return handled;
        }
        Mode::Switch { company, confirm } => {
            match code {
                KeyCode::Tab | KeyCode::BackTab | KeyCode::Left | KeyCode::Right => {
                    *confirm = !*confirm
                }
                KeyCode::Enter if key.kind == KeyEventKind::Press && *confirm => {
                    let target = company.clone();
                    history.mode = Mode::Bots {
                        company: target.clone(),
                        selected: None,
                    };
                    return Some(KeyAction::SwitchCompany(target));
                }
                KeyCode::Esc | KeyCode::Enter => history.close(),
                _ => {}
            }
            return handled;
        }
        Mode::Bots { company, selected } => {
            if code == KeyCode::Esc || Some(&*company) != app.active_company_id.as_ref() {
                history.mode = Mode::Browse;
                return handled;
            }
            if !app.chats.loaded || !app.chats.ready || app.chats.list_trouble.is_some() {
                if code == KeyCode::Enter {
                    history.close();
                }
                return handled;
            }
            let choices: Vec<_> = app
                .chats
                .bots
                .iter()
                .filter(|bot| bot.closed.is_none())
                .collect();
            let at = choices
                .iter()
                .position(|b| Some(&b.agent_id) == selected.as_ref())
                .map_or(0, |i| i + 1);
            if code == KeyCode::Enter {
                history.mode = Mode::Browse;
                if at == 0 {
                    return handled;
                }
                let agent = choices[at - 1].agent_id.clone();
                let chat = state.active_chat.as_ref()?;
                let from = ThreadFrom::OldChat {
                    chat_id: chat.id.clone(),
                };
                return Some(app.continue_old_chat(agent, from));
            }
            let next = moved(code, at, choices.len() + 1);
            *selected = next
                .checked_sub(1)
                .map(|index| choices[index].agent_id.clone());
            return handled;
        }
        Mode::Browse => {}
    }

    if code == KeyCode::Char('d') {
        let matches = history.matches(&state.chats);
        let chat = state.active_chat.as_ref().or_else(|| {
            matches
                .get(history.selected.min(matches.len().saturating_sub(1)))
                .map(|(_, c)| *c)
        });
        if let Some(chat) = chat {
            history.mode = Mode::Delete {
                id: chat.id.clone(),
                confirm: false,
            };
        }
        return handled;
    }
    match &state.view {
        View::List => {
            let matches = history.matches(&state.chats);
            history.selected = moved(code, history.selected, matches.len());
            match code {
                KeyCode::Char('/') => {
                    history.mode = Mode::Search;
                    return handled;
                }
                KeyCode::Esc if !history.query.is_empty() => {
                    history.query.clear();
                    history.selected = 0;
                    return handled;
                }
                KeyCode::Esc => return Some(app.go_screen(Screen::Home)),
                KeyCode::Enter => {
                    let &(index, _) = matches.get(history.selected)?;
                    state.selected = index;
                }
                KeyCode::Char('r') => {}
                KeyCode::Char('j' | 'k')
                | KeyCode::Up
                | KeyCode::Down
                | KeyCode::Home
                | KeyCode::End => return handled,
                _ => return None,
            }
        }
        View::Chat { .. } => match code {
            KeyCode::Char('b') => {
                let chat = state.active_chat.as_ref()?;
                let company = chat.company_id.as_ref().or(app.active_company_id.as_ref());
                let Some(company) = company.filter(|id| app.companies.iter().any(|c| c.id == **id))
                else {
                    state.notice = Some("Create a company and a bot in Chats first.".into());
                    return handled;
                };
                if Some(company) != app.active_company_id.as_ref() {
                    history.mode = Mode::Switch {
                        company: company.clone(),
                        confirm: false,
                    };
                } else {
                    history.mode = Mode::Bots {
                        company: company.clone(),
                        selected: None,
                    };
                    app.load_history_bots();
                }
                return handled;
            }
            KeyCode::Char('v') if !state.attachments.is_empty() => {
                app.attachments_overlay.toggle(state.attachments.len());
                return handled;
            }
            KeyCode::Esc
            | KeyCode::Backspace
            | KeyCode::Down
            | KeyCode::Up
            | KeyCode::End
            | KeyCode::Char('j' | 'k' | 'G' | 'p') => {}
            _ => return None,
        },
        _ => return handled,
    }
    // Only the read keys above reach the pre-76 handler.
    match state.on_key(key, &[], &[], &app.model_catalogs, app.api_level)? {
        StandaloneChatEffect::Calls(calls) => Some(KeyAction::Calls(
            calls.into_iter().map(Call::StandaloneChat).collect(),
        )),
        StandaloneChatEffect::Handled => handled,
    }
}

/// Draw the list or a choice. The transcript itself is shared with older computers.
pub fn render(frame: &mut Frame, area: Rect, app: &AppState, palette: &Palette) -> bool {
    let state = &app.standalone_chat;
    let history = &state.history;
    let bold = Style::default()
        .fg(palette.text)
        .add_modifier(Modifier::BOLD);
    let plain = Style::default().fg(palette.text_secondary);
    let mut lines = Vec::new();
    let mut choices = Vec::new();
    let mut at = 0;
    match &history.mode {
        Mode::Delete { id, confirm } => {
            let title = state
                .chats
                .iter()
                .find(|c| &c.id == id)
                .map(|c| clean(&c.title))
                .unwrap_or_default();
            lines.push(Line::styled("Delete this chat?", bold));
            lines.push(Line::styled(title, plain));
            lines.push(Line::styled(
                "Its messages and files will be gone for good.",
                plain,
            ));
            lines.push(Line::styled(
                if *confirm {
                    "  [ Go back ]   ▸ [ Delete chat ]"
                } else {
                    "▸ [ Go back ]     [ Delete chat ]"
                },
                bold,
            ));
        }
        Mode::Switch { company, confirm } => {
            let name = app
                .companies
                .iter()
                .find(|c| &c.id == company)
                .map(|c| clean(&c.name))
                .unwrap_or_default();
            lines.push(Line::styled(
                format!("Switch to {name} to choose a bot?"),
                bold,
            ));
            lines.push(Line::styled(
                "Switching companies clears unsent drafts.",
                plain,
            ));
            lines.push(Line::styled(
                if *confirm {
                    "  [ Go back ]   ▸ [ Switch company ]"
                } else {
                    "▸ [ Go back ]     [ Switch company ]"
                },
                bold,
            ));
        }
        Mode::Bots { selected, .. } => {
            lines.push(Line::styled("Continue with a bot", bold));
            let name = app
                .active_company()
                .map(|c| clean(&c.name))
                .unwrap_or_default();
            lines.push(Line::styled(
                format!("Choose a bot in {name} for a new thread."),
                plain,
            ));
            if let Some(chat) = &state.active_chat {
                if chat.company_id.is_none() {
                    lines.push(Line::styled("This chat was independent.", plain));
                }
                lines.push(Line::styled(
                    format!("The bot will see a summary of “{}”.", clean(&chat.title)),
                    plain,
                ));
            }
            lines.push(Line::styled(
                "Nothing runs until you send a message.",
                plain,
            ));
            choices.push("Go back".to_owned());
            if let Some(err) = &app.chats.list_trouble {
                lines.push(Line::styled(clean(err), plain));
            } else if !app.chats.loaded {
                lines.push(Line::styled("Loading bots…", plain));
            } else if !app.chats.ready {
                lines.push(Line::styled("Chats are unavailable.", plain));
            } else {
                for bot in app.chats.bots.iter().filter(|bot| bot.closed.is_none()) {
                    if Some(&bot.agent_id) == selected.as_ref() {
                        at = choices.len();
                    }
                    choices.push(format!("{} · {}", clean(&bot.name), clean(&bot.title)));
                }
                if choices.len() == 1 {
                    lines.push(Line::styled(
                        "There are no bots you can chat with here.",
                        plain,
                    ));
                }
            }
        }
        Mode::Browse if state.active_chat.is_some() => return false,
        Mode::Browse | Mode::Search => {
            lines.push(Line::styled("Old chats", bold));
            lines.push(Line::styled(
                "Read a chat, delete it, or go on with a bot.",
                plain,
            ));
            let caret = if matches!(history.mode, Mode::Search) {
                "▏"
            } else {
                ""
            };
            lines.push(Line::styled(
                format!("Search  {}{caret}", clean(&history.query)),
                plain,
            ));
            if let Some(err) = &state.error {
                lines.push(Line::styled(clean(err), plain));
            }
            for (_, chat) in history.matches(&state.chats) {
                let scope = clean(chat.company_name.as_deref().unwrap_or("Independent"));
                let archived = if chat.archived_at.is_some() {
                    "Archived · "
                } else {
                    ""
                };
                let preview = clean(chat.last_preview.as_deref().unwrap_or(""));
                choices.push(format!(
                    "{archived}{} · {scope}  {preview}",
                    clean(&chat.title)
                ));
            }
            if choices.is_empty() {
                lines.push(Line::styled("No matching chats.", plain));
            }
            at = history.selected.min(choices.len().saturating_sub(1));
        }
    }
    let rows = usize::from(area.height).saturating_sub(lines.len());
    for (idx, choice) in choices
        .into_iter()
        .enumerate()
        .skip((at + 1).saturating_sub(rows))
        .take(rows)
    {
        let marker = if idx == at { "▸ " } else { "  " };
        lines.push(Line::styled(
            format!("{marker}{choice}"),
            if idx == at { bold } else { plain },
        ));
    }
    frame.render_widget(Paragraph::new(lines), area);
    true
}
