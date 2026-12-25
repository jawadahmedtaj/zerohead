//! Safe local-only `whisper-cli` and GGML model installation under `<data dir>/voice/`.
//!
//! Guarantees:
//! - Never runs `sudo`, never edits shell profiles, and never executes `curl | sh`.
//! - Enforces HTTPS-only downloads (with test-only loopback override under `test-chat` / unit tests),
//!   strict archive and file size caps, zip-slip / tar-slip path checks, and GGML magic-byte
//!   verification before moving files into `<data dir>/voice/`.
//! - Honors [`CancellationToken`] throughout HTTP streaming, archive extraction, and Homebrew runs,
//!   cleaning up partial files and staging directories via RAII drop guards.

use std::collections::HashSet;
use std::fs::File;
use std::io::{Read as _, Write as _};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender};
use std::time::{Duration, Instant};

use flate2::read::GzDecoder;
use serde_json::Value;
use tar::Archive;
use tokio_util::sync::CancellationToken;
use zerohead_core::{
    VoiceBinaryInstallSupport, VoiceInstallPhase, VoiceInstallState, VoiceInstallTarget,
    VoiceModelPreset,
};

use crate::voice::{
    CommandError, apply_managed_library_env, find_binary_in_path_and_brew, open_private_file,
    probe_whisper_binary, resolve_whisper_binary, run_command_with_deadline,
    validate_ggml_model_file, watch_http_cancel,
};

/// Default GGML model preset downloaded when none is specified (`ggml-base.bin`).
pub const DEFAULT_MODEL_PRESET_ID: &str = "base";

/// Official Hugging Face repository for `whisper.cpp` GGML models.
pub const DEFAULT_MODEL_BASE_URL: &str =
    "https://huggingface.co/ggerganov/whisper.cpp/resolve/main";

/// Official GitHub Releases API endpoint for `ggml-org/whisper.cpp`.
pub const DEFAULT_GITHUB_RELEASES_URL: &str =
    "https://api.github.com/repos/ggml-org/whisper.cpp/releases?per_page=15";

/// Maximum GGML model download size (512 MiB).
const MAX_MODEL_DOWNLOAD_BYTES: u64 = 512 * 1024 * 1024;
/// Maximum prebuilt binary archive download size (100 MiB).
const MAX_BINARY_ARCHIVE_BYTES: u64 = 100 * 1024 * 1024;
/// Maximum total extracted bytes from a prebuilt binary archive (200 MiB).
const MAX_BINARY_EXTRACTED_BYTES: u64 = 200 * 1024 * 1024;
/// Maximum archive entries inspected in a prebuilt binary archive.
const MAX_ARCHIVE_ENTRIES: usize = 256;
/// Maximum GitHub Releases API JSON payload size (2 MiB).
const MAX_RELEASES_JSON_BYTES: u64 = 2 * 1024 * 1024;
/// Overall timeout for model downloads (15 minutes).
const MODEL_DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(15 * 60);
/// Overall timeout for binary archive downloads (10 minutes).
const BINARY_DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(10 * 60);
/// Overall timeout for `brew install whisper-cpp` (10 minutes).
const BREW_INSTALL_TIMEOUT: Duration = Duration::from_secs(10 * 60);
/// Minimum interval between progress notifications unless percent jumped significantly.
const PROGRESS_EMIT_INTERVAL: Duration = Duration::from_millis(200);

/// Platform-appropriate `whisper-cli` filename.
#[cfg(windows)]
pub const WHISPER_BINARY_NAME: &str = "whisper-cli.exe";
#[cfg(not(windows))]
pub const WHISPER_BINARY_NAME: &str = "whisper-cli";

/// Metadata for a selectable GGML model preset.
#[derive(Debug, Clone, Copy)]
pub struct ModelPresetSpec {
    pub id: &'static str,
    pub file_name: &'static str,
    pub label: &'static str,
    pub size_bytes: u64,
}

/// Curated official `ggerganov/whisper.cpp` GGML model presets.
pub const MODEL_PRESETS: &[ModelPresetSpec] = &[
    ModelPresetSpec {
        id: "base",
        file_name: "ggml-base.bin",
        label: "Base (multilingual)",
        size_bytes: 147_951_465,
    },
    ModelPresetSpec {
        id: "base.en",
        file_name: "ggml-base.en.bin",
        label: "Base (English)",
        size_bytes: 147_964_211,
    },
    ModelPresetSpec {
        id: "tiny.en",
        file_name: "ggml-tiny.en.bin",
        label: "Tiny (English)",
        size_bytes: 77_704_715,
    },
];

/// Overridable base URLs for installation (defaults point to official upstream HTTPS endpoints;
/// loopback HTTP overrides exist only in tests).
#[derive(Debug, Clone)]
pub struct InstallUrls {
    pub model_base_url: String,
    pub github_releases_url: String,
    pub allow_insecure_http: bool,
}

impl Default for InstallUrls {
    fn default() -> Self {
        Self {
            model_base_url: DEFAULT_MODEL_BASE_URL.to_owned(),
            github_releases_url: DEFAULT_GITHUB_RELEASES_URL.to_owned(),
            allow_insecure_http: false,
        }
    }
}

/// `<data dir>/voice/`
pub fn voice_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("voice")
}

/// `<data dir>/voice/bin/`
pub fn voice_bin_dir(data_dir: &Path) -> PathBuf {
    voice_dir(data_dir).join("bin")
}

/// `<data dir>/voice/models/`
pub fn voice_models_dir(data_dir: &Path) -> PathBuf {
    voice_dir(data_dir).join("models")
}

/// `<data dir>/voice/bin/whisper-cli[.exe]`
pub fn managed_whisper_binary_path(data_dir: &Path) -> PathBuf {
    voice_bin_dir(data_dir).join(WHISPER_BINARY_NAME)
}

/// Looks up a model preset by ID (`"base"`, `"base.en"`, `"tiny.en"`) or filename
/// (`"ggml-base.bin"`). Defaults to `"base"` when omitted or blank.
pub fn find_model_preset(raw: Option<&str>) -> Result<&'static ModelPresetSpec, String> {
    let key = raw
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_MODEL_PRESET_ID);
    MODEL_PRESETS
        .iter()
        .find(|p| p.id.eq_ignore_ascii_case(key) || p.file_name.eq_ignore_ascii_case(key))
        .ok_or_else(|| {
            let names: Vec<_> = MODEL_PRESETS.iter().map(|p| p.id).collect();
            format!(
                "unknown model preset `{key}`; choose one of: {}",
                names.join(", ")
            )
        })
}

/// Lists available model presets with whether each is already installed and valid in
/// `<data dir>/voice/models/`.
pub fn list_model_presets(data_dir: &Path) -> Vec<VoiceModelPreset> {
    let models_dir = voice_models_dir(data_dir);
    MODEL_PRESETS
        .iter()
        .map(|spec| {
            let path = models_dir.join(spec.file_name);
            let installed = validate_ggml_model_file(&path).is_ok();
            VoiceModelPreset {
                id: spec.id.to_owned(),
                file_name: spec.file_name.to_owned(),
                label: spec.label.to_owned(),
                size_bytes: spec.size_bytes,
                installed,
            }
        })
        .collect()
}

