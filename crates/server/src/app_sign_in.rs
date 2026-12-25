//! Signing in to an app (`plan/52`): the owner's `app_sign_in.*` methods, the way the browser
//! comes back, and keeping a connector signed in while agents use it.
//!
//! What a sign-in needs to finish (the PKCE verifier and the state) is only ever in this
//! process's memory, so a restart ends every one that waits. Connect passes the answer on
//! sealed and cannot use it. Nothing here is reachable for an agent: the methods are the
//! owner's, and the return address does nothing without a state only the owner's page has.
//!
//! No token leaves this module except into a connection, and none is in an answer, an event,
//! an error, the activity log or a log line.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use axum::extract::{RawQuery, State};
use axum::http::{Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;
use zerohead_connectors as zc;
use zerohead_core::rpc::Empty;
use zerohead_core::{
    APP_SIGN_IN_TTL_MS, Actor, AppSignIn, AppSignInAppsParams, AppSignInAppsResult, AppSignInId,
    AppSignInParams, AppSignInResult, AppSignInStartParams, AppSignInState, CompanyId, Connector,
    ConnectorApproval, ConnectorAuth, ConnectorId, ConnectorsDeleteParams, Event, RpcError,
    SignInApp, now_ms,
};
use zerohead_engine::action_policy::is_read_only;
use zerohead_store::{NewConnector, NewSignIn, Store, StoredConnector};

use crate::AppState;
use crate::connectors::ConnectorRuntime;
use crate::rpc::{Failure, Outcome, params, result};

/// An access token is renewed when it has less than this left: longer than one call may take.
const RENEW_BEFORE: Duration = Duration::from_secs(120);
/// Most sign-ins remembered, finished ones among them.
const MAX_KEPT: usize = 50;
const CLIENT_CONTEXT: [&str; 2] = ["install", "app_client"];

const GONE: &str = "This sign-in is no longer open. zerohead may have been restarted. Start it \
    again.";
const TIMED_OUT: &str = "The sign-in was not finished in ten minutes. Start it again.";
const CANCELLED: &str = "The sign-in was cancelled.";
const REPLACED: &str = "A newer sign-in took its place.";
const NOT_HERE: &str = "This device is not the computer that runs zerohead. Open zerohead on that \
    computer and sign in there, or turn on Remote access in Settings first.";
const FAILED_HERE: &str = "zerohead could not finish the sign-in. Try again.";

/// How the browser comes back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Way {
    /// To this server's own address: the browser is on this computer.
    Computer,
    /// Through zerohead Connect, sealed to this computer.
    Connect,
}

/// What one sign-in needs to finish. Taken out when its answer comes, so it works once.
struct Pending {
    server: zc::SignInServer,
    client: zc::AppClient,
    secrets: zc::SignInSecrets,
    return_url: String,
    way: Way,
    again: Option<ConnectorId>,
}

struct Kept {
    company_id: CompanyId,
    shown: AppSignIn,
    pending: Option<Pending>,
    /// It is being stored. Nothing but the outcome of that ends it now.
    committing: bool,
}

impl Kept {
    fn waits(&self) -> bool {
        self.shown.state == AppSignInState::Waiting
    }

    fn over(&mut self, state: AppSignInState, reason: Option<String>) -> (CompanyId, AppSignIn) {
        self.pending = None;
        self.committing = false;
        self.shown.state = state;
        self.shown.url = None;
        self.shown.reason = reason;
        (self.company_id.clone(), self.shown.clone())
    }
}

pub(crate) struct AppSignIns {
    kept: Mutex<Vec<Kept>>,
    /// Told whenever one that was being stored is over.
    settled: tokio::sync::Notify,
    /// One at a time per connector: a renewal, taking in a new sign-in, or its removal.
    locks: Mutex<HashMap<ConnectorId, Arc<tokio::sync::Mutex<()>>>>,
    /// One introduction at a time, so an app gets one client.
    introducing: tokio::sync::Mutex<()>,
    ttl_ms: std::sync::atomic::AtomicI64,
}

impl AppSignIns {
    pub(crate) fn new() -> Self {
        Self {
            kept: Mutex::new(Vec::new()),
            settled: tokio::sync::Notify::new(),
            locks: Mutex::new(HashMap::new()),
            introducing: tokio::sync::Mutex::new(()),
            ttl_ms: APP_SIGN_IN_TTL_MS.into(),
        }
    }

    #[cfg(feature = "test-app-sign-in")]
    pub(crate) fn end_after(&self, ttl: Duration) {
        self.ttl_ms
            .store(ttl.as_millis() as i64, std::sync::atomic::Ordering::Relaxed);
    }

    fn kept(&self) -> std::sync::MutexGuard<'_, Vec<Kept>> {
        self.kept.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn lock_of(&self, id: &ConnectorId) -> Arc<tokio::sync::Mutex<()>> {
        self.locks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(id.clone())
            .or_default()
            .clone()
    }

    fn waiting(&self, company_id: &CompanyId, app_id: &str) -> Option<AppSignIn> {
        self.kept()
            .iter()
            .rev()
            .find(|kept| {
                kept.company_id == *company_id
                    && kept.shown.app_id == app_id
                    && kept.shown.state == AppSignInState::Waiting
            })
            .map(|kept| kept.shown.clone())
    }

    fn get(&self, company_id: &CompanyId, id: &AppSignInId) -> Option<AppSignIn> {
        self.kept()
            .iter()
            .find(|kept| kept.company_id == *company_id && kept.shown.id == *id)
            .map(|kept| kept.shown.clone())
    }

