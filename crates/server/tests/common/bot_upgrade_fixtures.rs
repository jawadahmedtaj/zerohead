//! Shared baseline fixture builder and upgrade invariants for plan 51 (`U0`).
//!
//! Builds a populated temporary zerohead home at schema versions **company 42 / install 27**
//! (the exact state before plan 51 migrations begin) by applying the repository's first 42 company
//! migrations and first 27 instance migrations from disk via `rusqlite`, loading deterministic
//! synthetic SQL fixtures, and writing the matching company memory, independent-agent memory,
//! project/task folder, and attachment files.
//!
//! # Invariant evolution table (which later plan-51 package may update each check)
//!
//! | Invariant | Package that may change it | Notes |
//! |---|---|---|
//! | `check_company_and_agents` | **F1** | `agents.instructions` stays approved soul text; F1 reconciles `soul.md` and `memory.md` files |
//! | `check_assistants_and_320_messages` | **C0, C2** | C0 backfills timeline entries; C2 picks which open chat becomes the main chat and maps others to threads |
//! | `check_work_tasks_and_relations` | **R1, C2** | Task counts/IDs/relations stay intact; C2 updates intro handling only for new agents |
//! | `check_waiting_items_and_recovery` | **R1, R2, C0** | R1 attaches legacy roots (`run_roots`) to pre-upgrade pending work/requests; R2 adds automation authority |
//! | `check_automations` | **R2** | Running/paused routines, triggers, and heartbeat agent keep running under grandfathered schedules |
//! | `check_money_and_usage` | — | Budgets, priced/unpriced/estimated costs, incidents, and usage windows must not change |
//! | `check_install_side` | **X1, X2** | Standalone chats stay readable across C2..X1; X1 turns off new writes without deleting data |
//! | `check_files_and_attachments` | **F1** | Company memory, independent agent memory, task folder, and old attachments remain readable |
//! | `OldRows::changed` | **any** | Every old row and column stays as it was, except those the test names |
//! | `check_ws_readback_and_attachments` | **C2** | `/ws` readback of entities, 320-message order, and binary `attachments.read` chunks |

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use base64::Engine as _;
use rusqlite::{Connection, TransactionBehavior};
use serde_json::json;
use zerohead_core::{
    AdapterKind, AgentId, AgentStatus, AgentTrust, ApprovalId, ApprovalStatus, AttachmentId,
    AttachmentKind, BudgetId, BudgetScope, ChatPlatform, CompanyId, DeviceId, ProjectId, RoutineId,
    RunId, RunStatus, StandaloneChatId, TaskId, TaskKind, TaskStatus, TeamId, TriggerId, UiBlockId,
    UiBlockStatus, UiBlocksListParams, WakeReason, WakeupId,
};
use zerohead_engine::EngineConfig;
use zerohead_memory::{Author, MemoryRepo};
use zerohead_runner::{AgentAdapter, RunHandle, RunSpec, RunnerError};
use zerohead_server::{
    Config, PushMessage, PushTransport, RunsPerHourOverride, Server, harness::HarnessOptions,
};
use zerohead_store::{BotEntryKind, BotEntryRef, ChatCursor, RunFilter, Store, TaskFilter};

use crate::common::{Client, post};

pub const BASELINE_COMPANY_VERSION: u32 = 42;
pub const BASELINE_INSTANCE_VERSION: u32 = 27;

// Fixed synthetic IDs used across the SQL fixtures and invariant checks.
pub const COMPANY_ID: &str = "019c0000-0000-7000-8000-000000000001";
pub const DEVICE_LAPTOP_ID: &str = "019c0000-0000-7000-8000-000000000101";
pub const DEVICE_PHONE_ID: &str = "019c0000-0000-7000-8000-000000000102";
pub const DEVICE_LAPTOP_TOKEN: &str = "fixture-device-laptop-0001";

pub const PROJECT_ID: &str = "019c0000-0000-7000-8000-000000001001";
pub const TEAM_PLATFORM_ID: &str = "019c0000-0000-7000-8000-000000002501";

pub const AGENT_ADA_ID: &str = "019c0000-0000-7000-8000-000000002001";
pub const AGENT_BO_ID: &str = "019c0000-0000-7000-8000-000000002002";
pub const AGENT_CY_ID: &str = "019c0000-0000-7000-8000-000000002003";
pub const AGENT_DORA_ID: &str = "019c0000-0000-7000-8000-000000002004";
pub const AGENT_ELI_ID: &str = "019c0000-0000-7000-8000-000000002005";
pub const AGENT_FAY_ID: &str = "019c0000-0000-7000-8000-000000002006";
pub const AGENT_GUS_ID: &str = "019c0000-0000-7000-8000-000000002007";
pub const AGENT_HAL_ID: &str = "019c0000-0000-7000-8000-000000002008";
pub const AGENT_IVY_ID: &str = "019c0000-0000-7000-8000-000000002009";
pub const AGENT_JIN_ID: &str = "019c0000-0000-7000-8000-000000002010";
pub const AGENT_KIP_ID: &str = "019c0000-0000-7000-8000-000000002011";
pub const AGENT_LIN_ID: &str = "019c0000-0000-7000-8000-000000002012";
pub const AGENT_MEI_ID: &str = "019c0000-0000-7000-8000-000000002013";
pub const AGENT_NOA_ID: &str = "019c0000-0000-7000-8000-000000002014";

pub const TASK_OPEN_OVERRIDE_ID: &str = "019c0000-0000-7000-8000-000000003001";
pub const TASK_BLOCKED_ID: &str = "019c0000-0000-7000-8000-000000003002";
pub const TASK_IN_REVIEW_ID: &str = "019c0000-0000-7000-8000-000000003003";
pub const TASK_DONE_ROUTINE_ID: &str = "019c0000-0000-7000-8000-000000003004";
pub const TASK_CANCELLED_ID: &str = "019c0000-0000-7000-8000-000000003005";
pub const TASK_PARENT_ID: &str = "019c0000-0000-7000-8000-000000003006";
pub const TASK_CHILD_OPEN_ID: &str = "019c0000-0000-7000-8000-000000003007";
pub const TASK_CHILD_DONE_ID: &str = "019c0000-0000-7000-8000-000000003008";
pub const TASK_TEAM_ASKED_ID: &str = "019c0000-0000-7000-8000-000000003009";
pub const TASK_FAY_INTRO_ID: &str = "019c0000-0000-7000-8000-000000003010";
pub const TASK_ORPHAN_RUNNING_ID: &str = "019c0000-0000-7000-8000-000000003011";
pub const TASK_ORPHAN_QUEUED_ID: &str = "019c0000-0000-7000-8000-000000003012";
pub const TASK_APPROVALS_ID: &str = "019c0000-0000-7000-8000-000000003013";
pub const TASK_FALLBACK_ID: &str = "019c0000-0000-7000-8000-000000003014";
pub const TASK_PROMOTED_ID: &str = "019c0000-0000-7000-8000-000000003015";
pub const TASK_TRIGGER_ID: &str = "019c0000-0000-7000-8000-000000003016";

pub const CHAT_DORA_OLDEST_ID: &str = "019c0000-0000-7000-8000-000000003017";
pub const CHAT_DORA_320_ID: &str = "019c0000-0000-7000-8000-000000003018";
pub const CHAT_DORA_MEDIA_ID: &str = "019c0000-0000-7000-8000-000000003019";
pub const CHAT_DORA_NEWEST_ID: &str = "019c0000-0000-7000-8000-000000003020";
pub const CHAT_DORA_CLOSED_ID: &str = "019c0000-0000-7000-8000-000000003021";
pub const CHAT_IVY_LOW_TRUST_ID: &str = "019c0000-0000-7000-8000-000000003022";
pub const TASK_PERSONAL_ID: &str = "019c0000-0000-7000-8000-000000003023";
pub const TASK_REPORT_MANAGER_ID: &str = "019c0000-0000-7000-8000-000000003024";

