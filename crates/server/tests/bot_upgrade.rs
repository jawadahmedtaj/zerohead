//! Upgrade baseline tests for plan 51 (`U0`).
//!
//! Opens a populated company-42 / install-27 temporary home with today's server twice,
//! asserts that every entity, message order, waiting state, file, and attachment survives
//! untouched without launching any run, and proves that a damaged copy trips the checks.

mod common;

#[path = "common/bot_upgrade_fixtures.rs"]
mod fixtures;

use std::sync::atomic::Ordering;

use rusqlite::Connection;
use zerohead_store::Store;

use fixtures::{
    BASELINE_COMPANY_VERSION, BASELINE_INSTANCE_VERSION, BaselineHome, CHAT_DORA_320_ID, OldRows,
    assert_all_store_invariants, build_baseline_home, capture_counts,
    check_assistants_and_320_messages, check_company_and_agents, check_ws_readback_and_attachments,
    old_rows, read_user_version, start_baseline_server,
};

#[tokio::test]
async fn filled_42_27_baseline_opens_twice_without_data_loss_or_runs() {
    let home = build_baseline_home();
    assert_eq!(
        read_user_version(&home.company_db_path()),
        BASELINE_COMPANY_VERSION
    );
    assert_eq!(
        read_user_version(&home.instance_db_path()),
        BASELINE_INSTANCE_VERSION
    );

    let company_before = old_rows(&home.company_db_path());
    let instance_before = old_rows(&home.instance_db_path());

    // First open: upgrades company schema 42 -> current (43+), recovers orphaned runs once,
    // and starts zero agent runs.
    let (server, starts_first) = start_baseline_server(&home).await;
    assert!(
        read_user_version(&home.company_db_path()) >= 43,
        "opening baseline must migrate company.sqlite past 42"
    );
    assert_eq!(
        read_user_version(&home.instance_db_path()),
        BASELINE_INSTANCE_VERSION
    );
    // Run one explicit scheduler pass while held (runs_per_hour = 0) to prove no wakeup
    // starts a run or gets dropped/duplicated on open.
    server.engine().tick().await.expect("first held tick");
    assert_all_store_invariants(server.store(), &home);
    let inherited:i64=Connection::open(home.company_db_path()).unwrap()
        .query_row("SELECT count(*) FROM bot_chats WHERE answer_only<>0 OR adapter_override IS NOT NULL OR starting_words IS NOT NULL",[],|r|r.get(0)).unwrap();
    assert_eq!(inherited, 0);
    let counts_after_first = capture_counts(server.store());
    check_ws_readback_and_attachments(&server).await;
    assert_eq!(
        starts_first.load(Ordering::SeqCst),
        0,
        "opening baseline must never launch a run"
    );
    tokio::time::timeout(common::PATIENCE, server.shutdown())
        .await
        .expect("first shutdown hung");

    assert_only_expected_changes(&company_before, &instance_before, &home);

    // Second open on the same home: idempotent, nothing woken twice, still zero runs.
    let (server_again, starts_second) = start_baseline_server(&home).await;
    server_again
        .engine()
        .tick()
        .await
        .expect("second held tick");
    assert_all_store_invariants(server_again.store(), &home);
    let counts_after_second = capture_counts(server_again.store());
    assert_eq!(
        counts_after_second, counts_after_first,
        "second open must leave every entity count identical"
    );
    check_ws_readback_and_attachments(&server_again).await;
    assert_only_expected_changes(&company_before, &instance_before, &home);
    assert_eq!(
        starts_second.load(Ordering::SeqCst),
        0,
        "reopening baseline must never launch a run"
    );
    tokio::time::timeout(common::PATIENCE, server_again.shutdown())
        .await
        .expect("second shutdown hung");
}

