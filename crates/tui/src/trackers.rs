//! Direct project trackers formatting and helpers (`plan/50`, API level 67).

use zerohead_core::{
    Actor, Agent, Approval, TRACKER_WRITE_KIND, TaskStatus, TaskTrackerLinkSummary,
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

pub fn tracker_write_lines(req: &TrackerWriteRequest, agents: &[Agent]) -> Vec<String> {
    let actor = tracker_write_actor_name(req, agents);
    tracker_write_lines_with_actor(req, &actor)
}

pub fn tracker_write_lines_with_actor(req: &TrackerWriteRequest, actor_name: &str) -> Vec<String> {
    let provider = provider_label(req.kind);
    let mut lines = vec![
        format!("This will update {provider}."),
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
            lines.push(format!(
                "Proposed status: {} -> {} (external: {})",
                status_word(*from_status),
                status_word(*to_status),
                clean(external_state_name)
            ));
        }
        TrackerWriteAction::PostComment { body, .. } => {
            lines.push("Proposed comment:".into());
            for line in body.lines() {
                lines.push(format!("  {}", clean(line)));
            }
        }
    }
    lines.push(format!(
        "Approving sends this exact update to {provider} once. Rejecting leaves {} unchanged.",
        clean(&req.external_key)
    ));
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
        let lines = tracker_write_lines(&parsed, &[]);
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
