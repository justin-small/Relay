//! The admin routes; each answers 404 while the module is off. Everything under `/api/admin/rf-monitor`.
//!
//! Three permissions: `rf_monitor.view` to see, `rf_monitor.control` (operators) to run a sweep or the pre-service check,
//! and `rf_monitor.manage` (admins) to change what is watched, keep baselines and clips, and set the gain.

use std::collections::HashMap;
use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::request::Parts;
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use relay_core::caps::{DirectoryCap, DIRECTORY};
use relay_core::gate::gate;
use serde_json::{json, Value};

use crate::service::Service;
use crate::settings::{self, good_id};
use crate::KEY;

type S = State<Arc<Service>>;

fn refuse(text: &str) -> Response {
    (StatusCode::BAD_REQUEST, Json(json!({"detail": text}))).into_response()
}

fn answer(done: Result<Value, &'static str>) -> Response {
    match done {
        Ok(v) => Json(v).into_response(),
        Err(e) => refuse(e),
    }
}

async fn view(State(s): S) -> Json<Value> {
    Json(s.view())
}

async fn history(State(s): S, Query(q): Query<HashMap<String, String>>) -> Json<Value> {
    Json(s.history(q.get("points").and_then(|p| p.parse().ok()).unwrap_or(120)))
}

async fn found() -> Json<Value> {
    Json(json!({"found": Service::found().await}))
}

/// Accounts a dropout can be told to, and the teams and positions that can be the audio position, for the settings pickers.
async fn people(State(s): S) -> Json<Value> {
    let list = s.host().people().await.unwrap_or_default();
    let out: Vec<Value> = list.iter().take(200).map(|p| json!({"id": p["id"], "name": p["name"]})).collect();
    let mut picks: Vec<Value> = Vec::new();
    if let Some(d) = s.host().using::<DirectoryCap>(DIRECTORY) {
        d.0.refresh().await;
        picks.extend(d.0.teams().into_iter().filter(|t| !t.missing).map(|t| json!({"ref": t.reference, "label": t.name})));
        picks.extend(d.0.positions().into_iter().filter(|p| !p.missing).map(|p| {
            let label = if p.team.is_empty() { p.name.clone() } else { format!("{} \u{b7} {}", p.team, p.name) };
            json!({"ref": p.reference, "label": label})
        }));
    }
    Json(json!({"people": out, "picks": picks}))
}

async fn save(State(s): S, parts: Parts, Json(payload): Json<Value>) -> Response {
    let cleaned = settings::clean(&payload);
    // A device or mic the cleaning dropped was not valid: say so instead of silently losing it.
    let asked = |k: &str| payload[k].as_array().map_or(0, Vec::len);
    let kept = |k: &str| cleaned[k].as_array().map_or(0, Vec::len);
    if asked("devices") > settings::MOST_DEVICES {
        return refuse("Relay reads at most 4 SDRs.");
    }
    if kept("devices") != asked("devices") {
        return refuse("A remote SDR needs an address: an IP address or a host name.");
    }
    if asked("mics") > settings::MOST_MICS {
        return refuse("Relay watches at most 32 mics.");
    }
    if kept("mics") != asked("mics") {
        return refuse("Each mic needs a frequency between 24 and 1766 MHz.");
    }
    let host = s.host();
    if host.replace_settings(KEY, &cleaned).is_err() {
        return refuse("The settings could not be saved.");
    }
    s.wake();
    host.note(&parts, "rf_monitor.settings", "Changed what the RF monitor watches", &kept("mics").to_string(), None).await;
    Json(s.view()).into_response()
}

/// A sweep of the saved band, or of `{"start_mhz", "stop_mhz"}`, on the named SDR or the first that is reading.
async fn sweep(State(s): S, body: Option<Json<Value>>) -> Response {
    let ask = body.map_or(Value::Null, |b| b.0);
    let band = ask["start_mhz"].as_f64().zip(ask["stop_mhz"].as_f64());
    answer(s.sweep(ask["device"].as_str(), band).await)
}

async fn last_sweep(State(s): S) -> Json<Value> {
    Json(s.last_sweep())
}

async fn autogain(State(s): S, parts: Parts, Json(body): Json<Value>) -> Response {
    let device = body["device"].as_str().unwrap_or("");
    let done = s.auto_gain(device).await;
    if done.is_ok() {
        s.host().note(&parts, "rf_monitor.gain", "Set an SDR's gain automatically", device, None).await;
    }
    answer(done)
}

async fn preflight(State(s): S, parts: Parts) -> Response {
    let done = s.preflight().await;
    s.host().note(&parts, "rf_monitor.preflight", "Ran the pre-service RF check", "", None).await;
    answer(done)
}

async fn clean(State(s): S, Json(body): Json<Value>) -> Response {
    let count = body["count"].as_u64().map_or(4, |c| usize::try_from(c).unwrap_or(4));
    answer(s.clean_frequencies(count, body["spacing_khz"].as_f64().unwrap_or(400.0), body["guard_khz"].as_f64().unwrap_or(100.0)))
}

async fn spurs(State(s): S, parts: Parts) -> Response {
    let done = s.learn_spurs().await;
    if done.is_ok() {
        s.host().note(&parts, "rf_monitor.spurs", "Learned the SDR's own carriers with the antenna off", "", None).await;
    }
    answer(done)
}

