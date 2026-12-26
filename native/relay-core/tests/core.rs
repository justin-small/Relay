//! What relay-core promises (#652): the error table, the on/off switch on routes, config.json compatibility, the state
//! folder and shutdown. Each test runs real code; the module is a small one written here.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::routing::get;
use axum::Router;
use relay_core::future::BoxFuture;
use relay_core::paths::resolve_config_path;
use relay_core::screens::{ListenerPorts, LISTENER_PORTS};
use relay_core::module::Listener;
use relay_core::{AppError, Config, ErrorCode, Host, Manifest, Module, Registry, Shutdown};
use serde_json::{json, Value};
use tower::ServiceExt;

static MANIFEST: Manifest = Manifest {
    id: "demo",
    name: "Demo",
    version: "1.0.0",
    summary: "A module for the tests",
    settings_key: "demo",
    guide: "",
    uses: &[],
    route_prefixes: &["/api/demo"],
    renamed_from: "",
    section: "",
};

#[derive(Default)]
struct Demo {
    on: AtomicBool,
}

impl Module for Demo {
    fn manifest(&self) -> &Manifest {
        &MANIFEST
    }
    fn routes(&self) -> Router {
        Router::new().route("/api/demo/ping", get(|| async { "pong" }))
    }
    fn hosts(&self, settings: &Value) -> Vec<String> {
        settings.get("name").and_then(Value::as_str).map_or_default(|n| vec![n.to_owned()])
    }
    fn start(&self, _host: Host, _settings: Value) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async move {
            self.on.store(true, Ordering::SeqCst);
            Ok(())
        })
    }
    fn stop(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move { self.on.store(false, Ordering::SeqCst) })
    }
}

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("relay-core-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp folder");
    dir
}

async fn status(app: &Router, path: &str) -> (StatusCode, String) {
    let res = app.clone().oneshot(Request::get(path).body(Body::empty()).expect("request")).await.expect("response");
    let code = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), 4096).await.expect("body");
    (code, String::from_utf8_lossy(&bytes).into_owned())
}

#[tokio::test]
async fn an_error_answers_with_its_fixed_sentence_and_never_the_cause() {
    let secret = "connect to 10.0.0.9:5432 refused (password=hunter2)";
    let res = axum::response::IntoResponse::into_response(AppError::new(ErrorCode::Unavailable).because(secret));
    assert_eq!(res.status(), StatusCode::SERVICE_UNAVAILABLE);
    let bytes = axum::body::to_bytes(res.into_body(), 4096).await.expect("body");
    let body: Value = serde_json::from_slice(&bytes).expect("json");
    assert_eq!(body, json!({ "detail": ErrorCode::Unavailable.sentence() }));
    assert!(!String::from_utf8_lossy(&bytes).contains("hunter2"));
}

#[test]
fn every_code_has_one_status_and_a_distinct_sentence() {
    let codes = [
        ErrorCode::BadRequest, ErrorCode::SignInRequired, ErrorCode::NotAllowed, ErrorCode::NotFound, ErrorCode::Conflict,
        ErrorCode::TooMany, ErrorCode::Upstream, ErrorCode::Unavailable, ErrorCode::Internal,
    ];
    let mut sentences: Vec<&str> = codes.iter().map(|c| c.sentence()).collect();
    sentences.sort_unstable();
    sentences.dedup();
    assert_eq!(sentences.len(), codes.len());
    assert_eq!(ErrorCode::SignInRequired.sentence(), "Sign in required");
}

/// A module whose start takes a few turns of the runtime, so another switch can arrive while it runs.
#[derive(Default)]
struct Slow {
    on: AtomicBool,
}

impl Module for Slow {
    fn manifest(&self) -> &Manifest {
        &MANIFEST
    }
    fn routes(&self) -> Router {
        Router::new()
    }
    fn start(&self, _host: Host, _settings: Value) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async move {
            for _ in 0..3 {
                tokio::task::yield_now().await;
            }
            self.on.store(true, Ordering::SeqCst);
            Ok(())
        })
    }
    fn stop(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move { self.on.store(false, Ordering::SeqCst) })
    }
}

