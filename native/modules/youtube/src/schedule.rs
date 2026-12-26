//! Scheduled YouTube live streams and their links in Planning Center Publishing (`schedule.py`, #411).
//!
//! Relay creates the church's upcoming broadcasts ahead of time, from weekly rules set here and from the plans of Planning Center service types the operator
//! picks, and binds each to a stream key so the encoder's stream lands on it. Then it writes each broadcast's watch link into the Church Center episodes the
//! operator linked: by the episode's day and time, the next broadcast, or one the operator picked. A link goes out as soon as the broadcast is scheduled, and
//! again whenever the operator presses Send.
//!
//! YouTube quota (one daily allowance every Relay shares): a check is one `liveBroadcasts.list` (1 unit); creating a broadcast is `insert` (50) plus `bind`
//! (50), once per service. Planning Center is asked only when a link changes.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use relay_core::caps::{PlanApi, PLAN_API};
use relay_core::schedules::{clean_zone, local_of_utc, localize};
use relay_core::timewin::{minutes, Date};
use relay_core::Host;
use serde_json::{json, Map, Value};
use tokio::sync::Notify;

use crate::account::Fail;
use crate::http::Body;
use crate::service::{has_any, quota_reset, reasons, watch, when, Service, CLOUD_SCOPE, DAILY, DEVICE_SCOPE, RATE, SLOW};
use crate::settings::{clean_created, clean_links, clean_schedule, is_vid, vid};
use crate::{now, KEY};

/// Between checks of upcoming broadcasts while something is set up.
pub const EVERY_S: f64 = 1800.0;
/// A broadcast this close to an episode's time of day is that episode's.
pub const SAME_SLOT_S: f64 = 2.0 * 3600.0;
/// A broadcast already scheduled this close to a service is the service's.
pub const ALREADY_S: f64 = 45.0 * 60.0;
/// Never create one that starts sooner than this.
pub const LEAD_S: f64 = 15.0 * 60.0;
/// An "upcoming" broadcast this far in the past was abandoned; ignore it.
pub const STALE_S: f64 = 86400.0;

pub const NO_PC: &str = "Planning Center is off or not connected, so Relay cannot use its plans or Publishing.";
const NO_MATCH: &str = "No upcoming YouTube broadcast matches this episode yet.";
const GONE: &str = "That link is gone. Reload the page.";

/// What the operator reads when YouTube says no: looked up by key, never an exception's text (CodeQL).
pub fn sentence(key: &str) -> &'static str {
    match key {
        "unreachable" => "Relay could not reach YouTube or got no answer. It will try again.",
        "sign_in" => "YouTube needs signing in again. Press Connect.",
        "refused" => "YouTube refused Relay's sign-in. Relay will try again.",
        "quota" => "YouTube's daily allowance for Relay is used up. Scheduling comes back after midnight Pacific time.",
        "permission" => "YouTube did not give Relay permission to schedule. Press Connect again and allow it.",
        "not_enabled" => "This channel cannot go live yet (live streaming is not switched on in YouTube Studio).",
        "no_id" => "YouTube did not say which broadcast it created.",
        "rate" => SLOW,
        "no_stream" => "The saved stream key no longer exists in YouTube. Pick another under Schedule settings.",
        "no_broadcast" => "YouTube no longer has that broadcast.",
        _ => "YouTube did not answer as expected. Relay will try again.",
    }
}

/// YouTube said no (a key of [`sentence`]), or the sign-in could not give a token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    Youtube(&'static str),
    SignIn,
    Unreachable,
}

impl Problem {
    /// `Problem("nope")` is "other": an unknown key.
    pub fn key(key: &str) -> Self {
        Self::Youtube(["unreachable", "sign_in", "refused", "quota", "permission", "not_enabled", "no_id", "rate", "no_stream", "no_broadcast"].iter().find(|k| **k == key).copied().unwrap_or("other"))
    }

    /// The operator's sentence for a failed YouTube call.
    pub fn words(&self) -> &'static str {
        match self {
            Self::Youtube(k) => sentence(k),
            Self::SignIn => sentence("sign_in"),
            Self::Unreachable => sentence("unreachable"),
        }
    }

    /// Whether asking for the next service would fail the same way; anything else is about the one broadcast.
    fn ends_run(&self) -> bool {
        !matches!(self, Self::Youtube("other" | "no_id" | "no_stream" | "no_broadcast"))
    }
}

impl From<Fail> for Problem {
    fn from(f: Fail) -> Self {
        match f {
            Fail::NeedsSignIn(_) => Self::SignIn,
            Fail::Problem(_) => Self::Unreachable,
        }
    }
}

// ---------------------------------------------------------------- when services are
/// A broadcast the planner knows of: upcoming, or live now.
#[derive(Clone, Debug, PartialEq)]
pub struct Cand {
    pub id: String,
    pub title: String,
    pub start: Option<f64>,
    pub privacy: String,
    pub bound: bool,
    pub live: bool,
}

