//! Parent paging's routes (`routes.py`). Mounted by the registry, so each answers 404 while the module is off.
//!
//! The room pages (`/paging/<secret>`) need no sign-in: the secret in the link is the room's key. They list children's names, so they answer only on the
//! operator (HTTPS) port (`panel_prefixes`) and never through the remote access tunnel, and a link an admin replaces stops working at once.

use std::net::{IpAddr, SocketAddr}; // allow-socket: address types only, for the room link
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::extract::{Path, Request, State};
use axum::http::{header, HeaderMap, HeaderValue};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use relay_core::caps::{PagesCap, PAGES};
use relay_core::gate::gate;
use relay_core::Host;
use serde_json::{json, Value};

use crate::checkins::{self, Cache, Unavailable};
use crate::pager::{self, Pager, Refused};
use crate::panels::{self, Pending};
use crate::settings::{self, MAX_ROOMS};
use crate::web::{detail, object};
use crate::KEY;

#[derive(Clone)]
pub struct Ctx {
    pub host: Host,
    pub pager: Arc<Pager>,
    pub cache: Arc<Cache>,
    pub pending: Arc<Pending>,
}

const NOT_FOUND: &str = "Not Found";

fn error(message: &str, status: u16) -> Response {
    (axum::http::StatusCode::from_u16(status).unwrap_or(axum::http::StatusCode::BAD_GATEWAY), Json(json!({"error": message}))).into_response()
}

fn refused(r: &Refused) -> Response {
    error(r.message, r.status)
}

fn unavailable(u: &Unavailable) -> Response {
    error(u.0, 502)
}

fn epoch() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0))
}

/// A request that came in through the remote access tunnel (Cloudflare marks every one it forwards).
pub fn via_tunnel(headers: &HeaderMap) -> bool {
    ["cf-ray", "cf-connecting-ip", "cf-visitor"].iter().any(|h| headers.contains_key(*h))
}

impl Ctx {
    fn settings(&self) -> Value {
        self.pager.settings()
    }

    /// Change the settings as they are saved now (cleaned), as one step.
    fn change<T>(&self, with: impl FnOnce(&mut Value) -> Result<T, Response>) -> Result<T, Response> {
        self.host
            .update_settings(KEY, |raw| {
                let mut s = settings::clean_stored(raw);
                let out = with(&mut s)?;
                *raw = s;
                Ok(out)
            })
            .unwrap_or_else(|_| Err(detail(500, "The settings could not be saved.")))
    }

    /// The Check-Ins reads, or the sentence for why there are none.
    fn reads(&self) -> Result<Arc<relay_core::caps::PlanCheckins>, Refused> {
        checkins::reads(&self.host).filter(|r| r.0.connected()).ok_or(Refused::new("Planning Center is not set up. Save its application ID and secret first.", 409))
    }

    fn room_for(&self, secret: &str, headers: &HeaderMap) -> Option<Value> {
        if via_tunnel(headers) {
            return None;
        }
        let s = self.settings();
        settings::room_by_secret(s["rooms"].as_array().map_or(&[][..], Vec::as_slice), secret).cloned()
    }

    fn status(&self) -> Value {
        let s = self.settings();
        let mode = s["mode"].as_str().unwrap_or("queue").to_owned();
        let now = pager::now();
        json!({
            "settings": settings::public(&s),
            "pages": self.pager.pages().iter().map(|p| self.pager.view(p, now, &mode)).collect::<Vec<_>>(),
            // What the message's token should hold, and what ProPresenter has taken. Neither says a screen shows it.
            "intended_token": self.pager.codes(&mode),
            "accepted_token": self.pager.accepted(),
            "unanswered": self.pager.unanswered(),
            "error": self.pager.error(),
            "rev": self.pager.rev(),
            "needs": self.needs(),
            "panels": panels::listing(&self.host, &s, &self.pending),
        })
    }

