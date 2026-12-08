//! A fake UniFi OS console over real HTTPS with a self-signed certificate (what `tests/test_unifi.py` ran in Python), answers shaped like a real UCG Max on
//! Network 10.6.109 (values made up), and a rig that gives the module recording stand-ins for what core offers it (the settings store, the audit log, who may
//! do what, the database), and a way to ask its routes the way the server does.
#![allow(dead_code, reason = "a helper that not every test uses")]

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::http::request::Parts;
use axum::http::{Method, Request, StatusCode};
use axum::response::Response;
use http_body_util::BodyExt;
use relay_core::access::Peer;
use relay_core::future::BoxFuture;
use relay_core::{Authorizer, Host, SettingsStore, Shutdown};
use relay_module_unifi::controller::fingerprint_of;
use relay_module_unifi::service::Tuning;
use relay_module_unifi::UniFi;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use serde_json::{json, Value};
use sqlx::sqlite::SqlitePoolOptions;
use sqlx::SqlitePool;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;
use tower::ServiceExt;

pub const KEY: &str = "test-read-only-key";
pub const SITE_ID: &str = "8f1c2d3e-0000-4000-8000-000000000001";
pub const PHONE: &str = "aa:bb:cc:00:00:01";
pub const TV: &str = "aa:bb:cc:00:00:02";
pub const CAM: &str = "aa:bb:cc:00:00:03";
pub const SW: &str = "d8:b3:70:00:00:10";
pub const AP: &str = "9c:05:d6:00:00:20";
pub const GW: &str = "70:a7:41:00:00:30";

pub fn v2_client(mac: &str, name: &str, ip: &str, wired: bool, port: Option<i64>, host: &str, up: &str) -> Value {
    let mut c = json!({"mac": mac, "display_name": name, "hostname": host, "ip": ip, "is_wired": wired, "is_guest": false,
        "last_uplink_mac": up, "last_uplink_name": if wired { "USW Flex Mini" } else { "U7 Pro XG" }, "network_name": "Default", "essid": if wired { "" } else { "Church" },
        "model_name": "Apple iPhone 13", "signal": -58, "rx_bytes-r": 1000, "tx_bytes-r": 500, "status": "online", "type": if wired { "WIRED" } else { "WIRELESS" }});
    if wired {
        c["uplink_mac"] = json!(up);
        c["sw_port"] = json!(port);
    }
    c
}

pub fn devices() -> Vec<Value> {
    vec![
        json!({"mac": GW, "name": "Office gateway", "model": "UCGMAX", "type": "udm", "state": 1, "version": "6.0.17", "upgradable": false, "ip": "203.0.113.5", "port_table": [
            {"port_idx": 1, "up": true, "speed": 2500, "speed_caps": (1 << 10) | (1 << 5), "full_duplex": true, "rx_bytes-r": 10, "tx_bytes-r": 10, "rx_errors": 0, "tx_errors": 0, "name": "Port 1"}]}),
        json!({"mac": SW, "name": "Booth switch", "model": "USMINI", "type": "usw", "state": 1, "version": "2.1.6", "upgradable": true, "upgrade_to_firmware": "2.1.7", "ip": "192.168.1.56",
            "uplink": {"uplink_device_name": "Office gateway", "uplink_remote_port": 4, "speed": 1000, "type": "wire"}, "port_table": [
            {"port_idx": 1, "up": true, "is_uplink": true, "speed": 1000, "speed_caps": 1 << 5, "full_duplex": true, "rx_bytes-r": 100_000_000, "tx_bytes-r": 1_000_000, "rx_errors": 0, "tx_errors": 0},
            {"port_idx": 2, "up": true, "speed": 100, "speed_caps": (1 << 5) | (1 << 3), "full_duplex": true, "rx_bytes-r": 1000, "tx_bytes-r": 1000, "rx_errors": 0, "tx_errors": 0,
             "poe_enable": true, "poe_power": "4.20", "poe_good": true},
            {"port_idx": 3, "up": true, "speed": 1000, "speed_caps": 1 << 5, "full_duplex": true, "rx_bytes-r": 0, "tx_bytes-r": 0, "rx_errors": 5, "tx_errors": 0}]}),
        json!({"mac": AP, "name": "U7 Pro XG", "model": "UAPA6AE", "type": "uap", "state": 1, "version": "8.7.11", "upgradable": false, "radio_table_stats": [
            {"radio": "ng", "channel": 11, "num_sta": 4, "cu_total": 81, "tx_retries_pct": 2, "satisfaction": -1},
            {"radio": "na", "channel": 161, "num_sta": 9, "cu_total": 9, "tx_retries_pct": 12.1, "satisfaction": 96}]}),
    ]
}

