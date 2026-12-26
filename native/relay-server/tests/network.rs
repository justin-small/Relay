#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! The Network page, the gear registry and Connections over HTTP (#767), on a real relay.db with the app's migrations and a
//! real config.json, through the routers the server serves. The one module is played by the test: what it reports is fixed.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use axum::Router;
use http_body_util::BodyExt;
use relay_auth::{Auth, Cost, NewUser};
use relay_core::caps::{GearFeed, GearRename};
use relay_core::module::{Host, Manifest, Module, Traffic};
use relay_core::future::BoxFuture;
use relay_core::{AppError, Registry};
use relay_server::accounts::Accounts;
use relay_server::connections_routes::{self, Connections};
use relay_server::mdnsscan::Found;
use relay_server::network_routes::{self, Ages, Network, Scan};
use relay_server::pages::Pages;
use relay_server::serve::{Conn as Peer, LocalIp};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tower::ServiceExt;

static MANIFEST: Manifest = Manifest {
    id: "fakegear",
    name: "Fake gear",
    version: "1.0.0",
    summary: "Plays a switch for the tests.",
    settings_key: "fakegear",
    guide: "",
    uses: &[],
    route_prefixes: &[],
    renamed_from: "",
    section: "",
};

struct Fake;

impl Module for Fake {
    fn manifest(&self) -> &Manifest {
        &MANIFEST
    }
    fn start(&self, _host: Host, _settings: Value) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async { Ok(()) })
    }
    fn stop(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }
    fn traffic(&self) -> &'static [Traffic] {
        &[Traffic { id: "fakegear", label: "Fake traffic", media: false, exclusive: false }]
    }
    fn network_map_adds(&self) -> &'static str {
        "A switch and the camera on it."
    }
    fn secret_settings(&self) -> &'static [&'static str] {
        &["token"]
    }
}

fn devices() -> Value {
    json!({"devices": [
        {"name": "core-switch", "kind": "switch", "mac": "aa:bb:cc:00:00:01", "ips": ["10.9.0.2"], "identified_by": ["test"],
         "ports": [{"port": 1, "label": "Port 1", "up": true}, {"port": 2, "label": "Port 2", "up": true}]},
        {"name": "camera", "kind": "camera", "mac": "aa:bb:cc:00:00:02", "ips": ["10.9.0.3"], "uplink_mac": "aa:bb:cc:00:00:01", "uplink_port": 2, "identified_by": ["test"]},
    ],
    "ports": [{"gear": null, "key": "blackmagic:hub", "items": [{"key": "in1", "kind": "sdi", "direction": "in", "gear_name": "Input 1"}]}]})
}

fn password() -> &'static str {
    static P: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    P.get_or_init(|| format!("{:016x}{:016x}", rand::random::<u64>(), rand::random::<u64>()))
}

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Site {
    dir: Dir,
    auth: Auth,
    router: Router,
    renamed: Arc<Mutex<Vec<(String, String)>>>,
    sync: Arc<network_routes::Ctx>,
    host: Host,
}

async fn site(tag: &str) -> Site {
    site_with(tag, Arc::new(Mutex::new(devices())), false).await
}

/// A site whose module reports whatever `feed` holds, with core's channels when `channels` is set.
async fn site_with(tag: &str, feed: Arc<Mutex<Value>>, channels: bool) -> Site {
    site_searching(tag, feed, channels, None, Ages::default()).await
}

/// A site that looks for announced devices with `scan` and reads again what is older than `ages`.
async fn site_searching(tag: &str, feed: Arc<Mutex<Value>>, channels: bool, scan: Option<Scan>, ages: Ages) -> Site {
    let dir = std::env::temp_dir().join(format!("relay-network-{tag}-{}-{:x}", std::process::id(), rand::random::<u32>()));
    std::fs::create_dir_all(&dir).unwrap();
    let config = dir.join("config.json");
    std::fs::write(&config, json!({"modules": {"fakegear": {"enabled": true}}}).to_string()).unwrap();
    let auth = Auth::open(&dir.join("relay.db"), Cost::fast()).await.unwrap();
    let pool = auth.pool().clone();
    relay_show::gear::check_tables(&pool).await.unwrap();
    connections_routes::check_tables(&pool).await.unwrap();
    let app_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../app");
    let acc = Accounts::new(auth.clone(), Pages::new(&app_dir), config.clone());
    let shared = Arc::new(relay_core::Config::load(&config).unwrap());
    let host = Host::new(relay_core::Shutdown::new()).with_store(Arc::new(relay_core::store::PlainStore(Arc::clone(&shared))));
    host.provide("fakegear", "gear.fakegear", Arc::new(GearFeed(Box::new(move || Some(feed.lock().unwrap().clone()).filter(|f| !f.is_null())))));
    let renamed: Arc<Mutex<Vec<(String, String)>>> = Arc::default();
    let heard = Arc::clone(&renamed);
    host.provide("fakegear", "gear.rename.fakegear", Arc::new(GearRename {
        can: Box::new(|_| true),
        rename: Box::new(move |k, n| {
            heard.lock().unwrap().push((k.to_owned(), n.to_owned()));
            Ok(())
        }),
    }));
    let mut registry = Registry::new(Arc::new(relay_core::Config::load(&config).unwrap()), host.clone());
    registry.register(Arc::new(Fake)).unwrap();
    let registry = Arc::new(registry);
    let settings = Arc::new(relay_config::Settings::new(&config));
    let core = channels.then(|| relay_audio::Channels::new(pool.clone()));
    let (network, sync) = network_routes::routes(Network {
        acc: Arc::clone(&acc),
        host: host.clone(),
        modules: Arc::clone(&registry),
        gear: Arc::new(relay_show::gear::Registry::new(pool.clone())),
        places: relay_show::screens::Screens::new(pool.clone()),
        settings: Arc::clone(&settings),
        channels: core.clone(),
        routing: core.map(|c| relay_audio::routing::Routing::new(c, pool.clone())),
        scan,
        ages,
        serving: Arc::default(),
    });
    let connections = connections_routes::routes(Connections { acc, pool, net: host.net().clone(), modules: registry, settings });
    let netops = relay_server::netops_routes::routes(Arc::clone(&sync));
    Site { dir: Dir(dir), auth, router: network.merge(netops).merge(connections), renamed, sync, host }
}

impl Site {
    async fn cookie(&self, username: &str, role: &str) -> String {
        let user = self.auth.create_user(NewUser { username, name: username, role, password: password(), temporary: false }, None).await.unwrap();
        format!("relay_admin={}", self.auth.start_session(&user, "password", None, "").await.unwrap().token)
    }

    async fn send(&self, method: Method, uri: &str, cookie: &str, body: Option<Value>) -> (StatusCode, Value) {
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
        req.extensions_mut().insert(Peer { peer: "192.168.1.50:5000".parse::<SocketAddr>().unwrap(), local_port: 8443, secure: true });
        req.extensions_mut().insert(LocalIp(IpAddr::V4(Ipv4Addr::LOCALHOST)));
        let resp = self.router.clone().oneshot(req).await.unwrap();
        let status = resp.status();
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    async fn get(&self, uri: &str, cookie: &str) -> Value {
        let (status, body) = self.send(Method::GET, uri, cookie, None).await;
        assert_eq!(status, StatusCode::OK, "{uri}: {body}");
        body
    }

    async fn post(&self, uri: &str, cookie: &str, body: Value) -> (StatusCode, Value) {
        self.send(Method::POST, uri, cookie, Some(body)).await
    }

    async fn audited(&self) -> Vec<String> {
        let found = self.auth.search_audit(relay_auth::Search::default()).await.unwrap();
        found.entries.iter().map(|e| e.action.clone()).collect()
    }
}

fn named<'a>(list: &'a Value, key: &str, value: &str) -> &'a Value {
    list.as_array().unwrap().iter().find(|d| d[key] == value).unwrap_or_else(|| panic!("no {key} {value} in {list}"))
}

