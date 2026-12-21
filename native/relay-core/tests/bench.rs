//! A "Test against my gear" report may be attached to an issue (#936): no address or secret may survive scrubbing.

use std::net::Ipv4Addr;

use quickcheck::{quickcheck, TestResult};
use relay_core::bench::{scrub, trace, Dir, Tap, TEXT};

quickcheck! {
    fn no_ipv4_address_survives(before: String, ip: (u8, u8, u8, u8), port: Option<u16>, after: String) -> bool {
        let address = Ipv4Addr::new(ip.0, ip.1, ip.2, ip.3).to_string();
        let port = port.map_or_else(String::new, |p| format!(":{p}"));
        !scrub(&format!("{before} {address}{port} {after}"), &[]).split_whitespace().any(|w| w == format!("{address}{port}"))
    }

    fn no_secret_survives(before: String, secret: String, after: String) -> TestResult {
        // A secret made of the marker's own letters would be "found" inside the marker.
        if secret.chars().count() < 2 || TEXT.contains(&secret) || "<address>".contains(&secret) || secret.contains(['<', '>']) {
            return TestResult::discard();
        }
        let out = scrub(&format!("{before}{secret}{after}"), &[&secret]);
        TestResult::from_bool(!out.split(TEXT).any(|part| part.contains(&secret)))
    }
}

#[test]
fn every_kind_of_address_is_taken_out() {
    for address in ["192.168.1.50", "10.0.0.5:49280", "fe80::1c2b:3a4d", "00:1b:2c:3d:4e:5f", "00-1B-2C-3D-4E-5F"] {
        assert_eq!(scrub(&format!("to {address}."), &[]), "to <address>.");
    }
    assert!(!scrub("tcp:10.0.0.5", &[]).contains("10.0.0.5"));
    assert_eq!(scrub("fader -12.5 scene 3", &[]), "fader -12.5 scene 3");
}

#[test]
fn the_trace_is_scrubbed_and_bounded() {
    let out = trace(vec![(3, Dir::Sent, "hello FOH desk at 10.1.2.3".to_owned())], &["FOH desk"]);
    assert_eq!(out[0]["data"], "hello <text> at <address>");
    assert_eq!(out[0]["dir"], "sent");

    let tap = Tap::new();
    tap.record(Dir::Heard, b"hello");
    for _ in 0..5000 {
        tap.record(Dir::Heard, &[0; 8192]);
    }
    tap.record(Dir::Sent, b"asked");
    let kept = tap.take();
    assert!(kept.iter().any(|f| f.bytes == b"asked"), "one direction never pushes out the other");
    assert!(kept.iter().any(|f| f.bytes == b"hello"), "the handshake is kept");
    assert!(!kept.is_empty() && kept.iter().map(|f| f.bytes.len()).sum::<usize>() <= 256 * 1024);
    assert!(tap.take().is_empty());
}