pub fn health() -> Vec<Value> {
    vec![
        json!({"subsystem": "wan", "status": "ok", "isp_name": "Example ISP", "rx_bytes-r": 1000, "tx_bytes-r": 500,
               "uptime_stats": {"WAN": {"availability": 99.5, "latency_average": 19, "monitors": [{"target": "1.1.1.1", "availability": 100.0, "latency_average": 19, "type": "icmp"}]}}}),
        json!({"subsystem": "www", "status": "ok", "rx_bytes-r": 250_000, "tx_bytes-r": 20_000, "latency": 21, "drops": 2, "uptime": 3600, "xput_down": 927.0, "xput_up": 42.0,
               "speedtest_ping": 29, "speedtest_lastrun": 1_700_000_000}),
    ]
}

pub fn changes() -> Value {
    json!({"data": [
        {"key": "ADMIN_ACCESS", "admin": {"name": "Pat Admin"}, "ip": "192.168.1.9", "platform": "web", "message": "{ADMIN} accessed UniFi Network using the {PLATFORM}. Source IP: {IP}", "timestamp": 1_700_000_100_000i64},
        {"key": "MADE_CHANGES_ONE_SETTING_OBJECT", "meta": {"actor": "Pat Admin", "section": "WIFI", "display_property_name": "name", "display_property_value": "Church"},
         "updates": [{"property": "x_passphrase", "type": "UPDATE"}],
         "message": "{ADMIN} made a change to {SETTING_NAME} in {OBJECT} {SECTION} settings. Source IP: {IP}", "timestamp": 1_700_000_200_000i64}]})
}

pub fn flows() -> Value {
    json!({"data": [
        {"protocol": "TCP", "source": {"mac": CAM, "ip": "192.168.1.30", "port": 5961}, "destination": {"mac": PHONE, "ip": "192.168.1.20", "port": 50122}, "traffic_data": {"bytes_total": 3_750_000_000i64}},
        {"protocol": "UDP", "source": {"mac": TV, "ip": "192.168.1.21", "port": 319}, "destination": {"ip": "224.0.1.129", "port": 319}, "traffic_data": {"bytes_total": 1000}},
        {"protocol": "TCP", "source": {"mac": PHONE, "port": 51000}, "destination": {"ip": "8.8.8.8", "port": 443}, "traffic_data": {"bytes_total": 99}}], "has_next": false})
}

pub fn clients() -> Vec<Value> {
    vec![v2_client(PHONE, "Pat's iPhone", "192.168.1.20", false, None, "pats-iphone", AP), v2_client(TV, "Lobby TV", "192.168.1.21", true, Some(2), "", SW), v2_client(CAM, "PTZ Cam 1", "192.168.1.30", true, Some(3), "", SW)]
}

/// What the console answers. A test changes these between reads.
pub struct State {
    pub v2: Mutex<bool>,
    pub legacy: Mutex<bool>,
    pub clients: Mutex<Vec<Value>>,
    pub seen: Mutex<Vec<(String, String)>>,
    pub login_ok: Mutex<bool>,
    /// Text frames to push down every held event stream.
    pub stream: Mutex<Vec<tokio::sync::mpsc::UnboundedSender<String>>>,
    /// The cookie each event stream was opened with.
    pub stream_cookies: Mutex<Vec<String>>,
    pub logouts: Mutex<u32>,
    /// Answer every read of the site with JSON cut off part way.
    pub cut: Mutex<bool>,
}

