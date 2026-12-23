#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! The Blackmagic wire formats and settings, with no network (`tests/test_blackmagic.py` and `tests/test_blackmagic_text.py` ported): ATEM packets and
//! commands, the HyperDeck and Videohub text protocols read from bytes cut anywhere, the settings as Python cleaned them, and the mDNS answers real switchers
//! sent.

mod fake;

use std::collections::BTreeSet;

use fake::*;
use relay_module_blackmagic::atem as p;
use relay_module_blackmagic::discovery;
use relay_module_blackmagic::hyperdeck::{self, DeckWire};
use relay_module_blackmagic::settings::{self, clean_cables, clean_config, clean_label, clean_notes, clean_presets, clean_settings, overlaps, version_text};
use relay_module_blackmagic::textlink::{Flags, Wire};
use relay_module_blackmagic::videohub::{self, HubWire};
use serde_json::json;

// ----------------------------------------------------------------------------------------------------------------------------- ATEM
#[test]
fn packets_and_commands() {
    let raw = p::packet(p::ACK_REQUEST, 0x1234, 0, 0, 7, &p::cut(0));
    let head = p::parse_header(&raw).unwrap();
    assert_eq!((head.flags, head.session, head.id, head.payload), (p::ACK_REQUEST, 0x1234, 7, p::cut(0)), "a packet round-trips");
    assert_eq!((p::HELLO.len(), p::parse_header(&p::HELLO).unwrap().flags), (20, p::NEW_SESSION), "the hello is a 20-byte new-session packet");
    assert!(p::parse_header(&raw[..raw.len() - 1]).is_err(), "a short packet is refused");
    let two = [p::cut(1), p::macro_run(3)].concat();
    assert_eq!(p::split_commands(&two).iter().map(|c| c.0.as_str()).collect::<Vec<_>>(), ["DCut", "MAct"], "commands split");
    let bad = [two.clone(), b"\x00\x02xxxxxxxx".to_vec()].concat();
    assert_eq!(p::split_commands(&bad), p::split_commands(&two), "a bad command length ends the list");
    assert_eq!(p::split_commands(&p::macro_run(3))[0].1, [0, 3, 0, 0], "a macro run is slot, action");
    assert_eq!(p::split_commands(&p::macro_stop())[0].1[..2], [0xFF, 0xFF], "stop addresses no slot");
    assert_eq!(p::split_commands(&p::set_program(1, 4))[0].1, [1, 0, 0, 4], "set program is me, source");
    assert_eq!(p::split_commands(&p::downstream_auto(1, 0))[0].1[0], 1, "old auto key has the keyer first");
    assert_eq!(p::split_commands(&p::downstream_auto(1, p::V8_0_1))[0].1[..2], [0, 1], "new auto key has a flag then the keyer");
    assert_eq!(p::split_commands(&p::downstream_on_air(1, true))[0].1, [1, 1, 0, 0]);
    let inp = p::parse_input(&input_cmd(2, "Pastor", "PAS")[8..]).unwrap();
    assert_eq!((inp.id, inp.long.as_str(), inp.short.as_str()), (2, "Pastor", "PAS"), "input parse");
    let tally = p::parse_tally(&tally_cmd(&[(1, 1), (2, 2), (3, 3)])[8..]).unwrap();
    assert_eq!(tally.into_iter().collect::<Vec<_>>(), [(1, (true, false)), (2, (false, true)), (3, (true, true))], "tally parse");
    assert!(p::parse_tally(&[0, 5]).is_err(), "a tally that lies about its count is refused");
    let mut m = vec![0, 2, 1, 0, 0, 5, 0, 0];
    m.extend(b"Hello");
    let mac = p::parse_macro(&m).unwrap();
    assert_eq!((mac.slot, mac.used, mac.name.as_str()), (2, true, "Hello"), "macro parse");
    assert_eq!(p::parse_topology(&[2, 20, 4, 3]).unwrap(), (2, 4), "topology");
    assert_eq!(version_text(p::V8_0_1), "2.29", "a protocol version reads as major.minor");
    assert_eq!(version_text(0), "");
}

