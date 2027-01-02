#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! Parent paging (`tests/test_parent_paging.py` ported): the Check-Ins reads, the settings and room links, the room page's rules (the link is the key, never
//! through the tunnel), the three ways a page reaches ProPresenter, and how pages end. Planning Center and ProPresenter are what the module is given by name
//! (`plan.checkins`, `propresenter.messages`), answered here from a table.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use axum::body::Body;
use axum::http::request::Parts;
use axum::http::{Method, Request, StatusCode};
use axum::response::{IntoResponse, Response};
use http_body_util::BodyExt;
use relay_core::caps::{CheckinsReads, Failure, MessageCalls, PageService, PagesCap, PlanCheckins, ProMessages, PAGES, PLAN_CHECKINS, PRO_MESSAGES};
use relay_core::access::Caller;
use relay_core::commands::{self, Dispatch, Sent};
use relay_core::future::BoxFuture;
use relay_core::testkit::Store;
use relay_core::{Authorizer, Health, HealthState, Host, Module, Net, Shutdown};
use relay_module_parent_paging::checkins::{self, clean_code, short_name, Unavailable};
use relay_module_parent_paging::pager::{self, Fault, Pager};
use relay_module_parent_paging::settings::{self, clean_stored};
use relay_module_parent_paging::ParentPaging;
use serde_json::{json, Value};
use tower::ServiceExt;

const A: &str = "/api/admin/parent-paging";
const MID: &str = "/v1/message/Parent%20Page";

// ------------------------------------------------------------------ Planning Center and ProPresenter, as the module is given them
/// One checked-in child: id, first name, last name, code, and when they were checked out.
type Kid = (&'static str, &'static str, &'static str, &'static str, Value);

/// A read the fake was asked: the path and its query.
type Asked = (String, Vec<(String, String)>);

#[derive(Default)]
struct FakePc {
    asked: Mutex<Vec<Asked>>,
    fail: Mutex<Option<Failure>>,
    kids: Mutex<HashMap<String, Vec<Kid>>>,
}

impl CheckinsReads for FakePc {
    fn connected(&self) -> bool {
        true
    }
    fn get(&self, path: String, params: Vec<(String, String)>) -> BoxFuture<'_, Result<Value, Failure>> {
        Box::pin(async move {
            self.asked.lock().unwrap().push((path.clone(), params.clone()));
            // As a real read does, let others run before the answer is in.
            tokio::task::yield_now().await;
            if let Some(f) = *self.fail.lock().unwrap() {
                return Err(f);
            }
            let p = |k: &str| params.iter().find(|(n, _)| n == k).map_or_default(|(_, v)| v.clone());
            Ok(match path.as_str() {
                "/check-ins/v2/events" => json!({"data": [{"id": "9", "attributes": {"name": "Sunday Kids"}}]}),
                "/check-ins/v2/events/9/locations" => json!({"data": [
                    {"id": "300", "attributes": {"name": "Nursery wing", "kind": "Folder"}},
                    {"id": "301", "attributes": {"name": "Room 3", "kind": "Location"}},
                    {"id": "302", "attributes": {"name": "Babies", "kind": "Location"}}]}),
                "/check-ins/v2/check_ins" => {
                    let rows = self.kids.lock().unwrap().get(&p("where[location_ids]")).cloned().unwrap_or_default();
                    json!({"data": rows.iter().map(|(i, f, l, c, out)| json!({"id": i, "attributes": {"first_name": f, "last_name": l, "security_code": c, "checked_out_at": out}})).collect::<Vec<_>>()})
                }
                other => panic!("unexpected path {other}"),
            })
        })
    }
}

#[derive(Default)]
struct FakePp {
    sent: Mutex<Vec<String>>,
    fail: Mutex<Option<Failure>>,
    message: Mutex<Value>,
    configured: AtomicBool,
}

impl FakePp {
    fn new() -> Arc<Self> {
        let me = Self::default();
        *me.message.lock().unwrap() = json!({"id": {"uuid": "U", "name": "Parent Page", "index": 0}, "message": "Parent of {code}", "tokens": [{"name": "code", "text": {"text": ""}}], "theme": {}});
        me.configured.store(true, Ordering::SeqCst);
        Arc::new(me)
    }
    fn log(&self) -> Vec<String> {
        self.sent.lock().unwrap().clone()
    }
    fn act(&self, what: String) -> BoxFuture<'_, Result<Value, Failure>> {
        Box::pin(async move {
            if let Some(f) = *self.fail.lock().unwrap() {
                return Err(f);
            }
            self.sent.lock().unwrap().push(what);
            Ok(Value::Null)
        })
    }
}

impl MessageCalls for FakePp {
    fn configured(&self) -> bool {
        self.configured.load(Ordering::SeqCst)
    }
    fn read(&self, path: String) -> BoxFuture<'_, Result<Value, Failure>> {
        Box::pin(async move {
            self.sent.lock().unwrap().push(format!("read {path}"));
            Ok(self.message.lock().unwrap().clone())
        })
    }
    fn put(&self, path: String, body: Value) -> BoxFuture<'_, Result<Value, Failure>> {
        self.act(format!("put {path} {}", body["tokens"][0]["text"]["text"].as_str().unwrap_or("?")))
    }
    fn post(&self, path: String, body: Option<Value>) -> BoxFuture<'_, Result<Value, Failure>> {
        self.act(format!("post {path} {}", body.unwrap_or(Value::Null)))
    }
    fn action(&self, path: String) -> BoxFuture<'_, Result<Value, Failure>> {
        self.act(format!("get {path}"))
    }
}

struct Pages;

impl PageService for Pages {
    fn gate<'a>(&'a self, _r: &'a Parts, _p: &'a str) -> BoxFuture<'a, Result<relay_core::access::Caller, Response>> {
        Box::pin(async { Ok(relay_core::access::Caller::default()) })
    }
    fn render(&self, template: &str, context: &Value, status: u16) -> Response {
        (StatusCode::from_u16(status).unwrap(), format!("{template}: {}", context["room"]["name"].as_str().unwrap_or(""))).into_response()
    }
    fn user_nav(&self, _c: &dyn Fn(&str) -> bool) -> Vec<Value> {
        vec![]
    }
    fn crew_nav(&self, _c: &dyn Fn(&str) -> bool) -> Vec<Value> {
        vec![]
    }
    fn crew_scripts(&self, _c: &dyn Fn(&str) -> bool) -> Vec<String> {
        vec![]
    }
    fn crew_styles(&self, _c: &dyn Fn(&str) -> bool) -> Vec<String> {
        vec![]
    }
    fn admin_port(&self) -> u16 {
        8443
    }
    fn certificate(&self) -> Option<Vec<u8>> {
        None
    }
}

#[derive(Default)]
struct Board {
    notes: Mutex<Vec<String>>,
}

impl Authorizer for Board {
    fn require<'a>(&'a self, _r: &'a Parts, _permission: &'static str) -> BoxFuture<'a, Result<(), Response>> {
        Box::pin(async { Ok(()) })
    }
    fn note<'a>(&'a self, _r: &'a Parts, action: &'a str, _s: &'a str, _t: &'a str, _d: Option<Value>) -> BoxFuture<'a, ()> {
        Box::pin(async move { self.notes.lock().unwrap_or_else(PoisonError::into_inner).push(action.to_owned()) })
    }
}

