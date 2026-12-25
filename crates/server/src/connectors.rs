//! Connectors: the owner's methods on `/ws` and the agents' side of them on `/mcp`.
//!
//! The crate `zerohead-connectors` does the talking to outside servers under zerohead's rules.
//! This module holds what it leaves to the server: the database, the key that seals
//! credentials, the owner's methods, the approval of a call that needs one, and the record of
//! every call.
//!
//! A credential is typed once, sealed under the install's key and never read back out except
//! to build a connection. Nothing here puts one in an answer, an event, a log line or a
//! record.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;
use zerohead_connectors as zc;
use zerohead_core::rpc::Empty;
use zerohead_core::{
    Actor, ApprovalId, CompanyId, Connector, ConnectorApproval, ConnectorAuth, ConnectorCall,
    ConnectorCallStatus, ConnectorGrantResult, ConnectorGrantScope, ConnectorId, ConnectorKind,
    ConnectorPreset, ConnectorPresetServer, ConnectorPresetStatus, ConnectorResult,
    ConnectorSkippedTool, ConnectorTestError, ConnectorTestResult, ConnectorToolInfo,
    ConnectorsCallsParams, ConnectorsCallsResult, ConnectorsCreateParams, ConnectorsDeleteParams,
    ConnectorsGrantParams, ConnectorsGrantsParams, ConnectorsGrantsResult, ConnectorsListParams,
    ConnectorsListResult, ConnectorsPresetsResult, ConnectorsRevokeParams,
    ConnectorsSetToolApprovalParams, ConnectorsTestParams, ConnectorsUpdateParams, Credential,
    Event, RpcError, enum_str,
};
use zerohead_engine::action_policy::{self, ActionPolicyInput, PolicyOutcome};
use zerohead_engine::memory::MemoryScope;
use zerohead_engine::{ApprovalAsk, EngineError, RunContext};
use zerohead_store::{
    AskedWork, CompanyDb, ConnectorPatch, ExternalRequest, NewConnector, NewConnectorCall, Store,
    StoredConnector,
};

use crate::AppState;
use crate::rpc::{Failure, Outcome};

const KEY_FILE: &str = "connector.key";
/// How long `tools/list` waits for the granted connectors in all. A connector that has not
/// answered by then is left out of that listing (the others are kept), so one slow server
/// cannot make an agent CLI give up on zerohead's own tools.
pub(crate) const LISTING_BUDGET: std::time::Duration = std::time::Duration::from_secs(5);
const MAX_CALLS_PAGE: u32 = 500;
const DEFAULT_CALLS_PAGE: u32 = 50;

/// What the owner is told who changes how a signed-in connector connects.
const SIGNED_IN: &str = "you signed in to this app, so there is no key or address to change; sign \
    in again instead";

/// What an agent is told when a call has to wait for the owner.
const WAITING: &str = "This call needs the owner's approval, so it has not been made. Stop and \
    wait for the owner. When they approve it you are run again and given the approval's ID; \
    then run the call with approval_run and that ID, once.";

/// The gateway to outside servers, and the key that seals credentials.
pub(crate) struct ConnectorRuntime {
    pub(crate) gateway: zc::Gateway,
    key_path: PathBuf,
    /// Loaded on first use, so an install that never adds a credential never has a key file.
    key: Mutex<Option<Arc<zc::SecretKey>>>,
}

impl ConnectorRuntime {
    pub(crate) fn new(home: &Path, limits: zc::Limits) -> Result<Self, String> {
        let gateway = zc::Gateway::new(limits).map_err(|error| error.to_string())?;
        Ok(Self {
            gateway,
            key_path: home.join(KEY_FILE),
            key: Mutex::new(None),
        })
    }

    #[cfg(feature = "test-composio")]
    pub(crate) fn with_composio_base_url(
        home: &Path,
        limits: zc::Limits,
        composio_base_url: String,
    ) -> Result<Self, String> {
        let gateway = zc::Gateway::with_composio_base_url(limits, composio_base_url)
            .map_err(|error| error.to_string())?;
        Ok(Self {
            gateway,
            key_path: home.join(KEY_FILE),
            key: Mutex::new(None),
        })
    }

    #[cfg(feature = "test-app-sign-in")]
    pub(crate) fn with_app_standin(
        home: &Path,
        limits: zc::Limits,
        address: String,
    ) -> Result<Self, String> {
        let gateway =
            zc::Gateway::with_app_standin(limits, address).map_err(|error| error.to_string())?;
        Ok(Self {
            gateway,
            key_path: home.join(KEY_FILE),
            key: Mutex::new(None),
        })
    }

    /// The sealing key, created private to the user the first time it is needed. A damaged
    /// file is an error, never a reason to make a new key.
    pub(crate) fn key(&self) -> Result<Arc<zc::SecretKey>, RpcError> {
        let mut slot = self.key.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(key) = slot.as_ref() {
            return Ok(key.clone());
        }
        match zc::SecretKey::load_or_create(&self.key_path) {
            Ok(key) => {
                let key = Arc::new(key);
                *slot = Some(key.clone());
                Ok(key)
            }
            Err(error) => {
                tracing::error!(%error, "the connector key could not be read or created");
                Err(RpcError::internal(
                    "the key that protects connector credentials could not be read; see the \
                     server's log",
                ))
            }
        }
    }

    /// The connector as the gateway uses it, with its credential opened.
    pub(crate) fn open(
        &self,
        store: &Store,
        company_id: &CompanyId,
        stored: &StoredConnector,
    ) -> Result<zc::Connector, String> {
        let connector = &stored.connector;
        if connector.kind == ConnectorKind::Composio {
            let comp = connector
                .composio
                .as_ref()
                .ok_or_else(|| "missing Composio toolkit details".to_owned())?;
            if comp.user_id.as_deref() == Some(zc::CLI_USER_ID) {
                let target = zc::ComposioTarget {
                    toolkit: comp.toolkit.clone(),
                    version: comp.version.clone(),
                    user_id: zc::CLI_USER_ID.to_owned(),
                    connected_account_id: comp.account_id.clone(),
                };
                return zc::Connector::new_composio_cli(crate_config(connector), target)
                    .map_err(|error| error.to_string());
            }
            let api_key = crate::composio::open_api_key(store, self)
                .map_err(|e| e.message)?
                .ok_or_else(|| "no Composio API key is set".to_owned())?;
            let user_id = match comp
                .user_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                Some(u) => u.to_owned(),
                None if comp.imported => {
                    return Err(
                        "imported Composio connector is missing its account user_id".to_owned()
                    );
                }
                None => crate::composio::user_id_for_company(company_id),
            };
            let target = zc::ComposioTarget {
                toolkit: comp.toolkit.clone(),
                version: comp.version.clone(),
                user_id,
                connected_account_id: comp.account_id.clone(),
            };
            return zc::Connector::new_composio(crate_config(connector), target, api_key)
                .map_err(|error| error.to_string());
        }
        if connector.sign_in.is_some() {
            return crate::app_sign_in::open(self, company_id, stored, crate_config(connector));
        }
        let credential = match &stored.sealed {
            Some(sealed) => {
                let key = self.key().map_err(|error| error.message)?;
                let context = [company_id.as_str(), connector.id.as_str()];
                Some(
                    zc::open(&key, &context, sealed)
                        .map_err(|_| "its credential cannot be opened".to_owned())?,
                )
            }
            None => None,
        };
        zc::Connector::new(crate_config(connector), credential).map_err(|error| error.to_string())
    }

    /// Every connector and grant of the company as the gateway wants them. A connector that
    /// cannot be built (its credential cannot be opened, say) is left out, so it can be used
    /// by nobody until the owner fixes it. Always the whole company, even for an agent with
    /// no grant: the credentials of every connector are what a record's summary is redacted
    /// against.
    pub(crate) fn access(
        &self,
        store: &Store,
        company_id: &CompanyId,
        db: &CompanyDb,
    ) -> Result<zc::Access, String> {
        let mut connectors = Vec::new();
        for stored in db
            .list_stored_connectors()
            .map_err(|error| error.to_string())?
        {
            match self.open(store, company_id, &stored) {
                Ok(connector) => connectors.push(connector),
                Err(error) => tracing::warn!(
                    connector = %stored.connector.id,
                    %error,
                    "a connector is left out: it cannot be built"
                ),
            }
        }
        let grants = db
            .effective_connector_grants(None)
            .map_err(|error| error.to_string())?
            .into_iter()
            .map(|grant| zc::Grant {
                agent_id: grant.agent_id.to_string(),
                connector_id: grant.connector_id.to_string(),
                scope: crate_scope(&grant.scope),
            })
            .collect();
        let outside_calls_need_approval = db
            .company_settings()
            .map_err(|error| error.to_string())?
            .outside_calls_need_approval;
        zc::Access::new(connectors, grants)
            .map(|access| access.with_approval_required(outside_calls_need_approval))
            .map_err(|error| error.to_string())
    }
}

