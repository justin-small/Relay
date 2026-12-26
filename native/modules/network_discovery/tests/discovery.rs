#![allow(clippy::unwrap_used, clippy::indexing_slicing, reason = "a test panics to fail")]
//! Network discovery (#709): what it will search, how it joins what it hears, and a search of a device played here.

use std::path::Path;
use std::sync::Arc;

use quickcheck::quickcheck;
use relay_core::snmp::{self, Value};
use relay_core::store::PlainStore;
use relay_core::{Config, Host, Shutdown};
use relay_module_network_discovery::found::{self, Seen};
use relay_module_network_discovery::service::Service;
use relay_module_network_discovery::{scope, settings};
use serde_json::json;
use tokio::net::UdpSocket;

#[test]
fn only_private_ranges_are_searched() {
    assert_eq!(scope::addresses(&["192.168.1.0/30".to_owned()]).len(), 2);
    assert_eq!(scope::addresses(&["10.0.0.5".to_owned(), "10.0.0.5/32".to_owned()]).len(), 1);
    assert!(["8.8.8.8", "10.0.0.0/8", "10.0.0.0/33", "switch", "::1", ""].iter().all(|r| scope::range(r).is_none()));
    let wide: Vec<String> = (0..8).map(|n| format!("10.{n}.0.0/22")).collect();
    assert_eq!(scope::addresses(&wide).len(), scope::MOST);
}

quickcheck! {
    fn any_range_text_is_safe_and_bounded(text: String) -> bool {
        scope::addresses(&[text]).len() <= scope::MOST
    }
}

#[test]
fn a_neighbour_port_is_text_a_mac_or_hex_never_garbage() {
    use relay_module_network_discovery::service::port_name;
    assert_eq!(port_name(&Value::Bytes(b"Port 16".to_vec())), "Port 16");
    assert_eq!(port_name(&Value::Bytes(vec![0x78, 0x45, 0x58, 0xe6, 0xf0, 0x7a])), "78:45:58:e6:f0:7a");
    assert_eq!(port_name(&Value::Bytes(vec![0xd9, 0x20, 0x0a])), "d9:20:0a");
    assert_eq!(port_name(&Value::Missing), "");
}

fn seen(ip: &str, name: &str, mac: &str) -> Seen {
    Seen { ip: ip.to_owned(), name: name.to_owned(), macs: if mac.is_empty() { Vec::new() } else { vec![mac.to_owned()] }, ..Seen::default() }
}

#[test]
fn one_device_is_one_entry_and_a_silent_one_stays() {
    let mut known = Vec::new();
    found::merge(&mut known, &[seen("10.0.0.1", "core", "aa:00:00:00:00:01"), seen("10.0.1.1", "core", "aa:00:00:00:00:01")], 100);
    assert_eq!(known.len(), 1);
    assert_eq!(known[0]["ips"], json!(["10.0.0.1", "10.0.1.1"]), "two addresses, one device");

    // The address moves to another box; the switch did not answer this time.
    found::merge(&mut known, &[seen("10.0.0.1", "desk", "aa:00:00:00:00:02")], 200);
    assert_eq!(known.len(), 2);
    let core = known.iter().find(|d| d["name"] == "core").unwrap();
    assert_eq!((core["last"].as_u64(), &core["ips"]), (Some(100), &json!(["10.0.1.1"])));
    assert_eq!(core["note"], "Its address 10.0.0.1 now belongs to desk.");
}

/// #1227: an identical box put in the place of another, as far as SNMP lets it be told apart.
#[test]
fn a_replacement_is_its_own_device_or_says_it_may_be_one() {
    let first = || {
        let mut known = Vec::new();
        found::merge(&mut known, &[seen("10.0.0.5", "stagebox", "aa:00:00:00:00:01")], 100);
        known
    };
    // Its hardware address is read: a second device, and the old one stays, not heard and without the address.
    let mut known = first();
    found::merge(&mut known, &[seen("10.0.0.5", "stagebox", "aa:00:00:00:00:02")], 200);
    assert_eq!(known.iter().map(|d| (d["macs"][0].clone(), d["ips"].clone(), d["last"].clone())).collect::<Vec<_>>(), [
        (json!("aa:00:00:00:00:02"), json!(["10.0.0.5"]), json!(200)),
        (json!("aa:00:00:00:00:01"), json!([]), json!(100)),
    ]);

    // Not read, and at a new address: one entry that says what it was matched by, for as long as that is all there is.
    let mut known = first();
    for now in [200, 300] {
        found::merge(&mut known, &[seen("10.0.0.9", "stagebox", "")], now);
        assert_eq!((known.len(), &known[0]["note"], &known[0]["ips"]), (1, &json!(found::NAME_ONLY), &json!(["10.0.0.9"])));
    }
    // Then it is read. Another box: the old one is listed apart. The same box: the note goes.
    let mut same = known.clone();
    found::merge(&mut known, &[seen("10.0.0.9", "stagebox", "aa:00:00:00:00:02")], 400);
    assert_eq!((known.len(), &known[0]["note"], &known[0]["macs"]), (2, &json!(""), &json!(["aa:00:00:00:00:02"])));
    found::merge(&mut same, &[seen("10.0.0.9", "stagebox", "aa:00:00:00:00:01")], 400);
    assert_eq!((same.len(), &same[0]["note"]), (1, &json!("")));

    // At its old address a missed reading is only that.
    let mut known = first();
    found::merge(&mut known, &[seen("10.0.0.5", "stagebox", "")], 200);
    assert_eq!((known.len(), &known[0]["note"]), (1, &json!("")));

    // Two alike in one search, neither giving a hardware address, cannot be told from one box on two addresses.
    let mut known = Vec::new();
    found::merge(&mut known, &[seen("10.0.0.5", "stagebox", ""), seen("10.0.0.6", "stagebox", "")], 100);
    assert_eq!((known.len(), &known[0]["ips"]), (1, &json!(["10.0.0.5", "10.0.0.6"])));
}