// ------------------------------------------------------------------------------------------------------------------------------ settings
#[test]
fn the_old_single_address_and_the_list_of_devices() {
    let one = clean_settings(&json!({"host": " 10.0.0.5 ", "port": 9910}));
    assert_eq!(
        one,
        json!({"devices": [{"id": "main", "kind": "atem", "name": "Switcher", "host": "10.0.0.5", "port": 9910, "enabled": true, "uid": "", "model": "", "drawing": "", "place": "", "notes": {}, "tally": true, "tally_offset": 0}], "cables": []}),
        "the old setting becomes the first switcher"
    );
    assert_eq!(clean_settings(&json!({"host": "", "port": 9910})), json!({"devices": [], "cables": []}), "an old setting with no address is no switchers");
    assert_eq!(clean_settings(&json!({"host": "a b/c", "port": "x"})), json!({"devices": [], "cables": []}), "junk is no switchers");
    let two = clean_settings(&json!({"devices": [
        {"id": "a1", "name": "  Main   room ", "host": "10.0.0.5", "port": 70000, "tally_offset": 5000, "uid": "bad uid!"},
        {"id": "a1", "host": "10.0.0.6"}, {"id": "BAD", "host": "10.0.0.7"}, "junk",
        {"id": "b2", "host": "sw.local", "enabled": false, "tally": false, "tally_offset": 100, "uid": "7c2e0d0a1b2c"}]}));
    let d = two["devices"].as_array().unwrap();
    assert_eq!(d.iter().map(|x| x["id"].clone()).collect::<Vec<_>>(), [json!("a1"), json!("b2")], "bad ids and repeats are dropped");
    assert_eq!((d[0]["name"].clone(), d[0]["port"].clone(), d[0]["tally_offset"].clone(), d[0]["uid"].clone()), (json!("Main room"), json!(9910), json!(0), json!("")), "a name is tidied, a bad port, first camera and id fall back");
    assert_eq!((d[1]["enabled"].clone(), d[1]["tally"].clone(), d[1]["tally_offset"].clone(), d[1]["uid"].clone()), (json!(false), json!(false), json!(100), json!("7c2e0d0a1b2c")), "switches and the first camera are kept");
    let many: Vec<_> = (0..30).map(|i| json!({"id": format!("d{i}"), "host": "10.0.0.1"})).collect();
    assert_eq!(clean_settings(&json!({"devices": many}))["devices"].as_array().unwrap().len(), settings::MAX_DEVICES, "at most 16");
    let a = json!({"name": "A", "kind": "atem", "enabled": true, "tally": true, "tally_offset": 0});
    let with = |k: &str, v: serde_json::Value| {
        let mut b = a.clone();
        b["name"] = json!("B");
        b[k] = v;
        b
    };
    assert_eq!(overlaps(&[a.clone(), with("name", json!("B"))]).len(), 1, "two switchers on the same camera numbers are flagged");
    assert!(overlaps(&[a.clone(), with("tally_offset", json!(100))]).is_empty(), "apart by 100 they are not");
    assert!(overlaps(&[a.clone(), with("tally", json!(false))]).is_empty(), "one that does not drive tally is not");
}

