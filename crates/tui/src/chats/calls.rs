//! What Chats asks the computer, and how the answers come back. Every request carries the number
//! of the screen that asked. A switch of company or computer makes a new number, so an answer that
//! was on its way finds nobody.

use zerohead_core::rpc::{AgentResult, Empty, RunsCancelParams, TaskResult};
use zerohead_core::{
    AgentId, Approval, ApprovalId, ApprovalResult, ApprovalsGetParams,
    AssistantsPromoteToTaskParams, BotChatParams, BotChatResult, BotChatsArchiveParams,
    BotChatsArchiveResult, BotChatsArchivedParams, BotChatsArchivedResult,
    BotChatsAskSummaryParams, BotChatsBringParams, BotChatsBringResult, BotChatsContentParams,
    BotChatsContentResult, BotChatsCreateThreadParams, BotChatsEntriesParams, BotChatsListParams,
    BotChatsListResult, BotChatsOpenParams, BotChatsOpenResult, BotChatsReadParams,
    BotChatsReadResult, BotChatsRenameParams, BotChatsRetryParams, BotChatsSearchParams,
    BotChatsSearchResult, BotChatsSendParams, BotChatsSendResult, BotChatsSetModelParams,
    BotChatsSetStartParams, BotChatsSettingsParams, BotChatsStarParams, BotChatsStarResult,
    BotChatsStartFreshParams, BotChatsStartFreshResult, BotChatsStopResult, BotChatsTakeBackParams,
    BotChatsTakeBackResult, BotConversation, BotEntriesPage, BotResult, BotRow, BotThread,
    CompanyId, ErrorCode, InboxAnswerParams, InboxAnswerResult, InboxItemId, RootId, RootView,
    RootsContinueParams, RunId, StartChange, Task, TaskId, ThreadFrom,
};

use crate::TuiError;
use crate::client::RpcClient;

/// How many entries a page asks for.
const PAGE: u32 = 50;
/// How many are asked for at once to close the gap after a long time away.
const GAP_PAGE: u32 = 200;
const GAP_PAGES: usize = 5;

#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub screen: u64,
    pub company_id: CompanyId,
    pub ask: Ask,
}

/// Where a page of a conversation starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// The newest entries. With the last one that is known: also those between.
    Newest {
        known_to: Option<i64>,
    },
    /// The newest entries, in place of what is there when they do not touch.
    End,
    Before(i64),
    After(i64),
    Around(i64),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    /// These bots, or all of them.
    List(Option<Vec<AgentId>>),
    Looking {
        task: Option<TaskId>,
        live: bool,
        key: String,
    },
    Live {
        task: TaskId,
        run: RunId,
        offset: u64,
        key: String,
    },
    Archived(AgentId),
    Search {
        query: String,
        cursor: Option<String>,
    },
    /// Makes the main chat when there is none. It starts nothing.
    Open(AgentId),
    Page {
        task: TaskId,
        place: Place,
    },
    /// All words of one entry, and what they are for.
    Whole {
        task: TaskId,
        seq: i64,
        why: WhyWhole,
    },
    /// The last finished reply of a thread, for the bring-over form.
    LastReply {
        task: TaskId,
    },
    /// An approval that is too long for a page.
    Approval(ApprovalId),
    Read {
        task: TaskId,
        through: i64,
    },
    Send(BotChatsSendParams),
    Options(zerohead_core::BotChatsOptionsParams),
    Clear {
        task: TaskId,
        generation: i64,
    },
    FromMessage {
        task: TaskId,
        seq: i64,
        key: String,
    },
    OldChats(AgentId),
    TakeBack {
        task: TaskId,
        seq: i64,
    },
    /// Everything about what one bot asked another. `stop`: for the question before Stop.
    Handoff {
        id: String,
        stop: bool,
    },
    /// The work one bot asked another for, and what it asked others for in turn.
    StopAsk(String),
    /// The question of a bot that was asked, with its choices.
    Need {
        item: InboxItemId,
        bot: AgentId,
    },
    /// Everything the conversation started.
    Stop(TaskId),
    StopWork(String),
    RetryWork {
        work: String,
        key: String,
    },
    Dismiss(String),
    AsWork {
        task: TaskId,
        seq: i64,
    },
    /// The reply being written, and nothing else.
    StopReply {
        task: TaskId,
        run: RunId,
    },
    Retry {
        task: TaskId,
        seq: i64,
        key: String,
    },
    Continue {
        task: TaskId,
        root: RootId,
        revision: i64,
    },
    Answer {
        task: TaskId,
        item: InboxItemId,
        choice: Option<String>,
        body: Option<String>,
    },
    Resume(AgentId),
    Fresh {
        task: TaskId,
        generation: i64,
        key: String,
    },
    NewThread {
        agent: AgentId,
        from: ThreadFrom,
        key: String,
    },
    SetStart {
        task: TaskId,
        start: StartChange,
    },
    AskSummary {
        task: TaskId,
        summary: i64,
    },
    SetModel {
        task: TaskId,
        model: Option<String>,
        effort: Option<String>,
    },
    Bring(BotChatsBringParams),
    Rename {
        task: TaskId,
        title: String,
    },
    Archive {
        task: TaskId,
        confirm: bool,
    },
    Restore(TaskId),
    Delete(TaskId),
    Star {
        task: TaskId,
        seq: i64,
        starred: bool,
    },
    Settings(BotChatsSettingsParams),
    MakeTask {
        task: TaskId,
        title: String,
        description: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WhyWhole {
    Show,
    Bring,
    Task,
}

#[derive(Debug, Clone)]
pub enum Got {
    List(BotChatsListResult),
    Live(zerohead_core::BotChatsLiveResult),
    Archived(Vec<BotThread>),
    Search(BotChatsSearchResult),
    Opened(Box<BotChatsOpenResult>),
    Page(Box<BotEntriesPage>),
    Words(String),
    Preview {
        text: String,
        chat: Box<BotConversation>,
    },
    Approval(Box<Approval>),
    Handoff(Box<zerohead_core::HandoffView>),
    Asked(Box<zerohead_core::BotAsk>),
    Need(Option<Box<zerohead_core::InboxItem>>),
    Read(BotChatsReadResult),
    Sent(Box<BotChatsSendResult>),
    Options(Box<zerohead_core::BotChatsOptionsResult>),
    OldChats(Vec<zerohead_core::StandaloneChatSummary>),
    TakenBack(Box<BotChatsTakeBackResult>),
    Root(RootView),
    Chat(Box<BotConversation>),
    Archive(Box<BotChatsArchiveResult>),
    Brought(Box<BotChatsBringResult>),
    Starred(bool),
    Bot(Box<BotRow>),
    Task(Box<Task>),
    Done,
}

/// Why something did not work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trouble {
    pub code: Option<ErrorCode>,
    pub words: String,
}

