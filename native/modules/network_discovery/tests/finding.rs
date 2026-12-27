#![allow(clippy::unwrap_used, clippy::indexing_slicing, reason = "a test panics to fail")]
//! Find devices (the button): a device played here is found, recognised by a module's question, and added through the module's own
//! route. The networks, the module and its route are fakes; nothing outside this computer is asked.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use quickcheck::quickcheck;
use relay_core::commands::{Dispatch, DISPATCH};
use relay_core::finds::{Adopt, Answer, Clue, Facts, Field, Finds, FindsCap, Found, Known, Look, LookCap, Neighbour, Network, Probe, Service, Setup, Sign, Way, FINDS, LOOK};
use relay_core::future::BoxFuture;
use relay_core::testkit::{call, Gate, Store};
use relay_core::{Host, Module, Shutdown};
use relay_core::guess;
use relay_module_network_discovery::{ask, general, makers, scope, NetworkDiscovery, KEY};
use serde_json::{json, Value};
use tokio::io::AsyncWriteExt;
use tokio::net::TcpListener;

const HERE: &str = "127.0.0.1";

/// A computer on no network, so only the ranges the operator added are looked at.
struct Nowhere;

impl Look for Nowhere {
    fn networks(&self, _: &'static str) -> BoxFuture<'_, Vec<Network>> {
        Box::pin(async { Vec::new() })
    }
    fn announced(&self, _: &'static str, _: Vec<&'static str>, _: Duration) -> BoxFuture<'_, Vec<Service>> {
        Box::pin(async { vec![Service { kind: "_desk._tcp".to_owned(), name: "Front".to_owned(), ips: vec![HERE.to_owned()], ..Service::default() }] })
    }
    fn neighbours(&self) -> BoxFuture<'_, Vec<Neighbour>> {
        Box::pin(async { Vec::new() })
    }
}

/// One module that knows desks, off until it is switched on.
struct Desks {
    signs: &'static [Sign],
    on: Mutex<bool>,
    has: Mutex<Vec<String>>,
}

impl Finds for Desks {
    fn known(&self) -> Vec<Known> {
        vec![Known { module: "desks", name: "Desks", enabled: *self.on.lock().unwrap(), signs: self.signs }]
    }
    fn holds(&self, _: &str, names: &[String]) -> bool {
        self.has.lock().unwrap().iter().any(|h| names.contains(h))
    }
    fn adopt(&self, _: &str, found: &Found) -> Result<Adopt, &'static str> {
        Ok(Adopt::new("PUT", "/api/admin/desks", json!({"host": found.facts.ip, "name": found.name, "pin": found.field("pin"), "key": found.key()})).then("Now press go."))
    }
}

fn read(got: &[u8]) -> Option<Answer> {
    let model = std::str::from_utf8(got).ok()?.strip_prefix("DESK ")?.strip_suffix('\n')?;
    Some(Answer::new(model, "").key("k1").needs(&["pin"]))
}

/// A sign lives as long as the program; the port is only known now.
fn sign(port: u16) -> &'static [Sign] {
    let probes = Box::leak(Box::new([Probe { way: Way::Tcp(port), ask: Vec::new, reads: read }]));
    let clues: &'static [(Clue, u8)] = &[(Clue::Announces("_desk._tcp"), 60)];
    Box::leak(Box::new([Sign { id: "desk", what: "Test desk", probes, clues, setup: Setup::Add, fields: &const { [Field::secret("pin", "PIN")] } }]))
}

struct Rig {
    module: NetworkDiscovery,
    store: Arc<Store>,
    sent: Arc<Mutex<Vec<(String, Value)>>>,
}

impl Rig {
    async fn call(&self, method: &str, path: &str, body: Value) -> (u16, Value) {
        let (status, body) = call(self.module.routes(), method, &format!("/api/admin/discovery/devices{path}"), &body).await.unwrap();
        (status.as_u16(), serde_json::from_str(&body).unwrap())
    }
}

/// The gate, letting a signed-in person through: adding needs to know who asks.
struct Person(Arc<Gate>);