pub struct Console {
    pub port: u16,
    /// The certificate's fingerprint, as the module writes it.
    pub fp: String,
    pub state: Arc<State>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Console {
    pub fn seen(&self) -> Vec<(String, String)> {
        lock(&self.state.seen).clone()
    }

    pub fn set_clients(&self, c: Vec<Value>) {
        *lock(&self.state.clients) = c;
    }

    /// Push a message down every held event stream.
    pub fn push(&self, text: &str) {
        for tx in lock(&self.state.stream).iter() {
            let _ = tx.send(text.to_owned());
        }
    }
}

fn reply(status: u16, body: &Value, extra: &[(&str, &str)]) -> Vec<u8> {
    let raw = body.to_string();
    let mut head = format!("HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n", raw.len());
    for (k, v) in extra {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    let mut out = head.into_bytes();
    out.extend_from_slice(raw.as_bytes());
    out
}

fn route(state: &State, method: &str, path: &str, headers: &HashMap<String, String>, body: &Value) -> Vec<u8> {
    lock(&state.seen).push((method.to_owned(), path.to_owned()));
    if path == "/api/auth/login" {
        let ok = *lock(&state.login_ok) && body["password"] == json!("local-pass");
        return if ok { reply(200, &json!({}), &[("Set-Cookie", "TOKEN=abc; Path=/; Secure")]) } else { reply(401, &json!({}), &[]) };
    }
    if path == "/api/auth/logout" {
        *lock(&state.logouts) += 1;
        return reply(200, &json!({}), &[]);
    }
    if headers.get("x-api-key").map(String::as_str) != Some(KEY) {
        return reply(401, &json!({"error": "unauthorized"}), &[]);
    }
    if *lock(&state.cut) && !path.starts_with("/proxy/network/integration/v1/sites?") {
        return b"HTTP/1.1 200 X\r\nContent-Type: application/json\r\nContent-Length: 10\r\nConnection: close\r\n\r\n{\"data\":[{".to_vec();
    }
    let clients = lock(&state.clients).clone();
    let (v2, legacy) = (*lock(&state.v2), *lock(&state.legacy));
    let basic = || json!({"data": devices().iter().map(|d| json!({"mac": d["mac"], "name": d["name"]})).collect::<Vec<_>>()});
    if path.starts_with("/proxy/network/integration/v1/sites?") {
        return reply(200, &json!({"data": [{"id": SITE_ID, "internalReference": "default", "name": "Default"}]}), &[]);
    }
    if path.starts_with("/proxy/network/v2/api/site/default/clients/active") {
        return if v2 { reply(200, &Value::Array(clients), &[]) } else { reply(404, &json!("not found"), &[]) };
    }
    match path {
        "/proxy/network/api/s/default/stat/sta" => {
            if !legacy {
                return reply(404, &json!({"meta": {"rc": "error"}}), &[]);
            }
            let rows: Vec<Value> = clients.iter().map(|c| json!({"mac": c["mac"], "ip": c["ip"], "hostname": c["hostname"], "is_wired": c["is_wired"], "ap_mac": AP})).collect();
            return reply(200, &json!({"data": rows}), &[]);
        }
        "/proxy/network/api/s/default/stat/health" => return reply(200, &json!({"data": health()}), &[]),
        "/proxy/network/api/s/default/stat/device" => return reply(200, &json!({"data": devices()}), &[]),
        "/proxy/network/api/s/default/stat/device-basic" => return reply(200, &basic(), &[]),
        "/proxy/network/api/s/default/stat/rogueap" => return reply(200, &json!({"data": [{"channel": 11, "is_ubnt": false}, {"channel": 11, "is_ubnt": true}]}), &[]),
        "/proxy/network/api/s/default/stat/report/5minutes.site" => return reply(200, &json!({"data": [{"time": 1_700_000_000_000i64, "wan-rx_bytes": 3e8, "wan-tx_bytes": 3e7, "latency_avg": 20}]}), &[]),
        "/proxy/network/api/s/default/stat/report/archive.speedtest" => return reply(200, &json!({"data": [{"time": 1_700_000_000_000i64, "xput_download": 927.0, "xput_upload": 42.0, "latency": 29}]}), &[]),
        "/proxy/network/v2/api/site/default/traffic-flows" => return reply(200, &flows(), &[]),
        "/proxy/network/v2/api/site/default/system-log/admin-activity" => return reply(200, &changes(), &[]),
        _ => {}
    }
    if path.starts_with(&format!("/proxy/network/integration/v1/sites/{SITE_ID}/clients")) {
        let rows: Vec<Value> = clients.iter().map(|c| json!({"macAddress": c["mac"], "ipAddress": c["ip"], "name": c["display_name"], "type": "WIRELESS"})).collect();
        return reply(200, &json!({"data": rows, "totalCount": clients.len()}), &[]);
    }
    reply(404, &json!("not found"), &[])
}

async fn read_head<S: AsyncReadExt + Unpin>(s: &mut S) -> Option<(String, Vec<u8>)> {
    let mut buf = Vec::new();
    let mut one = [0u8; 1024];
    loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            let rest = buf.split_off(i + 4);
            return Some((String::from_utf8_lossy(&buf).into_owned(), rest));
        }
        let n = s.read(&mut one).await.ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&one[..n]);
    }
}

