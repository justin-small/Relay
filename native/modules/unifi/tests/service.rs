//! The module through its routes and its loops against the fake console (`test_unifi.py`'s "the admin routes", plus the crew's Wi-Fi check-in's side of it, the
//! live event stream and switching the module off while Relay runs).

mod fake;

use axum::http::StatusCode;
use fake::{console, quick, rig, rig_with, until, Console, Rig, KEY, PHONE};
use relay_core::caps::{GearFeed, PresenceCap, GEAR_UNIFI, PRESENCE};
use relay_core::HealthState;
use relay_module_unifi::service::Tuning;
use relay_module_unifi::settings::show_fingerprint;
use serde_json::{json, Value};
use std::time::Duration;

async fn set_up() -> (Rig, Console) {
    let c = console().await;
    let r = rig().await;
    r.start().await;
    (r, c)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn saving_shows_the_certificate_to_trust_and_trusting_it_starts_the_readings() {
    let (r, c) = set_up().await;
    let (status, d, text) = r.put("/api/admin/unifi/settings", json!({"host": "127.0.0.1", "port": c.port, "api_key": KEY, "probe_target": "127.0.0.1"})).await;
    assert_eq!((status.as_u16(), &d["level"], &d["untrusted"]), (200, &json!("warn"), &json!(show_fingerprint(&c.fp))), "saving shows the certificate to trust");
    assert!(!text.contains(KEY), "the key is never sent back");
    assert_eq!(r.saved()["api_key"], json!(KEY), "and it is what was saved, for the store to seal");
    assert_eq!(r.get("/api/admin/unifi").await.1["settings"]["api_key_set"], json!(true));
    assert_eq!(r.post("/api/admin/unifi/trust", json!({"fingerprint": "AB".repeat(32)})).await.0, StatusCode::CONFLICT, "trusting another certificate is refused");
    assert_eq!(r.post("/api/admin/unifi/trust", json!({})).await.0, StatusCode::CONFLICT, "so is trusting none");
    let (_, d, _) = r.post("/api/admin/unifi/trust", json!({"fingerprint": d["untrusted"]})).await;
    assert!(matches!(d["level"].as_str(), Some("ok" | "warn")), "trusted and reading: {}", d["detail"]);
    assert_eq!((&d["api"], d["clients"].as_array().map(Vec::len)), (&json!("v2"), Some(3)));
    assert_eq!(r.saved()["fingerprint"], json!(c.fp), "the trusted certificate is kept");

    let (_, d, _) = r.post("/api/admin/unifi/refresh", json!({})).await;
    let mut parts: Vec<&String> = d["part_at"].as_object().unwrap().keys().collect();
    parts.sort();
    assert_eq!(parts, ["av", "changes", "fold", "gear", "internet", "neighbours", "speedtests"], "everything read: {}", d["part_problems"]);
    assert_eq!((d["changes"].as_array().map(Vec::len), &d["signins"]), (Some(1), &json!(1)), "the change log hides sign-ins and counts them");
    assert!(d["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("100 Mbps")), "warnings reach the page");
    assert_eq!(d["gear"][0]["kind"], json!("gateway"));
    assert_eq!(d["av"]["flows"], json!(3));
    let who = d["clients"].as_array().unwrap().iter().find(|x| x["mac"] == json!(PHONE)).unwrap();
    assert_eq!((&who["where"], &who["name"]), (&json!("U7 Pro XG · Church"), &json!("Pat's iPhone")), "where a phone is");
    let tv = d["clients"].as_array().unwrap().iter().find(|x| x["mac"] == json!(fake::TV)).unwrap();
    assert_eq!(tv["where"], json!("Booth switch port 2"), "where a wired client is");

    let pills = r.service().pill();
    assert!(pills.iter().any(|p| p["id"] == json!("unifi-internet") && p["href"] == json!("#network/unifi")), "the internet pill is on the top bar: {pills:?}");
    assert!(relay_core::Module::has_test(&*r.module));
    assert_eq!(relay_core::Module::pills(&*r.module), r.service().pill());
    let h = r.get("/api/admin/unifi/history?hours=24").await.1;
    assert!(h["rows"].is_array() && h["peaks"].is_object() && h["hours"] == json!(24.0), "history answers: {h}");
    assert_eq!(r.get("/api/admin/unifi/history?hours=9999").await.1["hours"], json!(720.0), "up to 30 days");
    assert_eq!(r.get("/api/admin/unifi/history?hours=lots").await.0, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(h["rows"].as_array().unwrap().len(), 1, "the minute just read");
    assert_eq!(r.health().state, HealthState::Warn, "a port to look at is a warning");

    r.as_role("viewer");
    assert_eq!(r.get("/api/admin/unifi").await.0, StatusCode::OK, "a viewer reads the page");
    assert_eq!(r.put("/api/admin/unifi/settings", json!({"poll_s": 20})).await.0, StatusCode::FORBIDDEN, "a viewer cannot change it");
    assert_eq!(r.post("/api/admin/unifi/check", json!({})).await.0, StatusCode::FORBIDDEN);
    assert_eq!(r.post("/api/admin/unifi/refresh", json!({})).await.0, StatusCode::OK, "but can refresh");
    r.as_role("admin");

    let (_, d, text) = r.put("/api/admin/unifi/settings", json!({"username": "relay-ro", "password": "local-pass"})).await;
    assert!(!text.contains("local-pass") && d["settings"]["password_set"] == json!(true), "the local user's password is never sent back");
    let (_, d, _) = r.put("/api/admin/unifi/settings", json!({"host": "https://192.168.1.1/x"})).await;
    assert_eq!(d["settings"]["fingerprint"], json!(""), "a new address forgets the trusted certificate");
    assert_eq!(r.put("/api/admin/unifi/settings", json!({"host": "not a host!"})).await.0, StatusCode::BAD_REQUEST, "an address that is not one is refused");
    r.put("/api/admin/unifi/settings", json!({"host": "127.0.0.1"})).await;
    let (_, d, _) = r.post("/api/admin/unifi/trust", json!({"fingerprint": show_fingerprint(&c.fp)})).await;
    assert_eq!(d["api"], json!("v2"), "trusted again");
    let (_, d, _) = r.send(axum::http::Method::DELETE, "/api/admin/unifi/trust", None).await;
    assert_eq!(d["untrusted"], json!(show_fingerprint(&c.fp)), "no longer trusted: the certificate is offered again");
    assert_eq!(r.put("/api/admin/unifi/settings", json!({"clear_user": true})).await.1["settings"]["password_set"], json!(false), "the local user can be removed");

    let actions: Vec<String> = r.notes().into_iter().map(|n| n.0).collect();
    for want in ["unifi.key", "unifi.controller", "unifi.trust", "unifi.untrust", "unifi.user"] {
        assert!(actions.iter().any(|a| a == want), "{want} was written to the audit log: {actions:?}");
    }
    let trust = r.notes().into_iter().find(|n| n.0 == "unifi.trust").unwrap();
    assert_eq!((trust.2.as_str(), &trust.3), ("127.0.0.1", &Some(json!({"fingerprint": &c.fp[..16]}))), "what the trust entry names");
    assert!(r.notes().iter().all(|n| !format!("{n:?}").contains(KEY)), "the key is never in the audit log");
    r.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn who_is_on_the_network_is_offered_to_the_crew_only_while_the_module_is_on() {
    let (r, c) = set_up().await;
    assert!(r.host.using::<PresenceCap>(PRESENCE).is_some() && r.host.using::<GearFeed>(GEAR_UNIFI).is_some(), "offered while on");
    r.save(json!({"host": "127.0.0.1", "port": c.port, "api_key": KEY, "fingerprint": c.fp, "probe_target": "127.0.0.1"}));
    r.service().check().await;
    let wifi = r.host.using::<PresenceCap>(PRESENCE).unwrap();
    assert_eq!(wifi.0.online().len(), 3, "the crew page reads who is on");
    r.service().set_client(PHONE, "ip", json!("192.168.1.20"));
    assert_eq!(wifi.0.by_ip("192.168.1.20").unwrap()["name"], json!("Pat's iPhone"), "'this is my phone' by address");
    r.service().extras(true).await;
    let feed = r.host.using::<GearFeed>(GEAR_UNIFI).unwrap();
    let devices = (feed.0)().unwrap()["devices"].clone();
    let sw = devices.as_array().unwrap().iter().find(|d| d["mac"] == json!(fake::SW)).unwrap();
    assert_eq!((&sw["kind"], &sw["uplink_mac"], &sw["uplink_port"], &sw["poe_budget_w"]), (&json!("switch"), &json!(fake::GW), &json!(4), &Value::Null), "the gear for the network map");
    let tv = devices.as_array().unwrap().iter().find(|d| d["mac"] == json!(fake::TV)).unwrap();
    assert_eq!((&tv["uplink_mac"], &tv["uplink_port"], &tv["speed"], &tv["ndi"], &tv["dante"]), (&json!(fake::SW), &json!(2), &json!(100.0), &json!(false), &json!(false)), "a client with its switch and port, and the traffic flows' verdict");
    let cam = devices.as_array().unwrap().iter().find(|d| d["mac"] == json!(fake::CAM)).unwrap();
    assert_eq!((&cam["ndi"], &cam["identified_by"]), (&json!(true), &json!(["traffic flows"])), "NDI by the flows");

    r.stop().await;
    assert!(r.host.using::<PresenceCap>(PRESENCE).is_none() && r.host.using::<GearFeed>(GEAR_UNIFI).is_none(), "withdrawn when switched off");
    assert_eq!(r.service().online().len(), 0, "and nothing is remembered");
    let before = c.seen().len();
    r.start().await;
    assert!(until(3.0, || c.seen().len() > before).await, "switched on again, it reads again");
    r.stop().await;
    let after = c.seen().len();
    // allow-sleep: shows that nothing more is sent once the module is off
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert_eq!(c.seen().len(), after, "off: it sends nothing");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_live_event_stream_signs_in_holds_a_connection_and_polls_when_a_client_changes() {
    let (r, c) = set_up().await;
    r.save(json!({"host": "127.0.0.1", "port": c.port, "api_key": KEY, "fingerprint": c.fp, "username": "relay-ro", "password": "local-pass", "probe_target": "127.0.0.1"}));
    r.service().poke();
    assert!(until(5.0, || r.service().snapshot()["stream"]["state"] == json!("live")).await, "the stream is live: {}", r.service().snapshot()["stream"]);
    assert_eq!(c.state.stream_cookies.lock().unwrap().as_slice(), ["TOKEN=abc"], "it signed in and opened the stream with the session cookie");
    let polls = || c.seen().iter().filter(|(_, p)| p.contains("clients/active")).count();
    let before = polls();
    c.push(&json!({"meta": {"message": "sta:sync"}}).to_string());
    c.push("not json");
    c.push(&json!({"meta": {"message": "something:else"}}).to_string());
    assert!(until(5.0, || polls() > before).await, "a client event polls at once");
    assert_eq!(r.service().snapshot()["stream"]["events"], json!(1), "only the client events are counted");
    r.stop().await;
    assert!(until(3.0, || *c.state.logouts.lock().unwrap() >= 1).await, "switching the module off signs the local user out");
    assert_eq!(r.service().snapshot()["stream"]["state"], json!("off"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refused_local_user_is_said_and_retried() {
    let (r, c) = set_up().await;
    *c.state.login_ok.lock().unwrap() = false;
    r.save(json!({"host": "127.0.0.1", "port": c.port, "api_key": KEY, "fingerprint": c.fp, "username": "relay-ro", "password": "wrong", "probe_target": "127.0.0.1"}));
    r.service().poke();
    assert!(until(5.0, || r.service().snapshot()["stream"]["state"] == json!("error")).await);
    let s = r.service().snapshot()["stream"].clone();
    assert!(s["detail"].as_str().unwrap().contains("refused the local user"), "{s}");
    r.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn health_says_what_is_wrong_in_a_sentence() {
    let (r, c) = set_up().await;
    assert_eq!((r.health().state, r.service().health().0), (HealthState::Idle, "idle"), "nothing saved: not set up");
    assert!(r.service().health().1.starts_with("Not set up"));
    r.save(json!({"host": "127.0.0.1", "port": c.port, "api_key": KEY, "probe_target": "127.0.0.1"}));
    r.service().check().await;
    assert_eq!(r.service().health(), ("warn", "Waiting for an admin to trust the controller's certificate.".to_owned()));
    r.save(json!({"host": "127.0.0.1", "port": c.port, "api_key": "wrong", "fingerprint": c.fp}));
    r.service().check().await;
    let (level, detail) = r.service().health();
    assert_eq!(level, "error");
    assert!(detail.contains("API key"), "{detail}");
    assert_eq!(r.health().state, HealthState::Error);
    r.save(json!({"host": "127.0.0.1", "port": 1, "api_key": KEY}));
    r.service().check().await;
    assert!(r.service().health().1.starts_with("Relay could not reach the controller"));
    r.save(json!({"host": "127.0.0.1", "port": c.port, "api_key": KEY, "fingerprint": c.fp, "probe_target": "127.0.0.1"}));
    r.service().check().await;
    assert_eq!(r.service().health().0, "ok");
    assert_eq!(r.service().health().1, "Reading Default: 3 clients online");
    assert_eq!(r.health().state, HealthState::Ok);
    r.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_changed_network_port_reads_the_console_again_at_once() {
    let (r, c) = set_up().await;
    r.save(json!({"host": "127.0.0.1", "port": c.port, "api_key": KEY, "fingerprint": c.fp, "probe_target": "127.0.0.1", "poll_s": 300}));
    relay_core::Module::network_changed(&*r.module);
    assert!(until(8.0, || !c.seen().is_empty()).await);
    assert!(until(8.0, || r.service().health().0 != "idle").await);
    let mut seen = 0;
    assert!(until(8.0, || { let now = c.seen().len(); let settled = now == seen; seen = now; settled }).await);
    relay_core::Module::network_changed(&*r.module);
    assert!(until(8.0, || c.seen().len() > seen).await, "read again without waiting for the next poll");
    r.stop().await;
}

/// TEST-05: a save the store refused is never answered as saved, and changes nothing.
#[tokio::test]
async fn a_refused_save_is_not_reported_as_saved() {
    let r = rig().await;
    let before = r.store.all();
    r.store.refuse_next_write();
    let (code, said, _) = r.put("/api/admin/unifi/settings", json!({"poll_s": 20})).await;
    r.store.assert_refused(&before, code, &said);
    assert!(said.to_string().contains("could not be saved"), "{said}");
}

/// TEST-05 for trusting the controller's certificate and taking the trust back.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_certificate_trust_that_cannot_be_saved_is_not_reported_as_done() {
    let (r, c) = set_up().await;
    let (status, d, _) = r.put("/api/admin/unifi/settings", json!({"host": "127.0.0.1", "port": c.port, "api_key": KEY, "probe_target": "127.0.0.1"})).await;
    assert_eq!(status, StatusCode::OK, "{d}");
    for trust in [true, false] {
        let before = r.store.all();
        r.store.refuse_next_write();
        let (code, said, _) = if trust {
            r.post("/api/admin/unifi/trust", json!({"fingerprint": d["untrusted"]})).await
        } else {
            r.send(axum::http::Method::DELETE, "/api/admin/unifi/trust", None).await
        };
        r.store.assert_refused(&before, code, &said);
        assert!(said.to_string().contains("could not be saved"), "{said}");
    }
    r.stop().await;
}

/// Settings that read the fake console, its certificate already trusted.
fn trusted(c: &Console) -> Value {
    json!({"host": "127.0.0.1", "port": c.port, "api_key": KEY, "fingerprint": c.fp, "probe_target": "127.0.0.1"})
}

/// BLD-08: what was read before the console stopped answering, or before it was taken out, is not served as current.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_console_that_is_gone_leaves_nobody_online() {
    let (r, c) = set_up().await;
    r.save(trusted(&c));
    r.service().check().await;
    r.service().set_client(PHONE, "ip", json!("192.168.1.20"));
    assert_eq!(r.service().online().len(), 3);

    *c.state.cut.lock().unwrap() = true;
    r.service().check().await;
    assert!(r.service().online().is_empty(), "nobody is checked in from a list the console no longer stands behind");
    assert!(r.service().by_ip("192.168.1.20").is_none());
    let feed = r.host.using::<GearFeed>(GEAR_UNIFI).unwrap();
    assert!((feed.0)().is_none(), "the network map is told nothing is being reported");

    *c.state.cut.lock().unwrap() = false;
    r.service().check().await;
    assert_eq!(r.service().online().len(), 3, "back when the console is");
    r.save(json!({}));
    r.service().check().await;
    assert!(r.service().online().is_empty() && r.service().map_devices().is_empty(), "settings removed: nothing is left");
    r.stop().await;
}

/// BLD-09 and BLD-10: the map is given each kind of gear by its own name, and told what is offline.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_map_is_told_each_kind_of_gear_and_what_is_offline() {
    let (r, c) = set_up().await;
    c.state.down.lock().unwrap().push(fake::SW);
    r.save(trusted(&c));
    r.service().check().await;
    r.service().extras(true).await;
    let devices = r.service().map_devices();
    let of = |mac: &str| devices.iter().find(|d| d["mac"] == json!(mac)).map(|d| (d["kind"].clone(), d["offline"].clone())).unwrap();
    assert_eq!(of(fake::GW), (json!("gateway"), json!(false)));
    assert_eq!(of(fake::SW), (json!("switch"), json!(true)));
    assert_eq!(of(fake::AP), (json!("ap"), json!(false)));
    r.stop().await;
}

/// BLD-14: a passing error on the newer client list API does not keep Relay on an older one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_newer_client_list_is_asked_again() {
    let c = console().await;
    let r = rig_with(Tuning { retry_api: Duration::ZERO, ..quick() }).await;
    r.save(trusted(&c));
    *c.state.v2.lock().unwrap() = false;
    r.service().check().await;
    assert_ne!(r.service().snapshot()["api"], json!("v2"));
    *c.state.v2.lock().unwrap() = true;
    r.service().check().await;
    assert_eq!(r.service().snapshot()["api"], json!("v2"));
}

/// Settings that also sign the local user in, for the event stream.
fn streaming(c: &Console, password: &str) -> Value {
    let mut s = trusted(c);
    s["username"] = json!("relay-ro");
    s["password"] = json!(password);
    s
}

/// BLD-15: the held event stream does not outlive the password it was opened with.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_changed_password_closes_the_event_stream() {
    let c = console().await;
    let r = rig_with(Tuning { ping: Duration::from_millis(100), ..quick() }).await;
    r.start().await;
    r.save(streaming(&c, "local-pass"));
    r.service().poke();
    assert!(until(5.0, || r.service().snapshot()["stream"]["state"] == json!("live")).await);
    r.save(streaming(&c, "another"));
    let refused = || r.service().snapshot()["stream"]["detail"].as_str().is_some_and(|d| d.contains("refused the local user"));
    assert!(until(5.0, refused).await, "signed in again with the new password: {}", r.service().snapshot()["stream"]);
    r.stop().await;
}

/// BLD-15: a stream that says nothing, pongs included, is dropped and opened again. The fake console never answers a ping.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_silent_event_stream_is_opened_again() {
    let c = console().await;
    let r = rig_with(Tuning { ping: Duration::from_millis(50), quiet: Duration::from_millis(200), ..quick() }).await;
    r.start().await;
    r.save(streaming(&c, "local-pass"));
    r.service().poke();
    assert!(until(5.0, || c.state.stream_cookies.lock().unwrap().len() >= 2).await);
    r.stop().await;
}

/// #1232: one switch that goes offline is told on the incident timeline, and is not mistaken for the controller being out.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_switch_offline_is_told_apart_from_a_controller_outage() {
    type Kept = std::sync::Arc<std::sync::Mutex<Vec<(&'static str, String)>>>;
    let (c, r) = (console().await, rig().await);
    let kept = Kept::default();
    let into = std::sync::Arc::clone(&kept);
    let keep = relay_core::timeline::Timeline(Box::new(move |e| into.lock().unwrap().push((e.level.word(), e.summary))));
    r.host.provide("core", relay_core::timeline::TIMELINE, std::sync::Arc::new(keep));
    r.save(trusted(&c));
    let look = async || {
        r.service().check().await;
        r.service().extras(true).await;
    };
    let said = || std::mem::take(&mut *kept.lock().unwrap());

    look().await;
    assert!(said().is_empty(), "all of it answers");
    c.state.down.lock().unwrap().push(fake::SW);
    look().await;
    look().await;
    assert_eq!(said(), [("warning", "UniFi says Booth switch is offline".to_owned())], "once, however often it is read");
    assert_eq!(r.health().state, HealthState::Warn, "one switch is not the controller");

    *c.state.cut.lock().unwrap() = true;
    look().await;
    assert_eq!(r.health().state, HealthState::Error, "the controller is out: the server puts this on the timeline as the module's own trouble");
    assert!(said().is_empty(), "and no switch is blamed for it");

    // The switch comes back while the controller is out: told at the first reading after.
    c.state.down.lock().unwrap().clear();
    *c.state.cut.lock().unwrap() = false;
    look().await;
    assert_eq!(said(), [("info", "UniFi says Booth switch is online again".to_owned())]);
}
