//! The one small client every call to Planning Center goes through (`planningcenter.py`'s `Client`).
//!
//! Relay signs in to one church's account with a Personal Access Token (an application ID and a secret). Every call runs as the person who
//! made the token and only within their permissions. The secret is used for the Authorization header and nowhere else: it is not logged, not
//! put in an error's text, and the settings routes withhold it from the browser.
//!
//! Rate limits are read from the response (`X-PCO-API-Request-Rate-*`), never hard-coded. A 429 is waited out for the `Retry-After` it names
//! and retried; if it keeps coming the caller gets [`Kind::Rate`]. Every connection goes out through the `planning_center` traffic class's
//! network port (`Host::net()`), as Python's `netsock` calls did (#348).

use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine;
use bytes::Bytes;
use relay_core::future::BoxFuture;
use relay_core::http::{HeaderMap, HttpError, Method, Request};
use relay_core::Net;
use serde_json::{json, Value};
use tokio::sync::mpsc;
use url::Url;

use crate::plan::{self, attrs, data, f, find, i, id_of, included, item_time, live as live_doc, parse_time, plan_of, rel_id, rel_ids, s, text};

pub const TRAFFIC: &str = "planning_center";
pub const BASE_URL: &str = "https://api.planningcenteronline.com";
/// Sent as `X-PCO-API-Version` on every Services request.
pub const API_VERSION: &str = "2018-11-01";
/// And this one on Check-Ins requests (parent paging, #220).
pub const CHECK_INS_VERSION: &str = "2025-05-28";
pub const TIMEOUT: Duration = Duration::from_secs(15);
pub const ATTEMPTS: u32 = 3;
pub const MAX_WAIT_S: f64 = 60.0;
pub const DEFAULT_WAIT_S: f64 = 20.0;
pub const PAGE_SIZE: usize = 100;
pub const MAX_PAGES: usize = 20;
/// Lyric sheets fetched for one plan, and the largest one read (a printed sheet is well under a tenth of this).
const MAX_LYRIC_SHEETS: usize = 40;
const MAX_LYRIC_BYTES: u64 = 2 * 1024 * 1024;
pub const PLANS_PER_CHECK: usize = 25;
/// A channel's newest episodes offered for linking (#411).
pub const EPISODES: usize = 25;
/// A JSON answer larger than this is not read.
const DOC_LIMIT: usize = 32 * 1024 * 1024;

pub const LIVE_INCLUDE: &str = "current_item_time,next_item_time,controller";
pub const LIVE_ACTIONS: [&str; 3] = ["go_to_next_item", "go_to_previous_item", "toggle_control"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Auth,
    Rate,
    Network,
    Http,
}

/// A call that did not work. The text is for the log; the admin page gets [`PcError::operator_message`].
#[derive(Debug, Clone)]
pub struct PcError {
    pub kind: Kind,
    pub retry_after: Option<f64>,
    pub status: Option<u16>,
    detail: String,
}

impl PcError {
    pub fn new(kind: Kind, detail: impl Into<String>) -> Self {
        Self { kind, retry_after: None, status: None, detail: detail.into() }
    }

    pub fn with_status(mut self, status: u16) -> Self {
        self.status = Some(status);
        self
    }

    /// For the log only: it can carry Planning Center's reply.
    pub fn detail(&self) -> &str {
        &self.detail
    }

    /// A fixed sentence for the admin page, chosen by the error's kind and status.
    pub fn operator_message(&self) -> &'static str {
        match self.kind {
            Kind::Auth if self.status == Some(403) => "Planning Center accepted the token, but the person who made it does not have access to this in Services.",
            Kind::Auth => "Planning Center did not accept that application ID and secret.",
            Kind::Rate => "Planning Center is rate limiting this account. Try again in a minute.",
            Kind::Network => "Could not reach Planning Center. Check this machine's internet connection.",
            Kind::Http if self.status.is_some() => match self.status {
                Some(400) => "Planning Center refused the request (HTTP 400).",
                Some(404) => "Planning Center refused the request (HTTP 404).",
                Some(409) => "Planning Center refused the request (HTTP 409).",
                Some(422) => "Planning Center refused the request (HTTP 422).",
                Some(500) => "Planning Center refused the request (HTTP 500).",
                Some(502) => "Planning Center refused the request (HTTP 502).",
                Some(503) => "Planning Center refused the request (HTTP 503).",
                _ => "Planning Center refused the request.",
            },
            Kind::Http => "Planning Center sent something Relay could not read.",
        }
    }

    /// The HTTP status the admin page's test route answers with (`{"auth": 400, "rate": 429, "network": 502}`, else 502).
    pub fn route_status(&self) -> u16 {
        match self.kind {
            Kind::Auth => 400,
            Kind::Rate => 429,
            _ => 502,
        }
    }
}

impl std::fmt::Display for PcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.detail)
    }
}

impl std::error::Error for PcError {}

/// What Planning Center said about its limits last: a number or nothing yet.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Rate {
    pub count: Option<u64>,
    pub limit: Option<u64>,
    pub period: Option<u64>,
}

impl Rate {
    pub fn json(&self) -> Value {
        json!({"count": self.count, "limit": self.limit, "period": self.period})
    }
}

/// Everything a caller can ask of Planning Center, as one value so a test can answer from a table. The answers are JSON shaped as
/// Python's client returned them (lists of dicts), so a fake and the real client are read the same way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Op {
    ServiceTypes,
    TimeZone,
    /// Plans from the first with a time after this epoch second.
    PlansFrom { st: String, after: i64 },
    Plan { st: String, plan: String },
    Live { st: String, plan: String },
    Me,
    LiveAction { st: String, plan: String, action: &'static str },
    Items { st: String, plan: String },
    /// The plan's songs with lyrics and CCLI details, for another module to make song files from (#631).
    Songs { st: String, plan: String },
    PlanAttachments { st: String, plan: String },
    ItemAttachments { st: String, plan: String, item: String },
    TeamMembers { st: String, plan: String },
    NeededPositions { st: String, plan: String },
    Teams { st: String },
    /// The service type's plan note categories, and one plan's notes (#815).
    NoteCategories { st: String },
    PlanNotes { st: String, plan: String },
    /// One arrangement's chart and lyrics, its files, and the address of one file (#814). `base` is the attachment list the file is in,
    /// built by the caller from ids.
    Arrangement { song: String, arrangement: String },
    ArrangementAttachments { song: String, arrangement: String },
    OpenAttachment { base: String, id: String },
    /// Publishing (#411): the Church Center channels, a channel's episodes, and a video link on an episode's times.
    Channels,
    Episodes { channel: String },
    SetEpisodeVideo { episode: String, url: String },
    /// A read under `/check-ins/` for another module (parent paging, #681): the path and its query, answered as Planning Center sent it.
    CheckinsGet { path: String, params: Vec<(String, String)> },
}

