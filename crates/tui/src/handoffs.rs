//! Bots that ask each other (`plan/51` §5, API level 78), outside of Chats: the question whether one
//! may ask another, the exact words of a step outside before **Approve**, and who may ask whom in
//! Settings. An older computer is asked none of this.

use std::cell::Cell;
use std::collections::HashMap;

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::Clear;
use zerohead_core::governance::{ApprovalPayload, ApprovalsGetParams, ApprovalsPayloadParams};
use zerohead_core::{
    AdapterKind, AgentId, Approval, ApprovalId, ApprovalResult, ApprovalStatus, AskBecause,
    AskDecision, CompanyId, ErrorCode, HandoffMode, HandoffPair, HandoffSettings,
    HandoffsConfigureParams, HandoffsDecideParams, HandoffsDecideResult, HandoffsRevokeParams,
    HandoffsSettingsParams,
};

use crate::client::RpcClient;
use crate::confirm::Confirm;
use crate::memory_ui::{
    amber_style, bold, button, cell_width, centered, clean, fit, inset, muted_line, paint_on,
    popup_block, text_line, wrap_plain,
};
use crate::settings::{ConfirmKind, Load, Overlay, Settings, SettingsCall, SettingsEffect};
use crate::state::AppState;
use crate::theme::Palette;

pub const HANDOFFS_API_LEVEL: u32 = zerohead_core::HANDOFFS_API_LEVEL;

/// Rows that PageUp and PageDown move a text that is shown word for word.
const PAGE_ROWS: usize = 8;

type Refused = (Option<ErrorCode>, String);

// ---- What is asked and answered -------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HandoffsCall {
    Decide(HandoffsDecideParams),
    /// The exact words of a step outside. Without `whole` only the beginning of a long one.
    Payload(ApprovalsPayloadParams),
    /// One approval as it is now. `open`: the owner wants to answer it.
    Find {
        params: ApprovalsGetParams,
        open: bool,
    },
}

#[derive(Debug, Clone)]
pub enum HandoffsResult {
    Decided {
        approval_id: ApprovalId,
        result: Box<Result<HandoffsDecideResult, Refused>>,
    },
    Payload {
        approval_id: ApprovalId,
        result: Result<ApprovalPayload, String>,
    },
    Found {
        open: bool,
        result: Box<Result<Approval, Refused>>,
    },
}

impl HandoffsCall {
    pub fn company_id(&self) -> &CompanyId {
        match self {
            Self::Decide(params) => &params.company_id,
            Self::Payload(params) => &params.company_id,
            Self::Find { params, .. } => &params.company_id,
        }
    }
}

pub async fn execute(client: &RpcClient, call: HandoffsCall) -> HandoffsResult {
    match call {
        HandoffsCall::Decide(params) => HandoffsResult::Decided {
            result: Box::new(
                client
                    .call("handoffs.decide", &params)
                    .await
                    .map_err(crate::rpc_code_and_message),
            ),
            approval_id: params.approval_id,
        },
        HandoffsCall::Payload(params) => HandoffsResult::Payload {
            result: client
                .call("approvals.payload", &params)
                .await
                .map_err(crate::format_tui_error),
            approval_id: params.approval_id,
        },
        HandoffsCall::Find { params, open } => HandoffsResult::Found {
            open,
            result: Box::new(
                client
                    .call::<_, ApprovalResult>("approvals.get", &params)
                    .await
                    .map(|found| found.approval)
                    .map_err(crate::rpc_code_and_message),
            ),
        },
    }
}

/// Who may ask whom, for Settings.
#[derive(Debug, Clone, PartialEq)]
pub enum RulesCall {
    Load(CompanyId),
    Change(HandoffsConfigureParams),
    Remove(HandoffsRevokeParams),
}

#[derive(Debug, Clone)]
pub struct RulesResult {
    pub company_id: CompanyId,
    /// It was a change, and not only a look.
    pub changed: bool,
    pub result: Result<HandoffSettings, Refused>,
}