struct Rig {
    module: Arc<ParentPaging>,
    host: Host,
    store: Arc<Store>,
    pager: Arc<Pager>,
    pp: Arc<FakePp>,
    board: Arc<Board>,
}

/// A network that knows this computer's LAN address.
struct Lan(Net);

impl relay_core::net::Router for Lan {
    // allow-socket: the types of the router's own signature, passed straight through
    fn connect_tcp<'a>(&'a self, class: &'a str, host: &'a str, port: u16, timeout: std::time::Duration) -> BoxFuture<'a, Result<tokio::net::TcpStream, relay_core::net::RouteError>> {
        Box::pin(self.0.connect_tcp(class, host, port, timeout))
    }
    // allow-socket: as above
    fn udp(&self, class: &str, options: &relay_core::net::UdpOptions) -> Result<tokio::net::UdpSocket, relay_core::net::RouteError> {
        self.0.udp(class, options)
    }
    fn lan_address(&self) -> Option<std::net::IpAddr> {
        Some([192, 168, 1, 20].into()) // allow-socket: an address only
    }
}

fn rig() -> Rig {
    rig_on(Net::unrouted())
}

fn rig_on(net: Net) -> Rig {
    rig_with(net, Arc::new(Store::default()), FakePp::new())
}

/// A Relay with these saved settings, beside a ProPresenter that may have been running before it.
fn rig_with(net: Net, store: Arc<Store>, pp: Arc<FakePp>) -> Rig {
    let host = Host::new(Shutdown::new()).with_store(std::sync::Arc::clone(&store) as _).with_net(net);
    let board = Arc::new(Board::default());
    host.set_authorizer(std::sync::Arc::clone(&board) as _);
    let pc = Arc::new(FakePc::default());
    pc.kids.lock().unwrap().insert("301".into(), vec![("1", "Emma", "Stone", "x7k", Value::Null), ("2", "Liam", "", "B2M", Value::Null), ("3", "Gone", "Home", "Q9Q", json!("2026-11-15T10:00:00Z")), ("4", "No", "Code", "", Value::Null)]);
    host.provide("planning_center", PLAN_CHECKINS, Arc::new(PlanCheckins(pc)));
    host.provide("propresenter", PRO_MESSAGES, Arc::new(ProMessages(std::sync::Arc::clone(&pp) as _)));
    host.provide("core", PAGES, Arc::new(PagesCap(Arc::new(Pages))));
    let module = Arc::new(ParentPaging::new());
    module.attach(&host);
    let pager = Arc::clone(module.pager().expect("attached"));
    Rig { module, host, store, pager, pp, board }
}

impl Rig {
    async fn send(&self, method: Method, uri: &str, body: Option<Value>, headers: &[(&str, &str)]) -> (StatusCode, Value, String) {
        let mut req = Request::builder().method(method).uri(uri).header("content-type", "application/json");
        if headers.iter().all(|(k, _)| *k != "host") {
            req = req.header("host", "relay.local:8443");
        }
        for (k, v) in headers {
            req = req.header(*k, *v);
        }
        let req = req.body(body.map_or_else(Body::empty, |b| Body::from(b.to_string()))).unwrap();
        let res = self.module.routes().oneshot(req).await.unwrap();
        let status = res.status();
        let text = String::from_utf8_lossy(&res.into_body().collect().await.unwrap().to_bytes()).into_owned();
        (status, serde_json::from_str(&text).unwrap_or(Value::Null), text)
    }
    async fn get(&self, uri: &str) -> (StatusCode, Value) {
        let (s, v, _) = self.send(Method::GET, uri, None, &[]).await;
        (s, v)
    }
    async fn post(&self, uri: &str, body: Value) -> (StatusCode, Value) {
        let (s, v, _) = self.send(Method::POST, uri, Some(body), &[]).await;
        (s, v)
    }
    async fn put(&self, uri: &str, body: Value) -> (StatusCode, Value) {
        let (s, v, _) = self.send(Method::PUT, uri, Some(body), &[]).await;
        (s, v)
    }
    fn settings(&self) -> Value {
        self.pager.settings()
    }
    async fn add_room(&self) -> (Value, String) {
        let (_, v) = self.post(&format!("{A}/rooms"), json!({"location_id": "301", "name": "Room 3", "event": "Sunday Kids"})).await;
        let room = v["room"].clone();
        let (_, link) = self.get(&format!("{A}/rooms/{}/link", room["id"].as_str().unwrap())).await;
        (room, link["path"].as_str().unwrap().to_owned())
    }
    /// What the room's phone sees, loading the list first as the page does.
    async fn phone_state(&self, path: &str) -> Value {
        self.get(&format!("{path}/state")).await.1
    }
}

fn ids(v: &Value) -> Vec<String> {
    v.as_array().unwrap().iter().map(|x| x["id"].as_str().unwrap().to_owned()).collect()
}

// ------------------------------------------------------------------------------------------------------------------ Check-Ins
#[tokio::test]
async fn the_check_ins_reads() {
    assert_eq!(clean_code(" x7-k "), "X7K", "codes are letters and digits, upper case");
    assert_eq!(clean_code("abcdefghijkl"), "ABCDEFGH", "at most 8");
    assert_eq!(short_name("Emma ", "stone"), "Emma S.", "a name is first name and initial");
    assert_eq!(short_name("Liam", ""), "Liam");
    assert_eq!(short_name("", "Stone"), "(no name)");
    let pc = FakePc::default();
    pc.kids.lock().unwrap().insert("301".into(), vec![("1", "Emma", "Stone", "x7k", Value::Null), ("2", "Liam", "", "B2M", Value::Null), ("3", "Gone", "Home", "Q9Q", json!("2026-11-15T10:00:00Z")), ("4", "No", "Code", "", Value::Null)]);
    let rooms = checkins::locations(&pc).await.unwrap();
    assert_eq!(rooms, vec![json!({"id": "302", "name": "Babies", "event": "Sunday Kids"}), json!({"id": "301", "name": "Room 3", "event": "Sunday Kids"})], "rooms leave folders out");
    assert_eq!(pc.asked.lock().unwrap()[0].1.iter().find(|(k, _)| k == "filter").unwrap().1, "not_archived", "events asked for are not archived");
    pc.asked.lock().unwrap().clear();
    // 2026-11-15 15:00 UTC
    let now = 1_794_754_800;
    let kids = checkins::kids_in(&pc, "301", now).await.unwrap();
    assert_eq!(kids, vec![json!({"id": "1", "name": "Emma S.", "code": "X7K"}), json!({"id": "2", "name": "Liam", "code": "B2M"})], "checked in, with a code, not checked out");
    let asked = pc.asked.lock().unwrap()[0].1.clone();
    let p = |k: &str| asked.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone()).unwrap();
    assert_eq!((p("filter"), p("where[location_ids]"), p("where[created_at][gte]")), ("attendee,not_checked_out".into(), "301".into(), "2026-11-15T03:00:00Z".into()), "attendees not checked out, in this room, today");
    assert_eq!(p("fields[CheckIn]"), "first_name,last_name,security_code,created_at,checked_out_at", "only the fields it shows: no medical notes or contacts");
    for (f, said) in [
        (Failure { kind: "auth", status: 403 }, "Planning Center accepted the token, but the person who made it does not have access to Check-Ins."),
        (Failure { kind: "auth", status: 401 }, "Planning Center did not accept the saved application ID and secret."),
        (Failure { kind: "rate", status: 429 }, "Planning Center is rate limiting this account. Try again in a minute."),
        (Failure { kind: "network", status: 0 }, "Could not reach Planning Center. Check this machine's internet connection."),
        (Failure { kind: "http", status: 500 }, "Planning Center could not be read right now."),
    ] {
        *pc.fail.lock().unwrap() = Some(f);
        assert_eq!(checkins::locations(&pc).await, Err(Unavailable(said)), "{f:?} is a fixed sentence");
    }
}

