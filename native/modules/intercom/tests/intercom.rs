#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! Intercom's data and routes on a real database and the real module trait: channels and members, the production label, the log, phones and their
//! credentials. The caller is named by a header (`x-user`, `x-perms`) because the accounts live in the server, not in this crate.

use std::collections::BTreeSet;
use std::sync::Arc;

use axum::body::Body;
use axum::http::request::Parts;
use axum::http::{Method, Request, StatusCode};
use axum::response::Response;
use http_body_util::BodyExt;
use relay_core::access::Caller;
use relay_core::future::BoxFuture;
use relay_core::testkit::Store;
use relay_core::{Authorizer, Host, Module, SettingsStore, Shutdown};
use relay_module_intercom::{devices, settings, store, Intercom};
use serde_json::{json, Value};
use sqlx::sqlite::SqlitePoolOptions;
use sqlx::SqlitePool;
use tower::ServiceExt;

struct Accounts;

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
        Box::pin(async move { permission == "intercom.use" && user_id != 3 })
    }
    fn people(&self) -> BoxFuture<'_, Option<Vec<Value>>> {
        Box::pin(async { Some(vec![json!({"id": 1, "name": "Ada Admin", "username": "ada"}), json!({"id": 2, "name": "Ben Member", "username": "ben"}), json!({"id": 3, "name": "Cy Other", "username": "cy"})]) })
    }
}

const ADMIN: &str = "intercom.view,intercom.manage,intercom.use,intercom.live";
const MEMBER: &str = "intercom.use";

struct Rig {
    host: Host,
    module: Arc<Intercom>,
    pool: SqlitePool,
    store: Arc<Store>,
}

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
    let host = Host::new(Shutdown::new()).with_store(std::sync::Arc::clone(&store) as _);
    host.set_authorizer(Arc::new(Accounts));
    host.provide("core", relay_core::screens::DB, Arc::new(pool.clone()));
    let module = Arc::new(Intercom::new());
    module.attach(&host);
    module.start(host.clone(), json!({})).await.expect("start");
    Rig { host, module, pool, store }
}

impl Rig {
    async fn call(&self, method: Method, uri: &str, who: Option<(&str, &str)>, body: Option<Value>) -> (StatusCode, Value) {
        let mut req = Request::builder().method(method).uri(uri).header("content-type", "application/json").header("user-agent", "Mozilla/5.0 (iPhone)");
        if let Some((id, perms)) = who {
            req = req.header("x-user", id).header("x-perms", perms);
        }
        let req = req.body(body.map_or_else(Body::empty, |b| Body::from(b.to_string()))).unwrap();
        let res = self.module.routes().oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    async fn admin(&self, method: Method, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
        self.call(method, uri, Some(("1", ADMIN)), body).await
    }
}

#[tokio::test]
async fn no_exported_cell_starts_a_formula_quoted_or_not() {
    let r = rig().await;
    let mut names = Vec::new();
    for start in ["=", "+", "-", "@"] {
        for inside in ["", ",", "\"", "\n"] {
            names.push(format!("{start}a{inside}b"));
        }
    }
    for name in &names {
        store::note(&r.pool, "test", None, None, None, &json!({})).await.unwrap();
        sqlx::query("update users set name = ? where id = 1").bind(name).execute(&r.pool).await.unwrap();
        sqlx::query("update intercom_events set user_id = 1 where id = (select max(id) from intercom_events)").execute(&r.pool).await.unwrap();
        let req = Request::builder().uri("/api/admin/intercom/events.csv?hours=24").header("x-user", "1").header("x-perms", ADMIN).body(Body::empty()).unwrap();
        let body = r.module.routes().oneshot(req).await.unwrap().into_body().collect().await.unwrap().to_bytes();
        let cells = cells(&String::from_utf8_lossy(&body));
        assert!(cells.iter().any(|c| c.ends_with(name.as_str())), "{name:?} is in the export");
        assert!(cells.iter().all(|c| !c.starts_with(['=', '+', '-', '@'])), "{cells:?}");
    }
}

/// Every cell of a CSV, unquoted, as a spreadsheet reads it.
fn cells(text: &str) -> Vec<String> {
    let (mut out, mut cell, mut quoted) = (Vec::new(), String::new(), false);
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                cell.push('"');
                chars.next();
            }
            '"' => quoted = !quoted,
            ',' | '\n' | '\r' if !quoted => out.push(std::mem::take(&mut cell)),
            c => cell.push(c),
        }
    }
    out.push(cell);
    out
}

