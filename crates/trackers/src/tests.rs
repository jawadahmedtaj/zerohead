use super::*;
use axum::{
    Json, Router,
    body::Bytes,
    http::{Method, StatusCode, Uri},
};
use serde_json::json;
use vault::Purpose;
use zerohead_connectors::{SecretKey, VaultError};
use zerohead_core::{CompanyId, TrackerIntegrationId};

async fn serve(router: Router) -> String {
    let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = socket.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(socket, router).await.unwrap() });
    format!("http://{address}")
}

fn auth(kind: TrackerAuthKind) -> TrackerAuth {
    TrackerAuth {
        kind,
        webhook_secret: None,
        token: Secret::new("stand-in-credential"),
    }
}

fn page(nodes: Value) -> Value {
    json!({"nodes":nodes,"pageInfo":{"hasNextPage":false}})
}

async fn linear(headers: HeaderMap, Json(req): Json<Value>) -> Json<Value> {
    let query = req["query"].as_str().unwrap();
    let vars = &req["variables"];
    let header = headers[AUTHORIZATION].to_str().unwrap();
    if header == "Bearer stand-in-credential" {
        assert!(query.contains("viewer"))
    } else {
        assert_eq!(header, "stand-in-credential")
    }
    let data = if query.contains("viewer") {
        json!({"viewer":{"id":"me","organization":{"id":"org","name":"Example"}}})
    } else if query.contains("workflowStates") {
        json!({"workflowStates":page(json!([{"id":"s","name":"Open","type":"unstarted","team":{"id":"t"}}]))})
    } else if query.contains("projects(") {
        json!({"projects":page(json!([{"id":"p","name":"Project","teams":{"nodes":[{"id":"t"}]}}]))})
    } else if query.contains("teams(") {
        json!({"teams":page(json!([{"id":"t","name":"Team"}]))})
    } else if query.contains("issueUpdate") {
        assert_eq!(vars, &json!({"id":"i","stateId":"s"}));
        assert!(query.contains("issue{updatedAt}"));
        json!({"issueUpdate":{"success":true,"issue":{"updatedAt":"1970-01-01T00:00:03Z"}}})
    } else if query.contains("commentCreate") {
        assert_eq!(vars, &json!({"issueId":"i","body":"Hello"}));
        json!({"commentCreate":{"success":true,"comment":{"id":"c"}}})
    } else {
        assert!(query.contains("comments(first:20,orderBy:createdAt)"));
        assert_eq!(vars["filter"]["updatedAt"]["gte"], "1970-01-01T00:00:01Z");
        assert_eq!(vars["filter"]["or"][0]["team"]["id"]["in"][0], "t");
        if vars["after"].is_null() {
            json!({"issues":{"nodes":[],"pageInfo":{"hasNextPage":true,"endCursor":"next"}}})
        } else {
            assert_eq!(vars["after"], "next");
            json!({"issues":page(json!([{"id":"i","identifier":"ENG-123","title":"Example","url":"https://linear.app/example","team":{"id":"t"},
                "state":{"id":"s","name":"Open"},"priority":2.0,"updatedAt":"1970-01-01T00:00:02Z","comments":{"nodes":[{"id":"c","body":"Hello"}]}}]))})
        }
    };
    Json(json!({"data":data}))
}

async fn clickup(headers: HeaderMap, method: Method, uri: Uri, body: Bytes) -> Json<Value> {
    if headers[AUTHORIZATION] == "Bearer stand-in-credential" {
        assert!(matches!(uri.path(), "/team" | "/user"))
    } else {
        assert_eq!(headers[AUTHORIZATION], "stand-in-credential")
    }
    Json(match (method, uri.path()) {
        (Method::GET, "/user") => json!({"user":{"username":"Test"}}),
        (Method::GET, "/team") => json!({"teams":[{"id":1,"name":"Example"}]}),
        (Method::GET, "/team/1/space") => json!({"spaces":[{"id":"2"}]}),
        (Method::GET, "/space/2/folder") => json!({"folders":[{"id":"3"}]}),
        (Method::GET, "/folder/3/list") => json!({"lists":[{"id":"4","name":"Folder list"}]}),
        (Method::GET, "/space/2/list") => json!({"lists":[{"id":"5","name":"Other"}]}),
        (Method::GET, "/list/4" | "/list/5") => json!({"statuses":[{"id":"s","status":"Open"}]}),
        (Method::GET, "/list/4/task") => {
            let query = uri.query().unwrap();
            assert!(query.contains("date_updated_gt=999&include_closed=true"));
            if query.ends_with("page=0") {
                json!({"last_page":false,"tasks":[]})
            } else {
                assert!(query.ends_with("page=1"));
                json!({"last_page":true,"tasks":[{"id":"i","custom_id":"ENG-123","url":"https://app.clickup.com/t/i","date_updated":"2000",
                    "name":"Example","priority":{"id":"2"},"status":{"id":"s","status":"Open"}}]})
            }
        }
        (Method::GET, "/task/i/comment") => json!({"comments":[{"id":"c","comment_text":"Hello"}]}),
        (Method::POST, "/task/i/comment") => {
            assert_eq!(
                serde_json::from_slice::<Value>(&body).unwrap()["comment_text"],
                "Hello"
            );
            json!({"id":"c"})
        }
        (Method::PUT, "/task/i") => {
            assert_eq!(
                serde_json::from_slice::<Value>(&body).unwrap()["status"],
                "Open"
            );
            json!({"id":"i","date_updated":"3000"})
        }
        _ => panic!("unexpected endpoint {uri}"),
    })
}

