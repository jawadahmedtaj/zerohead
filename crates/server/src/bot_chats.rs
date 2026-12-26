//! `bot_chats.*` (`plan/51` §4, API level 73): the list of bots, one conversation in pages, and
//! what the owner does there. The store decides, the engine announces, and this puts the answers
//! together. Every answer fits a frame of zerohead Connect.

use std::collections::HashMap;

use serde::Serialize;
use zerohead_core::rpc::Empty;
use zerohead_core::{
    Attachment, BotChatParams, BotChatResult, BotChatsArchiveParams, BotChatsArchiveResult,
    BotChatsArchivedParams, BotChatsArchivedResult, BotChatsAskSummaryParams, BotChatsBringParams,
    BotChatsBringResult, BotChatsContentParams, BotChatsContentResult,
    BotChatsContinueAsWorkParams, BotChatsCreateThreadParams, BotChatsEntriesParams,
    BotChatsListParams, BotChatsListResult, BotChatsLookingParams, BotChatsOpenParams,
    BotChatsOpenResult, BotChatsReadParams, BotChatsReadResult, BotChatsRenameParams,
    BotChatsResultsParams, BotChatsResultsResult, BotChatsRetryParams, BotChatsRetryWorkParams,
    BotChatsSearchParams, BotChatsSearchResult, BotChatsSendParams, BotChatsSendResult,
    BotChatsSetModelParams, BotChatsSetStartParams, BotChatsSettingsParams, BotChatsStarParams,
    BotChatsStarResult, BotChatsStartFreshParams, BotChatsStartFreshResult, BotChatsStopResult,
    BotChatsTakeBackParams, BotChatsTakeBackResult, BotChatsWorkParams, BotConversation, BotDoing,
    BotEntriesPage, BotEntry, BotFacts, BotResult, BotRow, BotSearchHit, BotSourceChat, BotStart,
    BotState, BotThread, BotWait, BotWork, CHAT_ANSWER_BYTES, CHAT_PAGE_ENTRIES,
    CHAT_PAGE_MAX_ENTRIES, ChatClosed, CompanyId, ContextSource, DeviceId, Event, InboxItem,
    MAX_VOICE_WORDS, RpcError, RunStatus, SlashSurface, SummaryKind, TaskComment, TaskId,
    TaskStatus, ThreadFacts, ThreadFrom, ThreadState, ThreadsReturn, now_ms,
};
use zerohead_engine::agent_config::mask_approval;
use zerohead_store::{
    AskView, BotChatHit, BotPatch, BotView, ChatCursor, ChatSearch, ChatSend, ChatView, CompanyDb,
    EntryView, NewThread, SentToChat, StoredAttachment, ThreadStart, TitleSource, WorkEnd,
    WorkView,
};

use crate::AppState;
use crate::attachments::{StagedUploads, hydrate_attachment, stored_path};
use crate::rpc::{CommentSlash, Outcome, resolve_comment_slash};

/// Room for the envelope and for what is not counted entry by entry.
const ROOM: usize = 16 * 1024;
const BUDGET: usize = CHAT_ANSWER_BYTES - ROOM;
/// How much of an open question a conversation carries. The Inbox has all of it.
const ASK_CHARS: usize = 2_000;
const ASKS: usize = 50;
/// How many threads of each bot stay when a list is too long, step by step.
const FEWER_THREADS: [usize; 6] = [200, 50, 20, 10, 5, 0];
const MAX_OWNER_PER_HOUR: i64 = 600;
const SEARCH_LIMIT: u32 = 30;
const RESULTS_LIMIT: u32 = 50;
const MAX_LIMIT: u32 = 100;

fn size(value: &impl Serialize) -> usize {
    serde_json::to_vec(value).map_or(usize::MAX, |bytes| bytes.len())
}

/// Until chats are on in a company nothing here can be used. Its other screens work as before.
pub(crate) fn ready(
    state: &AppState,
    company_id: &CompanyId,
) -> Outcome<std::sync::Arc<CompanyDb>> {
    let db = state.store.company(company_id)?;
    if !db.bot_chats_on()? {
        return Err(RpcError::conflict(
            "Chats could not be prepared for this company. zerohead tries again when it starts.",
        )
        .into());
    }
    Ok(db)
}

pub(crate) fn wait_of(
    state: &AppState,
    company: &CompanyId,
    place: Option<&TaskId>,
) -> Option<BotWait> {
    let place = place?;
    // Not being able to tell is an answer of its own. It must not look like nothing waits.
    state
        .engine
        .chat_wait(company, place)
        .unwrap_or_else(|error| {
            tracing::warn!(task = %place, %error, "could not tell why something waits");
            Some(BotWait::Unknown)
        })
}

/// How work ended, as the end of a run. Work that never ran has no run to say it.
fn as_run(ended: WorkEnd) -> RunStatus {
    match ended {
        WorkEnd::Done => RunStatus::Succeeded,
        WorkEnd::Failed => RunStatus::Failed,
        WorkEnd::Stopped => RunStatus::Cancelled,
    }
}

/// One line of a card about work. `thread` is the thread it has, as it is now.
fn work_row(
    state: &AppState,
    db: &CompanyDb,
    company: &CompanyId,
    line: WorkView,
    thread: Option<ChatView>,
) -> BotWork {
    let last = match line.ended {
        Some(ended) => Some(as_run(ended)),
        None => line.last.as_ref().map(|(_, status)| *status),
    };
    let (work_state, wait, run_id, cost_e7, unpriced) = match &thread {
        Some(thread) => {
            let wait = wait_of(state, company, thread.waits_in.as_ref());
            (
                state_of(thread, wait.as_ref()),
                wait,
                thread.running.first().cloned(),
                thread.cost_e7,
                thread.unpriced,
            )
        }
        None => {
            let place = line.task.as_ref().filter(|_| line.waits).map(|t| &t.id);
            let wait = wait_of(state, company, place);
            let facts = ThreadFacts {
                asks: line.asks,
                running: line.running.is_some(),
                waits: line.waits,
                wait: wait.as_ref(),
                last,
                written: true,
            };
            let now = ThreadState::of(facts);
            (now, wait, line.running, line.cost_e7, line.unpriced)
        }
    };
    let failed = line
        .last
        .filter(|_| work_state == ThreadState::Failed)
        .and_then(|(run, _)| db.chat_run_view(&run).ok());
    BotWork {
        id: line.id,
        task: line.task,
        archived: thread
            .as_ref()
            .is_some_and(|thread| thread.chat.archived_at.is_some()),
        thread: thread.map(|thread| BotSourceChat {
            task_id: thread.chat.task_id,
            number: thread.number,
            title: thread.title,
            is_main: false,
        }),
        state: work_state,
        step: run_id
            .as_ref()
            .and_then(|run| state.engine.step_of_run(run)),
        run_id,
        wait,
        held: line.held,
        answer: line.answer,
        can_retry: line.can_retry,
        failed,
        cost_e7,
        unpriced,
    }
}