impl Cand {
    pub fn to_json(&self) -> Value {
        json!({"id": self.id, "title": self.title, "start": self.start, "privacy": self.privacy, "watch": watch(&self.id), "bound": self.bound, "live": self.live})
    }
}

/// A service Relay should have a broadcast for.
#[derive(Clone, Debug, PartialEq)]
pub struct Svc {
    pub key: String,
    pub name: String,
    pub start: f64,
    pub title: String,
}

/// The wall-clock `(date, minute of the day)` in the zone at epoch seconds.
pub fn local(ts: f64, tz: &str) -> (Date, i64) {
    local_of_utc((ts / 60.0).floor() as i64, tz)
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}

fn f(v: &Value, k: &str) -> Option<f64> {
    v[k].as_f64()
}

/// Each rule's services from now to `days` ahead.
pub fn rule_times(rules: &[Value], at: f64, days: i64, tz: &str) -> Vec<Svc> {
    let mut out = Vec::new();
    let (today, _) = local(at, tz);
    for r in rules {
        let mins = minutes(s(r, "time"));
        for i in 0..=days {
            let day = today.plus(i);
            if Some(day.weekday()) != r["day"].as_i64() {
                continue;
            }
            let start = (localize(day, mins, tz) * 60) as f64;
            if at < start && start <= at + (days * 86400) as f64 {
                out.push(Svc { key: format!("rule:{}:{:04}-{:02}-{:02}", s(r, "id"), day.y, day.m, day.d), name: s(r, "name").to_owned(), start, title: String::new() });
            }
        }
    }
    out
}

/// When a plan's service starts: its service time, else its first time, else the plan's date.
pub fn plan_start(plan: &Value) -> Option<f64> {
    let times: Vec<&Value> = plan["times"].as_array().into_iter().flatten().filter(|t| f(t, "starts_at").is_some_and(|x| x != 0.0)).collect();
    let service: Vec<&&Value> = times.iter().filter(|t| t["type"] == "service").collect();
    match service.first().map(|t| **t).or_else(|| times.first().copied()) {
        Some(t) => f(t, "starts_at"),
        None => f(plan, "sort_date"),
    }
}

const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

/// The title of a broadcast: the template's `{name}`, `{title}`, `{date}` and `{time}` filled in, at most 100 characters (YouTube refuses more).
pub fn title_for(template: &str, svc: &Svc, tz: &str) -> String {
    let (date, minute) = local(svc.start, tz);
    let (h, m) = (minute / 60, minute % 60);
    let clock = format!("{}:{m:02} {}", if h % 12 == 0 { 12 } else { h % 12 }, if h < 12 { "AM" } else { "PM" });
    let when = format!("{} {}, {}", MONTHS[(date.m.clamp(1, 12) - 1) as usize], date.d, date.y);
    let mut out = String::new();
    let mut rest = template;
    while let Some(i) = rest.find('{') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let token = [("{name}", svc.name.as_str()), ("{title}", if svc.title.is_empty() { svc.name.as_str() } else { svc.title.as_str() }), ("{date}", when.as_str()), ("{time}", clock.as_str())]
            .into_iter()
            .find(|(t, _)| rest.starts_with(t));
        if let Some((t, v)) = token {
            out.push_str(v);
            rest = &rest[t.len()..];
        } else {
            out.push('{');
            rest = &rest[1..];
        }
    }
    out.push_str(rest);
    // YouTube refuses angle brackets, as in "Faith > Fear".
    let title = [out.as_str(), svc.name.as_str()].into_iter().map(plain_text).find(|t| !t.is_empty());
    title.unwrap_or_else(|| "Service".to_owned()).chars().take(100).collect()
}

fn plain_text(text: &str) -> String {
    text.replace(['<', '>'], "").trim().to_owned()
}

/// Whether a broadcast at `start` belongs to an episode time at `slot`. A time still ahead must be that very day; a past one (Church Center's recurring
/// episodes keep last week's time) matches the same weekday and time.
pub fn same_slot(start: f64, slot: f64, tz: &str, at: f64) -> bool {
    if slot > at - 3600.0 {
        return (start - slot).abs() <= SAME_SLOT_S;
    }
    let ((da, ma), (db, mb)) = (local(start, tz), local(slot, tz));
    if da.weekday() != db.weekday() {
        return false;
    }
    let mins = (ma - mb).abs();
    (mins.min(1440 - mins) * 60) as f64 <= SAME_SLOT_S
}

