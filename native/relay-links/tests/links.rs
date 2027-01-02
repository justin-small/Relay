#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! The transports against devices and brokers played by the test, over real sockets (and real TLS for MQTT).

use std::sync::Arc;
use std::time::Duration;

use relay_core::Net;
use relay_links::{modbus, mqtt, serial};
use serde_json::json;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, UdpSocket};
use tokio::sync::mpsc;
use tokio_rustls::rustls::pki_types::PrivatePkcs8KeyDer;
use tokio_rustls::rustls::ServerConfig;
use tokio_rustls::TlsAcceptor;

const SOON: Duration = Duration::from_secs(5);
const QUICK: (Duration, Duration) = (Duration::from_millis(20), Duration::from_millis(100));

async fn listener() -> (TcpListener, u16) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    (l, port)
}

fn tcp(port: u16) -> serial::Settings {
    serial::Settings::clean(&json!({"kind": "tcp", "host": "127.0.0.1", "port": port})).unwrap()
}

async fn linked(port: u16) -> serial::Link {
    let link = serial::Link::with_backoff(tcp(port), Net::unrouted(), "connections", QUICK);
    link.start().await;
    assert!(link.wait_connected(SOON).await, "{:?}", link.state());
    link
}

/// A reply's end is found when it arrives in two pieces, though only what is new is searched.
#[tokio::test]
async fn a_terminator_split_between_two_reads_is_found() {
    let (l, port) = listener().await;
    let (go, mut wait) = mpsc::unbounded_channel::<()>();
    tokio::spawn(async move {
        let (mut sock, _) = l.accept().await.unwrap();
        let mut buf = [0u8; 64];
        let _ = sock.read(&mut buf).await.unwrap();
        for piece in [b"POWER=ON\r".as_slice(), b"\nINPUT=1\r\n"] {
            sock.write_all(piece).await.unwrap();
            wait.recv().await;
        }
    });
    let link = linked(port).await;
    let arrived = async {
        tokio::time::timeout(SOON, async {
            while link.state().bytes_in < 9 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        // Let the waiting read search the first piece before the second is sent.
        for _ in 0..10 {
            tokio::task::yield_now().await;
        }
        go.send(()).unwrap();
    };
    let (reply, ()) = tokio::join!(link.request(b"PWR?\r", &[b"\r\n"], SOON, serial::BUFFER_MAX), arrived);
    assert_eq!(reply.unwrap(), b"POWER=ON\r\n");
    assert_eq!(link.read_until(&[b"\r\n"], SOON, 64).await.unwrap(), b"INPUT=1\r\n", "what followed is the next reply");
    link.close().await;
}

#[tokio::test]
async fn a_serial_link_asks_reads_and_comes_back_after_the_server_goes() {
    let (l, port) = listener().await;
    tokio::spawn(async move {
        loop {
            let (mut sock, _) = l.accept().await.unwrap();
            let mut buf = [0u8; 64];
            while let Ok(n @ 1..) = sock.read(&mut buf).await {
                if &buf[..n] == b"BYE\r" {
                    break; // hang up
                }
                sock.write_all(b"POWER=ON\r\ntail").await.unwrap();
            }
        }
    });
    let link = linked(port).await;
    assert_eq!(link.request(b"PWR?\r", &[b"\r\n"], SOON, serial::BUFFER_MAX).await.unwrap(), b"POWER=ON\r\n");
    assert_eq!(link.read_exactly(4, SOON).await.unwrap(), b"tail");
    let state = link.state();
    assert_eq!((state.connected, state.bytes_out, state.bytes_in), (true, 5, 14));
    let silent = link.read_until(&[b"\r"], Duration::from_millis(50), 64).await.unwrap_err();
    assert_eq!(silent.0, "The device did not answer in time.");

    link.send(b"BYE\r").await.unwrap();
    assert_eq!(link.read_exactly(1, SOON).await.unwrap_err().0, "The connection was lost.");
    assert!(link.wait_connected(SOON).await);
    assert_eq!(link.state().attempts, 0, "attempts are the tries since it last connected");
    assert_eq!(link.request(b"PWR?\r", &[b"\r\n"], SOON, serial::BUFFER_MAX).await.unwrap(), b"POWER=ON\r\n");
    link.close().await;
    assert!(!link.state().connected);
    assert!(link.send(b"x").await.is_err());
}

#[tokio::test]
async fn a_link_with_nothing_there_says_so_in_a_fixed_sentence() {
    // Port 1 has nothing listening, and no test beside this one can be given it (a port taken and let go again can be, which a
    // Windows runner did).
    let link = serial::Link::with_backoff(tcp(1), Net::unrouted(), "connections", QUICK);
    link.start().await;
    assert!(!link.settle(SOON).await);
    let error = link.state().last_error;
    assert!(!error.is_empty() && !error.contains("os error"), "{error}");
    link.close().await;
}

#[tokio::test]
async fn serial_over_udp_sends_and_hears_datagrams() {
    let device = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let port = device.local_addr().unwrap().port();
    tokio::spawn(async move {
        let mut buf = [0u8; 64];
        let (n, from) = device.recv_from(&mut buf).await.unwrap();
        device.send_to(&[b"ACK ", &buf[..n]].concat(), from).await.unwrap();
    });
    let link = serial::Link::new(serial::Settings::clean(&json!({"kind": "udp", "host": "127.0.0.1", "port": port})).unwrap(), Net::unrouted(), "connections");
    link.start().await;
    assert!(link.wait_connected(SOON).await);
    assert_eq!(link.request(b"ON\r", &[b"\r"], SOON, 100).await.unwrap(), b"ACK ON\r");
    link.close().await;
}

/// A Modbus TCP device: holding register n is n + 100, writing is echoed, address 999 is refused.
async fn modbus_tcp() -> u16 {
    let (l, port) = listener().await;
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = l.accept().await {
            tokio::spawn(async move {
                loop {
                    let mut head = [0u8; 7];
                    if sock.read_exact(&mut head).await.is_err() {
                        break;
                    }
                    let (tid, n, unit) = modbus::tcp_header(head).unwrap();
                    let mut pdu = vec![0u8; n];
                    sock.read_exact(&mut pdu).await.unwrap();
                    let word = |i: usize| u16::from_be_bytes([pdu[i], pdu[i + 1]]);
                    let reply = match pdu[0] {
                        _ if word(1) == 999 => vec![pdu[0] | 0x80, 2],
                        modbus::READ_HOLDING | modbus::READ_INPUT => {
                            let mut out = vec![pdu[0], (word(3) * 2) as u8];
                            for i in 0..word(3) {
                                out.extend((word(1) + i + 100).to_be_bytes());
                            }
                            out
                        }
                        modbus::READ_COILS | modbus::READ_DISCRETE => vec![pdu[0], 1, 0b101],
                        modbus::WRITE_COIL | modbus::WRITE_REGISTER => pdu.clone(),
                        _ => pdu[..5].to_vec(),
                    };
                    sock.write_all(&modbus::frame(modbus::Framing::Tcp, tid, unit, &reply)).await.unwrap();
                }
            });
        }
    });
    port
}

