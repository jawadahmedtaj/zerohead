//! Plain-text formatting and safe callback/reply handling for UI blocks over the Chat Bridge
//! (`plan/46` §4.6, `plan/35` safety boundary).
//!
//! Rules:
//! - Never emit raw JSON to Telegram, Slack, or WhatsApp.
//! - `DecisionCard`: formats choices cleanly as inline buttons (`chat_callbacks`) or numbered
//!   replies, plus a Dismiss button.
//! - `ActionProposal`: formats as a concise summary prompting review and execution in the
//!   zerohead web app — NEVER executes multi-step write proposals directly from chat bridge.
//! - `EntitySnapshot`, `MetricTable`, `ChecklistCard`: clean, concise plain-text readouts.

use std::collections::BTreeMap;

use serde_json::{Value, json};
use zerohead_core::{
    BudgetScope, ChatPlatform, CompanyId, CompanyPolicyField, DecisionAnswer, DecisionAnswers,
    DecisionField, EntityRef, InboxItemId, ProposedAction, ProposedActionStepStatus,
    RoutineSchedule, RunId, TaskId, TaskStatus, UiBlockAction, UiBlockId, UiBlockKind,
    UiBlockPayload, UiBlockRecord, UiBlockResolution, UiBlockStatus, UiBlocksListParams,
    UiBlocksResolveParams, Weekday, now_ms,
};
use zerohead_store::{
    CHAT_CALLBACK_RETENTION_MS, CompanyDb, NewChatCallback, StoredChatBridge, StoredChatCallback,
    StoredChatDelivery, generate_callback_token,
};

use crate::AppState;
use crate::chat::InlineButton;
use crate::chat::router::{CallbackOutcome, append_footer};

const MAX_INLINE_CHOICE_BUTTONS: usize = 4;
const MAX_ATTACHED_INFO_BLOCKS: usize = 3;
const CLIP_LABEL: usize = 32;
const CLIP_TEXT: usize = 160;
pub(crate) const PROPOSAL_WEB_FOOTER: &str =
    "Review and apply this proposal in the zerohead web app.";
pub(crate) const MULTI_FIELD_DECISION_REPLY: &str =
    "This decision has multiple fields — open zerohead to answer it, or tap Dismiss.";

/// Safe per-platform outbound character budget (leaving headroom for status edit footers,
/// Slack's 3000-char Block Kit section text cap, WhatsApp's 1024-char interactive body cap,
/// and Telegram's 4096-char cap).
pub(crate) fn platform_message_limit(platform: ChatPlatform, has_buttons: bool) -> usize {
    match (platform, has_buttons) {
        (ChatPlatform::Whatsapp, true) => 1_000,
        (ChatPlatform::Whatsapp, false) => 3_900,
        (ChatPlatform::Slack, _) => 2_900,
        (ChatPlatform::Telegram, _) => 3_900,
    }
}

/// Bounds `body` + optional `footer` to the platform's safe character limit while ALWAYS
/// preserving `footer` verbatim (such as the web-review guidance on action proposals or
/// decision reply instructions).
pub(crate) fn bound_message_with_footer(
    platform: ChatPlatform,
    has_buttons: bool,
    body: &str,
    footer: Option<&str>,
) -> String {
    let limit = platform_message_limit(platform, has_buttons);
    let body = body.trim_end();
    let Some(footer) = footer.map(str::trim).filter(|f| !f.is_empty()) else {
        if body.chars().count() <= limit {
            return body.to_owned();
        }
        let clipped: String = body.chars().take(limit.saturating_sub(1)).collect();
        return format!("{}…", clipped.trim_end());
    };

    let full = if body.is_empty() {
        footer.to_owned()
    } else {
        format!("{body}\n\n{footer}")
    };
    if full.chars().count() <= limit {
        return full;
    }

    let suffix = format!("\n…\n\n{footer}");
    let suffix_chars = suffix.chars().count();
    if suffix_chars >= limit {
        return footer.chars().take(limit).collect();
    }
    let budget = limit - suffix_chars;
    let mut head: String = body.chars().take(budget).collect();
    if let Some(last_nl) = head.rfind('\n')
        && last_nl >= budget / 2
    {
        head.truncate(last_nl);
    }
    format!("{}{suffix}", head.trim_end())
}

/// Finds informational UI blocks (`EntitySnapshot`, `MetricTable`, `ChecklistCard`) emitted
/// during `run_id` and renders them as concise plain text for attachment onto a real mirrored
/// Inbox / decision bridge delivery. Never returns anything when `titles_only` is enabled.
pub(crate) fn format_run_informational_blocks(
    db: &CompanyDb,
    company_id: &CompanyId,
    run_id: &RunId,
    task_id: Option<&TaskId>,
    exclude_block_id: Option<&UiBlockId>,
    titles_only: bool,
) -> Option<String> {
    if titles_only {
        return None;
    }
    let list = db
        .list_ui_blocks(&UiBlocksListParams {
            company_id: company_id.clone(),
            task_id: task_id.cloned(),
            assistant_thread_id: None,
            status: None,
        })
        .ok()?;
    let mut parts = Vec::new();
    for block in list.into_iter().filter(|b| {
        b.run_id == *run_id
            && exclude_block_id.is_none_or(|ex| b.id != *ex)
            && matches!(
                b.kind,
                UiBlockKind::EntitySnapshot | UiBlockKind::MetricTable | UiBlockKind::ChecklistCard
            )
    }) {
        if parts.len() >= MAX_ATTACHED_INFO_BLOCKS {
            break;
        }
        let formatted = format_ui_block_plain(Some(db), &block, false);
        if !formatted.trim().is_empty() {
            parts.push(formatted);
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("\n\n"))
    }
}

pub(crate) fn delivery_kind_for_block(block_id: &UiBlockId) -> String {
    format!("ui_block:{}", block_id.as_str())
}

pub(crate) fn block_id_from_delivery_kind(kind: &str) -> Option<UiBlockId> {
    kind.strip_prefix("ui_block:")
        .filter(|s| !s.is_empty())
        .map(|s| UiBlockId::from(s.to_owned()))
}

