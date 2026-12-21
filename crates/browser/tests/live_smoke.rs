//! Optional live Chromium smoke test.
//!
//! Automatically runs when a Chromium/Chrome/Edge/Brave binary is detected on the host, and
//! skips cleanly otherwise. Verifies isolated profile launch, CDP handshake, AX snapshot, and
//! clean shutdown leaving zero orphan processes or leftover runtime markers.

use std::path::Path;

use serde_json::json;
use zerohead_browser::{
    AxSerializeOptions, BrowserManager, LaunchOptions, detect_browser_binary,
    list_runtime_processes,
};
use zerohead_core::{BrowserConfig, BrowserPolicy};

#[tokio::test]
async fn live_chromium_isolated_profile_handshake_snapshot_and_clean_shutdown() {
    let Ok(binary) = detect_browser_binary(None) else {
        eprintln!("skipping live Chromium smoke test: no Chromium-based binary detected");
        return;
    };

    // On WSL2, a Windows .exe binary runs in the Windows host network namespace (not the Linux
    // loopback namespace unless mirrored networking is enabled), so skip live launch unless a
    // native Linux binary is present or ZEROHEAD_TEST_WSL_INTEROP_BROWSER=1 is set.
    if zerohead_browser::discovery::is_wsl()
        && Path::new(&binary.path)
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
        && std::env::var_os("ZEROHEAD_TEST_WSL_INTEROP_BROWSER").is_none()
    {
        eprintln!(
            "skipping live Chromium smoke test on WSL with Windows interop binary `{}`",
            binary.path
        );
        return;
    }

    let dir = tempfile::tempdir().unwrap();
    let manager = BrowserManager::new(dir.path(), BrowserConfig::default());

    let session = manager
        .get_or_launch_session(
            "cmp_smoke",
            BrowserPolicy::default(),
            LaunchOptions::default(),
        )
        .await
        .expect("managed Chromium should launch with isolated profile");

    // Verify isolated profile directory was created under `<data dir>/companies/cmp_smoke/browser`.
    assert_eq!(
        session.profile_dir(),
        dir.path().join("companies/cmp_smoke/browser")
    );
    assert!(session.profile_dir().is_dir());

    // Verify CDP handshake via Browser.getVersion.
    let version = session
        .cdp()
        .send("Browser.getVersion", json!({}))
        .await
        .expect("Browser.getVersion should succeed over CDP");
    assert!(
        version
            .get("product")
            .and_then(|v| v.as_str())
            .is_some_and(|s| !s.is_empty()),
        "expected product string in Browser.getVersion: {version}"
    );

    // Create a tab and take an AX snapshot.
    let tab = session.create_tab(None).await.unwrap();
    let snap = session
        .snapshot_ax_tree(&tab.tab_id, AxSerializeOptions::default())
        .await
        .unwrap();
    assert!(!snap.framed_text.is_empty());

    // Shutdown cleanly and confirm runtime marker is gone and no running managed process remains.
    manager.stop_all().await;
    assert!(manager.active_company_ids().await.is_empty());
    let remaining = list_runtime_processes(dir.path());
    assert!(
        remaining.iter().all(|p| !p.running),
        "expected no running managed browser process after shutdown: {remaining:?}"
    );
}
