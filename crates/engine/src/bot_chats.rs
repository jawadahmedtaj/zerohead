//! Chats with bots (`plan/51` §4, API level 73): switching them on, what the owner does in them,
//! and telling the apps what changed. The store decides everything in one transaction. This
//! cancels the runs that ended with it and announces the rest.

use std::sync::atomic::Ordering;

use zerohead_core::{
    Actor, AgentId, ApprovalId, BotChatModel, BotOpenWork, BotWait, ChatSettingFrom, CompanyId,
    Event, RunId, StartChange, Task, TaskId, TaskKind, now_ms,
};
use zerohead_memory::{BotFile, ThreadIdentity};
use zerohead_store::{BotChat, BotText, ChatSend, CompanyDb, EndedWork, SentToChat};

use crate::memory::{MemoryScope, author_for_user};
use crate::run_lanes::RunWait;
use crate::{Engine, EngineError, Result};

/// What an event is about, to find the conversation it belongs to.
pub(crate) struct Place {
    task: Option<TaskId>,
    run: Option<RunId>,
    approval: Option<ApprovalId>,
}

impl Place {
    pub(crate) fn chat(chat: TaskId) -> Self {
        Self {
            task: Some(chat),
            run: None,
            approval: None,
        }
    }

    /// `None` for an event no conversation can show. The live text of a run is one of these.
    pub(crate) fn of(event: &Event) -> Option<Self> {
        let place = |task: Option<&TaskId>, run: Option<&RunId>, approval: Option<&ApprovalId>| {
            Some(Self {
                task: task.cloned(),
                run: run.filter(|id| !id.as_str().is_empty()).cloned(),
                approval: approval.cloned(),
            })
        };
        match event {
            Event::TaskCreated { task } | Event::TaskUpdated { task } => {
                place(Some(&task.id), None, None)
            }
            Event::CommentCreated { comment } => place(Some(&comment.task_id), None, None),
            Event::RunStarted { run } | Event::RunUpdated { run } | Event::RunFinished { run } => {
                place(run.task_id.as_ref(), Some(&run.id), None)
            }
            Event::ApprovalRequested { approval } | Event::ApprovalDecided { approval } => place(
                approval.task_id.as_ref(),
                Some(&approval.run_id),
                Some(&approval.id),
            ),
            Event::InboxUpdated { item } => place(
                item.task_id.as_ref(),
                item.run_id.as_ref(),
                item.approval_id.as_ref(),
            ),
            Event::RootUpdated { root } => place(root.return_task_id.as_ref(), None, None),
            Event::UiBlockCreated { block } | Event::UiBlockUpdated { block } => place(
                block
                    .assistant_thread_id
                    .as_ref()
                    .or(block.task_id.as_ref()),
                Some(&block.run_id),
                None,
            ),
            Event::AttachmentCreated { attachment } => place(
                attachment.task_id.as_ref(),
                attachment.run_id.as_ref(),
                None,
            ),
            Event::AttachmentDeleted { task_id, .. } => place(Some(task_id), None, None),
            _ => None,
        }
    }
}

/// The thread whose notes go with it.
struct Deleted<'a>(&'a TaskId);

impl ThreadIdentity for Deleted<'_> {
    fn thread_id(&self) -> &str {
        self.0.as_str()
    }
}

impl Engine {
    /// Switches chats on in every company, at the start of the server and before anything runs. A
    /// company where it fails stays as it was, and the next start tries again.
    pub fn prepare_bot_chats(&self) -> Result<()> {
        for company in self.inner.store.list_companies()? {
            if let Err(error) = self.prepare_chats_of(&company.id) {
                tracing::error!(
                    company = %company.id,
                    %error,
                    "could not switch on chats for a company; it stays as it was until the next start"
                );
            }
        }
        Ok(())
    }

    /// Switches chats on in a company, once. It starts nothing and wakes nobody.
    pub fn prepare_chats_of(&self, company_id: &CompanyId) -> Result<()> {
        let db = self.inner.store.company(company_id)?;
        if !db.bot_chats_on()? {
            let made = db.reconcile_bot_chats(true)?;
            tracing::info!(
                company = %company_id,
                chats = made.chats,
                entries = made.entries,
                "chats are on"
            );
        }
        Ok(())
    }