async fn serve<S: AsyncReadExt + AsyncWriteExt + Unpin + Send + 'static>(mut s: S, state: Arc<State>) {
    let Some((head, mut body)) = read_head(&mut s).await else { return };
    let mut lines = head.lines();
    let first = lines.next().unwrap_or("");
    let mut parts = first.split(' ');
    let (method, path) = (parts.next().unwrap_or("").to_owned(), parts.next().unwrap_or("").to_owned());
    let headers: HashMap<String, String> = lines.filter_map(|l| l.split_once(':')).map(|(k, v)| (k.trim().to_lowercase(), v.trim().to_owned())).collect();
    if headers.get("upgrade").is_some_and(|u| u.eq_ignore_ascii_case("websocket")) {
        return event_stream(s, state, &headers).await;
    }
    let want: usize = headers.get("content-length").and_then(|n| n.parse().ok()).unwrap_or(0);
    while body.len() < want {
        let mut one = [0u8; 4096];
        match s.read(&mut one).await {
            Ok(0) | Err(_) => break,
            Ok(n) => body.extend_from_slice(&one[..n]),
        }
    }
    let json_body = serde_json::from_slice::<Value>(&body).unwrap_or(Value::Null);
    let answer = route(&state, &method, &path, &headers, &json_body);
    let _ = s.write_all(&answer).await;
    let _ = s.shutdown().await;
}

/// The console's event stream: a WebSocket that takes the cookie the local user signed in with and sends the text frames a test pushes.
async fn event_stream<S: AsyncReadExt + AsyncWriteExt + Unpin + Send + 'static>(mut s: S, state: Arc<State>, headers: &HashMap<String, String>) {
    use base64::Engine;
    use sha1::{Digest, Sha1};
    lock(&state.stream_cookies).push(headers.get("cookie").cloned().unwrap_or_default());
    let key = headers.get("sec-websocket-key").cloned().unwrap_or_default();
    let accept = base64::engine::general_purpose::STANDARD.encode(Sha1::digest(format!("{key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11")));
    let head = format!("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n");
    if s.write_all(head.as_bytes()).await.is_err() {
        return;
    }
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    lock(&state.stream).push(tx);
    let (mut r, mut w) = tokio::io::split(s);
    let reader = tokio::spawn(async move {
        let mut sink = [0u8; 1024];
        while matches!(r.read(&mut sink).await, Ok(n) if n > 0) {}
    });
    while let Some(text) = rx.recv().await {
        let bytes = text.as_bytes();
        let mut frame = vec![0x81];
        if bytes.len() < 126 {
            frame.push(u8::try_from(bytes.len()).unwrap_or(0));
        } else {
            frame.push(126);
            frame.extend_from_slice(&u16::try_from(bytes.len()).unwrap_or(0).to_be_bytes());
        }
        frame.extend_from_slice(bytes);
        if w.write_all(&frame).await.is_err() {
            break;
        }
    }
    reader.abort();
}

