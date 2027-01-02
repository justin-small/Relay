#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! One Avantis input read over AH-Net: the frames, what the records mean, and the route against a fake desk that also notes anything but a read.

mod common;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::http::{Method, StatusCode};
use common::fakes::{avantis, lock, wait_for, Wire};
use common::rig::{desk, rig_with, tuning, Rig, A};
use relay_module_audio_mixers::ah;
use relay_module_audio_mixers::channel::{self, Answers, Buses, Frame};
use relay_module_audio_mixers::drivers::Tuning;
use serde_json::{json, Value};

/// The input the fake desk is asked about; its records are ones a real console sent, compared there with its screens.
const N: u16 = 2;
const RECORDS: [(&str, &str); 16] = [
    ("Digital Attenuator Input Channel 02", "0108eb0000"),
    ("Preamp Model Input Channel 02", "020201007ae80000000080007f10802000d3"),
    ("Highpass Filter Input Channel 02", "034cc00100"),
    ("Lowpass Filter Input Channel 02", "040000c3b80d0003000000"),
    ("Gate, Input Channel 02", "0302dc00df58d8ef15007a8e0070c8278b0201"),
    ("SCF Gate, Input Channel 02", "04000041970d000400000000dd2e0d000300000100ffff"),
    ("Gate side chain source, Input Channel 02", "010101"),
    ("Insert 1, Input Channel 02", "020000"),
    ("Insert 2, Input Channel 02", "020100"),
    ("Parametric EQ, Input Channel 02", "04fe96607014e8000000fdb377851338000000fca4aa170f48000000fd9dbef7118002000000"),
    (
        "Compressor, Input Channel 02",
        "08010100008001000480\
         5d616d5c0014000001000000000000\
         7a8e00ba2d849f00000000000000006d5c\
         00000000000000000000000000000000003200320000000000000000\
         41970d000400000000dd2e0d00030000010065f7",
    ),
    ("Compressor side chain source, Input Channel 02", "010104"),
    ("Delay, Input Channel 02", "0103c000"),
    ("Direct Output, Input Channel 02", "010000"),
    ("StageBox Port B Analogue Input, Slot 1, Number 34", "0128350001"),
    // Input 1's own, for the preamp control: 20 dB, no pad, no 48V.
    ("StageBox Analogue Input, Number 01", "0114000000"),
];

fn hex(s: &str) -> Vec<u8> {
    s.as_bytes().chunks(2).map(|p| u8::from_str_radix(std::str::from_utf8(p).unwrap(), 16).unwrap()).collect()
}

fn frame(own: u16, object: u16, opcode: u16, payload: &[u8]) -> Vec<u8> {
    let mut out = vec![0xF0, 0, 2];
    for w in [own, object, opcode, u16::try_from(payload.len()).unwrap()] {
        out.extend(w.to_be_bytes());
    }
    out.extend(payload);
    out.push(0xF7);
    out
}

/// What the fake desk's mixer holds for the input, by parameter. Everything else is off.
fn mixer() -> HashMap<u16, Vec<u8>> {
    let ch = N - 1;
    let send = |base: u16, bus: u16| base + ch * 56 + bus;
    HashMap::from([
        (0x2B00 + ch, vec![0x7F, 0x80]), // the fader, -0.5
        (0x2B60 + ch, vec![1]),
        (0x2C20 + ch, vec![1]),
        (0x2C80 + ch, vec![0, 0x26]),
        (send(0x3040, 0), vec![1]),
        (send(0x4540, 1), vec![1]),
        (send(0x5A40, 1), vec![1]),
        (send(0x6F40, 1), vec![0x78, 0]),
        (send(0x6F40, 3), vec![0x80, 0]), // a bus the desk has no name for
        (0x9940 + ch * 24, vec![1]),
        (0x9940 + ch * 24 + 17, vec![1]),
        (0x2500 + ch * 16 + 4, vec![0x7A, 0]),
    ])
}

