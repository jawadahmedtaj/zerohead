//! What one bot asked another (`plan/51` §5, API level 78): its menu on the line in the chat, and
//! everything about it on a page of its own over the chat. The page asks for itself again when
//! something about it changed, and only while it is open.

use std::collections::HashSet;

use crossterm::event::KeyCode;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use zerohead_core::{
    BotAsk, BotEntry, BotEntryKind, Event, HandoffReply, HandoffState, HandoffView, InboxItem,
    RunId, TaskKind,
};

use super::asked_words::{
    above_words, asked_line, group_note, group_words, returned_words, stop_words,
};
use super::forms::{Act, Item, Over, item};
use super::render::{strong, tone_mark, tone_style, wrap_all};
use super::words::{self, Tone};
use super::{Ask, Chats, Facts, Outside, Step};
use crate::handoffs::{Reading, exact_rows};
use crate::memory_ui::{
    bold, clean, muted_line, muted_style, paint, render_markdown, text_line, wrap_plain,
};
use crate::theme::Palette;

/// Rows of one press of an arrow key.
const SCROLL_ROWS: usize = 3;

/// One hand-off, opened.
#[derive(Debug, Clone)]
pub(super) struct Page {
    pub id: String,
    pub view: Option<HandoffView>,
    trouble: Option<String>,
    asking: bool,
    /// Something changed while it was asked for, or while another screen was open.
    again: bool,
    /// Runs whose steps were asked for.
    logs: HashSet<RunId>,
    /// The steps are shown although there is a result.
    steps: bool,
    reading: Reading,
}

impl Page {
    fn new(id: String) -> Self {
        Self {
            id,
            view: None,
            trouble: None,
            asking: false,
            again: false,
            logs: HashSet::new(),
            steps: false,
            reading: Reading::default(),
        }
    }

    fn ask(&mut self) -> Ask {
        self.asking = true;
        self.again = false;
        Ask::Handoff {
            id: self.id.clone(),
            stop: false,
        }
    }

    /// Whether this can be about it. Without the whole of it, anything can.
    fn is_about(&self, event: &Event) -> bool {
        let task = match event {
            Event::RunStarted { run } | Event::RunUpdated { run } | Event::RunFinished { run } => {
                run.task_id.as_ref()
            }
            Event::TaskUpdated { task } => Some(&task.id),
            Event::BotChatChanged { agent_id, .. } => {
                return self.view.as_ref().is_none_or(|view| {
                    [&view.handoff]
                        .into_iter()
                        .chain(&view.asked)
                        .any(|ask| &ask.asked_by == agent_id || &ask.bot == agent_id)
                });
            }
            Event::ApprovalRequested { .. }
            | Event::ApprovalDecided { .. }
            | Event::InboxUpdated { .. } => return true,
            _ => return false,
        };
        let Some(view) = &self.view else {
            return true;
        };
        task.is_some_and(|task| {
            [&view.handoff]
                .into_iter()
                .chain(&view.asked)
                .any(|ask| ask.task.as_ref().is_some_and(|known| &known.id == task))
        })
    }
}

/// It waits for something the owner says or does in a dialog.
fn needs_answer(ask: &BotAsk) -> bool {
    matches!(
        ask.state,
        HandoffState::Asking | HandoffState::Needs | HandoffState::Review
    )
}

impl Chats {
    pub(super) fn open_asked(&mut self, id: &str) -> Vec<Ask> {
        self.writing = false;
        self.said = None;
        self.trouble = None;
        // Back to one that is open under this one, and never the same twice.
        if let Some(at) = self.asked.iter().position(|page| page.id == id) {
            self.asked.truncate(at + 1);
            return self.ask_page_if_stale();
        }
        let mut page = Page::new(id.to_owned());
        let ask = page.ask();
        self.asked.push(page);
        vec![ask]
    }

