#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! Signal map (`tests/test_signalmap.py` ported): a pasted patch list read as typed, the join with Dante's live routing, the switch port a device is plugged into,
//! a desk's show-file patch as patch text, and the routes with Dante off then on, who may use them and the audit trail. The database is a real SQLite one,
//! and Dante, UniFi and the sound desk module are offered as the real modules offer them (`Host::provide`).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::http::request::Parts;
use axum::http::{Method, Request, StatusCode};
use axum::response::Response;
use http_body_util::BodyExt;
use relay_core::access::{Caller, Peer};
use relay_core::caps::{DeviceList, GearFeed, InterfacesCap, LocalPort, PatchList, DANTE_ROUTING, GEAR_UNIFI, INTERFACES};
use relay_core::future::BoxFuture;
use relay_core::{Authorizer, Host, Module, SettingsStore, Shutdown};
use relay_module_signalmap::patch;
use relay_module_signalmap::{migrate, SignalMap};
use serde_json::{json, Value};
use sqlx::sqlite::SqlitePoolOptions;
use tower::ServiceExt;

const A: &str = "/api/admin/signalmap";

fn names(rows: &[Value], keys: &[&str]) -> Vec<Vec<String>> {
    rows.iter().map(|r| keys.iter().map(|k| r[k].as_str().unwrap().to_owned()).collect()).collect()
}

fn row(cells: &[&str]) -> Vec<String> {
    cells.iter().map(|c| (*c).to_owned()).collect()
}

// ------------------------------------------------------------------ the patch list
#[test]
fn a_patch_list_is_read_as_typed() {
    let (rows, problems) = patch::parse("CH,Name,Port,Socket,Upstream\n1,Kick,A1,S1,DT168\n\n2, Snare Top ,A2\n,,\n");
    assert_eq!(names(&rows, &["ch", "name", "port", "socket"]), [row(&["1", "Kick", "A1", "S1"]), row(&["2", "Snare Top", "A2", ""])], "header, blank line and short row");
    assert_eq!(problems.len(), 1, "a line without a name is reported");
    assert_eq!(problems[0], "Line 3 has no name: ,,", "with its place after the header and blank lines are dropped");
    let (rows, _) = patch::parse("3\tChoir Mic Left\tB3\n4|Click/Guide|B4");
    assert_eq!(names(&rows, &["ch", "name", "port"]), [row(&["3", "Choir Mic Left", "B3"]), row(&["4", "Click/Guide", "B4"])], "tabs and bars, no header: CH, NAME, PORT");
    let (rows, _) = patch::parse("Name,CH\nKick,9");
    assert_eq!(names(&rows, &["ch", "name"]), [row(&["9", "Kick"])], "a header sets the column order");
    assert_eq!(patch::parse("  \n"), (vec![], vec![]), "nothing to read");
    let (rows, _) = patch::parse("1,Kick\r\n2,Snare\r3,Tom");
    assert_eq!(rows.len(), 3, "any line ending ends a line");
    let (rows, _) = patch::parse(&format!("1,{}", "x".repeat(200)));
    assert_eq!(rows[0]["name"].as_str().unwrap().chars().count(), patch::MAX_CELL, "a cell is cut");
    let long: String = (0..600).map(|i| format!("{i},Ch {i}\n")).collect();
    let (rows, problems) = patch::parse(&long);
    assert_eq!((rows.len(), problems), (patch::MAX_ROWS, vec![format!("Only the first {} rows are kept.", patch::MAX_ROWS)]), "only so many rows are kept");
    let (rows, problems) = patch::parse("Name\nKick");
    assert_eq!((names(&rows, &["name"]), problems), ([row(&["Kick"])].to_vec(), vec![]), "a header of one column");
    let (rows, _) = patch::parse("CH,Notes\n1,Kick");
    assert_eq!(names(&rows, &["ch", "name"]), [row(&["CH", "Notes"]), row(&["1", "Kick"])], "no `name` column, so no header: the first line is a row");
}

