#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! The settings and Bridge routes and the viewer pages, on the real module with the permission check, the settings store and the page service
//! the server provides standing in as small real implementations. The caller is named by a header (`x-user`, `x-perms`).

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::http::request::Parts;
use axum::http::{Method, Request, StatusCode};
use axum::response::{IntoResponse, Response};
use http_body_util::BodyExt;
use relay_core::access::Caller;
use relay_core::caps::{PageService, PagesCap, PAGES};
use relay_core::future::BoxFuture;
use relay_core::{Authorizer, Host, Module, SettingsStore, Shutdown};
use relay_module_ndi::service::Service;
use relay_module_ndi::Ndi;
use serde_json::{json, Value};
use tower::ServiceExt;

fn caller_of(parts: &Parts) -> Option<Caller> {
    let id: i64 = parts.headers.get("x-user")?.to_str().ok()?.parse().ok()?;
    let perms: BTreeSet<String> = parts.headers.get("x-perms").and_then(|v| v.to_str().ok()).unwrap_or("").split(',').filter(|p| !p.is_empty()).map(str::to_owned).collect();
    Some(Caller { id, username: format!("user{id}"), name: String::new(), role: "member".into(), permissions: perms })
}

fn code(c: StatusCode) -> Response {
    let mut r = Response::new(Body::empty());
    *r.status_mut() = c;
    r
}

#[derive(Default)]
struct Accounts {
    notes: Mutex<Vec<String>>,
}

impl Authorizer for Accounts {
    fn require<'a>(&'a self, request: &'a Parts, permission: &'static str) -> BoxFuture<'a, Result<(), Response>> {
        Box::pin(async move {
            match caller_of(request) {
                None => Err(code(StatusCode::UNAUTHORIZED)),
                Some(c) if c.can(permission) => Ok(()),
                Some(_) => Err(code(StatusCode::FORBIDDEN)),
            }
        })
    }
    fn note<'a>(&'a self, _r: &'a Parts, action: &'a str, _summary: &'a str, _target: &'a str, _d: Option<Value>) -> BoxFuture<'a, ()> {
        Box::pin(async move { self.notes.lock().unwrap().push(action.to_owned()) })
    }
}

#[derive(Default)]
struct Store(Mutex<HashMap<String, Value>>, std::sync::atomic::AtomicBool);

impl SettingsStore for Store {
    fn read(&self, key: &str) -> Option<Value> {
        self.0.lock().unwrap().get(key).cloned()
    }
    fn save(&self, key: &str, changes: &Value) -> Result<(), relay_core::AppError> {
        if self.1.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(relay_core::AppError::new(relay_core::ErrorCode::Internal).because("the disk is full"));
        }
        let mut m = self.0.lock().unwrap();
        let mut cur = m.get(key).cloned().unwrap_or_else(|| json!({}));
        for (k, v) in changes.as_object().into_iter().flatten() {
            cur[k] = v.clone();
        }
        m.insert(key.to_owned(), cur);
        Ok(())
    }
    fn replace(&self, key: &str, value: &Value) -> Result<(), relay_core::AppError> {
        self.0.lock().unwrap().insert(key.to_owned(), value.clone());
        Ok(())
    }
    fn add_secret(&self, _key: &str, _field: &str) {}
}

/// The server's page service as far as a page of this module needs it: anyone with a user header may see it, and a render says what it was given.
struct Pages;