/// Returns whether this host supports automated `whisper-cli` installation, along with clear
/// copyable fallback instructions for the host platform.
pub fn detect_binary_install_support() -> VoiceBinaryInstallSupport {
    detect_binary_install_support_for(
        std::env::consts::OS,
        std::env::consts::ARCH,
        find_brew_binary().is_some(),
    )
}

pub(crate) fn detect_binary_install_support_for(
    os: &str,
    arch: &str,
    has_brew: bool,
) -> VoiceBinaryInstallSupport {
    match os {
        "windows" => match windows_release_asset_name(arch) {
            Some(_) => VoiceBinaryInstallSupport {
                automated: true,
                method: Some("github_release".into()),
                instructions: "Download whisper-bin-x64.zip from https://github.com/ggml-org/whisper.cpp/releases, extract whisper-cli.exe and its DLLs, then set Binary path and click Re-check.".into(),
            },
            None => VoiceBinaryInstallSupport {
                automated: false,
                method: None,
                instructions: "Build or download whisper-cli.exe from https://github.com/ggml-org/whisper.cpp/releases, then set Binary path and click Re-check.".into(),
            },
        },
        "macos" => {
            if has_brew {
                VoiceBinaryInstallSupport {
                    automated: true,
                    method: Some("homebrew".into()),
                    instructions: "brew install whisper-cpp".into(),
                }
            } else {
                VoiceBinaryInstallSupport {
                    automated: false,
                    method: None,
                    instructions: "brew install whisper-cpp".into(),
                }
            }
        }
        "linux" => {
            if has_brew {
                VoiceBinaryInstallSupport {
                    automated: true,
                    method: Some("homebrew".into()),
                    instructions: "brew install whisper-cpp".into(),
                }
            } else if linux_release_asset_name(arch).is_some() {
                VoiceBinaryInstallSupport {
                    automated: true,
                    method: Some("github_release".into()),
                    instructions: "Install Homebrew (`brew install whisper-cpp`) or build whisper-cli from https://github.com/ggml-org/whisper.cpp, then click Re-check.".into(),
                }
            } else {
                VoiceBinaryInstallSupport {
                    automated: false,
                    method: None,
                    instructions: "Build whisper-cli from https://github.com/ggml-org/whisper.cpp or install via your package manager, then set Binary path and click Re-check.".into(),
                }
            }
        }
        _ => VoiceBinaryInstallSupport {
            automated: false,
            method: None,
            instructions: "Build whisper-cli from https://github.com/ggml-org/whisper.cpp, then set Binary path and click Re-check.".into(),
        },
    }
}

fn windows_release_asset_name(arch: &str) -> Option<&'static str> {
    match arch {
        "x86_64" => Some("whisper-bin-x64.zip"),
        "aarch64" => Some("whisper-bin-win-cpu-arm64.zip"),
        _ => None,
    }
}

fn linux_release_asset_name(arch: &str) -> Option<&'static str> {
    match arch {
        "x86_64" => Some("whisper-bin-ubuntu-x64.tar.gz"),
        "aarch64" => Some("whisper-bin-ubuntu-arm64.tar.gz"),
        _ => None,
    }
}

pub(crate) fn find_brew_binary() -> Option<PathBuf> {
    find_binary_in_path_and_brew("brew")
}

#[derive(Debug)]
pub struct InstallFailure {
    pub message: String,
    pub instructions: Option<String>,
    pub cancelled: bool,
}

impl InstallFailure {
    fn failed(message: impl Into<String>, instructions: Option<String>) -> Self {
        Self {
            message: message.into(),
            instructions,
            cancelled: false,
        }
    }

    fn cancelled() -> Self {
        Self {
            message: "Voice install was cancelled.".into(),
            instructions: None,
            cancelled: true,
        }
    }
}

/// Runs the requested install (`Binary`, `Model`, or `Both`) synchronously on a blocking thread,
/// reporting live [`VoiceInstallState`] updates via `on_progress`.
pub fn run_install_blocking(
    data_dir: &Path,
    target: VoiceInstallTarget,
    model_preset: Option<&str>,
    urls: &InstallUrls,
    cancel: &CancellationToken,
    on_progress: &dyn Fn(VoiceInstallState),
) -> Result<String, InstallFailure> {
    if cancel.is_cancelled() {
        return Err(InstallFailure::cancelled());
    }

    let preset = match target {
        VoiceInstallTarget::Model | VoiceInstallTarget::Both => {
            Some(find_model_preset(model_preset).map_err(|m| InstallFailure::failed(m, None))?)
        }
        VoiceInstallTarget::Binary => None,
    };

    let mut completed_parts: Vec<String> = Vec::new();

    if matches!(
        target,
        VoiceInstallTarget::Binary | VoiceInstallTarget::Both
    ) {
        let bin_msg = install_binary(data_dir, target, urls, cancel, on_progress)?;
        completed_parts.push(bin_msg);
    }

    if let Some(spec) = preset {
        let model_msg = install_model(data_dir, target, spec, urls, cancel, on_progress)?;
        completed_parts.push(model_msg);
    }

    Ok(completed_parts.join(" "))
}

/// Downloads and validates a GGML model preset into `<data dir>/voice/models/<file_name>`.
pub fn install_model(
    data_dir: &Path,
    target: VoiceInstallTarget,
    preset: &ModelPresetSpec,
    urls: &InstallUrls,
    cancel: &CancellationToken,
    on_progress: &dyn Fn(VoiceInstallState),
) -> Result<String, InstallFailure> {
    if cancel.is_cancelled() {
        return Err(InstallFailure::cancelled());
    }
    let models_dir =
        ensure_managed_subdir(data_dir, "models").map_err(|m| InstallFailure::failed(m, None))?;

    let base = urls.model_base_url.trim_end_matches('/');
    let download_url = format!("{base}/{}", preset.file_name);
    validate_download_url(&download_url, urls.allow_insecure_http)
        .map_err(|m| InstallFailure::failed(m, None))?;

    on_progress(VoiceInstallState {
        phase: VoiceInstallPhase::Running,
        target: Some(target),
        step: Some(format!("Downloading {}…", preset.file_name)),
        downloaded_bytes: Some(0),
        total_bytes: Some(preset.size_bytes),
        percent: Some(0),
        message: None,
        instructions: None,
    });

    let part_path = temp_part_path(&models_dir, preset.file_name)
        .map_err(|m| InstallFailure::failed(m, None))?;
    let mut part_guard = TempFileGuard::new(part_path);

    let step_label = format!("Downloading {}…", preset.file_name);
    download_file_with_progress(
        &download_url,
        part_guard.path(),
        MAX_MODEL_DOWNLOAD_BYTES,
        Some(preset.size_bytes),
        MODEL_DOWNLOAD_TIMEOUT,
        urls.allow_insecure_http,
        cancel,
        |downloaded, total, percent| {
            on_progress(VoiceInstallState {
                phase: VoiceInstallPhase::Running,
                target: Some(target),
                step: Some(step_label.clone()),
                downloaded_bytes: Some(downloaded),
                total_bytes: total,
                percent,
                message: None,
                instructions: None,
            });
        },
    )?;

    on_progress(VoiceInstallState {
        phase: VoiceInstallPhase::Running,
        target: Some(target),
        step: Some(format!("Verifying {}…", preset.file_name)),
        downloaded_bytes: Some(preset.size_bytes),
        total_bytes: Some(preset.size_bytes),
        percent: Some(100),
        message: None,
        instructions: None,
    });

    validate_ggml_model_file(part_guard.path()).map_err(|reason| {
        InstallFailure::failed(
            format!(
                "Downloaded `{}` failed GGML validation: {reason}",
                preset.file_name
            ),
            None,
        )
    })?;

    let dest_path = models_dir.join(preset.file_name);
    atomic_replace_file(part_guard.path(), &dest_path)
        .map_err(|m| InstallFailure::failed(m, None))?;
    part_guard.disarm();

    Ok(format!(
        "Downloaded {} into Zerohead's voice folder.",
        preset.file_name
    ))
}

