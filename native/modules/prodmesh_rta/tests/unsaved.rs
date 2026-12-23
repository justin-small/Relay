#![allow(clippy::unwrap_used, reason = "a test panics to fail")]
//! A refused save is not reported as saved (TEST-05).

use std::sync::Arc;

use relay_core::testkit::{Gate, Store};
use relay_core::{Host, Module, Shutdown};
use relay_module_prodmesh_rta::ProdMeshRta;
use serde_json::json;

#[tokio::test]
async fn a_refused_save_is_not_reported_as_saved() {
    let store = Arc::new(Store::default());
    let host = Host::new(Shutdown::new()).with_store(Arc::clone(&store) as _);
    host.set_authorizer(Arc::new(Gate::default()));
    let module = ProdMeshRta::new();
    module.attach(&host);
    let said = store.refuses(module.routes(), "PUT", "/api/admin/prodmesh-rta/settings", &json!({"url": "ws://127.0.0.1:9/rta"})).await;
    assert!(said.contains("The settings could not be saved."), "{said}");
}
