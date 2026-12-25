//! End-to-end integration tests for the shared voice service, Quick Capture chunked uploads,
//! `capture.create`, `people.resolve`, and MCP `people_resolve`.

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::State;
use axum::http::HeaderMap;
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine as _;
use common::{HoldingAdapter, TestServer, next_run, post as http_post};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use zerohead_core::{
    API_LEVEL, ChatBridgeConfig, ChatPlatform, ChatVoiceMode, ErrorCode, RpcError, now_ms,
};
use zerohead_link::testing::{FakeChannel, FakeService};
use zerohead_link::{
    ConnectConfig, LoginPoll, account_info, generate_computer_keys, poll_device_login,
    register_computer, start_device_login,
};
use zerohead_server::connect_link::{self, StoredLink};

fn minimal_wav() -> Vec<u8> {
    let mut wav = Vec::new();
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&36u32.to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&16000u32.to_le_bytes());
    wav.extend_from_slice(&32000u32.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&0u32.to_le_bytes());
    wav
}

struct VoiceApiStandin {
    url: String,
    seen_auth: Arc<Mutex<Option<String>>>,
    handle: tokio::task::JoinHandle<()>,
}

type StandinState = (String, String, Arc<Mutex<Option<String>>>);

impl VoiceApiStandin {
    async fn start(expected_key: &str, transcript: &str) -> Self {
        let seen_auth = Arc::new(Mutex::new(None));
        let state = (
            expected_key.to_owned(),
            transcript.to_owned(),
            seen_auth.clone(),
        );
        let app = Router::new()
            .route(
                "/v1/models",
                get(
                    |State((expected, _, seen)): State<StandinState>, headers: HeaderMap| async move {
                        let auth = headers
                            .get("authorization")
                            .and_then(|v| v.to_str().ok())
                            .map(str::to_owned);
                        *seen.lock().unwrap() = auth.clone();
                        if auth.as_deref() == Some(&format!("Bearer {expected}")) {
                            (axum::http::StatusCode::OK, Json(json!({"data": []})))
                        } else {
                            (axum::http::StatusCode::UNAUTHORIZED, Json(json!({})))
                        }
                    },
                ),
            )
            .route(
                "/v1/audio/transcriptions",
                post(
                    |State((expected, transcript, seen)): State<StandinState>,
                     headers: HeaderMap,
                     // Read, or Windows cuts the connection and the answer is lost.
                     _audio: axum::body::Bytes| async move {
                        let auth = headers
                            .get("authorization")
                            .and_then(|v| v.to_str().ok())
                            .map(str::to_owned);
                        *seen.lock().unwrap() = auth.clone();
                        if auth.as_deref() == Some(&format!("Bearer {expected}")) {
                            (
                                axum::http::StatusCode::OK,
                                Json(json!({"text": transcript})),
                            )
                        } else {
                            (axum::http::StatusCode::UNAUTHORIZED, Json(json!({})))
                        }
                    },
                ),
            )
            .with_state(state);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        Self {
            url: format!("http://{addr}/v1/audio/transcriptions"),
            seen_auth,
            handle,
        }
    }
}

struct RemoteRpc {
    channel: FakeChannel,
    next_id: u64,
}

impl RemoteRpc {
    async fn call(&mut self, method: &str, params: Value) -> Result<Value, RpcError> {
        self.next_id += 1;
        let id = self.next_id.to_string();
        let text = json!({"id": id, "method": method, "params": params}).to_string();
        let mut piece = vec![0x00u8];
        piece.extend_from_slice(text.as_bytes());
        self.channel.send(&piece);
        loop {
            let mut full = Vec::new();
            loop {
                let msg = self
                    .channel
                    .recv(Duration::from_secs(10))
                    .await
                    .expect("remote channel closed");
                let (&flag, body) = msg.split_first().unwrap();
                full.extend_from_slice(body);
                if flag == 0x00 {
                    break;
                }
            }
            for item in zerohead_link::testing::envelopes(&full).unwrap() {
                if item.get("id").and_then(Value::as_str) != Some(id.as_str()) {
                    continue;
                }
                return match item["ok"].as_bool() {
                    Some(true) => Ok(item["result"].clone()),
                    _ => Err(serde_json::from_value(item["error"].clone()).unwrap()),
                };
            }
        }
    }
}

