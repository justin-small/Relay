//! Reading a UniFi Network controller (`controller.py`, #358): a UniFi OS console (UDM, UCG, Cloud Gateway) signed in to with a read-only API key
//! (`X-API-KEY`). Read-only: this file only ever sends GET, plus POSTs to the query paths in [`READ_POSTS`] (UniFi's reports, flows and system log take their
//! time range in a POST body; they change nothing), and the local user's sign-in and sign-out for the live event stream.
//!
//! A console usually has a self-signed certificate. Relay never turns verification off silently: when the certificate is not trusted, the connection fails with
//! [`Fail::Untrusted`] carrying the certificate's SHA-256 fingerprint, the admin page shows it, and only once an admin trusts that fingerprint does Relay connect,
//! checking it on every connection. Every connection leaves through the `unifi` traffic class's network port (`Host::net()`).

use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::Request;
use hyper_util::rt::TokioIo;
use relay_core::Net;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, DigitallySignedStruct, RootCertStore, SignatureScheme};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use tokio::net::TcpStream; // allow-socket: the stream type a routed connection is, for the TLS stream and the WebSocket
use tokio_rustls::TlsConnector;

use crate::settings::{clean_mac, is_local_mac, text};

pub const TRAFFIC: &str = "unifi";
pub const TIMEOUT: Duration = Duration::from_secs(10);
/// Bytes read from one answer (a large site's client list is a few MB at most).
pub const LIMIT: usize = 8_000_000;
/// Clients asked for per page of the integration API.
pub const PAGE: usize = 200;
pub const MAX_PAGES: usize = 50;
pub const READ_POSTS: [&str; 5] = ["/stat/report/", "/traffic-flows", "/system-log/", "/api/auth/login", "/api/auth/logout"];

pub const UNTRUSTED: &str = "The controller's certificate is not one this computer trusts. Check the fingerprint matches the console's, then trust it.";
const CHANGED: &str = "The controller's certificate changed since it was trusted. If the console was replaced or its certificate renewed, trust the new one; otherwise something else is answering.";

/// Why a read did not happen: a fixed sentence for the admin page (never built from an error's own text), or a certificate to decide about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fail {
    Problem(String),
    /// The fingerprint of the certificate the controller showed.
    Untrusted(String),
}

impl Fail {
    pub fn problem(text: impl Into<String>) -> Self {
        Self::Problem(text.into())
    }

    /// The sentence the page shows.
    pub fn sentence(&self) -> &str {
        match self {
            Self::Problem(t) => t,
            Self::Untrusted(_) => UNTRUSTED,
        }
    }
}

impl std::fmt::Display for Fail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.sentence())
    }
}

impl std::error::Error for Fail {}

pub type R<T> = Result<T, Fail>;

pub fn fingerprint_of(der: &[u8]) -> String {
    Sha256::digest(der).iter().map(|b| format!("{b:02X}")).collect()
}

fn provider() -> Arc<CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

/// Accepts any certificate, still checking that the handshake's signatures are made by the certificate shown. Used only for a pinned controller (the pin is
/// checked right after the handshake, before any request) and to read an untrusted certificate's fingerprint (nothing is sent over that connection).
#[derive(Debug)]
struct AcceptAny(Arc<CryptoProvider>);

impl ServerCertVerifier for AcceptAny {
    fn verify_server_cert(&self, _end_entity: &CertificateDer<'_>, _intermediates: &[CertificateDer<'_>], _server_name: &ServerName<'_>, _ocsp: &[u8], _now: UnixTime) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.0.signature_verification_algorithms)
    }

    fn verify_tls13_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.0.signature_verification_algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

/// The TLS settings: against the public roots, or (`unverified`) accepting any certificate for the caller to pin.
fn tls_config(unverified: bool) -> Arc<ClientConfig> {
    let builder = ClientConfig::builder_with_provider(provider()).with_safe_default_protocol_versions();
    let config = builder.map(|b| {
        if unverified {
            b.dangerous().with_custom_certificate_verifier(Arc::new(AcceptAny(provider()))).with_no_client_auth()
        } else {
            b.with_root_certificates(RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() }).with_no_client_auth()
        }
    });
    // The ring provider supports the default versions, so this cannot fail; an empty config would refuse every connection.
    Arc::new(config.unwrap_or_else(|_| unreachable!("ring supports the default protocol versions")))
}