    /// The page on the screen once more, when something changed while it was not looked at.
    pub(super) fn ask_page_if_stale(&mut self) -> Vec<Ask> {
        self.asked
            .last_mut()
            .filter(|page| page.again && !page.asking)
            .map(Page::ask)
            .into_iter()
            .collect()
    }

    /// Whatever was on its way is lost, and what is there may be old.
    pub(super) fn lost_pages(&mut self) {
        for page in &mut self.asked {
            page.asking = false;
            page.again = true;
        }
    }

    pub(crate) fn hear_asked(&mut self, event: &Event, shown: bool) -> Vec<Ask> {
        for page in &mut self.asked {
            page.again |= page.is_about(event);
        }
        if shown {
            self.ask_page_if_stale()
        } else {
            Vec::new()
        }
    }

    /// What is known of it here: on a page, or on a line of the chat.
    fn find_ask(&self, id: &str) -> Option<BotAsk> {
        self.asked
            .iter()
            .rev()
            .filter_map(|page| page.view.as_ref())
            .flat_map(|view| [&view.handoff].into_iter().chain(&view.asked))
            .chain(
                self.open
                    .iter()
                    .flat_map(|open| &open.entries)
                    .filter_map(|entry| entry.handoff.as_deref()),
            )
            .find(|ask| ask.id == id)
            .cloned()
    }

    fn view_of(&self, id: &str) -> Option<&HandoffView> {
        self.asked
            .iter()
            .filter(|page| page.id == id)
            .find_map(|page| page.view.as_ref())
    }

    /// What it became, on every line and page that shows it.
    pub(super) fn put_ask(&mut self, ask: &BotAsk) {
        for page in &mut self.asked {
            if let Some(view) = &mut page.view {
                for known in [&mut view.handoff].into_iter().chain(&mut view.asked) {
                    if known.id == ask.id {
                        *known = ask.clone();
                    }
                }
            }
            page.again = true;
        }
        for entry in self.open.iter_mut().flat_map(|open| &mut open.entries) {
            if let Some(known) = entry.handoff.as_mut().filter(|known| known.id == ask.id) {
                **known = ask.clone();
            }
        }
    }

    pub(super) fn page_came(&mut self, id: &str, view: HandoffView, facts: &Facts<'_>) -> Step {
        let Some(page) = self.asked.iter_mut().find(|page| page.id == id) else {
            return Step::default();
        };
        page.asking = false;
        page.trouble = None;
        let mut runs = Vec::new();
        for run in &view.runs {
            // One that is going writes on by itself, after what is loaded here.
            if page.logs.insert(run.id.clone()) {
                runs.push(run.id.clone());
            }
        }
        page.view = Some(view);
        let mut step = Step::asks(self.ask_page_if_stale());
        if !runs.is_empty() && facts.connected {
            step.outside = Some(Outside::Logs(runs));
        }
        step
    }

    pub(super) fn page_failed(&mut self, id: &str, words: String) {
        if let Some(page) = self.asked.iter_mut().find(|page| page.id == id) {
            page.asking = false;
            page.trouble = Some(words);
        }
    }

    /// "Stop Bo's work?", with everything that stops together with it.
    pub(super) fn ask_to_stop(&mut self, id: &str, view: Option<&HandoffView>, facts: &Facts<'_>) {
        let known = view.or_else(|| self.view_of(id));
        let Some(ask) = known
            .map(|view| view.handoff.clone())
            .or_else(|| self.find_ask(id))
        else {
            return;
        };
        if ask.state.is_over() {
            self.said = Some("It has ended already.".into());
            return;
        }
        let names = |id: &_| facts.name(id);
        let over = Over::confirm(
            Ask::StopAsk(ask.id.clone()),
            format!("Stop {}’s work?", facts.name(&ask.bot)),
            stop_words(&ask, known, &names),
            "Stop the work",
            "Stopping…",
        );
        self.over = Some(over);
    }