/// Installs `whisper-cli` via Homebrew (when available on macOS/Linux) or the official
/// `ggml-org/whisper.cpp` prebuilt release archive (Windows / Linux without Homebrew).
pub fn install_binary(
    data_dir: &Path,
    target: VoiceInstallTarget,
    urls: &InstallUrls,
    cancel: &CancellationToken,
    on_progress: &dyn Fn(VoiceInstallState),
) -> Result<String, InstallFailure> {
    if cancel.is_cancelled() {
        return Err(InstallFailure::cancelled());
    }
    let support = detect_binary_install_support();
    if !support.automated {
        return Err(InstallFailure::failed(
            "Automated whisper-cli installation is not available on this system.",
            Some(support.instructions),
        ));
    }

    match support.method.as_deref() {
        Some("homebrew") => install_binary_via_homebrew(
            data_dir,
            target,
            &support.instructions,
            cancel,
            on_progress,
        ),
        Some("github_release") => install_binary_via_release(
            data_dir,
            target,
            urls,
            &support.instructions,
            cancel,
            on_progress,
        ),
        _ => Err(InstallFailure::failed(
            "Automated whisper-cli installation is not available on this system.",
            Some(support.instructions),
        )),
    }
}

fn install_binary_via_homebrew(
    data_dir: &Path,
    target: VoiceInstallTarget,
    instructions: &str,
    cancel: &CancellationToken,
    on_progress: &dyn Fn(VoiceInstallState),
) -> Result<String, InstallFailure> {
    let Some(brew) = find_brew_binary() else {
        return Err(InstallFailure::failed(
            "Homebrew (`brew`) was not found.",
            Some(instructions.to_owned()),
        ));
    };

    on_progress(VoiceInstallState {
        phase: VoiceInstallPhase::Running,
        target: Some(target),
        step: Some("Installing whisper-cpp with Homebrew…".into()),
        downloaded_bytes: None,
        total_bytes: None,
        percent: None,
        message: None,
        instructions: None,
    });

    let mut cmd = Command::new(&brew);
    cmd.arg("install")
        .arg("whisper-cpp")
        .env("HOMEBREW_NO_AUTO_UPDATE", "1")
        .env("HOMEBREW_NO_ENV_HINTS", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let deadline = Instant::now() + BREW_INSTALL_TIMEOUT;
    let output = run_command_with_deadline(cmd, deadline, cancel, "brew install whisper-cpp")
        .map_err(|err| match err {
            CommandError::Cancelled => InstallFailure::cancelled(),
            CommandError::NotFound => InstallFailure::failed(
                "Homebrew (`brew`) could not be started.",
                Some(instructions.to_owned()),
            ),
            CommandError::TimedOut(m) | CommandError::Other(m) => {
                InstallFailure::failed(m, Some(instructions.to_owned()))
            }
        })?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("brew exited with an error")
            .trim();
        return Err(InstallFailure::failed(
            format!("Homebrew install failed: {detail}"),
            Some(instructions.to_owned()),
        ));
    }

    on_progress(VoiceInstallState {
        phase: VoiceInstallPhase::Running,
        target: Some(target),
        step: Some("Verifying whisper-cli…".into()),
        downloaded_bytes: None,
        total_bytes: None,
        percent: None,
        message: None,
        instructions: None,
    });

    let Some((resolved, _)) = resolve_whisper_binary(data_dir, None) else {
        return Err(InstallFailure::failed(
            "Homebrew finished, but `whisper-cli` was not found in PATH or Homebrew bin directories.",
            Some(instructions.to_owned()),
        ));
    };
    probe_whisper_binary(&resolved, data_dir, cancel)
        .map_err(|msg| InstallFailure::failed(msg, Some(instructions.to_owned())))?;

    Ok(format!("Installed whisper-cli at {}.", resolved.display()))
}

