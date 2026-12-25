//! Only the visible conversation suppresses alerts. Subscribe before fetching its
//! current reply, so text written during that fetch cannot fall between the two.
use zerohead_core::{BotChatsLiveResult, BotChatsLookingParams, CompanyId, RunId, TaskId};

use super::{Ask, Chats, Facts, Got, Step, new_key};

const RENEW_MS: i64 = 25_000;

#[derive(Debug, Default, Clone)]
pub(super) struct Looking {
    task: Option<TaskId>,
    pending: Option<String>,
    renew_at: i64,
}

#[derive(Debug, Default, Clone)]
pub(super) struct Live {
    run: Option<RunId>,
    pub text: String,
    pending: Option<String>,
    // Highest end seen while filling a gap.
    through: u64,
    started: bool,
}

impl Live {
    fn offset(&self) -> u64 {
        self.text.len() as u64
    }

    fn fetch(&mut self, task: &TaskId) -> Option<Ask> {
        let run = self.run.clone()?;
        if self.pending.is_some() {
            return None;
        }
        let key = new_key();
        self.pending = Some(key.clone());
        self.started = true;
        Some(Ask::Live {
            task: task.clone(),
            run,
            offset: self.offset(),
            key,
        })
    }

    fn append(&mut self, text: &str, end: u64) -> bool {
        if end <= self.offset() {
            return true;
        }
        let remaining = end - self.offset();
        let Some(start) = (text.len() as u64).checked_sub(remaining) else {
            return false;
        };
        let Some(tail) = text.get(start as usize..) else {
            return false;
        };
        self.text.push_str(tail);
        true
    }

    fn received(
        &mut self,
        task: &TaskId,
        key: &str,
        offset: u64,
        part: Option<BotChatsLiveResult>,
    ) -> Option<Ask> {
        if self.pending.as_deref() != Some(key) {
            return None;
        }
        self.pending = None;
        let part = part?;
        if offset.checked_add(part.text.len() as u64) != Some(part.seq)
            || !self.append(&part.text, part.seq)
        {
            return None;
        }
        // A gap arriving during the fetch needs one catch-up even if that
        // page was empty. A broken empty page alone must never cause a loop.
        if self.offset() > offset && part.more {
            return self.fetch(task);
        }
        if self.through > self.offset() {
            self.through = 0;
            return self.fetch(task);
        }
        None
    }
}

impl Chats {
    pub(crate) fn looking(&mut self, shown: bool, live: bool, now: i64) -> Vec<Ask> {
        let task = self
            .open
            .as_ref()
            .filter(|o| shown && o.gone.is_none())
            .and_then(|o| o.task.clone());
        let changed = self.looking.task != task;
        if self.looking.pending.is_some()
            || (!changed && (task.is_none() || now < self.looking.renew_at))
        {
            return Vec::new();
        }
        let key = new_key();
        self.looking = Looking {
            task: task.clone(),
            pending: Some(key.clone()),
            renew_at: now + RENEW_MS,
        };
        if changed && let Some(open) = self.open.as_mut() {
            open.live = Live::default();
        }
        vec![Ask::Looking {
            live: live && task.is_some(),
            task,
            key,
        }]
    }

    pub(crate) fn end_looking(&self, company: &CompanyId) -> Option<BotChatsLookingParams> {
        self.looking.task.as_ref()?;
        Some(BotChatsLookingParams {
            company_id: company.clone(),
            task_id: None,
            live: false,
        })
    }

    pub(super) fn lost_subscription(&mut self) {
        self.looking = Looking::default();
        if let Some(open) = self.open.as_mut() {
            open.live = Live::default();
        }
    }

    pub(super) fn track_reply(&mut self, facts: &Facts<'_>) -> Option<Ask> {
        if !facts.parity() || !facts.connected || self.looking.pending.is_some() {
            return None;
        }
        let open = self.open.as_mut()?;
        let task = open.task.as_ref()?;
        if self.looking.task.as_ref() != Some(task) {
            return None;
        }
        let run = open.chat.as_ref()?.reply.as_ref().map(|r| r.id.clone());
        if open.live.run != run {
            open.live = Live {
                run,
                ..Live::default()
            };
        }
        if open.live.started {
            None
        } else {
            open.live.fetch(task)
        }
    }

    pub(crate) fn delta(&mut self, task: &TaskId, run: &RunId, end: u64, text: &str) -> Vec<Ask> {
        let Some(open) = self.open.as_mut().filter(|o| {
            o.task.as_ref() == Some(task)
                && o.live.run.as_ref() == Some(run)
                && o.chat
                    .as_ref()
                    .and_then(|c| c.reply.as_ref())
                    .is_some_and(|r| &r.id == run)
        }) else {
            return Vec::new();
        };
        let live = &mut open.live;
        live.through = live.through.max(end);
        if live.append(text, end) {
            return Vec::new();
        }
        live.fetch(task).into_iter().collect()
    }

    pub(super) fn stream_answer(&mut self, ask: &Ask, got: Option<Got>) -> Step {
        match ask {
            Ask::Looking { key, .. } if self.looking.pending.as_ref() == Some(key) => {
                self.looking.pending = None;
            }
            Ask::Live {
                task, key, offset, ..
            } => {
                let part = match got {
                    Some(Got::Live(part)) => Some(part),
                    _ => None,
                };
                if let Some(open) = self.open.as_mut().filter(|o| o.task.as_ref() == Some(task))
                    && let Some(next) = open.live.received(task, key, *offset, part)
                {
                    return Step::ask(next);
                }
            }
            _ => {}
        }
        Step::default()
    }
}