pub async fn execute_rules(client: &RpcClient, call: RulesCall) -> RulesResult {
    let (company_id, changed, result) = match call {
        RulesCall::Load(company_id) => (
            company_id.clone(),
            false,
            client
                .call("handoffs.settings", &HandoffsSettingsParams { company_id })
                .await,
        ),
        RulesCall::Change(params) => (
            params.company_id.clone(),
            true,
            client.call("handoffs.configure", &params).await,
        ),
        RulesCall::Remove(params) => (
            params.company_id.clone(),
            true,
            client.call("handoffs.revoke", &params).await,
        ),
    };
    RulesResult {
        company_id,
        changed,
        result: result.map_err(crate::rpc_code_and_message),
    }
}

// ---- Words ---------------------------------------------------------------------

/// "Bo, for Ada", and for more bots "Cy, for Bo, who works for Ada".
pub fn asker_chain(bot: &str, approval: &Approval) -> String {
    let mut words = clean(bot);
    for (at, above) in approval
        .handoff
        .iter()
        .flat_map(|handoff| &handoff.asked_by)
        .enumerate()
    {
        let lead = if at == 0 {
            ", for "
        } else {
            ", who works for "
        };
        words.push_str(lead);
        words.push_str(&clean(&above.name));
    }
    words
}

fn for_task(approval: &Approval) -> Option<String> {
    let handoff = approval.handoff.as_ref()?;
    Some(format!(
        "Task {}, {}",
        handoff.task_number,
        clean(&handoff.task_title)
    ))
}

/// "Bo, for Ada. Task 41, Check the prices. Goes to Google Drive." `None`: no bot asked for it.
pub fn asked_line(approval: &Approval, bot: &str) -> Option<String> {
    let handoff = approval.handoff.as_ref()?;
    let mut parts = vec![asker_chain(bot, approval)];
    parts.extend(for_task(approval));
    parts.extend(
        handoff
            .destination
            .as_ref()
            .map(|to| format!("Goes to {}", clean(to))),
    );
    Some(
        parts
            .iter()
            .map(|part| format!("{}.", part.trim_end_matches(['.', '!', '?'])))
            .collect::<Vec<_>>()
            .join(" "),
    )
}

/// It goes outside, in work another bot asked for. Then every word of it is shown first.
pub fn is_asked_outside(approval: &Approval) -> bool {
    approval
        .handoff
        .as_ref()
        .is_some_and(|handoff| handoff.destination.is_some())
}

/// Something only the dialogs of this file show rightly.
pub fn is_about_asking(approval: &Approval) -> bool {
    approval.ask.is_some() || approval.handoff.is_some()
}

/// "wants to ask Bo: Compare the prices", after the name of the bot that asks.
pub fn wants_to_ask(approval: &Approval) -> Option<String> {
    let ask = approval.ask.as_ref()?;
    let first = ask
        .brief
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("");
    Some(format!(
        "wants to ask {}: {}",
        clean(&ask.bot_name),
        clean(first)
    ))
}

/// What became of the question. `None` while it waits.
pub fn question_settled(approval: &Approval, asker: &str) -> Option<String> {
    let ask = approval.ask.as_ref()?;
    if approval.status == ApprovalStatus::Pending {
        return None;
    }
    let (asker, bot) = (clean(asker), clean(&ask.bot_name));
    Some(match ask.answer {
        Some(AskDecision::Once) => format!("You let {asker} ask {bot} this once."),
        Some(AskDecision::Always) => format!("You let {asker} always ask {bot}."),
        Some(AskDecision::No) => format!("You said no, so {asker} did not ask {bot}."),
        None => {
            format!("{asker} no longer asks {bot}. The question ended without an answer.")
        }
    })
}

/// A file that goes to another bot, with everything that is sent of it.
pub fn file_words(title: &str, caption: Option<&str>, url: Option<&str>) -> Vec<String> {
    std::iter::once(format!("File: {title}"))
        .chain(caption.map(str::to_owned))
        .chain(url.map(str::to_owned))
        .collect()
}

