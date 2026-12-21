//! Cross-platform Chromium auto-discovery, version probing, and preflight status inspection.

use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use zerohead_core::{
    BrowserBinaryInfo, BrowserCheckStatus, BrowserConfig, BrowserDiscoverySource, BrowserKind,
    BrowserStatus,
};

use crate::runtime::{list_company_profiles, list_runtime_processes};
use crate::{BrowserError, Result};

const VERSION_PROBE_TIMEOUT: Duration = Duration::from_secs(3);

/// Returns `true` when running under Windows Subsystem for Linux (WSL).
pub fn is_wsl() -> bool {
    #[cfg(target_os = "linux")]
    {
        if std::env::var_os("WSL_DISTRO_NAME").is_some()
            || std::env::var_os("WSL_INTEROP").is_some()
        {
            return true;
        }
        std::fs::read_to_string("/proc/version")
            .map(|v| v.to_ascii_lowercase().contains("microsoft"))
            .unwrap_or(false)
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

/// Infers the browser brand from a binary path or executable name.
pub fn infer_browser_kind(path: &Path) -> BrowserKind {
    let lower = path.to_string_lossy().to_ascii_lowercase();
    if lower.contains("brave") {
        BrowserKind::Brave
    } else if lower.contains("edge") || lower.contains("msedge") {
        BrowserKind::Edge
    } else if lower.contains("chromium") {
        BrowserKind::Chromium
    } else if lower.contains("chrome") {
        BrowserKind::Chrome
    } else {
        BrowserKind::Unknown
    }
}

/// Returns a plain-English Chromium installation hint tailored to the current platform.
pub fn install_hint_for_platform() -> String {
    if cfg!(target_os = "macos") {
        "Install Google Chrome (https://www.google.com/chrome/), Brave, Edge, or Chromium (`brew install --cask chromium`), or configure an explicit `binary_path`.".to_owned()
    } else if cfg!(windows) {
        "Install Google Chrome, Microsoft Edge, or Brave (e.g. `winget install Google.Chrome`), or configure an explicit `binary_path`.".to_owned()
    } else if is_wsl() {
        "Install Chromium inside WSL (`sudo apt install chromium` or `chromium-browser`) or install Google Chrome/Edge on Windows, or configure an explicit `binary_path`.".to_owned()
    } else {
        "Install Chromium or Google Chrome (e.g. `sudo apt install chromium` / `chromium-browser` / `dnf install chromium`), or configure an explicit `binary_path`.".to_owned()
    }
}

/// Checks whether `path` exists as a regular executable file.
pub fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// Returns `true` when `path` appears to be a Windows `.exe` binary (relevant on Windows and WSL).
pub(crate) fn is_windows_exe(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
}

/// Reads a Chromium/Edge/Brave version folder sibling next to a Windows `.exe` (e.g.
/// `C:\Program Files\Google\Chrome\Application\131.0.6778.109`) without spawning a GUI binary.
fn probe_windows_sibling_version(path: &Path) -> Option<String> {
    let parent = path.parent()?;
    let entries = std::fs::read_dir(parent).ok()?;
    let mut versions: Vec<String> = Vec::new();
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let parts: Vec<&str> = name.split('.').collect();
        if parts.len() == 4
            && parts
                .iter()
                .all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit()))
        {
            versions.push(name);
        }
    }
    versions.sort();
    let newest = versions.pop()?;
    Some(format!("{} {newest}", infer_browser_kind(path).label()))
}

/// Probes the browser binary version via `--version` with a short timeout.
///
/// For Windows `.exe` installations (including WSL interop), prefers inspecting the sibling
/// Chromium version directory first so probing never flashes a GUI window or hangs.
pub fn probe_binary_version(path: &Path) -> Option<String> {
    if is_windows_exe(path)
        && let Some(version) = probe_windows_sibling_version(path)
    {
        return Some(version);
    }

    let mut cmd = Command::new(path);
    cmd.arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let mut child = cmd.spawn().ok()?;
    let deadline = Instant::now() + VERSION_PROBE_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }

    let mut stdout = String::new();
    if let Some(out) = child.stdout.take() {
        let _ = out.take(4096).read_to_string(&mut stdout);
    }
    let trimmed = stdout.trim();
    if !trimmed.is_empty() {
        return trimmed.lines().next().map(|l| l.trim().to_owned());
    }
    let mut stderr = String::new();
    if let Some(err) = child.stderr.take() {
        let _ = err.take(4096).read_to_string(&mut stderr);
    }
    stderr
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(ToOwned::to_owned)
}