/// A console on a free loopback port with a fresh self-signed certificate.
pub async fn console() -> Console {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let generated = rcgen::generate_simple_self_signed(vec!["127.0.0.1".to_owned(), "unifi.local".to_owned()]).expect("a certificate");
    let der: CertificateDer<'static> = generated.cert.der().clone();
    let fp = fingerprint_of(der.as_ref());
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(generated.key_pair.serialize_der()));
    let config = rustls::ServerConfig::builder_with_provider(provider).with_safe_default_protocol_versions().expect("versions").with_no_client_auth().with_single_cert(vec![der], key).expect("a certificate");
    let acceptor = TlsAcceptor::from(Arc::new(config));
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
    let port = listener.local_addr().expect("an address").port();
    let state = Arc::new(State {
        v2: Mutex::new(true),
        legacy: Mutex::new(true),
        clients: Mutex::new(clients()),
        seen: Mutex::new(Vec::new()),
        login_ok: Mutex::new(true),
        stream: Mutex::new(Vec::new()),
        stream_cookies: Mutex::new(Vec::new()),
        logouts: Mutex::new(0),
        cut: Mutex::new(false),
    });
    let shared = Arc::clone(&state);
    tokio::spawn(async move {
        loop {
            let Ok((tcp, _)) = listener.accept().await else { return };
            let (acceptor, state) = (acceptor.clone(), Arc::clone(&shared));
            tokio::spawn(async move {
                if let Ok(tls) = acceptor.accept(tcp).await {
                    serve(tls, state).await;
                }
            });
        }
    });
    Console { port, fp, state }
}

// ---------------------------------------------------------------------------------------------------------------- the rig
/// What a signed-in caller did: (action, summary, target, detail).
pub type Note = (String, String, String, Option<Value>);

#[derive(Default)]
pub struct Board {
    /// (action, summary, target, detail) of what a signed-in caller did.
    pub notes: Mutex<Vec<Note>>,
    /// Permissions the caller does not hold.
    pub refuse: Mutex<Vec<&'static str>>,
}

impl Authorizer for Board {
    fn require<'a>(&'a self, _r: &'a Parts, permission: &'static str) -> BoxFuture<'a, Result<(), Response>> {
        Box::pin(async move {
            if lock(&self.refuse).contains(&permission) {
                let mut r = Response::new(Body::empty());
                *r.status_mut() = StatusCode::FORBIDDEN;
                return Err(r);
            }
            Ok(())
        })
    }
    fn note<'a>(&'a self, _r: &'a Parts, action: &'a str, summary: &'a str, target: &'a str, detail: Option<Value>) -> BoxFuture<'a, ()> {
        Box::pin(async move { lock(&self.notes).push((action.to_owned(), summary.to_owned(), target.to_owned(), detail)) })
    }
}

pub struct Store(pub Mutex<HashMap<String, Value>>);