    /// The dialog, the form or the task where he answers it.
    fn answer_ask(&mut self, ask: &BotAsk) -> Step {
        if ask.state == HandoffState::Asking {
            return ask
                .approval_id
                .clone()
                .map_or_else(Step::default, |id| self.small(Ask::Approval(id)));
        }
        let Some(need) = &ask.needs else {
            return ask.task.as_ref().map_or_else(Step::default, |task| {
                Step::go(Outside::Task(task.id.clone()))
            });
        };
        if let Some(id) = &need.approval_id {
            return self.small(Ask::Approval(id.clone()));
        }
        if words::is_question(need.kind) {
            return self.small(Ask::Need {
                item: need.item_id.clone(),
                bot: ask.bot.clone(),
            });
        }
        need.task_id
            .clone()
            .or_else(|| ask.task.as_ref().map(|task| task.id.clone()))
            .map_or_else(Step::default, |task| Step::go(Outside::Task(task)))
    }

    /// The question of a bot, as it stands in the Inbox.
    pub(super) fn need_came(&mut self, item: Option<&InboxItem>, bot: &str) {
        let Some(item) = item.filter(|item| item.done_at.is_none()) else {
            self.said = Some("This was answered already.".into());
            return;
        };
        let Some(task) = self.active_task().cloned() else {
            return;
        };
        if self.is_capturing_text() {
            return;
        }
        let mut over = Over::answer(task, item);
        if let Over::Form(form) = &mut over {
            form.title = format!("Answer {bot}");
        }
        self.over = Some(over);
    }

    fn fix_ask(&mut self, ask: &BotAsk, facts: &Facts<'_>) -> Step {
        let names = |id: &_| facts.name(id);
        let Some(fix) = asked_line(ask, &names, facts.clock, false).fix else {
            return Step::default();
        };
        let task = ask
            .task
            .as_ref()
            .map(|task| task.id.clone())
            .or_else(|| self.active_task().cloned());
        let Some(task) = task else {
            return Step::default();
        };
        self.press_fix(fix, &ask.bot, task, ask.wait.as_ref())
    }

    /// What can be done with it, from its line or from its page.
    fn ask_items(&self, ask: &BotAsk, on_page: bool, facts: &Facts<'_>) -> Vec<Item> {
        let names = |id: &_| facts.name(id);
        let line = asked_line(ask, &names, facts.clock, false);
        let mut items = Vec::new();
        if needs_answer(ask) {
            let label = if ask.state == HandoffState::Asking {
                "Read the question and answer it".to_owned()
            } else {
                format!("Answer {}…", facts.name(&ask.bot))
            };
            items.push(item('q', label, Act::AnswerAsk(ask.id.clone())));
        }
        if let Some(fix) = &line.fix {
            items.push(item('c', fix.label(), Act::FixAsk(ask.id.clone())));
        }
        if !on_page {
            items.push(item(
                'o',
                "Open it · what was sent and what came back",
                Act::OpenAsk(ask.id.clone()),
            ));
        }
        if line.stop {
            items.push(item(
                'x',
                "Stop the work…",
                Act::Do(Box::new(Ask::Handoff {
                    id: ask.id.clone(),
                    stop: true,
                })),
            ));
        }
        if let Some(task) = &ask.task {
            items.push(item(
                'O',
                format!("Open task {}", task.number),
                Act::Outside(Box::new(Outside::Task(task.id.clone()))),
            ));
        }
        items
    }

    pub(super) fn ask_menu(&self, ask: &BotAsk, facts: &Facts<'_>) -> Over {
        Over::menu(
            format!("{}: {}", facts.name(&ask.bot), clean(&ask.what)),
            self.ask_items(ask, false, facts),
        )
    }

    /// Enter on its line: the page once it is over, and before that what can be done.
    pub(super) fn enter_ask(&mut self, ask: &BotAsk, facts: &Facts<'_>) -> Step {
        if ask.state.is_over() && !ask.result_held {
            return Step::asks(self.open_asked(&ask.id));
        }
        self.over = Some(self.ask_menu(ask, facts));
        Step::default()
    }

