//! What a module that brings phones in from outside the building needs from others (#662): the intercom's own phone socket and rooms, Relay's cloud, and
//! the intercom's health page. Modules never depend on each other, so each of these is a capability one module provides and another uses.

use std::sync::Arc;

use axum::extract::ws::WebSocket;
use serde_json::Value;

use crate::future::BoxFuture;

/// A refusal in words for the person who asked, with the HTTP status that goes with it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused {
    pub text: String,
    pub status: u16,
}

impl Refused {
    pub fn new(text: impl Into<String>, status: u16) -> Self {
        Self { text: text.into(), status }
    }
}

/// One connected phone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Phone {
    pub device: i64,
    pub user: i64,
    /// Which connection this is: a phone that reconnects is a new one, and the old one's end must not take the new one's state. 0 before it is let in.
    pub conn: u64,
}

/// Where a participant joins a room on the local media server, and the token that lets it in.
#[derive(Clone, Debug)]
pub struct Joined {
    pub url: String,
    pub token: String,
}

/// What a remote phone's socket asks of the module that serves it. The socket, the sign-in, the channels and the talk leases stay the intercom's.
pub trait PhoneHooks: Send + Sync + 'static {
    /// A close code when remote phones cannot be served just now (the phone keeps its sign-in and tries again).
    fn unavailable(&self) -> Option<u16>;
    /// Whether this signed-in phone may come in from outside.
    fn allow(&self, phone: Phone) -> BoxFuture<'_, bool>;
    fn opened(&self, phone: Phone) -> BoxFuture<'_, ()>;
    /// The socket ended, for this reason. Called before anything awaits, and must not block: it starts its own task.
    fn closed(&self, phone: Phone, reason: &'static str);
    /// What this phone may use, or what its user chose, may have changed: take away what it holds and may no longer have. Must not block: it starts
    /// its own task.
    fn changed(&self, phone: Phone);
    /// A message only a remote phone sends: the reply, or `None` when it is not one of those.
    fn handle<'a>(&'a self, phone: Phone, data: &'a Value) -> BoxFuture<'a, Option<Value>>;
    /// The longest message this socket takes.
    fn max_message(&self) -> usize;
}

/// `Arc<IntercomCap>` provided as `intercom.seam` while the intercom is on.
pub const INTERCOM: &str = "intercom.seam";

pub struct IntercomCap(pub Arc<dyn IntercomSeam>);

pub trait IntercomSeam: Send + Sync + 'static {
    /// Serve one remote phone's socket until it ends. `ip` is the address it came from.
    fn serve(&self, ws: WebSocket, ip: String, hooks: Arc<dyn PhoneHooks>) -> BoxFuture<'static, ()>;
    /// A new phone for a user: its credential (shown once) and its row.
    fn create_phone(&self, user: i64, name: Value, user_agent: String) -> BoxFuture<'static, Result<(String, Value), Refused>>;
    /// Sign a phone out: its credential stops working, its socket closes and it leaves the rooms.
    fn revoke_phone(&self, device: i64, actor: Option<i64>) -> BoxFuture<'static, ()>;
    /// The channels a user may use, as a phone is told them.
    fn phone_config(&self, user: i64) -> BoxFuture<'static, Vec<Value>>;
    /// Every channel: `{id, name, ...}`.
    fn channels(&self) -> BoxFuture<'static, Vec<Value>>;
    fn send(&self, device: i64, message: &Value);
    fn hang_up(&self, device: i64, code: u16, reason: &'static str);
    /// A hidden, listen-only participant of a channel's room, made ready.
    fn listener(&self, channel: i64) -> BoxFuture<'static, Result<Joined, String>>;
    /// The participant that publishes a phone's microphone into a channel's room, under the phone's own identity.
    fn talker(&self, channel: i64, user: i64, device: i64) -> BoxFuture<'static, Result<Joined, String>>;
    /// One line in the intercom's connection log.
    fn log(&self, kind: &'static str, user: Option<i64>, device: Option<i64>, actor: Option<i64>, detail: Value) -> BoxFuture<'static, ()>;
}

/// How the link to the outside is doing, for the intercom's health page.
#[derive(Clone, Debug, PartialEq)]
pub struct BridgeState {
    /// `off`, `connecting`, `connected`, `reconnecting` or `missing`.
    pub state: String,
    pub detail: String,
    pub down_s: f64,
    /// Whether Relay's cloud answered the last time it was asked; `None` before the first answer.
    pub reachable: Option<bool>,
}

/// `Arc<BridgeCap>` provided as `intercom.bridge` while a module bridges the intercom to the outside.
pub const BRIDGE: &str = "intercom.bridge";

pub struct BridgeCap(pub Box<dyn Fn() -> Option<BridgeState> + Send + Sync>);

/// Why a call to Relay's cloud failed: a short kind, the HTTP status (0 when there was none) and a fixed sentence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloudFailure {
    pub kind: String,
    pub status: u16,
    pub text: String,
}

/// `Arc<CloudCap>` provided as `remote_access.cloud` while Remote access is on: calls to Relay's cloud proved with this install's own secret.
pub const CLOUD: &str = "remote_access.cloud";

pub struct CloudCap(pub Arc<dyn RelayCloud>);

pub trait RelayCloud: Send + Sync + 'static {
    fn enrolled(&self) -> bool;
    fn call(&self, method: &'static str, path: String, body: Option<Value>) -> BoxFuture<'static, Result<Value, CloudFailure>>;
    /// Whether the cloud answers its health check.
    fn reachable(&self) -> BoxFuture<'static, bool>;
}