#[tokio::test]
async fn direct_discovery_incremental_pages_comments_and_mutations() {
    let linear = Linear::for_test(&serve(Router::new().fallback(linear)).await);
    let clickup = ClickUp::for_test(&serve(Router::new().fallback(clickup)).await);
    for p in [&linear as &dyn TrackerProvider, &clickup] {
        let auth_api = auth(TrackerAuthKind::ApiToken);
        let org = p
            .test_connection(&auth(TrackerAuthKind::OAuthToken))
            .await
            .unwrap();
        assert_eq!(org.name, "Example");
        let containers = p.discover_containers(&auth_api).await.unwrap();
        assert_eq!(containers.len(), 2);
        let ids: Vec<_> = containers.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(
            ids,
            if p.kind() == TrackerKind::Linear {
                ["t", "p"]
            } else {
                ["4", "5"]
            }
        );
        assert!(containers.iter().all(|c| c.states[0].id == "s"));
        let c = &containers[0];
        let scope = TrackerPullScope {
            workspace_id: org.id,
            containers: vec![(c.kind.clone(), c.id.clone())],
        };
        let batch = p
            .pull_changes(&auth_api, &scope, Some("1000"))
            .await
            .unwrap();
        assert_eq!(batch.cursor, "2000");
        let ticket = &batch.tickets[0];
        assert_eq!(ticket.key, "ENG-123");
        assert_eq!(ticket.priority, Some(TaskPriority::High));
        assert_eq!(ticket.comments[0].body, "Hello");
        let receipt = p
            .push_status(&auth_api, &ticket.id, &c.states[0])
            .await
            .unwrap();
        assert_eq!(receipt.external_updated_at, Some(3000));
        assert_eq!(
            p.push_comment(&auth_api, &ticket.id, "Hello")
                .await
                .unwrap()
                .external_comment_id
                .as_deref(),
            Some("c")
        );
    }
}

#[test]
fn signatures_cover_exact_body_and_fail_closed() {
    let body = b"{ \"event\": 1 }";
    let key = "stand-in-signing-key";
    let secret = Secret::new(key);
    let signature = ring::hmac::sign(
        &ring::hmac::Key::new(ring::hmac::HMAC_SHA256, key.as_bytes()),
        body,
    );
    let hex: String = signature
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    for (kind, name) in [
        (TrackerKind::Linear, "linear-signature"),
        (TrackerKind::ClickUp, "x-signature"),
    ] {
        let p = provider_for(kind);
        let mut headers = HeaderMap::new();
        assert!(p.verify_webhook(&secret, &headers, body).is_err());
        for bad in ["ab".into(), "zz".repeat(32), "00".repeat(32)] {
            headers.insert(name, bad.parse().unwrap());
            assert!(p.verify_webhook(&secret, &headers, body).is_err());
        }
        headers.insert(name, hex.parse().unwrap());
        assert!(p.verify_webhook(&secret, &headers, body).unwrap().is_some());
        assert!(p.verify_webhook(&secret, &headers, b"{}").is_err());
    }
}

#[test]
fn ciphertext_is_bound_to_company_integration_and_purpose() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("connector.key");
    let key = SecretKey::load_or_create(&file).unwrap();
    let company = CompanyId::new();
    let id = TrackerIntegrationId::new();
    for (purpose, other) in [
        (Purpose::Credential, Purpose::WebhookSecret),
        (Purpose::WebhookSecret, Purpose::Credential),
    ] {
        let auth = auth(TrackerAuthKind::ApiToken);
        let sealed = purpose.seal(&key, &company, &id, &auth.token).unwrap();
        let reopened = SecretKey::load_or_create(&file).unwrap();
        assert_eq!(
            purpose.open(&reopened, &company, &id, &sealed).unwrap(),
            auth.token
        );
        for err in [
            purpose.open(&key, &CompanyId::new(), &id, &sealed),
            purpose.open(&key, &company, &TrackerIntegrationId::new(), &sealed),
            other.open(&key, &company, &id, &sealed),
        ] {
            let err = err.unwrap_err();
            assert!(matches!(err, VaultError::CannotOpen));
            assert!(!format!("{auth:?}{err:?}{err}{sealed}").contains("stand-in-credential"));
        }
    }
}

#[tokio::test]
async fn error_and_success_responses_cannot_reflect_credentials_or_exceed_limit() {
    for (code, body) in [
        (StatusCode::UNAUTHORIZED, "stand-in-credential".into()),
        (
            StatusCode::OK,
            json!({"teams":[{"id":"1","name":"stand-in-credential"}]}).to_string(),
        ),
        (StatusCode::OK, "x".repeat(MAX_BODY + 1)),
    ] {
        let base = serve(Router::new().fallback(move || async move { (code, body) })).await;
        let error = ClickUp::for_test(&base)
            .test_connection(&auth(TrackerAuthKind::ApiToken))
            .await
            .unwrap_err();
        assert!(!format!("{error:?}{error}").contains("stand-in-credential"));
    }
}

#[test]
fn priorities_require_an_exact_supported_value() {
    assert_eq!(priority(&json!(2)), Some(TaskPriority::High));
    assert_eq!(priority(&json!(2.5)), None);
    assert_eq!(priority(&json!(-1.0)), None);
    assert_eq!(priority(&json!(1e30)), None);
}