/// The text in rows of at most `width` cells, with nothing left out. A sign that draws nothing, or
/// turns the direction of the words around it, is written out: it would be sent too.
pub fn exact_rows(text: &str, width: usize) -> Vec<String> {
    let width = width.max(8);
    let mut rows = Vec::new();
    for source in text.replace("\r\n", "\n").split('\n') {
        let mut row = String::new();
        let mut used = 0;
        for ch in source.chars() {
            let shown = match ch {
                '\t' => "    ".to_owned(),
                ch if clean(ch.encode_utf8(&mut [0; 4])).is_empty() => {
                    format!("<U+{:04X}>", u32::from(ch))
                }
                ch => ch.to_string(),
            };
            let cells: usize = shown.chars().map(cell_width).sum();
            if used + cells > width {
                rows.push(std::mem::take(&mut row));
                used = 0;
            }
            row.push_str(&shown);
            used += cells;
        }
        rows.push(row);
    }
    rows
}

/// "file_name" as "File name". A name that is no plain word stays as it is.
fn field_words(label: &str) -> String {
    let plain = label.starts_with(|ch: char| ch.is_ascii_lowercase())
        && label
            .chars()
            .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_');
    if !plain {
        return clean(label);
    }
    let words = label
        .split('_')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let mut chars = words.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_ascii_uppercase().to_string() + chars.as_str()
    })
}

fn wrapped(words: &str, width: usize, palette: &Palette) -> Vec<Line<'static>> {
    wrap_plain(words, width)
        .into_iter()
        .map(|row| muted_line(row, palette))
        .collect()
}

fn word_for_word(text: &str, width: usize, palette: &Palette) -> Vec<Line<'static>> {
    exact_rows(text, width.saturating_sub(2))
        .into_iter()
        .map(|row| text_line(format!("│ {row}"), palette))
        .collect()
}

// ---- The exact words before Approve ------------------------------------------------

/// What would be sent, as far as it is here.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Exact {
    payload: Option<ApprovalPayload>,
    loading: bool,
    failed: bool,
}

impl Exact {
    pub fn loading() -> Self {
        Self {
            loading: true,
            ..Self::default()
        }
    }

    /// Nothing can be approved that could not be read.
    pub fn can_be_read(&self) -> bool {
        self.payload.is_some()
    }

    /// The button under the words, when there is one.
    pub fn button(&self) -> Option<String> {
        match &self.payload {
            _ if self.loading => None,
            None => Some("Try again".into()),
            Some(payload) if payload.more => Some(format!(
                "Show all of it, {} characters",
                crate::chats::grouped(usize::try_from(payload.chars).unwrap_or(0))
            )),
            Some(_) => None,
        }
    }

    /// Its press: `whole` for the request.
    pub fn press(&mut self) -> Option<Option<bool>> {
        self.button()?;
        self.loading = true;
        self.failed = false;
        Some(self.payload.is_some().then_some(true))
    }

    pub fn arrived(&mut self, result: Result<ApprovalPayload, String>) {
        self.loading = false;
        match result {
            Ok(payload) => {
                self.failed = false;
                self.payload = Some(payload);
            }
            Err(_) => self.failed = true,
        }
    }

    /// Who asked, for which task, where it goes, and the words. Every line is one row.
    pub fn lines(
        &self,
        approval: &Approval,
        bot: &str,
        focused: bool,
        width: usize,
        palette: &Palette,
    ) -> Vec<Line<'static>> {
        let mut lines = Vec::new();
        let mut fact = |label: &str, value: String| {
            lines.extend(
                wrap_plain(&format!("{label}: {value}"), width)
                    .into_iter()
                    .map(|row| text_line(row, palette)),
            );
        };
        fact("Asked by", asker_chain(bot, approval));
        if let Some(task) = for_task(approval) {
            fact("For", task);
        }
        if let Some(to) = approval
            .handoff
            .as_ref()
            .and_then(|handoff| handoff.destination.as_ref())
        {
            fact("Goes to", clean(to));
        }
        lines.push(Line::raw(""));
        for part in self.payload.iter().flat_map(|payload| &payload.parts) {
            let label = part
                .label
                .as_deref()
                .map_or_else(|| "What is sent".to_owned(), field_words);
            lines.push(muted_line(fit(&format!("{label}:"), width), palette));
            lines.extend(word_for_word(&part.text, width, palette));
        }
        let words = match &self.payload {
            None if self.loading => "Loading what would be sent…",
            None => "What would be sent could not be loaded, so you can’t approve it yet.",
            Some(_) if self.loading => "Loading all of it…",
            Some(_) if self.failed => "The rest could not be loaded.",
            Some(payload) if payload.hidden && payload.more => {
                "This is the beginning. A stored sign-in was taken out. Everything else is word for word."
            }
            Some(payload) if payload.hidden => {
                "A stored sign-in was taken out here. Everything else is word for word."
            }
            Some(payload) if payload.more => "This is the beginning, word for word.",
            Some(payload) if payload.parts.is_empty() => "No words are sent with it.",
            Some(_) => "This is exactly what is sent.",
        };
        lines.extend(wrapped(words, width, palette));
        if let Some(label) = self.button() {
            lines.push(Line::from(button(&label, focused, palette)));
        }
        lines
    }
}