pub const WAKEUP_PENDING_TASK_ID: &str = "019c0000-0000-7000-8000-000000004001";
pub const WAKEUP_PENDING_NOTASK_ID: &str = "019c0000-0000-7000-8000-000000004002";
pub const WAKEUP_PENDING_FALLBACK_ID: &str = "019c0000-0000-7000-8000-000000004003";
pub const WAKEUP_CLAIMED_RUNNING_ID: &str = "019c0000-0000-7000-8000-000000004004";
pub const WAKEUP_CLAIMED_QUEUED_ID: &str = "019c0000-0000-7000-8000-000000004005";
pub const WAKEUP_PENDING_PAUSED_INTRO_ID: &str = "019c0000-0000-7000-8000-000000004006";

pub const RUN_ORPHAN_RUNNING_ID: &str = "019c0000-0000-7000-8000-000000005001";
pub const RUN_ORPHAN_QUEUED_ID: &str = "019c0000-0000-7000-8000-000000005002";

pub const ROUTINE_RUNNING_ID: &str = "019c0000-0000-7000-8000-000000007001";
pub const ROUTINE_PAUSED_ID: &str = "019c0000-0000-7000-8000-000000007002";
pub const TRIGGER_ID: &str = "019c0000-0000-7000-8000-000000008101";

pub const ATT_COMPANY_IMAGE_ID: &str = "019c0000-0000-7000-8000-000000009001";
pub const ATT_COMPANY_VIDEO_ID: &str = "019c0000-0000-7000-8000-000000009002";
pub const ATT_COMPANY_AUDIO_ID: &str = "019c0000-0000-7000-8000-000000009003";
pub const ATT_COMPANY_LINK_ID: &str = "019c0000-0000-7000-8000-000000009004";

pub const UI_BLOCK_OPEN_ID: &str = "019c0000-0000-7000-8000-000000009501";
pub const UI_BLOCK_ANSWERED_ID: &str = "019c0000-0000-7000-8000-000000009502";

pub const APPROVAL_PENDING_ID: &str = "019c0000-0000-7000-8000-00000000a001";
pub const APPROVAL_DECIDED_UNSHOWN_ID: &str = "019c0000-0000-7000-8000-00000000a002";
pub const APPROVAL_PENDING_HIRE_ID: &str = "019c0000-0000-7000-8000-00000000a003";

pub const INBOX_OPEN_QUESTION_ID: &str = "019c0000-0000-7000-8000-00000000b001";
pub const INBOX_UNREAD_NOTE_ID: &str = "019c0000-0000-7000-8000-00000000b004";
pub const INBOX_ANSWERED_ID: &str = "019c0000-0000-7000-8000-00000000b005";

pub const BUDGET_COMPANY_ID: &str = "019c0000-0000-7000-8000-00000000c001";
pub const BUDGET_TEAM_ID: &str = "019c0000-0000-7000-8000-00000000c002";
pub const BUDGET_AGENT_ID: &str = "019c0000-0000-7000-8000-00000000c003";

pub const SC_WITH_COMPANY_ID: &str = "019c0000-0000-7000-8000-000000000301";
pub const SC_NO_COMPANY_ID: &str = "019c0000-0000-7000-8000-000000000302";
pub const ATT_SC_IMAGE_ID: &str = "019c0000-0000-7000-8000-000000000351";
pub const ATT_SC_AUDIO_ID: &str = "019c0000-0000-7000-8000-000000000352";
pub const ATT_SC_LINK_ID: &str = "019c0000-0000-7000-8000-000000000353";

/// Minimal valid 1x1 PNG (67 bytes; SHA-256 matches SQL rows).
pub const FIXTURE_PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0a, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0d, 0x0a, 0x2d, 0xb4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae,
    0x42, 0x60, 0x82,
];

/// Minimal valid MP4 ftyp header (24 bytes; SHA-256 matches SQL rows).
pub const FIXTURE_MP4: &[u8] = b"\x00\x00\x00\x18ftypisom\x00\x00\x02\x00isomiso2";

/// Minimal valid RIFF/WAVE header (44 bytes; SHA-256 matches SQL rows).
pub const FIXTURE_WAV: &[u8] =
    b"RIFF\x24\x00\x00\x00WAVEfmt \x10\x00\x00\x00\x01\x00\x01\x00\x40\x1f\x00\x00\x80\x3e\x00\x00\x02\x00\x10\x00data\x00\x00\x00\x00";

const INSTANCE_FIXTURE_SQL: &str = include_str!("../fixtures/bot_upgrade/instance.sql");
const COMPANY_FIXTURE_SQL: &str = include_str!("../fixtures/bot_upgrade/company.sql");

/// A populated temporary baseline install ready to be opened by the server.
pub struct BaselineHome {
    pub dir: tempfile::TempDir,
    pub home: PathBuf,
    pub project_dir: PathBuf,
}

impl BaselineHome {
    pub fn company_dir(&self) -> PathBuf {
        self.home.join("companies").join(COMPANY_ID)
    }

    pub fn company_db_path(&self) -> PathBuf {
        self.company_dir().join("company.sqlite")
    }

    pub fn instance_db_path(&self) -> PathBuf {
        self.home.join("instance.sqlite")
    }
}

/// Push sender that fails if a test ever tries to reach a push service.
struct NoPush;

impl PushTransport for NoPush {
    fn send(&self, _: &PushMessage) -> Result<u16, String> {
        Err("upgrade tests must not contact push services".into())
    }
}

/// Adapter that panics immediately if opening/upgrading an install ever tries to launch a run.
pub struct PanicAdapter {
    starts: Arc<AtomicUsize>,
}

impl PanicAdapter {
    pub fn install(config: &mut Config) -> Arc<AtomicUsize> {
        let starts = Arc::new(AtomicUsize::new(0));
        let counter = starts.clone();
        let adapter = Arc::new(Self { starts: counter });
        config.engine.adapters = Arc::new(move |_| Ok(adapter.clone() as Arc<dyn AgentAdapter>));
        starts
    }
}

#[async_trait]
impl AgentAdapter for PanicAdapter {
    fn kind(&self) -> AdapterKind {
        AdapterKind::ClaudeCode
    }

    async fn start(&self, spec: RunSpec) -> Result<RunHandle, RunnerError> {
        self.starts.fetch_add(1, Ordering::SeqCst);
        panic!(
            "PanicAdapter started unexpectedly during upgrade/open for agent {} run {}",
            spec.agent_id, spec.run_id
        );
    }
}

