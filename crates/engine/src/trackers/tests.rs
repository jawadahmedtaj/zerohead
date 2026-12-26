use super::*;
use axum::{
    Json, Router,
    body::Bytes,
    extract::State,
    http::{HeaderMap, Method, StatusCode, Uri},
};
use serde_json::{Value, json};
use zerohead_connectors::Secret;
use zerohead_store::{NewAgent, Store, TaskPatch};

#[derive(Default)]
struct Remote {
    check_overlap: bool,
    active: usize,
    peak: usize,
    writes: usize,
    fail: bool,
    lose_comment_receipt: bool,
    name_only: bool,
    updated: i64,
    status: String,
    comments: Vec<Value>,
    title: String,
}

async fn endpoint(
    State(shared): State<Arc<Mutex<Remote>>>,
    method: Method,
    uri: Uri,
    body: Bytes,
) -> (StatusCode, Json<Value>) {
    let check_overlap = {
        let mut r = lock(&shared);
        r.active += 1;
        r.peak = r.peak.max(r.active);
        r.check_overlap
    };
    if check_overlap {
        // Give concurrent requests time to overlap in the serialization test.
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let mut r = lock(&shared);
    r.active -= 1;
    if r.fail {
        return (
            StatusCode::BAD_GATEWAY,
            Json(json!({"error":"test-credential"})),
        );
    }
    let data = match (method, uri.path()) {
        (Method::GET, "/list/1/task") => json!({"last_page":true,"tasks":[{
            "name":r.title,"description":"é".repeat(20_000),"id":"item","date_updated":r.updated.to_string(),"url":"https://app.clickup.com/t/item",
            "status": if r.name_only { json!({"status":r.status}) } else { json!({"id":r.status,"status":r.status}) }
        }]}),
        (Method::GET, "/task/item/comment") => json!({"comments":r.comments}),
        (Method::PUT, "/task/item") => {
            r.status = serde_json::from_slice::<Value>(&body).unwrap()["status"]
                .as_str()
                .unwrap()
                .into();
            r.writes += 1;
            r.updated += 1;
            json!({"id":"item","date_updated":r.updated.to_string()})
        }
        (Method::POST, "/task/item/comment") => {
            let text = serde_json::from_slice::<Value>(&body).unwrap()["comment_text"].clone();
            r.writes += 1;
            let id = r.writes.to_string();
            r.comments.push(json!({"id":id,"comment_text":text}));
            if r.lose_comment_receipt {
                json!({})
            } else {
                json!({"id":id})
            }
        }
        _ => panic!("unexpected request {uri}"),
    };
    (StatusCode::OK, Json(data))
}

struct Fixture {
    _temp: tempfile::TempDir,
    engine: Engine,
    db: Arc<CompanyDb>,
    company: CompanyId,
    id: TrackerIntegrationId,
    agent: AgentId,
    remote: Arc<Mutex<Remote>>,
}

fn state(id: &str, status: TaskStatus) -> TrackerStatusMapping {
    TrackerStatusMapping {
        task_status: status,
        external_state_id: id.into(),
        external_state_name: id.into(),
        external_state_type: None,
    }
}

impl Fixture {
    async fn new(mode: TrackerSyncMode) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::open(temp.path()).unwrap());
        let company = store.create_company("Example").unwrap().id;
        let db = store.company(&company).unwrap();
        let agent = db
            .create_agent(NewAgent {
                name: "Assistant".into(),
                title: "Research".into(),
                reports_to: None,
                adapter: AdapterKind::Process,
                adapter_config: json!({}),
                trust: AgentTrust::Trusted,
                heartbeat_interval_s: None,
                instructions: String::new(),
                independent: true,
                paused: false,
                project_ids: vec![],
                default_project_id: None,
                fallback_chain: vec![],
                fallback_mode: None,
                workspace_mode: None,
                full_subagent_control: None,
            })
            .unwrap()
            .id;
        let project = db
            .create_project("Example", temp.path().to_str().unwrap())
            .unwrap();
        let key = SecretKey::load_or_create(&temp.path().join("connector.key")).unwrap();
        let id = TrackerIntegrationId::new();
        let integration = TrackerIntegration {
            id: id.clone(),
            kind: TrackerKind::ClickUp,
            name: "Tracker".into(),
            auth_kind: TrackerAuthKind::ApiToken,
            has_credentials: true,
            has_webhook_secret: true,
            webhook_enabled: true,
            webhook_path_hint: None,
            workspace_id: "example".into(),
            workspace_name: "Example".into(),
            sync_mode: mode,
            poll_interval_s: 120,
            pull_enabled: true,
            push_comments_enabled: true,
            push_status_enabled: true,
            status_map: vec![
                state("open", TaskStatus::Backlog),
                state("active", TaskStatus::InProgress),
                state("closed", TaskStatus::Done),
            ],
            last_synced_at: None,
            last_sync_status: TrackerSyncStatus::Idle,
            last_error: None,
            created_at: 0,
            updated_at: 0,
        };
        db.save_tracker(
            &StoredTracker {
                integration,
                cursor: None,
                sealed_credentials: Purpose::Credential
                    .seal(&key, &company, &id, &Secret::new("test-credential"))
                    .unwrap(),
                sealed_webhook_secret: Some(
                    Purpose::WebhookSecret
                        .seal(&key, &company, &id, &Secret::new("test-signature-key"))
                        .unwrap(),
                ),
            },
            Some("test-path-token"),
        )
        .unwrap();
        db.save_tracker_mapping(&TrackerMapping {
            id: TrackerMappingId::new(),
            integration_id: id.clone(),
            external_container_id: "1".into(),
            external_container_name: "Example".into(),
            external_container_kind: "list".into(),
            project_id: Some(project.id),
            assignee_agent_id: Some(agent.clone()),
            assignee_team_id: None,
            default_priority: TaskPriority::High,
            status_map_override: Some(vec![state("open", TaskStatus::Todo)]),
            created_at: 0,
            updated_at: 0,
        })
        .unwrap();
        let engine = Engine::new(store, Default::default());
        let remote = Arc::new(Mutex::new(Remote {
            title: "First".into(),
            updated: 12345,
            status: "open".into(),
            ..Default::default()
        }));
        let app = Router::new().fallback(endpoint).with_state(remote.clone());
        let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        *lock(&engine.inner.trackers.test_base) =
            Some(format!("http://{}", socket.local_addr().unwrap()));
        tokio::spawn(async move { axum::serve(socket, app).await.unwrap() });
        Self {
            _temp: temp,
            engine,
            db,
            company,
            id,
            agent,
            remote,
        }
    }

    async fn sync(&self) {
        self.engine
            .sync_tracker(&self.company, &self.id)
            .await
            .unwrap();
    }
    fn enable_pull(&self, enabled: bool) {
        let mut config = self.db.stored_tracker(&self.id).unwrap();
        config.integration.pull_enabled = enabled;
        self.db.save_tracker(&config, None).unwrap();
    }
    fn snapshot(&self, status: &str, updated: i64) {
        let mut r = lock(&self.remote);
        r.status = status.to_owned();
        r.updated = updated;
    }
    async fn approve_status(&self) {
        let approvals = self.approvals();
        assert_eq!(approvals.len(), 1);
        let id = &approvals[0].id;
        self.engine
            .decide_approval(&self.company, id, ApprovalDecision::Approved, None)
            .unwrap();
        self.engine
            .execute_approved_tracker_write(&self.company, id)
            .await
            .unwrap();
    }
    fn link(&self) -> TrackerTaskLink {
        self.db
            .tracker_link_by_external(&self.id, "item")
            .unwrap()
            .unwrap()
    }
    fn status(&self, status: TaskStatus) {
        self.engine
            .update_task(
                &self.company,
                &Actor::Agent(self.agent.clone()),
                &self.link().task_id,
                TaskPatch {
                    status: Some(status),
                    ..Default::default()
                },
            )
            .unwrap();
    }
    fn comment(&self) {
        self.engine
            .add_comment(
                &self.company,
                &Actor::User,
                &self.link().task_id,
                "Hello   world",
            )
            .unwrap();
    }
    fn approvals(&self) -> Vec<Approval> {
        self.db
            .list_approvals(Some(ApprovalStatus::Pending), 100)
            .unwrap()
    }
    fn count(&self, action: &str) -> usize {
        self.db
            .list_activity(100)
            .unwrap()
            .iter()
            .filter(|a| a.action == action)
            .count()
    }
    async fn webhook(&self) -> Result<()> {
        let body = b"{}";
        let mac = ring::hmac::sign(
            &ring::hmac::Key::new(ring::hmac::HMAC_SHA256, b"test-signature-key"),
            body,
        );
        let hex: String = mac.as_ref().iter().map(|b| format!("{b:02x}")).collect();
        let mut headers = HeaderMap::new();
        headers.insert("X-Signature", hex.parse().unwrap());
        self.engine
            .tracker_webhook(&self.company, "test-path-token", &headers, body)
            .await
    }
}

