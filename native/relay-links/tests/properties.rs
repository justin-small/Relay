//! What holds for any input: the parsers never panic, and what Relay writes it reads back.

use quickcheck::quickcheck;
use relay_links::{modbus, mqtt, serial};
use serde_json::{json, Value};

quickcheck! {
    fn mqtt_decode_takes_no_more_than_it_was_given(bytes: Vec<u8>) -> bool {
        match mqtt::decode(&bytes) {
            Ok(Some((p, used))) => used <= bytes.len() && p.body.len() + 2 <= used,
            _ => true,
        }
    }

    fn a_publication_reads_back(topic: String, payload: Vec<u8>, retain: bool, id: u16) -> bool {
        if topic.len() > 1000 { return true; }
        let sent = mqtt::publish_packet(&topic, &payload, 1, retain, id);
        let (p, used) = mqtt::decode(&sent).unwrap().unwrap();
        used == sent.len() && p.kind == mqtt::PUBLISH && mqtt::published(p.flags, &p.body).unwrap() == (topic, Some(id), payload)
    }

    fn any_publication_body_is_read_or_refused(flags: u8, body: Vec<u8>) -> bool {
        let _ = mqtt::published(flags & 0x0F, &body);
        true
    }

    fn modbus_replies_are_read_or_refused(head: (u8, u8, u8, u8, u8, u8, u8), reply: Vec<u8>, count: u8) -> bool {
        let h = head;
        let _ = modbus::tcp_header([h.0, h.1, h.2, h.3, h.4, h.5, h.6]);
        let count = usize::from(count);
        let _ = modbus::answer(reply.clone(), 3);
        modbus::bits_of(&reply, count).map_or(true, |b| b.len() == count) && modbus::words_of(&reply, count).map_or(true, |w| w.len() == count)
    }

    fn a_terminator_found_is_there(buf: Vec<u8>) -> bool {
        match serial::find(&buf, &[b"\r\n", b"\r"]) {
            Some((at, len)) => &buf[at..at + len] == b"\r\n" || &buf[at..at + len] == b"\r",
            None => !buf.contains(&13),
        }
    }

    fn settings_are_taken_or_refused_and_stay_the_same(kind: String, host: String, port: i64, extra: String) -> bool {
        let raw = json!({"kind": kind, "host": host, "port": port, "device": extra, "baud": port, "parity": extra, "framing": kind, "unit": port, "timeout": extra, "client_id": extra});
        let serial_ok = serial::Settings::clean(&raw).map_or(true, |s| serial::Settings::clean(&s.to_json()).is_ok_and(|t| t.to_json() == s.to_json()));
        let mqtt_ok = mqtt::Settings::clean(&raw).map_or(true, |s| mqtt::Settings::clean(&s.to_json()).is_ok_and(|t| t.to_json() == s.to_json()));
        let _ = modbus::Settings::clean(&raw);
        let _ = serial::Settings::clean(&Value::String(extra));
        serial_ok && mqtt_ok
    }
}

proptest::proptest! {
    #[test]
    fn a_topic_matches_itself_and_the_wildcards_over_it(parts in proptest::collection::vec("[a-z0-9]{1,5}", 1..5), at in 0usize..5) {
        let topic = parts.join("/");
        proptest::prop_assert!(mqtt::valid_topic(&topic) && mqtt::valid_filter(&topic));
        proptest::prop_assert!(mqtt::topic_matches(&topic, &topic));
        proptest::prop_assert!(mqtt::topic_matches("#", &topic));
        let mut one = parts.clone();
        let at = at % one.len();
        one[at] = "+".to_owned();
        proptest::prop_assert!(mqtt::topic_matches(&one.join("/"), &topic));
        let longer = format!("{topic}/x");
        proptest::prop_assert!(!mqtt::topic_matches(&topic, &longer));
    }
}