/// Builds a fresh temporary install populated at schema versions **company 42 / install 27**.
///
/// Migrations are read directly from `crates/store/migrations/{company,instance}/` on disk,
/// sorted by filename, and applied one per `IMMEDIATE` transaction with `PRAGMA user_version`
/// bumped up to 42 / 27 — matching `crates/store/src/db.rs` without copying schema SQL.
pub fn build_baseline_home() -> BaselineHome {
    let dir = tempfile::tempdir().expect("create tempdir");
    let home = dir.path().join("data");
    let project_dir = dir.path().join("project-core");
    let company_dir = home.join("companies").join(COMPANY_ID);
    std::fs::create_dir_all(&company_dir).expect("create company dir");
    std::fs::create_dir_all(&project_dir).expect("create project dir");

    // Project / task folder fixture file.
    let task_folder = project_dir.join("tasks").join("task-0001");
    std::fs::create_dir_all(&task_folder).expect("create task folder");
    std::fs::write(
        task_folder.join("notes.md"),
        "# Task 1 workspace notes\n\nCache invalidation fixture notes.\n",
    )
    .expect("write task folder file");

    // Build instance.sqlite at user_version = 27.
    let migrations_root = workspace_root().join("crates/store/migrations");
    apply_migrations_up_to(
        &home.join("instance.sqlite"),
        &migrations_root.join("instance"),
        BASELINE_INSTANCE_VERSION,
    );
    exec_fixture_sql(&home.join("instance.sqlite"), INSTANCE_FIXTURE_SQL);

    // Build company.sqlite at user_version = 42.
    apply_migrations_up_to(
        &company_dir.join("company.sqlite"),
        &migrations_root.join("company"),
        BASELINE_COMPANY_VERSION,
    );
    let project_path_sql = project_dir.to_string_lossy().replace('\'', "''");
    let company_sql = COMPANY_FIXTURE_SQL.replace("__FIXTURE_PROJECT_PATH__", &project_path_sql);
    exec_fixture_sql(&company_dir.join("company.sqlite"), &company_sql);

    // Company memory git repo (`<company>/memory/`).
    let owner = Author {
        name: "Owner".into(),
        id: "user".into(),
    };
    let company_mem = MemoryRepo::open(&company_dir).expect("open company memory");
    company_mem
        .write(
            "knowledge/q4-roadmap.md",
            "# Q4 Roadmap\n\nMilestones: launch, onboarding, and billing.\n",
            &owner,
            "Seed company knowledge",
        )
        .expect("write company memory page");
    company_mem
        .write(
            "teams/019c0000-0000-7000-8000-000000002501/runbook.md",
            "# Platform Runbook\n\nVerify migrations before deploying.\n",
            &owner,
            "Seed team memory page",
        )
        .expect("write team memory page");
    drop(company_mem);

    // Independent assistant Dora's own memory git repo (`<company>/agents/<id>/memory/`).
    let dora_root = company_dir.join("agents").join(AGENT_DORA_ID);
    let dora_mem = MemoryRepo::open(&dora_root).expect("open Dora own memory");
    dora_mem
        .write(
            "knowledge/research-style.md",
            "# Research Style\n\nKeep briefs under five bullets with sources.\n",
            &Author {
                name: "Dora".into(),
                id: format!("agent:{AGENT_DORA_ID}"),
            },
            "Seed independent agent memory",
        )
        .expect("write Dora memory page");
    drop(dora_mem);

    // Company attachment files matching SQL rows in `attachments`.
    let company_att = company_dir.join("attachments");
    write_file(
        &company_att
            .join("images")
            .join(format!("{ATT_COMPANY_IMAGE_ID}.png")),
        FIXTURE_PNG,
    );
    write_file(
        &company_att
            .join("videos")
            .join(format!("{ATT_COMPANY_VIDEO_ID}.mp4")),
        FIXTURE_MP4,
    );
    write_file(
        &company_att
            .join("audio")
            .join(format!("{ATT_COMPANY_AUDIO_ID}.wav")),
        FIXTURE_WAV,
    );

    // Standalone chat attachment files matching SQL rows in `standalone_chat_attachments`.
    let sc1_att = home
        .join("chats")
        .join(SC_WITH_COMPANY_ID)
        .join("attachments");
    write_file(
        &sc1_att
            .join("images")
            .join(format!("{ATT_SC_IMAGE_ID}.png")),
        FIXTURE_PNG,
    );
    let sc2_att = home
        .join("chats")
        .join(SC_NO_COMPANY_ID)
        .join("attachments");
    write_file(
        &sc2_att.join("audio").join(format!("{ATT_SC_AUDIO_ID}.wav")),
        FIXTURE_WAV,
    );

    BaselineHome {
        dir,
        home,
        project_dir,
    }
}

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates dir")
        .parent()
        .expect("workspace root")
        .to_path_buf()
}

fn apply_migrations_up_to(db_path: &Path, migrations_dir: &Path, target_version: u32) {
    let mut files: Vec<PathBuf> = std::fs::read_dir(migrations_dir)
        .unwrap_or_else(|e| panic!("read migrations dir {}: {e}", migrations_dir.display()))
        .map(|entry| entry.expect("dir entry").path())
        .filter(|path| path.extension().and_then(|e| e.to_str()) == Some("sql"))
        .collect();
    files.sort();
    assert!(
        files.len() >= target_version as usize,
        "expected at least {target_version} migrations in {}, found {}",
        migrations_dir.display(),
        files.len()
    );

    let mut conn = Connection::open(db_path).expect("open sqlite db");
    conn.busy_timeout(Duration::from_secs(5))
        .expect("busy_timeout");
    conn.pragma_update(None, "journal_mode", "WAL")
        .expect("wal");
    conn.pragma_update(None, "synchronous", "NORMAL")
        .expect("sync");
    conn.pragma_update(None, "foreign_keys", true).expect("fk");

    for (idx, file) in files.iter().take(target_version as usize).enumerate() {
        let sql = std::fs::read_to_string(file)
            .unwrap_or_else(|e| panic!("read migration {}: {e}", file.display()));
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .expect("begin migration tx");
        tx.execute_batch(&sql)
            .unwrap_or_else(|e| panic!("apply migration {}: {e}", file.display()));
        tx.pragma_update(None, "user_version", (idx + 1) as u32)
            .expect("set user_version");
        tx.commit().expect("commit migration");
    }

    let version: u32 = conn
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .expect("read user_version");
    assert_eq!(
        version,
        target_version,
        "user_version mismatch on {}",
        db_path.display()
    );
}

fn exec_fixture_sql(db_path: &Path, sql: &str) {
    let mut conn = Connection::open(db_path).expect("open sqlite for fixture");
    conn.pragma_update(None, "foreign_keys", true).expect("fk");
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .expect("begin fixture tx");
    tx.execute_batch(sql).expect("load fixture SQL");
    tx.commit().expect("commit fixture SQL");

    let mut stmt = conn.prepare("PRAGMA foreign_key_check").expect("fk check");
    let violations: Vec<String> = stmt
        .query_map([], |row| {
            Ok(format!(
                "table={} rowid={} parent={}",
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, String>(2)?,
            ))
        })
        .expect("run fk check")
        .map(|r| r.expect("fk row"))
        .collect();
    assert!(
        violations.is_empty(),
        "foreign key violations in {}: {violations:?}",
        db_path.display()
    );
}

fn write_file(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("create parent dir");
    }
    std::fs::write(path, bytes).expect("write fixture file");
}

/// Starts a server against an existing `BaselineHome` with:
/// - `PanicAdapter` (so any accidental run launch panics and increments `starts`)
/// - `runs_per_hour_override = Flag(0)` and a 1-hour tick (holding the scheduler, matching
///   `instance_settings` tests, so pending wakeups stay pending across opens)
/// - `NoPush` and isolated harness search path (never touches real tools or services).
pub async fn start_baseline_server(home: &BaselineHome) -> (Server, Arc<AtomicUsize>) {
    let mut config = Config {
        home: home.home.clone(),
        bind: IpAddr::V4(Ipv4Addr::LOCALHOST),
        port: 0,
        web_dir: Some(home.dir.path().join("no-web-app")),
        allowed_hosts: Vec::new(),
        engine: EngineConfig {
            tick: Duration::from_secs(3600),
            ..EngineConfig::default()
        },
        max_runs_override: None,
        runs_per_hour_override: Some(RunsPerHourOverride::Flag(0)),
        push: Some(Arc::new(NoPush)),
        connect_url: None,
        update: Default::default(),
        harness: HarnessOptions {
            home: Some(home.dir.path().join("harness-home")),
            search: Some(Vec::new()),
            ..Default::default()
        },
        composio_cli: zerohead_server::ComposioCliOptions {
            search_path: false,
            ..Default::default()
        },
    };
    let starts = PanicAdapter::install(&mut config);
    let server = Server::start(config).await.expect("start baseline server");
    (server, starts)
}

/// Captures a stable structural snapshot of all key baseline counts so reopening a home twice
/// can be proved idempotent without depending on wall-clock timestamps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BaselineCounts {
    pub companies: usize,
    pub devices: usize,
    pub standalone_chats: usize,
    pub live_agents: usize,
    pub archived_agents: usize,
    pub deleted_agents: usize,
    pub teams: usize,
    pub non_chat_tasks: usize,
    pub all_tasks: usize,
    pub dora_320_comments: usize,
    pub pending_wakeups: usize,
    pub runs: usize,
    pub pending_approvals: usize,
    pub all_approvals: usize,
    pub routines: usize,
    pub triggers: usize,
    pub trigger_events: usize,
    pub budgets: usize,
    pub incidents: usize,
    pub usage_windows: usize,
    pub open_inbox_items: usize,
    pub all_inbox_items: usize,
    pub ui_blocks: usize,
    pub company_attachments: usize,
}