fn install_binary_via_release(
    data_dir: &Path,
    target: VoiceInstallTarget,
    urls: &InstallUrls,
    instructions: &str,
    cancel: &CancellationToken,
    on_progress: &dyn Fn(VoiceInstallState),
) -> Result<String, InstallFailure> {
    let asset_name = match std::env::consts::OS {
        "windows" => windows_release_asset_name(std::env::consts::ARCH),
        "linux" => linux_release_asset_name(std::env::consts::ARCH),
        _ => None,
    }
    .ok_or_else(|| {
        InstallFailure::failed(
            "No official prebuilt whisper-cli archive is available for this platform.",
            Some(instructions.to_owned()),
        )
    })?;

    on_progress(VoiceInstallState {
        phase: VoiceInstallPhase::Running,
        target: Some(target),
        step: Some("Checking official whisper.cpp releases…".into()),
        downloaded_bytes: None,
        total_bytes: None,
        percent: None,
        message: None,
        instructions: None,
    });

    let (asset_url, asset_size) = find_release_asset(
        &urls.github_releases_url,
        asset_name,
        urls.allow_insecure_http,
        cancel,
    )
    .map_err(|e| {
        if e.cancelled {
            e
        } else {
            InstallFailure::failed(e.message, Some(instructions.to_owned()))
        }
    })?;

    let root_voice = ensure_voice_root(data_dir)
        .map_err(|m| InstallFailure::failed(m, Some(instructions.to_owned())))?;
    let archive_path = temp_part_path(&root_voice, asset_name)
        .map_err(|m| InstallFailure::failed(m, Some(instructions.to_owned())))?;
    let archive_guard = TempFileGuard::new(archive_path);

    let step_label = format!("Downloading {asset_name}…");
    on_progress(VoiceInstallState {
        phase: VoiceInstallPhase::Running,
        target: Some(target),
        step: Some(step_label.clone()),
        downloaded_bytes: Some(0),
        total_bytes: asset_size,
        percent: Some(0),
        message: None,
        instructions: None,
    });

    download_file_with_progress(
        &asset_url,
        archive_guard.path(),
        MAX_BINARY_ARCHIVE_BYTES,
        asset_size,
        BINARY_DOWNLOAD_TIMEOUT,
        urls.allow_insecure_http,
        cancel,
        |downloaded, total, percent| {
            on_progress(VoiceInstallState {
                phase: VoiceInstallPhase::Running,
                target: Some(target),
                step: Some(step_label.clone()),
                downloaded_bytes: Some(downloaded),
                total_bytes: total,
                percent,
                message: None,
                instructions: None,
            });
        },
    )
    .map_err(|e| {
        if e.cancelled {
            e
        } else {
            InstallFailure::failed(e.message, Some(instructions.to_owned()))
        }
    })?;

    on_progress(VoiceInstallState {
        phase: VoiceInstallPhase::Running,
        target: Some(target),
        step: Some(format!("Extracting {asset_name}…")),
        downloaded_bytes: asset_size,
        total_bytes: asset_size,
        percent: Some(100),
        message: None,
        instructions: None,
    });

    let staging_dir = make_staging_dir(&root_voice)
        .map_err(|m| InstallFailure::failed(m, Some(instructions.to_owned())))?;
    let mut staging_guard = TempDirGuard::new(staging_dir);

    let extracted_bin = if asset_name.ends_with(".zip") {
        extract_whisper_zip(archive_guard.path(), staging_guard.path())
    } else if asset_name.ends_with(".tar.gz") {
        extract_whisper_targz(archive_guard.path(), staging_guard.path())
    } else {
        Err(format!("unsupported archive format `{asset_name}`"))
    }
    .map_err(|m| InstallFailure::failed(m, Some(instructions.to_owned())))?;

    // Verify the extracted binary actually executes on this host (catches glibc / DLL mismatches).
    on_progress(VoiceInstallState {
        phase: VoiceInstallPhase::Running,
        target: Some(target),
        step: Some("Verifying whisper-cli…".into()),
        downloaded_bytes: None,
        total_bytes: None,
        percent: None,
        message: None,
        instructions: None,
    });
    probe_staged_binary(&extracted_bin, staging_guard.path(), cancel).map_err(|msg| {
        InstallFailure::failed(
            format!("Downloaded binary could not run on this system: {msg}"),
            Some(instructions.to_owned()),
        )
    })?;

    let final_bin_dir = voice_bin_dir(data_dir);
    swap_directory(staging_guard.path(), &final_bin_dir)
        .map_err(|m| InstallFailure::failed(m, Some(instructions.to_owned())))?;
    staging_guard.disarm();

    let installed = final_bin_dir.join(WHISPER_BINARY_NAME);
    Ok(format!(
        "Installed whisper-cli into {}.",
        installed.display()
    ))
}

fn probe_staged_binary(
    binary: &Path,
    staging_dir: &Path,
    cancel: &CancellationToken,
) -> Result<(), String> {
    let mut cmd = Command::new(binary);
    cmd.arg("--help")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    apply_managed_library_env(&mut cmd, staging_dir);
    let deadline = Instant::now() + Duration::from_secs(10);
    match run_command_with_deadline(cmd, deadline, cancel, "whisper-cli verification") {
        Ok(out) if out.status.success() => Ok(()),
        Ok(out) => {
            let stderr = String::from_utf8_lossy(&out.stderr);
            let msg = stderr.trim();
            if msg.is_empty() {
                Err(format!("exited with status {}", out.status))
            } else {
                Err(msg.to_owned())
            }
        }
        Err(CommandError::Cancelled) => Err("cancelled".into()),
        Err(CommandError::NotFound) => Err("binary was not found after extraction".into()),
        Err(CommandError::TimedOut(m) | CommandError::Other(m)) => Err(m),
    }
}

/// Queries the GitHub Releases API JSON and returns the first non-draft release asset URL and size
/// matching `asset_name`.
pub(crate) fn find_release_asset(
    releases_url: &str,
    asset_name: &str,
    allow_insecure_http: bool,
    cancel: &CancellationToken,
) -> Result<(String, Option<u64>), InstallFailure> {
    validate_download_url(releases_url, allow_insecure_http)
        .map_err(|m| InstallFailure::failed(m, None))?;
    let fetch = Fetch::start(
        releases_url,
        Some("application/vnd.github+json"),
        Duration::from_secs(30),
        allow_insecure_http,
        cancel,
    )?;
    let (status, _) = fetch
        .head()
        .map_err(|e| e.into_failure("Could not query whisper.cpp releases"))?;
    if !(200..300).contains(&status) {
        return Err(InstallFailure::failed(
            format!("GitHub Releases returned HTTP {status}."),
            None,
        ));
    }
    let mut buf = Vec::new();
    while let Some(bytes) = fetch
        .bytes()
        .map_err(|e| e.into_failure("Could not read releases response"))?
    {
        buf.extend_from_slice(&bytes);
        if buf.len() as u64 > MAX_RELEASES_JSON_BYTES {
            break;
        }
    }
    if buf.len() as u64 > MAX_RELEASES_JSON_BYTES {
        return Err(InstallFailure::failed(
            "GitHub Releases response exceeded size limit.",
            None,
        ));
    }
    let parsed: Value = serde_json::from_slice(&buf)
        .map_err(|e| InstallFailure::failed(format!("Invalid releases JSON: {e}"), None))?;

    let releases: Vec<&Value> = if let Some(arr) = parsed.as_array() {
        arr.iter().collect()
    } else if parsed.is_object() {
        vec![&parsed]
    } else {
        Vec::new()
    };

    for release in releases {
        if release.get("draft").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let Some(assets) = release.get("assets").and_then(Value::as_array) else {
            continue;
        };
        for asset in assets {
            let name = asset.get("name").and_then(Value::as_str);
            if name != Some(asset_name) {
                continue;
            }
            let Some(url) = asset.get("browser_download_url").and_then(Value::as_str) else {
                continue;
            };
            validate_release_asset_url(url, allow_insecure_http)
                .map_err(|m| InstallFailure::failed(m, None))?;
            let size = asset.get("size").and_then(Value::as_u64);
            if let Some(sz) = size
                && sz > MAX_BINARY_ARCHIVE_BYTES
            {
                return Err(InstallFailure::failed(
                    format!("Release asset `{asset_name}` exceeds size limit."),
                    None,
                ));
            }
            return Ok((url.to_owned(), size));
        }
    }

    Err(InstallFailure::failed(
        format!("Could not find `{asset_name}` in recent official whisper.cpp releases."),
        None,
    ))
}

