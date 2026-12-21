//! Managed Chromium lifecycle, per-company profile isolation, multi-tab CDP sessions,
//! redirect/SSRF interception, concurrency capping, idle auto-shutdown, and safe process stop.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use process_wrap::tokio::{ChildWrapper, CommandWrap, KillOnDrop};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, Signal, System, UpdateKind};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::{Mutex, RwLock};
use tokio::task::JoinHandle;
use zerohead_core::{
    BrowserConfig, BrowserPolicy, BrowserProfileInfo, BrowserRuntimeProcessInfo, now_ms,
};

use crate::ax::{AxSerializeOptions, AxSnapshot, serialize_ax_tree};
use crate::cdp::{CdpClient, CdpEvent};
use crate::diagnostics::{
    BrowserDiagnosticsExport, DEFAULT_DIAGNOSTICS_CAPACITY, DiagnosticsCollector,
    DiagnosticsTabSummary,
};
use crate::discovery::{detect_browser_binary, is_windows_exe, is_wsl};
use crate::security::{HostResolver, SystemDnsResolver, validate_navigation_url};
use crate::{BrowserError, Result};

const LAUNCH_TIMEOUT: Duration = Duration::from_secs(15);
const GRACEFUL_STOP_TIMEOUT: Duration = Duration::from_secs(3);

/// Options for launching a managed Chromium process.
#[derive(Debug, Clone)]
pub struct LaunchOptions {
    pub headless: bool,
    pub extra_args: Vec<String>,
}

impl Default for LaunchOptions {
    fn default() -> Self {
        Self {
            headless: true,
            extra_args: Vec::new(),
        }
    }
}

/// Active tab state tracked inside a [`BrowserSession`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TabInfo {
    pub tab_id: String,
    pub target_id: String,
    pub session_id: String,
    pub url: String,
    pub title: String,
    pub active: bool,
}

/// Persisted lightweight runtime marker under `<data dir>/browser/runtime/<company_id>.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct RuntimeMetadataRecord {
    pub company_id: String,
    pub pid: u32,
    pub started_at: i64,
    #[serde(default)]
    pub process_started_at: Option<String>,
    pub profile_dir: String,
    pub debug_port: u16,
    pub binary_path: String,
}

/// Structured outcome of `stop_managed_browsers`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StopReport {
    pub stopped: Vec<BrowserRuntimeProcessInfo>,
    pub already_exited: Vec<BrowserRuntimeProcessInfo>,
    pub skipped_unverified: Vec<BrowserRuntimeProcessInfo>,
    pub errors: Vec<String>,
}

/// Validates that `company_id` is safe to embed as a single path component.
pub fn validate_company_id(company_id: &str) -> Result<()> {
    let valid = !company_id.is_empty()
        && company_id != "."
        && company_id != ".."
        && !company_id.contains('/')
        && !company_id.contains('\\')
        && !company_id.contains('\0');
    if !valid {
        return Err(BrowserError::InvalidCompanyId {
            company_id: company_id.to_owned(),
        });
    }
    Ok(())
}

/// Returns the isolated persistent profile directory for a company:
/// `<data dir>/companies/<company_id>/browser`.
pub fn company_profile_dir(data_dir: &Path, company_id: &str) -> Result<PathBuf> {
    validate_company_id(company_id)?;
    Ok(data_dir.join("companies").join(company_id).join("browser"))
}

/// Returns the runtime metadata directory: `<data dir>/browser/runtime`.
pub fn runtime_metadata_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("browser").join("runtime")
}

fn runtime_metadata_path(data_dir: &Path, company_id: &str) -> Result<PathBuf> {
    validate_company_id(company_id)?;
    Ok(runtime_metadata_dir(data_dir).join(format!("{company_id}.json")))
}

/// Lists all isolated company browser profile directories found under `<data dir>/companies/*/browser`.
pub fn list_company_profiles(data_dir: &Path) -> Vec<BrowserProfileInfo> {
    let companies_dir = data_dir.join("companies");
    let Ok(entries) = std::fs::read_dir(&companies_dir) else {
        return Vec::new();
    };
    let mut profiles = Vec::new();
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_dir() {
            continue;
        }
        let company_id = entry.file_name().to_string_lossy().into_owned();
        if company_id.starts_with('.') {
            continue;
        }
        let browser_dir = entry.path().join("browser");
        if browser_dir.is_dir() {
            profiles.push(BrowserProfileInfo {
                company_id,
                profile_dir: browser_dir.to_string_lossy().into_owned(),
            });
        }
    }
    profiles.sort_by(|a, b| a.company_id.cmp(&b.company_id));
    profiles
}

fn read_runtime_records(data_dir: &Path) -> Vec<(PathBuf, RuntimeMetadataRecord)> {
    let dir = runtime_metadata_dir(data_dir);
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut records = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let Ok(raw) = std::fs::read_to_string(&path) else {
            continue;
        };
        if let Ok(record) = serde_json::from_str::<RuntimeMetadataRecord>(&raw) {
            records.push((path, record));
        }
    }
    records.sort_by(|a, b| a.1.company_id.cmp(&b.1.company_id));
    records
}

fn query_process_start_token(pid: u32) -> Option<String> {
    let mut system = System::new().ok()?;
    let target = Pid::from_u32(pid);
    system.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[target]),
        true,
        ProcessRefreshKind::nothing(),
    );
    let proc = system.process(target)?;
    let start = proc.start_time();
    (start != 0).then(|| start.to_string())
}

