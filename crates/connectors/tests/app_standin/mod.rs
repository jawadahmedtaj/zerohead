//! A stand-in for the apps zerohead signs in to, on loopback: for every app an MCP server at
//! `<address>/<app>/mcp`, and one sign-in for all of them at `<address>/auth`. It gives codes and
//! tokens it makes up while it runs, checks what a real one checks, and can go wrong in every
//! way a real one can. Needs the module `standin` beside it.

#![allow(dead_code)]

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::{Path, Query, RawQuery, State};
use axum::http::header::{AUTHORIZATION, LOCATION, WWW_AUTHENTICATE};
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

use super::standin::{Era, Standin};

/// The one client ID that is an address: zerohead's client document.
pub const DOCUMENT: &str = "https://connect.zerohead.app/app-sign-in/client.json";

/// What goes wrong. All off is an app that behaves.
#[derive(Debug, Clone, Default)]
pub struct Faults {
    /// The 401 does not say where the metadata is.
    pub silent_challenge: bool,
    pub no_resource_metadata: bool,
    pub no_server_metadata: bool,
    /// The metadata of the sign-in says it is another one.
    pub wrong_issuer: bool,
    /// The tokens would be for another server.
    pub wrong_resource: bool,
    pub no_pkce: bool,
    /// Fields that replace those of the sign-in's metadata.
    pub server_metadata: Option<Value>,
    pub huge_metadata: bool,
    /// It takes no client document, so a client has to introduce itself.
    pub no_client_document: bool,
    /// What the introduction is answered with besides the client ID.
    pub registration: Option<Value>,
    /// The owner says no.
    pub deny: bool,
    /// The answer names this sign-in, or none when it is empty.
    pub answers_as: Option<String>,
    /// The token endpoint answers with this status and a page that is not its own.
    pub token_status: Option<u16>,
    /// How long the token endpoint takes.
    pub token_delay_ms: u64,
    pub huge_tokens: bool,
    /// Refuse every renewal, as after the owner removed zerohead in the app.
    pub refuse_renewal: bool,
    pub no_refresh_token: bool,
    /// How long access tokens last. An hour when left out.
    pub expires_in: Option<i64>,
    /// Fields added to the token answer.
    pub token_extra: Option<Value>,
}

struct Code {
    challenge: String,
    client: String,
    return_url: String,
    resource: String,
}

#[derive(Default)]
struct Inner {
    faults: Faults,
    counter: u64,
    codes: HashMap<String, Code>,
    access: HashSet<String>,
    refresh: HashSet<String>,
    spent_refresh: HashSet<String>,
    clients: HashMap<String, Client>,
    revoked: Vec<String>,
    /// Every request to the sign-in: its path, and its form or query.
    heard: Vec<(String, HashMap<String, String>)>,
    /// Refresh tokens that came a second time.
    reused: u32,
}

#[derive(Clone)]
struct Client {
    secret: Option<String>,
    method: String,
    return_urls: Vec<String>,
}

struct Shared {
    url: String,
    mcp: Standin,
    inner: Mutex<Inner>,
}

pub struct AppStandin {
    /// To give to `Gateway::with_app_standin`.
    pub url: String,
    shared: Arc<Shared>,
    task: JoinHandle<()>,
}

impl Drop for AppStandin {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl AppStandin {
    pub async fn start(tools: Vec<Value>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let shared = Arc::new(Shared {
            url: url.clone(),
            mcp: Standin::start_with(Era::Legacy, tools).await,
            inner: Mutex::new(Inner::default()),
        });
        let app = Router::new()
            .route("/{app}/mcp", post(mcp))
            .route(
                "/.well-known/oauth-protected-resource/{app}/mcp",
                get(resource_metadata),
            )
            .route(
                "/.well-known/oauth-authorization-server/auth",
                get(server_metadata),
            )
            .route("/auth/authorize", get(authorize))
            .route("/auth/register", post(register))
            .route("/auth/token", post(token))
            .route("/auth/revoke", post(revoke))
            .with_state(shared.clone());
        let task = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        Self { url, shared, task }
    }

    fn inner(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.shared.inner.lock().unwrap()
    }

    pub fn fault(&self, change: impl FnOnce(&mut Faults)) {
        change(&mut self.inner().faults);
    }

    /// The MCP server behind every app.
    pub fn mcp(&self) -> &Standin {
        &self.shared.mcp
    }

    /// Ends every access token, as an app may do at any time.
    pub fn forget_access(&self) {
        self.inner().access.clear();
    }