/// The stream a connection to the console is.
pub type Tls = tokio_rustls::client::TlsStream<TcpStream>;

pub struct Controller {
    net: Net,
    pub host: String,
    pub port: u16,
    api_key: String,
    pub fingerprint: String,
    pub site: String,
    /// The integration API's id for the site, found on first use.
    pub site_id: String,
    /// `"v2"`, `"legacy"` or `"integration"`: which one answered the client list.
    pub api: String,
    request_timeout: Duration,
}

impl Controller {
    pub fn new(net: Net, host: &str, port: u16, api_key: &str, fingerprint: &str, site: &str) -> Self {
        Self {
            net,
            host: host.to_owned(),
            port,
            api_key: api_key.to_owned(),
            fingerprint: fingerprint.to_owned(),
            site: if site.is_empty() { "default".to_owned() } else { site.to_owned() },
            site_id: String::new(),
            api: String::new(),
            request_timeout: TIMEOUT,
        }
    }

    /// From the cleaned settings.
    pub fn from_settings(net: &Net, s: &Value) -> Self {
        let port = s["port"].as_u64().and_then(|p| u16::try_from(p).ok()).unwrap_or(443);
        Self::new(net.clone(), s["host"].as_str().unwrap_or(""), port, s["api_key"].as_str().unwrap_or(""), s["fingerprint"].as_str().unwrap_or(""), s["site"].as_str().unwrap_or(""))
    }

    /// Wait this long for a connection and for each answer (a test turns it down).
    #[must_use]
    pub fn with_timeout(mut self, t: Duration) -> Self {
        self.request_timeout = t;
        self
    }

    fn unreachable(&self) -> Fail {
        Fail::problem(format!("Relay could not reach the controller at {}.", self.host))
    }