fn devices() -> Vec<Value> {
    vec![
        json!({"name": "StageBox-1", "reachable": true, "transmit": ["Kick", "Snare Top", "Spare"], "subscriptions": []}),
        json!({"name": "Bridge", "reachable": false, "transmit": ["Mains L"], "subscriptions": []}),
        json!({"name": "Desk", "reachable": true, "transmit": [], "subscriptions": [
            {"channel": 1, "status": "ok", "source": "kick@stagebox-1"},
            {"channel": 2, "status": "unresolved", "source": "Snare Top@StageBox-1"},
            {"channel": 3, "status": "none", "source": ""}]}),
    ]
}

fn patch_rows() -> Vec<Value> {
    ["Kick", "Snare Top", "Mains L", "Nobody", "Spare"].iter().enumerate().map(|(i, n)| json!({"ch": (i + 1).to_string(), "name": n, "port": "", "socket": "", "upstream": ""})).collect()
}

fn join(rows: &[Value], devs: Option<&[Value]>) -> Value {
    patch::join(rows, devs, &BTreeMap::new(), &BTreeSet::new())
}

#[test]
fn the_join_says_what_live_routing_does_with_each_line() {
    let rows = patch_rows();
    let devs = devices();
    let j = join(&rows, Some(&devs));
    let states: Vec<&str> = j["rows"].as_array().unwrap().iter().map(|r| r["live"]["state"].as_str().unwrap()).collect();
    assert_eq!(states, ["ok", "broken", "offline", "missing", "unsubscribed"]);
    assert_eq!(j["rows"][0]["live"]["receivers"], json!([{"device": "Desk", "channel": 1, "status": "ok", "relay": false}]), "Kick is received by the desk's channel 1");
    assert_eq!(join(&[json!({"ch": "", "name": "kick@stagebox-1", "port": "", "socket": "", "upstream": ""})], Some(&devs))["rows"][0]["live"]["state"], "ok", "a channel can be named with its device");
    assert_eq!(j["unpatched"], json!([]), "Dante channels the patch does not name");
    assert_eq!(join(&rows[..1], Some(&devs))["unpatched"], json!(["Mains L@Bridge", "Snare Top@StageBox-1", "Spare@StageBox-1"]), "an unnamed one is listed");
    assert_eq!(j["counts"], json!({"ok": 1, "broken": 1, "offline": 1, "missing": 1, "unsubscribed": 1}), "the counts, in the order the rows came");
    let off = join(&rows, None);
    assert!(off["rows"].as_array().unwrap().iter().all(|r| r["live"]["state"] == "unknown"), "with Dante off every line is unknown");
    assert_eq!((&off["counts"], &off["unpatched"]), (&json!({"unknown": 5}), &json!([])));
    assert_eq!(join(&[], None)["counts"], json!({"unknown": 0}), "an empty list counted as Python did");
    let twin = vec![json!({"name": "A", "reachable": true, "transmit": ["Kick"], "subscriptions": []}), json!({"name": "B", "reachable": true, "transmit": ["Kick"], "subscriptions": []})];
    let live = &join(&rows[..1], Some(&twin))["rows"][0]["live"];
    assert_eq!((live["source"].clone(), live["why"].as_str().unwrap().to_owned()), (json!("Kick@A"), "No receive channel listens to it. Another channel has the same name.".to_owned()), "the first of two channels with a name, and a word about the other");
}

fn unifi() -> Vec<Value> {
    vec![
        json!({"mac": "sw", "ip": "10.0.0.2", "name": "Core switch", "kind": "switch", "ports": [{"port": 7, "name": "Stage box 1 Top"}]}),
        json!({"mac": "c1", "ip": "10.0.0.11", "name": "box", "uplink_mac": "sw", "uplink_port": 7, "port_name": "", "speed": 1000}),
        json!({"mac": "c2", "ip": "10.0.0.99", "name": "stranger", "uplink_mac": "sw", "uplink_port": 9}),
    ]
}