/// The broadcast a link points at, from live and upcoming ones (soonest first).
pub fn pick(link: &Value, candidates: &[Cand], tz: &str, at: f64) -> Option<Cand> {
    let video = s(link, "video");
    match s(link, "match") {
        "manual" => candidates.iter().find(|b| b.id == video).cloned().or_else(|| {
            (!video.is_empty()).then(|| Cand { id: video.to_owned(), title: String::new(), start: None, privacy: String::new(), bound: false, live: false })
        }),
        // One still "upcoming" more than an hour past its time never started: it is not the next one.
        "next" => candidates.iter().find(|b| b.live || b.start.is_none_or(|st| st > at - 3600.0)).cloned(),
        _ => {
            let slot = f(link, "slot").unwrap_or(0.0);
            if slot == 0.0 {
                return None;
            }
            candidates.iter().find(|b| b.start.is_some_and(|st| st != 0.0 && same_slot(st, slot, tz, at))).cloned()
        }
    }
}

fn unbound_note(title: &str, why: &Problem) -> String {
    format!("“{title}” has no stream key yet, so it will not go live with the encoder. {} Relay will try again.", why.words())
}

// ---------------------------------------------------------------- the planner
struct State {
    upcoming: Vec<Cand>,
    /// The upcoming broadcasts when somebody last asked for them to choose the expected one, also while nothing is scheduled from here.
    choices: Vec<Cand>,
    streams: Option<Vec<Value>>,
    checked_at: f64,
    /// What went wrong at the last run, the most pressing first.
    problems: Vec<String>,
    link_errors: BTreeMap<String, String>,
    made: Vec<String>,
}

/// What is saved under `"youtube"` for the planner, cleaned.
pub struct Stored {
    pub schedule: Value,
    pub links: Vec<Value>,
    pub created: Map<String, Value>,
}