#[tokio::test]
async fn phones_that_ask_for_a_room_at_once_cost_one_read() {
    let pc = FakePc::default();
    pc.kids.lock().unwrap().insert("301".into(), vec![("1", "Emma", "Stone", "x7k", Value::Null)]);
    let cache = checkins::Cache::new(std::time::Duration::from_secs(60));
    let (a, b, c) = tokio::join!(cache.kids(&pc, "301", 0), cache.kids(&pc, "301", 0), cache.kids(&pc, "301", 0));
    assert_eq!(a.as_ref().map(Vec::len), Ok(1));
    assert_eq!((&a, &a), (&b, &c), "all three are given it");
    assert_eq!(pc.asked.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn a_room_list_is_kept_for_a_few_seconds_and_a_failed_read_keeps_the_last() {
    let pc = FakePc::default();
    pc.kids.lock().unwrap().insert("301".into(), vec![("1", "Emma", "Stone", "x7k", Value::Null)]);
    let cache = checkins::Cache::new(std::time::Duration::from_secs(60));
    assert!(cache.known("301").is_empty());
    assert_eq!(cache.kids(&pc, "301", 0).await.unwrap().len(), 1);
    let reads = pc.asked.lock().unwrap().len();
    assert_eq!(cache.kids(&pc, "301", 0).await.unwrap().len(), 1);
    assert_eq!(pc.asked.lock().unwrap().len(), reads, "the second ask is the cache's");
    let stale = checkins::Cache::new(std::time::Duration::ZERO);
    stale.kids(&pc, "301", 0).await.unwrap();
    *pc.fail.lock().unwrap() = Some(Failure { kind: "network", status: 0 });
    assert!(stale.kids(&pc, "301", 0).await.is_err());
    assert_eq!(stale.known("301").len(), 1, "the last good list stays");
    cache.clear();
    assert!(cache.known("301").is_empty());
}

// --------------------------------------------------------------------------------------------------------------------- settings
#[test]
fn settings_are_cleaned() {
    assert_eq!(clean_stored(&Value::Null), json!({"mode": "queue", "message": "Parent Page", "token": "code", "timeout_min": 10, "rooms": []}));
    assert_eq!(
        clean_stored(&json!({"mode": "loud", "timeout_min": 999, "message": "  ", "rooms": [{"id": "zz"}, "x"]})),
        json!({"mode": "queue", "message": "Parent Page", "token": "code", "timeout_min": 120, "rooms": []}),
        "a hand edit is cleaned"
    );
    assert_eq!(clean_stored(&json!({"timeout_min": "7"}))["timeout_min"], json!(7));
    assert_eq!(clean_stored(&json!({"timeout_min": -3}))["timeout_min"], json!(0));
    assert_eq!(clean_stored(&json!({"timeout_min": null}))["timeout_min"], json!(10));
    let room = json!({"id": "0a1b2c3d", "name": "  Room   3 ", "location_id": "301", "event": "Sunday", "secret": "A".repeat(24)});
    let s = clean_stored(&json!({"mode": "auto", "rooms": [room, room, {"id": "0a1b2c3e", "location_id": "x", "secret": "A".repeat(24)}]}));
    assert_eq!(s["rooms"].as_array().unwrap().len(), 1, "a repeated room and a room with no Check-Ins room are dropped");
    assert_eq!(s["rooms"][0]["name"], json!("Room 3"));
    assert_eq!(settings::public(&s)["rooms"][0].get("secret"), None, "the admin page never sees a secret");
}

// --------------------------------------------------------------------------------------------------------------------- rooms and the page
#[tokio::test]
async fn rooms_links_and_the_room_page() {
    let r = rig();
    let (s, v) = r.get(&format!("{A}/locations")).await;
    assert_eq!((s, ids(&v["locations"])), (StatusCode::OK, vec!["302".into(), "301".into()]), "rooms load from Check-Ins");
    let (room, path) = r.add_room().await;
    assert!(room.get("secret").is_none(), "a new room's reply has no secret");
    assert!(!r.get(A).await.1.to_string().contains("secret"), "nor does the admin state");
    assert_eq!(r.post(&format!("{A}/rooms"), json!({"location_id": "x"})).await.0, StatusCode::BAD_REQUEST, "a room needs a Check-Ins room");
    assert_eq!(r.post(&format!("{A}/rooms"), json!([])).await.0, StatusCode::UNPROCESSABLE_ENTITY);
    let (_, link) = r.get(&format!("{A}/rooms/{}/link", room["id"].as_str().unwrap())).await;
    assert_eq!(link["url"], json!(format!("https://relay.local:8443{path}")), "the link is on the address the admin uses");
    assert_eq!(r.get(&format!("{A}/rooms/ffffffff/link")).await.0, StatusCode::NOT_FOUND);

    let (s, _, text) = r.send(Method::GET, &path, None, &[]).await;
    assert_eq!((s, text.as_str()), (StatusCode::OK, "parent_paging/room.html: Room 3"), "the page opens with the link");
    assert_eq!(r.get(&format!("/paging/{}", "a".repeat(24))).await.0, StatusCode::NOT_FOUND, "a made-up link is not found");
    assert_eq!(r.get("/paging/short").await.0, StatusCode::NOT_FOUND);
    for h in ["cf-ray", "cf-connecting-ip", "cf-visitor"] {
        assert_eq!(r.send(Method::GET, &path, None, &[(h, "1")]).await.0, StatusCode::NOT_FOUND, "never through the remote access tunnel ({h})");
        assert_eq!(r.send(Method::GET, &format!("{path}/state"), None, &[(h, "1")]).await.0, StatusCode::NOT_FOUND);
    }
    assert_eq!(r.module.panel_prefixes(), &["/paging"], "never on the viewer port");

    let st = r.phone_state(&path).await;
    let kids: Vec<(&str, &str, &str)> = st["kids"].as_array().unwrap().iter().map(|k| (k["name"].as_str().unwrap(), k["code"].as_str().unwrap(), k["page"].as_str().unwrap())).collect();
    assert_eq!(kids, vec![("Emma S.", "X7K", ""), ("Liam", "B2M", "")], "the room's kids, nobody paged");
    assert_eq!(r.post(&format!("{path}/page"), json!({"kid": "99"})).await.0, StatusCode::NOT_FOUND, "a child not on the list cannot be paged");

    // A new link ends the old one at once.
    let (_, new) = r.post(&format!("{A}/rooms/{}/new-link", room["id"].as_str().unwrap()), json!({})).await;
    assert_eq!(r.get(new["path"].as_str().unwrap()).await.0, StatusCode::OK, "a new link works");
    assert_eq!(r.get(&path).await.0, StatusCode::NOT_FOUND, "the old one stops at once");
    // Renamed and removed.
    let rid = room["id"].as_str().unwrap();
    assert_eq!(r.put(&format!("{A}/rooms/{rid}"), json!({"name": "  "})).await.0, StatusCode::BAD_REQUEST);
    let (_, st) = r.put(&format!("{A}/rooms/{rid}"), json!({"name": "Toddlers"})).await;
    assert_eq!(st["settings"]["rooms"][0]["name"], json!("Toddlers"));
    r.post(&format!("{}/page", new["path"].as_str().unwrap()), json!({"kid": "2"})).await;
    let (s, st, _) = r.send(Method::DELETE, &format!("{A}/rooms/{rid}"), None, &[]).await;
    assert_eq!((s, st["pages"].as_array().unwrap().len(), r.get(new["path"].as_str().unwrap()).await.0), (StatusCode::OK, 0, StatusCode::NOT_FOUND), "removing a room ends its pages and its link");
    let notes = r.board.notes.lock().unwrap().clone();
    for a in ["parent_paging.room_add", "parent_paging.room_link", "parent_paging.room_rename", "parent_paging.room_delete"] {
        assert!(notes.iter().any(|n| n == a), "{a} is in the audit trail: {notes:?}");
    }
}

#[tokio::test]
async fn at_most_forty_rooms() {
    let r = rig();
    for _ in 0..40 {
        assert_eq!(r.post(&format!("{A}/rooms"), json!({"location_id": "301"})).await.0, StatusCode::OK);
    }
    let (s, v) = r.post(&format!("{A}/rooms"), json!({"location_id": "301"})).await;
    assert_eq!((s, v["error"].as_str()), (StatusCode::BAD_REQUEST, Some("At most 40 rooms can be set up.")));
}

#[tokio::test]
async fn planning_center_not_set_up_is_refused_in_a_sentence() {
    let r = rig();
    r.host.withdraw_all("planning_center");
    let (s, v) = r.get(&format!("{A}/locations")).await;
    assert_eq!((s, v["error"].as_str()), (StatusCode::CONFLICT, Some("Planning Center is not set up. Save its application ID and secret first.")));
    let (room, path) = r.add_room().await;
    let st = r.phone_state(&path).await;
    assert_eq!((st["room"].as_str(), st["kids"].as_array().unwrap().len(), st["note"].as_str()), (Some("Room 3"), 0, Some("Planning Center is not set up. Save its application ID and secret first.")), "the room's page says so and keeps its last list");
    assert!(room["id"].is_string());
}

// --------------------------------------------------------------------------------------------------------------------- paging
#[tokio::test]
async fn queue_waits_for_the_operator() {
    let r = rig();
    let (_, path) = r.add_room().await;
    r.phone_state(&path).await;
    let (_, v) = r.post(&format!("{path}/page"), json!({"kid": "1"})).await;
    let id = v["page"]["id"].as_str().unwrap().to_owned();
    assert_eq!(v["page"]["status"], json!("waiting"), "paged: waiting for the booth");
    assert_eq!(r.post(&format!("{path}/page"), json!({"kid": "1"})).await.1["page"]["id"], json!(id), "paging the same child twice is one page");
    r.pager.sync().await;
    assert!(r.pp.log().is_empty(), "nothing goes to ProPresenter yet");
    assert_eq!(r.phone_state(&path).await["kids"][0]["page"], json!(id), "the room sees it marked");
    let st = r.get(A).await.1;
    assert_eq!((&st["pages"][0]["code"], &st["pages"][0]["room"], st.to_string().contains("Emma")), (&json!("X7K"), &json!("Room 3"), false), "the operator sees the code and room, no name");

    r.post(&format!("{A}/pages/{id}/show"), json!({})).await;
    r.pager.sync().await;
    assert_eq!(r.pp.log(), vec![format!(r#"post {MID}/trigger [{{"name":"code","text":{{"text":"X7K"}}}}]"#)], "Show triggers the message with the code");
    r.post(&format!("{path}/page"), json!({"kid": "2"})).await;
    let second = r.get(A).await.1["pages"][1]["id"].as_str().unwrap().to_owned();
    r.post(&format!("{A}/pages/{second}/show"), json!({})).await;
    r.pager.sync().await;
    assert!(r.pp.log().last().unwrap().contains("X7K   B2M"), "two shown: both codes in the token");
    assert_eq!(r.post(&format!("{path}/arrived/zzzzzzzz"), json!({})).await.0, StatusCode::NOT_FOUND);
    r.post(&format!("{path}/arrived/{id}"), json!({})).await;
    r.pager.sync().await;
    let last = r.pp.log().last().unwrap().clone();
    assert!(last.contains("B2M") && !last.contains("X7K"), "parent arrived: the other code stays: {last}");
    r.post(&format!("{A}/pages/clear"), json!({})).await;
    r.pager.sync().await;
    assert_eq!(r.pp.log().last().unwrap(), &format!("get {MID}/clear"), "cleared: the message is hidden");
    assert_eq!(r.post(&format!("{A}/pages/{id}/clear"), json!({})).await.0, StatusCode::NOT_FOUND, "an ended page is gone");
}

#[tokio::test]
async fn the_room_cannot_end_another_rooms_page() {
    let r = rig();
    let (_, one) = r.add_room().await;
    r.phone_state(&one).await;
    let (_, two_room) = r.post(&format!("{A}/rooms"), json!({"location_id": "302", "name": "Babies"})).await;
    let (_, link) = r.get(&format!("{A}/rooms/{}/link", two_room["room"]["id"].as_str().unwrap())).await;
    let two = link["path"].as_str().unwrap().to_owned();
    let (_, v) = r.post(&format!("{one}/page"), json!({"kid": "1"})).await;
    let id = v["page"]["id"].as_str().unwrap();
    assert_eq!(r.post(&format!("{two}/arrived/{id}"), json!({})).await.0, StatusCode::NOT_FOUND);
    assert_eq!(r.pager.count(), 1);
}

#[tokio::test]
async fn auto_shows_at_once_and_fill_only_writes_the_token() {
    let r = rig();
    let (_, path) = r.add_room().await;
    r.phone_state(&path).await;
    r.put(&format!("{A}/settings"), json!({"mode": "auto"})).await;
    let (_, v) = r.post(&format!("{path}/page"), json!({"kid": "2"})).await;
    assert_eq!(v["page"]["status"], json!("pending"), "paged: not on screen until ProPresenter takes it");
    r.pager.sync().await;
    assert!(r.pp.log().last().unwrap().starts_with("post "), "triggered straight away");
    assert_eq!(r.phone_state(&path).await["pages"][0]["status"], json!("shown"));

    r.put(&format!("{A}/settings"), json!({"mode": "fill"})).await;
    r.pager.sync().await;
    assert_eq!(r.pp.log().last().unwrap(), &format!("put {MID} B2M"), "switching way writes the token again");
    assert_eq!(r.phone_state(&path).await["pages"][0]["status"], json!("sent"), "the room sees it sent");
    r.post(&format!("{A}/pages/clear"), json!({})).await;
    r.pager.sync().await;
    let log = r.pp.log();
    assert_eq!(&log[log.len() - 2..], &[format!("put {MID} "), format!("get {MID}/clear")], "cleared: the token is emptied and the message Relay showed is hidden");

    // A message without the token is a fixed sentence, and fixing it is picked up on the next round.
    *r.pp.message.lock().unwrap() = json!({"tokens": [{"name": "other", "text": {"text": ""}}]});
    r.post(&format!("{path}/page"), json!({"kid": "1"})).await;
    r.pager.sync().await;
    assert_eq!(r.pager.error(), "The ProPresenter message has no text token with that name.");
    assert_eq!(r.module.health().state, HealthState::Warn, "the module's health says so");
    *r.pp.message.lock().unwrap() = json!({"tokens": [{"name": "code", "text": {"text": ""}}]});
    r.pager.sync().await;
    assert_eq!((r.pager.error(), r.pp.log().last().unwrap().as_str()), ("", format!("put {MID} X7K").as_str()), "fixed: the next round writes it");
}

#[tokio::test]
async fn a_view_only_refusal_and_timeouts() {
    let r = rig();
    let (_, path) = r.add_room().await;
    r.phone_state(&path).await;
    r.put(&format!("{A}/settings"), json!({"mode": "auto", "timeout_min": 5})).await;
    *r.pp.fail.lock().unwrap() = Some(Failure { kind: "view_only", status: 0 });
    r.post(&format!("{path}/page"), json!({"kid": "1"})).await;
    r.pager.sync().await;
    assert_eq!(r.pager.error(), "ProPresenter is in view-only mode in Relay, so the page was not sent.");
    for (kind, said) in [("http", "ProPresenter refused it. Check that the message name is right and the message has the token."), ("network", "Could not reach ProPresenter."), ("timeout", "Could not reach ProPresenter."), ("bad", "ProPresenter could not be updated.")] {
        *r.pp.fail.lock().unwrap() = Some(Failure { kind, status: 0 });
        r.pager.sync().await;
        assert_eq!(r.pager.error(), said, "{kind}");
    }
    *r.pp.fail.lock().unwrap() = None;
    r.pager.sync().await;
    assert_eq!((r.pager.error(), r.pp.log().len()), ("", 1), "the next round after the fault goes through");
    let at = r.pager.pages()[0].at;
    assert_eq!(r.pager.expire_at(at + 60.0), 0, "a page younger than the timeout stays");
    assert_eq!(r.pager.expire_at(at + 301.0), 1, "one older is taken down");
    r.pager.sync().await;
    assert_eq!(r.pp.log().last().unwrap(), &format!("get {MID}/clear"), "and the message is hidden");
    r.put(&format!("{A}/settings"), json!({"timeout_min": 0})).await;
    r.post(&format!("{path}/page"), json!({"kid": "2"})).await;
    assert_eq!(r.pager.expire_at(f64::MAX), 0, "a timeout of 0 never takes a page down");
}

#[tokio::test]
async fn too_many_pages_at_once() {
    let r = rig();
    let (room, _) = r.add_room().await;
    for i in 0..pager::MAX_PAGES {
        r.pager.page(&room, &json!({"id": i.to_string(), "code": format!("C{i}")})).unwrap();
    }
    let e = r.pager.page(&room, &json!({"id": "x", "code": "ZZZ"})).unwrap_err();
    assert_eq!((e.status, e.message), (429, "Too many parents are being paged right now. Try again when one has arrived."));
}

#[tokio::test]
async fn settings_save_only_what_is_asked_and_are_audited() {
    let r = rig();
    let (s, st) = r.put(&format!("{A}/settings"), json!({"message": "Pickup", "token": "kid", "mode": "nope", "rooms": [{"id": "x"}]})).await;
    assert_eq!((s, st["settings"]["message"].clone(), st["settings"]["token"].clone(), st["settings"]["mode"].clone()), (StatusCode::OK, json!("Pickup"), json!("kid"), json!("queue")), "a bad mode keeps the old one; rooms cannot be set here");
    assert_eq!(r.settings()["rooms"], json!([]));
    assert_eq!(r.put(&format!("{A}/settings"), json!([1])).await.0, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(r.board.notes.lock().unwrap().iter().any(|n| n == "parent_paging.settings"));
    assert_eq!(st["needs"], json!([]), "both are on");
    r.host.withdraw_all("propresenter");
    assert_eq!(r.get(A).await.1["needs"], json!(["ProPresenter"]));
}

// ------------------------------------------------------------------------------------------------- what is and is not on screen
/// Two rooms with the same children, the list loaded: a brother and a sister in two rooms of one family have one code.
async fn two_rooms(r: &Rig) -> (String, String) {
    let (_, one) = r.add_room().await;
    r.phone_state(&one).await;
    let (_, v) = r.post(&format!("{A}/rooms"), json!({"location_id": "301", "name": "Babies"})).await;
    let (_, link) = r.get(&format!("{A}/rooms/{}/link", v["room"]["id"].as_str().unwrap())).await;
    let two = link["path"].as_str().unwrap().to_owned();
    r.phone_state(&two).await;
    (one, two)
}

#[tokio::test]
async fn a_page_propresenter_refused_is_not_said_to_be_shown() {
    let r = rig();
    let (_, path) = r.add_room().await;
    r.phone_state(&path).await;
    r.put(&format!("{A}/settings"), json!({"mode": "auto"})).await;
    *r.pp.fail.lock().unwrap() = Some(Failure { kind: "network", status: 0 });
    r.post(&format!("{path}/page"), json!({"kid": "1"})).await;
    r.pager.sync().await;
    let st = r.phone_state(&path).await;
    assert_eq!((&st["pages"][0]["status"], &st["note"]), (&json!("pending"), &json!("Could not reach ProPresenter.")));
    *r.pp.fail.lock().unwrap() = None;
    r.pager.sync().await;
    let st = r.phone_state(&path).await;
    assert_eq!((&st["pages"][0]["status"], &st["note"]), (&json!("shown"), &json!("")));
}

/// What the admin state says about the message's token (#1270).
async fn token(r: &Rig) -> (Value, Value, Value) {
    let st = r.get(A).await.1;
    (st["intended_token"].clone(), st["accepted_token"].clone(), st["unanswered"].clone())
}

#[tokio::test]
async fn the_admin_state_keeps_the_intended_token_apart_from_the_accepted_one() {
    let r = rig();
    let (_, path) = r.add_room().await;
    r.phone_state(&path).await;
    r.put(&format!("{A}/settings"), json!({"mode": "auto", "timeout_min": 5})).await;
    *r.pp.fail.lock().unwrap() = Some(Failure { kind: "http", status: 403 });
    r.post(&format!("{path}/page"), json!({"kid": "1"})).await;
    r.pager.sync().await;
    assert_eq!(token(&r).await, (json!("X7K"), Value::Null, json!(false)), "refused");
    *r.pp.fail.lock().unwrap() = Some(Failure { kind: "timeout", status: 0 });
    r.pager.sync().await;
    assert_eq!(token(&r).await, (json!("X7K"), Value::Null, json!(true)), "not answered");
    *r.pp.fail.lock().unwrap() = None;
    r.pager.sync().await;
    assert_eq!(token(&r).await, (json!("X7K"), json!("X7K"), json!(false)), "the retry is accepted");
    assert_eq!(r.pager.expire_at(f64::MAX), 1);
    assert_eq!(token(&r).await, (json!(""), json!("X7K"), json!(false)), "timed out, not yet cleared");
    r.pager.sync().await;
    assert_eq!(token(&r).await, (json!(""), json!(""), json!(false)), "cleared");
    let (_, v) = r.post(&format!("{path}/page"), json!({"kid": "2"})).await;
    r.pager.sync().await;
    r.post(&format!("{path}/arrived/{}", v["page"]["id"].as_str().unwrap()), json!({})).await;
    assert_eq!(token(&r).await, (json!(""), json!("B2M"), json!(false)), "arrived, not yet cleared");
}

#[tokio::test]
async fn a_failed_write_that_may_have_arrived_is_cleared() {
    let r = rig();
    let (_, path) = r.add_room().await;
    r.phone_state(&path).await;
    r.put(&format!("{A}/settings"), json!({"mode": "auto"})).await;
    *r.pp.fail.lock().unwrap() = Some(Failure { kind: "timeout", status: 0 });
    r.post(&format!("{path}/page"), json!({"kid": "1"})).await;
    r.pager.sync().await;
    r.post(&format!("{A}/pages/clear"), json!({})).await;
    *r.pp.fail.lock().unwrap() = None;
    r.pager.sync().await;
    assert_eq!((r.pp.log(), r.pager.error()), (vec![format!("get {MID}/clear")], ""));
}

#[tokio::test]
async fn a_refused_write_leaves_no_warning_once_the_page_has_ended() {
    let r = rig();
    let (_, path) = r.add_room().await;
    r.phone_state(&path).await;
    r.put(&format!("{A}/settings"), json!({"mode": "auto"})).await;
    *r.pp.fail.lock().unwrap() = Some(Failure { kind: "view_only", status: 0 });
    r.post(&format!("{path}/page"), json!({"kid": "1"})).await;
    r.pager.sync().await;
    r.post(&format!("{A}/pages/clear"), json!({})).await;
    r.pager.sync().await;
    assert_eq!(r.pager.error(), "");
}

#[tokio::test]
async fn a_changed_message_or_switching_off_clears_the_old_one() {
    let r = rig();
    let (_, path) = r.add_room().await;
    r.phone_state(&path).await;
    r.module.start(r.host.clone(), json!({})).await.unwrap();
    r.put(&format!("{A}/settings"), json!({"mode": "auto"})).await;
    r.post(&format!("{path}/page"), json!({"kid": "1"})).await;
    r.pager.sync().await;
    r.put(&format!("{A}/settings"), json!({"message": "Pickup"})).await;
    r.pager.sync().await;
    let log = r.pp.log();
    let at = |what: String| log.iter().position(|l| l.starts_with(&what));
    let (cleared, written) = (at(format!("get {MID}/clear")), at("post /v1/message/Pickup/trigger".into()));
    assert!(cleared.is_some() && cleared < written, "the old message is cleared before the new one is written: {log:?}");
    r.module.stop().await;
    assert_eq!(r.pp.log().last().unwrap(), "get /v1/message/Pickup/clear", "off: nothing is left on screen");
}

#[tokio::test]
async fn a_page_times_out_from_when_it_went_up() {
    let r = rig();
    let (_, path) = r.add_room().await;
    r.phone_state(&path).await;
    r.put(&format!("{A}/settings"), json!({"timeout_min": 5})).await;
    let (_, v) = r.post(&format!("{path}/page"), json!({"kid": "1"})).await;
    r.pager.sync().await;
    assert_eq!(r.pager.expire_at(f64::MAX), 0, "a page waiting for the operator is kept");
    r.post(&format!("{A}/pages/{}/show", v["page"]["id"].as_str().unwrap()), json!({})).await;
    let before = pager::now();
    r.pager.sync().await;
    assert_eq!(r.pager.expire_at(before + 299.0), 0);
    assert_eq!(r.pager.expire_at(pager::now() + 301.0), 1, "that long after Show");
}

/// Relay is killed with a code up (#1229). Pages are kept in memory only, so the next Relay does not know the code: it neither clears
/// it nor shows it again, and the booth hides the message in ProPresenter. The next page replaces the old code.
#[tokio::test]
async fn a_relay_that_was_killed_leaves_the_code_to_the_booth_and_never_replays_it() {
    for (mode, wrote) in [("queue", "post"), ("auto", "post"), ("fill", "put")] {
        let before = rig();
        let (_, path) = before.add_room().await;
        before.put(&format!("{A}/settings"), json!({"mode": mode})).await;
        let show = async |r: &Rig, kid: &str| {
            r.phone_state(&path).await;
            let (_, v) = r.post(&format!("{path}/page"), json!({"kid": kid})).await;
            if mode == "queue" {
                r.post(&format!("{A}/pages/{}/show", v["page"]["id"].as_str().unwrap()), json!({})).await;
            }
            r.pager.sync().await;
        };
        show(&before, "1").await;
        let up = before.pp.log();
        assert!(up.last().is_some_and(|l| l.starts_with(wrote) && l.contains("X7K")), "{mode}: {up:?}");

        // Nothing is stopped or cleared: the first Relay is simply gone.
        let after = rig_with(Net::unrouted(), Arc::clone(&before.store), Arc::clone(&before.pp));
        drop(before);
        after.pager.sync().await;
        after.pager.sync().await;
        assert_eq!(after.pp.log(), up, "{mode}: the old code is neither cleared nor sent again");
        assert_eq!((after.phone_state(&path).await["pages"].clone(), after.pager.error()), (json!([]), ""), "{mode}: the room's link works and no page is up");

        show(&after, "2").await;
        let last = after.pp.log().last().unwrap().clone();
        assert!(last.starts_with(wrote) && last.contains("B2M") && !last.contains("X7K"), "{mode}: a new page replaces the old code: {last}");
    }
}

#[tokio::test]
async fn two_rooms_with_one_code_both_see_it_and_both_end_it() {
    let r = rig();
    let (one, two) = two_rooms(&r).await;
    let (_, v) = r.post(&format!("{one}/page"), json!({"kid": "1"})).await;
    let id = v["page"]["id"].as_str().unwrap().to_owned();
    assert_eq!(r.post(&format!("{two}/page"), json!({"kid": "1"})).await.1["page"]["id"], json!(id));
    for path in [&one, &two] {
        let st = r.phone_state(path).await;
        assert_eq!((&st["pages"][0]["id"], &st["kids"][0]["page"]), (&json!(id), &json!(id)), "both rooms see it");
    }
    assert_eq!(r.get(A).await.1["pages"][0]["room"], json!("Room 3, Babies"));
    assert_eq!(r.post(&format!("{one}/arrived/{id}"), json!({})).await.0, StatusCode::OK);
    assert_eq!(r.phone_state(&one).await["pages"], json!([]));
    assert_eq!(r.pager.count(), 1, "the other room still waits");
    assert_eq!(r.post(&format!("{two}/arrived/{id}"), json!({})).await.0, StatusCode::OK);
    assert_eq!(r.pager.count(), 0);
}

#[tokio::test]
async fn a_link_asked_for_on_this_computer_holds_its_lan_address() {
    let r = rig_on(Net::new(Arc::new(Lan(Net::unrouted()))));
    let (room, path) = r.add_room().await;
    let link = format!("{A}/rooms/{}/link", room["id"].as_str().unwrap());
    let want = json!(format!("https://192.168.1.20:8443{path}"));
    for host in ["localhost:8443", "127.0.0.1:8443", "[::1]:8443"] {
        let (_, v, _) = r.send(Method::GET, &link, None, &[("host", host)]).await;
        assert_eq!(v["url"], want, "{host}");
    }
    let (_, v, _) = r.send(Method::GET, &link, None, &[("cf-ray", "1")]).await;
    assert_eq!(v["url"], want, "the tunnel never serves the page");
}

/// Sends what a command asks for to the module's own routes.
fn to_module(module: Arc<ParentPaging>) -> Dispatch {
    Dispatch(Box::new(move |sent: Sent, _who| {
        let routes = module.routes();
        Box::pin(async move {
            let req = Request::builder().method(sent.method).uri(sent.path).body(Body::empty()).unwrap();
            (routes.oneshot(req).await.unwrap().status().as_u16(), Value::Null)
        })
    }))
}

#[tokio::test]
async fn the_commands_name_a_page_by_its_id() {
    let r = rig();
    let (_, path) = r.add_room().await;
    r.phone_state(&path).await;
    r.module.start(r.host.clone(), json!({})).await.unwrap();
    r.host.provide("core", commands::DISPATCH, Arc::new(to_module(Arc::clone(&r.module))));
    let (_, v) = r.post(&format!("{path}/page"), json!({"kid": "1"})).await;
    let args = serde_json::Map::from_iter([("page".to_owned(), v["page"]["id"].clone())]);
    let who = Caller { permissions: ["parent_paging.control".to_owned()].into(), ..Caller::default() };
    commands::run(&r.host, "parent_paging.show", &args, &who).await.unwrap();
    assert!(r.pager.pages()[0].shown);
    commands::run(&r.host, "parent_paging.clear", &args, &who).await.unwrap();
    assert_eq!(r.pager.count(), 0);
    r.module.stop().await;
}

// --------------------------------------------------------------------------------------------------------------------- on and off
#[tokio::test]
async fn health_follows_what_is_there_and_off_ends_the_pages() {
    let r = rig();
    assert_eq!(r.module.health().detail, "No rooms set up yet");
    let (room, path) = r.add_room().await;
    assert_eq!(r.module.health().detail, "1 room");
    r.phone_state(&path).await;
    r.module.start(r.host.clone(), json!({})).await.unwrap();
    r.post(&format!("{path}/page"), json!({"kid": "1"})).await;
    assert_eq!(r.module.health().detail, "1 room, 1 page up");
    // The worker tells ProPresenter without being asked.
    r.put(&format!("{A}/settings"), json!({"mode": "auto"})).await;
    let mut waited = 0;
    while r.pp.log().is_empty() && waited < 50 {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await; // allow-sleep: waits for the worker's round
        waited += 1;
    }
    assert!(r.pp.log().last().is_some_and(|l| l.starts_with("post ")), "the worker wrote it: {:?}", r.pp.log());
    r.host.withdraw_all("planning_center");
    assert_eq!(r.module.health().detail, "Planning Center is off, so nothing can be paged");
    r.host.withdraw_all("propresenter");
    assert_eq!(r.module.health().detail, "Planning Center and ProPresenter are off, so nothing can be paged");
    r.module.stop().await;
    assert_eq!(r.pager.count(), 0, "off: the pages are gone");
    assert_eq!(r.pager.error(), "");
    let _ = (room, Health::idle());
}

#[tokio::test]
async fn pro_presenter_not_set_up_is_a_fixed_sentence() {
    let r = rig();
    r.pp.configured.store(false, Ordering::SeqCst);
    let (room, _) = r.add_room().await;
    r.pager.page(&room, &json!({"id": "1", "code": "X7K"})).unwrap();
    r.put(&format!("{A}/settings"), json!({"mode": "auto"})).await;
    r.pager.sync().await;
    assert_eq!(r.pager.error(), "ProPresenter is not set up.");
    let s = r.settings();
    assert!(matches!(r.pager.write(&s, "X7K").await, Err(Fault::Refused(_))));
}

#[test]
fn a_message_name_is_quoted_and_a_token_is_set_in_place() {
    assert_eq!(pager::quote("Parent Page"), "Parent%20Page");
    assert_eq!(pager::quote("a/b?é"), "a%2Fb%3F%C3%A9");
    assert_eq!(pager::quote("A-z_0.9~"), "A-z_0.9~");
    let msg = json!({"id": 1, "tokens": [{"name": "a", "text": {"text": "x"}, "extra": 1}, {"name": "code", "text": {"text": ""}}]});
    let out = pager::with_token(&msg, "code", "X7K").unwrap();
    assert_eq!(out["tokens"][1]["text"]["text"], json!("X7K"));
    assert_eq!(out["tokens"][0], msg["tokens"][0], "other tokens are as they were");
    assert!(pager::with_token(&json!([]), "code", "").is_err());
    assert!(pager::with_token(&msg, "nope", "").is_err());
    assert!(pager::with_token(&json!({"tokens": [{"name": "code"}]}), "code", "").is_err(), "a token with no text is not a text token");
}

// ------------------------------------------------------------------------------------------------------------- a room's panel (#313)
struct OnePanel;

impl relay_core::caps::PanelDirectory for OnePanel {
    fn known(&self, id: &str) -> bool {
        id == "1".repeat(32)
    }
    fn control_key(&self, _id: &str) -> Option<String> {
        None
    }
    fn service(&self, _id: &str) -> Value {
        Value::Null
    }
    fn display_name(&self, _id: &str) -> String {
        "Room 3 panel".to_owned()
    }
}

#[test]
fn the_pairing_code_is_the_one_the_firmware_makes() {
    // `check_paging` in firmware/relay-display/main/test_native.cpp has the same vector.
    let fingerprint = vec!["AA"; 32].join(":");
    assert_eq!(relay_module_parent_paging::panels::pairing_code(&fingerprint, &"b".repeat(32)), "A146 AAA4 616B B2F6");
}

#[tokio::test]
async fn a_panel_is_paired_by_its_code_then_pages_its_own_room() {
    use relay_core::caps::{PanelCert, PanelsCap, PANELS, PANEL_CERT};
    let r = rig();
    r.host.provide("core", PANELS, Arc::new(PanelsCap(Arc::new(OnePanel))));
    r.host.provide("core", PANEL_CERT, Arc::new(PanelCert { fingerprint: Box::new(|| vec!["AA"; 32].join(":")), port: Box::new(|| 8443) }));
    let (room, _) = r.add_room().await;
    let rid = room["id"].as_str().unwrap().to_owned();
    let (panel, key) = ("1".repeat(32), "b".repeat(32));
    let ask = |extra: Value| {
        let mut body = json!({"panel": panel, "key": key});
        for (k, v) in extra.as_object().into_iter().flatten() {
            body[k] = v.clone();
        }
        body
    };

    // Not paired: told to pair, given no names, and unable to page.
    assert_eq!(r.post("/paging/_panel/state", ask(json!({}))).await, (StatusCode::OK, json!({"state": "pair"})));
    assert_eq!(r.post("/paging/_panel/page", ask(json!({"kid": "1"}))).await.0, StatusCode::FORBIDDEN);
    assert_eq!(r.post("/paging/_panel/state", json!({"panel": "2".repeat(32), "key": key})).await.0, StatusCode::NOT_FOUND, "a panel nobody has heard of");
    for h in ["cf-ray", "cf-connecting-ip"] {
        let (s, _, _) = r.send(Method::POST, "/paging/_panel/state", Some(ask(json!({}))), &[(h, "1")]).await;
        assert_eq!(s, StatusCode::NOT_FOUND, "never through the remote access tunnel ({h})");
    }

    let admin = r.get(A).await.1;
    assert_eq!(admin["panels"][0]["code"], json!("A146 AAA4 616B B2F6"), "the admin page shows the code to compare");
    let pair = format!("{A}/panels/{panel}/pair");
    assert_eq!(r.post(&pair, json!({"room": rid, "code": "0000 0000 0000 0000"})).await.0, StatusCode::CONFLICT);
    assert_eq!(r.post(&pair, json!({"room": "nope", "code": "A146 AAA4 616B B2F6"})).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(r.post(&pair, json!({"room": rid, "code": "A146 AAA4 616B B2F6"})).await.0, StatusCode::OK);
    assert!(!r.get(A).await.1.to_string().contains("key_sha"), "the admin page never sees the key's hash");

    let (_, st) = r.post("/paging/_panel/state", ask(json!({}))).await;
    assert_eq!((st["state"].clone(), st["room"].clone(), st["kids"][0]["name"].clone()), (json!("ok"), json!("Room 3"), json!("Emma S.")));
    assert_eq!(r.post("/paging/_panel/state", json!({"panel": panel, "key": "c".repeat(32)})).await.1, json!({"state": "pair"}), "another key is not the panel");
    assert!(r.get(A).await.1["panels"][0]["code"].is_string(), "a paired panel asking with a new key shows its new code");
    r.post("/paging/_panel/state", ask(json!({}))).await;
    assert_eq!(r.get(A).await.1["panels"][0]["code"], Value::Null, "a paired panel has no code to compare");

    assert_eq!(r.post("/paging/_panel/page", ask(json!({"kid": "99"}))).await.0, StatusCode::NOT_FOUND, "only a child on the room's list");
    assert_eq!(r.post("/paging/_panel/page", ask(json!({"kid": "1"}))).await.0, StatusCode::OK);
    let (_, st) = r.post("/paging/_panel/state", ask(json!({}))).await;
    assert_eq!((st["pages"][0]["code"].clone(), st["pages"][0]["status"].clone()), (json!("X7K"), json!("waiting")));
    let page = st["pages"][0]["id"].as_str().unwrap().to_owned();
    assert_eq!(r.post("/paging/_panel/arrived", ask(json!({"page": page}))).await.0, StatusCode::OK);
    assert_eq!(r.post("/paging/_panel/state", ask(json!({}))).await.1["pages"], json!([]));

    // Unpairing the only panel is kept.
    let (s, st, _) = r.send(Method::DELETE, &format!("{A}/panels/{panel}"), None, &[]).await;
    assert_eq!(s, StatusCode::OK);
    assert!(st["panels"].as_array().unwrap().iter().all(|p| p["paired"] == json!(false)), "{st}");
    assert_eq!(r.post("/paging/_panel/page", ask(json!({"kid": "1"}))).await.0, StatusCode::FORBIDDEN);
    assert_eq!(r.post("/paging/_panel/state", ask(json!({}))).await.1, json!({"state": "pair"}));
}

#[tokio::test]
async fn a_full_room_is_cut_for_a_panel_and_whole_for_the_signage_app() {
    use relay_core::caps::{PanelCert, PanelsCap, PANELS, PANEL_CERT};
    let r = rig();
    let pc = Arc::new(FakePc::default());
    let ids: Vec<&'static str> = (1..=70).map(|n| &*Box::leak(n.to_string().into_boxed_str())).collect();
    pc.kids.lock().unwrap().insert("301".into(), ids.iter().map(|id| (*id, "Kid", "Stone", *id, Value::Null)).collect());
    r.host.provide("planning_center", PLAN_CHECKINS, Arc::new(PlanCheckins(pc)));
    r.host.provide("core", PANELS, Arc::new(PanelsCap(Arc::new(OnePanel))));
    r.host.provide("core", PANEL_CERT, Arc::new(PanelCert { fingerprint: Box::new(|| vec!["AA"; 32].join(":")), port: Box::new(|| 8443) }));
    let (room, _) = r.add_room().await;
    let (panel, key) = ("1".repeat(32), "b".repeat(32));
    r.post("/paging/_panel/state", json!({"panel": panel, "key": key})).await;
    assert_eq!(r.post(&format!("{A}/panels/{panel}/pair"), json!({"room": room["id"], "code": "A146 AAA4 616B B2F6"})).await.0, StatusCode::OK);
    for (whole, sent, more) in [(json!(false), 60, 10), (json!(true), 70, 0)] {
        let (_, st) = r.post("/paging/_panel/state", json!({"panel": panel, "key": key, "whole": whole})).await;
        assert_eq!((st["kids"].as_array().map(Vec::len), st["more"].as_i64()), (Some(sent), Some(more)), "whole: {whole}");
    }
}

#[test]
fn the_panels_waiting_to_pair_are_kept_a_limited_number_at_a_time() {
    use relay_module_parent_paging::panels::{is_key, Pending, PENDING_MAX};

    assert!(is_key(&"a1".repeat(16)));
    for bad in ["a".repeat(31), "a".repeat(33), "g".repeat(32), "A".repeat(32), "z".to_owned()] {
        assert!(!is_key(&bad), "{bad}");
    }
    let waiting = Pending::default();
    for n in 0..PENDING_MAX {
        waiting.ask(&format!("{n:03}"), "first");
    }
    waiting.ask("one too many", "first");
    assert_eq!((waiting.ids().len(), waiting.key("one too many")), (PENDING_MAX, None));
    waiting.ask("000", "second");
    assert_eq!(waiting.key("000").as_deref(), Some("second"), "a panel already waiting is heard again");
    waiting.forget("000");
    assert_eq!((waiting.key("000"), waiting.ids().len()), (None, PENDING_MAX - 1));
    waiting.clear();
    assert!(waiting.ids().is_empty());
}

/// TEST-05: every route that saves says so when the settings could not be written, and changes nothing.
#[tokio::test]
async fn every_write_route_says_when_it_could_not_save() {
    use relay_core::caps::{PanelCert, PanelsCap, PANELS, PANEL_CERT};
    let r = rig();
    r.host.provide("core", PANELS, Arc::new(PanelsCap(Arc::new(OnePanel))));
    r.host.provide("core", PANEL_CERT, Arc::new(PanelCert { fingerprint: Box::new(|| vec!["AA"; 32].join(":")), port: Box::new(|| 8443) }));
    let (room, _) = r.add_room().await;
    let rid = room["id"].as_str().unwrap().to_owned();
    let panel = "1".repeat(32);
    r.post("/paging/_panel/state", json!({"panel": panel, "key": "b".repeat(32)})).await;
    let pair = format!("{A}/panels/{panel}/pair");
    let paired = json!({"room": rid, "code": "A146 AAA4 616B B2F6"});
    let said = r.store.refuses(r.module.routes(), "POST", &pair, &paired).await;
    assert!(said.contains("The settings could not be saved."), "{pair}: {said}");
    assert_eq!(r.post(&pair, paired).await.0, StatusCode::OK);

    let moved = format!("{A}/panels/{panel}");
    let settings = format!("{A}/settings");
    let rooms = format!("{A}/rooms");
    let one = format!("{A}/rooms/{rid}");
    let link = format!("{A}/rooms/{rid}/new-link");
    for (method, uri, body) in [
        ("PUT", &moved, json!({"room": rid})),
        ("DELETE", &moved, json!({})),
        ("PUT", &settings, json!({"mode": "auto"})),
        ("POST", &rooms, json!({"location_id": "302", "name": "Babies", "event": "Sunday Kids"})),
        ("PUT", &one, json!({"name": "Room three"})),
        ("POST", &link, json!({})),
        ("DELETE", &one, json!({})),
    ] {
        let said = r.store.refuses(r.module.routes(), method, uri, &body).await;
        assert!(said.contains("The settings could not be saved."), "{method} {uri}: {said}");
    }
}
