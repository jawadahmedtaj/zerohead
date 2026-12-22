//! Owner-only tracker administration. Secrets never enter a public integration or a parser error.
use crate::{
    AppState,
    rpc::{self, Outcome},
};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use zerohead_connectors::{Secret, SecretKey};
use zerohead_core::*;
use zerohead_store::{CompanyDb, StoredTracker};
use zerohead_trackers::{TrackerAuth, vault::Purpose};

fn invalid() -> RpcError {
    RpcError::invalid("Invalid tracker parameters")
}
fn unavailable() -> RpcError {
    RpcError::conflict("Tracker credentials unavailable")
}
fn missing() -> RpcError {
    RpcError::not_found("Tracker not found")
}

fn parse<T: DeserializeOwned>(raw: Value) -> Outcome<T> {
    serde_json::from_value(raw).map_err(|_| invalid().into())
}

fn key(state: &AppState) -> Outcome<SecretKey> {
    SecretKey::load_or_create(&state.store.root().join("connector.key"))
        .map_err(|_| unavailable().into())
}

fn credential(value: String) -> Outcome<Secret> {
    if !(8..=4096).contains(&value.len())
        || value.chars().any(char::is_control)
        || value.trim() != value
    {
        return Err(invalid().into());
    }
    Ok(Secret::new(value))
}

fn check_text(s: &str) -> bool {
    !s.trim().is_empty() && s.len() <= 512 && !s.chars().any(char::is_control)
}

fn check_states(states: &[TrackerStatusMapping]) -> Outcome<()> {
    let mut ids = std::collections::HashSet::new();
    if states.len() > 256
        || states.iter().any(|s| {
            !check_text(&s.external_state_id)
                || !check_text(&s.external_state_name)
                || !ids.insert(&s.external_state_id)
                || s.external_state_type
                    .as_deref()
                    .is_some_and(|t| !check_text(t))
        })
    {
        return Err(invalid().into());
    }
    Ok(())
}

fn mappings(
    db: &CompanyDb,
    i: &TrackerIntegration,
    rows: Vec<TrackerMappingInput>,
) -> Outcome<Vec<TrackerMapping>> {
    if rows.len() > 100 {
        return Err(invalid().into());
    }
    let mut ids = std::collections::HashSet::new();
    let now = now_ms();
    rows.into_iter()
        .map(|m| {
            if !matches!(
                (i.kind, m.external_container_kind.as_str()),
                (TrackerKind::Linear, "project" | "team") | (TrackerKind::ClickUp, "list")
            ) || !check_text(&m.external_container_id)
                || !check_text(&m.external_container_name)
                || !ids.insert(m.external_container_id.clone())
                || (m.assignee_agent_id.is_some() && m.assignee_team_id.is_some())
                || m.project_id
                    .as_ref()
                    .is_some_and(|id| db.get_project(id).is_err())
                || m.assignee_agent_id
                    .as_ref()
                    .is_some_and(|id| db.get_working_agent(id).is_err())
                || m.assignee_team_id
                    .as_ref()
                    .is_some_and(|id| db.get_team(id).is_err())
            {
                return Err(
                    RpcError::invalid("Invalid tracker mapping or company assignment").into(),
                );
            }
            if let Some(states) = &m.status_map_override {
                check_states(states)?;
            }
            Ok(TrackerMapping {
                id: TrackerMappingId::new(),
                integration_id: i.id.clone(),
                external_container_id: m.external_container_id,
                external_container_name: m.external_container_name,
                external_container_kind: m.external_container_kind,
                project_id: m.project_id,
                assignee_agent_id: m.assignee_agent_id,
                assignee_team_id: m.assignee_team_id,
                default_priority: m.default_priority.unwrap_or(TaskPriority::Medium),
                status_map_override: m.status_map_override,
                created_at: now,
                updated_at: now,
            })
        })
        .collect()
}

fn view(db: &CompanyDb, id: &TrackerIntegrationId) -> Outcome<TrackerView> {
    db.tracker_views(Some(id))?
        .pop()
        .ok_or_else(|| missing().into())
}

