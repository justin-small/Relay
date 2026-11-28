//! Live captions over HTTP (#659), on a real database and a real config.json, with the audio, the socket and the chat model played
//! by the test: what `tests/test_stream.py`, `tests/test_realtime.py` and the Python routes check, through the router the server serves.

use std::collections::VecDeque;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use axum::Router;
use http_body_util::BodyExt;
use relay_auth::{Auth, Cost, NewUser};
use relay_captions::aimodels::Get;
use relay_captions::capture::Consumers;
use relay_captions::clock;
use relay_captions::engine::{Alone, Capture, Captions, Parts};
use relay_captions::recorder::Recorder;
use relay_captions::session::{AudioFeed, Conn, Connect, Incoming, Outgoing, WsRequest};
use relay_captions::transcribe::Backends;
use relay_captions::translate::Chat;
use relay_core::future::BoxFuture;
use relay_core::hub::Hub;
use relay_server::accounts::Accounts;
use relay_server::captions::{assemble, routes, Assemble, ConfigSettings};
use relay_server::forward::Conn as Peer;
use relay_server::pages::Pages;
use serde_json::{json, Value};
use tokio::sync::mpsc;
use tower::ServiceExt;

const LAN: &str = "192.168.1.50:5000";

fn password() -> &'static str {
    static P: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    P.get_or_init(|| format!("{:016x}{:016x}", rand::random::<u64>(), rand::random::<u64>()))
}

struct Mic {
    consumers: Arc<Consumers>,
    open: AtomicBool,
    /// How many times the input was opened, and on which lane last.
    starts: Arc<AtomicUsize>,
    lane: Arc<Mutex<String>>,
}

impl Capture for Mic {
    fn start(&self, lane: &str, _gate: bool) -> Result<(), String> {
        self.starts.fetch_add(1, Ordering::SeqCst);
        *self.lane.lock().unwrap() = lane.to_owned();
        self.open.store(true, Ordering::SeqCst);
        Ok(())
    }
    fn stop(&self) {
        self.open.store(false, Ordering::SeqCst);
    }
    fn status(&self) -> Value {
        json!({"running": self.open.load(Ordering::SeqCst), "level": 0.1, "rms_dbfs": -20.0, "peak_dbfs": -10.0, "clipping": false, "clipped_samples": 0, "speaking": false})
    }
    fn add_consumer(&self) -> (u64, AudioFeed) {
        self.consumers.add()
    }
    fn remove_consumer(&self, id: u64) {
        self.consumers.remove(id);
    }
}

struct Socket {
    events: Mutex<VecDeque<Vec<Value>>>,
}

impl Connect for Socket {
    fn open<'a>(&'a self, _req: &'a WsRequest) -> BoxFuture<'a, Result<Conn, String>> {
        Box::pin(async move {
            let events = self.events.lock().unwrap().pop_front().unwrap_or_default();
            let (out_tx, mut out_rx) = mpsc::channel::<Outgoing>(64);
            let (inc_tx, inc_rx) = mpsc::channel::<Incoming>(64);
            tokio::spawn(async move {
                for e in events {
                    let _ = inc_tx.send(Incoming::Text(e.to_string())).await;
                }
                while out_rx.recv().await.is_some() {}
            });
            Ok(Conn { out: out_tx, inc: inc_rx })
        })
    }
}

struct Model;

impl Chat for Model {
    fn complete<'a>(&'a self, _url: &'a str, _key: &'a str, body: &'a Value) -> BoxFuture<'a, Result<Value, String>> {
        Box::pin(async move {
            let user: Value = serde_json::from_str(body["messages"][1]["content"].as_str().unwrap()).unwrap();
            let code = user["languages"].as_object().unwrap().keys().next().unwrap().clone();
            let text = format!("[{code}] {}", user["text"].as_str().unwrap());
            Ok(json!({"choices": [{"message": {"content": json!({code: text}).to_string()}}]}))
        })
    }
}

/// Vercel's model list, as the gateway answers it, and how many times it was asked.
struct Gateway {
    asked: Arc<AtomicUsize>,
    answer: Mutex<Result<Value, String>>,
}

impl Get for Gateway {
    fn get<'a>(&'a self, url: &'a str) -> BoxFuture<'a, Result<Value, String>> {
        Box::pin(async move {
            assert_eq!(url, "https://ai-gateway.vercel.sh/v1/models");
            self.asked.fetch_add(1, Ordering::SeqCst);
            self.answer.lock().unwrap().clone()
        })
    }
}

struct Site {
    dir: PathBuf,
    starts: Arc<AtomicUsize>,
    lane: Arc<Mutex<String>>,
    asked: Arc<AtomicUsize>,
    gateway: Arc<Gateway>,
    auth: Auth,
    router: Router,
    shutdown: relay_core::Shutdown,
    captions: Arc<Captions>,
}

