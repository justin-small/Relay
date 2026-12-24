#![allow(clippy::unwrap_used, clippy::indexing_slicing, reason = "a test panics to fail")]
//! The Furman module (#1142) against a chain played on this computer.

mod fake;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use relay_core::caps::{AlertButtons, AlertButtonsCap, SavedSerial, SerialConnections, SerialConnectionsCap, ALERT_BUTTONS, SERIAL_CONNECTIONS};
use relay_core::future::BoxFuture;
use relay_core::testkit::{self, Alerts, Gate, Store};
use relay_core::{HealthState, Host, Shutdown};
use relay_module_furman::routes;
use relay_module_furman::service::{Service, Timing};
use serde_json::{json, Value};

use fake::Fake;

struct Saved(Mutex<Vec<SavedSerial>>);

impl SerialConnections for Saved {
    fn list(&self) -> BoxFuture<'_, Option<Vec<SavedSerial>>> {
        Box::pin(async move { Some(self.0.lock().unwrap().clone()) })
    }
}

struct Rig {
    fake: Fake,
    service: Arc<Service>,
    host: Host,
    board: Arc<Alerts>,
    gate: Arc<Gate>,
    saved: Arc<Saved>,
}

async fn rig(units: usize) -> Rig {
    let fake = Fake::start(units).await;
    let gate = Arc::new(Gate::default());
    let store = Arc::new(Store::default());
    store.put("furman", json!({"connection": 7, "button": "Power"}));
    let host = Host::new(Shutdown::new()).with_store(store);
    host.set_authorizer(Arc::clone(&gate) as _);
    let saved = Arc::new(Saved(Mutex::new(vec![SavedSerial { id: 7, name: "Waveshare".into(), traffic: "connections".into(), link: json!({"kind": "tcp", "host": "127.0.0.1", "port": fake.port}) }])));
    host.provide("core", SERIAL_CONNECTIONS, Arc::new(SerialConnectionsCap(Arc::clone(&saved) as _)));
    let board = Arc::new(Alerts::new(&[("b1", "power")]));
    let cap: Arc<dyn AlertButtons> = Arc::clone(&board) as _;
    host.provide("core", ALERT_BUTTONS, Arc::new(AlertButtonsCap(cap)));
    let second = Duration::from_secs(2);
    let timing = Timing { query: Duration::from_millis(500), switch: second, sequence: second, enumerate: second, quiet: Duration::from_millis(50), connect: second };
    let service = Service::with_timing(host.clone(), timing);
    Rig { fake, service, host, board, gate, saved }
}

#[tokio::test]
async fn it_finds_the_chain_and_reads_each_sequencer() {
    let mut rig = rig(2).await;
    rig.fake.chain.lock().unwrap().event = Some("*SEQ_CHANGE");
    rig.service.poll().await;
    let view = rig.service.view().await;
    assert_eq!(view["units"].as_array().unwrap().len(), 2, "{view}");
    let unit = &view["units"][1];
    assert_eq!((&unit["model"], &unit["serial"], &unit["firmware"]), (&json!("CN-2400S"), &json!("12345678901231"), &json!("1.1.1")));
    assert_eq!((&unit["volts"], &unit["amps"], &unit["watts"]), (&json!(118.3), &json!(2.4), &json!(1325.0)));
    assert_eq!((&unit["outlets"], &unit["key"], &unit["lost"]), (&json!([false, true, false]), &json!("REM"), &json!(false)));
    assert_eq!(view["device_events"][0]["line"], "*SEQ_CHANGE");
    let asked = rig.fake.take();
    assert_eq!(asked[..4], ["?ROLLCALL", "?STATUS 0", "?SETTINGS 0", "?VOLTAGE 0"]);
    let gear = rig.service.gear().unwrap();
    assert_eq!(gear["ports"][1]["key"], "furman:7:1");
    assert_eq!(gear["ports"][1]["items"].as_array().unwrap().len(), 3);
    assert_eq!(rig.service.health().state, HealthState::Ok);
    assert!(rig.board.presses().is_empty());

    let tested = rig.service.test().await;
    assert_eq!(tested["ok"], true);
    assert!(tested["detail"].as_str().unwrap().starts_with("CN-1800S answered"), "{tested}");

    // The connection is deleted: the link goes, and the page says so.
    rig.saved.0.lock().unwrap().clear();
    rig.service.poll().await;
    let view = rig.service.view().await;
    assert_eq!((&view["missing"], &view["units"]), (&json!(true), &json!([])));
}

#[tokio::test]
async fn faults_force_off_the_key_and_a_lost_link_raise_the_alert() {
    let rig = rig(1).await;
    let set = |change: fn(&mut fake::Chain)| change(&mut rig.fake.chain.lock().unwrap());
    rig.service.poll().await;
    for (round, (change, what)) in [
        ((|c| c.units[0].protect = "FAULT") as fn(&mut fake::Chain), "reports a protection fault"),
        (|c| c.units[0].alarm = true, "is forced off"),
        (|c| c.units[0].key = "ON", "has its key switch out of REMOTE"),
    ]
    .into_iter()
    .enumerate()
    {
        set(change);
        rig.service.poll().await;
        assert_eq!(rig.service.view().await["events"][0]["what"], what);
        assert!(rig.board.flashing("b1"), "{what}");
        // A flashing alert is left alone: a press would end it.
        assert_eq!(rig.board.presses().len(), 1, "round {round}");
        assert_ne!(rig.service.health().state, HealthState::Ok);
    }
    set(|c| c.units[0] = fake::Sequencer::default());
    rig.service.poll().await;
    assert_eq!((rig.board.cancels(), rig.board.flashing("b1")), (vec!["b1".to_owned()], false));

    set(|c| c.silent = true);
    rig.service.poll().await;
    assert!(!rig.board.flashing("b1"), "one missed roll call is nothing");
    rig.service.poll().await;
    assert!(rig.board.flashing("b1"));
    assert_eq!(rig.service.health().state, HealthState::Error);
    assert_eq!(rig.service.view().await["events"][0]["what"], "stopped answering");
    set(|c| c.silent = false);
    rig.service.poll().await;
    assert!(!rig.board.flashing("b1"));
    assert_eq!(rig.service.view().await["events"][0]["what"], "is answering again");
}