pub struct Planner {
    host: Host,
    service: Arc<Service>,
    state: Mutex<State>,
    wake: Notify,
    lock: tokio::sync::Mutex<()>,
    task: Mutex<Option<tokio::task::JoinHandle<()>>>,
    every_s: f64,
    retry_s: f64,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Planner {
    pub fn new(host: Host, service: Arc<Service>, every_s: f64, retry_s: f64) -> Arc<Self> {
        Arc::new(Self {
            host,
            service,
            state: Mutex::new(State { upcoming: Vec::new(), choices: Vec::new(), streams: None, checked_at: 0.0, problems: Vec::new(), link_errors: BTreeMap::new(), made: Vec::new() }),
            wake: Notify::new(),
            lock: tokio::sync::Mutex::new(()),
            task: Mutex::new(None),
            every_s,
            retry_s,
        })
    }

    pub fn start(self: &Arc<Self>) {
        let mut task = lock(&self.task);
        if task.as_ref().is_some_and(|t| !t.is_finished()) {
            return;
        }
        let me = Arc::clone(self);
        *task = Some(tokio::spawn(async move { me.run_loop().await }));
    }

    pub async fn stop(&self) {
        let task = lock(&self.task).take();
        if let Some(t) = task {
            t.abort();
            let _ = t.await;
        }
        let mut st = lock(&self.state);
        st.upcoming.clear();
        st.choices.clear();
        st.streams = None;
        st.problems.clear();
        st.link_errors.clear();
    }

    /// The first thing wrong with scheduling or sending links, for the module's health. An episode with no broadcast yet is not one.
    pub fn problem(&self) -> Option<String> {
        let links = self.stored().links;
        let state = lock(&self.state);
        state.problems.first().cloned().or_else(|| {
            links.iter().find_map(|x| state.link_errors.get(s(x, "id")).filter(|e| *e != NO_MATCH).map(|e| format!("The link was not sent to {}. {e}", s(x, "episode"))))
        })
    }

    pub fn poke(&self) {
        self.wake.notify_one();
    }

    async fn run_loop(self: Arc<Self>) {
        let mut failures = 0u32;
        loop {
            failures = if self.run(true, false).await { failures.saturating_add(1) } else { 0 };
            let at = now();
            let held = self.service.quota_until();
            let wait = if held > at {
                (held - at + 1.0).min(self.every_s)
            } else if failures > 0 {
                // Soon after a failed check, then less and less often.
                (self.retry_s * f64::from(1u32 << (failures - 1).min(10))).min(self.every_s)
            } else {
                self.every_s
            };
            tokio::select! {
                () = tokio::time::sleep(Duration::from_secs_f64(wait)) => {}
                () = self.wake.notified() => {}
            }
        }
    }

    // ------------------------------------------------------------ settings
    pub fn stored(&self) -> Stored {
        let s = self.host.settings(KEY).unwrap_or_else(|| json!({}));
        Stored {
            schedule: clean_schedule(&s["schedule"]),
            links: clean_links(&s["links"]).as_array().cloned().unwrap_or_default(),
            created: clean_created(&s["created"]).as_object().cloned().unwrap_or_default(),
        }
    }

    pub fn zone(&self) -> String {
        clean_zone(self.host.settings("timezone").and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default().as_str()).to_owned()
    }

    /// Planning Center's plans and Publishing while it is on and connected.
    pub fn plans(&self) -> Option<Arc<PlanApi>> {
        self.host.using::<PlanApi>(PLAN_API).filter(|p| p.0.connected())
    }

    pub fn can_write(&self) -> bool {
        self.service.account.granted().iter().any(|s| s == CLOUD_SCOPE || s == DEVICE_SCOPE)
    }

    /// Change what is saved now: the calls to YouTube and Planning Center take seconds, and the page saves meanwhile.
    fn change(&self, with: impl FnOnce(&mut Value)) {
        let done = self.host.update_settings(KEY, |raw| {
            with(raw);
            Ok::<(), ()>(())
        });
        if done.is_err() {
            tracing::warn!("youtube: the schedule could not be saved");
        }
    }

    /// Add this run's broadcasts to the saved ones, and drop those long past.
    fn keep_created(&self, made: &Map<String, Value>, at: f64) {
        self.change(|raw| {
            let mut created = clean_created(&raw["created"]).as_object().cloned().unwrap_or_default();
            created.extend(made.iter().map(|(k, v)| (k.clone(), v.clone())));
            created.retain(|_, v| f(v, "at").is_some_and(|x| x > at - 2.0 * 86400.0));
            raw["created"] = Value::Object(created);
        });
    }

    // ------------------------------------------------------------ YouTube calls
    /// One YouTube Data API call; the answer's JSON, or the [`Problem`] with a fixed sentence.
    pub async fn api(&self, method: &str, path: &str, body: Option<Value>) -> Result<Value, Problem> {
        let token = self.service.account.token().await?;
        let headers = vec![("User-Agent".to_owned(), "Relay".to_owned()), ("Authorization".to_owned(), format!("Bearer {token}"))];
        let url = format!("{}/{path}", self.service.api);
        let (status, raw) = self
            .service
            .http
            .request(method, &url, &headers, body.map_or(Body::None, Body::Json))
            .await
            .map_err(|_| Problem::Youtube("unreachable"))?;
        let d: Value = serde_json::from_slice(&raw).ok().filter(Value::is_object).unwrap_or_else(|| json!({}));
        if status == 200 || status == 204 {
            return Ok(d);
        }
        let why = reasons(&d);
        if status == 401 {
            self.service.account.refused();
            return Err(Problem::Youtube("refused"));
        }
        if status == 403 && has_any(&why, &DAILY) {
            self.service.set_quota_until(quota_reset(now()));
            return Err(Problem::Youtube("quota"));
        }
        if (status == 403 || status == 429) && has_any(&why, &RATE) {
            self.service.slow_down(now());
            return Err(Problem::Youtube("rate"));
        }
        if has_any(&why, &["liveStreamNotFound"]) {
            return Err(Problem::Youtube("no_stream"));
        }
        if has_any(&why, &["liveBroadcastNotFound"]) {
            return Err(Problem::Youtube("no_broadcast"));
        }
        if status == 403 && has_any(&why, &["insufficientPermissions", "forbidden"]) {
            return Err(Problem::Youtube("permission"));
        }
        if status == 403 && has_any(&why, &["liveStreamingNotEnabled"]) {
            return Err(Problem::Youtube("not_enabled"));
        }
        tracing::warn!("youtube: {method} {} answered HTTP {status} {:?}", path.split('?').next().unwrap_or(""), why.iter().take(3).collect::<Vec<_>>());
        Err(Problem::Youtube("other"))
    }

    pub async fn list_upcoming(&self) -> Result<Vec<Cand>, Problem> {
        let d = self.api("GET", "liveBroadcasts?part=id,snippet,status,contentDetails&broadcastStatus=upcoming&broadcastType=all&maxResults=50", None).await?;
        let at = now();
        let cut = |v: &Value, n: usize| v.as_str().unwrap_or("").chars().take(n).collect::<String>();
        let mut out: Vec<Cand> = d["items"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|it| {
                let id = it["id"].as_str().filter(|i| is_vid(i))?;
                let (sn, st, cd) = (&it["snippet"], &it["status"], &it["contentDetails"]);
                let start = when(&sn["scheduledStartTime"]);
                if start.is_some_and(|s| s < at - STALE_S) {
                    return None;
                }
                let bound = match &cd["boundStreamId"] {
                    Value::Null => false,
                    Value::String(b) => !b.is_empty(),
                    Value::Bool(b) => *b,
                    _ => true,
                };
                Some(Cand { id: id.to_owned(), title: cut(&sn["title"], 200), start, privacy: cut(&st["privacyStatus"], 20), bound, live: false })
            })
            .collect();
        out.sort_by(|a, b| a.start.unwrap_or(f64::INFINITY).total_cmp(&b.start.unwrap_or(f64::INFINITY)));
        Ok(out)
    }

    /// The channel's stream keys, to bind new broadcasts to (1 unit of quota). Never the `cdn` part: it holds the stream key itself, which Relay has no use for.
    pub async fn list_streams(&self) -> Result<Vec<Value>, Problem> {
        let d = self.api("GET", "liveStreams?part=id,snippet,status&mine=true&maxResults=50", None).await?;
        let out: Vec<Value> = d["items"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|it| {
                let id = it["id"].as_str()?;
                Some(json!({"id": id.chars().take(80).collect::<String>(), "title": it["snippet"]["title"].as_str().unwrap_or("").chars().take(120).collect::<String>(),
                            "status": it["status"]["streamStatus"].as_str().unwrap_or("").chars().take(20).collect::<String>()}))
            })
            .collect();
        lock(&self.state).streams = Some(out.clone());
        Ok(out)
    }

    /// A new broadcast, and why it could not be bound to the stream key when it could not.
    async fn create(&self, svc: &Svc, sched: &Value, tz: &str) -> Result<(Cand, Option<Problem>), Problem> {
        let start = relay_core::timewin::iso(svc.start as i64);
        let stream = s(sched, "stream_id");
        let keyed = !stream.is_empty();
        let title = title_for(s(sched, "title"), svc, tz);
        let body = json!({"snippet": {"title": title, "scheduledStartTime": start, "description": plain_text(s(sched, "description"))},
                          "status": {"privacyStatus": s(sched, "privacy"), "selfDeclaredMadeForKids": false},
                          // With a stream key bound, the broadcast goes live when the encoder starts and ends when it stops.
                          "contentDetails": {"enableAutoStart": keyed, "enableAutoStop": keyed}});
        let d = self.api("POST", "liveBroadcasts?part=id,snippet,status,contentDetails", Some(body)).await?;
        let id = vid(&d["id"]);
        if id.is_empty() {
            return Err(Problem::Youtube("no_id"));
        }
        let failed = if keyed { self.bind(&id, stream).await.err() } else { None };
        if failed.is_some() {
            tracing::warn!("youtube: created {id} but could not bind it to the stream key");
        }
        Ok((Cand { id, title, start: Some(svc.start), privacy: s(sched, "privacy").to_owned(), bound: keyed && failed.is_none(), live: false }, failed))
    }

    async fn bind(&self, id: &str, stream: &str) -> Result<(), Problem> {
        self.api("POST", &format!("liveBroadcasts/bind?id={id}&streamId={stream}&part=id"), None).await.map(drop)
    }

    /// Try again to bind each broadcast Relay made that has no stream key yet. `Err`: the run cannot go on.
    async fn rebind(&self, created: &mut Map<String, Value>, sched: &Value, at: f64, notes: &mut Vec<String>) -> Result<(), Problem> {
        let stream = s(sched, "stream_id");
        let unbound: Vec<(String, String, f64)> =
            created.iter().filter(|(_, v)| v["unbound"] == json!(true)).map(|(k, v)| (k.clone(), s(v, "id").to_owned(), f(v, "at").unwrap_or(0.0))).collect();
        for (key, id, start) in unbound {
            let listed = lock(&self.state).upcoming.iter().find(|b| b.id == id).cloned();
            // Nothing to bind to, long over, or bound in Studio meanwhile: nothing left to do.
            let done = if stream.is_empty() || start < at - 3600.0 || listed.as_ref().is_some_and(|b| b.bound) {
                Ok(())
            } else {
                self.bind(&id, stream).await
            };
            match done {
                Ok(()) | Err(Problem::Youtube("no_broadcast")) => {
                    if let Some(entry) = created.get_mut(&key).and_then(Value::as_object_mut) {
                        entry.remove("unbound");
                    }
                    if let Some(b) = lock(&self.state).upcoming.iter_mut().find(|b| b.id == id) {
                        b.bound = !stream.is_empty();
                    }
                }
                Err(e) if e.ends_run() => return Err(e),
                Err(e) => notes.push(unbound_note(&listed.map_or_default(|b| b.title), &e)),
            }
        }
        Ok(())
    }

    /// The service of a broadcast has another time now: move one Relay made, keeping what was edited in Studio. One Relay only took is left alone.
    async fn moved(&self, svc: &Svc, entry: &mut Value, sched: &Value, at: f64, tz: &str, notes: &mut Vec<String>) -> Result<(), Problem> {
        let (id, was, made) = (s(entry, "id").to_owned(), f(entry, "at").unwrap_or(svc.start), entry["made"] == json!(true));
        let listed = lock(&self.state).upcoming.iter().find(|b| b.id == id).cloned();
        let Some(listed) = listed else {
            entry["at"] = json!(svc.start);
            return Ok(());
        };
        if !made {
            entry["at"] = json!(svc.start);
            if listed.start.is_some_and(|x| (x - svc.start).abs() > ALREADY_S) {
                notes.push(format!("“{}” is not at the time of {} any more. It was not made by Relay: change its time in YouTube Studio.", listed.title, svc.name));
            }
            return Ok(());
        }
        if (was - svc.start).abs() < 60.0 || svc.start <= at + 60.0 {
            return Ok(());
        }
        match self.reschedule(&id, svc, was, sched, tz).await {
            Ok(title) => {
                entry["at"] = json!(svc.start);
                if let Some(b) = lock(&self.state).upcoming.iter_mut().find(|b| b.id == id) {
                    (b.start, b.title) = (Some(svc.start), title);
                }
                tracing::info!("youtube: moved {id} with its service");
            }
            Err(e) if e.ends_run() => return Err(e),
            Err(e) => notes.push(format!("Relay could not move “{}” to its new time. {}", listed.title, e.words())),
        }
        Ok(())
    }

    /// `liveBroadcasts.update` replaces the whole snippet, so it is read first. The title follows only while it is still the one Relay gave it.
    async fn reschedule(&self, id: &str, svc: &Svc, was: f64, sched: &Value, tz: &str) -> Result<String, Problem> {
        let d = self.api("GET", &format!("liveBroadcasts?part=snippet&id={id}"), None).await?;
        let sn = &d["items"][0]["snippet"];
        if !sn.is_object() {
            return Err(Problem::Youtube("no_broadcast"));
        }
        let before = title_for(s(sched, "title"), &Svc { start: was, ..svc.clone() }, tz);
        let title = if s(sn, "title") == before { title_for(s(sched, "title"), svc, tz) } else { s(sn, "title").to_owned() };
        let mut snippet = json!({"title": title, "description": s(sn, "description"), "scheduledStartTime": relay_core::timewin::iso(svc.start as i64)});
        if let Some(end) = when(&sn["scheduledEndTime"]) {
            snippet["scheduledEndTime"] = json!(relay_core::timewin::iso((end + svc.start - was) as i64));
        }
        self.api("PUT", "liveBroadcasts?part=snippet", Some(json!({"id": id, "snippet": snippet}))).await?;
        Ok(title)
    }

    // ------------------------------------------------------------ one run
    /// The services wanted: the rules', then the plans' of the followed service types. A Planning Center that cannot answer is an `Err` (its sentence).
    async fn services(&self, sched: &Value, at: f64, tz: &str) -> Result<Vec<Svc>, String> {
        let days = sched["days_ahead"].as_i64().unwrap_or(7);
        let rules: Vec<Value> = sched["rules"].as_array().cloned().unwrap_or_default();
        let mut out = rule_times(&rules, at, days, tz);
        let types: Vec<String> = sched["plan_types"].as_array().into_iter().flatten().filter_map(|t| t.as_str().map(str::to_owned)).collect();
        if !types.is_empty() {
            let Some(pc) = self.plans() else { return Err(NO_PC.to_owned()) };
            let names: BTreeMap<String, String> =
                pc.0.service_types().await?.as_array().into_iter().flatten().map(|t| (s(t, "id").to_owned(), s(t, "name").to_owned())).collect();
            for st in types {
                let plans = pc.0.plans_from(st.clone(), at as i64).await?;
                for plan in plans.as_array().into_iter().flatten() {
                    let Some(start) = plan_start(plan).filter(|st| *st != 0.0) else { continue };
                    if at < start && start <= at + (days * 86400) as f64 {
                        let title = if s(plan, "title").is_empty() { s(plan, "series_title") } else { s(plan, "title") };
                        out.push(Svc { key: format!("plan:{}", s(plan, "id")), name: names.get(&st).cloned().unwrap_or_else(|| "Service".to_owned()), title: title.to_owned(), start });
                    }
                }
            }
        }
        out.sort_by(|a, b| a.start.total_cmp(&b.start));
        Ok(out)
    }

    /// One check. In the background only while a schedule or a link is set up (quota); `asked` (Check now) lists the upcoming broadcasts regardless.
    /// `true`: the upcoming broadcasts could not be read, so try again soon.
    pub async fn run(&self, push: bool, asked: bool) -> bool {
        let _held = self.lock.lock().await;
        self.run_once(push, asked).await
    }

    async fn run_once(&self, push: bool, asked: bool) -> bool {
        let at = now();
        let st = self.stored();
        if !self.service.account.connected() || (!asked && st.schedule["on"] != json!(true) && st.links.is_empty()) {
            let mut state = lock(&self.state);
            state.upcoming.clear();
            state.problems.clear();
            state.link_errors.clear();
            return false;
        }
        if let Some(why) = self.service.waiting(at) {
            lock(&self.state).problems = vec![why.to_owned()];
            return false;
        }
        let upcoming = match self.list_upcoming().await {
            Ok(u) => u,
            Err(e) => {
                lock(&self.state).problems = vec![e.words().to_owned()];
                return !matches!(e, Problem::SignIn);
            }
        };
        {
            let mut state = lock(&self.state);
            state.upcoming = upcoming;
            state.checked_at = at;
            state.made.clear();
        }
        let mut notes = Vec::new();
        if let Err(e) = self.schedule(&st, at, &mut notes).await {
            notes.insert(0, e.words().to_owned());
        }
        lock(&self.state).problems = notes;
        // Links cost no YouTube quota: they go out even when a broadcast could not be made.
        if push {
            self.push_all().await;
        }
        false
    }

    async fn schedule(&self, st: &Stored, at: f64, notes: &mut Vec<String>) -> Result<(), Problem> {
        let (sched, tz) = (&st.schedule, self.zone());
        let mut created: Map<String, Value> = st.created.iter().filter(|(_, v)| f(v, "at").is_some_and(|x| x > at - 2.0 * 86400.0)).map(|(k, v)| (k.clone(), v.clone())).collect();
        let done = if self.can_write() {
            match self.rebind(&mut created, sched, at, notes).await {
                Ok(()) if sched["on"] == json!(true) => self.fill(sched, at, &tz, &mut created, notes).await,
                other => other,
            }
        } else {
            if sched["on"] == json!(true) {
                notes.push("Press Connect again and allow Relay to schedule live streams.".to_owned());
            }
            Ok(())
        };
        if created != st.created {
            self.keep_created(&created, at);
        }
        done
    }

    /// Give each wanted service its broadcast. One that YouTube refuses does not stop the next.
    async fn fill(&self, sched: &Value, at: f64, tz: &str, created: &mut Map<String, Value>, notes: &mut Vec<String>) -> Result<(), Problem> {
        let mut pc_note = None;
        let wanted = match self.services(sched, at, tz).await {
            Ok(w) => w,
            Err(e) => {
                pc_note = Some(if e == NO_PC {
                    e
                } else {
                    tracing::warn!("youtube: reading Planning Center plans failed: {e}");
                    "Relay could not read Planning Center's plans; it scheduled from its own rules.".to_owned()
                });
                let rules: Vec<Value> = sched["rules"].as_array().cloned().unwrap_or_default();
                rule_times(&rules, at, sched["days_ahead"].as_i64().unwrap_or(7), tz)
            }
        };
        let plans_read = pc_note.is_none();
        notes.extend(pc_note);
        for svc in &wanted {
            if let Some(entry) = created.get_mut(&svc.key) {
                let before = entry.clone();
                self.moved(svc, entry, sched, at, tz, notes).await?;
                if *entry != before {
                    self.keep_created(created, at);
                }
                continue;
            }
            if svc.start < at + LEAD_S {
                continue;
            }
            let taken: Vec<String> = created.values().map(|v| s(v, "id").to_owned()).collect();
            let have = lock(&self.state).upcoming.iter().find(|b| b.start.is_some_and(|x| x != 0.0 && (x - svc.start).abs() <= ALREADY_S) && !taken.contains(&b.id)).cloned();
            if let Some(h) = have {
                created.insert(svc.key.clone(), json!({"id": h.id, "at": svc.start, "made": false}));
                self.keep_created(created, at);
                continue;
            }
            let (made, unbound) = match self.create(svc, sched, tz).await {
                Ok(m) => m,
                Err(e) if e.ends_run() => return Err(e),
                Err(e) => {
                    let (day, _) = local(svc.start, tz);
                    notes.insert(0, format!("Relay could not schedule {} on {} {}. {}", svc.name, MONTHS[(day.m.clamp(1, 12) - 1) as usize], day.d, e.words()));
                    continue;
                }
            };
            let mut entry = json!({"id": made.id, "at": svc.start, "made": true});
            if unbound.is_some() {
                entry["unbound"] = json!(true);
            }
            created.insert(svc.key.clone(), entry);
            self.keep_created(created, at);
            {
                let mut state = lock(&self.state);
                state.upcoming.push(made.clone());
                state.upcoming.sort_by(|a, b| a.start.unwrap_or(f64::INFINITY).total_cmp(&b.start.unwrap_or(f64::INFINITY)));
                state.made.push(made.title.clone());
            }
            tracing::info!("youtube: scheduled {} for {}", made.id, svc.key);
            if let Some(e) = unbound {
                notes.push(unbound_note(&made.title, &e));
                if e.ends_run() {
                    return Err(e);
                }
            }
        }
        // A broadcast whose service is gone (cancelled, or moved out of reach) stays on the channel: say so.
        // Only within the days looked at, so asking for fewer days ahead reports nothing.
        let horizon = at + (sched["days_ahead"].as_i64().unwrap_or(7) * 86400) as f64;
        let upcoming = lock(&self.state).upcoming.clone();
        for (key, v) in created.iter() {
            let gone = v["made"] == json!(true) && f(v, "at").is_some_and(|x| x > at && x <= horizon) && !wanted.iter().any(|w| w.key == *key) && (plans_read || !key.starts_with("plan:"));
            if let Some(b) = upcoming.iter().find(|b| gone && b.id == s(v, "id")) {
                notes.push(format!("“{}” is still scheduled on YouTube, but its service was cancelled or moved. Delete it in YouTube Studio if it is not needed.", b.title));
            }
        }
        Ok(())
    }

    /// The broadcasts a link may point at: those live now (and about to be), then the upcoming ones.
    pub fn candidates(&self) -> Vec<Cand> {
        let live: Vec<Cand> = self
            .service
            .broadcasts()
            .into_iter()
            .filter(|b| b.live || matches!(b.state.as_str(), "testing" | "liveStarting"))
            .map(|b| Cand { id: b.id, title: b.title, start: b.started, privacy: b.privacy, bound: true, live: true })
            .collect();
        let ids: Vec<String> = live.iter().map(|b| b.id.clone()).collect();
        let upcoming = lock(&self.state).upcoming.clone();
        live.into_iter().chain(upcoming.into_iter().filter(|b| !ids.contains(&b.id))).collect()
    }

    /// Read the upcoming broadcasts to choose the expected one from (1 unit). Nothing is scheduled and no link is sent.
    pub async fn read_choices(&self) -> Result<(), Problem> {
        let found = self.list_upcoming().await?;
        lock(&self.state).choices = found;
        Ok(())
    }

    /// The broadcasts the operator may choose as the expected one.
    pub fn choices(&self) -> Vec<Cand> {
        let mut out = self.candidates();
        let past = now() - STALE_S;
        let more: Vec<Cand> = lock(&self.state).choices.iter().filter(|b| b.start.is_none_or(|s| s >= past) && !out.iter().any(|x| x.id == b.id)).cloned().collect();
        out.extend(more);
        out
    }

    pub async fn push_all(&self) {
        for link in self.stored().links {
            if link["auto"] != json!(false) {
                self.push(s(&link, "id"), false).await;
            }
        }
    }

    /// Write the link's broadcast into its episode. Not forced, only when it changed since the last push.
    pub async fn push(&self, link_id: &str, force: bool) -> Value {
        let links = self.stored().links;
        let Some(link) = links.iter().find(|x| s(x, "id") == link_id).cloned() else { return json!({"ok": false, "error": GONE}) };
        let fail = |msg: &str| {
            lock(&self.state).link_errors.insert(link_id.to_owned(), msg.to_owned());
            json!({"ok": false, "error": msg})
        };
        let Some(b) = pick(&link, &self.candidates(), &self.zone(), now()) else { return fail(NO_MATCH) };
        if !force && b.id == s(&link, "pushed") {
            lock(&self.state).link_errors.remove(link_id);
            return json!({"ok": true, "video": b.id, "unchanged": true});
        }
        let Some(pc) = self.plans() else { return fail(NO_PC) };
        if let Err(msg) = pc.0.set_episode_video(s(&link, "episode_id").to_owned(), watch(&b.id)).await {
            return fail(&msg);
        }
        lock(&self.state).link_errors.remove(link_id);
        self.change(|raw| {
            let mut links = clean_links(&raw["links"]);
            // A link pointed elsewhere while this was being sent has not been sent.
            for x in links.as_array_mut().into_iter().flatten() {
                if s(x, "id") == link_id && ["episode_id", "match", "video"].iter().all(|k| x[*k] == link[*k]) {
                    x["pushed"] = json!(b.id);
                    x["pushed_at"] = json!(now());
                }
            }
            raw["links"] = links;
        });
        tracing::info!("youtube: sent {} to Planning Center episode {}", b.id, s(&link, "episode_id"));
        json!({"ok": true, "video": b.id, "title": b.title})
    }

    pub fn snapshot(&self) -> Value {
        let (st, tz, at) = (self.stored(), self.zone(), now());
        let cands = self.candidates();
        let links: Vec<Value> = st
            .links
            .iter()
            .map(|x| {
                let target = pick(x, &cands, &tz, at).map(|b| json!({"id": b.id, "title": b.title, "start": b.start, "watch": watch(&b.id)}));
                let mut out = x.clone();
                out["target"] = target.unwrap_or(Value::Null);
                out["error"] = json!(lock(&self.state).link_errors.get(s(x, "id")).cloned().unwrap_or_default());
                out
            })
            .collect();
        let made: Vec<&str> = st.created.values().filter(|v| v["made"] == json!(true)).map(|v| s(v, "id")).collect();
        let state = lock(&self.state);
        json!({"schedule": st.schedule, "links": links, "can_write": self.can_write(), "pc": self.plans().is_some(), "zone": tz, "problem": state.problems.join(" "),
               "checked_at": if state.checked_at == 0.0 { Value::Null } else { json!(state.checked_at) },
               "upcoming": state.upcoming.iter().map(|b| { let mut j = b.to_json(); j["relay"] = json!(made.contains(&b.id.as_str())); j }).collect::<Vec<_>>(),
               "streams": state.streams, "made": state.made})
    }
}
