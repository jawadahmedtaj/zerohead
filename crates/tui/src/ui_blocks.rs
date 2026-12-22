//! Schema-driven interactive UI blocks in the terminal UI (`plan/46` Phase 1, API level 64):
//! - Terminal-safe rendering for all 5 block kinds (`DecisionCard`, `ActionProposal`,
//!   `EntitySnapshot`, `MetricTable`, `ChecklistCard`) across Tasks, Inbox, Assistants, and
//!   Standalone Chat
//! - One-colour rule: amber (`palette.light`) ONLY while a `DecisionCard` or `ActionProposal`
//!   is `Active`
//! - Interactive `u` overlay supporting form submission, multi-step proposal selection,
//!   optimistic-concurrency drift confirmation (`Confirm`), dismissal (`Confirm`), and
//!   interactive checklist toggling

use std::collections::{BTreeMap, BTreeSet};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph, Wrap};
use zerohead_core::{
    ActionProposalExecutionResult, Agent, CompanyId, CompanyPolicyField, Connector, DecisionAnswer,
    DecisionAnswers, DecisionField, EntityRef, ProposedAction, ProposedActionStepStatus,
    RoutineSchedule, Run, RunStatus, StandaloneChatId, StandaloneChatResolveUiBlockParams,
    StandaloneChatUiBlockAction, StandaloneChatUiBlockRecord, Task, TaskStatus, Team,
    UiBlockAction, UiBlockDriftSummary, UiBlockId, UiBlockPayload, UiBlockRecord,
    UiBlockResolution, UiBlockStatus, UiBlocksListParams, UiBlocksResolveParams,
    UiBlocksResolveResult, UiBlocksToggleCheckParams, Weekday,
};

use crate::attachments::sanitize_terminal_text;
use crate::client::RpcClient;
use crate::confirm::{Confirm, ConfirmKey};
use crate::state::CompanyData;
use crate::theme::Palette;

pub const UI_BLOCKS_API_LEVEL: u32 = zerohead_core::UI_BLOCKS_API_LEVEL;

const DEFAULT_TEXT_MAX_LEN: usize = 2000;

/// Upserts a company UI block into a sorted list (`created_at` ascending, then `id`).
pub fn upsert_company_block(list: &mut Vec<UiBlockRecord>, block: UiBlockRecord) {
    if let Some(slot) = list.iter_mut().find(|b| b.id == block.id) {
        *slot = block;
    } else {
        list.push(block);
    }
    list.sort_by(|a, b| {
        a.created_at
            .cmp(&b.created_at)
            .then_with(|| a.id.cmp(&b.id))
    });
}

/// Upserts a standalone chat UI block into a sorted list (`created_at` ascending, then `id`).
pub fn upsert_standalone_block(
    list: &mut Vec<StandaloneChatUiBlockRecord>,
    block: StandaloneChatUiBlockRecord,
) {
    if let Some(slot) = list.iter_mut().find(|b| b.id == block.id) {
        *slot = block;
    } else {
        list.push(block);
    }
    list.sort_by(|a, b| {
        a.created_at
            .cmp(&b.created_at)
            .then_with(|| a.id.cmp(&b.id))
    });
}

#[derive(Debug, Clone, PartialEq)]
pub enum UiBlockTarget {
    Company {
        company_id: CompanyId,
        block: Box<UiBlockRecord>,
    },
    StandaloneChat {
        chat_id: StandaloneChatId,
        block: Box<StandaloneChatUiBlockRecord>,
    },
}

impl UiBlockTarget {
    pub fn id(&self) -> &UiBlockId {
        match self {
            Self::Company { block, .. } => &block.id,
            Self::StandaloneChat { block, .. } => &block.id,
        }
    }

    pub fn status(&self) -> UiBlockStatus {
        match self {
            Self::Company { block, .. } => block.status,
            Self::StandaloneChat { block, .. } => block.status,
        }
    }

    pub fn payload(&self) -> &UiBlockPayload {
        match self {
            Self::Company { block, .. } => &block.payload,
            Self::StandaloneChat { block, .. } => &block.payload,
        }
    }

    pub fn is_interactive(&self) -> bool {
        if self.status() != UiBlockStatus::Active {
            return false;
        }
        match self.payload() {
            UiBlockPayload::DecisionCard { .. } => true,
            UiBlockPayload::ActionProposal { .. } => matches!(self, Self::Company { .. }),
            UiBlockPayload::ChecklistCard { interactive, .. } => *interactive,
            UiBlockPayload::EntitySnapshot { .. } | UiBlockPayload::MetricTable { .. } => false,
        }
    }