/// A downloaded file arriving in chunks; the last item is an error when the file is too large or the connection dropped.
pub type Download = mpsc::Receiver<Result<Bytes, PcError>>;

/// What the follower, the LIVE buttons and the signage sync need of Planning Center. The real one is [`Client`].
pub trait Services: Send + Sync + 'static {
    fn call(&self, op: Op) -> BoxFuture<'_, Result<Value, PcError>>;
    /// The last rate-limit reading.
    fn rate(&self) -> Rate;
    /// The bytes of an attachment, never more than `limit`.
    fn download<'a>(&'a self, url: &'a str, limit: u64) -> BoxFuture<'a, Result<Download, PcError>>;
}

/// `Relay/<version> (church caption relay)`: requests without a User-Agent can get 403.
pub fn user_agent() -> String {
    let version: String = std::env::var("RELAY_VERSION").unwrap_or_default().chars().filter(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '+' | '-')).collect();
    format!("Relay/{} (church caption relay)", if version.is_empty() { "dev" } else { &version })
}

fn leading_number(raw: &str) -> Option<u64> {
    let digits: String = raw.trim_start().chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

fn retry_after(headers: &[(String, String)], period: Option<u64>) -> f64 {
    let raw = header(headers, "Retry-After").unwrap_or("").trim();
    let wait = raw.parse::<f64>().ok().filter(|w| w.is_finite()).unwrap_or(period.map_or(DEFAULT_WAIT_S, |p| p as f64));
    wait.clamp(0.0, MAX_WAIT_S)
}

fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
}

/// A Planning Center id goes into a path: digits only, so nothing the browser sends can change the address.
pub fn pid(raw: &str) -> Result<&str, PcError> {
    if plan::is_id(raw) { Ok(raw) } else { Err(PcError::new(Kind::Http, "That is not a Planning Center id.")) }
}

/// How a wait is made. Real time by default; a test hands one that records the wait and returns at once.
pub type Sleeper = Arc<dyn Fn(f64) -> BoxFuture<'static, ()> + Send + Sync>;

fn real_sleep() -> Sleeper {
    Arc::new(|secs| Box::pin(tokio::time::sleep(Duration::from_secs_f64(secs))))
}

fn header_list(headers: &HeaderMap) -> Vec<(String, String)> {
    headers.iter().map(|(k, v)| (k.as_str().to_owned(), String::from_utf8_lossy(v.as_bytes()).into_owned())).collect()
}

fn net_err(e: &HttpError) -> PcError {
    PcError::new(Kind::Network, format!("Could not reach Planning Center: {e}"))
}

fn prepare(method: &str, url: &Url, headers: Vec<(String, String)>, body: Option<Vec<u8>>) -> Result<Request, PcError> {
    let method = Method::from_bytes(method.as_bytes()).map_err(|_| net_err(&HttpError::Invalid))?;
    let read = method == Method::GET;
    let mut request = Request::new(method, url.as_str(), TIMEOUT, DOC_LIMIT).map_err(|e| net_err(&e))?.body(body.unwrap_or_default());
    for (name, value) in headers {
        request = request.header(name, value);
    }
    Ok(if read { request.replayable() } else { request })
}

pub struct Client {
    app_id: String,
    secret: String,
    base: String,
    net: Net,
    rate: Mutex<Rate>,
    sleep: Sleeper,
}

/// Planning Center, or in a debug build relay-mock's stand-in on this computer (docs/mock-server.md). A release build has no other
/// answer, and not even a debug build sends the credentials off this computer.
fn default_base() -> String {
    #[cfg(debug_assertions)]
    if let Some(base) = std::env::var("RELAY_FAKE_PLANNING_CENTER").ok().filter(|b| b.starts_with("http://127.0.0.1:")) {
        return base;
    }
    BASE_URL.to_owned()
}

impl Client {
    pub fn new(net: Net, app_id: &str, secret: &str) -> Self {
        Self { app_id: app_id.to_owned(), secret: secret.to_owned(), base: default_base(), net, rate: Mutex::new(Rate::default()), sleep: real_sleep() }
    }

    /// Talk to `base` (no trailing slash needed) instead of Planning Center: a test's server.
    pub fn with_base(mut self, base: &str) -> Self {
        base.trim_end_matches('/').clone_into(&mut self.base);
        self
    }

    pub fn with_sleeper(mut self, sleep: Sleeper) -> Self {
        self.sleep = sleep;
        self
    }

    /// The saved token, or `None` while the integration is off.
    pub fn from_settings(net: &Net, settings: &Value) -> Option<Self> {
        let (id, secret) = (s(settings, "app_id"), s(settings, "secret"));
        (!id.is_empty() && !secret.is_empty()).then(|| Self::new(net.clone(), &id, &secret))
    }

    pub fn rate(&self) -> Rate {
        self.rate.lock().map_or_default(|r| *r)
    }

    fn set_rate(&self, update: impl FnOnce(&mut Rate)) {
        if let Ok(mut r) = self.rate.lock() {
            update(&mut r);
        }
    }

    fn headers(&self, path: &str) -> Vec<(String, String)> {
        let token = base64::engine::general_purpose::STANDARD.encode(format!("{}:{}", self.app_id, self.secret));
        vec![
            ("Authorization".into(), format!("Basic {token}")),
            ("X-PCO-API-Version".into(), if path.starts_with("/check-ins/") { CHECK_INS_VERSION } else { API_VERSION }.into()),
            ("User-Agent".into(), user_agent()),
            ("Accept".into(), "application/json".into()),
        ]
    }

    fn note_rate(&self, headers: &[(String, String)]) {
        let read = |name: &str| header(headers, &format!("X-PCO-API-Request-Rate-{name}")).and_then(leading_number);
        let (count, limit, period) = (read("Count"), read("Limit"), read("Period"));
        self.set_rate(|r| {
            r.count = count.or(r.count);
            r.limit = limit.or(r.limit);
            r.period = period.or(r.period);
        });
    }

