#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! Crew's routes on a real database and the real trait: the settings page, people and roles, check-in and devices, with the module on and off.
//! The caller is named by a header (`x-user`, `x-perms`) because the accounts live in the server, not in this crate.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::http::request::Parts;
use axum::http::{Method, Request, StatusCode};
use axum::response::Response;
use http_body_util::BodyExt;
use relay_core::access::{Caller, Peer};
use relay_core::caps::{Described, DirItem, Directory, DirectoryCap, DriveResult, LinkTrack, PlanLink, DIRECTORY, PLAN_LINK};
use relay_core::future::BoxFuture;
use relay_core::testkit::Store;
use relay_core::{Authorizer, Host, Module, SettingsStore, Shutdown};
use serde_json::{json, Value};
use sqlx::sqlite::SqlitePoolOptions;
use sqlx::SqlitePool;
use tower::ServiceExt;

/// What the activity trail asked the audit log: actor, kind, days, before.
type Search = (Option<String>, String, Option<i64>, Option<i64>);

struct Accounts {
    notes: Mutex<Vec<(String, String, String)>>,
    searches: Mutex<Vec<Search>>,
    renames: Mutex<Vec<(i64, String)>>,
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
    fn user_can<'a>(&'a self, user_id: i64, permission: &'a str) -> BoxFuture<'a, bool> {
        // Ada (1) moderates; everyone may chat.
        Box::pin(async move { permission == "crew.chat" || (permission == "crew.moderate" && user_id == 1) })
    }
    fn rename_user<'a>(&'a self, _r: &'a Parts, user_id: i64, name: &'a str) -> BoxFuture<'a, Result<(), &'static str>> {
        Box::pin(async move {
            if user_id == 1 {
                return Err("You cannot change that account's name.");
            }
            self.renames.lock().unwrap().push((user_id, name.to_owned()));
            Ok(())
        })
    }
    fn audit_search<'a>(&'a self, actor: Option<&'a str>, kind: &'a str, days: Option<i64>, before: Option<i64>) -> BoxFuture<'a, Option<Value>> {
        Box::pin(async move {
            self.searches.lock().unwrap().push((actor.map(str::to_owned), kind.to_owned(), days, before));
            Some(json!({"entries": [{"id": 5, "action": "crew.checkin"}], "more": false}))
        })
    }
    fn note<'a>(&'a self, _r: &'a Parts, action: &'a str, summary: &'a str, target: &'a str, _d: Option<Value>) -> BoxFuture<'a, ()> {
        Box::pin(async move { self.notes.lock().unwrap().push((action.to_owned(), summary.to_owned(), target.to_owned())) })
    }
}

/// What the push sender was asked to post: the endpoint and how long the body was.
type Posted = Arc<Mutex<Vec<(String, usize)>>>;

/// The machine's key: seals a value by wrapping it, and opens only what it wrapped.
struct Vault;

impl relay_core::caps::Secrets for Vault {
    fn seal(&self, text: &str, purpose: &str) -> Option<String> {
        Some(format!("enc:test:{purpose}:{text}"))
    }
    fn unseal(&self, value: &str, purpose: &str) -> Option<String> {
        match value.strip_prefix("enc:test:") {
            Some(rest) => rest.strip_prefix(&format!("{purpose}:")).map(str::to_owned),
            None => Some(value.to_owned()),
        }
    }
    fn is_sealed(&self, value: &str) -> bool {
        value.starts_with("enc:")
    }
}

struct Rig {
    sender: relay_module_crew::webpush::Sender,
    posted: Posted,
    status: Arc<std::sync::atomic::AtomicU16>,
    host: Host,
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
    let store = Arc::new(Store::default());
    let accounts = Arc::new(Accounts { notes: Mutex::new(Vec::new()), searches: Mutex::new(Vec::new()), renames: Mutex::new(Vec::new()) });
    let host = Host::new(Shutdown::new()).with_store(std::sync::Arc::clone(&store) as _);
    host.set_authorizer(std::sync::Arc::clone(&accounts) as _);
    host.provide("core", relay_core::screens::DB, Arc::new(pool.clone()));
    host.provide("core", relay_core::caps::SECRETS, Arc::new(relay_core::caps::SecretsCap(Arc::new(Vault))));
    let posted: Posted = Arc::default();
    let status = Arc::new(std::sync::atomic::AtomicU16::new(201));
    let (log, answer) = (Arc::clone(&posted), Arc::clone(&status));
    // allow-mock: the network stack is the seam a test cannot reach; what is checked is what would be sent
    let sender: relay_module_crew::webpush::Sender = Arc::new(move |endpoint, _headers, body| {
        log.lock().unwrap().push((endpoint, body.len()));
        let code = answer.load(std::sync::atomic::Ordering::SeqCst);
        Box::pin(async move { Ok(code) })
    });
    let module = Arc::new(relay_module_crew::Crew::new().with_sender(std::sync::Arc::clone(&sender)));
    module.attach(&host);
    module.start(host.clone(), json!({})).await.expect("start");
    Rig { sender, posted, status, host, module, pool, accounts, store }
}

