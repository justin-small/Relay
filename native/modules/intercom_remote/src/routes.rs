//! Remote crew's routes (`routes.py`, #277). Two groups. The admin routes (`/api/admin/intercom-remote`) answer only on the operator port. The remote
//! routes are exactly [`REMOTE_ROUTES`] and nothing else: the tunnel points at the viewer port, so these are the whole of what remote intercom puts on
//! the internet: the phone page, its script, the sign-in and the socket.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::ws::WebSocketUpgrade;
use axum::extract::{Path, State};
use axum::http::request::Parts;
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use relay_core::access::{client_ip, Peer};
use relay_core::gate::gate;
use relay_core::lanes::{LanesCap, LANES as LANES_CAP};
use relay_core::remote::{IntercomCap, INTERCOM};
use relay_core::Host;
use serde_json::{json, Value};
use tokio::time::Instant;

use crate::feeds::{clean_list, Feed, GAIN_MAX, GAIN_MIN, LANES, MAX_FEEDS};
use crate::{store, Running, Slot, KEY};

pub const REMOTE_ROUTES: [(&str, &str); 4] = [
    ("GET", "/intercom/remote/"),
    ("GET", "/intercom/remote/phone.js"),
    ("POST", "/intercom/remote/api/sign-in"),
    ("WEBSOCKET", "/intercom/remote/ws"),
];
/// Sign-ins over the tunnel (#278): 30 tries per address in 10 minutes, right or wrong, then refused until the oldest try is 10 minutes old.
/// A whole team on one network signs in from one address, so the limit has room for them.
pub const SIGN_INS_PER_WINDOW: usize = 30;
pub const SIGN_IN_WINDOW: Duration = Duration::from_secs(600);
const MAX_BODY: usize = 2048;

const PHONE_HTML: &str = include_str!("../../../../app/modules/intercom_remote/static/phone.html");
const PHONE_JS: &str = include_str!("../../../../app/modules/intercom_remote/static/phone.js");

/// One refusal for a bad login, a disabled account and a user not marked remote allowed, so the page tells a guesser nothing.
pub const NO: &str = "That username and password are not allowed to connect from outside.";

/// Kept in memory. A refused address is logged once per window, not per try.
#[derive(Default)]
pub struct Limiter {
    tries: HashMap<String, VecDeque<Instant>>,
    logged: HashMap<String, Instant>,
}

impl Limiter {
    /// Whether this try from `ip` is one too many. A try that is let through is counted.
    pub fn slow(&mut self, ip: &str, now: Instant) -> bool {
        let q = self.tries.entry(ip.to_owned()).or_default();
        while q.front().is_some_and(|t| now.duration_since(*t) > SIGN_IN_WINDOW) {
            q.pop_front();
        }
        if q.len() >= SIGN_INS_PER_WINDOW {
            if self.logged.get(ip).is_none_or(|t| now.duration_since(*t) >= SIGN_IN_WINDOW) {
                self.logged.insert(ip.to_owned(), now);
                tracing::warn!("intercom remote: sign-in from {ip:?} refused: {SIGN_INS_PER_WINDOW} tries in {} minutes", SIGN_IN_WINDOW.as_secs() / 60);
            }
            return true;
        }
        q.push_back(now);
        if self.tries.len() > 1000 {
            self.tries.retain(|_, q| q.back().is_some_and(|t| now.duration_since(*t) <= SIGN_IN_WINDOW));
            self.logged.retain(|_, t| now.duration_since(*t) < SIGN_IN_WINDOW);
        }
        false
    }
}

#[derive(Clone)]
struct Ctx {
    host: Host,
    running: Slot,
    limiter: Arc<Mutex<Limiter>>,
}

impl Ctx {
    fn on(&self) -> Result<Arc<Running>, Response> {
        let running = self.running.lock().unwrap_or_else(PoisonError::into_inner).clone();
        running.ok_or_else(|| error(StatusCode::SERVICE_UNAVAILABLE, "The remote intercom is starting."))
    }
}

fn error(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({ "error": message }))).into_response()
}

fn broke(e: impl std::fmt::Display) -> Response {
    tracing::warn!("intercom_remote: {e}");
    error(StatusCode::INTERNAL_SERVER_ERROR, "That could not be done.")
}