impl Drop for Site {
    fn drop(&mut self) {
        self.shutdown.trigger();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

struct Reply {
    status: StatusCode,
    body: Vec<u8>,
    headers: axum::http::HeaderMap,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or_else(|_| panic!("not JSON: {}", String::from_utf8_lossy(&self.body)))
    }
}

async fn site(tag: &str, config: Value, events: Vec<Vec<Value>>) -> Site {
    site_with(tag, config, events, false).await
}

/// `sound`: the room's meters are the audio bus's (on a fake sound card), as `--rust-audio` gives them.
async fn site_with(tag: &str, config: Value, events: Vec<Vec<Value>>, sound: bool) -> Site {
    let dir = std::env::temp_dir().join(format!("relay-captions-routes-{tag}-{}-{}", std::process::id(), relay_auth::now().replace(':', "")));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("config.json"), config.to_string()).unwrap();
    let auth = Auth::open(&dir.join("relay.db"), Cost::fast()).await.unwrap();
    let app_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../app");
    let acc = Accounts::new(auth.clone(), Pages::new(&app_dir), dir.join("config.json"));
    let shutdown = relay_core::Shutdown::new();
    let hub = Hub::with(relay_captions::redact::factory(), Box::new(clock::wall));
    let cfg = Arc::new(relay_config::Settings::new(&dir.join("config.json")));
    let settings = Arc::new(ConfigSettings::new(Arc::clone(&cfg), dir.clone()));
    let (starts, lane, asked) = (Arc::new(AtomicUsize::new(0)), Arc::new(Mutex::new(String::new())), Arc::new(AtomicUsize::new(0)));
    let gateway = Arc::new(Gateway {
        asked: Arc::clone(&asked),
        answer: Mutex::new(Ok(json!({"data": [
            {"id": "openai/gpt-6-luna", "name": "GPT 6 Luna", "type": "language", "pricing": {"input": "0.0000001", "output": "0.0000005"}},
            {"id": "openai/gpt-oss", "type": "language", "pricing": {"input": "0", "output": "0"}},
            {"id": "elevenlabs/scribe-v2-realtime", "type": "transcription", "pricing": {"transcription_duration_cost_per_second": 0.0001}},
            {"id": "x/image", "type": "image"},
        ]}))),
    });
    let captions = Captions::new(Parts {
        hub: Arc::clone(&hub),
        settings: settings.clone(),
        capture: Arc::new(Mic { consumers: Consumers::new(), open: AtomicBool::new(false), starts: Arc::clone(&starts), lane: Arc::clone(&lane) }),
        chat: Arc::new(Model),
        connect: Arc::new(Socket { events: Mutex::new(events.into()) }),
        outside: Arc::new(Alone),
        backends: Backends::builtin(),
        recorder: Recorder::new(clock::wall, clock::relay_zone),
    });
    let sound = if sound {
        sqlx::raw_sql("create table gear (id integer primary key)").execute(auth.pool()).await.unwrap();
        sqlx::raw_sql(include_str!("../../../app/migrations/0014_channels.sql")).execute(auth.pool()).await.unwrap();
        sqlx::raw_sql(include_str!("../../../app/migrations/0015_routes.sql")).execute(auth.pool()).await.unwrap();
        let store = Arc::new(relay_server::audio::ConfigStore(Arc::clone(&cfg)));
        let channels = relay_audio::Channels::new(auth.pool().clone());
        let routing = relay_audio::Routing::new(channels.clone(), auth.pool().clone());
        let bus = relay_audio::AudioBus::new(relay_audio::Backing::fake(), store.clone(), channels, routing);
        Some(relay_audio::Metering::new(bus, store))
    } else {
        None
    };
    if let Some(m) = &sound {
        m.register_source("osm", "Open Sound Meter").await;
        m.publish("osm", &json!({"a_fast": 70.5, "leq_a": 68}));
    }
    let api = assemble(Assemble { acc, captions: Arc::clone(&captions), hub, config: cfg, settings, show: None, sound, upstream: None, shutdown: shutdown.clone(), registry: None, app: None, fetch: gateway.clone() });
    Site { dir, starts, lane, asked, gateway, auth, router: routes(api), shutdown, captions }
}