#[tokio::test]
async fn modbus_tcp_reads_writes_and_reports_exceptions() {
    let link = Arc::new(linked(modbus_tcp().await).await);
    let client = modbus::Client::new(Arc::clone(&link), modbus::Settings::clean(&json!({"timeout": 2})).unwrap());
    assert_eq!(client.read_holding_registers(5, 3, None).await.unwrap(), [105, 106, 107]);
    assert_eq!(client.read_input_registers(0, 1, Some(7)).await.unwrap(), [100]);
    assert_eq!(client.read_coils(0, 3, None).await.unwrap(), [true, false, true]);
    assert_eq!(client.read_discrete_inputs(0, 2, None).await.unwrap(), [true, false]);
    client.write_coil(1, true, None).await.unwrap();
    client.write_register(1, 42, None).await.unwrap();
    client.write_coils(1, &[true, false], None).await.unwrap();
    client.write_registers(1, &[1, 2], None).await.unwrap();
    let refused = client.read_holding_registers(999, 1, None).await.unwrap_err();
    assert_eq!(refused.code, Some(2));
    assert!(client.read_holding_registers(0, modbus::MAX_REGISTERS + 1, None).await.is_err());
    assert!(client.read_holding_registers(65535, 2, None).await.is_err());
    link.close().await;
}