#[allow(clippy::too_many_arguments)]
fn download_file_with_progress(
    url: &str,
    dest: &Path,
    max_bytes: u64,
    fallback_total: Option<u64>,
    timeout: Duration,
    allow_insecure_http: bool,
    cancel: &CancellationToken,
    on_progress: impl Fn(u64, Option<u64>, Option<u8>),
) -> Result<(), InstallFailure> {
    let fetch = Fetch::start(url, None, timeout, allow_insecure_http, cancel)?;
    let (status, header_len) = fetch
        .head()
        .map_err(|e| e.into_failure("Download failed"))?;
    if !(200..300).contains(&status) {
        return Err(InstallFailure::failed(
            format!("Download returned HTTP {status}."),
            None,
        ));
    }
    if let Some(len) = header_len
        && len > max_bytes
    {
        return Err(InstallFailure::failed(
            format!("Remote file size ({len} bytes) exceeds safety limit."),
            None,
        ));
    }
    let total = header_len.or(fallback_total).filter(|&n| n > 0);

    let mut file =
        open_private_file(dest).map_err(|e| InstallFailure::failed(e.to_string(), None))?;
    let mut downloaded: u64 = 0;
    let mut last_emit = Instant::now();
    let mut last_pct: Option<u8> = Some(0);

    while let Some(bytes) = fetch
        .bytes()
        .map_err(|e| e.into_failure("Download interrupted"))?
    {
        downloaded = downloaded.saturating_add(bytes.len() as u64);
        if downloaded > max_bytes {
            return Err(InstallFailure::failed(
                "Download exceeded safety size limit.",
                None,
            ));
        }
        file.write_all(&bytes)
            .map_err(|e| InstallFailure::failed(format!("Could not write download: {e}"), None))?;

        let pct = total.map(|t| ((downloaded.saturating_mul(100)) / t).min(100) as u8);
        let pct_jumped = match (pct, last_pct) {
            (Some(a), Some(b)) => a >= b.saturating_add(2),
            _ => false,
        };
        if last_emit.elapsed() >= PROGRESS_EMIT_INTERVAL || pct_jumped {
            on_progress(downloaded, total, pct);
            last_emit = Instant::now();
            last_pct = pct;
        }
    }

    if cancel.is_cancelled() {
        return Err(InstallFailure::cancelled());
    }
    if downloaded == 0 {
        return Err(InstallFailure::failed("Downloaded file was empty.", None));
    }
    file.flush()
        .and_then(|()| file.sync_all())
        .map_err(|e| InstallFailure::failed(format!("Could not flush download: {e}"), None))?;
    on_progress(downloaded, total.or(Some(downloaded)), Some(100));
    Ok(())
}

/// Safely extracts `whisper-cli.exe` (or `whisper-cli`) plus co-located runtime `.dll` files from
/// a `.zip` archive into `dest_dir`, enforcing zip-slip protection, entry caps, and size limits.
pub(crate) fn extract_whisper_zip(zip_path: &Path, dest_dir: &Path) -> Result<PathBuf, String> {
    let file = File::open(zip_path).map_err(|e| format!("could not open zip archive: {e}"))?;
    let mut archive =
        zip::ZipArchive::new(file).map_err(|e| format!("invalid zip archive: {e}"))?;
    if archive.len() > MAX_ARCHIVE_ENTRIES {
        return Err(format!(
            "zip archive contains too many entries ({})",
            archive.len()
        ));
    }

    // First pass: validate every entry path against zip-slip and locate the whisper-cli executable.
    let mut binary_entry: Option<(usize, PathBuf, String)> = None;
    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|e| format!("could not read zip entry {i}: {e}"))?;
        let raw_name = entry
            .name()
            .map_err(|e| format!("invalid zip entry name at index {i}: {e}"))?
            .into_owned();
        if raw_name.contains('\0') {
            return Err("zip entry contains NUL byte".into());
        }
        let Some(safe_rel) = entry.enclosed_name() else {
            return Err(format!(
                "zip entry escapes extraction directory: `{raw_name}`"
            ));
        };
        if entry.is_symlink() {
            return Err(format!(
                "zip archive contains disallowed symlink `{raw_name}`"
            ));
        }
        if entry.is_dir() {
            continue;
        }
        let Some(fname) = safe_rel.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if fname.eq_ignore_ascii_case("whisper-cli.exe") || fname == "whisper-cli" {
            let parent = safe_rel.parent().map(Path::to_path_buf).unwrap_or_default();
            binary_entry = Some((i, parent, fname.to_owned()));
        }
    }

    let (_, bin_parent, bin_fname) = binary_entry.ok_or_else(|| {
        "zip archive did not contain `whisper-cli.exe` or `whisper-cli`".to_owned()
    })?;

    // Second pass: extract the binary and co-located `.dll` files into `dest_dir`.
    let mut total_written: u64 = 0;
    let mut seen_names: HashSet<String> = HashSet::new();
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| format!("could not read zip entry {i}: {e}"))?;
        if entry.is_dir() {
            continue;
        }
        let Some(safe_rel) = entry.enclosed_name() else {
            return Err("zip entry escaped extraction directory".into());
        };
        let parent = safe_rel.parent().map(Path::to_path_buf).unwrap_or_default();
        if parent != bin_parent {
            continue;
        }
        let Some(fname) = safe_rel.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let lower = fname.to_ascii_lowercase();
        let wanted =
            lower == "whisper-cli.exe" || fname == "whisper-cli" || lower.ends_with(".dll");
        if !wanted {
            continue;
        }
        validate_single_filename(fname)?;
        if !seen_names.insert(lower) {
            return Err(format!("duplicate file `{fname}` in zip archive"));
        }
        let out_path = dest_dir.join(fname);
        let remaining = MAX_BINARY_EXTRACTED_BYTES.saturating_sub(total_written);
        let written = copy_bounded(&mut entry, &out_path, remaining)?;
        total_written = total_written.saturating_add(written);
        set_executable_if_unix(&out_path)?;
    }

    Ok(dest_dir.join(bin_fname))
}

/// Safely extracts `whisper-cli` plus co-located `libwhisper.so*` / `libggml*.so*` shared
/// libraries (and safe relative single-segment symlinks between them) from a `.tar.gz` archive.
pub(crate) fn extract_whisper_targz(tar_path: &Path, dest_dir: &Path) -> Result<PathBuf, String> {
    let file = File::open(tar_path).map_err(|e| format!("could not open tar.gz archive: {e}"))?;
    let mut archive = Archive::new(GzDecoder::new(file));

    let mut total_written: u64 = 0;
    let mut entry_count: usize = 0;
    let mut seen_names: HashSet<String> = HashSet::new();
    let mut found_bin = false;

    let entries = archive
        .entries()
        .map_err(|e| format!("invalid tar.gz archive: {e}"))?;
    for entry_res in entries {
        entry_count += 1;
        if entry_count > MAX_ARCHIVE_ENTRIES {
            return Err(format!(
                "tar.gz archive exceeds {MAX_ARCHIVE_ENTRIES} entries"
            ));
        }
        let mut entry = entry_res.map_err(|e| format!("could not read tar entry: {e}"))?;
        let path = entry
            .path()
            .map_err(|e| format!("invalid path in tar entry: {e}"))?
            .into_owned();
        validate_safe_rel_path(&path)?;

        let entry_type = entry.header().entry_type();
        if entry_type.is_dir() {
            continue;
        }
        let Some(fname) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let is_bin = fname == "whisper-cli";
        let is_shared_lib = is_whisper_shared_lib(fname);
        if !is_bin && !is_shared_lib {
            continue;
        }
        validate_single_filename(fname)?;
        if !seen_names.insert(fname.to_owned()) {
            return Err(format!("duplicate file `{fname}` in tar.gz archive"));
        }

        let out_path = dest_dir.join(fname);
        if entry_type.is_file() {
            let remaining = MAX_BINARY_EXTRACTED_BYTES.saturating_sub(total_written);
            let written = copy_bounded(&mut entry, &out_path, remaining)?;
            total_written = total_written.saturating_add(written);
            set_executable_if_unix(&out_path)?;
            if is_bin {
                found_bin = true;
            }
        } else if entry_type.is_symlink() && is_shared_lib {
            let link_target = entry
                .link_name()
                .map_err(|e| format!("could not read symlink target: {e}"))?
                .ok_or_else(|| format!("symlink `{fname}` missing target"))?;
            let target_str = link_target
                .to_str()
                .ok_or_else(|| format!("non-UTF-8 symlink target for `{fname}`"))?;
            // Only allow safe single-filename relative symlinks (e.g. `libwhisper.so.1 -> libwhisper.so.1.9.6`).
            validate_single_filename(target_str)?;
            if !is_whisper_shared_lib(target_str) {
                return Err(format!(
                    "disallowed symlink target `{target_str}` for `{fname}`"
                ));
            }
            #[cfg(unix)]
            {
                std::os::unix::fs::symlink(target_str, &out_path)
                    .map_err(|e| format!("could not create symlink `{fname}`: {e}"))?;
            }
            #[cfg(not(unix))]
            {
                let _ = out_path;
            }
        } else {
            return Err(format!("unsupported tar entry type for `{fname}`"));
        }
    }

    if !found_bin {
        return Err("tar.gz archive did not contain `whisper-cli`".into());
    }
    Ok(dest_dir.join("whisper-cli"))
}

