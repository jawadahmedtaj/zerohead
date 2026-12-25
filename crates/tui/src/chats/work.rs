//! A card groups what one answer started. Only the owner's explicit Bring over reads
//! words from another thread. A card needs just the facts supplied with the entries.
use zerohead_core::{
    AgentId, BotChatsSettingsParams, BotEntry, BotEntryKind, BotWait, BotWork, RunStatus, TaskId,
    ThreadState, ThreadsReturn, WorkAnswer, WorkStep,
};

use super::forms::{Act, Item, Over, item, settings};
use super::{Ask, Chats, Facts, Outside, new_key};

pub(super) fn finished_answer(entry: &BotEntry) -> bool {
    let succeeded = |run: &zerohead_core::BotRun| run.status == RunStatus::Succeeded;
    match entry.kind {
        BotEntryKind::Reply => entry.run.as_ref().is_none_or(succeeded),
        BotEntryKind::Result => entry.run.as_ref().is_some_and(succeeded),
        _ => false,
    }
}

pub(super) fn step_words(step: WorkStep) -> &'static str {
    match step {
        WorkStep::Reading => "Reading",
        WorkStep::Searching => "Searching",
        WorkStep::Writing => "Writing",
        WorkStep::Running => "Using the computer",
        WorkStep::Browsing => "Browsing",
        WorkStep::LookingUp => "Looking something up",
        WorkStep::UsingApp => "Using a connected app",
        WorkStep::Remembering => "Checking memory",
        WorkStep::Planning => "Planning",
        WorkStep::Thinking => "Thinking",
    }
}

pub(super) fn title(work: &BotWork) -> String {
    match (&work.thread, &work.task) {
        (Some(thread), _) => thread.title.clone(),
        (_, Some(task)) => format!("Task {} · {}", task.number, task.title),
        _ => "Work".into(),
    }
}

pub(super) fn returns(agent: &AgentId, always: bool, facts: &Facts<'_>) -> Item {
    let setting = if always {
        ThreadsReturn::Ask
    } else {
        ThreadsReturn::Always
    };
    let ask = Ask::Settings(BotChatsSettingsParams {
        threads_return: Some(setting),
        ..settings(facts.company_id, agent)
    });
    if always {
        item(
            'i',
            "Turn off automatic answers from threads",
            Act::Do(Box::new(ask)),
        )
    } else {
        item(
            'i',
            "Always do this · bring final answers over",
            Act::Show(Box::new(Over::confirm(
                ask,
                "Always bring final answers over?",
                "For threads this bot starts, the final answer goes to its main chat and the bot replies. The talk stays in the thread. Failed, partial or long answers still wait for you.",
                "Always do this",
                "Saving…",
            ))),
        )
    }
}

impl Chats {
    pub(super) fn bring_form(
        &mut self,
        task: TaskId,
        text: String,
        last: Option<i64>,
        facts: &Facts<'_>,
    ) {
        let Some(chat) = self
            .open
            .as_ref()
            .and_then(|o| o.chat.as_ref())
            .filter(|c| c.task_id == task)
        else {
            return;
        };
        let id = chat
            .work
            .as_ref()
            .filter(|work| facts.work() && work.held)
            .and_then(|work| work.id.clone());
        self.over = Some(Over::bring(task, text, last, id));
    }

    // An older card can be many pages back. A thread's current line comes with the list.
    pub(super) fn current_work(&self, work: &BotWork) -> BotWork {
        let Some((_, thread)) = work.thread.as_ref().and_then(|t| self.thread(&t.task_id)) else {
            return work.clone();
        };
        let mut row = thread.work.as_deref().unwrap_or(work).clone();
        row.thread.clone_from(&work.thread);
        if let Some(place) = &mut row.thread {
            place.title.clone_from(&thread.title);
        }
        row.state = thread.state;
        row.wait.clone_from(&thread.wait);
        row.cost_e7 = thread.cost_e7;
        row.unpriced = thread.unpriced;
        if !row.held {
            if thread.brought {
                row.answer = Some(WorkAnswer::Brought);
            } else if row.answer == Some(WorkAnswer::Brought) {
                row.answer = None;
            }
        }
        row
    }

