#![allow(clippy::unwrap_used, reason = "a test panics to fail")]
//! Every route that saves the lighting setup says so when it could not (TEST-05).

use std::sync::Arc;

use relay_core::testkit::{Gate, Store};
use relay_core::{Host, Module, Shutdown};
use relay_module_lighting::Lighting;
use serde_json::json;

const A: &str = "/api/admin/lighting";

#[tokio::test]
async fn every_write_route_says_when_it_could_not_save() {
    let store = Arc::new(Store::default());
    store.put("lighting", json!({"pages": [{"id": "p1", "name": "Stage", "cues": []}]}));
    let host = Host::new(Shutdown::new()).with_store(Arc::clone(&store) as _);
    host.set_authorizer(Arc::new(Gate::default()));
    let module = Lighting::new();
    module.attach(&host);
    for (uri, body) in [
        (format!("{A}/settings"), json!({"programs": []})),
        (format!("{A}/pages"), json!({"pages": []})),
        (format!("{A}/pages/p1/screen"), json!({"on": true})),
    ] {
        let said = store.refuses(module.routes(), "PUT", &uri, &body).await;
        assert!(said.contains("The settings could not be saved."), "{uri}: {said}");
    }
}
