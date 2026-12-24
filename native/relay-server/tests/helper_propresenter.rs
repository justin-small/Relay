#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! ProPresenter reached through the Relay Helper instead of the network (#497): the whole server, the real helper paired with it,
//! and a fake ProPresenter that only the helper is told about. Status, test, following, control, pictures and a helper going away.

#[path = "../../modules/propresenter/tests/fake/mod.rs"]
mod fake;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use relay_auth::{Auth, Cost, NewUser};
use relay_core::module::Host;
use relay_core::{Config, Registry, Shutdown};
use relay_helper::client;
use relay_helper::config::{Config as HelperConfig, ProPresenterConfig};
use relay_helper::propresenter::{ProPresenter, SystemOpener};
use relay_server::app::{App, Options};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;

const B: &str = "/api/admin/propresenter";

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Admin {
    port: u16,
    pin: String,
    cookie: String,
}

impl Admin {
    /// One request over TLS, pinned the way the helper pins: the status and the whole reply.
    async fn raw(&self, method: &str, path: &str, body: &Value) -> (u16, Vec<u8>) {
        let Ok(Some(tokio_tungstenite::Connector::Rustls(config))) = relay_helper::tls::pinned_connector(&self.pin, "") else { panic!("no connector") };
        let tcp = TcpStream::connect(("127.0.0.1", self.port)).await.unwrap();
        let mut tls = TlsConnector::from(config).connect("localhost".try_into().unwrap(), tcp).await.unwrap();
        let body = if body.is_null() { String::new() } else { body.to_string() };
        let request = format!("{method} {path} HTTP/1.1\r\nHost: localhost:{}\r\nConnection: close\r\nCookie: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", self.port, self.cookie, body.len());
        tls.write_all(request.as_bytes()).await.unwrap();
        let mut raw = Vec::new();
        let _ = tls.read_to_end(&mut raw).await;
        let status = String::from_utf8_lossy(&raw).split(' ').nth(1).unwrap().parse().unwrap();
        (status, raw)
    }

    async fn send(&self, method: &str, path: &str, body: &Value) -> (u16, Value) {
        let (status, raw) = self.raw(method, path, body).await;
        let text = String::from_utf8_lossy(&raw);
        let body = text.split_once("\r\n\r\n").map_or("", |p| p.1);
        let json = body.find('{').and_then(|a| body.rfind('}').map(|b| &body[a..=b]));
        (status, json.and_then(|j| serde_json::from_str(j).ok()).unwrap_or(Value::Null))
    }

