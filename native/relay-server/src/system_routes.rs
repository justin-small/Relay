//! What the admin shell reads of the machine (#767): `/api/admin/state`, `/api/admin/urls`, `/api/admin/devices`,
//! `/api/admin/nosound` and the stream-mix report, `/api/admin/mixreport*`. Mounted with the Rust captions, which hold the status, the input and the audio bus.

#![allow(clippy::result_large_err)]

use std::sync::{Arc, RwLock};

use axum::body::Body;
use axum::extract::{Path, Query, Request, State};
use axum::http::{header, HeaderMap, HeaderValue};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use relay_audio::mixreport::{self, Recorder};
use relay_audio::AudioBus;
use relay_core::caps::{InputLabels, INPUT_LABELS};
use relay_core::schedules::US_TIMEZONES;
use serde_json::{json, Value};

use crate::accounts::detail;
use crate::captions::{guard, Api, Ext};
use crate::schedules_routes::body_of;

const RESCAN_LIVE_NOTE: &str = "Capture is running, so the audio backend was left alone \u{2014} anything plugged in since start-up will not appear. Stop capture and rescan for a full list.";

/// How Relay is reached right now, written by the server each time it looks at the network.
#[derive(Default)]
pub struct Serving {
    /// The viewer links the panel shows.
    pub urls: Vec<String>,
    /// `{"viewer_port", "admin_port", "notices", "panel_urls", "certificate"}`.
    pub serving: Value,
    /// Each routed listener's traffic class and the addresses it answers on.
    pub bound: Vec<(String, Vec<String>)>,
    /// The address each running module's traffic class went out by when the server last looked.
    pub told: std::collections::BTreeMap<String, Option<String>>,
}

pub type SharedServing = Arc<RwLock<Serving>>;

pub struct Ctx {
    pub api: Api,
    pub bus: Arc<AudioBus>,
    pub serving: SharedServing,
    pub mix: Arc<Recorder>,
}

/// The stream-mix recorder on this bus: its files are in `state_dir`, its service is the captions session.
pub fn recorder(api: &Api, bus: &AudioBus, state_dir: &std::path::Path) -> Arc<Recorder> {
    let captions = Arc::clone(&api.captions);
    let service = move || captions.running().then(|| captions.started_at()).flatten();
    let mix = Recorder::new(bus, state_dir.join("mixreports"), zone, Box::new(service));
    mix.apply(&api.settings.get_value()["mixreport"]);
    mix
}

fn zone(ts: f64) -> [u32; 6] {
    let c = relay_captions::clock::relay_zone(ts);
    [c.year.clamp(0, 9999) as u32, c.month, c.day, c.hour, c.minute, c.second]
}

type St = State<Arc<Ctx>>;

fn reached(ctx: &Ctx) -> (Vec<String>, Value) {
    let s = ctx.serving.read().unwrap_or_else(|e| e.into_inner());
    (s.urls.clone(), s.serving.clone())
}

macro_rules! may {
    ($ctx:expr, $conn:expr, $headers:expr, $perm:literal) => {
        if let Err(r) = guard(&$ctx.api, $conn, &$headers, $perm).await {
            return r;
        }
    };
}

async fn urls(State(ctx): St, conn: Ext, headers: HeaderMap) -> Response {
    may!(ctx, conn, headers, "settings.view");
    let (urls, serving) = reached(&ctx);
    Json(json!({"urls": urls, "serving": serving})).into_response()
}

async fn state(State(ctx): St, conn: Ext, headers: HeaderMap) -> Response {
    may!(ctx, conn, headers, "settings.view");
    let (urls, serving) = reached(&ctx);
    Json(json!({
        "config": crate::settings_routes::redacted(&ctx.api).await,
        "status": ctx.api.captions.status(),
        "lanes": ctx.bus.patched_lanes(),
        "urls": urls,
        "serving": serving,
        "timezones": US_TIMEZONES.iter().map(|(z, l)| json!({"id": z, "label": l})).collect::<Vec<_>>(),
    }))
    .into_response()
}

/// The inputs, each with `kind` and `feeds` from whatever module labels them.
fn labelled(ctx: &Ctx, devices: Vec<Value>) -> Vec<Value> {
    let notes = ctx.api.host.as_ref().and_then(|h| h.using::<InputLabels>(INPUT_LABELS)).map_or(Value::Null, |f| (f.0)(&devices));
    devices
        .into_iter()
        .map(|mut d| {
            let note = &notes[d["index"].to_string().as_str()];
            d["kind"] = json!(note["kind"].as_str().unwrap_or(""));
            d["feeds"] = note.get("feeds").cloned().unwrap_or_else(|| json!([]));
            d
        })
        .collect()
}

async fn devices(State(ctx): St, conn: Ext, headers: HeaderMap) -> Response {
    may!(ctx, conn, headers, "session.view");
    let live = ctx.api.captions.running();
    let bus = Arc::clone(&ctx.bus);
    let found = tokio::task::spawn_blocking(move || bus.devices(true)).await.unwrap_or_default();
    Json(json!({"devices": labelled(&ctx, found), "full_rescan": !live, "note": live.then_some(RESCAN_LIVE_NOTE)})).into_response()
}

