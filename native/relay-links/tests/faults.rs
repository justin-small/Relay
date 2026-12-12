#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! Peers that misbehave: a Modbus device that keeps answering something else, and an MQTT broker that refuses a
//! subscription, plus a handler too slow to keep up.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use relay_core::Net;
use relay_links::{modbus, mqtt, serial};
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;

const SOON: Duration = Duration::from_secs(5);
const QUICK: (Duration, Duration) = (Duration::from_millis(20), Duration::from_millis(100));

#[tokio::test]
async fn modbus_gives_up_on_a_device_that_keeps_answering_other_requests() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();
        let mut request = [0u8; 12];
        sock.read_exact(&mut request).await.unwrap();
        let stale = modbus::frame(modbus::Framing::Tcp, 9999, 1, &[modbus::READ_HOLDING, 2, 0, 7]);
        // Faster than the request's time limit, so no single read ever times out.
        while sock.write_all(&stale).await.is_ok() {
            tokio::time::sleep(Duration::from_millis(20)).await; // allow-sleep: the chatty device's own pace
        }
    });
    let settings = serial::Settings::clean(&json!({"kind": "tcp", "host": "127.0.0.1", "port": port})).unwrap();
    let link = Arc::new(serial::Link::with_backoff(settings, Net::unrouted(), "connections", QUICK));
    link.start().await;
    assert!(link.wait_connected(SOON).await);
    let client = modbus::Client::new(Arc::clone(&link), modbus::Settings::clean(&json!({"timeout": 1, "retries": 0})).unwrap());
    let got = tokio::time::timeout(SOON, client.read_holding_registers(0, 1, None)).await.expect("one deadline for the whole request");
    assert_eq!(got.unwrap_err().message, "The device did not answer in time.");
    link.close().await;
}

/// A broker for one client at a time: refuses filters starting with `no/` (and the second subscription to `twice`),
/// reports every filter asked for, and hands publications back.
async fn broker(mut sock: TcpStream, asked: mpsc::UnboundedSender<String>, seen: Arc<Mutex<Vec<String>>>) {
    let mut buf = Vec::new();
    loop {
        let Ok(decoded) = mqtt::decode(&buf) else { return };
        let Some((p, used)) = decoded else {
            let mut chunk = [0u8; 512];
            let Ok(n @ 1..) = sock.read(&mut chunk).await else { return };
            buf.extend_from_slice(&chunk[..n]);
            continue;
        };
        buf.drain(..used);
        let out = match p.kind {
            mqtt::CONNECT => mqtt::packet(mqtt::CONNACK, 0, &[0, 0]),
            mqtt::SUBSCRIBE => {
                let filter = String::from_utf8_lossy(&p.body[4..p.body.len() - 1]).into_owned();
                let repeat = {
                    let mut seen = seen.lock().unwrap();
                    seen.push(filter.clone());
                    seen.iter().filter(|f| **f == filter).count() > 1
                };
                let refused = filter.starts_with("no/") || (filter == "twice" && repeat);
                let _ = asked.send(filter);
                mqtt::packet(mqtt::SUBACK, 0, &[p.body[0], p.body[1], if refused { 0x80 } else { 1 }])
            }
            mqtt::PINGREQ => mqtt::packet(mqtt::PINGRESP, 0, &[]),
            mqtt::PUBLISH => {
                let (topic, id, payload) = mqtt::published(p.flags, &p.body).unwrap();
                // The message first, so it reaches the handler before the acknowledgement does.
                let mut out = mqtt::publish_packet(&topic, &payload, 0, false, 0);
                out.extend(id.map_or_else(Vec::new, |id| mqtt::packet(mqtt::PUBACK, 0, &id.to_be_bytes())));
                out
            }
            _ => continue,
        };
        if sock.write_all(&out).await.is_err() {
            return;
        }
    }
}

async fn client() -> (mqtt::Client, mpsc::UnboundedReceiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (asked_tx, asked) = mpsc::unbounded_channel();
    let seen = Arc::new(Mutex::new(Vec::new()));
    tokio::spawn(async move {
        while let Ok((sock, _)) = listener.accept().await {
            tokio::spawn(broker(sock, asked_tx.clone(), Arc::clone(&seen)));
        }
    });
    let settings = mqtt::Settings::clean(&json!({"host": "127.0.0.1", "port": port})).unwrap();
    (mqtt::Client::with_backoff(settings, Net::unrouted(), "connections", QUICK), asked)
}

fn heard() -> (mqtt::Handler, mpsc::UnboundedReceiver<Vec<u8>>) {
    let (tx, rx) = mpsc::unbounded_channel();
    (Arc::new(move |_: &str, p: &[u8], _| drop(tx.send(p.to_vec()))), rx)
}

#[tokio::test]
async fn a_refused_filter_does_not_stop_the_others_being_subscribed_again() {
    let (client, mut asked) = client().await;
    for filter in ["a", "no/b", "z"] {
        client.subscribe(filter, 1, heard().0).await.unwrap();
    }
    client.start().await;
    let mut got = Vec::new();
    while got.len() < 3 {
        got.push(tokio::time::timeout(SOON, asked.recv()).await.unwrap().unwrap());
    }
    assert_eq!(got, ["a", "no/b", "z"]);
    client.close().await;
}

#[tokio::test]
async fn a_failed_subscribe_keeps_the_handler_that_was_there() {
    let (client, _asked) = client().await;
    client.start().await;
    assert!(client.wait_connected(SOON).await);
    let (first, mut to_first) = heard();
    client.subscribe("twice", 1, first).await.unwrap();
    assert!(client.subscribe("twice", 1, heard().0).await.is_err());
    client.publish("twice", b"still here", 1, false).await.unwrap();
    assert_eq!(tokio::time::timeout(SOON, to_first.recv()).await.unwrap().unwrap(), b"still here");
    client.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_slow_handler_does_not_hold_up_acknowledgements() {
    let (client, _asked) = client().await;
    client.start().await;
    assert!(client.wait_connected(SOON).await);
    let (release, held) = std::sync::mpsc::channel::<()>();
    let held = Mutex::new(held);
    client.subscribe("slow", 1, Arc::new(move |_: &str, _: &[u8], _| {
        let _ = held.lock().unwrap().recv();
    })).await.unwrap();
    // The broker sends the message before the acknowledgement: with the handler run by the reader, this would time out.
    tokio::time::timeout(SOON, client.publish("slow", b"x", 1, false)).await.unwrap().unwrap();
    drop(release);
    client.close().await;
}
