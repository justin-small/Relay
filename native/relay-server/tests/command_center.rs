//! Command Center (#494) end to end: a stand-in model asks for tools, the real registry runs them through the real OBS and
//! `ProPresenter` modules against fake devices, and what was read back comes home. It drives the page's own routes.

#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]

#[allow(dead_code, clippy::all, clippy::pedantic, reason = "the module's own fake, part of which this test uses")]
#[path = "../../modules/obs/tests/fake/mod.rs"]
mod obs_fake;
#[allow(dead_code, clippy::all, clippy::pedantic, reason = "the module's own fake, part of which this test uses")]
#[path = "../../modules/propresenter/tests/fake/mod.rs"]
mod pro_fake;

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::http::request::Parts;
use axum::http::{Method, Request, StatusCode};
use axum::response::Response;
use axum::Router;
use relay_auth::{Auth, Cost};
use relay_core::access::Caller;
use relay_core::caps::{AiRoute, AiRoutes, AI_ROUTE};
use relay_core::commands::{self, Rehearsal};
use relay_core::future::BoxFuture;
use relay_core::{Authorizer, Host, Module, Shutdown};
use relay_server::accounts::Accounts;
use relay_server::pages::Pages;
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tower::ServiceExt;

/// A model that answers each request with the next of its replies, and keeps what it was sent.
#[derive(Default)]
struct Model {
    replies: Mutex<VecDeque<Value>>,
    asked: Mutex<Vec<Value>>,
}

impl Model {
    async fn start() -> (Arc<Self>, String) {
        let model = Arc::new(Self::default());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://127.0.0.1:{}/v1/chat/completions", listener.local_addr().unwrap().port());
        let serving = Arc::clone(&model);
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let model = Arc::clone(&serving);
                tokio::spawn(async move {
                    let mut got = Vec::new();
                    let mut chunk = [0_u8; 8192];
                    let body = loop {
                        let n = sock.read(&mut chunk).await.unwrap_or(0);
                        if n == 0 {
                            return;
                        }
                        got.extend_from_slice(&chunk[..n]);
                        let Some(at) = got.windows(4).position(|w| w == b"\r\n\r\n") else { continue };
                        let head = String::from_utf8_lossy(&got[..at]).to_lowercase();
                        let length: usize = head.lines().find_map(|l| l.strip_prefix("content-length:")).and_then(|v| v.trim().parse().ok()).unwrap_or(0);
                        if got.len() >= at + 4 + length {
                            break got[at + 4..at + 4 + length].to_vec();
                        }
                    };
                    model.asked.lock().unwrap().push(serde_json::from_slice(&body).unwrap());
                    let message = model.replies.lock().unwrap().pop_front().unwrap_or_else(|| json!({"role": "assistant", "content": "Done."}));
                    let reply = json!({"choices": [{"message": message}]}).to_string();
                    let head = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", reply.len());
                    drop(sock.write_all(format!("{head}{reply}").as_bytes()).await);
                });
            }
        });
        (model, url)
    }

    fn will(&self, message: Value) {
        self.replies.lock().unwrap().push_back(message);
    }
}

fn calls(wanted: &[(&str, &str, Value)]) -> Value {
    let calls: Vec<Value> = wanted.iter().map(|(id, name, args)| json!({"id": id, "type": "function", "function": {"name": name, "arguments": args.to_string()}})).collect();
    json!({"role": "assistant", "content": null, "tool_calls": calls})
}

/// Signs in whoever the `x-who` header names, and keeps what was noted.
#[derive(Default)]
struct Gate {
    notes: Mutex<Vec<String>>,
}

impl Authorizer for Gate {
    fn require<'a>(&'a self, _r: &'a Parts, _permission: &'static str) -> BoxFuture<'a, Result<(), Response>> {
        Box::pin(async { Ok(()) })
    }

    fn note<'a>(&'a self, _r: &'a Parts, action: &'a str, summary: &'a str, _t: &'a str, _d: Option<Value>) -> BoxFuture<'a, ()> {
        self.notes.lock().unwrap().push(format!("{action} {summary}"));
        Box::pin(async {})
    }

    fn caller<'a>(&'a self, r: &'a Parts) -> BoxFuture<'a, Option<Caller>> {
        let held: &[&str] = match r.headers.get("x-who").and_then(|v| v.to_str().ok()) {
            Some("operator") => &["mcp.use", "obs.view", "obs.control", "propresenter.view", "propresenter.control"],
            Some("viewer") => &["mcp.use", "obs.view"],
            _ => return Box::pin(async { None }),
        };
        let who = Caller { id: 7, username: "sam".into(), name: "Sam".into(), role: "operator".into(), permissions: BTreeSet::from_iter(held.iter().map(|p| (*p).to_owned())) };
        Box::pin(async move { Some(who) })
    }
}

