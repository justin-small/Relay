//! Crew's routes (`routes.py`): the settings, people and roles, check-in and Wi-Fi devices. Mounted by the registry, so every one answers 404 while the module
//! is off. A route gated with [`gate`] answers 401 or 403 before its handler runs.

use axum::extract::{Path, Request, State};
use axum::http::request::Parts;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use relay_core::access::{Caller, Peer};
use relay_core::caps::{DirectoryCap, PlanLink, DIRECTORY, PLAN_LINK};
use relay_core::gate::gate;
use serde_json::{json, Value};
use sqlx::SqlitePool;

use crate::store::{self, Invalid};
use crate::web::{detail, object};
use crate::{checkin, devices, settings, Ctx, KEY};

fn pool(ctx: &Ctx) -> Result<SqlitePool, Response> {
    ctx.pool.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone().ok_or_else(|| detail(503, "The user database is not available."))
}

fn fail(e: Invalid) -> Response {
    detail(e.status, &e.text)
}

fn current_settings(ctx: &Ctx) -> Value {
    settings::clean(&ctx.host.settings(KEY).unwrap_or(Value::Null))
}

async fn me(ctx: &Ctx, parts: &Parts) -> Result<Caller, Response> {
    ctx.host.caller(parts).await.ok_or_else(|| detail(401, "Sign in required"))
}

/// A team or position's current name, from the directory when it knows the ref, else the saved one.
async fn namer(ctx: &Ctx) -> Box<dyn Fn(&str, &str) -> String + Send + Sync> {
    match ctx.host.using::<DirectoryCap>(DIRECTORY) {
        Some(cap) => {
            cap.0.refresh().await;
            Box::new(move |reference: &str, saved: &str| cap.0.describe(reference, saved).name)
        }
        None => Box::new(|_: &str, saved: &str| saved.to_owned()),
    }
}

/// Which plan an arrival is for: the followed plans joined, or with none the day.
async fn plan_key(ctx: &Ctx, pool: &SqlitePool) -> Result<String, Response> {
    let mut ids: Vec<String> = ctx
        .host
        .using::<PlanLink>(PLAN_LINK)
        .map(|link| (link.tracks)().iter().filter_map(|t| t.plan.as_ref()).filter_map(|p| p["id"].as_str().map(str::to_owned).or_else(|| p["id"].as_i64().map(|n| n.to_string()))).collect())
        .unwrap_or_default();
    if ids.is_empty() {
        let day: String = sqlx::query_scalar("select strftime('%Y-%m-%d', 'now', 'localtime')").fetch_one(pool).await.map_err(|e| fail(e.into()))?;
        return Ok(format!("day:{day}"));
    }
    ids.sort();
    Ok(ids.join("|"))
}

fn now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

fn peer_ip(parts: &Parts) -> String {
    parts.extensions.get::<Peer>().map(|p| p.0.to_string()).unwrap_or_default()
}

fn user_agent(parts: &Parts) -> String {
    parts.headers.get("user-agent").and_then(|v| v.to_str().ok()).unwrap_or("").to_owned()
}

fn int_id(v: &Value) -> Option<i64> {
    v.as_i64().filter(|_| !v.is_boolean())
}

pub fn router(ctx: Ctx) -> Router {
    let h = ctx.host.clone();
    let view = |r| gate(&h, "crew.view", r);
    let manage = |r| gate(&h, "crew.manage", r);
    let checkin_gate = |r| gate(&h, "crew.checkin", r);
    Router::new()
        .route("/api/admin/crew", view(get(admin_get)).merge(manage(post(admin_save))))
        .route("/api/admin/crew/people", view(get(people_get)))
        .route("/api/admin/crew/people/{user_id}/role", manage(put(people_role)))
        .route("/api/admin/crew/people/{user_id}/name", manage(post(people_name)))
        .route("/api/admin/crew/people/{user_id}/match", manage(delete(people_unlink)))
        .route("/crew/api/checkin", checkin_gate(get(checkin_state)).merge(checkin_gate(post(checkin_now))))
        .route("/crew/api/devices", checkin_gate(get(devices_get)).merge(checkin_gate(post(devices_add))))
        .route("/crew/api/devices/{device_id}", checkin_gate(delete(devices_remove)))
        .route("/api/admin/crew/devices", view(get(admin_devices)).merge(manage(post(admin_devices_add))))
        .route("/api/admin/crew/devices/{device_id}", manage(delete(admin_devices_remove)))
        .with_state(ctx)
}

// ------------------------------------------------------------------------------------------------------------ settings
async fn admin_get(State(ctx): State<Ctx>) -> Response {
    Json(current_settings(&ctx)).into_response()
}