fn state_of(view: &ChatView, wait: Option<&BotWait>) -> ThreadState {
    let work_end = view.work.as_ref().and_then(|work| work.ended).map(as_run);
    ThreadState::of(ThreadFacts {
        asks: !view.asks.is_empty(),
        running: !view.running.is_empty(),
        waits: view.waits_in.is_some(),
        wait,
        last: view.last.or(work_end),
        written: view.written,
    })
}

fn thread_row(state: &AppState, db: &CompanyDb, company: &CompanyId, view: ChatView) -> BotThread {
    let wait = wait_of(state, company, view.waits_in.as_ref());
    let work = view.work.clone();
    let work = work.map(|work| Box::new(work_row(state, db, company, work, None)));
    BotThread {
        state: state_of(&view, wait.as_ref()),
        wait,
        run_id: view.running.first().cloned(),
        by_bot: view.chat.started_by_run_id.is_some(),
        task_id: view.chat.task_id,
        number: view.number,
        title: view.title,
        title_source: view.chat.title_source,
        last_at: view.last_at,
        unread: view.unread,
        generation: view.chat.generation,
        last_seq: view.chat.last_seq,
        last_read_seq: view.chat.last_read_seq,
        cost_e7: view.cost_e7,
        unpriced: view.unpriced,
        brought: view.brought,
        work,
    }
}

fn bot_row(
    state: &AppState,
    db: &CompanyDb,
    company: &CompanyId,
    fault: bool,
    view: BotView,
) -> BotRow {
    let wait = wait_of(state, company, view.waits_in.as_ref());
    let facts = BotFacts {
        archived: view.closed == Some(ChatClosed::Archived),
        asks: !view.asks.is_empty() || view.file_change,
        running: view.running.is_some(),
        paused: view.agent.status == zerohead_core::AgentStatus::Paused,
        held: view.agent.budget_blocked || fault || wait.as_ref().is_some_and(BotWait::holds),
    };
    let bot_state = BotState::of(facts);
    let ask = view.asks.into_iter().next().map(|item| BotDoing::Ask {
        kind: item.kind,
        item_id: item.id,
        title: item.title,
        task_id: item.task_id,
    });
    let doing = match bot_state {
        BotState::Archived => None,
        BotState::Needs => ask,
        BotState::Working => view.running.map(|doing| with_step(state, doing)),
        _ => wait.map(|wait| BotDoing::Waits { wait }),
    };
    let main = view.main;
    BotRow {
        agent_id: view.agent.id,
        name: view.agent.name,
        title: view.agent.title,
        adapter: view.agent.adapter,
        state: bot_state,
        doing,
        task_id: main.as_ref().map(|main| main.chat.task_id.clone()),
        last_at: main
            .as_ref()
            .filter(|main| main.chat.last_seq > 0)
            .map(|main| main.last_at),
        unread: main.as_ref().map_or(0, |main| main.unread),
        generation: main.as_ref().map_or(1, |main| main.chat.generation),
        last_seq: main.as_ref().map_or(0, |main| main.chat.last_seq),
        last_read_seq: main.as_ref().map_or(0, |main| main.chat.last_read_seq),
        preview: main.and_then(|main| main.preview),
        pinned: view.bot.pinned,
        muted: view.bot.muted,
        lead: view.bot.lead,
        threads_return: view.bot.threads_return,
        owner_per_hour: view.bot.owner_per_hour,
        look: view.bot.look,
        voice: (!view.bot.voice.is_empty()).then_some(view.bot.voice),
        closed: view.closed,
        threads: view
            .threads
            .into_iter()
            .map(|thread| thread_row(state, db, company, thread))
            .collect(),
        more_threads: 0,
        archived_threads: view.archived_threads,
    }
}

/// What a run does at this moment, which only the engine knows.
fn with_step(state: &AppState, mut doing: BotDoing) -> BotDoing {
    if let BotDoing::Run {
        run_id,
        step,
        asking,
        ..
    } = &mut doing
        && let Some((now, asks)) = state.engine.doing_of_run(run_id)
    {
        (*step, *asking) = (Some(now), asks);
    }
    doing
}

fn rows(
    state: &AppState,
    db: &CompanyDb,
    company: &CompanyId,
    only: Option<&[zerohead_core::AgentId]>,
) -> Outcome<Vec<BotRow>> {
    let fault = state.engine.spend_fault(company)?.is_some();
    Ok(db
        .bot_views(only)?
        .into_iter()
        .map(|view| bot_row(state, db, company, fault, view))
        .collect())
}

fn row(
    state: &AppState,
    db: &CompanyDb,
    company: &CompanyId,
    agent: &zerohead_core::AgentId,
) -> Outcome<BotRow> {
    let mut rows = rows(state, db, company, Some(std::slice::from_ref(agent)))?;
    fit_rows(&mut rows, BUDGET / 2);
    rows.pop()
        .ok_or_else(|| RpcError::not_found(format!("bot {agent} not found")).into())
}

/// Leaves out old, finished and read threads until the list fits, and says how many.
fn fit_rows(rows: &mut [BotRow], budget: usize) {
    for keep in FEWER_THREADS {
        if rows.iter().map(size).sum::<usize>() <= budget {
            return;
        }
        for row in rows.iter_mut() {
            let mut place = 0;
            let before = row.threads.len();
            row.threads.retain(|thread| {
                place += 1;
                let over = matches!(
                    thread.state,
                    ThreadState::Done | ThreadState::Stopped | ThreadState::NotSent
                );
                place <= keep || !over || thread.unread > 0
            });
            row.more_threads += i64::try_from(before - row.threads.len()).unwrap_or(0);
        }
    }
}

