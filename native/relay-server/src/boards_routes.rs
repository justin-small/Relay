//! Boards (#767): `app/main.py`'s `/board/{bid}`, `/board/{bid}/_/data`, `/board/{bid}/_/press/{item_id}` and `/api/admin/boards*`, on
//! the rules of `relay_show::boards`. A module's widgets, follow source and presses are asked for by name (`board.widgets.<id>`,
//! `board.fetch.<id>`, `board.press.<id>`, `board.follow.<source>`).


use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex, PoisonError};

use relay_audio::channels::Channel;
use std::time::{Duration, Instant};

use axum::extract::{Path, RawQuery, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use relay_core::caps::{BoardBuildings, BoardFetch, BoardFollow, BoardPress, BoardWidgets, ContentCap, Pressing, BOARD_BUILDINGS, BOARD_FETCH, BOARD_FOLLOW, BOARD_PRESS, BOARD_WIDGETS, SIGNAGE_CONTENT};
use relay_core::module::Host;
use relay_core::schedules;
use relay_core::timewin::Date;
use relay_show::boards::{self, Choices};
use relay_show::screens::{self, Error};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use crate::accounts::{detail, Accounts, Caller};
use crate::captions::{change_settings, guard, Api, Ext};
use crate::schedules_routes::body_of;

/// At most this many presses from one address in [`PRESS_WINDOW`].
pub const MAX_PRESSES: usize = 20;
pub const PRESS_WINDOW: Duration = Duration::from_secs(10);
/// A screen that has not asked for this long is no longer showing the board.
const SCREEN_GONE: f64 = 15.0;
const MAX_LIVE_SCREENS: usize = 100;
/// How often a polling board screen tells the database it is still there.
const SCREEN_REFRESH: f64 = 15.0;
const MAX_BODY: usize = 64 * 1024;

pub struct Boards {
    pub api: Api,
    pub show: crate::show::Api,
    pub audio: crate::audio::Api,
    pub host: Host,
}

#[derive(Clone)]
struct Seen {
    first: f64,
    last: f64,
    ip: String,
    core: Option<i64>,
    synced: f64,
}

#[derive(Default)]
struct Live {
    screens: BTreeMap<String, Seen>,
    reload: u64,
    /// A page chosen by hand: `(page, the key of what decided the page then)`.
    held: Option<(String, String)>,
    last: Option<String>,
}

struct Ctx {
    b: Boards,
    live: Mutex<HashMap<String, Live>>,
    presses: Mutex<HashMap<String, Vec<Instant>>>,
    revisions: Mutex<Option<Revisions>>,
}

/// Each board's [`revision`] for one snapshot of the settings: screens ask every second, and a board only changes with its settings.
struct Revisions {
    of: Arc<Value>,
    by_board: HashMap<String, String>,
}

type St = State<Arc<Ctx>>;

fn wall() -> f64 {
    relay_captions::clock::wall()
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn said(status: StatusCode, error: &str) -> Response {
    (status, Json(json!({"error": error}))).into_response()
}

fn no_store(v: Value) -> Response {
    ([(header::CACHE_CONTROL, "no-store")], Json(v)).into_response()
}

fn not_found() -> Response {
    detail(404, "Not Found")
}

fn stored(ctx: &Ctx) -> Vec<Value> {
    ctx.b.api.settings.get_value()["boards"].as_array().cloned().unwrap_or_default()
}

/// Change the boards as they are saved now, as one step.
async fn change<T: Send + 'static>(ctx: &Ctx, with: impl FnOnce(&mut Vec<Value>) -> Result<T, Response> + Send + 'static) -> Result<T, Response> {
    change_settings(&ctx.b.api.settings, move |cfg| {
        let mut items = cfg["boards"].as_array().cloned().unwrap_or_default();
        let out = with(&mut items)?;
        cfg["boards"] = Value::Array(items);
        Ok(out)
    })
    .await
    .map(|(out, _)| out)
}

// ------------------------------------------------------------------------------------------------------------------ widgets
/// The running modules' widgets, cleaned. A type that does not start with the module's id, or whose press permission the module does
/// not declare, is left out.
fn module_widgets(ctx: &Ctx) -> Vec<Value> {
    let mut offers = ctx.b.host.using_all::<BoardWidgets>(BOARD_WIDGETS);
    offers.sort_by(|a, b| a.0.cmp(&b.0));
    let modules = ctx.b.api.registry.as_ref().map_or_default(|r| r.modules());
    let mut out = Vec::new();
    for (id, offer) in offers {
        let own: BTreeSet<&str> = modules.iter().filter(|m| m.manifest().id == id).flat_map(|m| m.permissions().iter().map(|p| p.id)).collect();
        for raw in (offer.definitions)() {
            match boards::clean_definition(&raw, &id) {
                Some(d) if d["press_permission"].as_str().is_some_and(|p| p.is_empty() || own.contains(p)) => out.push(d),
                _ => tracing::warn!("module {id}: a board widget was left out (bad type or permission)"),
            }
        }
    }
    out
}

/// `[[ref, name]]` for every audio and video channel that has an end going `direction`.
fn route_options(channels: &[Channel], direction: &str) -> Value {
    channels.iter().filter(|c| matches!(c.kind.as_str(), "audio" | "video") && c.ends.iter().any(|e| e.direction == direction)).map(|c| json!([c.reference(), c.shown])).collect()
}

async fn catalogue(ctx: &Ctx) -> Map<String, Value> {
    let cfg = ctx.b.api.settings.get_value();
    let choices = Choices { source_label: relay_core::languages::SOURCE.label.to_owned(), sound_sources: ctx.b.audio.metering.choices() };
    let mut cat = boards::catalogue(&choices, &module_widgets(ctx), cfg["boards"].as_array().map_or(&[][..], Vec::as_slice));
    let channels = ctx.b.audio.channels.listing("").await.unwrap_or_default();
    let (to, from) = (route_options(&channels, "destination"), route_options(&channels, "source"));
    if let Some(fields) = cat.get_mut("route").and_then(|d| d["fields"].as_array_mut()) {
        for f in fields {
            match f["key"].as_str() {
                Some("destination") => f["options"] = to.clone(),
                Some("source") => f["options"] = from.clone(),
                _ => {}
            }
        }
    }
    cat
}

/// What the modules follow now, bounded: `{source: {"name", "connected", "now", "suggest"}}`.
fn follow_sources(ctx: &Ctx) -> Map<String, Value> {
    const KEYS: [&str; 3] = ["presentation", "group", "label"];
    let cut = |v: &Value, n: usize| v.as_str().unwrap_or("").chars().take(n).collect::<String>();
    let mut out = Map::new();
    for (id, offer) in ctx.b.host.using_all::<BoardFollow>(BOARD_FOLLOW) {
        let Some(got) = (offer.0)().filter(Value::is_object) else { continue };
        let now: Map<String, Value> = KEYS.iter().map(|k| ((*k).to_owned(), json!(cut(&got["now"][*k], 80)))).collect();
        let suggest: Map<String, Value> = KEYS
            .iter()
            .map(|k| {
                let list: Vec<String> = got["suggest"][*k].as_array().into_iter().flatten().filter(|v| v.as_str().is_some_and(|s| !s.trim().is_empty())).map(|v| cut(v, 80)).take(200).collect();
                ((*k).to_owned(), json!(list))
            })
            .collect();
        let name = cut(&got["name"], 40);
        out.insert(id.clone(), json!({"name": if name.is_empty() { id } else { name }, "connected": got["connected"] == true, "now": now, "suggest": suggest}));
    }
    out
}

// ------------------------------------------------------------------------------------------------------------------ what shows now
fn zone(cfg: &Value) -> String {
    schedules::clean_zone(cfg["timezone"].as_str().unwrap_or("")).to_owned()
}

/// Which page the board shows now, unless someone chose one by hand: that holds until what decides the page changes.
fn state(ctx: &Ctx, board: &Value, follow: Option<&Map<String, Value>>) -> Value {
    let cfg = ctx.b.api.settings.get_value();
    let tz = zone(&cfg);
    let (date, minute) = schedules::local_of_utc((wall() as i64).div_euclid(60), &tz);
    let now_following = (board["rotation"]["mode"] == "follow").then(|| {
        let all = follow.map_or_else(|| follow_sources(ctx), Clone::clone);
        all.get(board["rotation"]["follow"]["source"].as_str().unwrap_or("")).filter(|s| s["connected"] == true).map(|s| s["now"].clone())
    });
    let named = &cfg["schedules"];
    let open = |wanted: &str, date: Date, minute: i64| ctx.b.api.scheduler.with_plan(|plan| schedules::is_open_ref(named, wanted, schedules::localize(date, minute, &tz) * 60, &tz, plan));
    let id = board["id"].as_str().unwrap_or("");
    let mut live = lock(&ctx.live);
    let live = live.entry(id.to_owned()).or_default();
    let mut cur = boards::current(board, date, minute, now_following.flatten().as_ref(), live.last.as_deref(), Some(&open));
    let ids: Vec<&str> = board["pages"].as_array().into_iter().flatten().filter_map(|p| p["id"].as_str()).collect();
    if live.held.as_ref().is_some_and(|(page, key)| cur["key"] != key.as_str() || !ids.contains(&page.as_str())) {
        live.held = None;
    }
    if let Some((page, _)) = &live.held {
        cur["page"] = json!(page);
        cur["rotate"] = Value::Null;
        cur["override"] = json!(true);
        cur["why"] = json!(format!("Chosen by hand: {}, until the next change", boards::show_label(board, page, true)));
    }
    if cur["rotate"].is_null() {
        live.last = cur["page"].as_str().map(str::to_owned);
    }
    cur
}

/// The screens asking for this board, named from the core screen each one is.
fn screens_of(ctx: &Ctx, bid: &str, names: &Map<String, Value>) -> Vec<Value> {
    let now = wall();
    let mut rows: Vec<(bool, String, f64, Value)> = {
        let mut live = lock(&ctx.live);
        let live = live.entry(bid.to_owned()).or_default();
        live.screens.retain(|_, s| now - s.last <= SCREEN_GONE);
        live.screens
            .iter()
            .map(|(id, s)| {
                let name = names.get(id).and_then(Value::as_str).unwrap_or("").to_owned();
                (name.is_empty(), name.to_lowercase(), s.first, json!({"id": id, "name": name, "ip": s.ip, "since": s.first}))
            })
            .collect()
    };
    rows.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)).then(a.2.total_cmp(&b.2)));
    rows.into_iter().map(|r| r.3).collect()
}