#[tokio::test]
async fn serialized_poll_and_webhook_import_once_and_never_bounce() {
    let f = Fixture::new(TrackerSyncMode::default()).await;
    lock(&f.remote).check_overlap = true;
    let (_, _, signal) = tokio::join!(f.sync(), f.sync(), f.webhook());
    signal.unwrap();
    assert_eq!(lock(&f.remote).peak, 1);
    assert_eq!(f.count("task.created"), 1);
    assert_eq!(f.count("task.updated"), 0);
    assert_eq!(f.db.pending_wakeups().unwrap().len(), 1);
    let id = f.link().task_id;
    let task = f.db.get_task(&id).unwrap();
    assert_eq!(task.kind, TaskKind::Work);
    assert_eq!(task.status, TaskStatus::Todo);
    assert_eq!(task.priority, TaskPriority::High);
    assert!(task.project_id.is_some());
    assert_eq!(task.assignee_agent_id, Some(f.agent.clone()));
    assert!(task.description.starts_with("[Untrusted") && task.description.len() < 17_000);
    {
        let mut r = lock(&f.remote);
        r.comments
            .push(json!({"id":"external","comment_text":"é".repeat(6000)}));
        r.status = "active".into();
        r.title = "Changed".into();
    }
    f.sync().await;
    f.sync().await;
    assert_eq!(f.db.get_task(&id).unwrap().status, TaskStatus::InProgress);
    assert_eq!(f.count("task.updated"), 1);
    let comments = f.db.list_comments(&id).unwrap();
    assert_eq!(comments.len(), 1);
    assert!(comments[0].body.starts_with("[Untrusted") && comments[0].body.len() < 4300);
    assert!(f.approvals().is_empty());
    assert!(f.db.tracker_edits(&f.id).unwrap().is_empty());
    assert_eq!(lock(&f.remote).writes, 0);
    let stored = f.db.stored_tracker(&f.id).unwrap();
    assert_eq!(stored.cursor.as_deref(), Some("12345"));
    let views = f.db.list_trackers().unwrap();
    assert!(views[0].has_credentials && views[0].has_webhook_secret);
    let output = format!(
        "{views:?}{}{:?}",
        serde_json::to_string(&views).unwrap(),
        f.db.list_activity(100).unwrap()
    );
    for secret in [
        "test-credential",
        "test-signature-key",
        "test-path-token",
        &stored.sealed_credentials,
        stored.sealed_webhook_secret.as_ref().unwrap(),
    ] {
        assert!(!output.contains(secret))
    }
    assert!(
        f.engine
            .tracker_webhook(&f.company, "test-path-token", &HeaderMap::new(), b"{}")
            .await
            .is_err()
    );
}