#[tokio::test]
async fn a_switch_off_during_a_start_waits_for_it_and_then_stops_the_module() {
    let dir = folder("overlap");
    let config = Arc::new(Config::load(&dir.join("config.json")).expect("config"));
    let slow = Arc::new(Slow::default());
    let mut registry = Registry::new(config, Host::new(Shutdown::new()));
    registry.register(Arc::clone(&slow) as _).expect("register");

    let (on, off) = tokio::join!(registry.set_enabled("demo", true), registry.set_enabled("demo", false));
    on.expect("on");
    off.expect("off");
    assert!(!registry.enabled("demo") && !registry.running("demo"));
    assert!(!slow.on.load(Ordering::SeqCst), "nothing is left running for a module that is off");
}

#[tokio::test]
async fn a_module_that_is_off_answers_404_and_one_that_is_on_answers() {
    let dir = folder("gate");
    let config = Arc::new(Config::load(&dir.join("config.json")).expect("config"));
    let demo = Arc::new(Demo::default());
    let mut registry = Registry::new(Arc::clone(&config), Host::new(Shutdown::new()));
    registry.register(std::sync::Arc::clone(&demo) as _).expect("register");
    let registry = Arc::new(registry);
    let app = registry.routes();

    registry.start_enabled().await;
    assert!(!demo.on.load(Ordering::SeqCst), "an off module is never started");
    let (code, body) = status(&app, "/api/demo/ping").await;
    assert_eq!(code, StatusCode::NOT_FOUND);
    assert!(body.contains("Not found"));

    registry.set_enabled("demo", true).await.expect("switch on");
    assert!(demo.on.load(Ordering::SeqCst) && registry.running("demo"));
    assert_eq!(status(&app, "/api/demo/ping").await, (StatusCode::OK, "pong".to_owned()));

    registry.set_enabled("demo", false).await.expect("switch off");
    assert!(!demo.on.load(Ordering::SeqCst) && !registry.running("demo"));
    assert_eq!(status(&app, "/api/demo/ping").await.0, StatusCode::NOT_FOUND);

    let on_disk: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("config.json")).expect("file")).expect("json");
    assert_eq!(on_disk["modules"]["demo"]["enabled"], json!(false), "the switch is saved where Python keeps it");
    assert_eq!(registry.set_enabled("nothing", true).await.expect_err("unknown id").code(), ErrorCode::NotFound);
}

#[tokio::test]
async fn a_module_adds_its_host_names_only_while_it_is_on() {
    let dir = folder("hosts");
    let config = Arc::new(Config::load(&dir.join("config.json")).expect("config"));
    let mut registry = Registry::new(Arc::clone(&config), Host::new(Shutdown::new()));
    registry.register(Arc::new(Demo::default())).expect("register");
    let registry = Arc::new(registry);
    config.update(|c| { c.insert("demo".to_owned(), json!({"name": "tunnel.example.org"})); }).expect("saved");

    assert!(registry.hosts().is_empty(), "a module that is off adds no name");
    registry.set_enabled("demo", true).await.expect("switch on");
    assert_eq!(registry.hosts(), vec!["tunnel.example.org".to_owned()]);
    registry.set_enabled("demo", false).await.expect("switch off");
    assert!(registry.hosts().is_empty());
}

quickcheck::quickcheck! {
    /// A path is a module's when it is one of its prefixes or continues one after a slash, and never otherwise.
    fn a_path_belongs_to_the_module_it_is_under(tail: String) -> bool {
        let config = Arc::new(Config::load(&std::env::temp_dir().join("relay-core-no-such-config.json")).expect("config"));
        let mut registry = Registry::new(config, Host::new(Shutdown::new()));
        registry.register(Arc::new(Demo::default())).expect("register");
        let owner = |path: &str| registry.owner_of(path).map(|m| m.id);
        owner("/api/demo") == Some("demo")
            && owner(&format!("/api/demo/{tail}")) == Some("demo")
            && owner(&format!("/api/demo{tail}")).is_some() == (tail.is_empty() || tail.starts_with('/'))
            && owner(&format!("/api/other/{tail}")).is_none()
    }
}