    /// The number of the last change. Read it before the chats, so whatever is read has at least
    /// that change in it.
    pub fn chat_revision(&self) -> i64 {
        let now = now_ms();
        self.inner
            .chat_revision
            .fetch_max(now, Ordering::AcqRel)
            .max(now)
    }

    /// Tells the apps that a conversation changed. Call it after the change is stored.
    pub fn announce_chat(&self, company_id: &CompanyId, chat: &BotChat) {
        self.send_chat_changed(company_id, &chat.agent_id, Some(chat));
    }

    /// Tells the apps that a bot's settings or its list of threads changed.
    pub fn announce_bot(&self, company_id: &CompanyId, agent_id: &AgentId) {
        self.send_chat_changed(company_id, agent_id, None);
    }

    fn send_chat_changed(&self, company_id: &CompanyId, agent: &AgentId, chat: Option<&BotChat>) {
        // Higher than every one before, also than those before a restart.
        let now = now_ms();
        let revision = self
            .inner
            .chat_revision
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |last| {
                Some(now.max(last + 1))
            })
            .map_or(now, |last| now.max(last + 1));
        self.send_event(
            company_id,
            Event::BotChatChanged {
                agent_id: agent.clone(),
                task_id: chat.map(|chat| chat.task_id.clone()),
                generation: chat.map_or(0, |chat| chat.generation),
                last_seq: chat.map_or(0, |chat| chat.last_seq),
                last_read_seq: chat.map_or(0, |chat| chat.last_read_seq),
                revision,
            },
        );
    }

    pub(crate) fn publish_chat_of(&self, company_id: &CompanyId, place: &Place) {
        let found = self.inner.store.company(company_id).and_then(|db| {
            db.conversation_of(
                place.task.as_ref(),
                place.run.as_ref(),
                place.approval.as_ref(),
            )
        });
        match found {
            Ok(Some(chat)) => self.announce_chat(company_id, &chat),
            Ok(None) => {}
            Err(error) => {
                tracing::warn!(company = %company_id, %error, "could not announce a chat");
            }
        }
        // What was settled in the same transaction can concern other conversations.
        if let Ok(db) = self.inner.store.company(company_id) {
            self.announce_changed_chats(company_id, &db);
        }
    }

    /// Cancels the runs of work that was ended and announces what was closed with it. It wakes
    /// nobody. Returns how many runs were told to stop.
    pub(crate) fn announce_ended(
        &self,
        company_id: &CompanyId,
        db: &CompanyDb,
        ended: EndedWork,
    ) -> usize {
        let mut stopped = 0;
        for run in &ended.runs {
            match self.cancel_run(company_id, run) {
                Ok(()) => stopped += 1,
                // It ended by itself in between.
                Err(EngineError::Conflict(_)) => {}
                Err(error) => tracing::warn!(run = %run, %error, "could not stop a run"),
            }
        }
        for approval in ended.approvals {
            self.publish(company_id, Event::ApprovalDecided { approval });
        }
        for item in ended.inbox {
            self.publish(
                company_id,
                Event::InboxUpdated {
                    item: Box::new(item),
                },
            );
        }
        for card in ended.cards {
            match db.ui_block(&card) {
                Ok((block, _)) => self.publish(
                    company_id,
                    Event::UiBlockUpdated {
                        block: Box::new(block),
                    },
                ),
                Err(error) => tracing::warn!(card = %card, %error, "could not announce a card"),
            }
        }
        for task in ended.tasks {
            self.publish(company_id, Event::TaskUpdated { task });
        }
        stopped
    }

    fn announce_sent(&self, company_id: &CompanyId, chat: &TaskId, sent: &SentToChat) {
        if sent.duplicate {
            return;
        }
        if let Some(task) = sent.task.clone() {
            self.publish(company_id, Event::TaskUpdated { task });
        }
        if let Some(comment) = sent.comment.clone() {
            self.publish(company_id, Event::CommentCreated { comment });
        } else {
            self.announce_chat_by_id(company_id, chat);
        }
        for attachment in sent.attachments.clone() {
            self.publish(
                company_id,
                Event::AttachmentCreated {
                    attachment: Box::new(attachment),
                },
            );
        }
        self.inner.wake_scheduler.notify_one();
    }

    fn announce_chat_by_id(&self, company_id: &CompanyId, chat: &TaskId) {
        self.publish_chat_of(company_id, &Place::chat(chat.clone()));
    }

    /// Why this message cannot reach the bot's tool at all, however little is sent with it.
    pub fn too_long_for(&self, agent: &zerohead_core::Agent, message: &str) -> Option<String> {
        (!crate::chat_context::fits(agent.adapter, message)).then(|| {
            format!(
                "This message is too long for {}. Choose another tool for this bot, or send it in \
                 parts.",
                zerohead_runner::adapter_label(agent.adapter)
            )
        })
    }

    /// Writes the owner's message, once for each key, and wakes the bot.
    pub fn send_to_chat(&self, company_id: &CompanyId, send: &ChatSend<'_>) -> Result<SentToChat> {
        let db = self.inner.store.company(company_id)?;
        let sent = db.send_to_chat(send)?;
        self.announce_sent(company_id, send.chat, &sent);
        Ok(sent)
    }

    /// Writes the answer of a `/` command as a line of the chat. It wakes nobody.
    pub fn answer_chat_command(
        &self,
        company_id: &CompanyId,
        send: &ChatSend<'_>,
        notice: &str,
    ) -> Result<SentToChat> {
        let db = self.inner.store.company(company_id)?;
        let sent = db.answer_command(send, notice)?;
        self.announce_sent(company_id, send.chat, &sent);
        Ok(sent)
    }

    /// `/new`.
    pub fn send_start_fresh(
        &self,
        company_id: &CompanyId,
        send: &ChatSend<'_>,
    ) -> Result<SentToChat> {
        let db = self.inner.store.company(company_id)?;
        let (sent, ended) = db.send_start_fresh(send)?;
        self.announce_ended(company_id, &db, ended);
        self.announce_sent(company_id, send.chat, &sent);
        Ok(sent)
    }

    /// `/compact`.
    pub fn send_compact(&self, company_id: &CompanyId, send: &ChatSend<'_>) -> Result<SentToChat> {
        let db = self.inner.store.company(company_id)?;
        let sent = db.send_compact(send)?;
        self.announce_sent(company_id, send.chat, &sent);
        Ok(sent)
    }

    pub fn start_chat_fresh(
        &self,
        company_id: &CompanyId,
        chat: &TaskId,
        generation: i64,
        key: &str,
    ) -> Result<i64> {
        let db = self.inner.store.company(company_id)?;
        let (view, seq, ended) = db.start_chat_fresh(chat, generation, key)?;
        self.announce_ended(company_id, &db, ended);
        self.announce_chat(company_id, &view);
        Ok(seq)
    }

    /// Stops the reply and everything the conversation started.
    pub fn stop_chat(&self, company_id: &CompanyId, chat: &TaskId) -> Result<usize> {
        let db = self.inner.store.company(company_id)?;
        let ended = db.end_chat_work(chat)?;
        let stopped = self.announce_ended(company_id, &db, ended);
        self.announce_chat_by_id(company_id, chat);
        Ok(stopped)
    }

    pub fn retry_reply(
        &self,
        company_id: &CompanyId,
        chat: &TaskId,
        seq: i64,
        key: &str,
    ) -> Result<()> {
        let db = self.inner.store.company(company_id)?;
        if db.retry_reply(chat, seq, key)? {
            self.announce_chat_by_id(company_id, chat);
            self.inner.wake_scheduler.notify_one();
        }
        Ok(())
    }

    /// Archives a thread and ends its work, or says what is still open.
    pub fn archive_thread(
        &self,
        company_id: &CompanyId,
        thread: &TaskId,
        confirm: bool,
    ) -> Result<std::result::Result<Task, BotOpenWork>> {
        let db = self.inner.store.company(company_id)?;
        let (task, ended) = match db.archive_thread_unless_open(thread, confirm)? {
            Ok(done) => done,
            Err(open) => return Ok(Err(open)),
        };
        self.announce_ended(company_id, &db, ended);
        self.publish(company_id, Event::TaskUpdated { task: task.clone() });
        Ok(Ok(task))
    }

    pub fn restore_thread(&self, company_id: &CompanyId, thread: &TaskId) -> Result<Task> {
        let task = self
            .inner
            .store
            .company(company_id)?
            .restore_thread(thread)?;
        self.publish(company_id, Event::TaskUpdated { task: task.clone() });
        Ok(task)
    }

    /// Deletes an archived thread: what was said, the logs of its runs, its notes and its folder.
    /// The files that cannot be removed are logged, and the thread is gone all the same.
    pub fn delete_thread(&self, company_id: &CompanyId, thread: &TaskId) -> Result<()> {
        let db = self.inner.store.company(company_id)?;
        let agent = db.bot_chat(thread)?.agent_id;
        let runs = db.delete_thread(thread)?;
        for run in runs {
            let log = self.run_log_path(company_id, &run);
            if let Err(error) = std::fs::remove_file(&log)
                && error.kind() != std::io::ErrorKind::NotFound
            {
                tracing::warn!(run = %run, %error, "could not remove the log of a deleted thread");
            }
        }
        // Without a memory of its own there are no notes, and none is made to delete from.
        if self.has_agent_memory(company_id, &agent) {
            let deleted = self
                .memory_in(company_id, &MemoryScope::Agent(agent.clone()))
                .and_then(|repo| {
                    Ok(repo.delete_thread_notes(&Deleted(thread), &author_for_user())?)
                });
            if let Err(error) = deleted {
                tracing::warn!(thread = %thread, %error, "could not delete the notes of a thread");
            }
        }
        self.remove_thread_folder(company_id, &agent, thread);
        if let Ok(task) = db.get_task(thread) {
            self.send_event(company_id, Event::TaskUpdated { task });
        }
        self.announce_bot(company_id, &agent);
        Ok(())
    }

    fn remove_thread_folder(&self, company_id: &CompanyId, agent: &AgentId, thread: &TaskId) {
        // Both come from the database. Still, never a path made of anything but plain names.
        let plain = |id: &str| {
            !id.is_empty()
                && id
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        };
        if !plain(agent.as_str()) || !plain(thread.as_str()) {
            tracing::error!(thread = %thread, "not removing the folder of a thread with an odd ID");
            return;
        }
        let threads = self
            .inner
            .store
            .company_dir(company_id)
            .join("agents")
            .join(agent.as_str())
            .join("threads");
        let folder = threads.join(thread.as_str());
        let is_folder = |path: &std::path::Path| {
            std::fs::symlink_metadata(path).is_ok_and(|found| found.is_dir())
        };
        // A link is not followed, so nothing outside the company's folder can go with it.
        if !is_folder(&threads) || !is_folder(&folder) {
            return;
        }
        if let Err(error) = std::fs::remove_dir_all(&folder) {
            tracing::warn!(folder = %folder.display(), %error, "could not remove a thread's folder");
        }
    }

    pub fn set_thread_start(
        &self,
        company_id: &CompanyId,
        thread: &TaskId,
        change: &StartChange,
    ) -> Result<()> {
        let db = self.inner.store.company(company_id)?;
        let summaries = db.set_thread_start(thread, change)?;
        self.announce_ended(
            company_id,
            &db,
            EndedWork {
                runs: summaries,
                ..EndedWork::default()
            },
        );
        self.announce_chat_by_id(company_id, thread);
        self.inner.wake_scheduler.notify_one();
        Ok(())
    }

    /// Sets the model and thinking level of one conversation, checked as those of a task are.
    pub fn set_chat_model(
        &self,
        company_id: &CompanyId,
        chat: &TaskId,
        model: Option<&str>,
        effort: Option<&str>,
    ) -> Result<()> {
        let db = self.inner.store.company(company_id)?;
        let agent = self.chat_agent(&db, chat)?;
        let (model, effort) = crate::tasks::normalize_overrides(model, effort)?;
        self.validate_overrides(TaskKind::Work, Some(&agent), &model, &effort)?;
        let task = db.set_chat_model(chat, model.as_deref(), effort.as_deref(), agent.adapter)?;
        self.publish(company_id, Event::TaskUpdated { task });
        Ok(())
    }

    /// The model and thinking level the next reply of a conversation asks for.
    pub fn chat_model(&self, company_id: &CompanyId, chat: &TaskId) -> Result<BotChatModel> {
        let db = self.inner.store.company(company_id)?;
        let task = db.get_task(chat)?;
        let agent = self.chat_agent(&db, chat)?;
        let (config, _) = crate::fallback::overlay_task_overrides(&agent, Some(&task));
        let text = |name: &str| {
            let value = config.get(name)?.as_str()?.trim();
            (!value.is_empty()).then(|| value.to_owned())
        };
        let from = |own: bool| {
            if own {
                ChatSettingFrom::Chat
            } else {
                ChatSettingFrom::Bot
            }
        };
        Ok(BotChatModel {
            model: text("model"),
            model_from: from(task.model_override.is_some()),
            effort: text("effort").or_else(|| text("thinking")),
            effort_from: from(task.effort_override.is_some()),
        })
    }

    /// Asks again for a summary of this conversation that was not made.
    pub fn ask_chat_summary(&self, company_id: &CompanyId, chat: &TaskId, id: i64) -> Result<()> {
        let db = self.inner.store.company(company_id)?;
        if !db.chat_summaries(chat)?.iter().any(|one| one.id == id) {
            return Err(EngineError::Store(zerohead_store::StoreError::NotFound(
                format!("summary {id}"),
            )));
        }
        db.ask_summary_again(id)?;
        self.announce_chat_by_id(company_id, chat);
        self.inner.wake_scheduler.notify_one();
        Ok(())
    }

    /// Adds a line the owner chose to a bot's `memory.md`, as he would by editing it. Doing it
    /// again changes nothing.
    pub fn add_to_bot_notes(
        &self,
        company_id: &CompanyId,
        agent_id: &AgentId,
        text: &str,
    ) -> Result<()> {
        let db = self.inner.store.company(company_id)?;
        let notes = db.bot_file(agent_id, BotText::Notes)?.text;
        let text = text.trim();
        if notes.contains(text) {
            return Ok(());
        }
        let joined = if notes.trim().is_empty() {
            format!("{text}\n")
        } else {
            format!("{}\n\n{text}\n", notes.trim_end())
        };
        self.save_bot_file(company_id, agent_id, BotFile::Memory, &joined, &Actor::User)?;
        Ok(())
    }

    /// Why the next input of a task or conversation does not run yet, for the apps.
    pub fn chat_wait(&self, company_id: &CompanyId, task: &TaskId) -> Result<Option<BotWait>> {
        let now = now_ms();
        let Some(why) = self.why_waiting(company_id, task, now)? else {
            return Ok(None);
        };
        let db = self.inner.store.company(company_id)?;
        let agent = |db: &CompanyDb| -> Result<Option<zerohead_core::Agent>> {
            let task = db.get_task(task)?;
            Ok(match &task.assignee_agent_id {
                Some(id) => Some(
                    crate::chat_options::for_task(db, &db.get_agent(id)?, Some(&task))?
                        .selected
                        .into_owned(),
                ),
                None => None,
            })
        };
        Ok(Some(match why {
            RunWait::NextPass => BotWait::NextPass,
            RunWait::RunLimit { root } => BotWait::RunLimit {
                root: db.run_root(&root)?.view()?,
            },
            RunWait::UnknownStart => BotWait::UnknownStart,
            RunWait::Updating => BotWait::Updating,
            RunWait::Paused => BotWait::Paused,
            RunWait::LaneBusy { run } => BotWait::LaneBusy { run_id: run },
            RunWait::ThreadsBusy { threads } => BotWait::ThreadsBusy { threads },
            RunWait::FolderInUse { run } => BotWait::FolderInUse { run_id: run },
            RunWait::OwnerLimit { until } => BotWait::OwnerLimit {
                per_hour: match agent(&db)? {
                    Some(agent) => db.owner_limit(&agent.id, now)?.per_hour,
                    None => 0,
                },
                until,
            },
            RunWait::AutomaticLimit { until } => BotWait::AutomaticLimit {
                per_hour: i64::from(self.runs_per_hour()),
                until,
            },
            RunWait::SpendFault => BotWait::SpendFault,
            RunWait::BudgetReached { budget } => BotWait::BudgetReached {
                scope: match &budget {
                    Some(id) => Some(db.get_budget(id)?.scope),
                    None => None,
                },
                budget_id: budget,
            },
            RunWait::BudgetReserved { budget } => BotWait::BudgetReserved { budget_id: budget },
            RunWait::SandboxRequired => BotWait::SandboxRequired,
            RunWait::NotConnected { adapter } => BotWait::NotConnected { adapter },
            RunWait::KeyMissing => BotWait::KeyMissing,
            RunWait::UsageFull { until } => match agent(&db)? {
                Some(agent) => BotWait::UsageFull {
                    adapter: agent.adapter,
                    until,
                },
                None => BotWait::Unknown,
            },
            RunWait::ComputerFull { max_runs } => BotWait::ComputerFull {
                max_runs: u32::try_from(max_runs).unwrap_or(u32::MAX),
            },
        }))
    }
}
