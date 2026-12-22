//! Direct project trackers formatting and helpers (`plan/50`, API level 67).

use zerohead_core::{
    Actor, Agent, Approval, ApprovalStatus, TRACKER_WRITE_KIND, TaskStatus, TaskTrackerLinkSummary,
    TrackerIntegration, TrackerKind, TrackerLinkSyncState, TrackerMapping, TrackerSyncMode,
    TrackerSyncReport, TrackerSyncStatus, TrackerView, TrackerWriteAction, TrackerWriteRequest,
};

use crate::actions::task_status_label;
use crate::memory_ui::clean;

/// API level introducing direct project trackers (`plan/50`).
pub const TRACKERS_API_LEVEL: u32 = zerohead_core::TRACKERS_API_LEVEL;

/// Cloneable TUI snapshot of `TrackerView` (whose core wire struct intentionally omits `Clone`).
#[derive(Debug, Clone)]
pub struct TrackerSummary {
    pub integration: TrackerIntegration,
    pub enabled: bool,
    pub linked_task_count: u32,
    pub pending_task_count: u32,
    pub failed_task_count: u32,
    pub last_report: Option<TrackerSyncReport>,
    pub mappings: Vec<TrackerMapping>,
}

impl From<TrackerView> for TrackerSummary {
    fn from(v: TrackerView) -> Self {
        Self {
            integration: v.integration,
            enabled: v.enabled,
            linked_task_count: v.linked_task_count,
            pending_task_count: v.pending_task_count,
            failed_task_count: v.failed_task_count,
            last_report: v.last_report,
            mappings: v.mappings,
        }
    }
}

pub fn provider_label(kind: TrackerKind) -> &'static str {
    match kind {
        TrackerKind::Linear => "Linear",
        TrackerKind::ClickUp => "ClickUp",
    }
}

pub fn sync_mode_label(mode: TrackerSyncMode) -> &'static str {
    match mode {
        TrackerSyncMode::ApprovalRequired => "Review before write",
        TrackerSyncMode::AutoSync => "Auto-sync",
    }
}

pub fn sync_status_label(status: TrackerSyncStatus) -> &'static str {
    match status {
        TrackerSyncStatus::Idle => "Idle",
        TrackerSyncStatus::Ok => "Synced",
        TrackerSyncStatus::Error => "Error",
    }
}

pub fn link_state_label(state: TrackerLinkSyncState) -> &'static str {
    match state {
        TrackerLinkSyncState::Synced => "Synced",
        TrackerLinkSyncState::PendingApproval => "Waiting for approval",
        TrackerLinkSyncState::Error => "Sync error",
    }
}