/// CREW-11: a crew page with nothing to keep things in says so.
#[tokio::test]
async fn a_start_without_a_database_is_not_healthy() {
    let host = Host::new(Shutdown::new()).with_store(Arc::new(Store::default()) as _);
    let module = relay_module_crew::Crew::new();
    module.attach(&host);
    module.start(host.clone(), json!({})).await.expect("start");
    assert_eq!(module.health().state, relay_core::HealthState::Error);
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

/// Audit test 24: a list saved elsewhere while the settings page saves is kept.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_saves_at_once_both_stick() {
    let r = Arc::new(rig().await);
    let page = Arc::clone(&r);
    let body = json!({"name": "Sunday", "show_plan": true, "geofence": null, "embed_hosts": ["vimeo.com"]});
    let saving = async move { page.as_user(Method::POST, "/api/admin/crew", "1", ADMIN, Some(body)).await.0 };
    let code = r.store.meanwhile("crew", |v| v["chat_words"] = json!(["darn"]), saving).await;
    assert_eq!(code, Some(StatusCode::OK));
    let saved = r.store.get("crew");
    assert_eq!((&saved["embed_hosts"], &saved["chat_words"]), (&json!(["vimeo.com"]), &json!(["darn"])), "{saved}");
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
    assert_eq!(r.as_user(Method::POST, "/api/admin/crew/people/3/name", "1", ADMIN, Some(json!({"action": "accept"}))).await.1["detail"], "There is no name to accept.");
    let (code, body) = r.as_user(Method::POST, name, "1", ADMIN, Some(json!({"action": "accept"}))).await;
    assert_eq!((code, body.clone()), (StatusCode::OK, json!({"name": "Benjamin Member"})), "the account is renamed to Planning Center's spelling");
    assert_eq!(r.accounts.renames.lock().unwrap().as_slice(), [(2, "Benjamin Member".to_owned())]);
    let (_, after) = r.as_user(Method::GET, "/api/admin/crew/people", "1", ADMIN, None).await;
    assert_eq!(after["people"][1]["suggested_name"], "", "and it is not suggested again");
    sqlx::query("update person_links set suggested_name = 'Benjamin Member' where user_id = 2").execute(&r.pool).await.unwrap();
    sqlx::query("update person_links set user_id = 1 where user_id = 2").execute(&r.pool).await.unwrap();
    assert_eq!(r.as_user(Method::POST, "/api/admin/crew/people/1/name", "1", ADMIN, Some(json!({"action": "accept"}))).await.0, StatusCode::FORBIDDEN, "an account the actor may not rename is refused");
    sqlx::query("update person_links set user_id = 2 where user_id = 1").execute(&r.pool).await.unwrap();
    assert_eq!(r.as_user(Method::POST, name, "1", ADMIN, Some(json!({"action": "dismiss"}))).await.1, json!({"ok": true}));
    let (_, body) = r.as_user(Method::GET, "/api/admin/crew/people", "1", ADMIN, None).await;
    assert_eq!(body["people"][1]["suggested_name"], "", "a refused spelling is not suggested again");
    let refused: String = sqlx::query_scalar("select name from person_link_dismissed where user_id = 2").fetch_one(&r.pool).await.unwrap();
    assert_eq!(refused, "Benjamin Member");

    assert_eq!(r.as_user(Method::DELETE, "/api/admin/crew/people/2/match", "1", ADMIN, None).await.1, json!({"ok": true}));
    let (_, body) = r.as_user(Method::GET, "/api/admin/crew/people", "1", ADMIN, None).await;
    assert_eq!(body["people"][1]["linked"], false);
    assert_eq!(r.as_user(Method::DELETE, "/api/admin/crew/people/2/match", "1", ADMIN, None).await.0, StatusCode::OK, "forgetting nothing is harmless");

    let found = relay_module_crew::sync::people_of(&[json!({"id": "77", "name": "Benjamin Member"})]);
    sqlx::query("update users set name = 'Benjamin Member' where id = 2").execute(&r.pool).await.unwrap();
    assert!(relay_module_crew::sync::scan(&r.pool, &found).await.unwrap().is_empty(), "the wrong person is not matched again");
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

    // Core's phones list asks each part what it holds on a device.
    let core_id: i64 = sqlx::query_scalar("select id from devices").fetch_one(&r.pool).await.unwrap();
    let parts = r.host.using_all::<relay_core::caps::DevicePart>(relay_core::caps::DEVICE_PART_PREFIX);
    let mut kinds: Vec<_> = parts.iter().map(|(k, p)| (k.clone(), p.label.clone(), p.table.clone())).collect();
    kinds.sort();
    assert_eq!(kinds, vec![("crew_app".into(), "Relay Crew app".into(), "crew_app_phones".into()), ("crew_checkin".into(), "Wi-Fi check-in".into(), "crew_devices".into()), ("crew_push".into(), "Crew notifications".into(), "crew_push_subs".into())]);
    let checkin = parts.iter().find(|(k, _)| k == "crew_checkin").unwrap();
    assert_eq!((checkin.1.describe)(core_id).await, vec!["Wi-Fi check-in by address 3c:22:fb:5e:90:40".to_owned()]);
    let push = parts.iter().find(|(k, _)| k == "crew_push").unwrap();
    assert!((push.1.describe)(core_id).await.is_empty(), "no push page on that device");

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

/// Planning Center's teams as the directory lists them: Band (with Vocals and Drums) and Video.
struct Church;

fn item(reference: &str, name: &str, parent: &str, team: &str) -> DirItem {
    DirItem { reference: reference.into(), name: name.into(), parent: parent.into(), team: team.into(), missing: false }
}

impl Directory for Church {
    fn positions(&self) -> Vec<DirItem> {
        vec![item("position:pco:12/34", "Vocals", "team:pco:12", "Band"), item("position:pco:12/35", "Drums", "team:pco:12", "Band")]
    }
    fn teams(&self) -> Vec<DirItem> {
        vec![item("team:pco:12", "Band", "", ""), item("team:pco:20", "Video", "", "")]
    }
    fn item(&self, reference: &str) -> Option<DirItem> {
        self.teams().into_iter().chain(self.positions()).find(|i| i.reference == reference)
    }
    fn describe(&self, reference: &str, saved: &str) -> Described {
        let got = self.item(reference);
        Described { name: got.map_or_else(|| saved.to_owned(), |g| g.name), missing: false, unmatched: reference.is_empty() && !saved.is_empty() }
    }
    fn knows(&self, reference: &str) -> bool {
        self.item(reference).is_some()
    }
    fn match_name(&self, kind: &str, text: &str) -> Option<String> {
        let all = if kind == "team" { self.teams() } else { self.positions() };
        all.into_iter().find(|i| relay_core::text::same_name(&i.name, text)).map(|i| i.reference)
    }
}

fn today_plan() -> LinkTrack {
    LinkTrack {
        service_type: "7".into(),
        plan: Some(json!({"id": "700", "title": "Sunday", "dates": "Nov 29"})),
        zone: "America/New_York".into(),
        team: vec![
            json!({"person": "77", "name": "Ben Member", "team": "Band", "team_id": "12", "position": "Drums", "position_id": "35", "status": "confirmed", "times": null}),
            json!({"person": "88", "name": "Cy Other", "team": "Video", "team_id": "20", "position": "Camera", "position_id": "40", "status": "declined", "times": null}),
        ],
        ..LinkTrack::default()
    }
}

fn plan_on(r: &Rig) {
    r.host_provide(Arc::new(PlanLink {
        connected: Box::new(|| true),
        tracks: Box::new(|| vec![today_plan()]),
        drive: Box::new(|_, _, _, _| Box::pin(async { DriveResult::default() })),
    }));
}

impl Rig {
    fn host_provide(&self, link: Arc<PlanLink>) {
        self.host.provide("planning_center", PLAN_LINK, link);
        self.host.provide("core", DIRECTORY, Arc::new(DirectoryCap(Arc::new(Church))));
    }
}

const EDITOR: &str = "crew.use,crew.checklist,crew.checklist_edit,crew.page";
const CHECK: &str = "crew.use,crew.checklist";

/// #1134: another module's check is one checklist for the position, replaced each time, with what passed ticked for the people in it.
#[tokio::test]
async fn another_modules_check_is_written_for_the_position_and_ticks_what_passed() {
    use relay_core::caps::{CrewPosition, PositionCheck, CREW_POSITION};
    let r = rig().await;
    plan_on(&r);
    sqlx::query("insert into person_links (user_id, provider, external_id, name, matched_by, at) values (2, 'pco', '77', 'Ben Member', 'name', '2026-01-01T00:00:00Z'), (3, 'pco', '88', 'Cy Other', 'name', '2026-01-01T00:00:00Z')")
        .execute(&r.pool)
        .await
        .unwrap();
    let cap = r.host.using::<CrewPosition>(CREW_POSITION).expect("offered while on");
    assert_eq!((cap.members)("team:pco:12".into(), String::new()).await, [2]);
    assert!((cap.members)("team:pco:20".into(), String::new()).await.is_empty(), "Cy declined");

    let check = |pastor: bool| PositionCheck {
        source: "rf_monitor".into(),
        title: "RF check".into(),
        position_ref: "team:pco:12".into(),
        position: String::new(),
        items: vec![(format!("Pastor: {}", if pastor { "pass" } else { "FAIL, no carrier" }), pastor), ("Choir: pass".into(), true)],
    };
    assert!((cap.check)(check(true)).await);
    let (_, mine) = r.as_user(Method::GET, "/crew/api/checklists", "2", CHECK, None).await;
    assert_eq!(mine["lists"][0]["position"], "Band", "{mine}");
    assert!(mine["lists"][0]["items"].as_array().unwrap().iter().all(|i| i["done_ts"].is_number()), "{mine}");

    assert!((cap.check)(check(false)).await);
    let (_, mine) = r.as_user(Method::GET, "/crew/api/checklists", "2", CHECK, None).await;
    assert_eq!(mine["lists"].as_array().unwrap().len(), 1, "replaced, not added: {mine}");
    let items = mine["lists"][0]["items"].as_array().unwrap();
    assert_eq!(items[0]["text"], "Pastor: FAIL, no carrier");
    assert!(items[0]["done_ts"].is_null() && items[1]["done_ts"].is_number(), "{mine}");

    assert!(!(cap.check)(PositionCheck { position_ref: String::new(), ..check(true) }).await, "no position, nothing written");
}

#[tokio::test]
async fn a_person_ticks_the_checklists_of_the_team_they_serve_on_today() {
    let r = rig().await;
    plan_on(&r);
    sqlx::query("insert into person_links (user_id, provider, external_id, name, matched_by, at) values (2, 'pco', '77', 'Ben Member', 'name', '2026-01-01T00:00:00Z'), (3, 'pco', '88', 'Cy Other', 'name', '2026-01-01T00:00:00Z')")
        .execute(&r.pool)
        .await
        .unwrap();
    let t = "/crew/api/checklists/templates";

    // An operator writes a list for everyone, one for the Band team and one for Video.
    let (code, body) = r.as_user(Method::POST, t, "1", EDITOR, Some(json!({"title": "Arrive", "items": ["Unlock", "  Lights on ", ""], "position": ""}))).await;
    assert_eq!(code, StatusCode::OK, "{body}");
    assert_eq!(body["templates"][0]["items"].as_array().unwrap().len(), 2, "a blank item is dropped");
    assert_eq!(body["picks"].as_array().unwrap().len(), 4, "two teams and two positions to pick from");
    let (_, body) = r.as_user(Method::POST, t, "1", EDITOR, Some(json!({"title": "Band", "items": ["Tune"], "position_ref": "team:pco:12"}))).await;
    let band = body["templates"].as_array().unwrap().iter().find(|x| x["title"] == "Band").unwrap().clone();
    assert_eq!((band["position"].clone(), band["position_ref"].clone()), (json!("Band"), json!("team:pco:12")), "the name becomes the directory's");
    r.as_user(Method::POST, t, "1", EDITOR, Some(json!({"title": "Video", "items": ["Focus"], "position": "video"}))).await;
    let kept: String = sqlx::query_scalar("select position_ref from crew_checklists where title = 'Video'").fetch_one(&r.pool).await.unwrap();
    assert_eq!(kept, "team:pco:20", "a typed name that matches a team is kept as its ref");

    for (payload, want) in [
        (json!({"title": "x", "items": []}), "A checklist needs at least one item."),
        (json!({"title": "", "items": ["a"]}), "Give the title."),
        (json!({"title": "x", "items": "a"}), "Give the checklist's items as a list."),
        (json!({"title": "x", "items": ["a"], "position_ref": "team:pco:99"}), "Choose the position from the list."),
        (json!({"title": "x", "items": [5]}), "An item is text."),
    ] {
        let (code, body) = r.as_user(Method::POST, t, "1", EDITOR, Some(payload)).await;
        assert_eq!((code, body["detail"].as_str().unwrap()), (StatusCode::BAD_REQUEST, want));
    }

    // Ben is on the Band today: he sees the all-crew list and Band's, not Video's.
    let (code, mine) = r.as_user(Method::GET, "/crew/api/checklists", "2", CHECK, None).await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(mine["plan"], "700");
    let titles: Vec<&str> = mine["lists"].as_array().unwrap().iter().map(|l| l["title"].as_str().unwrap()).collect();
    assert_eq!(titles, ["Arrive", "Band"]);
    assert_eq!((mine["editor"].clone(), mine["all"].clone()), (json!(false), json!(false)));
    // Cy declined, so serves nothing today: only the all-crew list.
    let (_, cy) = r.as_user(Method::GET, "/crew/api/checklists", "3", CHECK, None).await;
    assert_eq!(cy["lists"].as_array().unwrap().len(), 1);

    let item = mine["lists"][1]["items"][0]["id"].as_i64().unwrap();
    let uri = format!("/crew/api/checklists/item/{item}");
    let (code, body) = r.as_user(Method::PUT, &uri, "2", CHECK, Some(json!({"done": true}))).await;
    assert_eq!(code, StatusCode::OK);
    assert!(body["lists"][1]["items"][0]["done_ts"].as_i64().unwrap() > 1_700_000_000, "ticked now");
    assert_eq!(r.as_user(Method::PUT, &uri, "3", CHECK, Some(json!({"done": true}))).await.0, StatusCode::NOT_FOUND, "an item on nobody else's list");
    assert_eq!(r.as_user(Method::PUT, &uri, "2", CHECK, Some(json!({"done": "yes"}))).await.1["detail"], "Say whether the item is done.");

    // The operator's board shows Ben's progress; a lead edits only their own position.
    let (_, board) = r.as_user(Method::GET, "/api/admin/crew/checklists", "1", EDITOR, None).await;
    assert_eq!((board["today"].clone(), board["done"].clone(), board["total"].clone()), (json!(true), json!(1), json!(3)), "Ben has ticked 1 of his 3; Cy declined, so is not on the board");
    assert_eq!(board["people"][0]["name"], "Ben Member");
    assert_eq!(board["people"][0]["lists"][1]["open"], json!([]));

    assert_eq!(r.as_user(Method::GET, t, "2", CHECK, None).await.1["detail"], "You cannot edit checklists.");
    let leads = "/api/admin/crew/checklist-leads";
    let (_, body) = r.as_user(Method::POST, leads, "1", EDITOR, Some(json!({"user_id": 2, "position_ref": "team:pco:12"}))).await;
    assert_eq!(body["leads"][0]["position"], "Band");
    assert_eq!(r.as_user(Method::POST, leads, "1", EDITOR, Some(json!({"user_id": 99, "position_ref": "team:pco:12"}))).await.0, StatusCode::NOT_FOUND);
    let (_, body) = r.as_user(Method::GET, t, "2", CHECK, None).await;
    assert_eq!(body["templates"].as_array().unwrap().len(), 1, "a lead sees only their team's template");
    assert_eq!(body["leads"], json!(["Band"]));
    let band_id = band["id"].as_i64().unwrap();
    let (code, body) = r.as_user(Method::PUT, &format!("{t}/{band_id}"), "2", CHECK, Some(json!({"title": "Band", "items": ["Tune", "Soundcheck"], "position_ref": "team:pco:12"}))).await;
    assert_eq!(code, StatusCode::OK, "{body}");
    let (code, body) = r.as_user(Method::PUT, &format!("{t}/{band_id}"), "2", CHECK, Some(json!({"title": "Band", "items": ["Tune"], "position_ref": "team:pco:20"}))).await;
    assert_eq!((code, body["detail"].as_str().unwrap()), (StatusCode::FORBIDDEN, "You can edit checklists only for the positions you lead."), "not onto another team");
    let (code, _) = r.as_user(Method::POST, t, "2", CHECK, Some(json!({"title": "All", "items": ["x"]}))).await;
    assert_eq!(code, StatusCode::FORBIDDEN, "nor one for everyone");
    let still: i64 = sqlx::query_scalar("select count(*) from crew_checklist_done").fetch_one(&r.pool).await.unwrap();
    assert_eq!(still, 1, "editing a list keeps a tick on an item whose text did not change");
    assert_eq!(r.as_user(Method::DELETE, &format!("{t}/9999"), "1", EDITOR, None).await.0, StatusCode::NOT_FOUND);
    assert_eq!(r.as_user(Method::DELETE, &format!("{leads}/2?position_ref=team%3Apco%3A12"), "1", EDITOR, None).await.1["leads"], json!([]));
}

#[tokio::test]
async fn a_new_plan_starts_with_every_checklist_tick_cleared() {
    let r = rig().await;
    let followed = Arc::new(Mutex::new("700"));
    let now_followed = Arc::clone(&followed);
    r.host_provide(Arc::new(PlanLink {
        connected: Box::new(|| true),
        tracks: Box::new(move || {
            let mut track = today_plan();
            track.plan = Some(json!({"id": *now_followed.lock().unwrap(), "title": "Sunday"}));
            vec![track]
        }),
        drive: Box::new(|_, _, _, _| Box::pin(async { DriveResult::default() })),
    }));
    sqlx::query("insert into person_links (user_id, provider, external_id, name, matched_by, at) values (2, 'pco', '77', 'Ben Member', 'name', '2026-01-01T00:00:00Z')").execute(&r.pool).await.unwrap();
    let (code, _) = r.as_user(Method::POST, "/crew/api/checklists/templates", "1", EDITOR, Some(json!({"title": "Arrive", "items": ["Unlock"], "position": ""}))).await;
    assert_eq!(code, StatusCode::OK);
    let (_, mine) = r.as_user(Method::GET, "/crew/api/checklists", "2", CHECK, None).await;
    let uri = format!("/crew/api/checklists/item/{}", mine["lists"][0]["items"][0]["id"].as_i64().unwrap());
    assert_eq!(r.as_user(Method::PUT, &uri, "2", CHECK, Some(json!({"done": true}))).await.0, StatusCode::OK);

    *followed.lock().unwrap() = "800";
    let (_, mine) = r.as_user(Method::GET, "/crew/api/checklists", "2", CHECK, None).await;
    assert_eq!((mine["plan"].clone(), mine["lists"][0]["items"][0]["done_ts"].clone()), (json!("800"), Value::Null), "the new plan's item is open again");
    let (_, board) = r.as_user(Method::GET, "/api/admin/crew/checklists", "1", EDITOR, None).await;
    assert_eq!((board["plan"].clone(), board["done"].clone(), board["total"].clone()), (json!("800"), json!(0), json!(1)), "and the board counts nothing done");
    let (_, past) = r.as_user(Method::GET, "/api/admin/crew/checklists?plan=700", "1", EDITOR, None).await;
    assert_eq!((past["today"].clone(), past["done"].clone()), (json!(false), json!(1)), "last plan's tick is still there to look back at");
}

#[tokio::test]
async fn the_page_a_browser_installs_is_public_and_carries_only_its_name_and_icons() {
    let r = rig().await;
    r.as_user(Method::POST, "/api/admin/crew", "1", ADMIN, Some(json!({"name": "Sunday Crew", "show_plan": true}))).await;
    for (uri, kind) in [("/crew/_/manifest.webmanifest", "application/manifest+json"), ("/crew/_/sw.js", "text/javascript"), ("/crew/_/offline", "text/html; charset=utf-8"), ("/crew-join/mark.svg", "image/svg+xml")] {
        let mut req = Request::builder().uri(uri).body(Body::empty()).unwrap();
        req.extensions_mut().insert(Peer([10, 0, 0, 9].into()));
        let res = r.module.routes().oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK, "{uri} needs no sign-in");
        assert_eq!(res.headers()["content-type"], kind, "{uri}");
        if uri.ends_with("sw.js") {
            assert_eq!(res.headers()["service-worker-allowed"], "/crew");
        }
        if uri.ends_with("webmanifest") {
            let body: Value = serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap();
            assert_eq!((body["name"].clone(), body["scope"].clone(), body["icons"].as_array().unwrap().len()), (json!("Sunday Crew"), json!("/crew"), 3));
        }
    }
}

const PAGER: &str = "crew.use,crew.view,crew.manage,crew.page";

/// Ben (77) is on the Band today; the plan has one service at 10:00 New York time on Sunday 2026-11-29 (15:00 UTC).
fn service_at(start: f64) -> LinkTrack {
    let mut t = today_plan();
    t.plan = Some(json!({"id": "700", "title": "Sunday", "dates": "Nov 29", "times": [{"id": "t1", "type": "service", "starts_at": start}, {"id": "r1", "type": "rehearsal", "starts_at": start - 3600.0}]}));
    t
}

