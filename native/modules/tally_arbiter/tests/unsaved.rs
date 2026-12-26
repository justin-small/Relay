#![allow(clippy::unwrap_used, reason = "a test panics to fail")]
//! A refused save is not reported as saved (TEST-05).

use std::sync::Arc;

use relay_core::testkit::{Gate, Store};
use relay_core::{Host, Module, Shutdown};
use relay_module_tally_arbiter::TallyArbiter;
use serde_json::json;

#[tokio::test]
async fn a_refused_save_is_not_reported_as_saved() {
    let store = Arc::new(Store::default());
    let host = Host::new(Shutdown::new()).with_store(Arc::clone(&store) as _);
    host.set_authorizer(Arc::new(Gate::default()));
    let module = TallyArbiter::new();
    module.attach(&host);
    for (path, body) in [("settings", json!({"host": "10.0.0.5"})), ("pins", json!({"n": 1, "device": ""}))] {
        let said = store.refuses(module.routes(), "PUT", &format!("/api/admin/tally-arbiter/{path}"), &body).await;
        assert!(said.contains("The settings could not be saved."), "{path}: {said}");
    }
}