fn save(
    state: &AppState,
    company: &CompanyId,
    mut stored: StoredTracker,
    settings: TrackerSettingsInput,
    rotate: bool,
) -> Outcome<Value> {
    let db = state.store.company(company)?;
    let i = &mut stored.integration;
    let old_policy = (i.push_status_enabled, i.push_comments_enabled);
    if let Some(name) = settings.name {
        i.name = name;
    }
    if let Some(mode) = settings.sync_mode {
        i.sync_mode = mode;
    }
    if let Some(interval) = settings.poll_interval_s {
        i.poll_interval_s = interval;
    }
    if !check_text(&i.name) || !(30..=3600).contains(&i.poll_interval_s) {
        return Err(invalid().into());
    }
    let replace_states = settings.status_map.is_some();
    if let Some(states) = settings.status_map {
        check_states(&states)?;
        i.status_map = states;
    }
    if let Some(v) = settings.webhook_enabled {
        i.webhook_enabled = v;
    }
    if let Some(v) = settings.pull_enabled {
        i.pull_enabled = v;
    }
    if let Some(v) = settings.push_status_enabled {
        i.push_status_enabled = v;
    }
    if let Some(v) = settings.push_comments_enabled {
        i.push_comments_enabled = v;
    }
    if settings.enabled == Some(false) {
        i.pull_enabled = false;
        i.push_status_enabled = false;
        i.push_comments_enabled = false;
        i.webhook_enabled = false;
    } else if settings.enabled == Some(true) && !i.enabled() {
        return Err(RpcError::invalid("Choose a sync direction to enable this tracker").into());
    }
    if !i.pull_enabled {
        i.webhook_enabled = false;
    }
    let vault = key(state)?;
    let rotate = rotate || settings.webhook_secret.is_some();
    if let Some(secret) = settings.webhook_secret {
        stored.sealed_webhook_secret = Some(
            Purpose::WebhookSecret
                .seal(&vault, company, &i.id, &credential(secret)?)
                .map_err(|_| unavailable())?,
        );
    }
    if i.webhook_enabled && stored.sealed_webhook_secret.is_none() {
        return Err(invalid().into());
    }
    let rows = settings
        .mappings
        .map(|rows| mappings(&db, i, rows))
        .transpose()?;
    let public = json!([i, rows]);
    for (purpose, sealed) in [
        (Purpose::Credential, Some(&stored.sealed_credentials)),
        (
            Purpose::WebhookSecret,
            stored.sealed_webhook_secret.as_ref(),
        ),
    ] {
        if let Some(sealed) = sealed
            && purpose
                .open(&vault, company, &i.id, sealed)
                .map_err(|_| unavailable())?
                .reflected_in(&public)
        {
            return Err(invalid().into());
        }
    }
    let revoke = rows.is_some()
        || replace_states
        || old_policy != (i.push_status_enabled, i.push_comments_enabled);
    let token = rotate.then(zerohead_store::new_token);
    let id = i.id.clone();
    db.configure_tracker(&stored, token.as_deref(), rows.as_deref(), revoke)
        .map_err(|_| invalid())?;
    let mut result = view(&db, &id)?;
    if let Some(token) = token {
        result.webhook_path = Some(format!("/api/webhooks/trackers/{token}"));
    }
    state
        .engine
        .publish(company, Event::TrackerUpdated { integration_id: id });
    rpc::result(result)
}

async fn test(
    state: &AppState,
    kind: TrackerKind,
    auth: &TrackerAuth,
) -> Outcome<TrackerWorkspaceInfo> {
    state
        .engine
        .tracker_provider(kind)
        .test_connection(auth)
        .await
        .map_err(|e| RpcError::conflict(e.to_string()).into())
}

