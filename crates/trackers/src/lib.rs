//! Direct, bounded tracker clients. Provider errors never carry request or response data.
#![forbid(unsafe_code)]

mod clickup;
mod linear;
pub mod vault;

use async_trait::async_trait;
use http::{HeaderMap, header::AUTHORIZATION};
use reqwest::{Client, RequestBuilder};
use serde_json::Value;
use std::time::Duration;
use zerohead_connectors::Secret;
use zerohead_core::{TaskPriority, TrackerAuthKind, TrackerKind};

pub use clickup::ClickUp;
pub use linear::Linear;

#[derive(Debug, thiserror::Error)]
pub enum TrackerError {
    #[error("tracker authorization failed")]
    Auth,
    #[error("tracker request failed")]
    Transport,
    #[error("tracker returned HTTP {0}")]
    Http(u16),
    #[error("invalid tracker response")]
    Invalid,
    #[error("tracker response exceeded the size or page limit")]
    Limit,
    #[error("invalid tracker webhook signature")]
    Signature,
}

type Result<T> = std::result::Result<T, TrackerError>;

#[derive(Debug)]
pub struct TrackerAuth {
    pub kind: TrackerAuthKind,
    pub token: Secret,
}

#[derive(Debug)]
pub struct TrackerWorkspaceInfo {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone)]
pub struct TrackerTargetState {
    pub id: String,
    pub name: String,
    pub state_type: Option<String>,
}

#[derive(Debug)]
pub struct TrackerContainer {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub workspace_id: String,
    pub states: Vec<TrackerTargetState>,
}

pub struct TrackerPullScope {
    pub workspace_id: String,
    /// (kind, provider id), e.g. ("list", "123").
    pub containers: Vec<(String, String)>,
}

#[derive(Debug)]
pub struct TrackerComment {
    pub id: String,
    pub body: String,
}

#[derive(Debug)]
pub struct TrackerTicket {
    pub id: String,
    pub key: String,
    pub url: String,
    pub container_id: String,
    pub title: String,
    pub description: String,
    pub priority: Option<TaskPriority>,
    pub state: TrackerTargetState,
    pub updated_at: i64,
    pub comments: Vec<TrackerComment>,
}

#[derive(Debug)]
pub struct TrackerPullBatch {
    pub tickets: Vec<TrackerTicket>,
    pub cursor: String,
}

#[derive(Debug)]
pub struct TrackerPushReceipt {
    /// Provider clock, in milliseconds. A delayed pull may predate a successful status write.
    pub external_updated_at: Option<i64>,
    pub external_comment_id: Option<String>,
}

/// A verified delivery is only a hint to pull. Nothing in the payload is trusted as a change.
#[derive(Debug)]
pub struct TrackerWebhookSignal;

#[async_trait]
pub trait TrackerProvider: Send + Sync {
    fn kind(&self) -> TrackerKind;
    async fn test_connection(&self, auth: &TrackerAuth) -> Result<TrackerWorkspaceInfo>;
    async fn discover_containers(&self, auth: &TrackerAuth) -> Result<Vec<TrackerContainer>>;
    async fn pull_changes(
        &self,
        auth: &TrackerAuth,
        scope: &TrackerPullScope,
        cursor: Option<&str>,
    ) -> Result<TrackerPullBatch>;
    async fn push_status(
        &self,
        auth: &TrackerAuth,
        external_id: &str,
        state: &TrackerTargetState,
    ) -> Result<TrackerPushReceipt>;
    async fn push_comment(
        &self,
        auth: &TrackerAuth,
        external_id: &str,
        body: &str,
    ) -> Result<TrackerPushReceipt>;
    fn verify_webhook(
        &self,
        secret: &Secret,
        headers: &HeaderMap,
        raw_body: &[u8],
    ) -> Result<Option<TrackerWebhookSignal>> {
        let header = match self.kind() {
            TrackerKind::Linear => "linear-signature",
            TrackerKind::ClickUp => "x-signature",
        };
        let bytes = headers
            .get(header)
            .filter(|h| h.len() == 64)
            .ok_or(TrackerError::Signature)?
            .as_bytes();
        let mut signature = [0; 32];
        for (byte, pair) in signature.iter_mut().zip(bytes.as_chunks::<2>().0) {
            let hex = |c: u8| (c as char).to_digit(16).ok_or(TrackerError::Signature);
            *byte = (hex(pair[0])? * 16 + hex(pair[1])?) as u8;
        }
        if !secret.verify_hmac_sha256(raw_body, &signature) {
            return Err(TrackerError::Signature);
        }
        Ok(Some(TrackerWebhookSignal))
    }
}

