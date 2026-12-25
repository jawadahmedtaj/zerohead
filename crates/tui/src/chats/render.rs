//! Drawing Chats. Every line of a conversation is wrapped here and not by the widget, so the keys
//! know on which row each entry is, and what comes in above or below never moves the one being
//! read.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Clear;
use zerohead_core::{
    AttachmentKind, BotEntry, BotEntryKind, BotRow, BotSummary, BotThread, InboxItemId, RunId,
    RunStatus, SummaryState,
};

use super::forms::{Form, Kind, Menu, Over, Stop};
use super::words::{self, Start, Tone};
use super::{Archived, Chats, Draft, Facts, Open, Out, OutState, RowId};
use crate::memory_ui::{
    amber_style, bold, button, centered, clean, editor_rows, field_label, fit, fit_spans, inset,
    muted_line, muted_style, paint, paint_on, picker_value, popup_block, render_markdown,
    secondary_style, text_line, text_style, wrap_plain,
};
use crate::state::AppState;
use crate::theme::Palette;

/// From this width on the list stays beside the conversation.
pub(super) const BESIDE: u16 = 104;
const LIST_WIDTH: u16 = 36;
/// Longer lines are hard to read.
const WORDS_WIDTH: u16 = 92;
/// The message box grows up to this.
const BOX_ROWS: usize = 6;

/// A block of a conversation.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum ItemId {
    Older,
    /// What a thread starts from.
    Start,
    Entry(i64),
    /// An open question that no entry shows.
    Ask(InboxItemId),
    /// The reply being written.
    Live,
    /// A message on its way, by its key.
    Out(String),
    Newer,
}

impl ItemId {
    pub fn can_be_chosen(&self) -> bool {
        !matches!(self, Self::Older | Self::Newer)
    }
}

/// Where a block was drawn, in rows from the start of what is loaded.
#[derive(Debug, Clone)]
pub(crate) struct Placed {
    pub id: ItemId,
    pub start: usize,
    /// Rows before its words: the space, the day and the "New" line.
    pub lead: usize,
    pub rows: usize,
}

/// What was drawn last. The keys go by it.
#[derive(Debug, Clone, Default)]
pub(crate) struct Laid {
    /// The last entry whose end was on the screen while nothing covered it.
    pub read_through: i64,
    pub log_asked: Option<RunId>,
    pub blocks: Vec<Placed>,
    pub top: usize,
    pub height: usize,
    pub total: usize,
    /// Wrapped words of entries, by what they were made from.
    bodies: HashMap<i64, (u64, Vec<Line<'static>>)>,
}

struct Block {
    id: ItemId,
    seq: Option<i64>,
    lead: Vec<Line<'static>>,
    lines: Vec<Line<'static>>,
}

/// Cuts a styled line into rows of at most `width` cells, at spaces where it can. Later rows start
/// under the words of the first one.
pub(super) fn wrap(line: &Line<'static>, width: usize) -> Vec<Line<'static>> {
    let width = width.max(2);
    if line.width() <= width {
        return vec![line.clone()];
    }
    let cells: Vec<(String, Style, usize)> = line
        .styled_graphemes(Style::default())
        .map(|cell| {
            (
                cell.symbol.to_owned(),
                cell.style,
                Span::raw(cell.symbol).width(),
            )
        })
        .collect();
    let hang = cells
        .iter()
        .take_while(|(symbol, ..)| matches!(symbol.as_str(), " " | "•" | "│"))
        .count();
    let hang = if hang > width / 2 { 0 } else { hang };
    let mut rows = Vec::new();
    let mut at = 0;
    while at < cells.len() {
        let indent = if rows.is_empty() { 0 } else { hang };
        let mut used = indent;
        let mut end = at;
        let mut space = None;
        while end < cells.len() && used + cells[end].2 <= width {
            used += cells[end].2;
            if cells[end].0 == " " && end >= at + if rows.is_empty() { hang } else { 0 } {
                space = Some(end);
            }
            end += 1;
        }
        let mut next = end;
        if end < cells.len() && cells[end].0 != " " {
            if let Some(space) = space {
                end = space;
                next = space + 1;
            }
        } else if end < cells.len() {
            next = end + 1;
        }
        // One cell wider than the row still has to go somewhere.
        if next == at {
            next = at + 1;
            end = next;
        }
        let mut spans: Vec<Span<'static>> = Vec::new();
        if indent > 0 {
            // A quote keeps its line on every row.
            let mark = cells[..hang]
                .iter()
                .map(|(symbol, ..)| if symbol == "│" { "│" } else { " " })
                .collect::<String>();
            spans.push(Span::styled(mark, cells[0].1));
        }
        for (symbol, style, _) in &cells[at..end] {
            match spans.last_mut() {
                Some(last) if last.style == *style && (indent == 0 || !last.content.is_empty()) => {
                    last.content.to_mut().push_str(symbol);
                }
                _ => spans.push(Span::styled(symbol.clone(), *style)),
            }
        }
        rows.push(Line::from(spans));
        at = next;
    }
    rows
}

pub(super) fn wrap_all(lines: Vec<Line<'static>>, width: usize) -> Vec<Line<'static>> {
    lines.iter().flat_map(|line| wrap(line, width)).collect()
}

pub(super) fn tone_style(tone: Tone, palette: &Palette) -> Style {
    match tone {
        Tone::Needs => amber_style(palette),
        Tone::Done if !palette.is_plain => Style::default().fg(palette.done),
        // Water is never the colour of words.
        Tone::Working => secondary_style(palette),
        Tone::Done | Tone::Still => muted_style(palette),
    }
}

/// The mark in front of a line. Its shape says it too, for a terminal without colour.
pub(super) fn tone_mark(tone: Tone, palette: &Palette) -> Span<'static> {
    match tone {
        Tone::Needs => Span::styled("▲ ", amber_style(palette)),
        Tone::Working if palette.is_plain => {
            Span::styled("● ", Style::default().add_modifier(Modifier::BOLD))
        }
        Tone::Working => Span::styled("● ", Style::default().fg(palette.water)),
        Tone::Done => Span::styled("✓ ", tone_style(tone, palette)),
        Tone::Still => Span::raw("  "),
    }
}

pub(super) fn strong(palette: &Palette) -> Style {
    text_style(palette).add_modifier(Modifier::BOLD)
}

fn chosen_style(palette: &Palette) -> Style {
    if palette.is_plain {
        Style::default().add_modifier(Modifier::REVERSED)
    } else {
        Style::default().bg(palette.current_bg)
    }
}

/// `left` and `right` on one row, with the right part whole.
fn ends(left: Vec<Span<'static>>, right: Vec<Span<'static>>, width: usize) -> Line<'static> {
    let right_width: usize = right.iter().map(Span::width).sum();
    let room = width.saturating_sub(right_width + usize::from(right_width > 0));
    let mut line = fit_spans(left, room);
    let gap = width.saturating_sub(line.width() + right_width);
    line.spans.push(Span::raw(" ".repeat(gap)));
    line.spans.extend(right);
    line
}

pub fn keybar(app: &AppState) -> String {
    let chats = &app.chats;
    if app.ui_blocks_overlay.open {
        return crate::ui_blocks::overlay_keybar(&app.ui_blocks_overlay).into();
    }
    if app.attachments_overlay.open {
        return "j/k Move  o Open  Esc Close".into();
    }
    match &chats.over {
        Some(Over::Menu(_)) => return "↑↓ Move  Enter Choose  Esc Close".into(),
        Some(Over::Form(form)) => {
            let lines = form
                .fields
                .get(form.focus)
                .is_some_and(|field| matches!(field.kind, Kind::Lines));
            let pick = form
                .fields
                .get(form.focus)
                .is_some_and(|field| matches!(field.kind, Kind::Pick { .. }));
            return if lines {
                "Enter New line  Tab Next  Esc Close"
            } else if pick {
                "←→ Choose  Type to find  Tab Next  Esc Close"
            } else {
                "Tab Next  Enter Press  Esc Close"
            }
            .into();
        }
        Some(_) => return "←→ Choose  Enter Press  Esc Go back".into(),
        None => {}
    }
    if chats.writing {
        return "Enter Send  Ctrl-J New line  / Commands  Esc Stop writing".into();
    }
    if chats.archived.is_some() && chats.open.is_none() {
        return "↑↓ Move  Enter Read  u Restore  D Delete  Esc Back".into();
    }
    if let Some(open) = &chats.open {
        return open_keybar(chats, open, app);
    }
    if chats.find.as_ref().is_some_and(|find| find.typing) {
        return "Enter Search all messages  ↓ To the list  Esc Close".into();
    }
    "↑↓ Move  Enter Open  / Find  n New thread  . More  r Refresh".into()
}

fn open_keybar(chats: &Chats, open: &Open, app: &AppState) -> String {
    let facts = app.chat_facts(0);
    if let Some(keys) = chats.page_keybar(&facts) {
        return keys;
    }
    let mut keys = Vec::new();
    if open.gone.is_some() {
        return "Esc Back".into();
    }
    if let Some(fix) = chats.status(&facts).and_then(|status| status.fix) {
        keys.push(format!("o {}", fix.label()));
    }
    if !chats.is_closed() {
        keys.push("c Write".into());
    }
    match chats.chosen_item() {
        Some(ItemId::Out(key)) => {
            if chats
                .out
                .iter()
                .any(|out| out.key == key && matches!(out.state, OutState::Failed(_)))
            {
                keys.push("y Send again  e Edit".into());
            }
        }
        Some(ItemId::Ask(_)) => keys.push("Enter Answer".into()),
        Some(ItemId::Entry(seq)) => {
            if let Some(entry) = open.entry(seq) {
                if entry.more && !open.whole.contains_key(&seq) {
                    keys.push("e All of it".into());
                } else if facts.handoffs()
                    && let Some(ask) = &entry.handoff
                {
                    keys.push(
                        if ask.state.is_over() && !ask.result_held {
                            "Enter Open"
                        } else {
                            "Enter Choices"
                        }
                        .into(),
                    );
                } else if facts.work() && !entry.work.is_empty() {
                    keys.push("Enter Work".into());
                } else if let Some(words) = enter_words(entry) {
                    keys.push(format!("Enter {words}"));
                }
            }
        }
        Some(ItemId::Start) => keys.push("e Read".into()),
        _ => {}
    }
    if chats.retry_seq().is_some() || chats.failed_summary().is_some() {
        keys.push("y Try again".into());
    }
    if open.chat.as_ref().is_some_and(|chat| chat.reply.is_some()) {
        keys.push("x Stop".into());
    }
    keys.push("a More".into());
    if open.has_before {
        keys.push("p Older".into());
    }
    keys.push("t Thread".into());
    if open.chat.as_ref().is_some_and(|chat| !chat.is_main) {
        keys.push("b Bring over  h Main chat".into());
    }
    keys.push("Esc Back".into());
    keys.join("  ")
}

/// What Enter does on an entry.
fn enter_words(entry: &BotEntry) -> Option<&'static str> {
    if entry.approval_id.is_some() {
        let open = entry
            .approval
            .as_ref()
            .is_none_or(|approval| words::approval_closed(approval).is_none());
        return open.then_some("Decide");
    }
    if entry.card.is_some() {
        return Some("Card");
    }
    if entry.source.is_some() && !matches!(entry.kind, BotEntryKind::Owner | BotEntryKind::Reply) {
        return Some("Open that chat");
    }
    if entry
        .task
        .as_ref()
        .is_some_and(|task| task.kind != zerohead_core::TaskKind::Chat)
    {
        return Some("Open the task");
    }
    if !entry.attachments.is_empty() {
        return Some("Files");
    }
    (entry.kind == BotEntryKind::Summary && entry.text.is_some()).then_some("Read")
}