    /// Adds a sign-in that waits, and ends the one it takes the place of, in one step: of two
    /// starts at once, one is left. What ended is answered. `false` when too many wait.
    fn begin(&self, new: Kept) -> (bool, Vec<(CompanyId, AppSignIn)>) {
        let mut kept = self.kept();
        let ended = kept
            .iter_mut()
            .filter(|kept| {
                kept.waits()
                    && !kept.committing
                    && kept.company_id == new.company_id
                    && kept.shown.app_id == new.shown.app_id
                    && kept.shown.connector_id == new.shown.connector_id
            })
            .map(|kept| kept.over(AppSignInState::Ended, Some(REPLACED.to_owned())))
            .collect();
        // The oldest go first, and only ones that are over.
        while kept.len() >= MAX_KEPT {
            let Some(at) = kept.iter().position(|kept| !kept.waits()) else {
                return (false, ended);
            };
            kept.remove(at);
        }
        kept.push(new);
        (true, ended)
    }

    /// Ends one that waits, for a cancel or because its time is up. `None` when it is over, or
    /// is being stored: the first to end it is the one that counts.
    fn end(&self, id: &AppSignInId, reason: &str) -> Option<(CompanyId, AppSignIn)> {
        self.kept()
            .iter_mut()
            .find(|kept| kept.shown.id == *id && kept.waits() && !kept.committing)
            .map(|kept| kept.over(AppSignInState::Ended, Some(reason.to_owned())))
    }

    /// Takes one that waits for storing. `false` when it is over: then nothing may be stored.
    fn claim(&self, id: &AppSignInId) -> bool {
        self.kept()
            .iter_mut()
            .find(|kept| kept.shown.id == *id && kept.waits() && !kept.committing)
            .map(|kept| kept.committing = true)
            .is_some()
    }

    /// What became of one whose answer came. `None` when it was ended before.
    fn conclude(
        &self,
        id: &AppSignInId,
        outcome: Result<ConnectorId, NotFinished>,
    ) -> Option<(CompanyId, AppSignIn)> {
        let concluded = self
            .kept()
            .iter_mut()
            .find(|kept| kept.shown.id == *id && kept.waits())
            .map(|kept| match outcome {
                Ok(connector) => {
                    kept.shown.connector_id = Some(connector);
                    kept.over(AppSignInState::Connected, None)
                }
                Err((state, reason)) => kept.over(state, Some(reason)),
            });
        self.settled.notify_waiters();
        concluded
    }

    fn is_committing(&self, id: &AppSignInId) -> bool {
        self.kept()
            .iter()
            .any(|kept| kept.shown.id == *id && kept.committing)
    }

    /// Ends one that waits, or lets it finish when it is being stored already.
    async fn cancel(&self, id: &AppSignInId) -> Option<(CompanyId, AppSignIn)> {
        loop {
            let settled = self.settled.notified();
            tokio::pin!(settled);
            settled.as_mut().enable();
            let ended = self.end(id, CANCELLED);
            if ended.is_some() || !self.is_committing(id) {
                return ended;
            }
            settled.await;
        }
    }
}

fn publish(state: &AppState, changed: Option<(CompanyId, AppSignIn)>) {
    if let Some((company_id, sign_in)) = changed {
        state
            .engine
            .publish(&company_id, Event::AppSignInChanged { sign_in });
    }
}

// The owner's methods

/// `here` is the address the owner's browser reaches this server at when it is on this computer.
pub(crate) async fn dispatch(
    state: &AppState,
    method: &str,
    raw: Value,
    here: Option<&'static str>,
) -> Outcome<Value> {
    match method {
        "app_sign_in.apps" => {
            let p: AppSignInAppsParams = params(raw)?;
            let (store, company_id) = (state.store.clone(), p.company_id.clone());
            let connectors = crate::composio::blocking(move || {
                Ok(store.company(&company_id)?.list_connectors()?)
            })
            .await?;
            result(apps(state, here, &p.company_id, &connectors))
        }
        "app_sign_in.start" => {
            let sign_in = start(state, params(raw)?, here).await?;
            result(AppSignInResult { sign_in })
        }
        "app_sign_in.get" => {
            let p: AppSignInParams = params(raw)?;
            let sign_in = state
                .app_sign_ins
                .get(&p.company_id, &p.sign_in_id)
                .unwrap_or_else(|| gone(p.sign_in_id));
            result(AppSignInResult { sign_in })
        }
        "app_sign_in.cancel" => {
            let p: AppSignInParams = params(raw)?;
            if let Some(found) = state.app_sign_ins.get(&p.company_id, &p.sign_in_id) {
                publish(state, state.app_sign_ins.cancel(&found.id).await);
            }
            let sign_in = state
                .app_sign_ins
                .get(&p.company_id, &p.sign_in_id)
                .unwrap_or_else(|| gone(p.sign_in_id));
            result(AppSignInResult { sign_in })
        }
        _ => Err(RpcError::invalid(format!("unknown method `{method}`")).into()),
    }
}

/// What is said of a sign-in this process does not know.
fn gone(id: AppSignInId) -> AppSignIn {
    AppSignIn {
        id,
        app_id: String::new(),
        connector_id: None,
        state: AppSignInState::Ended,
        url: None,
        only_on_computer: false,
        ends_at: 0,
        reason: Some(GONE.to_owned()),
    }
}

