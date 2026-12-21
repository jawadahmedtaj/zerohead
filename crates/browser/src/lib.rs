#![forbid(unsafe_code)]
//! Pure-Rust native managed browser runtime over Chrome DevTools Protocol (CDP) (`plan/49`).
//!
//! Zero bundled Chromium and zero Node.js/Python runtime dependencies. Provides:
//! - Cross-platform Chromium auto-discovery and preflight readiness checks ([`discovery`]).
//! - Defense-in-depth URL scheme, SSRF/DNS/IPv4-mapped IPv6, domain allowlist/blocklist,
//!   per-agent opt-in, approval-policy governance, and untrusted-data framing ([`security`]).
//! - Direct WebSocket CDP client ([`cdp`]).
//! - Token-efficient Accessibility-Tree serializer with deterministic `[e1]`..`[eN]` refs ([`ax`]).
//! - Ring-buffered console, failed-network, and policy-event diagnostics ([`diagnostics`]).
//! - Managed per-company isolated Chromium lifecycle, multi-tab control, redirect interception,
//!   concurrency capping, idle auto-shutdown, and ownership-verified stop ([`runtime`]).

pub mod ax;
pub mod cdp;
pub mod diagnostics;
pub mod discovery;
pub mod input;
pub mod runtime;
pub mod security;

pub use ax::{AxNodeRef, AxSerializeOptions, AxSnapshot, serialize_ax_tree};
pub use cdp::{CdpClient, CdpEvent};
pub use diagnostics::{
    BrowserDiagnosticsExport, ConsoleEntry, DEFAULT_DIAGNOSTICS_CAPACITY, DiagnosticsCollector,
    NetworkFailureEntry, PolicyEventEntry,
};
pub use discovery::{
    detect_browser_binary, inspect_browser_status, install_hint_for_platform, probe_binary_version,
};
pub use input::{
    CapturedScreenshot, MAX_WAIT_MS, MODIFIER_ALT, MODIFIER_CTRL, MODIFIER_META, MODIFIER_SHIFT,
    ParsedKeyChord, ScreencastFrame, image_dimensions, parse_key_chord,
};
pub use runtime::{
    BrowserManager, BrowserSession, LaunchOptions, StopReport, TabInfo, build_chromium_launch_args,
    company_profile_dir, list_company_profiles, list_runtime_processes, remove_company_profile_dir,
    runtime_metadata_dir, stop_managed_browsers, validate_company_id,
};
pub use security::{
    BrowserActionKind, BrowserActionRequest, GovernanceDecision, HostResolver, SystemDnsResolver,
    UNTRUSTED_DATA_BEGIN, UNTRUSTED_DATA_END, ValidatedUrl, check_ip_allowed, domain_matches,
    evaluate_action, frame_untrusted_content, is_localhost_hostname, neutralize_untrusted_text,
    validate_navigation_url, validate_navigation_url_syntax,
};

/// Errors returned by the managed browser runtime and security guardrails.
#[derive(Debug, thiserror::Error)]
pub enum BrowserError {
    #[error("invalid URL `{url}`: {reason}")]
    InvalidUrl { url: String, reason: String },

    #[error("disallowed URL scheme `{scheme}`: only http:// and https:// are permitted")]
    DisallowedScheme { scheme: String },

    #[error("localhost access is disabled by company browser policy (url: `{url}`)")]
    LocalhostDisabled { url: String },

    #[error("SSRF protection blocked address `{ip}` for `{url}` ({reason})")]
    SsrfBlocked {
        url: String,
        ip: String,
        reason: String,
    },

    #[error("domain `{host}` is blocked by company browser policy")]
    DomainBlocked { host: String },

    #[error("domain `{host}` is not in the company browser allowlist")]
    DomainNotAllowed { host: String },

    #[error("DNS resolution failed for `{host}`: {reason}")]
    DnsResolutionFailed { host: String, reason: String },

    #[error("browser binary not found: {hint}")]
    BinaryNotFound { hint: String },

    #[error("configured browser binary `{path}` is invalid: {reason}")]
    InvalidBinary { path: String, reason: String },

    #[error("invalid company id `{company_id}` for browser profile isolation")]
    InvalidCompanyId { company_id: String },

    #[error("concurrent browser page limit reached ({limit})")]
    PageLimitReached { limit: u32 },

    #[error("tab `{tab_id}` not found")]
    TabNotFound { tab_id: String },

    #[error("element ref `{ref_id}` not found in the latest snapshot; call browser_snapshot first")]
    RefNotFound { ref_id: String },

    #[error("invalid browser argument: {0}")]
    InvalidArgument(String),

    #[error("CDP protocol error for `{method}` (code {code}): {message}")]
    CdpProtocol {
        method: String,
        code: i64,
        message: String,
    },

    #[error("CDP command `{method}` timed out")]
    CdpTimeout { method: String },

    #[error("CDP connection closed: {reason}")]
    ConnectionClosed { reason: String },

    #[error("browser launch failed: {0}")]
    LaunchFailed(String),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
}

pub type Result<T> = std::result::Result<T, BrowserError>;