/// Validates an external tracker URL as `https://` without control characters or credentials.
pub fn safe_https_url(raw: &str) -> Option<&str> {
    let trimmed = raw.trim();
    let rest = trimmed.strip_prefix("https://")?;
    if rest.is_empty() || trimmed.chars().any(char::is_control) {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    Some(trimmed)
}

fn has_json_key(haystack: &str, key: &str) -> bool {
    let needle = format!("\"{key}\"");
    let mut rest = haystack;
    while let Some(idx) = rest.find(&needle) {
        let after = &rest[idx + needle.len()..];
        if after.trim_start().starts_with(':') {
            return true;
        }
        rest = after;
    }
    false
}

/// Presentation-only guard for Inbox approval bodies that look like serialized
/// `TrackerWriteRequest` JSON, including payloads clipped at `INBOX_BODY_CHARS` (4,000 chars +
/// `…`), sanitized of internal IDs, or malformed.
///
/// NEVER use this to identify a tracker approval or render tracker summaries/links — always
/// require an authoritative `Approval` (`approval.kind == TRACKER_WRITE_KIND` + `approval.details`).
pub fn looks_like_serialized_tracker_write(raw: &str) -> bool {
    let trimmed = raw.trim();
    if !trimmed.starts_with('{') {
        return false;
    }
    const PRIMARY_KEYS: &[&str] = &[
        "integration_id",
        "external_key",
        "external_id",
        "external_url",
        "external_state_id",
        "external_state_name",
    ];
    if PRIMARY_KEYS.iter().any(|k| has_json_key(trimmed, k)) {
        return true;
    }
    const SECONDARY_KEYS: &[&str] = &[
        "integration_name",
        "task_id",
        "task_number",
        "action",
        "comment_id",
        "from_status",
        "to_status",
        "actor",
        "kind",
    ];
    let mut hits = 0usize;
    for key in SECONDARY_KEYS {
        if has_json_key(trimmed, key) {
            hits += 1;
            if hits >= 2 {
                return true;
            }
        }
    }
    false
}

pub fn parse_tracker_write(raw: &str) -> Option<TrackerWriteRequest> {
    let trimmed = raw.trim();
    if !trimmed.starts_with('{') {
        return None;
    }
    serde_json::from_str::<TrackerWriteRequest>(trimmed).ok()
}

pub fn tracker_write_from_approval(approval: &Approval) -> Option<TrackerWriteRequest> {
    if approval.kind != TRACKER_WRITE_KIND {
        return None;
    }
    parse_tracker_write(&approval.details)
}

pub fn tracker_write_actor_name(req: &TrackerWriteRequest, agents: &[Agent]) -> String {
    match &req.actor {
        Actor::User => "You".into(),
        Actor::System => "System".into(),
        Actor::Agent(id) => agents
            .iter()
            .find(|a| &a.id == id)
            .map(|a| a.name.clone())
            .unwrap_or_else(|| "An agent".into()),
    }
}

pub fn approval_actor_name(approval: &Approval, agents: &[Agent]) -> String {
    if !approval.agent_id.as_str().is_empty() {
        return agents
            .iter()
            .find(|a| a.id == approval.agent_id)
            .map(|a| a.name.clone())
            .unwrap_or_else(|| "An agent".into());
    }
    if let Some(req) = tracker_write_from_approval(approval) {
        return tracker_write_actor_name(&req, agents);
    }
    "You".into()
}

pub fn tracker_write_summary(req: &TrackerWriteRequest) -> String {
    let provider = provider_label(req.kind);
    let key = clean(&req.external_key);
    match &req.action {
        TrackerWriteAction::UpdateStatus {
            from_status,
            to_status,
            external_state_name,
            ..
        } => format!(
            "Update {provider} {key} status ({} -> {}, external: {}).",
            status_word(*from_status),
            status_word(*to_status),
            clean(external_state_name)
        ),
        TrackerWriteAction::PostComment { body, .. } => {
            let single = clean(body);
            let clipped = if single.chars().count() > 120 {
                let head: String = single.chars().take(119).collect();
                format!("{head}…")
            } else {
                single
            };
            format!("Post comment to {provider} {key}: \"{clipped}\"")
        }
    }
}

pub fn tracker_write_lines(
    req: &TrackerWriteRequest,
    status: ApprovalStatus,
    agents: &[Agent],
) -> Vec<String> {
    let actor = tracker_write_actor_name(req, agents);
    tracker_write_lines_with_actor(req, status, &actor)
}

pub fn tracker_write_lines_with_actor(
    req: &TrackerWriteRequest,
    status: ApprovalStatus,
    actor_name: &str,
) -> Vec<String> {
    let provider = provider_label(req.kind);
    let is_pending = status == ApprovalStatus::Pending;
    let heading = match status {
        ApprovalStatus::Pending => format!("This will update {provider}."),
        ApprovalStatus::Approved => format!("Approved update for {provider}."),
        ApprovalStatus::Rejected => format!("Rejected update for {provider}."),
    };
    let mut lines = vec![
        heading,
        format!("Tracker: {provider} · {}", clean(&req.integration_name)),
        format!("External ticket: {}", clean(&req.external_key)),
    ];
    if let Some(url) = safe_https_url(&req.external_url) {
        lines.push(format!("External link: {}", clean(url)));
    }
    lines.push(format!("Zerohead task: #{}", req.task_number));
    lines.push(format!("Triggered by: {}", clean(actor_name)));
    match &req.action {
        TrackerWriteAction::UpdateStatus {
            from_status,
            to_status,
            external_state_name,
            ..
        } => {
            let label = if is_pending {
                "Proposed status"
            } else {
                "Status change"
            };
            lines.push(format!(
                "{label}: {} -> {} (external: {})",
                status_word(*from_status),
                status_word(*to_status),
                clean(external_state_name)
            ));
        }
        TrackerWriteAction::PostComment { body, .. } => {
            lines.push(if is_pending {
                "Proposed comment:".into()
            } else {
                "Comment:".into()
            });
            for line in body.lines() {
                lines.push(format!("  {}", clean(line)));
            }
        }
    }
    let footnote = match status {
        ApprovalStatus::Pending => format!(
            "Approving sends this exact update to {provider} once. Rejecting leaves {} unchanged.",
            clean(&req.external_key)
        ),
        ApprovalStatus::Approved => format!(
            "Approval was recorded for this {provider} update. Check the task or Settings -> Project trackers for delivery status."
        ),
        ApprovalStatus::Rejected => format!(
            "This {provider} update was rejected and was not sent to {}.",
            clean(&req.external_key)
        ),
    };
    lines.push(footnote);
    lines
}

/// Formats compact inline ticket badges for a TUI task row: `([ENG-123], needs_attention)`.
pub fn format_task_badges(links: &[TaskTrackerLinkSummary]) -> Option<(String, bool)> {
    if links.is_empty() {
        return None;
    }
    let mut attention = false;
    let parts: Vec<String> = links
        .iter()
        .map(|link| {
            let key = clean(&link.external_key);
            match link.sync_state {
                TrackerLinkSyncState::Synced => format!("[{key}]"),
                TrackerLinkSyncState::PendingApproval => {
                    attention = true;
                    format!("[{key} · approval]")
                }
                TrackerLinkSyncState::Error => format!("[{key} · error]"),
            }
        })
        .collect();
    Some((parts.join(" "), attention))
}

pub fn format_sync_report(report: &TrackerSyncReport) -> String {
    if let Some(err) = report.error.as_deref().filter(|s| !s.trim().is_empty()) {
        return format!("Sync failed: {}", clean(err));
    }
    let mut parts = Vec::new();
    if report.pulled_created > 0 {
        parts.push(format!("{} new", report.pulled_created));
    }
    if report.pulled_updated > 0 {
        parts.push(format!("{} updated", report.pulled_updated));
    }
    if report.pushed_count > 0 {
        parts.push(format!("{} pushed", report.pushed_count));
    }
    if report.queued_approvals > 0 {
        parts.push(format!("{} queued for approval", report.queued_approvals));
    }
    if report.skipped_echoes > 0 {
        parts.push(format!("{} echoes skipped", report.skipped_echoes));
    }
    if parts.is_empty() {
        "Synced (no changes).".into()
    } else {
        format!("Synced: {}.", parts.join(" · "))
    }
}

fn status_word(status: TaskStatus) -> &'static str {
    task_status_label(status)
}

