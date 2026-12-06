#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! Chroma-Q Vista and Lightkey over OSC (`tests/test_lighting_vista.py` and `test_lighting_lightkey.py` ported) against a real UDP socket on loopback: the
//! packets, the addresses and their limits, a tap, a release, the fade time, and the connection test. No real console.

use std::sync::Arc;
use std::time::Duration;

use relay_core::net::Net;
use relay_module_lighting::backend::{self, Backend, Program, Timing};
use relay_module_lighting::lightkey;
use relay_module_lighting::osc::{message, Arg};
use relay_module_lighting::vista;
use serde_json::Value;
use tokio::net::UdpSocket;

#[derive(Debug, PartialEq)]
enum A {
    S(String),
    F(f32),
}

fn take(b: &[u8]) -> (String, &[u8]) {
    let end = b.iter().position(|c| *c == 0).unwrap();
    (String::from_utf8(b[..end].to_vec()).unwrap(), &b[(end / 4 + 1) * 4..])
}

/// (address, arguments) of an OSC message made of strings and floats.
fn decode(data: &[u8]) -> (String, Vec<A>) {
    let (addr, rest) = take(data);
    let (tags, mut rest) = take(rest);
    let mut out = Vec::new();
    for t in tags[1..].chars() {
        if t == 's' {
            let (s, r) = take(rest);
            out.push(A::S(s));
            rest = r;
        } else {
            out.push(A::F(f32::from_be_bytes(rest[..4].try_into().unwrap())));
            rest = &rest[4..];
        }
    }
    (addr, out)
}

struct Rx(UdpSocket);

impl Rx {
    async fn new() -> (Self, u16) {
        let s = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let port = s.local_addr().unwrap().port();
        (Self(s), port)
    }

    async fn got(&self, n: usize) -> Vec<(String, Vec<A>)> {
        let mut out = Vec::new();
        for _ in 0..n {
            let mut buf = [0u8; 2048];
            let (len, _) = tokio::time::timeout(Duration::from_secs(3), self.0.recv_from(&mut buf)).await.expect("a packet arrived").unwrap();
            out.push(decode(&buf[..len]));
        }
        out
    }

    async fn nothing(&self) -> bool {
        let mut buf = [0u8; 2048];
        tokio::time::timeout(Duration::from_millis(150), self.0.recv_from(&mut buf)).await.is_err() // allow-sleep: shows no packet arrives
    }
}

fn open(kind: &str, host: &str, port: u16, extra: Value) -> Arc<dyn Backend> {
    let mut p = Program { id: "main".into(), host: host.into(), port, console: "EX".into(), ..Program::default() };
    if let Some(f) = extra["fade"].as_f64() {
        p.fade = Some(f);
    }
    (backend::kind(kind).unwrap().open)(p, Net::unrouted(), Timing { tap: Duration::from_millis(5), ..Timing::default() })
}

fn s(x: &str) -> A {
    A::S(x.to_owned())
}

const ADDR: &str = "/V3/console/EX/1/playbackButton/panel/0/bank/1/row/0/col/0";

#[test]
fn packets_are_padded_to_four_bytes() {
    assert_eq!(message("/a", &[Arg::Str("true")]), b"/a\0\0,s\0\0true\0\0\0\0", "an OSC string message");
    assert_eq!(message("/a", &[]), b"/a\0\0,\0\0\0", "no arguments");
    assert_eq!(message("/a", &[Arg::Float(1.5), Arg::Str("x")]), b"/a\0\0,fs\0\x3f\xc0\0\0x\0\0\0", "a float and a string");
}

#[test]
fn vista_addresses_and_their_limits() {
    assert_eq!(vista::address_for("EX.1.0.1.0.0", "EX").unwrap(), ADDR, "a full id");
    assert_eq!(vista::address_for("1.0.1.0.0", "EX").unwrap(), ADDR, "an id without the type uses the setting");
    assert_eq!(vista::address_for("1.0.1.0.0", "").unwrap(), ADDR, "and EX when the setting is blank");
    assert_eq!(vista::address_for("SL.2.3.4.5.6", "EX").unwrap(), "/V3/console/SL/2/playbackButton/panel/3/bank/4/row/5/col/6", "another console type");
    for (bad, why) in [("EX.1.0.1.0", "wrong number of parts"), ("EX.1.11.1.0.0", "panel over 10"), ("EX.1.0.101.0.0", "bank over 100"), ("EX.1.0.1.12.0", "row over 11"), ("EX.1.0.1.0.60", "column over 59"),
        ("EX.0.0.1.0.0", "console 0"), ("EX.1.0.1.0.-1", "negative"), ("E X.1.0.1.0.0", "bad type"), ("EX.1.0.1.0.x", "not a number"), ("EX/../1.0.1.0.0", "slashes"), ("EX.1.0.1.0.", "empty"), ("", "nothing")] {
        assert!(vista::address_for(bad, "EX").is_err(), "refused: {why}");
    }
    assert!(vista::address_for("EX.1.99.1.0.0", "EX").unwrap_err().0.contains("panel"), "and it says which number");
}

