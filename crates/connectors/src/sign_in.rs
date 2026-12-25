//! Signing in to an app's MCP server: OAuth 2.1 with PKCE, as the MCP authorization
//! specification describes it. This module finds out where the app's sign-in is, writes the
//! address the owner opens, trades the answer for tokens, renews and revokes them. It keeps
//! nothing: what has to be remembered is handed back, and sealed by [`SignedIn::seal`].
//!
//! Everything an app's server says here is checked before it is used, and no word of it is
//! passed on: a [`SignInProblem`] is zerohead's own.

use std::collections::HashMap;
use std::fmt;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use http::header::{ACCEPT, AUTHORIZATION, WWW_AUTHENTICATE};
use http::{HeaderMap, StatusCode};
use reqwest::{RequestBuilder, Url};
use ring::rand::{SecureRandom as _, SystemRandom};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::public_web::public_address;
use crate::secret::{Redactor, Secret, Shape};
use crate::upstream::Upstream;
use crate::vault::{SecretKey, VaultError, open_zeroizing, seal};

/// zerohead's client ID: the address of the document that says who zerohead is. Connect serves
/// it (`connect/PROTOCOL.md` §14.1). It is final: apps remember sign-ins under it.
pub const CLIENT_ID: &str = "https://connect.zerohead.app/app-sign-in/client.json";
/// Where the browser comes back to on this computer, under this server's own address.
pub const LOOPBACK_RETURN_PATH: &str = "/api/app-sign-in/return";

const MAX_ANSWER: usize = 64 * 1024;
const MAX_ACCOUNT: usize = 80;
const MAX_TOKEN: usize = 8192;
/// The longest an access token is taken to last, whatever the app says.
const MAX_LIFETIME_S: i64 = 366 * 24 * 60 * 60;

/// Why a step did not work. The detail is for the log, in zerohead's own words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignInProblem {
    /// Nobody answered, or the app has a fault right now. Nothing changed; trying later may work.
    Unreachable(&'static str),
    /// The request went out, and nobody knows whether the app acted on it. Harmless for a
    /// question, not for a renewal: see [`SignInProblem::may_have_arrived`].
    NoAnswer(&'static str),
    /// A document that has to be there is not, or cannot be read.
    Missing(&'static str),
    /// The app's sign-in is not one zerohead can use safely.
    Unusable(&'static str),
    /// The app's sign-in is not where it was when the owner signed in.
    Changed(&'static str),
    /// The app refused the code or the renewal.
    Refused,
}

impl SignInProblem {
    /// For the owner, in plain words.
    pub fn words(&self, app: &str) -> String {
        match self {
            Self::Unreachable(_) | Self::NoAnswer(_) => {
                format!("{app} could not be reached. Try again in a few minutes.")
            }
            Self::Missing(_) | Self::Unusable(_) => format!(
                "{app}'s sign-in does not work in a way zerohead can use safely, so nothing was \
                 connected."
            ),
            Self::Changed(_) => {
                format!("{app} changed how signing in works. Sign in to {app} again.")
            }
            Self::Refused => format!("{app} did not accept the sign-in. Start it again."),
        }
    }

    /// The app may have acted on the request although no answer came. A refresh token that was
    /// in it must not be sent again: an app that has already changed it takes the second use for
    /// theft and ends the whole sign-in, some with everything that belongs to it.
    pub fn may_have_arrived(&self) -> bool {
        matches!(self, Self::NoAnswer(_))
    }

    pub fn is_temporary(&self) -> bool {
        matches!(self, Self::Unreachable(_) | Self::NoAnswer(_))
    }
}

impl fmt::Display for SignInProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Unreachable(detail)
            | Self::NoAnswer(detail)
            | Self::Missing(detail)
            | Self::Unusable(detail)
            | Self::Changed(detail) => detail,
            Self::Refused => "the app refused",
        })
    }
}

impl std::error::Error for SignInProblem {}

type Step<T> = Result<T, SignInProblem>;

/// Where an app's sign-in is, as its server said and zerohead checked. No secret in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignInServer {
    /// The address that said the rest, asked again before each renewal.
    pub resource_metadata: String,
    /// What the tokens are for.
    pub resource: String,
    pub issuer: String,
    pub authorization_endpoint: String,
    pub token_endpoint: String,
    pub registration_endpoint: Option<String>,
    pub revocation_endpoint: Option<String>,
    pub scope: Option<String>,
    /// It takes the address of a client document as the client ID.
    pub takes_client_document: bool,
    /// It names itself in its answer, so an answer that does not is not from it.
    pub names_itself: bool,
}