pub(crate) fn list(state: &AppState, p: BotChatsListParams) -> Outcome<BotChatsListResult> {
    let db = state.store.company(&p.company_id)?;
    let revision = state.engine.chat_revision();
    if !db.bot_chats_on()? {
        return Ok(BotChatsListResult {
            ready: false,
            bots: Vec::new(),
            revision,
        });
    }
    let mut bots = rows(state, &db, &p.company_id, p.agent_ids.as_deref())?;
    fit_rows(&mut bots, BUDGET);
    Ok(BotChatsListResult {
        ready: true,
        bots,
        revision,
    })
}

fn clip(text: &mut String, max: usize) {
    if let Some((at, _)) = text.char_indices().nth(max) {
        text.truncate(at);
        text.push('…');
    }
}

fn asks_of(asks: Vec<InboxItem>) -> Vec<InboxItem> {
    asks.into_iter()
        .take(ASKS)
        .map(|mut item| {
            clip(&mut item.body, ASK_CHARS);
            item
        })
        .collect()
}

fn conversation(
    state: &AppState,
    db: &CompanyDb,
    company: &CompanyId,
    chat: &TaskId,
) -> Outcome<BotConversation> {
    let view = db.chat_view(chat)?;
    let wait = wait_of(state, company, view.waits_in.as_ref());
    let chat = &view.chat;
    let closed = db.chat_closed(&chat.agent_id)?;
    let start = if chat.is_main {
        None
    } else {
        Some(BotStart {
            source: chat.context_source,
            text: chat
                .context_text
                .clone()
                .filter(|_| chat.context_source != ContextSource::None),
            source_task_id: chat.source.as_ref().map(|place| place.chat.clone()),
            through_seq: chat.source.as_ref().map(|place| place.through_seq),
            up_to: match &chat.source {
                Some(place) => db.entry_time(&place.chat, place.through_seq)?,
                None => None,
            },
            summary: db.chat_summary_view(&chat.task_id, SummaryKind::Start)?,
            can_return: db.start_can_return(chat)?,
        })
    };
    Ok(BotConversation {
        adapter_override: chat.adapter_override,
        answer_only: chat.answer_only,
        state: state_of(&view, wait.as_ref()),
        wait,
        reply: match &view.reply {
            Some(run) => Some(db.chat_run_view(run)?),
            None => None,
        },
        retry_seq: if closed.is_none() && chat.archived_at.is_none() {
            db.retry_seq(&chat.task_id)?
        } else {
            None
        },
        summary: db.chat_summary_view(&chat.task_id, SummaryKind::Older)?,
        returns_by_itself: view.work.is_some()
            && db.bot(&chat.agent_id)?.threads_return == ThreadsReturn::Always,
        work: view
            .work
            .clone()
            .map(|work| Box::new(work_row(state, db, company, work, None))),
        start,
        closed,
        model: state.engine.chat_model(company, &chat.task_id)?,
        task_id: chat.task_id.clone(),
        agent_id: chat.agent_id.clone(),
        number: view.number,
        title: view.title.clone(),
        title_source: chat.title_source,
        is_main: chat.is_main,
        main_task_id: chat.main_task_id.clone(),
        by_bot: chat.started_by_run_id.is_some(),
        archived_at: chat.archived_at,
        generation: chat.generation,
        last_seq: chat.last_seq,
        last_read_seq: chat.last_read_seq,
        unread: view.unread,
        asks: asks_of(view.asks),
    })
}

fn result(
    state: &AppState,
    db: &CompanyDb,
    company: &CompanyId,
    chat: &TaskId,
) -> Outcome<BotChatResult> {
    Ok(BotChatResult {
        chat: conversation(state, db, company, chat)?,
    })
}

/// Only an app on the computer itself is told where a file is.
pub(crate) fn file(
    state: &AppState,
    company: &CompanyId,
    stored: StoredAttachment,
    remote: bool,
) -> Attachment {
    hydrate_attachment(
        stored,
        &state.store.company_attachments_dir(company),
        !remote,
    )
}

fn entry(
    state: &AppState,
    db: &CompanyDb,
    company: &CompanyId,
    view: EntryView,
    remote: bool,
) -> BotEntry {
    let mut entry = view.entry;
    entry.work = view
        .work
        .into_iter()
        .map(|(line, thread)| {
            // In the thread itself the card is about the task it was started for.
            let thread = thread.filter(|thread| thread.chat.task_id != entry.task_id);
            work_row(state, db, company, line, thread)
        })
        .collect();
    entry.handoff = entry.handoff.map(|ask| {
        let waits = view.asked_waits;
        Box::new(crate::handoffs::asked(
            state,
            company,
            AskView { ask: *ask, waits },
        ))
    });
    entry.approval = entry
        .approval
        .map(|approval| Box::new(mask_approval(*approval)));
    entry.attachments = view
        .files
        .into_iter()
        .map(|stored| file(state, company, stored, remote))
        .collect();
    // One request alone could fill the answer. The app asks for it by its ID.
    if size(&entry) > BUDGET / 4 {
        entry.approval = None;
    }
    if size(&entry) > BUDGET / 2 {
        entry.attachments.clear();
    }
    if size(&entry) > BUDGET / 2 {
        entry.card = None;
    }
    entry
}

pub(crate) fn open(state: &AppState, p: BotChatsOpenParams) -> Outcome<BotChatsOpenResult> {
    let db = ready(state, &p.company_id)?;
    let chat = match db.main_chat(&p.agent_id)? {
        Some(chat) => chat,
        None => {
            let chat = db.open_main_chat(&p.agent_id)?;
            state.engine.announce_chat(&p.company_id, &chat);
            chat
        }
    };
    Ok(BotChatsOpenResult {
        bot: row(state, &db, &p.company_id, &p.agent_id)?,
        chat: conversation(state, &db, &p.company_id, &chat.task_id)?,
    })
}