impl Site {
    async fn raw(&self, method: Method, uri: &str, cookie: &str, secure: bool, body: Option<Value>) -> axum::http::Response<Body> {
        let mut req = Request::builder().method(method).uri(uri);
        if !cookie.is_empty() {
            req = req.header("cookie", cookie);
        }
        let body = match body {
            Some(b) => {
                req = req.header(header::CONTENT_TYPE, "application/json");
                Body::from(b.to_string())
            }
            None => Body::empty(),
        };
        let mut req = req.body(body).unwrap();
        req.extensions_mut().insert(Peer { peer: LAN.parse::<SocketAddr>().unwrap(), local_port: if secure { 8443 } else { 8000 }, secure });
        self.router.clone().oneshot(req).await.unwrap()
    }

    async fn send(&self, method: Method, uri: &str, cookie: &str, secure: bool, body: Option<Value>) -> Reply {
        let (parts, body) = self.raw(method, uri, cookie, secure, body).await.into_parts();
        Reply { status: parts.status, headers: parts.headers, body: body.collect().await.unwrap().to_bytes().to_vec() }
    }

    async fn viewer(&self, uri: &str) -> Reply {
        self.send(Method::GET, uri, "", false, None).await
    }

    async fn admin(&self, method: Method, uri: &str, cookie: &str, body: Option<Value>) -> Reply {
        self.send(method, uri, cookie, true, body).await
    }

    async fn cookie(&self, username: &str, role: &str) -> String {
        let user = self.auth.create_user(NewUser { username, name: username, role, password: password(), temporary: false }, None).await.unwrap();
        format!("relay_admin={}", self.auth.start_session(&user, "password", None, "").await.unwrap().token)
    }

    async fn audited(&self, kind: &str) -> Vec<String> {
        let found = self.auth.search_audit(relay_auth::Search { kind: Some(kind), ..Default::default() }).await.unwrap();
        found.entries.iter().map(|e| e.action.clone()).collect()
    }
}

/// SSE frames off a stream until `done` says it has what it wants.
async fn read_frames(resp: axum::http::Response<Body>, mut done: impl FnMut(&[Value]) -> bool) -> Vec<Value> {
    let mut body = resp.into_body();
    let (mut text, mut out) = (String::new(), Vec::new());
    while !done(&out) {
        let chunk = tokio::time::timeout(Duration::from_secs(5), body.frame()).await.expect("a frame arrives").expect("the stream is open").unwrap();
        if let Some(data) = chunk.data_ref() {
            text.push_str(&String::from_utf8_lossy(data));
        }
        while let Some(end) = text.find("\n\n") {
            let frame: String = text.drain(..end + 2).collect();
            if let Some(json) = frame.lines().find_map(|l| l.strip_prefix("data: ")) {
                out.push(serde_json::from_str(json).unwrap());
            }
        }
    }
    out
}

fn config(dir_recording: bool) -> Value {
    json!({
        "vercel_api_key": "vk",
        "source_language": "ENGLISH",
        "targets": {"SPANISH": {"enabled": true}},
        "audio_lane": "1",
        "realtime": {"backend": "scribe"},
        "recording": {"enabled": dir_recording, "keep_runs": 5},
    })
}

fn say(text: &str) -> Vec<Value> {
    vec![json!({"type": "transcript-final", "text": text})]
}

