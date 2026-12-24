//! Independently metered, single-attempt inspector. No agent, task, wakeup,
//! normal MCP identity, session resume, retry or fallback is created here.
use crate::{Engine, EngineError, Result, budgets, usage};
use std::{
    path::PathBuf,
    sync::{Arc, atomic::Ordering},
    time::Duration,
};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use zerohead_core::*;
use zerohead_runner::{McpEndpoint, RunHandle, operator as runner};
use zerohead_store::CompanyDb;

pub const TIMEOUT: Duration = Duration::from_secs(45);
const MAX_TEXT: usize = 32768;

fn unavailable() -> EngineError {
    EngineError::Conflict(
        "Operator unavailable. Check configuration, holds and usage limits.".into(),
    )
}

pub struct Turn {
    engine: Engine,
    db: Arc<CompanyDb>,
    company: CompanyId,
    id: String,
    config: OperatorConfig,
    deadline: Instant,
    meter: Meter,
    settled: bool,
}

impl Drop for Turn {
    fn drop(&mut self) {
        if !self.settled {
            // A dropped future must not leave an in-flight slot until restart.
            self.settle(RunOutcome::Cancelled);
        }
        self.engine.inner.operators.fetch_sub(1, Ordering::AcqRel);
    }
}

impl Engine {
    pub fn check_operator(&self, c: &OperatorConfig) -> Result<PathBuf> {
        if !runner::validate(c) {
            return Err(EngineError::Invalid(
                "Select Pi with openrouter/vendor/model and 1–240 turns per hour.".into(),
            ));
        }
        let h = self
            .inner
            .store
            .harness_connection(AdapterKind::Pi)?
            .ok_or_else(unavailable)?;
        let path = PathBuf::from(h.path);
        if !runner::valid_version(&h.version)
            || !runner::supported_path(&path)
            || (self.inner.config.openrouter_key)()
                .map_err(|_| unavailable())?
                .is_none()
        {
            return Err(unavailable());
        }
        Ok(path)
    }
    fn operator_policy(
        &self,
        c: &OperatorConfig,
        company: &CompanyId,
        db: &CompanyDb,
    ) -> Result<()> {
        let now = now_ms();
        if self.start_blocked()
            || self.inner.stop.is_cancelled()
            || !c.enabled
            || self.inner.store.operator_config()? != *c
            || self.fault_in(company, db)?.is_some()
            || self.usage_hold(AdapterKind::Pi, now)?.is_some()
            || self
                .list_usage_windows()?
                .iter()
                .any(|w| w.adapter == AdapterKind::Pi && usage::holds(w, now))
            || self
                .inner
                .store
                .list_adapter_cooldowns(now)?
                .iter()
                .any(|x| x.adapter == AdapterKind::Pi)
        {
            return Err(unavailable());
        }
        self.inner.store.get_company(company)?;
        db.company_settings()?;
        Ok(())
    }
    pub async fn reserve_operator(
        &self,
        c: OperatorConfig,
        company: &CompanyId,
        id: String,
    ) -> Result<Turn> {
        let _pass = self.inner.tick_lock.lock().await;
        if !c.enabled {
            return Err(unavailable());
        }
        self.check_operator(&c)?;
        let db = self.inner.store.company(company)?;
        self.operator_policy(&c, company, &db)?;
        // The place kept for the owner's messages is neither used nor taken away by a turn.
        if self.normal_runs_going() >= self.max_runs() {
            return Err(unavailable());
        }
        let now = now_ms();
        let (_, from, to) = budgets::month_bounds(now);
        let mut reservation = DEFAULT_RESERVATION_E7;
        for b in db
            .list_budgets()?
            .into_iter()
            .filter(|b| b.scope == BudgetScope::Company)
        {
            if !matches!(
                budgets::judge(&b, db.budget_position(None, from, to)?),
                zerohead_store::BudgetRoom::Free
            ) {
                return Err(unavailable());
            }
            reservation = b.reservation_e7;
        }
        self.inner
            .store
            .reserve_operator(&c, company, &id, now, reservation)?;
        self.inner.operators.fetch_add(1, Ordering::AcqRel);
        Ok(Turn {
            engine: self.clone(),
            db,
            company: company.clone(),
            id,
            config: c,
            deadline: Instant::now() + TIMEOUT,
            meter: Meter::default(),
            settled: false,
        })
    }
}

