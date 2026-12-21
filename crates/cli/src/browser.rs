//! `zerohead browser`: check Chromium readiness, inspect managed browser profiles and sessions,
//! and safely stop Zerohead-managed Chromium processes.

use std::io::Write;
use std::path::Path;

use anyhow::{Result, bail};
use clap::Subcommand;
use zerohead_browser::{inspect_browser_status, stop_managed_browsers};
use zerohead_core::{BrowserCheckStatus, BrowserStatus};
use zerohead_store::Store;

#[derive(Subcommand)]
pub enum BrowserAction {
    /// Run a preflight check for a Chromium-based browser (Chrome, Chromium, Edge, or Brave).
    Check,
    /// Show managed browser runtime settings, discovered binary, company profiles, and active sessions.
    Status,
    /// Gracefully stop active Zerohead-managed Chromium processes tracked under the data directory.
    Stop,
}

pub fn run(home: &Path, action: BrowserAction) -> Result<()> {
    let mut stdout = std::io::stdout();
    run_with_writer(home, action, &mut stdout)
}

pub(crate) fn run_with_writer(
    home: &Path,
    action: BrowserAction,
    out: &mut impl Write,
) -> Result<()> {
    match action {
        BrowserAction::Check => check(home, out),
        BrowserAction::Status => status(home, out),
        BrowserAction::Stop => stop(home, out),
    }
}

fn load_status_read_only(home: &Path) -> Result<BrowserStatus> {
    // Open read-only so `check` and `status` never create or migrate the data directory.
    let store = Store::open_read_only(home)?;
    let cfg = store.get_browser_config()?;
    Ok(inspect_browser_status(home, &cfg))
}

fn check(home: &Path, out: &mut impl Write) -> Result<()> {
    let status = load_status_read_only(home)?;
    write_check_summary(&status, out)?;
    Ok(())
}

fn status(home: &Path, out: &mut impl Write) -> Result<()> {
    let status = load_status_read_only(home)?;
    write_check_summary(&status, out)?;

    writeln!(out)?;
    writeln!(out, "Configuration:")?;
    writeln!(
        out,
        "  Binary override:      {}",
        status
            .config
            .binary_path
            .as_deref()
            .unwrap_or("(auto-detect)")
    )?;
    writeln!(
        out,
        "  Max concurrent pages: {}",
        status.config.max_concurrent_pages
    )?;
    writeln!(
        out,
        "  Idle auto-shutdown:   {}s",
        status.config.idle_shutdown_secs
    )?;

    writeln!(out)?;
    writeln!(out, "Company browser profiles ({}):", status.profiles.len())?;
    if status.profiles.is_empty() {
        writeln!(out, "  (none)")?;
    } else {
        for profile in &status.profiles {
            writeln!(out, "  - {}: {}", profile.company_id, profile.profile_dir)?;
        }
    }

    let running_count = status
        .active_sessions
        .iter()
        .filter(|session| session.running)
        .count();
    writeln!(out)?;
    writeln!(out, "Active managed sessions ({running_count}):")?;
    if status.active_sessions.is_empty() {
        writeln!(out, "  (none)")?;
    } else {
        for session in &status.active_sessions {
            let state = if session.running {
                "running"
            } else {
                "stale marker"
            };
            writeln!(
                out,
                "  - {} [{}] pid={} port={} profile={}",
                session.company_id, state, session.pid, session.debug_port, session.profile_dir
            )?;
        }
    }
    Ok(())
}

fn stop(home: &Path, out: &mut impl Write) -> Result<()> {
    let report = stop_managed_browsers(home);
    if report.stopped.is_empty()
        && report.already_exited.is_empty()
        && report.skipped_unverified.is_empty()
        && report.errors.is_empty()
    {
        writeln!(out, "No active Zerohead-managed browser sessions found.")?;
        return Ok(());
    }

    for proc in &report.stopped {
        writeln!(
            out,
            "Stopped managed browser for company {} (pid {}, profile {}).",
            proc.company_id, proc.pid, proc.profile_dir
        )?;
    }
    for proc in &report.already_exited {
        writeln!(
            out,
            "Cleaned up exited browser marker for company {} (pid {}).",
            proc.company_id, proc.pid
        )?;
    }
    for proc in &report.skipped_unverified {
        writeln!(
            out,
            "Skipped PID {} for company {}: process did not match Zerohead's managed profile (left untouched).",
            proc.pid, proc.company_id
        )?;
    }
    for err in &report.errors {
        writeln!(out, "Error: {err}")?;
    }
    if !report.errors.is_empty() {
        bail!("{}", report.errors.join("; "));
    }
    Ok(())
}

