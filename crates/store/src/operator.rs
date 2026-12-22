//! Install-wide rate gate and reservations. Never hold the install lock while
//! querying a company database.
use crate::{BudgetPosition, Result, Store, StoreError};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use zerohead_core::*;

/// Some providers report a price for only part of a multi-step turn.
#[derive(Default)]
pub struct OperatorUsage {
    pub input: i64,
    pub output: i64,
    pub cost: Option<i64>,
    pub unpriced_input: i64,
    pub unpriced_output: i64,
}

impl OperatorUsage {
    pub fn record(&mut self, input: u64, output: u64, cost: Option<i64>) {
        let input = i64::try_from(input).unwrap_or(i64::MAX);
        let output = i64::try_from(output).unwrap_or(i64::MAX);
        self.input = self.input.saturating_add(input);
        self.output = self.output.saturating_add(output);
        if let Some(value) = cost.filter(|n| *n >= 0) {
            self.cost = Some(self.cost.unwrap_or_default().saturating_add(value));
        } else {
            self.unpriced_input = self.unpriced_input.saturating_add(input);
            self.unpriced_output = self.unpriced_output.saturating_add(output);
        }
    }
}

fn config(conn: &Connection) -> Result<OperatorConfig> {
    let raw: Option<String> = conn
        .query_row("SELECT config FROM operator_config WHERE id=1", [], |r| {
            r.get(0)
        })
        .optional()?;
    raw.map_or(Ok(OperatorConfig::default()), |s| {
        serde_json::from_str(&s)
            .map_err(|_| StoreError::Invalid("Invalid operator configuration.".into()))
    })
}
fn count(conn: &Connection, now: i64) -> Result<u32> {
    Ok(conn.query_row(
        "SELECT count(*) FROM operator_usage WHERE started_at>?",
        [now.saturating_sub(3_600_000)],
        |r| r.get(0),
    )?)
}
impl Store {
    pub fn operator_config(&self) -> Result<OperatorConfig> {
        config(&self.conn())
    }
    pub fn set_operator_config(&self, c: &OperatorConfig) -> Result<()> {
        self.conn().execute(
            "INSERT INTO operator_config VALUES(1,?)
             ON CONFLICT(id) DO UPDATE SET config=excluded.config",
            [serde_json::json!(c).to_string()],
        )?;
        Ok(())
    }
    pub fn operator_count(&self, now: i64) -> Result<u32> {
        count(&self.conn(), now)
    }
    pub fn reserve_operator(
        &self,
        c: &OperatorConfig,
        company: &CompanyId,
        turn: &str,
        now: i64,
        reservation: i64,
    ) -> Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !c.enabled || config(&tx)? != *c || !(1..=240).contains(&c.max_turns_per_hour) {
            return Err(StoreError::Conflict(
                "Operator configuration changed.".into(),
            ));
        }
        if count(&tx, now)? >= c.max_turns_per_hour {
            return Err(StoreError::Conflict(
                "Hourly operator limit reached.".into(),
            ));
        }
        tx.execute(
            "INSERT INTO operator_usage(turn_id,company_id,started_at,cost_e7,outcome)
             VALUES(?,?,?,?,'running')",
            params![turn, company.as_str(), now, reservation],
        )?;
        tx.commit()?;
        Ok(())
    }
    /// Only the server holding the data directory lock may recover abandoned
    /// reservations. Preserve the original amount, month and hourly admission.
    pub fn recover_orphaned_operators(&self) -> Result<()> {
        self.conn().execute(
            "UPDATE operator_usage SET outcome='interrupted', estimate=1 WHERE outcome='running'",
            [],
        )?;
        Ok(())
    }

    pub fn settle_operator(
        &self,
        turn: &str,
        outcome: RunOutcome,
        usage: Option<OperatorUsage>,
    ) -> Result<()> {
        let estimate = usage.is_none();
        let usage = usage.unwrap_or_default();
        let changed = self.conn().execute(
            "UPDATE operator_usage
                SET outcome=?1, input_tokens=?2, output_tokens=?3, estimate=?4,
                    cost_e7=CASE WHEN ?4 THEN cost_e7 ELSE ?5 END,
                    unpriced_input=?7, unpriced_output=?8
              WHERE turn_id=?6 AND outcome='running'",
            params![
                enum_str(&outcome),
                usage.input,
                usage.output,
                estimate,
                usage.cost,
                turn,
                usage.unpriced_input,
                usage.unpriced_output
            ],
        )?;
        if changed != 1 {
            return Err(StoreError::Conflict("Missing operator reservation.".into()));
        }
        Ok(())
    }
}

