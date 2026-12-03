//! The mDNS reader of the network map: replies built here, and any bytes at all.

use std::collections::BTreeMap;

use relay_server::mdnsscan::{build_query, collect, parse, Value, SERVICES, TYPE_A, TYPE_PTR, TYPE_SRV};

fn name(out: &mut Vec<u8>, text: &str) {
    for label in text.split('.') {
        out.push(label.len() as u8);
        out.extend(label.as_bytes());
    }
    out.push(0);
}

fn record(out: &mut Vec<u8>, owner: &str, rtype: u16, data: &[u8]) {
    name(out, owner);
    out.extend(rtype.to_be_bytes());
    out.extend([0, 1, 0, 0, 0, 120]);
    out.extend((data.len() as u16).to_be_bytes());
    out.extend(data);
}

#[test]
fn a_reply_names_the_instance_its_host_and_address() {
    let mut reply = vec![0, 0, 0x84, 0, 0, 0, 0, 3, 0, 0, 0, 0];
    let instance = "BOOTH (Cam 1)._ndi._tcp.local";
    let mut target = Vec::new();
    name(&mut target, instance);
    record(&mut reply, "_ndi._tcp.local", TYPE_PTR, &target);
    let mut srv = vec![0, 0, 0, 0, 0x17, 0x75];
    name(&mut srv, "Booth.local");
    record(&mut reply, instance, TYPE_SRV, &srv);
    record(&mut reply, "booth.local", TYPE_A, &[10, 0, 0, 7]);
    let mut found = BTreeMap::new();
    collect(&[reply], &mut found);
    let f = &found[instance];
    assert_eq!((f.label(), f.host.as_str(), f.port, f.ips.as_slice()), ("BOOTH (Cam 1)", "booth.local", Some(6005), &["10.0.0.7".to_owned()][..]));
}

#[test]
fn a_pointer_that_loops_reads_as_nothing() {
    let mut reply = vec![0, 0, 0x84, 0, 0, 0, 0, 1, 0, 0, 0, 0];
    reply.extend([0xC0, 12, 0, 12, 0, 1, 0, 0, 0, 1, 0, 2, 0xC0, 12]);
    assert!(parse(&reply).is_empty());
}

#[test]
fn the_question_asks_for_every_service() {
    let q = build_query(&SERVICES.map(|s| (s, TYPE_PTR)));
    assert_eq!(u16::from_be_bytes([q[4], q[5]]), 5);
    assert!(parse(&q).is_empty(), "a question is not an answer");
}

quickcheck::quickcheck! {
    fn any_packet_is_read_without_trouble(packets: Vec<Vec<u8>>) -> bool {
        let mut found = BTreeMap::new();
        collect(&packets, &mut found);
        packets.iter().all(|p| parse(p).iter().all(|r| !matches!(&r.value, Value::Ptr(n) if n.chars().count() > 253)))
    }
}

#[test]
fn link_speed_is_read_from_ifconfig_and_from_bits() {
    let said = "en0: flags=8863<UP> mtu 1500\n\tmedia: autoselect (1000baseT <full-duplex>)\n\tstatus: active\nen1: flags=8863<UP> mtu 1500\n\tmedia: autoselect <full-duplex>\nen5: flags=8863<UP> mtu 9000\n\tmedia: autoselect (10Gbase-T <full-duplex>)\nen6: flags=8863<UP> mtu 1500\n\tmedia: 2.5Gbase-T\n";
    let speeds = relay_server::netinfo::ifconfig_speeds(said);
    assert_eq!((speeds.get("en0"), speeds.get("en1"), speeds.get("en5"), speeds.get("en6")), (Some(&1000), None, Some(&10000), Some(&2500)));
    assert_eq!(relay_server::netinfo::mbps(1_000_000_000), Some(1000));
    assert_eq!((relay_server::netinfo::mbps(0), relay_server::netinfo::mbps(u64::MAX)), (None, None));
}

quickcheck::quickcheck! {
    fn any_ifconfig_output_is_read(text: String) -> bool {
        relay_server::netinfo::ifconfig_speeds(&text).len() <= text.lines().count()
    }
}