/// A desk's AH-Net side. `odd` collects every opcode that is not a look-up, a read or a follow.
async fn ahnet(odd: Arc<Mutex<Vec<u16>>>) -> Wire {
    let mixer = Arc::new(Mutex::new(mixer()));
    Wire::start(move || {
        let (odd, mixer, mut buf) = (Arc::clone(&odd), Arc::clone(&mixer), Vec::<u8>::new());
        Box::new(move |data: &[u8]| {
            buf.extend_from_slice(data);
            let mut out = Vec::new();
            loop {
                if buf.first() == Some(&0xE0) && buf.len() >= 8 {
                    buf.drain(..8);
                    out.extend([0xE0, 0, 4, 2, 3, 0, 1, 0xE7]);
                    continue;
                }
                let word = |at: usize| buf.get(at..at + 2).map(|b| u16::from_be_bytes([b[0], b[1]]));
                let (Some(object), Some(own), Some(opcode), Some(len)) = (word(3), word(5), word(7), word(9)) else { break };
                let end = 11 + usize::from(len);
                if buf.len() <= end {
                    break;
                }
                let payload = buf[11..end].to_vec();
                buf.drain(..=end);
                match opcode {
                    4 => {
                        let name = std::str::from_utf8(&payload[..payload.len() - 1]).unwrap();
                        let at = ["Input Mixer", "Channel Mapper", "Metering Sources"].into_iter().chain(RECORDS.iter().map(|r| r.0)).position(|n| n == name);
                        out.extend(at.map_or_else(|| frame(own, 0, 3, &[]), |i| frame(own, 0, 2, &u16::try_from(i + 1).unwrap().to_be_bytes())));
                    }
                    0x0B => out.extend(frame(own, object, 2, &hex(RECORDS[usize::from(object) - 4].1))),
                    6 => {
                        let (own, param) = (u16::from_be_bytes([payload[2], payload[3]]), u16::from_be_bytes([payload[4], payload[5]]));
                        out.extend(frame(own, object, 8, &[]));
                        let value = match object {
                            // Levels are two bytes, switches one.
                            1 => lock(&mixer).get(&param).cloned().unwrap_or_else(|| if (0x6F40..0x8440).contains(&param) || param < 0x2B60 { vec![0, 0] } else { vec![0] }),
                            2 => [(0u8, 0u8), (1, 33)].iter().flat_map(|(t, i)| [*t, 0, *i]).chain([0; 282]).collect(),
                            _ => [0u8; 10].into_iter().chain([0xD6, 0x80]).chain([0; 948]).collect(),
                        };
                        out.extend(frame(own, object, param, &value));
                    }
                    // A value written to the mixer is kept, as the desk keeps it.
                    other => {
                        if object == 1 {
                            lock(&mixer).insert(other, payload);
                        }
                        lock(&odd).push(other);
                    }
                }
            }
            out
        })
    })
    .await
}

async fn connected(settings: Value, port: u16) -> Rig {
    let r = rig_with(json!({"desks": [settings]}), Tuning { ahnet_port: port, ..tuning() });
    r.start().await;
    *lock(&r.board.held) = std::iter::once("audio_mixers.view".to_owned()).collect();
    r
}