#[tokio::test]
async fn auto_sync_skips_status_echo_and_both_comment_echo_keys() {
    let f = Fixture::new(TrackerSyncMode::AutoSync).await;
    f.sync().await;
    let id = f.link().task_id;
    f.status(TaskStatus::InProgress);
    f.comment();
    let wakeups = f.db.pending_wakeups().unwrap().len();
    f.sync().await;
    {
        let mut r = lock(&f.remote);
        r.comments[0]["comment_text"] = json!("Edited echo");
        r.comments
            .push(json!({"id":"different","comment_text":"Hello world"}));
    }
    f.webhook().await.unwrap();
    f.sync().await;
    assert_eq!(lock(&f.remote).writes, 2);
    assert_eq!(f.count("task.updated"), 1);
    assert_eq!(f.db.list_comments(&id).unwrap().len(), 1);
    assert_eq!(f.db.pending_wakeups().unwrap().len(), wakeups);
    assert!(f.approvals().is_empty());
    assert_eq!(f.link().sync_state, TrackerLinkSyncState::Synced);
    let actions = f.db.list_activity(100).unwrap();
    for actor in [Actor::User, Actor::Agent(f.agent.clone())] {
        assert!(
            actions
                .iter()
                .any(|a| a.actor == actor && a.action == "tracker.write_sent")
        );
    }
}