fn is_whisper_shared_lib(fname: &str) -> bool {
    (fname.starts_with("libwhisper.so") || fname.starts_with("libggml"))
        && fname.contains(".so")
        && !fname.contains('/')
        && !fname.contains('\\')
}

fn validate_safe_rel_path(path: &Path) -> Result<(), String> {
    if path.as_os_str().to_string_lossy().contains('\0') {
        return Err("archive entry path contains NUL byte".into());
    }
    for comp in path.components() {
        match comp {
            Component::Normal(_) | Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(format!(
                    "archive entry escapes extraction directory: `{}`",
                    path.display()
                ));
            }
        }
    }
    Ok(())
}

fn validate_single_filename(name: &str) -> Result<(), String> {
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.contains('/')
        || name.contains('\\')
        || name.contains('\0')
    {
        return Err(format!("unsafe archive filename `{name}`"));
    }
    Ok(())
}

fn copy_bounded(
    reader: &mut dyn std::io::Read,
    out_path: &Path,
    max_bytes: u64,
) -> Result<u64, String> {
    let mut out = File::create(out_path)
        .map_err(|e| format!("could not create `{}`: {e}", out_path.display()))?;
    let mut limited = reader.take(max_bytes.saturating_add(1));
    let written = std::io::copy(&mut limited, &mut out)
        .map_err(|e| format!("could not extract `{}`: {e}", out_path.display()))?;
    if written > max_bytes {
        return Err("extracted archive exceeded safety size limit".into());
    }
    out.flush()
        .map_err(|e| format!("could not flush `{}`: {e}", out_path.display()))?;
    Ok(written)
}

#[cfg(unix)]
fn set_executable_if_unix(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).map_err(|e| {
        format!(
            "could not set executable permission on `{}`: {e}",
            path.display()
        )
    })
}

#[cfg(not(unix))]
fn set_executable_if_unix(_path: &Path) -> Result<(), String> {
    Ok(())
}

/// Why a [`Fetch`] gave no answer.
enum FetchError {
    Cancelled,
    Failed(String),
}

impl FetchError {
    fn into_failure(self, what: &str) -> InstallFailure {
        match self {
            Self::Cancelled => InstallFailure::cancelled(),
            Self::Failed(why) => InstallFailure::failed(format!("{what}: {why}"), None),
        }
    }
}

enum Piece {
    Head { status: u16, length: Option<u64> },
    Bytes(Vec<u8>),
    End,
}

/// One GET, read on a thread of its own: closing the socket does not wake a read that waits on
/// Windows, and the owner who cancels must not wait for the other side. A thread left behind ends
/// when its read returns, at the latest after `timeout`.
struct Fetch {
    pieces: Receiver<Result<Piece, String>>,
    /// Cancelled with the caller's token, and when this is dropped.
    stop: CancellationToken,
}

impl Drop for Fetch {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

impl Fetch {
    fn start(
        url: &str,
        accept: Option<&'static str>,
        timeout: Duration,
        allow_insecure_http: bool,
        cancel: &CancellationToken,
    ) -> Result<Self, InstallFailure> {
        let (send, pieces) = std::sync::mpsc::sync_channel(4);
        let stop = cancel.child_token();
        let (url, stopped) = (url.to_owned(), stop.clone());
        std::thread::Builder::new()
            .name("voice-download".into())
            .spawn(move || {
                let agent = build_install_agent(timeout, allow_insecure_http, 5);
                let _guard = watch_http_cancel(&agent, &stopped);
                if let Err(why) = Self::read(&agent, &url, accept, &send) {
                    let _ = send.send(Err(why));
                }
            })
            .map_err(|e| InstallFailure::failed(format!("Download could not start: {e}"), None))?;
        Ok(Self { pieces, stop })
    }

    /// Sends every piece of the answer, and stops when nobody listens any more.
    fn read(
        agent: &ureq::Agent,
        url: &str,
        accept: Option<&str>,
        send: &SyncSender<Result<Piece, String>>,
    ) -> Result<(), String> {
        let mut request = agent.get(url).header(
            "User-Agent",
            concat!("zerohead/", env!("CARGO_PKG_VERSION")),
        );
        if let Some(accept) = accept {
            request = request.header("Accept", accept);
        }
        let mut resp = request.call().map_err(|e| e.to_string())?;
        let length = resp
            .headers()
            .get("content-length")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.trim().parse::<u64>().ok());
        let status = resp.status().as_u16();
        if send.send(Ok(Piece::Head { status, length })).is_err() {
            return Ok(());
        }
        let mut reader = resp.body_mut().as_reader();
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            let n = reader.read(&mut buf).map_err(|e| e.to_string())?;
            let piece = if n == 0 {
                Piece::End
            } else {
                Piece::Bytes(buf[..n].to_vec())
            };
            if send.send(Ok(piece)).is_err() || n == 0 {
                return Ok(());
            }
        }
    }

    fn next(&self) -> Result<Piece, FetchError> {
        loop {
            let piece = self.pieces.recv_timeout(Duration::from_millis(25));
            if self.stop.is_cancelled() {
                return Err(FetchError::Cancelled);
            }
            match piece {
                Ok(piece) => return piece.map_err(FetchError::Failed),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(FetchError::Failed("it stopped".into()));
                }
            }
        }
    }

    /// The status and the announced length. Comes before [`Self::bytes`].
    fn head(&self) -> Result<(u16, Option<u64>), FetchError> {
        match self.next()? {
            Piece::Head { status, length } => Ok((status, length)),
            Piece::Bytes(_) | Piece::End => Err(FetchError::Failed("no answer".into())),
        }
    }

    /// The next bytes, or `None` at the end.
    fn bytes(&self) -> Result<Option<Vec<u8>>, FetchError> {
        match self.next()? {
            Piece::Bytes(bytes) => Ok(Some(bytes)),
            Piece::Head { .. } | Piece::End => Ok(None),
        }
    }
}