pub fn render(frame: &mut Frame, area: Rect, app: &AppState, now_ms: i64, palette: &Palette) {
    let chats = &app.chats;
    let facts = app.chat_facts(now_ms);
    // What lies over the conversation hides it, so nothing counts as read meanwhile.
    let covered = chats.over.is_some()
        || app.dialog.is_some()
        || app.more_open
        || app.help_open
        || app.company_picker_open
        || app.new_company_open
        || app.computers.picker.is_some()
        || app.ui_blocks_overlay.open
        || app.attachments_overlay.open
        || app.slash.pending_confirm.is_some()
        || !facts.connected;
    if area.width >= BESIDE - 12 && chats.open.is_some() {
        let list = Rect::new(area.x, area.y, LIST_WIDTH, area.height);
        draw_list(frame, list, chats, &facts, palette, false);
        let rest = area.width - LIST_WIDTH - 3;
        for row in 0..area.height {
            let line = Rect::new(area.x + LIST_WIDTH + 1, area.y + row, 1, 1);
            paint(
                frame,
                line,
                vec![Line::styled("│", muted_style(palette))],
                0,
                palette,
            );
        }
        let chat = Rect::new(area.x + LIST_WIDTH + 3, area.y, rest, area.height);
        draw_chat(frame, chat, app, &facts, covered, palette);
    } else if chats.open.is_some() {
        draw_chat(frame, area, app, &facts, covered, palette);
    } else if let Some(archived) = &chats.archived {
        draw_archive(frame, area, chats, archived, &facts, palette);
    } else {
        let list = Rect::new(area.x, area.y, area.width.min(WORDS_WIDTH), area.height);
        draw_list(frame, list, chats, &facts, palette, true);
    }
    match &chats.over {
        Some(Over::Menu(menu)) => draw_menu(frame, menu, palette),
        Some(Over::Confirm(confirm)) => crate::confirm::render(frame, confirm, palette),
        Some(Over::Stop(stop)) => draw_stop(frame, stop, palette),
        Some(Over::Form(form)) => draw_form(frame, form, palette),
        None => {}
    }
    if app.attachments_overlay.open {
        crate::attachments::draw_overlay(
            frame,
            area,
            &app.attachments_overlay,
            &chats.attachments(),
            app.computers.is_remote(),
            palette,
        );
    }
    if app.ui_blocks_overlay.open {
        crate::ui_blocks::draw_overlay(
            frame,
            area,
            &app.ui_blocks_overlay,
            Some(&app.company_data),
            palette,
        );
    }
}

// ---- The list --------------------------------------------------------------