// The crate's own types and the wire types say the same things in the same JSON; these are the
// conversions between them.

fn crate_auth(auth: &ConnectorAuth) -> zc::AuthScheme {
    match auth {
        ConnectorAuth::None => zc::AuthScheme::None,
        ConnectorAuth::Bearer => zc::AuthScheme::Bearer,
        ConnectorAuth::Header { name } => zc::AuthScheme::Header { name: name.clone() },
    }
}

fn wire_auth(auth: &zc::AuthScheme) -> ConnectorAuth {
    match auth {
        zc::AuthScheme::None => ConnectorAuth::None,
        zc::AuthScheme::Bearer => ConnectorAuth::Bearer,
        zc::AuthScheme::Header { name } => ConnectorAuth::Header { name: name.clone() },
    }
}

fn crate_approval(rule: &ConnectorApproval) -> zc::ApprovalRule {
    match rule {
        ConnectorApproval::Always => zc::ApprovalRule::Always,
        ConnectorApproval::Never => zc::ApprovalRule::Never,
        ConnectorApproval::Only(tools) => zc::ApprovalRule::Only(tools.clone()),
        ConnectorApproval::AllExcept(tools) => zc::ApprovalRule::AllExcept(tools.clone()),
    }
}

fn wire_approval(rule: &zc::ApprovalRule) -> ConnectorApproval {
    match rule {
        zc::ApprovalRule::Always => ConnectorApproval::Always,
        zc::ApprovalRule::Never => ConnectorApproval::Never,
        zc::ApprovalRule::Only(tools) => ConnectorApproval::Only(tools.clone()),
        zc::ApprovalRule::AllExcept(tools) => ConnectorApproval::AllExcept(tools.clone()),
    }
}

fn crate_scope(scope: &ConnectorGrantScope) -> zc::GrantScope {
    match scope {
        ConnectorGrantScope::Connector => zc::GrantScope::Connector,
        ConnectorGrantScope::Tools(tools) => zc::GrantScope::Tools(tools.clone()),
    }
}

fn crate_config(connector: &Connector) -> zc::ConnectorConfig {
    zc::ConnectorConfig {
        id: connector.id.to_string(),
        slug: connector.slug.clone(),
        name: connector.name.clone(),
        url: connector.url.clone(),
        auth: crate_auth(&connector.auth),
        headers: connector.headers.clone(),
        enabled: connector.enabled,
        approval: crate_approval(&connector.approval),
        disabled_tools: connector.disabled_tools.clone(),
        known_tools: None,
    }
}

fn wire_preset(preset: zc::Preset) -> ConnectorPreset {
    ConnectorPreset {
        id: preset.id,
        name: preset.name,
        status: match preset.status {
            zc::PresetStatus::Ready => ConnectorPresetStatus::Ready,
            zc::PresetStatus::WaitingOnOauth => ConnectorPresetStatus::WaitingOnOauth,
        },
        status_note: preset.status_note,
        servers: preset
            .servers
            .into_iter()
            .map(|server| ConnectorPresetServer {
                slug: server.slug,
                name: server.name,
                url: server.url,
            })
            .collect(),
        auth: wire_auth(&preset.auth),
        credential: preset.credential,
        headers: preset.headers,
        read_tools: preset.read_tools,
        write_tools: preset.write_tools,
        docs: preset.docs,
        unconfirmed: preset.unconfirmed,
    }
}

fn invalid(message: impl Into<String>) -> Failure {
    RpcError::invalid(message).into()
}

/// A tool's name on an outside server: what the crate would accept to expose.
fn check_tool_name(tool: &str) -> Outcome<()> {
    let fine = !tool.is_empty()
        && tool.len() <= 64
        && tool
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-');
    if fine {
        Ok(())
    } else {
        Err(invalid(
            "a tool name is 1 to 64 letters, digits, `_` or `-`",
        ))
    }
}

/// Takes the credential out of a request's params before they are read as a typed struct. A
/// failed read of typed params quotes what it could not read, so the credential must not be in
/// there when it fails. It must be text.
pub(crate) fn take_credential(raw: &mut Value) -> Outcome<Option<Credential>> {
    let Some(map) = raw.as_object_mut() else {
        return Ok(None);
    };
    match map.remove("credential") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(Credential::new(text))),
        Some(_) => Err(invalid("the credential must be text")),
    }
}

fn require_company(state: &AppState, company_id: &CompanyId) -> Outcome<Arc<CompanyDb>> {
    Ok(state.store.company(company_id)?)
}

/// Writes the owner's change on the activity log. A log that cannot be written is logged and
/// does not undo the change.
pub(crate) fn log_activity(db: &CompanyDb, action: &str, connector: &ConnectorId, details: Value) {
    if let Err(error) = db.add_activity(
        &Actor::User,
        action,
        "connector",
        connector.as_str(),
        details,
    ) {
        tracing::error!(%error, "could not record a connector change");
    }
}

// The owner's methods

pub(crate) fn presets() -> Outcome<ConnectorsPresetsResult> {
    Ok(ConnectorsPresetsResult {
        presets: zc::presets().into_iter().map(wire_preset).collect(),
    })
}

pub(crate) fn list(state: &AppState, p: ConnectorsListParams) -> Outcome<ConnectorsListResult> {
    Ok(ConnectorsListResult {
        connectors: require_company(state, &p.company_id)?.list_connectors()?,
    })
}

pub(crate) fn create(
    state: &AppState,
    p: ConnectorsCreateParams,
    credential: Option<Credential>,
) -> Outcome<ConnectorResult> {
    let db = require_company(state, &p.company_id)?;
    let id = ConnectorId::new();
    let config = match &p.preset_id {
        Some(preset_id) => {
            if p.url.is_some() || p.auth.is_some() {
                return Err(invalid(
                    "a preset's address and authentication are fixed; leave them out",
                ));
            }
            let presets = zc::presets();
            let preset = presets
                .iter()
                .find(|preset| &preset.id == preset_id)
                .ok_or_else(|| invalid(format!("there is no preset `{preset_id}`")))?;
            if preset.status != zc::PresetStatus::Ready {
                return Err(invalid(format!(
                    "{} cannot be added as working in this version: {}",
                    preset.name, preset.status_note
                )));
            }
            let server = match &p.preset_server {
                Some(slug) => preset.servers.iter().find(|server| &server.slug == slug),
                None => preset.servers.first(),
            }
            .ok_or_else(|| invalid("that preset has no such server"))?;
            let mut config = preset.connector(server, id.to_string());
            if let Some(slug) = &p.slug {
                config.slug = slug.trim().to_owned();
            }
            if let Some(name) = &p.name {
                config.name = name.trim().to_owned();
            }
            if let Some(headers) = &p.headers {
                config.headers = headers.clone();
            }
            if let Some(approval) = &p.approval {
                config.approval = crate_approval(approval);
            }
            config
        }
        None => {
            if p.preset_server.is_some() {
                return Err(invalid("`preset_server` needs a `preset_id`"));
            }
            let (Some(slug), Some(name), Some(url)) = (&p.slug, &p.name, &p.url) else {
                return Err(invalid(
                    "a connector needs a short name, a name and an address",
                ));
            };
            zc::ConnectorConfig {
                id: id.to_string(),
                slug: slug.trim().to_owned(),
                name: name.trim().to_owned(),
                url: url.trim().to_owned(),
                auth: p.auth.as_ref().map(crate_auth).unwrap_or_default(),
                headers: p.headers.clone().unwrap_or_default(),
                enabled: true,
                approval: p.approval.as_ref().map(crate_approval).unwrap_or_default(),
                disabled_tools: BTreeSet::new(),
                known_tools: None,
            }
        }
    };
    // Checks everything: the short name, the address, the credential against the
    // authentication, the headers.
    let sealed = match credential {
        Some(credential) => Some(sealed_credential(
            state,
            &p.company_id,
            &config,
            credential,
        )?),
        None => {
            zc::Connector::new(config.clone(), None).map_err(|error| invalid(error.to_string()))?;
            None
        }
    };
    let connector = db.create_connector(NewConnector {
        id,
        slug: config.slug,
        name: config.name,
        url: config.url,
        auth: wire_auth(&config.auth),
        headers: config.headers,
        enabled: true,
        approval: wire_approval(&config.approval),
        preset: p.preset_id.clone(),
        sealed,
    })?;
    log_activity(
        &db,
        "connector.created",
        &connector.id,
        json!({"slug": connector.slug, "preset": connector.preset}),
    );
    state.engine.publish(
        &p.company_id,
        Event::ConnectorCreated {
            connector: connector.clone(),
        },
    );
    Ok(ConnectorResult { connector })
}