fn apps(
    state: &AppState,
    here: Option<&'static str>,
    company_id: &CompanyId,
    connectors: &[Connector],
) -> AppSignInAppsResult {
    AppSignInAppsResult {
        apps: zc::apps()
            .iter()
            .map(|app| SignInApp {
                id: app.id.to_owned(),
                name: app.name.to_owned(),
                summary: app.summary.to_owned(),
                can: app.can.iter().map(|text| (*text).to_owned()).collect(),
                note: app.note.map(str::to_owned),
                connector_ids: connectors
                    .iter()
                    .filter(|c| c.sign_in.as_ref().is_some_and(|s| s.app_id == app.id))
                    .map(|c| c.id.clone())
                    .collect(),
                sign_in: state.app_sign_ins.waiting(company_id, app.id),
            })
            .collect(),
        unavailable: (here.is_none() && !state.connect.is_linked()).then(|| NOT_HERE.to_owned()),
    }
}

async fn start(
    state: &AppState,
    p: AppSignInStartParams,
    here: Option<&'static str>,
) -> Outcome<AppSignIn> {
    let (app, again) = {
        let (store, p) = (state.store.clone(), p.clone());
        crate::composio::blocking(move || {
            let db = store.company(&p.company_id)?;
            let app_id = match (&p.app_id, &p.connector_id) {
                (Some(app_id), None) => app_id.clone(),
                (None, Some(id)) => {
                    db.get_connector(id)?
                        .sign_in
                        .ok_or_else(|| {
                            RpcError::invalid("this connection uses a key, so there is no sign-in")
                        })?
                        .app_id
                }
                _ => return Err(RpcError::invalid("name an app or a connector").into()),
            };
            let app = zc::app(&app_id)
                .ok_or_else(|| RpcError::invalid(format!("there is no app `{app_id}`")))?;
            Ok((app, p.connector_id))
        })
        .await?
    };
    let way = match here {
        Some(_) => Way::Computer,
        None if state.connect.is_linked() => Way::Connect,
        None => return Err(RpcError::conflict(NOT_HERE).into()),
    };

    let sign_in = state.connectors.gateway.sign_in();
    let server = sign_in
        .discover(&sign_in.address(app))
        .await
        .map_err(|problem| refused(app, &problem))?;
    let secrets = zc::SignInSecrets::new().ok_or_else(|| RpcError::internal(FAILED_HERE))?;
    let return_url = match here {
        Some(host) => format!("http://{host}:{}{}", state.port, zc::LOOPBACK_RETURN_PATH),
        None => state
            .connect
            .open_app_sign_in(&secrets.state_hash())
            .await
            .map_err(|error| {
                tracing::warn!(%error, "Connect did not open a sign-in");
                RpcError::conflict(
                    "zerohead Connect could not be reached, and this device needs it to sign in. \
                     Try again in a few minutes.",
                )
            })?,
    };
    let client = client_for(state, &sign_in, &server, &return_url, way)
        .await
        .map_err(|problem| refused(app, &problem))?;
    let url = sign_in
        .page(&server, &client, &secrets, &return_url)
        .map_err(|problem| refused(app, &problem))?;

    let ttl_ms = state
        .app_sign_ins
        .ttl_ms
        .load(std::sync::atomic::Ordering::Relaxed);
    let shown = AppSignIn {
        id: AppSignInId::new(),
        app_id: app.id.to_owned(),
        connector_id: again.clone(),
        state: AppSignInState::Waiting,
        url: Some(url),
        only_on_computer: way == Way::Computer,
        ends_at: now_ms() + ttl_ms,
        reason: None,
    };
    let (added, ended) = state.app_sign_ins.begin(Kept {
        company_id: p.company_id.clone(),
        shown: shown.clone(),
        pending: Some(Pending {
            server,
            client,
            secrets,
            return_url,
            way,
            again,
        }),
        committing: false,
    });
    for one in ended {
        publish(state, Some(one));
    }
    if !added {
        return Err(RpcError::conflict("Too many sign-ins are waiting. Finish one first.").into());
    }
    publish(state, Some((p.company_id, shown.clone())));
    let (timed, id) = (state.clone(), shown.id.clone());
    tokio::spawn(async move {
        tokio::select! {
            () = timed.shutdown.cancelled() => {}
            () = tokio::time::sleep(Duration::from_millis(ttl_ms.max(0) as u64)) => {
                publish(&timed, timed.app_sign_ins.end(&id, TIMED_OUT));
            }
        }
    });
    Ok(shown)
}

fn refused(app: &zc::App, problem: &zc::SignInProblem) -> Failure {
    tracing::warn!(app = app.id, %problem, "a sign-in could not be started");
    RpcError::conflict(problem.words(app.name)).into()
}