#[cfg(test)]
mod tests {
    use super::*;
    use zerohead_core::{
        AgentId, CommentId, TaskId, TrackerIntegrationId, TrackerLinkSyncState, TrackerWriteAction,
    };

    fn sample_request(action: TrackerWriteAction, actor: Actor) -> TrackerWriteRequest {
        TrackerWriteRequest {
            integration_id: TrackerIntegrationId::from("tr-1"),
            integration_name: "Engineering Linear".into(),
            kind: TrackerKind::Linear,
            task_id: TaskId::from("t-1"),
            task_number: 42,
            external_id: "lin-issue-1".into(),
            external_key: "ENG-123".into(),
            external_url: "https://linear.app/acme/issue/ENG-123".into(),
            action,
            actor,
        }
    }

    #[test]
    fn parses_status_and_comment_requests_and_formats_plain_english() {
        let status_req = sample_request(
            TrackerWriteAction::UpdateStatus {
                from_status: TaskStatus::InProgress,
                to_status: TaskStatus::Done,
                external_state_id: "st-done".into(),
                external_state_name: "Done".into(),
            },
            Actor::User,
        );
        let json = serde_json::to_string(&status_req).unwrap();
        let parsed = parse_tracker_write(&json).expect("parses status write");
        assert_eq!(parsed, status_req);
        assert_eq!(
            tracker_write_summary(&parsed),
            "Update Linear ENG-123 status (In progress -> Done, external: Done)."
        );
        let lines = tracker_write_lines(&parsed, ApprovalStatus::Pending, &[]);
        assert!(lines.iter().any(|l| l == "This will update Linear."));
        assert!(
            lines
                .iter()
                .any(|l| l.contains("Linear · Engineering Linear"))
        );
        assert!(lines.iter().any(|l| l.contains("ENG-123")));
        assert!(lines.iter().any(|l| l.contains("Triggered by: You")));
        assert!(
            lines
                .iter()
                .any(|l| l.contains("Proposed status: In progress -> Done (external: Done)"))
        );
        assert!(
            lines
                .iter()
                .any(|l| l.contains("Approving sends this exact update to Linear once."))
        );

        let approved_lines = tracker_write_lines(&parsed, ApprovalStatus::Approved, &[]);
        assert!(
            approved_lines
                .iter()
                .any(|l| l == "Approved update for Linear.")
        );
        assert!(
            approved_lines
                .iter()
                .any(|l| l.contains("Status change: In progress -> Done (external: Done)"))
        );
        assert!(
            approved_lines
                .iter()
                .any(|l| l.contains("Approval was recorded for this Linear update."))
        );
        assert!(
            !approved_lines
                .iter()
                .any(|l| l.contains("This will update"))
        );
        assert!(!approved_lines.iter().any(|l| l.contains("Approving sends")));
        assert!(!approved_lines.iter().any(|l| l.contains("Proposed")));

        let rejected_lines = tracker_write_lines(&parsed, ApprovalStatus::Rejected, &[]);
        assert!(
            rejected_lines
                .iter()
                .any(|l| l == "Rejected update for Linear.")
        );
        assert!(
            rejected_lines
                .iter()
                .any(|l| l.contains("was rejected and was not sent to ENG-123."))
        );
        assert!(
            !rejected_lines
                .iter()
                .any(|l| l.contains("This will update"))
        );
        assert!(!rejected_lines.iter().any(|l| l.contains("Approving sends")));
        assert!(!rejected_lines.iter().any(|l| l.contains("Proposed")));

        let comment_req = sample_request(
            TrackerWriteAction::PostComment {
                body: "Shipped fix and verified tests.".into(),
                comment_id: CommentId::from("c-1"),
            },
            Actor::Agent(AgentId::from("a-1")),
        );
        let summary = tracker_write_summary(&comment_req);
        assert!(summary.contains("Post comment to Linear ENG-123"));
        assert!(summary.contains("Shipped fix and verified tests."));
        let rejected_comment = tracker_write_lines(&comment_req, ApprovalStatus::Rejected, &[]);
        assert!(rejected_comment.iter().any(|l| l == "Comment:"));
        assert!(
            !rejected_comment
                .iter()
                .any(|l| l.contains("Proposed comment"))
        );
    }