/// Checks the credential against the connector's settings, then seals it for storage under
/// the company and the connector.
fn sealed_credential(
    state: &AppState,
    company_id: &CompanyId,
    config: &zc::ConnectorConfig,
    credential: Credential,
) -> Outcome<String> {
    let text = credential.into_string();
    zc::Connector::new(config.clone(), Some(zc::Secret::new(text.clone())))
        .map_err(|error| invalid(error.to_string()))?;
    zc::seal(
        &*state.connectors.key()?,
        &[company_id.as_str(), config.id.as_str()],
        &zc::Secret::new(text),
    )
    .map_err(|error| {
        tracing::error!(%error, "a credential could not be sealed");
        RpcError::internal("the credential could not be stored").into()
    })
}

pub(crate) fn update(
    state: &AppState,
    p: ConnectorsUpdateParams,
    credential: Option<Credential>,
) -> Outcome<ConnectorResult> {
    let db = require_company(state, &p.company_id)?;
    let stored = db.get_stored_connector(&p.connector_id)?;
    let current = &stored.connector;
    let max_tools = state.connectors.gateway.limits().max_tools;
    let disabled_tools = match &p.disabled_tools {
        Some(tools) => {
            if tools.len() > max_tools {
                return Err(invalid(format!(
                    "disabled_tools cannot contain more than {max_tools} tools"
                )));
            }
            let mut set = BTreeSet::new();
            for tool in tools {
                check_tool_name(tool)?;
                set.insert(tool.clone());
            }
            if set.len() > max_tools {
                return Err(invalid(format!(
                    "disabled_tools cannot contain more than {max_tools} tools"
                )));
            }
            Some(set)
        }
        None => None,
    };
    if current.kind == ConnectorKind::Composio || current.sign_in.is_some() {
        if p.url.is_some() || p.auth.is_some() || p.headers.is_some() || credential.is_some() {
            return Err(invalid(if current.sign_in.is_some() {
                SIGNED_IN
            } else {
                "a Composio connector's address and authentication are managed through Composio"
            }));
        }
        let patch = ConnectorPatch {
            name: p.name.as_ref().map(|name| name.trim().to_owned()),
            enabled: p.enabled,
            approval: p.approval.clone(),
            disabled_tools: disabled_tools.clone(),
            ..ConnectorPatch::default()
        };
        let connector = db.update_connector(&p.connector_id, patch)?;
        let mut details = json!({"slug": connector.slug, "retired_approvals": false});
        if p.disabled_tools.is_some()
            && let Some(map) = details.as_object_mut()
        {
            map.insert(
                "disabled_tools_count".to_owned(),
                json!(connector.disabled_tools.len()),
            );
        }
        log_activity(&db, "connector.updated", &connector.id, details);
        state.engine.publish(
            &p.company_id,
            Event::ConnectorUpdated {
                connector: connector.clone(),
            },
        );
        return Ok(ConnectorResult { connector });
    }
    if current.preset.is_some() && (p.url.is_some() || p.auth.is_some()) {
        return Err(invalid(
            "a preset connector's address and authentication cannot be changed; add a custom \
             connector instead",
        ));
    }
    let mut next = current.clone();
    if let Some(name) = &p.name {
        next.name = name.trim().to_owned();
    }
    if let Some(url) = &p.url {
        next.url = url.trim().to_owned();
    }
    if let Some(auth) = &p.auth {
        next.auth = auth.clone();
    }
    if let Some(headers) = &p.headers {
        next.headers = headers.clone();
    }
    if let Some(enabled) = p.enabled {
        next.enabled = enabled;
    }
    if let Some(approval) = &p.approval {
        next.approval = approval.clone();
    }
    if let Some(disabled) = &disabled_tools {
        next.disabled_tools = disabled.clone();
    }
    let retire = next.url != current.url
        || next.auth != current.auth
        || next.headers != current.headers
        || credential.is_some();

    // The credential that goes with the new settings: the one just sent, else the one stored.
    // Moving to no authentication drops the stored one, and sending one then is a mistake.
    let sealed = match (credential, &next.auth) {
        (Some(_), ConnectorAuth::None) => {
            return Err(invalid(
                "this connector takes no credential; change its authentication first",
            ));
        }
        (None, ConnectorAuth::None) => {
            zc::Connector::new(crate_config(&next), None)
                .map_err(|error| invalid(error.to_string()))?;
            Some(None)
        }
        (Some(new), _) => Some(Some(sealed_credential(
            state,
            &p.company_id,
            &crate_config(&next),
            new,
        )?)),
        (None, _) => {
            // Everything but the credential changed: it must still fit what is stored.
            let probe = StoredConnector {
                connector: next.clone(),
                sealed: stored.sealed.clone(),
                composio_auth_config_id: stored.composio_auth_config_id.clone(),
                sign_in: None,
            };
            state
                .connectors
                .open(&state.store, &p.company_id, &probe)
                .map_err(invalid)?;
            None
        }
    };
    let patch = ConnectorPatch {
        name: p.name.as_ref().map(|name| name.trim().to_owned()),
        url: p.url.as_ref().map(|url| url.trim().to_owned()),
        auth: p.auth.clone(),
        headers: p.headers.clone(),
        enabled: p.enabled,
        approval: p.approval.clone(),
        disabled_tools,
        sealed,
        retire_approvals: retire,
    };
    let connector = db.update_connector(&p.connector_id, patch)?;
    let mut details = json!({"slug": connector.slug, "retired_approvals": retire});
    if p.disabled_tools.is_some()
        && let Some(map) = details.as_object_mut()
    {
        map.insert(
            "disabled_tools_count".to_owned(),
            json!(connector.disabled_tools.len()),
        );
    }
    log_activity(&db, "connector.updated", &connector.id, details);
    state.engine.publish(
        &p.company_id,
        Event::ConnectorUpdated {
            connector: connector.clone(),
        },
    );
    Ok(ConnectorResult { connector })
}

/// `connectors.set_credential` with its credential taken out (see [`take_credential`]).
#[derive(serde::Deserialize)]
pub(crate) struct SetCredentialTarget {
    company_id: CompanyId,
    connector_id: ConnectorId,
}

pub(crate) fn set_credential(
    state: &AppState,
    p: SetCredentialTarget,
    credential: Credential,
) -> Outcome<ConnectorResult> {
    let db = require_company(state, &p.company_id)?;
    let stored = db.get_stored_connector(&p.connector_id)?;
    if stored.connector.kind == ConnectorKind::Composio {
        return Err(invalid(
            "a Composio connector uses your Composio account; reconnect it instead",
        ));
    }
    if stored.connector.sign_in.is_some() {
        return Err(invalid(SIGNED_IN));
    }
    if stored.connector.auth == ConnectorAuth::None {
        return Err(invalid(
            "this connector takes no credential; change its authentication first",
        ));
    }
    let sealed = sealed_credential(
        state,
        &p.company_id,
        &crate_config(&stored.connector),
        credential,
    )?;
    let connector = db.update_connector(
        &p.connector_id,
        ConnectorPatch {
            sealed: Some(Some(sealed)),
            retire_approvals: true,
            ..ConnectorPatch::default()
        },
    )?;
    log_activity(
        &db,
        "connector.credential_replaced",
        &connector.id,
        json!({"slug": connector.slug}),
    );
    state.engine.publish(
        &p.company_id,
        Event::ConnectorUpdated {
            connector: connector.clone(),
        },
    );
    Ok(ConnectorResult { connector })
}