pub fn capture_counts(store: &Store) -> BaselineCounts {
    let db = store
        .company(&CompanyId::from(COMPANY_ID))
        .expect("company db");
    let now = zerohead_core::now_ms();
    let inbox_open = db.list_inbox_items(false, now).expect("open inbox");
    let inbox_all = db.list_inbox_items(true, now).expect("all inbox");
    BaselineCounts {
        companies: store.list_companies().unwrap().len(),
        devices: store.list_devices().unwrap().len(),
        standalone_chats: store
            .list_standalone_chats(true, None, false)
            .unwrap()
            .len(),
        live_agents: db.list_agents().unwrap().len(),
        archived_agents: db.list_archived_agents().unwrap().len(),
        deleted_agents: db.list_deleted_agents().unwrap().len(),
        teams: db.list_teams().unwrap().len(),
        non_chat_tasks: db.list_tasks(&TaskFilter::default()).unwrap().len(),
        all_tasks: db
            .list_tasks(&TaskFilter {
                include_chat: true,
                ..TaskFilter::default()
            })
            .unwrap()
            .len(),
        dora_320_comments: db
            .list_comments(&TaskId::from(CHAT_DORA_320_ID))
            .unwrap()
            .len(),
        pending_wakeups: db.pending_wakeups().unwrap().len(),
        runs: db.list_runs(&RunFilter::default(), 100).unwrap().len(),
        pending_approvals: db
            .list_approvals(Some(ApprovalStatus::Pending), 50)
            .unwrap()
            .len(),
        all_approvals: db.list_approvals(None, 50).unwrap().len(),
        routines: db.list_routines(None).unwrap().len(),
        triggers: db.list_triggers(None, now).unwrap().len(),
        trigger_events: db
            .list_trigger_events(Some(&TriggerId::from(TRIGGER_ID)), 50)
            .unwrap()
            .len(),
        budgets: db.list_budgets().unwrap().len(),
        incidents: db.list_incidents().unwrap().len(),
        usage_windows: store.list_usage_windows().unwrap().len(),
        open_inbox_items: inbox_open.items.len(),
        all_inbox_items: inbox_all.items.len(),
        ui_blocks: db
            .list_ui_blocks(&UiBlocksListParams {
                company_id: CompanyId::from(COMPANY_ID),
                task_id: None,
                assistant_thread_id: None,
                status: None,
            })
            .unwrap()
            .len(),
        company_attachments: db
            .list_attachments(&TaskId::from(CHAT_DORA_MEDIA_ID), None)
            .unwrap()
            .len(),
    }
}

/// Connects and authenticates a `/ws` client using the pre-seeded Laptop device token.
pub async fn ws_client_with_seeded_device(server: &Server) -> Client {
    let url = format!("ws://{}/ws", server.address());
    let (socket, _) = tokio_tungstenite::connect_async(url)
        .await
        .expect("connect ws");
    let mut client = Client::from_socket(socket);
    client
        .ok("auth.login", json!({"token": DEVICE_LAPTOP_TOKEN}))
        .await;
    client
}

// =============================================================================
// Named invariant checks (reusable across later plan-51 migration packages)
// =============================================================================

/// Runs every store-level and filesystem invariant against an opened `Store`.
pub fn assert_all_store_invariants(store: &Store, home: &BaselineHome) {
    check_company_and_agents(store);
    check_assistants_and_320_messages(store);
    check_chat_timeline(store);
    check_work_tasks_and_relations(store);
    check_waiting_items_and_recovery(store);
    check_automations(store);
    check_money_and_usage(store);
    check_install_side(store);
    check_files_and_attachments(store, home);
}

/// Invariant 1: company, team, and all 14 agent archetypes (live, paused, archived, deleted).
pub fn check_company_and_agents(store: &Store) {
    let companies = store.list_companies().expect("list companies");
    assert_eq!(companies.len(), 1);
    assert_eq!(companies[0].id.as_str(), COMPANY_ID);
    assert_eq!(companies[0].name, "Acme Upgrade Fixture Co");

    let db = store
        .company(&CompanyId::from(COMPANY_ID))
        .expect("open company db");
    let teams = db.list_teams().expect("list teams");
    assert_eq!(teams.len(), 1);
    assert_eq!(teams[0].id.as_str(), TEAM_PLATFORM_ID);
    assert_eq!(teams[0].name, "Platform");
    assert_eq!(
        teams[0].parent_agent_id.as_ref().map(AgentId::as_str),
        Some(AGENT_ADA_ID)
    );

    let live = db.list_agents().expect("list live agents");
    assert_eq!(
        live.len(),
        12,
        "expected 12 live agents (including 1 paused)"
    );
    let archived = db.list_archived_agents().expect("list archived agents");
    assert_eq!(archived.len(), 1);
    assert_eq!(archived[0].id.as_str(), AGENT_GUS_ID);
    assert_eq!(
        archived[0].reports_to.as_ref().map(AgentId::as_str),
        Some(AGENT_ADA_ID)
    );
    let deleted = db.list_deleted_agents().expect("list deleted agents");
    assert_eq!(deleted.len(), 1);
    assert_eq!(deleted[0].id.as_str(), AGENT_HAL_ID);

    let ada = db.get_agent(&AgentId::from(AGENT_ADA_ID)).expect("Ada");
    assert_eq!(ada.status, AgentStatus::Active);
    assert!(!ada.independent);

    let bo = db.get_agent(&AgentId::from(AGENT_BO_ID)).expect("Bo");
    assert_eq!(
        bo.reports_to.as_ref().map(AgentId::as_str),
        Some(AGENT_ADA_ID)
    );
    assert_eq!(
        bo.team_id.as_ref().map(TeamId::as_str),
        Some(TEAM_PLATFORM_ID)
    );
    assert_eq!(
        bo.default_project_id.as_ref().map(ProjectId::as_str),
        Some(PROJECT_ID)
    );

    let cy = db.get_agent(&AgentId::from(AGENT_CY_ID)).expect("Cy");
    assert_eq!(
        cy.reports_to.as_ref().map(AgentId::as_str),
        Some(AGENT_ADA_ID)
    );
    assert_eq!(
        cy.team_id.as_ref().map(TeamId::as_str),
        Some(TEAM_PLATFORM_ID)
    );

    let dora = db.get_agent(&AgentId::from(AGENT_DORA_ID)).expect("Dora");
    assert!(dora.independent);
    let eli = db.get_agent(&AgentId::from(AGENT_ELI_ID)).expect("Eli");
    assert!(eli.independent);

    let fay = db.get_agent(&AgentId::from(AGENT_FAY_ID)).expect("Fay");
    assert_eq!(fay.status, AgentStatus::Paused);
    assert!(fay.instructions.is_empty());

    let ivy = db.get_agent(&AgentId::from(AGENT_IVY_ID)).expect("Ivy");
    assert_eq!(ivy.trust, AgentTrust::Low);
    assert!(ivy.independent);

    let jin = db.get_agent(&AgentId::from(AGENT_JIN_ID)).expect("Jin");
    assert_eq!(jin.adapter, AdapterKind::Http);
    let kip = db.get_agent(&AgentId::from(AGENT_KIP_ID)).expect("Kip");
    assert_eq!(kip.adapter, AdapterKind::Process);

    let lin = db.get_agent(&AgentId::from(AGENT_LIN_ID)).expect("Lin");
    assert_eq!(lin.can_edit_own_instructions, Some(true));

    let mei = db.get_agent(&AgentId::from(AGENT_MEI_ID)).expect("Mei");
    assert!(mei.instructions.contains("Français"));
    assert!(mei.instructions.contains("العربية"));
    assert!(mei.instructions.contains("日本語"));
    assert!(mei.instructions.contains("Українська"));

    let noa = db.get_agent(&AgentId::from(AGENT_NOA_ID)).expect("Noa");
    assert!(noa.instructions.is_empty());
    assert_eq!(noa.heartbeat_interval_s, Some(3600));
}

