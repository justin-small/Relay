#![allow(clippy::unwrap_used, reason = "a test panics to fail")]
//! Who may change what (TEST-22), and that a refused save is not reported as saved (TEST-05). Nothing here reaches a
//! cloud: its address is a closed port.

use std::collections::HashMap;
use std::sync::Arc;

use relay_core::testkit::{route, Gate, Route, Store};
use relay_core::{Host, Module, Net, Shutdown};
use relay_module_remote_access::cloud::Cloud;
use relay_module_remote_access::service::Service;
use relay_module_remote_access::tunnel::Tunnel;
use relay_module_remote_access::RemoteAccess;
use serde_json::json;

const TABLE: &[Route] = &[
    route("POST", "/api/admin/remote-access/enroll", "remote_access.manage"),
    route("POST", "/api/admin/remote-access/release", "remote_access.manage"),
];

fn rig() -> (RemoteAccess, Arc<Gate>, Arc<Store>) {
    let store = Arc::new(Store::new(HashMap::from([("remote_access".to_owned(), json!({"cloud_url": "http://127.0.0.1:1"}))])));
    let gate = Arc::new(Gate::default());
    let host = Host::new(Shutdown::new()).with_store(Arc::clone(&store) as _);
    host.set_authorizer(Arc::clone(&gate) as _);
    let service = Service::with(host,Cloud::new(Net::unrouted()), Tunnel::new(Net::unrouted()), std::time::Duration::from_secs(60));
    let module = RemoteAccess::with_service(service);
    (module, gate, store)
}

#[tokio::test]
async fn every_changing_route_asks_for_its_permission() {
    let (module, gate, _) = rig();
    let problems = gate.audit(module.routes(), TABLE, &[include_str!("../src/lib.rs")]).await;
    assert_eq!(problems, Vec::<String>::new());
}

#[tokio::test]
async fn an_enrollment_code_is_not_spent_when_nothing_can_be_saved() {
    let (module, _, store) = rig();
    // Had the cloud been asked, the answer would be that it could not be reached.
    let said = store.refuses(module.routes(), "POST", "/api/admin/remote-access/enroll", &json!({"code": "ABCD-EFGH-JKMN"})).await;
    assert!(said.contains("The settings could not be saved."), "{said}");
}

#[tokio::test]
async fn a_release_that_cannot_be_saved_says_so() {
    let (module, _, store) = rig();
    let said = store.refuses(module.routes(), "POST", "/api/admin/remote-access/release", &json!({})).await;
    assert!(said.contains("The settings could not be saved."), "{said}");
}
