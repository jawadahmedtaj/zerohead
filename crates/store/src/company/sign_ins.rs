//! The sign-in of a connector the owner signed in to (`plan/52`). The tokens are kept sealed, as
//! the text `zerohead-connectors` produced; this crate never opens them.
//!
//! A renewal is three steps, and the caller holds one lock for the connector around them:
//! [`CompanyDb::begin_renewal`] marks it, the app is asked, and [`CompanyDb::store_renewal`]
//! stores the answer before anything uses it. A process that dies in between leaves the mark,
//! and the next renewal finds it and ends the sign-in instead of sending a used-up token again.

use std::collections::BTreeSet;

use rusqlite::{OptionalExtension, Row, Transaction, TransactionBehavior, params};
use zerohead_core::{Connector, ConnectorId, ConnectorSignIn, now_ms};

use super::CompanyDb;
use super::connectors::{
    NewConnector, connector_in, insert_connector, json_column, json_error, retire_approvals,
};
use crate::{Result, StoreError};

/// What only the server's own code uses of a sign-in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredSignIn {
    pub sealed: String,
    /// JSON, as given to [`NewSignIn::server`].
    pub server: String,
    pub known_tools: BTreeSet<String>,
    /// JSON, as given to [`CompanyDb::learn_tools`].
    pub catalog: Option<String>,
    pub renewing: bool,
    pub unproven: bool,
}

/// A sign-in that was just finished.
#[derive(Debug, Clone)]
pub struct NewSignIn {
    pub app_id: String,
    pub account: Option<String>,
    pub server: String,
    pub sealed: String,
    pub free_calls_per_day: Option<i64>,
}

/// The stored and the shown half, or nothing for a connector that was not signed in to.
pub(super) fn from_row(row: &Row<'_>) -> rusqlite::Result<Option<(StoredSignIn, ConnectorSignIn)>> {
    let Some(app_id) = row.get::<_, Option<String>>("app_id")? else {
        return Ok(None);
    };
    Ok(Some((
        StoredSignIn {
            sealed: row.get("sign_in_sealed")?,
            server: row.get("server")?,
            known_tools: json_column(row, "known_tools")?,
            catalog: row.get("catalog")?,
            renewing: row.get::<_, i64>("renewing")? != 0,
            unproven: row.get::<_, i64>("unproven")? != 0,
        },
        ConnectorSignIn {
            app_id,
            account: row.get("account")?,
            needs_sign_in: row.get::<_, i64>("needs_sign_in")? != 0,
            signed_in_at: row.get("signed_in_at")?,
            calls_last_day: row.get("calls_last_day")?,
            free_calls_per_day: row.get("free_calls_per_day")?,
        },
    )))
}

fn write(tx: &Transaction<'_>, id: &ConnectorId, new: &NewSignIn, now: i64) -> Result<()> {
    tx.execute(
        "INSERT INTO connector_sign_ins (connector_id, app_id, account, server, sealed,
             free_calls_per_day, signed_in_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)
         ON CONFLICT (connector_id) DO UPDATE SET
             account = excluded.account, server = excluded.server, sealed = excluded.sealed,
             free_calls_per_day = excluded.free_calls_per_day, needs_sign_in = 0, renewing = 0,
             unproven = 0, signed_in_at = MAX(excluded.signed_in_at, signed_in_at + 1),
             updated_at = excluded.updated_at",
        params![
            id.as_str(),
            new.app_id,
            new.account,
            new.server,
            new.sealed,
            new.free_calls_per_day,
            now,
        ],
    )?;
    Ok(())
}

impl CompanyDb {
    /// Adds a connector and its sign-in together. `tools` are the ones the app offers now, which
    /// the owner is taken to have seen; `catalog` is kept for an app that counts calls.
    pub fn create_signed_in_connector(
        &self,
        new: NewConnector,
        sign_in: &NewSignIn,
        tools: &BTreeSet<String>,
        catalog: Option<&str>,
    ) -> Result<Connector> {
        let now = now_ms();
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        insert_connector(&tx, &new, now)?;
        write(&tx, &new.id, sign_in, now)?;
        tx.execute(
            "UPDATE connector_sign_ins SET known_tools = ?2, catalog = ?3 WHERE connector_id = ?1",
            params![
                new.id.as_str(),
                serde_json::to_string(tools).map_err(json_error)?,
                catalog
            ],
        )?;
        let connector = connector_in(&tx, &new.id)?;
        tx.commit()?;
        Ok(connector)
    }