#[tokio::test]
async fn every_route_asks_for_its_permission() {
    let s = site("perms").await;
    let viewer = s.cookie("view1", "viewer").await;
    let gets = ["/api/admin/network", "/api/admin/network/map", "/api/admin/network/cables", "/api/admin/network/trace", "/api/admin/connections"];
    let posts = [
        "/api/admin/network/map/labels",
        "/api/admin/network/map/places",
        "/api/admin/network/cables",
        "/api/admin/network/cables/1/note",
        "/api/admin/network/ports/relay/1/rename",
        "/api/admin/network/classes/crew",
        "/api/admin/network/classes/crew/test",
        "/api/admin/network/ports/port:relay:1/forget",
        "/api/admin/connections",
        "/api/admin/connections/test",
        "/api/admin/connections/1",
    ];
    for uri in gets {
        assert_eq!(s.send(Method::GET, uri, "", None).await.0, StatusCode::UNAUTHORIZED, "{uri}");
    }
    for uri in posts {
        assert_eq!(s.post(uri, "", json!({})).await.0, StatusCode::UNAUTHORIZED, "{uri}");
        assert_eq!(s.post(uri, &viewer, json!({})).await.0, StatusCode::FORBIDDEN, "{uri}");
    }
    for uri in ["/api/admin/network/cables/1", "/api/admin/connections/1"] {
        assert_eq!(s.send(Method::DELETE, uri, &viewer, None).await.0, StatusCode::FORBIDDEN, "{uri}");
    }
    assert!(!s.audited().await.iter().any(|a| a.starts_with("network.") || a.starts_with("connection.")));
}

#[tokio::test]
async fn a_module_that_stops_reporting_keeps_its_last_devices() {
    let feed = Arc::new(Mutex::new(devices()));
    let s = site_with("silent", Arc::clone(&feed), false).await;
    let admin = s.cookie("pat", "admin").await;
    let first = s.get("/api/admin/network/map?refresh=1", &admin).await;
    assert_eq!(named(&first["sources"], "id", "fakegear")["error"], "");
    *feed.lock().unwrap() = Value::Null;
    let then = s.get("/api/admin/network/map?refresh=1", &admin).await;
    let source = named(&then["sources"], "id", "fakegear");
    assert_eq!((&source["count"], source["error"] != ""), (&json!(2), true), "{source}");
    named(&then["devices"], "name", "camera");
}

#[tokio::test]
async fn the_signal_path_joins_cables_and_a_modules_hops() {
    let feed = json!({
        "ports": [
            {"key": "blackmagic:cam", "items": [{"key": "out1", "kind": "sdi", "direction": "out", "gear_name": "SDI out"}]},
            {"key": "blackmagic:hub", "items": [{"key": "in1", "kind": "sdi", "direction": "in", "gear_name": "Input 1"},
                                              {"key": "eth", "kind": "eth", "direction": "both", "gear_name": "ETH"}]},
        ],
        "channels": [{"within": "hub:", "items": [{"key": "hub:vin0", "kind": "video", "direction": "source", "gear_name": "Camera 1"}]}],
    });
    let s = site_with("trace", Arc::new(Mutex::new(feed)), true).await;
    // Reading the path writes nothing down: the server's own round does.
    s.sync.sync_gear().await;
    let admin = s.cookie("pat", "admin").await;
    let points = s.get("/api/admin/network/trace", &admin).await["points"].clone();
    assert!(!points.as_array().unwrap().iter().any(|p| p["name"] == "ETH"), "network connectors are not signal: {points}");
    let id = |name: &str| named(&points, "name", name)["id"].as_str().unwrap().to_owned();
    let (cam, input, signal) = (id("SDI out"), id("Input 1"), id("Camera 1"));

    // With no cable the input is a gap, said and not guessed.
    let walk = s.get(&format!("/api/admin/network/trace?from={input}"), &admin).await;
    assert_eq!(walk["upstream"]["end"], "gap", "{walk}");
    assert_eq!(walk["upstream"]["note"], "No cable is recorded into this connector.");

    assert_eq!(s.post("/api/admin/network/cables", &admin, json!({"a": input, "b": cam})).await.0, StatusCode::OK);
    s.host.provide("fakegear", "trace.fakegear", Arc::new(relay_core::caps::TraceSource {
        permission: "network.view",
        hops: Box::new(|| Box::pin(async {
            vec![json!({"from": {"port": ["blackmagic:hub", "in1"]}, "to": {"end": ["fakegear", "hub:vin0"]}, "by": "reported by fake", "state": "ok", "why": ""}),
                 json!({"from": {"end": ["fakegear", "hub:vin0"]}, "to": {"id": "wall", "name": "Lobby wall", "device": "Lobby"}, "by": "reported by fake", "state": "differs", "why": "It is dark."})]
        })),
    }));
    // The id may arrive escaped, as a browser sends it.
    let walk = s.get(&format!("/api/admin/network/trace?from={}", signal.replace(':', "%3A")), &admin).await;
    let up = &walk["upstream"]["links"][0];
    assert_eq!(up["node"]["id"], input.as_str(), "{walk}");
    assert_eq!(up["node"]["links"][0]["node"]["id"], cam.as_str(), "the cable is followed against the signal, whichever end was typed first");
    assert_eq!(up["node"]["links"][0]["by"], "cable recorded by operator");
    let down = &walk["downstream"]["links"][0];
    assert_eq!((down["node"]["name"].as_str(), down["state"].as_str(), down["why"].as_str()), (Some("Lobby wall"), Some("differs"), Some("It is dark.")));

    // A module that is off takes only its own hops with it.
    s.host.withdraw_all("fakegear");
    let walk = s.get(&format!("/api/admin/network/trace?from={cam}"), &admin).await;
    assert_eq!(walk["downstream"]["links"][0]["node"]["id"], input.as_str(), "{walk}");
    assert_eq!(walk["downstream"]["links"][0]["node"]["links"], json!([]));
    assert_eq!(s.send(Method::GET, "/api/admin/network/trace?from=nothing", &admin, None).await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn the_map_adopts_gear_and_keeps_what_the_operator_typed() {
    let s = site("map").await;
    let admin = s.cookie("pat", "admin").await;
    let map = s.get("/api/admin/network/map?refresh=1", &admin).await;
    let camera = named(&map["devices"], "name", "camera").clone();
    let switch = named(&map["devices"], "name", "core-switch").clone();
    let (cam, sw) = (camera["id"].as_str().unwrap(), switch["id"].as_str().unwrap());
    assert_eq!(camera["parent"], switch["id"]);
    assert_eq!(named(&map["sources"], "id", "fakegear")["count"], 2);
    // The cable the module reports is a core cable, marked as reported.
    let cables = map["cables"].as_array().unwrap();
    assert_eq!(cables.len(), 1, "{cables:?}");
    assert_eq!(cables[0]["by"], "fakegear");

    let (status, saved) = s.post("/api/admin/network/map/labels", &admin, json!({"names": {cam: "Balcony cam"}, "notes": {cam: "Check the mount", format!("{sw}#2"): "PoE"}})).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["names"][cam], "Balcony cam");
    assert_eq!(saved["notes"][format!("{sw}#2")], "PoE");
    assert_eq!(s.post("/api/admin/network/map/labels", &admin, json!({"names": []})).await, (StatusCode::BAD_REQUEST, json!({"error": "names and notes must be objects"})));

    let (status, saved) = s.post("/api/admin/network/map/places", &admin, json!({"places": [{"name": "Booth closet", "gear": [sw, cam]}]})).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["places"], json!([{"name": "Booth closet", "gear": [sw, cam]}]));
    assert_eq!(s.post("/api/admin/network/map/places", &admin, json!({})).await.1, json!({"error": "places must be a list"}));
    // Only what is named changes: the page lists switches, so the camera and a rack it does not list stay.
    let save = |body: Value| {
        let (s, admin) = (&s, &admin);
        async move { s.post("/api/admin/network/map/places", admin, body).await.1["places"].clone() }
    };
    assert_eq!(save(json!({"places": []})).await, saved["places"], "a list that names nothing changes nothing");
    assert_eq!(save(json!({"places": [{"name": "Booth closet", "gear": [sw]}]})).await[0]["gear"].as_array().map(Vec::len), Some(2), "unlisted gear stays");
    // A switch that is "Not placed" leaves; a rack still holding gear is not deleted.
    let left = save(json!({"places": [], "unplaced": [sw], "removed": ["Booth closet"]})).await;
    assert_eq!(left, json!([{"name": "Booth closet", "gear": [cam]}]));
    let gone = save(json!({"places": [], "unplaced": [cam], "removed": ["Booth closet"]})).await;
    assert_eq!(gone, json!([]));

    let map = s.get("/api/admin/network/map", &admin).await;
    let camera = named(&map["devices"], "id", cam);
    assert_eq!((&camera["name"], &camera["own_name"]), (&json!("Balcony cam"), &json!("camera")));
    let audited = s.audited().await;
    for action in ["network.labels", "network.places"] {
        assert!(audited.iter().any(|a| a == action), "{action}: {audited:?}");
    }
}

