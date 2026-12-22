//! The local server owns tracker credentials, scheduling and write authorization.
use anyhow::{Result, bail};
use clap::{Args, Subcommand};
use serde_json::json;
use std::{net::SocketAddr, path::Path};
use zerohead_core::{
    TRACKERS_API_LEVEL, TrackerSyncReport, TrackerWorkspaceInfo, TrackersListResult, enum_str,
    rpc::CompaniesListResult,
};
use zerohead_tui::client::RpcClient;

#[derive(Args)]
pub struct Options {
    /// Company ID. Required when there is more than one company.
    #[arg(long)]
    company: Option<String>,
    #[arg(long)]
    json: bool,
}

#[derive(Subcommand)]
pub enum Action {
    /// List company integrations.
    List(Options),
    /// Show connection, sync and linked task details.
    Status(Options),
    /// Check the saved credential.
    Test {
        #[arg(long)]
        id: String,
        #[command(flatten)]
        options: Options,
    },
    /// Sync one integration or all enabled integrations.
    Sync {
        #[arg(long)]
        id: Option<String>,
        #[command(flatten)]
        options: Options,
    },
}

pub fn run(home: &Path, addr: SocketAddr, action: Action) -> Result<()> {
    if !addr.ip().is_loopback() {
        bail!("Tracker commands require a loopback server")
    }
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(execute(home, addr, action))
}

async fn execute(home: &Path, addr: SocketAddr, action: Action) -> Result<()> {
    let (client, login, _events, _flags) = RpcClient::connect_local(home, addr).await?;
    if client.is_remote()
        || login.remote.is_some()
        || login
            .server
            .is_none_or(|s| s.api_level < TRACKERS_API_LEVEL)
    {
        bail!("A local server with tracker support is required")
    }
    let opts = match &action {
        Action::List(o)
        | Action::Status(o)
        | Action::Test { options: o, .. }
        | Action::Sync { options: o, .. } => o,
    };
    let company = if let Some(id) = &opts.company {
        id.clone()
    } else {
        let result: CompaniesListResult = client.call("companies.list", &json!({})).await?;
        let [company] = result.companies.as_slice() else {
            bail!("Select a company with --company <id>")
        };
        company.id.to_string()
    };
    let params = |id: &str| json!({"company_id":company,"integration_id":id});
    if let Action::Test { id, .. } = &action {
        let info: TrackerWorkspaceInfo = client.call_slow("trackers.test", &params(id)).await?;
        if opts.json {
            println!("{}", serde_json::to_string(&info)?)
        } else {
            println!(
                "Connected to {} ({})",
                info.name.escape_default(),
                info.id.escape_default()
            )
        }
        return Ok(());
    }
    let list: TrackersListResult = client
        .call("trackers.list", &json!({"company_id":company}))
        .await?;
    if let Action::Sync { id, .. } = &action {
        let mut reports = vec![];
        let mut failed = false;
        for view in list.integrations {
            let integration_id = view.integration.id;
            if !id
                .as_ref()
                .map_or(view.enabled, |id| id == integration_id.as_str())
            {
                continue;
            }
            let r = client
                .call_slow::<_, TrackerSyncReport>(
                    "trackers.sync_now",
                    &params(integration_id.as_str()),
                )
                .await
                .unwrap_or_else(|_| TrackerSyncReport {
                    error: Some("Sync unavailable".into()),
                    ..Default::default()
                });
            failed |= r.error.is_some();
            if !opts.json {
                println!(
                    "{integration_id}  created {}  updated {}  pushed {}  queued {}  skipped {}  {}",
                    r.pulled_created,
                    r.pulled_updated,
                    r.pushed_count,
                    r.queued_approvals,
                    r.skipped_echoes,
                    r.error.as_deref().unwrap_or("ok")
                )
            }
            reports.push(json!({"integration_id":integration_id,"report":r}));
        }
        if id.is_some() && reports.is_empty() {
            bail!("Unknown tracker")
        }
        if opts.json {
            println!("{}", json!({"reports":reports}))
        }
        if failed {
            bail!("One or more tracker syncs failed")
        }
    } else if opts.json {
        println!("{}", serde_json::to_string(&list)?)
    } else {
        for view in list.integrations {
            let i = view.integration;
            println!(
                "{}  {}  {}  {}",
                i.id,
                enum_str(&i.kind),
                i.name.escape_default(),
                if view.enabled { "enabled" } else { "disabled" }
            );
            if matches!(action, Action::Status(_)) {
                println!(
                    "  {}  {}  poll {}s  last sync (ms) {}  linked tasks {}  {}",
                    enum_str(&i.last_sync_status),
                    enum_str(&i.sync_mode),
                    i.poll_interval_s,
                    i.last_synced_at
                        .map(|v| v.to_string())
                        .as_deref()
                        .unwrap_or("never"),
                    view.linked_task_count,
                    i.last_error.as_deref().unwrap_or("")
                );
            }
        }
    }
    Ok(())
}