/// How the client proves itself at the token endpoint.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum ClientAuth {
    #[default]
    None,
    Basic,
    Post,
}

/// Who zerohead is to one app: the client document, or what the app gave it when it introduced
/// itself.
#[derive(Clone, Serialize, Deserialize)]
pub struct AppClient {
    id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    secret: Option<Zeroizing<String>>,
    #[serde(default)]
    auth: ClientAuth,
    return_urls: Vec<String>,
    /// When the app forgets it (Unix seconds), when it said so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ends_at_s: Option<i64>,
}

impl fmt::Debug for AppClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AppClient")
            .field("return_urls", &self.return_urls)
            .finish_non_exhaustive()
    }
}

impl AppClient {
    /// The client document. Only for the return addresses it names.
    pub fn document(return_url: &str) -> Self {
        Self {
            id: CLIENT_ID.to_owned(),
            secret: None,
            auth: ClientAuth::None,
            return_urls: vec![return_url.to_owned()],
            ends_at_s: None,
        }
    }

    /// Whether it can be used for a sign-in that comes back to `return_url`.
    pub fn fits(&self, return_url: &str, now_ms: i64) -> bool {
        self.return_urls.iter().any(|url| url == return_url)
            // A sign-in takes ten minutes, and its tokens are renewed under the same client.
            && self.ends_at_s.is_none_or(|end| end > now_ms / 1000 + 24 * 60 * 60)
    }

    pub fn seal(&self, key: &SecretKey, context: &[&str]) -> Result<String, VaultError> {
        seal_json(self, key, context)
    }

    pub fn open(key: &SecretKey, context: &[&str], sealed: &str) -> Result<Self, VaultError> {
        open_json(key, context, sealed)
    }
}

/// The tokens of one sign-in and the client they belong to: everything that is sealed.
#[derive(Clone, Serialize, Deserialize)]
pub struct SignedIn {
    client: AppClient,
    access: Zeroizing<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    refresh: Option<Zeroizing<String>>,
    /// When the access token stops working (Unix milliseconds), when the app said so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ends_at_ms: Option<i64>,
}

impl fmt::Debug for SignedIn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SignedIn")
            .field("ends_at_ms", &self.ends_at_ms)
            .field("renews", &self.refresh.is_some())
            .finish_non_exhaustive()
    }
}

impl SignedIn {
    /// What a connection is made with.
    pub fn access(&self) -> Secret {
        Secret::new(self.access.as_str())
    }

    pub fn can_renew(&self) -> bool {
        self.refresh.is_some()
    }

    /// Whether the access token stops working within `margin`.
    pub fn ends_within(&self, margin: Duration, now_ms: i64) -> bool {
        self.ends_at_ms
            .is_some_and(|end| end <= now_ms.saturating_add(margin.as_millis() as i64))
    }

    pub fn same_access(&self, other: &Self) -> bool {
        self.access == other.access
    }

    pub fn seal(&self, key: &SecretKey, context: &[&str]) -> Result<String, VaultError> {
        seal_json(self, key, context)
    }

    pub fn open(key: &SecretKey, context: &[&str], sealed: &str) -> Result<Self, VaultError> {
        open_json(key, context, sealed)
    }
}

fn seal_json(
    value: &impl Serialize,
    key: &SecretKey,
    context: &[&str],
) -> Result<String, VaultError> {
    let text = serde_json::to_string(value).map_err(|_| VaultError::CannotSeal)?;
    seal(key, context, &Secret::new(text))
}

fn open_json<T: serde::de::DeserializeOwned>(
    key: &SecretKey,
    context: &[&str],
    sealed: &str,
) -> Result<T, VaultError> {
    let text = open_zeroizing(key, context, sealed)?;
    serde_json::from_str(&text).map_err(|_| VaultError::Malformed)
}

/// The secret half of one sign-in on its way. It stays in this process's memory.
#[derive(Clone)]
pub struct SignInSecrets {
    verifier: Zeroizing<String>,
    state: Zeroizing<String>,
}

impl fmt::Debug for SignInSecrets {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SignInSecrets([redacted])")
    }
}

impl SignInSecrets {
    /// `None` when the computer has no randomness to give, and then nothing is started.
    pub fn new() -> Option<Self> {
        Some(Self {
            verifier: random_text()?,
            state: random_text()?,
        })
    }