#[tokio::test]
async fn voice_configure_test_legacy_fallback_and_orphan_sweep() {
    let dir_setup = tempfile::tempdir().unwrap();
    let home = dir_setup.path().join("data");
    let tmp = home.join("tmp");
    std::fs::create_dir_all(&tmp).unwrap();
    let orphan_voice = tmp.join("voice-deadbeef.wav");
    let orphan_stage = tmp.join("capture-stage-deadbeef.tmp");
    let keep_other = tmp.join("unrelated.txt");
    std::fs::write(&orphan_voice, b"old").unwrap();
    std::fs::write(&orphan_stage, b"old").unwrap();
    std::fs::write(&keep_other, b"keep").unwrap();

    // Seed a legacy chat_bridges voice config before server start.
    {
        let store = zerohead_store::Store::open(&home).unwrap();
        let cfg = ChatBridgeConfig {
            voice_mode: ChatVoiceMode::Local,
            whisper_path: Some("/nonexistent/whisper-cli".into()),
            ..Default::default()
        };
        store
            .upsert_chat_bridge_credentials(
                ChatPlatform::Telegram,
                None,
                None,
                None,
                None,
                Some(&cfg),
            )
            .unwrap();
    }

    let server = TestServer::start_with(|c| {
        c.home = home.clone();
    })
    .await;

    // Startup sweep cleaned orphaned voice-* and capture-stage-* files only.
    assert!(!orphan_voice.exists());
    assert!(!orphan_stage.exists());
    assert!(keep_other.exists());

    let mut client = server.client().await;
    // Quick Capture remains available on later API levels.
    let info = client.ok("connect.status", json!({})).await;
    assert!(info.is_object());
    assert_eq!(zerohead_core::QUICK_CAPTURE_API_LEVEL, 53);
    const { assert!(API_LEVEL >= zerohead_core::QUICK_CAPTURE_API_LEVEL) };

    // Legacy fallback surfaces through voice.status.
    let st = client.ok("voice.status", json!({})).await;
    assert_eq!(st["mode"], "local");
    assert_eq!(st["whisper_path"], "/nonexistent/whisper-cli");
    assert_eq!(st["whisper_detected"], false);
    assert_eq!(st["api_key_set"], false);

    // Unsupported provider rejected.
    let err = client
        .call(
            "voice.configure",
            json!({"provider": "unsupported_provider"}),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::Invalid);

    // Configure API mode with loopback stand-in.
    let standin = VoiceApiStandin::start("sk-live-secret-42", "hello world").await;
    let updated = client
        .ok(
            "voice.configure",
            json!({
                "mode": "api",
                "api_url": standin.url,
                "api_key": "sk-live-secret-42"
            }),
        )
        .await;
    assert_eq!(updated["mode"], "api");
    assert_eq!(updated["api_key_set"], true);
    assert!(updated.get("api_key").is_none());
    assert!(!updated.to_string().contains("sk-live-secret-42"));

    // Broadcast event fired with redacted status.
    let ev = client.event_named("voice.changed").await;
    assert_eq!(ev["data"]["status"]["api_key_set"], true);
    assert!(!ev.to_string().contains("sk-live-secret-42"));

    // voice.test succeeds against stand-in.
    let tested = client.ok("voice.test", json!({})).await;
    assert_eq!(tested["ok"], true, "{tested}");
    assert_eq!(
        standin.seen_auth.lock().unwrap().as_deref(),
        Some("Bearer sk-live-secret-42")
    );

    // Clearing the key works.
    let cleared = client.ok("voice.configure", json!({"api_key": null})).await;
    assert_eq!(cleared["api_key_set"], false);

    standin.handle.abort();
    server.stop().await;
}

#[cfg(unix)]
#[tokio::test]
async fn local_whisper_binary_transcribes_and_cleans_up_temp_files() {
    use std::os::unix::fs::PermissionsExt as _;

    let server = TestServer::start().await;
    let script_path = server.dir.path().join("fake-whisper.sh");
    // Expect real whisper-cli flags: `-m <model> -f <audio> --no-timestamps`.
    // Return empty stdout for the 32044-byte silent voice.test WAV (exit 0) to verify
    // silent-audio pass semantics, and return transcript text for normal audio.
    std::fs::write(
        &script_path,
        "#!/bin/sh\nif [ \"$1\" = \"--help\" ]; then echo ok; exit 0; fi\nif [ \"$1\" = \"-m\" ] && [ -f \"$2\" ] && [ \"$3\" = \"-f\" ] && [ -f \"$4\" ] && [ \"$5\" = \"--no-timestamps\" ]; then\n  sz=$(wc -c < \"$4\" | tr -d ' ')\n  if [ \"$sz\" = \"32044\" ]; then exit 0; fi\n  echo \"Local transcript from whisper\"\n  exit 0\nfi\necho \"bad args: $*\" >&2\nexit 2\n",
    )
    .unwrap();
    let mut perms = std::fs::metadata(&script_path).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&script_path, perms).unwrap();

    // Configure binary without a model yet: whisper_detected is true, ready is false, voice.test fails clearly.
    let mut client = server.client().await;
    let cfg_no_model = client
        .ok(
            "voice.configure",
            json!({
                "mode": "local",
                "whisper_path": script_path.to_str().unwrap()
            }),
        )
        .await;
    assert_eq!(cfg_no_model["mode"], "local");
    assert_eq!(cfg_no_model["whisper_detected"], true);
    assert_eq!(cfg_no_model["ready"], false);
    assert_eq!(cfg_no_model["checks"][0]["status"], "ok");
    assert_eq!(cfg_no_model["checks"][1]["status"], "missing");

    let test_missing_model = client.ok("voice.test", json!({})).await;
    assert_eq!(test_missing_model["ok"], false, "{test_missing_model}");

    // Place a valid GGML model in `<data dir>/voice/models/ggml-base.bin` -> auto-discovered!
    let models_dir = server.dir.path().join("data/voice/models");
    std::fs::create_dir_all(&models_dir).unwrap();
    let managed_model = models_dir.join("ggml-base.bin");
    std::fs::write(&managed_model, b"lmgg\x99\xca\x00\x00\x01\x02\x03\x04").unwrap();

    let st_ready = client.ok("voice.status", json!({})).await;
    assert_eq!(st_ready["ready"], true, "{st_ready}");
    assert_eq!(st_ready["model_source"], "managed");
    assert_eq!(
        st_ready["resolved_model_path"],
        managed_model.to_str().unwrap()
    );

    // End-to-end silent-WAV `voice.test` succeeds even with empty stdout on silence.
    let tested = client.ok("voice.test", json!({})).await;
    assert_eq!(tested["ok"], true, "{tested}");

    // Zero-company audio capture (no companies created, `company_id` omitted / null).
    let wav = minimal_wav();
    let started = client
        .ok("capture.audio_start", json!({"total_bytes": wav.len()}))
        .await;
    let uid = started["upload_id"].as_str().unwrap().to_owned();
    client
        .ok(
            "capture.audio_chunk",
            json!({
                "upload_id": uid,
                "offset": 0,
                "data_base64": base64::engine::general_purpose::STANDARD.encode(&wav)
            }),
        )
        .await;
    let finished = client
        .ok("capture.audio_finish", json!({"upload_id": uid}))
        .await;
    assert_eq!(finished["transcript"], "Local transcript from whisper");
    assert_eq!(finished["people_matches"], json!([]));

    // Changing `whisper_model_path` mid-upload invalidates the in-flight audio staging session.
    let custom_model = server.dir.path().join("custom-ggml.bin");
    std::fs::write(&custom_model, b"lmgg\x01\x02\x03\x04").unwrap();
    let drift_start = client
        .ok("capture.audio_start", json!({"total_bytes": wav.len()}))
        .await;
    let drift_uid = drift_start["upload_id"].as_str().unwrap().to_owned();
    let updated = client
        .ok(
            "voice.configure",
            json!({"whisper_model_path": custom_model.to_str().unwrap()}),
        )
        .await;
    assert_eq!(updated["model_source"], "configured");
    assert_eq!(updated["ready"], true);
    let drift_err = client
        .call(
            "capture.audio_chunk",
            json!({
                "upload_id": drift_uid,
                "offset": 0,
                "data_base64": base64::engine::general_purpose::STANDARD.encode(&wav)
            }),
        )
        .await
        .unwrap_err();
    assert_eq!(drift_err.code, ErrorCode::Conflict);

    // Failing binary also leaves no leftover voice-* or capture-stage-* temp files.
    std::fs::write(&script_path, "#!/bin/sh\necho boom >&2\nexit 1\n").unwrap();
    let started2 = client
        .ok("capture.audio_start", json!({"total_bytes": wav.len()}))
        .await;
    let uid2 = started2["upload_id"].as_str().unwrap().to_owned();
    client
        .ok(
            "capture.audio_chunk",
            json!({
                "upload_id": uid2,
                "offset": 0,
                "data_base64": base64::engine::general_purpose::STANDARD.encode(&wav)
            }),
        )
        .await;
    assert!(
        client
            .call("capture.audio_finish", json!({"upload_id": uid2}))
            .await
            .is_err()
    );
    let test_fail = client.ok("voice.test", json!({})).await;
    assert_eq!(test_fail["ok"], false, "{test_fail}");

    let tmp = server.dir.path().join("data/tmp");
    let leftovers: Vec<_> = std::fs::read_dir(&tmp)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert!(leftovers.is_empty(), "leftover temp files: {leftovers:?}");

    server.stop().await;
}

