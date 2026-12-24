//! The Spare server page's routes, and the one a new spare asks.

use std::net::IpAddr;
use std::sync::Arc;

use axum::extract::{Request, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use relay_auth::Record;
use serde_json::{json, Value};

use super::pair::{Ask, ADDRESS};
use super::{address, codes, lock, witness, Spare, NOT_SAVED};
use crate::accounts::{detail, Accounts};
use crate::schedules_routes::body_of;
use crate::serve::Conn;

const PERMISSION: &str = "spare.manage";
const MAX_PAIRS: usize = 32;
const MAX_NAME: usize = 200;

pub struct Routes {
    pub acc: Arc<Accounts>,
    pub spare: Arc<Spare>,
    /// How this Relay is reached, for the address a spare is told.
    pub serving: crate::system_routes::SharedServing,
}

type St = State<Arc<Routes>>;
type Ext = Option<axum::Extension<Conn>>;

async fn guard(ctx: &Routes, conn: Ext, headers: &HeaderMap) -> Result<crate::accounts::Caller, Response> {
    ctx.acc.caller(headers, conn.map(|c| c.0), Some(PERMISSION)).await
}

async fn show(State(ctx): St, conn: Ext, req: Request) -> Response {
    match guard(&ctx, conn, req.headers()).await {
        Ok(_) => Json(ctx.spare.view()).into_response(),
        Err(r) => r,
    }
}

async fn code(State(ctx): St, conn: Ext, req: Request) -> Response {
    let who = match guard(&ctx, conn, req.headers()).await {
        Ok(w) => w,
        Err(r) => return r,
    };
    match ctx.spare.make_code().await {
        Ok(code) => {
            ctx.acc.record(&who, "spare.code", "Made a pairing code for a spare Relay", "", None).await;
            let at = ctx.serving.read().map_or_default(|s| crate::helperhub::lan_address(&s.serving));
            Json(json!({"code": code, "expires_in": codes::TTL.as_secs(), "address": at})).into_response()
        }
        Err(why) => detail(409, why),
    }
}

/// The settings as they are saved, or the sentence for what is wrong with them. One that is not sent stays as it is.
pub fn read_settings(body: &Value) -> Result<serde_json::Map<String, Value>, &'static str> {
    let texts = |key: &str| body[key].as_array().into_iter().flatten().collect::<Vec<_>>();
    let shared = body["address"].as_str().unwrap_or("").trim();
    if !shared.is_empty() && address::read(shared).is_none() {
        return Err("The shared address must be an address on your network, like 192.168.1.10.");
    }
    let mut witnesses = Vec::new();
    for w in texts("witnesses") {
        let w = w.as_str().unwrap_or("").trim();
        if w.is_empty() {
            continue;
        }
        if witness::read(w).is_none() {
            return Err("Each address to check must be an address like 192.168.1.1 or 192.168.1.5:80.");
        }
        witnesses.push(w.to_owned());
    }
    if witnesses.len() > witness::MAX {
        return Err("Add at most four addresses to check.");
    }
    let mut devices = Vec::new();
    for pair in texts("devices") {
        let name = |i: usize| pair[i].as_str().map(str::trim).filter(|n| !n.is_empty() && n.chars().count() <= MAX_NAME);
        let (Some(a), Some(b)) = (name(0), name(1)) else { return Err("Each pair of sound devices needs both names.") };
        devices.push(json!([a, b]));
    }
    if devices.len() > MAX_PAIRS {
        return Err("Add at most 32 pairs of sound devices.");
    }
    let all = [("address", json!(shared)), ("witnesses", json!(witnesses)), ("devices", json!(devices))];
    Ok(all.into_iter().filter(|(key, _)| !body[*key].is_null()).map(|(key, v)| (key.to_owned(), v)).collect())
}

