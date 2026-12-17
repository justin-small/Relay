#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! Whatever bytes and settings arrive: the parsers never panic, what is built reads back, and the settings stay bounded and settle.

use quickcheck::quickcheck;
use relay_module_dmx::packet::{artnet, parse_artnet, parse_poll_reply, parse_sacn, sacn, Sender, SLOTS};
use relay_module_dmx::settings::{clean_settings, from_hex, to_hex, MAX_POLL_TARGETS, MAX_UNIVERSES};
use serde_json::{json, Value};

fn levels(seed: &[u8]) -> Box<[u8; SLOTS]> {
    let mut out = Box::new([0u8; SLOTS]);
    for (to, from) in out.iter_mut().zip(seed.iter().cycle()) {
        *to = *from;
    }
    out
}

quickcheck! {
    fn junk_never_panics(data: Vec<u8>) -> bool {
        let _ = (parse_artnet(&data), parse_sacn(&data), parse_poll_reply(&data));
        true
    }

    fn a_damaged_reply_never_panics(at: usize, value: u8, cut: usize, ports: u8) -> bool {
        let mut reply = vec![0u8; 239];
        reply[..8].copy_from_slice(b"Art-Net\0");
        reply[8..10].copy_from_slice(&[0x00, 0x21]);
        reply[173] = ports;
        reply[174..178].fill(0xc0);
        let at = at % reply.len();
        reply[at] = value;
        reply.truncate(cut % (reply.len() + 1));
        parse_poll_reply(&reply).is_none_or(|n| n.outputs.len() <= 4 && n.inputs.len() <= 4 && n.outputs.iter().chain(&n.inputs).all(|u| *u <= 32767))
    }

    fn poll_targets_are_bounded_and_settle(targets: Vec<String>, octets: Vec<u8>) -> bool {
        let mut list: Vec<Value> = targets.iter().map(|t| json!(t)).collect();
        list.extend(octets.chunks(4).map(|o| json!(o.iter().map(u8::to_string).collect::<Vec<_>>().join("."))));
        let once = clean_settings(&json!({"poll_targets": list}));
        let kept = once["poll_targets"].as_array().unwrap();
        kept.len() <= MAX_POLL_TARGETS && kept.iter().all(|t| t.as_str().is_some_and(|t| t.parse::<std::net::Ipv4Addr>().is_ok())) && clean_settings(&once) == once
    }

    fn a_damaged_packet_never_panics(at: usize, value: u8, cut: usize) -> bool {
        let levels = levels(&[value]);
        let from = Sender { cid: &[7; 16], name: "x", priority: 100 };
        for mut p in [artnet(1, 2, &levels), sacn(&from, 1, 2, &levels, false)] {
            let at = at % p.len();
            p[at] = value;
            p.truncate(cut % (p.len() + 1));
            let _ = (parse_artnet(&p), parse_sacn(&p));
        }
        true
    }

    fn what_is_built_reads_back(universe: u16, seed: Vec<u8>, priority: u8) -> bool {
        let levels = levels(&seed);
        let (a, s) = (universe % 32768, universe % 63999 + 1);
        let art = parse_artnet(&artnet(a, 1, &levels)).unwrap();
        let from = Sender { cid: &[3; 16], name: "Relay", priority };
        let packet = sacn(&from, s, 9, &levels, false);
        let e = parse_sacn(&packet).unwrap();
        packet.len() == 638 && art.universe == a && art.levels == levels && e.universe == s && e.levels == levels && e.priority == priority.min(200) && e.cid == [3; 16] && e.name == "Relay"
    }

    fn hex_round_trips_and_junk_is_refused(seed: Vec<u8>, text: String) -> bool {
        let levels = levels(&seed);
        from_hex(&to_hex(&levels)) == Some(levels) && (from_hex(&text).is_none() || text.len() == SLOTS * 2)
    }

    fn settings_are_bounded_and_settle(numbers: Vec<i64>, priority: i64, to: String) -> bool {
        let universes: Vec<Value> = numbers.iter().map(|n| json!({"proto": if n % 2 == 0 { "sacn" } else { "artnet" }, "universe": n % 70000, "name": to})).collect();
        let once = clean_settings(&json!({"universes": universes, "priority": priority, "send_to": to}));
        let p = once["priority"].as_i64().unwrap();
        once["universes"].as_array().unwrap().len() <= MAX_UNIVERSES && (1..=200).contains(&p) && clean_settings(&once) == once
    }
}