pub(crate) fn archived_threads(
    state: &AppState,
    p: BotChatsArchivedParams,
) -> Outcome<BotChatsArchivedResult> {
    let db = ready(state, &p.company_id)?;
    db.get_agent(&p.agent_id)?;
    let mut threads: Vec<BotThread> = db
        .archived_chat_views(&p.agent_id)?
        .into_iter()
        .map(|view| thread_row(state, &db, &p.company_id, view))
        .collect();
    let mut left = BUDGET;
    threads.retain(|thread| {
        let fits = size(thread) < left;
        left = if fits { left - size(thread) - 1 } else { 0 };
        fits
    });
    Ok(BotChatsArchivedResult { threads })
}

pub(crate) fn entries(
    state: &AppState,
    p: BotChatsEntriesParams,
    remote: bool,
) -> Outcome<BotEntriesPage> {
    let db = ready(state, &p.company_id)?;
    let cursor = match (p.before_seq, p.after_seq, p.around_seq) {
        (None, None, None) => ChatCursor::Newest,
        (Some(seq), None, None) => ChatCursor::Before(seq),
        (None, Some(seq), None) => ChatCursor::After(seq),
        (None, None, Some(seq)) => ChatCursor::Around(seq),
        _ => return Err(RpcError::invalid("Give one place at most.").into()),
    };
    let limit = p
        .limit
        .unwrap_or(CHAT_PAGE_ENTRIES)
        .clamp(1, CHAT_PAGE_MAX_ENTRIES);
    let revision = state.engine.chat_revision();
    let page = db.chat_entries(&p.task_id, cursor, limit as usize)?;
    let chat = conversation(state, &db, &p.company_id, &p.task_id)?;
    let mut entries: std::collections::VecDeque<(usize, BotEntry)> = db
        .entry_views(&page.chat, page.entries)?
        .into_iter()
        .map(|view| {
            let entry = entry(state, &db, &p.company_id, view, remote);
            (size(&entry) + 1, entry)
        })
        .collect();
    // What does not fit goes from the far end, so the page still touches the place asked for.
    let (mut has_before, mut has_after) = (page.has_before, page.has_after);
    let mut total = size(&chat) + entries.iter().map(|(size, _)| size).sum::<usize>();
    while total > BUDGET && entries.len() > 1 {
        let from_the_end = match cursor {
            ChatCursor::After(_) => true,
            ChatCursor::Around(seq) => {
                let first = entries.front().map_or(seq, |(_, entry)| entry.seq);
                let last = entries.back().map_or(seq, |(_, entry)| entry.seq);
                last - seq >= seq - first
            }
            _ => false,
        };
        let gone = if from_the_end {
            has_after = true;
            entries.pop_back()
        } else {
            has_before = true;
            entries.pop_front()
        };
        total -= gone.map_or(0, |(size, _)| size);
    }
    Ok(BotEntriesPage {
        chat,
        entries: entries.into_iter().map(|(_, entry)| entry).collect(),
        has_before,
        has_after,
        revision,
    })
}

pub(crate) fn content(
    state: &AppState,
    p: BotChatsContentParams,
) -> Outcome<BotChatsContentResult> {
    let text = ready(state, &p.company_id)?.entry_words(&p.task_id, p.seq)?;
    let from = usize::try_from(p.offset.unwrap_or(0)).unwrap_or(usize::MAX);
    if from > text.len() || !text.is_char_boundary(from) {
        return Err(RpcError::invalid("There is nothing at this offset.").into());
    }
    // JSON writes a control character as six, so what fits is counted as it is sent.
    let mut sent = 0;
    let mut end = text.len();
    for (at, char) in text[from..].char_indices() {
        sent += match char {
            '"' | '\\' | '\n' | '\r' | '\t' => 2,
            char if char.is_control() => 6,
            char => char.len_utf8(),
        };
        if sent > BUDGET {
            end = from + at;
            break;
        }
    }
    Ok(BotChatsContentResult {
        text: text[from..end].to_owned(),
        next_offset: (end < text.len()).then_some(end as u64),
    })
}

/// Reads a cursor that only this file writes.
fn cursor<T>(text: Option<&str>, read: impl Fn(&str) -> Option<T>) -> Outcome<Option<T>> {
    match text {
        None => Ok(None),
        Some(text) => match read(text) {
            Some(cursor) => Ok(Some(cursor)),
            None => Err(RpcError::invalid("This is not the next page of a list.").into()),
        },
    }
}

pub(crate) fn search(state: &AppState, p: BotChatsSearchParams) -> Outcome<BotChatsSearchResult> {
    let db = ready(state, &p.company_id)?;
    if p.query.chars().count() > 200 {
        return Err(RpcError::invalid("Search for at most 200 characters.").into());
    }
    let before = cursor(p.cursor.as_deref(), |text| {
        let mut parts = text.splitn(3, ':');
        Some(BotChatHit {
            created_at: parts.next()?.parse().ok()?,
            seq: parts.next()?.parse().ok()?,
            chat: parts.next()?.into(),
            agent_id: "".into(),
            kind: zerohead_core::BotEntryKind::Owner,
            archived: false,
            snippet: String::new(),
        })
    })?;
    let limit = p.limit.unwrap_or(SEARCH_LIMIT).clamp(1, MAX_LIMIT) as usize;
    let found = db.search_chats(
        ChatSearch::Owner(p.agent_id.as_ref()),
        &p.query,
        before.as_ref(),
        limit,
    )?;
    let next = (found.len() == limit)
        .then(|| found.last())
        .flatten()
        .map(|hit| format!("{}:{}:{}", hit.created_at, hit.seq, hit.chat));
    let mut hits = Vec::with_capacity(found.len());
    for hit in found {
        let chat = db.bot_chat(&hit.chat)?;
        hits.push(BotSearchHit {
            bot: db.get_agent(&hit.agent_id)?.name,
            thread: if chat.is_main {
                None
            } else {
                Some(db.get_task(&hit.chat)?.title)
            },
            agent_id: hit.agent_id,
            task_id: hit.chat,
            archived: hit.archived,
            seq: hit.seq,
            kind: hit.kind,
            at: hit.created_at,
            text: hit.snippet,
        });
    }
    Ok(BotChatsSearchResult { hits, next })
}