/// Invariant 2: assistant chat threads, 320-message deterministic order, promoted chat, media & UI blocks.
pub fn check_assistants_and_320_messages(store: &Store) {
    let db = store
        .company(&CompanyId::from(COMPANY_ID))
        .expect("company db");

    // Dora: 4 open chats ordered newest-first + 1 closed chat when include_archived = true.
    let dora_open = db
        .list_chat_threads(Some(&AgentId::from(AGENT_DORA_ID)), false)
        .expect("dora open chats");
    let dora_open_ids: Vec<&str> = dora_open.iter().map(|t| t.id.as_str()).collect();
    assert_eq!(
        dora_open_ids,
        vec![
            CHAT_DORA_NEWEST_ID,
            CHAT_DORA_MEDIA_ID,
            CHAT_DORA_320_ID,
            CHAT_DORA_OLDEST_ID,
        ]
    );
    let dora_all = db
        .list_chat_threads(Some(&AgentId::from(AGENT_DORA_ID)), true)
        .expect("dora all chats");
    assert_eq!(dora_all.len(), 5);
    assert!(
        dora_all
            .iter()
            .any(|t| t.id.as_str() == CHAT_DORA_CLOSED_ID && t.status == TaskStatus::Done)
    );

    // Eli: no chat yet.
    let eli_all = db
        .list_chat_threads(Some(&AgentId::from(AGENT_ELI_ID)), true)
        .expect("eli chats");
    assert!(eli_all.is_empty(), "Eli must still have zero chats");

    // Ivy (low-trust): open chat with replies preserved.
    let ivy_chats = db
        .list_chat_threads(Some(&AgentId::from(AGENT_IVY_ID)), false)
        .expect("ivy chats");
    assert_eq!(ivy_chats.len(), 1);
    assert_eq!(ivy_chats[0].id.as_str(), CHAT_IVY_LOW_TRUST_ID);
    let ivy_comments = db
        .list_comments(&TaskId::from(CHAT_IVY_LOW_TRUST_ID))
        .expect("ivy comments");
    assert_eq!(ivy_comments.len(), 2);
    assert!(ivy_comments[1].body.contains("Low-trust reply"));

    // 320 messages on Dora's thread #18 in exact deterministic order despite equal timestamps.
    let messages = db
        .list_comments(&TaskId::from(CHAT_DORA_320_ID))
        .expect("320 messages");
    assert_eq!(messages.len(), 320);
    for (idx, msg) in messages.iter().enumerate() {
        let n = idx + 1;
        let expected_id = format!("019c0000-0000-7000-8000-00000001{n:04}");
        let expected_ts = 1_765_100_000_000 + ((n as i64 - 1) / 4) * 1000;
        assert_eq!(msg.id.as_str(), expected_id, "message #{n} out of order");
        assert_eq!(
            msg.created_at, expected_ts,
            "message #{n} timestamp changed"
        );
        if n % 2 == 1 {
            assert_eq!(msg.author.to_string(), "user");
            assert!(msg.body.starts_with(&format!("Owner message {n:03}")));
        } else {
            assert_eq!(msg.author.to_string(), format!("agent:{AGENT_DORA_ID}"));
            assert!(msg.body.starts_with(&format!("Dora reply {n:03}")));
        }
    }

    // Promoted chat -> task link preserved.
    let promoted = db
        .get_task(&TaskId::from(TASK_PROMOTED_ID))
        .expect("promoted task");
    assert_eq!(
        promoted.promoted_from_task_id.as_ref().map(TaskId::as_str),
        Some(CHAT_DORA_NEWEST_ID)
    );

    // All 4 attachment kinds on Dora's media chat.
    let atts = db
        .list_attachments(&TaskId::from(CHAT_DORA_MEDIA_ID), None)
        .expect("media chat attachments");
    assert_eq!(atts.len(), 4);
    let kinds: Vec<AttachmentKind> = atts.iter().map(|a| a.attachment.kind).collect();
    assert_eq!(
        kinds,
        vec![
            AttachmentKind::Image,
            AttachmentKind::Video,
            AttachmentKind::Audio,
            AttachmentKind::Link,
        ]
    );

    // UI blocks on Dora's media chat: 1 active, 1 resolved.
    let blocks = db
        .list_ui_blocks(&UiBlocksListParams {
            company_id: CompanyId::from(COMPANY_ID),
            task_id: Some(TaskId::from(CHAT_DORA_MEDIA_ID)),
            assistant_thread_id: None,
            status: None,
        })
        .expect("list ui blocks");
    assert_eq!(blocks.len(), 2);
    let open_block = blocks
        .iter()
        .find(|b| b.id.as_str() == UI_BLOCK_OPEN_ID)
        .expect("open ui block");
    let answered_block = blocks
        .iter()
        .find(|b| b.id.as_str() == UI_BLOCK_ANSWERED_ID)
        .expect("answered ui block");
    assert_eq!(open_block.status, UiBlockStatus::Active);
    assert!(open_block.resolution.is_none());
    assert_eq!(answered_block.status, UiBlockStatus::Resolved);
    assert!(answered_block.resolution.is_some());
}

/// Invariant 2b (`0046`): one main chat, the other chats as threads, an entry for each of the 320
/// messages in today's order, all of it read, and nothing made for a bot that never chatted.
pub fn check_chat_timeline(store: &Store) {
    let db = store
        .company(&CompanyId::from(COMPANY_ID))
        .expect("company db");
    assert!(!db.bot_chats_on().unwrap(), "an update switches nothing on");
    let dora = db.bot_chats(&AgentId::from(AGENT_DORA_ID)).unwrap();
    assert_eq!(dora.len(), 5);
    assert!(dora[0].is_main);
    assert_eq!(dora[0].task_id.as_str(), CHAT_DORA_NEWEST_ID);
    for thread in &dora[1..] {
        assert!(!thread.is_main);
        assert_eq!(thread.main_task_id.as_ref(), Some(&dora[0].task_id));
        assert!(thread.context_text.is_none(), "no starting summary");
        assert_eq!(
            thread.archived_at.is_some(),
            thread.task_id.as_str() == CHAT_DORA_CLOSED_ID
        );
        assert_eq!(thread.last_read_seq, thread.last_seq);
        assert_eq!(thread.delivered_seq, thread.last_seq);
    }
    assert!(
        db.bot_chats(&AgentId::from(AGENT_ELI_ID))
            .unwrap()
            .is_empty()
    );

    let long = TaskId::from(CHAT_DORA_320_ID);
    let page = db.chat_entries(&long, ChatCursor::Newest, 1_000).unwrap();
    let listed: Vec<_> = page
        .entries
        .iter()
        .filter_map(|e| match &e.points_to {
            Some(BotEntryRef::Comment(id)) => Some(id.clone()),
            _ => None,
        })
        .collect();
    let today: Vec<_> = db
        .list_comments(&long)
        .unwrap()
        .into_iter()
        .map(|c| c.id)
        .collect();
    assert_eq!(listed, today);

    let ivy = db
        .chat_entries(
            &TaskId::from(CHAT_IVY_LOW_TRUST_ID),
            ChatCursor::Newest,
            100,
        )
        .unwrap();
    for entry in &ivy.entries {
        assert_eq!(entry.low_trust, entry.kind == BotEntryKind::Reply);
    }
}