/// Where a text is that is longer than its place. The screen says how far it goes.
#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    pub top: usize,
    pub last: Cell<usize>,
}

impl Default for Reading {
    fn default() -> Self {
        Self {
            top: 0,
            last: Cell::new(usize::MAX),
        }
    }
}

impl Reading {
    pub fn key(&mut self, code: KeyCode) -> bool {
        match code {
            KeyCode::PageDown => self.go(PAGE_ROWS, true),
            KeyCode::PageUp => self.go(PAGE_ROWS, false),
            _ => return false,
        }
        true
    }

    pub fn go(&mut self, rows: usize, down: bool) {
        let last = self.last.get();
        let top = self.top.min(last);
        self.top = if down {
            top.saturating_add(rows).min(last)
        } else {
            top.saturating_sub(rows)
        };
    }

    /// The rows that are on the screen now.
    pub fn window(&self, lines: Vec<Line<'static>>, height: u16) -> Vec<Line<'static>> {
        let last = lines.len().saturating_sub(usize::from(height));
        self.last.set(last);
        lines
            .into_iter()
            .skip(self.top.min(last))
            .take(usize::from(height))
            .collect()
    }
}

// ---- Whether one bot may ask another -------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Press {
    Back,
    Answer(AskDecision),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AskKey {
    Stay,
    Close,
    Send(AskDecision),
}

/// "Ada wants to ask Bo", wherever that approval stands. One request, so an answer in one place
/// settles all of them.
#[derive(Debug, Clone, PartialEq)]
pub struct AskDialog {
    pub company_id: CompanyId,
    pub approval: Approval,
    pub asker: String,
    /// Of the bot that would be asked: it can be the owner's own script or web service.
    adapter: Option<AdapterKind>,
    at: usize,
    busy: bool,
    /// Enter and Space are still the press that sent.
    held: bool,
    error: Option<String>,
    reading: Reading,
}

impl AskDialog {
    pub fn new(
        company_id: CompanyId,
        approval: Approval,
        asker: String,
        adapter: Option<AdapterKind>,
    ) -> Self {
        // The press that opened it, still held, closes nothing.
        let held = approval.status == ApprovalStatus::Pending;
        Self {
            company_id,
            approval,
            asker,
            adapter,
            at: 0,
            busy: false,
            held,
            error: None,
            reading: Reading::default(),
        }
    }

    fn presses(&self) -> Vec<(Press, &'static str)> {
        let mut presses = vec![(Press::Back, "Go back")];
        if self.settled().is_some() {
            return presses;
        }
        presses.push((Press::Answer(AskDecision::Once), "Allow once"));
        if self.approval.ask.as_ref().is_some_and(|ask| ask.can_always) {
            presses.push((Press::Answer(AskDecision::Always), "Always allow"));
        }
        presses.push((Press::Answer(AskDecision::No), "No"));
        presses
    }

    fn settled(&self) -> Option<String> {
        question_settled(&self.approval, &self.asker)
    }

    /// Starts on **No**, for a screen where he pressed that already.
    pub fn choose_no(&mut self) {
        self.at = self.presses().len() - 1;
    }

    /// The request as it is now: answered here, or in another place.
    pub fn refresh(&mut self, approval: &Approval) {
        if approval.id != self.approval.id {
            return;
        }
        self.approval = approval.clone();
        if self.settled().is_some() {
            self.at = 0;
            self.busy = false;
            self.held = false;
            self.error = None;
        }
    }

    pub fn fail(&mut self, message: &str) {
        self.busy = false;
        self.error = Some(match message.trim() {
            "" => "Your answer could not be saved. Try again.".into(),
            words => words.to_owned(),
        });
    }

