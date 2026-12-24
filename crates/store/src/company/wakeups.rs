use rusqlite::{Connection, params};
use zerohead_core::{AgentId, TaskId, WakeReason, WakeupId, enum_str};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Eligibility {
    /// A paused agent can have work waiting for it when it resumes.
    Live,
    /// Closing a blocker or the last child only wakes an active agent.
    ActiveOnly,
}

/// Insert on the caller's connection or transaction. A pending wakeup keeps its
/// original reason and place in the queue. Return true only for a new row.
pub(super) fn insert(
    conn: &Connection,
    agent_id: &AgentId,
    task_id: Option<&TaskId>,
    reason: WakeReason,
    now: i64,
    eligibility: Eligibility,
) -> rusqlite::Result<bool> {
    let added = conn.execute(
        "INSERT INTO wakeups (id, agent_id, task_id, reason, created_at, updated_at)
         SELECT ?1, ?2, ?3, ?4, ?5, ?5
         WHERE EXISTS (SELECT 1 FROM agents
                       WHERE id = ?2 AND archived_at IS NULL AND deleted_at IS NULL
                         AND (?6 OR status = 'active'))
           AND NOT EXISTS (SELECT 1 FROM tasks WHERE id = ?3 AND kind = 'personal')
         ON CONFLICT DO NOTHING",
        params![
            WakeupId::new().as_str(),
            agent_id.as_str(),
            task_id.map(TaskId::as_str),
            enum_str(&reason),
            now,
            eligibility == Eligibility::Live,
        ],
    )?;
    Ok(added == 1)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    use super::Eligibility::{ActiveOnly, Live};
    use super::*;
    use crate::company::tasks::tests::new_task;
    use crate::company::tests::{company_db, new_agent};
    use zerohead_core::{AgentStatus, TaskKind};

    #[test]
    fn insertion_checks_eligibility_and_rolls_back_with_the_caller() {
        let (_dir, db) = company_db();
        let active = db.create_agent(new_agent("Active", None)).unwrap();
        let paused = db.create_agent(new_agent("Paused", None)).unwrap();
        db.set_agent_status(&paused.id, AgentStatus::Paused)
            .unwrap();
        let archived = db.create_agent(new_agent("Archived", None)).unwrap();
        db.archive_agent(&archived.id).unwrap();
        let deleted = db.create_agent(new_agent("Deleted", None)).unwrap();
        db.archive_agent(&deleted.id).unwrap();
        db.delete_agent(&deleted.id).unwrap();
        let task = db.create_task(new_task("Work", Some(&active.id))).unwrap();
        let mut personal = new_task("Reminder", None);
        personal.kind = TaskKind::Personal;
        let personal = db.create_task(personal).unwrap();

        for (agent, task_id, live, active_only) in [
            (&active, None, true, true),
            (&active, Some(&task.id), true, true),
            (&paused, Some(&task.id), true, false),
            (&archived, Some(&task.id), false, false),
            (&deleted, Some(&task.id), false, false),
            (&active, Some(&personal.id), false, false),
        ] {
            for (eligibility, expected) in [(Live, live), (ActiveOnly, active_only)] {
                let reason = if task_id.is_none() {
                    WakeReason::Schedule
                } else {
                    WakeReason::Assignment
                };
                let enqueue = |reason, now| {
                    insert(&db.conn(), &agent.id, task_id, reason, now, eligibility).unwrap()
                };
                assert_eq!(
                    enqueue(reason, 42),
                    expected,
                    "{} {task_id:?} {eligibility:?}",
                    agent.name
                );
                assert!(!enqueue(WakeReason::Manual, 43));
                let pending = db.pending_wakeups().unwrap();
                assert_eq!(pending.len(), usize::from(expected));
                if let [wake] = pending.as_slice() {
                    assert_eq!(wake.agent_id, agent.id);
                    assert_eq!(wake.task_id.as_ref(), task_id);
                    assert_eq!(wake.reason, reason);
                    assert_eq!((wake.created_at, wake.updated_at), (42, 42));
                    db.drop_wakeup(&wake.id).unwrap();
                }
            }
        }

        let mut conn = db.conn();
        let tx = conn.transaction().unwrap();
        assert!(insert(&tx, &active.id, None, WakeReason::Manual, 44, Live).unwrap());
        tx.rollback().unwrap();
        drop(conn);
        assert!(db.pending_wakeups().unwrap().is_empty());
    }

    #[test]
    fn only_one_wakeup_insert_in_the_workspace() {
        fn collect(dir: &Path, writers: &mut Vec<PathBuf>) {
            for entry in fs::read_dir(dir).unwrap() {
                let entry = entry.unwrap();
                let path = entry.path();
                if entry.file_type().unwrap().is_dir() {
                    if entry.file_name() != "tests" {
                        collect(&path, writers);
                    }
                } else if matches!(
                    path.extension().and_then(|s| s.to_str()),
                    Some("rs" | "sql")
                ) {
                    let source = fs::read_to_string(&path).unwrap().to_ascii_lowercase();
                    if !source.contains("wakeups") {
                        continue;
                    }
                    // Match the target even with INSERT OR IGNORE, quotes or line breaks.
                    let mut words = source
                        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                        .filter(|s| !s.is_empty())
                        .peekable();
                    while let Some(word) = words.next() {
                        if word == "into" && words.peek() == Some(&"wakeups") {
                            writers.push(path.clone());
                        }
                    }
                }
            }
        }

        let store = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut writers = Vec::new();
        collect(store.parent().unwrap(), &mut writers);
        assert_eq!(writers, [store.join("src/company/wakeups.rs")]);
    }
}
