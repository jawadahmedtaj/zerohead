//! Work a bot starts from a chat (`plan/51` §4.2 and §5, API level 75): the threads of its main
//! chat, longer work inside a thread, and what the owner does with them. The store decides
//! everything in one transaction. This checks the bot's tool and project, cancels runs that ended,
//! and tells the apps.

use std::fmt::Write;

use zerohead_core::{
    CompanyId, Event, ProjectId, RunEvent, RunId, Task, TaskId, TaskKind, WorkStep, now_ms,
};
use zerohead_store::{BotEntryKind, CompanyDb, NewWork, StartedWork, ThreadControl, ThreadStatus};

use crate::bot_chats::Place;
use crate::chat_context::{thread_cost, thread_state};
use crate::prompt::quote_memory;
use crate::{Engine, EngineError, Result, RunContext, lock};

/// How often a card is told what its run does, at most.
const STEP_EVERY_MS: i64 = 10_000;
/// How much of what a reply wrote before its time ran out the task is given.
const SO_FAR_CHARS: usize = 12_000;
/// The task's name is shown in Tasks and in other places. What the owner wrote is not.
const GO_ON_TITLE: &str = "Go on with a reply";

/// What a bot asks for with `start_thread` or `start_work`.
#[derive(Debug, Clone, Default)]
pub struct WorkRequest {
    pub title: String,
    pub brief: String,
    pub project_id: Option<ProjectId>,
    pub model: Option<String>,
    pub effort: Option<String>,
}

/// The one thing a run is known to do now, from the name of the tool it called.
pub(crate) fn step_of(tool: &str) -> WorkStep {
    let name = tool.to_ascii_lowercase();
    let own = name
        .strip_prefix("mcp__zerohead__")
        .or_else(|| name.strip_prefix("zerohead_"))
        .or_else(|| name.strip_prefix("zerohead."));
    let is = |words: &[&str]| words.iter().any(|word| name.contains(word));
    if let Some(own) = own {
        return if own.starts_with("x_")
            || own.starts_with("connector")
            || own.starts_with("trigger")
        {
            WorkStep::UsingApp
        } else if own.starts_with("browser") {
            WorkStep::Browsing
        } else if own.starts_with("memory") || own.starts_with("skill") || own.starts_with("people")
        {
            WorkStep::Remembering
        } else if own.starts_with("chat_search") {
            WorkStep::Searching
        } else if own.starts_with("attach") {
            WorkStep::Writing
        } else {
            WorkStep::Planning
        };
    }
    if is(&["web", "fetch"]) {
        WorkStep::LookingUp
    } else if is(&["browser", "chrome"]) {
        WorkStep::Browsing
    } else if is(&["edit", "write", "patch", "create", "file_change"]) {
        WorkStep::Writing
    } else if is(&["bash", "shell", "exec", "command", "terminal"]) {
        WorkStep::Running
    } else if is(&["grep", "glob", "search", "find", "list"]) || name == "ls" {
        WorkStep::Searching
    } else if is(&["read", "view", "open"]) {
        WorkStep::Reading
    } else if is(&["todo", "plan", "task"]) {
        WorkStep::Planning
    } else {
        WorkStep::Thinking
    }
}

pub(crate) fn limit_reached(root: &zerohead_store::RunRoot) -> EngineError {
    EngineError::Conflict(format!(
        "The owner's message has used {} of its {} runs, and the last one is kept for the answer, \
         so nothing new starts. Tell the owner what is left. He can continue it.",
        root.used, root.allowed
    ))
}

/// A thread as its bot may know it. Nothing that is said in it is here, and no name the owner or
/// a first message gave it.
#[derive(Debug, Clone, serde::Serialize)]
pub struct ThreadLine {
    pub thread: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step: Option<WorkStep>,
    pub last_active: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub cost: String,
    /// The bot started it, and its result waits until the owner brings it over.
    pub result_waits_for_owner: bool,
    pub archived: bool,
}

/// How many threads a list has at most.
const LISTED: usize = 50;

impl Engine {
    /// `thread_list`: the bot's threads, the newest first.
    pub fn list_threads(&self, context: &RunContext, archived: bool) -> Result<Vec<ThreadLine>> {
        let db = self.inner.store.company(&context.company_id)?;
        let main = db.threads_from(&context.run_id)?;
        let threads = db.thread_views(&main, archived, LISTED)?;
        Ok(threads
            .into_iter()
            .map(|thread| {
                let wait = if thread.status == ThreadStatus::Waiting {
                    self.why_waiting(&context.company_id, &thread.task_id, now_ms())
                        .ok()
                        .flatten()
                } else {
                    None
                };
                ThreadLine {
                    state: thread_state(&thread, wait.as_ref()),
                    step: thread
                        .running
                        .as_ref()
                        .and_then(|run| self.step_of_run(run)),
                    last_active: Self::time_in_words(thread.last_at),
                    cost: thread_cost(&thread),
                    thread: thread.number,
                    result_waits_for_owner: thread.held,
                    archived: thread.archived,
                    name: thread.name,
                }
            })
            .collect())
    }

