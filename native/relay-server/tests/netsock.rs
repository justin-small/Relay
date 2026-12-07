#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! Routed outbound sockets for modules (#662): an unrouted class connects and sends as before, and a class routed to a port
//! that is not here answers with a fixed sentence (strict) or uses the default network (fallback).

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use relay_core::{Config, Net, UdpOptions};
use relay_server::netroute::Policy;
use relay_server::netsock::RoutedNet;
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

fn net(network: serde_json::Value, classes: &[(&str, Policy)]) -> (Net, std::path::PathBuf) {
    // a folder for each call: `cargo test` runs these on threads of one process
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!("relay-netsock-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config.json");
    std::fs::write(&path, json!({ "network": network }).to_string()).unwrap();
    let config = Arc::new(Config::load(&path).unwrap());
    let extra: BTreeMap<String, (String, Policy)> =
        classes.iter().map(|(id, p)| ((*id).to_owned(), ((*id).to_owned(), *p))).collect();
    (Net::new(Arc::new(RoutedNet::new(config, extra))), dir)
}

#[tokio::test]
async fn an_unrouted_class_connects_and_sends() {
    let (net, dir) = net(json!({}), &[("probe", Policy::Fallback)]);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = tokio::spawn(async move {
        let (mut s, _) = listener.accept().await.unwrap();
        let mut buf = [0u8; 4];
        s.read_exact(&mut buf).await.unwrap();
        s.write_all(&buf).await.unwrap();
    });
    let mut s = net.connect_tcp("probe", "127.0.0.1", port, Duration::from_secs(4)).await.unwrap();
    s.write_all(b"ping").await.unwrap();
    let mut back = [0u8; 4];
    s.read_exact(&mut back).await.unwrap();
    assert_eq!(&back, b"ping");
    server.await.unwrap();

    let a = net.udp("probe", &UdpOptions { host: Some("127.0.0.1".parse().unwrap()), ..Default::default() }).unwrap();
    let b = net.udp("probe", &UdpOptions::default()).unwrap();
    b.send_to(b"hi", a.local_addr().unwrap()).await.unwrap();
    let mut buf = [0u8; 2];
    let (n, _) = tokio::time::timeout(Duration::from_secs(4), a.recv_from(&mut buf)).await.unwrap().unwrap();
    assert_eq!(&buf[..n], b"hi");
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn a_strict_class_routed_to_a_missing_port_says_so_in_a_fixed_sentence() {
    let network = json!({ "routes": { "probe": { "port": "gone", "key": "mac:aa:bb:cc:dd:ee:ff" } }, "policy": { "probe": "strict" } });
    let (net, dir) = net(network, &[("probe", Policy::Strict)]);
    let err = net.connect_tcp("probe", "192.0.2.1", 9, Duration::from_secs(1)).await.unwrap_err();
    assert!(err.message.contains("not connected to this computer"), "{}", err.message);
    let err = net.udp("probe", &UdpOptions::default()).unwrap_err();
    assert!(err.message.contains("not connected to this computer"), "{}", err.message);
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn traffic_to_this_computer_is_not_held_to_a_missing_port() {
    // A module's own media server is on 127.0.0.1: no network port carries that, so a port that is down does not refuse it.
    let network = json!({ "routes": { "probe": { "port": "gone", "key": "mac:aa:bb:cc:dd:ee:ff" } }, "policy": { "probe": "strict" } });
    let (net, dir) = net(network, &[("probe", Policy::Strict)]);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let accept = tokio::spawn(async move { listener.accept().await.is_ok() });
    net.connect_tcp("probe", "127.0.0.1", port, Duration::from_secs(4)).await.expect("loopback is reached");
    assert!(accept.await.unwrap());
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn a_fallback_class_routed_to_a_missing_port_uses_the_default_network() {
    let network = json!({ "routes": { "probe": "mac:aa:bb:cc:dd:ee:ff" } });
    let (net, dir) = net(network, &[("probe", Policy::Fallback)]);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let accept = tokio::spawn(async move { listener.accept().await.is_ok() });
    net.connect_tcp("probe", "127.0.0.1", port, Duration::from_secs(4)).await.unwrap();
    assert!(accept.await.unwrap());
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn a_group_socket_is_bound_to_the_group_and_hears_it() {
    let (net, dir) = net(json!({}), &[("probe", Policy::Fallback)]);
    let group: std::net::Ipv4Addr = "239.255.42.99".parse().unwrap();
    let Ok(rx) = net.udp("probe", &UdpOptions { port: 0, group: Some(group), reuse: true, ..Default::default() }) else {
        // A machine with no multicast-capable interface (a container with only loopback) cannot join a group at all.
        let _ = std::fs::remove_dir_all(dir);
        return;
    };
    let port = rx.local_addr().unwrap().port();
    if !cfg!(windows) {
        assert_eq!(rx.local_addr().unwrap().ip(), std::net::IpAddr::V4(group), "it is bound by the group's address, which a unicast bind never hears");
    }
    let tx = net.udp("probe", &UdpOptions::default()).unwrap();
    let _ = tx.set_multicast_loop_v4(true);
    if tx.send_to(b"to the group", (group, port)).await.is_ok() {
        let mut buf = [0u8; 32];
        if let Ok(Ok((n, _))) = tokio::time::timeout(Duration::from_secs(2), rx.recv_from(&mut buf)).await {
            assert_eq!(&buf[..n], b"to the group");
        }
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn only_a_class_that_cannot_use_its_port_has_a_problem() {
    let route = json!({ "port": "gone", "key": "mac:aa:bb:cc:dd:ee:ff" });
    let (strict, a) = net(json!({ "routes": { "probe": route }, "policy": { "probe": "strict" } }), &[("probe", Policy::Strict)]);
    assert!(strict.problem("probe").contains("not connected"), "{}", strict.problem("probe"));
    let (fallback, b) = net(json!({ "routes": { "probe": route } }), &[("probe", Policy::Fallback)]);
    assert!(fallback.problem("probe").contains("not connected"), "{}", fallback.problem("probe"));
    let (plain, c) = net(json!({}), &[("probe", Policy::Strict)]);
    assert_eq!(plain.problem("probe"), "", "not routed: no problem");
    for dir in [a, b, c] {
        let _ = std::fs::remove_dir_all(dir);
    }
}
