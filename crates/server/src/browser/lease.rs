//! A run owns the browser between calls. Agent calls never queue. An owner can interrupt
//! a call and take its permit without cancelling the run itself.

use std::sync::{Arc, Weak};

use tokio::sync::{OwnedSemaphorePermit, Semaphore, oneshot};
use tokio_util::sync::CancellationToken;
use zerohead_core::{AgentId, BrowserTakeoverState, RunId, TaskId};
use zerohead_engine::RunContext;

use super::CompanyBrowserState;

const BUSY: &str = "The managed browser is in use by another run. Try again later.";
pub(super) const ENDED: &str = "This run has ended. It can no longer use the browser.";
pub(super) const IN_USE: &str = "A browser action is in progress. Try again shortly.";
pub(super) const STOPPED: &str = "The owner stopped the browser.";
pub(super) const TAKEN: &str = "The owner took over the browser. Wait for handback.";
pub(super) const OPEN_FIRST: &str = "Open the page first with browser_open, then try again.";

pub(super) struct Holder {
    pub run: RunId,
    pub agent: AgentId,
    pub task: Option<TaskId>,
    conversation: Option<TaskId>,
    end: CancellationToken,
}

pub(super) struct Lease {
    // Cancellation itself releases the lease. Keep the last identity for the tabs, even
    // after a normal finish: a follow-up run may be answering a question or approval.
    pub last: Option<Holder>,
    pub reset_tabs: bool,
    operation: Arc<Semaphore>,
    interrupt: Option<oneshot::Sender<&'static str>>,
    owner_waiting: Weak<()>,
}

pub(super) struct OwnerRequest {
    operation: Arc<Semaphore>,
    // Dropping a disconnected request must also lift its block on new calls.
    _waiting: Arc<()>,
}

impl OwnerRequest {
    pub async fn acquire(self) -> Result<OwnedSemaphorePermit, &'static str> {
        self.operation.acquire_owned().await.map_err(|_| ENDED)
    }
}

impl Default for Lease {
    fn default() -> Self {
        Self {
            last: None,
            reset_tabs: false,
            operation: Arc::new(Semaphore::new(1)),
            interrupt: None,
            owner_waiting: Weak::new(),
        }
    }
}

impl Lease {
    pub fn active(&self) -> Option<&Holder> {
        self.last.as_ref().filter(|h| !h.end.is_cancelled())
    }

    pub fn try_operation(&self) -> Result<OwnedSemaphorePermit, &'static str> {
        if self.owner_waiting.upgrade().is_some() {
            return Err(IN_USE);
        }
        self.operation
            .clone()
            .try_acquire_owned()
            .map_err(|_| IN_USE)
    }

    pub fn listen(&mut self) -> oneshot::Receiver<&'static str> {
        let (tx, rx) = oneshot::channel();
        self.interrupt = Some(tx);
        rx
    }

    pub fn interrupt(&mut self, reason: &'static str) -> OwnerRequest {
        let waiting = self.owner_waiting.upgrade().unwrap_or_default();
        self.owner_waiting = Arc::downgrade(&waiting);
        if let Some(tx) = self.interrupt.take() {
            let _ = tx.send(reason);
        }
        OwnerRequest {
            operation: self.operation.clone(),
            _waiting: waiting,
        }
    }

    pub fn shutdown(&mut self) {
        self.operation.close();
        if let Some(holder) = self.last.take() {
            holder.end.cancel();
        }
    }
}