#[test]
fn a_request_is_called_what_its_command_is_called() {
    use relay_core::commands::{label_of, offer, Command, Risk};
    let host = Host::new(Shutdown::new());
    let make = |label, path| Command::post(label, "", "demo.manage", Risk::Safe, path);
    offer(&host, "demo", "demo.cue", make("Fire a cue", "/api/demo/{list}/cues/{cue}"));
    offer(&host, "demo", "demo.on", make("Turn it on", "/api/demo/power").with("on", true));
    offer(&host, "demo", "demo.off", make("Turn it off", "/api/demo/power").with("on", false));

    assert_eq!(label_of(&host, "POST", "/api/demo/7/cues/12"), Some("Fire a cue"));
    for (method, path) in [("DELETE", "/api/demo/7/cues/12"), ("POST", "/api/demo/7/cues"), ("POST", "/api/demo/7/cues/"), ("POST", "/api/demo/7/cues/1/2")] {
        assert_eq!(label_of(&host, method, path), None, "{method} {path}");
    }
    assert_eq!(label_of(&host, "POST", "/api/demo/power"), None, "two commands send it, so which one it was is not known");
}

#[test]
fn a_registry_refuses_a_bad_or_repeated_id() {
    static BAD: Manifest = Manifest { id: "Bad-Id", ..MANIFEST_COPY };
    const MANIFEST_COPY: Manifest = Manifest {
        id: "demo", name: "", version: "1.0.0", summary: "", settings_key: "x", guide: "", uses: &[],
        route_prefixes: &[], renamed_from: "", section: "",
    };
    struct Bad;
    impl Module for Bad {
        fn manifest(&self) -> &Manifest { &BAD }
        fn start(&self, _h: Host, _s: Value) -> BoxFuture<'_, Result<(), AppError>> { Box::pin(async { Ok(()) }) }
        fn stop(&self) -> BoxFuture<'_, ()> { Box::pin(async {}) }
    }
    let dir = folder("ids");
    let config = Arc::new(Config::load(&dir.join("config.json")).expect("config"));
    let mut registry = Registry::new(config, Host::new(Shutdown::new()));
    assert!(registry.register(Arc::new(Bad)).is_err());
    registry.register(Arc::new(Demo::default())).expect("first");
    assert!(registry.register(Arc::new(Demo::default())).is_err());
}

#[test]
fn config_keeps_keys_order_and_sealed_secrets_it_does_not_know() {
    let dir = folder("config");
    let path = dir.join("config.json");
    let original = r#"{"zeta": 1, "openai_api_key": "enc:v1:abc:Zm9v", "modules": {"older": {"enabled": true}}, "alpha": {"deep": [1, 2]}}"#;
    std::fs::write(&path, original).expect("seed");
    let config = Config::load(&path).expect("load");
    assert!(config.module_enabled("older"));
    config.set_module_enabled("newer", true).expect("save");

    let saved: Value = serde_json::from_str(&std::fs::read_to_string(&path).expect("file")).expect("json");
    let keys: Vec<&String> = saved.as_object().expect("object").keys().collect();
    assert_eq!(keys, ["zeta", "openai_api_key", "modules", "alpha"], "order is kept");
    assert_eq!(saved["openai_api_key"], "enc:v1:abc:Zm9v", "a sealed secret is written back untouched");
    assert_eq!(saved["alpha"], json!({"deep": [1, 2]}));
    assert_eq!(saved["modules"]["newer"]["enabled"], json!(true));
    assert!(std::fs::read_dir(path.parent().unwrap()).unwrap().all(|e| !e.unwrap().file_name().to_string_lossy().ends_with(".tmp")), "no temp file is left behind");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&path).expect("meta").permissions().mode() & 0o777, 0o600);
    }
}

#[test]
fn config_refuses_a_file_that_is_not_an_object_and_a_missing_file_is_empty() {
    let dir = folder("bad-config");
    let path = dir.join("config.json");
    assert!(Config::load(&path).expect("missing is fine").get("anything").is_none());
    std::fs::write(&path, "{not json").expect("seed");
    assert!(Config::load(&path).is_err());
    std::fs::write(&path, "[1, 2]").expect("seed");
    assert!(Config::load(&path).is_err());
}

