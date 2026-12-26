//! Owner RPCs and signed notifications against loopback stand-ins only.
mod common;
use axum::{
    Json, Router,
    body::Bytes,
    extract::State,
    http::{Method, StatusCode, Uri},
};
use common::{Client, TestServer, insert_ask};
use serde_json::{Value, json};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use zerohead_core::*;
use zerohead_store::TaskPatch;

const TOKEN: &str = "example-tracker-credential";
const SIGNING: &str = "example-signing-secret";

#[derive(Default)]
struct Remote {
    writes: usize,
    pulls: usize,
    done: bool,
    comment: bool,
    fail: bool,
    reflect: bool,
}

fn page(nodes: Value) -> Value {
    json!({"nodes":nodes,"pageInfo":{"hasNextPage":false}})
}

async fn provider(
    State(remote): State<Arc<Mutex<Remote>>>,
    method: Method,
    uri: Uri,
    body: Bytes,
) -> (StatusCode, Json<Value>) {
    let mut r = remote.lock().unwrap();
    let req = serde_json::from_slice::<Value>(&body).unwrap_or_default();
    let q = req["query"].as_str().unwrap_or_default();
    let status = if r.done { "done" } else { "open" };
    let name = if r.reflect { TOKEN } else { "Studio" };
    let comments = if r.comment {
        json!([{"id":"c","body":"Finished","comment_text":"Finished"}])
    } else {
        json!([])
    };
    let value = match (method, uri.path()) {
        (Method::GET, "/user") => json!({"user":{"username":"Test"}}),
        (Method::GET, "/team") => json!({"teams":[{"id":"w","name":name}]}),
        (Method::GET, "/team/w/space") => json!({"spaces":[{"id":"s","name":"Space"}]}),
        (Method::GET, "/space/s/folder") => json!({"folders":[]}),
        (Method::GET, "/space/s/list") => {
            json!({"lists":[{"id":"t","name":"List","statuses":[{"id":"done","status":"done"}]}]})
        }
        (Method::GET, "/list/t/task") => {
            r.pulls += 1;
            json!({"last_page":true,"tasks":[{"id":"i","name":"Ticket","url":"https://app.clickup.com/t/i","status":{"id":status,"status":status,"type":status},"date_updated":"1000"}]})
        }
        (Method::GET, "/task/i/comment") => json!({"comments":comments}),
        (Method::PUT, "/task/i") => {
            r.writes += 1;
            r.done = true;
            json!({"id":"i"})
        }
        (Method::POST, "/task/i/comment") => {
            r.writes += 1;
            r.comment = true;
            json!({"id":"c"})
        }
        (Method::POST, "/") => {
            let data = if q.contains("viewer") {
                json!({"viewer":{"id":"viewer","organization":{"id":"w","name":name}}})
            } else if q.contains("workflowStates") {
                json!({"workflowStates":page(json!([{"id":"done","name":"done","type":"completed","team":{"id":"t"}}]))})
            } else if q.contains("projects(") {
                json!({"projects":page(json!([]))})
            } else if q.contains("teams(") {
                json!({"teams":page(json!([{"id":"t","name":"Team"}]))})
            } else if q.contains("issueUpdate") {
                r.writes += 1;
                r.done = true;
                json!({"issueUpdate":{"success":true}})
            } else if q.contains("commentCreate") {
                r.writes += 1;
                r.comment = true;
                json!({"commentCreate":{"success":true,"comment":{"id":"c"}}})
            } else {
                r.pulls += 1;
                json!({"issues":page(json!([{"id":"i","identifier":"ENG-1","title":"Ticket","url":"https://linear.app/example","team":{"id":"t"},"state":{"id":status,"name":status,"type":status},"updatedAt":"1970-01-01T00:00:01Z","comments":{"nodes":comments}}]))})
            };
            json!({"data":data})
        }
        _ => panic!("unexpected mock request"),
    };
    if r.fail {
        return (StatusCode::BAD_GATEWAY, Json(json!({"error":TOKEN})));
    }
    (StatusCode::OK, Json(value))
}

struct Fixture {
    server: TestServer,
    remote: Arc<Mutex<Remote>>,
    client: Client,
    company: CompanyId,
    params: Value,
    path: String,
}