    /// What identifies the sign-in without giving the state away.
    pub fn state_hash(&self) -> String {
        state_hash(&self.state)
    }
}

fn random_text() -> Option<Zeroizing<String>> {
    let mut bytes = Zeroizing::new([0u8; 32]);
    SystemRandom::new().fill(bytes.as_mut_slice()).ok()?;
    Some(Zeroizing::new(URL_SAFE_NO_PAD.encode(bytes.as_slice())))
}

/// The SHA-256 of a state, in lowercase hex.
pub fn state_hash(state: &str) -> String {
    Sha256::digest(state.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// What the browser came back with. Nothing in it has been checked.
pub struct SignInAnswer {
    pub state: String,
    code: Option<Zeroizing<String>>,
    issuer: Option<String>,
    error: Option<String>,
}

impl fmt::Debug for SignInAnswer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SignInAnswer([redacted])")
    }
}

impl SignInAnswer {
    /// Reads the query of the return address. `None` when it has no state, or says something
    /// twice (the specification forbids it, and two readers could then see two answers).
    pub fn read(query: &str) -> Option<Self> {
        let url = Url::parse(&format!("http://localhost/?{query}")).ok()?;
        let mut found: HashMap<String, String> = HashMap::new();
        for (name, value) in url.query_pairs() {
            if matches!(&*name, "state" | "code" | "iss" | "error")
                && found
                    .insert(name.into_owned(), value.into_owned())
                    .is_some()
            {
                return None;
            }
        }
        Some(Self {
            state: found.remove("state").filter(|state| !state.is_empty())?,
            code: found.remove("code").map(Zeroizing::new),
            issuer: found.remove("iss"),
            error: found.remove("error"),
        })
    }

    /// The code, when the answer is the app's and says yes. `Ok(None)` when the owner said no.
    pub fn code(&self, server: &SignInServer) -> Step<Option<Zeroizing<String>>> {
        // An answer that names another server, or none where this one always names itself, may
        // be one that another server had the browser carry here.
        match &self.issuer {
            Some(issuer) if *issuer != server.issuer => {
                return Err(SignInProblem::Unusable("the answer is from another server"));
            }
            None if server.names_itself => {
                return Err(SignInProblem::Unusable(
                    "the answer does not say who it is from",
                ));
            }
            _ => {}
        }
        match (self.error.as_deref(), &self.code) {
            (Some("access_denied"), _) => Ok(None),
            (Some("temporarily_unavailable" | "server_error"), _) => {
                Err(SignInProblem::Unreachable("the sign-in page has a fault"))
            }
            (Some(_), _) => Err(SignInProblem::Refused),
            (None, Some(code)) if !code.is_empty() => Ok(Some(code.clone())),
            (None, _) => Err(SignInProblem::Unusable("the answer has no code")),
        }
    }
}

/// Talks to an app's sign-in. Made by [`Gateway::sign_in`](crate::Gateway::sign_in), and works
/// on the gateway's silent threads, so nothing an app says is logged.
#[derive(Clone, Debug)]
pub struct SignInClient {
    upstream: Upstream,
}

impl SignInClient {
    pub(crate) fn new(upstream: Upstream) -> Self {
        Self { upstream }
    }

    /// Where an app's MCP server is.
    pub fn address(&self, app: &crate::App) -> String {
        self.upstream.app_address(app)
    }