    /// The text with the secret taken out, for a log line.
    fn clean(&self, text: &str) -> String {
        if self.secret.is_empty() { text.to_owned() } else { text.replace(&self.secret, "…") }
    }

    async fn request(&self, method: &str, path: &str, params: &[(&str, String)]) -> Result<Value, PcError> {
        self.request_with(method, path, params, None).await
    }

    async fn request_with(&self, method: &str, path: &str, params: &[(&str, String)], json_body: Option<&Value>) -> Result<Value, PcError> {
        let mut url = Url::parse(&format!("{}{path}", self.base)).map_err(|_| PcError::new(Kind::Http, "That is not a Planning Center address."))?;
        if !params.is_empty() {
            url.query_pairs_mut().extend_pairs(params.iter().map(|(k, v)| (*k, v.as_str())));
        }
        for attempt in 1..=ATTEMPTS {
            // Already at the ceiling for this window: wait for it to roll over rather than spend a request on a certain 429.
            let r = self.rate();
            if let (Some(count), Some(limit)) = (r.count, r.limit) {
                if count >= limit {
                    (self.sleep)(r.period.map_or(DEFAULT_WAIT_S, |p| p as f64).clamp(0.0, MAX_WAIT_S)).await;
                    self.set_rate(|r| r.count = None);
                }
            }
            let body = match json_body {
                Some(b) => Some(serde_json::to_vec(b).unwrap_or_default()),
                None => (method == "POST").then(Vec::new),
            };
            let mut headers = self.headers(path);
            if json_body.is_some() {
                headers.push(("Content-Type".into(), "application/json".into()));
            }
            let reply = self.net.fetch(TRAFFIC, prepare(method, &url, headers, body)?).await.map_err(|e| match e {
                HttpError::TooLarge => PcError::new(Kind::Http, "Planning Center sent more than Relay reads."),
                e => net_err(&e),
            })?;
            let headers = header_list(&reply.headers);
            self.note_rate(&headers);
            let status = reply.status;
            if status == 429 {
                let wait = retry_after(&headers, self.rate().period);
                if attempt < ATTEMPTS {
                    tracing::info!("Planning Center is rate limiting; waiting {wait:.0} s");
                    (self.sleep)(wait).await;
                    self.set_rate(|r| r.count = None);
                    continue;
                }
                let mut e = PcError::new(Kind::Rate, format!("Planning Center is rate limiting this account. Try again in {wait:.0} seconds."));
                e.retry_after = Some(wait);
                return Err(e);
            }
            let bytes = reply.body;
            return match status {
                200..=299 => serde_json::from_slice(&bytes).map_err(|_| PcError::new(Kind::Http, "Planning Center sent something that was not JSON.")),
                401 => Err(PcError::new(Kind::Auth, "Planning Center did not accept that application ID and secret.").with_status(401)),
                403 => Err(PcError::new(Kind::Auth, "Planning Center accepted the token, but the person who made it does not have access to this in Services.").with_status(403)),
                code => {
                    let reply: String = String::from_utf8_lossy(&bytes).chars().take(200).collect();
                    Err(PcError::new(Kind::Http, format!("Planning Center answered HTTP {code}: {}", self.clean(&reply))).with_status(code))
                }
            };
        }
        Err(PcError::new(Kind::Rate, "Planning Center is rate limiting this account."))
    }

    pub async fn get(&self, path: &str, params: &[(&str, String)]) -> Result<Value, PcError> {
        self.request("GET", path, params).await
    }

    /// An action with no body (the LIVE buttons). A 429 is retried, since Planning Center did not carry it out; a dropped connection is not,
    /// since it may have.
    pub async fn post(&self, path: &str, params: &[(&str, String)]) -> Result<Value, PcError> {
        self.request("POST", path, params).await
    }

    /// Change a record (a Publishing episode time's video link, #411). A 429 is retried: Planning Center did not make the change.
    pub async fn patch(&self, path: &str, body: &Value) -> Result<Value, PcError> {
        self.request_with("PATCH", path, &[], Some(body)).await
    }

    // -- calls ----------------------------------------------------------------------------------------------------------------------
    // -- Publishing (#411): the Church Center channels, their episodes, and each episode time's video link -----------------------------
    /// Publishing channels that are not archived, in Planning Center's order.
    pub async fn channels(&self) -> Result<Value, PcError> {
        let doc = self.get("/publishing/v2/channels", &[("per_page", PAGE_SIZE.to_string())]).await?;
        let out: Vec<Value> = data(&doc)
            .iter()
            .filter(|row| !truthy(&attrs(Some(row))["archived"]))
            .map(|row| {
                let a = attrs(Some(row));
                json!({"id": id_of(row), "name": text(&a["name"]).chars().take(120).collect::<String>(), "watch_live": truthy(&a["enable_watch_live"]),
                       "url": text(&a["church_center_url"]).chars().take(300).collect::<String>()})
            })
            .collect();
        Ok(Value::Array(out))
    }

    /// A channel's latest episodes (newest live date first), each with its times and their video links.
    pub async fn episodes(&self, channel_id: &str) -> Result<Value, PcError> {
        let cid = pid(channel_id)?;
        let doc = self
            .get(&format!("/publishing/v2/channels/{cid}/episodes"), &[("per_page", EPISODES.to_string()), ("order", "-published_live_at".into()), ("include", "episode_times".into())])
            .await?;
        let inc = included(&doc);
        let mut out = Vec::new();
        for row in data(&doc) {
            let a = attrs(Some(row));
            let ids = rel_ids(row, "episode_times");
            let times: Vec<Value> = if ids.is_empty() {
                data(&self.get(&format!("/publishing/v2/episodes/{}/episode_times", pid(&id_of(row))?), &[]).await?).to_vec()
            } else {
                ids.iter().filter_map(|i| find(&inc, "EpisodeTime", Some(i)).cloned()).collect()
            };
            out.push(json!({"id": id_of(row), "title": text(&a["title"]).chars().take(200).collect::<String>(), "live_at": parse_time(&a["published_live_at"]),
                            "url": text(&a["church_center_url"]).chars().take(300).collect::<String>(),
                            "times": times.iter().map(episode_time).collect::<Vec<_>>()}));
        }
        Ok(Value::Array(out))
    }

