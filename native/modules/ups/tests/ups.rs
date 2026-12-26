#![allow(clippy::unwrap_used, clippy::indexing_slicing, reason = "a test panics to fail")]
//! The UPS module (#710) against a UPS played on this computer.

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use relay_core::caps::{AlertButtons, AlertButtonsCap, ALERT_BUTTONS};
use relay_core::snmp::{self, Value};
use relay_core::store::PlainStore;
use relay_core::testkit::Alerts;
use relay_core::{Config, Host, Module, Shutdown};
use relay_module_ups::reading::{self, Source, State};
use relay_module_ups::Ups;
use serde_json::json;
use tokio::net::UdpSocket;

const SOURCE: &[u32] = &[1, 3, 6, 1, 2, 1, 33, 1, 4, 1, 0];
const CHARGE: &[u32] = &[1, 3, 6, 1, 2, 1, 33, 1, 2, 4, 0];

#[test]
fn what_changes_is_said_once() {
    let mut state = State::default();
    let on = |source, charge| Some(reading::Reading { source, charge: Some(charge), ..reading::Reading::default() });
    assert!(reading::step(&mut state, on(Source::Mains, 100), 30).is_empty());
    assert!(reading::step(&mut state, None, 30).is_empty() && reading::step(&mut state, None, 30).is_empty(), "two lost datagrams are nothing");
    assert_eq!(reading::step(&mut state, None, 30), ["stopped answering"]);
    assert!(reading::step(&mut state, None, 30).is_empty());
    assert_eq!(reading::step(&mut state, on(Source::Battery, 90), 30), ["is answering again", "is running on battery"]);
    assert_eq!(reading::step(&mut state, on(Source::Battery, 30), 30), ["has a low battery"]);
    assert_eq!(reading::step(&mut state, on(Source::Mains, 10), 30), ["has mains power again", "no longer has a low battery"], "recharging is no alarm");
    assert!(!state.alarmed());
    assert_eq!(reading::read(&[(vec![1, 3, 6], Value::Missing)]), None, "something that is not a UPS");
}

