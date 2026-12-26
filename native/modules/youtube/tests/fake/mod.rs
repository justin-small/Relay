#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! A fake Google (YouTube Data API, Google's token endpoints and relay-cloud) over real sockets on 127.0.0.1, what `tests/test_youtube.py` scripted with its
//! `FakeGoogle`; a fake of what Planning Center and the shared stream status offer the module; and a rig that gives the module recording stand-ins for what core
//! offers it (the settings store, the audit log, who may do what), and a way to ask its routes the way the server does.
#![allow(dead_code, reason = "a helper that not every test uses")]

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::http::request::Parts;
use axum::http::{Method, Request, StatusCode};
use axum::response::Response;
use http_body_util::BodyExt;
use relay_core::access::Peer;
use relay_core::caps::{PlanApi, PlanServices, StreamBoard, StreamEntry, StreamsCap, PLAN_API, STREAMS};
use relay_core::future::BoxFuture;
use relay_core::{Authorizer, Host, SettingsStore as _, Shutdown};
use relay_module_youtube::account::Endpoints;
use relay_module_youtube::service::Waits;
use relay_module_youtube::{Tuning, YouTube};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tower::ServiceExt;

pub fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub fn now() -> f64 {
    relay_module_youtube::now()
}

// ---------------------------------------------------------------------------------------------------------------- a fake Google
/// One request the fake received.
#[derive(Clone, Debug)]
pub struct Seen {
    pub method: String,
    /// The path and query.
    pub url: String,
    /// The bearer token, or `""`.
    pub bearer: String,
    /// A form body's fields.
    pub form: BTreeMap<String, String>,
    /// A JSON body, or null.
    pub json: Value,
}

#[derive(Default)]
struct World {
    /// `("METHOD /path-prefix", replies)`: the first whose prefix the request starts with and that still has a reply answers. Nothing scripted: the connection is
    /// closed without an answer (Relay could not reach it).
    replies: Vec<(String, VecDeque<(u16, Value)>)>,
    seen: Vec<Seen>,
    /// A request starting with this is answered only once it is released.
    held: Option<(String, Arc<tokio::sync::Notify>)>,
}

pub struct Google {
    pub port: u16,
    world: Arc<Mutex<World>>,
}

pub const API: &str = "/youtube/v3";

pub async fn google() -> Google {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let world = Arc::new(Mutex::new(World::default()));
    let w = Arc::clone(&world);
    tokio::spawn(async move {
        loop {
            let Ok((sock, _)) = listener.accept().await else { return };
            let w = Arc::clone(&w);
            tokio::spawn(serve(sock, w));
        }
    });
    Google { port, world }
}