async fn until(what: &str, mut ok: impl FnMut() -> bool) {
    for _ in 0..500 {
        if ok() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("never: {what}");
}

#[tokio::test]
async fn start_and_stop_need_the_right_role_and_are_audited() {
    let s = site("auth", config(false), vec![]).await;
    assert_eq!(s.admin(Method::POST, "/api/admin/start", "", None).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(s.admin(Method::GET, "/api/admin/status", "", None).await.status, StatusCode::UNAUTHORIZED);
    let viewer = s.cookie("view1", "viewer").await;
    assert_eq!(s.admin(Method::GET, "/api/admin/status", &viewer, None).await.status, StatusCode::OK, "a viewer may look");
    assert_eq!(s.admin(Method::POST, "/api/admin/start", &viewer, None).await.status, StatusCode::FORBIDDEN);
    let op = s.cookie("pat", "admin").await;
    let started = s.admin(Method::POST, "/api/admin/start", &op, None).await;
    assert_eq!(started.status, StatusCode::OK);
    let body = started.json();
    assert_eq!((body["running"].clone(), body["captions_running"].clone(), body["backend"]["id"].clone()), (json!(true), json!(true), json!("scribe")));
    assert_eq!(s.audited("session.start").await, ["session.start"]);
    let status = s.admin(Method::GET, "/api/admin/status", &viewer, None).await.json();
    assert_eq!(status["audio"]["running"], true);
    let stopped = s.admin(Method::POST, "/api/admin/stop", &op, None).await.json();
    assert_eq!((stopped["running"].clone(), stopped["captions_running"].clone()), (json!(false), json!(false)));
    assert_eq!(s.audited("session.stop").await, ["session.stop"]);
}

#[tokio::test]
async fn a_refused_start_is_a_400_with_the_sentence_that_names_the_key() {
    let mut cfg = config(false);
    cfg["vercel_api_key"] = json!("");
    let s = site("refused", cfg, vec![]).await;
    let op = s.cookie("pat", "admin").await;
    let r = s.admin(Method::POST, "/api/admin/start", &op, None).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    let body = r.json();
    assert!(body["error"].as_str().unwrap().starts_with("No Vercel AI Gateway API key set."), "{body}");
    assert_eq!(body["running"], false, "the status rides along");
    assert!(s.audited("session.start").await.is_empty(), "a refused press is not a change");
}

#[tokio::test]
async fn a_caption_line_reaches_the_viewers_in_both_languages_over_the_stream() {
    let s = site("feeds", config(false), vec![say("Good morning.")]).await;
    let op = s.cookie("pat", "admin").await;
    // Open the feeds first, so the line arrives as it is published, not as history.
    let source = s.raw(Method::GET, "/stream?stream=transcription", "", false, None).await;
    let spanish = s.raw(Method::GET, "/stream?stream=translation&lang=spanish", "", false, None).await;
    assert_eq!(s.admin(Method::POST, "/api/admin/start", &op, None).await.status, StatusCode::OK);
    let got = read_frames(source, |f| f.iter().any(|m| m["final"] == true)).await;
    assert_eq!(got[0]["type"], "snapshot");
    assert_eq!(got.iter().find(|m| m["final"] == true).unwrap()["text"], "Good morning.");
    let got = read_frames(spanish, |f| f.iter().any(|m| m["final"] == true)).await;
    assert_eq!(got.iter().find(|m| m["final"] == true).unwrap()["text"], "[es] Good morning.");
    assert_eq!(s.viewer("/stream?stream=translation&lang=klingon").await.status, StatusCode::BAD_REQUEST);
    assert_eq!(s.viewer("/stream?stream=nothing").await.status, StatusCode::BAD_REQUEST);
    s.captions.stop().await;
}

#[tokio::test]
async fn the_picker_lists_only_what_is_live_and_the_operator_switches_targets() {
    let s = site("targets", config(false), vec![]).await;
    let op = s.cookie("pat", "admin").await;
    let before = s.viewer("/api/targets").await.json();
    assert!(before.get("type").is_none());
    assert_eq!((before["live"].clone(), before["running"].clone()), (json!([]), json!(false)), "nothing is live until Start");
    s.admin(Method::POST, "/api/admin/start", &op, None).await;
    let live = s.viewer("/api/targets").await.json();
    assert_eq!(live["live"][0]["target"], "SPANISH");
    assert_eq!(live["running"], true);
    let r = s.admin(Method::POST, "/api/admin/target/french", &op, Some(json!({"enabled": true}))).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(s.viewer("/api/targets").await.json()["live"].as_array().unwrap().len(), 2);
    assert_eq!(s.admin(Method::POST, "/api/admin/target/klingon", &op, Some(json!({"enabled": true}))).await.status, StatusCode::NOT_FOUND);
    assert_eq!(s.admin(Method::POST, "/api/admin/target/french", &op, Some(json!([1]))).await.status, StatusCode::UNPROCESSABLE_ENTITY);
    let viewer = s.cookie("view1", "viewer").await;
    assert_eq!(s.admin(Method::POST, "/api/admin/target/french", &viewer, Some(json!({"enabled": false}))).await.status, StatusCode::FORBIDDEN);
    assert_eq!(s.audited("session.target").await, ["session.target"]);
    let saved: Value = serde_json::from_str(&std::fs::read_to_string(s.dir.join("config.json")).unwrap()).unwrap();
    assert_eq!(saved["targets"]["FRENCH"]["enabled"], true, "saved to config.json");
    s.captions.stop().await;
}

#[tokio::test]
async fn a_recorded_run_is_listed_downloaded_and_deleted() {
    let s = site("recordings", config(true), vec![say("Welcome home.")]).await;
    let op = s.cookie("pat", "admin").await;
    s.admin(Method::POST, "/api/admin/start", &op, None).await;
    let listed = || async { s.admin(Method::GET, "/api/admin/recordings", &op, None).await.json() };
    let mut run = String::new();
    until("two lines recorded", || {
        let runs = s.captions.recorder().lock().unwrap().list_runs();
        run = runs.first().and_then(|r| r["run_id"].as_str()).unwrap_or("").to_owned();
        runs.first().is_some_and(|r| r["lines"] == 2)
    })
    .await;
    let list = listed().await;
    assert_eq!((list["enabled"].clone(), list["keep_runs"].clone()), (json!(true), json!(5)));
    assert_eq!(list["runs"][0]["recording"], true);
    assert_eq!(s.admin(Method::DELETE, &format!("/api/admin/recordings/{run}"), &op, None).await.status, StatusCode::CONFLICT, "the run being written is refused");
    s.admin(Method::POST, "/api/admin/stop", &op, None).await;

    let one = s.admin(Method::GET, &format!("/api/admin/recordings/{run}"), &op, None).await.json();
    assert_eq!(one["run"]["lines"], 2);
    let names: Vec<&str> = one["files"].as_array().unwrap().iter().map(|f| f["name"].as_str().unwrap()).collect();
    assert!(names.contains(&"transcript-ENGLISH.txt") && names.contains(&"pairs-SPANISH.jsonl") && names.contains(&"manifest.txt"), "{names:?}");

    let zip = s.admin(Method::GET, &format!("/api/admin/recordings/{run}/export.zip"), &op, None).await;
    assert_eq!((zip.status, &zip.body[..2]), (StatusCode::OK, &b"PK"[..]));
    assert_eq!(zip.headers[header::CONTENT_TYPE], "application/zip");
    assert_eq!(zip.headers[header::CONTENT_DISPOSITION], format!("attachment; filename=\"relay-{run}.zip\""));
    let file = s.admin(Method::GET, &format!("/api/admin/recordings/{run}/file/transcript-ENGLISH.txt"), &op, None).await;
    assert_eq!(file.status, StatusCode::OK);
    assert!(String::from_utf8_lossy(&file.body).contains("Welcome home."));
    assert_eq!(file.headers[header::CONTENT_TYPE], "text/plain; charset=utf-8");
    assert_eq!(s.admin(Method::GET, &format!("/api/admin/recordings/{run}/file/nope.txt"), &op, None).await.status, StatusCode::NOT_FOUND);
    assert_eq!(s.admin(Method::GET, "/api/admin/recordings/..%2Fetc", &op, None).await.status, StatusCode::NOT_FOUND, "a request path is never a file path");
    assert_eq!(s.admin(Method::GET, "/api/admin/recordings/20260101-000000", &op, None).await.status, StatusCode::NOT_FOUND);

    let viewer = s.cookie("view1", "viewer").await;
    assert_eq!(s.admin(Method::GET, &format!("/api/admin/recordings/{run}"), &viewer, None).await.status, StatusCode::FORBIDDEN, "reading a transcript is the operator's");
    let operator = s.cookie("olly", "operator").await;
    assert_eq!(s.admin(Method::GET, &format!("/api/admin/recordings/{run}"), &operator, None).await.status, StatusCode::OK);
    assert_eq!(s.admin(Method::DELETE, &format!("/api/admin/recordings/{run}"), &operator, None).await.status, StatusCode::FORBIDDEN, "deleting is the admin's");
    let gone = s.admin(Method::DELETE, &format!("/api/admin/recordings/{run}"), &op, None).await;
    assert_eq!((gone.status, gone.json()["deleted"].clone(), gone.json()["runs"].clone()), (StatusCode::OK, json!(run), json!([])));
    assert_eq!(s.audited("recordings.delete").await, ["recordings.delete"]);
}

#[tokio::test]
async fn the_admin_status_stream_opens_with_the_status_then_the_meter() {
    let s = site("adminstream", config(false), vec![]).await;
    assert_eq!(s.admin(Method::GET, "/api/admin/status/stream", "", None).await.status, StatusCode::UNAUTHORIZED);
    let op = s.cookie("pat", "admin").await;
    let resp = s.raw(Method::GET, "/api/admin/status/stream", &op, true, None).await;
    assert_eq!(resp.status(), StatusCode::OK);
    let got = read_frames(resp, |f| f.len() >= 3).await;
    assert_eq!(got[0]["running"], false);
    assert!(got[0].get("blocklist_max").is_some(), "the first frame is the whole status");
    assert_eq!(got[1]["type"], "panels");
    assert_eq!(got[2]["type"], "alerts");
}

#[tokio::test]
async fn the_status_feed_carries_the_rooms_meters_only_when_asked() {
    let s = site_with("sound", config(false), vec![], true).await;
    let with = s.raw(Method::GET, "/stream?stream=status&sound=1", "", false, None).await;
    assert_eq!(with.status(), StatusCode::OK);
    let got = read_frames(with, |f| !f.is_empty()).await;
    assert_eq!(got[0]["type"], "status");
    assert_eq!(got[0]["sound"]["sources"]["osm"]["a_fast"], 70.5, "the reading a tool published is in the sound block");
    let without = s.raw(Method::GET, "/stream?stream=status", "", false, None).await;
    let got = read_frames(without, |f| !f.is_empty()).await;
    assert!(got[0].get("sound").is_none(), "a panel that did not ask gets no sound block");
}

// ---------------------------------------------------------------- the settings routes (#724)

fn saved(s: &Site) -> Value {
    serde_json::from_str(&std::fs::read_to_string(s.dir.join("config.json")).unwrap()).unwrap()
}

#[tokio::test]
async fn a_field_the_role_may_not_change_refuses_the_whole_request() {
    let s = site("cfgperm", config(false), vec![]).await;
    assert_eq!(s.admin(Method::POST, "/api/admin/config", "", Some(json!({"history_lines": 10}))).await.status, StatusCode::UNAUTHORIZED);
    let viewer = s.cookie("view1", "viewer").await;
    let r = s.admin(Method::POST, "/api/admin/config", &viewer, Some(json!({"history_lines": 10}))).await;
    assert_eq!((r.status, r.json()["detail"].clone()), (StatusCode::FORBIDDEN, json!("Not allowed")));
    let admin = s.cookie("pat", "admin").await;
    // An admin may change settings but not credentials: the key refuses the history lines with it.
    let r = s.admin(Method::POST, "/api/admin/config", &admin, Some(json!({"history_lines": 10, "openai_api_key": "sk-new"}))).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    assert_eq!(saved(&s)["history_lines"], json!(40), "nothing is half saved");
    assert_eq!(saved(&s)["openai_api_key"].as_str().unwrap_or(""), "", "the key was not saved");
    assert_eq!(s.admin(Method::POST, "/api/admin/config", &admin, Some(json!([1]))).await.status, StatusCode::UNPROCESSABLE_ENTITY);
    let owner = s.cookie("olive", "owner").await;
    let r = s.admin(Method::POST, "/api/admin/config", &owner, Some(json!({"history_lines": 10, "openai_api_key": "  sk-new1234  "}))).await;
    assert_eq!(r.status, StatusCode::OK, "{}", String::from_utf8_lossy(&r.body));
    let body = r.json();
    assert_eq!((body["config"]["history_lines"].clone(), body["config"]["openai_api_key_set"].clone(), body["config"]["openai_api_key_hint"].clone()), (json!(10), json!(true), json!("…1234")));
    assert!(body["config"].get("openai_api_key").is_none() && body["config"].get("backup_key").is_none(), "no secret is sent back");
    assert_eq!(body["status"]["running"], false);
    assert_eq!(s.audited("settings.change").await, ["settings.change"]);
    let entry = s.auth.search_audit(relay_auth::Search { kind: Some("settings.change"), ..Default::default() }).await.unwrap().entries.remove(0);
    assert_eq!(entry.summary, "Changed settings: history_lines, openai_api_key", "the names of the fields, never their values");
}

#[tokio::test]
async fn a_bad_zone_or_a_short_passphrase_is_a_400_with_the_sentence_and_saves_nothing() {
    let s = site("cfgbad", config(false), vec![]).await;
    let owner = s.cookie("olive", "owner").await;
    let r = s.admin(Method::POST, "/api/admin/config", &owner, Some(json!({"history_lines": 9, "timezone": "Europe/Paris"}))).await;
    assert_eq!((r.status, r.json()["detail"].clone()), (StatusCode::BAD_REQUEST, json!("Pick a US time zone.")));
    let r = s.admin(Method::POST, "/api/admin/config", &owner, Some(json!({"history_lines": 9, "backup_passphrase": "short"}))).await;
    assert_eq!((r.status, r.json()["detail"].clone()), (StatusCode::BAD_REQUEST, json!("The backup passphrase needs at least 10 characters.")));
    assert_eq!(saved(&s)["history_lines"], json!(40));
    let r = s.admin(Method::POST, "/api/admin/config", &owner, Some(json!({"timezone": "America/Chicago", "backup_passphrase": "a long enough phrase"}))).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.json()["config"]["timezone"], "America/Chicago");
    assert_eq!(r.json()["config"]["backup_passphrase_set"], true);
    // Only the key derived from it is kept, never the passphrase.
    assert!(!std::fs::read_to_string(s.dir.join("config.json")).unwrap().contains("a long enough phrase"));
    assert!(!saved(&s)["backup_key"].as_str().unwrap_or("").is_empty());
    let r = s.admin(Method::POST, "/api/admin/config", &owner, Some(json!({"backup_passphrase": ""}))).await;
    assert_eq!(r.json()["config"]["backup_passphrase_set"], false, "an empty passphrase removes it");
}

#[tokio::test]
async fn a_changed_lane_language_or_realtime_setting_restarts_a_running_session_at_once() {
    let s = site("cfgrestart", config(false), vec![]).await;
    let admin = s.cookie("pat", "admin").await;
    // Not running: saved, and nothing is opened.
    let r = s.admin(Method::POST, "/api/admin/config", &admin, Some(json!({"audio_lane": "3"}))).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(s.starts.load(Ordering::SeqCst), 0, "no session is opened by a save");
    s.admin(Method::POST, "/api/admin/start", &admin, None).await;
    assert_eq!((s.starts.load(Ordering::SeqCst), s.lane.lock().unwrap().clone()), (1, "3".to_owned()));
    let r = s.admin(Method::POST, "/api/admin/config", &admin, Some(json!({"audio_lane": "5"}))).await;
    assert_eq!(r.json()["status"]["running"], true, "the answer is the status after the restart");
    assert_eq!((s.starts.load(Ordering::SeqCst), s.lane.lock().unwrap().clone()), (2, "5".to_owned()));
    s.admin(Method::POST, "/api/admin/config", &admin, Some(json!({"realtime": {"segment_idle_s": 2.5}}))).await;
    assert_eq!(s.starts.load(Ordering::SeqCst), 3, "a realtime setting restarts too");
    s.admin(Method::POST, "/api/admin/config", &admin, Some(json!({"history_lines": 12}))).await;
    assert_eq!(s.starts.load(Ordering::SeqCst), 3, "a setting that does not touch the audio path leaves the session alone");
    s.captions.stop().await;
}

#[tokio::test]
async fn a_changed_ai_model_or_key_moves_the_translator_only_and_stream_captions_follows_the_switch() {
    let s = site("cfgai", config(false), vec![]).await;
    let admin = s.cookie("pat", "admin").await;
    let owner = s.cookie("olive", "owner").await;
    s.admin(Method::POST, "/api/admin/start", &admin, None).await;
    let status = s.admin(Method::GET, "/api/admin/status", &admin, None).await.json();
    assert_eq!((status["translation"]["provider"].clone(), status["translation"]["model"].clone()), (json!("vercel"), json!("openai/gpt-6-luna")));
    let r = s.admin(Method::POST, "/api/admin/config", &admin, Some(json!({"ai": {"tasks": {"translation": {"provider": "vercel", "model": "openai/gpt-oss"}}}}))).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.json()["status"]["translation"]["model"], "openai/gpt-oss", "the running translator is on the new model");
    assert_eq!(s.starts.load(Ordering::SeqCst), 1, "the session is not restarted for a model");
    let r = s.admin(Method::POST, "/api/admin/config", &owner, Some(json!({"ai": {"tasks": {"translation": {"provider": "openai", "openai_model": "gpt-6-luna"}}}, "openai_api_key": "sk-abc"}))).await;
    assert_eq!(r.json()["status"]["translation"]["provider"], "openai");
    assert_eq!(s.starts.load(Ordering::SeqCst), 1);
    // The stream's own switch: captions are a part of the stream, and the setting follows at once.
    s.admin(Method::POST, "/api/admin/config", &admin, Some(json!({"stream_captions": false}))).await;
    assert_eq!(s.admin(Method::GET, "/api/admin/status", &admin, None).await.json()["captions_running"], false);
    assert_eq!(saved(&s)["stream_captions"], false);
    s.admin(Method::POST, "/api/admin/config", &admin, Some(json!({"stream_captions": true}))).await;
    assert_eq!(s.admin(Method::GET, "/api/admin/status", &admin, None).await.json()["captions_running"], true);
    s.captions.stop().await;
}

