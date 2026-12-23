//! Owner RPCs. Evaluations are transient and cannot invoke an agent or publish a card.
use crate::{AppState, rpc::Outcome};
use zerohead_core::*;

pub(crate) fn list(state: &AppState, p: LensesListParams) -> Outcome<Vec<SavedLens>> {
    Ok(state.store.company(&p.company_id)?.list_lenses()?)
}
pub(crate) fn create(state: &AppState, p: LensesCreateParams) -> Outcome<SavedLens> {
    Ok(state.store.company(&p.company_id)?.save_lens(
        None,
        &p.title,
        p.description.as_deref(),
        &p.sections,
    )?)
}
pub(crate) fn update(state: &AppState, p: LensesUpdateParams) -> Outcome<SavedLens> {
    Ok(state.store.company(&p.company_id)?.save_lens(
        Some(&p.lens_id),
        &p.title,
        p.description.as_deref(),
        &p.sections,
    )?)
}
pub(crate) fn delete(state: &AppState, p: LensParams) -> Outcome<rpc::Empty> {
    state
        .store
        .company(&p.company_id)?
        .delete_lens(&p.lens_id)?;
    Ok(rpc::Empty {})
}
pub(crate) fn evaluate(state: &AppState, p: LensParams) -> Outcome<Vec<UiBlockPayload>> {
    let mut blocks = state
        .store
        .company(&p.company_id)?
        .evaluate_lens(&p.lens_id)?;
    for block in &mut blocks {
        if !matches!(
            block,
            UiBlockPayload::EntitySnapshot { .. } | UiBlockPayload::MetricTable { .. }
        ) {
            return Err(RpcError::invalid("Expected a read-only view.").into());
        }
        crate::ui_blocks::validate(block)?;
    }
    Ok(blocks)
}
