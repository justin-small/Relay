#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! The Blackmagic module against fake devices on loopback (`tests/test_blackmagic.py` and `tests/test_blackmagic_text.py` ported): an ATEM client against a fake
//! switcher on UDP (handshake, packets arriving out of order, tally, reliable sends, a switcher that goes quiet), a HyperDeck and a Videohub against fake text
//! servers on TCP, the tally published into the shared state, the admin routes of every kind, and a device that moved. The fakes are real sockets. No real
//! devices.

mod fake;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use axum::http::{Method, StatusCode};
use fake::*;
use relay_core::caps::{GearFeed, GearRename, TraceSource, GEAR_BLACKMAGIC, GEAR_RENAME_PREFIX};
use relay_core::net::Net;
use relay_core::{HealthState, Module};
use relay_module_blackmagic::atem::{self as p, AtemClient};
use relay_module_blackmagic::discovery;
use relay_module_blackmagic::service::Finder;
use serde_json::{json, Value};

const A: &str = "/api/admin/blackmagic";

fn counter() -> (Arc<AtomicUsize>, p::OnChange) {
    let n = Arc::new(AtomicUsize::new(0));
    let m = Arc::clone(&n);
    (n, Arc::new(move || {
        m.fetch_add(1, Ordering::SeqCst);
    }))
}

// ------------------------------------------------------------------------------------------------------------------------ the ATEM client
#[tokio::test]
async fn the_client_follows_a_switcher_and_sends_it_commands() {
    let sw = Switcher::start().await;
    let (changes, on_change) = counter();
    let mut timing = quick();
    timing.atem_quiet = Duration::from_millis(600);
    let client = AtemClient::new(Net::unrouted(), "127.0.0.1", sw.port, timing, on_change);
    client.start();
    assert!(until(4.0, || client.connected()).await, "the client says hello and is accepted: {}", client.error());
    sw.dump();
    assert!(until(4.0, || client.state().ready).await, "state arrives");
    let s = client.state();
    assert_eq!(s.product, "ATEM Mini Pro", "the product");
    assert_eq!(s.inputs.iter().map(|(i, v)| (*i, v.long.clone())).collect::<Vec<_>>(), [(1, "Wide".into()), (2, "Pastor".into()), (3, "Choir".into()), (1000, "Black".into())], "input names");
    assert_eq!(s.tally[&1], (true, false), "tally");
    assert_eq!((s.program[&0], s.preview[&0]), (1, 2), "program and preview of the mix effect");
    assert_eq!(s.macros.iter().map(|(k, v)| (*k, v.as_str())).collect::<Vec<_>>(), [(0, "Open")], "macros");
    assert_eq!(s.downstream_keyers, 2, "keyers");
    let cams = |c: &AtemClient| c.cameras().into_iter().map(|c| (c.n, c.name, c.program, c.preview)).collect::<Vec<_>>();
    assert_eq!(cams(&client), [(1, "Wide".to_owned(), true, false), (2, "Pastor".to_owned(), false, true), (3, "Choir".to_owned(), false, false)], "cameras are the physical inputs, with tally");
    assert!(until(4.0, || sw.state().acks.contains(&2)).await, "the client acknowledged both packets");
    assert!(changes.load(Ordering::SeqCst) > 0, "a change was reported");

    // A change from the switcher.
    sw.push(&[tally_cmd(&[(1, 0), (2, 1), (3, 2)])], None);
    assert!(until(4.0, || cams(&client)[1].2).await, "a tally change arrives");
    assert_eq!(cams(&client).iter().map(|c| c.3).collect::<Vec<_>>(), [false, false, true], "preview moved");
    // A repeat of something already taken is acknowledged, not applied twice.
    let before = changes.load(Ordering::SeqCst);
    let again = sw.state().next_id;
    sw.push(&[tally_cmd(&[(1, 1)])], Some(again));
    assert!(until(4.0, || sw.state().acks.iter().filter(|a| **a == again).count() >= 2).await, "the repeat is acknowledged");
    assert_eq!(changes.load(Ordering::SeqCst), before, "a repeated packet changes nothing");

    // Control.
    assert!(client.send(&[p::cut(0)]), "a cut is sent");
    assert!(until(4.0, || sw.got("DCut", &[0, 0, 0, 0])).await, "and arrives");
    assert!(client.send(&[p::set_preview(0, 3)]), "a take of source 3 to preview");
    assert!(until(4.0, || sw.got("CPvI", &[0, 0, 0, 3])).await, "and arrives too");
    assert!(until(4.0, || client.in_flight() == 0).await, "the send queue empties once acknowledged");

    // A lost packet is sent again.
    sw.state().deaf = true;
    assert!(client.send(&[p::auto(0)]), "a command is queued while the switcher is deaf");
    assert!(until(2.0, || client.oldest_tries().is_some_and(|t| t >= 1)).await, "and is resent");
    sw.state().deaf = false;
    assert!(until(4.0, || sw.got("DAut", &[0, 0, 0, 0])).await, "it gets through once the switcher answers");

    // The switcher goes quiet for good: the client gives up and starts again.
    sw.state().deaf = true;
    assert!(until(4.0, || !client.connected()).await, "a quiet switcher is dropped");
    assert!(!client.error().is_empty(), "with a reason");
    assert!(!client.send(&[p::cut(0)]), "and nothing is sent while it is down");
    let hellos = sw.state().hellos;
    sw.state().deaf = false;
    assert!(until(6.0, || sw.state().hellos > hellos).await, "it says hello again");
    assert!(until(6.0, || client.connected()).await, "and reconnects");
    client.close().await;
    assert!(!client.connected(), "closed");
}

#[tokio::test]
async fn a_hello_that_nobody_answers_is_an_error_not_a_hang() {
    let silent = Switcher::start().await;
    silent.state().deaf = true;
    let mut timing = quick();
    timing.atem_quiet = Duration::from_millis(300);
    let client = AtemClient::new(Net::unrouted(), "127.0.0.1", silent.port, timing, Arc::new(|| {}));
    client.start();
    assert!(until(4.0, || client.error() == "No answer from the switcher").await, "{}", client.error());
    assert!(!client.connected());
    client.close().await;
}

// --------------------------------------------------------------------------------------------------------------------------------- tally
/// Core's channels as the module asks for them: only the refs.
#[derive(Default)]
struct Refs(std::sync::Mutex<std::collections::HashMap<String, String>>);

impl relay_core::caps::ChannelCatalog for Refs {
    fn by_ref(&self, _reference: &str) -> Option<relay_core::caps::Channel> {
        None
    }
    fn audio(&self) -> Vec<relay_core::caps::Channel> {
        Vec::new()
    }
    fn refs(&self, provider: &str) -> std::collections::HashMap<String, String> {
        assert_eq!(provider, "blackmagic");
        self.0.lock().unwrap().clone()
    }
}