fn safe(v: &Value) {
    let value = v.to_string();
    assert!(!value.contains(TOKEN) && !value.contains(SIGNING) && !value.contains("v1."));
}

impl Fixture {
    async fn new(kind: &str) -> Self {
        assert_eq!(API_LEVEL, 79);
        assert_eq!(TRACKERS_API_LEVEL, 67);
        let server = TestServer::start_unconnected().await;
        let remote = Arc::new(Mutex::new(Remote::default()));
        let app = Router::new().fallback(provider).with_state(remote.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        server
            .server
            .engine()
            .point_trackers_at(listener.local_addr().unwrap());
        // Each test asks for its syncs itself. The one about deliveries turns this on again.
        server.server.engine().pause_tracker_checks(true);
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let mut client = server.client().await;
        let company: CompanyId = serde_json::from_value(
            client
                .ok("companies.create", json!({"name":"Studio"}))
                .await["company"]["id"]
                .clone(),
        )
        .unwrap();
        let raw =
            json!({"company_id":company,"kind":kind,"auth_kind":"api_token","credential":TOKEN});
        assert_eq!(client.ok("trackers.test", raw.clone()).await["id"], "w");
        let mut create = raw;
        create["webhook_secret"] = json!(SIGNING);
        create["webhook_enabled"] = json!(true);
        create["mappings"] = json!([{"external_container_id":"t","external_container_name":"Queue","external_container_kind":if kind=="linear"{"team"}else{"list"}}]);
        create["status_map"] =
            json!([{"task_status":"done","external_state_id":"done","external_state_name":"done"}]);
        let result = client.ok("trackers.create", create).await;
        safe(&result);
        assert_eq!(result["integration"]["sync_mode"], "approval_required");
        let path = result["webhook_path"].as_str().unwrap().to_owned();
        let params = json!({"company_id":company,"integration_id":result["integration"]["id"]});
        Self {
            server,
            remote,
            client,
            company,
            params,
            path,
        }
    }

    async fn sync(&mut self) -> Value {
        self.client
            .ok("trackers.sync_now", self.params.clone())
            .await
    }
    async fn update(&mut self, fields: Value) -> Value {
        let mut p = self.params.clone();
        p.as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        self.client.ok("trackers.update", p).await
    }
    async fn task(&mut self) -> TaskId {
        let report = self.sync().await;
        assert_eq!(report["pulled_created"], 1);
        let links = self
            .client
            .ok("trackers.links_list", json!({"company_id":self.company}))
            .await;
        TaskId::from(
            links["links"]
                .as_object()
                .unwrap()
                .keys()
                .next()
                .unwrap()
                .clone(),
        )
    }
    async fn agent_edits(&mut self, task: &TaskId) -> Actor {
        let a=self.client.ok("agents.create",json!({"company_id":self.company,"name":"Sam","title":"Engineer","adapter":"claude_code","paused":true})).await;
        let actor = Actor::Agent(serde_json::from_value(a["agent"]["id"].clone()).unwrap());
        let engine = self.server.server.engine();
        engine
            .update_task(
                &self.company,
                &actor,
                task,
                TaskPatch {
                    status: Some(TaskStatus::Done),
                    ..Default::default()
                },
            )
            .unwrap();
        engine
            .add_comment(&self.company, &actor, task, "Finished")
            .unwrap();
        actor
    }
    async fn hook(&self, path: &str, body: Vec<u8>, signature: String) -> u16 {
        let url = self.server.url(path);
        tokio::task::spawn_blocking(move || {
            ureq::Agent::config_builder()
                .http_status_as_error(false)
                .build()
                .new_agent()
                .post(url)
                .header("x-signature", signature)
                .send(body)
                .unwrap()
                .status()
                .as_u16()
        })
        .await
        .unwrap()
    }
}

#[tokio::test]
async fn both_providers_round_trip_agent_approvals_and_ignore_echoes() {
    for kind in ["linear", "clickup"] {
        let mut f = Fixture::new(kind).await;
        assert_eq!(
            f.client.ok("trackers.test", f.params.clone()).await["name"],
            "Studio"
        );
        assert_eq!(
            f.client.ok("trackers.discover", f.params.clone()).await[0]["states"][0]["id"],
            "done"
        );
        let task = f.task().await;
        for method in ["trackers.list", "trackers.get"] {
            let read = f.client.ok(method, f.params.clone()).await;
            safe(&read);
            assert!(!read.to_string().contains(&f.path));
            assert!(read.to_string().contains("••••"));
        }
        let actor = f.agent_edits(&task).await;
        assert_eq!(f.sync().await["queued_approvals"], 2);
        assert_eq!(f.remote.lock().unwrap().writes, 0);
        let db = f.server.server.store().company(&f.company).unwrap();
        let approvals = db
            .list_approvals(Some(ApprovalStatus::Pending), 20)
            .unwrap();
        assert_eq!(approvals.len(), 2);
        for a in approvals {
            assert_eq!(a.kind, TRACKER_WRITE_KIND);
            let p = json!({"company_id":f.company,"approval_id":a.id,"decision":"approved"});
            safe(&f.client.ok("approvals.decide", p.clone()).await);
            f.client.fails("approvals.decide", p).await;
        }
        // The provider receipt takes precedence over the older pull until the echo arrives.
        let current = f
            .client
            .ok(
                "trackers.links_list",
                json!({"company_id":f.company,"task_ids":[task]}),
            )
            .await;
        assert_eq!(
            current["links"][task.as_str()][0]["external_status"],
            "done"
        );
        assert_eq!(f.sync().await["skipped_echoes"], 2);
        assert_eq!(f.remote.lock().unwrap().writes, 2);
        let rows = db.list_activity(100).unwrap();
        safe(&json!(rows));
        assert_eq!(
            rows.iter()
                .filter(|a| a.action == "tracker.write_sent"
                    && a.actor == actor
                    && a.details["approval_id"].is_string())
                .count(),
            2
        );
        let links = f
            .client
            .ok(
                "trackers.links_list",
                json!({"company_id":f.company,"task_ids":[task]}),
            )
            .await;
        assert_eq!(links["links"][task.as_str()][0]["sync_state"], "synced");
        f.client.ok("trackers.delete", f.params).await;
        assert!(db.get_task(&task).is_ok());
        assert!(db.tracker_summaries(&task).unwrap().is_empty());
        f.server.stop().await;
    }
}

#[tokio::test]
async fn auto_sync_reports_the_actor_and_never_retries_an_uncertain_write() {
    let mut f = Fixture::new("clickup").await;
    f.update(json!({"sync_mode":"auto_sync"})).await;
    let task = f.task().await;
    let actor = f.agent_edits(&task).await;
    assert_eq!(f.sync().await["pushed_count"], 2);
    let db = f.server.server.store().company(&f.company).unwrap();
    assert_eq!(
        db.list_activity(100)
            .unwrap()
            .iter()
            .filter(|a| a.action == "tracker.write_sent" && a.actor == actor)
            .count(),
        2
    );
    f.client
        .ok(
            "tasks.comment",
            json!({"company_id":f.company,"task_id":task,"body":"Another comment"}),
        )
        .await;
    f.remote.lock().unwrap().fail = true;
    let report = f.sync().await;
    safe(&report);
    assert!(report["error"].is_string());
    let latest = f.client.ok("trackers.get", f.params.clone()).await;
    assert_eq!(latest["last_report"], report);
    assert_eq!(latest["failed_task_count"], 1);
    assert_eq!(
        db.tracker_summaries(&task).unwrap()[0].sync_state,
        TrackerLinkSyncState::Error
    );
    f.remote.lock().unwrap().fail = false;
    f.sync().await;
    assert_eq!(f.remote.lock().unwrap().writes, 3);
    f.server.stop().await;
}

/// The owner lets edits go out by themselves, but another bot asked for this work (`plan/51` §5).
#[tokio::test]
async fn auto_sync_asks_the_owner_in_work_another_bot_asked_for() {
    let mut f = Fixture::new("clickup").await;
    f.update(json!({"sync_mode":"auto_sync"})).await;
    let task = f.task().await;
    let mut agents = Vec::new();
    for name in ["Ada", "Bo"] {
        let made = json!({"company_id":f.company,"name":name,"title":"Helper",
                          "adapter":"claude_code","paused":true});
        let made = f.client.ok("agents.create", made).await;
        agents.push(serde_json::from_value::<AgentId>(made["agent"]["id"].clone()).unwrap());
    }
    let give = json!({"company_id":f.company,"task_id":task,"assignee_agent_id":agents[1]});
    f.client.ok("tasks.update", give).await;
    let db = f.server.server.store().company(&f.company).unwrap();
    let asking = f.server.seed_run(&db, &agents[0], None, None).await;
    insert_ask(
        f.server.dir.path(),
        f.company.as_str(),
        "h1",
        asking.id.as_str(),
        task.as_str(),
    );

    // The owner's own comment goes out as before.
    let own = json!({"company_id":f.company,"task_id":task,"body":"From me"});
    f.client.ok("tasks.comment", own).await;
    assert_eq!(f.sync().await["pushed_count"], 1);
    f.agent_edits(&task).await;
    let report = f.sync().await;
    assert_eq!(report["queued_approvals"], 2, "{report}");
    assert_eq!(f.remote.lock().unwrap().writes, 1);
    let waiting = db
        .list_approvals(Some(ApprovalStatus::Pending), 20)
        .unwrap();
    assert_eq!(waiting.len(), 2);
    for approval in &waiting {
        let handoff = approval.handoff.as_ref().unwrap();
        assert_eq!(handoff.asked_by[0].name, "Ada");
        assert!(handoff.destination.is_some());
    }
    let (words, status): (Vec<_>, Vec<_>) = waiting
        .iter()
        .partition(|approval| approval.details.contains("Finished"));
    let shown = json!({"company_id":f.company,"approval_id":words[0].id});
    let shown = f.client.ok("approvals.payload", shown).await;
    assert_eq!(
        shown["parts"],
        json!([{"label":"comment","text":"Finished"}])
    );

    // The stand-in gives every comment the same ID, so the status is the one that goes out.
    let mut decide = json!({"company_id":f.company,"approval_id":status[0].id,
                            "decision":"approved"});
    f.client.ok("approvals.decide", decide.clone()).await;
    assert_eq!(f.remote.lock().unwrap().writes, 2);
    // The hand-off is stopped before the owner answers the other one.
    let path = f.server.dir.path().join("data/companies");
    let path = path.join(f.company.as_str()).join("company.sqlite");
    let conn = rusqlite::Connection::open(path).unwrap();
    conn.busy_timeout(Duration::from_secs(10)).unwrap();
    conn.execute(
        "UPDATE handoffs SET state='dismissed', ended='stopped', ended_at=1e15",
        [],
    )
    .unwrap();
    decide["approval_id"] = json!(words[0].id);
    let answer = f.client.call("approvals.decide", decide).await;
    assert!(
        answer
            .as_ref()
            .map_or(true, |answer| answer["approval"]["status"] == "rejected"),
        "{answer:?}"
    );
    f.sync().await;
    assert_eq!(f.remote.lock().unwrap().writes, 2);
    f.server.stop().await;
}

#[tokio::test]
async fn delivery_is_bounded_authenticated_debounced_and_revocable() {
    let mut f = Fixture::new("clickup").await;
    f.task().await;
    let body = b"{ \"hint\": true }";
    let tag = ring::hmac::sign(
        &ring::hmac::Key::new(ring::hmac::HMAC_SHA256, SIGNING.as_bytes()),
        body,
    );
    let signature: String = tag.as_ref().iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(
        f.hook(&f.path, vec![1; 256 * 1024 + 1], signature.clone())
            .await,
        413
    );
    assert_eq!(
        f.hook(&f.path, b"{}".to_vec(), signature.clone()).await,
        401
    );
    assert_eq!(
        f.hook(
            "/api/webhooks/trackers/unknown",
            body.to_vec(),
            signature.clone()
        )
        .await,
        404
    );
    for _ in 0..8 {
        assert_eq!(f.hook(&f.path, body.to_vec(), signature.clone()).await, 202);
    }
    // The regular check takes all eight hints in one pass. The next one finds no work.
    let engine = f.server.server.engine().clone();
    engine.pause_tracker_checks(false);
    tokio::time::timeout(Duration::from_secs(20), async {
        while f.remote.lock().unwrap().pulls < 2 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the regular check took no hint");
    engine.pause_tracker_checks(true);
    let id = serde_json::from_value(f.params["integration_id"].clone()).unwrap();
    drop(engine.lock_tracker(&f.company, &id).await);
    engine.poll_trackers().await;
    assert_eq!(f.remote.lock().unwrap().pulls, 2);
    let rotation = f.update(json!({"rotate_webhook_token":true})).await;
    assert_ne!(rotation["webhook_path"], f.path);
    assert_eq!(f.hook(&f.path, body.to_vec(), signature.clone()).await, 404);
    f.update(json!({"enabled":false})).await;
    assert_eq!(
        f.hook(
            rotation["webhook_path"].as_str().unwrap(),
            body.to_vec(),
            signature
        )
        .await,
        404
    );
    f.client.fails("trackers.sync_now", f.params.clone()).await;
    let mut enable = f.params.clone();
    enable["enabled"] = json!(true);
    f.client.fails("trackers.update", enable).await;
    let read = f.update(json!({"enabled":true,"pull_enabled":true})).await;
    assert_eq!(read["integration"]["push_status_enabled"], false);
    f.server.stop().await;
}

#[tokio::test]
async fn invalid_mapping_rolls_back_and_secrets_never_return_in_errors() {
    let mut f = Fixture::new("linear").await;
    let other = f
        .client
        .ok("companies.create", json!({"name":"Second"}))
        .await["company"]["id"]
        .clone();
    let task = f
        .client
        .ok("tasks.create", json!({"company_id":other,"title":"Other"}))
        .await["task"]["id"]
        .clone();
    f.client
        .fails(
            "trackers.links_list",
            json!({"company_id":f.company,"task_ids":[task]}),
        )
        .await;
    let mut update = f.params.clone();
    update["name"] = json!("Changed");
    update["mappings"] = json!([{"external_container_kind":"team","external_container_id":"t","external_container_name":"Team","project_id":"unknown"}]);
    f.client.fails("trackers.update", update).await;
    let read = f.client.ok("trackers.get", f.params.clone()).await;
    assert_eq!(read["integration"]["name"], "Studio");
    assert_eq!(read["mappings"].as_array().unwrap().len(), 1);
    let bad = f
        .client
        .call(
            "trackers.create",
            json!({"company_id":f.company,"kind":TOKEN,"credential":SIGNING}),
        )
        .await
        .unwrap_err();
    safe(&json!(bad));
    f.remote.lock().unwrap().reflect = true;
    safe(&json!(
        f.client
            .call("trackers.test", f.params.clone())
            .await
            .unwrap_err()
    ));
    f.server.stop().await;
}

#[tokio::test]
async fn rejection_rotation_and_stale_approvals_never_send() {
    let mut f = Fixture::new("linear").await;
    let task = f.task().await;
    f.agent_edits(&task).await;
    f.sync().await;
    let db = f.server.server.store().company(&f.company).unwrap();
    let mut requests = db
        .list_approvals(Some(ApprovalStatus::Pending), 20)
        .unwrap();
    let comment = requests.remove(0);
    let status = requests.remove(0);
    f.client
        .ok(
            "approvals.decide",
            json!({"company_id":f.company,"approval_id":comment.id,"decision":"rejected"}),
        )
        .await;
    f.client
        .ok(
            "tasks.update",
            json!({"company_id":f.company,"task_id":task,"status":"todo"}),
        )
        .await;
    f.client
        .fails(
            "approvals.decide",
            json!({"company_id":f.company,"approval_id":status.id,"decision":"approved"}),
        )
        .await;
    assert_eq!(
        db.tracker_summaries(&task).unwrap()[0].sync_state,
        TrackerLinkSyncState::Synced
    );
    f.client
        .ok(
            "tasks.comment",
            json!({"company_id":f.company,"task_id":task,"body":"New"}),
        )
        .await;
    f.sync().await;
    let pending = db
        .list_approvals(Some(ApprovalStatus::Pending), 10)
        .unwrap()
        .pop()
        .unwrap();
    f.update(json!({"credential":"replacement-test-credential"}))
        .await;
    assert_eq!(
        db.get_approval(&pending.id).unwrap().status,
        ApprovalStatus::Rejected
    );
    f.client
        .fails(
            "approvals.decide",
            json!({"company_id":f.company,"approval_id":pending.id,"decision":"approved"}),
        )
        .await;
    assert_eq!(f.remote.lock().unwrap().writes, 0);
    f.server.stop().await;
}

#[tokio::test]
async fn concurrent_decisions_claim_once_and_a_failed_approval_is_spent() {
    let mut f = Fixture::new("clickup").await;
    let task = f.task().await;
    let db = f.server.server.store().company(&f.company).unwrap();
    f.client
        .ok(
            "tasks.comment",
            json!({"company_id":f.company,"task_id":task,"body":"Finished"}),
        )
        .await;
    f.sync().await;
    let a = db
        .list_approvals(Some(ApprovalStatus::Pending), 10)
        .unwrap()
        .pop()
        .unwrap();
    let mut second = f.server.client().await;
    let p = json!({"company_id":f.company,"approval_id":a.id,"decision":"approved"});
    let (left, right) = tokio::join!(
        f.client.call("approvals.decide", p.clone()),
        second.call("approvals.decide", p)
    );
    assert_ne!(left.is_ok(), right.is_ok());
    assert_eq!(f.remote.lock().unwrap().writes, 1);
    f.client
        .ok(
            "tasks.comment",
            json!({"company_id":f.company,"task_id":task,"body":"Later"}),
        )
        .await;
    f.sync().await;
    let a = db
        .list_approvals(Some(ApprovalStatus::Pending), 10)
        .unwrap()
        .pop()
        .unwrap();
    f.remote.lock().unwrap().fail = true;
    let p = json!({"company_id":f.company,"approval_id":a.id,"decision":"approved"});
    safe(&json!(
        f.client
            .call("approvals.decide", p.clone())
            .await
            .unwrap_err()
    ));
    assert!(db.approved_tracker_write(&a.id).is_err());
    let summary = &db.tracker_summaries(&task).unwrap()[0];
    assert_eq!(summary.sync_state, TrackerLinkSyncState::Error);
    assert_eq!(
        summary.last_error.as_deref(),
        Some("Tracker comment delivery unconfirmed")
    );
    f.client.fails("approvals.decide", p).await;
    assert_eq!(f.remote.lock().unwrap().writes, 2);
    f.server.stop().await;
}

#[tokio::test]
async fn setup_paths_are_digest_only_and_never_traced_or_broadcast() {
    use std::io::Write;
    use tracing_subscriber::prelude::*;
    static LOG: Mutex<Vec<u8>> = Mutex::new(Vec::new());
    struct Writer;
    impl Write for Writer {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            LOG.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let layer = tracing_subscriber::fmt::layer()
        .with_writer(|| Writer)
        .with_filter(tracing_subscriber::filter::filter_fn(|meta| {
            meta.target().starts_with("zerohead") || meta.target().starts_with("tower_http")
        }));
    tracing_subscriber::registry().with(layer).init();
    let mut f = Fixture::new("linear").await;
    let token = f.path.rsplit('/').next().unwrap().to_owned();
    {
        let path = f
            .server
            .server
            .store()
            .company_dir(&f.company)
            .join("company.sqlite");
        let conn =
            rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
                .unwrap();
        let digest: String = conn
            .query_row(
                "SELECT webhook_token FROM tracker_integrations",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_ne!(digest, token);
    }
    let mut events = f.server.server.engine().subscribe();
    let result = f
        .update(json!({"webhook_secret":"rotated-test-signing-secret"}))
        .await;
    let rotated = result["webhook_path"].as_str().unwrap();
    assert_eq!(f.hook(rotated, b"{}".to_vec(), "bad".into()).await, 401);
    let event = events.try_recv().unwrap();
    let published = json!(event.event);
    safe(&published);
    let log = String::from_utf8_lossy(&LOG.lock().unwrap()).into_owned();
    for secret in [
        TOKEN,
        SIGNING,
        "rotated-test-signing-secret",
        &token,
        rotated.rsplit('/').next().unwrap(),
    ] {
        assert!(!log.contains(secret));
        assert!(!published.to_string().contains(secret));
    }
    f.server.stop().await;
}