#[tokio::test]
async fn names_saved_in_config_move_onto_gear_once() {
    let s = site("legacy").await;
    let admin = s.cookie("pat", "admin").await;
    let path = s.dir.0.join("config.json");
    std::fs::write(&path, json!({"modules": {"fakegear": {"enabled": true}}, "network_map": {"names": {"mac:aa:bb:cc:00:00:09": "Old printer"}, "notes": {}, "places": []}}).to_string()).unwrap();
    let (status, saved) = s.post("/api/admin/network/map/labels", &admin, json!({})).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["names"]["mac:aa:bb:cc:00:00:09"], "Old printer");
    let config: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(config["network_map"]["names"], json!({}));
}

#[tokio::test]
async fn cables_are_recorded_noted_and_removed() {
    let s = site("cables").await;
    let admin = s.cookie("pat", "admin").await;
    s.sync.sync_gear().await;
    s.get("/api/admin/network/map?refresh=1", &admin).await;
    let read = s.get("/api/admin/network/cables", &admin).await;
    let gear = read["gear"].as_array().unwrap();
    let port = |kind: &str, key: &str| {
        let g = gear.iter().find(|g| g["name"] == kind).unwrap_or_else(|| panic!("{read}"));
        named(&g["ports"], "key", key)["ref"].as_str().unwrap().to_owned()
    };
    // The connector the module reports for its own gear is there without the map having run.
    let hub = gear.iter().find(|g| g["ports"].as_array().unwrap().iter().any(|p| p["key"] == "in1")).expect("the hub's connector");
    let a = hub["ports"][0]["ref"].as_str().unwrap().to_owned();
    let b = port("core-switch", "1");

    assert_eq!(s.post("/api/admin/network/cables", &admin, json!({"a": a, "b": "nope"})).await.1, json!({"error": "Pick a port for each end of the cable."}));
    let (status, made) = s.post("/api/admin/network/cables", &admin, json!({"a": a, "b": b, "note": "blue"})).await;
    assert_eq!(status, StatusCode::OK, "{made}");
    assert_eq!(s.post("/api/admin/network/cables", &admin, json!({"a": b, "b": a})).await.0, StatusCode::CONFLICT);
    let id = named(&made["cables"], "ref", made["cable"].as_str().unwrap())["id"].as_i64().unwrap();

    let (_, noted) = s.post(&format!("/api/admin/network/cables/{id}/note"), &admin, json!({"text": "red"})).await;
    assert_eq!(named(&noted["cables"], "ref", made["cable"].as_str().unwrap())["note"], "red");
    assert_eq!(s.post(&format!("/api/admin/network/cables/{id}/note"), &admin, json!({"text": "x".repeat(301)})).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(s.post("/api/admin/network/cables/9999/note", &admin, json!({"text": ""})).await.0, StatusCode::NOT_FOUND);

    let (status, after) = s.send(Method::DELETE, &format!("/api/admin/network/cables/{id}"), &admin, None).await;
    assert_eq!(status, StatusCode::OK, "{after}");
    assert_eq!(s.send(Method::DELETE, &format!("/api/admin/network/cables/{id}"), &admin, None).await.0, StatusCode::NOT_FOUND);

    let pid = b.rsplit(':').next().unwrap();
    let (status, renamed) = s.post(&format!("/api/admin/network/ports/relay/{pid}/rename"), &admin, json!({"name": "Uplink"})).await;
    assert_eq!(status, StatusCode::OK, "{renamed}");
    assert_eq!((&renamed["port"]["name"], &renamed["device_updated"]), (&json!("Uplink"), &json!(false)));
    assert_eq!(s.post("/api/admin/network/ports/relay/9999/rename", &admin, json!({"name": "x"})).await.0, StatusCode::NOT_FOUND);
    let audited = s.audited().await;
    for action in ["network.cable_add", "network.cable_note", "network.cable_remove", "network.port_rename"] {
        assert!(audited.iter().any(|a| a == action), "{action}: {audited:?}");
    }
    assert!(s.renamed.lock().unwrap().is_empty(), "a rename in Relay only never reaches the gear");
}

#[tokio::test]
async fn routes_are_checked_before_they_are_saved() {
    let s = site("routes").await;
    let admin = s.cookie("pat", "admin").await;
    let seen = s.get("/api/admin/network", &admin).await;
    assert_eq!(seen["browsing_from"], "127.0.0.1");
    assert_eq!(seen["policies"], json!(["strict", "fallback"]));
    let class = named(&seen["classes"], "id", "fakegear");
    assert_eq!((&class["owner"], &class["status"], &class["port_id"]), (&json!("Fake gear"), &json!("default"), &Value::Null));

    assert_eq!(s.post("/api/admin/network/classes/nothing", &admin, json!({})).await, (StatusCode::CONFLICT, json!({"error": "There is no such traffic."})));
    assert_eq!(s.post("/api/admin/network/classes/fakegear", &admin, json!({"port_id": 4})).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(s.post("/api/admin/network/classes/fakegear", &admin, json!({"port_id": "mac:00:00:00:00:00:00"})).await.1, json!({"error": "Choose one of the network ports listed on this page."}));
    assert_eq!(s.post("/api/admin/network/classes/fakegear", &admin, json!({"policy": "maybe"})).await.1, json!({"error": "Choose strict or use the default network."}));
    // The spare must not depend on one port, so its link has no strict choice.
    assert_eq!(class["policies"], json!(["strict", "fallback"]));
    assert_eq!(named(&seen["classes"], "id", "spare")["policies"], json!(["fallback"]));
    assert_eq!(s.post("/api/admin/network/classes/spare", &admin, json!({"policy": "strict"})).await.0, StatusCode::CONFLICT);
    assert_eq!(s.post("/api/admin/network/classes/spare", &admin, json!({"policy": "fallback"})).await.0, StatusCode::OK);
    // A test request sends nothing anywhere but asks the OS which way it would go.
    let (status, probe) = s.post("/api/admin/network/classes/fakegear/test", &admin, json!({})).await;
    assert_eq!(status, StatusCode::OK, "{probe}");
    assert_eq!(probe["pinned"], false);
    assert_eq!(s.post("/api/admin/network/classes/nothing/test", &admin, json!({})).await.0, StatusCode::NOT_FOUND);

    let (status, after) = s.post("/api/admin/network/classes/fakegear", &admin, json!({"policy": "strict"})).await;
    assert_eq!(status, StatusCode::OK, "{after}");
    let saved: Value = serde_json::from_str(&std::fs::read_to_string(s.dir.0.join("config.json")).unwrap()).unwrap();
    assert_eq!(saved["network"]["policy"]["fakegear"], "strict");
    assert_eq!(s.post("/api/admin/network/ports/port:relay:9999/forget", &admin, json!({})).await.1, json!({"error": "Relay does not know that network port."}));
    assert!(s.audited().await.iter().any(|a| a == "network.route"));
}

/// A serial server that answers every command with `OK` and its first line.
async fn serial_server() -> u16 {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut buf = [0u8; 256];
                while let Ok(n @ 1..) = sock.read(&mut buf).await {
                    let mut out = b"OK ".to_vec();
                    out.extend(&buf[..n]);
                    if sock.write_all(&out).await.is_err() {
                        break;
                    }
                }
            });
        }
    });
    port
}

