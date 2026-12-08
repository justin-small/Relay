#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! A panel's button end to end (#223): the server's own panel registry hands a panel its key, the Panel buttons module takes
//! the press, and Companion and a webhook (real sockets) are called.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::http::Request;
use axum::response::Response;
use axum::Router;
use http_body_util::BodyExt;
use relay_auth::{Auth, Cost};
use relay_core::access::Authorizer;
use relay_core::caps::{page_ref, PanelButtons, PanelPages, PanelsCap, PANELS, PANEL_BUTTONS, PANEL_PAGES};
use relay_core::future::BoxFuture;
use relay_core::{Host, Module, SettingsStore, Shutdown};
use relay_server::accounts::Accounts;
use relay_server::pages::Pages;
use relay_server::show::PanelsForModules;
use relay_show::panels::Update;
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tower::ServiceExt;

#[derive(Default)]
struct Store(Mutex<HashMap<String, Value>>);

impl SettingsStore for Store {
    fn read(&self, key: &str) -> Option<Value> {
        self.0.lock().unwrap().get(key).cloned()
    }
    fn save(&self, key: &str, changes: &Value) -> Result<(), relay_core::AppError> {
        self.replace(key, changes)
    }
    fn replace(&self, key: &str, value: &Value) -> Result<(), relay_core::AppError> {
        self.0.lock().unwrap().insert(key.to_owned(), value.clone());
        Ok(())
    }
    fn add_secret(&self, _key: &str, _field: &str) {}
}

struct Anyone;

impl Authorizer for Anyone {
    fn require<'a>(&'a self, _r: &'a axum::http::request::Parts, _p: &'static str) -> BoxFuture<'a, Result<(), Response>> {
        Box::pin(async { Ok(()) })
    }
    fn note<'a>(&'a self, _r: &'a axum::http::request::Parts, _a: &'a str, _s: &'a str, _t: &'a str, _d: Option<Value>) -> BoxFuture<'a, ()> {
        Box::pin(async {})
    }
    fn record<'a>(&'a self, _a: &'a str, _s: &'a str, _t: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async {})
    }
}

/// Answer one request on `listener` with `status`, and give back what arrived.
async fn answer_once(listener: &TcpListener, status: &str) -> String {
    let (mut stream, _) = tokio::time::timeout(Duration::from_secs(5), listener.accept()).await.expect("a press arrives").unwrap();
    let (mut got, mut chunk) = (String::new(), [0u8; 2048]);
    loop {
        let n = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut chunk)).await.expect("the request ends").unwrap();
        got.push_str(&String::from_utf8_lossy(&chunk[..n]));
        let Some((head, body)) = got.split_once("\r\n\r\n") else { continue };
        let length: usize = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse().unwrap())).unwrap_or(0);
        if n == 0 || body.len() >= length {
            break;
        }
    }
    stream.write_all(format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").as_bytes()).await.unwrap();
    got
}