/// Only through [`crate::app_sign_in::remove`], which holds the connector's lock.
pub(crate) fn delete(state: &AppState, p: ConnectorsDeleteParams) -> Outcome<Empty> {
    let db = require_company(state, &p.company_id)?;
    let stored = db.get_stored_connector(&p.connector_id)?;
    let connector = &stored.connector;
    let mut remote_delete_skipped: Option<&'static str> = None;
    if connector.kind == ConnectorKind::Composio {
        state.composio.cancel_poll(&p.company_id, &p.connector_id);
        if let Some(account_id) = connector
            .composio
            .as_ref()
            .and_then(|c| c.account_id.clone())
        {
            if crate::composio_cli::is_cli_connector(connector) {
                let program = crate::composio_cli::program_of(state);
                let cancel = state.shutdown.child_token();
                tokio::spawn(async move {
                    if let Some(program) = program {
                        let cli = zc::ComposioCli::new(program);
                        let _ = cli.delete_account(&account_id, &cancel).await;
                    }
                });
            } else {
                match crate::composio::open_api_key(&state.store, &state.connectors) {
                    Ok(Some(api_key)) => {
                        let client = state.connectors.gateway.composio_client();
                        let cancel = state.shutdown.child_token();
                        let store = state.store.clone();
                        let company_id = p.company_id.clone();
                        let connector_id = p.connector_id.clone();
                        let slug = connector.slug.clone();
                        tokio::spawn(async move {
                            if let Err(err) = client
                                .delete_connected_account(&api_key, &account_id, &cancel)
                                .await
                            {
                                tracing::warn!(
                                    connector = %connector_id,
                                    kind = %enum_str(&err.kind),
                                    detail = %err.detail,
                                    "could not delete connected account at Composio when removing connector"
                                );
                                let detail = err.detail;
                                let _ = tokio::task::spawn_blocking(move || {
                                    if let Ok(db) = store.company(&company_id) {
                                        let _ = db.add_activity(
                                            &Actor::System,
                                            "composio.remote_delete_failed",
                                            "connector",
                                            connector_id.as_str(),
                                            json!({"slug": slug, "error": detail}),
                                        );
                                    }
                                })
                                .await;
                            }
                        });
                    }
                    Ok(None) => {
                        tracing::warn!(
                            connector = %p.connector_id,
                            "no Composio API key set; skipped deleting connected account at Composio when removing connector"
                        );
                        remote_delete_skipped = Some("no Composio API key is set");
                    }
                    Err(err) => {
                        tracing::warn!(
                            connector = %p.connector_id,
                            detail = %err.message,
                            "could not open Composio API key; skipped deleting connected account at Composio when removing connector"
                        );
                        remote_delete_skipped = Some("Composio API key could not be opened");
                    }
                }
            }
        }
    }
    db.delete_connector(&p.connector_id)?;
    crate::app_sign_in::forget(state, &p.company_id, &stored);
    let mut details = json!({"slug": connector.slug});
    if let Some(reason) = remote_delete_skipped {
        details["remote_deleted"] = Value::Bool(false);
        details["remote_error"] = Value::String(reason.to_owned());
    }
    log_activity(&db, "connector.deleted", &p.connector_id, details);
    state.engine.publish(
        &p.company_id,
        Event::ConnectorDeleted {
            connector_id: p.connector_id,
        },
    );
    Ok(Empty {})
}

pub(crate) fn set_tool_approval(
    state: &AppState,
    p: ConnectorsSetToolApprovalParams,
) -> Outcome<ConnectorResult> {
    check_tool_name(&p.tool)?;
    let db = require_company(state, &p.company_id)?;
    let current = db.get_connector(&p.connector_id)?;
    let approval = current.approval.with_tool(&p.tool, p.needs_approval);
    let connector = db.update_connector(
        &p.connector_id,
        ConnectorPatch {
            approval: Some(approval),
            ..ConnectorPatch::default()
        },
    )?;
    log_activity(
        &db,
        "connector.updated",
        &connector.id,
        json!({"slug": connector.slug, "tool": p.tool, "needs_approval": p.needs_approval}),
    );
    state.engine.publish(
        &p.company_id,
        Event::ConnectorUpdated {
            connector: connector.clone(),
        },
    );
    Ok(ConnectorResult { connector })
}

pub(crate) fn grant(state: &AppState, p: ConnectorsGrantParams) -> Outcome<ConnectorGrantResult> {
    let db = require_company(state, &p.company_id)?;
    if let ConnectorGrantScope::Tools(tools) = &p.scope {
        if tools.is_empty() {
            return Err(invalid(
                "name at least one tool, or grant the whole connector",
            ));
        }
        for tool in tools {
            check_tool_name(tool)?;
        }
    }
    db.get_working_agent(&p.agent_id)?;
    let connector = db.get_connector(&p.connector_id)?;
    let grant = db.set_connector_grant(&p.agent_id, &p.connector_id, &p.scope)?;
    log_activity(
        &db,
        "connector.granted",
        &connector.id,
        json!({"slug": connector.slug, "agent_id": p.agent_id, "scope": p.scope}),
    );
    state.engine.publish(
        &p.company_id,
        Event::ConnectorGranted {
            grant: grant.clone(),
        },
    );
    Ok(ConnectorGrantResult { grant })
}

pub(crate) fn revoke(state: &AppState, p: ConnectorsRevokeParams) -> Outcome<Empty> {
    let db = require_company(state, &p.company_id)?;
    if !db.delete_connector_grant(&p.agent_id, &p.connector_id)? {
        return Err(RpcError::not_found("that agent holds no grant on that connector").into());
    }
    log_activity(
        &db,
        "connector.revoked",
        &p.connector_id,
        json!({"agent_id": p.agent_id}),
    );
    state.engine.publish(
        &p.company_id,
        Event::ConnectorRevoked {
            connector_id: p.connector_id,
            agent_id: p.agent_id,
        },
    );
    Ok(Empty {})
}

pub(crate) fn grants(
    state: &AppState,
    p: ConnectorsGrantsParams,
) -> Outcome<ConnectorsGrantsResult> {
    let db = require_company(state, &p.company_id)?;
    Ok(ConnectorsGrantsResult {
        grants: db.list_connector_grants(p.connector_id.as_ref(), p.agent_id.as_ref())?,
    })
}

pub(crate) fn calls(state: &AppState, p: ConnectorsCallsParams) -> Outcome<ConnectorsCallsResult> {
    let db = require_company(state, &p.company_id)?;
    let limit = p
        .limit
        .unwrap_or(DEFAULT_CALLS_PAGE)
        .clamp(1, MAX_CALLS_PAGE);
    let mut calls = db.list_connector_calls(
        p.connector_id.as_ref(),
        p.agent_id.as_ref(),
        limit + 1,
        p.before.as_ref(),
    )?;
    let next_before = if calls.len() > limit as usize {
        calls.truncate(limit as usize);
        calls.last().map(|call| call.id.clone())
    } else {
        None
    };
    Ok(ConnectorsCallsResult { calls, next_before })
}

/// The app answered that the access token is not good: a 401, and nothing else.
fn turned_away(failure: Option<&zc::Failure>) -> bool {
    failure.is_some_and(|failure| failure.http_status == Some(401))
}

/// The connector as it is now, and for a signed-in one when the owner signed in and whether its
/// app counts calls.
async fn open_for_test(
    state: &AppState,
    p: &ConnectorsTestParams,
) -> Outcome<(zc::Connector, Option<(i64, bool)>)> {
    let state = state.clone();
    let (company_id, connector_id) = (p.company_id.clone(), p.connector_id.clone());
    tokio::task::spawn_blocking(move || -> Outcome<(zc::Connector, Option<(i64, bool)>)> {
        let db = require_company(&state, &company_id)?;
        let stored = db.get_stored_connector(&connector_id)?;
        let signed_in = stored
            .connector
            .sign_in
            .as_ref()
            .map(|sign_in| (sign_in.signed_in_at, sign_in.free_calls_per_day.is_some()));
        state
            .connectors
            .open(&state.store, &company_id, &stored)
            .map(|connector| (connector, signed_in))
            .map_err(|error| invalid(format!("this connector cannot be used: {error}")))
    })
    .await
    .map_err(|error| {
        tracing::error!(%error, "a connector test panicked");
        Failure(RpcError::internal("internal error"))
    })?
}