impl Turn {
    pub fn deadline(&self) -> Instant {
        self.deadline
    }
    pub async fn run(
        mut self,
        mcp: McpEndpoint,
        prompt: String,
        cancel: CancellationToken,
        mut delta: impl FnMut(String),
    ) -> std::result::Result<String, RunOutcome> {
        let result = self.attempt(&mcp, prompt, &cancel, &mut delta).await;
        cancel.cancel();
        let outcome = result
            .as_ref()
            .err()
            .copied()
            .unwrap_or(RunOutcome::Succeeded);
        if !self.settle(outcome) {
            return Err(RunOutcome::Failed);
        }
        result
    }

    fn settle(&mut self, outcome: RunOutcome) -> bool {
        self.settled = true;
        if self
            .engine
            .inner
            .store
            .settle_operator(&self.id, outcome, self.meter.usage.take())
            .is_err()
        {
            self.engine.raise_spend_fault(
                &self.company,
                &self.db,
                None,
                "Operator spend could not be settled.".into(),
            );
            return false;
        }
        true
    }

    async fn attempt(
        &mut self,
        mcp: &McpEndpoint,
        prompt: String,
        cancel: &CancellationToken,
        delta: &mut impl FnMut(String),
    ) -> std::result::Result<String, RunOutcome> {
        use RunOutcome::*;
        let path = self
            .engine
            .check_operator(&self.config)
            .map_err(|_| Failed)?;
        let mut probe = runner::probe(&path).map_err(|_| Failed)?;
        let stop = self.engine.inner.stop.clone();
        loop {
            match self
                .meter
                .next(&mut probe, cancel, &stop, self.deadline)
                .await?
            {
                RunEvent::Finished {
                    outcome: Succeeded, ..
                } => break,
                RunEvent::Finished { .. } => return Err(Failed),
                _ => {}
            }
        }
        self.engine
            .operator_policy(&self.config, &self.company, &self.db)
            .map_err(|_| Failed)?;
        let key = (self.engine.inner.config.openrouter_key)()
            .map_err(|_| Failed)?
            .ok_or(Failed)?;
        if prompt.contains(key.as_str())
            || self
                .engine
                .check_operator(&self.config)
                .map_err(|_| Failed)?
                != path
        {
            return Err(Failed);
        }
        if cancel.is_cancelled() || stop.is_cancelled() {
            return Err(Cancelled);
        }
        if Instant::now() >= self.deadline {
            return Err(TimedOut);
        }
        let mut run = runner::start(
            &path,
            &self.config,
            &key,
            mcp,
            prompt,
            self.deadline.saturating_duration_since(Instant::now()),
        )
        .map_err(|_| Failed)?;
        let mut text = String::new();
        let mut sent = 0;
        let mut last = Instant::now();
        loop {
            match self
                .meter
                .next(&mut run, cancel, &stop, self.deadline)
                .await?
            {
                RunEvent::Text { text: chunk } => {
                    text.push_str(&chunk);
                    if text.len() > MAX_TEXT
                        || text.contains(key.as_str())
                        || text.contains(&mcp.token)
                    {
                        return self.meter.abort(&mut run, Failed).await;
                    }
                    // Retain a possible partial secret across stream chunks.
                    let end = text.len().saturating_sub(key.len().max(mcp.token.len()));
                    if end > sent && last.elapsed() >= Duration::from_millis(80) {
                        let mut end = end;
                        while !text.is_char_boundary(end) {
                            end -= 1
                        }
                        if end > sent {
                            delta(text[sent..end].into());
                            sent = end;
                            last = Instant::now();
                        }
                    }
                }
                RunEvent::ToolCall { name, .. } | RunEvent::ToolResult { name, .. }
                    if !runner::allowed_tool(&name) =>
                {
                    return self.meter.abort(&mut run, Failed).await;
                }
                RunEvent::Finished {
                    outcome,
                    result_text,
                    ..
                } => {
                    if outcome != Succeeded {
                        return Err(outcome);
                    }
                    // Deltas can include earlier tool turns or provisional text.
                    // Only append to a stream whose prefix still matches the answer.
                    let answer = result_text.as_deref().unwrap_or(&text);
                    if answer.len() > MAX_TEXT
                        || answer.contains(key.as_str())
                        || answer.contains(&mcp.token)
                    {
                        return Err(Failed);
                    }
                    if let Some(rest) = answer.strip_prefix(&text[..sent])
                        && !rest.is_empty()
                    {
                        delta(rest.into())
                    }
                    return Ok(result_text.unwrap_or(text));
                }
                _ => {}
            }
        }
    }
}

