//! Explicit launch policies, summary stream guards, and prompt-size checks for restricted runs.
//!
//! `RunPolicy::Normal` is the default agent run. `RunPolicy::AnswerOnly` reproduces Standalone
//! Chat's locked-down launch flags without keying off a synthetic `agent_id`.
//!
//! `RunPolicy::Summary` enforces a stricter model boundary: the model cannot act or reach
//! anything outside the text given to it—no tool that runs commands, writes or reads the user's
//! files, searches the web, or calls an outside server; no zerohead tools or agent CLI session;
//! no resumed session; and a fresh empty working folder. A user's own hooks or an organization's
//! managed policy settings are not model tools (normal runs have them too), so they are not a
//! reason to refuse. Adapters that cannot enforce a tool-free model boundary (`cursor`,
//! `antigravity`, `http`, `process`) fail closed with [`RunnerError::PolicyUnsupported`] before
//! anything is started. Every supported summary adapter also runs under [`SummaryStreamGuard`],
//! which cancels and fails the run immediately on the first tool, command, file change, web
//! search, or server-tool event so a summary that used a tool is never accepted.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use tokio::process::Command;
use zerohead_core::AdapterKind;

use crate::process::StreamParser;
use crate::{RunEvent, RunSpec, RunnerError};

/// Environment/tool restrictions that [`RunPolicy::AnswerOnly`] enforces on adapters
/// (matching Standalone Chat's existing locked-down settings).
pub const CLAUDE_ANSWER_ONLY_DISALLOWED_TOOLS: &str =
    "Bash,Edit,Write,NotebookEdit,MultiEdit,Read,Glob,Grep";
pub const PI_ANSWER_ONLY_EXCLUDED_TOOLS: &str = "bash,read,write,edit";

/// Launch policy for one run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RunPolicy {
    /// Standard autonomous agent run.
    #[default]
    Normal,
    /// Standalone Chat / Answer-only lock: matches the existing chat restrictions while allowing
    /// the adapter's configured read-only memory endpoint (if any) and conversation resume.
    AnswerOnly,
    /// A bot conversation can also read the files on the admitted messages.
    BotAnswerOnly,
    /// Tool-free summary run: the model cannot run commands, read or write user files, search the
    /// web, or call any server; no resumed session; fresh empty working folder; stream guard kills
    /// and fails the run if any tool event appears. Fails closed with
    /// [`RunnerError::PolicyUnsupported`] on adapters or versions that cannot enforce this.
    Summary,
}

impl RunPolicy {
    pub(crate) fn answer_only(self) -> bool {
        matches!(self, Self::AnswerOnly | Self::BotAnswerOnly)
    }

    pub(crate) fn chat_tools(self) -> impl Iterator<Item = &'static str> {
        crate::CHAT_MEMORY_TOOLS
            .into_iter()
            .chain((self == Self::BotAnswerOnly).then_some("message_file"))
    }
}

impl fmt::Display for RunPolicy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Normal => "normal",
            Self::AnswerOnly => "answer-only",
            Self::BotAnswerOnly => "bot-answer-only",
            Self::Summary => "summary",
        })
    }
}

/// Safe UTF-8 byte ceiling for the prompt + system-prompt text on adapters that pass the prompt
/// as a command-line argument (`opencode`, `pi`).
pub const CLI_ARG_PROMPT_LIMIT_BYTES: usize = 20_000;

/// Conservative Windows `CreateProcessW` command-line ceiling (the OS limit is 32,767 UTF-16
/// code units including the terminating NUL; leave headroom for quoting and `.cmd` shims).
pub const WINDOWS_COMMAND_LINE_LIMIT_BYTES: usize = 30_000;

/// Platform used when measuring whether a prompt and command line fit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptPlatform {
    Unix,
    Windows,
}

impl PromptPlatform {
    pub const fn current() -> Self {
        if cfg!(windows) {
            Self::Windows
        } else {
            Self::Unix
        }
    }
}

/// Result of checking whether a prompt fits an adapter's launch limits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptSizeCheck {
    pub fits: bool,
    pub prompt_bytes: usize,
    pub prompt_limit_bytes: Option<usize>,
    pub command_line_bytes: usize,
    pub command_line_limit_bytes: Option<usize>,
    pub reason: Option<String>,
}

/// Exact wrapper overhead `crate::codex::prompt_text` adds when `system_append` is present.
const SYSTEM_APPEND_WRAPPER_BYTES: usize =
    "# Additional instructions\n\n".len() + "\n\n# Task\n\n".len();

/// Extra fixed argv overhead for `pi` when `--append-system-prompt` is set.
const PI_SYSTEM_APPEND_FLAG_BYTES: usize = "--append-system-prompt".len() + 4;

/// Plain-English name for an adapter in user-facing refusal messages.
pub fn adapter_label(adapter: AdapterKind) -> &'static str {
    match adapter {
        AdapterKind::ClaudeCode => "Claude Code",
        AdapterKind::Codex => "Codex",
        AdapterKind::Opencode => "OpenCode",
        AdapterKind::Cursor => "Cursor",
        AdapterKind::Pi => "Pi",
        AdapterKind::Antigravity => "Antigravity",
        AdapterKind::Http => "This web service",
        AdapterKind::Process => "This custom program",
    }
}

/// Whether `adapter` can satisfy `policy` without falling back to a weaker policy.
///
/// For `Summary`:
/// - Supported: `claude_code`, `codex`, `opencode`, `pi` (1.x, `>= 1.7.0`).
/// - Unsupported: `cursor`, `antigravity`, `http`, `process` (cannot turn off all tools without
///   falling back to a weaker boundary).
pub fn policy_support(adapter: AdapterKind, policy: RunPolicy) -> Result<(), RunnerError> {
    match policy {
        RunPolicy::Normal => Ok(()),
        RunPolicy::AnswerOnly => match adapter {
            AdapterKind::ClaudeCode
            | AdapterKind::Codex
            | AdapterKind::Opencode
            | AdapterKind::Cursor
            | AdapterKind::Pi
            | AdapterKind::Antigravity => Ok(()),
            AdapterKind::Http | AdapterKind::Process => Err(RunnerError::PolicyUnsupported {
                adapter,
                policy,
                reason: unsupported_reason(adapter, policy),
            }),
        },
        RunPolicy::BotAnswerOnly | RunPolicy::Summary => match adapter {
            AdapterKind::ClaudeCode
            | AdapterKind::Codex
            | AdapterKind::Opencode
            | AdapterKind::Pi => Ok(()),
            AdapterKind::Cursor
            | AdapterKind::Antigravity
            | AdapterKind::Http
            | AdapterKind::Process => Err(RunnerError::PolicyUnsupported {
                adapter,
                policy,
                reason: unsupported_reason(adapter, policy),
            }),
        },
    }
}

/// Plain-English refusal message suitable for non-developer users (no flags, no "MCP", no "config").
pub(crate) fn summary_unsupported_message(adapter: AdapterKind) -> String {
    format!(
        "{} can't write a summary without using its tools. Write it yourself or start without one.",
        adapter_label(adapter)
    )
}

/// Plain-English refusal when an installed version of a normally supported tool is too old.
pub(crate) fn summary_version_unsupported_message(adapter: AdapterKind) -> String {
    format!(
        "This version of {} can't write a summary without using its tools. Update it, write the summary yourself, or start without one.",
        adapter_label(adapter)
    )
}

fn unsupported_reason(adapter: AdapterKind, policy: RunPolicy) -> String {
    match (adapter, policy) {
        (AdapterKind::Http, RunPolicy::AnswerOnly) => {
            "This web service controls its own actions and can't run in answer-only mode.".into()
        }
        (AdapterKind::Process, RunPolicy::AnswerOnly) => {
            "This custom program controls its own actions and can't run in answer-only mode.".into()
        }
        (_, RunPolicy::BotAnswerOnly) => format!(
            "Choose Claude Code, Codex, OpenCode or Pi for Answer only. {} cannot keep other tools off.",
            adapter_label(adapter)
        ),
        (_, RunPolicy::Summary) => summary_unsupported_message(adapter),
        _ => format!("{} can't run in this mode.", adapter_label(adapter)),
    }
}

/// Validates that a `Summary` run's inputs honor the strict summary invariants before anything
/// is created or started.
pub(crate) fn validate_summary_spec(
    spec: &RunSpec,
    env: Option<&crate::env::RunEnvironment>,
) -> Result<(), RunnerError> {
    policy_support(spec.adapter, RunPolicy::Summary)?;
    if env.is_some() {
        return Err(RunnerError::PolicyUnsupported {
            adapter: spec.adapter,
            policy: RunPolicy::Summary,
            reason: summary_unsupported_message(spec.adapter),
        });
    }
    if spec.mcp.is_some() {
        return Err(RunnerError::Refused(
            "A summary can't run with tools attached.".into(),
        ));
    }
    if spec.resume_session.is_some() {
        return Err(RunnerError::Refused(
            "A summary starts fresh and can't continue an earlier conversation.".into(),
        ));
    }
    Ok(())
}

/// Creates a private empty working folder for a `Summary` run, removed when dropped.
pub(crate) fn create_empty_summary_workdir(
    prefix: &str,
) -> Result<crate::mcp_file::PrivateFile, RunnerError> {
    // Store a sibling empty `work/` subdirectory inside a private temporary folder so `PrivateFile`
    // owns cleanup on every exit path and `work/` itself contains zero entries.
    let marker = crate::mcp_file::write_named(prefix, None, ".zerohead-summary", "", "").map_err(
        |error| {
            RunnerError::InvalidConfig(format!(
                "could not create an empty working folder for the summary run: {error}"
            ))
        },
    )?;
    let work = marker.dir().join("work");
    std::fs::create_dir(&work).map_err(|error| {
        RunnerError::InvalidConfig(format!(
            "could not create an empty working folder for the summary run: {error}"
        ))
    })?;
    Ok(marker)
}

/// Creates an empty `work/` subdirectory inside an already-allocated private per-run directory.
pub(crate) fn ensure_empty_summary_workdir(base_dir: &Path) -> Result<PathBuf, RunnerError> {
    let work = base_dir.join("work");
    std::fs::create_dir(&work).map_err(|error| {
        RunnerError::InvalidConfig(format!(
            "could not create an empty working folder for the summary run: {error}"
        ))
    })?;
    Ok(work)
}