#[tokio::test]
async fn a_camera_points_at_its_inputs_channel_once_core_has_one() {
    let a = Switcher::start().await;
    let r = rig();
    let refs = std::sync::Arc::new(Refs::default());
    r.host.provide("core", relay_core::caps::CHANNELS, std::sync::Arc::new(relay_core::caps::ChannelsCap(std::sync::Arc::clone(&refs) as _)));
    r.configure(vec![dev("main", "atem", a.port, json!({"name": "Main", "tally_offset": 100}))]);
    r.start().await;
    assert!(until(4.0, || r.service().device_by_id("main").is_some_and(|d| d.connected())).await, "it connects");
    a.dump();
    assert!(until(4.0, || !r.tally().is_empty()).await, "cameras are published");
    assert!(r.tally().iter().all(|c| c.get("channel").is_none()), "{:?}", r.tally());
    // Core records the channels later; the tally is published again with the link, by the input's own number.
    refs.0.lock().unwrap().insert("main:in1".into(), "channel:relay:7".into());
    assert!(until(4.0, || r.tally().iter().any(|c| c["n"] == json!(101) && c["channel"] == json!("channel:relay:7"))).await, "{:?}", r.tally());
    assert_eq!(r.tally().iter().filter(|c| c.get("channel").is_some()).count(), 1);
    r.stop().await;
}
#[tokio::test]
async fn the_signal_path_crosses_from_a_connector_to_its_input_only_while_on_and_connected() {
    let a = Switcher::start().await;
    let r = rig();
    r.configure(vec![dev("main", "atem", a.port, json!({"name": "Main"}))]);
    r.start().await;
    assert!(until(4.0, || r.service().device_by_id("main").is_some_and(|d| d.connected())).await, "it connects");
    a.dump();
    assert!(until(4.0, || !r.service().trace_hops().is_empty()).await, "its inputs arrive");
    let source = r.host.using::<TraceSource>("trace.blackmagic").unwrap();
    assert_eq!(source.permission, "blackmagic.view");
    let hops = (source.hops)().await;
    assert_eq!((&hops[0]["from"], &hops[0]["to"]), (&json!({"port": ["blackmagic:main", "in1"]}), &json!({"end": ["blackmagic", "main:in1"]})));
    r.stop().await;
    assert!(r.host.using::<TraceSource>("trace.blackmagic").is_none(), "off: its hops are gone");
}

#[tokio::test]
async fn each_switcher_publishes_its_tally_on_its_own_numbers() {
    let (a, b) = (Switcher::start().await, Switcher::start().await);
    let r = rig();
    r.configure(vec![dev("main", "atem", a.port, json!({"name": "Main"})), dev("over", "atem", b.port, json!({"name": "Overflow", "tally_offset": 100}))]);
    r.start().await;
    let s = r.service();
    assert!(until(4.0, || s.device_by_id("main").is_some_and(|d| d.connected()) && s.device_by_id("over").is_some_and(|d| d.connected())).await, "both connect");
    a.dump();
    b.push(&[input_cmd(1, "Overflow cam", "OVR"), input_cmd(950, "Too far", "FAR"), tally_cmd(&[(1, 2), (950, 1)]), p::command("InCm", &[0; 4])], Some(1));
    assert!(until(4.0, || r.tally().len() == 4).await, "three cameras on one and one on the other: {:?}", r.tally());
    let numbers = |r: &Rig| r.tally().iter().map(|c| (c["n"].as_i64().unwrap(), c["name"].as_str().unwrap().to_owned())).collect::<Vec<_>>();
    let all = numbers(&r);
    assert!(all.contains(&(1, "Wide".to_owned())) && all.contains(&(101, "Overflow cam".to_owned())), "each switcher publishes on its own numbers: {all:?}");
    assert!(!all.iter().any(|(n, _)| *n >= 1000 || *n == 1050), "an input that is not a camera (950) is never a tally number: {all:?}");

    // One that does not drive tally is taken off.
    let mut items = s.devices_cfg();
    items[1]["tally"] = json!(false);
    assert!(s.save(&items));
    s.sync().await;
    assert!(numbers(&r).iter().all(|(n, _)| *n < 100), "one that does not drive tally is taken off: {:?}", numbers(&r));
    // A lost switcher leaves only the other.
    items[1]["tally"] = json!(true);
    assert!(s.save(&items));
    s.sync().await;
    a.state().deaf = true;
    s.device_by_id("main").unwrap().atem().unwrap().close().await;
    s.publish();
    assert!(until(4.0, || numbers(&r).iter().all(|(n, _)| *n >= 100)).await, "a lost switcher leaves only the other: {:?}", numbers(&r));
    r.stop().await;
    assert!(r.tally().is_empty(), "stopping takes every switcher's tally away");
}

// ------------------------------------------------------------------------------------------------------------------------------ HyperDeck
#[tokio::test]
async fn a_hyperdeck_records_stops_and_says_when_it_is_refused() {
    let deck = Deck::start().await;
    let r = rig();
    r.configure(vec![dev("deck", "hyperdeck", deck.port, json!({"name": "Deck"}))]);
    r.start().await;
    let s = r.service();
    let d = s.device_by_id("deck").unwrap();
    let c = Arc::clone(d.deck().unwrap());
    assert!(until(4.0, || c.connected() && c.read(|w| !w.state.clips.is_empty() && w.state.slots.contains_key(&1))).await, "it connects and reads everything: {}", c.error());
    assert_eq!(c.read(|w| (w.state.model.clone(), w.state.status.clone(), w.state.clips.iter().map(|x| x.name.clone()).collect::<Vec<_>>(), w.state.slots[&1].seconds_left)), ("HyperDeck Studio Mini".to_owned(), "stopped".to_owned(), vec!["Take one.mov".to_owned()], 3600), "the state");
    assert!(s.deck(&d, "record"), "record is sent");
    assert!(until(4.0, || c.read(|w| w.state.status == "record")).await, "record starts a recording");
    assert!(s.deck(&d, "stop"));
    assert!(until(4.0, || c.read(|w| w.state.status == "stopped")).await, "stop ends it");
    assert!(until(4.0, || c.read(|w| w.state.clips.len() == 2)).await, "and the new clip is read");
    deck.state().refuse = 105;
    assert!(s.deck(&d, "record"));
    assert!(until(4.0, || c.read(|w| w.state.notice == relay_module_blackmagic::hyperdeck::refused(105))).await, "a refused record says why");
    assert_eq!(c.read(|w| w.state.status.clone()), "stopped", "and the deck stays stopped");
    // The deck closes the connection: the client says so and comes back by itself.
    deck.kick();
    assert!(until(4.0, || !c.connected()).await, "a closed connection is noticed");
    assert_eq!(c.error(), "The HyperDeck closed the connection", "with a sentence");
    assert!(until(6.0, || c.connected()).await, "and it reconnects by itself");
    r.stop().await;
    assert!(!c.connected(), "stopping closes it");
}

#[tokio::test]
async fn a_deck_that_stops_answering_is_dropped() {
    let deck = Deck::start().await;
    let mut timing = quick();
    timing.text_quiet = Duration::from_millis(500);
    let r = rig_with(timing, None);
    r.configure(vec![dev("deck", "hyperdeck", deck.port, json!({}))]);
    r.start().await;
    let c = Arc::clone(r.service().device_by_id("deck").unwrap().deck().unwrap());
    assert!(until(4.0, || c.connected()).await);
    // It answers nothing, and the link's pings go unanswered.
    deck.state().quiet = true;
    deck.kick();
    assert!(until(4.0, || !c.connected()).await);
    assert!(until(6.0, || !c.error().is_empty()).await, "with a reason: {}", c.error());
    r.stop().await;
}