/// A JSON object of at most 2 KiB; anything else is the empty object.
fn body(raw: &[u8]) -> Value {
    if raw.len() > MAX_BODY {
        return json!({});
    }
    serde_json::from_slice::<Value>(raw).ok().filter(Value::is_object).unwrap_or_else(|| json!({}))
}

async fn page(kind: &'static str, text: &'static str) -> Response {
    ([(header::CONTENT_TYPE, kind), (header::CACHE_CONTROL, "no-store")], text).into_response()
}

/// The address a request came from, for the sign-in limit ([`client_ip`]: a forwarded address is believed only from this computer).
fn client(parts: &Parts) -> String {
    parts.extensions.get::<Peer>().map_or_default(|p| client_ip(p.0, &parts.headers).to_string())
}

async fn sign_in(State(c): State<Ctx>, parts: Parts, raw: Bytes) -> Response {
    let refused = || error(StatusCode::TOO_MANY_REQUESTS, "Too many tries. Wait 10 minutes.");
    let slow = |key: &str| c.limiter.lock().unwrap_or_else(PoisonError::into_inner).slow(key, Instant::now());
    if slow(&client(&parts)) {
        return refused();
    }
    // The account is limited too, so tries from many addresses at one password count together.
    let data = body(&raw);
    if let Some(name) = data["username"].as_str() {
        if slow(&format!("user {}", relay_core::text::fold(name))) {
            return refused();
        }
    }
    let running = match c.on() {
        Ok(r) => r,
        Err(response) => return response,
    };
    let text = |k: &str| data[k].as_str().unwrap_or("");
    let no = || error(StatusCode::FORBIDDEN, NO);
    let Some(auth) = c.host.authorizer() else { return no() };
    // The phone app is already signed in and keeps no password: without a username, its session says who it is.
    let known = if data.get("username").is_some() {
        auth.password(text("username"), text("password")).await
    } else {
        auth.caller(&parts).await.map(|c| (c.id, c.shown().to_owned()))
    };
    let Some((user, name)) = known else { return no() };
    let pool = &running.shared.pool;
    if !store::allowed(pool, user).await.unwrap_or(false) || !c.host.user_can(user, "intercom.use").await {
        return no();
    }
    let Some(intercom) = c.host.using::<IntercomCap>(INTERCOM) else { return error(StatusCode::SERVICE_UNAVAILABLE, "The intercom is off.") };
    let agent = parts.headers.get(header::USER_AGENT).and_then(|v| v.to_str().ok()).unwrap_or("").to_owned();
    let label = data.get("name").cloned().unwrap_or_else(|| json!(""));
    let (credential, row) = match intercom.0.create_phone(user, label, agent).await {
        Ok(made) => made,
        Err(e) => return error(StatusCode::from_u16(e.status).unwrap_or(StatusCode::BAD_REQUEST), &e.text),
    };
    let Some(device) = row["id"].as_i64() else { return broke("a new phone has no id") };
    if let Err(e) = store::add_device(pool, device).await {
        return broke(e);
    }
    running.shared.log("remote_signed_in", Some(user), Some(device), None, json!({})).await;
    Json(json!({"credential": credential, "phone": {"id": device, "name": row["name"]}, "user": {"id": user, "name": name}, "socket": "/intercom/remote/ws"}))
        .into_response()
}

async fn socket(State(c): State<Ctx>, parts: Parts, ws: WebSocketUpgrade) -> Response {
    let running = match c.on() {
        Ok(r) => r,
        Err(response) => return response,
    };
    let Some(intercom) = c.host.using::<IntercomCap>(INTERCOM) else { return error(StatusCode::SERVICE_UNAVAILABLE, "The intercom is off.") };
    let ip = client(&parts);
    ws.on_upgrade(move |socket| intercom.0.serve(socket, ip, std::sync::Arc::clone(&running.hooks) as _))
}

/// The main bus's lanes, by number and name.
fn main_lanes(host: &Host) -> Vec<Value> {
    let config = host.using::<LanesCap>(LANES_CAP).map(|l| l.0.config());
    // The lanes set up on the bus; a bus with none set up yet offers them all, or no feed could be added.
    match config.as_ref().and_then(|c| c["lanes"].as_array()).filter(|lanes| !lanes.is_empty()) {
        Some(lanes) => lanes.iter().map(|l| json!({"lane": l["lane"], "name": l["name"].as_str().unwrap_or("")})).collect(),
        None => (1..=LANES).map(|n| json!({"lane": n, "name": ""})).collect(),
    }
}