    async fn quietly<T: Send + 'static>(
        &self,
        work: impl Future<Output = Step<T>> + Send + 'static,
    ) -> Step<T> {
        self.upstream
            .silently(work)
            .await
            .unwrap_or(Err(SignInProblem::NoAnswer(
                "the client stopped unexpectedly",
            )))
    }

    fn web(&self) -> Web {
        Web {
            http: self.upstream.public_http(),
            limit: self.upstream.sign_in_limit(),
            loopback: self.upstream.has_app_standin(),
        }
    }

    /// Asks the app's MCP server for its sign-in, and checks all of it.
    pub async fn discover(&self, address: &str) -> Step<SignInServer> {
        let (web, address) = (self.web(), address.to_owned());
        self.quietly(async move { web.discover(&address).await })
            .await
    }

    /// Asks again, and refuses when the sign-in is not where it was. What is stored stays in
    /// use: nothing here may move a token to another address.
    pub async fn unchanged(&self, address: &str, known: &SignInServer) -> Step<()> {
        let (web, address, known) = (self.web(), address.to_owned(), known.clone());
        self.quietly(async move {
            let (metadata, _) = web.resource(&address, &known.resource_metadata).await?;
            let now = web.server(&known.resource_metadata, metadata, None).await?;
            if now.issuer != known.issuer
                || now.resource != known.resource
                || now.token_endpoint != known.token_endpoint
            {
                return Err(SignInProblem::Changed("its sign-in moved"));
            }
            Ok(())
        })
        .await
        .map_err(|problem| match problem {
            // A document that is gone for a moment is no sign that anything moved. One that
            // says something else is.
            SignInProblem::Missing(detail) => SignInProblem::Unreachable(detail),
            SignInProblem::Unusable(detail) => SignInProblem::Changed(detail),
            other => other,
        })
    }

    /// Introduces zerohead to an app that takes no client document.
    pub async fn register(&self, server: &SignInServer, return_urls: &[String]) -> Step<AppClient> {
        let (web, server, urls) = (self.web(), server.clone(), return_urls.to_vec());
        self.quietly(async move { web.register(&server, urls).await })
            .await
    }

    /// The address the owner opens.
    pub fn page(
        &self,
        server: &SignInServer,
        client: &AppClient,
        secrets: &SignInSecrets,
        return_url: &str,
    ) -> Step<String> {
        let loopback = self.upstream.has_app_standin();
        let mut url = public_address(&server.authorization_endpoint, loopback)
            .map_err(|()| SignInProblem::Unusable("the sign-in page is not public"))?;
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(secrets.verifier.as_bytes()));
        {
            let mut query = url.query_pairs_mut();
            query
                .append_pair("response_type", "code")
                .append_pair("client_id", &client.id)
                .append_pair("redirect_uri", return_url)
                .append_pair("state", &secrets.state)
                .append_pair("code_challenge", &challenge)
                .append_pair("code_challenge_method", "S256")
                .append_pair("resource", server.resource.as_str());
            if let Some(scope) = &server.scope {
                query.append_pair("scope", scope);
            }
        }
        Ok(url.into())
    }

    /// Trades the code for tokens. The account's name comes along when the app says it.
    pub async fn exchange(
        &self,
        server: &SignInServer,
        client: &AppClient,
        secrets: &SignInSecrets,
        code: Zeroizing<String>,
        return_url: &str,
    ) -> Step<(SignedIn, Option<String>)> {
        let (web, server, client) = (self.web(), server.clone(), client.clone());
        let (secrets, return_url) = (secrets.clone(), return_url.to_owned());
        self.quietly(async move {
            let form = [
                ("grant_type", "authorization_code"),
                ("code", code.as_str()),
                ("redirect_uri", return_url.as_str()),
                ("code_verifier", secrets.verifier.as_str()),
                ("resource", server.resource.as_str()),
            ];
            let answer = web.token(&server, &client, &form).await?;
            let account = account_name(&answer);
            Ok((read_tokens(answer, client, None)?, account))
        })
        .await
    }

    /// Trades the refresh token for new tokens. The old one may stop working at once, so what
    /// comes back has to be stored before it is used.
    pub async fn renew(&self, server: &SignInServer, old: &SignedIn) -> Step<SignedIn> {
        let (web, server, old) = (self.web(), server.clone(), old.clone());
        self.quietly(async move {
            let Some(refresh) = &old.refresh else {
                return Err(SignInProblem::Refused);
            };
            let form = [
                ("grant_type", "refresh_token"),
                ("refresh_token", refresh.as_str()),
                ("resource", server.resource.as_str()),
            ];
            let answer = web.token(&server, &old.client, &form).await?;
            read_tokens(answer, old.client.clone(), old.refresh.clone())
        })
        .await
    }

    /// Tells the app that the tokens are not needed any more, when it has a way to be told.
    /// Best effort: whether it worked.
    pub async fn revoke(&self, server: &SignInServer, tokens: &SignedIn) -> bool {
        let (web, server, tokens) = (self.web(), server.clone(), tokens.clone());
        self.quietly(async move {
            let Some(endpoint) = &server.revocation_endpoint else {
                return Err(SignInProblem::Unusable("there is no way to revoke"));
            };
            // Revoking the refresh token ends the access tokens made with it.
            let (token, hint) = match &tokens.refresh {
                Some(refresh) => (refresh, "refresh_token"),
                None => (&tokens.access, "access_token"),
            };
            let form = [("token", token.as_str()), ("token_type_hint", hint)];
            let request = web.form(endpoint, &tokens.client, &form)?;
            let (status, _, _) = web.ask(request).await?;
            if status.is_success() {
                Ok(())
            } else {
                Err(SignInProblem::Refused)
            }
        })
        .await
        .is_ok()
    }
}