/// What opening an old install changes, and why. A package that changes more adds its line here.
const EXPECTED_CHANGES: &[(&str, &[&str])] = &[
    // This test's own limit of no runs an hour.
    ("agents ", &["limited_until", "updated_at"]),
    // The next time is worked out again at every start. Nothing is caught up.
    ("routines ", &["next_due_at"]),
    // The two runs that were going when the program stopped, their tasks and wakeups.
    (
        "runs '019c0000-0000-7000-8000-00000000500",
        &[
            "status",
            "finished_at",
            "error",
            "updated_at",
            "estimated_cost_e7",
        ],
    ),
    (
        "tasks '019c0000-0000-7000-8000-00000000301",
        &["checkout_run_id", "updated_at"],
    ),
    (
        "wakeups '019c0000-0000-7000-8000-00000000400",
        &["status", "updated_at"],
    ),
    // This test signs in as the laptop.
    ("devices ", &["last_seen_at", "updated_at"]),
    // A usage window that ended long ago.
    (
        "usage_limit_state 'codex'",
        &["limited", "label", "used_pct", "resets_at", "updated_at"],
    ),
];

fn assert_only_expected_changes(company: &OldRows, instance: &OldRows, home: &BaselineHome) {
    let mut changed = company.changed(&home.company_db_path());
    changed.extend(instance.changed(&home.instance_db_path()));
    let recovered = changed.iter().filter(|c| c.starts_with("runs ")).count();
    assert_eq!(recovered, 9, "only the two interrupted runs are closed");
    changed.retain(|change| {
        !EXPECTED_CHANGES.iter().any(|(row, columns)| {
            change.starts_with(row)
                && columns
                    .iter()
                    .any(|column| change.contains(&format!(": {column} ")))
        })
    });
    assert!(
        changed.is_empty(),
        "an update changed old data:\n{}",
        changed.join("\n")
    );
}

#[test]
fn damaged_baseline_trips_invariant_checks() {
    // Damage 1: delete one message from the 320-message assistant chat -> must fail.
    let home_missing_row = build_baseline_home();
    {
        let conn = Connection::open(home_missing_row.company_db_path()).unwrap();
        let deleted = conn
            .execute(
                "DELETE FROM task_comments WHERE id = '019c0000-0000-7000-8000-000000010160' AND task_id = ?1",
                [CHAT_DORA_320_ID],
            )
            .unwrap();
        assert_eq!(deleted, 1);
    }
    let store = Store::open(&home_missing_row.home).unwrap();
    let missing_row_result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        check_assistants_and_320_messages(&store);
    }));
    assert!(
        missing_row_result.is_err(),
        "deleting a row from the 320-message chat must fail the invariant check"
    );

    // Damage to values no named check looks at: an amount, a comment on a task, a lost event.
    let home = build_baseline_home();
    let before = old_rows(&home.company_db_path());
    Connection::open(home.company_db_path())
        .unwrap()
        .execute_batch(
            "UPDATE costs SET cost_e7=1 WHERE id='019c0000-0000-7000-8000-00000000c101';
             UPDATE task_comments SET body='' WHERE id='019c0000-0000-7000-8000-000000006012';
             DELETE FROM trigger_events WHERE id='019c0000-0000-7000-8000-000000008202';",
        )
        .unwrap();
    assert_eq!(
        before.changed(&home.company_db_path()),
        [
            "costs '019c0000-0000-7000-8000-00000000c101': cost_e7 480000 -> 1",
            "task_comments '019c0000-0000-7000-8000-000000006012': body \
             'Updated onboarding copy is ready for review.' -> ''",
            "trigger_events '019c0000-0000-7000-8000-000000008202': gone",
        ]
    );

    // Damage 2: alter one agent's multilingual instructions text -> must fail.
    let home_changed_text = build_baseline_home();
    {
        let conn = Connection::open(home_changed_text.company_db_path()).unwrap();
        let updated = conn
            .execute(
                "UPDATE agents SET instructions = 'corrupted instructions' WHERE id = '019c0000-0000-7000-8000-000000002013'",
                [],
            )
            .unwrap();
        assert_eq!(updated, 1);
    }
    let store = Store::open(&home_changed_text.home).unwrap();
    let changed_text_result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        check_company_and_agents(&store);
    }));
    assert!(
        changed_text_result.is_err(),
        "corrupting an agent's text must fail the invariant check"
    );
}
