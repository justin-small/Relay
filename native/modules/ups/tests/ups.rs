#![allow(clippy::unwrap_used, clippy::indexing_slicing, reason = "a test panics to fail")]
//! The UPS module (#710) against a UPS played on this computer.

use std::path::Path;
use std::sync::{Arc, Mutex};

use relay_core::caps::{AlertButtons, AlertButtonsCap, ALERT_BUTTONS};
use relay_core::snmp::{self, Value};
use relay_core::store::PlainStore;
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

#[derive(Default)]
struct Board(Mutex<Vec<String>>);

impl AlertButtons for Board {
    fn buttons(&self) -> Vec<(String, String)> {
        vec![("b1".to_owned(), "power".to_owned())]
    }
    fn is_on(&self, _id: &str) -> bool {
        self.0.lock().unwrap().last().is_some_and(|l| l == "press")
    }
    fn exists(&self, id: &str) -> bool {
        id == "b1"
    }
    fn press(&self, _id: &str, _by: &str) -> bool {
        self.0.lock().unwrap().push("press".to_owned());
        true
    }
    fn cancel(&self, _id: &str) -> bool {
        self.0.lock().unwrap().push("cancel".to_owned());
        true
    }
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
    let board = Arc::new(Board::default());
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
    assert_eq!(*board.0.lock().unwrap(), ["press"]);
    assert_eq!(module.health().detail, "A UPS is running on battery.");

    // The alert runs out with nobody answering, then the battery runs low: it is raised again.
    board.0.lock().unwrap().push("expired".to_owned());
    service.poll().await;
    assert_eq!(*board.0.lock().unwrap(), ["press", "expired"], "nothing new, and too soon to repeat");
    *charge.lock().unwrap() = 10;
    service.poll().await;
    assert_eq!(*board.0.lock().unwrap(), ["press", "expired", "press"]);

    *source.lock().unwrap() = 3;
    service.poll().await;
    assert_eq!(*board.0.lock().unwrap(), ["press", "expired", "press", "cancel"]);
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