    /// The times of one episode.
    pub async fn episode_times(&self, episode_id: &str) -> Result<Vec<Value>, PcError> {
        let doc = self.get(&format!("/publishing/v2/episodes/{}/episode_times", pid(episode_id)?), &[]).await?;
        Ok(data(&doc).iter().map(episode_time).collect())
    }

    /// Put `video_url` on every time of the episode that does not have it already; Planning Center makes the embed itself. The episode's times as they
    /// are now.
    pub async fn set_episode_video(&self, episode_id: &str, video_url: &str) -> Result<Value, PcError> {
        let episode = pid(episode_id)?;
        let mut out = Vec::new();
        for t in self.episode_times(episode).await? {
            let mut t = t;
            if s(&t, "video_url") != video_url {
                let tid = s(&t, "id");
                let body = json!({"data": {"type": "EpisodeTime", "id": tid, "attributes": {"video_url": video_url}}});
                let doc = self.patch(&format!("/publishing/v2/episodes/{episode}/episode_times/{}", pid(&tid)?), &body).await?;
                t = if let Some(d) = doc.get("data").filter(|d| d.is_object() && !d.as_object().is_some_and(serde_json::Map::is_empty)) { episode_time(d) } else {
                    t["video_url"] = json!(video_url);
                    t
                };
            }
            out.push(t);
        }
        Ok(Value::Array(out))
    }

    /// Every service type on the account as `{"id", "name"}`, by name. Archived and deleted ones are left out: there is nothing live to follow in them.
    pub async fn service_types(&self) -> Result<Value, PcError> {
        let mut out: Vec<Value> = Vec::new();
        let mut offset = 0usize;
        for _ in 0..MAX_PAGES {
            let page = self.get("/services/v2/service_types", &[("per_page", PAGE_SIZE.to_string()), ("offset", offset.to_string())]).await?;
            let rows = data(&page);
            for row in rows {
                let a = attrs(Some(row));
                let name = text(&a["name"]).trim().to_owned();
                if truthy(&a["archived_at"]) || truthy(&a["deleted_at"]) {
                    continue;
                }
                if row.get("id").is_some_and(|v| !v.is_null()) {
                    out.push(json!({"id": id_of(row), "name": if name.is_empty() { format!("Service type {}", id_of(row)) } else { name }}));
                }
            }
            // A short page is the last one. per_page tops out at 100.
            if rows.len() < PAGE_SIZE {
                break;
            }
            offset += PAGE_SIZE;
        }
        out.sort_by_key(|t| s(t, "name").to_lowercase());
        Ok(Value::Array(out))
    }

    /// The organisation's time zone as Planning Center names it (`""` if absent).
    pub async fn time_zone(&self) -> Result<Value, PcError> {
        let doc = self.get("/services/v2", &[]).await?;
        Ok(json!(text(&attrs(doc.get("data"))["time_zone"]).trim()))
    }

    /// The service type's next plans in date order, each with its times, starting from the first plan with a time after `after`.
    pub async fn plans_from(&self, st: &str, after: i64) -> Result<Value, PcError> {
        let st = pid(st)?;
        let base = format!("/services/v2/service_types/{st}/plans");
        let stamp = jiff::Timestamp::from_second(after).map_or_else(|_| "1970-01-01T00:00:00Z".to_owned(), |t| t.strftime("%Y-%m-%dT%H:%M:%SZ").to_string());
        let doc = self
            .get(&base, &[("filter", "after".into()), ("after", stamp), ("order", "sort_date".into()), ("include", "plan_times".into()), ("per_page", PLANS_PER_CHECK.to_string())])
            .await?;
        let inc = included(&doc);
        let rows = data(&doc);
        // The docs do not list plan_times among a Plan's relationships. If the include comes back unlinked, ask each plan near the day for its own.
        let linked = rows.iter().any(|r| r.get("relationships").and_then(|x| x.get("plan_times")).is_some());
        let mut out = Vec::new();
        for row in rows {
            let times: Vec<Value> = if linked {
                rel_ids(row, "plan_times").iter().filter_map(|i| find(&inc, "PlanTime", Some(i)).cloned()).collect()
            } else {
                let sort = parse_time(&attrs(Some(row))["sort_date"]);
                let near = sort.is_some_and(|t| (t - after as f64).abs() < 3.0 * 86400.0);
                if near { data(&self.get(&format!("{base}/{}/plan_times", id_of(row)), &[("per_page", PAGE_SIZE.to_string())]).await?).to_vec() } else { Vec::new() }
            };
            out.push(plan_of(row, &times.iter().collect::<Vec<_>>()));
        }
        Ok(Value::Array(out))
    }

    /// One plan with its times: for the service's `live_starts_at` once it is running.
    pub async fn plan(&self, st: &str, plan_id: &str) -> Result<Value, PcError> {
        let (st, plan_id) = (pid(st)?, pid(plan_id)?);
        let doc = self.get(&format!("/services/v2/service_types/{st}/plans/{plan_id}"), &[("include", "plan_times".into())]).await?;
        let times: Vec<&Value> = doc.get("included").and_then(Value::as_array).into_iter().flatten().filter(|r| r["type"] == "PlanTime").collect();
        Ok(plan_of(doc.get("data").filter(|d| d.is_object()).unwrap_or(&json!({})), &times))
    }

    /// The plan's LIVE state. Nobody controlling, or LIVE never opened for the plan, is an ordinary answer (controller `null`), not an error.
    pub async fn live(&self, st: &str, plan_id: &str) -> Result<Value, PcError> {
        let (st, plan_id) = (pid(st)?, pid(plan_id)?);
        match self.get(&format!("/services/v2/service_types/{st}/plans/{plan_id}/live"), &[("include", LIVE_INCLUDE.into())]).await {
            Ok(doc) => Ok(live_doc(&doc)),
            Err(e) if e.status == Some(404) => Ok(json!({"id": null, "controller": null, "current": null, "next": null})),
            Err(e) => Err(e),
        }
    }

    /// The Planning Center person id of whoever made the token: LIVE's controller is compared with it, because `toggle_control` releases
    /// control when that person already has it.
    pub async fn me(&self) -> Result<Value, PcError> {
        let doc = self.get("/services/v2/me", &[]).await?;
        Ok(json!(doc.get("data").filter(|d| !d.is_null()).map_or_default(id_of)))
    }