fn draw_list(
    frame: &mut Frame,
    area: Rect,
    chats: &Chats,
    facts: &Facts<'_>,
    palette: &Palette,
    active: bool,
) {
    let width = usize::from(area.width);
    let mut head = vec![bold("Chats", palette)];
    if !facts.connected {
        head.push(muted_line(
            fit("Not connected. This may be out of date.", width),
            palette,
        ));
    }
    for words in [&chats.said, &chats.trouble].into_iter().flatten() {
        if active {
            head.extend(
                wrap_plain(words, width)
                    .into_iter()
                    .map(|row| text_line(row, palette)),
            );
        }
    }
    if let Some(trouble) = &chats.list_trouble {
        head.extend(
            wrap_plain(trouble, width)
                .into_iter()
                .map(|row| text_line(row, palette)),
        );
    }
    if let Some(find) = &chats.find {
        let mut line = vec![Span::styled("Find: ", muted_style(palette))];
        let shown = clean(&find.text.text);
        // The end of what is typed is what he looks at.
        let mut from = shown.as_str();
        while Span::raw(from).width() + 8 > width.max(9) {
            let mut chars = from.chars();
            chars.next();
            from = chars.as_str();
        }
        line.push(Span::styled(from.to_owned(), strong(palette)));
        if find.typing {
            line.push(Span::styled("▌", text_style(palette)));
        }
        head.push(Line::from(line));
    }
    head.push(Line::default());

    let chosen = chats.chosen_row();
    let mut lines: Vec<Line<'static>> = Vec::new();
    let mut chosen_rows = (0, 1);
    if !chats.ready {
        for row in wrap_plain(
            "Chats could not be prepared on this computer. Your bots and their work are fine. Restart zerohead to try again.",
            width,
        ) {
            lines.push(text_line(row, palette));
        }
    } else if !chats.loaded {
        if chats.list_trouble.is_none() {
            lines.push(muted_line("Loading your bots…", palette));
        }
    } else if chats.bots.is_empty() {
        for row in wrap_plain(
            "No bots yet. An agent you add under Team can be talked to here.",
            width,
        ) {
            lines.push(muted_line(row, palette));
        }
    }
    let rows = chats.rows();
    let mut first_hit = true;
    for (at, row) in rows.iter().enumerate() {
        if matches!(row, RowId::Hit(_)) && std::mem::take(&mut first_hit) {
            if !lines.is_empty() {
                lines.push(Line::default());
            }
            lines.push(muted_line("Messages", palette));
        }
        let start = lines.len();
        let last = !matches!(rows.get(at + 1), Some(RowId::Thread(..) | RowId::More(_)));
        match row {
            RowId::Bot(agent) => {
                if let Some(bot) = chats.bot(agent) {
                    lines.extend(bot_lines(bot, facts, width, palette));
                }
            }
            RowId::Thread(_, task) => {
                if let Some((bot, thread)) = chats.thread(task) {
                    let named = chats
                        .find
                        .as_ref()
                        .is_some_and(|find| !find.text.is_empty());
                    let bot = named.then_some(bot);
                    lines.push(thread_line(thread, bot, last, chats, facts, width, palette));
                }
            }
            RowId::More(agent) => {
                if let Some(bot) = chats.bot(agent) {
                    let hidden = chats.threads_of(bot).1;
                    let words = if chats.unfolded.contains(agent) {
                        "Show fewer".to_owned()
                    } else {
                        words::hidden_words(&hidden)
                    };
                    lines.push(muted_line(fit(&format!("  └ {words}"), width), palette));
                }
            }
            RowId::Hit(at) => {
                if let Some(hit) = chats.find.as_ref().and_then(|find| find.hits.get(*at)) {
                    let mut place = clean(&hit.bot);
                    if let Some(thread) = &hit.thread {
                        place.push_str(&format!(" / {}", clean(thread)));
                    }
                    if hit.archived {
                        place.push_str(" (archived)");
                    }
                    lines.push(ends(
                        vec![Span::styled(place, strong(palette))],
                        vec![Span::styled(facts.clock.when(hit.at), muted_style(palette))],
                        width,
                    ));
                    lines.push(Line::styled(
                        fit(&format!("  {}", one_line(&hit.text)), width),
                        secondary_style(palette),
                    ));
                }
            }
            RowId::MoreHits => lines.push(muted_line("Enter shows more", palette)),
        }
        if Some(row) == chosen.as_ref() {
            chosen_rows = (start, lines.len());
            if active && !chats.find.as_ref().is_some_and(|find| find.typing) {
                mark_chosen(&mut lines[start..], width, palette);
            }
        }
    }
    if let Some(find) = &chats.find {
        let words = if find.busy {
            Some("Looking through your messages…".to_owned())
        } else if let Some(trouble) = &find.trouble {
            Some(clean(trouble))
        } else if find.asked.is_some() && find.hits.is_empty() {
            Some("No message has these words.".into())
        } else if find.asked.is_none() && !find.text.is_empty() {
            Some("Enter searches all messages.".into())
        } else {
            None
        };
        if let Some(words) = words {
            lines.push(Line::default());
            for row in wrap_plain(&words, width) {
                lines.push(muted_line(row, palette));
            }
        }
    }
    let head_rows = u16::try_from(head.len())
        .unwrap_or(u16::MAX)
        .min(area.height);
    let top = Rect::new(area.x, area.y, area.width, head_rows);
    paint(frame, top, head, 0, palette);
    let body = Rect::new(
        area.x,
        area.y + head_rows,
        area.width,
        area.height - head_rows,
    );
    let from = chosen_rows.1.saturating_sub(usize::from(body.height));
    let shown = lines
        .into_iter()
        .skip(from)
        .take(usize::from(body.height))
        .collect();
    paint(frame, body, shown, 0, palette);
}

fn mark_chosen(lines: &mut [Line<'static>], width: usize, palette: &Palette) {
    let style = chosen_style(palette);
    for line in lines {
        let gap = width.saturating_sub(line.width());
        line.spans.push(Span::raw(" ".repeat(gap)));
        *line = std::mem::take(line).patch_style(style);
    }
}

fn one_line(text: &str) -> String {
    clean(&text.split_whitespace().collect::<Vec<_>>().join(" "))
}

fn bot_lines(
    bot: &BotRow,
    facts: &Facts<'_>,
    width: usize,
    palette: &Palette,
) -> [Line<'static>; 2] {
    let mut name = vec![Span::styled(clean(&bot.name), strong(palette))];
    let marks: Vec<&str> = [
        (bot.lead, "lead"),
        (bot.pinned && !bot.lead, "pinned"),
        (bot.muted, "muted"),
    ]
    .into_iter()
    .filter_map(|(on, word)| on.then_some(word))
    .collect();
    if !marks.is_empty() {
        name.push(Span::styled(
            format!("  {}", marks.join(", ")),
            muted_style(palette),
        ));
    }
    let mut right = Vec::new();
    if bot.unread > 0 {
        right.push(Span::styled(
            format!("{} new  ", words::count_words(bot.unread)),
            strong(palette),
        ));
    }
    if let Some(at) = bot.last_at {
        right.push(Span::styled(facts.clock.when(at), muted_style(palette)));
    }
    let tone = words::bot_tone(bot);
    [
        ends(name, right, width),
        fit_spans(
            vec![
                tone_mark(tone, palette),
                Span::styled(
                    one_line(&words::bot_line(bot, facts.clock)),
                    tone_style(tone, palette),
                ),
            ],
            width,
        ),
    ]
}

fn thread_line(
    thread: &BotThread,
    bot: Option<&BotRow>,
    last: bool,
    chats: &Chats,
    facts: &Facts<'_>,
    width: usize,
    palette: &Palette,
) -> Line<'static> {
    let tone = words::thread_tone(thread.state);
    let mut left = match bot {
        Some(bot) => vec![Span::styled(
            format!("{} / ", clean(&bot.name)),
            muted_style(palette),
        )],
        None => vec![Span::styled(
            if last { "  └ " } else { "  ├ " },
            muted_style(palette),
        )],
    };
    left.push(tone_mark(tone, palette));
    let style = if thread.unread > 0 {
        strong(palette)
    } else {
        text_style(palette)
    };
    left.push(Span::styled(one_line(&thread.title), style));
    let word = if chats.draft(&thread.task_id).is_some() {
        "Draft"
    } else {
        words::thread_word(thread.state, thread.unread)
    };
    let mut right = vec![Span::styled(word, tone_style(tone, palette))];
    if width >= 60 {
        right.push(Span::styled(
            format!("  {}", facts.clock.when(thread.last_at)),
            muted_style(palette),
        ));
    }
    ends(left, right, width)
}

fn draw_archive(
    frame: &mut Frame,
    area: Rect,
    chats: &Chats,
    archived: &Archived,
    facts: &Facts<'_>,
    palette: &Palette,
) {
    let width = usize::from(area.width);
    let mut lines = vec![bold(
        &fit(
            &format!(
                "{} / Archived threads",
                clean(&chats.bot_name(&archived.agent))
            ),
            width,
        ),
        palette,
    )];
    for words in [&archived.trouble, &chats.trouble].into_iter().flatten() {
        for row in wrap_plain(words, width) {
            lines.push(text_line(row, palette));
        }
    }
    lines.push(Line::default());
    let mut end = 0;
    match &archived.threads {
        None if archived.trouble.is_none() => lines.push(muted_line("Loading…", palette)),
        None => {}
        Some(threads) if threads.is_empty() => {
            lines.push(muted_line("No archived threads.", palette));
        }
        Some(threads) => {
            for (at, thread) in threads.iter().enumerate() {
                let start = lines.len();
                lines.push(ends(
                    vec![Span::styled(one_line(&thread.title), text_style(palette))],
                    vec![Span::styled(
                        facts.clock.when(thread.last_at),
                        muted_style(palette),
                    )],
                    width,
                ));
                if at == archived.at {
                    mark_chosen(&mut lines[start..], width, palette);
                    end = lines.len();
                }
            }
        }
    }
    let from = end.saturating_sub(usize::from(area.height));
    paint(frame, area, lines.split_off(from), 0, palette);
}

// ---- One conversation ------------------------------------------------------