async fn serve(mut sock: tokio::net::TcpStream, world: Arc<Mutex<World>>) {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let head_end = loop {
        let n = sock.read(&mut chunk).await.unwrap_or(0);
        if n == 0 {
            return;
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
    let mut lines = head.split("\r\n");
    let mut first = lines.next().unwrap_or("").split(' ');
    let (method, url) = (first.next().unwrap_or("").to_owned(), first.next().unwrap_or("").to_owned());
    let headers: HashMap<String, String> = lines.take_while(|l| !l.is_empty()).filter_map(|l| l.split_once(": ")).map(|(k, v)| (k.to_lowercase(), v.to_owned())).collect();
    let want: usize = headers.get("content-length").and_then(|v| v.parse().ok()).unwrap_or(0);
    while buf.len() < head_end + want {
        let n = sock.read(&mut chunk).await.unwrap_or(0);
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    let body = &buf[head_end..];
    let kind = headers.get("content-type").map_or("", String::as_str);
    let form: BTreeMap<String, String> = if kind.starts_with("application/x-www-form-urlencoded") { url::form_urlencoded::parse(body).map(|(k, v)| (k.into_owned(), v.into_owned())).collect() } else { BTreeMap::new() };
    let json = if kind.starts_with("application/json") { serde_json::from_slice(body).unwrap_or(Value::Null) } else { Value::Null };
    let bearer = headers.get("authorization").and_then(|a| a.strip_prefix("Bearer ")).unwrap_or("").to_owned();
    assert_eq!(headers.get("user-agent").map(String::as_str), Some("Relay"), "Cloudflare refuses a default User-Agent: Relay names itself");
    let (reply, held) = {
        let mut w = lock(&world);
        w.seen.push(Seen { method: method.clone(), url: url.clone(), bearer, form, json });
        let key = format!("{method} {url}");
        let held = w.held.as_ref().filter(|(prefix, _)| key.starts_with(prefix.as_str())).map(|(_, release)| Arc::clone(release));
        (w.replies.iter_mut().find(|(prefix, q)| key.starts_with(prefix.as_str()) && !q.is_empty()).and_then(|(_, q)| q.pop_front()), held)
    };
    if let Some(release) = held {
        release.notified().await;
    }
    let Some((status, doc)) = reply else { return };
    let text = doc.to_string();
    let out = format!("HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}", text.len());
    let _ = sock.write_all(out.as_bytes()).await;
}

impl Google {
    /// What `METHOD path-prefix` answers next (in order).
    pub fn script(&self, method: &str, prefix: &str, replies: Vec<(u16, Value)>) {
        let key = format!("{method} {prefix}");
        let mut w = lock(&self.world);
        match w.replies.iter_mut().find(|(k, _)| *k == key) {
            Some((_, q)) => q.extend(replies),
            None => w.replies.push((key, replies.into())),
        }
    }

    /// Hold the answer to `METHOD path-prefix` until `notify_one` is called on what this returns.
    pub fn hold(&self, method: &str, prefix: &str) -> Arc<tokio::sync::Notify> {
        let release = Arc::new(tokio::sync::Notify::new());
        lock(&self.world).held = Some((format!("{method} {prefix}"), Arc::clone(&release)));
        release
    }

    pub fn seen(&self) -> Vec<Seen> {
        lock(&self.world).seen.clone()
    }

    pub fn clear_seen(&self) {
        lock(&self.world).seen.clear();
    }

    pub fn endpoints(&self) -> Endpoints {
        let base = format!("http://127.0.0.1:{}", self.port);
        Endpoints {
            api: format!("{base}{API}"),
            device_url: format!("{base}/device/code"),
            token_url: format!("{base}/token"),
            revoke_url: format!("{base}/revoke"),
            cloud: format!("{base}/cloud"),
            min_interval: 0.01,
            plain: true,
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------- what core and others offer
/// The shared stream status: what a stream-watching module published, one entry per source.
#[derive(Default)]
pub struct Streams {
    pub entries: Mutex<BTreeMap<String, StreamEntry>>,
}

impl StreamBoard for Streams {
    fn publish(&self, source: &str, entry: StreamEntry) -> Result<(), &'static str> {
        lock(&self.entries).insert(source.to_owned(), entry);
        Ok(())
    }
    fn clear(&self, source: &str) {
        lock(&self.entries).remove(source);
    }
    fn on_air(&self) -> Option<bool> {
        Some(lock(&self.entries).values().any(|e| e.on_air == Some(true)))
    }
    fn others_on_air(&self, source: &str) -> bool {
        lock(&self.entries).iter().any(|(k, e)| k != source && e.on_air == Some(true))
    }
}

/// What Planning Center offers while it is on (`plan.api`): scripted plans, Publishing channels and episodes, and every link written.
#[derive(Default)]
pub struct FakePlan {
    pub writes: Mutex<Vec<(String, String)>>,
    /// The sentence the next write fails with.
    pub fail: Mutex<Option<String>>,
    /// Plans by service type id.
    pub plans: Mutex<HashMap<String, Vec<Value>>>,
    pub off: AtomicBool,
    pub asked: Mutex<Vec<String>>,
    /// The service type list cannot be read.
    pub no_types: AtomicBool,
}

impl PlanServices for FakePlan {
    fn connected(&self) -> bool {
        !self.off.load(Ordering::Relaxed)
    }
    fn service_types(&self) -> BoxFuture<'_, Result<Value, String>> {
        Box::pin(async {
            if self.no_types.load(Ordering::Relaxed) {
                return Err("Planning Center did not answer.".to_owned());
            }
            Ok(json!([{"id": "671659", "name": "Sunday Morning"}, {"id": "9", "name": "Not followed"}]))
        })
    }
    fn plans_from(&self, service_type: String, _after: i64) -> BoxFuture<'_, Result<Value, String>> {
        Box::pin(async move { Ok(json!(lock(&self.plans).get(&service_type).cloned().unwrap_or_default())) })
    }
    fn channels(&self) -> BoxFuture<'_, Result<Value, String>> {
        Box::pin(async { Ok(json!([{"id": "25769", "name": "Live", "watch_live": true, "url": ""}])) })
    }
    fn episodes(&self, channel_id: String) -> BoxFuture<'_, Result<Value, String>> {
        Box::pin(async move {
            lock(&self.asked).push(channel_id);
            Ok(json!([{"id": "533082", "title": "Sunday Morning", "live_at": null, "url": "", "times": [{"id": "1", "starts_at": 1_794_754_800.0, "video_url": ""}]}]))
        })
    }
    fn set_episode_video(&self, episode_id: String, video_url: String) -> BoxFuture<'_, Result<Value, String>> {
        Box::pin(async move {
            if let Some(e) = lock(&self.fail).clone() {
                return Err(e);
            }
            lock(&self.writes).push((episode_id, video_url));
            Ok(json!([]))
        })
    }
}