pub(crate) fn results(
    state: &AppState,
    p: BotChatsResultsParams,
    remote: bool,
) -> Outcome<BotChatsResultsResult> {
    let db = ready(state, &p.company_id)?;
    db.get_agent(&p.agent_id)?;
    let after = cursor(p.cursor.as_deref(), |text| {
        let (at, key) = text.split_once('|')?;
        Some((at.parse().ok()?, key.to_owned()))
    })?;
    let limit = p.limit.unwrap_or(RESULTS_LIMIT).clamp(1, MAX_LIMIT) as usize;
    let found = db.bot_results(
        &p.agent_id,
        after.as_ref().map(|(at, key)| (*at, key.as_str())),
        limit,
    )?;
    let next = (found.len() == limit)
        .then(|| found.last())
        .flatten()
        .map(|(key, item, _)| format!("{}|{key}", item.at));
    Ok(BotChatsResultsResult {
        items: found
            .into_iter()
            .map(|(_, mut item, stored)| {
                item.attachment = stored.map(|stored| file(state, &p.company_id, stored, remote));
                item
            })
            .collect(),
        next,
    })
}

/// A message of the owner on its way into a chat, whichever method it came with.
pub(crate) struct Said<'a> {
    pub company_id: &'a CompanyId,
    pub chat: &'a TaskId,
    /// Of the screen it was written on. Without one: of the chat as it is now.
    pub generation: Option<i64>,
    pub key: &'a str,
    pub body: &'a str,
    pub reply_to_seq: Option<i64>,
    pub uploads: Vec<String>,
    pub remote: bool,
}

/// Writes a message or does what its `/` command says. The key is checked before either has an
/// effect, so a repeated message does nothing twice.
pub(crate) fn say(state: &AppState, said: Said<'_>) -> Outcome<SentToChat> {
    let db = ready(state, said.company_id)?;
    let chat = db.bot_chat(said.chat)?;
    let mut send = ChatSend {
        chat: said.chat,
        generation: said.generation.unwrap_or(chat.generation),
        key: said.key,
        body: said.body,
        reply_to_seq: said.reply_to_seq,
        invocation: None,
        upload_ids: &said.uploads,
        uploads: &[],
    };
    if db.check_send(&send)?.is_some() {
        // Only the place of what is there already. Nothing is written.
        return Ok(state.engine.send_to_chat(said.company_id, &send)?);
    }
    let company = said.company_id;
    if let Some(command) = crate::slash::chat_command(said.body) {
        if !said.uploads.is_empty() {
            return Err(
                RpcError::invalid("A command does not take files. Send them apart.").into(),
            );
        }
        return Ok(match command {
            crate::slash::ChatCommand::Clear => {
                return Err(RpcError::conflict(crate::slash::clear_notice(&db, said.chat)?).into());
            }
            crate::slash::ChatCommand::New => state.engine.send_start_fresh(company, &send)?,
            crate::slash::ChatCommand::Compact => state.engine.send_compact(company, &send)?,
            crate::slash::ChatCommand::Stop => {
                let notice = stopped_words(state.engine.stop_chat(company, said.chat)?);
                state.engine.answer_chat_command(company, &send, &notice)?
            }
        });
    }
    if !said.uploads.is_empty()
        && said.body.trim_start().starts_with('/')
        && crate::slash::is_control(said.body)
    {
        return Err(RpcError::invalid("Send files separately from commands.").into());
    }
    let invocation = match resolve_comment_slash(
        state,
        SlashSurface::Assistants,
        company,
        Some(said.chat),
        None,
        said.body,
        said.remote,
    )? {
        CommentSlash::Send(found) => found,
        CommentSlash::ControlNotice { notice } => {
            if !said.uploads.is_empty() {
                return Err(
                    RpcError::invalid("A command does not take files. Send them apart.").into(),
                );
            }
            return Ok(state.engine.answer_chat_command(company, &send, &notice)?);
        }
    };
    send.invocation = invocation.as_ref();
    let preview = state.uploads.chat_draft_files(company, &said.uploads)?;
    send.uploads = &preview;
    state.engine.check_chat_message(company, &db, &send)?;
    let staged = StagedUploads::prepare(state, company, Some(said.uploads.clone()))?;
    send.uploads = &staged.uploads;
    let sent = state.engine.send_to_chat(company, &send)?;
    // Another request with the same key was first. Its files are there, and these go.
    if !sent.duplicate {
        staged.commit();
    }
    Ok(sent)
}

fn stopped_words(stopped: usize) -> String {
    match stopped {
        0 => "Nothing was going.".into(),
        1 => "Stopped.".into(),
        more => format!("Stopped {more} runs."),
    }
}

/// The comment an older app gets for its message. A command that leaves only a line, such as
/// `/new`, is told in words that are not stored.
pub(crate) fn comment_of(sent: SentToChat, chat: &TaskId) -> TaskComment {
    sent.comment.unwrap_or_else(|| TaskComment {
        id: zerohead_core::CommentId::new(),
        task_id: chat.clone(),
        author: zerohead_core::Actor::System,
        body: "This chat started fresh.".into(),
        invocation: None,
        created_at: zerohead_core::now_ms(),
    })
}

fn one_entry(
    state: &AppState,
    db: &CompanyDb,
    company: &CompanyId,
    chat: &TaskId,
    seq: i64,
    remote: bool,
) -> Outcome<BotEntry> {
    let page = db.chat_entries(chat, ChatCursor::After(seq - 1), 1)?;
    db.entry_views(&page.chat, page.entries)?
        .pop()
        .map(|view| entry(state, db, company, view, remote))
        .ok_or_else(|| RpcError::not_found(format!("message {seq} not found")).into())
}

pub(crate) fn send(
    state: &AppState,
    p: BotChatsSendParams,
    remote: bool,
) -> Outcome<BotChatsSendResult> {
    let sent = say(
        state,
        Said {
            company_id: &p.company_id,
            chat: &p.task_id,
            generation: Some(p.generation),
            key: &p.key,
            body: &p.body,
            reply_to_seq: p.reply_to_seq,
            uploads: p.staged_upload_ids.unwrap_or_default(),
            remote,
        },
    )?;
    let db = ready(state, &p.company_id)?;
    Ok(BotChatsSendResult {
        entry: one_entry(state, &db, &p.company_id, &p.task_id, sent.seq, remote)?,
        duplicate: sent.duplicate,
        chat: conversation(state, &db, &p.company_id, &p.task_id)?,
    })
}

