//! Crew's routes on a real database and the real trait: the settings page, people and roles, check-in and devices, with the module on and off.
//! The caller is named by a header (`x-user`, `x-perms`) because the accounts live in the server, not in this crate.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::http::request::Parts;
use axum::http::{Method, Request, StatusCode};
use axum::response::Response;
use http_body_util::BodyExt;
use relay_core::access::{Caller, Peer};
use relay_core::future::BoxFuture;
use relay_core::{Authorizer, Host, Module, SettingsStore, Shutdown};
use serde_json::{json, Value};
use sqlx::sqlite::SqlitePoolOptions;
use sqlx::SqlitePool;
use tower::ServiceExt;

struct Accounts {
    notes: Mutex<Vec<(String, String, String)>>,
}

fn denied(code: StatusCode) -> Response {
    let mut r = Response::new(Body::empty());
    *r.status_mut() = code;
    r
}

fn caller_of(parts: &Parts) -> Option<Caller> {
    let id: i64 = parts.headers.get("x-user")?.to_str().ok()?.parse().ok()?;
    let perms: BTreeSet<String> = parts.headers.get("x-perms").and_then(|v| v.to_str().ok()).unwrap_or("").split(',').filter(|p| !p.is_empty()).map(str::to_owned).collect();
    Some(Caller { id, username: format!("user{id}"), name: String::new(), role: "member".into(), permissions: perms })
}

impl Authorizer for Accounts {
    fn require<'a>(&'a self, request: &'a Parts, permission: &'static str) -> BoxFuture<'a, Result<(), Response>> {
        Box::pin(async move {
            match caller_of(request) {
                None => Err(denied(StatusCode::UNAUTHORIZED)),
                Some(c) if c.can(permission) => Ok(()),
                Some(_) => Err(denied(StatusCode::FORBIDDEN)),
            }
        })
    }
    fn caller<'a>(&'a self, request: &'a Parts) -> BoxFuture<'a, Option<Caller>> {
        Box::pin(async move { caller_of(request) })
    }
    fn note<'a>(&'a self, _r: &'a Parts, action: &'a str, summary: &'a str, target: &'a str, _d: Option<Value>) -> BoxFuture<'a, ()> {
        Box::pin(async move { self.notes.lock().unwrap().push((action.to_owned(), summary.to_owned(), target.to_owned())) })
    }
}

struct Store(Mutex<HashMap<String, Value>>);

