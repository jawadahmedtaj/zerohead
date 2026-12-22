//! More → Saved views. Every outstanding read or deletion has a unique request token.
use crate::{
    browse::Call,
    client::RpcClient,
    memory_ui::{clean, paint},
    state::{AppState, ConnectionStatus, KeyAction},
    theme::Palette,
};
use crossterm::event::KeyCode;
use ratatui::{Frame, layout::Rect, text::Line};
use zerohead_core::{
    CompanyId, LensId, LensParams, LensesListParams, SavedLens, UiBlockPayload, UiBlockStatus,
};

#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    pub company: CompanyId,
    pub token: LensId,
    action: Action,
}

#[derive(Clone, Debug, PartialEq)]
enum Action {
    List,
    Open(LensId),
    Delete(LensId),
}

#[derive(Clone, Debug)]
pub enum Answer {
    List(Vec<SavedLens>),
    Detail(Vec<UiBlockPayload>),
}

pub async fn execute(client: &RpcClient, req: &Request) -> Result<Answer, String> {
    let company_id = req.company.clone();
    match &req.action {
        Action::Open(id) => client
            .call(
                "lenses.evaluate",
                &LensParams {
                    company_id,
                    lens_id: id.clone(),
                },
            )
            .await
            .map(Answer::Detail)
            .map_err(crate::format_tui_error),
        action => {
            if let Action::Delete(id) = action {
                client
                    .call::<_, zerohead_core::rpc::Empty>(
                        "lenses.delete",
                        &LensParams {
                            company_id: company_id.clone(),
                            lens_id: id.clone(),
                        },
                    )
                    .await
                    .map_err(crate::format_tui_error)?;
            }
            client
                .call("lenses.list", &LensesListParams { company_id })
                .await
                .map(Answer::List)
                .map_err(crate::format_tui_error)
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Views {
    items: Vec<SavedLens>,
    index: usize,
    blocks: Option<Vec<UiBlockPayload>>,
    scroll: u16,
    pending: Option<LensId>,
    error: Option<String>,
    confirm: bool,
}

impl Views {
    fn request(&mut self, company: &CompanyId, action: Action) -> Call {
        let token = LensId::new();
        self.pending = Some(token.clone());
        self.error = None;
        self.confirm = false;
        self.scroll = 0;
        Call::Views(Request {
            company: company.clone(),
            token,
            action,
        })
    }
    pub fn open(&mut self, company: &CompanyId) -> Call {
        *self = Self::default();
        self.request(company, Action::List)
    }
    pub fn apply(&mut self, token: LensId, result: Result<Answer, String>) {
        if self.pending.as_ref() != Some(&token) {
            return;
        }
        self.pending = None;
        match result {
            Ok(Answer::List(items)) => {
                self.index = self.index.min(items.len().saturating_sub(1));
                self.items = items;
                self.blocks = None;
            }
            Ok(Answer::Detail(blocks)) => self.blocks = Some(blocks),
            Err(error) => {
                self.error = Some(error);
                self.blocks = None;
            }
        }
    }
    pub fn key(&mut self, code: KeyCode, company: &CompanyId) -> Option<KeyAction> {
        let send = |call| Some(KeyAction::Calls(vec![call]));
        if self.pending.is_some() {
            return None;
        }
        let selected = self.items.get(self.index).map(|l| l.id.clone());
        if self.confirm {
            self.confirm = false;
            if code == KeyCode::Char('y') {
                return send(self.request(company, Action::Delete(selected?)));
            }
            return Some(KeyAction::None);
        }
        match code {
            KeyCode::Esc if self.blocks.is_some() => self.blocks = None,
            KeyCode::Char('j') | KeyCode::Down if self.blocks.is_some() => {
                self.scroll = self.scroll.saturating_add(1)
            }
            KeyCode::Char('k') | KeyCode::Up if self.blocks.is_some() => {
                self.scroll = self.scroll.saturating_sub(1)
            }
            KeyCode::Char('j') | KeyCode::Down => {
                self.index = (self.index + 1).min(self.items.len().saturating_sub(1))
            }
            KeyCode::Char('k') | KeyCode::Up => self.index = self.index.saturating_sub(1),
            KeyCode::Char('d') if selected.is_some() => self.confirm = true,
            KeyCode::Char('r') if self.blocks.is_none() => return send(self.open(company)),
            KeyCode::Enter | KeyCode::Char('r') => {
                return send(self.request(company, Action::Open(selected?)));
            }
            _ => return None,
        }
        Some(KeyAction::None)
    }
}

pub fn render(frame: &mut Frame, area: Rect, app: &AppState, palette: &Palette) {
    let state = &app.views;
    let mut lines = vec![Line::from("Saved views")];
    let mut scroll = 0;
    if app.connection != ConnectionStatus::Connected {
        lines.push(Line::from("Reconnect to see saved views."));
    } else if state.pending.is_some() {
        lines.push(Line::from("Loading…"));
    } else if state.confirm {
        if let Some(item) = state.items.get(state.index) {
            lines.push(Line::from(format!(
                "Delete “{}”?  y Yes  Esc Cancel",
                clean(&item.title)
            )));
        }
    } else if let (Some(blocks), Some(item)) = (&state.blocks, state.items.get(state.index)) {
        lines.push(Line::from(clean(&item.title)));
        if let Some(desc) = &item.description {
            lines.push(Line::from(clean(desc)));
        }
        for block in blocks {
            lines.push(Line::default());
            lines.extend(crate::ui_blocks::render_payload_lines(
                block,
                UiBlockStatus::Resolved,
                None,
                Some(&app.company_data),
                palette,
            ));
        }
        scroll = state
            .scroll
            .min((lines.len() as u16).saturating_sub(area.height));
    } else {
        if let Some(e) = &state.error {
            lines.push(Line::from(clean(e)));
        } else if state.items.is_empty() {
            lines.push(Line::from("Create a view in More → Views in the web app."));
        }
        for (i, lens) in state.items.iter().enumerate() {
            lines.push(Line::from(format!(
                "{} {}",
                if i == state.index { "▸" } else { " " },
                clean(&lens.title)
            )));
        }
        scroll = crate::memory_ui::into_view(state.index + 1, area.height, 1);
    }
    paint(frame, area, lines, scroll, palette);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::Screen;

    #[test]
    fn gate_stale_reads_detail_and_delete_confirmation() {
        let company = CompanyId::new();
        let mut app = AppState {
            active_company_id: Some(company.clone()),
            api_level: 65,
            ..Default::default()
        };
        assert!(!app.visible_more_screens().contains(&Screen::Views));
        app.api_level = 66;
        assert!(app.visible_more_screens().contains(&Screen::Views));
        let state = &mut app.views;
        let Call::Views(old) = state.open(&company) else {
            panic!()
        };
        let Call::Views(current) = state.open(&company) else {
            panic!()
        };
        state.apply(old.token, Err("stale".into()));
        assert!(state.pending.is_some() && state.error.is_none());
        let id = LensId::new();
        state.apply(
            current.token,
            Ok(Answer::List(vec![SavedLens {
                id: id.clone(),
                company_id: company.clone(),
                title: "Week".into(),
                description: None,
                sections: vec![zerohead_core::LensSection::SpendComparison { days: 7 }],
                created_at: 1,
                updated_at: 1,
            }])),
        );
        let Some(KeyAction::Calls(calls)) = state.key(KeyCode::Enter, &company) else {
            panic!()
        };
        let Call::Views(req) = &calls[0] else {
            panic!()
        };
        assert_eq!(req.action, Action::Open(id.clone()));
        state.apply(req.token.clone(), Ok(Answer::Detail(vec![])));
        assert!(state.blocks.is_some());
        assert_eq!(
            state.key(KeyCode::Char('d'), &company),
            Some(KeyAction::None)
        );
        state.key(KeyCode::Esc, &company);
        assert!(!state.confirm);
        state.key(KeyCode::Char('d'), &company);
        let Some(KeyAction::Calls(calls)) = state.key(KeyCode::Char('y'), &company) else {
            panic!()
        };
        let Call::Views(req) = &calls[0] else {
            panic!()
        };
        assert_eq!(req.action, Action::Delete(id));
    }
}