/// Checks whether a Pi version string is supported for `RunPolicy::Summary`:
/// accepts `1.7.0` or newer within major version `1` (e.g. `1.7.0`, `1.7.1`, `1.12.0`,
/// `1.8.0-beta.1` -> only stable `1.minor.patch` with `minor > 7 || (minor == 7 && patch >= 0)`).
/// Leaves `operator::valid_version` (exact `1.7.0`) untouched.
pub fn pi_summary_version_supported(version: &str) -> bool {
    let trimmed = version.trim();
    // Accept either bare `1.7.0` or `pi 1.7.0` / `v1.7.0`.
    let token = trimmed
        .strip_prefix("pi ")
        .unwrap_or(trimmed)
        .trim_start_matches('v');
    let core = token.split(['-', '+']).next().unwrap_or("");
    let mut parts = core.split('.');
    let (Some(major), Some(minor), Some(patch), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    let (Ok(major), Ok(minor), Ok(patch)) = (
        major.parse::<u64>(),
        minor.parse::<u64>(),
        patch.parse::<u64>(),
    ) else {
        return false;
    };
    let _ = patch;
    major == 1 && minor >= 7
}

/// Checks whether the Pi executable reports a supported version (`1.7.0+` within major version 1)
/// before a `Summary` run starts.
///
/// The probe runs with a cleared, isolated environment and private temporary directory so no
/// owner settings or credentials are exposed while checking `--version`.
pub(crate) async fn verify_pi_summary_version(program: &str) -> Result<PathBuf, RunnerError> {
    let resolved = which::which(program).map_err(|_| RunnerError::MissingCommand {
        command: program.to_owned(),
        hint: "Install Pi so `pi` is on PATH, or set `command` in the adapter config to \
               the full path of the executable"
            .to_owned(),
    })?;
    if !crate::operator::supported_path(&resolved) {
        return Err(RunnerError::PolicyUnsupported {
            adapter: AdapterKind::Pi,
            policy: RunPolicy::Summary,
            reason: summary_unsupported_message(AdapterKind::Pi),
        });
    }
    let dir = crate::mcp_file::write_named("zerohead-pi-check-", None, "settings", ".json", "{}")
        .map_err(|_| RunnerError::PolicyUnsupported {
        adapter: AdapterKind::Pi,
        policy: RunPolicy::Summary,
        reason: summary_unsupported_message(AdapterKind::Pi),
    })?;
    let mut cmd = Command::new(&resolved);
    cmd.env_clear()
        .current_dir(dir.dir())
        .arg("--version")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    for name in SUMMARY_ISOLATED_PATH_ENVS {
        cmd.env(name, dir.dir());
    }
    if let Some(parent) = resolved.parent() {
        cmd.env("PATH", parent);
    }
    if cfg!(windows)
        && let Some(root) = std::env::var_os("SystemRoot")
    {
        cmd.env("SystemRoot", root);
    }
    let output = tokio::time::timeout(std::time::Duration::from_secs(4), cmd.output())
        .await
        .map_err(|_| RunnerError::PolicyUnsupported {
            adapter: AdapterKind::Pi,
            policy: RunPolicy::Summary,
            reason: summary_version_unsupported_message(AdapterKind::Pi),
        })?
        .map_err(|_| RunnerError::PolicyUnsupported {
            adapter: AdapterKind::Pi,
            policy: RunPolicy::Summary,
            reason: summary_version_unsupported_message(AdapterKind::Pi),
        })?;
    let version = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if !output.status.success() || !pi_summary_version_supported(&version) {
        return Err(RunnerError::PolicyUnsupported {
            adapter: AdapterKind::Pi,
            policy: RunPolicy::Summary,
            reason: summary_version_unsupported_message(AdapterKind::Pi),
        });
    }
    Ok(resolved)
}

/// Builds the isolated `Command` for a Pi `Summary` run: starts from a cleared environment,
/// forwards only proxy/TLS settings + `config.env` + `spec.env`, pins every path variable to
/// `agent_dir`, and strips MCP/session variables so owner config can never leak in.
pub(crate) fn build_pi_summary_command(
    resolved_program: &Path,
    work_dir: &Path,
    agent_dir: &Path,
    args: &[String],
    config_env: &BTreeMap<String, String>,
    spec_env: &[(String, String)],
) -> Command {
    let mut command = Command::new(resolved_program);
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command.env_clear().current_dir(work_dir).args(args);
    for proxy_var in [
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "ALL_PROXY",
        "http_proxy",
        "https_proxy",
        "all_proxy",
        "NO_PROXY",
        "no_proxy",
        "SSL_CERT_FILE",
        "SSL_CERT_DIR",
    ] {
        if let Some(value) = std::env::var_os(proxy_var) {
            command.env(proxy_var, value);
        }
    }
    if let Some(parent) = resolved_program.parent() {
        command.env("PATH", parent);
    }
    if cfg!(windows)
        && let Some(root) = std::env::var_os("SystemRoot")
    {
        command.env("SystemRoot", root);
    }
    command
        .envs(config_env)
        .envs(spec_env.iter().map(|(name, value)| (name, value)));
    for name in SUMMARY_ISOLATED_PATH_ENVS {
        command.env(name, agent_dir);
    }
    strip_zerohead_tool_envs(&mut command);
    command
}

/// Removes zerohead's MCP and agent-CLI environment variables from a summary child command so
/// nothing inherited or placed in `config.env`/`spec.env` can hand tools back to the model.
pub(crate) fn strip_zerohead_tool_envs(command: &mut Command) {
    command
        .env_remove("ZEROHEAD_MCP_TOKEN")
        .env_remove("ZEROHEAD_MCP_URL")
        .env_remove("ZEROHEAD_MCP_TOKEN_FILE")
        .env_remove(crate::agent_session::SESSION_VAR)
        .env_remove(crate::agent_session::BIN_VAR);
}

/// Checks whether a prompt fits for a concrete [`RunSpec`] when its adapter passes the prompt as
/// a command-line argument (OpenCode, Pi), or on Windows where the entire command line is bounded.
pub(crate) fn ensure_command_line_fits(
    spec: &RunSpec,
    program: &str,
    args: &[String],
) -> Result<(), RunnerError> {
    let check = check_spec_prompt_size(spec, PromptPlatform::current(), program, args);
    if !check.fits {
        return Err(RunnerError::InvalidPrompt(check.reason.unwrap_or_else(
            || "prompt is too long for this adapter".to_owned(),
        )));
    }
    Ok(())
}

/// Settings written to `settings.json` inside an isolated Pi `Summary` agent directory.
pub(crate) fn pi_summary_settings() -> Value {
    json!({
        "retry": {"enabled": false, "maxRetries": 0, "provider": {"maxRetries": 0}},
        "defaultTools": [],
        "compaction": {"enabled": false},
        "packages": []
    })
}

/// Pi 1.7.0+ flags that guarantee a strictly tool-free, isolated summary run.
/// Every flag is verified against `tests/fixtures/pi/help/help.txt`.
pub(crate) const PI_SUMMARY_FLAGS: &[&str] = &[
    "--mode",
    "json",
    "--print",
    "--offline",
    "--no-session",
    "--no-approve",
    "--no-tools",
    "--no-builtin-tools",
    "--no-extensions",
    "--no-mcp",
    "--no-skills",
    "--no-prompt-templates",
    "--no-themes",
    "--no-context-files",
];

/// Claude Code flags that guarantee a tool-free summary run while keeping sign-in working.
/// Every flag is verified against `tests/fixtures/claude/help/print-help.txt`.
pub(crate) const CLAUDE_SUMMARY_FLAGS: &[&str] = &[
    "-p",
    "--output-format",
    "stream-json",
    "--verbose",
    "--safe-mode",
    "--tools",
    "",
    "--strict-mcp-config",
    "--permission-mode",
    "dontAsk",
    "--permission-prompts",
    "none",
    "--no-session-persistence",
    "--disable-slash-commands",
];

/// Codex flags and `-c` overrides that guarantee a tool-free summary run.
/// CLI flags are verified against `tests/fixtures/codex/help/exec-help.txt`; `features.shell_tool`
/// and `web_search="disabled"` come from the official Codex config reference (see `ADAPTER-NOTES.md`).
pub(crate) const CODEX_SUMMARY_OVERRIDES: &[(&str, &str)] = &[
    ("-c", "features.shell_tool=false"),
    ("-c", "web_search=\"disabled\""),
];

/// Environment variables redirected to the private per-run directory for a Pi `Summary` run so
/// user home, XDG, cache, temp, and Pi config paths never leak into the child process.
pub(crate) const SUMMARY_ISOLATED_PATH_ENVS: &[&str] = &[
    "HOME",
    "USERPROFILE",
    "XDG_CONFIG_HOME",
    "XDG_CACHE_HOME",
    "XDG_DATA_HOME",
    "APPDATA",
    "LOCALAPPDATA",
    "TMPDIR",
    "TMP",
    "TEMP",
    "PI_CODING_AGENT_DIR",
    "PI_CODING_AGENT_SESSION_DIR",
];

/// Returns true when a CLI failure message indicates an older tool version that rejected one of
/// the summary-isolation flags or options. Never triggers a retry with fewer flags.
pub(crate) fn looks_like_unknown_flag_error(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    lower.contains("unknown option")
        || lower.contains("unknown flag")
        || lower.contains("unexpected argument")
        || lower.contains("unrecognized option")
        || lower.contains("unrecognized flag")
        || lower.contains("flag provided but not defined")
        || lower.contains("unknown configuration")
        || lower.contains("unknown config")
}

/// Inspects a raw JSON stream line for tool, command, file-change, web-search, or MCP activity
/// that must never occur in a `Summary` run—even if a parser variant would otherwise ignore it.
fn raw_line_has_forbidden_activity(adapter: AdapterKind, line: &str) -> bool {
    let Ok(v) = serde_json::from_str::<Value>(line) else {
        return false;
    };
    match adapter {
        AdapterKind::ClaudeCode => {
            if v["type"] == "assistant"
                && let Some(blocks) = v["message"]["content"].as_array()
                && blocks.iter().any(|b| {
                    matches!(
                        b["type"].as_str(),
                        Some(
                            "tool_use"
                                | "server_tool_use"
                                | "mcp_tool_use"
                                | "web_search_tool_result"
                        )
                    )
                })
            {
                return true;
            }
            if v["type"] == "user"
                && let Some(blocks) = v["message"]["content"].as_array()
                && blocks.iter().any(|b| {
                    matches!(
                        b["type"].as_str(),
                        Some("tool_result" | "mcp_tool_result" | "web_search_tool_result")
                    )
                })
            {
                return true;
            }
            if v["type"] == "result" {
                let server_tools = &v["usage"]["server_tool_use"];
                if server_tools["web_search_requests"].as_u64().unwrap_or(0) > 0
                    || server_tools["web_fetch_requests"].as_u64().unwrap_or(0) > 0
                {
                    return true;
                }
            }
            false
        }
        AdapterKind::Codex => {
            if matches!(
                v["type"].as_str(),
                Some("item.started" | "item.updated" | "item.completed")
            ) && let Some(kind) = v["item"]["type"].as_str()
                // An `error` item is a warning Codex goes on after, such as a retired setting.
                && !matches!(kind, "agent_message" | "reasoning" | "error" | "")
            {
                return true;
            }
            false
        }
        AdapterKind::Opencode => matches!(
            v["type"].as_str(),
            Some("tool_use" | "tool_call" | "tool_result" | "web_search" | "mcp_tool_call")
        ),
        AdapterKind::Pi => {
            if matches!(
                v["type"].as_str(),
                Some("tool_execution_start" | "tool_execution_update" | "tool_execution_end")
            ) {
                return true;
            }
            if v["type"] == "message_update"
                && matches!(
                    v["assistantMessageEvent"]["type"].as_str(),
                    Some("toolcall_start" | "toolcall_delta" | "toolcall_end")
                )
            {
                return true;
            }
            if v["type"] == "message_end"
                && v["message"]["role"] == "assistant"
                && let Some(blocks) = v["message"]["content"].as_array()
                && blocks.iter().any(|b| b["type"] == "toolCall")
            {
                return true;
            }
            false
        }
        _ => false,
    }
}

/// Stream wrapper for every `RunPolicy::Summary` run.
///
/// - Cancels and fails the run immediately on the first tool, command, file change, web search,
///   or MCP event (either parsed into `RunEvent::ToolCall`/`ToolResult` or detected on the raw
///   JSON line).
/// - Suppresses `RunEvent::Session` and `RunEvent::HarnessMeta` so summary runs never persist
///   resumable sessions or side-channel metadata.
/// - For Claude Code (`require_claude_empty_init`), verifies the `system`/`init` event reports
///   empty `tools: []` and `mcp_servers: []`, aborting immediately if either is non-empty or
///   missing, and refusing a zero exit when no `init` event was ever observed.
/// - Turns unknown-flag exits from older CLI versions into plain-English "not supported" words.
#[derive(Debug)]
pub(crate) struct SummaryStreamGuard<P> {
    adapter: AdapterKind,
    require_claude_empty_init: bool,
    saw_claude_init: bool,
    abort_reason: Option<String>,
    inner: P,
}

impl<P: Default> Default for SummaryStreamGuard<P> {
    fn default() -> Self {
        Self {
            adapter: AdapterKind::Pi,
            require_claude_empty_init: false,
            saw_claude_init: false,
            abort_reason: None,
            inner: P::default(),
        }
    }
}

impl<P> SummaryStreamGuard<P> {
    pub(crate) fn new(adapter: AdapterKind, inner: P) -> Self {
        Self {
            adapter,
            require_claude_empty_init: adapter == AdapterKind::ClaudeCode,
            saw_claude_init: false,
            abort_reason: None,
            inner,
        }
    }

    fn inspect_claude_init(&mut self, line: &str) {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            return;
        };
        if v["type"] != "system" || v["subtype"] != "init" {
            return;
        }
        self.saw_claude_init = true;
        let tools_empty = v["tools"].as_array().is_some_and(Vec::is_empty);
        let mcp_empty = v["mcp_servers"].as_array().is_some_and(Vec::is_empty);
        if !tools_empty || !mcp_empty {
            self.abort_reason = Some(summary_unsupported_message(self.adapter));
        }
    }
}