pub(crate) fn take_back(
    state: &AppState,
    p: BotChatsTakeBackParams,
) -> Outcome<BotChatsTakeBackResult> {
    let db = ready(state, &p.company_id)?;
    let (body, files) = db.take_back(&p.task_id, p.seq)?;
    let dir = state.store.company_attachments_dir(&p.company_id);
    for stored in files {
        if let Some(name) = &stored.file_name
            && let Some(path) = stored_path(&dir, stored.attachment.kind, name)
            && let Err(error) = std::fs::remove_file(&path)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!(attachment = %stored.attachment.id, %error, "could not remove a file");
        }
        state.engine.publish(
            &p.company_id,
            Event::AttachmentDeleted {
                attachment_id: stored.attachment.id,
                task_id: p.task_id.clone(),
            },
        );
    }
    state.engine.publish(
        &p.company_id,
        Event::TaskUpdated {
            task: db.get_task(&p.task_id)?,
        },
    );
    Ok(BotChatsTakeBackResult {
        body,
        chat: conversation(state, &db, &p.company_id, &p.task_id)?,
    })
}

pub(crate) fn read(state: &AppState, p: BotChatsReadParams) -> Outcome<BotChatsReadResult> {
    let db = ready(state, &p.company_id)?;
    let before = db.bot_chat(&p.task_id)?;
    let last_read_seq = db.read_chat(&p.task_id, p.through_seq)?;
    if last_read_seq != before.last_read_seq {
        // The failed replies he just read here need him no more, and only these.
        for run in db.failed_replies_between(&p.task_id, before.last_read_seq, last_read_seq)? {
            let (run, changed) = db.mark_run_seen(&run)?;
            if changed {
                state
                    .engine
                    .publish(&p.company_id, Event::RunUpdated { run });
            }
        }
        state
            .engine
            .announce_chat(&p.company_id, &db.bot_chat(&p.task_id)?);
    }
    Ok(BotChatsReadResult {
        last_read_seq,
        unread: db.chat_view(&p.task_id)?.unread,
    })
}

pub(crate) fn star(state: &AppState, p: BotChatsStarParams) -> Outcome<BotChatsStarResult> {
    let db = ready(state, &p.company_id)?;
    db.star_entry(&p.task_id, p.seq, p.starred)?;
    state
        .engine
        .announce_chat(&p.company_id, &db.bot_chat(&p.task_id)?);
    Ok(BotChatsStarResult { starred: p.starred })
}

pub(crate) fn settings(state: &AppState, p: BotChatsSettingsParams) -> Outcome<BotResult> {
    let db = ready(state, &p.company_id)?;
    if p.owner_per_hour
        .is_some_and(|limit| !(0..=MAX_OWNER_PER_HOUR).contains(&limit))
    {
        return Err(RpcError::invalid(format!(
            "A bot answers 0 to {MAX_OWNER_PER_HOUR} of your messages an hour."
        ))
        .into());
    }
    if p.voice
        .as_ref()
        .is_some_and(|voice| voice.words.chars().count() > MAX_VOICE_WORDS)
    {
        return Err(RpcError::invalid(format!(
            "Say how it should talk in at most {MAX_VOICE_WORDS} characters."
        ))
        .into());
    }
    let lead = if p.lead == Some(true) {
        db.lead_bot()?.filter(|lead| *lead != p.agent_id)
    } else {
        None
    };
    db.update_bot(
        &p.agent_id,
        &BotPatch {
            pinned: p.pinned,
            muted: p.muted,
            lead: p.lead,
            threads_return: p.threads_return,
            owner_per_hour: p.owner_per_hour,
            look: p.look,
            voice: p.voice,
        },
    )?;
    for agent in lead.iter().chain([&p.agent_id]) {
        state.engine.announce_bot(&p.company_id, agent);
    }
    Ok(BotResult {
        bot: row(state, &db, &p.company_id, &p.agent_id)?,
    })
}

pub(crate) fn stop(state: &AppState, p: BotChatParams) -> Outcome<BotChatsStopResult> {
    let db = ready(state, &p.company_id)?;
    let stopped = state.engine.stop_chat(&p.company_id, &p.task_id)?;
    Ok(BotChatsStopResult {
        stopped: i64::try_from(stopped).unwrap_or(i64::MAX),
        chat: conversation(state, &db, &p.company_id, &p.task_id)?,
    })
}

pub(crate) fn retry(state: &AppState, p: BotChatsRetryParams) -> Outcome<BotChatResult> {
    let db = ready(state, &p.company_id)?;
    state
        .engine
        .retry_reply(&p.company_id, &p.task_id, p.seq, &p.key)?;
    result(state, &db, &p.company_id, &p.task_id)
}

pub(crate) fn start_fresh(
    state: &AppState,
    p: BotChatsStartFreshParams,
) -> Outcome<BotChatsStartFreshResult> {
    let db = ready(state, &p.company_id)?;
    let seq = state
        .engine
        .start_chat_fresh(&p.company_id, &p.task_id, p.generation, &p.key)?;
    Ok(BotChatsStartFreshResult {
        seq,
        chat: conversation(state, &db, &p.company_id, &p.task_id)?,
    })
}

