#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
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
use relay_captions::offline::Offline;
use relay_captions::capture::Consumers;
use relay_captions::clock;
use relay_captions::engine::{Capture, Captions, Parts};
use relay_captions::recorder::Recorder;
use relay_captions::session::{AudioFeed, Conn, Connect, Incoming, Outgoing, WsRequest};
use relay_captions::transcribe::Backends;
use relay_captions::translate::Chat;
use relay_core::future::BoxFuture;
use relay_core::hub::Hub;
use relay_server::accounts::Accounts;
use relay_server::captions::{assemble, routes, Assemble, ConfigSettings};
use relay_server::pages::Pages;
use relay_server::serve::Conn as Peer;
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
        lane.clone_into(&mut self.lane.lock().unwrap());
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
            if url == "https://openrouter.ai/api/v1/models?output_modalities=all" {
                return Ok(json!({"data": [{"id": "openai/gpt-6-luna", "architecture": {"output_modalities": ["text"]}, "pricing": {"prompt": "0.0000001", "completion": "0.0000005"}}]}));
            }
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
    api: relay_server::captions::Api,
    shutdown: relay_core::Shutdown,
    captions: Arc<Captions>,
    scheduler: Arc<relay_server::scheduler::Scheduler>,
    settings: Arc<ConfigSettings>,
    /// The lane a second building's microphone was opened on.
    other_lane: Arc<Mutex<String>>,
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

/// `sound`: the room's meters are the audio bus's (on a fake sound card), as a running server has them.
async fn site_with(tag: &str, config: Value, events: Vec<Vec<Value>>, sound: bool) -> Site {
    site_in(tag, config, events, sound, false).await
}

/// `campus`: the server's own buildings list is followed, so a building after the first has an engine of its own.
async fn site_in(tag: &str, config: Value, events: Vec<Vec<Value>>, sound: bool, campus: bool) -> Site {
    let dir = std::env::temp_dir().join(format!("relay-captions-routes-{tag}-{}-{}", std::process::id(), relay_auth::now().replace(':', "")));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("config.json"), config.to_string()).unwrap();
    // A blocklist an earlier run left behind, for a test that boots onto one.
    if let Some(words) = config["test_blocklist_file"].as_str() {
        std::fs::write(dir.join("blocklist.txt"), words).unwrap();
    }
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
    let outside = relay_server::captions::ServerOutside::new(None, None);
    let captions = Captions::new(Parts {
        hub: Arc::clone(&hub),
        settings: std::sync::Arc::clone(&settings) as _,
        capture: Arc::new(Mic { consumers: Consumers::new(), open: AtomicBool::new(false), starts: Arc::clone(&starts), lane: Arc::clone(&lane) }),
        chat: Arc::new(Model),
        connect: Arc::new(Socket { events: Mutex::new(events.into()) }),
        outside: std::sync::Arc::clone(&outside) as _,
        backends: Backends::builtin(),
        recorder: Recorder::new(clock::wall, clock::relay_zone),
    });
    let sound = if sound {
        let store = Arc::new(relay_server::audio::ConfigStore(Arc::clone(&cfg)));
        let channels = relay_audio::Channels::new(auth.pool().clone());
        let routing = relay_audio::Routing::new(std::sync::Arc::clone(&channels), auth.pool().clone());
        let bus = relay_audio::AudioBus::new(relay_audio::Backing::fake(), std::sync::Arc::clone(&store) as _, channels, routing);
        bus.save(&json!({"lanes": [{"lane": 1, "name": "Mic", "source": "portaudio", "device": "Fake Mic", "channel": "mix"}], "outputs": []})).await.unwrap();
        Some(relay_audio::Metering::new(bus, store))
    } else {
        None
    };
    if let Some(m) = &sound {
        m.save(&json!({"meters": [{"id": "m1", "name": "Room", "lane": 1}, {"id": "m2", "name": "Spare", "lane": 1, "enabled": false}]})).await.unwrap();
        let end = std::time::Instant::now() + Duration::from_secs(5);
        while !m.snapshot("m1").is_some_and(|s| s["state"] == "ok") {
            assert!(std::time::Instant::now() < end, "the meter hears its lane");
            tokio::time::sleep(Duration::from_millis(10)).await; // allow-sleep: polls until the meter hears the fake mic
        }
        m.register_source("osm", "Open Sound Meter").await;
        m.publish("osm", &json!({"a_fast": 70.5, "leq_a": 68}));
    }
    let other_lane = Arc::new(Mutex::new(String::new()));
    let (host, buildings) = if campus {
        let host = relay_core::Host::new(shutdown.clone());
        host.provide("core", relay_core::screens::BUILDINGS, Arc::new(relay_core::screens::BuildingsCap(Arc::new(relay_show::org::Org::new(auth.pool().clone())))));
        let lane = Arc::clone(&other_lane);
        let make: relay_server::campus::Maker = Arc::new(move |settings, outside| {
            Captions::new(Parts {
                hub: Hub::with(relay_captions::redact::factory(), Box::new(clock::wall)),
                settings,
                capture: Arc::new(Mic { consumers: Consumers::new(), open: AtomicBool::new(false), starts: Arc::default(), lane: Arc::clone(&lane) }),
                chat: Arc::new(Model),
                connect: Arc::new(Socket { events: Mutex::new(vec![say("In the second room")].into()) }),
                outside,
                backends: Backends::builtin(),
                recorder: Recorder::new(clock::wall, clock::relay_zone),
            })
        });
        (Some(host), Some(make))
    } else {
        (None, None)
    };
    let api = assemble(Assemble { offline: Arc::new(Offline::new(relay_core::Net::unrouted(), std::env::temp_dir().join("relay-no-offline"), Arc::new(relay_captions::net::WebSockets::new(relay_core::Net::unrouted())))), acc, captions: Arc::clone(&captions), hub, config: cfg, settings: Arc::clone(&settings), show: None, sound, shutdown: shutdown.clone(), registry: None, host, fetch: std::sync::Arc::clone(&gateway) as _, buildings });
    let scheduler = Arc::clone(&api.scheduler);
    outside.set_scheduler(Arc::clone(&scheduler));
    Site { api: Arc::clone(&api), dir, starts, lane, asked, gateway, auth, router: relay_server::viewer::routes(relay_server::viewer::Viewer { api: Arc::clone(&api), alerts: None, admin_port: Arc::new(std::sync::atomic::AtomicU16::new(8443)) }).merge(routes(api)), shutdown, captions, scheduler, settings, other_lane }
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

/// The signage app's list of feeds scrolls, so it is not cut to what a panel holds.
#[tokio::test]
async fn the_whole_list_of_feeds_is_there_for_who_asks_for_it() {
    use relay_core::caps::{PanelScreens, PANEL_SCREENS};
    let s = site_in("whole", config(false), vec![], false, true).await;
    let host = s.api.host.as_ref().unwrap();
    host.provide("demo", PANEL_SCREENS, Arc::new(PanelScreens(Box::new(|| (1..=20).map(|n| (n, format!("Screen {n}"))).collect()))));
    let count = |t: &Value| t["signage"].as_array().map_or(0, Vec::len);
    assert!(count(&s.viewer("/api/targets").await.json()) <= 8);
    let whole = s.viewer("/api/targets?whole=1").await.json();
    assert_eq!((count(&whole), &whole["signage"][19]), (20, &json!({"screen": 20, "name": "Screen 20"})));
}

/// A panel pairs with a sound desk over HTTPS (#1276), so the desks come with the port; without desks there is none to ask.
#[tokio::test]
async fn the_desks_come_with_the_port_a_panel_pairs_on() {
    use relay_core::caps::{PanelCert, PanelDesks, PANEL_CERT, PANEL_DESKS};
    let s = site_in("deskport", config(false), vec![], false, true).await;
    let host = s.api.host.as_ref().unwrap();
    host.provide("core", PANEL_CERT, Arc::new(PanelCert { fingerprint: Box::new(|| "AA".repeat(32)), port: Box::new(|| 8443) }));
    assert!(s.viewer("/api/targets?whole=1").await.json().get("desk_port").is_none());
    host.provide("demo", PANEL_DESKS, Arc::new(PanelDesks(Box::new(|| json!({"desks": [{"ref": "0123456789abcdef", "name": "FOH", "pages": 2}]})))));
    let targets = s.viewer("/api/targets?whole=1").await.json();
    assert_eq!((&targets["desk_port"], &targets["desks"][0]["name"]), (&json!(8443), &json!("FOH")));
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
    // The block `Metering.public` in `app/metering.py` sends: the first meter's levels at the top, then every meter that is on and
    // every tool's source under `sources`. A meter that is off is left out, and nothing about lanes or devices is sent.
    let keys = |v: &Value| v.as_object().unwrap().keys().cloned().collect::<std::collections::BTreeSet<_>>();
    let levels = |extra: &str| {
        ["state", "kind", "calibrated", "warn_db", "limit_db", "a_fast", "a_slow", "c_fast", "c_slow", "leq_a", "bands", extra].map(str::to_owned).into_iter().collect::<std::collections::BTreeSet<_>>()
    };
    let sound = &got[0]["sound"];
    assert_eq!(keys(sound), levels("sources"));
    assert_eq!((sound["state"].clone(), sound["kind"].clone(), sound["calibrated"].clone()), (json!("ok"), json!("room"), json!(false)));
    assert_eq!(sound["bands"].as_array().unwrap().len(), 31);
    assert_eq!(keys(&sound["sources"]), ["m1", "osm"].map(str::to_owned).into_iter().collect());
    assert_eq!(keys(&sound["sources"]["m1"]), levels("label"));
    assert_eq!(sound["sources"]["m1"]["label"], "Room");
    assert_eq!(sound["sources"]["osm"], json!({"label": "Open Sound Meter", "state": "ok", "calibrated": true, "kind": "room", "a_fast": 70.5, "leq_a": 68.0}));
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
    assert_eq!(page["keys"], json!({"vercel": true, "openai": false, "openrouter": false, "elevenlabs": false}));
    let t = &page["transcription"];
    assert_eq!((t["backend"].clone(), t["running"].clone(), t["warning"].clone()), (json!("scribe"), json!("scribe"), Value::Null));
    assert_eq!(t["backends"].as_array().unwrap().iter().map(|b| (b["id"].as_str().unwrap(), b["available"].as_bool().unwrap())).collect::<Vec<_>>(), [("scribe", true), ("openai", false), ("elevenlabs", false), ("offline", true), ("openrouter", false)]);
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
    assert_eq!(list["openrouter"], Value::Null, "OpenRouter is not asked without its key");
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
    // With its key saved, OpenRouter's list comes beside it.
    let owner = s.cookie("olive", "owner").await;
    let r = s.admin(Method::POST, "/api/admin/config", &owner, Some(json!({"openrouter_api_key": "or-test"}))).await;
    assert_eq!(r.json()["config"]["openrouter_api_key_set"], true, "{}", r.json());
    let list = s.admin(Method::GET, "/api/admin/ai/models", &admin, None).await.json();
    assert_eq!((list["openrouter"]["error"].clone(), list["openrouter"]["models"][0]["id"].clone(), list["openrouter"]["models"][0]["price"].clone()), (Value::Null, json!("openai/gpt-6-luna"), json!("$0.10 in, $0.50 out per 1M tokens")));
}

