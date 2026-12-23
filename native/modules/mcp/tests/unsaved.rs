#![allow(clippy::unwrap_used, reason = "a test panics to fail")]
//! A refused save is not reported as saved (TEST-05), and the two lists saved at once both stick (audit test 24).

use std::sync::Arc;

use axum::http::request::Parts;
use axum::response::Response;
use relay_core::future::BoxFuture;
use relay_core::testkit::Store;
use relay_core::access::Caller;
use relay_core::{Authorizer, Host, Module, Shutdown};
use relay_module_mcp::CommandCenter;
use serde_json::json;

/// Somebody signed in who may do everything.
struct Admin;

impl Authorizer for Admin {
    fn require<'a>(&'a self, _request: &'a Parts, _permission: &'static str) -> BoxFuture<'a, Result<(), Response>> {
        Box::pin(async { Ok(()) })
    }

    fn caller<'a>(&'a self, _request: &'a Parts) -> BoxFuture<'a, Option<Caller>> {
        Box::pin(async { Some(Caller { id: 1, username: "admin".to_owned(), ..Caller::default() }) })
    }
}

fn rig() -> (CommandCenter, Arc<Store>) {
    let store = Arc::new(Store::default());
    let host = Host::new(Shutdown::new()).with_store(Arc::clone(&store) as _);
    host.set_authorizer(Arc::new(Admin));
    let module = CommandCenter::new();
    module.attach(&host);
    (module, store)
}

const TOOLS: &str = "/api/admin/mcp/tools";
const PIPELINES: &str = "/api/admin/mcp/pipelines";

#[tokio::test]
async fn a_refused_save_is_not_reported_as_saved() {
    let (module, store) = rig();
    for (uri, body) in [(TOOLS, json!({"disabled": []})), (PIPELINES, json!({"pipelines": []}))] {
        let said = store.refuses(module.routes(), "PUT", uri, &body).await;
        assert!(said.contains("The settings could not be saved."), "{said}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_saves_at_once_both_stick() {
    let (module, store) = rig();
    for round in 0..3 {
        store.put("mcp", json!({}));
        let (tool, name) = (format!("tool{round}"), format!("Service {round}"));
        let answers = store
            .at_once(
                module.routes(),
                ("PUT", TOOLS.to_owned(), json!({"disabled": [tool]})),
                ("PUT", PIPELINES.to_owned(), json!({"pipelines": [{"name": name, "steps": [{"command": "stage.start", "args": {}}]}]})),
            )
            .await;
        assert_eq!(answers, [200, 200]);
        let saved = store.get("mcp");
        assert_eq!((saved["disabled"].as_array().map(Vec::len), saved["pipelines"].as_array().map(Vec::len)), (Some(1), Some(1)), "{saved}");
    }
}
