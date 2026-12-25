//! Owner methods for costs, budgets, usage windows, and approvals.

use serde_json::Value;
use zerohead_core::{
    APPROVAL_PAYLOAD_CHARS, ApprovalPayload, ApprovalPayloadPart, ApprovalResult,
    ApprovalsDecideParams, ApprovalsGetParams, ApprovalsListParams, ApprovalsListResult,
    ApprovalsPayloadParams, BudgetResult, BudgetsAcknowledgeFaultParams, BudgetsDeleteParams,
    BudgetsIncidentsParams, BudgetsIncidentsResult, BudgetsListParams, BudgetsListResult,
    BudgetsSetParams, CostsByTaskParams, CostsByTaskResult, CostsSummaryParams, CostsSummaryResult,
    RpcError, TRACKER_WRITE_KIND, TrackerWriteAction, TrackerWriteRequest, UsageClearParams,
    UsageWindowsResult,
};

use crate::AppState;
use crate::rpc;

pub(crate) fn costs_summary(
    state: &AppState,
    params: CostsSummaryParams,
) -> rpc::Outcome<CostsSummaryResult> {
    let rows = state.engine.cost_summary(&params.company_id, &params)?;
    Ok(CostsSummaryResult { rows })
}

pub(crate) fn costs_by_task(
    state: &AppState,
    params: CostsByTaskParams,
) -> rpc::Outcome<CostsByTaskResult> {
    Ok(CostsByTaskResult {
        rows: state.engine.task_costs(&params.company_id)?,
    })
}

pub(crate) fn budgets_list(
    state: &AppState,
    params: BudgetsListParams,
) -> rpc::Outcome<BudgetsListResult> {
    Ok(BudgetsListResult {
        budgets: state.engine.list_budgets(&params.company_id)?,
        fault: state.engine.spend_fault(&params.company_id)?,
    })
}

pub(crate) fn budgets_set(
    state: &AppState,
    params: BudgetsSetParams,
) -> rpc::Outcome<BudgetResult> {
    let company_id = params.company_id.clone();
    Ok(BudgetResult {
        budget: state.engine.set_budget(&company_id, params)?,
    })
}

pub(crate) fn budgets_delete(
    state: &AppState,
    params: BudgetsDeleteParams,
) -> rpc::Outcome<zerohead_core::rpc::Empty> {
    state
        .engine
        .delete_budget(&params.company_id, &params.budget_id)?;
    Ok(zerohead_core::rpc::Empty {})
}

pub(crate) fn budgets_incidents(
    state: &AppState,
    params: BudgetsIncidentsParams,
) -> rpc::Outcome<BudgetsIncidentsResult> {
    let (incidents, next_before) = state.engine.list_budget_incidents(
        &params.company_id,
        rpc::limit(params.limit),
        params.before.as_ref(),
    )?;
    Ok(BudgetsIncidentsResult {
        incidents,
        next_before,
    })
}

pub(crate) fn budgets_acknowledge_fault(
    state: &AppState,
    params: BudgetsAcknowledgeFaultParams,
) -> rpc::Outcome<zerohead_core::rpc::Empty> {
    state.engine.acknowledge_spend_fault(&params.company_id)?;
    Ok(zerohead_core::rpc::Empty {})
}

pub(crate) fn usage_clear(
    state: &AppState,
    params: UsageClearParams,
) -> rpc::Outcome<UsageWindowsResult> {
    Ok(UsageWindowsResult {
        windows: state
            .engine
            .clear_usage_window(params.adapter, &params.label)?,
    })
}

pub(crate) fn usage_windows(state: &AppState) -> rpc::Outcome<UsageWindowsResult> {
    Ok(UsageWindowsResult {
        windows: state.engine.list_usage_windows()?,
    })
}

pub(crate) fn approvals_list(
    state: &AppState,
    params: ApprovalsListParams,
) -> rpc::Outcome<ApprovalsListResult> {
    Ok(ApprovalsListResult {
        approvals: state.engine.list_approvals(
            &params.company_id,
            params.status,
            rpc::limit(params.limit),
        )?,
    })
}

pub(crate) fn approvals_get(
    state: &AppState,
    params: ApprovalsGetParams,
) -> rpc::Outcome<ApprovalResult> {
    Ok(ApprovalResult {
        approval: state
            .engine
            .get_approval(&params.company_id, &params.approval_id)?,
    })
}