/// The mixer's health and each saved feed's counters.
async fn feed_view(running: &Running) -> Value {
    let mix = running.bridge.media().mix();
    let heard = running.bridge.heard();
    let (mut used, mut outputs) = (0, Vec::new());
    if let Some(mix) = &mix {
        let status = mix.status();
        used = status.lanes.iter().filter(|l| l.patched).count();
        for o in &status.outputs {
            if let Some(channel) = o.id.strip_prefix("ch").and_then(|n| n.parse::<i64>().ok()) {
                outputs.push(json!({"channel": channel, "underruns": o.underruns, "resyncs": o.resyncs, "queued_ms": (f64::from(o.queued_ms) * 10.0).round() / 10.0}));
            }
        }
    }
    let rows: Vec<Value> = running
        .shared
        .feeds()
        .iter()
        .map(|f| {
            let mut row = f.json();
            let (state, counters) = match &mix {
                Some(mix) if heard.contains(&f.channel) => match mix.feed_status(f.channel, usize::try_from(f.lane).unwrap_or(0)) {
                    Some(s) => ("carried", Some(s)),
                    None if running.shared.main_engine().is_none() => ("no_engine", None),
                    None if mix.full() => ("refused", None),
                    None => ("failed", None),
                },
                _ => ("waiting", None),
            };
            row["state"] = json!(state);
            row["carried"] = json!(counters.as_ref().map_or(0, |s| s.carried));
            row["refused"] = json!(counters.as_ref().map_or(0, |s| s.refused));
            row["dropped"] = json!(counters.as_ref().map_or(0, |s| s.dropped));
            row
        })
        .collect();
    let channels = match running.shared.host.using::<IntercomCap>(INTERCOM) {
        Some(i) => i.0.channels().await,
        None => Vec::new(),
    };
    json!({"mixer": {"lanes_total": LANES, "lanes_used": used, "outputs": outputs}, "feeds": rows, "limit": MAX_FEEDS,
        "channels": channels.iter().map(|c| json!({"id": c["id"], "name": c["name"]})).collect::<Vec<_>>(), "main_lanes": main_lanes(&running.shared.host)})
}

async fn show(State(c): State<Ctx>) -> Response {
    let running = match c.on() {
        Ok(r) => r,
        Err(response) => return response,
    };
    let (people, sessions) = (store::people(&running.shared.pool).await, store::sessions(&running.shared.pool, 50).await);
    let (people, sessions) = match (people, sessions) {
        (Ok(p), Ok(s)) => (p, s),
        (Err(e), _) | (_, Err(e)) => return broke(e),
    };
    let mut out = feed_view(&running).await;
    out["bridge"] = running.bridge.view(running.crew.count());
    out["people"] = Value::Array(people);
    out["sessions"] = Value::Array(sessions);
    Json(out).into_response()
}

/// Sign out every remote phone of a user, and cut their sockets. Their local phones stay.
async fn revoke_phones(running: &Running, user: i64, actor: Option<i64>, reason: &'static str) -> Result<usize, sqlx::Error> {
    let devices = store::user_phones(&running.shared.pool, user).await?;
    if let Some(intercom) = running.shared.host.using::<IntercomCap>(INTERCOM) {
        for device in &devices {
            intercom.0.revoke_phone(*device, actor).await;
        }
    }
    running.crew.drop_user(&running.shared, user, reason);
    Ok(devices.len())
}

async fn allow(State(c): State<Ctx>, Path(user): Path<i64>, parts: Parts, raw: Bytes) -> Response {
    let running = match c.on() {
        Ok(r) => r,
        Err(response) => return response,
    };
    let on = body(&raw)["allowed"] == json!(true);
    let actor = c.host.caller(&parts).await.map(|a| a.id);
    let pool = &running.shared.pool;
    match store::user_exists(pool, user).await {
        Ok(true) => {}
        Ok(false) => return error(StatusCode::NOT_FOUND, "That user does not exist."),
        Err(e) => return broke(e),
    }
    if let Err(e) = store::set_allowed(pool, user, on, actor).await {
        return broke(e);
    }
    running.shared.log(if on { "remote_allowed" } else { "remote_disallowed" }, Some(user), None, actor, json!({})).await;
    if !on {
        if let Err(e) = revoke_phones(&running, user, actor, "remote_removed").await {
            return broke(e);
        }
    }
    Json(json!({"ok": true})).into_response()
}

