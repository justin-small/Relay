#![allow(clippy::unwrap_used, reason = "a test panics to fail")]
//! Who may change what (TEST-22), and that a refused save is not reported as saved (TEST-05).

use std::sync::Arc;

use relay_core::testkit::{route, Gate, Route, Store};
use relay_core::{Host, Module, Shutdown};
use relay_module_button_surface::ButtonSurface;
use serde_json::json;

const TABLE: &[Route] = &[
    route("POST", "/api/admin/button-surface", "button_surface.manage"),
    route("POST", "/api/admin/button-surface/press/{button}", "button_surface.manage"),
    // A panel presses with its own key, not an account.
    route("POST", "/api/panels/{panel}/buttons/{button}", ""),
];

fn rig() -> (ButtonSurface, Arc<Gate>, Arc<Store>) {
    let store = Arc::new(Store::default());
    let gate = Arc::new(Gate::default());
    let host = Host::new(Shutdown::new()).with_store(Arc::clone(&store) as _);
    host.set_authorizer(Arc::clone(&gate) as _);
    let module = ButtonSurface::new();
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
    let said = store.refuses(module.routes(), "POST", "/api/admin/button-surface", &json!({"buttons": []})).await;
    assert!(said.contains("The settings could not be saved."), "{said}");
}