#[tokio::test]
async fn the_arrival_board_lists_todays_plan_and_can_be_cleared() {
    let r = rig().await;
    plan_on(&r);
    sqlx::query("insert into person_links (user_id, provider, external_id, name, matched_by, at) values (2, 'pco', '77', 'Ben Member', 'name', '2026-01-01T00:00:00Z')").execute(&r.pool).await.unwrap();
    assert_eq!(r.as_user(Method::GET, "/api/admin/crew/arrivals", "2", MEMBER, None).await.0, StatusCode::FORBIDDEN, "it takes crew.page");
    assert_eq!(r.as_user(Method::DELETE, "/api/admin/crew/arrivals", "2", MEMBER, None).await.0, StatusCode::FORBIDDEN, "and so does clearing it");

    let (code, board) = r.as_user(Method::GET, "/api/admin/crew/arrivals", "1", "crew.page", None).await;
    assert_eq!((code, board["plan"].clone(), board["arrived"].clone(), board["total"].clone()), (StatusCode::OK, json!("700"), json!(0), json!(1)), "{board}");
    let ben = &board["people"][0];
    assert_eq!((ben["user_id"].clone(), ben["teams"].clone(), ben["state"].clone()), (json!(2), json!(["Band"]), json!("waiting")), "{board}");
    assert_eq!(board["people"].as_array().unwrap().len(), 1, "someone who declined is not on the board");

    sqlx::query("insert into crew_arrivals (plan_id, user_id, arrived_at, method) values ('700', 2, strftime('%Y-%m-%dT%H:%M:%SZ', 'now'), 'wifi'), ('A|B', 2, strftime('%Y-%m-%dT%H:%M:%SZ', 'now'), 'wifi'), ('old', 2, '2020-01-01T00:00:00Z', 'wifi')")
        .execute(&r.pool)
        .await
        .unwrap();
    let board = r.as_user(Method::GET, "/api/admin/crew/arrivals", "1", "crew.page", None).await.1;
    assert_eq!((board["arrived"].clone(), board["people"][0]["state"].clone(), board["people"][0]["method"].clone()), (json!(1), json!("arrived"), json!("wifi")), "{board}");
    let kept: Vec<String> = sqlx::query_scalar("select plan_id from crew_arrivals order by plan_id").fetch_all(&r.pool).await.unwrap();
    assert_eq!(kept, ["700", "A|B"], "a board under another key (plans still loading) keeps arrivals; only old ones go");

    let (code, board) = r.as_user(Method::DELETE, "/api/admin/crew/arrivals", "1", "crew.page", None).await;
    assert_eq!((code, board["arrived"].clone()), (StatusCode::OK, json!(0)), "{board}");
    assert!(r.accounts.notes.lock().unwrap().iter().any(|n| format!("{n:?}").contains("crew.arrivals_clear")), "clearing is in the audit log");
}

#[tokio::test]
async fn a_call_time_notifies_the_team_once_a_minute_before_never_late() {
    let r = rig().await;
    let start = 1_795_964_400.0; // 10:00 on Sunday 2026-11-29 in New York
    r.host.provide("planning_center", PLAN_LINK, Arc::new(PlanLink { connected: Box::new(|| true), tracks: Box::new(move || vec![service_at(start)]), drive: Box::new(|_, _, _, _| Box::pin(async { DriveResult::default() })) }));
    r.host.provide("core", DIRECTORY, Arc::new(DirectoryCap(Arc::new(Church))));
    sqlx::query("insert into person_links (user_id, provider, external_id, name, matched_by, at) values (2, 'pco', '77', 'Ben Member', 'name', '2026-01-01T00:00:00Z')").execute(&r.pool).await.unwrap();
    let uri = "/api/admin/crew/calltimes";

    for (payload, want) in [
        (json!({"kind": "before", "minutes": 30, "message": "Be there", "team": ""}), "Choose the team to page."),
        (json!({"kind": "before", "minutes": 30, "message": "Be there", "team_ref": "team:pco:99"}), "Choose the team to page from the list."),
        (json!({"kind": "before", "minutes": 30, "message": "", "team_ref": "team:pco:12"}), "Write what the notification says."),
        (json!({"kind": "before", "minutes": 2000, "message": "x", "team_ref": "team:pco:12"}), "Minutes before the service is a whole number from 0 to 1440."),
        (json!({"kind": "before", "minutes": 5, "message": "x", "team_ref": "team:pco:12", "schedule_ref": "schedule:relay:gone"}), "Choose one of the named schedules."),
        (json!({"kind": "fixed", "weekday": 7, "clock": "08:00", "message": "x", "team_ref": "team:pco:12"}), "Choose a day of the week."),
        (json!({"kind": "fixed", "weekday": 0, "clock": "8am", "message": "x", "team_ref": "team:pco:12"}), "Give the time as HH:MM, for example 08:00."),
        (json!({"kind": "weekly", "message": "x", "team_ref": "team:pco:12"}), "Choose before the service, or a day and time."),
    ] {
        let (code, body) = r.as_user(Method::POST, uri, "1", PAGER, Some(payload)).await;
        assert_eq!((code, body["detail"].as_str().unwrap()), (StatusCode::BAD_REQUEST, want));
    }
    assert_eq!(r.as_user(Method::POST, uri, "1", "crew.view", Some(json!({}))).await.0, StatusCode::FORBIDDEN, "viewing is not managing");

    let (code, body) = r.as_user(Method::POST, uri, "1", PAGER, Some(json!({"kind": "before", "minutes": 30, "message": "  Band   call ", "team": "band"}))).await;
    assert_eq!(code, StatusCode::OK, "{body}");
    assert_eq!((body["rules"][0]["team"].clone(), body["rules"][0]["team_ref"].clone(), body["rules"][0]["message"].clone()), (json!("Band"), json!("team:pco:12"), json!("Band call")));
    assert_eq!(body["teams"].as_array().unwrap().len(), 2);
    let (_, body) = r.as_user(Method::POST, uri, "1", PAGER, Some(json!({"kind": "before", "minutes": 29, "message": "Late one", "team_ref": "team:pco:12"}))).await;
    let late_rule = body["rules"].as_array().unwrap().iter().find(|x| x["minutes"] == 29).unwrap()["id"].as_i64().unwrap();

    let pool = r.pool.clone();
    let host = r.host.clone();
    let due = start - 30.0 * 60.0;
    assert_eq!(relay_module_crew::pager::once(&host, &pool, due - 1.0).await, 0, "a second early fires nothing");
    assert_eq!(relay_module_crew::pager::once(&host, &pool, due + 5.0).await, 1, "the minute it is due, Ben is told");
    assert_eq!(relay_module_crew::pager::once(&host, &pool, due + 6.0).await, 0, "once per occasion");
    // The 29-minute rule's minute is over before anything looks: never late.
    assert_eq!(relay_module_crew::pager::once(&host, &pool, start - 29.0 * 60.0 + 61.0).await, 0);
    let late: i64 = sqlx::query_scalar("select count(*) from crew_calltime_runs where rule_id = ?").bind(late_rule).fetch_one(&pool).await.unwrap();
    assert_eq!(late, 0, "a late rule claims nothing");

    let (_, body) = r.as_user(Method::GET, "/api/admin/crew/notifications", "1", PAGER, None).await;
    let note = &body["notifications"][0];
    assert_eq!((note["message"].clone(), note["people"][0]["name"].clone(), note["people"][0]["state"].clone()), (json!("Band call"), json!("Ben Member"), json!("no_phone")));
    let (_, calls) = r.as_user(Method::GET, uri, "1", PAGER, None).await;
    assert_eq!(calls["rules"][0]["last_people"], 1, "the page shows who it reached");

    let token: String = sqlx::query_scalar("select token from crew_notification_recipients").fetch_one(&pool).await.unwrap();
    assert!(token.len() >= 20 && token.len() <= 60);
    let seen = relay_module_crew::notifications::by_token(&pool, &token).await.unwrap().unwrap();
    assert!(seen["confirmed_at"].is_null());
    relay_module_crew::notifications::confirm(&pool, &token).await.unwrap();
    assert!(relay_module_crew::notifications::by_token(&pool, "short").await.unwrap().is_none());
    let (_, body) = r.as_user(Method::GET, "/api/admin/crew/notifications", "1", PAGER, None).await;
    assert_eq!(body["notifications"][0]["people"][0]["state"], "confirmed");

    let (code, body) = r.as_user(Method::DELETE, &format!("{uri}/{late_rule}"), "1", PAGER, None).await;
    assert_eq!((code, body["rules"].as_array().unwrap().len()), (StatusCode::OK, 1));
    assert_eq!(r.as_user(Method::DELETE, &format!("{uri}/{late_rule}"), "1", PAGER, None).await.1["detail"], "No such call time.");
}

#[tokio::test]
async fn a_notification_goes_to_chosen_people_and_whole_teams() {
    let r = rig().await;
    r.host.provide("planning_center", PLAN_LINK, Arc::new(PlanLink { connected: Box::new(|| true), tracks: Box::new(|| vec![today_plan()]), drive: Box::new(|_, _, _, _| Box::pin(async { DriveResult::default() })) }));
    sqlx::query("insert into person_links (user_id, provider, external_id, name, matched_by, at) values (2, 'pco', '77', 'Ben Member', 'name', '2026-01-01T00:00:00Z')").execute(&r.pool).await.unwrap();
    let uri = "/api/admin/crew/notifications";
    let (_, body) = r.as_user(Method::GET, uri, "1", PAGER, None).await;
    assert_eq!(body["targets"]["teams"], json!([{"name": "Band", "people": 1, "reachable": 1}]), "Cy declined, so Video is not serving");
    assert_eq!(body["targets"]["people"].as_array().unwrap().len(), 3);

    for (payload, want) in [
        (json!({"message": "Hi", "users": []}), "Choose who to notify."),
        (json!({"message": "", "users": [2]}), "Write what the notification says."),
        (json!({"message": "x".repeat(141), "users": [2]}), "A notification is at most 140 characters."),
        (json!({"message": 5, "users": [2]}), "Write the notification as text."),
    ] {
        let (code, body) = r.as_user(Method::POST, uri, "1", PAGER, Some(payload)).await;
        assert_eq!((code, body["detail"].as_str().unwrap()), (StatusCode::BAD_REQUEST, want));
    }
    sqlx::query("update users set disabled = 1 where id = 3").execute(&r.pool).await.unwrap();
    let (code, body) = r.as_user(Method::POST, uri, "1", PAGER, Some(json!({"message": "Load in", "users": [3, 3, true, 99], "teams": [{"ref": "team:pco:12", "name": "Band"}]}))).await;
    assert_eq!((code, body["people"].clone(), body["unmatched"].clone()), (StatusCode::OK, json!(1), json!([])), "a disabled, a repeated, a made-up id and a bool are left out; the team adds Ben");
    let (_, body) = r.as_user(Method::POST, uri, "1", PAGER, Some(json!({"message": "Soundcheck", "teams": ["Band", "Video"]}))).await;
    assert_eq!(body["people"], 1, "a typed team name matches by name");
    assert_eq!(body["unknown_teams"], json!(["Video"]), "a team nobody serving has is said");
    let sent: Vec<(String, Option<i64>)> = sqlx::query_as("select message, sent_by from crew_notifications order by id").fetch_all(&r.pool).await.unwrap();
    assert_eq!(sent, [("Load in".to_owned(), Some(1)), ("Soundcheck".to_owned(), Some(1))]);

    // Names and numbers as text (the command list, #324); what Relay cannot find is refused, never dropped.
    let (code, body) = r.as_user(Method::POST, uri, "1", PAGER, Some(json!({"message": "Hi", "users": ["ben member", "1"]}))).await;
    assert_eq!((code, body["people"].clone()), (StatusCode::OK, json!(2)), "{body}");
    let (code, body) = r.as_user(Method::POST, uri, "1", PAGER, Some(json!({"message": "Hi", "users": [2, "Zed"]}))).await;
    assert_eq!((code, body["detail"].as_str().unwrap()), (StatusCode::BAD_REQUEST, "Nothing was sent. No single account is called: Zed."));
    let (code, body) = r.as_user(Method::POST, uri, "1", PAGER, Some(json!({"message": "Hi", "teams": ["Drama"]}))).await;
    assert_eq!((code, body["detail"].as_str().unwrap()), (StatusCode::BAD_REQUEST, "Nothing was sent. Nobody is serving in: Drama."));

    // An app phone is a phone, with no push subscription.
    r.as_user(Method::POST, "/crew/api/app", "2", MEMBER, None).await;
    sqlx::query("insert into devices (id, user_id, name, platform, user_agent, last_seen, created_at) values (90, 2, 'Phone', 'ios', 'RelayCrew', strftime('%Y-%m-%dT%H:%M:%SZ', 'now'), '2026-01-01T00:00:00Z')").execute(&r.pool).await.unwrap();
    sqlx::query("insert into crew_app_phones (user_id, device_id) values (2, 90)").execute(&r.pool).await.unwrap();
    let (_, body) = r.as_user(Method::GET, uri, "1", PAGER, None).await;
    let ben = body["targets"]["people"].as_array().unwrap().iter().find(|p| p["id"] == 2).unwrap().clone();
    assert_eq!((ben["phone"].clone(), ben["app"].clone()), (json!(true), json!(true)));
    assert_eq!(body["notifications"][0]["people"].as_array().unwrap().iter().find(|p| p["id"] == 2).unwrap()["state"], "waiting");
}

#[tokio::test]
async fn joining_old_rows_a_long_text_and_a_replaced_key() {
    let r = rig().await;
    use relay_core::caps::{CrewNotify, CREW_NOTIFY};
    let notify = r.host.using::<CrewNotify>(CREW_NOTIFY).expect("offered while on");
    assert!((notify.0)("Mic 1 failed, ".repeat(25), vec![2]).await.is_some(), "a long text from another module is shortened, not thrown away");
    let kept: String = sqlx::query_scalar("select message from crew_notifications").fetch_one(&r.pool).await.unwrap();
    assert_eq!((kept.chars().count(), kept.ends_with('…')), (140, true));

    // A new key: the old one's subscriptions are no use to anyone.
    sqlx::query("insert into crew_push_subs (user_id, endpoint, p256dh, auth, created_at) values (2, 'https://fcm.googleapis.com/fcm/send/x', 'p', 'a', '2026-01-01T00:00:00Z')").execute(&r.pool).await.unwrap();
    sqlx::query("insert or replace into crew_vapid (id, private_pem, public_key) values (1, 'sealed on another computer', 'k')").execute(&r.pool).await.unwrap();
    relay_module_crew::notifications::vapid_key(&r.pool, Some(&Vault)).await.unwrap();
    let left: i64 = sqlx::query_scalar("select count(*) from crew_push_subs").fetch_one(&r.pool).await.unwrap();
    assert_eq!(left, 0);
}