impl relay_core::access::Authorizer for Person {
    fn require<'a>(&'a self, request: &'a axum::http::request::Parts, permission: &'static str) -> BoxFuture<'a, Result<(), axum::response::Response>> {
        self.0.require(request, permission)
    }
    fn caller<'a>(&'a self, _: &'a axum::http::request::Parts) -> BoxFuture<'a, Option<relay_core::access::Caller>> {
        Box::pin(async { Some(relay_core::access::Caller::default()) })
    }
}

fn rig(signs: &'static [Sign]) -> Rig {
    let store = Arc::new(Store::default());
    let gate = Arc::new(Gate::default());
    gate.holds_everything();
    let host = Host::new(Shutdown::new()).with_store(Arc::clone(&store) as _);
    host.set_authorizer(Arc::new(Person(gate)));
    let desks = Arc::new(Desks { signs, on: Mutex::new(false), has: Mutex::default() });
    let sent: Arc<Mutex<Vec<(String, Value)>>> = Arc::default();
    let (log, server) = (Arc::clone(&sent), Arc::clone(&desks));
    host.provide("core", FINDS, Arc::new(FindsCap(desks)));
    host.provide("core", LOOK, Arc::new(LookCap(Arc::new(Nowhere))));
    host.provide(
        "core",
        DISPATCH,
        Arc::new(Dispatch(Box::new(move |s, _| {
            log.lock().unwrap_or_else(PoisonError::into_inner).push((format!("{} {}", s.method, s.path), s.body.clone()));
            if s.path == "/api/admin/modules/desks" {
                *server.on.lock().unwrap() = true;
            } else if s.body["name"] == "Refused" {
                return Box::pin(async { (400, json!({"detail": "That name is taken."})) });
            } else {
                server.has.lock().unwrap().push(s.body["host"].as_str().unwrap().to_owned());
            }
            Box::pin(async { (200, json!({})) })
        }))),
    );
    let module = NetworkDiscovery::new();
    module.attach(&host);
    Rig { module, store, sent }
}

/// The view once the search has ended.
async fn ended(r: &Rig) -> Value {
    let wait = async {
        loop {
            let (_, view) = r.call("GET", "", Value::Null).await;
            if view["running"] == false {
                return view;
            }
            tokio::time::sleep(Duration::from_millis(50)).await; // allow-sleep: the page asks again in the same way
        }
    };
    tokio::time::timeout(Duration::from_secs(40), wait).await.unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_is_found_recognised_and_added() {
    let device = TcpListener::bind((HERE, 0)).await.unwrap();
    let port = device.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = device.accept().await {
            tokio::spawn(async move {
                // In two pieces, as a slow device may.
                let _ = stream.write_all(b"DESK Big").await;
                let _ = stream.flush().await;
                tokio::time::sleep(Duration::from_millis(30)).await; // allow-sleep: puts the two pieces in two reads
                let _ = stream.write_all(b" 9\n").await;
            });
        }
    });
    let r = rig(sign(port));

    // With nowhere to look it says so, and asks nothing.
    r.call("POST", "/find", json!({})).await;
    assert!(ended(&r).await["problem"].as_str().unwrap().contains("Add a range"));

    let (status, refused) = r.call("PUT", "/ranges", json!({"ranges": ["8.8.8.0/24"]})).await;
    assert_eq!((status, r.store.get(KEY)["scan_ranges"].clone()), (400, Value::Null), "{refused}");
    let (status, view) = r.call("PUT", "/ranges", json!({"ranges": [HERE]})).await;
    assert_eq!((status, &view["ranges"]), (200, &json!([HERE])));

    let (_, view) = r.call("POST", "/find", json!({})).await;
    assert_eq!(view["running"], true);
    let view = ended(&r).await;
    let found = &view["devices"][0];
    assert_eq!((&found["ip"], &found["what"], &found["level"], &found["name"]), (&json!(HERE), &json!("Test desk"), &json!("sure"), &json!("Front")), "{view}");
    let best = &found["matches"][0];
    assert_eq!((&best["module"], &best["model"], &best["added"], &best["module_on"]), (&json!("desks"), &json!("Big 9"), &json!(false), &json!(false)));
    assert_eq!(best["fields"][0]["required"], true, "the device said it wants one");

    let add = |name: &str, pin: &str| json!({"ip": HERE, "module": "desks", "sign": "desk", "name": name, "fields": {"pin": pin}});
    let (status, said) = r.call("POST", "/add", add("Front desk", "")).await;
    assert_eq!((status, r.sent.lock().unwrap().len()), (400, 0), "{said}");
    // The module's own refusal reaches the operator, who is told the module is on now.
    let (status, said) = r.call("POST", "/add", add("Refused", "1234")).await;
    assert!(status == 400 && said.to_string().contains("Desks is now on") && said.to_string().contains("That name is taken."), "{said}");
    let (status, view) = r.call("POST", "/add", add("Front desk", "1234")).await;
    assert_eq!((status, &view["said"]), (200, &json!("Added to Desks. Now press go.")), "{view}");
    assert_eq!(view["devices"][0]["matches"][0]["added"], true);
    let sent = r.sent.lock().unwrap().clone();
    assert_eq!(sent[0], ("POST /api/admin/modules/desks".to_owned(), json!({"enabled": true})));
    assert_eq!(sent.last().unwrap(), &("PUT /api/admin/desks".to_owned(), json!({"host": HERE, "name": "Front desk", "pin": "1234", "key": "k1"})));
    assert_eq!(sent.len(), 3, "it is switched on once");

    let (status, _) = r.call("POST", "/add", add("Again", "1234")).await;
    assert_eq!(status, 400, "it is there already");
    let (status, _) = r.call("POST", "/add", json!({"ip": "10.9.9.9", "module": "desks", "sign": "desk"})).await;
    assert_eq!(status, 400, "only a device that was found");
}

