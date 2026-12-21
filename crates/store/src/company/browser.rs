//! Company-level managed browser policy and per-agent opt-in (`company.sqlite`, `plan/49`).

use rusqlite::{OptionalExtension, TransactionBehavior, params};
use zerohead_core::{Agent, AgentId, BrowserApprovalPolicy, BrowserPolicy, now_ms};

use crate::company::{CompanyDb, get_working_agent_in, read_agent_with_projects};
use crate::db::bad_value;
use crate::{Result, StoreError};

/// Normalizes a domain pattern list: trims whitespace, lowercases, strips trailing dots, drops
/// empty entries, and deduplicates while preserving order.
fn normalize_domains(domains: &[String]) -> Vec<String> {
    let mut normalized = Vec::new();
    for raw in domains {
        let cleaned = raw.trim().trim_end_matches('.').to_ascii_lowercase();
        if cleaned.is_empty() {
            continue;
        }
        if !normalized.contains(&cleaned) {
            normalized.push(cleaned);
        }
    }
    normalized
}

impl CompanyDb {
    /// Returns the company's browser security policy, or defaults when no row has been saved yet.
    pub fn get_browser_policy(&self) -> Result<BrowserPolicy> {
        let conn = self.conn();
        let row = conn
            .query_row(
                "SELECT allow_localhost, allowed_domains_json, blocked_domains_json, approval_policy, updated_at
                 FROM browser_policy WHERE id = 1",
                [],
                |row| {
                    let allow_localhost = row.get::<_, i64>(0)? != 0;
                    let allowed_json: String = row.get(1)?;
                    let blocked_json: String = row.get(2)?;
                    let approval_raw: String = row.get(3)?;
                    let updated_at: i64 = row.get(4)?;
                    let allowed_domains = serde_json::from_str(&allowed_json)
                        .map_err(|_| bad_value("allowed_domains_json", &allowed_json))?;
                    let blocked_domains = serde_json::from_str(&blocked_json)
                        .map_err(|_| bad_value("blocked_domains_json", &blocked_json))?;
                    let approval_policy = BrowserApprovalPolicy::from_str_name(&approval_raw)
                        .ok_or_else(|| bad_value("approval_policy", &approval_raw))?;
                    Ok(BrowserPolicy {
                        allow_localhost,
                        allowed_domains,
                        blocked_domains,
                        approval_policy,
                        updated_at,
                    })
                },
            )
            .optional()?;
        Ok(row.unwrap_or_default())
    }

    /// Upserts the company's singleton `browser_policy` row (`id = 1`).
    pub fn set_browser_policy(&self, policy: &BrowserPolicy) -> Result<BrowserPolicy> {
        let allowed_domains = normalize_domains(&policy.allowed_domains);
        let blocked_domains = normalize_domains(&policy.blocked_domains);
        let allowed_json = serde_json::to_string(&allowed_domains).unwrap_or_else(|_| "[]".into());
        let blocked_json = serde_json::to_string(&blocked_domains).unwrap_or_else(|_| "[]".into());
        let now = now_ms();
        self.conn().execute(
            "INSERT INTO browser_policy (
                 id, allow_localhost, allowed_domains_json, blocked_domains_json, approval_policy, updated_at
             ) VALUES (1, ?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (id) DO UPDATE SET
                 allow_localhost = excluded.allow_localhost,
                 allowed_domains_json = excluded.allowed_domains_json,
                 blocked_domains_json = excluded.blocked_domains_json,
                 approval_policy = excluded.approval_policy,
                 updated_at = excluded.updated_at",
            params![
                i64::from(policy.allow_localhost),
                allowed_json,
                blocked_json,
                policy.approval_policy.as_str(),
                now,
            ],
        )?;
        self.get_browser_policy()
    }

    /// Returns whether `agent_id` has browser access enabled.
    ///
    /// Fails with `NotFound` when the agent does not exist or has been deleted.
    pub fn get_agent_browser_enabled(&self, agent_id: &AgentId) -> Result<bool> {
        let conn = self.conn();
        let enabled: Option<i64> = conn
            .query_row(
                "SELECT browser_enabled FROM agents WHERE id = ?1 AND deleted_at IS NULL",
                [agent_id.as_str()],
                |row| row.get(0),
            )
            .optional()?;
        match enabled {
            Some(value) => Ok(value != 0),
            None => Err(StoreError::NotFound(format!("agent {agent_id}"))),
        }
    }