fn build_install_agent(
    timeout: Duration,
    allow_insecure_http: bool,
    max_redirects: u32,
) -> ureq::Agent {
    let phase = timeout.min(Duration::from_secs(15));
    let builder = ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .timeout_resolve(Some(phase))
        .timeout_connect(Some(phase))
        .http_status_as_error(false)
        .max_redirects(max_redirects);
    let builder = if allow_insecure_http {
        builder
    } else {
        builder.https_only(true)
    };
    builder.build().new_agent()
}

fn validate_download_url(raw: &str, allow_insecure_http: bool) -> Result<(), String> {
    let parsed = url::Url::parse(raw).map_err(|_| "invalid download URL".to_owned())?;
    if parsed.scheme() == "https" {
        if parsed.host_str().is_none_or(str::is_empty) {
            return Err("download URL missing host".into());
        }
        return Ok(());
    }
    if allow_insecure_http && parsed.scheme() == "http" && is_loopback_url(&parsed) {
        return Ok(());
    }
    Err("download URL must use https://".into())
}

fn validate_release_asset_url(raw: &str, allow_insecure_http: bool) -> Result<(), String> {
    validate_download_url(raw, allow_insecure_http)?;
    let parsed = url::Url::parse(raw).map_err(|_| "invalid release asset URL".to_owned())?;
    if allow_insecure_http && is_loopback_url(&parsed) {
        return Ok(());
    }
    let host = parsed.host_str().unwrap_or("");
    if host == "github.com"
        || host.ends_with(".githubusercontent.com")
        || host == "objects.githubusercontent.com"
    {
        return Ok(());
    }
    Err(format!(
        "refusing release asset from unexpected host `{host}`"
    ))
}

