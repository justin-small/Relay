//! YouTube live status (`service.py`, #252): whether the church's channel is live, since when, and how many are watching, in the shared stream status.
//!
//! Every check costs quota from one daily allowance (10,000 units) that every Relay install shares through Relay's Google app, so it asks rarely: every
//! `live_s` seconds while YouTube or another stream Relay follows (OBS, say) is on air, and every `idle_s` seconds otherwise. A check is one
//! `liveBroadcasts.list` (1 unit), plus one `videos.list` (1 unit) while something is live, for the viewer count.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use relay_core::caps::{StreamEntry, StreamsCap, STREAMS};
use relay_core::Host;
use serde_json::{json, Value};
use tokio::sync::Notify;

use crate::account::{Account, Fail};
use crate::expected::Watch;
use crate::http::Http;
use crate::settings::{clean_settings, public};
use crate::{now, KEY};

pub const SOURCE: &str = "youtube";
pub const UNREACHABLE: &str = "Relay could not reach YouTube or got no answer. It will try again.";
pub const QUOTA_OUT: &str = "YouTube's daily allowance for Relay is used up. Live status comes back after midnight Pacific time.";
pub const SLOW: &str = "YouTube asked Relay to slow down. Relay will try again in a few minutes.";
/// After a short rate limit (not the daily allowance), ask again this much later.
pub const RATE_WAIT: f64 = 300.0;
/// Google's reasons for "the day's allowance is spent", and for "not so fast".
pub const DAILY: [&str; 2] = ["quotaExceeded", "dailyLimitExceeded"];
pub const RATE: [&str; 2] = ["rateLimitExceeded", "userRateLimitExceeded"];

/// How long the live-status half waits, turned down by a test.
#[derive(Clone, Copy, Debug)]
pub struct Waits {
    /// How often a wait looks around (another stream on air, an answer gone old).
    pub step_s: f64,
    /// The first wait after a failed check.
    pub retry_s: f64,
    /// How many checks an answer may be old before Relay says it no longer knows.
    pub stale_checks: f64,
}

impl Default for Waits {
    fn default() -> Self {
        Self { step_s: 5.0, retry_s: 60.0, stale_checks: 3.0 }
    }
}
/// What installs connected before #411 granted.
pub const READ_SCOPE: &str = "https://www.googleapis.com/auth/youtube.readonly";
/// Scheduling broadcasts (#411) needs a scope that may write. relay-cloud allows `youtube.force-ssl`; Google's device sign-in (a church's own "TVs and
/// Limited Input devices" app) allows only `youtube` and `youtube.readonly`.
pub const CLOUD_SCOPE: &str = "https://www.googleapis.com/auth/youtube.force-ssl";
pub const DEVICE_SCOPE: &str = "https://www.googleapis.com/auth/youtube";
pub const WRITE_SCOPES: [&str; 2] = [CLOUD_SCOPE, DEVICE_SCOPE];

/// One of the channel's active broadcasts, as the page and the planner read it.
#[derive(Clone, Debug, PartialEq)]
pub struct Broadcast {
    pub id: String,
    pub title: String,
    pub state: String,
    pub live: bool,
    pub started: Option<f64>,
    pub viewers: Option<i64>,
    pub privacy: String,
}

impl Broadcast {
    pub fn to_json(&self) -> Value {
        json!({"id": self.id, "title": self.title, "state": self.state, "live": self.live, "started": self.started, "viewers": self.viewers,
               "privacy": self.privacy, "watch": watch(&self.id), "studio": format!("https://studio.youtube.com/video/{}/livestreaming", self.id)})
    }
}

pub fn watch(id: &str) -> String {
    format!("https://www.youtube.com/watch?v={id}")
}

/// An ISO time from YouTube as epoch seconds, or `None`.
pub fn when(v: &Value) -> Option<f64> {
    let t = v.as_str().filter(|t| !t.is_empty())?;
    let ts: jiff::Timestamp = t.parse().ok()?;
    Some(ts.as_nanosecond() as f64 / 1e9)
}

/// YouTube's daily quota resets at midnight Pacific time; a little after it, to be safe.
pub fn quota_reset(at: f64) -> f64 {
    let pacific = at - 8.0 * 3600.0; // PST; during PDT this waits one hour longer, which is harmless
    let midnight = ((pacific / 86400.0).floor() + 1.0) * 86400.0 + 300.0;
    midnight + 8.0 * 3600.0
}

/// The `reason` of each error in a Google error reply.
pub fn reasons(d: &Value) -> Vec<String> {
    d["error"]["errors"].as_array().into_iter().flatten().filter_map(|e| e["reason"].as_str().map(str::to_owned)).collect()
}