#[test]
fn a_switch_neighbour_is_joined_to_its_port() {
    let mut switch = seen("10.0.0.2", "sw", "aa:00:00:00:00:03");
    switch.services = 2;
    switch.neighbours = vec![(7, "desk".to_owned(), "eth0".to_owned())];
    let mut known = Vec::new();
    found::merge(&mut known, &[switch, seen("10.0.0.3", "desk", "aa:00:00:00:00:04")], 1);
    let gear = found::gear(&known, 1);
    let desk = gear.iter().find(|d| d["name"] == "desk").unwrap();
    assert_eq!((&desk["uplink_mac"], &desk["uplink_port"]), (&json!("aa:00:00:00:00:03"), &json!(7)));
    assert_eq!(gear.iter().find(|d| d["name"] == "sw").unwrap()["kind"], "switch");
}

#[test]
fn a_silent_neighbour_is_listed_and_old_answers_say_so_and_keep_their_tables() {
    let mut switch = seen("10.0.0.2", "sw", "aa:00:00:00:00:03");
    switch.services = 2;
    switch.neighbours = vec![(3, "camera-1".to_owned(), "eth0".to_owned()), (4, "not a host name".to_owned(), String::new())];
    let mut known = Vec::new();
    found::merge(&mut known, &[switch], 100);
    // Its tables time out on the next search. Name and services come in one request, so it still says it is a switch.
    let mut quiet = seen("10.0.0.2", "sw", "");
    quiet.services = 2;
    found::merge(&mut known, &[quiet], 200);
    assert_eq!(known[0]["macs"], json!(["aa:00:00:00:00:03"]));

    let gear = found::gear(&known, 200);
    assert_eq!(gear.len(), 2);
    assert_eq!((&gear[1]["name"], &gear[1]["uplink_port"], &gear[1]["missed"]), (&json!("camera-1"), &json!(3), &json!(false)));
    let later = found::gear(&known, 300);
    assert_eq!((&later[0]["missed"], &later[0]["last_seen"]), (&json!(true), &json!(200)), "a later search did not hear it");
}

#[test]
fn ranges_past_the_limit_are_counted() {
    assert_eq!(scope::left_out(&["192.168.1.0/24".to_owned()]), 0);
    let five: Vec<String> = (0..5).map(|n| format!("10.0.{n}.0/24")).collect();
    assert_eq!(scope::left_out(&five), 5 * 254 - scope::MOST);
}

#[tokio::test]
async fn a_search_finds_a_device_and_keeps_it() {
    let dir = std::env::temp_dir().join(format!("relay-discovery-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("config.json"), "{}").unwrap();
    let config = Arc::new(Config::load(Path::new(&dir.join("config.json"))).unwrap());

    let device = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let port = device.local_addr().unwrap().port();
    tokio::spawn(async move {
        let mut buffer = vec![0; snmp::DATAGRAM_MAX];
        loop {
            let (len, from) = device.recv_from(&mut buffer).await.unwrap();
            let (next, community, id, oids) = snmp::read_request(&buffer[..len]).unwrap();
            let name = Value::Bytes(b"stage-switch".to_vec());
            let mac = Value::Bytes(vec![0xAA, 0, 0, 0, 0, 9]);
            let binds: Vec<(Vec<u32>, &Value)> = if next {
                // One row in the address table, nothing anywhere else.
                let table = [1, 3, 6, 1, 2, 1, 2, 2, 1, 6];
                if oids[0] == table { vec![([table.as_slice(), &[1]].concat(), &mac)] } else { vec![(oids[0].clone(), &Value::Missing)] }
            } else {
                vec![(oids[1].clone(), &name)]
            };
            let binds: Vec<(&[u32], &Value)> = binds.iter().map(|(o, v)| (o.as_slice(), *v)).collect();
            let _ = device.send_to(&snmp::response(&community, id, &binds), from).await;
        }
    });

    let host = Host::new(Shutdown::new()).with_store(Arc::new(PlainStore(Arc::clone(&config))));
    host.replace_settings("network_discovery", &json!({"ranges": ["127.0.0.1"], "community": "secret"})).unwrap();
    let service = Service::on_port(host, port);
    assert_eq!(service.gear(), None, "nothing to say before the first search");
    service.search().await;

    let view = service.view();
    assert_eq!(view["found"][0]["name"], "stage-switch");
    assert_eq!(view["found"][0]["macs"], json!(["aa:00:00:00:00:09"]));
    assert!(!view.to_string().contains("secret"));
    assert_eq!(service.gear().unwrap()["devices"][0]["ips"], json!(["127.0.0.1"]));
    assert!(settings::public(&service.settings()).get("found").is_none());
    let _ = std::fs::remove_dir_all(&dir);
}
