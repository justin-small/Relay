//! The UniFi module's background work (`service.py`, #358). While the module is on, one loop reads the console on a schedule:
//!
//! - the client list every `poll_s` seconds (presence: joins, roams, leaves), and at once when the live event stream says a client changed (the stream needs
//!   the local user; without one, polling alone);
//! - internet health and Relay's own probes every minute, kept as history ([`crate::history`]);
//! - the gear (ports, PoE, firmware, radios) every minute; Wi-Fi neighbours every 10 minutes;
//! - NDI and Dante from traffic flows every 2 minutes; the console's change log every 5; speed tests every 30.
//!
//! A reading that fails says so on its own part of the page and does not stop the others.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use futures_util::{SinkExt, StreamExt};
use relay_core::timeline::{self, Kind, Level};
use relay_core::Host;
use serde_json::{json, Map, Value};
use sqlx::SqlitePool;
use tokio::sync::Notify;
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::Message;

use crate::controller::{Controller, Fail, UNTRUSTED};
use crate::presence::Presence;
use crate::settings::{self, show_fingerprint};
use crate::{history, readings, KEY};

pub const UNREADABLE: &str = "Relay could not read this from the console.";
/// How often each part is read, in seconds, in the order the parts are read.
pub const EVERY: [(&str, f64); 7] = [("internet", 60.0), ("gear", 60.0), ("neighbours", 600.0), ("av", 120.0), ("changes", 300.0), ("speedtests", 1800.0), ("fold", 3600.0)];
pub const AV_WINDOW_S: f64 = 300.0;
/// Stream messages that mean a client came or went.
const EVENT_KINDS: [&str; 3] = ["sta:sync", "client:sync", "events"];
/// The most gear named on the timeline for one reading: a switch can take everything behind it down.
const NAMED_MAX: usize = 5;
const MONTH_MS: i64 = 30 * 86_400_000;

/// Waits a test turns down.
#[derive(Clone, Debug)]
pub struct Tuning {
    /// Between looks for the local user while there is none, and the first wait after the event stream drops.
    pub stream_wait: Duration,
    /// How long one connection or answer may take.
    pub timeout: Duration,
    /// How long the event stream may say nothing before it is pinged.
    pub ping: Duration,
    /// How long it may say nothing at all, pongs included, before it is taken for dead.
    pub quiet: Duration,
    /// How long an older client list API is used before the newer one is asked again.
    pub retry_api: Duration,
}

impl Default for Tuning {
    fn default() -> Self {
        Self {
            stream_wait: Duration::from_secs(5),
            timeout: Duration::from_secs(10),
            ping: Duration::from_secs(5),
            quiet: Duration::from_secs(60),
            retry_api: Duration::from_secs(300),
        }
    }
}

pub fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

#[derive(Default)]
struct Inner {
    presence: Presence,
    clients: Vec<Value>,
    problem: String,
    untrusted: String,
    site: Value,
    api: String,
    api_since: f64,
    checked_at: f64,
    due: BTreeMap<&'static str, f64>,
    parts: Map<String, Value>,
    part_problems: Map<String, Value>,
    part_at: Map<String, Value>,
    counters: readings::Counters,
    heard: Vec<Value>,
    /// The gear the last good reading said was offline, by MAC address.
    offline: BTreeSet<String>,
    stream: Map<String, Value>,
    sig: Option<String>,
    /// The local user's session on the console while the event stream is held, so a stop can sign it out.
    cookie: String,
}

fn stream_off() -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("state".into(), json!("off"));
    m.insert("detail".into(), json!(""));
    m.insert("events".into(), json!(0));
    m.insert("since".into(), Value::Null);
    m
}