#[tokio::test(flavor = "multi_thread")]
async fn a_channel_is_read_and_nothing_is_written() {
    let odd = Arc::new(Mutex::new(Vec::new()));
    let (midi, net) = (avantis().await, ahnet(Arc::clone(&odd)).await);
    let mut settings = desk("a", "FOH", "avantis", midi.port);
    settings["ahnet"] = json!(true);
    let r = connected(settings, net.port).await;
    let d = r.service().desk("a").unwrap();
    wait_for("the desk's names", || d.mirror.strip("in2").is_some_and(|s| s.name.is_some())).await;
    let (status, got) = r.send(Method::GET, &format!("{A}/a/channel/{N}"), None).await;
    assert_eq!(status, StatusCode::OK, "{got}");
    assert_eq!(got["source"], json!("I/O Port 1 socket 34"));
    assert_eq!(got["preamp"], json!({"gain": 40.21, "pad": false, "phantom": true}));
    assert_eq!(got["level"], json!({"fader": -0.5, "muted": true, "held": false, "pan": 1, "main": true, "mono": false, "meter": -41.5}));
    assert_eq!(got["fx"], json!([{"n": 5, "db": -6.0}]));
    assert_eq!(got["mute_groups"], json!([2]));
    assert_eq!(got["peq"]["bands"].as_array().unwrap().len(), 4);
    for (uri, want) in [("a/channel/0", StatusCode::NOT_FOUND), ("a/channel/97", StatusCode::NOT_FOUND), ("a/channel/x", StatusCode::NOT_FOUND), ("nope/channel/1", StatusCode::NOT_FOUND)] {
        assert_eq!(r.send(Method::GET, &format!("{A}/{uri}"), None).await.0, want, "{uri}");
    }
    assert_eq!(*lock(&odd), Vec::<u16>::new(), "only look-ups, reads and follows reach the desk");
    r.board.refuse.lock().unwrap().push("audio_mixers.view");
    assert_eq!(r.send(Method::GET, &format!("{A}/a/channel/{N}"), None).await.0, StatusCode::FORBIDDEN);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_desk_that_cannot_be_read_says_why() {
    let midi = avantis().await;
    let r = connected(desk("a", "FOH", "avantis", midi.port), 1).await;
    let (status, said) = r.send(Method::GET, &format!("{A}/a/channel/1"), None).await;
    assert_eq!((status, said), (StatusCode::CONFLICT, json!({"error": "Turn on AH-Net for this desk to see its channels."})));

    let other = connected(desk("x", "Mon", "x32", 9), 1).await;
    assert_eq!(other.send(Method::GET, &format!("{A}/x/channel/1"), None).await.0, StatusCode::CONFLICT, "not an Avantis");

    let mut settings = desk("a", "FOH", "avantis", midi.port);
    settings["ahnet"] = json!(true);
    let deaf = connected(settings, 1).await;
    let (status, said) = deaf.send(Method::GET, &format!("{A}/a/channel/1"), None).await;
    assert_eq!((status, said), (StatusCode::SERVICE_UNAVAILABLE, json!({"error": "The desk did not answer over AH-Net."})));
}

/// A paired panel's sends on faders and its input meters come from the same read-only connection (#1277).
#[tokio::test(flavor = "multi_thread")]
async fn a_bus_and_the_meters_are_read_and_nothing_is_written() {
    use relay_core::caps::{page_ref, PanelCert, PanelDirectory, PanelsCap, PANELS, PANEL_CERT};
    struct One;
    impl PanelDirectory for One {
        fn known(&self, _id: &str) -> bool {
            true
        }
        fn control_key(&self, _id: &str) -> Option<String> {
            None
        }
        fn service(&self, _id: &str) -> Value {
            Value::Null
        }
        fn display_name(&self, _id: &str) -> String {
            "Booth".to_owned()
        }
    }
    let odd = Arc::new(Mutex::new(Vec::new()));
    let names = common::fakes::avantis_names();
    // One mono group and two mono mixes, so bus 1 is the first mix.
    lock(&names).extend([((1, 0), b"Band".to_vec()), ((2, 0), b"Wedge".to_vec()), ((2, 1), b"Ears".to_vec())]);
    let (midi, net) = (common::fakes::avantis_desk(Arc::default(), names).await, ahnet(Arc::clone(&odd)).await);
    let mut settings = desk("a", "FOH", "avantis", midi.port);
    settings["ahnet"] = json!(true);
    let r = connected(settings, net.port).await;
    r.host.provide("core", PANELS, Arc::new(PanelsCap(Arc::new(One))));
    r.host.provide("core", PANEL_CERT, Arc::new(PanelCert { fingerprint: Box::new(|| "AA".repeat(32)), port: Box::new(|| 8443) }));
    let d = r.service().desk("a").unwrap();
    wait_for("the desk's names", || ["in2", "grp1", "mix1", "mix2"].iter().all(|k| d.mirror.strip(k).is_some_and(|s| s.name.is_some()))).await;
    let (panel, key) = ("1".repeat(32), "b".repeat(32));
    let post = |what: &str, mut body: Value| {
        body["panel"] = json!(panel);
        body["key"] = json!(key);
        let uri = if what.starts_with('/') { what.to_owned() } else { format!("/mixer/_panel/{what}") };
        let r = &r;
        async move { r.send(Method::POST, &uri, Some(body)).await }
    };
    post("state", json!({"pair": true, "desk": page_ref("audio_mixers", "a")})).await;
    let code = relay_core::caps::pairing_code(&"AA".repeat(32), &key);
    assert_eq!(post(&format!("{A}/a/panels/{panel}"), json!({"code": code, "access": "monitor"})).await.0, StatusCode::OK);

    let (status, got) = post("sends", json!({"to": "mix1"})).await;
    assert_eq!(status, StatusCode::OK, "{got}");
    assert_eq!((&got["name"], &got["sends"]["in2"]), (&json!("Wedge"), &json!({"on": true, "pre": true, "db": -8.0})));
    assert_eq!(got["sends"]["in1"], json!({"on": false, "pre": false, "db": -90.0}));
    assert_eq!(post("channel", json!({"n": N})).await.1["preamp"]["phantom"], json!(true));
    assert_eq!(post("channel", json!({"n": 97})).await.0, StatusCode::NOT_FOUND);

    // The fake sends one frame of meters: input 2 at -41.5 dB.
    let req = axum::http::Request::post("/mixer/_panel/wall").body(axum::body::Body::from(json!({"panel": panel, "key": key}).to_string())).unwrap();
    let res = tower::ServiceExt::oneshot(relay_core::Module::routes(&*r.module), req).await.unwrap();
    let mut body = res.into_body();
    let mut text = String::new();
    let heard = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while !text.contains(r#"{"type":"levels","db":[0.0,-41.5,"#) {
            let frame = http_body_util::BodyExt::frame(&mut body).await.unwrap().unwrap();
            text.push_str(std::str::from_utf8(frame.data_ref().unwrap()).unwrap());
        }
    });
    heard.await.unwrap_or_else(|_| panic!("no meters in {text}"));

    // What the desk does not report by itself is read again just before a change, and a stale panel changes nothing.
    lock(&r.board.held).insert("audio_mixers.manage".to_owned());
    assert_eq!(r.send(Method::PUT, &format!("{A}/a/panels/{panel}"), Some(json!({"access": "full"}))).await.0, StatusCode::OK);
    let sent = midi.heard().len();
    let preamp = |n: u16, value: Value, was: Value| json!({"action": "preamp", "n": n, "value": value, "was": was});
    for (body, want) in [
        (preamp(1, json!({"gain": 30}), json!({"gain": 25})), StatusCode::CONFLICT),
        (preamp(1, json!({"gain": 30}), Value::Null), StatusCode::CONFLICT),
        (preamp(1, json!({"phantom": true}), json!({"phantom": false})), StatusCode::BAD_REQUEST),
        (preamp(N, json!({"gain": 30}), json!({"gain": 40.21})), StatusCode::CONFLICT),
        (preamp(0, json!({"gain": 30}), json!({"gain": 20})), StatusCode::NOT_FOUND),
        (json!({"action": "send", "strip": "in2", "to": "mix1", "on": true, "db": 0, "was": {"on": true, "db": -20}}), StatusCode::CONFLICT),
        (json!({"action": "send", "strip": "in2", "to": "mix1", "on": true, "db": 0, "was": {"on": false, "db": -8}}), StatusCode::CONFLICT),
        (json!({"action": "assign", "strip": "in2", "value": {"to": "mgrp2", "on": false}, "was": false}), StatusCode::CONFLICT),
    ] {
        let (status, said) = post("control", body.clone()).await;
        assert_eq!(status, want, "{body}: {said}");
    }
    // Relay's own asking goes on, all of it SysEx: a change would be a note, a control change or a pitch bend.
    assert!(!midi.heard()[sent..].iter().any(|b| (0x80..0xF0).contains(b)), "a refused change never reaches the desk");
    for body in [
        preamp(1, json!({"gain": 30}), json!({"gain": 20})),
        json!({"action": "send", "strip": "in2", "to": "mix1", "on": true, "db": 0, "was": {"on": true, "db": -8}}),
        json!({"action": "assign", "strip": "in2", "value": {"to": "mgrp2", "on": false}, "was": true}),
    ] {
        let (status, said) = post("control", body.clone()).await;
        assert_eq!(status, StatusCode::OK, "{body}: {said}");
    }
    // 30 dB is 25 of the 55 dB from 5 to 60: 58 of 127, on local socket 1.
    wait_for("the gain", || midi.heard().windows(3).any(|w| w[0] & 0xF0 == 0xE0 && w[1..] == [0, 58])).await;
    assert_eq!(*lock(&odd), Vec::<u16>::new(), "only look-ups, reads and follows reach the desk");
}