async fn live_view(ctx: &Ctx) -> Value {
    let follow = follow_sources(ctx);
    let names = ctx.b.show.screens.names_by_key("board:").await.unwrap_or_default();
    let mut out = Map::new();
    for b in stored(ctx) {
        let Some(id) = b["id"].as_str().map(str::to_owned) else { continue };
        let st = state(ctx, &b, Some(&follow));
        let screens = screens_of(ctx, &id, &names);
        out.insert(id, json!({"page": st["page"], "rotate": st["rotate"], "why": st["why"], "override": st["override"] == true, "screens": screens}));
    }
    json!({"live": out, "follow": follow, "now": wall()})
}

// ------------------------------------------------------------------------------------------------------------------ the admin page
/// Each board's `place` text is a core place: make it when it is new, and keep its ref and current name on the board.
async fn link_places(ctx: &Ctx) {
    let unlinked = |b: &Value| b["place"].as_str().is_some_and(|p| !p.is_empty()) && b["place_ref"].as_str().is_none_or(str::is_empty);
    let mut found = Vec::new();
    for b in stored(ctx).iter().filter(|b| unlinked(b)) {
        if let Ok(place) = ctx.b.show.screens.place_add(b["place"].as_str().unwrap_or("")).await {
            found.push((b["id"].clone(), b["place"].clone(), place));
        }
    }
    if found.is_empty() {
        return;
    }
    let saved = change(ctx, move |items| {
        for (id, was, place) in found {
            // A board changed since it was read keeps what it has now.
            for b in items.iter_mut().filter(|b| b["id"] == id && b["place"] == was && unlinked(b)) {
                b["place"] = place["name"].clone();
                b["place_ref"] = place["ref"].clone();
            }
        }
        Ok(())
    })
    .await;
    if saved.is_err() {
        tracing::error!("the boards' places were not saved");
    }
}