#[test]
fn the_switch_port_a_dante_device_is_plugged_into() {
    let d = devices();
    let devs: Vec<Value> = vec![
        json!({"name": d[0]["name"], "reachable": true, "transmit": d[0]["transmit"], "subscriptions": [], "ips": ["10.0.0.11"]}),
        json!({"name": d[1]["name"], "reachable": false, "transmit": d[1]["transmit"], "subscriptions": [], "ips": ["10.0.0.50"]}),
        json!({"name": d[2]["name"], "reachable": true, "transmit": [], "subscriptions": d[2]["subscriptions"], "ips": ["10.0.0.60"]}),
    ];
    let net = patch::switch_ports(&devs, Some(&unifi()));
    assert_eq!(serde_json::to_value(&net).unwrap(), json!({"StageBox-1": {"switch": "Core switch", "port": 7, "label": "Stage box 1 Top", "speed": 1000}}), "found by IP, named from the port table");
    assert!(patch::switch_ports(&devs, None).is_empty(), "without UniFi there is no path");
    let j = patch::join(&patch_rows(), Some(&devs), &net, &BTreeSet::from(["10.0.0.60".to_owned()]));
    assert_eq!(j["rows"][0]["live"]["via"]["port"], 7, "the row carries its switch port");
    assert_eq!(j["rows"][2]["live"]["via"], Value::Null, "a device UniFi does not see has none");
    assert_eq!(j["rows"][0]["live"]["receivers"][0]["relay"], true, "the receiver on this computer is marked");
    assert_eq!(j["rows"][1]["live"]["receivers"][0]["status"], "unresolved", "a broken subscription stays on its own receiver");
    let mut named = unifi();
    named[1]["port_name"] = json!("Patch bay 3");
    assert_eq!(patch::switch_ports(&devs, Some(&named))["StageBox-1"]["label"], "Patch bay 3", "a name UniFi gives the client wins");
}

fn desk() -> Value {
    json!({"desk": "d1", "name": "Avantis", "model": "avantis", "file": "show.tar.gz", "inputs": [
        {"channel": 1, "name": "Kick", "named": true, "source": {"kind": "io_port", "port": 1, "socket": 3, "label": "I/O Port 1 socket 3"}},
        {"channel": 2, "name": "2", "named": false, "source": {"kind": "local", "port": null, "socket": 2, "label": "Local XLR 2"}},
        {"channel": 3, "name": "Snare Top", "named": true, "source": {"kind": "local", "port": null, "socket": 3, "label": "Local XLR 3"}}]})
}

#[test]
fn a_show_file_patch_becomes_patch_text() {
    let text = patch::from_desk(&desk());
    assert_eq!(text, "CH\tName\tPort\tSocket\tUpstream\n1\tKick\tio port 1\t3\tI/O Port 1 socket 3\n3\tSnare Top\tlocal\t3\tLocal XLR 3\n");
    let (rows, problems) = patch::parse(&text);
    assert_eq!(names(&rows, &["ch", "name", "port", "socket", "upstream"]), [row(&["1", "Kick", "io port 1", "3", "I/O Port 1 socket 3"]), row(&["3", "Snare Top", "local", "3", "Local XLR 3"])], "named channels only, columns kept");
    assert!(problems.is_empty(), "nothing to report");
}

#[test]
fn the_signal_paths_hops_run_from_the_patch_to_relays_input() {
    let mut devs = devices();
    devs[0]["key"] = json!("box");
    devs[2]["key"] = json!("desk");
    devs[2]["ips"] = json!(["10.0.0.60"]);
    let local = BTreeSet::from(["10.0.0.60".to_owned()]);
    let rows = patch::join(&patch_rows(), Some(&devs), &BTreeMap::new(), &local)["rows"].as_array().unwrap().clone();
    let hops = patch::hops(&rows, &devs, &local);
    let from = |name: &str| hops.iter().filter(|h| h["from"]["name"] == name).collect::<Vec<_>>();

    // Kick: the patch row, its Dante channel, the receiver on this computer, Relay's input.
    let patched = from("Kick").into_iter().find(|h| h["by"] == "patch list").unwrap();
    assert_eq!((&patched["to"]["end"], &patched["state"]), (&json!(["dante", "box:tx:Kick"]), &json!("ok")));
    let received = from("Kick").into_iter().find(|h| h["by"] == "reported by Dante").unwrap();
    assert_eq!((&received["from"]["end"], &received["to"]["device"], &received["state"]), (&json!(["dante", "box:tx:Kick"]), &json!("Desk"), &json!("ok")));
    assert!(hops.iter().any(|h| h["from"]["id"] == received["to"]["id"] && h["to"]["name"] == "Relay's input"), "{hops:?}");

    // The broken subscription is marked on its own hop, not on the patch row's.
    let broken: Vec<&Value> = hops.iter().filter(|h| h["state"] == "differs" && h["by"] == "reported by Dante").collect();
    assert_eq!((broken.len(), &broken[0]["from"]["name"]), (1, &json!("Snare Top")));
    assert_eq!(from("Nobody")[0]["to"]["name"], "Not on Dante");
    assert_eq!(from("Spare")[0]["state"], "differs", "nobody receives it");

    // With Dante off the patch list alone still traces, as unknown.
    let rows = join(&patch_rows(), None)["rows"].as_array().unwrap().clone();
    let off = patch::hops(&rows, &[], &BTreeSet::new());
    assert_eq!(off.len(), 5);
    assert!(off.iter().all(|h| h["state"] == "unknown" && h["to"]["device"] == "Desk"));
}

