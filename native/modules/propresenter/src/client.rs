//! The one place Relay talks HTTP to ProPresenter (`propresenter.py`'s `Client`, `Splitter` and the helpers that read its answers).
//!
//! Every read and every write goes through [`Client`], which is what makes view-only mode a guarantee: reads are allowed, every write is
//! refused there, whoever calls. A GET that acts (trigger, clear, start...) is a write too: [`Client::read`] refuses it and it goes through
//! [`Client::action`]. Relay only ever talks out to the address the operator typed, through the `propresenter` traffic class's network
//! port (`Host::net()`); ProPresenter's API has no authentication.
//!
//! A computer may instead be reached through the Relay Helper running on it (#497): the same requests and the same live stream, asked of the
//! helper, which talks to ProPresenter on its own machine. The guards above hold either way, since they sit before the choice.
//!
//! What a live ProPresenter 22 does that its published description does not say is written up in docs/reference/propresenter-live-test.md:
//! the live stream's messages are `{"url": ..., "data": ...}` separated by a blank line (`\r\n\r\n`), not by HTTP chunks, so [`Splitter`] cuts
//! them wherever the bytes land.

use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use relay_core::caps::{Helpers, HelpersCap, HELPERS};
use relay_core::http::{Body, HttpError, Method, Request};
use relay_core::{Host, Net};
use serde_json::{json, Map, Value};
use tokio::sync::Semaphore;

/// The traffic class every connection to ProPresenter goes through (#348).
pub const TRAFFIC: &str = "propresenter";
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(3);
pub const STALL: Duration = Duration::from_secs(10);
pub const MAX_BODY_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_MESSAGE_BYTES: usize = 8 * 1024 * 1024;
/// How long a helper's round trip may take on top of the request's own time.
const HELPER_MARGIN: Duration = Duration::from_secs(2);
/// Requests asked of helpers at once: a helper turns away more than 16, and the live stream holds one of those.
static HELPER_SLOTS: Semaphore = Semaphore::const_new(8);

/// What a ProPresenter call can go wrong as. `Invalid` is a request Relay refused to build (a GET that acts, sent as a read).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Network,
    Timeout,
    Http,
    ViewOnly,
    Bad,
    Invalid,
    /// The computer is reached through its Relay Helper, and that did not work.
    Helper,
}

/// A call that did not work. The text is for the log; the admin page gets [`ProError::operator_message`].
#[derive(Debug, Clone)]
pub struct ProError {
    pub kind: Kind,
    pub status: u16,
    detail: String,
}

impl ProError {
    pub fn new(kind: Kind, detail: impl Into<String>) -> Self {
        Self { kind, status: 0, detail: detail.into() }
    }

    pub fn with_status(mut self, status: u16) -> Self {
        self.status = status;
        self
    }

    pub fn view_only(what: &str) -> Self {
        Self::new(Kind::ViewOnly, format!("View-only mode is on, so Relay did not {what}."))
    }

    /// For the log only: it can carry ProPresenter's own reply.
    pub fn detail(&self) -> &str {
        &self.detail
    }

    /// A fixed sentence for the admin page, chosen by the error's kind (and status), never ProPresenter's or the socket's own text.
    pub fn operator_message(&self) -> &'static str {
        match self.kind {
            Kind::ViewOnly => "View-only mode is on, so Relay did not change anything in ProPresenter.",
            Kind::Timeout => "ProPresenter did not answer in time.",
            Kind::Network => "Could not reach ProPresenter. Check the address and port, and that ProPresenter is running.",
            Kind::Bad => "That address answered, but not like ProPresenter.",
            Kind::Invalid => "That request was not valid.",
            Kind::Helper => "Could not reach ProPresenter through the Relay Helper. Check the helper is running on that computer, and ProPresenter is open with Network on.",
            Kind::Http => match self.status {
                404 => "ProPresenter said not found: is Network switched on in its preferences?",
                400 => "ProPresenter refused the request (400).",
                401 => "ProPresenter refused the request (401).",
                403 => "ProPresenter refused the request (403).",
                409 => "ProPresenter refused the request (409).",
                500 => "ProPresenter refused the request (500).",
                502 => "ProPresenter refused the request (502).",
                503 => "ProPresenter refused the request (503).",
                _ => "ProPresenter refused the request.",
            },
        }
    }

    /// The HTTP status the admin routes answer with.
    pub fn route_status(&self) -> u16 {
        match self.kind {
            Kind::ViewOnly => 409,
            Kind::Timeout => 504,
            Kind::Invalid => 400,
            _ => 502,
        }
    }
}

