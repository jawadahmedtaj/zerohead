//! Direct pure-Rust Chrome DevTools Protocol (CDP) JSON-RPC client over WebSocket.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::{Mutex, broadcast, mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::Message;

use crate::{BrowserError, Result};

/// Default per-command CDP timeout.
pub const DEFAULT_CDP_COMMAND_TIMEOUT: Duration = Duration::from_secs(30);
const EVENT_BROADCAST_CAPACITY: usize = 1024;

/// One CDP protocol event received from Chromium (browser-level or target session-level).
#[derive(Debug, Clone, PartialEq)]
pub struct CdpEvent {
    pub method: String,
    pub params: Value,
    pub session_id: Option<String>,
}

#[derive(Debug, Serialize)]
struct CdpOutgoingRequest<'a> {
    id: u64,
    method: &'a str,
    params: Value,
    #[serde(rename = "sessionId", skip_serializing_if = "Option::is_none")]
    session_id: Option<&'a str>,
}

#[derive(Debug, Deserialize)]
struct CdpIncomingMessage {
    #[serde(default)]
    id: Option<u64>,
    #[serde(default)]
    result: Option<Value>,
    #[serde(default)]
    error: Option<CdpProtocolError>,
    #[serde(default)]
    method: Option<String>,
    #[serde(default)]
    params: Option<Value>,
    #[serde(default, rename = "sessionId")]
    session_id: Option<String>,
}

#[derive(Debug, Deserialize)]
struct CdpProtocolError {
    code: i64,
    message: String,
}

struct PendingCommand {
    method: String,
    tx: oneshot::Sender<Result<Value>>,
}

struct CdpClientInner {
    next_id: AtomicU64,
    closed: AtomicBool,
    outbound_tx: mpsc::UnboundedSender<String>,
    pending: Mutex<HashMap<u64, PendingCommand>>,
    events: broadcast::Sender<CdpEvent>,
    command_timeout: Duration,
    io_task: Mutex<Option<JoinHandle<()>>>,
}

/// Shareable async CDP JSON-RPC client backed by a single WebSocket connection.
#[derive(Clone)]
pub struct CdpClient {
    inner: Arc<CdpClientInner>,
}

impl std::fmt::Debug for CdpClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CdpClient")
            .field("closed", &self.inner.closed.load(Ordering::Acquire))
            .finish()
    }
}

impl CdpClient {
    /// Connects to a CDP WebSocket endpoint (e.g. `ws://127.0.0.1:<port>/devtools/browser/<id>`).
    pub async fn connect(ws_url: &str) -> Result<Self> {
        Self::connect_with_timeout(ws_url, DEFAULT_CDP_COMMAND_TIMEOUT).await
    }

    /// Connects to a CDP WebSocket endpoint with a custom per-command timeout.
    pub async fn connect_with_timeout(ws_url: &str, command_timeout: Duration) -> Result<Self> {
        let (ws_stream, _) = tokio_tungstenite::connect_async(ws_url)
            .await
            .map_err(|err| BrowserError::ConnectionClosed {
                reason: format!("failed to connect to CDP WebSocket `{ws_url}`: {err}"),
            })?;

        let (mut ws_write, mut ws_read) = ws_stream.split();
        let (outbound_tx, mut outbound_rx) = mpsc::unbounded_channel::<String>();
        let (events_tx, _) = broadcast::channel(EVENT_BROADCAST_CAPACITY);

        let inner = Arc::new(CdpClientInner {
            next_id: AtomicU64::new(1),
            closed: AtomicBool::new(false),
            outbound_tx,
            pending: Mutex::new(HashMap::new()),
            events: events_tx,
            command_timeout,
            io_task: Mutex::new(None),
        });

        let task_inner = Arc::clone(&inner);
        let handle = tokio::spawn(async move {
            let reason = loop {
                tokio::select! {
                    outbound = outbound_rx.recv() => {
                        match outbound {
                            Some(payload) => {
                                if let Err(err) = ws_write.send(Message::Text(payload.into())).await {
                                    break format!("WebSocket send error: {err}");
                                }
                            }
                            None => {
                                let _ = ws_write.send(Message::Close(None)).await;
                                break "CDP client closed".to_owned();
                            }
                        }
                    }
                    incoming = ws_read.next() => {
                        match incoming {
                            Some(Ok(Message::Text(text))) => {
                                handle_incoming(&task_inner, text.as_str()).await;
                            }
                            Some(Ok(Message::Ping(payload))) => {
                                let _ = ws_write.send(Message::Pong(payload)).await;
                            }
                            Some(Ok(Message::Close(_))) => {
                                break "remote peer closed WebSocket".to_owned();
                            }
                            Some(Ok(_)) => {}
                            Some(Err(err)) => {
                                break format!("WebSocket read error: {err}");
                            }
                            None => {
                                break "WebSocket stream ended".to_owned();
                            }
                        }
                    }
                }
            };
            task_inner.closed.store(true, Ordering::Release);
            let mut pending = task_inner.pending.lock().await;
            for (_, cmd) in pending.drain() {
                let _ = cmd.tx.send(Err(BrowserError::ConnectionClosed {
                    reason: reason.clone(),
                }));
            }
        });

        *inner.io_task.lock().await = Some(handle);
        Ok(Self { inner })
    }