fn draw_chat(
    frame: &mut Frame,
    area: Rect,
    app: &AppState,
    facts: &Facts<'_>,
    covered: bool,
    palette: &Palette,
) {
    let chats = &app.chats;
    let Some(open) = &chats.open else {
        return;
    };
    let area = Rect::new(area.x, area.y, area.width.min(WORDS_WIDTH), area.height);
    if let Some(page) = chats.asked.last() {
        super::asked::draw_page(frame, area, chats, page, facts, palette);
        return;
    }
    let width = usize::from(area.width);
    let head = head_lines(chats, open, facts, width, palette);
    if let Some(gone) = &open.gone {
        let mut lines = head;
        lines.push(text_line(gone.clone(), palette));
        paint(frame, area, lines, 0, palette);
        return;
    }
    let foot = foot_lines(chats, open, facts, width, palette);
    let head_rows = u16::try_from(head.len())
        .unwrap_or(u16::MAX)
        .min(area.height);
    let foot_rows = u16::try_from(foot.len())
        .unwrap_or(u16::MAX)
        .min(area.height.saturating_sub(head_rows + 3));
    let body = Rect::new(
        area.x,
        area.y + head_rows,
        area.width,
        area.height.saturating_sub(head_rows + foot_rows),
    );
    paint(
        frame,
        Rect::new(area.x, area.y, area.width, head_rows),
        head,
        0,
        palette,
    );
    draw_entries(frame, body, app, open, facts, covered, palette);
    // The box is at the end and stays when there is little room.
    let foot_from = foot.len().saturating_sub(usize::from(foot_rows));
    paint(
        frame,
        Rect::new(area.x, body.y + body.height, area.width, foot_rows),
        foot.into_iter().skip(foot_from).collect(),
        0,
        palette,
    );
    if let Some((_, text)) = chats.composer() {
        crate::slash::render_overlay(
            frame,
            area,
            &app.slash,
            text,
            &app.chat_picker(),
            app.api_level,
            palette,
        );
    }
}

fn head_lines(
    chats: &Chats,
    open: &Open,
    facts: &Facts<'_>,
    width: usize,
    palette: &Palette,
) -> Vec<Line<'static>> {
    let bot = chats.bot(&open.agent);
    let name = clean(&chats.bot_name(&open.agent));
    let mut left = vec![Span::styled(name, strong(palette))];
    let thread = open.chat.as_ref().filter(|chat| !chat.is_main);
    if let Some(chat) = thread {
        left.push(Span::styled(" / ", muted_style(palette)));
        left.push(Span::styled(one_line(&chat.title), strong(palette)));
    }
    let (tone, state) = match (&open.chat, bot) {
        (Some(chat), _) if !chat.is_main => (
            words::thread_tone(chat.state),
            words::thread_word(chat.state, 0).to_owned(),
        ),
        (_, Some(bot)) => (words::bot_tone(bot), words::bot_doing(bot, facts.clock)),
        _ => (Tone::Still, String::new()),
    };
    let state = fit(&one_line(&state), width / 2);
    let mut lines = vec![ends(
        left,
        vec![
            tone_mark(tone, palette),
            Span::styled(state, tone_style(tone, palette)),
        ],
        width,
    )];
    let mut parts = Vec::new();
    if facts.parity() && open.chat.as_ref().is_some_and(|chat| chat.answer_only) {
        parts.push("Answer only".to_owned());
    }
    if let (Some(chat), Some(bot)) = (&open.chat, bot) {
        let model = chat.model.model.as_deref().unwrap_or("");
        let adapter = chat
            .adapter_override
            .filter(|_| facts.parity())
            .unwrap_or(bot.adapter);
        if facts.parity() {
            parts.push(crate::team::adapter_label(adapter).to_owned());
        }
        parts.push(words::model_name(adapter, model, facts.catalogs));
        if let Some(effort) = chat
            .model
            .effort
            .as_deref()
            .and_then(crate::models::effort_str_label)
        {
            parts.push(format!("Thinking {}", effort.to_lowercase()));
        }
        let own = zerohead_core::ChatSettingFrom::Chat;
        if chat.model.model_from == own || chat.model.effort_from == own || adapter != bot.adapter {
            parts.push("only this chat".into());
        }
    }
    if let Some((_, thread)) = open.task.as_ref().and_then(|task| chats.thread(task))
        && let Some(cost) = words::cost_words(Some(thread.cost_e7), thread.unpriced, false)
    {
        parts.push(cost);
    }
    lines.push(muted_line(fit(&clean(&parts.join(" · ")), width), palette));
    if facts.work() && thread.is_some_and(|chat| chat.returns_by_itself) {
        lines.extend(wrap(
            &muted_line(
                "The final answer goes to the main chat by itself. Press a then i to turn it off.",
                palette,
            ),
            width,
        ));
    } else {
        lines.push(Line::default());
    }
    lines
}

/// The words about the chat, what stands in the way, and the message box.
fn foot_lines(
    chats: &Chats,
    open: &Open,
    facts: &Facts<'_>,
    width: usize,
    palette: &Palette,
) -> Vec<Line<'static>> {
    let mut lines = vec![Line::default()];
    if !facts.connected {
        lines.push(muted_line(
            fit(
                "Not connected. What you write is kept. r connects again.",
                width,
            ),
            palette,
        ));
    }
    for words in [&chats.trouble, &chats.said].into_iter().flatten() {
        lines.extend(
            wrap_plain(words, width)
                .into_iter()
                .map(|row| text_line(row, palette)),
        );
    }
    // What is on the screen already is not below it.
    let seen = open.seen.max(chats.laid.borrow().read_through);
    let news = open
        .entries
        .iter()
        .filter(|entry| {
            entry.seq > seen
                // A quiet line is no message.
                && !matches!(
                    entry.kind,
                    BotEntryKind::Owner
                        | BotEntryKind::Summary
                        | BotEntryKind::Reset
                        | BotEntryKind::Notice
                        | BotEntryKind::Note
                        | BotEntryKind::TakenBack
                )
        })
        .count();
    if !open.follow && news > 0 && chats.laid.borrow().height > 0 {
        let what = if news == 1 { "message" } else { "messages" };
        lines.push(text_line(
            fit(&format!("{news} new {what} below. G shows them."), width),
            palette,
        ));
    }
    if let Some(status) = chats.status(facts) {
        let mut words = status.words;
        if let Some(fix) = &status.fix {
            words.push_str(&format!(" o: {}.", fix.label()));
        }
        let style = match status.tone {
            Tone::Needs => text_style(palette),
            _ => muted_style(palette),
        };
        for (at, row) in wrap_plain(&words, width.saturating_sub(2))
            .into_iter()
            .enumerate()
        {
            let mark = if at == 0 {
                tone_mark(status.tone, palette)
            } else {
                Span::raw("  ")
            };
            lines.push(Line::from(vec![mark, Span::styled(row, style)]));
        }
    }
    if chats.is_closed() || open.chat.is_none() {
        return lines;
    }
    let empty = Draft::default();
    let draft = open
        .task
        .as_ref()
        .and_then(|task| chats.drafts.get(task))
        .unwrap_or(&empty);
    lines.push(Line::styled("─".repeat(width), muted_style(palette)));
    if let Some(quote) = &draft.quote {
        let who = if quote.from_owner {
            "yourself".to_owned()
        } else {
            clean(&chats.bot_name(&open.agent))
        };
        lines.push(muted_line(
            fit(
                &format!("│ Replying to {who}: {}", clean(&quote.text)),
                width,
            ),
            palette,
        ));
    }
    if !chats.writing {
        lines.push(if draft.text.is_empty() {
            muted_line("c writes a message", palette)
        } else {
            muted_line(
                fit(&format!("Not sent: {}", one_line(&draft.text.text)), width),
                palette,
            )
        });
        return lines;
    }
    let laid = editor_rows(
        &draft.text.text.replace('\t', " "),
        draft.text.cursor,
        width.saturating_sub(3),
    );
    let from = (laid.cursor_row + 1).saturating_sub(BOX_ROWS);
    for (at, row) in laid.rows.iter().enumerate().skip(from).take(BOX_ROWS) {
        let mark = if at == 0 { "> " } else { "  " };
        let mut line = crate::memory_ui::cursor_line(
            row,
            (at == laid.cursor_row).then_some(laid.cursor_col),
            text_style(palette),
        );
        line.spans
            .insert(0, Span::styled(mark, muted_style(palette)));
        lines.push(line);
    }
    lines
}