/// Everything an approval would send, for the owner. What agents and other apps get is only the
/// cut summary.
pub(crate) fn approvals_payload(
    state: &AppState,
    params: ApprovalsPayloadParams,
) -> rpc::Outcome<ApprovalPayload> {
    let db = state.store.company(&params.company_id)?;
    let approval = db.get_approval(&params.approval_id)?;
    let nothing =
        || RpcError::invalid("This request sends nothing outside. Its details say what it is.");
    let mut hidden = false;
    let mut parts: Vec<(Option<String>, String)> = Vec::new();
    if approval.kind == TRACKER_WRITE_KIND {
        let request: TrackerWriteRequest =
            serde_json::from_str(&approval.details).map_err(|_| nothing())?;
        parts.push(match request.action {
            TrackerWriteAction::PostComment { body, .. } => (Some("comment".into()), body),
            TrackerWriteAction::UpdateStatus {
                external_state_name,
                ..
            } => (Some("status".into()), external_state_name),
        });
    } else {
        let mut call = db
            .external_request(&params.approval_id)?
            .ok_or_else(nothing)?;
        if call.connector_id == crate::mcp::THREAD_WORDS {
            // These words are the whole request.
            parts.push((None, call.arguments_summary));
        } else {
            if call.connector_id == crate::browser::BROWSER_APPROVAL_CONNECTOR_ID {
                // Which element and page, which the arguments name only by a number.
                let what = approval.details.split_once("\n\n");
                parts.extend(what.map(|(_, what)| (None, what.to_owned())));
            }
            // A credential is refused before a call is stored. One that was saved later is not
            // shown either.
            hidden = state
                .connectors
                .access(&state.store, &params.company_id, &db)
                .map_err(RpcError::internal)?
                .hide_credentials(&mut call.arguments);
            let fields = match call.arguments {
                Value::Object(fields) => fields,
                other => std::iter::once((String::new(), other)).collect(),
            };
            parts.extend(fields.into_iter().map(|(name, value)| {
                let text = match value {
                    Value::String(text) => text,
                    other => serde_json::to_string_pretty(&other).unwrap_or_default(),
                };
                (Some(name).filter(|name| !name.is_empty()), text)
            }));
        }
    }
    let mut left = if params.whole == Some(true) {
        usize::MAX
    } else {
        APPROVAL_PAYLOAD_CHARS
    };
    let (mut chars, mut shown) = (0, Vec::new());
    for (label, text) in parts {
        let text = visible(&text);
        let long = text.chars().count();
        chars += long;
        if left > 0 || long == 0 {
            shown.push(ApprovalPayloadPart {
                label: label.as_deref().map(visible),
                text: text.chars().take(left).collect(),
            });
        }
        left = left.saturating_sub(long);
    }
    Ok(ApprovalPayload {
        parts: shown,
        more: params.whole != Some(true) && chars > APPROVAL_PAYLOAD_CHARS,
        hidden,
        chars: i64::try_from(chars).unwrap_or(i64::MAX),
    })
}

/// Text as the owner reads it. A character that would hide or turn around what comes after it is
/// written out, so nothing is sent that he cannot see.
fn visible(text: &str) -> String {
    // The sign for a coloured emoji (U+FE0F) goes before a joiner.
    let joins = |c: char| {
        matches!(c, '\u{200C}' | '\u{200D}' | '\u{FE00}'..='\u{FE0E}') || c.is_whitespace()
    };
    let mut out = String::with_capacity(text.len());
    let mut last = None;
    for c in text.chars() {
        let odd = (c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
            || matches!(c, '\u{00AD}' | '\u{034F}' | '\u{061C}' | '\u{115F}' | '\u{1160}'
                | '\u{17B4}' | '\u{17B5}' | '\u{180B}'..='\u{180F}' | '\u{200B}'
                | '\u{200E}' | '\u{200F}' | '\u{2028}'..='\u{202E}' | '\u{2060}'..='\u{206F}'
                | '\u{3164}' | '\u{FEFF}' | '\u{FFA0}' | '\u{FFF9}'..='\u{FFFB}'
                | '\u{E0000}'..='\u{E0FFF}')
            // Emoji, Persian and Indic words are written with these, one at a time. Several in a row can only hide something.
            || (matches!(c, '\u{200C}' | '\u{200D}' | '\u{FE00}'..='\u{FE0F}') && last.is_none_or(joins));
        last = Some(c);
        if odd {
            out.push_str(&format!("⟨U+{:04X}⟩", u32::from(c)));
        } else {
            out.push(c);
        }
    }
    out
}

pub(crate) async fn approvals_decide(
    state: &AppState,
    params: ApprovalsDecideParams,
) -> rpc::Outcome<ApprovalResult> {
    use crate::composio::blocking;
    if params
        .reason
        .as_deref()
        .is_some_and(|s| s.trim().chars().count() > 2000)
    {
        return Err(zerohead_core::RpcError::invalid("a reason is at most 2000 characters").into());
    }
    let mut provision = None;
    if params.decision == zerohead_core::ApprovalDecision::Approved {
        let (store, c, id) = (
            state.store.clone(),
            params.company_id.clone(),
            params.approval_id.clone(),
        );
        if let Some(work) = blocking(move || Ok(store.company(&c)?.claim_provision(&id)?)).await? {
            provision = Some(
                crate::triggers::provision(state, work)
                    .await
                    .unwrap_or(zerohead_store::Provisioned::Interrupted),
            );
        }
    }
    let engine = state.engine.clone();
    blocking(move || {
        Ok(ApprovalResult {
            approval: engine.finish_approval(
                &params.company_id,
                &params.approval_id,
                params.decision,
                params.reason.as_deref(),
                provision,
            )?,
        })
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::visible;

    #[test]
    fn nothing_that_hides_words_is_left_out_of_what_the_owner_reads() {
        for (hidden, shown) in [
            ("a\u{200B}b", "a⟨U+200B⟩b"),
            ("a\u{00AD}b\u{2028}c", "a⟨U+00AD⟩b⟨U+2028⟩c"),
            ("a\u{E0101}\u{E0049}", "a⟨U+E0101⟩⟨U+E0049⟩"),
            ("a\u{FE01}\u{FE02}", "a\u{FE01}⟨U+FE02⟩"),
            ("a \u{200D}b\u{7}", "a ⟨U+200D⟩b⟨U+0007⟩"),
        ] {
            assert_eq!(visible(hidden), shown);
        }
        // Whole words of people are left as they are.
        for text in [
            "می\u{200C}خواهم",
            "👩\u{200D}💻 ❤\u{FE0F}\u{200D}🔥",
            "two\nlines\t",
        ] {
            assert_eq!(visible(text), text);
        }
    }
}