async fn admin_save(State(ctx): State<Ctx>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    if !payload["name"].as_str().is_some_and(|n| !n.trim().is_empty()) {
        return detail(400, "Give the crew page a name.");
    }
    let Some(show) = payload["show_plan"].as_bool() else { return detail(400, "Choose whether the page shows the plan.") };
    let fence = match settings::clean_geofence(&payload["geofence"]) {
        Ok(f) => f.unwrap_or(Value::Null),
        Err(sentence) => return detail(400, sentence),
    };
    let saved = current_settings(&ctx);
    let hosts = if payload.get("embed_hosts").is_some() { payload["embed_hosts"].clone() } else { saved["embed_hosts"].clone() };
    if payload.get("embed_hosts").is_some() && !hosts.is_array() {
        return detail(400, "Give the allowed embed sites as a list.");
    }
    let clean = settings::clean(&json!({"name": payload["name"], "show_plan": show, "geofence": fence, "embed_hosts": hosts, "join_port": saved["join_port"]}));
    if let Err(e) = ctx.host.replace_settings(KEY, &clean) {
        return e.into_response();
    }
    ctx.host
        .note(&parts, "crew.change", "Changed the crew page's setup", "", Some(json!({"show_plan": clean["show_plan"], "geofence": !clean["geofence"].is_null()})))
        .await;
    Json(current_settings(&ctx)).into_response()
}

// -------------------------------------------------------------------------------------------------------------- people
async fn people_list(ctx: &Ctx) -> Result<Value, Response> {
    let pool = pool(ctx)?;
    let name = namer(ctx).await;
    let people = store::people_list(&pool, &*name).await.map_err(fail)?;
    Ok(json!({"people": people, "planning_center": ctx.host.using::<PlanLink>(PLAN_LINK).is_some()}))
}

async fn people_get(State(ctx): State<Ctx>) -> Response {
    match people_list(&ctx).await {
        Ok(v) => Json(v).into_response(),
        Err(r) => r,
    }
}

async fn people_role(State(ctx): State<Ctx>, Path(user_id): Path<i64>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let pool = match pool(&ctx) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let raw = match &payload["crew_role"] {
        Value::Null => None,
        Value::String(s) => Some(s.as_str()),
        _ => return detail(400, "A role is one line of text."),
    };
    let name = namer(&ctx).await;
    match store::set_role(&pool, user_id, raw, &*name).await {
        Ok(role) => {
            ctx.host.note(&parts, "crew.role", "Set a crew role", &user_id.to_string(), Some(json!({"crew_role": role}))).await;
            Json(json!({"crew_role": role})).into_response()
        }
        Err(e) => fail(e),
    }
}

