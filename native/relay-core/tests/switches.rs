//! The first-run switch rule (#768): a module with no saved switch gets one from whether it was already set up.

use std::sync::Arc;

use relay_core::future::BoxFuture;
use relay_core::module::Manifest;
use relay_core::{AppError, Config, Host, Module, Registry, Shutdown};
use serde_json::{json, Value};

struct Stub(Manifest);

impl Module for Stub {
    fn manifest(&self) -> &Manifest {
        &self.0
    }
    fn configured(&self, settings: &Value) -> bool {
        settings["host"].as_str().is_some_and(|h| !h.is_empty())
    }
    fn start(&self, _host: Host, _settings: Value) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async { Ok(()) })
    }
    fn stop(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }
}

fn stub(id: &'static str, renamed_from: &'static str) -> Arc<dyn Module> {
    Arc::new(Stub(Manifest { id, name: id, version: "1.0.0", summary: "", settings_key: id, guide: "", uses: &[], route_prefixes: &[], renamed_from, section: "" }))
}

#[test]
fn only_a_set_up_integration_starts_on_and_a_saved_switch_is_kept() {
    let dir = std::env::temp_dir().join(format!("relay-switches-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config.json");
    std::fs::write(&path, "{}").unwrap();
    let config = Arc::new(Config::load(&path).unwrap());
    let mut registry = Registry::new(Arc::clone(&config), Host::new(Shutdown::new()));
    for (id, old) in [("fresh", ""), ("setup", ""), ("chosen", ""), ("newname", "oldname")] {
        registry.register(stub(id, old)).unwrap();
    }
    // Written after the config was read, as an import does.
    std::fs::write(&path, json!({"setup": {"host": "10.0.0.5"}, "chosen": {"host": "10.0.0.6"}, "later": 1,
        "modules": {"chosen": {"enabled": false}, "oldname": {"enabled": true}}}).to_string()).unwrap();
    registry.write_missing_switches().unwrap();
    let saved: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(saved["modules"], json!({"chosen": {"enabled": false}, "oldname": {"enabled": true}, "fresh": {"enabled": false},
        "setup": {"enabled": true}, "newname": {"enabled": true}}));
    assert_eq!(saved["later"], 1);
    assert!(registry.enabled("setup") && !registry.enabled("fresh"));
    let _ = std::fs::remove_dir_all(&dir);
}