    // ---------------------------------------------------------------- transport
    async fn handshake(&self, unverified: bool) -> Result<Tls, std::io::Error> {
        let name = ServerName::try_from(self.host.clone()).map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "bad name"))?;
        let tcp = self.net.connect_tcp(TRAFFIC, &self.host, self.port, self.request_timeout).await.map_err(|e| std::io::Error::new(std::io::ErrorKind::ConnectionRefused, e.message))?;
        match tokio::time::timeout(self.request_timeout, TlsConnector::from(tls_config(unverified)).connect(name, tcp)).await {
            Ok(r) => r,
            Err(_) => Err(std::io::ErrorKind::TimedOut.into()),
        }
    }

    /// A TLS connection to the console: against the public roots, or, once a certificate is trusted, against its fingerprint.
    pub async fn connect(&self) -> R<Tls> {
        let pinned = !self.fingerprint.is_empty();
        match self.handshake(pinned).await {
            Ok(stream) => {
                if pinned {
                    let der = stream.get_ref().1.peer_certificates().and_then(|c| c.first().map(|d| d.as_ref().to_vec()));
                    if der.is_none_or(|d| fingerprint_of(&d) != self.fingerprint) {
                        return Err(Fail::problem(CHANGED));
                    }
                }
                Ok(stream)
            }
            Err(e) if !pinned && e.get_ref().and_then(|i| i.downcast_ref::<rustls::Error>()).is_some_and(|r| matches!(r, rustls::Error::InvalidCertificate(_))) => Err(Fail::Untrusted(self.peer_fingerprint().await?)),
            Err(_) => Err(self.unreachable()),
        }
    }

    /// The fingerprint of the certificate the controller shows, read without trusting it.
    pub async fn peer_fingerprint(&self) -> R<String> {
        let stream = self.handshake(true).await.map_err(|_| self.unreachable())?;
        let der = stream.get_ref().1.peer_certificates().and_then(|c| c.first().map(|d| d.as_ref().to_vec()));
        match der {
            Some(d) => Ok(fingerprint_of(&d)),
            None => Err(Fail::problem("The controller did not show a certificate.")),
        }
    }

    /// One GET. Returns the status and the decoded JSON (`None` when the body is not JSON).
    pub async fn get(&self, path: &str) -> R<(u16, Option<Value>)> {
        let (status, body, _) = self.request("GET", path, None, true, "").await?;
        Ok((status, body))
    }

    /// A read that UniFi takes as a POST (a report, flows, the system log). Refuses any other path.
    pub async fn query(&self, path: &str, body: &Value) -> R<(u16, Option<Value>)> {
        if !READ_POSTS[..3].iter().any(|p| path.contains(p)) {
            return Err(Fail::problem("That is not a read."));
        }
        let (status, body, _) = self.request("POST", path, Some(body), true, "").await?;
        Ok((status, body))
    }

    async fn request(&self, method: &str, path: &str, body: Option<&Value>, key: bool, cookie: &str) -> R<(u16, Option<Value>, Vec<(String, String)>)> {
        let stream = self.connect().await?;
        let stopped = || Fail::problem(format!("The controller at {} stopped answering.", self.host));
        let work = async {
            let authority = if self.host.contains(':') { format!("[{}]:{}", self.host, self.port) } else { format!("{}:{}", self.host, self.port) };
            let mut builder = Request::builder().method(method).uri(path).header("Host", authority).header("Connection", "close").header("Accept", "application/json").header("User-Agent", "Relay");
            if key {
                builder = builder.header("X-API-KEY", &self.api_key);
            }
            if !cookie.is_empty() {
                builder = builder.header("Cookie", cookie);
            }
            let bytes = body.map_or_default(|b| Bytes::from(b.to_string()));
            if body.is_some() {
                builder = builder.header("Content-Type", "application/json").header("Content-Length", bytes.len());
            }
            let request = builder.body(Full::new(bytes)).map_err(|_| ())?;
            let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(stream)).await.map_err(|_| ())?;
            let driver = tokio::spawn(connection);
            let response = sender.send_request(request).await.map_err(|_| ());
            let result = match response {
                Ok(response) => {
                    let status = response.status().as_u16();
                    let headers: Vec<(String, String)> = response.headers().iter().map(|(k, v)| (k.as_str().to_lowercase(), String::from_utf8_lossy(v.as_bytes()).into_owned())).collect();
                    let mut raw = Vec::new();
                    let mut incoming = response.into_body();
                    let mut ok = true;
                    while let Some(frame) = incoming.frame().await {
                        let Ok(frame) = frame else {
                            ok = false;
                            break;
                        };
                        if let Some(d) = frame.data_ref() {
                            let room = LIMIT.saturating_sub(raw.len());
                            raw.extend_from_slice(&d[..d.len().min(room)]);
                            if raw.len() >= LIMIT {
                                break;
                            }
                        }
                    }
                    if ok { Ok((status, raw, headers)) } else { Err(()) }
                }
                Err(()) => Err(()),
            };
            driver.abort();
            result
        };
        let (status, raw, headers) = match tokio::time::timeout(self.request_timeout, work).await {
            Ok(Ok(r)) => r,
            _ => return Err(stopped()),
        };
        let parsed = if raw.is_empty() { None } else { serde_json::from_slice::<Value>(&raw).ok() };
        Ok((status, parsed, headers))
    }

    // ---------------------------------------------------------------- the local user (event stream only)
    /// Sign in as the local user. Returns the session cookie (`TOKEN=...`); a [`Fail`] when refused.
    pub async fn login(&self, username: &str, password: &str) -> R<String> {
        let (status, _, headers) = self.request("POST", "/api/auth/login", Some(&json!({"username": username, "password": password, "rememberMe": false})), false, "").await?;
        let cookie = headers.iter().find(|(k, _)| k == "set-cookie").map_or_default(|(_, v)| v.split(';').next().unwrap_or("").to_owned());
        if status != 200 || cookie.is_empty() {
            return Err(Fail::problem("The console refused the local user. Check the name and password, and that it is a local account, not a UI.com one."));
        }
        Ok(cookie)
    }

    pub async fn logout(&self, cookie: &str) {
        let _ = self.request("POST", "/api/auth/logout", Some(&json!({})), false, cookie).await;
    }

    pub fn events_path(&self) -> String {
        format!("/proxy/network/wss/s/{}/events?clients=v2", quote(&self.site))
    }

    // ---------------------------------------------------------------- what else the site reports
    fn site_path(&self, rest: &str) -> String {
        format!("/proxy/network/api/s/{}/{rest}", quote(&self.site))
    }

    fn v2(&self, rest: &str) -> String {
        format!("/proxy/network/v2/api/site/{}/{rest}", quote(&self.site))
    }

    fn data(&self, status: u16, d: Option<Value>) -> R<Vec<Value>> {
        if status != 200 {
            return Err(self.refused(status));
        }
        let objects = |a: &Vec<Value>| a.iter().filter(|x| x.is_object()).cloned().collect::<Vec<_>>();
        Ok(match d {
            Some(Value::Object(o)) => match o.get("data") {
                Some(Value::Array(a)) => objects(a),
                _ => Vec::new(),
            },
            Some(Value::Array(a)) => objects(&a),
            // Not JSON, or cut at [`LIMIT`]: saying "nothing" would show every device as gone.
            _ => return Err(self.refused(status)),
        })
    }

    /// stat/health: one entry per subsystem (wan, www, wlan, lan, vpn).
    pub async fn health(&self) -> R<Vec<Value>> {
        let (s, d) = self.get(&self.site_path("stat/health")).await?;
        self.data(s, d)
    }

    /// stat/device: every switch, AP and gateway with its port table, radios and firmware.
    pub async fn gear(&self) -> R<Vec<Value>> {
        let (s, d) = self.get(&self.site_path("stat/device")).await?;
        self.data(s, d)
    }

    pub async fn wan_report(&self, start_ms: i64, end_ms: i64) -> R<Vec<Value>> {
        let body = json!({"attrs": ["wan-tx_bytes", "wan-rx_bytes", "latency_avg", "num_sta", "time"], "start": start_ms, "end": end_ms});
        let (s, d) = self.query(&self.site_path("stat/report/5minutes.site"), &body).await?;
        self.data(s, d)
    }

    pub async fn speedtests(&self, start_ms: i64, end_ms: i64) -> R<Vec<Value>> {
        let body = json!({"attrs": ["xput_download", "xput_upload", "latency", "time"], "start": start_ms, "end": end_ms});
        let (s, d) = self.query(&self.site_path("stat/report/archive.speedtest"), &body).await?;
        self.data(s, d)
    }

    /// v2 traffic flows in the window, newest first, at most `pages` × `size`. Empty when the console has none.
    pub async fn flows(&self, start_ms: i64, end_ms: i64, pages: usize, size: usize) -> R<Vec<Value>> {
        let mut out = Vec::new();
        for page in 0..pages {
            let body = json!({"timestampFrom": start_ms, "timestampTo": end_ms, "pageSize": size, "pageNumber": page});
            let (status, d) = self.query(&self.v2("traffic-flows"), &body).await?;
            // A console without flows refuses the path; an answer that cannot be read is not "no flows".
            if status != 200 {
                break;
            }
            let Some(d) = d.filter(Value::is_object) else { return Err(self.refused(status)) };
            out.extend(d["data"].as_array().into_iter().flatten().filter(|x| x.is_object()).cloned());
            if !truthy(&d["has_next"]) {
                break;
            }
        }
        Ok(out)
    }

    /// The system log's admin activity: who signed in to the console and what settings they changed.
    pub async fn changes(&self, start_ms: i64, end_ms: i64, size: usize) -> R<Vec<Value>> {
        let body = json!({"timestampFrom": start_ms, "timestampTo": end_ms, "pageSize": size, "pageNumber": 0});
        let (s, d) = self.query(&self.v2("system-log/admin-activity"), &body).await?;
        self.data(s, d)
    }

    /// stat/rogueap: other Wi-Fi networks the APs hear.
    pub async fn neighbours(&self) -> R<Vec<Value>> {
        let (s, d) = self.get(&self.site_path("stat/rogueap")).await?;
        self.data(s, d)
    }

    fn refused(&self, status: u16) -> Fail {
        match status {
            200 => Fail::problem("The controller's answer could not be read."),
            401 | 403 => Fail::problem("The controller refused the API key. Make a new one under Control Plane, Integrations, and paste it in the settings."),
            404 => Fail::problem("This does not look like a UniFi OS console (no Network application answered). Check the address."),
            _ => Fail::problem(format!("The controller answered with an error (HTTP {status}).")),
        }
    }

    // ---------------------------------------------------------------- sites
    /// The site this Relay reads, from the integration API: `{"id", "name", "ref"}`. A [`Fail`] when none matches.
    pub async fn find_site(&mut self) -> R<Value> {
        let (status, d) = self.get("/proxy/network/integration/v1/sites?limit=50").await?;
        let Some(d) = d.filter(|d| status == 200 && d.is_object()) else { return Err(self.refused(status)) };
        let sites: Vec<&Value> = d["data"].as_array().into_iter().flatten().filter(|s| s.is_object()).collect();
        for s in &sites {
            if [&s["internalReference"], &s["id"], &s["name"]].iter().any(|v| v.as_str() == Some(self.site.as_str())) {
                self.site_id = py_str(&s["id"]);
                let name = if truthy(&s["name"]) { py_str(&s["name"]) } else { self.site.clone() };
                let reference = if truthy(&s["internalReference"]) { py_str(&s["internalReference"]) } else { self.site.clone() };
                return Ok(json!({"id": self.site_id, "name": name.chars().take(80).collect::<String>(), "ref": reference.chars().take(80).collect::<String>()}));
            }
        }
        let names: Vec<String> = sites.iter().take(5).map(|s| if truthy(&s["internalReference"]) { py_str(&s["internalReference"]) } else { py_str(&s["name"]) }).collect();
        Err(Fail::problem(format!("The controller has no site called '{}'. It has: {}.", self.site, if names.is_empty() { "none".to_owned() } else { names.join(", ") })))
    }

    // ---------------------------------------------------------------- clients
    /// Every connected client, normalised (see [`client_from_v2`], [`client_from_legacy`], [`client_from_integration`]). The client list comes from v2
    /// `clients/active`, the richest (the name shown in the UniFi app, hostname, model, the AP or switch port, live byte rates), then `stat/sta`, then the
    /// integration API, whichever answers first.
    pub async fn clients(&mut self) -> R<Vec<Value>> {
        if self.site_id.is_empty() {
            self.find_site().await?;
        }
        let site = quote(&self.site);
        let (status, d) = self.get(&format!("/proxy/network/v2/api/site/{site}/clients/active")).await?;
        if let (200, Some(Value::Array(rows))) = (status, &d) {
            self.api = "v2".into();
            return Ok(rows.iter().filter_map(client_from_v2).collect());
        }
        let (status, d) = self.get(&format!("/proxy/network/api/s/{site}/stat/sta")).await?;
        if let (200, Some(Value::Object(o))) = (status, &d) {
            if let Some(Value::Array(rows)) = o.get("data") {
                self.api = "legacy".into();
                return Ok(rows.iter().filter_map(client_from_legacy).collect());
            }
        }
        let mut out = Vec::new();
        let sid = quote(&self.site_id);
        for page in 0..MAX_PAGES {
            let (status, d) = self.get(&format!("/proxy/network/integration/v1/sites/{sid}/clients?offset={}&limit={PAGE}", page * PAGE)).await?;
            let Some(d) = d.filter(|d| status == 200 && d.is_object()) else { return Err(self.refused(status)) };
            let rows: Vec<&Value> = d["data"].as_array().into_iter().flatten().filter(|x| x.is_object()).collect();
            out.extend(rows.iter().filter_map(|x| client_from_integration(x)));
            let total = d["totalCount"].as_u64();
            if rows.len() < PAGE || total.is_some_and(|t| out.len() as u64 >= t) {
                break;
            }
        }
        self.api = "integration".into();
        Ok(out)
    }
}

