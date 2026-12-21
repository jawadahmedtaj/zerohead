//! Managed Chromium lifecycle, per-company profile isolation, multi-tab CDP sessions,
//! redirect/SSRF interception, concurrency capping, idle auto-shutdown, and safe process stop.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use base64::Engine as _;
use process_wrap::tokio::{ChildWrapper, CommandWrap, KillOnDrop};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, Signal, System, UpdateKind};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::{Mutex, RwLock, broadcast};
use tokio::task::JoinHandle;
use zerohead_core::{
    BrowserConfig, BrowserPolicy, BrowserProfileInfo, BrowserRuntimeProcessInfo, now_ms,
};

use crate::ax::{AxNodeRef, AxSerializeOptions, AxSnapshot, serialize_ax_tree};
use crate::cdp::{CdpClient, CdpEvent};
use crate::diagnostics::{
    BrowserDiagnosticsExport, DEFAULT_DIAGNOSTICS_CAPACITY, DiagnosticsCollector,
    DiagnosticsTabSummary,
};
use crate::discovery::{detect_browser_binary, is_windows_exe, is_wsl};
use crate::input::{
    CapturedScreenshot, MAX_WAIT_MS, MODIFIER_CTRL, ScreencastFrame, image_dimensions,
    parse_key_chord,
};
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