#[tokio::test]
async fn more_than_a_notification_holds_is_split_and_every_one_is_told() {
    let r = rig().await;
    let mut t = today_plan();
    let member = t.team.first().cloned().unwrap();
    t.team = (0..101)
        .map(|n| {
            let mut m = member.clone();
            m["person"] = json!(format!("p{n}"));
            m
        })
        .collect();
    for n in 0..101 {
        sqlx::query("insert into users (id, username, name, role, password_hash, created_at, updated_at) values (?, ?, ?, 'member', '', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')").bind(100 + n).bind(format!("u{n}")).bind(format!("U {n}")).execute(&r.pool).await.unwrap();
        sqlx::query("insert into person_links (user_id, provider, external_id, name, matched_by, at) values (?, 'pco', ?, 'x', 'name', '2026-01-01T00:00:00Z')").bind(100 + n).bind(format!("p{n}")).execute(&r.pool).await.unwrap();
    }
    let start = 1_795_964_400.0;
    t.plan = service_at(start).plan;
    t.times.clear();
    r.host.provide("planning_center", PLAN_LINK, Arc::new(PlanLink { connected: Box::new(|| true), tracks: Box::new(move || vec![t.clone()]), drive: Box::new(|_, _, _, _| Box::pin(async { DriveResult::default() })) }));
    r.host.provide("core", DIRECTORY, Arc::new(DirectoryCap(Arc::new(Church))));
    let (code, body) = r.as_user(Method::POST, "/api/admin/crew/calltimes", "1", PAGER, Some(json!({"kind": "before", "minutes": 30, "message": "Call", "team_ref": "team:pco:12"}))).await;
    assert_eq!(code, StatusCode::OK, "{body}");
    assert_eq!(relay_module_crew::pager::once(&r.host, &r.pool, start - 1800.0 + 1.0).await, 101);
    let told: i64 = sqlx::query_scalar("select count(*) from crew_notification_recipients").fetch_one(&r.pool).await.unwrap();
    assert_eq!(told, 101);
}

#[test]
fn a_fixed_call_time_is_that_clock_time_on_that_weekday_in_the_plans_zone() {
    use relay_module_crew::calltimes::{occasions, Occasion};
    let tracks = vec![today_plan()];
    let rule = |day: i64, clock: &str| json!({"kind": "fixed", "team": "Band", "team_ref": "team:pco:12", "weekday": day, "clock": clock, "minutes": null, "schedule_ref": ""});
    let sunday_noon_utc = 1_795_958_400.0; // 2026-11-29 13:20 UTC, 08:20 in New York
    let got = occasions(&rule(0, "07:30"), &tracks, sunday_noon_utc, "America/New_York");
    assert_eq!(got, vec![Occasion { key: "2026-11-29".into(), at: 1_795_955_400.0, time_id: None }], "07:30 in New York is 12:30 UTC; days count from Sunday = 0");
    assert!(occasions(&rule(1, "07:30"), &tracks, sunday_noon_utc, "America/New_York").is_empty(), "not Monday");
    let video = json!({"kind": "fixed", "team": "Video", "team_ref": "team:pco:20", "weekday": 0, "clock": "07:30", "minutes": null, "schedule_ref": ""});
    assert!(occasions(&video, &tracks, sunday_noon_utc, "America/New_York").is_empty(), "nobody on that team is serving today");
    let named = json!({"kind": "before", "team": "Band", "team_ref": "team:pco:12", "minutes": 30, "weekday": null, "schedule_ref": "schedule:relay:abc"});
    assert!(occasions(&named, &tracks, sunday_noon_utc, "America/New_York").is_empty(), "a schedule that is gone has no call times");

    // A rule aimed at a named schedule pages before each window of it that starts today, in Relay's zone.
    let schedules = json!([{"id": "abc", "name": "Sunday", "enabled": true, "windows": [{"repeat": "weekly", "days": [0], "start_time": "09:00", "stop_time": "11:00"}]}]);
    let before = |schedules: &Value, now: f64| relay_module_crew::calltimes::occasions_on(&named, &tracks, now, "America/New_York", schedules, "America/New_York", None);
    let got = before(&schedules, sunday_noon_utc);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].at, 1_795_959_000.0, "09:00 in New York is 14:00 UTC; 30 minutes before is 13:30");
    assert!(got[0].key.starts_with("schedule:relay:abc:"), "claimed under the schedule and its start");
    assert!(before(&schedules, sunday_noon_utc + 86_400.0).is_empty(), "Monday has no window");
    let off = json!([{"id": "abc", "name": "Sunday", "enabled": false, "windows": [{"repeat": "weekly", "days": [0], "start_time": "09:00", "stop_time": "11:00"}]}]);
    assert!(before(&off, sunday_noon_utc).is_empty(), "a schedule that is off goes quiet rather than fire at the wrong time");
    let once = json!([{"id": "abc", "name": "Special", "enabled": true, "windows": [{"repeat": "once", "start_date": "2026-11-29", "start_time": "19:00", "stop_time": "20:00"}]}]);
    assert_eq!(before(&once, sunday_noon_utc)[0].at, 1_795_959_000.0 + 10.0 * 3600.0, "a one-off date, 19:00 in New York");

    // A schedule that adds the plan's service times is open `plan_before` minutes ahead of each one that starts today.
    let by_plan = json!([{"id": "abc", "name": "Services", "enabled": true, "windows": [], "plan_times": true, "plan_before": 30, "plan_after": 120}]);
    let service = 1_795_963_800_i64; // 09:30 in New York
    let times = move |from: i64, to: i64| [service, service + 86_400].into_iter().filter(|t| (from..to).contains(t)).collect::<Vec<i64>>();
    let planned = relay_module_crew::calltimes::occasions_on(&named, &tracks, sunday_noon_utc, "America/New_York", &by_plan, "America/New_York", Some(&times));
    assert_eq!(planned.len(), 2, "today's service and tomorrow's, whose call may fall today");
    assert_eq!(planned[0].at, service as f64 - 30.0 * 60.0 - 30.0 * 60.0, "30 minutes before the window that opens 30 minutes before the service");
    assert!(relay_module_crew::calltimes::occasions_on(&named, &tracks, sunday_noon_utc, "America/New_York", &by_plan, "America/New_York", None).is_empty(), "no plan, no plan windows");

    // A call time the evening before: seen on Saturday, 600 minutes ahead of Sunday's 09:00.
    let early = json!({"kind": "before", "team": "Band", "team_ref": "team:pco:12", "minutes": 600, "weekday": null, "schedule_ref": "schedule:relay:abc"});
    let saturday_evening = sunday_noon_utc - 14.0 * 3600.0;
    let got = relay_module_crew::calltimes::occasions_on(&early, &tracks, saturday_evening, "America/New_York", &schedules, "America/New_York", None);
    assert_eq!(got.iter().map(|o| o.at).collect::<Vec<_>>(), [1_795_960_800.0 - 600.0 * 60.0], "23:00 on Saturday");
}

const CHAT: &str = "crew.use,crew.chat";
const MOD: &str = "crew.use,crew.chat,crew.moderate,crew.manage,crew.view";

/// Open the chat stream and read frames from it.
struct Stream(Body);

impl Stream {
    async fn open(r: &Rig, id: &str, perms: &str) -> Self {
        let mut req = Request::builder().uri("/crew/api/chat/stream").header("x-user", id).header("x-perms", perms).body(Body::empty()).unwrap();
        req.extensions_mut().insert(Peer([10, 0, 0, 9].into()));
        let res = r.module.routes().oneshot(req).await.unwrap();
        assert_eq!(res.headers()["content-type"], "text/event-stream");
        Self(res.into_body())
    }

    /// The next event, or `None` when nothing arrives in a moment or the stream ended.
    async fn next(&mut self) -> Option<Value> {
        let frame = tokio::time::timeout(std::time::Duration::from_millis(300), self.0.frame()).await.ok()??.ok()?;
        let text = String::from_utf8(frame.into_data().ok()?.to_vec()).ok()?;
        serde_json::from_str(text.strip_prefix("data: ")?.trim()).ok()
    }
}

#[tokio::test]
async fn the_team_chat_reaches_open_phones_and_a_role_channel_only_its_people() {
    let r = rig().await;
    let send = |who: &'static str, perms: &'static str, channel: &str, body: &str| {
        let (channel, body) = (channel.to_owned(), body.to_owned());
        let r = &r;
        async move { r.as_user(Method::POST, "/crew/api/chat/send", who, perms, Some(json!({"channel": channel, "body": body}))).await }
    };
    r.as_user(Method::PUT, "/api/admin/crew/people/2/role", "1", MOD, Some(json!({"crew_role": "FOH"}))).await;

    let (_, ch) = r.as_user(Method::GET, "/crew/api/chat/channels", "2", CHAT, None).await;
    assert_eq!(ch["channels"], json!([{"id": "team", "title": "Team", "push": false}, {"id": "role:foh", "title": "FOH", "push": false}]));
    assert_eq!((ch["me"].clone(), ch["moderator"].clone()), (json!(2), json!(false)));
    let (_, cy) = r.as_user(Method::GET, "/crew/api/chat/channels", "3", CHAT, None).await;
    assert_eq!(cy["channels"].as_array().unwrap().len(), 1, "a person with no role has only the team");
    let (_, ada) = r.as_user(Method::GET, "/crew/api/chat/channels", "1", MOD, None).await;
    assert_eq!(ada["channels"].as_array().unwrap().len(), 2, "a moderator sees every role in use");

    let (mut ben, mut cys) = (Stream::open(&r, "2", CHAT).await, Stream::open(&r, "3", CHAT).await);
    assert_eq!(ben.next().await, Some(json!({"type": "ready"})));
    assert_eq!(cys.next().await, Some(json!({"type": "ready"})));

    let (code, body) = send("2", CHAT, "team", "  Hello\n\n\n\nteam  ").await;
    assert_eq!(code, StatusCode::OK, "{body}");
    assert_eq!((body["message"]["body"].clone(), body["message"]["author"].clone(), body["message"]["role"].clone()), (json!("Hello\n\nteam"), json!("user2"), json!("FOH")));
    for s in [&mut ben, &mut cys] {
        let got = s.next().await.expect("a team message reaches every open chat");
        assert_eq!((got["type"].clone(), got["message"]["body"].clone()), (json!("message"), json!("Hello\n\nteam")));
    }
    send("2", CHAT, "role:foh", "Check the board").await;
    assert_eq!(ben.next().await.unwrap()["message"]["channel"], "role:foh");
    assert_eq!(cys.next().await, None, "a role channel reaches only that role (and moderators)");
    assert_eq!(r.hub_len(), 2);

    assert_eq!(send("3", CHAT, "role:foh", "let me in").await.1["detail"], "You cannot post in that channel.");
    assert_eq!(r.as_user(Method::GET, "/crew/api/chat/history?channel=role%3Afoh", "3", CHAT, None).await.1["detail"], "You cannot read that channel.");
    assert_eq!(send("2", CHAT, "team", "   ").await.1["detail"], "Write a message first.");
    assert_eq!(send("2", CHAT, "team", &"x".repeat(501)).await.1["detail"], "A message is at most 500 characters.");
    assert_eq!(r.as_user(Method::POST, "/crew/api/chat/send", "2", CHAT, Some(json!({"channel": "team", "body": 5}))).await.1["detail"], "Write a message as text.");
    assert_eq!(r.as_user(Method::GET, "/crew/api/chat/history", "2", CHAT, None).await.0, StatusCode::UNPROCESSABLE_ENTITY, "the channel is required");

    let (_, hist) = r.as_user(Method::GET, "/crew/api/chat/history?channel=team", "3", CHAT, None).await;
    assert_eq!(hist["messages"].as_array().unwrap().len(), 1);
    let first = hist["messages"][0]["id"].as_i64().unwrap();
    let (_, none) = r.as_user(Method::GET, &format!("/crew/api/chat/history?channel=team&after={first}"), "3", CHAT, None).await;
    assert!(none["messages"].as_array().unwrap().is_empty(), "only what is newer than a message");

    // Five a moment is the limit.
    for i in 0..3 {
        assert_eq!(send("2", CHAT, "team", &format!("m{i}")).await.0, StatusCode::OK);
    }
    let (code, body) = send("2", CHAT, "team", "one too many").await;
    assert_eq!((code, body["detail"].clone()), (StatusCode::TOO_MANY_REQUESTS, json!("Slow down: a few messages at a time.")));

    // Only the author or a moderator deletes; open chats are told.
    while cys.next().await.is_some() {}
    let uri = format!("/crew/api/chat/message/{first}");
    assert_eq!(r.as_user(Method::DELETE, &uri, "3", CHAT, None).await.1["detail"], "You cannot delete that message.");
    assert_eq!(r.as_user(Method::DELETE, "/crew/api/chat/message/9999", "3", CHAT, None).await.1["detail"], "No such message.");
    assert_eq!(r.as_user(Method::DELETE, &uri, "1", MOD, None).await.1, json!({"ok": true}));
    let mut told = None;
    while let Some(e) = cys.next().await {
        told = Some(e);
    }
    assert_eq!(told, Some(json!({"type": "delete", "channel": "team", "id": first})));

    // Quiet notifications are chosen per channel.
    let (_, body) = r.as_user(Method::PUT, "/crew/api/chat/push", "2", CHAT, Some(json!({"channel": "role:foh", "on": true}))).await;
    assert_eq!(body["channels"][1]["push"], true);
    assert_eq!(r.as_user(Method::PUT, "/crew/api/chat/push", "3", CHAT, Some(json!({"channel": "role:foh", "on": true}))).await.1["detail"], "Choose a channel you can read, and on or off.");

    // A new role ends the person's open chat so it reconnects into the right channels.
    r.as_user(Method::PUT, "/api/admin/crew/people/2/role", "1", MOD, Some(json!({"crew_role": "Video"}))).await;
    assert_eq!(r.hub_len(), 1, "Ben's stream was closed, Cy's stays");
    r.host.announce(relay_core::caps::USER_SIGNED_OUT, "3");
    assert_eq!(r.hub_len(), 0, "so is the stream of someone who signed out everywhere");
    r.module.stop().await;
}

#[tokio::test]
async fn a_phone_that_goes_away_leaves_the_chat_at_once() {
    let r = rig().await;
    let stream = Stream::open(&r, "2", CHAT).await;
    assert_eq!(r.hub_len(), 1);
    drop(stream);
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while r.hub_len() != 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the closed stream is forgotten without waiting for a message");
    r.module.stop().await;
}