/// What to tell the timeline about gear that went offline or came back since the last good reading (#1232), bringing `was` up
/// to date. A controller that does not answer gives no reading, so its own outage blames no gear.
fn gone_and_back(was: &mut BTreeSet<String>, gear: &[Value]) -> Vec<(Level, String)> {
    let mac = |g: &Value| g["mac"].as_str().unwrap_or("").to_owned();
    let is: BTreeSet<String> = gear.iter().filter(|g| g["online"] != json!(true)).map(mac).collect();
    let mut out = Vec::new();
    for (level, state, off) in [(Level::Warning, "offline", true), (Level::Info, "online again", false)] {
        let changed = gear.iter().filter(|g| is.contains(&mac(g)) == off && was.contains(&mac(g)) != off);
        let names: Vec<&str> = changed.map(|g| g["name"].as_str().filter(|n| !n.is_empty()).unwrap_or("a device")).collect();
        let named = names.iter().take(NAMED_MAX).copied().collect::<Vec<_>>().join(", ");
        match names.len() {
            0 => {}
            1 => out.push((level, format!("UniFi says {named} is {state}"))),
            2..=NAMED_MAX => out.push((level, format!("UniFi says {named} are {state}"))),
            n => out.push((level, format!("UniFi says {n} devices are {state}, {named} among them"))),
        }
    }
    *was = is;
    out
}