#[derive(Clone)]
pub(crate) struct Ledger(
    pub std::sync::Arc<std::sync::Mutex<Connection>>,
    pub CompanyId,
);
impl Ledger {
    /// Read both sides of settlement in one snapshot. A turn is attributed
    /// to the month it started in, including after interruption.
    pub fn position(&self, from: i64, to: i64) -> Result<BudgetPosition> {
        let conn = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Ok(conn.query_row(
            "SELECT COALESCE(SUM(cost_e7) FILTER (WHERE outcome <> 'running'), 0),
                    COUNT(*) FILTER (WHERE outcome = 'running')
             FROM operator_usage WHERE company_id=?1 AND started_at>=?2 AND started_at<?3",
            params![self.1.as_str(), from, to],
            |row| {
                Ok(BudgetPosition {
                    spend_e7: row.get(0)?,
                    unsettled_runs: row.get(1)?,
                })
            },
        )?)
    }

    pub fn summary(&self, from: i64, to: i64, group: CostGroup) -> Result<Vec<CostSummaryRow>> {
        let conn = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut q = conn.prepare(
            "SELECT CASE WHEN ?4 THEN strftime('%Y-%m-%d', started_at / 1000, 'unixepoch') END AS day,
                    COALESCE(sum(cost_e7) FILTER(WHERE estimate=0),0), COALESCE(sum(cost_e7) FILTER(WHERE estimate=1),0),
                    COALESCE(sum(unpriced_input),0), COALESCE(sum(unpriced_output),0)
             FROM operator_usage WHERE company_id=?1 AND started_at>=?2 AND started_at<?3
               AND outcome <> 'running' GROUP BY day",
        )?;
        let rows = q.query_map(
            params![self.1.as_str(), from, to, group == CostGroup::Day],
            |r| {
                Ok(CostSummaryRow {
                    source: Some("operator".into()),
                    agent_id: None,
                    day: r.get(0)?,
                    cost_e7: r.get(1)?,
                    estimated_cost_e7: r.get(2)?,
                    unpriced_input_tokens: r.get(3)?,
                    unpriced_output_tokens: r.get(4)?,
                })
            },
        )?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}
impl Store {
    pub fn claim_operator_plan(&self, b: &UiBlockRecord) -> Result<()> {
        let claimed = self.conn().execute(
            "INSERT OR IGNORE INTO operator_claims(plan_id,turn_id)
             SELECT ?1,turn_id FROM operator_usage
             WHERE turn_id=?2 AND company_id=?3 AND outcome='succeeded'",
            params![b.id.as_str(), b.run_id.as_str(), b.company_id.as_str()],
        )?;
        if claimed != 1 {
            return Err(StoreError::Conflict("Plan unavailable.".into()));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unpriced_usage_does_not_erase_priced_steps() {
        let mut usage = OperatorUsage::default();
        usage.record(10, 3, Some(500));
        usage.record(20, 7, None);
        assert_eq!(usage.cost, Some(500));
        assert_eq!((usage.unpriced_input, usage.unpriced_output), (20, 7));
    }

    #[test]
    fn rolling_admission_is_atomic_and_survives_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let company = store.create_company("Company").unwrap();
        let c = OperatorConfig {
            enabled: true,
            adapter: Some(AdapterKind::Pi),
            model: Some("openrouter/vendor/model".into()),
            max_turns_per_hour: 1,
            ..Default::default()
        };
        store.set_operator_config(&c).unwrap();
        let second = Store::open(dir.path()).unwrap();
        let now = now_ms();
        std::thread::scope(|scope| {
            let first = scope.spawn(|| store.reserve_operator(&c, &company.id, "a", now, 42));
            let other = scope.spawn(|| second.reserve_operator(&c, &company.id, "b", now, 42));
            assert_ne!(first.join().unwrap().is_ok(), other.join().unwrap().is_ok());
        });
        drop(store);
        let reopened = Store::open(dir.path()).unwrap();
        assert_eq!(reopened.operator_count(now + 3599999).unwrap(), 1);
        assert_eq!(reopened.operator_count(now + 3600000).unwrap(), 0);
        let db = reopened.company(&company.id).unwrap();
        let position = || db.budget_position(None, 0, i64::MAX).unwrap();
        assert_eq!(
            position(),
            BudgetPosition {
                spend_e7: 0,
                unsettled_runs: 1
            }
        );
        assert!(
            db.cost_summary(0, i64::MAX, CostGroup::Agent)
                .unwrap()
                .is_empty()
        );
        reopened.recover_orphaned_operators().unwrap();
        reopened.recover_orphaned_operators().unwrap();
        assert_eq!(
            position(),
            BudgetPosition {
                spend_e7: 42,
                unsettled_runs: 0
            }
        );
        assert_eq!(
            db.cost_summary(0, i64::MAX, CostGroup::Agent).unwrap()[0].estimated_cost_e7,
            42
        );
        assert_eq!(reopened.operator_count(now).unwrap(), 1);
        assert!(
            reopened
                .reserve_operator(&c, &company.id, "c", now, 42)
                .is_err()
        );
    }

    #[test]
    fn operator_position_and_summary_follow_start_month_and_company_only() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let company = store.create_company("One").unwrap();
        let other = store.create_company("Two").unwrap();
        let db = store.company(&company.id).unwrap();
        let c = OperatorConfig {
            enabled: true,
            ..Default::default()
        };
        store.set_operator_config(&c).unwrap();
        for (id, turn, time) in [
            (&company.id, "previous", 99),
            (&company.id, "this", 100),
            (&company.id, "next", 200),
            (&other.id, "other", 100),
        ] {
            store.reserve_operator(&c, id, turn, time, 42).unwrap();
        }
        let position = || db.budget_position(None, 100, 200).unwrap();
        assert_eq!(
            position(),
            BudgetPosition {
                spend_e7: 0,
                unsettled_runs: 1
            }
        );
        assert!(
            db.cost_summary(100, 200, CostGroup::Day)
                .unwrap()
                .is_empty()
        );
        let scoped = || {
            db.budget_position(Some(&[AgentId::new()]), 100, 200)
                .unwrap()
        };
        assert_eq!(
            scoped(),
            BudgetPosition {
                spend_e7: 0,
                unsettled_runs: 0
            }
        );
        let mut usage = OperatorUsage::default();
        usage.record(4, 5, Some(7));
        store
            .settle_operator("this", RunOutcome::Succeeded, Some(usage))
            .unwrap();
        assert_eq!(
            position(),
            BudgetPosition {
                spend_e7: 7,
                unsettled_runs: 0
            }
        );
        assert_eq!(
            scoped(),
            BudgetPosition {
                spend_e7: 0,
                unsettled_runs: 0
            }
        );
        assert!(
            store
                .settle_operator("this", RunOutcome::Cancelled, None)
                .is_err()
        );
        store.recover_orphaned_operators().unwrap();
        assert_eq!(
            position(),
            BudgetPosition {
                spend_e7: 7,
                unsettled_runs: 0
            }
        );
        let rows = db.cost_summary(100, 200, CostGroup::Day).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!((rows[0].cost_e7, rows[0].estimated_cost_e7), (7, 0));
    }
}
