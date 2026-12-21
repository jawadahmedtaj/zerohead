//! Domain types for the native managed browser (`plan/49`).

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Default maximum concurrent managed browser pages across an install.
pub const DEFAULT_BROWSER_MAX_CONCURRENT_PAGES: u32 = 4;
/// Minimum allowed value for `BrowserConfig.max_concurrent_pages`.
pub const MIN_BROWSER_MAX_CONCURRENT_PAGES: u32 = 1;
/// Maximum allowed value for `BrowserConfig.max_concurrent_pages`.
pub const MAX_BROWSER_MAX_CONCURRENT_PAGES: u32 = 32;

/// Default idle auto-shutdown timeout in seconds (10 minutes).
pub const DEFAULT_BROWSER_IDLE_SHUTDOWN_SECS: u32 = 600;
/// Minimum allowed value for `BrowserConfig.idle_shutdown_secs`.
pub const MIN_BROWSER_IDLE_SHUTDOWN_SECS: u32 = 30;
/// Maximum allowed value for `BrowserConfig.idle_shutdown_secs`.
pub const MAX_BROWSER_IDLE_SHUTDOWN_SECS: u32 = 86_400;

/// Company-level approval policy for agent browser actions (`plan/49`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum BrowserApprovalPolicy {
    /// Never require human approval for browser actions.
    Off,
    /// Require human approval for consequential writes: form submission, file downloads/uploads,
    /// JavaScript evaluation, and cookie/storage mutations.
    #[default]
    ConsequentialWrites,
    /// Require human approval for every mutating or interactive browser action.
    AllWrites,
}

impl BrowserApprovalPolicy {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::ConsequentialWrites => "consequential_writes",
            Self::AllWrites => "all_writes",
        }
    }

    pub fn from_str_name(value: &str) -> Option<Self> {
        match value {
            "off" => Some(Self::Off),
            "consequential_writes" => Some(Self::ConsequentialWrites),
            "all_writes" => Some(Self::AllWrites),
            _ => None,
        }
    }
}

/// Install-level managed browser runtime configuration (`instance.sqlite`, row `id = 1`).
///
/// Mutated locally only, matching `voice_config`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, optional_fields)]
pub struct BrowserConfig {
    /// Optional explicit path to a Chromium-based browser executable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binary_path: Option<String>,
    /// Maximum concurrent pages/tabs open across managed browser sessions (`1..=32`).
    pub max_concurrent_pages: u32,
    /// Shut down idle managed browser processes after this many seconds (`30..=86400`).
    pub idle_shutdown_secs: u32,
    /// Last modification time (Unix ms). `0` when using defaults with no saved row yet.
    pub updated_at: i64,
}

impl Default for BrowserConfig {
    fn default() -> Self {
        Self {
            binary_path: None,
            max_concurrent_pages: DEFAULT_BROWSER_MAX_CONCURRENT_PAGES,
            idle_shutdown_secs: DEFAULT_BROWSER_IDLE_SHUTDOWN_SECS,
            updated_at: 0,
        }
    }
}

/// Company-level browser security and governance policy (`company.sqlite`, row `id = 1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BrowserPolicy {
    /// Permit `localhost`, `*.localhost`, `127.0.0.1`, `::1`, and `::ffff:127.0.0.1` for local
    /// development previews while still blocking private LAN and cloud metadata IPs.
    pub allow_localhost: bool,
    /// When non-empty, restricts browser access exclusively to listed domains (exact or
    /// `*.example.com` / `.example.com`).
    pub allowed_domains: Vec<String>,
    /// Always blocks matching domains; takes precedence over `allowed_domains`.
    pub blocked_domains: Vec<String>,
    /// Approval tier for agent browser write actions.
    pub approval_policy: BrowserApprovalPolicy,
    /// Last modification time (Unix ms). `0` when using defaults with no saved row yet.
    pub updated_at: i64,
}

impl Default for BrowserPolicy {
    fn default() -> Self {
        Self {
            allow_localhost: false,
            allowed_domains: Vec::new(),
            blocked_domains: Vec::new(),
            approval_policy: BrowserApprovalPolicy::ConsequentialWrites,
            updated_at: 0,
        }
    }
}

/// Recognized Chromium-based browser brand.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum BrowserKind {
    Chrome,
    Chromium,
    Edge,
    Brave,
    #[default]
    Unknown,
}

impl BrowserKind {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Chrome => "Google Chrome",
            Self::Chromium => "Chromium",
            Self::Edge => "Microsoft Edge",
            Self::Brave => "Brave",
            Self::Unknown => "Chromium-compatible browser",
        }
    }
}

/// Where the browser executable was discovered.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum BrowserDiscoverySource {
    Configured,
    Path,
    KnownLocation,
    #[default]
    None,
}

impl BrowserDiscoverySource {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Configured => "configured",
            Self::Path => "PATH",
            Self::KnownLocation => "known location",
            Self::None => "not found",
        }
    }
}

/// Outcome of the browser preflight check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum BrowserCheckStatus {
    Ok,
    Missing,
    Error,
}

/// Metadata about a discovered or configured Chromium executable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, optional_fields)]
pub struct BrowserBinaryInfo {
    pub path: String,
    pub kind: BrowserKind,
    pub source: BrowserDiscoverySource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    pub executable: bool,
}

/// An isolated per-company browser profile directory under `<data dir>/companies/<id>/browser`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BrowserProfileInfo {
    pub company_id: String,
    pub profile_dir: String,
}

/// Runtime metadata for a Zerohead-managed Chromium process.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, optional_fields)]
pub struct BrowserRuntimeProcessInfo {
    pub company_id: String,
    pub pid: u32,
    pub started_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process_started_at: Option<String>,
    pub profile_dir: String,
    pub debug_port: u16,
    pub binary_path: String,
    pub running: bool,
}

/// Structured preflight and runtime readiness snapshot for the managed browser.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, optional_fields)]
pub struct BrowserStatus {
    pub status: BrowserCheckStatus,
    pub ready: bool,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binary: Option<BrowserBinaryInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub install_hint: Option<String>,
    #[serde(default)]
    pub warnings: Vec<String>,
    pub config: BrowserConfig,
    #[serde(default)]
    pub profiles: Vec<BrowserProfileInfo>,
    #[serde(default)]
    pub active_sessions: Vec<BrowserRuntimeProcessInfo>,
}
