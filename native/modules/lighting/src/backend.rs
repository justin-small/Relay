//! The interface every lighting program implements (`backend.py`, #377). A program is written once here and gets cue pages, permissions, the audit trail and
//! the board button for free. It opens its connection through `Host::net()` for the `lighting` traffic class and never retries a press: a dropped
//! connection may mean the cue already happened, so the press fails and the operator decides.

use std::collections::BTreeMap;
use std::fmt;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use relay_core::future::BoxFuture;
use relay_core::net::{resolve_v4, Net, UdpOptions};
use serde_json::{json, Value};

/// The traffic class (and so the network port) every connection uses.
pub const TRAFFIC: &str = "lighting";

/// The lighting program could not do it. The text is a short sentence for the operator, never a raw library message: it is shown on the admin page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackendError(pub String);

impl BackendError {
    pub fn new(s: impl Into<String>) -> Self {
        Self(s.into())
    }
}

/// One read at a time: callers that arrive while it is being made share its answer, so three readings of an unreachable
/// program cost one wait.
#[derive(Default)]
pub struct Flight {
    done: AtomicU64,
    last: tokio::sync::Mutex<Option<Result<(), BackendError>>>,
}

impl Flight {
    pub async fn run(&self, read: impl std::future::Future<Output = Result<(), BackendError>>) -> Result<(), BackendError> {
        let seen = self.done.load(Ordering::SeqCst);
        let mut last = self.last.lock().await;
        if let Some(shared) = last.as_ref().filter(|_| self.done.load(Ordering::SeqCst) != seen) {
            return shared.clone();
        }
        let got = read.await;
        *last = Some(got.clone());
        self.done.fetch_add(1, Ordering::SeqCst);
        got
    }
}

impl fmt::Display for BackendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for BackendError {}

pub type Fut<'a, T> = BoxFuture<'a, Result<T, BackendError>>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cue {
    /// The program's own id for the cue; opaque to Relay.
    pub id: String,
    pub name: String,
    /// `button` (press it), `slider` (set a level), `function` (a scene or chase, toggled).
    pub kind: &'static str,
}

impl Cue {
    pub fn button(id: impl Into<String>, name: impl Into<String>) -> Self {
        Self { id: id.into(), name: name.into(), kind: "button" }
    }
}

/// The seconds a program waits for things; a test makes them short. The defaults are what the Python backends used.
#[derive(Clone, Debug)]
pub struct Timing {
    /// A connection, a reply.
    pub timeout: Duration,
    /// QLC+ and the controller: re-read every status this often when quiet.
    pub refresh: Duration,
    /// QLC+: wait before reconnecting the background connection.
    pub retry: Duration,
    /// The controller: the wait before reconnecting grows from the first to the second.
    pub retry_min: Duration,
    pub retry_max: Duration,
    /// QLC+: a burst of pushes is one re-read when this quiet follows it.
    pub drain: Duration,
    /// Vista: the gap between "true" and "false" of a tap.
    pub tap: Duration,
    /// The controller: how long a flash button is held.
    pub flash_hold: Duration,
    /// A command is sent, and the connection stays this long so the program reads it.
    pub settle: Duration,
    /// A program that answers is asked this often, from the moment it is opened.
    pub probe: Duration,
    /// QLC+: read the console's controls again this often, for one added or renamed.
    pub rescan: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(5),
            refresh: Duration::from_secs(5),
            retry: Duration::from_secs(3),
            retry_min: Duration::from_secs(2),
            retry_max: Duration::from_secs(30),
            drain: Duration::from_millis(100),
            tap: Duration::from_millis(20),
            flash_hold: Duration::from_millis(150),
            settle: Duration::from_millis(50),
            probe: Duration::from_secs(30),
            rescan: Duration::from_secs(60),
        }
    }
}

/// One program as its backend is opened: its connection settings, password included.
#[derive(Clone, Debug, Default)]
pub struct Program {
    pub id: String,
    pub host: String,
    /// 0 is the program's default port.
    pub port: u16,
    pub password: String,
    pub functions: bool,
    pub console: String,
    pub fade: Option<f64>,
}

impl Program {
    pub fn from_value(v: &Value) -> Self {
        Self {
            id: v["id"].as_str().unwrap_or("").to_owned(),
            host: v["host"].as_str().unwrap_or("").to_owned(),
            port: v["port"].as_u64().and_then(|p| u16::try_from(p).ok()).unwrap_or(0),
            password: v["password"].as_str().unwrap_or("").to_owned(),
            functions: v["functions"] == json!(true),
            console: v["console"].as_str().unwrap_or("").to_owned(),
            fade: v["fade"].as_f64(),
        }
    }
}

/// What a program can do beyond pressing a cue.
#[derive(Clone, Copy, Debug, Default)]
pub struct Caps {
    pub list: bool,
    pub state: bool,
    pub level: bool,
}