#[tokio::test]
async fn capture_audio_works_with_zero_companies_and_null_company_id() {
    let server = TestServer::start().await;
    let mut client = server.client().await;

    // Confirm there are zero companies in this install.
    let companies = client.ok("companies.list", json!({})).await;
    assert_eq!(companies["companies"], json!([]));

    let standin =
        VoiceApiStandin::start("sk-zero-co", "Standalone dictation without company").await;
    client
        .ok(
            "voice.configure",
            json!({
                "mode": "api",
                "api_url": standin.url,
                "api_key": "sk-zero-co"
            }),
        )
        .await;

    let wav = minimal_wav();
    let started = client
        .ok(
            "capture.audio_start",
            json!({"company_id": null, "total_bytes": wav.len(), "duration_s": 2}),
        )
        .await;
    let uid = started["upload_id"].as_str().unwrap().to_owned();
    client
        .ok(
            "capture.audio_chunk",
            json!({
                "upload_id": uid,
                "offset": 0,
                "data_base64": base64::engine::general_purpose::STANDARD.encode(&wav)
            }),
        )
        .await;
    let finished = client
        .ok(
            "capture.audio_finish",
            json!({"upload_id": uid, "company_id": null}),
        )
        .await;
    assert_eq!(
        finished["transcript"],
        "Standalone dictation without company"
    );
    assert_eq!(finished["duration_s"], 2);
    assert_eq!(finished["people_matches"], json!([]));

    // Abort also works with zero companies.
    let ab_start = client
        .ok("capture.audio_start", json!({"total_bytes": wav.len()}))
        .await;
    let ab = client
        .ok(
            "capture.audio_abort",
            json!({"upload_id": ab_start["upload_id"]}),
        )
        .await;
    assert_eq!(ab["aborted"], true);

    standin.handle.abort();
    server.stop().await;
}