#[tokio::test]
async fn connections_are_saved_sealed_tested_and_removed() {
    let s = site("connections").await;
    let admin = s.cookie("pat", "admin").await;
    let secret = format!("pw-{:x}", rand::random::<u64>());
    let port = serial_server().await;
    let serial = json!({"name": "  Booth   projector ", "kind": "serial", "link": {"kind": "tcp", "host": "127.0.0.1", "port": port}});
    let (status, made) = s.post("/api/admin/connections", &admin, serial.clone()).await;
    assert_eq!(status, StatusCode::OK, "{made}");
    assert_eq!((&made["connection"]["name"], &made["connection"]["traffic"]), (&json!("Booth projector"), &json!("connections")));
    let id = made["connection"]["id"].as_i64().unwrap();

    let mut again = serial.clone();
    again["name"] = json!("booth projector");
    assert_eq!(s.post("/api/admin/connections", &admin, again).await, (StatusCode::CONFLICT, json!({"detail": "Another connection already has that name."})));
    assert_eq!(s.post("/api/admin/connections", &admin, json!({"name": "x", "kind": "gpib"})).await.1, json!({"detail": "Choose serial, Modbus or MQTT."}));
    assert_eq!(s.post("/api/admin/connections", &admin, json!({"name": "x", "kind": "serial", "traffic": "nothing", "link": {}})).await.1, json!({"detail": "Relay has no such kind of traffic."}));
    assert_eq!(s.post("/api/admin/connections", &admin, json!({"name": "x", "kind": "serial", "link": {}})).await.1, json!({"detail": "Enter the address of the serial server."}));

    let (status, tested) = s.post("/api/admin/connections/test", &admin, json!({"connection": serial, "probe": {"send": "PWR?"}})).await;
    assert_eq!(status, StatusCode::OK, "{tested}");
    assert_eq!((&tested["ok"], &tested["detail"], &tested["reply"]), (&json!(true), &json!("The device answered."), &json!("OK PWR?\\r")));
    assert_eq!(tested["hex"], "4f 4b 20 50 57 52 3f 0d");
    let quiet = s.post("/api/admin/connections/test", &admin, json!({"connection": serial})).await.1;
    assert_eq!(quiet, json!({"ok": true, "detail": "Connected."}));

    // The MQTT password is sealed in relay.db, never sent back, and kept by an edit that leaves it out.
    let mqtt = json!({"name": "Broker", "kind": "mqtt", "mqtt": {"host": "10.9.0.9", "username": "relay", "password": secret}});
    let (status, made) = s.post("/api/admin/connections", &admin, mqtt.clone()).await;
    assert_eq!(status, StatusCode::OK, "{made}");
    assert_eq!(made["connection"]["settings"]["mqtt"]["has_password"], true);
    assert!(!made.to_string().contains(&secret));
    let broker = made["connection"]["id"].as_i64().unwrap();
    let mut edit = mqtt;
    edit["mqtt"].as_object_mut().unwrap().remove("password");
    let (status, changed) = s.post(&format!("/api/admin/connections/{broker}"), &admin, edit).await;
    assert_eq!(status, StatusCode::OK, "{changed}");
    assert_eq!(changed["connection"]["settings"]["mqtt"]["has_password"], true);
    let stored: String = sqlx::query_scalar("select settings from connections where id = ?").bind(broker).fetch_one(s.auth.pool()).await.unwrap();
    assert!(!stored.contains(&secret), "{stored}");

    // A password this computer cannot open (sealed elsewhere) is kept by an edit that gives no new one.
    let foreign = json!({"mqtt": {"host": "10.9.0.9", "username": "relay", "password": "enc:v1:00000000:AAAA"}}).to_string();
    sqlx::query("update connections set settings = ? where id = ?").bind(&foreign).bind(broker).execute(s.auth.pool()).await.unwrap();
    let again = json!({"name": "Broker", "kind": "mqtt", "mqtt": {"host": "10.9.0.9", "username": "relay"}});
    let (status, changed) = s.post(&format!("/api/admin/connections/{broker}"), &admin, again).await;
    assert_eq!(status, StatusCode::OK, "{changed}");
    let stored: String = sqlx::query_scalar("select settings from connections where id = ?").bind(broker).fetch_one(s.auth.pool()).await.unwrap();
    assert!(stored.contains("enc:v1:00000000:AAAA"), "{stored}");

    let listed = s.get("/api/admin/connections", &admin).await;
    assert!(!listed.to_string().contains(&secret));
    assert_eq!(listed["kinds"], json!(["serial", "modbus", "mqtt"]));
    assert_eq!(listed["connections"].as_array().unwrap().iter().map(|c| c["name"].as_str().unwrap()).collect::<Vec<_>>(), ["Booth projector", "Broker"]);
    assert!(listed["traffic"].as_array().unwrap().iter().any(|t| t == "fakegear"));

    assert_eq!(s.send(Method::DELETE, &format!("/api/admin/connections/{id}"), &admin, None).await, (StatusCode::OK, json!({"ok": true})));
    assert_eq!(s.send(Method::DELETE, &format!("/api/admin/connections/{id}"), &admin, None).await.0, StatusCode::NOT_FOUND);
    let audited = s.audited().await;
    for action in ["connection.add", "connection.change", "connection.remove"] {
        assert!(audited.iter().any(|a| a == action), "{action}: {audited:?}");
    }
}

#[test]
fn a_route_says_changed_until_the_listener_and_the_module_have_moved() {
    let serving = relay_server::system_routes::SharedServing::default();
    let changed = |class: &str, owner: Option<&str>| network_routes::changed(&serving, class, owner, "10.0.0.2");
    assert_eq!(changed("crew", None), None);
    serving.write().unwrap().bound = vec![("crew".into(), vec!["10.0.0.1".into(), "127.0.0.1".into()])];
    assert_eq!(changed("crew", None).as_deref(), Some("10.0.0.2 is new; Relay is moving its listener there."));
    assert_eq!(changed("viewers", None), None);
    serving.write().unwrap().told.insert("fakegear".into(), Some("10.0.0.1".into()));
    assert_eq!(changed("fakegear", Some("fakegear")).as_deref(), Some("10.0.0.2 is new; the module is being told."));
    assert_eq!(changed("fakegear.other", Some("fakegear")), None);
    serving.write().unwrap().told.insert("fakegear".into(), Some("10.0.0.2".into()));
    assert_eq!(changed("fakegear", Some("fakegear")), None);
}

