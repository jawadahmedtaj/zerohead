//! Ring-buffered console, failed-network, and policy-event diagnostics plus trace export.

use std::collections::{HashMap, VecDeque};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use zerohead_core::now_ms;

use crate::security::frame_untrusted_content;

/// Default maximum entries retained per diagnostics ring buffer.
pub const DEFAULT_DIAGNOSTICS_CAPACITY: usize = 200;

/// One captured browser console log, warning, error, or uncaught exception.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConsoleEntry {
    pub timestamp_ms: i64,
    pub tab_id: String,
    pub level: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_number: Option<i64>,
}

/// One captured failed network request (`Network.loadingFailed` or HTTP status `>= 400`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkFailureEntry {
    pub timestamp_ms: i64,
    pub tab_id: String,
    pub request_id: String,
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub method: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<u16>,
    pub error_text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource_type: Option<String>,
}

/// One recorded navigation or redirect security-policy decision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolicyEventEntry {
    pub timestamp_ms: i64,
    pub tab_id: String,
    pub url: String,
    pub allowed: bool,
    pub reason: String,
}

/// Summary of an active tab included in a diagnostics export.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiagnosticsTabSummary {
    pub tab_id: String,
    pub url: String,
    pub title: String,
    pub active: bool,
}

/// Structured trace/diagnostics export for a managed browser session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserDiagnosticsExport {
    pub company_id: String,
    pub exported_at_ms: i64,
    pub profile_dir: String,
    pub tabs: Vec<DiagnosticsTabSummary>,
    pub console: Vec<ConsoleEntry>,
    pub failed_network: Vec<NetworkFailureEntry>,
    pub policy_events: Vec<PolicyEventEntry>,
}

impl BrowserDiagnosticsExport {
    /// Serializes this export as compact JSON wrapped in explicit untrusted-data framing
    /// delimiters (since console messages, URLs, and titles originate from untrusted pages).
    pub fn to_framed_json(&self) -> String {
        let raw = serde_json::to_string_pretty(self).unwrap_or_else(|_| "{}".to_owned());
        frame_untrusted_content("browser_diagnostics", None, &raw)
    }
}

#[derive(Debug, Clone)]
struct PendingRequestMeta {
    url: String,
    method: Option<String>,
    resource_type: Option<String>,
}

/// Bounded ring-buffer collector for console logs, failed network requests, and policy events.
#[derive(Debug)]
pub struct DiagnosticsCollector {
    capacity: usize,
    console: VecDeque<ConsoleEntry>,
    failed_network: VecDeque<NetworkFailureEntry>,
    policy_events: VecDeque<PolicyEventEntry>,
    pending_requests: HashMap<String, PendingRequestMeta>,
}

impl Default for DiagnosticsCollector {
    fn default() -> Self {
        Self::new(DEFAULT_DIAGNOSTICS_CAPACITY)
    }
}

impl DiagnosticsCollector {
    pub fn new(capacity: usize) -> Self {
        let cap = capacity.max(1);
        Self {
            capacity: cap,
            console: VecDeque::with_capacity(cap),
            failed_network: VecDeque::with_capacity(cap),
            policy_events: VecDeque::with_capacity(cap),
            pending_requests: HashMap::new(),
        }
    }

    pub fn push_console(&mut self, entry: ConsoleEntry) {
        push_bounded(&mut self.console, self.capacity, entry);
    }

    pub fn push_network_failure(&mut self, entry: NetworkFailureEntry) {
        push_bounded(&mut self.failed_network, self.capacity, entry);
    }

    pub fn push_policy_event(&mut self, tab_id: &str, url: &str, allowed: bool, reason: &str) {
        push_bounded(
            &mut self.policy_events,
            self.capacity,
            PolicyEventEntry {
                timestamp_ms: now_ms(),
                tab_id: tab_id.to_owned(),
                url: url.to_owned(),
                allowed,
                reason: reason.to_owned(),
            },
        );
    }