pub trait Backend: Send + Sync + 'static {
    fn caps(&self) -> Caps {
        Caps::default()
    }

    /// The program's buttons, when `caps().list`.
    fn list_cues(&self) -> Fut<'_, Vec<Cue>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn press<'a>(&'a self, cue: &'a str) -> Fut<'a, ()>;

    /// Let go of a cue that stays on while held.
    fn release<'a>(&'a self, _cue: &'a str) -> Fut<'a, ()> {
        Box::pin(async { Err(BackendError::new("This lighting program has nothing to release.")) })
    }

    /// Read the list of cues again, for a program whose held copy can go stale.
    fn rescan(&self) -> Fut<'_, ()> {
        Box::pin(async { Ok(()) })
    }

    /// Move a slider cue to `percent` (0 to 100), when `caps().level`.
    fn set_level<'a>(&'a self, _cue: &'a str, _percent: i64) -> Fut<'a, ()> {
        Box::pin(async { Err(BackendError::new("This lighting program has no levels to set.")) })
    }

    /// Slider cue id to percent, when `caps().level`.
    fn levels(&self) -> Fut<'_, BTreeMap<String, i64>> {
        Box::pin(async { Ok(BTreeMap::new()) })
    }

    /// Cue id to is-it-on, when `caps().state`.
    fn state(&self) -> Fut<'_, BTreeMap<String, bool>> {
        Box::pin(async { Ok(BTreeMap::new()) })
    }

    /// What the program last reported, without asking it: what a board's lit button is drawn from (a board reads a page's state synchronously).
    fn cached_state(&self) -> Option<BTreeMap<String, bool>> {
        None
    }

    /// Whether `channel_types` answers: what the show builder needs to turn a colour into channel values.
    fn can_build(&self) -> bool {
        false
    }

    /// What each of `count` channels from `start` in `universe` (both from 0) is, as the program describes it; `""` for an unpatched one.
    fn channel_types(&self, _universe: u32, _start: u32, _count: u32) -> Fut<'_, Vec<String>> {
        Box::pin(async { Err(BackendError::new("This lighting program cannot build shows.")) })
    }

    /// `{"ok": bool, "detail": str}`: can it reach the program with the saved settings?
    fn test(&self) -> BoxFuture<'_, Value> {
        Box::pin(async { json!({"ok": false, "detail": "This lighting program has no connection test."}) })
    }

    /// Drop the connection. Safe to call twice.
    fn close(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }
}

/// A lighting program Relay knows.
pub struct Kind {
    pub id: &'static str,
    /// Shown in the admin page's list of programs.
    pub label: &'static str,
    /// One line under the label: what the program needs to be reached.
    pub about: &'static str,
    /// The settings the admin page asks for: host, port, password, functions, console, fade.
    pub fields: &'static [&'static str],
    /// The port used when the setting is 0, shown as the field's placeholder.
    pub default_port: u16,
    pub caps: Caps,
    pub open: fn(Program, Net, Timing) -> Arc<dyn Backend>,
}

/// The programs a test added to the ones Relay ships (`register`), as Python's `BACKENDS` takes a fake.
static EXTRA: Mutex<Vec<&'static Kind>> = Mutex::new(Vec::new());

/// Add a program Relay does not ship (a test's fake). One with an id already known replaces it.
pub fn register(kind: &'static Kind) {
    let mut extra = EXTRA.lock().unwrap_or_else(PoisonError::into_inner);
    extra.retain(|k| k.id != kind.id);
    extra.push(kind);
}

/// The programs Relay knows, sorted by id (the order the admin page lists them in).
pub fn kinds() -> Vec<&'static Kind> {
    let mut all: Vec<&'static Kind> = vec![&crate::lightkey::KIND, &crate::qlcplus::KIND, &crate::tlc::KIND, &crate::vista::KIND];
    let extra = EXTRA.lock().unwrap_or_else(PoisonError::into_inner);
    all.retain(|k| !extra.iter().any(|e| e.id == k.id));
    all.extend(extra.iter().copied());
    all.sort_by_key(|k| k.id);
    all
}

pub fn kind(id: &str) -> Option<&'static Kind> {
    kinds().into_iter().find(|k| k.id == id)
}

/// What to tell the operator when a connection failed: the route's own reason when its port cannot be used, else `default`. Built from the route, never from
/// an error's text, so it is safe for any page.
pub fn failure(route: Option<&relay_core::net::RouteError>, default: &str) -> BackendError {
    BackendError::new(route.map_or_else(|| default.to_owned(), |e| e.message.clone()))
}

/// The longest a name lookup or one datagram may take.
const SEND_TIMEOUT: Duration = Duration::from_secs(3);

/// Send each packet, then wait its delay, on one UDP socket through the lighting network port. Sent once, never retried: UDP has no answer to wait for.
pub async fn send_udp(net: &Net, host: &str, port: u16, packets: &[(Vec<u8>, Duration)], unreachable: &str) -> Result<(), BackendError> {
    let Ok(Ok(peer)) = tokio::time::timeout(SEND_TIMEOUT, resolve_v4(host, port)).await else { return Err(BackendError::new(unreachable)) };
    let peer: SocketAddr = peer;
    let sock = net.udp(TRAFFIC, &UdpOptions::default()).map_err(|e| failure(Some(&e), unreachable))?;
    for (data, delay) in packets {
        if !matches!(tokio::time::timeout(SEND_TIMEOUT, sock.send_to(data, peer)).await, Ok(Ok(_))) {
            return Err(BackendError::new(unreachable));
        }
        if !delay.is_zero() {
            tokio::time::sleep(*delay).await;
        }
    }
    Ok(())
}
