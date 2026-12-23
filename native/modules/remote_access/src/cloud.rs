//! The calls this install makes to Relay's cloud (relay-cloud, a Cloudflare Worker at cloud.relaysystems.dev).
//!
//! Enrolling spends an enrollment code and gives this install a tunnel and a viewer address `<slug>.cloud.relaysystems.dev`.
//! The install makes its own secret, sends it once, and proves itself with it afterwards; the cloud stores only a hash. The
//! cloud holds the Cloudflare API token; this install only ever holds its own tunnel's token.
//!
//! Errors come back as a kind, and the operator sees a fixed sentence for that kind, never the exception's text. Every
//! connection opens through `Net` for the `remote_access` class, so it leaves by the port the operator assigned (#348).

use std::time::Duration;

use relay_core::http::{HttpError, Method, Request};
use relay_core::Net;
use serde_json::{json, Value};

/// Calls to Relay's cloud and the tunnel go out through this class's port.
pub const TRAFFIC: &str = "remote_access";
pub const DEFAULT_URL: &str = "https://cloud.relaysystems.dev";
const TIMEOUT: Duration = Duration::from_secs(30);
/// The cloud answers with a little JSON.
const LIMIT: usize = 1 << 20;

/// What the operator reads for each kind of failure.
pub const MESSAGES: &[(&str, &str)] = &[
    ("bad_code", "That enrollment code isn't right. Check it and try again."),
    ("code_used", "That enrollment code has already been used. Ask for a new one."),
    ("code_expired", "That enrollment code has expired. Ask for a new one."),
    ("provision_failed", "Relay's cloud couldn't set up the address just now. Try again in a minute."),
    ("server_error", "Relay's cloud couldn't finish that just now. Try again in a minute."),
    ("unauthorised", "Relay's cloud no longer knows this install: its address was released. Enroll again with a new code."),
    ("network", "Couldn't reach Relay's cloud. Check this computer's internet connection."),
    ("realtime_unavailable", "Relay's cloud has no Cloudflare Realtime app set up for remote intercom yet."),
    ("upstream_unreachable", "Relay's cloud couldn't reach Cloudflare Realtime just now. Try again in a minute."),
    ("upstream_error", "Cloudflare Realtime refused that just now. Try again in a minute."),
    ("too_many_sessions", "This install has too many open remote intercom sessions. Try again in a few minutes."),
    ("rate_limited", "Relay's cloud is busy. Try again in a minute."),
    ("not_found", "Relay's cloud no longer has that remote intercom session."),
    ("not_saved", "The settings could not be saved. Check this computer's disk, then try again."),
    ("unexpected", "Relay's cloud answered in a way this version of Relay doesn't understand. Try again later."),
];

pub fn message_for(kind: &str) -> &'static str {
    MESSAGES.iter().find(|(k, _)| *k == kind).map_or(MESSAGES[MESSAGES.len() - 1].1, |(_, m)| m)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloudError {
    /// One of the `MESSAGES` kinds; anything else is "unexpected".
    pub kind: &'static str,
    pub status: u16,
    /// A fixed sentence from the router when a routed port was the problem ("Chosen port is down"), for the "network" kind.
    pub detail: Option<String>,
}

impl CloudError {
    pub fn new(kind: &str, status: u16) -> Self {
        let kind = MESSAGES.iter().find(|(k, _)| *k == kind).map_or("unexpected", |(k, _)| *k);
        Self { kind, status, detail: None }
    }

    fn network(detail: Option<String>) -> Self {
        Self { kind: "network", status: 0, detail }
    }

    pub fn message(&self) -> String {
        match (&self.detail, self.kind) {
            (Some(d), "network") => d.clone(),
            _ => message_for(self.kind).to_owned(),
        }
    }
}

/// Calls to the cloud, through the routed network.
#[derive(Clone)]
pub struct Cloud {
    net: Net,
}

impl Cloud {
    pub fn new(net: Net) -> Self {
        Self { net }
    }

    /// One call to the cloud, with the install's secret as a bearer token when it has one. Also used by `intercom_remote`'s
    /// calls to the same API (#277).
    pub async fn call(&self, base: &str, method: &str, path: &str, body: Option<&Value>, secret: &str) -> Result<Value, CloudError> {
        let method = Method::from_bytes(method.as_bytes()).map_err(|_| CloudError::new("unexpected", 0))?;
        let mut request = Request::new(method, &format!("{}{path}", base.trim_end_matches('/')), TIMEOUT, LIMIT)
            .map_err(|_| CloudError::network(None))?
            .header("Content-Type", "application/json")
            .header("User-Agent", "Relay")
            .body(body.map_or_default(|b| b.to_string().into_bytes()));
        if !secret.is_empty() {
            request = request.header("Authorization", format!("Bearer {secret}"));
        }
        let reply = self.net.fetch(TRAFFIC, request).await.map_err(|e| match e {
            HttpError::Connect(e) => CloudError::network(Some(e.message)),
            _ => CloudError::network(None),
        })?;
        let (status, raw) = (reply.status, reply.body);
        if !(200..300).contains(&status) {
            let kind = serde_json::from_slice::<Value>(&raw)
                .ok()
                .and_then(|v| v.get("error").and_then(Value::as_str).map(str::to_owned))
                .unwrap_or_default();
            return Err(CloudError::new(if kind.is_empty() { "unexpected" } else { &kind }, status));
        }
        if raw.is_empty() {
            return Ok(json!({}));
        }
        match serde_json::from_slice::<Value>(&raw) {
            Ok(v) if v.is_object() => Ok(v),
            _ => Err(CloudError::new("unexpected", status)),
        }
    }

    /// The fields an enroll or check-in answers with, checked.
    fn install(out: &Value) -> Result<Install, CloudError> {
        let text = |k: &str| out.get(k).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned);
        match (text("install_id"), text("hostname"), text("tunnel_token")) {
            (Some(install_id), Some(hostname), Some(tunnel_token)) => Ok(Install { install_id, hostname, tunnel_token }),
            _ => Err(CloudError::new("unexpected", 0)),
        }
    }

    /// Spend an enrollment code. Sending the same code and secret again answers with the same install.
    pub async fn enroll(&self, base: &str, code: &str, secret: &str, viewer_port: u16, version: &str) -> Result<Install, CloudError> {
        let body = json!({ "code": code, "secret": secret, "viewer_port": viewer_port, "relay_version": version });
        Self::install(&self.call(base, "POST", "/v1/enroll", Some(&body), "").await?)
    }

    /// Tell the cloud where the viewer port is and which version runs; get the current tunnel token back.
    pub async fn check_in(&self, base: &str, secret: &str, viewer_port: u16, version: &str) -> Result<Install, CloudError> {
        let body = json!({ "viewer_port": viewer_port, "relay_version": version });
        Self::install(&self.call(base, "PUT", "/v1/install", Some(&body), secret).await?)
    }

    /// Give the address up: the tunnel and DNS record are deleted and the slug is never reused.
    pub async fn release(&self, base: &str, secret: &str) -> Result<(), CloudError> {
        self.call(base, "DELETE", "/v1/install", None, secret).await.map(|_| ())
    }

    pub async fn health(&self, base: &str) -> Result<bool, CloudError> {
        Ok(self.call(base, "GET", "/health", None, "").await?.get("ok").and_then(Value::as_bool).unwrap_or(false))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Install {
    pub install_id: String,
    pub hostname: String,
    pub tunnel_token: String,
}