    pub fn key(&mut self, key: KeyEvent) -> AskKey {
        if self.busy || crate::keys::held_confirm(&mut self.held, key.code) {
            return AskKey::Stay;
        }
        if self.reading.key(key.code) {
            return AskKey::Stay;
        }
        let presses = self.presses();
        match key.code {
            KeyCode::Esc => AskKey::Close,
            KeyCode::Tab | KeyCode::Right | KeyCode::Down => {
                self.at = (self.at + 1) % presses.len();
                AskKey::Stay
            }
            KeyCode::BackTab | KeyCode::Left | KeyCode::Up => {
                self.at = (self.at + presses.len() - 1) % presses.len();
                AskKey::Stay
            }
            KeyCode::Enter | KeyCode::Char(' ') => match presses.get(self.at) {
                Some((Press::Answer(decision), _)) => {
                    self.busy = true;
                    self.held = true;
                    self.error = None;
                    AskKey::Send(*decision)
                }
                _ => AskKey::Close,
            },
            _ => AskKey::Stay,
        }
    }

    fn program_words(&self, bot: &str) -> String {
        let what = if self.adapter == Some(AdapterKind::Http) {
            "web service"
        } else {
            "script"
        };
        format!(
            "{bot} is your own {what}. zerohead does not see what it does with this, so you are asked every time."
        )
    }

    fn body(&self, width: usize, palette: &Palette) -> Vec<Line<'static>> {
        let Some(ask) = &self.approval.ask else {
            return Vec::new();
        };
        let (asker, bot) = (clean(&self.asker), clean(&ask.bot_name));
        let mut lines = Vec::new();
        if let Some(settled) = self.settled() {
            lines.extend(
                wrap_plain(&settled, width)
                    .into_iter()
                    .map(|row| text_line(row, palette)),
            );
            lines.push(Line::raw(""));
        }
        let why = match ask.because {
            AskBecause::OtherTeam => {
                format!("{bot} is not in the team of {asker}, so you are asked.")
            }
            AskBecause::OnItsOwn => "One of the two works on its own, so you are asked.".into(),
            AskBecause::LowTrust => format!(
                "{asker} has low trust, so you are asked every time. Read what it wants to send."
            ),
            AskBecause::Program => self.program_words(&bot),
        };
        lines.extend(wrapped(&why, width, palette));
        // Low trust is said first, and the words can still go to a program of his.
        if ask.because == AskBecause::LowTrust
            && matches!(self.adapter, Some(AdapterKind::Http | AdapterKind::Process))
        {
            lines.extend(wrapped(&self.program_words(&bot), width, palette));
        }
        lines.push(Line::raw(""));
        lines.push(muted_line(
            fit(&format!("{bot} would get exactly this:"), width),
            palette,
        ));
        lines.extend(word_for_word(&ask.brief, width, palette));
        if let Some(done_when) = ask.done_when.as_deref().filter(|text| !text.is_empty()) {
            lines.push(muted_line("It counts as done when:", palette));
            lines.extend(word_for_word(done_when, width, palette));
        }
        for file in &ask.files {
            for text in file_words(&file.title, file.caption.as_deref(), file.url.as_deref()) {
                lines.extend(word_for_word(&text, width, palette));
            }
        }
        if ask.can_always && self.settled().is_none() {
            lines.push(Line::raw(""));
            lines.extend(wrapped(
                &format!(
                    "Always means {asker} may ask {bot} from now on, not the other way round. It never approves an outside action."
                ),
                width,
                palette,
            ));
        }
        lines
    }
}