    pub(super) fn act_on_ask(&mut self, act: Act, facts: &Facts<'_>) -> Step {
        match act {
            Act::OpenAsk(id) => Step::asks(self.open_asked(&id)),
            Act::AnswerAsk(id) => match self.find_ask(&id) {
                Some(ask) => self.answer_ask(&ask),
                None => Step::default(),
            },
            Act::FixAsk(id) => match self.find_ask(&id) {
                Some(ask) => self.fix_ask(&ask, facts),
                None => Step::default(),
            },
            _ => Step::default(),
        }
    }

    /// The menu of the page: the same, and the way to who asked and to whom it asked in turn.
    fn page_items(&self, view: &HandoffView, facts: &Facts<'_>) -> Vec<Item> {
        let names = |id: &_| facts.name(id);
        let mut items = self.ask_items(&view.handoff, true, facts);
        let mut key = 0;
        let mut next = || {
            key += 1;
            char::from_digit(key, 10).unwrap_or('·')
        };
        for ask in &view.asked {
            items.push(item(
                next(),
                format!("Open: {} asked {}", names(&ask.asked_by), names(&ask.bot)),
                Act::OpenAsk(ask.id.clone()),
            ));
        }
        for step in &view.above {
            let act = if let Some(id) = &step.handoff_id {
                Act::OpenAsk(id.clone())
            } else if let Some(task) = &step.task {
                if task.kind == TaskKind::Chat {
                    Act::OpenThread(step.bot.clone(), task.id.clone())
                } else {
                    Act::Outside(Box::new(Outside::Task(task.id.clone())))
                }
            } else {
                continue;
            };
            items.push(item(
                next(),
                format!("Open: {}", above_words(step, &names)),
                act,
            ));
        }
        items
    }

    pub(super) fn page_key(&mut self, code: KeyCode, facts: &Facts<'_>) -> Option<Step> {
        let page = self.asked.last_mut()?;
        match code {
            KeyCode::Esc | KeyCode::Backspace => {
                self.asked.pop();
                self.said = None;
                self.trouble = None;
                return Some(Step::asks(self.ask_page_if_stale()));
            }
            KeyCode::Down | KeyCode::Char('j') => page.reading.go(SCROLL_ROWS, true),
            KeyCode::Up | KeyCode::Char('k') => page.reading.go(SCROLL_ROWS, false),
            KeyCode::PageDown | KeyCode::PageUp => {
                page.reading.key(code);
            }
            KeyCode::Char('G') | KeyCode::End => page.reading.go(usize::MAX, true),
            KeyCode::Char('g') | KeyCode::Home => page.reading.go(usize::MAX, false),
            KeyCode::Char('s') => page.steps = !page.steps,
            KeyCode::Enter | KeyCode::Char('a' | 'o' | 'x') => {
                let Some(view) = page.view.clone() else {
                    return Some(Step::default());
                };
                let ask = &view.handoff;
                return Some(match code {
                    KeyCode::Enter if needs_answer(ask) => self.answer_ask(ask),
                    KeyCode::Char('o') => self.fix_ask(ask, facts),
                    KeyCode::Char('x') => {
                        // It is here in whole, so nothing has to be asked for first.
                        self.ask_to_stop(&ask.id, Some(&view), facts);
                        Step::default()
                    }
                    _ => {
                        let items = self.page_items(&view, facts);
                        if !items.is_empty() {
                            self.over = Some(Over::menu(clean(&ask.what), items));
                        }
                        Step::default()
                    }
                });
            }
            // Keys of the chat under it do nothing here, and lead nowhere else either.
            KeyCode::Char(
                'b' | 'c' | 'd' | 'e' | 'h' | 'n' | 'p' | 't' | 'u' | 'v' | 'y' | 'M' | 'R' | 'T'
                | '.' | '*',
            ) => {}
            _ => return None,
        }
        Some(Step::default())
    }