    /// Processes a CDP event payload from `Runtime`, `Log`, or `Network` domains.
    pub fn ingest_cdp_event(&mut self, tab_id: &str, method: &str, params: &Value) {
        match method {
            "Runtime.consoleAPICalled" => {
                let level = params
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or("log")
                    .to_owned();
                let text = params
                    .get("args")
                    .and_then(Value::as_array)
                    .map(|args| {
                        args.iter()
                            .map(format_remote_object)
                            .collect::<Vec<_>>()
                            .join(" ")
                    })
                    .unwrap_or_default();
                let frame = params
                    .get("stackTrace")
                    .and_then(|st| st.get("callFrames"))
                    .and_then(Value::as_array)
                    .and_then(|frames| frames.first());
                let url = frame
                    .and_then(|f| f.get("url"))
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned);
                let line_number = frame
                    .and_then(|f| f.get("lineNumber"))
                    .and_then(Value::as_i64);
                self.push_console(ConsoleEntry {
                    timestamp_ms: now_ms(),
                    tab_id: tab_id.to_owned(),
                    level,
                    text,
                    url,
                    line_number,
                });
            }
            "Runtime.exceptionThrown" => {
                let details = params.get("exceptionDetails");
                let text = details
                    .and_then(|d| {
                        d.get("exception")
                            .and_then(|e| e.get("description"))
                            .and_then(Value::as_str)
                            .or_else(|| d.get("text").and_then(Value::as_str))
                    })
                    .unwrap_or("Uncaught exception")
                    .to_owned();
                let url = details
                    .and_then(|d| d.get("url"))
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned);
                let line_number = details
                    .and_then(|d| d.get("lineNumber"))
                    .and_then(Value::as_i64);
                self.push_console(ConsoleEntry {
                    timestamp_ms: now_ms(),
                    tab_id: tab_id.to_owned(),
                    level: "exception".to_owned(),
                    text,
                    url,
                    line_number,
                });
            }
            "Log.entryAdded" => {
                if let Some(entry) = params.get("entry") {
                    let level = entry
                        .get("level")
                        .and_then(Value::as_str)
                        .unwrap_or("info")
                        .to_owned();
                    let text = entry
                        .get("text")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned();
                    let url = entry
                        .get("url")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .map(ToOwned::to_owned);
                    let line_number = entry.get("lineNumber").and_then(Value::as_i64);
                    self.push_console(ConsoleEntry {
                        timestamp_ms: now_ms(),
                        tab_id: tab_id.to_owned(),
                        level,
                        text,
                        url,
                        line_number,
                    });
                }
            }
            "Network.requestWillBeSent" => {
                if let Some(request_id) = params.get("requestId").and_then(Value::as_str) {
                    let req = params.get("request");
                    let url = req
                        .and_then(|r| r.get("url"))
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned();
                    let method = req
                        .and_then(|r| r.get("method"))
                        .and_then(Value::as_str)
                        .map(ToOwned::to_owned);
                    let resource_type = params
                        .get("type")
                        .and_then(Value::as_str)
                        .map(ToOwned::to_owned);
                    // Keep pending request metadata bounded so long sessions don't leak memory.
                    if self.pending_requests.len() >= self.capacity.saturating_mul(4) {
                        self.pending_requests.clear();
                    }
                    self.pending_requests.insert(
                        request_id.to_owned(),
                        PendingRequestMeta {
                            url,
                            method,
                            resource_type,
                        },
                    );
                }
            }
            "Network.loadingFailed" => {
                let request_id = params
                    .get("requestId")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                let meta = self.pending_requests.remove(&request_id);
                let error_text = params
                    .get("errorText")
                    .and_then(Value::as_str)
                    .unwrap_or("net::ERR_FAILED")
                    .to_owned();
                let resource_type = params
                    .get("type")
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned)
                    .or_else(|| meta.as_ref().and_then(|m| m.resource_type.clone()));
                self.push_network_failure(NetworkFailureEntry {
                    timestamp_ms: now_ms(),
                    tab_id: tab_id.to_owned(),
                    request_id,
                    url: meta.as_ref().map(|m| m.url.clone()).unwrap_or_default(),
                    method: meta.and_then(|m| m.method),
                    status: None,
                    error_text,
                    resource_type,
                });
            }
            "Network.responseReceived" => {
                let request_id = params
                    .get("requestId")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                let meta = self.pending_requests.remove(&request_id);
                if let Some(response) = params.get("response") {
                    let status = response
                        .get("status")
                        .and_then(Value::as_u64)
                        .and_then(|s| u16::try_from(s).ok());
                    if let Some(code) = status.filter(|&code| code >= 400) {
                        let url = response
                            .get("url")
                            .and_then(Value::as_str)
                            .map(ToOwned::to_owned)
                            .or_else(|| meta.as_ref().map(|m| m.url.clone()))
                            .unwrap_or_default();
                        let status_text = response
                            .get("statusText")
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                            .unwrap_or("HTTP error");
                        let resource_type = params
                            .get("type")
                            .and_then(Value::as_str)
                            .map(ToOwned::to_owned)
                            .or_else(|| meta.as_ref().and_then(|m| m.resource_type.clone()));
                        self.push_network_failure(NetworkFailureEntry {
                            timestamp_ms: now_ms(),
                            tab_id: tab_id.to_owned(),
                            request_id,
                            url,
                            method: meta.and_then(|m| m.method),
                            status: Some(code),
                            error_text: format!("HTTP {code} {status_text}"),
                            resource_type,
                        });
                    }
                }
            }
            "Network.loadingFinished" => {
                if let Some(request_id) = params.get("requestId").and_then(Value::as_str) {
                    self.pending_requests.remove(request_id);
                }
            }
            _ => {}
        }
    }

    pub fn console_entries(&self) -> Vec<ConsoleEntry> {
        self.console.iter().cloned().collect()
    }

    pub fn network_failures(&self) -> Vec<NetworkFailureEntry> {
        self.failed_network.iter().cloned().collect()
    }

    pub fn policy_events(&self) -> Vec<PolicyEventEntry> {
        self.policy_events.iter().cloned().collect()
    }

    pub fn export(
        &self,
        company_id: &str,
        profile_dir: &str,
        tabs: Vec<DiagnosticsTabSummary>,
    ) -> BrowserDiagnosticsExport {
        BrowserDiagnosticsExport {
            company_id: company_id.to_owned(),
            exported_at_ms: now_ms(),
            profile_dir: profile_dir.to_owned(),
            tabs,
            console: self.console_entries(),
            failed_network: self.network_failures(),
            policy_events: self.policy_events(),
        }
    }
}