/// The answers the records give, without a desk.
fn answers(records: &[(&str, &str)]) -> Answers {
    let asks = channel::look_ups(N);
    records
        .iter()
        .filter_map(|(name, record)| {
            let ask = asks.iter().find(|a| a.bytes.windows(name.len()).any(|w| w == name.as_bytes()) && a.bytes[11..].starts_with(name.as_bytes()))?;
            Some((ask.key, hex(record)))
        })
        .collect()
}

#[test]
fn the_records_say_what_the_console_shows() {
    let got = channel::describe(N, &answers(&RECORDS), &Buses::default());
    assert_eq!(got["trim"], json!({"db": 8.92, "polarity": false}));
    assert_eq!(got["model"], json!({"model": "Tube stage", "in": true, "tube": "Warm Pentode", "level": -0.94, "drive": 83.0}));
    assert_eq!(got["hpf"]["slope"], json!("18 dB Butterworth"));
    assert_eq!((&got["hpf"]["in"], &got["lpf"]["in"]), (&json!(true), &json!(true)));
    let gate = &got["gate"];
    assert_eq!((&gate["type"], &gate["upper"], &gate["lower"], &gate["depth"], &gate["in"]), (&json!("Dual Threshold Expander"), &json!(-32.66), &json!(-39.07), &json!(21.0), &json!(true)));
    assert_eq!((&gate["attack"], &gate["key"], &gate["filter"]["in"]), (&json!(0.05), &json!("Self keyed"), &json!(false)));
    let near = |v: &Value, want: f64| assert!((v.as_f64().unwrap() / want - 1.0).abs() < 0.01, "{v} is not about {want}");
    near(&gate["release"], 70.1);
    near(&gate["filter"]["low"], 50.0);
    near(&gate["filter"]["high"], 20000.0);
    for (band, (db, hz, width, kind)) in got["peq"]["bands"].as_array().unwrap().iter().zip([(-1.41, 164.0, "1/4", "Bell"), (-2.3, 399.0, "0.3", "Bell"), (-3.36, 2800.0, "0.5", "Bell"), (-2.39, 6250.0, "0.4", "HF shelf")]) {
        assert_eq!((&band["db"], &band["width"], &band["type"], &band["in"]), (&json!(db), &json!(width), &json!(kind), &json!(true)));
        near(&band["hz"], hz);
    }
    let comp = &got["comp"];
    assert_eq!((&comp["type"], &comp["threshold"], &comp["ratio"], &comp["gain"]), (&json!("Manual RMS"), &json!(4.5), &json!("3"), &json!(0.0)));
    assert_eq!((&comp["in"], &comp["soft_knee"], &comp["parallel"], &comp["filter"]["in"], &comp["key"]), (&json!(true), &json!(true), &json!(false), &json!(false), &json!("Input 5")));
    near(&comp["attack"], 10.3);
    near(&comp["release"], 50.0);
    near(&comp["filter"]["high"], 20000.0);
    assert_eq!((&got["insert_a"], &got["insert_b"]), (&json!({"used": false}), &json!({"used": true})));
    assert_eq!(got["delay"], json!({"ms": 10.0, "in": true}));
}