// ---------------------------------------------------------------- the scheduler (#723)

/// UTC epoch seconds now.
fn now() -> i64 {
    clock::wall() as i64
}

/// A schedule that is open every day from an hour before `now` to an hour after it, in the zone the settings carry, as config.json stores it.
fn open_around(id: &str, name: &str, now: i64) -> Value {
    let clock_at = |utc: i64| {
        let (_, minute) = relay_core::schedules::local_of_utc(utc.div_euclid(60), "America/New_York");
        format!("{:02}:{:02}", minute / 60, minute % 60)
    };
    json!({"id": id, "name": name, "enabled": true, "plan_times": false, "plan_before": 30, "plan_after": 120,
           "windows": [{"repeat": "weekly", "days": [0, 1, 2, 3, 4, 5, 6], "start_date": null, "end_date": null,
                        "start_time": clock_at(now - 3600), "stop_time": clock_at(now + 3600)}]})
}

/// The engine picks `schedules`, the zone is Eastern.
fn pick(s: &Site, schedules: Vec<Value>) {
    let refs: Vec<String> = schedules.iter().map(|x| format!("schedule:relay:{}", x["id"].as_str().unwrap())).collect();
    s.settings.save_checked(&json!({"timezone": "America/New_York", "schedules": schedules, "engine_schedules": refs})).unwrap();
}

#[tokio::test]
async fn a_scheduled_window_starts_the_stream_shows_in_the_status_and_stops_it_at_the_end() {
    let s = site("sched", config(false), vec![]).await;
    let viewer = s.cookie("view1", "viewer").await;
    let t = now();
    let before = s.admin(Method::GET, "/api/admin/status", &viewer, None).await.json();
    assert_eq!(before["schedule"]["count"], 0, "no schedule picked yet");
    pick(&s, vec![open_around("sun", "Sunday service", t)]);

    s.scheduler.tick(t).await;
    let status = s.admin(Method::GET, "/api/admin/status", &viewer, None).await.json();
    assert_eq!((status["running"].clone(), status["captions_running"].clone()), (json!(true), json!(true)), "the window opened the stream");
    assert_eq!(s.starts.load(Ordering::SeqCst), 1, "the Rust server's own audio was opened");
    let sched = &status["schedule"];
    assert_eq!((sched["count"].clone(), sched["enabled"].clone()), (json!(1), json!(1)));
    assert_eq!((sched["active_schedule"].clone(), sched["started_by_schedule"].clone(), sched["held"].clone()), (json!("Sunday service"), json!("Sunday service"), json!(false)));
    let stop_at = sched["next_scheduled_stop"]["at"].as_f64().unwrap() as i64;
    assert!((t + 3500..=t + 3700).contains(&stop_at), "it stops an hour from now: {stop_at} vs {t}");
    assert!(sched["next_scheduled_stop"]["label"].as_str().unwrap().ends_with("EST") || sched["next_scheduled_stop"]["label"].as_str().unwrap().ends_with("EDT"));

    s.scheduler.tick(t + 60).await;
    assert_eq!(s.starts.load(Ordering::SeqCst), 1, "a tick inside the window leaves a running stream alone");

    s.scheduler.tick(stop_at + 60).await;
    let status = s.admin(Method::GET, "/api/admin/status", &viewer, None).await.json();
    assert_eq!(status["running"], false, "the window ended and the scheduler stopped what it started");
    assert_eq!(status["schedule"]["started_by_schedule"], Value::Null);
}

#[tokio::test]
async fn the_scheduler_says_whether_a_window_is_open_now_for_the_modules_that_follow_it() {
    let s = site("schedopen", config(false), vec![]).await;
    let t = now();
    assert!(!s.scheduler.window_open(), "no schedule picked: nothing is open");
    pick(&s, vec![open_around("later", "Later", t + 7200)]);
    assert!(!s.scheduler.window_open(), "a window that has not begun is not open");
    pick(&s, vec![open_around("sun", "Sunday service", t)]);
    assert!(s.scheduler.window_open(), "inside a picked window");
    s.scheduler.manual_stop();
    assert!(s.scheduler.window_open(), "a window the operator stopped inside is still the schedule's, held or not");
}

#[tokio::test]
async fn pressing_stop_inside_a_window_holds_it_and_pressing_start_releases_the_hold() {
    let s = site("schedhold", config(false), vec![]).await;
    let op = s.cookie("pat", "admin").await;
    let t = now();
    pick(&s, vec![open_around("sun", "Sunday service", t)]);
    s.scheduler.tick(t).await;
    assert!(s.captions.stream_status()["running"].as_bool().unwrap());

    let stopped = s.admin(Method::POST, "/api/admin/stop", &op, None).await.json();
    assert_eq!(stopped["schedule"]["held"], true, "the status the stop pushes already shows the window held");
    s.scheduler.tick(t + 10).await;
    assert!(!s.captions.stream_status()["running"].as_bool().unwrap(), "a held window does not restart");

    let started = s.admin(Method::POST, "/api/admin/start", &op, None).await.json();
    assert_eq!(started["schedule"]["held"], false);
    s.scheduler.tick(t + 20).await;
    let status = s.captions.status();
    assert_eq!(status["running"], true);
    assert_eq!(status["schedule"]["started_by_schedule"], Value::Null, "a manual start is the operator's, not the schedule's");
    assert_eq!(s.starts.load(Ordering::SeqCst), 2);
    // The window it adopted still ends it.
    s.scheduler.tick(t + 7300).await;
    assert!(!s.captions.stream_status()["running"].as_bool().unwrap());
}

#[tokio::test]
async fn a_manual_start_outside_any_window_is_never_stopped_and_a_deleted_schedule_never_cuts_a_session_off() {
    let s = site("schedmanual", config(false), vec![]).await;
    let op = s.cookie("pat", "admin").await;
    let t = now();
    // The window is tomorrow's, so now is outside it.
    let mut later = open_around("later", "Later", t + 12 * 3600);
    later["windows"][0]["start_time"] = json!("03:00");
    later["windows"][0]["stop_time"] = json!("03:05");
    pick(&s, vec![later]);
    s.admin(Method::POST, "/api/admin/start", &op, None).await;
    s.scheduler.tick(t).await;
    s.scheduler.tick(t + 7 * 86_400).await;
    assert!(s.captions.stream_status()["running"].as_bool().unwrap(), "the scheduler stops only what it started");

    // A session adopted inside a window is released when the schedule goes away.
    s.admin(Method::POST, "/api/admin/stop", &op, None).await;
    pick(&s, vec![open_around("sun", "Sunday service", t)]);
    s.scheduler.tick(t).await;
    assert!(s.captions.stream_status()["running"].as_bool().unwrap());
    pick(&s, vec![]);
    s.scheduler.tick(t + 10).await;
    s.scheduler.tick(t + 7300).await;
    assert!(s.captions.stream_status()["running"].as_bool().unwrap(), "left running for the operator to stop by hand");
}

#[tokio::test]
async fn a_scheduled_start_is_skipped_in_rehearsal_and_retried_when_the_engine_refuses_it() {
    let mut cfg = config(false);
    cfg["vercel_api_key"] = json!("");
    let s = site("schedrefuse", cfg, vec![]).await;
    let t = now();
    pick(&s, vec![open_around("sun", "Sunday service", t)]);
    // No key: the engine refuses, and the scheduler asks again on the next tick, for as long as the window is open.
    s.scheduler.tick(t).await;
    assert!(!s.captions.stream_status()["running"].as_bool().unwrap());
    s.settings.save_checked(&json!({"vercel_api_key": "vk"})).unwrap();
    s.scheduler.tick(t + 5).await;
    assert!(s.captions.stream_status()["running"].as_bool().unwrap(), "the next tick started it");
    s.captions.stop().await;

    // Rehearsal: a scheduled start opens nothing.
    let rehearsal = relay_server::scheduler::Scheduler::with_clock(Arc::clone(&s.settings) as _, None, Arc::new(now), Arc::new(|| true));
    rehearsal.attach(&s.captions);
    s.scheduler.manual_stop();
    rehearsal.tick(t + 10).await;
    rehearsal.tick(t + 15).await;
    assert!(!s.captions.stream_status()["running"].as_bool().unwrap(), "rehearsal mode skips the scheduled start");
    assert_eq!(s.starts.load(Ordering::SeqCst), 1, "no audio was opened for the skipped starts");
}

// ---------------------------------------------------------------- the Schedules page (#723)

fn sunday_service() -> Value {
    json!({"name": "Sunday service", "enabled": true, "engine": true,
           "windows": [{"repeat": "weekly", "days": [0], "start_time": "10:00", "stop_time": "12:00"}]})
}

