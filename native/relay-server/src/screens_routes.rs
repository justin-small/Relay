//! The Screens page's routes (#767): `app/main.py`'s `/api/admin/screens*` and `/api/admin/places*`, on `relay_show::screens`. One
//! record per physical display: what it shows now, what it should show, a hand-held override and a flash. A flash goes through the
//! Rust alerts and "open now" through the scheduler, so they are mounted with both.


use std::sync::Arc;

use axum::extract::{Path, Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use relay_core::caps::{ContentCap, SIGNAGE_CONTENT};
use relay_core::schedules::{self, REF_PREFIX};
use relay_show::screens::{self, Error};
use serde_json::{json, Map, Value};

use crate::accounts::{detail, Caller};
use crate::captions::{change_settings, guard, Api, Ext};
use crate::schedules_routes::body_of;

pub struct Ctx {
    api: Api,
    show: crate::show::Api,
}

type St = State<Arc<Ctx>>;

impl Ctx {
    fn signage(&self) -> Option<Arc<ContentCap>> {
        self.api.host.as_ref()?.using::<ContentCap>(SIGNAGE_CONTENT)
    }
}

/// The screens that change with a named schedule, for the Schedules page's "used by" (and so its refusal to delete one).
pub fn offer_schedule_users(host: &relay_core::Host, show: &crate::show::Api) {
    let screens = Arc::clone(&show.screens);
    let users = relay_core::caps::ScheduleUsers(Box::new(move |named: String| {
        let screens = Arc::clone(&screens);
        Box::pin(async move {
            let rows = screens.listing().await.unwrap_or_default();
            rows.iter()
                .filter(|r| r["during_schedule"] == named.as_str() && r["during_kind"].as_str().is_some_and(|k| !k.is_empty()))
                .map(|r| json!({"where": "Screens", "what": r["name"].as_str().unwrap_or("")}))
                .collect()
        })
    }));
    host.provide("core", &format!("{}screens", relay_core::caps::SCHEDULE_USERS_PREFIX), Arc::new(users));
}

fn now() -> i64 {
    relay_captions::clock::wall() as i64
}

pub(crate) fn failed(e: Error) -> Response {
    match e {
        Error::Refused(key) => {
            let status = if key.starts_with("no_") { StatusCode::NOT_FOUND } else { StatusCode::BAD_REQUEST };
            (status, Json(json!({"error": screens::sentence(key)}))).into_response()
        }
        Error::Unavailable(why) => {
            tracing::error!("the screens could not be read or changed: {why}");
            detail(503, "The database is down.")
        }
    }
}

/// The Screens page: places, their screens with what each shows, and what a screen can be set to.
async fn frame(ctx: &Ctx) -> Result<Value, Error> {
    let cfg = ctx.api.settings.get_value();
    let signage = ctx.signage();
    let boards: Vec<(String, Value)> = cfg["boards"].as_array().into_iter().flatten().filter_map(|b| Some((b["id"].as_str()?.to_owned(), b["name"].clone()))).collect();
    let playlists: Vec<(String, Value)> = match &signage {
        Some(s) => s.0.playlists().await.unwrap_or_default().iter().map(|p| (p["id"].as_i64().map_or_else(|| p["id"].as_str().unwrap_or("").to_owned(), |n| n.to_string()), p["name"].clone())).collect(),
        None => Vec::new(),
    };
    let (at, tz) = (now(), schedules::clean_zone(cfg["timezone"].as_str().unwrap_or("")).to_owned());
    let named: Vec<Value> = cfg["schedules"].as_array().cloned().unwrap_or_default();
    let all = cfg["schedules"].clone();
    let open = |wanted: &str| ctx.api.scheduler.with_plan(|plan| schedules::is_open_ref(&all, wanted, at, &tz, plan));
    let mut rows = Vec::new();
    for r in ctx.show.screens.listing().await? {
        let shows = relay_core::screens::showing(&r, open, signage.is_some());
        let list = if shows["kind"] == "board" { &boards } else { &playlists };
        let label = list.iter().find(|(id, _)| shows["ref"] == id.as_str()).map_or(json!(""), |(_, n)| n.clone());
        let mut links = Vec::new();
        if let Some(s) = &signage {
            let path = s.0.screen_path(r["id"].as_i64().unwrap_or(0)).await.unwrap_or_default();
            if !path.is_empty() {
                links.push(path);
            }
        }
        links.extend(r["keys"].as_array().into_iter().flatten().filter_map(Value::as_str).filter_map(|k| k.strip_prefix("alert:")).map(|a| format!("/screen?alert={a}")));
        let mut now_shows = shows.as_object().cloned().unwrap_or_default();
        now_shows.insert("label".to_owned(), label);
        rows.push(json!({
            "id": r["id"], "ref": r["ref"], "name": r["name"], "kind": r["kind"], "place_id": r["place_id"], "place": r["place"], "address": r["address"], "last_seen": r["last_seen"],
            "online": screens::online(&r, relay_captions::clock::wall()),
            "normal": {"kind": r["normal_kind"], "ref": r["normal_ref"]},
            "during": {"kind": r["during_kind"], "ref": r["during_ref"]},
            "schedule": r["during_schedule"],
            "hold": {"kind": r["hold_kind"], "ref": r["hold_ref"]},
            "now": now_shows,
            "links": links,
        }));
    }
    let pick = |list: &[(String, Value)]| list.iter().map(|(id, name)| json!({"id": id, "name": name})).collect::<Vec<_>>();
    Ok(json!({
        "places": ctx.show.screens.places().await?,
        "buildings": ctx.show.org.buildings().await?,
        "screens": rows,
        "signage_on": signage.is_some(),
        "boards": pick(&boards),
        "playlists": pick(&playlists),
        "schedules": named.iter().map(|s| json!({"ref": format!("{REF_PREFIX}{}", s["id"].as_str().unwrap_or("")), "name": s["name"]})).collect::<Vec<_>>(),
        "limits": {"name": screens::NAME_MAX},
        "now": relay_captions::clock::wall(),
    }))
}

/// The page's data after a change, audited when it worked.
async fn done(ctx: &Ctx, who: &Caller, outcome: Result<(), Error>, action: &str, said: &str, target: &str) -> Response {
    if let Err(e) = outcome {
        return failed(e);
    }
    ctx.api.acc.record(who, action, said, target, None).await;
    match frame(ctx).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => failed(e),
    }
}

