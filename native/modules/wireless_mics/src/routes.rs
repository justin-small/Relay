//! The admin routes (`routes.py`). Mounted by the registry, so each answers 404 while the module is off.

use std::sync::Arc;

use axum::extract::{Path, Request, State};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use relay_core::caps::{DirectoryCap, DIRECTORY};
use relay_core::gate::gate;
use relay_core::Host;
use serde_json::{json, Value};

use crate::bench;
use crate::service::Wireless;
use crate::settings::{clean_settings, validate};
use crate::web::{detail, object};
use crate::KEY;

#[derive(Clone)]
pub struct Ctx {
    pub host: Host,
    pub service: Arc<Wireless>,
    /// One bench check at a time: each opens another connection to a receiver.
    pub bench: Arc<tokio::sync::Mutex<()>>,
}

impl Ctx {
    fn directory(&self) -> Option<Arc<DirectoryCap>> {
        self.host.using::<DirectoryCap>(DIRECTORY)
    }

    /// What the page shows, with the positions to pick from.
    async fn state(&self) -> Value {
        let dir = self.directory();
        if let Some(d) = &dir {
            d.0.refresh().await;
        }
        let mut out = self.service.snapshot();
        out["positions"] = json!(dir.map_or_else(Vec::new, |d| d.0.positions().into_iter().map(|p| json!({"ref": p.reference, "name": p.name, "team": p.team})).collect()));
        out
    }
}

async fn admin_state(State(c): State<Ctx>) -> Response {
    Json(c.state().await).into_response()
}

async fn admin_settings(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let dir = c.directory();
    if let Some(d) = &dir {
        d.0.refresh().await;
    }
    // Read and written in one step, so the alerts kept from the saved settings are the ones there now.
    let saved = c.host.update_settings(KEY, |stored| {
        let mut payload = payload;
        // A save that says nothing about the alerts leaves them as they are.
        let now = clean_settings(stored);
        if let Some(o) = payload.as_object_mut() {
            for k in ["button", "notify"] {
                o.entry(k).or_insert_with(|| now[k].clone());
            }
        }
        validate(&payload, dir.as_ref().map(|d| &*d.0)).inspect(|s| *stored = s.clone())
    });
    let s = match saved {
        Ok(Ok(s)) => s,
        Ok(Err(e)) => return detail(400, e.0),
        Err(_) => return detail(500, "The settings could not be saved."),
    };
    c.service.apply_settings().await;
    let count = |k: &str| s[k].as_array().map_or(0, Vec::len);
    c.host.note(&parts, "wireless_mics.settings", "Changed the wireless mics", &format!("{} receivers, {} manual", count("receivers"), count("manual")), None).await;
    Json(c.state().await).into_response()
}

/// Put one card on a position, or take it off: the receivers are left alone.
async fn admin_assign(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let Some(key) = payload["key"].as_str().filter(|k| !k.is_empty() && k.len() <= 40).map(str::to_owned) else { return detail(400, "Choose a card.") };
    let reference = payload["position_ref"].as_str().unwrap_or("").to_owned();
    let entry = if reference.is_empty() {
        None
    } else {
        let dir = c.directory();
        if let Some(d) = &dir {
            d.0.refresh().await;
        }
        let Some(found) = dir.and_then(|d| d.0.item(&reference)) else { return detail(400, "Choose the position from the list.") };
        Some(json!({"position_ref": reference, "position_name": found.name}))
    };
    let saved = c.host.update_settings(KEY, |all| {
        let mut next = clean_settings(all);
        if let Some(assign) = next["assign"].as_object_mut() {
            match &entry {
                Some(entry) => assign.insert(key.clone(), entry.clone()),
                None => assign.remove(&key),
            };
        }
        *all = clean_settings(&next);
        Ok::<(), ()>(())
    });
    if saved.is_err() {
        return detail(500, "The settings could not be saved.");
    }
    c.host.note(&parts, "wireless_mics.assign", "Changed who is on a wireless mic", &key, None).await;
    Json(c.state().await).into_response()
}

/// The operator has seen a lost transmitter.
async fn admin_clear(State(c): State<Ctx>, req: Request) -> Response {
    let payload = match object(req.into_body()).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    c.service.clear(payload["key"].as_str().unwrap_or(""));
    Json(c.state().await).into_response()
}

/// Accounts a bad card can be told to, for the settings picker.
async fn admin_people(State(c): State<Ctx>) -> Response {
    let list = c.host.people().await.unwrap_or_default();
    let out: Vec<Value> = list.iter().take(200).map(|p| json!({"id": p["id"], "name": p["name"]})).collect();
    Json(json!({"people": out})).into_response()
}

// -- "Test against my gear" (#936) ---------------------------------------------------------------------------
async fn admin_bench(State(c): State<Ctx>, Path(id): Path<String>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let settings = c.service.settings();
    let Some(receiver) = settings["receivers"].as_array().into_iter().flatten().find(|r| r["id"] == json!(id)) else { return detail(404, "No such receiver.") };
    let text = |k: &str| receiver[k].as_str().unwrap_or("").to_owned();
    let (name, host) = (text("name"), text("host"));
    let port = u16::try_from(receiver["port"].as_i64().unwrap_or(0)).unwrap_or(0);
    let channels = usize::try_from(receiver["channels"].as_i64().unwrap_or(4)).unwrap_or(4);
    let Ok(_running) = c.bench.try_lock() else { return detail(409, "A test is already running.") };
    c.host.note(&parts, "wireless_mics.bench", &format!("Tested the receiver {name}"), "", None).await;
    let options = bench::Options { capture: payload["capture"] == json!(true), watch: payload["watch"].as_u64().unwrap_or(0).min(bench::MAX_WATCH) };
    let target = bench::Target { name: &name, host: &host, port, channels };
    Json(bench::run(target, c.host.net().clone(), options).await).into_response()
}

pub fn router(c: Ctx) -> Router {
    let h = c.host.clone();
    let view = |r| gate(&h, "wireless_mics.view", r);
    let manage = |r| gate(&h, "wireless_mics.manage", r);
    Router::new()
        .route("/api/admin/wireless-mics", view(get(admin_state)))
        .route("/api/admin/wireless-mics/settings", manage(put(admin_settings)))
        .route("/api/admin/wireless-mics/assign", manage(put(admin_assign)))
        .route("/api/admin/wireless-mics/clear", manage(post(admin_clear)))
        .route("/api/admin/wireless-mics/people", manage(get(admin_people)))
        .route("/api/admin/wireless-mics/{id}/bench", manage(post(admin_bench)))
        .with_state(c)
}