#[test]
fn the_state_folder_is_found_in_the_order_python_uses() {
    let cwd = folder("cwd");
    let home = PathBuf::from("/default/home");
    assert_eq!(resolve_config_path(Some("/etc/relay/c.json"), Some("/h"), &cwd, &home), PathBuf::from("/etc/relay/c.json"));
    assert_eq!(resolve_config_path(None, Some("/h"), &cwd, &home), PathBuf::from("/h/config.json"));
    assert_eq!(resolve_config_path(Some("  "), None, &cwd, &home), PathBuf::from("/default/home/config.json"));
    std::fs::write(cwd.join("config.json"), "{}").expect("seed");
    assert_eq!(resolve_config_path(None, None, &cwd, &home), cwd.join("config.json"));
}

#[tokio::test]
async fn shutdown_wakes_every_waiter_and_a_late_waiter_returns_at_once() {
    let shutdown = Shutdown::new();
    let waiter = tokio::spawn({
        let s = shutdown.clone();
        async move { s.wait().await }
    });
    assert!(!shutdown.is_triggered());
    shutdown.trigger();
    shutdown.trigger();
    tokio::time::timeout(Duration::from_secs(5), waiter).await.expect("woke").expect("task");
    tokio::time::timeout(Duration::from_secs(5), shutdown.wait()).await.expect("late waiter");
}

#[test]
fn a_module_finds_what_another_provides_only_while_it_is_provided() {
    let host = Host::new(Shutdown::new());
    assert!(host.using::<String>("gear.list").is_none());
    host.provide("demo", "gear.list", Arc::new(String::from("rack")));
    assert_eq!(host.using::<String>("gear.list").as_deref().map(String::as_str), Some("rack"));
    assert!(host.using::<u32>("gear.list").is_none(), "a different type is not the same thing");
    host.withdraw_all("demo");
    assert!(host.using::<String>("gear.list").is_none());
}

#[test]
fn a_change_does_not_undo_what_another_writer_saved_since_the_file_was_read() {
    let dir = std::env::temp_dir().join(format!("relay-core-stale-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config.json");
    std::fs::write(&path, r#"{"port": 80}"#).unwrap();
    let cfg = Config::load(&path).unwrap();
    // relay-config's Settings (or the Python server) saves the same file after this one read it
    std::fs::write(&path, r#"{"port": 8123, "history_lines": 90}"#).unwrap();
    cfg.set_module_enabled("demo", true).unwrap();
    let after: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(after["port"], 8123);
    assert_eq!(after["history_lines"], 90);
    assert_eq!(after["modules"]["demo"]["enabled"], true);
    assert!(cfg.module_enabled("demo"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_module_hears_what_another_announces_until_it_is_withdrawn() {
    use std::sync::atomic::AtomicUsize;
    let host = relay_core::Host::new(relay_core::Shutdown::new());
    let (heard, other) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let args = Arc::new(Mutex::new(Vec::<String>::new()));
    let (h, o, a) = (Arc::clone(&heard), Arc::clone(&other), Arc::clone(&args));
    host.listen("crew", "plan.changed", Arc::new(move |arg| {
        h.fetch_add(1, Ordering::SeqCst);
        a.lock().unwrap().push(arg.to_owned());
    }));
    host.listen("mics", "directory.changed", Arc::new(move |_| {
        o.fetch_add(1, Ordering::SeqCst);
    }));
    host.announce("plan.changed", "");
    host.announce("plan.changed", "pco");
    assert_eq!((heard.load(Ordering::SeqCst), other.load(Ordering::SeqCst)), (2, 0), "each listener hears only its topic");
    assert_eq!(args.lock().unwrap().as_slice(), ["", "pco"], "with the argument it was announced with");
    host.announce("nobody.listens", "");
    host.withdraw_all("crew");
    host.announce("plan.changed", "");
    assert_eq!(heard.load(Ordering::SeqCst), 2, "a module taken back hears nothing more");
    host.announce("directory.changed", "pco");
    assert_eq!(other.load(Ordering::SeqCst), 1, "and the others keep listening");
}

static CREW_MANIFEST: Manifest = Manifest {
    id: "crewish",
    name: "Crewish",
    version: "1.0.0",
    summary: "A module with crew tabs, for the tests",
    settings_key: "crewish",
    guide: "",
    uses: &[],
    route_prefixes: &["/crewish"],
    renamed_from: "",
    section: "",
};

struct Crewish;

impl Module for Crewish {
    fn manifest(&self) -> &Manifest {
        &CREW_MANIFEST
    }
    fn user_pages(&self) -> &'static [relay_core::UserPage] {
        &[relay_core::UserPage { title: "Crew", path: "/crewish", permission: "crewish.use", note: "The plan" }]
    }
    fn crew_tabs(&self) -> &'static [relay_core::CrewTab] {
        &[
            relay_core::CrewTab { id: "chat", title: "Chat", template: "chat.html", permission: "crewish.chat" },
            relay_core::CrewTab { id: "log", title: "Activity", template: "log.html", permission: "crewish.log" },
        ]
    }
    fn crew_scripts(&self) -> &'static [&'static str] {
        &["chat.js"]
    }
    fn crew_styles(&self) -> &'static [&'static str] {
        &["crew.css"]
    }
    fn panel_prefixes(&self) -> &'static [&'static str] {
        &["/crewish"]
    }
    fn geolocation_pages(&self) -> &'static [&'static str] {
        &["/crewish"]
    }
    fn start(&self, _host: Host, _settings: Value) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async { Ok(()) })
    }
    fn stop(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }
}