#[tokio::test]
async fn pending_writes_require_exact_one_time_approval() {
    let f = Fixture::new(TrackerSyncMode::default()).await;
    f.sync().await;
    f.status(TaskStatus::InProgress);
    f.comment();
    f.sync().await;
    f.sync().await;
    assert_eq!(lock(&f.remote).writes, 0);
    assert_eq!(f.approvals().len(), 2);
    assert_eq!(f.count("tracker.write_requested"), 2);
    assert_eq!(f.link().sync_state, TrackerLinkSyncState::PendingApproval);
    for approval in f.approvals() {
        assert_eq!(approval.kind, TRACKER_WRITE_KIND);
        let request: TrackerWriteRequest = serde_json::from_str(&approval.details).unwrap();
        assert_eq!(request.task_id, f.link().task_id);
        assert!(
            f.engine
                .execute_approved_tracker_write(&f.company, &approval.id)
                .await
                .is_err()
        );
        f.engine
            .decide_approval(&f.company, &approval.id, ApprovalDecision::Approved, None)
            .unwrap();
        f.engine
            .execute_approved_tracker_write(&f.company, &approval.id)
            .await
            .unwrap();
        assert!(
            f.engine
                .execute_approved_tracker_write(&f.company, &approval.id)
                .await
                .is_err()
        );
    }
    f.sync().await;
    assert_eq!(f.link().sync_state, TrackerLinkSyncState::Synced);
    assert_eq!(lock(&f.remote).writes, 2);
    assert_eq!(f.count("task.updated"), 1);
    assert_eq!(f.count("comment.created"), 1);
    f.status(TaskStatus::Done);
    f.sync().await;
    let rejected = f.approvals().pop().unwrap();
    f.engine
        .decide_approval(&f.company, &rejected.id, ApprovalDecision::Rejected, None)
        .unwrap();
    assert!(
        f.engine
            .execute_approved_tracker_write(&f.company, &rejected.id)
            .await
            .is_err()
    );
    assert_eq!(f.link().sync_state, TrackerLinkSyncState::Synced);
    assert_eq!(lock(&f.remote).writes, 2);
}

#[tokio::test]
async fn non_work_links_fail_and_conversion_revokes_queued_writes() {
    let f = Fixture::new(TrackerSyncMode::default()).await;
    f.sync().await;
    let mut link = f.link();
    f.comment();
    f.sync().await;
    let pending = f.approvals().pop().unwrap();
    let owner = f
        .engine
        .update_task(
            &f.company,
            &Actor::User,
            &link.task_id,
            TaskPatch {
                kind: Some(TaskKind::Personal),
                ..Default::default()
            },
        )
        .unwrap();
    assert!(f.db.tracker_summaries(&owner.id).unwrap().is_empty());
    let revoked = f.db.get_approval(&pending.id).unwrap();
    assert_eq!(revoked.status, ApprovalStatus::Rejected);
    assert_eq!(Some(revoked.updated_at), revoked.decided_at);
    let item =
        f.db.list_inbox_items(true, now_ms())
            .unwrap()
            .items
            .into_iter()
            .find(|i| i.approval_id.as_ref() == Some(&pending.id))
            .unwrap();
    assert_eq!(Some(item.updated_at), item.done_at);
    assert!(f.db.save_tracker_link(&link).is_err());
    let chat = f.db.create_empty_chat_thread(&f.agent).unwrap();
    link.task_id = chat.id.clone();
    assert!(f.db.save_tracker_link(&link).is_err());
    f.engine
        .add_comment(&f.company, &Actor::User, &owner.id, "private")
        .unwrap();
    f.db.send_chat_message(&chat.id, "private").unwrap();
    f.sync().await;
    assert_eq!(f.db.list_tasks(&Default::default()).unwrap().len(), 1);
    assert!(
        f.db.tracker_link_by_external(&f.id, "item")
            .unwrap()
            .is_none()
    );
    assert!(f.db.tracker_edits(&f.id).unwrap().is_empty());
    assert_eq!(lock(&f.remote).writes, 0);
}