impl PageService for Pages {
    fn gate<'a>(&'a self, request: &'a Parts, permission: &'a str) -> BoxFuture<'a, Result<Caller, Response>> {
        Box::pin(async move {
            match caller_of(request) {
                None => Err(code(StatusCode::UNAUTHORIZED)),
                Some(c) if c.can(permission) => Ok(c),
                Some(_) => Err(code(StatusCode::FORBIDDEN)),
            }
        })
    }
    fn render(&self, template: &str, context: &Value, status: u16) -> Response {
        (StatusCode::from_u16(status).unwrap(), json!({"template": template, "context": context}).to_string()).into_response()
    }
    fn user_nav(&self, _can: &dyn Fn(&str) -> bool) -> Vec<Value> {
        Vec::new()
    }
    fn crew_nav(&self, _can: &dyn Fn(&str) -> bool) -> Vec<Value> {
        Vec::new()
    }
    fn crew_scripts(&self, _can: &dyn Fn(&str) -> bool) -> Vec<String> {
        Vec::new()
    }
    fn crew_styles(&self, _can: &dyn Fn(&str) -> bool) -> Vec<String> {
        Vec::new()
    }
    fn admin_port(&self) -> u16 {
        443
    }
    fn certificate(&self) -> Option<Vec<u8>> {
        None
    }
}

struct Rig {
    module: Ndi,
    accounts: Arc<Accounts>,
    store: Arc<Store>,
}

const MANAGE: &str = "ndi.view,ndi.manage";

fn rig(saved: Value) -> Rig {
    let store = Arc::new(Store::default());
    store.0.lock().unwrap().insert("ndi".to_owned(), saved.clone());
    let accounts = Arc::new(Accounts::default());
    let host = Host::new(Shutdown::new()).with_store(std::sync::Arc::clone(&store) as _);
    host.set_authorizer(std::sync::Arc::clone(&accounts) as _);
    host.provide("core", PAGES, Arc::new(PagesCap(Arc::new(Pages))));
    let module = Ndi::with_service(host.clone(), Service::new(host, saved));
    Rig { module, accounts, store }
}

impl Rig {
    async fn call(&self, method: Method, uri: &str, perms: Option<&str>, body: Option<Value>) -> (StatusCode, Value) {
        let mut req = Request::builder().method(method).uri(uri).header("content-type", "application/json");
        if let Some(p) = perms {
            req = req.header("x-user", "1").header("x-perms", p);
        }
        let req = req.body(body.map_or_else(Body::empty, |b| Body::from(b.to_string()))).unwrap();
        let res = self.module.routes().oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned())))
    }

    async fn put(&self, uri: &str, body: Value) -> (StatusCode, Value) {
        self.call(Method::PUT, uri, Some(MANAGE), Some(body)).await
    }

    fn saved(&self) -> Value {
        self.store.0.lock().unwrap()["ndi"].clone()
    }
}