/// Invariant 3: work tasks (statuses, parent/children, blockers, team ask, intro, personal, model override).
pub fn check_work_tasks_and_relations(store: &Store) {
    let db = store
        .company(&CompanyId::from(COMPANY_ID))
        .expect("company db");

    let non_chat = db
        .list_tasks(&TaskFilter::default())
        .expect("list non-chat tasks");
    assert_eq!(non_chat.len(), 19, "expected 19 non-chat tasks");

    let t_open = db
        .get_task(&TaskId::from(TASK_OPEN_OVERRIDE_ID))
        .expect("open task");
    assert_eq!(t_open.status, TaskStatus::Todo);
    assert_eq!(t_open.model_override.as_deref(), Some("claude-opus-4-6"));
    assert_eq!(t_open.effort_override.as_deref(), Some("high"));

    let t_blocked = db
        .get_task(&TaskId::from(TASK_BLOCKED_ID))
        .expect("blocked task");
    assert_eq!(t_blocked.status, TaskStatus::Blocked);
    assert_eq!(
        t_blocked.blocked_by,
        vec![TaskId::from(TASK_OPEN_OVERRIDE_ID)]
    );

    assert_eq!(
        db.get_task(&TaskId::from(TASK_IN_REVIEW_ID))
            .unwrap()
            .status,
        TaskStatus::InReview
    );
    assert_eq!(
        db.get_task(&TaskId::from(TASK_DONE_ROUTINE_ID))
            .unwrap()
            .status,
        TaskStatus::Done
    );
    assert_eq!(
        db.get_task(&TaskId::from(TASK_CANCELLED_ID))
            .unwrap()
            .status,
        TaskStatus::Cancelled
    );

    let child_open = db
        .get_task(&TaskId::from(TASK_CHILD_OPEN_ID))
        .expect("open child");
    let child_done = db
        .get_task(&TaskId::from(TASK_CHILD_DONE_ID))
        .expect("done child");
    assert_eq!(
        child_open.parent_task_id.as_ref().map(TaskId::as_str),
        Some(TASK_PARENT_ID)
    );
    assert_eq!(child_open.status, TaskStatus::Todo);
    assert_eq!(
        child_open.blocked_by,
        vec![TaskId::from(TASK_CHILD_DONE_ID)]
    );
    assert_eq!(
        child_done.parent_task_id.as_ref().map(TaskId::as_str),
        Some(TASK_PARENT_ID)
    );
    assert_eq!(child_done.status, TaskStatus::Done);

    let team_task = db
        .get_task(&TaskId::from(TASK_TEAM_ASKED_ID))
        .expect("team task");
    assert_eq!(
        team_task.assignee_team_id.as_ref().map(TeamId::as_str),
        Some(TEAM_PLATFORM_ID)
    );
    assert_eq!(
        team_task.asked_agent_id.as_ref().map(AgentId::as_str),
        Some(AGENT_ADA_ID)
    );

    let intro = db
        .get_task(&TaskId::from(TASK_FAY_INTRO_ID))
        .expect("Fay intro");
    assert_eq!(intro.status, TaskStatus::Todo);
    assert_eq!(
        intro.assignee_agent_id.as_ref().map(AgentId::as_str),
        Some(AGENT_FAY_ID)
    );

    let personal = db
        .get_task(&TaskId::from(TASK_PERSONAL_ID))
        .expect("personal todo");
    assert_eq!(personal.kind, TaskKind::Personal);
    assert!(personal.assignee_agent_id.is_none());
    assert!(personal.assignee_team_id.is_none());
}

/// Invariant 4: pending wakeups, restart orphan recovery, approvals, open question, manager report, Inbox.
pub fn check_waiting_items_and_recovery(store: &Store) {
    let db = store
        .company(&CompanyId::from(COMPANY_ID))
        .expect("company db");

    // Pending wakeups survive untouched and are never duplicated or woken twice.
    let pending = db.pending_wakeups().expect("pending wakeups");
    let pending_ids: Vec<&str> = pending.iter().map(|w| w.id.as_str()).collect();
    assert_eq!(
        pending.len(),
        4,
        "expected 4 pending wakeups, got {pending_ids:?}"
    );
    assert!(pending_ids.contains(&WAKEUP_PENDING_TASK_ID));
    assert!(pending_ids.contains(&WAKEUP_PENDING_NOTASK_ID));
    assert!(pending_ids.contains(&WAKEUP_PENDING_FALLBACK_ID));
    assert!(pending_ids.contains(&WAKEUP_PENDING_PAUSED_INTRO_ID));

    let no_task_w = pending
        .iter()
        .find(|w| w.id.as_str() == WAKEUP_PENDING_NOTASK_ID)
        .unwrap();
    assert!(no_task_w.task_id.is_none());
    assert_eq!(no_task_w.reason, WakeReason::Manual);

    let fb_w = pending
        .iter()
        .find(|w| w.id.as_str() == WAKEUP_PENDING_FALLBACK_ID)
        .unwrap();
    assert_eq!(
        fb_w.attempted_fallbacks,
        vec!["claude_code:claude-sonnet-4-6"]
    );

    // R1 (migration 0043): pre-upgrade orphaned runs received unbounded legacy roots without
    // replaying work.
    for run_id in [RUN_ORPHAN_RUNNING_ID, RUN_ORPHAN_QUEUED_ID] {
        let cause = db
            .run_cause(&RunId::from(run_id))
            .expect("legacy run cause");
        assert_eq!(cause.origin, "legacy");
        let root = db.run_root(&cause.root_id).expect("legacy run root");
        assert_eq!(root.kind, "legacy");
        assert!(!root.bounded);
    }

    // Runs that were `running` or `queued` when the program stopped are recovered as orphaned
    // on open, with their claimed wakeups marked `done` and task checkouts cleared.
    let run_running = db
        .get_run(&RunId::from(RUN_ORPHAN_RUNNING_ID))
        .expect("orphan running run");
    assert_eq!(run_running.status, RunStatus::Failed);
    assert!(
        run_running
            .error
            .as_deref()
            .unwrap_or("")
            .contains("orphaned")
    );
    assert_eq!(
        db.get_wakeup(&WakeupId::from(WAKEUP_CLAIMED_RUNNING_ID))
            .unwrap()
            .status,
        zerohead_core::WakeupStatus::Done
    );
    assert!(
        db.get_task(&TaskId::from(TASK_ORPHAN_RUNNING_ID))
            .unwrap()
            .checkout_run_id
            .is_none()
    );

    let run_queued = db
        .get_run(&RunId::from(RUN_ORPHAN_QUEUED_ID))
        .expect("orphan queued run");
    assert_eq!(run_queued.status, RunStatus::Failed);
    assert!(
        run_queued
            .error
            .as_deref()
            .unwrap_or("")
            .contains("orphaned")
    );
    assert_eq!(
        db.get_wakeup(&WakeupId::from(WAKEUP_CLAIMED_QUEUED_ID))
            .unwrap()
            .status,
        zerohead_core::WakeupStatus::Done
    );
    assert!(
        db.get_task(&TaskId::from(TASK_ORPHAN_QUEUED_ID))
            .unwrap()
            .checkout_run_id
            .is_none()
    );

    // No extra runs were created by opening.
    let all_runs = db.list_runs(&RunFilter::default(), 50).expect("list runs");
    assert_eq!(all_runs.len(), 8, "opening must not create any new runs");

    // Approvals: pending general, pending hire, and decided-unshown still waiting to be shown.
    let pending_approvals = db
        .list_approvals(Some(ApprovalStatus::Pending), 50)
        .expect("pending approvals");
    assert_eq!(pending_approvals.len(), 2);
    assert!(
        pending_approvals
            .iter()
            .any(|a| a.id.as_str() == APPROVAL_PENDING_ID)
    );
    let hire = pending_approvals
        .iter()
        .find(|a| a.id.as_str() == APPROVAL_PENDING_HIRE_ID)
        .expect("pending hire approval");
    assert_eq!(hire.hire.as_ref().map(|h| h.name.as_str()), Some("Nora"));

    let unshown = db
        .approval_notes(
            &AgentId::from(AGENT_ADA_ID),
            Some(&TaskId::from(TASK_APPROVALS_ID)),
        )
        .expect("unshown decided approvals");
    assert_eq!(unshown.len(), 1);
    assert_eq!(unshown[0].id.as_str(), APPROVAL_DECIDED_UNSHOWN_ID);

    // Inbox: open question, unread note, answered item (plus failed-run items from orphan recovery).
    let inbox = db
        .list_inbox_items(true, zerohead_core::now_ms())
        .expect("list inbox");
    let open_q = inbox
        .items
        .iter()
        .find(|i| i.id.as_str() == INBOX_OPEN_QUESTION_ID)
        .expect("open question");
    assert!(open_q.done_at.is_none());
    let unread_n = inbox
        .items
        .iter()
        .find(|i| i.id.as_str() == INBOX_UNREAD_NOTE_ID)
        .expect("unread note");
    assert!(unread_n.read_at.is_none() && unread_n.done_at.is_none());
    let answered = inbox
        .items
        .iter()
        .find(|i| i.id.as_str() == INBOX_ANSWERED_ID)
        .expect("answered inbox item");
    assert!(answered.done_at.is_some());

    // Manager report task still waiting for Ada's answer.
    let report_task = db
        .get_task(&TaskId::from(TASK_REPORT_MANAGER_ID))
        .expect("report task");
    assert_eq!(report_task.status, TaskStatus::Todo);
    assert_eq!(
        report_task.assignee_agent_id.as_ref().map(AgentId::as_str),
        Some(AGENT_ADA_ID)
    );
}