#[tokio::test]
async fn the_blocklist_is_written_applied_and_reported_at_once() {
    let s = site("cfgblock", config(false), vec![say("Oh darn it.")]).await;
    let admin = s.cookie("pat", "admin").await;
    let viewer = s.cookie("view1", "viewer").await;
    let r = s.admin(Method::POST, "/api/admin/config", &viewer, Some(json!({"blocklist": "darn"}))).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    let r = s.admin(Method::POST, "/api/admin/config", &admin, Some(json!({"blocklist": "darn, Darn\n  heck  \n\n"}))).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.json()["blocklist_report"], json!({"terms": 2, "duplicates": 1, "dropped": 0, "max_terms": 1000}));
    assert_eq!(std::fs::read_to_string(s.dir.join("blocklist.txt")).unwrap().lines().filter(|l| !l.starts_with('#')).collect::<Vec<_>>(), ["darn", "heck"]);
    assert_eq!(s.admin(Method::GET, "/api/admin/status", &admin, None).await.json()["blocklist_max"], 1000);
    assert!(r.json().get("config").is_some());
    // The first line the viewers read already has it.
    let source = s.raw(Method::GET, "/stream?stream=transcription", "", false, None).await;
    s.admin(Method::POST, "/api/admin/start", &admin, None).await;
    let got = read_frames(source, |f| f.iter().any(|m| m["final"] == true)).await;
    let line = got.iter().find(|m| m["final"] == true).unwrap()["text"].as_str().unwrap().to_owned();
    assert!(!line.contains("darn"), "{line}");
    let r = s.admin(Method::POST, "/api/admin/config", &admin, Some(json!({"blocklist": ["one", "two"]}))).await;
    assert_eq!(r.json()["blocklist_report"]["terms"], 2, "a list is taken as it is");
    assert_eq!(s.admin(Method::POST, "/api/admin/config", &admin, Some(json!({"blocklist": 5}))).await.status, StatusCode::UNPROCESSABLE_ENTITY);
    s.captions.stop().await;
}