#[tokio::test]
async fn a_user_sees_only_the_crew_tabs_and_links_their_permissions_allow_while_the_module_is_on() {
    let dir = folder("crewnav");
    std::fs::write(dir.join("config.json"), "{}").expect("config");
    let config = Arc::new(Config::load(&dir.join("config.json")).expect("load"));
    let mut registry = Registry::new(Arc::clone(&config), Host::new(Shutdown::new()));
    registry.register(Arc::new(Crewish)).expect("register");
    let member = |p: &str| matches!(p, "crewish.use" | "crewish.chat");
    let nobody = |_: &str| false;

    assert!(registry.crew_nav(&member).is_empty() && registry.user_nav(&member).is_empty(), "off: nothing is listed");
    assert!(registry.panel_prefixes().is_empty() && registry.geolocation_pages().is_empty());

    registry.set_enabled("crewish", true).await.expect("on");
    assert_eq!(registry.user_nav(&member), [json!({"title": "Crew", "note": "The plan", "path": "/crewish"})]);
    assert_eq!(registry.crew_nav(&member), [json!({"id": "chat", "title": "Chat", "template": "crewish/chat.html"})], "the activity tab needs its own permission");
    assert_eq!(registry.crew_scripts(&member), ["crewish/chat.js"]);
    assert_eq!(registry.crew_styles(&member), ["crewish/crew.css"]);
    assert_eq!((registry.panel_prefixes(), registry.geolocation_pages()), (vec!["/crewish"], vec!["/crewish"]));

    assert!(registry.user_nav(&nobody).is_empty() && registry.crew_nav(&nobody).is_empty());
    assert!(registry.crew_scripts(&nobody).is_empty() && registry.crew_styles(&nobody).is_empty(), "no tab, so no scripts");

    registry.set_enabled("crewish", false).await.expect("off");
    assert!(registry.crew_nav(&member).is_empty() && registry.panel_prefixes().is_empty(), "off again: gone");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_module_that_says_nothing_adds_no_status_or_pills_and_an_unrouted_class_has_no_problem() {
    struct Quiet;
    static QUIET: relay_core::Manifest = relay_core::Manifest { id: "quiet", name: "Quiet", version: "1.0.0", summary: "", settings_key: "quiet", guide: "", uses: &[], route_prefixes: &[], renamed_from: "", section: "" };
    impl relay_core::Module for Quiet {
        fn manifest(&self) -> &relay_core::Manifest {
            &QUIET
        }
        fn start(&self, _host: relay_core::Host, _settings: serde_json::Value) -> relay_core::future::BoxFuture<'_, Result<(), relay_core::AppError>> {
            Box::pin(async { Ok(()) })
        }
        fn stop(&self) -> relay_core::future::BoxFuture<'_, ()> {
            Box::pin(async {})
        }
    }
    assert!(relay_core::Module::status(&Quiet).is_empty());
    assert!(relay_core::Module::pills(&Quiet).is_empty());
    assert_eq!(relay_core::Net::unrouted().problem("quiet"), "");
}

