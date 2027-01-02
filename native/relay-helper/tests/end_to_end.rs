//! The helper against a fake Relay (a WebSocket server) and a fake ProPresenter API (a tiny HTTP server): pairing,
//! hello, calls answered, refusals, the file and path rules, and reconnecting.

// The fake servers below are test fixtures outside any `#[test]`: when one cannot open its socket there is nothing to recover to.
#![expect(clippy::unwrap_used, reason = "fixture helpers fail the test by panicking when they cannot set up")]

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine;
use futures_util::{SinkExt, StreamExt};
use relay_helper::capability::{Capability, Registry};
use relay_helper::client;
use relay_helper::config::{Config, ProPresenterConfig};
use relay_helper::propresenter::{check_api_path, safe_name, start_line, Opener, ProPresenter};
use relay_helper::protocol::{FromHelper, ToHelper};
use relay_helper::{autostart, tls};
use serde_json::{json, Value};
use tokio::net::TcpListener as AsyncListener;
use tokio_tungstenite::tungstenite::Message;

struct Recorder(Mutex<Vec<PathBuf>>);

impl Opener for Recorder {
    fn open(&self, files: &[PathBuf]) -> Result<(), String> {
        // The file must exist when it is handed over.
        for f in files {
            if !f.exists() {
                return Err("missing".into());
            }
        }
        self.0.lock().unwrap().extend_from_slice(files);
        Ok(())
    }
}

/// A one-route HTTP server standing in for ProPresenter: GET /v1/version and an echo of anything else.
fn fake_propresenter() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut s) = stream else { continue };
            // A request can arrive in pieces (headers, then body): read until the whole body is here.
            let mut raw: Vec<u8> = Vec::new();
            let mut buf = [0u8; 4096];
            loop {
                let n = s.read(&mut buf).unwrap_or(0);
                if n == 0 {
                    break;
                }
                raw.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&raw).to_string();
                if let Some(split) = text.find("\r\n\r\n") {
                    let want: usize = text[..split]
                        .lines()
                        .find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse().unwrap_or(0)))
                        .unwrap_or(0);
                    if raw.len() >= split + 4 + want {
                        break;
                    }
                }
            }
            let req = String::from_utf8_lossy(&raw).to_string();
            let first = req.lines().next().unwrap_or("").to_string();
            let body = if first.starts_with("GET /version") {
                r#"{"host_description":"ProPresenter 22","api_version":"v1"}"#.to_string()
            } else {
                let payload = req.split("\r\n\r\n").nth(1).unwrap_or("");
                json!({"saw": first, "payload": payload}).to_string()
            };
            let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body);
        }
    });
    port
}

async fn relay_listener() -> (AsyncListener, String) {
    let l = AsyncListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", l.local_addr().unwrap());
    (l, url)
}

fn registry(port: u16, rec: Arc<Recorder>) -> Registry {
    let mut r = Registry::new();
    let scratch = std::env::temp_dir().join(format!("relay-helper-test-{}", uuid_like()));
    r.register(Arc::new(ProPresenter::new(ProPresenterConfig { api_host: "127.0.0.1".into(), api_port: port }, rec, scratch)));
    r
}

fn uuid_like() -> String {
    format!("{}-{:?}", std::process::id(), std::time::Instant::now()).chars().filter(char::is_ascii_alphanumeric).collect()
}

async fn next_text<S>(ws: &mut S) -> Value
where
    S: StreamExt<Item = Result<Message, tokio_tungstenite::tungstenite::Error>> + Unpin,
{
    loop {
        match tokio::time::timeout(Duration::from_secs(5), ws.next()).await.expect("a frame within 5 s") {
            Some(Ok(Message::Text(t))) => return serde_json::from_str(&t).unwrap(),
            Some(Ok(_)) => {}
            other => panic!("connection ended: {other:?}"),
        }
    }
}