    /// Press a LIVE button as the token's owner: `go_to_next_item`, `go_to_previous_item` or `toggle_control`. The path has no LIVE id.
    /// Planning Center answers 201 with the new LIVE state. Next and Previous answer 403 unless the token's owner has control.
    pub async fn live_action(&self, st: &str, plan_id: &str, action: &str) -> Result<Value, PcError> {
        if !LIVE_ACTIONS.contains(&action) {
            return Err(PcError::new(Kind::Http, "That is not a LIVE action."));
        }
        let (st, plan_id) = (pid(st)?, pid(plan_id)?);
        Ok(live_doc(&self.post(&format!("/services/v2/service_types/{st}/plans/{plan_id}/live/{action}"), &[("include", LIVE_INCLUDE.into())]).await?))
    }

    /// The plan's items in order, with key, arrangement, notes and per-service times.
    pub async fn items(&self, st: &str, plan_id: &str) -> Result<Value, PcError> {
        let (st, plan_id) = (pid(st)?, pid(plan_id)?);
        let mut out: Vec<Value> = Vec::new();
        let mut offset = 0usize;
        for _ in 0..MAX_PAGES {
            let doc = self
                .get(
                    &format!("/services/v2/service_types/{st}/plans/{plan_id}/items"),
                    &[("include", "item_times,key,arrangement,item_notes".into()), ("per_page", PAGE_SIZE.to_string()), ("offset", offset.to_string())],
                )
                .await?;
            let rows = data(&doc);
            let inc = included(&doc);
            for row in rows {
                let a = attrs(Some(row));
                let iid = id_of(row);
                let arr = attrs(find(&inc, "Arrangement", rel_id(row, "arrangement").as_deref()));
                let key = attrs(find(&inc, "Key", rel_id(row, "key").as_deref()));
                let mine = |kind: &str| -> Vec<&Value> { inc.iter().filter(|((k, _), r)| k == kind && rel_id(r, "item").as_deref() == Some(iid.as_str())).map(|(_, r)| *r).collect() };
                let key_name = [text(&a["key_name"]), text(&key["name"])].into_iter().find(|t| !t.is_empty()).unwrap_or_default();
                let seq_src = [&a["custom_arrangement_sequence"], &arr["sequence"]].into_iter().find(|v| v.as_array().is_some_and(|x| !x.is_empty())).cloned().unwrap_or(json!([]));
                out.push(json!({
                    "id": iid,
                    "song_id": rel_id(row, "song").unwrap_or_default(),
                    "arrangement_id": rel_id(row, "arrangement").unwrap_or_default(),
                    "title": text(&a["title"]),
                    "type": or_text(text(&a["item_type"]), "item"),
                    "length": i(&a, "length"),
                    "position": or_text(text(&a["service_position"]), "during"),
                    "sequence": i(&a, "sequence"),
                    "key": key_name,
                    "arrangement": text(&arr["name"]),
                    "arrangement_sequence": seq_src.as_array().map_or_default(|x| x.iter().map(|v| json!(text(v))).collect::<Vec<_>>()),
                    "notes": mine("ItemNote").iter().map(|n| { let na = attrs(Some(n)); json!({"category": text(&na["category_name"]), "content": text(&na["content"])}) }).collect::<Vec<_>>(),
                    "times": mine("ItemTime").iter().map(|t| item_time(Some(t))).collect::<Vec<_>>(),
                }));
            }
            if rows.len() < PAGE_SIZE {
                break;
            }
            offset += PAGE_SIZE;
        }
        out.sort_by_key(|x| i(x, "sequence"));
        Ok(Value::Array(out))
    }

    /// The plan's song items in order with what a lyric file needs: the arrangement's lyrics and sequence, the key, and the song's CCLI details.
    pub async fn songs(&self, st: &str, plan_id: &str) -> Result<Value, PcError> {
        let (st, plan_id) = (pid(st)?, pid(plan_id)?);
        let mut out: Vec<(i64, Value)> = Vec::new();
        let mut offset = 0usize;
        for _ in 0..MAX_PAGES {
            let doc = self
                .get(
                    &format!("/services/v2/service_types/{st}/plans/{plan_id}/items"),
                    &[("include", "song,arrangement,key".into()), ("per_page", PAGE_SIZE.to_string()), ("offset", offset.to_string())],
                )
                .await?;
            let rows = data(&doc);
            let inc = included(&doc);
            for row in rows {
                let a = attrs(Some(row));
                if text(&a["item_type"]) != "song" {
                    continue;
                }
                let arr = attrs(find(&inc, "Arrangement", rel_id(row, "arrangement").as_deref()));
                let song = attrs(find(&inc, "Song", rel_id(row, "song").as_deref()));
                let key = attrs(find(&inc, "Key", rel_id(row, "key").as_deref()));
                let sequence = [&a["custom_arrangement_sequence"], &arr["sequence"]].into_iter().find_map(|v| v.as_array().filter(|x| !x.is_empty()));
                let key_name = [text(&a["key_name"]), text(&key["name"])].into_iter().find(|t| !t.is_empty()).unwrap_or_default();
                let sequence: Vec<Value> = sequence.into_iter().flatten().map(|v| json!(text(v))).collect();
                out.push((
                    i(&a, "sequence"),
                    json!({
                        "song_id": rel_id(row, "song").unwrap_or_default(),
                        "arrangement_id": rel_id(row, "arrangement").unwrap_or_default(),
                        "id": id_of(row),
                        "title": text(&a["title"]),
                        "key": key_name,
                        "arrangement": text(&arr["name"]),
                        "sequence": sequence,
                        "lyrics": text(&arr["lyrics"]),
                        "author": text(&song["author"]),
                        "copyright": text(&song["copyright"]),
                        "ccli_number": song["ccli_number"].as_i64().unwrap_or(0),
                    }),
                ));
            }
            if rows.len() < PAGE_SIZE {
                break;
            }
            offset += PAGE_SIZE;
        }
        out.sort_by_key(|x| x.0);
        let mut out: Vec<Value> = out.into_iter().map(|x| x.1).collect();
        for song in out.iter_mut().take(MAX_LYRIC_SHEETS) {
            // Planning Center renders its lyric sheet among the arrangement's files; one a person uploaded may be on the plan item instead.
            let mut paths = Vec::new();
            if let (Ok(s), Ok(a)) = (pid(&text(&song["song_id"])), pid(&text(&song["arrangement_id"]))) {
                paths.push(format!("/services/v2/songs/{s}/arrangements/{a}/attachments"));
            }
            if let Ok(item) = pid(&text(&song["id"])) {
                paths.push(format!("/services/v2/service_types/{st}/plans/{plan_id}/items/{item}/attachments"));
            }
            // Without a sheet the arrangement's typed lyrics are used, so a failure here is not one of the whole list.
            for path in paths {
                if let Some(pdf) = self.lyric_sheet(&path).await {
                    song["pdf"] = json!(base64::engine::general_purpose::STANDARD.encode(pdf));
                    break;
                }
            }
        }
        Ok(Value::Array(out))
    }