async fn post(routes: &Router, path: &str, body: &Value) -> (u16, Value) {
    let request = Request::post(path).header("Content-Type", "application/json").body(Body::from(body.to_string())).unwrap();
    let answer = routes.clone().oneshot(request).await.unwrap();
    let status = answer.status().as_u16();
    let bytes = answer.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

fn panel(n: u8) -> String {
    format!("{n:032x}")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_panel_with_the_key_presses_companion_and_a_webhook() {
    let dir = std::env::temp_dir().join(format!("relay-panel-buttons-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("config.json"), "{}").unwrap();

    let auth = Auth::open(&dir.join("relay.db"), Cost::fast()).await.unwrap();
    let pool = auth.pool().clone();
    let accounts = Accounts::new(auth, Pages::new(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../app")), dir.join("config.json"));
    let shutdown = Shutdown::new();
    let api = relay_server::show::start(pool, accounts, Arc::new(relay_config::Settings::new(&dir.join("config.json"))), shutdown.clone()).await.expect("the tables are there");
    for n in 1..=4 {
        api.panels.checkin(&json!({"id": panel(n), "name": format!("Booth {n}"), "version": "0.8.0", "feeds": [{"stream": "buttons"}]}), "10.0.0.9").unwrap();
    }

    let companion = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let hook = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let store = Arc::new(Store::default());
    store.replace("button_surface", &json!({"companion": format!("http://{}", companion.local_addr().unwrap()), "buttons": [
        {"id": "b1", "label": "Lights", "colour": "green", "type": "companion", "page": 3, "row": 1, "column": 2},
        {"id": "b2", "label": "Bell", "colour": "", "type": "webhook", "url": format!("http://{}/bell", hook.local_addr().unwrap())},
    ]})).unwrap();
    let host = Host::new(shutdown.clone()).with_store(Arc::clone(&store) as _);
    host.set_authorizer(Arc::new(Anyone));
    host.provide("core", PANELS, Arc::new(PanelsCap(Arc::new(PanelsForModules(Arc::clone(&api.panels))))));
    let module: Arc<dyn Module> = relay_server::modules::all().into_iter().find(|m| m.manifest().id == "button_surface").unwrap();
    module.attach(&host);
    module.start(host.clone(), json!({})).await.unwrap();
    let routes = module.routes();

    let offered = (host.using::<PanelButtons>(PANEL_BUTTONS).expect("offered while on").0)();
    assert_eq!(offered[0], json!({"id": "b1", "label": "Lights", "colour": "green"}));

    let press = |n: u8, button: &str| format!("/api/panels/{}/buttons/{button}", panel(n));
    assert_eq!(post(&routes, &press(1, "b1"), &json!({"key": "x"})).await, (403, json!({"ok": false, "error": "not_allowed"})));
    assert_eq!(post(&routes, &press(9, "b1"), &json!({})).await.0, 404, "a panel nobody has heard of");

    let key = |n: u8| {
        api.panels.update(&panel(n), &Update { buttons: Some(true), ..Update::default() }).unwrap();
        let told = api.panels.service(&panel(n));
        assert_eq!(told["mode"], "off", "buttons give no say over Planning Center");
        assert_eq!(told.get("key"), None);
        told["button_key"].as_str().expect("the panel is told its key").to_owned()
    };
    let (one, two, three, four) = (key(1), key(2), key(3), key(4));
    assert_ne!(one, two);
    assert_eq!(post(&routes, &press(1, "b1"), &json!({"key": two})).await, (403, json!({"ok": false, "error": "bad_key"})));

    let (answer, seen) = tokio::join!(
        async { post(&routes, &press(1, "b1"), &json!({"key": one})).await },
        answer_once(&companion, "200 OK"),
    );
    assert_eq!(answer, (200, json!({"ok": true})));
    assert!(seen.starts_with("POST /api/location/3/1/2/press HTTP/1.1\r\n"), "{seen}");
    assert_eq!(post(&routes, &press(1, "b1"), &json!({"key": one})).await, (429, json!({"ok": false, "error": "too_fast"})));

    let (answer, seen) = tokio::join!(
        async { post(&routes, &press(2, "b2"), &json!({"key": two})).await },
        answer_once(&hook, "500 Broken"),
    );
    assert_eq!(answer, (502, json!({"ok": false, "error": "refused"})));
    assert!(seen.starts_with("POST /bell HTTP/1.1\r\n") && seen.contains("\"panel\":\"Booth 2\""), "{seen}");
    let page = routes.clone().oneshot(Request::get("/api/admin/button-surface").body(Body::empty()).unwrap()).await.unwrap();
    let page: Value = serde_json::from_slice(&page.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(page["last_error"], "The last press was answered with an error.");

    assert_eq!(post(&routes, &press(3, "b7"), &json!({"key": three})).await, (404, json!({"ok": false, "error": "unknown_button"})));

    api.panels.update(&panel(4), &Update { buttons: Some(false), ..Update::default() }).unwrap();
    assert_eq!(post(&routes, &press(4, "b1"), &json!({"key": four})).await.1["error"], "not_allowed", "switched off again");

    module.stop().await;
    assert!(host.using::<PanelButtons>(PANEL_BUTTONS).is_none(), "nothing is offered once it stops");

    // A page a module offers (#380): core checks the key and the pace, the module does the press.
    let page = page_ref("fake", "worship");
    let pressed: Arc<Mutex<Vec<(String, String, String)>>> = Arc::default();
    let (id, said) = (page.clone(), Arc::clone(&pressed));
    host.provide(
        "fake",
        &format!("{PANEL_PAGES}fake"),
        Arc::new(PanelPages {
            list: Box::new(move || vec![(id.clone(), "Worship".to_owned())]),
            read: Box::new(|_| Box::pin(async { Some((0..26).map(|n| json!({"id": format!("c{n}"), "label": "Verse", "colour": "blue"})).collect()) })),
            press: Box::new(move |page, button, panel| {
                said.lock().unwrap().push((page, button.clone(), panel));
                Box::pin(async move {
                    match button.as_str() {
                        "c0" => Ok(()),
                        "gone" => Err("unknown_button"),
                        _ => Err("unreachable"),
                    }
                })
            }),
        }),
    );
    let message = relay_server::buttons::reader(host.clone(), Some(page.clone()))().await;
    assert_eq!((message["title"].clone(), message["more"].clone(), message["buttons"].as_array().unwrap().len()), (json!("Worship"), json!(2), 24));
    let unknown = relay_server::buttons::reader(host.clone(), Some("0".repeat(16)))().await;
    assert_eq!(unknown, json!({"type": "buttons", "buttons": []}));

    let pages = relay_server::buttons::routes(host.clone());
    let path = |n: u8, page: &str, button: &str| format!("/api/panels/{}/pages/{page}/{button}", panel(n));
    assert_eq!(post(&pages, &path(9, &page, "c0"), &json!({})).await, (404, json!({"ok": false, "error": "unknown_panel"})));
    assert_eq!(post(&pages, &path(4, &page, "c0"), &json!({"key": four})).await, (403, json!({"ok": false, "error": "not_allowed"})));
    assert_eq!(post(&pages, &path(1, &page, "c0"), &json!({"key": two})).await, (403, json!({"ok": false, "error": "bad_key"})));
    assert_eq!(post(&pages, &path(1, &page, "c0"), &json!({"key": "a".repeat(600)})).await.0, 413);
    assert!(pressed.lock().unwrap().is_empty(), "nothing reaches the module without the key");
    assert_eq!(post(&pages, &path(1, &page, "c0"), &json!({"key": one})).await, (200, json!({"ok": true})));
    assert_eq!(post(&pages, &path(1, &page, "c0"), &json!({"key": one})).await, (429, json!({"ok": false, "error": "too_fast"})));
    assert_eq!(post(&pages, &path(2, &page, "gone"), &json!({"key": two})).await, (404, json!({"ok": false, "error": "unknown_button"})));
    assert_eq!(post(&pages, &path(3, &page, "c1"), &json!({"key": three})).await, (502, json!({"ok": false, "error": "unreachable"})));
    assert_eq!(pressed.lock().unwrap()[0], (page.clone(), "c0".to_owned(), "Booth 1".to_owned()));
    shutdown.trigger();
    let _ = std::fs::remove_dir_all(&dir);
}