fn push_bounded<T>(buf: &mut VecDeque<T>, capacity: usize, item: T) {
    if buf.len() >= capacity {
        buf.pop_front();
    }
    buf.push_back(item);
}

fn format_remote_object(arg: &Value) -> String {
    if let Some(val) = arg.get("value") {
        match val {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        }
    } else if let Some(desc) = arg.get("description").and_then(Value::as_str) {
        desc.to_owned()
    } else if let Some(ty) = arg.get("type").and_then(Value::as_str) {
        format!("[{ty}]")
    } else {
        arg.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::security::{UNTRUSTED_DATA_BEGIN, UNTRUSTED_DATA_END};
    use serde_json::json;

    #[test]
    fn ring_buffer_caps_entries_and_captures_console_and_failed_network() {
        let mut collector = DiagnosticsCollector::new(2);
        for i in 1..=3 {
            collector.ingest_cdp_event(
                "tab-1",
                "Runtime.consoleAPICalled",
                &json!({
                    "type": "error",
                    "args": [{"type": "string", "value": format!("err-{i}")}]
                }),
            );
        }
        let console = collector.console_entries();
        assert_eq!(console.len(), 2);
        assert_eq!(console[0].text, "err-2");
        assert_eq!(console[1].text, "err-3");

        collector.ingest_cdp_event(
            "tab-1",
            "Network.requestWillBeSent",
            &json!({
                "requestId": "req-1",
                "request": {"url": "https://example.com/api", "method": "POST"},
                "type": "Fetch"
            }),
        );
        collector.ingest_cdp_event(
            "tab-1",
            "Network.responseReceived",
            &json!({
                "requestId": "req-1",
                "type": "Fetch",
                "response": {"url": "https://example.com/api", "status": 500, "statusText": "Internal Server Error"}
            }),
        );
        collector.ingest_cdp_event(
            "tab-1",
            "Network.requestWillBeSent",
            &json!({
                "requestId": "req-2",
                "request": {"url": "https://example.com/ok", "method": "GET"},
                "type": "XHR"
            }),
        );
        collector.ingest_cdp_event(
            "tab-1",
            "Network.responseReceived",
            &json!({
                "requestId": "req-2",
                "type": "XHR",
                "response": {"url": "https://example.com/ok", "status": 200, "statusText": "OK"}
            }),
        );
        collector.ingest_cdp_event(
            "tab-1",
            "Network.requestWillBeSent",
            &json!({
                "requestId": "req-3",
                "request": {"url": "https://example.com/blocked", "method": "GET"},
                "type": "Document"
            }),
        );
        collector.ingest_cdp_event(
            "tab-1",
            "Network.loadingFailed",
            &json!({
                "requestId": "req-3",
                "errorText": "net::ERR_BLOCKED_BY_CLIENT",
                "type": "Document"
            }),
        );

        let failures = collector.network_failures();
        assert_eq!(failures.len(), 2);
        assert_eq!(failures[0].status, Some(500));
        assert_eq!(failures[0].method.as_deref(), Some("POST"));
        assert_eq!(failures[1].status, None);
        assert_eq!(failures[1].error_text, "net::ERR_BLOCKED_BY_CLIENT");

        let export = collector.export("cmp_1", "/tmp/profile", vec![]);
        let framed = export.to_framed_json();
        assert!(framed.starts_with(UNTRUSTED_DATA_BEGIN));
        assert!(framed.ends_with(UNTRUSTED_DATA_END));
        assert!(framed.contains("ERR_BLOCKED_BY_CLIENT"));
    }
}