pub struct Service {
    host: Host,
    tuning: Tuning,
    inner: Mutex<Inner>,
    pool: Mutex<Option<SqlitePool>>,
    wake: Notify,
    /// Told after each client list read: the other readings have their own task, so a slow one never delays the next list.
    listed: Notify,
    tasks: Mutex<Vec<JoinHandle<()>>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Service {
    pub fn new(host: Host, tuning: Tuning) -> Arc<Self> {
        let inner = Inner { stream: stream_off(), site: json!({}), ..Inner::default() };
        Arc::new(Self { host, tuning, inner: Mutex::new(inner), pool: Mutex::new(None), wake: Notify::new(), listed: Notify::new(), tasks: Mutex::new(Vec::new()) })
    }

    /// Where the internet history is kept; without one it is not kept and the rest still works.
    pub fn use_database(&self, pool: Option<SqlitePool>) {
        *lock(&self.pool) = pool;
    }

    pub fn pool(&self) -> Option<SqlitePool> {
        lock(&self.pool).clone()
    }

    pub fn settings(&self) -> Value {
        settings::clean(&self.host.settings(KEY).unwrap_or(Value::Null))
    }

    // ---------------------------------------------------------------- lifecycle
    pub fn start(self: &Arc<Self>) {
        let mut tasks = lock(&self.tasks);
        if tasks.iter().any(|t| !t.is_finished()) {
            return;
        }
        tasks.clear();
        let (me, other, rest) = (Arc::clone(self), Arc::clone(self), Arc::clone(self));
        tasks.push(tokio::spawn(async move { me.run().await }));
        tasks.push(tokio::spawn(async move { other.events().await }));
        tasks.push(tokio::spawn(async move { rest.follow_ups().await }));
    }

    pub async fn stop(&self) {
        let tasks: Vec<JoinHandle<()>> = std::mem::take(&mut *lock(&self.tasks));
        for t in &tasks {
            t.abort();
        }
        for t in tasks {
            let _ = t.await;
        }
        let cookie = std::mem::take(&mut lock(&self.inner).cookie);
        if !cookie.is_empty() {
            let s = self.settings();
            let ctl = Controller::from_settings(self.host.net(), &s).with_timeout(self.tuning.timeout);
            ctl.logout(&cookie).await;
        }
        let mut i = lock(&self.inner);
        *i = Inner { stream: stream_off(), site: json!({}), ..Inner::default() };
    }

    pub fn poke(&self) {
        self.wake.notify_one();
    }

    async fn run(self: Arc<Self>) {
        loop {
            self.check().await;
            self.listed.notify_one();
            let poll = self.settings()["poll_s"].as_u64().unwrap_or(30);
            let _ = tokio::time::timeout(Duration::from_secs(poll), self.wake.notified()).await;
        }
    }

    /// The readings besides the client list. The internet probes take seconds each when nothing answers.
    async fn follow_ups(self: Arc<Self>) {
        loop {
            self.listed.notified().await;
            self.extras(false).await;
        }
    }

    // ---------------------------------------------------------------- the client list
    fn controller(&self, s: &Value) -> Controller {
        let mut ctl = Controller::from_settings(self.host.net(), s).with_timeout(self.tuning.timeout);
        if let Some(id) = lock(&self.inner).site["id"].as_str() {
            id.clone_into(&mut ctl.site_id);
        }
        ctl
    }

    pub async fn check(&self) {
        let s = self.settings();
        let text = |k: &str| s[k].as_str().unwrap_or("").to_owned();
        if text("host").is_empty() || text("api_key").is_empty() {
            let mut i = lock(&self.inner);
            i.problem.clear();
            i.untrusted.clear();
            i.site = json!({});
            i.presence.reset();
            i.parts.clear();
            i.checked_at = 0.0;
            i.sig = None;
            return;
        }
        let sig = format!("{}|{}|{}|{}|{}", text("host"), s["port"], text("site"), text("api_key"), text("fingerprint"));
        {
            let mut i = lock(&self.inner);
            if i.sig.as_deref() != Some(sig.as_str()) {
                // Another controller or site: start afresh.
                i.presence.reset();
                i.site = json!({});
                i.due.clear();
                i.parts.clear();
                i.part_problems.clear();
                i.counters.clear();
                i.offline.clear();
                i.api.clear();
                i.sig = Some(sig);
            }
        }
        let mut ctl = self.controller(&s);
        let started = now();
        {
            // A passing error moves the list to an older API, so the newer one is asked again after a while.
            let mut i = lock(&self.inner);
            if i.api != "v2" && !i.api.is_empty() && started - i.api_since >= self.tuning.retry_api.as_secs_f64() {
                i.api.clear();
            }
            ctl.api.clone_from(&i.api);
        }
        let outcome = async {
            if ctl.site_id.is_empty() {
                let site = ctl.find_site().await?;
                lock(&self.inner).site = site;
            }
            ctl.clients().await
        }
        .await;
        let mut i = lock(&self.inner);
        match outcome {
            Err(Fail::Untrusted(fp)) => {
                i.untrusted = fp;
                UNTRUSTED.clone_into(&mut i.problem);
            }
            Err(Fail::Problem(t)) => {
                i.problem = t;
                i.untrusted.clear();
            }
            Ok(found) => {
                i.problem.clear();
                i.untrusted.clear();
                if i.api != ctl.api {
                    i.api.clone_from(&ctl.api);
                    i.api_since = started;
                }
                i.checked_at = started;
                i.clients.clone_from(&found);
                i.presence.update(&found, started, s["away_s"].as_f64().unwrap_or(300.0));
            }
        }
    }

    // ---------------------------------------------------------------- everything else, each on its own schedule
    pub async fn extras(&self, force: bool) {
        {
            let i = lock(&self.inner);
            if i.checked_at == 0.0 || !i.problem.is_empty() || !i.untrusted.is_empty() {
                return;
            }
        }
        let s = self.settings();
        let ctl = self.controller(&s);
        let started = now();
        for (part, every) in EVERY {
            {
                let mut i = lock(&self.inner);
                if !force && i.due.get(part).is_some_and(|d| *d > started) {
                    continue;
                }
                i.due.insert(part, started + every);
            }
            let result = self.read(part, &ctl, &s, started).await;
            let mut i = lock(&self.inner);
            match result {
                Ok(()) => {
                    i.part_problems.remove(part);
                    i.part_at.insert(part.to_owned(), json!(started));
                }
                Err(fail) => {
                    let sentence = match &fail {
                        Fail::Problem(t) if !t.is_empty() => t.clone(),
                        _ => UNREADABLE.to_owned(),
                    };
                    i.part_problems.insert(part.to_owned(), json!(sentence));
                }
            }
        }
    }

    async fn read(&self, part: &str, ctl: &Controller, s: &Value, now: f64) -> Result<(), Fail> {
        let ms = (now * 1000.0) as i64;
        match part {
            "internet" => {
                let mut net = readings::internet(&ctl.health().await?);
                let net_ref = self.host.net();
                let target = s["probe_target"].as_str().unwrap_or("").to_owned();
                let ((gw_ms, gw_loss), (ext_ms, ext_loss)) = tokio::join!(
                    history::probe(net_ref, s["host"].as_str().unwrap_or(""), ctl.port, history::PROBE_TRIES),
                    history::probe(net_ref, &target, history::PROBE_PORT, history::PROBE_TRIES)
                );
                let num = |x: Option<f64>| x.map_or(Value::Null, |x| json!(x));
                net["probe"] = json!({"gateway": {"ms": num(gw_ms), "loss": gw_loss}, "outside": {"target": target, "ms": num(ext_ms), "loss": ext_loss}});
                let sample = json!({"down_bps": net["down_bps"], "up_bps": net["up_bps"], "latency_ms": net["latency_ms"], "drops": net["drops"], "availability": net["availability"],
                                    "gw_ms": num(gw_ms), "gw_loss": gw_loss, "ext_ms": num(ext_ms), "ext_loss": ext_loss});
                lock(&self.inner).parts.insert("internet".into(), net);
                if let Some(pool) = self.pool() {
                    if history::record(&pool, &sample, now).await.is_err() {
                        tracing::warn!("unifi: could not keep internet history");
                    }
                }
            }
            "fold" => {
                if let Some(pool) = self.pool() {
                    if history::fold(&pool, now).await.is_err() {
                        tracing::warn!("unifi: could not fold internet history");
                    }
                }
            }
            "speedtests" => {
                let rows = ctl.speedtests(ms - MONTH_MS, ms).await?;
                lock(&self.inner).parts.insert("speedtests".into(), Value::Array(readings::speedtests(&rows)));
            }
            "gear" => {
                let devices = ctl.gear().await?;
                let (clients, before, heard) = {
                    let i = lock(&self.inner);
                    (i.clients.clone(), i.counters.clone(), i.heard.clone())
                };
                let g = readings::gear(&devices, &clients, &before);
                let wifi = readings::wifi(&g, &clients, &heard);
                let changed = {
                    let mut i = lock(&self.inner);
                    let changed = gone_and_back(&mut i.offline, &g);
                    i.counters = readings::counters(&g);
                    i.parts.insert("gear".into(), Value::Array(g));
                    i.parts.insert("wifi".into(), wifi);
                    changed
                };
                for (level, text) in changed {
                    timeline::add(&self.host, KEY, Kind::Connection, level, &text);
                }
            }
            "neighbours" => {
                let heard = ctl.neighbours().await?;
                let mut i = lock(&self.inner);
                if let Some(g) = i.parts.get("gear").and_then(Value::as_array).cloned() {
                    let wifi = readings::wifi(&g, &i.clients, &heard);
                    i.parts.insert("wifi".into(), wifi);
                }
                i.heard = heard;
            }
            "av" => {
                let flows = ctl.flows(ms - (AV_WINDOW_S * 1000.0) as i64, ms, 10, 200).await?;
                let clients = lock(&self.inner).clients.clone();
                let devices = readings::av(&flows, &clients, AV_WINDOW_S);
                lock(&self.inner).parts.insert("av".into(), json!({"devices": devices, "flows": flows.len(), "window_s": AV_WINDOW_S}));
            }
            "changes" => {
                let rows = ctl.changes(ms - MONTH_MS, ms, 50).await?;
                lock(&self.inner).parts.insert("changes".into(), Value::Array(readings::changes(&rows)));
            }
            _ => {}
        }
        Ok(())
    }

    // ---------------------------------------------------------------- the live event stream (local user only)
    fn stream_set(&self, state: &str, detail: &str, since: Option<f64>) {
        let mut i = lock(&self.inner);
        i.stream.insert("state".into(), json!(state));
        i.stream.insert("detail".into(), json!(detail));
        if let Some(t) = since {
            i.stream.insert("since".into(), json!(t));
        }
    }

    /// Sign in as the local user and hold the console's event stream open; a client event polls at once.
    async fn events(self: Arc<Self>) {
        let mut backoff = self.tuning.stream_wait;
        loop {
            let s = self.settings();
            let text = |k: &str| s[k].as_str().unwrap_or("").to_owned();
            let waiting = {
                let i = lock(&self.inner);
                text("host").is_empty() || text("username").is_empty() || text("password").is_empty() || !i.untrusted.is_empty() || i.checked_at == 0.0
            };
            if waiting {
                self.stream_set(if text("username").is_empty() { "off" } else { "waiting" }, "", None);
                tokio::time::sleep(self.tuning.stream_wait).await;
                continue;
            }
            let ctl = self.controller(&s);
            match self.hold(&ctl, &s).await {
                Ok(()) => backoff = self.tuning.stream_wait,
                Err(Fail::Problem(t)) => self.stream_set("error", if t.is_empty() { "The console refused the event stream." } else { &t }, None),
                Err(Fail::Untrusted(_)) => self.stream_set("error", UNTRUSTED, None),
            }
            let cookie = std::mem::take(&mut lock(&self.inner).cookie);
            if !cookie.is_empty() {
                ctl.logout(&cookie).await;
            }
            tokio::time::sleep(backoff).await;
            backoff = (backoff * 2).min(Duration::from_secs(120));
        }
    }

    /// One held connection: `Ok` when it was live and then ended or the local user changed, `Err` when it never got going.
    async fn hold(&self, ctl: &Controller, s: &Value) -> Result<(), Fail> {
        let (user, pass) = (s["username"].as_str().unwrap_or(""), s["password"].as_str().unwrap_or_default());
        let cookie = ctl.login(user, pass).await?;
        lock(&self.inner).cookie.clone_from(&cookie);
        let tls = ctl.connect().await?;
        let closed = || Fail::problem("The event stream closed. Relay reconnects by itself.");
        let authority = if ctl.host.contains(':') { format!("[{}]:{}", ctl.host, ctl.port) } else { format!("{}:{}", ctl.host, ctl.port) };
        let mut request = format!("wss://{authority}{}", ctl.events_path()).into_client_request().map_err(|_| closed())?;
        request.headers_mut().insert("Cookie", HeaderValue::from_str(&cookie).map_err(|_| closed())?);
        let config = WebSocketConfig::default().max_message_size(Some(8 << 20)).max_frame_size(Some(8 << 20));
        let (mut ws, _) = match tokio::time::timeout(self.tuning.timeout, tokio_tungstenite::client_async_with_config(request, tls, Some(config))).await {
            Ok(Ok(w)) => w,
            _ => return Err(Fail::problem("The console refused the event stream.")),
        };
        self.stream_set("live", "", Some(now()));
        let mut last_poke: Option<Instant> = None;
        let mut heard = Instant::now();
        // Anything about the connection changing ends the session, so it cannot outlive the trust it started with.
        let held = ["host", "port", "site", "api_key", "fingerprint", "username", "password"];
        loop {
            let next = tokio::time::timeout(self.tuning.ping, ws.next()).await;
            if matches!(next, Ok(Some(Ok(_)))) {
                heard = Instant::now();
            }
            match next {
                Ok(None | Some(Err(_) | Ok(Message::Close(_)))) => break,
                Ok(Some(Ok(Message::Text(msg)))) => {
                    let kind = serde_json::from_str::<Value>(msg.as_str()).ok().and_then(|v| v["meta"]["message"].as_str().map(str::to_owned)).unwrap_or_default();
                    if EVENT_KINDS.contains(&kind.as_str()) {
                        let mut i = lock(&self.inner);
                        let n = i.stream.get("events").and_then(Value::as_u64).unwrap_or(0);
                        i.stream.insert("events".into(), json!(n + 1));
                        drop(i);
                        if last_poke.is_none_or(|t| t.elapsed() >= Duration::from_secs(3)) {
                            last_poke = Some(Instant::now());
                            self.poke();
                        }
                    }
                }
                Err(_) => {
                    // A half-open connection never answers, and is dropped once it has been quiet too long.
                    let sent = tokio::time::timeout(self.tuning.timeout, ws.send(Message::Ping(Vec::new().into()))).await;
                    if !matches!(sent, Ok(Ok(()))) || heard.elapsed() >= self.tuning.quiet {
                        break;
                    }
                }
                Ok(Some(Ok(_))) => {}
            }
            let current = self.settings();
            if held.iter().any(|k| current[*k] != s[*k]) {
                break;
            }
        }
        let _ = ws.close(None).await;
        self.stream_set("error", "The event stream closed. Relay reconnects by itself.", None);
        Ok(())
    }

    // ---------------------------------------------------------------- what the page, health and pills read
    /// `(level, detail)`: `ok`, `warn`, `error` or `idle`, and a sentence.
    pub fn health(&self) -> (&'static str, String) {
        let s = self.settings();
        if s["host"].as_str().is_none_or(str::is_empty) || s["api_key"].as_str().is_none_or(str::is_empty) {
            return ("idle", "Not set up: add the controller's address and a read-only API key.".to_owned());
        }
        let (untrusted, problem, checked, n, site) = {
            let i = lock(&self.inner);
            (!i.untrusted.is_empty(), i.problem.clone(), i.checked_at, i.presence.online().len(), i.site["name"].as_str().filter(|n| !n.is_empty()).unwrap_or("the site").to_owned())
        };
        if untrusted {
            return ("warn", "Waiting for an admin to trust the controller's certificate.".to_owned());
        }
        if !problem.is_empty() {
            return ("error", problem);
        }
        if checked == 0.0 {
            return ("idle", "Connecting to the controller…".to_owned());
        }
        let warns = self.warnings();
        if let Some(first) = warns.first() {
            return ("warn", format!("{} thing{} to check: {first}", warns.len(), if warns.len() == 1 { "" } else { "s" }));
        }
        ("ok", format!("Reading {site}: {n} client{} online", if n == 1 { "" } else { "s" }))
    }

    pub fn warnings(&self) -> Vec<String> {
        let i = lock(&self.inner);
        let mut out: Vec<String> = Vec::new();
        let net = i.parts.get("internet").cloned().unwrap_or(Value::Null);
        if net.is_object() {
            let status = net["status"].as_str().unwrap_or("");
            if !matches!(status, "ok" | "unknown") {
                out.push("The internet connection is down.".to_owned());
            }
            let ext = &net["probe"]["outside"];
            if let Some(loss) = ext["loss"].as_f64().filter(|l| *l >= 34.0) {
                out.push(format!("{}% of Relay's checks to {} failed.", loss.trunc() as i64, ext["target"].as_str().unwrap_or("None")));
            }
            if let Some(lat) = net["latency_ms"].as_f64().filter(|l| *l >= 150.0) {
                out.push(format!("Internet latency is {} ms.", lat.trunc() as i64));
            }
        }
        for g in i.parts.get("gear").and_then(Value::as_array).into_iter().flatten() {
            if g["online"] != json!(true) {
                out.push(format!("{} is offline.", g["name"].as_str().unwrap_or("")));
            }
            out.extend(g["warnings"].as_array().into_iter().flatten().filter_map(|w| w.as_str().map(str::to_owned)));
        }
        for r in i.parts.get("wifi").map(|w| &w["radios"]).and_then(Value::as_array).into_iter().flatten() {
            if let Some(w) = r["warn"].as_str().filter(|w| !w.is_empty()) {
                out.push(w.to_owned());
            }
        }
        out
    }

    /// The top bar's internet pill, or none while there is nothing read or something is wrong with the connection to the console.
    pub fn pill(&self) -> Vec<Value> {
        let i = lock(&self.inner);
        let Some(net) = i.parts.get("internet").filter(|_| i.problem.is_empty() && i.untrusted.is_empty()) else { return Vec::new() };
        let status_ok = matches!(net["status"].as_str().unwrap_or(""), "ok" | "unknown");
        let ext = &net["probe"]["outside"];
        let loss = ext["loss"].as_f64().unwrap_or(0.0);
        let lat = net["latency_ms"].as_f64();
        let bad = !status_ok || loss >= 34.0 || lat.unwrap_or(0.0) >= 150.0;
        let mut text = if status_ok {
            match lat {
                Some(l) => format!("INTERNET {} MS", l.trunc() as i64),
                None => "INTERNET".to_owned(),
            }
        } else {
            "INTERNET DOWN".to_owned()
        };
        if loss >= 34.0 && status_ok {
            text += &format!(" · {}% LOST", loss.trunc() as i64);
        }
        let mut pill = json!({"id": "unifi-internet", "text": text, "href": "#network/unifi"});
        if bad {
            pill["level"] = json!("error");
        }
        vec![pill]
    }

    fn where_of(&self, i: &Inner, c: &Value) -> String {
        let up = c["uplink"].as_str().unwrap_or("");
        let from_gear = i.parts.get("gear").and_then(Value::as_array).into_iter().flatten().find(|g| g["mac"].as_str() == Some(up)).and_then(|g| g["name"].as_str()).unwrap_or("").to_owned();
        let name = if from_gear.is_empty() { c["uplink_name"].as_str().unwrap_or("").to_owned() } else { from_gear };
        if c["wired"] == json!(true) {
            return match c["port"].as_i64() {
                Some(p) => format!("{} port {p}", if name.is_empty() { "switch" } else { &name }),
                None => name,
            };
        }
        [name.as_str(), c["ssid"].as_str().unwrap_or("")].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" · ")
    }