#[test]
fn kinds_ports_presets_notes_and_cables() {
    let s = clean_settings(&json!({"devices": [
        {"id": "a", "host": "10.0.0.5"},
        {"id": "d", "kind": "hyperdeck", "host": "10.0.0.6"},
        {"id": "h", "kind": "videohub", "host": "10.0.0.7", "port": 0, "presets": [
            {"id": "p1", "name": "Sunday", "routes": {"0": 1, "1": 2, "x": 3, "400": 1, "2": -1}},
            {"id": "p1", "name": "Again", "routes": {"0": 0}}, {"id": "p2", "name": "", "routes": {"0": 0}},
            {"id": "p3", "name": "Empty", "routes": {}}, {"id": "BAD", "name": "Bad", "routes": {"0": 0}}]},
        {"id": "w", "kind": "toaster", "host": "10.0.0.8"}]}));
    let d = s["devices"].as_array().unwrap();
    assert_eq!((d[0]["kind"].clone(), d[0]["port"].clone(), d[0]["name"].clone()), (json!("atem"), json!(9910), json!("Switcher")), "an unmarked device is a switcher");
    assert_eq!((d[1]["port"].clone(), d[1]["name"].clone()), (json!(9993), json!("HyperDeck")), "a HyperDeck's own port and name");
    assert_eq!((d[2]["port"].clone(), d[2]["name"].clone()), (json!(9990), json!("Videohub")), "a bad port is the kind's own");
    assert!(d[1].get("tally").is_none() && d[2].get("tally").is_none(), "only a switcher has tally");
    assert_eq!(d[2]["presets"], json!([{"id": "p1", "name": "Sunday", "routes": {"0": 1, "1": 2}}]), "presets keep good routes, one name and a unique id");
    assert_eq!(d[3]["kind"], json!("atem"), "an unknown kind is a switcher");
    assert_eq!(clean_presets(&json!("no")), Vec::<serde_json::Value>::new());
    assert_eq!(clean_label(&json!("  Cam\u{0}era   1\n")), "Camera 1", "a label is one line without control characters");
    assert_eq!(clean_label(&json!("x".repeat(100))).chars().count(), 60);
    assert_eq!(clean_notes(&json!({"in1": "  a   note ", "IN 2": "x", "in3": "", "in4": "y".repeat(400)})), json!({"in1": "a note", "in4": "y".repeat(300)}).as_object().unwrap().clone(), "notes are cleaned: bad ids and empty text go, long text is cut");
    let ids: BTreeSet<String> = ["d1", "d2"].iter().map(|s| (*s).to_owned()).collect();
    let cables = clean_cables(
        &json!([{"id": "a1", "a": ["d1", "out1"], "b": ["d2", "in1"]}, {"id": "a2", "a": ["d2", "in1"], "b": ["d1", "out1"]}, {"id": "a3", "a": ["zz", "out1"], "b": ["d2", "in2"]},
                {"id": "a4", "a": ["d1", "OUT"], "b": ["d2", "in2"]}, {"id": "BAD", "a": ["d1", "out3"], "b": ["d2", "in3"]}, "junk"]),
        &ids,
    );
    assert_eq!(cables, [json!({"id": "a1", "a": ["d1", "out1"], "b": ["d2", "in1"]})], "cables are cleaned: bad ends, unknown devices and repeats go");
}

#[test]
fn the_config_file_keeps_only_what_was_saved() {
    let raw = json!({"devices": [{"id": "a", "host": "10.0.0.5"}, {"id": "b", "host": "10.0.0.6", "name": "Rack", "drawing": "videohub", "notes": {"in1": "x"}}]});
    let out = clean_config(&raw);
    let d = out["devices"].as_array().unwrap();
    assert!(d[0].get("name").is_none() && d[0].get("model").is_none() && d[0].get("drawing").is_none() && d[0].get("place").is_none() && d[0].get("notes").is_none(), "nothing saved, nothing kept");
    assert_eq!((d[1]["name"].clone(), d[1]["drawing"].clone(), d[1]["notes"].clone()), (json!("Rack"), json!("videohub"), json!({"in1": "x"})), "what was saved stays, notes too");
    assert!(d[1].get("model").is_none(), "a key not saved is not made up");
    assert!(out.get("cables").is_none(), "no cables, no key");
    assert_eq!(clean_config(&clean_config(&raw)), clean_config(&raw), "cleaning twice changes nothing");
}

// ------------------------------------------------------------------------------------------------------------------------------ HyperDeck
fn feed_deck(w: &mut DeckWire, f: &mut Flags, bytes: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    let (used, _) = w.consume(bytes, f, &mut out);
    assert_eq!(used, bytes.len().min(used), "whole lines are used");
    out
}

