//! The connection test of a module that is not set up says what is missing (`Module::test`, #764).

use std::sync::Arc;

use relay_core::{Config, Host, Module, Registry, Shutdown};
use relay_module_dante::Dante;
use serde_json::json;

#[tokio::test]
async fn a_module_that_is_not_set_up_says_what_is_missing() {
    let dir = std::env::temp_dir().join(format!("relay-dante-connection-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut registry = Registry::new(Arc::new(Config::load(&dir.join("config.json")).unwrap()), Host::new(Shutdown::new()));
    let module = Arc::new(Dante::new());
    registry.register(std::sync::Arc::clone(&module) as _).unwrap();
    assert!(module.has_test());
    assert_eq!(module.test().await, json!({"ok": false, "detail": "No Dante devices found yet. Check the Dante network port and that mDNS reaches this computer."}));
    let _ = std::fs::remove_dir_all(dir);
}