/// `{"kind", "ref"}` as a pair; `None` when the body does not mention it.
fn pair(raw: Option<&Value>) -> Option<(String, String)> {
    let o = raw?.as_object()?;
    let s = |k: &str| o.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
    Some((s("kind"), s("ref")))
}

/// A screen set to show a playlist gets a player when it has none.
async fn prepare_signage(ctx: &Ctx, sid: i64) -> Result<(), Error> {
    let (Some(signage), Some(core)) = (ctx.signage(), ctx.show.screens.get(sid).await?) else { return Ok(()) };
    if ["normal_kind", "during_kind", "hold_kind"].iter().any(|k| core[*k] == "signage") {
        if let Err(e) = signage.0.ensure_screen(&core).await {
            tracing::error!("signage made no player for screen {sid}: {}", e.0);
        }
    }
    Ok(())
}

/// Returns the screen's id afterwards: naming it as another screen merges it into that one.
async fn apply(ctx: &Ctx, mut sid: i64, payload: &Map<String, Value>) -> Result<i64, Error> {
    let screens = &ctx.show.screens;
    // The name first: a refused one must leave the rest as it was, and a merge must not drop the rest of the edit.
    if let Some(name) = payload.get("name") {
        sid = screens.rename(sid, name.as_str().unwrap_or(""), false).await?;
    }
    if let Some(place) = payload.get("place_id") {
        screens.set_place(sid, place.as_i64()).await?;
    }
    if ["normal", "during", "schedule"].iter().any(|k| payload.contains_key(*k)) {
        let (normal, during) = (pair(payload.get("normal")), pair(payload.get("during")));
        screens.set_shows(sid, normal.as_ref().map(|(k, r)| (k.as_str(), r.as_str())), during.as_ref().map(|(k, r)| (k.as_str(), r.as_str())), payload.get("schedule").and_then(Value::as_str)).await?;
    }
    prepare_signage(ctx, sid).await?;
    Ok(sid)
}