impl std::fmt::Display for ProError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.detail)
    }
}

impl std::error::Error for ProError {}

// ------------------------------------------------------------------------------------------------------------- what acts
/// Path segments that make a GET do something. ProPresenter triggers, clears and starts timers with GET, so "it is a GET" does not mean "it
/// only reads": `read` refuses these, and they go through `action`.
const ACTION_SEGMENTS: [&str; 16] = [
    "trigger", "clear", "start", "stop", "reset", "pause", "unpause", "focus", "next", "previous", "find_my_mouse", "go_to_time", "increment", "play", "toggle", "activate",
];

pub fn is_action_path(path: &str) -> bool {
    let segments: Vec<&str> = path.split('?').next().unwrap_or("").trim_matches('/').split('/').filter(|s| !s.is_empty()).collect();
    // `stage/screen/{id}/layout/{layout}` puts a layout on the screen with no verb in it.
    let sets_layout = matches!(segments.as_slice(), [.., "stage", "screen", _, "layout", _]);
    sets_layout || segments.iter().any(|s| ACTION_SEGMENTS.contains(s))
}

/// Never sent, view-only or not. The bulk timer calls start (or stop, or reset) EVERY timer the church has, and `capture/start` was followed by
/// a 4.5 minute stall on a live install: `^/?v1/(timers/(start|stop|reset)|capture/start)/?$`.
pub fn never_sent(path: &str) -> bool {
    let base = path.split('?').next().unwrap_or("").trim_matches('/');
    matches!(base, "v1/timers/start" | "v1/timers/stop" | "v1/timers/reset" | "v1/capture/start")
}

// ---------------------------------------------------------------------------------------------------------------- the client
type ViewOnlyFn = Arc<dyn Fn() -> bool + Send + Sync>;

#[derive(Clone)]
pub struct Client {
    pub host: String,
    pub port: u16,
    via: Via,
    view_only: ViewOnlyFn,
}

/// How requests get to ProPresenter.
#[derive(Clone)]
enum Via {
    Network(Net),
    /// The paired helper `id`, on ProPresenter's own computer.
    Helper { host: Host, id: String },
}

/// Ask the helper `id` to run a ProPresenter operation, within `patience`.
async fn ask_helper(host: &Host, id: &str, op: &str, args: Value, patience: Duration) -> Result<Value, ProError> {
    let Some(helpers) = host.using::<HelpersCap>(HELPERS) else {
        return Err(ProError::new(Kind::Helper, "Relay has no helpers."));
    };
    let helpers: &dyn Helpers = helpers.0.as_ref();
    match tokio::time::timeout(patience, helpers.call_on(id, "propresenter", op, args)).await {
        Ok(Ok(data)) => Ok(data),
        Ok(Err(e)) => Err(ProError::new(Kind::Helper, e.0)),
        Err(_) => Err(ProError::new(Kind::Timeout, "The helper did not answer in time.")),
    }
}

fn helper_bytes(data: &Value, key: &str) -> Result<Vec<u8>, ProError> {
    data[key]
        .as_str()
        .and_then(|t| base64::engine::general_purpose::STANDARD.decode(t).ok())
        .ok_or_else(|| ProError::new(Kind::Helper, "The helper's answer could not be read: update the Relay Helper."))
}

struct Reply {
    status: u16,
    content_type: Option<String>,
    body: Vec<u8>,
}

impl Client {
    /// `view_only` is read on every call, so switching it takes effect at once.
    pub fn new(net: &Net, host: &str, port: u16, view_only: ViewOnlyFn) -> Self {
        Self { host: host.to_owned(), port, via: Via::Network(net.clone()), view_only }
    }

    /// The ProPresenter on the computer of the paired helper `id`.
    pub fn through_helper(host: &Host, id: &str, view_only: ViewOnlyFn) -> Self {
        Self { host: String::new(), port: 0, via: Via::Helper { host: host.clone(), id: id.to_owned() }, view_only }
    }

    pub fn is_view_only(&self) -> bool {
        (self.view_only)()
    }

    fn authority(&self) -> String {
        format!("{}:{}", self.host, self.port)
    }