/// Connects to the connector's server and lists what it offers. The answer is for the owner:
/// it never carries a credential, and a failure is in zerohead's own words.
pub(crate) async fn test(
    state: &AppState,
    p: ConnectorsTestParams,
    cancel: &CancellationToken,
) -> Outcome<ConnectorTestResult> {
    crate::app_sign_in::keep_signed_in(state, &p.company_id, &p.connector_id, None).await;
    let (mut built, mut sign_in) = open_for_test(state, &p).await?;
    // Cancelled when the socket closes or the server stops; the gateway's own time limits end
    // it otherwise.
    let mut inspected = state.connectors.gateway.inspect(&built, cancel).await;
    if built.is_signed_in() && turned_away(inspected.as_ref().err()) {
        // Listing twice does nothing twice, so the owner is not asked to try again.
        crate::app_sign_in::keep_signed_in(state, &p.company_id, &p.connector_id, Some(built))
            .await;
        (built, sign_in) = open_for_test(state, &p).await?;
        inspected = state.connectors.gateway.inspect(&built, cancel).await;
    }
    if let (Some((signed_in_at, counts)), Ok(catalog)) = (sign_in, &inspected) {
        crate::app_sign_in::learn(state, &p.company_id, &built, signed_in_at, counts, catalog)
            .await
            .map_err(|error| {
                tracing::error!(%error, "an app's tools could not be stored");
                Failure(RpcError::internal("internal error"))
            })?;
    }
    let (config, signed_in) = (built.config().clone(), built.is_signed_in());
    Ok(match inspected {
        Ok(catalog) => ConnectorTestResult {
            ok: true,
            error: None,
            tools: catalog
                .tools
                .into_iter()
                .map(|tool| ConnectorToolInfo {
                    exposed_name: format!("{}{}_{}", zc::TOOL_PREFIX, config.slug, tool.name),
                    needs_approval: config.approval.needs_approval(&tool.name),
                    read_only: tool.read_only || (signed_in && crate::app_sign_in::reads(&tool)),
                    name: tool.name,
                    description: tool.description,
                })
                .collect(),
            skipped: catalog
                .skipped
                .into_iter()
                .map(|skipped| ConnectorSkippedTool {
                    name: skipped.name,
                    reason: enum_str(&skipped.reason),
                })
                .collect(),
            skipped_total: i64::try_from(catalog.skipped_total).unwrap_or(i64::MAX),
        },
        Err(failure) => ConnectorTestResult {
            ok: false,
            error: Some(ConnectorTestError {
                kind: enum_str(&failure.kind),
                stage: enum_str(&failure.stage),
                detail: failure.detail,
            }),
            tools: Vec::new(),
            skipped: Vec::new(),
            skipped_total: 0,
        },
    })
}

// The agents' side, on `/mcp`

/// The connector tools one run's agent may use, as the tool endpoint lists them. An agent with
/// no grant gets nothing and no server is contacted for it; one with a grant gets what the
/// granted servers list right now. Never fails: what cannot be listed is logged and left out.
pub(crate) async fn agent_tools(state: &AppState, context: &RunContext) -> Vec<Value> {
    let Some(cancel) = state.engine.run_cancel_token(&context.run_id) else {
        return Vec::new();
    };
    let _done = cancel.clone().drop_guard();
    let deadline = tokio::time::Instant::now() + LISTING_BUDGET;
    let apps = {
        let state = state.clone();
        let context = context.clone();
        tokio::task::spawn_blocking(move || {
            // An app whose tools are stored is not contacted, so its token may rest.
            let of = |rests: bool| {
                signed_in_connectors(&state, &context, |id, stored, granted| {
                    let sign_in = stored.sign_in.as_ref();
                    granted.contains(id) && sign_in.is_some_and(|s| s.catalog.is_some() == rests)
                })
            };
            (of(false), of(true))
        })
        .await
        .unwrap_or_default()
    };
    if !(apps.0.is_empty() && apps.1.is_empty()) {
        crate::app_sign_in::keep_listed(
            state,
            &context.company_id,
            &apps.0,
            &apps.1,
            LISTING_BUDGET / 2,
            &cancel,
        )
        .await;
    }
    let prepared = {
        let state = state.clone();
        let context = context.clone();
        tokio::task::spawn_blocking(move || -> Result<Option<zc::Access>, String> {
            let db = state
                .store
                .company(&context.company_id)
                .map_err(|error| error.to_string())?;
            let granted = db
                .effective_connector_grants(Some(&context.agent_id))
                .map_err(|error| error.to_string())?;
            if granted.is_empty() {
                return Ok(None);
            }
            access_of_run(&state, &context, &db).map(|(access, _)| Some(access))
        })
        .await
    };
    let access = match prepared {
        Ok(Ok(Some(access))) => access,
        Ok(Ok(None)) => return Vec::new(),
        Ok(Err(error)) => {
            tracing::error!(%error, "connector tools could not be listed");
            return Vec::new();
        }
        Err(error) => {
            tracing::error!(%error, "listing connector tools panicked");
            return Vec::new();
        }
    };
    // Every connector is asked at the same time, each under the gateway's own limits. When the
    // budget is spent the rest are cancelled: those that answered are kept, the others come
    // back as problems and are left out.
    let listing = {
        let asking =
            state
                .connectors
                .gateway
                .tools_for(&access, context.agent_id.as_str(), &cancel);
        tokio::pin!(asking);
        tokio::select! {
            listing = &mut asking => listing,
            () = tokio::time::sleep_until(deadline) => {
                cancel.cancel();
                asking.await
            }
        }
    };
    for problem in &listing.problems {
        tracing::warn!(
            connector = %problem.connector_id,
            kind = %enum_str(&problem.failure.kind),
            stage = %enum_str(&problem.failure.stage),
            "a connector's tools could not be listed"
        );
        // Its token stopped working before its time. It is renewed for the next listing.
        if turned_away(Some(&problem.failure))
            && let Some(used) = signed_in(&access, Some(&problem.connector_id))
        {
            let (state, company_id) = (state.clone(), context.company_id.clone());
            let id = ConnectorId::from(problem.connector_id.clone());
            tokio::spawn(async move {
                crate::app_sign_in::keep_signed_in(&state, &company_id, &id, Some(used)).await;
            });
        }
    }
    if listing.dropped > 0 {
        tracing::warn!(
            dropped = listing.dropped,
            "an agent has more connector tools than it may see"
        );
    }
    listing
        .tools
        .iter()
        // Whatever the gateway says, only names in the reserved space reach an agent.
        .filter(|tool| zc::is_connector_tool(&tool.name))
        .map(zc::ExposedTool::to_mcp)
        .collect()
}

/// The connector of that ID, when the owner signed in to it.
fn signed_in(access: &zc::Access, id: Option<&str>) -> Option<zc::Connector> {
    access
        .connectors()
        .iter()
        .find(|connector| Some(connector.config().id.as_str()) == id && connector.is_signed_in())
        .cloned()
}

/// The enabled connectors the owner signed in to that `wanted` picks. The last argument is what
/// the run's agent holds a grant on.
fn signed_in_connectors(
    state: &AppState,
    context: &RunContext,
    wanted: impl Fn(&ConnectorId, &StoredConnector, &BTreeSet<ConnectorId>) -> bool,
) -> Vec<ConnectorId> {
    let found = || -> zerohead_store::Result<Vec<ConnectorId>> {
        let db = state.store.company(&context.company_id)?;
        let mut stored = db.list_stored_connectors()?;
        stored.retain(|stored| stored.sign_in.is_some() && stored.connector.enabled);
        if stored.is_empty() {
            return Ok(Vec::new());
        }
        let granted = db
            .effective_connector_grants(Some(&context.agent_id))?
            .into_iter()
            .map(|grant| grant.connector_id)
            .collect();
        Ok(stored
            .iter()
            .filter(|stored| wanted(&stored.connector.id, stored, &granted))
            .map(|stored| stored.connector.id.clone())
            .collect())
    };
    found().unwrap_or_else(|error| {
        tracing::error!(%error, "signed-in connectors could not be read");
        Vec::new()
    })
}

/// The connector a call is about, when the owner signed in to it and the agent may use it.
fn signed_in_target(state: &AppState, context: &RunContext, source: &Source) -> Vec<ConnectorId> {
    let approved = match source {
        Source::Direct { .. } => None,
        Source::Approval(id) => state
            .engine
            .external_request(&context.company_id, id)
            .ok()
            .flatten()
            .filter(|request| request.agent_id == context.agent_id.as_str())
            .map(|request| request.connector_id),
    };
    signed_in_connectors(state, context, |id, stored, granted| {
        granted.contains(id)
            && match source {
                Source::Direct { name, .. } => name
                    .strip_prefix(zc::TOOL_PREFIX)
                    .and_then(|rest| rest.split_once('_'))
                    .is_some_and(|(slug, _)| slug == stored.connector.slug),
                Source::Approval(_) => approved.as_deref() == Some(id.as_str()),
            }
    })
}