    pub(super) fn work_menu(&self, rows: &[BotWork], facts: &Facts<'_>) -> Option<Over> {
        let open = self.open.as_ref()?;
        let mut menus = rows.iter().map(|row| {
            let row = self.current_work(row);
            let name = title(&row);
            let items = self.work_items(&row, &open.agent, facts);
            (name.clone(), Over::menu(name, items))
        });
        if rows.len() == 1 {
            return menus.next().map(|(_, menu)| menu);
        }
        let choices = menus
            .enumerate()
            .map(|(at, (name, menu))| {
                let key = char::from_digit((at + 1) as u32, 10).unwrap_or('·');
                item(key, name, Act::Show(Box::new(menu)))
            })
            .collect();
        Some(Over::menu("Threads and work", choices))
    }

    pub(super) fn work_items(
        &self,
        row: &BotWork,
        agent: &AgentId,
        facts: &Facts<'_>,
    ) -> Vec<Item> {
        let mut items = Vec::new();
        let thread = row.thread.as_ref().map(|thread| &thread.task_id);
        if let Some(task) = thread {
            items.push(item(
                'o',
                "Open the thread",
                Act::OpenThread(agent.clone(), task.clone()),
            ));
        }
        if let Some(task) = &row.task {
            items.push(item(
                'O',
                format!("Open task {}", task.number),
                Act::Outside(Box::new(Outside::Task(task.id.clone()))),
            ));
        }
        if row.archived || self.is_closed() {
            return items;
        }
        let do_it = |ask| Act::Do(Box::new(ask));
        if let Some(BotWait::RunLimit { root }) = &row.wait
            && let Some(task) = thread.or_else(|| self.active_task())
        {
            items.push(item(
                'c',
                "Continue · allow 12 more",
                do_it(Ask::Continue {
                    task: task.clone(),
                    root: root.id.clone(),
                    revision: root.revision,
                }),
            ));
        }
        if matches!(
            row.state,
            ThreadState::Working | ThreadState::Waiting | ThreadState::Needs
        ) {
            let stop = if let Some(task) = thread {
                Some(Over::stop(task.clone(), None))
            } else {
                row.id.as_ref().map(|id| {
                    Over::confirm(
                        Ask::StopWork(id.clone()),
                        "Stop this work?",
                        "This stops the task and everything it started. The conversation stays.",
                        "Stop work",
                        "Stopping…",
                    )
                })
            };
            if let Some(stop) = stop {
                items.push(item('x', "Stop…", Act::Show(Box::new(stop))));
            }
        }
        if let Some(id) = row.id.as_ref().filter(|_| row.can_retry) {
            items.push(item(
                'y',
                "Try again",
                do_it(Ask::RetryWork {
                    work: id.clone(),
                    key: new_key(),
                }),
            ));
        } else if row.state == ThreadState::Failed
            && let Some(task) = thread
            && let Some((_, t)) = self.thread(task)
            && t.work
                .as_ref()
                .is_none_or(|w| w.state != ThreadState::Failed)
        {
            items.push(item(
                'y',
                "Try the reply again",
                do_it(Ask::Retry {
                    task: task.clone(),
                    seq: t.last_seq,
                    key: new_key(),
                }),
            ));
        }
        if let Some(task) = thread
            && (row.held || row.state == ThreadState::Done)
        {
            items.push(item(
                'b',
                "Bring over…",
                do_it(Ask::LastReply { task: task.clone() }),
            ));
        }
        if row.held
            && let Some(id) = &row.id
        {
            items.push(item(
                'd',
                "Dismiss · no reply",
                do_it(Ask::Dismiss(id.clone())),
            ));
        }
        if thread.is_some()
            && row.id.is_some()
            && let Some(bot) = self.bot(agent)
        {
            items.push(returns(
                agent,
                bot.threads_return == ThreadsReturn::Always,
                facts,
            ));
        }
        items
    }
}