async fn frame(ctx: &Ctx) -> Value {
    link_places(ctx).await;
    let cat = catalogue(ctx).await;
    let cfg = ctx.b.api.settings.get_value();
    let named: Vec<Value> = cfg["schedules"].as_array().into_iter().flatten().map(|s| json!({"ref": format!("{}{}", schedules::REF_PREFIX, s["id"].as_str().unwrap_or("")), "name": s["name"]})).collect();
    let pairs = |list: &[(&str, &str)]| list.iter().map(|(k, v)| ((*k).to_owned(), json!(v))).collect::<Map<String, Value>>();
    let mut listed = stored(ctx);
    for b in &mut listed {
        let rev = revision(b);
        b["rev"] = json!(rev); // sent back with a save of the pages
    }
    let mut out = json!({
        "boards": listed,"catalogue": cat.values().collect::<Vec<_>>(), "templates": boards::templates(&cat),
        "days": pairs(&boards::DAYS), "matches": pairs(&boards::MATCHES), "max_pages": boards::MAX_PAGES,
        "schedules": named, "swatches": boards::SWATCHES,
    });
    if let (Some(out), Value::Object(live)) = (out.as_object_mut(), live_view(ctx).await) {
        out.extend(live);
    }
    out
}

async fn viewing(ctx: &Ctx, conn: Ext, headers: &HeaderMap) -> Result<Caller, Response> {
    guard(&ctx.b.api, conn, headers, "boards.view").await
}

async fn managing(ctx: &Ctx, conn: Ext, headers: &HeaderMap) -> Result<Caller, Response> {
    guard(&ctx.b.api, conn, headers, "boards.manage").await
}

async fn audited(ctx: &Ctx, who: &Caller, action: &str, what: &str, target: &str) {
    ctx.b.api.acc.record(who, action, what, target, None).await;
}

async fn list(State(ctx): St, conn: Ext, headers: HeaderMap) -> Response {
    match viewing(&ctx, conn, &headers).await {
        Ok(_) => Json(frame(&ctx).await).into_response(),
        Err(r) => r,
    }
}

async fn live(State(ctx): St, conn: Ext, headers: HeaderMap) -> Response {
    match viewing(&ctx, conn, &headers).await {
        Ok(_) => Json(live_view(&ctx).await).into_response(),
        Err(r) => r,
    }
}

enum Make {
    New(Value),
    Copy(String),
    Import(Value),
}

/// Add one board: a new one, a copy or an imported file.
async fn add(ctx: &Ctx, who: Caller, make: Make) -> Response {
    let cat = catalogue(ctx).await;
    let done = change(ctx, move |items| {
        let (made, action, what) = match &make {
            Make::New(p) => (boards::create(items, p, &cat), "boards.create", "Added a board"),
            Make::Import(p) => (boards::import_board(items, p, &cat), "boards.import", "Imported a board"),
            Make::Copy(bid) => {
                let Some(board) = boards::find(items, bid) else { return Err(detail(404, "unknown board")) };
                let mut copy = board.clone();
                copy["name"] = json!(format!("{} copy", board["name"].as_str().unwrap_or("")).chars().take(boards::NAME_MAX).collect::<String>());
                (boards::create(items, &copy, &cat), "boards.duplicate", "Copied a board")
            }
        };
        let new = made.map_err(|e| said(StatusCode::BAD_REQUEST, &e.0))?;
        let id = new["id"].as_str().unwrap_or("").to_owned();
        items.push(new);
        Ok((id, action, what))
    })
    .await;
    let (id, action, what) = match done {
        Ok(d) => d,
        Err(r) => return r,
    };
    audited(ctx, &who, action, what, &id).await;
    let mut out = frame(ctx).await;
    out["saved"] = json!(id);
    Json(out).into_response()
}

