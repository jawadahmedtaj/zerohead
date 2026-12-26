//! Server-side managed browser coordinator, governed `browser_*` MCP tools, adaptive CDP
//! screencast streaming, human takeover/handback, and `browser.*` RPC handlers (`plan/49`,
//! API level 62).

mod lease;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::{Mutex, OwnedSemaphorePermit, broadcast, mpsc};
use tokio::task::JoinHandle;
use zerohead_browser::{
    AxNodeRef, AxSerializeOptions, BrowserActionKind, BrowserActionRequest, BrowserError,
    BrowserManager, BrowserSession, GovernanceDecision, HostResolver, LaunchOptions, MAX_WAIT_MS,
    ScreencastFrame, TabInfo, frame_untrusted_content, inspect_browser_status,
    remove_company_profile_dir, validate_company_id,
};
use zerohead_core::{
    Actor, AgentFlagKind, AgentId, ApprovalId, ApprovalStatus, AttachmentKind,
    BrowserApprovalPolicy, BrowserConfig, BrowserConfigResult, BrowserConfigSetParams,
    BrowserHandbackParams, BrowserInputEvent, BrowserInputParams, BrowserInputResult,
    BrowserMouseButton, BrowserPolicy, BrowserPolicyGetParams, BrowserPolicyResult,
    BrowserPolicySetParams, BrowserProfileResetParams, BrowserProfileResetResult,
    BrowserSessionResult, BrowserSessionSummary, BrowserSessionsParams, BrowserSessionsResult,
    BrowserStatus, BrowserStopParams, BrowserStopResult, BrowserStreamProfile, BrowserTabSummary,
    BrowserTakeoverParams, BrowserTakeoverState, BrowserWatchParams, BrowserWatchResult, CompanyId,
    Event, InboxItemId, MAX_ATTACHMENTS_PER_RUN, MAX_MEDIA_BYTES_PER_RUN, RpcError, TaskId, now_ms,
};
use zerohead_engine::RunContext;
use zerohead_store::{
    AgentNoticeParams, CompanyDb, ExternalRequest, NewCompanyAttachment, StoreError,
};

use crate::AppState;
use crate::composio::blocking;
use crate::rpc::{self, Failure, Outcome};

/// Refusal text for local-only install mutations over remote Connect sessions.
const LOCAL_ONLY: &str = "Do this on the computer itself.";

/// Reserved `ExternalRequest.connector_id` used for browser write approvals so browser approvals
/// share Zerohead's exact approval-gate and `approval_run` pipeline with zero schema migrations.
pub(crate) const BROWSER_APPROVAL_CONNECTOR_ID: &str = "__browser__";
const BROWSER_APPROVAL_CONNECTOR_NAME: &str = "Managed Browser";

// Adaptive screencast limits.
const LOCAL_DEFAULT_FPS: u32 = 12;
const LOCAL_MAX_FPS: u32 = 15;
const LOCAL_DEFAULT_QUALITY: u32 = 75;
const LOCAL_DEFAULT_MAX_WIDTH: u32 = 1280;
const LOCAL_DEFAULT_MAX_HEIGHT: u32 = 720;
const LOCAL_MAX_FRAME_BYTES: usize = 512 * 1024;

const REMOTE_DEFAULT_FPS: u32 = 2;
const REMOTE_MAX_FPS: u32 = 4;
const REMOTE_DEFAULT_QUALITY: u32 = 55;
const REMOTE_DEFAULT_MAX_WIDTH: u32 = 960;
const REMOTE_DEFAULT_MAX_HEIGHT: u32 = 540;
/// Target decoded frame size budget over Connect E2EE (~120 KB decoded -> ~160 KB base64).
const REMOTE_TARGET_MAX_FRAME_BYTES: usize = 120 * 1024;
/// Hard cap for decoded frame bytes over Connect E2EE (~256 KB decoded -> ~342 KB base64),
/// staying well below Connect's 1 MiB frame ceiling.
const REMOTE_HARD_MAX_FRAME_BYTES: usize = 256 * 1024;
const REMOTE_MIN_QUALITY: u8 = 25;
const REMOTE_MIN_WIDTH: u32 = 480;
const REMOTE_MIN_HEIGHT: u32 = 320;

/// Minimum interval between forwarded `mouse_move` events to avoid flooding CDP or Connect.
const MOUSE_MOVE_MIN_INTERVAL: Duration = Duration::from_millis(25);

/// All 13 governed `browser_*` MCP tool names.
pub(crate) const BROWSER_TOOL_NAMES: [&str; 13] = [
    "browser_open",
    "browser_snapshot",
    "browser_click",
    "browser_type",
    "browser_press",
    "browser_select",
    "browser_scroll",
    "browser_wait",
    "browser_screenshot",
    "browser_tabs",
    "browser_console",
    "browser_close",
    "browser_request_takeover",
];

/// Returns `true` when `name` is one of the 13 managed browser MCP tools.
pub(crate) fn is_browser_tool(name: &str) -> bool {
    BROWSER_TOOL_NAMES.contains(&name)
}

/// One throttled, deduplicated screencast frame delivered directly to a subscribed WS watcher.
#[derive(Debug, Clone)]
pub(crate) struct BrowserFrameEvent {
    pub company_id: CompanyId,
    pub tab_id: Option<String>,
    pub mime_type: String,
    pub data_base64: String,
    pub width: u32,
    pub height: u32,
    pub seq: u64,
    pub timestamp_ms: i64,
}

#[derive(Debug, Clone)]
struct PendingFrame {
    tab_id: String,
    data_base64: String,
    width: u32,
    height: u32,
    timestamp_ms: i64,
    hash: [u8; 32],
}

struct WatcherEntry {
    remote: bool,
    target_fps: u32,
    quality: u32,
    max_width: u32,
    max_height: u32,
    tx: mpsc::Sender<BrowserFrameEvent>,
    last_sent_at: Option<Instant>,
    last_sent_hash: Option<[u8; 32]>,
    pending: Option<PendingFrame>,
    seq: u64,
}

#[derive(Default)]
struct CompanyBrowserState {
    lease: lease::Lease,
    view: u64,
    takeover_state: BrowserTakeoverState,
    takeover_reason: Option<String>,
    takeover_agent_id: Option<AgentId>,
    takeover_task_id: Option<TaskId>,
    takeover_inbox_item_id: Option<InboxItemId>,
    watchers: HashMap<u64, WatcherEntry>,
    screencast_tab_id: Option<String>,
    screencast_quality: u8,
    screencast_max_width: u32,
    screencast_max_height: u32,
    screencast_last_stepdown: Option<Instant>,
    screencast_task: Option<JoinHandle<()>>,
    last_mouse_move_at: Option<Instant>,
    last_activity_at: Option<i64>,
}

impl CompanyBrowserState {
    fn retire_view(&mut self) {
        self.view += 1;
        self.watchers.clear();
        self.screencast_tab_id = None;
        if let Some(task) = self.screencast_task.take() {
            task.abort();
        }
    }
}

/// Server-wide managed browser runtime coordinator.
pub(crate) struct BrowserRuntime {
    manager: Arc<BrowserManager>,
    companies: Arc<Mutex<HashMap<CompanyId, CompanyBrowserState>>>,
    session_events: broadcast::Sender<BrowserSessionSummary>,
    next_watcher_id: AtomicU64,
}

impl BrowserRuntime {
    pub(crate) fn new(data_dir: PathBuf, config: BrowserConfig) -> Self {
        let (session_events, _) = broadcast::channel(128);
        Self {
            manager: Arc::new(BrowserManager::new(data_dir, config)),
            companies: Arc::new(Mutex::new(HashMap::new())),
            session_events,
            next_watcher_id: AtomicU64::new(1),
        }
    }

    pub(crate) fn subscribe_sessions(&self) -> broadcast::Receiver<BrowserSessionSummary> {
        self.session_events.subscribe()
    }

    pub(crate) fn manager(&self) -> &Arc<BrowserManager> {
        &self.manager
    }

    /// Attaches a mock/external CDP WebSocket session for integration tests.
    pub(crate) async fn attach_cdp_session_with_resolver(
        &self,
        company_id: &CompanyId,
        ws_url: &str,
        policy: BrowserPolicy,
        resolver: Arc<dyn HostResolver>,
    ) -> Result<Arc<BrowserSession>, BrowserError> {
        let session = self
            .manager
            .attach_cdp_session_with_resolver(company_id.as_str(), ws_url, policy, resolver)
            .await?;
        {
            let mut map = self.companies.lock().await;
            map.entry(company_id.clone()).or_default().last_activity_at = Some(now_ms());
        }
        self.ensure_screencast_synced(company_id).await;
        self.emit_session_changed(company_id).await;
        Ok(session)
    }

    async fn owner_operation(&self, company_id: &CompanyId) -> Outcome<OwnedSemaphorePermit> {
        self.companies
            .lock()
            .await
            .entry(company_id.clone())
            .or_default()
            .lease
            .try_operation()
            .map_err(|msg| RpcError::conflict(msg).into())
    }

    async fn interrupt_agent(
        &self,
        company_id: &CompanyId,
        reason: &'static str,
    ) -> Outcome<OwnedSemaphorePermit> {
        let request = self
            .companies
            .lock()
            .await
            .entry(company_id.clone())
            .or_default()
            .lease
            .interrupt(reason);
        request
            .acquire()
            .await
            .map_err(|msg| RpcError::conflict(msg).into())
    }

    /// A quiet tab is not idle while a run owns it, even between calls.
    pub(crate) async fn reap_idle_sessions(&self) -> Vec<CompanyId> {
        // BrowserSession timestamps use std. Tests can advance the reaper's
        // clock while leaving the mock CDP connection and its activity intact.
        #[cfg(feature = "test-clock")]
        let idle_for = |last| tokio::time::Instant::from_std(last).elapsed();
        #[cfg(not(feature = "test-clock"))]
        let idle_for = |last: Instant| last.elapsed();

        let cfg = self.manager.config().await;
        let timeout = Duration::from_secs(u64::from(cfg.idle_shutdown_secs));
        let active_ids = self.manager.active_company_ids().await;
        let mut stopped = Vec::new();
        for id in active_ids {
            let cid = CompanyId::from(id.clone());
            let Some(session) = self.manager.get_session(&id).await else {
                continue;
            };
            if idle_for(session.last_activity().await) < timeout {
                continue;
            }
            let _permit = {
                let map = self.companies.lock().await;
                let Some(st) = map.get(&cid).filter(|st| st.idle()) else {
                    continue;
                };
                let Ok(permit) = st.lease.try_operation() else {
                    continue;
                };
                permit
            };
            if idle_for(session.last_activity().await) >= timeout && self.stop_company(&cid).await {
                stopped.push(cid);
            }
        }
        stopped
    }

    /// Shuts down all screencasts and active managed browser processes cleanly.
    pub(crate) async fn shutdown(&self) {
        let tasks: Vec<JoinHandle<()>> = {
            let mut map = self.companies.lock().await;
            let mut out = Vec::new();
            for st in map.values_mut() {
                st.lease.shutdown();
                if let Some(task) = st.screencast_task.take() {
                    out.push(task);
                }
                st.watchers.clear();
                st.screencast_tab_id = None;
            }
            out
        };
        for task in tasks {
            task.abort();
        }
        self.manager.stop_all().await;
    }

    /// Builds a live [`BrowserSessionSummary`] for `company_id`.
    pub(crate) async fn session_summary(&self, company_id: &CompanyId) -> BrowserSessionSummary {
        let view = self.view(company_id).await;
        let session = self.manager.get_session(company_id.as_str()).await;
        let (active, tabs, active_tab_id, url, title) = match session {
            Some(ref s) if !s.cdp().is_closed() => {
                let raw_tabs = s.list_tabs().await;
                let active_tab = raw_tabs
                    .iter()
                    .find(|t| t.active)
                    .or_else(|| raw_tabs.first());
                let active_tab_id = active_tab.map(|t| t.tab_id.clone());
                let url = active_tab.map(|t| t.url.clone());
                let title = active_tab.map(|t| t.title.clone());
                let tabs = raw_tabs
                    .into_iter()
                    .map(|t| BrowserTabSummary {
                        tab_id: t.tab_id,
                        url: t.url,
                        title: t.title,
                        active: t.active,
                    })
                    .collect();
                (true, tabs, active_tab_id, url, title)
            }
            _ => (false, Vec::new(), None, None, None),
        };
        let map = self.companies.lock().await;
        let st = map.get(company_id);
        let current = st.is_none_or(|s| s.view == view && !s.lease.reset_tabs);
        let holder = st
            .and_then(|s| s.lease.last.as_ref())
            .filter(|_| active && current);
        BrowserSessionSummary {
            company_id: company_id.clone(),
            active: active && current,
            tabs: if current { tabs } else { Vec::new() },
            active_tab_id: active_tab_id.filter(|_| current),
            url: url.filter(|_| current),
            title: title.filter(|_| current),
            watcher_count: st.map_or(0, |s| s.watchers.len() as u32),
            takeover_state: st.map_or(BrowserTakeoverState::None, |s| s.takeover_state),
            takeover_reason: st.and_then(|s| s.takeover_reason.clone()),
            takeover_agent_id: st
                .and_then(|s| s.takeover_agent_id.clone())
                .or_else(|| holder.map(|h| h.agent.clone())),
            takeover_task_id: st
                .and_then(|s| s.takeover_task_id.clone())
                .or_else(|| holder.and_then(|h| h.task.clone())),
            takeover_inbox_item_id: st.and_then(|s| s.takeover_inbox_item_id.clone()),
            last_activity_at: st.and_then(|s| s.last_activity_at),
        }
    }