#[test]
fn hyperdeck_reads_what_it_reports() {
    let (mut w, mut f) = (DeckWire::new(1.0), Flags::default());
    // A message cut anywhere still reads.
    let g = greeting();
    let mut buf: Vec<u8> = g[..20].to_vec();
    let mut out = Vec::new();
    let (used, _) = w.consume(&buf, &mut f, &mut out);
    buf.drain(..used);
    buf.extend_from_slice(&g[20..]);
    let (_, changed) = w.consume(&buf, &mut f, &mut out);
    assert!(changed && f.connected, "connected once the deck introduces itself");
    assert_eq!((w.state.model.as_str(), w.state.protocol.as_str()), ("HyperDeck Studio Mini", "1.11"));
    assert!(out[0].starts_with("notify: remote: true transport: true slot: true") && out[0].contains("clips get"), "it asks to be told about changes and reads the state");
    for bytes in [transport(), slot1(), slot2(), clips()] {
        feed_deck(&mut w, &mut f, &bytes);
    }
    let st = &w.state;
    assert_eq!((st.status.as_str(), st.slot, st.clip_id, st.timecode.as_str(), st.video_format.as_str(), st.looped), ("stopped", 1, 2, "00:00:10:00", "1080p25", false), "transport");
    assert_eq!(st.slots.values().map(|s| (s.id, s.status.clone(), s.volume.clone(), s.seconds_left)).collect::<Vec<_>>(), [(1, "mounted".into(), "SSD".into(), 3600), (2, "empty".into(), String::new(), 0)], "slots");
    assert_eq!(st.clips.iter().map(|c| (c.id, c.name.clone(), c.duration.clone())).collect::<Vec<_>>(), [(1, "Take one.mov".into(), "00:00:10:00".into()), (2, "Take two.mov".into(), "00:00:20:00".into())], "clips, with names that hold spaces");
    assert_eq!(w.current_clip().unwrap().name, "Take two.mov", "the current clip");
    feed_deck(&mut w, &mut f, &deck_msg(508, "transport info", &[("status", "record"), ("slot id", "1"), ("clip id", "3"), ("display timecode", "00:00:11:05")]));
    assert_eq!((w.state.status.as_str(), w.state.clip_id, w.state.timecode.as_str()), ("record", 3, "00:00:11:05"), "a notification updates it");
    let out = feed_deck(&mut w, &mut f, &deck_msg(508, "transport info", &[("status", "stopped"), ("slot id", "1"), ("clip id", "3")]));
    assert_eq!(out, ["clips get\r\n"], "a recording that ends has the clips read again");
    feed_deck(&mut w, &mut f, &deck_msg(508, "transport info", &[("status", "bogus"), ("slot id", "1"), ("clip id", "3")]));
    assert_eq!(w.state.status, "stopped", "a status the protocol does not have is ignored");
    feed_deck(&mut w, &mut f, &deck_msg(512, "remote info", &[("enabled", "false"), ("override", "false")]));
    assert!(!w.state.remote_enabled, "remote control off is noticed");
    feed_deck(&mut w, &mut f, b"105 no disk\r\n");
    assert_eq!(w.state.notice, hyperdeck::refused(105), "an error is a fixed sentence, never the deck's own text");
    feed_deck(&mut w, &mut f, b"200 ok\r\n");
    assert_eq!(w.state.notice, "", "and the next ok clears it");
    feed_deck(&mut w, &mut f, b"999 who knows\r\nnot a message\r\n\r\n");
    assert!(f.connected, "junk is ignored");
    feed_deck(&mut w, &mut f, &deck_msg(202, "slot info", &[("slot id", "9"), ("status", "mounted")]));
    assert_eq!(w.state.slots.keys().copied().collect::<Vec<_>>(), [1, 2], "a slot that cannot exist is ignored");
    let mut big = b"205 clips info:\r\n".to_vec();
    for i in 1..400 {
        big.extend(format!("{i}: c{i}.mov 00:00:00:00 00:00:01:00\r\n").bytes());
    }
    big.extend(b"\r\n");
    feed_deck(&mut w, &mut f, &big);
    assert_eq!(w.state.clips.len(), hyperdeck::MAX_CLIPS, "at most MAX_CLIPS are kept");
    let snap = hyperdeck::snapshot(&w);
    assert_eq!((snap["status"].clone(), snap["clip"]["id"].clone(), snap["loop"].clone()), (json!("stopped"), json!(3), json!(false)), "the page's view");
}