/// Python's `urllib.parse.quote(s, safe="")`.
pub fn quote(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-' | b'~') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Python's truthiness.
pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// Python's `str(v)` for the values an answer holds.
fn py_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "None".to_owned(),
        Value::Bool(b) => if *b { "True" } else { "False" }.to_owned(),
        other => other.to_string(),
    }
}

/// An integer, never a boolean (`controller._int`).
fn int(v: &Value) -> Option<i64> {
    v.as_i64()
}

fn obj(pairs: Vec<(&str, Value)>) -> Value {
    Value::Object(pairs.into_iter().map(|(k, v)| (k.to_owned(), v)).collect::<Map<_, _>>())
}

/// One client from v2 `clients/active` (Network 9 and 10).
pub fn client_from_v2(x: &Value) -> Option<Value> {
    x.as_object()?;
    let mac = clean_mac(&x["mac"]);
    if mac.is_empty() {
        return None;
    }
    let wired = truthy(&x["is_wired"]);
    let up = if wired && truthy(&x["uplink_mac"]) {
        &x["uplink_mac"]
    } else if truthy(&x["last_uplink_mac"]) {
        &x["last_uplink_mac"]
    } else {
        &x["ap_mac"]
    };
    let name = Some(text(&x["display_name"], 80)).filter(|n| !n.is_empty()).unwrap_or_else(|| text(&x["name"], 80));
    Some(obj(vec![
        ("mac", json!(mac)),
        ("ip", json!(text(&x["ip"], 45))),
        ("name", json!(name)),
        ("hostname", json!(text(&x["hostname"], 80).to_lowercase())),
        ("model", json!(text(&x["model_name"], 80))),
        ("wired", json!(wired)),
        ("uplink", json!(clean_mac(up))),
        ("uplink_name", json!(text(&x["last_uplink_name"], 80))),
        ("port", if wired { int(&x["sw_port"]).map_or(Value::Null, Value::from) } else { Value::Null }),
        ("ssid", json!(if wired { String::new() } else { text(&x["essid"], 80) })),
        ("network", json!(text(&x["network_name"], 80))),
        ("vlan", Value::Null),
        ("guest", json!(truthy(&x["is_guest"]))),
        ("private", json!(is_local_mac(&mac))),
        ("signal", if wired { Value::Null } else { int(&x["signal"]).map_or(Value::Null, Value::from) }),
        ("rx_bps", json!(int(&x["rx_bytes-r"]).unwrap_or(0) * 8)),
        ("tx_bps", json!(int(&x["tx_bytes-r"]).unwrap_or(0) * 8)),
    ]))
}