pub(crate) fn find_block_for_inbox(
    db: &CompanyDb,
    company_id: &CompanyId,
    item_id: &InboxItemId,
) -> Option<UiBlockRecord> {
    let list = db
        .list_ui_blocks(&UiBlocksListParams {
            company_id: company_id.clone(),
            task_id: None,
            assistant_thread_id: None,
            status: None,
        })
        .ok()?;
    list.into_iter()
        .find(|b| b.inbox_item_id.as_ref() == Some(item_id))
}

pub(crate) fn find_active_block_for_inbox(
    db: &CompanyDb,
    company_id: &CompanyId,
    item_id: &InboxItemId,
) -> Option<UiBlockRecord> {
    let list = db
        .list_ui_blocks(&UiBlocksListParams {
            company_id: company_id.clone(),
            task_id: None,
            assistant_thread_id: None,
            status: Some(UiBlockStatus::Active),
        })
        .ok()?;
    list.into_iter()
        .find(|b| b.inbox_item_id.as_ref() == Some(item_id))
}

fn clip(s: &str, max: usize) -> String {
    let trimmed = s.trim();
    if trimmed.chars().count() <= max {
        trimmed.to_owned()
    } else {
        let mut out: String = trimmed.chars().take(max.saturating_sub(1)).collect();
        out.push('…');
        out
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

fn format_schedule(schedule: &RoutineSchedule) -> String {
    match schedule {
        RoutineSchedule::Daily { at } => format!("daily at {at} UTC"),
        RoutineSchedule::Weekdays { days, at } => {
            let names: Vec<&str> = days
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
            format!("{} at {at} UTC", names.join(", "))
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

fn describe_proposed_action(db: Option<&CompanyDb>, op: &ProposedAction) -> String {
    let agent_name = |id: &zerohead_core::AgentId| -> String {
        db.and_then(|d| d.get_agent(id).ok())
            .map(|a| a.name)
            .unwrap_or_else(|| "agent".into())
    };
    let team_name = |id: &zerohead_core::TeamId| -> String {
        db.and_then(|d| d.list_teams().ok())
            .and_then(|teams| teams.into_iter().find(|t| t.id == *id))
            .map(|t| t.name)
            .unwrap_or_else(|| "team".into())
    };
    let task_label = |id: &zerohead_core::TaskId| -> String {
        db.and_then(|d| d.get_task(id).ok())
            .map(|t| format!("#{} {}", t.number, clip(&t.title, 60)))
            .unwrap_or_else(|| "task".into())
    };
    let routine_name = |id: &zerohead_core::RoutineId| -> String {
        db.and_then(|d| d.list_routines(None).ok())
            .and_then(|list| list.into_iter().find(|r| r.id == *id))
            .map(|r| r.title)
            .unwrap_or_else(|| "routine".into())
    };
    let connector_name = |id: &zerohead_core::ConnectorId| -> String {
        db.and_then(|d| d.list_connectors().ok())
            .and_then(|list| list.into_iter().find(|c| c.id == *id))
            .map(|c| c.name)
            .unwrap_or_else(|| "connector".into())
    };

    match op {
        ProposedAction::CreateTeam { name, .. } => format!("Create team {name}"),
        ProposedAction::CreateAgent {
            name, role, paused, ..
        } => {
            if *paused {
                format!("Hire agent {name} ({role}, paused)")
            } else {
                format!("Hire agent {name} ({role})")
            }
        }
        ProposedAction::UpdateAgent { agent_id, patch } => {
            let mut changes = Vec::new();
            if let Some(name) = &patch.name {
                changes.push(format!("rename to {name}"));
            }
            if let Some(role) = &patch.role {
                changes.push(format!("role {role}"));
            }
            if let Some(model) = &patch.model {
                changes.push(format!("model {model}"));
            }
            if let Some(paused) = patch.paused {
                changes.push(if paused { "pause" } else { "resume" }.into());
            }
            if changes.is_empty() {
                format!("Update agent {}", agent_name(agent_id))
            } else {
                format!(
                    "Update agent {} ({})",
                    agent_name(agent_id),
                    changes.join(", ")
                )
            }
        }
        ProposedAction::CreateTask { title, .. } => {
            format!("Create task: {}", clip(title, 80))
        }
        ProposedAction::UpdateTask {
            task_id, status, ..
        } => {
            if let Some(st) = status {
                format!(
                    "Update task {} to {}",
                    task_label(task_id),
                    task_status_label(*st)
                )
            } else {
                format!("Update task {}", task_label(task_id))
            }
        }
        ProposedAction::CreateRoutine {
            name,
            schedule,
            assignee_agent_id,
            ..
        } => format!(
            "Create routine {name} ({}, {})",
            format_schedule(schedule),
            agent_name(assignee_agent_id)
        ),
        ProposedAction::ToggleRoutine { routine_id, paused } => format!(
            "{} routine {}",
            if *paused { "Pause" } else { "Resume" },
            routine_name(routine_id)
        ),
        ProposedAction::SetBudget {
            scope,
            target_id,
            monthly_limit_cents,
        } => {
            let who = match scope {
                BudgetScope::Company => "company".to_owned(),
                BudgetScope::Agent => target_id
                    .as_deref()
                    .map(|id| agent_name(&zerohead_core::AgentId::from(id.to_owned())))
                    .unwrap_or_else(|| "agent".into()),
                BudgetScope::Team => target_id
                    .as_deref()
                    .map(|id| team_name(&zerohead_core::TeamId::from(id.to_owned())))
                    .unwrap_or_else(|| "team".into()),
            };
            format!("Set {who} budget to {}", format_cents(*monthly_limit_cents))
        }
        ProposedAction::ToggleConnectorTool {
            connector_id,
            tool_name,
            disabled,
        } => format!(
            "{} tool {tool_name} on {}",
            if *disabled { "Disable" } else { "Enable" },
            connector_name(connector_id)
        ),
        ProposedAction::UpdateCompanyPolicy { field, enabled } => {
            let label = match field {
                CompanyPolicyField::AgentsEditOwnInstructions => {
                    "agents editing their own instructions"
                }
                CompanyPolicyField::GranularConnectorAccess => "granular connector access",
            };
            format!("{} {label}", if *enabled { "Enable" } else { "Disable" })
        }
    }
}

fn describe_entity_ref(db: Option<&CompanyDb>, entity: &EntityRef) -> String {
    match entity {
        EntityRef::Agent { id } => match db.and_then(|d| d.get_agent(id).ok()) {
            Some(agent) => {
                let status = if let Some(hold) = &agent.hold_reason {
                    format!("held: {}", clip(hold, 48))
                } else if agent.status == zerohead_core::AgentStatus::Paused {
                    "paused".to_owned()
                } else {
                    "active".to_owned()
                };
                format!("Agent {} ({status})", agent.name)
            }
            None => "Agent (unavailable)".into(),
        },
        EntityRef::Task { id } => match db.and_then(|d| d.get_task(id).ok()) {
            Some(task) => format!(
                "Task #{} {} ({})",
                task.number,
                clip(&task.title, 60),
                task_status_label(task.status)
            ),
            None => "Task (unavailable)".into(),
        },
        EntityRef::Team { id } => {
            let name = db
                .and_then(|d| d.list_teams().ok())
                .and_then(|teams| teams.into_iter().find(|t| t.id == *id))
                .map(|t| t.name);
            match name {
                Some(n) => format!("Team {n}"),
                None => "Team (unavailable)".into(),
            }
        }
        EntityRef::Routine { id } => {
            let routine = db
                .and_then(|d| d.list_routines(None).ok())
                .and_then(|list| list.into_iter().find(|r| r.id == *id));
            match routine {
                Some(r) => format!(
                    "Routine {} ({}, {})",
                    r.title,
                    if r.paused { "paused" } else { "active" },
                    format_schedule(&r.schedule)
                ),
                None => "Routine (unavailable)".into(),
            }
        }
        EntityRef::Connector { id } => {
            let conn = db
                .and_then(|d| d.list_connectors().ok())
                .and_then(|list| list.into_iter().find(|c| c.id == *id));
            match conn {
                Some(c) => format!(
                    "Connector {} ({})",
                    c.name,
                    if c.enabled { "enabled" } else { "disabled" }
                ),
                None => "Connector (unavailable)".into(),
            }
        }
        EntityRef::Budget { id } => {
            let budget = db
                .and_then(|d| d.list_budgets().ok())
                .and_then(|list| list.into_iter().find(|b| b.id == *id));
            match budget {
                Some(b) => format!(
                    "Budget ({:?}, limit ${}/mo)",
                    b.scope,
                    b.limit_e7 / 10_000_000
                ),
                None => "Budget (unavailable)".into(),
            }
        }
    }
}

/// Formats any of the 5 UI block kinds as concise, readable plain text (never raw JSON).
pub(crate) fn format_ui_block_plain(
    db: Option<&CompanyDb>,
    block: &UiBlockRecord,
    titles_only: bool,
) -> String {
    match &block.payload {
        UiBlockPayload::DecisionCard {
            title,
            summary,
            fields,
            ..
        } => {
            let mut out = format!("Decision: {}", clip(title, 120));
            if !titles_only {
                if let Some(sum) = summary
                    && !sum.trim().is_empty()
                {
                    out.push_str("\n\n");
                    out.push_str(&clip(sum, 240));
                }
                if !fields.is_empty() {
                    out.push('\n');
                    for field in fields {
                        match field {
                            DecisionField::SingleChoice { label, options, .. } => {
                                out.push_str(&format!("\n{label}:"));
                                for (idx, opt) in options.iter().enumerate() {
                                    out.push_str(&format!("\n{}. {}", idx + 1, opt.label));
                                    if let Some(hint) = &opt.hint
                                        && !hint.trim().is_empty()
                                    {
                                        out.push_str(&format!(" — {}", clip(hint, 60)));
                                    }
                                }
                            }
                            DecisionField::MultiChoice { label, options, .. } => {
                                out.push_str(&format!(
                                    "\n{label} (reply with numbers, e.g. 1, 2):"
                                ));
                                for (idx, opt) in options.iter().enumerate() {
                                    out.push_str(&format!("\n{}. {}", idx + 1, opt.label));
                                    if let Some(hint) = &opt.hint
                                        && !hint.trim().is_empty()
                                    {
                                        out.push_str(&format!(" — {}", clip(hint, 60)));
                                    }
                                }
                            }
                            DecisionField::Text { label, .. } => {
                                out.push_str(&format!("\n{label}: (reply with text)"));
                            }
                            DecisionField::Toggle {
                                label,
                                default_value,
                                ..
                            } => {
                                out.push_str(&format!(
                                    "\n{label}: {}",
                                    if *default_value { "Yes" } else { "No" }
                                ));
                            }
                        }
                    }
                }
            }
            out
        }
        UiBlockPayload::ActionProposal {
            title,
            rationale,
            operations,
            impact_notes,
        } => {
            let mut out = format!("Action proposal: {}", clip(title, 120));
            if !titles_only {
                if let Some(rat) = rationale
                    && !rat.trim().is_empty()
                {
                    out.push_str("\n\n");
                    out.push_str(&clip(rat, 220));
                }
                if !operations.is_empty() {
                    out.push('\n');
                    for (idx, op) in operations.iter().enumerate() {
                        out.push_str(&format!(
                            "\n{}. {}",
                            idx + 1,
                            describe_proposed_action(db, op)
                        ));
                    }
                }
                if !impact_notes.is_empty() {
                    out.push('\n');
                    for note in impact_notes {
                        out.push_str(&format!("\n• {}", clip(note, 140)));
                    }
                }
            }
            out.push_str("\n\n");
            out.push_str(PROPOSAL_WEB_FOOTER);
            out
        }
        UiBlockPayload::EntitySnapshot { title, refs } => {
            let heading = title
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("Status snapshot");
            let mut out = clip(heading, 120);
            if !titles_only {
                for entity in refs {
                    out.push_str(&format!("\n• {}", describe_entity_ref(db, entity)));
                }
            }
            out
        }
        UiBlockPayload::MetricTable {
            title,
            columns,
            rows,
            footnote,
        } => {
            let mut out = clip(title, 120);
            if !titles_only {
                if !columns.is_empty() {
                    out.push_str("\n\n");
                    out.push_str(&columns.join(" | "));
                }
                for row in rows.iter().take(12) {
                    out.push_str(&format!("\n• {}", row.join(" | ")));
                }
                if rows.len() > 12 {
                    out.push_str(&format!(
                        "\n(and {} more rows in zerohead)",
                        rows.len() - 12
                    ));
                }
                if let Some(foot) = footnote
                    && !foot.trim().is_empty()
                {
                    out.push_str(&format!("\n\n{}", clip(foot, 160)));
                }
            }
            out
        }
        UiBlockPayload::ChecklistCard { title, items, .. } => {
            let done = items.iter().filter(|i| i.checked).count();
            let mut out = format!("{} ({done}/{})", clip(title, 120), items.len());
            if !titles_only {
                for item in items {
                    let mark = if item.checked { "[x]" } else { "[ ]" };
                    out.push_str(&format!("\n• {mark} {}", clip(&item.label, 80)));
                    if let Some(note) = &item.note
                        && !note.trim().is_empty()
                    {
                        out.push_str(&format!(" — {}", clip(note, 60)));
                    }
                }
            }
            out
        }
    }
}

/// Checks if a `DecisionCard` can be answered directly via one-tap inline choice buttons
/// (a single `SingleChoice` field plus optional `Toggle` fields with defaults, and at most 4 options).
fn single_choice_button_field(
    fields: &[DecisionField],
) -> Option<(&str, &[zerohead_core::ChoiceOption])> {
    let mut choice: Option<(&str, &[zerohead_core::ChoiceOption])> = None;
    for field in fields {
        match field {
            DecisionField::SingleChoice { key, options, .. } => {
                if choice.is_some()
                    || options.is_empty()
                    || options.len() > MAX_INLINE_CHOICE_BUTTONS
                {
                    return None;
                }
                choice = Some((key.as_str(), options.as_slice()));
            }
            DecisionField::Toggle { .. } => {}
            DecisionField::MultiChoice { required, .. } | DecisionField::Text { required, .. } => {
                if *required {
                    return None;
                }
            }
        }
    }
    choice
}

/// Checks if a `DecisionCard` consists solely of one `Toggle` field so it can be answered
/// directly with `Yes` / `No` inline buttons.
fn single_toggle_button_field(fields: &[DecisionField]) -> Option<&str> {
    if fields.len() == 1
        && let DecisionField::Toggle { key, .. } = &fields[0]
    {
        return Some(key.as_str());
    }
    None
}

/// Whether a plain-text chat reply can uniquely resolve this `DecisionCard` (single non-toggle
/// required/editable field, or a single toggle-only field).
fn can_reply_resolve_decision(fields: &[DecisionField]) -> bool {
    let non_toggle: Vec<&DecisionField> = fields
        .iter()
        .filter(|f| !matches!(f, DecisionField::Toggle { .. }))
        .collect();
    if non_toggle.is_empty() {
        return fields.len() == 1 && matches!(fields[0], DecisionField::Toggle { .. });
    }
    let required_non_toggle = non_toggle
        .iter()
        .filter(|f| match f {
            DecisionField::SingleChoice { required, .. }
            | DecisionField::MultiChoice { required, .. }
            | DecisionField::Text { required, .. } => *required,
            DecisionField::Toggle { .. } => false,
        })
        .count();
    required_non_toggle == 1 || (required_non_toggle == 0 && non_toggle.len() == 1)
}

/// Formats an outbound chat bridge message and opaque `chat_callbacks` buttons for `block`.
/// Never creates execute/apply callbacks for `ActionProposal` (preserving `plan/35`).
pub(crate) fn format_ui_block_outbound(
    state: &AppState,
    bridge: &StoredChatBridge,
    company_id: &CompanyId,
    company_prefix: &str,
    block: &UiBlockRecord,
) -> (String, Vec<InlineButton>) {
    let db = state.store.company(company_id).ok();
    let agent_suffix = db
        .as_ref()
        .and_then(|d| d.get_agent(&block.agent_id).ok())
        .map(|a| format!(" ({})", a.name))
        .unwrap_or_default();

    let raw_body = format_ui_block_plain(db.as_deref(), block, bridge.config.titles_only);
    let (plain_body, preserved_footer) = if block.kind == UiBlockKind::ActionProposal {
        let stripped = raw_body
            .strip_suffix(PROPOSAL_WEB_FOOTER)
            .map(str::trim_end)
            .unwrap_or(&raw_body);
        (stripped.to_owned(), Some(PROPOSAL_WEB_FOOTER))
    } else {
        (raw_body, None)
    };

    let mut body = if agent_suffix.is_empty() {
        format!("{company_prefix}{plain_body}")
    } else if let Some((first, rest)) = plain_body.split_once('\n') {
        format!("{company_prefix}{first}{agent_suffix}\n{rest}")
    } else {
        format!("{company_prefix}{plain_body}{agent_suffix}")
    };

    // Attach concise plain-text summaries of companion informational blocks (EntitySnapshot,
    // MetricTable, ChecklistCard) from the same run when titles_only is off.
    if let Some(d) = db.as_ref()
        && let Some(extra) = format_run_informational_blocks(
            d,
            company_id,
            &block.run_id,
            block.task_id.as_ref(),
            Some(&block.id),
            bridge.config.titles_only,
        )
    {
        body.push_str("\n\n");
        body.push_str(&extra);
    }

    let expires_at = now_ms().saturating_add(CHAT_CALLBACK_RETENTION_MS);
    let mut buttons = Vec::new();
    let make_cb = |action_kind: &str, payload: Value| -> Option<String> {
        let token = generate_callback_token();
        state
            .store
            .create_chat_callback(NewChatCallback {
                token: token.clone(),
                platform: bridge.platform,
                company_id: company_id.clone(),
                action_kind: action_kind.to_owned(),
                target_id: block.id.as_str().to_owned(),
                payload_json: payload.to_string(),
                expires_at,
            })
            .ok()?;
        Some(token)
    };

    let mut footer: Option<&str> = preserved_footer;
    if let UiBlockPayload::DecisionCard { fields, .. } = &block.payload
        && block.status == UiBlockStatus::Active
    {
        if !bridge.config.titles_only
            && let Some((field_key, options)) = single_choice_button_field(fields)
        {
            for opt in options {
                if let Some(tok) = make_cb(
                    "ui_block_decision",
                    json!({
                        "field": field_key,
                        "value": opt.value,
                        "label": opt.label,
                    }),
                ) {
                    buttons.push(InlineButton {
                        label: clip(&opt.label, CLIP_LABEL),
                        callback_data: tok,
                    });
                }
            }
        } else if !bridge.config.titles_only
            && let Some(field_key) = single_toggle_button_field(fields)
        {
            for (val, label) in [(true, "Yes"), (false, "No")] {
                if let Some(tok) = make_cb(
                    "ui_block_decision",
                    json!({
                        "field": field_key,
                        "toggle": val,
                        "label": label,
                    }),
                ) {
                    buttons.push(InlineButton {
                        label: label.into(),
                        callback_data: tok,
                    });
                }
            }
        } else if can_reply_resolve_decision(fields) {
            footer = if single_toggle_button_field(fields).is_some() {
                Some("Reply Yes or No, or open zerohead.")
            } else {
                Some("Reply with your choice number or answer, or open zerohead.")
            };
        } else {
            footer = Some(MULTI_FIELD_DECISION_REPLY);
        }
        if let Some(tok) = make_cb("ui_block_dismiss", json!({})) {
            buttons.push(InlineButton {
                label: "Dismiss".into(),
                callback_data: tok,
            });
        }
    }

    let text = bound_message_with_footer(bridge.platform, !buttons.is_empty(), &body, footer);
    (text, buttons)
}

fn default_toggle_answers(fields: &[DecisionField]) -> BTreeMap<String, DecisionAnswer> {
    let mut map = BTreeMap::new();
    for field in fields {
        if let DecisionField::Toggle {
            key, default_value, ..
        } = field
        {
            map.insert(key.clone(), DecisionAnswer::Toggle(*default_value));
        }
    }
    map
}

pub(crate) fn proposal_status_footer(block: &UiBlockRecord) -> String {
    match block.status {
        UiBlockStatus::Dismissed => "✓ Dismissed".into(),
        UiBlockStatus::Expired => "Expired".into(),
        UiBlockStatus::Active => "Pending".into(),
        UiBlockStatus::Resolved => match &block.resolution {
            Some(UiBlockResolution::Apply { result }) => {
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
                if failed == 0 && approvals == 0 && applied > 0 {
                    return format!(
                        "✓ Applied {applied} {}",
                        if applied == 1 { "change" } else { "changes" }
                    );
                }
                let mut parts = Vec::new();
                if applied > 0 {
                    parts.push(format!("{applied} applied"));
                }
                if approvals > 0 {
                    parts.push(format!(
                        "{approvals} {} pending",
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
                } else if failed > 0 {
                    format!("! {}", parts.join(" · "))
                } else {
                    format!("• {}", parts.join(" · "))
                }
            }
            _ => "Resolved".into(),
        },
    }
}

pub(crate) fn closed_block_status_message(status: UiBlockStatus) -> &'static str {
    match status {
        UiBlockStatus::Resolved => "Already answered.",
        UiBlockStatus::Dismissed => "Already dismissed.",
        UiBlockStatus::Expired => "Already expired.",
        UiBlockStatus::Active => "Card is still open.",
    }
}

pub(crate) fn closed_block_edit_footer(status: UiBlockStatus) -> &'static str {
    match status {
        UiBlockStatus::Resolved => "✓ Answered",
        UiBlockStatus::Dismissed => "✓ Dismissed",
        UiBlockStatus::Expired => "Expired",
        UiBlockStatus::Active => "",
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DecisionReplyResult {
    Submitted(String),
    AlreadyClosed(&'static str),
    NeedsWebUi,
}

/// Attempts to parse a plain-text reply (number `1..=N`, option label/value, or text response)
/// against an active `DecisionCard` and resolve it via `crate::ui_blocks::resolve`.
/// Verifies the actual returned resolution (never claiming success if the card was already
/// closed differently) and respects `titles_only` so hidden option labels or user answers are
/// never echoed.
pub(crate) fn resolve_decision_from_reply(
    state: &AppState,
    company_id: &CompanyId,
    block: &UiBlockRecord,
    reply_text: &str,
    titles_only: bool,
) -> Result<DecisionReplyResult, String> {
    if block.status != UiBlockStatus::Active {
        return Ok(DecisionReplyResult::AlreadyClosed(
            closed_block_status_message(block.status),
        ));
    }
    let UiBlockPayload::DecisionCard { fields, .. } = &block.payload else {
        return Ok(DecisionReplyResult::NeedsWebUi);
    };
    let trimmed = reply_text.trim();
    if trimmed.is_empty() {
        return Ok(DecisionReplyResult::NeedsWebUi);
    }

    // Identify required non-toggle fields (or the single editable field if all are optional).
    let non_toggle: Vec<&DecisionField> = fields
        .iter()
        .filter(|f| !matches!(f, DecisionField::Toggle { .. }))
        .collect();
    let required_non_toggle: Vec<&DecisionField> = non_toggle
        .iter()
        .copied()
        .filter(|f| match f {
            DecisionField::SingleChoice { required, .. }
            | DecisionField::MultiChoice { required, .. }
            | DecisionField::Text { required, .. } => *required,
            DecisionField::Toggle { .. } => false,
        })
        .collect();

    let target_field = if required_non_toggle.len() == 1 {
        required_non_toggle[0]
    } else if required_non_toggle.is_empty() && non_toggle.len() == 1 {
        non_toggle[0]
    } else if non_toggle.is_empty() && fields.len() == 1 {
        &fields[0]
    } else {
        return Ok(DecisionReplyResult::NeedsWebUi);
    };

    let mut answers = default_toggle_answers(fields);

    let (target_key, expected_answer, summary_label) = match target_field {
        DecisionField::SingleChoice { key, options, .. } => {
            let picked = if let Ok(num) = trimmed.parse::<usize>()
                && num >= 1
                && num <= options.len()
            {
                &options[num - 1]
            } else if let Some(opt) = options.iter().find(|o| {
                o.value.eq_ignore_ascii_case(trimmed) || o.label.eq_ignore_ascii_case(trimmed)
            }) {
                opt
            } else if titles_only {
                return Err("Reply with a valid choice number, or open zerohead.".into());
            } else {
                return Err(format!(
                    "Reply with a number from 1 to {} (or the exact option label).",
                    options.len()
                ));
            };
            let ans = DecisionAnswer::Text(picked.value.clone());
            answers.insert(key.clone(), ans.clone());
            (key.clone(), ans, picked.label.clone())
        }
        DecisionField::Text { key, .. } => {
            let ans = DecisionAnswer::Text(trimmed.to_owned());
            answers.insert(key.clone(), ans.clone());
            (key.clone(), ans, clip(trimmed, 80))
        }
        DecisionField::MultiChoice { key, options, .. } => {
            let mut chosen_values = Vec::new();
            let mut chosen_labels = Vec::new();
            for token in trimmed
                .split([',', ';'])
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let picked = if let Ok(num) = token.parse::<usize>()
                    && num >= 1
                    && num <= options.len()
                {
                    &options[num - 1]
                } else if let Some(opt) = options.iter().find(|o| {
                    o.value.eq_ignore_ascii_case(token) || o.label.eq_ignore_ascii_case(token)
                }) {
                    opt
                } else if titles_only {
                    return Err("Unknown option. Reply with option numbers (e.g. `1, 2`).".into());
                } else {
                    return Err(format!(
                        "Unknown option \"{token}\". Reply with option numbers (e.g. `1, 2`)."
                    ));
                };
                if !chosen_values.contains(&picked.value) {
                    chosen_values.push(picked.value.clone());
                    chosen_labels.push(picked.label.clone());
                }
            }
            if chosen_values.is_empty() {
                return Ok(DecisionReplyResult::NeedsWebUi);
            }
            let ans = DecisionAnswer::Choices(chosen_values);
            answers.insert(key.clone(), ans.clone());
            (key.clone(), ans, chosen_labels.join(", "))
        }
        DecisionField::Toggle { key, .. } => {
            let parsed = match trimmed.to_ascii_lowercase().as_str() {
                "yes" | "y" | "true" | "on" | "1" => true,
                "no" | "n" | "false" | "off" | "0" => false,
                _ => {
                    return Err("Reply Yes or No (or tap a button).".into());
                }
            };
            let ans = DecisionAnswer::Toggle(parsed);
            answers.insert(key.clone(), ans.clone());
            (
                key.clone(),
                ans,
                if parsed { "Yes".into() } else { "No".into() },
            )
        }
    };

    let res = crate::ui_blocks::resolve(
        state,
        UiBlocksResolveParams {
            company_id: company_id.clone(),
            block_id: block.id.clone(),
            action: UiBlockAction::Submit,
            answers: Some(DecisionAnswers(answers)),
            selected_op_indices: None,
            force_on_drift: None,
        },
        true,
    )
    .map_err(|e| {
        if titles_only {
            "Could not submit your answer.".to_owned()
        } else {
            e.0.message
        }
    })?;

    // Verify actual returned resolution; backend idempotently returns existing state for closed cards.
    if res.block.status != UiBlockStatus::Resolved {
        return Ok(DecisionReplyResult::AlreadyClosed(
            closed_block_status_message(res.block.status),
        ));
    }
    let matches_submitted = matches!(
        &res.block.resolution,
        Some(UiBlockResolution::Submit { answers })
            if answers.0.get(&target_key) == Some(&expected_answer)
    );
    if !matches_submitted {
        return Ok(DecisionReplyResult::AlreadyClosed(if titles_only {
            "Already answered."
        } else {
            "Already answered differently."
        }));
    }

    if titles_only {
        Ok(DecisionReplyResult::Submitted("Answered.".into()))
    } else {
        Ok(DecisionReplyResult::Submitted(format!(
            "Answered: {summary_label}."
        )))
    }
}

/// Handles `ui_block_decision`, `ui_block_dismiss`, and explicitly refuses `ui_block_apply`.
/// Verifies the actual returned resolution before reporting success and respects `titles_only`.
pub(crate) fn handle_ui_block_callback(
    state: &AppState,
    stored: &StoredChatCallback,
    payload: &Value,
    delivery: Option<&StoredChatDelivery>,
    original_text: &str,
    now: i64,
    titles_only: bool,
) -> Option<CallbackOutcome> {
    let company_id = &stored.company_id;
    let target_id = stored.target_id.as_str();
    let edit_base = if titles_only {
        original_text.lines().next().unwrap_or("")
    } else {
        original_text
    };
    match stored.action_kind.as_str() {
        "ui_block_apply" => Some(CallbackOutcome {
            toast: "Action proposals must be reviewed and applied in the zerohead web app.".into(),
            edit_text: None,
            follow_up: None,
            follow_up_link_task: None,
        }),
        "ui_block_dismiss" => {
            let block_id = UiBlockId::from(target_id.to_owned());
            match crate::ui_blocks::resolve(
                state,
                UiBlocksResolveParams {
                    company_id: company_id.clone(),
                    block_id,
                    action: UiBlockAction::Dismiss,
                    answers: None,
                    selected_op_indices: None,
                    force_on_drift: None,
                },
                true,
            ) {
                Ok(res) => {
                    if res.block.status == UiBlockStatus::Dismissed
                        && matches!(res.block.resolution, Some(UiBlockResolution::Dismiss))
                    {
                        if let Some(del) = delivery {
                            let _ = state.store.mark_chat_delivery_resolved(&del.id, now);
                        }
                        Some(CallbackOutcome {
                            toast: "Dismissed.".into(),
                            edit_text: Some(append_footer(edit_base, "✓ Dismissed")),
                            follow_up: None,
                            follow_up_link_task: None,
                        })
                    } else if res.block.status != UiBlockStatus::Active {
                        if let Some(del) = delivery {
                            let _ = state.store.mark_chat_delivery_resolved(&del.id, now);
                        }
                        let footer = closed_block_edit_footer(res.block.status);
                        Some(CallbackOutcome {
                            toast: closed_block_status_message(res.block.status).into(),
                            edit_text: Some(append_footer(edit_base, footer)),
                            follow_up: None,
                            follow_up_link_task: None,
                        })
                    } else {
                        Some(CallbackOutcome {
                            toast: "Could not dismiss.".into(),
                            edit_text: None,
                            follow_up: None,
                            follow_up_link_task: None,
                        })
                    }
                }
                Err(err) => Some(CallbackOutcome {
                    toast: if titles_only {
                        "Could not dismiss.".into()
                    } else {
                        clip(&err.0.message, CLIP_TEXT)
                    },
                    edit_text: None,
                    follow_up: None,
                    follow_up_link_task: None,
                }),
            }
        }
        "ui_block_decision" => {
            let block_id = UiBlockId::from(target_id.to_owned());
            let Some(field) = payload.get("field").and_then(Value::as_str) else {
                return Some(CallbackOutcome {
                    toast: "Missing decision field.".into(),
                    edit_text: None,
                    follow_up: None,
                    follow_up_link_task: None,
                });
            };
            let (answer, fallback_label): (DecisionAnswer, String) =
                if let Some(toggle_val) = payload.get("toggle").and_then(Value::as_bool) {
                    (
                        DecisionAnswer::Toggle(toggle_val),
                        if toggle_val { "Yes" } else { "No" }.to_owned(),
                    )
                } else if let Some(value) = payload.get("value").and_then(Value::as_str) {
                    (DecisionAnswer::Text(value.to_owned()), value.to_owned())
                } else {
                    return Some(CallbackOutcome {
                        toast: "Missing decision choice.".into(),
                        edit_text: None,
                        follow_up: None,
                        follow_up_link_task: None,
                    });
                };
            let label = payload
                .get("label")
                .and_then(Value::as_str)
                .unwrap_or(&fallback_label);

            let mut answers = state
                .store
                .company(company_id)
                .ok()
                .and_then(|db| db.ui_block(&block_id).ok())
                .map(|(block, _)| match &block.payload {
                    UiBlockPayload::DecisionCard { fields, .. } => default_toggle_answers(fields),
                    _ => BTreeMap::new(),
                })
                .unwrap_or_default();
            answers.insert(field.to_owned(), answer.clone());

            match crate::ui_blocks::resolve(
                state,
                UiBlocksResolveParams {
                    company_id: company_id.clone(),
                    block_id,
                    action: UiBlockAction::Submit,
                    answers: Some(DecisionAnswers(answers)),
                    selected_op_indices: None,
                    force_on_drift: None,
                },
                true,
            ) {
                Ok(res) => {
                    if res.block.status != UiBlockStatus::Resolved {
                        if res.block.status != UiBlockStatus::Active
                            && let Some(del) = delivery
                        {
                            let _ = state.store.mark_chat_delivery_resolved(&del.id, now);
                        }
                        let edit_text = if res.block.status != UiBlockStatus::Active {
                            Some(append_footer(
                                edit_base,
                                closed_block_edit_footer(res.block.status),
                            ))
                        } else {
                            None
                        };
                        return Some(CallbackOutcome {
                            toast: closed_block_status_message(res.block.status).into(),
                            edit_text,
                            follow_up: None,
                            follow_up_link_task: None,
                        });
                    }
                    let matches_submitted = matches!(
                        &res.block.resolution,
                        Some(UiBlockResolution::Submit { answers })
                            if answers.0.get(field) == Some(&answer)
                    );
                    if let Some(del) = delivery {
                        let _ = state.store.mark_chat_delivery_resolved(&del.id, now);
                    }
                    if !matches_submitted {
                        return Some(CallbackOutcome {
                            toast: if titles_only {
                                "Already answered.".into()
                            } else {
                                "Already answered differently.".into()
                            },
                            edit_text: Some(append_footer(edit_base, "✓ Answered")),
                            follow_up: None,
                            follow_up_link_task: None,
                        });
                    }
                    if titles_only {
                        Some(CallbackOutcome {
                            toast: "Answered.".into(),
                            edit_text: Some(append_footer(edit_base, "✓ Answered")),
                            follow_up: None,
                            follow_up_link_task: None,
                        })
                    } else {
                        Some(CallbackOutcome {
                            toast: format!("Answered: {}", clip(label, 80)),
                            edit_text: Some(append_footer(
                                edit_base,
                                &format!("✓ Answered: {}", clip(label, 80)),
                            )),
                            follow_up: None,
                            follow_up_link_task: None,
                        })
                    }
                }
                Err(err) => Some(CallbackOutcome {
                    toast: if titles_only {
                        "Could not submit answer.".into()
                    } else {
                        clip(&err.0.message, CLIP_TEXT)
                    },
                    edit_text: None,
                    follow_up: None,
                    follow_up_link_task: None,
                }),
            }
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zerohead_core::{AgentId, ChecklistItem, ChoiceOption, RunId, TaskId};

    fn sample_block(payload: UiBlockPayload) -> UiBlockRecord {
        UiBlockRecord {
            id: UiBlockId::from("blk-test"),
            company_id: CompanyId::from("c1"),
            run_id: RunId::from("r1"),
            task_id: Some(TaskId::from("t1")),
            comment_id: None,
            assistant_thread_id: None,
            assistant_message_id: None,
            agent_id: AgentId::from("a1"),
            inbox_item_id: None,
            state_hash: None,
            kind: payload.kind(),
            status: UiBlockStatus::Active,
            payload,
            resolution: None,
            created_at: 100,
            resolved_at: None,
        }
    }

    #[test]
    fn formats_all_five_block_kinds_without_raw_json() {
        let blocks = vec![
            sample_block(UiBlockPayload::DecisionCard {
                title: "Choose region".into(),
                summary: Some("Pick primary cluster.".into()),
                fields: vec![DecisionField::SingleChoice {
                    key: "region".into(),
                    label: "Region".into(),
                    options: vec![
                        ChoiceOption {
                            value: "us".into(),
                            label: "US East".into(),
                            hint: Some("Low latency".into()),
                        },
                        ChoiceOption {
                            value: "eu".into(),
                            label: "EU Central".into(),
                            hint: None,
                        },
                    ],
                    default_value: None,
                    required: true,
                }],
                submit_label: None,
            }),
            sample_block(UiBlockPayload::ActionProposal {
                title: "Create QA team".into(),
                rationale: Some("Dedicated QA.".into()),
                operations: vec![
                    ProposedAction::CreateTeam {
                        name: "QA".into(),
                        parent_team_id: None,
                        manager_agent_id: None,
                    },
                    ProposedAction::SetBudget {
                        scope: BudgetScope::Company,
                        target_id: None,
                        monthly_limit_cents: 3000,
                    },
                ],
                impact_notes: vec!["Sets company budget to $30/mo".into()],
            }),
            sample_block(UiBlockPayload::EntitySnapshot {
                title: Some("Status".into()),
                refs: vec![EntityRef::Agent {
                    id: AgentId::from("a1"),
                }],
            }),
            sample_block(UiBlockPayload::MetricTable {
                title: "Spend".into(),
                columns: vec!["Agent".into(), "Cost".into()],
                rows: vec![vec!["Ada".into(), "$4.20".into()]],
                footnote: Some("Priced runs".into()),
            }),
            sample_block(UiBlockPayload::ChecklistCard {
                title: "Release".into(),
                items: vec![
                    ChecklistItem {
                        label: "Tag build".into(),
                        checked: true,
                        note: Some("v1.0".into()),
                    },
                    ChecklistItem {
                        label: "Verify smoke".into(),
                        checked: false,
                        note: None,
                    },
                ],
                interactive: true,
            }),
        ];

        for block in &blocks {
            let plain = format_ui_block_plain(None, block, false);
            assert!(!plain.contains('{'), "raw JSON leaked: {plain}");
            assert!(!plain.contains("\"kind\""), "raw JSON leaked: {plain}");
            assert!(!plain.trim().is_empty());
        }

        let proposal = format_ui_block_plain(None, &blocks[1], false);
        assert!(proposal.contains("Create team QA"));
        assert!(proposal.contains("Set company budget to $30/mo"));
        assert!(proposal.contains("Review and apply this proposal in the zerohead web app."));

        let table = format_ui_block_plain(None, &blocks[3], false);
        assert!(table.contains("Agent | Cost"));
        assert!(table.contains("Ada | $4.20"));

        let check = format_ui_block_plain(None, &blocks[4], false);
        assert!(check.contains("Release (1/2)"));
        assert!(check.contains("[x] Tag build"));
        assert!(check.contains("[ ] Verify smoke"));
    }

    #[test]
    fn numbers_multichoice_options_and_bounds_lengths_preserving_web_footer() {
        let multi = sample_block(UiBlockPayload::DecisionCard {
            title: "Select targets".into(),
            summary: None,
            fields: vec![DecisionField::MultiChoice {
                key: "envs".into(),
                label: "Environments".into(),
                options: vec![
                    ChoiceOption {
                        value: "staging".into(),
                        label: "Staging".into(),
                        hint: Some("Pre-prod".into()),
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
        });
        let plain = format_ui_block_plain(None, &multi, false);
        assert!(plain.contains("1. Staging — Pre-prod"), "plain: {plain}");
        assert!(plain.contains("2. Production"), "plain: {plain}");

        // Long ActionProposal body is truncated to each platform's limit while preserving
        // the web-review guidance footer verbatim.
        let huge_body = format!(
            "Action proposal: Bulk migration\n\n{}",
            (1..=200)
                .map(|i| format!("{i}. Create task: Migrate cluster partition segment number {i:03} with verification"))
                .collect::<Vec<_>>()
                .join("\n")
        );
        for (platform, has_buttons) in [
            (ChatPlatform::Telegram, false),
            (ChatPlatform::Slack, true),
            (ChatPlatform::Whatsapp, true),
            (ChatPlatform::Whatsapp, false),
        ] {
            let limit = platform_message_limit(platform, has_buttons);
            let bounded = bound_message_with_footer(
                platform,
                has_buttons,
                &huge_body,
                Some(PROPOSAL_WEB_FOOTER),
            );
            assert!(
                bounded.chars().count() <= limit,
                "{platform:?} buttons={has_buttons}: len {} > {limit}",
                bounded.chars().count()
            );
            assert!(
                bounded.ends_with(PROPOSAL_WEB_FOOTER),
                "{platform:?} must preserve web review footer: {bounded}"
            );
        }
    }

    #[test]
    fn proposal_status_footer_reflects_actual_step_outcomes() {
        let make = |steps: Vec<zerohead_core::ProposedActionStepResult>| {
            let mut b = sample_block(UiBlockPayload::ActionProposal {
                title: "Changes".into(),
                rationale: None,
                operations: Vec::new(),
                impact_notes: Vec::new(),
            });
            b.status = UiBlockStatus::Resolved;
            b.resolution = Some(UiBlockResolution::Apply {
                result: zerohead_core::ActionProposalExecutionResult { steps },
            });
            b
        };

        let applied = make(vec![zerohead_core::ProposedActionStepResult {
            index: 0,
            status: ProposedActionStepStatus::Succeeded,
            entity: None,
            approval_id: None,
            message: None,
        }]);
        assert_eq!(proposal_status_footer(&applied), "✓ Applied 1 change");

        let pending_approval = make(vec![
            zerohead_core::ProposedActionStepResult {
                index: 0,
                status: ProposedActionStepStatus::Succeeded,
                entity: None,
                approval_id: None,
                message: None,
            },
            zerohead_core::ProposedActionStepResult {
                index: 1,
                status: ProposedActionStepStatus::Succeeded,
                entity: None,
                approval_id: Some(zerohead_core::ApprovalId::from("ap-1")),
                message: None,
            },
        ]);
        assert_eq!(
            proposal_status_footer(&pending_approval),
            "• 1 applied · 1 approval pending"
        );

        let failed = make(vec![zerohead_core::ProposedActionStepResult {
            index: 0,
            status: ProposedActionStepStatus::Failed,
            entity: None,
            approval_id: None,
            message: Some("conflict".into()),
        }]);
        assert_eq!(proposal_status_footer(&failed), "! 1 failed");
    }
}
