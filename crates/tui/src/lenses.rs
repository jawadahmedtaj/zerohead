//! More → Saved views. Every outstanding read or deletion has a unique request token.
use crate::{
    browse::Call,
    client::RpcClient,
    memory_ui::{clean, paint},
    state::{AppState, ConnectionStatus, KeyAction},
    theme::Palette,
};
use crossterm::event::KeyCode;
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::Style,
    text::{Line, Span},
};
use std::cell::Cell;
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

/// Rendering owns the bounds, including after a resize. Clamp at key time too,
/// so a burst of Down events at the bottom never delays the next Up.
#[derive(Clone, Debug, Default)]
struct Scroll {
    top: Cell<u16>,
    max: Cell<u16>,
}

impl Scroll {
    fn offset(&self, rows: usize, height: u16) -> u16 {
        let max = rows.saturating_sub(usize::from(height));
        self.max.set(u16::try_from(max).unwrap_or(u16::MAX));
        self.top.set(self.top.get().min(self.max.get()));
        self.top.get()
    }
}

#[derive(Clone, Debug, Default)]
pub struct Views {
    items: Vec<SavedLens>,
    index: usize,
    blocks: Option<Vec<UiBlockPayload>>,
    scroll: Scroll,
    pending: Option<LensId>,
    error: Option<String>,
    confirm: Option<Scroll>,
}

impl Views {
    fn request(&mut self, company: &CompanyId, action: Action) -> Call {
        let token = LensId::new();
        self.pending = Some(token.clone());
        self.error = None;
        self.confirm = None;
        self.scroll = Scroll::default();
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
        if self.confirm.is_some() || self.blocks.is_some() {
            let scroll = self.confirm.as_ref().unwrap_or(&self.scroll);
            let top = scroll.top.get();
            match code {
                KeyCode::Char('j') | KeyCode::Down => {
                    scroll.top.set(top.saturating_add(1).min(scroll.max.get()));
                    return Some(KeyAction::None);
                }
                KeyCode::Char('k') | KeyCode::Up => {
                    scroll.top.set(top.saturating_sub(1));
                    return Some(KeyAction::None);
                }
                _ => {}
            }
        }
        if self.confirm.take().is_some() {
            if code == KeyCode::Char('y') {
                return send(self.request(company, Action::Delete(selected?)));
            }
            return Some(KeyAction::None);
        }
        match code {
            KeyCode::Esc if self.blocks.is_some() => self.blocks = None,
            KeyCode::Char('j') | KeyCode::Down => {
                self.index = (self.index + 1).min(self.items.len().saturating_sub(1))
            }
            KeyCode::Char('k') | KeyCode::Up => self.index = self.index.saturating_sub(1),
            KeyCode::Char('d') if selected.is_some() => self.confirm = Some(Scroll::default()),
            KeyCode::Char('r') if self.blocks.is_none() => return send(self.open(company)),
            KeyCode::Enter | KeyCode::Char('r') => {
                return send(self.request(company, Action::Open(selected?)));
            }
            _ => return None,
        }
        Some(KeyAction::None)
    }
}