    pub(super) fn page_keybar(&self, facts: &Facts<'_>) -> Option<String> {
        let page = self.asked.last()?;
        let mut keys = vec!["↑↓ Read".to_owned()];
        if let Some(view) = &page.view {
            let names = |id: &_| facts.name(id);
            let line = asked_line(&view.handoff, &names, facts.clock, false);
            if needs_answer(&view.handoff) {
                keys.insert(0, "Enter Answer".into());
            }
            if let Some(fix) = &line.fix {
                keys.insert(0, format!("o {}", fix.label()));
            }
            if line.stop {
                keys.push("x Stop".into());
            }
            keys.push("a More".into());
        }
        keys.push("Esc Back".into());
        Some(keys.join("  "))
    }

    /// Requests that a line of this chat shows with its own way to answer.
    pub(super) fn is_on_a_line(&self, ask: &InboxItem) -> bool {
        self.open
            .iter()
            .flat_map(|open| &open.entries)
            .filter_map(|entry| entry.handoff.as_deref())
            .any(|line| match line.state {
                HandoffState::Asking => {
                    line.approval_id.is_some() && line.approval_id == ask.approval_id
                }
                _ => line
                    .needs
                    .as_ref()
                    .is_some_and(|need| need.item_id == ask.id),
            })
    }
}

/// The computer writes the question whether one bot may ask another as a request of its own, right
/// before the line that it was asked. That line says it already.
pub(super) fn is_question_of_a_line(entries: &[BotEntry], entry: &BotEntry) -> bool {
    if entry.kind != BotEntryKind::Request {
        return false;
    }
    // The ID without its try.
    let name = |id: &str| id.split(':').next().unwrap_or(id).to_owned();
    let asked = entry
        .approval
        .as_ref()
        .and_then(|approval| approval.ask.as_ref())
        .map(|ask| name(&ask.handoff_id));
    entries
        .iter()
        .filter_map(|entry| entry.handoff.as_deref())
        .any(|line| match &asked {
            Some(asked) => *asked == name(&line.id),
            None => entry.approval_id.is_some() && line.approval_id == entry.approval_id,
        })
}

/// The place of an entry on the screen: for a question that is not drawn, the line after it.
pub(super) fn drawn_seq(entries: &[BotEntry], seq: i64) -> i64 {
    let hidden = entries
        .iter()
        .find(|entry| entry.seq == seq)
        .is_some_and(|entry| is_question_of_a_line(entries, entry));
    if hidden { seq + 1 } else { seq }
}

/// "Ada asked Bo: …" with how it stands.
pub(super) fn line_rows(
    ask: &BotAsk,
    at: &str,
    facts: &Facts<'_>,
    palette: &Palette,
) -> Vec<Line<'static>> {
    let names = |id: &_| facts.name(id);
    let line = asked_line(ask, &names, facts.clock, true);
    let mut rows = vec![
        Line::from(vec![
            Span::styled(facts.name(&ask.asked_by), strong(palette)),
            Span::raw(format!(" {} ", line.verb)),
            Span::styled(facts.name(&ask.bot), strong(palette)),
            Span::raw(format!(": {}", clean(&ask.what))),
            Span::styled(format!(" · {at}"), muted_style(palette)),
        ]),
        Line::from(vec![
            tone_mark(line.tone, palette),
            Span::styled(line.words, tone_style(line.tone, palette)),
        ]),
    ];
    rows.extend(line.more.map(|more| muted_line(more, palette)));
    if line.live && line.tone == Tone::Needs || line.fix.is_some() {
        rows.push(muted_line("Enter shows what you can do.", palette));
    }
    rows
}

