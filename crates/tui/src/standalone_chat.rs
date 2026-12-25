//! Standalone continuous chat screen (`plan/42`, API level 42): install-owned 1-on-1 chat
//! that defaults to Independent (no company) and works even with zero companies.

use std::cell::Cell;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph, Wrap};
use zerohead_core::{
    AdapterKind, Company, CompanyId, EffortLevel, HarnessState, InstallEvent,
    StandaloneChatCancelParams, StandaloneChatCancelResult, StandaloneChatCreateParams,
    StandaloneChatCreateResult, StandaloneChatDeleteParams, StandaloneChatDeleteResult,
    StandaloneChatGetParams, StandaloneChatGetResult, StandaloneChatId, StandaloneChatListParams,
    StandaloneChatListResult, StandaloneChatMessage, StandaloneChatMessageId,
    StandaloneChatMessageStatus, StandaloneChatRole, StandaloneChatSendParams,
    StandaloneChatSendResult, StandaloneChatSummary, StandaloneChatUpdateParams,
    StandaloneChatUpdateResult,
};

use crate::client::RpcClient;
use crate::memory_ui::clean;
use crate::models::{ModelCatalogs, effort_label, resolve_model};
use crate::state::AppState;
use crate::theme::Palette;
use crate::updates::sanitize_notes_text;

pub const STANDALONE_CHAT_API_LEVEL: u32 = 42;

const CHAT_ADAPTERS: [AdapterKind; 6] = [
    AdapterKind::ClaudeCode,
    AdapterKind::Codex,
    AdapterKind::Cursor,
    AdapterKind::Opencode,
    AdapterKind::Pi,
    AdapterKind::Antigravity,
];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum StandaloneChatView {
    #[default]
    List,
    Chat {
        chat_id: StandaloneChatId,
        scroll: u16,
        follow_tail: bool,
    },
    Compose {
        chat_id: Option<StandaloneChatId>,
        adapter: AdapterKind,
        model: Option<String>,
        effort: Option<EffortLevel>,
        company_id: Option<CompanyId>,
        buffer: String,
    },
    PickCompany {
        chat_id: StandaloneChatId,
        selected: usize,
    },
    PickAdapter {
        chat_id: StandaloneChatId,
        selected: usize,
    },
    PickModel {
        chat_id: StandaloneChatId,
        selected: usize,
    },
    PickEffort {
        chat_id: StandaloneChatId,
        selected: usize,
    },
    ConfirmDelete {
        chat_id: StandaloneChatId,
        title: String,
    },
}

