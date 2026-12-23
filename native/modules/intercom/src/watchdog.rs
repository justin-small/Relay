//! The intercom's watchdog (`watchdog.py`, #276): checks what the intercom depends on every 5 s and keeps one card per check.
//!
//! Checks: LiveKit, the Relay app (event-loop lag, memory, open files), the database, the Cloudflare bridge (only while the remote intercom offers
//! it), audio quality per phone, local round-trip latency and talk grant time. LiveKit is the only thing restarted, and by its supervisor. Each
//! evaluator is a plain function of its measurements. Audio is never recorded or logged: a phone reports packet counts, jitter and a round trip.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use relay_core::remote::BridgeState;
use serde_json::{json, Value};
use sqlx::SqlitePool;

use crate::arbiter::Arbiter;
use crate::presence::Presence;
use crate::supervisor::{State, Supervisor};
use crate::store;

pub const EVERY_S: f64 = 5.0;
pub const LAG_TICK_S: f64 = 0.25;
const LAG_WINDOW_S: f64 = 5.0;
pub const LOSS_WINDOW_S: f64 = 10.0;
const GRANT_WINDOW_S: f64 = 300.0;
pub const AUDIO_WARN_EVERY_S: f64 = 300.0;

/// What each threshold is called on the page, in the settings' order.
pub const LABELS: [(&str, &str); 14] = [
    ("lag_warn_ms", "Event-loop lag, warn above (ms)"),
    ("lag_error_ms", "Event-loop lag, error above (ms)"),
    ("lag_error_s", "… held for (s)"),
    ("rss_warn_mb", "Relay memory, warn above (MB)"),
    ("db_write_warn_ms", "Database write, warn above (ms)"),
    ("wal_warn_mb", "Database WAL file, warn above (MB)"),
    ("backup_warn_h", "Last backup, warn when older than (h)"),
    ("bridge_error_s", "Cloudflare bridge down, error after (s)"),
    ("loss_warn_pct", "Packet loss, warn above (%)"),
    ("loss_error_pct", "Packet loss, error above (%)"),
    ("jitter_warn_ms", "Jitter, warn above (ms)"),
    ("jitter_error_ms", "Jitter, error above (ms)"),
    ("latency_warn_ms", "Round trip p95, warn above (ms)"),
    ("grant_warn_ms", "Talk grant p95, warn above (ms)"),
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    #[default]
    Idle,
    Ok,
    Warn,
    Error,
}

impl Level {
    pub fn name(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Ok => "ok",
            Self::Warn => "warn",
            Self::Error => "error",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub id: &'static str,
    pub title: &'static str,
    pub state: Level,
    pub detail: String,
    pub facts: Value,
}

impl Card {
    fn new(id: &'static str, title: &'static str, facts: Value) -> Self {
        Self { id, title, state: Level::Idle, detail: String::new(), facts }
    }

    fn is(mut self, state: Level, detail: impl Into<String>) -> Self {
        self.state = state;
        self.detail = detail.into();
        self
    }

    pub fn view(&self) -> Value {
        json!({"id": self.id, "title": self.title, "state": self.state.name(), "detail": self.detail, "facts": self.facts})
    }
}

fn threshold(t: &Value, key: &str) -> f64 {
    t[key].as_f64().or_else(|| crate::settings::THRESHOLDS.iter().find(|r| r.0 == key).map(|r| r.1)).unwrap_or(0.0)
}

fn plural(n: u64) -> &'static str {
    if n == 1 { "" } else { "s" }
}

/// Nearest-rank percentile; `None` for no values.
pub fn percentile(values: &[f64], p: f64) -> Option<f64> {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let rank = (p / 100.0 * sorted.len() as f64).ceil() as usize;
    sorted.get(rank.saturating_sub(1).min(sorted.len().saturating_sub(1))).copied()
}