pub fn render_ask(frame: &mut Frame, dialog: &AskDialog, palette: &Palette) {
    let area = frame.area();
    let width = area.width.saturating_sub(4).min(72);
    let inner = usize::from(width).saturating_sub(4).max(1);
    let body = dialog.body(inner, palette);
    let presses = dialog.presses();
    let buttons: Vec<Span<'static>> = presses
        .iter()
        .enumerate()
        .map(|(at, (_, label))| button(label, at == dialog.at && !dialog.busy, palette))
        .collect();
    let mut foot = vec![Line::raw("")];
    if let Some(error) = &dialog.error {
        for row in wrap_plain(&format!("▲ {error}"), inner) {
            foot.push(text_line(row, palette));
        }
    } else if dialog.busy {
        foot.push(muted_line("Saving your answer…", palette));
    }
    // One row, or one for each where they do not fit beside each other.
    let together: usize = buttons.iter().map(|button| button.width() + 2).sum();
    if together <= inner + 2 {
        let mut row = Vec::new();
        for button in buttons {
            row.push(button);
            row.push(Span::raw("  "));
        }
        foot.push(Line::from(row));
    } else {
        foot.extend(buttons.into_iter().map(Line::from));
    }
    let foot_rows = u16::try_from(foot.len()).unwrap_or(u16::MAX);
    let height = u16::try_from(body.len())
        .unwrap_or(u16::MAX)
        .saturating_add(foot_rows)
        .saturating_add(4)
        .min(area.height.saturating_sub(1));
    let popup = centered(width, height, area);
    frame.render_widget(Clear, popup);
    let bot = dialog
        .approval
        .ask
        .as_ref()
        .map_or("", |ask| ask.bot_name.as_str());
    let title = fit(
        &clean(&format!("{} wants to ask {bot}", dialog.asker)),
        inner,
    );
    let block = popup_block(format!(" {title} "), palette);
    let place = inset(block.inner(popup));
    frame.render_widget(block, popup);
    let foot_rows = foot_rows.min(place.height);
    let mut text = Rect::new(
        place.x,
        place.y,
        place.width,
        place.height.saturating_sub(foot_rows),
    );
    // Text that goes on below the edge says so, so nobody allows what he has not seen.
    if body.len() > usize::from(text.height) && text.height > 1 {
        text.height -= 1;
        let end = dialog.reading.top.saturating_add(usize::from(text.height)) >= body.len();
        paint_on(
            frame,
            Rect::new(text.x, text.y + text.height, text.width, 1),
            vec![muted_line(
                if end {
                    "PgUp goes back up."
                } else {
                    "There is more. PgDn shows it."
                },
                palette,
            )],
            0,
            palette.raised_bg,
        );
    }
    let shown = dialog.reading.window(body, text.height);
    paint_on(frame, text, shown, 0, palette.raised_bg);
    paint_on(
        frame,
        Rect::new(
            place.x,
            place.y + place.height - foot_rows,
            place.width,
            foot_rows,
        ),
        foot,
        0,
        palette.raised_bg,
    );
}

// ---- Settings: who may ask whom --------------------------------------------------------

const CHANGED_ELSEWHERE: &str = "This was changed on another device. You see it as it is now. Choose again if you still want to.";

/// What Settings knows of it.
#[derive(Debug, Clone, Default)]
pub struct Rules {
    pub load: Load<HandoffSettings>,
    /// A change is on its way, or the state after a conflict.
    pub busy: bool,
    pub note: Option<String>,
    /// For the words of the question before a pair is removed.
    pub names: HashMap<AgentId, String>,
}

pub fn mode_words(mode: HandoffMode) -> (&'static str, &'static str) {
    match mode {
        HandoffMode::Off => ("Off", "Agents do not ask each other for work."),
        HandoffMode::Team => (
            "Its team",
            "An agent may ask the agents below it and in its own team. Before it asks any other agent, you are asked.",
        ),
        HandoffMode::Company => (
            "Anyone in the company",
            "An agent may ask any other agent, and you are not asked.",
        ),
    }
}

fn held_words(held: i64) -> String {
    match held {
        0 => "Its results wait until you resume.".into(),
        1 => "1 result waits for you to resume.".into(),
        more => format!("{more} results wait for you to resume."),
    }
}

impl Settings {
    fn rules_from(&self) -> Option<(CompanyId, &HandoffSettings)> {
        let (company_id, _) = self.export_company.as_ref()?;
        Some((company_id.clone(), self.handoffs.load.data.as_ref()?))
    }

    /// What the section asks for, once.
    pub(crate) fn rules_open(&mut self) -> Option<SettingsCall> {
        let (company_id, _) = self.export_company.as_ref()?;
        let company_id = company_id.clone();
        self.handoffs.load.begin();
        Some(SettingsCall::Handoffs(RulesCall::Load(company_id)))
    }