    /// Ends every sign-in, as when the owner removes zerohead in the app's own settings.
    pub fn sign_out(&self) {
        let mut inner = self.inner();
        inner.access.clear();
        inner.refresh.clear();
    }

    /// Every token this stand-in ever gave, to look for where none may be.
    pub fn every_token(&self) -> Vec<String> {
        let inner = self.inner();
        let mut all: Vec<String> = (1..=inner.counter)
            .flat_map(|n| [access_token(n), refresh_token(n), code_text(n)])
            .collect();
        all.extend(inner.clients.values().filter_map(|c| c.secret.clone()));
        all
    }

    pub fn revoked(&self) -> Vec<String> {
        self.inner().revoked.clone()
    }

    /// How many sign-ins could still be renewed.
    pub fn renewable(&self) -> usize {
        self.inner().refresh.len()
    }

    pub fn reused(&self) -> u32 {
        self.inner().reused
    }

    /// The forms and queries that reached one path of the sign-in.
    pub fn heard(&self, path: &str) -> Vec<HashMap<String, String>> {
        self.inner()
            .heard
            .iter()
            .filter(|(at, _)| at == path)
            .map(|(_, fields)| fields.clone())
            .collect()
    }

    /// What the owner's browser does: opens the page, and is sent back. The address it is sent
    /// to, which the caller opens or takes apart.
    pub async fn visit(&self, page: &str) -> String {
        let query = page
            .strip_prefix(&format!("{}/auth/authorize?", self.url))
            .unwrap_or_else(|| panic!("not the page of the stand-in: {page}"));
        let answer = authorize(State(self.shared.clone()), RawQuery(Some(query.to_owned()))).await;
        assert_eq!(
            answer.status(),
            StatusCode::FOUND,
            "the page refused: {page}"
        );
        answer.headers()[LOCATION].to_str().unwrap().to_owned()
    }
}

fn access_token(n: u64) -> String {
    format!("standin-access-{n:06}-Zq8")
}

fn refresh_token(n: u64) -> String {
    format!("standin-refresh-{n:06}-Kw3")
}

fn code_text(n: u64) -> String {
    format!("standin-code-{n:06}+/=")
}

fn fields(text: &str) -> HashMap<String, String> {
    let uri: Uri = format!("/?{text}").parse().unwrap();
    Query::try_from_uri(&uri).unwrap().0
}

/// Text as it stands in a query.
fn encoded(text: &str) -> String {
    text.bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' => {
                char::from(byte).to_string()
            }
            other => format!("%{other:02X}"),
        })
        .collect()
}

async fn mcp(
    State(shared): State<Arc<Shared>>,
    Path(app): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let known = {
        let inner = shared.inner.lock().unwrap();
        headers
            .get(AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.strip_prefix("Bearer "))
            .is_some_and(|token| inner.access.contains(token))
    };
    if known {
        return shared.mcp.answer(headers, body).await;
    }
    let silent = shared.inner.lock().unwrap().faults.silent_challenge;
    let challenge = if silent {
        r#"Bearer realm="app""#.to_owned()
    } else {
        format!(
            r#"Bearer realm="app", resource_metadata="{}/.well-known/oauth-protected-resource/{app}/mcp", scope="read write""#,
            shared.url
        )
    };
    (
        StatusCode::UNAUTHORIZED,
        [(WWW_AUTHENTICATE, challenge)],
        Json(json!({"error": "invalid_token"})),
    )
        .into_response()
}

async fn resource_metadata(State(shared): State<Arc<Shared>>, Path(app): Path<String>) -> Response {
    let faults = shared.inner.lock().unwrap().faults.clone();
    if faults.no_resource_metadata {
        return StatusCode::NOT_FOUND.into_response();
    }
    let resource = if faults.wrong_resource {
        format!("{}/other/mcp", shared.url)
    } else {
        format!("{}/{app}/mcp", shared.url)
    };
    Json(json!({
        "resource": resource,
        "authorization_servers": [format!("{}/auth", shared.url)],
        "scopes_supported": ["read", "write"],
    }))
    .into_response()
}