    pub fn title(&self) -> String {
        match self.payload() {
            UiBlockPayload::DecisionCard { title, .. }
            | UiBlockPayload::ActionProposal { title, .. }
            | UiBlockPayload::MetricTable { title, .. }
            | UiBlockPayload::ChecklistCard { title, .. } => sanitize_terminal_text(title),
            UiBlockPayload::EntitySnapshot { title, .. } => title
                .as_deref()
                .map(sanitize_terminal_text)
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| "Entity snapshot".into()),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum UiBlockCall {
    ListCompany {
        params: UiBlocksListParams,
        scope: UiBlockListScope,
    },
    ResolveCompany(UiBlocksResolveParams),
    ToggleCompanyCheck(UiBlocksToggleCheckParams),
    ListStandalone(StandaloneChatId),
    ResolveStandalone(StandaloneChatResolveUiBlockParams),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UiBlockListScope {
    Task(zerohead_core::TaskId),
    Inbox,
    AssistantThread(zerohead_core::TaskId),
}

#[derive(Debug, Clone)]
pub enum UiBlockResult {
    CompanyList {
        company_id: CompanyId,
        scope: UiBlockListScope,
        result: Result<Vec<UiBlockRecord>, String>,
    },
    CompanyResolved {
        company_id: CompanyId,
        block_id: UiBlockId,
        action: UiBlockAction,
        result: Result<UiBlocksResolveResult, String>,
    },
    CompanyCheckToggled {
        company_id: CompanyId,
        block_id: UiBlockId,
        result: Result<UiBlockRecord, String>,
    },
    StandaloneList {
        chat_id: StandaloneChatId,
        result: Result<Vec<StandaloneChatUiBlockRecord>, String>,
    },
    StandaloneResolved {
        chat_id: StandaloneChatId,
        block_id: UiBlockId,
        action: StandaloneChatUiBlockAction,
        result: Result<StandaloneChatUiBlockRecord, String>,
    },
}

pub async fn execute(client: &RpcClient, call: UiBlockCall) -> UiBlockResult {
    match call {
        UiBlockCall::ListCompany { params, scope } => {
            let company_id = params.company_id.clone();
            let result = client
                .call::<_, Vec<UiBlockRecord>>("ui_blocks.list", &params)
                .await
                .map_err(|e| e.to_string());
            UiBlockResult::CompanyList {
                company_id,
                scope,
                result,
            }
        }
        UiBlockCall::ResolveCompany(params) => {
            let company_id = params.company_id.clone();
            let block_id = params.block_id.clone();
            let action = params.action;
            let result = client
                .call::<_, UiBlocksResolveResult>("ui_blocks.resolve", &params)
                .await
                .map_err(|e| e.to_string());
            UiBlockResult::CompanyResolved {
                company_id,
                block_id,
                action,
                result,
            }
        }
        UiBlockCall::ToggleCompanyCheck(params) => {
            let company_id = params.company_id.clone();
            let block_id = params.block_id.clone();
            let result = client
                .call::<_, UiBlockRecord>("ui_blocks.toggle_check", &params)
                .await
                .map_err(|e| e.to_string());
            UiBlockResult::CompanyCheckToggled {
                company_id,
                block_id,
                result,
            }
        }
        UiBlockCall::ListStandalone(chat_id) => {
            let result = client
                .call::<_, Vec<StandaloneChatUiBlockRecord>>(
                    "standalone_chat.ui_blocks",
                    &zerohead_core::StandaloneChatUiBlocksParams {
                        chat_id: chat_id.clone(),
                    },
                )
                .await
                .map_err(|e| e.to_string());
            UiBlockResult::StandaloneList { chat_id, result }
        }
        UiBlockCall::ResolveStandalone(params) => {
            let chat_id = params.chat_id.clone();
            let block_id = params.block_id.clone();
            let action = params.action;
            let result = client
                .call::<_, StandaloneChatUiBlockRecord>("standalone_chat.resolve_ui_block", &params)
                .await
                .map_err(|e| e.to_string());
            UiBlockResult::StandaloneResolved {
                chat_id,
                block_id,
                action,
                result,
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UiBlockConfirmKind {
    Dismiss,
    ForceApplyDrift { selected: Vec<u32> },
}

#[derive(Debug, Clone, PartialEq)]
pub enum DecisionFieldState {
    SingleChoice {
        key: String,
        label: String,
        options: Vec<(String, String, Option<String>)>,
        selected: Option<usize>,
        required: bool,
    },
    MultiChoice {
        key: String,
        label: String,
        options: Vec<(String, String, Option<String>)>,
        cursor: usize,
        selected: BTreeSet<usize>,
        required: bool,
    },
    Text {
        key: String,
        label: String,
        value: String,
        max_len: usize,
        required: bool,
    },
    Toggle {
        key: String,
        label: String,
        value: bool,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum UiBlockEditor {
    DecisionForm {
        fields: Vec<DecisionFieldState>,
        focus: usize,
        submit_label: String,
    },
    ProposalSelect {
        selected: BTreeSet<usize>,
        cursor: usize,
        op_count: usize,
        drift: Option<UiBlockDriftSummary>,
    },
    Checklist {
        cursor: usize,
        item_count: usize,
    },
}

#[derive(Debug, Clone, Default)]
pub struct UiBlockOverlay {
    pub open: bool,
    pub targets: Vec<UiBlockTarget>,
    pub picked: usize,
    pub editor: Option<UiBlockEditor>,
    pub confirm: Option<Confirm<UiBlockConfirmKind>>,
    pub submitting: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum UiBlockOverlayEffect {
    Consumed,
    Call(UiBlockCall),
    NotOpen,
}

impl UiBlockOverlay {
    pub fn open_for(&mut self, targets: Vec<UiBlockTarget>) -> bool {
        let interactive: Vec<UiBlockTarget> = targets
            .into_iter()
            .filter(UiBlockTarget::is_interactive)
            .collect();
        if interactive.is_empty() {
            return false;
        }
        self.open = true;
        self.targets = interactive;
        self.picked = 0;
        self.confirm = None;
        self.submitting = false;
        self.error = None;
        if self.targets.len() == 1 {
            self.editor = Some(build_editor(&self.targets[0]));
        } else {
            self.editor = None;
        }
        true
    }

    pub fn close(&mut self) {
        self.open = false;
        self.targets.clear();
        self.picked = 0;
        self.editor = None;
        self.confirm = None;
        self.submitting = false;
        self.error = None;
    }

    pub fn is_capturing_text(&self) -> bool {
        if !self.open {
            return false;
        }
        if self.confirm.is_some() {
            return false;
        }
        matches!(
            &self.editor,
            Some(UiBlockEditor::DecisionForm { fields, focus, .. })
                if matches!(fields.get(*focus), Some(DecisionFieldState::Text { .. }))
        )
    }

    pub fn sync_company_block(&mut self, block: &UiBlockRecord) {
        if !self.open {
            return;
        }
        for target in &mut self.targets {
            if let UiBlockTarget::Company {
                block: existing, ..
            } = target
                && existing.id == block.id
            {
                **existing = block.clone();
            }
        }
        if let Some(current) = self.targets.get(self.picked)
            && current.id() == &block.id
            && block.status != UiBlockStatus::Active
        {
            self.close();
        }
    }

    pub fn sync_standalone_block(&mut self, block: &StandaloneChatUiBlockRecord) {
        if !self.open {
            return;
        }
        for target in &mut self.targets {
            if let UiBlockTarget::StandaloneChat {
                block: existing, ..
            } = target
                && existing.id == block.id
            {
                **existing = block.clone();
            }
        }
        if let Some(current) = self.targets.get(self.picked)
            && current.id() == &block.id
            && block.status != UiBlockStatus::Active
        {
            self.close();
        }
    }

    pub fn apply_result(&mut self, result: &UiBlockResult) {
        if !self.open {
            return;
        }
        match result {
            UiBlockResult::CompanyResolved {
                block_id, result, ..
            } => {
                if self
                    .targets
                    .get(self.picked)
                    .is_none_or(|t| t.id() != block_id)
                {
                    return;
                }
                self.submitting = false;
                match result {
                    Ok(res) if res.drifted => {
                        let summary = res.drift.clone().unwrap_or(UiBlockDriftSummary {
                            entries: Vec::new(),
                        });
                        let selected = match &mut self.editor {
                            Some(UiBlockEditor::ProposalSelect {
                                selected, drift, ..
                            }) => {
                                *drift = Some(summary.clone());
                                selected.iter().map(|&i| i as u32).collect()
                            }
                            _ => Vec::new(),
                        };
                        let body = format_drift_body(&summary);
                        self.confirm = Some(Confirm::new(
                            UiBlockConfirmKind::ForceApplyDrift { selected },
                            "Records changed — apply anyway?",
                            body,
                            "Apply anyway",
                            "Applying…",
                        ));
                    }
                    Ok(res) => {
                        self.confirm = None;
                        self.sync_company_block(&res.block);
                        if res.block.status != UiBlockStatus::Active {
                            self.close();
                        }
                    }
                    Err(err) => {
                        if let Some(confirm) = &mut self.confirm {
                            confirm.fail(err);
                        } else {
                            self.error = Some(err.clone());
                        }
                    }
                }
            }
            UiBlockResult::CompanyCheckToggled {
                block_id, result, ..
            } => {
                if self
                    .targets
                    .get(self.picked)
                    .is_none_or(|t| t.id() != block_id)
                {
                    return;
                }
                self.submitting = false;
                match result {
                    Ok(block) => self.sync_company_block(block),
                    Err(err) => self.error = Some(err.clone()),
                }
            }
            UiBlockResult::StandaloneResolved {
                block_id, result, ..
            } => {
                if self
                    .targets
                    .get(self.picked)
                    .is_none_or(|t| t.id() != block_id)
                {
                    return;
                }
                self.submitting = false;
                match result {
                    Ok(block) => {
                        self.confirm = None;
                        self.sync_standalone_block(block);
                        if block.status != UiBlockStatus::Active {
                            self.close();
                        }
                    }
                    Err(err) => {
                        if let Some(confirm) = &mut self.confirm {
                            confirm.fail(err);
                        } else {
                            self.error = Some(err.clone());
                        }
                    }
                }
            }
            UiBlockResult::CompanyList { .. } | UiBlockResult::StandaloneList { .. } => {}
        }
    }

    pub fn on_key(&mut self, key: KeyEvent) -> UiBlockOverlayEffect {
        if !self.open {
            return UiBlockOverlayEffect::NotOpen;
        }
        if let Some(mut confirm) = self.confirm.take() {
            match confirm.key(key) {
                ConfirmKey::Stay => {
                    self.confirm = Some(confirm);
                    return UiBlockOverlayEffect::Consumed;
                }
                ConfirmKey::Close => {
                    return UiBlockOverlayEffect::Consumed;
                }
                ConfirmKey::Send => {
                    let kind = confirm.kind.clone();
                    self.confirm = Some(confirm);
                    if let Some(target) = self.targets.get(self.picked) {
                        self.submitting = true;
                        match kind {
                            UiBlockConfirmKind::Dismiss => {
                                return UiBlockOverlayEffect::Call(dismiss_call(target));
                            }
                            UiBlockConfirmKind::ForceApplyDrift { selected } => {
                                if let UiBlockTarget::Company { company_id, block } = target {
                                    return UiBlockOverlayEffect::Call(
                                        UiBlockCall::ResolveCompany(UiBlocksResolveParams {
                                            company_id: company_id.clone(),
                                            block_id: block.id.clone(),
                                            action: UiBlockAction::Apply,
                                            answers: None,
                                            selected_op_indices: Some(selected),
                                            force_on_drift: Some(true),
                                        }),
                                    );
                                }
                            }
                        }
                    }
                    return UiBlockOverlayEffect::Consumed;
                }
            }
        }

        if self.submitting {
            return UiBlockOverlayEffect::Consumed;
        }

        // Picker mode when multiple interactive blocks exist
        if self.editor.is_none() {
            match key.code {
                KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('u') => self.close(),
                KeyCode::Up | KeyCode::Char('k') => {
                    self.picked = self.picked.saturating_sub(1);
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    if self.picked + 1 < self.targets.len() {
                        self.picked += 1;
                    }
                }
                KeyCode::Enter => {
                    if let Some(target) = self.targets.get(self.picked) {
                        self.editor = Some(build_editor(target));
                        self.error = None;
                    }
                }
                _ => {}
            }
            return UiBlockOverlayEffect::Consumed;
        }

        let Some(target) = self.targets.get(self.picked).cloned() else {
            self.close();
            return UiBlockOverlayEffect::Consumed;
        };

        let Some(mut editor) = self.editor.take() else {
            return UiBlockOverlayEffect::Consumed;
        };

        let effect = match &mut editor {
            UiBlockEditor::DecisionForm { fields, focus, .. } => handle_decision_key(
                key,
                fields,
                focus,
                &target,
                &mut self.confirm,
                &mut self.error,
            ),
            UiBlockEditor::ProposalSelect {
                selected,
                cursor,
                op_count,
                drift,
            } => handle_proposal_key(
                key,
                selected,
                cursor,
                *op_count,
                drift,
                &target,
                &mut self.confirm,
                &mut self.error,
            ),
            UiBlockEditor::Checklist { cursor, item_count } => {
                handle_checklist_key(key, cursor, *item_count, &target, &mut self.error)
            }
        };

        match effect {
            EditorOutcome::Close => {
                if self.targets.len() > 1 {
                    self.editor = None;
                    self.error = None;
                } else {
                    self.close();
                }
                UiBlockOverlayEffect::Consumed
            }
            EditorOutcome::Stay => {
                self.editor = Some(editor);
                UiBlockOverlayEffect::Consumed
            }
            EditorOutcome::Call(call) => {
                self.submitting = true;
                self.editor = Some(editor);
                UiBlockOverlayEffect::Call(call)
            }
        }
    }
}

enum EditorOutcome {
    Stay,
    Close,
    Call(UiBlockCall),
}

fn dismiss_call(target: &UiBlockTarget) -> UiBlockCall {
    match target {
        UiBlockTarget::Company { company_id, block } => {
            UiBlockCall::ResolveCompany(UiBlocksResolveParams {
                company_id: company_id.clone(),
                block_id: block.id.clone(),
                action: UiBlockAction::Dismiss,
                answers: None,
                selected_op_indices: None,
                force_on_drift: None,
            })
        }
        UiBlockTarget::StandaloneChat { chat_id, block } => {
            UiBlockCall::ResolveStandalone(StandaloneChatResolveUiBlockParams {
                chat_id: chat_id.clone(),
                block_id: block.id.clone(),
                action: StandaloneChatUiBlockAction::Dismiss,
                answers: None,
                item_index: None,
                checked: None,
            })
        }
    }
}

fn build_editor(target: &UiBlockTarget) -> UiBlockEditor {
    match target.payload() {
        UiBlockPayload::DecisionCard {
            fields,
            submit_label,
            ..
        } => {
            let states = fields
                .iter()
                .map(|field| match field {
                    DecisionField::SingleChoice {
                        key,
                        label,
                        options,
                        default_value,
                        required,
                    } => {
                        let selected = default_value
                            .as_ref()
                            .and_then(|def| options.iter().position(|o| &o.value == def));
                        DecisionFieldState::SingleChoice {
                            key: key.clone(),
                            label: sanitize_terminal_text(label),
                            options: options
                                .iter()
                                .map(|o| {
                                    (
                                        o.value.clone(),
                                        sanitize_terminal_text(&o.label),
                                        o.hint.as_deref().map(sanitize_terminal_text),
                                    )
                                })
                                .collect(),
                            selected,
                            required: *required,
                        }
                    }
                    DecisionField::MultiChoice {
                        key,
                        label,
                        options,
                        required,
                    } => DecisionFieldState::MultiChoice {
                        key: key.clone(),
                        label: sanitize_terminal_text(label),
                        options: options
                            .iter()
                            .map(|o| {
                                (
                                    o.value.clone(),
                                    sanitize_terminal_text(&o.label),
                                    o.hint.as_deref().map(sanitize_terminal_text),
                                )
                            })
                            .collect(),
                        cursor: 0,
                        selected: BTreeSet::new(),
                        required: *required,
                    },
                    DecisionField::Text {
                        key,
                        label,
                        max_len,
                        required,
                        ..
                    } => DecisionFieldState::Text {
                        key: key.clone(),
                        label: sanitize_terminal_text(label),
                        value: String::new(),
                        max_len: max_len.map(|n| n as usize).unwrap_or(DEFAULT_TEXT_MAX_LEN),
                        required: *required,
                    },
                    DecisionField::Toggle {
                        key,
                        label,
                        default_value,
                    } => DecisionFieldState::Toggle {
                        key: key.clone(),
                        label: sanitize_terminal_text(label),
                        value: *default_value,
                    },
                })
                .collect();
            UiBlockEditor::DecisionForm {
                fields: states,
                focus: 0,
                submit_label: submit_label
                    .as_deref()
                    .map(sanitize_terminal_text)
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "Send answer".into()),
            }
        }
        UiBlockPayload::ActionProposal { operations, .. } => UiBlockEditor::ProposalSelect {
            selected: (0..operations.len()).collect(),
            cursor: 0,
            op_count: operations.len(),
            drift: None,
        },
        UiBlockPayload::ChecklistCard { items, .. } => UiBlockEditor::Checklist {
            cursor: 0,
            item_count: items.len(),
        },
        UiBlockPayload::EntitySnapshot { .. } | UiBlockPayload::MetricTable { .. } => {
            UiBlockEditor::Checklist {
                cursor: 0,
                item_count: 0,
            }
        }
    }
}

fn handle_decision_key(
    key: KeyEvent,
    fields: &mut [DecisionFieldState],
    focus: &mut usize,
    target: &UiBlockTarget,
    confirm: &mut Option<Confirm<UiBlockConfirmKind>>,
    error: &mut Option<String>,
) -> EditorOutcome {
    let total_stops = fields.len() + 1; // fields + Submit button
    let on_text = matches!(fields.get(*focus), Some(DecisionFieldState::Text { .. }));

    if key.code == KeyCode::Esc {
        return EditorOutcome::Close;
    }

    if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('s') {
        return try_submit_decision(fields, target, error);
    }

    if !on_text && key.code == KeyCode::Char('d') {
        *confirm = Some(Confirm::new(
            UiBlockConfirmKind::Dismiss,
            "Dismiss this decision?",
            "No answer will be chosen.",
            "Dismiss",
            "Dismissing…",
        ));
        return EditorOutcome::Stay;
    }

    match key.code {
        KeyCode::Tab => {
            *focus = (*focus + 1) % total_stops;
            *error = None;
            return EditorOutcome::Stay;
        }
        KeyCode::BackTab => {
            *focus = if *focus == 0 {
                total_stops - 1
            } else {
                *focus - 1
            };
            *error = None;
            return EditorOutcome::Stay;
        }
        KeyCode::Down if !on_text => {
            if *focus + 1 < total_stops {
                *focus += 1;
            }
            return EditorOutcome::Stay;
        }
        KeyCode::Up if !on_text => {
            *focus = focus.saturating_sub(1);
            return EditorOutcome::Stay;
        }
        _ => {}
    }

    if *focus >= fields.len() {
        if matches!(key.code, KeyCode::Enter | KeyCode::Char(' ')) {
            return try_submit_decision(fields, target, error);
        }
        return EditorOutcome::Stay;
    }

    match &mut fields[*focus] {
        DecisionFieldState::SingleChoice {
            options, selected, ..
        } => match key.code {
            KeyCode::Left | KeyCode::Char('h') => {
                if !options.is_empty() {
                    *selected = Some(match *selected {
                        Some(0) | None => options.len() - 1,
                        Some(i) => i - 1,
                    });
                    *error = None;
                }
            }
            KeyCode::Right | KeyCode::Char('l') | KeyCode::Char(' ') => {
                if !options.is_empty() {
                    *selected = Some(match *selected {
                        None => 0,
                        Some(i) => (i + 1) % options.len(),
                    });
                    *error = None;
                }
            }
            KeyCode::Enter if *focus + 1 < total_stops => {
                *focus += 1;
            }
            _ => {}
        },
        DecisionFieldState::MultiChoice {
            options,
            cursor,
            selected,
            ..
        } => match key.code {
            KeyCode::Left | KeyCode::Char('h') => {
                *cursor = cursor.saturating_sub(1);
            }
            KeyCode::Right | KeyCode::Char('l') => {
                if *cursor + 1 < options.len() {
                    *cursor += 1;
                }
            }
            KeyCode::Char(' ') => {
                if *cursor < options.len() {
                    if !selected.remove(cursor) {
                        selected.insert(*cursor);
                    }
                    *error = None;
                }
            }
            KeyCode::Enter if *focus + 1 < total_stops => {
                *focus += 1;
            }
            _ => {}
        },
        DecisionFieldState::Text { value, max_len, .. } => match key.code {
            KeyCode::Backspace => {
                value.pop();
                *error = None;
            }
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                value.clear();
                *error = None;
            }
            KeyCode::Char(c)
                if !key.modifiers.contains(KeyModifiers::CONTROL)
                    && !key.modifiers.contains(KeyModifiers::ALT) =>
            {
                if value.chars().count() < *max_len {
                    value.push(c);
                    *error = None;
                }
            }
            KeyCode::Enter if *focus + 1 < total_stops => {
                *focus += 1;
            }
            _ => {}
        },
        DecisionFieldState::Toggle { value, .. } => match key.code {
            KeyCode::Char(' ') | KeyCode::Left | KeyCode::Right => {
                *value = !*value;
                *error = None;
            }
            KeyCode::Enter if *focus + 1 < total_stops => {
                *focus += 1;
            }
            _ => {}
        },
    }

    EditorOutcome::Stay
}

fn try_submit_decision(
    fields: &[DecisionFieldState],
    target: &UiBlockTarget,
    error: &mut Option<String>,
) -> EditorOutcome {
    let mut map = BTreeMap::new();
    for field in fields {
        match field {
            DecisionFieldState::SingleChoice {
                key,
                label,
                options,
                selected,
                required,
            } => {
                if let Some(idx) = selected
                    && let Some((val, _, _)) = options.get(*idx)
                {
                    map.insert(key.clone(), DecisionAnswer::Text(val.clone()));
                } else if *required {
                    *error = Some(format!("Choose an option for \"{label}\"."));
                    return EditorOutcome::Stay;
                }
            }
            DecisionFieldState::MultiChoice {
                key,
                label,
                options,
                selected,
                required,
                ..
            } => {
                let picked: Vec<String> = selected
                    .iter()
                    .filter_map(|&idx| options.get(idx).map(|(v, _, _)| v.clone()))
                    .collect();
                if picked.is_empty() {
                    if *required {
                        *error = Some(format!("Select at least one option for \"{label}\"."));
                        return EditorOutcome::Stay;
                    }
                } else {
                    map.insert(key.clone(), DecisionAnswer::Choices(picked));
                }
            }
            DecisionFieldState::Text {
                key,
                label,
                value,
                max_len,
                required,
            } => {
                let trimmed = value.trim();
                if trimmed.is_empty() {
                    if *required {
                        *error = Some(format!("Enter a response for \"{label}\"."));
                        return EditorOutcome::Stay;
                    }
                } else if value.chars().count() > *max_len {
                    *error = Some(format!(
                        "\"{label}\" must be {max_len} characters or fewer."
                    ));
                    return EditorOutcome::Stay;
                } else {
                    map.insert(key.clone(), DecisionAnswer::Text(trimmed.to_owned()));
                }
            }
            DecisionFieldState::Toggle { key, value, .. } => {
                map.insert(key.clone(), DecisionAnswer::Toggle(*value));
            }
        }
    }

    let answers = DecisionAnswers(map);
    let call = match target {
        UiBlockTarget::Company { company_id, block } => {
            UiBlockCall::ResolveCompany(UiBlocksResolveParams {
                company_id: company_id.clone(),
                block_id: block.id.clone(),
                action: UiBlockAction::Submit,
                answers: Some(answers),
                selected_op_indices: None,
                force_on_drift: None,
            })
        }
        UiBlockTarget::StandaloneChat { chat_id, block } => {
            UiBlockCall::ResolveStandalone(StandaloneChatResolveUiBlockParams {
                chat_id: chat_id.clone(),
                block_id: block.id.clone(),
                action: StandaloneChatUiBlockAction::Submit,
                answers: Some(answers),
                item_index: None,
                checked: None,
            })
        }
    };
    *error = None;
    EditorOutcome::Call(call)
}

#[allow(clippy::too_many_arguments)]
fn handle_proposal_key(
    key: KeyEvent,
    selected: &mut BTreeSet<usize>,
    cursor: &mut usize,
    op_count: usize,
    drift: &mut Option<UiBlockDriftSummary>,
    target: &UiBlockTarget,
    confirm: &mut Option<Confirm<UiBlockConfirmKind>>,
    error: &mut Option<String>,
) -> EditorOutcome {
    match key.code {
        KeyCode::Esc | KeyCode::Char('q') => EditorOutcome::Close,
        KeyCode::Up | KeyCode::Char('k') => {
            *cursor = cursor.saturating_sub(1);
            EditorOutcome::Stay
        }
        KeyCode::Down | KeyCode::Char('j') => {
            if *cursor + 1 < op_count {
                *cursor += 1;
            }
            EditorOutcome::Stay
        }
        KeyCode::Char(' ') => {
            if *cursor < op_count {
                if !selected.remove(cursor) {
                    selected.insert(*cursor);
                }
                *drift = None;
                *error = None;
            }
            EditorOutcome::Stay
        }
        KeyCode::Char('d') => {
            *confirm = Some(Confirm::new(
                UiBlockConfirmKind::Dismiss,
                "Dismiss this proposal?",
                "None of the proposed changes will be applied.",
                "Dismiss",
                "Dismissing…",
            ));
            EditorOutcome::Stay
        }
        KeyCode::Enter | KeyCode::Char('a') => {
            if selected.is_empty() {
                *error = Some("Select at least one change to apply.".into());
                return EditorOutcome::Stay;
            }
            if let UiBlockTarget::Company { company_id, block } = target {
                let indices: Vec<u32> = selected.iter().map(|&i| i as u32).collect();
                *error = None;
                return EditorOutcome::Call(UiBlockCall::ResolveCompany(UiBlocksResolveParams {
                    company_id: company_id.clone(),
                    block_id: block.id.clone(),
                    action: UiBlockAction::Apply,
                    answers: None,
                    selected_op_indices: Some(indices),
                    force_on_drift: None,
                }));
            }
            EditorOutcome::Stay
        }
        _ => EditorOutcome::Stay,
    }
}

fn handle_checklist_key(
    key: KeyEvent,
    cursor: &mut usize,
    item_count: usize,
    target: &UiBlockTarget,
    error: &mut Option<String>,
) -> EditorOutcome {
    match key.code {
        KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('u') => EditorOutcome::Close,
        KeyCode::Up | KeyCode::Char('k') => {
            *cursor = cursor.saturating_sub(1);
            EditorOutcome::Stay
        }
        KeyCode::Down | KeyCode::Char('j') => {
            if *cursor + 1 < item_count {
                *cursor += 1;
            }
            EditorOutcome::Stay
        }
        KeyCode::Char(' ') | KeyCode::Enter => {
            let UiBlockPayload::ChecklistCard { items, .. } = target.payload() else {
                return EditorOutcome::Stay;
            };
            let Some(item) = items.get(*cursor) else {
                return EditorOutcome::Stay;
            };
            let next_checked = !item.checked;
            let idx = *cursor as u32;
            *error = None;
            let call = match target {
                UiBlockTarget::Company { company_id, block } => {
                    UiBlockCall::ToggleCompanyCheck(UiBlocksToggleCheckParams {
                        company_id: company_id.clone(),
                        block_id: block.id.clone(),
                        item_index: idx,
                        checked: next_checked,
                    })
                }
                UiBlockTarget::StandaloneChat { chat_id, block } => {
                    UiBlockCall::ResolveStandalone(StandaloneChatResolveUiBlockParams {
                        chat_id: chat_id.clone(),
                        block_id: block.id.clone(),
                        action: StandaloneChatUiBlockAction::ToggleCheck,
                        answers: None,
                        item_index: Some(idx),
                        checked: Some(next_checked),
                    })
                }
            };
            EditorOutcome::Call(call)
        }
        _ => EditorOutcome::Stay,
    }
}

fn format_drift_body(drift: &UiBlockDriftSummary) -> String {
    if drift.entries.is_empty() {
        return "Referenced records changed since this proposal was prepared.".into();
    }
    let items: Vec<String> = drift
        .entries
        .iter()
        .map(|e| {
            let entity = sanitize_terminal_text(&e.entity);
            if e.missing {
                format!("{entity} no longer exists")
            } else {
                format!("{entity} was updated")
            }
        })
        .collect();
    format!("Changed since prepared: {}", items.join(", "))
}

pub fn describe_action(op: &ProposedAction, data: Option<&CompanyData>) -> String {
    let agent_name = |id: &str| -> String {
        data.and_then(|d| d.known().find(|a| a.id.as_str() == id))
            .map(|a| sanitize_terminal_text(&a.name))
            .unwrap_or_else(|| sanitize_terminal_text(id))
    };
    let team_name = |id: &str| -> String {
        data.and_then(|d| d.teams.iter().find(|t| t.id.as_str() == id))
            .map(|t| sanitize_terminal_text(&t.name))
            .unwrap_or_else(|| sanitize_terminal_text(id))
    };
    let task_name = |id: &str| -> String {
        data.and_then(|d| d.tasks.iter().find(|t| t.id.as_str() == id))
            .map(|t| format!("#{} {}", t.number, sanitize_terminal_text(&t.title)))
            .unwrap_or_else(|| sanitize_terminal_text(id))
    };
    let routine_name = |id: &str| -> String { sanitize_terminal_text(id) };
    let connector_name = |id: &str| -> String {
        data.and_then(|d| d.connectors.iter().find(|c| c.id.as_str() == id))
            .map(|c| sanitize_terminal_text(&c.name))
            .unwrap_or_else(|| sanitize_terminal_text(id))
    };

    match op {
        ProposedAction::CreateTeam { name, .. } => {
            format!("Create team {}", sanitize_terminal_text(name))
        }
        ProposedAction::CreateAgent {
            name, role, paused, ..
        } => {
            let suffix = if *paused { " (paused)" } else { "" };
            format!(
                "Hire agent {} — {}{suffix}",
                sanitize_terminal_text(name),
                sanitize_terminal_text(role)
            )
        }
        ProposedAction::UpdateAgent { agent_id, patch } => {
            let mut bits = Vec::new();
            if let Some(name) = &patch.name {
                bits.push(format!("rename to {}", sanitize_terminal_text(name)));
            }
            if let Some(role) = &patch.role {
                bits.push(format!("role {}", sanitize_terminal_text(role)));
            }
            if let Some(model) = &patch.model {
                bits.push(format!("model {}", sanitize_terminal_text(model)));
            }
            if let Some(paused) = patch.paused {
                bits.push(if paused { "pause" } else { "resume" }.into());
            }
            if bits.is_empty() {
                format!("Update agent {}", agent_name(agent_id.as_str()))
            } else {
                format!(
                    "Update agent {} ({})",
                    agent_name(agent_id.as_str()),
                    bits.join(", ")
                )
            }
        }
        ProposedAction::CreateTask { title, .. } => {
            format!("Create task: {}", sanitize_terminal_text(title))
        }
        ProposedAction::UpdateTask {
            task_id, status, ..
        } => {
            if let Some(st) = status {
                format!(
                    "Update task {} → {}",
                    task_name(task_id.as_str()),
                    task_status_label(*st)
                )
            } else {
                format!("Update task {}", task_name(task_id.as_str()))
            }
        }
        ProposedAction::CreateRoutine {
            name,
            schedule,
            assignee_agent_id,
            ..
        } => format!(
            "Create routine {} ({}, {})",
            sanitize_terminal_text(name),
            schedule_label(schedule),
            agent_name(assignee_agent_id.as_str())
        ),
        ProposedAction::ToggleRoutine { routine_id, paused } => format!(
            "{} routine {}",
            if *paused { "Pause" } else { "Resume" },
            routine_name(routine_id.as_str())
        ),
        ProposedAction::SetBudget {
            scope,
            target_id,
            monthly_limit_cents,
        } => {
            let who = match scope {
                zerohead_core::BudgetScope::Company => "company".to_owned(),
                zerohead_core::BudgetScope::Agent => target_id
                    .as_deref()
                    .map(&agent_name)
                    .unwrap_or_else(|| "agent".into()),
                zerohead_core::BudgetScope::Team => target_id
                    .as_deref()
                    .map(&team_name)
                    .unwrap_or_else(|| "team".into()),
            };
            format!("Set {who} budget to {}", format_cents(*monthly_limit_cents))
        }
        ProposedAction::ToggleConnectorTool {
            connector_id,
            tool_name,
            disabled,
        } => format!(
            "{} tool {} on {}",
            if *disabled { "Disable" } else { "Enable" },
            sanitize_terminal_text(tool_name),
            connector_name(connector_id.as_str())
        ),
        ProposedAction::UpdateCompanyPolicy { field, enabled } => {
            let name = match field {
                CompanyPolicyField::AgentsEditOwnInstructions => {
                    "agents editing their own instructions"
                }
                CompanyPolicyField::GranularConnectorAccess => "granular connector access",
            };
            format!("{} {name}", if *enabled { "Enable" } else { "Disable" })
        }
    }
}

fn format_cents(cents: i64) -> String {
    let neg = cents < 0;
    let abs = cents.unsigned_abs();
    let dollars = abs / 100;
    let rem = abs % 100;
    let sign = if neg { "-" } else { "" };
    if rem == 0 {
        format!("{sign}${dollars}/mo")
    } else {
        format!("{sign}${dollars}.{rem:02}/mo")
    }
}

fn schedule_label(schedule: &RoutineSchedule) -> String {
    match schedule {
        RoutineSchedule::Daily { at } => format!("daily at {} UTC", sanitize_terminal_text(at)),
        RoutineSchedule::Weekdays { days, at } => {
            let ds: Vec<&str> = days
                .iter()
                .map(|d| match d {
                    Weekday::Mon => "Mon",
                    Weekday::Tue => "Tue",
                    Weekday::Wed => "Wed",
                    Weekday::Thu => "Thu",
                    Weekday::Fri => "Fri",
                    Weekday::Sat => "Sat",
                    Weekday::Sun => "Sun",
                })
                .collect();
            format!("{} at {} UTC", ds.join(", "), sanitize_terminal_text(at))
        }
        RoutineSchedule::EveryHours { hours } => {
            if *hours == 1 {
                "every hour".into()
            } else {
                format!("every {hours}h")
            }
        }
    }
}

fn task_status_label(status: TaskStatus) -> &'static str {
    match status {
        TaskStatus::Backlog => "Backlog",
        TaskStatus::Todo => "To do",
        TaskStatus::InProgress => "In progress",
        TaskStatus::InReview => "In review",
        TaskStatus::Blocked => "Blocked",
        TaskStatus::Done => "Done",
        TaskStatus::Cancelled => "Cancelled",
    }
}

fn summarize_decision_resolution(
    fields: &[DecisionField],
    resolution: Option<&UiBlockResolution>,
) -> String {
    let Some(UiBlockResolution::Submit { answers }) = resolution else {
        return "Answered".into();
    };
    let mut parts = Vec::new();
    for field in fields {
        let key = match field {
            DecisionField::SingleChoice { key, .. }
            | DecisionField::MultiChoice { key, .. }
            | DecisionField::Text { key, .. }
            | DecisionField::Toggle { key, .. } => key,
        };
        if let Some(ans) = answers.0.get(key) {
            let text = match ans {
                DecisionAnswer::Text(s) => sanitize_terminal_text(s),
                DecisionAnswer::Choices(v) => v
                    .iter()
                    .map(|s| sanitize_terminal_text(s))
                    .collect::<Vec<_>>()
                    .join(", "),
                DecisionAnswer::Toggle(b) => if *b { "Yes" } else { "No" }.into(),
            };
            if !text.is_empty() {
                parts.push(text);
                if parts.len() >= 2 {
                    break;
                }
            }
        }
    }
    if parts.is_empty() {
        "Answered".into()
    } else {
        format!("Answered: {}", parts.join(" · "))
    }
}

fn summarize_proposal_receipt(result: &ActionProposalExecutionResult) -> String {
    let mut applied = 0usize;
    let mut approvals = 0usize;
    let mut failed = 0usize;
    for step in &result.steps {
        match step.status {
            ProposedActionStepStatus::Succeeded => {
                if step.approval_id.is_some() {
                    approvals += 1;
                } else {
                    applied += 1;
                }
            }
            ProposedActionStepStatus::Failed => failed += 1,
            ProposedActionStepStatus::Skipped => {}
        }
    }
    let mut parts = Vec::new();
    if applied > 0 {
        parts.push(format!(
            "Applied {applied} {}",
            if applied == 1 { "change" } else { "changes" }
        ));
    }
    if approvals > 0 {
        parts.push(format!(
            "{approvals} {} requested",
            if approvals == 1 {
                "approval"
            } else {
                "approvals"
            }
        ));
    }
    if failed > 0 {
        parts.push(format!("{failed} failed"));
    }
    if parts.is_empty() {
        "No changes applied".into()
    } else {
        parts.join(" · ")
    }
}

/// Renders one company UI block as ratatui lines for inline display inside Tasks, Inbox, or
/// Assistants detail views.
pub fn render_block_lines(
    block: &UiBlockRecord,
    data: Option<&CompanyData>,
    palette: &Palette,
) -> Vec<Line<'static>> {
    render_payload_lines(
        &block.payload,
        block.status,
        block.resolution.as_ref(),
        data,
        palette,
    )
}

/// Renders one standalone chat UI block as ratatui lines.
pub fn render_standalone_block_lines(
    block: &StandaloneChatUiBlockRecord,
    palette: &Palette,
) -> Vec<Line<'static>> {
    render_payload_lines(
        &block.payload,
        block.status,
        block.resolution.as_ref(),
        None,
        palette,
    )
}

fn render_payload_lines(
    payload: &UiBlockPayload,
    status: UiBlockStatus,
    resolution: Option<&UiBlockResolution>,
    data: Option<&CompanyData>,
    palette: &Palette,
) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    let bold_text = Style::default()
        .fg(palette.text)
        .add_modifier(Modifier::BOLD);
    let secondary = Style::default().fg(palette.text_secondary);
    let muted = Style::default().fg(palette.text_muted);
    let amber_bold = Style::default()
        .fg(palette.light)
        .add_modifier(Modifier::BOLD);

    match payload {
        UiBlockPayload::DecisionCard {
            title,
            summary,
            fields,
            ..
        } => {
            if status == UiBlockStatus::Active {
                lines.push(Line::from(vec![
                    Span::styled("● Decision needed: ", amber_bold),
                    Span::styled(sanitize_terminal_text(title), bold_text),
                ]));
                if let Some(sum) = summary {
                    lines.push(Line::from(Span::styled(
                        format!("  {}", sanitize_terminal_text(sum)),
                        secondary,
                    )));
                }
                for field in fields {
                    let label = match field {
                        DecisionField::SingleChoice { label, options, .. } => {
                            let opts: Vec<String> = options
                                .iter()
                                .map(|o| sanitize_terminal_text(&o.label))
                                .collect();
                            format!(
                                "  • {}: [{}]",
                                sanitize_terminal_text(label),
                                opts.join(" | ")
                            )
                        }
                        DecisionField::MultiChoice { label, options, .. } => {
                            let opts: Vec<String> = options
                                .iter()
                                .map(|o| sanitize_terminal_text(&o.label))
                                .collect();
                            format!(
                                "  • {}: ({})",
                                sanitize_terminal_text(label),
                                opts.join(", ")
                            )
                        }
                        DecisionField::Text { label, .. } => {
                            format!("  • {} (text)", sanitize_terminal_text(label))
                        }
                        DecisionField::Toggle {
                            label,
                            default_value,
                            ..
                        } => format!(
                            "  • {} [{}]",
                            sanitize_terminal_text(label),
                            if *default_value { "on" } else { "off" }
                        ),
                    };
                    lines.push(Line::from(Span::styled(label, secondary)));
                }
                lines.push(Line::from(Span::styled(
                    "  Press `u` to answer or dismiss",
                    muted,
                )));
            } else {
                let summary_line = match status {
                    UiBlockStatus::Resolved => summarize_decision_resolution(fields, resolution),
                    UiBlockStatus::Dismissed => "Dismissed".into(),
                    UiBlockStatus::Expired => "Expired".into(),
                    UiBlockStatus::Active => unreachable!(),
                };
                lines.push(Line::from(Span::styled(
                    format!("  {} — {summary_line}", sanitize_terminal_text(title)),
                    muted,
                )));
            }
        }
        UiBlockPayload::ActionProposal {
            title,
            rationale,
            operations,
            impact_notes,
        } => {
            if status == UiBlockStatus::Active {
                lines.push(Line::from(vec![
                    Span::styled("● Action proposal: ", amber_bold),
                    Span::styled(sanitize_terminal_text(title), bold_text),
                ]));
                if let Some(rat) = rationale {
                    lines.push(Line::from(Span::styled(
                        format!("  {}", sanitize_terminal_text(rat)),
                        secondary,
                    )));
                }
                for (i, op) in operations.iter().enumerate() {
                    lines.push(Line::from(Span::styled(
                        format!("  {}. {}", i + 1, describe_action(op, data)),
                        secondary,
                    )));
                }
                for note in impact_notes {
                    lines.push(Line::from(Span::styled(
                        format!("  Note: {}", sanitize_terminal_text(note)),
                        muted,
                    )));
                }
                lines.push(Line::from(Span::styled(
                    "  Press `u` to review and apply",
                    muted,
                )));
            } else {
                let receipt = match (status, resolution) {
                    (UiBlockStatus::Resolved, Some(UiBlockResolution::Apply { result })) => {
                        summarize_proposal_receipt(result)
                    }
                    (UiBlockStatus::Dismissed, _) => "Proposal dismissed".into(),
                    (UiBlockStatus::Expired, _) => "Proposal expired".into(),
                    _ => "Resolved".into(),
                };
                lines.push(Line::from(Span::styled(
                    format!("  {} — {receipt}", sanitize_terminal_text(title)),
                    muted,
                )));
            }
        }
        UiBlockPayload::EntitySnapshot { title, refs } => {
            let heading = title
                .as_deref()
                .map(sanitize_terminal_text)
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| "Snapshot".into());
            lines.push(Line::from(Span::styled(heading, bold_text)));
            for r in refs {
                lines.push(render_entity_ref_line(r, data, palette));
            }
        }
        UiBlockPayload::MetricTable {
            title,
            columns,
            rows,
            footnote,
        } => {
            lines.push(Line::from(Span::styled(
                sanitize_terminal_text(title),
                bold_text,
            )));
            let clean_cols: Vec<String> =
                columns.iter().map(|c| sanitize_terminal_text(c)).collect();
            let clean_rows: Vec<Vec<String>> = rows
                .iter()
                .map(|r| r.iter().map(|c| sanitize_terminal_text(c)).collect())
                .collect();
            let widths: Vec<usize> = (0..clean_cols.len())
                .map(|col| {
                    let h = clean_cols[col].chars().count();
                    let m = clean_rows
                        .iter()
                        .filter_map(|r| r.get(col))
                        .map(|s| s.chars().count())
                        .max()
                        .unwrap_or(0);
                    h.max(m).min(24)
                })
                .collect();
            let header = format_table_row(&clean_cols, &widths);
            lines.push(Line::from(Span::styled(format!("  {header}"), muted)));
            for row in &clean_rows {
                lines.push(Line::from(Span::styled(
                    format!("  {}", format_table_row(row, &widths)),
                    secondary,
                )));
            }
            if let Some(foot) = footnote {
                lines.push(Line::from(Span::styled(
                    format!("  {}", sanitize_terminal_text(foot)),
                    muted,
                )));
            }
        }
        UiBlockPayload::ChecklistCard {
            title,
            items,
            interactive,
        } => {
            let done = items.iter().filter(|i| i.checked).count();
            lines.push(Line::from(vec![
                Span::styled(sanitize_terminal_text(title), bold_text),
                Span::styled(format!(" ({done}/{})", items.len()), muted),
            ]));
            for item in items {
                let mark = if item.checked { "[x]" } else { "[ ]" };
                let mut text = format!("  {mark} {}", sanitize_terminal_text(&item.label));
                if let Some(note) = &item.note {
                    text.push_str(&format!(" — {}", sanitize_terminal_text(note)));
                }
                let style = if item.checked { muted } else { secondary };
                lines.push(Line::from(Span::styled(text, style)));
            }
            if *interactive && status == UiBlockStatus::Active {
                lines.push(Line::from(Span::styled(
                    "  Press `u` to toggle checklist items",
                    muted,
                )));
            }
        }
    }

    lines
}

fn format_table_row(cells: &[String], widths: &[usize]) -> String {
    widths
        .iter()
        .enumerate()
        .map(|(idx, &w)| {
            let raw = cells.get(idx).map(String::as_str).unwrap_or("");
            let clipped: String = raw.chars().take(w).collect();
            format!("{clipped:<width$}", width = w)
        })
        .collect::<Vec<_>>()
        .join("  ")
}

fn render_entity_ref_line(
    entity: &EntityRef,
    data: Option<&CompanyData>,
    palette: &Palette,
) -> Line<'static> {
    let secondary = Style::default().fg(palette.text_secondary);
    let muted = Style::default().fg(palette.text_muted);
    let water = Style::default().fg(palette.water);

    match entity {
        EntityRef::Agent { id } => {
            let agent: Option<&Agent> = data.and_then(|d| d.known().find(|a| a.id == *id));
            let running = data.is_some_and(|d| {
                d.runs.iter().any(|r: &Run| {
                    r.agent_id == *id && matches!(r.status, RunStatus::Running | RunStatus::Queued)
                })
            });
            let (name, state) = match agent {
                Some(a) => {
                    let s = if a.deleted_at.is_some() {
                        "Deleted".to_owned()
                    } else if a.archived_at.is_some() {
                        "Archived".to_owned()
                    } else if let Some(hold) = &a.hold_reason {
                        format!("Held: {}", sanitize_terminal_text(hold))
                    } else if running {
                        "Running".to_owned()
                    } else if a.status == zerohead_core::AgentStatus::Paused {
                        "Paused".to_owned()
                    } else {
                        "Idle".to_owned()
                    };
                    (sanitize_terminal_text(&a.name), s)
                }
                None => ("Agent".to_owned(), "Unavailable".to_owned()),
            };
            let mut spans = vec![Span::raw("  ")];
            if running {
                spans.push(Span::styled("● ", water));
            }
            spans.push(Span::styled(name, secondary));
            spans.push(Span::styled(format!(" · {state}"), muted));
            Line::from(spans)
        }
        EntityRef::Task { id } => {
            let task: Option<&Task> = data.and_then(|d| d.tasks.iter().find(|t| t.id == *id));
            let text = match task {
                Some(t) => format!(
                    "  #{} {} · {}",
                    t.number,
                    sanitize_terminal_text(&t.title),
                    task_status_label(t.status)
                ),
                None => "  Task · Unavailable".into(),
            };
            Line::from(Span::styled(text, secondary))
        }
        EntityRef::Team { id } => {
            let team: Option<&Team> = data.and_then(|d| d.teams.iter().find(|t| t.id == *id));
            let text = match team {
                Some(t) => {
                    let members = data
                        .map(|d| {
                            d.agents
                                .iter()
                                .filter(|a| a.team_id.as_ref() == Some(id))
                                .count()
                        })
                        .unwrap_or(0);
                    format!(
                        "  Team {} · {members} {}",
                        sanitize_terminal_text(&t.name),
                        if members == 1 { "agent" } else { "agents" }
                    )
                }
                None => "  Team · Unavailable".into(),
            };
            Line::from(Span::styled(text, secondary))
        }
        EntityRef::Routine { id } => Line::from(Span::styled(
            format!("  Routine {}", sanitize_terminal_text(id.as_str())),
            secondary,
        )),
        EntityRef::Connector { id } => {
            let conn: Option<&Connector> =
                data.and_then(|d| d.connectors.iter().find(|c| c.id == *id));
            let text = match conn {
                Some(c) => format!(
                    "  Connector {} · {}",
                    sanitize_terminal_text(&c.name),
                    if c.enabled { "Enabled" } else { "Disabled" }
                ),
                None => "  Connector · Unavailable".into(),
            };
            Line::from(Span::styled(text, secondary))
        }
        EntityRef::Budget { id } => {
            let budget = data.and_then(|d| d.budgets.budgets.iter().find(|b| b.id == *id));
            let text = match budget {
                Some(b) => format!(
                    "  Budget ({:?}) · limit ${}/mo",
                    b.scope,
                    b.limit_e7 / 10_000_000
                ),
                None => "  Budget · Unavailable".into(),
            };
            Line::from(Span::styled(text, secondary))
        }
    }
}

pub fn draw_overlay(
    frame: &mut Frame,
    area: Rect,
    overlay: &UiBlockOverlay,
    data: Option<&CompanyData>,
    palette: &Palette,
) {
    if !overlay.open {
        return;
    }

    let popup_w = area.width.saturating_sub(6).clamp(44, 76);
    let popup_h = area.height.saturating_sub(4).clamp(12, 24);
    let rect = Rect {
        x: area.x + area.width.saturating_sub(popup_w) / 2,
        y: area.y + area.height.saturating_sub(popup_h) / 2,
        width: popup_w,
        height: popup_h,
    };

    let mut lines: Vec<Line<'static>> = Vec::new();
    let bold_text = Style::default()
        .fg(palette.text)
        .add_modifier(Modifier::BOLD);
    let secondary = Style::default().fg(palette.text_secondary);
    let muted = Style::default().fg(palette.text_muted);
    let selected_style = Style::default()
        .fg(palette.text)
        .bg(palette.current_bg)
        .add_modifier(Modifier::BOLD);

    let title = match (&overlay.editor, overlay.targets.get(overlay.picked)) {
        (None, _) => "Interactive cards".to_owned(),
        (Some(_), Some(target)) => target.title(),
        (Some(_), None) => "Interactive card".to_owned(),
    };

    if let Some(editor) = &overlay.editor {
        match editor {
            UiBlockEditor::DecisionForm {
                fields,
                focus,
                submit_label,
            } => {
                for (idx, field) in fields.iter().enumerate() {
                    let focused = idx == *focus;
                    let prefix = if focused { "▸ " } else { "  " };
                    let label_style = if focused { selected_style } else { bold_text };
                    match field {
                        DecisionFieldState::SingleChoice {
                            label,
                            options,
                            selected,
                            required,
                            ..
                        } => {
                            let req = if *required { " *" } else { "" };
                            let current = selected
                                .and_then(|i| options.get(i))
                                .map(|(_, l, _)| l.as_str())
                                .unwrap_or("choose with ←/→");
                            lines.push(Line::from(vec![
                                Span::styled(format!("{prefix}{label}{req}: "), label_style),
                                Span::styled(format!("[{current}]"), secondary),
                            ]));
                        }
                        DecisionFieldState::MultiChoice {
                            label,
                            options,
                            cursor,
                            selected,
                            required,
                            ..
                        } => {
                            let req = if *required { " *" } else { "" };
                            lines.push(Line::from(Span::styled(
                                format!("{prefix}{label}{req} (←/→ move, Space toggle):"),
                                label_style,
                            )));
                            let opts: Vec<Span<'static>> = options
                                .iter()
                                .enumerate()
                                .flat_map(|(oi, (_, l, _))| {
                                    let mark = if selected.contains(&oi) { "[x]" } else { "[ ]" };
                                    let st = if focused && oi == *cursor {
                                        selected_style
                                    } else {
                                        secondary
                                    };
                                    vec![Span::raw("  "), Span::styled(format!("{mark} {l}"), st)]
                                })
                                .collect();
                            lines.push(Line::from(opts));
                        }
                        DecisionFieldState::Text {
                            label,
                            value,
                            max_len,
                            required,
                            ..
                        } => {
                            let req = if *required { " *" } else { "" };
                            let caret = if focused { "_" } else { "" };
                            lines.push(Line::from(vec![
                                Span::styled(format!("{prefix}{label}{req}: "), label_style),
                                Span::styled(format!("{value}{caret}"), secondary),
                                Span::styled(
                                    format!(" ({}/{max_len})", value.chars().count()),
                                    muted,
                                ),
                            ]));
                        }
                        DecisionFieldState::Toggle { label, value, .. } => {
                            let mark = if *value { "[x]" } else { "[ ]" };
                            lines.push(Line::from(Span::styled(
                                format!("{prefix}{mark} {label}"),
                                label_style,
                            )));
                        }
                    }
                }
                lines.push(Line::raw(""));
                let on_submit = *focus >= fields.len();
                lines.push(Line::from(Span::styled(
                    format!("  [ {} ]  (d Dismiss, Esc Close)", submit_label),
                    if on_submit { selected_style } else { secondary },
                )));
            }
            UiBlockEditor::ProposalSelect {
                selected, cursor, ..
            } => {
                if let Some(target) = overlay.targets.get(overlay.picked)
                    && let UiBlockPayload::ActionProposal {
                        operations,
                        impact_notes,
                        ..
                    } = target.payload()
                {
                    for (idx, op) in operations.iter().enumerate() {
                        let mark = if selected.contains(&idx) {
                            "[x]"
                        } else {
                            "[ ]"
                        };
                        let prefix = if idx == *cursor { "▸ " } else { "  " };
                        let style = if idx == *cursor {
                            selected_style
                        } else {
                            secondary
                        };
                        lines.push(Line::from(Span::styled(
                            format!("{prefix}{mark} {}", describe_action(op, data)),
                            style,
                        )));
                    }
                    if !impact_notes.is_empty() {
                        lines.push(Line::raw(""));
                        for note in impact_notes {
                            lines.push(Line::from(Span::styled(
                                format!("  Note: {}", sanitize_terminal_text(note)),
                                muted,
                            )));
                        }
                    }
                    lines.push(Line::raw(""));
                    lines.push(Line::from(Span::styled(
                        format!(
                            "  Space Toggle  Enter Apply {}  d Dismiss  Esc Close",
                            selected.len()
                        ),
                        muted,
                    )));
                }
            }
            UiBlockEditor::Checklist { cursor, .. } => {
                if let Some(target) = overlay.targets.get(overlay.picked)
                    && let UiBlockPayload::ChecklistCard { items, .. } = target.payload()
                {
                    for (idx, item) in items.iter().enumerate() {
                        let mark = if item.checked { "[x]" } else { "[ ]" };
                        let prefix = if idx == *cursor { "▸ " } else { "  " };
                        let style = if idx == *cursor {
                            selected_style
                        } else {
                            secondary
                        };
                        lines.push(Line::from(Span::styled(
                            format!("{prefix}{mark} {}", sanitize_terminal_text(&item.label)),
                            style,
                        )));
                    }
                    lines.push(Line::raw(""));
                    lines.push(Line::from(Span::styled(
                        "  j/k Move  Space Toggle  Esc Close",
                        muted,
                    )));
                }
            }
        }
    } else {
        for (idx, target) in overlay.targets.iter().enumerate() {
            let prefix = if idx == overlay.picked { "▸ " } else { "  " };
            let style = if idx == overlay.picked {
                selected_style
            } else {
                secondary
            };
            lines.push(Line::from(Span::styled(
                format!("{prefix}{}", target.title()),
                style,
            )));
        }
        lines.push(Line::raw(""));
        lines.push(Line::from(Span::styled(
            "  j/k Move  Enter Open  Esc Close",
            muted,
        )));
    }

    if overlay.submitting {
        lines.push(Line::raw(""));
        lines.push(Line::from(Span::styled("  Sending…", muted)));
    } else if let Some(err) = &overlay.error {
        lines.push(Line::raw(""));
        lines.push(Line::from(Span::styled(
            format!("  {}", sanitize_terminal_text(err)),
            Style::default().fg(palette.light),
        )));
    }

    frame.render_widget(Clear, rect);
    let widget = Paragraph::new(lines).wrap(Wrap { trim: false }).block(
        Block::default()
            .title(format!(" {title} "))
            .borders(Borders::ALL)
            .border_style(Style::default().fg(palette.line))
            .style(Style::default().bg(palette.raised_bg).fg(palette.text)),
    );
    frame.render_widget(widget, rect);

    if let Some(confirm) = &overlay.confirm {
        crate::confirm::render(frame, confirm, palette);
    }
}

pub fn overlay_keybar(overlay: &UiBlockOverlay) -> &'static str {
    if overlay.confirm.is_some() {
        return "←→ Choose  Enter Confirm  Esc Cancel";
    }
    match &overlay.editor {
        None => "j/k Move  Enter Open  Esc Close",
        Some(UiBlockEditor::DecisionForm { .. }) => {
            "Tab Field  ←/→/Space Edit  Ctrl+S Send  d Dismiss  Esc Close"
        }
        Some(UiBlockEditor::ProposalSelect { .. }) => {
            "j/k Move  Space Toggle  Enter Apply  d Dismiss  Esc Close"
        }
        Some(UiBlockEditor::Checklist { .. }) => "j/k Move  Space Toggle  Esc Close",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::ColorMode;
    use zerohead_core::{
        AgentId, ChecklistItem, ChoiceOption, CompanyId, RunId, TaskId, UiBlockDriftEntry,
        UiBlockKind,
    };

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn ctrl(c: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL)
    }

    fn sample_decision(status: UiBlockStatus) -> UiBlockRecord {
        UiBlockRecord {
            id: UiBlockId::from("blk-1"),
            company_id: CompanyId::from("c1"),
            run_id: RunId::from("r1"),
            task_id: Some(TaskId::from("t1")),
            comment_id: None,
            assistant_thread_id: None,
            assistant_message_id: None,
            agent_id: AgentId::from("a1"),
            inbox_item_id: None,
            state_hash: None,
            kind: UiBlockKind::DecisionCard,
            status,
            payload: UiBlockPayload::DecisionCard {
                title: "Choose region".into(),
                summary: Some("Pick target".into()),
                fields: vec![
                    DecisionField::SingleChoice {
                        key: "region".into(),
                        label: "Region".into(),
                        options: vec![
                            ChoiceOption {
                                value: "us".into(),
                                label: "US East".into(),
                                hint: None,
                            },
                            ChoiceOption {
                                value: "eu".into(),
                                label: "EU West".into(),
                                hint: None,
                            },
                        ],
                        default_value: None,
                        required: true,
                    },
                    DecisionField::Text {
                        key: "note".into(),
                        label: "Note".into(),
                        placeholder: None,
                        multiline: false,
                        max_len: Some(20),
                        required: false,
                    },
                    DecisionField::Toggle {
                        key: "canary".into(),
                        label: "Canary".into(),
                        default_value: true,
                    },
                ],
                submit_label: Some("Ship it".into()),
            },
            resolution: (status == UiBlockStatus::Resolved).then(|| UiBlockResolution::Submit {
                answers: DecisionAnswers(BTreeMap::from([(
                    "region".into(),
                    DecisionAnswer::Text("us".into()),
                )])),
            }),
            created_at: 100,
            resolved_at: (status != UiBlockStatus::Active).then_some(200),
        }
    }

    fn sample_proposal() -> UiBlockRecord {
        UiBlockRecord {
            id: UiBlockId::from("blk-prop"),
            company_id: CompanyId::from("c1"),
            run_id: RunId::from("r1"),
            task_id: Some(TaskId::from("t1")),
            comment_id: None,
            assistant_thread_id: None,
            assistant_message_id: None,
            agent_id: AgentId::from("a1"),
            inbox_item_id: None,
            state_hash: Some("h1".into()),
            kind: UiBlockKind::ActionProposal,
            status: UiBlockStatus::Active,
            payload: UiBlockPayload::ActionProposal {
                title: "Create QA".into(),
                rationale: Some("Coverage".into()),
                operations: vec![
                    ProposedAction::CreateTeam {
                        name: "QA".into(),
                        parent_team_id: None,
                        manager_agent_id: None,
                    },
                    ProposedAction::SetBudget {
                        scope: zerohead_core::BudgetScope::Company,
                        target_id: None,
                        monthly_limit_cents: 3000,
                    },
                ],
                impact_notes: vec!["Sets company budget to $30/mo".into()],
            },
            resolution: None,
            created_at: 100,
            resolved_at: None,
        }
    }

    #[test]
    fn renders_amber_only_when_active_and_plain_text_when_resolved() {
        let palette = Palette::for_state(ColorMode::TrueColor, None);
        let active_lines =
            render_block_lines(&sample_decision(UiBlockStatus::Active), None, &palette);
        assert!(
            active_lines[0]
                .spans
                .iter()
                .any(|s| s.style.fg == Some(palette.light))
        );

        let resolved_lines =
            render_block_lines(&sample_decision(UiBlockStatus::Resolved), None, &palette);
        assert!(
            resolved_lines
                .iter()
                .all(|l| l.spans.iter().all(|s| s.style.fg != Some(palette.light)))
        );
        let joined: String = resolved_lines[0]
            .spans
            .iter()
            .map(|s| s.content.as_ref())
            .collect();
        assert!(joined.contains("Answered: us"));
    }

    #[test]
    fn decision_overlay_validates_submits_and_dismisses() {
        let block = sample_decision(UiBlockStatus::Active);
        let mut overlay = UiBlockOverlay::default();
        assert!(overlay.open_for(vec![UiBlockTarget::Company {
            company_id: CompanyId::from("c1"),
            block: Box::new(block.clone()),
        }]));

        // Submitting before selecting required region fails validation
        assert_eq!(overlay.on_key(ctrl('s')), UiBlockOverlayEffect::Consumed);
        assert!(overlay.error.as_deref().unwrap_or("").contains("Region"));

        // Pick first option, move to text field, type "ok", submit with Ctrl+S
        overlay.on_key(key(KeyCode::Right));
        overlay.on_key(key(KeyCode::Tab));
        overlay.on_key(key(KeyCode::Char('o')));
        overlay.on_key(key(KeyCode::Char('k')));
        let effect = overlay.on_key(ctrl('s'));
        match effect {
            UiBlockOverlayEffect::Call(UiBlockCall::ResolveCompany(params)) => {
                assert_eq!(params.action, UiBlockAction::Submit);
                let answers = params.answers.expect("answers");
                assert_eq!(
                    answers.0.get("region"),
                    Some(&DecisionAnswer::Text("us".into()))
                );
                assert_eq!(
                    answers.0.get("note"),
                    Some(&DecisionAnswer::Text("ok".into()))
                );
                assert_eq!(answers.0.get("canary"), Some(&DecisionAnswer::Toggle(true)));
            }
            other => panic!("expected ResolveCompany submit, got {other:?}"),
        }
    }

    #[test]
    fn proposal_overlay_handles_selection_drift_and_force_confirm() {
        let block = sample_proposal();
        let mut overlay = UiBlockOverlay::default();
        assert!(overlay.open_for(vec![UiBlockTarget::Company {
            company_id: CompanyId::from("c1"),
            block: Box::new(block.clone()),
        }]));

        // Deselect op 0, apply op 1 only
        overlay.on_key(key(KeyCode::Char(' ')));
        let effect = overlay.on_key(key(KeyCode::Enter));
        match effect {
            UiBlockOverlayEffect::Call(UiBlockCall::ResolveCompany(params)) => {
                assert_eq!(params.action, UiBlockAction::Apply);
                assert_eq!(params.selected_op_indices, Some(vec![1]));
                assert_eq!(params.force_on_drift, None);
            }
            other => panic!("expected Apply call, got {other:?}"),
        }

        // Server reports drift -> opens Confirm overlay
        overlay.apply_result(&UiBlockResult::CompanyResolved {
            company_id: CompanyId::from("c1"),
            block_id: block.id.clone(),
            action: UiBlockAction::Apply,
            result: Ok(UiBlocksResolveResult {
                block: block.clone(),
                drifted: true,
                drift: Some(UiBlockDriftSummary {
                    entries: vec![UiBlockDriftEntry {
                        entity: "budget:company".into(),
                        missing: false,
                    }],
                }),
            }),
        });
        assert!(overlay.confirm.is_some());

        // Move focus to confirm button and press Enter -> sends force_on_drift: true
        overlay.on_key(key(KeyCode::Tab));
        let forced = overlay.on_key(key(KeyCode::Enter));
        match forced {
            UiBlockOverlayEffect::Call(UiBlockCall::ResolveCompany(params)) => {
                assert_eq!(params.selected_op_indices, Some(vec![1]));
                assert_eq!(params.force_on_drift, Some(true));
            }
            other => panic!("expected forced Apply call, got {other:?}"),
        }
    }

    #[test]
    fn checklist_overlay_toggles_standalone_chat_item() {
        let block = StandaloneChatUiBlockRecord {
            id: UiBlockId::from("sc-1"),
            chat_id: StandaloneChatId::from("chat-1"),
            turn_id: zerohead_core::StandaloneChatMessageId::from("m1"),
            kind: UiBlockKind::ChecklistCard,
            status: UiBlockStatus::Active,
            payload: UiBlockPayload::ChecklistCard {
                title: "Steps".into(),
                items: vec![ChecklistItem {
                    label: "Run tests".into(),
                    checked: false,
                    note: None,
                }],
                interactive: true,
            },
            resolution: None,
            created_at: 10,
            resolved_at: None,
        };
        let mut overlay = UiBlockOverlay::default();
        assert!(overlay.open_for(vec![UiBlockTarget::StandaloneChat {
            chat_id: StandaloneChatId::from("chat-1"),
            block: Box::new(block),
        }]));

        let effect = overlay.on_key(key(KeyCode::Char(' ')));
        match effect {
            UiBlockOverlayEffect::Call(UiBlockCall::ResolveStandalone(params)) => {
                assert_eq!(params.action, StandaloneChatUiBlockAction::ToggleCheck);
                assert_eq!(params.item_index, Some(0));
                assert_eq!(params.checked, Some(true));
            }
            other => panic!("expected ResolveStandalone toggle_check, got {other:?}"),
        }
    }

    #[test]
    fn live_events_upsert_company_and_standalone_blocks_and_close_resolved_overlay() {
        let company_id = CompanyId::from("c1");
        let mut app = crate::state::AppState {
            connection: crate::state::ConnectionStatus::Connected,
            companies: vec![zerohead_core::Company {
                id: company_id.clone(),
                name: "Acme".into(),
                created_at: 1,
                updated_at: 1,
            }],
            active_company_id: Some(company_id.clone()),
            api_level: UI_BLOCKS_API_LEVEL,
            screen: crate::state::Screen::Tasks,
            ..Default::default()
        };
        app.browse.open_id = Some("t1".into());

        let active = sample_decision(UiBlockStatus::Active);
        app.apply_event(&zerohead_core::EventFrame {
            company_id: company_id.clone(),
            seq: 1,
            event: zerohead_core::Event::UiBlockCreated {
                block: Box::new(active.clone()),
            },
        });
        assert_eq!(app.browse.ui_blocks.get("t1").map(Vec::len), Some(1));

        // Pressing `u` opens the overlay for the active decision card
        app.handle_key(key(KeyCode::Char('u')));
        assert!(app.ui_blocks_overlay.open);

        // Live UiBlockUpdated resolving the card closes the overlay and updates cached status
        let resolved = sample_decision(UiBlockStatus::Resolved);
        app.apply_event(&zerohead_core::EventFrame {
            company_id,
            seq: 2,
            event: zerohead_core::Event::UiBlockUpdated {
                block: Box::new(resolved),
            },
        });
        assert!(!app.ui_blocks_overlay.open);
        assert_eq!(
            app.browse.ui_blocks.get("t1").unwrap()[0].status,
            UiBlockStatus::Resolved
        );
    }
}