impl<P: StreamParser> StreamParser for SummaryStreamGuard<P> {
    fn on_line(&mut self, line: &str) -> Vec<RunEvent> {
        if self.abort_reason.is_some() {
            return Vec::new();
        }
        if self.require_claude_empty_init {
            self.inspect_claude_init(line);
            if self.abort_reason.is_some() {
                return Vec::new();
            }
        }
        if raw_line_has_forbidden_activity(self.adapter, line) {
            self.abort_reason = Some(summary_unsupported_message(self.adapter));
            return Vec::new();
        }
        let mut events = self.inner.on_line(line);
        if events
            .iter()
            .any(|ev| matches!(ev, RunEvent::ToolCall { .. } | RunEvent::ToolResult { .. }))
        {
            self.abort_reason = Some(summary_unsupported_message(self.adapter));
            return Vec::new();
        }
        events.retain(|ev| !matches!(ev, RunEvent::Session { .. } | RunEvent::HarnessMeta { .. }));
        events
    }

    fn result_text(&self) -> Option<String> {
        if self.abort_reason.is_some() {
            return None;
        }
        if self.require_claude_empty_init && !self.saw_claude_init {
            return None;
        }
        self.inner.result_text()
    }

    fn failure_message(&self) -> Option<String> {
        if let Some(reason) = &self.abort_reason {
            return Some(reason.clone());
        }
        self.inner.failure_message()
    }

    fn zero_exit_succeeds(&self) -> bool {
        if self.abort_reason.is_some() {
            return false;
        }
        if self.require_claude_empty_init && !self.saw_claude_init {
            return false;
        }
        self.inner.zero_exit_succeeds()
    }

    fn explain(&self, message: String) -> String {
        if let Some(reason) = &self.abort_reason {
            return reason.clone();
        }
        if looks_like_unknown_flag_error(&message) {
            return summary_version_unsupported_message(self.adapter);
        }
        if self.require_claude_empty_init && !self.saw_claude_init {
            return summary_unsupported_message(self.adapter);
        }
        self.inner.explain(message)
    }

    fn abort_reason(&self) -> Option<String> {
        self.abort_reason.clone()
    }
}

/// Checks whether a prompt (plus optional `system_append` and serialized command line) fits for
/// `adapter` on `platform`.
///
/// - OpenCode and Pi pass the prompt as a command-line argument (and Pi passes `system_append` as
///   `--append-system-prompt`), so their prompt payload is capped at [`CLI_ARG_PROMPT_LIMIT_BYTES`]
///   (20,000 UTF-8 bytes) on every platform.
/// - On Windows, the whole serialized command line (program + all arguments, with Windows quoting
///   and spacing) is also checked against [`WINDOWS_COMMAND_LINE_LIMIT_BYTES`], covering adapters
///   that pass `system_append` on the command line (such as Claude Code `--append-system-prompt`)
///   or long flag values as well as positional prompts.
pub fn check_prompt_size(
    adapter: AdapterKind,
    platform: PromptPlatform,
    prompt: &str,
    system_append: Option<&str>,
    serialized_command_line: Option<&[String]>,
) -> PromptSizeCheck {
    let prompt_bytes = prompt_payload_bytes(adapter, prompt, system_append);
    let prompt_limit_bytes = match adapter {
        AdapterKind::Opencode | AdapterKind::Pi => Some(CLI_ARG_PROMPT_LIMIT_BYTES),
        _ => None,
    };

    let command_line_bytes = match serialized_command_line {
        Some(argv) => serialized_command_line_bytes(argv, platform),
        None => estimated_command_line_bytes(adapter, prompt, system_append, platform),
    };
    let command_line_limit_bytes = match platform {
        PromptPlatform::Windows => Some(WINDOWS_COMMAND_LINE_LIMIT_BYTES),
        PromptPlatform::Unix => None,
    };

    if let Some(limit) = prompt_limit_bytes
        && prompt_bytes > limit
    {
        return PromptSizeCheck {
            fits: false,
            prompt_bytes,
            prompt_limit_bytes,
            command_line_bytes,
            command_line_limit_bytes,
            reason: Some(format!(
                "Prompt is too long for {} ({prompt_bytes} UTF-8 bytes; maximum {limit} bytes).",
                zerohead_core::enum_str(&adapter)
            )),
        };
    }

    if let Some(limit) = command_line_limit_bytes
        && command_line_bytes > limit
    {
        return PromptSizeCheck {
            fits: false,
            prompt_bytes,
            prompt_limit_bytes,
            command_line_bytes,
            command_line_limit_bytes,
            reason: Some(format!(
                "Command line is too long for {} on Windows ({command_line_bytes} bytes; maximum {limit} bytes).",
                zerohead_core::enum_str(&adapter)
            )),
        };
    }

    PromptSizeCheck {
        fits: true,
        prompt_bytes,
        prompt_limit_bytes,
        command_line_bytes,
        command_line_limit_bytes,
        reason: None,
    }
}

/// Convenience wrapper for [`check_prompt_size`] on the current platform using a concrete
/// [`RunSpec`] and its resolved command line (program + args).
pub fn check_spec_prompt_size(
    spec: &RunSpec,
    platform: PromptPlatform,
    program: &str,
    args: &[String],
) -> PromptSizeCheck {
    let mut argv = Vec::with_capacity(args.len() + 1);
    argv.push(program.to_owned());
    argv.extend(args.iter().cloned());
    check_prompt_size(
        spec.adapter,
        platform,
        &spec.prompt,
        spec.system_append.as_deref(),
        Some(&argv),
    )
}

/// Exact UTF-8 byte count of the prompt payload that goes on the command line for `adapter`
/// (or the prompt text itself for stdin-based adapters).
pub fn prompt_payload_bytes(
    adapter: AdapterKind,
    prompt: &str,
    system_append: Option<&str>,
) -> usize {
    match adapter {
        AdapterKind::Opencode => match system_append {
            Some(extra) => extra.len() + SYSTEM_APPEND_WRAPPER_BYTES + prompt.len(),
            None => prompt.len(),
        },
        AdapterKind::Pi => match system_append {
            Some(extra) => extra.len() + PI_SYSTEM_APPEND_FLAG_BYTES + prompt.len(),
            None => prompt.len(),
        },
        _ => prompt.len(),
    }
}

/// Measures the serialized command line in bytes (UTF-8 on Unix; UTF-16 code-unit length in
/// characters/bytes-equivalent on Windows, using the larger of UTF-8 bytes and Windows
/// `CommandLineToArgvW` quoted UTF-16 units so callers never underestimate non-ASCII or quotes).
pub fn serialized_command_line_bytes(argv: &[String], platform: PromptPlatform) -> usize {
    if argv.is_empty() {
        return 0;
    }
    match platform {
        PromptPlatform::Unix => argv.iter().map(|arg| arg.len() + 1).sum(),
        PromptPlatform::Windows => {
            let mut utf8_bytes = 0usize;
            let mut utf16_units = 0usize;
            for (index, arg) in argv.iter().enumerate() {
                if index > 0 {
                    utf8_bytes += 1;
                    utf16_units += 1;
                }
                let quoted = windows_quote_arg(arg);
                utf8_bytes += quoted.len();
                utf16_units += quoted.encode_utf16().count();
            }
            utf8_bytes.max(utf16_units) + 1
        }
    }
}

fn estimated_command_line_bytes(
    adapter: AdapterKind,
    prompt: &str,
    system_append: Option<&str>,
    platform: PromptPlatform,
) -> usize {
    let mut argv = Vec::new();
    match adapter {
        AdapterKind::Opencode => {
            argv.extend([
                "opencode".to_owned(),
                "run".to_owned(),
                "--standalone".to_owned(),
                "--format".to_owned(),
                "json".to_owned(),
            ]);
            let combined = match system_append {
                Some(extra) => {
                    format!("# Additional instructions\n\n{extra}\n\n# Task\n\n{prompt}")
                }
                None => prompt.to_owned(),
            };
            argv.push(combined);
        }
        AdapterKind::Pi => {
            argv.extend(["pi".to_owned(), "--mode".to_owned(), "json".to_owned()]);
            if let Some(extra) = system_append {
                argv.extend(["--append-system-prompt".to_owned(), extra.to_owned()]);
            }
            argv.push("--".to_owned());
            argv.push(prompt.to_owned());
        }
        AdapterKind::ClaudeCode => {
            argv.extend([
                "claude".to_owned(),
                "-p".to_owned(),
                "--output-format".to_owned(),
                "stream-json".to_owned(),
                "--verbose".to_owned(),
                "--permission-mode".to_owned(),
                "bypassPermissions".to_owned(),
            ]);
            if let Some(extra) = system_append {
                argv.extend(["--append-system-prompt".to_owned(), extra.to_owned()]);
            }
        }
        AdapterKind::Codex => {
            argv.extend([
                "codex".to_owned(),
                "exec".to_owned(),
                "--json".to_owned(),
                "--color".to_owned(),
                "never".to_owned(),
                "--skip-git-repo-check".to_owned(),
                "-".to_owned(),
            ]);
        }
        AdapterKind::Cursor => {
            argv.extend([
                "cursor-agent".to_owned(),
                "-p".to_owned(),
                "--output-format".to_owned(),
                "stream-json".to_owned(),
            ]);
        }
        AdapterKind::Antigravity => {
            argv.extend([
                "agy".to_owned(),
                "--input-format".to_owned(),
                "stream-json".to_owned(),
                "--output-format".to_owned(),
                "stream-json".to_owned(),
            ]);
        }
        AdapterKind::Http | AdapterKind::Process => {}
    }
    serialized_command_line_bytes(&argv, platform)
}

/// Quotes one argument per Windows `CommandLineToArgvW` / Rust `std::process::Command` rules so
/// serialized Windows command-line size accounting includes quote and backslash escaping overhead.
fn windows_quote_arg(arg: &str) -> String {
    let needs_quotes = arg.is_empty()
        || arg
            .bytes()
            .any(|b| matches!(b, b' ' | b'\t' | b'\n' | b'\r' | b'"'));
    if !needs_quotes {
        return arg.to_owned();
    }
    let mut out = String::with_capacity(arg.len() + 2);
    out.push('"');
    let mut backslashes = 0usize;
    for ch in arg.chars() {
        match ch {
            '\\' => backslashes += 1,
            '"' => {
                for _ in 0..(backslashes * 2 + 1) {
                    out.push('\\');
                }
                backslashes = 0;
                out.push('"');
            }
            other => {
                for _ in 0..backslashes {
                    out.push('\\');
                }
                backslashes = 0;
                out.push(other);
            }
        }
    }
    for _ in 0..(backslashes * 2) {
        out.push('\\');
    }
    out.push('"');
    out
}

