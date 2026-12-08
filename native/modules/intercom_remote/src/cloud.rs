//! The Cloudflare Realtime calls the bridge makes, through Relay's cloud (`cloud.py`, `/v1/realtime/*`). The Realtime app secret lives only in
//! relay-cloud; this install proves itself with the secret it made when it enrolled (Remote access) and can act only on sessions it opened there.

use std::sync::Arc;
use std::time::Duration;

use relay_core::remote::{CloudCap, CloudFailure, CLOUD};
use relay_core::Host;
use serde_json::{json, Value};
use tokio::time::Instant;

/// Credentials last 4 h in the cloud; they are reused for an hour, so a reconnecting phone does not spend one of the install's calls (about 30 a minute).
pub const TURN_REUSE: Duration = Duration::from_secs(3600);
const TURN_RETRY: Duration = Duration::from_secs(60);
const STUN: &str = "stun:stun.cloudflare.com:3478";

pub const UNEXPECTED: &str = "Relay's cloud answered in a way this version of Relay doesn't understand. Try again later.";
const UNAUTHORISED: &str = "Relay's cloud no longer knows this install: its address was released. Enroll again with a new code.";
const BUSY: &str = "Relay's cloud is busy. Try again in a minute.";

pub fn failure(kind: &str, status: u16, text: &str) -> CloudFailure {
    CloudFailure { kind: kind.to_owned(), status, text: text.to_owned() }
}

pub fn unexpected() -> CloudFailure {
    failure("unexpected", 0, UNEXPECTED)
}

pub struct Realtime {
    host: Host,
    turn: tokio::sync::Mutex<Option<(Value, Instant)>>,
}

impl Realtime {
    pub fn new(host: Host) -> Arc<Self> {
        Arc::new(Self { host, turn: tokio::sync::Mutex::default() })
    }

    fn cloud(&self) -> Option<Arc<CloudCap>> {
        self.host.using::<CloudCap>(CLOUD)
    }

    pub fn enrolled(&self) -> bool {
        self.cloud().is_some_and(|c| c.0.enrolled())
    }

    pub async fn reachable(&self) -> bool {
        match self.cloud() {
            Some(c) => c.0.reachable().await,
            None => false,
        }
    }

    async fn call(&self, method: &'static str, path: String, body: Option<Value>) -> Result<Value, CloudFailure> {
        let Some(cloud) = self.cloud().filter(|c| c.0.enrolled()) else { return Err(failure("unauthorised", 0, UNAUTHORISED)) };
        cloud.0.call(method, path, body).await.map_err(|e| {
            // Whatever the cloud called it, a 429 means it is busy.
            if e.status == 429 && e.kind != "too_many_sessions" {
                failure("rate_limited", 429, BUSY)
            } else {
                e
            }
        })
    }

    pub async fn open_session(&self) -> Result<String, CloudFailure> {
        let out = self.call("POST", "/v1/realtime/sessions".to_owned(), None).await?;
        out["sessionId"].as_str().filter(|s| !s.is_empty()).map(str::to_owned).ok_or_else(unexpected)
    }

    pub async fn tracks_new(&self, session: &str, body: Value) -> Result<Value, CloudFailure> {
        self.call("POST", format!("/v1/realtime/sessions/{session}/tracks/new"), Some(body)).await
    }

    pub async fn renegotiate(&self, session: &str, body: Value) -> Result<(), CloudFailure> {
        self.call("PUT", format!("/v1/realtime/sessions/{session}/renegotiate"), Some(body)).await.map(drop)
    }

    /// Stop these tracks' media at once, without waiting for the far end to renegotiate. At most 16 in a call.
    pub async fn tracks_close(&self, session: &str, mids: &[&str]) -> Result<(), CloudFailure> {
        let body = json!({"tracks": mids.iter().map(|m| json!({"mid": m})).collect::<Vec<_>>(), "force": true});
        self.call("PUT", format!("/v1/realtime/sessions/{session}/tracks/close"), Some(body)).await.map(drop)
    }

    pub async fn close_session(&self, session: &str) -> Result<(), CloudFailure> {
        self.call("DELETE", format!("/v1/realtime/sessions/{session}"), None).await.map(drop)
    }

    /// The ICE servers a remote phone connects with: Cloudflare's STUN, plus TURN when Relay's cloud can give it (a phone on a network that blocks the
    /// direct UDP relays over TCP or TLS on 443). Never fails: without TURN a phone still connects wherever direct UDP works.
    pub async fn ice_servers(&self) -> Value {
        let mut turn = self.turn.lock().await;
        if let Some((servers, until)) = turn.as_ref() {
            if Instant::now() < *until {
                return servers.clone();
            }
        }
        let got: Vec<Value> = match self.call("POST", "/v1/realtime/turn".to_owned(), None).await {
            Ok(out) => out["iceServers"].as_array().map_or_default(|a| a.iter().filter(|s| s.is_object() && s["urls"].is_array()).cloned().collect()),
            Err(_) => Vec::new(),
        };
        let (servers, keep) = if got.is_empty() { (json!([{"urls": [STUN]}]), TURN_RETRY) } else { (Value::Array(got), TURN_REUSE) };
        *turn = Some((servers.clone(), Instant::now() + keep));
        servers
    }
}