// ------------------------------------------------------------------------------------------------------------------ evaluators (pure)
/// The supervisor's state. One failed check is a warning; the supervisor restarts after three and gives up after five restarts in ten minutes.
pub fn eval_livekit(state: State, detail: &str, fails: u32, counts: Option<(u64, u64)>) -> Card {
    let card = Card::new("livekit", "LiveKit", json!({"rooms": counts.map(|c| c.0), "participants": counts.map(|c| c.1), "failed_checks": fails}));
    let said = |fallback: &str| if detail.is_empty() { fallback.to_owned() } else { detail.to_owned() };
    match state {
        State::Running if fails == 0 => card.is(Level::Ok, format!("Running{}", counts.map_or_default(|(r, p)| format!(": {r} rooms, {p} on")))),
        State::Running => card.is(Level::Warn, format!("{fails} health check{} failed", plural(fails.into()))),
        State::Downloading | State::Starting | State::Restarting => card.is(Level::Warn, said("Starting")),
        State::Missing | State::Error => card.is(Level::Error, said("Not running")),
        State::Off => card.is(Level::Idle, "Not running"),
    }
}

fn tenth(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

/// The Relay process. It only measures and warns: Relay never restarts itself.
pub fn eval_app(t: &Value, lag_ms: Option<f64>, over_error_s: f64, rss_mb: Option<f64>, open_files: Option<usize>) -> Card {
    let card = Card::new("app", "Relay app", json!({"lag_ms": lag_ms.map(tenth), "rss_mb": rss_mb.map(f64::round), "open_files": open_files}));
    let Some(lag) = lag_ms else { return card.is(Level::Idle, "Measuring") };
    if over_error_s >= threshold(t, "lag_error_s") {
        card.is(Level::Error, format!("The server has been stalled over {} ms for {} s", threshold(t, "lag_error_ms"), over_error_s.floor()))
    } else if lag > threshold(t, "lag_warn_ms") {
        card.is(Level::Warn, format!("Event loop {lag:.0} ms behind"))
    } else if let Some(rss) = rss_mb.filter(|r| *r > threshold(t, "rss_warn_mb")) {
        card.is(Level::Warn, format!("Using {rss:.0} MB of memory"))
    } else {
        card.is(Level::Ok, format!("Loop {lag:.0} ms{}", rss_mb.map_or_default(|r| format!(", {r:.0} MB"))))
    }
}

/// The database. A failed write is an error, but local audio carries on from memory.
/// `new_install`: the intercom was set up less than a day ago, so no backup is due yet.
pub fn eval_db(t: &Value, write_ms: Option<f64>, wal_mb: Option<f64>, backup_age_h: Option<f64>, new_install: bool) -> Card {
    let card = Card::new("database", "Database", json!({"write_ms": write_ms.map(tenth), "wal_mb": wal_mb.map(tenth), "backup_age_h": backup_age_h.map(tenth)}));
    let Some(write) = write_ms else { return card.is(Level::Error, "Can't write to the database. Local audio carries on; changes and the log wait for it.") };
    let mut problems = Vec::new();
    if write > threshold(t, "db_write_warn_ms") {
        problems.push(format!("a write took {write:.0} ms"));
    }
    if let Some(wal) = wal_mb.filter(|w| *w > threshold(t, "wal_warn_mb")) {
        problems.push(format!("the WAL file is {wal:.0} MB"));
    }
    match backup_age_h {
        None if new_install => {}
        None => problems.push("no backup yet".to_owned()),
        Some(age) if age > threshold(t, "backup_warn_h") => problems.push(format!("the last backup is {age:.0} h old")),
        Some(_) => {}
    }
    if problems.is_empty() {
        return card.is(Level::Ok, format!("Write {write:.0} ms"));
    }
    let mut text = problems.join("; ");
    if let Some(first) = text.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    card.is(Level::Warn, text)
}

/// The Cloudflare bridge (the remote intercom). It never touches local audio, whatever its state.
pub fn eval_bridge(t: &Value, state: &str, detail: &str, down_s: f64, reachable: Option<bool>) -> Card {
    let card = Card::new("bridge", "Cloudflare bridge", json!({"state": state, "down_s": down_s.floor(), "cloud_reachable": reachable}));
    match state {
        "connected" if reachable == Some(false) => card.is(Level::Warn, "Connected, but Relay's cloud did not answer the last check"),
        "connected" => card.is(Level::Ok, "Connected"),
        "off" => card.is(Level::Idle, "Not running"),
        "missing" => card.is(Level::Error, if detail.is_empty() { "The bridge can't run on this computer" } else { detail }),
        _ if down_s >= threshold(t, "bridge_error_s") => card.is(Level::Error, format!("Down for {} min. Local audio is not affected.", (down_s / 60.0).floor())),
        _ => card.is(Level::Warn, format!("{}. Local audio is not affected.", if detail.is_empty() { "Reconnecting" } else { detail })),
    }
}

/// How one phone's audio is doing, or `None` when it has said nothing to judge by.
pub fn phone_level(t: &Value, loss_pct: Option<f64>, jitter_ms: Option<f64>) -> Option<Level> {
    let above = |v: Option<f64>, key: &str| v.is_some_and(|v| v > threshold(t, key));
    if above(loss_pct, "loss_error_pct") || above(jitter_ms, "jitter_error_ms") {
        Some(Level::Error)
    } else if above(loss_pct, "loss_warn_pct") || above(jitter_ms, "jitter_warn_ms") {
        Some(Level::Warn)
    } else {
        (loss_pct.is_some() || jitter_ms.is_some()).then_some(Level::Ok)
    }
}

/// A phone's name with its loss (%) and jitter (ms).
pub type PhoneAudio = (String, Option<f64>, Option<f64>);

/// `phones` over the last 10 s. The card is the worst phone.
pub fn eval_audio(t: &Value, phones: &[PhoneAudio]) -> Card {
    let card = Card::new("audio", "Audio quality", json!({"phones": phones.len()}));
    let rated: Vec<(Level, &PhoneAudio)> = phones.iter().filter_map(|p| phone_level(t, p.1, p.2).map(|l| (l, p))).collect();
    let key = |r: &(Level, &PhoneAudio)| (r.0, r.1 .1.unwrap_or(0.0), r.1 .2.unwrap_or(0.0));
    let worst = rated.iter().max_by(|a, b| key(a).partial_cmp(&key(b)).unwrap_or(std::cmp::Ordering::Equal));
    let Some(&(level, p)) = worst else { return card.is(Level::Idle, "No phone has reported yet") };
    let bits: Vec<String> = [p.1.map(|v| format!("{v:.1} % loss")), p.2.map(|v| format!("{v:.0} ms jitter"))].into_iter().flatten().collect();
    let bad = rated.iter().filter(|r| r.0 != Level::Ok).count();
    let detail = if level == Level::Ok {
        format!("{} phone{} fine; worst {}", rated.len(), plural(rated.len() as u64), bits.join(", "))
    } else {
        format!("{}: {}{}", p.0, bits.join(", "), if bad > 1 { format!(" ({bad} phones)") } else { String::new() })
    };
    card.is(level, detail)
}

pub fn eval_latency(t: &Value, rtts: &[f64]) -> Card {
    let (p50, p95) = (percentile(rtts, 50.0), percentile(rtts, 95.0));
    let card = Card::new("latency", "Local latency", json!({"p50_ms": p50, "p95_ms": p95, "samples": rtts.len()}));
    let (Some(p50), Some(p95)) = (p50, p95) else { return card.is(Level::Idle, "No phone connected") };
    if p95 > threshold(t, "latency_warn_ms") {
        card.is(Level::Warn, format!("Round trip p95 {p95:.0} ms (p50 {p50:.0} ms)"))
    } else {
        card.is(Level::Ok, format!("Round trip p50 {p50:.0} ms, p95 {p95:.0} ms"))
    }
}

pub fn eval_grant(t: &Value, grants_ms: &[f64]) -> Card {
    let (p50, p95) = (percentile(grants_ms, 50.0), percentile(grants_ms, 95.0));
    let card = Card::new("grant", "Talk grant time", json!({"p50_ms": p50, "p95_ms": p95, "samples": grants_ms.len()}));
    let (Some(p50), Some(p95)) = (p50, p95) else { return card.is(Level::Idle, "Nobody has pressed talk in the last 5 min") };
    if p95 > threshold(t, "grant_warn_ms") {
        card.is(Level::Warn, format!("Press to grant p95 {p95:.0} ms"))
    } else {
        card.is(Level::Ok, format!("Press to grant p50 {p50:.0} ms, p95 {p95:.0} ms"))
    }
}

// ------------------------------------------------------------------------------------------------------------------ measurements
/// How late a short scheduled sleep wakes up. A blocked runtime shows as one large sample.
#[derive(Default)]
pub struct LagMeter {
    samples: VecDeque<(f64, f64)>,
    over_since: Option<f64>,
}

impl LagMeter {
    pub fn add(&mut self, now: f64, lag_ms: f64, error_ms: f64) {
        self.samples.push_back((now, lag_ms));
        while self.samples.front().is_some_and(|s| now - s.0 > 60.0) {
            self.samples.pop_front();
        }
        if lag_ms > error_ms {
            // The stall began when this sleep should have ended, not when it did.
            self.over_since.get_or_insert(now - lag_ms / 1000.0);
        } else {
            self.over_since = None;
        }
    }

    pub fn lag_ms(&self, now: f64) -> Option<f64> {
        self.samples.iter().filter(|s| now - s.0 <= LAG_WINDOW_S).map(|s| s.1).reduce(f64::max)
    }

    pub fn over_error_s(&self, now: f64) -> f64 {
        self.over_since.map_or(0.0, |since| now - since)
    }
}

/// `(when, lost, received, jitter)` as a phone reported them.
type Sample = (f64, f64, f64, Option<f64>);

/// Packet loss over the last 10 s, from the running counts each phone reports.
#[derive(Default)]
pub struct LossTracker {
    history: HashMap<i64, VecDeque<Sample>>,
}

impl LossTracker {
    pub fn add(&mut self, device_id: i64, stats: &Value, now: f64) {
        let Some(lost) = stats["packets_lost"].as_f64() else { return };
        let received = stats["packets_received"].as_f64();
        let q = self.history.entry(device_id).or_default();
        if q.back().is_some_and(|last| lost < last.1 || received.is_some_and(|r| r < last.2)) {
            q.clear(); // the phone rejoined its rooms: counts start again
        }
        q.push_back((now, lost, received.unwrap_or(0.0), stats["jitter_ms"].as_f64()));
        while q.len() > 2 && now - q[1].0 >= LOSS_WINDOW_S {
            q.pop_front();
        }
    }

    /// `(loss %, mean jitter ms)` over the window; `None` where there is not enough to say.
    pub fn view(&self, device_id: i64, now: f64) -> (Option<f64>, Option<f64>) {
        let q: Vec<&Sample> = self.history.get(&device_id).into_iter().flatten().filter(|s| now - s.0 <= LOSS_WINDOW_S + EVERY_S).collect();
        let jitter: Vec<f64> = q.iter().filter_map(|s| s.3).collect();
        let jitter = (!jitter.is_empty()).then(|| jitter.iter().sum::<f64>() / jitter.len() as f64);
        let (Some(first), Some(last)) = (q.first(), q.last()) else { return (None, jitter) };
        if q.len() < 2 {
            return (None, jitter);
        }
        let (lost, received) = (last.1 - first.1, last.2 - first.2);
        let total = lost + received;
        ((total > 0.0).then(|| (100.0 * lost / total * 100.0).round() / 100.0), jitter)
    }

    pub fn forget(&mut self, keep: &[i64]) {
        self.history.retain(|k, _| keep.contains(k));
    }
}

fn rss_mb() -> Option<f64> {
    memory_stats::memory_stats().map(|m| m.physical_mem as f64 / 1_048_576.0)
}

fn open_files() -> Option<usize> {
    ["/proc/self/fd", "/dev/fd"].iter().find_map(|d| std::fs::read_dir(d).ok().map(Iterator::count))
}

/// What a pass reads about the database and this process.
#[derive(Default)]
struct Probe {
    /// No write time when the database cannot be written.
    write_ms: Option<f64>,
    wal_mb: Option<f64>,
    backup_age_h: Option<f64>,
    new_install: bool,
    rss_mb: Option<f64>,
    open_files: Option<usize>,
}

/// What the checks read from the disk, run off the async workers so a stalled volume holds up only this:
/// `(WAL MB, the newest backup's time, memory, open files)`.
fn probe_files(db: Option<String>) -> (Option<f64>, Option<String>, Option<f64>, Option<usize>) {
    let wal = db.filter(|f| !f.is_empty()).map(|f| std::fs::metadata(format!("{f}-wal")).map_or(0.0, |m| m.len() as f64 / 1_048_576.0));
    let backups = std::env::var("RELAY_DB_BACKUPS").ok().filter(|v| !v.trim().is_empty()).map_or_else(|| relay_core::paths::state_dir().join("backups"), Into::into);
    // Newest by name: `relay-<YYYYmmdd-HHMMSS>.db[.enc]`.
    let newest = std::fs::read_dir(backups)
        .ok()
        .and_then(|d| d.filter_map(|e| e.ok()?.file_name().into_string().ok()).filter_map(|n| backup_time(&n)).max());
    (wal, newest, rss_mb(), open_files())
}

async fn probe(pool: &SqlitePool) -> Probe {
    let file: Option<String> = sqlx::query_scalar("select file from pragma_database_list where name = 'main'").fetch_optional(pool).await.ok().flatten();
    let (wal_mb, newest, rss_mb, open_files) = tokio::task::spawn_blocking(move || probe_files(file)).await.unwrap_or_default();
    let backup_age_h = match newest {
        Some(at) => sqlx::query_scalar::<_, f64>("select (unixepoch('now') - unixepoch(?)) / 3600.0").bind(at).fetch_one(pool).await.ok(),
        None => None,
    };
    let new_install = sqlx::query_scalar::<_, bool>("select applied_at > strftime('%Y-%m-%dT%H:%M:%SZ', 'now', '-1 day') from schema_migrations where namespace = 'intercom' and version = '0001_intercom'")
        .fetch_optional(pool)
        .await
        .ok()
        .flatten()
        .unwrap_or(false);
    let started = Instant::now();
    let written = sqlx::query(sqlx::AssertSqlSafe(format!("insert into intercom_watchdog (id, at) values (1, {}) on conflict (id) do update set at = excluded.at", store::NOW)))
        .execute(pool)
        .await;
    Probe { write_ms: written.ok().map(|_| started.elapsed().as_secs_f64() * 1000.0), wal_mb, backup_age_h, new_install, rss_mb, open_files }
}

/// `2026-12-03 10:11:12` from `relay-20261203-101112.db.enc`.
pub fn backup_time(name: &str) -> Option<String> {
    let rest = name.strip_prefix("relay-")?;
    let (stamp, ext) = rest.split_at_checked(15)?;
    if !(ext == ".db" || ext == ".db.enc") || !stamp.is_ascii() {
        return None;
    }
    let digits = |r: std::ops::Range<usize>| stamp.get(r).filter(|s| s.bytes().all(|b| b.is_ascii_digit()));
    (stamp.as_bytes()[8] == b'-').then_some(())?;
    Some(format!("{}-{}-{} {}:{}:{}", digits(0..4)?, digits(4..6)?, digits(6..8)?, digits(9..11)?, digits(11..13)?, digits(13..15)?))
}

// ------------------------------------------------------------------------------------------------------------------ the watchdog
#[derive(Default)]
struct Inner {
    cards: Vec<Card>,
    lag: LagMeter,
    loss: LossTracker,
    /// device -> (loss %, jitter ms)
    phones: HashMap<i64, (Option<f64>, Option<f64>)>,
    warned: HashMap<i64, f64>,
}

pub struct Watchdog {
    pool: SqlitePool,
    host: relay_core::Host,
    start: Instant,
    inner: Mutex<Inner>,
}

impl Watchdog {
    pub fn new(host: relay_core::Host, pool: SqlitePool) -> Arc<Self> {
        Arc::new(Self { pool, host, start: Instant::now(), inner: Mutex::default() })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn now(&self) -> f64 {
        self.start.elapsed().as_secs_f64()
    }

    pub fn thresholds(&self) -> Value {
        crate::settings::clean_thresholds(&self.host.settings(crate::KEY).unwrap_or(Value::Null)["thresholds"])
    }

    /// Sample the runtime's lag until aborted.
    pub async fn measure_lag(self: Arc<Self>) {
        loop {
            let started = Instant::now();
            tokio::time::sleep(Duration::from_secs_f64(LAG_TICK_S)).await;
            let lag = (started.elapsed().as_secs_f64() - LAG_TICK_S).max(0.0) * 1000.0;
            let error = threshold(&self.thresholds(), "lag_error_ms");
            let now = self.now();
            self.lock().lag.add(now, lag, error);
        }
    }

    /// One pass over every check. Returns whether any card changed state.
    pub async fn tick(&self, server: &Supervisor, presence: &Presence, arbiter: &Arbiter, bridge: Option<&BridgeState>) -> bool {
        let t = self.thresholds();
        let counts = if server.state() == State::Running { room_counts(self.host.net(), presence).await } else { None };
        let disk = probe(&self.pool).await;
        let conns = presence.connected();
        let now = self.now();
        let mut warnings = Vec::new();
        let changed = {
            let mut i = self.lock();
            let mut cards = vec![
                eval_livekit(server.state(), &server.detail(), server.fails(), counts),
                eval_app(&t, i.lag.lag_ms(now), i.lag.over_error_s(now), disk.rss_mb, disk.open_files),
                eval_db(&t, disk.write_ms, disk.wal_mb, disk.backup_age_h, disk.new_install),
            ];
            if let Some(b) = bridge {
                cards.push(eval_bridge(&t, &b.state, &b.detail, b.down_s, b.reachable));
            }
            i.loss.forget(&conns.iter().map(|c| c.device_id).collect::<Vec<_>>());
            i.phones.clear();
            let (mut phones, mut rtts) = (Vec::new(), Vec::new());
            for c in &conns {
                let stats = c.stats();
                i.loss.add(c.device_id, &stats, now);
                let (loss, jitter) = i.loss.view(c.device_id, now);
                i.phones.insert(c.device_id, (loss, jitter));
                let level = phone_level(&t, loss, jitter);
                if level.is_some() {
                    phones.push((c.name.clone(), loss, jitter));
                }
                // At most one `audio_warning` row per phone per five minutes.
                if let Some(level) = level.filter(|l| *l >= Level::Warn) {
                    if i.warned.get(&c.device_id).is_none_or(|at| now - at >= AUDIO_WARN_EVERY_S) {
                        i.warned.insert(c.device_id, now);
                        warnings.push((c.user_id, c.device_id, json!({"level": level.name(), "loss_pct": loss, "jitter_ms": jitter.map(tenth)})));
                    }
                }
                if !c.remote() {
                    rtts.extend(stats["rtt_ms"].as_f64());
                }
            }
            cards.push(eval_audio(&t, &phones));
            cards.push(eval_latency(&t, &rtts));
            cards.push(eval_grant(&t, &arbiter.grant_times(arbiter.now() - GRANT_WINDOW_S)));
            let states = |c: &[Card]| c.iter().map(|c| (c.id, c.state)).collect::<Vec<_>>();
            let changed = states(&i.cards) != states(&cards);
            i.cards = cards;
            changed
        };
        for (user, device, detail) in warnings {
            if store::record(&self.pool, "audio_warning", user, device, None, &detail).await.is_err() {
                tracing::warn!("intercom: could not log audio_warning");
            }
        }
        changed
    }

    pub fn cards(&self) -> Vec<Card> {
        self.lock().cards.clone()
    }

    pub fn state(&self) -> Level {
        self.lock().cards.iter().map(|c| c.state).max().unwrap_or_default()
    }

    /// `(loss %, jitter ms)` of a connected phone, as of the last pass.
    pub fn phone(&self, device_id: i64) -> (Option<f64>, Option<f64>) {
        self.lock().phones.get(&device_id).copied().unwrap_or_default()
    }

    pub fn view(&self) -> Value {
        let defaults: serde_json::Map<String, Value> = crate::settings::clean_thresholds(&Value::Null).as_object().cloned().unwrap_or_default();
        let labels: serde_json::Map<String, Value> = LABELS.iter().map(|(k, v)| ((*k).to_owned(), json!(v))).collect();
        json!({"state": self.state().name(), "cards": self.cards().iter().map(Card::view).collect::<Vec<_>>(),
               "thresholds": self.thresholds(), "defaults": defaults, "labels": labels,
               "log_days": crate::settings::log_days(&self.host.settings(crate::KEY).unwrap_or(Value::Null))})
    }
}

/// `(rooms, people in them)` as LiveKit counts them.
async fn room_counts(net: &relay_core::Net, presence: &Presence) -> Option<(u64, u64)> {
    let rooms = presence.rooms();
    let keys = rooms.keys().ok()?;
    let got = crate::livekit::call(net, rooms.port(), &keys, "ListRooms", &json!({})).await.ok()?;
    let rooms = got["rooms"].as_array().cloned().unwrap_or_default();
    let people = rooms.iter().filter_map(|r| r["num_participants"].as_u64().or_else(|| r["numParticipants"].as_u64())).sum();
    Some((rooms.len() as u64, people))
}