async fn create(state: &AppState, p: TrackersCreateParams) -> Outcome<Value> {
    state
        .store
        .get_company(&p.company_id)
        .map_err(|_| missing())?;
    let id = TrackerIntegrationId::new();
    let auth = TrackerAuth {
        webhook_secret: None,
        kind: p.auth_kind,
        token: credential(p.credential)?,
    };
    let info = test(state, p.kind, &auth).await?;
    let sealed_credentials = Purpose::Credential
        .seal(&key(state)?, &p.company_id, &id, &auth.token)
        .map_err(|_| unavailable())?;
    let integration = TrackerIntegration {
        id,
        kind: p.kind,
        name: info.name.clone(),
        auth_kind: p.auth_kind,
        has_credentials: true,
        has_webhook_secret: false,
        webhook_enabled: false,
        webhook_path_hint: None,
        workspace_id: info.id,
        workspace_name: info.name,
        sync_mode: TrackerSyncMode::default(),
        poll_interval_s: 120,
        pull_enabled: true,
        push_status_enabled: true,
        push_comments_enabled: true,
        status_map: vec![],
        last_synced_at: None,
        last_sync_status: TrackerSyncStatus::Idle,
        last_error: None,
        created_at: 0,
        updated_at: 0,
    };
    save(
        state,
        &p.company_id,
        StoredTracker {
            integration,
            sealed_credentials,
            sealed_webhook_secret: None,
            cursor: None,
        },
        p.settings,
        true,
    )
}

async fn update(state: &AppState, p: TrackersUpdateParams) -> Outcome<Value> {
    let _guard = state
        .engine
        .lock_tracker(&p.company_id, &p.integration_id)
        .await;
    let mut stored = state
        .store
        .company(&p.company_id)?
        .stored_tracker(&p.integration_id)
        .map_err(|_| missing())?;
    let i = &mut stored.integration;
    if let Some(raw) = p.credential {
        let auth = TrackerAuth {
            webhook_secret: None,
            kind: p.auth_kind.unwrap_or(i.auth_kind),
            token: credential(raw)?,
        };
        let info = test(state, i.kind, &auth).await?;
        if info.id != i.workspace_id {
            return Err(RpcError::conflict("Credential belongs to a different workspace").into());
        }
        i.workspace_name = info.name;
        i.auth_kind = auth.kind;
        stored.sealed_credentials = Purpose::Credential
            .seal(&key(state)?, &p.company_id, &i.id, &auth.token)
            .map_err(|_| unavailable())?;
    } else if p.auth_kind.is_some_and(|k| k != i.auth_kind) {
        return Err(invalid().into());
    }
    save(
        state,
        &p.company_id,
        stored,
        p.settings,
        p.rotate_webhook_token.unwrap_or(false),
    )
}

async fn inspect(state: &AppState, p: TrackerParams, discover: bool) -> Outcome<Value> {
    let _guard = state
        .engine
        .lock_tracker(&p.company_id, &p.integration_id)
        .await;
    let stored = state
        .store
        .company(&p.company_id)?
        .stored_tracker(&p.integration_id)
        .map_err(|_| missing())?;
    let i = stored.integration;
    if !i.enabled() {
        return Err(RpcError::conflict("Tracker disabled").into());
    }
    let vault = key(state)?;
    let token = Purpose::Credential
        .open(&vault, &p.company_id, &i.id, &stored.sealed_credentials)
        .map_err(|_| unavailable())?;
    let auth = TrackerAuth {
        webhook_secret: stored
            .sealed_webhook_secret
            .as_deref()
            .map(|sealed| Purpose::WebhookSecret.open(&vault, &p.company_id, &i.id, sealed))
            .transpose()
            .map_err(|_| unavailable())?,
        kind: i.auth_kind,
        token,
    };
    let value = if discover {
        rpc::result(
            state
                .engine
                .tracker_provider(i.kind)
                .discover_containers(&auth)
                .await
                .map_err(|e| RpcError::conflict(e.to_string()))?,
        )?
    } else {
        rpc::result(test(state, i.kind, &auth).await?)?
    };
    Ok(value)
}