impl SettingsStore for Store {
    fn read(&self, key: &str) -> Option<Value> {
        lock(&self.0).get(key).cloned()
    }
    fn save(&self, key: &str, changes: &Value) -> Result<(), relay_core::AppError> {
        let mut m = lock(&self.0);
        let mut cur = m.get(key).cloned().unwrap_or_else(|| json!({}));
        for (k, v) in changes.as_object().into_iter().flatten() {
            cur[k] = v.clone();
        }
        m.insert(key.to_owned(), cur);
        Ok(())
    }
    fn replace(&self, key: &str, value: &Value) -> Result<(), relay_core::AppError> {
        lock(&self.0).insert(key.to_owned(), value.clone());
        Ok(())
    }
    fn add_secret(&self, _key: &str, _field: &str) {}
}

pub struct Rig {
    pub module: Arc<UniFi>,
    pub host: Host,
    pub store: Arc<Store>,
    pub board: Arc<Board>,
    pub pool: SqlitePool,
}

/// Short waits, so a test is not held up by the seconds a real console is given.
pub fn quick() -> Tuning {
    Tuning { stream_wait: Duration::from_millis(100), timeout: Duration::from_secs(3) }
}

pub async fn rig() -> Rig {
    let store = Arc::new(Store(Mutex::new(HashMap::new())));
    let host = Host::new(Shutdown::new()).with_store(std::sync::Arc::clone(&store) as _);
    let board = Arc::new(Board::default());
    host.set_authorizer(std::sync::Arc::clone(&board) as _);
    let pool = SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.expect("database");
    host.provide("core", relay_core::screens::DB, Arc::new(pool.clone()));
    let module = Arc::new(UniFi::new().with_tuning(quick()));
    relay_core::Module::attach(&*module, &host);
    Rig { module, host, store, board, pool }
}

impl Rig {
    pub fn save(&self, settings: Value) {
        self.store.replace("unifi", &settings).expect("saved");
    }

    pub fn saved(&self) -> Value {
        self.store.read("unifi").unwrap_or_default()
    }

    pub async fn start(&self) {
        relay_core::Module::start(&*self.module, self.host.clone(), json!({})).await.expect("start");
    }

    pub async fn stop(&self) {
        relay_core::Module::stop(&*self.module).await;
    }

    pub fn health(&self) -> relay_core::Health {
        relay_core::Module::health(&*self.module)
    }

    pub fn service(&self) -> &Arc<relay_module_unifi::service::Service> {
        self.module.service().expect("attached")
    }

    /// Who is asking: `admin` holds everything; `viewer` can only look.
    pub fn as_role(&self, role: &str) {
        *lock(&self.board.refuse) = if role == "viewer" { vec!["unifi.manage"] } else { vec![] };
    }

    pub async fn send(&self, method: Method, uri: &str, body: Option<Value>) -> (StatusCode, Value, String) {
        let mut req = Request::builder().method(method).uri(uri).header("content-type", "application/json").header("host", "relay.local:8443").body(body.map_or_else(Body::empty, |b| Body::from(b.to_string()))).expect("a request");
        req.extensions_mut().insert(Peer([10, 0, 0, 9].into()));
        let res = relay_core::Module::routes(&*self.module).oneshot(req).await.expect("an answer");
        let status = res.status();
        let bytes = res.into_body().collect().await.expect("a body").to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null), String::from_utf8_lossy(&bytes).into_owned())
    }

    pub async fn get(&self, uri: &str) -> (StatusCode, Value, String) {
        self.send(Method::GET, uri, None).await
    }

    pub async fn post(&self, uri: &str, body: Value) -> (StatusCode, Value, String) {
        self.send(Method::POST, uri, Some(body)).await
    }

    pub async fn put(&self, uri: &str, body: Value) -> (StatusCode, Value, String) {
        self.send(Method::PUT, uri, Some(body)).await
    }

    pub fn notes(&self) -> Vec<Note> {
        lock(&self.board.notes).clone()
    }
}

/// Wait up to `seconds` for `pred` to hold, looking often.
pub async fn until(seconds: f64, mut pred: impl FnMut() -> bool) -> bool {
    let end = std::time::Instant::now() + Duration::from_secs_f64(seconds);
    while std::time::Instant::now() < end {
        if pred() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    pred()
}