#[derive(Debug, Clone, Default)]
pub struct StandaloneChatState {
    pub(crate) history: crate::old_chats::History,
    pub loaded: bool,
    pub loading: bool,
    pub include_archived: bool,
    pub chats: Vec<StandaloneChatSummary>,
    pub selected: usize,
    pub messages: Vec<StandaloneChatMessage>,
    pub attachments: Vec<zerohead_core::Attachment>,
    pub ui_blocks: Vec<zerohead_core::StandaloneChatUiBlockRecord>,
    pub has_more: bool,
    pub active_chat: Option<StandaloneChatSummary>,
    pub view: StandaloneChatView,
    pub activity: Option<String>,
    pub notice: Option<String>,
    pub error: Option<String>,
    /// Monotonic navigation generation bumped whenever opening, leaving, or starting a chat so
    /// delayed RPC responses from a previous chat cannot mix into or hijack the current view.
    pub nav_gen: u64,
    /// Maximum valid vertical scroll offset computed during the last `render` pass.
    pub last_render_max_scroll: Cell<u16>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum StandaloneChatCall {
    List {
        include_archived: bool,
    },
    Get {
        nav_gen: u64,
        chat_id: StandaloneChatId,
        before_message_id: Option<StandaloneChatMessageId>,
    },
    Create {
        nav_gen: u64,
        params: StandaloneChatCreateParams,
    },
    Send {
        nav_gen: u64,
        params: StandaloneChatSendParams,
    },
    Cancel {
        chat_id: StandaloneChatId,
    },
    Update(StandaloneChatUpdateParams),
    Delete {
        chat_id: StandaloneChatId,
    },
    LoadAttachments {
        chat_id: StandaloneChatId,
    },
    LoadUiBlocks {
        nav_gen: u64,
        chat_id: StandaloneChatId,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum StandaloneChatResult {
    Listed(Result<StandaloneChatListResult, String>),
    Loaded {
        nav_gen: u64,
        chat_id: StandaloneChatId,
        prepend: bool,
        result: Result<StandaloneChatGetResult, String>,
    },
    Created {
        nav_gen: u64,
        result: Result<StandaloneChatCreateResult, String>,
    },
    Sent {
        nav_gen: u64,
        chat_id: StandaloneChatId,
        result: Result<StandaloneChatSendResult, String>,
    },
    Cancelled(Result<StandaloneChatCancelResult, String>),
    Updated(Result<StandaloneChatUpdateResult, String>),
    Deleted {
        chat_id: StandaloneChatId,
        result: Result<StandaloneChatDeleteResult, String>,
    },
    LoadedAttachments {
        chat_id: StandaloneChatId,
        result: Result<Vec<zerohead_core::Attachment>, String>,
    },
    LoadedUiBlocks {
        nav_gen: u64,
        chat_id: StandaloneChatId,
        result: Result<Vec<zerohead_core::StandaloneChatUiBlockRecord>, String>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum StandaloneChatEffect {
    Handled,
    Calls(Vec<StandaloneChatCall>),
}

pub async fn execute(client: &RpcClient, call: StandaloneChatCall) -> StandaloneChatResult {
    match call {
        StandaloneChatCall::List { include_archived } => StandaloneChatResult::Listed(
            client
                .call::<_, StandaloneChatListResult>(
                    "standalone_chat.list",
                    &StandaloneChatListParams {
                        include_archived: Some(include_archived),
                        company_id: None,
                        only_independent: None,
                    },
                )
                .await
                .map_err(|e| e.to_string()),
        ),
        StandaloneChatCall::Get {
            nav_gen,
            chat_id,
            before_message_id,
        } => {
            let prepend = before_message_id.is_some();
            let result = client
                .call::<_, StandaloneChatGetResult>(
                    "standalone_chat.get",
                    &StandaloneChatGetParams {
                        chat_id: chat_id.clone(),
                        limit: Some(100),
                        before_message_id,
                    },
                )
                .await
                .map_err(|e| e.to_string());
            StandaloneChatResult::Loaded {
                nav_gen,
                chat_id,
                prepend,
                result,
            }
        }
        StandaloneChatCall::Create { nav_gen, params } => StandaloneChatResult::Created {
            nav_gen,
            result: client
                .call::<_, StandaloneChatCreateResult>("standalone_chat.create", &params)
                .await
                .map_err(|e| e.to_string()),
        },
        StandaloneChatCall::Send { nav_gen, params } => {
            let chat_id = params.chat_id.clone();
            StandaloneChatResult::Sent {
                nav_gen,
                chat_id,
                result: client
                    .call::<_, StandaloneChatSendResult>("standalone_chat.send", &params)
                    .await
                    .map_err(|e| e.to_string()),
            }
        }
        StandaloneChatCall::Cancel { chat_id } => StandaloneChatResult::Cancelled(
            client
                .call::<_, StandaloneChatCancelResult>(
                    "standalone_chat.cancel",
                    &StandaloneChatCancelParams { chat_id },
                )
                .await
                .map_err(|e| e.to_string()),
        ),
        StandaloneChatCall::Update(params) => StandaloneChatResult::Updated(
            client
                .call::<_, StandaloneChatUpdateResult>("standalone_chat.update", &params)
                .await
                .map_err(|e| e.to_string()),
        ),
        StandaloneChatCall::Delete { chat_id } => {
            let res = client
                .call::<_, StandaloneChatDeleteResult>(
                    "standalone_chat.delete",
                    &StandaloneChatDeleteParams {
                        chat_id: chat_id.clone(),
                    },
                )
                .await
                .map_err(|e| e.to_string());
            StandaloneChatResult::Deleted {
                chat_id,
                result: res,
            }
        }
        StandaloneChatCall::LoadAttachments { chat_id } => {
            let result = client
                .call::<_, zerohead_core::StandaloneChatAttachmentsResult>(
                    "standalone_chat.attachments",
                    &zerohead_core::StandaloneChatAttachmentsParams {
                        chat_id: chat_id.clone(),
                        message_id: None,
                    },
                )
                .await
                .map(|r| r.attachments)
                .map_err(|e| e.to_string());
            StandaloneChatResult::LoadedAttachments { chat_id, result }
        }
        StandaloneChatCall::LoadUiBlocks { nav_gen, chat_id } => {
            let result = client
                .call::<_, Vec<zerohead_core::StandaloneChatUiBlockRecord>>(
                    "standalone_chat.ui_blocks",
                    &zerohead_core::StandaloneChatUiBlocksParams {
                        chat_id: chat_id.clone(),
                    },
                )
                .await
                .map_err(crate::format_tui_error);
            StandaloneChatResult::LoadedUiBlocks {
                nav_gen,
                chat_id,
                result,
            }
        }
    }
}

/// Available model choices `(Option<id>, display_label)` for an adapter, starting with `(None, "Default")`.
fn model_choices(adapter: AdapterKind, catalogs: &ModelCatalogs) -> Vec<(Option<String>, String)> {
    let mut out: Vec<(Option<String>, String)> = vec![(None, "Default".to_owned())];
    let catalog = catalogs.harness_catalog(adapter);
    for m in catalog.models {
        if out
            .iter()
            .any(|(id, _)| id.as_deref() == Some(m.id.as_str()))
        {
            continue;
        }
        let label = if m.label.trim().is_empty() || m.label == m.id {
            m.id.clone()
        } else {
            format!("{} ({})", m.label, m.id)
        };
        out.push((Some(m.id), label));
    }
    if matches!(adapter, AdapterKind::Pi | AdapterKind::Opencode) {
        for m in catalogs.openrouter_models() {
            let value = crate::slash::format_openrouter_catalog_model_id(adapter, &m.id);
            if !out
                .iter()
                .any(|(id, _)| id.as_deref() == Some(value.as_str()))
            {
                let base = m.label.trim();
                let label = if base.is_empty() || base == m.id || base == value {
                    format!("OpenRouter · {value}")
                } else if base.to_ascii_lowercase().contains("openrouter") {
                    format!("{base} ({value})")
                } else {
                    format!("{base} · OpenRouter ({value})")
                };
                out.push((Some(value), label));
            }
        }
    }
    out
}

/// Available effort choices `(Option<EffortLevel>, display_label)` for an adapter and optional model.
fn effort_choices(
    adapter: AdapterKind,
    model: Option<&str>,
    catalogs: &ModelCatalogs,
) -> Vec<(Option<EffortLevel>, String)> {
    let mut out: Vec<(Option<EffortLevel>, String)> = vec![(None, "Default".to_owned())];
    let catalog = catalogs.harness_catalog(adapter);
    let efforts: Vec<EffortLevel> = if let Some((entry, _)) =
        resolve_model(&catalog.models, model.unwrap_or(""))
        && !entry.effort_levels.is_empty()
    {
        entry.effort_levels.clone()
    } else if matches!(adapter, AdapterKind::Pi | AdapterKind::Opencode)
        && let Some(slug) = model.unwrap_or("").strip_prefix("openrouter/")
        && let Some((entry, _)) = resolve_model(&catalogs.openrouter_models(), slug)
        && !entry.effort_levels.is_empty()
    {
        entry.effort_levels.clone()
    } else {
        match adapter {
            AdapterKind::Antigravity => vec![
                EffortLevel::Off,
                EffortLevel::Low,
                EffortLevel::Medium,
                EffortLevel::High,
                EffortLevel::Xhigh,
                EffortLevel::Max,
            ],
            AdapterKind::Pi => vec![
                EffortLevel::Off,
                EffortLevel::Minimal,
                EffortLevel::Low,
                EffortLevel::Medium,
                EffortLevel::High,
                EffortLevel::Xhigh,
                EffortLevel::Max,
            ],
            _ => vec![
                EffortLevel::Low,
                EffortLevel::Medium,
                EffortLevel::High,
                EffortLevel::Xhigh,
                EffortLevel::Max,
            ],
        }
    };
    for e in efforts {
        out.push((Some(e), effort_label(e).to_owned()));
    }
    out
}

impl StandaloneChatState {
    pub fn reset(&mut self) {
        let next_gen = self.nav_gen.wrapping_add(1);
        *self = Self {
            nav_gen: next_gen,
            ..Self::default()
        };
    }

    pub fn bump_nav_gen(&mut self) -> u64 {
        self.nav_gen = self.nav_gen.wrapping_add(1);
        self.nav_gen
    }

    pub fn is_capturing_text(&self) -> bool {
        self.history.modal() || matches!(self.view, StandaloneChatView::Compose { .. })
    }

    pub fn ensure_loaded(&mut self, api_level: u32) -> Vec<StandaloneChatCall> {
        if api_level < STANDALONE_CHAT_API_LEVEL || self.loaded || self.loading {
            return Vec::new();
        }
        self.include_archived |= api_level >= zerohead_core::CHAT_PARITY_API_LEVEL;
        self.loading = true;
        vec![StandaloneChatCall::List {
            include_archived: self.include_archived,
        }]
    }

    /// Calls to issue after a WebSocket reconnect while the user is on the Standalone Chat screen.
    pub fn reload_calls(&mut self, api_level: u32) -> Vec<StandaloneChatCall> {
        self.include_archived |= api_level >= zerohead_core::CHAT_PARITY_API_LEVEL;
        self.loading = true;
        let mut calls = vec![StandaloneChatCall::List {
            include_archived: self.include_archived,
        }];
        if let Some(chat) = &self.active_chat {
            let chat_id = chat.id.clone();
            calls.push(StandaloneChatCall::Get {
                nav_gen: self.nav_gen,
                chat_id: chat_id.clone(),
                before_message_id: None,
            });
            if api_level >= crate::attachments::ATTACHMENTS_API_LEVEL {
                calls.push(StandaloneChatCall::LoadAttachments {
                    chat_id: chat_id.clone(),
                });
            }
            if api_level >= crate::ui_blocks::UI_BLOCKS_API_LEVEL {
                calls.push(StandaloneChatCall::LoadUiBlocks {
                    nav_gen: self.nav_gen,
                    chat_id,
                });
            }
        }
        calls
    }

    pub fn apply(&mut self, result: StandaloneChatResult) -> Vec<StandaloneChatCall> {
        match result {
            StandaloneChatResult::Listed(Ok(res)) => {
                self.loaded = true;
                self.loading = false;
                self.error = None;
                self.chats = res.chats;
                if self.selected >= self.chats.len() {
                    self.selected = self.chats.len().saturating_sub(1);
                }
            }
            StandaloneChatResult::Listed(Err(err)) => {
                self.loading = false;
                self.error = Some(err);
            }
            StandaloneChatResult::Loaded {
                nav_gen,
                chat_id,
                prepend,
                result,
            } => {
                // Drop stale responses after switching chats or returning to the list.
                if nav_gen != self.nav_gen
                    || self.active_chat.as_ref().map(|c| &c.id) != Some(&chat_id)
                {
                    return Vec::new();
                }
                match result {
                    Ok(res) => {
                        self.error = None;
                        self.active_chat = Some(res.chat);
                        self.has_more = res.has_more;
                        if prepend {
                            let mut merged = res.messages;
                            for existing in std::mem::take(&mut self.messages) {
                                if !merged.iter().any(|m| m.id == existing.id) {
                                    merged.push(existing);
                                }
                            }
                            self.messages = merged;
                        } else {
                            self.messages = res.messages;
                        }
                    }
                    Err(err) => {
                        self.error = Some(err);
                    }
                }
            }
            StandaloneChatResult::Created { nav_gen, result } => match result {
                Ok(res) => {
                    let chat_id = res.chat.id.clone();
                    self.upsert_chat(res.chat.clone());
                    // If the user navigated away before creation finished, refresh the sidebar
                    // list silently without hijacking the current chat or view.
                    if nav_gen != self.nav_gen {
                        return Vec::new();
                    }
                    self.error = None;
                    let same_chat = self.active_chat.as_ref().is_some_and(|c| c.id == chat_id);
                    self.active_chat = Some(res.chat);
                    if !same_chat {
                        self.messages.clear();
                        self.attachments.clear();
                        self.ui_blocks.clear();
                        self.has_more = false;
                    }
                    if let Some(u) = res.user_message {
                        self.merge_message(u);
                    }
                    if let Some(a) = res.assistant_message {
                        let asst_id = a.id.clone();
                        self.merge_message(a);
                        let still_running = self
                            .messages
                            .iter()
                            .find(|m| m.id == asst_id)
                            .is_some_and(|m| m.status == StandaloneChatMessageStatus::Running);
                        if let Some(ref mut c) = self.active_chat
                            && c.id == chat_id
                        {
                            c.is_running = still_running;
                        }
                    }
                    self.view = StandaloneChatView::Chat {
                        chat_id,
                        scroll: 0,
                        follow_tail: true,
                    };
                }
                Err(err) => {
                    if nav_gen == self.nav_gen {
                        self.error = Some(err);
                    }
                }
            },
            StandaloneChatResult::Sent {
                nav_gen,
                chat_id,
                result,
            } => {
                // Drop stale send responses if the user navigated to a different chat or list.
                if nav_gen != self.nav_gen
                    || self.active_chat.as_ref().map(|c| &c.id) != Some(&chat_id)
                {
                    return Vec::new();
                }
                match result {
                    Ok(res) => {
                        self.error = None;
                        let asst_id = res.assistant_message.id.clone();
                        self.merge_message(res.user_message);
                        self.merge_message(res.assistant_message);
                        let still_running = self
                            .messages
                            .iter()
                            .find(|m| m.id == asst_id)
                            .is_some_and(|m| m.status == StandaloneChatMessageStatus::Running);
                        if let Some(ref mut c) = self.active_chat
                            && c.id == chat_id
                            && still_running
                        {
                            c.is_running = true;
                        }
                        if !matches!(self.view, StandaloneChatView::Compose { .. }) {
                            self.view = StandaloneChatView::Chat {
                                chat_id,
                                scroll: 0,
                                follow_tail: true,
                            };
                        }
                    }
                    Err(err) => {
                        self.error = Some(err);
                    }
                }
            }
            StandaloneChatResult::Cancelled(Ok(_)) => {
                self.notice = Some("Stopping reply…".into());
            }
            StandaloneChatResult::Cancelled(Err(err)) => {
                self.error = Some(err);
            }
            StandaloneChatResult::Updated(Ok(res)) => {
                self.error = None;
                let chat_id = res.chat.id.clone();
                self.upsert_chat(res.chat.clone());
                if self
                    .active_chat
                    .as_ref()
                    .is_some_and(|c| c.id == res.chat.id)
                {
                    self.active_chat = Some(res.chat);
                }
                if matches!(
                    self.view,
                    StandaloneChatView::PickCompany { .. }
                        | StandaloneChatView::PickAdapter { .. }
                        | StandaloneChatView::PickModel { .. }
                        | StandaloneChatView::PickEffort { .. }
                ) {
                    self.view = StandaloneChatView::Chat {
                        chat_id,
                        scroll: 0,
                        follow_tail: true,
                    };
                }
            }
            StandaloneChatResult::Updated(Err(err)) => {
                self.error = Some(err);
            }
            StandaloneChatResult::Deleted { chat_id, result } => match result {
                Ok(_) => {
                    self.error = None;
                    self.chats.retain(|c| c.id != chat_id);
                    if self.selected >= self.chats.len() {
                        self.selected = self.chats.len().saturating_sub(1);
                    }
                    self.history.deleted(&chat_id);
                    if self.active_chat.as_ref().is_some_and(|c| c.id == chat_id) {
                        self.close_chat();
                    } else if self.active_chat.is_none() {
                        self.view = StandaloneChatView::List;
                    }
                }
                Err(err) => {
                    self.error = Some(err);
                }
            },
            StandaloneChatResult::LoadedAttachments { chat_id, result } => {
                if self.active_chat.as_ref().is_some_and(|c| c.id == chat_id)
                    && let Ok(list) = result
                {
                    self.attachments = list;
                }
            }
            StandaloneChatResult::LoadedUiBlocks {
                nav_gen,
                chat_id,
                result,
            } => {
                if nav_gen == self.nav_gen
                    && self.active_chat.as_ref().is_some_and(|c| c.id == chat_id)
                    && let Ok(list) = result
                {
                    self.ui_blocks = list.into_iter().filter(|b| b.chat_id == chat_id).collect();
                }
            }
        }
        Vec::new()
    }

    pub(crate) fn check_selection(&mut self) {
        if self
            .active_chat
            .as_ref()
            .is_some_and(|active| !self.chats.iter().any(|c| c.id == active.id))
        {
            self.close_chat();
        }
    }

    fn close_chat(&mut self) {
        self.bump_nav_gen();
        self.active_chat = None;
        self.messages.clear();
        self.attachments.clear();
        self.ui_blocks.clear();
        self.has_more = false;
        self.view = StandaloneChatView::List;
        self.history.close();
    }

    pub fn apply_install_event(&mut self, event: &InstallEvent) {
        match event {
            InstallEvent::StandaloneChatUpdated { chat, message } => {
                self.upsert_chat((**chat).clone());
                if self.active_chat.as_ref().is_some_and(|c| c.id == chat.id) {
                    self.active_chat = Some((**chat).clone());
                    if let Some(msg) = message {
                        self.merge_message(msg.clone());
                        if msg.status != StandaloneChatMessageStatus::Running {
                            self.activity = None;
                        }
                    }
                }
            }
            InstallEvent::StandaloneChatDelta {
                chat_id,
                message_id,
                delta,
                activity,
                ..
            } => {
                if self.active_chat.as_ref().is_some_and(|c| c.id == *chat_id) {
                    if let Some(act) = activity {
                        self.activity = Some(act.clone());
                    }
                    if !delta.is_empty()
                        && let Some(msg) = self.messages.iter_mut().find(|m| m.id == *message_id)
                        && msg.status == StandaloneChatMessageStatus::Running
                    {
                        msg.content.push_str(delta);
                        self.activity = None;
                    }
                }
            }
            InstallEvent::StandaloneChatDeleted { chat_id } => {
                self.chats.retain(|c| c.id != *chat_id);
                if self.selected >= self.chats.len() {
                    self.selected = self.chats.len().saturating_sub(1);
                }
                self.history.deleted(chat_id);
                if self.active_chat.as_ref().is_some_and(|c| c.id == *chat_id) {
                    self.close_chat();
                }
            }
            InstallEvent::StandaloneChatAttachmentCreated {
                chat_id,
                attachment,
            } => {
                if self.active_chat.as_ref().is_some_and(|c| c.id == *chat_id) {
                    if let Some(existing) =
                        self.attachments.iter_mut().find(|a| a.id == attachment.id)
                    {
                        *existing = (**attachment).clone();
                    } else {
                        self.attachments.push((**attachment).clone());
                    }
                }
            }
            InstallEvent::StandaloneChatAttachmentDeleted {
                chat_id,
                attachment_id,
            } if self.active_chat.as_ref().is_some_and(|c| c.id == *chat_id) => {
                self.attachments.retain(|a| a.id != *attachment_id);
            }
            InstallEvent::StandaloneChatUiBlockCreated { chat_id, block }
            | InstallEvent::StandaloneChatUiBlockUpdated { chat_id, block }
                if self.active_chat.as_ref().is_some_and(|c| c.id == *chat_id) =>
            {
                crate::ui_blocks::upsert_standalone_block(&mut self.ui_blocks, (**block).clone());
            }
            _ => {}
        }
    }

    /// Applies a `slash.execute` control notice result (updating chat summary, merging the
    /// persisted `command_notice` message, and returning to the chat view).
    pub fn apply_slash_notice(
        &mut self,
        updated_chat: Option<StandaloneChatSummary>,
        message: Option<StandaloneChatMessage>,
        fallback_notice: String,
    ) {
        self.error = None;
        if let Some(chat) = updated_chat {
            let chat_id = chat.id.clone();
            let switched = self.active_chat.as_ref().is_some_and(|c| c.id != chat_id);
            self.upsert_chat(chat.clone());
            self.active_chat = Some(chat);
            if switched {
                self.bump_nav_gen();
                self.messages.clear();
                self.attachments.clear();
                self.ui_blocks.clear();
                self.has_more = false;
            }
            if let Some(msg) = message {
                self.merge_message(msg);
                self.notice = None;
            } else {
                self.notice = Some(fallback_notice);
            }
            self.view = StandaloneChatView::Chat {
                chat_id,
                scroll: 0,
                follow_tail: true,
            };
        } else if let Some(msg) = message {
            self.merge_message(msg);
            self.notice = None;
            if let Some(chat) = self.active_chat.as_ref() {
                self.view = StandaloneChatView::Chat {
                    chat_id: chat.id.clone(),
                    scroll: 0,
                    follow_tail: true,
                };
            }
        } else {
            self.notice = Some(fallback_notice);
        }
    }

    fn upsert_chat(&mut self, chat: StandaloneChatSummary) {
        if !self.include_archived && chat.archived_at.is_some() {
            self.chats.retain(|c| c.id != chat.id);
            return;
        }
        if let Some(existing) = self.chats.iter_mut().find(|c| c.id == chat.id) {
            *existing = chat;
        } else {
            self.chats.push(chat);
        }
        self.chats.sort_by(|a, b| {
            b.last_message_at
                .cmp(&a.last_message_at)
                .then(b.id.cmp(&a.id))
        });
    }

    /// Merges an incoming message without overwriting already-completed turns or longer streamed
    /// deltas with a stale `running` placeholder from an RPC response, and keeps transcript order
    /// stable regardless of response-first vs event-first arrival order.
    fn merge_message(&mut self, incoming: StandaloneChatMessage) {
        if let Some(existing) = self.messages.iter_mut().find(|m| m.id == incoming.id) {
            if incoming.status == StandaloneChatMessageStatus::Running {
                if existing.status != StandaloneChatMessageStatus::Running {
                    return;
                }
                if existing.content.len() > incoming.content.len() {
                    return;
                }
            }
            *existing = incoming;
        } else {
            self.messages.push(incoming);
        }
        self.messages.sort_by(|a, b| {
            let role_rank = |r: StandaloneChatRole| match r {
                StandaloneChatRole::User => 0u8,
                StandaloneChatRole::Assistant => 1u8,
            };
            a.created_at
                .cmp(&b.created_at)
                .then_with(|| role_rank(a.role).cmp(&role_rank(b.role)))
                .then_with(|| a.id.as_str().cmp(b.id.as_str()))
        });
    }

    pub fn on_key(
        &mut self,
        key: KeyEvent,
        companies: &[Company],
        connected_adapters: &[AdapterKind],
        model_catalogs: &ModelCatalogs,
        api_level: u32,
    ) -> Option<StandaloneChatEffect> {
        if api_level < STANDALONE_CHAT_API_LEVEL {
            return None;
        }
        match self.view.clone() {
            StandaloneChatView::List => match key.code {
                KeyCode::Down | KeyCode::Char('j') => {
                    if !self.chats.is_empty() && self.selected + 1 < self.chats.len() {
                        self.selected += 1;
                    }
                    Some(StandaloneChatEffect::Handled)
                }
                KeyCode::Up | KeyCode::Char('k') => {
                    self.selected = self.selected.saturating_sub(1);
                    Some(StandaloneChatEffect::Handled)
                }
                KeyCode::Enter => {
                    let chat = self.chats.get(self.selected)?.clone();
                    let chat_id = chat.id.clone();
                    let nav_gen = self.bump_nav_gen();
                    self.active_chat = Some(chat);
                    self.messages.clear();
                    self.attachments.clear();
                    self.ui_blocks.clear();
                    self.has_more = false;
                    self.notice = None;
                    self.view = StandaloneChatView::Chat {
                        chat_id: chat_id.clone(),
                        scroll: 0,
                        follow_tail: true,
                    };
                    let mut calls = vec![StandaloneChatCall::Get {
                        nav_gen,
                        chat_id: chat_id.clone(),
                        before_message_id: None,
                    }];
                    if api_level >= crate::attachments::ATTACHMENTS_API_LEVEL {
                        calls.push(StandaloneChatCall::LoadAttachments {
                            chat_id: chat_id.clone(),
                        });
                    }
                    if api_level >= crate::ui_blocks::UI_BLOCKS_API_LEVEL {
                        calls.push(StandaloneChatCall::LoadUiBlocks { nav_gen, chat_id });
                    }
                    Some(StandaloneChatEffect::Calls(calls))
                }
                KeyCode::Char('n') => {
                    let adapter = connected_adapters
                        .first()
                        .copied()
                        .unwrap_or(AdapterKind::ClaudeCode);
                    // Clear any stale active_chat and bump nav_gen so delayed responses from a
                    // previous chat cannot hijack the new-chat composer.
                    self.bump_nav_gen();
                    self.active_chat = None;
                    self.messages.clear();
                    self.attachments.clear();
                    self.ui_blocks.clear();
                    self.has_more = false;
                    self.error = None;
                    self.notice = None;
                    self.view = StandaloneChatView::Compose {
                        chat_id: None,
                        adapter,
                        model: None,
                        effort: None,
                        company_id: None,
                        buffer: String::new(),
                    };
                    Some(StandaloneChatEffect::Handled)
                }
                KeyCode::Char('a') => {
                    self.include_archived = !self.include_archived;
                    self.loading = true;
                    Some(StandaloneChatEffect::Calls(vec![
                        StandaloneChatCall::List {
                            include_archived: self.include_archived,
                        },
                    ]))
                }
                KeyCode::Char('d') => {
                    let chat = self.chats.get(self.selected)?.clone();
                    self.view = StandaloneChatView::ConfirmDelete {
                        chat_id: chat.id,
                        title: chat.title,
                    };
                    Some(StandaloneChatEffect::Handled)
                }
                KeyCode::Char('r') => {
                    self.loading = true;
                    Some(StandaloneChatEffect::Calls(vec![
                        StandaloneChatCall::List {
                            include_archived: self.include_archived,
                        },
                    ]))
                }
                _ => None,
            },
            StandaloneChatView::Chat {
                chat_id,
                scroll,
                follow_tail,
            } => {
                let max_scroll = self.last_render_max_scroll.get();
                match key.code {
                    KeyCode::Esc | KeyCode::Backspace => {
                        self.close_chat();
                        Some(StandaloneChatEffect::Handled)
                    }
                    KeyCode::Down | KeyCode::Char('j') => {
                        let base = if follow_tail {
                            max_scroll
                        } else {
                            scroll.min(max_scroll)
                        };
                        let next = base.saturating_add(1).min(max_scroll);
                        self.view = StandaloneChatView::Chat {
                            chat_id,
                            scroll: next,
                            follow_tail: next >= max_scroll,
                        };
                        Some(StandaloneChatEffect::Handled)
                    }
                    KeyCode::Up | KeyCode::Char('k') => {
                        let base = if follow_tail {
                            max_scroll
                        } else {
                            scroll.min(max_scroll)
                        };
                        let next = base.saturating_sub(1);
                        self.view = StandaloneChatView::Chat {
                            chat_id,
                            scroll: next,
                            follow_tail: false,
                        };
                        Some(StandaloneChatEffect::Handled)
                    }
                    KeyCode::Char('G') | KeyCode::End => {
                        self.view = StandaloneChatView::Chat {
                            chat_id,
                            scroll: max_scroll,
                            follow_tail: true,
                        };
                        Some(StandaloneChatEffect::Handled)
                    }
                    KeyCode::Char('p') => {
                        if self.has_more
                            && let Some(first) = self.messages.first()
                        {
                            return Some(StandaloneChatEffect::Calls(vec![
                                StandaloneChatCall::Get {
                                    nav_gen: self.nav_gen,
                                    chat_id,
                                    before_message_id: Some(first.id.clone()),
                                },
                            ]));
                        }
                        Some(StandaloneChatEffect::Handled)
                    }
                    KeyCode::Char('m') => {
                        let adapter = self
                            .active_chat
                            .as_ref()
                            .map(|c| c.adapter)
                            .unwrap_or(AdapterKind::ClaudeCode);
                        let model = self.active_chat.as_ref().and_then(|c| c.model.clone());
                        let effort = self.active_chat.as_ref().and_then(|c| c.effort);
                        let company_id =
                            self.active_chat.as_ref().and_then(|c| c.company_id.clone());
                        self.error = None;
                        self.view = StandaloneChatView::Compose {
                            chat_id: Some(chat_id),
                            adapter,
                            model,
                            effort,
                            company_id,
                            buffer: String::new(),
                        };
                        Some(StandaloneChatEffect::Handled)
                    }
                    KeyCode::Char('g') => {
                        self.view = StandaloneChatView::PickCompany {
                            chat_id,
                            selected: 0,
                        };
                        Some(StandaloneChatEffect::Handled)
                    }
                    KeyCode::Char('s') => {
                        self.view = StandaloneChatView::PickAdapter {
                            chat_id,
                            selected: 0,
                        };
                        Some(StandaloneChatEffect::Handled)
                    }
                    KeyCode::Char('o') => {
                        let selected = self
                            .active_chat
                            .as_ref()
                            .and_then(|c| {
                                let choices = model_choices(c.adapter, model_catalogs);
                                choices
                                    .iter()
                                    .position(|(id, _)| id.as_deref() == c.model.as_deref())
                            })
                            .unwrap_or(0);
                        self.view = StandaloneChatView::PickModel { chat_id, selected };
                        Some(StandaloneChatEffect::Handled)
                    }
                    KeyCode::Char('e') => {
                        let selected = self
                            .active_chat
                            .as_ref()
                            .and_then(|c| {
                                let choices =
                                    effort_choices(c.adapter, c.model.as_deref(), model_catalogs);
                                choices.iter().position(|(eff, _)| *eff == c.effort)
                            })
                            .unwrap_or(0);
                        self.view = StandaloneChatView::PickEffort { chat_id, selected };
                        Some(StandaloneChatEffect::Handled)
                    }
                    KeyCode::Char('x') => Some(StandaloneChatEffect::Calls(vec![
                        StandaloneChatCall::Cancel { chat_id },
                    ])),
                    KeyCode::Char('r') => {
                        let mut calls = vec![StandaloneChatCall::Get {
                            nav_gen: self.nav_gen,
                            chat_id: chat_id.clone(),
                            before_message_id: None,
                        }];
                        if api_level >= crate::attachments::ATTACHMENTS_API_LEVEL {
                            calls.push(StandaloneChatCall::LoadAttachments {
                                chat_id: chat_id.clone(),
                            });
                        }
                        if api_level >= crate::ui_blocks::UI_BLOCKS_API_LEVEL {
                            calls.push(StandaloneChatCall::LoadUiBlocks {
                                nav_gen: self.nav_gen,
                                chat_id,
                            });
                        }
                        Some(StandaloneChatEffect::Calls(calls))
                    }
                    _ => None,
                }
            }
            StandaloneChatView::Compose {
                chat_id,
                adapter,
                model,
                effort,
                company_id,
                mut buffer,
            } => match key.code {
                KeyCode::Esc => {
                    self.error = None;
                    if chat_id.is_none() {
                        self.bump_nav_gen();
                    }
                    self.view = match chat_id {
                        Some(id) => StandaloneChatView::Chat {
                            chat_id: id,
                            scroll: 0,
                            follow_tail: true,
                        },
                        None => StandaloneChatView::List,
                    };
                    Some(StandaloneChatEffect::Handled)
                }
                KeyCode::Enter => {
                    let trimmed = buffer.trim().to_owned();
                    if trimmed.is_empty() {
                        return Some(StandaloneChatEffect::Handled);
                    }
                    let nav_gen = self.nav_gen;
                    let call = match chat_id.clone() {
                        Some(id) => StandaloneChatCall::Send {
                            nav_gen,
                            params: StandaloneChatSendParams {
                                staged_upload_ids: None,
                                chat_id: id,
                                content: trimmed,
                            },
                        },
                        None => StandaloneChatCall::Create {
                            nav_gen,
                            params: StandaloneChatCreateParams {
                                title: None,
                                adapter,
                                model,
                                effort,
                                company_id,
                                initial_message: Some(trimmed),
                            },
                        },
                    };
                    self.view = match chat_id {
                        Some(id) => StandaloneChatView::Chat {
                            chat_id: id,
                            scroll: 0,
                            follow_tail: true,
                        },
                        None => StandaloneChatView::List,
                    };
                    Some(StandaloneChatEffect::Calls(vec![call]))
                }
                KeyCode::Backspace => {
                    buffer.pop();
                    self.view = StandaloneChatView::Compose {
                        chat_id,
                        adapter,
                        model,
                        effort,
                        company_id,
                        buffer,
                    };
                    Some(StandaloneChatEffect::Handled)
                }
                KeyCode::Char(ch) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                    buffer.push(ch);
                    self.view = StandaloneChatView::Compose {
                        chat_id,
                        adapter,
                        model,
                        effort,
                        company_id,
                        buffer,
                    };
                    Some(StandaloneChatEffect::Handled)
                }
                _ => Some(StandaloneChatEffect::Handled),
            },
            StandaloneChatView::PickCompany { chat_id, selected } => {
                // Option 0 = Independent (no company); 1..=companies.len() = companies.
                let total = companies.len() + 1;
                match key.code {
                    KeyCode::Esc => {
                        self.view = StandaloneChatView::Chat {
                            chat_id,
                            scroll: 0,
                            follow_tail: true,
                        };
                        Some(StandaloneChatEffect::Handled)
                    }
                    KeyCode::Down | KeyCode::Char('j') => {
                        let next = (selected + 1).min(total.saturating_sub(1));
                        self.view = StandaloneChatView::PickCompany {
                            chat_id,
                            selected: next,
                        };
                        Some(StandaloneChatEffect::Handled)
                    }
                    KeyCode::Up | KeyCode::Char('k') => {
                        self.view = StandaloneChatView::PickCompany {
                            chat_id,
                            selected: selected.saturating_sub(1),
                        };
                        Some(StandaloneChatEffect::Handled)
                    }
                    KeyCode::Enter => {
                        let next_company_id: Option<CompanyId> = if selected == 0 {
                            None
                        } else {
                            companies.get(selected - 1).map(|c| c.id.clone())
                        };
                        Some(StandaloneChatEffect::Calls(vec![
                            StandaloneChatCall::Update(StandaloneChatUpdateParams {
                                chat_id,
                                title: None,
                                adapter: None,
                                model: None,
                                effort: None,
                                company_id: Some(next_company_id),
                                archived: None,
                            }),
                        ]))
                    }
                    _ => Some(StandaloneChatEffect::Handled),
                }
            }
            StandaloneChatView::PickAdapter { chat_id, selected } => {
                let choices: Vec<AdapterKind> = if connected_adapters.is_empty() {
                    CHAT_ADAPTERS.to_vec()
                } else {
                    connected_adapters.to_vec()
                };
                match key.code {
                    KeyCode::Esc => {
                        self.view = StandaloneChatView::Chat {
                            chat_id,
                            scroll: 0,
                            follow_tail: true,
                        };
                        Some(StandaloneChatEffect::Handled)
                    }
                    KeyCode::Down | KeyCode::Char('j') => {
                        let next = (selected + 1).min(choices.len().saturating_sub(1));
                        self.view = StandaloneChatView::PickAdapter {
                            chat_id,
                            selected: next,
                        };
                        Some(StandaloneChatEffect::Handled)
                    }
                    KeyCode::Up | KeyCode::Char('k') => {
                        self.view = StandaloneChatView::PickAdapter {
                            chat_id,
                            selected: selected.saturating_sub(1),
                        };
                        Some(StandaloneChatEffect::Handled)
                    }
                    KeyCode::Enter => {
                        let chosen = choices.get(selected).copied()?;
                        Some(StandaloneChatEffect::Calls(vec![
                            StandaloneChatCall::Update(StandaloneChatUpdateParams {
                                chat_id,
                                title: None,
                                adapter: Some(chosen),
                                model: Some(None),
                                effort: Some(None),
                                company_id: None,
                                archived: None,
                            }),
                        ]))
                    }
                    _ => Some(StandaloneChatEffect::Handled),
                }
            }
            StandaloneChatView::PickModel { chat_id, selected } => {
                let adapter = self
                    .active_chat
                    .as_ref()
                    .map(|c| c.adapter)
                    .unwrap_or(AdapterKind::ClaudeCode);
                let choices = model_choices(adapter, model_catalogs);
                match key.code {
                    KeyCode::Esc => {
                        self.view = StandaloneChatView::Chat {
                            chat_id,
                            scroll: 0,
                            follow_tail: true,
                        };
                        Some(StandaloneChatEffect::Handled)
                    }
                    KeyCode::Down | KeyCode::Char('j') => {
                        let next = (selected + 1).min(choices.len().saturating_sub(1));
                        self.view = StandaloneChatView::PickModel {
                            chat_id,
                            selected: next,
                        };
                        Some(StandaloneChatEffect::Handled)
                    }
                    KeyCode::Up | KeyCode::Char('k') => {
                        self.view = StandaloneChatView::PickModel {
                            chat_id,
                            selected: selected.saturating_sub(1),
                        };
                        Some(StandaloneChatEffect::Handled)
                    }
                    KeyCode::Enter => {
                        let (chosen_model, _) = choices.get(selected)?.clone();
                        // Clear effort if the newly selected model does not support the current effort.
                        let next_effort = self.active_chat.as_ref().and_then(|c| {
                            let cur = c.effort?;
                            let supported =
                                effort_choices(adapter, chosen_model.as_deref(), model_catalogs);
                            if supported.iter().any(|(eff, _)| *eff == Some(cur)) {
                                None
                            } else {
                                Some(None)
                            }
                        });
                        Some(StandaloneChatEffect::Calls(vec![
                            StandaloneChatCall::Update(StandaloneChatUpdateParams {
                                chat_id,
                                title: None,
                                adapter: None,
                                model: Some(chosen_model),
                                effort: next_effort,
                                company_id: None,
                                archived: None,
                            }),
                        ]))
                    }
                    _ => Some(StandaloneChatEffect::Handled),
                }
            }
            StandaloneChatView::PickEffort { chat_id, selected } => {
                let adapter = self
                    .active_chat
                    .as_ref()
                    .map(|c| c.adapter)
                    .unwrap_or(AdapterKind::ClaudeCode);
                let model = self.active_chat.as_ref().and_then(|c| c.model.as_deref());
                let choices = effort_choices(adapter, model, model_catalogs);
                match key.code {
                    KeyCode::Esc => {
                        self.view = StandaloneChatView::Chat {
                            chat_id,
                            scroll: 0,
                            follow_tail: true,
                        };
                        Some(StandaloneChatEffect::Handled)
                    }
                    KeyCode::Down | KeyCode::Char('j') => {
                        let next = (selected + 1).min(choices.len().saturating_sub(1));
                        self.view = StandaloneChatView::PickEffort {
                            chat_id,
                            selected: next,
                        };
                        Some(StandaloneChatEffect::Handled)
                    }
                    KeyCode::Up | KeyCode::Char('k') => {
                        self.view = StandaloneChatView::PickEffort {
                            chat_id,
                            selected: selected.saturating_sub(1),
                        };
                        Some(StandaloneChatEffect::Handled)
                    }
                    KeyCode::Enter => {
                        let chosen_effort = choices.get(selected).map(|(e, _)| *e)?;
                        Some(StandaloneChatEffect::Calls(vec![
                            StandaloneChatCall::Update(StandaloneChatUpdateParams {
                                chat_id,
                                title: None,
                                adapter: None,
                                model: None,
                                effort: Some(chosen_effort),
                                company_id: None,
                                archived: None,
                            }),
                        ]))
                    }
                    _ => Some(StandaloneChatEffect::Handled),
                }
            }
            StandaloneChatView::ConfirmDelete { chat_id, .. } => match key.code {
                KeyCode::Char('y') | KeyCode::Enter => Some(StandaloneChatEffect::Calls(vec![
                    StandaloneChatCall::Delete { chat_id },
                ])),
                KeyCode::Char('n') | KeyCode::Esc => {
                    self.view = StandaloneChatView::List;
                    Some(StandaloneChatEffect::Handled)
                }
                _ => Some(StandaloneChatEffect::Handled),
            },
        }
    }
}

pub fn connected_chat_adapters(app: &AppState) -> Vec<AdapterKind> {
    app.harnesses
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .filter(|h| h.state == HarnessState::Connected && CHAT_ADAPTERS.contains(&h.harness))
        .map(|h| h.harness)
        .collect()
}

pub fn keybar(app: &AppState) -> &'static str {
    if app.ui_blocks_overlay.open {
        return crate::ui_blocks::overlay_keybar(&app.ui_blocks_overlay);
    }
    if app.attachments_overlay.open {
        return "j/k Move  o Open  Esc Close";
    }
    if app.api_level >= zerohead_core::CHAT_PARITY_API_LEVEL {
        return crate::old_chats::keybar(app);
    }
    match app.standalone_chat.view {
        StandaloneChatView::List => "j/k Move  Enter Open  n New  a Archived  d Delete  r Refresh",
        StandaloneChatView::Chat { .. } => {
            let has_cards = app
                .active_ui_block_targets()
                .iter()
                .any(crate::ui_blocks::UiBlockTarget::is_interactive);
            match (!app.standalone_chat.attachments.is_empty(), has_cards) {
                (true, true) => {
                    "j/k Scroll  m Msg  u Cards  v Attach  g Co  s Tool  o Model  e Effort  x Stop  Esc"
                }
                (false, true) => {
                    "j/k Scroll  m Msg  u Cards  g Company  s Tool  o Model  e Effort  x Stop  Esc Back"
                }
                (true, false) => {
                    "j/k Scroll  m Msg  v Attachments  g Company  s Tool  o Model  e Effort  p Older  x Stop  Esc Back"
                }
                (false, false) => {
                    "j/k Scroll  m Msg  g Company  s Tool  o Model  e Effort  p Older  x Stop  Esc Back"
                }
            }
        }
        StandaloneChatView::Compose { .. } => "Enter Send  Esc Cancel",
        StandaloneChatView::PickCompany { .. }
        | StandaloneChatView::PickAdapter { .. }
        | StandaloneChatView::PickModel { .. }
        | StandaloneChatView::PickEffort { .. } => "j/k Pick  Enter Apply  Esc Cancel",
        StandaloneChatView::ConfirmDelete { .. } => "y Delete  n/Esc Cancel",
    }
}

pub fn render(frame: &mut Frame, area: Rect, app: &AppState, _now_ms: i64, palette: &Palette) {
    if app.api_level < STANDALONE_CHAT_API_LEVEL {
        let p = Paragraph::new("Standalone Chat requires server API level 42 or newer.")
            .style(Style::default().fg(palette.text_muted))
            .wrap(Wrap { trim: true });
        frame.render_widget(p, area);
        return;
    }

    let state = &app.standalone_chat;
    let history = app.api_level >= zerohead_core::CHAT_PARITY_API_LEVEL;
    if history && crate::old_chats::render(frame, area, app, palette) {
        return;
    }
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(2), Constraint::Min(3)])
        .split(area);

    let header_text = match &state.view {
        _ if history && state.notice.is_some() => {
            clean(state.notice.as_deref().unwrap_or_default())
        }
        _ if history => format!(
            "Old chats · {}",
            state
                .active_chat
                .as_ref()
                .map(|chat| clean(&chat.title))
                .unwrap_or_default()
        ),
        StandaloneChatView::List => {
            if state.include_archived {
                "Standalone Chat (including archived)".to_owned()
            } else {
                "Standalone Chat · Independent by default".to_owned()
            }
        }
        StandaloneChatView::Chat { .. }
        | StandaloneChatView::Compose { .. }
        | StandaloneChatView::PickCompany { .. }
        | StandaloneChatView::PickAdapter { .. }
        | StandaloneChatView::PickModel { .. }
        | StandaloneChatView::PickEffort { .. } => {
            if let Some(chat) = &state.active_chat {
                let scope = clean(chat.company_name.as_deref().unwrap_or("Independent"));
                let model = clean(chat.model.as_deref().unwrap_or("default"));
                let effort = chat
                    .effort
                    .map(|e: EffortLevel| format!(" · {}", zerohead_core::enum_str(&e)))
                    .unwrap_or_default();
                format!(
                    "{}  [{} · {}{} · {}]",
                    clean(&chat.title),
                    zerohead_core::enum_str(&chat.adapter),
                    model,
                    effort,
                    scope
                )
            } else {
                "New standalone chat".to_owned()
            }
        }
        StandaloneChatView::ConfirmDelete { title, .. } => {
            format!("Delete \"{}\"?", clean(title))
        }
    };

    let header = Paragraph::new(Line::from(Span::styled(
        header_text,
        Style::default()
            .fg(palette.text)
            .add_modifier(Modifier::BOLD),
    )));
    frame.render_widget(header, chunks[0]);

    let mut lines: Vec<Line<'static>> = Vec::new();
    if let Some(err) = &state.error {
        lines.push(Line::from(Span::styled(
            format!("Error: {}", clean(err)),
            Style::default().fg(palette.light),
        )));
        lines.push(Line::from(""));
    }
    if !history && let Some(note) = &state.notice {
        lines.push(Line::from(Span::styled(
            clean(note),
            Style::default().fg(palette.text_muted),
        )));
        lines.push(Line::from(""));
    }

    match &state.view {
        StandaloneChatView::List => {
            if state.chats.is_empty() {
                lines.push(Line::from(Span::styled(
                    "No standalone chats yet. Press `n` to start an independent chat.",
                    Style::default().fg(palette.text_muted),
                )));
            } else {
                for (i, chat) in state.chats.iter().enumerate() {
                    let marker = if i == state.selected { "▸ " } else { "  " };
                    let scope = clean(chat.company_name.as_deref().unwrap_or("Independent"));
                    let running = if chat.is_running { " ●" } else { "" };
                    let style = if i == state.selected {
                        Style::default()
                            .fg(palette.text)
                            .add_modifier(Modifier::BOLD)
                    } else {
                        Style::default().fg(palette.text_secondary)
                    };
                    lines.push(Line::from(Span::styled(
                        format!("{marker}{}{}  [{}]", clean(&chat.title), running, scope),
                        style,
                    )));
                    if let Some(preview) = &chat.last_preview {
                        lines.push(Line::from(Span::styled(
                            format!("    {}", clean(preview)),
                            Style::default().fg(palette.text_muted),
                        )));
                    }
                }
            }
        }
        StandaloneChatView::Chat {
            chat_id,
            scroll,
            follow_tail,
        } => {
            if state.has_more {
                lines.push(Line::from(Span::styled(
                    "↑ Press `p` to load earlier messages",
                    Style::default().fg(palette.text_muted),
                )));
                lines.push(Line::from(""));
            }
            if state.messages.is_empty() {
                lines.push(Line::from(Span::styled(
                    if history {
                        "No messages."
                    } else {
                        "No messages yet. Press `m` to send a message."
                    },
                    Style::default().fg(palette.text_muted),
                )));
            } else {
                for msg in &state.messages {
                    let is_command_notice = msg.message_kind
                        == Some(zerohead_core::StandaloneChatMessageKind::CommandNotice)
                        || (msg.role == StandaloneChatRole::Assistant && msg.invocation.is_some());
                    if is_command_notice {
                        let prefix = msg
                            .invocation
                            .as_ref()
                            .map(|inv| format!("· {} — ", clean(&inv.command)))
                            .unwrap_or_else(|| "· ".to_owned());
                        let safe_content = sanitize_notes_text(&msg.content);
                        let mut first = true;
                        for text_line in safe_content.lines() {
                            let line_str = if first {
                                first = false;
                                format!("{prefix}{text_line}")
                            } else {
                                format!("  {text_line}")
                            };
                            lines.push(Line::from(Span::styled(
                                line_str,
                                Style::default().fg(palette.text_muted),
                            )));
                        }
                        if first {
                            lines.push(Line::from(Span::styled(
                                prefix.trim_end().to_owned(),
                                Style::default().fg(palette.text_muted),
                            )));
                        }
                        if msg.status == StandaloneChatMessageStatus::Running {
                            let label = clean(state.activity.as_deref().unwrap_or("Compacting…"));
                            lines.push(Line::from(Span::styled(
                                format!("● {label}"),
                                Style::default().fg(palette.water),
                            )));
                        } else if let Some(err) = &msg.error {
                            lines.push(Line::from(Span::styled(
                                format!("! {}", clean(err)),
                                Style::default().fg(palette.light),
                            )));
                        }
                        lines.push(Line::from(""));
                        continue;
                    }
                    let speaker = match msg.role {
                        StandaloneChatRole::User => "You",
                        StandaloneChatRole::Assistant => "Assistant",
                    };
                    let style = match msg.role {
                        StandaloneChatRole::User => Style::default()
                            .fg(palette.water)
                            .add_modifier(Modifier::BOLD),
                        StandaloneChatRole::Assistant => Style::default()
                            .fg(palette.text)
                            .add_modifier(Modifier::BOLD),
                    };
                    lines.push(Line::from(Span::styled(speaker.to_owned(), style)));
                    if msg.role == StandaloneChatRole::User
                        && let Some(inv) = msg.invocation.as_ref()
                    {
                        let (badge, args) = crate::slash::format_invocation_user_text(inv);
                        let mut spans = vec![Span::styled(
                            badge,
                            Style::default()
                                .fg(palette.text)
                                .add_modifier(Modifier::BOLD),
                        )];
                        if let Some(args) = args {
                            spans.push(Span::styled(
                                format!(" {args}"),
                                Style::default().fg(palette.text),
                            ));
                        }
                        lines.push(Line::from(spans));
                    } else {
                        let safe_content = sanitize_notes_text(&msg.content);
                        for text_line in safe_content.lines() {
                            lines.push(Line::from(Span::styled(
                                text_line.to_owned(),
                                Style::default().fg(palette.text),
                            )));
                        }
                    }
                    for block in state
                        .ui_blocks
                        .iter()
                        .filter(|b| b.chat_id == *chat_id && b.turn_id == msg.id)
                    {
                        lines.extend(crate::ui_blocks::render_standalone_block_lines(
                            block, palette, history,
                        ));
                    }
                    for att in state
                        .attachments
                        .iter()
                        .filter(|a| a.message_id.as_ref() == Some(&msg.id))
                    {
                        lines.push(Line::from(Span::styled(
                            crate::attachments::format_summary_line(att),
                            Style::default().fg(palette.text_secondary),
                        )));
                    }
                    if msg.status == StandaloneChatMessageStatus::Running {
                        let label = clean(state.activity.as_deref().unwrap_or("Thinking…"));
                        lines.push(Line::from(Span::styled(
                            format!("● {label}"),
                            Style::default().fg(palette.water),
                        )));
                    } else if let Some(err) = &msg.error {
                        lines.push(Line::from(Span::styled(
                            format!("! {}", clean(err)),
                            Style::default().fg(palette.light),
                        )));
                    }
                    lines.push(Line::from(""));
                }
            }
            let wrap_width = usize::from(chunks[1].width.max(1));
            let total_rows: usize = lines
                .iter()
                .map(|line| 1.max(line.width().div_ceil(wrap_width)))
                .sum();
            let body = Paragraph::new(lines).wrap(Wrap { trim: false });
            let viewport = usize::from(chunks[1].height);
            let max_scroll = total_rows.saturating_sub(viewport).min(u16::MAX as usize) as u16;
            state.last_render_max_scroll.set(max_scroll);
            let effective_scroll = if *follow_tail {
                max_scroll
            } else {
                (*scroll).min(max_scroll)
            };
            frame.render_widget(body.scroll((effective_scroll, 0)), chunks[1]);
            if app.attachments_overlay.open {
                crate::attachments::draw_overlay(
                    frame,
                    area,
                    &app.attachments_overlay,
                    &state.attachments,
                    app.computers.is_remote(),
                    palette,
                );
            }
            if !history && app.ui_blocks_overlay.open {
                crate::ui_blocks::draw_overlay(frame, area, &app.ui_blocks_overlay, None, palette);
            }
            return;
        }
        StandaloneChatView::Compose {
            chat_id,
            adapter,
            model,
            effort,
            company_id,
            buffer,
        } => {
            // Render error/notice feedback visibly above the Compose input box.
            let feedback_h: u16 = if state.error.is_some() || state.notice.is_some() {
                u16::try_from(lines.len()).unwrap_or(4).min(4)
            } else {
                0
            };
            let compose_area = if feedback_h > 0 {
                let split = Layout::default()
                    .direction(Direction::Vertical)
                    .constraints([Constraint::Length(feedback_h), Constraint::Min(3)])
                    .split(chunks[1]);
                frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), split[0]);
                split[1]
            } else {
                chunks[1]
            };
            let title = if chat_id.is_none() {
                let scope = company_id
                    .as_ref()
                    .and_then(|cid| app.companies.iter().find(|c| &c.id == cid))
                    .map(|c| clean(&c.name))
                    .unwrap_or_else(|| "Independent".into());
                let m = clean(model.as_deref().unwrap_or("default"));
                let e = effort
                    .map(|ef| format!(" · {}", zerohead_core::enum_str(&ef)))
                    .unwrap_or_default();
                format!(
                    "New chat [{} · {m}{e} · {scope}] (Enter send, / commands, Esc cancel)",
                    zerohead_core::enum_str(adapter)
                )
            } else {
                "Message (Enter to send, / for commands, Esc to cancel)".into()
            };
            let block = Block::default().borders(Borders::ALL).title(title);
            let p = Paragraph::new(sanitize_notes_text(buffer))
                .block(block)
                .style(Style::default().fg(palette.text))
                .wrap(Wrap { trim: false });
            frame.render_widget(p, compose_area);
            let active_model = if chat_id.is_some() {
                state.active_chat.as_ref().and_then(|c| c.model.as_deref())
            } else {
                model.as_deref()
            };
            let picker_ctx = crate::slash::PickerContext {
                adapter: Some(*adapter),
                active_model,
                model_catalogs: &app.model_catalogs,
                harnesses: app.harnesses.as_deref().unwrap_or(&[]),
                companies: &app.companies,
            };
            crate::slash::render_overlay(
                frame,
                area,
                &app.slash,
                buffer,
                &picker_ctx,
                app.api_level,
                palette,
            );
            return;
        }
        StandaloneChatView::PickCompany { selected, .. } => {
            lines.push(Line::from(Span::styled(
                "Choose company context (switching clears session):",
                Style::default().fg(palette.text_muted),
            )));
            let ind_marker = if *selected == 0 { "▸ " } else { "  " };
            lines.push(Line::from(Span::styled(
                format!("{ind_marker}Independent (no company)"),
                Style::default().fg(palette.text),
            )));
            for (idx, company) in app.companies.iter().enumerate() {
                let marker = if *selected == idx + 1 { "▸ " } else { "  " };
                lines.push(Line::from(Span::styled(
                    format!("{marker}{}", clean(&company.name)),
                    Style::default().fg(palette.text),
                )));
            }
        }
        StandaloneChatView::PickAdapter { selected, .. } => {
            let choices = connected_chat_adapters(app);
            let list = if choices.is_empty() {
                CHAT_ADAPTERS.as_slice()
            } else {
                choices.as_slice()
            };
            lines.push(Line::from(Span::styled(
                "Choose agent tool (switching clears session):",
                Style::default().fg(palette.text_muted),
            )));
            for (idx, adapter) in list.iter().enumerate() {
                let marker = if *selected == idx { "▸ " } else { "  " };
                lines.push(Line::from(Span::styled(
                    format!("{marker}{}", zerohead_core::enum_str(adapter)),
                    Style::default().fg(palette.text),
                )));
            }
        }
        StandaloneChatView::PickModel { selected, .. } => {
            let adapter = state
                .active_chat
                .as_ref()
                .map(|c| c.adapter)
                .unwrap_or(AdapterKind::ClaudeCode);
            let choices = model_choices(adapter, &app.model_catalogs);
            lines.push(Line::from(Span::styled(
                "Choose model (switching clears session):",
                Style::default().fg(palette.text_muted),
            )));
            for (idx, (_, label)) in choices.iter().enumerate() {
                let marker = if *selected == idx { "▸ " } else { "  " };
                lines.push(Line::from(Span::styled(
                    format!("{marker}{}", clean(label)),
                    Style::default().fg(palette.text),
                )));
            }
        }
        StandaloneChatView::PickEffort { selected, .. } => {
            let adapter = state
                .active_chat
                .as_ref()
                .map(|c| c.adapter)
                .unwrap_or(AdapterKind::ClaudeCode);
            let model = state.active_chat.as_ref().and_then(|c| c.model.as_deref());
            let choices = effort_choices(adapter, model, &app.model_catalogs);
            lines.push(Line::from(Span::styled(
                "Choose reasoning effort (switching clears session):",
                Style::default().fg(palette.text_muted),
            )));
            for (idx, (_, label)) in choices.iter().enumerate() {
                let marker = if *selected == idx { "▸ " } else { "  " };
                lines.push(Line::from(Span::styled(
                    format!("{marker}{}", clean(label)),
                    Style::default().fg(palette.text),
                )));
            }
        }
        StandaloneChatView::ConfirmDelete { title, .. } => {
            lines.push(Line::from(Span::styled(
                format!(
                    "Permanently delete \"{}\" and its chat workspace? Press `y` to confirm or `n` to cancel.",
                    clean(title)
                ),
                Style::default().fg(palette.light),
            )));
        }
    }

    let body = Paragraph::new(lines).wrap(Wrap { trim: false });
    frame.render_widget(body, chunks[1]);
    if app.attachments_overlay.open {
        crate::attachments::draw_overlay(
            frame,
            area,
            &app.attachments_overlay,
            &app.standalone_chat.attachments,
            app.computers.is_remote(),
            palette,
        );
    }
    if app.ui_blocks_overlay.open {
        crate::ui_blocks::draw_overlay(frame, area, &app.ui_blocks_overlay, None, palette);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    fn sample_chat() -> StandaloneChatSummary {
        StandaloneChatSummary {
            id: StandaloneChatId::from("sc-1"),
            title: "Brainstorm".into(),
            adapter: AdapterKind::ClaudeCode,
            model: Some("sonnet".into()),
            effort: None,
            company_id: None,
            archived_at: None,
            created_at: 1,
            updated_at: 2,
            last_message_at: 2,
            last_preview: Some("Hello".into()),
            is_running: false,
            company_name: None,
        }
    }

    #[test]
    fn delta_appends_to_running_message_and_updated_finalizes() {
        let mut state = StandaloneChatState::default();
        let chat = sample_chat();
        let msg_id = StandaloneChatMessageId::from("m-1");
        state.active_chat = Some(chat.clone());
        state.messages.push(StandaloneChatMessage {
            id: msg_id.clone(),
            chat_id: chat.id.clone(),
            role: StandaloneChatRole::Assistant,
            content: String::new(),
            status: StandaloneChatMessageStatus::Running,
            error: None,
            adapter: Some(AdapterKind::ClaudeCode),
            model: None,
            effort: None,
            input_tokens: None,
            output_tokens: None,
            cost_e7: None,
            message_kind: None,
            invocation: None,
            created_at: 2,
            finished_at: None,
        });

        state.apply_install_event(&InstallEvent::StandaloneChatDelta {
            chat_id: chat.id.clone(),
            message_id: msg_id.clone(),
            seq: 1,
            delta: "Hello ".into(),
            activity: None,
        });
        state.apply_install_event(&InstallEvent::StandaloneChatDelta {
            chat_id: chat.id.clone(),
            message_id: msg_id.clone(),
            seq: 2,
            delta: "world!".into(),
            activity: None,
        });
        assert_eq!(state.messages[0].content, "Hello world!");

        // Late Sent RPC response with empty running placeholder must NOT overwrite streamed deltas.
        let user_msg = StandaloneChatMessage {
            id: StandaloneChatMessageId::from("u-1"),
            chat_id: chat.id.clone(),
            role: StandaloneChatRole::User,
            content: "Hi".into(),
            status: StandaloneChatMessageStatus::Complete,
            error: None,
            adapter: None,
            model: None,
            effort: None,
            input_tokens: None,
            output_tokens: None,
            cost_e7: None,
            message_kind: None,
            invocation: None,
            created_at: 1,
            finished_at: Some(1),
        };
        let mut stale_running = state.messages[0].clone();
        stale_running.content.clear();
        state.apply(StandaloneChatResult::Sent {
            nav_gen: state.nav_gen,
            chat_id: chat.id.clone(),
            result: Ok(StandaloneChatSendResult {
                user_message: user_msg.clone(),
                assistant_message: stale_running.clone(),
            }),
        });
        assert_eq!(
            state
                .messages
                .iter()
                .find(|m| m.id == msg_id)
                .unwrap()
                .content,
            "Hello world!"
        );

        let mut done_msg = state
            .messages
            .iter()
            .find(|m| m.id == msg_id)
            .unwrap()
            .clone();
        done_msg.status = StandaloneChatMessageStatus::Complete;
        state.apply_install_event(&InstallEvent::StandaloneChatUpdated {
            chat: Box::new(chat),
            message: Some(done_msg),
        });
        assert_eq!(
            state
                .messages
                .iter()
                .find(|m| m.id == msg_id)
                .unwrap()
                .status,
            StandaloneChatMessageStatus::Complete
        );

        // Late Sent RPC response must NOT revert a fast-completed turn back to Running.
        state.apply(StandaloneChatResult::Sent {
            nav_gen: state.nav_gen,
            chat_id: state.active_chat.as_ref().unwrap().id.clone(),
            result: Ok(StandaloneChatSendResult {
                user_message: user_msg,
                assistant_message: stale_running,
            }),
        });
        assert_eq!(
            state
                .messages
                .iter()
                .find(|m| m.id == msg_id)
                .unwrap()
                .status,
            StandaloneChatMessageStatus::Complete
        );
        assert!(!state.active_chat.as_ref().unwrap().is_running);
    }

    #[test]
    fn key_navigation_respects_api_level_and_composes() {
        let mut state = StandaloneChatState::default();
        let catalogs = ModelCatalogs::default();
        assert!(
            state
                .ensure_loaded(STANDALONE_CHAT_API_LEVEL - 1)
                .is_empty()
        );
        assert_eq!(state.ensure_loaded(STANDALONE_CHAT_API_LEVEL).len(), 1);

        let key_n = KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE);
        let eff = state.on_key(
            key_n,
            &[],
            &[AdapterKind::ClaudeCode],
            &catalogs,
            STANDALONE_CHAT_API_LEVEL,
        );
        assert_eq!(eff, Some(StandaloneChatEffect::Handled));
        assert!(state.is_capturing_text());
    }

    #[test]
    fn render_sanitizes_ansi_csi_osc_and_bidi_sequences() {
        let mut app = AppState {
            api_level: STANDALONE_CHAT_API_LEVEL,
            ..Default::default()
        };
        let mut chat = sample_chat();
        chat.title = "Evil \x1b[31mTitle\x1b]0;pwn\x07\u{202E}txt".into();
        chat.company_name = Some("Co\x1b[2J\u{202E}Name".into());
        app.standalone_chat.active_chat = Some(chat.clone());
        app.standalone_chat.activity = Some("Running \x1b[32mtool\x07".into());
        app.standalone_chat.error = Some("Bad \x1b[31merr\u{202E}".into());
        app.standalone_chat.messages.push(StandaloneChatMessage {
            id: StandaloneChatMessageId::from("m-evil"),
            chat_id: chat.id.clone(),
            role: StandaloneChatRole::Assistant,
            content: "Hello \x1b[31mred\x1b[0m \x1b]8;;https://evil\x07link\u{202E}spoof".into(),
            status: StandaloneChatMessageStatus::Running,
            error: None,
            adapter: Some(AdapterKind::ClaudeCode),
            model: None,
            effort: None,
            input_tokens: None,
            output_tokens: None,
            cost_e7: None,
            message_kind: None,
            invocation: None,
            created_at: 2,
            finished_at: None,
        });
        app.standalone_chat.view = StandaloneChatView::Chat {
            chat_id: chat.id,
            scroll: 0,
            follow_tail: true,
        };

        let backend = TestBackend::new(100, 20);
        let mut terminal = Terminal::new(backend).unwrap();
        let palette = Palette::for_state(crate::theme::ColorMode::detect(), None);
        terminal
            .draw(|f| render(f, f.area(), &app, 0, &palette))
            .unwrap();

        let buf = terminal.backend().buffer();
        for y in 0..buf.area.height {
            for x in 0..buf.area.width {
                let sym = buf[(x, y)].symbol();
                assert!(
                    !sym.contains('\x1b') && !sym.contains('\x07') && !sym.contains('\u{202E}'),
                    "raw escape or bidi leaked into buffer cell ({x},{y}): {sym:?}"
                );
            }
        }
    }

    #[test]
    fn compact_merge_keeps_user_before_assistant_for_response_first_and_event_first() {
        let chat = sample_chat();
        let user_msg = StandaloneChatMessage {
            id: StandaloneChatMessageId::from("m-user"),
            chat_id: chat.id.clone(),
            role: StandaloneChatRole::User,
            content: "/compact".into(),
            status: StandaloneChatMessageStatus::Complete,
            error: None,
            adapter: None,
            model: None,
            effort: None,
            input_tokens: None,
            output_tokens: None,
            cost_e7: None,
            message_kind: None,
            invocation: None,
            created_at: 100,
            finished_at: Some(100),
        };
        let assistant_msg = StandaloneChatMessage {
            id: StandaloneChatMessageId::from("m-asst"),
            chat_id: chat.id.clone(),
            role: StandaloneChatRole::Assistant,
            content: "Compacted earlier messages.".into(),
            status: StandaloneChatMessageStatus::Complete,
            error: None,
            adapter: Some(AdapterKind::ClaudeCode),
            model: None,
            effort: None,
            input_tokens: None,
            output_tokens: None,
            cost_e7: None,
            message_kind: Some(zerohead_core::StandaloneChatMessageKind::CommandNotice),
            invocation: None,
            created_at: 100,
            finished_at: Some(100),
        };

        // 1. Response-first arrival: Sent(user, assistant) followed by InstallEvent(assistant).
        let mut resp_first = StandaloneChatState {
            active_chat: Some(chat.clone()),
            ..Default::default()
        };
        resp_first.apply(StandaloneChatResult::Sent {
            nav_gen: resp_first.nav_gen,
            chat_id: chat.id.clone(),
            result: Ok(zerohead_core::StandaloneChatSendResult {
                user_message: user_msg.clone(),
                assistant_message: assistant_msg.clone(),
            }),
        });
        resp_first.apply_install_event(&InstallEvent::StandaloneChatUpdated {
            chat: Box::new(chat.clone()),
            message: Some(assistant_msg.clone()),
        });
        assert_eq!(resp_first.messages.len(), 2);
        assert_eq!(resp_first.messages[0].role, StandaloneChatRole::User);
        assert_eq!(resp_first.messages[1].role, StandaloneChatRole::Assistant);

        // 2. Event-first arrival: InstallEvent(assistant) arrives before Sent(user, assistant).
        let mut event_first = StandaloneChatState {
            active_chat: Some(chat.clone()),
            ..Default::default()
        };
        event_first.apply_install_event(&InstallEvent::StandaloneChatUpdated {
            chat: Box::new(chat.clone()),
            message: Some(assistant_msg.clone()),
        });
        event_first.apply(StandaloneChatResult::Sent {
            nav_gen: event_first.nav_gen,
            chat_id: chat.id,
            result: Ok(zerohead_core::StandaloneChatSendResult {
                user_message: user_msg,
                assistant_message: assistant_msg,
            }),
        });
        assert_eq!(event_first.messages.len(), 2);
        assert_eq!(event_first.messages[0].role, StandaloneChatRole::User);
        assert_eq!(event_first.messages[1].role, StandaloneChatRole::Assistant);
    }

    #[test]
    fn compose_renders_slash_error_and_notice_visibly() {
        let mut app = AppState {
            api_level: STANDALONE_CHAT_API_LEVEL,
            ..Default::default()
        };
        app.standalone_chat.error = Some("Model not available".into());
        app.standalone_chat.notice = Some("Standalone Chat runs read-only".into());
        app.standalone_chat.view = StandaloneChatView::Compose {
            chat_id: None,
            adapter: AdapterKind::ClaudeCode,
            model: None,
            effort: None,
            company_id: None,
            buffer: "/model bad".into(),
        };

        let backend = TestBackend::new(90, 18);
        let mut terminal = Terminal::new(backend).unwrap();
        let palette = Palette::for_state(crate::theme::ColorMode::detect(), None);
        terminal
            .draw(|f| render(f, f.area(), &app, 0, &palette))
            .unwrap();

        let rendered: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(rendered.contains("Model not available"), "{rendered}");
        assert!(
            rendered.contains("Standalone Chat runs read-only"),
            "{rendered}"
        );
    }

    #[test]
    fn delayed_sent_loaded_and_created_responses_do_not_mix_across_chats_or_hijack_view() {
        let mut chat_a = sample_chat();
        chat_a.id = StandaloneChatId::from("chat-a");
        chat_a.title = "Chat A".into();
        let mut chat_b = sample_chat();
        chat_b.id = StandaloneChatId::from("chat-b");
        chat_b.title = "Chat B".into();

        let mut state = StandaloneChatState {
            chats: vec![chat_a.clone(), chat_b.clone()],
            ..Default::default()
        };
        let catalogs = ModelCatalogs::default();

        // Open Chat A (nav_gen = 1), then switch back and open Chat B (nav_gen = 3).
        let _ = state.on_key(
            KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
            &[],
            &[AdapterKind::ClaudeCode],
            &catalogs,
            STANDALONE_CHAT_API_LEVEL,
        );
        let gen_a = state.nav_gen;
        let _ = state.on_key(
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            &[],
            &[AdapterKind::ClaudeCode],
            &catalogs,
            STANDALONE_CHAT_API_LEVEL,
        );
        state.selected = 1;
        let _ = state.on_key(
            KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
            &[],
            &[AdapterKind::ClaudeCode],
            &catalogs,
            STANDALONE_CHAT_API_LEVEL,
        );
        assert_eq!(
            state.active_chat.as_ref().map(|c| c.id.as_str()),
            Some("chat-b")
        );

        let msg_a_user = StandaloneChatMessage {
            id: StandaloneChatMessageId::from("m-a-u"),
            chat_id: chat_a.id.clone(),
            role: StandaloneChatRole::User,
            content: "From A".into(),
            status: StandaloneChatMessageStatus::Complete,
            error: None,
            adapter: None,
            model: None,
            effort: None,
            input_tokens: None,
            output_tokens: None,
            cost_e7: None,
            message_kind: None,
            invocation: None,
            created_at: 1,
            finished_at: Some(1),
        };
        let msg_a_asst = StandaloneChatMessage {
            id: StandaloneChatMessageId::from("m-a-a"),
            chat_id: chat_a.id.clone(),
            role: StandaloneChatRole::Assistant,
            content: "Reply A".into(),
            status: StandaloneChatMessageStatus::Complete,
            error: None,
            adapter: Some(AdapterKind::ClaudeCode),
            model: None,
            effort: None,
            input_tokens: None,
            output_tokens: None,
            cost_e7: None,
            message_kind: None,
            invocation: None,
            created_at: 2,
            finished_at: Some(2),
        };

        // 1. Delayed Loaded for Chat A must NOT overwrite Chat B's active_chat or messages.
        state.apply(StandaloneChatResult::Loaded {
            nav_gen: gen_a,
            chat_id: chat_a.id.clone(),
            prepend: false,
            result: Ok(StandaloneChatGetResult {
                chat: chat_a.clone(),
                messages: vec![msg_a_user.clone()],
                has_more: false,
            }),
        });
        assert_eq!(
            state.active_chat.as_ref().map(|c| c.id.as_str()),
            Some("chat-b")
        );
        assert!(state.messages.is_empty());

        // 2. Delayed Sent for Chat A must NOT mix messages into Chat B or switch the view.
        state.apply(StandaloneChatResult::Sent {
            nav_gen: gen_a,
            chat_id: chat_a.id.clone(),
            result: Ok(StandaloneChatSendResult {
                user_message: msg_a_user.clone(),
                assistant_message: msg_a_asst.clone(),
            }),
        });
        assert_eq!(
            state.active_chat.as_ref().map(|c| c.id.as_str()),
            Some("chat-b")
        );
        assert!(state.messages.is_empty());

        // 3. Delayed Created from an older generation updates the list but does NOT hijack Chat B.
        let mut chat_c = sample_chat();
        chat_c.id = StandaloneChatId::from("chat-c");
        chat_c.title = "Chat C".into();
        state.apply(StandaloneChatResult::Created {
            nav_gen: gen_a,
            result: Ok(StandaloneChatCreateResult {
                chat: chat_c,
                user_message: Some(msg_a_user),
                assistant_message: Some(msg_a_asst),
            }),
        });
        assert_eq!(
            state.active_chat.as_ref().map(|c| c.id.as_str()),
            Some("chat-b")
        );
        assert!(state.messages.is_empty());
        assert!(state.chats.iter().any(|c| c.id.as_str() == "chat-c"));
    }

    #[test]
    fn delayed_sent_response_preserves_newer_composer_draft_in_same_chat() {
        let chat = sample_chat();
        let mut state = StandaloneChatState {
            active_chat: Some(chat.clone()),
            view: StandaloneChatView::Chat {
                chat_id: chat.id.clone(),
                scroll: 0,
                follow_tail: true,
            },
            ..Default::default()
        };
        let catalogs = ModelCatalogs::default();
        let send_gen = state.nav_gen;

        // While awaiting the previous send response, the user presses `m` and types a new draft.
        let _ = state.on_key(
            KeyEvent::new(KeyCode::Char('m'), KeyModifiers::NONE),
            &[],
            &[AdapterKind::ClaudeCode],
            &catalogs,
            STANDALONE_CHAT_API_LEVEL,
        );
        if let StandaloneChatView::Compose { buffer, .. } = &mut state.view {
            *buffer = "Follow-up draft in progress".into();
        } else {
            panic!("expected Compose view");
        }

        // Delayed `Sent` arrives for the same chat & nav_gen: messages merge while the composer
        // and its draft remain intact.
        state.apply(StandaloneChatResult::Sent {
            nav_gen: send_gen,
            chat_id: chat.id.clone(),
            result: Ok(StandaloneChatSendResult {
                user_message: StandaloneChatMessage {
                    id: StandaloneChatMessageId::from("m-prev-u"),
                    chat_id: chat.id.clone(),
                    role: StandaloneChatRole::User,
                    content: "Earlier prompt".into(),
                    status: StandaloneChatMessageStatus::Complete,
                    error: None,
                    adapter: None,
                    model: None,
                    effort: None,
                    input_tokens: None,
                    output_tokens: None,
                    cost_e7: None,
                    message_kind: None,
                    invocation: None,
                    created_at: 1,
                    finished_at: Some(1),
                },
                assistant_message: StandaloneChatMessage {
                    id: StandaloneChatMessageId::from("m-prev-a"),
                    chat_id: chat.id,
                    role: StandaloneChatRole::Assistant,
                    content: "Earlier reply".into(),
                    status: StandaloneChatMessageStatus::Complete,
                    error: None,
                    adapter: Some(AdapterKind::ClaudeCode),
                    model: None,
                    effort: None,
                    input_tokens: None,
                    output_tokens: None,
                    cost_e7: None,
                    message_kind: None,
                    invocation: None,
                    created_at: 2,
                    finished_at: Some(2),
                },
            }),
        });
        assert_eq!(state.messages.len(), 2);
        assert!(matches!(
            &state.view,
            StandaloneChatView::Compose { buffer, .. } if buffer == "Follow-up draft in progress"
        ));
    }

    #[test]
    fn model_choices_preserves_both_native_and_openrouter_when_bare_ids_overlap() {
        use zerohead_core::harness::{
            HarnessModels, ModelOption, ModelSource, OpenRouterModelsResult,
        };

        let mk_model = |id: &str, label: &str| ModelOption {
            id: id.into(),
            label: label.into(),
            resolved_id: None,
            description: None,
            context_window: None,
            is_default: false,
            default_effort: Some(EffortLevel::Medium),
            effort_levels: vec![EffortLevel::Medium, EffortLevel::High],
            effort_model_ids: Default::default(),
            secondary: false,
            subscription_note: None,
            source: ModelSource::Fallback,
        };
        let mut catalogs = ModelCatalogs::default();
        for adapter in [AdapterKind::Pi, AdapterKind::Opencode] {
            catalogs.harnesses.insert(
                adapter,
                HarnessModels {
                    harness: adapter,
                    source: ModelSource::Fallback,
                    account_note: None,
                    fetched_at: None,
                    models: vec![
                        mk_model("openai/gpt-5", "GPT-5"),
                        mk_model("anthropic/claude-sonnet-4-5", "Claude Sonnet 4.5"),
                    ],
                    problem: None,
                },
            );
        }
        catalogs.openrouter = Some(OpenRouterModelsResult {
            source: ModelSource::Fallback,
            fetched_at: None,
            problem: None,
            models: vec![
                mk_model("openai/gpt-5", "OpenAI: GPT-5"),
                mk_model(
                    "anthropic/claude-sonnet-4-5",
                    "Anthropic: Claude Sonnet 4.5",
                ),
                mk_model("openrouter/auto", "OpenRouter: Auto"),
            ],
        });

        for adapter in [AdapterKind::Pi, AdapterKind::Opencode] {
            let choices = model_choices(adapter, &catalogs);
            let find_choice = |id: &str| {
                choices
                    .iter()
                    .find(|(opt, _)| opt.as_deref() == Some(id))
                    .map(|(_, label)| label.clone())
            };

            let native_gpt = find_choice("openai/gpt-5").expect("native openai/gpt-5");
            let or_gpt = find_choice("openrouter/openai/gpt-5").expect("openrouter openai/gpt-5");
            assert!(or_gpt.contains("OpenRouter") && !native_gpt.contains("OpenRouter"));

            let native_sonnet = find_choice("anthropic/claude-sonnet-4-5")
                .expect("native anthropic/claude-sonnet-4-5");
            let or_sonnet = find_choice("openrouter/anthropic/claude-sonnet-4-5")
                .expect("openrouter anthropic/claude-sonnet-4-5");
            assert!(or_sonnet.contains("OpenRouter") && !native_sonnet.contains("OpenRouter"));

            // Raw `openrouter/auto` catalog slug must emit `openrouter/openrouter/auto`.
            assert!(
                find_choice("openrouter/openrouter/auto").is_some(),
                "expected openrouter/openrouter/auto for {adapter:?}, got {choices:?}"
            );
            assert!(
                find_choice("openrouter/auto").is_none(),
                "unprefixed openrouter/auto leaked for {adapter:?}: {choices:?}"
            );
        }
    }
}
