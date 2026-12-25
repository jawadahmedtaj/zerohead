//! Schema-driven interactive UI blocks in the terminal UI (`plan/46` Phase 1, API level 64):
//! - Terminal-safe rendering for all 5 block kinds (`DecisionCard`, `ActionProposal`,
//!   `EntitySnapshot`, `MetricTable`, `ChecklistCard`) across Tasks, Inbox, Assistants, and
//!   Standalone Chat
//! - One-colour rule: amber (`palette.light`) ONLY while a `DecisionCard` or `ActionProposal`
//!   is `Active`
//! - Interactive `u` overlay supporting form submission, multi-step proposal selection,
//!   optimistic-concurrency drift confirmation (`Confirm`), dismissal (`Confirm`), and
//!   interactive checklist toggling

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear};
use zerohead_core::{
    ActionProposalExecutionResult, Agent, CompanyId, CompanyPolicyField, Connector, DecisionAnswer,
    DecisionAnswers, DecisionField, EntityRef, ProposedAction, ProposedActionStepStatus,
    RoutineNotify, RoutineSchedule, Run, RunStatus, StandaloneChatId,
    StandaloneChatResolveUiBlockParams, StandaloneChatUiBlockAction, StandaloneChatUiBlockRecord,
    Task, TaskPriority, TaskStatus, Team, UiBlockAction, UiBlockDriftSummary, UiBlockId,
    UiBlockPayload, UiBlockRecord, UiBlockResolution, UiBlockStatus, UiBlocksListParams,
    UiBlocksResolveParams, UiBlocksResolveResult, UiBlocksToggleCheckParams, Weekday,
};