fn draw_entries(
    frame: &mut Frame,
    area: Rect,
    app: &AppState,
    open: &Open,
    facts: &Facts<'_>,
    covered: bool,
    palette: &Palette,
) {
    let chats = &app.chats;
    let width = usize::from(area.width).saturating_sub(2);
    let mut laid = chats.laid.borrow_mut();
    let blocks = blocks(app, open, facts, width, palette, &mut laid);
    let height = usize::from(area.height);
    let mut placed = Vec::with_capacity(blocks.len());
    let mut total = 0;
    for block in &blocks {
        let rows = block.lead.len() + block.lines.len();
        placed.push(Placed {
            id: block.id.clone(),
            start: total,
            lead: block.lead.len(),
            rows,
        });
        total += rows;
    }
    let last = total.saturating_sub(height);
    let anchored = open
        .anchor
        .as_ref()
        .filter(|_| !open.follow)
        .and_then(|anchor| {
            placed
                .iter()
                .find(|block| block.id == anchor.item)
                .map(|block| (block.start + block.lead).saturating_add_signed(anchor.offset))
        });
    let top = anchored.unwrap_or(last).min(last);
    if !covered && open.loaded {
        for (block, place) in blocks.iter().zip(&placed) {
            if let Some(seq) = block.seq
                && place.start + place.rows <= top + height
            {
                laid.read_through = laid.read_through.max(seq);
            }
        }
    }
    laid.blocks = placed;
    laid.top = top;
    laid.height = height;
    laid.total = total;
    drop(laid);

    if blocks.is_empty() {
        let name = chats.bot_name(&open.agent);
        let words = if !open.loaded {
            "Loading the messages…".to_owned()
        } else if open.is_main() {
            format!("Say hello to {name}. Press c to write.")
        } else {
            "Nothing was written here yet. Press c to write.".into()
        };
        paint(frame, area, vec![muted_line(words, palette)], 0, palette);
        return;
    }
    let chosen = chats.chosen_item();
    let mut lines = Vec::with_capacity(height);
    let mut row = 0;
    for block in blocks {
        let is_chosen = Some(&block.id) == chosen.as_ref();
        let lead = block.lead.len();
        for (at, line) in block.lead.into_iter().chain(block.lines).enumerate() {
            if row >= top && row < top + height {
                let mark = if is_chosen && at >= lead {
                    "▌ "
                } else {
                    "  "
                };
                let mut line = line;
                line.spans
                    .insert(0, Span::styled(mark, secondary_style(palette)));
                lines.push(line);
            }
            row += 1;
        }
    }
    // What fits starts at the bottom, next to the message box.
    let gap = height.saturating_sub(lines.len());
    let area = Rect::new(
        area.x,
        area.y + u16::try_from(gap).unwrap_or(0),
        area.width,
        area.height - u16::try_from(gap).unwrap_or(0),
    );
    paint(frame, area, lines, 0, palette);
}

fn blocks(
    app: &AppState,
    open: &Open,
    facts: &Facts<'_>,
    width: usize,
    palette: &Palette,
    laid: &mut Laid,
) -> Vec<Block> {
    let chats = &app.chats;
    let mut blocks = Vec::new();
    let name = clean(&chats.bot_name(&open.agent));
    if open.loaded && open.has_before {
        blocks.push(Block {
            id: ItemId::Older,
            seq: None,
            lead: Vec::new(),
            lines: vec![muted_line(
                if open.asking_older {
                    "Loading older messages…"
                } else {
                    "p shows older messages"
                },
                palette,
            )],
        });
    }
    let written = !open.entries.is_empty();
    if open.loaded
        && !open.has_before
        && let Some(start) = open.chat.as_ref().and_then(|chat| chat.start.as_ref())
        && let Some(start) = words::thread_start(start, written)
    {
        let unfolded = open.unfolded.contains(&ItemId::Start);
        let changed = open.changed_at.is_some_and(|at| at == open.last_seq()) && written;
        let mut lines = start_lines(&start, &name, unfolded, changed, palette);
        if facts.parity()
            && open
                .chat
                .as_ref()
                .and_then(|c| c.start.as_ref())
                .is_some_and(|s| {
                    s.source == zerohead_core::ContextSource::Summary && s.source_task_id.is_none()
                })
            && let Some(first) = lines.first_mut()
        {
            *first = muted_line(
                match start {
                    Start::Ready(_) if unfolded => "Starts from an old chat.".to_owned(),
                    Start::Ready(_) => "Starts from an old chat. e reads it.".to_owned(),
                    Start::Unsent => {
                        "Your first message starts a summary of the old chat.".to_owned()
                    }
                    Start::Failed(problem) => {
                        format!("The old chat could not be summarised. {problem}.")
                    }
                    _ => "Summing up an old chat…".to_owned(),
                },
                palette,
            );
        }
        if facts.work()
            && let Some(task) = open
                .chat
                .as_ref()
                .and_then(|c| c.work.as_ref())
                .and_then(|w| w.task.as_ref())
        {
            lines.insert(
                0,
                text_line(
                    format!("Task {} · {}", task.number, one_line(&task.title)),
                    palette,
                ),
            );
        }
        blocks.push(Block {
            id: ItemId::Start,
            seq: None,
            lead: Vec::new(),
            lines: wrap_all(lines, width),
        });
    }
    let mut before: Option<&BotEntry> = None;
    // What was asked of several bots in one reply comes right after another, and stands together.
    let shown: Vec<&BotEntry> = open
        .entries
        .iter()
        .filter(|entry| {
            !facts.handoffs() || !super::asked::is_question_of_a_line(&open.entries, entry)
        })
        .collect();
    let asked = |at: usize| {
        shown
            .get(at)
            .filter(|entry| facts.handoffs() && entry.kind == BotEntryKind::Handoff)
            .and_then(|entry| entry.handoff.as_deref())
    };
    for (at, entry) in shown.iter().copied().enumerate() {
        let mut lead = Vec::new();
        let mut lines = entry_lines(app, open, entry, &name, facts, width, palette, laid);
        let goes_on = at > 0 && asked(at).is_some() && asked(at - 1).is_some();
        if asked(at).is_some() {
            let first = (0..at).rev().take_while(|at| asked(*at).is_some()).last();
            let first = first.unwrap_or(at);
            let group: Vec<_> = (first..).map_while(asked).collect();
            if group.len() > 1 && (at == first || at + 1 == first + group.len()) {
                let (head, note) = super::asked::group_rows(&group, facts, palette);
                if at == first {
                    lines.splice(0..0, wrap(&head, width));
                } else {
                    lines.extend(note.iter().flat_map(|note| wrap(note, width)));
                }
            }
        }
        if !lines.is_empty() {
            if !blocks.is_empty() && !goes_on {
                lead.push(Line::default());
            }
            let day = facts.clock.day(entry.at);
            if before.is_none_or(|before| facts.clock.day(before.at) != day) {
                lead.push(muted_line(format!("── {day}"), palette));
            }
            if open.first_new == Some(entry.seq) {
                lead.push(Line::styled("── New", strong(palette)));
            }
            before = Some(entry);
        }
        blocks.push(Block {
            id: ItemId::Entry(entry.seq),
            seq: Some(entry.seq),
            lead,
            lines,
        });
    }
    if open.has_after {
        blocks.push(Block {
            id: ItemId::Newer,
            seq: None,
            lead: vec![Line::default()],
            lines: vec![muted_line(
                if open.asking_newer {
                    "Loading newer messages…"
                } else {
                    "n shows newer messages, G the newest"
                },
                palette,
            )],
        });
        return blocks;
    }
    let space = |blocks: &[Block]| {
        if blocks.is_empty() {
            Vec::new()
        } else {
            vec![Line::default()]
        }
    };
    for ask in chats.asks() {
        let mut lines = vec![Line::from(vec![
            Span::styled("▲ ", amber_style(palette)),
            Span::styled(format!("{name} asks"), strong(palette)),
            Span::styled(
                format!(" · {}", facts.clock.time(ask.created_at)),
                muted_style(palette),
            ),
        ])];
        lines.push(text_line(one_line(&ask.title), palette));
        if ask.body.trim() != ask.title.trim() {
            lines.extend(render_markdown(&ask.body, palette));
        }
        for option in &ask.options {
            lines.push(text_line(format!("  • {}", one_line(option)), palette));
        }
        blocks.push(Block {
            id: ItemId::Ask(ask.id.clone()),
            seq: None,
            lead: space(&blocks),
            lines: wrap_all(lines, width),
        });
    }
    if let Some(reply) = open.chat.as_ref().and_then(|chat| chat.reply.as_ref()) {
        let live = facts
            .run_logs
            .get(&reply.id)
            .map(|log| crate::what_happened::live_reply(log, reply.adapter))
            .unwrap_or_default();
        let mut lines = vec![Line::from(vec![
            tone_mark(Tone::Working, palette),
            Span::styled(name.clone(), strong(palette)),
        ])];
        let text = if facts.parity() {
            &open.live.text
        } else {
            &live.text
        };
        lines.extend(render_markdown(text, palette));
        lines.push(muted_line(
            format!("{}…", live.step.unwrap_or_else(|| "Writing".into())),
            palette,
        ));
        blocks.push(Block {
            id: ItemId::Live,
            seq: None,
            lead: space(&blocks),
            lines: wrap_all(lines, width),
        });
    }
    for out in chats.outgoing() {
        blocks.push(Block {
            id: ItemId::Out(out.key.clone()),
            seq: None,
            lead: space(&blocks),
            lines: wrap_all(out_lines(out, &name, facts, palette), width),
        });
    }
    blocks
}