    fn unreachable(&self) -> ProError {
        ProError::new(Kind::Network, format!("Could not reach ProPresenter at {}:{}.", self.host, self.port))
    }

    fn refused(&self, e: &relay_core::RouteError) -> ProError {
        ProError::new(Kind::Network, format!("Could not reach ProPresenter at {}:{} ({e}).", self.host, self.port))
    }

    /// A path the URL rules would rewrite is refused, so that what was checked against [`never_sent`] and [`is_action_path`] is what is sent.
    fn plain_path(path: &str) -> Result<(), ProError> {
        let route = path.split('?').next().unwrap_or("").to_ascii_lowercase().replace("%2e", ".");
        if path.contains('#') || route.contains('\\') || route.split('/').any(|s| s == "." || s == "..") {
            return Err(ProError::new(Kind::Invalid, "bad request"));
        }
        Ok(())
    }

    /// A request for `path` on the saved computer.
    fn request(&self, method: &str, path: &str, data: Vec<u8>, timeout: Duration) -> Result<Request, ProError> {
        let invalid = || ProError::new(Kind::Invalid, "bad request");
        Self::plain_path(path)?;
        let host = self.host.trim_start_matches('[').trim_end_matches(']');
        let host = if host.contains(':') { format!("[{host}]") } else { host.to_owned() };
        let url = format!("http://{host}:{}/{}", self.port, path.trim_start_matches('/'));
        let method = Method::from_bytes(method.as_bytes()).map_err(|_| invalid())?;
        Ok(Request::new(method, &url, timeout, MAX_BODY_BYTES).map_err(|_| invalid())?.header("Host", self.authority()).header("Content-Length", data.len().to_string()).body(data))
    }

    fn failed(&self, e: &HttpError) -> ProError {
        match e {
            HttpError::Connect(e) => self.refused(e),
            HttpError::Timeout => ProError::new(Kind::Timeout, "ProPresenter did not answer in time."),
            HttpError::TooLarge => ProError::new(Kind::Bad, "ProPresenter sent a reply that is too large."),
            HttpError::Invalid => ProError::new(Kind::Invalid, "bad request"),
            _ => self.unreachable(),
        }
    }

    /// The single place a request leaves Relay.
    async fn send(&self, method: &str, path: &str, body: Option<&Value>, timeout: Duration) -> Result<Reply, ProError> {
        let reply = match &self.via {
            Via::Network(net) => self.send_direct(net, method, path, body, timeout).await?,
            Via::Helper { host, id } => Self::send_helped(host, id, method, path, body, timeout).await?,
        };
        if reply.status == 404 {
            return Err(ProError::new(Kind::Http, "ProPresenter said not found: is Network switched on in its preferences?").with_status(404));
        }
        if reply.status >= 400 {
            let text: String = String::from_utf8_lossy(&reply.body).trim().chars().take(200).collect();
            return Err(ProError::new(Kind::Http, format!("ProPresenter refused the request ({}) {text}", reply.status).trim().to_owned()).with_status(reply.status));
        }
        Ok(reply)
    }

    async fn send_helped(host: &Host, id: &str, method: &str, path: &str, body: Option<&Value>, timeout: Duration) -> Result<Reply, ProError> {
        Self::plain_path(path)?;
        let _slot = HELPER_SLOTS.acquire().await.map_err(|_| ProError::new(Kind::Helper, "closed"))?;
        let got = ask_helper(host, id, "api", json!({"method": method, "path": path, "body": body}), timeout + HELPER_MARGIN).await?;
        let status = got["status"].as_u64().and_then(|n| u16::try_from(n).ok()).unwrap_or(0);
        let body = helper_bytes(&got, "body_b64")?;
        if body.len() > MAX_BODY_BYTES {
            return Err(ProError::new(Kind::Bad, "ProPresenter sent a reply that is too large."));
        }
        Ok(Reply { status, content_type: got["content_type"].as_str().map(str::to_owned), body })
    }

    async fn send_direct(&self, net: &Net, method: &str, path: &str, body: Option<&Value>, timeout: Duration) -> Result<Reply, ProError> {
        let data = body.map_or_default(|b| serde_json::to_vec(b).unwrap_or_default());
        let mut request = self.request(method, path, data, timeout)?.header("Accept", "application/json");
        if body.is_some() {
            request = request.header("Content-Type", "application/json");
        }
        // A GET may trigger something: only one that reads can be sent twice.
        if method == "GET" && !is_action_path(path) {
            request = request.replayable();
        }
        let got = net.fetch(TRAFFIC, request).await.map_err(|e| self.failed(&e))?;
        Ok(Reply { status: got.status, content_type: got.header("content-type").map(str::to_owned), body: got.body.into() })
    }