#[tokio::test]
async fn the_schedules_page_lists_creates_changes_and_deletes_behind_its_permissions() {
    let s = site("schedpage", config(false), vec![]).await;
    s.settings.save_checked(&json!({"timezone": "America/Chicago"})).unwrap();
    let (viewer, admin) = (s.cookie("view1", "viewer").await, s.cookie("pat", "admin").await);
    assert_eq!(s.admin(Method::GET, "/api/admin/schedules", "", None).await.status, StatusCode::UNAUTHORIZED);
    let empty = s.admin(Method::GET, "/api/admin/schedules", &viewer, None).await.json();
    assert_eq!((empty["schedules"].clone(), empty["timezone"].clone(), empty["plan_times"].clone()), (json!([]), json!("America/Chicago"), json!(false)));
    assert_eq!(empty["timezones"][3], json!({"id": "America/Phoenix", "label": "Mountain – Arizona (no DST)"}));
    assert_eq!(s.admin(Method::POST, "/api/admin/schedules", &viewer, Some(sunday_service())).await.status, StatusCode::FORBIDDEN, "a viewer may look, not change");

    let made = s.admin(Method::POST, "/api/admin/schedules", &admin, Some(sunday_service())).await;
    assert_eq!(made.status, StatusCode::OK);
    let list = made.json();
    let item = &list["schedules"][0];
    let sid = item["id"].as_str().unwrap().to_owned();
    assert_eq!(sid.len(), 8, "an id is made");
    assert_eq!((item["name"].clone(), item["ref"].clone(), item["engine"].clone()), (json!("Sunday service"), json!(format!("schedule:relay:{sid}")), json!(true)));
    assert_eq!(item["summary"], "Every Sun · 10:00 AM – 12:00 PM");
    assert_eq!(item["windows"][0]["summary"], "Every Sun · 10:00 AM – 12:00 PM");
    assert_eq!((item["windows"][0]["start_date_us"].clone(), item["expired"].clone()), (json!(""), json!(false)));
    assert!(item["next_start"].as_str().unwrap().contains("10:00 AM C"), "{item}");
    assert_eq!(item["used_by"], json!([{"where": "Engine", "what": "Starts and stops live captions"}]));
    assert_eq!(list["status"]["count"], 1, "the engine picked it, and the scheduler already knows");
    assert_eq!(s.audited("schedules.create").await, ["schedules.create"]);

    let changed = s.admin(Method::PUT, &format!("/api/admin/schedules/{sid}"), &admin, Some(json!({"name": "Sunday", "windows": [{"repeat": "weekly", "days": [0, 3], "start_time": "09:00", "stop_time": "10:30"}], "engine": false}))).await.json();
    assert_eq!((changed["schedules"][0]["id"].clone(), changed["schedules"][0]["name"].clone(), changed["schedules"][0]["engine"].clone()), (json!(sid), json!("Sunday"), json!(false)));
    assert_eq!(changed["schedules"][0]["used_by"], json!([]));
    assert_eq!(changed["status"]["count"], 0, "no longer the engine's");
    let kept = s.admin(Method::PUT, &format!("/api/admin/schedules/{sid}"), &admin, Some(json!({"name": "Sunday", "windows": [{"repeat": "weekly", "days": [0], "start_time": "09:00", "stop_time": "10:30"}]}))).await.json();
    assert_eq!(kept["schedules"][0]["engine"], false, "an engine key left out leaves the pick as it was");
    assert_eq!(s.audited("schedules.change").await, ["schedules.change", "schedules.change"]);
    assert_eq!(saved(&s)["schedules"][0]["name"], "Sunday", "it is in config.json");

    let gone = s.admin(Method::DELETE, &format!("/api/admin/schedules/{sid}"), &admin, None).await;
    assert_eq!((gone.status, gone.json()["schedules"].clone()), (StatusCode::OK, json!([])));
    assert_eq!(s.audited("schedules.delete").await, ["schedules.delete"]);
    assert_eq!(s.admin(Method::DELETE, &format!("/api/admin/schedules/{sid}"), &admin, None).await.status, StatusCode::NOT_FOUND);
    assert_eq!(s.admin(Method::PUT, "/api/admin/schedules/nope", &admin, Some(sunday_service())).await.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_schedule_that_is_refused_says_why_and_saves_nothing() {
    let s = site("schedbad", config(false), vec![]).await;
    let admin = s.cookie("pat", "admin").await;
    let r = s.admin(Method::POST, "/api/admin/schedules", &admin, Some(json!({}))).await;
    assert_eq!((r.status, r.json()), (StatusCode::BAD_REQUEST, json!({"error": "Give the schedule a name."})));
    let r = s.admin(Method::POST, "/api/admin/schedules", &admin, Some(json!({"name": "x", "windows": [{"repeat": "weekly", "days": [], "start_time": "10:00", "stop_time": "11:00"}]}))).await;
    assert_eq!(r.json()["error"], "Pick at least one day of the week.");
    assert_eq!(s.admin(Method::POST, "/api/admin/schedules", &admin, None).await.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(saved(&s)["schedules"].as_array().is_none_or(Vec::is_empty));
    assert!(s.audited("schedules.create").await.is_empty(), "a refusal is not a change");
}

#[tokio::test]
async fn a_schedule_something_picks_is_not_deleted_and_the_page_says_where_it_is_used() {
    let s = site("schedused", config(false), vec![]).await;
    let admin = s.cookie("pat", "admin").await;
    let sid = s.admin(Method::POST, "/api/admin/schedules", &admin, Some(json!({"name": "Lobby hours", "engine": false, "windows": [{"repeat": "weekly", "days": [1], "start_time": "09:00", "stop_time": "17:00"}]}))).await.json()["schedules"][0]["id"].as_str().unwrap().to_owned();
    let board = json!({"id": "lobby", "name": "Lobby", "pages": [{"id": "p1", "name": "Welcome", "widgets": []}],
                       "rotation": {"mode": "schedule", "schedule": [{"days": "all", "from": "09:00", "to": "10:00", "schedule": format!("schedule:relay:{sid}"), "show": "p1"}]}});
    s.settings.save_checked(&json!({"boards": [board]})).unwrap();
    let r = s.admin(Method::DELETE, &format!("/api/admin/schedules/{sid}"), &admin, None).await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    let body = r.json();
    assert_eq!(body["error"], "That schedule is still used; pick another one there first.");
    assert_eq!(body["used_by"], json!([{"where": "Boards", "what": "Lobby: schedule row 1"}]));
    assert_eq!(saved(&s)["schedules"].as_array().unwrap().len(), 1, "it is still there");
    s.settings.save_checked(&json!({"boards": []})).unwrap();
    assert_eq!(s.admin(Method::DELETE, &format!("/api/admin/schedules/{sid}"), &admin, None).await.status, StatusCode::OK);
}

#[tokio::test]
async fn the_viewer_pages_are_drawn_for_anyone() {
    let s = site("pages", config(false), vec![]).await;
    for uri in ["/", "/transcription", "/translation", "/both", "/present?mode=both", "/screen?lang=spanish&lines=0&font=2", "/status", "/tally?view=board&camera=abc", "/overlay?stream=both&demo=1"] {
        let r = s.viewer(uri).await;
        let page = String::from_utf8_lossy(&r.body).into_owned();
        assert_eq!(r.status, StatusCode::OK, "{uri}: {page}");
        assert!(page.to_lowercase().contains("<!doctype html"), "{uri}");
    }
    assert_eq!(s.viewer("/healthz").await.json(), json!({"ok": true, "running": false}));
    assert_eq!(s.viewer("/overlay/none").await.status, StatusCode::NOT_FOUND);
    assert_eq!(s.viewer("/alert").await.status, StatusCode::NOT_FOUND, "/alert is only here with the Rust alerts");
}

#[tokio::test]
async fn overlays_are_saved_checked_drawn_and_audited() {
    let s = site("overlays", config(false), vec![]).await;
    assert_eq!(s.admin(Method::GET, "/api/admin/overlays", "", None).await.status, StatusCode::UNAUTHORIZED);
    let viewer = s.cookie("view1", "viewer").await;
    let op = s.cookie("pat", "admin").await;
    assert_eq!(s.admin(Method::POST, "/api/admin/overlays", &viewer, Some(json!({"name": "x"}))).await.status, StatusCode::FORBIDDEN);
    let r = s.admin(Method::POST, "/api/admin/overlays", &op, Some(json!({"name": " "}))).await;
    assert_eq!((r.status, r.json()["error"].clone()), (StatusCode::BAD_REQUEST, json!("Give the overlay a name.")));
    let made = s.admin(Method::POST, "/api/admin/overlays", &op, Some(json!({"name": "Stream – Spanish", "settings": {"lang": "spanish", "font": 9999, "color": "red", "bg": "url(x)"}}))).await.json();
    assert_eq!(made["saved"], "stream-spanish");
    assert_eq!(made["overlays"][0]["settings"], json!({"lang": "SPANISH", "font": 400}), "bad values are dropped, never stored");
    let again = s.admin(Method::POST, "/api/admin/overlays", &op, Some(json!({"name": "Stream Spanish"}))).await.json();
    assert_eq!(again["saved"], "stream-spanish-2");
    let taken = s.admin(Method::PUT, "/api/admin/overlays/stream-spanish-2", &op, Some(json!({"name": "b", "id": "stream-spanish"}))).await;
    assert_eq!(taken.json()["error"], "Another overlay already uses that link name.");
    let page = s.viewer("/overlay/stream-spanish?align=left").await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(String::from_utf8_lossy(&page.body).contains("Español") || String::from_utf8_lossy(&page.body).contains("SPANISH"));
    assert_eq!(s.admin(Method::DELETE, "/api/admin/overlays/stream-spanish-2", &op, None).await.status, StatusCode::OK);
    assert_eq!(s.admin(Method::DELETE, "/api/admin/overlays/stream-spanish-2", &op, None).await.status, StatusCode::NOT_FOUND);
    assert_eq!(s.audited("overlays.create").await.len(), 2);
    assert_eq!(s.audited("overlays.delete").await, ["overlays.delete"]);
}

#[tokio::test]
async fn screens_and_places_are_set_up_held_flashed_and_audited() {
    let mut cfg = config(false);
    cfg["boards"] = json!([{"id": "lobby", "name": "Lobby"}]);
    let s = site("screens", cfg, vec![]).await;
    let acc = Arc::clone(&s.api.acc);
    let show = relay_server::show::start(s.auth.pool().clone(), acc, Arc::new(relay_config::Settings::new(&s.dir.join("config.json"))), s.shutdown.clone()).await.expect("the tables are there");
    let routes = relay_server::screens_routes::routes(Arc::clone(&s.api), Arc::clone(&show));
    let op = s.cookie("pat", "admin").await;
    let viewer = s.cookie("view1", "viewer").await;
    let call = |method: Method, uri: String, cookie: String, body: Option<Value>| {
        let routes = routes.clone();
        async move {
            let mut req = Request::builder().method(method).uri(uri).header("cookie", cookie).header(header::CONTENT_TYPE, "application/json").body(body.map_or_else(Body::empty, |b| Body::from(b.to_string()))).unwrap();
            req.extensions_mut().insert(Peer { peer: LAN.parse::<SocketAddr>().unwrap(), local_port: 8443, secure: true });
            let (parts, body) = routes.oneshot(req).await.unwrap().into_parts();
            (parts.status, serde_json::from_slice::<Value>(&body.collect().await.unwrap().to_bytes()).unwrap_or(Value::Null))
        }
    };
    let screen = show.screens.adopt("board:abc", "Foyer TV", "browser", "10.0.0.9", "lobby", true).await.unwrap();
    let id = screen["id"].as_i64().unwrap();
    assert_eq!(call(Method::GET, "/api/admin/screens".into(), String::new(), None).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(call(Method::POST, "/api/admin/places".into(), viewer.clone(), Some(json!({"name": "x"}))).await.0, StatusCode::FORBIDDEN);
    let (status, frame) = call(Method::POST, "/api/admin/places".into(), op.clone(), Some(json!({"name": "Foyer"}))).await;
    assert_eq!(status, StatusCode::OK, "{frame}");
    let place = frame["places"][0]["id"].as_i64().unwrap();
    let (_, frame) = call(Method::PUT, format!("/api/admin/screens/{id}"), op.clone(), Some(json!({"place_id": place, "normal": {"kind": "board", "ref": "lobby"}}))).await;
    assert_eq!(frame["screens"][0]["now"], json!({"kind": "board", "ref": "lobby", "why": "all the time", "label": "Lobby"}));
    assert_eq!((frame["screens"][0]["place"].clone(), frame["screens"][0]["online"].clone(), frame["signage_on"].clone()), (json!("Foyer"), json!(true), json!(false)));
    let (_, frame) = call(Method::PUT, format!("/api/admin/screens/{id}/hold"), op.clone(), Some(json!({"kind": "board", "ref": "lobby"}))).await;
    assert_eq!(frame["screens"][0]["now"]["why"], "held by hand");
    let (_, frame) = call(Method::DELETE, format!("/api/admin/screens/{id}/hold"), op.clone(), None).await;
    assert_eq!(frame["screens"][0]["hold"], json!({"kind": "", "ref": ""}));
    assert_eq!(call(Method::PUT, format!("/api/admin/screens/{id}/hold"), op.clone(), Some(json!({"kind": "film", "ref": "x"}))).await, (StatusCode::BAD_REQUEST, json!({"error": "Choose a board or a signage playlist."})));
    assert_eq!(call(Method::POST, format!("/api/admin/screens/{id}/flash"), op.clone(), None).await, (StatusCode::OK, json!({"took": 0})), "nothing is listening");
    assert_eq!(call(Method::POST, format!("/api/admin/places/{place}/flash"), op.clone(), None).await.0, StatusCode::OK);
    assert_eq!(call(Method::DELETE, "/api/admin/places/999".into(), op.clone(), None).await.0, StatusCode::NOT_FOUND);
    assert_eq!(call(Method::DELETE, format!("/api/admin/places/{place}"), op.clone(), None).await.0, StatusCode::OK);
    let (_, frame) = call(Method::DELETE, format!("/api/admin/screens/{id}"), op.clone(), None).await;
    assert_eq!(frame["screens"], json!([]));
    assert_eq!(s.audited("screens").await.len(), 8, "{:?}", s.audited("screens").await);

    // A screen's schedule: switched off it changes nothing on the screen, and while a screen names it it is not deleted.
    let t = now();
    let mut off = open_around("sun", "Sunday service", t);
    off["enabled"] = json!(false);
    s.settings.save_checked(&json!({"schedules": [off]})).unwrap();
    let id = show.screens.adopt("board:def", "Door TV", "browser", "10.0.0.8", "lobby", true).await.unwrap()["id"].as_i64().unwrap();
    let during = json!({"during": {"kind": "board", "ref": "lobby"}, "schedule": "schedule:relay:sun"});
    let (status, frame) = call(Method::PUT, format!("/api/admin/screens/{id}"), op.clone(), Some(during)).await;
    assert_eq!(status, StatusCode::OK, "{frame}");
    assert_ne!(frame["screens"][0]["now"]["why"], "during Sunday service", "{frame}");
    assert_eq!(frame["screens"][0]["now"]["kind"], "");
    let host = relay_core::Host::new(s.shutdown.clone());
    relay_server::screens_routes::offer_schedule_users(&host, &show);
    let offer = host.using::<relay_core::caps::ScheduleUsers>(&format!("{}screens", relay_core::caps::SCHEDULE_USERS_PREFIX)).unwrap();
    assert_eq!((offer.0)("schedule:relay:sun".to_owned()).await, vec![json!({"where": "Screens", "what": "Door TV"})]);

    // SHOW-11: a refused name leaves the rest alone, and a name that merges keeps the edit on the survivor.
    let door = show.screens.get(id).await.unwrap().unwrap();
    let (status, _) = call(Method::PUT, format!("/api/admin/screens/{id}"), op.clone(), Some(json!({"name": " ", "normal": {"kind": "board", "ref": "lobby"}}))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(show.screens.get(id).await.unwrap().unwrap()["normal_kind"], door["normal_kind"]);
    let other = show.screens.adopt("board:ghi", "Hall TV", "browser", "10.0.0.7", "lobby", true).await.unwrap()["id"].as_i64().unwrap();
    let (status, frame) = call(Method::PUT, format!("/api/admin/screens/{id}"), op.clone(), Some(json!({"name": "Hall TV", "normal": {"kind": "board", "ref": "lobby"}}))).await;
    assert_eq!((status, frame["saved"].clone()), (StatusCode::OK, json!(other)), "{frame}");
    assert_eq!(show.screens.get(other).await.unwrap().unwrap()["normal_kind"], "board");
}

#[tokio::test]
async fn the_shell_reads_state_urls_devices_and_the_no_sound_walk() {
    let s = site_with("system", config(false), vec![], false).await;
    let store = Arc::new(relay_server::audio::ConfigStore(Arc::new(relay_config::Settings::new(&s.dir.join("config.json")))));
    let channels = relay_audio::Channels::new(s.auth.pool().clone());
    let routing = relay_audio::Routing::new(std::sync::Arc::clone(&channels), s.auth.pool().clone());
    let bus = relay_audio::AudioBus::new(relay_audio::Backing::fake(), store, channels, routing);
    let serving = relay_server::system_routes::SharedServing::default();
    serving.write().unwrap().urls = vec!["http://10.0.0.5".to_owned()];
    serving.write().unwrap().serving = json!({"viewer_port": 80});
    let mix = relay_server::system_routes::recorder(&s.api, &bus, &s.dir);
    let routes = relay_server::system_routes::routes(relay_server::system_routes::Ctx { api: Arc::clone(&s.api), bus, serving, mix });
    let viewer = s.cookie("view1", "viewer").await;
    let get = |uri: &'static str, cookie: String| {
        let routes = routes.clone();
        async move {
            let mut req = Request::builder().uri(uri).header("cookie", cookie).body(Body::empty()).unwrap();
            req.extensions_mut().insert(Peer { peer: LAN.parse::<SocketAddr>().unwrap(), local_port: 8443, secure: true });
            let (parts, body) = routes.oneshot(req).await.unwrap().into_parts();
            (parts.status, serde_json::from_slice::<Value>(&body.collect().await.unwrap().to_bytes()).unwrap_or(Value::Null))
        }
    };
    for uri in ["/api/admin/state", "/api/admin/urls", "/api/admin/devices", "/api/admin/nosound"] {
        assert_eq!(get(uri, String::new()).await.0, StatusCode::UNAUTHORIZED, "{uri}");
    }
    let (status, state) = get("/api/admin/state", viewer.clone()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!((state["urls"][0].clone(), state["serving"]["viewer_port"].clone(), state["status"]["running"].clone()), (json!("http://10.0.0.5"), json!(80), json!(false)));
    assert!(!state["config"].to_string().contains("\"vk\""), "the key is never sent: {}", state["config"]);
    // What `config.py` fills in that the file does not hold.
    let config = &state["config"];
    assert!(config["ai"]["tasks"].is_object(), "{}", config["ai"]);
    assert_eq!((&config["alerts"]["require_signin"], &config["engine_schedules"], &config["captions"]), (&json!(false), &json!([]), &json!({})));
    assert_eq!(get("/api/admin/urls", viewer.clone()).await.1, json!({"urls": ["http://10.0.0.5"], "serving": {"viewer_port": 80}}));
    let devices = get("/api/admin/devices", viewer.clone()).await.1;
    assert_eq!((devices["devices"][1]["name"].clone(), devices["devices"][1]["kind"].clone(), devices["full_rescan"].clone(), devices["note"].clone()), (json!("Fake Mic"), json!(""), json!(true), Value::Null));
    let walk = get("/api/admin/nosound", viewer).await.1;
    assert_eq!((walk["verdict"].clone(), walk["stopped_at"].clone()), (json!("off"), json!("capture")));
}

#[test]
fn the_no_sound_walk_stops_at_the_first_fault_upstream() {
    use relay_server::nosound::walk;
    let silent = json!({"running": true, "rms_dbfs": -60.0, "device": "DVS"});
    let step = |id: &str, state: &str| json!({"id": id, "title": id, "state": state, "checked": "c", "look": "l"});
    let got = walk(&silent, true, || vec![step("a", "ok"), step("b", "fail"), step("c", "ok")]);
    assert_eq!((got["verdict"].clone(), got["stopped_at"].clone(), got["steps"][4]["state"].clone()), (json!("stopped"), json!("b"), json!("skipped")));
    assert_eq!(got["steps"][1]["checked"], "Relay's input is silent (-60 dB) on DVS.");
    assert_eq!(walk(&silent, true, Vec::new)["stopped_at"], "source");
    assert_eq!(walk(&json!({"running": true, "error": "gone"}), true, Vec::new)["stopped_at"], "input");
    let loud = walk(&json!({"running": true, "rms_dbfs": -3.0, "clipping": true}), true, || panic!("not asked while sound arrives"));
    assert_eq!(loud["verdict"], "sound");
}

#[tokio::test]
async fn the_sound_log_and_its_alerts_are_set_read_and_downloaded() {
    let s = site_with("levels", config(false), vec![], false).await;
    let store = Arc::new(relay_server::audio::ConfigStore(Arc::new(relay_config::Settings::new(&s.dir.join("config.json")))));
    let channels = relay_audio::Channels::new(s.auth.pool().clone());
    let routing = relay_audio::Routing::new(std::sync::Arc::clone(&channels), s.auth.pool().clone());
    let bus = relay_audio::AudioBus::new(relay_audio::Backing::fake(), Arc::<relay_server::audio::ConfigStore>::clone(&store), channels, routing);
    let mix = relay_server::system_routes::recorder(&s.api, &bus, &s.dir);
    let metering = relay_audio::metering::Metering::new(Arc::clone(&bus), store);
    let routes = relay_server::levels_routes::routes(relay_server::levels_routes::start(&s.api, &metering, &mix, &s.dir));
    let folder = s.dir.join("spllog");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join("20261201-100000.jsonl"),
        "{\"started\":5,\"label\":\"Captions session\"}\n{\"t\":10,\"it\":\"Welcome\",\"m\":{\"m1\":[80.0,86.0,1]}}\n{\"t\":11,\"it\":\"\",\"m\":{\"m1\":[90.0,96.0,1]},\"r\":1}\n",
    )
    .unwrap();
    let viewer = s.cookie("view1", "viewer").await;
    let admin = s.cookie("pat", "admin").await;
    let call = |method: Method, uri: &str, cookie: String, body: Option<Value>| {
        let routes = routes.clone();
        let mut req = Request::builder().method(method).uri(uri).header("cookie", cookie).header("content-type", "application/json").body(body.map_or_else(Body::empty, |b| Body::from(b.to_string()))).unwrap();
        req.extensions_mut().insert(Peer { peer: LAN.parse::<SocketAddr>().unwrap(), local_port: 8443, secure: true });
        async move {
            let (parts, body) = routes.oneshot(req).await.unwrap().into_parts();
            (parts.status, String::from_utf8(body.collect().await.unwrap().to_bytes().to_vec()).unwrap())
        }
    };
    let json_of = |text: &str| serde_json::from_str::<Value>(text).unwrap();
    assert_eq!(call(Method::GET, "/api/admin/levels", String::new(), None).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(call(Method::POST, "/api/admin/levels", viewer.clone(), Some(json!({}))).await.0, StatusCode::FORBIDDEN);
    let (status, text) = call(Method::POST, "/api/admin/levels", admin.clone(), Some(json!({"log": true, "after_s": 9999}))).await;
    assert_eq!((status, json_of(&text)["config"]["after_s"].clone()), (StatusCode::OK, json!(600)), "{text}");
    assert_eq!(s.audited("audio.levels").await.len(), 1);
    let (status, text) = call(Method::GET, "/api/admin/levels", viewer.clone(), None).await;
    let page = json_of(&text);
    assert_eq!((status, page["config"]["log"].clone(), page["sessions"][0]["meters"][0]["seconds"].clone()), (StatusCode::OK, json!(true), json!(1)), "{page}");

    let (_, text) = call(Method::GET, "/api/admin/levels/sessions/20261201-100000", viewer.clone(), None).await;
    let one = json_of(&text);
    assert_eq!((one["rehearsal_seconds"].clone(), one["report"]["items"][0]["item"].clone()), (json!(1), json!("Welcome")), "{one}");
    let (status, text) = call(Method::GET, "/api/admin/levels/sessions/20261201-100000/csv?by=item&rehearsal=1", viewer.clone(), None).await;
    assert_eq!((status, text.lines().count()), (StatusCode::OK, 3), "{text}");
    for uri in ["/api/admin/levels/sessions/nope", "/api/admin/levels/sessions/..%2Fconfig/csv"] {
        assert_eq!(call(Method::GET, uri, viewer.clone(), None).await.0, StatusCode::NOT_FOUND, "{uri}");
    }
}

#[tokio::test]
async fn the_stream_mix_report_is_set_read_and_downloaded() {
    let s = site_with("mixreport", config(false), vec![], false).await;
    let store = Arc::new(relay_server::audio::ConfigStore(Arc::new(relay_config::Settings::new(&s.dir.join("config.json")))));
    let channels = relay_audio::Channels::new(s.auth.pool().clone());
    let routing = relay_audio::Routing::new(std::sync::Arc::clone(&channels), s.auth.pool().clone());
    let bus = relay_audio::AudioBus::new(relay_audio::Backing::fake(), store, channels, routing);
    let mix = relay_server::system_routes::recorder(&s.api, &bus, &s.dir);
    let routes = relay_server::system_routes::routes(relay_server::system_routes::Ctx { api: Arc::clone(&s.api), bus, serving: Arc::default(), mix });
    let folder = s.dir.join("mixreports");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join("20261201-100000.jsonl"),
        "{\"started\":5,\"label\":\"Captions session\"}\n{\"t\":10,\"m\":-16.0,\"s\":-16.0,\"i\":-16.0,\"pk\":-3.0}\nnot json\n{\"t\":11,\"m\":-12.0,\"r\":1}\n",
    )
    .unwrap();
    let viewer = s.cookie("view1", "viewer").await;
    let admin = s.cookie("pat", "admin").await;
    let call = |method: Method, uri: &str, cookie: String, body: Option<Value>| {
        let routes = routes.clone();
        let mut req = Request::builder().method(method).uri(uri).header("cookie", cookie).header("content-type", "application/json").body(body.map_or_else(Body::empty, |b| Body::from(b.to_string()))).unwrap();
        req.extensions_mut().insert(Peer { peer: LAN.parse::<SocketAddr>().unwrap(), local_port: 8443, secure: true });
        async move {
            let (parts, body) = routes.oneshot(req).await.unwrap().into_parts();
            let kind = parts.headers.get("content-disposition").and_then(|v| v.to_str().ok()).unwrap_or("").to_owned();
            (parts.status, String::from_utf8(body.collect().await.unwrap().to_bytes().to_vec()).unwrap(), kind)
        }
    };
    let json_of = |text: &str| serde_json::from_str::<Value>(text).unwrap();
    assert_eq!(call(Method::GET, "/api/admin/mixreport", String::new(), None).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(call(Method::POST, "/api/admin/mixreport", viewer.clone(), Some(json!({}))).await.0, StatusCode::FORBIDDEN);
    let (status, text, _) = call(Method::GET, "/api/admin/mixreport", viewer.clone(), None).await;
    let page = json_of(&text);
    assert_eq!((status, page["status"]["running"].clone(), page["lanes"].clone()), (StatusCode::OK, json!(false), json!(32)));
    assert_eq!(page["sessions"], json!([{"id": "20261201-100000", "started": 5, "label": "Captions session", "seconds": 3}]));

    let (status, text, _) = call(Method::POST, "/api/admin/mixreport", admin.clone(), Some(json!({"enabled": true, "left": 3, "right": 99}))).await;
    let saved = json_of(&text);
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!((saved["config"]["left"].clone(), saved["config"]["right"].clone(), saved["status"]["running"].clone()), (json!(3), json!(32), json!(true)));
    assert_eq!(s.audited("audio.mixreport").await.len(), 1);
    // What the body leaves out is kept.
    let (_, text, _) = call(Method::POST, "/api/admin/mixreport", admin.clone(), Some(json!({"enabled": false}))).await;
    let saved = json_of(&text);
    assert_eq!((saved["config"]["left"].clone(), saved["status"]["running"].clone()), (json!(3), json!(false)));

    let (_, text, _) = call(Method::GET, "/api/admin/mixreport/sessions/20261201-100000", viewer.clone(), None).await;
    let one = json_of(&text);
    assert_eq!((one["rehearsal_seconds"].clone(), one["report"]["seconds"].clone(), one["report"]["overall"].clone()), (json!(1), json!(1), json!("pass")), "{one}");
    let (_, text, _) = call(Method::GET, "/api/admin/mixreport/sessions/20261201-100000?rehearsal=1", viewer.clone(), None).await;
    assert_eq!(json_of(&text)["report"]["seconds"], 2);
    let (status, text, disposition) = call(Method::GET, "/api/admin/mixreport/sessions/20261201-100000/csv", viewer.clone(), None).await;
    assert_eq!((status, text.lines().count(), disposition.as_str()), (StatusCode::OK, 3, "attachment; filename=\"stream-mix-20261201-100000.csv\""));
    for uri in ["/api/admin/mixreport/sessions/nope", "/api/admin/mixreport/sessions/..%2Fconfig/csv"] {
        let (status, text, _) = call(Method::GET, uri, viewer.clone(), None).await;
        assert_eq!((status, json_of(&text)), (StatusCode::NOT_FOUND, json!({"error": "That report is not there."})), "{uri}");
    }
}

#[tokio::test]
async fn boards_are_built_shown_pressed_and_audited() {
    use relay_core::caps::{BoardFollow, BoardPress, BoardWidgets, Pressing};
    let s = site_with("boards", config(false), vec![], false).await;
    let acc = Arc::clone(&s.api.acc);
    let show = relay_server::show::start(s.auth.pool().clone(), Arc::clone(&acc), Arc::new(relay_config::Settings::new(&s.dir.join("config.json"))), s.shutdown.clone()).await.expect("the tables are there");
    let store = Arc::new(relay_server::audio::ConfigStore(Arc::new(relay_config::Settings::new(&s.dir.join("config.json")))));
    let channels = relay_audio::Channels::new(s.auth.pool().clone());
    let routing = relay_audio::Routing::new(std::sync::Arc::clone(&channels), s.auth.pool().clone());
    let bus = relay_audio::AudioBus::new(relay_audio::Backing::fake(), std::sync::Arc::clone(&store) as _, std::sync::Arc::clone(&channels), std::sync::Arc::clone(&routing));
    let metering = relay_audio::Metering::new(std::sync::Arc::clone(&bus), store);
    let audio = Arc::new(relay_server::audio::AudioApi { acc, bus, routing, channels, metering });

    // A module's widgets, follow source and press, as a module that is on offers them.
    let host = relay_core::Host::new(s.shutdown.clone());
    let presses: Arc<Mutex<Vec<Value>>> = Arc::default();
    host.provide("demo", "board.widgets.demo", Arc::new(BoardWidgets {
        definitions: Box::new(|| vec![json!({"type": "demo.go", "name": "Go", "kind": "button", "w": 2, "h": 1, "fields": []}), json!({"type": "demo.bad", "name": "Bad", "kind": "button", "press_permission": "demo.nothing"})]),
        data: Box::new(|items: &[Value]| Value::Object(items.iter().map(|i| (i["id"].as_str().unwrap().to_owned(), json!({"lit": true}))).chain([("other".to_owned(), json!({}))]).collect())),
    }));
    let heard = Arc::clone(&presses);
    host.provide("demo", "board.press.demo", Arc::new(BoardPress(Box::new(move |p: Pressing| {
        heard.lock().unwrap().push(p.body.clone());
        Box::pin(async move { if p.body["fail"] == true { json!({"ok": false, "error": "No."}) } else { json!({"ok": true}) } })
    }))));
    host.provide("demo", "board.follow.propresenter", Arc::new(BoardFollow(Box::new(|| Some(json!({"name": "ProPresenter", "connected": true, "now": {"group": "Sermon"}, "suggest": {"group": ["Sermon", " "]}}))))));

    let routes = relay_server::boards_routes::routes(relay_server::boards_routes::Boards { api: Arc::clone(&s.api), show: Arc::clone(&show), audio, host });
    let op = s.cookie("pat", "admin").await;
    let viewer = s.cookie("view1", "viewer").await;
    let call = |method: Method, uri: &str, cookie: &str, secure: bool, body: Option<Value>| {
        let routes = routes.clone();
        let mut req = Request::builder().method(method).uri(uri).header("cookie", cookie).header(header::CONTENT_TYPE, "application/json").body(body.map_or_else(Body::empty, |b| Body::from(b.to_string()))).unwrap();
        req.extensions_mut().insert(Peer { peer: LAN.parse::<SocketAddr>().unwrap(), local_port: 8443, secure });
        async move {
            let (parts, body) = routes.oneshot(req).await.unwrap().into_parts();
            let bytes = body.collect().await.unwrap().to_bytes();
            let text = String::from_utf8_lossy(&bytes).into_owned();
            (parts.status, serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null), text, parts.headers)
        }
    };

    assert_eq!(call(Method::GET, "/api/admin/boards", "", true, None).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(call(Method::POST, "/api/admin/boards", &viewer, true, Some(json!({"name": "x"}))).await.0, StatusCode::FORBIDDEN);
    let (status, refused, ..) = call(Method::POST, "/api/admin/boards", &op, true, Some(json!({"name": " "}))).await;
    assert_eq!((status, refused["error"].clone()), (StatusCode::BAD_REQUEST, json!("Give the board a name.")));
    let (status, frame, text, _) = call(Method::POST, "/api/admin/boards", &op, true, Some(json!({"name": "Lobby", "place": "Foyer"}))).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!((frame["saved"].clone(), frame["boards"][0]["place"].clone()), (json!("lobby"), json!("Foyer")));
    assert!(frame["boards"][0]["place_ref"].as_str().unwrap().starts_with("place:relay:"), "the place is a core place: {text}");
    let types: Vec<&str> = frame["catalogue"].as_array().unwrap().iter().filter_map(|d| d["type"].as_str()).collect();
    assert!(types.contains(&"demo.go") && !types.contains(&"demo.bad"), "{types:?}");
    assert_eq!(frame["follow"]["propresenter"]["suggest"]["group"], json!(["Sermon"]));

    // Two pages that follow ProPresenter, a module button and a route button.
    let pages = json!([{"id": "p1", "items": [{"id": "go", "type": "demo.go", "x": 0, "y": 0, "w": 2, "h": 1}, {"id": "rt", "type": "route", "x": 2, "y": 0, "w": 3, "h": 1}]}, {"id": "p2", "items": []}]);
    let rotation = json!({"mode": "follow", "follow": {"source": "propresenter", "rules": [{"match": "group", "value": "sermon", "page": "p2"}], "none": "keep"}});
    let (status, frame, text, _) = call(Method::PUT, "/api/admin/boards/lobby", &op, true, Some(json!({"pages": pages, "rotation": rotation}))).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!((frame["live"]["lobby"]["page"].clone(), frame["board"]["pages"][0]["items"][0]["id"].clone()), (json!("p2"), json!("go")));
    // SHOW-20: a save made over an older copy of the board is refused.
    assert!(frame["boards"][0]["rev"].is_string(), "{text}");
    assert_eq!(call(Method::PUT, "/api/admin/boards/lobby", &op, true, Some(json!({"rev": "000000000000", "pages": []}))).await.0, StatusCode::CONFLICT);
    let (_, held, ..) = call(Method::POST, "/api/admin/boards/lobby/page", &op, true, Some(json!({"page": "p1"}))).await;
    assert_eq!((held["live"]["lobby"]["page"].clone(), held["live"]["lobby"]["override"].clone()), (json!("p1"), json!(true)));
    assert_eq!(call(Method::POST, "/api/admin/boards/lobby/page", &op, true, Some(json!({"page": "p9"}))).await.1["error"], "That page is not on this board.");

    // The board itself: signed in on the panel only, until it is public.
    assert_eq!(call(Method::GET, "/board/lobby", &viewer, false, None).await.0, StatusCode::NOT_FOUND);
    assert_eq!(call(Method::GET, "/board/lobby/_/data", "", true, None).await.0, StatusCode::NOT_FOUND);
    let (status, _, page, headers) = call(Method::GET, "/board/lobby", &viewer, true, None).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert!(page.contains("Lobby") && headers["referrer-policy"] == "no-referrer");
    assert_eq!(call(Method::GET, "/board/lobby?edit=1", &op, true, None).await.0, StatusCode::SEE_OTHER);
    assert_eq!(call(Method::GET, "/board/none", &op, true, None).await.0, StatusCode::NOT_FOUND);
    let (status, data, text, _) = call(Method::GET, "/board/lobby/_/data?screen=scr-AAAA1111", &viewer, true, None).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!((data["items"].clone(), data["goto"].clone()), (json!({"go": {"lit": true}}), json!("")), "only the module's own items");
    let (_, live, ..) = call(Method::GET, "/api/admin/boards/live", &viewer, true, None).await;
    assert_eq!(live["live"]["lobby"]["screens"][0]["id"], "scr-AAAA1111");
    let (status, named, text, _) = call(Method::PUT, "/api/admin/boards/lobby/screens/scr-AAAA1111", &op, true, Some(json!({"name": "Foyer TV"}))).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(named["live"]["lobby"]["screens"][0]["name"], "Foyer TV");
    assert_eq!(call(Method::POST, "/api/admin/boards/lobby/reload", &op, true, None).await.0, StatusCode::OK);
    assert_eq!(call(Method::GET, "/board/lobby/_/data", &viewer, true, None).await.1["reload"], 1);

    // Presses.
    assert_eq!(call(Method::POST, "/board/lobby/_/press/go", "", true, None).await.0, StatusCode::FORBIDDEN);
    assert_eq!(call(Method::POST, "/board/lobby/_/press/go", &op, false, None).await.0, StatusCode::FORBIDDEN, "never on the viewer port");
    assert_eq!(call(Method::POST, "/board/lobby/_/press/rt", &viewer, true, None).await.0, StatusCode::FORBIDDEN);
    assert_eq!(call(Method::POST, "/board/lobby/_/press/gone", &op, true, None).await.0, StatusCode::NOT_FOUND);
    assert_eq!(call(Method::POST, "/board/lobby/_/press/rt", &op, true, None).await.1["error"], "Choose the destination and the source for this button.");
    assert_eq!(call(Method::POST, "/board/lobby/_/press/go", &viewer, true, Some(json!({"pos": 0.5}))).await.1, json!({"ok": true}));
    let (status, failed, ..) = call(Method::POST, "/board/lobby/_/press/go", &op, true, Some(json!({"fail": true}))).await;
    assert_eq!((status, failed["error"].clone()), (StatusCode::BAD_GATEWAY, json!("No.")));
    assert_eq!(presses.lock().unwrap().len(), 2);
    let mut last = StatusCode::OK;
    for _ in 0..relay_server::boards_routes::MAX_PRESSES {
        last = call(Method::POST, "/board/lobby/_/press/go", &op, true, None).await.0;
    }
    assert_eq!(last, StatusCode::TOO_MANY_REQUESTS);

    // Public boards are drawn on either port; copies, exports, imports and deletes.
    assert_eq!(call(Method::PUT, "/api/admin/boards/lobby", &op, true, Some(json!({"public": true}))).await.0, StatusCode::OK);
    assert_eq!(call(Method::GET, "/board/lobby", "", false, None).await.0, StatusCode::OK);
    assert_eq!(call(Method::GET, "/board/lobby/_/data", "", false, None).await.0, StatusCode::OK);
    assert_eq!(call(Method::POST, "/api/admin/boards/lobby/duplicate", &op, true, None).await.1["saved"], "lobby-copy");
    let (_, file, _, headers) = call(Method::GET, "/api/admin/boards/lobby/export", &viewer, true, None).await;
    assert_eq!((file["relay_board"].clone(), headers["content-disposition"].to_str().unwrap()), (json!(2), "attachment; filename=\"lobby.relayboard.json\""));
    assert_eq!(call(Method::POST, "/api/admin/boards/import", &op, true, Some(file)).await.1["saved"], "lobby-2");
    assert_eq!(call(Method::POST, "/api/admin/boards/import", &op, true, Some(json!({}))).await.1["error"], "That is not a Relay board file.");
    assert_eq!(call(Method::DELETE, "/api/admin/boards/lobby-2", &op, true, None).await.0, StatusCode::OK);
    assert_eq!(call(Method::DELETE, "/api/admin/boards/lobby-2", &op, true, None).await.0, StatusCode::NOT_FOUND);
    let actions = s.audited("boards").await;
    for want in ["boards.create", "boards.change", "boards.page", "boards.screen_name", "boards.reload", "boards.duplicate", "boards.import", "boards.delete"] {
        assert!(actions.iter().any(|a| a == want), "{want}: {actions:?}");
    }
}

// ---------------------------------------------------------------- a cue starts capture early (#883)

#[tokio::test]
async fn the_picked_cue_starts_capture_only_just_before_a_window_which_then_stops_it() {
    let s = site("schedcue", config(false), vec![]).await;
    let t = now();
    // Opens at t + 30 min and closes at t + 150 min.
    pick(&s, vec![open_around("sun", "Sunday service", t + 5400)]);
    let running = || s.captions.stream_status()["running"].as_bool().unwrap();

    s.scheduler.heard("heard:go", t).await;
    assert!(!running(), "nothing is picked");
    s.settings.save_checked(&json!({"engine_cue": "heard:go"})).unwrap();
    s.scheduler.heard("heard:other", t).await;
    s.scheduler.heard("heard:go", t - 3600).await;
    assert!(!running(), "another cue, or one heard more than an hour early, starts nothing");

    s.scheduler.heard("heard:go", t).await;
    assert!(running());
    s.scheduler.tick(t + 10).await;
    s.scheduler.tick(t + 2400).await;
    assert!(running(), "it runs on into the window");
    s.scheduler.tick(t + 9100).await;
    assert!(!running(), "and the window's end stops it");
}

#[tokio::test]
async fn a_cue_never_lifts_a_hold_and_an_operators_stop_before_the_window_is_kept_until_it_opens() {
    let s = site("schedcuehold", config(false), vec![]).await;
    let op = s.cookie("pat", "admin").await;
    let t = now();
    let running = || s.captions.stream_status()["running"].as_bool().unwrap();
    pick(&s, vec![open_around("sun", "Sunday service", t)]);
    s.settings.save_checked(&json!({"engine_cue": "heard:go"})).unwrap();
    s.scheduler.tick(t).await;
    s.admin(Method::POST, "/api/admin/stop", &op, None).await;
    s.scheduler.heard("heard:go", t + 10).await;
    assert!(!running(), "the operator stopped inside this window");

    pick(&s, vec![open_around("later", "Later", t + 5400)]);
    s.scheduler.heard("heard:go", t).await;
    s.admin(Method::POST, "/api/admin/stop", &op, None).await;
    s.scheduler.tick(t + 10).await;
    assert!(!running(), "stopped by hand: the tick does not start it again before its time");
}

#[tokio::test]
async fn the_cue_is_picked_on_the_schedules_page_from_what_is_offered() {
    let s = site("schedcuepage", config(false), vec![]).await;
    let (viewer, admin) = (s.cookie("view1", "viewer").await, s.cookie("pat", "admin").await);
    let list = s.admin(Method::GET, "/api/admin/schedules", &admin, None).await.json();
    assert_eq!((list["cue"].clone(), list["cues"].clone()), (json!(""), json!([])));
    let path = "/api/admin/schedules-cue";
    assert_eq!(s.admin(Method::PUT, path, &viewer, Some(json!({"cue": ""}))).await.status, StatusCode::FORBIDDEN);
    assert_eq!(s.admin(Method::PUT, path, &admin, Some(json!({"cue": "heard:gone"}))).await.status, StatusCode::NOT_FOUND, "only what is offered can be picked");
    assert_eq!(s.admin(Method::PUT, path, &admin, Some(json!({"cue": 3}))).await.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(s.admin(Method::PUT, path, &admin, Some(json!({"cue": ""}))).await.status, StatusCode::OK);
    assert_eq!(saved(&s)["engine_cue"], "");
}

#[tokio::test]
async fn the_church_and_its_buildings_are_named_moved_between_and_audited() {
    let mut cfg = config(false);
    cfg["blackmagic"] = json!({"devices": [{"id": "aaaa1111", "kind": "atem", "name": "Main ATEM"}]});
    let s = site("buildings", cfg, vec![]).await;
    let acc = Arc::clone(&s.api.acc);
    let show = relay_server::show::start(s.auth.pool().clone(), acc, Arc::new(relay_config::Settings::new(&s.dir.join("config.json"))), s.shutdown.clone()).await.expect("the tables are there");
    let routes = relay_server::screens_routes::routes(Arc::clone(&s.api), Arc::clone(&show)).merge(relay_server::org_routes::routes(Arc::clone(&s.api), Arc::clone(&show)));
    let op = s.cookie("pat", "admin").await;
    let viewer = s.cookie("view1", "viewer").await;
    let call = |method: Method, uri: String, cookie: String, body: Option<Value>| {
        let routes = routes.clone();
        async move {
            let mut req = Request::builder().method(method).uri(uri).header("cookie", cookie).header(header::CONTENT_TYPE, "application/json").body(body.map_or_else(Body::empty, |b| Body::from(b.to_string()))).unwrap();
            req.extensions_mut().insert(Peer { peer: LAN.parse::<SocketAddr>().unwrap(), local_port: 8443, secure: true });
            let (parts, body) = routes.oneshot(req).await.unwrap().into_parts();
            (parts.status, serde_json::from_slice::<Value>(&body.collect().await.unwrap().to_bytes()).unwrap_or(Value::Null))
        }
    };

    // A new install has one building and an unnamed church, and shows no buildings.
    let (status, frame) = call(Method::GET, "/api/admin/buildings".into(), viewer.clone(), None).await;
    assert_eq!(status, StatusCode::OK, "{frame}");
    assert_eq!((frame["several"].clone(), frame["buildings"][0]["name"].clone(), frame["organization"]["name"].clone()), (json!(false), json!("Main building"), json!("")));
    let (org_ref, first_ref) = (frame["organization"]["ref"].as_str().unwrap().to_owned(), frame["buildings"][0]["ref"].as_str().unwrap().to_owned());
    assert!(org_ref.starts_with("org:relay:") && first_ref.starts_with("building:relay:"), "{org_ref} {first_ref}");
    let first = frame["buildings"][0]["id"].as_i64().unwrap();
    assert_eq!(call(Method::GET, "/api/admin/buildings".into(), String::new(), None).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(call(Method::POST, "/api/admin/buildings".into(), viewer.clone(), Some(json!({"name": "x"}))).await.0, StatusCode::FORBIDDEN);

    // Naming the church names the one building too, and neither ref changes.
    let (_, frame) = call(Method::PUT, "/api/admin/organization".into(), op.clone(), Some(json!({"name": "Grace Church"}))).await;
    assert_eq!((frame["organization"]["name"].clone(), frame["buildings"][0]["name"].clone()), (json!("Grace Church"), json!("Grace Church")));
    assert_eq!((frame["organization"]["ref"].clone(), frame["buildings"][0]["ref"].clone()), (json!(org_ref), json!(first_ref)));
    assert_eq!(call(Method::PUT, "/api/admin/organization".into(), op.clone(), Some(json!({"name": "  "}))).await.0, StatusCode::BAD_REQUEST);

    // A second building; the refs stay put when a name changes, and a name is used once.
    let (status, frame) = call(Method::POST, "/api/admin/buildings".into(), op.clone(), Some(json!({"name": "Youth Sanctuary"}))).await;
    assert_eq!((status, frame["several"].clone()), (StatusCode::OK, json!(true)));
    let (youth, youth_ref) = (frame["buildings"][1]["id"].as_i64().unwrap(), frame["buildings"][1]["ref"].as_str().unwrap().to_owned());
    assert_eq!(call(Method::POST, "/api/admin/buildings".into(), op.clone(), Some(json!({"name": "youth sanctuary"}))).await.0, StatusCode::BAD_REQUEST);
    let (_, frame) = call(Method::PUT, format!("/api/admin/buildings/{youth}"), op.clone(), Some(json!({"name": "Youth Hall"}))).await;
    assert_eq!((frame["buildings"][1]["name"].clone(), frame["buildings"][1]["ref"].clone()), (json!("Youth Hall"), json!(youth_ref)));

    // Two buildings can each have a Stage.
    for (building, expected) in [(first, StatusCode::OK), (youth, StatusCode::OK)] {
        assert_eq!(call(Method::POST, "/api/admin/places".into(), op.clone(), Some(json!({"name": "Stage", "building_id": building}))).await.0, expected);
    }
    let (_, frame) = call(Method::GET, "/api/admin/screens".into(), viewer.clone(), None).await;
    let stages: Vec<(Value, Value)> = frame["places"].as_array().unwrap().iter().map(|p| (p["name"].clone(), p["building_id"].clone())).collect();
    assert_eq!(stages, vec![(json!("Stage"), json!(first)), (json!("Stage"), json!(youth))]);
    let youth_stage = frame["places"][1]["id"].as_i64().unwrap();

    // Equipment a module keeps is assigned from here, and the module's own settings hold it.
    let move_gear = |building: &str| json!({"module": "blackmagic", "list": "devices", "id": "aaaa1111", "building": building});
    assert_eq!(call(Method::PUT, "/api/admin/buildings/equipment".into(), op.clone(), Some(move_gear("building:relay:ffffffff"))).await.0, StatusCode::NOT_FOUND);
    assert_eq!(call(Method::PUT, "/api/admin/buildings/equipment".into(), op.clone(), Some(json!({"module": "blackmagic", "list": "devices", "id": "nope", "building": youth_ref}))).await.0, StatusCode::NOT_FOUND);
    let (status, frame) = call(Method::PUT, "/api/admin/buildings/equipment".into(), op.clone(), Some(move_gear(&youth_ref))).await;
    assert_eq!((status, frame["buildings"][1]["equipment"].clone(), frame["buildings"][0]["equipment"].clone()), (StatusCode::OK, json!(1), json!(0)), "{frame}");
    assert_eq!(s.api.settings.get_value()["blackmagic"]["devices"][0]["building"], json!(youth_ref));
    assert_eq!(frame["assigned"]["blackmagic/devices/aaaa1111"], json!(youth_ref));

    // Removing a building that still has things asks where they go, and a name clash stops it.
    assert_eq!(call(Method::DELETE, format!("/api/admin/buildings/{youth}"), op.clone(), None).await, (StatusCode::BAD_REQUEST, json!({"error": "Choose which building its places and equipment go to."})));
    assert_eq!(call(Method::DELETE, format!("/api/admin/buildings/{youth}?move_to={first}"), op.clone(), None).await.0, StatusCode::BAD_REQUEST, "both have a Stage");
    assert_eq!(call(Method::PUT, format!("/api/admin/places/{youth_stage}"), op.clone(), Some(json!({"name": "Youth stage"}))).await.0, StatusCode::OK);
    let (status, frame) = call(Method::DELETE, format!("/api/admin/buildings/{youth}?move_to={first}"), op.clone(), None).await;
    assert_eq!((status, frame["several"].clone(), frame["buildings"][0]["equipment"].clone(), frame["buildings"][0]["places"].clone()), (StatusCode::OK, json!(false), json!(1), json!(2)), "{frame}");
    assert_eq!(s.api.settings.get_value()["blackmagic"]["devices"][0]["building"], json!(first_ref));
    assert_eq!(call(Method::DELETE, format!("/api/admin/buildings/{first}"), op.clone(), None).await, (StatusCode::BAD_REQUEST, json!({"error": "The church needs at least one building."})));

    // A place moves between buildings; moving it back to a building that has its name is refused.
    let (_, frame) = call(Method::POST, "/api/admin/buildings".into(), op.clone(), Some(json!({"name": "Fellowship Hall"}))).await;
    let hall = frame["buildings"][1]["id"].as_i64().unwrap();
    assert_eq!(call(Method::PUT, format!("/api/admin/places/{youth_stage}/building"), op.clone(), Some(json!({"building_id": hall}))).await.0, StatusCode::OK);
    assert_eq!(call(Method::PUT, format!("/api/admin/places/{youth_stage}/building"), op.clone(), Some(json!({"building_id": 999}))).await.0, StatusCode::NOT_FOUND);

    let audit = s.audited("").await;
    for action in ["org.rename", "buildings.create", "buildings.rename", "buildings.assign", "buildings.delete", "buildings.move_place"] {
        assert!(audit.iter().any(|a| a == action), "{action} was not audited: {audit:?}");
    }

    // SHOW-13: nothing moves to the building that is going.
    assert_eq!(call(Method::DELETE, format!("/api/admin/buildings/{first}?move_to={first}"), op.clone(), None).await, (StatusCode::BAD_REQUEST, json!({"error": "Choose a different building to move things to."})));

    // SHOW-12: removing the oldest building hands the next one's own caption settings to the church.
    let (_, frame) = call(Method::GET, "/api/admin/buildings".into(), viewer.clone(), None).await;
    let hall_ref = frame["buildings"][1]["ref"].as_str().unwrap().to_owned();
    relay_captions::engine::Settings::save(&*s.api.settings, &json!({"building_captions": {hall_ref.as_str(): {"audio_lane": "3", "engine_cue": "hall"}}})).unwrap();
    assert_eq!(call(Method::DELETE, format!("/api/admin/buildings/{first}?move_to={hall}"), op.clone(), None).await.0, StatusCode::OK);
    let now = s.api.settings.get_value();
    assert_eq!((now["audio_lane"].clone(), now["engine_cue"].clone(), now["targets"]["SPANISH"]["enabled"].clone()), (json!(3), json!("hall"), json!(false)));
    assert!(now["building_captions"].get(&hall_ref).is_none(), "{}", now["building_captions"]);
}

// ---------------------------------------------------------------- captions in two buildings at once (#1025)

#[tokio::test]
async fn two_buildings_caption_at_once_and_one_stops_without_the_other() {
    let mut cfg = config(true);
    cfg["targets"]["FRENCH"] = json!({"enabled": false});
    let s = site_in("twobuildings", cfg, vec![say("In the first room")], false, true).await;
    let op = s.cookie("pat", "admin").await;
    let org = relay_show::org::Org::new(s.auth.pool().clone());
    let youth = org.building_add("Youth Hall").await.unwrap()["ref"].as_str().unwrap().to_owned();
    s.settings.save_checked(&json!({"building_captions": {youth.as_str(): {"audio_lane": "2", "targets": {"FRENCH": {"enabled": true}}}}})).unwrap();

    assert_eq!(s.admin(Method::POST, "/api/admin/start", &op, None).await.status, StatusCode::OK);
    assert_eq!(s.admin(Method::POST, &format!("/api/admin/start?building={youth}"), &op, None).await.status, StatusCode::OK);
    let both = s.api.campus.all();
    assert_eq!(both.len(), 2);
    until("both run at once", || both.iter().all(|b| b.captions.stream_status()["running"] == true)).await;
    assert_eq!((s.lane.lock().unwrap().clone(), s.other_lane.lock().unwrap().clone()), ("1".to_owned(), "2".to_owned()), "each hears its own lane");

    // Each building offers its own languages, and a building that is not one is refused.
    let first = s.viewer("/api/targets").await.json().to_string();
    let second = s.viewer(&format!("/api/targets?building={youth}")).await.json().to_string();
    assert!(first.contains("SPANISH") && !first.contains("FRENCH"), "{first}");
    assert!(second.contains("FRENCH") && !second.contains("SPANISH"), "{second}");
    assert_eq!(s.admin(Method::POST, "/api/admin/start?building=Gym", &op, None).await.status, StatusCode::NOT_FOUND);

    assert_eq!(s.admin(Method::POST, &format!("/api/admin/stop?building={youth}"), &op, None).await.status, StatusCode::OK);
    assert_eq!(both[0].captions.stream_status()["running"], true, "the first building carries on");
    assert_eq!(both[1].captions.stream_status()["running"], false);

    assert_eq!(s.admin(Method::POST, &format!("/api/admin/start?building={youth}"), &op, None).await.status, StatusCode::OK);
    assert_eq!(s.admin(Method::POST, "/api/admin/stop", &op, None).await.status, StatusCode::OK);
    assert_eq!(both[0].captions.stream_status()["running"], false);
    assert_eq!(both[1].captions.stream_status()["running"], true, "stopping the first leaves the other running");
    both[1].captions.stop().await;

    // What another building captions is changed here; the first building's is not, and a role without the permission is refused.
    let uri = format!("/api/admin/captions/buildings/{youth}");
    let changed = s.admin(Method::PUT, &uri, &op, Some(json!({"audio_lane": 3, "schedules": ["schedule:relay:none"]}))).await;
    assert_eq!(changed.status, StatusCode::OK);
    let second = changed.json()["buildings"][1].clone();
    assert_eq!((second["audio_lane"].clone(), second["schedules"].clone(), second["name"].clone()), (json!("3"), json!([]), json!("Youth Hall")));
    assert_eq!(s.settings.get_value()["audio_lane"], 1, "the first building keeps its lane");
    assert_eq!(s.admin(Method::PUT, &uri, &op, Some(json!({"audio_lane": "40"}))).await.status, StatusCode::BAD_REQUEST);
    let viewer = s.cookie("view1", "viewer").await;
    assert_eq!(s.admin(Method::PUT, &uri, &viewer, Some(json!({"audio_lane": "4"}))).await.status, StatusCode::FORBIDDEN);
    assert_eq!(org.ref_of_key("place:relay:999999").await.unwrap(), None);

    let base = s.settings.recordings_path_for(&s.settings.get_value());
    let own = base.join("buildings").join(youth.rsplit(':').next().unwrap());
    let runs = |folder: &Path| std::fs::read_dir(folder).map_or(0, |d| d.filter_map(Result::ok).filter(|e| e.file_name() != "buildings").count());
    assert!(runs(&base) >= 1 && runs(&own) >= 1, "each building records into its own folder");
}

#[tokio::test]
async fn the_saved_blocklist_is_shown_before_captions_are_ever_started() {
    let s = site("blocklist-boot", json!({"test_blocklist_file": "darn\nheck\n"}), vec![]).await;
    let admin = s.cookie("pat", "admin").await;
    let status = s.admin(Method::GET, "/api/admin/status", &admin, None).await.json();
    assert_eq!(status["blocklist"], json!(["darn", "heck"]), "{status}");
}

#[tokio::test]
async fn a_stopped_window_stays_stopped_when_it_is_edited_or_briefly_not_there() {
    let s = site("schedheld", config(false), vec![]).await;
    let t = now();
    let window = open_around("sun", "Sunday service", t);
    pick(&s, vec![window.clone()]);
    s.scheduler.tick(t).await;
    s.captions.stop().await;
    s.scheduler.manual_stop();
    // Gone for a tick, as when Planning Center is switched off.
    pick(&s, vec![]);
    s.scheduler.tick(t + 10).await;
    // Unreadable for a tick.
    let path = s.dir.join("config.json");
    let kept = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, "{").unwrap();
    s.scheduler.tick(t + 20).await;
    std::fs::write(&path, kept).unwrap();
    // Back with another start.
    let mut moved = window;
    moved["windows"][0]["start_time"] = open_around("x", "x", t - 600)["windows"][0]["start_time"].clone();
    pick(&s, vec![moved]);
    s.scheduler.tick(t + 30).await;
    assert!(!s.captions.stream_status()["running"].as_bool().unwrap());
    assert_eq!(s.starts.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_schedule_an_automation_rule_names_is_not_deleted() {
    let s = site("schedrule", config(false), vec![]).await;
    let admin = s.cookie("pat", "admin").await;
    let sid = s.admin(Method::POST, "/api/admin/schedules", &admin, Some(sunday_service())).await.json()["schedules"][0]["id"].as_str().unwrap().to_owned();
    s.settings.save_checked(&json!({"engine_schedules": [], "automation": {"rules": [{"name": "Lights", "trigger": {"kind": "schedule.opened", "value": "Sunday service"}}]}})).unwrap();
    let r = s.admin(Method::DELETE, &format!("/api/admin/schedules/{sid}"), &admin, None).await;
    assert_eq!((r.status, r.json()["used_by"].clone()), (StatusCode::CONFLICT, json!([{"where": "Automation", "what": "Rule Lights"}])));
}

// ---------------------------------------------------------------- audit findings

/// While this is held no file can be made in the folder, so config.json cannot be written (the database, already open, still can).
#[cfg(unix)]
struct Full(PathBuf);

#[cfg(unix)]
impl Full {
    fn disk(dir: &Path) -> Self {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o500)).unwrap();
        Self(dir.to_owned())
    }
}

#[cfg(unix)]
impl Drop for Full {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o700));
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_language_that_cannot_be_saved_is_not_reported_as_switched() {
    let s = site("target-full", config(false), vec![]).await;
    let op = s.cookie("pat", "admin").await;
    let _full = Full::disk(&s.dir);
    let r = s.admin(Method::POST, "/api/admin/target/french", &op, Some(json!({"enabled": true}))).await;
    assert_eq!(r.status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(r.json()["detail"], "The language could not be saved right now. Try again in a moment.");
    assert!(s.audited("session.target").await.is_empty());
}

#[tokio::test]
async fn saving_the_same_caption_timing_again_does_not_restart_captions() {
    let s = site("same-timing", config(false), vec![]).await;
    let op = s.cookie("pat", "admin").await;
    let appearance = |idle: f64| json!({"default_font_px": 52, "realtime": {"segment_idle_s": idle}, "source_language": "ENGLISH"});
    s.admin(Method::POST, "/api/admin/config", &op, Some(appearance(2.0))).await;
    s.admin(Method::POST, "/api/admin/start", &op, None).await;
    let started = s.starts.load(Ordering::SeqCst);
    assert_eq!(s.admin(Method::POST, "/api/admin/config", &op, Some(appearance(2.0))).await.status, StatusCode::OK);
    assert_eq!(s.starts.load(Ordering::SeqCst), started, "nothing about the sound changed");
    assert_eq!(s.admin(Method::POST, "/api/admin/config", &op, Some(appearance(3.0))).await.status, StatusCode::OK);
    assert_eq!(s.starts.load(Ordering::SeqCst), started + 1, "a changed timing is applied");
    s.captions.stop().await;
}

#[tokio::test]
async fn an_unknown_language_is_refused_and_a_null_key_is_removed() {
    let s = site("refused-language", config(false), vec![]).await;
    let op = s.cookie("pat", "owner").await;
    let r = s.admin(Method::POST, "/api/admin/config", &op, Some(json!({"source_language": "KLINGON"}))).await;
    assert_eq!((r.status, r.json()["detail"].clone()), (StatusCode::BAD_REQUEST, json!("Relay cannot listen for that language.")));
    let r = s.admin(Method::POST, "/api/admin/config", &op, Some(json!({"vercel_api_key": "vk-test"}))).await;
    assert_eq!(r.json()["config"]["vercel_api_key_set"], true, "{}", r.json());
    let r = s.admin(Method::POST, "/api/admin/config", &op, Some(json!({"vercel_api_key": null}))).await;
    assert_eq!(r.json()["config"]["vercel_api_key_set"], false, "{}", r.json());
}

#[cfg(unix)]
#[tokio::test]
async fn a_save_with_a_blocklist_is_kept_or_refused_whole() {
    // The list is in a folder of its own, so it can be written while config.json cannot.
    let mut cfg = config(false);
    cfg["blocklist_file"] = json!("lists/blocklist.txt");
    let s = site("blocklist-whole", cfg, vec![]).await;
    let op = s.cookie("pat", "admin").await;
    std::fs::create_dir(s.dir.join("lists")).unwrap();
    let list = s.dir.join("lists/blocklist.txt");
    let save = json!({"blocklist": "heck", "default_font_px": 60});

    // The settings cannot be written: the blocklist file is put back, and nothing is applied.
    std::fs::write(&list, "darn\n").unwrap();
    let full = Full::disk(&s.dir);
    assert_eq!(s.admin(Method::POST, "/api/admin/config", &op, Some(save.clone())).await.status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(std::fs::read_to_string(&list).unwrap(), "darn\n");
    drop(full);

    // The blocklist cannot be written: the other settings are not saved either.
    std::fs::remove_file(&list).unwrap();
    std::fs::create_dir(&list).unwrap();
    assert_eq!(s.admin(Method::POST, "/api/admin/config", &op, Some(save)).await.status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_ne!(s.settings.get_value()["default_font_px"], 60);
}

#[tokio::test]
async fn a_role_held_in_one_building_reaches_that_buildings_recordings() {
    let s = site_in("building-recordings", config(false), vec![], false, true).await;
    let org = relay_show::org::Org::new(s.auth.pool().clone());
    let youth = org.building_add("Youth Hall").await.unwrap()["ref"].as_str().unwrap().to_owned();
    let user = s.auth.create_user(NewUser { username: "youthop", name: "youthop", role: "viewer", password: password(), temporary: false }, None).await.unwrap();
    s.auth.set_building_roles(user.id, &std::collections::BTreeMap::from([(youth.clone(), "operator".to_owned())]), None).await.unwrap();
    let cookie = format!("relay_admin={}", s.auth.start_session(&user, "password", None, "").await.unwrap().token);
    let there = s.admin(Method::GET, &format!("/api/admin/recordings?building={youth}"), &cookie, None).await;
    assert_eq!(there.status, StatusCode::OK);
    assert_eq!(there.json()["runs"], json!([]));
    let gone = s.admin(Method::GET, &format!("/api/admin/recordings/20260101-000000?building={youth}"), &cookie, None).await;
    assert_eq!(gone.status, StatusCode::NOT_FOUND, "let in, and there is no such run");
    assert_eq!(s.admin(Method::GET, "/api/admin/recordings", &cookie, None).await.status, StatusCode::FORBIDDEN, "not the first building's");
    let delete = s.admin(Method::DELETE, &format!("/api/admin/recordings/20260101-000000?building={youth}"), &cookie, None).await;
    assert_eq!(delete.status, StatusCode::FORBIDDEN, "deleting is more than an operator holds");
}

#[tokio::test]
async fn only_a_chosen_language_pins_a_screen_or_an_overlay() {
    let s = site("screenpin", config(false), vec![]).await;
    let op = s.cookie("pat", "admin").await;
    s.admin(Method::POST, "/api/admin/start", &op, None).await;
    let page = |uri: &'static str| async { String::from_utf8(s.viewer(uri).await.body).unwrap() };
    let filled = page("/screen").await;
    assert!(filled.contains(r#"data-lang="SPANISH""#) && filled.contains(r#"screenLang: """#), "{filled}");
    assert!(page("/screen?lang=spanish").await.contains(r#"screenLang: "SPANISH""#));
    let filled = page("/overlay").await;
    assert!(filled.contains(r#"data-lang="SPANISH""#) && filled.contains(r#"overlayLang: """#), "{filled}");
    assert!(page("/overlay?lang=spanish").await.contains(r#"overlayLang: "SPANISH""#));
    s.captions.stop().await;
}

#[tokio::test]
async fn a_panels_check_in_says_when_a_service_is_on_so_an_update_waits() {
    let s = site("busy", config(false), vec![]).await;
    let show = relay_server::show::start(s.auth.pool().clone(), Arc::clone(&s.api.acc), Arc::new(relay_config::Settings::new(&s.dir.join("config.json"))), s.shutdown.clone()).await.expect("the tables are there");
    let campus = Arc::clone(&s.api.campus);
    show.add_busy(Box::new(move || campus.all().iter().any(|site| site.captions.running())));
    let routes = relay_server::show::routes(show);
    let check_in = || {
        let routes = routes.clone();
        async move {
            let body = json!({"id": "a".repeat(32), "name": "Booth", "version": "0.2.0"}).to_string();
            let mut req = Request::builder().method(Method::POST).uri("/api/panels/checkin").header(header::CONTENT_TYPE, "application/json").body(Body::from(body)).unwrap();
            req.extensions_mut().insert(Peer { peer: LAN.parse::<SocketAddr>().unwrap(), local_port: 8000, secure: false });
            let (_, body) = routes.oneshot(req).await.unwrap().into_parts();
            serde_json::from_slice::<Value>(&body.collect().await.unwrap().to_bytes()).unwrap()["busy"].clone()
        }
    };
    let op = s.cookie("pat", "admin").await;
    assert_eq!(check_in().await, json!(false));
    s.admin(Method::POST, "/api/admin/start", &op, None).await;
    assert_eq!(check_in().await, json!(true));
    s.captions.stop().await;
    assert_eq!(check_in().await, json!(false));
}