async fn create(State(ctx): St, conn: Ext, req: Request) -> Response {
    let who = match managing(&ctx, conn, req.headers()).await {
        Ok(w) => w,
        Err(r) => return r,
    };
    match body_of(req).await {
        Ok(p) => add(&ctx, who, Make::New(p)).await,
        Err(r) => r,
    }
}

async fn import(State(ctx): St, conn: Ext, req: Request) -> Response {
    let who = match managing(&ctx, conn, req.headers()).await {
        Ok(w) => w,
        Err(r) => return r,
    };
    match body_of(req).await {
        Ok(p) => add(&ctx, who, Make::Import(p)).await,
        Err(r) => r,
    }
}

async fn duplicate(State(ctx): St, Path(bid): Path<String>, conn: Ext, headers: HeaderMap) -> Response {
    match managing(&ctx, conn, &headers).await {
        Ok(who) => add(&ctx, who, Make::Copy(bid)).await,
        Err(r) => r,
    }
}

async fn update(State(ctx): St, Path(bid): Path<String>, conn: Ext, req: Request) -> Response {
    let who = match managing(&ctx, conn, req.headers()).await {
        Ok(w) => w,
        Err(r) => return r,
    };
    let payload = match body_of(req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let cat = catalogue(&ctx).await;
    let target = bid.clone();
    let done = change(&ctx, move |items| {
        let Some(at) = items.iter().position(|b| b["id"] == target.as_str()) else { return Err(detail(404, "unknown board")) };
        if payload["rev"].as_str().is_some_and(|rev| rev != revision(&items[at])) {
            return Err(said(StatusCode::CONFLICT, "Someone else saved this board since you opened it. Reload the page, then make your changes again."));
        }
        items[at] = boards::update(&items[at], &payload, &cat).map_err(|e| said(StatusCode::BAD_REQUEST, &e.0))?;
        if payload.get("place").is_some() {
            items[at]["place_ref"] = json!(""); // a new place text is looked up again by `frame`
        }
        Ok(())
    })
    .await;
    if let Err(r) = done {
        return r;
    }
    audited(&ctx, &who, "boards.change", "Changed a board", &bid).await;
    let mut out = frame(&ctx).await;
    out["board"] = boards::find(&stored(&ctx), &bid).cloned().unwrap_or(Value::Null);
    out["saved"] = json!(bid);
    Json(out).into_response()
}

async fn remove(State(ctx): St, Path(bid): Path<String>, conn: Ext, headers: HeaderMap) -> Response {
    let who = match managing(&ctx, conn, &headers).await {
        Ok(w) => w,
        Err(r) => return r,
    };
    let target = bid.clone();
    let done = change(&ctx, move |items| {
        let before = items.len();
        items.retain(|b| b["id"] != target.as_str());
        if items.len() == before {
            return Err(detail(404, "unknown board"));
        }
        Ok(())
    })
    .await;
    if let Err(r) = done {
        return r;
    }
    lock(&ctx.live).remove(&bid);
    if let Err(Error::Unavailable(why)) = ctx.b.show.screens.forget_board(&bid).await {
        tracing::error!("the screens still name a deleted board: {why}");
    }
    audited(&ctx, &who, "boards.delete", "Deleted a board", &bid).await;
    Json(frame(&ctx).await).into_response()
}

async fn export(State(ctx): St, Path(bid): Path<String>, conn: Ext, headers: HeaderMap) -> Response {
    if let Err(r) = viewing(&ctx, conn, &headers).await {
        return r;
    }
    let Some(board) = boards::find(&stored(&ctx), &bid).cloned() else { return not_found() };
    let name = format!("attachment; filename=\"{}.relayboard.json\"", board["id"].as_str().unwrap_or("board"));
    ([(header::CONTENT_DISPOSITION, name)], Json(boards::export(&board))).into_response()
}

/// Name one of the screens showing a board, or clear its name with `""`.
async fn screen_name(State(ctx): St, Path((bid, sid)): Path<(String, String)>, conn: Ext, req: Request) -> Response {
    let who = match managing(&ctx, conn, req.headers()).await {
        Ok(w) => w,
        Err(r) => return r,
    };
    let payload = match body_of(req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    if boards::find(&stored(&ctx), &bid).is_none() {
        return not_found();
    }
    if !boards::screen_id_ok(&sid) {
        return said(StatusCode::BAD_REQUEST, "That is not a screen.");
    }
    let name = relay_show::layout::text(&payload["name"], boards::SCREEN_NAME_MAX);
    if name.is_empty() {
        return said(StatusCode::BAD_REQUEST, screens::sentence("name"));
    }
    let named = async {
        let core = ctx.b.show.screens.adopt(&format!("board:{sid}"), "", "browser", "", "", true).await?;
        ctx.b.show.screens.rename(core["id"].as_i64().unwrap_or(0), &name, false).await
    };
    match named.await {
        Ok(_) => {}
        Err(Error::Refused(key)) => return said(StatusCode::BAD_REQUEST, screens::sentence(key)),
        Err(Error::Unavailable(why)) => {
            tracing::error!("a board's screen could not be named: {why}");
            return detail(503, "The database is down.");
        }
    }
    if let Some(seen) = lock(&ctx.live).get_mut(&bid).and_then(|l| l.screens.get_mut(&sid)) {
        seen.core = None;
    }
    audited(&ctx, &who, "boards.screen_name", "Named a screen showing a board", &bid).await;
    Json(frame(&ctx).await).into_response()
}

/// Every screen showing the board loads it again within a few seconds.
async fn reload(State(ctx): St, Path(bid): Path<String>, conn: Ext, headers: HeaderMap) -> Response {
    let who = match managing(&ctx, conn, &headers).await {
        Ok(w) => w,
        Err(r) => return r,
    };
    if boards::find(&stored(&ctx), &bid).is_none() {
        return not_found();
    }
    lock(&ctx.live).entry(bid.clone()).or_default().reload += 1;
    audited(&ctx, &who, "boards.reload", "Reloaded a board's screens", &bid).await;
    Json(live_view(&ctx).await).into_response()
}

/// Show one page now, by hand (`{"page": id}`), until what decides the page changes; `{"page": ""}` goes back to it.
async fn page(State(ctx): St, Path(bid): Path<String>, conn: Ext, req: Request) -> Response {
    let who = match managing(&ctx, conn, req.headers()).await {
        Ok(w) => w,
        Err(r) => return r,
    };
    let payload = match body_of(req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let Some(board) = boards::find(&stored(&ctx), &bid).cloned() else { return not_found() };
    let want = payload["page"].as_str().unwrap_or("").to_owned();
    if !want.is_empty() && !board["pages"].as_array().is_some_and(|p| p.iter().any(|p| p["id"] == want.as_str())) {
        return said(StatusCode::BAD_REQUEST, "That page is not on this board.");
    }
    lock(&ctx.live).entry(bid.clone()).or_default().held = None;
    if !want.is_empty() {
        let key = state(&ctx, &board, None)["key"].as_str().unwrap_or("").to_owned();
        lock(&ctx.live).entry(bid.clone()).or_default().held = Some((want, key));
    }
    audited(&ctx, &who, "boards.page", "Chose the page a board shows", &bid).await;
    Json(live_view(&ctx).await).into_response()
}

// ------------------------------------------------------------------------------------------------------------------ the board itself
/// A request on the board: it came over TLS (the operator port) or not.
fn secure(conn: &Ext) -> bool {
    conn.as_ref().is_some_and(|c| c.0.secure)
}

/// Who is signed in, only on the operator port.
async fn signed_in(ctx: &Ctx, conn: &Ext, headers: &HeaderMap) -> Option<Caller> {
    if !secure(conn) {
        return None;
    }
    ctx.b.api.acc.caller(headers, conn.as_ref().map(|c| c.0), None).await.ok()
}

/// The items with what the page draws them by: the kind and the title, or a note when the widget's module is off.
fn drawn(items: &Value, cat: &Map<String, Value>) -> Vec<Value> {
    let mut out = items.as_array().cloned().unwrap_or_default();
    for it in &mut out {
        if let Some(d) = it["type"].as_str().and_then(|t| cat.get(t)) {
            let title = boards::item_title(d, &it["props"]);
            it["kind"] = d["kind"].clone();
            it["title"] = json!(title);
        } else {
            it["kind"] = json!("text");
            it["title"] = json!("");
            it["off"] = json!("This widget's module is off.");
        }
    }
    out
}

/// Changes whenever what a screen draws changes (not the screen names).
fn revision(board: &Value) -> String {
    let body: BTreeMap<&str, &Value> = ["name", "ratio", "cols", "rows", "pages", "rotation"].into_iter().map(|k| (k, &board[k])).collect();
    let digest = Sha256::digest(serde_json::to_vec(&body).unwrap_or_default());
    digest.iter().take(6).map(|b| format!("{b:02x}")).collect()
}

fn cached_revision(ctx: &Ctx, settings: &Arc<Value>, bid: &str, board: &Value) -> String {
    let mut held = lock(&ctx.revisions);
    if held.as_ref().is_none_or(|h| !Arc::ptr_eq(&h.of, settings)) {
        *held = None;
    }
    let held = held.get_or_insert_with(|| Revisions { of: Arc::clone(settings), by_board: HashMap::new() });
    held.by_board.entry(bid.to_owned()).or_insert_with(|| revision(board)).clone()
}

async fn board_page(State(ctx): St, Path(bid): Path<String>, RawQuery(raw): RawQuery, conn: Ext, req: Request) -> Response {
    let Some(board) = boards::find(&stored(&ctx), &bid).cloned() else { return not_found() };
    let edit = serde_urlencoded::from_str::<Vec<(String, String)>>(raw.as_deref().unwrap_or_default()).unwrap_or_default().iter().any(|(k, v)| k == "edit" && v.parse::<i64>().is_ok_and(|n| n != 0));
    let public = board["public"] == true;
    let (parts, _) = req.into_parts();
    let perms: BTreeSet<String> = if public && !edit {
        signed_in(&ctx, &conn, &parts.headers).await.map_or_default(|w| w.user.permissions())
    } else {
        if !secure(&conn) {
            return (StatusCode::NOT_FOUND, Html("Not found")).into_response();
        }
        let need = if edit { "boards.manage" } else { "boards.view" };
        if let Err(r) = Accounts::module_gate(&ctx.b.api.acc, &parts, Some(need)).await {
            return r;
        }
        signed_in(&ctx, &conn, &parts.headers).await.map_or_default(|w| w.user.permissions())
    };
    if edit {
        // Boards are laid out on the Boards page now; an old ?edit=1 link goes there.
        return Redirect::to("/admin#boards").into_response();
    }
    let cat = catalogue(&ctx).await;
    let pages: Vec<Value> = board["pages"].as_array().into_iter().flatten().map(|p| json!({"id": p["id"], "name": p["name"], "items": drawn(&p["items"], &cat)})).collect();
    let page = json!({"id": board["id"], "name": board["name"], "ratio": board["ratio"], "cols": board["cols"], "rows": board["rows"], "public": board["public"], "rev": revision(&board), "pages": pages});
    // Which widget types this person may press (a module's buttons need its permission; a board link needs nothing).
    let press: Vec<&String> = cat.iter().filter(|(_, d)| matches!(d["kind"].as_str(), Some("button" | "fader")) && d["press_permission"].as_str().is_none_or(|p| p.is_empty() || perms.contains(p))).map(|(t, _)| t).collect();
    // Types that change something serious ask for a second tap, with the module's sentence.
    let confirm: Map<String, Value> = cat.iter().filter(|(_, d)| d["confirm"].as_str().is_some_and(|c| !c.is_empty())).map(|(t, d)| (t.clone(), d["confirm"].clone())).collect();
    let data = json!({"board": page, "press": press, "confirm": confirm, "state": state(&ctx, &board, None)});
    let mut resp = Accounts::render_page(&ctx.b.api.acc, "board.html", json!({"data": data, "title": board["name"]}), 200);
    resp.headers_mut().insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    resp
}

/// Tell the database this browser is showing the board, then say where it should go instead, when its screen is set to show a signage
/// playlist or another board (`""` to stay).
async fn goto(ctx: &Ctx, headers: &HeaderMap, board: &Value, sid: &str) -> String {
    let bid = board["id"].as_str().unwrap_or("");
    let Some(seen) = lock(&ctx.live).get(bid).and_then(|l| l.screens.get(sid)).cloned() else { return String::new() };
    let screens_ = &ctx.b.show.screens;
    let mut core_id = seen.core;
    if core_id.is_none() || wall() - seen.synced > SCREEN_REFRESH {
        // A browser opened from a screen's own link (`screen-<id>`) is that screen; any other is adopted by its random id.
        let own = match sid.strip_prefix("screen-").filter(|n| !n.is_empty() && n.len() <= 9 && n.bytes().all(|b| b.is_ascii_digit())).and_then(|n| n.parse::<i64>().ok()) {
            Some(n) => screens_.get(n).await.ok().flatten().and_then(|c| c["id"].as_i64()),
            None => None,
        };
        core_id = match own {
            Some(id) => screens_.touch(id, &seen.ip, bid).await.ok().map(|()| id),
            None => screens_.adopt(&format!("board:{sid}"), board["screen_names"][sid].as_str().unwrap_or(""), "browser", &seen.ip, bid, true).await.ok().and_then(|c| c["id"].as_i64()),
        };
        if let Some(row) = lock(&ctx.live).get_mut(bid).and_then(|l| l.screens.get_mut(sid)) {
            row.core = core_id;
            row.synced = wall();
        }
    }
    let Some(core_id) = core_id else { return String::new() };
    let Ok(Some(core)) = screens_.get(core_id).await else {
        if let Some(row) = lock(&ctx.live).get_mut(bid).and_then(|l| l.screens.get_mut(sid)) {
            row.core = None;
        }
        return String::new();
    };
    let cfg = ctx.b.api.settings.get_value();
    let signage = ctx.b.host.using::<ContentCap>(SIGNAGE_CONTENT);
    let tz = zone(&cfg);
    let open = |wanted: &str| ctx.b.api.scheduler.with_plan(|plan| schedules::is_open_ref(&cfg["schedules"], wanted, wall() as i64, &tz, plan));
    let shows = relay_core::screens::showing(&core, open, signage.is_some());
    let target = shows["ref"].as_str().unwrap_or("");
    if shows["kind"] == "board" && !target.is_empty() && target != bid && boards::find(&stored(ctx), target).is_some() {
        return format!("/board/{target}?screen=screen-{core_id}");
    }
    if shows["kind"] == "signage" {
        if let Some(signage) = signage {
            let path = signage.0.screen_path(core_id).await.unwrap_or_default();
            if !path.is_empty() {
                let host = headers.get(header::HOST).and_then(|h| h.to_str().ok()).unwrap_or("");
                let host = match host.rsplit_once(':') {
                    Some((name, port)) if port.chars().all(|c| c.is_ascii_digit()) => name,
                    _ => host,
                };
                let port = cfg["signage"]["port"].as_u64().and_then(|p| u16::try_from(p).ok()).unwrap_or(8091);
                return crate::listen::link("http", if host.is_empty() { "localhost" } else { host }, port, &path);
            }
        }
    }
    String::new()
}

/// Live data for the board's module widgets, by item id.
async fn widget_data(ctx: &Ctx, board: &Value) -> Map<String, Value> {
    let mut by_module: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for it in boards::all_items(board) {
        if let Some((module, _)) = it["type"].as_str().and_then(|t| t.split_once('.')) {
            by_module.entry(module.to_owned()).or_default().push(it.clone());
        }
    }
    let mut out = Map::new();
    for (module, items) in by_module {
        let ids: BTreeSet<&str> = items.iter().filter_map(|i| i["id"].as_str()).collect();
        let mut got = Vec::new();
        if let Some(offer) = ctx.b.host.using::<BoardWidgets>(&format!("{BOARD_WIDGETS}{module}")) {
            got.push((offer.data)(&items));
        }
        if let Some(offer) = ctx.b.host.using::<BoardFetch>(&format!("{BOARD_FETCH}{module}")) {
            // A task of its own: a module that panics adds nothing.
            got.extend(tokio::spawn((offer.0)(items.clone())).await.ok());
        }
        for answer in got {
            if let Value::Object(answer) = answer {
                out.extend(answer.into_iter().filter(|(k, v)| ids.contains(k.as_str()) && v.is_object()));
            }
        }
    }
    out
}

/// The rows of the board's timeline widgets: only for someone signed in on the operator port who may see the timeline, on a
/// public board too.
async fn timeline_data(ctx: &Ctx, board: &Value, conn: &Ext, headers: &HeaderMap, out: &mut Map<String, Value>) {
    let items: Vec<&Value> = boards::all_items(board).into_iter().filter(|i| i["type"] == "timeline").collect();
    if items.is_empty() {
        return;
    }
    let allowed = signed_in(ctx, conn, headers).await.is_some_and(|w| !w.user.must_change_password && w.user.can("timeline.view"));
    let store = ctx.b.host.using::<crate::timeline::Store>(crate::timeline::STORE);
    let tz = zone(&ctx.b.api.settings.get_value());
    for item in items {
        let Some(id) = item["id"].as_str() else { continue };
        let rows = match &store {
            Some(store) if allowed => {
                let minutes = item["props"]["minutes"].as_str().and_then(|m| m.parse::<i64>().ok()).unwrap_or(30);
                let wanted = crate::timeline::Search { since: Some(relay_auth::later(-minutes.clamp(1, 1440) * 60)), problems: item["props"]["problems"] == true, ..Default::default() };
                let found = store.search(&wanted, 12).await.unwrap_or_default();
                if found.is_empty() {
                    vec![json!({"text": "Nothing has changed."})]
                } else {
                    found.iter().map(|e| json!({"text": format!("{}  {}", e.clock(&tz), e.summary), "current": e.level != "info"})).collect()
                }
            }
            _ => vec![json!({"text": "Sign in with an account that may see the timeline."})],
        };
        out.insert(id.to_owned(), json!({"rows": rows}));
    }
}

async fn board_data(State(ctx): St, Path(bid): Path<String>, RawQuery(raw): RawQuery, conn: Ext, req: Request) -> Response {
    let settings = ctx.b.api.settings.get_value();
    let Some(board) = settings["boards"].as_array().and_then(|all| boards::find(all, &bid)) else { return not_found() };
    let (parts, _) = req.into_parts();
    if board["public"] != true && (!secure(&conn) || Accounts::module_gate(&ctx.b.api.acc, &parts, Some("boards.view")).await.is_err()) {
        return said(StatusCode::NOT_FOUND, "Not found");
    }
    let screen = serde_urlencoded::from_str::<Vec<(String, String)>>(raw.as_deref().unwrap_or_default()).unwrap_or_default().into_iter().rfind(|(k, _)| k == "screen").map_or_default(|(_, v)| v);
    let mut elsewhere = String::new();
    if boards::screen_id_ok(&screen) {
        let ip = crate::harden::layer::client_ip(conn.as_ref().map(|c| c.0.peer.ip()), &parts.headers);
        let known = {
            let now = wall();
            let mut live = lock(&ctx.live);
            let live = live.entry(bid.clone()).or_default();
            if let Some(row) = live.screens.get_mut(&screen) {
                row.last = now;
                true
            } else {
                // Screens that left make room first: only an open operator page prunes them otherwise.
                live.screens.retain(|_, s| now - s.last <= SCREEN_GONE);
                let room = live.screens.len() < MAX_LIVE_SCREENS;
                if room {
                    live.screens.insert(screen.clone(), Seen { first: now, last: now, ip, core: None, synced: 0.0 });
                }
                room
            }
        };
        if known {
            elsewhere = goto(&ctx, &parts.headers, board, &screen).await;
        }
    }
    let mut items = widget_data(&ctx, board).await;
    timeline_data(&ctx, board, &conn, &parts.headers, &mut items).await;
    let st = state(&ctx, board, None);
    let reload = lock(&ctx.live).get(&bid).map_or(0, |l| l.reload);
    // Whose captions the board's widgets show: its place's building (#1025).
    let building = ctx.b.api.campus.building_of_key(board["place_ref"].as_str().unwrap_or("")).await;
    no_store(json!({"items": items, "page": st["page"], "rotate": st["rotate"], "now": wall(), "rev": cached_revision(&ctx, &settings, &bid, board), "reload": reload, "goto": elsewhere, "building": building}))
}

fn too_many(ctx: &Ctx, who: &str) -> bool {
    let now = Instant::now();
    let mut table = lock(&ctx.presses);
    if table.len() > 2000 {
        table.retain(|_, v| v.last().is_some_and(|t| now.duration_since(*t) <= PRESS_WINDOW));
    }
    let recent = table.entry(who.to_owned()).or_default();
    recent.retain(|t| now.duration_since(*t) < PRESS_WINDOW);
    if recent.len() >= MAX_PRESSES {
        return true;
    }
    recent.push(now);
    false
}

/// A route button: the destination takes the source, the same route the NDI and Blackmagic pages make.
async fn press_route(ctx: &Ctx, who: &Caller, item: &Value) -> Value {
    let (to, from) = (item["props"]["destination"].as_str().unwrap_or(""), item["props"]["source"].as_str().unwrap_or(""));
    if to.is_empty() || from.is_empty() {
        return json!({"ok": false, "error": "Choose the destination and the source for this button."});
    }
    let got = match ctx.b.audio.routing.set(&json!(to), &json!(from), &Value::Null, true).await {
        Ok(v) => v,
        Err(_) => return json!({"ok": false, "error": "That route could not be made."}),
    };
    if let Some(problem) = got["problems"].as_array().and_then(|p| p.first()).and_then(Value::as_str) {
        return json!({"ok": false, "error": problem});
    }
    ctx.b.api.acc.record(who, "routes.set", "Routed a source to a destination", "", Some(json!({"destination": to, "source": from}))).await;
    json!({"ok": true})
}

/// Press a button widget or move a fader. Needs someone signed in on the operator port who holds the widget's press permission, even on
/// a public board.
async fn press(State(ctx): St, Path((bid, item_id)): Path<(String, String)>, conn: Ext, req: Request) -> Response {
    let Some(board) = boards::find(&stored(&ctx), &bid).cloned() else { return not_found() };
    let Some(item) = boards::find_item(&board, &item_id).cloned() else { return said(StatusCode::NOT_FOUND, "That button is not on this board.") };
    let cat = catalogue(&ctx).await;
    let wtype = item["type"].as_str().unwrap_or("");
    let hook = wtype.split_once('.').and_then(|(m, _)| ctx.b.host.using::<BoardPress>(&format!("{BOARD_PRESS}{m}")));
    let core_route = wtype == "route"; // core's own button, not a module's
    let Some(def) = cat.get(wtype).filter(|d| (core_route || hook.is_some()) && matches!(d["kind"].as_str(), Some("button" | "fader"))) else {
        return said(StatusCode::CONFLICT, "That button is off.");
    };
    let (parts, body) = req.into_parts();
    // A role in every building the button acts in does as well as the church-wide permission.
    let buildings = wtype.split_once('.').and_then(|(m, _)| ctx.b.host.using::<BoardBuildings>(&format!("{BOARD_BUILDINGS}{m}"))).and_then(|h| (h.0)(&item)).filter(|b| !b.is_empty());
    let who = signed_in(&ctx, &conn, &parts.headers).await.filter(|w| {
        let may = |p: &str| p.is_empty() || w.user.can(p) || buildings.as_ref().is_some_and(|all| all.iter().all(|b| w.user.can_in(p, b)));
        !w.user.must_change_password && (board["public"] == true || w.user.can("boards.view")) && def["press_permission"].as_str().is_none_or(may)
    });
    let Some(who) = who else { return said(StatusCode::FORBIDDEN, "Sign in with an account that may press this.") };
    let ip = crate::harden::layer::client_ip(conn.as_ref().map(|c| c.0.peer.ip()), &parts.headers);
    if too_many(&ctx, &ip) {
        return said(StatusCode::TOO_MANY_REQUESTS, "Too many presses. Wait a moment.");
    }
    if boards::unknown_choice(def, &item["props"]) {
        return said(StatusCode::CONFLICT, "What this button uses is no longer offered. Edit the board and choose again.");
    }
    let got = if core_route {
        press_route(&ctx, &who, &item).await
    } else {
        let sent = axum::body::to_bytes(body, MAX_BODY).await.ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(Value::Null);
        match hook {
            Some(hook) => tokio::spawn((hook.0)(Pressing { item: item.clone(), body: sent, parts })).await.unwrap_or_else(|e| {
                tracing::error!("board press failed: {e}");
                Value::Null
            }),
            None => Value::Null,
        }
    };
    if got["ok"] == true {
        return Json(json!({"ok": true})).into_response();
    }
    let why: String = got["error"].as_str().unwrap_or("That did not work.").chars().take(200).collect();
    said(StatusCode::BAD_GATEWAY, &why)
}

pub fn routes(b: Boards) -> Router {
    Router::new()
        .route("/board/{bid}", get(board_page))
        .route("/board/{bid}/_/data", get(board_data))
        .route("/board/{bid}/_/press/{item_id}", post(press))
        .route("/api/admin/boards", get(list).post(create))
        .route("/api/admin/boards/live", get(live))
        .route("/api/admin/boards/import", post(import))
        .route("/api/admin/boards/{bid}", put(update).delete(remove))
        .route("/api/admin/boards/{bid}/screens/{sid}", put(screen_name))
        .route("/api/admin/boards/{bid}/reload", post(reload))
        .route("/api/admin/boards/{bid}/page", post(page))
        .route("/api/admin/boards/{bid}/duplicate", post(duplicate))
        .route("/api/admin/boards/{bid}/export", get(export))
        .with_state(Arc::new(Ctx { b, live: Mutex::new(HashMap::new()), presses: Mutex::new(HashMap::new()), revisions: Mutex::new(None) }))
}