pub fn has_any(found: &[String], want: &[&str]) -> bool {
    found.iter().any(|r| want.contains(&r.as_str()))
}

#[derive(Default)]
struct State {
    broadcasts: Vec<Broadcast>,
    problem: String,
    checked_at: f64,
    quota_until: f64,
    /// The wait is a short rate limit, not the daily allowance.
    rate: bool,
    /// Checks in a row that got no usable answer.
    failures: u32,
    /// The published entry already says "not known".
    said_stale: bool,
}

pub struct Service {
    host: Host,
    pub account: Arc<Account>,
    pub(crate) http: Http,
    /// Where the YouTube Data API is.
    pub(crate) api: String,
    state: Mutex<State>,
    wake: Notify,
    task: Mutex<Option<tokio::task::JoinHandle<()>>>,
    waits: Waits,
    /// The stream the operator expects (`expected.rs`).
    expect: Mutex<Watch>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Service {
    pub fn new(host: Host, account: Arc<Account>, http: Http, api: String, waits: Waits) -> Arc<Self> {
        Arc::new(Self { host, account, http, api, state: Mutex::new(State::default()), wake: Notify::new(), task: Mutex::new(None), waits, expect: Mutex::default() })
    }

    pub(crate) fn expect(&self) -> std::sync::MutexGuard<'_, Watch> {
        lock(&self.expect)
    }

    pub fn settings(&self) -> Value {
        clean_settings(&self.host.settings(KEY).unwrap_or_else(|| json!({})))
    }

    // ---------------------------------------------------------------- lifecycle
    pub fn start(self: &Arc<Self>) {
        let mut task = lock(&self.task);
        if task.as_ref().is_some_and(|t| !t.is_finished()) {
            return;
        }
        let me = Arc::clone(self);
        *task = Some(tokio::spawn(async move { me.run().await }));
    }

    pub async fn stop(&self) {
        let task = lock(&self.task).take();
        if let Some(t) = task {
            t.abort();
            let _ = t.await;
        }
        self.account.close().await;
        *self.expect() = Watch::default();
        {
            let mut s = lock(&self.state);
            s.broadcasts.clear();
            s.problem.clear();
            s.checked_at = 0.0;
            s.failures = 0;
        }
        self.clear_status();
    }

    pub fn running(&self) -> bool {
        lock(&self.task).as_ref().is_some_and(|t| !t.is_finished())
    }

    /// Check soon (connected, settings changed).
    pub fn poke(&self) {
        self.wake.notify_one();
    }

    async fn run(self: Arc<Self>) {
        loop {
            self.check().await;
            let since = Instant::now();
            let mut others = self.others_on_air();
            // Sleeping in short steps costs no quota, and another stream going on air is noticed (#1063).
            loop {
                let left = self.next_wait(now()) - since.elapsed().as_secs_f64();
                if left <= 0.0 {
                    break;
                }
                tokio::select! {
                    () = tokio::time::sleep(Duration::from_secs_f64(left.min(self.waits.step_s))) => {}
                    () = self.wake.notified() => break,
                }
                let on = self.others_on_air();
                if on && !others {
                    // Not at once after a check, so a stream that flaps does not spend the allowance.
                    if since.elapsed().as_secs_f64() >= self.waits.step_s * 6.0 && self.quota_until() <= now() {
                        break;
                    }
                } else {
                    others = on;
                }
                if self.stale(now()) && !lock(&self.state).said_stale {
                    self.publish();
                }
            }
        }
    }

    fn others_on_air(&self) -> bool {
        self.host.using::<StreamsCap>(STREAMS).is_some_and(|b| b.0.others_on_air(SOURCE))
    }

    pub fn live(&self) -> bool {
        lock(&self.state).broadcasts.iter().any(|b| b.live)
    }

    /// The broadcasts that are live now.
    pub fn broadcasts(&self) -> Vec<Broadcast> {
        lock(&self.state).broadcasts.clone()
    }

    pub fn quota_until(&self) -> f64 {
        lock(&self.state).quota_until
    }

    pub fn set_quota_until(&self, t: f64) {
        let mut s = lock(&self.state);
        s.quota_until = t;
        s.rate = false;
    }

    /// YouTube said "not so fast": wait a few minutes.
    pub fn slow_down(&self, at: f64) {
        let mut s = lock(&self.state);
        s.quota_until = at + RATE_WAIT;
        s.rate = true;
    }

    /// The Google app or the account changed: what the last one was told to wait does not hold.
    pub fn clear_wait(&self) {
        let mut s = lock(&self.state);
        s.quota_until = 0.0;
        s.rate = false;
        s.failures = 0;
        s.problem.clear();
    }