    async fn json(&self, method: &str, path: &str, body: Option<&Value>, timeout: Duration) -> Result<Value, ProError> {
        let reply = self.send(method, path, body, timeout).await?;
        let text = String::from_utf8_lossy(&reply.body);
        let text = text.trim();
        if text.is_empty() {
            return Ok(Value::Null);
        }
        Ok(serde_json::from_str(text).unwrap_or_else(|_| Value::String(text.to_owned())))
    }

    async fn write(&self, what: &str, method: &str, path: &str, body: Option<&Value>) -> Result<Value, ProError> {
        if self.is_view_only() {
            return Err(ProError::view_only(what));
        }
        self.json(method, path, body, REQUEST_TIMEOUT).await
    }

    // -- reads ----------------------------------------------------------------------------------------------------------------
    pub async fn read(&self, path: &str) -> Result<Value, ProError> {
        self.read_within(path, REQUEST_TIMEOUT).await
    }

    pub async fn read_within(&self, path: &str, timeout: Duration) -> Result<Value, ProError> {
        if is_action_path(path) {
            return Err(ProError::new(Kind::Invalid, format!("{path} acts on ProPresenter; use action()")));
        }
        self.json("GET", path, None, timeout).await
    }

    /// A GET whose answer is an image (a thumbnail): `(content type, bytes)`. Like `read`, it never acts.
    pub async fn read_image(&self, path: &str) -> Result<(String, Vec<u8>), ProError> {
        if is_action_path(path) {
            return Err(ProError::new(Kind::Invalid, format!("{path} acts on ProPresenter; use action()")));
        }
        let reply = self.send("GET", path, None, REQUEST_TIMEOUT).await?;
        Ok((reply.content_type.unwrap_or_else(|| "application/octet-stream".into()), reply.body))
    }

    /// `GET /version`: unversioned, answers whenever Network is on.
    pub async fn version(&self) -> Result<Value, ProError> {
        let data = self.json("GET", "/version", None, REQUEST_TIMEOUT).await?;
        if !data.is_object() {
            return Err(ProError::new(Kind::Bad, "That address answered, but not like ProPresenter."));
        }
        Ok(data)
    }

    // -- writes (all refused in view-only mode) -------------------------------------------------------------------------------
    /// A GET that acts: trigger/next, clear/layer/slide ...
    pub async fn action(&self, path: &str) -> Result<Value, ProError> {
        if never_sent(path) {
            return Err(ProError::new(Kind::Invalid, format!("{path} is never sent")));
        }
        self.write(&format!("send {path}"), "GET", path, None).await
    }

    pub async fn put(&self, path: &str, body: &Value) -> Result<Value, ProError> {
        self.write(&format!("change {path}"), "PUT", path, Some(body)).await
    }

    pub async fn post(&self, path: &str, body: Option<&Value>) -> Result<Value, ProError> {
        self.write(&format!("send {path}"), "POST", path, body).await
    }

    pub async fn delete(&self, path: &str) -> Result<Value, ProError> {
        self.write(&format!("delete {path}"), "DELETE", path, None).await
    }

    // -- the live stream (a read: it asks ProPresenter to tell, and changes nothing) ---------------------------------------------
    pub async fn open_stream(&self, paths: &[&str]) -> Result<LiveStream, ProError> {
        let data = serde_json::to_vec(paths).unwrap_or_default();
        let patience = STALL + Duration::from_secs(5);
        let refused = |status: u16, text: &str| ProError::new(Kind::Http, format!("ProPresenter refused the live connection ({status}) {text}")).with_status(status);
        let net = match &self.via {
            Via::Network(net) => net,
            Via::Helper { host, id } => {
                let got = ask_helper(host, id, "listen", json!({"paths": paths}), patience).await?;
                return match got["stream"].as_str() {
                    Some(stream) => Ok(LiveStream { source: Source::Helper { host: host.clone(), id: id.clone(), stream: stream.to_owned() }, split: Splitter::default() }),
                    None => Err(refused(got["status"].as_u64().and_then(|n| u16::try_from(n).ok()).unwrap_or(0), "")),
                };
            }
        };
        let request = self.request("POST", "/v1/status/updates", data, patience)?.header("Content-Type", "application/json");
        let reply = net.open(TRAFFIC, request).await.map_err(|e| self.failed(&e))?;
        let (status, mut body) = (reply.status, reply.body);
        if status != 200 {
            let mut text = Vec::new();
            while let Ok(Some(chunk)) = body.chunk_within(REQUEST_TIMEOUT).await {
                text.extend_from_slice(chunk.get(..chunk.len().min(300)).unwrap_or_default());
                if text.len() >= 300 {
                    break;
                }
            }
            let text: String = String::from_utf8_lossy(&text).chars().take(300).collect();
            return Err(refused(status, &text));
        }
        Ok(LiveStream { source: Source::Network(body), split: Splitter::default() })
    }
}