#[tokio::test]
async fn only_someone_who_may_manage_changes_the_settings() {
    let r = rig(json!({}));
    assert_eq!(r.call(Method::PUT, "/api/admin/ndi/settings", None, Some(json!({}))).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(r.call(Method::PUT, "/api/admin/ndi/settings", Some("ndi.view"), Some(json!({}))).await.0, StatusCode::FORBIDDEN);
    assert_eq!(r.call(Method::PUT, "/api/admin/ndi/bridge", Some("ndi.view"), Some(json!({"machines": []}))).await.0, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn a_page_that_has_the_current_version_waits_for_the_next_one() {
    let r = rig(json!({}));
    let read = |uri: String| {
        let r = &r;
        async move { r.call(Method::GET, &uri, Some(MANAGE), None).await }
    };
    let (c, first) = read("/api/admin/ndi?since=-1".to_owned()).await;
    assert_eq!(c, StatusCode::OK, "a page with nothing yet is answered at once");
    let since = format!("/api/admin/ndi?since={}", first["version"]);
    let waiting = read(since);
    tokio::pin!(waiting);
    // allow-sleep: shows no answer comes while nothing has changed
    assert!(tokio::time::timeout(std::time::Duration::from_millis(300), &mut waiting).await.is_err(), "held while nothing changes");
    assert_eq!(r.put("/api/admin/ndi/settings", json!({"view_fps": 5})).await.0, StatusCode::OK);
    let (c, next) = tokio::time::timeout(std::time::Duration::from_secs(5), waiting).await.expect("a change answers it");
    assert_eq!(c, StatusCode::OK);
    assert_ne!(next["version"], first["version"]);
}

#[tokio::test]
async fn each_setting_is_checked_with_python_s_sentence() {
    let r = rig(json!({}));
    let says = |body: Value, sentence: &'static str| {
        let r = &r;
        async move {
            let (c, b) = r.put("/api/admin/ndi/settings", body).await;
            assert_eq!((c, b["detail"].as_str().unwrap_or_default()), (StatusCode::BAD_REQUEST, sentence));
        }
    };
    says(json!({"extra_ips": ["nope"]}), "Extra addresses must be IP addresses, like 192.168.20.5.").await;
    says(json!({"extra_ips": "10.0.0.1"}), "Extra addresses must be IP addresses, like 192.168.20.5.").await;
    says(json!({"servers": ["bad host"]}), "A discovery server is an address like 192.168.1.20 or 192.168.1.20:5959.").await;
    says(json!({"mdns": "yes"}), "Multicast DNS is on or off.").await;
    says(json!({"view_fps": 31}), "Frames per second is a whole number from 1 to 30.").await;
    says(json!({"view_fps": 0}), "Frames per second is a whole number from 1 to 30.").await;
    says(json!({"view_fps": true}), "Frames per second is a whole number from 1 to 30.").await;
    says(json!({"view_fps": 1.5}), "Frames per second is a whole number from 1 to 30.").await;
    says(json!({"view_quality": 10}), "Picture quality is a whole number from 20 to 90.").await;
    says(json!({"view_width": 99999}), "The widest picture is a whole number from 320 to 1920.").await;
    says(json!({"view_max": 9}), "Sources watched at once is a whole number from 1 to 8.").await;
    says(json!({"view_bandwidth": "medium"}), "Picture detail is high or low.").await;
    says(json!({"view_bandwidth": 1}), "Picture detail is high or low.").await;
    says(json!({"tally": {"CAM": 0}}), "A camera number is a whole number from 1 to 999.").await;
    says(json!({"tally": {"CAM": 1000}}), "A camera number is a whole number from 1 to 999.").await;
    says(json!({"tally": [1]}), "A camera number is a whole number from 1 to 999.").await;
    says(json!({"multiviews": {}}), "Multiviews are a list.").await;
    says(json!({"watch": []}), "Watching a source is on or off.").await;
    says(json!({"watch": {"on": "yes"}}), "Watching a source is on or off.").await;
    says(json!({"watch": {"hold": 2}}), "The hold time is a whole number of seconds from 3 to 300.").await;
    says(json!({"watch": {"hold": 301}}), "The hold time is a whole number of seconds from 3 to 300.").await;
    says(json!({"watch": {"hold": true}}), "The hold time is a whole number of seconds from 3 to 300.").await;
    says(json!({"watch": {"sources": [1]}}), "Watch at most 32 sources, by name.").await;
    says(json!({"watch": {"sources": (0..33).map(|n| n.to_string()).collect::<Vec<_>>()}}), "Watch at most 32 sources, by name.").await;
    says(json!({"watch": {"schedule": "schedule:relay:nope"}}), "That schedule does not exist.").await;
    says(json!({"mdns": false}), "With multicast DNS off, add a discovery server or an extra address, or nothing can be found.").await;
    assert!(r.saved().get("view_fps").is_none(), "a refused change saves nothing");
    assert!(r.accounts.notes.lock().unwrap().is_empty(), "and is not audited");
}

#[tokio::test]
async fn a_good_change_is_saved_cleaned_audited_and_answered_as_the_new_snapshot() {
    let r = rig(json!({"view_fps": 10}));
    let (c, b) = r.put("/api/admin/ndi/settings", json!({"view_bandwidth": "low", "view_quality": 90, "view_max": 1, "tally": {"CAM": 3}, "watch": {"on": true, "hold": 30}, "groups": ["Cam A", "cam  a"]})).await;
    assert_eq!(c, StatusCode::OK);
    assert_eq!((b["settings"]["view_bandwidth"].clone(), b["settings"]["view_fps"].clone(), b["settings"]["view_quality"].clone()), (json!("low"), json!(10), json!(90)), "what was not sent stays");
    assert_eq!(b["settings"]["groups"], json!(["Cam A"]));
    assert_eq!(b["settings"]["tally"], json!({"CAM": 3}));
    assert_eq!((b["settings"]["watch"]["on"].clone(), b["settings"]["watch"]["hold"].clone(), b["settings"]["watch"]["sound"].clone()), (json!(true), json!(30), json!(true)), "a watch change merges into the watch settings");
    assert_eq!(r.saved()["view_bandwidth"], "low");
    assert_eq!(*r.accounts.notes.lock().unwrap(), vec!["ndi.settings".to_owned()]);
    assert_eq!(b["running"], false);
    let (_, b2) = r.put("/api/admin/ndi/settings", json!({"watch": {"hold": 60}})).await;
    assert_eq!((b2["settings"]["watch"]["on"].clone(), b2["settings"]["watch"]["hold"].clone()), (json!(true), json!(60)), "only the keys sent change");
    let (c, b) = r.put("/api/admin/ndi/settings", json!({"mdns": false, "servers": ["10.0.0.9"]})).await;
    assert_eq!((c, b["settings"]["mdns"].clone()), (StatusCode::OK, json!(false)), "off is allowed with a server to ask");
}

#[tokio::test]
async fn the_bridge_machines_are_kept_and_shown_with_their_start_text() {
    let r = rig(json!({}));
    let bad = r.put("/api/admin/ndi/bridge", json!({"machines": "x"})).await;
    assert_eq!((bad.0, bad.1["detail"].clone()), (StatusCode::BAD_REQUEST, json!("Keep at most 8 Bridge machines.")));
    let many: Vec<Value> = (0..9).map(|n| json!({"name": format!("M{n}"), "address": "10.0.0.1"})).collect();
    assert_eq!(r.put("/api/admin/ndi/bridge", json!({"machines": many})).await.0, StatusCode::BAD_REQUEST);
    let (c, b) = r.put("/api/admin/ndi/bridge", json!({"machines": [{"name": "A", "address": "bad address!"}]})).await;
    assert_eq!((c, b["detail"].as_str().unwrap_or_default().starts_with("Give each machine its own name")), (StatusCode::BAD_REQUEST, true));
    let (c, b) = r.put("/api/admin/ndi/bridge", json!({"machines": [{"name": "A", "address": "10.0.0.1"}, {"name": "a", "address": "10.0.0.2"}]})).await;
    assert_eq!(c, StatusCode::BAD_REQUEST, "two machines may not share a name");
    assert!(b["detail"].is_string());
    let (c, b) = r.put("/api/admin/ndi/bridge", json!({"machines": [{"name": "Main", "role": "host", "address": "203.0.113.5", "port": 5991}]})).await;
    assert_eq!(c, StatusCode::OK);
    assert_eq!((b["bridge"][0]["name"].clone(), b["bridge"][0]["port"].clone(), b["bridge"][0]["role"].clone()), (json!("Main"), json!(5991), json!("host")));
    assert_eq!(b["bridge"][0]["start"]["windows"], "NDI Bridge.exe /host /autorun");
    assert_eq!(r.saved()["bridge"][0]["address"], "203.0.113.5");
    assert!(r.accounts.notes.lock().unwrap().contains(&"ndi.bridge".to_owned()));
    let (_, b) = r.put("/api/admin/ndi/bridge", json!({"machines": []})).await;
    assert_eq!(b["bridge"], json!([]), "an empty list removes them all");
}

#[tokio::test]
async fn the_viewer_pages_need_the_view_permission_and_a_source_that_is_there() {
    let r = rig(json!({"multiviews": [{"id": "wall", "name": "Wall", "layout": "2x2", "boxes": []}]}));
    assert_eq!(r.call(Method::GET, "/ndi/view/CAM%20A", None, None).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(r.call(Method::GET, "/ndi/view/CAM%20A", Some("crew.use"), None).await.0, StatusCode::FORBIDDEN);
    let (c, b) = r.call(Method::GET, "/ndi/view/CAM%20A", Some("ndi.view"), None).await;
    assert_eq!((c, b), (StatusCode::NOT_FOUND, json!("That NDI source is not available.")), "NDI is not running, so there is no such source");
    assert_eq!(r.call(Method::GET, "/ndi/multiview/wall", None, None).await.0, StatusCode::UNAUTHORIZED);
    let (c, b) = r.call(Method::GET, "/ndi/multiview/wall", Some("ndi.view"), None).await;
    assert_eq!((c, b), (StatusCode::NOT_FOUND, json!("That multiview is not available.")));
}

#[tokio::test]
async fn a_watch_may_follow_a_schedule_that_exists_or_none() {
    let r = rig(json!({}));
    r.store.0.lock().unwrap().insert("schedules".to_owned(), json!([{"id": "abc", "name": "Sunday", "enabled": true, "windows": []}]));
    let (c, b) = r.put("/api/admin/ndi/settings", json!({"watch": {"schedule": "schedule:relay:abc"}})).await;
    assert_eq!((c, b["settings"]["watch"]["schedule"].clone()), (StatusCode::OK, json!("schedule:relay:abc")));
    let (c, b) = r.put("/api/admin/ndi/settings", json!({"watch": {"schedule": ""}})).await;
    assert_eq!((c, b["settings"]["watch"]["schedule"].clone()), (StatusCode::OK, json!("")), "no schedule means always");
    assert_eq!(r.put("/api/admin/ndi/settings", json!({"watch": {"schedule": 5}})).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(r.put("/api/admin/ndi/settings", json!({"watch": {"schedule": "schedule:relay:zzz"}})).await.0, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn saving_the_outputs_keeps_one_whose_module_is_off() {
    let r = rig(json!({"out_on": ["away:page"]}));
    for body in [json!({"on": []}), json!({"on": ["away:page"]}), json!({"fps": 10})] {
        let (code, said) = r.put("/api/admin/ndi/outputs", body.clone()).await;
        assert_eq!(code, StatusCode::OK, "{body}: {said}");
        assert_eq!(r.saved()["out_on"], json!(["away:page"]), "{body}");
    }
    assert_eq!(r.put("/api/admin/ndi/outputs", json!({"on": ["never:saved"]})).await.0, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn settings_that_cannot_be_written_are_refused_and_not_taken_into_use() {
    let r = rig(json!({"tests": [{"id": "t1", "name": "Bars", "kind": "bars"}]}));
    r.store.1.store(true, std::sync::atomic::Ordering::SeqCst);
    let service = r.module.slot().lock().unwrap().clone().unwrap();
    let before = service.settings();
    for (uri, body) in [
        ("/api/admin/ndi/settings", json!({"tally": {"PC (Cam)": 2}})),
        ("/api/admin/ndi/panel-video", json!({"sources": ["PC (Cam)"]})),
        ("/api/admin/ndi/outputs", json!({"fps": 10})),
        ("/api/admin/ndi/tests", json!({"tests": []})),
        ("/api/admin/ndi/bridge", json!({"machines": []})),
    ] {
        let (code, said) = r.put(uri, body).await;
        assert_eq!(code, StatusCode::INTERNAL_SERVER_ERROR, "{uri}: {said}");
        assert_eq!(said["detail"], "The settings could not be saved.", "{uri}");
        assert_eq!(service.settings(), before, "{uri}");
    }
    assert!(r.accounts.notes.lock().unwrap().is_empty(), "nothing to audit");
}
