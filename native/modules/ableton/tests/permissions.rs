#![allow(clippy::unwrap_used, reason = "a test panics to fail")]
//! Who may change what (TEST-22), and that a refused save is not reported as saved (TEST-05).

use std::sync::Arc;

use relay_core::testkit::{route, Gate, Route, Store};
use relay_core::{Host, Module, Shutdown};
use relay_module_ableton::Ableton;
use serde_json::json;

const TABLE: &[Route] = &[
    route("POST", "/api/admin/ableton/control", "ableton.control"),
    route("POST", "/api/admin/ableton/app", "ableton.control"),
    route("PUT", "/api/admin/ableton/settings", "ableton.manage"),
];

fn rig() -> (Ableton, Arc<Gate>, Arc<Store>) {
    let store = Arc::new(Store::default());
    let gate = Arc::new(Gate::default());
    let host = Host::new(Shutdown::new()).with_store(Arc::clone(&store) as _);
    host.set_authorizer(Arc::clone(&gate) as _);
    let module = Ableton::new();
    module.attach(&host);
    (module, gate, store)
}

#[tokio::test]
async fn every_changing_route_asks_for_its_permission() {
    let (module, gate, _) = rig();
    let problems = gate.audit(module.routes(), TABLE, &[include_str!("../src/routes.rs"), include_str!("../src/lib.rs")]).await;
    assert_eq!(problems, Vec::<String>::new());
}

#[tokio::test]
async fn a_refused_save_is_not_reported_as_saved() {
    let (module, _, store) = rig();
    let said = store.refuses(module.routes(), "PUT", "/api/admin/ableton/settings", &json!({})).await;
    assert!(said.contains("The settings could not be saved."), "{said}");
}
