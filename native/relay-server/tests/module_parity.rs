//! What the module ports had left behind (#764): the status, pills and health a running module adds, and the sentence for a traffic
//! class whose network port is unplugged.

use std::collections::BTreeMap;
use std::sync::Arc;

use relay_captions::engine::Outside;
use relay_core::future::BoxFuture;
use relay_core::{AppError, Config, Health, HealthState, Host, Manifest, Module, Net, Registry, Shutdown, Traffic};
use relay_server::netsock::RoutedNet;
use serde_json::{json, Value};

static MANIFEST: Manifest = Manifest { id: "fake", name: "Fake", version: "1.0.0", summary: "", settings_key: "fake", guide: "", uses: &[], route_prefixes: &[], renamed_from: "", section: "" };

struct Fake;

impl Module for Fake {
    fn manifest(&self) -> &Manifest {
        &MANIFEST
    }
    fn start(&self, _host: Host, _settings: Value) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async { Ok(()) })
    }
    fn stop(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }
    fn health(&self) -> Health {
        Health::new(HealthState::Ok, "Fine")
    }
    fn traffic(&self) -> &'static [Traffic] {
        &[Traffic { id: "fake", label: "Fake", media: false, exclusive: false }]
    }
    fn status(&self) -> serde_json::Map<String, Value> {
        [("fake".to_owned(), json!({"devices": 2}))].into_iter().collect()
    }
    fn pills(&self) -> Vec<Value> {
        vec![json!({"id": "fake", "text": "REC", "href": "#fake"})]
    }
}

fn registry(name: &str, config: &Value) -> (Arc<Registry>, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("relay-parity-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config.json");
    std::fs::write(&path, config.to_string()).unwrap();
    let config = Arc::new(Config::load(&path).unwrap());
    let net = Net::new(Arc::new(RoutedNet::new(Arc::clone(&config), BTreeMap::new())));
    let mut registry = Registry::new(config, Host::new(Shutdown::new()).with_net(net));
    registry.register(Arc::new(Fake)).unwrap();
    (Arc::new(registry), dir)
}

#[tokio::test]
async fn a_running_modules_status_pills_and_health_reach_the_status_and_nothing_does_before_or_after() {
    let (registry, dir) = registry("status", &json!({}));
    let outside = relay_server::captions::AppOutside::new(None, None, Some(Arc::clone(&registry)));
    assert_eq!((outside.pills(), outside.module_status().len()), (json!([]), 0), "not running yet");
    registry.set_enabled("fake", true).await.unwrap();
    assert_eq!(outside.pills(), json!([{"id": "fake", "text": "REC", "href": "#fake"}]));
    assert_eq!(outside.module_status()["fake"], json!({"devices": 2}));
    assert_eq!(registry.health_states()["fake"], "ok");
    registry.set_enabled("fake", false).await.unwrap();
    assert_eq!(outside.pills(), json!([]));
    assert!(registry.health_states().is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn an_unplugged_port_leads_the_health_sentence_by_the_name_relay_db_has_for_it() {
    let key = "mac:02:00:00:00:07:64";
    let (registry, dir) = registry("port", &json!({"modules": {"fake": {"enabled": true}}, "network": {"routes": {"fake": {"key": key}}}}));
    let health = |r: &Registry| r.describe("fake").unwrap()["health"].clone();
    assert_eq!(health(&registry), json!({"state": "warn", "detail": "fake: the chosen network port is not connected to this computer. Using the system's default network instead. Fine"}));
    relay_server::netroute::remember_names([(key.to_owned(), "Booth NIC".to_owned())]);
    assert_eq!(health(&registry)["detail"], "fake: Booth NIC is not connected to this computer. Using the system's default network instead. Fine");
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn the_rust_modules_pills_and_health_replace_the_apps_own() {
    let app = axum::Router::new().route("/api/internal/captions/outside", axum::routing::get(|| async {
        axum::Json(json!({"pills": [{"id": "fake", "text": "from the app"}, {"id": "other", "text": "kept"}], "module_health": {"other": "warn"}}))
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let (registry, dir) = registry("overlay", &json!({}));
    registry.set_enabled("fake", true).await.unwrap();
    let outside = relay_server::captions::AppOutside::new(Some(relay_server::pyapp::PyApp::new(&base, "t")), None, Some(Arc::clone(&registry)));
    outside.watch(Shutdown::new());
    tokio::time::timeout(std::time::Duration::from_secs(4), async {
        while outside.pills().as_array().map_or(0, Vec::len) < 2 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the app answers");
    assert_eq!(outside.pills(), json!([{"id": "other", "text": "kept"}, {"id": "fake", "text": "REC", "href": "#fake"}]));
    assert_eq!(outside.module_health(), json!({"other": "warn", "fake": "ok"}));
    registry.set_enabled("fake", false).await.unwrap();
    assert_eq!(outside.module_health()["fake"], "ok", "health is kept for a few seconds");
    let _ = std::fs::remove_dir_all(dir);
}