/// Who zerohead is to this app: its client document where the app takes one that names the
/// return address, or else an introduction, made once and kept sealed.
async fn client_for(
    state: &AppState,
    sign_in: &zc::SignInClient,
    server: &zc::SignInServer,
    return_url: &str,
    way: Way,
) -> Result<zc::AppClient, zc::SignInProblem> {
    let document = way == Way::Computer
        || zc::CLIENT_ID
            .strip_suffix("client.json")
            .map(|at| format!("{at}return"))
            == Some(return_url.to_owned());
    if server.takes_client_document && document {
        return Ok(zc::AppClient::document(return_url));
    }
    let _one = state.app_sign_ins.introducing.lock().await;
    let setting = client_setting(&server.issuer);
    let (store, connectors, name) = (
        state.store.clone(),
        state.connectors.clone(),
        setting.clone(),
    );
    let known = tokio::task::spawn_blocking(move || {
        let sealed = store.get_setting(&name).ok()??;
        zc::AppClient::open(&*connectors.key().ok()?, &CLIENT_CONTEXT, &sealed).ok()
    })
    .await
    .ok()
    .flatten()
    .filter(|client| client.fits(return_url, now_ms()));
    if let Some(client) = known {
        return Ok(client);
    }
    // Both ways back, so the next sign-in from another device needs no second introduction.
    let mut urls = vec![return_url.to_owned()];
    let own = format!(
        "http://127.0.0.1:{}{}",
        state.port,
        zc::LOOPBACK_RETURN_PATH
    );
    for url in [Some(own), state.connect.app_return_url()]
        .into_iter()
        .flatten()
    {
        if !urls.contains(&url) {
            urls.push(url);
        }
    }
    let client = sign_in.register(server, &urls).await?;
    let (store, connectors, kept) = (
        state.store.clone(),
        state.connectors.clone(),
        client.clone(),
    );
    let stored = tokio::task::spawn_blocking(move || {
        let sealed = kept
            .seal(&*connectors.key().map_err(|e| e.message)?, &CLIENT_CONTEXT)
            .map_err(|e| e.to_string())?;
        store
            .set_setting(&setting, &sealed)
            .map_err(|e| e.to_string())
    })
    .await;
    if !matches!(stored, Ok(Ok(()))) {
        // It works for this sign-in, whose tokens keep their client with them.
        tracing::warn!("an app's introduction could not be stored");
    }
    Ok(client)
}

fn client_setting(issuer: &str) -> String {
    format!("app_client:{issuer}")
}

// The way back

/// The words of the page the browser ends on.
fn page(status: StatusCode, title: &str, text: &str) -> Response {
    let body = format!(
        "<!doctype html>\n<html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" \
         content=\"width=device-width, initial-scale=1\"><title>{title}</title></head>\
         <body><main><h1>{title}</h1><p>{text}</p></main></body></html>"
    );
    (
        status,
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (
                header::CONTENT_SECURITY_POLICY,
                "default-src 'none'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
            ),
            // The address holds the app's one-time code.
            (header::CACHE_CONTROL, "no-store"),
            (header::REFERRER_POLICY, "no-referrer"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        body,
    )
        .into_response()
}

/// `GET /api/app-sign-in/return`: the browser on this computer comes back from the app's page.
/// It needs no login: the state in it is known to nobody but the owner's own page.
pub(crate) async fn return_route(
    State(state): State<AppState>,
    method: Method,
    RawQuery(query): RawQuery,
) -> Response {
    // A HEAD (a link check) must not use the sign-in up.
    if method != Method::GET {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }
    if answer(&state, &query.unwrap_or_default(), Way::Computer) {
        page(
            StatusCode::OK,
            "You can close this window",
            "zerohead has the answer. Go back to it to see whether the app is connected.",
        )
    } else {
        page(
            StatusCode::BAD_REQUEST,
            "This page is no longer open",
            "Go back to zerohead. If the app is not connected there, start the sign-in again.",
        )
    }
}

/// Takes the browser's answer. `false` when no sign-in waits for it, or it came another way than
/// it was sent. The rest happens on a task of its own.
pub(crate) fn answer(state: &AppState, query: &str, way: Way) -> bool {
    if query.len() > 8192 {
        return false;
    }
    let Some(answer) = zc::SignInAnswer::read(query) else {
        return false;
    };
    let hash = zc::state_hash(&answer.state);
    let taken = {
        let mut kept = state.app_sign_ins.kept();
        kept.iter_mut()
            .find(|kept| {
                kept.shown.state == AppSignInState::Waiting
                    && kept.shown.ends_at > now_ms()
                    && kept
                        .pending
                        .as_ref()
                        .is_some_and(|p| p.way == way && p.secrets.state_hash() == hash)
            })
            .and_then(|kept| {
                Some((
                    kept.company_id.clone(),
                    kept.shown.clone(),
                    kept.pending.take()?,
                ))
            })
    };
    let Some((company_id, shown, pending)) = taken else {
        return false;
    };
    let state = state.clone();
    tokio::spawn(async move {
        let Some(app) = zc::app(&shown.app_id) else {
            return;
        };
        let id = shown.id.clone();
        let work = state.clone();
        // On a task of its own, so that a panic in it is an outcome too and no cancel waits for
        // one that will never come.
        let outcome = tokio::spawn(async move {
            finish(&work, &company_id, &shown.id, app, pending, answer).await
        })
        .await
        .unwrap_or_else(|error| {
            tracing::error!(app = app.id, %error, "finishing a sign-in panicked");
            Err((AppSignInState::Failed, FAILED_HERE.to_owned()))
        });
        publish(&state, state.app_sign_ins.conclude(&id, outcome));
    });
    true
}

type NotFinished = (AppSignInState, String);

async fn finish(
    state: &AppState,
    company_id: &CompanyId,
    id: &AppSignInId,
    app: &'static zc::App,
    pending: Pending,
    answer: zc::SignInAnswer,
) -> Result<ConnectorId, NotFinished> {
    let failed = |problem: zc::SignInProblem| {
        tracing::warn!(app = app.id, %problem, "a sign-in did not finish");
        (AppSignInState::Failed, problem.words(app.name))
    };
    let here = |what: &'static str| {
        move |error: String| {
            tracing::error!(app = app.id, %error, "{what}");
            (AppSignInState::Failed, FAILED_HERE.to_owned())
        }
    };
    let Some(code) = answer.code(&pending.server).map_err(failed)? else {
        return Err((
            AppSignInState::Refused,
            format!(
                "Nothing was changed, because access was not allowed in {}.",
                app.name
            ),
        ));
    };
    let sign_in = state.connectors.gateway.sign_in();
    let (tokens, account) = sign_in
        .exchange(
            &pending.server,
            &pending.client,
            &pending.secrets,
            code,
            &pending.return_url,
        )
        .await
        .map_err(failed)?;
    let undo = |tokens: zc::SignedIn| {
        let (sign_in, server) = (sign_in.clone(), pending.server.clone());
        tokio::spawn(async move { sign_in.revoke(&server, &tokens).await });
    };

    // What the app offers this account, asked once with the new tokens.
    let connector_id = pending.again.clone().unwrap_or_else(ConnectorId::new);
    let address = sign_in.address(app);
    let asked = asking(&connector_id, app, &address, &tokens)
        .map_err(here("the tokens of an app cannot be used"))?;
    let cancel = state.shutdown.child_token();
    let catalog = match state.connectors.gateway.inspect(&asked, &cancel).await {
        Ok(catalog) => Some(catalog),
        // One that was connected before keeps its tools, and is asked again when it is used.
        Err(_) if pending.again.is_some() => None,
        Err(failure) => {
            tracing::warn!(app = app.id, detail = %failure.detail, "an app did not list its tools");
            undo(tokens);
            return Err((
                AppSignInState::Failed,
                format!(
                    "You signed in, but {} did not say what it can do. Start the sign-in again.",
                    app.name
                ),
            ));
        }
    };
    // The lock first: a renewal may hold it for a while, and the owner may still cancel then.
    let lock = state.app_sign_ins.lock_of(&connector_id);
    let _one = lock.lock().await;
    // From here on it is stored or it fails. One that was ended meanwhile connects nothing behind
    // the owner's back.
    if !state.app_sign_ins.claim(id) {
        undo(tokens);
        return Err((AppSignInState::Ended, CANCELLED.to_owned()));
    }
    let (saving, company, again) = (state.clone(), company_id.clone(), pending.again.is_some());
    let (kept, server, new_id) = (tokens.clone(), pending.server.clone(), connector_id.clone());
    let saved = tokio::task::spawn_blocking(move || {
        save(
            &saving, &company, &new_id, app, &address, again, &kept, &server, account, catalog,
        )
    })
    .await;
    let connector = match saved {
        Ok(Ok(connector)) => connector,
        // `save` fails only when nothing was stored, so nobody uses these.
        Ok(Err(error)) => {
            undo(tokens);
            return Err(here("a sign-in could not be stored")(error));
        }
        // It may have been stored before it panicked, so the tokens are left alone.
        Err(error) => return Err(here("storing a sign-in panicked")(error.to_string())),
    };
    let event = if again {
        Event::ConnectorUpdated { connector }
    } else {
        Event::ConnectorCreated { connector }
    };
    state.engine.publish(company_id, event);
    Ok(connector_id)
}