async fn server_metadata(State(shared): State<Arc<Shared>>) -> Response {
    let faults = shared.inner.lock().unwrap().faults.clone();
    if faults.no_server_metadata {
        return StatusCode::NOT_FOUND.into_response();
    }
    let at = format!("{}/auth", shared.url);
    let mut metadata = json!({
        "issuer": if faults.wrong_issuer { format!("{at}/other") } else { at.clone() },
        "authorization_endpoint": format!("{at}/authorize?tenant=1"),
        "token_endpoint": format!("{at}/token"),
        "registration_endpoint": format!("{at}/register"),
        "revocation_endpoint": format!("{at}/revoke"),
        "response_types_supported": ["code"],
        "grant_types_supported": ["authorization_code", "refresh_token"],
        "token_endpoint_auth_methods_supported": ["none", "client_secret_basic", "client_secret_post"],
        "scopes_supported": ["read", "write", "offline_access"],
        "code_challenge_methods_supported": ["S256"],
        "authorization_response_iss_parameter_supported": true,
        "client_id_metadata_document_supported": !faults.no_client_document,
    });
    if faults.no_pkce {
        metadata["code_challenge_methods_supported"] = json!(["plain"]);
    }
    if faults.huge_metadata {
        metadata["filler"] = json!("x".repeat(200 * 1024));
    }
    if let Some(Value::Object(changes)) = faults.server_metadata {
        for (name, value) in changes {
            metadata[name] = value;
        }
    }
    Json(metadata).into_response()
}

async fn authorize(State(shared): State<Arc<Shared>>, RawQuery(query): RawQuery) -> Response {
    let asked = fields(&query.unwrap_or_default());
    let mut inner = shared.inner.lock().unwrap();
    inner.heard.push(("/auth/authorize".into(), asked.clone()));
    let get = |name: &str| asked.get(name).cloned().unwrap_or_default();
    let (client, back) = (get("client_id"), get("redirect_uri"));
    let known = if client == DOCUMENT {
        // The document names loopback addresses with any port, and Connect's own.
        let url: Uri = back.parse().unwrap();
        (matches!(url.host(), Some("127.0.0.1" | "localhost"))
            && url.path() == "/api/app-sign-in/return")
            || back == "https://connect.zerohead.app/app-sign-in/return"
    } else {
        inner
            .clients
            .get(&client)
            .is_some_and(|known| known.return_urls.contains(&back))
    };
    let right = get("response_type") == "code"
        && get("code_challenge_method") == "S256"
        && get("code_challenge").len() == 43
        && get("state").len() >= 32
        && get("tenant") == "1"
        && get("resource").starts_with(&shared.url)
        && get("scope") == "read write offline_access";
    if !known || !right {
        return (StatusCode::BAD_REQUEST, format!("refused: {asked:?}")).into_response();
    }
    let mut answer = Vec::new();
    if inner.faults.deny {
        answer.push(("error", "access_denied".to_owned()));
    } else {
        inner.counter += 1;
        let code = code_text(inner.counter);
        inner.codes.insert(
            code.clone(),
            Code {
                challenge: get("code_challenge"),
                client,
                return_url: back.clone(),
                resource: get("resource"),
            },
        );
        answer.push(("code", code));
    }
    answer.push(("state", get("state")));
    match inner.faults.answers_as.clone() {
        Some(other) if other.is_empty() => {}
        Some(other) => answer.push(("iss", other)),
        None => answer.push(("iss", format!("{}/auth", shared.url))),
    }
    let query: Vec<String> = answer
        .iter()
        .map(|(name, value)| format!("{name}={}", encoded(value)))
        .collect();
    let to = format!("{back}?{}", query.join("&"));
    (StatusCode::FOUND, [(LOCATION, to)]).into_response()
}

async fn register(State(shared): State<Arc<Shared>>, Json(asked): Json<Value>) -> Response {
    let mut inner = shared.inner.lock().unwrap();
    inner.heard.push(("/auth/register".into(), HashMap::new()));
    inner.counter += 1;
    let id = format!("client-{}", inner.counter);
    let mut answer = json!({
        "client_id": id,
        "client_name": asked["client_name"],
        "redirect_uris": asked["redirect_uris"],
        "token_endpoint_auth_method": "none",
    });
    if let Some(Value::Object(more)) = inner.faults.registration.clone() {
        for (name, value) in more {
            answer[name] = value;
        }
    }
    inner.clients.insert(
        id,
        Client {
            secret: answer["client_secret"].as_str().map(str::to_owned),
            method: answer["token_endpoint_auth_method"]
                .as_str()
                .unwrap()
                .to_owned(),
            return_urls: asked["redirect_uris"]
                .as_array()
                .unwrap()
                .iter()
                .map(|url| url.as_str().unwrap().to_owned())
                .collect(),
        },
    );
    (StatusCode::CREATED, Json(answer)).into_response()
}