    /// The bytes of the lyric sheet in one attachment list: Planning Center's own render (`AttachmentChart::Lyric`), else a PDF with "lyric"
    /// in its name. A chord chart is neither.
    async fn lyric_sheet(&self, path: &str) -> Option<Vec<u8>> {
        let rows = self.attachments(path).await.ok()?;
        let rows = rows.as_array()?;
        let rendered = rows.iter().find(|r| r["pco_type"] == "AttachmentChart::Lyric");
        let pdfs = || rows.iter().filter(|r| text(&r["content_type"]) == "application/pdf" || text(&r["filename"]).to_lowercase().ends_with(".pdf"));
        let named = |r: &Value, word: &str| format!("{} {}", text(&r["name"]), text(&r["filename"])).to_lowercase().contains(word);
        // Many churches upload one unlabelled sheet with chords over the words; the reader drops the chord rows.
        let sheet = rendered.or_else(|| pdfs().find(|r| named(r, "lyric"))).or_else(|| pdfs().find(|r| !named(r, "chord")))?;
        // A rendered chart's id is a word and a number (`lyric_chart-123`), so it is checked for what may go into a path.
        let id = text(&sheet["id"]);
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-') {
            return None;
        }
        // `open` answers with the address to fetch; an attachment that already carries one does not need it.
        let opened = self.post(&format!("{path}/{id}/open"), &[]).await.ok();
        let url = opened.map(|d| text(&d["data"]["attributes"]["attachment_url"])).filter(|u| !u.is_empty()).unwrap_or_else(|| text(&sheet["url"]));
        let mut chunks = self.stream_file(&url, MAX_LYRIC_BYTES).await.ok()?;
        let mut bytes = Vec::new();
        while let Some(chunk) = chunks.recv().await {
            bytes.extend_from_slice(&chunk.ok()?);
        }
        Some(bytes)
    }

    async fn attachments(&self, path: &str) -> Result<Value, PcError> {
        let mut out: Vec<Value> = Vec::new();
        let mut offset = 0usize;
        for _ in 0..MAX_PAGES {
            let doc = self.get(path, &[("per_page", PAGE_SIZE.to_string()), ("offset", offset.to_string())]).await?;
            let rows = data(&doc);
            for row in rows {
                let a = attrs(Some(row));
                out.push(json!({
                    "id": id_of(row),
                    "name": or_text(text(&a["display_name"]), &text(&a["filename"])),
                    "filename": text(&a["filename"]),
                    "content_type": text(&a["content_type"]).to_lowercase(),
                    "size": i(&a, "file_size"),
                    "url": text(&a["url"]),
                    "linked": truthy(&a["linked_url"]),
                    "pco_type": text(&a["pco_type"]),
                    "updated_at": text(&a["updated_at"]),
                }));
            }
            if rows.len() < PAGE_SIZE {
                break;
            }
            offset += PAGE_SIZE;
        }
        Ok(Value::Array(out))
    }

    /// Who is scheduled on the plan (#148): one row per person per position, with the team, the answer (confirmed, pending, declined), the
    /// thumbnail Planning Center hosts, and the plan times they serve (`null` when Planning Center does not say, which means every time).
    pub async fn team_members(&self, st: &str, plan_id: &str) -> Result<Value, PcError> {
        let (st, plan_id) = (pid(st)?, pid(plan_id)?);
        let mut out: Vec<Value> = Vec::new();
        let mut offset = 0usize;
        for _ in 0..MAX_PAGES {
            let doc = self
                .get(&format!("/services/v2/service_types/{st}/plans/{plan_id}/team_members"), &[("include", "team".into()), ("per_page", PAGE_SIZE.to_string()), ("offset", offset.to_string())])
                .await?;
            let rows = data(&doc);
            let inc = included(&doc);
            for row in rows {
                let a = attrs(Some(row));
                let team = attrs(find(&inc, "Team", rel_id(row, "team").as_deref()));
                let times = if plan::has_rel_data(row, "times") { json!(rel_ids(row, "times")) } else { Value::Null };
                let photo = text(&a["photo_thumbnail"]);
                let name = text(&a["name"]).trim().to_owned();
                out.push(json!({
                    "id": id_of(row),
                    "person": rel_id(row, "person").unwrap_or_default(),
                    "name": if name.is_empty() { "Someone".to_owned() } else { name },
                    "status": member_status(&text(&a["status"])),
                    "position": text(&a["team_position_name"]).trim(),
                    "team": text(&team["name"]).trim(),
                    "team_id": rel_id(row, "team").unwrap_or_default(),
                    // Only a picture Planning Center hosts, over https: the screen shows it as an <img>.
                    "photo": if photo.starts_with("https://") { photo } else { String::new() },
                    "times": times,
                }));
            }
            if rows.len() < PAGE_SIZE {
                break;
            }
            offset += PAGE_SIZE;
        }
        Ok(Value::Array(out))
    }

    /// Positions still to fill on the plan (#148): team, position, how many, and the plan time (`null`: all).
    pub async fn needed_positions(&self, st: &str, plan_id: &str) -> Result<Value, PcError> {
        let (st, plan_id) = (pid(st)?, pid(plan_id)?);
        let doc = self.get(&format!("/services/v2/service_types/{st}/plans/{plan_id}/needed_positions"), &[("include", "team".into()), ("per_page", PAGE_SIZE.to_string())]).await?;
        let inc = included(&doc);
        Ok(Value::Array(
            data(&doc)
                .iter()
                .map(|row| {
                    let a = attrs(Some(row));
                    let team = attrs(find(&inc, "Team", rel_id(row, "team").as_deref()));
                    json!({"team": text(&team["name"]).trim(), "team_id": rel_id(row, "team").unwrap_or_default(),
                           "position": text(&a["team_position_name"]).trim(), "quantity": quantity(&a),
                           "time": rel_id(row, "time")})
                })
                .collect(),
        ))
    }

    /// Every team of the service type with its positions, by Planning Center's ids (#525).
    pub async fn teams(&self, st: &str) -> Result<Value, PcError> {
        let st = pid(st)?;
        let mut out: Vec<Value> = Vec::new();
        let mut offset = 0usize;
        for _ in 0..MAX_PAGES {
            let doc = self
                .get(&format!("/services/v2/service_types/{st}/teams"), &[("include", "team_positions".into()), ("per_page", PAGE_SIZE.to_string()), ("offset", offset.to_string())])
                .await?;
            let rows = data(&doc);
            let inc = included(&doc);
            for row in rows {
                let mut positions = Vec::new();
                for p in rel_ids(row, "team_positions") {
                    let pos = attrs(find(&inc, "TeamPosition", Some(&p)));
                    let name = text(&pos["name"]).trim().to_owned();
                    if !name.is_empty() {
                        positions.push(json!({"id": p, "name": name}));
                    }
                }
                let name = text(&attrs(Some(row))["name"]).trim().to_owned();
                if row.get("id").is_some_and(|v| !v.is_null()) && !name.is_empty() {
                    out.push(json!({"id": id_of(row), "name": name, "positions": positions}));
                }
            }
            if rows.len() < PAGE_SIZE {
                break;
            }
            offset += PAGE_SIZE;
        }
        Ok(Value::Array(out))
    }

    /// The service type's plan note categories, in Planning Center's order (#815).
    pub async fn note_categories(&self, st: &str) -> Result<Value, PcError> {
        let st = pid(st)?;
        let doc = self.get(&format!("/services/v2/service_types/{st}/plan_note_categories"), &[("per_page", PAGE_SIZE.to_string())]).await?;
        let mut rows: Vec<(i64, Value)> = data(&doc)
            .iter()
            .filter(|row| !truthy(&attrs(Some(row))["deleted_at"]))
            .map(|row| {
                let a = attrs(Some(row));
                (i(&a, "sequence"), json!({"id": id_of(row), "name": text(&a["name"]).trim().chars().take(80).collect::<String>()}))
            })
            .collect();
        rows.sort_by_key(|r| r.0);
        Ok(Value::Array(rows.into_iter().map(|r| r.1).collect()))
    }

    /// The notes on the plan itself, each with its category and the teams it is tied to (#815).
    pub async fn plan_notes(&self, st: &str, plan_id: &str) -> Result<Value, PcError> {
        let (st, plan_id) = (pid(st)?, pid(plan_id)?);
        let doc = self
            .get(&format!("/services/v2/service_types/{st}/plans/{plan_id}/notes"), &[("include", "plan_note_category,teams".into()), ("per_page", PAGE_SIZE.to_string())])
            .await?;
        Ok(Value::Array(
            data(&doc)
                .iter()
                .map(|row| {
                    let a = attrs(Some(row));
                    json!({"category_id": rel_id(row, "plan_note_category").unwrap_or_default(), "category": text(&a["category_name"]).trim(),
                           "content": text(&a["content"]).trim(), "team_ids": rel_ids(row, "teams")})
                })
                .collect(),
        ))
    }

    /// One arrangement's chart, the key it is written in, and its lyrics (#814).
    pub async fn arrangement(&self, song: &str, arrangement: &str) -> Result<Value, PcError> {
        let doc = self.get(&format!("/services/v2/songs/{}/arrangements/{}", pid(song)?, pid(arrangement)?), &[]).await?;
        let a = attrs(doc.get("data"));
        Ok(json!({"name": text(&a["name"]), "chord_chart": text(&a["chord_chart"]), "chord_chart_key": text(&a["chord_chart_key"]), "lyrics": text(&a["lyrics"])}))
    }

    /// The short-lived address of one attachment (#814). A rendered chart's id is a word and a number, so it is checked for what may go
    /// into a path.
    async fn open_attachment(&self, base: &str, id: &str) -> Result<Value, PcError> {
        let plain = |t: &str, more: &[u8]| !t.is_empty() && t.bytes().all(|b| b.is_ascii_alphanumeric() || more.contains(&b));
        if !base.starts_with("/services/v2/") || !plain(base, b"/_") || !plain(id, b"_-") {
            return Err(PcError::new(Kind::Http, "That is not a Planning Center file."));
        }
        let doc = self.post(&format!("{base}/{id}/open"), &[]).await?;
        Ok(json!(text(&doc["data"]["attributes"]["attachment_url"])))
    }

    /// The bytes of an attachment, in chunks, never more than `limit`. The address comes from Planning Center's own answer, so only https to
    /// a named host is followed; the token goes only to Planning Center's hosts and is dropped when a redirect leaves them (the file itself is
    /// usually on a signed storage address).
    pub async fn stream_file(&self, url: &str, limit: u64) -> Result<Download, PcError> {
        let mut url = url.to_owned();
        for _ in 0..5 {
            let parsed = Url::parse(&url).ok();
            let refuse = || PcError::new(Kind::Http, "Planning Center gave an address Relay will not fetch.");
            let parsed = parsed.ok_or_else(refuse)?;
            let host = parsed.host_str().unwrap_or("").to_lowercase();
            let literal = host.is_empty() || host == "localhost" || host.starts_with('[') || host.bytes().all(|b| b.is_ascii_digit() || b == b'.' || b == b':');
            let plain_ok = self.allows_plain(&parsed);
            if !plain_ok && (parsed.scheme() != "https" || literal) {
                return Err(refuse());
            }
            let ours = host == "planningcenteronline.com" || host.ends_with(".planningcenteronline.com") || plain_ok;
            let mut headers = if ours { self.headers("") } else { vec![("User-Agent".into(), user_agent())] };
            headers.retain(|(k, _)| !k.eq_ignore_ascii_case("accept"));
            headers.push(("Accept".into(), "*/*".into()));
            let reply = self.net.open(TRAFFIC, prepare("GET", &parsed, headers, None)?).await.map_err(|_| PcError::new(Kind::Network, "Could not download a file from Planning Center."))?;
            let found = header_list(&reply.headers);
            if matches!(reply.status, 301 | 302 | 303 | 307 | 308) {
                if let Some(to) = header(&found, "location") {
                    url = parsed.join(to).map_err(|_| refuse())?.to_string();
                    continue;
                }
            }
            if !(200..300).contains(&reply.status) {
                return Err(PcError::new(Kind::Http, format!("Planning Center answered HTTP {} for a file.", reply.status)).with_status(reply.status));
            }
            let (tx, rx) = mpsc::channel(8);
            let mut body = reply.body;
            tokio::spawn(async move {
                let mut sent = 0u64;
                loop {
                    let chunk = match body.chunk_within(TIMEOUT).await {
                        Ok(Some(chunk)) => chunk,
                        Ok(None) => return,
                        Err(_) => {
                            let _ = tx.send(Err(PcError::new(Kind::Network, "Could not download a file from Planning Center."))).await;
                            return;
                        }
                    };
                    sent += chunk.len() as u64;
                    if sent > limit {
                        let _ = tx.send(Err(PcError::new(Kind::Http, "A Planning Center file is larger than signage keeps."))).await;
                        return;
                    }
                    if tx.send(Ok(chunk)).await.is_err() {
                        return;
                    }
                }
            });
            return Ok(rx);
        }
        Err(PcError::new(Kind::Http, "Planning Center sent a file address that kept redirecting."))
    }

    /// A client built for a test's server (`with_base`) may fetch files from that same plain address; the real one never does.
    fn allows_plain(&self, url: &Url) -> bool {
        Url::parse(&self.base).is_ok_and(|b| b.scheme() == "http" && b.host_str() == url.host_str() && b.port_or_known_default() == url.port_or_known_default())
    }
}