/// The connector as it is asked for its tools before it is stored.
fn asking(
    id: &ConnectorId,
    app: &zc::App,
    address: &str,
    tokens: &zc::SignedIn,
) -> Result<zc::Connector, String> {
    let config = zc::ConnectorConfig {
        id: id.to_string(),
        slug: app.id.to_owned(),
        name: app.name.to_owned(),
        url: address.to_owned(),
        auth: zc::AuthScheme::Bearer,
        headers: Default::default(),
        enabled: true,
        approval: zc::ApprovalRule::Always,
        disabled_tools: BTreeSet::new(),
        known_tools: None,
    };
    zc::Connector::signed_in(config, tokens.access(), None).map_err(|error| error.to_string())
}

/// Whether a tool only reads: the app's own word, or its name when the app says nothing.
pub(crate) fn reads(tool: &zc::CatalogTool) -> bool {
    tool.read_hint.unwrap_or_else(|| is_read_only(&tool.name))
}

/// Stores the connector and its sign-in together. An error means that nothing was stored.
#[allow(clippy::too_many_arguments)]
fn save(
    state: &AppState,
    company_id: &CompanyId,
    id: &ConnectorId,
    app: &zc::App,
    address: &str,
    again: bool,
    tokens: &zc::SignedIn,
    server: &zc::SignInServer,
    account: Option<String>,
    catalog: Option<zc::Catalog>,
) -> Result<Connector, String> {
    let words = |error: zerohead_store::StoreError| error.to_string();
    let db = state.store.company(company_id).map_err(words)?;
    let key = state.connectors.key().map_err(|error| error.message)?;
    let new = NewSignIn {
        app_id: app.id.to_owned(),
        account,
        server: serde_json::to_string(server).map_err(|error| error.to_string())?,
        sealed: tokens
            .seal(&key, &[company_id.as_str(), id.as_str()])
            .map_err(|error| error.to_string())?,
        free_calls_per_day: app.free_calls_per_day,
    };
    let (tools, stored) = offered(catalog.as_ref(), app.free_calls_per_day.is_some());
    let connector = if again {
        // What the app did not say changes nothing about its tools.
        let tools = catalog.is_some().then_some(&tools);
        db.sign_in_again(id, &new, tools, stored.as_deref())
            .map_err(words)?
    } else {
        let taken = db.list_connectors().map_err(words)?;
        let slugs: Vec<String> = taken.iter().map(|c| c.slug.clone()).collect();
        let slug = crate::composio::pick_unique_slug(None, app.id, &slugs)
            .map_err(|failure| failure.0.message)?;
        // A second account of the same app is told apart by a number, until the owner names it.
        let name = (1..)
            .map(|n| match n {
                1 => app.name.to_owned(),
                n => format!("{} {n}", app.name),
            })
            .find(|name| !taken.iter().any(|c| c.name == *name))
            .unwrap_or_else(|| app.name.to_owned());
        let reading: BTreeSet<String> = catalog
            .iter()
            .flat_map(|catalog| &catalog.tools)
            .filter(|tool| reads(tool))
            .map(|tool| tool.name.clone())
            .collect();
        db.create_signed_in_connector(
            NewConnector {
                id: id.clone(),
                slug,
                name,
                url: address.to_owned(),
                auth: ConnectorAuth::Bearer,
                headers: Default::default(),
                enabled: true,
                approval: if reading.is_empty() {
                    ConnectorApproval::Always
                } else {
                    ConnectorApproval::AllExcept(reading)
                },
                preset: None,
                sealed: None,
            },
            &new,
            &tools,
            stored.as_deref(),
        )
        .map_err(words)?
    };
    let action = if again {
        "connector.signed_in"
    } else {
        "connector.created"
    };
    crate::connectors::log_activity(
        &db,
        action,
        id,
        json!({"slug": connector.slug, "app": app.id}),
    );
    Ok(connector)
}