#[tokio::test]
async fn the_kind_filter_looks_past_the_cut_and_a_cut_list_says_so() {
    let r = rig().await;
    store::note(&r.pool, "signed_in", None, None, None, &json!({})).await.unwrap();
    for _ in 0..501 {
        store::note(&r.pool, "noise", None, None, None, &json!({})).await.unwrap();
    }
    let (_, all) = r.admin(Method::GET, "/api/admin/intercom/events?hours=24", None).await;
    assert_eq!((all["events"].as_array().unwrap().len(), all["more"].clone()), (500, json!(true)));
    let (_, some) = r.admin(Method::GET, "/api/admin/intercom/events?hours=24&kind=signed", None).await;
    assert_eq!((some["events"].as_array().unwrap().len(), some["more"].clone()), (1, json!(false)), "{some}");
}

#[tokio::test]
async fn the_tables_are_pythons_and_recorded_once() {
    let r = rig().await;
    let versions: Vec<String> = sqlx::query_scalar("select version from schema_migrations where namespace = 'intercom' order by version").fetch_all(&r.pool).await.unwrap();
    assert_eq!(versions, ["0001_intercom", "0002_device_lookup", "0003_channel_version", "0004_watchdog", "0005_core_device", "0006_browser_session", "0007_panels"]);
    store::migrate(&r.pool).await.expect("a second run changes nothing");
    let n: i64 = sqlx::query_scalar("select count(*) from schema_migrations where namespace = 'intercom'").fetch_one(&r.pool).await.unwrap();
    assert_eq!(n, 7);
}