async fn forget(State(s): S, body: Option<Json<Value>>) -> Json<Value> {
    let mic = body.as_ref().and_then(|b| b.0["mic"].as_str().map(str::to_owned));
    s.forget(mic.as_deref());
    Json(s.view())
}

async fn crosscheck(State(s): S) -> Json<Value> {
    Json(s.cross_check())
}

async fn baselines(State(s): S) -> Json<Value> {
    Json(json!({"baselines": s.store().baselines().await}))
}

async fn baseline_save(State(s): S, parts: Parts, Json(body): Json<Value>) -> Response {
    let done = s.save_baseline(body["name"].as_str().unwrap_or("")).await;
    if let Ok(v) = &done {
        s.host().note(&parts, "rf_monitor.baseline", "Saved a venue baseline", v["name"].as_str().unwrap_or(""), None).await;
    }
    answer(done)
}

async fn baseline_compare(State(s): S, Path(id): Path<String>) -> Response {
    if !good_id(&id) {
        return refuse("There is no such baseline.");
    }
    answer(s.compare(&id).await)
}

async fn baseline_delete(State(s): S, parts: Parts, Path(id): Path<String>) -> Response {
    if !s.store().delete_baseline(&id).await {
        return refuse("There is no such baseline.");
    }
    // Alerts must not go on naming a baseline that is gone.
    if s.settings()["baseline"] == json!(id) {
        let _ = s.use_baseline("").await;
    }
    s.host().note(&parts, "rf_monitor.baseline_delete", "Deleted a venue baseline", &id, None).await;
    Json(json!({"baselines": s.store().baselines().await})).into_response()
}

async fn baseline_use(State(s): S, parts: Parts, Json(body): Json<Value>) -> Response {
    let done = s.use_baseline(body["id"].as_str().unwrap_or("")).await;
    if done.is_ok() {
        s.host().note(&parts, "rf_monitor.baseline", "Chose the RF baseline for alerts", "", None).await;
    }
    answer(done)
}

async fn clips(State(s): S) -> Json<Value> {
    Json(json!({"clips": s.store().clips().await}))
}

/// The clip's raw samples: unsigned 8-bit I/Q pairs, the format `rtl_sdr` writes (`.cu8`).
async fn clip_download(State(s): S, Path(id): Path<String>) -> Response {
    let Some(path) = s.store().clip_path(&id) else { return refuse("There is no such clip.") };
    match tokio::fs::read(path).await {
        Ok(bytes) => Response::builder()
            .header(header::CONTENT_TYPE, "application/octet-stream")
            .header(header::CONTENT_DISPOSITION, format!("attachment; filename=\"{id}.cu8\""))
            .body(Body::from(bytes))
            .unwrap_or_else(|_| refuse("The clip could not be sent.")),
        Err(_) => refuse("There is no such clip."),
    }
}

async fn clip_delete(State(s): S, parts: Parts, Path(id): Path<String>) -> Response {
    if !s.store().delete_clip(&id).await {
        return refuse("There is no such clip.");
    }
    s.host().note(&parts, "rf_monitor.clip_delete", "Deleted a dropout clip", &id, None).await;
    Json(json!({"clips": s.store().clips().await})).into_response()
}

pub fn router(s: Arc<Service>) -> Router {
    let host = s.host().clone();
    let p = "/api/admin/rf-monitor";
    Router::new()
        .route(p, gate(&host, "rf_monitor.view", get(view)))
        .route(&format!("{p}/history"), gate(&host, "rf_monitor.view", get(history)))
        .route(&format!("{p}/found"), gate(&host, "rf_monitor.view", get(found)))
        .route(&format!("{p}/people"), gate(&host, "rf_monitor.manage", get(people)))
        .route(&format!("{p}/settings"), gate(&host, "rf_monitor.manage", put(save)))
        .route(&format!("{p}/sweep"), gate(&host, "rf_monitor.control", post(sweep)))
        .route(&format!("{p}/sweep/last"), gate(&host, "rf_monitor.view", get(last_sweep)))
        .route(&format!("{p}/autogain"), gate(&host, "rf_monitor.manage", post(autogain)))
        .route(&format!("{p}/preflight"), gate(&host, "rf_monitor.control", post(preflight)))
        .route(&format!("{p}/clean"), gate(&host, "rf_monitor.control", post(clean)))
        .route(&format!("{p}/spurs"), gate(&host, "rf_monitor.manage", post(spurs)))
        .route(&format!("{p}/forget"), gate(&host, "rf_monitor.control", post(forget)))
        .route(&format!("{p}/crosscheck"), gate(&host, "rf_monitor.view", get(crosscheck)))
        .route(&format!("{p}/baselines"), gate(&host, "rf_monitor.view", get(baselines)).merge(gate(&host, "rf_monitor.manage", post(baseline_save))))
        .route(&format!("{p}/baseline"), gate(&host, "rf_monitor.manage", post(baseline_use)))
        .route(&format!("{p}/baselines/{{id}}/compare"),gate(&host, "rf_monitor.view", get(baseline_compare)))
        .route(&format!("{p}/baselines/{{id}}"), gate(&host, "rf_monitor.manage", delete(baseline_delete)))
        .route(&format!("{p}/clips"), gate(&host, "rf_monitor.view", get(clips)))
        .route(&format!("{p}/clips/{{id}}"), gate(&host, "rf_monitor.view", get(clip_download)).merge(gate(&host, "rf_monitor.manage", delete(clip_delete))))
        .with_state(s)
}
