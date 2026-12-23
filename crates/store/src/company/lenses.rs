//! All view writes, including confirmed proposals, pass through the same transaction.
use super::{CompanyDb, tasks::insert_activity};
use crate::{Result, StoreError};
use rusqlite::{Connection, TransactionBehavior, params};
use serde_json::json;
use zerohead_core::*;

fn missing() -> StoreError {
    StoreError::NotFound("Saved view".into())
}

fn read(conn: &Connection, company: &CompanyId, id: Option<&LensId>) -> Result<Vec<SavedLens>> {
    let mut stmt = conn.prepare(
        "SELECT id,title,description,sections,created_at,updated_at
         FROM saved_lenses WHERE ?1 IS NULL OR id=?1 ORDER BY title COLLATE NOCASE,id LIMIT 10",
    )?;
    let mut rows = stmt.query([id.map(LensId::as_str)])?;
    let mut result = Vec::new();
    while let Some(row) = rows.next()? {
        let lens = SavedLens {
            id: LensId::from(row.get::<_, String>(0)?),
            company_id: company.clone(),
            title: row.get(1)?,
            description: row.get(2)?,
            sections: serde_json::from_str(&row.get::<_, String>(3)?)
                .map_err(|_| StoreError::Invalid("Invalid saved view.".into()))?,
            created_at: row.get(4)?,
            updated_at: row.get(5)?,
        };
        validate_lens(&lens.title, lens.description.as_deref(), &lens.sections)
            .map_err(|s| StoreError::Invalid(s.into()))?;
        result.push(lens);
    }
    Ok(result)
}

fn teams_exist(conn: &Connection, section: &LensSection) -> Result<bool> {
    for team in section.teams() {
        if !conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM teams WHERE id=?)",
            [team.as_str()],
            |r| r.get::<_, bool>(0),
        )? {
            return Ok(false);
        }
    }
    Ok(true)
}

impl CompanyDb {
    fn lens_company(&self) -> Result<&CompanyId> {
        self.ledger
            .as_ref()
            .map(|l| &l.1)
            .ok_or_else(|| StoreError::Invalid("Missing company context.".into()))
    }
    pub fn list_lenses(&self) -> Result<Vec<SavedLens>> {
        read(&self.conn(), self.lens_company()?, None)
    }

    pub fn save_lens(
        &self,
        id: Option<&LensId>,
        title: &str,
        description: Option<&str>,
        sections: &[LensSection],
    ) -> Result<SavedLens> {
        validate_lens(title, description, sections).map_err(|s| StoreError::Invalid(s.into()))?;
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        for section in sections {
            if !teams_exist(&tx, section)? {
                return Err(StoreError::Invalid("Unknown team in this company.".into()));
            }
        }
        let spec = json!(sections).to_string();
        let now = now_ms();
        let (id, action) = if let Some(id) = id {
            if tx.execute(
                "UPDATE saved_lenses SET title=?,description=?,sections=?,updated_at=? WHERE id=?",
                params![title, description, spec, now, id.as_str()],
            )? == 0
            {
                return Err(missing());
            }
            (id.clone(), "lens.updated")
        } else {
            if tx.query_row("SELECT count(*) FROM saved_lenses", [], |r| {
                r.get::<_, i64>(0)
            })? >= MAX_LENSES as i64
            {
                return Err(StoreError::Conflict(
                    "This company already has 10 saved views.".into(),
                ));
            }
            let id = LensId::new();
            tx.execute(
                "INSERT INTO saved_lenses(id,title,description,sections,created_at,updated_at)
                 VALUES(?,?,?,?,?,?)",
                params![id.as_str(), title, description, spec, now, now],
            )?;
            (id, "lens.created")
        };
        insert_activity(
            &tx,
            &Actor::User,
            action,
            "lens",
            id.as_str(),
            json!({"title":title}),
            now,
        )?;
        let lens = read(&tx, self.lens_company()?, Some(&id))?
            .pop()
            .ok_or_else(missing)?;
        tx.commit()?;
        Ok(lens)
    }
    pub fn delete_lens(&self, id: &LensId) -> Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if tx.execute("DELETE FROM saved_lenses WHERE id=?", [id.as_str()])? == 0 {
            return Err(missing());
        }
        insert_activity(
            &tx,
            &Actor::User,
            "lens.deleted",
            "lens",
            id.as_str(),
            json!({}),
            now_ms(),
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn evaluate_lens(&self, id: &LensId) -> Result<Vec<UiBlockPayload>> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let lens = read(&tx, self.lens_company()?, Some(id))?
            .pop()
            .ok_or_else(missing)?;
        let now = now_ms();
        lens.sections
            .iter()
            .map(|s| evaluate(&tx, s, now))
            .collect()
    }
}