// ------------------------------------------------------------------ the routes
struct Store(Mutex<HashMap<String, Value>>);

impl SettingsStore for Store {
    fn read(&self, key: &str) -> Option<Value> {
        self.0.lock().unwrap().get(key).cloned()
    }
    fn save(&self, key: &str, changes: &Value) -> Result<(), relay_core::AppError> {
        let mut m = self.0.lock().unwrap();
        let mut cur = m.get(key).cloned().unwrap_or_else(|| json!({}));
        for (k, v) in changes.as_object().into_iter().flatten() {
            cur[k] = v.clone();
        }
        m.insert(key.to_owned(), cur);
        Ok(())
    }
    fn replace(&self, key: &str, value: &Value) -> Result<(), relay_core::AppError> {
        self.0.lock().unwrap().insert(key.to_owned(), value.clone());
        Ok(())
    }
    fn add_secret(&self, _key: &str, _field: &str) {}
}

/// Who is calling, what they may do, and what the audit log was told.
#[derive(Default)]
struct Board {
    refuse: Mutex<Vec<&'static str>>,
    notes: Mutex<Vec<(String, String)>>,
}

impl Authorizer for Board {
    fn require<'a>(&'a self, _r: &'a Parts, permission: &'static str) -> BoxFuture<'a, Result<(), Response>> {
        Box::pin(async move {
            if self.refuse.lock().unwrap().contains(&permission) {
                let mut r = Response::new(Body::empty());
                *r.status_mut() = StatusCode::FORBIDDEN;
                return Err(r);
            }
            Ok(())
        })
    }
    fn note<'a>(&'a self, _r: &'a Parts, action: &'a str, summary: &'a str, _t: &'a str, _d: Option<Value>) -> BoxFuture<'a, ()> {
        Box::pin(async move { self.notes.lock().unwrap().push((action.to_owned(), summary.to_owned())) })
    }
    fn caller<'a>(&'a self, _r: &'a Parts) -> BoxFuture<'a, Option<Caller>> {
        Box::pin(async { Some(Caller { id: 1, username: "admin1".into(), name: "Ada".into(), ..Caller::default() }) })
    }
}

struct Rig {
    module: Arc<SignalMap>,
    host: Host,
    board: Arc<Board>,
}

async fn rig() -> Rig {
    // One connection, so every query sees the same in-memory database.
    let pool = SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.expect("database");
    let host = Host::new(Shutdown::new()).with_store(Arc::new(Store(Mutex::new(HashMap::new()))));
    let board = Arc::new(Board::default());
    host.set_authorizer(std::sync::Arc::clone(&board) as _);
    let module = Arc::new(SignalMap::new());
    Module::attach(&*module, &host);
    migrate(&pool).await.expect("migrate");
    module.use_database(Some(pool));
    Rig { module, host, board }
}

impl Rig {
    fn role(&self, role: &str) {
        let mut refuse = self.board.refuse.lock().unwrap();
        refuse.clear();
        if role == "viewer" {
            refuse.push("signalmap.manage");
        }
    }