#[test]
fn a_range_may_be_written_with_a_dash() {
    let count = |r: &str| scope::addresses(&[r.to_owned()]).len();
    assert_eq!((count("10.0.2.10-60"), count("10.0.2.250-10.0.3.5"), count("10.0.2.9-10.0.2.9")), (51, 12, 1));
    for bad in ["10.0.2.60-10", "10.0.0.0-10.9.0.0", "9.255.255.250-10.0.0.5", "10.0.2.10-300", "10.0.2.10-"] {
        assert!(scope::range(bad).is_none(), "{bad}");
    }
    assert_eq!(scope::around([10, 1, 2, 3].into(), 16), "10.1.2.0/24", "a wide network is looked at around this computer");
    assert_eq!(scope::around([10, 1, 2, 3].into(), 23), "10.1.2.0/23");
}

#[test]
fn a_page_is_known_by_its_title_and_headers() {
    let page = "HTTP/1.1 200 OK\r\nServer: nginx\r\nSet-Cookie: secret\r\n\r\n<html><TITLE lang=en> My NAS </title>";
    assert_eq!(ask::page_words(page.as_bytes()), "nginx My NAS");
    assert_eq!(ask::page_words(b"SSH-2.0-OpenSSH"), "");
}

#[test]
fn a_maker_is_read_from_the_hardware_address() {
    assert_eq!((makers::maker("7c:2e:0d:01:02:03"), makers::maker("da:00:00:01:02:03"), makers::maker("00:00:01:00:00:00"), makers::maker("")), ("Blackmagic Design", makers::PRIVATE, "", ""));
}

quickcheck! {
    fn any_page_is_read(bytes: Vec<u8>) -> bool {
        let page = [b"HTTP/1.1 200 OK\r\n\r\n<title".as_slice(), &bytes].concat();
        ask::page_words(&page).chars().count() <= 300 && ask::page_words(&bytes).chars().count() <= 300
    }

    fn any_facts_are_weighed(host: String, web: String, mac: String, ports: Vec<u16>) -> bool {
        let facts = Facts { hostname: host, web, maker: makers::maker(&mac).to_owned(), mac, ports, ..Facts::default() };
        let all = guess::matches(&facts, &[], &[Known { module: KEY, name: "", enabled: true, signs: general::SIGNS }]);
        all.len() <= 8 && all.iter().all(|m| (guess::LEAST..=95).contains(&m.sure))
    }
}