    #[test]
    fn detects_clipped_sanitized_and_malformed_serialized_tracker_bodies_without_false_positives() {
        let long_comment = "A".repeat(4_500);
        let req = sample_request(
            TrackerWriteAction::PostComment {
                body: long_comment,
                comment_id: CommentId::from("cm-long"),
            },
            Actor::User,
        );
        let full_json = serde_json::to_string(&req).unwrap();
        let clipped_prefix: String = full_json
            .chars()
            .take(zerohead_core::INBOX_BODY_CHARS - 1)
            .collect();
        let clipped = format!("{clipped_prefix}…");
        assert!(parse_tracker_write(&clipped).is_none());
        assert!(looks_like_serialized_tracker_write(&clipped));

        let sanitized = r#"{"integration_id":"[redacted]","task_id":"Task #42","action":{"type":"post_comment","body":"hi…"#;
        assert!(looks_like_serialized_tracker_write(sanitized));

        let malformed = r#"{"external_key": "ENG-123", broken"#;
        assert!(looks_like_serialized_tracker_write(malformed));

        assert!(!looks_like_serialized_tracker_write(
            "Please approve deploying v2.4 to production."
        ));
        assert!(!looks_like_serialized_tracker_write(
            "{urgent} Please review the Q4 budget."
        ));
        assert!(!looks_like_serialized_tracker_write(
            r#"{"note":"ordinary json"}"#
        ));
    }

    #[test]
    fn rejects_non_https_or_credentialed_urls() {
        assert_eq!(
            safe_https_url("https://linear.app/acme/issue/ENG-1"),
            Some("https://linear.app/acme/issue/ENG-1")
        );
        assert_eq!(safe_https_url("javascript:alert(1)"), None);
        assert_eq!(safe_https_url("http://linear.app/acme/issue/ENG-1"), None);
        assert_eq!(safe_https_url("https://user:pass@linear.app/a"), None);
    }

    #[test]
    fn formats_task_badges_with_attention_flag() {
        let synced = TaskTrackerLinkSummary {
            integration_id: TrackerIntegrationId::from("tr-1"),
            kind: TrackerKind::Linear,
            integration_name: "Linear".into(),
            external_id: "id-1".into(),
            external_key: "ENG-123".into(),
            external_url: "https://linear.app/acme/issue/ENG-123".into(),
            external_status: "In Progress".into(),
            sync_state: TrackerLinkSyncState::Synced,
            last_synced_at: Some(1_000),
            last_error: None,
        };
        assert_eq!(
            format_task_badges(std::slice::from_ref(&synced)),
            Some(("[ENG-123]".into(), false))
        );

        let pending = TaskTrackerLinkSummary {
            sync_state: TrackerLinkSyncState::PendingApproval,
            ..synced.clone()
        };
        assert_eq!(
            format_task_badges(&[pending]),
            Some(("[ENG-123 · approval]".into(), true))
        );

        let errored = TaskTrackerLinkSummary {
            sync_state: TrackerLinkSyncState::Error,
            ..synced
        };
        assert_eq!(
            format_task_badges(&[errored]),
            Some(("[ENG-123 · error]".into(), false))
        );
    }
}