    /// Checks what a bot asks of itself, as the task it becomes.
    fn check_work(
        &self,
        db: &CompanyDb,
        context: &RunContext,
        ask: &WorkRequest,
    ) -> Result<(Option<String>, Option<String>)> {
        if let Some(project) = &ask.project_id {
            db.get_project(project)?;
        }
        let (model, effort) =
            crate::tasks::normalize_overrides(ask.model.as_deref(), ask.effort.as_deref())?;
        let agent = db.get_working_agent(&context.agent_id)?;
        self.validate_overrides(TaskKind::Work, Some(&agent), &model, &effort)?;
        Ok((model, effort))
    }

    fn start_from_chat(
        &self,
        context: &RunContext,
        ask: &WorkRequest,
        thread: bool,
    ) -> Result<StartedWork> {
        let company = &context.company_id;
        let db = self.inner.store.company(company)?;
        let (model, effort) = self.check_work(&db, context, ask)?;
        let work = NewWork {
            title: &ask.title,
            brief: &ask.brief,
            project: ask.project_id.as_ref(),
            model: model.as_deref(),
            effort: effort.as_deref(),
        };
        let made = if thread {
            db.start_thread(&context.run_id, &work)?
        } else {
            db.start_work(&context.run_id, &work)?
        };
        let made = match made {
            Ok(made) => made,
            Err(root) => {
                // Only the hold was stored, and the owner has to see it.
                self.publish_root_updates(company, &db);
                return Err(limit_reached(&root));
            }
        };
        for task in made.thread.iter().chain([&made.task]) {
            self.publish(company, Event::TaskCreated { task: task.clone() });
        }
        self.inner.wake_scheduler.notify_one();
        Ok(made)
    }

    /// `start_thread`: only from the bot's main chat.
    pub fn start_thread(&self, context: &RunContext, ask: &WorkRequest) -> Result<StartedWork> {
        self.start_from_chat(context, ask, true)
    }

    /// `start_work`: only inside a thread.
    pub fn start_work(&self, context: &RunContext, ask: &WorkRequest) -> Result<StartedWork> {
        self.start_from_chat(context, ask, false)
    }

    /// The bot does something with one of its threads from its main chat.
    pub fn control_thread(
        &self,
        context: &RunContext,
        number: i64,
        control: &ThreadControl<'_>,
    ) -> Result<Task> {
        let company = &context.company_id;
        let db = self.inner.store.company(company)?;
        let (task, ended) = match db.control_thread(&context.run_id, number, control)? {
            Ok(done) => done,
            Err(root) => {
                self.publish_root_updates(company, &db);
                return Err(limit_reached(&root));
            }
        };
        self.announce_ended(company, &db, ended);
        self.publish(company, Event::TaskUpdated { task: task.clone() });
        self.inner.wake_scheduler.notify_one();
        Ok(task)
    }

    /// The owner stops one piece of work with everything it started. Returns the conversation it
    /// belongs to and how many runs were told to stop.
    pub fn stop_work(&self, company_id: &CompanyId, work: &str) -> Result<(TaskId, usize)> {
        let db = self.inner.store.company(company_id)?;
        let (chat, _) = db.work_place(work)?;
        let ended = db.stop_work(work)?;
        let stopped = self.announce_ended(company_id, &db, ended);
        self.announce_changed_chats(company_id, &db);
        self.inner.wake_scheduler.notify_one();
        Ok((chat, stopped))
    }

    /// The owner tries failed or stopped work once more.
    pub fn retry_work(&self, company_id: &CompanyId, work: &str, key: &str) -> Result<TaskId> {
        let db = self.inner.store.company(company_id)?;
        let (chat, task) = db.work_place(work)?;
        if db.retry_work(work, key)? {
            let task = db.get_task(&task)?;
            self.publish(company_id, Event::TaskUpdated { task });
            self.announce_changed_chats(company_id, &db);
            self.inner.wake_scheduler.notify_one();
        }
        Ok(chat)
    }

    /// The bot stops waiting for a result. Nothing runs.
    pub fn dismiss_result(&self, company_id: &CompanyId, result: &str) -> Result<TaskId> {
        let db = self.inner.store.company(company_id)?;
        let (chat, _) = db.work_place(result)?;
        db.dismiss_result(result)?;
        self.announce_changed_chats(company_id, &db);
        Ok(chat)
    }

    /// Tells the apps after the owner brought something over, and lets the bot answer it.
    pub fn brought_over(&self, company_id: &CompanyId, db: &CompanyDb) {
        self.announce_changed_chats(company_id, db);
        self.inner.wake_scheduler.notify_one();
    }

