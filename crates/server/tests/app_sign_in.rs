//! Signing in to an app end to end (`plan/52`): the owner's methods, the browser's way back on
//! this computer and through Connect, what the agents may then do, renewals, and what may never
//! leak. The apps are a stand-in on loopback and Connect is the link crate's stand-in. Nothing
//! here contacts a real service.

#[path = "../../connectors/tests/app_standin/mod.rs"]
mod app_standin;
mod common;
#[path = "../../connectors/tests/standin/mod.rs"]
mod standin;

use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use app_standin::{AppStandin, Faults};
use common::{Client, HoldingAdapter, PATIENCE, TestServer, get, next_run, post};
use serde_json::{Value, json};
use standin::{hinted, tool};
use tokio::sync::mpsc::UnboundedReceiver;
use zerohead_connectors::Limits;
use zerohead_engine::EngineConfig;
use zerohead_link::testing::FakeService;
use zerohead_link::{
    ConnectConfig, LoginPoll, account_info, generate_computer_keys, poll_device_login,
    register_computer, start_device_login,
};
use zerohead_runner::RunSpec;
use zerohead_server::connect_link::{self, StoredLink};
use zerohead_server::{Config, PushMessage, PushTransport, Server};

struct NoPush;

impl PushTransport for NoPush {
    fn send(&self, _: &PushMessage) -> Result<u16, String> {
        Err("tests do not contact push services".into())
    }
}

const TEN_MINUTES: Duration = Duration::from_secs(600);

fn tools() -> Vec<Value> {
    vec![
        hinted("list_issues", true),
        hinted("save_issue", false),
        // An app that says nothing of its tools is judged by their names.
        tool("get_user", "Reads a user."),
        tool("send_note", "Sends a note."),
    ]
}

struct Rig {
    server: TestServer,
    client: Client,
    specs: UnboundedReceiver<RunSpec>,
    company_id: String,
    apps: AppStandin,
}

async fn server_in(
    dir: tempfile::TempDir,
    apps: &AppStandin,
    ends_after: Duration,
    allowed_hosts: Vec<String>,
) -> (TestServer, UnboundedReceiver<RunSpec>) {
    let mut config = Config {
        home: dir.path().join("data"),
        bind: IpAddr::V4(Ipv4Addr::LOCALHOST),
        port: 0,
        web_dir: Some(dir.path().join("no-web-app")),
        allowed_hosts,
        engine: EngineConfig {
            tick: Duration::from_millis(20),
            max_runs: 4,
            ..EngineConfig::default()
        },
        max_runs_override: None,
        runs_per_hour_override: None,
        push: Some(Arc::new(NoPush)),
        connect_url: None,
        update: Default::default(),
        composio_cli: zerohead_server::ComposioCliOptions {
            search_path: false,
            ..Default::default()
        },
        harness: zerohead_server::harness::HarnessOptions {
            home: Some(dir.path().join("home")),
            search: Some(Vec::new()),
            ..Default::default()
        },
    };
    let specs = HoldingAdapter::install(&mut config);
    let limits = Limits {
        connect_timeout: Duration::from_secs(2),
        list_timeout: Duration::from_secs(5),
        call_timeout: Duration::from_secs(5),
        ..Limits::default()
    };
    let server = Server::start_with_apps_for_test(config, limits, apps.url.clone(), ends_after)
        .await
        .unwrap();
    let server = TestServer { server, dir };
    server.connect_harnesses().await;
    (server, specs)
}

impl Rig {
    async fn new() -> Self {
        Self::ending_after(TEN_MINUTES).await
    }

    async fn ending_after(ends_after: Duration) -> Self {
        let apps = AppStandin::start(tools()).await;
        let dir = tempfile::tempdir().unwrap();
        let (server, specs) = server_in(dir, &apps, ends_after, vec!["desk.lan".into()]).await;
        let mut client = server.client().await;
        let company_id = company(&mut client, "Acme").await;
        client
            .ok("events.subscribe", json!({"company_id": company_id}))
            .await;
        Self {
            server,
            client,
            specs,
            company_id,
            apps,
        }
    }

    async fn start(&mut self, what: Value) -> Value {
        let params = with_company(&self.company_id, what);
        self.client.ok("app_sign_in.start", params).await["sign_in"].clone()
    }

    async fn get(&mut self, id: &Value) -> Value {
        let params = json!({"company_id": self.company_id, "sign_in_id": id});
        self.client.ok("app_sign_in.get", params).await["sign_in"].clone()
    }