// Each event passes through the same meter, including events queued behind
// a cancellation or a rejected tool call while the process tree is stopped.
#[derive(Default)]
struct Meter {
    usage: Option<zerohead_store::OperatorUsage>,
}

impl Meter {
    async fn receive(&mut self, run: &mut RunHandle) -> Option<RunEvent> {
        let event = run.events.recv().await?;
        if let RunEvent::Usage {
            input_tokens,
            output_tokens,
            cost_e7,
        } = event
        {
            self.usage
                .get_or_insert_default()
                .record(input_tokens, output_tokens, cost_e7);
        }
        Some(event)
    }

    async fn abort<T>(
        &mut self,
        run: &mut RunHandle,
        why: RunOutcome,
    ) -> std::result::Result<T, RunOutcome> {
        run.cancel.cancel();
        while let Some(e) = self.receive(run).await {
            if matches!(e, RunEvent::Finished { .. }) {
                break;
            }
        }
        Err(why)
    }

    async fn next(
        &mut self,
        run: &mut RunHandle,
        cancel: &CancellationToken,
        stop: &CancellationToken,
        deadline: Instant,
    ) -> std::result::Result<RunEvent, RunOutcome> {
        let reason = tokio::select! {
            biased;
            () = cancel.cancelled() => RunOutcome::Cancelled,
            () = stop.cancelled() => RunOutcome::Cancelled,
            () = tokio::time::sleep_until(deadline) => RunOutcome::TimedOut,
            event = self.receive(run) => return event.ok_or(RunOutcome::Failed),
        };
        self.abort(run, reason).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zerohead_runner::CancelHandle;

    #[tokio::test(start_paused = true)]
    async fn deadline_is_45_seconds_and_drains_late_usage() {
        let (tx, events) = tokio::sync::mpsc::channel(4);
        let mut run = RunHandle {
            events,
            cancel: CancelHandle::new(),
        };
        let killed = run.cancel.clone();
        let start = Instant::now();
        let cancel = CancellationToken::new();
        let stop = CancellationToken::new();
        let mut meter = Meter::default();
        let (result, ()) = tokio::join!(
            meter.next(&mut run, &cancel, &stop, start + TIMEOUT),
            async move {
                tokio::time::advance(Duration::from_secs(44)).await;
                assert!(!killed.is_cancelled());
                killed.cancelled().await;
                assert_eq!(start.elapsed(), Duration::from_secs(45));
                tx.send(RunEvent::Usage {
                    input_tokens: 9,
                    output_tokens: 4,
                    cost_e7: Some(17),
                })
                .await
                .unwrap();
                tx.send(RunEvent::Finished {
                    outcome: RunOutcome::Cancelled,
                    exit_code: None,
                    result_text: None,
                    error: None,
                })
                .await
                .unwrap();
            }
        );
        assert_eq!(result.unwrap_err(), RunOutcome::TimedOut);
        assert_eq!(meter.usage.unwrap().cost, Some(17));
    }

    #[tokio::test]
    async fn cancellation_and_failure_drain_every_usage_event_once() {
        for reason in [RunOutcome::Cancelled, RunOutcome::Failed] {
            let (tx, events) = tokio::sync::mpsc::channel(4);
            let mut run = RunHandle {
                events,
                cancel: CancelHandle::new(),
            };
            for cost_e7 in [Some(3), None, Some(5), None] {
                tx.send(RunEvent::Usage {
                    input_tokens: 10,
                    output_tokens: 4,
                    cost_e7,
                })
                .await
                .unwrap();
            }
            drop(tx);
            let mut meter = Meter::default();
            let cancel = CancellationToken::new();
            let stop = CancellationToken::new();
            let deadline = Instant::now() + TIMEOUT;
            meter
                .next(&mut run, &cancel, &stop, deadline)
                .await
                .unwrap();
            let result = if reason == RunOutcome::Cancelled {
                cancel.cancel();
                meter.next(&mut run, &cancel, &stop, deadline).await
            } else {
                meter.abort(&mut run, reason).await
            };
            assert_eq!(result.unwrap_err(), reason);
            assert!(run.cancel.is_cancelled());
            let usage = meter.usage.unwrap();
            assert_eq!((usage.input, usage.output, usage.cost), (40, 16, Some(8)));
            assert_eq!((usage.unpriced_input, usage.unpriced_output), (20, 8));
        }
    }
}