/// The requests themselves, each bounded in time and size.
struct Web {
    http: reqwest::Client,
    limit: Duration,
    loopback: bool,
}

impl Web {
    fn address(&self, text: &str) -> Step<Url> {
        public_address(text, self.loopback)
            .map_err(|()| SignInProblem::Unusable("an address is not public https"))
    }

    /// Sends a request and reads at most [`MAX_ANSWER`] of the answer.
    async fn ask(&self, request: RequestBuilder) -> Step<(StatusCode, HeaderMap, Vec<u8>)> {
        let answered = tokio::time::timeout(self.limit, async {
            let mut response = request.send().await.map_err(|error| {
                if error.is_connect() {
                    SignInProblem::Unreachable("no connection")
                } else {
                    SignInProblem::NoAnswer("no answer")
                }
            })?;
            let (status, headers) = (response.status(), response.headers().clone());
            let mut body = Vec::new();
            while let Some(chunk) = response
                .chunk()
                .await
                .map_err(|_| SignInProblem::NoAnswer("the connection broke"))?
            {
                if body.len() + chunk.len() > MAX_ANSWER {
                    return Err(SignInProblem::Missing("an answer is too large"));
                }
                body.extend_from_slice(&chunk);
            }
            Ok((status, headers, body))
        })
        .await
        .map_err(|_| SignInProblem::NoAnswer("no answer in time"))??;
        if is_silence(answered.0) {
            return Err(SignInProblem::NoAnswer("something in between gave up"));
        }
        if is_fault(answered.0) {
            return Err(SignInProblem::Unreachable("the server has a fault"));
        }
        Ok(answered)
    }

    /// A public document. `None` when it is not there.
    async fn document(&self, address: &str) -> Step<Option<Value>> {
        let request = self
            .http
            .get(self.address(address)?)
            .header(ACCEPT, "application/json");
        let (status, _, body) = self.ask(request).await?;
        if status != StatusCode::OK {
            return Ok(None);
        }
        serde_json::from_slice::<Value>(&body)
            .ok()
            .filter(Value::is_object)
            .map(Some)
            .ok_or(SignInProblem::Missing("a document is not JSON"))
    }

    async fn discover(&self, address: &str) -> Step<SignInServer> {
        // Asking without a token is how a server is made to say where its sign-in is.
        let request = self
            .http
            .post(self.address(address)?)
            .header(ACCEPT, "application/json, text/event-stream")
            .json(&json!({
                "jsonrpc": "2.0", "id": 1, "method": "initialize",
                "params": {
                    "protocolVersion": "2025-06-18", "capabilities": {},
                    "clientInfo": {"name": "zerohead", "version": env!("CARGO_PKG_VERSION")},
                },
            }));
        let (status, headers, _) = self.ask(request).await?;
        if status != StatusCode::UNAUTHORIZED {
            return Err(SignInProblem::Unusable("it does not ask for a sign-in"));
        }
        let challenge = challenge(&headers);
        let places = match challenge.get("resource_metadata") {
            Some(place) => vec![place.clone()],
            None => {
                let url = self.address(address)?;
                let root = "/.well-known/oauth-protected-resource";
                [
                    format!("{root}{}", url.path().trim_end_matches('/')),
                    root.to_owned(),
                ]
                .iter()
                .filter_map(|path| url.join(path).ok())
                .map(String::from)
                .collect()
            }
        };
        for place in places {
            match self.resource(address, &place).await {
                Ok((metadata, _)) => {
                    let scope = challenge.get("scope").cloned();
                    return self.server(&place, metadata, scope).await;
                }
                Err(SignInProblem::Missing(NO_METADATA)) => {}
                Err(other) => return Err(other),
            }
        }
        Err(SignInProblem::Missing(NO_METADATA))
    }

