#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! The server tells a module which port its own listener opened (#763): for a stand-in module with a port of its own.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use relay_auth::{Auth, Cost, NewUser};
use relay_core::future::BoxFuture;
use relay_core::module::Host;
use relay_core::screens::{ListenerPorts, LISTENER_PORTS};
use relay_core::{AppError, Config, Listener, Manifest, Module, Registry, Shutdown};
use relay_server::app::{App, Options};
use serde_json::{json, Value};

const MANIFEST: Manifest = Manifest { id: "tv", name: "TV", version: "1", summary: "", settings_key: "tv", guide: "", uses: &[], route_prefixes: &["/tv"], renamed_from: "", section: "Screens" };

struct Tv;

impl Module for Tv {
    fn manifest(&self) -> &Manifest {
        &MANIFEST
    }

    fn start(&self, _host: Host, _settings: Value) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async { Ok(()) })
    }

    fn stop(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }

    fn listeners(&self) -> Vec<Listener> {
        vec![Listener { name: "screens", label: "TV screens", port_setting: "port", default_port: 8090, prefixes: &["/tv"], traffic: "viewers" }]
    }
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_module_learns_the_port_its_listener_opened() {
    let dir = std::env::temp_dir().join(format!("relay-listenerports-{}-{:x}", std::process::id(), rand::random::<u32>()));
    std::fs::create_dir_all(&dir).unwrap();
    let screens = free_port();
    let config = dir.join("config.json");
    std::fs::write(&config, json!({"port": 0, "admin_port": 0, "host": "127.0.0.1", "admin_host": "127.0.0.1", "modules": {"tv": {"enabled": true}}, "tv": {"port": screens}}).to_string()).unwrap();
    // This test is the only one in its process.
    std::env::set_var("RELAY_HOME", &dir);
    std::env::set_var("RELAY_DATABASE", dir.join("relay.db"));
    std::env::set_var("RELAY_CERT_DIR", dir.join("certs"));
    let auth = Auth::open(&dir.join("relay.db"), Cost::fast()).await.unwrap();
    let password = format!("{:016x}{:016x}", rand::random::<u64>(), rand::random::<u64>());
    auth.create_user(NewUser { username: "admin", name: "admin", role: "admin", password: &password, temporary: false }, None).await.unwrap();

    let shutdown = Shutdown::new();
    let host = Host::new(shutdown.clone());
    let mut registry = Registry::new(Arc::new(Config::load(&config).unwrap()), host.clone());
    registry.register(Arc::new(Tv)).unwrap();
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
    let app = App::start(options, Arc::new(registry), host.clone(), shutdown.clone()).await.unwrap();
    let ports = host.using::<ListenerPorts>(LISTENER_PORTS).expect("the server says which listeners are open");
    assert_eq!((ports.0)("tv.screens"), Some(screens));
    assert_eq!((ports.0)("tv.nothing"), None);
    drop(app);
    let _ = std::fs::remove_dir_all(&dir);
}