    /// False while the last read of the console failed: what is held is old, so the map is told nothing is being reported.
    pub fn readable(&self) -> bool {
        !self.configured() || self.current()
    }

    fn configured(&self) -> bool {
        let s = self.settings();
        ["host", "api_key"].iter().all(|k| s[*k].as_str().is_some_and(|v| !v.is_empty()))
    }

    /// Whether what is held was read a few polls ago at most, and the console still answers.
    fn current(&self) -> bool {
        let poll = self.settings()["poll_s"].as_f64().unwrap_or(30.0);
        let i = lock(&self.inner);
        i.problem.is_empty() && i.untrusted.is_empty() && i.checked_at > 0.0 && now() - i.checked_at <= 3.0 * poll + 30.0
    }

    /// What this console knows, for the network map: the gear with its ports, the clients with the switch and port each is on, and which clients carry NDI
    /// or Dante. Read from what is already in memory.
    pub fn map_devices(&self) -> Vec<Value> {
        let i = lock(&self.inner);
        let gear: Vec<&Value> = i.parts.get("gear").and_then(Value::as_array).into_iter().flatten().collect();
        let av: Vec<&Value> = i.parts.get("av").map(|a| &a["devices"]).and_then(Value::as_array).into_iter().flatten().collect();
        let mut out: Vec<Value> = Vec::new();
        for g in &gear {
            let up = &g["uplink"];
            let parent = if up["to"].as_str().is_some_and(|t| !t.is_empty()) { gear.iter().find(|o| o["name"] == up["to"]).and_then(|o| o["mac"].as_str()).unwrap_or("").to_owned() } else { String::new() };
            let kind = match g["kind"].as_str() {
                Some("gateway") => "gateway",
                Some("access point" | "ap") => "ap",
                _ => "switch",
            };
            let model = g["model"].as_str().unwrap_or("");
            out.push(json!({
                "mac": g["mac"], "ip": g["ip"], "name": g["name"], "kind": kind,
                "uplink_mac": parent, "uplink_port": if parent.is_empty() { Value::Null } else { up["port"].clone() }, "speed": up["speed"].clone(), "poe_w": g["poe_w"],
                "tags": if model.is_empty() { json!([]) } else { json!([model]) }, "ports": if g["ports"].is_null() { json!([]) } else { g["ports"].clone() },
                "model": model, "poe_budget_w": g["poe_budget_w"], "offline": g["online"] != json!(true),
            }));
        }
        for c in i.presence.online() {
            let mac = c["mac"].as_str().unwrap_or("");
            let flows = av.iter().find(|a| a["mac"].as_str() == Some(mac));
            let uplink = c["uplink"].as_str().unwrap_or("");
            let wired = c["wired"] == json!(true);
            let port = if wired { gear.iter().filter(|g| g["mac"].as_str() == Some(uplink)).flat_map(|g| g["ports"].as_array().into_iter().flatten()).find(|p| p["port"] == c["port"]) } else { None };
            let blank = json!({});
            let port = port.unwrap_or(&blank);
            let has = |k: &str| flows.map_or(Value::Null, |f| json!(f["kinds"].as_array().is_some_and(|ks| ks.iter().any(|x| x == k))));
            out.push(json!({
                "mac": c["mac"], "ip": c["ip"], "host": c["hostname"],
                "name": if c["name"].as_str().is_some_and(|n| !n.is_empty()) { c["name"].clone() } else { c["hostname"].as_str().map_or(json!(""), |h| json!(h)) },
                "uplink_mac": if gear.iter().any(|g| g["mac"].as_str() == Some(uplink)) { json!(uplink) } else { json!("") },
                "uplink_port": if wired { c["port"].clone() } else { Value::Null },
                "port_name": port["name"].as_str().unwrap_or(""), "speed": port["speed"].clone(), "poe_w": port["poe_w"].clone(), "errors": port["errors"].clone(),
                "ndi": has("ndi"), "dante": has("dante"), "identified_by": if flows.is_some() { json!(["traffic flows"]) } else { json!([]) },
            }));
        }
        out
    }

