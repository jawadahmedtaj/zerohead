//! Use the chosen tool for one conversation, including its summaries and fallbacks.
use zerohead_core::{AdapterKind, Agent, BotChatsOptionsParams, Task, TaskId, TaskKind, enum_str};
use zerohead_runner::{RunPolicy, policy_support};
use zerohead_store::CompanyDb;

use crate::{Engine, EngineError, Result};

/// Never carry a command, environment or model from one adapter to another.
fn select(agent: &mut Agent, adapter: AdapterKind) {
    if agent.adapter != adapter {
        agent.adapter = adapter;
        agent.adapter_config = serde_json::json!({});
    }
}

/// Only the selected primary can change. A fallback to the bot's own tool
/// must still inherit its permissions, environment and command.
pub(crate) struct AgentTools<'a> {
    pub bot: &'a Agent,
    pub answer_only: bool,
    pub selected: std::borrow::Cow<'a, Agent>,
}

impl<'a> AgentTools<'a> {
    pub fn new(bot: &'a Agent) -> Self {
        Self {
            bot,
            answer_only: false,
            selected: std::borrow::Cow::Borrowed(bot),
        }
    }
}

pub(crate) fn for_task<'a>(
    db: &CompanyDb,
    bot: &'a Agent,
    task: Option<&Task>,
) -> Result<AgentTools<'a>> {
    let mut tools = AgentTools::new(bot);
    if let Some(task) = task.filter(|t| t.kind == TaskKind::Chat)
        && db.bot_chats_on()?
    {
        match db.bot_chat(&task.id) {
            Ok(chat) => {
                tools.answer_only = chat.answer_only;
                if let Some(tool) = chat.adapter_override {
                    select(tools.selected.to_mut(), tool);
                }
            }
            // An old conversation with a script or a web service is no bot chat. An error here
            // would keep every other agent of the company waiting too.
            Err(zerohead_store::StoreError::NotFound(_)) => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(tools)
}

impl Engine {
    pub fn chat_agent(&self, db: &CompanyDb, chat: &TaskId) -> Result<Agent> {
        let view = db.bot_chat(chat)?;
        let mut agent = db.get_agent(&view.agent_id)?;
        if let Some(tool) = view.adapter_override {
            select(&mut agent, tool);
        }
        Ok(agent)
    }

    /// Check the message in its prompt before consuming uploads or waking a bot.
    pub fn check_chat_message(
        &self,
        company: &zerohead_core::CompanyId,
        db: &CompanyDb,
        send: &zerohead_store::ChatSend<'_>,
    ) -> Result<()> {
        use crate::{chat_context::Conversation, prompt::MemoryBrief};
        let agent = self.chat_agent(db, send.chat)?;
        if let Err(error) = policy_support(agent.adapter, RunPolicy::BotAnswerOnly)
            && db.bot_chat(send.chat)?.answer_only
        {
            return Err(EngineError::Invalid(error.to_string()));
        }
        if let Some(reason) = self.too_long_for(&agent, send.body) {
            return Err(EngineError::Invalid(reason));
        }
        if !matches!(agent.adapter, AdapterKind::Pi | AdapterKind::Opencode) {
            return Ok(());
        }
        let read = db.chat_draft(send)?;
        let task = db.get_task(send.chat)?;
        let (notes, notes_cut) = crate::bot_files::notes_for_prompt(&db.bot_notes(&agent.id)?);
        let thread_notes = self.draft_notes(company, &read.chat)?;
        let invoked_skill = if send.invocation.is_some() {
            let teams = crate::memory::TeamMemory::for_agent(db, &agent)?;
            self.memory_brief(
                company,
                db,
                &agent,
                agent.adapter,
                Some(&task),
                &crate::chat_context::commands(&read),
                Some(&teams),
                Some(i64::MIN),
                Some(&crate::chat_context::what_was_said(&read)),
            )
            .and_then(|memory| memory.invoked_skill)
        } else {
            None
        };
        let dir = self.inner.store.company_attachments_dir(company);
        let mut files = crate::scheduler::load_task_attachments(
            self,
            company,
            db,
            db.chat_files_for_draft(&read.chat)?,
            false,
        );
        files.extend(
            send.uploads
                .iter()
                .map(|file| crate::prompt::PromptAttachment {
                    kind: file.kind,
                    title: file.title.clone(),
                    caption: file.caption.clone(),
                    mime_type: Some(file.mime_type.clone()),
                    bytes: Some(file.bytes),
                    local_path: Some(dir.join(&file.file_name).display().to_string()),
                    attached_by_owner: true,
                    agent_name: None,
                    url: None,
                }),
        );
        let memory = MemoryBrief {
            invoked_skill,
            notes,
            notes_cut,
            ..Default::default()
        };
        let handoffs = db.handoff_settings()?;
        let draft = Conversation {
            voice: &db.bot(&agent.id)?.voice,
            // They are in the prompt whatever its length, so they count here too.
            asks: &db.asks_of_chat(&read.chat.task_id)?,
            can_ask: handoffs.mode != zerohead_core::HandoffMode::Off && !handoffs.paused,
            answer_only: read.chat.answer_only,
            agent: &agent,
            read: &read,
            last_run: false,
            named: &[],
            about: if read.chat.generation == 1 && read.chat.summary.is_none() {
                &task.description
            } else {
                ""
            },
            approvals: &[],
            memory: Some(&memory),
            connectors: !db.effective_connector_grants(Some(&agent.id))?.is_empty(),
            notes: &thread_notes,
            files: &files,
            work: &[],
            threads: &[],
            teams: &[],
            has_reports: false,
            full_subagent_control: false,
        };
        if draft.prompt(db, agent.adapter).is_none() {
            return Err(EngineError::Invalid(crate::chat_context::too_long(
                agent.adapter,
            )));
        }
        Ok(())
    }

    fn incompatible_settings(&self, adapter: AdapterKind, task: &Task) -> Result<(bool, bool)> {
        let models = self
            .inner
            .store
            .model_catalog(&enum_str(&adapter))?
            .map_or_else(
                || zerohead_runner::models::fallback_catalog(adapter).models,
                |c| c.models,
            );
        let found = models.iter().find(|m| {
            task.model_override.as_ref().map_or(m.is_default, |id| {
                m.id == *id || m.resolved_id.as_ref() == Some(id)
            })
        });
        let clear_model = task.model_override.is_some() && found.is_none();
        let clear_effort = task.effort_override.as_ref().is_some_and(|level| {
            !found.is_some_and(|m| m.effort_levels.iter().any(|e| enum_str(e) == *level))
        });
        Ok((clear_model, clear_effort))
    }

    pub fn set_chat_options(&self, p: &BotChatsOptionsParams) -> Result<bool> {
        let db = self.inner.store.company(&p.company_id)?;
        let before = db.bot_chat(&p.task_id)?;
        let agent = db.get_working_agent(&before.agent_id)?;
        let task = db.get_task(&p.task_id)?;
        let adapter = p.adapter_override.unwrap_or(before.adapter_override);
        let tool = adapter.unwrap_or(agent.adapter);
        let answer = p.answer_only.unwrap_or(before.answer_only);
        if !zerohead_runner::harness::is_harness(tool) {
            return Err(EngineError::Invalid(
                "Choose a connected agent tool.".into(),
            ));
        }
        if p.adapter_override.is_some()
            && let Some(words) = self.harness_block(tool)?
        {
            return Err(EngineError::Conflict(words));
        }
        if answer {
            policy_support(tool, RunPolicy::BotAnswerOnly)
                .map_err(|error| EngineError::Invalid(error.to_string()))?;
        }
        let changed = tool != before.adapter_override.unwrap_or(agent.adapter);
        let clear = if changed && (task.model_override.is_some() || task.effort_override.is_some())
        {
            self.incompatible_settings(tool, &task)?
        } else {
            (false, false)
        };
        db.change_chat_options(&before, &task, agent.adapter, adapter, answer, clear)?;
        self.announce_chat(&p.company_id, &db.bot_chat(&p.task_id)?);
        self.inner.wake_scheduler.notify_one();
        Ok(clear.0
            || (changed
                && before.adapter_override.unwrap_or(agent.adapter) == agent.adapter
                && task.model_override.is_none()
                && agent.adapter_config["model"].is_string()))
    }
}

impl Engine {
    pub fn clear_chat(&self, p: &zerohead_core::BotChatsClearParams) -> Result<()> {
        use zerohead_core::Event;
        if !p.confirm {
            return Err(EngineError::Invalid(
                "Confirm deletion of the messages and files first.".into(),
            ));
        }
        let company = &p.company_id;
        let db = self.inner.store.company(company)?;
        let (before, ended) = db.stop_for_clear(&p.task_id, p.generation)?;
        let runs = ended.runs.clone();
        self.announce_ended(company, &db, ended);
        // Do not unlink a log the pump could still create or write on another thread.
        let start = std::time::Instant::now();
        for run in runs {
            while db.get_run(&run)?.finished_at.is_none() {
                if start.elapsed() > std::time::Duration::from_secs(10) {
                    return Err(EngineError::Conflict(
                        "Work is still stopping. Try again in a moment.".into(),
                    ));
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        }
        let (attachments, removed) = db.clear_messages(&before)?;
        for item in removed {
            self.publish(
                company,
                Event::InboxUpdated {
                    item: Box::new(item),
                },
            );
        }
        for attachment_id in attachments {
            self.publish(
                company,
                Event::AttachmentDeleted {
                    attachment_id,
                    task_id: p.task_id.clone(),
                },
            );
        }
        self.publish(
            company,
            Event::TaskUpdated {
                task: db.get_task(&p.task_id)?,
            },
        );
        Ok(())
    }
}