// Lay out the same rows we paint. Estimating word wraps misses padding in
// metric tables. Keep styled graphemes together, even inside long words.
fn visual_rows(line: Line<'static>, width: u16) -> Vec<Line<'static>> {
    let width = usize::from(width);
    if width == 0 || line.width() <= width {
        return vec![line];
    }
    let mut rows = Vec::new();
    let mut row = Line::default();
    let mut used = 0;
    let glyphs: Vec<_> = line.styled_graphemes(Style::default()).collect();
    for run in glyphs.chunk_by(|a, b| a.is_whitespace() == b.is_whitespace()) {
        let spaces = run[0].is_whitespace();
        let cells: usize = run.iter().map(|g| Span::raw(g.symbol).width()).sum();
        if !spaces && cells <= width && used + cells > width {
            rows.push(std::mem::take(&mut row));
            used = 0;
        }
        for glyph in run {
            let size = Span::raw(glyph.symbol).width();
            if size > width {
                continue;
            }
            if used + size > width {
                if spaces {
                    break;
                }
                rows.push(std::mem::take(&mut row));
                used = 0;
            }
            if let Some(span) = row.spans.last_mut().filter(|s| s.style == glyph.style) {
                span.content.to_mut().push_str(glyph.symbol);
            } else {
                row.push_span(Span::styled(glyph.symbol.to_owned(), glyph.style));
            }
            used += size;
        }
    }
    rows.push(row);
    rows
}

pub fn render(frame: &mut Frame, area: Rect, app: &AppState, palette: &Palette) {
    let state = &app.views;
    let wrap = |line| visual_rows(line, area.width);
    let mut lines = wrap(Line::from("Saved views"));
    let mut scroll = 0;
    if app.connection != ConnectionStatus::Connected {
        lines.push(Line::from("Reconnect to see saved views."));
    } else if state.pending.is_some() {
        lines.push(Line::from("Loading…"));
    } else if let (Some(confirm), Some(item)) = (&state.confirm, state.items.get(state.index)) {
        // Keep the choices on screen even when the title alone fills the viewport.
        let prompt = if area.width >= 25 {
            "Delete? y Yes  Esc Cancel"
        } else {
            "Delete? y / Esc"
        };
        let header = wrap(Line::from(prompt));
        let height = header.len() as u16;
        let [actions, title] =
            Layout::vertical([Constraint::Length(height), Constraint::Fill(1)]).areas(area);
        paint(frame, actions, header, 0, palette);
        let lines = wrap(Line::from(clean(&item.title)));
        let offset = confirm.offset(lines.len(), title.height);
        paint(frame, title, lines, offset, palette);
        return;
    } else if let (Some(blocks), Some(item)) = (&state.blocks, state.items.get(state.index)) {
        lines.extend(wrap(Line::from(clean(&item.title))));
        if let Some(desc) = &item.description {
            lines.extend(wrap(Line::from(clean(desc))));
        }
        for block in blocks {
            lines.push(Line::default());
            lines.extend(
                crate::ui_blocks::render_payload_lines(
                    block,
                    UiBlockStatus::Resolved,
                    None,
                    Some(&app.company_data),
                    palette,
                )
                .into_iter()
                .flat_map(wrap),
            );
        }
        scroll = state.scroll.offset(lines.len(), area.height);
    } else {
        if let Some(e) = &state.error {
            lines.extend(wrap(Line::from(clean(e))));
        } else if state.items.is_empty() {
            lines.push(Line::from("Create a view in More → Views in the web app."));
        }
        for (i, lens) in state.items.iter().enumerate() {
            let rows = wrap(Line::from(format!(
                "{} {}",
                if i == state.index { "▸" } else { " " },
                clean(&lens.title)
            )));
            if i == state.index {
                // For an oversized title keep its selection marker visible.
                scroll = crate::memory_ui::into_view(
                    lines.len(),
                    area.height,
                    rows.len().min(usize::from(area.height)),
                );
            }
            lines.extend(rows);
        }
    }
    paint(frame, area, lines, scroll, palette);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::Screen;
    use crate::theme::ColorMode;
    use ratatui::{Terminal, backend::TestBackend};

    fn narrow_app(company: &CompanyId) -> AppState {
        let mut app = AppState {
            active_company_id: Some(company.clone()),
            api_level: 66,
            connection: ConnectionStatus::Connected,
            screen: Screen::Views,
            ..Default::default()
        };
        for i in 0..5 {
            app.views.items.push(SavedLens {
                id: LensId::new(),
                company_id: company.clone(),
                title: format!("View {i} {} end-{i}", "weekly review ".repeat(8)),
                description: Some("Project notes for the week. ".repeat(20)),
                sections: vec![zerohead_core::LensSection::SpendComparison { days: 7 }],
                created_at: 1,
                updated_at: 1,
            });
        }
        app
    }

    fn draw(app: &AppState, width: u16, height: u16) -> Vec<String> {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        let palette = Palette::for_state(ColorMode::Plain, None);
        terminal
            .draw(|frame| render(frame, frame.area(), app, &palette))
            .unwrap();
        let buf = terminal.backend().buffer();
        (0..height)
            .map(|y| (0..width).map(|x| buf[(x, y)].symbol()).collect())
            .collect()
    }

    #[test]
    fn wrapped_detail_reaches_last_row_and_reverses_immediately() {
        let company = CompanyId::new();
        let mut app = narrow_app(&company);
        app.views.blocks = Some(vec![UiBlockPayload::MetricTable {
            title: "Team budgets".into(),
            columns: vec!["Team".into(), "Monthly limit".into(), "Warn at".into()],
            rows: vec![
                vec!["Customer operations".into(), "No limit".into(), "—".into()],
                vec!["Sales".into(), "$100".into(), "75%".into()],
            ],
            footnote: Some("Last row".into()),
        }]);
        for width in [17, 23, 32] {
            let top = draw(&app, width, 6);
            assert!(top[0].contains("Saved views"));
            for _ in 0..150 {
                app.views.key(KeyCode::Down, &company);
            }
            let bottom = draw(&app, width, 6);
            assert!(bottom[5].contains("Last row"), "{bottom:?}");
            app.views.key(KeyCode::Up, &company);
            let back = draw(&app, width, 6);
            assert_eq!(back[1..], bottom[..5]);
            // A wider terminal lowers the bound even without another key.
            let wider = draw(&app, width * 2, 6);
            assert!(wider[5].contains("Last row"));
            app.views.key(KeyCode::Char('k'), &company);
            assert_eq!(draw(&app, width * 2, 6)[1..], wider[..5]);
            for _ in 0..150 {
                app.views.key(KeyCode::Char('k'), &company);
            }
            assert_eq!(draw(&app, width, 6), top);
        }
    }

    #[test]
    fn wrapped_list_keeps_selection_and_delete_prompt_visible_after_an_error() {
        let company = CompanyId::new();
        let mut app = narrow_app(&company);
        app.views.error = Some("This view could not be loaded. Please retry.".into());
        for i in 0..5 {
            let rows = draw(&app, 19, 5);
            assert!(rows[0].contains(&format!("▸ View {i}")), "{rows:?}");
            app.views.key(KeyCode::Char('j'), &company);
        }
        app.views.key(KeyCode::Up, &company);
        let selected = draw(&app, 19, 5);
        assert!(selected[0].contains("▸ View 3"));
        app.views.key(KeyCode::Char('d'), &company);
        let prompt = draw(&app, 19, 5);
        assert!(
            prompt[0].contains("Delete") && prompt[0].contains("y") && prompt[0].contains("Esc")
        );
        assert!(prompt[1].contains("View 3"));
        for _ in 0..20 {
            app.views.key(KeyCode::Down, &company);
        }
        let bottom = draw(&app, 19, 5);
        assert_eq!(bottom[0], prompt[0]);
        assert!(bottom[4].contains("end-3"));
        app.views.key(KeyCode::Esc, &company);
        assert_eq!(draw(&app, 19, 5), selected);
        app.views.items[4].title = "業務のまとめ weekly review".into();
        app.views.key(KeyCode::Down, &company);
        let rows = draw(&app, 19, 5);
        assert!(
            rows[3].contains("▸ 業") && rows[4].contains("weekly review"),
            "{rows:?}"
        );
    }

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
        assert!(state.confirm.is_none());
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