impl SettingsStore for Store {
    fn read(&self, key: &str) -> Option<Value> {
        self.0.lock().unwrap().get(key).cloned()
    }
    fn save(&self, key: &str, changes: &Value) -> Result<(), relay_core::AppError> {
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

struct Rig {
    module: Arc<relay_module_crew::Crew>,
    pool: SqlitePool,
    accounts: Arc<Accounts>,
    store: Arc<Store>,
}

const ADMIN: &str = "crew.view,crew.manage,crew.use,crew.checkin";
const MEMBER: &str = "crew.use,crew.checkin";

async fn rig() -> Rig {
    let pool = SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.expect("database");
    sqlx::raw_sql(include_str!("../../../relay-auth/schema.sql")).execute(&pool).await.expect("core tables");
    for (id, username, name) in [(1, "ada", "Ada Admin"), (2, "ben", "Ben Member"), (3, "cy", "Cy Other")] {
        sqlx::query("insert into users (id, username, name, role, password_hash, created_at, updated_at) values (?, ?, ?, 'member', '', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')")
            .bind(id)
            .bind(username)
            .bind(name)
            .execute(&pool)
            .await
            .expect("user");
    }
    let store = Arc::new(Store(Mutex::new(HashMap::new())));
    let accounts = Arc::new(Accounts { notes: Mutex::new(Vec::new()) });
    let host = Host::new(Shutdown::new()).with_store(store.clone());
    host.set_authorizer(accounts.clone());
    host.provide("core", relay_core::screens::DB, Arc::new(pool.clone()));
    let module = Arc::new(relay_module_crew::Crew::new());
    module.attach(&host);
    module.start(host, json!({})).await.expect("start");
    Rig { module, pool, accounts, store }
}

impl Rig {
    async fn call(&self, method: Method, uri: &str, who: Option<(&str, &str)>, from: [u8; 4], body: Option<Value>) -> (StatusCode, Value) {
        let mut req = Request::builder().method(method).uri(uri).header("content-type", "application/json").header("user-agent", "Mozilla/5.0 (iPhone)");
        if let Some((id, perms)) = who {
            req = req.header("x-user", id).header("x-perms", perms);
        }
        let mut req = req.body(body.map_or_else(Body::empty, |b| Body::from(b.to_string()))).unwrap();
        req.extensions_mut().insert(Peer(from.into()));
        let res = self.module.routes().oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    async fn as_user(&self, method: Method, uri: &str, id: &str, perms: &str, body: Option<Value>) -> (StatusCode, Value) {
        self.call(method, uri, Some((id, perms)), [10, 0, 0, 9], body).await
    }
}

#[tokio::test]
async fn the_settings_page_reads_and_saves_what_python_saved() {
    let r = rig().await;
    assert_eq!(r.call(Method::GET, "/api/admin/crew", None, [10, 0, 0, 9], None).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(r.as_user(Method::GET, "/api/admin/crew", "2", MEMBER, None).await.0, StatusCode::FORBIDDEN, "a member does not see the setup");
    let (code, body) = r.as_user(Method::GET, "/api/admin/crew", "1", ADMIN, None).await;
    assert_eq!((code, body["name"].clone(), body["join_port"].clone()), (StatusCode::OK, json!("Relay crew"), json!(8095)));

    let (code, body) = r.as_user(Method::POST, "/api/admin/crew", "1", ADMIN, Some(json!({"name": "  ", "show_plan": true}))).await;
    assert_eq!((code, body["detail"].clone()), (StatusCode::BAD_REQUEST, json!("Give the crew page a name.")));
    let (_, body) = r.as_user(Method::POST, "/api/admin/crew", "1", ADMIN, Some(json!({"name": "Sunday", "show_plan": "yes"}))).await;
    assert_eq!(body["detail"], "Choose whether the page shows the plan.");
    let (_, body) = r.as_user(Method::POST, "/api/admin/crew", "1", ADMIN, Some(json!({"name": "Sunday", "show_plan": true, "geofence": {"lat": 95, "lon": 1}}))).await;
    assert_eq!(body["detail"], "That latitude or longitude is not on the map.");
    let (_, body) = r.as_user(Method::POST, "/api/admin/crew", "1", ADMIN, Some(json!({"name": "Sunday", "show_plan": true, "embed_hosts": "all"}))).await;
    assert_eq!(body["detail"], "Give the allowed embed sites as a list.");
    assert_eq!(r.as_user(Method::POST, "/api/admin/crew", "1", ADMIN, Some(json!([1]))).await.0, StatusCode::UNPROCESSABLE_ENTITY);

    let fence = json!({"lat": 40.0, "lon": -75.0, "radius_m": 200});
    let (code, body) = r.as_user(Method::POST, "/api/admin/crew", "1", ADMIN, Some(json!({"name": "Sunday", "show_plan": false, "geofence": fence, "embed_hosts": ["Vimeo.com"]}))).await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!((body["name"].clone(), body["show_plan"].clone(), body["geofence"].clone(), body["embed_hosts"].clone()), (json!("Sunday"), json!(false), fence, json!(["vimeo.com"])));
    assert_eq!(r.store.read("crew").unwrap()["name"], "Sunday", "saved under the key Python uses");
    assert!(r.accounts.notes.lock().unwrap().iter().any(|n| n.0 == "crew.change"), "and entered in the audit log");
    let (_, body) = r.as_user(Method::POST, "/api/admin/crew", "1", ADMIN, Some(json!({"name": "Sunday", "show_plan": true, "geofence": null}))).await;
    assert_eq!((body["geofence"].clone(), body["embed_hosts"].clone()), (Value::Null, json!(["vimeo.com"])), "an omitted list keeps the saved one");
}

#[tokio::test]
async fn people_get_a_crew_role_and_a_wrong_match_can_be_undone() {
    let r = rig().await;
    sqlx::query("insert into person_links (user_id, provider, external_id, name, matched_by, suggested_name, at) values (2, 'pco', '77', 'Benjamin Member', 'name', 'Benjamin Member', '2026-01-01T00:00:00Z')")
        .execute(&r.pool)
        .await
        .unwrap();
    sqlx::query("insert into crew_position_history (user_id, position_ref, name, times, last_seen) values (3, 'position:pco:1/2', 'Camera 2', 4, '2026-02-01')").execute(&r.pool).await.unwrap();

    let (code, body) = r.as_user(Method::GET, "/api/admin/crew/people", "1", ADMIN, None).await;
    assert_eq!(code, StatusCode::OK);
    let people = body["people"].as_array().unwrap();
    assert_eq!(people.iter().map(|p| p["name"].as_str().unwrap()).collect::<Vec<_>>(), ["Ada Admin", "Ben Member", "Cy Other"], "by name");
    let ben = &people[1];
    assert_eq!((ben["linked"].clone(), ben["pc_name"].clone(), ben["suggested_name"].clone()), (json!(true), json!("Benjamin Member"), json!("Benjamin Member")));
    assert_eq!(people[2]["crew_role"], "Camera 2", "a role not set falls back to the usual position");
    assert_eq!(people[2]["crew_role_set"], "");
    assert_eq!(body["planning_center"], false, "no Planning Center here");

    let uri = "/api/admin/crew/people/3/role";
    assert_eq!(r.as_user(Method::PUT, uri, "1", "crew.view", Some(json!({"crew_role": "FOH"}))).await.0, StatusCode::FORBIDDEN);
    let (_, body) = r.as_user(Method::PUT, uri, "1", ADMIN, Some(json!({"crew_role": "  Front of   house "}))).await;
    assert_eq!(body["crew_role"], "Front of house");
    let (code, body) = r.as_user(Method::PUT, uri, "1", ADMIN, Some(json!({"crew_role": "x".repeat(41)}))).await;
    assert_eq!((code, body["detail"].clone()), (StatusCode::BAD_REQUEST, json!("A role is at most 40 characters.")));
    let (_, body) = r.as_user(Method::PUT, uri, "1", ADMIN, Some(json!({"crew_role": 5}))).await;
    assert_eq!(body["detail"], "A role is one line of text.");
    let (code, body) = r.as_user(Method::PUT, "/api/admin/crew/people/99/role", "1", ADMIN, Some(json!({"crew_role": "x"}))).await;
    assert_eq!((code, body["detail"].clone()), (StatusCode::NOT_FOUND, json!("No such person.")));
    let (_, body) = r.as_user(Method::PUT, uri, "1", ADMIN, Some(json!({"crew_role": ""}))).await;
    assert_eq!(body["crew_role"], "Camera 2", "clearing goes back to the usual position");

    let name = "/api/admin/crew/people/2/name";
    assert_eq!(r.as_user(Method::POST, name, "1", ADMIN, Some(json!({"action": "nonsense"}))).await.1["detail"], "Choose accept or dismiss.");
    assert_eq!(r.as_user(Method::POST, name, "1", ADMIN, Some(json!({"action": "dismiss"}))).await.1, json!({"ok": true}));
    let (_, body) = r.as_user(Method::GET, "/api/admin/crew/people", "1", ADMIN, None).await;
    assert_eq!(body["people"][1]["suggested_name"], "", "a refused spelling is not suggested again");
    let refused: String = sqlx::query_scalar("select name from person_link_dismissed where user_id = 2").fetch_one(&r.pool).await.unwrap();
    assert_eq!(refused, "Benjamin Member");

    assert_eq!(r.as_user(Method::DELETE, "/api/admin/crew/people/2/match", "1", ADMIN, None).await.1, json!({"ok": true}));
    let (_, body) = r.as_user(Method::GET, "/api/admin/crew/people", "1", ADMIN, None).await;
    assert_eq!(body["people"][1]["linked"], false);
    assert_eq!(r.as_user(Method::DELETE, "/api/admin/crew/people/2/match", "1", ADMIN, None).await.0, StatusCode::OK, "forgetting nothing is harmless");
}

#[tokio::test]
async fn a_phone_on_the_church_network_checks_in_once_a_plan() {
    let r = rig().await;
    let (code, body) = r.as_user(Method::GET, "/crew/api/checkin", "2", MEMBER, None).await;
    assert_eq!((code, body["arrived"].clone(), body["lan"].clone(), body["geofence"].clone()), (StatusCode::OK, json!(false), json!(true), json!(false)));
    assert_eq!(r.call(Method::POST, "/crew/api/checkin", Some(("2", "crew.use")), [10, 0, 0, 9], Some(json!({}))).await.0, StatusCode::FORBIDDEN, "the permission is crew.checkin");

    let (code, body) = r.as_user(Method::POST, "/crew/api/checkin", "2", MEMBER, Some(json!({}))).await;
    assert_eq!((code, body["arrived"].clone(), body["method"].clone()), (StatusCode::OK, json!(true), json!("network")));
    let first = body["ts"].as_i64().unwrap();
    assert!(first > 1_700_000_000);
    let (_, again) = r.as_user(Method::POST, "/crew/api/checkin", "2", MEMBER, Some(json!({}))).await;
    assert_eq!(again["ts"].as_i64().unwrap(), first, "a second check-in changes nothing");
    let (_, other) = r.as_user(Method::GET, "/crew/api/checkin", "3", MEMBER, None).await;
    assert_eq!(other["arrived"], false, "arrival is the person's own");
    let key: String = sqlx::query_scalar("select plan_id from crew_arrivals").fetch_one(&r.pool).await.unwrap();
    assert!(key.starts_with("day:"), "with no plan followed an arrival is for the day: {key}");

    // From outside the building: only a position inside the fence counts.
    let (code, body) = r.call(Method::POST, "/crew/api/checkin", Some(("3", MEMBER)), [8, 8, 8, 8], Some(json!({"lat": 40.0, "lon": -75.0, "accuracy": 5}))).await;
    assert_eq!((code, body["detail"].clone()), (StatusCode::FORBIDDEN, json!("Relay cannot tell you are at the church.")), "no church position is saved yet");
    r.as_user(Method::POST, "/api/admin/crew", "1", ADMIN, Some(json!({"name": "Crew", "show_plan": true, "geofence": {"lat": 40.0, "lon": -75.0}}))).await;
    let (code, body) = r.call(Method::POST, "/crew/api/checkin", Some(("3", MEMBER)), [8, 8, 8, 8], Some(json!({"lat": 40.0005, "lon": -75.0, "accuracy": 5}))).await;
    assert_eq!((code, body["method"].clone(), body["lan"].clone(), body["geofence"].clone()), (StatusCode::OK, json!("geofence"), json!(false), json!(true)));
    let (code, _) = r.call(Method::POST, "/crew/api/checkin", Some(("1", ADMIN)), [8, 8, 8, 8], Some(json!({"lat": 41.0, "lon": -75.0, "accuracy": 5}))).await;
    assert_eq!(code, StatusCode::FORBIDDEN, "a position a degree away is not the church");
}

#[tokio::test]
async fn devices_are_parts_of_core_devices_and_belong_to_one_person() {
    let r = rig().await;
    let uri = "/crew/api/devices";
    let (code, body) = r.as_user(Method::POST, uri, "2", MEMBER, Some(json!({"kind": "mac", "value": "3C-22-FB-5E-90-40", "label": "  Ben's   phone "}))).await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(body["devices"][0]["value"], "3c:22:fb:5e:90:40");
    assert_eq!((body["devices"][0]["label"].clone(), body["devices"][0]["added_by"].clone()), (json!("Ben's phone"), json!("self")));
    assert_eq!(body["wifi"], false);
    let core: (String, String) = sqlx::query_as("select d.name, d.platform from devices d join crew_devices c on c.device_id = d.id").fetch_one(&r.pool).await.unwrap();
    assert_eq!(core, ("Ben's phone".to_owned(), "ios".to_owned()), "a core device was made for it, named for the phone");

    for (payload, want) in [
        (json!({"kind": "mac", "value": "3c:22:fb:5e:90:40"}), "That device is already yours."),
        (json!({"kind": "mac", "value": "nope"}), "That is not a MAC address. It looks like 3c:22:fb:5e:90:40."),
        (json!({"kind": "hostname", "value": "-"}), "That is not a device name. Use the name the network shows, like justins-iphone."),
        (json!({"kind": "ip", "value": "1.2.3.4"}), "A device is a MAC address or a hostname."),
    ] {
        let (code, body) = r.as_user(Method::POST, uri, "2", MEMBER, Some(payload)).await;
        assert_eq!((code, body["detail"].as_str().unwrap()), (StatusCode::BAD_REQUEST, want));
    }
    let (_, body) = r.as_user(Method::POST, uri, "3", MEMBER, Some(json!({"kind": "mac", "value": "3c:22:fb:5e:90:40"}))).await;
    assert_eq!(body["detail"], "That device belongs to someone else. Ask an admin.");

    for i in 0..4 {
        let (code, _) = r.as_user(Method::POST, uri, "2", MEMBER, Some(json!({"kind": "hostname", "value": format!("phone-{i}")}))).await;
        assert_eq!(code, StatusCode::OK);
    }
    let (code, body) = r.as_user(Method::POST, uri, "2", MEMBER, Some(json!({"kind": "hostname", "value": "one-too-many"}))).await;
    assert_eq!((code, body["detail"].clone()), (StatusCode::BAD_REQUEST, json!("You can add 5 devices. Remove one first.")));

    let (_, mine) = r.as_user(Method::GET, uri, "2", MEMBER, None).await;
    let first = mine["devices"][0]["id"].as_i64().unwrap();
    assert_eq!(r.as_user(Method::DELETE, &format!("{uri}/{first}"), "3", MEMBER, None).await.0, StatusCode::NOT_FOUND, "nobody removes another person's device");
    let (code, body) = r.as_user(Method::DELETE, &format!("{uri}/{first}"), "2", MEMBER, None).await;
    assert_eq!((code, body["devices"].as_array().unwrap().len()), (StatusCode::OK, 4));

    // An admin adds one for someone, and sees everyone's.
    let admin = "/api/admin/crew/devices";
    assert_eq!(r.as_user(Method::POST, admin, "1", ADMIN, Some(json!({"user_id": 99, "kind": "hostname", "value": "ghost"}))).await.1["detail"], "Pick a person.");
    assert_eq!(r.as_user(Method::POST, admin, "1", ADMIN, Some(json!({"user_id": true, "kind": "hostname", "value": "ghost"}))).await.1["detail"], "Pick a person.");
    let (code, body) = r.as_user(Method::POST, admin, "1", ADMIN, Some(json!({"user_id": 3, "kind": "hostname", "value": "cys-pixel", "label": "Cy"}))).await;
    assert_eq!(code, StatusCode::OK);
    let all = body["devices"].as_array().unwrap();
    assert_eq!(all.len(), 5);
    let cy = all.iter().find(|d| d["user_id"] == 3).unwrap();
    assert_eq!((cy["name"].clone(), cy["added_by"].clone()), (json!("Cy Other"), json!("admin")));
    let (code, body) = r.as_user(Method::DELETE, &format!("{admin}/{}", cy["id"]), "1", ADMIN, None).await;
    assert_eq!((code, body["devices"].as_array().unwrap().len()), (StatusCode::OK, 4));
    assert_eq!(r.as_user(Method::DELETE, &format!("{admin}/9999"), "1", ADMIN, None).await.1["detail"], "No such device.");
    let kept: i64 = sqlx::query_scalar("select count(*) from devices where user_id = 3").fetch_one(&r.pool).await.unwrap();
    assert_eq!(kept, 1, "the core device stays when a part goes: other parts may hold it");
}

#[tokio::test]
async fn stopped_it_has_no_database_to_answer_from() {
    let r = rig().await;
    r.module.stop().await;
    let (code, body) = r.as_user(Method::GET, "/api/admin/crew/people", "1", ADMIN, None).await;
    assert_eq!((code, body["detail"].clone()), (StatusCode::SERVICE_UNAVAILABLE, json!("The user database is not available.")), "stopped, it has no database");
    assert!(relay_core::Module::health(&*r.module).detail.contains("/crew"));
}