impl Trouble {
    /// The answer never came, so nobody can say here whether it was done.
    pub fn is_lost(&self) -> bool {
        self.code.is_none()
    }
}

impl From<TuiError> for Trouble {
    fn from(error: TuiError) -> Self {
        let (code, words) = crate::rpc_code_and_message(error);
        let words = match code {
            Some(_) if !words.trim().is_empty() => words,
            Some(_) => "It did not work. Try again.".into(),
            None => "zerohead did not answer. Press r to look again.".into(),
        };
        Self { code, words }
    }
}

#[derive(Debug, Clone)]
pub struct Answer {
    pub screen: u64,
    pub ask: Ask,
    pub result: Result<Got, Trouble>,
}

pub async fn execute(client: &RpcClient, request: Request) -> Answer {
    let Request {
        screen,
        company_id,
        ask,
    } = request;
    let result = call(client, company_id, ask.clone())
        .await
        .map_err(Trouble::from);
    Answer {
        screen,
        ask,
        result,
    }
}

async fn chat(
    client: &RpcClient,
    method: &str,
    params: &impl serde::Serialize,
) -> Result<Got, TuiError> {
    let BotChatResult { chat } = client.call(method, params).await?;
    Ok(Got::Chat(Box::new(chat)))
}

async fn call(client: &RpcClient, company_id: CompanyId, ask: Ask) -> Result<Got, TuiError> {
    match ask {
        Ask::Looking { task, live, .. } => {
            let _: Empty = client
                .call(
                    "bot_chats.looking",
                    &zerohead_core::BotChatsLookingParams {
                        company_id,
                        task_id: task,
                        live,
                    },
                )
                .await?;
            Ok(Got::Done)
        }
        Ask::Live {
            task, run, offset, ..
        } => client
            .call(
                "bot_chats.live",
                &zerohead_core::BotChatsLiveParams {
                    company_id,
                    task_id: task,
                    run_id: run,
                    offset: Some(offset),
                },
            )
            .await
            .map(Got::Live),
        Ask::List(agent_ids) => client
            .call(
                "bot_chats.list",
                &BotChatsListParams {
                    company_id,
                    agent_ids,
                },
            )
            .await
            .map(Got::List),
        Ask::Archived(agent_id) => {
            let found: BotChatsArchivedResult = client
                .call(
                    "bot_chats.archived_threads",
                    &BotChatsArchivedParams {
                        company_id,
                        agent_id,
                    },
                )
                .await?;
            Ok(Got::Archived(found.threads))
        }
        Ask::Search { query, cursor } => client
            .call(
                "bot_chats.search",
                &BotChatsSearchParams {
                    company_id,
                    query,
                    agent_id: None,
                    cursor,
                    limit: None,
                },
            )
            .await
            .map(Got::Search),
        Ask::Open(agent_id) => client
            .call(
                "bot_chats.open",
                &BotChatsOpenParams {
                    company_id,
                    agent_id,
                },
            )
            .await
            .map(|opened| Got::Opened(Box::new(opened))),
        Ask::Page { task, place } => page(client, company_id, task, place)
            .await
            .map(|page| Got::Page(Box::new(page))),
        Ask::Whole { task, seq, .. } => {
            whole(client, &company_id, &task, seq).await.map(Got::Words)
        }
        Ask::LastReply { task } => {
            let page = entries(client, &company_id, &task, None, Some(PAGE)).await?;
            let reply = page
                .entries
                .iter()
                .rfind(|entry| super::work::finished_answer(entry));
            let reply = reply.filter(|_| {
                !page
                    .chat
                    .work
                    .as_ref()
                    .is_some_and(|w| w.held && w.answer.is_none())
            });
            let text = match reply {
                Some(entry) if entry.more => whole(client, &company_id, &task, entry.seq).await?,
                Some(entry) => entry.text.clone().unwrap_or_default(),
                None => String::new(),
            };
            Ok(Got::Preview {
                text,
                chat: Box::new(page.chat),
            })
        }
        Ask::Approval(approval_id) => {
            let found: ApprovalResult = client
                .call(
                    "approvals.get",
                    &ApprovalsGetParams {
                        company_id,
                        approval_id,
                    },
                )
                .await?;
            Ok(Got::Approval(Box::new(found.approval)))
        }
        Ask::Handoff { id, .. } => client
            .call(
                "handoffs.get",
                &zerohead_core::HandoffParams {
                    company_id,
                    handoff_id: id,
                },
            )
            .await
            .map(|view| Got::Handoff(Box::new(view))),
        Ask::StopAsk(id) => {
            let stopped: zerohead_core::HandoffResult = client
                .call(
                    "handoffs.stop",
                    &zerohead_core::HandoffParams {
                        company_id,
                        handoff_id: id,
                    },
                )
                .await?;
            Ok(Got::Asked(Box::new(stopped.handoff)))
        }
        Ask::Need { item, .. } => {
            let found: zerohead_core::InboxListResult = client
                .call(
                    "inbox.list",
                    &zerohead_core::InboxListParams {
                        company_id,
                        include_earlier: None,
                    },
                )
                .await?;
            Ok(Got::Need(
                found
                    .items
                    .into_iter()
                    .find(|known| known.id == item)
                    .map(Box::new),
            ))
        }
        Ask::Read { task, through } => client
            .call(
                "bot_chats.read",
                &BotChatsReadParams {
                    company_id,
                    task_id: task,
                    through_seq: through,
                },
            )
            .await
            .map(Got::Read),
        Ask::Options(params) => client
            .call("bot_chats.options", &params)
            .await
            .map(|got| Got::Options(Box::new(got))),
        Ask::Clear { task, generation } => {
            chat(
                client,
                "bot_chats.clear",
                &zerohead_core::BotChatsClearParams {
                    company_id,
                    task_id: task,
                    generation,
                    confirm: true,
                },
            )
            .await
        }
        Ask::FromMessage { task, seq, key } => {
            let made: TaskResult = client
                .call(
                    "bot_chats.make_task",
                    &zerohead_core::BotChatsMakeTaskParams {
                        company_id,
                        task_id: task,
                        seq,
                        key,
                    },
                )
                .await?;
            Ok(Got::Task(Box::new(made.task)))
        }
        Ask::OldChats(_) => {
            let mut list: zerohead_core::StandaloneChatListResult = client
                .call(
                    "standalone_chat.list",
                    &zerohead_core::StandaloneChatListParams {
                        include_archived: Some(true),
                        ..Default::default()
                    },
                )
                .await?;
            list.chats
                .retain(|c| c.company_id.as_ref().is_none_or(|id| *id == company_id));
            Ok(Got::OldChats(list.chats))
        }
        Ask::Send(params) => client
            .call("bot_chats.send", &params)
            .await
            .map(|sent| Got::Sent(Box::new(sent))),
        Ask::TakeBack { task, seq } => client
            .call(
                "bot_chats.take_back",
                &BotChatsTakeBackParams {
                    company_id,
                    task_id: task,
                    seq,
                },
            )
            .await
            .map(|back| Got::TakenBack(Box::new(back))),
        Ask::Stop(task_id) => {
            let stopped: BotChatsStopResult = client
                .call(
                    "bot_chats.stop",
                    &BotChatParams {
                        company_id,
                        task_id,
                    },
                )
                .await?;
            Ok(Got::Chat(Box::new(stopped.chat)))
        }
        Ask::StopWork(work_id) => {
            let stopped: BotChatsStopResult = client
                .call(
                    "bot_chats.stop_work",
                    &zerohead_core::BotChatsWorkParams {
                        company_id,
                        work_id,
                    },
                )
                .await?;
            Ok(Got::Chat(Box::new(stopped.chat)))
        }
        Ask::RetryWork { work, key } => {
            chat(
                client,
                "bot_chats.retry_work",
                &zerohead_core::BotChatsRetryWorkParams {
                    company_id,
                    work_id: work,
                    key,
                },
            )
            .await
        }
        Ask::Dismiss(work_id) => {
            chat(
                client,
                "bot_chats.dismiss_result",
                &zerohead_core::BotChatsWorkParams {
                    company_id,
                    work_id,
                },
            )
            .await
        }
        Ask::AsWork { task, seq } => {
            chat(
                client,
                "bot_chats.continue_as_work",
                &zerohead_core::BotChatsContinueAsWorkParams {
                    company_id,
                    task_id: task,
                    seq,
                },
            )
            .await
        }
        Ask::StopReply { run, .. } => {
            let _: Empty = client
                .call(
                    "runs.cancel",
                    &RunsCancelParams {
                        company_id,
                        run_id: run,
                    },
                )
                .await?;
            Ok(Got::Done)
        }
        Ask::Retry { task, seq, key } => {
            let params = BotChatsRetryParams {
                company_id,
                task_id: task,
                seq,
                key,
            };
            chat(client, "bot_chats.retry", &params).await
        }
        Ask::Continue { root, revision, .. } => client
            .call(
                "roots.continue",
                &RootsContinueParams {
                    company_id,
                    root_id: root,
                    expected_revision: revision,
                    // The same press twice allows 12 more once.
                    request_id: format!("continue:{revision}"),
                },
            )
            .await
            .map(Got::Root),
        Ask::Answer {
            item, choice, body, ..
        } => {
            let _: InboxAnswerResult = client
                .call(
                    "inbox.answer",
                    &InboxAnswerParams {
                        company_id,
                        item_id: item,
                        choice,
                        body,
                    },
                )
                .await?;
            Ok(Got::Done)
        }
        Ask::Resume(agent_id) => {
            // Only the status goes: what else he set on another device stays.
            let params = serde_json::json!({
                "company_id": company_id,
                "agent_id": agent_id,
                "status": zerohead_core::AgentStatus::Active,
            });
            let _: AgentResult = client.call("agents.update", &params).await?;
            Ok(Got::Done)
        }
        Ask::Fresh {
            task,
            generation,
            key,
        } => {
            let fresh: BotChatsStartFreshResult = client
                .call(
                    "bot_chats.start_fresh",
                    &BotChatsStartFreshParams {
                        company_id,
                        task_id: task,
                        generation,
                        key,
                    },
                )
                .await?;
            Ok(Got::Chat(Box::new(fresh.chat)))
        }
        Ask::NewThread { agent, from, key } => {
            let params = BotChatsCreateThreadParams {
                company_id,
                agent_id: agent,
                key,
                title: None,
                from: Some(from),
            };
            chat(client, "bot_chats.create_thread", &params).await
        }
        Ask::SetStart { task, start } => {
            let params = BotChatsSetStartParams {
                company_id,
                task_id: task,
                start,
            };
            chat(client, "bot_chats.set_start", &params).await
        }
        Ask::AskSummary { task, summary } => {
            let params = BotChatsAskSummaryParams {
                company_id,
                task_id: task,
                summary_id: summary,
            };
            chat(client, "bot_chats.ask_summary", &params).await
        }
        Ask::SetModel {
            task,
            model,
            effort,
        } => {
            let params = BotChatsSetModelParams {
                company_id,
                task_id: task,
                model,
                effort,
            };
            chat(client, "bot_chats.set_model", &params).await
        }
        Ask::Bring(params) => client
            .call("bot_chats.bring", &params)
            .await
            .map(|brought| Got::Brought(Box::new(brought))),
        Ask::Rename { task, title } => {
            let params = BotChatsRenameParams {
                company_id,
                task_id: task,
                title,
            };
            chat(client, "bot_chats.rename", &params).await
        }
        Ask::Archive { task, confirm } => client
            .call(
                "bot_chats.archive",
                &BotChatsArchiveParams {
                    company_id,
                    task_id: task,
                    confirm: confirm.then_some(true),
                },
            )
            .await
            .map(|done| Got::Archive(Box::new(done))),
        Ask::Restore(task_id) => {
            let params = BotChatParams {
                company_id,
                task_id,
            };
            chat(client, "bot_chats.restore", &params).await
        }
        Ask::Delete(task_id) => {
            let _: Empty = client
                .call(
                    "bot_chats.delete",
                    &BotChatParams {
                        company_id,
                        task_id,
                    },
                )
                .await?;
            Ok(Got::Done)
        }
        Ask::Star { task, seq, starred } => {
            let kept: BotChatsStarResult = client
                .call(
                    "bot_chats.star",
                    &BotChatsStarParams {
                        company_id,
                        task_id: task,
                        seq,
                        starred,
                    },
                )
                .await?;
            Ok(Got::Starred(kept.starred))
        }
        Ask::Settings(params) => {
            let saved: BotResult = client.call("bot_chats.settings", &params).await?;
            Ok(Got::Bot(Box::new(saved.bot)))
        }
        Ask::MakeTask {
            task,
            title,
            description,
        } => {
            let made: TaskResult = client
                .call(
                    "assistants.promote_to_task",
                    &AssistantsPromoteToTaskParams {
                        company_id,
                        thread_id: task,
                        title,
                        description: Some(description).filter(|text| !text.trim().is_empty()),
                        assignee_agent_id: None,
                        assignee_team_id: None,
                        project_id: None,
                        priority: None,
                    },
                )
                .await?;
            Ok(Got::Task(Box::new(made.task)))
        }
    }
}