use crate::attachments::sanitize_terminal_text;
use crate::client::RpcClient;
use crate::confirm::{Confirm, ConfirmKey};
use crate::settings::{FieldKind, Form, FormField, FormKey};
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecisionFieldMeta {
    SingleChoice {
        key: String,
        label: String,
        option_values: Vec<String>,
        has_blank_placeholder: bool,
        required: bool,
    },
    Text {
        key: String,
        label: String,
        max_len: usize,
        required: bool,
    },
    Toggle {
        key: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecisionFormMeta {
    pub fields: Vec<DecisionFieldMeta>,
}

#[derive(Debug, Clone)]
pub enum UiBlockEditor {
    /// Reuses `settings::Form` for DecisionCards whose fields are all compatible
    /// (`SingleChoice`, `Text`, `Toggle`) while keeping typed choice/toggle extraction.
    SettingsForm {
        form: Box<Form<DecisionFormMeta>>,
    },
    /// Retains typed multi-select choice handling for DecisionCards containing `MultiChoice`.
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
    /// Manual vertical scroll offset (`PgUp`/`PgDn`/`J`/`K`); `None` auto-tracks focus/errors.
    pub scroll: Option<u16>,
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
        self.scroll = None;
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
        self.scroll = None;
    }

    pub fn is_capturing_text(&self) -> bool {
        if !self.open {
            return false;
        }
        if self.confirm.is_some() {
            return false;
        }
        match &self.editor {
            Some(UiBlockEditor::SettingsForm { form }) => form
                .fields
                .get(form.focus)
                .is_some_and(|f| matches!(f.kind, FieldKind::Text { .. })),
            Some(UiBlockEditor::DecisionForm { fields, focus, .. }) => {
                matches!(fields.get(*focus), Some(DecisionFieldState::Text { .. }))
            }
            _ => false,
        }
    }

    pub fn close_for_standalone_chat(&mut self, chat_id: &StandaloneChatId) {
        if !self.open {
            return;
        }
        if self.targets.iter().any(
            |t| matches!(t, UiBlockTarget::StandaloneChat { chat_id: cid, .. } if cid == chat_id),
        ) {
            self.close();
        }
    }

    pub fn sync_company_list(&mut self, company_id: &CompanyId, blocks: &[UiBlockRecord]) {
        if !self.open {
            return;
        }
        let mut active_still_valid = true;
        for (idx, target) in self.targets.iter_mut().enumerate() {
            if let UiBlockTarget::Company {
                company_id: cid,
                block: existing,
            } = target
                && cid == company_id
            {
                if let Some(updated) = blocks.iter().find(|b| b.id == existing.id) {
                    **existing = updated.clone();
                    if idx == self.picked && updated.status != UiBlockStatus::Active {
                        active_still_valid = false;
                    }
                } else if idx == self.picked {
                    active_still_valid = false;
                }
            }
        }
        if !active_still_valid {
            self.close();
        }
    }

    pub fn sync_standalone_list(
        &mut self,
        chat_id: &StandaloneChatId,
        blocks: &[StandaloneChatUiBlockRecord],
    ) {
        if !self.open {
            return;
        }
        let mut active_still_valid = true;
        for (idx, target) in self.targets.iter_mut().enumerate() {
            if let UiBlockTarget::StandaloneChat {
                chat_id: cid,
                block: existing,
            } = target
                && cid == chat_id
            {
                if let Some(updated) = blocks.iter().find(|b| b.id == existing.id) {
                    **existing = updated.clone();
                    if idx == self.picked && updated.status != UiBlockStatus::Active {
                        active_still_valid = false;
                    }
                } else if idx == self.picked {
                    active_still_valid = false;
                }
            }
        }
        if !active_still_valid {
            self.close();
        }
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
                        } else if let Some(UiBlockEditor::SettingsForm { form }) = &mut self.editor
                        {
                            form.fail(err, false);
                            self.error = None;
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
                        } else if let Some(UiBlockEditor::SettingsForm { form }) = &mut self.editor
                        {
                            form.fail(err, false);
                            self.error = None;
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

        // Scrollable overlay navigation (`PgUp`/`PgDn`, plus `J`/`K` when not typing text)
        // so long proposal details (instructions, prompts, descriptions) stay reachable on small terminals.
        if !self.is_capturing_text() {
            match key.code {
                KeyCode::PageDown => {
                    let next = self.scroll.unwrap_or(0).saturating_add(5);
                    self.scroll = Some(next);
                    return UiBlockOverlayEffect::Consumed;
                }
                KeyCode::PageUp => {
                    let next = self.scroll.unwrap_or(0).saturating_sub(5);
                    self.scroll = if next == 0 { None } else { Some(next) };
                    return UiBlockOverlayEffect::Consumed;
                }
                KeyCode::Char('J') => {
                    let next = self.scroll.unwrap_or(0).saturating_add(1);
                    self.scroll = Some(next);
                    return UiBlockOverlayEffect::Consumed;
                }
                KeyCode::Char('K') => {
                    let next = self.scroll.unwrap_or(0).saturating_sub(1);
                    self.scroll = if next == 0 { None } else { Some(next) };
                    return UiBlockOverlayEffect::Consumed;
                }
                _ => {
                    self.scroll = None;
                }
            }
        } else {
            self.scroll = None;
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
            UiBlockEditor::SettingsForm { form } => {
                handle_settings_form_key(key, form, &target, &mut self.confirm, &mut self.error)
            }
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
            title,
            summary,
            fields,
            submit_label,
        } => {
            let clean_submit = submit_label
                .as_deref()
                .map(sanitize_terminal_text)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "Send answer".into());
            let compatible_with_settings_form = fields
                .iter()
                .all(|f| !matches!(f, DecisionField::MultiChoice { .. }));
            if compatible_with_settings_form {
                let mut form_fields = Vec::with_capacity(fields.len());
                let mut meta_fields = Vec::with_capacity(fields.len());
                for field in fields {
                    match field {
                        DecisionField::SingleChoice {
                            key,
                            label,
                            options,
                            default_value,
                            required,
                        } => {
                            let clean_label = sanitize_terminal_text(label);
                            let default_idx = default_value
                                .as_ref()
                                .and_then(|def| options.iter().position(|o| &o.value == def));
                            let has_blank_placeholder = default_idx.is_none();
                            let mut pick_options: Vec<Cow<'static, str>> = Vec::new();
                            if has_blank_placeholder {
                                pick_options.push(Cow::Borrowed("(choose…)"));
                            }
                            for opt in options {
                                let opt_label = sanitize_terminal_text(&opt.label);
                                let display = match opt
                                    .hint
                                    .as_deref()
                                    .map(sanitize_terminal_text)
                                    .filter(|h| !h.is_empty())
                                {
                                    Some(h) => format!("{opt_label} — {h}"),
                                    None => opt_label,
                                };
                                pick_options.push(Cow::Owned(display));
                            }
                            let index = default_idx.unwrap_or(0);
                            let hint = if *required {
                                Some(Cow::Borrowed("required · ←/→"))
                            } else {
                                Some(Cow::Borrowed("←/→"))
                            };
                            form_fields.push(FormField::pick(
                                clean_label.clone(),
                                hint,
                                pick_options,
                                index,
                            ));
                            meta_fields.push(DecisionFieldMeta::SingleChoice {
                                key: key.clone(),
                                label: clean_label,
                                option_values: options.iter().map(|o| o.value.clone()).collect(),
                                has_blank_placeholder,
                                required: *required,
                            });
                        }
                        DecisionField::Text {
                            key,
                            label,
                            placeholder,
                            max_len,
                            required,
                            ..
                        } => {
                            let clean_label = sanitize_terminal_text(label);
                            let max = max_len.map(|n| n as usize).unwrap_or(DEFAULT_TEXT_MAX_LEN);
                            let hint = match (
                                *required,
                                placeholder
                                    .as_deref()
                                    .map(sanitize_terminal_text)
                                    .filter(|p| !p.is_empty()),
                            ) {
                                (true, Some(p)) => Some(Cow::Owned(format!("required · {p}"))),
                                (true, None) => Some(Cow::Borrowed("required")),
                                (false, Some(p)) => Some(Cow::Owned(p)),
                                (false, None) => None,
                            };
                            form_fields.push(FormField::text_owned(
                                clean_label.clone(),
                                hint,
                                "",
                                max,
                            ));
                            meta_fields.push(DecisionFieldMeta::Text {
                                key: key.clone(),
                                label: clean_label,
                                max_len: max,
                                required: *required,
                            });
                        }
                        DecisionField::Toggle {
                            key,
                            label,
                            default_value,
                        } => {
                            let clean_label = sanitize_terminal_text(label);
                            form_fields.push(FormField::pick(
                                clean_label,
                                Some(Cow::Borrowed("←/→")),
                                vec![Cow::Borrowed("No"), Cow::Borrowed("Yes")],
                                usize::from(*default_value),
                            ));
                            meta_fields.push(DecisionFieldMeta::Toggle { key: key.clone() });
                        }
                        DecisionField::MultiChoice { .. } => unreachable!(),
                    }
                }
                let intro = summary
                    .as_deref()
                    .map(sanitize_terminal_text)
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| {
                        "Tab to move, ←/→ to choose, Enter to submit, or d to dismiss.".into()
                    });
                return UiBlockEditor::SettingsForm {
                    form: Box::new(Form::new(
                        DecisionFormMeta {
                            fields: meta_fields,
                        },
                        sanitize_terminal_text(title),
                        intro,
                        form_fields,
                        clean_submit,
                        "Sending…",
                    )),
                };
            }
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
                submit_label: clean_submit,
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

fn submit_decision_call(target: &UiBlockTarget, answers: DecisionAnswers) -> UiBlockCall {
    match target {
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
    }
}

fn extract_settings_form_answers(form: &Form<DecisionFormMeta>) -> Result<DecisionAnswers, String> {
    let mut map = BTreeMap::new();
    for (field, meta) in form.fields.iter().zip(form.kind.fields.iter()) {
        match (meta, &field.kind) {
            (
                DecisionFieldMeta::SingleChoice {
                    key,
                    label,
                    option_values,
                    has_blank_placeholder,
                    required,
                },
                FieldKind::Pick { index, .. },
            ) => {
                let opt_idx = if *has_blank_placeholder {
                    index.checked_sub(1)
                } else {
                    Some(*index)
                };
                if let Some(val) = opt_idx.and_then(|i| option_values.get(i)) {
                    map.insert(key.clone(), DecisionAnswer::Text(val.clone()));
                } else if *required {
                    return Err(format!("Choose an option for \"{label}\"."));
                }
            }
            (
                DecisionFieldMeta::Text {
                    key,
                    label,
                    max_len,
                    required,
                },
                FieldKind::Text { value, .. },
            ) => {
                let trimmed = value.trim();
                if trimmed.is_empty() {
                    if *required {
                        return Err(format!("Enter a response for \"{label}\"."));
                    }
                } else if value.chars().count() > *max_len {
                    return Err(format!(
                        "\"{label}\" must be {max_len} characters or fewer."
                    ));
                } else {
                    map.insert(key.clone(), DecisionAnswer::Text(trimmed.to_owned()));
                }
            }
            (DecisionFieldMeta::Toggle { key }, FieldKind::Pick { index, .. }) => {
                map.insert(key.clone(), DecisionAnswer::Toggle(*index == 1));
            }
            _ => {}
        }
    }
    Ok(DecisionAnswers(map))
}

fn handle_settings_form_key(
    key: KeyEvent,
    form: &mut Form<DecisionFormMeta>,
    target: &UiBlockTarget,
    confirm: &mut Option<Confirm<UiBlockConfirmKind>>,
    error: &mut Option<String>,
) -> EditorOutcome {
    let on_text = form
        .fields
        .get(form.focus)
        .is_some_and(|f| matches!(f.kind, FieldKind::Text { .. }));

    if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('s') {
        return match extract_settings_form_answers(form) {
            Ok(answers) => {
                form.submitting = true;
                form.held = true;
                form.error = None;
                *error = None;
                EditorOutcome::Call(submit_decision_call(target, answers))
            }
            Err(msg) => {
                form.reject(msg.clone());
                *error = Some(msg);
                EditorOutcome::Stay
            }
        };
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

    match form.key(key) {
        FormKey::Stay => {
            *error = None;
            EditorOutcome::Stay
        }
        FormKey::Close => EditorOutcome::Close,
        FormKey::Send => match extract_settings_form_answers(form) {
            Ok(answers) => {
                *error = None;
                EditorOutcome::Call(submit_decision_call(target, answers))
            }
            Err(msg) => {
                form.reject(msg.clone());
                *error = Some(msg);
                EditorOutcome::Stay
            }
        },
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
    let call = submit_decision_call(target, answers);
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
    let project_name = |id: &str| -> String {
        data.and_then(|d| d.projects.iter().find(|p| p.id.as_str() == id))
            .map(|p| sanitize_terminal_text(&p.name))
            .unwrap_or_else(|| sanitize_terminal_text(id))
    };
    let routine_name = |id: &str| -> String { sanitize_terminal_text(id) };
    let connector_name = |id: &str| -> String {
        data.and_then(|d| d.connectors.iter().find(|c| c.id.as_str() == id))
            .map(|c| sanitize_terminal_text(&c.name))
            .unwrap_or_else(|| sanitize_terminal_text(id))
    };
    let non_empty_or_tag = |field: &str, value: &str| -> String {
        if value.is_empty() {
            format!("{field} (empty)")
        } else {
            format!("{field} {}", sanitize_terminal_text(value))
        }
    };

    match op {
        ProposedAction::SaveLens {
            title, sections, ..
        } => format!("Save view {title} ({} sections)", sections.len()),
        ProposedAction::CreateTeam {
            name,
            parent_team_id,
            manager_agent_id,
        } => {
            let mut bits = Vec::new();
            if let Some(pid) = parent_team_id {
                bits.push(format!("inside {}", team_name(pid.as_str())));
            }
            if let Some(mid) = manager_agent_id {
                bits.push(format!("under {}", agent_name(mid.as_str())));
            }
            if bits.is_empty() {
                format!("Create team {}", sanitize_terminal_text(name))
            } else {
                format!(
                    "Create team {} ({})",
                    sanitize_terminal_text(name),
                    bits.join(", ")
                )
            }
        }
        ProposedAction::CreateAgent {
            name,
            role,
            adapter,
            model,
            effort,
            manager_agent_id,
            team_id,
            paused,
            ..
        } => {
            let mut bits = vec![
                sanitize_terminal_text(role),
                format!("{adapter:?}").to_lowercase(),
            ];
            if let Some(m) = model {
                bits.push(non_empty_or_tag("model", m));
            }
            if let Some(e) = effort {
                bits.push(format!("{} effort", e.as_str()));
            }
            if let Some(tid) = team_id {
                bits.push(format!("team {}", team_name(tid.as_str())));
            }
            if let Some(mid) = manager_agent_id {
                bits.push(format!("reports to {}", agent_name(mid.as_str())));
            }
            if *paused {
                bits.push("paused".into());
            }
            format!(
                "Hire agent {} ({})",
                sanitize_terminal_text(name),
                bits.join(", ")
            )
        }
        ProposedAction::UpdateAgent { agent_id, patch } => {
            let mut bits = Vec::new();
            if let Some(name) = &patch.name {
                bits.push(non_empty_or_tag("rename to", name));
            }
            if let Some(role) = &patch.role {
                bits.push(non_empty_or_tag("role", role));
            }
            if let Some(model) = &patch.model {
                bits.push(non_empty_or_tag("model", model));
            }
            if let Some(effort) = patch.effort {
                bits.push(format!("{} effort", effort.as_str()));
            }
            if let Some(tid) = &patch.team_id {
                bits.push(format!("team {}", team_name(tid.as_str())));
            }
            if let Some(paused) = patch.paused {
                bits.push(if paused { "pause" } else { "resume" }.into());
            }
            if let Some(instr) = &patch.instructions {
                bits.push(if instr.is_empty() {
                    "clear instructions".into()
                } else {
                    "replace instructions".into()
                });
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
        ProposedAction::CreateTask {
            title,
            assignee_agent_id,
            assignee_team_id,
            project_id,
            priority,
            ..
        } => {
            let mut bits = Vec::new();
            if let Some(aid) = assignee_agent_id {
                bits.push(format!("for {}", agent_name(aid.as_str())));
            } else if let Some(tid) = assignee_team_id {
                bits.push(format!("for team {}", team_name(tid.as_str())));
            }
            if let Some(pid) = project_id {
                bits.push(format!("project {}", project_name(pid.as_str())));
            }
            if let Some(p) = priority {
                bits.push(format!("{} priority", priority_label(*p)));
            }
            if bits.is_empty() {
                format!("Create task: {}", sanitize_terminal_text(title))
            } else {
                format!(
                    "Create task: {} ({})",
                    sanitize_terminal_text(title),
                    bits.join(", ")
                )
            }
        }
        ProposedAction::UpdateTask {
            task_id,
            status,
            assignee_agent_id,
            assignee_team_id,
        } => {
            let mut bits = Vec::new();
            if let Some(st) = status {
                bits.push(format!("status {}", task_status_label(*st)));
            }
            if let Some(aid) = assignee_agent_id {
                bits.push(format!("assign to {}", agent_name(aid.as_str())));
            } else if let Some(tid) = assignee_team_id {
                bits.push(format!("assign to team {}", team_name(tid.as_str())));
            }
            if bits.is_empty() {
                format!("Update task {}", task_name(task_id.as_str()))
            } else {
                format!(
                    "Update task {} ({})",
                    task_name(task_id.as_str()),
                    bits.join(", ")
                )
            }
        }
        ProposedAction::CreateRoutine {
            name,
            schedule,
            assignee_agent_id,
            notify,
            ..
        } => {
            let mut bits = vec![
                schedule_label(schedule),
                agent_name(assignee_agent_id.as_str()),
            ];
            if let Some(n) = notify {
                bits.push(notify_label(*n).into());
            }
            format!(
                "Create routine {} ({})",
                sanitize_terminal_text(name),
                bits.join(", ")
            )
        }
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

/// Returns all full literal text fields proposed by `op` (agent instructions, empty replacements,
/// task descriptions, routine prompts) so owners can inspect every effective change before Apply.
pub fn describe_action_details(op: &ProposedAction) -> Vec<(&'static str, String)> {
    let clean_multiline = |raw: &str, empty_label: &str| -> String {
        if raw.is_empty() {
            empty_label.to_owned()
        } else {
            raw.lines()
                .map(sanitize_terminal_text)
                .collect::<Vec<_>>()
                .join("\n")
        }
    };
    match op {
        ProposedAction::SaveLens {
            description,
            sections,
            ..
        } => {
            let mut details = Vec::new();
            if let Some(desc) = description {
                details.push(("Description", sanitize_terminal_text(desc)));
            }
            for section in sections {
                details.push(("Section", serde_json::json!(section).to_string()));
            }
            details
        }
        ProposedAction::CreateAgent { instructions, .. } => {
            vec![("Instructions", clean_multiline(instructions, "(empty)"))]
        }
        ProposedAction::UpdateAgent { patch, .. } => {
            if let Some(instructions) = &patch.instructions {
                vec![(
                    "Instructions",
                    clean_multiline(instructions, "(empty — clears existing)"),
                )]
            } else {
                Vec::new()
            }
        }
        ProposedAction::CreateTask { description, .. } => {
            if let Some(desc) = description {
                vec![("Description", clean_multiline(desc, "(empty)"))]
            } else {
                Vec::new()
            }
        }
        ProposedAction::CreateRoutine { prompt, .. } => {
            vec![("Routine prompt", clean_multiline(prompt, "(empty)"))]
        }
        _ => Vec::new(),
    }
}

fn priority_label(priority: TaskPriority) -> &'static str {
    match priority {
        TaskPriority::Low => "low",
        TaskPriority::Medium => "medium",
        TaskPriority::High => "high",
        TaskPriority::Urgent => "urgent",
    }
}

fn notify_label(notify: RoutineNotify) -> &'static str {
    match notify {
        RoutineNotify::EachTime => "notify each time",
        RoutineNotify::OnlyWhenNeeded => "notify only when needed",
        RoutineNotify::Never => "no routine notifications",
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
    history: bool,
) -> Vec<Line<'static>> {
    payload_lines(
        &block.payload,
        block.status,
        block.resolution.as_ref(),
        None,
        palette,
        history,
    )
}

pub(crate) fn render_payload_lines(
    payload: &UiBlockPayload,
    status: UiBlockStatus,
    resolution: Option<&UiBlockResolution>,
    data: Option<&CompanyData>,
    palette: &Palette,
) -> Vec<Line<'static>> {
    payload_lines(payload, status, resolution, data, palette, false)
}

fn payload_lines(
    payload: &UiBlockPayload,
    status: UiBlockStatus,
    resolution: Option<&UiBlockResolution>,
    data: Option<&CompanyData>,
    palette: &Palette,
    history: bool,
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
                    if history {
                        Span::styled("Decision · ", bold_text)
                    } else {
                        Span::styled("● Decision needed: ", amber_bold)
                    },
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
                if !history {
                    lines.push(Line::from(Span::styled(
                        "  Press `u` to answer or dismiss",
                        muted,
                    )));
                }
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
                    for (field_label, value) in describe_action_details(op) {
                        lines.push(Line::from(Span::styled(
                            format!("     {field_label}:"),
                            muted,
                        )));
                        for row in value.lines() {
                            lines
                                .push(Line::from(Span::styled(format!("       {row}"), secondary)));
                        }
                    }
                }
                for note in impact_notes {
                    lines.push(Line::from(Span::styled(
                        format!("  Note: {}", sanitize_terminal_text(note)),
                        muted,
                    )));
                }
                if !history {
                    lines.push(Line::from(Span::styled(
                        "  Press `u` to review and apply",
                        muted,
                    )));
                }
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
            if !history && *interactive && status == UiBlockStatus::Active {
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
                d.runs
                    .iter()
                    .any(|r: &Run| r.agent_id == *id && r.status == RunStatus::Running)
            });
            let queued = !running
                && data.is_some_and(|d| {
                    d.runs
                        .iter()
                        .any(|r: &Run| r.agent_id == *id && r.status == RunStatus::Queued)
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
                    } else if queued {
                        "Queued".to_owned()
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
            let task: Option<&Task> = data.and_then(|d| {
                d.tasks
                    .iter()
                    .find(|t| t.id == *id && t.kind != zerohead_core::TaskKind::Personal)
            });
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
                    "  Budget ({:?}) · limit {}/mo",
                    b.scope,
                    crate::state::format_money_e7(b.limit_e7)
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

    if let Some(UiBlockEditor::SettingsForm { form }) = &overlay.editor {
        crate::settings_ui::render_form(frame, form, palette);
        if let Some(confirm) = &overlay.confirm {
            crate::confirm::render(frame, confirm, palette);
        }
        return;
    }

    let popup_w = area.width.saturating_sub(4).min(78).max(area.width.min(36));
    let popup_h = area.height.saturating_sub(2).max(area.height.min(6));
    let rect = Rect {
        x: area.x + area.width.saturating_sub(popup_w) / 2,
        y: area.y + area.height.saturating_sub(popup_h) / 2,
        width: popup_w,
        height: popup_h,
    };

    let title = match (&overlay.editor, overlay.targets.get(overlay.picked)) {
        (None, _) => "Interactive cards".to_owned(),
        (Some(_), Some(target)) => target.title(),
        (Some(_), None) => "Interactive card".to_owned(),
    };

    let block = Block::default()
        .title(format!(" {title} "))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(palette.line))
        .style(Style::default().bg(palette.raised_bg).fg(palette.text));
    let inner = block.inner(rect);
    let inner_w = usize::from(inner.width).max(1);

    let (lines, scroll) = build_overlay_view(overlay, data, palette, inner_w, inner.height);

    frame.render_widget(Clear, rect);
    frame.render_widget(block, rect);
    crate::memory_ui::paint_on(frame, inner, lines, scroll, palette.raised_bg);

    if let Some(confirm) = &overlay.confirm {
        crate::confirm::render(frame, confirm, palette);
    }
}

fn push_wrapped(lines: &mut Vec<Line<'static>>, text: &str, style: Style, width: usize) {
    for raw in text.lines() {
        for part in crate::memory_ui::wrap_plain(raw, width) {
            lines.push(Line::from(Span::styled(part, style)));
        }
    }
}

fn build_overlay_view(
    overlay: &UiBlockOverlay,
    data: Option<&CompanyData>,
    palette: &Palette,
    width: usize,
    viewport_height: u16,
) -> (Vec<Line<'static>>, u16) {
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

    let mut focused_row = 0usize;

    if let Some(editor) = &overlay.editor {
        match editor {
            UiBlockEditor::SettingsForm { .. } => unreachable!(),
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
                            push_wrapped(
                                &mut lines,
                                &format!("{prefix}{label}{req}: [{current}]"),
                                label_style,
                                width,
                            );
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
                            push_wrapped(
                                &mut lines,
                                &format!("{prefix}{label}{req} (←/→ move, Space toggle):"),
                                label_style,
                                width,
                            );
                            for (oi, (_, opt_label, opt_hint)) in options.iter().enumerate() {
                                let mark = if selected.contains(&oi) { "[x]" } else { "[ ]" };
                                let st = if focused && oi == *cursor {
                                    selected_style
                                } else {
                                    secondary
                                };
                                let line_text = match opt_hint.as_deref().filter(|h| !h.is_empty())
                                {
                                    Some(h) => format!("    {mark} {opt_label} — {h}"),
                                    None => format!("    {mark} {opt_label}"),
                                };
                                push_wrapped(&mut lines, &line_text, st, width);
                                if focused && oi == *cursor {
                                    focused_row = lines.len().saturating_sub(1);
                                }
                            }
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
                            push_wrapped(
                                &mut lines,
                                &format!(
                                    "{prefix}{label}{req}: {value}{caret} ({}/{max_len})",
                                    value.chars().count()
                                ),
                                label_style,
                                width,
                            );
                        }
                        DecisionFieldState::Toggle { label, value, .. } => {
                            let mark = if *value { "[x]" } else { "[ ]" };
                            push_wrapped(
                                &mut lines,
                                &format!("{prefix}{mark} {label}"),
                                label_style,
                                width,
                            );
                        }
                    }
                    if focused && !matches!(field, DecisionFieldState::MultiChoice { .. }) {
                        focused_row = lines.len().saturating_sub(1);
                    }
                }
                lines.push(Line::raw(""));
                let on_submit = *focus >= fields.len();
                push_wrapped(
                    &mut lines,
                    &format!("  [ {submit_label} ]  (d Dismiss, Esc Close)"),
                    if on_submit { selected_style } else { secondary },
                    width,
                );
                if on_submit {
                    focused_row = lines.len().saturating_sub(1);
                }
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
                        let start_row = lines.len();
                        push_wrapped(
                            &mut lines,
                            &format!("{prefix}{mark} {}", describe_action(op, data)),
                            style,
                            width,
                        );
                        if idx == *cursor {
                            focused_row = start_row;
                        }
                        for (field_label, value) in describe_action_details(op) {
                            push_wrapped(&mut lines, &format!("     {field_label}:"), muted, width);
                            for detail_line in value.lines() {
                                push_wrapped(
                                    &mut lines,
                                    &format!("       {detail_line}"),
                                    secondary,
                                    width,
                                );
                            }
                        }
                    }
                    if !impact_notes.is_empty() {
                        lines.push(Line::raw(""));
                        for note in impact_notes {
                            push_wrapped(
                                &mut lines,
                                &format!("  Note: {}", sanitize_terminal_text(note)),
                                muted,
                                width,
                            );
                        }
                    }
                    lines.push(Line::raw(""));
                    push_wrapped(
                        &mut lines,
                        &format!(
                            "  Space Toggle  Enter Apply {}  PgUp/PgDn Scroll  d Dismiss  Esc Close",
                            selected.len()
                        ),
                        muted,
                        width,
                    );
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
                        let start_row = lines.len();
                        let label = match &item.note {
                            Some(n) if !n.trim().is_empty() => format!(
                                "{prefix}{mark} {} — {}",
                                sanitize_terminal_text(&item.label),
                                sanitize_terminal_text(n)
                            ),
                            _ => format!("{prefix}{mark} {}", sanitize_terminal_text(&item.label)),
                        };
                        push_wrapped(&mut lines, &label, style, width);
                        if idx == *cursor {
                            focused_row = start_row;
                        }
                    }
                    lines.push(Line::raw(""));
                    push_wrapped(
                        &mut lines,
                        "  j/k Move  Space Toggle  Esc Close",
                        muted,
                        width,
                    );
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
            let start_row = lines.len();
            push_wrapped(
                &mut lines,
                &format!("{prefix}{}", target.title()),
                style,
                width,
            );
            if idx == overlay.picked {
                focused_row = start_row;
            }
        }
        lines.push(Line::raw(""));
        push_wrapped(
            &mut lines,
            "  j/k Move  Enter Open  Esc Close",
            muted,
            width,
        );
    }

    if overlay.submitting {
        lines.push(Line::raw(""));
        push_wrapped(&mut lines, "  Sending…", muted, width);
    } else if let Some(err) = &overlay.error {
        lines.push(Line::raw(""));
        push_wrapped(
            &mut lines,
            &format!("  {}", sanitize_terminal_text(err)),
            Style::default().fg(palette.light),
            width,
        );
        focused_row = lines.len().saturating_sub(1);
    }

    let max_scroll = lines.len().saturating_sub(usize::from(viewport_height));
    let scroll = match overlay.scroll {
        Some(manual) => manual.min(u16::try_from(max_scroll).unwrap_or(u16::MAX)),
        None => crate::memory_ui::into_view(focused_row, viewport_height, 1),
    };
    (lines, scroll)
}