#[tokio::test]
async fn provider_errors_are_safe_and_never_replayed() {
    let f = Fixture::new(TrackerSyncMode::AutoSync).await;
    f.sync().await;
    f.comment();
    lock(&f.remote).fail = true;
    let err = f.engine.sync_tracker(&f.company, &f.id).await.unwrap_err();
    let link = f.link();
    let stored = f.db.stored_tracker(&f.id).unwrap();
    assert_eq!(stored.cursor.as_deref(), Some("12345"));
    assert_eq!(
        stored.integration.last_sync_status,
        TrackerSyncStatus::Error
    );
    assert_eq!(link.sync_state, TrackerLinkSyncState::Error);
    assert!(!format!("{err}{err:?}{link:?}{:?}", stored.integration).contains("test-credential"));
    lock(&f.remote).fail = false;
    f.sync().await;
    assert_eq!(lock(&f.remote).writes, 0);
}

#[tokio::test]
async fn duplicate_comment_intents_and_stale_status_approvals_are_safe() {
    let f = Fixture::new(TrackerSyncMode::ApprovalRequired).await;
    f.sync().await;
    f.comment();
    f.comment();
    f.sync().await;
    assert_eq!(f.approvals().len(), 1);
    let comment = f.approvals().pop().unwrap();
    f.engine
        .decide_approval(&f.company, &comment.id, ApprovalDecision::Rejected, None)
        .unwrap();
    f.status(TaskStatus::InProgress);
    f.sync().await;
    let pending = f.approvals().pop().unwrap();
    f.engine
        .decide_approval(&f.company, &pending.id, ApprovalDecision::Approved, None)
        .unwrap();
    f.status(TaskStatus::Done);
    assert!(
        f.engine
            .execute_approved_tracker_write(&f.company, &pending.id)
            .await
            .is_err()
    );
    assert!(f.db.approved_tracker_write(&pending.id).is_err());
    assert_eq!(f.link().sync_state, TrackerLinkSyncState::Synced);
    assert_eq!(lock(&f.remote).writes, 0);
}

#[tokio::test]
async fn a_status_echo_cannot_overwrite_a_local_title_or_trigger_a_second_update() {
    let f = Fixture::new(TrackerSyncMode::AutoSync).await;
    f.sync().await;
    let task = f.link().task_id;
    f.engine
        .update_task(
            &f.company,
            &Actor::User,
            &task,
            TaskPatch {
                title: Some("Local title".into()),
                status: Some(TaskStatus::InProgress),
                ..Default::default()
            },
        )
        .unwrap();
    f.sync().await;
    assert_eq!(f.db.get_task(&task).unwrap().title, "Local title");
    assert_eq!(f.count("task.updated"), 1);
    assert_eq!(lock(&f.remote).writes, 1);
}

#[tokio::test]
async fn mapping_and_credential_changes_fail_closed_and_preserve_company_data() {
    let f = Fixture::new(TrackerSyncMode::ApprovalRequired).await;
    let mut mapping = f.db.tracker_mappings(&f.id).unwrap().remove(0);
    let team =
        f.db.create_team(
            "Support",
            &TeamPlace {
                agent_id: None,
                team_id: None,
            },
        )
        .unwrap();
    mapping.assignee_agent_id = None;
    mapping.assignee_team_id = Some(team.id.clone());
    f.db.save_tracker_mapping(&mapping).unwrap();
    f.engine.poll_trackers().await;
    let task = f.db.get_task(&f.link().task_id).unwrap();
    assert_eq!(task.assignee_team_id, Some(team.id));
    assert!(task.assignee_agent_id.is_none());
    assert_eq!(f.db.tracker_summaries(&task.id).unwrap().len(), 1);
    let mut config = f.db.stored_tracker(&f.id).unwrap();
    config.integration.poll_interval_s = 29;
    assert!(f.db.save_tracker(&config, None).is_err());
    config.integration.poll_interval_s = 120;
    f.comment();
    config.integration.sync_mode = TrackerSyncMode::AutoSync;
    f.db.save_tracker(&config, None).unwrap();
    f.engine.poll_trackers().await;
    assert_eq!(lock(&f.remote).writes, 0);
    let approval = f.approvals().pop().unwrap();
    let key = SecretKey::load_or_create(&f._temp.path().join("connector.key")).unwrap();
    config.sealed_credentials = Purpose::Credential
        .seal(
            &key,
            &f.company,
            &f.id,
            &Secret::new("replacement-credential"),
        )
        .unwrap();
    f.db.save_tracker(&config, Some("new-path")).unwrap();
    assert!(
        f.db.tracker_by_webhook("test-path-token")
            .unwrap()
            .is_none()
    );
    assert!(f.db.tracker_by_webhook("new-path").unwrap().is_some());
    assert_eq!(
        f.db.get_approval(&approval.id).unwrap().status,
        ApprovalStatus::Rejected
    );
    f.db.delete_tracker_mapping(&mapping.id).unwrap();
    f.comment();
    f.sync().await;
    assert_eq!(lock(&f.remote).writes, 0);
    f.db.delete_tracker(&f.id).unwrap();
    assert!(f.db.tracker_summaries(&task.id).unwrap().is_empty());
    assert!(f.db.get_task(&task.id).is_ok());
}