/// "Test from Relay" on a screen that listens for alerts: a panel by its id, a browser by its alert name.
async fn flash(ctx: &Ctx, core: &Value) -> Result<usize, Error> {
    let mut took = 0;
    for key in ctx.show.screens.keys(core["id"].as_i64().unwrap_or(0)).await? {
        if let Some(panel) = key.strip_prefix("panel:") {
            took += ctx.show.alerts.test(Some(&json!(panel)), None).unwrap_or(0);
        }
    }
    if core["kind"] == "browser" {
        // By the addresses it opened, which a rename does not change.
        let keys = ctx.show.screens.keys(core["id"].as_i64().unwrap_or(0)).await?;
        let mut names: Vec<&str> = keys.iter().filter_map(|k| k.strip_prefix("alert:")).collect();
        if names.is_empty() {
            names.extend(core["name"].as_str());
        }
        for name in names {
            took += ctx.show.alerts.test(None, Some(&json!(name))).unwrap_or(0);
        }
    }
    Ok(took)
}

macro_rules! managed {
    ($ctx:expr, $conn:expr, $headers:expr) => {
        match guard(&$ctx.api, $conn, $headers, "screens.manage").await {
            Ok(w) => w,
            Err(r) => return r,
        }
    };
}

macro_rules! body {
    ($req:expr) => {
        match body_of($req).await {
            Ok(p) => p.as_object().cloned().unwrap_or_default(),
            Err(r) => return r,
        }
    };
}

async fn list(State(ctx): St, conn: Ext, headers: HeaderMap) -> Response {
    if let Err(r) = guard(&ctx.api, conn, &headers, "screens.view").await {
        return r;
    }
    match frame(&ctx).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => failed(e),
    }
}

async fn update(State(ctx): St, Path(sid): Path<i64>, conn: Ext, req: Request) -> Response {
    let who = managed!(ctx, conn, req.headers());
    let payload = body!(req);
    let saved = match apply(&ctx, sid, &payload).await {
        Ok(id) => id,
        Err(e) => return failed(e),
    };
    ctx.api.acc.record(&who, "screens.change", "Changed a screen", &sid.to_string(), None).await;
    match frame(&ctx).await {
        Ok(mut v) => {
            v["saved"] = json!(saved);
            Json(v).into_response()
        }
        Err(e) => failed(e),
    }
}

async fn remove(State(ctx): St, Path(sid): Path<i64>, conn: Ext, headers: HeaderMap) -> Response {
    let who = managed!(ctx, conn, &headers);
    let outcome = ctx.show.screens.delete(sid).await;
    done(&ctx, &who, outcome, "screens.delete", "Deleted a screen", &sid.to_string()).await
}

async fn hold(State(ctx): St, Path(sid): Path<i64>, conn: Ext, req: Request) -> Response {
    let who = managed!(ctx, conn, req.headers());
    let payload = Value::Object(body!(req));
    let (kind, ref_) = pair(Some(&payload)).unwrap_or_default();
    let mut outcome = ctx.show.screens.set_hold(sid, &kind, &ref_).await;
    if outcome.is_ok() {
        outcome = prepare_signage(&ctx, sid).await;
    }
    done(&ctx, &who, outcome, "screens.hold", "Put something on a screen by hand", &sid.to_string()).await
}

async fn unhold(State(ctx): St, Path(sid): Path<i64>, conn: Ext, headers: HeaderMap) -> Response {
    let who = managed!(ctx, conn, &headers);
    let outcome = ctx.show.screens.set_hold(sid, "", "").await;
    done(&ctx, &who, outcome, "screens.hold", "Returned a screen to its schedule", &sid.to_string()).await
}

async fn flash_screen(State(ctx): St, Path(sid): Path<i64>, conn: Ext, headers: HeaderMap) -> Response {
    let who = managed!(ctx, conn, &headers);
    let took = match ctx.show.screens.get(sid).await {
        Ok(Some(core)) => flash(&ctx, &core).await,
        Ok(None) => Err(Error::Refused("no_screen")),
        Err(e) => Err(e),
    };
    match took {
        Ok(took) => {
            ctx.api.acc.record(&who, "screens.flash", "Flashed a screen", &sid.to_string(), None).await;
            Json(json!({ "took": took })).into_response()
        }
        Err(e) => failed(e),
    }
}