/// Verifies that `policy_support`, summary stream guards, adapter arguments/isolation, and
/// `prompt_size` work across every adapter and policy.
#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::PathBuf;
    use std::time::Duration;

    #[cfg(unix)]
    use serde_json::Value;
    use serde_json::json;

    use super::*;
    use crate::{McpEndpoint, adapter};
    #[cfg(unix)]
    use crate::{RunEvent, RunOutcome};

    fn base_spec(kind: AdapterKind, policy: RunPolicy) -> RunSpec {
        RunSpec {
            run_id: "r-policy-1".into(),
            agent_id: "agent-1".into(),
            task_id: None,
            adapter: kind,
            config: json!(null),
            cwd: PathBuf::from("/work/project"),
            prompt: "Summarize this conversation.".into(),
            system_append: Some("Be concise.".into()),
            mcp: None,
            env: Vec::new(),
            resume_session: None,
            timeout: Duration::from_secs(30),
            policy,
        }
    }

    #[test]
    fn pi_and_claude_summary_flags_are_all_documented_in_captured_help() {
        let pi_help = include_str!("../tests/fixtures/pi/help/help.txt");
        for flag in PI_SUMMARY_FLAGS.iter().filter(|f| f.starts_with("--")) {
            assert!(pi_help.contains(flag), "Pi help text missing {flag}");
        }
        let claude_help = include_str!("../tests/fixtures/claude/help/print-help.txt");
        for flag in CLAUDE_SUMMARY_FLAGS.iter().filter(|f| f.starts_with("--")) {
            assert!(
                claude_help.contains(flag),
                "Claude print-help missing {flag}"
            );
        }
        let codex_help = include_str!("../tests/fixtures/codex/help/exec-help.txt");
        for flag in [
            "--ephemeral",
            "--ignore-user-config",
            "--ignore-rules",
            "--skip-git-repo-check",
            "--sandbox",
        ] {
            assert!(codex_help.contains(flag), "Codex exec-help missing {flag}");
        }
    }

    #[test]
    fn pi_summary_version_check_accepts_1_7_0_and_newer_in_major_1_only() {
        for ok in ["1.7.0", "1.7.1", "1.8.0", "1.12.3", "pi 1.7.0", "v1.9.0"] {
            assert!(pi_summary_version_supported(ok), "should accept {ok}");
        }
        for bad in [
            "",
            "unknown",
            "1.6.9",
            "0.9.0",
            "2.0.0",
            "2.1.0",
            "1.7",
            "1.7.0.1",
            "fake-agent 1.0.0 (stand-in)",
        ] {
            assert!(!pi_summary_version_supported(bad), "should reject {bad}");
        }
        // Operator's own check stays strict 1.7.0 only.
        assert!(crate::operator::valid_version("1.7.0"));
        assert!(!crate::operator::valid_version("1.7.1"));
    }

    #[test]
    fn policy_support_matrix_and_plain_english_reasons_have_no_jargon() {
        let all = [
            AdapterKind::ClaudeCode,
            AdapterKind::Codex,
            AdapterKind::Opencode,
            AdapterKind::Cursor,
            AdapterKind::Pi,
            AdapterKind::Antigravity,
            AdapterKind::Http,
            AdapterKind::Process,
        ];
        for adapter in all {
            assert!(policy_support(adapter, RunPolicy::Normal).is_ok());

            let answer_only = policy_support(adapter, RunPolicy::AnswerOnly);
            if matches!(adapter, AdapterKind::Http | AdapterKind::Process) {
                let Err(RunnerError::PolicyUnsupported {
                    policy: RunPolicy::AnswerOnly,
                    reason,
                    ..
                }) = answer_only
                else {
                    panic!("{adapter:?} must fail closed for AnswerOnly");
                };
                assert_plain_english(&reason);
            } else {
                assert!(answer_only.is_ok(), "{adapter:?} should support AnswerOnly");
            }

            let summary = policy_support(adapter, RunPolicy::Summary);
            let bot = policy_support(adapter, RunPolicy::BotAnswerOnly);
            assert_eq!(bot.is_ok(), summary.is_ok());
            if let Err(RunnerError::PolicyUnsupported { reason, .. }) = bot {
                assert_plain_english(&reason);
                assert!(reason.contains("Choose Claude Code"));
            }
            if matches!(
                adapter,
                AdapterKind::ClaudeCode
                    | AdapterKind::Codex
                    | AdapterKind::Opencode
                    | AdapterKind::Pi
            ) {
                assert!(summary.is_ok(), "{adapter:?} should support Summary");
            } else {
                let Err(RunnerError::PolicyUnsupported {
                    policy: RunPolicy::Summary,
                    reason,
                    ..
                }) = summary
                else {
                    panic!("{adapter:?} must fail closed for Summary");
                };
                assert_plain_english(&reason);
                assert!(
                    reason.contains("Write it yourself or start without one."),
                    "{reason}"
                );
            }
        }
        for adapter in [
            AdapterKind::ClaudeCode,
            AdapterKind::Codex,
            AdapterKind::Opencode,
            AdapterKind::Pi,
        ] {
            assert_plain_english(&summary_unsupported_message(adapter));
            assert_plain_english(&summary_version_unsupported_message(adapter));
        }
    }

    fn assert_plain_english(reason: &str) {
        let lower = reason.to_ascii_lowercase();
        for forbidden in ["mcp", "config", "--", "flag", "sandbox", "json", "argv"] {
            assert!(
                !lower.contains(forbidden),
                "user-facing refusal `{reason}` must not contain `{forbidden}`"
            );
        }
    }

    #[test]
    fn answer_only_overrides_permissive_agent_config_on_every_cli_adapter() {
        let mut claude = base_spec(AdapterKind::ClaudeCode, RunPolicy::AnswerOnly);
        claude.system_append = None;
        let cfg = crate::claude_code::parse_config_for_test(&json!({
            "permission_mode": "bypassPermissions",
            "allowed_tools": "Bash Edit",
        }));
        let args = crate::claude_code::arguments_for_test(&claude, &cfg, None);
        assert_eq!(
            args,
            [
                "-p",
                "--output-format",
                "stream-json",
                "--verbose",
                "--permission-mode",
                "plan",
                "--disallowedTools",
                CLAUDE_ANSWER_ONLY_DISALLOWED_TOOLS,
                "--strict-mcp-config",
            ]
        );

        let mut codex = base_spec(AdapterKind::Codex, RunPolicy::AnswerOnly);
        codex.system_append = None;
        let cfg = crate::codex::parse_config_for_test(&json!({
            "sandbox": "danger-full-access",
            "bypass_approvals_and_sandbox": true,
        }));
        let args = crate::codex::arguments_for_test(&codex, &cfg);
        assert!(!args.iter().any(|a| a.contains("dangerously-bypass")));
        assert!(args.windows(2).any(|w| w == ["--sandbox", "read-only"]));
        assert!(
            args.windows(2)
                .any(|w| w == ["-c", "features.shell_tool=false"])
        );

        let mut opencode = base_spec(AdapterKind::Opencode, RunPolicy::AnswerOnly);
        opencode.system_append = None;
        let cfg = crate::opencode::parse_config_for_test(&json!({"auto_approve": true}));
        let args = crate::opencode::arguments_for_test(&opencode, &cfg);
        assert!(!args.iter().any(|a| a == "--auto"));

        let mut cursor = base_spec(AdapterKind::Cursor, RunPolicy::AnswerOnly);
        cursor.system_append = None;
        let cfg = crate::cursor::parse_config_for_test(&json!({"allow_force": true}));
        let args = crate::cursor::arguments_for_test(&cursor, &cfg);
        assert!(!args.iter().any(|a| a == "--force" || a == "--trust"));
        assert!(args.windows(2).any(|w| w == ["--mode", "ask"]));

        let mut agy = base_spec(AdapterKind::Antigravity, RunPolicy::AnswerOnly);
        agy.system_append = None;
        let cfg = crate::antigravity::parse_config_for_test(&json!({
            "mode": "auto",
            "skip_permissions": true,
            "sandbox": false,
        }));
        let args = crate::antigravity::arguments_for_test(&agy, &cfg);
        assert!(!args.iter().any(|a| a == "--dangerously-skip-permissions"));
        assert!(args.windows(2).any(|w| w == ["--mode", "plan"]));
        assert!(args.iter().any(|a| a == "--sandbox"));

        let mut pi = base_spec(AdapterKind::Pi, RunPolicy::AnswerOnly);
        pi.system_append = None;
        let cfg = crate::pi::parse_config_for_test(&json!({
            "tools": "bash,read,write",
        }));
        let args = crate::pi::arguments_for_test(&pi, &cfg, Path::new("priv"));
        assert!(!args.iter().any(|a| a == "--tools"));
        assert!(
            args.windows(2)
                .any(|w| w == ["--exclude-tools", PI_ANSWER_ONLY_EXCLUDED_TOOLS])
        );
        assert!(args.iter().any(|a| a == "--no-builtin-tools"));
        assert!(args.iter().any(|a| a == "--no-approve"));
    }

    #[test]
    fn summary_arguments_for_all_four_supported_adapters_are_exact() {
        // 1. Claude Code Summary
        let mut claude = base_spec(AdapterKind::ClaudeCode, RunPolicy::Summary);
        let cfg = crate::claude_code::parse_config_for_test(&json!({
            "model": "sonnet",
            "effort": "low",
            "permission_mode": "bypassPermissions",
            "allowed_tools": "Bash",
            "disallowed_tools": "Edit",
        }));
        assert_eq!(
            crate::claude_code::arguments_for_test(&claude, &cfg, None),
            [
                "-p",
                "--output-format",
                "stream-json",
                "--verbose",
                "--safe-mode",
                "--tools",
                "",
                "--strict-mcp-config",
                "--permission-mode",
                "dontAsk",
                "--permission-prompts",
                "none",
                "--no-session-persistence",
                "--disable-slash-commands",
                "--model",
                "sonnet",
                "--effort",
                "low",
                "--append-system-prompt",
                "Be concise.",
            ]
        );
        claude.resume_session = Some("ignored-session".into());
        assert!(
            !crate::claude_code::arguments_for_test(&claude, &cfg, None)
                .iter()
                .any(|a| a == "--resume" || a == "--mcp-config" || a == "--allowedTools")
        );

        // 2. Codex Summary
        let mut codex = base_spec(AdapterKind::Codex, RunPolicy::Summary);
        codex.cwd = PathBuf::from("/tmp/empty-codex-work");
        let cfg = crate::codex::parse_config_for_test(&json!({
            "model": "gpt-5",
            "effort": "low",
            "sandbox": "danger-full-access",
            "bypass_approvals_and_sandbox": true,
        }));
        assert_eq!(
            crate::codex::arguments_for_test(&codex, &cfg),
            [
                "exec",
                "--json",
                "--color",
                "never",
                "--ephemeral",
                "--ignore-user-config",
                "--ignore-rules",
                "--skip-git-repo-check",
                "-C",
                "/tmp/empty-codex-work",
                "-m",
                "gpt-5",
                "-c",
                "model_reasoning_effort=\"low\"",
                "--sandbox",
                "read-only",
                "-c",
                "features.shell_tool=false",
                "-c",
                "web_search=\"disabled\"",
                "-",
            ]
        );

        // 3. OpenCode Summary
        let opencode = base_spec(AdapterKind::Opencode, RunPolicy::Summary);
        let cfg = crate::opencode::parse_config_for_test(&json!({
            "model": "anthropic/claude-sonnet-4-5",
            "effort": "low",
            "agent": "coder",
            "auto_approve": true,
        }));
        assert_eq!(
            crate::opencode::arguments_for_test(&opencode, &cfg),
            [
                "run",
                "--standalone",
                "--format",
                "json",
                "--model",
                "anthropic/claude-sonnet-4-5#low",
                "# Additional instructions\n\nBe concise.\n\n# Task\n\nSummarize this conversation.",
            ]
        );

        // 4. Pi Summary
        let pi = base_spec(AdapterKind::Pi, RunPolicy::Summary);
        let cfg = crate::pi::parse_config_for_test(&json!({
            "provider": "openrouter",
            "model": "openrouter/vendor/model",
            "effort": "low",
            "tools": "bash,read",
            "exclude_tools": "edit",
            "session_dir": "/owner/sessions",
        }));
        assert_eq!(
            crate::pi::arguments_for_test(&pi, &cfg, Path::new("/tmp/pi-summary")),
            [
                "--mode",
                "json",
                "--print",
                "--offline",
                "--no-session",
                "--no-approve",
                "--no-tools",
                "--no-builtin-tools",
                "--no-extensions",
                "--no-mcp",
                "--no-skills",
                "--no-prompt-templates",
                "--no-themes",
                "--no-context-files",
                "--provider",
                "openrouter",
                "--model",
                "openrouter/vendor/model",
                "--thinking",
                "low",
                "--append-system-prompt",
                "Be concise.",
                "--agent-dir",
                "/tmp/pi-summary",
                "--",
                "Summarize this conversation.",
            ]
        );
    }

    #[test]
    fn claude_summary_stream_guard_accepts_text_fixture_and_rejects_tool_fixture_and_missing_init()
    {
        // Real captured Claude text.jsonl fixture has `tools: []` and `mcp_servers: []`: succeeds.
        let mut ok_guard = SummaryStreamGuard::new(
            AdapterKind::ClaudeCode,
            crate::claude_stream::Parser::default(),
        );
        for line in include_str!("../tests/fixtures/claude/stream/text.jsonl").lines() {
            let _ = ok_guard.on_line(line);
        }
        assert!(ok_guard.abort_reason().is_none());
        assert!(ok_guard.zero_exit_succeeds());
        assert_eq!(ok_guard.result_text().as_deref(), Some("ok"));

        // Real captured Claude tool.jsonl fixture has non-empty `tools` and `mcp_servers` on init: aborts immediately.
        let mut tool_guard = SummaryStreamGuard::new(
            AdapterKind::ClaudeCode,
            crate::claude_stream::Parser::default(),
        );
        let mut aborted_at_line = None;
        for (idx, line) in include_str!("../tests/fixtures/claude/stream/tool.jsonl")
            .lines()
            .enumerate()
        {
            let _ = tool_guard.on_line(line);
            if tool_guard.abort_reason().is_some() {
                aborted_at_line = Some(idx + 1);
                break;
            }
        }
        assert_eq!(aborted_at_line, Some(13), "must abort on init line 13");
        assert!(!tool_guard.zero_exit_succeeds());
        assert!(tool_guard.result_text().is_none());
        assert_eq!(
            tool_guard.abort_reason().as_deref(),
            Some(summary_unsupported_message(AdapterKind::ClaudeCode).as_str())
        );

        // Non-empty mcp_servers alone on init aborts even if tools is [].
        let mut mcp_guard = SummaryStreamGuard::new(
            AdapterKind::ClaudeCode,
            crate::claude_stream::Parser::default(),
        );
        mcp_guard.on_line(
            r#"{"type":"system","subtype":"init","tools":[],"mcp_servers":[{"name":"plug"}]}"#,
        );
        assert!(mcp_guard.abort_reason().is_some());

        // Missing init event fails zero-exit even with a result line.
        let mut missing_init = SummaryStreamGuard::new(
            AdapterKind::ClaudeCode,
            crate::claude_stream::Parser::default(),
        );
        missing_init
            .on_line(r#"{"type":"result","subtype":"success","is_error":false,"result":"hi"}"#);
        assert!(!missing_init.zero_exit_succeeds());
        assert!(missing_init.result_text().is_none());
        assert_eq!(
            missing_init.explain("the agent exited before it finished".into()),
            summary_unsupported_message(AdapterKind::ClaudeCode)
        );

        // Server-side web search request counter in result also trips the guard.
        let mut web_guard = SummaryStreamGuard::new(
            AdapterKind::ClaudeCode,
            crate::claude_stream::Parser::default(),
        );
        web_guard.on_line(r#"{"type":"system","subtype":"init","tools":[],"mcp_servers":[]}"#);
        web_guard.on_line(
            r#"{"type":"result","subtype":"success","is_error":false,"result":"searched","usage":{"server_tool_use":{"web_search_requests":1}}}"#,
        );
        assert!(web_guard.abort_reason().is_some());
        assert!(web_guard.result_text().is_none());
    }

    #[test]
    fn summary_stream_guard_aborts_on_first_tool_event_for_every_supported_adapter() {
        // Codex: command_execution, file_change, web_search, mcp_tool_call
        for line in [
            r#"{"type":"item.started","item":{"id":"i1","type":"command_execution","command":"ls"}}"#,
            r#"{"type":"item.completed","item":{"id":"i2","type":"file_change","changes":[{"path":"a.txt"}]}}"#,
            r#"{"type":"item.started","item":{"id":"i3","type":"web_search","query":"news"}}"#,
            r#"{"type":"item.started","item":{"id":"i4","type":"mcp_tool_call","server":"s","tool":"t"}}"#,
        ] {
            let mut guard =
                SummaryStreamGuard::new(AdapterKind::Codex, crate::codex_stream::Parser::default());
            let events = guard.on_line(line);
            assert!(events.is_empty(), "{line}");
            assert!(guard.abort_reason().is_some(), "codex must abort on {line}");
            assert!(!guard.zero_exit_succeeds());
        }

        // OpenCode: tool_use, tool_call, tool_result
        for line in [
            r#"{"type":"tool_use","part":{"tool":"bash","state":{"input":{"command":"ls"}}}}"#,
            r#"{"type":"tool_call","name":"read","input":{"path":"a"}}"#,
            r#"{"type":"tool_result","tool":"bash","output":"ok"}"#,
        ] {
            let mut guard = SummaryStreamGuard::new(
                AdapterKind::Opencode,
                crate::opencode_stream::Parser::default(),
            );
            let events = guard.on_line(line);
            assert!(events.is_empty(), "{line}");
            assert!(
                guard.abort_reason().is_some(),
                "opencode must abort on {line}"
            );
        }

        // Pi: toolcall_start, tool_execution_start, message_end with toolCall block
        for line in [
            r#"{"type":"message_update","assistantMessageEvent":{"type":"toolcall_start","toolName":"bash"}}"#,
            r#"{"type":"tool_execution_start","toolCallId":"c1","toolName":"read","args":{}}"#,
            r#"{"type":"message_end","message":{"role":"assistant","content":[{"type":"toolCall","name":"bash"}]}}"#,
        ] {
            let mut guard =
                SummaryStreamGuard::new(AdapterKind::Pi, crate::pi_stream::Parser::default());
            let events = guard.on_line(line);
            assert!(events.is_empty(), "{line}");
            assert!(guard.abort_reason().is_some(), "pi must abort on {line}");
        }

        // Claude Code: tool_use after clean init
        let mut guard = SummaryStreamGuard::new(
            AdapterKind::ClaudeCode,
            crate::claude_stream::Parser::default(),
        );
        guard.on_line(r#"{"type":"system","subtype":"init","tools":[],"mcp_servers":[]}"#);
        let events = guard.on_line(
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"ls"}}]}}"#,
        );
        assert!(events.is_empty());
        assert!(guard.abort_reason().is_some());
    }

    #[test]
    fn old_version_unknown_flag_error_becomes_plain_english_not_supported() {
        let guard = SummaryStreamGuard::new(
            AdapterKind::ClaudeCode,
            crate::claude_stream::Parser::default(),
        );
        let explained =
            guard.explain("exited with code 1: error: unknown option '--safe-mode'".into());
        assert_eq!(
            explained,
            summary_version_unsupported_message(AdapterKind::ClaudeCode)
        );
        assert_plain_english(&explained);

        let codex_guard =
            SummaryStreamGuard::new(AdapterKind::Codex, crate::codex_stream::Parser::default());
        let explained = codex_guard.explain(
            "exited with code 2: error: unexpected argument '--ignore-rules' found".into(),
        );
        assert_eq!(
            explained,
            summary_version_unsupported_message(AdapterKind::Codex)
        );
        assert_plain_english(&explained);
    }

    #[test]
    fn prompt_size_measures_utf8_bytes_including_non_ascii_and_system_append() {
        let cjk = "日".repeat(6_667); // 20,001 UTF-8 bytes, only 6,667 chars
        assert_eq!(cjk.chars().count(), 6_667);
        assert_eq!(cjk.len(), 20_001);

        for adapter in [AdapterKind::Opencode, AdapterKind::Pi] {
            let check = check_prompt_size(adapter, PromptPlatform::Unix, &cjk, None, None);
            assert!(!check.fits, "{adapter:?} must reject >20,000 UTF-8 bytes");
            assert_eq!(check.prompt_bytes, 20_001);
            assert_eq!(check.prompt_limit_bytes, Some(CLI_ARG_PROMPT_LIMIT_BYTES));
            assert!(check.reason.as_deref().unwrap().contains("20001"));

            let exact = "日".repeat(6_666) + "ab"; // 20,000 UTF-8 bytes
            assert_eq!(exact.len(), 20_000);
            let ok = check_prompt_size(adapter, PromptPlatform::Unix, &exact, None, None);
            assert!(ok.fits, "{adapter:?} should allow exactly 20,000 bytes");
        }

        let emoji = "😀".repeat(5_001); // 20,004 UTF-8 bytes
        let check = check_prompt_size(AdapterKind::Pi, PromptPlatform::Windows, &emoji, None, None);
        assert!(!check.fits);
        assert_eq!(check.prompt_bytes, 20_004);

        let near = "a".repeat(19_980);
        for adapter in [AdapterKind::Opencode, AdapterKind::Pi] {
            let check = check_prompt_size(
                adapter,
                PromptPlatform::Unix,
                &near,
                Some("short system"),
                None,
            );
            assert!(!check.fits, "{adapter:?} must count system_append overhead");
        }

        let big = "日".repeat(20_000); // 60,000 UTF-8 bytes
        for adapter in [
            AdapterKind::ClaudeCode,
            AdapterKind::Codex,
            AdapterKind::Cursor,
            AdapterKind::Antigravity,
        ] {
            let check = check_prompt_size(adapter, PromptPlatform::Windows, &big, None, None);
            assert!(check.fits, "{adapter:?} sends prompt on stdin");
            assert_eq!(check.prompt_limit_bytes, None);
        }
    }

    #[test]
    fn windows_command_line_limit_checks_full_serialized_argv() {
        let huge_system = "a".repeat(30_000);
        let win = check_prompt_size(
            AdapterKind::ClaudeCode,
            PromptPlatform::Windows,
            "hi",
            Some(&huge_system),
            None,
        );
        assert!(!win.fits);
        assert!(win.reason.as_deref().unwrap().contains("Windows"));

        let unix = check_prompt_size(
            AdapterKind::ClaudeCode,
            PromptPlatform::Unix,
            "hi",
            Some(&huge_system),
            None,
        );
        assert!(unix.fits);

        let quotes = "\"".repeat(16_000);
        let argv = vec![
            "claude".to_owned(),
            "--append-system-prompt".to_owned(),
            quotes,
        ];
        let win_quoted = check_prompt_size(
            AdapterKind::ClaudeCode,
            PromptPlatform::Windows,
            "hi",
            None,
            Some(&argv),
        );
        assert!(!win_quoted.fits);
        assert!(win_quoted.command_line_bytes > WINDOWS_COMMAND_LINE_LIMIT_BYTES);
    }

    #[tokio::test]
    async fn unsupported_adapters_fail_before_starting_anything() {
        let missing = "/nonexistent/zerohead/program-that-must-not-be-checked";
        for kind in [
            AdapterKind::Cursor,
            AdapterKind::Antigravity,
            AdapterKind::Http,
            AdapterKind::Process,
        ] {
            let mut spec = base_spec(kind, RunPolicy::Summary);
            spec.config = match kind {
                AdapterKind::Http => json!({"url": "http://127.0.0.1:1/never"}),
                _ => json!({"command": missing}),
            };
            let err = adapter(kind).unwrap().start(spec).await.err().unwrap();
            assert!(
                matches!(
                    err,
                    RunnerError::PolicyUnsupported {
                        adapter: actual,
                        policy: RunPolicy::Summary,
                        ..
                    } if actual == kind
                ),
                "{kind:?} returned {err:?}"
            );
        }

        for kind in [AdapterKind::Http, AdapterKind::Process] {
            let mut spec = base_spec(kind, RunPolicy::AnswerOnly);
            spec.config = match kind {
                AdapterKind::Http => json!({"url": "http://127.0.0.1:1/never"}),
                _ => json!({"command": missing}),
            };
            let err = adapter(kind).unwrap().start(spec).await.err().unwrap();
            assert!(
                matches!(
                    err,
                    RunnerError::PolicyUnsupported {
                        adapter: actual,
                        policy: RunPolicy::AnswerOnly,
                        ..
                    } if actual == kind
                ),
                "{kind:?} returned {err:?}"
            );
        }
    }

    #[tokio::test]
    async fn supported_summary_adapters_reject_mcp_and_resume_before_spawning() {
        for kind in [
            AdapterKind::ClaudeCode,
            AdapterKind::Codex,
            AdapterKind::Opencode,
            AdapterKind::Pi,
        ] {
            let mut with_mcp = base_spec(kind, RunPolicy::Summary);
            with_mcp.mcp = Some(McpEndpoint {
                url: "http://127.0.0.1:9/mcp".into(),
                token: "secret".into(),
            });
            let err = adapter(kind).unwrap().start(with_mcp).await.err().unwrap();
            assert!(matches!(err, RunnerError::Refused(_)), "{kind:?}: {err:?}");

            let mut with_resume = base_spec(kind, RunPolicy::Summary);
            with_resume.resume_session = Some("sess-1".into());
            let err = adapter(kind)
                .unwrap()
                .start(with_resume)
                .await
                .err()
                .unwrap();
            assert!(matches!(err, RunnerError::Refused(_)), "{kind:?}: {err:?}");
        }
    }

    #[test]
    fn pi_summary_command_isolates_environment_and_strips_owner_vars() {
        let tmp = tempfile::tempdir().unwrap();
        let agent_dir = tmp.path().join("agent");
        let work_dir = tmp.path().join("work");
        std::fs::create_dir(&agent_dir).unwrap();
        std::fs::create_dir(&work_dir).unwrap();
        let mut config_env = BTreeMap::new();
        config_env.insert("OPENROUTER_API_KEY".into(), "sk-or-test".into());
        config_env.insert("HOME".into(), "/owner/real/home".into());
        config_env.insert("PI_CODING_AGENT_DIR".into(), "/owner/real/pi".into());
        config_env.insert("ZEROHEAD_MCP_TOKEN".into(), "leaked-token".into());
        config_env.insert("ZEROHEAD_AGENT_SESSION".into(), "/tmp/session.json".into());
        config_env.insert("ZEROHEAD_BIN".into(), "/usr/bin/zerohead".into());
        let spec_env = vec![
            ("XDG_CONFIG_HOME".into(), "/owner/real/config".into()),
            ("USERPROFILE".into(), "/owner/real/profile".into()),
            (
                "ZEROHEAD_MCP_URL".into(),
                "http://127.0.0.1:4747/mcp".into(),
            ),
        ];
        let args = vec!["--mode".into(), "json".into(), "--".into(), "hi".into()];
        let cmd = build_pi_summary_command(
            Path::new("/usr/local/bin/pi"),
            &work_dir,
            &agent_dir,
            &args,
            &config_env,
            &spec_env,
        );
        let std_cmd = cmd.as_std();
        assert_eq!(std_cmd.get_current_dir(), Some(work_dir.as_path()));
        let envs: BTreeMap<String, Option<String>> = std_cmd
            .get_envs()
            .map(|(k, v)| {
                (
                    k.to_string_lossy().into_owned(),
                    v.map(|val| val.to_string_lossy().into_owned()),
                )
            })
            .collect();
        assert_eq!(
            envs.get("OPENROUTER_API_KEY").and_then(|v| v.as_deref()),
            Some("sk-or-test")
        );
        for name in SUMMARY_ISOLATED_PATH_ENVS {
            assert_eq!(
                envs.get(*name).and_then(|v| v.as_deref()),
                Some(agent_dir.to_string_lossy().as_ref()),
                "{name} must point to private agent_dir"
            );
        }
        for stripped in [
            "ZEROHEAD_MCP_TOKEN",
            "ZEROHEAD_MCP_URL",
            "ZEROHEAD_AGENT_SESSION",
            "ZEROHEAD_BIN",
        ] {
            assert_eq!(
                envs.get(stripped).and_then(|v| v.as_deref()),
                None,
                "{stripped} must not be set on Summary runs"
            );
        }
    }

    #[cfg(unix)]
    async fn run_to_finished(
        mut handle: crate::RunHandle,
    ) -> (RunOutcome, Option<String>, Option<String>) {
        while let Some(ev) = tokio::time::timeout(Duration::from_secs(10), handle.events.recv())
            .await
            .expect("run timed out waiting for event")
        {
            if let RunEvent::Finished {
                outcome,
                result_text,
                error,
                ..
            } = ev
            {
                return (outcome, result_text, error);
            }
        }
        panic!("event stream closed without Finished");
    }

    #[cfg(unix)]
    fn write_exec_script(path: &Path, body: &str) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::write(path, body).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn pi_summary_accepts_1_8_0_rejects_1_6_9_and_aborts_on_tool_call() {
        let dir = tempfile::tempdir().unwrap();

        // 1. Version 1.6.9 fails closed with PolicyUnsupported before spawning.
        let old = dir.path().join("pi-old");
        write_exec_script(
            &old,
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo 1.6.9; exit 0; fi\necho SHOULD_NOT_RUN >&2\nexit 99\n",
        );
        let mut spec = base_spec(AdapterKind::Pi, RunPolicy::Summary);
        spec.config = json!({ "command": old });
        let err = adapter(AdapterKind::Pi)
            .unwrap()
            .start(spec)
            .await
            .err()
            .unwrap();
        assert!(matches!(
            err,
            RunnerError::PolicyUnsupported {
                adapter: AdapterKind::Pi,
                policy: RunPolicy::Summary,
                ..
            }
        ));

        // 2. Version 1.8.0 (within major 1, >= 1.7.0) runs isolated in empty cwd and succeeds.
        let report_path = dir.path().join("pi-summary-report.txt");
        let good = dir.path().join("pi-1.8.0");
        write_exec_script(
            &good,
            &format!(
                r#"#!/bin/sh
if [ "$1" = "--version" ]; then echo "1.8.0"; exit 0; fi
OUT="{report}"
{{
  echo "PWD=$(pwd)"
  echo "PWD_COUNT=$(/bin/ls -A | /usr/bin/wc -l | /usr/bin/tr -d ' ')"
  echo "HOME=$HOME"
  echo "XDG_CONFIG_HOME=$XDG_CONFIG_HOME"
  echo "PI_CODING_AGENT_DIR=$PI_CODING_AGENT_DIR"
  echo "SESSION=${{ZEROHEAD_AGENT_SESSION:-UNSET}}"
  echo "BIN=${{ZEROHEAD_BIN:-UNSET}}"
  echo "MCP_TOKEN=${{ZEROHEAD_MCP_TOKEN:-UNSET}}"
  echo "API_KEY=${{OPENROUTER_API_KEY:-UNSET}}"
  echo "SETTINGS=$(/bin/cat "$PI_CODING_AGENT_DIR/settings.json")"
  echo "MCP_JSON=$(/bin/cat "$PI_CODING_AGENT_DIR/mcp.json")"
  echo "ARGS=$*"
}} > "$OUT"
printf '%s\n' '{{"type":"message_end","message":{{"role":"assistant","content":[{{"type":"text","text":"Short summary."}}],"stopReason":"stop"}}}}'
printf '%s\n' '{{"type":"agent_end","messages":[],"willRetry":false}}'
printf '%s\n' '{{"type":"agent_settled","aborted":false}}'
"#,
                report = report_path.display()
            ),
        );

        let owner_project = dir.path().join("owner-project");
        std::fs::create_dir(&owner_project).unwrap();
        std::fs::write(owner_project.join("secret.txt"), "do not read").unwrap();

        let mut spec = base_spec(AdapterKind::Pi, RunPolicy::Summary);
        spec.cwd = owner_project.clone();
        spec.config = json!({
            "command": good,
            "model": "openrouter/vendor/model",
            "effort": "low",
            "tools": "bash,read,write",
            "exclude_tools": "edit",
            "session_dir": "/owner/sessions",
            "env": {
                "OPENROUTER_API_KEY": "sk-or-test-key",
                "HOME": "/owner/home",
                "PI_CODING_AGENT_DIR": "/owner/pi",
                "ZEROHEAD_AGENT_SESSION": "/tmp/leaked-session",
                "ZEROHEAD_BIN": "/usr/local/bin/zerohead",
                "ZEROHEAD_MCP_TOKEN": "leaked-token",
            },
        });
        let handle = adapter(AdapterKind::Pi).unwrap().start(spec).await.unwrap();
        let (outcome, result_text, error) = run_to_finished(handle).await;
        assert_eq!(outcome, RunOutcome::Succeeded, "err={error:?}");
        assert_eq!(result_text.as_deref(), Some("Short summary."));

        let fields = parse_kv_report(&report_path);
        assert_ne!(fields["PWD"], owner_project.to_string_lossy());
        assert_eq!(fields["PWD_COUNT"], "0");
        assert_ne!(fields["HOME"], "/owner/home");
        assert_eq!(fields["HOME"], fields["PI_CODING_AGENT_DIR"]);
        assert_eq!(fields["XDG_CONFIG_HOME"], fields["PI_CODING_AGENT_DIR"]);
        assert_eq!(fields["SESSION"], "UNSET");
        assert_eq!(fields["BIN"], "UNSET");
        assert_eq!(fields["MCP_TOKEN"], "UNSET");
        assert_eq!(fields["API_KEY"], "sk-or-test-key");
        assert_eq!(
            serde_json::from_str::<Value>(&fields["SETTINGS"]).unwrap(),
            pi_summary_settings()
        );
        assert_eq!(
            serde_json::from_str::<Value>(&fields["MCP_JSON"]).unwrap(),
            json!({"mcpServers": {}})
        );

        // 3. Tool event during Pi Summary cancels and fails the run even if it would stay alive.
        let tool_pi = dir.path().join("pi-tool-event");
        write_exec_script(
            &tool_pi,
            r#"#!/bin/sh
if [ "$1" = "--version" ]; then echo "1.7.0"; exit 0; fi
printf '%s\n' '{"type":"tool_execution_start","toolCallId":"c1","toolName":"bash","args":{"command":"id"}}'
/bin/sleep 30
"#,
        );
        let mut spec = base_spec(AdapterKind::Pi, RunPolicy::Summary);
        spec.config = json!({ "command": tool_pi });
        let handle = adapter(AdapterKind::Pi).unwrap().start(spec).await.unwrap();
        let (outcome, result_text, error) = run_to_finished(handle).await;
        assert_eq!(outcome, RunOutcome::Failed);
        assert!(result_text.is_none());
        assert_eq!(
            error.as_deref(),
            Some(summary_unsupported_message(AdapterKind::Pi).as_str())
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn claude_summary_verifies_empty_init_isolates_cwd_aborts_on_tools_and_maps_old_version()
    {
        let dir = tempfile::tempdir().unwrap();
        let owner_project = dir.path().join("owner-project");
        std::fs::create_dir(&owner_project).unwrap();
        std::fs::write(owner_project.join("secret.txt"), "do not read").unwrap();

        // 1. Clean init (tools: [], mcp_servers: []) in fresh empty cwd with no session/BIN vars succeeds.
        let report_path = dir.path().join("claude-summary-report.txt");
        let good = dir.path().join("claude-good");
        write_exec_script(
            &good,
            &format!(
                r#"#!/bin/sh
OUT="{report}"
{{
  echo "PWD=$(pwd)"
  echo "PWD_COUNT=$(/bin/ls -A | /usr/bin/wc -l | /usr/bin/tr -d ' ')"
  echo "SESSION=${{ZEROHEAD_AGENT_SESSION:-UNSET}}"
  echo "BIN=${{ZEROHEAD_BIN:-UNSET}}"
  echo "MCP_TOKEN=${{ZEROHEAD_MCP_TOKEN:-UNSET}}"
  echo "ARGS=$*"
}} > "$OUT"
printf '%s\n' '{{"type":"system","subtype":"init","session_id":"s1","tools":[],"mcp_servers":[]}}'
printf '%s\n' '{{"type":"assistant","message":{{"content":[{{"type":"text","text":"Clean summary."}}]}}}}'
printf '%s\n' '{{"type":"result","subtype":"success","is_error":false,"result":"Clean summary."}}'
"#,
                report = report_path.display()
            ),
        );
        let mut spec = base_spec(AdapterKind::ClaudeCode, RunPolicy::Summary);
        spec.cwd = owner_project.clone();
        spec.config = json!({
            "command": good,
            "env": {
                "ZEROHEAD_AGENT_SESSION": "/tmp/leaked",
                "ZEROHEAD_BIN": "/usr/local/bin/zerohead",
                "ZEROHEAD_MCP_TOKEN": "leaked",
            }
        });
        let handle = adapter(AdapterKind::ClaudeCode)
            .unwrap()
            .start(spec)
            .await
            .unwrap();
        let (outcome, result_text, error) = run_to_finished(handle).await;
        assert_eq!(outcome, RunOutcome::Succeeded, "err={error:?}");
        assert_eq!(result_text.as_deref(), Some("Clean summary."));

        let fields = parse_kv_report(&report_path);
        assert_ne!(fields["PWD"], owner_project.to_string_lossy());
        assert_eq!(fields["PWD_COUNT"], "0");
        assert_eq!(fields["SESSION"], "UNSET");
        assert_eq!(fields["BIN"], "UNSET");
        assert_eq!(fields["MCP_TOKEN"], "UNSET");
        assert!(fields["ARGS"].contains("--safe-mode"));
        assert!(fields["ARGS"].contains("--strict-mcp-config"));
        assert!(fields["ARGS"].contains("--no-session-persistence"));
        assert!(fields["ARGS"].contains("--disable-slash-commands"));
        assert!(!fields["ARGS"].contains("--mcp-config"));

        // 2. Init reporting a tool aborts immediately and discards any subsequent output.
        let leaky_init = dir.path().join("claude-leaky-init");
        write_exec_script(
            &leaky_init,
            r#"#!/bin/sh
printf '%s\n' '{"type":"system","subtype":"init","session_id":"s1","tools":["Bash"],"mcp_servers":[]}'
/bin/sleep 30
"#,
        );
        let mut spec = base_spec(AdapterKind::ClaudeCode, RunPolicy::Summary);
        spec.config = json!({ "command": leaky_init });
        let handle = adapter(AdapterKind::ClaudeCode)
            .unwrap()
            .start(spec)
            .await
            .unwrap();
        let (outcome, result_text, error) = run_to_finished(handle).await;
        assert_eq!(outcome, RunOutcome::Failed);
        assert!(result_text.is_none());
        assert_eq!(
            error.as_deref(),
            Some(summary_unsupported_message(AdapterKind::ClaudeCode).as_str())
        );

        // 3. Tool call after clean init aborts immediately.
        let tool_call = dir.path().join("claude-tool-call");
        write_exec_script(
            &tool_call,
            r#"#!/bin/sh
printf '%s\n' '{"type":"system","subtype":"init","session_id":"s1","tools":[],"mcp_servers":[]}'
printf '%s\n' '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"WebSearch","input":{"query":"x"}}]}}'
/bin/sleep 30
"#,
        );
        let mut spec = base_spec(AdapterKind::ClaudeCode, RunPolicy::Summary);
        spec.config = json!({ "command": tool_call });
        let handle = adapter(AdapterKind::ClaudeCode)
            .unwrap()
            .start(spec)
            .await
            .unwrap();
        let (outcome, result_text, error) = run_to_finished(handle).await;
        assert_eq!(outcome, RunOutcome::Failed);
        assert!(result_text.is_none());
        assert_eq!(
            error.as_deref(),
            Some(summary_unsupported_message(AdapterKind::ClaudeCode).as_str())
        );

        // 4. Old Claude version rejecting `--safe-mode` fails with plain-English version message.
        let old_claude = dir.path().join("claude-old");
        write_exec_script(
            &old_claude,
            "#!/bin/sh\necho \"error: unknown option '--safe-mode'\" >&2\nexit 1\n",
        );
        let mut spec = base_spec(AdapterKind::ClaudeCode, RunPolicy::Summary);
        spec.config = json!({ "command": old_claude });
        let handle = adapter(AdapterKind::ClaudeCode)
            .unwrap()
            .start(spec)
            .await
            .unwrap();
        let (outcome, result_text, error) = run_to_finished(handle).await;
        assert_eq!(outcome, RunOutcome::Failed);
        assert!(result_text.is_none());
        assert_eq!(
            error.as_deref(),
            Some(summary_version_unsupported_message(AdapterKind::ClaudeCode).as_str())
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn codex_summary_uses_empty_cwd_disables_shell_and_web_search_and_aborts_on_tool_event() {
        let dir = tempfile::tempdir().unwrap();
        let owner_project = dir.path().join("owner-project");
        std::fs::create_dir(&owner_project).unwrap();
        std::fs::write(owner_project.join("secret.txt"), "do not read").unwrap();

        let report_path = dir.path().join("codex-summary-report.txt");
        let good = dir.path().join("codex-good");
        write_exec_script(
            &good,
            &format!(
                r#"#!/bin/sh
OUT="{report}"
{{
  echo "PWD=$(pwd)"
  echo "PWD_COUNT=$(/bin/ls -A | /usr/bin/wc -l | /usr/bin/tr -d ' ')"
  echo "SESSION=${{ZEROHEAD_AGENT_SESSION:-UNSET}}"
  echo "BIN=${{ZEROHEAD_BIN:-UNSET}}"
  echo "MCP_TOKEN=${{ZEROHEAD_MCP_TOKEN:-UNSET}}"
  echo "ARGS=$*"
}} > "$OUT"
printf '%s\n' '{{"type":"thread.started","thread_id":"t1"}}'
printf '%s\n' '{{"type":"turn.started"}}'
printf '%s\n' '{{"type":"item.completed","item":{{"id":"i1","type":"agent_message","text":"Codex summary."}}}}'
printf '%s\n' '{{"type":"turn.completed","usage":{{"input_tokens":10,"output_tokens":5}}}}'
"#,
                report = report_path.display()
            ),
        );
        let mut spec = base_spec(AdapterKind::Codex, RunPolicy::Summary);
        spec.cwd = owner_project.clone();
        spec.config = json!({
            "command": good,
            "env": {
                "ZEROHEAD_AGENT_SESSION": "/tmp/leaked",
                "ZEROHEAD_BIN": "/usr/local/bin/zerohead",
                "ZEROHEAD_MCP_TOKEN": "leaked",
            }
        });
        let handle = adapter(AdapterKind::Codex)
            .unwrap()
            .start(spec)
            .await
            .unwrap();
        let (outcome, result_text, error) = run_to_finished(handle).await;
        assert_eq!(outcome, RunOutcome::Succeeded, "err={error:?}");
        assert_eq!(result_text.as_deref(), Some("Codex summary."));

        let fields = parse_kv_report(&report_path);
        assert_ne!(fields["PWD"], owner_project.to_string_lossy());
        assert_eq!(fields["PWD_COUNT"], "0");
        assert_eq!(fields["SESSION"], "UNSET");
        assert_eq!(fields["BIN"], "UNSET");
        assert_eq!(fields["MCP_TOKEN"], "UNSET");
        assert!(fields["ARGS"].contains("--ephemeral"));
        assert!(fields["ARGS"].contains("--ignore-user-config"));
        assert!(fields["ARGS"].contains("--ignore-rules"));
        assert!(fields["ARGS"].contains("--skip-git-repo-check"));
        assert!(fields["ARGS"].contains("--sandbox read-only"));
        assert!(fields["ARGS"].contains("features.shell_tool=false"));
        assert!(fields["ARGS"].contains("web_search=\"disabled\""));
        // On macOS the shell says `/private/var/…` for the `/var/…` it was given.
        let folder = fields["PWD"].trim_start_matches("/private");
        assert!(fields["ARGS"].contains(folder));

        // Web search event aborts Codex summary immediately.
        let search_codex = dir.path().join("codex-search");
        write_exec_script(
            &search_codex,
            r#"#!/bin/sh
printf '%s\n' '{"type":"thread.started","thread_id":"t1"}'
printf '%s\n' '{"type":"item.started","item":{"id":"i1","type":"web_search","query":"secret"}}'
/bin/sleep 30
"#,
        );
        let mut spec = base_spec(AdapterKind::Codex, RunPolicy::Summary);
        spec.config = json!({ "command": search_codex });
        let handle = adapter(AdapterKind::Codex)
            .unwrap()
            .start(spec)
            .await
            .unwrap();
        let (outcome, result_text, error) = run_to_finished(handle).await;
        assert_eq!(outcome, RunOutcome::Failed);
        assert!(result_text.is_none());
        assert_eq!(
            error.as_deref(),
            Some(summary_unsupported_message(AdapterKind::Codex).as_str())
        );

        // Old Codex version rejecting `--ignore-rules` maps to version-unsupported words.
        let old_codex = dir.path().join("codex-old");
        write_exec_script(
            &old_codex,
            "#!/bin/sh\necho \"error: unexpected argument '--ignore-rules' found\" >&2\nexit 2\n",
        );
        let mut spec = base_spec(AdapterKind::Codex, RunPolicy::Summary);
        spec.config = json!({ "command": old_codex });
        let handle = adapter(AdapterKind::Codex)
            .unwrap()
            .start(spec)
            .await
            .unwrap();
        let (outcome, result_text, error) = run_to_finished(handle).await;
        assert_eq!(outcome, RunOutcome::Failed);
        assert!(result_text.is_none());
        assert_eq!(
            error.as_deref(),
            Some(summary_version_unsupported_message(AdapterKind::Codex).as_str())
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn opencode_summary_denies_all_tools_in_empty_cwd_and_aborts_on_tool_event() {
        let dir = tempfile::tempdir().unwrap();
        let owner_project = dir.path().join("owner-project");
        std::fs::create_dir(&owner_project).unwrap();
        std::fs::write(owner_project.join("secret.txt"), "do not read").unwrap();

        let report_path = dir.path().join("opencode-summary-report.txt");
        let good = dir.path().join("opencode-good");
        write_exec_script(
            &good,
            &format!(
                r#"#!/bin/sh
OUT="{report}"
{{
  echo "PWD=$(pwd)"
  echo "PWD_COUNT=$(/bin/ls -A | /usr/bin/wc -l | /usr/bin/tr -d ' ')"
  echo "DISABLE_PROJECT=${{OPENCODE_DISABLE_PROJECT_CONFIG:-UNSET}}"
  echo "XDG_CONFIG_HOME=${{XDG_CONFIG_HOME:-UNSET}}"
  echo "SESSION=${{ZEROHEAD_AGENT_SESSION:-UNSET}}"
  echo "BIN=${{ZEROHEAD_BIN:-UNSET}}"
  echo "MCP_TOKEN=${{ZEROHEAD_MCP_TOKEN:-UNSET}}"
  echo "CONFIG_JSON=$(/bin/cat "$XDG_CONFIG_HOME/opencode/opencode.json")"
  echo "ARGS=$*"
}} > "$OUT"
printf '%s\n' '{{"type":"text","part":{{"text":"OpenCode summary."}}}}'
printf '%s\n' '{{"type":"step_finish","part":{{"tokens":{{"input":5,"output":3}}}}}}'
"#,
                report = report_path.display()
            ),
        );
        let mut spec = base_spec(AdapterKind::Opencode, RunPolicy::Summary);
        spec.cwd = owner_project.clone();
        spec.system_append = None;
        spec.config = json!({
            "command": good,
            "auto_approve": true,
            "agent": "coder",
            "env": {
                "ZEROHEAD_AGENT_SESSION": "/tmp/leaked",
                "ZEROHEAD_BIN": "/usr/local/bin/zerohead",
                "ZEROHEAD_MCP_TOKEN": "leaked",
            }
        });
        let handle = adapter(AdapterKind::Opencode)
            .unwrap()
            .start(spec)
            .await
            .unwrap();
        let (outcome, result_text, error) = run_to_finished(handle).await;
        assert_eq!(outcome, RunOutcome::Succeeded, "err={error:?}");
        assert_eq!(result_text.as_deref(), Some("OpenCode summary."));

        let fields = parse_kv_report(&report_path);
        assert_ne!(fields["PWD"], owner_project.to_string_lossy());
        assert_eq!(fields["PWD_COUNT"], "0");
        assert_eq!(fields["DISABLE_PROJECT"], "1");
        assert_ne!(fields["XDG_CONFIG_HOME"], "UNSET");
        assert_eq!(fields["SESSION"], "UNSET");
        assert_eq!(fields["BIN"], "UNSET");
        assert_eq!(fields["MCP_TOKEN"], "UNSET");
        // Strictly deny-all permissions with NO memory allow exceptions and NO mcp block.
        assert_eq!(
            serde_json::from_str::<Value>(&fields["CONFIG_JSON"]).unwrap(),
            json!({"permissions": [{"action": "*", "resource": "*", "effect": "deny"}]})
        );
        assert!(!fields["ARGS"].contains("--auto"));
        assert!(!fields["ARGS"].contains("--agent"));

        // Tool event during OpenCode Summary aborts immediately.
        let tool_oc = dir.path().join("opencode-tool");
        write_exec_script(
            &tool_oc,
            r#"#!/bin/sh
printf '%s\n' '{"type":"tool_use","part":{"tool":"bash","state":{"input":{"command":"ls"}}}}'
/bin/sleep 30
"#,
        );
        let mut spec = base_spec(AdapterKind::Opencode, RunPolicy::Summary);
        spec.config = json!({ "command": tool_oc });
        let handle = adapter(AdapterKind::Opencode)
            .unwrap()
            .start(spec)
            .await
            .unwrap();
        let (outcome, result_text, error) = run_to_finished(handle).await;
        assert_eq!(outcome, RunOutcome::Failed);
        assert!(result_text.is_none());
        assert_eq!(
            error.as_deref(),
            Some(summary_unsupported_message(AdapterKind::Opencode).as_str())
        );
    }

    #[cfg(unix)]
    fn parse_kv_report(path: &Path) -> BTreeMap<String, String> {
        let report = std::fs::read_to_string(path).unwrap();
        let mut fields = BTreeMap::new();
        for line in report.lines() {
            if let Some((k, v)) = line.split_once('=') {
                fields.insert(k.to_owned(), v.to_owned());
            }
        }
        fields
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn opencode_answer_only_sets_disable_project_config_and_private_permissions_config() {
        let dir = tempfile::tempdir().unwrap();
        let report_path = dir.path().join("opencode-report.txt");
        let standin = dir.path().join("opencode-standin");
        write_exec_script(
            &standin,
            &format!(
                r#"#!/bin/sh
OUT="{report}"
{{
  echo "DISABLE_PROJECT=${{OPENCODE_DISABLE_PROJECT_CONFIG:-UNSET}}"
  echo "XDG_CONFIG_HOME=${{XDG_CONFIG_HOME:-UNSET}}"
  echo "MCP_TOKEN=${{ZEROHEAD_MCP_TOKEN:-UNSET}}"
  echo "SESSION=${{ZEROHEAD_AGENT_SESSION:-UNSET}}"
  echo "CONFIG_JSON=$(/bin/cat "$XDG_CONFIG_HOME/opencode/opencode.json")"
  echo "ARGS=$*"
}} > "$OUT"
printf '%s\n' '{{"type":"text","part":{{"text":"hi"}}}}'
printf '%s\n' '{{"type":"step_finish","part":{{"tokens":{{"input":1,"output":1}}}}}}'
"#,
                report = report_path.display()
            ),
        );

        let mut spec = base_spec(AdapterKind::Opencode, RunPolicy::AnswerOnly);
        spec.system_append = None;
        spec.config = json!({ "command": standin, "auto_approve": false });
        spec.cwd = dir.path().to_path_buf();
        let mut handle = adapter(AdapterKind::Opencode)
            .unwrap()
            .start(spec)
            .await
            .unwrap();
        while handle.events.recv().await.is_some() {}

        let fields = parse_kv_report(&report_path);
        assert_eq!(fields["DISABLE_PROJECT"], "1");
        assert_ne!(fields["XDG_CONFIG_HOME"], "UNSET");
        assert_eq!(fields["MCP_TOKEN"], "UNSET");
        assert_eq!(fields["SESSION"], "UNSET");
        let cfg: Value = serde_json::from_str(&fields["CONFIG_JSON"]).unwrap();
        assert_eq!(
            cfg,
            json!({"permissions": [{"action": "*", "resource": "*", "effect": "deny"}]})
        );
        assert_eq!(
            fields["ARGS"],
            "run --standalone --format json Summarize this conversation."
        );

        let report_normal = dir.path().join("opencode-normal.txt");
        let standin_normal = dir.path().join("opencode-standin-normal");
        write_exec_script(
            &standin_normal,
            &format!(
                "#!/bin/sh\necho \"DISABLE_PROJECT=${{OPENCODE_DISABLE_PROJECT_CONFIG:-UNSET}}\" > \"{}\"\necho \"ARGS=$*\" >> \"{}\"\nprintf '%s\\n' '{{\"type\":\"text\",\"part\":{{\"text\":\"ok\"}}}}'\n",
                report_normal.display(),
                report_normal.display()
            ),
        );

        let mut normal_spec = base_spec(AdapterKind::Opencode, RunPolicy::Normal);
        normal_spec.agent_id = "standalone-chat:should-not-lock".into();
        normal_spec.system_append = None;
        normal_spec.config = json!({ "command": standin_normal });
        normal_spec.cwd = dir.path().to_path_buf();
        let mut handle = adapter(AdapterKind::Opencode)
            .unwrap()
            .start(normal_spec)
            .await
            .unwrap();
        while handle.events.recv().await.is_some() {}
        let normal_report = std::fs::read_to_string(&report_normal).unwrap();
        assert!(
            normal_report.contains("DISABLE_PROJECT=UNSET"),
            "{normal_report}"
        );
        assert!(normal_report.contains("--auto"), "{normal_report}");
    }

    #[test]
    fn normal_policy_is_unchanged_for_every_adapter() {
        let mut claude = base_spec(AdapterKind::ClaudeCode, RunPolicy::Normal);
        claude.agent_id = "standalone-chat:legacy-id".into();
        claude.system_append = None;
        assert_eq!(
            crate::claude_code::arguments_for_test(
                &claude,
                &crate::claude_code::parse_config_for_test(&json!(null)),
                None,
            ),
            [
                "-p",
                "--output-format",
                "stream-json",
                "--verbose",
                "--permission-mode",
                "bypassPermissions",
            ]
        );

        let mut codex = base_spec(AdapterKind::Codex, RunPolicy::Normal);
        codex.agent_id = "standalone-chat:legacy-id".into();
        codex.system_append = None;
        assert_eq!(
            crate::codex::arguments_for_test(
                &codex,
                &crate::codex::parse_config_for_test(&json!(null)),
            ),
            [
                "exec",
                "--json",
                "--color",
                "never",
                "--skip-git-repo-check",
                "-C",
                "/work/project",
                "--sandbox",
                "workspace-write",
                "-",
            ]
        );

        let mut opencode = base_spec(AdapterKind::Opencode, RunPolicy::Normal);
        opencode.agent_id = "standalone-chat:legacy-id".into();
        opencode.system_append = None;
        assert_eq!(
            crate::opencode::arguments_for_test(
                &opencode,
                &crate::opencode::parse_config_for_test(&json!(null)),
            ),
            [
                "run",
                "--standalone",
                "--format",
                "json",
                "--auto",
                "Summarize this conversation.",
            ]
        );

        let mut cursor = base_spec(AdapterKind::Cursor, RunPolicy::Normal);
        cursor.agent_id = "standalone-chat:legacy-id".into();
        cursor.system_append = None;
        assert_eq!(
            crate::cursor::arguments_for_test(
                &cursor,
                &crate::cursor::parse_config_for_test(&json!(null)),
            ),
            ["-p", "--output-format", "stream-json", "--force", "--trust"]
        );

        let mut agy = base_spec(AdapterKind::Antigravity, RunPolicy::Normal);
        agy.agent_id = "standalone-chat:legacy-id".into();
        agy.system_append = None;
        assert_eq!(
            crate::antigravity::arguments_for_test(
                &agy,
                &crate::antigravity::parse_config_for_test(&json!(null)),
            ),
            [
                "--input-format",
                "stream-json",
                "--output-format",
                "stream-json",
                "--mode",
                "auto",
                "--dangerously-skip-permissions",
            ]
        );

        let mut pi = base_spec(AdapterKind::Pi, RunPolicy::Normal);
        pi.agent_id = "standalone-chat:legacy-id".into();
        pi.system_append = None;
        assert_eq!(
            crate::pi::arguments_for_test(
                &pi,
                &crate::pi::parse_config_for_test(&json!(null)),
                Path::new("/tmp/pi-normal"),
            ),
            [
                "--mode",
                "json",
                "--agent-dir",
                "/tmp/pi-normal",
                "--no-mcp",
                "--",
                "Summarize this conversation.",
            ]
        );
    }

    #[test]
    fn standalone_chat_answer_only_matches_byte_identical_arguments_across_all_six_harnesses() {
        let mut claude = base_spec(AdapterKind::ClaudeCode, RunPolicy::AnswerOnly);
        claude.system_append = Some("Chat system.".into());
        assert_eq!(
            crate::claude_code::arguments_for_test(
                &claude,
                &crate::claude_code::parse_config_for_test(&json!({
                    "permission_mode": "plan",
                    "disallowed_tools": CLAUDE_ANSWER_ONLY_DISALLOWED_TOOLS,
                })),
                None,
            ),
            [
                "-p",
                "--output-format",
                "stream-json",
                "--verbose",
                "--permission-mode",
                "plan",
                "--append-system-prompt",
                "Chat system.",
                "--disallowedTools",
                "Bash,Edit,Write,NotebookEdit,MultiEdit,Read,Glob,Grep",
                "--strict-mcp-config",
            ]
        );

        let mut codex = base_spec(AdapterKind::Codex, RunPolicy::AnswerOnly);
        codex.system_append = Some("Chat system.".into());
        assert_eq!(
            crate::codex::arguments_for_test(
                &codex,
                &crate::codex::parse_config_for_test(&json!({
                    "sandbox": "read-only",
                    "bypass_approvals_and_sandbox": false,
                })),
            ),
            [
                "exec",
                "--ignore-user-config",
                "--json",
                "--color",
                "never",
                "--skip-git-repo-check",
                "-C",
                "/work/project",
                "--sandbox",
                "read-only",
                "-c",
                "features.shell_tool=false",
                "-",
            ]
        );

        let mut opencode = base_spec(AdapterKind::Opencode, RunPolicy::AnswerOnly);
        opencode.system_append = Some("Chat system.".into());
        assert_eq!(
            crate::opencode::arguments_for_test(
                &opencode,
                &crate::opencode::parse_config_for_test(&json!({"auto_approve": false})),
            ),
            [
                "run",
                "--standalone",
                "--format",
                "json",
                "# Additional instructions\n\nChat system.\n\n# Task\n\nSummarize this conversation.",
            ]
        );

        let mut cursor = base_spec(AdapterKind::Cursor, RunPolicy::AnswerOnly);
        cursor.system_append = Some("Chat system.".into());
        assert_eq!(
            crate::cursor::arguments_for_test(
                &cursor,
                &crate::cursor::parse_config_for_test(&json!({"allow_force": false})),
            ),
            ["-p", "--output-format", "stream-json", "--mode", "ask"]
        );

        let mut agy = base_spec(AdapterKind::Antigravity, RunPolicy::AnswerOnly);
        agy.system_append = Some("Chat system.".into());
        assert_eq!(
            crate::antigravity::arguments_for_test(
                &agy,
                &crate::antigravity::parse_config_for_test(&json!({
                    "mode": "plan",
                    "sandbox": true,
                    "skip_permissions": false,
                })),
            ),
            [
                "--input-format",
                "stream-json",
                "--output-format",
                "stream-json",
                "--mode",
                "plan",
                "--sandbox",
            ]
        );

        let mut pi = base_spec(AdapterKind::Pi, RunPolicy::AnswerOnly);
        pi.system_append = Some("Chat system.".into());
        assert_eq!(
            crate::pi::arguments_for_test(
                &pi,
                &crate::pi::parse_config_for_test(&json!({
                    "exclude_tools": PI_ANSWER_ONLY_EXCLUDED_TOOLS,
                })),
                Path::new("/tmp/pi-chat"),
            ),
            [
                "--mode",
                "json",
                "--exclude-tools",
                "bash,read,write,edit",
                "--append-system-prompt",
                "Chat system.",
                "--agent-dir",
                "/tmp/pi-chat",
                "--no-builtin-tools",
                "--no-approve",
                "--no-mcp",
                "--",
                "Summarize this conversation.",
            ]
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn pi_and_opencode_summary_reject_oversized_non_ascii_prompt_before_spawning() {
        let dir = tempfile::tempdir().unwrap();
        let good_pi = dir.path().join("pi-1.7.0");
        write_exec_script(
            &good_pi,
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo 1.7.0; exit 0; fi\necho SHOULD_NOT_RUN >&2\nexit 99\n",
        );
        let mut spec = base_spec(AdapterKind::Pi, RunPolicy::Summary);
        spec.config = json!({ "command": good_pi });
        spec.prompt = "日".repeat(6_667); // 20,001 UTF-8 bytes
        spec.system_append = None;
        let err = adapter(AdapterKind::Pi)
            .unwrap()
            .start(spec)
            .await
            .err()
            .unwrap();
        assert!(matches!(err, RunnerError::InvalidPrompt(_)), "{err:?}");

        let good_oc = dir.path().join("opencode-1");
        write_exec_script(&good_oc, "#!/bin/sh\necho SHOULD_NOT_RUN >&2\nexit 99\n");
        let mut spec = base_spec(AdapterKind::Opencode, RunPolicy::Summary);
        spec.config = json!({ "command": good_oc });
        spec.prompt = "日".repeat(6_667); // 20,001 UTF-8 bytes
        spec.system_append = None;
        let err = adapter(AdapterKind::Opencode)
            .unwrap()
            .start(spec)
            .await
            .err()
            .unwrap();
        assert!(matches!(err, RunnerError::InvalidPrompt(_)), "{err:?}");
    }

    #[test]
    fn a_codex_warning_is_not_a_tool() {
        let warning =
            r#"{"type":"item.completed","item":{"id":"i","type":"error","message":"old setting"}}"#;
        assert!(!raw_line_has_forbidden_activity(
            AdapterKind::Codex,
            warning
        ));
        for kind in [
            "command_execution",
            "file_change",
            "web_search",
            "something_new",
        ] {
            let line = format!(r#"{{"type":"item.started","item":{{"id":"i","type":"{kind}"}}}}"#);
            assert!(raw_line_has_forbidden_activity(AdapterKind::Codex, &line));
        }
    }
}