    /// Lets a reply that reached its ten minutes go on as a task, once.
    pub fn continue_as_work(&self, company_id: &CompanyId, chat: &TaskId, seq: i64) -> Result<()> {
        let db = self.inner.store.company(company_id)?;
        let Some(run) = db.reply_out_of_time(chat, seq)? else {
            return Err(EngineError::Conflict(
                "This reply cannot go on as a task now. Look at the chat again.".into(),
            ));
        };
        let brief = self.unfinished(company_id, &db, &run)?;
        if let Some(made) = db.continue_as_work(&run, GO_ON_TITLE, &brief)? {
            self.publish(company_id, Event::TaskCreated { task: made.task });
            self.announce_changed_chats(company_id, &db);
            self.inner.wake_scheduler.notify_one();
        }
        Ok(())
    }

    /// What a reply was asked and what it wrote before its time ran out, as a task.
    fn unfinished(&self, company_id: &CompanyId, db: &CompanyDb, run: &RunId) -> Result<String> {
        let read = db.chat_for_run(run)?;
        let mut brief = "The owner asked for this in your chat, and your reply ran out of its ten \
                         minutes. Do the work here and answer with the result, which goes back to \
                         that chat.\n\n## The messages\n"
            .to_owned();
        for line in &read.inputs {
            let text = if line.entry.kind == BotEntryKind::Owner {
                line.text.trim().to_owned()
            } else {
                quote_memory(&line.text)
            };
            let _ = write!(brief, "\n{text}\n");
        }
        let said: Vec<String> = self
            .read_run_log(company_id, run, 0)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|entry| match entry.event {
                RunEvent::Text { text } if !text.trim().is_empty() => Some(text),
                _ => None,
            })
            .collect();
        if !said.is_empty() {
            let said = said.join("\n\n");
            let chars = said.chars().count();
            // The end is where it was when the time ran out.
            let kept: String = said
                .chars()
                .skip(chars.saturating_sub(SO_FAR_CHARS))
                .collect();
            let _ = write!(
                brief,
                "\n## What you wrote so far\n\nIt is not finished. Check it before you use it.\n\n{}\n",
                quote_memory(&kept)
            );
        }
        Ok(brief)
    }

    /// Tells the apps which conversations changed with something else, such as the end of a run.
    pub(crate) fn announce_changed_chats(&self, company_id: &CompanyId, db: &CompanyDb) {
        match db.take_changed_chats() {
            Ok(chats) => {
                for chat in chats {
                    self.announce_chat(company_id, &chat);
                }
            }
            Err(error) => {
                tracing::warn!(company = %company_id, %error, "could not announce changed chats");
            }
        }
    }

    /// Settles work that ended without being noticed, and says once when some does not end. It
    /// starts no run by itself: at most it gives a finished result back.
    pub(crate) fn sweep_work(&self, company_id: &CompanyId, db: &CompanyDb, now: i64) {
        if let Err(error) = db.sweep_work(now) {
            tracing::error!(company = %company_id, %error, "could not look after the work of chats");
        }
    }

    /// What a run does, for the card about it. `None` when it is not going.
    pub fn step_of_run(&self, run: &RunId) -> Option<WorkStep> {
        lock(&self.inner.active).get(run).map(|run| run.step)
    }

    /// The same for a bot's own line, and whether it asks another bot.
    pub fn doing_of_run(&self, run: &RunId) -> Option<(WorkStep, bool)> {
        lock(&self.inner.active)
            .get(run)
            .map(|run| (run.step, run.asking))
    }

    /// Remembers what a run does now, and tells the apps now and then: the bot's line, and the card
    /// when it is work of a chat.
    pub(crate) fn note_step(&self, context: &RunContext, db: &CompanyDb, tool: &str) {
        let step = step_of(tool);
        let asking = tool.ends_with("ask_bot");
        let now = now_ms();
        {
            let mut active = lock(&self.inner.active);
            let Some(run) = active.get_mut(&context.run_id) else {
                return;
            };
            (run.step, run.asking) = (step, asking);
            if run.told == (step, asking) || now - run.step_told < STEP_EVERY_MS {
                return;
            }
            run.told = (step, asking);
            run.step_told = now;
        }
        self.announce_bot(&context.company_id, &context.agent_id);
        let Some(task) = &context.task_id else { return };
        match db.chats_of_work(task) {
            Ok(chats) => {
                for chat in chats {
                    self.publish_chat_of(&context.company_id, &Place::chat(chat));
                }
            }
            Err(error) => tracing::warn!(%error, "could not say what the work of a chat does"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_step_is_a_fixed_word_whatever_the_tool_is_called() {
        for (tool, step) in [
            ("Read", WorkStep::Reading),
            ("Grep", WorkStep::Searching),
            ("MultiEdit", WorkStep::Writing),
            ("apply_patch", WorkStep::Writing),
            ("Bash", WorkStep::Running),
            ("shell", WorkStep::Running),
            ("WebSearch", WorkStep::LookingUp),
            ("mcp__zerohead__browser_open", WorkStep::Browsing),
            ("mcp__zerohead__x_mail_send", WorkStep::UsingApp),
            ("mcp__zerohead__memory_write", WorkStep::Remembering),
            ("mcp__zerohead__task_create", WorkStep::Planning),
            ("something new", WorkStep::Thinking),
        ] {
            assert_eq!(step_of(tool), step, "{tool}");
        }
    }
}