async fn cut(State(c): State<Ctx>, Path(user): Path<i64>, parts: Parts) -> Response {
    let running = match c.on() {
        Ok(r) => r,
        Err(response) => return response,
    };
    let actor = c.host.caller(&parts).await.map(|a| a.id);
    match revoke_phones(&running, user, actor, "cut").await {
        Ok(n) => Json(json!({"cut": n})).into_response(),
        Err(e) => broke(e),
    }
}

/// Replace the list of main-bus lanes heard in a channel's remote mix: `{feeds: [{channel, lane, gain_db}]}`.
async fn put_feeds(State(c): State<Ctx>, parts: Parts, raw: Bytes) -> Response {
    let running = match c.on() {
        Ok(r) => r,
        Err(response) => return response,
    };
    let data = body(&raw);
    let Some(sent) = data["feeds"].as_array() else { return error(StatusCode::BAD_REQUEST, "Send the list of feeds.") };
    let mut new = clean_list(&data["feeds"]);
    if new.len() != sent.len() {
        return error(
            StatusCode::BAD_REQUEST,
            &format!("Each feed needs an intercom channel, a main-bus lane from 1 to {LANES} that is not already used for that channel, and a gain from {GAIN_MIN} to {GAIN_MAX} dB."),
        );
    }
    let Some(intercom) = c.host.using::<IntercomCap>(INTERCOM) else { return error(StatusCode::SERVICE_UNAVAILABLE, "The intercom is off.") };
    let channels = intercom.0.channels().await;
    let exists = |f: &Feed| channels.iter().any(|ch| ch["id"].as_i64() == Some(f.channel));
    let old = running.shared.feeds();
    let saved = |f: &Feed| old.iter().any(|o| (o.channel, o.lane) == (f.channel, f.lane));
    if new.iter().any(|f| !exists(f) && !saved(f)) {
        return error(StatusCode::BAD_REQUEST, "That intercom channel does not exist.");
    }
    // A channel deleted since its feed was saved: the feed goes, or the list (always sent whole) could never be saved again.
    new.retain(exists);
    if let Err(e) = c.host.replace_settings(KEY, &json!({"feeds": new.iter().map(Feed::json).collect::<Vec<_>>()})) {
        return broke(e);
    }
    // Move the running mixers from the old list to the new one.
    if let Some(mix) = running.bridge.media().mix() {
        for f in old.iter().filter(|f| !new.iter().any(|n| (n.channel, n.lane) == (f.channel, f.lane))) {
            mix.drop_feed(f.channel, usize::try_from(f.lane).unwrap_or(0));
        }
        let heard = running.bridge.heard();
        for f in new.iter().filter(|f| heard.contains(&f.channel)) {
            running.shared.start_feed(&mix, f);
        }
    }
    let count = format!("{} feed{}", new.len(), if new.len() == 1 { "" } else { "s" });
    c.host.note(&parts, "intercom_remote.feeds", "Changed the main-bus feeds of the remote intercom", &count, None).await;
    Json(feed_view(&running).await).into_response()
}

pub fn router(host: &Host, running: Slot) -> Router {
    let ctx = Ctx { host: host.clone(), running, limiter: Arc::default() };
    Router::new()
        .route("/intercom/remote/", get(|| page("text/html; charset=utf-8", PHONE_HTML)))
        .route("/intercom/remote/phone.js", get(|| page("text/javascript; charset=utf-8", PHONE_JS)))
        .route("/intercom/remote/api/sign-in", post(sign_in))
        .route("/intercom/remote/ws", get(socket))
        .route("/api/admin/intercom-remote", gate(host, "intercom_remote.view", get(show)))
        .route("/api/admin/intercom-remote/users/{user_id}/allow", gate(host, "intercom_remote.manage", post(allow)))
        .route("/api/admin/intercom-remote/users/{user_id}/cut", gate(host, "intercom_remote.manage", post(cut)))
        .route("/api/admin/intercom-remote/feeds", gate(host, "intercom_remote.manage", put(put_feeds)))
        .with_state(ctx)
}