#[tokio::test]
async fn a_ups_on_battery_flashes_the_button_until_the_mains_are_back() {
    let dir = std::env::temp_dir().join(format!("relay-ups-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("config.json"), "{}").unwrap();
    let config = Arc::new(Config::load(Path::new(&dir.join("config.json"))).unwrap());

    let device = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let port = device.local_addr().unwrap().port();
    let source = Arc::new(Mutex::new(5));
    let says = Arc::clone(&source);
    let charge = Arc::new(Mutex::new(80));
    let left = Arc::clone(&charge);
    tokio::spawn(async move {
        let mut buffer = vec![0; snmp::DATAGRAM_MAX];
        loop {
            let (len, from) = device.recv_from(&mut buffer).await.unwrap();
            let (_, community, id, _) = snmp::read_request(&buffer[..len]).unwrap();
            if community == "secret" {
                let now = Value::Int(*says.lock().unwrap());
                let held = Value::Int(*left.lock().unwrap());
                let _ = device.send_to(&snmp::response("secret", id, &[(SOURCE, &now), (CHARGE, &held)]), from).await;
            }
        }
    });

    let host = Host::new(Shutdown::new()).with_store(Arc::new(PlainStore(Arc::clone(&config))));
    let board = Arc::new(Alerts::new(&[("b1", "power")]));
    let cap: Arc<dyn AlertButtons> = Arc::clone(&board) as Arc<dyn AlertButtons>;
    host.provide("core", ALERT_BUTTONS, Arc::new(AlertButtonsCap(cap)));
    host.replace_settings("ups", &json!({"units": [{"name": "Rack", "host": "127.0.0.1", "port": port}], "community": "secret", "button": "Power"})).unwrap();
    let module = Ups::new();
    module.attach(&host);
    let service = module.service().unwrap();

    service.poll().await;
    let view = service.view();
    assert_eq!(view["units"][0]["status"], "battery");
    assert_eq!(view["units"][0]["charge"], 80);
    assert!(view["has_community"].as_bool().unwrap() && !view.to_string().contains("secret"), "the community string is never sent");
    assert_eq!((board.presses().len(), board.flashing("b1")), (1, true));
    assert_eq!(module.health().detail, "A UPS is running on battery.");
    service.poll().await;
    assert_eq!((board.presses().len(), board.flashing("b1")), (1, true), "a flashing alert is left alone: a press would end it");

    // Nobody answers and it runs out, with the UPS still on battery: raised again after five minutes, and again after that.
    board.run_out("b1");
    service.poll().await;
    assert_eq!(board.presses().len(), 1, "too soon to repeat");
    for round in [2, 3] {
        service.skip(Duration::from_secs(300));
        service.poll().await;
        assert_eq!((board.presses().len(), board.flashing("b1")), (round, true), "on battery, so it keeps alerting");
        board.run_out("b1");
    }

    // Somebody answers one: it is not repeated until something gets worse.
    service.skip(Duration::from_secs(300));
    service.poll().await;
    board.answer("b1");
    service.skip(Duration::from_secs(3600));
    service.poll().await;
    assert_eq!((board.presses().len(), board.flashing("b1")), (4, false), "answered");
    *charge.lock().unwrap() = 10;
    service.poll().await;
    assert_eq!((board.presses().len(), board.flashing("b1")), (5, true), "the battery ran low");

    *source.lock().unwrap() = 3;
    service.poll().await;
    assert_eq!((board.cancels(), board.flashing("b1")), (vec!["b1".to_owned()], false), "the mains are back");
    assert_eq!(service.view()["events"][0]["what"], "no longer has a low battery");

    // A button nobody made is said on the page and in the module's health.
    assert_eq!(service.view()["button_missing"], false);
    host.replace_settings("ups", &json!({"units": [{"name": "Rack", "host": "127.0.0.1", "port": port}], "community": "secret", "button": "Lights"})).unwrap();
    assert_eq!(service.view()["button_missing"], true);
    assert!(module.health().detail.starts_with("There is no alert button named Lights"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_alert_nobody_answered_is_raised_again_after_five_minutes() {
    use relay_module_ups::service::due;
    let ago = |secs| Some(std::time::Duration::from_secs(secs));
    assert!(due(false, false, None), "new trouble");
    assert!(!due(false, false, ago(299)), "too soon");
    assert!(due(false, false, ago(300)));
    assert!(!due(false, true, ago(3600)), "somebody answered it");
    assert!(due(true, true, ago(1)), "something got worse");
}

type Kept = Arc<Mutex<Vec<(&'static str, String)>>>;

/// A Relay with one UPS and an incident timeline that outlives it, as `relay.db` does.
fn relay(port: u16, kept: &Kept) -> (Host, Ups, Arc<Alerts>) {
    let host = Host::new(Shutdown::new()).with_store(Arc::new(relay_core::testkit::Store::default()));
    let board = Arc::new(Alerts::new(&[("b1", "power")]));
    let cap: Arc<dyn AlertButtons> = Arc::clone(&board) as Arc<dyn AlertButtons>;
    host.provide("core", ALERT_BUTTONS, Arc::new(AlertButtonsCap(cap)));
    let into = Arc::clone(kept);
    let keep = relay_core::timeline::Timeline(Box::new(move |e| into.lock().unwrap().push((e.level.word(), e.summary))));
    host.provide("core", relay_core::timeline::TIMELINE, Arc::new(keep));
    host.replace_settings("ups", &json!({"units": [{"name": "Rack", "host": "127.0.0.1", "port": port}], "community": "secret", "button": "Power"})).unwrap();
    let module = Ups::new();
    module.attach(&host);
    (host, module, board)
}

/// #1232: a night with the power out, read back in the morning from the timeline, though Relay restarted twice.
#[tokio::test]
async fn an_overnight_outage_can_be_read_back_after_a_restart() {
    let device = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let port = device.local_addr().unwrap().port();
    // The power source, the charge, and whether it answers at all.
    let says = Arc::new(Mutex::new((3, 100, true)));
    let now = Arc::clone(&says);
    tokio::spawn(async move {
        let mut buffer = vec![0; snmp::DATAGRAM_MAX];
        loop {
            let (len, from) = device.recv_from(&mut buffer).await.unwrap();
            let (_, _, id, _) = snmp::read_request(&buffer[..len]).unwrap();
            let (source, charge, answers) = *now.lock().unwrap();
            if answers {
                let _ = device.send_to(&snmp::response("secret", id, &[(SOURCE, &Value::Int(source)), (CHARGE, &Value::Int(charge))]), from).await;
            }
        }
    });
    let kept = Kept::default();
    let set = |source, charge, answers| *says.lock().unwrap() = (source, charge, answers);

    let (_host, module, board) = relay(port, &kept);
    let service = module.service().unwrap();
    service.poll().await;
    set(5, 80, true);
    service.poll().await;
    service.poll().await;
    set(5, 20, true);
    service.poll().await;
    assert_eq!(board.presses().len(), 1, "it was still flashing for the battery when the battery ran low");
    module.stop().await;

    // Relay restarts while the battery is low: the trouble is found again and alerted again.
    let (_host, module, board) = relay(port, &kept);
    let service = module.service().unwrap();
    assert_eq!(service.view()["events"], json!([]), "the page's own list starts empty");
    service.poll().await;
    assert_eq!((board.presses().len(), board.flashing("b1")), (1, true));
    board.answer("b1");
    set(5, 10, false);
    for _ in 0..reading::MISSES {
        service.poll().await;
    }
    assert_eq!((board.presses().len(), board.flashing("b1")), (2, true), "answered, but not answering is worse");
    module.stop().await;

    // The mains are back while Relay is off: nothing changes for the new Relay, so its first reading says how it is.
    set(3, 40, true);
    let (_host, module, board) = relay(port, &kept);
    let service = module.service().unwrap();
    service.poll().await;
    service.poll().await;
    assert!(board.presses().is_empty(), "no alert for a UPS that is well");

    let kept = kept.lock().unwrap().clone();
    let want = [
        ("info", "Rack: Relay started watching it, on mains power"),
        ("warning", "Rack is running on battery"),
        ("error", "Rack has a low battery"),
        ("warning", "Rack is running on battery"),
        ("error", "Rack has a low battery"),
        ("error", "Rack stopped answering"),
        ("info", "Rack: Relay started watching it, on mains power"),
    ];
    assert_eq!(kept, want.map(|(level, text)| (level, text.to_owned())));
}