    /// Why Relay is not asking YouTube now, or `None` while it may.
    pub fn waiting(&self, at: f64) -> Option<&'static str> {
        let s = lock(&self.state);
        (s.quota_until > at).then_some(if s.rate { SLOW } else { QUOTA_OUT })
    }

    fn every(&self) -> f64 {
        let s = self.settings();
        let key = if self.live() || self.others_on_air() { "live_s" } else { "idle_s" };
        s[key].as_f64().unwrap_or(60.0)
    }

    /// The last good answer is too old to say whether the channel is live.
    pub(crate) fn stale(&self, at: f64) -> bool {
        let checked = lock(&self.state).checked_at;
        checked == 0.0 || at - checked > self.waits.stale_checks * self.every()
    }

    pub fn next_wait(&self, at: f64) -> f64 {
        let quota = self.quota_until();
        if quota > at {
            return quota - at;
        }
        let every = self.every();
        let failures = lock(&self.state).failures;
        if failures == 0 {
            every
        } else {
            // Soon after one failure, then less and less often up to the usual wait.
            (self.waits.retry_s *f64::from(1u32 << (failures - 1).min(10))).min(every)
        }
    }

    // ---------------------------------------------------------------- one check
    pub async fn check(&self) {
        self.check_as(false).await;
    }

    /// Check now: the expected stream is asked for too, whatever the time.
    pub async fn check_now(&self) {
        self.check_as(true).await;
    }

    async fn check_as(&self, asked: bool) {
        let at = now();
        if !self.account.connected() {
            *self.expect() = Watch::default();
            {
                let mut s = lock(&self.state);
                s.broadcasts.clear();
                s.problem.clear();
                s.checked_at = 0.0;
                s.failures = 0;
            }
            self.clear_status();
            return;
        }
        if self.quota_until() > at {
            self.publish();
            return;
        }
        let failed = match self.read(at, asked).await {
            Ok(failed) => failed,
            Err(Fail::NeedsSignIn(_)) => {
                let mut s = lock(&self.state);
                s.broadcasts.clear();
                s.problem.clear();
                s.checked_at = 0.0;
                false
            }
            // A fixed sentence of our own: the exception's text never reaches a page (CodeQL stack-trace exposure).
            Err(Fail::Problem(_)) => {
                UNREACHABLE.clone_into(&mut lock(&self.state).problem);
                true
            }
        };
        {
            let mut s = lock(&self.state);
            s.failures = if failed { s.failures.saturating_add(1) } else { 0 };
        }
        self.publish();
    }

    /// `true`: no usable answer, so try again soon.
    async fn read(&self, at: f64, asked: bool) -> Result<bool, Fail> {
        let token = self.account.token().await?;
        let url = format!("{}/liveBroadcasts?part=id,snippet,status&broadcastStatus=active&broadcastType=all&maxResults=5", self.api);
        let (status, d) = self.account.call(&url, None, &token).await?;
        if status == 200 {
            let mut found = broadcasts_of(&d);
            if found.iter().any(|b| b.live) {
                self.viewers(&mut found, &token).await?;
            }
            {
                let mut s = lock(&self.state);
                s.broadcasts.clone_from(&found);
                s.problem.clear();
                s.checked_at = at;
            }
            self.check_expected(&found, at, asked).await;
            Ok(false)
        } else {
            Ok(self.refused(status, &d, at))
        }
    }

    async fn viewers(&self, found: &mut [Broadcast], token: &str) -> Result<(), Fail> {
        let ids: Vec<&str> = found.iter().filter(|b| b.live).map(|b| b.id.as_str()).collect();
        let url = format!("{}/videos?part=liveStreamingDetails&id={}", self.api, ids.join(","));
        let (status, d) = self.account.call(&url, None, token).await?;
        if status != 200 {
            return Ok(());
        }
        for b in found.iter_mut() {
            let Some(det) = d["items"].as_array().into_iter().flatten().find(|it| it["id"].as_str() == Some(&b.id)).map(|it| &it["liveStreamingDetails"]) else { continue };
            let count = &det["concurrentViewers"];
            if let Some(n) = count.as_i64().or_else(|| count.as_str().and_then(|s| s.trim().parse().ok())) {
                b.viewers = Some(n);
            }
            if b.started.is_none() {
                b.started = when(&det["actualStartTime"]);
            }
        }
        Ok(())
    }

    pub(crate) fn refused(&self, status: u16, d: &Value, at: f64) -> bool {
        let why = reasons(d);
        let mut s = lock(&self.state);
        if status == 401 {
            drop(s);
            self.account.refused();
            "YouTube refused Relay's sign-in. Relay will try again.".clone_into(&mut lock(&self.state).problem);
        } else if status == 403 && has_any(&why, &DAILY) {
            s.quota_until = quota_reset(at);
            s.rate = false;
            QUOTA_OUT.clone_into(&mut s.problem);
            return false;
        } else if (status == 403 || status == 429) && has_any(&why, &RATE) {
            s.quota_until = at + RATE_WAIT;
            s.rate = true;
            SLOW.clone_into(&mut s.problem);
            return false;
        } else if status == 403 && has_any(&why, &["insufficientPermissions"]) {
            "YouTube did not give Relay permission to read the channel. Press Connect again.".clone_into(&mut s.problem);
        } else if status == 403 && has_any(&why, &["liveStreamingNotEnabled", "forbidden"]) {
            s.broadcasts.clear();
            s.checked_at = at;
            "This channel cannot go live yet (live streaming is not switched on in YouTube Studio).".clone_into(&mut s.problem);
            return false;
        } else {
            tracing::warn!("youtube: liveBroadcasts answered HTTP {status} {:?}", why.iter().take(3).collect::<Vec<_>>());
            "YouTube did not answer as expected. Relay will try again.".clone_into(&mut s.problem);
        }
        true
    }

    // ---------------------------------------------------------------- what others read
    fn clear_status(&self) {
        if let Some(b) = self.host.using::<StreamsCap>(STREAMS) {
            b.0.clear(SOURCE);
        }
    }

    pub fn publish(&self) {
        let Some(board) = self.host.using::<StreamsCap>(STREAMS) else { return };
        if !self.account.connected() {
            board.0.clear(SOURCE);
            return;
        }
        let (level, _) = self.health();
        let all = self.broadcasts();
        let live: Vec<&Broadcast> = all.iter().filter(|b| b.live).collect();
        // Signed out, or nothing heard for too long: "not known", which is neither on nor off air (#1060).
        let lost = self.account.health().is_some();
        let stale = self.stale(now());
        lock(&self.state).said_stale = stale;
        let known = !lost && !stale;
        let viewers: Vec<i64> = live.iter().filter_map(|b| b.viewers).filter(|_| known).collect();
        let since = live.iter().filter_map(|b| b.started).filter(|_| known).reduce(f64::min);
        let detail = if !known {
            "Not known whether the channel is live".to_owned()
        } else if all.is_empty() {
            "No live broadcast".to_owned()
        } else {
            all.iter().map(|b| format!("{} ({})", b.title, b.state)).collect::<Vec<_>>().join("; ")
        };
        let entry = StreamEntry {
            label: "YouTube".to_owned(),
            on_air: known.then_some(!live.is_empty()),
            health: level.to_owned(),
            live_since: since,
            viewers: (!viewers.is_empty()).then(|| viewers.iter().sum()),
            detail,
        };
        let _ = board.0.publish(SOURCE, entry);
    }

    /// `(level, sentence)`: `ok`, `warn` or `idle`.
    pub fn health(&self) -> (&'static str, String) {
        if let Some(w) = self.account.health() {
            return w;
        }
        if !self.account.connected() {
            return ("idle", "Not connected. Press Connect on the YouTube page.".to_owned());
        }
        let waiting = self.waiting(now());
        let s = lock(&self.state);
        if !s.problem.is_empty() {
            return ("warn", s.problem.clone());
        }
        if let Some(why) = waiting {
            return ("warn", why.to_owned());
        }
        match s.broadcasts.iter().find(|b| b.live) {
            Some(b) => ("ok", format!("Live: {}", b.title)),
            None => ("idle", "Connected; not live.".to_owned()),
        }
    }

    pub fn snapshot(&self) -> Value {
        let (level, detail) = self.health();
        let (broadcasts, checked) = {
            let s = lock(&self.state);
            (s.broadcasts.iter().map(Broadcast::to_json).collect::<Vec<_>>(), s.checked_at)
        };
        json!({"health": {"level": level, "detail": detail}, "broadcasts": broadcasts, "live": self.live() && !self.stale(now()),
               "checked_at": if checked == 0.0 { Value::Null } else { json!(checked) }, "settings": public(&self.settings()), "account": self.account.status()})
    }
}

pub(crate) fn broadcasts_of(d: &Value) -> Vec<Broadcast> {
    let cut = |v: &Value, n: usize| v.as_str().unwrap_or("").chars().take(n).collect::<String>();
    d["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|it| {
            let id = it["id"].as_str()?;
            let (sn, st) = (&it["snippet"], &it["status"]);
            let life = cut(&st["lifeCycleStatus"], usize::MAX);
            Some(Broadcast {
                id: id.chars().take(40).collect(),
                title: cut(&sn["title"], 200),
                state: life.chars().take(20).collect(),
                live: life == "live",
                started: when(&sn["actualStartTime"]),
                viewers: None,
                privacy: cut(&st["privacyStatus"], 20),
            })
        })
        .collect()
}