/// The names of what an app offers, and the whole of it as stored for one that counts calls.
fn offered(catalog: Option<&zc::Catalog>, counts: bool) -> (BTreeSet<String>, Option<String>) {
    let names = catalog
        .iter()
        .flat_map(|catalog| &catalog.tools)
        .map(|tool| tool.name.clone())
        .collect();
    let stored = catalog
        .filter(|_| counts)
        .and_then(|catalog| serde_json::to_string(catalog).ok());
    (names, stored)
}

// Keeping it signed in

/// A connector the owner signed in to, as the gateway uses it. One that cannot be used right now
/// says why and contacts nobody.
pub(crate) fn open(
    runtime: &ConnectorRuntime,
    company_id: &CompanyId,
    stored: &StoredConnector,
    mut config: zc::ConnectorConfig,
) -> Result<zc::Connector, String> {
    let (Some(sign_in), Some(shown)) = (&stored.sign_in, &stored.connector.sign_in) else {
        return Err("it was not signed in to".to_owned());
    };
    config.known_tools = Some(sign_in.known_tools.clone());
    let key = runtime.key().map_err(|error| error.message)?;
    let context = [company_id.as_str(), stored.connector.id.as_str()];
    let tokens = zc::SignedIn::open(&key, &context, &sign_in.sealed)
        .map_err(|_| "its sign-in cannot be opened".to_owned())?;
    let catalog = sign_in
        .catalog
        .as_deref()
        .and_then(|text| serde_json::from_str::<zc::Catalog>(text).ok())
        .map(Arc::new);
    let name = config.name.clone();
    let connector = zc::Connector::signed_in(config, tokens.access(), catalog)
        .map_err(|error| error.to_string())?;
    if shown.needs_sign_in {
        return Ok(connector.out_of_use(zc::Failure::unavailable(
            zc::FailureKind::Unauthorized,
            format!(
                "{name} is signed out. The owner has been asked to sign in again. Do not try \
                 again in this run"
            ),
        )));
    }
    if tokens.ends_within(Duration::ZERO, now_ms()) {
        // A call renews it. An app that counts calls is not asked for its tools before that.
        return Ok(connector.resting(zc::Failure::unavailable(
            zc::FailureKind::Unreachable,
            format!("{name} could not be reached to renew the sign-in. Try again in a few minutes"),
        )));
    }
    Ok(connector)
}

/// Why a sign-in is looked after.
enum Look {
    /// It is about to be used.
    Use,
    /// The app just turned this connector's token away.
    Refused(Box<zc::Connector>),
    /// Its stored tools are about to be listed. The app is not asked for anything, and a sign-in
    /// that no call could bring back is over: no agent would see it to find that out.
    Listed,
}

/// Makes sure the connector's access token lasts, before it is used. With `refused`, the app
/// just turned that connector's token away. Does nothing for one with a pasted key.
pub(crate) async fn keep_signed_in(
    state: &AppState,
    company_id: &CompanyId,
    id: &ConnectorId,
    refused: Option<zc::Connector>,
) {
    look_after(
        state,
        company_id,
        id,
        refused.map_or(Look::Use, |used| Look::Refused(Box::new(used))),
    )
    .await;
}

/// The work is on a task of its own: a caller that gives up does not leave a renewal half done.
async fn look_after(state: &AppState, company_id: &CompanyId, id: &ConnectorId, why: Look) {
    let (state, company_id, id) = (state.clone(), company_id.clone(), id.clone());
    let done = tokio::spawn(async move {
        let lock = state.app_sign_ins.lock_of(&id);
        // Whoever comes second finds the new token stored and has nothing to do.
        let _one = lock.lock().await;
        if let Err(error) = renew(&state, &company_id, &id, why).await {
            tracing::error!(connector = %id, %error, "a sign-in could not be looked after");
        }
    })
    .await;
    if let Err(error) = done {
        tracing::error!(%error, "renewing a sign-in panicked");
    }
}

