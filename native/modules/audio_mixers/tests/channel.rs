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
const RECORDS: [(&str, &str); 15] = [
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
    Wire::start(move || {
        let (odd, mixer, mut buf) = (Arc::clone(&odd), mixer(), Vec::<u8>::new());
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
                            1 => mixer.get(&param).cloned().unwrap_or_else(|| if (0x6F40..0x8440).contains(&param) || param < 0x2B60 { vec![0, 0] } else { vec![0] }),
                            2 => [(0u8, 0u8), (1, 33)].iter().flat_map(|(t, i)| [*t, 0, *i]).chain([0; 282]).collect(),
                            _ => [0u8; 10].into_iter().chain([0xD6, 0x80]).chain([0; 948]).collect(),
                        };
                        out.extend(frame(own, object, param, &value));
                    }
                    other => lock(&odd).push(other),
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
    let got = channel::describe(N, &Answers::new(), &Buses { names: vec!["Group".into(), "Band".into()], groups: 1, dcas: vec!["All".into()] });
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
}