fn start_lines(
    start: &Start,
    name: &str,
    unfolded: bool,
    changed: bool,
    palette: &Palette,
) -> Vec<Line<'static>> {
    let folded = |title: String, text: Vec<Line<'static>>| {
        let mut lines = vec![muted_line(
            if unfolded {
                title
            } else {
                format!("{title} e reads it.")
            },
            palette,
        )];
        if unfolded {
            lines.extend(text);
        }
        lines
    };
    let mut lines = match start {
        Start::Brief(text) => folded(
            format!("{name} started this thread with a brief."),
            render_markdown(text, palette),
        ),
        Start::Ready(points) => folded(
            "Starts from what was said in the main chat.".into(),
            points
                .iter()
                .map(|point| text_line(format!("  • {}", clean(point)), palette))
                .collect(),
        ),
        Start::Unsent => vec![muted_line(
            "Starts from a summary of the main chat, made with your first message.",
            palette,
        )],
        Start::Writing => vec![muted_line(
            format!("{name} sums up the main chat for this thread…"),
            palette,
        )],
        Start::Failed(problem) => vec![muted_line(
            format!("There is no summary of the main chat: {problem}. s asks again or changes it."),
            palette,
        )],
        Start::Without => vec![muted_line(
            "Goes on without what was said in the main chat. s brings it back.",
            palette,
        )],
    };
    if changed {
        lines.push(muted_line(
            "Changed. It counts from your next message.",
            palette,
        ));
    }
    lines
}

fn who(name: &str, at: &str, starred: bool, palette: &Palette) -> Line<'static> {
    let star = if starred { " · ★" } else { "" };
    Line::from(vec![
        Span::styled(name.to_owned(), strong(palette)),
        Span::styled(format!(" · {at}{star}"), muted_style(palette)),
    ])
}

fn plain_lines(text: &str, palette: &Palette) -> Vec<Line<'static>> {
    text.lines()
        .map(|line| text_line(clean(line), palette))
        .collect()
}

fn out_lines(out: &Out, name: &str, facts: &Facts<'_>, palette: &Palette) -> Vec<Line<'static>> {
    let mut lines = vec![who("You", &facts.clock.time(out.at), false, palette)];
    if let Some(quote) = &out.quote {
        let whose = if quote.from_owner { "You" } else { name };
        lines.push(muted_line(
            format!("│ {whose}: {}", one_line(&quote.text)),
            palette,
        ));
    }
    lines.extend(plain_lines(&out.body, palette));
    lines.push(match &out.state {
        OutState::Queued => muted_line("Waiting to be sent", palette),
        OutState::Sending => muted_line("Sending…", palette),
        OutState::Failed(why) => Line::from(vec![
            Span::styled("▲ ", amber_style(palette)),
            Span::styled(
                format!("Not sent. {} y sends it again, e edits it.", clean(why)),
                text_style(palette),
            ),
        ]),
    });
    lines
}

fn summary_lines(
    summary: Option<&BotSummary>,
    text: &str,
    unfolded: bool,
    palette: &Palette,
) -> Vec<Line<'static>> {
    let words = match summary.map(|summary| summary.state) {
        Some(SummaryState::Waiting) => "Older messages are about to be summarised.".into(),
        Some(SummaryState::Running) => "Older messages are being summarised…".into(),
        Some(SummaryState::Failed | SummaryState::Stopped) => {
            let problem = summary
                .and_then(|summary| summary.problem)
                .unwrap_or(zerohead_core::SummaryProblem::Failed);
            format!(
                "Older messages were not summarised: {}. You still have them.",
                words::summary_problem(problem)
            )
        }
        Some(SummaryState::Late) => {
            "Older messages were summarised too late, so the bot does not use it.".into()
        }
        Some(SummaryState::Done) | None => "Older messages were summarised up to here.".to_owned(),
    };
    let has_text = !text.trim().is_empty();
    let mut lines = vec![muted_line(
        if has_text && !unfolded {
            format!("{words} e reads it.")
        } else {
            words
        },
        palette,
    )];
    if has_text && unfolded {
        lines.extend(render_markdown(text, palette));
    }
    lines
}