    /// The protected resource's metadata (RFC 9728): what the tokens are for, and who gives them.
    async fn resource(&self, address: &str, place: &str) -> Step<(Value, String)> {
        let metadata = self
            .document(place)
            .await?
            .ok_or(SignInProblem::Missing(NO_METADATA))?;
        let resource = text(&metadata, "resource").ok_or(SignInProblem::Unusable(
            "it does not say what the tokens are for",
        ))?;
        // It must be this server, or a part of its address that holds it. Tokens asked for
        // another server would be handed to this one.
        let (mine, named) = (self.address(address)?, self.address(&resource)?);
        let path = named.path().trim_end_matches('/');
        let holds = mine.path() == path
            || mine
                .path()
                .strip_prefix(path)
                .is_some_and(|rest| rest.starts_with('/'));
        if mine.origin() != named.origin() || !holds || named.query().is_some() {
            return Err(SignInProblem::Unusable(
                "the tokens would be for another server",
            ));
        }
        Ok((metadata, resource))
    }

    /// The authorization server's metadata (RFC 8414), checked.
    async fn server(
        &self,
        place: &str,
        resource: Value,
        challenged_scope: Option<String>,
    ) -> Step<SignInServer> {
        let issuer = resource["authorization_servers"][0]
            .as_str()
            .ok_or(SignInProblem::Unusable("it names no sign-in"))?
            .to_owned();
        let at = self.address(&issuer)?;
        if at.query().is_some() {
            return Err(SignInProblem::Unusable(
                "the sign-in has an address with a query",
            ));
        }
        let path = at.path().trim_end_matches('/');
        let mut found = None;
        for well_known in [
            format!("/.well-known/oauth-authorization-server{path}"),
            format!("/.well-known/openid-configuration{path}"),
            format!("{path}/.well-known/openid-configuration"),
        ] {
            let Ok(url) = at.join(&well_known) else {
                continue;
            };
            if let Some(metadata) = self.document(url.as_str()).await? {
                found = Some(metadata);
                break;
            }
        }
        let metadata = found.ok_or(SignInProblem::Missing("the sign-in says nothing of itself"))?;
        if text(&metadata, "issuer").as_deref() != Some(issuer.as_str()) {
            return Err(SignInProblem::Unusable(
                "the sign-in says it is another one",
            ));
        }
        let lists = |field: &str, wanted: &str| {
            metadata[field]
                .as_array()
                .map(|list| list.iter().any(|entry| entry == wanted))
        };
        // Without PKCE whoever sees the code could use it, Connect among them.
        if lists("code_challenge_methods_supported", "S256") != Some(true) {
            return Err(SignInProblem::Unusable(
                "the sign-in does not protect its codes",
            ));
        }
        if lists("response_types_supported", "code") == Some(false)
            || lists("grant_types_supported", "authorization_code") == Some(false)
        {
            return Err(SignInProblem::Unusable("the sign-in gives no codes"));
        }
        let endpoint = |field: &str| -> Step<Option<String>> {
            text(&metadata, field)
                .map(|address| self.address(&address).map(|_| address))
                .transpose()
        };
        let needed =
            |field| endpoint(field)?.ok_or(SignInProblem::Unusable("the sign-in is incomplete"));
        let mut scopes: Vec<String> = match challenged_scope {
            Some(scope) => scope.split_whitespace().map(str::to_owned).collect(),
            None => resource["scopes_supported"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|scope| scope.as_str().map(str::to_owned))
                .collect(),
        };
        // Some give a refresh token only to who asks for it by this name.
        if lists("scopes_supported", "offline_access") == Some(true)
            && !scopes.iter().any(|scope| scope == "offline_access")
        {
            scopes.push("offline_access".to_owned());
        }
        Ok(SignInServer {
            resource_metadata: place.to_owned(),
            resource: text(&resource, "resource").ok_or(SignInProblem::Unusable(
                "it does not say what the tokens are for",
            ))?,
            authorization_endpoint: needed("authorization_endpoint")?,
            token_endpoint: needed("token_endpoint")?,
            registration_endpoint: endpoint("registration_endpoint")?,
            revocation_endpoint: endpoint("revocation_endpoint")?,
            scope: (!scopes.is_empty()).then(|| scopes.join(" ")),
            takes_client_document: metadata["client_id_metadata_document_supported"] == true
                && lists("token_endpoint_auth_methods_supported", "none") != Some(false),
            names_itself: metadata["authorization_response_iss_parameter_supported"] == true,
            issuer,
        })
    }