    pub(crate) fn rules_key(&mut self, code: KeyCode) -> Option<SettingsEffect> {
        let (company_id, now) = self.rules_from()?;
        let (revision, mode, paused) = (now.revision, now.mode, now.paused);
        let pairs = now.pairs.clone();
        // The first place is the top of the page, and the pairs come after it.
        if self.walk(code, pairs.len().max(1) + 1) {
            return Some(SettingsEffect::Handled);
        }
        let change = |mode, paused| {
            RulesCall::Change(HandoffsConfigureParams {
                company_id: company_id.clone(),
                mode,
                paused,
                expected_revision: revision,
            })
        };
        let call = match code {
            KeyCode::Char('o') if mode != HandoffMode::Off => change(Some(HandoffMode::Off), None),
            KeyCode::Char('t') if mode != HandoffMode::Team => {
                change(Some(HandoffMode::Team), None)
            }
            KeyCode::Char('n') if mode != HandoffMode::Company => {
                change(Some(HandoffMode::Company), None)
            }
            KeyCode::Char('p') => change(None, Some(!paused)),
            KeyCode::Char('x') => {
                let chosen = self.index.checked_sub(1).and_then(|at| pairs.get(at));
                if let Some(pair) = chosen.filter(|_| !self.handoffs.busy) {
                    self.ask_to_remove(company_id, pair, revision);
                } else if !pairs.is_empty() {
                    return Some(SettingsEffect::Notice("Choose a pair with j first.".into()));
                }
                return Some(SettingsEffect::Handled);
            }
            KeyCode::Char('o' | 't' | 'n') => return Some(SettingsEffect::Handled),
            _ => return None,
        };
        self.latch = Some(code);
        if self.handoffs.busy {
            return Some(SettingsEffect::Handled);
        }
        self.handoffs.busy = true;
        self.handoffs.note = None;
        Some(SettingsEffect::Calls(vec![SettingsCall::Handoffs(call)]))
    }

    fn ask_to_remove(&mut self, company_id: CompanyId, pair: &HandoffPair, revision: i64) {
        let name = |id: &AgentId| {
            self.handoffs
                .names
                .get(id)
                .map_or_else(|| "An agent".into(), |name| clean(name))
        };
        let (from, to) = (name(&pair.from_id), name(&pair.to_id));
        self.overlay = Some(Overlay::Confirm(Confirm::new(
            ConfirmKind::RemovePair(HandoffsRevokeParams {
                company_id,
                from_id: pair.from_id.clone(),
                to_id: pair.to_id.clone(),
                expected_revision: revision,
            }),
            "Remove this pair?",
            format!(
                "You are asked again before {from} asks {to}. Work that was started already goes on."
            ),
            "Remove",
            "Removing…",
        )));
    }

    /// The answer to a look or a change, and what to ask next.
    pub(crate) fn rules_answer(&mut self, answer: RulesResult) -> Option<SettingsCall> {
        let RulesResult {
            company_id,
            changed,
            result,
        } = answer;
        if self
            .export_company
            .as_ref()
            .is_none_or(|(id, _)| *id != company_id)
        {
            return None;
        }
        self.handoffs.busy = false;
        match result {
            Ok(now) => {
                if changed {
                    self.close_overlay();
                }
                // An answer that was overtaken says less than what is there.
                let newest = self
                    .handoffs
                    .load
                    .data
                    .as_ref()
                    .is_none_or(|known| known.revision <= now.revision);
                self.handoffs.load.done(
                    Ok(if newest {
                        now
                    } else {
                        self.handoffs.load.data.clone().unwrap_or(now)
                    }),
                    "this setting",
                );
                let pairs = self
                    .handoffs
                    .load
                    .data
                    .as_ref()
                    .map_or(0, |now| now.pairs.len());
                if self.section == crate::settings::Section::Handoffs {
                    crate::keys::clamp_index(&mut self.index, pairs.max(1) + 1);
                }
                None
            }
            // Nothing was changed. He sees the new state first and presses again.
            Err((Some(ErrorCode::Conflict), _)) if changed => {
                self.close_overlay();
                self.handoffs.note = Some(CHANGED_ELSEWHERE.into());
                let next = self.rules_open();
                self.handoffs.busy = next.is_some();
                next
            }
            Err((_, message)) if changed => {
                let words = if message.trim().is_empty() {
                    "Could not save the setting.".to_owned()
                } else {
                    message
                };
                if self.overlay.is_some() {
                    self.fail_overlay(&words);
                } else {
                    self.handoffs.note = Some(words);
                }
                None
            }
            Err((_, message)) => {
                self.handoffs.load.done(Err(message), "this setting");
                None
            }
        }
    }
}