    /// Sets `agents.browser_enabled` for an active or paused agent and returns the updated agent.
    pub fn set_agent_browser_enabled(&self, agent_id: &AgentId, enabled: bool) -> Result<Agent> {
        let now = now_ms();
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let _ = get_working_agent_in(&tx, agent_id)?;
        tx.execute(
            "UPDATE agents SET browser_enabled = ?2, updated_at = ?3 WHERE id = ?1",
            params![agent_id.as_str(), i64::from(enabled), now],
        )?;
        let agent = read_agent_with_projects(&tx, agent_id)?
            .ok_or_else(|| StoreError::NotFound(format!("agent {agent_id}")))?;
        tx.commit()?;
        Ok(agent)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::company::MIGRATIONS;
    use crate::company::tests::{company_db, new_agent};
    use crate::db;

    #[test]
    fn browser_policy_defaults_and_normalizes_domains() {
        let (_dir, db) = company_db();

        let initial = db.get_browser_policy().unwrap();
        assert!(!initial.allow_localhost);
        assert!(initial.allowed_domains.is_empty());
        assert!(initial.blocked_domains.is_empty());
        assert_eq!(
            initial.approval_policy,
            BrowserApprovalPolicy::ConsequentialWrites
        );

        let saved = db
            .set_browser_policy(&BrowserPolicy {
                allow_localhost: true,
                allowed_domains: vec![
                    " Example.COM. ".into(),
                    "*.docs.example.com".into(),
                    "example.com".into(),
                    "   ".into(),
                ],
                blocked_domains: vec!["Evil.Example.com".into()],
                approval_policy: BrowserApprovalPolicy::AllWrites,
                updated_at: 0,
            })
            .unwrap();
        assert!(saved.allow_localhost);
        assert_eq!(
            saved.allowed_domains,
            vec!["example.com", "*.docs.example.com"]
        );
        assert_eq!(saved.blocked_domains, vec!["evil.example.com"]);
        assert_eq!(saved.approval_policy, BrowserApprovalPolicy::AllWrites);
        assert!(saved.updated_at > 0);
    }

    #[test]
    fn agent_browser_enabled_defaults_false_and_round_trips() {
        let (_dir, db) = company_db();
        let mut agent = db.create_agent(new_agent("Ada", None)).unwrap();
        assert!(!agent.browser_enabled);
        assert!(!db.get_agent_browser_enabled(&agent.id).unwrap());

        let updated = db.set_agent_browser_enabled(&agent.id, true).unwrap();
        assert!(updated.browser_enabled);
        assert!(db.get_agent_browser_enabled(&agent.id).unwrap());

        // `save_agent` preserves `browser_enabled` round-trips as well.
        agent = db.get_agent(&agent.id).unwrap();
        assert!(agent.browser_enabled);
        agent.browser_enabled = false;
        let saved = db.save_agent(&agent).unwrap();
        assert!(!saved.browser_enabled);
        assert!(!db.get_agent_browser_enabled(&agent.id).unwrap());

        assert!(matches!(
            db.get_agent_browser_enabled(&AgentId::from("missing")),
            Err(StoreError::NotFound(_))
        ));
    }

    #[test]
    fn upgrading_company_db_to_0037_defaults_existing_agents_off() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("company.sqlite");
        let conn = db::open(&path, &MIGRATIONS[..MIGRATIONS.len() - 1]).unwrap();
        conn.execute(
            "INSERT INTO agents (id, name, title, adapter, instructions, created_at, updated_at)
             VALUES ('a1', 'Ada', 'Engineer', 'claude_code', '', 1, 1)",
            [],
        )
        .unwrap();
        drop(conn);

        let db = CompanyDb::open(dir.path()).unwrap();
        let agent = db.get_agent(&AgentId::from("a1")).unwrap();
        assert!(!agent.browser_enabled);
        assert!(!db.get_agent_browser_enabled(&agent.id).unwrap());

        let policy = db.get_browser_policy().unwrap();
        assert!(!policy.allow_localhost);
        assert_eq!(
            policy.approval_policy,
            BrowserApprovalPolicy::ConsequentialWrites
        );
    }
}
