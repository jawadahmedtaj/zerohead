//! `bot_files.*`, and `soul.md` and `memory.md` where an app reaches them through `memory.*`
//! (`plan/51` §6). The engine decides everything; this turns it into answers.

use zerohead_core::rpc::{MemoryWriteParams, MemoryWriteResult};
use zerohead_core::{
    Actor, AgentId, BotFilesGetParams, BotFilesResolveParams, BotFilesSetAccessParams,
    BotFilesView, CompanyId, MemoryChange, MemoryChangedPath, MemoryPage, MemoryPathAction,
    MemoryPlace, MemorySearchHit, RpcError, now_ms,
};
use zerohead_engine::memory::{MemoryScope, author_for_user, to_core_author};
use zerohead_memory::{BotFile, REVISION_ABSENT, revision_for};
use zerohead_store::{BotText, CompanyDb};

use crate::AppState;
use crate::rpc::Outcome;

pub(crate) fn get(state: &AppState, p: BotFilesGetParams) -> Outcome<BotFilesView> {
    Ok(state.engine.bot_files(&p.company_id, &p.agent_id)?)
}

pub(crate) fn resolve(state: &AppState, p: BotFilesResolveParams) -> Outcome<BotFilesView> {
    Ok(state.engine.resolve_bot_file(&p)?)
}

pub(crate) fn set_access(state: &AppState, p: BotFilesSetAccessParams) -> Outcome<BotFilesView> {
    Ok(state.engine.set_bot_company_read(
        &p.company_id,
        &p.agent_id,
        p.company_read,
        p.expected_revision,
    )?)
}

/// The approved text as a page. What is in the file on the computer is never shown here.
pub(crate) fn approved_page(
    db: &CompanyDb,
    agent_id: &AgentId,
    file: BotFile,
) -> Result<MemoryPage, zerohead_store::StoreError> {
    let text = match file {
        BotFile::Soul => BotText::Soul,
        BotFile::Memory => BotText::Notes,
    };
    let row = db.bot_file(agent_id, text)?;
    let changed_by = match row.author {
        Some(Actor::User) => Some(author_for_user()),
        Some(Actor::Agent(id)) => db
            .get_agent(&id)
            .ok()
            .map(|agent| zerohead_engine::memory::author_for_agent(&agent)),
        _ => None,
    };
    Ok(MemoryPage {
        path: file.path().to_owned(),
        title: file.path().to_owned(),
        revision: revision_for(row.text.as_bytes()),
        content: row.text,
        changed_at: row.updated_at,
        changed_by: changed_by.map(to_core_author),
    })
}

/// `memory.write` of `soul.md` or `memory.md`: the owner approves the text by saving it.
pub(crate) fn owner_write(
    state: &AppState,
    agent_id: &AgentId,
    file: BotFile,
    p: &MemoryWriteParams,
) -> Outcome<MemoryWriteResult> {
    let db = state.store.company(&p.company_id)?;
    let before = approved_page(&db, agent_id, file)?;
    if let Some(base) = p.base_revision.as_deref()
        && base != before.revision
        && !(base == REVISION_ABSENT && before.content.is_empty())
    {
        return Err(RpcError::conflict("page changed since the given base revision").into());
    }
    state
        .engine
        .save_bot_file(&p.company_id, agent_id, file, &p.content, &Actor::User)?;
    let author = author_for_user();
    // The commit the text was written with. None yet when the folder could not be used.
    let id = state
        .engine
        .memory_in(&p.company_id, &MemoryScope::Agent(agent_id.clone()))
        .ok()
        .and_then(|repo| repo.bot_file_changes(file, 1).ok()?.pop())
        .map(|change| change.id)
        .unwrap_or_default();
    Ok(MemoryWriteResult {
        change: MemoryChange {
            id,
            author_name: author.name,
            author_id: author.id,
            message: format!("Update {}", file.path()),
            changed_at: now_ms(),
            paths: vec![MemoryChangedPath {
                path: file.path().to_owned(),
                action: MemoryPathAction::Modified,
            }],
            changed: p.content != before.content,
        },
        revision: revision_for(p.content.as_bytes()),
    })
}

/// The hits of several memories in one list, best first. The scores of two indexes cannot be
/// compared, so the memories take turns.
pub(crate) fn merge_hits(
    found: Vec<(MemoryPlace, Vec<MemorySearchHit>)>,
    limit: usize,
) -> Vec<MemorySearchHit> {
    let mut lists: Vec<_> = found
        .into_iter()
        .map(|(place, hits)| (place, hits.into_iter()))
        .collect();
    let mut out = Vec::new();
    while out.len() < limit {
        let before = out.len();
        for (place, hits) in &mut lists {
            if out.len() < limit
                && let Some(mut hit) = hits.next()
            {
                hit.scope = Some(*place);
                out.push(hit);
            }
        }
        if out.len() == before {
            break;
        }
    }
    out
}

/// The memories an owner's search with `both` covers: what that agent can read.
pub(crate) fn readable_places(
    state: &AppState,
    company_id: &CompanyId,
    agent_id: &AgentId,
) -> Outcome<Vec<MemoryPlace>> {
    let db = state.store.company(company_id)?;
    let agent = db.get_agent(agent_id)?;
    Ok(MemoryScope::readable(&db, &agent)?
        .iter()
        .map(|scope| match scope {
            MemoryScope::Company => MemoryPlace::Company,
            MemoryScope::Agent(_) => MemoryPlace::Mine,
        })
        .collect())
}
