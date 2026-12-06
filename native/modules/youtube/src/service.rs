//! YouTube live status (`service.py`, #252): whether the church's channel is live, since when, and how many are watching, in the shared stream status.
//!
//! Every check costs quota from one daily allowance (10,000 units) that every Relay install shares through Relay's Google app, so it asks rarely: every
//! `live_s` seconds while YouTube or another stream Relay follows (OBS, say) is on air, and every `idle_s` seconds otherwise. A check is one
//! `liveBroadcasts.list` (1 unit), plus one `videos.list` (1 unit) while something is live, for the viewer count.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use relay_core::caps::{StreamEntry, StreamsCap, STREAMS};
use relay_core::Host;
use serde_json::{json, Value};
use tokio::sync::Notify;

use crate::account::{Account, Fail};
use crate::settings::{clean_settings, public};
use crate::{now, KEY};

pub const SOURCE: &str = "youtube";
pub const UNREACHABLE: &str = "Relay could not reach YouTube or got no answer. It will try again.";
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
}

pub struct Service {
    host: Host,
    pub account: Arc<Account>,
    state: Mutex<State>,
    wake: Notify,
    task: Mutex<Option<tokio::task::JoinHandle<()>>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Service {
    pub fn new(host: Host, account: Arc<Account>) -> Arc<Self> {
        Arc::new(Self { host, account, state: Mutex::new(State::default()), wake: Notify::new(), task: Mutex::new(None) })
    }

    pub fn settings(&self) -> Value {
        clean_settings(&self.host.settings(KEY).unwrap_or_else(|| json!({})))
    }

    fn api(&self) -> &str {
        &self.account.provider().ends.api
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
        {
            let mut s = lock(&self.state);
            s.broadcasts.clear();
            s.problem.clear();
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
            let wait = self.next_wait(now());
            tokio::select! {
                () = tokio::time::sleep(Duration::from_secs_f64(wait.max(0.0))) => {}
                () = self.wake.notified() => {}
            }
        }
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
        lock(&self.state).quota_until = t;
    }

    pub fn next_wait(&self, at: f64) -> f64 {
        let quota = self.quota_until();
        if quota > at {
            return quota - at;
        }
        let s = self.settings();
        let others = self.host.using::<StreamsCap>(STREAMS).is_some_and(|b| b.0.others_on_air(SOURCE));
        let key = if self.live() || others { "live_s" } else { "idle_s" };
        s[key].as_f64().unwrap_or(60.0)
    }

    // ---------------------------------------------------------------- one check
    pub async fn check(&self) {
        let at = now();
        if !self.account.connected() {
            {
                let mut s = lock(&self.state);
                s.broadcasts.clear();
                s.problem.clear();
            }
            self.clear_status();
            return;
        }
        if self.quota_until() > at {
            return;
        }
        match self.read(at).await {
            Ok(()) => {}
            Err(Fail::NeedsSignIn(_)) => {
                let mut s = lock(&self.state);
                s.broadcasts.clear();
                s.problem.clear();
            }
            // A fixed sentence of our own: the exception's text never reaches a page (CodeQL stack-trace exposure).
            Err(Fail::Problem(_)) => UNREACHABLE.clone_into(&mut lock(&self.state).problem),
        }
        self.publish();
    }

    async fn read(&self, at: f64) -> Result<(), Fail> {
        let token = self.account.token().await?;
        let url = format!("{}/liveBroadcasts?part=id,snippet,status&broadcastStatus=active&broadcastType=all&maxResults=5", self.api());
        let (status, d) = self.account.provider().call(&url, None, &token).await?;
        if status == 200 {
            let mut found = broadcasts_of(&d);
            if found.iter().any(|b| b.live) {
                self.viewers(&mut found, &token).await?;
            }
            let mut s = lock(&self.state);
            s.broadcasts = found;
            s.problem.clear();
            s.checked_at = at;
        } else {
            self.refused(status, &d, at);
        }
        Ok(())
    }

    async fn viewers(&self, found: &mut [Broadcast], token: &str) -> Result<(), Fail> {
        let ids: Vec<&str> = found.iter().filter(|b| b.live).map(|b| b.id.as_str()).collect();
        let url = format!("{}/videos?part=liveStreamingDetails&id={}", self.api(), ids.join(","));
        let (status, d) = self.account.provider().call(&url, None, token).await?;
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

    fn refused(&self, status: u16, d: &Value, at: f64) {
        let why = reasons(d);
        let mut s = lock(&self.state);
        if status == 401 {
            drop(s);
            self.account.refused();
            "YouTube refused Relay's sign-in. Relay will try again.".clone_into(&mut lock(&self.state).problem);
        } else if status == 403 && has_any(&why, &["quotaExceeded", "dailyLimitExceeded", "rateLimitExceeded"]) {
            s.quota_until = quota_reset(at);
            "YouTube's daily allowance for Relay is used up. Live status comes back after midnight Pacific time.".clone_into(&mut s.problem);
        } else if status == 403 && has_any(&why, &["insufficientPermissions"]) {
            "YouTube did not give Relay permission to read the channel. Press Connect again.".clone_into(&mut s.problem);
        } else if status == 403 && has_any(&why, &["liveStreamingNotEnabled", "forbidden"]) {
            s.broadcasts.clear();
            "This channel cannot go live yet (live streaming is not switched on in YouTube Studio).".clone_into(&mut s.problem);
        } else {
            tracing::warn!("youtube: liveBroadcasts answered HTTP {status} {:?}", why.iter().take(3).collect::<Vec<_>>());
            "YouTube did not answer as expected. Relay will try again.".clone_into(&mut s.problem);
        }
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
        let viewers: Vec<i64> = live.iter().filter_map(|b| b.viewers).collect();
        let since = live.iter().filter_map(|b| b.started).reduce(f64::min);
        let detail = if all.is_empty() { "No live broadcast".to_owned() } else { all.iter().map(|b| format!("{} ({})", b.title, b.state)).collect::<Vec<_>>().join("; ") };
        let entry = StreamEntry {
            label: "YouTube".to_owned(),
            on_air: Some(!live.is_empty()),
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
        let s = lock(&self.state);
        if !s.problem.is_empty() {
            return ("warn", s.problem.clone());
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
        json!({"health": {"level": level, "detail": detail}, "broadcasts": broadcasts, "live": self.live(),
               "checked_at": if checked == 0.0 { Value::Null } else { json!(checked) }, "settings": public(&self.settings()), "account": self.account.status()})
    }
}

fn broadcasts_of(d: &Value) -> Vec<Broadcast> {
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