// ------------------------------------------------------------------------------------------------------------------------------- Videohub
#[tokio::test]
async fn a_videohub_routes_labels_and_locks() {
    let hub = Hub::start().await;
    hub.state().locks.insert(1, "L".to_owned());
    let r = rig();
    r.configure(vec![dev("hub", "videohub", hub.port, json!({"name": "Router"}))]);
    r.start().await;
    let s = r.service();
    let d = s.device_by_id("hub").unwrap();
    let c = Arc::clone(d.hub().unwrap());
    assert!(until(4.0, || c.connected()).await, "it connects: {}", c.error());
    assert_eq!(c.read(|w| (w.state.model.clone(), w.state.inputs, w.state.outputs, w.state.uid.clone())), ("Blackmagic Smart Videohub 20 x 20".to_owned(), 3, 3, "aabb11".to_owned()));
    let (sent, left) = s.route(&d, &[(0, 2), (1, 0), (7, 1), (2, 9)].into_iter().collect());
    assert_eq!((sent, left), (1, 3), "an output another surface holds, and numbers out of range, are left out");
    assert!(until(4.0, || c.read(|w| w.state.routing[&0] == 2)).await, "the router took the route and said so");
    assert!(hub.seen().iter().any(|l| l == "VIDEO OUTPUT ROUTING: 0 2"), "{:?}", hub.seen());
    hub.state().nak = true;
    assert_eq!(s.route(&d, &[(2, 0)].into_iter().collect()).0, 1, "sent");
    assert!(until(4.0, || c.read(|w| w.state.notice == relay_module_blackmagic::videohub::REFUSED)).await, "a refusal is a sentence, not the router's words");
    assert!(c.send_text(&relay_module_blackmagic::videohub::lock_text(0, true)));
    assert!(until(4.0, || c.read(|w| w.state.locks.get(&0).is_some_and(|l| l == "O"))).await, "a lock Relay takes");
    // A rename on the Network page reaches the router's own label.
    hub.state().nak = false;
    let rename = r.host.using::<GearRename>(&format!("{GEAR_RENAME_PREFIX}blackmagic")).expect("offered while on");
    assert!((rename.can)("hub:vin2") && (rename.can)("hub:vout0"));
    assert!(!(rename.can)("hub:in1") && !(rename.can)("other:vin0"), "only a Videohub's own ports");
    (rename.rename)("hub:vin2", "  Slides   PC ").unwrap();
    assert!(until(4.0, || c.read(|w| w.state.input_labels[&2] == "Slides PC")).await, "the input was renamed");
    (rename.rename)("hub:vout0", "Lobby").unwrap();
    assert!(until(4.0, || c.read(|w| w.state.output_labels[&0] == "Lobby")).await, "the output was renamed");
    assert!((rename.rename)("hub:vin9", "x").is_err(), "a port that does not exist");
    assert!((rename.rename)("hub:vin0", "  ").is_err(), "an empty name");
    r.stop().await;
    assert!(r.host.using::<GearRename>(&format!("{GEAR_RENAME_PREFIX}blackmagic")).is_none(), "taken back with the module");
}

// ----------------------------------------------------------------------------------------------------------------------- a device that moved
#[tokio::test]
async fn a_switcher_that_moved_is_followed_by_its_id() {
    let calls = Arc::new(AtomicUsize::new(0));
    let c2 = Arc::clone(&calls);
    let finder = Finder {
        discover: Arc::new(move || {
            c2.fetch_add(1, Ordering::SeqCst);
            Box::pin(async {
                vec![
                    json!({"uid": "7c2e0d0a1b2c", "address": "10.0.0.77", "atem": true, "family": "atem", "addable": true, "model": "ATEM Mini Pro"}),
                    json!({"uid": "55ee", "address": "127.0.0.1", "atem": true, "family": "atem", "addable": true, "model": "ATEM 1 M/E"}),
                ]
            })
        }),
        probe: Arc::new(|| Box::pin(async { Vec::new() })),
    };
    let known = Switcher::start().await;
    let r = rig_with(quick(), Some(finder));
    // One lost for a long time that knows its id; one connected that does not.
    r.configure(vec![json!({"id": "m1", "name": "Main", "host": "10.255.255.1", "port": 9, "uid": "7c2e0d0a1b2c"}), dev("m2", "atem", known.port, json!({"name": "Spare"}))]);
    r.start().await;
    let s = r.service();
    assert!(until(4.0, || s.device_by_id("m2").is_some_and(|d| d.connected())).await, "the spare connects");
    assert!(s.refind_once().await, "a setting changed");
    let after = s.devices_cfg();
    assert_eq!(after[0]["host"], json!("10.0.0.77"), "the lost switcher follows its id to the new address");
    assert_eq!((after[1]["uid"].clone(), after[1]["model"].clone()), (json!("55ee"), json!("ATEM 1 M/E")), "the connected one learns its id and model");
    let snap = s.snapshot();
    assert!(snap["devices"][0]["refound"].as_str().unwrap().starts_with("Found again at 10.0.0.77"), "and says so: {}", snap["devices"][0]["refound"]);
    assert!(calls.load(Ordering::SeqCst) >= 1);
    r.stop().await;
}

// ----------------------------------------------------------------------------------------------------------------------------- the probe
#[tokio::test]
async fn the_probe_finds_a_switcher_that_answers_its_hello() {
    let sw = Switcher::start().await;
    let found = discovery::probe(&Net::unrouted(), &["127.0.0.1".to_owned()], sw.port, 0.5).await;
    assert_eq!(found.iter().map(|f| (f["address"].clone(), f["atem"].clone())).collect::<Vec<_>>(), [(json!("127.0.0.1"), json!(true))], "the fake switcher answers the probe");
    assert_eq!(sw.state().hellos, 1, "with one hello");
    assert!(discovery::probe(&Net::unrouted(), &[], 9910, 0.1).await.is_empty(), "no addresses, no probe");
}

// ---------------------------------------------------------------------------------------------------------------------------- the routes
async fn rig_with_devices() -> (Rig, Arc<Switcher>, Arc<Deck>, Arc<Hub>) {
    let (sw, deck, hub) = (Switcher::start().await, Deck::start().await, Hub::start().await);
    let r = rig();
    r.configure(vec![dev("main", "atem", sw.port, json!({"name": "Main"})), dev("deck", "hyperdeck", deck.port, json!({"name": "Deck"})), dev("hub", "videohub", hub.port, json!({"name": "Router"}))]);
    r.start().await;
    let s = r.service();
    assert!(until(5.0, || s.device_by_id("main").is_some_and(|d| d.connected())).await, "the switcher connects");
    sw.dump();
    assert!(until(5.0, || s.device_by_id("main").and_then(|d| d.atem().map(|c| c.state().ready)) == Some(true)).await);
    assert!(until(5.0, || s.device_by_id("deck").is_some_and(|d| d.connected()) && s.device_by_id("hub").is_some_and(|d| d.connected())).await, "the deck and the router connect");
    assert!(until(5.0, || s.device_by_id("deck").unwrap().deck().unwrap().read(|w| !w.state.clips.is_empty())).await);
    (r, sw, deck, hub)
}

fn dev_of<'a>(body: &'a Value, id: &str) -> &'a Value {
    body["devices"].as_array().unwrap().iter().find(|d| d["id"] == json!(id)).unwrap_or_else(|| panic!("{id} in {body}"))
}