#[tokio::test]
async fn the_ai_page_lists_each_task_the_backends_and_which_keys_are_saved() {
    let s = site("aipage", config(false), vec![]).await;
    assert_eq!(s.admin(Method::GET, "/api/admin/ai", "", None).await.status, StatusCode::UNAUTHORIZED);
    let viewer = s.cookie("view1", "viewer").await;
    assert_eq!(s.admin(Method::GET, "/api/admin/ai", &viewer, None).await.status, StatusCode::FORBIDDEN);
    let admin = s.cookie("pat", "admin").await;
    let page = s.admin(Method::GET, "/api/admin/ai", &admin, None).await.json();
    let tasks = page["tasks"].as_array().unwrap();
    assert_eq!(tasks.iter().map(|t| t["id"].as_str().unwrap()).collect::<Vec<_>>(), ["translation", "command_center", "summaries", "speech"]);
    assert_eq!((tasks[0]["label"].clone(), tasks[0]["kind"].clone(), tasks[0]["running_provider"].clone(), tasks[0]["has_key"].clone()), (json!("Translation"), json!("language"), json!("vercel"), json!(true)));
    assert_eq!(page["keys"], json!({"vercel": true, "openai": false}));
    let t = &page["transcription"];
    assert_eq!((t["backend"].clone(), t["running"].clone(), t["warning"].clone()), (json!("scribe"), json!("scribe"), Value::Null));
    assert_eq!(t["backends"].as_array().unwrap().iter().map(|b| (b["id"].as_str().unwrap(), b["available"].as_bool().unwrap())).collect::<Vec<_>>(), [("scribe", true), ("openai", false)]);
    assert_eq!(t["openai_model"], relay_config::settings::defaults()["realtime"]["transcribe_model"]);
}