/// One episode time as the page and the YouTube module read it.
fn episode_time(row: &Value) -> Value {
    let a = attrs(Some(row));
    json!({"id": id_of(row), "starts_at": parse_time(&a["starts_at"]), "ends_at": parse_time(&a["ends_at"]),
           "video_url": text(&a["video_url"]).chars().take(300).collect::<String>(),
           "service": text(&a["streaming_service"]).chars().take(40).collect::<String>(),
           "state": text(&a["current_state"]).chars().take(20).collect::<String>()})
}

/// `text`, or `fallback` when it is empty (Python's `a or b`).
fn or_text(text: String, fallback: &str) -> String {
    if text.is_empty() { fallback.to_owned() } else { text }
}

/// `max(1, min(20, int(quantity or 1)))`.
fn quantity(a: &Value) -> i64 {
    let q = i(a, "quantity");
    (if q == 0 { 1 } else { q }).clamp(1, 20)
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::String(t) => !t.is_empty(),
        Value::Number(n) => n.as_f64().is_some_and(|x| x != 0.0),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// PlanPerson.status is C, U or D (or spelled out: Confirmed, Unconfirmed, Declined).
fn member_status(raw: &str) -> &'static str {
    match raw.chars().next().map(|c| c.to_ascii_uppercase()) {
        Some('C') => "confirmed",
        Some('D') => "declined",
        _ => "pending",
    }
}