    /// The clients on the network now, in the shape the crew page's Wi-Fi check-in reads.
    pub fn online(&self) -> Vec<Value> {
        // Empty once what is held is old, so nobody is checked in from a list the console no longer stands behind.
        if !self.current() {
            return Vec::new();
        }
        lock(&self.inner).presence.online()
    }

    pub fn by_ip(&self, ip: &str) -> Option<Value> {
        if !self.current() {
            return None;
        }
        lock(&self.inner).presence.by_ip(ip)
    }

    /// The fingerprint of the certificate the console showed and the admin has not trusted yet (`""` when there is none).
    pub fn untrusted(&self) -> String {
        lock(&self.inner).untrusted.clone()
    }

    pub fn clear_untrusted(&self) {
        lock(&self.inner).untrusted.clear();
    }

    /// For a test: change a field of a client the presence holds.
    pub fn set_client(&self, mac: &str, key: &str, value: Value) {
        lock(&self.inner).presence.set(mac, key, value);
    }

    pub fn snapshot(&self) -> Value {
        let s = self.settings();
        let (level, detail) = self.health();
        let warnings = self.warnings();
        let i = lock(&self.inner);
        let mut online = i.presence.online();
        let key = |c: &Value| -> String {
            ["name", "hostname", "mac"].iter().find_map(|k| c[*k].as_str().filter(|v| !v.is_empty())).unwrap_or("").to_lowercase()
        };
        online.sort_by_key(key);
        let clients: Vec<Value> = online
            .iter()
            .map(|c| {
                let mut row = json!({"mac": c["mac"], "name": c["name"].as_str().unwrap_or(""), "hostname": c["hostname"].as_str().unwrap_or(""), "ip": c["ip"].as_str().unwrap_or(""),
                                     "wired": c["wired"] == json!(true), "where": self.where_of(&i, c), "network": c["network"].as_str().unwrap_or(""), "model": c["model"].as_str().unwrap_or(""),
                                     "guest": truthy(&c["guest"]), "private": truthy(&c["private"]), "signal": c["signal"].clone(), "since": c["since"].clone(), "missing": c["missing"].clone()});
                if c["signal"].is_null() {
                    row["signal"] = Value::Null;
                }
                row
            })
            .collect();
        let events: Vec<Value> = i
            .presence
            .events
            .iter()
            .take(100)
            .map(|e| {
                let mut e = e.clone();
                e["where"] = json!(self.where_of(&i, &e));
                e
            })
            .collect();
        let changes: Vec<&Value> = i.parts.get("changes").and_then(Value::as_array).into_iter().flatten().collect();
        let part = |k: &str| i.parts.get(k).cloned().unwrap_or(Value::Null);
        json!({
            "settings": settings::public(&s),
            "configured": s["host"].as_str().is_some_and(|h| !h.is_empty()) && s["api_key"].as_str().is_some_and(|h| !h.is_empty()),
            "level": level, "detail": detail, "problem": i.problem,
            "untrusted": if i.untrusted.is_empty() { String::new() } else { show_fingerprint(&i.untrusted) },
            "site": i.site, "api": i.api, "checked_at": if i.checked_at == 0.0 { Value::Null } else { json!(i.checked_at) }, "stream": Value::Object(i.stream.clone()),
            "warnings": warnings, "clients": clients, "events": events,
            "internet": part("internet"), "speedtests": i.parts.get("speedtests").and_then(Value::as_array).map_or_default(|a| a.iter().take(30).cloned().collect::<Vec<_>>()),
            "gear": i.parts.get("gear").cloned().unwrap_or_else(|| json!([])), "wifi": part("wifi"), "av": part("av"),
            "changes": changes.iter().filter(|c| truthy(&c["change"])).take(50).collect::<Vec<_>>(),
            "signins": changes.iter().filter(|c| !truthy(&c["change"])).count(),
            "part_problems": Value::Object(i.part_problems.clone()), "part_at": Value::Object(i.part_at.clone()),
        })
    }
}

fn truthy(v: &Value) -> bool {
    crate::controller::truthy(v)
}