#[tokio::test]
async fn pairing_trades_a_code_for_a_token() {
    let (listener, url) = relay_listener().await;
    let server = tokio::spawn(async move {
        let (s, _) = listener.accept().await.unwrap();
        let mut ws = tokio_tungstenite::accept_async(s).await.unwrap();
        let first = next_text(&mut ws).await;
        assert_eq!(first["type"], "pair");
        assert_eq!(first["code"], "ABC-123");
        // With no name given, the computer's own.
        assert!(first["name"].as_str().is_some_and(|n| !n.is_empty() && n != "xyzzy"), "{first}");
        let reply = ToHelper::Paired { helper_id: "h1".into(), token: "secret-token".into() };
        ws.send(Message::text(serde_json::to_string(&reply).unwrap())).await.unwrap();
    });
    let cfg = Config { relay_url: url, ..Config::default() };
    let paired = client::pair(cfg, " ABC-123 ").await.unwrap();
    assert_eq!((paired.helper_id.as_str(), paired.token.as_str()), ("h1", "secret-token"));
    server.await.unwrap();

    let (listener, url) = relay_listener().await;
    tokio::spawn(async move {
        let (s, _) = listener.accept().await.unwrap();
        let mut ws = tokio_tungstenite::accept_async(s).await.unwrap();
        let _ = next_text(&mut ws).await;
        let refuse = ToHelper::Refused { reason: "That code was already used.".into() };
        ws.send(Message::text(serde_json::to_string(&refuse).unwrap())).await.unwrap();
    });
    let err = client::pair(Config { relay_url: url, ..Config::default() }, "x").await.unwrap_err();
    assert_eq!(err, "That code was already used.");
}