impl Rig {
    fn hub_len(&self) -> usize {
        self.module.hub().len()
    }
}

/// A zip with these (empty) entries: a local header and a central directory record each, then the end record. Only the names matter to Relay.
fn zip(names: &[&str]) -> Vec<u8> {
    let (mut data, mut central) = (Vec::new(), Vec::new());
    for n in names {
        let at = data.len() as u32;
        data.extend_from_slice(b"PK\x03\x04");
        data.extend_from_slice(&[0u8; 26]); // version, flags, method, time, date, crc, sizes, name length, extra length
        let len = (n.len() as u16).to_le_bytes();
        data[at as usize + 26..at as usize + 28].copy_from_slice(&len);
        data.extend_from_slice(n.as_bytes());
        central.extend_from_slice(b"PK\x01\x02");
        central.extend_from_slice(&[0u8; 42]);
        let last = central.len() - 46;
        central[last + 28..last + 30].copy_from_slice(&len);
        central[last + 42..last + 46].copy_from_slice(&at.to_le_bytes());
        central.extend_from_slice(n.as_bytes());
    }
    let start = data.len() as u32;
    data.extend_from_slice(&central);
    data.extend_from_slice(b"PK\x05\x06\0\0\0\0");
    data.extend_from_slice(&(names.len() as u16).to_le_bytes());
    data.extend_from_slice(&(names.len() as u16).to_le_bytes());
    data.extend_from_slice(&(central.len() as u32).to_le_bytes());
    data.extend_from_slice(&start.to_le_bytes());
    data.extend_from_slice(&[0, 0]);
    data
}

impl Rig {
    async fn upload(&self, uri: &str, who: &str, perms: &str, bytes: Vec<u8>) -> (StatusCode, Value) {
        let mut req = Request::builder().method(Method::POST).uri(uri).header("x-user", who).header("x-perms", perms).header("content-length", bytes.len()).body(Body::from(bytes)).unwrap();
        req.extensions_mut().insert(Peer([10, 0, 0, 9].into()));
        let res = self.module.routes().oneshot(req).await.unwrap();
        let status = res.status();
        let body = res.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
    }
}

const RES: &str = "crew.use,crew.resources,crew.resources_edit,crew.checklist_edit";
const SEE: &str = "crew.use,crew.resources";

#[tokio::test]
async fn resources_are_files_links_and_embeds_shared_with_the_people_on_a_team() {
    let home = std::env::temp_dir().join(format!("relay-crew-res-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    std::env::set_var("RELAY_HOME", &home);
    let r = rig().await;
    r.host.provide("planning_center", PLAN_LINK, Arc::new(PlanLink { connected: Box::new(|| true), tracks: Box::new(|| vec![today_plan()]), drive: Box::new(|_, _, _, _| Box::pin(async { DriveResult::default() })) }));
    r.host.provide("core", DIRECTORY, Arc::new(DirectoryCap(Arc::new(Church))));
    sqlx::query("insert into person_links (user_id, provider, external_id, name, matched_by, at) values (2, 'pco', '77', 'Ben Member', 'name', '2026-01-01T00:00:00Z')").execute(&r.pool).await.unwrap();
    let link = "/crew/api/resources/link";

    for (payload, want) in [
        (json!({"kind": "page", "title": "x", "url": "https://a.org/"}), "Choose a link or an embedded page."),
        (json!({"kind": "link", "title": " ", "url": "https://a.org/"}), "Give the resource a title."),
        (json!({"kind": "link", "title": "x", "url": ""}), "Give the web address."),
        (json!({"kind": "link", "title": "x", "url": "ftp://a.org/"}), "Use a web address that starts with https:// and names a site."),
        (json!({"kind": "link", "title": "x", "url": "https://user:pw@a.org/"}), "Use a web address that starts with https:// and names a site."),
        (json!({"kind": "link", "title": "x", "url": "https://a b.org/"}), "That is not a web address Relay can keep."),
        (json!({"kind": "embed", "title": "x", "url": "http://vimeo.com/1"}), "An embedded page must use https."),
        (json!({"kind": "embed", "title": "x", "url": "https://evil.example.org/"}), "Relay only embeds pages from the sites the operator allows. Add it as a link instead."),
        (json!({"kind": "embed", "title": "x", "url": "https://youtu.be/a"}), "That video address is not one Relay can embed."),
    ] {
        let (code, body) = r.as_user(Method::POST, link, "1", RES, Some(payload)).await;
        assert_eq!((code, body["detail"].as_str().unwrap()), (StatusCode::BAD_REQUEST, want));
    }
    assert_eq!(r.as_user(Method::POST, link, "2", SEE, Some(json!({"kind": "link", "title": "x", "url": "https://a.org/"}))).await.1["detail"], "Only an operator adds a resource for everyone.");

    let (code, body) = r.as_user(Method::POST, link, "1", RES, Some(json!({"kind": "embed", "title": "Stage plot video", "url": "https://www.youtube.com/watch?v=dQw4w9WgXcQ", "position_ref": "team:pco:12"}))).await;
    assert_eq!(code, StatusCode::OK, "{body}");
    assert_eq!(body["resources"][0]["url"], "https://www.youtube-nocookie.com/embed/dQw4w9WgXcQ", "a watch address becomes its embeddable form");
    assert_eq!(body["resources"][0]["position"], "Band");
    r.as_user(Method::POST, link, "1", RES, Some(json!({"kind": "link", "title": "Everyone's map", "url": "https://maps.example.org/church"}))).await;

    // A file's type is decided from its bytes, not its name.
    let up = |t: &str| format!("/crew/api/resources/file?title={t}&position_ref=team%3Apco%3A12");
    let png = [b"\x89PNG\r\n\x1a\n".as_slice(), b"data"].concat();
    let (code, body) = r.upload(&up("Chart"), "1", RES, png.clone()).await;
    assert_eq!(code, StatusCode::OK, "{body}");
    let file = body["resources"].as_array().unwrap().iter().find(|x| x["title"] == "Chart").unwrap().clone();
    assert_eq!((file["ext"].clone(), file["size"].clone(), file["inline"].clone(), file["kind"].clone()), (json!("png"), json!(png.len()), json!(true), json!("file")));
    let stored: String = sqlx::query_scalar("select stored from crew_resources where id = ?").bind(file["id"].as_i64().unwrap()).fetch_one(&r.pool).await.unwrap();
    assert!(relay_module_crew::resources::stored_name_ok(&stored), "a random name, never the title: {stored}");
    assert!(home.join("crew/resources").join(&stored).is_file());
    let office = zip(&["[Content_Types].xml", "word/document.xml"]);
    assert_eq!(r.upload(&up("Notes"), "1", RES, office).await.1["resources"].as_array().unwrap().iter().find(|x| x["title"] == "Notes").unwrap()["ext"], "docx");
    assert_eq!(r.upload(&up("Zip"), "1", RES, zip(&["a.txt"])).await.0, StatusCode::UNSUPPORTED_MEDIA_TYPE, "a zip that is not Office is refused");
    assert_eq!(r.upload(&up("Prog"), "1", RES, b"\x7fELF\0\0\0".to_vec()).await.0, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    assert_eq!(r.upload(&up("Empty"), "1", RES, Vec::new()).await.0, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    assert_eq!(r.upload(&up("Words"), "1", RES, "plain text é".as_bytes().to_vec()).await.1["resources"].as_array().unwrap().iter().find(|x| x["title"] == "Words").unwrap()["ext"], "txt");
    let leftovers = std::fs::read_dir(home.join("crew/resources")).unwrap().filter_map(Result::ok).filter(|e| e.file_name().to_string_lossy().starts_with(".upload-")).count();
    assert_eq!(leftovers, 0, "a refused upload leaves nothing behind");
    assert_eq!(r.upload(&up("Nope"), "2", SEE, png.clone()).await.0, StatusCode::FORBIDDEN, "the position is checked before any of the file is read");

    // Ben is on the Band: he sees the Band's and everyone's, not Cy's nothing; Cy sees only the all-crew one.
    let (_, ben) = r.as_user(Method::GET, "/crew/api/resources", "2", SEE, None).await;
    assert_eq!(ben["resources"].as_array().unwrap().len(), 5);
    assert_eq!((ben["editor"].clone(), ben["all"].clone()), (json!(false), json!(false)));
    let (_, cy) = r.as_user(Method::GET, "/crew/api/resources", "3", SEE, None).await;
    assert_eq!(cy["resources"].as_array().unwrap().len(), 1);

    // The file, with the headers that keep it from running.
    let uri = format!("/crew/api/resources/{}/file", file["id"]);
    let mut req = Request::builder().uri(&uri).header("x-user", "2").header("x-perms", SEE).body(Body::empty()).unwrap();
    req.extensions_mut().insert(Peer([10, 0, 0, 9].into()));
    let res = r.module.routes().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let h = res.headers().clone();
    assert_eq!((h["content-type"].to_str().unwrap(), h["x-content-type-options"].to_str().unwrap(), h["cache-control"].to_str().unwrap()), ("image/png", "nosniff", "private, no-store"));
    assert!(h["content-security-policy"].to_str().unwrap().contains("sandbox"));
    assert_eq!(h["content-disposition"], "inline; filename=\"Chart.png\"");
    assert_eq!(h["content-length"], png.len().to_string().as_str());
    assert_eq!(res.into_body().collect().await.unwrap().to_bytes().as_ref(), png.as_slice());
    // A part of it, as a PDF viewer asks; the headers that keep it from running are on that too.
    let mut req = Request::builder().uri(&uri).header("x-user", "2").header("x-perms", SEE).header("range", "bytes=1-3").body(Body::empty()).unwrap();
    req.extensions_mut().insert(Peer([10, 0, 0, 9].into()));
    let res = r.module.routes().oneshot(req).await.unwrap();
    assert_eq!((res.status(), res.headers()["x-content-type-options"].to_str().unwrap()), (StatusCode::PARTIAL_CONTENT, "nosniff"));
    assert_eq!(res.into_body().collect().await.unwrap().to_bytes().as_ref(), b"PNG");
    assert_eq!(r.as_user(Method::GET, &uri, "3", SEE, None).await.0, StatusCode::NOT_FOUND, "a file of a team they are not on does not exist for them");
    assert_eq!(r.as_user(Method::GET, "/crew/api/resources/9999/file", "1", RES, None).await.1["detail"], "No such file.");

    // Managing: a lead edits only their own team's.
    assert_eq!(r.as_user(Method::GET, "/crew/api/resources/manage", "2", SEE, None).await.1["detail"], "You cannot edit resources.");
    r.as_user(Method::POST, "/api/admin/crew/checklist-leads", "1", RES, Some(json!({"user_id": 2, "position_ref": "team:pco:12"}))).await;
    let (_, m) = r.as_user(Method::GET, "/crew/api/resources/manage", "2", SEE, None).await;
    assert_eq!((m["resources"].as_array().unwrap().len(), m["all"].clone(), m["limit"].clone()), (4, json!(false), json!(26_214_400)), "the Band's four only");
    let id = file["id"].as_i64().unwrap();
    let (code, body) = r.as_user(Method::PUT, &format!("/crew/api/resources/{id}"), "2", SEE, Some(json!({"title": "Chart v2", "position_ref": "team:pco:12"}))).await;
    assert_eq!(code, StatusCode::OK, "{body}");
    assert!(body["resources"].as_array().unwrap().iter().any(|x| x["title"] == "Chart v2"));
    assert_eq!(r.as_user(Method::PUT, &format!("/crew/api/resources/{id}"), "2", SEE, Some(json!({"title": "x", "position_ref": "team:pco:20"}))).await.0, StatusCode::FORBIDDEN, "not onto another team");
    assert_eq!(r.as_user(Method::DELETE, &format!("/crew/api/resources/{id}"), "2", SEE, None).await.0, StatusCode::OK);
    assert!(!home.join("crew/resources").join(&stored).exists(), "deleting the row deletes the file");
    assert_eq!(r.as_user(Method::DELETE, &format!("/crew/api/resources/{id}"), "2", SEE, None).await.1["detail"], "No such resource.");
    let _ = std::fs::remove_dir_all(&home);
}

#[tokio::test]
async fn the_activity_trail_is_the_crew_part_of_the_audit_log() {
    let r = rig().await;
    sqlx::query("insert into audit_log (at, actor_id, actor_name, actor_username, action, summary) values ('2026-11-28T10:00:00Z', 2, 'Ben Member', 'ben', 'crew.checkin', 'Checked in'), ('2026-11-28T10:01:00Z', 2, 'Ben M.', 'ben', 'crew.chat_send', 'Sent'), ('2026-11-28T10:02:00Z', 1, 'Ada Admin', 'ada', 'signin.ok', 'Signed in'), ('2026-11-28T10:03:00Z', null, '', '', 'crew.calltime', 'Sent')")
        .execute(&r.pool)
        .await
        .unwrap();
    let uri = "/crew/api/activity";
    assert_eq!(r.as_user(Method::GET, uri, "2", "crew.use", None).await.0, StatusCode::FORBIDDEN, "only people who hold crew.activity read it");
    let (code, body) = r.as_user(Method::GET, uri, "1", "crew.activity", None).await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(body["entries"][0]["action"], "crew.checkin");
    assert_eq!(body["people"], json!([{"id": 2, "name": "Ben M."}]), "each person once, by their latest name; the system and non-crew actors are not listed");
    r.as_user(Method::GET, "/crew/api/activity?actor=2&kind=checkin&days=7&before=9", "1", "crew.activity", None).await;
    r.as_user(Method::GET, "/crew/api/activity?actor=system&kind=crew.chat_send", "1", "crew.activity", None).await;
    r.as_user(Method::GET, "/crew/api/activity?actor=abc&kind=signin.ok", "1", "crew.activity", None).await;
    let asked = r.accounts.searches.lock().unwrap().clone();
    assert_eq!(
        asked,
        [
            (None, "crew".to_owned(), None, None),
            (Some("2".to_owned()), "crew.checkin".to_owned(), Some(7), Some(9)),
            (Some("system".to_owned()), "crew.chat_send".to_owned(), None, None),
            (None, "crew".to_owned(), None, None),
        ],
        "a short kind is a crew action, a bad actor is nobody, and only crew entries are ever asked for"
    );
}

#[tokio::test]
async fn the_crew_page_shows_the_plan_without_the_people_mics_and_notes() {
    use relay_core::caps::{RundownNow, RUNDOWN_NOW};
    let r = rig().await;
    let uri = "/crew/api/plan";
    assert_eq!(r.as_user(Method::GET, uri, "2", MEMBER, None).await.1, json!({"available": false, "plan": null}), "no Planning Center, no plan");
    r.host.provide(
        "planning_center",
        RUNDOWN_NOW,
        Arc::new(RundownNow(Box::new(|st, want| {
            assert_eq!((st, want), ("", ""));
            json!({"plan": {"title": "Sunday", "dates": "Nov 29", "id": "700"}, "time": {"hhmm": "10:00"}, "zone": "America/New_York", "header": {"current": "Welcome", "mic": "A"},
                   "items": [{"title": "Welcome", "kind": "item", "planned": 300, "state": "live", "mics": ["x"], "notes": "secret"}], "people": [{"name": "Ben"}], "notes": "private",
                   "plan_notes": [{"category": "Parking", "text": "Use lot B", "teams": [], "team_ids": []},
                                  {"category": "Band", "text": "Bring in-ears", "teams": ["Worship"], "team_ids": ["31"]}]})
        }))),
    );
    let (code, body) = r.as_user(Method::GET, uri, "2", MEMBER, None).await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(
        body,
        json!({"available": true, "plan": {"title": "Sunday", "dates": "Nov 29", "time": "10:00", "zone": "America/New_York", "current": "Welcome",
                                            "items": [{"title": "Welcome", "kind": "item", "planned": 300, "state": "live"}],
                                            "notes": [{"category": "Parking", "teams": [], "text": "Use lot B"}]}}),
        "titles, times and the plan's notes, but none tied to a team this account is not on"
    );
    r.as_user(Method::POST, "/api/admin/crew", "1", ADMIN, Some(json!({"name": "Crew", "show_plan": false}))).await;
    assert_eq!(r.as_user(Method::GET, uri, "2", MEMBER, None).await.1["available"], false, "the operator turned the plan off");
    assert_eq!(r.call(Method::GET, uri, None, [10, 0, 0, 9], None).await.0, StatusCode::UNAUTHORIZED);
}

/// The server's pages, as far as Crew uses them: the gate reads the same headers as the other fakes, and a render says which template it got.
struct Pages;

impl relay_core::caps::PageService for Pages {
    fn gate<'a>(&'a self, request: &'a Parts, permission: &'a str) -> BoxFuture<'a, Result<Caller, Response>> {
        Box::pin(async move {
            match caller_of(request) {
                None => Err(denied(StatusCode::OK)), // the sign-in form
                Some(c) if c.can(permission) => Ok(c),
                Some(_) => Err(denied(StatusCode::FORBIDDEN)),
            }
        })
    }
    fn render(&self, template: &str, context: &Value, status: u16) -> Response {
        let mut r = Response::new(Body::from(json!({"template": template, "context": context}).to_string()));
        *r.status_mut() = StatusCode::from_u16(status).unwrap();
        r
    }
    fn user_nav(&self, can: &dyn Fn(&str) -> bool) -> Vec<Value> {
        if can("crew.use") { vec![json!({"title": "Crew", "path": "/crew"}), json!({"title": "Intercom", "path": "/intercom"})] } else { Vec::new() }
    }
    fn crew_nav(&self, can: &dyn Fn(&str) -> bool) -> Vec<Value> {
        if can("crew.chat") { vec![json!({"id": "chat", "title": "Chat", "template": "crew/chat.html"})] } else { Vec::new() }
    }
    fn crew_scripts(&self, can: &dyn Fn(&str) -> bool) -> Vec<String> {
        if can("crew.chat") { vec!["crew/chat.js".into()] } else { Vec::new() }
    }
    fn crew_styles(&self, _can: &dyn Fn(&str) -> bool) -> Vec<String> {
        Vec::new()
    }
    fn admin_port(&self) -> u16 {
        8443
    }
    fn certificate(&self) -> Option<Vec<u8>> {
        // Not a real certificate: the pairing code only hashes the bytes inside ("abc").
        Some(b"-----BEGIN CERTIFICATE-----\nYWJj\n-----END CERTIFICATE-----\n".to_vec())
    }
}

async fn page(r: &Rig, method: Method, uri: &str, who: Option<(&str, &str)>, host: &str) -> (StatusCode, Value, axum::http::HeaderMap) {
    let mut req = Request::builder().method(method).uri(uri).header("host", host);
    if let Some((id, perms)) = who {
        req = req.header("x-user", id).header("x-perms", perms);
    }
    let mut req = req.body(Body::empty()).unwrap();
    req.extensions_mut().insert(Peer([10, 0, 0, 9].into()));
    let res = r.module.routes().oneshot(req).await.unwrap();
    let (status, headers) = (res.status(), res.headers().clone());
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null), headers)
}