    /// The owner signed in to the same app again. It may be another account, so approvals given
    /// for the old one are spent. `tools` and `catalog` are what the app offers now, as for
    /// [`CompanyDb::learn_tools`], and nothing when it did not say. All of it is stored or none.
    pub fn sign_in_again(
        &self,
        id: &ConnectorId,
        sign_in: &NewSignIn,
        tools: Option<&BTreeSet<String>>,
        catalog: Option<&str>,
    ) -> Result<Connector> {
        let now = now_ms();
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let app: Option<String> = tx
            .query_row(
                "SELECT app_id FROM connector_sign_ins WHERE connector_id = ?1",
                [id.as_str()],
                |row| row.get(0),
            )
            .optional()?;
        if app.as_deref() != Some(sign_in.app_id.as_str()) {
            return Err(StoreError::NotFound(format!("connector {id}")));
        }
        write(&tx, id, sign_in, now)?;
        retire_approvals(&tx, id, now)?;
        super::inbox::close_expired_account_inbox(&tx, id, now)?;
        tx.execute(
            "UPDATE connectors SET updated_at = ?2 WHERE id = ?1",
            params![id.as_str(), now],
        )?;
        if let Some(tools) = tools {
            learn(&tx, id, None, tools, catalog, now)?;
        }
        let connector = connector_in(&tx, id)?;
        tx.commit()?;
        Ok(connector)
    }

    /// Marks that a renewal is about to be sent. `false` when one is marked already or the
    /// sign-in has ended, and then nothing may be sent.
    pub fn begin_renewal(&self, id: &ConnectorId) -> Result<bool> {
        Ok(self.conn().execute(
            "UPDATE connector_sign_ins SET renewing = 1, updated_at = ?2
             WHERE connector_id = ?1 AND renewing = 0 AND needs_sign_in = 0",
            params![id.as_str(), now_ms()],
        )? == 1)
    }

    /// Stores what the app answered. `unproven`: it was renewed because the app refused the
    /// token before. `false` when the connector is gone.
    pub fn store_renewal(&self, id: &ConnectorId, sealed: &str, unproven: bool) -> Result<bool> {
        Ok(self.conn().execute(
            "UPDATE connector_sign_ins
             SET sealed = ?2, renewing = 0, unproven = ?3, updated_at = ?4
             WHERE connector_id = ?1 AND renewing = 1",
            params![id.as_str(), sealed, i64::from(unproven), now_ms()],
        )? == 1)
    }

    /// The renewal did not reach the app, or the app answered with a fault. It may be tried again.
    pub fn drop_renewal(&self, id: &ConnectorId) -> Result<()> {
        self.conn().execute(
            "UPDATE connector_sign_ins SET renewing = 0, updated_at = ?2 WHERE connector_id = ?1",
            params![id.as_str(), now_ms()],
        )?;
        Ok(())
    }

    /// The tokens in `sealed` worked. Says nothing of the ones that took their place since.
    pub fn prove_sign_in(&self, id: &ConnectorId, sealed: &str) -> Result<()> {
        self.conn().execute(
            "UPDATE connector_sign_ins SET unproven = 0
             WHERE connector_id = ?1 AND sealed = ?2 AND unproven = 1",
            [id.as_str(), sealed],
        )?;
        Ok(())
    }