    async fn view(&self, company_id: &CompanyId) -> u64 {
        self.companies
            .lock()
            .await
            .get(company_id)
            .map_or(0, |st| st.view)
    }

    async fn emit_session_changed(&self, company_id: &CompanyId) -> BrowserSessionSummary {
        let summary = self.session_summary(company_id).await;
        let _ = self.session_events.send(summary.clone());
        summary
    }

    /// Registers a screencast watcher on `company_id` and starts CDP `Page.startScreencast` on
    /// demand if a session and active tab exist.
    pub(crate) async fn watch(
        &self,
        company_id: &CompanyId,
        remote: bool,
        params: &BrowserWatchParams,
        tx: mpsc::Sender<BrowserFrameEvent>,
    ) -> (u64, BrowserWatchResult) {
        let profile = if remote {
            BrowserStreamProfile::Remote
        } else {
            BrowserStreamProfile::Local
        };
        let (target_fps, quality, max_width, max_height) = if remote {
            (
                params
                    .max_fps
                    .unwrap_or(REMOTE_DEFAULT_FPS)
                    .clamp(1, REMOTE_MAX_FPS),
                params
                    .quality
                    .unwrap_or(REMOTE_DEFAULT_QUALITY)
                    .clamp(20, 75),
                params
                    .max_width
                    .unwrap_or(REMOTE_DEFAULT_MAX_WIDTH)
                    .clamp(REMOTE_MIN_WIDTH, 1280),
                params
                    .max_height
                    .unwrap_or(REMOTE_DEFAULT_MAX_HEIGHT)
                    .clamp(REMOTE_MIN_HEIGHT, 720),
            )
        } else {
            (
                params
                    .max_fps
                    .unwrap_or(LOCAL_DEFAULT_FPS)
                    .clamp(1, LOCAL_MAX_FPS),
                params
                    .quality
                    .unwrap_or(LOCAL_DEFAULT_QUALITY)
                    .clamp(20, 95),
                params
                    .max_width
                    .unwrap_or(LOCAL_DEFAULT_MAX_WIDTH)
                    .clamp(320, 1920),
                params
                    .max_height
                    .unwrap_or(LOCAL_DEFAULT_MAX_HEIGHT)
                    .clamp(240, 1080),
            )
        };
        let watcher_id = self.next_watcher_id.fetch_add(1, Ordering::Relaxed);
        {
            let mut map = self.companies.lock().await;
            let st = map.entry(company_id.clone()).or_default();
            st.watchers.insert(
                watcher_id,
                WatcherEntry {
                    remote,
                    target_fps,
                    quality,
                    max_width,
                    max_height,
                    tx,
                    last_sent_at: None,
                    last_sent_hash: None,
                    pending: None,
                    seq: 0,
                },
            );
        }
        self.ensure_screencast_synced(company_id).await;
        let session = self.emit_session_changed(company_id).await;
        (
            watcher_id,
            BrowserWatchResult {
                session,
                profile,
                target_fps,
                quality,
            },
        )
    }

    /// Removes one watcher for `company_id`, stopping CDP screencast when watcher count reaches 0.
    pub(crate) async fn unwatch(
        &self,
        company_id: &CompanyId,
        watcher_id: u64,
    ) -> BrowserSessionSummary {
        let should_stop = {
            let mut map = self.companies.lock().await;
            if let Some(st) = map.get_mut(company_id) {
                if st.watchers.remove(&watcher_id).is_none() {
                    drop(map);
                    return self.session_summary(company_id).await;
                }
                st.watchers.is_empty()
            } else {
                false
            }
        };
        if should_stop {
            self.stop_screencast_for(company_id).await;
        } else {
            self.ensure_screencast_synced(company_id).await;
        }
        self.emit_session_changed(company_id).await
    }

    /// Removes every watcher owned by a closing WebSocket / Connect session.
    pub(crate) async fn unwatch_connection(&self, watched: &HashMap<CompanyId, u64>) {
        for (company_id, watcher_id) in watched {
            let _ = self.unwatch(company_id, *watcher_id).await;
        }
    }

    /// Stops screencast and the managed Chromium process for `company_id`. Returns `true` if a
    /// live session was stopped.
    pub(crate) async fn stop_company(&self, company_id: &CompanyId) -> bool {
        let session = self.manager.get_session(company_id.as_str()).await;
        let stop = async {
            self.stop_screencast_for(company_id).await;
            self.manager.stop_company(company_id.as_str()).await
        };
        tokio::pin!(stop);
        // A stuck browser may not acknowledge Browser.close either. Disconnect to wake
        // pending commands, then let the same shutdown finish reaping the process.
        let stopped = match tokio::time::timeout(Duration::from_secs(1), &mut stop).await {
            Ok(stopped) => stopped,
            Err(_) => {
                if let Some(session) = session {
                    session.cdp().close().await;
                }
                stop.await
            }
        };
        let had_state = {
            let mut map = self.companies.lock().await;
            if let Some(st) = map.get_mut(company_id) {
                let had = st.takeover_state != BrowserTakeoverState::None
                    || st.last_activity_at.is_some();
                st.takeover_state = BrowserTakeoverState::None;
                st.takeover_reason = None;
                st.takeover_agent_id = None;
                st.takeover_task_id = None;
                st.takeover_inbox_item_id = None;
                st.last_activity_at = None;
                st.lease.reset_tabs = false;
                st.retire_view();
                had
            } else {
                false
            }
        };
        if stopped || had_state {
            self.emit_session_changed(company_id).await;
        }
        stopped
    }

    async fn stop_screencast_for(&self, company_id: &CompanyId) {
        let (task, prev_tab) = {
            let mut map = self.companies.lock().await;
            if let Some(st) = map.get_mut(company_id) {
                for watcher in st.watchers.values_mut() {
                    watcher.pending = None;
                }
                (st.screencast_task.take(), st.screencast_tab_id.take())
            } else {
                (None, None)
            }
        };
        if let Some(task) = task {
            task.abort();
        }
        if let Some(tab_id) = prev_tab
            && let Some(session) = self.manager.get_session(company_id.as_str()).await
            && !session.cdp().is_closed()
        {
            let _ = session.stop_screencast(&tab_id).await;
        }
    }

    /// Starts, reconfigures, or stops CDP `Page.startScreencast` to match the active tab and the
    /// current watcher set for `company_id`.
    async fn ensure_screencast_synced(&self, company_id: &CompanyId) {
        let view = self.view(company_id).await;
        let session = match self.manager.get_session(company_id.as_str()).await {
            Some(s) if !s.cdp().is_closed() => s,
            _ => {
                self.stop_screencast_for(company_id).await;
                return;
            }
        };
        let active_tab = session.active_tab().await;
        let (has_watchers, desired_params, prev_tab, need_restart, has_task) = {
            let map = self.companies.lock().await;
            let Some(st) = map.get(company_id) else {
                return;
            };
            if st.view != view || st.lease.reset_tabs {
                return;
            }
            if st.watchers.is_empty() {
                (
                    false,
                    (75u8, 1280u32, 720u32, 1u32),
                    st.screencast_tab_id.clone(),
                    false,
                    st.screencast_task.is_some(),
                )
            } else {
                let any_remote = st.watchers.values().any(|w| w.remote);
                let mut quality =
                    st.watchers
                        .values()
                        .map(|w| w.quality)
                        .min()
                        .unwrap_or(if any_remote {
                            REMOTE_DEFAULT_QUALITY
                        } else {
                            LOCAL_DEFAULT_QUALITY
                        }) as u8;
                let mut max_width =
                    st.watchers
                        .values()
                        .map(|w| w.max_width)
                        .min()
                        .unwrap_or(if any_remote {
                            REMOTE_DEFAULT_MAX_WIDTH
                        } else {
                            LOCAL_DEFAULT_MAX_WIDTH
                        });
                let mut max_height =
                    st.watchers
                        .values()
                        .map(|w| w.max_height)
                        .min()
                        .unwrap_or(if any_remote {
                            REMOTE_DEFAULT_MAX_HEIGHT
                        } else {
                            LOCAL_DEFAULT_MAX_HEIGHT
                        });
                // Preserve any adaptive step-down already in effect.
                if st.screencast_quality > 0 && st.screencast_quality < quality {
                    quality = st.screencast_quality;
                }
                if st.screencast_max_width > 0 && st.screencast_max_width < max_width {
                    max_width = st.screencast_max_width;
                }
                if st.screencast_max_height > 0 && st.screencast_max_height < max_height {
                    max_height = st.screencast_max_height;
                }
                let every_nth = if any_remote && !st.watchers.values().any(|w| !w.remote) {
                    2
                } else {
                    1
                };
                let target_tab = active_tab.as_ref().map(|t| t.tab_id.as_str());
                let changed = st.screencast_tab_id.as_deref() != target_tab
                    || st.screencast_quality != quality
                    || st.screencast_max_width != max_width
                    || st.screencast_max_height != max_height;
                (
                    true,
                    (quality, max_width, max_height, every_nth),
                    st.screencast_tab_id.clone(),
                    changed,
                    st.screencast_task.is_some(),
                )
            }
        };

        let Some(tab) = active_tab.filter(|_| has_watchers) else {
            self.stop_screencast_for(company_id).await;
            return;
        };

        if !need_restart && has_task {
            return;
        }

        if let Some(old_tab) = prev_tab
            && old_tab != tab.tab_id
        {
            let _ = session.stop_screencast(&old_tab).await;
        }

        let (quality, max_width, max_height, every_nth) = desired_params;
        if let Err(err) = session
            .start_screencast(
                &tab.tab_id,
                "jpeg",
                quality,
                max_width,
                max_height,
                every_nth,
            )
            .await
        {
            tracing::debug!(company_id = %company_id, error = %err, "Page.startScreencast failed");
            return;
        }

        let mut map = self.companies.lock().await;
        let Some(st) = map.get_mut(company_id) else {
            return;
        };
        if st.view != view || st.lease.reset_tabs || st.watchers.is_empty() {
            return;
        }
        if st.screencast_tab_id.as_deref() != Some(&tab.tab_id) {
            for watcher in st.watchers.values_mut() {
                watcher.pending = None;
                watcher.last_sent_hash = None;
            }
        }
        st.screencast_tab_id = Some(tab.tab_id.clone());
        st.screencast_quality = quality;
        st.screencast_max_width = max_width;
        st.screencast_max_height = max_height;
        if st.screencast_task.is_none() {
            let rx = session.subscribe_screencast();
            let companies = Arc::clone(&self.companies);
            let session_for_task = Arc::clone(&session);
            let cid = company_id.clone();
            st.screencast_task = Some(tokio::spawn(async move {
                run_screencast_pump(cid, view, session_for_task, companies, rx).await;
            }));
        }
    }

    async fn get_or_launch_for_company(
        &self,
        state: &AppState,
        company_id: &CompanyId,
    ) -> Result<Arc<BrowserSession>, String> {
        let store = state.store.clone();
        let cid = company_id.clone();
        let policy = tokio::task::spawn_blocking(move || store.company(&cid)?.get_browser_policy())
            .await
            .map_err(|e| format!("internal error: {e}"))?
            .map_err(|e| e.to_string())?;

        let session = self
            .manager
            .get_or_launch_session(company_id.as_str(), policy, LaunchOptions::default())
            .await
            .map_err(|e| e.to_string())?;
        {
            let mut map = self.companies.lock().await;
            map.entry(company_id.clone()).or_default().last_activity_at = Some(now_ms());
        }
        Ok(session)
    }

    async fn note_activity(&self, company_id: &CompanyId) {
        let mut map = self.companies.lock().await;
        map.entry(company_id.clone()).or_default().last_activity_at = Some(now_ms());
    }