/// Invariant 5: running and paused routines with next times, trigger with events, heartbeat agent.
pub fn check_automations(store: &Store) {
    let db = store
        .company(&CompanyId::from(COMPANY_ID))
        .expect("company db");

    let routines = db.list_routines(None).expect("list routines");
    assert_eq!(routines.len(), 2);
    let running = routines
        .iter()
        .find(|r| r.id.as_str() == ROUTINE_RUNNING_ID)
        .expect("running routine");
    assert!(!running.paused);
    assert!(
        running.next_due_at.is_some(),
        "running routine must retain a next_due_at"
    );
    let paused = routines
        .iter()
        .find(|r| r.id.as_str() == ROUTINE_PAUSED_ID)
        .expect("paused routine");
    assert!(paused.paused);
    assert!(paused.next_due_at.is_none());

    let triggers = db
        .list_triggers(None, zerohead_core::now_ms())
        .expect("list triggers");
    assert_eq!(triggers.len(), 1);
    assert_eq!(triggers[0].id.as_str(), TRIGGER_ID);
    let events = db
        .list_trigger_events(Some(&TriggerId::from(TRIGGER_ID)), 20)
        .expect("list trigger events");
    assert_eq!(events.len(), 2);

    let noa = db
        .get_agent(&AgentId::from(AGENT_NOA_ID))
        .expect("heartbeat agent");
    assert_eq!(noa.heartbeat_interval_s, Some(3600));
}

/// Invariant 6: company/team/agent budgets, priced/unpriced/estimated costs, incident, usage windows.
pub fn check_money_and_usage(store: &Store) {
    let db = store
        .company(&CompanyId::from(COMPANY_ID))
        .expect("company db");

    let budgets = db.list_budgets().expect("list budgets");
    assert_eq!(budgets.len(), 3);
    assert!(
        budgets
            .iter()
            .any(|b| b.id.as_str() == BUDGET_COMPANY_ID && b.scope == BudgetScope::Company)
    );
    assert!(
        budgets
            .iter()
            .any(|b| b.id.as_str() == BUDGET_TEAM_ID && b.scope == BudgetScope::Team)
    );
    assert!(
        budgets
            .iter()
            .any(|b| b.id.as_str() == BUDGET_AGENT_ID && b.scope == BudgetScope::Agent)
    );

    // Priced (Ada + Dora), unpriced (Bo), estimated (Hal) + 1 estimate added by orphan recovery for Lin's started run.
    let totals = db
        .entity_cost_totals(None, None)
        .expect("company cost totals");
    assert!(
        totals.priced_count >= 3,
        "expected priced + estimated rows, got {}",
        totals.priced_count
    );
    assert_eq!(totals.unpriced_count, 1, "expected 1 unpriced cost row");

    let task_costs = db.task_costs().expect("task costs");
    let bo_cost = task_costs
        .iter()
        .find(|r| r.task_id.as_str() == TASK_CHILD_DONE_ID)
        .expect("unpriced task cost row");
    assert_eq!(bo_cost.cost_e7, None, "unpriced usage must never become $0");
    assert!(bo_cost.unpriced);

    let incidents = db.list_incidents().expect("budget incidents");
    assert_eq!(incidents.len(), 1);
    assert_eq!(incidents[0].budget_id.as_str(), BUDGET_AGENT_ID);

    let windows = store.list_usage_windows().expect("usage windows");
    assert_eq!(windows.len(), 2);
}

/// Invariant 7: install-side standalone chats, attachments, chat bridges, settings, devices, personal skills.
pub fn check_install_side(store: &Store) {
    let chats = store
        .list_standalone_chats(true, None, false)
        .expect("standalone chats");
    assert_eq!(chats.len(), 2);
    let (sc_co, sc_co_msgs, _) = store
        .get_standalone_chat_with_messages(&StandaloneChatId::from(SC_WITH_COMPANY_ID), 20, None)
        .expect("company standalone chat");
    assert_eq!(
        sc_co.company_id.as_ref().map(CompanyId::as_str),
        Some(COMPANY_ID)
    );
    assert_eq!(sc_co_msgs.len(), 2);
    let sc_co_atts = store
        .list_standalone_chat_attachments(&StandaloneChatId::from(SC_WITH_COMPANY_ID), None)
        .expect("sc1 attachments");
    assert_eq!(sc_co_atts.len(), 1);

    let (sc_none, sc_none_msgs, _) = store
        .get_standalone_chat_with_messages(&StandaloneChatId::from(SC_NO_COMPANY_ID), 20, None)
        .expect("independent standalone chat");
    assert!(sc_none.company_id.is_none());
    assert_eq!(sc_none_msgs.len(), 2);
    let sc_none_atts = store
        .list_standalone_chat_attachments(&StandaloneChatId::from(SC_NO_COMPANY_ID), None)
        .expect("sc2 attachments");
    assert_eq!(sc_none_atts.len(), 2);

    // Chat bridges without real tokens.
    let tg = store
        .get_chat_bridge(ChatPlatform::Telegram)
        .expect("tg bridge")
        .expect("tg row");
    assert!(tg.secrets_sealed.is_none());
    assert_eq!(tg.bot_label.as_deref(), Some("@fixture_bot"));
    let sl = store
        .get_chat_bridge(ChatPlatform::Slack)
        .expect("slack bridge")
        .expect("slack row");
    assert!(sl.secrets_sealed.is_none());

    // Install settings.
    assert_eq!(store.get_setting("max_runs").unwrap().as_deref(), Some("4"));
    assert_eq!(
        store.get_setting("runs_per_hour").unwrap().as_deref(),
        Some("18")
    );

    // Two paired devices.
    let devices = store.list_devices().expect("list devices");
    assert_eq!(devices.len(), 2);
    assert!(devices.iter().any(|d| d.id.as_str() == DEVICE_LAPTOP_ID));
    assert!(devices.iter().any(|d| d.id.as_str() == DEVICE_PHONE_ID));

    // Personal skills settings.
    let sources = store
        .list_personal_skill_sources()
        .expect("personal skill sources");
    assert_eq!(sources.len(), 1);
    assert_eq!(sources[0].slug, "fixture-kit");
}

/// Invariant 8: company memory, independent agent memory, task folder, and attachment files on disk.
pub fn check_files_and_attachments(store: &Store, home: &BaselineHome) {
    let company_mem = MemoryRepo::open(&home.company_dir()).expect("reopen company memory");
    let roadmap = company_mem
        .read("knowledge/q4-roadmap.md")
        .expect("read company roadmap");
    assert!(roadmap.content.contains("launch, onboarding, and billing"));
    let runbook = company_mem
        .read("teams/019c0000-0000-7000-8000-000000002501/runbook.md")
        .expect("read team runbook");
    assert!(runbook.content.contains("Verify migrations"));

    let dora_mem = MemoryRepo::open(&home.company_dir().join("agents").join(AGENT_DORA_ID))
        .expect("reopen Dora memory");
    let style = dora_mem
        .read("knowledge/research-style.md")
        .expect("read Dora style");
    assert!(style.content.contains("five bullets"));

    let task_notes = std::fs::read_to_string(home.project_dir.join("tasks/task-0001/notes.md"))
        .expect("read task folder notes");
    assert!(task_notes.contains("Cache invalidation fixture notes"));

    // Verify stored attachment bytes on disk match the fixture constants.
    let att_dir = store.company_attachments_dir(&CompanyId::from(COMPANY_ID));
    assert_eq!(
        std::fs::read(
            att_dir
                .join("images")
                .join(format!("{ATT_COMPANY_IMAGE_ID}.png"))
        )
        .unwrap(),
        FIXTURE_PNG
    );
    assert_eq!(
        std::fs::read(
            att_dir
                .join("videos")
                .join(format!("{ATT_COMPANY_VIDEO_ID}.mp4"))
        )
        .unwrap(),
        FIXTURE_MP4
    );
    assert_eq!(
        std::fs::read(
            att_dir
                .join("audio")
                .join(format!("{ATT_COMPANY_AUDIO_ID}.wav"))
        )
        .unwrap(),
        FIXTURE_WAV
    );
}

