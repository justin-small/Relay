//! UniFi admin routes (`routes.py`, #358). Mounted by the registry, so each answers 404 while the module is off.

use std::sync::Arc;

use axum::extract::{RawQuery, Request, State};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use relay_core::gate::gate;
use relay_core::Host;
use serde_json::json;

use crate::controller::truthy;
use crate::service::{now, Service};
use crate::settings::{clean, clean_fingerprint};
use crate::web::{detail, error, object, query_param};
use crate::{history, KEY};

/// The fields saved under `"unifi"`, in Python's order.
pub const FIELDS: [&str; 10] = ["host", "port", "site", "api_key", "fingerprint", "username", "password", "probe_target", "poll_s", "away_s"];

#[derive(Clone)]
pub struct Ctx {
    pub host: Host,
    pub service: Arc<Service>,
}

async fn admin_state(State(c): State<Ctx>) -> Response {
    Json(c.service.snapshot()).into_response()
}

/// The controller's address, port and site, the API key (blank keeps the saved one), and how often to poll. A new address forgets the trusted certificate:
/// it belongs to the old console.
async fn admin_settings(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    // Read and written in one step, so a save made at the same time (a trusted certificate) is not undone.
    let saved = c.host.update_settings(KEY, |stored| {
        let cur = clean(stored);
        let mut new = cur.clone();
        for k in ["host", "port", "site", "poll_s", "away_s", "username", "probe_target"] {
            if let Some(v) = payload.get(k) {
                new[k] = v.clone();
            }
        }
        for k in ["api_key", "password"] {
            if let Some(v) = payload[k].as_str().filter(|v| !v.trim().is_empty()) {
                new[k] = json!(v);
            }
        }
        if payload["clear_user"] == json!(true) {
            new["username"] = json!("");
            new["password"] = json!("");
        }
        let mut new = clean(&new);
        if payload.get("host").is_some_and(truthy) && new["host"] == json!("") {
            return Err("That is not an address or a name. Give the console's address, like 192.168.1.1.");
        }
        if (&new["host"], &new["port"]) != (&cur["host"], &cur["port"]) {
            new["fingerprint"] = json!("");
        }
        for k in FIELDS {
            stored[k] = new[k].clone();
        }
        Ok((cur, new))
    });
    let (cur, new) = match saved {
        Ok(Ok(saved)) => saved,
        Ok(Err(why)) => return error(400, why),
        Err(_) => return error(500, "The settings could not be saved."),
    };
    if new["api_key"] != cur["api_key"] {
        c.host.note(&parts, "unifi.key", "Changed the UniFi API key", "", None).await;
    }
    if (&new["username"], &new["password"]) != (&cur["username"], &cur["password"]) {
        c.host.note(&parts, "unifi.user", "Changed the UniFi local user", "", Some(json!({"set": new["username"].as_str().is_some_and(|u| !u.is_empty())}))).await;
    }
    if (&new["host"], &new["port"], &new["site"]) != (&cur["host"], &cur["port"], &cur["site"]) {
        c.host.note(&parts, "unifi.controller", "Changed which UniFi controller Relay reads", new["host"].as_str().unwrap_or(""), Some(json!({"port": new["port"], "site": new["site"]}))).await;
    }
    c.service.check().await; // answer with what the controller says now, so the page can show its certificate
    c.service.poke();
    Json(c.service.snapshot()).into_response()
}

/// Trust the certificate the controller showed. The fingerprint must be the one Relay saw, so a page left open cannot trust a certificate that changed since.
async fn admin_trust(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let fp = clean_fingerprint(&payload["fingerprint"]);
    if c.service.untrusted().is_empty() {
        c.service.check().await;
    }
    if fp.is_empty() || fp != c.service.untrusted() {
        return error(409, "That is not the certificate the controller is showing now. Refresh and check again.");
    }
    if c.host.save_settings(KEY, &json!({"fingerprint": fp})).is_err() {
        return error(500, "The settings could not be saved.");
    }
    let host = c.service.settings()["host"].as_str().unwrap_or("").to_owned();
    c.host.note(&parts, "unifi.trust", "Trusted the UniFi controller's certificate", &host, Some(json!({"fingerprint": fp.chars().take(16).collect::<String>()}))).await;
    c.service.clear_untrusted();
    c.service.check().await;
    Json(c.service.snapshot()).into_response()
}

async fn admin_untrust(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, _) = req.into_parts();
    if c.host.save_settings(KEY, &json!({"fingerprint": ""})).is_err() {
        return error(500, "The settings could not be saved.");
    }
    c.host.note(&parts, "unifi.untrust", "Stopped trusting the UniFi controller's certificate", "", None).await;
    c.service.check().await;
    Json(c.service.snapshot()).into_response()
}

async fn admin_check(State(c): State<Ctx>) -> Response {
    c.service.check().await;
    Json(c.service.snapshot()).into_response()
}

/// Internet health over the last `hours` (up to 30 days), and the peaks over it.
async fn admin_history(State(c): State<Ctx>, RawQuery(query): RawQuery) -> Response {
    let hours = match query_param(query.as_deref(), "hours").as_deref() {
        None | Some("") => 24.0,
        Some(h) => match h.trim().parse::<f64>() {
            Ok(h) if h.is_finite() => h,
            _ => return detail(422, "Input should be a valid number"),
        },
    };
    let hours = hours.clamp(1.0, 720.0);
    let unavailable = || error(503, "The history is not available right now.");
    let Some(pool) = c.service.pool() else { return unavailable() };
    let at = now();
    let Ok(all) = history::kept(&pool, hours, at).await else { return unavailable() };
    let peaks = history::worst(&all);
    let rows = history::thin(all, hours);
    Json(json!({"hours": hours, "rows": rows, "peaks": peaks})).into_response()
}

/// Read everything now, not on its schedule (the page's Refresh).
async fn admin_refresh(State(c): State<Ctx>) -> Response {
    c.service.check().await;
    c.service.extras(true).await;
    Json(c.service.snapshot()).into_response()
}

pub fn router(c: Ctx) -> Router {
    let h = c.host.clone();
    let view = |r| gate(&h, "unifi.view", r);
    let manage = |r| gate(&h, "unifi.manage", r);
    Router::new()
        .route("/api/admin/unifi", view(get(admin_state)))
        .route("/api/admin/unifi/settings", manage(put(admin_settings)))
        .route("/api/admin/unifi/trust", manage(post(admin_trust).delete(admin_untrust)))
        .route("/api/admin/unifi/check", manage(post(admin_check)))
        .route("/api/admin/unifi/history", view(get(admin_history)))
        .route("/api/admin/unifi/refresh", view(post(admin_refresh)))
        .with_state(c)
}