fn path_candidates() -> &'static [&'static str] {
    #[cfg(target_os = "macos")]
    {
        &[
            "google-chrome",
            "chromium",
            "microsoft-edge",
            "brave-browser",
        ]
    }
    #[cfg(windows)]
    {
        &["chrome.exe", "msedge.exe", "brave.exe", "chromium.exe"]
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        &[
            "google-chrome",
            "google-chrome-stable",
            "chromium",
            "chromium-browser",
            "microsoft-edge",
            "microsoft-edge-stable",
            "brave-browser",
            "brave",
        ]
    }
}

fn known_location_candidates() -> Vec<PathBuf> {
    let mut paths = Vec::new();

    #[cfg(target_os = "macos")]
    {
        let app_paths = [
            "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
            "/Applications/Chromium.app/Contents/MacOS/Chromium",
            "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
            "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser",
        ];
        paths.extend(app_paths.iter().map(PathBuf::from));
        if let Some(home) = std::env::var_os("HOME") {
            let home = PathBuf::from(home);
            for rel in [
                "Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
                "Applications/Chromium.app/Contents/MacOS/Chromium",
                "Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
                "Applications/Brave Browser.app/Contents/MacOS/Brave Browser",
            ] {
                paths.push(home.join(rel));
            }
        }
    }

    #[cfg(windows)]
    {
        for env_var in ["PROGRAMFILES", "PROGRAMFILES(X86)", "LOCALAPPDATA"] {
            if let Some(base) = std::env::var_os(env_var) {
                let base = PathBuf::from(base);
                paths.push(base.join("Google\\Chrome\\Application\\chrome.exe"));
                paths.push(base.join("Microsoft\\Edge\\Application\\msedge.exe"));
                paths.push(base.join("BraveSoftware\\Brave-Browser\\Application\\brave.exe"));
                paths.push(base.join("Chromium\\Application\\chrome.exe"));
            }
        }
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        for linux_path in [
            "/usr/bin/google-chrome",
            "/usr/bin/google-chrome-stable",
            "/usr/bin/chromium",
            "/usr/bin/chromium-browser",
            "/snap/bin/chromium",
            "/usr/bin/microsoft-edge",
            "/usr/bin/microsoft-edge-stable",
            "/usr/bin/brave-browser",
            "/usr/bin/brave",
            "/opt/google/chrome/chrome",
            "/opt/microsoft/msedge/msedge",
            "/opt/brave.com/brave/brave",
        ] {
            paths.push(PathBuf::from(linux_path));
        }

        if is_wsl() {
            for wsl_path in [
                "/mnt/c/Program Files/Google/Chrome/Application/chrome.exe",
                "/mnt/c/Program Files (x86)/Google/Chrome/Application/chrome.exe",
                "/mnt/c/Program Files (x86)/Microsoft/Edge/Application/msedge.exe",
                "/mnt/c/Program Files/Microsoft/Edge/Application/msedge.exe",
                "/mnt/c/Program Files/BraveSoftware/Brave-Browser/Application/brave.exe",
            ] {
                paths.push(PathBuf::from(wsl_path));
            }
        }
    }

    paths
}

/// Discovers a Chromium-based binary, honoring an explicit configured `binary_path` override.
///
/// When `configured_path` is provided and does not exist or is not executable, returns
/// `Err(BrowserError::InvalidBinary { .. })` instead of silently falling back.
pub fn detect_browser_binary(configured_path: Option<&str>) -> Result<BrowserBinaryInfo> {
    if let Some(raw) = configured_path
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        let path = PathBuf::from(raw);
        let Ok(meta) = std::fs::metadata(&path) else {
            return Err(BrowserError::InvalidBinary {
                path: raw.to_owned(),
                reason: "configured browser binary does not exist".to_owned(),
            });
        };
        if !meta.is_file() {
            return Err(BrowserError::InvalidBinary {
                path: raw.to_owned(),
                reason: "configured browser path is not a regular file".to_owned(),
            });
        }
        if !is_executable_file(&path) {
            return Err(BrowserError::InvalidBinary {
                path: raw.to_owned(),
                reason: "configured browser binary is not executable".to_owned(),
            });
        }
        let version = probe_binary_version(&path);
        return Ok(BrowserBinaryInfo {
            path: path.to_string_lossy().into_owned(),
            kind: infer_browser_kind(&path),
            source: BrowserDiscoverySource::Configured,
            version,
            executable: true,
        });
    }

    for candidate in path_candidates() {
        if let Ok(resolved) = which::which(candidate)
            && is_executable_file(&resolved)
        {
            let version = probe_binary_version(&resolved);
            return Ok(BrowserBinaryInfo {
                path: resolved.to_string_lossy().into_owned(),
                kind: infer_browser_kind(&resolved),
                source: BrowserDiscoverySource::Path,
                version,
                executable: true,
            });
        }
    }

    for candidate in known_location_candidates() {
        if is_executable_file(&candidate) {
            let version = probe_binary_version(&candidate);
            return Ok(BrowserBinaryInfo {
                path: candidate.to_string_lossy().into_owned(),
                kind: infer_browser_kind(&candidate),
                source: BrowserDiscoverySource::KnownLocation,
                version,
                executable: true,
            });
        }
    }

    Err(BrowserError::BinaryNotFound {
        hint: install_hint_for_platform(),
    })
}

