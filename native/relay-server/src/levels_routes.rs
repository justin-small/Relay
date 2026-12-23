//! The sound-level log and the live loudness alerts, `/api/admin/levels*` (#149), with the task that feeds them once a second.
//! Mounted beside the stream-mix report, whose latest row the alerts read.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::extract::{Path as UrlPath, Query, Request, State};
use axum::http::{header, HeaderMap, HeaderValue};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use relay_audio::metering::Metering;
use relay_audio::mixreport::{self, Recorder};
use relay_audio::spllog::{self, Look, SplLog};
use relay_core::caps::{AlertButtonsCap, PlanItemLeftCap, ALERT_BUTTONS, PLAN_ITEM_LEFT};
use serde_json::{json, Value};

use crate::accounts::detail;
use crate::captions::{change_settings, guard, Api, Ext};
use crate::schedules_routes::body_of;

const SENDER: &str = "Sound level";

#[derive(Clone)]
pub struct Ctx {
    pub api: Api,
    pub mix: Arc<Recorder>,
    pub log: Arc<SplLog>,
}

/// The log on this install: its files are in `state_dir`, its service is the captions session, and it looks once a second for
/// as long as it is held.
pub fn start(api: &Api, metering: &Arc<Metering>, mix: &Arc<Recorder>, state_dir: &Path) -> Ctx {
    let captions = Arc::clone(&api.captions);
    let service = move || captions.running().then(|| captions.started_at()).flatten();
    let log = SplLog::new(state_dir.join("spllog"), mix.zone(), Box::new(service));
    let ctx = Ctx { api: Arc::clone(api), mix: Arc::clone(mix), log };
    let (api, metering, mix, weak) = (Arc::clone(api), Arc::clone(metering), Arc::clone(mix), Arc::downgrade(&ctx.log));
    tokio::spawn(async move {
        let mut every = tokio::time::interval(Duration::from_secs(1));
        every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            every.tick().await;
            let Some(log) = weak.upgrade() else { return };
            look(&api, &metering, &mix, log).await;
        }
    });
    ctx
}

async fn look(api: &Api, metering: &Metering, mix: &Recorder, log: Arc<SplLog>) {
    let settings = api.settings.get_value();
    let config = spllog::normalize(&settings["levels"]);
    if config["log"] != true && ["spl", "quiet", "clip"].iter().all(|k| config[*k] != true) {
        return;
    }
    let meters = metering.snapshots();
    let item = api.host.as_ref().and_then(|h| h.using::<PlanItemLeftCap>(PLAN_ITEM_LEFT)).and_then(|c| (c.0)("")).map_or_else(String::new, |i| i.title);
    let latest = mix.status()["latest"].clone();
    let mixed = mixreport::normalize(&settings["mixreport"]);
    let (peak, rehearsal) = (mixed["peak_limit_dbfs"].as_f64().unwrap_or(-1.0), mixed["rehearsal"] == true);
    let mix_listening = mix.listening();
    let button = config["button"].as_str().unwrap_or("").to_owned();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64());
    let raised = tokio::task::spawn_blocking(move || {
        let look = Look { config: &config, meters: &meters, mix: latest.is_object().then_some(&latest), mix_listening, peak_limit_dbfs: peak, item: &item, rehearsal };
        log.tick(&look, now)
    })
    .await;
    let Ok(Some(why)) = raised else { return };
    tracing::info!("sound level alert: {why}");
    let Some(buttons) = api.host.as_ref().and_then(|h| h.using::<AlertButtonsCap>(ALERT_BUTTONS)) else { return };
    if !button.is_empty() && !buttons.0.press(&button, SENDER) {
        tracing::warn!("the sound level alert button could not be pressed");
    }
}

type St = State<Ctx>;

macro_rules! may {
    ($ctx:expr, $conn:expr, $headers:expr, $perm:literal) => {
        match guard(&$ctx.api, $conn, &$headers, $perm).await {
            Ok(who) => who,
            Err(r) => return r,
        }
    };
}