#[allow(clippy::too_many_arguments)]
fn entry_lines(
    app: &AppState,
    open: &Open,
    entry: &BotEntry,
    name: &str,
    facts: &Facts<'_>,
    width: usize,
    palette: &Palette,
    laid: &mut Laid,
) -> Vec<Line<'static>> {
    let text = open.words_of(entry);
    let at = facts.clock.time(entry.at);
    let agent_name = |id: &zerohead_core::AgentId| {
        app.company_data
            .known()
            .find(|agent| &agent.id == id)
            .map_or_else(|| "Another bot".into(), |agent| clean(&agent.name))
    };
    let mut lines = Vec::new();
    match entry.kind {
        BotEntryKind::TakenBack => return Vec::new(),
        BotEntryKind::Owner => {
            lines.push(who("You", &at, entry.starred, palette));
            if let Some(quote) = &entry.reply_to {
                let whose = if quote.kind == BotEntryKind::Owner {
                    "You"
                } else {
                    name
                };
                lines.push(muted_line(
                    fit(&format!("│ {whose}: {}", one_line(&quote.text)), width),
                    palette,
                ));
            }
            match &entry.invocation {
                Some(invocation) => {
                    let (badge, args) = crate::slash::format_invocation_user_text(invocation);
                    lines.push(Line::styled(badge, strong(palette)));
                    lines.extend(args.iter().flat_map(|args| plain_lines(args, palette)));
                }
                None => lines.extend(cached(laid, entry.seq, text, width, false, palette)),
            }
            if entry.waiting {
                lines.push(muted_line("Not answered yet", palette));
            }
        }
        BotEntryKind::Reply => {
            let who_said = entry
                .from_agent_id
                .as_ref()
                .filter(|id| **id != open.agent)
                .map_or_else(|| name.to_owned(), &agent_name);
            lines.push(who(&who_said, &at, entry.starred, palette));
            if let Some(invocation) = &entry.invocation {
                lines.push(muted_line(
                    crate::slash::format_invocation_badge(invocation),
                    palette,
                ));
            }
            if text.trim().is_empty() {
                if entry.attachments.is_empty() {
                    lines.push(muted_line("Finished without a message.", palette));
                }
            } else {
                lines.extend(cached(laid, entry.seq, text, width, true, palette));
            }
            if let Some(run) = entry
                .run
                .as_ref()
                .filter(|run| run.fallback_reason.is_some())
            {
                lines.push(muted_line(
                    format!(
                        "Answered by {}, because the usual model could not.",
                        clean(&words::run_model(run, facts.catalogs))
                    ),
                    palette,
                ));
            }
        }
        BotEntryKind::Message => {
            let from = match (&entry.from_agent_id, &entry.source) {
                (Some(id), _) if *id != open.agent => format!("From {}", agent_name(id)),
                (_, Some(source)) if source.is_main => "From the main chat".into(),
                (_, Some(source)) => format!("From “{}”", one_line(&source.title)),
                _ => format!("From {name}"),
            };
            lines.push(who(&from, &at, entry.starred, palette));
            lines.extend(cached(laid, entry.seq, text, width, true, palette));
        }
        BotEntryKind::Brought => {
            let from = entry.source.as_ref().map_or_else(
                || "You brought this over".into(),
                |source| format!("You brought this over from “{}”", one_line(&source.title)),
            );
            let from = if facts.work() && entry.by_itself {
                entry.source.as_ref().map_or_else(
                    || "Brought over automatically".into(),
                    |s| format!("Brought over automatically from “{}”", one_line(&s.title)),
                )
            } else {
                from
            };
            lines.push(who(&from, &at, entry.starred, palette));
            lines.extend(cached(laid, entry.seq, text, width, true, palette));
        }
        BotEntryKind::Request
            if facts.handoffs()
                && entry
                    .approval
                    .as_ref()
                    .is_some_and(|approval| approval.ask.is_some()) =>
        {
            if let Some(approval) = &entry.approval {
                let asker = agent_name(&approval.agent_id);
                match crate::handoffs::question_settled(approval, &asker) {
                    Some(settled) => lines.push(muted_line(settled, palette)),
                    None => lines.push(Line::from(vec![
                        Span::styled("▲ ", amber_style(palette)),
                        Span::styled(asker, strong(palette)),
                        Span::raw(format!(
                            " {}",
                            crate::handoffs::wants_to_ask(approval).unwrap_or_default()
                        )),
                        Span::styled(format!(" · {at}"), muted_style(palette)),
                    ])),
                }
            }
        }
        BotEntryKind::Request => match &entry.approval {
            Some(approval) => match words::approval_closed(approval) {
                Some(closed) => lines.push(muted_line(clean(&closed), palette)),
                None => {
                    lines.push(Line::from(vec![
                        Span::styled("▲ ", amber_style(palette)),
                        Span::styled(format!("{name} asks for your approval"), strong(palette)),
                        Span::styled(format!(" · {at}"), muted_style(palette)),
                    ]));
                    lines.push(text_line(one_line(&approval.title), palette));
                }
            },
            None => lines.push(Line::from(vec![
                Span::styled("▲ ", amber_style(palette)),
                Span::styled(
                    format!("{name} asks for something long. Enter reads it."),
                    text_style(palette),
                ),
            ])),
        },
        BotEntryKind::Card => {
            lines.push(who(name, &at, entry.starred, palette));
            match &entry.card {
                Some(card) => lines.extend(crate::ui_blocks::render_block_lines(
                    card,
                    Some(&app.company_data),
                    palette,
                )),
                None => lines.push(muted_line("This card is not there any more.", palette)),
            }
        }
        BotEntryKind::Handoff if facts.handoffs() && entry.handoff.is_some() => {
            if let Some(ask) = &entry.handoff {
                lines.extend(super::asked::line_rows(ask, &at, facts, palette));
            }
        }
        BotEntryKind::Result if facts.handoffs() && entry.handoff.is_some() => {
            if let Some(ask) = &entry.handoff {
                let who = agent_name(entry.from_agent_id.as_ref().unwrap_or(&ask.bot));
                lines.push(super::asked::returned_row(ask, &who, &at, palette));
                lines.extend(cached(laid, entry.seq, text, width, true, palette));
            }
        }
        BotEntryKind::Work | BotEntryKind::Handoff | BotEntryKind::Result => {
            let what = match entry.kind {
                BotEntryKind::Work => "Started work",
                BotEntryKind::Handoff => "Asked another bot",
                _ => "Got a result",
            };
            let mut spans = vec![Span::styled(what, strong(palette))];
            if let Some(task) = &entry.task {
                spans.push(Span::styled(
                    format!(": {} {}", task.number, one_line(&task.title)),
                    text_style(palette),
                ));
                // The list of tasks is kept by its own events, so it knows better.
                let status = app
                    .company_data
                    .tasks
                    .iter()
                    .find(|known| known.id == task.id)
                    .map_or(task.status, |known| known.status);
                let (word, tone) = words::task_word(status);
                spans.push(Span::raw("  "));
                spans.push(tone_mark(tone, palette));
                spans.push(Span::styled(word, tone_style(tone, palette)));
            }
            lines.push(Line::from(spans));
            lines.extend(cached(laid, entry.seq, text, width, true, palette));
        }
        BotEntryKind::Summary => {
            let unfolded = open.unfolded.contains(&ItemId::Entry(entry.seq));
            lines.extend(summary_lines(
                entry.summary.as_ref(),
                text,
                unfolded,
                palette,
            ));
        }
        BotEntryKind::Reset => lines.push(muted_line(
            format!("── Fresh start. {name} does not know what is above."),
            palette,
        )),
        BotEntryKind::Notice | BotEntryKind::Note => {
            if let Some(invocation) = &entry.invocation {
                lines.push(muted_line(
                    crate::slash::format_invocation_badge(invocation),
                    palette,
                ));
            }
            lines.extend(text.lines().map(|line| muted_line(clean(line), palette)));
        }
        BotEntryKind::Failure => {
            let stopped = entry
                .run
                .as_ref()
                .is_some_and(|run| run.status == RunStatus::Cancelled);
            if !text.trim().is_empty() {
                lines.push(who(name, &at, entry.starred, palette));
                lines.extend(cached(laid, entry.seq, text, width, true, palette));
            }
            let words = match &entry.run {
                _ if stopped => "You stopped this answer.".into(),
                Some(run) if run.retried => format!(
                    "{name} could not answer, and tried again: {}",
                    clean(&words::failure_words(run))
                ),
                Some(run) => {
                    format!(
                        "{name} could not answer: {}",
                        clean(&words::failure_words(run))
                    )
                }
                None => format!("{name} could not answer."),
            };
            lines.push(if stopped {
                muted_line(words, palette)
            } else {
                text_line(words, palette)
            });
        }
    }
    if facts.work() {
        for row in &entry.work {
            let row = app.chats.current_work(row);
            let tone = if row.thread.is_none() && row.state == zerohead_core::ThreadState::Done {
                Tone::Still
            } else {
                words::thread_tone(row.state)
            };
            let mut parts = vec![words::thread_word(row.state, 0).to_owned()];
            if row.archived {
                parts.push("Archived".into());
            }
            if let Some(step) = row.step {
                parts.push(super::work::step_words(step).into());
            }
            parts.extend(words::cost_words(Some(row.cost_e7), row.unpriced, false));
            lines.push(Line::from(vec![
                tone_mark(tone, palette),
                Span::styled(one_line(&super::work::title(&row)), strong(palette)),
                Span::styled(
                    format!(" · {}", parts.join(" · ")),
                    tone_style(tone, palette),
                ),
            ]));
            if let Some(wait) = &row.wait {
                lines.push(text_line(
                    words::wait_hold(wait, name, facts.clock).words,
                    palette,
                ));
            }
            if let Some(failed) = &row.failed {
                lines.push(text_line(clean(&words::failure_words(failed)), palette));
            }
            use zerohead_core::WorkAnswer;
            let answer = match row.answer {
                Some(WorkAnswer::Ready) => "Ready to bring over.",
                Some(WorkAnswer::TooLong) => {
                    "Shorten the answer to 2,000 characters to bring it over."
                }
                Some(WorkAnswer::Brought) => "Brought over.",
                Some(WorkAnswer::Dismissed) => "Dismissed.",
                None if row.held => "The bot is waiting. Bring something over or dismiss it.",
                None if row.thread.is_some() && row.state == zerohead_core::ThreadState::Done => {
                    "Nothing brought over yet."
                }
                None => "",
            };
            if !answer.is_empty() {
                lines.push(muted_line(answer, palette));
            }
        }
        if !entry.work.is_empty() {
            lines.push(muted_line("Enter opens the work and its choices.", palette));
        }
        if entry.as_work {
            lines.push(text_line("Press a, then C to continue as work.", palette));
        }
    }
    if entry.more && !open.whole.contains_key(&entry.seq) {
        lines.push(muted_line(
            "This is only the start. e shows all of it.",
            palette,
        ));
    }
    for file in &entry.attachments {
        let what = match file.kind {
            AttachmentKind::Link => "Link",
            _ => "File",
        };
        lines.push(muted_line(
            format!("{what}: {}", crate::attachments::format_summary_line(file)),
            palette,
        ));
    }
    if let Some(run) = entry.run.as_ref().filter(|run| {
        open.steps.as_ref() == Some(&run.id)
            || (facts.parity() && matches!(entry.kind, BotEntryKind::Reply | BotEntryKind::Failure))
    }) {
        let mut parts = Vec::new();
        let model = words::run_model(run, facts.catalogs);
        if !model.is_empty() {
            parts.push(clean(&model));
        }
        parts.extend(words::cost_words(run.cost_e7, run.unpriced, run.estimated));
        if let (Some(from), Some(to)) = (run.started_at, run.finished_at) {
            parts.push(words::duration(to - from));
        }
        if !parts.is_empty() {
            lines.push(muted_line(parts.join(" · "), palette));
        }
        if open.steps.as_ref() != Some(&run.id) {
            return wrap_all(lines, width);
        }
        match facts.run_logs.get(&run.id) {
            None => lines.push(muted_line("Loading what it did…", palette)),
            Some(log) => {
                let steps = crate::what_happened::reply_steps(log, run.adapter);
                if steps.is_empty() {
                    lines.push(muted_line("It only wrote.", palette));
                }
                lines.extend(
                    steps
                        .iter()
                        .map(|step| muted_line(format!("  • {}", clean(step)), palette)),
                );
            }
        }
    }
    wrap_all(lines, width)
}