#[test]
fn hyperdeck_polls_its_slot_and_pings() {
    let (mut w, mut f) = (DeckWire::new(1.0), Flags { connected: true, ..Flags::default() });
    w.state.slot = 2;
    w.state.status = "record".into();
    let mut out = Vec::new();
    w.tick(100.0, &f, &mut out);
    assert_eq!(out, ["slot info: slot id: 2\r\n", "transport info\r\n"], "while recording, the slot is asked for its time left and the deck for its timecode");
    out.clear();
    w.tick(100.5, &f, &mut out);
    assert!(out.is_empty(), "and not again straight away");
    w.ping(&mut out);
    assert_eq!(out, ["ping\r\n"], "a ping is a harmless command");
    f.connected = false;
    out.clear();
    w.tick(500.0, &f, &mut out);
    assert!(out.is_empty(), "nothing is asked while not connected");
}

// ------------------------------------------------------------------------------------------------------------------------------ Videohub
#[test]
fn a_switcher_with_more_than_twelve_inputs_has_every_connector() {
    let inputs: Vec<_> = (1..=40).map(|i| json!({"id": i, "name": format!("Cam {i}")})).collect();
    let face = relay_module_blackmagic::drawings::spec(&json!({"kind": "atem", "drawing": "atem-rack", "inputs": inputs}));
    let ports: BTreeSet<String> = relay_module_blackmagic::drawings::connectors(&face).iter().filter_map(|c| c["key"].as_str().map(str::to_owned)).collect();
    assert!((1..=40).all(|i| ports.contains(&format!("in{i}"))), "{ports:?}");
}

#[test]
fn a_pings_ok_leaves_the_refusal_before_it_showing() {
    let (mut w, mut f) = (DeckWire::new(1.0), Flags { connected: true, ..Flags::default() });
    w.sent("play\r\n");
    w.sent("ping\r\n");
    feed_deck(&mut w, &mut f, b"105 no disk\r\n200 ok\r\n");
    assert_eq!(w.state.notice, hyperdeck::refused(105));

    let mut h = HubWire::new();
    h.sent("VIDEO OUTPUT ROUTING:\n0 1\n\n");
    h.sent("PING:\n\n");
    feed_hub(&mut h, &mut f, b"NAK\n\nACK\n\n");
    assert_eq!(h.state.notice, videohub::REFUSED);
}

fn feed_hub(w: &mut HubWire, f: &mut Flags, bytes: &[u8]) {
    let mut out = Vec::new();
    let (used, _) = w.consume(bytes, f, &mut out);
    assert!(used <= bytes.len());
}