#[tokio::test]
async fn voice_install_model_download_reports_progress_prevents_overlap_and_cancels() {
    use tokio::io::AsyncWriteExt as _;

    // Stand-in HTTP server:
    // - `/models/ggml-base.bin`: immediately serves valid GGML bytes.
    // - `/models/ggml-tiny.en.bin`: stalls mid-stream so we can test overlap conflict + cancel.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let standin_handle = tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let mut req = [0u8; 1024];
                let n = tokio::io::AsyncReadExt::read(&mut socket, &mut req)
                    .await
                    .unwrap_or(0);
                let text = String::from_utf8_lossy(&req[..n]);
                if text.contains("ggml-tiny.en.bin") {
                    let hdr =
                        "HTTP/1.1 200 OK\r\nContent-Length: 100000\r\nConnection: close\r\n\r\n";
                    let _ = socket.write_all(hdr.as_bytes()).await;
                    let _ = socket.write_all(b"lmgg\x00\x00\x00\x00").await;
                    // Longer than the test waits, so only the cancel can end the download.
                    tokio::time::sleep(Duration::from_secs(300)).await;
                } else {
                    let body = b"lmgg\x99\xca\x00\x00\x01\x02\x03\x04\x05\x06\x07\x08";
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = socket.write_all(hdr.as_bytes()).await;
                    let _ = socket.write_all(body).await;
                }
            });
        }
    });

    let server = TestServer::start().await;
    server.server.point_voice_install_at(
        &format!("http://{addr}/models"),
        &format!("http://{addr}/releases"),
    );
    let mut client = server.client().await;

    // Invalid preset rejected before starting.
    let bad = client
        .call(
            "voice.install",
            json!({"target": "model", "model_preset": "unknown"}),
        )
        .await
        .unwrap_err();
    assert_eq!(bad.code, ErrorCode::Invalid);

    // Download default `base` model and wait for `voice.changed` with `succeeded`.
    let started = client.ok("voice.install", json!({"target": "model"})).await;
    assert_eq!(started["status"]["install"]["phase"], "running");

    let mut final_status = Value::Null;
    for _ in 0..30 {
        let ev = client.event_named("voice.changed").await;
        let st = ev["data"]["status"].clone();
        if st["install"]["phase"] == "succeeded" {
            final_status = st;
            break;
        }
    }
    assert_eq!(
        final_status["install"]["phase"], "succeeded",
        "{final_status}"
    );
    assert_eq!(final_status["model_source"], "managed");
    assert_eq!(final_status["checks"][1]["status"], "ok");

    // Start a stalled download (`tiny.en`), verify overlapping install is rejected with Conflict,
    // then cancel it cleanly via `voice.install_cancel`.
    let stalled = client
        .ok(
            "voice.install",
            json!({"target": "model", "model_preset": "tiny.en"}),
        )
        .await;
    assert_eq!(stalled["status"]["install"]["phase"], "running");

    let busy = client
        .call(
            "voice.install",
            json!({"target": "model", "model_preset": "base.en"}),
        )
        .await
        .unwrap_err();
    assert_eq!(busy.code, ErrorCode::Conflict);

    let cancelled = client.ok("voice.install_cancel", json!({})).await;
    assert_eq!(cancelled["cancelled"], true);

    let mut saw_cancelled = false;
    for _ in 0..30 {
        let ev = client.event_named("voice.changed").await;
        if ev["data"]["status"]["install"]["phase"] == "cancelled" {
            saw_cancelled = true;
            break;
        }
    }
    assert!(saw_cancelled, "expected voice.changed with cancelled phase");

    // Confirm no `.part` file was left behind for the cancelled download.
    let models_dir = server.dir.path().join("data/voice/models");
    let leftovers: Vec<_> = std::fs::read_dir(&models_dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".part") || name == "ggml-tiny.en.bin")
        .collect();
    assert!(leftovers.is_empty(), "leftover model files: {leftovers:?}");

    standin_handle.abort();
    server.stop().await;
}

