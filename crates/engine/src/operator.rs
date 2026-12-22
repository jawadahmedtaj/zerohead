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
    usage: Option<zerohead_store::OperatorUsage>,
}

impl Drop for Turn {
    fn drop(&mut self) {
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
        if self.runs_going() >= self.max_runs() {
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
                budgets::StartCheck::Go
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
            usage: None,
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
        if self
            .engine
            .inner
            .store
            .settle_operator(&self.id, outcome, self.usage.take())
            .is_err()
        {
            self.engine.raise_spend_fault(
                &self.company,
                &self.db,
                None,
                "Operator spend could not be settled.".into(),
            );
            return Err(RunOutcome::Failed);
        }
        result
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
            match next(&mut probe, cancel, &stop, self.deadline).await? {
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
            match next(&mut run, cancel, &stop, self.deadline).await? {
                RunEvent::Text { text: chunk } => {
                    text.push_str(&chunk);
                    if text.len() > MAX_TEXT
                        || text.contains(key.as_str())
                        || text.contains(&mcp.token)
                    {
                        return abort(&mut run, Failed).await;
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
                RunEvent::ToolCall { name, .. }
                    if !runner::TOOLS
                        .iter()
                        .any(|t| name == format!("mcp__zerohead__{t}")) =>
                {
                    return abort(&mut run, Failed).await;
                }
                RunEvent::Usage {
                    input_tokens,
                    output_tokens,
                    cost_e7,
                } => {
                    self.usage
                        .get_or_insert_default()
                        .record(input_tokens, output_tokens, cost_e7)
                }
                RunEvent::Finished {
                    outcome,
                    result_text,
                    ..
                } => {
                    if outcome != Succeeded {
                        return Err(outcome);
                    }
                    if text.is_empty() {
                        text = result_text.unwrap_or_default()
                    }
                    if text.len() > MAX_TEXT
                        || text.contains(key.as_str())
                        || text.contains(&mcp.token)
                    {
                        return Err(Failed);
                    }
                    if sent < text.len() {
                        delta(text[sent..].into())
                    }
                    return Ok(text);
                }
                _ => {}
            }
        }
    }
}

async fn abort<T>(run: &mut RunHandle, why: RunOutcome) -> std::result::Result<T, RunOutcome> {
    run.cancel.cancel();
    while let Some(e) = run.events.recv().await {
        if matches!(e, RunEvent::Finished { .. }) {
            break;
        }
    }
    Err(why)
}
async fn next(
    run: &mut RunHandle,
    cancel: &CancellationToken,
    stop: &CancellationToken,
    deadline: Instant,
) -> std::result::Result<RunEvent, RunOutcome> {
    tokio::select! {biased;
    ()=cancel.cancelled()=>abort(run,RunOutcome::Cancelled).await,
    ()=stop.cancelled()=>abort(run,RunOutcome::Cancelled).await,
    ()=tokio::time::sleep_until(deadline)=>abort(run,RunOutcome::TimedOut).await,
    event=run.events.recv()=>event.ok_or(RunOutcome::Failed)
    }
}