#[tokio::test]
async fn the_crew_page_the_join_page_and_a_notifications_own_link() {
    let r = rig().await;
    r.host.provide("core", relay_core::caps::PAGES, Arc::new(relay_core::caps::PagesCap(Arc::new(Pages))));
    r.host.provide("core", relay_core::screens::LINKS, Arc::new(relay_core::screens::LinksCap(Box::new(|class| if class == "crew" { vec!["10.0.0.5".into()] } else { Vec::new() }))));
    r.as_user(Method::PUT, "/api/admin/crew/people/2/role", "1", MOD, Some(json!({"crew_role": "FOH"}))).await;

    // The crew page is the member's own: sign-in when signed out, "not allowed" without crew.use.
    assert_eq!(page(&r, Method::GET, "/crew", None, "relay").await.1, Value::Null, "signed out gets the form the gate gives");
    assert_eq!(page(&r, Method::GET, "/crew", Some(("2", "")), "relay").await.0, StatusCode::FORBIDDEN);
    let (code, body, _) = page(&r, Method::GET, "/crew", Some(("2", CHAT)), "relay").await;
    assert_eq!((code, body["template"].clone()), (StatusCode::OK, json!("crew/crew.html")));
    let ctx = &body["context"];
    assert_eq!((ctx["app_name"].clone(), ctx["show_plan"].clone(), ctx["crew_role"].clone(), ctx["user"]["id"].clone()), (json!("Relay crew"), json!(true), json!("FOH"), json!(2)));
    assert_eq!(ctx["tabs"][0]["template"], "crew/chat.html");
    assert_eq!((ctx["tools"].as_array().unwrap().len(), ctx["module_scripts"].clone()), (2, json!(["crew/chat.js"])));

    // The addresses a phone is given.
    let (_, join, _) = page(&r, Method::GET, "/api/admin/crew/join", Some(("1", MOD)), "relay").await;
    let fp = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"; // SHA-256 of "abc"
    assert_eq!(join, json!({"host": "10.0.0.5", "crew_url": "https://10.0.0.5:8443/crew", "join_url": "http://10.0.0.5:8095/crew-join",
                            "app_url": format!("relaycrew://pair?url=https://10.0.0.5:8443&fp={fp}"), "fingerprint": fp}));

    // The phone app reads its own waiting notifications, and no one else's, until it confirms.
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs_f64();
    relay_module_crew::notifications::create(&r.pool, &json!("Come to FOH"), Some(1), &[2], now).await.unwrap();
    let (code, waiting) = r.as_user(Method::GET, "/crew/api/notifications", "2", "crew.use", None).await;
    assert_eq!((code, waiting["notifications"].as_array().unwrap().len(), waiting["notifications"][0]["message"].clone()), (StatusCode::OK, 1, json!("Come to FOH")));
    assert_eq!(r.as_user(Method::GET, "/crew/api/notifications", "1", "crew.use", None).await.1, json!({"notifications": []}));
    let token = waiting["notifications"][0]["token"].as_str().unwrap();
    page(&r, Method::POST, &format!("/crew/notification/{token}"), None, "relay").await;
    assert_eq!(r.as_user(Method::GET, "/crew/api/notifications", "2", "crew.use", None).await.1, json!({"notifications": []}));
    let (code, body, _) = page(&r, Method::GET, "/crew-join", None, "192.168.1.9:8095").await;
    assert_eq!((code, body["template"].clone(), body["context"]["crew_url"].clone(), body["context"]["have_cert"].clone()), (StatusCode::OK, json!("crew/join.html"), json!("https://192.168.1.9:8443/crew"), json!(true)), "the host the phone reached, without its port");
    let (_, body, _) = page(&r, Method::GET, "/crew-join", None, "[fd00::5]:8095").await;
    assert_eq!(body["context"]["crew_url"], "https://[fd00::5]:8443/crew");
    let (code, _, headers) = page(&r, Method::GET, "/crew-join/relay.crt", None, "relay").await;
    assert_eq!((code, headers["content-type"].to_str().unwrap(), headers["content-disposition"].to_str().unwrap()), (StatusCode::OK, "application/x-x509-ca-cert", "attachment; filename=\"relay.crt\""));

    // A notification's own link needs no sign-in: the token is the proof, and it only confirms that one.
    let (code, body, _) = page(&r, Method::GET, "/crew/notification/nonsense-token-that-is-long-enough", None, "relay").await;
    assert_eq!((code, body["context"]["found"].clone()), (StatusCode::NOT_FOUND, json!(false)));
    let note = relay_module_crew::notifications::create(&r.pool, &json!("Load in now"), Some(1), &[2], 1_795_000_000.0).await.unwrap();
    let token: String = sqlx::query_scalar("select token from crew_notification_recipients where notification_id = ?").bind(note).fetch_one(&r.pool).await.unwrap();
    for path in ["notification", "page"] {
        let (code, body, _) = page(&r, Method::GET, &format!("/crew/{path}/{token}"), None, "relay").await;
        assert_eq!((code, body["template"].clone(), body["context"]["message"].clone(), body["context"]["sender"].clone(), body["context"]["confirmed"].clone()), (StatusCode::OK, json!("crew/notification.html"), json!("Load in now"), json!("Ada Admin"), json!(false)), "{path}");
    }
    let (_, body, _) = page(&r, Method::POST, &format!("/crew/notification/{token}"), None, "relay").await;
    assert_eq!(body["context"]["confirmed"], true, "confirmed on their own link");
    let (_, body, _) = page(&r, Method::GET, &format!("/crew/page/{token}"), None, "relay").await;
    assert_eq!(body["context"]["confirmed"], true, "and it stays read");
}

fn plan_cap(people: Vec<Value>) -> Arc<relay_core::caps::PlanCap> {
    Arc::new(relay_core::caps::PlanCap {
        zone: Box::new(|| "Pacific/Auckland".to_owned()),
        service_types: Box::new(Vec::new),
        offered: Box::new(Vec::new),
        label: Box::new(String::new),
        starts_at: Box::new(|| None),
        times: Box::new(|_, _| Vec::new()),
        people: Box::new(move || people.clone()),
        teams: Box::new(Vec::new),
    })
}

