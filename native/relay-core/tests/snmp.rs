#![allow(clippy::unwrap_used, clippy::indexing_slicing, reason = "a test panics to fail")]
//! The SNMP codec (#709, #710): what is written reads back, nothing arriving off the network can break it, and a walk
//! against a device on this computer ends.

use std::time::Duration;

use quickcheck::quickcheck;
use relay_core::snmp::{self, Value};
use tokio::net::UdpSocket;

const NAME: &[u32] = &[1, 3, 6, 1, 2, 1, 1, 5, 0];
const BIG: &[u32] = &[1, 3, 6, 1, 4, 1, 318, 4_000_000_000];

#[test]
fn every_kind_of_value_reads_back() {
    let values = [Value::Int(-129), Value::Int(0), Value::Int(i64::MIN), Value::Count(u64::from(u32::MAX)), Value::Bytes(vec![b'x'; 300]), Value::Id(BIG.to_vec()), Value::Missing];
    let binds: Vec<(&[u32], &Value)> = values.iter().map(|v| (BIG, v)).collect();
    let reply = snmp::parse(&snmp::response("public", 7, &binds)).unwrap();
    assert_eq!(reply.id, 7);
    assert_eq!(reply.binds.iter().map(|(o, v)| (o.clone(), v.clone())).collect::<Vec<_>>(), values.iter().map(|v| (BIG.to_vec(), v.clone())).collect::<Vec<_>>());
    assert_eq!(snmp::read_request(&snmp::request(true, "secret", 9, &[NAME])), Some((true, "secret".to_owned(), 9, vec![NAME.to_vec()])));
}

quickcheck! {
    fn any_bytes_are_safe(data: Vec<u8>) -> bool {
        let _ = (snmp::parse(&data), snmp::read_request(&data));
        true
    }

    fn a_changed_answer_is_safe(at: usize, byte: u8, cut: usize) -> bool {
        let mut packet = snmp::response("public", 1, &[(NAME, &Value::Bytes(b"switch".to_vec()))]);
        let at = at % packet.len();
        packet[at] = byte;
        let _ = snmp::parse(&packet[..=cut % packet.len()]);
        true
    }

    fn text_has_no_control_characters(bytes: Vec<u8>) -> bool {
        !Value::Bytes(bytes).text().chars().any(char::is_control)
    }
}

#[tokio::test]
async fn a_walk_ends_at_the_end_of_the_table_and_ignores_a_device_that_repeats_itself() {
    let device = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let ours = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let address = device.local_addr().unwrap();
    tokio::spawn(async move {
        let mut buffer = vec![0; snmp::DATAGRAM_MAX];
        loop {
            let (len, from) = device.recv_from(&mut buffer).await.unwrap();
            let (_, community, id, oids) = snmp::read_request(&buffer[..len]).unwrap();
            assert_eq!(community, "public");
            // Always answers with row 2: forward the first time, stuck after that.
            let row = [oids[0][0], oids[0][1], 2];
            let _ = device.send_to(&snmp::response("public", id, &[(&row, &Value::Int(5))]), from).await;
        }
    });
    let got = snmp::walk(&ours, address, "public", &[1, 3], 100, Duration::from_secs(2)).await;
    assert_eq!(got, vec![(vec![1, 3, 2], Value::Int(5))]);
}