/// The company's access as this run has it, and who asked for the run's work when another bot did.
/// In such work every call that does more than read stops for the owner. When it cannot be told
/// there is no access.
fn access_of_run(
    state: &AppState,
    context: &RunContext,
    db: &CompanyDb,
) -> Result<(zc::Access, Option<AskedWork>), String> {
    let asked = db
        .asked_work_of_run(&context.run_id)
        .map_err(|error| error.to_string())?;
    let access = state
        .connectors
        .access(&state.store, &context.company_id, db)?;
    Ok(match asked {
        Some(asked) => (access.asking_unless(action_policy::only_reads), Some(asked)),
        None => (access, None),
    })
}

/// What `prepare` found out before the call.
enum Prepared {
    Ready {
        access: Box<zc::Access>,
        /// An approved, unused approval to spend on this call.
        approved: Option<Box<(ApprovalId, ExternalRequest)>>,
    },
    /// The call is refused before anything is sent, and why, for the agent.
    Refused(String),
    Held(String),
}

/// What the agent asked for.
enum Source {
    /// A direct call to a connector tool, by its `x_<slug>_<tool>` name.
    Direct { name: String, arguments: Value },
    /// `approval_run`: run the call an approval covers, with the arguments stored when it was
    /// asked for.
    Approval(ApprovalId),
}

/// One call to a connector tool, as the run's agent made it. The answer is text for the agent
/// (an error is `Err`). The call runs on a task of its own, so it ends and is recorded even
/// when the agent drops its connection; the run's end or cancel reaches it through the token.
pub(crate) async fn agent_call(
    state: AppState,
    context: RunContext,
    name: String,
    arguments: Value,
) -> Result<String, String> {
    run_detached(state, context, Source::Direct { name, arguments }).await
}

/// `approval_run {approval_id}`: runs the outside call an approval covers, with the arguments
/// stored when the agent asked, through the same path as a direct call, so every rule still
/// applies at the time of the call.
pub(crate) async fn agent_run_approval(
    state: AppState,
    context: RunContext,
    approval_id: ApprovalId,
) -> Result<String, String> {
    run_detached(state, context, Source::Approval(approval_id)).await
}

async fn run_detached(
    state: AppState,
    context: RunContext,
    source: Source,
) -> Result<String, String> {
    let task = tokio::spawn(async move { run_call(&state, &context, source).await });
    match task.await {
        Ok(outcome) => outcome,
        Err(error) => {
            tracing::error!(%error, "a connector call panicked");
            Err("internal error".into())
        }
    }
}

async fn run_call(
    state: &AppState,
    context: &RunContext,
    source: Source,
) -> Result<String, String> {
    let Some(cancel) = state.engine.run_cancel_token(&context.run_id) else {
        return Err("this run has already ended".into());
    };
    let _done = cancel.clone().drop_guard();

    let source = Arc::new(source);
    let target = {
        let (state, context, source) = (state.clone(), context.clone(), source.clone());
        tokio::task::spawn_blocking(move || signed_in_target(&state, &context, &source))
            .await
            .unwrap_or_default()
    };
    for id in &target {
        crate::app_sign_in::keep_signed_in(state, &context.company_id, id, None).await;
    }

    let prepared = {
        let (state, context, source) = (state.clone(), context.clone(), source.clone());
        tokio::task::spawn_blocking(move || prepare(&state, &context, &source)).await
    };
    let (access, approved) = match prepared {
        Ok(Ok(Prepared::Ready { access, approved })) => (*access, approved.map(|boxed| *boxed)),
        Ok(Ok(Prepared::Held(result))) => return Ok(result),
        Ok(Ok(Prepared::Refused(why))) => return Err(why),
        Ok(Err(error)) => {
            tracing::error!(%error, "a connector call could not be prepared");
            return Err("connectors are unavailable right now".into());
        }
        Err(error) => {
            tracing::error!(%error, "preparing a connector call panicked");
            return Err("internal error".into());
        }
    };

    let gateway = &state.connectors.gateway;
    let (report, spent_approval) = match approved {
        Some((approval_id, external)) => {
            let request = gateway_request(&external);
            let claim_state = state.clone();
            let claim_id = approval_id.clone();
            let claim_context = context.clone();
            let report = gateway
                .call_approved(
                    &access,
                    &request,
                    move || async move {
                        // One atomic statement. A store that cannot be written is "not
                        // claimed", and then nothing is sent.
                        tokio::task::spawn_blocking(move || {
                            claim_state
                                .engine
                                .claim_external_approval(&claim_context, &claim_id)
                        })
                        .await
                        .map(|claimed| claimed.unwrap_or(false))
                        .unwrap_or(false)
                    },
                    &cancel,
                )
                .await;
            (report, Some(approval_id))
        }
        None => {
            // `prepare` refuses an approval that has nothing to run, so this is a direct call.
            let Source::Direct { name, arguments } = &*source else {
                return Err("internal error".into());
            };
            let request = zc::CallRequest {
                agent_id: context.agent_id.to_string(),
                tool: name.clone(),
                arguments: arguments.clone(),
            };
            (gateway.call(&access, request, &cancel).await, None)
        }
    };

    let zc::CallReport { outcome, record } = report;
    // Check if this call targeted a Composio connector (for monthly call counting and expiry).
    let composio_connector_id: Option<ConnectorId> =
        record.connector_id.as_deref().and_then(|id| {
            access
                .connectors()
                .iter()
                .find(|c| c.config().id == id && c.composio().is_some())
                .map(|_| ConnectorId::from(id.to_owned()))
        });
    if composio_connector_id.is_some()
        && matches!(
            &outcome,
            zc::CallOutcome::Completed(_)
                | zc::CallOutcome::Failed(zc::Failure {
                    stage: zc::Stage::Call,
                    ..
                })
        )
    {
        let store = state.store.clone();
        let company_id = context.company_id.clone();
        let month = crate::composio::current_utc_month();
        let _ = tokio::task::spawn_blocking(move || {
            if let Ok(db) = store.company(&company_id) {
                let _ = db.increment_composio_usage(&month);
            }
        })
        .await;
    }
    // The triggers' loop check: what this call made (the email sent, the message posted) must
    // not come back as a trigger event that makes a task (`plan/11` §6).
    if composio_connector_id.is_some()
        && let zc::CallOutcome::Completed(output) = &outcome
        && !output.is_error
        && let Some(value) =
            output
                .text
                .find('{')
                .zip(output.text.rfind('}'))
                .and_then(|(start, end)| {
                    serde_json::from_str::<Value>(output.text.get(start..=end)?).ok()
                })
    {
        state
            .engine
            .note_own_action(&context.company_id, &value, zerohead_core::now_ms());
    }
    if let (
        Some(comp_id),
        zc::CallOutcome::Failed(zc::Failure {
            kind: zc::FailureKind::Unauthorized,
            stage: zc::Stage::Call,
            ..
        }),
    ) = (&composio_connector_id, &outcome)
    {
        crate::composio::check_and_mark_expired(state, &context.company_id, comp_id).await;
    }

    let mut turned_back = false;
    if let Some(used) = signed_in(&access, record.connector_id.as_deref()) {
        let id = ConnectorId::from(used.config().id.clone());
        match &outcome {
            zc::CallOutcome::Failed(failure) if turned_away(Some(failure)) => {
                crate::app_sign_in::keep_signed_in(state, &context.company_id, &id, Some(used))
                    .await;
                turned_back = true;
            }
            zc::CallOutcome::Completed(_) => {
                let proved = crate::app_sign_in::prove(state, &context.company_id, &used).await;
                if let Err(error) = proved {
                    tracing::error!(%error, "a sign-in that works could not be noted");
                }
            }
            _ => {}
        }
    }

    let (text, is_error, approval_id) = match &outcome {
        // The app read nothing of the call: it turned the token away first. The call is still
        // not made again here, because an approval is good for one.
        zc::CallOutcome::Failed(_) if turned_back => (
            if spent_approval.is_some() {
                "The sign-in had ended before its time, so the call was not made, and the \
                 approval cannot be used again. If the call is still needed, ask again."
            } else {
                "The sign-in had ended before its time, so the call was not made. Make it once \
                 more. If it fails again, stop: the owner has been asked to sign in."
            }
            .to_owned(),
            true,
            spent_approval,
        ),
        zc::CallOutcome::NeedsApproval(request) => {
            match raise_approval(state, context, request).await {
                Ok((id, created)) => {
                    let text = if created {
                        format!("{WAITING}\nApproval ID: {id}")
                    } else {
                        format!(
                            "{WAITING}\nThis exact call is already waiting for the owner. \
                             Approval ID: {id}"
                        )
                    };
                    (text, false, Some(id))
                }
                Err(message) => (message, true, None),
            }
        }
        // An approved call that finds the tool gone has already spent its approval (the claim
        // comes before the connection), so the generic "not a tool you can use" would mislead.
        zc::CallOutcome::Denied(zc::Denial::UnknownTool) if spent_approval.is_some() => (
            "The outside server no longer offers that tool, so the call was not made. The \
             approval cannot be used again. If the call is still needed, ask again."
                .to_owned(),
            true,
            spent_approval,
        ),
        other => {
            let (text, is_error) = other.for_agent();
            (text, is_error, spent_approval)
        }
    };

    // Every call is on the record, whatever came of it.
    let recorded = {
        let state = state.clone();
        let context = context.clone();
        tokio::task::spawn_blocking(move || {
            record_call(&state, &context, &record, approval_id, is_error)
        })
        .await
    };
    match recorded {
        Ok(Ok(call)) => {
            state
                .engine
                .publish(&context.company_id, Event::ConnectorCall { call });
        }
        Ok(Err(error)) => {
            tracing::error!(%error, "a connector call could not be recorded");
            return Err(
                "The call may have been made, but zerohead could not record it, so its answer \
                 is withheld. Do not repeat it."
                    .into(),
            );
        }
        Err(error) => {
            tracing::error!(%error, "recording a connector call panicked");
            return Err("internal error".into());
        }
    }
    if is_error { Err(text) } else { Ok(text) }
}