#[tokio::test]
async fn modbus_rtu_checks_the_crc() {
    let (l, port) = listener().await;
    tokio::spawn(async move {
        let (mut sock, _) = l.accept().await.unwrap();
        let mut buf = [0u8; 8];
        // A good reply first, then one with a broken CRC.
        for broken in [false, true] {
            sock.read_exact(&mut buf).await.unwrap();
            let mut reply = modbus::frame(modbus::Framing::Rtu, 0, buf[0], &[modbus::READ_HOLDING, 2, 0, 7]);
            if broken {
                *reply.last_mut().unwrap() ^= 0xFF;
            }
            sock.write_all(&reply).await.unwrap();
        }
        let _ = sock.read(&mut buf).await;
    });
    let link = Arc::new(linked(port).await);
    let client = modbus::Client::new(Arc::clone(&link), modbus::Settings::clean(&json!({"framing": "rtu", "retries": 0, "timeout": 2})).unwrap());
    assert_eq!(client.read_holding_registers(0, 1, None).await.unwrap(), [7]);
    assert!(client.read_holding_registers(0, 1, None).await.is_err());
    link.close().await;
}

/// The next packet off a broker's socket.
async fn packet<S: AsyncRead + Unpin>(sock: &mut S, buf: &mut Vec<u8>) -> Option<mqtt::Packet> {
    loop {
        if let Some((p, used)) = mqtt::decode(buf).ok()? {
            buf.drain(..used);
            return Some(p);
        }
        let mut chunk = [0u8; 512];
        match sock.read(&mut chunk).await {
            Ok(n @ 1..) => buf.extend_from_slice(&chunk[..n]),
            _ => return None,
        }
    }
}

/// A broker: refuses a wrong password, acknowledges, and hands every publication back to the one client. `seen` hears the
/// packet kinds.
async fn broker<S: AsyncRead + AsyncWrite + Unpin>(mut sock: S, password: String, seen: mpsc::UnboundedSender<u8>) {
    let mut buf = Vec::new();
    while let Some(p) = packet(&mut sock, &mut buf).await {
        let _ = seen.send(p.kind);
        let out = match p.kind {
            mqtt::CONNECT => {
                let ok = p.body.ends_with(password.as_bytes());
                mqtt::packet(mqtt::CONNACK, 0, &[0, if ok { 0 } else { 5 }])
            }
            mqtt::SUBSCRIBE => mqtt::packet(mqtt::SUBACK, 0, &[p.body[0], p.body[1], 1]),
            mqtt::UNSUBSCRIBE => mqtt::packet(mqtt::UNSUBACK, 0, &p.body[..2]),
            mqtt::PINGREQ => mqtt::packet(mqtt::PINGRESP, 0, &[]),
            mqtt::PUBLISH => {
                let (topic, id, payload) = mqtt::published(p.flags, &p.body).unwrap();
                let mut out = id.map_or_default(|id| mqtt::packet(mqtt::PUBACK, 0, &id.to_be_bytes()));
                out.extend(mqtt::publish_packet(&topic, &payload, 0, false, 0));
                out
            }
            mqtt::DISCONNECT => break,
            _ => continue,
        };
        if sock.write_all(&out).await.is_err() {
            break;
        }
    }
}

fn password() -> String {
    format!("pw-{:x}", rand::random::<u64>())
}

async fn round_trip(client: &mqtt::Client) {
    let (tx, mut rx) = mpsc::unbounded_channel();
    client.subscribe("room/+/lamp", 1, Arc::new(move |t: &str, p: &[u8], _| drop(tx.send((t.to_owned(), p.to_vec()))))).await.unwrap();
    client.publish("room/1/lamp", b"on", 1, false).await.unwrap();
    let got = tokio::time::timeout(SOON, rx.recv()).await.unwrap().unwrap();
    assert_eq!(got, ("room/1/lamp".to_owned(), b"on".to_vec()));
    client.unsubscribe("room/+/lamp").await.unwrap();
}