#[test]
fn what_the_desk_leaves_out_is_not_known() {
    let got = channel::describe(N, &Answers::new(), &Buses { names: vec!["Group".into(), "Band".into()], groups: 1, grps: vec!["1".into()], dcas:vec!["All".into()] });
    for block in ["source", "preamp", "trim", "model", "hpf", "lpf", "gate", "insert_a", "peq", "comp", "insert_b", "delay", "direct_out"] {
        assert_eq!(got[block], Value::Null, "{block}");
    }
    assert_eq!(got["level"]["muted"], Value::Null);
    for list in ["sends", "fx", "groups", "dcas", "mute_groups"] {
        assert_eq!(got[list], Value::Null, "{list}: silence is not \"none\"");
    }
    // A compressor whose controls are elsewhere in the record says so instead of showing the wrong ones.
    let other = answers(&[("Compressor, Input Channel 02", &RECORDS[10].1.replacen("0801", "0802", 1))]);
    let comp = channel::describe(N, &other, &Buses::default())["comp"].clone();
    assert_eq!((&comp["type"], &comp["read"], comp.get("threshold")), (&json!("Opto"), &json!(false), None));
}

#[test]
fn frames_end_where_their_length_says() {
    let whole = frame(0x3100, 7, 2, &[1, 0xF7, 0xF0, 0xE0]);
    let mut buf = ah::ahnet_hello()[..8].to_vec();
    buf.extend(frame(9, 9, 8, &[]));
    buf.extend(&whole[..9]);
    assert_eq!(channel::next(&mut buf), None, "a session frame and a receipt say nothing; the rest is still to come");
    buf.extend(&whole[9..]);
    assert_eq!(channel::next(&mut buf), Some(Frame { key: (0x3100, 2), payload: vec![1, 0xF7, 0xF0, 0xE0] }));
    buf.extend(frame(0x3101, 0, 3, &[]));
    assert_eq!(channel::next(&mut buf), Some(Frame { key: (0x3101, 2), payload: Vec::new() }), "no such object");
    assert!(buf.is_empty());
}

