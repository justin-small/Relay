#![allow(clippy::unwrap_used, reason = "a test panics to fail")]
//! Who may change what (TEST-22), and that a refused save is not reported as saved (TEST-05).

use std::sync::Arc;

use relay_core::testkit::{route, Gate, Route, Store};
use relay_core::{Host, Module, Shutdown};
use relay_module_rf_monitor::RfMonitor;
use serde_json::json;

const TABLE: &[Route] = &[
    route("PUT", "/api/admin/rf-monitor/settings", "rf_monitor.manage"),
    route("POST", "/api/admin/rf-monitor/sweep", "rf_monitor.control"),
    route("POST", "/api/admin/rf-monitor/autogain", "rf_monitor.manage"),
    route("POST", "/api/admin/rf-monitor/preflight", "rf_monitor.control"),
    route("POST", "/api/admin/rf-monitor/clean", "rf_monitor.control"),
    route("POST", "/api/admin/rf-monitor/spurs", "rf_monitor.manage"),
    route("POST", "/api/admin/rf-monitor/forget", "rf_monitor.control"),
    route("POST", "/api/admin/rf-monitor/baselines", "rf_monitor.manage"),
    route("DELETE", "/api/admin/rf-monitor/baselines/{id}", "rf_monitor.manage"),
    route("POST", "/api/admin/rf-monitor/baseline", "rf_monitor.manage"),
    route("DELETE", "/api/admin/rf-monitor/clips/{id}", "rf_monitor.manage"),
];

fn rig() -> (RfMonitor, Arc<Gate>, Arc<Store>) {
    let store = Arc::new(Store::default());
    let gate = Arc::new(Gate::default());
    let host = Host::new(Shutdown::new()).with_store(Arc::clone(&store) as _);
    host.set_authorizer(Arc::clone(&gate) as _);
    let module = RfMonitor::new();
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
    let said = store.refuses(module.routes(), "PUT", "/api/admin/rf-monitor/settings", &json!({})).await;
    assert!(said.contains("The settings could not be saved."), "{said}");
}
