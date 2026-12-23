#![allow(clippy::unwrap_used, reason = "a test panics to fail")]
//! Who may change what (TEST-22), and that a refused save is not reported as saved (TEST-05).

use std::sync::Arc;

use relay_core::testkit::{route, Gate, Route, Store};
use relay_core::{Host, Module, Shutdown};
use relay_module_ups::Ups;
use serde_json::json;

const TABLE: &[Route] = &[route("PUT", "/api/admin/ups/settings", "ups.manage")];

fn rig() -> (Ups, Arc<Gate>, Arc<Store>) {
    let store = Arc::new(Store::default());
    let gate = Arc::new(Gate::default());
    let host = Host::new(Shutdown::new()).with_store(Arc::clone(&store) as _);
    host.set_authorizer(Arc::clone(&gate) as _);
    let module = Ups::new();
    module.attach(&host);
    (module, gate, store)
}

#[tokio::test]
async fn every_changing_route_asks_for_its_permission() {
    let (module, gate, _) = rig();
    let problems = gate.audit(module.routes(), TABLE, &[include_str!("../src/routes.rs"), include_str!("../src/lib.rs")]).await;
    assert_eq!(problems, Vec::<String>::new());
}

/// Audit test 24: a community string changed elsewhere while the page saves with its box left empty is the one kept.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_saves_at_once_both_stick() {
    let (module, _, store) = rig();
    store.put("ups", json!({"community": "before", "units": []}));
    let router = module.routes();
    let saving = async move { relay_core::testkit::call(router, "PUT", "/api/admin/ups/settings", &json!({"units": []})).await.map(|a| a.0.as_u16()) };
    let code = store.meanwhile("ups", |v| v["community"] = json!("after"), saving).await;
    assert_eq!(code, Some(Some(200)));
    assert_eq!(store.get("ups")["community"], "after");
}

#[tokio::test]
async fn a_refused_save_is_not_reported_as_saved() {
    let (module, _, store) = rig();
    let said = store.refuses(module.routes(), "PUT", "/api/admin/ups/settings", &json!({"devices": []})).await;
    assert!(said.contains("The settings could not be saved."), "{said}");
}