    /// Waits until the sign-in is over.
    async fn over(&mut self, id: &Value) -> Value {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let now = self.get(id).await;
            if now["state"] != "waiting" {
                return now;
            }
            assert!(Instant::now() < deadline, "never over: {now}");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// The whole of it, in a browser on this computer. The connector.
    async fn connect(&mut self, what: Value) -> Value {
        let started = self.start(what).await;
        let back = self.apps.visit(started["url"].as_str().unwrap()).await;
        assert!(
            back.starts_with(&self.server.url("/api/app-sign-in/return?")),
            "{back}"
        );
        let (status, page) = get(&back).await;
        assert_eq!(status, 200, "{page}");
        assert!(page.contains("You can close this window"));
        let done = self.over(&started["id"]).await;
        assert_eq!(done["state"], "connected", "{done}");
        self.connector(&done["connector_id"]).await
    }

    async fn connector(&mut self, id: &Value) -> Value {
        let params = json!({"company_id": self.company_id});
        self.client.ok("connectors.list", params).await["connectors"]
            .as_array()
            .unwrap()
            .iter()
            .find(|connector| connector["id"] == *id)
            .unwrap_or_else(|| panic!("no connector {id}"))
            .clone()
    }

    async fn test(&mut self, connector: &Value) -> Value {
        let params = json!({"company_id": self.company_id, "connector_id": connector["id"]});
        self.client.ok("connectors.test", params).await
    }

    async fn agent(&mut self, name: &str) -> String {
        let params = json!({"company_id": self.company_id, "name": name, "title": "Engineer", "adapter": "claude_code"});
        let id = self.client.ok("agents.create", params).await["agent"]["id"].clone();
        let params = json!({"company_id": self.company_id, "title": format!("{name}'s task"), "assignee_agent_id": id});
        self.client.ok("tasks.create", params).await;
        next_run(&mut self.specs).await.mcp.unwrap().token
    }

    async fn listed(&self, token: &str) -> Vec<String> {
        let (status, body) = rpc(&self.server, token, "tools/list", json!({})).await;
        assert_eq!(status, 200, "{body}");
        body["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["name"].as_str().unwrap().to_owned())
            .filter(|name| name.starts_with("x_"))
            .collect()
    }

    async fn call(&self, token: &str, name: &str) -> Result<String, String> {
        call_at(&self.server, token, name, json!({"text": "hi"})).await
    }

    async fn inbox(&mut self) -> Vec<Value> {
        let params = json!({"company_id": self.company_id});
        self.client.ok("inbox.list", params).await["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|item| item["kind"] == "expired_account" && item["done_at"].is_null())
            .cloned()
            .collect()
    }

    fn db(&self) -> rusqlite::Connection {
        let at = format!("data/companies/{}/company.sqlite", self.company_id);
        rusqlite::Connection::open(self.server.dir.path().join(at)).unwrap()
    }
}

/// Waits until `true`.
async fn until(what: &str, mut found: impl FnMut() -> bool) {
    let deadline = Instant::now() + PATIENCE;
    while !found() {
        assert!(Instant::now() < deadline, "never: {what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

fn with_company(company_id: &str, mut params: Value) -> Value {
    params["company_id"] = json!(company_id);
    params
}

async fn company(client: &mut Client, name: &str) -> String {
    client.ok("companies.create", json!({"name": name})).await["company"]["id"]
        .as_str()
        .unwrap()
        .to_owned()
}

async fn rpc(server: &TestServer, token: &str, method: &str, params: Value) -> (u16, Value) {
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
    post(&server.url("/mcp"), Some(token), body).await
}

async fn call_at(
    server: &TestServer,
    token: &str,
    name: &str,
    arguments: Value,
) -> Result<String, String> {
    let params = json!({"name": name, "arguments": arguments});
    let (status, body) = rpc(server, token, "tools/call", params).await;
    assert_eq!(status, 200, "{body}");
    let text = body["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .to_owned();
    if body["result"]["isError"] == true {
        Err(text)
    } else {
        Ok(text)
    }
}

#[tokio::test]
async fn the_owner_signs_in_on_the_computer_and_bots_may_read_and_ask_before_they_change() {
    let mut rig = Rig::new().await;
    let params = json!({"company_id": rig.company_id});
    let list = rig.client.ok("app_sign_in.apps", params.clone()).await;
    assert!(list["unavailable"].is_null());
    let ids: Vec<_> = list["apps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["id"].clone())
        .collect();
    assert_eq!(ids, ["linear", "clickup", "notion", "granola"]);
    assert!(
        !list.to_string().contains("http"),
        "an address is in the words: {list}"
    );

    let started = rig.start(json!({"app_id": "linear"})).await;
    assert_eq!(started["state"], "waiting");
    assert_eq!(started["only_on_computer"], true);
    let changed = rig.client.event_named("app_sign_in.changed").await;
    assert_eq!(changed["data"]["sign_in"], started);
    // A reloaded page finds it again.
    let list = rig.client.ok("app_sign_in.apps", params.clone()).await;
    assert_eq!(list["apps"][0]["sign_in"], started);

    let back = rig.apps.visit(started["url"].as_str().unwrap()).await;
    let (status, page) = get(&back).await;
    assert_eq!(status, 200);
    assert!(!page.contains("standin-code") && !page.contains("<script"));
    let created = rig.client.event_named("connector.created").await["data"]["connector"].clone();
    let done = rig.client.event_named("app_sign_in.changed").await["data"]["sign_in"].clone();
    assert_eq!(
        (&done["state"], &done["connector_id"]),
        (&json!("connected"), &created["id"])
    );
    assert!(done["url"].is_null());
    // The same answer again does nothing.
    assert_eq!(get(&back).await.0, 400);

    assert_eq!(
        (&created["slug"], &created["name"]),
        (&json!("linear"), &json!("Linear"))
    );
    assert_eq!(created["kind"], "mcp", "an older client reads it as before");
    assert_eq!(created["credential_set"], true);
    assert_eq!(
        created["approval"],
        json!({"type": "all_except", "tools": ["get_user", "list_issues"]})
    );
    let sign_in = &created["sign_in"];
    assert_eq!(
        (&sign_in["app_id"], &sign_in["needs_sign_in"]),
        (&json!("linear"), &json!(false))
    );
    assert!(sign_in["calls_last_day"].is_null() && sign_in["account"].is_null());
    let list = rig.client.ok("app_sign_in.apps", params).await;
    assert_eq!(list["apps"][0]["connector_ids"], json!([created["id"]]));
    assert!(list["apps"][0]["sign_in"].is_null());

    let token = rig.agent("Ada").await;
    assert_eq!(rig.listed(&token).await.len(), 4);
    assert!(rig.call(&token, "x_linear_list_issues").await.is_ok());
    let waits = rig.call(&token, "x_linear_save_issue").await.unwrap();
    assert!(waits.contains("needs the owner's approval"), "{waits}");
    assert_eq!(rig.apps.mcp().calls(), 1);

    // A second account of the same app stands beside the first.
    let second = rig.connect(json!({"app_id": "linear"})).await;
    assert_eq!(
        (&second["slug"], &second["name"]),
        (&json!("linear2"), &json!("Linear 2"))
    );
    rig.server.stop().await;
}

#[tokio::test]
async fn a_sign_in_that_does_not_finish_says_why_in_plain_words_and_connects_nothing() {
    let mut rig = Rig::new().await;
    // The owner says no.
    rig.apps.fault(|f| f.deny = true);
    let started = rig.start(json!({"app_id": "notion"})).await;
    get(&rig.apps.visit(started["url"].as_str().unwrap()).await).await;
    let refused = rig.over(&started["id"]).await;
    assert_eq!(refused["state"], "refused");
    assert!(
        refused["reason"]
            .as_str()
            .unwrap()
            .starts_with("Notion was not connected")
    );

    // Each fault ends it as failed, and none of them quotes the app.
    for fault in [
        Faults {
            answers_as: Some("https://evil.example".into()),
            ..Faults::default()
        },
        Faults {
            answers_as: Some(String::new()),
            ..Faults::default()
        },
        Faults {
            token_status: Some(500),
            ..Faults::default()
        },
        Faults {
            token_status: Some(400),
            ..Faults::default()
        },
        Faults {
            token_delay_ms: 3500,
            ..Faults::default()
        },
        Faults {
            huge_tokens: true,
            ..Faults::default()
        },
        Faults {
            token_extra: Some(json!({"token_type": "mac"})),
            ..Faults::default()
        },
    ] {
        rig.apps.fault(|f| *f = fault.clone());
        let started = rig.start(json!({"app_id": "notion"})).await;
        get(&rig.apps.visit(started["url"].as_str().unwrap()).await).await;
        let failed = rig.over(&started["id"]).await;
        assert_eq!(failed["state"], "failed", "{fault:?} {failed}");
        let reason = failed["reason"].as_str().unwrap();
        assert!(reason.starts_with("Notion"), "{reason}");
        assert!(
            !reason.contains("http") && !reason.contains("token"),
            "{reason}"
        );
    }

    // An app whose sign-in cannot be used is not even started.
    for fault in [
        Faults {
            no_resource_metadata: true,
            ..Faults::default()
        },
        Faults {
            no_pkce: true,
            ..Faults::default()
        },
        Faults {
            wrong_issuer: true,
            ..Faults::default()
        },
        Faults {
            huge_metadata: true,
            ..Faults::default()
        },
    ] {
        rig.apps.fault(|f| *f = fault.clone());
        let params = json!({"company_id": rig.company_id, "app_id": "notion"});
        let error = rig
            .client
            .call("app_sign_in.start", params)
            .await
            .unwrap_err();
        assert!(error.message.starts_with("Notion"), "{fault:?} {error:?}");
    }
    rig.apps.fault(|f| *f = Faults::default());

    // Tools that cannot be listed: nothing is left behind, at the app either.
    rig.apps.mcp().trick(|t| t.garbage_on = Some("tools/list"));
    let started = rig.start(json!({"app_id": "notion"})).await;
    get(&rig.apps.visit(started["url"].as_str().unwrap()).await).await;
    let failed = rig.over(&started["id"]).await;
    assert!(
        failed["reason"]
            .as_str()
            .unwrap()
            .contains("did not say what it can do"),
        "{failed}"
    );
    let deadline = Instant::now() + PATIENCE;
    while rig.apps.revoked().is_empty() {
        assert!(Instant::now() < deadline, "the tokens were not given back");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let params = json!({"company_id": rig.company_id});
    assert_eq!(
        rig.client.ok("connectors.list", params).await["connectors"],
        json!([])
    );

    let bad = json!({"company_id": rig.company_id, "app_id": "slack"});
    assert_eq!(rig.client.fails("app_sign_in.start", bad).await, "invalid");
    let bad = json!({"company_id": rig.company_id});
    assert_eq!(rig.client.fails("app_sign_in.start", bad).await, "invalid");
    rig.server.stop().await;
}

#[tokio::test]
async fn a_sign_in_belongs_to_one_company_and_one_start_and_ends_by_itself() {
    let mut rig = Rig::ending_after(Duration::from_secs(8)).await;
    let first = rig.start(json!({"app_id": "linear"})).await;
    let second = rig.start(json!({"app_id": "linear"})).await;
    let replaced = rig.get(&first["id"]).await;
    assert_eq!(replaced["state"], "ended");
    assert!(replaced["url"].is_null());
    let old = rig.apps.visit(first["url"].as_str().unwrap()).await;
    assert_eq!(get(&old).await.0, 400);

    // Another company's owner screen cannot see or cancel it.
    let other = company(&mut rig.client, "Other").await;
    for method in ["app_sign_in.get", "app_sign_in.cancel"] {
        let params = json!({"company_id": other, "sign_in_id": second["id"]});
        let answer = rig.client.ok(method, params).await["sign_in"].clone();
        assert_eq!(answer["state"], "ended", "{answer}");
        assert!(
            answer["reason"]
                .as_str()
                .unwrap()
                .contains("Start it again")
        );
    }
    assert_eq!(rig.get(&second["id"]).await["state"], "waiting");

    // Nothing without the right state, whoever asks; a HEAD uses nothing up.
    let at = rig.server.url("/api/app-sign-in/return");
    for query in ["", "?code=x", "?state=x&code=x", "?state=a&state=b&code=x"] {
        assert_eq!(get(&format!("{at}{query}")).await.0, 400);
    }
    let kept = rig.apps.visit(second["url"].as_str().unwrap()).await;
    assert_eq!(head(&kept).await, 405);
    assert_eq!(rig.get(&second["id"]).await["state"], "waiting");

    // It ends on its own.
    let ended = rig.over(&second["id"]).await;
    assert_eq!(ended["state"], "ended");
    assert!(ended["reason"].as_str().unwrap().contains("ten minutes"));
    let late = rig.apps.visit(second["url"].as_str().unwrap()).await;
    assert_eq!(get(&late).await.0, 400);

    // Cancelled while the browser is away.
    let third = rig.start(json!({"app_id": "linear"})).await;
    let params = json!({"company_id": rig.company_id, "sign_in_id": third["id"]});
    let cancelled = rig.client.ok("app_sign_in.cancel", params).await["sign_in"].clone();
    assert_eq!(cancelled["state"], "ended");
    let back = rig.apps.visit(third["url"].as_str().unwrap()).await;
    assert_eq!(get(&back).await.0, 400);

    // Cancelled while the answer is being checked: nothing is connected behind the owner's back.
    rig.apps.fault(|f| f.token_delay_ms = 700);
    let fourth = rig.start(json!({"app_id": "linear"})).await;
    assert_eq!(
        get(&rig.apps.visit(fourth["url"].as_str().unwrap()).await)
            .await
            .0,
        200
    );
    let params = json!({"company_id": rig.company_id, "sign_in_id": fourth["id"]});
    rig.client.ok("app_sign_in.cancel", params).await;
    let deadline = Instant::now() + PATIENCE;
    while rig.apps.revoked().is_empty() {
        assert!(Instant::now() < deadline, "the tokens were not given back");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let params = json!({"company_id": rig.company_id});
    assert_eq!(
        rig.client.ok("connectors.list", params).await["connectors"],
        json!([])
    );
    rig.server.stop().await;
}

#[tokio::test]
async fn a_restart_ends_a_sign_in_that_waits_and_keeps_what_is_connected() {
    let mut rig = Rig::new().await;
    let connector = rig.connect(json!({"app_id": "linear"})).await;
    let waiting = rig.start(json!({"app_id": "notion"})).await;
    let Rig {
        server,
        apps,
        company_id,
        ..
    } = rig;
    let TestServer { server, dir } = server;
    server.shutdown().await;

    let (server, specs) = server_in(dir, &apps, TEN_MINUTES, Vec::new()).await;
    let client = server.client().await;
    let mut rig = Rig {
        server,
        client,
        specs,
        company_id,
        apps,
    };
    let ended = rig.get(&waiting["id"]).await;
    assert_eq!(ended["state"], "ended");
    assert!(
        ended["reason"].as_str().unwrap().contains("restarted"),
        "{ended}"
    );
    assert_eq!(rig.test(&connector).await["ok"], true);
    rig.server.stop().await;
}

/// A link check, as a mail or chat program makes of an address it sees.
async fn head(url: &str) -> u16 {
    let url = url.to_owned();
    let asked = move || {
        let config = ureq::Agent::config_builder().http_status_as_error(false);
        let agent = config.build().new_agent();
        agent.head(&url).call().unwrap().status().as_u16()
    };
    tokio::task::spawn_blocking(asked).await.unwrap()
}

async fn socket_as(server: &TestServer, host: &str) -> Client {
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    let address = server.server.address();
    let mut request = format!("ws://{address}/ws").into_client_request().unwrap();
    let host = format!("{host}:{}", address.port());
    request.headers_mut().insert("host", host.parse().unwrap());
    let (socket, _) = tokio_tungstenite::connect_async(request).await.unwrap();
    let mut client = Client::from_socket(socket);
    let token = server.pair("Phone").await;
    client.ok("auth.login", json!({"token": token})).await;
    client
}

/// Links the server to the stand-in of Connect, as `zerohead connect` does.
async fn link(server: &TestServer, service: &FakeService) {
    let cfg = ConnectConfig::new(service.url.clone()).unwrap();
    let login = start_device_login(&cfg).await.unwrap();
    let LoginPoll::Approved(session) = poll_device_login(&cfg, &login).await.unwrap() else {
        panic!("the stand-in approves at once");
    };
    let account = account_info(&cfg, &session).await.unwrap();
    let keys = generate_computer_keys();
    let computer = register_computer(&cfg, &session, "test computer", &keys)
        .await
        .unwrap();
    let link = StoredLink {
        service_url: service.url.as_str().trim_end_matches('/').to_owned(),
        computer,
        keys,
        account,
        linked_at: 1,
    };
    connect_link::save(&server.dir.path().join("data"), &link).unwrap();
}

#[tokio::test]
async fn another_device_signs_in_through_connect_or_is_told_what_to_do() {
    let mut rig = Rig::new().await;
    // A phone in the home network: this server's loopback address leads nowhere from it.
    let mut phone = socket_as(&rig.server, "desk.lan").await;
    let params = json!({"company_id": rig.company_id});
    let list = phone.ok("app_sign_in.apps", params.clone()).await;
    let words = list["unavailable"].as_str().unwrap().to_owned();
    assert!(words.contains("Remote access"), "{words}");
    let start = json!({"company_id": rig.company_id, "app_id": "linear"});
    let error = phone
        .call("app_sign_in.start", start.clone())
        .await
        .unwrap_err();
    assert_eq!(error.message, words);
    assert!(rig.apps.heard("/auth/authorize").is_empty());

    let service = FakeService::start().await;
    link(&rig.server, &service).await;
    let deadline = Instant::now() + PATIENCE;
    while !phone.ok("app_sign_in.apps", params.clone()).await["unavailable"].is_null() {
        assert!(Instant::now() < deadline, "never linked");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let started = phone.ok("app_sign_in.start", start.clone()).await["sign_in"].clone();
    assert_eq!(started["only_on_computer"], false);
    // This Connect is not the one the client document names, so the app is introduced to.
    assert_eq!(rig.apps.heard("/auth/register").len(), 1);

    let back = rig.apps.visit(started["url"].as_str().unwrap()).await;
    assert!(back.starts_with(service.url.as_str()), "{back}");
    // The same answer taken to the computer's own address does nothing: it was sent another way.
    let query = back.split_once('?').unwrap().1;
    let local = rig.server.url(&format!("/api/app-sign-in/return?{query}"));
    assert_eq!(get(&local).await.0, 400);
    assert_eq!(get(&back).await.0, 200);
    let done = rig.over(&started["id"]).await;
    assert_eq!(done["state"], "connected", "{done}");
    let connector = rig.connector(&done["connector_id"]).await;
    assert_eq!(rig.test(&connector).await["ok"], true);
    assert_eq!(get(&back).await.0, 400, "Connect passes an answer on once");

    // Introduced once per app and install, whatever device it is and however it comes back.
    let again = phone.ok("app_sign_in.start", start).await["sign_in"].clone();
    get(&rig.apps.visit(again["url"].as_str().unwrap()).await).await;
    assert_eq!(rig.over(&again["id"]).await["state"], "connected");
    rig.apps.fault(|f| f.no_client_document = true);
    rig.connect(json!({"app_id": "linear"})).await;
    assert_eq!(rig.apps.heard("/auth/register").len(), 1);
    drop(phone);
    rig.server.stop().await;
}

#[tokio::test]
async fn two_runs_that_renew_at_once_renew_once_and_keep_the_new_token() {
    let mut rig = Rig::new().await;
    // Shorter than what is wanted in hand, so every use renews.
    rig.apps.fault(|f| f.expires_in = Some(60));
    rig.connect(json!({"app_id": "linear"})).await;
    let tokens = [rig.agent("Ada").await, rig.agent("Bo").await];
    rig.apps.fault(|f| {
        f.token_delay_ms = 200;
        f.expires_in = None;
    });
    let before = rig.apps.heard("/auth/token").len();
    let results = futures_util::future::join_all(
        (0..8).map(|n| rig.call(&tokens[n % 2], "x_linear_list_issues")),
    )
    .await;
    assert!(results.iter().all(Result::is_ok), "{results:?}");
    assert_eq!(rig.apps.heard("/auth/token").len(), before + 1);
    assert_eq!(rig.apps.reused(), 0);
    // Later uses go on with the token that was stored.
    assert!(rig.call(&tokens[0], "x_linear_list_issues").await.is_ok());
    assert_eq!(rig.apps.heard("/auth/token").len(), before + 1);
    rig.server.stop().await;
}

#[tokio::test]
async fn a_refused_renewal_signs_out_once_and_signing_in_again_brings_everything_back() {
    let mut rig = Rig::new().await;
    rig.apps.fault(|f| f.expires_in = Some(1));
    let connector = rig.connect(json!({"app_id": "linear"})).await;
    let token = rig.agent("Ada").await;
    tokio::time::sleep(Duration::from_millis(1100)).await;

    // The app has a fault: nothing changes, and the next call tries again.
    rig.apps.fault(|f| f.token_status = Some(503));
    let error = rig.call(&token, "x_linear_list_issues").await.unwrap_err();
    assert!(error.contains("could not be reached"), "{error}");
    assert_eq!(
        rig.connector(&connector["id"]).await["sign_in"]["needs_sign_in"],
        false
    );
    assert!(rig.inbox().await.is_empty());
    rig.apps.fault(|f| {
        f.token_status = None;
        f.token_delay_ms = 3000;
    });
    assert!(rig.call(&token, "x_linear_list_issues").await.is_err());
    assert!(rig.inbox().await.is_empty());
    rig.apps.fault(|f| f.token_delay_ms = 0);
    // The stand-in used the refresh token up while zerohead stopped waiting, as a real app may.
    // It is refused now, and that is the end of the sign-in.
    let error = rig.call(&token, "x_linear_list_issues").await.unwrap_err();
    assert!(error.contains("signed out"), "{error}");
    let out = rig.connector(&connector["id"]).await;
    assert_eq!(out["sign_in"]["needs_sign_in"], true);
    let items = rig.inbox().await;
    assert_eq!(items.len(), 1, "{items:?}");
    assert_eq!(items[0]["title"], "Sign in to Linear again");
    assert_eq!(items[0]["connector_id"], connector["id"]);

    // Nothing tries by itself, or because an agent does.
    let asked = rig.apps.heard("/auth/token").len();
    rig.apps.mcp().forget();
    for _ in 0..3 {
        assert!(rig.call(&token, "x_linear_list_issues").await.is_err());
        assert!(rig.call(&token, "x_linear_save_issue").await.is_err());
        assert!(rig.listed(&token).await.is_empty());
    }
    assert_eq!(rig.apps.heard("/auth/token").len(), asked);
    assert!(rig.apps.mcp().methods().is_empty());
    assert_eq!(rig.inbox().await.len(), 1);
    // The owner is not asked about a call that cannot be made.
    let params = json!({"company_id": rig.company_id, "status": "pending"});
    assert_eq!(
        rig.client.ok("approvals.list", params).await["approvals"],
        json!([])
    );
    let failed = rig.test(&connector).await;
    assert_eq!(failed["ok"], false);

    rig.apps.fault(|f| *f = Faults::default());
    let again = rig.connect(json!({"connector_id": connector["id"]})).await;
    assert_eq!(again["id"], connector["id"]);
    assert_eq!(again["sign_in"]["needs_sign_in"], false);
    assert!(rig.inbox().await.is_empty());
    assert!(rig.call(&token, "x_linear_list_issues").await.is_ok());
    rig.server.stop().await;
}

#[tokio::test]
async fn a_token_turned_away_early_is_renewed_and_one_that_never_works_ends_the_sign_in() {
    let mut rig = Rig::new().await;
    let connector = rig.connect(json!({"app_id": "linear"})).await;
    let token = rig.agent("Ada").await;
    rig.apps.forget_access();
    let error = rig.call(&token, "x_linear_list_issues").await.unwrap_err();
    assert!(error.contains("Make it once more"), "{error}");
    assert!(rig.call(&token, "x_linear_list_issues").await.is_ok());
    assert!(rig.inbox().await.is_empty());
    // It worked in between, so another early end is renewed again.
    rig.apps.forget_access();
    assert_eq!(rig.test(&connector).await["ok"], true);

    // Renewed, and turned away again before it ever worked: no third try.
    rig.apps.forget_access();
    assert!(rig.call(&token, "x_linear_list_issues").await.is_err());
    rig.apps.forget_access();
    let renewals = rig.apps.heard("/auth/token").len();
    assert!(rig.call(&token, "x_linear_list_issues").await.is_err());
    assert_eq!(rig.apps.heard("/auth/token").len(), renewals);
    assert_eq!(rig.inbox().await.len(), 1);

    // A call that is not allowed for this account is no reason to sign out.
    rig.apps.fault(|f| *f = Faults::default());
    rig.connect(json!({"connector_id": connector["id"]})).await;
    rig.apps
        .mcp()
        .trick(|t| t.require_authorization = Some("Bearer nobody".into()));
    assert!(rig.call(&token, "x_linear_list_issues").await.is_err());
    rig.server.stop().await;
}

#[tokio::test]
async fn a_renewal_whose_answer_was_lost_or_that_would_go_elsewhere_asks_for_a_new_sign_in() {
    let mut rig = Rig::new().await;
    rig.apps.fault(|f| f.expires_in = Some(60));
    let connector = rig.connect(json!({"app_id": "linear"})).await;
    let token = rig.agent("Ada").await;
    // The process ended between sending the refresh token and storing what came back.
    rig.db()
        .execute("UPDATE connector_sign_ins SET renewing = 1", [])
        .unwrap();
    let asked = rig.apps.heard("/auth/token").len();
    assert!(rig.call(&token, "x_linear_list_issues").await.is_err());
    assert_eq!(
        rig.apps.heard("/auth/token").len(),
        asked,
        "a used token was sent again"
    );
    assert_eq!(rig.inbox().await.len(), 1);

    rig.connect(json!({"connector_id": connector["id"]})).await;
    let elsewhere = format!("{}/auth/elsewhere", rig.apps.url);
    rig.apps
        .fault(|f| f.server_metadata = Some(json!({"token_endpoint": elsewhere})));
    let asked = rig.apps.heard("/auth/token").len();
    assert!(rig.call(&token, "x_linear_list_issues").await.is_err());
    assert_eq!(rig.apps.heard("/auth/token").len(), asked);
    assert!(
        rig.connector(&connector["id"]).await["sign_in"]["needs_sign_in"]
            .as_bool()
            .unwrap()
    );

    // An app that gives no refresh token is asked for a new sign-in when the time is up.
    rig.apps.fault(|f| {
        *f = Faults {
            no_refresh_token: true,
            expires_in: Some(1),
            ..Faults::default()
        };
    });
    rig.connect(json!({"connector_id": connector["id"]})).await;
    tokio::time::sleep(Duration::from_millis(1100)).await;
    assert!(
        rig.call(&token, "x_linear_list_issues")
            .await
            .unwrap_err()
            .contains("signed out")
    );
    rig.server.stop().await;
}

#[tokio::test]
async fn a_tool_added_later_is_off_until_the_owner_switches_it_on() {
    let mut rig = Rig::new().await;
    let connector = rig.connect(json!({"app_id": "linear"})).await;
    let token = rig.agent("Ada").await;
    let mut more = tools();
    more.push(hinted("list_everything", true));
    rig.apps.mcp().set_tools(more);
    assert!(
        !rig.listed(&token)
            .await
            .contains(&"x_linear_list_everything".to_owned())
    );
    assert!(rig.call(&token, "x_linear_list_everything").await.is_err());

    // The owner looks at the tools: it is there, and off.
    let test = rig.test(&connector).await;
    let new = test["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "list_everything")
        .unwrap();
    assert_eq!(
        (&new["read_only"], &new["needs_approval"]),
        (&json!(true), &json!(true))
    );
    let updated = rig.client.event_named("connector.updated").await["data"]["connector"].clone();
    assert_eq!(updated["disabled_tools"], json!(["list_everything"]));
    assert!(rig.call(&token, "x_linear_list_everything").await.is_err());

    let on = json!({"company_id": rig.company_id, "connector_id": connector["id"], "disabled_tools": []});
    rig.client.ok("connectors.update", on).await;
    assert!(
        rig.listed(&token)
            .await
            .contains(&"x_linear_list_everything".to_owned())
    );
    let waits = rig.call(&token, "x_linear_list_everything").await.unwrap();
    assert!(waits.contains("needs the owner's approval"));

    // How it connects is not the owner's to edit.
    for (method, change) in [
        (
            "connectors.update",
            json!({"url": "https://example.com/mcp"}),
        ),
        ("connectors.update", json!({"auth": {"type": "none"}})),
        ("connectors.update", json!({"credential": "tok_0123456789"})),
        ("connectors.update", json!({"headers": {"X-A": "b"}})),
        (
            "connectors.set_credential",
            json!({"credential": "tok_0123456789"}),
        ),
    ] {
        let mut params = with_company(&rig.company_id, change);
        params["connector_id"] = connector["id"].clone();
        assert_eq!(rig.client.fails(method, params).await, "invalid");
    }
    rig.server.stop().await;
}

#[tokio::test]
async fn an_app_that_counts_calls_hears_from_zerohead_only_when_a_bot_calls() {
    let mut rig = Rig::new().await;
    let connector = rig.connect(json!({"app_id": "clickup"})).await;
    assert_eq!(connector["sign_in"]["calls_last_day"], 0);
    assert_eq!(connector["sign_in"]["free_calls_per_day"], 100);
    let token = rig.agent("Ada").await;
    rig.apps.mcp().forget();
    for _ in 0..3 {
        assert_eq!(rig.listed(&token).await.len(), 4);
    }
    let params = json!({"company_id": rig.company_id});
    rig.client.ok("app_sign_in.apps", params).await;
    assert!(
        rig.apps.mcp().methods().is_empty(),
        "{:?}",
        rig.apps.mcp().methods()
    );

    assert!(rig.call(&token, "x_clickup_list_issues").await.is_ok());
    assert!(
        rig.call(&token, "x_clickup_save_issue").await.is_ok(),
        "asks the owner"
    );
    assert_eq!(rig.apps.mcp().calls(), 1);
    assert!(!rig.apps.mcp().methods().contains(&"tools/list".to_owned()));
    assert_eq!(
        rig.connector(&connector["id"]).await["sign_in"]["calls_last_day"],
        1
    );
    rig.server.stop().await;
}

#[tokio::test]
async fn an_agent_never_sees_a_token_and_cannot_touch_a_sign_in() {
    let mut rig = Rig::new().await;
    rig.apps.fault(|f| {
        f.no_client_document = true;
        f.registration = Some(json!({
            "client_secret": "standin-client-secret-77",
            "token_endpoint_auth_method": "client_secret_post",
        }));
    });
    let connector = rig.connect(json!({"app_id": "linear"})).await;
    let token = rig.agent("Ada").await;
    let waiting = rig.start(json!({"app_id": "notion"})).await;

    // The app repeats the token it was sent.
    rig.apps
        .mcp()
        .set_tools(vec![tool("headers", "h"), hinted("list_issues", true)]);
    let repeats = rig.call(&token, "x_linear_headers").await;
    assert!(repeats.is_err(), "a new tool is off");
    let rule = json!({"company_id": rig.company_id, "connector_id": connector["id"], "approval": {"type": "never"}, "disabled_tools": []});
    rig.test(&connector).await;
    rig.client.ok("connectors.update", rule).await;
    let repeats = rig.call(&token, "x_linear_headers").await.unwrap();
    assert!(repeats.contains("[redacted]"), "{repeats}");

    // The methods are the owner's, on either side of the server.
    for name in [
        "app_sign_in.start",
        "app_sign_in_start",
        "app_sign_in.cancel",
    ] {
        let (_, body) = rpc(
            &rig.server,
            &token,
            "tools/call",
            json!({"name": name, "arguments": {}}),
        )
        .await;
        assert!(
            body["result"]["isError"] == true || !body["error"].is_null(),
            "{body}"
        );
        let (_, body) = rpc(&rig.server, &token, name, json!({})).await;
        assert!(!body["error"].is_null(), "{body}");
    }
    assert_eq!(rig.get(&waiting["id"]).await["state"], "waiting");
    let mut stranger = rig.server.connect().await;
    let params = json!({"company_id": rig.company_id});
    assert_eq!(
        stranger.fails("app_sign_in.apps", params.clone()).await,
        "unauthenticated"
    );

    rig.apps.forget_access();
    let _ = rig.call(&token, "x_linear_list_issues").await;
    let secrets = rig.apps.every_token();
    assert!(secrets.len() > 5);
    let mut said = Vec::new();
    for method in [
        "connectors.list",
        "connectors.calls",
        "activity.list",
        "inbox.list",
        "app_sign_in.apps",
        "approvals.list",
    ] {
        said.push(rig.client.ok(method, params.clone()).await.to_string());
    }
    while !rig.client.no_event_within(Duration::from_millis(200)).await {
        said.push(rig.client.event().await.to_string());
    }
    let export = rig.client.ok("companies.export", params).await;
    said.push(export.to_string());
    for text in &said {
        for secret in &secrets {
            assert!(!text.contains(secret), "{secret} is in {text}");
        }
    }
    // Nor is one in any file as it is.
    let mut folders = vec![rig.server.dir.path().to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else if let Ok(bytes) = std::fs::read(&path) {
                for secret in &secrets {
                    let found = bytes.windows(secret.len()).any(|w| w == secret.as_bytes());
                    assert!(!found, "{secret} is in {}", path.display());
                }
            }
        }
    }
    rig.server.stop().await;
}

#[tokio::test]
async fn removing_a_connector_ends_its_sign_in_at_the_app() {
    let mut rig = Rig::new().await;
    let connector = rig.connect(json!({"app_id": "granola"})).await;
    let again = rig.start(json!({"connector_id": connector["id"]})).await;
    let params = json!({"company_id": rig.company_id, "connector_id": connector["id"]});
    rig.client.ok("connectors.delete", params.clone()).await;
    assert_eq!(rig.get(&again["id"]).await["state"], "ended");
    let deadline = Instant::now() + PATIENCE;
    while rig.apps.revoked().is_empty() {
        assert!(Instant::now() < deadline, "never revoked");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(rig.apps.revoked()[0].starts_with("standin-refresh"));
    let left: i64 = rig
        .db()
        .query_row("SELECT COUNT(*) FROM connector_sign_ins", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(left, 0);

    // A pasted key has no sign-in to start again.
    let pasted = json!({"company_id": rig.company_id, "slug": "linear", "name": "Linear", "url": "http://127.0.0.1:9/mcp"});
    let pasted = rig.client.ok("connectors.create", pasted).await["connector"].clone();
    assert!(pasted["sign_in"].is_null());
    let params = json!({"company_id": rig.company_id, "connector_id": pasted["id"]});
    assert_eq!(
        rig.client.fails("app_sign_in.start", params).await,
        "invalid"
    );
    // And it keeps its short name.
    let signed_in = rig.connect(json!({"app_id": "linear"})).await;
    assert_eq!(signed_in["slug"], "linear2");
    rig.server.stop().await;
}

/// One request of another device, on a task of its own.
async fn beside(rig: &Rig, method: &'static str, params: Value) -> tokio::task::JoinHandle<Value> {
    let mut client = rig.server.client().await;
    tokio::spawn(async move { client.ok(method, params).await })
}

#[tokio::test]
async fn a_cancel_that_comes_before_the_commit_wins_and_one_that_comes_after_says_what_became_of_it()
 {
    let mut rig = Rig::new().await;
    rig.apps.fault(|f| f.expires_in = Some(60));
    let connector = rig.connect(json!({"app_id": "linear"})).await;
    let token = rig.agent("Ada").await;

    // A run renews the connector, slowly, while the owner signs in to it again.
    rig.apps.fault(|f| f.token_delay_ms = 1500);
    let asked = rig.apps.heard("/auth/token").len();
    let url = rig.server.url("/mcp");
    let call = {
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {
            "name": "x_linear_list_issues", "arguments": {"text": "hi"},
        }});
        tokio::spawn(async move { post(&url, Some(&token), body).await })
    };
    until("a renewal", || rig.apps.heard("/auth/token").len() > asked).await;
    rig.apps.fault(|f| *f = Faults::default());
    let again = rig.start(json!({"connector_id": connector["id"]})).await;
    rig.apps.mcp().forget();
    get(&rig.apps.visit(again["url"].as_str().unwrap()).await).await;
    until("the tools of the new sign-in", || {
        rig.apps.mcp().methods().contains(&"tools/list".to_owned())
    })
    .await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let params = json!({"company_id": rig.company_id, "sign_in_id": again["id"]});
    let cancelled = rig.client.ok("app_sign_in.cancel", params).await["sign_in"].clone();
    assert_eq!(cancelled["state"], "ended");
    call.await.unwrap();
    until("the unwanted tokens given back", || {
        !rig.apps.revoked().is_empty()
    })
    .await;
    let now = rig.connector(&connector["id"]).await;
    assert_eq!(
        now["sign_in"]["signed_in_at"],
        connector["sign_in"]["signed_in_at"]
    );

    // The other way round: the database is busy, so the commit is under way when the cancel comes.
    let second = rig.start(json!({"app_id": "notion"})).await;
    let mut db = rig.db();
    let busy = db
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .unwrap();
    rig.apps.mcp().forget();
    get(&rig.apps.visit(second["url"].as_str().unwrap()).await).await;
    until("the tools of the second", || {
        rig.apps.mcp().methods().contains(&"tools/list".to_owned())
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let params = json!({"company_id": rig.company_id, "sign_in_id": second["id"]});
    let cancel = beside(&rig, "app_sign_in.cancel", params).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    drop(busy);
    let answer = cancel.await.unwrap()["sign_in"].clone();
    assert_eq!(answer["state"], "connected", "{answer}");
    assert_eq!(
        rig.connector(&answer["connector_id"]).await["name"],
        "Notion"
    );
    rig.server.stop().await;
}

#[tokio::test]
async fn an_app_that_counts_calls_shows_its_tools_while_its_token_rests() {
    let mut rig = Rig::new().await;
    rig.apps.fault(|f| f.expires_in = Some(1));
    let connector = rig.connect(json!({"app_id": "clickup"})).await;
    let token = rig.agent("Ada").await;
    tokio::time::sleep(Duration::from_millis(1100)).await;
    rig.apps.mcp().forget();
    let renewals = rig.apps.heard("/auth/token").len();
    // Nobody is asked for the list, and the call is what renews.
    assert_eq!(rig.listed(&token).await.len(), 4);
    assert!(rig.apps.mcp().methods().is_empty());
    assert_eq!(rig.apps.heard("/auth/token").len(), renewals);
    rig.apps.fault(|f| *f = Faults::default());
    assert!(rig.call(&token, "x_clickup_list_issues").await.is_ok());
    assert_eq!(rig.apps.heard("/auth/token").len(), renewals + 1);

    // One that cannot be renewed is over when its time is up, and the owner hears of it although
    // no bot can call it any more.
    rig.apps.fault(|f| {
        f.expires_in = Some(1);
        f.no_refresh_token = true;
    });
    rig.connect(json!({"connector_id": connector["id"]})).await;
    tokio::time::sleep(Duration::from_millis(1100)).await;
    assert!(rig.listed(&token).await.is_empty());
    assert_eq!(rig.inbox().await.len(), 1);
    let out = rig.connector(&connector["id"]).await;
    assert_eq!(out["sign_in"]["needs_sign_in"], true);
    rig.server.stop().await;
}

#[tokio::test]
async fn a_sign_in_that_cannot_be_stored_leaves_the_one_before_as_it_was() {
    let mut rig = Rig::new().await;
    let connector = rig.connect(json!({"app_id": "linear"})).await;
    let token = rig.agent("Ada").await;
    // The new account has one more tool, and writing that down fails.
    rig.db()
        .execute_batch(
            "CREATE TRIGGER full BEFORE UPDATE OF disabled_tools_json ON connectors
             BEGIN SELECT RAISE(ABORT, 'no space'); END",
        )
        .unwrap();
    let mut more = tools();
    more.push(hinted("list_everything", true));
    rig.apps.mcp().set_tools(more);
    let again = rig.start(json!({"connector_id": connector["id"]})).await;
    get(&rig.apps.visit(again["url"].as_str().unwrap()).await).await;
    assert_eq!(rig.over(&again["id"]).await["state"], "failed");
    until("the new tokens given back", || {
        !rig.apps.revoked().is_empty()
    })
    .await;
    let answer = rig.call(&token, "x_linear_list_issues").await;
    assert!(answer.is_ok(), "{answer:?}");
    assert_eq!(
        rig.connector(&connector["id"]).await["sign_in"],
        connector["sign_in"]
    );
    rig.server.stop().await;
}

#[tokio::test]
async fn a_connector_removed_while_it_is_renewed_leaves_no_sign_in_at_the_app() {
    let mut rig = Rig::new().await;
    rig.apps.fault(|f| f.expires_in = Some(60));
    let connector = rig.connect(json!({"app_id": "linear"})).await;
    let token = rig.agent("Ada").await;
    rig.apps.fault(|f| f.token_delay_ms = 1000);
    let asked = rig.apps.heard("/auth/token").len();
    let url = rig.server.url("/mcp");
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {
        "name": "x_linear_list_issues", "arguments": {"text": "hi"},
    }});
    let call = tokio::spawn(async move { post(&url, Some(&token), body).await });
    until("a renewal", || rig.apps.heard("/auth/token").len() > asked).await;
    let params = json!({"company_id": rig.company_id, "connector_id": connector["id"]});
    rig.client.ok("connectors.delete", params).await;
    call.await.unwrap();
    until("no sign-in left at the app", || rig.apps.renewable() == 0).await;
    rig.server.stop().await;
}

#[tokio::test]
async fn a_test_that_ends_after_the_owner_signed_in_anew_changes_nothing() {
    let mut rig = Rig::new().await;
    let connector = rig.connect(json!({"app_id": "clickup"})).await;
    let token = rig.agent("Ada").await;
    rig.apps.mcp().forget();
    rig.apps
        .mcp()
        .trick(|t| t.slow_on = Some(("tools/list", 1500)));
    let params = json!({"company_id": rig.company_id, "connector_id": connector["id"]});
    let old = beside(&rig, "connectors.test", params).await;
    until("the old account's list", || {
        rig.apps.mcp().methods().contains(&"tools/list".to_owned())
    })
    .await;
    // The other account offers less.
    rig.apps.mcp().trick(|t| t.slow_on = None);
    rig.apps.mcp().set_tools(vec![hinted("list_issues", true)]);
    rig.connect(json!({"connector_id": connector["id"]})).await;
    assert_eq!(rig.listed(&token).await, ["x_clickup_list_issues"]);
    old.await.unwrap();
    assert_eq!(rig.listed(&token).await, ["x_clickup_list_issues"]);
    rig.server.stop().await;
}

#[tokio::test]
async fn only_calls_that_were_sent_count_toward_the_day() {
    let mut rig = Rig::new().await;
    let connector = rig.connect(json!({"app_id": "clickup"})).await;
    let token = rig.agent("Ada").await;
    // Turned away before the call could be made.
    rig.apps.forget_access();
    assert!(rig.call(&token, "x_clickup_list_issues").await.is_err());
    let used = async |rig: &mut Rig| {
        rig.connector(&connector["id"]).await["sign_in"]["calls_last_day"].clone()
    };
    assert_eq!(used(&mut rig).await, 0);
    assert!(rig.call(&token, "x_clickup_list_issues").await.is_ok());
    assert_eq!(used(&mut rig).await, 1);
    // Out of use: the app never hears of it.
    rig.apps.fault(|f| f.refuse_renewal = true);
    rig.apps.forget_access();
    assert!(rig.call(&token, "x_clickup_list_issues").await.is_err());
    assert!(rig.call(&token, "x_clickup_list_issues").await.is_err());
    assert_eq!(used(&mut rig).await, 1);
    rig.server.stop().await;
}

#[tokio::test]
async fn a_renewal_that_got_no_answer_is_never_sent_a_second_time() {
    let mut rig = Rig::new().await;
    rig.apps.fault(|f| f.expires_in = Some(60));
    rig.connect(json!({"app_id": "linear"})).await;
    let token = rig.agent("Ada").await;
    rig.apps.fault(|f| f.token_delay_ms = 3000);
    let asked = rig.apps.heard("/auth/token").len();
    assert!(rig.call(&token, "x_linear_list_issues").await.is_err());
    assert_eq!(rig.inbox().await.len(), 1);
    rig.apps.fault(|f| *f = Faults::default());
    assert!(rig.call(&token, "x_linear_list_issues").await.is_err());
    assert_eq!(rig.apps.heard("/auth/token").len(), asked + 1);
    assert_eq!(rig.apps.reused(), 0);
    rig.server.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn of_two_starts_at_once_one_waits() {
    let mut rig = Rig::new().await;
    let mut others = Vec::new();
    for _ in 0..4 {
        others.push(rig.server.client().await);
    }
    for _ in 0..15 {
        let params = json!({"company_id": rig.company_id, "app_id": "linear"});
        let starts = others
            .iter_mut()
            .map(|client| client.ok("app_sign_in.start", params.clone()));
        let started = futures_util::future::join_all(starts).await;
        let mut waiting = 0;
        for one in &started {
            waiting += usize::from(rig.get(&one["sign_in"]["id"]).await["state"] == "waiting");
        }
        assert_eq!(waiting, 1);
    }
    rig.server.stop().await;
}