/// An open `POST /v1/status/updates`. Dropping it hangs up (a helper closes a stream nobody asks about).
pub struct LiveStream {
    source: Source,
    split: Splitter,
}

enum Source {
    Network(Body),
    Helper { host: Host, id: String, stream: String },
}

impl Source {
    /// The next bytes, empty when a helper had nothing to hand over yet; `None` once ProPresenter closed the stream.
    async fn chunk(&mut self) -> Result<Option<Vec<u8>>, ProError> {
        match self {
            Source::Network(body) => {
                body.chunk().await.map(|c| c.map(|c| c.to_vec())).map_err(|_| ProError::new(Kind::Network, "The live connection to ProPresenter ended."))
            }
            Source::Helper { host, id, stream } => {
                let got = ask_helper(host, id, "next", json!({"stream": stream}), STALL).await?;
                let data = helper_bytes(&got, "data_b64")?;
                Ok((!data.is_empty() || got["ended"] != true).then_some(data))
            }
        }
    }
}

impl LiveStream {
    /// The next messages: `Ok(None)` when ProPresenter closed the connection.
    pub async fn next(&mut self) -> Result<Option<Vec<Value>>, ProError> {
        loop {
            // The follower watches for silence itself (`STALL`) and drops the stream.
            let Some(data) = self.source.chunk().await? else { return Ok(None) };
            let got = self.split.feed(&data)?;
            if !got.is_empty() {
                return Ok(Some(got));
            }
        }
    }
}

/// Cuts the byte stream into messages at the blank line. HTTP chunk boundaries mean nothing: one message can span several chunks and one chunk
/// can hold several messages.
#[derive(Default)]
pub struct Splitter {
    buf: Vec<u8>,
}

impl Splitter {
    const SEP: &'static [u8] = b"\r\n\r\n";

    pub fn feed(&mut self, data: &[u8]) -> Result<Vec<Value>, ProError> {
        self.buf.extend_from_slice(data);
        let mut out = Vec::new();
        while let Some(at) = self.buf.windows(Self::SEP.len()).position(|w| w == Self::SEP) {
            let piece: Vec<u8> = self.buf.drain(..at + Self::SEP.len()).take(at).collect();
            if piece.iter().all(u8::is_ascii_whitespace) {
                continue;
            }
            let Ok(msg) = serde_json::from_slice::<Value>(&piece) else {
                tracing::debug!("ProPresenter sent a message that is not JSON; skipped");
                continue;
            };
            if msg.is_object() && msg["url"].is_string() {
                out.push(msg);
            }
        }
        if self.buf.len() > MAX_MESSAGE_BYTES {
            return Err(ProError::new(Kind::Bad, "ProPresenter sent a message that never ended."));
        }
        Ok(out)
    }
}

// ------------------------------------------------------------------------------------------------ reading what it answers
fn objects(v: &Value) -> Vec<&Value> {
    v.as_array().into_iter().flatten().filter(|g| g.is_object()).collect()
}

