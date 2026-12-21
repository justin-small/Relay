//! The operator's view of each building's captions (#1025): what each is doing and costing, and what each other building captions
//! (`GET /api/admin/captions/buildings`, `PUT /api/admin/captions/buildings/{building}`). Start, Stop, languages and recordings are the
//! first building's routes with `?building=`.

use axum::extract::{Path, Request, State};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Map, Value};

use crate::accounts::detail;
use crate::campus::{Site, BLOCK};
use crate::captions::{change_settings, guard, Api, Ext};

const NOT_VALID: &str = "That request is not valid.";
/// As many schedules as one building may follow.
const SCHEDULES_MAX: usize = 50;

fn row(site: &Site, church: &Value) -> Value {
    let cfg = site.settings.get();
    let status = site.captions.status();
    let lane = match &cfg["audio_lane"] {
        Value::String(s) if s == crate::campus::NO_LANE => String::new(),
        Value::String(s) => s.trim().to_lowercase().trim_start_matches("lane").trim().to_owned(),
        Value::Null => String::new(),
        other => other.to_string(),
    };
    // The first building's schedules are `engine_schedules`, which names every schedule until the operator picks.
    let picked = if site.first { church["engine_schedules"].clone() } else { cfg["engine_schedules"].clone() };
    json!({
        "ref": site.building,
        "name": site.name,
        "first": site.first,
        "running": status["running"],
        "started_at": status["started_at"],
        "captions_running": status["captions_running"],
        "error": status["error"],
        "audio_lane": lane,
        "targets": status["targets"],
        "schedules": picked.as_array().cloned().unwrap_or_default(),
        "cue": cfg["engine_cue"].as_str().unwrap_or(""),
        "schedule": status["schedule"],
        "price_per_hour": status["backend"]["price_per_hour"],
        "viewers": status["viewers"],
    })
}

fn frame(api: &Api) -> Value {
    let church = api.settings.get_value();
    let sites = api.campus.all();
    let schedules: Vec<Value> = church["schedules"].as_array().into_iter().flatten().filter_map(|s| Some(json!({"ref": format!("{}{}", relay_core::schedules::REF_PREFIX, s["id"].as_str()?), "name": s["name"]}))).collect();
    json!({
        "several": sites.len() > 1,
        "buildings": sites.iter().map(|s| row(s, &church)).collect::<Vec<_>>(),
        "schedules": schedules,
    })
}

pub async fn list(State(api): State<Api>, conn: Ext, req: Request) -> Response {
    if let Err(r) = guard(&api, conn, req.headers(), "session.view").await {
        return r;
    }
    api.campus.sync().await;
    Json(frame(&api)).into_response()
}

/// Which permission each field needs.
const FIELDS: [(&str, &str); 3] = [("audio_lane", "audio.manage"), ("schedules", "schedules.manage"), ("cue", "schedules.manage")];

pub async fn update(State(api): State<Api>, Path(building): Path<String>, conn: Ext, req: Request) -> Response {
    let who = match guard(&api, conn, req.headers(), "session.view").await {
        Ok(w) => w,
        Err(r) => return r,
    };
    let payload = match crate::show::body_value(req).await {
        Ok(Value::Object(p)) => p,
        Ok(_) => return detail(422, NOT_VALID),
        Err(r) => return r,
    };
    if FIELDS.iter().any(|(field, perm)| payload.contains_key(*field) && !who.user.can(perm)) {
        return detail(403, "Not allowed");
    }
    let site = match api.site(&building).await {
        Ok(s) if !s.first => s,
        // The first building's captions are set on the Captions page, as they always were.
        Ok(_) => return detail(400, "The first building is set up on the Captions page."),
        Err(r) => return r,
    };
    let mut patch = Map::new();
    if let Some(lane) = payload.get("audio_lane") {
        let text = lane.as_str().map_or_else(|| lane.to_string(), str::to_owned);
        let text = text.trim();
        if !(text.is_empty() || text.parse::<u8>().is_ok_and(|n| (1..=32).contains(&n))) {
            return detail(400, "Pick an audio lane from 1 to 32.");
        }
        patch.insert("audio_lane".to_owned(), json!(text));
    }
    if let Some(picked) = payload.get("schedules") {
        let known = api.settings.get_value()["schedules"].clone();
        let Some(list) = picked.as_array().filter(|a| a.len() <= SCHEDULES_MAX) else { return detail(422, NOT_VALID) };
        let list: Vec<&str> = list.iter().filter_map(Value::as_str).filter(|r| relay_core::schedules::find(&known, r).is_some()).collect();
        patch.insert("engine_schedules".to_owned(), json!(list));
    }
    if let Some(cue) = payload.get("cue") {
        let Some(cue) = cue.as_str().filter(|c| c.len() <= 200) else { return detail(422, NOT_VALID) };
        patch.insert("engine_cue".to_owned(), json!(cue));
    }
    if !patch.is_empty() {
        let (key, lane_changed) = (site.building.clone(), patch.contains_key("audio_lane"));
        let saved = change_settings(&api.settings, move |cfg| {
            let merged = relay_config::settings::merge(&cfg[BLOCK], &json!({key: patch}));
            cfg[BLOCK] = merged;
            Ok(())
        })
        .await;
        if let Err(r) = saved {
            return r;
        }
        api.acc.record(&who, "settings.change", &format!("Changed captions in {}", site.name), "", None).await;
        if lane_changed && site.captions.running() {
            site.captions.restart().await;
        }
        site.scheduler.poke().await;
        site.captions.push_status();
    }
    Json(frame(&api)).into_response()
}