impl Services for Client {
    fn call(&self, op: Op) -> BoxFuture<'_, Result<Value, PcError>> {
        Box::pin(async move {
            match op {
                Op::ServiceTypes => self.service_types().await,
                Op::TimeZone => self.time_zone().await,
                Op::PlansFrom { st, after } => self.plans_from(&st, after).await,
                Op::Plan { st, plan } => self.plan(&st, &plan).await,
                Op::Live { st, plan } => self.live(&st, &plan).await,
                Op::Me => self.me().await,
                Op::LiveAction { st, plan, action } => self.live_action(&st, &plan, action).await,
                Op::Items { st, plan } => self.items(&st, &plan).await,
                Op::Songs { st, plan } => self.songs(&st, &plan).await,
                Op::PlanAttachments { st, plan } => self.attachments(&format!("/services/v2/service_types/{}/plans/{}/attachments", pid(&st)?, pid(&plan)?)).await,
                Op::ItemAttachments { st, plan, item } => self.attachments(&format!("/services/v2/service_types/{}/plans/{}/items/{}/attachments", pid(&st)?, pid(&plan)?, pid(&item)?)).await,
                Op::TeamMembers { st, plan } => self.team_members(&st, &plan).await,
                Op::NeededPositions { st, plan } => self.needed_positions(&st, &plan).await,
                Op::Teams { st } => self.teams(&st).await,
                Op::NoteCategories { st } => self.note_categories(&st).await,
                Op::PlanNotes { st, plan } => self.plan_notes(&st, &plan).await,
                Op::Arrangement { song, arrangement } => self.arrangement(&song, &arrangement).await,
                Op::ArrangementAttachments { song, arrangement } => self.attachments(&format!("/services/v2/songs/{}/arrangements/{}/attachments", pid(&song)?, pid(&arrangement)?)).await,
                Op::OpenAttachment { base, id } => self.open_attachment(&base, &id).await,
                Op::Channels => self.channels().await,
                Op::Episodes { channel } => self.episodes(&channel).await,
                Op::SetEpisodeVideo { episode, url } => self.set_episode_video(&episode, &url).await,
                Op::CheckinsGet { path, params } => {
                    // Only Check-Ins, and only a plain path: nothing a caller sends can reach another part of the account.
                    let plain = path.starts_with("/check-ins/") && path.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '_' | '-')) && !path.contains("//");
                    if !plain {
                        return Err(PcError::new(Kind::Http, "That is not a Check-Ins path."));
                    }
                    let params: Vec<(&str, String)> = params.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
                    self.get(&path, &params).await
                }
            }
        })
    }

    fn rate(&self) -> Rate {
        Client::rate(self)
    }

    fn download<'a>(&'a self, url: &'a str, limit: u64) -> BoxFuture<'a, Result<Download, PcError>> {
        Box::pin(self.stream_file(url, limit))
    }
}

/// `f(v, key)` as a whole number of seconds.
pub fn secs(v: &Value, key: &str) -> i64 {
    f(v, key).map_or(0, |x| x as i64)
}