/// "Bo finished" over what came back.
pub(super) fn returned_row(ask: &BotAsk, who: &str, at: &str, palette: &Palette) -> Line<'static> {
    let mut more = format!(" · {at}");
    if let Some(cost) = words::cost_words(Some(ask.cost_e7), ask.unpriced, ask.estimated) {
        more.push_str(&format!(" · {cost}"));
    }
    Line::from(vec![
        Span::styled(returned_words(ask, who), strong(palette)),
        Span::styled(more, muted_style(palette)),
    ])
}

/// The lines over and under what was asked in one reply, for more bots than one.
pub(super) fn group_rows(
    asks: &[&BotAsk],
    facts: &Facts<'_>,
    palette: &Palette,
) -> (Line<'static>, Option<Line<'static>>) {
    let names = |id: &_| facts.name(id);
    (
        muted_line(group_words(asks, &names, facts.clock), palette),
        group_note(asks, &names).map(|note| muted_line(note, palette)),
    )
}

/// The page, in place of the messages.
pub(super) fn draw_page(
    frame: &mut Frame,
    area: Rect,
    chats: &Chats,
    page: &Page,
    facts: &Facts<'_>,
    palette: &Palette,
) {
    let width = usize::from(area.width);
    let mut foot = Vec::new();
    if !facts.connected {
        foot.push("Not connected. This may be out of date. r connects again.".to_owned());
    }
    foot.extend(chats.trouble.clone());
    foot.extend(chats.said.clone());
    // What was shown stays when it could not be asked for again.
    if page.view.is_some() {
        foot.extend(page.trouble.clone());
    }
    let foot: Vec<Line<'static>> = foot
        .iter()
        .flat_map(|words| wrap_plain(words, width))
        .map(|row| text_line(row, palette))
        .collect();
    let foot_rows = u16::try_from(foot.len())
        .unwrap_or(u16::MAX)
        .min(area.height.saturating_sub(1));
    let text = Rect::new(area.x, area.y, area.width, area.height - foot_rows);
    let lines = match (&page.view, &page.trouble) {
        (Some(view), _) => page_lines(page, view, facts, width, palette),
        (None, Some(trouble)) => wrap_all(
            vec![
                text_line("This work could not be loaded.", palette),
                muted_line(clean(trouble), palette),
                muted_line("r tries again.", palette),
            ],
            width,
        ),
        (None, None) => vec![muted_line("Loading…", palette)],
    };
    let shown = page.reading.window(lines, text.height);
    paint(frame, text, shown, 0, palette);
    paint(
        frame,
        Rect::new(area.x, area.y + text.height, area.width, foot_rows),
        foot,
        0,
        palette,
    );
}