    /// Planning Center and ProPresenter, by name, for each that is off.
    pub fn needs(&self) -> Vec<&'static str> {
        let mut off = Vec::new();
        if checkins::reads(&self.host).is_none() {
            off.push("Planning Center");
        }
        if self.host.using::<relay_core::caps::ProMessages>(relay_core::caps::PRO_MESSAGES).is_none() {
            off.push("ProPresenter");
        }
        off
    }
}

// ============================================================================ the room's page (no sign-in, the link's secret)
fn not_found() -> Response {
    detail(404, NOT_FOUND)
}

async fn room_page(State(c): State<Ctx>, Path(secret): Path<String>, req: Request) -> Response {
    let Some(room) = c.room_for(&secret, req.headers()) else { return not_found() };
    let Some(pages) = c.host.using::<PagesCap>(PAGES) else { return detail(503, "The pages are not available.") };
    let mut r = pages.0.render("parent_paging/room.html", &json!({"room": settings::public_room(&room)}), 200);
    let h = r.headers_mut();
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    h.insert("referrer-policy", HeaderValue::from_static("no-referrer"));
    h.insert("x-robots-tag", HeaderValue::from_static("noindex"));
    r
}

fn room_state(c: &Ctx, room: &Value, kids: &[Value], note: &str) -> Value {
    let mode = c.settings()["mode"].as_str().unwrap_or("queue").to_owned();
    let rid = room["id"].as_str().unwrap_or("");
    let up = c.pager.for_room(rid);
    let now = pager::now();
    let kids: Vec<Value> = kids
        .iter()
        .map(|k| {
            let asked = |a: &pager::Asker| a.room_id == rid && !a.kid.is_empty() && Some(a.kid.as_str()) == k["id"].as_str();
            let page = up.iter().find(|p| p.askers.iter().any(asked)).map_or("", |p| p.id.as_str());
            json!({"id": k["id"], "name": k["name"], "code": k["code"], "page": page})
        })
        .collect();
    let pages: Vec<Value> = up.iter().map(|p| c.pager.view(p, now, &mode)).collect();
    // Why a page is not on screen yet, when nothing else is being said.
    let note = if note.is_empty() && pages.iter().any(|p| p["status"] == "pending") { c.pager.error() } else { note };
    json!({"room": room["name"], "mode": mode, "kids": kids, "pages": pages, "note": note})
}

fn no_store(mut r: Response) -> Response {
    r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r
}

/// The room's list and pages now, with the last good list and why when Check-Ins cannot be read.
async fn read_room(c: &Ctx, room: &Value) -> Value {
    let loc = room["location_id"].as_str().unwrap_or("").to_owned();
    let read = match c.reads() {
        Ok(reads) => c.cache.kids(&*reads.0, &loc, epoch()).await.map_err(|u| u.0),
        Err(r) => Err(r.message),
    };
    match read {
        Ok(kids) => room_state(c, room, &kids, ""),
        Err(note) => room_state(c, room, &c.cache.known(&loc), note),
    }
}

async fn room_state_route(State(c): State<Ctx>, Path(secret): Path<String>, req: Request) -> Response {
    let Some(room) = c.room_for(&secret, req.headers()) else { return not_found() };
    no_store(Json(read_room(&c, &room).await).into_response())
}

// ================================================================================================ a room's panel (#313, `panels.rs`)
/// What a panel's request says: its id, its key, the rest of the body, and the room it is paired with (`None`: not paired).
async fn from_panel(c: &Ctx, req: Request) -> Result<(String, String, Value, Option<String>), Response> {
    let (parts, body) = req.into_parts();
    if via_tunnel(&parts.headers) {
        return Err(not_found());
    }
    let payload = object(body).await?;
    let (panel, key) = (text_of(&payload["panel"]), text_of(&payload["key"]));
    if !panels::is_key(&key) || panels::name_of(&c.host, &panel).is_none() {
        return Err(not_found());
    }
    let room = panels::paired_room(&c.settings(), &panel, &key);
    Ok((panel, key, payload, room))
}