async fn state(State(ctx): St, conn: Ext, headers: HeaderMap) -> Response {
    may!(ctx, conn, headers, "session.view");
    let buttons: Vec<Value> = ctx
        .api
        .host
        .as_ref()
        .and_then(|h| h.using::<AlertButtonsCap>(ALERT_BUTTONS))
        .map_or_else(Vec::new, |b| b.0.buttons().into_iter().map(|(id, name)| json!({"id": id, "name": name})).collect());
    let (root, meters) = (ctx.log.root().to_owned(), ctx.api.settings.get_value()["metering"].clone());
    let sessions = tokio::task::spawn_blocking(move || spllog::trends(&root, &meters)).await.unwrap_or_default();
    Json(json!({"config": spllog::normalize(&ctx.api.settings.get_value()["levels"]), "status": ctx.log.status(), "sessions": sessions, "buttons": buttons})).into_response()
}

/// Save the setting. What the body leaves out is kept.
async fn save(State(ctx): St, conn: Ext, req: Request) -> Response {
    let who = may!(ctx, conn, req.headers(), "audio.manage");
    let payload = match body_of(req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let saved = change_settings(&ctx.api.settings, move |cfg| {
        let mut merged = cfg["levels"].as_object().cloned().unwrap_or_default();
        merged.extend(payload.as_object().cloned().unwrap_or_default());
        cfg["levels"] = spllog::normalize(&Value::Object(merged));
        Ok(())
    })
    .await;
    let cfg = match saved {
        Ok(((), all)) => all["levels"].clone(),
        Err(r) => return r,
    };
    ctx.api.acc.record(&who, "audio.levels", "Changed the sound log and alerts", "", Some(cfg.clone())).await;
    Json(json!({"config": cfg, "status": ctx.log.status()})).into_response()
}

fn not_there() -> Response {
    detail(404, "That report is not there.")
}

/// The rows of one service and the meters' setting, rehearsal seconds left out unless asked for.
async fn rows_of(ctx: &Ctx, id: String, rehearsal: bool) -> Option<(Value, Vec<Value>, usize)> {
    let root = ctx.log.root().to_owned();
    let (head, mut rows) = tokio::task::spawn_blocking(move || mixreport::read_session(&root, &id)).await.ok().flatten()?;
    let all = rows.len();
    if !rehearsal {
        rows.retain(|r| r["r"].is_null());
    }
    let left_out = all - rows.len();
    Some((head, rows, left_out))
}

#[derive(serde::Deserialize)]
struct Which {
    #[serde(default)]
    rehearsal: i64,
    #[serde(default)]
    by: String,
}

async fn session(State(ctx): St, conn: Ext, headers: HeaderMap, UrlPath(id): UrlPath<String>, Query(which): Query<Which>) -> Response {
    may!(ctx, conn, headers, "session.view");
    let Some((head, rows, left_out)) = rows_of(&ctx, id.clone(), which.rehearsal != 0).await else { return not_there() };
    let meters = ctx.api.settings.get_value()["metering"].clone();
    let Ok(report) = tokio::task::spawn_blocking(move || spllog::report(&rows, &meters)).await else { return detail(500, "The report could not be made.") };
    Json(json!({"id": id, "started": head["started"], "label": head["label"].as_str().unwrap_or(""), "rehearsal_seconds": left_out, "report": report})).into_response()
}

async fn csv(State(ctx): St, conn: Ext, headers: HeaderMap, UrlPath(id): UrlPath<String>, Query(which): Query<Which>) -> Response {
    may!(ctx, conn, headers, "session.view");
    let Some((_, rows, _)) = rows_of(&ctx, id.clone(), which.rehearsal != 0).await else { return not_there() };
    let (meters, zone, by_item) = (ctx.api.settings.get_value()["metering"].clone(), ctx.log.zone(), which.by == "item");
    let made = tokio::task::spawn_blocking(move || if by_item { spllog::csv_items(&rows, &meters) } else { spllog::csv_seconds(&rows, &meters, zone) }).await;
    let Ok(text) = made else { return detail(500, "The report could not be made.") };
    let mut resp = Response::new(Body::from(text));
    let h = resp.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/csv; charset=utf-8"));
    // `read_session` found it, so the id is letters, digits and dashes.
    let what = if by_item { "sound-by-item" } else { "sound-level" };
    if let Ok(v) = HeaderValue::from_str(&format!("attachment; filename=\"{what}-{id}.csv\"")) {
        h.insert(header::CONTENT_DISPOSITION, v);
    }
    resp
}

pub fn routes(ctx: Ctx) -> Router {
    Router::new()
        .route("/api/admin/levels", get(state).post(save))
        .route("/api/admin/levels/sessions/{sid}", get(session))
        .route("/api/admin/levels/sessions/{sid}/csv", get(csv))
        .with_state(ctx)
}