/// What a signed-in caller did: (action, summary, target, detail).
pub type Note = (String, String, String, Option<Value>);

#[derive(Default)]
pub struct Board {
    pub notes: Mutex<Vec<Note>>,
    pub records: Mutex<Vec<(String, String, String)>>,
    /// Permissions the caller does not hold.
    pub refuse: Mutex<Vec<&'static str>>,
    /// Permissions of other modules the caller holds.
    pub granted: Mutex<Vec<&'static str>>,
}

impl Authorizer for Board {
    fn require<'a>(&'a self, _r: &'a Parts, permission: &'static str) -> BoxFuture<'a, Result<(), Response>> {
        Box::pin(async move {
            if lock(&self.refuse).contains(&permission) {
                let mut r = Response::new(Body::empty());
                *r.status_mut() = StatusCode::FORBIDDEN;
                return Err(r);
            }
            Ok(())
        })
    }
    fn note<'a>(&'a self, _r: &'a Parts, action: &'a str, summary: &'a str, target: &'a str, detail: Option<Value>) -> BoxFuture<'a, ()> {
        Box::pin(async move { lock(&self.notes).push((action.to_owned(), summary.to_owned(), target.to_owned(), detail)) })
    }
    fn who<'a>(&'a self, _r: &'a Parts) -> BoxFuture<'a, Option<String>> {
        Box::pin(async { Some("Pat Owner".to_owned()) })
    }
    fn caller<'a>(&'a self, _r: &'a Parts) -> BoxFuture<'a, Option<relay_core::access::Caller>> {
        Box::pin(async move {
            let refused = lock(&self.refuse).clone();
            let granted = lock(&self.granted).clone();
            let permissions = ["youtube.view", "youtube.publish", "youtube.manage"].into_iter().chain(granted).filter(|p| !refused.contains(p)).map(str::to_owned).collect();
            Some(relay_core::access::Caller { id: 1, name: "Pat Owner".to_owned(), permissions, ..Default::default() })
        })
    }
    fn record<'a>(&'a self, action: &'a str, summary: &'a str, target: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async move { lock(&self.records).push((action.to_owned(), summary.to_owned(), target.to_owned())) })
    }
}

pub use relay_core::testkit::Store;

// ---------------------------------------------------------------------------------------------------------------- the rig
pub struct Rig {
    pub module: Arc<YouTube>,
    pub host: Host,
    pub store: Arc<Store>,
    pub board: Arc<Board>,
    pub streams: Arc<Streams>,
    pub plan: Arc<FakePlan>,
}

/// Short waits, so a test is not held up by the seconds the real ones are given.
pub fn tuning(g: &Google) -> Tuning {
    Tuning { ends: g.endpoints(), timeout: Duration::from_secs(3), planner_every_s: 3600.0, waits: Waits { step_s: 0.05, ..Waits::default() } }
}

pub async fn rig(g: &Google) -> Rig {
    rig_with(tuning(g)).await
}

pub async fn rig_with(tuning: Tuning) -> Rig {
    let store = Arc::new(Store::default());
    let host = Host::new(Shutdown::new()).with_store(std::sync::Arc::clone(&store) as _);
    let board = Arc::new(Board::default());
    host.set_authorizer(std::sync::Arc::clone(&board) as _);
    let streams = Arc::new(Streams::default());
    host.provide("core", STREAMS, Arc::new(StreamsCap(std::sync::Arc::clone(&streams) as _)));
    let plan = Arc::new(FakePlan::default());
    host.provide("planning_center", PLAN_API, Arc::new(PlanApi(std::sync::Arc::clone(&plan) as _)));
    let module = Arc::new(YouTube::new().with_tuning(tuning));
    relay_core::Module::attach(&*module, &host);
    Rig { module, host, store, board, streams, plan }
}