#[tokio::test]
async fn routes_need_the_permission_they_name() {
    let r = rig().await;
    assert_eq!(r.call(Method::GET, "/api/admin/intercom/channels", None, None).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(r.call(Method::GET, "/api/admin/intercom/channels", Some(("2", MEMBER)), None).await.0, StatusCode::FORBIDDEN);
    assert_eq!(r.call(Method::GET, "/api/admin/intercom/events", Some(("2", MEMBER)), None).await.0, StatusCode::FORBIDDEN);
    assert_eq!(r.call(Method::POST, "/intercom/api/phones", Some(("2", "intercom.view")), Some(json!({}))).await.0, StatusCode::FORBIDDEN);
    assert_eq!(r.admin(Method::GET, "/api/admin/intercom/channels", None).await, (StatusCode::OK, json!({"channels": []})));
}

#[tokio::test]
async fn a_channel_is_made_edited_ordered_and_removed() {
    let r = rig().await;
    let (code, made) = r.admin(Method::POST, "/api/admin/intercom/channels", Some(json!({"name": "  Main   stage ", "colour": "#fff"}))).await;
    assert_eq!(code, StatusCode::OK);
    let main = &made["channel"];
    assert_eq!((main["name"].clone(), main["mode"].clone(), main["max_talkers"].clone(), main["latch_seconds"].clone(), main["version"].clone()), (json!("Main stage"), json!("party"), json!(8), json!(60), json!(1)));

    let (code, body) = r.admin(Method::POST, "/api/admin/intercom/channels", Some(json!({"name": "Main stage"}))).await;
    assert_eq!((code, body["error"].clone()), (StatusCode::CONFLICT, json!("A channel with that name already exists.")));
    let (_, queue) = r.admin(Method::POST, "/api/admin/intercom/channels", Some(json!({"name": "Queue", "mode": "queue"}))).await;
    assert_eq!(queue["channel"]["max_talkers"], 1, "one at a time defaults to one talker");
    for (form, sentence) in [
        (json!({"name": ""}), "Give the channel a name."),
        (json!({"name": "X", "mode": "loud"}), "Pick Pre-empt, Party line or One at a time."),
        (json!({"name": "X", "max_talkers": 17}), "Talkers must be a whole number from 1 to 16."),
        (json!({"name": "X", "max_talkers": true}), "Talkers must be a whole number from 1 to 16."),
        (json!({"name": "X", "latch_seconds": -1}), "Latch limit must be a whole number from 0 to 86400."),
    ] {
        let (code, body) = r.admin(Method::POST, "/api/admin/intercom/channels", Some(form)).await;
        assert_eq!((code, body["error"].clone()), (StatusCode::BAD_REQUEST, json!(sentence)));
    }

    let id = main["id"].as_i64().unwrap();
    let uri = format!("/api/admin/intercom/channels/{id}");
    let save = json!({"version": 1, "name": "Main", "colour": "", "mode": "preempt", "max_talkers": 2, "latch_seconds": 0,
                      "members": [{"user_id": 1, "can_talk": true, "can_listen": true, "priority": 2}, {"user_id": 2, "can_talk": false, "can_listen": true}]});
    let (code, saved) = r.admin(Method::PUT, &uri, Some(save.clone())).await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!((saved["channel"]["version"].clone(), saved["channel"]["name"].clone()), (json!(2), json!("Main")));
    let members = saved["channel"]["members"].as_array().unwrap();
    assert_eq!(members.iter().map(|m| (m["user_id"].as_i64().unwrap(), m["priority"].as_i64().unwrap())).collect::<Vec<_>>(), [(1, 2), (2, 5)]);

    let (code, body) = r.admin(Method::PUT, &uri, Some(save)).await;
    assert_eq!((code, body["error"].clone()), (StatusCode::CONFLICT, json!("This channel was changed by someone else. Reload it and try again.")), "a second save from the old copy is refused");
    let nobody = json!({"version": 2, "name": "Main", "mode": "preempt", "max_talkers": 2, "latch_seconds": 0, "members": [{"user_id": 1, "can_talk": false, "can_listen": false}]});
    let (code, body) = r.admin(Method::PUT, &uri, Some(nobody)).await;
    assert_eq!((code, body["error"].clone()), (StatusCode::BAD_REQUEST, json!("A member must be able to talk or listen. Remove them instead.")));
    let ghost = json!({"version": 2, "name": "Main", "mode": "preempt", "max_talkers": 2, "latch_seconds": 0, "members": [{"user_id": 99, "can_talk": true, "can_listen": true}]});
    assert_eq!(r.admin(Method::PUT, &uri, Some(ghost)).await.0, StatusCode::CONFLICT, "a member who does not exist");
    let (_, again) = r.admin(Method::GET, &uri, None).await;
    assert_eq!(again["channel"]["version"], 2, "a refused save changes nothing");
    assert_eq!(again["channel"]["members"].as_array().unwrap().len(), 2);

    let (_, table) = r.admin(Method::GET, "/api/admin/intercom/channels", None).await;
    assert_eq!(table["channels"].as_array().unwrap().iter().map(|c| (c["name"].as_str().unwrap().to_owned(), c["members"].as_i64().unwrap())).collect::<Vec<_>>(), [("Main".to_owned(), 2), ("Queue".to_owned(), 0)]);

    let queue_id = queue["channel"]["id"].as_i64().unwrap();
    assert_eq!(r.admin(Method::POST, "/api/admin/intercom/channels/reorder", Some(json!({"ids": [id]}))).await.0, StatusCode::CONFLICT, "every channel, once");
    assert_eq!(r.admin(Method::POST, "/api/admin/intercom/channels/reorder", Some(json!({"ids": [id, id]}))).await.0, StatusCode::CONFLICT);
    assert_eq!(r.admin(Method::POST, "/api/admin/intercom/channels/reorder", Some(json!({"ids": [queue_id, id]}))).await.0, StatusCode::OK);
    let (_, table) = r.admin(Method::GET, "/api/admin/intercom/channels", None).await;
    assert_eq!(table["channels"][0]["name"], "Queue");

    assert_eq!(r.admin(Method::DELETE, &uri, None).await, (StatusCode::OK, json!({"ok": true})));
    assert_eq!(r.admin(Method::DELETE, &uri, None).await.0, StatusCode::NOT_FOUND);
    assert_eq!(r.admin(Method::GET, &uri, None).await.0, StatusCode::NOT_FOUND);
    let left: i64 = sqlx::query_scalar("select count(*) from intercom_channel_members").fetch_one(&r.pool).await.unwrap();
    assert_eq!(left, 0, "a channel's members go with it");
}

#[tokio::test]
async fn the_log_records_changes_and_exports_safely() {
    let r = rig().await;
    r.admin(Method::POST, "/api/admin/intercom/channels", Some(json!({"name": "=cmd|' /C calc'!A0"}))).await;
    r.admin(Method::PUT, "/api/admin/intercom/production", Some(json!({"label": "Sunday 9:00"}))).await;
    let (_, log) = r.admin(Method::GET, "/api/admin/intercom/events?hours=24", None).await;
    assert_eq!(log["hours"], 24);
    let kinds: Vec<&str> = log["events"].as_array().unwrap().iter().map(|e| e["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["production_label", "channel_created", "server_restart"], "newest first, after the start");
    assert_eq!(log["events"][0]["actor"], "Ada Admin");
    let (_, only) = r.admin(Method::GET, "/api/admin/intercom/events?kind=channel", None).await;
    assert_eq!(only["events"].as_array().unwrap().len(), 1);
    let (_, odd) = r.admin(Method::GET, "/api/admin/intercom/events?hours=5", None).await;
    assert_eq!(odd["hours"], 24, "an hour count that is not offered is a day");

    let req = Request::builder().uri("/api/admin/intercom/events.csv").header("x-user", "1").header("x-perms", ADMIN).body(Body::empty()).unwrap();
    let res = r.module.routes().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(res.headers()["content-type"], "text/csv; charset=utf-8");
    assert!(res.headers()["content-disposition"].to_str().unwrap().starts_with("attachment; filename=\"intercom-log-"));
    let text = String::from_utf8(res.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap();
    assert!(text.starts_with("\u{feff}time (UTC),event,person,phone,channel,by,detail\r\n"));
    assert!(text.contains("'=cmd|' /C calc'!A0"), "a name that starts with = is not a formula: {text}");
    assert!(text.contains(",Ada Admin,\"{\"\"name\"\":\"\"=cmd|' /C calc'!A0\"\"}\"\r\n"), "a detail is JSON in a quoted cell: {text}");
}

#[tokio::test]
async fn the_label_is_squeezed_and_kept() {
    let r = rig().await;
    assert_eq!(r.admin(Method::GET, "/api/admin/intercom/production", None).await.1["label"], "");
    let (_, set) = r.admin(Method::PUT, "/api/admin/intercom/production", Some(json!({"label": format!("  Sunday   {}", "x".repeat(100))}))).await;
    assert_eq!(set["label"].as_str().unwrap().chars().count(), 80);
    assert!(set["label"].as_str().unwrap().starts_with("Sunday x"));
    assert_eq!(r.call(Method::PUT, "/api/admin/intercom/production", Some(("2", "intercom.view")), Some(json!({"label": "x"}))).await.0, StatusCode::FORBIDDEN);
    assert_eq!(r.call(Method::GET, "/api/admin/intercom/production", Some(("2", "intercom.view")), None).await.0, StatusCode::OK);
}

#[tokio::test]
async fn a_phone_signs_in_rotates_and_is_signed_out() {
    let r = rig().await;
    let (code, body) = r.call(Method::POST, "/intercom/api/phones", Some(("2", MEMBER)), Some(json!({"name": "", "platform": "ios"}))).await;
    assert_eq!(code, StatusCode::OK);
    let credential = body["credential"].as_str().unwrap().to_owned();
    assert_eq!((credential.len(), body["phone"]["name"].clone()), (43, json!("iPhone")), "a name from the user agent");
    let stored: String = sqlx::query_scalar("select credential_hash from intercom_devices").fetch_one(&r.pool).await.unwrap();
    assert_eq!(stored, devices::hash(&credential));
    assert_ne!(stored, credential, "only the hash is kept");
    assert_eq!(devices::hash("abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    let core: i64 = sqlx::query_scalar("select count(*) from devices where user_id = 2").fetch_one(&r.pool).await.unwrap();
    assert_eq!(core, 1, "the credential is a part of a core device");

    let (_, mine) = r.call(Method::GET, "/intercom/api/my-phones", Some(("2", MEMBER)), None).await;
    assert_eq!(mine["phones"].as_array().unwrap().len(), 1);
    assert_eq!(mine["phones"][0]["status"], "Idle");
    assert!(!mine.to_string().contains(&credential) && !mine.to_string().contains(&stored), "no credential or hash leaves the module");
    let (_, theirs) = r.call(Method::GET, "/intercom/api/my-phones", Some(("1", MEMBER)), None).await;
    assert_eq!(theirs["phones"], json!([]), "a person sees only their own phones");

    // A connect with the credential: no new one until it is due.
    let ok = devices::authenticate(&r.pool, &json!(credential)).await.unwrap().expect("valid");
    assert_eq!((ok.user_id, ok.fresh.clone()), (2, None));
    assert!(devices::authenticate(&r.pool, &json!("short")).await.unwrap().is_none());
    assert!(devices::authenticate(&r.pool, &json!(12345)).await.unwrap().is_none());
    assert!(devices::authenticate(&r.pool, &json!("x".repeat(43))).await.unwrap().is_none(), "unknown");

    // Due: it rotates, the old credential still works for ten minutes and is replaced again.
    sqlx::query("update intercom_devices set rotates_at = '2000-01-01T00:00:00Z'").execute(&r.pool).await.unwrap();
    let rotated = devices::authenticate(&r.pool, &json!(credential)).await.unwrap().expect("valid").fresh.expect("a new credential");
    assert_ne!(rotated, credential);
    assert!(devices::authenticate(&r.pool, &json!(&rotated)).await.unwrap().is_some_and(|a| a.fresh.is_none()));
    let replayed = devices::authenticate(&r.pool, &json!(credential)).await.unwrap().expect("a reply that never arrived does not lock the phone out");
    assert!(replayed.fresh.is_some());
    sqlx::query("update intercom_devices set previous_valid_until = '2000-01-01T00:00:00Z'").execute(&r.pool).await.unwrap();
    assert!(devices::authenticate(&r.pool, &json!(credential)).await.unwrap().is_none(), "past the grace the old credential is dead");

    // Unused for 30 days it expires, and says so in the log.
    let live = replayed.fresh.unwrap();
    sqlx::query("update intercom_devices set last_seen_at = '2000-01-01T00:00:00Z'").execute(&r.pool).await.unwrap();
    assert!(devices::authenticate(&r.pool, &json!(live)).await.unwrap().is_none());
    let kinds: Vec<String> = sqlx::query_scalar("select kind from intercom_events order by id").fetch_all(&r.pool).await.unwrap();
    assert_eq!(kinds, ["server_restart", "device_signed_in", "device_rotated", "device_rotated", "device_expired"]);
}

#[tokio::test]
async fn a_turned_off_account_cannot_connect_and_signing_out_ends_a_phone() {
    let r = rig().await;
    let (_, a) = r.call(Method::POST, "/intercom/api/phones", Some(("2", MEMBER)), Some(json!({"name": "Ben's phone"}))).await;
    let (_, b) = r.call(Method::POST, "/intercom/api/phones", Some(("3", MEMBER)), Some(json!({}))).await;
    let (a_cred, b_cred) = (a["credential"].as_str().unwrap().to_owned(), b["credential"].as_str().unwrap().to_owned());
    sqlx::query("update users set disabled = 1 where id = 3").execute(&r.pool).await.unwrap();
    assert!(devices::authenticate(&r.pool, &json!(b_cred)).await.unwrap().is_none());
    assert!(devices::authenticate(&r.pool, &json!(a_cred)).await.unwrap().is_some());

    let id = a["phone"]["id"].as_i64().unwrap();
    assert_eq!(r.call(Method::POST, &format!("/intercom/api/my-phones/{id}/rename"), Some(("2", MEMBER)), Some(json!({"name": "  "}))).await.1["error"], "Give the phone a name.");
    assert_eq!(r.call(Method::POST, &format!("/intercom/api/my-phones/{id}/rename"), Some(("1", MEMBER)), Some(json!({"name": "Mine now"}))).await.0, StatusCode::NOT_FOUND, "not their phone");
    assert_eq!(r.call(Method::POST, &format!("/intercom/api/my-phones/{id}/rename"), Some(("2", MEMBER)), Some(json!({"name": "Booth"}))).await.0, StatusCode::OK);
    assert_eq!(r.call(Method::DELETE, &format!("/intercom/api/my-phones/{id}"), Some(("1", MEMBER)), None).await.0, StatusCode::NOT_FOUND);
    let (_, all) = r.admin(Method::GET, "/api/admin/intercom/phones", None).await;
    assert_eq!(all["phones"].as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap()).collect::<Vec<_>>().len(), 2);
    assert_eq!(r.call(Method::DELETE, &format!("/intercom/api/my-phones/{id}"), Some(("2", MEMBER)), None).await.0, StatusCode::OK);
    assert!(devices::authenticate(&r.pool, &json!(a_cred)).await.unwrap().is_none(), "signed out");
    assert_eq!(r.call(Method::DELETE, &format!("/intercom/api/my-phones/{id}"), Some(("2", MEMBER)), None).await.0, StatusCode::NOT_FOUND, "only once");

    assert_eq!(r.admin(Method::POST, "/api/admin/intercom/phones/signout-all", None).await.1, json!({"signed_out": 1}));
    assert_eq!(r.admin(Method::POST, "/api/admin/intercom/phones/signout-all", None).await.1, json!({"signed_out": 0}));
    let (_, none) = r.admin(Method::GET, "/api/admin/intercom/phones", None).await;
    assert_eq!(none["phones"], json!([]));
}

#[tokio::test]
async fn forgetting_a_core_device_signs_the_phone_out_and_the_list_describes_it() {
    let r = rig().await;
    let (_, made) = r.call(Method::POST, "/intercom/api/phones", Some(("2", MEMBER)), Some(json!({}))).await;
    let core: i64 = sqlx::query_scalar("select device_id from intercom_devices").fetch_one(&r.pool).await.unwrap();
    let said = devices::describe_core(&r.pool, core).await.unwrap();
    assert_eq!(said.len(), 1);
    assert!(said[0].starts_with("Signed in to the intercom, last heard 20"), "{said:?}");
    assert_eq!(devices::revoke_core(&r.pool, core).await.unwrap().len(), 1);
    assert!(devices::describe_core(&r.pool, core).await.unwrap().is_empty());
    assert!(devices::authenticate(&r.pool, &made["credential"]).await.unwrap().is_none());
    // The same phone signing in again reuses its core device.
    r.call(Method::POST, "/intercom/api/phones", Some(("2", MEMBER)), Some(json!({}))).await;
    let n: i64 = sqlx::query_scalar("select count(*) from devices where user_id = 2").fetch_one(&r.pool).await.unwrap();
    assert_eq!(n, 1);
}

#[tokio::test]
async fn what_a_phone_may_use_is_its_channels_with_its_own_choices() {
    let r = rig().await;
    let (_, ch) = r.admin(Method::POST, "/api/admin/intercom/channels", Some(json!({"name": "Main"}))).await;
    let id = ch["channel"]["id"].as_i64().unwrap();
    let save = json!({"version": 1, "name": "Main", "mode": "party", "max_talkers": 8, "latch_seconds": 60, "members": [{"user_id": 2, "can_talk": true, "can_listen": true, "priority": 3}]});
    r.admin(Method::PUT, &format!("/api/admin/intercom/channels/{id}"), Some(save)).await;
    assert_eq!(devices::set_choice(&r.pool, 3, id, true, true, &json!(50)).await.unwrap_err().status, 403);
    assert_eq!(devices::set_choice(&r.pool, 2, id, true, false, &json!(101)).await.unwrap_err().text, "Volume is a whole number from 0 to 100.");
    assert_eq!(devices::set_choice(&r.pool, 2, id, true, false, &json!(true)).await.unwrap_err().status, 400);
    devices::set_choice(&r.pool, 2, id, true, false, &json!(40)).await.unwrap();
    let config = devices::phone_config(&r.pool, 2).await.unwrap();
    assert_eq!((config[0]["priority"].clone(), config[0]["talk_selected"].clone(), config[0]["listen_selected"].clone(), config[0]["volume"].clone()), (json!(3), json!(1), json!(0), json!(40)));
    assert!(devices::phone_config(&r.pool, 1).await.unwrap().is_empty());
    let gear = store::gear_list(&r.pool).await.unwrap();
    assert_eq!(gear["channels"][0]["items"][0], json!({"key": format!("ch{id}"), "kind": "talk", "direction": "source", "number": id, "gear_name": "Main"}));
    // Taking the member off the channel forgets their choice.
    let off = json!({"version": 2, "name": "Main", "mode": "party", "max_talkers": 8, "latch_seconds": 60, "members": []});
    r.admin(Method::PUT, &format!("/api/admin/intercom/channels/{id}"), Some(off)).await;
    let choices: i64 = sqlx::query_scalar("select count(*) from intercom_user_choices").fetch_one(&r.pool).await.unwrap();
    assert_eq!(choices, 0);
}

#[tokio::test]
async fn the_people_search_lists_accounts_that_may_use_the_intercom() {
    let r = rig().await;
    let (_, all) = r.admin(Method::GET, "/api/admin/intercom/people", None).await;
    assert_eq!(all["people"].as_array().unwrap().iter().map(|p| p["id"].as_i64().unwrap()).collect::<Vec<_>>(), [1, 2], "Cy may not use it");
    let (_, one) = r.admin(Method::GET, "/api/admin/intercom/people?q=BEN", None).await;
    assert_eq!(one["people"], json!([{"id": 2, "name": "Ben Member", "username": "ben"}]));
}

#[tokio::test]
async fn thresholds_save_and_bad_values_go_back_to_their_defaults() {
    let r = rig().await;
    assert_eq!(r.call(Method::PUT, "/api/admin/intercom/health/thresholds", Some(("2", "intercom.view")), Some(json!({}))).await.0, StatusCode::FORBIDDEN);
    let (code, body) = r.admin(Method::PUT, "/api/admin/intercom/health/thresholds", Some(json!({"thresholds": {"lag_warn_ms": 80, "loss_warn_pct": 0.5, "jitter_warn_ms": 5000, "rss_warn_mb": "big", "lag_error_s": true}}))).await;
    assert_eq!(code, StatusCode::OK);
    let t = &body["thresholds"];
    assert_eq!((t["lag_warn_ms"].clone(), t["loss_warn_pct"].clone(), t["jitter_warn_ms"].clone(), t["rss_warn_mb"].clone(), t["lag_error_s"].clone()), (json!(80), json!(0.5), json!(30), json!(1024), json!(15)));
    assert_eq!(r.store.read("intercom").unwrap()["thresholds"]["lag_warn_ms"], 80, "saved in config.json");
    let kinds: Vec<String> = sqlx::query_scalar("select kind from intercom_events").fetch_all(&r.pool).await.unwrap();
    assert_eq!(kinds, ["server_restart", "thresholds_changed"]);
}

#[test]
fn settings_are_cleaned_the_way_python_cleans_them() {
    let c = settings::clean(&json!({"binary_path": "  /opt/livekit  ", "node_ip": "10.0.0.5", "log_days": 400, "thresholds": {"lag_warn_ms": 60.0}}));
    assert_eq!((c["binary_path"].clone(), c["log_days"].clone(), c["thresholds"]["lag_warn_ms"].clone()), (json!("/opt/livekit"), json!(30), json!(60)));
    assert_eq!(settings::clean(&json!({"log_days": 365}))["log_days"], 365);
    assert_eq!(settings::clean(&json!({"log_days": true}))["log_days"], 30);
    assert_eq!(settings::clean(&json!({"log_days": 7.5}))["log_days"], 30);
    assert_eq!(settings::clean(&json!("nonsense")), settings::clean(&json!({})));
    assert_eq!(settings::clean(&json!({"node_ip": "x".repeat(100)}))["node_ip"].as_str().unwrap().len(), 64);
    assert_eq!(settings::defaults()["thresholds"], json!({}));
    assert_eq!(settings::clean(&json!({}))["thresholds"].as_object().unwrap().len(), 14);
}

#[tokio::test]
async fn the_log_is_pruned_past_its_retention() {
    // A database of its own: a started module prunes in the background, which would race the rows put in here.
    let pool = SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.expect("database");
    sqlx::raw_sql(include_str!("../../../relay-auth/schema.sql")).execute(&pool).await.expect("core tables");
    store::migrate(&pool).await.expect("tables");
    sqlx::query("insert into intercom_events (at, kind) values ('2000-01-01T00:00:00Z', 'old'), (strftime('%Y-%m-%dT%H:%M:%SZ', 'now', '-29 days'), 'recent'), (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'), 'new')").execute(&pool).await.unwrap();
    assert_eq!(store::prune_events(&pool, 30).await.unwrap(), 1);
    assert_eq!(store::prune_events(&pool, 7).await.unwrap(), 1, "a shorter retention takes more");
    let kinds: Vec<String> = sqlx::query_scalar("select kind from intercom_events").fetch_all(&pool).await.unwrap();
    assert_eq!(kinds, ["new"]);
}

#[tokio::test]
async fn a_module_that_is_off_has_no_database_and_says_so() {
    let module = Intercom::new();
    let host = Host::new(Shutdown::new());
    host.set_authorizer(Arc::new(Accounts));
    module.attach(&host);
    let req = Request::builder().uri("/api/admin/intercom/channels").header("x-user", "1").header("x-perms", ADMIN).body(Body::empty()).unwrap();
    let res = module.routes().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn core_is_offered_one_talk_channel_per_channel_as_they_change() {
    let r = rig().await;
    let offered = |r: &Rig| {
        let feed = r.host.using::<relay_core::caps::GearFeed>("gear.intercom").expect("offered while on");
        let got = (feed.0)().expect("read at start");
        got["channels"][0]["items"].as_array().unwrap().iter().map(|c| c["gear_name"].as_str().unwrap().to_owned()).collect::<Vec<_>>()
    };
    assert!(offered(&r).is_empty());
    let (_, made) = r.admin(Method::POST, "/api/admin/intercom/channels", Some(json!({"name": "Stage"}))).await;
    r.admin(Method::POST, "/api/admin/intercom/channels", Some(json!({"name": "Booth"}))).await;
    assert_eq!(offered(&r), ["Stage", "Booth"]);
    let id = made["channel"]["id"].as_i64().unwrap();
    let save = json!({"version": 1, "name": "Main stage", "colour": "", "mode": "party", "max_talkers": 8, "latch_seconds": 60, "members": []});
    assert_eq!(r.admin(Method::PUT, &format!("/api/admin/intercom/channels/{id}"), Some(save)).await.0, StatusCode::OK);
    assert_eq!(offered(&r), ["Main stage", "Booth"]);
    r.admin(Method::DELETE, &format!("/api/admin/intercom/channels/{id}"), None).await;
    assert_eq!(offered(&r), ["Booth"]);
}

#[tokio::test]
async fn saving_thresholds_answers_the_whole_health_view_and_a_body_with_none_is_refused() {
    let r = rig().await;
    let put = |body: Value| r.admin(Method::PUT, "/api/admin/intercom/health/thresholds", Some(body));
    let (_, before) = r.admin(Method::GET, "/api/admin/intercom/health", None).await;
    let (code, after) = put(json!({"thresholds": {"lag_warn_ms": 90}})).await;
    assert_eq!(code, StatusCode::OK, "{after}");
    let keys = |v: &Value| v.as_object().unwrap().keys().cloned().collect::<Vec<_>>();
    assert_eq!(keys(&after), keys(&before), "the page redraws its form from this");
    for body in [json!({}), json!({"lag_warn_ms": 1}), json!({"thresholds": {"nonsense": 1}})] {
        assert_eq!(put(body.clone()).await.0, StatusCode::BAD_REQUEST, "{body}");
    }
    assert_eq!(r.store.read("intercom").unwrap()["thresholds"]["lag_warn_ms"], 90, "a refused save resets nothing");
}

/// Audit test 24: thresholds are saved into the settings as they are then, so what else was saved meanwhile is kept.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_saves_at_once_both_stick() {
    let r = std::sync::Arc::new(rig().await);
    let page = std::sync::Arc::clone(&r);
    let saving = async move { page.admin(Method::PUT, "/api/admin/intercom/health/thresholds", Some(serde_json::json!({"thresholds": {"lag_warn_ms": 80}}))).await.0 };
    let code = r.store.meanwhile("intercom", |v| v["elsewhere"] = serde_json::json!(true), saving).await;
    assert_eq!(code, Some(StatusCode::OK));
    let saved = r.store.get("intercom");
    assert_eq!((&saved["elsewhere"], &saved["thresholds"]["lag_warn_ms"]), (&serde_json::json!(true), &serde_json::json!(80)), "{saved}");
}

/// TEST-05: a save the store refused is never answered as saved, and changes nothing.
#[tokio::test]
async fn a_refused_save_is_not_reported_as_saved() {
    let r = rig().await;
    let before = r.store.all();
    r.store.refuse_next_write();
    let (code, said) = r.admin(Method::PUT, "/api/admin/intercom/health/thresholds", Some(serde_json::json!({"thresholds": {"lag_warn_ms": 80}}))).await;
    r.store.assert_refused(&before, code, &said);
}