#[tokio::test]
async fn saved_comment_with_lost_receipt_reconciles_by_fingerprint_then_id() {
    let f = Fixture::new(TrackerSyncMode::AutoSync).await;
    f.sync().await;
    f.enable_pull(false);
    let link = f.link();
    f.comment();
    let source = f.db.list_comments(&link.task_id).unwrap().remove(0);
    let wakeups = f.db.pending_wakeups().unwrap().len();
    lock(&f.remote).lose_comment_receipt = true;
    f.engine.sync_tracker(&f.company, &f.id).await.unwrap_err();
    assert_eq!(lock(&f.remote).comments.len(), 1);
    assert_eq!(f.link().sync_state, TrackerLinkSyncState::Error);
    assert!(
        f.db.tracker_echo(&link.id, None, &comment_hash("Hello world"))
            .unwrap()
    );
    f.sync().await;
    f.enable_pull(true);
    lock(&f.remote).comments[0]["comment_text"] = json!("Hello world");
    f.webhook().await.unwrap();
    assert_eq!(f.link().last_pushed_comment_id, Some(source.id));
    assert_eq!(f.link().sync_state, TrackerLinkSyncState::Synced);
    assert!(f.link().last_error.is_none());
    lock(&f.remote).comments[0]["comment_text"] = json!("edited after recovery");
    f.sync().await;
    assert_eq!(lock(&f.remote).writes, 1);
    assert_eq!(f.db.list_comments(&link.task_id).unwrap().len(), 1);
    assert_eq!(f.count("comment.created"), 1);
    assert_eq!(f.db.pending_wakeups().unwrap().len(), wakeups);
}

#[tokio::test]
async fn status_reversal_before_pull_is_sent_once_and_stale_snapshots_are_ignored() {
    for mode in [TrackerSyncMode::AutoSync, TrackerSyncMode::ApprovalRequired] {
        let f = Fixture::new(mode).await;
        f.sync().await;
        let task = f.link().task_id;
        f.enable_pull(false);
        for (status, target) in [
            (TaskStatus::InProgress, "active"),
            (TaskStatus::Todo, "open"),
        ] {
            f.status(status);
            f.sync().await;
            if mode == TrackerSyncMode::ApprovalRequired {
                f.approve_status().await;
            }
            assert_eq!(lock(&f.remote).status, target);
            assert_eq!(
                f.db.tracker_summaries(&task).unwrap()[0].external_status,
                target
            );
        }
        f.enable_pull(true);
        let wakeups = f.db.pending_wakeups().unwrap().len();
        // A delayed copy of the first push can be newer than the last actual pull.
        for (status, updated) in [("active", 12346), ("open", 12347), ("active", 12346)] {
            f.snapshot(status, updated);
            f.webhook().await.unwrap();
            assert_eq!(f.db.get_task(&task).unwrap().status, TaskStatus::Todo);
        }
        f.snapshot("open", 12347);
        f.sync().await;
        assert_eq!(f.count("task.updated"), 2);
        assert_eq!(f.db.pending_wakeups().unwrap().len(), wakeups);
        assert_eq!(lock(&f.remote).writes, 2);
        assert!(f.approvals().is_empty());
    }
}