pub(crate) fn create_thread(
    state: &AppState,
    p: BotChatsCreateThreadParams,
) -> Outcome<BotChatResult> {
    let db = ready(state, &p.company_id)?;
    let title = p.title.as_deref().map(str::trim);
    if title.is_some_and(|title| title.chars().count() > zerohead_core::THREAD_TITLE_CHARS) {
        return Err(RpcError::invalid(format!(
            "A name has 1 to {} characters.",
            zerohead_core::THREAD_TITLE_CHARS
        ))
        .into());
    }
    if db.chat_closed(&p.agent_id)? == Some(ChatClosed::Sandbox) {
        return Err(RpcError::conflict(
            "This bot can only work in a sandbox, and a chat has none.",
        )
        .into());
    }
    let old;
    let thread = db.make_thread(&NewThread {
        agent_id: &p.agent_id,
        title,
        start: match p.from.unwrap_or_default() {
            ThreadFrom::Now => ThreadStart::Summary { through_seq: None },
            ThreadFrom::Entry { seq } => ThreadStart::Summary {
                through_seq: Some(seq),
            },
            ThreadFrom::OldChat { ref chat_id } => {
                let (summary, messages) = state.store.thread_reference(&p.company_id, chat_id)?;
                let words = zerohead_engine::chat_stream::assemble_transcript_with_summary(
                    summary.as_deref(),
                    &messages,
                    "",
                    zerohead_store::WINDOW_CHARS,
                    Some(16_000),
                )
                .map_err(RpcError::invalid)?;
                old = (chat_id.to_string(), words);
                ThreadStart::Reference {
                    key: &old.0,
                    words: &old.1,
                }
            }
            ThreadFrom::Nothing => ThreadStart::Without,
        },
        key: Some(&p.key),
    })?;
    state.engine.publish(
        &p.company_id,
        Event::TaskCreated {
            task: db.get_task(&thread.task_id)?,
        },
    );
    result(state, &db, &p.company_id, &thread.task_id)
}

pub(crate) fn set_start(state: &AppState, p: BotChatsSetStartParams) -> Outcome<BotChatResult> {
    let db = ready(state, &p.company_id)?;
    state
        .engine
        .set_thread_start(&p.company_id, &p.task_id, &p.start)?;
    result(state, &db, &p.company_id, &p.task_id)
}

pub(crate) fn set_model(state: &AppState, p: BotChatsSetModelParams) -> Outcome<BotChatResult> {
    let db = ready(state, &p.company_id)?;
    if let Some(adapter) = db.bot_chat(&p.task_id)?.adapter_override {
        let config = serde_json::json!({"model":p.model,"effort":p.effort});
        crate::slash::validate_model(state, adapter, &config, "model")?;
    }
    state.engine.set_chat_model(
        &p.company_id,
        &p.task_id,
        p.model.as_deref(),
        p.effort.as_deref(),
    )?;
    result(state, &db, &p.company_id, &p.task_id)
}

pub(crate) fn ask_summary(state: &AppState, p: BotChatsAskSummaryParams) -> Outcome<BotChatResult> {
    let db = ready(state, &p.company_id)?;
    state
        .engine
        .ask_chat_summary(&p.company_id, &p.task_id, p.summary_id)?;
    result(state, &db, &p.company_id, &p.task_id)
}

pub(crate) fn rename(state: &AppState, p: BotChatsRenameParams) -> Outcome<BotChatResult> {
    let db = ready(state, &p.company_id)?;
    let task = db.rename_thread(&p.task_id, &p.title, TitleSource::Owner)?;
    state
        .engine
        .publish(&p.company_id, Event::TaskUpdated { task });
    result(state, &db, &p.company_id, &p.task_id)
}

pub(crate) fn archive(
    state: &AppState,
    p: BotChatsArchiveParams,
) -> Outcome<BotChatsArchiveResult> {
    let db = ready(state, &p.company_id)?;
    let done = state
        .engine
        .archive_thread(&p.company_id, &p.task_id, p.confirm == Some(true))?;
    Ok(BotChatsArchiveResult {
        archived: done.is_ok(),
        open: done.err(),
        chat: conversation(state, &db, &p.company_id, &p.task_id)?,
    })
}

pub(crate) fn restore(state: &AppState, p: BotChatParams) -> Outcome<BotChatResult> {
    let db = ready(state, &p.company_id)?;
    state.engine.restore_thread(&p.company_id, &p.task_id)?;
    result(state, &db, &p.company_id, &p.task_id)
}

pub(crate) fn delete(state: &AppState, p: BotChatParams) -> Outcome<Empty> {
    ready(state, &p.company_id)?;
    state.engine.delete_thread(&p.company_id, &p.task_id)?;
    Ok(Empty {})
}

pub(crate) fn bring(
    state: &AppState,
    p: BotChatsBringParams,
    remote: bool,
) -> Outcome<BotChatsBringResult> {
    let db = ready(state, &p.company_id)?;
    let to_memory = p.to_memory == Some(true);
    let (main, seq, duplicate) = db.bring_over(
        &p.task_id,
        &p.text,
        to_memory,
        p.expected_last_seq,
        p.result_id.as_deref(),
        &p.key,
    )?;
    let main = db.bot_chat(&main)?;
    if !duplicate {
        state.engine.announce_chat(&p.company_id, &main);
        state
            .engine
            .announce_chat(&p.company_id, &db.bot_chat(&p.task_id)?);
        state.engine.brought_over(&p.company_id, &db);
    }
    // It is in the chat whatever happens here. A repeated request finishes what was cut short.
    let memory_problem = to_memory
        .then(|| {
            state
                .engine
                .add_to_bot_notes(&p.company_id, &main.agent_id, &p.text)
                .err()
                .map(|error| error.to_string())
        })
        .flatten();
    Ok(BotChatsBringResult {
        entry: one_entry(state, &db, &p.company_id, &main.task_id, seq, remote)?,
        duplicate,
        in_memory: to_memory && memory_problem.is_none(),
        memory_problem,
    })
}

pub(crate) fn stop_work(state: &AppState, p: BotChatsWorkParams) -> Outcome<BotChatsStopResult> {
    let db = ready(state, &p.company_id)?;
    let (chat, stopped) = state.engine.stop_work(&p.company_id, &p.work_id)?;
    Ok(BotChatsStopResult {
        stopped: i64::try_from(stopped).unwrap_or(i64::MAX),
        chat: conversation(state, &db, &p.company_id, &chat)?,
    })
}

pub(crate) fn retry_work(state: &AppState, p: BotChatsRetryWorkParams) -> Outcome<BotChatResult> {
    let db = ready(state, &p.company_id)?;
    let chat = state.engine.retry_work(&p.company_id, &p.work_id, &p.key)?;
    result(state, &db, &p.company_id, &chat)
}

pub(crate) fn dismiss_result(state: &AppState, p: BotChatsWorkParams) -> Outcome<BotChatResult> {
    let db = ready(state, &p.company_id)?;
    let chat = state.engine.dismiss_result(&p.company_id, &p.work_id)?;
    result(state, &db, &p.company_id, &chat)
}