/// One client from the older `stat/sta`.
pub fn client_from_legacy(x: &Value) -> Option<Value> {
    x.as_object()?;
    let mac = clean_mac(&x["mac"]);
    if mac.is_empty() {
        return None;
    }
    let wired = truthy(&x["is_wired"]);
    Some(obj(vec![
        ("mac", json!(mac)),
        ("ip", json!(text(&x["ip"], 45))),
        ("name", json!(text(&x["name"], 80))),
        ("hostname", json!(text(&x["hostname"], 80).to_lowercase())),
        ("wired", json!(wired)),
        ("uplink", json!(clean_mac(if wired { &x["sw_mac"] } else { &x["ap_mac"] }))),
        ("port", int(&x["sw_port"]).map_or(Value::Null, Value::from)),
        ("ssid", json!(if wired { String::new() } else { text(&x["essid"], 80) })),
        ("network", json!(text(&x["network"], 80))),
        ("vlan", int(&x["vlan"]).map_or(Value::Null, Value::from)),
        ("guest", json!(truthy(&x["is_guest"]))),
        ("private", json!(truthy(&x["is_locally_administered"]) || is_local_mac(&mac))),
    ]))
}

/// One client from the integration API.
pub fn client_from_integration(x: &Value) -> Option<Value> {
    x.as_object()?;
    let mac = clean_mac(&x["macAddress"]);
    if mac.is_empty() {
        return None;
    }
    let guest = x["access"].as_object().is_some_and(|a| py_str(a.get("type").unwrap_or(&Value::Null)).to_uppercase() == "GUEST");
    Some(obj(vec![
        ("mac", json!(mac)),
        ("ip", json!(text(&x["ipAddress"], 45))),
        ("name", json!(text(&x["name"], 80))),
        ("hostname", json!("")),
        ("wired", json!(truthy(&x["type"]) && py_str(&x["type"]).to_uppercase() == "WIRED")),
        ("uplink", json!(x["uplinkDeviceId"].as_str().map_or_default(|s| s.to_lowercase().chars().take(64).collect::<String>()))),
        ("port", Value::Null),
        ("ssid", json!("")),
        ("network", json!("")),
        ("vlan", Value::Null),
        ("guest", json!(guest)),
        ("private", json!(is_local_mac(&mac))),
    ]))
}