async fn nosound(State(ctx): St, conn: Ext, headers: HeaderMap) -> Response {
    may!(ctx, conn, headers, "session.view");
    let status = ctx.api.captions.status();
    let audio = &status["audio"];
    Json(crate::nosound::walk(audio, ctx.api.captions.running(), || crate::nosound::module_steps(ctx.api.host.as_ref(), audio))).into_response()
}

async fn mix(State(ctx): St, conn: Ext, headers: HeaderMap) -> Response {
    may!(ctx, conn, headers, "session.view");
    let root = ctx.mix.root().to_owned();
    let sessions = tokio::task::spawn_blocking(move || mixreport::list_sessions(&root)).await.unwrap_or_default();
    Json(json!({"config": ctx.api.settings.get_value()["mixreport"], "status": ctx.mix.status(), "sessions": sessions, "lanes": AudioBus::lane_count()})).into_response()
}

/// Save the report's setting and apply it. What the body leaves out is kept.
async fn mix_save(State(ctx): St, conn: Ext, req: Request) -> Response {
    let who = match guard(&ctx.api, conn, req.headers(), "audio.manage").await {
        Ok(w) => w,
        Err(r) => return r,
    };
    let payload = match body_of(req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let mut merged = ctx.api.settings.get_value()["mixreport"].as_object().cloned().unwrap_or_default();
    merged.extend(payload.as_object().cloned().unwrap_or_default());
    let body = mixreport::normalize(&Value::Object(merged));
    let (api, recorder, patch) = (Arc::clone(&ctx.api), Arc::clone(&ctx.mix), json!({"mixreport": body}));
    let saved = tokio::task::spawn_blocking(move || {
        let cfg = api.settings.save_checked(&patch).ok()?["mixreport"].clone();
        recorder.apply(&cfg);
        Some(cfg)
    })
    .await;
    let Ok(Some(cfg)) = saved else { return detail(500, "The settings could not be saved.") };
    let noted = json!({"enabled": cfg["enabled"], "left": cfg["left"], "right": cfg["right"], "rehearsal": cfg["rehearsal"]});
    ctx.api.acc.record(&who, "audio.mixreport", "Changed the stream-mix report", "", Some(noted)).await;
    Json(json!({"config": cfg, "status": ctx.mix.status()})).into_response()
}

fn not_there() -> Response {
    (axum::http::StatusCode::NOT_FOUND, Json(json!({"error": "That report is not there."}))).into_response()
}

async fn saved(ctx: &Ctx, id: &str) -> Option<(Value, Vec<Value>)> {
    let (root, id) = (ctx.mix.root().to_owned(), id.to_owned());
    tokio::task::spawn_blocking(move || mixreport::read_session(&root, &id)).await.ok().flatten()
}

#[derive(serde::Deserialize)]
struct Which {
    #[serde(default)]
    rehearsal: i64,
}

/// One saved session, judged against the report's targets. Rehearsal seconds are left out unless asked for.
async fn mix_session(State(ctx): St, conn: Ext, headers: HeaderMap, Path(id): Path<String>, Query(which): Query<Which>) -> Response {
    may!(ctx, conn, headers, "session.view");
    let Some((head, rows)) = saved(&ctx, &id).await else { return not_there() };
    let all = rows.len();
    let service: Vec<Value> = rows.iter().filter(|r| r["r"].is_null()).cloned().collect();
    let rehearsal_seconds = all - service.len();
    let kept = if which.rehearsal != 0 { rows } else { service };
    Json(json!({
        "id": id,
        "started": head["started"],
        "label": head["label"].as_str().unwrap_or(""),
        "rehearsal_seconds": rehearsal_seconds,
        "report": mixreport::judge(&kept, &ctx.api.settings.get_value()["mixreport"]),
        "series": mixreport::series(&kept),
    }))
    .into_response()
}

async fn mix_csv(State(ctx): St, conn: Ext, headers: HeaderMap, Path(id): Path<String>) -> Response {
    may!(ctx, conn, headers, "session.view");
    let Some((_, rows)) = saved(&ctx, &id).await else { return not_there() };
    let mut resp = Response::new(Body::from(mixreport::csv_text(&rows, ctx.mix.zone())));
    let h = resp.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/csv; charset=utf-8"));
    // `read_session` found it, so the id is letters, digits and dashes.
    if let Ok(v) = HeaderValue::from_str(&format!("attachment; filename=\"stream-mix-{id}.csv\"")) {
        h.insert(header::CONTENT_DISPOSITION, v);
    }
    resp
}

pub fn routes(ctx: Ctx) -> Router {
    Router::new()
        .route("/api/admin/state", get(state))
        .route("/api/admin/urls", get(urls))
        .route("/api/admin/devices", get(devices))
        .route("/api/admin/nosound", get(nosound))
        .route("/api/admin/mixreport", get(mix).post(mix_save))
        .route("/api/admin/mixreport/sessions/{sid}", get(mix_session))
        .route("/api/admin/mixreport/sessions/{sid}/csv", get(mix_csv))
        .with_state(Arc::new(ctx))
}