async fn settings(State(ctx): St, conn: Ext, req: Request) -> Response {
    let who = match guard(&ctx, conn, req.headers()).await {
        Ok(w) => w,
        Err(r) => return r,
    };
    let body = match body_of(req).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let wanted = match read_settings(&body) {
        Ok(w) => w,
        Err(why) => return detail(422, why),
    };
    let own = lock(&ctx.spare.inner).saved.as_ref().is_some_and(|s| s.peer.addresses.iter().any(|a| wanted.get("address").is_some_and(|w| w == a.as_str())));
    if own {
        return detail(422, "That is the spare's own address. The shared address must belong to neither computer.");
    }
    let spare = Arc::clone(&ctx.spare);
    let saved = super::blocking(move || {
        let saved = spare.settings.update::<(), ()>(|cfg| {
            if let Some(c) = cfg.as_object_mut() {
                let mut kept = c.get("spare").and_then(Value::as_object).cloned().unwrap_or_default();
                kept.extend(wanted);
                c.insert("spare".to_owned(), Value::Object(kept));
            }
            Ok(())
        });
        spare.read_facts();
        matches!(saved, Ok(Ok(_)))
    });
    if saved.await != Some(true) {
        return detail(500, NOT_SAVED);
    }
    ctx.acc.record(&who, "spare.settings", "Changed the spare server settings", "", None).await;
    Json(ctx.spare.view()).into_response()
}

async fn switch(State(ctx): St, conn: Ext, req: Request) -> Response {
    let who = match guard(&ctx, conn, req.headers()).await {
        Ok(w) => w,
        Err(r) => return r,
    };
    let peer = ctx.spare.view()["peer"].clone();
    if peer["ready"] != true {
        return detail(409, "The spare is not ready to take over.");
    }
    let name = peer["name"].as_str().unwrap_or("the spare").to_owned();
    // Before the switch, so that the last copy carries it.
    ctx.acc.record(&who, "spare.switch", &format!("Switched to {name}"), "", None).await;
    let spare = Arc::clone(&ctx.spare);
    tokio::spawn(async move {
        // The page gets its answer first.
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        spare.step_down(true).await;
        spare.release_address().await;
    });
    Json(json!({"ok": true})).into_response()
}

async fn remove(State(ctx): St, conn: Ext, req: Request) -> Response {
    let who = match guard(&ctx, conn, req.headers()).await {
        Ok(w) => w,
        Err(r) => return r,
    };
    match ctx.spare.remove().await {
        Some(name) => {
            ctx.acc.record(&who, "spare.remove", &format!("Removed the spare {name}"), "", None).await;
            Json(json!({"ok": true})).into_response()
        }
        None => detail(404, "This Relay has no spare."),
    }
}

/// A new spare with a code. The answer holds the panel's private key, so it goes out on the operator port's TLS only.
async fn pair(State(ctx): St, conn: Ext, req: Request) -> Response {
    let Some(conn) = conn.map(|c| c.0).filter(|c| c.secure) else {
        return detail(403, "A spare is paired over the operator panel's address.");
    };
    let from: IpAddr = conn.peer.ip().to_canonical();
    let body = axum::body::to_bytes(req.into_body(), 1 << 16).await.unwrap_or_default();
    let Ok(ask) = serde_json::from_slice::<Ask>(&body) else { return detail(422, "That is not a Relay asking to be a spare.") };
    let name: String = ask.me.name.chars().filter(|c| !c.is_control()).take(60).collect();
    match ctx.spare.give(ask, from).await {
        Ok(given) => {
            let ip = from.to_string();
            ctx.acc.auth.record("spare.paired", &format!("Paired {name} as the spare"), Record { ip: &ip, ..Default::default() }).await;
            let mut answer = Json(given).into_response();
            answer.headers_mut().insert("cache-control", axum::http::HeaderValue::from_static("no-store"));
            answer
        }
        Err((status, why)) => {
            tracing::warn!("a spare was refused from {from}: {why}");
            detail(status, &why)
        }
    }
}

pub fn routes(ctx: Routes) -> Router {
    Router::new()
        .route("/api/admin/spare", get(show).delete(remove))
        .route("/api/admin/spare/code", post(code))
        .route("/api/admin/spare/settings", post(settings))
        .route("/api/admin/spare/switch", post(switch))
        .route(ADDRESS, post(pair))
        .with_state(Arc::new(ctx))
}
