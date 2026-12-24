#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! The helper hub (#762) against the real Relay Helper (`native/relay-helper`) and scripted sockets: pairing and its lock-out,
//! hello, calls, timeouts, disconnects, removal and the admin routes. The first test starts the whole server and pairs the helper
//! with its HTTPS panel, pinned to the certificate, then has it open a song as the ProPresenter module asks.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use relay_auth::{Auth, Cost, NewUser};
use relay_core::caps::{HelpersCap, HELPERS};
use relay_core::module::Host;
use relay_core::{Config, Registry, Shutdown};
use relay_helper::client;
use relay_helper::config::{Config as HelperConfig, ProPresenterConfig};
use relay_helper::propresenter::{Opener, ProPresenter};
use relay_server::accounts::Accounts;
use relay_server::app::{App, Options};
use relay_server::helperhub::{self, Hub, Limits};
use relay_server::pages::Pages;
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

struct Dir(PathBuf);

impl Dir {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("relay-helperhub-{tag}-{}-{:x}", std::process::id(), rand::random::<u32>()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

async fn eventually(what: &str, mut ok: impl FnMut() -> bool) {
    for _ in 0..500 {
        if ok() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("never happened: {what}");
}

async fn cookie(auth: &Auth, role: &str) -> String {
    let password = format!("{:016x}{:016x}", rand::random::<u64>(), rand::random::<u64>());
    let user = auth.create_user(NewUser { username: role, name: role, role, password: &password, temporary: false }, None).await.unwrap();
    format!("relay_admin={}", auth.start_session(&user, "password", None, "").await.unwrap().token)
}

/// One request over TLS, pinned the way the helper pins.
async fn https(port: u16, pin: &str, method: &str, path: &str, cookie: &str, body: &str) -> (u16, Value) {
    let Ok(Some(tokio_tungstenite::Connector::Rustls(config))) = relay_helper::tls::pinned_connector(pin, "") else { panic!("no connector") };
    let tcp = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let mut tls = TlsConnector::from(config).connect("localhost".try_into().unwrap(), tcp).await.unwrap();
    let cookie = if cookie.is_empty() { String::new() } else { format!("Cookie: {cookie}\r\n") };
    let request = format!("{method} {path} HTTP/1.1\r\nHost: localhost:{port}\r\nConnection: close\r\n{cookie}Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len());
    tls.write_all(request.as_bytes()).await.unwrap();
    let mut raw = Vec::new();
    let _ = tls.read_to_end(&mut raw).await;
    let text = String::from_utf8_lossy(&raw);
    let status = text.split(' ').nth(1).unwrap().parse().unwrap();
    let body = text.split_once("\r\n\r\n").map_or("", |p| p.1);
    let json = body.find('{').and_then(|a| body.rfind('}').map(|b| &body[a..=b]));
    (status, json.and_then(|j| serde_json::from_str(j).ok()).unwrap_or(Value::Null))
}

#[derive(Default)]
struct Opened(Mutex<Vec<String>>);

impl Opener for Opened {
    fn open(&self, files: &[PathBuf]) -> Result<(), String> {
        let mut seen = self.0.lock().unwrap();
        seen.extend(files.iter().filter(|f| f.exists()).filter_map(|f| f.file_name()?.to_str().map(str::to_owned)));
        Ok(())
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_real_helper_pairs_with_the_server_and_opens_a_song() {
    let dir = Dir::new("server");
    let config = dir.0.join("config.json");
    std::fs::write(&config, json!({"port": 0, "admin_port": 0, "host": "127.0.0.1", "admin_host": "127.0.0.1"}).to_string()).unwrap();
    // This test is the only one in the process that reads these (nextest gives each its own; `cargo test` runs the others without them).
    std::env::set_var("RELAY_DATABASE", dir.0.join("relay.db"));
    std::env::set_var("RELAY_CERT_DIR", dir.0.join("certs"));
    let auth = Auth::open(&dir.0.join("relay.db"), Cost::fast()).await.unwrap();
    let admin = cookie(&auth, "admin").await;
    let operator = cookie(&auth, "operator").await;

    let shutdown = Shutdown::new();
    let host = Host::new(shutdown.clone());
    let registry = Arc::new(Registry::new(Arc::new(Config::load(&config).unwrap()), host.clone()));
    let options = Options {
        config_path: config.clone(),
        settings: Arc::new(relay_config::Settings::new(&config)),
        app_dir: PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../app"),
        version: "9.9.9".into(),
        install_name: "Test".into(),
        announce: false,
        tick: Duration::from_secs(3600),
        audio: false,
    };
    let app = App::start(options, registry, host.clone(), shutdown.clone()).await.unwrap();
    let (port, pin) = (app.admin_port(), app.fingerprint());

    // The routes ask for their permissions.
    for (method, path) in [("GET", "/api/admin/helpers"), ("POST", "/api/admin/helpers/code"), ("POST", "/api/admin/helpers/0123456789abcdef"), ("DELETE", "/api/admin/helpers/0123456789abcdef")] {
        assert_eq!(https(port, &pin, method, path, "", "{}").await.0, 401, "{method} {path}");
        assert_eq!(https(port, &pin, method, path, &operator, "{}").await.0, 403, "{method} {path}");
    }
    let (status, listed) = https(port, &pin, "GET", "/api/admin/helpers", &admin, "").await;
    assert_eq!((status, listed["fingerprint"].as_str()), (200, Some(pin.as_str())), "{listed}");

    let (status, made) = https(port, &pin, "POST", "/api/admin/helpers/code", &admin, "").await;
    assert_eq!((status, made["expires_in"].as_u64()), (200, Some(600)), "{made}");
    let start = HelperConfig { relay_url: format!("wss://127.0.0.1:{port}"), name: "FOH Mac".into(), tls_pin: pin.clone(), ..HelperConfig::default() };
    let paired = client::pair(start, made["code"].as_str().unwrap()).await.unwrap();
    let saved = std::fs::read_to_string(&config).unwrap();
    assert!(saved.contains(&paired.helper_id) && !saved.contains(&paired.token), "the id is kept, the token is not");

    let opened = Arc::new(Opened::default());
    let mut caps = relay_helper::capability::Registry::new();
    caps.register(Arc::new(ProPresenter::new(ProPresenterConfig::default(), std::sync::Arc::clone(&opened) as _, dir.0.join("scratch"))));
    let (config_for_run, caps_for_run) = (paired.clone(), caps.clone());
    let running = tokio::spawn(async move { client::session(&config_for_run, &caps_for_run).await });
    let helpers = host.using::<HelpersCap>(HELPERS).unwrap();
    eventually("the helper connects", || helpers.0.find("propresenter", "open_files").is_some()).await;
    assert_eq!((helpers.0.find("propresenter", "open_files").as_deref(), helpers.0.paired()), (Some("FOH Mac"), 1));

    // What the ProPresenter module asks for when it sends a song.
    let files = json!({"files": [{"name": "Amazing Grace.pro", "data_b64": "c29uZw=="}]});
    assert_eq!(helpers.0.call("propresenter", "open_files", files).await, Ok(json!({"opened": 1})));
    assert_eq!(*opened.0.lock().unwrap(), ["Amazing Grace.pro"]);
    // The helper's own refusal comes back as its sentence.
    let refused = helpers.0.call("propresenter", "api", json!({"method": "GET", "path": "/elsewhere"})).await.unwrap_err();
    assert!(refused.0.contains("/v1/"), "{}", refused.0);

    let (_, listed) = https(port, &pin, "GET", "/api/admin/helpers", &admin, "").await;
    let one = &listed["helpers"][0];
    assert_eq!((one["online"].clone(), one["capabilities"][0]["id"].clone()), (json!(true), json!("propresenter")), "{listed}");
    assert!(!listed.to_string().contains("token"), "{listed}");
    let path = format!("/api/admin/helpers/{}", paired.helper_id);
    assert_eq!(https(port, &pin, "POST", &path, &admin, r#"{"name": "  Balcony "}"#).await.0, 200);
    assert_eq!(https(port, &pin, "GET", "/api/admin/helpers", &admin, "").await.1["helpers"][0]["name"], "Balcony");
    assert_eq!(https(port, &pin, "POST", &path, &admin, "[]").await.0, 422);
    assert_eq!(https(port, &pin, "DELETE", &path, &admin, "").await.0, 200);
    assert_eq!(https(port, &pin, "DELETE", &path, &admin, "").await.0, 404);
    assert_eq!(https(port, &pin, "POST", &path, &admin, r#"{"name": "x"}"#).await.0, 404);
    // Told it was removed, the helper stops, and its token no longer works.
    assert_eq!(tokio::time::timeout(Duration::from_secs(5), running).await.unwrap().unwrap(), Ok(true));
    assert_eq!(client::session(&paired, &caps).await, Ok(true));

    let audit = auth.search_audit(relay_auth::Search::default()).await.unwrap();
    let actions: Vec<&str> = audit.entries.iter().map(|e| e.action.as_str()).collect();
    for action in ["helper.code", "helper.rename", "helper.remove"] {
        assert!(actions.contains(&action), "{action} in {actions:?}");
    }
    shutdown.trigger();
    app.server.close();
}

// ------------------------------------------------------------------------------------------------ scripted sockets

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

struct Rig {
    dir: Dir,
    hub: Arc<Hub>,
    url: String,
    shutdown: Shutdown,
}

async fn rig(limits: Limits) -> Rig {
    let dir = Dir::new("hub");
    let config = dir.0.join("config.json");
    std::fs::write(&config, "{}").unwrap();
    let auth = Auth::open(&dir.0.join("relay.db"), Cost::fast()).await.unwrap();
    let app_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../app");
    let acc = Accounts::new(auth, Pages::new(&app_dir), config.clone());
    let hub = Arc::new(Hub::with_limits(Arc::new(relay_config::Settings::new(&config)), "1.2.3", limits));
    let shutdown = Shutdown::new();
    let router = helperhub::routes(helperhub::Routes { hub: std::sync::Arc::clone(&hub), acc, fingerprint: Arc::default(), serving: Arc::default(), shutdown: shutdown.clone() });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/ws/helper", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router).await });
    Rig { dir, hub, url, shutdown }
}

async fn dial(url: &str, first: Option<Value>) -> Socket {
    let mut ws = tokio_tungstenite::connect_async(url).await.unwrap().0;
    if let Some(first) = first {
        ws.send(Message::text(first.to_string())).await.unwrap();
    }
    ws
}

/// The next text frame, or `None` once the socket has closed.
async fn next(ws: &mut Socket) -> Option<Value> {
    loop {
        match tokio::time::timeout(Duration::from_secs(5), ws.next()).await.expect("a frame or a close") {
            Some(Ok(Message::Text(t))) => return Some(serde_json::from_str(t.as_str()).unwrap()),
            Some(Ok(Message::Close(_)) | Err(_)) | None => return None,
            Some(Ok(_)) => {}
        }
    }
}

fn pair_frame(code: &str) -> Value {
    json!({"type": "pair", "code": code, "name": "FOH", "os": "macos", "version": "0.1.0"})
}

fn hello(id: &str, token: &str) -> Value {
    json!({"type": "hello", "helper_id": id, "token": token, "name": "FOH", "os": "macos", "version": "0.1.0",
           "capabilities": [{"id": "propresenter", "version": 1, "ops": ["status"]}]})
}

fn pair(hub: &Hub) -> (String, String) {
    let (code, _) = hub.make_code().unwrap();
    hub.pair(&json!(code), &json!("FOH"), &json!("macos"), &json!("0.1.0")).unwrap()
}

async fn connect(r: &Rig, id: &str, token: &str) -> Socket {
    let mut ws = dial(&r.url, Some(hello(id, token))).await;
    assert_eq!(next(&mut ws).await.unwrap(), json!({"type": "welcome", "relay_version": "1.2.3"}));
    ws
}

/// Over TLS the helper is told Relay's key, so that it goes on trusting the next certificate and a spare's (#1136).
#[tokio::test]
async fn the_welcome_names_the_panels_key_when_there_is_one() {
    let dir = Dir::new("keypin");
    let config = dir.0.join("config.json");
    std::fs::write(&config, "{}").unwrap();
    let auth = Auth::open(&dir.0.join("relay.db"), Cost::fast()).await.unwrap();
    let acc = Accounts::new(auth, Pages::new(&PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../app")), config.clone());
    let hub = Arc::new(Hub::new(Arc::new(relay_config::Settings::new(&config)), "1.2.3").with_key_pin("ab".repeat(32)));
    let router = helperhub::routes(helperhub::Routes { hub: Arc::clone(&hub), acc, fingerprint: Arc::default(), serving: Arc::default(), shutdown: Shutdown::new() });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/ws/helper", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router).await });
    let (id, token) = pair(&hub);
    let mut ws = dial(&url, Some(hello(&id, &token))).await;
    assert_eq!(next(&mut ws).await.unwrap(), json!({"type": "welcome", "relay_version": "1.2.3", "key_pin": "ab".repeat(32)}));
}

#[tokio::test]
async fn helpers_are_told_where_else_relay_answers() {
    let r = rig(Limits::default()).await;
    let (id, token) = pair(&r.hub);
    let mut ws = connect(&r, &id, &token).await;
    let first = vec!["10.0.0.5:443".to_owned()];
    r.hub.answers_at(first.clone());
    assert_eq!(next(&mut ws).await.unwrap(), json!({"type": "addresses", "addresses": first}));
    r.hub.answers_at(first);
    let both = vec!["10.0.0.5:443".to_owned(), "10.0.0.6:443".to_owned()];
    r.hub.answers_at(both.clone());
    assert_eq!(next(&mut ws).await.unwrap(), json!({"type": "addresses", "addresses": both}), "said once, and again only when it changes");
    // One that connects later hears it after the welcome.
    let mut again = connect(&r, &id, &token).await;
    assert_eq!(next(&mut again).await.unwrap(), json!({"type": "addresses", "addresses": both}));
}

fn call(hub: &Arc<Hub>) -> tokio::task::JoinHandle<Result<Value, relay_core::caps::HelperError>> {
    let hub = std::sync::Arc::clone(hub);
    tokio::spawn(async move { hub.run("propresenter", "status", Value::Null).await })
}

#[test]
fn codes_work_once_and_wrong_ones_lock_pairing_out() {
    let dir = Dir::new("codes");
    let hub = Hub::new(Arc::new(relay_config::Settings::new(&dir.0.join("config.json"))), "dev");
    let (code, ttl) = hub.make_code().unwrap();
    assert_eq!((code.len(), &code[4..5], ttl), (9, "-", 600));
    assert!(code.bytes().filter(|b| *b != b'-').all(|b| helperhub::CODE_ALPHABET.contains(&b)), "{code}");
    let typed = json!(format!("  {} ", code.to_lowercase().replace('-', " - ")));
    let (id, token) = hub.pair(&typed, &json!("  FOH   Mac "), &json!("macos"), &json!("0.1.0")).unwrap();
    assert_eq!((id.len(), token.len() >= 40), (16, true));
    assert_eq!(hub.view()[0]["name"], "FOH Mac");
    assert!(hub.pair(&json!(code), &json!(""), &json!(""), &json!("")).unwrap_err().0.contains("not right"));

    // Eight codes wait at most.
    for n in 1..=helperhub::MAX_CODES {
        hub.make_code().unwrap();
        assert_eq!(hub.waiting_codes(), n);
    }
    assert!(hub.make_code().unwrap_err().0.contains("already waiting"));

    // Ten wrong codes lock pairing, even for a right one.
    let other = Hub::new(Arc::new(relay_config::Settings::new(&dir.0.join("other.json"))), "dev");
    let (good, _) = other.make_code().unwrap();
    let wrong = || other.pair(&json!("WRONG-CODE"), &json!(""), &json!(""), &json!("")).unwrap_err().0;
    for _ in 0..helperhub::PAIR_FAILS_MAX {
        assert!(wrong().contains("not right"));
    }
    assert!(other.pair(&json!(good), &json!(""), &json!(""), &json!("")).unwrap_err().0.starts_with("Too many"));

    // A Relay holds 32.
    let full = Hub::new(Arc::new(relay_config::Settings::new(&dir.0.join("full.json"))), "dev");
    for _ in 0..helperhub::MAX_HELPERS {
        pair(&full);
    }
    assert!(full.make_code().unwrap_err().0.contains("as many helpers"));
}

#[test]
fn a_code_runs_out_and_the_lock_out_ends() {
    let dir = Dir::new("expiry");
    let limits = Limits { code_ttl: Duration::ZERO, fail_window: Duration::ZERO, ..Limits::default() };
    let hub = Hub::with_limits(Arc::new(relay_config::Settings::new(&dir.0.join("config.json"))), "dev", limits);
    let (code, _) = hub.make_code().unwrap();
    assert_eq!(hub.waiting_codes(), 0);
    for _ in 0..=helperhub::PAIR_FAILS_MAX {
        assert!(hub.pair(&json!(code), &json!(""), &json!(""), &json!("")).unwrap_err().0.contains("run out"), "never locked out");
    }
}

#[tokio::test]
async fn bad_first_frames_and_bad_tokens_are_turned_away() {
    let r = rig(Limits { first_frame: Duration::from_millis(100), ..Limits::default() }).await;
    let (id, token) = pair(&r.hub);
    for first in [None, Some(json!([1])), Some(json!({"type": "whatever"}))] {
        let mut ws = dial(&r.url, first.clone()).await;
        let got = next(&mut ws).await;
        assert!(got.as_ref().is_none_or(|f| f["type"] == "refused"), "{first:?} gave {got:?}");
    }
    for (id, token) in [(id.as_str(), "wrong"), (id.as_str(), ""), ("0123456789abcdef", token.as_str())] {
        let mut ws = dial(&r.url, Some(hello(id, token))).await;
        assert_eq!(next(&mut ws).await.unwrap()["reason"], "This helper is not paired with this Relay.");
        assert_eq!(next(&mut ws).await, None);
    }
    let (code, _) = r.hub.make_code().unwrap();
    let mut ws = dial(&r.url, Some(pair_frame(&code))).await;
    assert_eq!(next(&mut ws).await.unwrap()["type"], "paired");
    assert_eq!(next(&mut ws).await, None, "pairing closes");
    let mut ws = dial(&r.url, Some(pair_frame(&code))).await;
    assert_eq!(next(&mut ws).await.unwrap()["type"], "refused");
}

#[tokio::test]
async fn a_hello_while_the_settings_cannot_be_read_is_closed_but_not_refused() {
    let r = rig(Limits::default()).await;
    // Broken before the hub has read it, so there is no earlier copy to answer from.
    std::fs::write(r.dir.0.join("config.json"), "{nope").unwrap();
    let mut ws = dial(&r.url, Some(hello("0123456789abcdef", "token"))).await;
    // A `refused` frame is final to a helper; a bare close makes it dial again.
    assert_eq!(next(&mut ws).await, None);
}

#[tokio::test]
async fn calls_are_answered_time_out_and_fail_when_the_helper_goes() {
    let r = rig(Limits { call: Duration::from_millis(300), ..Limits::default() }).await;
    let (id, token) = pair(&r.hub);
    let mut ws = connect(&r, &id, &token).await;

    let pending = call(&r.hub);
    let frame = next(&mut ws).await.unwrap();
    assert_eq!(frame, json!({"type": "call", "id": 1, "cap": "propresenter", "op": "status", "args": {}}));
    for junk in ["not json", "[1]", r#"{"type":"pong"}"#, r#"{"type":"result","id":99,"ok":true}"#] {
        ws.send(Message::text(junk)).await.unwrap();
    }
    ws.send(Message::text(json!({"type": "result", "id": 1, "ok": true, "data": {"x": 1}}).to_string())).await.unwrap();
    assert_eq!(pending.await.unwrap(), Ok(json!({"x": 1})));

    let pending = call(&r.hub);
    let id2 = next(&mut ws).await.unwrap()["id"].clone();
    ws.send(Message::text(json!({"type": "result", "id": id2, "ok": false, "error": "é".repeat(400)}).to_string())).await.unwrap();
    assert_eq!(pending.await.unwrap().unwrap_err().0, "é".repeat(300));

    assert_eq!(call(&r.hub).await.unwrap().unwrap_err().0, "The helper did not answer in time.");
    next(&mut ws).await.unwrap();

    for (cap, op) in [("obs", "status"), ("propresenter", "nope")] {
        assert!(r.hub.run(cap, op, Value::Null).await.unwrap_err().0.starts_with("No connected helper"));
    }

    let pending = call(&r.hub);
    next(&mut ws).await.unwrap();
    ws.close(None).await.unwrap();
    assert_eq!(pending.await.unwrap().unwrap_err().0, "The helper disconnected before it answered.");
    eventually("it goes offline", || r.hub.view()[0]["online"] == false).await;
}

#[tokio::test]
async fn only_so_many_calls_wait_on_one_helper() {
    let r = rig(Limits::default()).await;
    let (id, token) = pair(&r.hub);
    let mut ws = connect(&r, &id, &token).await;
    let waiting: Vec<_> = (0..helperhub::MAX_PENDING).map(|_| call(&r.hub)).collect();
    for _ in 0..helperhub::MAX_PENDING {
        next(&mut ws).await.unwrap();
    }
    assert_eq!(r.hub.run("propresenter", "status", Value::Null).await.unwrap_err().0, "The helper is busy. Try again in a moment.");
    // A call given up on frees its place.
    waiting[0].abort();
    let mut again = None;
    for _ in 0..500 {
        let pending = call(&r.hub);
        if tokio::time::timeout(Duration::from_millis(100), next(&mut ws)).await.is_ok() {
            again = Some(pending);
            break;
        }
    }
    assert!(again.is_some(), "the place was freed");
}

#[tokio::test]
async fn the_same_helper_dialling_again_replaces_its_connection_and_the_longest_connected_is_asked() {
    let r = rig(Limits::default()).await;
    let (id, token) = pair(&r.hub);
    let (id2, token2) = pair(&r.hub);
    let mut first = connect(&r, &id, &token).await;
    let mut second = connect(&r, &id2, &token2).await;
    let pending = call(&r.hub);
    assert_eq!(next(&mut first).await.unwrap()["type"], "call", "the longest connected");
    let mut again = connect(&r, &id, &token).await;
    assert_eq!(next(&mut first).await, None, "the old socket is closed");
    assert_eq!(pending.await.unwrap().unwrap_err().0, "The helper disconnected before it answered.");
    // Now the other one has been there longest.
    let pending = call(&r.hub);
    assert_eq!(next(&mut second).await.unwrap()["type"], "call");
    pending.abort();
    assert_eq!(r.hub.view().iter().filter(|h| h["online"] == true).count(), 2);

    assert_eq!(r.hub.remove(&id).await.unwrap().as_deref(), Some("FOH"));
    assert_eq!(next(&mut again).await.unwrap()["reason"], "This helper was removed from Relay.");
    assert_eq!(next(&mut again).await, None);
    assert_eq!(r.hub.remove(&id).await.unwrap(), None);

    r.shutdown.trigger();
    assert_eq!(next(&mut second).await, None, "stopping closes the sockets");
}

#[tokio::test]
async fn a_hello_keeps_the_new_system_and_version_but_not_over_the_operators_name() {
    let r = rig(Limits::default()).await;
    let started = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs_f64();
    let (code, _) = r.hub.make_code().unwrap();
    let (id, token) = r.hub.pair(&json!(code), &json!(42), &json!("macos"), &json!("0.1.0")).unwrap();
    let (zed, zed_token) = pair(&r.hub);
    r.hub.rename(&zed, &json!("Zed")).unwrap();
    assert_eq!(relay_core::caps::Helpers::paired(&*r.hub), 2);
    let of = |id: &str| r.hub.view().into_iter().find(|h| h["id"] == id).unwrap();
    assert_eq!(of(&id)["name"], "42");
    assert!(of(&id)["created"].as_f64().unwrap() >= started);

    for (os, version) in [("windows", "0.1.0"), ("windows", "0.2.0")] {
        let mut frame = hello(&id, &token);
        (frame["os"], frame["version"]) = (json!(os), json!(version));
        let mut ws = dial(&r.url, Some(frame)).await;
        assert_eq!(next(&mut ws).await.unwrap()["type"], "welcome");
        assert_eq!((of(&id)["os"].clone(), of(&id)["version"].clone(), of(&id)["name"].clone()), (json!(os), json!(version), json!("42")));
        assert!(of(&id)["connected_at"].as_f64().unwrap() >= started);
        ws.close(None).await.unwrap();
        eventually("it goes offline", || of(&id)["online"] == false).await;
    }

    // Gone, the page still says what it could do and when it was last here.
    eventually("the time it left is kept", || of(&id)["last_seen"].as_f64().is_some_and(|t| t >= started)).await;
    assert_eq!(of(&id)["capabilities"], json!([{"id": "propresenter", "version": 1, "ops": ["status"], "label": "propresenter"}]));
    assert!(of(&zed)["last_seen"].is_null(), "never connected");

    // The connected one is listed first, whatever its name.
    let _zed = connect(&r, &zed, &zed_token).await;
    assert_eq!(r.hub.view()[0]["name"], "Zed");
}

#[tokio::test]
async fn a_large_answer_is_taken() {
    let r = rig(Limits::default()).await;
    let (id, token) = pair(&r.hub);
    let mut ws = connect(&r, &id, &token).await;
    let pending = call(&r.hub);
    let call_id = next(&mut ws).await.unwrap()["id"].clone();
    let data = "x".repeat(3 << 20);
    ws.send(Message::text(json!({"type": "result", "id": call_id, "ok": true, "data": data}).to_string())).await.unwrap();
    assert_eq!(pending.await.unwrap(), Ok(json!(data)));
}