/// Removes a company's isolated browser profile directory (`<data dir>/companies/<id>/browser`)
/// after validating `company_id`. Returns `true` if a directory existed and was removed.
pub fn remove_company_profile_dir(data_dir: &Path, company_id: &str) -> Result<bool> {
    let dir = company_profile_dir(data_dir, company_id)?;
    if !dir.exists() {
        return Ok(false);
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(true)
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
    screencast_frames: broadcast::Sender<ScreencastFrame>,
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
        let (screencast_frames, _) = broadcast::channel(64);

        let router_handle = spawn_event_router(
            cdp.clone(),
            Arc::clone(&policy),
            Arc::clone(&resolver),
            Arc::clone(&state),
            Arc::clone(&diagnostics),
            screencast_frames.clone(),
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
            screencast_frames,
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
            // Auto-attach to popup / child targets (window.open, target="_blank", OOPIFs) paused
            // on start so Fetch.enable and URL policy checks always run before any request fires.
            self.cdp
                .send_to_session(
                    &session_id,
                    "Target.setAutoAttach",
                    json!({
                        "autoAttach": true,
                        "waitForDebuggerOnStart": true,
                        "flatten": true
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

        if let Some(validated) = validated_initial
            && let Err(err) = self.navigate(&tab_id, validated.url.as_str()).await
        {
            let _ = self.close_tab(&tab_id).await;
            return Err(err);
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

    /// Resolves a short AX ref (e.g. `"e3"` or `"[e3]"`) to its full [`AxNodeRef`] metadata.
    pub async fn resolve_ref_detail(&self, tab_id: &str, ref_id: &str) -> Option<AxNodeRef> {
        let key = ref_id.trim().trim_start_matches('[').trim_end_matches(']');
        self.state
            .lock()
            .await
            .snapshots
            .get(tab_id)
            .and_then(|snap| snap.ref_details.get(key).cloned())
    }

    /// Returns the currently active tab, if any.
    pub async fn active_tab(&self) -> Option<TabInfo> {
        let st = self.state.lock().await;
        st.tabs
            .iter()
            .find(|t| t.active)
            .or_else(|| st.tabs.first())
            .cloned()
    }

    /// Returns the requested tab or the active tab, returning `TabNotFound` when no tab exists.
    pub async fn tab_by_id_or_active(&self, tab_id: Option<&str>) -> Result<TabInfo> {
        let st = self.state.lock().await;
        if let Some(id) = tab_id {
            return st
                .tabs
                .iter()
                .find(|t| t.tab_id == id)
                .cloned()
                .ok_or_else(|| BrowserError::TabNotFound {
                    tab_id: id.to_owned(),
                });
        }
        st.tabs
            .iter()
            .find(|t| t.active)
            .or_else(|| st.tabs.first())
            .cloned()
            .ok_or_else(|| BrowserError::TabNotFound {
                tab_id: "active".to_owned(),
            })
    }

    /// Returns the currently active tab, creating an `about:blank` tab if none exist yet.
    pub async fn ensure_active_tab(&self) -> Result<TabInfo> {
        if let Some(tab) = self.active_tab().await {
            return Ok(tab);
        }
        self.create_tab(None).await
    }

    /// Subscribes to live CDP `Page.screencastFrame` events received on this session.
    pub fn subscribe_screencast(&self) -> broadcast::Receiver<ScreencastFrame> {
        self.screencast_frames.subscribe()
    }

    async fn session_id_for_tab(&self, tab_id: &str) -> Result<String> {
        self.state
            .lock()
            .await
            .tabs
            .iter()
            .find(|t| t.tab_id == tab_id)
            .map(|t| t.session_id.clone())
            .ok_or_else(|| BrowserError::TabNotFound {
                tab_id: tab_id.to_owned(),
            })
    }

    async fn scroll_backend_node_into_view(&self, session_id: &str, backend_node_id: i64) {
        let _ = self
            .cdp
            .send_to_session(
                session_id,
                "DOM.scrollIntoViewIfNeeded",
                json!({ "backendNodeId": backend_node_id }),
            )
            .await;
    }

    async fn backend_node_center(
        &self,
        session_id: &str,
        backend_node_id: i64,
    ) -> Result<(f64, f64)> {
        if let Ok(box_model) = self
            .cdp
            .send_to_session(
                session_id,
                "DOM.getBoxModel",
                json!({ "backendNodeId": backend_node_id }),
            )
            .await
            && let Some(quad) = box_model
                .get("model")
                .and_then(|m| m.get("content").or_else(|| m.get("border")))
                .and_then(Value::as_array)
            && let Some(center) = quad_center(quad)
        {
            return Ok(center);
        }
        let quads = self
            .cdp
            .send_to_session(
                session_id,
                "DOM.getContentQuads",
                json!({ "backendNodeId": backend_node_id }),
            )
            .await?;
        if let Some(first) = quads
            .get("quads")
            .and_then(Value::as_array)
            .and_then(|arr| arr.first())
            .and_then(Value::as_array)
            && let Some(center) = quad_center(first)
        {
            return Ok(center);
        }
        Err(BrowserError::CdpProtocol {
            method: "DOM.getBoxModel".to_owned(),
            code: -32000,
            message: format!("element backend node {backend_node_id} has no visible bounding box"),
        })
    }

    /// Clicks an element identified by its latest snapshot ref (`[e1]` or `e1`).
    pub async fn click_ref(
        &self,
        tab_id: &str,
        ref_id: &str,
        button: &str,
        click_count: u32,
    ) -> Result<(f64, f64)> {
        self.touch().await;
        let session_id = self.session_id_for_tab(tab_id).await?;
        let backend_node_id =
            self.resolve_ref(tab_id, ref_id)
                .await
                .ok_or_else(|| BrowserError::RefNotFound {
                    ref_id: ref_id.to_owned(),
                })?;
        self.scroll_backend_node_into_view(&session_id, backend_node_id)
            .await;
        let (x, y) = self
            .backend_node_center(&session_id, backend_node_id)
            .await?;
        let count = click_count.clamp(1, 3);
        self.dispatch_mouse_event(tab_id, "mouseMoved", x, y, None, None, None, None, None, 0)
            .await?;
        for n in 1..=count {
            self.dispatch_mouse_event(
                tab_id,
                "mousePressed",
                x,
                y,
                Some(button),
                Some(mouse_buttons_mask(button)),
                Some(n),
                None,
                None,
                0,
            )
            .await?;
            self.dispatch_mouse_event(
                tab_id,
                "mouseReleased",
                x,
                y,
                Some(button),
                Some(0),
                Some(n),
                None,
                None,
                0,
            )
            .await?;
        }
        Ok((x, y))
    }

    /// Focuses an element by ref, optionally clears its value, inserts `text`, and optionally
    /// presses `Enter` to submit.
    pub async fn type_ref(
        &self,
        tab_id: &str,
        ref_id: &str,
        text: &str,
        clear: bool,
        submit: bool,
    ) -> Result<()> {
        self.touch().await;
        let session_id = self.session_id_for_tab(tab_id).await?;
        let backend_node_id =
            self.resolve_ref(tab_id, ref_id)
                .await
                .ok_or_else(|| BrowserError::RefNotFound {
                    ref_id: ref_id.to_owned(),
                })?;
        self.scroll_backend_node_into_view(&session_id, backend_node_id)
            .await;
        self.cdp
            .send_to_session(
                &session_id,
                "DOM.focus",
                json!({ "backendNodeId": backend_node_id }),
            )
            .await?;
        if clear {
            // Select all via Ctrl+A + selectAll command (cross-platform in Chromium) then Backspace.
            self.cdp
                .send_to_session(
                    &session_id,
                    "Input.dispatchKeyEvent",
                    json!({
                        "type": "keyDown",
                        "key": "a",
                        "code": "KeyA",
                        "windowsVirtualKeyCode": 65,
                        "modifiers": MODIFIER_CTRL,
                        "commands": ["selectAll"]
                    }),
                )
                .await?;
            self.cdp
                .send_to_session(
                    &session_id,
                    "Input.dispatchKeyEvent",
                    json!({
                        "type": "keyUp",
                        "key": "a",
                        "code": "KeyA",
                        "windowsVirtualKeyCode": 65,
                        "modifiers": MODIFIER_CTRL
                    }),
                )
                .await?;
            self.press_key(tab_id, "Backspace", 0).await?;
        }
        if !text.is_empty() {
            self.cdp
                .send_to_session(&session_id, "Input.insertText", json!({ "text": text }))
                .await?;
        }
        if submit {
            self.press_key(tab_id, "Enter", 0).await?;
        }
        Ok(())
    }

    /// Dispatches a key or key chord (e.g. `"Enter"`, `"Tab"`, `"Escape"`, `"Control+a"`).
    pub async fn press_key(&self, tab_id: &str, chord: &str, extra_modifiers: u32) -> Result<()> {
        self.touch().await;
        let parsed =
            parse_key_chord(chord, extra_modifiers).map_err(BrowserError::InvalidArgument)?;
        let session_id = self.session_id_for_tab(tab_id).await?;
        let mut down = json!({
            "type": "keyDown",
            "key": parsed.key,
            "code": parsed.code,
            "windowsVirtualKeyCode": parsed.windows_virtual_key_code,
            "modifiers": parsed.modifiers,
        });
        if let Some(ref text) = parsed.text {
            down["text"] = json!(text);
            down["unmodifiedText"] = json!(text);
        }
        self.cdp
            .send_to_session(&session_id, "Input.dispatchKeyEvent", down)
            .await?;
        self.cdp
            .send_to_session(
                &session_id,
                "Input.dispatchKeyEvent",
                json!({
                    "type": "keyUp",
                    "key": parsed.key,
                    "code": parsed.code,
                    "windowsVirtualKeyCode": parsed.windows_virtual_key_code,
                    "modifiers": parsed.modifiers,
                }),
            )
            .await?;
        Ok(())
    }

    /// Selects an `<option>` on a `<select>` element by ref using `value` and/or `label`.
    pub async fn select_option(
        &self,
        tab_id: &str,
        ref_id: &str,
        value: Option<&str>,
        label: Option<&str>,
    ) -> Result<String> {
        self.touch().await;
        if value.is_none() && label.is_none() {
            return Err(BrowserError::InvalidArgument(
                "select requires `value` or `label`".to_owned(),
            ));
        }
        let session_id = self.session_id_for_tab(tab_id).await?;
        let backend_node_id =
            self.resolve_ref(tab_id, ref_id)
                .await
                .ok_or_else(|| BrowserError::RefNotFound {
                    ref_id: ref_id.to_owned(),
                })?;
        self.scroll_backend_node_into_view(&session_id, backend_node_id)
            .await;
        let resolved = self
            .cdp
            .send_to_session(
                &session_id,
                "DOM.resolveNode",
                json!({ "backendNodeId": backend_node_id }),
            )
            .await?;
        let object_id = resolved
            .get("object")
            .and_then(|o| o.get("objectId"))
            .and_then(Value::as_str)
            .ok_or_else(|| BrowserError::CdpProtocol {
                method: "DOM.resolveNode".to_owned(),
                code: -32000,
                message: "missing objectId for select element".to_owned(),
            })?;
        let fn_decl = r#"function(targetValue, targetLabel) {
            if (!this || this.tagName !== 'SELECT') {
                return { ok: false, error: 'target element is not a <select>' };
            }
            const opts = Array.from(this.options || []);
            const found = opts.find((opt) =>
                (targetValue !== null && opt.value === targetValue) ||
                (targetLabel !== null && ((opt.textContent || '').trim() === targetLabel || opt.label === targetLabel))
            );
            if (!found) {
                return { ok: false, error: 'no matching option found' };
            }
            found.selected = true;
            this.value = found.value;
            this.dispatchEvent(new Event('input', { bubbles: true }));
            this.dispatchEvent(new Event('change', { bubbles: true }));
            return { ok: true, value: found.value, label: (found.textContent || '').trim() };
        }"#;
        let call_res = self
            .cdp
            .send_to_session(
                &session_id,
                "Runtime.callFunctionOn",
                json!({
                    "objectId": object_id,
                    "functionDeclaration": fn_decl,
                    "arguments": [
                        { "value": value },
                        { "value": label }
                    ],
                    "returnByValue": true
                }),
            )
            .await?;
        let val = call_res
            .get("result")
            .and_then(|r| r.get("value"))
            .cloned()
            .unwrap_or(Value::Null);
        if val.get("ok").and_then(Value::as_bool) == Some(true) {
            let selected = val
                .get("value")
                .and_then(Value::as_str)
                .or_else(|| val.get("label").and_then(Value::as_str))
                .unwrap_or_default()
                .to_owned();
            Ok(selected)
        } else {
            let msg = val
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("failed to select option")
                .to_owned();
            Err(BrowserError::InvalidArgument(msg))
        }
    }

    /// Scrolls the viewport or an element into view / by `(delta_x, delta_y)` or `direction`.
    pub async fn scroll(
        &self,
        tab_id: &str,
        ref_id: Option<&str>,
        direction: Option<&str>,
        delta_x: Option<f64>,
        delta_y: Option<f64>,
    ) -> Result<()> {
        self.touch().await;
        let session_id = self.session_id_for_tab(tab_id).await?;
        let mut target_point = (400.0_f64, 300.0_f64);
        if let Some(ref_id) = ref_id {
            let backend_node_id = self.resolve_ref(tab_id, ref_id).await.ok_or_else(|| {
                BrowserError::RefNotFound {
                    ref_id: ref_id.to_owned(),
                }
            })?;
            self.scroll_backend_node_into_view(&session_id, backend_node_id)
                .await;
            if direction.is_none() && delta_x.is_none() && delta_y.is_none() {
                return Ok(());
            }
            if let Ok(center) = self.backend_node_center(&session_id, backend_node_id).await {
                target_point = center;
            }
        }
        let (dx, dy) = match (delta_x, delta_y, direction) {
            (Some(x), Some(y), _) => (x, y),
            (Some(x), None, _) => (x, 0.0),
            (None, Some(y), _) => (0.0, y),
            (None, None, Some(dir)) => match dir.to_ascii_lowercase().as_str() {
                "down" => (0.0, 600.0),
                "up" => (0.0, -600.0),
                "right" => (600.0, 0.0),
                "left" => (-600.0, 0.0),
                other => {
                    return Err(BrowserError::InvalidArgument(format!(
                        "unknown scroll direction `{other}`; use up, down, left, or right"
                    )));
                }
            },
            (None, None, None) => (0.0, 600.0),
        };
        self.dispatch_mouse_event(
            tab_id,
            "mouseWheel",
            target_point.0,
            target_point.1,
            None,
            None,
            None,
            Some(dx),
            Some(dy),
            0,
        )
        .await
    }

    /// Waits bounded milliseconds (capped at [`MAX_WAIT_MS`]) or polls until `text` or `ref_id`
    /// appears in the tab's accessibility tree.
    pub async fn wait(
        &self,
        tab_id: &str,
        ms: Option<u64>,
        text: Option<&str>,
        ref_id: Option<&str>,
        timeout_ms: Option<u64>,
    ) -> Result<bool> {
        self.touch().await;
        // Verify tab exists upfront.
        let _ = self.session_id_for_tab(tab_id).await?;
        if text.is_none() && ref_id.is_none() {
            let sleep_ms = ms.unwrap_or(500).min(MAX_WAIT_MS);
            tokio::time::sleep(Duration::from_millis(sleep_ms)).await;
            return Ok(true);
        }
        let deadline =
            Instant::now() + Duration::from_millis(timeout_ms.unwrap_or(5_000).min(MAX_WAIT_MS));
        let want_ref = ref_id.map(|r| r.trim().trim_start_matches('[').trim_end_matches(']'));
        loop {
            let snap = self
                .snapshot_ax_tree(tab_id, AxSerializeOptions::default())
                .await?;
            let text_ok = text.is_none_or(|needle| snap.tree_text.contains(needle));
            let ref_ok = want_ref.is_none_or(|key| snap.refs.contains_key(key));
            if text_ok && ref_ok {
                return Ok(true);
            }
            if Instant::now() >= deadline {
                return Ok(false);
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            tokio::time::sleep(remaining.min(Duration::from_millis(150))).await;
        }
    }

    /// Captures a PNG or JPEG screenshot of `tab_id` via `Page.captureScreenshot`.
    pub async fn capture_screenshot(
        &self,
        tab_id: &str,
        format: &str,
        quality: Option<u8>,
        full_page: bool,
    ) -> Result<CapturedScreenshot> {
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
        let (cdp_format, mime_type) = match format.to_ascii_lowercase().as_str() {
            "png" | "" => ("png", "image/png"),
            "jpeg" | "jpg" => ("jpeg", "image/jpeg"),
            other => {
                return Err(BrowserError::InvalidArgument(format!(
                    "unsupported screenshot format `{other}`; use png or jpeg"
                )));
            }
        };
        let mut params = json!({
            "format": cdp_format,
            "captureBeyondViewport": full_page,
        });
        if cdp_format == "jpeg" {
            params["quality"] = json!(quality.unwrap_or(80).clamp(10, 100));
        }
        let result = self
            .cdp
            .send_to_session(&session_id, "Page.captureScreenshot", params)
            .await?;
        let b64 = result.get("data").and_then(Value::as_str).ok_or_else(|| {
            BrowserError::CdpProtocol {
                method: "Page.captureScreenshot".to_owned(),
                code: -32603,
                message: "missing base64 screenshot data".to_owned(),
            }
        })?;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(b64)
            .map_err(|err| BrowserError::CdpProtocol {
                method: "Page.captureScreenshot".to_owned(),
                code: -32603,
                message: format!("invalid base64 screenshot payload: {err}"),
            })?;
        let (width, height) = image_dimensions(&bytes).unwrap_or((0, 0));
        Ok(CapturedScreenshot {
            bytes,
            mime_type: mime_type.to_owned(),
            width,
            height,
            url,
            title,
        })
    }

    /// Navigates back one entry in the tab's history, re-validating the target URL against policy.
    pub async fn go_back(&self, tab_id: &str) -> Result<Option<String>> {
        self.navigate_history_delta(tab_id, -1).await
    }

    /// Navigates forward one entry in the tab's history, re-validating the target URL against policy.
    pub async fn go_forward(&self, tab_id: &str) -> Result<Option<String>> {
        self.navigate_history_delta(tab_id, 1).await
    }

    async fn navigate_history_delta(&self, tab_id: &str, delta: isize) -> Result<Option<String>> {
        self.touch().await;
        let session_id = self.session_id_for_tab(tab_id).await?;
        let history = self
            .cdp
            .send_to_session(&session_id, "Page.getNavigationHistory", json!({}))
            .await?;
        let current = history
            .get("currentIndex")
            .and_then(Value::as_i64)
            .unwrap_or(0) as isize;
        let Some(entries) = history.get("entries").and_then(Value::as_array) else {
            return Ok(None);
        };
        let target_idx = current + delta;
        if target_idx < 0 || (target_idx as usize) >= entries.len() {
            return Ok(None);
        }
        let entry = &entries[target_idx as usize];
        let entry_id =
            entry
                .get("id")
                .and_then(Value::as_i64)
                .ok_or_else(|| BrowserError::CdpProtocol {
                    method: "Page.getNavigationHistory".to_owned(),
                    code: -32603,
                    message: "missing history entry id".to_owned(),
                })?;
        let target_url = entry
            .get("url")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        if !target_url.is_empty() && target_url != "about:blank" {
            let policy = self.policy.read().await.clone();
            validate_navigation_url(&target_url, &policy, self.resolver.as_ref()).await?;
        }
        self.cdp
            .send_to_session(
                &session_id,
                "Page.navigateToHistoryEntry",
                json!({ "entryId": entry_id }),
            )
            .await?;
        {
            let mut st = self.state.lock().await;
            if let Some(tab) = st.tabs.iter_mut().find(|t| t.tab_id == tab_id) {
                tab.url = target_url.clone();
            }
        }
        Ok(Some(target_url))
    }

    /// Reloads `tab_id` via `Page.reload`.
    pub async fn reload(&self, tab_id: &str) -> Result<()> {
        self.touch().await;
        let session_id = self.session_id_for_tab(tab_id).await?;
        self.cdp
            .send_to_session(&session_id, "Page.reload", json!({}))
            .await?;
        Ok(())
    }

    /// Dispatches a raw CDP `Input.dispatchMouseEvent` on `tab_id`.
    #[allow(clippy::too_many_arguments)]
    pub async fn dispatch_mouse_event(
        &self,
        tab_id: &str,
        event_type: &str,
        x: f64,
        y: f64,
        button: Option<&str>,
        buttons: Option<u32>,
        click_count: Option<u32>,
        delta_x: Option<f64>,
        delta_y: Option<f64>,
        modifiers: u32,
    ) -> Result<()> {
        self.touch().await;
        let session_id = self.session_id_for_tab(tab_id).await?;
        let mut params = json!({
            "type": event_type,
            "x": x,
            "y": y,
            "modifiers": modifiers,
        });
        if let Some(btn) = button {
            params["button"] = json!(btn);
        }
        if let Some(btns) = buttons {
            params["buttons"] = json!(btns);
        }
        if let Some(cc) = click_count {
            params["clickCount"] = json!(cc);
        }
        if let Some(dx) = delta_x {
            params["deltaX"] = json!(dx);
        }
        if let Some(dy) = delta_y {
            params["deltaY"] = json!(dy);
        }
        self.cdp
            .send_to_session(&session_id, "Input.dispatchMouseEvent", params)
            .await?;
        Ok(())
    }

    /// Dispatches a raw CDP `Input.dispatchKeyEvent` on `tab_id`.
    pub async fn dispatch_key_event(
        &self,
        tab_id: &str,
        event_type: &str,
        key: &str,
        code: Option<&str>,
        text: Option<&str>,
        modifiers: u32,
    ) -> Result<()> {
        self.touch().await;
        let session_id = self.session_id_for_tab(tab_id).await?;
        let parsed = parse_key_chord(key, modifiers).ok();
        let mut params = json!({
            "type": event_type,
            "key": parsed.as_ref().map_or(key, |p| p.key.as_str()),
            "modifiers": parsed.as_ref().map_or(modifiers, |p| p.modifiers),
        });
        if let Some(c) = code.or_else(|| parsed.as_ref().map(|p| p.code.as_str())) {
            params["code"] = json!(c);
        }
        if let Some(vk) = parsed.as_ref().map(|p| p.windows_virtual_key_code)
            && vk != 0
        {
            params["windowsVirtualKeyCode"] = json!(vk);
        }
        if let Some(t) = text.or_else(|| parsed.as_ref().and_then(|p| p.text.as_deref())) {
            params["text"] = json!(t);
            params["unmodifiedText"] = json!(t);
        }
        self.cdp
            .send_to_session(&session_id, "Input.dispatchKeyEvent", params)
            .await?;
        Ok(())
    }

    /// Dispatches `Input.insertText` on `tab_id`.
    pub async fn insert_text(&self, tab_id: &str, text: &str) -> Result<()> {
        self.touch().await;
        let session_id = self.session_id_for_tab(tab_id).await?;
        self.cdp
            .send_to_session(&session_id, "Input.insertText", json!({ "text": text }))
            .await?;
        Ok(())
    }

    /// Starts CDP `Page.startScreencast` on `tab_id`.
    pub async fn start_screencast(
        &self,
        tab_id: &str,
        format: &str,
        quality: u8,
        max_width: u32,
        max_height: u32,
        every_nth_frame: u32,
    ) -> Result<()> {
        self.touch().await;
        let session_id = self.session_id_for_tab(tab_id).await?;
        self.cdp
            .send_to_session(
                &session_id,
                "Page.startScreencast",
                json!({
                    "format": format,
                    "quality": quality.clamp(10, 100),
                    "maxWidth": max_width.clamp(160, 1920),
                    "maxHeight": max_height.clamp(120, 1080),
                    "everyNthFrame": every_nth_frame.max(1),
                }),
            )
            .await?;
        Ok(())
    }

    /// Stops CDP `Page.stopScreencast` on `tab_id`.
    pub async fn stop_screencast(&self, tab_id: &str) -> Result<()> {
        let session_id = self.session_id_for_tab(tab_id).await?;
        self.cdp
            .send_to_session(&session_id, "Page.stopScreencast", json!({}))
            .await?;
        Ok(())
    }

    /// Acknowledges a `Page.screencastFrame` so Chromium continues sending subsequent frames.
    pub async fn ack_screencast_frame(
        &self,
        session_id: &str,
        screencast_session_id: i64,
    ) -> Result<()> {
        self.cdp
            .send_to_session(
                session_id,
                "Page.screencastFrameAck",
                json!({ "sessionId": screencast_session_id }),
            )
            .await?;
        Ok(())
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

fn quad_center(quad: &[Value]) -> Option<(f64, f64)> {
    if quad.len() < 8 {
        return None;
    }
    let xs = [
        quad[0].as_f64()?,
        quad[2].as_f64()?,
        quad[4].as_f64()?,
        quad[6].as_f64()?,
    ];
    let ys = [
        quad[1].as_f64()?,
        quad[3].as_f64()?,
        quad[5].as_f64()?,
        quad[7].as_f64()?,
    ];
    let cx = xs.iter().sum::<f64>() / 4.0;
    let cy = ys.iter().sum::<f64>() / 4.0;
    (cx.is_finite() && cy.is_finite()).then_some((cx, cy))
}

fn mouse_buttons_mask(button: &str) -> u32 {
    match button {
        "right" => 2,
        "middle" => 4,
        _ => 1,
    }
}

fn spawn_event_router(
    cdp: CdpClient,
    policy: Arc<RwLock<BrowserPolicy>>,
    resolver: Arc<dyn HostResolver>,
    state: Arc<Mutex<SessionInnerState>>,
    diagnostics: Arc<Mutex<DiagnosticsCollector>>,
    screencast_frames: broadcast::Sender<ScreencastFrame>,
) -> JoinHandle<()> {
    let mut rx = cdp.subscribe();
    tokio::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(event) => {
                    handle_cdp_event(
                        &cdp,
                        &policy,
                        &resolver,
                        &state,
                        &diagnostics,
                        &screencast_frames,
                        event,
                    )
                    .await;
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
    screencast_frames: &broadcast::Sender<ScreencastFrame>,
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
        "Target.attachedToTarget" => {
            let cdp = cdp.clone();
            let policy = Arc::clone(policy);
            let resolver = Arc::clone(resolver);
            let state = Arc::clone(state);
            let diagnostics = Arc::clone(diagnostics);
            tokio::spawn(async move {
                handle_target_attached(
                    &cdp,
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
        "Page.screencastFrame" => {
            if let Some(session_id) = event.session_id.clone()
                && let Some(data_base64) = event
                    .params
                    .get("data")
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned)
            {
                let screencast_session_id = event
                    .params
                    .get("sessionId")
                    .and_then(Value::as_i64)
                    .unwrap_or(0);
                let meta = event.params.get("metadata");
                let width = meta
                    .and_then(|m| m.get("deviceWidth"))
                    .and_then(Value::as_f64)
                    .map(|v| v.max(0.0).round() as u32)
                    .unwrap_or(0);
                let height = meta
                    .and_then(|m| m.get("deviceHeight"))
                    .and_then(Value::as_f64)
                    .map(|v| v.max(0.0).round() as u32)
                    .unwrap_or(0);
                let _ = screencast_frames.send(ScreencastFrame {
                    tab_id,
                    session_id,
                    screencast_session_id,
                    data_base64,
                    width,
                    height,
                    timestamp_ms: now_ms(),
                });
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
async fn handle_target_attached(
    cdp: &CdpClient,
    parent_tab_id: &str,
    params: &Value,
    policy: &Arc<RwLock<BrowserPolicy>>,
    resolver: &Arc<dyn HostResolver>,
    state: &Arc<Mutex<SessionInnerState>>,
    diagnostics: &Arc<Mutex<DiagnosticsCollector>>,
) {
    let Some(child_session_id) = params.get("sessionId").and_then(Value::as_str) else {
        return;
    };
    let target_info = params.get("targetInfo");
    let target_id = target_info
        .and_then(|info| info.get("targetId"))
        .and_then(Value::as_str);
    let target_type = target_info
        .and_then(|info| info.get("type"))
        .and_then(Value::as_str)
        .unwrap_or("page");
    let target_url = target_info
        .and_then(|info| info.get("url"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    let waiting_for_debugger = params
        .get("waitingForDebugger")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    // Ignore targets we already manage directly via `create_tab`.
    if let Some(tid) = target_id {
        let already_managed = state
            .lock()
            .await
            .tabs
            .iter()
            .any(|tab| tab.target_id == tid);
        if already_managed {
            if waiting_for_debugger {
                let _ = cdp
                    .send_to_session(
                        child_session_id,
                        "Runtime.runIfWaitingForDebugger",
                        json!({}),
                    )
                    .await;
            }
            return;
        }
    }

    // Fail closed if the popup/child target already carries a disallowed URL.
    if !target_url.is_empty() && target_url != "about:blank" {
        let current_policy = policy.read().await.clone();
        if let Err(err) =
            validate_navigation_url(target_url, &current_policy, resolver.as_ref()).await
        {
            let reason = err.to_string();
            diagnostics
                .lock()
                .await
                .push_policy_event(parent_tab_id, target_url, false, &reason);
            if let Some(tid) = target_id {
                let _ = cdp
                    .send("Target.closeTarget", json!({ "targetId": tid }))
                    .await;
            }
            return;
        }
    }

    // Attach Fetch interception and recursive auto-attach before resuming the child target.
    let fetch_ok = cdp
        .send_to_session(
            child_session_id,
            "Fetch.enable",
            json!({
                "patterns": [{
                    "urlPattern": "*",
                    "requestStage": "Request"
                }]
            }),
        )
        .await
        .is_ok();
    if !fetch_ok {
        diagnostics.lock().await.push_policy_event(
            parent_tab_id,
            target_url,
            false,
            "failed to enable Fetch interception on child target; closing fail-closed",
        );
        if let Some(tid) = target_id {
            let _ = cdp
                .send("Target.closeTarget", json!({ "targetId": tid }))
                .await;
        }
        return;
    }

    let _ = cdp
        .send_to_session(
            child_session_id,
            "Target.setAutoAttach",
            json!({
                "autoAttach": true,
                "waitForDebuggerOnStart": true,
                "flatten": true
            }),
        )
        .await;

    // For unapproved popup pages (`window.open` / `target="_blank"`), also enforce Fetch checks
    // (already armed above) and record the session mapping so diagnostics/blocks attribute cleanly.
    if target_type == "page" || target_type == "iframe" {
        state
            .lock()
            .await
            .session_to_tab
            .insert(child_session_id.to_owned(), parent_tab_id.to_owned());
    }

    if waiting_for_debugger {
        let _ = cdp
            .send_to_session(
                child_session_id,
                "Runtime.runIfWaitingForDebugger",
                json!({}),
            )
            .await;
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

/// Builds the Chromium CLI argument list for a Zerohead-managed company profile.
///
/// Popup blocking remains enabled (never passes `--disable-popup-blocking`) so webpages cannot
/// silently open unapproved popup windows.
pub fn build_chromium_launch_args(profile_arg: &str, options: &LaunchOptions) -> Vec<String> {
    let mut args = vec![
        format!("--user-data-dir={profile_arg}"),
        "--remote-debugging-port=0".to_owned(),
        "--remote-debugging-address=127.0.0.1".to_owned(),
        "--no-first-run".to_owned(),
        "--no-default-browser-check".to_owned(),
        "--disable-background-networking".to_owned(),
        "--disable-sync".to_owned(),
        "--disable-extensions".to_owned(),
        "--disable-default-apps".to_owned(),
        "--disable-component-update".to_owned(),
        "--metrics-recording-only".to_owned(),
        "--mute-audio".to_owned(),
    ];
    if options.headless {
        args.push("--headless=new".to_owned());
    }
    args.extend(options.extra_args.iter().cloned());
    args.push("about:blank".to_owned());
    args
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

    pub async fn config(&self) -> BrowserConfig {
        self.config.read().await.clone()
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
        self.attach_cdp_session_with_resolver(
            company_id,
            ws_url,
            policy,
            Arc::clone(&self.resolver),
        )
        .await
    }

    /// Registers a mock/external CDP session with a custom [`HostResolver`] for deterministic
    /// SSRF and navigation integration tests.
    pub async fn attach_cdp_session_with_resolver(
        &self,
        company_id: &str,
        ws_url: &str,
        policy: BrowserPolicy,
        resolver: Arc<dyn HostResolver>,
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
            resolver,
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
        for arg in build_chromium_launch_args(&profile_arg, &options) {
            cmd.arg(arg);
        }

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