    async fn register(&self, server: &SignInServer, return_urls: Vec<String>) -> Step<AppClient> {
        let endpoint = server
            .registration_endpoint
            .as_deref()
            .ok_or(SignInProblem::Unusable(
                "it lets nobody introduce themselves",
            ))?;
        let mut asked = json!({
            "client_name": "zerohead",
            "client_uri": "https://zerohead.app",
            "application_type": "native",
            "redirect_uris": return_urls,
            "grant_types": ["authorization_code", "refresh_token"],
            "response_types": ["code"],
            "token_endpoint_auth_method": "none",
        });
        if let Some(scope) = &server.scope {
            asked["scope"] = json!(scope);
        }
        let request = self.http.post(self.address(endpoint)?).json(&asked);
        let (status, _, body) = self.ask(request).await?;
        if !status.is_success() {
            return Err(SignInProblem::Unusable("it did not take the introduction"));
        }
        let answer: Value = serde_json::from_slice(&body)
            .map_err(|_| SignInProblem::Unusable("the introduction was not answered"))?;
        let id = text(&answer, "client_id")
            .filter(|id| usable(id))
            .ok_or(SignInProblem::Unusable("the introduction gave no name"))?;
        let secret = text(&answer, "client_secret").filter(|secret| usable(secret));
        let auth = match (&secret, answer["token_endpoint_auth_method"].as_str()) {
            (None, _) | (_, Some("none")) => ClientAuth::None,
            (_, Some("client_secret_post")) => ClientAuth::Post,
            (_, Some("client_secret_basic") | None) => ClientAuth::Basic,
            _ => {
                return Err(SignInProblem::Unusable(
                    "it asks for a proof zerohead has not",
                ));
            }
        };
        Ok(AppClient {
            id,
            secret: secret.map(Zeroizing::new),
            auth,
            return_urls,
            ends_at_s: answer["client_secret_expires_at"]
                .as_i64()
                .filter(|at| *at > 0),
        })
    }

    /// A form post that says which client it is from.
    fn form(
        &self,
        endpoint: &str,
        client: &AppClient,
        form: &[(&str, &str)],
    ) -> Step<RequestBuilder> {
        let mut fields: Vec<(&str, &str)> = form.to_vec();
        let mut request = self
            .http
            .post(self.address(endpoint)?)
            .header(ACCEPT, "application/json");
        match (&client.auth, &client.secret) {
            (ClientAuth::Basic, Some(secret)) => {
                let encode = |text: &str| -> String {
                    let mut url = Url::parse("http://localhost/").expect("a constant address");
                    url.query_pairs_mut().append_pair("a", text);
                    url.query().unwrap_or("a=")[2..].to_owned()
                };
                let pair = Zeroizing::new(format!("{}:{}", encode(&client.id), encode(secret)));
                let value = Zeroizing::new(format!("Basic {}", STANDARD.encode(pair.as_bytes())));
                let mut value = http::HeaderValue::from_str(&value)
                    .map_err(|_| SignInProblem::Unusable("the client cannot be named"))?;
                value.set_sensitive(true);
                request = request.header(AUTHORIZATION, value);
            }
            (ClientAuth::Post, Some(secret)) => {
                fields.push(("client_id", &client.id));
                fields.push(("client_secret", secret));
            }
            _ => fields.push(("client_id", &client.id)),
        }
        let mut body = Url::parse("http://localhost/").expect("a constant address");
        body.query_pairs_mut().extend_pairs(fields);
        Ok(request
            .header(
                http::header::CONTENT_TYPE,
                "application/x-www-form-urlencoded",
            )
            .body(body.query().unwrap_or_default().to_owned()))
    }

    async fn token(
        &self,
        server: &SignInServer,
        client: &AppClient,
        form: &[(&str, &str)],
    ) -> Step<Value> {
        let request = self.form(&server.token_endpoint, client, form)?;
        let (status, _, body) = self.ask(request).await?;
        let answer = serde_json::from_slice::<Value>(&body).ok();
        if status.is_success() {
            return answer
                .filter(Value::is_object)
                .ok_or(SignInProblem::Unusable("the tokens cannot be read"));
        }
        // A page in the way (a firewall's, say) is no answer of the app.
        if status == StatusCode::FORBIDDEN && answer.is_none_or(|a| !a["error"].is_string()) {
            return Err(SignInProblem::Unreachable("something else answered"));
        }
        Err(SignInProblem::Refused)
    }
}

const NO_METADATA: &str = "it does not say where its sign-in is";

/// Something in front of the server says that the server itself did not answer: a bad gateway, a
/// gateway's time limit, and Cloudflare's words for the same (520 and 524).
fn is_silence(status: StatusCode) -> bool {
    matches!(status.as_u16(), 502 | 504 | 520 | 524)
}