pub fn provider_for(kind: TrackerKind) -> Box<dyn TrackerProvider> {
    match kind {
        TrackerKind::Linear => Box::new(Linear::default()),
        TrackerKind::ClickUp => Box::new(ClickUp::default()),
    }
}

const MAX_BODY: usize = 4 * 1024 * 1024;
const MAX_PAGES: usize = 100;
const MAX_BATCH: usize = 32 * 1024 * 1024;

struct Transport {
    base: String,
    client: Option<Client>,
}

impl Transport {
    fn new(base: &str) -> Self {
        let client = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .https_only(!cfg!(any(test, feature = "test-support")))
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(20))
            .build()
            .ok();
        Self {
            base: base.into(),
            client,
        }
    }

    fn request(&self, method: http::Method, path: &str) -> Result<RequestBuilder> {
        Ok(self
            .client
            .as_ref()
            .ok_or(TrackerError::Transport)?
            .request(method, format!("{}{path}", self.base)))
    }

    async fn send(
        &self,
        auth: &TrackerAuth,
        request: RequestBuilder,
        budget: &mut usize,
    ) -> Result<Value> {
        let header = auth
            .token
            .authorization(auth.kind == TrackerAuthKind::OAuthToken)
            .ok_or(TrackerError::Auth)?;
        let mut response = request
            .header(AUTHORIZATION, header)
            .send()
            .await
            .map_err(|_| TrackerError::Transport)?;
        if !response.status().is_success() {
            return Err(TrackerError::Http(response.status().as_u16()));
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| TrackerError::Transport)?
        {
            *budget = budget.checked_sub(chunk.len()).ok_or(TrackerError::Limit)?;
            if bytes.len() + chunk.len() > MAX_BODY {
                return Err(TrackerError::Limit);
            }
            bytes.extend_from_slice(&chunk);
        }
        let value = serde_json::from_slice(&bytes).map_err(|_| TrackerError::Invalid)?;
        if auth.token.reflected_in(&value) {
            return Err(TrackerError::Invalid);
        }
        Ok(value)
    }
}

fn array(value: &Value) -> Result<&[Value]> {
    value
        .as_array()
        .map(Vec::as_slice)
        .ok_or(TrackerError::Invalid)
}

fn field(value: &Value, key: &str) -> Result<String> {
    match &value[key] {
        Value::String(s) if !s.is_empty() && s.len() <= 2048 => Ok(s.clone()),
        Value::Number(n) => Ok(n.to_string()),
        _ => Err(TrackerError::Invalid),
    }
}

fn issue_url(value: &Value) -> Result<String> {
    let url = field(value, "url")?;
    let parsed = reqwest::Url::parse(&url).map_err(|_| TrackerError::Invalid)?;
    if parsed.scheme() != "https" || !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(TrackerError::Invalid);
    }
    Ok(url)
}

fn priority(value: &Value) -> Option<TaskPriority> {
    // Linear can encode whole priorities as JSON floats. Match exactly so
    // fractional or out-of-range numbers never round into a priority.
    match value
        .as_f64()
        .or_else(|| value.as_str()?.parse::<u8>().ok().map(f64::from))?
    {
        1.0 => Some(TaskPriority::Urgent),
        2.0 => Some(TaskPriority::High),
        3.0 => Some(TaskPriority::Medium),
        4.0 => Some(TaskPriority::Low),
        _ => None,
    }
}

fn watermark(cursor: Option<&str>) -> Result<i64> {
    cursor
        .unwrap_or("0")
        .parse()
        .map_err(|_| TrackerError::Invalid)
}

#[cfg(test)]
mod tests;