#[test]
fn videohub_reads_the_prelude_and_later_changes() {
    let (mut w, mut f) = (HubWire::new(), Flags::default());
    let pre = prelude(&[(0, 0), (1, 1), (2, 2)].into_iter().collect(), &std::collections::BTreeMap::default());
    feed_hub(&mut w, &mut f, &pre[..pre.len() - 20]);
    assert!(!f.connected, "not ready before the prelude ends");
    let mut w2 = HubWire::new();
    feed_hub(&mut w2, &mut f, &pre);
    assert!(f.connected && w2.state.ready, "ready at END PRELUDE");
    let st = &w2.state;
    assert_eq!((st.version.as_str(), st.model.as_str(), st.uid.as_str(), st.inputs, st.outputs, st.present), ("2.8", "Blackmagic Smart Videohub 20 x 20", "aabb11", 3, 3, true));
    assert_eq!((st.input_labels[&2].as_str(), st.output_labels[&1].as_str()), ("Slides", "Overflow"), "labels");
    assert_eq!(st.routing.values().copied().collect::<Vec<_>>(), [0, 1, 2], "routing");
    feed_hub(&mut w2, &mut f, &hub_block("VIDEO OUTPUT ROUTING:", &["0 2".to_owned(), "9999 1".to_owned(), "1 x".to_owned()]));
    assert_eq!(w2.state.routing[&0], 2, "a later block changes it");
    assert_eq!(w2.state.routing[&1], 1, "a bad row is ignored");
    assert!(!w2.state.routing.contains_key(&9999), "a port that cannot exist is ignored");
    feed_hub(&mut w2, &mut f, &hub_block("VIDEO OUTPUT LOCKS:", &["1 L".to_owned(), "2 Q".to_owned()]));
    assert_eq!((w2.can_route(1), w2.can_route(2), w2.can_route(0)), (false, true, true), "an output held by another surface cannot be routed");
    w2.sent("VIDEO OUTPUT ROUTING:\n");
    feed_hub(&mut w2, &mut f, b"NAK\n\n");
    assert_eq!(w2.state.notice, videohub::REFUSED, "a refusal is a fixed sentence");
    feed_hub(&mut w2, &mut f, b"ACK\n\n");
    assert_eq!(w2.state.notice, "", "and the next ACK clears it");
    let snap = videohub::snapshot(&w2);
    assert_eq!((snap["outputs"][1]["lock"].clone(), snap["outputs"][0]["input"].clone(), snap["inputs"][2]["label"].clone()), (json!("L"), json!(2), json!("Slides")), "the page's view");
}

#[test]
fn videohub_commands_are_blocks() {
    assert_eq!(videohub::route_text(&[(2, 0), (0, 1)].into_iter().collect()).unwrap(), "VIDEO OUTPUT ROUTING:\n0 1\n2 0\n\n");
    assert!(videohub::route_text(&std::collections::BTreeMap::default()).is_none());
    assert_eq!(videohub::labels_text("input", &[(1, "A\nB".to_owned())].into_iter().collect()).unwrap(), "INPUT LABELS:\n1 A B\n\n");
    assert!(videohub::labels_text("output", &std::collections::BTreeMap::default()).is_none());
    assert_eq!(videohub::lock_text(3, true), "VIDEO OUTPUT LOCKS:\n3 O\n\n");
    assert_eq!(videohub::lock_text(3, false), "VIDEO OUTPUT LOCKS:\n3 U\n\n");
}

// -------------------------------------------------------------------------------------------------------------------------------- finding
fn rr(name: &str, rtype: u16, rdata: &[u8]) -> Vec<u8> {
    let mut out = name_labels(name);
    out.extend(rtype.to_be_bytes());
    out.extend(1u16.to_be_bytes());
    out.extend(120u32.to_be_bytes());
    out.extend(u16::try_from(rdata.len()).unwrap().to_be_bytes());
    out.extend(rdata);
    out
}

fn name_labels(name: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for l in name.split('.') {
        out.push(u8::try_from(l.len()).unwrap());
        out.extend(l.as_bytes());
    }
    out.push(0);
    out
}

fn txt(items: &[&str]) -> Vec<u8> {
    items.iter().flat_map(|i| [vec![u8::try_from(i.len()).unwrap()], i.as_bytes().to_vec()].concat()).collect()
}

fn srv(port: u16, target: &str) -> Vec<u8> {
    [vec![0, 0, 0, 0], port.to_be_bytes().to_vec(), name_labels(target)].concat()
}

fn message(records: &[Vec<u8>]) -> Vec<u8> {
    let mut out = vec![0, 0, 0x84, 0, 0, 0];
    out.extend(u16::try_from(records.len()).unwrap().to_be_bytes());
    out.extend([0, 0, 0, 0]);
    out.extend(records.concat());
    out
}

fn services() -> BTreeSet<String> {
    discovery::SERVICES.iter().map(|s| (*s).to_owned()).collect()
}