/// Why `approval_run` refuses, in the agent's words. An approval that is not the caller's is
/// the same answer as one that does not exist.
pub(crate) const NOT_YOURS: &str = "There is no approval of yours with that id.";
const NOT_EXTERNAL: &str = "That approval is not for a call to an outside tool, so approval_run \
    cannot run it.";
const STILL_WAITING: &str =
    "That approval is still waiting for the owner's decision. Nothing was called. Stop and wait.";
const REJECTED: &str = "The owner rejected that approval. Nothing was called, and it authorises \
    nothing.";
const SPENT: &str = "That approval can no longer be used: it was already used, or it was \
    retired because the connector's address, credential or authentication changed or the \
    connector was removed. Nothing was called. If the call is still needed, make it again to \
    ask the owner anew.";
const EXPIRED: &str = "That approval expired, so it authorises nothing. Nothing was called. If \
    the call is still needed, make it again to ask the owner anew.";
const CONNECTOR_GONE: &str = "The connector of that approval no longer exists. Nothing was called.";
const CONNECTOR_OFF: &str = "The connector of that approval is switched off. Nothing was called.";
const TOOL_DISABLED: &str = "That tool is disabled on its connector. Nothing was called.";
const GRANT_GONE: &str = "You no longer hold a grant for that tool, so the approved call cannot \
    be made. Nothing was called.";

/// Use the same live memory and pause checks for the advisory tool and the actual call.
pub(crate) fn check_action_policy(
    state: &AppState,
    context: &RunContext,
    agent: &zerohead_core::Agent,
    connector: (&str, Option<&str>),
    tool: &str,
    arguments: &Value,
    source_note_path: Option<&str>,
) -> Result<PolicyOutcome, String> {
    let scope = if source_note_path.is_some() {
        MemoryScope::Company
    } else {
        MemoryScope::for_agent(agent)
    };
    let repo = state
        .engine
        .memory_in(&context.company_id, &scope)
        .map_err(|_| "Memory is unavailable right now.")?;
    let disambiguation_pending = source_note_path
        .map(|path| repo.note_disambiguation_pending(path))
        .transpose()
        .map_err(|_| "Use a readable source_note_path under notes/ ending in .md.")?;
    let people = repo
        .list_people_meta()
        .map_err(|_| "People could not be checked.")?;
    Ok(action_policy::evaluate(&ActionPolicyInput {
        connector_slug: connector.0,
        connector_name: connector.1,
        tool,
        arguments,
        source_note_path,
        disambiguation_pending,
        people_meta: Some(&people),
        paused: agent.status == zerohead_core::AgentStatus::Paused,
    }))
}

fn preflight(
    state: &AppState,
    context: &RunContext,
    db: &CompanyDb,
    connector: &zc::Connector,
    tool: &str,
    arguments: &Value,
    path: &str,
) -> Result<Option<Prepared>, String> {
    if action_policy::is_read_only(tool) {
        return Ok(None);
    }
    let agent = db
        .get_working_agent(&context.agent_id)
        .map_err(|e| e.to_string())?;
    let config = connector.config();
    let slug = connector
        .composio()
        .map_or(config.slug.as_str(), |c| c.toolkit.as_str());
    let outcome = check_action_policy(
        state,
        context,
        &agent,
        (slug, Some(&config.name)),
        tool,
        arguments,
        Some(path),
    )
    .unwrap_or_else(|guidance| PolicyOutcome::HoldNeedsInfo {
        missing_fields: vec!["source_note_path".into()],
        unresolved_people: vec![],
        guidance,
    });
    if outcome == PolicyOutcome::AllowForApproval {
        return Ok(None);
    }
    let result = json!(outcome);
    // Only the disposition goes into activity. Recipient names and arguments stay private.
    db.add_activity(
        &Actor::Agent(context.agent_id.clone()),
        "action_policy.held",
        "connector",
        &config.id,
        json!({"run_id": context.run_id, "status": result["status"], "ok": false}),
    )
    .map_err(|e| e.to_string())?;
    Ok(Some(Prepared::Held(result.to_string())))
}

/// Builds the company's access and, for a direct call, looks for an approval of exactly this
/// call; for `approval_run`, checks the approval and finds what it covers.
fn prepare(state: &AppState, context: &RunContext, source: &Source) -> Result<Prepared, String> {
    let db = state
        .store
        .company(&context.company_id)
        .map_err(|error| error.to_string())?;
    let (access, asked) = access_of_run(state, context, &db)?;
    let (name, arguments) = match source {
        Source::Direct { name, arguments } => (name, arguments),
        Source::Approval(id) => {
            return match check_approval(state, context, &db, &access, id)? {
                Ok(external) => {
                    let connector = access
                        .connectors()
                        .iter()
                        .find(|c| c.config().id == external.connector_id)
                        .ok_or(CONNECTOR_GONE)?;
                    let origin = external.source_note_path.as_deref();
                    let current = context
                        .source_note_path
                        .as_deref()
                        .filter(|p| Some(*p) != origin);
                    for path in origin.into_iter().chain(current) {
                        if let Some(held) = preflight(
                            state,
                            context,
                            &db,
                            connector,
                            &external.tool,
                            &external.arguments,
                            path,
                        )? {
                            return Ok(held);
                        }
                    }
                    Ok(Prepared::Ready {
                        access: Box::new(access),
                        approved: Some(Box::new((id.clone(), external))),
                    })
                }
                Err(why) => {
                    // A refusal is on the record too, as for every tool.
                    let details = json!({"run_id": context.run_id, "ok": false, "error": &why});
                    if let Err(error) = db.add_activity(
                        &Actor::Agent(context.agent_id.clone()),
                        "tool.approval_run",
                        "approval",
                        id.as_str(),
                        details,
                    ) {
                        tracing::error!(%error, "could not record a refused approval_run");
                    }
                    Ok(Prepared::Refused(why))
                }
            };
        }
    };
    // `x_<slug>_<tool>`: a short name has no underscore, so the first one ends it.
    let target = name
        .strip_prefix(zc::TOOL_PREFIX)
        .and_then(|rest| rest.split_once('_'))
        .and_then(|(slug, tool)| {
            access
                .connectors()
                .iter()
                .find(|connector| connector.config().slug == slug)
                .map(|connector| (connector, tool))
        });
    if let (Some(path), Some((connector, tool))) = (context.source_note_path.as_deref(), target)
        && connector.config().enabled
        && connector.config().is_tool_enabled(tool)
        && access.allows(context.agent_id.as_str(), &connector.config().id, tool)
        // Let the gateway record BadArguments before policy can echo a recipient.
        && !access.arguments_contain_credential(arguments)
        && let Some(held) = preflight(state, context, &db, connector, tool, arguments, path)?
    {
        return Ok(held);
    }
    let approved = match target {
        Some((connector, tool))
            if access.needs_approval(connector, tool)
                && access.allows(context.agent_id.as_str(), &connector.config().id, tool)
                && let Some(over) = asked.and_then(|asked| asked.over) =>
        {
            return Ok(Prepared::Refused(over.to_owned()));
        }
        // Only a tool that still needs approval spends one. A rule the owner relaxed since
        // makes the call an ordinary one.
        Some((connector, tool)) if access.needs_approval(connector, tool) => state
            .engine
            .usable_external_approval(
                context,
                &connector.config().id,
                tool,
                &zc::arguments_digest(arguments),
                context.source_note_path.as_deref(),
            )
            .map_err(|error| error.to_string())?,
        _ => None,
    };
    Ok(Prepared::Ready {
        access: Box::new(access),
        approved: approved.map(Box::new),
    })
}