async fn place_create(State(ctx): St, conn: Ext, req: Request) -> Response {
    let who = managed!(ctx, conn, req.headers());
    let payload = body!(req);
    let name = payload.get("name").and_then(Value::as_str).unwrap_or("");
    // A place goes in the building the operator picked; with none picked, in the church's first building.
    let outcome = match payload.get("building_id").and_then(Value::as_i64) {
        Some(building) => ctx.show.screens.place_add_in(name, building).await,
        None => ctx.show.screens.place_add(name).await,
    }
    .map(|_| ());
    done(&ctx, &who, outcome, "screens.place_create", "Added a place", "").await
}

/// A board keeps its place's name as it was saved: carry a change over. `name` is `None` when the place is gone.
async fn carry_to_boards(ctx: &Ctx, pid: i64, name: Option<&str>) {
    let place = screens::place_ref(pid);
    let name = name.map(str::to_owned);
    let done = change_settings(&ctx.api.settings, move |cfg| {
        for b in cfg["boards"].as_array_mut().into_iter().flatten() {
            if b["place_ref"] == place.as_str() {
                b["place"] = json!(name.as_deref().unwrap_or(""));
                if name.is_none() {
                    b["place_ref"] = json!("");
                }
            }
        }
        Ok(())
    })
    .await;
    if done.is_err() {
        tracing::error!("the boards in a changed place were not saved");
    }
}

async fn place_update(State(ctx): St, Path(pid): Path<i64>, conn: Ext, req: Request) -> Response {
    let who = managed!(ctx, conn, req.headers());
    let payload = body!(req);
    let outcome = ctx.show.screens.place_rename(pid, payload.get("name").and_then(Value::as_str).unwrap_or("")).await;
    if outcome.is_ok() {
        let places = ctx.show.screens.places().await.unwrap_or_default();
        if let Some(name) = places.iter().find(|p| p["id"] == pid).and_then(|p| p["name"].as_str()) {
            carry_to_boards(&ctx, pid, Some(name)).await;
        }
    }
    done(&ctx, &who, outcome, "screens.place_change", "Renamed a place", &pid.to_string()).await
}

async fn place_remove(State(ctx): St, Path(pid): Path<i64>, conn: Ext, headers: HeaderMap) -> Response {
    let who = managed!(ctx, conn, &headers);
    let outcome = ctx.show.screens.place_delete(pid).await;
    if outcome.is_ok() {
        carry_to_boards(&ctx, pid, None).await;
        ctx.show.alerts.forget_place(&screens::place_ref(pid));
    }
    done(&ctx, &who, outcome, "screens.place_delete", "Deleted a place", &pid.to_string()).await
}

async fn place_flash(State(ctx): St, Path(pid): Path<i64>, conn: Ext, headers: HeaderMap) -> Response {
    let who = managed!(ctx, conn, &headers);
    let found = match ctx.show.screens.in_place_rows(pid).await {
        Ok(rows) => rows,
        Err(e) => return failed(e),
    };
    let mut took = 0;
    for row in found {
        match flash(&ctx, &row).await {
            Ok(n) => took += n,
            Err(e) => return failed(e),
        }
    }
    ctx.api.acc.record(&who, "screens.flash", "Flashed every screen in a place", &pid.to_string(), None).await;
    Json(json!({ "took": took })).into_response()
}

pub fn routes(api: Api, show: crate::show::Api) -> Router {
    Router::new()
        .route("/api/admin/screens", get(list))
        .route("/api/admin/screens/{sid}", put(update).delete(remove))
        .route("/api/admin/screens/{sid}/hold", put(hold).delete(unhold))
        .route("/api/admin/screens/{sid}/flash", post(flash_screen))
        .route("/api/admin/places", post(place_create))
        .route("/api/admin/places/{pid}", put(place_update).delete(place_remove))
        .route("/api/admin/places/{pid}/flash", post(place_flash))
        .with_state(Arc::new(Ctx { api, show }))
}
