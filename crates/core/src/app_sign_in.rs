//! Signing in to an app from zerohead (`plan/52`): the apps zerohead can sign in to by itself,
//! one sign-in on its way, and what a signed-in connector says about its account. No type here
//! carries a token, a code or the secret half of a sign-in.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::ids::{AppSignInId, CompanyId, ConnectorId};

/// How long the owner has to finish in the browser: ten minutes.
pub const APP_SIGN_IN_TTL_MS: i64 = 10 * 60 * 1000;

/// Where one sign-in is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum AppSignInState {
    /// The page is open to be used, or its answer is being checked.
    Waiting,
    /// The app is connected. `connector_id` is its connector.
    Connected,
    /// The owner said no on the app's page.
    Refused,
    /// It ran out, was cancelled, or zerohead was restarted.
    Ended,
    /// Something went wrong. `reason` says what.
    Failed,
}

/// One sign-in, started by a press. It belongs to one company and works once.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, optional_fields)]
pub struct AppSignIn {
    pub id: AppSignInId,
    /// The app, as in [`SignInApp::id`].
    pub app_id: String,
    /// The connector being signed in to again, or the new one once `state` is `connected`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connector_id: Option<ConnectorId>,
    pub state: AppSignInState,
    /// The app's page, to open as a normal link in a new window. Only while `waiting`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// The page has to be opened in a browser on the computer that runs zerohead. False when any
    /// browser will do.
    pub only_on_computer: bool,
    /// Unix milliseconds.
    pub ends_at: i64,
    /// Why it was refused, ended or failed: one or two plain sentences for the owner.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// An app zerohead can sign in to by itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, optional_fields)]
pub struct SignInApp {
    /// `linear`, `clickup`, `notion` or `granola`.
    pub id: String,
    pub name: String,
    /// One line on what the app gives.
    pub summary: String,
    /// What the bots will be able to do, one plain sentence each.
    pub can: Vec<String>,
    /// Something to know before connecting, such as a daily limit of the app.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// This company's connectors that were made by signing in to this app.
    pub connector_ids: Vec<ConnectorId>,
    /// The sign-in that is waiting for this app, so a reloaded page can go on with it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sign_in: Option<AppSignIn>,
}

/// On a [`Connector`](crate::Connector) that was signed in to, and only there: a connector with
/// a pasted key has none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, optional_fields)]
pub struct ConnectorSignIn {
    /// As in [`SignInApp::id`].
    pub app_id: String,
    /// The account or workspace, when the app says it. The app's words: show as plain text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// The sign-in ended. Nobody can use the connector until the owner signs in again.
    pub needs_sign_in: bool,
    /// When the owner last signed in. Unix milliseconds.
    pub signed_in_at: i64,
    /// Calls made in the last 24 hours, only for an app that limits them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub calls_last_day: Option<i64>,
    /// How many calls the app allows in 24 hours on its free plan, only for an app that limits
    /// them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub free_calls_per_day: Option<i64>,
}

// Method params and results.

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AppSignInAppsParams {
    pub company_id: CompanyId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, optional_fields)]
pub struct AppSignInAppsResult {
    pub apps: Vec<SignInApp>,
    /// Why a sign-in cannot be started from this device, and what to do about it. Left out when
    /// it can.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unavailable: Option<String>,
}

/// Exactly one of the two: an app for a new connection, or a connector to sign in to again. A
/// sign-in that is waiting for the same thing ends.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, optional_fields)]
pub struct AppSignInStartParams {
    pub company_id: CompanyId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connector_id: Option<ConnectorId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AppSignInParams {
    pub company_id: CompanyId,
    pub sign_in_id: AppSignInId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AppSignInResult {
    pub sign_in: AppSignIn,
}