fn is_loopback_url(parsed: &url::Url) -> bool {
    match parsed.host() {
        Some(url::Host::Domain(h)) => h == "localhost",
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

fn ensure_voice_root(data_dir: &Path) -> Result<PathBuf, String> {
    let root = voice_dir(data_dir);
    ensure_real_dir(&root)?;
    Ok(root)
}

fn ensure_managed_subdir(data_dir: &Path, sub: &str) -> Result<PathBuf, String> {
    let root = ensure_voice_root(data_dir)?;
    let dir = root.join(sub);
    ensure_real_dir(&dir)?;
    Ok(dir)
}

fn ensure_real_dir(dir: &Path) -> Result<(), String> {
    match std::fs::symlink_metadata(dir) {
        Ok(meta) => {
            if !meta.is_dir() || meta.file_type().is_symlink() {
                return Err(format!(
                    "`{}` is not a real directory (symlinks are not allowed)",
                    dir.display()
                ));
            }
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            std::fs::create_dir_all(dir)
                .map_err(|e| format!("could not create `{}`: {e}", dir.display()))?;
            let meta = std::fs::symlink_metadata(dir)
                .map_err(|e| format!("could not verify `{}`: {e}", dir.display()))?;
            if !meta.is_dir() || meta.file_type().is_symlink() {
                return Err(format!("`{}` is not a real directory", dir.display()));
            }
            Ok(())
        }
        Err(e) => Err(format!("could not inspect `{}`: {e}", dir.display())),
    }
}

fn random_hex(n: usize) -> Result<String, String> {
    let mut bytes = vec![0u8; n];
    getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

fn temp_part_path(dir: &Path, label: &str) -> Result<PathBuf, String> {
    let rand = random_hex(8)?;
    let safe: String = label
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        .take(48)
        .collect();
    Ok(dir.join(format!(".{safe}.{rand}.part")))
}

fn make_staging_dir(root: &Path) -> Result<PathBuf, String> {
    let rand = random_hex(8)?;
    let dir = root.join(format!(".bin-staging-{rand}"));
    std::fs::create_dir(&dir)
        .map_err(|e| format!("could not create staging dir `{}`: {e}", dir.display()))?;
    Ok(dir)
}

fn atomic_replace_file(src: &Path, dest: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        if dest.exists() {
            let backup = dest.with_extension("old");
            let _ = std::fs::remove_file(&backup);
            std::fs::rename(dest, &backup)
                .map_err(|e| format!("could not move old file aside: {e}"))?;
            if let Err(e) = std::fs::rename(src, dest) {
                let _ = std::fs::rename(&backup, dest);
                return Err(format!("could not move file into place: {e}"));
            }
            let _ = std::fs::remove_file(&backup);
            return Ok(());
        }
    }
    std::fs::rename(src, dest)
        .map_err(|e| format!("could not move file into `{}`: {e}", dest.display()))
}

fn swap_directory(staging: &Path, final_dir: &Path) -> Result<(), String> {
    if final_dir.exists() {
        let meta = std::fs::symlink_metadata(final_dir)
            .map_err(|e| format!("could not inspect `{}`: {e}", final_dir.display()))?;
        if meta.file_type().is_symlink() {
            return Err(format!(
                "refusing to replace symlink at `{}`",
                final_dir.display()
            ));
        }
        let rand = random_hex(6)?;
        let backup = final_dir.with_file_name(format!(".bin-old-{rand}"));
        std::fs::rename(final_dir, &backup)
            .map_err(|e| format!("could not back up previous binary folder: {e}"))?;
        if let Err(e) = std::fs::rename(staging, final_dir) {
            let _ = std::fs::rename(&backup, final_dir);
            return Err(format!("could not move installed binaries into place: {e}"));
        }
        let _ = std::fs::remove_dir_all(&backup);
        return Ok(());
    }
    std::fs::rename(staging, final_dir)
        .map_err(|e| format!("could not move installed binaries into place: {e}"))
}

struct TempFileGuard {
    path: PathBuf,
    armed: bool,
}

impl TempFileGuard {
    fn new(path: PathBuf) -> Self {
        Self { path, armed: true }
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        if self.armed {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

struct TempDirGuard {
    path: PathBuf,
    armed: bool,
}

impl TempDirGuard {
    fn new(path: PathBuf) -> Self {
        Self { path, armed: true }
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        if self.armed {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_model_preset_accepts_ids_filenames_and_default() {
        assert_eq!(find_model_preset(None).unwrap().file_name, "ggml-base.bin");
        assert_eq!(
            find_model_preset(Some("")).unwrap().file_name,
            "ggml-base.bin"
        );
        assert_eq!(
            find_model_preset(Some("base.en")).unwrap().file_name,
            "ggml-base.en.bin"
        );
        assert_eq!(
            find_model_preset(Some("ggml-tiny.en.bin")).unwrap().id,
            "tiny.en"
        );
        assert!(find_model_preset(Some("nonexistent")).is_err());
    }

    #[test]
    fn binary_install_support_matrix_is_explicit() {
        let win = detect_binary_install_support_for("windows", "x86_64", false);
        assert!(win.automated);
        assert_eq!(win.method.as_deref(), Some("github_release"));

        let mac_brew = detect_binary_install_support_for("macos", "aarch64", true);
        assert!(mac_brew.automated);
        assert_eq!(mac_brew.method.as_deref(), Some("homebrew"));

        let mac_nobrew = detect_binary_install_support_for("macos", "aarch64", false);
        assert!(!mac_nobrew.automated);
        assert!(mac_nobrew.instructions.contains("brew install whisper-cpp"));

        let linux_nobrew = detect_binary_install_support_for("linux", "x86_64", false);
        assert!(linux_nobrew.automated);
        assert_eq!(linux_nobrew.method.as_deref(), Some("github_release"));

        let other = detect_binary_install_support_for("freebsd", "riscv64", false);
        assert!(!other.automated);
    }

    #[test]
    fn extract_whisper_zip_extracts_binary_and_dlls_and_blocks_zip_slip() {
        let dir = tempfile::tempdir().unwrap();
        let good_zip = dir.path().join("good.zip");
        {
            let file = File::create(&good_zip).unwrap();
            let mut zw = zip::ZipWriter::new(file);
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file("Release/whisper-cli.exe", opts).unwrap();
            zw.write_all(b"MZ-fake-exe").unwrap();
            zw.start_file("Release/whisper.dll", opts).unwrap();
            zw.write_all(b"MZ-fake-dll").unwrap();
            zw.start_file("Release/test-unrelated.exe", opts).unwrap();
            zw.write_all(b"skip-me").unwrap();
            zw.finish().unwrap();
        }
        let out = dir.path().join("out");
        std::fs::create_dir(&out).unwrap();
        let bin = extract_whisper_zip(&good_zip, &out).unwrap();
        assert_eq!(bin, out.join("whisper-cli.exe"));
        assert!(out.join("whisper-cli.exe").is_file());
        assert!(out.join("whisper.dll").is_file());
        assert!(!out.join("test-unrelated.exe").exists());

        // Zip-slip archive must be rejected.
        let evil_zip = dir.path().join("evil.zip");
        {
            let file = File::create(&evil_zip).unwrap();
            let mut zw = zip::ZipWriter::new(file);
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file("../escape.dll", opts).unwrap();
            zw.write_all(b"bad").unwrap();
            zw.start_file("Release/whisper-cli.exe", opts).unwrap();
            zw.write_all(b"ok").unwrap();
            zw.finish().unwrap();
        }
        let out2 = dir.path().join("out2");
        std::fs::create_dir(&out2).unwrap();
        assert!(extract_whisper_zip(&evil_zip, &out2).is_err());
        assert!(!dir.path().join("escape.dll").exists());
    }

    #[test]
    fn extract_whisper_targz_extracts_binary_and_libs_and_blocks_traversal() {
        let dir = tempfile::tempdir().unwrap();
        let good_tar = dir.path().join("good.tar.gz");
        {
            let file = File::create(&good_tar).unwrap();
            let enc = flate2::write::GzEncoder::new(file, flate2::Compression::fast());
            let mut builder = tar::Builder::new(enc);

            let bin_bytes = b"#!/bin/sh\nexit 0\n";
            let mut header = tar::Header::new_gnu();
            header.set_size(bin_bytes.len() as u64);
            header.set_mode(0o755);
            header.set_cksum();
            builder
                .append_data(
                    &mut header,
                    "whisper-bin-ubuntu-x64/whisper-cli",
                    &bin_bytes[..],
                )
                .unwrap();

            let lib_bytes = b"ELF-fake-lib";
            let mut lib_h = tar::Header::new_gnu();
            lib_h.set_size(lib_bytes.len() as u64);
            lib_h.set_mode(0o755);
            lib_h.set_cksum();
            builder
                .append_data(
                    &mut lib_h,
                    "whisper-bin-ubuntu-x64/libwhisper.so.1.9.6",
                    &lib_bytes[..],
                )
                .unwrap();

            let mut sym_h = tar::Header::new_gnu();
            sym_h.set_entry_type(tar::EntryType::Symlink);
            sym_h.set_size(0);
            sym_h.set_mode(0o777);
            sym_h.set_cksum();
            builder
                .append_link(
                    &mut sym_h,
                    "whisper-bin-ubuntu-x64/libwhisper.so.1",
                    "libwhisper.so.1.9.6",
                )
                .unwrap();

            builder.finish().unwrap();
        }
        let out = dir.path().join("out");
        std::fs::create_dir(&out).unwrap();
        let bin = extract_whisper_targz(&good_tar, &out).unwrap();
        assert_eq!(bin, out.join("whisper-cli"));
        assert!(out.join("whisper-cli").is_file());
        assert!(out.join("libwhisper.so.1.9.6").is_file());
        #[cfg(unix)]
        assert!(
            out.join("libwhisper.so.1")
                .symlink_metadata()
                .unwrap()
                .file_type()
                .is_symlink()
        );
    }

    #[test]
    fn install_model_validates_ggml_magic_and_rejects_corrupt_downloads() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            for idx in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut req_buf = [0u8; 512];
                let _ = std::io::Read::read(&mut stream, &mut req_buf);
                let body: &[u8] = if idx == 0 {
                    // Valid little-endian GGML magic (`0x67676d6c` = "lmgg") + dummy header bytes.
                    b"lmgg\x01\x02\x03\x04\x05\x06\x07\x08"
                } else {
                    // Invalid HTML error page masquerading as model.
                    b"<html><body>Not Found</body></html>"
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes());
                let _ = stream.write_all(body);
            }
        });

        let dir = tempfile::tempdir().unwrap();
        let urls = InstallUrls {
            model_base_url: format!("http://{addr}/models"),
            github_releases_url: format!("http://{addr}/releases"),
            allow_insecure_http: true,
        };
        let cancel = CancellationToken::new();

        // First download: valid GGML model lands atomically in `<data dir>/voice/models/ggml-base.bin`.
        let preset = find_model_preset(Some("base")).unwrap();
        let ok = install_model(
            dir.path(),
            VoiceInstallTarget::Model,
            preset,
            &urls,
            &cancel,
            &|_| {},
        );
        assert!(ok.is_ok(), "{ok:?}");
        let dest = voice_models_dir(dir.path()).join("ggml-base.bin");
        assert!(dest.is_file());

        // Second download: invalid magic rejected and leaves no `.part` file behind.
        let preset_en = find_model_preset(Some("base.en")).unwrap();
        let err = install_model(
            dir.path(),
            VoiceInstallTarget::Model,
            preset_en,
            &urls,
            &cancel,
            &|_| {},
        )
        .unwrap_err();
        assert!(err.message.contains("GGML"), "{}", err.message);
        assert!(
            !voice_models_dir(dir.path())
                .join("ggml-base.en.bin")
                .exists()
        );
        let parts: Vec<_> = std::fs::read_dir(voice_models_dir(dir.path()))
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".part"))
            .collect();
        assert!(parts.is_empty(), "leftover part files: {parts:?}");

        let _ = handle.join();
    }
}