#[test]
fn the_mdns_answer_lists_each_device() {
    let records = vec![
        rr("_blackmagic._tcp.local", 12, &name_labels("ATEM Mini Pro._blackmagic._tcp.local")),
        rr("ATEM Mini Pro._blackmagic._tcp.local", 33, &srv(9910, "atem-mini.local")),
        rr("ATEM Mini Pro._blackmagic._tcp.local", 16, &txt(&["class=AtemSwitcher", "name=Blackmagic ATEM Mini Pro", "unique id=7c2e0d0a1b2c", "internal version=9.4"])),
        rr("atem-mini.local", 1, &[192, 168, 1, 240]),
        rr("_hyperdeck_ctrl._tcp.local", 12, &name_labels("HyperDeck Studio._hyperdeck_ctrl._tcp.local")),
        rr("HyperDeck Studio._hyperdeck_ctrl._tcp.local", 33, &srv(9993, "hd.local")),
        rr("hd.local", 1, &[192, 168, 1, 50]),
        rr("_blackmagic._tcp.local", 12, &name_labels("Pocket 6K._blackmagic._tcp.local")),
        rr("Pocket 6K._blackmagic._tcp.local", 16, &txt(&["name=Blackmagic Pocket Cinema Camera 6K", "unique id=99aa"])),
    ];
    let parsed = discovery::parse_records(&message(&records)).unwrap();
    assert_eq!(parsed.len(), records.len(), "every record parses");
    let found = discovery::collect(&parsed, &services());
    assert_eq!(found.iter().map(|f| f["family"].clone()).collect::<Vec<_>>(), [json!("atem"), json!("camera"), json!("hyperdeck")], "three devices, the switcher first");
    let a = &found[0];
    assert_eq!((a["address"].clone(), a["uid"].clone(), a["model"].clone(), a["firmware"].clone(), a["atem"].clone()), (json!("192.168.1.240"), json!("7c2e0d0a1b2c"), json!("Blackmagic ATEM Mini Pro"), json!("9.4"), json!(true)), "the switcher's address, id, model and firmware");
    assert_eq!(found[1]["address"], json!(""), "a device that did not say its address has none");
    assert_eq!((found[2]["kind"].clone(), found[2]["atem"].clone(), found[2]["port"].clone(), found[2]["addable"].clone()), (json!("HyperDeck recorder"), json!(false), json!(9993), json!(true)), "the HyperDeck is listed but not an ATEM");
    assert_eq!(found[1]["addable"], json!(false), "a camera is listed, not added");
    assert!(discovery::parse_records(&message(&records)[..40]).is_err(), "a cut-off message is refused");
    assert_eq!(discovery::question("_blackmagic._tcp.local", 12)[discovery::question("_blackmagic._tcp.local", 12).len() - 4..], [0, 12, 0, 1], "a question is a PTR for the name");
}