fn page_lines(
    page: &Page,
    view: &HandoffView,
    facts: &Facts<'_>,
    width: usize,
    palette: &Palette,
) -> Vec<Line<'static>> {
    let names = |id: &_| facts.name(id);
    let ask = &view.handoff;
    let (asker, bot) = (facts.name(&ask.asked_by), facts.name(&ask.bot));
    let line = asked_line(ask, &names, facts.clock, false);
    let sent = !matches!(ask.state, HandoffState::Asking | HandoffState::Refused);
    let mut lines = vec![
        bold(
            &format!("{asker} {} {bot}: {}", line.verb, clean(&ask.what)),
            palette,
        ),
        Line::from(vec![
            tone_mark(line.tone, palette),
            Span::styled(line.words.clone(), tone_style(line.tone, palette)),
        ]),
    ];
    let mut known = Vec::new();
    match words::cost_words(Some(ask.cost_e7), ask.unpriced, ask.estimated) {
        Some(cost) if line.live && ask.cost_e7 > 0 => known.push(format!("{cost} so far")),
        // What it will cost is no question yet.
        Some(cost) if !line.live => known.push(cost),
        _ => {}
    }
    if let Some(task) = &ask.task {
        known.push(format!("Task {}", task.number));
    }
    if !known.is_empty() {
        lines.push(muted_line(known.join(" · "), palette));
    }
    lines.extend(line.more.map(|more| muted_line(more, palette)));
    if needs_answer(ask) {
        lines.push(text_line("Enter answers it.", palette));
    }
    if let Some(fix) = &line.fix {
        lines.push(text_line(format!("o: {}.", fix.label()), palette));
    }
    let section = |lines: &mut Vec<Line<'static>>, title: String| {
        lines.push(Line::default());
        lines.push(bold(&title, palette));
    };

    section(
        &mut lines,
        format!(
            "What {asker} {}",
            if sent { "sent" } else { "wants to send" }
        ),
    );
    let exact = |lines: &mut Vec<Line<'static>>, text: &str| {
        lines.extend(
            exact_rows(text, width.saturating_sub(2))
                .into_iter()
                .map(|row| text_line(format!("│ {row}"), palette)),
        );
    };
    exact(&mut lines, &view.brief);
    if let Some(done_when) = view.done_when.as_deref().filter(|text| !text.is_empty()) {
        lines.push(muted_line("It counts as done when:", palette));
        exact(&mut lines, done_when);
    }
    for file in &view.files {
        for text in
            crate::handoffs::file_words(&file.title, file.caption.as_deref(), file.url.as_deref())
        {
            exact(&mut lines, &text);
        }
    }
    lines.push(muted_line(
        if sent {
            format!(
                "{}. {bot} got {} and nothing else from {asker}.",
                facts.clock.point(ask.sent_at),
                if view.files.is_empty() {
                    "these words"
                } else {
                    "these words and files"
                }
            )
        } else if ask.state == HandoffState::Refused {
            format!("Nothing was sent to {bot}.")
        } else {
            format!("Nothing is sent to {bot} before you say yes.")
        },
        palette,
    ));

    let result = view
        .result
        .as_deref()
        .filter(|text| !text.trim().is_empty());
    if sent {
        section(
            &mut lines,
            format!("What {bot} did{}", if line.live { " so far" } else { "" }),
        );
        let mut steps = Vec::new();
        let mut loading = false;
        for run in &view.runs {
            match facts.run_logs.get(&run.id) {
                Some(log) => steps.extend(crate::what_happened::reply_steps(log, run.adapter)),
                None => loading = true,
            }
        }
        if !steps.is_empty() && !line.live && result.is_some() && !page.steps {
            lines.push(muted_line(
                match steps.len() {
                    1 => "s shows the step.".into(),
                    more => format!("s shows the {more} steps."),
                },
                palette,
            ));
        } else {
            lines.extend(
                steps
                    .iter()
                    .map(|step| muted_line(format!("  • {}", clean(step)), palette)),
            );
            if loading {
                lines.push(muted_line("Loading what it did…", palette));
            } else if steps.is_empty() {
                lines.push(muted_line("Nothing yet.", palette));
            }
        }
    }

    if !view.asked.is_empty() {
        section(&mut lines, format!("Whom {bot} asked"));
        for one in &view.asked {
            lines.extend(line_rows(
                one,
                &facts.clock.point(one.sent_at),
                facts,
                palette,
            ));
        }
    }

    if let Some(result) = result {
        section(
            &mut lines,
            if ask.reply == HandoffReply::Advice {
                format!("{bot}’s advice")
            } else {
                "Result".into()
            },
        );
        lines.extend(render_markdown(result, palette));
    } else if ask.state == HandoffState::Done {
        section(&mut lines, "Result".into());
        lines.push(muted_line(
            if ask.reply == HandoffReply::None {
                format!("{asker} wanted no answer.")
            } else {
                format!("{bot} wrote no result.")
            },
            palette,
        ));
    }

    if !view.above.is_empty() {
        section(&mut lines, "Who asked whom".into());
        for step in &view.above {
            lines.push(text_line(
                format!("  • {}", above_words(step, &names)),
                palette,
            ));
        }
        lines.push(text_line(
            format!("  • {asker} {} {bot}", line.verb),
            palette,
        ));
        lines.push(muted_line("a leads to each of them.", palette));
    }
    wrap_all(lines, width)
}
