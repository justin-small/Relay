#![allow(clippy::unwrap_used, reason = "a test panics to fail")]
//! Who may change what (TEST-22). The refused save needs signage's database, so it is in `signage.rs`.

use std::sync::Arc;

use relay_core::testkit::{route, Gate, Route, Store};
use relay_core::{Host, Module, Shutdown};
use relay_module_signage::Signage;

const MANAGE: &str = "signage.manage";

const TABLE: &[Route] = &[
    // A screen on the wall says what it is showing: it has no account.
    route("POST", "/signage/_/now/{slug}", ""),
    route("POST", "/signage/_/done/{slug}", ""),
    // A device running the signage app asks which screen it shows, with its own key.
    route("POST", "/signage/_/device", ""),
    route("POST", "/api/admin/signage/devices", MANAGE),
    route("PUT", "/api/admin/signage/devices/{did}", MANAGE),
    route("DELETE", "/api/admin/signage/devices/{did}", MANAGE),
    route("PUT", "/api/admin/signage/settings", MANAGE),
    route("POST", "/api/admin/signage/slots", MANAGE),
    route("PUT", "/api/admin/signage/slots/{sid}", MANAGE),
    route("DELETE", "/api/admin/signage/slots/{sid}", MANAGE),
    route("PUT", "/api/admin/signage/override", MANAGE),
    route("DELETE", "/api/admin/signage/override", MANAGE),
    route("PUT", "/api/admin/signage/takeover", MANAGE),
    route("DELETE", "/api/admin/signage/takeover", MANAGE),
    route("DELETE", "/api/admin/signage/takeovers", MANAGE),
    route("POST", "/api/admin/signage/media", MANAGE),
    route("PUT", "/api/admin/signage/media/{mid}/thumb", MANAGE),
    route("PATCH", "/api/admin/signage/media/{mid}", MANAGE),
    route("DELETE", "/api/admin/signage/media/{mid}", MANAGE),
    route("POST", "/api/admin/signage/playlists", MANAGE),
    route("PATCH", "/api/admin/signage/playlists/{pid}", MANAGE),
    route("DELETE", "/api/admin/signage/playlists/{pid}", MANAGE),
    route("POST", "/api/admin/signage/playlists/{pid}/duplicate", MANAGE),
    route("PUT", "/api/admin/signage/playlists/{pid}/items", MANAGE),
    route("POST", "/api/admin/signage/groups", MANAGE),
    route("PUT", "/api/admin/signage/groups/{gid}", MANAGE),
    route("DELETE", "/api/admin/signage/groups/{gid}", MANAGE),
    route("POST", "/api/admin/signage/screens", MANAGE),
    route("PUT", "/api/admin/signage/screens/{sid}", MANAGE),
    route("DELETE", "/api/admin/signage/screens/{sid}", MANAGE),
];

fn rig() -> (Signage, Arc<Gate>, Arc<Store>) {
    let store = Arc::new(Store::default());
    let gate = Arc::new(Gate::default());
    let host = Host::new(Shutdown::new()).with_store(Arc::clone(&store) as _);
    host.set_authorizer(Arc::clone(&gate) as _);
    let module = Signage::new();
    module.attach(&host);
    (module, gate, store)
}

#[tokio::test]
async fn every_changing_route_asks_for_its_permission() {
    let (module, gate, _) = rig();
    let problems = gate.audit(module.routes(), TABLE, &[include_str!("../src/routes.rs"), include_str!("../src/lib.rs")]).await;
    assert_eq!(problems, Vec::<String>::new());
}