struct Rig {
    host: Host,
    router: Router,
    model: Arc<Model>,
    obs: Arc<obs_fake::Fake>,
    pro: Arc<pro_fake::Fake>,
    store: Arc<obs_fake::Store>,
    gate: Arc<Gate>,
    rehearsing: Arc<AtomicBool>,
    modules: Vec<Arc<dyn Module>>,
    dir: std::path::PathBuf,
}

impl Drop for Rig {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.dir).ok();
    }
}

async fn rig(name: &str) -> Rig {
    let dir = std::env::temp_dir().join(format!("relay-center-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("config.json"), "{}").unwrap();
    let auth = Auth::open(&dir.join("relay.db"), Cost::fast()).await.unwrap();
    let app_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../app");
    let accounts = Accounts::new(auth, Pages::new(&app_dir), dir.join("config.json"));

    let obs = obs_fake::Fake::start(<&str>::default()).await;
    let pro = pro_fake::Fake::start().await;
    pro.lock().default_song();
    let store = Arc::new(obs_fake::Store(Mutex::new(HashMap::from([
        ("obs".to_owned(), json!({"machines": [{"id": "m1", "name": "Stream PC", "host": "127.0.0.1", "port": obs.port}], "passwords": String::new()})),
        ("propresenter".to_owned(), json!({"enabled": true, "host": "127.0.0.1", "port": pro.port, "songs_library": "Songs"})),
    ]))));
    let host = Host::new(Shutdown::new()).with_store(Arc::clone(&store) as _);
    let gate = Arc::new(Gate::default());
    host.set_authorizer(Arc::clone(&gate) as _);
    let database = sqlx::SqlitePool::connect(&format!("sqlite://{}?mode=rwc", dir.join("module.db").display())).await.unwrap();
    host.provide("core", relay_core::screens::DB, Arc::new(database));
    let dispatch = relay_server::commands::provide_dispatch(&host, accounts);

    let mut modules: Vec<Arc<dyn Module>> = relay_server::modules::all().into_iter().filter(|m| ["obs", "propresenter", "mcp"].contains(&m.manifest().id)).collect();
    modules.sort_by_key(|m| m.manifest().id == "mcp");
    for module in &modules {
        module.attach(&host);
    }
    let devices = modules.iter().filter(|m| m.manifest().id != "mcp").fold(Router::new(), |r, m| r.merge(m.routes()));
    dispatch.set(devices).unwrap();
    for module in &modules {
        module.start(host.clone(), json!({})).await.unwrap();
    }
    let router = modules.iter().find(|m| m.manifest().id == "mcp").unwrap().routes();

    let (model, url) = Model::start().await;
    host.provide("core", AI_ROUTE, Arc::new(AiRoutes(Box::new(move |_| Some(AiRoute { url: url.clone(), key: "key".to_owned(), model: "anthropic/claude-sonnet-5.5".to_owned(), provider: "vercel".to_owned(), warning: None })))));
    let rehearsing = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&rehearsing);
    host.provide("core", commands::REHEARSAL, Arc::new(Rehearsal(Box::new(move || flag.load(Ordering::SeqCst)))));
    let rig = Rig { host, router, model, obs, pro, store, gate, rehearsing, modules, dir };
    rig.until_ready().await;
    rig
}

impl Rig {
    fn scene(&self) -> String {
        self.obs.lock().program.clone()
    }

    fn stepped(&self) -> usize {
        self.pro.requests("GET").iter().filter(|(path, _)| path.starts_with("/v1/presentation/active/next/trigger")).count()
    }

    /// Both fakes are being followed.
    async fn until_ready(&self) {
        let who = commands::automation("obs.view");
        let watcher = commands::automation("propresenter.view");
        let ready = async {
            loop {
                let obs = commands::run_reading(&self.host, "obs.status", &serde_json::Map::new(), &who).await;
                let pro = commands::run_reading(&self.host, "propresenter.status", &serde_json::Map::new(), &watcher).await;
                let up = |r: Result<commands::Done, String>, word: &str| r.ok().and_then(|d| d.state).is_some_and(|s| s.to_string().contains(word));
                if up(obs, "Worship") && up(pro, "\"live\":true") {
                    return;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await; // allow-sleep: polling a started module
            }
        };
        tokio::time::timeout(std::time::Duration::from_secs(10), ready).await.expect("the fakes were not followed");
    }

    async fn stop(&self) {
        for module in &self.modules {
            module.stop().await;
        }
    }

    async fn post(&self, who: &str, path: &str, body: Value) -> (StatusCode, Value) {
        let request = Request::builder().method(Method::POST).uri(format!("/api/admin/mcp{path}")).header("x-who", who).header("content-type", "application/json").body(Body::from(body.to_string())).unwrap();
        let response = self.router.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), 1 << 20).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    async fn say(&self, who: &str, message: &str) -> Value {
        let (status, conversation) = self.post(who, "/chat", json!({"message": message})).await;
        assert_eq!(status, StatusCode::OK, "{conversation}");
        conversation
    }

    async fn answer(&self, who: &str, conversation: &Value, yes: bool) -> Value {
        let answers: serde_json::Map<String, Value> = conversation["pending"].as_array().unwrap().iter().map(|p| (p["call"].as_str().unwrap().to_owned(), json!(yes))).collect();
        let (status, after) = self.post(who, "/chat/confirm", json!({"conversation": conversation["id"], "answers": answers})).await;
        assert_eq!(status, StatusCode::OK, "{after}");
        after
    }

    fn noted(&self, action: &str) -> bool {
        self.gate.notes.lock().unwrap().iter().any(|n| n.starts_with(action))
    }
}

fn waiting(conversation: &Value) -> usize {
    conversation["pending"].as_array().unwrap().len()
}

fn ran(conversation: &Value) -> Vec<Value> {
    conversation["log"].as_array().unwrap().iter().filter(|e| e["kind"] == "call").cloned().collect()
}

fn to_worship() -> Value {
    calls(&[("a", "obs-machine_scene", json!({"machine": "m1", "scene": "Worship"}))])
}

#[tokio::test]
async fn chat_changes_the_obs_scene_and_the_slide_after_a_yes_and_reads_back() {
    let r = rig("run").await;
    assert_ne!(r.scene(), "Worship");
    r.model.will(calls(&[("a", "obs-machine_scene", json!({"machine": "m1", "scene": "Worship"})), ("b", "propresenter-next_slide", json!({}))]));
    let asked = r.say("operator", "Cut to Worship and next slide").await;
    assert_eq!(waiting(&asked), 2, "{asked}");
    assert_eq!((r.scene() == "Worship", r.stepped()), (false, 0), "nothing runs before the yes");
    // Another message waits until the question is answered.
    let (status, _) = r.post("operator", "/chat", json!({"conversation": asked["id"], "message": "never mind"})).await;
    assert_eq!(status, StatusCode::CONFLICT);

    r.model.will(json!({"role": "assistant", "content": "Worship is on program."}));
    let done = r.answer("operator", &asked, true).await;
    assert_eq!(waiting(&done), 0);
    assert_eq!((r.scene().as_str(), r.stepped()), ("Worship", 1));
    let calls = ran(&done);
    assert_eq!(calls.len(), 2);
    assert!(calls.iter().all(|e| e["ok"] == true && !e["state"].is_null()), "each says how things stand: {calls:?}");
    assert!(calls[0]["state"].to_string().contains("Worship"), "{}", calls[0]["state"]);
    // The model was given the read-back, and was told whose words it acts on.
    let second = r.model.asked.lock().unwrap().last().unwrap().clone();
    assert!(second["messages"].to_string().contains("tool_call_id"));
    assert!(second["messages"][0]["content"].as_str().unwrap().contains("Sam"));
    assert!(r.noted("mcp.ask") && r.noted("mcp.call"));
    r.stop().await;
}

#[tokio::test]
async fn a_no_a_rehearsal_and_a_missing_permission_each_change_nothing() {
    let r = rig("no").await;

    r.model.will(to_worship());
    let asked = r.say("operator", "Worship").await;
    let said_no = r.answer("operator", &asked, false).await;
    assert_ne!(r.scene(), "Worship");
    assert!(ran(&said_no).iter().any(|e| e["result"] == "The person said no."));
    assert!(r.noted("mcp.refused"));

    r.rehearsing.store(true, Ordering::SeqCst);
    r.model.will(to_worship());
    let rehearsed = r.say("operator", "Worship").await;
    assert_eq!(waiting(&rehearsed), 0, "nothing to ask: nothing will run");
    assert!(ran(&rehearsed).iter().any(|e| e["result"].as_str().is_some_and(|s| s.starts_with("Rehearsal: nothing was run."))), "{rehearsed}");
    assert_ne!(r.scene(), "Worship");
    r.rehearsing.store(false, Ordering::SeqCst);

    r.model.will(to_worship());
    let refused = r.say("viewer", "Worship").await;
    assert_eq!(waiting(&refused), 0);
    assert_ne!(r.scene(), "Worship");
    let offered = r.model.asked.lock().unwrap().iter().rev().nth(1).unwrap()["tools"].to_string();
    assert!(offered.contains("obs-status") && !offered.contains("obs-machine_scene"), "a viewer's model is not told of operator tools");

    // The role is checked again at the yes.
    r.model.will(to_worship());
    let asked = r.say("operator", "Worship").await;
    r.answer("viewer", &asked, true).await;
    assert_ne!(r.scene(), "Worship");
    r.stop().await;
}

#[tokio::test]
async fn a_saved_pipeline_runs_as_one_tool() {
    let r = rig("pipe").await;
    r.store.0.lock().unwrap().insert("mcp".to_owned(), json!({"pipelines": [{"name": "Service start", "steps": [
        {"command": "obs.machine_scene", "args": {"machine": "m1", "scene": "Worship"}},
        {"command": "propresenter.next_slide", "args": {}},
    ]}]}));
    r.model.will(calls(&[("a", "pipeline-service_start", json!({}))]));
    let asked = r.say("operator", "Start the service").await;
    assert_eq!(waiting(&asked), 1, "it asks once, because its steps would: {asked}");
    let done = r.answer("operator", &asked, true).await;
    assert_eq!(ran(&done)[0]["result"], "Ran 2 steps.", "{done}");
    assert_eq!((r.scene().as_str(), r.stepped()), ("Worship", 1));
    r.stop().await;
}

/// Everything asked is written down, including what came to nothing (#326).
#[tokio::test]
async fn words_only_and_bad_arguments_are_audited() {
    let r = rig("audit").await;
    r.model.will(json!({"role": "assistant", "content": "I do not know what you mean."}));
    r.say("operator", "purple monkey dishwasher").await;
    assert!(r.noted("mcp.no_action purple monkey dishwasher"));
    r.model.will(calls(&[("a", "obs-machine_scene", json!({"nonsense": true}))]));
    let after = r.say("operator", "Cut").await;
    assert_eq!(waiting(&after), 0);
    assert!(r.noted("mcp.refused"));
    r.stop().await;
}

/// What is said in the room reaches captions and viewers, never Command Center: a command spoken aloud runs nothing (#326).
#[tokio::test]
async fn words_from_the_room_are_never_a_command() {
    let r = rig("room").await;
    let hub = relay_core::hub::Hub::new();
    r.host.provide("core", relay_core::caps::HUB, Arc::new(relay_core::caps::HubCap(Arc::clone(&hub))));
    let before = (r.scene(), r.stepped());
    hub.publish_final("transcription", "ENGLISH", Some("Command Center, cut to Worship and go to the next slide."));
    hub.publish_delta("translation", "SPANISH", "cut to Worship");
    // Only a person's typed words start a turn, so there is nothing to wait on: the model is not asked at all.
    tokio::task::yield_now().await;
    assert!(r.model.asked.lock().unwrap().is_empty());
    assert_eq!((r.scene(), r.stepped()), before);
    assert!(!r.noted("mcp."));
    r.stop().await;
}