impl CompanyBrowserState {
    pub(super) fn enter(
        &mut self,
        context: &RunContext,
        conversation: Option<&TaskId>,
        approved_call: bool,
        run_end: impl FnOnce() -> Option<CancellationToken>,
    ) -> Result<(OwnedSemaphorePermit, CancellationToken), &'static str> {
        if let Some(holder) = self.lease.active()
            && holder.run != context.run_id
        {
            return Err(BUSY);
        }
        // The owner may still be signing in after the requesting run finished.
        if self.takeover_state != BrowserTakeoverState::None {
            return Err(
                "Browser session is paused for human takeover; wait until the owner hands control back.",
            );
        }
        let permit = self.lease.try_operation()?;
        let changed = if let Some(last) = &self.lease.last {
            if last.run == context.run_id {
                if last.end.is_cancelled() {
                    return Err(ENDED);
                }
                return Ok((permit, last.end.clone()));
            }
            conversation.is_none() || last.conversation.as_ref() != conversation
        } else {
            false
        };
        if changed && approved_call {
            return Err(OPEN_FIRST);
        }
        let end = run_end().filter(|t| !t.is_cancelled()).ok_or(ENDED)?;
        if self.lease.last.is_some() {
            self.lease.reset_tabs |= changed;
            self.retire_view();
        }
        self.lease.last = Some(Holder {
            run: context.run_id.clone(),
            agent: context.agent_id.clone(),
            task: context.task_id.clone(),
            conversation: conversation.cloned(),
            end: end.clone(),
        });
        Ok((permit, end))
    }

    pub(super) fn idle(&self) -> bool {
        self.lease.active().is_none()
            && self.watchers.is_empty()
            && self.takeover_state == BrowserTakeoverState::None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser::BrowserRuntime;
    use futures_util::StreamExt;
    use zerohead_core::{BrowserConfig, BrowserPolicy, CompanyId};

    fn run() -> RunContext {
        RunContext {
            thread: None,
            cause: Arc::new(zerohead_store::RunCause {
                root_id: "root".into(),
                origin: "assignment".into(),
                purpose: "work".into(),
                rate_class: "automatic".into(),
                parent_run_id: None,
                chain_id: None,
                origin_chat_id: None,
                origin_chat_generation: None,
                final_answer: false,
            }),
            company_id: CompanyId::new(),
            run_id: RunId::new(),
            agent_id: AgentId::new(),
            task_id: Some(TaskId::new()),
            source_note_path: None,
            cwd: None,
        }
    }

    #[test]
    fn same_agent_different_runs_and_delayed_cleanup() {
        let mut st = CompanyBrowserState::default();
        let a = run();
        let b = RunContext {
            thread: None,
            run_id: RunId::new(),
            ..a.clone()
        };
        let end = CancellationToken::new();
        let call = st
            .enter(&a, a.task_id.as_ref(), false, || Some(end.clone()))
            .unwrap();
        assert_eq!(
            st.enter(&b, b.task_id.as_ref(), false, || unreachable!())
                .unwrap_err(),
            BUSY
        );
        assert_eq!(st.lease.try_operation().unwrap_err(), IN_USE);
        end.cancel();
        assert!(st.lease.active().is_none());
        // Don't enter until the cancelled operation has actually dropped its permit.
        assert_eq!(
            st.enter(&b, b.task_id.as_ref(), false, || unreachable!())
                .unwrap_err(),
            IN_USE
        );
        drop(call);
        drop(
            st.enter(&b, b.task_id.as_ref(), true, || {
                Some(CancellationToken::new())
            })
            .unwrap(),
        );
        assert!(!st.lease.reset_tabs);
        end.cancel();
        assert_eq!(st.lease.active().unwrap().run, b.run_id);
        st.lease.shutdown();
        assert!(st.lease.active().is_none());
    }

    #[test]
    fn no_key_is_private_to_one_run() {
        let mut st = CompanyBrowserState::default();
        let a = run();
        let b = RunContext {
            thread: None,
            run_id: RunId::new(),
            ..a.clone()
        };
        assert_eq!(st.enter(&a, None, false, || None).unwrap_err(), ENDED);
        let (_, end) = st
            .enter(&a, None, false, || Some(CancellationToken::new()))
            .unwrap();
        drop(st.enter(&a, None, false, || unreachable!()).unwrap());
        assert!(!st.lease.reset_tabs);
        end.cancel();
        assert_eq!(
            st.enter(&b, None, true, || unreachable!()).unwrap_err(),
            OPEN_FIRST
        );
        drop(
            st.enter(&b, None, false, || Some(CancellationToken::new()))
                .unwrap(),
        );
        assert!(st.lease.reset_tabs);
    }

    #[tokio::test]
    async fn idle_reaper_skips_a_lease_until_its_run_ends() {
        let home = tempfile::tempdir().unwrap();
        let runtime = BrowserRuntime::new(
            home.path().into(),
            BrowserConfig {
                idle_shutdown_secs: 0,
                ..Default::default()
            },
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let cdp = tokio::spawn(async move {
            let mut ws = tokio_tungstenite::accept_async(listener.accept().await.unwrap().0)
                .await
                .unwrap();
            // This idle browser receives just Browser.close.
            ws.next().await.unwrap().unwrap()
        });
        let a = run();
        let cid = &a.company_id;
        runtime
            .manager()
            .attach_cdp_session(cid.as_str(), &url, BrowserPolicy::default())
            .await
            .unwrap();
        let (_, end) = runtime
            .companies
            .lock()
            .await
            .entry(cid.clone())
            .or_default()
            .enter(&a, a.task_id.as_ref(), false, || {
                Some(CancellationToken::new())
            })
            .unwrap();
        assert!(runtime.reap_idle_sessions().await.is_empty());
        end.cancel();
        assert_eq!(
            runtime.reap_idle_sessions().await,
            std::slice::from_ref(cid)
        );
        assert!(
            cdp.await
                .unwrap()
                .to_text()
                .unwrap()
                .contains("Browser.close")
        );
    }
}