#[tokio::test]
async fn a_sync_records_this_computers_hardware_ports() {
    let s = site("own-ports").await;
    s.sync.sync_gear().await;
    let hardware: Vec<String> = relay_server::netinfo::interfaces().into_iter().filter(|p| !p.virtual_ && p.id.starts_with("mac:")).map(|p| p.id).collect();
    let pool = s.auth.pool().clone();
    let registry = relay_show::gear::Registry::new(pool);
    let relay = registry.by_key("relay:this").await.unwrap().expect("this computer is recorded");
    let have: Vec<String> = registry.ports_of(relay.id).await.unwrap().into_iter().map(|p| p.key).collect();
    for key in hardware {
        assert!(have.contains(&key), "{key} in {have:?}");
    }
}

/// Two sound desks as a module reports them: each channel group names its own gear and limits itself to its own keys.
#[tokio::test]
async fn a_channel_group_makes_its_gear_and_one_silent_device_leaves_the_others_alone() {
    let desk = |id: &str, ip: &str| {
        json!({"key": format!("mixer:{id}"), "name": format!("Desk {id}"), "kind": "mixer", "model": "X32", "within": format!("{id}:"), "device": {"ip": ip},
               "items": [{"key": format!("{id}:in1"), "kind": "audio", "direction": "source", "number": 1, "gear_name": format!("{id} lead")}]})
    };
    let feed = Arc::new(Mutex::new(json!({"channels": [desk("a", "10.9.0.20"), desk("b", "10.9.0.21")]})));
    let s = site_with("desks", Arc::clone(&feed), true).await;
    let pool = s.auth.pool().clone();
    let (gear, channels) = (relay_show::gear::Registry::new(pool.clone()), relay_audio::Channels::new(pool));
    s.sync.sync_gear().await;
    let a = gear.by_key("mixer:a").await.unwrap().expect("desk a is gear");
    assert_eq!(gear.by_key("ip:10.9.0.20").await.unwrap().map(|g| g.id), Some(a.id), "joined to the box at its address");
    let b = gear.by_key("mixer:b").await.unwrap().expect("desk b is gear");
    assert_ne!(a.id, b.id);

    // Desk b stops answering: it says nothing, and desk a's report leaves b's channels as they were.
    *feed.lock().unwrap() = json!({"channels": [desk("a", "10.9.0.20")]});
    s.sync.sync_gear().await;
    let list = channels.listing("audio").await.unwrap();
    let ends: Vec<_> = list.iter().flat_map(|c| &c.ends).map(|e| (e.key.clone(), e.gear, e.missing)).collect();
    assert!(ends.contains(&("a:in1".to_owned(), Some(a.id), false)), "{ends:?}");
    assert!(ends.contains(&("b:in1".to_owned(), Some(b.id), false)), "{ends:?}");
}

#[tokio::test]
async fn an_access_point_with_one_unflagged_port_is_still_cabled_by_it() {
    let feed = Arc::new(Mutex::new(json!({"devices": [
        {"name": "core-switch", "kind": "switch", "mac": "aa:bb:cc:00:00:01", "ips": ["10.9.0.2"], "identified_by": ["test"],
         "ports": [{"port": 1, "label": "Port 1", "up": true}, {"port": 2, "label": "Port 2", "up": true}]},
        {"name": "hall-ap", "kind": "ap", "mac": "aa:bb:cc:00:00:05", "ips": ["10.9.0.5"], "uplink_mac": "aa:bb:cc:00:00:01", "uplink_port": 2, "identified_by": ["test"],
         "ports": [{"port": 1, "label": "Port 1", "up": true, "uplink": false}]},
    ]})));
    let s = site_with("oneport", feed, false).await;
    let admin = s.cookie("pat", "admin").await;
    s.get("/api/admin/network/map?refresh=1", &admin).await;
    let docs = s.get("/api/admin/network/docs", &admin).await;
    let cables = docs["cables"].as_array().unwrap();
    assert!(cables.iter().any(|c| c.to_string().contains("hall-ap") && c.to_string().contains("core-switch")), "{docs}");
}

/// One alert button named "Network", and whether it has been pressed.
struct OneButton(Arc<Mutex<(bool, u32)>>);

impl relay_core::caps::AlertButtons for OneButton {
    fn buttons(&self) -> Vec<(String, String)> {
        vec![("b1".to_owned(), "Network".to_owned())]
    }
    fn exists(&self, id: &str) -> bool {
        id == "b1"
    }
    fn is_on(&self, _id: &str) -> bool {
        self.0.lock().unwrap().0
    }
    fn press(&self, _id: &str, _by: &str) -> bool {
        let mut held = self.0.lock().unwrap();
        *held = (true, held.1 + 1);
        true
    }
}

#[tokio::test]
async fn a_device_its_module_cannot_reach_is_alerted_once_there_is_a_button() {
    let feed = Arc::new(Mutex::new(json!({"devices": [{"ip": "10.9.9.9", "name": "desk", "offline": true}]})));
    let s = site_with("offline-alert", Arc::clone(&feed), false).await;
    let admin = s.cookie("pat", "admin").await;
    let map = s.get("/api/admin/network/map?refresh=1", &admin).await;
    assert!(map["issues"].as_array().unwrap().iter().any(|i| i["kind"] == "offline" && i["title"] == "desk is not answering"), "{map}");

    s.post("/api/admin/network/alerts", &admin, json!({"kinds": ["offline"], "after_s": 10, "button": "Network"})).await;
    let pressed = Arc::new(Mutex::new((false, 0)));
    let old = "update network_problems set since = 0";
    relay_server::netops_routes::watch(&s.sync).await;
    sqlx::query(old).execute(s.auth.pool()).await.unwrap();
    // No button yet: the problem is long enough, but nothing was raised, so it is not marked alerted.
    relay_server::netops_routes::watch(&s.sync).await;
    assert_eq!(s.get("/api/admin/network/alerts", &admin).await["open"][0]["alerted"], false);

    s.host.provide("core", relay_core::caps::ALERT_BUTTONS, Arc::new(relay_core::caps::AlertButtonsCap(Arc::new(OneButton(Arc::clone(&pressed))))));
    relay_server::netops_routes::watch(&s.sync).await;
    assert_eq!(pressed.lock().unwrap().1, 1);
    assert_eq!(s.get("/api/admin/network/alerts", &admin).await["open"][0]["alerted"], true);

    // The alert does not outlast a restart, so it is raised again.
    pressed.lock().unwrap().0 = false;
    relay_server::netops_routes::forget_alerted(&s.sync).await;
    relay_server::netops_routes::watch(&s.sync).await;
    assert_eq!(pressed.lock().unwrap().1, 2);
}