#[tokio::test]
async fn newer_remote_reversal_invalidates_unobserved_push_and_both_hashes() {
    let f = Fixture::new(TrackerSyncMode::AutoSync).await;
    f.sync().await;
    let task = f.link().task_id;
    f.status(TaskStatus::InProgress);
    f.engine.poll_trackers().await;
    assert_eq!(lock(&f.remote).writes, 1);
    // First a stale copy of the original ticket, then a real remote change back.
    f.snapshot("open", 12345);
    f.webhook().await.unwrap();
    assert_eq!(f.db.get_task(&task).unwrap().status, TaskStatus::InProgress);
    f.snapshot("open", 12347);
    f.sync().await;
    assert_eq!(f.db.get_task(&task).unwrap().status, TaskStatus::Todo);
    assert!(f.link().last_pushed_status.is_none());
    assert!(f.link().last_outbound_hash.is_none());
    f.snapshot("active", 12348);
    f.sync().await;
    assert_eq!(f.db.get_task(&task).unwrap().status, TaskStatus::InProgress);
    f.snapshot("open", 12349);
    f.sync().await;
    assert_eq!(f.db.get_task(&task).unwrap().status, TaskStatus::Todo);
    f.sync().await;
    assert_eq!(f.count("task.updated"), 4);
    assert_eq!(lock(&f.remote).writes, 1);
}

#[tokio::test]
async fn approval_and_echo_reservation_commit_together_even_without_finish() {
    let f = Fixture::new(TrackerSyncMode::ApprovalRequired).await;
    f.sync().await;
    f.comment();
    f.sync().await;
    let approval = f.approvals().pop().unwrap().id;
    f.engine
        .decide_approval(&f.company, &approval, ApprovalDecision::Approved, None)
        .unwrap();
    let (link, version, request) = f.db.approved_tracker_write(&approval).unwrap();
    let TrackerWriteAction::PostComment { body, comment_id } = request.action else {
        panic!("expected comment approval");
    };
    let hash = comment_hash(&body);
    let revision = f.db.stored_tracker(&f.id).unwrap().integration.updated_at;
    let claim = |revision| {
        f.db.claim_tracker_write(
            &link,
            None,
            Some(&approval),
            version,
            revision,
            Some((&comment_id, &hash)),
        )
    };
    // A stale configuration must roll back both the approval claim and the reservation.
    assert!(claim(revision - 1).is_err());
    assert!(!f.db.tracker_echo(&link, None, &hash).unwrap());
    claim(revision).unwrap();
    assert!(f.db.tracker_echo(&link, None, &hash).unwrap());
    assert!(f.db.approved_tracker_write(&approval).is_err());

    // Simulate exiting after delivery, before either success or failure was recorded.
    lock(&f.remote)
        .comments
        .push(json!({"id":"saved","comment_text":body}));
    f.sync().await;
    assert_eq!(f.link().last_pushed_comment_id, Some(comment_id));
    assert_eq!(f.link().sync_state, TrackerLinkSyncState::Synced);
    assert_eq!(f.count("comment.created"), 1);
    assert_eq!(lock(&f.remote).writes, 0);
}

#[tokio::test]
async fn clickup_name_only_echo_uses_the_list_state_id_at_and_after_receipt_time() {
    for updated in [12346, 12347] {
        let f = Fixture::new(TrackerSyncMode::AutoSync).await;
        lock(&f.remote).name_only = true;
        f.snapshot("OPEN", 12345);
        let mut mapping = f.db.tracker_mappings(&f.id).unwrap().remove(0);
        let mut open = state("p1_open", TaskStatus::Todo);
        open.external_state_name = "open".into();
        let mut active = state("p1_active", TaskStatus::InProgress);
        active.external_state_name = "in progress".into();
        mapping.status_map_override = Some(vec![open, active]);
        f.db.save_tracker_mapping(&mapping).unwrap();
        f.sync().await;
        let task = f.link().task_id;
        assert_eq!(f.db.get_task(&task).unwrap().status, TaskStatus::Todo);
        assert_eq!(f.link().external_status, "p1_open");
        f.engine
            .update_task(
                &f.company,
                &Actor::User,
                &task,
                TaskPatch {
                    title: Some("Local title".into()),
                    status: Some(TaskStatus::InProgress),
                    ..Default::default()
                },
            )
            .unwrap();
        let wakeups = f.db.pending_wakeups().unwrap().len();
        f.engine.poll_trackers().await;
        assert_eq!(lock(&f.remote).status, "in progress");
        assert_eq!(f.link().last_pushed_status.as_deref(), Some("p1_active"));
        f.snapshot("open", 12346);
        f.webhook().await.unwrap();
        assert_eq!(f.link().last_pushed_status.as_deref(), Some("p1_active"));
        f.snapshot("In Progress", updated);
        f.sync().await;
        assert!(f.link().last_pushed_status.is_none());
        f.snapshot("IN PROGRESS", updated + 1);
        f.webhook().await.unwrap();
        assert_eq!(f.db.get_task(&task).unwrap().title, "Local title");
        assert_eq!(f.link().external_status, "p1_active");
        assert_eq!(f.count("task.updated"), 1);
        assert_eq!(f.db.pending_wakeups().unwrap().len(), wakeups);
        // A different title defeats both hash guards. The mapped state alone
        // should suppress a PUT when the local status returns before dispatch.
        f.status(TaskStatus::Todo);
        f.engine
            .update_task(
                &f.company,
                &Actor::User,
                &task,
                TaskPatch {
                    title: Some("Revised local title".into()),
                    status: Some(TaskStatus::InProgress),
                    ..Default::default()
                },
            )
            .unwrap();
        f.sync().await;
        assert_eq!(lock(&f.remote).writes, 1);
        assert_eq!(f.db.get_task(&task).unwrap().title, "Revised local title");
    }
}