#[tokio::test]
async fn voice_mutations_are_refused_over_remote_connect() {
    let service = FakeService::start().await;
    let cfg = ConnectConfig::new(service.url.clone()).unwrap();
    let login = start_device_login(&cfg).await.unwrap();
    let LoginPoll::Approved(session) = poll_device_login(&cfg, &login).await.unwrap() else {
        panic!("expected approval");
    };
    let account = account_info(&cfg, &session).await.unwrap();
    let keys = generate_computer_keys();
    let computer = register_computer(&cfg, &session, "desk", &keys)
        .await
        .unwrap();
    let stored = StoredLink {
        service_url: service.url.as_str().trim_end_matches('/').to_owned(),
        computer,
        keys,
        account,
        linked_at: now_ms(),
    };
    let server = TestServer::start_with(|c| {
        connect_link::save(&c.home, &stored).unwrap();
    })
    .await;

    let mut local = server.client().await;
    for _ in 0..80 {
        if local.ok("connect.status", json!({})).await["relay"] == "online" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    let phone = service.add_device("phone");
    let mut remote = RemoteRpc {
        channel: service.connect(&phone),
        next_id: 0,
    };

    // voice.status is remote-readable.
    let st = remote.call("voice.status", json!({})).await.unwrap();
    assert_eq!(st["mode"], "off");

    // voice.configure, voice.test, voice.install, and voice.install_cancel are refused remotely with Conflict.
    for (method, params) in [
        ("voice.configure", json!({"mode": "local"})),
        ("voice.test", json!({})),
        ("voice.install", json!({"target": "model"})),
        ("voice.install_cancel", json!({})),
    ] {
        let err = remote.call(method, params).await.unwrap_err();
        assert_eq!(err.code, ErrorCode::Conflict, "{method}: {err:?}");
    }

    server.stop().await;
}

#[tokio::test]
async fn capture_audio_chunked_flow_create_handoffs_and_people_resolve() {
    let mut specs = None;
    let server = TestServer::start_with(|c| {
        specs = Some(HoldingAdapter::install(c));
        c.engine.max_runs = 4;
    })
    .await;
    let mut specs = specs.unwrap();
    let mut client = server.client().await;

    let company_id = client.ok("companies.create", json!({"name": "Acme"})).await["company"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    client
        .ok("events.subscribe", json!({"company_id": company_id}))
        .await;

    // Seed a person via capture.create.
    let seed = client
        .ok(
            "capture.create",
            json!({
                "company_id": company_id,
                "text": "Intro note for Sarah.",
                "source": "web_text",
                "create_people": [{
                    "name": "Sarah Chen",
                    "aliases": ["Sara"],
                    "email": "sarah@example.com",
                    "role": "Product Designer",
                    "handles": {"slack": "@sarah"}
                }]
            }),
        )
        .await;
    assert_eq!(seed["created_people"], json!(["people/sarah-chen.md"]));
    assert!(seed["note_path"].as_str().unwrap().starts_with("notes/"));
    let ev = client.event_named("memory.changed").await;
    assert!(ev["data"]["change"]["changed"] == true);

    // capture.audio_start fails while voice mode is off.
    let err = client
        .call("capture.audio_start", json!({"total_bytes": 44}))
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::Conflict);

    // Configure voice API against stand-in.
    let standin =
        VoiceApiStandin::start("sk-cap-key", "Follow up with Sarah Chen about Q1 roadmap.").await;
    client
        .ok(
            "voice.configure",
            json!({
                "mode": "api",
                "api_url": standin.url,
                "api_key": "sk-cap-key"
            }),
        )
        .await;

    // Bounds checks: > 10 MiB and > 300 s rejected.
    let err = client
        .call(
            "capture.audio_start",
            json!({"total_bytes": 10 * 1024 * 1024 + 1}),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::Invalid);
    let err = client
        .call(
            "capture.audio_start",
            json!({"total_bytes": 100, "duration_s": 301}),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::Invalid);

    // Bad magic bytes (SVG) rejected on finish and staged file removed.
    let svg = b"<svg xmlns='http://www.w3.org/2000/svg'/>";
    let bad = client
        .ok("capture.audio_start", json!({"total_bytes": svg.len()}))
        .await;
    let bad_id = bad["upload_id"].as_str().unwrap().to_owned();
    let bad_stage = server
        .dir
        .path()
        .join("data/tmp")
        .join(format!("capture-stage-{bad_id}.tmp"));
    client
        .ok(
            "capture.audio_chunk",
            json!({
                "upload_id": bad_id,
                "offset": 0,
                "data_base64": base64::engine::general_purpose::STANDARD.encode(svg)
            }),
        )
        .await;
    let err = client
        .call("capture.audio_finish", json!({"upload_id": bad_id}))
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::Invalid);
    assert!(!bad_stage.exists());

    // Happy path chunked WAV upload + offset mismatch check + mention resolution.
    let wav = minimal_wav();
    let mid = wav.len() / 2;
    let started = client
        .ok(
            "capture.audio_start",
            json!({
                "company_id": company_id,
                "file_name": "note.wav",
                "mime_type": "audio/wav",
                "total_bytes": wav.len(),
                "duration_s": 14
            }),
        )
        .await;
    assert_eq!(started["chunk_size"], 524_288);
    let uid = started["upload_id"].as_str().unwrap().to_owned();
    let stage_path = server
        .dir
        .path()
        .join("data/tmp")
        .join(format!("capture-stage-{uid}.tmp"));
    assert!(stage_path.exists());

    // Wrong offset rejected.
    let err = client
        .call(
            "capture.audio_chunk",
            json!({
                "upload_id": uid,
                "offset": 5,
                "data_base64": base64::engine::general_purpose::STANDARD.encode(&wav[..mid])
            }),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::Invalid);

    // Send both chunks sequentially.
    let c1 = client
        .ok(
            "capture.audio_chunk",
            json!({
                "upload_id": uid,
                "offset": 0,
                "data_base64": base64::engine::general_purpose::STANDARD.encode(&wav[..mid])
            }),
        )
        .await;
    assert_eq!(c1["received_bytes"], mid as u64);
    let c2 = client
        .ok(
            "capture.audio_chunk",
            json!({
                "upload_id": uid,
                "offset": mid as u64,
                "data_base64": base64::engine::general_purpose::STANDARD.encode(&wav[mid..])
            }),
        )
        .await;
    assert_eq!(c2["received_bytes"], wav.len() as u64);

    let finished = client
        .ok(
            "capture.audio_finish",
            json!({"upload_id": uid, "company_id": company_id}),
        )
        .await;
    assert_eq!(
        finished["transcript"],
        "Follow up with Sarah Chen about Q1 roadmap."
    );
    assert_eq!(finished["duration_s"], 14);
    assert_eq!(
        finished["people_matches"][0]["candidates"][0]["path"],
        "people/sarah-chen.md"
    );
    assert!(!stage_path.exists());

    // Abort deletes staged file immediately.
    let ab = client
        .ok("capture.audio_start", json!({"total_bytes": 16}))
        .await;
    let ab_id = ab["upload_id"].as_str().unwrap().to_owned();
    let ab_path = server
        .dir
        .path()
        .join("data/tmp")
        .join(format!("capture-stage-{ab_id}.tmp"));
    assert!(ab_path.exists());
    let ab_res = client
        .ok("capture.audio_abort", json!({"upload_id": ab_id}))
        .await;
    assert_eq!(ab_res["aborted"], true);
    assert!(!ab_path.exists());

    // Task handoff (team agent) + MCP people_resolve.
    let worker_id = client
        .ok(
            "agents.create",
            json!({
                "company_id": company_id,
                "name": "Worker",
                "title": "Engineer",
                "adapter": "claude_code"
            }),
        )
        .await["agent"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let handoff = client
        .ok(
            "capture.create",
            json!({
                "company_id": company_id,
                "title": "Roadmap follow-up",
                "text": "Follow up with Sarah Chen.",
                "source": "web_voice",
                "audio_duration_s": 14,
                "people_paths": ["people/sarah-chen.md"],
                "handoff_agent_id": worker_id,
                "handoff_mode": "task"
            }),
        )
        .await;
    let task_id = handoff["task_id"].as_str().unwrap();
    let task = client
        .ok(
            "tasks.get",
            json!({"company_id": company_id, "task_id": task_id}),
        )
        .await["task"]
        .clone();
    assert_eq!(task["kind"], "work");
    assert!(
        task["description"]
            .as_str()
            .unwrap()
            .contains(handoff["note_path"].as_str().unwrap())
    );

    // people.resolve RPC.
    let resolved = client
        .ok(
            "people.resolve",
            json!({
                "company_id": company_id,
                "queries": ["Sarah Chen", "@sarah", "nobody"]
            }),
        )
        .await;
    assert_eq!(resolved["results"].as_array().unwrap().len(), 3);
    assert_eq!(resolved["results"][0]["candidates"][0]["tier"], "exact");
    assert_eq!(
        resolved["results"][1]["candidates"][0]["matched_field"],
        "handles.slack"
    );
    assert!(
        resolved["results"][2]["candidates"]
            .as_array()
            .unwrap()
            .is_empty()
    );

    // MCP people_resolve using the worker's run token.
    let spec = next_run(&mut specs).await;
    let token = spec.mcp.unwrap().token;
    let (status, body) = http_post(
        &server.url("/mcp"),
        Some(&token),
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "people_resolve",
                "arguments": {"query": "sarah@example.com"}
            }
        }),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let tool_text = body["result"]["content"][0]["text"].as_str().unwrap();
    let parsed: Value = serde_json::from_str(tool_text).unwrap();
    assert_eq!(parsed["candidates"][0]["slug"], "sarah-chen");

    // Independent assistant handoff creates then appends to TaskKind::Chat thread.
    let indie_id = client
        .ok(
            "agents.create",
            json!({
                "company_id": company_id,
                "name": "Coach",
                "title": "Assistant",
                "adapter": "claude_code",
                "independent": true,
                "paused": true
            }),
        )
        .await["agent"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let chat1 = client
        .ok(
            "capture.create",
            json!({
                "company_id": company_id,
                "text": "First assistant thought.",
                "source": "web_text",
                "handoff_agent_id": indie_id,
                "handoff_mode": "assistant_thread"
            }),
        )
        .await;
    let thread_id = chat1["task_id"].as_str().unwrap().to_owned();
    let chat_task = client
        .ok(
            "tasks.get",
            json!({"company_id": company_id, "task_id": thread_id}),
        )
        .await["task"]
        .clone();
    assert_eq!(chat_task["kind"], "chat");

    let chat2 = client
        .ok(
            "capture.create",
            json!({
                "company_id": company_id,
                "text": "Second assistant thought.",
                "source": "web_text",
                "handoff_agent_id": indie_id,
                "handoff_mode": "assistant_thread"
            }),
        )
        .await;
    assert_eq!(chat2["task_id"].as_str().unwrap(), thread_id);

    // A newer thread changes nothing: a note goes to the main chat, also of an agent in the team.
    client
        .ok(
            "assistants.create_thread",
            json!({"company_id": company_id, "agent_id": indie_id, "message": "Something else"}),
        )
        .await;
    let ada = client
        .ok(
            "agents.create",
            json!({"company_id": company_id, "name": "Ada", "title": "Engineer",
                   "adapter": "claude_code", "paused": true}),
        )
        .await["agent"]["id"]
        .clone();
    for (agent, chat) in [(json!(indie_id), Some(&thread_id)), (ada, None)] {
        let made = client
            .ok(
                "capture.create",
                json!({
                    "company_id": company_id,
                    "text": "Third thought.",
                    "source": "web_text",
                    "handoff_agent_id": agent,
                    "handoff_mode": "assistant_thread"
                }),
            )
            .await;
        let opened = client
            .ok(
                "bot_chats.open",
                json!({"company_id": company_id, "agent_id": agent}),
            )
            .await;
        assert_eq!(made["task_id"], opened["chat"]["task_id"]);
        if let Some(chat) = chat {
            assert_eq!(made["task_id"], json!(chat));
        }
    }

    standin.handle.abort();
    server.stop().await;
}