#[tokio::test]
async fn a_spare_that_does_not_answer_is_alerted() {
    use relay_server::spare::{rules::Role, state, Spare, SPARE};
    let s = site("spare-alert").await;
    let admin = s.cookie("pat", "admin").await;
    let pressed = Arc::new(Mutex::new((false, 0)));
    s.host.provide("core", relay_core::caps::ALERT_BUTTONS, Arc::new(relay_core::caps::AlertButtonsCap(Arc::new(OneButton(Arc::clone(&pressed))))));
    let saved = s.post("/api/admin/network/alerts", &admin, json!({"kinds": ["spare"], "after_s": 10, "button": "Network"})).await;
    assert_eq!(saved.1["settings"]["kinds"], json!(["spare"]), "{saved:?}");
    relay_server::netops_routes::watch(&s.sync).await;
    assert_eq!(s.get("/api/admin/network/alerts", &admin).await["open"], json!([]), "a Relay with no spare misses none");

    let folder = s.dir.0.join("pair");
    std::fs::create_dir_all(&folder).unwrap();
    let mut me = state::standby("a".repeat(32));
    me.role = Role::Active;
    let peer = state::Peer { said: state::standby("b".repeat(32)), name: "Booth".into(), addresses: Vec::new(), link: Vec::new(), port: 0, dns: Vec::new(), nics: Vec::new() };
    state::store(&folder, Some(&state::Saved::new(me, String::new(), 0, false, peer))).unwrap();
    let spare = Spare::open(Arc::new(relay_config::Settings::new(&folder.join("config.json"))), "1.0.0", "Main").unwrap();
    s.host.provide("core", SPARE, spare);
    relay_server::netops_routes::watch(&s.sync).await;
    sqlx::query("update network_problems set since = 0").execute(s.auth.pool()).await.unwrap();
    relay_server::netops_routes::watch(&s.sync).await;
    let open = &s.get("/api/admin/network/alerts", &admin).await["open"][0];
    assert_eq!((&open["title"], &open["detail"], &open["alerted"]), (&json!("The spare, Booth, is not ready"), &json!("Does not answer"), &json!(true)));
    assert_eq!(pressed.lock().unwrap().1, 1);
}

/// One alert button named "Network", as the real board keeps it: whether it is on, and which alert is its newest.
struct Board(Arc<Mutex<(bool, u32)>>);

impl relay_core::caps::AlertButtons for Board {
    fn buttons(&self) -> Vec<(String, String)> {
        vec![("b1".to_owned(), "Network".to_owned())]
    }
    fn exists(&self, id: &str) -> bool {
        id == "b1"
    }
    fn is_on(&self, _id: &str) -> bool {
        self.0.lock().unwrap().0
    }
    fn press(&self, _id: &str, _by: &str) -> bool {
        let mut held = self.0.lock().unwrap();
        *held = (true, held.1 + 1);
        true
    }
    fn cancel(&self, _id: &str) -> bool {
        self.0.lock().unwrap().0 = false;
        true
    }
    fn latest(&self, _id: &str) -> Option<(String, String)> {
        let (on, number) = *self.0.lock().unwrap();
        (number > 0).then(|| (number.to_string(), if on { "on" } else { "seen" }.to_owned()))
    }
}

/// BLD-18: the all-clear stops the alert the watcher raised, never one a person pressed on the same button.
#[tokio::test]
async fn the_all_clear_leaves_an_alert_a_person_pressed() {
    let down = json!({"devices": [{"ip": "10.9.9.9", "name": "desk", "offline": true}]});
    let up = json!({"devices": [{"ip": "10.9.9.9", "name": "desk"}]});
    let feed = Arc::new(Mutex::new(down.clone()));
    let s = site_with("all-clear", Arc::clone(&feed), false).await;
    let admin = s.cookie("pat", "admin").await;
    let board = Arc::new(Mutex::new((false, 0)));
    s.host.provide("core", relay_core::caps::ALERT_BUTTONS, Arc::new(relay_core::caps::AlertButtonsCap(Arc::new(Board(Arc::clone(&board))))));
    s.post("/api/admin/network/alerts", &admin, json!({"kinds": ["offline"], "after_s": 10, "button": "Network"})).await;

    for by_person in [false, true] {
        *feed.lock().unwrap() = down.clone();
        s.get("/api/admin/network/map?refresh=1", &admin).await;
        relay_server::netops_routes::watch(&s.sync).await;
        sqlx::query("update network_problems set since = 0").execute(s.auth.pool()).await.unwrap();
        relay_server::netops_routes::watch(&s.sync).await;
        assert!(board.lock().unwrap().0, "raised");
        if by_person {
            // Someone taps it away, then presses the button for a reason of their own.
            let mut held = board.lock().unwrap();
            *held = (true, held.1 + 1);
        }
        *feed.lock().unwrap() = up.clone();
        s.get("/api/admin/network/map?refresh=1", &admin).await;
        relay_server::netops_routes::watch(&s.sync).await;
        assert_eq!(board.lock().unwrap().0, by_person, "pressed by a person: {by_person}");
    }
}

/// BLD-11: gear a source only remembers is on the map, and is not recorded as heard from now.
#[tokio::test]
async fn gear_only_remembered_is_not_recorded_as_heard_from() {
    let feed = Arc::new(Mutex::new(json!({"devices": [
        {"name": "old-switch", "kind": "switch", "mac": "aa:bb:cc:00:00:07", "ips": ["10.9.0.7"], "missed": true, "last_seen": 1000},
    ]})));
    let s = site_with("remembered", Arc::clone(&feed), false).await;
    let admin = s.cookie("pat", "admin").await;
    let map = s.get("/api/admin/network/map?refresh=1", &admin).await;
    let old = named(&map["devices"], "name", "old-switch");
    assert_eq!((&old["missed_by"], &old["last_seen"]), (&json!(["fakegear"]), &json!(1000)), "{old}");
    let gear = relay_show::gear::Registry::new(s.auth.pool().clone());
    assert!(!gear.by_keys().await.unwrap().contains_key("mac:aa:bb:cc:00:00:07"), "nothing adopted it");

    feed.lock().unwrap()["devices"][0]["missed"] = json!(false);
    s.get("/api/admin/network/map?refresh=1", &admin).await;
    assert!(gear.by_keys().await.unwrap().contains_key("mac:aa:bb:cc:00:00:07"), "heard again, it is");
}