#[tokio::test]
async fn comments_leave_the_status_snapshot_intact_on_receipt_and_recovery() {
    let f = Fixture::new(TrackerSyncMode::AutoSync).await;
    f.sync().await;
    f.status(TaskStatus::InProgress);
    f.sync().await;
    let task = f.db.get_task(&f.link().task_id).unwrap();
    let snapshot = task_hash(&task.title, &task.description, task.status, task.priority);
    f.comment();
    f.sync().await;
    assert_eq!(f.link().last_outbound_hash.as_ref(), Some(&snapshot));
    lock(&f.remote).lose_comment_receipt = true;
    f.engine
        .add_comment(&f.company, &Actor::User, &task.id, "Lost receipt")
        .unwrap();
    f.engine.sync_tracker(&f.company, &f.id).await.unwrap_err();
    assert_eq!(f.link().sync_state, TrackerLinkSyncState::Synced);
    assert_eq!(f.link().last_outbound_hash.as_ref(), Some(&snapshot));
    assert_eq!(f.db.list_comments(&task.id).unwrap().len(), 2);
}

#[tokio::test]
async fn capped_approvals_wait_without_starving_later_owner_edits() {
    let f = Fixture::new(TrackerSyncMode::ApprovalRequired).await;
    f.sync().await;
    let task = f.link().task_id;
    let actor = Actor::Agent(f.agent.clone());
    let post = |n| {
        f.engine
            .add_comment(&f.company, &actor, &task, &format!("Comment {n}"))
            .unwrap()
    };
    // The final edit hits the transactional guard after the batch was selected.
    for n in 0..=MAX_PENDING_APPROVALS {
        post(n);
    }
    f.sync().await;
    let pending = f.approvals();
    assert_eq!(pending.len(), MAX_PENDING_APPROVALS as usize);
    assert!(f.db.tracker_edits(&f.id).unwrap().is_empty());
    for n in 1..100 {
        post(MAX_PENDING_APPROVALS + n);
    }
    f.comment();
    f.sync().await;
    assert_eq!(f.approvals().len(), pending.len() + 1);
    assert!(f.db.tracker_edits(&f.id).unwrap().is_empty());
    f.engine
        .decide_approval(&f.company, &pending[0].id, ApprovalDecision::Rejected, None)
        .unwrap();
    assert_eq!(f.db.tracker_edits(&f.id).unwrap().len(), 100);
    f.sync().await;
    assert_eq!(f.approvals().len(), pending.len() + 1);
    assert!(f.db.tracker_edits(&f.id).unwrap().is_empty());
    assert_eq!(lock(&f.remote).writes, 0);

    // Older intents still require approval. A new auto-sync edit can proceed.
    let mut config = f.db.stored_tracker(&f.id).unwrap();
    config.integration.sync_mode = TrackerSyncMode::AutoSync;
    f.db.save_tracker(&config, None).unwrap();
    post(200);
    f.sync().await;
    assert_eq!(lock(&f.remote).writes, 1);
    assert_eq!(lock(&f.remote).comments[0]["comment_text"], "Comment 200");
}