pub const CLOUD_SCOPE: &str = relay_module_youtube::service::CLOUD_SCOPE;

/// What a connected account looks like in the settings (the tokens, the channel's name and how it was connected).
pub fn account(scope: &str, via: &str) -> String {
    json!({"tokens": {"access_token": "yt-access", "refresh_token": "yt-refresh", "expires_at": now() + 7200.0, "scope": scope, "extra": {}},
           "id": "UCgrace", "name": "Grace Church", "via": via, "connected_at": 1_700_000_000, "connected_by": "owner"})
    .to_string()
}

impl Rig {
    pub fn save(&self, settings: Value) {
        let mut cur = lock(&self.store.0).get("youtube").cloned().unwrap_or_else(|| json!({}));
        for (k, v) in settings.as_object().into_iter().flatten() {
            cur[k] = v.clone();
        }
        self.store.replace("youtube", &cur).expect("saved");
    }

    pub fn saved(&self) -> Value {
        self.store.read("youtube").unwrap_or_default()
    }

    /// The channel is connected, as if Connect had been pressed.
    pub fn connect(&self, scope: &str) {
        self.save(json!({"account": account(scope, "cloud")}));
    }

    pub async fn start(&self) {
        relay_core::Module::start(&*self.module, self.host.clone(), json!({})).await.expect("start");
    }

    pub async fn stop(&self) {
        relay_core::Module::stop(&*self.module).await;
    }

    pub fn health(&self) -> relay_core::Health {
        relay_core::Module::health(&*self.module)
    }

    pub fn service(&self) -> &Arc<relay_module_youtube::service::Service> {
        self.module.service().expect("attached")
    }

    pub fn planner(&self) -> &Arc<relay_module_youtube::schedule::Planner> {
        self.module.planner().expect("attached")
    }

    pub fn entry(&self) -> Option<StreamEntry> {
        lock(&self.streams.entries).get("youtube").cloned()
    }

    /// Who is asking: `admin` holds everything; `operator` cannot manage; `viewer` can only look.
    pub fn as_role(&self, role: &str) {
        *lock(&self.board.refuse) = match role {
            "viewer" => vec!["youtube.manage", "youtube.publish"],
            "operator" => vec!["youtube.manage"],
            _ => vec![],
        };
    }

    pub async fn send(&self, method: Method, uri: &str, body: Option<Value>) -> (StatusCode, Value, String) {
        let mut req = Request::builder().method(method).uri(uri).header("content-type", "application/json").header("host", "relay.local:8443").body(body.map_or_else(Body::empty, |b| Body::from(b.to_string()))).expect("a request");
        req.extensions_mut().insert(Peer([10, 0, 0, 9].into()));
        let res = relay_core::Module::routes(&*self.module).oneshot(req).await.expect("an answer");
        let status = res.status();
        let bytes = res.into_body().collect().await.expect("a body").to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null), String::from_utf8_lossy(&bytes).into_owned())
    }

    pub async fn get(&self, uri: &str) -> (StatusCode, Value, String) {
        self.send(Method::GET, uri, None).await
    }

    pub async fn post(&self, uri: &str, body: Value) -> (StatusCode, Value, String) {
        self.send(Method::POST, uri, Some(body)).await
    }

    pub async fn put(&self, uri: &str, body: Value) -> (StatusCode, Value, String) {
        self.send(Method::PUT, uri, Some(body)).await
    }

    pub fn notes(&self) -> Vec<Note> {
        lock(&self.board.notes).clone()
    }
}

/// Wait up to `seconds` for `pred` to hold, looking often.
pub async fn until(seconds: f64, mut pred: impl FnMut() -> bool) -> bool {
    let end = std::time::Instant::now() + Duration::from_secs_f64(seconds);
    while std::time::Instant::now() < end {
        if pred() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    pred()
}

/// The set of scopes a status lists.
pub fn scopes_of(status: &Value) -> BTreeSet<String> {
    status["scopes"].as_array().into_iter().flatten().filter_map(|s| s.as_str().map(str::to_owned)).collect()
}