#[tokio::test]
async fn the_model_list_is_trimmed_priced_cached_and_refreshed_on_request() {
    let s = site("aimodels", config(false), vec![]).await;
    let viewer = s.cookie("view1", "viewer").await;
    assert_eq!(s.admin(Method::GET, "/api/admin/ai/models", &viewer, None).await.status, StatusCode::FORBIDDEN);
    let admin = s.cookie("pat", "admin").await;
    let list = s.admin(Method::GET, "/api/admin/ai/models", &admin, None).await.json();
    assert_eq!(list["error"], Value::Null);
    let models = list["models"].as_array().unwrap();
    assert_eq!(models.iter().map(|m| m["id"].as_str().unwrap()).collect::<Vec<_>>(), ["openai/gpt-oss", "openai/gpt-6-luna", "elevenlabs/scribe-v2-realtime"], "language first, free first, no image model");
    assert_eq!((models[0]["price"].clone(), models[0]["free"].clone()), (json!("free"), json!(true)));
    assert_eq!(models[1]["price"], "$0.10 in, $0.50 out per 1M tokens");
    assert_eq!((models[2]["price"].clone(), models[2]["streaming"].clone()), (json!("$0.36 per hour of audio"), json!(true)));
    s.admin(Method::GET, "/api/admin/ai/models", &admin, None).await;
    assert_eq!(s.asked.load(Ordering::SeqCst), 1, "kept for an hour");
    s.admin(Method::GET, "/api/admin/ai/models?refresh=true", &admin, None).await;
    assert_eq!(s.asked.load(Ordering::SeqCst), 2);
    assert_eq!(s.admin(Method::GET, "/api/admin/ai/models?refresh=maybe", &admin, None).await.status, StatusCode::UNPROCESSABLE_ENTITY);
    // A failed fetch keeps the last list and says so.
    *s.gateway.answer.lock().unwrap() = Err("The server did not answer.".to_owned());
    let list = s.admin(Method::GET, "/api/admin/ai/models?refresh=1", &admin, None).await.json();
    assert_eq!(list["models"].as_array().unwrap().len(), 3);
    assert_eq!(list["error"], "Vercel's model list could not be read, so only the saved models are offered.");
}