/// On a blocking thread, with the store's errors as text.
async fn stored<T: Send + 'static>(
    store: &Arc<Store>,
    company_id: &CompanyId,
    work: impl FnOnce(&zerohead_store::CompanyDb) -> zerohead_store::Result<T> + Send + 'static,
) -> Result<T, String> {
    let (store, company_id) = (store.clone(), company_id.clone());
    tokio::task::spawn_blocking(move || {
        store
            .company(&company_id)
            .and_then(|db| work(&db))
            .map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| error.to_string())?
}

async fn renew(
    state: &AppState,
    company_id: &CompanyId,
    id: &ConnectorId,
    why: Look,
) -> Result<(), String> {
    let wanted = id.clone();
    let found = stored(&state.store, company_id, move |db| {
        db.get_stored_connector(&wanted)
    })
    .await?;
    let (Some(kept), Some(shown)) = (found.sign_in, found.connector.sign_in) else {
        return Ok(());
    };
    if shown.needs_sign_in {
        return Ok(());
    }
    let key = state.connectors.key().map_err(|error| error.message)?;
    let context = [company_id.as_str(), id.as_str()];
    let tokens = zc::SignedIn::open(&key, &context, &kept.sealed)
        .map_err(|_| "its sign-in cannot be opened".to_owned())?;
    let was_refused = match &why {
        // Another run renewed it in between.
        Look::Refused(used) if !used.carries(&tokens.access()) => return Ok(()),
        Look::Refused(_) => true,
        Look::Use | Look::Listed => false,
    };
    if !was_refused && !tokens.ends_within(RENEW_BEFORE, now_ms()) {
        return Ok(());
    }
    // A new token the app turns away at once would be renewed again and again.
    let hopeless = was_refused && kept.unproven;
    // The answer to an earlier renewal was lost, and the refresh token may be used up with it.
    // An app that sees it twice takes it for stolen.
    let lost = kept.renewing;
    if hopeless || lost {
        return end(state, company_id, id).await;
    }
    if !tokens.can_renew() {
        if was_refused || tokens.ends_within(Duration::ZERO, now_ms()) {
            return end(state, company_id, id).await;
        }
        return Ok(());
    }
    if matches!(why, Look::Listed) {
        return Ok(());
    }
    let server: zc::SignInServer =
        serde_json::from_str(&kept.server).map_err(|error| error.to_string())?;
    let client = state.connectors.gateway.sign_in();
    if let Err(problem) = client.unchanged(&found.connector.url, &server).await {
        tracing::warn!(connector = %id, %problem, "a sign-in was not renewed");
        if problem.is_temporary() {
            return Ok(());
        }
        return end(state, company_id, id).await;
    }
    let marking = id.clone();
    if !stored(&state.store, company_id, move |db| {
        db.begin_renewal(&marking)
    })
    .await?
    {
        return Ok(());
    }
    match client.renew(&server, &tokens).await {
        Ok(new) => {
            // Stored before anything uses it. When this fails, the mark stays and the next
            // renewal ends the sign-in.
            let sealed = new
                .seal(&key, &context)
                .map_err(|error| error.to_string())?;
            let saving = id.clone();
            let kept = stored(&state.store, company_id, move |db| {
                db.store_renewal(&saving, &sealed, was_refused)
            })
            .await?;
            if !kept {
                // The connector is gone, so nobody will ever use or end these.
                client.revoke(&server, &new).await;
            }
            Ok(())
        }
        // The app may have used the refresh token up. Sending it again could be taken for theft,
        // so this is as good as a lost one.
        Err(problem) if problem.may_have_arrived() => {
            tracing::warn!(connector = %id, %problem, "the answer to a renewal was lost");
            end(state, company_id, id).await
        }
        Err(problem) if problem.is_temporary() => {
            tracing::warn!(connector = %id, %problem, "a sign-in was not renewed");
            let dropping = id.clone();
            stored(&state.store, company_id, move |db| {
                db.drop_renewal(&dropping)
            })
            .await
        }
        Err(problem) => {
            tracing::warn!(connector = %id, %problem, "an app ended a sign-in");
            // The app may have forgotten who zerohead is. The next sign-in introduces it again.
            let (store, setting) = (state.store.clone(), client_setting(&server.issuer));
            let _ = tokio::task::spawn_blocking(move || {
                if store.get_setting(&setting)?.is_some() {
                    store.set_setting(&setting, "")?;
                }
                Ok::<_, zerohead_store::StoreError>(())
            })
            .await;
            end(state, company_id, id).await
        }
    }
}

/// The sign-in is over. The owner is told once, and nothing tries again by itself.
async fn end(state: &AppState, company_id: &CompanyId, id: &ConnectorId) -> Result<(), String> {
    let ending = id.clone();
    let ended = stored(&state.store, company_id, move |db| {
        let ended = db.end_sign_in(&ending)?;
        if let Some(connector) = &ended {
            db.add_activity(
                &Actor::System,
                "connector.signed_out",
                "connector",
                connector.id.as_str(),
                json!({"slug": connector.slug}),
            )?;
        }
        Ok(ended)
    })
    .await?;
    if let Some(connector) = ended {
        state
            .engine
            .publish(company_id, Event::ConnectorUpdated { connector });
    }
    Ok(())
}

/// The tokens `used` carries worked. Says nothing of newer ones, which may be another account's.
pub(crate) async fn prove(
    state: &AppState,
    company_id: &CompanyId,
    used: &zc::Connector,
) -> Result<(), String> {
    let key = state.connectors.key().map_err(|error| error.message)?;
    let (company, used) = (company_id.clone(), used.clone());
    stored(&state.store, company_id, move |db| {
        let id = ConnectorId::from(used.config().id.clone());
        let Some(kept) = db.get_stored_connector(&id)?.sign_in else {
            return Ok(());
        };
        let context = [company.as_str(), id.as_str()];
        let worked = kept.unproven
            && zc::SignedIn::open(&key, &context, &kept.sealed)
                .is_ok_and(|tokens| used.carries(&tokens.access()));
        if worked {
            db.prove_sign_in(&id, &kept.sealed)?;
        }
        Ok(())
    })
    .await
}

/// Takes in what a connector's app offered under the sign-in of `signed_in_at`, and tells the
/// owner's screens when a tool is new.
pub(crate) async fn learn(
    state: &AppState,
    company_id: &CompanyId,
    used: &zc::Connector,
    signed_in_at: i64,
    counts: bool,
    catalog: &zc::Catalog,
) -> Result<(), String> {
    prove(state, company_id, used).await?;
    let (tools, whole) = offered(Some(catalog), counts);
    let id = ConnectorId::from(used.config().id.clone());
    let changed = stored(&state.store, company_id, move |db| {
        db.learn_tools(&id, signed_in_at, &tools, whole.as_deref())
    })
    .await?;
    if let Some(connector) = changed {
        state
            .engine
            .publish(company_id, Event::ConnectorUpdated { connector });
    }
    Ok(())
}

/// Removes a connector. Under its lock, so that no renewal and no new sign-in is on its way: the
/// tokens that are given back are the last ones there are.
pub(crate) async fn remove(state: &AppState, p: ConnectorsDeleteParams) -> Outcome<Empty> {
    let lock = state.app_sign_ins.lock_of(&p.connector_id);
    let _one = lock.lock().await;
    let removing = state.clone();
    crate::composio::blocking(move || crate::connectors::delete(&removing, p)).await
}

/// The connector is gone: its waiting sign-ins end, and the app is told that the tokens are not
/// needed any more. Best effort, on a task of its own.
pub(crate) fn forget(state: &AppState, company_id: &CompanyId, stored: &StoredConnector) {
    let id = &stored.connector.id;
    let waiting: Vec<AppSignInId> = state
        .app_sign_ins
        .kept()
        .iter()
        .filter(|kept| kept.shown.connector_id.as_ref() == Some(id))
        .map(|kept| kept.shown.id.clone())
        .collect();
    for waiting in waiting {
        publish(state, state.app_sign_ins.end(&waiting, CANCELLED));
    }
    let (Some(sign_in), Ok(key)) = (&stored.sign_in, state.connectors.key()) else {
        return;
    };
    let context = [company_id.as_str(), id.as_str()];
    let (Ok(tokens), Ok(server)) = (
        zc::SignedIn::open(&key, &context, &sign_in.sealed),
        serde_json::from_str::<zc::SignInServer>(&sign_in.server),
    ) else {
        return;
    };
    let client = state.connectors.gateway.sign_in();
    tokio::spawn(async move { client.revoke(&server, &tokens).await });
}

/// The sign-ins behind an agent's tool list, looked after at the same time. `ids` are asked for
/// their tools, `rest` show what was stored. Gives up waiting (not renewing) at the end of
/// `budget`.
pub(crate) async fn keep_listed(
    state: &AppState,
    company_id: &CompanyId,
    ids: &[ConnectorId],
    rest: &[ConnectorId],
    budget: Duration,
    cancel: &CancellationToken,
) {
    let used = ids.iter().map(|id| (id, Look::Use));
    let listed = rest.iter().map(|id| (id, Look::Listed));
    let all = futures_util::future::join_all(
        used.chain(listed)
            .map(|(id, why)| look_after(state, company_id, id, why)),
    );
    tokio::select! {
        () = cancel.cancelled() => {}
        _ = tokio::time::timeout(budget, all) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn waiting(company_id: &CompanyId, app: &str) -> Kept {
        Kept {
            company_id: company_id.clone(),
            shown: AppSignIn {
                id: AppSignInId::new(),
                app_id: app.to_owned(),
                connector_id: None,
                state: AppSignInState::Waiting,
                url: None,
                only_on_computer: true,
                ends_at: i64::MAX,
                reason: None,
            },
            pending: None,
            committing: false,
        }
    }

    #[test]
    fn of_many_starts_at_once_one_is_left() {
        let (all, company) = (AppSignIns::new(), CompanyId::new());
        let other = waiting(&company, "notion");
        assert!(all.begin(other).0);
        let gate = std::sync::Barrier::new(8);
        let ended: usize = std::thread::scope(|scope| {
            let starts: Vec<_> = (0..8)
                .map(|_| {
                    scope.spawn(|| {
                        gate.wait();
                        (0..200)
                            .map(|_| all.begin(waiting(&company, "linear")).1.len())
                            .sum::<usize>()
                    })
                })
                .collect();
            starts.into_iter().map(|start| start.join().unwrap()).sum()
        });
        assert_eq!(ended, 8 * 200 - 1);
        let left = all.kept().iter().filter(|kept| kept.waits()).count();
        assert_eq!(left, 2, "the newest of each app");
        assert!(all.kept().len() <= MAX_KEPT);
    }

    #[test]
    fn what_is_being_stored_is_ended_by_its_outcome_alone() {
        let (all, company) = (AppSignIns::new(), CompanyId::new());
        let first = waiting(&company, "linear");
        let id = first.shown.id.clone();
        all.begin(first);
        assert!(all.claim(&id) && !all.claim(&id));
        assert!(all.end(&id, TIMED_OUT).is_none());
        assert!(all.begin(waiting(&company, "linear")).1.is_empty());
        let connector = ConnectorId::new();
        let (_, over) = all.conclude(&id, Ok(connector.clone())).unwrap();
        assert_eq!(over.state, AppSignInState::Connected);
        assert_eq!(over.connector_id, Some(connector));

        // Ended first, so nothing may be stored and no outcome is told.
        let second = waiting(&company, "granola");
        let id = second.shown.id.clone();
        all.begin(second);
        assert!(all.end(&id, CANCELLED).is_some());
        assert!(!all.claim(&id));
        assert!(all.conclude(&id, Ok(ConnectorId::new())).is_none());
    }
}
