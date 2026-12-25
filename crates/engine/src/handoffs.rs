//! Bots that ask each other for work (`plan/51` §5, API level 78). The store decides everything in
//! one transaction (`company/asks.rs`). This tells the apps, cancels runs that ended with a
//! request, and wakes the scheduler.

use zerohead_core::{
    Actor, Approval, ApprovalId, AskDecision, CompanyId, Event, HandoffMode, HandoffSettings, Task,
};
use zerohead_store::{AskOutcome, AskedBot, CompanyDb, NewAsk};

use crate::{AgentId, Engine, EngineError, Result, RunContext};

impl Engine {
    /// `ask_bot`: a run asks another bot for work. Without the owner's yes only the question is
    /// there, and nothing runs.
    pub fn ask_bot(&self, context: &RunContext, ask: &NewAsk<'_>) -> Result<AskedBot> {
        let company = &context.company_id;
        let db = self.inner.store.company(company)?;
        let asked = match db.ask_bot(&context.run_id, ask)? {
            Ok(asked) => asked,
            Err(root) => {
                // Only the hold was stored, and the owner has to see it.
                self.publish_root_updates(company, &db);
                return Err(crate::chat_work::limit_reached(&root));
            }
        };
        match &asked.outcome {
            AskOutcome::Sent(task) => self.publish(
                company,
                Event::TaskCreated {
                    task: Task::clone(task),
                },
            ),
            AskOutcome::Asked(approval) => self.announce_requested(company, &db, approval),
        }
        self.announce_changed_chats(company, &db);
        self.inner.wake_scheduler.notify_one();
        Ok(asked)
    }

    /// The owner's answer to whether one bot may ask another. The same answer twice changes
    /// nothing.
    pub fn decide_ask(
        &self,
        company_id: &CompanyId,
        id: &ApprovalId,
        decision: AskDecision,
    ) -> Result<Approval> {
        let db = self.inner.store.company(company_id)?;
        let before = db.handoff_settings()?.revision;
        let waiting = db.get_approval(id)?;
        let (approval, task, done) = match db.decide_ask(id, decision, &Actor::User.to_string())? {
            Ok(decided) => decided,
            Err(root) => {
                self.publish_root_updates(company_id, &db);
                return Err(EngineError::Conflict(format!(
                    "The bots worked {} times on your message, which is the limit. Press Continue \
                     there first, or say No.",
                    root.used
                )));
            }
        };
        if waiting.status == approval.status {
            return Ok(approval);
        }
        if let Some(task) = task {
            self.publish(company_id, Event::TaskCreated { task });
        }
        self.publish(
            company_id,
            Event::ApprovalDecided {
                approval: approval.clone(),
            },
        );
        if let Ok(item) = db.automation_inbox(id) {
            self.publish(
                company_id,
                Event::InboxUpdated {
                    item: Box::new(item),
                },
            );
        }
        if approval.blocked_task
            && let Some(task) = &approval.task_id
            && let Ok(task) = db.get_task(task)
        {
            self.publish(company_id, Event::TaskUpdated { task });
        }
        // The task that asked waited for nothing but this answer.
        if let Some((task, comment)) = done {
            self.publish(company_id, Event::TaskUpdated { task });
            self.publish(company_id, Event::CommentCreated { comment });
        }
        self.settings_moved(company_id, &db, before);
        self.announce_changed_chats(company_id, &db);
        self.inner.wake_scheduler.notify_one();
        Ok(approval)
    }

    /// The owner stops a request with everything it started.
    pub fn stop_ask(&self, company_id: &CompanyId, handoff: &str) -> Result<()> {
        let db = self.inner.store.company(company_id)?;
        let ended = db.stop_ask(handoff)?;
        self.announce_ended(company_id, &db, ended);
        self.announce_changed_chats(company_id, &db);
        self.inner.wake_scheduler.notify_one();
        Ok(())
    }

    /// Who may ask whom, and whether all of it is paused.
    pub fn configure_handoffs(
        &self,
        company_id: &CompanyId,
        mode: Option<HandoffMode>,
        paused: Option<bool>,
        expected_revision: i64,
    ) -> Result<HandoffSettings> {
        let db = self.inner.store.company(company_id)?;
        let settings = db.configure_handoffs(mode, paused, expected_revision)?;
        self.settings_moved(company_id, &db, expected_revision);
        // Results that waited went back.
        self.announce_changed_chats(company_id, &db);
        self.inner.wake_scheduler.notify_one();
        Ok(settings)
    }

    /// Takes **Always allow** back for one pair. Work that was started goes on.
    pub fn revoke_handoff_pair(
        &self,
        company_id: &CompanyId,
        from: &AgentId,
        to: &AgentId,
        expected_revision: i64,
    ) -> Result<HandoffSettings> {
        let db = self.inner.store.company(company_id)?;
        let settings = db.revoke_handoff_pair(from, to, expected_revision)?;
        self.settings_moved(company_id, &db, expected_revision);
        Ok(settings)
    }

    fn settings_moved(&self, company_id: &CompanyId, db: &CompanyDb, before: i64) {
        match db.handoff_settings() {
            Ok(now) if now.revision != before => self.publish(
                company_id,
                Event::HandoffsSettingsChanged {
                    revision: now.revision,
                },
            ),
            Ok(_) => {}
            Err(error) => {
                tracing::warn!(company = %company_id, %error, "could not announce a setting");
            }
        }
    }
}
