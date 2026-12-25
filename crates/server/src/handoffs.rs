//! `handoffs.*`: bots that ask each other for work, for the owner (`plan/51` §5, API level 78). The
//! bots' own tools are in `mcp/conversation.rs`.

use std::sync::Arc;

use zerohead_core::{
    BotAsk, CompanyId, HandoffParams, HandoffResult, HandoffSettings, HandoffState, HandoffView,
    HandoffsConfigureParams, HandoffsDecideParams, HandoffsDecideResult, HandoffsRevokeParams,
    HandoffsSettingsParams, RpcError,
};
use zerohead_store::{AskView, CompanyDb};

use crate::AppState;
use crate::bot_chats::{file, ready, wait_of};
use crate::rpc::Outcome;

/// A request as the apps get it: with why it waits and what it does, which only the engine knows.
pub(crate) fn asked(state: &AppState, company: &CompanyId, view: AskView) -> BotAsk {
    let AskView { mut ask, waits } = view;
    if ask.state == HandoffState::Waiting {
        let place = ask.task.as_ref().filter(|_| waits).map(|task| &task.id);
        ask.wait = wait_of(state, company, place);
        if ask.wait.as_ref().is_some_and(|wait| wait.holds()) {
            ask.state = HandoffState::Held;
        }
    }
    ask.step = ask
        .run_id
        .as_ref()
        .and_then(|run| state.engine.step_of_run(run));
    ask
}

fn line(state: &AppState, db: &CompanyDb, company: &CompanyId, handoff: &str) -> Outcome<BotAsk> {
    Ok(asked(state, company, db.ask_view(handoff)?))
}

pub(crate) fn settings(state: &AppState, p: HandoffsSettingsParams) -> Outcome<HandoffSettings> {
    Ok(ready(state, &p.company_id)?.handoff_settings()?)
}

pub(crate) fn configure(state: &AppState, p: HandoffsConfigureParams) -> Outcome<HandoffSettings> {
    ready(state, &p.company_id)?;
    Ok(state
        .engine
        .configure_handoffs(&p.company_id, p.mode, p.paused, p.expected_revision)?)
}

pub(crate) fn revoke(state: &AppState, p: HandoffsRevokeParams) -> Outcome<HandoffSettings> {
    ready(state, &p.company_id)?;
    Ok(state.engine.revoke_handoff_pair(
        &p.company_id,
        &p.from_id,
        &p.to_id,
        p.expected_revision,
    )?)
}

pub(crate) fn decide(state: &AppState, p: HandoffsDecideParams) -> Outcome<HandoffsDecideResult> {
    let db: Arc<CompanyDb> = ready(state, &p.company_id)?;
    let approval = state
        .engine
        .decide_ask(&p.company_id, &p.approval_id, p.decision)?;
    let handoff = approval
        .ask
        .as_ref()
        .ok_or_else(|| RpcError::invalid("This request is not about asking another bot."))?
        .handoff_id
        .clone();
    Ok(HandoffsDecideResult {
        handoff: line(state, &db, &p.company_id, &handoff)?,
        approval,
    })
}

pub(crate) fn get(state: &AppState, p: HandoffParams, remote: bool) -> Outcome<HandoffView> {
    let db = ready(state, &p.company_id)?;
    let detail = db.handoff_detail(&p.handoff_id)?;
    Ok(HandoffView {
        handoff: asked(state, &p.company_id, detail.view),
        brief: detail.brief,
        done_when: detail.done_when,
        files: detail
            .files
            .into_iter()
            .map(|stored| file(state, &p.company_id, stored, remote))
            .collect(),
        above: detail.above,
        runs: detail.runs,
        asked: detail
            .asked
            .into_iter()
            .map(|view| asked(state, &p.company_id, view))
            .collect(),
        result: detail.result,
    })
}

pub(crate) fn stop(state: &AppState, p: HandoffParams) -> Outcome<HandoffResult> {
    let db = ready(state, &p.company_id)?;
    state.engine.stop_ask(&p.company_id, &p.handoff_id)?;
    Ok(HandoffResult {
        handoff: line(state, &db, &p.company_id, &p.handoff_id)?,
    })
}