#[tokio::test]
async fn accounts_are_matched_to_the_people_on_the_plan_and_saved_names_get_their_refs() {
    let r = rig().await;
    let uri = "/api/admin/crew/people/scan";
    assert_eq!(r.as_user(Method::POST, uri, "1", ADMIN, None).await.1["detail"], "Turn Planning Center on to match names.");
    r.host.provide("planning_center", PLAN_LINK, Arc::new(PlanLink { connected: Box::new(|| true), tracks: Box::new(|| vec![today_plan()]), drive: Box::new(|_, _, _, _| Box::pin(async { DriveResult::default() })) }));
    r.host.provide("planning_center", relay_core::caps::PLAN, plan_cap(vec![json!({"id": "77", "name": "Benjamin Member"}), json!({"id": "88", "name": "Cy Other"}), json!({"id": "99", "name": "Dee Nobody"})]));
    r.host.provide("core", DIRECTORY, Arc::new(DirectoryCap(Arc::new(Church))));
    // Names saved before there were refs, and a lead.
    sqlx::query("insert into crew_checklists (title, position, position_ref) values ('Tune', 'band', ''), ('Odd', 'No such team', '')").execute(&r.pool).await.unwrap();
    sqlx::query("insert into crew_resources (position, position_ref, kind, title, url, created_at) values ('DRUMS', '', 'link', 'Kit', 'https://a.org', '2026-01-01T00:00:00Z')").execute(&r.pool).await.unwrap();
    sqlx::query("insert into crew_calltimes (team, team_ref, kind, minutes, message, enabled, created_at) values ('video', '', 'before', 5, 'Go', 1, '2026-01-01T00:00:00Z')").execute(&r.pool).await.unwrap();

    let (code, body) = r.as_user(Method::POST, uri, "1", ADMIN, None).await;
    assert_eq!(code, StatusCode::OK, "{body}");
    let by_name = |n: &str| body["people"].as_array().unwrap().iter().find(|p| p["name"] == n).unwrap().clone();
    assert_eq!((by_name("Ben Member")["linked"].clone(), by_name("Ben Member")["suggested_name"].clone()), (json!(true), json!("Benjamin Member")), "a different spelling is suggested, not applied");
    assert_eq!((by_name("Cy Other")["linked"].clone(), by_name("Cy Other")["suggested_name"].clone()), (json!(true), json!("")));
    assert_eq!(by_name("Ada Admin")["linked"], false, "nobody on the plan is close to Ada");
    let held: Vec<(i64, String)> = sqlx::query_as("select user_id, external_id from person_links order by user_id").fetch_all(&r.pool).await.unwrap();
    assert_eq!(held, [(2, "77".to_owned()), (3, "88".to_owned())], "Dee Nobody matches no account");

    // Saved names are adopted by ref, and the name becomes the directory's own.
    let lists: Vec<(String, String)> = sqlx::query_as("select position, position_ref from crew_checklists order by id").fetch_all(&r.pool).await.unwrap();
    assert_eq!(lists, [("Band".to_owned(), "team:pco:12".to_owned()), ("No such team".to_owned(), String::new())], "one that matches nothing stays a name");
    let res: (String, String) = sqlx::query_as("select position, position_ref from crew_resources").fetch_one(&r.pool).await.unwrap();
    assert_eq!(res, ("Drums".to_owned(), "position:pco:12/35".to_owned()));
    let call: (String, String) = sqlx::query_as("select team, team_ref from crew_calltimes").fetch_one(&r.pool).await.unwrap();
    assert_eq!(call, ("Video".to_owned(), "team:pco:20".to_owned()), "a call time is for a team");

    // Today's plan teaches each person's usual position, so they have a role without being given one.
    let (_, people) = r.as_user(Method::GET, "/api/admin/crew/people", "1", ADMIN, None).await;
    let ben = people["people"].as_array().unwrap().iter().find(|p| p["name"] == "Ben Member").unwrap();
    assert_eq!((ben["usual_position"].clone(), ben["crew_role"].clone(), ben["crew_role_set"].clone()), (json!("Drums"), json!("Drums"), json!("")));

    // An unchanged list is not matched again; a plan that changes is.
    sqlx::query("delete from person_links where user_id = 3").execute(&r.pool).await.unwrap();
    let seen = Arc::new(Mutex::new(String::new()));
    assert_eq!(relay_module_crew::pager::sync_now(&r.host, &r.pool, &seen, false).await, 1, "Cy is matched again");
    assert_eq!(relay_module_crew::pager::sync_now(&r.host, &r.pool, &seen, false).await, 0, "the same people are not looked at twice");
    sqlx::query("delete from person_links where user_id = 3").execute(&r.pool).await.unwrap();
    r.host.provide("planning_center", relay_core::caps::PLAN, plan_cap(vec![json!({"id": "77", "name": "Benjamin Member"}), json!({"id": "88", "name": "Cy Other"}), json!({"id": "100", "name": "Eve Extra"})]));
    r.host.announce(relay_core::caps::PLAN_CHANGED, "");
    for _ in 0..100 {
        let n: i64 = sqlx::query_scalar("select count(*) from person_links where user_id = 3").fetch_one(&r.pool).await.unwrap();
        if n > 0 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let n: i64 = sqlx::query_scalar("select count(*) from person_links where user_id = 3").fetch_one(&r.pool).await.unwrap();
    assert_eq!(n, 1, "the followed plans changed, so the people were matched again");
}

#[tokio::test]
async fn another_module_can_notify_chosen_accounts_while_crew_is_on() {
    use relay_core::caps::{CrewNotify, CREW_NOTIFY};
    let r = rig().await;
    let notify = r.host.using::<CrewNotify>(CREW_NOTIFY).expect("offered while on");
    let id = (notify.0)("Desk offline".into(), vec![2, 3]).await.expect("made");
    let who: Vec<i64> = sqlx::query_scalar("select user_id from crew_notification_recipients where notification_id = ? order by user_id").bind(id).fetch_all(&r.pool).await.unwrap();
    assert_eq!(who, [2, 3]);
    let by: Option<i64> = sqlx::query_scalar("select sent_by from crew_notifications where id = ?").bind(id).fetch_one(&r.pool).await.unwrap();
    assert_eq!(by, None, "sent by no one");
    assert!((notify.0)("   ".into(), vec![2]).await.is_none() && (notify.0)("x".into(), vec![]).await.is_none(), "an empty message or nobody is refused");
    r.module.stop().await;
    assert!(r.host.using::<CrewNotify>(CREW_NOTIFY).is_none(), "off, nothing is offered");
}

fn phone(endpoint: &str) -> (Value, ring::agreement::EphemeralPrivateKey) {
    let key = ring::agreement::EphemeralPrivateKey::generate(&ring::agreement::ECDH_P256, &ring::rand::SystemRandom::new()).unwrap();
    let p256dh = relay_module_crew::webpush::b64e(key.compute_public_key().unwrap().as_ref());
    (json!({"endpoint": endpoint, "keys": {"p256dh": p256dh, "auth": relay_module_crew::webpush::b64e(&[9u8; 16])}}), key)
}

#[tokio::test]
async fn a_phone_subscribes_and_is_pushed_until_it_confirms() {
    let r = rig().await;
    let uri = "/crew/api/push";
    let (_, key) = r.as_user(Method::GET, "/crew/api/push/key", "2", MEMBER, None).await;
    let public = relay_module_crew::webpush::b64d(key["key"].as_str().unwrap()).unwrap();
    assert_eq!((public.len(), public[0]), (65, 4), "an uncompressed P-256 point");
    assert_eq!(r.as_user(Method::GET, "/crew/api/push/key", "3", MEMBER, None).await.1, key, "the one key, for everyone");
    let stored: String = sqlx::query_scalar("select private_pem from crew_vapid").fetch_one(&r.pool).await.unwrap();
    assert!(stored.starts_with("enc:test:crew:vapid-key:"), "kept sealed for its own purpose, never plain");

    assert_eq!(r.as_user(Method::GET, uri, "2", MEMBER, None).await.1, json!({"enabled": false}));
    for (sub, want) in [
        (json!({"endpoint": "https://evil.example.org/x", "keys": {}}), "This browser's push service is not supported."),
        (json!({"endpoint": "https://fcm.googleapis.com/fcm/send/x", "keys": {"p256dh": "AAAA", "auth": "AAAA"}}), "The subscription's keys are not valid."),
        (json!({"endpoint": "https://fcm.googleapis.com/fcm/send/x"}), "The subscription's keys are not valid."),
    ] {
        let (code, body) = r.as_user(Method::POST, uri, "2", MEMBER, Some(sub)).await;
        assert_eq!((code, body["detail"].as_str().unwrap()), (StatusCode::BAD_REQUEST, want));
    }
    let (sub, _) = phone("https://fcm.googleapis.com/fcm/send/ben-phone");
    assert_eq!(r.as_user(Method::POST, uri, "2", MEMBER, Some(sub.clone())).await.1, json!({"enabled": true}));
    assert_eq!(r.as_user(Method::POST, uri, "2", MEMBER, Some(sub.clone())).await.1, json!({"enabled": true}), "subscribing again changes nothing");
    let device: (String, String) = sqlx::query_as("select d.name, d.platform from devices d join crew_push_subs s on s.device_id = d.id").fetch_one(&r.pool).await.unwrap();
    assert_eq!(device, ("iPhone".to_owned(), "ios".to_owned()), "the push is a part of a core device named for the phone");
    let (stolen, _) = phone("https://fcm.googleapis.com/fcm/send/ben-phone");
    r.as_user(Method::POST, uri, "3", MEMBER, Some(stolen)).await;
    let owner: i64 = sqlx::query_scalar("select user_id from crew_push_subs where endpoint = 'https://fcm.googleapis.com/fcm/send/ben-phone'").fetch_one(&r.pool).await.unwrap();
    assert_eq!(owner, 3, "a browser belongs to whoever subscribed last, as in Python");
    r.as_user(Method::POST, uri, "2", MEMBER, Some(sub)).await;

    // A notification for Ben: the first push at once, then on the schedule, until he confirms.
    let t0 = 1_795_000_000.0;
    let note = relay_module_crew::notifications::create(&r.pool, &json!("Load in"), Some(1), &[2], t0).await.unwrap();
    let key = relay_module_crew::notifications::vapid_key(&r.pool, Some(&Vault)).await.unwrap();
    let _ = key;
    let push = |at: f64| relay_module_crew::pager::push_due(&r.host, &r.pool, &r.sender, at);
    assert_eq!(push(t0 - 1.0).await, 0, "not before it was sent");
    assert_eq!(push(t0).await, 1);
    assert_eq!(push(t0 + 1.0).await, 0, "the next is in five seconds");
    assert_eq!(push(t0 + 5.0).await, 1);
    assert_eq!(push(t0 + 10.0).await, 1);
    let pushes: (i64, i64) = sqlx::query_as("select pushes, delivered from crew_notification_recipients").fetch_one(&r.pool).await.unwrap();
    assert_eq!(pushes, (3, 3));
    assert_eq!(r.posted.lock().unwrap().len(), 3);
    assert_eq!(r.posted.lock().unwrap()[0].0, "https://fcm.googleapis.com/fcm/send/ben-phone");
    let token: String = sqlx::query_scalar("select token from crew_notification_recipients where notification_id = ?").bind(note).fetch_one(&r.pool).await.unwrap();
    relay_module_crew::notifications::confirm(&r.pool, &token).await.unwrap();
    assert_eq!(push(t0 + 20.0).await, 0, "confirmed: the buzzing stops");
    // Never past two minutes, whoever has not confirmed.
    let late = relay_module_crew::notifications::create(&r.pool, &json!("Late"), Some(1), &[2], t0 + 1000.0).await.unwrap();
    assert_eq!(push(t0 + 1000.0 + 181.0).await, 0, "three minutes on, nothing is owed (a restart in between still finds it, as in Python)");
    let _ = late;
    // A count that makes no sense is passed over, not a panic in the pager.
    sqlx::query("update crew_notification_recipients set pushes = -1 where notification_id = ?").bind(late).execute(&r.pool).await.unwrap();
    assert_eq!(push(t0 + 1000.0).await, 0);

    // A phone the push service forgot is forgotten here.
    r.status.store(410, std::sync::atomic::Ordering::SeqCst);
    relay_module_crew::notifications::create(&r.pool, &json!("Again"), Some(1), &[2], t0 + 2000.0).await.unwrap();
    assert_eq!(push(t0 + 2000.0).await, 1);
    assert_eq!(r.as_user(Method::GET, uri, "2", MEMBER, None).await.1, json!({"enabled": false}), "a 410 removes the subscription");

    let (sub, _) = phone("https://fcm.googleapis.com/fcm/send/ben-phone-2");
    r.as_user(Method::POST, uri, "2", MEMBER, Some(sub.clone())).await;
    assert_eq!(r.as_user(Method::DELETE, uri, "2", MEMBER, Some(json!({"endpoint": sub["endpoint"]}))).await.1, json!({"enabled": false}));
}

#[tokio::test]
async fn a_push_nobody_took_is_said_not_to_be_delivered() {
    let r = rig().await;
    r.as_user(Method::POST, "/crew/api/push", "2", MEMBER, Some(phone("https://fcm.googleapis.com/fcm/send/ben").0)).await;
    r.status.store(500, std::sync::atomic::Ordering::SeqCst);
    let t0 = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs_f64();
    relay_module_crew::notifications::create(&r.pool, &json!("Load in"), Some(1), &[2], t0).await.unwrap();
    relay_module_crew::pager::push_due(&r.host, &r.pool, &r.sender, t0 + 1.0).await;
    let (_, body) = r.as_user(Method::GET, "/api/admin/crew/notifications", "1", PAGER, None).await;
    let note = &body["notifications"][0];
    assert_eq!((note["people"][0]["state"].clone(), note["buzzing"].clone(), note["open"].clone()), (json!("not_delivered"), json!(false), json!(true)), "{body}");
}

#[tokio::test]
async fn a_push_service_that_never_answers_does_not_cost_a_call_time() {
    let r = rig().await;
    r.module.stop().await;
    r.host.provide("core", DIRECTORY, Arc::new(DirectoryCap(Arc::new(Church))));
    let start = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs_f64() + 1799.0;
    r.host.provide("planning_center", PLAN_LINK, Arc::new(PlanLink { connected: Box::new(|| true), tracks: Box::new(move || vec![service_at(start)]), drive: Box::new(|_, _, _, _| Box::pin(async { DriveResult::default() })) }));
    sqlx::query("insert into person_links (user_id, provider, external_id, name, matched_by, at) values (2, 'pco', '77', 'Ben Member', 'name', '2026-01-01T00:00:00Z')").execute(&r.pool).await.unwrap();
    sqlx::query("insert into crew_push_subs (user_id, endpoint, p256dh, auth, created_at) values (3, 'https://fcm.googleapis.com/fcm/send/cy', ?, ?, '2026-01-01T00:00:00Z')")
        .bind(phone("x").0["keys"]["p256dh"].as_str().unwrap())
        .bind(relay_module_crew::webpush::b64e(&[9u8; 16]))
        .execute(&r.pool)
        .await
        .unwrap();
    sqlx::query("insert into crew_calltimes (team, team_ref, kind, minutes, message, enabled, schedule_ref, created_at) values ('Band', 'team:pco:12', 'before', 30, 'Call', 1, '', '2026-01-01T00:00:00Z')").execute(&r.pool).await.unwrap();
    relay_module_crew::notifications::create(&r.pool, &json!("Stuck"), None, &[3], start - 1799.0).await.unwrap();
    // allow-mock: a push service that accepts the connection and never answers
    let silent: relay_module_crew::webpush::Sender = Arc::new(|_, _, _| Box::pin(std::future::pending()));
    let pager = tokio::spawn(relay_module_crew::pager::run(r.host.clone(), r.pool.clone(), silent));
    let told = async {
        while sqlx::query_scalar::<_, i64>("select count(*) from crew_calltime_runs").fetch_one(&r.pool).await.unwrap() == 0 {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await; // allow-sleep: waits for the pager's own task
        }
    };
    tokio::time::timeout(std::time::Duration::from_secs(5), told).await.expect("the call time was sent while the push hung");
    pager.abort();
}

#[tokio::test]
async fn a_channel_keeps_its_own_title_and_a_call_time_on_a_deleted_schedule_can_be_turned_off() {
    let r = rig().await;
    r.host.provide("core", DIRECTORY, Arc::new(DirectoryCap(Arc::new(Church))));
    r.as_user(Method::PUT, "/api/admin/crew/people/1/role", "1", ADMIN, Some(json!({"crew_role": "Producer"}))).await;
    r.as_user(Method::PUT, "/api/admin/crew/people/2/role", "1", ADMIN, Some(json!({"crew_role": "Camera"}))).await;
    let namer = |_: &str, name: &str| name.to_owned();
    assert_eq!(relay_module_crew::chat::title_of(&r.pool, "role:camera", &namer).await.unwrap(), "Camera");

    sqlx::query("insert into crew_calltimes (team, team_ref, kind, minutes, message, enabled, schedule_ref, created_at) values ('Band', 'team:pco:12', 'before', 5, 'x', 1, 'schedule:relay:gone', '2026-01-01T00:00:00Z')").execute(&r.pool).await.unwrap();
    let mut rule = json!({"kind": "before", "minutes": 5, "message": "x", "team_ref": "team:pco:12", "schedule_ref": "schedule:relay:gone", "enabled": true});
    assert_eq!(r.as_user(Method::PUT, "/api/admin/crew/calltimes/1", "1", PAGER, Some(rule.clone())).await.1["detail"], "Choose one of the named schedules.");
    rule["enabled"] = json!(false);
    assert_eq!(r.as_user(Method::PUT, "/api/admin/crew/calltimes/1", "1", PAGER, Some(rule)).await.0, StatusCode::OK);
}

#[tokio::test]
async fn a_quiet_notification_reaches_who_chose_it_and_is_not_already_looking() {
    let r = rig().await;
    let uri = "/crew/api/push";
    for (id, endpoint) in [("2", "https://fcm.googleapis.com/fcm/send/ben"), ("3", "https://fcm.googleapis.com/fcm/send/cy")] {
        r.as_user(Method::POST, uri, id, MEMBER, Some(phone(endpoint).0)).await;
        r.as_user(Method::PUT, "/crew/api/chat/push", id, CHAT, Some(json!({"channel": "team", "on": true}))).await;
    }
    r.as_user(Method::PUT, "/crew/api/people/2/role", "1", MOD, None).await;
    let say = |who: &'static str, text: &'static str| {
        let r = &r;
        async move { r.as_user(Method::POST, "/crew/api/chat/send", who, CHAT, Some(json!({"channel": "team", "body": text}))).await }
    };
    let posted = || r.posted.lock().unwrap().iter().map(|p| p.0.clone()).collect::<Vec<_>>();
    let settle = |n: usize| {
        let posted = Arc::clone(&r.posted);
        async move {
        for _ in 0..100 {
            if posted.lock().unwrap().len() >= n {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        }
    };

    say("2", "Anyone in early?").await;
    settle(1).await;
    assert_eq!(posted(), ["https://fcm.googleapis.com/fcm/send/cy"], "Cy chose it; Ben wrote it");

    let mut cys = Stream::open(&r, "3", CHAT).await;
    assert_eq!(cys.next().await, Some(json!({"type": "ready"})));
    say("2", "Still there?").await;
    // Give a (wrong) push time to happen; Cy is looking at the chat, so none should.
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert_eq!(posted().len(), 1, "someone with the chat open is not also buzzed");
    assert_eq!(cys.next().await.unwrap()["type"], "message");
}

struct Engine(Mutex<Option<Value>>);

impl relay_core::caps::Capture for Engine {
    fn state(&self) -> BoxFuture<'_, Option<Value>> {
        Box::pin(async move { self.0.lock().unwrap().clone() })
    }
}

#[tokio::test]
async fn the_booth_off_screen_and_the_no_sound_walk() {
    use relay_core::caps::{CaptureCap, CAPTURE};
    let r = rig().await;
    let start = 1_795_964_400.0;
    r.host.provide("planning_center", PLAN_LINK, Arc::new(PlanLink { connected: Box::new(|| true), tracks: Box::new(move || vec![service_at(start)]), drive: Box::new(|_, _, _, _| Box::pin(async { DriveResult::default() })) }));
    r.host.provide("core", DIRECTORY, Arc::new(DirectoryCap(Arc::new(Church))));
    r.host.provide("planning_center", relay_core::caps::PLAN, plan_cap(Vec::new()));
    sqlx::query("insert into person_links (user_id, provider, external_id, name, matched_by, at) values (2, 'pco', '77', 'Ben Member', 'name', '2026-01-01T00:00:00Z')").execute(&r.pool).await.unwrap();
    sqlx::query("insert into crew_calltimes (team, team_ref, kind, minutes, message, enabled, created_at) values ('Band', 'team:pco:12', 'before', 30, 'Go', 1, '2026-01-01T00:00:00Z')").execute(&r.pool).await.unwrap();

    // Nothing asking the engine: capture is not running, the person's own teams and role are still shown.
    let (code, body) = r.as_user(Method::GET, "/crew/api/today", "2", MEMBER, None).await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!((body["running"].clone(), body["teams"].clone(), body["zone"].clone()), (json!(false), json!(["Band"]), json!("Pacific/Auckland")), "the zone Planning Center gives, plan or no plan");
    assert!(body["call"].is_object() || body["call"].is_null(), "the next call time, if one is still to come");
    assert_eq!(r.as_user(Method::GET, "/crew/api/nosound", "2", "crew.nosound", None).await.1["detail"], "The sound check is not available right now.");

    let engine = Arc::new(Engine(Mutex::new(Some(json!({"running": true, "nosound": {"verdict": "unknown", "steps": [{"id": "source"}]}})))));
    r.host.provide("core", CAPTURE, Arc::new(CaptureCap(std::sync::Arc::clone(&engine) as _)));
    assert_eq!(r.as_user(Method::GET, "/crew/api/today", "2", MEMBER, None).await.1["running"], true);
    assert_eq!(r.as_user(Method::GET, "/crew/api/nosound", "2", "crew.nosound", None).await.1, json!({"verdict": "unknown", "steps": [{"id": "source"}]}));
    assert_eq!(r.as_user(Method::GET, "/crew/api/nosound", "2", MEMBER, None).await.0, StatusCode::FORBIDDEN, "it takes crew.nosound");
    let (_, cy) = r.as_user(Method::GET, "/crew/api/today", "3", MEMBER, None).await;
    assert_eq!((cy["teams"].clone(), cy["call"].clone()), (json!([]), Value::Null), "Cy is not on the plan: no team and no call time");
}

struct Wifi(Vec<Value>);

impl relay_core::caps::Presence for Wifi {
    fn online(&self) -> Vec<Value> {
        self.0.clone()
    }
    fn by_ip(&self, ip: &str) -> Option<Value> {
        (ip == "10.0.0.9").then(|| self.0[0].clone())
    }
}

#[tokio::test]
async fn a_phone_the_network_sees_checks_its_owner_in() {
    use relay_core::caps::{PresenceCap, PRESENCE};
    let r = rig().await;
    let devices = "/crew/api/devices";
    assert_eq!(r.as_user(Method::GET, devices, "2", MEMBER, None).await.1, json!({"devices": [], "wifi": false, "this": null}), "no network controller: the typed forms only");
    assert_eq!(r.as_user(Method::POST, "/crew/api/devices/this", "2", MEMBER, Some(json!({}))).await.1["detail"], "Relay cannot see this phone on the church Wi-Fi. Join the Wi-Fi and try again.");

    r.as_user(Method::POST, devices, "2", MEMBER, Some(json!({"kind": "hostname", "value": "Bens-iPhone"}))).await;
    let clients = vec![
        json!({"mac": "3c:22:fb:5e:90:40", "hostname": "cys-pixel", "name": "Cy's Pixel", "private": false, "missing": null}),
        json!({"mac": "aa:bb:cc:dd:ee:ff", "hostname": "bens-iphone", "name": "", "private": true, "missing": null}),
        json!({"mac": "11:22:33:44:55:66", "hostname": "gone", "name": "", "private": false, "missing": "2026-11-28T09:00:00Z"}),
    ];
    r.host.provide("unifi", PRESENCE, Arc::new(PresenceCap(Arc::new(Wifi(clients)))));

    let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs_f64();
    assert_eq!(relay_module_crew::pager::wifi(&r.host, &r.pool, at).await, 1, "Ben's phone is on the Wi-Fi: Ben arrived");
    assert_eq!(relay_module_crew::pager::wifi(&r.host, &r.pool, at + 30.0).await, 0, "and only the first time");
    let (_, mine) = r.as_user(Method::GET, "/crew/api/checkin", "2", MEMBER, None).await;
    assert_eq!((mine["arrived"].clone(), mine["method"].clone()), (json!(true), json!("wifi")));
    assert_eq!(r.as_user(Method::GET, "/crew/api/checkin", "3", MEMBER, None).await.1["arrived"], false, "Cy's phone is not one anyone added");

    // "This is my phone": the client behind the request's address.
    let (_, body) = r.as_user(Method::GET, devices, "3", MEMBER, None).await;
    assert_eq!((body["wifi"].clone(), body["this"].clone()), (json!(true), json!({"name": "Cy's Pixel", "hostname": "cys-pixel", "private": false, "yours": false})));
    let (code, body) = r.as_user(Method::POST, "/crew/api/devices/this", "3", MEMBER, Some(json!({}))).await;
    assert_eq!(code, StatusCode::OK, "{body}");
    assert_eq!((body["devices"][0]["kind"].clone(), body["devices"][0]["value"].clone(), body["devices"][0]["label"].clone(), body["this"]["yours"].clone()), (json!("mac"), json!("3c:22:fb:5e:90:40"), json!("Cy's Pixel"), json!(true)));
    let (_, cy) = r.as_user(Method::GET, "/crew/api/checkin", "3", MEMBER, None).await;
    assert_eq!(cy["arrived"], true, "adding it checks them in now");
    let (_, admin) = r.as_user(Method::GET, "/api/admin/crew/devices", "1", MOD, None).await;
    assert_eq!(admin["wifi"], true);
}

#[tokio::test]
async fn the_schedules_page_is_told_which_call_times_pick_a_named_schedule() {
    let r = rig().await;
    for (team, minutes, named) in [("Video", 15, "schedule:relay:svc1"), ("Band", 30, "schedule:relay:svc1"), ("Hosts", 10, "schedule:relay:other"), ("Plain", 5, "")] {
        sqlx::query("insert into crew_calltimes (team, team_ref, kind, minutes, message, enabled, schedule_ref, created_at) values (?, '', 'before', ?, 'Go', 1, ?, '2026-01-01T00:00:00Z')")
            .bind(team)
            .bind(minutes)
            .bind(named)
            .execute(&r.pool)
            .await
            .unwrap();
    }
    let users = relay_module_crew::calltimes::schedule_users(&r.pool, "schedule:relay:svc1").await;
    assert_eq!(users, [json!({"where": "Crew", "what": "Call time for Band, 30 min before"}), json!({"where": "Crew", "what": "Call time for Video, 15 min before"})]);
    assert!(relay_module_crew::calltimes::schedule_users(&r.pool, "schedule:relay:none").await.is_empty());
}

#[tokio::test]
async fn the_phone_app_lists_its_own_phone_and_reads_tally() {
    struct Board;
    impl relay_core::caps::TallyBoard for Board {
        fn publish(&self, _source: &str, _cameras: Vec<Value>) {}
        fn clear(&self, _source: &str) {}
        fn cameras(&self) -> Vec<Value> {
            vec![json!({"n": 2, "program": true, "preview": false})]
        }
    }
    let r = rig().await;

    assert_eq!(r.call(Method::POST, "/crew/api/phone-app", None, [10, 0, 0, 9], Some(json!({}))).await.0, StatusCode::UNAUTHORIZED);
    for _ in 0..2 {
        assert_eq!(r.as_user(Method::POST, "/crew/api/phone-app", "2", MEMBER, Some(json!({}))).await.0, StatusCode::OK);
    }
    let listed: Vec<i64> = sqlx::query_scalar("select user_id from crew_app_phones").fetch_all(&r.pool).await.unwrap();
    assert_eq!(listed, [2], "once for each phone, however often it asks");

    assert_eq!(r.call(Method::GET, "/crew/api/tally", None, [10, 0, 0, 9], None).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(r.as_user(Method::GET, "/crew/api/tally", "2", MEMBER, None).await.1, json!({"cameras": []}), "no board, no cameras");
    r.host.provide("core", relay_core::caps::TALLY, Arc::new(relay_core::caps::TallyCap(Arc::new(Board))));
    assert_eq!(r.as_user(Method::GET, "/crew/api/tally", "2", MEMBER, None).await.1, json!({"cameras": [{"n": 2, "program": true, "preview": false}]}));
}

/// TEST-05: a save the store refused is never answered as saved, and changes nothing.
#[tokio::test]
async fn a_refused_save_is_not_reported_as_saved() {
    let r = rig().await;
    let before = r.store.all();
    r.store.refuse_next_write();
    let (code, said) = r.as_user(Method::POST, "/api/admin/crew", "1", ADMIN, Some(serde_json::json!({"name": "Sunday", "show_plan": false}))).await;
    r.store.assert_refused(&before, code, &said);
}

#[tokio::test]
async fn the_crew_read_the_pre_service_check() {
    let r = rig().await;
    let uri = "/crew/api/preservice";
    assert_eq!(r.as_user(Method::GET, uri, "2", MEMBER, None).await, (StatusCode::OK, json!({"check": null})), "core offers none here");
    let check = json!({"routes": [], "ready": [], "modules": [{"name": "OBS", "health": "error"}]});
    let offered = check.clone();
    r.host.provide("core", relay_core::caps::PRE_SERVICE, Arc::new(relay_core::caps::PreService(Box::new(move || {
        let offered = offered.clone();
        Box::pin(async move { offered })
    }))));
    assert_eq!(r.as_user(Method::GET, uri, "2", MEMBER, None).await, (StatusCode::OK, json!({"check": check})));
    assert_eq!(r.call(Method::GET, uri, None, [10, 0, 0, 9], None).await.0, StatusCode::UNAUTHORIZED, "signed out");
}