#[test]
fn lightkey_addresses_refuse_patterns() {
    assert_eq!(lightkey::address_for("My_Control_Panel:Walk-in", "activate").unwrap(), "/live/My_Control_Panel/cue/Walk-in/activate");
    assert_eq!(lightkey::address_for("selected:Verse", "deactivate").unwrap(), "/live/selected/cue/Verse/deactivate");
    for (bad, why) in [("Walk-in", "no page"), ("P:", "no cue"), (":C", "no page name"), ("P:C:D", "two colons"), ("*:C", "wildcard page"), ("P:*", "wildcard cue"), ("P:C?", "pattern char"), ("P:{a,b}", "braces"),
        ("P/Q:C", "slash"), ("P:Walk in", "a space"), ("P:[a]", "brackets")] {
        assert!(lightkey::address_for(bad, "activate").is_err(), "refused: {why}");
    }
    assert!(lightkey::address_for(&format!("P:{}", "x".repeat(65)), "activate").is_err(), "refused: long");
    assert!(lightkey::address_for("Main:Walk-in", "activate").is_ok());
    assert!(lightkey::address_for("P", "activate").unwrap_err().0.contains("Page:Cue"), "a bad id says what is wanted");
}

#[tokio::test]
async fn vista_taps_releases_and_tests() {
    let (rx, port) = Rx::new().await;
    let b = open("vista", "127.0.0.1", port, Value::Null);
    let caps = b.caps();
    assert!(!caps.list && !caps.state && !caps.level, "no list, no state");

    b.press("EX.1.0.1.0.0").await.unwrap();
    assert_eq!(rx.got(2).await, [(ADDR.to_owned(), vec![s("true")]), (ADDR.to_owned(), vec![s("false")])], "a tap: true then false");
    b.release("1.0.1.0.0").await.unwrap();
    assert_eq!(rx.got(1).await, [(ADDR.to_owned(), vec![s("false")])], "release is false");
    assert!(b.press("EX.1.99.1.0.0").await.unwrap_err().0.contains("panel"), "a bad id sends nothing");
    assert!(rx.nothing().await, "nothing arrived");

    let r = b.test().await;
    assert!(r["ok"] == true && r["detail"].as_str().unwrap().contains("cannot tell"), "sent, and says it cannot confirm: {r}");
    assert_eq!(rx.got(1).await, [("/relay/test".to_owned(), vec![])], "a harmless unmatched address");
    let none = open("vista", "", 0, Value::Null);
    let r = none.test().await;
    assert!(r["ok"] == false && r["detail"].as_str().unwrap().contains("address"), "no host: {r}");
    assert!(none.press("EX.1.0.1.0.0").await.unwrap_err().0.contains("address"), "no host, a press");
    let lost = open("vista", "no-such-host.invalid", 8000, Value::Null);
    assert!(lost.press("EX.1.0.1.0.0").await.unwrap_err().0.contains("Could not send"), "a name that does not resolve is a sentence");
}

#[tokio::test]
async fn vista_uses_the_console_type_setting_and_the_default_port() {
    let (rx, port) = Rx::new().await;
    let mut p = Program { id: "main".into(), host: "127.0.0.1".into(), port, console: "SL".into(), ..Program::default() };
    let b = (backend::kind("vista").unwrap().open)(p.clone(), Net::unrouted(), Timing { tap: Duration::from_millis(1), ..Timing::default() });
    b.press("2.0.1.0.0").await.unwrap();
    let got = rx.got(2).await;
    assert_eq!(got[0].0, "/V3/console/SL/2/playbackButton/panel/0/bank/1/row/0/col/0", "a short id takes the type from the setting");
    p.console = String::new();
    assert_eq!(backend::kind("vista").unwrap().default_port, 8000);
}

#[tokio::test]
async fn lightkey_activates_deactivates_and_sends_the_fade() {
    let (rx, port) = Rx::new().await;
    let b = open("lightkey", "127.0.0.1", port, Value::Null);
    assert!(!b.caps().list && !b.caps().state, "no list, no state");
    b.press("Main:Walk-in").await.unwrap();
    assert_eq!(rx.got(1).await, [("/live/Main/cue/Walk-in/activate".to_owned(), vec![])], "activate, no argument when no fade is set");
    b.release("Main:Walk-in").await.unwrap();
    assert_eq!(rx.got(1).await, [("/live/Main/cue/Walk-in/deactivate".to_owned(), vec![])], "release deactivates");
    let timed = open("lightkey", "127.0.0.1", port, serde_json::json!({"fade": 2.5}));
    timed.press("Main:Walk-in").await.unwrap();
    assert_eq!(rx.got(1).await, [("/live/Main/cue/Walk-in/activate".to_owned(), vec![A::F(2.5)])], "a fade time is sent as a float");
    timed.release("Main:Walk-in").await.unwrap();
    assert_eq!(rx.got(1).await, [("/live/Main/cue/Walk-in/deactivate".to_owned(), vec![A::F(2.5)])], "on release too");
    let zero = open("lightkey", "127.0.0.1", port, serde_json::json!({"fade": 0.0}));
    zero.press("Main:Walk-in").await.unwrap();
    assert_eq!(rx.got(1).await, [("/live/Main/cue/Walk-in/activate".to_owned(), vec![A::F(0.0)])], "a zero fade is sent, not dropped");
    assert!(b.press("nope").await.unwrap_err().0.contains("Page:Cue"), "a bad id says what is wanted");
    assert!(rx.nothing().await, "and sends nothing");

    let r = b.test().await;
    assert!(r["ok"] == true && r["detail"].as_str().unwrap().contains("cannot tell"), "sent, and says it cannot confirm: {r}");
    assert_eq!(rx.got(1).await, [("/relay/test".to_owned(), vec![])], "a harmless unmatched address");
    let none = open("lightkey", "", 0, Value::Null);
    assert!(none.test().await["detail"].as_str().unwrap().contains("address"), "no host");
    assert!(none.press("A:B").await.unwrap_err().0.contains("address"), "no host, a press");
    assert_eq!(backend::kind("lightkey").unwrap().default_port, 21600);
}