#[tokio::test]
async fn mqtt_signs_in_publishes_and_hears_its_subscriptions() {
    let (l, port) = listener().await;
    let right = password();
    let (seen_tx, mut seen) = mpsc::unbounded_channel();
    let expected = right.clone();
    tokio::spawn(async move {
        while let Ok((sock, _)) = l.accept().await {
            tokio::spawn(broker(sock, expected.clone(), seen_tx.clone()));
        }
    });
    let settings = |password: &str| mqtt::Settings::clean(&json!({"host": "127.0.0.1", "port": port, "username": "relay", "password": password})).unwrap();
    let wrong = mqtt::Client::with_backoff(settings("no"), Net::unrouted(), "connections", QUICK);
    wrong.start().await;
    assert!(!wrong.settle(SOON).await);
    assert!(!wrong.state().last_error.is_empty());
    assert!(!wrong.state().last_error.contains("no\""));
    wrong.close().await;
    while seen.try_recv().is_ok() {}

    let client = mqtt::Client::with_backoff(settings(&right), Net::unrouted(), "connections", QUICK);
    client.start().await;
    assert!(client.wait_connected(SOON).await, "{:?}", client.state_json());
    round_trip(&client).await;
    assert!(!format!("{:?}", settings(&right)).contains(&right));
    assert!(!client.state_json().to_string().contains(&right));
    client.close().await;
    let mut kinds = Vec::new();
    while !kinds.contains(&mqtt::DISCONNECT) {
        kinds.push(tokio::time::timeout(SOON, seen.recv()).await.unwrap().unwrap());
    }
}

#[tokio::test]
async fn mqtt_over_tls_trusts_only_the_pasted_certificate() {
    let cert = rcgen::generate_simple_self_signed(vec!["127.0.0.1".to_owned()]).unwrap();
    let key = PrivatePkcs8KeyDer::from(cert.key_pair.serialize_der());
    let provider = Arc::new(tokio_rustls::rustls::crypto::aws_lc_rs::default_provider());
    let config = ServerConfig::builder_with_provider(provider).with_safe_default_protocol_versions().unwrap().with_no_client_auth().with_single_cert(vec![cert.cert.der().clone()], key.into()).unwrap();
    let acceptor = TlsAcceptor::from(Arc::new(config));
    let (l, port) = listener().await;
    let right = password();
    let expected = right.clone();
    let (seen_tx, _seen) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        while let Ok((sock, _)) = l.accept().await {
            let (acceptor, expected, seen) = (acceptor.clone(), expected.clone(), seen_tx.clone());
            tokio::spawn(async move {
                if let Ok(tls) = acceptor.accept(sock).await {
                    broker(tls, expected, seen).await;
                }
            });
        }
    });
    let settings = |ca: String| mqtt::Settings::clean(&json!({"host": "127.0.0.1", "port": port, "tls": true, "username": "relay", "password": right, "ca": ca})).unwrap();
    let client = mqtt::Client::with_backoff(settings(cert.cert.pem()), Net::unrouted(), "connections", QUICK);
    client.start().await;
    assert!(client.wait_connected(SOON).await, "{:?}", client.state_json());
    round_trip(&client).await;
    client.close().await;

    // The public roots do not vouch for it.
    let stranger = mqtt::Client::with_backoff(settings(String::new()), Net::unrouted(), "connections", QUICK);
    stranger.start().await;
    assert!(!stranger.settle(SOON).await);
    stranger.close().await;
}

#[tokio::test]
async fn mark_parity_is_refused_where_the_system_cannot_and_a_missing_port_says_so() {
    let settings = serial::Settings::clean(&json!({"kind": "serial", "device": "/dev/no-such-port", "parity": "mark"})).unwrap();
    let link = serial::Link::with_backoff(settings, Net::unrouted(), "connections", QUICK);
    link.start().await;
    assert!(!link.settle(SOON).await);
    let said = link.state().last_error;
    if relay_links::parity::STICK_PARITY {
        assert_eq!(said, "Could not open the serial port /dev/no-such-port.");
    } else {
        assert_eq!(said, "This computer's serial driver cannot use mark or space parity.");
    }
    link.close().await;
}

#[tokio::test]
async fn a_server_that_accepts_and_hangs_up_is_tried_less_and_less_often() {
    let (l, port) = listener().await;
    let link = serial::Link::with_backoff(tcp(port), Net::unrouted(), "connections", (Duration::from_millis(50), SOON));
    let began = std::time::Instant::now();
    link.start().await;
    for _ in 0..5 {
        drop(tokio::time::timeout(SOON, l.accept()).await.unwrap().unwrap());
    }
    // 50 + 100 + 200 + 400 ms between the five; starting over each time would take about 200 ms.
    assert!(began.elapsed() >= Duration::from_millis(700), "{:?}", began.elapsed());
    link.close().await;
}