pub(crate) async fn dispatch(
    state: &AppState,
    method: &str,
    raw: Value,
    remote: bool,
) -> Outcome<Value> {
    // Admit only the exact saved-identity shape over Connect. Never deserialize secret fields first.
    if remote
        && (matches!(
            method,
            "trackers.create" | "trackers.update" | "trackers.delete" | "trackers.sync_now"
        ) || (method == "trackers.test"
            && !raw.as_object().is_some_and(|o| {
                o.len() == 2 && o.contains_key("company_id") && o.contains_key("integration_id")
            })))
    {
        return Err(RpcError::conflict("Do this on the computer itself.").into());
    }
    match method {
        "trackers.list" => {
            let p: zerohead_core::rpc::CompaniesGetParams = parse(raw)?;
            let mut integrations = state.store.company(&p.company_id)?.tracker_views(None)?;
            for row in &mut integrations {
                row.last_report = state
                    .engine
                    .tracker_report(&p.company_id, &row.integration.id);
            }
            rpc::result(TrackersListResult { integrations })
        }
        "trackers.get" => {
            let p: TrackerParams = parse(raw)?;
            let mut result = view(
                state.store.company(&p.company_id)?.as_ref(),
                &p.integration_id,
            )?;
            result.last_report = state
                .engine
                .tracker_report(&p.company_id, &p.integration_id);
            rpc::result(result)
        }
        "trackers.create" => create(state, parse(raw)?).await,
        "trackers.update" => update(state, parse(raw)?).await,
        "trackers.delete" => {
            let p: TrackerParams = parse(raw)?;
            let _guard = state
                .engine
                .lock_tracker(&p.company_id, &p.integration_id)
                .await;
            state
                .store
                .company(&p.company_id)?
                .delete_tracker(&p.integration_id)?;
            state
                .engine
                .forget_tracker(&p.company_id, &p.integration_id);
            state.engine.publish(
                &p.company_id,
                Event::TrackerDeleted {
                    integration_id: p.integration_id,
                },
            );
            Ok(json!({}))
        }
        "trackers.test" if raw.get("integration_id").is_none() => {
            let p: TrackersTestParams = parse(raw)?;
            state
                .store
                .get_company(&p.company_id)
                .map_err(|_| missing())?;
            let auth = TrackerAuth {
                webhook_secret: None,
                kind: p.auth_kind.ok_or_else(invalid)?,
                token: credential(p.credential.ok_or_else(invalid)?)?,
            };
            rpc::result(test(state, p.kind.ok_or_else(invalid)?, &auth).await?)
        }
        "trackers.test" | "trackers.discover" => {
            inspect(state, parse(raw)?, method == "trackers.discover").await
        }
        "trackers.sync_now" => {
            let p: TrackerParams = parse(raw)?;
            let db = state.store.company(&p.company_id)?;
            db.stored_tracker(&p.integration_id)
                .map_err(|_| missing())?;
            rpc::result(
                state
                    .engine
                    .sync_tracker_report(&p.company_id, &p.integration_id)
                    .await?,
            )
        }
        "trackers.links_list" => {
            let p: TrackerLinksParams = parse(raw)?;
            if p.task_ids.as_ref().is_some_and(|ids| ids.len() > 1000) {
                return Err(invalid().into());
            }
            rpc::result(
                state
                    .store
                    .company(&p.company_id)?
                    .tracker_links(p.task_ids.as_deref())?,
            )
        }
        _ => Err(invalid().into()),
    }
}

pub(crate) fn delivery(
    state: &AppState,
    token: &str,
    headers: &axum::http::HeaderMap,
    body: &[u8],
) -> axum::http::StatusCode {
    use axum::http::StatusCode;
    let Ok(companies) = state.store.list_companies() else {
        return StatusCode::SERVICE_UNAVAILABLE;
    };
    for company in companies {
        match state
            .engine
            .accept_tracker_delivery(&company.id, token, headers, body)
        {
            Ok(true) => return StatusCode::ACCEPTED,
            Err(zerohead_engine::EngineError::Invalid(_)) => return StatusCode::UNAUTHORIZED,
            _ => continue,
        }
    }
    StatusCode::NOT_FOUND
}

pub(crate) async fn after_decision(
    state: &AppState,
    company: &CompanyId,
    approval: &Approval,
) -> Outcome<()> {
    if approval.kind != TRACKER_WRITE_KIND {
        return Ok(());
    }
    let request: TrackerWriteRequest =
        serde_json::from_str(&approval.details).map_err(|_| invalid())?;
    let outcome = if approval.status == ApprovalStatus::Approved {
        state
            .engine
            .execute_approved_tracker_write(company, &approval.id)
            .await
    } else {
        Ok(())
    };
    state.engine.publish(
        company,
        Event::ApprovalUpdated {
            approval_id: approval.id.clone(),
        },
    );
    state.engine.publish(
        company,
        Event::TrackerUpdated {
            integration_id: request.integration_id,
        },
    );
    outcome
        .map_err(|_| RpcError::conflict("Tracker write failed or is no longer applicable").into())
}