#[tokio::test]
async fn graceful_shutdown_deletes_staged_audio_and_hardening_bounds_hold() {
    // Part 1: Graceful shutdown deletes partially uploaded staging file before stop() returns.
    let stage_path = {
        let server = TestServer::start().await;
        let mut client = server.client().await;
        client.ok("voice.configure", json!({"mode": "local"})).await;
        let started = client
            .ok("capture.audio_start", json!({"total_bytes": 100}))
            .await;
        let uid = started["upload_id"].as_str().unwrap().to_owned();
        client
            .ok(
                "capture.audio_chunk",
                json!({
                    "upload_id": uid,
                    "offset": 0,
                    "data_base64": base64::engine::general_purpose::STANDARD.encode(b"RIFF\x24\x00\x00\x00WAVE")
                }),
            )
            .await;
        let p = server
            .dir
            .path()
            .join("data/tmp")
            .join(format!("capture-stage-{uid}.tmp"));
        assert!(p.exists());
        // Keep data_dir alive while checking right after stop().
        let tmp_keep = server.dir.path().to_path_buf();
        server.server.shutdown().await;
        assert!(
            !p.exists(),
            "staged file must be deleted before shutdown returns"
        );
        let _ = tmp_keep;
        p
    };
    assert!(!stage_path.exists());

    // Part 2: Duration enforcement (omitted/understated), bounds, archived handoff, redirects,
    // mismatched company_id, and URL credential rejection.
    let server = TestServer::start().await;
    let mut client = server.client().await;
    let c1 = client
        .ok("companies.create", json!({"name": "Alpha"}))
        .await["company"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let c2 = client.ok("companies.create", json!({"name": "Beta"})).await["company"]["id"]
        .as_str()
        .unwrap()
        .to_owned();

    // URL with embedded credentials rejected.
    let err = client
        .call(
            "voice.configure",
            json!({"api_url": "https://user:pass@api.example.com/v1/audio/transcriptions"}),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::Invalid);

    // Redirecting voice API stand-in is never followed.
    let redirect_app = Router::new().route(
        "/v1/audio/transcriptions",
        post(|| async {
            (
                axum::http::StatusCode::FOUND,
                [("location", "https://example.com/evil")],
            )
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let raddr = listener.local_addr().unwrap();
    let rhandle = tokio::spawn(async move {
        let _ = axum::serve(listener, redirect_app).await;
    });
    client
        .ok(
            "voice.configure",
            json!({
                "mode": "api",
                "api_url": format!("http://{raddr}/v1/audio/transcriptions"),
                "api_key": "sk-test"
            }),
        )
        .await;

    let wav = minimal_wav();
    let s = client
        .ok("capture.audio_start", json!({"total_bytes": wav.len()}))
        .await;
    let uid = s["upload_id"].as_str().unwrap().to_owned();
    client
        .ok(
            "capture.audio_chunk",
            json!({
                "upload_id": uid,
                "offset": 0,
                "data_base64": base64::engine::general_purpose::STANDARD.encode(&wav)
            }),
        )
        .await;
    let err = client
        .call("capture.audio_finish", json!({"upload_id": uid}))
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::Internal);
    assert!(err.message.contains("302"), "{err:?}");
    rhandle.abort();

    // Understated/omitted duration_s with a genuinely > 300s WAV header is rejected.
    // Build a valid-extent 8-bit mono 100 Hz PCM WAV of 301s (30,100 data bytes + 44-byte header).
    let data_bytes = 30_100u32;
    let mut long_wav = Vec::with_capacity(44 + data_bytes as usize);
    long_wav.extend_from_slice(b"RIFF");
    long_wav.extend_from_slice(&(36u32 + data_bytes).to_le_bytes());
    long_wav.extend_from_slice(b"WAVE");
    long_wav.extend_from_slice(b"fmt ");
    long_wav.extend_from_slice(&16u32.to_le_bytes());
    long_wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    long_wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    long_wav.extend_from_slice(&100u32.to_le_bytes()); // sample_rate
    long_wav.extend_from_slice(&100u32.to_le_bytes()); // byte_rate
    long_wav.extend_from_slice(&1u16.to_le_bytes()); // block_align
    long_wav.extend_from_slice(&8u16.to_le_bytes()); // bits_per_sample
    long_wav.extend_from_slice(b"data");
    long_wav.extend_from_slice(&data_bytes.to_le_bytes());
    long_wav.resize(44 + data_bytes as usize, 0);
    let s_long = client
        .ok(
            "capture.audio_start",
            json!({"total_bytes": long_wav.len(), "duration_s": 5}),
        )
        .await;
    let uid_long = s_long["upload_id"].as_str().unwrap().to_owned();
    client
        .ok(
            "capture.audio_chunk",
            json!({
                "upload_id": uid_long,
                "offset": 0,
                "data_base64": base64::engine::general_purpose::STANDARD.encode(&long_wav)
            }),
        )
        .await;
    let err = client
        .call("capture.audio_finish", json!({"upload_id": uid_long}))
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::Invalid);
    assert!(err.message.contains("5 minutes"), "{err:?}");

    // Omitted duration_s with > 300s WAV is also rejected.
    let s_long2 = client
        .ok(
            "capture.audio_start",
            json!({"total_bytes": long_wav.len()}),
        )
        .await;
    let uid_long2 = s_long2["upload_id"].as_str().unwrap().to_owned();
    client
        .ok(
            "capture.audio_chunk",
            json!({
                "upload_id": uid_long2,
                "offset": 0,
                "data_base64": base64::engine::general_purpose::STANDARD.encode(&long_wav)
            }),
        )
        .await;
    let err = client
        .call("capture.audio_finish", json!({"upload_id": uid_long2}))
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::Invalid);

    // Mismatched company_id between audio_start and audio_finish is rejected.
    let s_cid = client
        .ok(
            "capture.audio_start",
            json!({"company_id": c1, "total_bytes": wav.len()}),
        )
        .await;
    let uid_cid = s_cid["upload_id"].as_str().unwrap().to_owned();
    client
        .ok(
            "capture.audio_chunk",
            json!({
                "upload_id": uid_cid,
                "offset": 0,
                "data_base64": base64::engine::general_purpose::STANDARD.encode(&wav)
            }),
        )
        .await;
    let err = client
        .call(
            "capture.audio_finish",
            json!({"upload_id": uid_cid, "company_id": c2}),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::Invalid);

    // Over-limit base64 rejected before decode.
    let err = client
        .call(
            "capture.audio_chunk",
            json!({
                "upload_id": "nonexistent",
                "offset": 0,
                "data_base64": "A".repeat(699_053)
            }),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::Invalid);

    // Over-limit people.resolve queries rejected.
    let many_queries: Vec<String> = (0..65).map(|i| format!("q{i}")).collect();
    let err = client
        .call(
            "people.resolve",
            json!({"company_id": c1, "queries": many_queries}),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::Invalid);

    // Over-limit create_people rejected.
    let many_people: Vec<Value> = (0..33)
        .map(|i| json!({"name": format!("Person {i}")}))
        .collect();
    let err = client
        .call(
            "capture.create",
            json!({"company_id": c1, "text": "hi", "source": "web_text", "create_people": many_people}),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::Invalid);

    // Invalid handle key rejected.
    let err = client
        .call(
            "capture.create",
            json!({
                "company_id": c1,
                "text": "hi",
                "source": "web_text",
                "create_people": [{"name": "Alice", "handles": {"bad:key": "@alice"}}]
            }),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::Invalid);

    // Archived handoff_agent_id fails before writing memory (no note/person created).
    let agent_id = client
        .ok(
            "agents.create",
            json!({
                "company_id": c1,
                "name": "Temp",
                "title": "Worker",
                "adapter": "claude_code",
                "paused": true
            }),
        )
        .await["agent"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    client
        .ok(
            "agents.archive",
            json!({"company_id": c1, "agent_id": agent_id}),
        )
        .await;
    let err = client
        .call(
            "capture.create",
            json!({
                "company_id": c1,
                "text": "Should not be written.",
                "source": "web_text",
                "create_people": [{"name": "Ghost"}],
                "handoff_agent_id": agent_id
            }),
        )
        .await
        .unwrap_err();
    assert!(
        matches!(err.code, ErrorCode::Conflict | ErrorCode::NotFound),
        "{err:?}"
    );
    let pages = client.ok("memory.list", json!({"company_id": c1})).await["pages"]
        .as_array()
        .unwrap()
        .clone();
    assert!(
        pages.is_empty(),
        "memory must not be touched on archived agent: {pages:?}"
    );

    server.stop().await;
}

#[tokio::test]
async fn personal_todo_capture_and_task_rpc_are_owner_only_at_level_63() {
    assert_eq!(zerohead_core::PERSONAL_TODOS_API_LEVEL, 63);
    const { assert!(API_LEVEL >= zerohead_core::PERSONAL_TODOS_API_LEVEL) };
    let server = TestServer::start().await;
    let mut client = server.client().await;
    let company = client
        .ok("companies.create", json!({"name":"Studio"}))
        .await["company"]["id"]
        .clone();
    let db = server
        .server
        .store()
        .company(&zerohead_core::CompanyId::from(company.as_str().unwrap()))
        .unwrap();
    let agent = client
        .ok(
            "agents.create",
            json!({"company_id":company,"name":"Editor","title":"Editor","adapter":"claude_code"}),
        )
        .await["agent"]["id"]
        .clone();
    let mut params = json!({"company_id":company,"text":"Buy milk","source":"web_text","handoff_mode":"personal_todo","handoff_agent_id":agent});
    assert_eq!(
        client
            .call("capture.create", params.clone())
            .await
            .unwrap_err()
            .code,
        ErrorCode::Invalid
    );
    params.as_object_mut().unwrap().remove("handoff_agent_id");
    let saved = client.ok("capture.create", params).await;
    let id = &saved["task_id"];
    let base = json!({"company_id":company,"task_id":id});
    let task = client.ok("tasks.get", base.clone()).await["task"].clone();
    assert_eq!(task["kind"], "personal");
    assert_eq!(task["created_by"], "user");
    assert_eq!(task["priority"], "medium");
    assert_eq!(task["status"], "todo");
    assert!(
        task["description"]
            .as_str()
            .unwrap()
            .contains(saved["note_path"].as_str().unwrap())
    );
    for (field, value) in [
        ("assignee_agent_id", agent.clone()),
        ("assignee_team_id", json!("team")),
        ("asked_agent_id", agent.clone()),
        ("routine_id", json!("routine")),
        ("model_override", json!("model")),
        ("effort_override", json!("high")),
        ("workspace_mode", json!("in_place")),
    ] {
        let mut create = json!({"company_id": company, "kind":"personal", "title":"Invalid"});
        create[field] = value.clone();
        assert_eq!(
            client.call("tasks.create", create).await.unwrap_err().code,
            ErrorCode::Invalid
        );
        let mut change = base.clone();
        change[field] = value;
        assert_eq!(
            client.call("tasks.update", change).await.unwrap_err().code,
            ErrorCode::Invalid
        );
    }
    client
        .ok(
            "tasks.comment",
            json!({"company_id":company,"task_id":id,"body":"/status"}),
        )
        .await;
    assert!(
        client
            .call(
                "agents.run_now",
                json!({"company_id":company,"agent_id":agent,"task_id":id})
            )
            .await
            .is_err()
    );
    client
        .ok("tasks.create", json!({"company_id":company,"title":"Work"}))
        .await;
    assert_eq!(
        client.ok("tasks.list", json!({"company_id":company})).await["tasks"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        client
            .ok(
                "tasks.list",
                json!({"company_id":company,"kind":"personal"})
            )
            .await["tasks"],
        json!([task])
    );
    assert!(db.pending_wakeups().unwrap().is_empty());
    assert!(db.list_runs(&Default::default(), 100).unwrap().is_empty());
    let work = client
        .ok(
            "tasks.update",
            json!({"company_id":company,"task_id":id,"kind":"work","assignee_agent_id":agent}),
        )
        .await;
    assert_eq!(work["task"]["kind"], "work");
    assert_eq!(work["task"]["assignee_agent_id"], agent);
}