async fn entries(
    client: &RpcClient,
    company_id: &CompanyId,
    task: &TaskId,
    place: Option<Place>,
    limit: Option<u32>,
) -> Result<BotEntriesPage, TuiError> {
    let mut params = BotChatsEntriesParams {
        company_id: company_id.clone(),
        task_id: task.clone(),
        before_seq: None,
        after_seq: None,
        around_seq: None,
        limit,
    };
    match place {
        None | Some(Place::Newest { .. } | Place::End) => {}
        Some(Place::Before(seq)) => params.before_seq = Some(seq),
        Some(Place::After(seq)) => params.after_seq = Some(seq),
        Some(Place::Around(seq)) => params.around_seq = Some(seq),
    }
    client.call("bot_chats.entries", &params).await
}

async fn page(
    client: &RpcClient,
    company_id: CompanyId,
    task: TaskId,
    place: Place,
) -> Result<BotEntriesPage, TuiError> {
    let mut page = entries(client, &company_id, &task, Some(place), Some(PAGE)).await?;
    let Place::Newest {
        known_to: Some(known_to),
    } = place
    else {
        return Ok(page);
    };
    for _ in 0..GAP_PAGES {
        let Some(first) = page.entries.first().map(|entry| entry.seq) else {
            break;
        };
        if first <= known_to + 1 || !page.has_before {
            break;
        }
        let mut older = entries(
            client,
            &company_id,
            &task,
            Some(Place::Before(first)),
            Some(GAP_PAGE),
        )
        .await?;
        if older.entries.is_empty() {
            break;
        }
        older.entries.append(&mut page.entries);
        page.entries = older.entries;
        page.has_before = older.has_before;
    }
    Ok(page)
}

async fn whole(
    client: &RpcClient,
    company_id: &CompanyId,
    task: &TaskId,
    seq: i64,
) -> Result<String, TuiError> {
    let mut text = String::new();
    let mut offset = None;
    loop {
        let part: BotChatsContentResult = client
            .call(
                "bot_chats.content",
                &BotChatsContentParams {
                    company_id: company_id.clone(),
                    task_id: task.clone(),
                    seq,
                    offset,
                },
            )
            .await?;
        text.push_str(&part.text);
        match part.next_offset {
            Some(next) if Some(next) > offset => offset = Some(next),
            _ => return Ok(text),
        }
    }
}