pub(crate) fn draw_rules(
    lines: &mut Vec<Line<'static>>,
    app: &AppState,
    width: usize,
    palette: &Palette,
) -> usize {
    let rules = &app.settings.handoffs;
    let say = |lines: &mut Vec<Line<'static>>, words: &str| {
        lines.extend(wrapped(words, width, palette));
    };
    say(
        lines,
        "An agent can give another one work and get the result back. Whom may it ask without your yes?",
    );
    lines.push(Line::raw(""));
    if let Some(error) = &rules.load.error {
        for row in wrap_plain(&format!("▲ {error}"), width) {
            lines.push(Line::styled(row, amber_style(palette)));
        }
        lines.push(muted_line("r Try again", palette));
    }
    let Some(now) = &rules.load.data else {
        if rules.load.error.is_none() {
            lines.push(muted_line("Loading…", palette));
        }
        return 0;
    };
    if let Some(note) = &rules.note {
        for row in wrap_plain(note, width) {
            lines.push(text_line(row, palette));
        }
        lines.push(Line::raw(""));
    }
    for (key, mode) in [
        ('o', HandoffMode::Off),
        ('t', HandoffMode::Team),
        ('n', HandoffMode::Company),
    ] {
        let (name, detail) = mode_words(mode);
        let chosen = now.mode == mode;
        let mark = if chosen { "[x]" } else { "[ ]" };
        let row = format!("{key}  {mark} {name}");
        lines.push(if chosen {
            bold(&row, palette)
        } else {
            text_line(row, palette)
        });
        for row in wrap_plain(detail, width.saturating_sub(7)) {
            lines.push(muted_line(format!("       {row}"), palette));
        }
    }
    lines.push(Line::raw(""));
    say(
        lines,
        "You are always asked before work goes to your own script or web service, when an agent with low trust asks, and for an agent that works on its own. Whatever you choose, an outside action through zerohead in such work waits for your approval.",
    );
    lines.push(Line::raw(""));
    lines.push(bold(
        if now.paused { "Paused" } else { "Pause all" },
        palette,
    ));
    if now.paused {
        say(
            lines,
            &format!(
                "No agent asks another one now. Work that was under way goes on to its end. {} p resumes.",
                held_words(now.held)
            ),
        );
    } else {
        say(
            lines,
            "p pauses all of it. No agent can ask another one then. Work under way goes on to its end, and its results wait until you resume.",
        );
    }
    lines.push(Line::raw(""));
    lines.push(bold("Always allowed", palette));
    if now.pairs.is_empty() {
        say(
            lines,
            "Nobody yet. An agent is added when you answer its question with Always allow.",
        );
        return if app.settings.index == 0 {
            0
        } else {
            lines.len() - 1
        };
    }
    if now.mode == HandoffMode::Off {
        say(lines, "These do not count while this is off.");
    }
    let name = |id: &AgentId| {
        app.company_data
            .known()
            .find(|agent| &agent.id == id)
            .map_or_else(|| "An agent".into(), |agent| clean(&agent.name))
    };
    let mut chosen = 0;
    for (at, pair) in now.pairs.iter().enumerate() {
        let is_chosen = at + 1 == app.settings.index;
        let mark = if is_chosen {
            chosen = lines.len();
            "▸ "
        } else {
            "  "
        };
        let row = fit(
            &format!(
                "{mark}{} may ask {}",
                name(&pair.from_id),
                name(&pair.to_id)
            ),
            width,
        );
        lines.push(if is_chosen {
            bold(&row, palette)
        } else {
            text_line(row, palette)
        });
    }
    chosen
}

#[cfg(test)]
#[path = "handoffs_tests.rs"]
mod tests;
