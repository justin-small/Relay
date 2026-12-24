//! The helper hub (#762, `app/helperhub.py`): Relay's end of the Relay Helper (`native/relay-helper`, docs/helper.md). One-use
//! pairing codes, a token per helper kept as its sha256, the open `/ws/helper` connections, and [`Helpers`], which the server
//! provides as `core.helpers` so a module can ask a helper to do what Relay cannot do from another machine.
//!
//! Nothing a helper sends is stored except its name, system and version.


use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::extract::ws::WebSocketUpgrade;
use axum::extract::{Path, Request, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use rand::Rng;
use relay_core::caps::{HelperError, HelperSeen, Helpers};
use relay_core::future::BoxFuture;
use relay_core::{text, Shutdown};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use tokio::sync::oneshot;

use crate::accounts::{detail, Accounts, Caller};
use crate::captions::Ext;
use crate::schedules_routes::body_of;
use crate::ws::{self, Inbound, Peer, Sender};

/// No 0/O, 1/I/L.
pub const CODE_ALPHABET: &[u8] = b"ABCDEFGHJKMNPQRSTUVWXYZ23456789";
pub const MAX_HELPERS: usize = 32;
pub const MAX_CODES: usize = 8;
/// Wrong codes in [`Limits::fail_window`], then pairing waits.
pub const PAIR_FAILS_MAX: usize = 10;
pub const MAX_FRAME: usize = 24 * 1024 * 1024;
/// Calls waiting on one helper.
pub const MAX_PENDING: usize = 64;
const NAME_MAX: usize = 60;
const FALLBACK_NAME: &str = "Show computer";
const NOT_SAVED: &str = "The helper could not be saved.";

/// The times the hub waits; a test shortens them.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub code_ttl: Duration,
    pub fail_window: Duration,
    pub first_frame: Duration,
    pub call: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self { code_ttl: Duration::from_secs(600), fail_window: Duration::from_secs(600), first_frame: Duration::from_secs(10), call: Duration::from_secs(30) }
    }
}

struct Connection {
    /// Which connection this is, in the order they were made: the same helper dialling again gets a new one.
    serial: u64,
    name: String,
    caps: Vec<Value>,
    connected_at: f64,
    out: Sender,
    pending: HashMap<u64, oneshot::Sender<Value>>,
    next_id: u64,
}

impl Connection {
    fn has(&self, cap: &str, op: &str) -> bool {
        self.caps.iter().any(|c| c["id"] == cap && c["ops"].as_array().is_some_and(|ops| ops.iter().any(|o| o == op)))
    }
}

#[derive(Default)]
struct Inner {
    codes: HashMap<String, Instant>,
    fails: Vec<Instant>,
    connections: HashMap<String, Connection>,
    serial: u64,
    /// Where else this Relay may answer, as `address:port`; empty without a spare.
    addresses: Vec<String>,
}

pub struct Hub {
    settings: Arc<relay_config::Settings>,
    version: String,
    limits: Limits,
    inner: Mutex<Inner>,
    /// Held by whoever reads the saved helpers and then acts on them, across the write to disk. Taken before `inner`, never
    /// while holding it, and only on a blocking thread: a call or an answer never waits for the disk.
    saving: Mutex<()>,
    key_pin: String,
}

fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