#[tokio::test]
async fn a_running_helper_waits_to_be_paired_and_starts_over_when_the_settings_change() {
    let dir = std::env::temp_dir().join(format!("relay-helper-serve-{}", uuid_like()));
    let path = dir.join("helper.json");
    Config::default().save(&path).unwrap();
    let every = Duration::from_millis(20);
    // Run by hand, unpaired (no token, or no address): it says so and stops.
    for half in [Config::default(), Config { relay_url: "ws://127.0.0.1:1".into(), ..Config::default() }, Config { token: "t".into(), ..Config::default() }] {
        half.save(&path).unwrap();
        let err = client::serve(&path, false, every, |_| Registry::new()).await.unwrap_err();
        assert!(err.starts_with("Pair this computer first"), "{err}");
    }
    Config::default().save(&path).unwrap();

    let (listener, url) = relay_listener().await;
    let watched = path.clone();
    let helper = tokio::spawn(async move { client::serve(&watched, true, every, |_| Registry::new()).await });
    let mut cfg = Config { relay_url: url, helper_id: "h1".into(), token: "old".into(), ..Config::default() };
    cfg.save(&path).unwrap();
    let accept = async || {
        let (s, _) = tokio::time::timeout(Duration::from_secs(5), listener.accept()).await.expect("helper dials").unwrap();
        tokio_tungstenite::accept_async(s).await.unwrap()
    };
    let mut ws = accept().await;
    assert_eq!(next_text(&mut ws).await["token"], "old");

    // Refused at login: it waits to be paired again, and then connects with no restart.
    ws.send(Message::text(serde_json::to_string(&ToHelper::Refused { reason: "removed".into() }).unwrap())).await.unwrap();
    cfg.token = "new".into();
    cfg.save(&path).unwrap();
    let mut ws = accept().await;
    assert_eq!(next_text(&mut ws).await["token"], "new");

    // A change while connected drops the old connection and dials with the new settings.
    cfg.name = "Booth".into();
    cfg.save(&path).unwrap();
    let mut again = accept().await;
    assert_eq!(next_text(&mut again).await["name"], "Booth");
    assert!(!helper.is_finished());
    helper.abort();
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn reaper_is_offered_only_once_a_folder_is_chosen_and_each_capability_says_what_it_does() {
    let offered = |cfg: &Config| client::registry_for(cfg, Arc::new(Recorder(Mutex::new(vec![])))).infos();
    let mut cfg = Config::default();
    assert_eq!(offered(&cfg).iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["propresenter"]);
    cfg.reaper.projects = "/tmp/services".into();
    let both = offered(&cfg);
    assert_eq!(both.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["propresenter", "reaper"]);
    assert!(both[0].label.starts_with("ProPresenter:") && both[1].label.starts_with("REAPER:"), "{both:?}");
    cfg.ableton.enabled = true;
    let all = offered(&cfg);
    assert_eq!(all.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["ableton", "propresenter", "reaper"]);
    assert!(all[0].label.starts_with("Ableton Live:"), "{all:?}");
}

#[test]
fn only_one_helper_holds_a_settings_file() {
    let dir = std::env::temp_dir().join(format!("relay-helper-lock-{}", uuid_like()));
    let path = dir.join("helper.json");
    let first = relay_helper::config::lock(&path).unwrap();
    assert!(first.is_some());
    assert!(relay_helper::config::lock(&path).unwrap().is_none());
    drop(first);
    assert!(relay_helper::config::lock(&path).unwrap().is_some());
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn hello_calls_and_results() {
    let port = fake_propresenter();
    let rec = Arc::new(Recorder(Mutex::new(vec![])));
    let (listener, url) = relay_listener().await;
    let cfg = Config { relay_url: url, helper_id: "h1".into(), token: "tok".into(), name: "FOH Mac".into(), ..Config::default() };
    let reg = registry(port, Arc::clone(&rec));
    let helper = tokio::spawn(async move { client::run(cfg, reg).await });

    let (s, _) = listener.accept().await.unwrap();
    let mut ws = tokio_tungstenite::accept_async(s).await.unwrap();
    let hello = next_text(&mut ws).await;
    assert_eq!(hello["type"], "hello");
    assert_eq!(hello["token"], "tok");
    assert_eq!(hello["name"], "FOH Mac");
    assert_eq!(hello["capabilities"][0]["id"], "propresenter");
    let ops = if cfg!(windows) { json!(["status", "open_files", "ccli_log", "api", "listen", "next", "quit"]) } else { json!(["status", "open_files", "ccli_log", "api", "listen", "next"]) };
    assert_eq!(hello["capabilities"][0]["ops"], ops);

    let ask = |id: u64, op: &str, args: Value| serde_json::to_string(&ToHelper::Call { id, cap: "propresenter".into(), op: op.into(), args }).unwrap();

    ws.send(Message::text(ask(1, "status", Value::Null))).await.unwrap();
    let r = next_text(&mut ws).await;
    assert_eq!((r["id"].as_u64(), r["ok"].as_bool()), (Some(1), Some(true)));
    assert_eq!(r["data"]["api_reachable"], true);
    assert_eq!(r["data"]["version"]["host_description"], "ProPresenter 22");

    ws.send(Message::text(ask(2, "api", json!({"method": "POST", "path": "/v1/looks", "body": {"a": 1}})))).await.unwrap();
    let r = next_text(&mut ws).await;
    assert_eq!(r["ok"], true);
    assert_eq!(r["data"]["status"], 200);
    let body: Value = serde_json::from_slice(&decoded(&r["data"]["body_b64"])).unwrap();
    assert!(body["saw"].as_str().unwrap().starts_with("POST /v1/looks"));
    assert_eq!(body["payload"], "{\"a\":1}");
    assert_eq!(r["data"]["content_type"], "application/json");

    ws.send(Message::text(ask(3, "api", json!({"method": "GET", "path": "/etc/passwd"})))).await.unwrap();
    let r = next_text(&mut ws).await;
    assert_eq!((r["ok"].as_bool(), r["id"].as_u64()), (Some(false), Some(3)));
    assert!(r["error"].as_str().unwrap().contains("/v1/"));

    let data = base64::engine::general_purpose::STANDARD.encode(b"song bytes");
    ws.send(Message::text(ask(4, "open_files", json!({"files": [{"name": "Song A.pro", "data_b64": data}]})))).await.unwrap();
    let r = next_text(&mut ws).await;
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(r["data"]["opened"], 1);
    {
        let opened = rec.0.lock().unwrap();
        assert_eq!(opened.len(), 1);
        assert_eq!(std::fs::read(&opened[0]).unwrap(), b"song bytes");
    }

    ws.send(Message::text(ask(5, "open_files", json!({"files": [{"name": "../evil.pro", "data_b64": ""}]})))).await.unwrap();
    assert_eq!(next_text(&mut ws).await["ok"], false);
    ws.send(Message::text(ask(6, "nope", Value::Null))).await.unwrap();
    assert!(next_text(&mut ws).await["error"].as_str().unwrap().contains("no 'nope' operation"));
    let other = serde_json::to_string(&ToHelper::Call { id: 7, cap: "obs".into(), op: "x".into(), args: Value::Null }).unwrap();
    ws.send(Message::text(other)).await.unwrap();
    assert!(next_text(&mut ws).await["error"].as_str().unwrap().contains("no 'obs' capability"));

    ws.send(Message::text(serde_json::to_string(&ToHelper::Ping).unwrap())).await.unwrap();
    assert_eq!(next_text(&mut ws).await["type"], "pong");

    // Dropping the connection makes the helper dial again, and say hello again.
    drop(ws);
    let (s, _) = tokio::time::timeout(Duration::from_secs(8), listener.accept()).await.expect("helper reconnects").unwrap();
    let mut ws = tokio_tungstenite::accept_async(s).await.unwrap();
    assert_eq!(next_text(&mut ws).await["type"], "hello");

    // A refusal stops the helper for good.
    ws.send(Message::text(serde_json::to_string(&ToHelper::Refused { reason: "removed".into() }).unwrap())).await.unwrap();
    let ended = tokio::time::timeout(Duration::from_secs(5), helper).await.expect("helper stops").unwrap();
    assert!(ended.unwrap_err().contains("refused"));
}

fn decoded(b64: &Value) -> Vec<u8> {
    base64::engine::general_purpose::STANDARD.decode(b64.as_str().unwrap()).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_status_stream_is_handed_over_and_version_is_read() {
    let reg = registry(fake_propresenter(), Arc::new(Recorder(Mutex::new(vec![]))));
    let version = reg.call("propresenter", "api", json!({"method": "GET", "path": "/version"})).await.unwrap();
    assert_eq!(version["status"], 200);
    // Only reading it: nothing else outside `/v1/` is reached.
    assert!(reg.call("propresenter", "api", json!({"method": "DELETE", "path": "/version"})).await.is_err());

    let opened = reg.call("propresenter", "listen", json!({"paths": ["status/slide"]})).await.unwrap();
    assert_eq!(opened["status"], 200);
    let stream = opened["stream"].as_str().unwrap().to_owned();
    let (mut heard, mut ended) = (Vec::new(), false);
    while !ended {
        let next = reg.call("propresenter", "next", json!({"stream": stream})).await.unwrap();
        heard.extend(decoded(&next["data_b64"]));
        ended = next["ended"] == true;
    }
    assert!(String::from_utf8_lossy(&heard).contains("status/slide"), "{heard:?}");

    // More than one read's worth arrives whole.
    let long: Vec<String> = (0..4000).map(|n| format!("status/{n:040}")).collect();
    let opened = reg.call("propresenter", "listen", json!({"paths": long})).await.unwrap();
    let (mut heard, mut ended) = (Vec::new(), false);
    while !ended {
        let next = reg.call("propresenter", "next", json!({"stream": opened["stream"]})).await.unwrap();
        heard.extend(decoded(&next["data_b64"]));
        ended = next["ended"] == true;
    }
    assert!(String::from_utf8_lossy(&heard).contains(long.last().unwrap()), "{} bytes", heard.len());

    // Opening another closes the first.
    let second = reg.call("propresenter", "listen", json!({"paths": []})).await.unwrap();
    assert_ne!(second["stream"], opened["stream"]);
    let old = reg.call("propresenter", "next", json!({"stream": stream})).await.unwrap();
    assert_eq!((old["ended"].clone(), old["data_b64"].clone()), (json!(true), json!("")));
    assert!(reg.call("propresenter", "listen", json!({})).await.is_err());
}

#[tokio::test]
async fn api_port_must_be_set() {
    let rec = Arc::new(Recorder(Mutex::new(vec![])));
    let reg = registry(0, rec);
    let status = reg.call("propresenter", "status", Value::Null).await.unwrap();
    assert_eq!(status["api_configured"], false);
    let err = reg.call("propresenter", "api", json!({"path": "/v1/looks"})).await.unwrap_err();
    assert!(err.contains("network port"));
}

#[test]
fn file_names_and_api_paths() {
    for ok in ["Song.pro", "Amazing Grace (G).PRO", "é.pro"] {
        assert!(safe_name(ok).is_ok(), "{ok}");
    }
    for bad in ["", ".hidden.pro", "a/b.pro", "a\\b.pro", "C:evil.pro", "song.exe", "song", "a\0.pro", "a\".pro", "%PATH%.pro", &"x".repeat(250)] {
        assert!(safe_name(bad).is_err(), "{bad:?}");
    }
    // Windows: a name with `&` and no space must still reach `start` inside quotes.
    assert_eq!(start_line(std::path::Path::new("Rock&Roll.pro")), "/C start \"\" \"Rock&Roll.pro\"");
    for ok in ["/v1/looks", "/v1/look/ABC-123/trigger", "/v1/presentation/active?x=1"] {
        assert!(check_api_path(ok).is_ok(), "{ok}");
    }
    for bad in ["", "v1/looks", "/v2/looks", "/v1/../etc", "/v1//x", "/v1/a b", "/v1/a#b", "/v1/@host", "/v1/x\r\nHost: evil"] {
        assert!(check_api_path(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn config_round_trips_and_is_private() {
    let dir = std::env::temp_dir().join(format!("relay-helper-cfg-{}", uuid_like()));
    let path = dir.join("nested").join("helper.json");
    assert_eq!(Config::load(&path).unwrap(), Config::default());
    let cfg = Config {
        relay_url: "ws://x".into(),
        helper_id: "h".into(),
        token: "t".into(),
        name: "n".into(),
        tls_pin: "AB".repeat(32),
        tls_key: "CD".repeat(32),
        others: vec!["10.0.0.5:443".into()],
        propresenter: ProPresenterConfig { api_host: "127.0.0.1".into(), api_port: 50402 },
        reaper: relay_helper::config::ReaperConfig { projects: "/records".into(), ..Default::default() },
        ableton: relay_helper::config::AbletonConfig { enabled: true, sets: "/sets".into(), program: String::new(), port: 39201 },
        music: relay_helper::config::MusicConfig { enabled: true },
    };
    cfg.save(&path).unwrap();
    assert_eq!(Config::load(&path).unwrap(), cfg);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    }
    std::fs::write(&path, "{ not json").unwrap();
    assert!(Config::load(&path).is_err());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn frames_have_stable_shapes() {
    let call: ToHelper = serde_json::from_str(r#"{"type":"call","id":9,"cap":"propresenter","op":"status"}"#).unwrap();
    assert_eq!(call, ToHelper::Call { id: 9, cap: "propresenter".into(), op: "status".into(), args: Value::Null });
    let ok = serde_json::to_value(FromHelper::ok(1, json!({"a": 1}))).unwrap();
    assert_eq!(ok, json!({"type": "result", "id": 1, "ok": true, "data": {"a": 1}}));
    let err = serde_json::to_value(FromHelper::err(2, "no")).unwrap();
    assert_eq!(err, json!({"type": "result", "id": 2, "ok": false, "error": "no"}));
}

/// A Relay with its own certificate: a TLS listener whose certificate the test makes, and that certificate's fingerprint.
async fn tls_relay() -> (AsyncListener, String, String) {
    tls_relay_with(rcgen::generate_simple_self_signed(vec!["relay.test".to_string()]).unwrap()).await
}

async fn tls_relay_with(key: rcgen::CertifiedKey<rcgen::KeyPair>) -> (AsyncListener, String, String) {
    let der = key.cert.der().to_vec();
    let fp = tls::fingerprint_of(&der);
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(
        tokio_rustls::rustls::ServerConfig::builder_with_provider(Arc::new(tokio_rustls::rustls::crypto::aws_lc_rs::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![key.cert.der().clone()], tokio_rustls::rustls::pki_types::PrivateKeyDer::Pkcs8(key.signing_key.serialize_der().into()))
            .unwrap(),
    ));
    let inner = AsyncListener::bind("127.0.0.1:0").await.unwrap();
    let addr = inner.local_addr().unwrap();
    // The helper dials this port; each connection is wrapped in TLS, then handed to a plain WebSocket accept on a pipe.
    let front = AsyncListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("wss://127.0.0.1:{}", front.local_addr().unwrap().port());
    tokio::spawn(async move {
        loop {
            let Ok((tcp, _)) = front.accept().await else { return };
            let acceptor = acceptor.clone();
            let target = addr;
            tokio::spawn(async move {
                let Ok(mut tls_stream) = acceptor.accept(tcp).await else { return };
                let Ok(mut plain) = tokio::net::TcpStream::connect(target).await else { return };
                let _ = tokio::io::copy_bidirectional(&mut tls_stream, &mut plain).await;
            });
        }
    });
    (inner, url, fp)
}

#[tokio::test]
async fn a_pinned_certificate_is_the_only_one_trusted() {
    let (listener, url, fp) = tls_relay().await;
    tokio::spawn(async move {
        loop {
            let Ok((s, _)) = listener.accept().await else { return };
            tokio::spawn(async move {
                let Ok(mut ws) = tokio_tungstenite::accept_async(s).await else { return };
                let _ = next_text(&mut ws).await;
                let reply = ToHelper::Paired { helper_id: "h1".into(), token: "tok".into() };
                let _ = ws.send(Message::text(serde_json::to_string(&reply).unwrap())).await;
            });
        }
    });
    // The right fingerprint, written the way Relay's admin page shows it (colons), connects.
    let colons = fp.as_bytes().chunks(2).map(|c| std::str::from_utf8(c).unwrap()).collect::<Vec<_>>().join(":");
    let good = Config { relay_url: url.clone(), tls_pin: tls::clean_pin(&colons).unwrap(), ..Config::default() };
    assert_eq!(client::pair(good, "x").await.unwrap().token, "tok");
    // Another certificate's fingerprint is refused before anything is sent.
    let wrong = Config { relay_url: url.clone(), tls_pin: "00".repeat(32), ..Config::default() };
    assert!(client::pair(wrong, "x").await.unwrap_err().starts_with("Cannot reach Relay"));
    // No pin: a self-signed certificate is not one the public roots vouch for.
    let none = Config { relay_url: url, ..Config::default() };
    assert!(client::pair(none, "x").await.is_err());
}

/// Relay tells its key; the helper keeps it, and then trusts another certificate with that key: the next one, or a spare's.
#[tokio::test]
async fn the_key_relay_tells_is_kept_and_trusted_behind_another_certificate() {
    use rcgen::PublicKeyData;
    let made = rcgen::generate_simple_self_signed(vec!["relay.test".to_string()]).unwrap();
    let key = tls::fingerprint_of(&made.signing_key.subject_public_key_info()).to_lowercase();
    let (listener, url, fp) = tls_relay_with(made).await;
    let told = key.clone();
    tokio::spawn(async move {
        loop {
            let Ok((s, _)) = listener.accept().await else { return };
            let told = told.clone();
            tokio::spawn(async move {
                let Ok(mut ws) = tokio_tungstenite::accept_async(s).await else { return };
                let _ = next_text(&mut ws).await;
                let welcome = ToHelper::Welcome { relay_version: "1".into(), key_pin: told };
                let _ = ws.send(Message::text(serde_json::to_string(&welcome).unwrap())).await;
                let _ = ws.close(None).await;
            });
        }
    });
    let dir = std::env::temp_dir().join(format!("relay-helper-key-{}", uuid_like()));
    let path = dir.join("helper.json");
    let first = Config { relay_url: url.clone(), token: "t".into(), helper_id: "h".into(), tls_pin: fp, ..Config::default() };
    first.save(&path).unwrap();
    let at = path.clone();
    let helper = tokio::spawn(async move { client::serve(&at, true, Duration::from_millis(50), |_| Registry::new()).await });
    let kept = async {
        loop {
            let now = Config::load(&path).unwrap_or_default();
            if !now.tls_key.is_empty() {
                return now;
            }
            tokio::time::sleep(Duration::from_millis(20)).await; // allow-sleep: between two looks at a file, whose writing nothing announces
        }
    };
    let kept = tokio::time::timeout(Duration::from_secs(5), kept).await.expect("the key is kept");
    helper.abort();
    assert_eq!(kept, Config { tls_key: key.to_uppercase(), ..first });

    // Another certificate than the pinned one: trusted by its key, and only by its key.
    let other = Config { tls_pin: "00".repeat(32), ..kept };
    assert_eq!(client::session(&other, &Registry::new()).await, Ok(false));
    let stranger = Config { tls_key: "11".repeat(32), ..other.clone() };
    assert!(client::session(&stranger, &Registry::new()).await.is_err());
    let none = Config { tls_key: String::new(), ..other };
    assert!(client::session(&none, &Registry::new()).await.is_err());
    let _ = std::fs::remove_dir_all(dir);
}

/// Relay names its spare; the helper keeps that without dropping the connection, and dials it when the first address is dead.
#[tokio::test]
async fn the_spare_relay_names_is_dialled_when_the_first_address_is_dead() {
    let (listener, url, fp) = tls_relay().await;
    let spare = url.trim_start_matches("wss://").to_owned();
    let (named, hellos) = (spare.clone(), Arc::new(std::sync::atomic::AtomicU32::new(0)));
    let counted = Arc::clone(&hellos);
    tokio::spawn(async move {
        loop {
            let Ok((s, _)) = listener.accept().await else { return };
            let (named, counted) = (named.clone(), Arc::clone(&counted));
            tokio::spawn(async move {
                let Ok(mut ws) = tokio_tungstenite::accept_async(s).await else { return };
                let _ = next_text(&mut ws).await;
                counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let told = ToHelper::Addresses { addresses: vec![named, "relay.example:443".into(), "0.0.0.0:443".into(), "10.0.0.5:0".into()] };
                let _ = ws.send(Message::text(serde_json::to_string(&told).unwrap())).await;
                while ws.next().await.is_some_and(|m| m.is_ok()) {}
            });
        }
    });
    let dir = std::env::temp_dir().join(format!("relay-helper-others-{}", uuid_like()));
    let path = dir.join("helper.json");
    let first = Config { relay_url: url, token: "t".into(), helper_id: "h".into(), tls_pin: fp, ..Config::default() };
    first.save(&path).unwrap();
    let at = path.clone();
    let helper = tokio::spawn(async move { client::serve(&at, true, Duration::from_millis(20), |_| Registry::new()).await });
    let kept = async {
        while Config::load(&path).unwrap_or_default().others.is_empty() {
            tokio::time::sleep(Duration::from_millis(20)).await; // allow-sleep: between two looks at a file, whose writing nothing announces
        }
    };
    tokio::time::timeout(Duration::from_secs(5), kept).await.expect("the address is kept");
    tokio::time::sleep(Duration::from_millis(300)).await; // allow-sleep: shows that no second connection arrives
    assert_eq!(hellos.load(std::sync::atomic::Ordering::SeqCst), 1, "a connection that works is not dropped for it");
    helper.abort();
    assert_eq!(Config::load(&path).unwrap(), Config { others: vec![spare.clone()], ..first.clone() }, "only what can be dialled is kept");

    // The first address is dead: nothing listens on it any more.
    let gone = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
    let moved = Config { relay_url: format!("wss://{gone}"), others: vec!["127.0.0.1:1".into(), spare], ..first };
    let config = moved.clone();
    let session = tokio::spawn(async move { client::session(&config, &Registry::new()).await });
    let arrived = async {
        while hellos.load(std::sync::atomic::Ordering::SeqCst) < 2 {
            tokio::time::sleep(Duration::from_millis(20)).await; // allow-sleep: between two looks at a counter
        }
    };
    tokio::time::timeout(Duration::from_secs(5), arrived).await.expect("the spare is dialled");
    session.abort();
    // Another Relay's certificate there gets no token, and without a pin nothing vouches for it.
    let stranger = Config { tls_pin: "00".repeat(32), ..moved.clone() };
    assert!(client::session(&stranger, &Registry::new()).await.is_err());
    let unpinned = Config { tls_pin: String::new(), ..moved };
    assert!(client::session(&unpinned, &Registry::new()).await.is_err());
    assert_eq!(hellos.load(std::sync::atomic::Ordering::SeqCst), 2);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn only_addresses_that_can_be_dialled_are_kept() {
    let clean = |all: &[&str]| client::clean_addresses(&all.iter().map(ToString::to_string).collect::<Vec<_>>());
    assert_eq!(clean(&["10.0.0.6:443", "10.0.0.5:443", "10.0.0.6:443"]), ["10.0.0.5:443", "10.0.0.6:443"]);
    assert!(clean(&["", "10.0.0.5", "wss://10.0.0.5:443", "relay.local:443", "0.0.0.0:443", "10.0.0.5:0", "10.0.0.5:443/x"]).is_empty());
    let many: Vec<String> = (1..=60).map(|n| format!("10.0.0.{n}:443")).collect();
    assert_eq!(client::clean_addresses(&many).len(), 8);
}

#[test]
fn fingerprints_are_cleaned() {
    let fp = "AB".repeat(32);
    assert_eq!(tls::clean_pin(&fp.to_lowercase()).unwrap(), fp);
    assert!(tls::clean_pin(&"ab:".repeat(31)).is_err(), "62 digits is not a SHA-256");
    assert!(tls::clean_pin("not a fingerprint").is_err());
    assert!(tls::clean_pin(&"G".repeat(64)).is_err());
    assert_eq!(tls::fingerprint_of(b""), "E3B0C44298FC1C149AFBF4C8996FB92427AE41E4649B934CA495991B7852B855");
}

#[tokio::test]
async fn a_connection_that_goes_quiet_is_dropped_so_run_dials_again() {
    let (listener, url) = relay_listener().await;
    let cfg = Config { relay_url: url, helper_id: "h1".into(), token: "tok".into(), name: "n".into(), ..Config::default() };
    let reg = registry(1, Arc::new(Recorder(Mutex::new(vec![]))));
    let keep = client::Keepalive { ping_every: Duration::from_millis(100), dead_after: Duration::from_millis(400) };
    let helper = tokio::spawn(async move { client::session_with(&cfg, &reg, keep).await });
    // The "Relay" accepts the socket at the TCP level and then reads and answers nothing: what a sleeping laptop's
    // half-open connection looks like from the other side.
    let (s, _) = listener.accept().await.unwrap();
    let ws = tokio_tungstenite::accept_async(s).await.unwrap();
    let (_sink, _stream) = ws.split();
    let ended = tokio::time::timeout(Duration::from_secs(4), helper).await.expect("the helper gives up on silence").unwrap();
    assert_eq!(ended, Ok(false));
}

#[tokio::test]
async fn a_connection_that_can_no_longer_send_ends_while_relay_still_talks() {
    // Every send fails; Relay's pings keep arriving, so the silence limit never runs out.
    let sink = Box::pin(futures_util::sink::unfold((), |(), _: Message| async { Err::<(), &str>("broken") }));
    let stream = Box::pin(futures_util::stream::unfold((), |()| async {
        tokio::time::sleep(Duration::from_millis(20)).await; // allow-sleep: the gap between Relay's pings
        Some((Ok(Message::text(r#"{"type":"ping"}"#)), ()))
    }));
    let reg = registry(1, Arc::new(Recorder(Mutex::new(vec![]))));
    let keep = client::Keepalive { ping_every: Duration::from_millis(100), dead_after: Duration::from_secs(60) };
    let ended = tokio::time::timeout(Duration::from_secs(4), client::converse(sink, stream, &reg, keep)).await;
    assert!(!ended.expect("the helper kept a connection it cannot answer on"), "not a refusal");
}

/// The flags a hidden child needs are set in one place (`child.rs`); the flicker itself only shows on Windows.
#[test]
fn every_program_the_helper_starts_goes_through_the_hidden_helper() {
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut seen = 0;
    for entry in std::fs::read_dir(src).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "rs") || path.file_name().is_some_and(|n| n == "child.rs") {
            continue;
        }
        seen += 1;
        let code = std::fs::read_to_string(&path).unwrap();
        assert!(!code.contains("Command::new"), "{}: start programs with child::hidden", path.display());
    }
    assert!(seen > 5, "the sources were read");
}

#[test]
fn the_login_entries_name_the_program() {
    let exe = std::path::Path::new("/Applications/Relay Helper/relay-helper");
    let log = std::path::Path::new("/Users/a&b/Library/Logs/Relay Helper.log");
    let plist = autostart::plist(exe, Some(std::path::Path::new("/tmp/x<y>.json")), log);
    assert!(plist.contains("<string>org.relay.helper</string>"));
    assert!(plist.contains("<string>/Applications/Relay Helper/relay-helper</string>\n    <string>run</string>\n    <string>--background</string>"));
    assert!(plist.contains("<key>RunAtLoad</key>\n  <true/>") && plist.contains("<key>KeepAlive</key>\n  <true/>"));
    assert!(plist.contains("/tmp/x&lt;y&gt;.json") && plist.contains("/Users/a&amp;b/"));
    assert!(!autostart::plist(exe, None, log).contains("EnvironmentVariables"));
    assert_eq!(
        autostart::launch_agent_path(std::path::Path::new("/Users/a")),
        std::path::PathBuf::from("/Users/a/Library/LaunchAgents/org.relay.helper.plist")
    );
    assert_eq!(
        autostart::run_value(std::path::Path::new(r"C:\Program Files\Relay Helper\relay-helper.exe")),
        r#""C:\Program Files\Relay Helper\relay-helper.exe" run --background"#
    );
}

#[tokio::test]
async fn the_ccli_log_is_read_newest_first_and_a_bad_one_is_refused() {
    let dir = std::env::temp_dir().join(format!("relay-ccli-{}", uuid_like()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("CCLIData.json");
    let p = ProPresenter::new(ProPresenterConfig::default(), Arc::new(Recorder(Mutex::new(Vec::new()))), dir.clone()).with_ccli_log(file.clone());
    let read = || p.call("ccli_log", json!({}));
    assert!(read().await.unwrap_err().contains("not written"), "no log yet");
    std::fs::write(&file, "").unwrap();
    assert_eq!(read().await.unwrap(), json!({"entries": []}), "an empty log");
    let song = |title: &str, date: f64| json!({"title": title, "date": date, "song": {"ccliNumber": 42}, "autoReported": false});
    std::fs::write(&file, json!({"pending": [song("Later", 100.5)], "processing": [], "processed": [song("Earlier", 0.0)]}).to_string()).unwrap();
    assert_eq!(read().await.unwrap()["entries"], json!([{"title": "Later", "ccli": 42, "at": 978_307_300}, {"title": "Earlier", "ccli": 42, "at": 978_307_200}]));
    std::fs::write(&file, "not json").unwrap();
    assert!(read().await.unwrap_err().contains("could not be read"));
    std::fs::remove_dir_all(dir).unwrap();
}