/// Everything `approval_run` checks before the call is handed to the gateway (which checks the
/// connector, the grant and the arguments again, and then claims the approval atomically). The
/// outer error is the server's own failure, the inner one a refusal.
fn check_approval(
    state: &AppState,
    context: &RunContext,
    db: &CompanyDb,
    access: &zc::Access,
    id: &ApprovalId,
) -> Result<Result<ExternalRequest, String>, String> {
    let refused = |why: &str| Ok(Err(why.to_owned()));
    let approval = match db.get_approval(id) {
        Ok(approval) => approval,
        Err(zerohead_store::StoreError::NotFound(_)) => return refused(NOT_YOURS),
        Err(error) => return Err(error.to_string()),
    };
    if approval.agent_id != context.agent_id
        || !db
            .approval_is_of_run(id, &context.run_id)
            .map_err(|error| error.to_string())?
    {
        return refused(NOT_YOURS);
    }
    let Some(external) = &approval.external else {
        return refused(NOT_EXTERNAL);
    };
    if let Some(why) = db
        .approval_refusal(id, &context.run_id)
        .map_err(|error| error.to_string())?
    {
        return Ok(Err(format!("{why} Nothing was called.")));
    }
    match approval.status {
        zerohead_core::ApprovalStatus::Pending if external.used_at.is_some() => {
            return refused(SPENT);
        }
        zerohead_core::ApprovalStatus::Pending => return refused(STILL_WAITING),
        zerohead_core::ApprovalStatus::Rejected => return refused(REJECTED),
        zerohead_core::ApprovalStatus::Approved => {}
    }
    if external.used_at.is_some() {
        return refused(SPENT);
    }
    if external
        .expires_at
        .is_some_and(|at| at <= zerohead_core::now_ms())
    {
        return refused(EXPIRED);
    }
    let Some(request) = state
        .engine
        .external_request(&context.company_id, id)
        .map_err(|error| error.to_string())?
    else {
        return refused(NOT_EXTERNAL);
    };
    let Some(connector) = access
        .connectors()
        .iter()
        .find(|connector| connector.config().id == request.connector_id)
    else {
        return refused(CONNECTOR_GONE);
    };
    if !connector.config().enabled {
        return refused(CONNECTOR_OFF);
    }
    if !connector.config().is_tool_enabled(&request.tool) {
        return refused(TOOL_DISABLED);
    }
    if !access.allows(
        context.agent_id.as_str(),
        &request.connector_id,
        &request.tool,
    ) {
        return refused(GRANT_GONE);
    }
    if access.arguments_contain_credential(&request.arguments) {
        return refused("The stored arguments contain a connector credential.");
    }
    Ok(Ok(request))
}

fn gateway_request(external: &ExternalRequest) -> zc::ApprovalRequest {
    zc::ApprovalRequest {
        agent_id: external.agent_id.clone(),
        connector_id: external.connector_id.clone(),
        connector_name: external.connector_name.clone(),
        tool: external.tool.clone(),
        exposed_name: external.exposed_name.clone(),
        arguments: external.arguments.clone(),
        arguments_digest: external.arguments_digest.clone(),
        arguments_summary: external.arguments_summary.clone(),
    }
}

/// Asks the owner, through the approvals flow, to allow this one call. Nothing is made and no
/// agent is woken here: only the owner's decision does that, once.
async fn raise_approval(
    state: &AppState,
    context: &RunContext,
    request: &zc::ApprovalRequest,
) -> Result<(ApprovalId, bool), String> {
    let state = state.clone();
    let context = context.clone();
    let request = request.clone();
    let result = tokio::task::spawn_blocking(move || {
        let source_note_path = context.source_note_path.clone().filter(|path| {
            !action_policy::is_read_only(&request.tool)
                || state
                    .engine
                    .memory(&context.company_id)
                    .is_ok_and(|repo| repo.note_disambiguation_pending(path).is_ok())
        });
        let external = ExternalRequest {
            source_note_path,
            agent_id: request.agent_id.clone(),
            connector_id: request.connector_id.clone(),
            connector_name: request.connector_name.clone(),
            tool: request.tool.clone(),
            exposed_name: request.exposed_name.clone(),
            arguments: request.arguments.clone(),
            arguments_digest: request.arguments_digest.clone(),
            arguments_summary: request.arguments_summary.clone(),
        };
        let ask = ApprovalAsk {
            agent_id: context.agent_id.clone(),
            run_id: context.run_id.clone(),
            task_id: context.task_id.clone(),
            title: format!("Run {} on {}", request.tool, request.connector_name),
            details: format!(
                "Tool: {tool} ({exposed})\nConnector: {connector}\n\nThe arguments, as the \
                 agent gave them (secrets removed, long values cut):\n{summary}\n\nApproving \
                 lets this one call run, once, with exactly these arguments. It stops being \
                 good after 24 hours, or if the connector's address, credential or \
                 authentication changes first.",
                tool = request.tool,
                exposed = request.exposed_name,
                connector = request.connector_name,
                summary = request.arguments_summary,
            ),
            kind: None,
        };
        state
            .engine
            .request_external_approval(&context.company_id, ask, &external)
    })
    .await;
    match result {
        Ok(Ok((approval, created))) => Ok((approval.id, created)),
        Ok(Err(EngineError::Store(zerohead_store::StoreError::Conflict(message)))) => Err(message),
        Ok(Err(error)) => {
            tracing::error!(%error, "an approval for a connector call could not be raised");
            Err("the owner could not be asked right now".into())
        }
        Err(error) => {
            tracing::error!(%error, "raising an approval panicked");
            Err("internal error".into())
        }
    }
}

/// Writes the call's record and its `tool.<name>` activity row together.
fn record_call(
    state: &AppState,
    context: &RunContext,
    record: &zc::CallRecord,
    approval_id: Option<ApprovalId>,
    is_error: bool,
) -> Result<ConnectorCall, String> {
    let db = state
        .store
        .company(&context.company_id)
        .map_err(|error| error.to_string())?;
    let status = match record.status {
        zc::CallStatus::Ok => ConnectorCallStatus::Ok,
        zc::CallStatus::ToolError => ConnectorCallStatus::ToolError,
        zc::CallStatus::Denied => ConnectorCallStatus::Denied,
        zc::CallStatus::NeedsApproval => ConnectorCallStatus::NeedsApproval,
        zc::CallStatus::Failed => ConnectorCallStatus::Failed,
        zc::CallStatus::TimedOut => ConnectorCallStatus::TimedOut,
        zc::CallStatus::Cancelled => ConnectorCallStatus::Cancelled,
    };
    let connector_id = record.connector_id.clone().map(ConnectorId::from);
    let details = json!({
        "run_id": context.run_id,
        "ok": !is_error,
        "error": is_error.then_some(&record.detail),
        "status": status,
        "connector_id": connector_id,
        "approved": record.approved,
        "approval_id": approval_id,
    });
    let actor = Actor::Agent(context.agent_id.clone());
    let (call, _) = db
        .record_connector_call(
            NewConnectorCall {
                run_id: Some(context.run_id.clone()),
                agent_id: context.agent_id.clone(),
                exposed_name: record.exposed_name.clone(),
                connector_id,
                tool: record.tool.clone(),
                started_at: record.started_at_ms,
                duration_ms: i64::try_from(record.duration_ms).unwrap_or(i64::MAX),
                status,
                detail: record.detail.clone(),
                approved: record.approved,
                approval_id,
                arguments_digest: record.arguments_digest.clone(),
                arguments_summary: record.arguments_summary.clone(),
                result_summary: record.result_summary.clone(),
                result_bytes: record
                    .result_bytes
                    .map(|bytes| i64::try_from(bytes).unwrap_or(i64::MAX)),
                sent: record.sent,
            },
            Some((&actor, &format!("tool.{}", record.exposed_name), details)),
        )
        .map_err(|error| error.to_string())?;
    Ok(call)
}