/// The words of an entry in rows. A long chat is drawn several times a second, so they are kept.
fn cached(
    laid: &mut Laid,
    seq: i64,
    text: &str,
    width: usize,
    markdown: bool,
    palette: &Palette,
) -> Vec<Line<'static>> {
    let mut hasher = DefaultHasher::new();
    (text, width, markdown).hash(&mut hasher);
    let key = hasher.finish();
    if let Some((known, lines)) = laid.bodies.get(&seq)
        && *known == key
    {
        return lines.clone();
    }
    let lines = if markdown {
        render_markdown(text, palette)
    } else {
        plain_lines(text, palette)
    };
    let lines = wrap_all(lines, width);
    laid.bodies.insert(seq, (key, lines.clone()));
    lines
}

// ---- Over it ---------------------------------------------------------------

fn popup(
    frame: &mut Frame,
    title: &str,
    lines: Vec<Line<'static>>,
    width: u16,
    from: usize,
    palette: &Palette,
) {
    let area = frame.area();
    let width = width.min(area.width.saturating_sub(4));
    let height = u16::try_from(lines.len() + 4)
        .unwrap_or(u16::MAX)
        .min(area.height.saturating_sub(1));
    let popup = centered(width, height, area);
    frame.render_widget(Clear, popup);
    let title = fit(&one_line(title), usize::from(width).saturating_sub(6));
    let block = popup_block(format!(" {title} "), palette);
    let inner = inset(block.inner(popup));
    frame.render_widget(block, popup);
    let lines = lines.into_iter().skip(from).collect();
    paint_on(frame, inner, lines, 0, palette.raised_bg);
}

fn draw_menu(frame: &mut Frame, menu: &Menu, palette: &Palette) {
    let width = 62.min(frame.area().width.saturating_sub(4));
    let inner = usize::from(width).saturating_sub(4);
    let mut lines: Vec<Line<'static>> = menu
        .items
        .iter()
        .map(|item| {
            fit_spans(
                vec![
                    Span::styled(format!("{}  ", item.key), strong(palette)),
                    Span::styled(clean(&item.label), text_style(palette)),
                ],
                inner,
            )
        })
        .collect();
    if let Some(line) = lines.get_mut(menu.at) {
        mark_chosen(std::slice::from_mut(line), inner, palette);
    }
    let rows = usize::from(frame.area().height.saturating_sub(5));
    let from = (menu.at + 1).saturating_sub(rows);
    popup(frame, &menu.title, lines, width, from, palette);
}

fn draw_stop(frame: &mut Frame, stop: &Stop, palette: &Palette) {
    let width = 66.min(frame.area().width.saturating_sub(4));
    let inner = usize::from(width).saturating_sub(4);
    let words = if stop.run.is_some() {
        "Stop the reply ends only the answer being written. Stop everything also ends the work that was started from here and what still waits."
    } else {
        "This ends the work that was started from here, and what still waits. Your messages stay."
    };
    let mut lines: Vec<Line<'static>> = wrap_plain(words, inner)
        .into_iter()
        .map(|row| muted_line(row, palette))
        .collect();
    lines.push(Line::default());
    if let Some(error) = &stop.error {
        for row in wrap_plain(error, inner) {
            lines.push(text_line(row, palette));
        }
    } else if stop.busy {
        lines.push(muted_line("Stopping…", palette));
    }
    let buttons: Vec<Span<'static>> = stop
        .buttons()
        .iter()
        .enumerate()
        .map(|(at, label)| button(label, at == stop.at, palette))
        .collect();
    let together: usize = buttons.iter().map(|button| button.width() + 2).sum();
    if together <= inner {
        let mut row = Vec::new();
        for button in buttons {
            row.push(button);
            row.push(Span::raw("  "));
        }
        lines.push(Line::from(row));
    } else {
        lines.extend(buttons.into_iter().map(Line::from));
    }
    popup(frame, "Stop?", lines, width, 0, palette);
}

fn draw_form(frame: &mut Frame, form: &Form, palette: &Palette) {
    let width = 76.min(frame.area().width.saturating_sub(4));
    let inner = usize::from(width).saturating_sub(4);
    let room = usize::from(frame.area().height.saturating_sub(5));
    let mut note: Vec<Line<'static>> = form
        .note
        .lines()
        .flat_map(|line| {
            if line.trim().is_empty() {
                vec![String::new()]
            } else {
                wrap_plain(line, inner)
            }
        })
        .map(|row| muted_line(row, palette))
        .collect();
    if !note.is_empty() {
        note.push(Line::default());
    }
    let mut tail = Vec::new();
    let words = if let Some(error) = &form.error {
        Some(clean(error))
    } else if form.armed {
        Some("Press Esc again to throw away what you wrote.".into())
    } else if form.busy {
        Some("One moment…".into())
    } else {
        None
    };
    tail.push(Line::default());
    for row in words.iter().flat_map(|words| wrap_plain(words, inner)) {
        tail.push(text_line(row, palette));
    }
    let count = form.fields.len();
    tail.push(Line::from(vec![
        button("Go back", form.focus == count, palette),
        Span::raw("  "),
        button(form.save, form.focus == count + 1, palette),
    ]));
    // Text gets what is left, and at least three rows.
    let texts = form
        .fields
        .iter()
        .filter(|field| matches!(field.kind, Kind::Lines))
        .count()
        .max(1);
    let fixed = tail.len() + count * 2;
    let keep = note
        .len()
        .min(room.saturating_sub(fixed + 3 * texts).max(2));
    if keep < note.len() {
        note.truncate(keep.saturating_sub(1));
        note.push(muted_line("…", palette));
    }
    let rows = (room.saturating_sub(note.len() + fixed) / texts).clamp(3, 12);
    let mut lines = note;
    for (at, field) in form.fields.iter().enumerate() {
        let focused = at == form.focus;
        match &field.kind {
            Kind::Check(on) => {
                let mark = if *on { "[x]" } else { "[ ]" };
                let style = if focused {
                    strong(palette).add_modifier(Modifier::REVERSED)
                } else {
                    text_style(palette)
                };
                lines.push(Line::styled(format!("{mark} {}", field.label), style));
            }
            Kind::Pick { choices, at, find } => {
                let label = if find.is_empty() {
                    field.label.clone()
                } else {
                    format!("{}: {}", field.label, clean(find))
                };
                lines.push(field_label(&fit(&label, inner), focused, palette));
                let value = choices.get(*at).map_or("", |(_, label)| label.as_str());
                lines.push(picker_value(
                    &fit(&one_line(value), inner.saturating_sub(6)),
                    focused,
                    palette,
                ));
            }
            Kind::Line | Kind::Lines => {
                let used = field.text.len();
                let label = if field.most < 10_000 && used * 10 > field.most * 9 {
                    format!(
                        "{} ({} of {})",
                        field.label,
                        words::grouped(used),
                        words::grouped(field.most)
                    )
                } else {
                    field.label.clone()
                };
                lines.push(field_label(&label, focused, palette));
                let laid = editor_rows(
                    &field.text.text.replace('\t', " "),
                    field.text.cursor,
                    inner.saturating_sub(3),
                );
                let most = if matches!(field.kind, Kind::Line) {
                    1
                } else {
                    rows
                };
                let from = if focused {
                    (laid.cursor_row + 1).saturating_sub(most)
                } else {
                    0
                };
                for (row, words) in laid.rows.iter().enumerate().skip(from).take(most) {
                    let mut line = crate::memory_ui::cursor_line(
                        words,
                        (focused && row == laid.cursor_row).then_some(laid.cursor_col),
                        text_style(palette),
                    );
                    line.spans
                        .insert(0, Span::styled("│ ", muted_style(palette)));
                    lines.push(line);
                }
            }
        }
    }
    lines.extend(tail);
    popup(frame, &form.title, lines, width, 0, palette);
}
