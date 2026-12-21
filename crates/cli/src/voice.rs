//! `zerohead voice`: inspect local/API voice transcription readiness and install `whisper-cli`
//! or official GGML models into `<data dir>/voice/` without touching shell profiles or using sudo.

use std::io::Write as _;
use std::path::Path;

use anyhow::{Result, bail};
use clap::Subcommand;
use tokio_util::sync::CancellationToken;
use zerohead_core::{
    VoiceCheckStatus, VoiceDiscoverySource, VoiceInstallState, VoiceInstallTarget, VoiceMode,
    VoiceStatus,
};
use zerohead_server::voice::{
    DEFAULT_MODEL_PRESET_ID, InstallUrls, inspect_voice_status, run_install_blocking,
    test_local_whisper,
};
use zerohead_store::Store;

#[derive(Subcommand)]
pub enum VoiceAction {
    /// Check voice transcription readiness (binary, GGML model, optional ffmpeg/ffprobe).
    Check {
        /// Also run an end-to-end silent-WAV transcription test when local mode is ready.
        #[arg(long)]
        test: bool,
    },
    /// Install `whisper-cli` and/or download an official GGML model into `<data dir>/voice/`.
    Install {
        /// Install `whisper-cli` only.
        #[arg(long, conflicts_with = "model_only")]
        binary: bool,
        /// Download a GGML model only.
        #[arg(long = "model-only", conflicts_with = "binary")]
        model_only: bool,
        /// Model preset to download (`base`, `base.en`, `tiny.en`). Defaults to `base` (`ggml-base.bin`).
        #[arg(long, default_value = DEFAULT_MODEL_PRESET_ID)]
        model: String,
    },
}

pub fn run(home: &Path, action: VoiceAction) -> Result<()> {
    match action {
        VoiceAction::Check { test } => check(home, test),
        VoiceAction::Install {
            binary,
            model_only,
            model,
        } => install(home, binary, model_only, &model),
    }
}

fn check(home: &Path, run_test: bool) -> Result<()> {
    // Only looking: open read-only so `check` never creates or migrates the data directory.
    let store = Store::open_read_only(home)?;
    let cfg = store.get_voice_config()?;
    let cancel = CancellationToken::new();
    let status = inspect_voice_status(home, &cfg, None, &cancel);
    print_status(&status);

    if run_test {
        println!();
        match cfg.mode {
            VoiceMode::Local => {
                let res = test_local_whisper(
                    home,
                    cfg.whisper_path.as_deref(),
                    cfg.whisper_model_path.as_deref(),
                    &cancel,
                );
                if res.ok {
                    println!("Test: PASS — {}", res.message);
                } else {
                    println!("Test: FAIL — {}", res.message);
                    bail!("{}", res.message);
                }
            }
            VoiceMode::Off => {
                println!("Test: skipped (voice transcription is turned off).");
            }
            VoiceMode::Api => {
                println!(
                    "Test: API mode tests run from Settings -> Tools & integrations -> Voice."
                );
            }
        }
    }
    Ok(())
}

fn install(home: &Path, binary_only: bool, model_only: bool, model: &str) -> Result<()> {
    let store = Store::open_read_only(home)?;
    let cfg = store.get_voice_config()?;
    let cancel = CancellationToken::new();
    let current = inspect_voice_status(home, &cfg, None, &cancel);

    let target = if binary_only {
        VoiceInstallTarget::Binary
    } else if model_only {
        VoiceInstallTarget::Model
    } else {
        let need_binary = current
            .checks
            .iter()
            .find(|c| c.id == "binary")
            .is_none_or(|c| c.status != VoiceCheckStatus::Ok);
        let need_model = current
            .checks
            .iter()
            .find(|c| c.id == "model")
            .is_none_or(|c| c.status != VoiceCheckStatus::Ok);
        match (need_binary, need_model) {
            (true, true) => VoiceInstallTarget::Both,
            (true, false) => VoiceInstallTarget::Binary,
            (false, true) => VoiceInstallTarget::Model,
            (false, false) => VoiceInstallTarget::Model,
        }
    };

    let last_step = std::sync::Mutex::new(String::new());
    let on_progress = |state: VoiceInstallState| {
        if let Some(step) = state.step {
            let line = match state.percent {
                Some(pct) => format!("{step} ({pct}%)"),
                None => step,
            };
            let mut prev = last_step.lock().unwrap_or_else(|e| e.into_inner());
            if *prev != line {
                println!("{line}");
                let _ = std::io::stdout().flush();
                *prev = line;
            }
        }
    };

    match run_install_blocking(
        home,
        target,
        Some(model),
        &InstallUrls::default(),
        &cancel,
        &on_progress,
    ) {
        Ok(msg) => {
            println!("{msg}");
            let refreshed = inspect_voice_status(home, &cfg, None, &cancel);
            println!();
            print_status(&refreshed);
            Ok(())
        }
        Err(err) => {
            if let Some(instructions) = err.instructions {
                eprintln!("{}", err.message);
                eprintln!("\nManual install:\n  {instructions}");
                bail!("{}", err.message);
            }
            bail!("{}", err.message)
        }
    }
}

fn source_label(source: Option<VoiceDiscoverySource>) -> &'static str {
    match source {
        Some(VoiceDiscoverySource::Configured) => "configured",
        Some(VoiceDiscoverySource::Managed) => "managed",
        Some(VoiceDiscoverySource::Path) => "PATH",
        Some(VoiceDiscoverySource::None) | None => "not found",
    }
}

fn print_status(status: &VoiceStatus) {
    println!("Mode:  {}", status.mode.as_str());
    println!("Ready: {}", if status.ready { "yes" } else { "no" });
    for check in &status.checks {
        let badge = match check.status {
            VoiceCheckStatus::Ok => "ok",
            VoiceCheckStatus::Missing => "missing",
            VoiceCheckStatus::Error => "error",
            VoiceCheckStatus::Optional => "optional",
        };
        println!("  [{badge:<8}] {}: {}", check.label, check.message);
        if let Some(path) = &check.path {
            println!(
                "             path: {} ({})",
                path,
                source_label(check.source)
            );
        }
    }
}