fn table(title: &str, columns: &[&str], rows: Vec<Vec<String>>, note: &str) -> UiBlockPayload {
    UiBlockPayload::MetricTable {
        title: title.into(),
        columns: columns.iter().map(|s| s.to_string()).collect(),
        rows,
        footnote: Some(note.into()),
    }
}
fn snapshot(title: &str, refs: Vec<EntityRef>) -> UiBlockPayload {
    if refs.is_empty() {
        table(title, &["Item"], vec![], "No matches.")
    } else {
        UiBlockPayload::EntitySnapshot {
            title: Some(title.into()),
            refs,
        }
    }
}

fn money(amount: i64) -> String {
    format!("${}.{:07}", amount / 10_000_000, amount % 10_000_000)
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_owned()
}

fn evaluate(conn: &Connection, section: &LensSection, now: i64) -> Result<UiBlockPayload> {
    if !teams_exist(conn, section)? {
        return Ok(table(
            "Team unavailable",
            &["Team"],
            vec![],
            "Edit this view to choose another team.",
        ));
    }
    Ok(match section {
        LensSection::FilteredTasks {
            status,
            team_id,
            limit,
        } => {
            let mut q = conn.prepare(
                "SELECT id FROM tasks WHERE kind IN ('work','routine_run')
                AND (?1 IS NULL OR assignee_team_id=?1)
                AND (?2='[]' OR status IN (SELECT value FROM json_each(?2)))
                ORDER BY updated_at DESC,id DESC LIMIT ?3",
            )?;
            let refs = q
                .query_map(
                    params![
                        team_id.as_ref().map(TeamId::as_str),
                        json!(status).to_string(),
                        limit
                    ],
                    |r| {
                        Ok(EntityRef::Task {
                            id: crate::db::get_id(r, "id")?,
                        })
                    },
                )?
                .collect::<rusqlite::Result<_>>()?;
            snapshot("Recent tasks", refs)
        }
        LensSection::AgentRoster { filter } => {
            let mut q = conn.prepare(
                "SELECT id FROM agents WHERE archived_at IS NULL AND deleted_at IS NULL
                AND (?1='all' OR status=?1 OR (?1='held' AND hold_reason IS NOT NULL))
                ORDER BY name COLLATE NOCASE,id LIMIT 8",
            )?;
            let refs = q
                .query_map([enum_str(filter)], |r| {
                    Ok(EntityRef::Agent {
                        id: crate::db::get_id(r, "id")?,
                    })
                })?
                .collect::<rusqlite::Result<_>>()?;
            snapshot("Agent roster", refs)
        }
        LensSection::RoutineSchedule { include_paused } => {
            let mut q = conn.prepare(
                "SELECT title,kind,at_minute,days,every_hours,time_zone,paused
                 FROM routines WHERE ?1 OR paused=0
                 ORDER BY paused,next_due_at,title,id LIMIT 8",
            )?;
            let rows = q
                .query_map([include_paused], |r| {
                    let schedule = match super::routines::schedule_from_row(r)? {
                        RoutineSchedule::Daily { at } => format!("Daily at {at}"),
                        RoutineSchedule::Weekdays { days, at } => {
                            let days = days.iter().map(enum_str).collect::<Vec<_>>().join(", ");
                            format!("{days} at {at}")
                        }
                        RoutineSchedule::EveryHours { hours } => format!("Every {hours}h"),
                    };
                    let status = if r.get::<_, bool>("paused")? {
                        "Paused"
                    } else {
                        "Active"
                    };
                    Ok(vec![
                        r.get("title")?,
                        schedule,
                        r.get("time_zone")?,
                        status.into(),
                    ])
                })?
                .collect::<rusqlite::Result<_>>()?;
            table(
                "Routine schedule",
                &["Routine", "Schedule", "Time zone", "State"],
                rows,
                "Up to eight routines, in order of next run.",
            )
        }
        LensSection::TeamBudgetSummary { team_ids } => {
            let mut q = conn.prepare(
                "SELECT substr(t.name,1,200),b.limit_e7,b.warn_percent,b.hard_stop
                FROM teams t LEFT JOIN budgets b ON b.team_id=t.id AND b.scope='team'
                WHERE ?1 IS NULL OR t.id IN (SELECT value FROM json_each(?1))
                ORDER BY t.name COLLATE NOCASE,t.id LIMIT 20",
            )?;
            let rows = q
                .query_map([team_ids.as_ref().map(|ids| json!(ids).to_string())], |r| {
                    Ok(vec![
                        r.get(0)?,
                        r.get::<_, Option<i64>>(1)?
                            .map(money)
                            .unwrap_or_else(|| "No limit".into()),
                        r.get::<_, Option<i64>>(2)?
                            .map_or_else(|| "—".into(), |v| format!("{v}%")),
                        match r.get::<_, Option<bool>>(3)? {
                            None => "—",
                            Some(true) => "Yes",
                            Some(false) => "No",
                        }
                        .into(),
                    ])
                })?
                .collect::<rusqlite::Result<_>>()?;
            table(
                "Team budgets",
                &["Team", "Monthly limit", "Warn at", "Hard stop"],
                rows,
                "Up to 20 teams, in alphabetical order.",
            )
        }
        LensSection::SpendComparison { days } => {
            let span = i64::from(*days) * 86_400_000;
            let mut rows = Vec::new();
            let mut q = conn.prepare(
                "SELECT sum(cost_e7) FILTER(WHERE estimate=0),
                        sum(cost_e7) FILTER(WHERE estimate=1),
                        count(*) FILTER(WHERE cost_e7 IS NULL),count(*)
                 FROM costs WHERE created_at>=? AND created_at<?",
            )?;
            for (label, end) in [("Latest", now + 1), ("Previous", now + 1 - span)] {
                let (priced, estimated, unpriced, count): (Option<i64>, Option<i64>, i64, i64) = q
                    .query_row([end - span, end], |r| {
                        Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
                    })?;
                rows.push(vec![
                    label.into(),
                    priced.map(money).unwrap_or_else(|| "—".into()),
                    estimated.map(money).unwrap_or_else(|| "—".into()),
                    if count == 0 {
                        "No reports".into()
                    } else {
                        unpriced.to_string()
                    },
                ]);
            }
            table(
                &format!("Agent spend · {days}-day periods"),
                &["Period", "Priced", "Estimated", "Unpriced rows"],
                rows,
                "Consecutive rolling periods. A dash means no amount was recorded. Excludes Operator turns.",
            )
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spend_keeps_zero_missing_unpriced_and_estimates_distinct() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE costs(created_at INTEGER, cost_e7 INTEGER, estimate INTEGER);
            INSERT INTO costs VALUES (100000000,0,0),(99999999,NULL,0),(1,2500000,1);",
        )
        .unwrap();
        let UiBlockPayload::MetricTable { rows, .. } = evaluate(
            &conn,
            &LensSection::SpendComparison { days: 1 },
            100_000_000,
        )
        .unwrap() else {
            panic!()
        };
        assert_eq!(rows[0], ["Latest", "$0", "—", "1"]);
        assert_eq!(rows[1], ["Previous", "—", "$0.25", "0"]);
    }

    #[test]
    fn migration_0040_preserves_tasks_and_adds_empty_saved_views() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("company.sqlite");
        let migrations = super::super::MIGRATIONS;
        let old = crate::db::open(&path, &migrations[..39]).unwrap();
        old.execute("INSERT INTO tasks(id,number,title,status,kind,priority,created_by,created_at,updated_at) VALUES('a',1,'Before','todo','work','medium','user',1,1)",[]).unwrap();
        drop(old);
        let db = CompanyDb::open(dir.path()).unwrap();
        let conn = db.conn();
        assert!(read(&conn, &CompanyId::new(), None).unwrap().is_empty());
        let result = evaluate(
            &conn,
            &LensSection::FilteredTasks {
                status: vec![TaskStatus::Todo],
                team_id: None,
                limit: 1,
            },
            now_ms(),
        )
        .unwrap();
        assert!(matches!(result,UiBlockPayload::EntitySnapshot{refs,..} if refs.len()==1));
        assert_eq!(money(0), "$0");
        assert_eq!(money(100_000), "$0.01");
    }
}