#[test]
fn every_input_only_asks_to_read() {
    for n in 1..=96 {
        let found: Answers = channel::look_ups(n).iter().map(|a| (a.key, vec![1, 2])).collect();
        let mut asks = channel::look_ups(n);
        asks.extend(channel::values(n, &found));
        let keys: std::collections::HashSet<_> = channel::values(n, &found).iter().map(|a| a.key).collect();
        assert_eq!(keys.len(), channel::values(n, &found).len(), "every answer can be told apart");
        for a in asks {
            assert!(matches!(a.bytes[7..9], [0, 0x04 | 0x06 | 0x0B]), "{:02X?}", a.bytes);
        }
    }
    let found: Answers = channel::mixer_look_up().iter().chain(&channel::meters_look_up()).map(|a| (a.key, vec![1, 2])).collect();
    assert!(channel::bus_values(56, 96, &found).is_empty(), "no such bus");
    for bus in 0..56 {
        let asks = channel::bus_values(bus, 96, &found);
        let keys: std::collections::HashSet<_> = asks.iter().map(|a| a.key).collect();
        assert_eq!((asks.len(), keys.len()), (96 * 3, 96 * 3));
        for a in asks.iter().chain(&channel::mixer_look_up()).chain(&channel::meters_look_up()).chain(&channel::meters_follow(&found)) {
            assert!(matches!(a.bytes[7..9], [0, 0x04 | 0x06]), "{:02X?}", a.bytes);
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn pan_pre_and_groups_are_written_to_the_mixer_and_read_back() {
    let odd = Arc::new(Mutex::new(Vec::new()));
    let names = common::fakes::avantis_names();
    // One mono group, one mono mix and one stereo mix: buses 0, 1, and 2 with 3.
    lock(&names).extend([((1, 0), b"Band".to_vec()), ((2, 0), b"Wedge".to_vec()), ((2, 64), b"Ears".to_vec())]);
    let (midi, net) = (common::fakes::avantis_desk(Arc::default(), names).await, ahnet(Arc::clone(&odd)).await);
    let mut settings = desk("a", "FOH", "avantis", midi.port);
    settings["ahnet"] = json!(true);
    let r = connected(settings, net.port).await;
    let d = r.service().desk("a").unwrap();
    wait_for("the desk's names", || ["grp1", "mix1", "smix1"].iter().all(|k| d.mirror.strip(k).is_some_and(|s| s.name.is_some()))).await;
    *lock(&r.board.held) = ["audio_mixers.view", "audio_mixers.control"].iter().map(|p| (*p).to_owned()).collect();

    let url = format!("{A}/a/control");
    for body in [
        json!({"action": "pan", "strip": "in2", "value": -37}),
        json!({"action": "pre", "strip": "in2", "value": {"to": "smix1", "on": true}}),
        json!({"action": "group", "strip": "in2", "value": {"to": "grp1", "on": false}}),
    ] {
        let (status, said) = r.send(Method::POST, &url, Some(body.clone())).await;
        assert_eq!(status, StatusCode::OK, "{body} {said}");
    }
    // The pan, both sides of the stereo mix, and the group, each for the second input.
    assert_eq!(*lock(&odd), vec![0x2C81, 0x5A40 + 56 + 2, 0x5A40 + 56 + 3, 0x3040 + 56]);
    let (_, got) = r.send(Method::GET, &format!("{A}/a/channel/{N}"), None).await;
    assert_eq!((&got["level"]["pan"], &got["groups"]), (&json!(-37), &json!([])), "{got}");

    for body in [
        json!({"action": "pan", "strip": "in2", "value": 38}),
        json!({"action": "pan", "strip": "grp1", "value": 0}),
        json!({"action": "group", "strip": "in2", "value": {"to": "mix1", "on": true}}),
        json!({"action": "pre", "strip": "in2", "value": {"to": "mix1"}}),
    ] {
        assert_eq!(r.send(Method::POST, &url, Some(body.clone())).await.0, StatusCode::CONFLICT, "{body}");
    }
    assert_eq!(lock(&odd).len(), 4, "a refused change writes nothing");
}
