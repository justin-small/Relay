#![allow(clippy::unwrap_used, reason = "a test panics to fail")]
//! Every real module, through the same switch the Modules page uses: on, off and on again. What is off must offer what it
//! offered before it was ever on, and the second "on" must offer what the first did (audit TEST-01, TEST-02).
//!
//! The modules keep files in Relay's state folder and look for programs on this computer, so the check runs in a child of
//! this test binary whose environment points every one of those at a throwaway folder or at nothing.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use relay_core::{Config, Host, Net, Registry, Shutdown};
use relay_server::app::{App, Options};
use relay_server::modulehost::{SealedSecrets, SealedStore};
use relay_server::netsock::RoutedNet;
use serde_json::json;

const CHILD: &str = "RELAY_MODULE_SWITCH_CHILD";

/// What stays on offer while a module is off, as `(module, name)`. Each is a known defect in a module or a deliberate
/// standing offer; the list may only shrink.
const STAYS_WHEN_OFF: &[(&str, &str)] = &[];

#[test]
fn every_module_leaves_and_returns_cleanly() {
    if std::env::var_os(CHILD).is_some() {
        tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap().block_on(switch_each());
        return;
    }
    let home = std::env::temp_dir().join(format!("relay-switch-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("config.json"), "{}").unwrap();
    let nothing = home.join("not-installed");
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "every_module_leaves_and_returns_cleanly", "--nocapture"])
        .env(CHILD, "1")
        .env("RELAY_HOME", &home)
        .env("RELAY_DATABASE", home.join("relay.db"))
        .env("RELAY_CERT_DIR", home.join("certs"))
        .env_remove("RELAY_CONFIG")
        .env_remove("RELAY_DB_BACKUPS")
        .env("PATH", &nothing)
        .env("RELAY_LIVEKIT", &nothing)
        .env("RELAY_LIVEKIT_NO_DOWNLOAD", "1")
        .env("RELAY_CLOUDFLARED", &nothing)
        .env("RELAY_CHROME", &nothing)
        .env("NDI_CONFIG_DIR", &home)
        .env("RELAY_FAKE_DANTE_MDNS", "127.0.0.1:9")
        .status()
        .unwrap();
    let _ = std::fs::remove_dir_all(&home);
    assert!(status.success(), "see the child's output above");
}

/// The server as `launch.rs` wires it, on ports of its own choosing, with no sound and no announcement.
async fn switch_each() {
    let home = relay_core::paths::state_dir();
    let path = home.join("config.json");
    std::fs::write(&path, json!({"port": 0, "admin_port": 0, "host": "127.0.0.1", "admin_host": "127.0.0.1"}).to_string()).unwrap();
    let sealed = Arc::new(relay_config::Settings::new(&path));
    let config = Arc::new(Config::load(&path).unwrap());
    let shutdown = Shutdown::new();
    let net = Net::new(Arc::new(RoutedNet::new(Arc::clone(&config), BTreeMap::new())));
    let host = Host::new(shutdown.clone()).with_store(Arc::new(SealedStore(Arc::clone(&sealed)))).with_net(net);
    host.provide("core", relay_core::caps::SECRETS, Arc::new(relay_core::caps::SecretsCap(Arc::new(SealedSecrets(Arc::clone(&sealed))))));
    let mut registry = Registry::new(config, host.clone());
    relay_server::modules::register_all(&mut registry).unwrap();
    let registry = Arc::new(registry);
    let options = Options {
        config_path: path,
        settings: sealed,
        app_dir: Path::new(env!("CARGO_MANIFEST_DIR")).join("../../app"),
        version: "9.9.9".into(),
        install_name: "Test".into(),
        announce: false,
        tick: Duration::from_secs(3600),
        audio: false,
    };
    let _app = App::start(options, Arc::clone(&registry), host.clone(), shutdown.clone()).await.unwrap();

    let ids = registry.ids();
    let of = |id: &str| -> Vec<String> {
        let part = format!("{id}.");
        host.offered().into_iter().filter(|(who, _)| who == id || who.starts_with(&part)).map(|(_, name)| name).collect()
    };
    let mut wrong = Vec::new();
    for id in ids {
        let allowed: Vec<&str> = STAYS_WHEN_OFF.iter().filter(|(m, _)| *m == id).map(|(_, name)| *name).collect();
        let before = of(id);
        registry.set_enabled(id, true).await.unwrap();
        assert!(registry.running(id), "{id} did not start");
        let first = of(id);
        registry.set_enabled(id, false).await.unwrap();
        let off = of(id);
        registry.set_enabled(id, true).await.unwrap();
        let second = of(id);
        registry.set_enabled(id, false).await.unwrap();

        let left: Vec<&String> = off.iter().filter(|n| !allowed.contains(&n.as_str())).collect();
        if !left.is_empty() {
            wrong.push(format!("{id} still offers this while off: {left:?}"));
        }
        if before != off {
            wrong.push(format!("{id} offers {before:?} before it is first on but {off:?} once off again"));
        }
        if first != second {
            wrong.push(format!("{id} offers {first:?} the first time on but {second:?} the second"));
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}