#[tokio::test]
async fn racks_lists_snapshots_and_checks_work_over_http() {
    let feed = Arc::new(Mutex::new(devices()));
    let s = site_with("netops", Arc::clone(&feed), false).await;
    let admin = s.cookie("pat", "admin").await;
    let viewer = s.cookie("view1", "viewer").await;
    for uri in ["docs", "docs/cables.csv", "racks", "alerts", "snapshots", "checks"] {
        let uri = format!("/api/admin/network/{uri}");
        assert_eq!(s.send(Method::GET, &uri, "", None).await.0, StatusCode::UNAUTHORIZED, "{uri}");
    }
    for uri in ["racks", "racks/1/gear", "alerts", "snapshots", "snapshots/ignore", "checks"] {
        let uri = format!("/api/admin/network/{uri}");
        assert_eq!(s.post(&uri, &viewer, json!({})).await.0, StatusCode::FORBIDDEN, "{uri}");
    }

    // A rack, a switch added by hand, and nothing on top of it.
    let (status, made) = s.post("/api/admin/network/racks", &admin, json!({"name": "FOH", "place": "Booth", "height": 12})).await;
    assert_eq!(status, StatusCode::OK, "{made}");
    let rack = made["racks"][0]["id"].as_i64().unwrap();
    let put = format!("/api/admin/network/racks/{rack}/gear");
    let library = made["library"][0]["kind"].as_str().unwrap().to_owned();
    let (status, filled) = s.post(&put, &admin, json!({"kind": library, "unit": 3})).await;
    assert_eq!(status, StatusCode::OK, "{filled}");
    let by_hand = filled["gear"].as_array().unwrap().iter().find(|g| g["manual"] == true).unwrap().clone();
    assert_eq!((by_hand["unit"].as_i64(), by_hand["rack"].as_i64()), (Some(3), Some(rack)));
    let (status, _) = s.post(&put, &admin, json!({"kind": library, "unit": 3})).await;
    assert_eq!(status, StatusCode::CONFLICT, "that space is taken");
    assert_eq!(s.get("/api/admin/network/racks", &admin).await["gear"].as_array().unwrap().len(), filled["gear"].as_array().unwrap().len(), "nothing is left behind");

    // The printed lists name the cables the map reports.
    s.get("/api/admin/network/map?refresh=1", &admin).await;
    let docs = s.get("/api/admin/network/docs", &viewer).await;
    assert!(docs["cables"].as_array().is_some_and(|c| !c.is_empty()), "{docs}");

    // A snapshot, then a device goes: the comparison says so.
    let (status, saved) = s.post("/api/admin/network/snapshots", &admin, json!({"name": "Sunday"})).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let id = saved["snapshots"][0]["id"].as_i64().unwrap();
    feed.lock().unwrap()["devices"].as_array_mut().unwrap().pop();
    s.get("/api/admin/network/map?refresh=1", &admin).await;
    let differs = s.get(&format!("/api/admin/network/snapshots/{id}/compare"), &viewer).await;
    assert_eq!(differs["missing"][0]["name"], "camera", "{differs}");

    // What a module is set to is part of the snapshot, and a secret never is.
    s.host.save_settings("fakegear", &json!({"mode": "a", "token": "s3cret-token"})).unwrap();
    let (_, kept) = s.post("/api/admin/network/snapshots", &admin, json!({"name": "Configured"})).await;
    let kept_id = kept["snapshots"][0]["id"].as_i64().unwrap();
    s.host.save_settings("fakegear", &json!({"mode": "b", "token": "other-token"})).unwrap();
    let changed = s.get(&format!("/api/admin/network/snapshots/{kept_id}/compare"), &viewer).await;
    let named: Vec<&str> = changed["settings"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    assert_eq!(named, ["modules.fakegear.settings.mode"], "{changed}");
    assert!(!changed.to_string().contains("token"), "{changed}");

    // Alerts save and the check page answers with nothing chosen.
    let (status, alerts) = s.post("/api/admin/network/alerts", &admin, json!({"kinds": ["offline"], "after_s": 1})).await;
    assert_eq!((status, alerts["settings"]["after_s"].as_i64()), (StatusCode::OK, Some(10)), "{alerts}");
    relay_server::netops_routes::watch(&s.sync).await;
    s.get("/api/admin/network/checks", &viewer).await;
    let done = s.audited().await;
    assert!(["network.rack", "network.rack_gear", "network.snapshot", "network.alerts"].iter().all(|a| done.iter().any(|d| d == a)), "{done:?}");
}

#[tokio::test]
async fn a_snapshot_is_rolled_back_to_without_touching_secrets() {
    let feed = json!({"channels": [{"within": "hub:", "items": [
        {"key": "hub:vin0", "kind": "video", "direction": "source", "gear_name": "Camera 1"},
        {"key": "hub:vin1", "kind": "video", "direction": "source", "gear_name": "Camera 2"},
        {"key": "hub:vout0", "kind": "video", "direction": "destination", "gear_name": "Wall"},
    ]}]});
    let s = site_with("rollback", Arc::new(Mutex::new(feed)), true).await;
    s.sync.sync_gear().await;
    let admin = s.cookie("pat", "admin").await;
    let operator = s.cookie("op1", "operator").await;
    let channels = relay_audio::Channels::new(s.auth.pool().clone());
    let routing = relay_audio::routing::Routing::new(Arc::clone(&channels), s.auth.pool().clone());
    let all = channels.listing("").await.unwrap();
    let of = |name: &str| json!(all.iter().find(|c| c.shown == name).unwrap().reference());
    let (one, two, wall) = (of("Camera 1"), of("Camera 2"), of("Wall"));
    let takes = || async { routing.listing("", None).await.unwrap().iter().flat_map(|v| v["wanted"].as_array().cloned().unwrap()).map(|w| w["ref"].clone()).collect::<Vec<_>>() };

    routing.replace(&wall, &[(one.clone(), Value::Null)], false).await.unwrap();
    s.host.save_settings("fakegear", &json!({"mode": "a", "token": "first-token"})).unwrap();
    let (status, saved) = s.post("/api/admin/network/snapshots", &admin, json!({"name": "Sunday"})).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let back = format!("/api/admin/network/snapshots/{}/rollback", saved["snapshots"][0]["id"]);

    routing.replace(&wall, &[(two, Value::Null)], false).await.unwrap();
    s.host.save_settings("fakegear", &json!({"mode": "b", "token": "second-token"})).unwrap();
    assert_eq!(s.post(&back, "", json!({})).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(s.post(&back, &operator, json!({})).await.0, StatusCode::FORBIDDEN);
    let (status, done) = s.post(&back, &admin, json!({})).await;
    assert_eq!(status, StatusCode::OK, "{done}");
    assert_eq!(takes().await, [one], "{done}");
    assert_eq!(s.host.settings("fakegear").unwrap(), json!({"mode": "a", "token": "second-token"}), "{done}");

    // What was there is kept, and a snapshot saved before rollback existed is refused rather than guessed at.
    let list = s.get("/api/admin/network/snapshots", &admin).await;
    assert_eq!(list["snapshots"][0]["name"], "Before rolling back to Sunday", "{list}");
    sqlx::query("update network_snapshots set body = '{}'").execute(s.auth.pool()).await.unwrap();
    assert_eq!(s.post(&back, &admin, json!({})).await.0, StatusCode::CONFLICT);

    // The pre-service check shows what is offered as ready, to the crew without preset lists or health detail.
    relay_server::netops_routes::offer(&s.sync);
    s.host.provide("fakegear", "ready.fakegear", Arc::new(relay_core::caps::Readiness {
        label: "Wireless mics",
        check: Box::new(|| vec![json!({"name": "Pastor", "ok": false, "detail": "Battery 8%"})]),
    }));
    let checks = s.get("/api/admin/network/checks", &admin).await;
    assert_eq!(checks["ready"][0]["rows"][0]["detail"], "Battery 8%", "{checks}");
    let crew = (s.host.using::<relay_core::caps::PreService>(relay_core::caps::PRE_SERVICE).unwrap().0)().await;
    assert_eq!(crew["ready"], checks["ready"], "{crew}");
}

#[tokio::test]
async fn people_who_open_the_crew_page_together_share_one_check() {
    let s = site_with("shared-check", Arc::new(Mutex::new(devices())), true).await;
    relay_server::netops_routes::offer(&s.sync);
    let runs = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&runs);
    s.host.provide("fakegear", "ready.fakegear", Arc::new(relay_core::caps::Readiness {
        label: "Wireless mics",
        check: Box::new(move || vec![json!({"name": "Pastor", "ok": true, "detail": format!("read {}", counted.fetch_add(1, Ordering::SeqCst))})]),
    }));
    let check = s.host.using::<relay_core::caps::PreService>(relay_core::caps::PRE_SERVICE).unwrap();
    let said = futures_util::future::join_all((0..8).map(|_| (check.0)())).await;
    assert!(said.iter().all(|v| v["ready"][0]["rows"][0]["name"] == "Pastor"), "{said:?}");
    // The first is under way when the others ask, so they share the one after it.
    let shared = runs.load(Ordering::SeqCst);
    assert!(shared <= 2, "eight people cost {shared} checks");
    (check.0)().await;
    assert_eq!(runs.load(Ordering::SeqCst), shared + 1, "who asks later gets a new check");
}

// ------------------------------------------------------------------------------------------ the search and the page (#1218)
/// Wait up to five seconds for `what`.
async fn within<F: std::future::Future>(what: &str, f: F) -> F::Output {
    tokio::time::timeout(Duration::from_secs(5), f).await.unwrap_or_else(|_| panic!("{what} took over five seconds"))
}

#[tokio::test]
async fn the_page_never_waits_for_a_search_once_there_is_a_map() {
    // The search ends when the test lets it: the real one takes at least two seconds. Each one finds a device named by its number.
    let (gate, begun) = (Arc::new(tokio::sync::Semaphore::new(0)), Arc::new(tokio::sync::watch::Sender::new(0_usize)));
    let (held, count) = (Arc::clone(&gate), Arc::clone(&begun));
    let scan: Scan = Arc::new(move |_| {
        let held = Arc::clone(&held);
        count.send_modify(|n| *n += 1);
        let n = *count.borrow();
        Box::pin(async move {
            held.acquire().await.unwrap().forget();
            let service = "_ndi._tcp.local".to_owned();
            vec![Found { instance: format!("SEARCH {n}.{service}"), service, host: format!("search{n}.local"), port: None, ips: vec![format!("10.9.0.{}", 100 + n)] }]
        })
    });
    let searches = || *begun.borrow();
    let feed = Arc::new(Mutex::new(devices()));
    // Everything is old at once, so each request asks for a new map and a new search.
    let s = site_searching("search", Arc::clone(&feed), false, Some(scan), Ages { map: Duration::ZERO, scan: Duration::ZERO }).await;
    let admin = s.cookie("pat", "admin").await;
    let page = || s.get("/api/admin/network/map", &admin);
    let has = |map: &Value, name: &str| map["devices"].as_array().unwrap().iter().any(|d| d["name"] == name);

    // The very first has nothing to show yet, so it waits for the search and is complete.
    let mut first = Box::pin(page());
    tokio::select! {
        early = &mut first => panic!("answered before the search ended: {early}"),
        n = within("the first search", async { begun.subscribe().wait_for(|n| *n == 1).await.map(|n| *n).unwrap() }) => assert_eq!(n, 1),
    }
    gate.add_permits(1);
    let map = within("the first map", first).await;
    assert!(has(&map, "SEARCH 1") && has(&map, "camera"), "{map}");

    // From here the search hangs. The page is answered, by many at once, and only one search runs.
    let maps = within("the page", futures_util::future::join_all((0..6).map(|_| page()))).await;
    assert!(maps.iter().all(|m| has(m, "SEARCH 1")), "what the last search found stays");
    within("the second search", async { begun.subscribe().wait_for(|n| *n == 2).await.unwrap(); }).await;

    // What an operator typed shows in the next answer.
    let id = named(&map["devices"], "name", "camera")["id"].as_str().unwrap().to_owned();
    let (status, _) = s.post("/api/admin/network/map/labels", &admin, json!({"names": {&id: "Balcony cam"}})).await;
    assert_eq!(status, StatusCode::OK);
    let map = within("the page", page()).await;
    assert_eq!(named(&map["devices"], "id", &id)["name"], "Balcony cam");
    assert_eq!(searches(), 2, "one search at a time");

    // The search ends: what it found joins the map with nobody waiting for it.
    gate.add_permits(1);
    within("what the second search found", async { while !has(&page().await, "SEARCH 2") {} }).await;

    // Asking for a refresh does wait, for a search that began after it was asked for.
    gate.add_permits(100);
    let before = searches();
    let map = within("a refresh", s.get("/api/admin/network/map?refresh=1", &admin)).await;
    assert!(searches() > before && !has(&map, "SEARCH 2"), "{map}");
}

#[tokio::test]
async fn a_module_change_reaches_the_page_while_a_search_runs() {
    let begun = Arc::new(tokio::sync::watch::Sender::new(0_usize));
    let count = Arc::clone(&begun);
    // The first search ends at once and the next never does.
    let scan: Scan = Arc::new(move |_| {
        let first = *count.borrow() == 0;
        count.send_modify(|n| *n += 1);
        Box::pin(async move { if first { Vec::new() } else { std::future::pending().await } })
    });
    let feed = Arc::new(Mutex::new(devices()));
    let s = site_searching("search-module", Arc::clone(&feed), false, Some(scan), Ages { map: Duration::ZERO, scan: Duration::from_secs(60) }).await;
    let admin = s.cookie("pat", "admin").await;
    named(&s.get("/api/admin/network/map", &admin).await["devices"], "name", "camera");
    let search = tokio::spawn({
        let router = s.router.clone();
        let mut req = Request::get("/api/admin/network/map?refresh=1").header("cookie", &admin).body(Body::empty()).unwrap();
        req.extensions_mut().insert(Peer { peer: "192.168.1.50:5000".parse::<SocketAddr>().unwrap(), local_port: 8443, secure: true });
        async move { router.oneshot(req).await }
    });
    within("the refresh's search", async { begun.subscribe().wait_for(|n| *n == 2).await.unwrap(); }).await;
    feed.lock().unwrap()["devices"].as_array_mut().unwrap().pop();
    within("the camera to leave the map", async {
        while s.get("/api/admin/network/map", &admin).await["devices"].as_array().unwrap().iter().any(|d| d["name"] == "camera") {}
    })
    .await;
    search.abort();
}

// ------------------------------------------------------------------------------------------------- many writers (#1212)
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn many_phones_sign_in_while_channels_and_gear_are_recorded() {
    let s = site("signins").await;
    let mut people = Vec::new();
    for n in 0..6 {
        let username = format!("crew{n}");
        people.push(s.auth.create_user(NewUser { username: &username, name: &username, role: "member", password: password(), temporary: false }, None).await.unwrap());
    }
    let busy = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let gear = relay_show::gear::Registry::new(s.auth.pool().clone());
    let channels = relay_audio::Channels::new(s.auth.pool().clone());
    let recorder = tokio::spawn({
        let busy = Arc::clone(&busy);
        async move {
            let mut rounds = 0_usize;
            while busy.load(Ordering::SeqCst) || rounds < 5 {
                // Another name each round, so each one writes.
                let items: Vec<Value> = (0..20).map(|n| json!({"key": format!("in{n}"), "kind": "audio", "direction": "source", "gear_name": format!("Input {n} {rounds}"), "number": n})).collect();
                channels.sync("fakegear", &items, None, "").await.map_err(|e| format!("channels: {e:?}"))?;
                let id = gear.adopt(&["fake:desk".to_owned()], &format!("Desk {rounds}"), "mixer", "", true).await.map_err(|e| format!("gear: {e:?}"))?.id;
                let ports: Vec<relay_show::gear::Reported> = (0..20).map(|n| relay_show::gear::Reported { key: format!("p{n}"), kind: "eth".into(), direction: "both".into(), gear_name: format!("Port {n} {rounds}"), ..Default::default() }).collect();
                gear.ports_sync(id, &ports).await.map_err(|e| format!("ports: {e:?}"))?;
                rounds += 1;
            }
            Ok::<_, String>(rounds)
        }
    });
    let phones: Vec<_> = people
        .iter()
        .flat_map(|u| (0..10).map(move |n| (u.clone(), format!("RelayCrew phone {n}"))))
        .map(|(user, agent)| {
            let auth = s.auth.clone();
            tokio::spawn(async move {
                auth.start_session(&user, "password", None, &agent).await.map_err(|e| format!("session: {e:?}"))?;
                auth.trust_device("Phone", &user, &agent).await.map_err(|e| format!("phone: {e:?}"))?;
                Ok::<_, String>(())
            })
        })
        .collect();
    let mut refused = Vec::new();
    for phone in phones {
        refused.extend(phone.await.unwrap().err());
    }
    busy.store(false, Ordering::SeqCst);
    let recorded = recorder.await.unwrap();
    assert!(refused.is_empty(), "{} of 60 phones were refused: {:?}", refused.len(), refused.first());
    assert!(recorded.is_ok(), "{recorded:?}");
    assert_eq!(s.auth.list_phones(None).await.unwrap().len(), 60);
}