/// Which client a form is from, when it proves it.
fn client_of(inner: &Inner, headers: &HeaderMap, form: &HashMap<String, String>) -> Option<String> {
    let basic = headers
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Basic "))
        .and_then(|text| String::from_utf8(STANDARD.decode(text).ok()?).ok())
        .and_then(|pair| {
            let (id, secret) = pair.split_once(':')?;
            Some((id.to_owned(), secret.to_owned()))
        });
    let (id, secret, how) = match basic {
        Some((id, secret)) => (id, Some(secret), "client_secret_basic"),
        None => {
            let secret = form.get("client_secret").cloned();
            let how = if secret.is_some() {
                "client_secret_post"
            } else {
                "none"
            };
            (form.get("client_id")?.clone(), secret, how)
        }
    };
    if id == DOCUMENT {
        return (how == "none").then_some(id);
    }
    let known = inner.clients.get(&id)?;
    (known.method == how && (how == "none" || known.secret == secret)).then_some(id)
}

async fn token(State(shared): State<Arc<Shared>>, headers: HeaderMap, body: Bytes) -> Response {
    let form = fields(std::str::from_utf8(&body).unwrap());
    let faults = {
        let mut inner = shared.inner.lock().unwrap();
        inner.heard.push(("/auth/token".into(), form.clone()));
        inner.faults.clone()
    };
    let delay = Duration::from_millis(faults.token_delay_ms);
    // Slow to answer, not to act: a code or a refresh token is used up even when nobody waits
    // for the answer any more, as at a real app.
    let answer = token_answer(&shared, &headers, &form, faults);
    if !delay.is_zero() {
        tokio::time::sleep(delay).await;
    }
    answer
}

fn token_answer(
    shared: &Shared,
    headers: &HeaderMap,
    form: &HashMap<String, String>,
    faults: Faults,
) -> Response {
    if let Some(status) = faults.token_status {
        return (StatusCode::from_u16(status).unwrap(), "<html>a page</html>").into_response();
    }
    if faults.huge_tokens {
        return "x".repeat(200 * 1024).into_response();
    }
    let refused =
        |error: &str| (StatusCode::BAD_REQUEST, Json(json!({"error": error}))).into_response();
    let mut inner = shared.inner.lock().unwrap();
    let Some(client) = client_of(&inner, headers, form) else {
        return refused("invalid_client");
    };
    let get = |name: &str| form.get(name).cloned().unwrap_or_default();
    match get("grant_type").as_str() {
        "authorization_code" => {
            // A code works once.
            let Some(code) = inner.codes.remove(&get("code")) else {
                return refused("invalid_grant");
            };
            let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(get("code_verifier").as_bytes()));
            if code.challenge != challenge
                || code.client != client
                || code.return_url != get("redirect_uri")
                || code.resource != get("resource")
            {
                return refused("invalid_grant");
            }
        }
        "refresh_token" => {
            let refresh = get("refresh_token");
            if inner.spent_refresh.contains(&refresh) {
                // What a careful app does: someone has a copy, so everything ends.
                inner.reused += 1;
                inner.access.clear();
                inner.refresh.clear();
                return refused("invalid_grant");
            }
            if faults.refuse_renewal || !inner.refresh.remove(&refresh) {
                return refused("invalid_grant");
            }
            inner.spent_refresh.insert(refresh);
        }
        _ => return refused("unsupported_grant_type"),
    }
    inner.counter += 1;
    let (access, refresh) = (access_token(inner.counter), refresh_token(inner.counter));
    inner.access.insert(access.clone());
    let mut answer = json!({
        "access_token": access,
        "token_type": "bearer",
        "expires_in": faults.expires_in.unwrap_or(3600),
    });
    if !faults.no_refresh_token {
        inner.refresh.insert(refresh.clone());
        answer["refresh_token"] = json!(refresh);
    }
    if let Some(Value::Object(more)) = faults.token_extra {
        for (name, value) in more {
            answer[name] = value;
        }
    }
    Json(answer).into_response()
}

async fn revoke(State(shared): State<Arc<Shared>>, headers: HeaderMap, body: Bytes) -> Response {
    let form = fields(std::str::from_utf8(&body).unwrap());
    let mut inner = shared.inner.lock().unwrap();
    if client_of(&inner, &headers, &form).is_none() {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let token = form.get("token").cloned().unwrap_or_default();
    inner.access.remove(&token);
    inner.refresh.remove(&token);
    inner.revoked.push(token);
    StatusCode::OK.into_response()
}