/// Runs a full read-only preflight check and runtime inspection for the managed browser.
pub fn inspect_browser_status(data_dir: &Path, config: &BrowserConfig) -> BrowserStatus {
    let profiles = list_company_profiles(data_dir);
    let active_sessions = list_runtime_processes(data_dir);
    let mut warnings = Vec::new();

    match detect_browser_binary(config.binary_path.as_deref()) {
        Ok(binary) => {
            if is_wsl() && is_windows_exe(Path::new(&binary.path)) {
                warnings.push(
                    "Using Windows Chromium via WSL interop. For best headless reliability, installing native Linux Chromium inside WSL is recommended.".to_owned(),
                );
            }
            let message = match &binary.version {
                Some(ver) => format!("{} detected ({ver}).", binary.kind.label()),
                None => format!("{} detected at {}.", binary.kind.label(), binary.path),
            };
            BrowserStatus {
                status: BrowserCheckStatus::Ok,
                ready: true,
                message,
                binary: Some(binary),
                install_hint: None,
                warnings,
                config: config.clone(),
                profiles,
                active_sessions,
            }
        }
        Err(BrowserError::InvalidBinary { path, reason }) => BrowserStatus {
            status: BrowserCheckStatus::Error,
            ready: false,
            message: format!("Configured browser binary `{path}` is invalid: {reason}."),
            binary: Some(BrowserBinaryInfo {
                path: path.clone(),
                kind: infer_browser_kind(Path::new(&path)),
                source: BrowserDiscoverySource::Configured,
                version: None,
                executable: false,
            }),
            install_hint: Some(install_hint_for_platform()),
            warnings,
            config: config.clone(),
            profiles,
            active_sessions,
        },
        Err(BrowserError::BinaryNotFound { hint }) => BrowserStatus {
            status: BrowserCheckStatus::Missing,
            ready: false,
            message: "No Chromium-based browser (Chrome, Chromium, Edge, or Brave) was found."
                .to_owned(),
            binary: None,
            install_hint: Some(hint),
            warnings,
            config: config.clone(),
            profiles,
            active_sessions,
        },
        Err(other) => BrowserStatus {
            status: BrowserCheckStatus::Error,
            ready: false,
            message: other.to_string(),
            binary: None,
            install_hint: Some(install_hint_for_platform()),
            warnings,
            config: config.clone(),
            profiles,
            active_sessions,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn configured_missing_or_non_executable_binary_fails_explicitly() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("no-such-browser");
        let missing_str = missing.to_string_lossy().into_owned();

        let err = detect_browser_binary(Some(&missing_str)).unwrap_err();
        assert!(matches!(err, BrowserError::InvalidBinary { .. }));

        let status = inspect_browser_status(
            dir.path(),
            &BrowserConfig {
                binary_path: Some(missing_str),
                ..Default::default()
            },
        );
        assert_eq!(status.status, BrowserCheckStatus::Error);
        assert!(!status.ready);
        assert!(status.install_hint.is_some());
    }

    #[cfg(unix)]
    #[test]
    fn configured_executable_script_probes_version_cleanly() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("fake-chromium");
        std::fs::write(&script, "#!/bin/sh\necho 'Chromium 131.0.6778.109'\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

        let info = detect_browser_binary(Some(script.to_str().unwrap())).unwrap();
        assert_eq!(info.kind, BrowserKind::Chromium);
        assert_eq!(info.source, BrowserDiscoverySource::Configured);
        assert!(info.executable);
        assert_eq!(info.version.as_deref(), Some("Chromium 131.0.6778.109"));

        // Non-executable file fails validation cleanly.
        let non_exec = dir.path().join("non-exec-chromium");
        std::fs::write(&non_exec, "not executable").unwrap();
        std::fs::set_permissions(&non_exec, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(matches!(
            detect_browser_binary(Some(non_exec.to_str().unwrap())),
            Err(BrowserError::InvalidBinary { .. })
        ));
    }
}