pub fn overlay_keybar(overlay: &UiBlockOverlay) -> &'static str {
    if overlay.confirm.is_some() {
        return "←→ Choose  Enter Confirm  Esc Cancel";
    }
    match &overlay.editor {
        None => "j/k Move  Enter Open  Esc Close",
        Some(UiBlockEditor::SettingsForm { .. }) => {
            "Tab Next  ←/→ Change  Enter Press  Ctrl+S Send  d Dismiss  Esc Cancel"
        }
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

    #[test]
    fn decision_overlay_reuses_settings_form_and_retains_multichoice_and_confirm() {
        // Compatible fields (SingleChoice + Text + Toggle) use `settings::Form`.
        let block = sample_decision(UiBlockStatus::Active);
        let mut overlay = UiBlockOverlay::default();
        assert!(overlay.open_for(vec![UiBlockTarget::Company {
            company_id: CompanyId::from("c1"),
            block: Box::new(block),
        }]));
        assert!(matches!(
            overlay.editor,
            Some(UiBlockEditor::SettingsForm { .. })
        ));

        // Pressing `d` on non-text field opens `Confirm` for Dismiss.
        overlay.on_key(key(KeyCode::Char('d')));
        assert!(overlay.confirm.is_some());
        overlay.on_key(key(KeyCode::Esc));
        assert!(overlay.confirm.is_none());

        // Pick option 1 ("us"), tab through fields to Send button, press Enter -> submits typed answers.
        overlay.on_key(key(KeyCode::Right));
        overlay.on_key(key(KeyCode::Tab)); // Text
        assert!(overlay.is_capturing_text());
        overlay.on_key(key(KeyCode::Char('h')));
        overlay.on_key(key(KeyCode::Char('i')));
        overlay.on_key(key(KeyCode::Tab)); // Toggle
        overlay.on_key(key(KeyCode::Left)); // Flip default true -> false ("No")
        overlay.on_key(key(KeyCode::Tab)); // Send button
        let effect = overlay.on_key(key(KeyCode::Enter));
        match effect {
            UiBlockOverlayEffect::Call(UiBlockCall::ResolveCompany(params)) => {
                let answers = params.answers.expect("answers");
                assert_eq!(
                    answers.0.get("region"),
                    Some(&DecisionAnswer::Text("us".into()))
                );
                assert_eq!(
                    answers.0.get("note"),
                    Some(&DecisionAnswer::Text("hi".into()))
                );
                assert_eq!(
                    answers.0.get("canary"),
                    Some(&DecisionAnswer::Toggle(false))
                );
            }
            other => panic!("expected Submit from settings::Form, got {other:?}"),
        }

        // MultiChoice retains typed DecisionForm handling.
        let mut multi = sample_decision(UiBlockStatus::Active);
        multi.payload = UiBlockPayload::DecisionCard {
            title: "Pick targets".into(),
            summary: None,
            fields: vec![DecisionField::MultiChoice {
                key: "envs".into(),
                label: "Environments".into(),
                options: vec![
                    ChoiceOption {
                        value: "staging".into(),
                        label: "Staging".into(),
                        hint: None,
                    },
                    ChoiceOption {
                        value: "prod".into(),
                        label: "Production".into(),
                        hint: None,
                    },
                ],
                required: true,
            }],
            submit_label: None,
        };
        let mut multi_overlay = UiBlockOverlay::default();
        assert!(multi_overlay.open_for(vec![UiBlockTarget::Company {
            company_id: CompanyId::from("c1"),
            block: Box::new(multi),
        }]));
        assert!(matches!(
            multi_overlay.editor,
            Some(UiBlockEditor::DecisionForm { .. })
        ));
        multi_overlay.on_key(key(KeyCode::Char(' ')));
        multi_overlay.on_key(key(KeyCode::Right));
        multi_overlay.on_key(key(KeyCode::Char(' ')));
        let effect = multi_overlay.on_key(ctrl('s'));
        match effect {
            UiBlockOverlayEffect::Call(UiBlockCall::ResolveCompany(params)) => {
                let answers = params.answers.expect("answers");
                assert_eq!(
                    answers.0.get("envs"),
                    Some(&DecisionAnswer::Choices(vec![
                        "staging".into(),
                        "prod".into()
                    ]))
                );
            }
            other => panic!("expected MultiChoice submit, got {other:?}"),
        }
    }

    #[test]
    fn assistants_and_standalone_chat_clear_scope_guard_and_refresh_ui_blocks() {
        let company_id = CompanyId::from("c1");
        let agent_id = AgentId::from("a1");
        let thread_a = TaskId::from("thr-a");
        let thread_b = TaskId::from("thr-b");

        let mut block_a = sample_decision(UiBlockStatus::Active);
        block_a.id = UiBlockId::from("blk-a");
        block_a.task_id = None;
        block_a.assistant_thread_id = Some(thread_a.clone());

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
            screen: crate::state::Screen::Assistants,
            ..Default::default()
        };
        let assistant_agent: Agent = serde_json::from_value(serde_json::json!({
            "id": agent_id.as_str(),
            "name": "Maya",
            "title": "Assistant",
            "reports_to": null,
            "adapter": "claude_code",
            "adapter_config": {},
            "status": "active",
            "trust": "trusted",
            "heartbeat_interval_s": null,
            "instructions": "",
            "independent": true,
            "created_at": 1,
            "updated_at": 1
        }))
        .unwrap();
        app.company_data.agents.push(assistant_agent);
        let make_thread = |id: &TaskId, title: &str| zerohead_core::ChatThreadSummary {
            id: id.clone(),
            agent_id: agent_id.clone(),
            title: title.into(),
            status: TaskStatus::Todo,
            last_message_at: 100,
            last_preview: String::new(),
            has_running_run: false,
            pending_approvals: 0,
            unseen_failed: false,
            cost_e7: 0,
            created_at: 100,
        };
        app.assistants.threads = vec![
            make_thread(&thread_a, "Thread A"),
            make_thread(&thread_b, "Thread B"),
        ];
        app.assistants.view = crate::assistants::AssistantsView::Chat {
            thread_id: thread_a.clone(),
        };
        app.assistants.ui_blocks = vec![block_a.clone()];
        let stale_gen = app.assistants.nav_gen;

        // Open overlay on Thread A, then leave Thread A -> ui_blocks cleared & overlay closed.
        app.handle_key(key(KeyCode::Char('u')));
        assert!(app.ui_blocks_overlay.open);
        app.ui_blocks_overlay.close();
        app.handle_key(key(KeyCode::Esc));
        assert!(app.assistants.ui_blocks.is_empty());

        // Open Thread B (index 1).
        app.assistants.selected_thread_idx = 1;
        let open_action = app.handle_key(key(KeyCode::Enter));
        assert!(app.assistants.ui_blocks.is_empty());
        assert!(matches!(open_action, crate::state::KeyAction::Calls(_)));

        // Delayed response for Thread A with old nav_gen is dropped.
        app.assistants.apply(
            crate::assistants::AssistantsResult::LoadedUiBlocks {
                nav_gen: stale_gen,
                thread_id: thread_a.clone(),
                blocks: Ok(vec![block_a.clone()]),
            },
            Some(&company_id),
        );
        assert!(app.assistants.ui_blocks.is_empty());

        // Even if a foreign block existed in assistants.ui_blocks, active_ui_block_targets filters it out.
        app.assistants.ui_blocks.push(block_a.clone());
        assert!(app.active_ui_block_targets().is_empty());

        // Reconnect snapshot refresh reloads assistant thread UI blocks.
        let snap_calls = app.after_snapshot();
        assert!(snap_calls.iter().any(|c| matches!(
            c,
            crate::browse::Call::Assistants {
                call: crate::assistants::AssistantsCall::LoadUiBlocks { thread_id, .. },
                ..
            } if thread_id == &thread_b
        )));

        // Standalone Chat: selecting another chat clears ui_blocks, guards stale nav_gen, and reloads on reconnect.
        let chat_a = StandaloneChatId::from("chat-a");
        let chat_b = StandaloneChatId::from("chat-b");
        let make_chat = |id: &StandaloneChatId, title: &str| zerohead_core::StandaloneChatSummary {
            id: id.clone(),
            title: title.into(),
            adapter: zerohead_core::AdapterKind::ClaudeCode,
            model: None,
            effort: None,
            company_id: None,
            company_name: None,
            is_running: false,
            archived_at: None,
            last_message_at: 100,
            last_preview: None,
            created_at: 100,
            updated_at: 100,
        };
        let sc_block_a = StandaloneChatUiBlockRecord {
            id: UiBlockId::from("sc-a"),
            chat_id: chat_a.clone(),
            turn_id: zerohead_core::StandaloneChatMessageId::from("m1"),
            kind: UiBlockKind::ChecklistCard,
            status: UiBlockStatus::Active,
            payload: UiBlockPayload::ChecklistCard {
                title: "A steps".into(),
                items: vec![ChecklistItem {
                    label: "Step".into(),
                    checked: false,
                    note: None,
                }],
                interactive: true,
            },
            resolution: None,
            created_at: 10,
            resolved_at: None,
        };
        app.screen = crate::state::Screen::StandaloneChat;
        app.standalone_chat.chats =
            vec![make_chat(&chat_a, "Chat A"), make_chat(&chat_b, "Chat B")];
        app.standalone_chat.active_chat = Some(make_chat(&chat_a, "Chat A"));
        app.standalone_chat.view = crate::standalone_chat::StandaloneChatView::Chat {
            chat_id: chat_a.clone(),
            scroll: 0,
            follow_tail: true,
        };
        app.standalone_chat.ui_blocks = vec![sc_block_a.clone()];
        let stale_chat_gen = app.standalone_chat.nav_gen;

        // Leave Chat A -> clears ui_blocks, bumps nav_gen.
        app.handle_key(key(KeyCode::Esc));
        assert!(app.standalone_chat.ui_blocks.is_empty());

        // Select Chat B -> ui_blocks stay empty, stale LoadedUiBlocks for Chat A dropped.
        app.standalone_chat.selected = 1;
        app.handle_key(key(KeyCode::Enter));
        assert!(app.standalone_chat.ui_blocks.is_empty());
        app.standalone_chat.apply(
            crate::standalone_chat::StandaloneChatResult::LoadedUiBlocks {
                nav_gen: stale_chat_gen,
                chat_id: chat_a.clone(),
                result: Ok(vec![sc_block_a.clone()]),
            },
        );
        assert!(app.standalone_chat.ui_blocks.is_empty());

        // Foreign block in standalone_chat.ui_blocks is excluded from active_ui_block_targets.
        app.standalone_chat.ui_blocks.push(sc_block_a);
        assert!(app.active_ui_block_targets().is_empty());

        // Reconnect reload_calls includes LoadUiBlocks at API level 64.
        let reload = app.standalone_chat.reload_calls(UI_BLOCKS_API_LEVEL);
        assert!(reload.iter().any(|c| matches!(
            c,
            crate::standalone_chat::StandaloneChatCall::LoadUiBlocks { chat_id, .. } if chat_id == &chat_b
        )));
    }

    #[test]
    fn proposal_preview_shows_full_literal_fields_overlay_scrolls_and_queued_has_no_water_dot() {
        let palette = Palette::for_state(ColorMode::TrueColor, None);
        let company_id = CompanyId::from("c1");
        let agent_id = AgentId::from("a1");

        // 1. Proposal preview includes instructions, empty replacement, description, and routine prompt.
        let mut rich = sample_proposal();
        rich.payload = UiBlockPayload::ActionProposal {
            title: "Full field review".into(),
            rationale: None,
            operations: vec![
                ProposedAction::CreateAgent {
                    name: "Sam".into(),
                    role: "QA".into(),
                    adapter: zerohead_core::AdapterKind::ClaudeCode,
                    model: None,
                    effort: None,
                    manager_agent_id: Some(agent_id.clone()),
                    team_id: None,
                    instructions: "Line one of instructions\nLine two of instructions".into(),
                    paused: true,
                },
                ProposedAction::UpdateAgent {
                    agent_id: agent_id.clone(),
                    patch: zerohead_core::ProposedAgentPatch {
                        name: None,
                        role: None,
                        instructions: Some(String::new()),
                        model: None,
                        effort: None,
                        team_id: None,
                        paused: None,
                    },
                },
                ProposedAction::CreateTask {
                    title: "Audit".into(),
                    description: Some("Full task description text".into()),
                    assignee_agent_id: Some(agent_id.clone()),
                    assignee_team_id: None,
                    project_id: None,
                    priority: Some(TaskPriority::High),
                },
                ProposedAction::CreateRoutine {
                    name: "Daily".into(),
                    schedule: RoutineSchedule::Daily { at: "09:00".into() },
                    prompt: "Literal routine prompt text".into(),
                    assignee_agent_id: agent_id.clone(),
                    notify: Some(RoutineNotify::OnlyWhenNeeded),
                },
            ],
            impact_notes: Vec::new(),
        };
        let inline_text: String = render_block_lines(&rich, None, &palette)
            .into_iter()
            .map(|l| {
                l.spans
                    .into_iter()
                    .map(|s| s.content.into_owned())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert!(inline_text.contains("Line one of instructions"));
        assert!(inline_text.contains("Line two of instructions"));
        assert!(inline_text.contains("(empty — clears existing)"));
        assert!(inline_text.contains("Full task description text"));
        assert!(inline_text.contains("Literal routine prompt text"));
        assert!(inline_text.contains("notify only when needed"));
        assert!(!inline_text.contains("\"op\""));

        // 2. Tall checklist overlay scrolls smoothly to keep bottom focused item visible on a 10-row viewport.
        let mut long_check = sample_decision(UiBlockStatus::Active);
        long_check.kind = UiBlockKind::ChecklistCard;
        long_check.payload = UiBlockPayload::ChecklistCard {
            title: "Long checklist".into(),
            items: (0..30)
                .map(|i| ChecklistItem {
                    label: format!("Step {i}"),
                    checked: false,
                    note: None,
                })
                .collect(),
            interactive: true,
        };
        let mut overlay = UiBlockOverlay::default();
        assert!(overlay.open_for(vec![UiBlockTarget::Company {
            company_id: company_id.clone(),
            block: Box::new(long_check),
        }]));
        for _ in 0..25 {
            overlay.on_key(key(KeyCode::Down));
        }
        let (lines, scroll) = build_overlay_view(&overlay, None, &palette, 50, 10);
        assert!(scroll > 0, "overlay must scroll to keep row 25 in view");
        let visible_slice: String = lines
            .iter()
            .skip(usize::from(scroll))
            .take(10)
            .map(|l| {
                l.spans
                    .iter()
                    .map(|s| s.content.as_ref())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            visible_slice.contains("Step 25"),
            "visible: {visible_slice}"
        );

        // 3. EntitySnapshot shows water dot ONLY for Running, never for Queued.
        let mut data = CompanyData::default();
        let agent: Agent = serde_json::from_value(serde_json::json!({
            "id": agent_id.as_str(),
            "name": "Ada",
            "title": "Engineer",
            "reports_to": null,
            "adapter": "claude_code",
            "adapter_config": {},
            "status": "active",
            "trust": "trusted",
            "heartbeat_interval_s": null,
            "instructions": "",
            "independent": false,
            "created_at": 1,
            "updated_at": 1
        }))
        .unwrap();
        data.agents.push(agent);
        let queued_run: Run = serde_json::from_value(serde_json::json!({
            "id": "run-q",
            "agent_id": agent_id.as_str(),
            "task_id": "t1",
            "status": "queued",
            "created_at": 1,
            "updated_at": 1
        }))
        .unwrap();
        data.runs.push(queued_run);
        let queued_line = render_entity_ref_line(
            &EntityRef::Agent {
                id: agent_id.clone(),
            },
            Some(&data),
            &palette,
        );
        assert!(
            queued_line
                .spans
                .iter()
                .all(|s| s.style.fg != Some(palette.water)),
            "queued agent must not show water dot"
        );
        let queued_text: String = queued_line
            .spans
            .iter()
            .map(|s| s.content.as_ref())
            .collect();
        assert!(queued_text.contains("Queued"), "text: {queued_text}");

        // 4. browse.ui_blocks_asked recovers on load failure and on task reopen.
        let mut app = crate::state::AppState {
            connection: crate::state::ConnectionStatus::Connected,
            active_company_id: Some(company_id.clone()),
            api_level: UI_BLOCKS_API_LEVEL,
            ..Default::default()
        };
        app.browse.ui_blocks_asked.insert("t1".into());
        app.apply_action_result(crate::state::ActionResult::UiBlocks(
            UiBlockResult::CompanyList {
                company_id: company_id.clone(),
                scope: UiBlockListScope::Task(TaskId::from("t1")),
                result: Err("network error".into()),
            },
        ));
        assert!(
            !app.browse.ui_blocks_asked.contains("t1"),
            "failed load must clear ui_blocks_asked so retry/reopen can re-fetch"
        );

        // 5. Budget snapshot preserves cents ($0.75 must NOT become $0).
        let budget: zerohead_core::Budget = serde_json::from_value(serde_json::json!({
            "id": "bud-cents",
            "scope": "company",
            "agent_id": null,
            "team_id": null,
            "limit_e7": 7_500_000,
            "warn_percent": 80,
            "hard_stop": true,
            "reservation_e7": 0,
            "created_at": 1,
            "updated_at": 1
        }))
        .unwrap();
        data.budgets.budgets.push(budget);
        let budget_line = render_entity_ref_line(
            &EntityRef::Budget {
                id: zerohead_core::BudgetId::from("bud-cents"),
            },
            Some(&data),
            &palette,
        );
        let budget_text: String = budget_line
            .spans
            .iter()
            .map(|s| s.content.as_ref())
            .collect();
        assert!(
            budget_text.contains("$0.75/mo"),
            "budget snapshot must preserve cents, got: {budget_text}"
        );
        assert!(!budget_text.contains("$0/mo"), "text: {budget_text}");

        // 6. Live expiry: InboxUpdated (answered or replaced), InboxBulkRead, and closing TaskUpdated
        //    expire cached waiting cards, close stale overlays, and request active UI block refreshes.
        let inbox_id = zerohead_core::InboxItemId::from("in-expire-1");
        let mut waiting = sample_decision(UiBlockStatus::Active);
        waiting.id = UiBlockId::from("blk-expire-1");
        waiting.company_id = company_id.clone();
        waiting.task_id = Some(TaskId::from("t1"));
        waiting.inbox_item_id = Some(inbox_id.clone());

        app.screen = crate::state::Screen::Inbox;
        app.browse.open_id = Some("t1".into());
        let created_eff = app.apply_event(&zerohead_core::EventFrame {
            company_id: company_id.clone(),
            seq: 1,
            event: zerohead_core::Event::UiBlockCreated {
                block: Box::new(waiting.clone()),
            },
        });
        assert!(matches!(
            created_eff,
            crate::state::EventSideEffect::Calls(ref calls)
                if calls.iter().any(|c| matches!(c, crate::browse::Call::Inbox { call: crate::inbox::InboxCall::List { .. }, .. }))
        ));
        // Simulate Inbox list refresh finishing before the next event arrives.
        app.inbox.loading = false;
        assert!(app.ui_blocks_overlay.open_for(vec![UiBlockTarget::Company {
            company_id: company_id.clone(),
            block: Box::new(waiting.clone()),
        }]));
        assert!(app.ui_blocks_overlay.open);

        // 6a. Ordinary Inbox answer (`done_at: Some(...)`) expires card, closes overlay, and refreshes.
        let answered_item: zerohead_core::InboxItem = serde_json::from_value(serde_json::json!({
            "id": inbox_id.as_str(),
            "kind": "decision",
            "source": "agent",
            "title": "Choose region",
            "body": "",
            "options": [],
            "task_id": "t1",
            "done_at": 500,
            "created_at": 100,
            "updated_at": 500
        }))
        .unwrap();
        let inbox_eff = app.apply_event(&zerohead_core::EventFrame {
            company_id: company_id.clone(),
            seq: 2,
            event: zerohead_core::Event::InboxUpdated {
                item: Box::new(answered_item),
            },
        });
        assert!(
            !app.ui_blocks_overlay.open,
            "answered InboxUpdated must close stale overlay immediately"
        );
        assert_eq!(
            app.inbox.ui_blocks[0].status,
            UiBlockStatus::Expired,
            "cached inbox card must be marked expired"
        );
        assert!(matches!(
            inbox_eff,
            crate::state::EventSideEffect::Calls(ref calls)
                if calls.iter().any(|c| matches!(c, crate::browse::Call::Inbox { call: crate::inbox::InboxCall::List { .. }, .. }))
                && calls.iter().any(|c| matches!(c, crate::browse::Call::UiBlocks(UiBlockCall::ListCompany { params, scope: UiBlockListScope::Inbox }) if params.status.is_none()))
                && calls.iter().any(|c| matches!(c, crate::browse::Call::UiBlocks(UiBlockCall::ListCompany { scope: UiBlockListScope::Task(tid), .. }) if tid.as_str() == "t1"))
        ));
        // While inbox.loading is true, another InboxUpdated does not spam duplicate InboxCall::List (no refresh loop).
        assert!(app.inbox.loading);

        // 6b. Several mid-list events (InboxUpdated + InboxBulkRead + inbox-linked UiBlockUpdated)
        //     while `inbox.loading` is true must coalesce into `pending_refresh` with ZERO
        //     overlapping InboxCall::List requests, then trigger AT MOST ONE follow-up when the
        //     stale in-flight list returns, updating rows & counts cleanly with no loop!
        let replaced_item: zerohead_core::InboxItem = serde_json::from_value(serde_json::json!({
            "id": inbox_id.as_str(),
            "kind": "question",
            "source": "agent",
            "title": "Replaced question",
            "body": "",
            "options": [],
            "task_id": "t1",
            "run_id": "run-new",
            "done_at": null,
            "created_at": 100,
            "updated_at": 600
        }))
        .unwrap();
        let replace_eff = app.apply_event(&zerohead_core::EventFrame {
            company_id: company_id.clone(),
            seq: 3,
            event: zerohead_core::Event::InboxUpdated {
                item: Box::new(replaced_item.clone()),
            },
        });
        assert!(matches!(
            replace_eff,
            crate::state::EventSideEffect::Calls(ref calls)
                if !calls.iter().any(|c| matches!(c, crate::browse::Call::Inbox { .. }))
                && calls.iter().any(|c| matches!(c, crate::browse::Call::UiBlocks(UiBlockCall::ListCompany { params, scope: UiBlockListScope::Inbox }) if params.status.is_none()))
        ));
        assert!(app.inbox.pending_refresh);

        // Additional mid-flight bulk read & UiBlockUpdated keep pending_refresh coalesced without overlapping calls.
        let bulk_mid = app.apply_event(&zerohead_core::EventFrame {
            company_id: company_id.clone(),
            seq: 30,
            event: zerohead_core::Event::InboxBulkRead { read_at: 610 },
        });
        assert!(matches!(
            bulk_mid,
            crate::state::EventSideEffect::Calls(ref calls)
                if !calls.iter().any(|c| matches!(c, crate::browse::Call::Inbox { .. }))
        ));
        let block_mid = app.apply_event(&zerohead_core::EventFrame {
            company_id: company_id.clone(),
            seq: 31,
            event: zerohead_core::Event::UiBlockUpdated {
                block: Box::new(waiting.clone()),
            },
        });
        assert_eq!(block_mid, crate::state::EventSideEffect::None);
        assert!(app.inbox.pending_refresh);

        // Stale in-flight list returns (predating bulk read / resolution) -> issues EXACTLY ONE follow-up List!
        let stale_post = app.apply_action_result(crate::state::ActionResult::Inbox {
            company_id: company_id.clone(),
            result: crate::inbox::InboxResult::Listed(Ok(zerohead_core::InboxListResult {
                items: vec![replaced_item],
                unread_count: 2,
                needs_count: 1,
            })),
        });
        assert!(matches!(
            stale_post,
            crate::state::ActionPostEffect::Calls(ref calls)
                if calls.len() == 1
                && matches!(&calls[0], crate::browse::Call::Inbox { company_id: cid, call: crate::inbox::InboxCall::List { .. } } if cid == &company_id)
        ));
        assert!(app.inbox.loading);
        assert!(!app.inbox.pending_refresh);

        // Follow-up list returns with fresh rows & counts -> settles cleanly with ZERO loop.
        let settled_post = app.apply_action_result(crate::state::ActionResult::Inbox {
            company_id: company_id.clone(),
            result: crate::inbox::InboxResult::Listed(Ok(zerohead_core::InboxListResult {
                items: Vec::new(),
                unread_count: 0,
                needs_count: 0,
            })),
        });
        assert_eq!(settled_post, crate::state::ActionPostEffect::None);
        assert!(!app.inbox.loading);
        assert!(!app.inbox.pending_refresh);
        assert_eq!(app.inbox.unread_count, 0);
        assert_eq!(app.inbox.needs_count, 0);
        assert!(app.inbox.items.is_empty());

        // 6c. Closing TaskUpdated (`Done`) expires active inbox-linked cards, closes overlay,
        //     and refreshes both Inbox items and all-status Inbox/Task UI blocks.
        let mut waiting2 = sample_decision(UiBlockStatus::Active);
        waiting2.id = UiBlockId::from("blk-expire-2");
        waiting2.company_id = company_id.clone();
        waiting2.task_id = Some(TaskId::from("t1"));
        waiting2.inbox_item_id = Some(zerohead_core::InboxItemId::from("in-expire-2"));
        app.apply_event(&zerohead_core::EventFrame {
            company_id: company_id.clone(),
            seq: 4,
            event: zerohead_core::Event::UiBlockCreated {
                block: Box::new(waiting2.clone()),
            },
        });
        app.inbox.loading = false;
        assert!(app.ui_blocks_overlay.open_for(vec![UiBlockTarget::Company {
            company_id: company_id.clone(),
            block: Box::new(waiting2),
        }]));
        let closed_task: Task = serde_json::from_value(serde_json::json!({
            "id": "t1",
            "number": 1,
            "title": "Done task",
            "description": "",
            "status": "done",
            "status_version": 1,
            "priority": "medium",
            "kind": "work",
            "project_id": null,
            "assignee_agent_id": null,
            "parent_task_id": null,
            "checkout_run_id": null,
            "blocked_by": [],
            "created_by": "user",
            "created_at": 100,
            "updated_at": 700
        }))
        .unwrap();
        let task_eff = app.apply_event(&zerohead_core::EventFrame {
            company_id: company_id.clone(),
            seq: 5,
            event: zerohead_core::Event::TaskUpdated { task: closed_task },
        });
        assert!(
            !app.ui_blocks_overlay.open,
            "task closure must close stale waiting card overlay"
        );
        assert!(matches!(
            task_eff,
            crate::state::EventSideEffect::Calls(ref calls)
                if calls.iter().any(|c| matches!(c, crate::browse::Call::Inbox { call: crate::inbox::InboxCall::List { .. }, .. }))
                && calls.iter().any(|c| matches!(c, crate::browse::Call::UiBlocks(UiBlockCall::ListCompany { params, scope: UiBlockListScope::Inbox }) if params.status.is_none()))
                && calls.iter().any(|c| matches!(c, crate::browse::Call::UiBlocks(UiBlockCall::ListCompany { scope: UiBlockListScope::Task(tid), .. }) if tid.as_str() == "t1"))
        ));

        // 6d. Below API level 64, InboxUpdated still refreshes Inbox list but never sends ui_blocks.list.
        app.api_level = UI_BLOCKS_API_LEVEL - 1;
        app.inbox.loading = false;
        let legacy_eff = app.apply_event(&zerohead_core::EventFrame {
            company_id,
            seq: 6,
            event: zerohead_core::Event::InboxBulkRead { read_at: 800 },
        });
        assert!(matches!(
            legacy_eff,
            crate::state::EventSideEffect::Calls(ref calls)
                if calls.iter().any(|c| matches!(c, crate::browse::Call::Inbox { .. }))
                && !calls.iter().any(|c| matches!(c, crate::browse::Call::UiBlocks(_)))
        ));
    }
}