struct Ported;

impl Module for Ported {
    fn manifest(&self) -> &Manifest {
        &MANIFEST
    }
    fn routes(&self) -> Router {
        Router::new()
    }
    fn listeners(&self) -> Vec<Listener> {
        vec![Listener { name: "share", label: "Share", port_setting: "port", default_port: 9999, prefixes: &[], traffic: "viewers" }]
    }
    fn start(&self, _host: Host, _settings: Value) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async { Ok(()) })
    }
    fn stop(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }
}

#[tokio::test]
async fn a_module_whose_own_port_is_not_open_says_to_restart() {
    let dir = folder("closed-port");
    let config = Arc::new(Config::load(&dir.join("config.json")).expect("config"));
    let host = Host::new(Shutdown::new());
    host.provide("core", LISTENER_PORTS, Arc::new(ListenerPorts(Box::new(|_: &str| None))));
    let mut registry = Registry::new(config, host);
    registry.register(Arc::new(Ported)).expect("register");
    registry.set_enabled("demo", true).await.expect("switch on");

    let health = registry.describe("demo").expect("the module")["health"].to_string();
    assert!(health.contains("restart Relay"), "{health}");
}

/// Offers something, then fails to start, one way or the other.
struct Broken {
    panics: bool,
}

impl Module for Broken {
    fn manifest(&self) -> &Manifest {
        &MANIFEST
    }
    fn routes(&self) -> Router {
        Router::new()
    }
    fn start(&self, host: Host, _settings: Value) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async move {
            host.provide(MANIFEST.id, "demo.offer", Arc::new(5_u32));
            assert!(!self.panics, "start failed");
            Err(AppError::new(ErrorCode::Unavailable))
        })
    }
    fn stop(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }
}

#[tokio::test]
async fn a_module_that_fails_or_panics_while_starting_leaves_nothing_offered() {
    for (name, panics) in [("fails", false), ("panics", true)] {
        let dir = folder(name);
        let config = Arc::new(Config::load(&dir.join("config.json")).expect("config"));
        let host = Host::new(Shutdown::new());
        let mut registry = Registry::new(config, host.clone());
        registry.register(Arc::new(Broken { panics }) as _).expect("register");
        assert!(registry.set_enabled("demo", true).await.is_err(), "{name}");
        assert!(!registry.running("demo") && host.using::<u32>("demo.offer").is_none(), "{name}");
    }
}

#[test]
fn a_config_file_that_is_not_json_is_never_saved_over() {
    let dir = folder("broken-config");
    let path = dir.join("config.json");
    std::fs::write(&path, r#"{"port": 1}"#).expect("write");
    let config = Config::load(&path).expect("config");
    std::fs::write(&path, "{ half typed").expect("write");
    assert!(config.update(|root| {
        root.insert("port".into(), json!(2));
    })
    .is_err());
    assert_eq!(std::fs::read_to_string(&path).expect("read"), "{ half typed");
}

/// Writes down every audit entry it is asked for.
#[derive(Default)]
struct Ledger(Arc<Mutex<Vec<String>>>);

impl relay_core::Authorizer for Ledger {
    fn require<'a>(&'a self, _request: &'a axum::http::request::Parts, _permission: &'static str) -> BoxFuture<'a, Result<(), axum::response::Response>> {
        Box::pin(async { Ok(()) })
    }
    fn note<'a>(&'a self, _request: &'a axum::http::request::Parts, action: &'a str, summary: &'a str, _target: &'a str, _detail: Option<Value>) -> BoxFuture<'a, ()> {
        Box::pin(async move { self.0.lock().expect("ledger").push(format!("{action}: {summary}")) })
    }
}