#[test]
fn records_as_real_switchers_sent_them() {
    let c = "ATEM 2 M/E Constellation HD";
    let real = vec![
        // A Television Studio HD III: _blackmagic._tcp with its TXT; firmware is the release version, not the protocol's.
        rr("_blackmagic._tcp.local", 12, &name_labels("ATEM Television Studio HD._blackmagic._tcp.local")),
        rr("ATEM Television Studio HD._blackmagic._tcp.local", 33, &srv(9910, "ATEM-HDA-7c2e0da3bf65.local")),
        rr("ATEM Television Studio HD._blackmagic._tcp.local", 16, &txt(&["txtvers=1", "name=Blackmagic ATEM Television Studio HD III", "class=AtemSwitcher", "protocol version=0.0", "release version=8.1.1", "device version=256", "unique id=7c2e0da3bf65"])),
        rr("ATEM-HDA-7c2e0da3bf65.local", 1, &[10, 0, 0, 24]),
        // A Constellation: no _blackmagic._tcp. The router's entry comes first and has the address; the control entry has none. The control entry's TXT is
        // only its id, lowercase; the rest is on the _http._tcp twin, id uppercase.
        rr("_videohub._tcp.local", 12, &name_labels(&format!("{c}._videohub._tcp.local"))),
        rr(&format!("{c}._videohub._tcp.local"), 33, &srv(9990, "ATEM-2-ME-Constellation-HD.local")),
        rr("ATEM-2-ME-Constellation-HD.local", 1, &[10, 0, 0, 25]),
        rr("_switcher_ctrl._udp.local", 12, &name_labels(&format!("{c}._switcher_ctrl._udp.local"))),
        rr(&format!("{c}._switcher_ctrl._udp.local"), 33, &srv(9910, "ATEM-2-ME-Constellation-HD.local")),
        rr(&format!("{c}._switcher_ctrl._udp.local"), 16, &txt(&["unique id=5d13021dbd1b4b2598ae477dacd2de6a"])),
        rr(&format!("{c}._http._tcp.local"), 16, &txt(&["txtvers=1", &format!("device name={c}"), "hw version=0100", "product id=BE7F", "release version=9.6.2", "sw version=FD8544FE", "unique id=5D13021DBD1B4B2598AE477DACD2DE6A"])),
    ];
    let found = discovery::collect(&discovery::parse_records(&message(&real)).unwrap(), &services());
    let by = |n: &str| found.iter().find(|f| f["name"] == json!(n)).cloned().unwrap_or_else(|| panic!("{n} in {found:?}"));
    let mut names: Vec<String> = found.iter().map(|f| f["name"].as_str().unwrap().to_owned()).collect();
    names.sort();
    assert_eq!(names, [c.to_owned(), "ATEM Television Studio HD".to_owned()].iter().cloned().collect::<BTreeSet<_>>().into_iter().collect::<Vec<_>>(), "one entry per switcher, the router's not listed apart");
    let (tvs, con) = (by("ATEM Television Studio HD"), by(c));
    assert_eq!((tvs["firmware"].clone(), tvs["uid"].clone(), tvs["atem"].clone()), (json!("8.1.1"), json!("7c2e0da3bf65"), json!(true)), "the Television Studio's firmware is its release version");
    assert_eq!((con["atem"].clone(), con["service"].clone(), con["port"].clone(), con["address"].clone()), (json!(true), json!("_switcher_ctrl._udp"), json!(9910), json!("10.0.0.25")), "the Constellation is the switcher on its control port, with the router's address");
    assert_eq!((con["uid"].clone(), con["model"].clone(), con["firmware"].clone()), (json!("5d13021dbd1b4b2598ae477dacd2de6a"), json!(c), json!("9.6.2")), "the Constellation's id, model and firmware come from its _http._tcp TXT");
    assert_eq!(discovery::family(&["_switcher_ctrl._udp.local", "", "", "Switcher"]).0, "atem", "_switcher_ctrl alone marks an ATEM");
    assert_eq!(discovery::parse_txt(&txt(&["Unique ID=x1", "flag"])), [("unique id".to_owned(), "x1".to_owned()), ("flag".to_owned(), String::new())], "TXT keys are read without case");
    assert_eq!(["Videohub 20x20", "Teranex Mini", "Web Presenter HD", "Cloud Store Mini", "URSA Broadcast", "Something"].iter().map(|t| discovery::family(&[t]).0).collect::<Vec<_>>(), ["videohub", "teranex", "streaming", "storage", "camera", "other"], "families by their words");
}

#[test]
fn the_probe_lists_this_computers_subnet() {
    let t = discovery::targets_for(&["10.1.2.3".parse().unwrap()]);
    assert_eq!((t.len(), t[0].as_str(), t.contains(&"10.1.2.3".to_owned())), (253, "10.1.2.1", false), "a network is its /24 without this computer");
    let two = discovery::targets_for(&["10.1.2.3".parse().unwrap(), "10.1.2.4".parse().unwrap(), "192.168.0.9".parse().unwrap(), "172.16.0.2".parse().unwrap()]);
    assert_eq!(two.len(), 252 + 253, "two networks at most, with neither computer's own addresses in them");
    assert!(discovery::targets_for(&[]).is_empty());
}