#[tokio::test]
async fn the_state_and_the_switcher_controls() {
    let (r, sw, _deck, _hub) = rig_with_devices().await;
    let (st, body) = r.send(Method::GET, A, None).await;
    let main = dev_of(&body, "main");
    assert_eq!((st, main["connected"].clone(), main["product"].clone(), main["version"].clone()), (StatusCode::OK, json!(true), json!("ATEM Mini Pro"), json!("2.29")), "the state");
    assert_eq!(main["inputs"].as_array().unwrap().iter().map(|i| i["name"].clone()).collect::<Vec<_>>(), [json!("Wide"), json!("Pastor"), json!("Choir"), json!("Black")], "inputs are named: the cameras and black");
    assert_eq!(main["mix_effects"][0], json!({"me": 0, "program": 1, "preview": 2}), "each mix effect says what is on");
    assert_eq!(main["macros"], json!([{"slot": 0, "name": "Open"}]), "macros");
    assert_eq!(main["old_firmware"], json!(false), "new firmware is not flagged");
    assert_eq!((main["face"]["form"].clone(), body["drawings"]["videohub"].clone(), main["auto_drawing"].clone()), (json!("desk"), json!("Videohub"), json!("mini-pro")), "the snapshot carries the face and the drawing names");
    assert_eq!(body["connected"], json!(3));

    r.board.refuse.lock().unwrap().extend(["blackmagic.control", "blackmagic.manage"]);
    assert_eq!(r.send(Method::GET, A, None).await.0, StatusCode::OK, "a viewer can look");
    assert_eq!(r.send(Method::POST, &format!("{A}/cut"), Some(json!({"me": 0}))).await.0, StatusCode::FORBIDDEN, "a viewer cannot cut");
    assert_eq!(r.send(Method::POST, &format!("{A}/devices"), Some(json!({"host": "10.0.0.9"}))).await.0, StatusCode::FORBIDDEN, "an operator cannot add a switcher");
    assert_eq!(r.send(Method::POST, &format!("{A}/scan"), Some(json!({}))).await.0, StatusCode::FORBIDDEN, "an operator cannot scan");
    assert_eq!(r.send(Method::DELETE, &format!("{A}/devices/main"), None).await.0, StatusCode::FORBIDDEN, "an operator cannot remove a switcher");
    r.board.refuse.lock().unwrap().clear();

    let post = |path: &str, body: Value| {
        let path = format!("{A}/{path}");
        let r = &r;
        async move { r.send(Method::POST, &path, Some(body)).await }
    };
    assert_eq!(post("cut", json!({"me": 0})).await.0, StatusCode::OK, "an operator cuts the first switcher with no device named");
    assert!(until(4.0, || sw.got("DCut", &[0, 0, 0, 0])).await, "the cut was sent");
    assert_eq!(post("auto", json!({"device": "main", "me": 0})).await.0, StatusCode::OK, "auto");
    assert!(until(4.0, || sw.got("DAut", &[0, 0, 0, 0])).await, "auto was sent for that mix effect");
    assert_eq!(post("cut", json!({"device": "nope", "me": 0})).await.0, StatusCode::NOT_FOUND, "a switcher that is not in the list");
    assert_eq!(post("cut", json!({"device": "deck", "me": 0})).await.0, StatusCode::NOT_FOUND, "a device of another kind is not a switcher");
    assert_eq!(post("cut", json!({"me": 5})).await.0, StatusCode::BAD_REQUEST, "a mix effect that does not exist");
    assert_eq!(post("fade-to-black", json!({"me": 0})).await.0, StatusCode::OK, "fade to black");
    assert!(until(4.0, || sw.got("FtbA", &[0, 0, 0, 0])).await);
    assert_eq!(post("program", json!({"me": 0, "source": 2})).await.0, StatusCode::OK, "program");
    assert!(until(4.0, || sw.got("CPgI", &[0, 0, 0, 2])).await, "sent");
    assert_eq!(post("preview", json!({"me": 0, "source": 1})).await.0, StatusCode::OK, "preview");
    assert_eq!(post("preview", json!({"me": 0, "source": "x"})).await.0, StatusCode::BAD_REQUEST, "a source that is not a number");
    assert_eq!(post("downstream-key", json!({"keyer": 1, "action": "on"})).await.0, StatusCode::OK, "a downstream key goes on air");
    assert!(until(4.0, || sw.got("CDsL", &[1, 1, 0, 0])).await, "sent as on air");
    assert_eq!(post("downstream-key", json!({"keyer": 0, "action": "auto"})).await.0, StatusCode::OK, "a downstream key mixes");
    assert!(until(4.0, || sw.got("DDsA", &[0, 0, 0, 0])).await, "sent as auto for this version (flag, then the keyer)");
    assert_eq!(post("downstream-key", json!({"keyer": 9, "action": "on"})).await.0, StatusCode::BAD_REQUEST, "a key that does not exist");
    assert_eq!(post("macro", json!({"slot": 0, "action": "run"})).await.0, StatusCode::OK, "a macro runs");
    assert!(until(4.0, || sw.got("MAct", &[0, 0, 0, 0])).await);
    assert_eq!(post("macro", json!({"action": "stop"})).await.0, StatusCode::OK, "a macro stops");
    assert_eq!(post("macro", json!({"action": "explode"})).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(r.send(Method::POST, &format!("{A}/cut"), Some(json!([1]))).await.0, StatusCode::UNPROCESSABLE_ENTITY, "a body that is not an object");
    let notes = r.notes();
    for want in ["blackmagic.cut", "blackmagic.auto", "blackmagic.fade_to_black", "blackmagic.program", "blackmagic.preview", "blackmagic.downstream_key", "blackmagic.macro"] {
        assert!(notes.contains(&want.to_owned()), "{want} is in the audit log: {notes:?}");
    }

    // A switcher that is down says so.
    sw.state().deaf = true;
    let main = r.service().device_by_id("main").unwrap();
    main.atem().unwrap().close().await;
    let (st, body) = post("cut", json!({"me": 0})).await;
    assert_eq!((st, body["error"].as_str().unwrap().contains("not connected")), (StatusCode::CONFLICT, true), "with no switcher a cut says so");
    r.stop().await;
}

#[tokio::test]
async fn adding_editing_and_removing_devices() {
    let (r, _sw, _deck, _hub) = rig_with_devices().await;
    let (st, body) = r.send(Method::POST, &format!("{A}/devices"), Some(json!({"name": "Overflow", "host": "10.0.0.6", "uid": "abc", "model": "ATEM"}))).await;
    assert_eq!((st, body["devices"].as_array().unwrap().len()), (StatusCode::OK, 4), "a second switcher is added");
    let over = body["devices"][3].clone();
    assert_eq!((over["name"].clone(), over["tally_offset"].clone(), over["uid"].clone(), over["port"].clone()), (json!("Overflow"), json!(100), json!("abc"), json!(9910)), "it gets the next hundred for tally, and keeps its id");
    assert_eq!(r.send(Method::POST, &format!("{A}/devices"), Some(json!({"host": "10.0.0.6"}))).await.0, StatusCode::CONFLICT, "the same switcher twice is refused");
    assert_eq!(r.send(Method::POST, &format!("{A}/devices"), Some(json!({}))).await.0, StatusCode::BAD_REQUEST, "an address is needed");
    assert_eq!(r.send(Method::POST, &format!("{A}/devices"), Some(json!({"host": "no spaces/please"}))).await.0, StatusCode::BAD_REQUEST, "a bad address is a 400");
    assert_eq!(r.send(Method::POST, &format!("{A}/devices"), Some(json!({"host": "10.0.0.8", "port": 0}))).await.0, StatusCode::BAD_REQUEST, "a bad port is a 400");
    assert_eq!(r.send(Method::POST, &format!("{A}/devices"), Some(json!({"host": "10.0.0.8", "kind": "toaster"}))).await.0, StatusCode::BAD_REQUEST, "a kind that does not exist");
    let (_, body) = r.send(Method::POST, &format!("{A}/devices"), Some(json!({"host": "10.0.0.50", "kind": "hyperdeck"}))).await;
    assert_eq!((dev_of(&body, body["devices"][4]["id"].as_str().unwrap())["name"].clone(), body["devices"][4]["port"].clone()), (json!("HyperDeck 2"), json!(9993)), "a second deck is numbered and on its own port");
    let id = over["id"].as_str().unwrap();
    let (st, body) = r.send(Method::PUT, &format!("{A}/devices/{id}"), Some(json!({"name": "Overflow room", "tally": false, "tally_offset": 200}))).await;
    let edited = dev_of(&body, id);
    assert_eq!((st, edited["name"].clone(), edited["tally"].clone(), edited["tally_offset"].clone()), (StatusCode::OK, json!("Overflow room"), json!(false), json!(200)), "edited");
    let kept = r.service().device_by_id(id).unwrap();
    r.send(Method::PUT, &format!("{A}/devices/{id}"), Some(json!({"name": "Overflow again"}))).await;
    assert!(Arc::ptr_eq(&kept, &r.service().device_by_id(id).unwrap()), "a name-only edit keeps the connection");
    for (bad, what) in [(json!({"tally_offset": -1}), "a bad first camera"), (json!({"enabled": "yes"}), "a flag that is not true or false"), (json!({"name": " "}), "an empty name"), (json!({"drawing": "photo"}), "a drawing that is not in the list"), (json!({"place": "roof"}), "a place that is not one"), (json!({"port": 70000}), "a port out of range"), (json!({"host": ""}), "no address")] {
        assert_eq!(r.send(Method::PUT, &format!("{A}/devices/{id}"), Some(bad)).await.0, StatusCode::BAD_REQUEST, "{what} is a 400");
    }
    assert_eq!(r.send(Method::PUT, &format!("{A}/devices/nope"), Some(json!({}))).await.0, StatusCode::NOT_FOUND, "editing one that is not there");
    let (_, body) = r.send(Method::PUT, &format!("{A}/devices/{id}"), Some(json!({"enabled": false}))).await;
    assert_eq!(dev_of(&body, id)["enabled"], json!(false), "and it says so");
    assert!(r.service().device_by_id(id).unwrap().client.is_none(), "switching one off drops its connection");
    let (st, body) = r.send(Method::DELETE, &format!("{A}/devices/{id}"), None).await;
    assert_eq!((st, body["devices"].as_array().unwrap().iter().any(|d| d["id"] == json!(id))), (StatusCode::OK, false), "removed");
    assert_eq!(r.send(Method::DELETE, &format!("{A}/devices/{id}"), None).await.0, StatusCode::NOT_FOUND, "removing one that is not there");
    let saved = r.store.0.lock().unwrap().get("blackmagic").cloned().unwrap();
    assert_eq!(saved["devices"][0]["name"], json!("Main"), "the identity is saved in config.json, where Python reads it");
    r.stop().await;
}

#[tokio::test]
async fn the_rack_notes_order_and_cables() {
    let (r, _sw, _deck, _hub) = rig_with_devices().await;
    let ids = |b: &Value| b["devices"].as_array().unwrap().iter().map(|d| d["id"].as_str().unwrap().to_owned()).collect::<Vec<_>>();
    let (_, body) = r.send(Method::GET, A, None).await;
    assert_eq!((dev_of(&body, "hub")["notes"].clone(), dev_of(&body, "hub")["drawing"].clone(), dev_of(&body, "hub")["place"].clone()), (json!({}), json!(""), json!("")), "a device has no notes, drawing or place until set");
    let (st, body) = r.send(Method::POST, &format!("{A}/notes"), Some(json!({"device": "hub", "port": "in3", "text": "Cam 3 tie line"}))).await;
    assert_eq!((st, dev_of(&body, "hub")["notes"].clone()), (StatusCode::OK, json!({"in3": "Cam 3 tie line"})), "a note is kept on its connector");
    assert_eq!(r.send(Method::POST, &format!("{A}/notes"), Some(json!({"device": "nope", "port": "in1", "text": "x"}))).await.0, StatusCode::NOT_FOUND, "a note on a device that is not there");
    assert_eq!(r.send(Method::POST, &format!("{A}/notes"), Some(json!({"device": "hub", "port": "IN 1!", "text": "x"}))).await.0, StatusCode::BAD_REQUEST, "a connector id that is not one");
    assert_eq!(r.send(Method::POST, &format!("{A}/notes"), Some(json!({"device": "hub", "port": "in1", "text": "x".repeat(301)}))).await.0, StatusCode::BAD_REQUEST, "a note that is too long");
    let (_, body) = r.send(Method::POST, &format!("{A}/notes"), Some(json!({"device": "hub", "port": "in3", "text": "  "}))).await;
    assert_eq!(dev_of(&body, "hub")["notes"], json!({}), "an empty note removes it");

    let (st, body) = r.send(Method::POST, &format!("{A}/order"), Some(json!({"ids": ["hub", "deck", "main"]}))).await;
    assert_eq!((st, ids(&body)), (StatusCode::OK, vec!["hub".to_owned(), "deck".to_owned(), "main".to_owned()]), "the rack order is saved");
    assert_eq!(r.send(Method::POST, &format!("{A}/order"), Some(json!({"ids": ["main"]}))).await.0, StatusCode::BAD_REQUEST, "an order that leaves one out is refused");
    assert_eq!(r.send(Method::POST, &format!("{A}/order"), Some(json!({"ids": ["main", "main", "deck"]}))).await.0, StatusCode::BAD_REQUEST, "an order that names one twice is refused");

    let (st, body) = r.send(Method::POST, &format!("{A}/cables"), Some(json!({"a": ["hub", "out1"], "b": ["main", "in1"]}))).await;
    assert_eq!((st, body["cables"][0]["a"].clone(), body["cables"][0]["b"].clone()), (StatusCode::OK, json!(["hub", "out1"]), json!(["main", "in1"])), "a cable is added");
    let cable = body["cables"][0]["id"].as_str().unwrap().to_owned();
    assert_eq!(r.send(Method::POST, &format!("{A}/cables"), Some(json!({"a": ["main", "in1"], "b": ["hub", "out1"]}))).await.0, StatusCode::CONFLICT, "the same cable the other way round is refused");
    assert_eq!(r.send(Method::POST, &format!("{A}/cables"), Some(json!({"a": ["nope", "out1"], "b": ["main", "in2"]}))).await.0, StatusCode::BAD_REQUEST, "a cable to a device that is not there is refused");
    assert_eq!(r.send(Method::POST, &format!("{A}/cables"), Some(json!({"a": ["main", "in2"], "b": ["main", "in2"]}))).await.0, StatusCode::BAD_REQUEST, "a cable from a connector to itself is refused");
    let (_, body) = r.send(Method::PUT, &format!("{A}/devices/hub"), Some(json!({"drawing": "videohub", "place": "shelf"}))).await;
    assert_eq!((dev_of(&body, "hub")["place"].clone(), body["cables"].as_array().unwrap().len()), (json!("shelf"), 1), "drawing and place are saved, and cables survive an edit");
    let (st, body) = r.send(Method::DELETE, &format!("{A}/cables/{cable}"), None).await;
    assert_eq!((st, body["cables"].clone()), (StatusCode::OK, json!([])), "a cable is removed");
    assert_eq!(r.send(Method::DELETE, &format!("{A}/cables/{cable}"), None).await.0, StatusCode::NOT_FOUND, "removing it again");
    r.send(Method::POST, &format!("{A}/cables"), Some(json!({"a": ["hub", "out2"], "b": ["main", "in2"]}))).await;
    let (_, body) = r.send(Method::DELETE, &format!("{A}/devices/hub"), None).await;
    assert_eq!(body["cables"], json!([]), "removing a device drops its cables");
    r.stop().await;
}

#[tokio::test]
async fn a_scan_asks_mdns_and_the_probe_only_when_told() {
    let calls = Arc::new(std::sync::Mutex::new(Vec::<&'static str>::new()));
    let (c1, c2) = (Arc::clone(&calls), Arc::clone(&calls));
    let finder = Finder {
        discover: Arc::new(move || {
            c1.lock().unwrap().push("mdns");
            Box::pin(async {
                vec![
                    json!({"name": "ATEM Mini", "model": "ATEM Mini", "family": "atem", "kind": "ATEM switcher", "atem": true, "service": "_blackmagic._tcp", "host": "m.local", "address": "10.0.0.5", "port": 9910, "uid": "", "firmware": ""}),
                    json!({"name": "Deck", "model": "", "family": "hyperdeck", "kind": "HyperDeck recorder", "atem": false, "service": "_hyperdeck_ctrl._tcp", "host": "", "address": "10.0.0.50", "port": 9993, "uid": "", "firmware": ""}),
                ]
            })
        }),
        probe: Arc::new(move || {
            c2.lock().unwrap().push("probe");
            Box::pin(async { vec![json!({"name": "ATEM at 10.0.0.5", "address": "10.0.0.5", "atem": true, "family": "atem", "uid": ""}), json!({"name": "ATEM at 10.0.0.60", "address": "10.0.0.60", "atem": true, "family": "atem", "uid": ""})] })
        }),
    };
    let r = rig_with(quick(), Some(finder));
    r.configure(vec![json!({"id": "main", "name": "Main", "host": "10.0.0.5", "port": 9, "enabled": false})]);
    r.start().await;
    let (st, body) = r.send(Method::POST, &format!("{A}/scan"), Some(json!({}))).await;
    assert_eq!((st, calls.lock().unwrap().clone(), body["found"].as_array().unwrap().len()), (StatusCode::OK, vec!["mdns"], 2), "a scan asks mDNS only");
    assert_eq!(body["found"].as_array().unwrap().iter().map(|f| f["added"].clone()).collect::<Vec<_>>(), [json!("main"), Value::Null], "one already in the list is marked");
    calls.lock().unwrap().clear();
    let (_, body) = r.send(Method::POST, &format!("{A}/scan"), Some(json!({"probe": true}))).await;
    assert_eq!((calls.lock().unwrap().clone(), body["found"].as_array().unwrap().iter().map(|f| f["address"].as_str().unwrap().to_owned()).collect::<Vec<_>>()), (vec!["mdns", "probe"], vec!["10.0.0.5".to_owned(), "10.0.0.50".to_owned(), "10.0.0.60".to_owned()]), "with the probe, both, and an address mDNS found is not listed twice");
    assert_eq!(r.send(Method::POST, &format!("{A}/scan"), None).await.0, StatusCode::OK, "a scan needs no body");
    r.stop().await;
}

#[tokio::test]
async fn the_hyperdeck_routes() {
    let (r, _sw, deck, _hub) = rig_with_devices().await;
    let (st, _) = r.send(Method::POST, &format!("{A}/hyperdeck/record"), Some(json!({"device": "deck"}))).await;
    assert_eq!(st, StatusCode::OK, "record");
    assert!(until(4.0, || deck.seen("record")).await, "sent to the deck");
    assert!(until(4.0, || r.service().device_by_id("deck").unwrap().deck().unwrap().read(|w| w.state.status == "record")).await);
    let (_, body) = r.send(Method::GET, A, None).await;
    let d = dev_of(&body, "deck");
    assert_eq!((d["hyperdeck"]["status"].clone(), d["product"].clone(), d["hyperdeck"]["slots"][0]["seconds_left"].clone(), d["auto_drawing"].clone()), (json!("record"), json!("HyperDeck Studio Mini"), json!(3600), json!("hyperdeck-studio")), "the page sees it recording");
    assert_eq!(r.send(Method::POST, &format!("{A}/hyperdeck/stop"), Some(json!({"device": "deck"}))).await.0, StatusCode::OK, "stop");
    assert_eq!(r.send(Method::POST, &format!("{A}/hyperdeck/play"), Some(json!({"device": "deck"}))).await.0, StatusCode::OK, "play");
    assert!(until(4.0, || deck.seen("play") && deck.seen("stop")).await);
    assert_eq!(r.send(Method::POST, &format!("{A}/hyperdeck/rewind"), Some(json!({"device": "deck"}))).await.0, StatusCode::NOT_FOUND, "only record, stop and play");
    assert_eq!(r.send(Method::POST, &format!("{A}/hyperdeck/record"), Some(json!({"device": "main"}))).await.0, StatusCode::NOT_FOUND, "a switcher is not a deck");
    assert_eq!(r.send(Method::POST, &format!("{A}/hyperdeck/record"), Some(json!({}))).await.0, StatusCode::NOT_FOUND, "a deck must be named");
    let notes = r.notes();
    assert!(notes.contains(&"blackmagic.hyperdeck_record".to_owned()) && notes.contains(&"blackmagic.hyperdeck_play".to_owned()), "{notes:?}");
    r.stop().await;
}

#[tokio::test]
async fn the_videohub_routes_labels_locks_and_presets() {
    let (r, _sw, _deck, hub) = rig_with_devices().await;
    hub.state().locks.insert(2, "L".to_owned());
    let c = Arc::clone(r.service().device_by_id("hub").unwrap().hub().unwrap());
    // Labels and locks held by other surfaces arrive as blocks: say so.
    hub.state().locks.insert(2, "L".to_owned());
    c.send_text("VIDEO OUTPUT LOCKS:\n2 L\n\n");
    assert!(until(4.0, || c.read(|w| !w.can_route(2))).await, "the router reports another surface's lock");
    let (_, body) = r.send(Method::GET, A, None).await;
    let h = dev_of(&body, "hub");
    assert_eq!((h["product"].clone(), h["videohub"]["inputs"].as_array().unwrap().len(), h["videohub"]["outputs"][2]["lock"].clone(), h["videohub"]["outputs"][1]["input"].clone(), h["auto_drawing"].clone()), (json!("Blackmagic Smart Videohub 20 x 20"), 3, json!("L"), json!(1), json!("videohub")), "the state");

    let post = |path: &str, body: Value| {
        let path = format!("{A}/videohub/{path}");
        let r = &r;
        async move { r.send(Method::POST, &path, Some(body)).await }
    };
    assert_eq!(post("route", json!({"device": "hub", "output": 0, "input": 2})).await.0, StatusCode::OK, "a route is sent");
    assert!(until(4.0, || hub.seen().iter().any(|l| l == "VIDEO OUTPUT ROUTING: 0 2")).await, "the router got it: {:?}", hub.seen());
    assert!(until(4.0, || c.read(|w| w.state.routing[&0] == 2)).await, "and reports it");
    assert_eq!(post("route", json!({"device": "hub", "output": 9, "input": 0})).await.0, StatusCode::BAD_REQUEST, "an output that does not exist");
    assert_eq!(post("route", json!({"device": "hub", "output": 0, "input": "a"})).await.0, StatusCode::BAD_REQUEST, "an input that is not a number");
    let (st, body) = post("route", json!({"device": "hub", "output": 2, "input": 0})).await;
    assert_eq!((st, body["error"].clone()), (StatusCode::CONFLICT, json!("Another control surface has locked that output.")), "another surface's lock is respected");
    assert_eq!(post("route", json!({"output": 0, "input": 0})).await.0, StatusCode::NOT_FOUND, "a Videohub must be named");

    let (st, _) = post("labels", json!({"device": "hub", "kind": "input", "labels": {"2": "  Slides   PC "}})).await;
    assert_eq!(st, StatusCode::OK, "a label is sent");
    assert!(until(4.0, || c.read(|w| w.state.input_labels[&2] == "Slides PC")).await, "the router renamed it and said so");
    assert_eq!(post("labels", json!({"device": "hub", "kind": "input", "labels": {"9": "x"}})).await.0, StatusCode::BAD_REQUEST, "a port that does not exist");
    assert_eq!(post("labels", json!({"device": "hub", "kind": "input", "labels": {"0": "  "}})).await.0, StatusCode::BAD_REQUEST, "an empty name");
    assert_eq!(post("labels", json!({"device": "hub", "kind": "audio", "labels": {"0": "x"}})).await.0, StatusCode::BAD_REQUEST, "a kind that is not one");
    assert_eq!(post("labels", json!({"device": "hub", "kind": "input", "labels": {}})).await.0, StatusCode::BAD_REQUEST, "nothing to change");

    assert_eq!(post("lock", json!({"device": "hub", "output": 0, "action": "lock"})).await.0, StatusCode::OK, "an output is locked");
    assert!(until(4.0, || c.read(|w| w.state.locks.get(&0).is_some_and(|l| l == "O"))).await, "the router says Relay holds it");
    assert_eq!(post("lock", json!({"device": "hub", "output": 0, "action": "unlock"})).await.0, StatusCode::OK, "and unlocked");
    let (st, body) = post("lock", json!({"device": "hub", "output": 2, "action": "unlock"})).await;
    assert_eq!((st, body["error"].clone()), (StatusCode::CONFLICT, json!("Another control surface holds that lock. Release it there.")), "another surface's lock is not forced open");
    assert_eq!(post("lock", json!({"device": "hub", "output": 0, "action": "jiggle"})).await.0, StatusCode::BAD_REQUEST);

    // Presets: saved from what the router routes now, recalled, replaced by name and deleted.
    let (st, body) = post("presets", json!({"device": "hub", "name": " Sunday   morning "})).await;
    assert_eq!((st, dev_of(&body, "hub")["presets"].as_array().unwrap().iter().map(|p| p["name"].clone()).collect::<Vec<_>>()), (StatusCode::OK, vec![json!("Sunday morning")]), "a preset is saved");
    let preset = dev_of(&body, "hub")["presets"][0]["id"].as_str().unwrap().to_owned();
    assert_eq!(dev_of(&body, "hub")["presets"][0]["outputs"], json!(3), "a preset says how many outputs it holds");
    assert_eq!(post("presets", json!({"device": "hub", "name": ""})).await.0, StatusCode::BAD_REQUEST, "a preset needs a name");
    post("route", json!({"device": "hub", "output": 1, "input": 0})).await;
    assert!(until(4.0, || c.read(|w| w.state.routing[&1] == 0)).await);
    let (_, body) = post("presets", json!({"device": "hub", "name": "sunday MORNING"})).await;
    assert_eq!((dev_of(&body, "hub")["presets"].as_array().unwrap().len(), dev_of(&body, "hub")["presets"][0]["id"].clone()), (1, json!(preset)), "a second save of the same name replaces it and keeps its id");
    post("route", json!({"device": "hub", "output": 1, "input": 2})).await;
    assert!(until(4.0, || c.read(|w| w.state.routing[&1] == 2)).await);
    let (st, body) = post("presets/apply", json!({"device": "hub", "preset": preset})).await;
    assert_eq!((st, body["ok"].clone(), body["sent"].clone(), body["left_out"].clone()), (StatusCode::OK, json!(true), json!(2), json!(1)), "a preset is recalled: the locked output is left out");
    assert!(until(4.0, || c.read(|w| w.state.routing[&1] == 0)).await, "the router follows the preset");
    assert_eq!(post("presets/apply", json!({"device": "hub", "preset": "nope"})).await.0, StatusCode::NOT_FOUND, "a preset that is not saved");
    let (st, _) = r.send(Method::DELETE, &format!("{A}/videohub/presets/hub/nope"), None).await;
    assert_eq!(st, StatusCode::NOT_FOUND, "deleting one that is not saved");
    let (st, body) = r.send(Method::DELETE, &format!("{A}/videohub/presets/hub/{preset}"), None).await;
    assert_eq!((st, dev_of(&body, "hub")["presets"].clone()), (StatusCode::OK, json!([])), "a preset is deleted");
    let saved = r.store.0.lock().unwrap().get("blackmagic").cloned().unwrap();
    assert_eq!(saved["devices"][2]["presets"], json!([]));
    let notes = r.notes();
    for want in ["blackmagic.videohub_route", "blackmagic.videohub_labels", "blackmagic.videohub_lock", "blackmagic.videohub_preset_save", "blackmagic.videohub_preset", "blackmagic.videohub_preset_delete"] {
        assert!(notes.contains(&want.to_owned()), "{want} is in the audit log: {notes:?}");
    }
    r.stop().await;
}

// ------------------------------------------------------------------------------------------------------------- health, the gear feed, off
#[tokio::test]
async fn health_counts_every_kind_and_the_gear_feed_follows_the_module() {
    let (sw, deck) = (Switcher::start().await, Deck::start().await);
    let r = rig();
    assert_eq!(r.module.health().state, HealthState::Warn, "nothing set up");
    assert_eq!(r.module.health().detail, "Not set up: add a device");
    r.configure(vec![dev("main", "atem", sw.port, json!({"name": "Main", "host": "127.0.0.1"})), dev("deck", "hyperdeck", deck.port, json!({"name": "Deck"})), dev("gone", "videohub", 9, json!({"name": "Gone", "host": "127.0.0.1", "enabled": false, "model": "Videohub"}))]);
    assert!(r.host.using::<GearFeed>(GEAR_BLACKMAGIC).is_none(), "nothing is offered while off");
    r.start().await;
    let s = r.service();
    assert_eq!(r.module.health().state, HealthState::Warn, "connecting is a warning, not an error");
    assert!(until(5.0, || s.device_by_id("main").is_some_and(|d| d.connected()) && s.device_by_id("deck").is_some_and(|d| d.connected())).await);
    assert_eq!((r.module.health().state, r.module.health().detail.as_ref()), (HealthState::Ok, "All 2 devices connected"), "all up (a device that is switched off is not counted)");
    sw.dump();
    assert!(until(5.0, || s.device_by_id("main").unwrap().atem().unwrap().state().ready).await);
    let feed = r.host.using::<GearFeed>(GEAR_BLACKMAGIC).expect("offered while on");
    let list = (feed.0)().unwrap();
    let devs = list["devices"].as_array().unwrap();
    assert_eq!(devs.iter().map(|d| (d["ip"].clone(), d["name"].clone(), d["tags"].clone())).collect::<Vec<_>>().len(), 3, "every device with an address is on the network map: {list}");
    assert_eq!(devs[0], json!({"ip": "127.0.0.1", "name": "Main", "kind": "av", "tags": ["ATEM"], "offline": false}));
    assert_eq!(list["ports"].as_array().unwrap().len(), 2, "the connectors of each connected device: {list}");
    assert!(list["ports"][0]["items"].as_array().unwrap().iter().any(|p| p["key"] == json!("in1") && p["kind"] == json!("hdmi") && p["direction"] == json!("in")), "{list}");
    assert_eq!(list["channels"].as_array().unwrap().len(), 1, "the switcher's inputs are video channels; a deck has none");
    // A deck that goes away.
    deck.kick();
    s.device_by_id("deck").unwrap().deck().unwrap().close().await;
    assert!(r.module.health().state != HealthState::Ok, "one down is not all up");
    r.stop().await;
    assert!(r.host.using::<GearFeed>(GEAR_BLACKMAGIC).is_none(), "the feed goes with the module");
    assert!(r.tally().is_empty());
}

#[tokio::test]
async fn nothing_is_opened_for_a_device_that_is_off_or_has_no_address() {
    let r = rig();
    r.configure(vec![json!({"id": "a", "name": "Off", "host": "127.0.0.1", "port": 9, "enabled": false}), json!({"id": "b", "name": "Empty", "host": ""})]);
    r.start().await;
    let s = r.service();
    assert!(s.device_list().iter().all(|(_, d)| d.client.is_none()), "no client for either");
    let (_, body) = r.send(Method::GET, A, None).await;
    assert_eq!((body["configured"].clone(), body["connected"].clone()), (json!(true), json!(0)), "an address is saved (a switched-off device still counts), nothing connected");
    assert_eq!(r.module.health().detail, "Not set up: add a device");
    r.stop().await;
}

#[tokio::test]
async fn the_health_and_the_connection_test_name_each_device_and_a_new_port_reconnects_them() {
    let sw = Switcher::start().await;
    let r = rig();
    r.configure(vec![dev("main", "atem", sw.port, json!({"name": "Main"}))]);
    r.start().await;
    assert_eq!(Module::health(&*r.module).detail, "Main: connecting");
    assert_eq!(r.module.test().await, json!({"ok": false, "detail": "Main: not connected yet."}));
    let s = r.service();
    assert!(until(4.0, || s.device_by_id("main").is_some_and(|d| d.connected())).await);
    sw.dump();
    assert!(until(4.0, || s.live()[0]["product"] == json!("ATEM Mini Pro")).await);
    assert_eq!((Module::health(&*r.module).state, Module::health(&*r.module).detail.as_ref()), (HealthState::Ok, "Connected to ATEM Mini Pro"));
    assert_eq!(r.module.test().await, json!({"ok": true, "detail": "Main: connected to ATEM Mini Pro."}));
    let hellos = sw.state().hellos;
    r.module.network_changed();
    assert!(until(4.0, || sw.state().hellos > hellos).await, "it says hello again");
    sw.state().deaf = true;
    assert!(until(8.0, || s.live()[0]["error"].as_str().is_some_and(|e| !e.is_empty())).await);
    let error = s.live()[0]["error"].as_str().unwrap().to_owned();
    let detail = Module::health(&*r.module).detail.into_owned();
    assert!(detail.starts_with("Main: ") && detail.len() > 6, "{detail}");
    assert!(error.len() > 1);
    r.module.stop().await;
}

/// TEST-05: a save the store refused is never answered as saved, and changes nothing.
#[tokio::test]
async fn a_refused_save_is_not_reported_as_saved() {
    let r = rig();
    let before = r.store.all();
    r.store.refuse_next_write();
    let (code, said) = r.send(Method::POST, &format!("{A}/devices"), Some(serde_json::json!({"host": "10.0.0.6"}))).await;
    r.store.assert_refused(&before, code, &said);
    assert!(said.to_string().contains("could not be saved"), "{said}");
}

/// TEST-05 for the other routes that save: a device changed or removed, the rack's order, a note, cables and presets.
#[tokio::test]
async fn every_write_route_says_when_it_could_not_save() {
    let (r, _sw, _deck, _hub) = rig_with_devices().await;
    let preset = serde_json::json!({"device": "hub", "name": "Sunday"});
    let cabled = serde_json::json!({"a": ["hub", "out1"], "b": ["main", "in1"]});
    // Something to remove: a cable and a preset.
    let (_, body) = r.send(Method::POST, &format!("{A}/cables"), Some(cabled)).await;
    let cable = body["cables"][0]["id"].as_str().unwrap().to_owned();
    let (status, _) = r.send(Method::POST, &format!("{A}/videohub/presets"), Some(preset)).await;
    assert_eq!(status, StatusCode::OK);
    let kept = r.store.get("blackmagic")["devices"].as_array().unwrap().iter().find(|d| d["id"] == "hub").unwrap()["presets"][0]["id"].as_str().unwrap().to_owned();
    for (method, uri, body) in [
        ("PUT", format!("{A}/devices/hub"), serde_json::json!({"place": "shelf"})),
        ("DELETE", format!("{A}/devices/hub"), serde_json::json!({})),
        ("POST", format!("{A}/order"), serde_json::json!({"ids": ["hub", "deck", "main"]})),
        ("POST", format!("{A}/notes"), serde_json::json!({"device": "hub", "port": "in3", "text": "Cam 3"})),
        ("POST", format!("{A}/cables"), serde_json::json!({"a": ["hub", "out2"], "b": ["main", "in2"]})),
        ("DELETE", format!("{A}/cables/{cable}"), serde_json::json!({})),
        ("POST", format!("{A}/videohub/presets"), serde_json::json!({"device": "hub", "name": "Evening"})),
        ("DELETE", format!("{A}/videohub/presets/hub/{kept}"), serde_json::json!({})),
    ] {
        let said = r.store.refuses(relay_core::Module::routes(&*r.module), method, &uri, &body).await;
        assert!(said.contains("The settings could not be saved."), "{method} {uri}: {said}");
    }
    r.stop().await;
}

/// Audit test 24: two switchers added at once are both in the list.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_saves_at_once_both_stick() {
    let r = rig();
    let add = |last: u8| ("POST", format!("{A}/devices"), serde_json::json!({"host": format!("10.0.0.{last}")}));
    // One round: a request queued behind the other leaves it to wait out every read alone.
    let answers = r.store.at_once(relay_core::Module::routes(&*r.module), add(6), add(7)).await;
    assert_eq!(answers, [200, 200]);
    let saved = r.store.get("blackmagic");
    assert_eq!(saved["devices"].as_array().map(Vec::len), Some(2), "{saved}");
}