pub(crate) fn continue_as_work(
    state: &AppState,
    p: BotChatsContinueAsWorkParams,
) -> Outcome<BotChatResult> {
    let db = ready(state, &p.company_id)?;
    state
        .engine
        .continue_as_work(&p.company_id, &p.task_id, p.seq)?;
    result(state, &db, &p.company_id, &p.task_id)
}

/// How long a device counts as looking at a chat after it last said so.
const LOOKING_MS: i64 = 60_000;

/// Which chat each device shows, and when it last said so. It is kept in memory only.
#[derive(Default)]
pub(crate) struct Looking(HashMap<DeviceId, (CompanyId, TaskId, i64)>);

impl Looking {
    fn at(&mut self, device: &DeviceId, chat: Option<(CompanyId, TaskId)>, now: i64) {
        self.0.retain(|_, (_, _, at)| now - *at < LOOKING_MS);
        match chat {
            Some((company, chat)) => {
                self.0.insert(device.clone(), (company, chat, now));
            }
            None => {
                self.0.remove(device);
            }
        }
    }

    pub(crate) fn sees(&self, company: &CompanyId, chats: &[&TaskId], now: i64) -> bool {
        self.0.values().any(|(shown, chat, at)| {
            now - *at < LOOKING_MS && shown == company && chats.contains(&chat)
        })
    }
}

pub(crate) fn looking(
    state: &AppState,
    device: &DeviceId,
    p: BotChatsLookingParams,
) -> Outcome<Empty> {
    // A chat of another company cannot be named, so an answer says nothing about it.
    if let Some(chat) = &p.task_id {
        state.store.company(&p.company_id)?.bot_chat(chat)?;
    }
    state
        .looking
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .at(device, p.task_id.map(|chat| (p.company_id, chat)), now_ms());
    Ok(Empty {})
}

/// `assistants.update_thread` of an older app, where chats are on.
pub(crate) fn update_thread(
    state: &AppState,
    company: &CompanyId,
    thread: &TaskId,
    title: Option<&str>,
    archived: Option<bool>,
) -> Outcome<zerohead_core::Task> {
    let db = ready(state, company)?;
    let mut task = db.get_task(thread)?;
    if title.is_some() {
        task = db.update_chat_thread(thread, title, None)?.1;
        state
            .engine
            .publish(company, Event::TaskUpdated { task: task.clone() });
    }
    match archived {
        // An older app cannot be told what is open, and always could archive.
        Some(true) if !matches!(task.status, TaskStatus::Done | TaskStatus::Cancelled) => {
            if let Ok(done) = state.engine.archive_thread(company, thread, true)? {
                task = done;
            }
        }
        Some(false) => task = state.engine.restore_thread(company, thread)?,
        _ => {}
    }
    Ok(task)
}

pub(crate) fn options(
    state: &AppState,
    p: zerohead_core::BotChatsOptionsParams,
) -> Outcome<zerohead_core::BotChatsOptionsResult> {
    let db = ready(state, &p.company_id)?;
    let model_cleared = state.engine.set_chat_options(&p)?;
    Ok(zerohead_core::BotChatsOptionsResult {
        chat: conversation(state, &db, &p.company_id, &p.task_id)?,
        model_cleared,
    })
}

pub(crate) fn make_task(
    state: &AppState,
    p: zerohead_core::BotChatsMakeTaskParams,
) -> Outcome<zerohead_core::rpc::TaskResult> {
    let db = ready(state, &p.company_id)?;
    let (task, created) = db.make_chat_task(&p.task_id, p.seq, &p.key)?;
    if created {
        state
            .engine
            .publish(&p.company_id, Event::TaskCreated { task: task.clone() });
    }
    Ok(zerohead_core::rpc::TaskResult { task })
}

pub(crate) fn promote(
    state: &AppState,
    company: &CompanyId,
    key: &str,
    words: &str,
    existing: Option<&TaskId>,
) -> Outcome<BotChatResult> {
    let db = ready(state, company)?;
    if let Some(id) = existing {
        return result(state, &db, company, id);
    }
    let bot = db
        .bot_views(None)?
        .into_iter()
        .filter(|b| b.closed.is_none())
        .min_by_key(|b| {
            (
                !b.bot.lead,
                !b.bot.pinned,
                b.agent.created_at,
                b.agent.id.to_string(),
            )
        })
        .ok_or_else(|| RpcError::conflict("Choose or create a bot in Chats first."))?;
    let id = db
        .make_thread(&NewThread {
            agent_id: &bot.agent.id,
            title: Some("Operator discussion"),
            key: Some(key),
            start: ThreadStart::Reference { key, words },
        })?
        .task_id;
    state.engine.publish(
        company,
        Event::TaskCreated {
            task: db.get_task(&id)?,
        },
    );
    result(state, &db, company, &id)
}

pub(crate) fn clear(
    state: &AppState,
    p: zerohead_core::BotChatsClearParams,
) -> Outcome<BotChatResult> {
    let db = ready(state, &p.company_id)?;
    state.engine.clear_chat(&p)?;
    if !remove_chat_files(&state.store, &p.company_id)? {
        return Err(RpcError::conflict("Messages were cleared. Some files could not be removed. zerohead will try again at startup.").into());
    }
    result(state, &db, &p.company_id, &p.task_id)
}

pub(crate) fn remove_chat_files(
    store: &zerohead_store::Store,
    company: &CompanyId,
) -> zerohead_store::Result<bool> {
    let db = store.company(company)?;
    let dir = store.company_attachments_dir(company);
    let mut done = true;
    for (kind, name) in db.pending_chat_files()? {
        let path = if kind == "log" {
            (!name.is_empty()
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b)))
            .then(|| {
                store
                    .company_dir(company)
                    .join("runs")
                    .join(format!("{name}.ndjson"))
            })
        } else {
            zerohead_core::parse_enum(&kind).and_then(|k| stored_path(&dir, k, &name))
        };
        if let Some(path) = path
            && std::fs::remove_file(path)
                .err()
                .is_none_or(|e| e.kind() == std::io::ErrorKind::NotFound)
        {
            db.removed_chat_file(&kind, &name)?;
        } else {
            done = false;
        }
    }
    Ok(done)
}