/// The server cannot answer now, whatever was asked.
fn is_fault(status: StatusCode) -> bool {
    status.is_server_error()
        || status.is_redirection()
        || matches!(
            status,
            StatusCode::REQUEST_TIMEOUT | StatusCode::TOO_EARLY | StatusCode::TOO_MANY_REQUESTS
        )
}

fn text(value: &Value, field: &str) -> Option<String> {
    value[field].as_str().map(str::to_owned)
}

/// Text that can travel in a header or a form as it is.
fn usable(text: &str) -> bool {
    !text.is_empty() && text.len() <= MAX_TOKEN && text.bytes().all(|b| (0x21..=0x7e).contains(&b))
}

/// The parameters of the `Bearer` challenges in `WWW-Authenticate`.
fn challenge(headers: &HeaderMap) -> HashMap<String, String> {
    let mut found = HashMap::new();
    for value in headers.get_all(WWW_AUTHENTICATE) {
        let Ok(mut rest) = value.to_str() else {
            continue;
        };
        // `name="value"` or `name=value`, wherever it stands: scheme names have no `=`.
        while let Some(at) = rest.find('=') {
            let name = rest[..at]
                .rsplit(|c: char| c == ',' || c.is_whitespace())
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            rest = &rest[at + 1..];
            let value = match rest.strip_prefix('"') {
                Some(quoted) => {
                    let end = quoted.find('"').unwrap_or(quoted.len());
                    rest = quoted.get(end + 1..).unwrap_or("");
                    &quoted[..end]
                }
                None => {
                    let end = rest
                        .find(|c: char| c == ',' || c.is_whitespace())
                        .unwrap_or(rest.len());
                    let value = &rest[..end];
                    rest = &rest[end..];
                    value
                }
            };
            found.entry(name).or_insert_with(|| value.to_owned());
        }
    }
    found
}

fn read_tokens(
    answer: Value,
    client: AppClient,
    old_refresh: Option<Zeroizing<String>>,
) -> Step<SignedIn> {
    let bearer = answer["token_type"]
        .as_str()
        .is_some_and(|kind| kind.eq_ignore_ascii_case("bearer"));
    let access = text(&answer, "access_token").filter(|token| usable(token) && token.len() >= 8);
    let (true, Some(access)) = (bearer, access) else {
        return Err(SignInProblem::Unusable("the tokens cannot be used"));
    };
    let lifetime = match &answer["expires_in"] {
        Value::Number(number) => number
            .as_i64()
            .or_else(|| number.as_f64().map(|n| n as i64)),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    };
    Ok(SignedIn {
        client,
        access: Zeroizing::new(access),
        // A renewal that names no new refresh token leaves the old one in use.
        refresh: text(&answer, "refresh_token")
            .filter(|token| usable(token))
            .map(Zeroizing::new)
            .or(old_refresh),
        // Some say 0 for one that does not end.
        ends_at_ms: lifetime
            .filter(|seconds| *seconds > 0)
            .map(|seconds| now_ms() + seconds.min(MAX_LIFETIME_S) * 1000),
    })
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as i64)
}

/// The account's or workspace's name, when the app says it with the tokens: in a field of its
/// own, or in the ID token that came from the app over the same connection.
fn account_name(answer: &Value) -> Option<String> {
    let claims: Value = answer["id_token"]
        .as_str()
        .and_then(|token| token.split('.').nth(1))
        .and_then(|part| URL_SAFE_NO_PAD.decode(part.trim_end_matches('=')).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or(Value::Null);
    let name = [
        "workspace_name",
        "organization_name",
        "team_name",
        "account_name",
        "email",
    ]
    .iter()
    .find_map(|field| answer[field].as_str())
    .or_else(|| {
        ["email", "preferred_username", "name"]
            .iter()
            .find_map(|field| claims[field].as_str())
    })?;
    // It is shown to the owner, and a server could put a token in it.
    let secrets: Vec<Secret> = ["access_token", "refresh_token", "id_token"]
        .iter()
        .filter_map(|field| answer[field].as_str())
        .filter(|token| token.len() >= crate::secret::MIN_SECRET_LEN)
        .map(Secret::new)
        .collect();
    let shown = Redactor::new(secrets.iter()).show(name, Shape::Line, MAX_ACCOUNT);
    Some(shown.text).filter(|name| !name.is_empty())
}
