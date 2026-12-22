//! Exercise the real owner CLI and automatic local pairing against a temporary install.
#[path = "../../server/tests/common/mod.rs"]
mod common;

use common::TestServer;
use serde_json::{Value, json};

async fn command(server: &TestServer, args: &[&str]) -> std::process::Output {
    let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_zerohead"));
    cmd.arg("--home")
        .arg(server.server.store().root())
        .arg("--bind")
        .arg("127.0.0.1")
        .arg("--port")
        .arg(server.server.address().port().to_string())
        .arg("tracker")
        .args(args);
    tokio::task::spawn_blocking(move || cmd.output().unwrap())
        .await
        .unwrap()
}

#[tokio::test]
async fn local_owner_commands_use_the_running_server() {
    let server = TestServer::start_unconnected().await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    server
        .server
        .engine()
        .point_trackers_at(listener.local_addr().unwrap());
    let app = axum::Router::new().fallback(|| async {
        axum::Json(json!({"data":{"viewer":{"id":"me","organization":{"id":"w","name":"Studio"}}}}))
    });
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let mut client = server.client().await;
    let c = client
        .ok("companies.create", json!({"name":"Studio"}))
        .await;
    let company = c["company"]["id"].as_str().unwrap();
    let view=client.ok("trackers.create",json!({"company_id":company,"kind":"linear","auth_kind":"api_token","credential":"example-stand-in-token"})).await;
    let id = view["integration"]["id"].as_str().unwrap();
    for args in [
        &["list", "--company", company, "--json"][..],
        &["status", "--json"],
        &["test", "--id", id, "--json"],
        &["sync", "--id", id, "--json"],
        &["sync", "--json"],
    ] {
        let out = command(&server, args).await;
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let data: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert!(!data.to_string().contains("example-stand-in-token"));
        match args[0] {
            "test" => assert_eq!(data["name"], "Studio"),
            "sync" => assert_eq!(data["reports"][0]["integration_id"], id),
            _ => assert_eq!(data["integrations"][0]["integration"]["id"], id),
        }
    }
    assert!(!command(&server, &["test"]).await.status.success());
    let text = command(&server, &["status"]).await;
    assert!(String::from_utf8_lossy(&text.stdout).contains("approval_required"));
    server.stop().await;
}