    /// The sign-in ended: the owner is told once, with one Inbox item. `None` when it had ended
    /// already, or there is none.
    pub fn end_sign_in(&self, id: &ConnectorId) -> Result<Option<Connector>> {
        let now = now_ms();
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let ended = tx.execute(
            "UPDATE connector_sign_ins SET needs_sign_in = 1, renewing = 0, updated_at = ?2
             WHERE connector_id = ?1 AND needs_sign_in = 0",
            params![id.as_str(), now],
        )?;
        if ended == 0 {
            return Ok(None);
        }
        let name: String = tx.query_row(
            "UPDATE connectors SET updated_at = ?2 WHERE id = ?1 RETURNING name",
            params![id.as_str(), now],
            |row| row.get(0),
        )?;
        super::inbox::record_signed_out_inbox(&tx, id, &name, now)?;
        tx.commit()?;
        drop(conn);
        self.get_connector(id).map(Some)
    }

    /// Takes in what the app offers under the sign-in of `signed_in_at`. A tool the owner has not
    /// seen becomes known and disabled in one step, so it is shown as off and used by nobody. The
    /// connector when a tool was new. Nothing is taken in when the owner has signed in since:
    /// that may be another account.
    pub fn learn_tools(
        &self,
        id: &ConnectorId,
        signed_in_at: i64,
        offered: &BTreeSet<String>,
        catalog: Option<&str>,
    ) -> Result<Option<Connector>> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let changed = learn(&tx, id, Some(signed_in_at), offered, catalog, now_ms())?;
        let connector = changed.then(|| connector_in(&tx, id)).transpose()?;
        tx.commit()?;
        Ok(connector)
    }
}