static ADMIN: Manifest = Manifest { id: "admin_demo", name: "Admin demo", settings_key: "admin_demo", route_prefixes: &["/api/admin/demo"], ..MANIFEST_BASE };
const MANIFEST_BASE: Manifest = Manifest { id: "", name: "", version: "1.0.0", summary: "A module for the tests", settings_key: "", guide: "", uses: &[], route_prefixes: &[], renamed_from: "", section: "" };

#[derive(Default)]
struct Changing {
    host: std::sync::OnceLock<Host>,
    broken: Arc<AtomicBool>,
}

impl Module for Changing {
    fn manifest(&self) -> &Manifest {
        &ADMIN
    }
    fn routes(&self) -> Router {
        let host = self.host.get().cloned().expect("attached");
        let said = move |request: axum::extract::Request| async move {
            host.note(&request.into_parts().0, "admin_demo.said", "Said it", "", None).await;
        };
        Router::new()
            .route("/api/admin/demo/quiet", axum::routing::post(|| async {}).put(|| async {}).delete(|| async {}).get(|| async {}))
            .route("/api/admin/demo/said", axum::routing::post(said))
            .route("/api/admin/demo/look", axum::routing::post(|request: axum::extract::Request| async move { relay_core::access::Noted::only_read(&request.into_parts().0) }))
            .route("/api/admin/demo/refused", axum::routing::post(|| async { StatusCode::BAD_REQUEST }))
    }
    fn attach(&self, host: &Host) {
        let _ = self.host.set(host.clone());
    }
    fn health(&self) -> relay_core::Health {
        let state = if self.broken.load(Ordering::SeqCst) { relay_core::HealthState::Error } else { relay_core::HealthState::Ok };
        relay_core::Health::new(state, "")
    }
    fn start(&self, _host: Host, _settings: Value) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async { Ok(()) })
    }
    fn stop(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }
}

async fn changing(name: &str) -> (Arc<Registry>, Arc<Mutex<Vec<String>>>, Arc<AtomicBool>) {
    let config = Arc::new(Config::load(&folder(name).join("config.json")).expect("config"));
    let host = Host::new(Shutdown::new());
    let ledger = Ledger::default();
    let entries = Arc::clone(&ledger.0);
    host.set_authorizer(Arc::new(ledger));
    let module = Changing::default();
    let broken = Arc::clone(&module.broken);
    let mut registry = Registry::new(config, host);
    registry.register(Arc::new(module)).expect("registers");
    let registry = Arc::new(registry);
    registry.set_enabled("admin_demo", true).await.expect("on");
    (registry, entries, broken)
}

#[tokio::test]
async fn every_successful_admin_change_leaves_one_audit_entry() {
    let (registry, entries, _) = changing("audit").await;
    let app = registry.routes();
    for (method, path) in [("POST", "quiet"), ("PUT", "quiet"), ("DELETE", "quiet"), ("GET", "quiet"), ("POST", "said"), ("POST", "look"), ("POST", "refused")] {
        let request = Request::builder().method(method).uri(format!("/api/admin/demo/{path}")).body(Body::empty()).expect("request");
        app.clone().oneshot(request).await.expect("response");
    }
    let wrote: Vec<String> = entries.lock().expect("ledger").clone();
    assert_eq!(wrote, [
        "api.change: POST /api/admin/demo/quiet",
        "api.change: PUT /api/admin/demo/quiet",
        "api.change: DELETE /api/admin/demo/quiet",
        "admin_demo.said: Said it",
    ]);
}

#[tokio::test]
async fn a_module_that_fails_is_reported_once_and_once_more_when_it_recovers() {
    let (registry, _, broken) = changing("health").await;
    let mut down = std::collections::BTreeMap::new();
    assert!(registry.health_changes(&mut down).is_empty());
    broken.store(true, Ordering::SeqCst);
    assert_eq!(registry.health_changes(&mut down), [(true, "Admin demo")]);
    assert!(registry.health_changes(&mut down).is_empty());
    broken.store(false, Ordering::SeqCst);
    assert_eq!(registry.health_changes(&mut down), [(false, "Admin demo")]);
    broken.store(true, Ordering::SeqCst);
    registry.health_changes(&mut down);
    registry.set_enabled("admin_demo", false).await.expect("off");
    assert!(registry.health_changes(&mut down).is_empty(), "switched off is not recovered");
}