#[tokio::test]
async fn a_chain_that_never_answers_is_said() {
    let rig = rig(1).await;
    rig.fake.chain.lock().unwrap().silent = true;
    rig.service.poll().await;
    rig.service.poll().await;
    assert!(rig.board.flashing("b1"));
    assert_eq!(rig.service.view().await["events"][0]["what"], "is not answering");
    assert_eq!(rig.service.test().await["ok"], false);
}

async fn control(rig: &Rig, body: Value) -> (u16, String) {
    let (status, text) = testkit::call(routes::router(Arc::clone(&rig.service)), "POST", "/api/admin/furman/control", &body).await.unwrap();
    (status.as_u16(), text)
}

#[tokio::test]
async fn commands_go_as_the_command_set_writes_them() {
    let mut rig = rig(2).await;
    assert_eq!(control(&rig, json!({"action": "sequence_on"})).await.0, 502, "nothing is connected yet");
    rig.service.poll().await;
    rig.fake.take();
    for (body, sent) in [
        (json!({"action": "sequence_on"}), vec!["!SEQ_ON"]),
        (json!({"action": "sequence_off", "unit": 1}), vec!["!SEQ_OFF 1"]),
        // Without a number only the primary would act, so each unit is named, the furthest first.
        (json!({"action": "all_off"}), vec!["!ALL_OFF 1", "!ALL_OFF 0"]),
        (json!({"action": "bank_on", "unit": 1, "outlet": 3}), vec!["!BANK_ON 1 3"]),
        (json!({"action": "bank_off", "unit": 0, "outlet": 2}), vec!["!BANK_OFF 0 2"]),
    ] {
        let (status, text) = control(&rig, body.clone()).await;
        assert_eq!(status, 200, "{body}: {text}");
        assert_eq!(rig.fake.take(), sent, "{body}");
    }
    for bad in [json!({"action": "bank_on", "unit": 0, "outlet": 4}), json!({"action": "bank_on", "outlet": 1}), json!({"action": "reset"}), json!({"action": "all_off", "unit": 99})] {
        assert_eq!(control(&rig, bad.clone()).await.0, 400, "{bad}");
    }
    assert!(rig.fake.take().is_empty(), "a refused request sends nothing");
    rig.fake.chain.lock().unwrap().conflict = true;
    let (status, text) = control(&rig, json!({"action": "sequence_on"})).await;
    assert_eq!(status, 502);
    assert!(text.contains("key switch"), "{text}");
    rig.fake.chain.lock().unwrap().silent = true;
    let (status, text) = control(&rig, json!({"action": "sequence_on"})).await;
    assert_eq!(status, 502);
    assert!(text.contains("did not confirm"), "{text}");

    rig.gate.holds(&["furman.view"]);
    assert_eq!(control(&rig, json!({"action": "sequence_on"})).await.0, 403);
    rig.gate.holds_everything();
    let table = [
        testkit::route("PUT", "/api/admin/furman/settings", "furman.manage"),
        testkit::route("POST", "/api/admin/furman/control", "furman.control"),
        testkit::route("POST", "/api/admin/furman/discover", "furman.manage"),
        testkit::route("POST", "/api/admin/furman/enumerate", "furman.manage"),
    ];
    let sources = [include_str!("../src/routes.rs")];
    assert_eq!(rig.gate.audit(routes::router(Arc::clone(&rig.service)), &table, &sources).await, Vec::<String>::new());
    drop(rig.host);
}

#[tokio::test]
async fn one_request_is_in_flight_at_a_time() {
    let mut rig = rig(1).await;
    rig.service.poll().await;
    rig.fake.take();
    *rig.fake.held.lock().unwrap() = true;
    let polling = tokio::spawn({
        let service = Arc::clone(&rig.service);
        async move { service.poll().await }
    });
    assert_eq!(rig.fake.heard.recv().await.unwrap(), "?ROLLCALL");
    let switching = tokio::spawn({
        let service = Arc::clone(&rig.service);
        async move { service.run(&[relay_module_furman::proto::Action::AllOff(0)]).await }
    });
    let early = tokio::time::timeout(Duration::from_millis(100), rig.fake.heard.recv()).await; // allow-sleep: shows nothing is sent while a reply is owed
    assert!(early.is_err(), "sent {early:?} before the reply");
    *rig.fake.held.lock().unwrap() = false;
    rig.fake.gate.add_permits(1);
    assert_eq!(switching.await.unwrap(), Ok(()));
    polling.await.unwrap();
    let heard = rig.fake.take();
    assert!(heard.iter().position(|r| r == "!ALL_OFF 0").unwrap() <= 1, "a command waits only for the exchange in flight: {heard:?}");
}