/// Invariant 9: `/ws` readback of key collections, 320-message order, and binary `attachments.read`.
pub async fn check_ws_readback_and_attachments(server: &Server) {
    let mut client = ws_client_with_seeded_device(server).await;

    let companies = client.ok("companies.list", json!({})).await;
    assert_eq!(companies["companies"].as_array().unwrap().len(), 1);

    let comments = client
        .ok(
            "tasks.comments",
            json!({"company_id": COMPANY_ID, "task_id": CHAT_DORA_320_ID}),
        )
        .await;
    let items = comments["comments"].as_array().unwrap();
    assert_eq!(items.len(), 320);
    assert_eq!(items[0]["id"], "019c0000-0000-7000-8000-000000010001");
    assert_eq!(items[319]["id"], "019c0000-0000-7000-8000-000000010320");

    // Read company image, video, audio attachments through `attachments.read`.
    for (att_id, expected) in [
        (ATT_COMPANY_IMAGE_ID, FIXTURE_PNG),
        (ATT_COMPANY_VIDEO_ID, FIXTURE_MP4),
        (ATT_COMPANY_AUDIO_ID, FIXTURE_WAV),
    ] {
        let res = client
            .ok(
                "attachments.read",
                json!({"company_id": COMPANY_ID, "attachment_id": att_id}),
            )
            .await;
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(res["data_base64"].as_str().unwrap())
            .expect("decode base64");
        assert_eq!(
            decoded, expected,
            "company attachment {att_id} bytes mismatch"
        );
    }

    // Read standalone chat attachments through `attachments.read`.
    for (chat_id, att_id, expected) in [
        (SC_WITH_COMPANY_ID, ATT_SC_IMAGE_ID, FIXTURE_PNG),
        (SC_NO_COMPANY_ID, ATT_SC_AUDIO_ID, FIXTURE_WAV),
    ] {
        let res = client
            .ok(
                "attachments.read",
                json!({"chat_id": chat_id, "attachment_id": att_id}),
            )
            .await;
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(res["data_base64"].as_str().unwrap())
            .expect("decode base64");
        assert_eq!(
            decoded, expected,
            "standalone attachment {att_id} bytes mismatch"
        );
    }

    // Read company memory & independent agent memory through `/ws`.
    let company_page = client
        .ok(
            "memory.read",
            json!({"company_id": COMPANY_ID, "path": "knowledge/q4-roadmap.md"}),
        )
        .await;
    assert!(
        company_page["page"]["content"]
            .as_str()
            .unwrap()
            .contains("launch, onboarding, and billing")
    );
    let dora_page = client
        .ok(
            "memory.read",
            json!({
                "company_id": COMPANY_ID,
                "agent_id": AGENT_DORA_ID,
                "path": "knowledge/research-style.md",
            }),
        )
        .await;
    assert!(
        dora_page["page"]["content"]
            .as_str()
            .unwrap()
            .contains("five bullets")
    );

    // Ensure seeded device token still works via HTTP media session cookie too.
    let (status, _) = post(
        &format!("http://{}/api/attachments/session", server.address()),
        Some(DEVICE_LAPTOP_TOKEN),
        json!({}),
    )
    .await;
    assert_eq!(status, 204, "seeded device token must obtain media session");

    client.close().await;
}

/// Every value of every table, in the columns the old schema has. Taken before the first open, it
/// finds a lost or changed value that no named check looks at.
pub struct OldRows(Vec<OldTable>);

struct OldTable {
    name: String,
    columns: Vec<String>,
    key: Vec<String>,
    rows: Rows,
}

type Rows = BTreeMap<String, Vec<String>>;

pub fn old_rows(path: &Path) -> OldRows {
    let conn = Connection::open(path).expect("open sqlite for old rows");
    let names = |sql: &str| -> Vec<String> {
        let mut stmt = conn.prepare(sql).expect("prepare names");
        let rows = stmt.query_map([], |row| row.get(0)).expect("query names");
        rows.collect::<rusqlite::Result<_>>().expect("names")
    };
    let tables = names(
        "SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
    );
    OldRows(
        tables
            .into_iter()
            .map(|name| {
                let columns = names(&format!("SELECT name FROM pragma_table_info('{name}')"));
                let mut key = names(&format!(
                    "SELECT name FROM pragma_table_info('{name}') WHERE pk>0 ORDER BY pk"
                ));
                if key.is_empty() {
                    key.clone_from(&columns);
                }
                let rows = read_rows(&conn, &name, &columns, &key);
                OldTable {
                    name,
                    columns,
                    key,
                    rows,
                }
            })
            .collect(),
    )
}

fn read_rows(conn: &Connection, table: &str, columns: &[String], key: &[String]) -> Rows {
    let quoted = |names: &[String], join: &str| {
        names
            .iter()
            .map(|c| format!("quote(\"{c}\")"))
            .collect::<Vec<_>>()
            .join(join)
    };
    let sql = format!(
        "SELECT {}, {} FROM \"{table}\"",
        quoted(key, " || ',' || "),
        quoted(columns, ", ")
    );
    let mut stmt = conn
        .prepare(&sql)
        .unwrap_or_else(|e| panic!("an old column of {table} is gone: {e}"));
    let rows = stmt
        .query_map([], |row| {
            let values = (1..=columns.len())
                .map(|i| row.get(i))
                .collect::<rusqlite::Result<_>>()?;
            Ok((row.get(0)?, values))
        })
        .expect("query rows");
    rows.collect::<rusqlite::Result<_>>().expect("rows")
}

impl OldRows {
    /// What is not as it was: `table key: gone`, or `table key: column old -> new`.
    pub fn changed(&self, path: &Path) -> Vec<String> {
        let conn = Connection::open(path).expect("open sqlite to compare");
        let mut changed = Vec::new();
        for table in &self.0 {
            let name = &table.name;
            let now = read_rows(&conn, name, &table.columns, &table.key);
            for (key, before) in &table.rows {
                let Some(after) = now.get(key) else {
                    changed.push(format!("{name} {key}: gone"));
                    continue;
                };
                for ((column, old), new) in table.columns.iter().zip(before).zip(after) {
                    if old != new {
                        changed.push(format!("{name} {key}: {column} {old} -> {new}"));
                    }
                }
            }
        }
        changed
    }
}

/// Helper to read `PRAGMA user_version` directly from a SQLite file.
pub fn read_user_version(path: &Path) -> u32 {
    let conn = Connection::open(path).expect("open sqlite for user_version");
    conn.pragma_query_value(None, "user_version", |row| row.get(0))
        .expect("query user_version")
}

/// Unused-import guard for typed IDs re-exported to later packages.
pub fn _fixture_ids_smoke() -> (
    ApprovalId,
    AttachmentId,
    BudgetId,
    DeviceId,
    RoutineId,
    UiBlockId,
) {
    (
        ApprovalId::from(APPROVAL_PENDING_ID),
        AttachmentId::from(ATT_COMPANY_IMAGE_ID),
        BudgetId::from(BUDGET_COMPANY_ID),
        DeviceId::from(DEVICE_LAPTOP_ID),
        RoutineId::from(ROUTINE_RUNNING_ID),
        UiBlockId::from(UI_BLOCK_OPEN_ID),
    )
}