    /// Subscribes to all incoming CDP events on this connection.
    pub fn subscribe(&self) -> broadcast::Receiver<CdpEvent> {
        self.inner.events.subscribe()
    }

    /// Returns `true` if the underlying WebSocket has closed.
    pub fn is_closed(&self) -> bool {
        self.inner.closed.load(Ordering::Acquire)
    }

    /// Sends a browser-level CDP command and awaits its JSON result.
    pub async fn send(&self, method: &str, params: Value) -> Result<Value> {
        self.send_inner(None, method, params).await
    }

    /// Sends a target-session-scoped CDP command (`sessionId` flattened mode) and awaits its result.
    pub async fn send_to_session(
        &self,
        session_id: &str,
        method: &str,
        params: Value,
    ) -> Result<Value> {
        self.send_inner(Some(session_id), method, params).await
    }

    async fn send_inner(
        &self,
        session_id: Option<&str>,
        method: &str,
        params: Value,
    ) -> Result<Value> {
        if self.is_closed() {
            return Err(BrowserError::ConnectionClosed {
                reason: "CDP connection is already closed".to_owned(),
            });
        }
        let id = self.inner.next_id.fetch_add(1, Ordering::Relaxed);
        let payload = serde_json::to_string(&CdpOutgoingRequest {
            id,
            method,
            params,
            session_id,
        })?;

        let (tx, rx) = oneshot::channel();
        {
            let mut pending = self.inner.pending.lock().await;
            pending.insert(
                id,
                PendingCommand {
                    method: method.to_owned(),
                    tx,
                },
            );
        }

        if self.inner.outbound_tx.send(payload).is_err() {
            self.inner.pending.lock().await.remove(&id);
            return Err(BrowserError::ConnectionClosed {
                reason: "CDP writer channel closed".to_owned(),
            });
        }

        match tokio::time::timeout(self.inner.command_timeout, rx).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err(BrowserError::ConnectionClosed {
                reason: format!("CDP response channel dropped for `{method}`"),
            }),
            Err(_) => {
                self.inner.pending.lock().await.remove(&id);
                Err(BrowserError::CdpTimeout {
                    method: method.to_owned(),
                })
            }
        }
    }

    /// Closes the CDP connection and aborts its background I/O task.
    pub async fn close(&self) {
        self.inner.closed.store(true, Ordering::Release);
        if let Some(handle) = self.inner.io_task.lock().await.take() {
            handle.abort();
        }
        let mut pending = self.inner.pending.lock().await;
        for (_, cmd) in pending.drain() {
            let _ = cmd.tx.send(Err(BrowserError::ConnectionClosed {
                reason: "CDP client closed".to_owned(),
            }));
        }
    }
}

async fn handle_incoming(inner: &Arc<CdpClientInner>, text: &str) {
    let Ok(msg) = serde_json::from_str::<CdpIncomingMessage>(text) else {
        tracing::debug!("ignoring unparseable CDP frame");
        return;
    };

    if let Some(id) = msg.id {
        let pending = inner.pending.lock().await.remove(&id);
        if let Some(cmd) = pending {
            let response = if let Some(err) = msg.error {
                Err(BrowserError::CdpProtocol {
                    method: cmd.method,
                    code: err.code,
                    message: err.message,
                })
            } else {
                Ok(msg.result.unwrap_or_else(|| serde_json::json!({})))
            };
            let _ = cmd.tx.send(response);
        }
    } else if let Some(method) = msg.method {
        let _ = inner.events.send(CdpEvent {
            method,
            params: msg.params.unwrap_or_else(|| serde_json::json!({})),
            session_id: msg.session_id,
        });
    }
}