fn write_check_summary(status: &BrowserStatus, out: &mut impl Write) -> Result<()> {
    let badge = match status.status {
        BrowserCheckStatus::Ok => "ok",
        BrowserCheckStatus::Missing => "missing",
        BrowserCheckStatus::Error => "error",
    };
    writeln!(out, "Status: {badge}")?;
    writeln!(out, "Ready:  {}", if status.ready { "yes" } else { "no" })?;
    writeln!(out, "Detail: {}", status.message)?;
    if let Some(binary) = &status.binary {
        writeln!(
            out,
            "Binary: {} ({}, source: {}, executable: {})",
            binary.path,
            binary.kind.label(),
            binary.source.label(),
            if binary.executable { "yes" } else { "no" }
        )?;
        if let Some(version) = &binary.version {
            writeln!(out, "Version: {version}")?;
        }
    }
    for warning in &status.warnings {
        writeln!(out, "Warning: {warning}")?;
    }
    if let Some(hint) = &status.install_hint {
        writeln!(out, "Install hint: {hint}")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use zerohead_core::BrowserConfig;

    #[test]
    fn check_and_status_do_not_create_instance_db_on_empty_home() {
        let dir = tempfile::tempdir().unwrap();
        let mut check_buf = Vec::new();
        run_with_writer(dir.path(), BrowserAction::Check, &mut check_buf).unwrap();
        let check_out = String::from_utf8(check_buf).unwrap();
        assert!(check_out.contains("Status:"));
        assert!(check_out.contains("Ready:"));
        assert!(
            !dir.path().join("instance.sqlite").exists(),
            "check must remain strictly read-only"
        );

        let mut status_buf = Vec::new();
        run_with_writer(dir.path(), BrowserAction::Status, &mut status_buf).unwrap();
        let status_out = String::from_utf8(status_buf).unwrap();
        assert!(status_out.contains("Configuration:"));
        assert!(status_out.contains("Max concurrent pages: 4"));
        assert!(status_out.contains("Idle auto-shutdown:   600s"));
        assert!(
            !dir.path().join("instance.sqlite").exists(),
            "status must remain strictly read-only"
        );
    }

    #[test]
    fn status_reports_saved_config_profiles_and_stop_cleans_stale_markers() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let missing_bin = dir.path().join("missing-chromium-binary");
        store
            .set_browser_config(&BrowserConfig {
                binary_path: Some(missing_bin.to_string_lossy().into_owned()),
                max_concurrent_pages: 7,
                idle_shutdown_secs: 900,
                updated_at: 0,
            })
            .unwrap();
        drop(store);

        let profile_dir = dir.path().join("companies/cmp_test/browser");
        std::fs::create_dir_all(&profile_dir).unwrap();

        let runtime_dir = zerohead_browser::runtime_metadata_dir(dir.path());
        std::fs::create_dir_all(&runtime_dir).unwrap();
        std::fs::write(
            runtime_dir.join("cmp_test.json"),
            serde_json::json!({
                "company_id": "cmp_test",
                "pid": 999_999_992u32,
                "started_at": 1,
                "process_started_at": "1",
                "profile_dir": profile_dir.to_string_lossy(),
                "debug_port": 9333,
                "binary_path": missing_bin.to_string_lossy()
            })
            .to_string(),
        )
        .unwrap();

        let mut status_buf = Vec::new();
        run_with_writer(dir.path(), BrowserAction::Status, &mut status_buf).unwrap();
        let status_out = String::from_utf8(status_buf).unwrap();
        assert!(status_out.contains("Status: error"));
        assert!(status_out.contains("Ready:  no"));
        assert!(status_out.contains("Max concurrent pages: 7"));
        assert!(status_out.contains("Idle auto-shutdown:   900s"));
        assert!(status_out.contains("Company browser profiles (1):"));
        assert!(status_out.contains("cmp_test"));
        assert!(status_out.contains("stale marker"));

        let mut stop_buf = Vec::new();
        run_with_writer(dir.path(), BrowserAction::Stop, &mut stop_buf).unwrap();
        let stop_out = String::from_utf8(stop_buf).unwrap();
        assert!(stop_out.contains("Cleaned up exited browser marker"));

        let mut stop_again = Vec::new();
        run_with_writer(dir.path(), BrowserAction::Stop, &mut stop_again).unwrap();
        let stop_again_out = String::from_utf8(stop_again).unwrap();
        assert!(stop_again_out.contains("No active Zerohead-managed browser sessions found."));
    }
}