pub fn text(v: &Value, key: &str) -> String {
    match v.get(key) {
        Some(Value::String(t)) => t.clone(),
        Some(Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    }
}

/// The presentation's groups in CUE order: the arrangement's list, so a chorus that repeats appears each time it is played and cue indexes (what
/// trigger and thumbnails take) line up. `arrangement` (a UUID or a name) is the one a playlist item chose; without it, or when it is not found,
/// the presentation's current arrangement. Without a usable arrangement it is the groups as listed.
pub fn cue_groups(detail: &Value, arrangement: Option<&str>) -> Vec<Value> {
    let groups = objects(&detail["groups"]);
    let by_id = |u: &str| groups.iter().find(|g| g["uuid"].as_str() == Some(u) && !u.is_empty()).copied();
    let arrs: Vec<&Value> = objects(&detail["arrangements"]).into_iter().filter(|a| a["id"].is_object()).collect();
    let usable = |arr: &Value| -> Option<Vec<Value>> {
        let ids = arr["groups"].as_array().filter(|a| !a.is_empty())?;
        let ordered: Option<Vec<Value>> = ids.iter().map(|u| u.as_str().and_then(by_id).cloned()).collect();
        ordered
    };
    let wanted = arrangement.unwrap_or("").trim().to_owned();
    let current = detail["current_arrangement"].as_str().unwrap_or("").to_owned();
    for (key, field) in [(wanted.as_str(), "uuid"), (wanted.as_str(), "name"), (current.as_str(), "uuid")] {
        if key.is_empty() {
            continue;
        }
        for arr in &arrs {
            if arr["id"][field].as_str() == Some(key) {
                if let Some(got) = usable(arr) {
                    return got;
                }
            }
        }
    }
    groups.into_iter().cloned().collect()
}

/// Every cue of a presentation in play order: `{index, group, color (#rrggbb), text, label, notes, enabled}`. One list for the slide grid, a
/// playlist item's strip and the item details.
pub fn cue_list(detail: &Value, arrangement: Option<&str>) -> Vec<Value> {
    let mut out = Vec::new();
    for g in cue_groups(detail, arrangement) {
        for sl in objects(&g["slides"]) {
            let color = Some(hex_color(&g["color"])).filter(|c| !c.is_empty()).unwrap_or_else(|| hex_color(&sl["color"]));
            out.push(json!({
                "index": out.len(), "group": text(&g, "name").trim(), "color": color, "text": text(sl, "text"), "label": text(sl, "label"),
                "notes": text(sl, "notes"), "enabled": sl["enabled"] != Value::Bool(false),
            }));
        }
    }
    out
}

/// The notes of every slide of a presentation, as listed (not in arrangement order): what deck-wide slide-note tags are read from.
pub fn slide_notes(detail: &Value) -> Vec<String> {
    objects(&detail["groups"]).into_iter().flat_map(|g| objects(&g["slides"]).into_iter().map(|sl| text(sl, "notes")).collect::<Vec<_>>()).collect()
}

pub fn hex_color(color: &Value) -> String {
    if !color.is_object() {
        return String::new();
    }
    let channel = |k: &str| match color.get(k) {
        None | Some(Value::Null) => Some(0u8),
        Some(v) => v.as_f64().map(|f| (f * 255.0).round().clamp(0.0, 255.0) as u8),
    };
    match (channel("red"), channel("green"), channel("blue")) {
        (Some(r), Some(g), Some(b)) => format!("#{r:02x}{g:02x}{b:02x}"),
        _ => String::new(),
    }
}

/// Whether a timer's configuration says it counts up. ProPresenter's definition names the field `elapsed`; the others are accepted too.
pub fn counts_up(item: &Value) -> bool {
    ["elapsed", "elapsed_time", "count_up"].iter().any(|k| item.get(k).is_some())
}

/// ProPresenter's "HH:MM:SS" (negative once a timer overruns, "-00:00:02") as seconds, or `None`.
pub fn parse_timer(text: &Value) -> Option<f64> {
    let t = match text {
        Value::String(t) => t.trim().to_owned(),
        Value::Null => String::new(),
        other => other.to_string(),
    };
    let neg = t.starts_with('-');
    let body = t.trim_start_matches(['-', '+']);
    let parts: Vec<&str> = body.split(':').collect();
    if !(1..=3).contains(&parts.len()) || !parts.iter().all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())) {
        return None;
    }
    let secs = parts.iter().try_fold(0u64, |acc, p| p.parse::<u64>().ok().map(|n| acc * 60 + n))? as f64;
    Some(if neg { -secs } else { secs })
}

/// A JSON object of only `keys` copied from `v`.
pub fn pick(v: &Value, keys: &[&str]) -> Value {
    let mut out = Map::new();
    for k in keys {
        out.insert((*k).to_owned(), v.get(*k).cloned().unwrap_or(Value::Null));
    }
    Value::Object(out)
}