/// Dismiss the spelling Planning Center suggested. Accepting it renames the account, which core's accounts do: it is not reachable from a module yet.
async fn people_name(State(ctx): State<Ctx>, Path(user_id): Path<i64>, req: Request) -> Response {
    let (_, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let pool = match pool(&ctx) {
        Ok(p) => p,
        Err(r) => return r,
    };
    match payload["action"].as_str() {
        Some("dismiss") => match store::dismiss_name(&pool, user_id).await {
            Ok(()) => Json(json!({"ok": true})).into_response(),
            Err(e) => fail(e),
        },
        Some("accept") => detail(501, "Accepting a spelling is not available in this server yet."),
        _ => detail(400, "Choose accept or dismiss."),
    }
}

async fn people_unlink(State(ctx): State<Ctx>, Path(user_id): Path<i64>, req: Request) -> Response {
    let (parts, _) = req.into_parts();
    let pool = match pool(&ctx) {
        Ok(p) => p,
        Err(r) => return r,
    };
    match store::unlink(&pool, user_id).await {
        Ok(()) => {
            ctx.host.note(&parts, "crew.unmatch", "Removed a Planning Center match", &user_id.to_string(), None).await;
            Json(json!({"ok": true})).into_response()
        }
        Err(e) => fail(e),
    }
}

// ------------------------------------------------------------------------------------------------------------- check-in
async fn my_checkin(ctx: &Ctx, pool: &SqlitePool, me: &Caller, parts: &Parts) -> Result<Value, Response> {
    let key = plan_key(ctx, pool).await?;
    let row = store::arrival(pool, me.id, &key).await.map_err(fail)?;
    let fence = current_settings(ctx)["geofence"].clone();
    Ok(json!({"arrived": row.is_some(), "ts": row.as_ref().map(|r| r.0), "method": row.map(|r| r.1).unwrap_or_default(),
              "lan": checkin::is_lan(&peer_ip(parts)), "geofence": !fence.is_null()}))
}

async fn checkin_state(State(ctx): State<Ctx>, req: Request) -> Response {
    let (parts, _) = req.into_parts();
    let (pool, who) = match (pool(&ctx), me(&ctx, &parts).await) {
        (Ok(p), Ok(w)) => (p, w),
        (Err(r), _) | (_, Err(r)) => return r,
    };
    my_checkin(&ctx, &pool, &who, &parts).await.map_or_else(|r| r, |v| Json(v).into_response())
}

async fn checkin_now(State(ctx): State<Ctx>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let (pool, who) = match (pool(&ctx), me(&ctx, &parts).await) {
        (Ok(p), Ok(w)) => (p, w),
        (Err(r), _) | (_, Err(r)) => return r,
    };
    let method = if checkin::is_lan(&peer_ip(&parts)) {
        "network"
    } else if checkin::inside(&current_settings(&ctx)["geofence"], &payload["lat"], &payload["lon"], &payload["accuracy"]) {
        "geofence"
    } else {
        return detail(403, "Relay cannot tell you are at the church.");
    };
    let key = match plan_key(&ctx, &pool).await {
        Ok(k) => k,
        Err(r) => return r,
    };
    if let Err(e) = store::arrive(&pool, who.id, &key, method, now()).await {
        return fail(e);
    }
    ctx.host.note(&parts, "crew.checkin", "Checked in at the church", "", Some(json!({"method": method}))).await;
    my_checkin(&ctx, &pool, &who, &parts).await.map_or_else(|r| r, |v| Json(v).into_response())
}

// ------------------------------------------------------------------------------------------------------------- devices
async fn my_devices(pool: &SqlitePool, who: &Caller) -> Result<Value, Response> {
    let mine: Vec<Value> = devices::mine(pool, who.id)
        .await
        .map_err(fail)?
        .into_iter()
        .map(|d| json!({"id": d["id"], "kind": d["kind"], "value": d["value"], "label": d["label"], "added_by": d["added_by"]}))
        .collect();
    // Wi-Fi check-in needs the UniFi module, which is not in this server: no phone is seen and the page offers the typed forms.
    Ok(json!({"devices": mine, "wifi": false, "this": null}))
}

async fn devices_get(State(ctx): State<Ctx>, req: Request) -> Response {
    let (parts, _) = req.into_parts();
    let (pool, who) = match (pool(&ctx), me(&ctx, &parts).await) {
        (Ok(p), Ok(w)) => (p, w),
        (Err(r), _) | (_, Err(r)) => return r,
    };
    my_devices(&pool, &who).await.map_or_else(|r| r, |v| Json(v).into_response())
}

async fn devices_add(State(ctx): State<Ctx>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let (pool, who) = match (pool(&ctx), me(&ctx, &parts).await) {
        (Ok(p), Ok(w)) => (p, w),
        (Err(r), _) | (_, Err(r)) => return r,
    };
    if let Err(e) = devices::add(&pool, who.id, &payload["kind"], &payload["value"], &payload["label"], "self", &user_agent(&parts)).await {
        return fail(e);
    }
    ctx.host.note(&parts, "crew.device_add", "Added a device for Wi-Fi check-in", "", Some(json!({"kind": payload["kind"]}))).await;
    my_devices(&pool, &who).await.map_or_else(|r| r, |v| Json(v).into_response())
}

async fn devices_remove(State(ctx): State<Ctx>, Path(device_id): Path<i64>, req: Request) -> Response {
    let (parts, _) = req.into_parts();
    let (pool, who) = match (pool(&ctx), me(&ctx, &parts).await) {
        (Ok(p), Ok(w)) => (p, w),
        (Err(r), _) | (_, Err(r)) => return r,
    };
    match devices::remove(&pool, device_id, Some(who.id)).await {
        Ok(true) => {}
        Ok(false) => return detail(404, "That device is not on your list."),
        Err(e) => return fail(e),
    }
    ctx.host.note(&parts, "crew.device_remove", "Removed a device from Wi-Fi check-in", "", None).await;
    my_devices(&pool, &who).await.map_or_else(|r| r, |v| Json(v).into_response())
}

async fn admin_devices_body(pool: &SqlitePool) -> Response {
    match devices::everyone(pool).await {
        Ok(d) => Json(json!({"devices": d, "wifi": false})).into_response(),
        Err(e) => fail(e),
    }
}

async fn admin_devices(State(ctx): State<Ctx>) -> Response {
    match pool(&ctx) {
        Ok(p) => admin_devices_body(&p).await,
        Err(r) => r,
    }
}

async fn admin_devices_add(State(ctx): State<Ctx>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let pool = match pool(&ctx) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let Some(uid) = int_id(&payload["user_id"]) else { return detail(400, "Pick a person.") };
    let known: Result<Option<i64>, _> = sqlx::query_scalar("select id from users where id = ?").bind(uid).fetch_optional(&pool).await;
    match known {
        Ok(Some(_)) => {}
        Ok(None) => return detail(400, "Pick a person."),
        Err(e) => return fail(e.into()),
    }
    match devices::add(&pool, uid, &payload["kind"], &payload["value"], &payload["label"], "admin", "").await {
        Ok(row) => ctx.host.note(&parts, "crew.device_add", "Added a device for Wi-Fi check-in", &uid.to_string(), Some(json!({"kind": row["kind"]}))).await,
        Err(e) => return fail(e),
    }
    admin_devices_body(&pool).await
}

async fn admin_devices_remove(State(ctx): State<Ctx>, Path(device_id): Path<i64>, req: Request) -> Response {
    let (parts, _) = req.into_parts();
    let pool = match pool(&ctx) {
        Ok(p) => p,
        Err(r) => return r,
    };
    match devices::remove(&pool, device_id, None).await {
        Ok(true) => {}
        Ok(false) => return detail(404, "No such device."),
        Err(e) => return fail(e),
    }
    ctx.host.note(&parts, "crew.device_remove", "Removed a device from Wi-Fi check-in", &device_id.to_string(), None).await;
    admin_devices_body(&pool).await
}