/// See [`CompanyDb::learn_tools`]. Whether a tool was new.
fn learn(
    tx: &Transaction<'_>,
    id: &ConnectorId,
    signed_in_at: Option<i64>,
    offered: &BTreeSet<String>,
    catalog: Option<&str>,
    now: i64,
) -> Result<bool> {
    let Some((mut known, mut disabled)) = tx
        .query_row(
            "SELECT s.known_tools, c.disabled_tools_json FROM connector_sign_ins s
             JOIN connectors c ON c.id = s.connector_id
             WHERE c.id = ?1 AND (?2 IS NULL OR s.signed_in_at = ?2)",
            params![id.as_str(), signed_in_at],
            |row| {
                Ok((
                    json_column::<BTreeSet<String>>(row, "known_tools")?,
                    json_column::<BTreeSet<String>>(row, "disabled_tools_json")?,
                ))
            },
        )
        .optional()?
    else {
        return Ok(false);
    };
    if catalog.is_some() {
        tx.execute(
            "UPDATE connector_sign_ins SET catalog = ?2, updated_at = ?3 WHERE connector_id = ?1",
            params![id.as_str(), catalog, now],
        )?;
    }
    let new: Vec<String> = offered.difference(&known).cloned().collect();
    if new.is_empty() {
        return Ok(false);
    }
    known.extend(new.iter().cloned());
    disabled.extend(new);
    tx.execute(
        "UPDATE connector_sign_ins SET known_tools = ?2 WHERE connector_id = ?1",
        params![
            id.as_str(),
            serde_json::to_string(&known).map_err(json_error)?
        ],
    )?;
    tx.execute(
        "UPDATE connectors SET disabled_tools_json = ?2, updated_at = ?3 WHERE id = ?1",
        params![
            id.as_str(),
            serde_json::to_string(&disabled).map_err(json_error)?,
            now
        ],
    )?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::company::tests::company_db;
    use zerohead_core::{ConnectorApproval, ConnectorAuth, ConnectorCallStatus, InboxItemKind};

    fn names(tools: &[&str]) -> BTreeSet<String> {
        tools.iter().map(|tool| (*tool).to_owned()).collect()
    }

    fn sign_in(sealed: &str) -> NewSignIn {
        NewSignIn {
            app_id: "clickup".into(),
            account: Some("Acme".into()),
            server: "{}".into(),
            sealed: sealed.into(),
            free_calls_per_day: Some(100),
        }
    }

    fn connected(db: &CompanyDb) -> Connector {
        db.create_signed_in_connector(
            NewConnector {
                id: ConnectorId::new(),
                slug: "clickup".into(),
                name: "ClickUp".into(),
                url: "https://mcp.clickup.com/mcp".into(),
                auth: ConnectorAuth::Bearer,
                headers: Default::default(),
                enabled: true,
                approval: ConnectorApproval::AllExcept(names(&["read"])),
                preset: None,
                sealed: None,
            },
            &sign_in("v1.first"),
            &names(&["read", "write"]),
            Some("[]"),
        )
        .unwrap()
    }

    fn open_items(db: &CompanyDb) -> Vec<String> {
        db.list_inbox_items(false, now_ms())
            .unwrap()
            .items
            .into_iter()
            .filter(|item| item.kind == InboxItemKind::ExpiredAccount && item.done_at.is_none())
            .map(|item| item.title)
            .collect()
    }

    #[test]
    fn a_signed_in_connector_says_so_and_never_shows_what_is_sealed() {
        let (_dir, db) = company_db();
        let connector = connected(&db);
        let shown = connector.sign_in.as_ref().unwrap();
        assert_eq!(shown.app_id, "clickup");
        assert_eq!(shown.account.as_deref(), Some("Acme"));
        assert_eq!(
            (shown.calls_last_day, shown.free_calls_per_day),
            (Some(0), Some(100))
        );
        assert!(connector.credential_set && !shown.needs_sign_in);
        assert!(!serde_json::to_string(&connector).unwrap().contains("v1."));
        assert_eq!(
            db.list_connectors().unwrap(),
            std::slice::from_ref(&connector)
        );
        // A connector with a pasted key has none.
        db.delete_connector(&connector.id).unwrap();
        assert!(db.list_connectors().unwrap().is_empty());
    }

    #[test]
    fn a_renewal_is_sent_once_and_one_whose_answer_was_lost_is_never_sent_again() {
        let (_dir, db) = company_db();
        let id = connected(&db).id;
        assert!(db.begin_renewal(&id).unwrap());
        assert!(!db.begin_renewal(&id).unwrap());
        assert!(db.store_renewal(&id, "v1.second", true).unwrap());
        let stored = db.get_stored_connector(&id).unwrap().sign_in.unwrap();
        assert_eq!(
            (stored.sealed.as_str(), stored.renewing, stored.unproven),
            ("v1.second", false, true)
        );
        // A call with the tokens before says nothing of these.
        db.prove_sign_in(&id, "v1.first").unwrap();
        let unproven = || {
            let stored = db.get_stored_connector(&id).unwrap();
            stored.sign_in.unwrap().unproven
        };
        assert!(unproven());
        db.prove_sign_in(&id, "v1.second").unwrap();
        assert!(!unproven());
        // Nothing is stored that was not marked first.
        assert!(!db.store_renewal(&id, "v1.third", false).unwrap());

        // The process ended before the answer was stored.
        assert!(db.begin_renewal(&id).unwrap());
        let stored = db.get_stored_connector(&id).unwrap().sign_in.unwrap();
        assert!(stored.renewing && !stored.unproven && stored.sealed == "v1.second");
        let ended = db.end_sign_in(&id).unwrap().unwrap();
        assert!(ended.sign_in.unwrap().needs_sign_in);
        assert!(!db.begin_renewal(&id).unwrap());
        // The owner is told once.
        assert!(db.end_sign_in(&id).unwrap().is_none());
        assert_eq!(open_items(&db), ["Sign in to ClickUp again"]);

        let again = db
            .sign_in_again(&id, &sign_in("v1.fourth"), None, None)
            .unwrap();
        assert!(!again.sign_in.unwrap().needs_sign_in);
        assert!(open_items(&db).is_empty());
        let mut other = sign_in("v1.fifth");
        other.app_id = "linear".into();
        assert!(db.sign_in_again(&id, &other, None, None).is_err());
        // A fault of the app leaves everything as it was.
        assert!(db.begin_renewal(&id).unwrap());
        db.drop_renewal(&id).unwrap();
        assert!(db.begin_renewal(&id).unwrap());
    }

    #[test]
    fn a_tool_the_owner_has_not_seen_arrives_switched_off() {
        let (_dir, db) = company_db();
        let connector = connected(&db);
        let (id, at) = (connector.id, connector.sign_in.unwrap().signed_in_at);
        let same = db
            .learn_tools(&id, at, &names(&["read"]), Some("[1]"))
            .unwrap();
        assert!(same.is_none());
        let stored = db.get_stored_connector(&id).unwrap().sign_in.unwrap();
        assert_eq!(stored.catalog.as_deref(), Some("[1]"));
        assert_eq!(stored.known_tools, names(&["read", "write"]));

        let changed = db
            .learn_tools(&id, at, &names(&["read", "wipe"]), None)
            .unwrap()
            .unwrap();
        assert_eq!(changed.disabled_tools, names(&["wipe"]));
        // Seen now, so switching it on is the owner's to do, and stays done.
        let on = crate::ConnectorPatch {
            disabled_tools: Some(BTreeSet::new()),
            ..Default::default()
        };
        db.update_connector(&id, on).unwrap();
        assert!(
            db.learn_tools(&id, at, &names(&["wipe"]), None)
                .unwrap()
                .is_none()
        );
        assert!(db.get_connector(&id).unwrap().disabled_tools.is_empty());

        // Another account offers one more, which is off too, and what is heard of the account
        // before is not taken in any more.
        let again = db
            .sign_in_again(
                &id,
                &sign_in("v1.other"),
                Some(&names(&["read", "pay"])),
                Some("[2]"),
            )
            .unwrap();
        assert_eq!(again.disabled_tools, names(&["pay"]));
        assert!(again.sign_in.unwrap().signed_in_at > at);
        let late = db.learn_tools(&id, at, &names(&["old"]), Some("[1]"));
        assert!(late.unwrap().is_none());
        let stored = db.get_stored_connector(&id).unwrap();
        assert_eq!(stored.connector.disabled_tools, names(&["pay"]));
        assert_eq!(stored.sign_in.unwrap().catalog.as_deref(), Some("[2]"));
    }

    #[test]
    fn a_sign_in_that_cannot_be_stored_whole_is_not_stored_at_all() {
        let (_dir, db) = company_db();
        let before = connected(&db);
        db.conn()
            .execute_batch(
                "CREATE TRIGGER full BEFORE UPDATE OF disabled_tools_json ON connectors
                 BEGIN SELECT RAISE(ABORT, 'no space'); END",
            )
            .unwrap();
        let failed = db.sign_in_again(
            &before.id,
            &sign_in("v1.second"),
            Some(&names(&["pay"])),
            None,
        );
        assert!(failed.is_err());
        let after = db.get_stored_connector(&before.id).unwrap();
        assert_eq!(after.connector, before);
        assert_eq!(after.sign_in.unwrap().sealed, "v1.first");
    }

    #[test]
    fn only_calls_of_the_last_day_that_were_sent_are_counted() {
        let (_dir, db) = company_db();
        let id = connected(&db).id;
        let agent = db
            .create_agent(crate::company::tests::new_agent("Ada", None))
            .unwrap();
        for (age_h, status, sent) in [
            (1, ConnectorCallStatus::Ok, true),
            (23, ConnectorCallStatus::TimedOut, true),
            (25, ConnectorCallStatus::Ok, true),
            (1, ConnectorCallStatus::Failed, false),
            (1, ConnectorCallStatus::Cancelled, false),
            (1, ConnectorCallStatus::NeedsApproval, false),
        ] {
            db.record_connector_call(
                crate::NewConnectorCall {
                    run_id: None,
                    agent_id: agent.id.clone(),
                    exposed_name: "x_clickup_read".into(),
                    connector_id: Some(id.clone()),
                    tool: Some("read".into()),
                    started_at: now_ms() - age_h * 3_600_000,
                    duration_ms: 1,
                    status,
                    detail: None,
                    approved: false,
                    approval_id: None,
                    arguments_digest: String::new(),
                    arguments_summary: String::new(),
                    result_summary: None,
                    result_bytes: None,
                    sent,
                },
                None,
            )
            .unwrap();
        }
        let shown = db.get_connector(&id).unwrap().sign_in.unwrap();
        assert_eq!(shown.calls_last_day, Some(2));
    }
}