/// Verifies whether `record.pid` is currently running AND belongs to this Zerohead-managed
/// Chromium profile (by matching start time and `--user-data-dir` command-line argument).
fn verify_managed_process(system: &System, record: &RuntimeMetadataRecord) -> ProcessMatch {
    let target = Pid::from_u32(record.pid);
    let Some(proc) = system.process(target) else {
        return ProcessMatch::NotRunning;
    };
    if let Some(expected_start) = record.process_started_at.as_deref() {
        let actual_start = proc.start_time();
        if actual_start == 0 || actual_start.to_string() != expected_start {
            return ProcessMatch::Unverified;
        }
    }
    let cmd_joined = proc
        .cmd()
        .iter()
        .map(|arg| arg.to_string_lossy())
        .collect::<Vec<_>>()
        .join(" ");
    let has_profile_flag =
        cmd_joined.contains("--user-data-dir") && cmd_joined.contains(&record.profile_dir);
    if has_profile_flag {
        ProcessMatch::VerifiedManaged
    } else {
        ProcessMatch::Unverified
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProcessMatch {
    NotRunning,
    VerifiedManaged,
    Unverified,
}

fn to_runtime_process_info(
    record: &RuntimeMetadataRecord,
    running: bool,
) -> BrowserRuntimeProcessInfo {
    BrowserRuntimeProcessInfo {
        company_id: record.company_id.clone(),
        pid: record.pid,
        started_at: record.started_at,
        process_started_at: record.process_started_at.clone(),
        profile_dir: record.profile_dir.clone(),
        debug_port: record.debug_port,
        binary_path: record.binary_path.clone(),
        running,
    }
}

/// Lists tracked managed browser runtime records, verifying live process ownership so stale or
/// recycled PIDs are never reported as running.
pub fn list_runtime_processes(data_dir: &Path) -> Vec<BrowserRuntimeProcessInfo> {
    let records = read_runtime_records(data_dir);
    if records.is_empty() {
        return Vec::new();
    }
    let pids: Vec<Pid> = records.iter().map(|(_, r)| Pid::from_u32(r.pid)).collect();
    let Ok(mut system) = System::new() else {
        return records
            .into_iter()
            .map(|(_, record)| to_runtime_process_info(&record, false))
            .collect();
    };
    system.refresh_processes_specifics(
        ProcessesToUpdate::Some(&pids),
        true,
        ProcessRefreshKind::nothing().with_cmd(UpdateKind::Always),
    );
    records
        .into_iter()
        .map(|(_, record)| {
            let running = verify_managed_process(&system, &record) == ProcessMatch::VerifiedManaged;
            to_runtime_process_info(&record, running)
        })
        .collect()
}

/// Gracefully shuts down all active Zerohead-managed Chromium processes tracked under
/// `<data dir>/browser/runtime/`.
///
/// Always verifies process start time and `--user-data-dir` ownership before signaling so
/// unrelated user browsers are never touched.
pub fn stop_managed_browsers(data_dir: &Path) -> StopReport {
    let records = read_runtime_records(data_dir);
    let mut report = StopReport::default();
    if records.is_empty() {
        return report;
    }

    let pids: Vec<Pid> = records.iter().map(|(_, r)| Pid::from_u32(r.pid)).collect();
    let mut system = match System::new() {
        Ok(sys) => sys,
        Err(err) => {
            report
                .errors
                .push(format!("failed to inspect host processes: {err}"));
            return report;
        }
    };
    system.refresh_processes_specifics(
        ProcessesToUpdate::Some(&pids),
        true,
        ProcessRefreshKind::nothing().with_cmd(UpdateKind::Always),
    );

    for (marker_path, record) in records {
        match verify_managed_process(&system, &record) {
            ProcessMatch::NotRunning => {
                let _ = std::fs::remove_file(&marker_path);
                report
                    .already_exited
                    .push(to_runtime_process_info(&record, false));
            }
            ProcessMatch::Unverified => {
                // Never signal a process whose identity/profile does not match our marker.
                report
                    .skipped_unverified
                    .push(to_runtime_process_info(&record, false));
            }
            ProcessMatch::VerifiedManaged => {
                let target = Pid::from_u32(record.pid);
                if let Some(proc) = system.process(target) {
                    let sent = proc.kill_with(Signal::Term).unwrap_or_else(|| proc.kill());
                    if !sent {
                        report.errors.push(format!(
                            "failed to signal managed browser PID {} for company {}",
                            record.pid, record.company_id
                        ));
                        continue;
                    }
                }
                let deadline = Instant::now() + GRACEFUL_STOP_TIMEOUT;
                loop {
                    system.refresh_processes_specifics(
                        ProcessesToUpdate::Some(&[target]),
                        true,
                        ProcessRefreshKind::nothing().with_cmd(UpdateKind::Always),
                    );
                    if verify_managed_process(&system, &record) != ProcessMatch::VerifiedManaged {
                        break;
                    }
                    if Instant::now() >= deadline {
                        if let Some(proc) = system.process(target) {
                            let _ = proc.kill();
                        }
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
                let _ = std::fs::remove_file(&marker_path);
                report.stopped.push(to_runtime_process_info(&record, false));
            }
        }
    }

    report
}

fn write_runtime_record(data_dir: &Path, record: &RuntimeMetadataRecord) -> Result<PathBuf> {
    let dir = runtime_metadata_dir(data_dir);
    std::fs::create_dir_all(&dir)?;
    let path = runtime_metadata_path(data_dir, &record.company_id)?;
    let payload = serde_json::to_string_pretty(record)?;
    std::fs::write(&path, payload)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(path)
}

/// Converts a Linux path to a Windows path when launching a Windows `.exe` browser under WSL.
fn format_profile_dir_for_binary(binary_path: &Path, profile_dir: &Path) -> String {
    if is_wsl()
        && is_windows_exe(binary_path)
        && let Ok(output) = std::process::Command::new("wslpath")
            .arg("-w")
            .arg(profile_dir)
            .output()
        && output.status.success()
    {
        let converted = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        if !converted.is_empty() {
            return converted;
        }
    }
    profile_dir.to_string_lossy().into_owned()
}

fn parse_devtools_ws_url(line: &str) -> Option<String> {
    let marker = "DevTools listening on ";
    let idx = line.find(marker)?;
    let url = line[idx + marker.len()..].trim();
    url.starts_with("ws://").then(|| url.to_owned())
}

fn extract_ws_port(ws_url: &str) -> u16 {
    url::Url::parse(ws_url)
        .ok()
        .and_then(|u| u.port())
        .unwrap_or(0)
}

struct ManagedChild {
    child: Box<dyn ChildWrapper>,
    marker_path: Option<PathBuf>,
    _stderr_drain: JoinHandle<()>,
}

struct SessionInnerState {
    tabs: Vec<TabInfo>,
    session_to_tab: HashMap<String, String>,
    snapshots: HashMap<String, AxSnapshot>,
    last_blocked_error: HashMap<String, String>,
}

/// Active managed browser session for one company (wrapping a CDP connection and optional owned
/// Chromium child process).
pub struct BrowserSession {
    company_id: String,
    profile_dir: PathBuf,
    cdp: CdpClient,
    policy: Arc<RwLock<BrowserPolicy>>,
    resolver: Arc<dyn HostResolver>,
    state: Arc<Mutex<SessionInnerState>>,
    diagnostics: Arc<Mutex<DiagnosticsCollector>>,
    next_tab_seq: AtomicU64,
    global_pages: Arc<AtomicU32>,
    max_concurrent_pages: Arc<AtomicU32>,
    last_activity: Arc<Mutex<Instant>>,
    event_router: Mutex<Option<JoinHandle<()>>>,
    process: Mutex<Option<ManagedChild>>,
}

impl std::fmt::Debug for BrowserSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BrowserSession")
            .field("company_id", &self.company_id)
            .field("profile_dir", &self.profile_dir)
            .finish()
    }
}

impl BrowserSession {
    /// Connects a [`BrowserSession`] directly to an existing CDP WebSocket endpoint (used for
    /// mock-CDP tests and internal wiring after Chromium launch).
    pub async fn connect_cdp(
        company_id: impl Into<String>,
        profile_dir: PathBuf,
        ws_url: &str,
        policy: BrowserPolicy,
        resolver: Arc<dyn HostResolver>,
        max_concurrent_pages: u32,
    ) -> Result<Self> {
        let company_id = company_id.into();
        validate_company_id(&company_id)?;
        let cdp = CdpClient::connect(ws_url).await?;
        let global_pages = Arc::new(AtomicU32::new(0));
        let max_pages = Arc::new(AtomicU32::new(max_concurrent_pages.max(1)));
        Ok(Self::from_parts(
            company_id,
            profile_dir,
            cdp,
            policy,
            resolver,
            global_pages,
            max_pages,
            None,
        ))
    }

    #[allow(clippy::too_many_arguments)]
    fn from_parts(
        company_id: String,
        profile_dir: PathBuf,
        cdp: CdpClient,
        policy: BrowserPolicy,
        resolver: Arc<dyn HostResolver>,
        global_pages: Arc<AtomicU32>,
        max_concurrent_pages: Arc<AtomicU32>,
        process: Option<ManagedChild>,
    ) -> Self {
        let policy = Arc::new(RwLock::new(policy));
        let state = Arc::new(Mutex::new(SessionInnerState {
            tabs: Vec::new(),
            session_to_tab: HashMap::new(),
            snapshots: HashMap::new(),
            last_blocked_error: HashMap::new(),
        }));
        let diagnostics = Arc::new(Mutex::new(DiagnosticsCollector::new(
            DEFAULT_DIAGNOSTICS_CAPACITY,
        )));
        let last_activity = Arc::new(Mutex::new(Instant::now()));

        let router_handle = spawn_event_router(
            cdp.clone(),
            Arc::clone(&policy),
            Arc::clone(&resolver),
            Arc::clone(&state),
            Arc::clone(&diagnostics),
        );

        Self {
            company_id,
            profile_dir,
            cdp,
            policy,
            resolver,
            state,
            diagnostics,
            next_tab_seq: AtomicU64::new(1),
            global_pages,
            max_concurrent_pages,
            last_activity,
            event_router: Mutex::new(Some(router_handle)),
            process: Mutex::new(process),
        }
    }

    pub fn company_id(&self) -> &str {
        &self.company_id
    }

    pub fn profile_dir(&self) -> &Path {
        &self.profile_dir
    }

    pub fn cdp(&self) -> &CdpClient {
        &self.cdp
    }

    pub async fn last_activity(&self) -> Instant {
        *self.last_activity.lock().await
    }

    async fn touch(&self) {
        *self.last_activity.lock().await = Instant::now();
    }

    /// Updates the live security policy applied to future navigations and redirects.
    pub async fn update_policy(&self, policy: BrowserPolicy) {
        *self.policy.write().await = policy;
    }

    /// Creates a new managed tab via `Target.createTarget` (`about:blank` internally), attaches
    /// a flattened CDP session, enables Page/Runtime/Network/Log/Fetch interception, and
    /// optionally navigates to `initial_url` after full security validation.
    pub async fn create_tab(&self, initial_url: Option<&str>) -> Result<TabInfo> {
        self.touch().await;
        // Validate any initial URL before consuming a tab slot.
        let validated_initial = match initial_url {
            Some(raw) => {
                let policy = self.policy.read().await.clone();
                let validated =
                    validate_navigation_url(raw, &policy, self.resolver.as_ref()).await?;
                Some(validated)
            }
            None => None,
        };

        let limit = self.max_concurrent_pages.load(Ordering::Acquire);
        loop {
            let current = self.global_pages.load(Ordering::Acquire);
            if current >= limit {
                return Err(BrowserError::PageLimitReached { limit });
            }
            if self
                .global_pages
                .compare_exchange(current, current + 1, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                break;
            }
        }

        let created = self
            .cdp
            .send("Target.createTarget", json!({ "url": "about:blank" }))
            .await;
        let target_id = match created {
            Ok(val) => match val.get("targetId").and_then(Value::as_str) {
                Some(id) => id.to_owned(),
                None => {
                    self.global_pages.fetch_sub(1, Ordering::AcqRel);
                    return Err(BrowserError::CdpProtocol {
                        method: "Target.createTarget".to_owned(),
                        code: -32603,
                        message: "missing targetId in response".to_owned(),
                    });
                }
            },
            Err(err) => {
                self.global_pages.fetch_sub(1, Ordering::AcqRel);
                return Err(err);
            }
        };

        let attached = self
            .cdp
            .send(
                "Target.attachToTarget",
                json!({ "targetId": target_id, "flatten": true }),
            )
            .await;
        let session_id = match attached {
            Ok(val) => match val.get("sessionId").and_then(Value::as_str) {
                Some(id) => id.to_owned(),
                None => {
                    let _ = self
                        .cdp
                        .send("Target.closeTarget", json!({ "targetId": target_id }))
                        .await;
                    self.global_pages.fetch_sub(1, Ordering::AcqRel);
                    return Err(BrowserError::CdpProtocol {
                        method: "Target.attachToTarget".to_owned(),
                        code: -32603,
                        message: "missing sessionId in response".to_owned(),
                    });
                }
            },
            Err(err) => {
                let _ = self
                    .cdp
                    .send("Target.closeTarget", json!({ "targetId": target_id }))
                    .await;
                self.global_pages.fetch_sub(1, Ordering::AcqRel);
                return Err(err);
            }
        };

        let tab_id = format!("tab-{}", self.next_tab_seq.fetch_add(1, Ordering::Relaxed));
        let tab = TabInfo {
            tab_id: tab_id.clone(),
            target_id: target_id.clone(),
            session_id: session_id.clone(),
            url: "about:blank".to_owned(),
            title: String::new(),
            active: true,
        };

        {
            let mut st = self.state.lock().await;
            for existing in &mut st.tabs {
                existing.active = false;
            }
            st.session_to_tab.insert(session_id.clone(), tab_id.clone());
            st.tabs.push(tab.clone());
        }

        // Enable core inspection and request-interception domains on the new tab session.
        let enable_res: Result<()> = async {
            self.cdp
                .send_to_session(&session_id, "Page.enable", json!({}))
                .await?;
            self.cdp
                .send_to_session(&session_id, "Runtime.enable", json!({}))
                .await?;
            self.cdp
                .send_to_session(&session_id, "Network.enable", json!({}))
                .await?;
            self.cdp
                .send_to_session(&session_id, "Log.enable", json!({}))
                .await?;
            self.cdp
                .send_to_session(
                    &session_id,
                    "Fetch.enable",
                    json!({
                        "patterns": [{
                            "urlPattern": "*",
                            "requestStage": "Request"
                        }]
                    }),
                )
                .await?;
            Ok(())
        }
        .await;

        if let Err(err) = enable_res {
            let _ = self.close_tab(&tab_id).await;
            return Err(err);
        }

        if let Some(validated) = validated_initial {
            self.navigate(&tab_id, validated.url.as_str()).await?;
        }

        let st = self.state.lock().await;
        Ok(st
            .tabs
            .iter()
            .find(|t| t.tab_id == tab_id)
            .cloned()
            .unwrap_or(tab))
    }

    /// Returns all currently open tabs in this session.
    pub async fn list_tabs(&self) -> Vec<TabInfo> {
        self.touch().await;
        self.state.lock().await.tabs.clone()
    }

    /// Switches/activates an existing tab via `Target.activateTarget`.
    pub async fn switch_tab(&self, tab_id: &str) -> Result<TabInfo> {
        self.touch().await;
        let target_id = {
            let st = self.state.lock().await;
            st.tabs
                .iter()
                .find(|t| t.tab_id == tab_id)
                .map(|t| t.target_id.clone())
                .ok_or_else(|| BrowserError::TabNotFound {
                    tab_id: tab_id.to_owned(),
                })?
        };
        self.cdp
            .send("Target.activateTarget", json!({ "targetId": target_id }))
            .await?;

        let mut st = self.state.lock().await;
        let mut selected = None;
        for tab in &mut st.tabs {
            tab.active = tab.tab_id == tab_id;
            if tab.active {
                selected = Some(tab.clone());
            }
        }
        selected.ok_or_else(|| BrowserError::TabNotFound {
            tab_id: tab_id.to_owned(),
        })
    }

    /// Closes a tab via `Target.closeTarget` and releases its page concurrency slot.
    pub async fn close_tab(&self, tab_id: &str) -> Result<()> {
        self.touch().await;
        let removed = {
            let mut st = self.state.lock().await;
            let Some(pos) = st.tabs.iter().position(|t| t.tab_id == tab_id) else {
                return Err(BrowserError::TabNotFound {
                    tab_id: tab_id.to_owned(),
                });
            };
            let tab = st.tabs.remove(pos);
            st.session_to_tab.remove(&tab.session_id);
            st.snapshots.remove(&tab.tab_id);
            st.last_blocked_error.remove(&tab.tab_id);
            if tab.active
                && let Some(first) = st.tabs.first_mut()
            {
                first.active = true;
            }
            tab
        };
        self.global_pages.fetch_sub(1, Ordering::AcqRel);
        let _ = self
            .cdp
            .send(
                "Target.closeTarget",
                json!({ "targetId": removed.target_id }),
            )
            .await;
        Ok(())
    }

    /// Navigates `tab_id` to `raw_url` after validating scheme, domain policy, DNS, and SSRF IP
    /// rules. Any redirect or sub-frame navigation to a disallowed target is intercepted and
    /// rejected by the `Fetch.requestPaused` guard.
    pub async fn navigate(&self, tab_id: &str, raw_url: &str) -> Result<String> {
        self.touch().await;
        let session_id = {
            let mut st = self.state.lock().await;
            st.last_blocked_error.remove(tab_id);
            st.tabs
                .iter()
                .find(|t| t.tab_id == tab_id)
                .map(|t| t.session_id.clone())
                .ok_or_else(|| BrowserError::TabNotFound {
                    tab_id: tab_id.to_owned(),
                })?
        };

        let policy = self.policy.read().await.clone();
        let validated =
            match validate_navigation_url(raw_url, &policy, self.resolver.as_ref()).await {
                Ok(v) => {
                    self.diagnostics.lock().await.push_policy_event(
                        tab_id,
                        v.url.as_str(),
                        true,
                        "navigation allowed",
                    );
                    v
                }
                Err(err) => {
                    self.diagnostics.lock().await.push_policy_event(
                        tab_id,
                        raw_url,
                        false,
                        &err.to_string(),
                    );
                    return Err(err);
                }
            };

        let result = self
            .cdp
            .send_to_session(
                &session_id,
                "Page.navigate",
                json!({ "url": validated.url.as_str() }),
            )
            .await?;

        if let Some(error_text) = result.get("errorText").and_then(Value::as_str) {
            if let Some(blocked_reason) = self.state.lock().await.last_blocked_error.remove(tab_id)
            {
                return Err(BrowserError::SsrfBlocked {
                    url: validated.url.to_string(),
                    ip: "redirect-blocked".to_owned(),
                    reason: blocked_reason,
                });
            }
            return Err(BrowserError::CdpProtocol {
                method: "Page.navigate".to_owned(),
                code: -32000,
                message: error_text.to_owned(),
            });
        }

        // Check if an immediate redirect was intercepted by Fetch.requestPaused.
        if let Some(blocked_reason) = self.state.lock().await.last_blocked_error.remove(tab_id) {
            return Err(BrowserError::SsrfBlocked {
                url: validated.url.to_string(),
                ip: "redirect-blocked".to_owned(),
                reason: blocked_reason,
            });
        }

        {
            let mut st = self.state.lock().await;
            if let Some(tab) = st.tabs.iter_mut().find(|t| t.tab_id == tab_id) {
                tab.url = validated.url.to_string();
            }
        }
        Ok(validated.url.to_string())
    }

    /// Queries `Accessibility.getFullAXTree` for `tab_id`, serializes it with deterministic
    /// `[e1]`..`[eN]` refs and untrusted-data framing, and caches the ref mapping on the tab.
    pub async fn snapshot_ax_tree(
        &self,
        tab_id: &str,
        options: AxSerializeOptions,
    ) -> Result<AxSnapshot> {
        self.touch().await;
        let (session_id, url, title) = {
            let st = self.state.lock().await;
            st.tabs
                .iter()
                .find(|t| t.tab_id == tab_id)
                .map(|t| (t.session_id.clone(), t.url.clone(), t.title.clone()))
                .ok_or_else(|| BrowserError::TabNotFound {
                    tab_id: tab_id.to_owned(),
                })?
        };

        let raw_tree = self
            .cdp
            .send_to_session(&session_id, "Accessibility.getFullAXTree", json!({}))
            .await?;
        let snapshot = serialize_ax_tree(&raw_tree, &url, &title, options);
        self.state
            .lock()
            .await
            .snapshots
            .insert(tab_id.to_owned(), snapshot.clone());
        Ok(snapshot)
    }

    /// Resolves a short AX ref (e.g. `"e3"` or `"[e3]"`) from the latest snapshot of `tab_id` to
    /// its `backendDOMNodeId`.
    pub async fn resolve_ref(&self, tab_id: &str, ref_id: &str) -> Option<i64> {
        let key = ref_id.trim().trim_start_matches('[').trim_end_matches(']');
        self.state
            .lock()
            .await
            .snapshots
            .get(tab_id)
            .and_then(|snap| snap.refs.get(key).copied())
    }

    /// Exports bounded console logs, failed network requests, policy events, and active tabs.
    pub async fn export_diagnostics(&self) -> BrowserDiagnosticsExport {
        self.touch().await;
        let tabs: Vec<DiagnosticsTabSummary> = self
            .state
            .lock()
            .await
            .tabs
            .iter()
            .map(|t| DiagnosticsTabSummary {
                tab_id: t.tab_id.clone(),
                url: t.url.clone(),
                title: t.title.clone(),
                active: t.active,
            })
            .collect();
        self.diagnostics.lock().await.export(
            &self.company_id,
            &self.profile_dir.to_string_lossy(),
            tabs,
        )
    }

    /// Gracefully shuts down the CDP connection, event router, and owned Chromium process tree.
    pub async fn shutdown(&self) {
        if let Some(handle) = self.event_router.lock().await.take() {
            handle.abort();
        }
        let open_tabs = {
            let mut st = self.state.lock().await;
            let count = st.tabs.len() as u32;
            st.tabs.clear();
            st.session_to_tab.clear();
            count
        };
        if open_tabs > 0 {
            self.global_pages
                .fetch_update(Ordering::AcqRel, Ordering::Acquire, |cur| {
                    Some(cur.saturating_sub(open_tabs))
                })
                .ok();
        }
        let _ = self.cdp.send("Browser.close", json!({})).await;
        self.cdp.close().await;

        if let Some(mut managed) = self.process.lock().await.take() {
            let _ = managed.child.start_kill();
            let _ = tokio::time::timeout(Duration::from_secs(3), managed.child.inner_mut().wait())
                .await;
            managed._stderr_drain.abort();
            if let Some(marker) = managed.marker_path {
                let _ = std::fs::remove_file(marker);
            }
        }
    }
}

fn spawn_event_router(
    cdp: CdpClient,
    policy: Arc<RwLock<BrowserPolicy>>,
    resolver: Arc<dyn HostResolver>,
    state: Arc<Mutex<SessionInnerState>>,
    diagnostics: Arc<Mutex<DiagnosticsCollector>>,
) -> JoinHandle<()> {
    let mut rx = cdp.subscribe();
    tokio::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(event) => {
                    handle_cdp_event(&cdp, &policy, &resolver, &state, &diagnostics, event).await;
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                    tracing::warn!("CDP event router lagged by {n} events");
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    })
}

async fn handle_cdp_event(
    cdp: &CdpClient,
    policy: &Arc<RwLock<BrowserPolicy>>,
    resolver: &Arc<dyn HostResolver>,
    state: &Arc<Mutex<SessionInnerState>>,
    diagnostics: &Arc<Mutex<DiagnosticsCollector>>,
    event: CdpEvent,
) {
    let tab_id = match event.session_id.as_deref() {
        Some(sid) => state
            .lock()
            .await
            .session_to_tab
            .get(sid)
            .cloned()
            .unwrap_or_else(|| sid.to_owned()),
        None => "browser".to_owned(),
    };

    match event.method.as_str() {
        "Fetch.requestPaused" => {
            let Some(session_id) = event.session_id.clone() else {
                return;
            };
            let cdp = cdp.clone();
            let policy = Arc::clone(policy);
            let resolver = Arc::clone(resolver);
            let state = Arc::clone(state);
            let diagnostics = Arc::clone(diagnostics);
            tokio::spawn(async move {
                handle_fetch_request_paused(
                    &cdp,
                    &session_id,
                    &tab_id,
                    &event.params,
                    &policy,
                    &resolver,
                    &state,
                    &diagnostics,
                )
                .await;
            });
        }
        "Page.frameNavigated" => {
            if let Some(frame) = event.params.get("frame")
                && frame.get("parentId").is_none()
                && let Some(url) = frame.get("url").and_then(Value::as_str)
            {
                let mut st = state.lock().await;
                if let Some(tab) = st.tabs.iter_mut().find(|t| t.tab_id == tab_id) {
                    tab.url = url.to_owned();
                }
            }
        }
        "Target.targetInfoChanged" => {
            if let Some(info) = event.params.get("targetInfo")
                && let Some(target_id) = info.get("targetId").and_then(Value::as_str)
            {
                let mut st = state.lock().await;
                if let Some(tab) = st.tabs.iter_mut().find(|t| t.target_id == target_id) {
                    if let Some(url) = info.get("url").and_then(Value::as_str) {
                        tab.url = url.to_owned();
                    }
                    if let Some(title) = info.get("title").and_then(Value::as_str) {
                        tab.title = title.to_owned();
                    }
                }
            }
        }
        "Runtime.consoleAPICalled"
        | "Runtime.exceptionThrown"
        | "Log.entryAdded"
        | "Network.requestWillBeSent"
        | "Network.loadingFailed"
        | "Network.responseReceived"
        | "Network.loadingFinished" => {
            diagnostics
                .lock()
                .await
                .ingest_cdp_event(&tab_id, &event.method, &event.params);
        }
        _ => {}
    }
}

#[allow(clippy::too_many_arguments)]
async fn handle_fetch_request_paused(
    cdp: &CdpClient,
    session_id: &str,
    tab_id: &str,
    params: &Value,
    policy: &Arc<RwLock<BrowserPolicy>>,
    resolver: &Arc<dyn HostResolver>,
    state: &Arc<Mutex<SessionInnerState>>,
    diagnostics: &Arc<Mutex<DiagnosticsCollector>>,
) {
    let Some(request_id) = params.get("requestId").and_then(Value::as_str) else {
        return;
    };
    let req_url = params
        .get("request")
        .and_then(|r| r.get("url"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    let resource_type = params
        .get("resourceType")
        .and_then(Value::as_str)
        .unwrap_or("Other");
    let is_redirect = params
        .get("redirectedRequestId")
        .and_then(Value::as_str)
        .is_some();
    let is_document = resource_type == "Document";

    // Allow internal about:blank initialization when not a redirect.
    if req_url == "about:blank" && !is_redirect {
        let _ = cdp
            .send_to_session(
                session_id,
                "Fetch.continueRequest",
                json!({ "requestId": request_id }),
            )
            .await;
        return;
    }

    // Permit inline data:/blob: subresources (e.g. inline images) when they are NOT document
    // navigations or redirects.
    if !is_document
        && !is_redirect
        && (req_url.starts_with("data:") || req_url.starts_with("blob:"))
    {
        let _ = cdp
            .send_to_session(
                session_id,
                "Fetch.continueRequest",
                json!({ "requestId": request_id }),
            )
            .await;
        return;
    }

    let current_policy = policy.read().await.clone();
    match validate_navigation_url(req_url, &current_policy, resolver.as_ref()).await {
        Ok(_) => {
            if is_document || is_redirect {
                diagnostics.lock().await.push_policy_event(
                    tab_id,
                    req_url,
                    true,
                    if is_redirect {
                        "redirect allowed"
                    } else {
                        "request allowed"
                    },
                );
            }
            let _ = cdp
                .send_to_session(
                    session_id,
                    "Fetch.continueRequest",
                    json!({ "requestId": request_id }),
                )
                .await;
        }
        Err(err) => {
            let reason = err.to_string();
            diagnostics
                .lock()
                .await
                .push_policy_event(tab_id, req_url, false, &reason);
            if is_document || is_redirect {
                state
                    .lock()
                    .await
                    .last_blocked_error
                    .insert(tab_id.to_owned(), reason);
            }
            let _ = cdp
                .send_to_session(
                    session_id,
                    "Fetch.failRequest",
                    json!({
                        "requestId": request_id,
                        "errorReason": "BlockedByClient"
                    }),
                )
                .await;
        }
    }
}

/// Unified manager owning at most one managed Chromium process per active company profile,
/// enforcing global concurrency limits and idle auto-shutdown.
pub struct BrowserManager {
    data_dir: PathBuf,
    config: RwLock<BrowserConfig>,
    resolver: Arc<dyn HostResolver>,
    sessions: Mutex<HashMap<String, Arc<BrowserSession>>>,
    global_pages: Arc<AtomicU32>,
    max_concurrent_pages: Arc<AtomicU32>,
}

impl std::fmt::Debug for BrowserManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BrowserManager")
            .field("data_dir", &self.data_dir)
            .finish()
    }
}

impl BrowserManager {
    pub fn new(data_dir: impl Into<PathBuf>, config: BrowserConfig) -> Self {
        Self::with_resolver(data_dir, config, Arc::new(SystemDnsResolver))
    }

    pub fn with_resolver(
        data_dir: impl Into<PathBuf>,
        config: BrowserConfig,
        resolver: Arc<dyn HostResolver>,
    ) -> Self {
        let max_pages = config.max_concurrent_pages.max(1);
        Self {
            data_dir: data_dir.into(),
            config: RwLock::new(config),
            resolver,
            sessions: Mutex::new(HashMap::new()),
            global_pages: Arc::new(AtomicU32::new(0)),
            max_concurrent_pages: Arc::new(AtomicU32::new(max_pages)),
        }
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub async fn update_config(&self, config: BrowserConfig) {
        self.max_concurrent_pages
            .store(config.max_concurrent_pages.max(1), Ordering::Release);
        *self.config.write().await = config;
    }

    pub async fn active_company_ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = self.sessions.lock().await.keys().cloned().collect();
        ids.sort();
        ids
    }

    pub async fn get_session(&self, company_id: &str) -> Option<Arc<BrowserSession>> {
        self.sessions.lock().await.get(company_id).cloned()
    }

    /// Registers a session connected to an external/mock CDP WebSocket URL under this manager
    /// (shares the manager's global page cap and idle auto-shutdown reaper).
    pub async fn attach_cdp_session(
        &self,
        company_id: &str,
        ws_url: &str,
        policy: BrowserPolicy,
    ) -> Result<Arc<BrowserSession>> {
        validate_company_id(company_id)?;
        let mut sessions = self.sessions.lock().await;
        if let Some(existing) = sessions.get(company_id) {
            existing.update_policy(policy).await;
            return Ok(Arc::clone(existing));
        }
        let profile_dir = company_profile_dir(&self.data_dir, company_id)?;
        std::fs::create_dir_all(&profile_dir)?;
        let cdp = CdpClient::connect(ws_url).await?;
        let session = Arc::new(BrowserSession::from_parts(
            company_id.to_owned(),
            profile_dir,
            cdp,
            policy,
            Arc::clone(&self.resolver),
            Arc::clone(&self.global_pages),
            Arc::clone(&self.max_concurrent_pages),
            None,
        ));
        sessions.insert(company_id.to_owned(), Arc::clone(&session));
        Ok(session)
    }

    /// Returns the active managed Chromium session for `company_id`, launching an isolated
    /// Chromium process under `<data dir>/companies/<company_id>/browser/` if not yet running.
    pub async fn get_or_launch_session(
        &self,
        company_id: &str,
        policy: BrowserPolicy,
        options: LaunchOptions,
    ) -> Result<Arc<BrowserSession>> {
        validate_company_id(company_id)?;
        let mut sessions = self.sessions.lock().await;
        if let Some(existing) = sessions.get(company_id) {
            if !existing.cdp().is_closed() {
                existing.update_policy(policy).await;
                return Ok(Arc::clone(existing));
            }
            existing.shutdown().await;
            sessions.remove(company_id);
        }

        let cfg = self.config.read().await.clone();
        let binary = detect_browser_binary(cfg.binary_path.as_deref())?;
        let profile_dir = company_profile_dir(&self.data_dir, company_id)?;
        std::fs::create_dir_all(&profile_dir)?;

        let binary_path = PathBuf::from(&binary.path);
        let profile_arg = format_profile_dir_for_binary(&binary_path, &profile_dir);

        let mut cmd = Command::new(&binary_path);
        cmd.arg(format!("--user-data-dir={profile_arg}"))
            .arg("--remote-debugging-port=0")
            .arg("--remote-debugging-address=127.0.0.1")
            .arg("--no-first-run")
            .arg("--no-default-browser-check")
            .arg("--disable-background-networking")
            .arg("--disable-sync")
            .arg("--disable-extensions")
            .arg("--disable-default-apps")
            .arg("--disable-component-update")
            .arg("--disable-popup-blocking")
            .arg("--metrics-recording-only")
            .arg("--mute-audio");
        if options.headless {
            cmd.arg("--headless=new");
        }
        for extra in &options.extra_args {
            cmd.arg(extra);
        }
        cmd.arg("about:blank");

        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());

        #[cfg(windows)]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let mut wrap = CommandWrap::from(cmd);
        wrap.wrap(KillOnDrop);
        #[cfg(unix)]
        wrap.wrap(process_wrap::tokio::ProcessGroup::leader());
        #[cfg(windows)]
        wrap.wrap(process_wrap::tokio::JobObject);

        let mut child = wrap.spawn().map_err(|err| {
            BrowserError::LaunchFailed(format!("failed to spawn Chromium: {err}"))
        })?;
        let pid = child.id().unwrap_or(0);
        let stderr = child.inner_mut().stderr().take().ok_or_else(|| {
            BrowserError::LaunchFailed("failed to capture Chromium stderr".to_owned())
        })?;

        let mut lines = BufReader::new(stderr).lines();
        let mut recent_stderr = Vec::new();
        let ws_url = tokio::time::timeout(LAUNCH_TIMEOUT, async {
            while let Ok(Some(line)) = lines.next_line().await {
                if let Some(url) = parse_devtools_ws_url(&line) {
                    return Ok(url);
                }
                if recent_stderr.len() < 16 {
                    recent_stderr.push(line);
                }
            }
            Err(BrowserError::LaunchFailed(format!(
                "Chromium exited before announcing a DevTools WebSocket URL: {}",
                recent_stderr.join(" | ")
            )))
        })
        .await;

        let ws_url = match ws_url {
            Ok(Ok(url)) => url,
            Ok(Err(err)) => {
                let _ = child.start_kill();
                return Err(err);
            }
            Err(_) => {
                let _ = child.start_kill();
                return Err(BrowserError::LaunchFailed(format!(
                    "timed out waiting for Chromium DevTools endpoint ({}s)",
                    LAUNCH_TIMEOUT.as_secs()
                )));
            }
        };

        // Keep draining stderr in the background so Chromium never blocks on a full pipe.
        let stderr_drain =
            tokio::spawn(async move { while let Ok(Some(_)) = lines.next_line().await {} });

        let debug_port = extract_ws_port(&ws_url);
        let record = RuntimeMetadataRecord {
            company_id: company_id.to_owned(),
            pid,
            started_at: now_ms(),
            process_started_at: (pid != 0).then(|| query_process_start_token(pid)).flatten(),
            profile_dir: profile_arg,
            debug_port,
            binary_path: binary.path,
        };
        let marker_path = write_runtime_record(&self.data_dir, &record).ok();

        let cdp = match CdpClient::connect(&ws_url).await {
            Ok(cdp) => cdp,
            Err(err) => {
                let _ = child.start_kill();
                stderr_drain.abort();
                if let Some(marker) = marker_path {
                    let _ = std::fs::remove_file(marker);
                }
                return Err(err);
            }
        };

        let session = Arc::new(BrowserSession::from_parts(
            company_id.to_owned(),
            profile_dir,
            cdp,
            policy,
            Arc::clone(&self.resolver),
            Arc::clone(&self.global_pages),
            Arc::clone(&self.max_concurrent_pages),
            Some(ManagedChild {
                child,
                marker_path,
                _stderr_drain: stderr_drain,
            }),
        ));
        sessions.insert(company_id.to_owned(), Arc::clone(&session));
        Ok(session)
    }

    /// Shuts down and removes the active managed browser session for `company_id`, if any.
    pub async fn stop_company(&self, company_id: &str) -> bool {
        let session = self.sessions.lock().await.remove(company_id);
        match session {
            Some(s) => {
                s.shutdown().await;
                true
            }
            None => false,
        }
    }

    /// Shuts down every active session owned by this manager.
    pub async fn stop_all(&self) {
        let drained: Vec<Arc<BrowserSession>> = {
            let mut sessions = self.sessions.lock().await;
            sessions.drain().map(|(_, s)| s).collect()
        };
        for session in drained {
            session.shutdown().await;
        }
    }

    /// Reaps any session that has been idle for at least `idle_timeout` and returns the stopped
    /// company IDs.
    pub async fn reap_idle_sessions_with_timeout(&self, idle_timeout: Duration) -> Vec<String> {
        let candidates: Vec<(String, Arc<BrowserSession>)> = self
            .sessions
            .lock()
            .await
            .iter()
            .map(|(k, v)| (k.clone(), Arc::clone(v)))
            .collect();

        let mut to_stop = Vec::new();
        for (company_id, session) in candidates {
            if session.last_activity().await.elapsed() >= idle_timeout {
                to_stop.push(company_id);
            }
        }

        let mut stopped = Vec::new();
        for company_id in to_stop {
            if self.stop_company(&company_id).await {
                stopped.push(company_id);
            }
        }
        stopped
    }

    /// Reaps sessions idle longer than `config.idle_shutdown_secs`.
    pub async fn reap_idle_sessions(&self) -> Vec<String> {
        let secs = self.config.read().await.idle_shutdown_secs;
        self.reap_idle_sessions_with_timeout(Duration::from_secs(u64::from(secs)))
            .await
    }

    /// Spawns a background timer task that periodically reaps idle sessions according to
    /// `config.idle_shutdown_secs` (or an explicit `idle_timeout_override` for tests).
    pub fn spawn_idle_reaper(
        self: &Arc<Self>,
        poll_interval: Duration,
        idle_timeout_override: Option<Duration>,
    ) -> JoinHandle<()> {
        let manager = Arc::clone(self);
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(poll_interval.max(Duration::from_millis(10)));
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                ticker.tick().await;
                let stopped = match idle_timeout_override {
                    Some(timeout) => manager.reap_idle_sessions_with_timeout(timeout).await,
                    None => manager.reap_idle_sessions().await,
                };
                for company_id in stopped {
                    tracing::info!(company_id, "auto-stopped idle managed browser session");
                }
            }
        })
    }
}