fn room_with_id(c: &Ctx, rid: &str) -> Option<Value> {
    settings::room_by_id(c.settings()["rooms"].as_array().map_or(&[][..], Vec::as_slice), rid).cloned()
}

async fn panel_state(State(c): State<Ctx>, req: Request) -> Response {
    let (panel, key, payload, paired) = match from_panel(&c, req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let most = if payload["whole"] == true { panels::KIDS_WHOLE_MAX } else { panels::KIDS_MAX };
    let Some(rid) = paired else {
        c.pending.ask(&panel, &key);
        return no_store(Json(json!({"state": "pair"})).into_response());
    };
    c.pending.forget(&panel);
    let Some(room) = room_with_id(&c, &rid) else { return no_store(Json(json!({"state": "no_room"})).into_response()) };
    let mut body = read_room(&c, &room).await;
    body["state"] = json!("ok");
    let more = body["kids"].as_array_mut().map_or(0, |kids| {
        let more = kids.len().saturating_sub(most);
        kids.truncate(most);
        more
    });
    body["more"] = json!(more);
    no_store(Json(body).into_response())
}

/// The paired panel's room, or the answer for one that has none.
async fn panel_room(c: &Ctx, req: Request) -> Result<(String, Value, Value), Response> {
    let (panel, _, payload, paired) = from_panel(c, req).await?;
    let room = paired.and_then(|rid| room_with_id(c, &rid)).ok_or_else(|| error("This panel is not paired with a room.", 403))?;
    Ok((panel, payload, room))
}

async fn panel_page(State(c): State<Ctx>, req: Request) -> Response {
    let (panel, payload, room) = match panel_room(&c, req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let name = panels::name_of(&c.host, &panel).unwrap_or_default();
    send(&c, &room, &text_of(&payload["kid"]), &name).await
}

async fn panel_arrived(State(c): State<Ctx>, req: Request) -> Response {
    let (_, payload, room) = match panel_room(&c, req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    match c.pager.end(&text_of(&payload["page"]), room["id"].as_str()) {
        Ok(_) => {
            c.pager.poke();
            Json(json!({"ok": true})).into_response()
        }
        Err(r) => refused(&r),
    }
}

/// Pair a waiting panel with a room. `code` is the one the operator compared with the panel's screen: if the panel has asked again with
/// another key since, nothing is paired.
async fn admin_panel_pair(State(c): State<Ctx>, Path(panel): Path<String>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let rid = text_of(&payload["room"]);
    let Some(room) = room_with_id(&c, &rid) else { return error("Choose a room.", 400) };
    let key = c.pending.key(&panel).filter(|k| panels::code_for(&c.host, k).is_some_and(|code| code == text_of(&payload["code"])));
    let Some(key) = key else { return error("That panel is not showing that code any more. Check its screen and try again.", 409) };
    let paired = c.change(|s| {
        *s = panels::with_pairing(s, &panel, &rid, &panels::sha256_hex(&key));
        Ok(())
    });
    if let Err(r) = paired {
        return r;
    }
    c.pending.forget(&panel);
    c.host.note(&parts, "parent_paging.panel_pair", "Paired a panel with a parent paging room", room["name"].as_str().unwrap_or(""), None).await;
    Json(c.status()).into_response()
}

/// Move a paired panel to another room.
async fn admin_panel_room(State(c): State<Ctx>, Path(panel): Path<String>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let rid = text_of(&payload["room"]);
    let moved = c.change(|s| {
        let Some(sha) = s["panels"].get(&panel).and_then(|p| p["key_sha"].as_str()).map(str::to_owned) else { return Err(not_found()) };
        let Some(room) = settings::room_by_id(s["rooms"].as_array().map_or(&[][..], Vec::as_slice), &rid).cloned() else { return Err(error("Choose a room.", 400)) };
        *s = panels::with_pairing(s, &panel, &rid, &sha);
        Ok(room)
    });
    let room = match moved {
        Ok(room) => room,
        Err(r) => return r,
    };
    c.host.note(&parts, "parent_paging.panel_room", "Moved a parent paging panel to another room", room["name"].as_str().unwrap_or(""), None).await;
    Json(c.status()).into_response()
}

async fn admin_panel_unpair(State(c): State<Ctx>, Path(panel): Path<String>, req: Request) -> Response {
    let (parts, _) = req.into_parts();
    let unpaired = c.change(|s| s["panels"].as_object_mut().and_then(|p| p.remove(&panel)).map(drop).ok_or_else(not_found));
    if let Err(r) = unpaired {
        return r;
    }
    c.host.note(&parts, "parent_paging.panel_unpair", "Unpaired a parent paging panel", &panel, None).await;
    Json(c.status()).into_response()
}

async fn room_send(State(c): State<Ctx>, Path(secret): Path<String>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let Some(room) = c.room_for(&secret, &parts.headers) else { return not_found() };
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let kid_id = match &payload["kid"] {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    };
    send(&c, &room, &kid_id, "").await
}

/// Page the parent of child `kid_id` from `room`. `from` names a panel for the log.
async fn send(c: &Ctx, room: &Value, kid_id: &str, from: &str) -> Response {
    // The code comes from Relay's own list for the room, never from the page: a link can only page a child who is checked in to its room.
    let known = c.cache.known(room["location_id"].as_str().unwrap_or(""));
    let Some(kid) = known.iter().find(|k| k["id"] == kid_id) else {
        return error("That child is not on this room's list any more. Refresh and try again.", 404);
    };
    match c.pager.page(room, kid) {
        Ok((page, fresh)) => {
            if fresh {
                let on = if from.is_empty() { String::new() } else { format!(" (panel {from})") };
                c.host.record("parent_paging.page", &format!("Paged a parent from {}{on}", room["name"].as_str().unwrap_or("")), &page.code).await;
            }
            c.pager.poke();
            let mode = c.settings()["mode"].as_str().unwrap_or("queue").to_owned();
            Json(json!({"ok": true, "page": c.pager.view(&page, pager::now(), &mode)})).into_response()
        }
        Err(r) => refused(&r),
    }
}

async fn room_arrived(State(c): State<Ctx>, Path((secret, pid)): Path<(String, String)>, req: Request) -> Response {
    let Some(room) = c.room_for(&secret, req.headers()) else { return not_found() };
    match c.pager.end(&pid, room["id"].as_str()) {
        Ok(_) => {
            c.pager.poke();
            Json(json!({"ok": true})).into_response()
        }
        Err(r) => refused(&r),
    }
}

// ================================================================================================================== admin
async fn admin_state(State(c): State<Ctx>) -> Response {
    Json(c.status()).into_response()
}

async fn admin_settings(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let changed = c.change(|saved| {
        let was = saved.clone();
        for k in ["mode", "message", "token", "timeout_min"] {
            if let Some(v) = payload.get(k) {
                saved[k] = v.clone();
            }
        }
        *saved = settings::clean_stored(saved);
        Ok((was, saved.clone()))
    });
    let (s, merged) = match changed {
        Ok(both) => both,
        Err(r) => return r,
    };
    c.host.note(&parts, "parent_paging.settings", "Changed the parent paging setup", "", None).await;
    if merged["mode"] != s["mode"] || merged["message"] != s["message"] || merged["token"] != s["token"] {
        c.pager.force_if_sent(); // A different message or way: write it again.
    }
    c.pager.poke();
    Json(c.status()).into_response()
}

async fn admin_locations(State(c): State<Ctx>) -> Response {
    let reads = match c.reads() {
        Ok(r) => r,
        Err(r) => return refused(&r),
    };
    match checkins::locations(&*reads.0).await {
        Ok(rows) => Json(json!({"locations": rows})).into_response(),
        Err(u) => unavailable(&u),
    }
}

fn text_of(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

async fn admin_add_room(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let added = c.change(|s| {
        let rooms = s["rooms"].as_array().cloned().unwrap_or_default();
        if rooms.len() >= MAX_ROOMS {
            return Err(error(&format!("At most {MAX_ROOMS} rooms can be set up."), 400));
        }
        let loc = text_of(&payload["location_id"]);
        if !settings::is_location(&loc) {
            return Err(error("Choose a Check-Ins room.", 400));
        }
        let room = settings::new_room(&rooms, &text_of(&payload["name"]), &loc, &text_of(&payload["event"]));
        s["rooms"] = Value::Array(rooms.into_iter().chain([room.clone()]).collect());
        Ok(room)
    });
    let room = match added {
        Ok(room) => room,
        Err(r) => return r,
    };
    c.host.note(&parts, "parent_paging.room_add", "Added a parent paging room", room["name"].as_str().unwrap_or(""), None).await;
    let mut out = c.status();
    out["room"] = settings::public_room(&room);
    Json(out).into_response()
}

/// Save the rooms with room `rid` changed (`Some`) or removed (`None`); the room as it was, or `None` when there is no such room.
fn save_room(c: &Ctx, rid: &str, change: impl FnOnce(&Value) -> Option<Value>) -> Result<Value, Response> {
    c.change(|s| {
        let rooms = s["rooms"].as_array().cloned().unwrap_or_default();
        let Some(old) = settings::room_by_id(&rooms, rid).cloned() else { return Err(not_found()) };
        let new = change(&old);
        s["rooms"] = Value::Array(rooms.into_iter().filter_map(|r| if r["id"] == rid { new.clone() } else { Some(r) }).collect());
        Ok(old)
    })
}

fn link_of(c: &Ctx, rid: &str, headers: &HeaderMap) -> Response {
    let s = c.settings();
    let Some(room) = settings::room_by_id(s["rooms"].as_array().map_or(&[][..], Vec::as_slice), rid) else { return not_found() };
    // The operator (HTTPS) port, which is where the page answers.
    let host = link_host(c, headers);
    let path = format!("/paging/{}", room["secret"].as_str().unwrap_or(""));
    Json(json!({"path": path, "url": format!("https://{host}{path}")})).into_response()
}

/// The address the admin is using now, unless a phone could not open the page there: this computer's own name for itself, or the remote access
/// tunnel (which never serves it). Then its LAN address.
fn link_host(c: &Ctx, headers: &HeaderMap) -> String {
    let host = headers.get(header::HOST).and_then(|h| h.to_str().ok()).filter(|h| !h.is_empty()).unwrap_or("localhost");
    let name = match host.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or(""),
        None => host.split(':').next().unwrap_or(""),
    }
    .to_ascii_lowercase();
    let loopback = name == "localhost" || name.ends_with(".localhost") || name.parse::<IpAddr>().is_ok_and(|a| a.is_loopback() || a.is_unspecified());
    if !loopback && !via_tunnel(headers) {
        return host.to_owned();
    }
    let Some(lan) = c.host.net().lan_address() else { return host.to_owned() };
    let port = c.host.using::<PagesCap>(PAGES).map_or(443, |p| p.0.admin_port());
    SocketAddr::new(lan, port).to_string()
}

async fn admin_room_link(State(c): State<Ctx>, Path(rid): Path<String>, req: Request) -> Response {
    link_of(&c, &rid, req.headers())
}

async fn admin_room_new_link(State(c): State<Ctx>, Path(rid): Path<String>, req: Request) -> Response {
    let (parts, _) = req.into_parts();
    let old = match save_room(&c, &rid, |r| {
        let mut r = r.clone();
        r["secret"] = json!(settings::token_secret());
        Some(r)
    }) {
        Ok(o) => o,
        Err(r) => return r,
    };
    c.host.note(&parts, "parent_paging.room_link", "Replaced a parent paging room's link", old["name"].as_str().unwrap_or(""), None).await;
    link_of(&c, &rid, &parts.headers)
}

async fn admin_rename_room(State(c): State<Ctx>, Path(rid): Path<String>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let name = settings::text(&payload["name"], 80);
    if name.is_empty() {
        return error("Give the room a name.", 400);
    }
    let old = match save_room(&c, &rid, |r| {
        let mut r = r.clone();
        r["name"] = json!(name);
        Some(r)
    }) {
        Ok(o) => o,
        Err(r) => return r,
    };
    c.host.note(&parts, "parent_paging.room_rename", "Renamed a parent paging room", old["name"].as_str().unwrap_or(""), None).await;
    Json(c.status()).into_response()
}

async fn admin_delete_room(State(c): State<Ctx>, Path(rid): Path<String>, req: Request) -> Response {
    let (parts, _) = req.into_parts();
    let old = match save_room(&c, &rid, |_| None) {
        Ok(o) => o,
        Err(r) => return r,
    };
    c.pager.end_room(&rid);
    c.pager.poke();
    c.host.note(&parts, "parent_paging.room_delete", "Removed a parent paging room", old["name"].as_str().unwrap_or(""), None).await;
    Json(c.status()).into_response()
}

async fn admin_show(State(c): State<Ctx>, Path(pid): Path<String>, req: Request) -> Response {
    let (parts, _) = req.into_parts();
    match c.pager.show(&pid) {
        Ok(page) => {
            c.host.note(&parts, "parent_paging.show", "Showed a parent page", &page.code, None).await;
            c.pager.poke();
            Json(c.status()).into_response()
        }
        Err(r) => refused(&r),
    }
}

async fn admin_clear(State(c): State<Ctx>, Path(pid): Path<String>, req: Request) -> Response {
    let (parts, _) = req.into_parts();
    match c.pager.end(&pid, None) {
        Ok(_) => {
            c.host.note(&parts, "parent_paging.clear", "Cleared a parent page", "", None).await;
            c.pager.poke();
            Json(c.status()).into_response()
        }
        Err(r) => refused(&r),
    }
}

async fn admin_clear_all(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, _) = req.into_parts();
    let n = c.pager.end_all();
    c.host.note(&parts, "parent_paging.clear_all", "Cleared every parent page", "", Some(json!({"pages": n}))).await;
    c.pager.poke();
    Json(c.status()).into_response()
}

pub fn router(c: Ctx) -> Router {
    let h = c.host.clone();
    let view = |r| gate(&h, "parent_paging.view", r);
    let control = |r| gate(&h, "parent_paging.control", r);
    let manage = |r| gate(&h, "parent_paging.manage", r);
    let a = "/api/admin/parent-paging";
    Router::new()
        .route("/paging/_panel/state", post(panel_state))
        .route("/paging/_panel/page", post(panel_page))
        .route("/paging/_panel/arrived", post(panel_arrived))
        .route(&format!("{a}/panels/{{panel}}/pair"), manage(post(admin_panel_pair)))
        .route(&format!("{a}/panels/{{panel}}"), manage(put(admin_panel_room)).merge(manage(delete(admin_panel_unpair))))
        .route("/paging/{secret}", get(room_page))
        .route("/paging/{secret}/state", get(room_state_route))
        .route("/paging/{secret}/page", post(room_send))
        .route("/paging/{secret}/arrived/{pid}", post(room_arrived))
        .route(a, view(get(admin_state)))
        .route(&format!("{a}/settings"), manage(put(admin_settings)))
        .route(&format!("{a}/locations"), manage(get(admin_locations)))
        .route(&format!("{a}/rooms"), manage(post(admin_add_room)))
        .route(&format!("{a}/rooms/{{rid}}"), manage(put(admin_rename_room)).merge(manage(delete(admin_delete_room))))
        .route(&format!("{a}/rooms/{{rid}}/link"), manage(get(admin_room_link)))
        .route(&format!("{a}/rooms/{{rid}}/new-link"), manage(post(admin_room_new_link)))
        .route(&format!("{a}/pages/{{pid}}/show"), control(post(admin_show)))
        .route(&format!("{a}/pages/{{pid}}/clear"), control(post(admin_clear)))
        .route(&format!("{a}/pages/clear"), control(post(admin_clear_all)))
        .with_state(c)
}