    async fn prepare_view(
        &self,
        cid: &CompanyId,
        reset: bool,
        old_tab: Option<String>,
    ) -> Result<(), String> {
        if reset {
            // End the old subscription before announcing a different conversation.
            self.emit_session_changed(cid).await;
        }
        if let Some(session) = self.manager.get_session(cid.as_str()).await {
            if let Some(tab) = old_tab {
                let _ = session.stop_screencast(&tab).await;
            }
            if reset {
                // Keep the signed-in Chromium profile, including session cookies. Leave the
                // reset pending on error or interruption so no caller inherits a partial reset.
                for tab in session.list_tabs().await {
                    session
                        .close_tab(&tab.tab_id)
                        .await
                        .map_err(|e| e.to_string())?;
                }
            }
        }
        if reset {
            let mut map = self.companies.lock().await;
            let st = map.get_mut(cid).ok_or(lease::ENDED)?;
            st.lease.reset_tabs = false;
            st.view += 1;
        }
        self.emit_session_changed(cid).await;
        Ok(())
    }
}

/// Pumps incoming CDP `Page.screencastFrame` events to subscribed watchers with:
/// - Immediate `Page.screencastFrameAck`
/// - Per-watcher rate limiting (10–15 FPS local, 1–4 FPS remote) with settled-frame flush
/// - SHA-256 unchanged-frame deduplication
/// - Hard payload size capping and automatic quality/dimension step-down for Connect E2EE
async fn run_screencast_pump(
    company_id: CompanyId,
    view: u64,
    session: Arc<BrowserSession>,
    companies: Arc<Mutex<HashMap<CompanyId, CompanyBrowserState>>>,
    mut rx: broadcast::Receiver<ScreencastFrame>,
) {
    let mut flush_tick = tokio::time::interval(Duration::from_millis(100));
    flush_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    loop {
        tokio::select! {
            received = rx.recv() => {
                match received {
                    Ok(frame) => {
                        let _ = session
                            .ack_screencast_frame(&frame.session_id, frame.screencast_session_id)
                            .await;
                        let maybe_reconfigure =
                            deliver_screencast_frame(&company_id, view, &companies, frame).await;
                        if let Some((tab_id, quality, width, height)) = maybe_reconfigure {
                            let _ = session
                                .start_screencast(&tab_id, "jpeg", quality, width, height, 2)
                                .await;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
            _ = flush_tick.tick() => {
                let keep_going = flush_pending_frames(&company_id, view, &companies).await;
                if !keep_going {
                    break;
                }
            }
        }
    }
}

fn hash_frame(data_base64: &str) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(data_base64.as_bytes());
    let out = hasher.finalize();
    let mut arr = [0u8; 32];
    arr.copy_from_slice(&out);
    arr
}

fn approx_decoded_bytes(data_base64: &str) -> usize {
    (data_base64.len() / 4) * 3
}

async fn deliver_screencast_frame(
    company_id: &CompanyId,
    view: u64,
    companies: &Arc<Mutex<HashMap<CompanyId, CompanyBrowserState>>>,
    frame: ScreencastFrame,
) -> Option<(String, u8, u32, u32)> {
    let hash = hash_frame(&frame.data_base64);
    let decoded_bytes = approx_decoded_bytes(&frame.data_base64);
    let now = Instant::now();

    let mut map = companies.lock().await;
    let st = map.get_mut(company_id)?;
    if st.view != view
        || st.screencast_tab_id.as_ref() != Some(&frame.tab_id)
        || st.watchers.is_empty()
    {
        return None;
    }

    let mut needs_remote_stepdown = false;
    let mut dead_watchers = Vec::new();

    for (&watcher_id, watcher) in &mut st.watchers {
        if watcher.remote && decoded_bytes > REMOTE_TARGET_MAX_FRAME_BYTES {
            needs_remote_stepdown = true;
        }
        let hard_cap = if watcher.remote {
            REMOTE_HARD_MAX_FRAME_BYTES
        } else {
            LOCAL_MAX_FRAME_BYTES
        };
        if decoded_bytes > hard_cap {
            // Never transmit an oversized frame over Connect or local WS; step down quality instead.
            if watcher.remote {
                needs_remote_stepdown = true;
            }
            continue;
        }
        // Unchanged-frame deduplication.
        if watcher.last_sent_hash == Some(hash) {
            continue;
        }
        let min_interval = Duration::from_millis(1000 / u64::from(watcher.target_fps.max(1)));
        let ready = watcher
            .last_sent_at
            .is_none_or(|prev| now.duration_since(prev) >= min_interval);
        if !ready {
            // Hold the newest changed frame so it flushes once the throttle interval elapses.
            watcher.pending = Some(PendingFrame {
                tab_id: frame.tab_id.clone(),
                data_base64: frame.data_base64.clone(),
                width: frame.width,
                height: frame.height,
                timestamp_ms: frame.timestamp_ms,
                hash,
            });
            continue;
        }

        watcher.seq += 1;
        let event = BrowserFrameEvent {
            company_id: company_id.clone(),
            tab_id: Some(frame.tab_id.clone()),
            mime_type: "image/jpeg".to_owned(),
            data_base64: frame.data_base64.clone(),
            width: frame.width,
            height: frame.height,
            seq: watcher.seq,
            timestamp_ms: frame.timestamp_ms,
        };
        match watcher.tx.try_send(event) {
            Ok(()) => {
                watcher.last_sent_at = Some(now);
                watcher.last_sent_hash = Some(hash);
                watcher.pending = None;
            }
            Err(mpsc::error::TrySendError::Full(_)) => {
                watcher.seq -= 1;
                watcher.pending = Some(PendingFrame {
                    tab_id: frame.tab_id.clone(),
                    data_base64: frame.data_base64.clone(),
                    width: frame.width,
                    height: frame.height,
                    timestamp_ms: frame.timestamp_ms,
                    hash,
                });
            }
            Err(mpsc::error::TrySendError::Closed(_)) => {
                dead_watchers.push(watcher_id);
            }
        }
    }

    for id in dead_watchers {
        st.watchers.remove(&id);
    }

    if needs_remote_stepdown
        && st
            .screencast_last_stepdown
            .is_none_or(|prev| now.duration_since(prev) >= Duration::from_millis(500))
    {
        let next_quality = st
            .screencast_quality
            .saturating_sub(15)
            .max(REMOTE_MIN_QUALITY);
        let next_width = (st.screencast_max_width * 3 / 4).max(REMOTE_MIN_WIDTH);
        let next_height = (st.screencast_max_height * 3 / 4).max(REMOTE_MIN_HEIGHT);
        if next_quality < st.screencast_quality
            || next_width < st.screencast_max_width
            || next_height < st.screencast_max_height
        {
            st.screencast_quality = next_quality;
            st.screencast_max_width = next_width;
            st.screencast_max_height = next_height;
            st.screencast_last_stepdown = Some(now);
            if let Some(tab_id) = st.screencast_tab_id.clone() {
                return Some((tab_id, next_quality, next_width, next_height));
            }
        }
    }

    None
}

async fn flush_pending_frames(
    company_id: &CompanyId,
    view: u64,
    companies: &Arc<Mutex<HashMap<CompanyId, CompanyBrowserState>>>,
) -> bool {
    let now = Instant::now();
    let mut map = companies.lock().await;
    let Some(st) = map.get_mut(company_id) else {
        return false;
    };
    if st.view != view || st.watchers.is_empty() {
        return false;
    }
    let mut dead = Vec::new();
    for (&watcher_id, watcher) in &mut st.watchers {
        let Some(pending) = watcher.pending.as_ref() else {
            continue;
        };
        if watcher.last_sent_hash == Some(pending.hash) {
            watcher.pending = None;
            continue;
        }
        let min_interval = Duration::from_millis(1000 / u64::from(watcher.target_fps.max(1)));
        let ready = watcher
            .last_sent_at
            .is_none_or(|prev| now.duration_since(prev) >= min_interval);
        if !ready {
            continue;
        }
        let Some(pending) = watcher.pending.take() else {
            continue;
        };
        watcher.seq += 1;
        let event = BrowserFrameEvent {
            company_id: company_id.clone(),
            tab_id: Some(pending.tab_id.clone()),
            mime_type: "image/jpeg".to_owned(),
            data_base64: pending.data_base64.clone(),
            width: pending.width,
            height: pending.height,
            seq: watcher.seq,
            timestamp_ms: pending.timestamp_ms,
        };
        match watcher.tx.try_send(event) {
            Ok(()) => {
                watcher.last_sent_at = Some(now);
                watcher.last_sent_hash = Some(pending.hash);
            }
            Err(mpsc::error::TrySendError::Full(_)) => {
                watcher.seq -= 1;
                watcher.pending = Some(pending);
            }
            Err(mpsc::error::TrySendError::Closed(_)) => {
                dead.push(watcher_id);
            }
        }
    }
    for id in dead {
        st.watchers.remove(&id);
    }
    !st.watchers.is_empty()
}

// ============================================================================
// Client RPC Handlers (`browser.*`)
// ============================================================================

pub(crate) async fn dispatch_rpc(
    state: &AppState,
    method: &str,
    raw: Value,
    remote: bool,
) -> Outcome<Value> {
    match method {
        "browser.status" => rpc::result(rpc_status(state).await?),
        "browser.config_get" => rpc::result(rpc_config_get(state).await?),
        "browser.config_set" => {
            if remote {
                return Err(RpcError::conflict(LOCAL_ONLY).into());
            }
            let p: BrowserConfigSetParams = rpc::params(raw)?;
            rpc::result(rpc_config_set(state, p).await?)
        }
        "browser.policy_get" => {
            let p: BrowserPolicyGetParams = rpc::params(raw)?;
            rpc::result(rpc_policy_get(state, p).await?)
        }
        "browser.policy_set" => {
            let p: BrowserPolicySetParams = rpc::params(raw)?;
            rpc::result(rpc_policy_set(state, p).await?)
        }
        "browser.profile_reset" => {
            if remote {
                return Err(RpcError::conflict(LOCAL_ONLY).into());
            }
            let p: BrowserProfileResetParams = rpc::params(raw)?;
            rpc::result(rpc_profile_reset(state, p).await?)
        }
        "browser.sessions" => {
            let p: BrowserSessionsParams = if raw.is_null() {
                BrowserSessionsParams::default()
            } else {
                rpc::params(raw)?
            };
            rpc::result(rpc_sessions(state, p).await?)
        }
        "browser.takeover" => {
            let p: BrowserTakeoverParams = rpc::params(raw)?;
            rpc::result(rpc_takeover(state, p).await?)
        }
        "browser.input" => {
            let p: BrowserInputParams = rpc::params(raw)?;
            rpc::result(rpc_input(state, p).await?)
        }
        "browser.handback" => {
            let p: BrowserHandbackParams = rpc::params(raw)?;
            rpc::result(rpc_handback(state, p).await?)
        }
        "browser.stop" => {
            let p: BrowserStopParams = if raw.is_null() {
                BrowserStopParams::default()
            } else {
                rpc::params(raw)?
            };
            rpc::result(rpc_stop(state, p).await?)
        }
        _ => Err(RpcError::not_found(format!("unknown method `{method}`")).into()),
    }
}

async fn rpc_status(state: &AppState) -> Outcome<BrowserStatus> {
    let store = state.store.clone();
    let status = blocking(move || {
        let cfg = store.get_browser_config()?;
        let data_dir = store.root().to_path_buf();
        Ok(inspect_browser_status(&data_dir, &cfg))
    })
    .await?;
    Ok(status)
}

async fn rpc_config_get(state: &AppState) -> Outcome<BrowserConfigResult> {
    let store = state.store.clone();
    let config = blocking(move || Ok(store.get_browser_config()?)).await?;
    Ok(BrowserConfigResult { config })
}

async fn rpc_config_set(
    state: &AppState,
    p: BrowserConfigSetParams,
) -> Outcome<BrowserConfigResult> {
    let store = state.store.clone();
    let saved = blocking(move || {
        let mut cfg = store.get_browser_config()?;
        if let Some(binary_path) = p.binary_path {
            let trimmed = binary_path.trim();
            cfg.binary_path = (!trimmed.is_empty()).then(|| trimmed.to_owned());
        }
        if let Some(max_pages) = p.max_concurrent_pages {
            cfg.max_concurrent_pages = max_pages;
        }
        if let Some(idle_secs) = p.idle_shutdown_secs {
            cfg.idle_shutdown_secs = idle_secs;
        }
        Ok(store.set_browser_config(&cfg)?)
    })
    .await?;
    state.browser.manager().update_config(saved.clone()).await;
    Ok(BrowserConfigResult { config: saved })
}

async fn rpc_policy_get(
    state: &AppState,
    p: BrowserPolicyGetParams,
) -> Outcome<BrowserPolicyResult> {
    let store = state.store.clone();
    let company_id = p.company_id;
    let policy = blocking(move || Ok(store.company(&company_id)?.get_browser_policy()?)).await?;
    Ok(BrowserPolicyResult { policy })
}

async fn rpc_policy_set(
    state: &AppState,
    p: BrowserPolicySetParams,
) -> Outcome<BrowserPolicyResult> {
    let store = state.store.clone();
    let company_id = p.company_id.clone();
    let saved = blocking(move || {
        let db = store.company(&company_id)?;
        let mut policy = db.get_browser_policy()?;
        if let Some(allow_localhost) = p.allow_localhost {
            policy.allow_localhost = allow_localhost;
        }
        if let Some(allowed) = p.allowed_domains {
            policy.allowed_domains = allowed;
        }
        if let Some(blocked) = p.blocked_domains {
            policy.blocked_domains = blocked;
        }
        if let Some(approval) = p.approval_policy {
            policy.approval_policy = approval;
        }
        let saved = db.set_browser_policy(&policy)?;
        let _ = db.add_activity(
            &Actor::User,
            "browser.policy_updated",
            "company",
            company_id.as_str(),
            json!({
                "allow_localhost": saved.allow_localhost,
                "approval_policy": saved.approval_policy,
            }),
        );
        Ok(saved)
    })
    .await?;
    if let Some(session) = state
        .browser
        .manager()
        .get_session(p.company_id.as_str())
        .await
    {
        session.update_policy(saved.clone()).await;
    }
    Ok(BrowserPolicyResult { policy: saved })
}

async fn rpc_profile_reset(
    state: &AppState,
    p: BrowserProfileResetParams,
) -> Outcome<BrowserProfileResetResult> {
    validate_company_id(p.company_id.as_str()).map_err(|e| RpcError::invalid(e.to_string()))?;
    // Confirm company exists.
    let store = state.store.clone();
    let cid = p.company_id.clone();
    blocking(move || {
        let _ = store.get_company(&cid)?;
        Ok(())
    })
    .await?;

    let _permit = state
        .browser
        .interrupt_agent(&p.company_id, lease::STOPPED)
        .await?;
    let _ = state.browser.stop_company(&p.company_id).await;
    let data_dir = state.store.root().to_path_buf();
    let company_id = p.company_id.clone();
    let store = state.store.clone();
    let removed = blocking(move || {
        let removed = remove_company_profile_dir(&data_dir, company_id.as_str())
            .map_err(|e| RpcError::invalid(e.to_string()))?;
        if let Ok(db) = store.company(&company_id) {
            let _ = db.add_activity(
                &Actor::User,
                "browser.profile_reset",
                "company",
                company_id.as_str(),
                json!({ "removed": removed }),
            );
        }
        Ok(removed)
    })
    .await?;
    state.browser.emit_session_changed(&p.company_id).await;
    Ok(BrowserProfileResetResult {
        company_id: p.company_id,
        removed,
    })
}

async fn rpc_sessions(
    state: &AppState,
    p: BrowserSessionsParams,
) -> Outcome<BrowserSessionsResult> {
    if let Some(cid) = p.company_id {
        let store = state.store.clone();
        let check = cid.clone();
        blocking(move || {
            let _ = store.get_company(&check)?;
            Ok(())
        })
        .await?;
        let summary = state.browser.session_summary(&cid).await;
        let sessions = if summary.active
            || summary.watcher_count > 0
            || summary.takeover_state != BrowserTakeoverState::None
        {
            vec![summary]
        } else {
            Vec::new()
        };
        return Ok(BrowserSessionsResult { sessions });
    }

    let mut company_ids: Vec<CompanyId> = state
        .browser
        .manager()
        .active_company_ids()
        .await
        .into_iter()
        .map(CompanyId::from)
        .collect();
    {
        let map = state.browser.companies.lock().await;
        for (cid, st) in map.iter() {
            if (!st.watchers.is_empty() || st.takeover_state != BrowserTakeoverState::None)
                && !company_ids.contains(cid)
            {
                company_ids.push(cid.clone());
            }
        }
    }
    company_ids.sort_by(|a, b| a.as_str().cmp(b.as_str()));
    let mut sessions = Vec::with_capacity(company_ids.len());
    for cid in company_ids {
        sessions.push(state.browser.session_summary(&cid).await);
    }
    Ok(BrowserSessionsResult { sessions })
}

async fn rpc_takeover(state: &AppState, p: BrowserTakeoverParams) -> Outcome<BrowserSessionResult> {
    let _permit = state
        .browser
        .interrupt_agent(&p.company_id, lease::TAKEN)
        .await?;
    let store = state.store.clone();
    let cid = p.company_id.clone();
    let reason_clean = p
        .reason
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);
    let reason_for_log = reason_clean.clone();
    blocking(move || {
        let db = store.company(&cid)?;
        let _ = db.add_activity(
            &Actor::User,
            "browser.takeover_started",
            "company",
            cid.as_str(),
            json!({ "reason": reason_for_log }),
        );
        Ok(())
    })
    .await?;

    {
        let mut map = state.browser.companies.lock().await;
        let st = map.entry(p.company_id.clone()).or_default();
        st.takeover_state = BrowserTakeoverState::Active;
        if let Some(reason) = reason_clean {
            st.takeover_reason = Some(reason);
        }
        st.last_activity_at = Some(now_ms());
    }
    let session = state.browser.emit_session_changed(&p.company_id).await;
    Ok(BrowserSessionResult { session })
}

async fn rpc_input(state: &AppState, p: BrowserInputParams) -> Outcome<BrowserInputResult> {
    let _permit = state.browser.owner_operation(&p.company_id).await?;
    // Reject input unless human takeover is actively engaged.
    let throttled = {
        let mut map = state.browser.companies.lock().await;
        let Some(st) = map.get_mut(&p.company_id) else {
            return Err(
                RpcError::conflict("Human takeover must be active to send browser input.").into(),
            );
        };
        if st.takeover_state != BrowserTakeoverState::Active {
            return Err(
                RpcError::conflict("Human takeover must be active to send browser input.").into(),
            );
        }
        st.last_activity_at = Some(now_ms());
        if matches!(p.event, BrowserInputEvent::MouseMove { .. }) {
            let now = Instant::now();
            if st
                .last_mouse_move_at
                .is_some_and(|prev| now.duration_since(prev) < MOUSE_MOVE_MIN_INTERVAL)
            {
                true
            } else {
                st.last_mouse_move_at = Some(now);
                false
            }
        } else {
            false
        }
    };
    if throttled {
        return Ok(BrowserInputResult {
            ok: true,
            url: None,
        });
    }

    let Some(session) = state
        .browser
        .manager()
        .get_session(p.company_id.as_str())
        .await
    else {
        return Err(
            RpcError::conflict("No active managed browser session for this company.").into(),
        );
    };

    let tab = match &p.event {
        BrowserInputEvent::Navigate { .. } => {
            session.ensure_active_tab().await.map_err(map_browser_err)?
        }
        _ => session
            .tab_by_id_or_active(None)
            .await
            .map_err(map_browser_err)?,
    };

    let mut resulting_url = None;
    match p.event {
        BrowserInputEvent::MouseMove {
            x,
            y,
            buttons,
            modifiers,
        } => {
            session
                .dispatch_mouse_event(
                    &tab.tab_id,
                    "mouseMoved",
                    x,
                    y,
                    None,
                    buttons,
                    None,
                    None,
                    None,
                    modifiers.unwrap_or(0),
                )
                .await
                .map_err(map_browser_err)?;
        }
        BrowserInputEvent::MouseDown {
            x,
            y,
            button,
            click_count,
            modifiers,
        } => {
            let btn = button.unwrap_or(BrowserMouseButton::Left).as_cdp();
            session
                .dispatch_mouse_event(
                    &tab.tab_id,
                    "mousePressed",
                    x,
                    y,
                    Some(btn),
                    None,
                    Some(click_count.unwrap_or(1).clamp(1, 3)),
                    None,
                    None,
                    modifiers.unwrap_or(0),
                )
                .await
                .map_err(map_browser_err)?;
        }
        BrowserInputEvent::MouseUp {
            x,
            y,
            button,
            click_count,
            modifiers,
        } => {
            let btn = button.unwrap_or(BrowserMouseButton::Left).as_cdp();
            session
                .dispatch_mouse_event(
                    &tab.tab_id,
                    "mouseReleased",
                    x,
                    y,
                    Some(btn),
                    None,
                    Some(click_count.unwrap_or(1).clamp(1, 3)),
                    None,
                    None,
                    modifiers.unwrap_or(0),
                )
                .await
                .map_err(map_browser_err)?;
        }
        BrowserInputEvent::Click {
            x,
            y,
            button,
            click_count,
            modifiers,
        } => {
            let btn = button.unwrap_or(BrowserMouseButton::Left).as_cdp();
            let count = click_count.unwrap_or(1).clamp(1, 3);
            let mods = modifiers.unwrap_or(0);
            session
                .dispatch_mouse_event(
                    &tab.tab_id,
                    "mouseMoved",
                    x,
                    y,
                    None,
                    None,
                    None,
                    None,
                    None,
                    mods,
                )
                .await
                .map_err(map_browser_err)?;
            for n in 1..=count {
                session
                    .dispatch_mouse_event(
                        &tab.tab_id,
                        "mousePressed",
                        x,
                        y,
                        Some(btn),
                        None,
                        Some(n),
                        None,
                        None,
                        mods,
                    )
                    .await
                    .map_err(map_browser_err)?;
                session
                    .dispatch_mouse_event(
                        &tab.tab_id,
                        "mouseReleased",
                        x,
                        y,
                        Some(btn),
                        None,
                        Some(n),
                        None,
                        None,
                        mods,
                    )
                    .await
                    .map_err(map_browser_err)?;
            }
        }
        BrowserInputEvent::Wheel {
            x,
            y,
            delta_x,
            delta_y,
            modifiers,
        } => {
            session
                .dispatch_mouse_event(
                    &tab.tab_id,
                    "mouseWheel",
                    x,
                    y,
                    None,
                    None,
                    None,
                    Some(delta_x),
                    Some(delta_y),
                    modifiers.unwrap_or(0),
                )
                .await
                .map_err(map_browser_err)?;
        }
        BrowserInputEvent::KeyDown {
            key,
            code,
            text,
            modifiers,
        } => {
            session
                .dispatch_key_event(
                    &tab.tab_id,
                    "keyDown",
                    &key,
                    code.as_deref(),
                    text.as_deref(),
                    modifiers.unwrap_or(0),
                )
                .await
                .map_err(map_browser_err)?;
        }
        BrowserInputEvent::KeyUp {
            key,
            code,
            modifiers,
        } => {
            session
                .dispatch_key_event(
                    &tab.tab_id,
                    "keyUp",
                    &key,
                    code.as_deref(),
                    None,
                    modifiers.unwrap_or(0),
                )
                .await
                .map_err(map_browser_err)?;
        }
        BrowserInputEvent::Char { text } => {
            session
                .insert_text(&tab.tab_id, &text)
                .await
                .map_err(map_browser_err)?;
        }
        BrowserInputEvent::Press { key, modifiers } => {
            session
                .press_key(&tab.tab_id, &key, modifiers.unwrap_or(0))
                .await
                .map_err(map_browser_err)?;
        }
        BrowserInputEvent::Navigate { url } => {
            // Enforces full SSRF, scheme, allow_localhost, and domain policy.
            let nav_url = session
                .navigate(&tab.tab_id, &url)
                .await
                .map_err(map_browser_err)?;
            resulting_url = Some(nav_url);
            state.browser.ensure_screencast_synced(&p.company_id).await;
            state.browser.emit_session_changed(&p.company_id).await;
        }
        BrowserInputEvent::Back {} => {
            resulting_url = session
                .go_back(&tab.tab_id)
                .await
                .map_err(map_browser_err)?;
            state.browser.emit_session_changed(&p.company_id).await;
        }
        BrowserInputEvent::Forward {} => {
            resulting_url = session
                .go_forward(&tab.tab_id)
                .await
                .map_err(map_browser_err)?;
            state.browser.emit_session_changed(&p.company_id).await;
        }
        BrowserInputEvent::Reload {} => {
            session.reload(&tab.tab_id).await.map_err(map_browser_err)?;
        }
    }

    Ok(BrowserInputResult {
        ok: true,
        url: resulting_url,
    })
}

async fn rpc_handback(state: &AppState, p: BrowserHandbackParams) -> Outcome<BrowserSessionResult> {
    let _permit = state.browser.owner_operation(&p.company_id).await?;
    let (inbox_item_id, _task_id) = {
        let mut map = state.browser.companies.lock().await;
        let st = map.entry(p.company_id.clone()).or_default();
        st.takeover_state = BrowserTakeoverState::None;
        st.takeover_reason = None;
        st.takeover_agent_id = None;
        let task_id = st.takeover_task_id.take();
        let item_id = st.takeover_inbox_item_id.take();
        st.last_activity_at = Some(now_ms());
        (item_id, task_id)
    };

    let note = p
        .note
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Owner handed browser control back. Continue your task.")
        .to_owned();

    let store = state.store.clone();
    let cid = p.company_id.clone();
    let item_for_db = inbox_item_id.clone();
    let note_for_db = note.clone();
    let answered = blocking(move || {
        let db = store.company(&cid)?;
        let _ = db.add_activity(
            &Actor::User,
            "browser.takeover_handed_back",
            "company",
            cid.as_str(),
            json!({ "inbox_item_id": item_for_db, "note": note_for_db }),
        );
        if let Some(ref item_id) = item_for_db {
            match db.answer_inbox_item(item_id, None, Some(&note_for_db), now_ms()) {
                Ok(ans) => return Ok(Some(ans)),
                Err(StoreError::Conflict(_)) | Err(StoreError::NotFound(_)) => {
                    // Already answered via Inbox UI/Chat Bridge.
                    return Ok(None);
                }
                Err(err) => return Err(Failure::from(err)),
            }
        }
        Ok(None)
    })
    .await?;

    if let Some(ans) = answered {
        state.engine.publish(
            &p.company_id,
            Event::InboxUpdated {
                item: Box::new(ans.item),
            },
        );
        if let Some(comment) = ans.comment {
            state
                .engine
                .publish(&p.company_id, Event::CommentCreated { comment });
        }
        if let Some(task) = ans.task {
            state
                .engine
                .publish(&p.company_id, Event::TaskUpdated { task });
        }
    }

    let session = state.browser.emit_session_changed(&p.company_id).await;
    Ok(BrowserSessionResult { session })
}

async fn rpc_stop(state: &AppState, p: BrowserStopParams) -> Outcome<BrowserStopResult> {
    // Interrupt all launches before asking the manager for sessions: a launch itself
    // can be holding the manager's sessions lock until Chromium answers.
    let requests = {
        let mut companies = state.browser.companies.lock().await;
        companies
            .iter_mut()
            .filter(|(id, _)| p.company_id.as_ref().is_none_or(|wanted| *id == wanted))
            .map(|(id, st)| (id.clone(), st.lease.interrupt(lease::STOPPED)))
            .collect::<Vec<_>>()
    };
    let mut stopped_company_ids = Vec::new();
    for stopped in
        futures_util::future::join_all(requests.into_iter().map(|(cid, request)| async move {
            let _permit = request.acquire().await.map_err(RpcError::conflict)?;
            Ok::<_, RpcError>(state.browser.stop_company(&cid).await.then_some(cid))
        }))
        .await
    {
        stopped_company_ids.extend(stopped?);
    }
    stopped_company_ids.sort_by(|a, b| a.as_str().cmp(b.as_str()));
    Ok(BrowserStopResult {
        stopped_company_ids,
    })
}

fn map_browser_err(err: BrowserError) -> Failure {
    match err {
        BrowserError::InvalidUrl { .. }
        | BrowserError::DisallowedScheme { .. }
        | BrowserError::LocalhostDisabled { .. }
        | BrowserError::SsrfBlocked { .. }
        | BrowserError::DomainBlocked { .. }
        | BrowserError::DomainNotAllowed { .. }
        | BrowserError::InvalidCompanyId { .. }
        | BrowserError::InvalidArgument(_) => RpcError::invalid(err.to_string()).into(),
        BrowserError::TabNotFound { .. } | BrowserError::RefNotFound { .. } => {
            RpcError::not_found(err.to_string()).into()
        }
        BrowserError::PageLimitReached { .. } => RpcError::conflict(err.to_string()).into(),
        other => RpcError::internal(other.to_string()).into(),
    }
}

// ============================================================================
// Governed `browser_*` MCP Tool Execution & Approval Integration
// ============================================================================

#[derive(Deserialize)]
struct BrowserOpenArgs {
    url: String,
    #[serde(default)]
    tab_id: Option<String>,
    #[serde(default)]
    new_tab: bool,
}

#[derive(Deserialize)]
struct BrowserSnapshotArgs {
    #[serde(default)]
    tab_id: Option<String>,
    #[serde(default)]
    max_nodes: Option<usize>,
    #[serde(default)]
    max_chars: Option<usize>,
}

#[derive(Deserialize)]
struct BrowserClickArgs {
    #[serde(rename = "ref")]
    ref_id: String,
    #[serde(default)]
    tab_id: Option<String>,
    #[serde(default)]
    button: Option<String>,
    #[serde(default)]
    click_count: Option<u32>,
    #[serde(default)]
    submit: Option<bool>,
}

#[derive(Deserialize)]
struct BrowserTypeArgs {
    #[serde(rename = "ref")]
    ref_id: String,
    text: String,
    #[serde(default)]
    tab_id: Option<String>,
    #[serde(default)]
    clear: bool,
    #[serde(default)]
    submit: bool,
}

#[derive(Deserialize)]
struct BrowserPressArgs {
    key: String,
    #[serde(default)]
    tab_id: Option<String>,
    #[serde(default)]
    submit: Option<bool>,
}

#[derive(Deserialize)]
struct BrowserSelectArgs {
    #[serde(rename = "ref")]
    ref_id: String,
    #[serde(default)]
    value: Option<String>,
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    tab_id: Option<String>,
}

#[derive(Deserialize)]
struct BrowserScrollArgs {
    #[serde(default, rename = "ref")]
    ref_id: Option<String>,
    #[serde(default)]
    direction: Option<String>,
    #[serde(default)]
    delta_x: Option<f64>,
    #[serde(default)]
    delta_y: Option<f64>,
    #[serde(default)]
    tab_id: Option<String>,
}

#[derive(Deserialize)]
struct BrowserWaitArgs {
    #[serde(default)]
    ms: Option<u64>,
    #[serde(default)]
    text: Option<String>,
    #[serde(default, rename = "ref")]
    ref_id: Option<String>,
    #[serde(default)]
    timeout_ms: Option<u64>,
    #[serde(default)]
    tab_id: Option<String>,
}

#[derive(Deserialize)]
struct BrowserScreenshotArgs {
    #[serde(default)]
    tab_id: Option<String>,
    #[serde(default)]
    format: Option<String>,
    #[serde(default)]
    quality: Option<u8>,
    #[serde(default)]
    full_page: bool,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    caption: Option<String>,
    #[serde(default)]
    task_id: Option<TaskId>,
}

#[derive(Deserialize)]
struct BrowserTabsArgs {
    action: String,
    #[serde(default)]
    tab_id: Option<String>,
    #[serde(default)]
    url: Option<String>,
}

#[derive(Deserialize)]
struct BrowserConsoleArgs {
    #[serde(default)]
    tab_id: Option<String>,
    #[serde(default)]
    limit: Option<usize>,
    #[serde(default)]
    export_trace: bool,
}

#[derive(Deserialize)]
struct BrowserCloseArgs {
    #[serde(default)]
    tab_id: Option<String>,
}

#[derive(Deserialize)]
struct BrowserRequestTakeoverArgs {
    reason: String,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    task_id: Option<TaskId>,
}

/// Checks whether the agent has `browser_enabled == true` and loads the company's `BrowserPolicy`.
async fn load_agent_browser_access(
    state: &AppState,
    context: &RunContext,
) -> Result<(bool, BrowserPolicy), String> {
    let store = state.store.clone();
    let company_id = context.company_id.clone();
    let agent_id = context.agent_id.clone();
    tokio::task::spawn_blocking(move || {
        let db = store.company(&company_id).map_err(|e| e.to_string())?;
        let enabled = db
            .get_agent_browser_enabled(&agent_id)
            .map_err(|e| e.to_string())?;
        let policy = db.get_browser_policy().map_err(|e| e.to_string())?;
        Ok((enabled, policy))
    })
    .await
    .map_err(|e| format!("internal error: {e}"))?
}

async fn log_agent_browser_activity(
    state: &AppState,
    context: &RunContext,
    action: &str,
    details: Value,
) {
    let store = state.store.clone();
    let company_id = context.company_id.clone();
    let agent_id = context.agent_id.clone();
    let action = action.to_owned();
    let entity_id = context
        .task_id
        .as_ref()
        .map(|t| t.as_str().to_owned())
        .unwrap_or_else(|| context.company_id.as_str().to_owned());
    let entity_type = if context.task_id.is_some() {
        "task"
    } else {
        "company"
    };
    let _ = tokio::task::spawn_blocking(move || {
        if let Ok(db) = store.company(&company_id) {
            let _ = db.add_activity(
                &Actor::Agent(agent_id),
                &action,
                entity_type,
                &entity_id,
                details,
            );
        }
    })
    .await;
}

/// Executes a governed `browser_*` MCP tool call for an agent run.
pub(crate) async fn agent_call(
    state: AppState,
    context: RunContext,
    name: String,
    arguments: Value,
) -> Result<String, String> {
    run_browser_call(&state, &context, &name, arguments, None).await
}

/// Executes a previously approved browser action via `approval_run { approval_id }`.
pub(crate) async fn agent_run_approval(
    state: AppState,
    context: RunContext,
    approval_id: ApprovalId,
) -> Result<String, String> {
    run_browser_call(
        &state,
        &context,
        "approval_run",
        Value::Null,
        Some(approval_id),
    )
    .await
}

async fn run_browser_call(
    state: &AppState,
    context: &RunContext,
    name: &str,
    arguments: Value,
    approval: Option<ApprovalId>,
) -> Result<String, String> {
    let (enabled, policy) = load_agent_browser_access(state, context).await?;
    if !enabled {
        log_agent_browser_activity(
            state,
            context,
            "browser.action_denied",
            json!({ "tool": name, "approval_id": approval, "reason": "browser_enabled is false" }),
        )
        .await;
        return Err("Browser access is disabled for this agent (opt-in required).".to_owned());
    }

    let cid = &context.company_id;
    let ((_permit, end), interrupt, change) = {
        let mut map = state.browser.companies.lock().await;
        let st = map.entry(cid.clone()).or_default();
        let moved = st
            .lease
            .last
            .as_ref()
            .is_some_and(|h| h.run != context.run_id);
        let old_tab = st.screencast_tab_id.clone();
        let access = st.enter(
            context,
            conversation_key(context),
            approval.is_some(),
            || state.engine.run_cancel_token(&context.run_id),
        )?;
        let change = (moved || st.lease.reset_tabs).then_some((st.lease.reset_tabs, old_tab));
        (access, st.lease.listen(), change)
    };
    let call = async {
        if let Some((reset, old_tab)) = change {
            state.browser.prepare_view(cid, reset, old_tab).await?;
        }
        if let Some(id) = approval {
            run_approval(state, context, id).await
        } else {
            agent_call_inner(state, context, name, arguments, (enabled, policy), None).await
        }
    };
    tokio::select! {
        biased;
        reason = interrupt => Err(reason.unwrap_or(lease::ENDED).into()),
        () = end.cancelled() => Err(lease::ENDED.into()),
        () = state.shutdown.cancelled() => Err(lease::ENDED.into()),
        result = call => result,
    }
}

async fn run_approval(
    state: &AppState,
    context: &RunContext,
    approval_id: ApprovalId,
) -> Result<String, String> {
    let check_state = state.clone();
    let check_ctx = context.clone();
    let check_id = approval_id.clone();
    let (external, details) = tokio::task::spawn_blocking(move || {
        let db = check_state
            .store
            .company(&check_ctx.company_id)
            .map_err(|e| e.to_string())?;
        let approval = match db.get_approval(&check_id) {
            Ok(a)
                if a.agent_id == check_ctx.agent_id
                    && db
                        .approval_is_of_run(&check_id, &check_ctx.run_id)
                        .map_err(|e| e.to_string())? =>
            {
                a
            }
            _ => return Err("There is no approval of yours with that id.".to_owned()),
        };
        if approval.task_id != check_ctx.task_id {
            return Err("That browser approval belongs to another task.".to_owned());
        }
        let Some(ext) = db
            .external_request(&check_id)
            .map_err(|e| e.to_string())?
            .filter(|e| e.connector_id == BROWSER_APPROVAL_CONNECTOR_ID)
        else {
            return Err("That approval is not for a managed browser action.".to_owned());
        };
        if let Some(why) = db
            .approval_refusal(&check_id, &check_ctx.run_id)
            .map_err(|e| e.to_string())?
        {
            return Err(format!("{why} Nothing was executed."));
        }
        match approval.status {
            ApprovalStatus::Pending => {
                return Err(
                    "That approval is still waiting for the owner's decision. Nothing was executed. Stop and wait."
                        .to_owned(),
                );
            }
            ApprovalStatus::Rejected => {
                return Err(
                    "The owner rejected that approval. Nothing was executed, and it authorises nothing."
                        .to_owned(),
                );
            }
            ApprovalStatus::Approved => {}
        }
        if let Some(meta) = &approval.external {
            if meta.used_at.is_some() {
                return Err(
                    "That approval has already been used. Nothing was executed.".to_owned(),
                );
            }
            if meta.expires_at.is_some_and(|at| at <= now_ms()) {
                return Err("That approval expired, so it authorises nothing.".to_owned());
            }
        }
        Ok((ext, approval.details))
    })
    .await
    .map_err(|e| format!("internal error: {e}"))??;

    if !matches!(
        external.tool.as_str(),
        "browser_click" | "browser_type" | "browser_press" | "browser_select"
    ) {
        return Err("That action cannot use a browser approval.".into());
    }

    let (enabled, policy) = load_agent_browser_access(state, context).await?;
    if !enabled {
        return Err("Browser access is disabled for this agent (opt-in required).".into());
    }
    agent_call_inner(
        state,
        context,
        &external.tool,
        external.arguments,
        (enabled, policy),
        Some(&ApprovedAction {
            id: approval_id,
            digest: external.arguments_digest,
            details,
        }),
    )
    .await
}

struct ApprovedAction {
    id: ApprovalId,
    digest: String,
    details: String,
}

async fn claim_page_approval(
    state: &AppState,
    context: &RunContext,
    approval_id: ApprovalId,
    tool: &str,
) -> Result<(), String> {
    let engine = state.engine.clone();
    let claim_id = approval_id.clone();
    let claim_context = context.clone();
    let claimed = tokio::task::spawn_blocking(move || {
        engine.claim_external_approval(&claim_context, &claim_id)
    })
    .await
    .map_err(|e| format!("internal error: {e}"))?
    .map_err(|e| e.to_string())?;
    if !claimed {
        return Err("That approval can no longer be used: it was already used or expired.".into());
    }
    // Don't put another database round trip between the claim and the action.
    let state = state.clone();
    let context = context.clone();
    let details = json!({"approval_id": approval_id, "tool": tool});
    tokio::spawn(async move {
        log_agent_browser_activity(&state, &context, "browser.approval_claimed", details).await;
    });
    Ok(())
}

fn conversation_key(context: &RunContext) -> Option<&TaskId> {
    context.task_id.as_ref()
}

fn without_fragment(url: &str) -> &str {
    url.split_once('#').map_or(url, |(page, _)| page)
}

const PAGE_CHANGED: &str = "The browser page changed. Open the approved page and try again.";
const ELEMENT_CHANGED: &str =
    "The browser element changed. Check the page and ask for approval again.";

async fn action_target(
    state: &AppState,
    context: &RunContext,
    tab_id: Option<&str>,
) -> Result<(Arc<BrowserSession>, TabInfo), String> {
    let session = state
        .browser
        .manager()
        .get_session(context.company_id.as_str())
        .await
        .filter(|s| !s.cdp().is_closed())
        .ok_or(lease::OPEN_FIRST)?;
    let tab = session
        .tab_by_id_or_active(tab_id)
        .await
        .map_err(|_| lease::OPEN_FIRST)?;
    Ok((session, tab))
}

// A ref is only a position in the last snapshot. Re-read it even for the matching-call
// shortcut. An explicit approval can be the first call after reopening the page.
async fn element_target(
    state: &AppState,
    context: &RunContext,
    tab_id: Option<&str>,
    reference: &str,
    approval: Option<&ApprovedAction>,
) -> Result<(Arc<BrowserSession>, TabInfo, AxNodeRef), String> {
    let (session, tab) = action_target(state, context, tab_id).await?;
    let previous = session.resolve_ref_detail(&tab.tab_id, reference).await;
    session
        .snapshot_ax_tree(
            &tab.tab_id,
            AxSerializeOptions {
                max_nodes: 1000,
                max_chars: 64_000,
            },
        )
        .await
        .map_err(|e| e.to_string())?;
    let current = session
        .resolve_ref_detail(&tab.tab_id, reference)
        .await
        .ok_or(ELEMENT_CHANGED)?;
    if approval.is_none() && previous.as_ref() != Some(&current) {
        return Err(ELEMENT_CHANGED.into());
    }
    let tab = session
        .tab_by_id_or_active(Some(&tab.tab_id))
        .await
        .map_err(|_| lease::OPEN_FIRST)?;
    Ok((session, tab, current))
}

fn looks_like_consequential_click(role: &str, name: &str) -> bool {
    let lower_role = role.to_ascii_lowercase();
    if lower_role != "button" && lower_role != "menuitem" && lower_role != "link" {
        return false;
    }
    let lower_name = name.to_ascii_lowercase();
    const KEYWORDS: [&str; 12] = [
        "submit",
        "pay",
        "purchase",
        "buy",
        "checkout",
        "delete",
        "remove",
        "confirm",
        "publish",
        "send",
        "post",
        "place order",
    ];
    KEYWORDS.iter().any(|kw| lower_name.contains(kw))
}

struct GovernanceCheck<'a> {
    policy: &'a BrowserPolicy,
    agent_browser_enabled: bool,
    tool_name: &'a str,
    action: BrowserActionKind,
    target_url: Option<String>,
    description: String,
    raw_arguments: &'a Value,
    approval: Option<&'a ApprovedAction>,
}

async fn enforce_governance(
    state: &AppState,
    context: &RunContext,
    check: GovernanceCheck<'_>,
) -> Result<Option<String>, String> {
    let GovernanceCheck {
        policy,
        agent_browser_enabled,
        tool_name,
        action,
        target_url,
        description,
        raw_arguments,
        approval,
    } = check;
    // In work another bot asked for, everything the strictest setting would hold waits for the
    // owner, whatever the setting is.
    let asked = {
        let (store, context) = (state.store.clone(), context.clone());
        tokio::task::spawn_blocking(move || {
            store
                .company(&context.company_id)?
                .asked_work_of_run(&context.run_id)
        })
        .await
        .map_err(|e| format!("internal error: {e}"))?
        .map_err(|e| e.to_string())?
    };
    if action.is_write()
        && let Some(over) = asked.as_ref().and_then(|asked| asked.over)
    {
        return Err(over.to_owned());
    }
    let mut policy = policy.clone();
    if asked.is_some() {
        policy.approval_policy = BrowserApprovalPolicy::AllWrites;
    }
    let decision = zerohead_browser::evaluate_action(
        &policy,
        &BrowserActionRequest {
            agent_browser_enabled,
            action,
            target_url: target_url.clone(),
            description: description.clone(),
        },
    );
    let page = target_url.as_deref().map(without_fragment);
    let digest = || {
        // Not the run: the decision wakes a new one, also for work without a task.
        zerohead_connectors::arguments_digest(&json!({
            "tool": tool_name, "arguments": raw_arguments, "page": page,
            "description": description, "conversation": conversation_key(context),
        }))
    };
    if let Some(approved) = approval
        && !matches!(decision, GovernanceDecision::Deny { .. })
    {
        if approved.digest != digest() {
            // Only the digest decides. The displayed URL helps explain a refusal.
            let original = approved
                .details
                .rsplit_once("\nURL: ")
                .map(|(_, url)| without_fragment(url));
            return Err(if original != page {
                PAGE_CHANGED
            } else {
                ELEMENT_CHANGED
            }
            .into());
        }
        claim_page_approval(state, context, approved.id.clone(), tool_name).await?;
        return Ok(None);
    }
    match decision {
        GovernanceDecision::Allow => Ok(None),
        GovernanceDecision::Deny { reason } => {
            log_agent_browser_activity(
                state,
                context,
                "browser.action_denied",
                json!({
                    "tool": tool_name,
                    "action": action.label(),
                    "reason": reason,
                    "url": target_url,
                }),
            )
            .await;
            Err(reason)
        }
        GovernanceDecision::RequireApproval { reason } => {
            let reason = if asked.is_some() {
                format!(
                    "Another bot asked for this work, so the browser action `{}` needs you.",
                    action.label()
                )
            } else {
                reason
            };
            let digest = digest();
            // If an unused approved approval already matches this exact call, claim & execute it.
            let check_state = state.clone();
            let check_context = context.clone();
            let tool_owned = tool_name.to_owned();
            let digest_for_check = digest.clone();
            let existing = tokio::task::spawn_blocking(move || {
                check_state
                    .engine
                    .usable_external_approval(
                        &check_context,
                        BROWSER_APPROVAL_CONNECTOR_ID,
                        &tool_owned,
                        &digest_for_check,
                        None,
                    )
                    .map_err(|e| e.to_string())
            })
            .await
            .map_err(|e| format!("internal error: {e}"))??;

            if let Some((approval_id, _)) = existing {
                claim_page_approval(state, context, approval_id, tool_name).await?;
                return Ok(None);
            }

            let summary = raw_arguments.to_string();
            let external = ExternalRequest {
                source_note_path: None,
                agent_id: context.agent_id.to_string(),
                connector_id: BROWSER_APPROVAL_CONNECTOR_ID.to_owned(),
                connector_name: BROWSER_APPROVAL_CONNECTOR_NAME.to_owned(),
                tool: tool_name.to_owned(),
                exposed_name: tool_name.to_owned(),
                arguments: raw_arguments.clone(),
                arguments_digest: digest,
                arguments_summary: summary.chars().take(500).collect(),
            };
            let title = format!("Browser action: {description}")
                .chars()
                .take(180)
                .collect::<String>();
            let details = match &target_url {
                Some(u) => format!("{reason}\n\nAction: {description}\nURL: {u}"),
                None => format!("{reason}\n\nAction: {description}"),
            };
            let req_state = state.clone();
            let req_ctx = context.clone();
            let (approval, created) = tokio::task::spawn_blocking(move || {
                req_state
                    .engine
                    .request_external_approval(
                        &req_ctx.company_id,
                        zerohead_engine::ApprovalAsk {
                            agent_id: req_ctx.agent_id,
                            run_id: req_ctx.run_id,
                            task_id: req_ctx.task_id,
                            title,
                            details,
                            kind: None,
                        },
                        &external,
                    )
                    .map_err(|e| e.to_string())
            })
            .await
            .map_err(|e| format!("internal error: {e}"))??;

            log_agent_browser_activity(
                state,
                context,
                "browser.approval_requested",
                json!({
                    "approval_id": approval.id,
                    "tool": tool_name,
                    "action": action.label(),
                    "url": target_url,
                }),
            )
            .await;

            let msg = if created {
                format!(
                    "This browser action needs the owner's approval before it can run. Stop and wait; \
                     when approved, run it once with approval_run.\nApproval ID: {}",
                    approval.id
                )
            } else {
                format!(
                    "This exact browser action is already waiting for the owner's approval. Stop and wait.\n\
                     Approval ID: {}",
                    approval.id
                )
            };
            Ok(Some(msg))
        }
    }
}

async fn agent_call_inner(
    state: &AppState,
    context: &RunContext,
    name: &str,
    arguments: Value,
    (enabled, policy): (bool, BrowserPolicy),
    approval: Option<&ApprovedAction>,
) -> Result<String, String> {
    if name == "browser_request_takeover" {
        let args: BrowserRequestTakeoverArgs =
            serde_json::from_value(arguments).map_err(|e| format!("bad arguments: {e}"))?;
        return tool_request_takeover(state, context, args).await;
    }

    match name {
        "browser_open" => {
            let args: BrowserOpenArgs = serde_json::from_value(arguments.clone())
                .map_err(|e| format!("bad arguments: {e}"))?;
            if let Some(wait_msg) = enforce_governance(
                state,
                context,
                GovernanceCheck {
                    policy: &policy,
                    agent_browser_enabled: enabled,
                    tool_name: name,
                    action: BrowserActionKind::Navigate,
                    target_url: Some(args.url.clone()),
                    description: format!("open {}", args.url),
                    raw_arguments: &arguments,
                    approval,
                },
            )
            .await?
            {
                return Ok(wait_msg);
            }
            let session = state
                .browser
                .get_or_launch_for_company(state, &context.company_id)
                .await?;
            let tab = if args.new_tab {
                session
                    .create_tab(Some(&args.url))
                    .await
                    .map_err(|e| e.to_string())?
            } else if let Some(ref tid) = args.tab_id {
                let _ = session
                    .navigate(tid, &args.url)
                    .await
                    .map_err(|e| e.to_string())?;
                session
                    .tab_by_id_or_active(Some(tid))
                    .await
                    .map_err(|e| e.to_string())?
            } else if let Some(existing) = session.active_tab().await {
                let _ = session
                    .navigate(&existing.tab_id, &args.url)
                    .await
                    .map_err(|e| e.to_string())?;
                session
                    .tab_by_id_or_active(Some(&existing.tab_id))
                    .await
                    .map_err(|e| e.to_string())?
            } else {
                session
                    .create_tab(Some(&args.url))
                    .await
                    .map_err(|e| e.to_string())?
            };
            state.browser.note_activity(&context.company_id).await;
            state
                .browser
                .ensure_screencast_synced(&context.company_id)
                .await;
            state
                .browser
                .emit_session_changed(&context.company_id)
                .await;
            log_agent_browser_activity(
                state,
                context,
                "browser.open",
                json!({ "tab_id": tab.tab_id, "url": tab.url }),
            )
            .await;
            Ok(json!({
                "tab_id": tab.tab_id,
                "url": tab.url,
                "title": tab.title,
            })
            .to_string())
        }
        "browser_snapshot" => {
            let args: BrowserSnapshotArgs = serde_json::from_value(arguments.clone())
                .map_err(|e| format!("bad arguments: {e}"))?;
            let session = state
                .browser
                .manager()
                .get_session(context.company_id.as_str())
                .await
                .ok_or_else(|| "No active browser session. Call browser_open first.".to_owned())?;
            let tab = session
                .tab_by_id_or_active(args.tab_id.as_deref())
                .await
                .map_err(|e| e.to_string())?;
            let mut opts = AxSerializeOptions::default();
            if let Some(n) = args.max_nodes {
                opts.max_nodes = n.clamp(1, 1000);
            }
            if let Some(c) = args.max_chars {
                opts.max_chars = c.clamp(256, 64_000);
            }
            let snap = session
                .snapshot_ax_tree(&tab.tab_id, opts)
                .await
                .map_err(|e| e.to_string())?;
            state.browser.note_activity(&context.company_id).await;
            Ok(format!(
                "tab_id: {}\nurl: {}\ntitle: {}\nnodes: {} (truncated: {})\n\n{}",
                tab.tab_id, snap.url, snap.title, snap.node_count, snap.truncated, snap.framed_text
            ))
        }
        "browser_click" => {
            let args: BrowserClickArgs = serde_json::from_value(arguments.clone())
                .map_err(|e| format!("bad arguments: {e}"))?;
            let (session, tab, detail) = element_target(
                state,
                context,
                args.tab_id.as_deref(),
                &args.ref_id,
                approval,
            )
            .await?;
            let consequential = args.submit == Some(true)
                || looks_like_consequential_click(&detail.role, &detail.name);
            let action = if consequential {
                BrowserActionKind::SubmitForm
            } else {
                BrowserActionKind::Click
            };
            if let Some(wait_msg) = enforce_governance(
                state,
                context,
                GovernanceCheck {
                    policy: &policy,
                    agent_browser_enabled: enabled,
                    tool_name: name,
                    action,
                    target_url: Some(tab.url.clone()),
                    description: format!("click {} {:?}", detail.role, detail.name),
                    raw_arguments: &arguments,
                    approval,
                },
            )
            .await?
            {
                return Ok(wait_msg);
            }
            let button = args.button.as_deref().unwrap_or("left");
            let count = args.click_count.unwrap_or(1);
            let (x, y) = session
                .click_ref(&tab.tab_id, &args.ref_id, button, count)
                .await
                .map_err(|e| e.to_string())?;
            state.browser.note_activity(&context.company_id).await;
            log_agent_browser_activity(
                state,
                context,
                "browser.click",
                json!({ "tab_id": tab.tab_id, "ref": args.ref_id, "url": tab.url, "x": x, "y": y }),
            )
            .await;
            Ok(json!({
                "ok": true,
                "tab_id": tab.tab_id,
                "ref": args.ref_id,
                "x": x,
                "y": y,
            })
            .to_string())
        }
        "browser_type" => {
            let args: BrowserTypeArgs = serde_json::from_value(arguments.clone())
                .map_err(|e| format!("bad arguments: {e}"))?;
            let (session, tab, detail) = element_target(
                state,
                context,
                args.tab_id.as_deref(),
                &args.ref_id,
                approval,
            )
            .await?;
            let action = if args.submit {
                BrowserActionKind::SubmitForm
            } else {
                BrowserActionKind::Type
            };
            if let Some(wait_msg) = enforce_governance(
                state,
                context,
                GovernanceCheck {
                    policy: &policy,
                    agent_browser_enabled: enabled,
                    tool_name: name,
                    action,
                    target_url: Some(tab.url.clone()),
                    description: format!(
                        "type into {} {:?}{}",
                        detail.role,
                        detail.name,
                        if args.submit { " and submit" } else { "" }
                    ),
                    raw_arguments: &arguments,
                    approval,
                },
            )
            .await?
            {
                return Ok(wait_msg);
            }
            session
                .type_ref(
                    &tab.tab_id,
                    &args.ref_id,
                    &args.text,
                    args.clear,
                    args.submit,
                )
                .await
                .map_err(|e| e.to_string())?;
            state.browser.note_activity(&context.company_id).await;
            log_agent_browser_activity(
                state,
                context,
                "browser.type",
                json!({
                    "tab_id": tab.tab_id,
                    "ref": args.ref_id,
                    "chars": args.text.chars().count(),
                    "clear": args.clear,
                    "submit": args.submit,
                    "url": tab.url,
                }),
            )
            .await;
            Ok(json!({
                "ok": true,
                "tab_id": tab.tab_id,
                "ref": args.ref_id,
                "submitted": args.submit,
            })
            .to_string())
        }
        "browser_press" => {
            let args: BrowserPressArgs = serde_json::from_value(arguments.clone())
                .map_err(|e| format!("bad arguments: {e}"))?;
            let (session, tab) = action_target(state, context, args.tab_id.as_deref()).await?;
            let action = if args.submit == Some(true) {
                BrowserActionKind::SubmitForm
            } else {
                BrowserActionKind::PressKey
            };
            if let Some(wait_msg) = enforce_governance(
                state,
                context,
                GovernanceCheck {
                    policy: &policy,
                    agent_browser_enabled: enabled,
                    tool_name: name,
                    action,
                    target_url: Some(tab.url.clone()),
                    description: format!("press key {}", args.key),
                    raw_arguments: &arguments,
                    approval,
                },
            )
            .await?
            {
                return Ok(wait_msg);
            }
            session
                .press_key(&tab.tab_id, &args.key, 0)
                .await
                .map_err(|e| e.to_string())?;
            state.browser.note_activity(&context.company_id).await;
            log_agent_browser_activity(
                state,
                context,
                "browser.press",
                json!({ "tab_id": tab.tab_id, "key": args.key, "url": tab.url }),
            )
            .await;
            Ok(json!({ "ok": true, "tab_id": tab.tab_id, "key": args.key }).to_string())
        }
        "browser_select" => {
            let args: BrowserSelectArgs = serde_json::from_value(arguments.clone())
                .map_err(|e| format!("bad arguments: {e}"))?;
            let (session, tab, detail) = element_target(
                state,
                context,
                args.tab_id.as_deref(),
                &args.ref_id,
                approval,
            )
            .await?;
            if let Some(wait_msg) = enforce_governance(
                state,
                context,
                GovernanceCheck {
                    policy: &policy,
                    agent_browser_enabled: enabled,
                    tool_name: name,
                    action: BrowserActionKind::SelectOption,
                    target_url: Some(tab.url.clone()),
                    description: format!("select option on {} {:?}", detail.role, detail.name),
                    raw_arguments: &arguments,
                    approval,
                },
            )
            .await?
            {
                return Ok(wait_msg);
            }
            let selected = session
                .select_option(
                    &tab.tab_id,
                    &args.ref_id,
                    args.value.as_deref(),
                    args.label.as_deref(),
                )
                .await
                .map_err(|e| e.to_string())?;
            state.browser.note_activity(&context.company_id).await;
            log_agent_browser_activity(
                state,
                context,
                "browser.select",
                json!({ "tab_id": tab.tab_id, "ref": args.ref_id, "selected": selected, "url": tab.url }),
            )
            .await;
            Ok(json!({ "ok": true, "tab_id": tab.tab_id, "selected": selected }).to_string())
        }
        "browser_scroll" => {
            let args: BrowserScrollArgs = serde_json::from_value(arguments.clone())
                .map_err(|e| format!("bad arguments: {e}"))?;
            let session = state
                .browser
                .manager()
                .get_session(context.company_id.as_str())
                .await
                .ok_or_else(|| "No active browser session. Call browser_open first.".to_owned())?;
            let tab = session
                .tab_by_id_or_active(args.tab_id.as_deref())
                .await
                .map_err(|e| e.to_string())?;
            session
                .scroll(
                    &tab.tab_id,
                    args.ref_id.as_deref(),
                    args.direction.as_deref(),
                    args.delta_x,
                    args.delta_y,
                )
                .await
                .map_err(|e| e.to_string())?;
            state.browser.note_activity(&context.company_id).await;
            Ok(json!({ "ok": true, "tab_id": tab.tab_id }).to_string())
        }
        "browser_wait" => {
            let args: BrowserWaitArgs = serde_json::from_value(arguments.clone())
                .map_err(|e| format!("bad arguments: {e}"))?;
            let session = state
                .browser
                .manager()
                .get_session(context.company_id.as_str())
                .await
                .ok_or_else(|| "No active browser session. Call browser_open first.".to_owned())?;
            let tab = session
                .tab_by_id_or_active(args.tab_id.as_deref())
                .await
                .map_err(|e| e.to_string())?;
            let matched = session
                .wait(
                    &tab.tab_id,
                    args.ms,
                    args.text.as_deref(),
                    args.ref_id.as_deref(),
                    args.timeout_ms,
                )
                .await
                .map_err(|e| e.to_string())?;
            state.browser.note_activity(&context.company_id).await;
            Ok(json!({
                "ok": matched,
                "matched": matched,
                "max_wait_ms": MAX_WAIT_MS,
                "tab_id": tab.tab_id,
            })
            .to_string())
        }
        "browser_screenshot" => {
            let args: BrowserScreenshotArgs = serde_json::from_value(arguments.clone())
                .map_err(|e| format!("bad arguments: {e}"))?;
            tool_screenshot(state, context, args).await
        }
        "browser_tabs" => {
            let args: BrowserTabsArgs = serde_json::from_value(arguments.clone())
                .map_err(|e| format!("bad arguments: {e}"))?;
            tool_tabs(state, context, args).await
        }
        "browser_console" => {
            let args: BrowserConsoleArgs = serde_json::from_value(arguments.clone())
                .map_err(|e| format!("bad arguments: {e}"))?;
            let session = state
                .browser
                .manager()
                .get_session(context.company_id.as_str())
                .await
                .ok_or_else(|| "No active browser session. Call browser_open first.".to_owned())?;
            let mut export = session.export_diagnostics().await;
            // Diagnostics outlive closed tabs. Tab IDs are unique for this Chromium session.
            let visible = |id: &str| export.tabs.iter().any(|tab| tab.tab_id == id);
            export.console.retain(|entry| visible(&entry.tab_id));
            export.failed_network.retain(|entry| visible(&entry.tab_id));
            export.policy_events.retain(|entry| visible(&entry.tab_id));
            state.browser.note_activity(&context.company_id).await;
            if args.export_trace {
                let framed = export.to_framed_json();
                return Ok(format!(
                    "console_entries: {}\nfailed_network_entries: {}\npolicy_events: {}\n\n{framed}",
                    export.console.len(),
                    export.failed_network.len(),
                    export.policy_events.len()
                ));
            }
            let limit = args.limit.unwrap_or(50).clamp(1, 200);
            let console: Vec<_> = export
                .console
                .into_iter()
                .filter(|c| args.tab_id.as_deref().is_none_or(|t| c.tab_id == t))
                .rev()
                .take(limit)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            let network: Vec<_> = export
                .failed_network
                .into_iter()
                .filter(|n| args.tab_id.as_deref().is_none_or(|t| n.tab_id == t))
                .rev()
                .take(limit)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            let body = serde_json::to_string_pretty(&json!({
                "console": console,
                "failed_network": network,
            }))
            .unwrap_or_else(|_| "{}".to_owned());
            Ok(frame_untrusted_content("browser_console", None, &body))
        }
        "browser_close" => {
            let args: BrowserCloseArgs = serde_json::from_value(arguments.clone())
                .map_err(|e| format!("bad arguments: {e}"))?;
            if let Some(tab_id) = args.tab_id {
                let session = state
                    .browser
                    .manager()
                    .get_session(context.company_id.as_str())
                    .await
                    .ok_or_else(|| "No active browser session.".to_owned())?;
                session
                    .close_tab(&tab_id)
                    .await
                    .map_err(|e| e.to_string())?;
                state
                    .browser
                    .ensure_screencast_synced(&context.company_id)
                    .await;
                state
                    .browser
                    .emit_session_changed(&context.company_id)
                    .await;
                log_agent_browser_activity(
                    state,
                    context,
                    "browser.close",
                    json!({ "tab_id": tab_id }),
                )
                .await;
                Ok(json!({ "closed_tab_id": tab_id }).to_string())
            } else {
                let stopped = state.browser.stop_company(&context.company_id).await;
                log_agent_browser_activity(
                    state,
                    context,
                    "browser.close",
                    json!({ "stopped_session": stopped }),
                )
                .await;
                Ok(json!({ "closed_session": stopped }).to_string())
            }
        }
        other => Err(format!("unknown browser tool `{other}`")),
    }
}

async fn tool_tabs(
    state: &AppState,
    context: &RunContext,
    args: BrowserTabsArgs,
) -> Result<String, String> {
    let action = args.action.trim().to_ascii_lowercase();
    match action.as_str() {
        "list" => {
            let Some(session) = state
                .browser
                .manager()
                .get_session(context.company_id.as_str())
                .await
            else {
                return Ok(json!({ "tabs": [] }).to_string());
            };
            let tabs = session.list_tabs().await;
            Ok(json!({ "tabs": tabs }).to_string())
        }
        "new" => {
            let session = state
                .browser
                .get_or_launch_for_company(state, &context.company_id)
                .await?;
            let tab = session
                .create_tab(args.url.as_deref())
                .await
                .map_err(|e| e.to_string())?;
            state.browser.note_activity(&context.company_id).await;
            state
                .browser
                .ensure_screencast_synced(&context.company_id)
                .await;
            state
                .browser
                .emit_session_changed(&context.company_id)
                .await;
            log_agent_browser_activity(
                state,
                context,
                "browser.tabs",
                json!({ "action": "new", "tab_id": tab.tab_id, "url": tab.url }),
            )
            .await;
            Ok(json!({ "tab": tab }).to_string())
        }
        "switch" => {
            let tab_id = args
                .tab_id
                .as_deref()
                .ok_or_else(|| "tab_id is required for action `switch`".to_owned())?;
            let session = state
                .browser
                .manager()
                .get_session(context.company_id.as_str())
                .await
                .ok_or_else(|| "No active browser session.".to_owned())?;
            let tab = session
                .switch_tab(tab_id)
                .await
                .map_err(|e| e.to_string())?;
            state.browser.note_activity(&context.company_id).await;
            state
                .browser
                .ensure_screencast_synced(&context.company_id)
                .await;
            state
                .browser
                .emit_session_changed(&context.company_id)
                .await;
            Ok(json!({ "tab": tab }).to_string())
        }
        "close" => {
            let tab_id = args
                .tab_id
                .as_deref()
                .ok_or_else(|| "tab_id is required for action `close`".to_owned())?;
            let session = state
                .browser
                .manager()
                .get_session(context.company_id.as_str())
                .await
                .ok_or_else(|| "No active browser session.".to_owned())?;
            session.close_tab(tab_id).await.map_err(|e| e.to_string())?;
            state.browser.note_activity(&context.company_id).await;
            state
                .browser
                .ensure_screencast_synced(&context.company_id)
                .await;
            state
                .browser
                .emit_session_changed(&context.company_id)
                .await;
            log_agent_browser_activity(
                state,
                context,
                "browser.tabs",
                json!({ "action": "close", "tab_id": tab_id }),
            )
            .await;
            Ok(json!({ "closed_tab_id": tab_id }).to_string())
        }
        other => Err(format!(
            "unknown browser_tabs action `{other}`; use list, new, switch, or close"
        )),
    }
}

async fn tool_screenshot(
    state: &AppState,
    context: &RunContext,
    args: BrowserScreenshotArgs,
) -> Result<String, String> {
    if args.task_id.is_some() && args.task_id != context.task_id {
        return Err("A screenshot can only go to this run's task.".into());
    }
    let session = state
        .browser
        .manager()
        .get_session(context.company_id.as_str())
        .await
        .ok_or_else(|| "No active browser session. Call browser_open first.".to_owned())?;
    let tab = session
        .tab_by_id_or_active(args.tab_id.as_deref())
        .await
        .map_err(|e| e.to_string())?;
    let format = args.format.as_deref().unwrap_or("png");
    let captured = session
        .capture_screenshot(&tab.tab_id, format, args.quality, args.full_page)
        .await
        .map_err(|e| e.to_string())?;
    state.browser.note_activity(&context.company_id).await;

    let task_id = args.task_id.or_else(|| context.task_id.clone());
    let Some(task_id) = task_id else {
        return Ok(json!({
            "attached": false,
            "note": "This run has no task to attach the screenshot to.",
            "tab_id": tab.tab_id,
            "url": captured.url,
            "title": captured.title,
            "mime_type": captured.mime_type,
            "bytes": captured.bytes.len(),
            "width": captured.width,
            "height": captured.height,
        })
        .to_string());
    };

    let store = state.store.clone();
    let company_id = context.company_id.clone();
    let agent_id = context.agent_id.clone();
    let run_id = context.run_id.clone();
    let title_override = args.title.clone();
    let caption_override = args.caption.clone();
    let default_title = if !captured.title.trim().is_empty() {
        format!("Screenshot — {}", captured.title.trim())
    } else if !captured.url.trim().is_empty() {
        format!("Screenshot — {}", captured.url.trim())
    } else {
        "Browser screenshot".to_owned()
    };
    let bytes = captured.bytes.clone();
    let tid_for_db = task_id.clone();
    let attachment = tokio::task::spawn_blocking(move || -> Result<zerohead_core::Attachment, String> {
        let db = store.company(&company_id).map_err(|e| e.to_string())?;
        check_task_in_agent_scope(&db, &agent_id, &tid_for_db)?;

        let usage = db
            .run_attachment_usage(&run_id)
            .map_err(|e| e.to_string())?;
        if usage.count >= MAX_ATTACHMENTS_PER_RUN {
            return Err(format!(
                "per-run attachment limit reached (max {MAX_ATTACHMENTS_PER_RUN} attachments per run)"
            ));
        }
        let remaining_bytes = MAX_MEDIA_BYTES_PER_RUN.saturating_sub(usage.media_bytes);
        if remaining_bytes == 0 {
            return Err("per-run 100 MiB media byte limit reached for this run".to_owned());
        }

        let attachments_dir = store.company_attachments_dir(&company_id);
        let stored_file = crate::attachments::ingest_media_bytes(
            AttachmentKind::Image,
            &bytes,
            &default_title,
            &attachments_dir,
            remaining_bytes,
        )?;
        let title =
            crate::attachments::sanitize_title(title_override.as_deref(), &stored_file.default_title);
        let caption = crate::attachments::sanitize_caption(caption_override.as_deref());
        let file_name = stored_file.file_name.clone();
        let new_row = NewCompanyAttachment {
            id: stored_file.id,
            task_id: tid_for_db,
            run_id: Some(run_id),
            comment_id: None,
            agent_id: Some(agent_id),
            kind: AttachmentKind::Image,
            title,
            caption,
            mime_type: Some(stored_file.mime_type),
            file_name: Some(stored_file.file_name),
            bytes: Some(stored_file.bytes),
            sha256: Some(stored_file.sha256),
            url: None,
        };
        let inserted = match db.insert_attachment_within_limits(
            new_row,
            MAX_ATTACHMENTS_PER_RUN,
            MAX_MEDIA_BYTES_PER_RUN,
        ) {
            Ok(row) => row,
            Err(err) => {
                let _ = std::fs::remove_file(attachments_dir.join(file_name));
                return Err(err.to_string());
            }
        };
        Ok(crate::attachments::hydrate_attachment(
            inserted,
            &attachments_dir,
            false,
        ))
    })
    .await
    .map_err(|e| format!("internal error: {e}"))??;

    let result = json!({
        "attached": true,
        "attachment_id": attachment.id,
        "task_id": attachment.task_id,
        "run_id": attachment.run_id,
        "title": attachment.title,
        "mime_type": attachment.mime_type,
        "bytes": attachment.bytes,
        "tab_id": tab.tab_id,
        "url": captured.url,
        "page_title": captured.title,
        "width": captured.width,
        "height": captured.height,
    });
    state.engine.publish(
        &context.company_id,
        Event::AttachmentCreated {
            attachment: Box::new(attachment),
        },
    );
    Ok(result.to_string())
}

async fn tool_request_takeover(
    state: &AppState,
    context: &RunContext,
    args: BrowserRequestTakeoverArgs,
) -> Result<String, String> {
    if args.task_id.is_some() && args.task_id != context.task_id {
        return Err("Request browser takeover only for this run's task.".into());
    }
    let reason = args.reason.trim().to_owned();
    if reason.is_empty() {
        return Err("reason is required for browser_request_takeover".to_owned());
    }
    let title = args
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| "Browser takeover needed".to_owned());

    let task_id = args.task_id.or_else(|| context.task_id.clone());
    let store = state.store.clone();
    let company_id = context.company_id.clone();
    let agent_id = context.agent_id.clone();
    let run_id = context.run_id.clone();
    let reason_for_db = reason.clone();
    let title_for_db = title.clone();
    let tid_for_db = task_id.clone();

    let outcome = tokio::task::spawn_blocking(move || {
        let db = store.company(&company_id).map_err(|e| e.to_string())?;
        if let Some(ref tid) = tid_for_db {
            check_task_in_agent_scope(&db, &agent_id, tid)?;
        }
        let outcome = db
            .flag_for_owner(
                AgentNoticeParams {
                    agent_id: agent_id.clone(),
                    run_id: Some(run_id),
                    kind: AgentFlagKind::ActionNeeded,
                    title: title_for_db,
                    body: reason_for_db.clone(),
                    task_id: tid_for_db.clone(),
                    options: Vec::new(),
                    wait: true,
                },
                now_ms(),
            )
            .map_err(|e| e.to_string())?;
        let _ = db.add_activity(
            &Actor::Agent(agent_id),
            "browser.takeover_requested",
            if tid_for_db.is_some() {
                "task"
            } else {
                "company"
            },
            tid_for_db
                .as_ref()
                .map(|t| t.as_str())
                .unwrap_or_else(|| company_id.as_str()),
            json!({
                "reason": reason_for_db,
                "inbox_item_id": outcome.item.id,
            }),
        );
        Ok::<_, String>(outcome)
    })
    .await
    .map_err(|e| format!("internal error: {e}"))??;

    {
        let mut map = state.browser.companies.lock().await;
        let st = map.entry(context.company_id.clone()).or_default();
        if st.takeover_state != BrowserTakeoverState::Active {
            st.takeover_state = BrowserTakeoverState::Requested;
        }
        st.takeover_reason = Some(reason.clone());
        st.takeover_agent_id = Some(context.agent_id.clone());
        st.takeover_task_id = task_id.clone();
        st.takeover_inbox_item_id = Some(outcome.item.id.clone());
        st.last_activity_at = Some(now_ms());
    }

    state.engine.publish(
        &context.company_id,
        Event::InboxUpdated {
            item: Box::new(outcome.item.clone()),
        },
    );
    if let Some(task) = outcome.blocked_task {
        state
            .engine
            .publish(&context.company_id, Event::TaskUpdated { task });
    }
    state
        .browser
        .emit_session_changed(&context.company_id)
        .await;

    Ok(format!(
        "Human takeover requested (Inbox item {}). Browser interaction is paused until the owner \
         takes over and hands control back. Stop and wait for the owner.",
        outcome.item.id
    ))
}

fn check_task_in_agent_scope(
    db: &CompanyDb,
    agent_id: &AgentId,
    task_id: &TaskId,
) -> Result<(), String> {
    let task = db.get_task(task_id).map_err(|e| e.to_string())?;
    let agents = db.list_agents().map_err(|e| e.to_string())?;
    let subtree = zerohead_engine::tree::subtree(&agents, agent_id);
    let allowed = match (&task.assignee_agent_id, &task.assignee_team_id) {
        (Some(assignee), _) => subtree.contains(assignee),
        (None, Some(team_id)) => {
            if task.asked_agent_id.as_ref() == Some(agent_id) {
                true
            } else {
                let teams = db.teams_below(agent_id).map_err(|e| e.to_string())?;
                teams.iter().any(|t| &t.id == team_id)
            }
        }
        (None, None) => false,
    };
    if allowed {
        Ok(())
    } else {
        Err(format!(
            "task {task_id} is not assigned to you or to an agent or team below you"
        ))
    }
}