fn hash(token: &str) -> String {
    Sha256::digest(token.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

fn random_hex(bytes: usize) -> String {
    (0..bytes).map(|_| format!("{:02x}", rand::random::<u8>())).collect()
}

fn said(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

/// A name with its spaces squeezed, at most 60 characters; `fallback` when nothing is left.
pub fn clean_name(raw: &Value, fallback: &str) -> String {
    let name: String = text::squeeze(&said(raw)).chars().take(NAME_MAX).collect();
    if name.is_empty() {
        fallback.to_owned()
    } else {
        name
    }
}

fn short(raw: &Value) -> String {
    clean_name(raw, "").chars().take(20).collect()
}

/// A capability or operation id: a lower case letter, then up to 31 of letters, digits and `_`.
fn is_id(s: &str) -> bool {
    s.len() <= 32 && s.starts_with(|c: char| c.is_ascii_lowercase()) && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// What a helper says it can do, cut down to ids, versions and operation names of sane size.
pub fn clean_caps(raw: &Value) -> Vec<Value> {
    raw.as_array()
        .into_iter()
        .flatten()
        .take(32)
        .filter_map(|c| {
            let id = c["id"].as_str().filter(|id| is_id(id))?;
            let ops: Vec<&str> = c["ops"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|o| is_id(o)).take(64).collect();
            Some(json!({"id": id, "version": c["version"].as_i64().unwrap_or(0), "ops": ops, "label": clean_name(&c["label"], id)}))
        })
        .collect()
}

fn addresses_frame(addresses: &[String]) -> Option<String> {
    (!addresses.is_empty()).then(|| json!({"type": "addresses", "addresses": addresses}).to_string())
}

fn refused(reason: &str) -> String {
    json!({"type": "refused", "reason": reason}).to_string()
}

fn fail(sentence: impl Into<String>) -> HelperError {
    HelperError(sentence.into())
}

/// Forgets a call that is no longer waited for, however it ended.
struct Waiting<'a> {
    hub: &'a Hub,
    helper: String,
    serial: u64,
    call: u64,
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        if let Some(c) = self.hub.lock().connections.get_mut(&self.helper).filter(|c| c.serial == self.serial) {
            c.pending.remove(&self.call);
        }
    }
}

impl Hub {
    pub fn new(settings: Arc<relay_config::Settings>, version: impl Into<String>) -> Self {
        Self::with_limits(settings, version, Limits::default())
    }

    pub fn with_limits(settings: Arc<relay_config::Settings>, version: impl Into<String>, limits: Limits) -> Self {
        Self { settings, version: version.into(), limits, inner: Mutex::default(), saving: Mutex::default(), key_pin: String::new() }
    }

    /// Tell every helper the panel key's SHA-256, so that it goes on trusting this Relay after a new certificate, and its spare.
    #[must_use]
    pub fn with_key_pin(mut self, key_pin: String) -> Self {
        self.key_pin = key_pin;
        self
    }

    /// Where else a helper may find this Relay: at its spare, and at the address the two share. Told to every helper when it
    /// connects, and to those connected when it changes.
    pub fn answers_at(&self, addresses: Vec<String>) {
        let mut inner = self.lock();
        if inner.addresses == addresses {
            return;
        }
        inner.addresses = addresses;
        if let Some(frame) = addresses_frame(&inner.addresses) {
            for connection in inner.connections.values() {
                connection.out.try_send_text(frame.clone());
            }
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn saving(&self) -> MutexGuard<'_, ()> {
        self.saving.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Run work that writes to disk on a blocking thread. `None` when it could not finish.
    async fn off_worker<T: Send + 'static>(self: &Arc<Self>, work: impl FnOnce(&Self) -> T + Send + 'static) -> Option<T> {
        let hub = Arc::clone(self);
        tokio::task::spawn_blocking(move || work(&hub)).await.ok()
    }

    fn stored(&self) -> Map<String, Value> {
        self.settings.get().ok().and_then(|c| c["helpers"].as_object().cloned()).unwrap_or_default()
    }

    /// Change the saved helpers and write them, as one step. Nothing is written when `change` refuses.
    fn change<T>(&self, change: impl FnOnce(&mut Map<String, Value>) -> Result<T, HelperError>) -> Result<T, HelperError> {
        let updated = self.settings.update(|config| {
            let mut helpers = config["helpers"].as_object().cloned().unwrap_or_default();
            let out = change(&mut helpers)?;
            config["helpers"] = Value::Object(helpers);
            Ok(out)
        });
        match updated {
            Ok(changed) => changed.map(|(out, _)| out),
            Err(e) => {
                tracing::error!("helpers: {}", e.cause().unwrap_or("config.json could not be saved"));
                Err(fail(NOT_SAVED))
            }
        }
    }

    /// A one-use code for `relay-helper pair`, as `XXXX-XXXX`, and the seconds it lasts.
    pub fn make_code(&self) -> Result<(String, u64), HelperError> {
        let paired = self.stored().len();
        let mut inner = self.lock();
        let at = Instant::now();
        inner.codes.retain(|_, until| *until > at);
        if paired >= MAX_HELPERS {
            return Err(fail("This Relay already has as many helpers as it allows. Remove one first."));
        }
        if inner.codes.len() >= MAX_CODES {
            return Err(fail("Several pairing codes are already waiting. Use one or wait a few minutes."));
        }
        let mut rng = rand::thread_rng();
        let mut code: String = (0..8).map(|_| char::from(CODE_ALPHABET[rng.gen_range(0..CODE_ALPHABET.len())])).collect();
        code.insert(4, '-');
        inner.codes.insert(code.clone(), at + self.limits.code_ttl);
        Ok((code, self.limits.code_ttl.as_secs()))
    }

    /// Trade a code for `(helper_id, token)`. A code works once; ten wrong ones stop pairing for a while.
    pub fn pair(&self, code: &Value, name: &Value, os: &Value, version: &Value) -> Result<(String, String), HelperError> {
        let mut inner = self.lock();
        let at = Instant::now();
        inner.fails.retain(|t| at.duration_since(*t) < self.limits.fail_window);
        if inner.fails.len() >= PAIR_FAILS_MAX {
            return Err(fail("Too many wrong pairing codes. Wait a few minutes and make a new code."));
        }
        let typed = said(code).trim().to_uppercase().replace(' ', "");
        let mut found = None;
        for (known, until) in &inner.codes {
            if bool::from(known.as_bytes().ct_eq(typed.as_bytes())) && *until > at {
                found = Some(known.clone());
            }
        }
        let Some(found) = found else {
            inner.fails.push(at);
            return Err(fail("That pairing code is not right or has run out. Make a new one on the Helpers page."));
        };
        inner.codes.remove(&found);
        drop(inner);
        let id = random_hex(8);
        let token = random_hex(32);
        let record = json!({"name": clean_name(name, FALLBACK_NAME), "token_hash": hash(&token), "os": short(os), "version": short(version), "created": now()});
        let _saving = self.saving();
        self.change(|stored| {
            if stored.len() >= MAX_HELPERS {
                return Err(fail("This Relay already has as many helpers as it allows. Remove one first."));
            }
            stored.insert(id.clone(), record);
            Ok(())
        })?;
        Ok((id, token))
    }

    fn authenticate(stored: &Map<String, Value>, id: &str, token: &str) -> bool {
        let known = stored.get(id).and_then(|r| r["token_hash"].as_str()).unwrap_or("");
        !token.is_empty() && !known.is_empty() && bool::from(known.as_bytes().ct_eq(hash(token).as_bytes()))
    }

    /// Run one helper's connection from its first frame until it ends.
    pub async fn serve(self: &Arc<Self>, mut peer: Peer) {
        let first = match tokio::time::timeout(self.limits.first_frame, peer.recv()).await {
            Ok(Some(Inbound::Text(t))) => serde_json::from_str::<Value>(&t).ok(),
            _ => None,
        };
        let Some(first) = first else {
            peer.close(ws::POLICY, "").await;
            return;
        };
        if first["type"] == "pair" {
            let asked = first.clone();
            let paired = self.off_worker(move |hub| hub.pair(&asked["code"], &asked["name"], &asked["os"], &asked["version"])).await;
            let reply = match paired.unwrap_or_else(|| Err(fail(NOT_SAVED))) {
                Ok((id, token)) => json!({"type": "paired", "helper_id": id, "token": token}).to_string(),
                Err(e) => refused(&e.0),
            };
            peer.send_text(reply).await;
            peer.close(1000, "").await;
            return;
        }
        let id = said(&first["helper_id"]);
        let joined = if first["type"] == "hello" {
            let (id, out) = (id.clone(), peer.sender());
            // Settings that cannot be read are not a refusal: "refused" is final to a helper, so only the connection is closed.
            let asked = self.off_worker(move |hub| hub.join(&id, &first, out).ok()).await.flatten();
            let Some(joined) = asked else {
                peer.close(1011, "").await;
                return;
            };
            joined
        } else {
            None
        };
        let Some((serial, old)) = joined else {
            peer.send_text(refused("This helper is not paired with this Relay.")).await;
            peer.close(ws::POLICY, "").await;
            return;
        };
        // The same helper dialling again: the old socket is dead or stale. Dropping it fails the calls waiting on it.
        if let Some(old) = old {
            old.out.close(1000, "").await;
        }
        while let Some(Inbound::Text(frame)) = peer.recv().await {
            self.on_frame(&id, serial, &frame);
        }
        let gone = {
            let mut inner = self.lock();
            if inner.connections.get(&id).is_some_and(|c| c.serial == serial) {
                inner.connections.remove(&id)
            } else {
                None
            }
        };
        if let Some(gone) = gone {
            drop(gone);
            // Not kept is only an older time on the Helpers page.
            let _ = self.off_worker(move |hub| hub.seen(&id)).await;
        }
        peer.close(1000, "").await;
    }

    /// Check a `hello` and list the connection. Gives its serial and the connection it replaces, `Ok(None)` for one that is
    /// not paired, and `Err` when the saved helpers cannot be read, which says nothing about the helper.
    fn join(&self, id: &str, hello: &Value, out: Sender) -> Result<Option<(u64, Option<Connection>)>, relay_core::AppError> {
        // Held until the connection is listed, so a helper removed meanwhile cannot slip back in.
        let _saving = self.saving();
        // One read: a second one failing would pass for a Relay with no helpers.
        let stored = self.settings.get()?["helpers"].as_object().cloned().unwrap_or_default();
        if !Self::authenticate(&stored, id, hello["token"].as_str().unwrap_or("")) {
            return Ok(None);
        }
        let (name, os, version) = (clean_name(&hello["name"], FALLBACK_NAME), short(&hello["os"]), short(&hello["version"]));
        let caps = clean_caps(&hello["capabilities"]);
        // Not kept is only a stale row on the Helpers page: the connection still works.
        let _ = self.change(|stored| {
            if let Some(rec) = stored.get_mut(id).and_then(Value::as_object_mut) {
                if rec.get("name").and_then(Value::as_str).is_none_or(str::is_empty) {
                    rec.insert("name".into(), json!(name));
                }
                rec.insert("os".into(), json!(os));
                rec.insert("version".into(), json!(version));
                rec.insert("capabilities".into(), Value::Array(caps.clone()));
                rec.insert("last_seen".into(), json!(now()));
            }
            Ok(())
        });
        let mut inner = self.lock();
        inner.serial += 1;
        let serial = inner.serial;
        // Queued before anyone can find the connection, so the welcome is always ahead of the first call.
        let mut welcome = json!({"type": "welcome", "relay_version": self.version});
        if !self.key_pin.is_empty() {
            welcome["key_pin"] = json!(self.key_pin);
        }
        out.try_send_text(welcome.to_string());
        if let Some(frame) = addresses_frame(&inner.addresses) {
            out.try_send_text(frame);
        }
        let conn = Connection { serial, name, caps, connected_at: now(), out, pending: HashMap::new(), next_id: 1 };
        Ok(Some((serial, inner.connections.insert(id.to_owned(), conn))))
    }

    /// Note when a helper that just left was last here.
    fn seen(&self, id: &str) {
        let _saving = self.saving();
        let _ = self.change(|stored| {
            if let Some(rec) = stored.get_mut(id).and_then(Value::as_object_mut) {
                rec.insert("last_seen".into(), json!(now()));
            }
            Ok(())
        });
    }

    /// `result` answers a call; `pong` and `event` need no answer (events have no listener yet).
    fn on_frame(&self, id: &str, serial: u64, frame: &str) {
        let Ok(msg) = serde_json::from_str::<Value>(frame) else { return };
        if msg["type"] != "result" {
            return;
        }
        let Some(call) = msg["id"].as_u64() else { return };
        let waiting = self.lock().connections.get_mut(id).filter(|c| c.serial == serial).and_then(|c| c.pending.remove(&call));
        if let Some(waiting) = waiting {
            let _ = waiting.send(msg);
        }
    }

    /// Ask the helper that has been connected longest, of those that can, to run one operation and give its `data`.
    pub async fn run(&self, cap: &str, op: &str, args: Value) -> Result<Value, HelperError> {
        self.ask(None, cap, op, args).await
    }

    /// `run` on the helper `only`, or on whichever qualifies when `None`.
    async fn ask(&self, only: Option<&str>, cap: &str, op: &str, args: Value) -> Result<Value, HelperError> {
        let (waiting, out, frame, answer) = {
            let mut inner = self.lock();
            let Some((id, conn)) = inner.connections.iter_mut().filter(|(id, c)| only.is_none_or(|o| o == id.as_str()) && c.has(cap, op)).min_by_key(|(_, c)| c.serial) else {
                return Err(fail(match only {
                    Some(_) => "That helper is not connected, or cannot do this. Start the Relay Helper on that computer.".to_owned(),
                    None => format!("No connected helper can do '{cap}'. Install the Relay Helper on that computer and pair it."),
                }));
            };
            if conn.pending.len() >= MAX_PENDING {
                return Err(fail("The helper is busy. Try again in a moment."));
            }
            let call = conn.next_id;
            conn.next_id += 1;
            let (tx, rx) = oneshot::channel();
            conn.pending.insert(call, tx);
            let frame = json!({"type": "call", "id": call, "cap": cap, "op": op, "args": if args.is_null() { json!({}) } else { args }}).to_string();
            (Waiting { hub: self, helper: id.clone(), serial: conn.serial, call }, conn.out.clone(), frame, rx)
        };
        let exchange = async {
            if !out.send_text(frame).await {
                return Err(fail("The helper could not be reached."));
            }
            answer.await.map_err(|_| fail("The helper disconnected before it answered."))
        };
        let msg = tokio::time::timeout(self.limits.call, exchange).await.map_err(|_| fail("The helper did not answer in time."))??;
        drop(waiting);
        if msg["ok"] != true {
            // The helper words its own errors as sentences for the operator (and never carries secrets).
            let why = msg["error"].as_str().filter(|e| !e.is_empty()).unwrap_or("The helper could not do that.");
            return Err(fail(why.chars().take(300).collect::<String>()));
        }
        Ok(msg["data"].clone())
    }

    /// What the Helpers page shows: the connected ones first, then by name. Never a token or its hash.
    pub fn view(&self) -> Vec<Value> {
        let stored = self.stored();
        let inner = self.lock();
        let mut out: Vec<Value> = stored
            .iter()
            .map(|(id, rec)| {
                let conn = inner.connections.get(id);
                json!({
                    "id": id,
                    "name": clean_name(&rec["name"], FALLBACK_NAME),
                    "os": rec["os"].as_str().unwrap_or(""),
                    "version": rec["version"].as_str().unwrap_or(""),
                    "created": rec["created"],
                    "online": conn.is_some(),
                    "connected_at": conn.map(|c| c.connected_at),
                    "last_seen": rec["last_seen"],
                    // Offline: what it offered when it was last here.
                    "capabilities": conn.map_or_else(|| clean_caps(&rec["capabilities"]), |c| c.caps.clone()),
                })
            })
            .collect();
        out.sort_by_key(|h| (h["online"] != true, h["name"].as_str().unwrap_or("").to_lowercase()));
        out
    }

    pub fn waiting_codes(&self) -> usize {
        let at = Instant::now();
        self.lock().codes.values().filter(|until| **until > at).count()
    }

    /// Give a helper another name. `Ok(None)`: there is no such helper.
    pub fn rename(&self, id: &str, name: &Value) -> Result<Option<String>, HelperError> {
        let _saving = self.saving();
        self.change(|stored| {
            let Some(rec) = stored.get_mut(id).and_then(Value::as_object_mut) else { return Ok(None) };
            let old = clean_name(rec.get("name").unwrap_or(&Value::Null), FALLBACK_NAME);
            let new = clean_name(name, &old);
            rec.insert("name".into(), json!(new));
            Ok(Some(new))
        })
    }

    /// Forget a helper: its token stops working and a live connection is closed. Gives its name.
    pub async fn remove(self: &Arc<Self>, id: &str) -> Result<Option<String>, HelperError> {
        let id = id.to_owned();
        let forgotten = self.off_worker(move |hub| {
            let _saving = hub.saving();
            let Some(rec) = hub.change(|stored| Ok(stored.remove(&id)))? else { return Ok(None) };
            Ok(Some((clean_name(&rec["name"], FALLBACK_NAME), hub.lock().connections.remove(&id))))
        });
        let Some((name, conn)) = forgotten.await.unwrap_or_else(|| Err(fail(NOT_SAVED)))? else { return Ok(None) };
        if let Some(conn) = conn {
            conn.out.send_text(refused("This helper was removed from Relay.")).await;
            conn.out.close(1000, "").await;
        }
        Ok(Some(name))
    }
}

impl Helpers for Hub {
    fn find(&self, cap: &str, op: &str) -> Option<String> {
        self.lock().connections.values().filter(|c| c.has(cap, op)).min_by_key(|c| c.serial).map(|c| c.name.clone())
    }

    fn paired(&self) -> usize {
        self.stored().len()
    }

    fn list(&self, cap: &str, op: &str) -> Vec<HelperSeen> {
        self.view()
            .iter()
            .filter(|h| h["capabilities"].as_array().is_some_and(|caps| caps.iter().any(|c| c["id"] == cap && c["ops"].as_array().is_some_and(|ops| ops.iter().any(|o| o == op)))))
            .map(|h| HelperSeen { id: h["id"].as_str().unwrap_or("").to_owned(), name: h["name"].as_str().unwrap_or("").to_owned(), online: h["online"] == true })
            .collect()
    }

    fn call_on<'a>(&'a self, id: &'a str, cap: &'a str, op: &'a str, args: Value) -> BoxFuture<'a, Result<Value, HelperError>> {
        Box::pin(self.ask(Some(id), cap, op, args))
    }

    fn call<'a>(&'a self, cap: &'a str, op: &'a str, args: Value) -> BoxFuture<'a, Result<Value, HelperError>> {
        Box::pin(self.run(cap, op, args))
    }
}

// ------------------------------------------------------------------------------------------------------------------ routes

/// The panel certificate's fingerprint, which a helper dialling Relay's own HTTPS pins; the server updates it when it renews.
pub type Fingerprint = Arc<std::sync::RwLock<String>>;

pub struct Routes {
    pub hub: Arc<Hub>,
    pub acc: Arc<Accounts>,
    pub fingerprint: Fingerprint,
    /// Where the panel is reached from other computers, for the pairing command.
    pub serving: crate::system_routes::SharedServing,
    pub shutdown: Shutdown,
}

/// `host:port` of the first address the panel is reached at from another computer; empty when there is none.
pub(crate) fn lan_address(serving: &Value) -> String {
    let urls = serving["panel_urls"].as_array().into_iter().flatten().filter_map(Value::as_str);
    urls.filter_map(|u| u.strip_prefix("https://")?.split('/').next()).find(|h| !h.starts_with("127.")).unwrap_or_default().to_owned()
}

type St = State<Arc<Routes>>;

async fn guard(ctx: &Routes, conn: Ext, headers: &HeaderMap, perm: &'static str) -> Result<Caller, Response> {
    ctx.acc.caller(headers, conn.map(|c| c.0), Some(perm)).await
}

/// A helper proves itself in its first frame (a pairing code, or its token), never in the address, so nothing secret is logged.
async fn socket(State(ctx): St, upgrade: WebSocketUpgrade) -> Response {
    let hub = Arc::clone(&ctx.hub);
    let options = ws::Options { max_message: MAX_FRAME, ..Default::default() };
    ws::serve(upgrade, ctx.shutdown.clone(), options, move |peer| async move { hub.serve(peer).await })
}

async fn list(State(ctx): St, conn: Ext, req: Request) -> Response {
    if let Err(r) = guard(&ctx, conn, req.headers(), "helpers.view").await {
        return r;
    }
    let fingerprint = ctx.fingerprint.read().unwrap_or_else(PoisonError::into_inner).clone();
    Json(json!({"helpers": ctx.hub.view(), "waiting_codes": ctx.hub.waiting_codes(), "fingerprint": fingerprint})).into_response()
}

async fn code(State(ctx): St, conn: Ext, req: Request) -> Response {
    let who = match guard(&ctx, conn, req.headers(), "helpers.manage").await {
        Ok(w) => w,
        Err(r) => return r,
    };
    match ctx.hub.make_code() {
        Ok((code, expires_in)) => {
            ctx.acc.record(&who, "helper.code", "Made a helper pairing code", "", None).await;
            let address = ctx.serving.read().map_or_default(|s| lan_address(&s.serving));
            Json(json!({"code": code, "expires_in": expires_in, "address": address})).into_response()
        }
        Err(e) => detail(409, &e.0),
    }
}

async fn rename(State(ctx): St, Path(id): Path<String>, conn: Ext, req: Request) -> Response {
    let who = match guard(&ctx, conn, req.headers(), "helpers.manage").await {
        Ok(w) => w,
        Err(r) => return r,
    };
    let body = match body_of(req).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let (wanted, name) = (id.clone(), body["name"].clone());
    let renamed = ctx.hub.off_worker(move |hub| hub.rename(&wanted, &name)).await;
    match renamed.unwrap_or_else(|| Err(fail(NOT_SAVED))) {
        Ok(Some(name)) => {
            ctx.acc.record(&who, "helper.rename", &format!("Renamed a helper to {name}"), &id, None).await;
            Json(json!({"ok": true})).into_response()
        }
        Ok(None) => detail(404, "No such helper"),
        Err(e) => detail(500, &e.0),
    }
}

async fn remove(State(ctx): St, Path(id): Path<String>, conn: Ext, req: Request) -> Response {
    let who = match guard(&ctx, conn, req.headers(), "helpers.manage").await {
        Ok(w) => w,
        Err(r) => return r,
    };
    match ctx.hub.remove(&id).await {
        Ok(Some(name)) => {
            ctx.acc.record(&who, "helper.remove", &format!("Removed the helper {name}"), &id, None).await;
            Json(json!({"ok": true})).into_response()
        }
        Ok(None) => detail(404, "No such helper"),
        Err(e) => detail(500, &e.0),
    }
}

pub fn routes(state: Routes) -> Router {
    Router::new()
        .route("/ws/helper", get(socket))
        .route("/api/admin/helpers", get(list))
        .route("/api/admin/helpers/code", post(code))
        .route("/api/admin/helpers/{helper_id}", post(rename).delete(remove))
        .with_state(Arc::new(state))
}