    async fn until(&self, what: &str, path: &str, ok: impl Fn(&Value) -> bool) -> Value {
        let mut last = Value::Null;
        for _ in 0..80 {
            last = self.send("GET", path, &Value::Null).await.1;
            if ok(&last) {
                return last;
            }
            tokio::time::sleep(Duration::from_millis(50)).await; // allow-sleep: polls for a state the server reaches on its own
        }
        panic!("never happened: {what}: {last}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn propresenter_is_followed_and_controlled_through_the_helper() {
    let dir = Dir(std::env::temp_dir().join(format!("relay-pphelper-{}-{:x}", std::process::id(), rand::random::<u32>())));
    std::fs::create_dir_all(&dir.0).unwrap();
    let config = dir.0.join("config.json");
    std::fs::write(&config, json!({"port": 0, "admin_port": 0, "host": "127.0.0.1", "admin_host": "127.0.0.1"}).to_string()).unwrap();
    // The only test in this binary, so nothing else reads these while they are set.
    std::env::set_var("RELAY_DATABASE", dir.0.join("relay.db"));
    std::env::set_var("RELAY_CERT_DIR", dir.0.join("certs"));
    let auth = Auth::open(&dir.0.join("relay.db"), Cost::fast()).await.unwrap();
    let password = format!("{:016x}{:016x}", rand::random::<u64>(), rand::random::<u64>());
    let user = auth.create_user(NewUser { username: "admin", name: "admin", role: "admin", password: &password, temporary: false }, None).await.unwrap();
    let cookie = format!("relay_admin={}", auth.start_session(&user, "password", None, "").await.unwrap().token);

    let shutdown = Shutdown::new();
    let host = Host::new(shutdown.clone());
    let mut registry = Registry::new(Arc::new(Config::load(&config).unwrap()), host.clone());
    let module = relay_server::modules::all().into_iter().find(|m| m.manifest().id == "propresenter").unwrap();
    relay_server::modulehost::register_permissions(std::slice::from_ref(&module)).unwrap();
    registry.register(module).unwrap();
    let registry = Arc::new(registry);
    let options = Options {
        config_path: config.clone(),
        settings: Arc::new(relay_config::Settings::new(&config)),
        app_dir: PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../app"),
        version: "9.9.9".into(),
        install_name: "Test".into(),
        announce: false,
        tick: Duration::from_secs(3600),
        audio: false,
    };
    let app = App::start(options, Arc::clone(&registry), host.clone(), shutdown.clone()).await.unwrap();
    registry.set_enabled("propresenter", true).await.unwrap();
    let admin = Admin { port: app.admin_port(), pin: app.fingerprint(), cookie };

    // ProPresenter listens on the helper's own computer; Relay is never given its address.
    let propresenter = fake::Fake::start().await;
    let (status, made) = admin.send("POST", "/api/admin/helpers/code", &Value::Null).await;
    assert_eq!(status, 200, "{made}");
    let start = HelperConfig { relay_url: format!("wss://127.0.0.1:{}", admin.port), name: "FOH Mac".into(), tls_pin: admin.pin.clone(), ..HelperConfig::default() };
    let paired = client::pair(start, made["code"].as_str().unwrap()).await.unwrap();
    let mut caps = relay_helper::capability::Registry::new();
    let api = ProPresenterConfig { api_host: "127.0.0.1".into(), api_port: propresenter.port };
    caps.register(Arc::new(ProPresenter::new(api, Arc::new(SystemOpener), dir.0.join("scratch"))));
    let session = |paired: HelperConfig, caps: relay_helper::capability::Registry| tokio::spawn(async move { client::session(&paired, &caps).await });
    let running = session(paired.clone(), caps.clone());
    let id = paired.helper_id.clone();

    // The helper's own word on its ProPresenter.
    let listed = admin.until("the helper is listed", &format!("{B}/helpers"), |v| v["helpers"][0]["online"] == true).await;
    let one = &listed["helpers"][0];
    assert_eq!((&one["id"], &one["usable"], &one["api_configured"], &one["api_reachable"], &one["version"]), (&json!(id), &json!(true), &json!(true), &json!(true), &json!("ProPresenter 22")), "{listed}");

    let (status, tried) = admin.send("POST", &format!("{B}/test"), &json!({"helper": id})).await;
    assert_eq!((status, &tried["version"]["name"]), (200, &json!("Studio-Mac")), "{tried}");

    // Follow it: no host, no port, only the helper.
    propresenter.lock().song("Amazing Grace", "Songs", vec![("Verse 1", vec!["Amazing grace", "how sweet the sound"])]);
    let (status, saved) = admin.send("POST", B, &json!({"enabled": true, "computers": [{"id": "", "name": "FOH", "helper": id}]})).await;
    assert_eq!((status, &saved["settings"]["helper"]), (200, &json!(id)), "{saved}");
    admin.until("Relay is connected", B, |v| v["state"]["connected"] == true && v["state"]["presentation"]["name"] == "Amazing Grace").await;

    // What ProPresenter says on its stream arrives.
    propresenter.present("P-B", "Coffee");
    admin.until("the next presentation arrives", B, |v| v["state"]["presentation"]["name"] == "Coffee").await;

    // Control goes the same way.
    let (status, stepped) = admin.send("POST", &format!("{B}/step"), &json!({"direction": "next"})).await;
    assert_eq!(status, 200, "{stepped}");
    assert!(propresenter.requests("GET").iter().any(|r| r.0.starts_with("/v1/presentation/active/next/trigger")), "ProPresenter was stepped");

    // A picture comes through byte for byte, though it is not text.
    let (status, reply) = admin.raw("GET", &format!("{B}/thumbnail/P-B/0"), &Value::Null).await;
    let picture = b"\xff\xd8JPEG/v1/presentation/P-B/thumbnail/0";
    assert!(status == 200 && reply.windows(picture.len()).any(|w| w == picture), "{status} {}", String::from_utf8_lossy(&reply));

    // View-only holds here too: nothing that acts is asked of the helper.
    let triggers = || propresenter.requests("GET").iter().filter(|r| r.0.ends_with("/next/trigger") || r.0.starts_with("/v1/trigger/")).count();
    let before = triggers();
    assert_eq!(admin.send("POST", B, &json!({"view_only": true})).await.0, 200);
    assert_eq!(admin.send("POST", &format!("{B}/step"), &json!({"direction": "next"})).await.0, 409);
    assert_eq!(triggers(), before);

    // The helper goes away, and Relay says so; it comes back, and Relay follows again.
    running.abort();
    let _ = running.await;
    admin.until("the lost helper is noticed", B, |v| v["state"]["connected"] == false).await;
    let listed = admin.send("GET", &format!("{B}/helpers"), &Value::Null).await.1;
    assert_eq!((&listed["helpers"][0]["online"], &listed["helpers"][0]["api_reachable"]), (&json!(false), &Value::Null), "{listed}");
    let again = session(paired, caps);
    admin.until("Relay reconnects", B, |v| v["state"]["connected"] == true).await;

    again.abort();
    shutdown.trigger();
    app.server.close();
}