    async fn send(&self, method: Method, uri: &str, body: Option<Body>) -> (StatusCode, Value) {
        let mut req = Request::builder().method(method).uri(uri).header("content-type", "application/json").header("host", "relay.local:8443").body(body.unwrap_or_else(Body::empty)).unwrap();
        req.extensions_mut().insert(Peer([10, 0, 0, 9].into()));
        let res = Module::routes(&*self.module).oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    async fn get(&self) -> (StatusCode, Value) {
        self.send(Method::GET, A, None).await
    }

    async fn put(&self, body: Value) -> (StatusCode, Value) {
        self.send(Method::PUT, &format!("{A}/patch"), Some(Body::from(body.to_string()))).await
    }

    async fn post(&self, path: &str, body: Value) -> (StatusCode, Value) {
        self.send(Method::POST, &format!("{A}/{path}"), Some(Body::from(body.to_string()))).await
    }

    async fn delete(&self) -> (StatusCode, Value) {
        self.send(Method::DELETE, &format!("{A}/patch"), None).await
    }

    fn offer_dante(&self, devs: Vec<Value>) {
        self.host.provide("dante", DANTE_ROUTING, Arc::new(DeviceList(Box::new(move || devs.clone()))));
    }
}

fn states(v: &Value) -> Vec<String> {
    v["rows"].as_array().unwrap().iter().map(|r| r["live"]["state"].as_str().unwrap().to_owned()).collect()
}

#[tokio::test]
async fn the_routes_with_dante_off_then_on() {
    let r = rig().await;
    let (s, v) = r.get().await;
    assert_eq!((s, &v["saved"]), (StatusCode::OK, &Value::Null), "empty to begin with");
    r.role("viewer");
    assert_eq!(r.put(json!({"text": "1,Kick"})).await.0, StatusCode::FORBIDDEN, "a viewer cannot save (403)");
    r.role("admin");
    let (s, v) = r.put(json!({"text": ",,\n"})).await;
    assert_eq!((s, v["detail"].as_str().unwrap().starts_with("Relay found no rows with a name. Line 1 has no name")), (StatusCode::BAD_REQUEST, true), "a list with no names is refused");
    assert_eq!(r.put(json!({"text": 5})).await, (StatusCode::BAD_REQUEST, json!({"detail": "Send the patch list as text."})), "so is anything but text");
    assert_eq!(r.send(Method::PUT, &format!("{A}/patch"), Some(Body::from("not json"))).await.0, StatusCode::BAD_REQUEST, "and a body that is not JSON");
    let (s, v) = r.put(json!({"text": "1,Kick,A1\n2,Snare Top,A2\n3,Mains L"})).await;
    assert_eq!((s, &v["dante"], states(&v)), (StatusCode::OK, &json!(false), vec!["unknown".to_owned(); 3]), "saved, shown without Dante");
    assert_eq!((v["saved"]["by"].clone(), v["unifi"].clone()), (json!("Ada"), json!(false)), "with who saved it");
    assert!(v["saved"]["at"].as_str().unwrap().ends_with('Z'), "and when");
    r.role("viewer");
    assert_eq!(r.get().await.1["saved"]["text"].as_str().unwrap().lines().next(), Some("1,Kick,A1"), "a viewer reads it");
    r.offer_dante(devices());
    let (_, v) = r.get().await;
    assert_eq!((&v["dante"], states(&v)), (&json!(true), vec!["ok".to_owned(), "broken".into(), "offline".into()]), "with Dante on the rows are joined");
    assert_eq!(r.delete().await.0, StatusCode::FORBIDDEN, "a viewer cannot remove it (403)");
    r.role("admin");
    assert_eq!(r.delete().await.1["saved"], Value::Null, "an admin removes it");
    r.host.withdraw_all("dante");
    r.put(json!({"text": "1,Kick"})).await;
    assert_eq!(states(&r.get().await.1), ["unknown"], "Dante withdrawn (it was switched off): unknown again");
    let notes: Vec<String> = r.board.notes.lock().unwrap().iter().map(|n| n.0.clone()).collect();
    assert_eq!(notes, ["signalmap.save", "signalmap.clear", "signalmap.save"], "each change is in the audit trail, a refusal is not");
}

#[tokio::test]
async fn a_second_save_replaces_the_first_and_an_empty_dante_is_not_scanned() {
    let r = rig().await;
    r.put(json!({"text": "1,Kick"})).await;
    let (_, v) = r.put(json!({"text": "7,Snare"})).await;
    assert_eq!(names(v["rows"].as_array().unwrap(), &["ch", "name"]), [row(&["7", "Snare"])], "one list, the newest");
    r.offer_dante(vec![]);
    let (_, v) = r.get().await;
    assert_eq!((&v["dante"], states(&v)), (&json!(true), vec!["unknown".to_owned()]), "Dante is on but has found nothing: the rows are unknown, not missing");
}

#[tokio::test]
async fn without_a_database_the_page_says_so() {
    let r = rig().await;
    r.module.use_database(None);
    let (s, v) = r.get().await;
    assert_eq!((s, v), (StatusCode::SERVICE_UNAVAILABLE, json!({"detail": "The database is not available yet."})));
    assert_eq!(r.put(json!({"text": "1,Kick"})).await.0, StatusCode::SERVICE_UNAVAILABLE, "and a save is not lost quietly");
}

#[tokio::test]
async fn importing_a_desks_patch() {
    let r = rig().await;
    assert_eq!(r.post("import", json!({"desk": "d1"})).await.0, StatusCode::NOT_FOUND, "without the sound desk module there is nothing to import (404)");
    let d = desk();
    r.host.provide("audio_mixers", "patch.audio_mixers", Arc::new(PatchList(Box::new(move || vec![d.clone()]))));
    let (_, v) = r.get().await;
    assert_eq!(v["desks"], json!([{"id": "d1", "name": "Avantis", "model": "avantis", "file": "show.tar.gz", "channels": 2}]), "the desk is offered");
    r.role("viewer");
    assert_eq!(r.post("import", json!({"desk": "d1"})).await.0, StatusCode::FORBIDDEN, "a viewer cannot import (403)");
    r.role("admin");
    assert_eq!(r.post("import", json!({"desk": "nope"})).await.0, StatusCode::NOT_FOUND, "a desk that is not there");
    let (s, v) = r.post("import", json!({"desk": "d1"})).await;
    assert_eq!((s, names(v["rows"].as_array().unwrap(), &["name"])), (StatusCode::OK, vec![row(&["Kick"]), row(&["Snare Top"])]), "the list is the desk's");
    assert!(r.board.notes.lock().unwrap().iter().any(|n| n == &("signalmap.save".to_owned(), "Imported Avantis's patch of 2 rows".to_owned())), "and it is in the audit trail");
    let empty = json!({"desk": "e", "name": "Empty", "model": "x", "inputs": [{"channel": 1, "name": "1", "named": false, "source": {}}]});
    r.host.provide("audio_mixers", "patch.audio_mixers", Arc::new(PatchList(Box::new(move || vec![empty.clone()]))));
    assert_eq!(r.post("import", json!({"desk": "e"})).await, (StatusCode::BAD_REQUEST, json!({"detail": "That show has no named input channels."})), "a show with no names");
}

#[tokio::test]
async fn the_switch_port_and_this_computer_reach_the_page() {
    let r = rig().await;
    r.host.provide("core", INTERFACES, Arc::new(InterfacesCap(Box::new(|| vec![LocalPort { addresses: vec!["10.0.0.60".into()], mac: String::new(), virtual_: false }]))));
    let d = devices();
    r.offer_dante(vec![
        json!({"name": "StageBox-1", "reachable": true, "transmit": d[0]["transmit"], "subscriptions": [], "ips": ["10.0.0.11"]}),
        json!({"name": "Desk", "reachable": true, "transmit": [], "subscriptions": d[2]["subscriptions"], "ips": ["10.0.0.60"]}),
    ]);
    let list = unifi();
    r.host.provide("unifi", GEAR_UNIFI, Arc::new(GearFeed(Box::new(move || Some(json!({"devices": list.clone()}))))));
    r.put(json!({"text": "1,Kick\n2,Snare Top"})).await;
    let (_, v) = r.get().await;
    assert_eq!(v["unifi"], true);
    assert_eq!(v["rows"][0]["live"]["via"], json!({"switch": "Core switch", "port": 7, "label": "Stage box 1 Top", "speed": 1000}), "the row names the switch port");
    assert_eq!(v["rows"][0]["live"]["receivers"][0]["relay"], true, "and marks the receiver on this computer");
}
