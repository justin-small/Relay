//! Crew's routes (`routes.py`): the settings, people and roles, check-in and Wi-Fi devices. Mounted by the registry, so every one answers 404 while the module
//! is off. A route gated with [`gate`] answers 401 or 403 before its handler runs.

use axum::extract::{Path, RawQuery, Request, State};
use axum::body::Body;
use axum::http::request::Parts;
use axum::http::HeaderValue;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use relay_core::access::{Caller, Peer};
use relay_core::caps::{CaptureCap, DirectoryCap, LinkTrack, PagesCap, PlanLink, PreService, RundownNow, TalkbackLines, CAPTURE, DIRECTORY, PAGES, PLAN_LINK, PRE_SERVICE, RUNDOWN_NOW, TALKBACK_LINES};
use relay_core::gate::gate;
use serde_json::{json, Value};
use sqlx::SqlitePool;

use crate::store::{self, Invalid};
use crate::web::{detail, object};
use crate::{calltimes, chat, checkin, checklists, devices, notifications, resources, settings, Ctx, KEY};

fn pool(ctx: &Ctx) -> Result<SqlitePool, Response> {
    ctx.pool.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone().ok_or_else(|| detail(503, "The user database is not available."))
}

fn fail(e: Invalid) -> Response {
    detail(e.status, &e.text)
}

fn current_settings(ctx: &Ctx) -> Value {
    settings::clean(&ctx.host.settings(KEY).unwrap_or(Value::Null))
}

async fn me(ctx: &Ctx, parts: &Parts) -> Result<Caller, Response> {
    ctx.host.caller(parts).await.ok_or_else(|| detail(401, "Sign in required"))
}

/// A team or position's current name, from the directory (already read, see [`directory`]) when it knows the ref, else the saved one.
fn namer(dir: Option<std::sync::Arc<DirectoryCap>>) -> Box<store::Namer> {
    match dir {
        Some(cap) => Box::new(move |reference: &str, saved: &str| cap.0.describe(reference, saved).name),
        None => Box::new(|_: &str, saved: &str| saved.to_owned()),
    }
}

/// Which plan an arrival is for: the followed plans joined, or with none the day.
fn plan_key(ctx: &Ctx) -> String {
    checkin::plan_key(&tracks(ctx), now())
}

/// Today's followed plans, while Planning Center is on (`_state`).
fn tracks(ctx: &Ctx) -> Vec<LinkTrack> {
    ctx.host.using::<PlanLink>(PLAN_LINK).map_or_default(|link| (link.tracks)())
}

fn now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

fn peer_ip(parts: &Parts) -> String {
    parts.extensions.get::<Peer>().map_or_default(|p| p.0.to_string())
}

fn user_agent(parts: &Parts) -> String {
    parts.headers.get("user-agent").and_then(|v| v.to_str().ok()).unwrap_or("").to_owned()
}

fn int_id(v: &Value) -> Option<i64> {
    v.as_i64().filter(|_| !v.is_boolean())
}

pub fn router(ctx: Ctx) -> Router {
    let h = ctx.host.clone();
    let view = |r| gate(&h, "crew.view", r);
    let manage = |r| gate(&h, "crew.manage", r);
    let checkin_gate = |r| gate(&h, "crew.checkin", r);
    Router::new()
        .route("/crew", get(crew_page))
        .route("/crew/", get(|| async { axum::response::Redirect::temporary("/crew") }))
        .route("/crew-join", get(join_page))
        .route("/crew-join/relay.crt", get(join_cert))
        .route("/api/admin/crew/join", view(get(join_get)))
        .route("/crew/notification/{token}", get(notification_open).merge(post(notification_confirm)))
        .route("/crew/page/{token}", get(notification_open).merge(post(notification_confirm)))
        .route("/crew/_/manifest.webmanifest", get(manifest))
        .route("/crew/_/sw.js", get(service_worker))
        .route("/crew/_/offline", get(offline))
        .route("/crew-join/mark.svg", get(join_mark))
        .route("/api/admin/crew", view(get(admin_get)).merge(manage(post(admin_save))))
        .route("/api/admin/crew/people", view(get(people_get)))
        .route("/api/admin/crew/people/scan", manage(post(people_scan)))
        .route("/api/admin/crew/people/{user_id}/role", manage(put(people_role)))
        .route("/api/admin/crew/people/{user_id}/name", manage(post(people_name)))
        .route("/api/admin/crew/people/{user_id}/match", manage(delete(people_unlink)))
        .route("/crew/api/checkin", checkin_gate(get(checkin_state)).merge(checkin_gate(post(checkin_now))))
        .route("/api/admin/crew/arrivals", gate(&h, "crew.page", get(arrivals_get)).merge(gate(&h, "crew.page", delete(arrivals_clear))))
        .route("/crew/api/devices", checkin_gate(get(devices_get)).merge(checkin_gate(post(devices_add))))
        .route("/crew/api/devices/this", checkin_gate(post(devices_this)))
        .route("/crew/api/devices/{device_id}", checkin_gate(delete(devices_remove)))
        .route("/api/admin/crew/devices", view(get(admin_devices)).merge(manage(post(admin_devices_add))))
        .route("/api/admin/crew/devices/{device_id}", manage(delete(admin_devices_remove)))
        .route("/api/admin/crew/notifications", gate(&h, "crew.page", get(notifications_get)).merge(gate(&h, "crew.page", post(notifications_send))))
        .route("/api/admin/crew/calltimes", view(get(calltimes_get)).merge(manage(post(calltimes_add))))
        .route("/api/admin/crew/calltimes/{rule_id}", manage(put(calltimes_change)).merge(manage(delete(calltimes_delete))))
        .route("/crew/api/resources", gate(&h, "crew.resources", get(resources_mine)))
        .route("/crew/api/resources/manage", gate(&h, "crew.resources", get(resources_manage)))
        .route("/crew/api/resources/link", gate(&h, "crew.resources", post(resources_add_link)))
        .route("/crew/api/resources/file", gate(&h, "crew.resources", post(resources_add_file)))
        .route("/crew/api/resources/{rid}", gate(&h, "crew.resources", put(resources_change)).merge(gate(&h, "crew.resources", delete(resources_delete))))
        .route("/crew/api/resources/{rid}/file", gate(&h, "crew.resources", get(resources_file)))
        .route("/crew/api/notifications", gate(&h, "crew.use", get(notifications_waiting)))
        .route("/crew/api/phone-app", gate(&h, "crew.use", post(phone_app)))
        .route("/crew/api/tally", gate(&h, "crew.use", get(tally)))
        .route("/crew/api/push/key", gate(&h, "crew.use", get(push_key)))
        .route("/crew/api/push", gate(&h, "crew.use", get(push_state)).merge(gate(&h, "crew.use", post(push_subscribe))).merge(gate(&h, "crew.use", delete(push_unsubscribe))))
        .route("/crew/api/today", gate(&h, "crew.use", get(crew_today)))
        .route("/crew/api/nosound", gate(&h, "crew.nosound", get(nosound_walk)))
        .route("/crew/api/plan", gate(&h, "crew.use", get(crew_plan)))
        .route("/crew/api/preservice", gate(&h, "crew.use", get(preservice)))
        .route("/crew/api/activity", gate(&h, "crew.activity", get(activity)))
        .route("/crew/api/chat/channels", gate(&h, "crew.chat", get(chat_channels)))
        .route("/crew/api/chat/history", gate(&h, "crew.chat", get(chat_history)))
        .route("/crew/api/chat/send", gate(&h, "crew.chat", post(chat_send)))
        .route("/crew/api/chat/message/{message_id}", gate(&h, "crew.chat", delete(chat_delete)))
        .route("/crew/api/chat/report/{message_id}", gate(&h, "crew.chat", post(chat_report).delete(chat_dismiss)))
        .route("/crew/api/chat/block/{id}", gate(&h, "crew.chat", post(chat_block).delete(chat_unblock)))
        .route("/crew/api/chat/blocks", gate(&h, "crew.chat", get(chat_blocks)))
        .route("/crew/api/chat/push", gate(&h, "crew.chat", put(chat_push)))
        .route("/crew/api/chat/stream", gate(&h, "crew.chat", get(chat_stream)))
        .route("/crew/api/chat/talkback", gate(&h, "crew.chat", get(chat_talkback)))
        .route("/crew/api/checklists", gate(&h, "crew.checklist", get(checklists_mine)))
        .route("/crew/api/checklists/item/{item_id}", gate(&h, "crew.checklist", put(checklists_tick)))
        .route(
            "/crew/api/checklists/templates",
            gate(&h, "crew.checklist", get(checklists_templates)).merge(gate(&h, "crew.checklist", post(checklists_add))),
        )
        .route(
            "/crew/api/checklists/templates/{list_id}",
            gate(&h, "crew.checklist", put(checklists_change)).merge(gate(&h, "crew.checklist", delete(checklists_delete))),
        )
        .route("/api/admin/crew/checklists", gate(&h, "crew.page", get(checklists_board)))
        .route(
            "/api/admin/crew/checklist-leads",
            gate(&h, "crew.checklist_edit", get(leads_get)).merge(gate(&h, "crew.checklist_edit", post(leads_add))),
        )
        .route("/api/admin/crew/checklist-leads/{user_id}", gate(&h, "crew.checklist_edit", delete(leads_remove)))
        .with_state(ctx)
}

/// The directory read now (teams and positions Planning Center lists or listed), or `None` when the server has none.
async fn directory(ctx: &Ctx) -> Option<std::sync::Arc<DirectoryCap>> {
    let cap = ctx.host.using::<DirectoryCap>(DIRECTORY)?;
    cap.0.refresh().await;
    Some(cap)
}

fn dir_of(cap: &Option<std::sync::Arc<DirectoryCap>>) -> Option<&dyn relay_core::caps::Directory> {
    cap.as_ref().map(|c| &*c.0)
}

/// What every signed-in crew route starts with: the connection, the account and, for a route with a body, the body.
struct Call {
    parts: Parts,
    body: Value,
    pool: SqlitePool,
    me: Caller,
    dir: Option<std::sync::Arc<DirectoryCap>>,
}

async fn call(ctx: &Ctx, req: Request, with_body: bool) -> Result<Call, Response> {
    let (parts, body) = req.into_parts();
    let body = if with_body { object(body).await? } else { Value::Null };
    let pool = pool(ctx)?;
    let me = me(ctx, &parts).await?;
    Ok(Call { parts, body, pool, me, dir: directory(ctx).await })
}

macro_rules! start {
    ($ctx:expr, $req:expr, $body:expr) => {
        match call(&$ctx, $req, $body).await {
            Ok(c) => c,
            Err(r) => return r,
        }
    };
}

/// Teams, then each team's positions, for a page that picks one: `{"ref", "label"}`.
fn picks(dir: Option<&dyn relay_core::caps::Directory>) -> Vec<Value> {
    let Some(d) = dir else { return Vec::new() };
    let mut out: Vec<Value> = d.teams().into_iter().filter(|t| !t.missing).map(|t| json!({"ref": t.reference, "label": t.name})).collect();
    out.extend(d.positions().into_iter().filter(|p| !p.missing).map(|p| {
        let label = if p.team.is_empty() { p.name.clone() } else { format!("{} \u{b7} {}", p.team, p.name) };
        json!({"ref": p.reference, "label": label})
    }));
    out
}

async fn lead_picks(c: &Call) -> Result<Vec<Value>, Response> {
    let rows = checklists::lead_rows(&c.pool, dir_of(&c.dir), c.me.id).await.map_err(fail)?;
    Ok(rows.into_iter().map(|(r, n)| json!({"ref": r, "label": n, "name": n})).collect())
}

// ------------------------------------------------------------------------------------------------------------ checklists
async fn my_checklists(ctx: &Ctx, c: &Call) -> Result<Value, Response> {
    let tracks = tracks(ctx);
    let key = plan_key(ctx);
    let editable = c.me.can("crew.checklist_edit");
    let lists = checklists::mine(&c.pool, dir_of(&c.dir), c.me.id, &key, &tracks).await.map_err(fail)?;
    let leads = checklists::leads_of(&c.pool, dir_of(&c.dir), c.me.id).await.map_err(fail)?;
    Ok(json!({"plan": key, "lists": lists, "editor": editable || !leads.is_empty(), "all": editable}))
}

async fn checklists_mine(State(ctx): State<Ctx>, req: Request) -> Response {
    let c = start!(ctx, req, false);
    my_checklists(&ctx, &c).await.map_or_else(|r| r, |v| Json(v).into_response())
}

async fn checklists_tick(State(ctx): State<Ctx>, Path(item_id): Path<i64>, req: Request) -> Response {
    let c = start!(ctx, req, true);
    let tracks = tracks(&ctx);
    let key = plan_key(&ctx);
    if let Err(e) = checklists::tick(&c.pool, dir_of(&c.dir), c.me.id, item_id, &c.body["done"], (&key, &tracks), now()).await {
        return fail(e);
    }
    let summary = if c.body["done"].as_bool() == Some(true) { "Ticked a checklist item" } else { "Unticked a checklist item" };
    ctx.host.note(&c.parts, "crew.checklist_tick", summary, &item_id.to_string(), None).await;
    my_checklists(&ctx, &c).await.map_or_else(|r| r, |v| Json(v).into_response())
}

async fn editable_templates(c: &Call) -> Result<Vec<Value>, Response> {
    let mut out = Vec::new();
    for t in checklists::templates(&c.pool, dir_of(&c.dir)).await.map_err(fail)? {
        let (position, reference) = (t["position"].as_str().unwrap_or(""), t["position_ref"].as_str().unwrap_or(""));
        if checklists::can_edit(&c.pool, dir_of(&c.dir), &c.me, position, "crew.checklist_edit", reference).await.map_err(fail)? {
            out.push(t);
        }
    }
    Ok(out)
}

async fn templates_body(c: &Call) -> Result<Value, Response> {
    let out = editable_templates(c).await?;
    let leads = checklists::leads_of(&c.pool, dir_of(&c.dir), c.me.id).await.map_err(fail)?;
    let all = c.me.can("crew.checklist_edit");
    if out.is_empty() && !all && leads.is_empty() {
        return Err(detail(403, "You cannot edit checklists."));
    }
    let picks = if all { picks(dir_of(&c.dir)) } else { lead_picks(c).await? };
    Ok(json!({"templates": out, "picks": picks, "all": all, "leads": leads}))
}

async fn checklists_templates(State(ctx): State<Ctx>, req: Request) -> Response {
    let c = start!(ctx, req, false);
    templates_body(&c).await.map_or_else(|r| r, |v| Json(v).into_response())
}

async fn check_edit(c: &Call, position: &str, reference: &str) -> Result<(), Response> {
    if checklists::can_edit(&c.pool, dir_of(&c.dir), &c.me, position, "crew.checklist_edit", reference).await.map_err(fail)? {
        return Ok(());
    }
    Err(detail(
        403,
        if position.is_empty() && reference.is_empty() { "Only an operator edits the checklist for everyone." } else { "You can edit checklists only for the positions you lead." },
    ))
}

async fn checklists_add(State(ctx): State<Ctx>, req: Request) -> Response {
    let c = start!(ctx, req, true);
    let data = match checklists::clean(dir_of(&c.dir), &c.body) {
        Ok(d) => d,
        Err(e) => return fail(e),
    };
    let (position, reference) = (data["position"].as_str().unwrap_or(""), data["position_ref"].as_str().unwrap_or(""));
    if let Err(r) = check_edit(&c, position, reference).await {
        return r;
    }
    let id = match checklists::save(&c.pool, &data, None).await {
        Ok(id) => id,
        Err(e) => return fail(e),
    };
    ctx.host.note(&c.parts, "crew.checklist_add", "Added a crew checklist", &id.to_string(), Some(json!({"position": position}))).await;
    templates_body(&c).await.map_or_else(|r| r, |v| Json(v).into_response())
}

async fn checklists_change(State(ctx): State<Ctx>, Path(list_id): Path<i64>, req: Request) -> Response {
    let c = start!(ctx, req, true);
    let data = match checklists::clean(dir_of(&c.dir), &c.body) {
        Ok(d) => d,
        Err(e) => return fail(e),
    };
    let old = match checklists::get(&c.pool, dir_of(&c.dir), list_id).await {
        Ok(Some(o)) => o,
        Ok(None) => return detail(404, "No such checklist."),
        Err(e) => return fail(e),
    };
    // a lead may not take over someone else's list, nor move their own onto another position
    if let Err(r) = check_edit(&c, old["position"].as_str().unwrap_or(""), old["position_ref"].as_str().unwrap_or("")).await {
        return r;
    }
    let position = data["position"].as_str().unwrap_or("");
    if let Err(r) = check_edit(&c, position, data["position_ref"].as_str().unwrap_or("")).await {
        return r;
    }
    if let Err(e) = checklists::save(&c.pool, &data, Some(list_id)).await {
        return fail(e);
    }
    ctx.host.note(&c.parts, "crew.checklist_change", "Changed a crew checklist", &list_id.to_string(), Some(json!({"position": position}))).await;
    templates_body(&c).await.map_or_else(|r| r, |v| Json(v).into_response())
}

async fn checklists_delete(State(ctx): State<Ctx>, Path(list_id): Path<i64>, req: Request) -> Response {
    let c = start!(ctx, req, false);
    let old = match checklists::get(&c.pool, dir_of(&c.dir), list_id).await {
        Ok(Some(o)) => o,
        Ok(None) => return detail(404, "No such checklist."),
        Err(e) => return fail(e),
    };
    let position = old["position"].as_str().unwrap_or("");
    if let Err(r) = check_edit(&c, position, old["position_ref"].as_str().unwrap_or("")).await {
        return r;
    }
    if let Err(e) = checklists::delete(&c.pool, list_id).await {
        return fail(e);
    }
    ctx.host.note(&c.parts, "crew.checklist_delete", "Removed a crew checklist", &list_id.to_string(), Some(json!({"position": position}))).await;
    templates_body(&c).await.map_or_else(|r| r, |v| Json(v).into_response())
}

async fn checklists_board(State(ctx): State<Ctx>, RawQuery(query): RawQuery, req: Request) -> Response {
    let c = start!(ctx, req, false);
    let plan = query.as_deref().unwrap_or("").split('&').find_map(|p| p.strip_prefix("plan=")).map(percent_decode).filter(|p| !p.is_empty());
    let tracks = tracks(&ctx);
    match checklists::board(&c.pool, dir_of(&c.dir), &tracks, &plan_key(&ctx), plan.as_deref()).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => fail(e),
    }
}

async fn arrivals_board(ctx: &Ctx, c: &Call) -> Response {
    let schedules = schedules_of(ctx);
    let rules = match calltimes::list_rules(&c.pool, dir_of(&c.dir), &schedules).await {
        Ok(r) => r,
        Err(e) => return fail(e),
    };
    let tracks = tracks(ctx);
    let relay_zone = ctx.host.settings("timezone").and_then(|z| z.as_str().map(str::to_owned)).unwrap_or_default();
    let times = ctx.host.using::<relay_core::caps::PlanCap>(relay_core::caps::PLAN);
    let plan = checkin::Plan { tracks: &tracks, schedules: &schedules, relay_zone: &relay_zone, times: times.as_ref().map(|p| &*p.times) };
    match checkin::board(&c.pool, &rules, &plan, now()).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => fail(e),
    }
}

async fn arrivals_get(State(ctx): State<Ctx>, req: Request) -> Response {
    let c = start!(ctx, req, false);
    arrivals_board(&ctx, &c).await
}

async fn arrivals_clear(State(ctx): State<Ctx>, req: Request) -> Response {
    let c = start!(ctx, req, false);
    let n = match store::clear_arrivals(&c.pool, &plan_key(&ctx)).await {
        Ok(n) => n,
        Err(e) => return fail(e),
    };
    ctx.host.note(&c.parts, "crew.arrivals_clear", "Cleared the arrival board", "", Some(json!({"people": n}))).await;
    arrivals_board(&ctx, &c).await
}

/// A query value, percent-decoded (`+` is a space).
fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() && b[i + 1].is_ascii_hexdigit() && b[i + 2].is_ascii_hexdigit() => {
                out.push(u8::from_str_radix(&s[i + 1..i + 3], 16).unwrap_or(b'%'));
                i += 2;
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

async fn leads_body(c: &Call) -> Result<Value, Response> {
    let leads = checklists::list_leads(&c.pool, dir_of(&c.dir)).await.map_err(fail)?;
    let people: Vec<Value> = store::people_list(&c.pool, &|_, saved| saved.to_owned())
        .await
        .map_err(fail)?
        .into_iter()
        .filter(|p| p["disabled"] == false)
        .map(|p| json!({"id": p["id"], "name": p["name"]}))
        .collect();
    Ok(json!({"leads": leads, "picks": picks(dir_of(&c.dir)), "people": people}))
}

async fn leads_get(State(ctx): State<Ctx>, req: Request) -> Response {
    let c = start!(ctx, req, false);
    leads_body(&c).await.map_or_else(|r| r, |v| Json(v).into_response())
}

async fn leads_add(State(ctx): State<Ctx>, req: Request) -> Response {
    let c = start!(ctx, req, true);
    if let Err(e) = checklists::add_lead(&c.pool, dir_of(&c.dir), &c.body["user_id"], &c.body["position"], &c.body["position_ref"]).await {
        return fail(e);
    }
    let target = c.body["user_id"].as_i64().map_or_default(|u| u.to_string());
    ctx.host.note(&c.parts, "crew.checklist_lead", "Made someone a checklist lead", &target, Some(json!({"position": c.body["position"]}))).await;
    leads_body(&c).await.map_or_else(|r| r, |v| Json(v).into_response())
}

async fn leads_remove(State(ctx): State<Ctx>, Path(user_id): Path<i64>, RawQuery(query): RawQuery, req: Request) -> Response {
    let c = start!(ctx, req, false);
    let q = query.unwrap_or_default();
    let get = |name: &str| q.split('&').find_map(|p| p.strip_prefix(&format!("{name}="))).map_or_default(percent_decode);
    let (position, reference) = (get("position"), get("position_ref"));
    if let Err(e) = checklists::remove_lead(&c.pool, user_id, &position, &reference).await {
        return fail(e);
    }
    ctx.host.note(&c.parts, "crew.checklist_lead_remove", "Removed a checklist lead", &user_id.to_string(), Some(json!({"position": position}))).await;
    leads_body(&c).await.map_or_else(|r| r, |v| Json(v).into_response())
}

// ------------------------------------------------------------------------------------------------------------ settings
async fn admin_get(State(ctx): State<Ctx>) -> Response {
    Json(current_settings(&ctx)).into_response()
}

async fn admin_save(State(ctx): State<Ctx>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    if payload["name"].as_str().is_none_or(|n| n.trim().is_empty()) {
        return detail(400, "Give the crew page a name.");
    }
    let Some(show) = payload["show_plan"].as_bool() else { return detail(400, "Choose whether the page shows the plan.") };
    let fence = match settings::clean_geofence(&payload["geofence"]) {
        Ok(f) => f.unwrap_or(Value::Null),
        Err(sentence) => return detail(400, sentence),
    };
    if payload.get("chat_words").is_some_and(|w| !w.is_array()) {
        return detail(400, "Give the words not allowed in chat as a list.");
    }
    if payload.get("embed_hosts").is_some_and(|h| !h.is_array()) {
        return detail(400, "Give the allowed embed sites as a list.");
    }
    // One step: what the body leaves out is kept as it is now, not as it was before another save.
    let done = ctx.host.update_settings(KEY, |stored| {
        let saved = settings::clean(stored);
        let kept = |k: &str| payload.get(k).unwrap_or(&saved[k]).clone();
        let clean = settings::clean(&json!({"name": payload["name"], "show_plan": show, "geofence": fence, "embed_hosts": kept("embed_hosts"), "chat_words": kept("chat_words"), "join_port": saved["join_port"], "remote_app": kept("remote_app")}));
        stored.clone_from(&clean);
        Ok::<_, ()>(clean)
    });
    let clean = match done {
        Ok(Ok(clean)) => clean,
        Ok(Err(())) => return detail(500, "The settings could not be saved."),
        Err(e) => return e.into_response(),
    };
    ctx.host
        .note(&parts, "crew.change", "Changed the crew page's setup", "", Some(json!({"show_plan": clean["show_plan"], "geofence": !clean["geofence"].is_null(), "remote_app": clean["remote_app"]})))
        .await;
    Json(current_settings(&ctx)).into_response()
}

// -------------------------------------------------------------------------------------------------------------- people
async fn people_list(ctx: &Ctx) -> Result<Value, Response> {
    let pool = pool(ctx)?;
    let name = namer(directory(ctx).await);
    let people = store::people_list(&pool, &*name).await.map_err(fail)?;
    Ok(json!({"people": people, "planning_center": ctx.host.using::<PlanLink>(PLAN_LINK).is_some()}))
}

async fn people_get(State(ctx): State<Ctx>) -> Response {
    match people_list(&ctx).await {
        Ok(v) => Json(v).into_response(),
        Err(r) => r,
    }
}

async fn people_role(State(ctx): State<Ctx>, Path(user_id): Path<i64>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let pool = match pool(&ctx) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let raw = match &payload["crew_role"] {
        Value::Null => None,
        Value::String(s) => Some(s.as_str()),
        _ => return detail(400, "A role is one line of text."),
    };
    let name = namer(directory(&ctx).await);
    match store::set_role(&pool, user_id, raw, &*name).await {
        Ok(role) => {
            ctx.hub.drop_user(user_id); // their role channel changed: their open chat reconnects and reloads
            ctx.host.note(&parts, "crew.role", "Set a crew role", &user_id.to_string(), Some(json!({"crew_role": role}))).await;
            Json(json!({"crew_role": role})).into_response()
        }
        Err(e) => fail(e),
    }
}

/// Accept or dismiss the Planning Center spelling suggested for a person's name.
async fn people_name(State(ctx): State<Ctx>, Path(user_id): Path<i64>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let (pool, who) = match (pool(&ctx), me(&ctx, &parts).await) {
        (Ok(p), Ok(w)) => (p, w),
        (Err(r), _) | (_, Err(r)) => return r,
    };
    match payload["action"].as_str() {
        Some("accept") => {
            let name = match store::suggestion(&pool, user_id).await {
                Ok(Some(n)) => n,
                Ok(None) => return detail(404, "There is no name to accept."),
                Err(e) => return fail(e),
            };
            if let Err(sentence) = ctx.host.rename_user(&parts, user_id, &name).await {
                return detail(403, sentence);
            }
            if let Err(e) = store::clear_suggestion(&pool, user_id, who.id).await {
                return fail(e);
            }
            ctx.host.note(&parts, "crew.name", "Accepted the Planning Center spelling of a name", &user_id.to_string(), None).await;
            Json(json!({"name": name})).into_response()
        }
        Some("dismiss") => match store::dismiss_name(&pool, user_id).await {
            Ok(()) => Json(json!({"ok": true})).into_response(),
            Err(e) => fail(e),
        },
        _ => detail(400, "Choose accept or dismiss."),
    }
}

async fn people_unlink(State(ctx): State<Ctx>, Path(user_id): Path<i64>, req: Request) -> Response {
    let (parts, _) = req.into_parts();
    let pool = match pool(&ctx) {
        Ok(p) => p,
        Err(r) => return r,
    };
    match store::unlink(&pool, user_id).await {
        Ok(()) => {
            ctx.host.note(&parts, "crew.unmatch", "Removed a Planning Center match", &user_id.to_string(), None).await;
            Json(json!({"ok": true})).into_response()
        }
        Err(e) => fail(e),
    }
}

// ------------------------------------------------------------------------------------------------------------- check-in
async fn my_checkin(ctx: &Ctx, pool: &SqlitePool, me: &Caller, parts: &Parts) -> Result<Value, Response> {
    let key = plan_key(ctx);
    let row = store::arrival(pool, me.id, &key).await.map_err(fail)?;
    let fence = current_settings(ctx)["geofence"].clone();
    Ok(json!({"arrived": row.is_some(), "ts": row.as_ref().map(|r| r.0), "method": row.map_or_default(|r| r.1),
              "lan": checkin::is_lan(&peer_ip(parts)), "geofence": !fence.is_null()}))
}

async fn checkin_state(State(ctx): State<Ctx>, req: Request) -> Response {
    let (parts, _) = req.into_parts();
    let (pool, who) = match (pool(&ctx), me(&ctx, &parts).await) {
        (Ok(p), Ok(w)) => (p, w),
        (Err(r), _) | (_, Err(r)) => return r,
    };
    my_checkin(&ctx, &pool, &who, &parts).await.map_or_else(|r| r, |v| Json(v).into_response())
}

async fn checkin_now(State(ctx): State<Ctx>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let (pool, who) = match (pool(&ctx), me(&ctx, &parts).await) {
        (Ok(p), Ok(w)) => (p, w),
        (Err(r), _) | (_, Err(r)) => return r,
    };
    let method = if checkin::is_lan(&peer_ip(&parts)) {
        "network"
    } else if checkin::inside(&current_settings(&ctx)["geofence"], &payload["lat"], &payload["lon"], &payload["accuracy"]) {
        "geofence"
    } else {
        return detail(403, "Relay cannot tell you are at the church.");
    };
    let key = plan_key(&ctx);
    if let Err(e) = store::arrive(&pool, who.id, &key, method, now()).await {
        return fail(e);
    }
    ctx.host.note(&parts, "crew.checkin", "Checked in at the church", "", Some(json!({"method": method}))).await;
    my_checkin(&ctx, &pool, &who, &parts).await.map_or_else(|r| r, |v| Json(v).into_response())
}

// ------------------------------------------------------------------------------------------------------------- devices
async fn my_devices(ctx: &Ctx, pool: &SqlitePool, who: &Caller, parts: &Parts) -> Result<Value, Response> {
    let mine: Vec<Value> = devices::mine(pool, who.id)
        .await
        .map_err(fail)?
        .into_iter()
        .map(|d| json!({"id": d["id"], "kind": d["kind"], "value": d["value"], "label": d["label"], "added_by": d["added_by"]}))
        .collect();
    let presence = ctx.host.using::<relay_core::caps::PresenceCap>(relay_core::caps::PRESENCE);
    let here = presence.as_ref().and_then(|p| p.0.by_ip(&peer_ip(parts)));
    let this = here.map(|h| {
        let owned = mine.iter().any(|d| d["kind"] == "mac" && d["value"] == h["mac"]);
        let text = |k: &str| h[k].as_str().unwrap_or("").to_owned();
        json!({"name": if text("name").is_empty() { text("hostname") } else { text("name") }, "hostname": text("hostname"), "private": h["private"] == true, "yours": owned})
    });
    Ok(json!({"devices": mine, "wifi": presence.is_some(), "this": this}))
}

async fn devices_get(State(ctx): State<Ctx>, req: Request) -> Response {
    let (parts, _) = req.into_parts();
    let (pool, who) = match (pool(&ctx), me(&ctx, &parts).await) {
        (Ok(p), Ok(w)) => (p, w),
        (Err(r), _) | (_, Err(r)) => return r,
    };
    my_devices(&ctx, &pool, &who, &parts).await.map_or_else(|r| r, |v| Json(v).into_response())
}

async fn devices_add(State(ctx): State<Ctx>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let (pool, who) = match (pool(&ctx), me(&ctx, &parts).await) {
        (Ok(p), Ok(w)) => (p, w),
        (Err(r), _) | (_, Err(r)) => return r,
    };
    if let Err(e) = devices::add(&pool, who.id, &payload["kind"], &payload["value"], &payload["label"], "self", &user_agent(&parts)).await {
        return fail(e);
    }
    ctx.host.note(&parts, "crew.device_add", "Added a device for Wi-Fi check-in", "", Some(json!({"kind": payload["kind"]}))).await;
    my_devices(&ctx, &pool, &who, &parts).await.map_or_else(|r| r, |v| Json(v).into_response())
}

async fn devices_remove(State(ctx): State<Ctx>, Path(device_id): Path<i64>, req: Request) -> Response {
    let (parts, _) = req.into_parts();
    let (pool, who) = match (pool(&ctx), me(&ctx, &parts).await) {
        (Ok(p), Ok(w)) => (p, w),
        (Err(r), _) | (_, Err(r)) => return r,
    };
    match devices::remove(&pool, device_id, Some(who.id)).await {
        Ok(true) => {}
        Ok(false) => return detail(404, "That device is not on your list."),
        Err(e) => return fail(e),
    }
    ctx.host.note(&parts, "crew.device_remove", "Removed a device from Wi-Fi check-in", "", None).await;
    my_devices(&ctx, &pool, &who, &parts).await.map_or_else(|r| r, |v| Json(v).into_response())
}

async fn admin_devices_body(ctx: &Ctx, pool: &SqlitePool) -> Response {
    match devices::everyone(pool).await {
        Ok(d) => Json(json!({"devices": d, "wifi": ctx.host.using::<relay_core::caps::PresenceCap>(relay_core::caps::PRESENCE).is_some()})).into_response(),
        Err(e) => fail(e),
    }
}

async fn admin_devices(State(ctx): State<Ctx>) -> Response {
    match pool(&ctx) {
        Ok(p) => admin_devices_body(&ctx, &p).await,
        Err(r) => r,
    }
}

async fn admin_devices_add(State(ctx): State<Ctx>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let pool = match pool(&ctx) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let Some(uid) = int_id(&payload["user_id"]) else { return detail(400, "Pick a person.") };
    let known: Result<Option<i64>, _> = sqlx::query_scalar("select id from users where id = ?").bind(uid).fetch_optional(&pool).await;
    match known {
        Ok(Some(_)) => {}
        Ok(None) => return detail(400, "Pick a person."),
        Err(e) => return fail(e.into()),
    }
    match devices::add(&pool, uid, &payload["kind"], &payload["value"], &payload["label"], "admin", "").await {
        Ok(row) => ctx.host.note(&parts, "crew.device_add", "Added a device for Wi-Fi check-in", &uid.to_string(), Some(json!({"kind": row["kind"]}))).await,
        Err(e) => return fail(e),
    }
    admin_devices_body(&ctx, &pool).await
}

async fn admin_devices_remove(State(ctx): State<Ctx>, Path(device_id): Path<i64>, req: Request) -> Response {
    let (parts, _) = req.into_parts();
    let pool = match pool(&ctx) {
        Ok(p) => p,
        Err(r) => return r,
    };
    match devices::remove(&pool, device_id, None).await {
        Ok(true) => {}
        Ok(false) => return detail(404, "No such device."),
        Err(e) => return fail(e),
    }
    ctx.host.note(&parts, "crew.device_remove", "Removed a device from Wi-Fi check-in", &device_id.to_string(), None).await;
    admin_devices_body(&ctx, &pool).await
}


// ------------------------------------------------------------------------------------------------- public, no sign-in
// Public on purpose, because a browser fetches them without the sign-in cookie: they carry nothing but the page's name and icons.
fn with(content_type: &'static str, headers: &[(&'static str, &'static str)], body: impl Into<Body>) -> Response {
    let mut r = Response::new(body.into());
    r.headers_mut().insert("content-type", HeaderValue::from_static(content_type));
    for (k, v) in headers {
        r.headers_mut().insert(*k, HeaderValue::from_static(v));
    }
    r
}

async fn manifest(State(ctx): State<Ctx>) -> Response {
    let name = current_settings(&ctx)["name"].clone();
    let icons = json!([
        {"src": "/static/brand/icon-192.png", "sizes": "192x192", "type": "image/png"},
        {"src": "/static/brand/icon-512.png", "sizes": "512x512", "type": "image/png"},
        {"src": "/static/brand/icon-maskable-512.png", "sizes": "512x512", "type": "image/png", "purpose": "maskable"},
    ]);
    let doc = json!({"name": name, "short_name": name, "id": "/crew", "start_url": "/crew", "scope": "/crew", "display": "standalone",
                     "background_color": "#000000", "theme_color": "#000000", "icons": icons});
    with("application/manifest+json", &[("cache-control", "no-cache")], doc.to_string())
}

/// The service worker. Its default scope would be `/crew/_/`, so `Service-Worker-Allowed` widens it to the page.
async fn service_worker() -> Response {
    with("text/javascript", &[("cache-control", "no-cache"), ("service-worker-allowed", "/crew")], include_str!("../../../../app/modules/crew/static/sw.js"))
}

async fn offline() -> Response {
    with("text/html; charset=utf-8", &[("cache-control", "no-cache")], include_str!("../../../../app/modules/crew/templates/offline.html"))
}

/// Relay's mark for the join page, which is on its own port and cannot reach `/static`.
async fn join_mark() -> Response {
    with("image/svg+xml", &[("cache-control", "max-age=86400")], include_str!("../../../../app/static/brand/relay-mark.svg"))
}

// ----------------------------------------------------------------------------------------------------------- notifications
async fn notifications_body(ctx: &Ctx, c: &Call) -> Result<Value, Response> {
    let name = namer(c.dir.clone());
    let tracks = tracks(ctx);
    Ok(json!({"notifications": notifications::recent(&c.pool, now()).await.map_err(fail)?,
              "targets": notifications::targets(&c.pool, &tracks, &*name).await.map_err(fail)?,
              "planning_center": ctx.host.using::<PlanLink>(PLAN_LINK).is_some()}))
}

async fn notifications_get(State(ctx): State<Ctx>, req: Request) -> Response {
    let c = start!(ctx, req, false);
    notifications_body(&ctx, &c).await.map_or_else(|r| r, |v| Json(v).into_response())
}

async fn notifications_send(State(ctx): State<Ctx>, req: Request) -> Response {
    let c = start!(ctx, req, true);
    let tracks = tracks(&ctx);
    let (users, unknown_teams) = match notifications::chosen(&c.pool, &c.body["users"], &c.body["teams"], &tracks).await {
        Ok(u) => u,
        Err(e) => return fail(e),
    };
    let (ids, unmatched) = match notifications::resolve(&c.pool, &users, &c.body["teams"], &tracks, None).await {
        Ok(x) => x,
        Err(e) => return fail(e),
    };
    let note = match notifications::create(&c.pool, &c.body["message"], Some(c.me.id), &ids, now()).await {
        Ok(n) => n,
        Err(e) => return fail(e),
    };
    ctx.host.note(&c.parts, "crew.page", "Notified the crew", &note.to_string(), Some(json!({"people": ids.len()}))).await;
    Json(json!({"id": note, "people": ids.len(), "unmatched": unmatched, "unknown_teams": unknown_teams})).into_response()
}

// ------------------------------------------------------------------------------------------------------------- call times
fn schedules_of(ctx: &Ctx) -> Value {
    ctx.host.settings("schedules").unwrap_or(Value::Null)
}

async fn calltimes_body(ctx: &Ctx, c: &Call) -> Result<Value, Response> {
    let schedules = schedules_of(ctx);
    let rules = calltimes::list_rules(&c.pool, dir_of(&c.dir), &schedules).await.map_err(fail)?;
    let teams: Vec<Value> = dir_of(&c.dir).map_or_default(relay_core::caps::Directory::teams).into_iter().map(|t| json!({"ref": t.reference, "name": t.name, "parent": null, "missing": t.missing})).collect();
    let named: Vec<Value> = schedules
        .as_array()
        .into_iter()
        .flatten()
        .map(|s| json!({"ref": format!("{}{}", relay_core::schedules::REF_PREFIX, s["id"].as_str().unwrap_or("")), "name": s["name"]}))
        .collect();
    Ok(json!({"rules": rules, "teams": teams, "schedules": named, "planning_center": ctx.host.using::<PlanLink>(PLAN_LINK).is_some()}))
}

async fn calltimes_get(State(ctx): State<Ctx>, req: Request) -> Response {
    let c = start!(ctx, req, false);
    calltimes_body(&ctx, &c).await.map_or_else(|r| r, |v| Json(v).into_response())
}

async fn calltimes_add(State(ctx): State<Ctx>, req: Request) -> Response {
    let c = start!(ctx, req, true);
    let rule = match calltimes::clean(dir_of(&c.dir), &c.body, &schedules_of(&ctx)) {
        Ok(r) => r,
        Err(e) => return fail(e),
    };
    let id = match calltimes::save(&c.pool, &rule, None).await {
        Ok(id) => id,
        Err(e) => return fail(e),
    };
    ctx.host.note(&c.parts, "crew.calltime_add", "Added a call-time notification", &id.to_string(), Some(json!({"team": rule["team"]}))).await;
    calltimes_body(&ctx, &c).await.map_or_else(|r| r, |v| Json(v).into_response())
}

async fn calltimes_change(State(ctx): State<Ctx>, Path(rule_id): Path<i64>, req: Request) -> Response {
    let c = start!(ctx, req, true);
    let held: Option<String> = if c.body["enabled"] == false {
        sqlx::query_scalar("select schedule_ref from crew_calltimes where id = ?").bind(rule_id).fetch_optional(&c.pool).await.unwrap_or(None)
    } else {
        None
    };
    let rule = match calltimes::clean_change(dir_of(&c.dir), &c.body, &schedules_of(&ctx), held.as_deref()) {
        Ok(r) => r,
        Err(e) => return fail(e),
    };
    if let Err(e) = calltimes::save(&c.pool, &rule, Some(rule_id)).await {
        return fail(e);
    }
    ctx.host.note(&c.parts, "crew.calltime_change", "Changed a call-time notification", &rule_id.to_string(), Some(json!({"team": rule["team"], "enabled": rule["enabled"]}))).await;
    calltimes_body(&ctx, &c).await.map_or_else(|r| r, |v| Json(v).into_response())
}

async fn calltimes_delete(State(ctx): State<Ctx>, Path(rule_id): Path<i64>, req: Request) -> Response {
    let c = start!(ctx, req, false);
    if let Err(e) = calltimes::delete(&c.pool, rule_id).await {
        return fail(e);
    }
    ctx.host.note(&c.parts, "crew.calltime_delete", "Removed a call-time notification", &rule_id.to_string(), None).await;
    calltimes_body(&ctx, &c).await.map_or_else(|r| r, |v| Json(v).into_response())
}

// ---------------------------------------------------------------------------------------------------------------- chat
fn query_value(query: &Option<String>, name: &str) -> Option<String> {
    query.as_deref()?.split('&').find_map(|p| p.strip_prefix(&format!("{name}="))).map(percent_decode)
}

/// The chat's channels plus a read-only one for each talkback lane this person is on (#716), while something offers them. Their text is never stored here:
/// history, posting and notifications know nothing of these channels.
async fn with_talkback(ctx: &Ctx, user: i64, mut channels: Vec<Value>) -> Vec<Value> {
    if let Some(talkback) = ctx.host.using::<TalkbackLines>(TALKBACK_LINES) {
        for lane in (talkback.lanes_of)(user).await {
            let (id, name) = (lane["id"].as_str().unwrap_or(""), lane["name"].as_str().unwrap_or(""));
            // A lane left with its first name is just "Talkback".
            let title = if name == "Talkback" { name.to_owned() } else { format!("Talkback: {name}") };
            channels.push(json!({"id": format!("talkback:{id}"), "title": title, "push": false, "lane": id}));
        }
    }
    channels
}

/// One talkback lane's feed, passed on as it is: who may read it is decided by whoever offers it.
async fn chat_talkback(State(ctx): State<Ctx>, RawQuery(query): RawQuery, req: Request) -> Response {
    let c = start!(ctx, req, false);
    let Some(talkback) = ctx.host.using::<TalkbackLines>(TALKBACK_LINES) else { return detail(404, "There is no such talkback lane.") };
    (talkback.follow)(c.me.id, query_value(&query, "lane").unwrap_or_default(), c.parts.headers.clone()).await
}

async fn chat_channels(State(ctx): State<Ctx>, req: Request) -> Response {
    let c = start!(ctx, req, false);
    let name = namer(c.dir.clone());
    match chat::channels_for(&c.pool, &c.me, &*name).await {
        Ok(channels) => Json(json!({"me": c.me.id, "channels": with_talkback(&ctx, c.me.id, channels).await, "moderator": c.me.can("crew.moderate")})).into_response(),
        Err(e) => fail(e),
    }
}

async fn chat_history(State(ctx): State<Ctx>, RawQuery(query): RawQuery, req: Request) -> Response {
    let c = start!(ctx, req, false);
    let Some(channel) = query_value(&query, "channel") else { return detail(422, "That request is not valid.") };
    let after = query_value(&query, "after").and_then(|a| a.parse::<i64>().ok()).unwrap_or(0).max(0);
    let name = namer(c.dir.clone());
    match chat::can_read(&c.pool, &c.me, &json!(channel), &*name).await {
        Ok(true) => {}
        Ok(false) => return detail(403, "You cannot read that channel."),
        Err(e) => return fail(e),
    }
    let seen = match chat::history(&c.pool, &channel, chat::MIRROR, after).await {
        Ok(messages) => chat::for_viewer(&c.pool, &c.me, messages).await,
        Err(e) => Err(e),
    };
    match seen {
        Ok(messages) => Json(json!({"channel": channel, "messages": messages})).into_response(),
        Err(e) => fail(e),
    }
}

async fn chat_send(State(ctx): State<Ctx>, req: Request) -> Response {
    let c = start!(ctx, req, true);
    let key = c.body["key"].as_str().unwrap_or("");
    if let Some(msg) = ctx.sent.find(c.me.id, key) {
        return Json(json!({"message": msg})).into_response();
    }
    let not_allowed = settings::clean_words(&current_settings(&ctx)["chat_words"]);
    if c.body["body"].as_str().is_some_and(|b| chat::objectionable(b, &not_allowed)) {
        return detail(400, "That message has a word your church does not allow in chat.");
    }
    let name = namer(c.dir.clone());
    let msg = match chat::post(&c.pool, &ctx.rate, &c.me, &c.body["channel"], &c.body["body"], &*name, now()).await {
        Ok(m) => m,
        Err(e) => return fail(e),
    };
    ctx.sent.keep(c.me.id, key, &msg);
    ctx.hub.publish(msg["channel"].as_str().unwrap_or(""), &json!({"type": "message", "message": msg}));
    ctx.host.note(&c.parts, "crew.chat_send", "Sent a chat message", msg["channel"].as_str().unwrap_or(""), None).await;
    // The quiet notifications go in the background: the sender does not wait for the push services.
    let sender = ctx.sender.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
    if let Some(sender) = sender {
        let (host, pool, hub, message, current) = (ctx.host.clone(), c.pool.clone(), ctx.hub.watching(), msg.clone(), namer(c.dir.clone()));
        tokio::spawn(async move {
            if let Err(e) = chat::notify(&pool, &host, &message, &hub, &sender, &*current, now() as u64).await {
                tracing::warn!("crew: chat notification failed: {}", e.text);
            }
        });
    }
    Json(json!({"message": msg})).into_response()
}

async fn chat_delete(State(ctx): State<Ctx>, Path(message_id): Path<i64>, req: Request) -> Response {
    let c = start!(ctx, req, false);
    let name = namer(c.dir.clone());
    let msg = match chat::remove(&c.pool, &c.me, message_id, &*name).await {
        Ok(m) => m,
        Err(e) => return fail(e),
    };
    let channel = msg["channel"].as_str().unwrap_or("");
    ctx.hub.publish(channel, &json!({"type": "delete", "channel": channel, "id": msg["id"]}));
    ctx.host.note(&c.parts, "crew.chat_delete", "Deleted a chat message", channel, Some(json!({"own": msg["user_id"].as_i64() == Some(c.me.id)}))).await;
    Json(json!({"ok": true})).into_response()
}

async fn chat_report(State(ctx): State<Ctx>, Path(message_id): Path<i64>, req: Request) -> Response {
    let c = start!(ctx, req, false);
    let name = namer(c.dir.clone());
    let msg = match chat::report(&c.pool, &c.me, message_id, &*name).await {
        Ok(m) => m,
        Err(e) => return fail(e),
    };
    let channel = msg["channel"].as_str().unwrap_or("");
    ctx.hub.tell_moderators(&json!({"type": "report", "channel": channel}));
    ctx.host.note(&c.parts, "crew.chat_report", "Reported a chat message", channel, None).await;
    Json(json!({"ok": true})).into_response()
}

async fn chat_dismiss(State(ctx): State<Ctx>, Path(message_id): Path<i64>, req: Request) -> Response {
    let c = start!(ctx, req, false);
    if let Err(e) = chat::dismiss(&c.pool, &c.me, message_id).await {
        return fail(e);
    }
    ctx.hub.tell_moderators(&json!({"type": "report"}));
    ctx.host.note(&c.parts, "crew.chat_report_clear", "Kept a reported chat message", "", None).await;
    Json(json!({"ok": true})).into_response()
}

/// `POST` takes a message's id (block who wrote it); `DELETE` an account's (unblock them).
async fn chat_block(State(ctx): State<Ctx>, Path(message_id): Path<i64>, req: Request) -> Response {
    let c = start!(ctx, req, false);
    let name = namer(c.dir.clone());
    if let Err(e) = chat::block(&c.pool, &c.me, message_id, &*name).await {
        return fail(e);
    }
    ctx.hub.drop_user(c.me.id); // their open chats reconnect without the blocked person
    ctx.host.note(&c.parts, "crew.chat_block", "Blocked someone in chat", "", None).await;
    Json(json!({"ok": true})).into_response()
}

async fn chat_unblock(State(ctx): State<Ctx>, Path(user_id): Path<i64>, req: Request) -> Response {
    let c = start!(ctx, req, false);
    if let Err(e) = chat::unblock(&c.pool, c.me.id, user_id).await {
        return fail(e);
    }
    ctx.hub.drop_user(c.me.id);
    Json(json!({"ok": true})).into_response()
}

async fn chat_blocks(State(ctx): State<Ctx>, req: Request) -> Response {
    let c = start!(ctx, req, false);
    match chat::blocks(&c.pool, c.me.id).await {
        Ok(blocked) => Json(json!({"blocked": blocked})).into_response(),
        Err(e) => fail(e),
    }
}

async fn chat_push(State(ctx): State<Ctx>, req: Request) -> Response {
    let c = start!(ctx, req, true);
    let name = namer(c.dir.clone());
    if let Err(e) = chat::set_push(&c.pool, &c.me, &c.body["channel"], &c.body["on"], &*name).await {
        return fail(e);
    }
    match chat::channels_for(&c.pool, &c.me, &*name).await {
        Ok(channels) => Json(json!({"channels": with_talkback(&ctx, c.me.id, channels).await})).into_response(),
        Err(e) => fail(e),
    }
}

/// Server-sent events for every channel this person may read: `{"type": "message" | "delete", ...}`. The phone reloads the newest messages whenever the
/// stream (re)connects, so nothing has to be replayed.
async fn chat_stream(State(ctx): State<Ctx>, req: Request) -> Response {
    let c = start!(ctx, req, false);
    let name = namer(c.dir.clone());
    let role_chan = match chat::own_channel(&c.pool, c.me.id, &*name).await {
        Ok(r) => r,
        Err(e) => return fail(e),
    };
    let hidden = match chat::blocked(&c.pool, c.me.id).await {
        Ok(h) => h,
        Err(e) => return fail(e),
    };
    let (id, mut events) = ctx.hub.subscribe(&c.me, role_chan);
    ctx.hub.hide(id, hidden);
    let (out, body) = tokio::sync::mpsc::channel::<Result<bytes::Bytes, std::convert::Infallible>>(8);
    let hub = std::sync::Arc::clone(&ctx.hub);
    tokio::spawn(async move {
        let frame = |v: &Value| bytes::Bytes::from(format!("data: {v}\n\n"));
        if out.send(Ok(frame(&json!({"type": "ready"})))).await.is_ok() {
            loop {
                // A phone that goes away gives up its place at once: while it holds one, it counts as here and gets no push.
                let next = tokio::select! {
                    next = tokio::time::timeout(HEARTBEAT, events.recv()) => next,
                    () = out.closed() => break,
                };
                let sent = match next {
                    Err(_) => out.send(Ok(frame(&json!({"type": "tick"})))).await, // quiet: the stream is still up
                    Ok(Some(event)) => out.send(Ok(frame(&event))).await,
                    Ok(None) => break, // closed by the hub: the phone reconnects and reloads
                };
                if sent.is_err() {
                    break; // the phone went away
                }
            }
        }
        hub.unsubscribe(id);
    });
    let mut resp = Response::new(Body::from_stream(tokio_stream::wrappers::ReceiverStream::new(body)));
    let h = resp.headers_mut();
    h.insert("content-type", HeaderValue::from_static("text/event-stream"));
    h.insert("cache-control", HeaderValue::from_static("no-cache, no-transform"));
    h.insert("x-accel-buffering", HeaderValue::from_static("no"));
    resp
}

/// How long a quiet stream waits before it says it is still there.
pub const HEARTBEAT: std::time::Duration = std::time::Duration::from_secs(15);

// ----------------------------------------------------------------------------------------------------------- resources
fn hosts(ctx: &Ctx) -> Vec<String> {
    settings::clean_hosts(&current_settings(ctx)["embed_hosts"])
}

async fn my_resources(ctx: &Ctx, c: &Call) -> Result<Value, Response> {
    let tracks = tracks(ctx);
    let operator = c.me.can("crew.resources_edit");
    let leads = checklists::leads_of(&c.pool, dir_of(&c.dir), c.me.id).await.map_err(fail)?;
    let list = resources::mine(&c.pool, dir_of(&c.dir), c.me.id, &tracks).await.map_err(fail)?;
    Ok(json!({"resources": list, "editor": operator || !leads.is_empty(), "all": operator}))
}

async fn resources_mine(State(ctx): State<Ctx>, req: Request) -> Response {
    let c = start!(ctx, req, false);
    my_resources(&ctx, &c).await.map_or_else(|r| r, |v| Json(v).into_response())
}

async fn res_edit(c: &Call, position: &str, reference: &str) -> Result<(), Response> {
    if checklists::can_edit(&c.pool, dir_of(&c.dir), &c.me, position, "crew.resources_edit", reference).await.map_err(fail)? {
        return Ok(());
    }
    Err(detail(
        403,
        if position.is_empty() && reference.is_empty() { "Only an operator adds a resource for everyone." } else { "You can add resources only for the positions you lead." },
    ))
}

async fn manage_body(ctx: &Ctx, c: &Call) -> Result<Value, Response> {
    let all = c.me.can("crew.resources_edit");
    let leads = checklists::leads_of(&c.pool, dir_of(&c.dir), c.me.id).await.map_err(fail)?;
    if !all && leads.is_empty() {
        return Err(detail(403, "You cannot edit resources."));
    }
    let mut editable = Vec::new();
    for r in resources::all_rows(&c.pool, dir_of(&c.dir)).await.map_err(fail)? {
        if checklists::can_edit(&c.pool, dir_of(&c.dir), &c.me, r["position"].as_str().unwrap_or(""), "crew.resources_edit", r["position_ref"].as_str().unwrap_or("")).await.map_err(fail)? {
            editable.push(r);
        }
    }
    let picks = if all { picks(dir_of(&c.dir)) } else { lead_picks(c).await? };
    Ok(json!({"resources": editable, "picks": picks, "all": all, "leads": leads, "embed_hosts": hosts(ctx), "limit": resources::FILE_LIMIT}))
}

async fn resources_manage(State(ctx): State<Ctx>, req: Request) -> Response {
    let c = start!(ctx, req, false);
    manage_body(&ctx, &c).await.map_or_else(|r| r, |v| Json(v).into_response())
}

async fn resources_add_link(State(ctx): State<Ctx>, req: Request) -> Response {
    let c = start!(ctx, req, true);
    let (reference, position) = match resources::clean_position(dir_of(&c.dir), &c.body["position"], &c.body["position_ref"]) {
        Ok(p) => p,
        Err(e) => return fail(e),
    };
    if let Err(r) = res_edit(&c, &position, &reference).await {
        return r;
    }
    let id = match resources::add_url(&c.pool, dir_of(&c.dir), c.me.id, &c.body["kind"], &c.body["title"], &c.body["position"], &c.body["url"], &hosts(&ctx), &c.body["position_ref"]).await {
        Ok(id) => id,
        Err(e) => return fail(e),
    };
    ctx.host.note(&c.parts, "crew.resource_add", "Added a crew resource", &id.to_string(), Some(json!({"kind": c.body["kind"]}))).await;
    manage_body(&ctx, &c).await.map_or_else(|r| r, |v| Json(v).into_response())
}

/// A file, sent as the raw request body. The position is checked before any of it is read.
async fn resources_add_file(State(ctx): State<Ctx>, RawQuery(query): RawQuery, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let (pool, me) = match (pool(&ctx), me(&ctx, &parts).await) {
        (Ok(p), Ok(w)) => (p, w),
        (Err(r), _) | (_, Err(r)) => return r,
    };
    let c = Call { parts, body: Value::Null, pool, me, dir: directory(&ctx).await };
    let (title, position, position_ref) = (query_value(&query, "title").unwrap_or_default(), query_value(&query, "position").unwrap_or_default(), query_value(&query, "position_ref").unwrap_or_default());
    let pick = match resources::clean_position(dir_of(&c.dir), &json!(position), &json!(position_ref)) {
        Ok(p) => p,
        Err(e) => return fail(e),
    };
    if let Err(r) = res_edit(&c, &pick.1, &pick.0).await {
        return r;
    }
    let declared = c.parts.headers.get("content-length").and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<u64>().ok());
    if declared.is_some_and(|n| n > resources::FILE_LIMIT + 1024) {
        return detail(413, "That file is too large. Files can be up to 25 MB.");
    }
    let id = match resources::add_file(&c.pool, c.me.id, &title, pick, body, &resources::folder()).await {
        Ok(id) => id,
        Err(e) => return fail(e),
    };
    ctx.host.note(&c.parts, "crew.resource_add", "Added a crew resource", &id.to_string(), Some(json!({"kind": "file"}))).await;
    manage_body(&ctx, &c).await.map_or_else(|r| r, |v| Json(v).into_response())
}

async fn resources_change(State(ctx): State<Ctx>, Path(rid): Path<i64>, req: Request) -> Response {
    let c = start!(ctx, req, true);
    let old = match resources::get(&c.pool, rid).await {
        Ok(Some(o)) => o,
        Ok(None) => return detail(404, "No such resource."),
        Err(e) => return fail(e),
    };
    if let Err(r) = res_edit(&c, old["position"].as_str().unwrap_or(""), old["position_ref"].as_str().unwrap_or("")).await {
        return r;
    }
    let (reference, position) = match resources::clean_position(dir_of(&c.dir), &c.body["position"], &c.body["position_ref"]) {
        Ok(p) => p,
        Err(e) => return fail(e),
    };
    if let Err(r) = res_edit(&c, &position, &reference).await {
        return r;
    }
    if let Err(e) = resources::change(&c.pool, dir_of(&c.dir), rid, &c.body["title"], &c.body["position"], &c.body["url"], &hosts(&ctx), &c.body["position_ref"]).await {
        return fail(e);
    }
    ctx.host.note(&c.parts, "crew.resource_change", "Changed a crew resource", &rid.to_string(), None).await;
    manage_body(&ctx, &c).await.map_or_else(|r| r, |v| Json(v).into_response())
}

async fn resources_delete(State(ctx): State<Ctx>, Path(rid): Path<i64>, req: Request) -> Response {
    let c = start!(ctx, req, false);
    let old = match resources::get(&c.pool, rid).await {
        Ok(Some(o)) => o,
        Ok(None) => return detail(404, "No such resource."),
        Err(e) => return fail(e),
    };
    if let Err(r) = res_edit(&c, old["position"].as_str().unwrap_or(""), old["position_ref"].as_str().unwrap_or("")).await {
        return r;
    }
    if let Err(e) = resources::delete(&c.pool, rid, &resources::folder()).await {
        return fail(e);
    }
    ctx.host.note(&c.parts, "crew.resource_delete", "Removed a crew resource", &rid.to_string(), Some(json!({"kind": old["kind"]}))).await;
    manage_body(&ctx, &c).await.map_or_else(|r| r, |v| Json(v).into_response())
}

/// A stored file, for a person it is shared with or who may edit its position. Pictures and text are shown with a locked-down policy; PDFs show in the
/// browser; Office files download.
async fn resources_file(State(ctx): State<Ctx>, Path(rid): Path<i64>, req: Request) -> Response {
    let c = start!(ctx, req, false);
    let row = match resources::get(&c.pool, rid).await {
        Ok(r) => r,
        Err(e) => return fail(e),
    };
    let tracks = tracks(&ctx);
    let Some(row) = row.filter(|r| r["kind"] == "file") else { return detail(404, "No such file.") };
    let shared = match resources::sees(&c.pool, dir_of(&c.dir), c.me.id, rid, &tracks).await {
        Ok(s) => s,
        Err(e) => return fail(e),
    };
    let editor = match checklists::can_edit(&c.pool, dir_of(&c.dir), &c.me, row["position"].as_str().unwrap_or(""), "crew.resources_edit", row["position_ref"].as_str().unwrap_or("")).await {
        Ok(e) => e,
        Err(e) => return fail(e),
    };
    if !(shared || editor) {
        return detail(404, "No such file.");
    }
    let looked = row.clone();
    let path = tokio::task::spawn_blocking(move || resources::file_path(&looked, &resources::folder())).await.ok().flatten();
    let Some(path) = path else { return detail(404, "That file is no longer on this machine.") };
    let ext = row["ext"].as_str().unwrap_or("");
    let Some((mime, inline)) = resources::kind_of(ext) else { return detail(404, "No such file.") };
    let Some(mut resp) = relay_core::files::serve(&path, &c.parts.headers, mime).await else { return detail(404, "That file is no longer on this machine.") };
    let clean: String = row["title"].as_str().unwrap_or("").chars().map(|ch| if ch.is_alphanumeric() || " ._-".contains(ch) { ch } else { '_' }).collect();
    let clean = if clean.trim().is_empty() { "file".to_owned() } else { clean.trim().to_owned() };
    let h = resp.headers_mut();
    h.insert("cache-control", HeaderValue::from_static("private, no-store"));
    h.insert("x-content-type-options", HeaderValue::from_static("nosniff"));
    if ext != "pdf" {
        h.insert("content-security-policy", HeaderValue::from_static("default-src 'none'; style-src 'unsafe-inline'; sandbox"));
    }
    let disposition = format!("{}; filename=\"{clean}.{ext}\"", if inline { "inline" } else { "attachment" });
    if let Ok(v) = HeaderValue::from_str(&disposition) {
        h.insert("content-disposition", v);
    }
    resp
}

// ---------------------------------------------------------------------------------------------------------------- activity
/// The crew activity trail (#235): the crew entries of the audit log, newest first. Shares its storage and its 90-day retention; only people who hold
/// `crew.activity` read it.
async fn activity(State(ctx): State<Ctx>, RawQuery(query): RawQuery, req: Request) -> Response {
    let c = start!(ctx, req, false);
    let (actor, kind) = (query_value(&query, "actor"), query_value(&query, "kind"));
    let days = query_value(&query, "days").and_then(|d| d.parse::<i64>().ok());
    let before = query_value(&query, "before").and_then(|d| d.parse::<i64>().ok());
    let kind = match kind.as_deref() {
        Some(k) if !k.is_empty() && !k.contains('.') => format!("crew.{k}"),
        Some(k) if k.starts_with("crew.") => k.to_owned(),
        _ => "crew".to_owned(),
    };
    let who = actor.as_deref().filter(|a| *a == "system" || a.bytes().all(|b| b.is_ascii_digit()) && !a.is_empty());
    let Some(mut found) = ctx.host.audit_search(who, &kind, days, before).await else { return detail(503, "The user database is not available.") };
    let people = sqlx::query(
        "select a.actor_id as id, a.actor_name as name from audit_log a join (select actor_id, max(id) as last from audit_log where action like 'crew.%' and actor_id is not null group by actor_id) m \
         on a.id = m.last order by lower(a.actor_name)",
    )
    .fetch_all(&c.pool)
    .await;
    let people: Vec<Value> = match people {
        Ok(rows) => rows.iter().map(|r| json!({"id": sqlx::Row::get::<i64, _>(r, "id"), "name": sqlx::Row::get::<String, _>(r, "name")})).collect(),
        Err(e) => return fail(e.into()),
    };
    found["people"] = json!(people);
    Json(found).into_response()
}

// -------------------------------------------------------------------------------------------------------------------- plan
/// Today's plan for the page, from Planning Center when that module is on and the setting allows it. Titles and times only: the people, mics and notes stay
/// on the production team's screen. The plan's notes are the ones the operator chose to show (#815): a note tied to teams goes only to
/// someone serving on one of them today.
/// The pre-service check, read only. Null where core has none to show.
async fn preservice(State(ctx): State<Ctx>, req: Request) -> Response {
    let _c = start!(ctx, req, false);
    let check = match ctx.host.using::<PreService>(PRE_SERVICE) {
        Some(check) => (check.0)().await,
        None => Value::Null,
    };
    Json(json!({ "check": check })).into_response()
}

async fn crew_plan(State(ctx): State<Ctx>, req: Request) -> Response {
    let c = start!(ctx, req, false);
    let person = match checklists::external_id(&c.pool, c.me.id).await {
        Ok(p) => p,
        Err(e) => return fail(e),
    };
    let tracks = tracks(&ctx);
    let mine: Vec<&str> = crate::plan::held(person.as_deref(), &tracks).iter().filter_map(|m| m["team_id"].as_str()).collect();
    let rundown = ctx.host.using::<RundownNow>(RUNDOWN_NOW);
    let (false, Some(rundown)) = (current_settings(&ctx)["show_plan"] == false, rundown) else { return Json(json!({"available": false, "plan": null})).into_response() };
    let msg = (rundown.0)("", "");
    if msg["plan"].is_null() {
        return Json(json!({"available": true, "plan": null})).into_response();
    }
    let items: Vec<Value> = msg["items"].as_array().into_iter().flatten().map(|i| json!({"title": i["title"], "kind": i["kind"], "planned": i["planned"], "state": i["state"]})).collect();
    Json(json!({"available": true, "plan": {"title": msg["plan"]["title"], "dates": msg["plan"]["dates"], "time": msg["time"]["hhmm"], "zone": msg["zone"],
                                           "current": msg["header"]["current"], "items": items, "notes": notes_for(&msg["plan_notes"], &mine)}}))
    .into_response()
}

/// The notes for everyone, and those of the teams in `mine`, as category, team names and text.
fn notes_for(notes: &Value, mine: &[&str]) -> Vec<Value> {
    notes
        .as_array()
        .into_iter()
        .flatten()
        .filter(|n| n["team_ids"].as_array().is_none_or(|t| t.is_empty() || t.iter().any(|id| id.as_str().is_some_and(|id| mine.contains(&id)))))
        .map(|n| json!({"category": n["category"], "teams": n["teams"], "text": n["text"]}))
        .collect()
}

// ----------------------------------------------------------------------------------------------------------------- pages
fn pages(ctx: &Ctx) -> Result<std::sync::Arc<PagesCap>, Response> {
    ctx.host.using::<PagesCap>(PAGES).ok_or_else(|| detail(503, "The pages are not available."))
}

/// The crew page: sign-in for a signed-out visitor, "not allowed" for a role without `crew.use`.
async fn crew_page(State(ctx): State<Ctx>, req: Request) -> Response {
    let (parts, _) = req.into_parts();
    let pages = match pages(&ctx) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let me = match pages.0.gate(&parts, "crew.use").await {
        Ok(me) => me,
        Err(response) => return response,
    };
    let s = current_settings(&ctx);
    // The role is a label: the page works without it.
    let role = match pool(&ctx) {
        Ok(pool) => {
            let name = namer(directory(&ctx).await);
            store::crew_role(&pool, me.id, &*name).await.unwrap_or_default()
        }
        Err(_) => String::new(),
    };
    let can = |p: &str| me.can(p);
    pages.0.render(
        "crew/crew.html",
        &json!({"app_name": s["name"], "show_plan": s["show_plan"], "user": {"id": me.id, "name": me.name, "username": me.username, "role": me.role}, "crew_role": role,
                "tools": pages.0.user_nav(&can), "tabs": pages.0.crew_nav(&can), "module_scripts": pages.0.crew_scripts(&can), "module_styles": pages.0.crew_styles(&can)}),
        200,
    )
}

/// `scheme://host[:port]path`, leaving the port out when it is the scheme's own.
fn link(scheme: &str, host: &str, port: u16, path: &str) -> String {
    let default = if scheme == "https" { 443 } else { 80 };
    if port == default { format!("{scheme}://{host}{path}") } else { format!("{scheme}://{host}:{port}{path}") }
}

/// The two addresses of the crew page for a phone (#236): the HTTPS one, on Relay's current LAN address and the HTTPS port (not the viewer port), and the
/// plain-HTTP join page the QR code points at, which explains the certificate first. `host` is what the phone itself reached, when it is the one asking.
fn join_addresses(ctx: &Ctx, host: Option<&str>) -> Value {
    let ips = ctx.host.using::<relay_core::screens::LinksCap>(relay_core::screens::LINKS).map_or_default(|l| (l.0)("crew"));
    let mut at = host.map(str::to_owned).or_else(|| ips.first().cloned()).unwrap_or_default();
    if at.contains(':') && !at.starts_with('[') {
        at = format!("[{at}]");
    }
    let join_port = u16::try_from(current_settings(ctx)["join_port"].as_u64().unwrap_or(8095)).unwrap_or(8095);
    let admin = ctx.host.using::<PagesCap>(PAGES).map_or(443, |p| p.0.admin_port());
    json!({"host": at, "crew_url": if at.is_empty() { String::new() } else { link("https", &at, admin, "/crew") },
           "join_url": if at.is_empty() { String::new() } else { link("http", &at, join_port, "/crew-join") }})
}

async fn join_get(State(ctx): State<Ctx>) -> Response {
    let mut out = join_addresses(&ctx, None);
    let fingerprint = pages(&ctx).ok().and_then(|p| p.0.certificate()).and_then(|pem| fingerprint(&pem));
    if let (Some(fp), Some(origin)) = (fingerprint, out["crew_url"].as_str().and_then(|u| u.strip_suffix("/crew")).map(str::to_owned)) {
        // The machine's own name finds Relay again after its address changes.
        let other = pages(&ctx).ok().and_then(|p| p.0.local_name().map(|name| format!("&alt={}", link("https", &name, p.0.admin_port(), "")))).unwrap_or_default();
        out["app_url"] = json!(format!("relaycrew://pair?url={origin}&fp={fp}{other}"));
        out["fingerprint"] = json!(fp);
    }
    Json(out).into_response()
}

/// SHA-256 of the first certificate in a PEM file, in hex: what the phone app pins (#502).
fn fingerprint(pem: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(pem).ok()?;
    let body = text.split("-----BEGIN CERTIFICATE-----").nth(1)?.split("-----END CERTIFICATE-----").next()?;
    let body: String = body.chars().filter(|c| !c.is_whitespace()).collect();
    let der = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, body).ok().filter(|d| !d.is_empty())?;
    Some(ring::digest::digest(&ring::digest::SHA256, &der).as_ref().iter().map(|b| format!("{b:02x}")).collect())
}

/// The Relay Crew app saying which phone it is on, after sign-in.
async fn phone_app(State(ctx): State<Ctx>, req: Request) -> Response {
    let c = start!(ctx, req, false);
    match devices::add_app(&c.pool, c.me.id, &user_agent(&c.parts)).await {
        Ok(()) => Json(json!({"ok": true})).into_response(),
        Err(e) => fail(e),
    }
}

/// Which cameras are on program and preview, for the phone app's tally. None without a switcher.
async fn tally(State(ctx): State<Ctx>) -> Response {
    let cameras = ctx.host.using::<relay_core::caps::TallyCap>(relay_core::caps::TALLY).map_or_default(|t| t.0.cameras());
    Json(json!({"cameras": cameras})).into_response()
}

/// This person's notifications still waiting for "Got it", for the phone app, which has no web push.
async fn notifications_waiting(State(ctx): State<Ctx>, req: Request) -> Response {
    let c = start!(ctx, req, false);
    // The app has been heard from: it still counts as this person's phone (`notifications::app_phones`).
    devices::app_seen(&c.pool, c.me.id, &user_agent(&c.parts)).await;
    match notifications::waiting_for(&c.pool, c.me.id, now()).await {
        Ok(list) => Json(json!({"notifications": list})).into_response(),
        Err(e) => fail(e),
    }
}

/// Public, on the join port only: how to trust Relay's certificate, then on to the crew page. Plain HTTP on purpose: a phone that does not trust the
/// certificate cannot show an HTTPS page, only a browser warning.
async fn join_page(State(ctx): State<Ctx>, req: Request) -> Response {
    let pages = match pages(&ctx) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let raw = req.headers().get("host").and_then(|v| v.to_str().ok()).unwrap_or("");
    // The name without its port; a bracketed IPv6 address keeps its brackets (Python kept the port on one: "[fd00::5]:8095").
    let host = match raw.strip_prefix('[').and_then(|rest| rest.find(']')) {
        Some(end) => &raw[..end + 2],
        None if raw.matches(':').count() == 1 => raw.split_once(':').map_or(raw, |h| h.0),
        None => raw,
    };
    let addr = join_addresses(&ctx, Some(host).filter(|h| !h.is_empty()));
    pages.0.render("crew/join.html", &json!({"app_name": current_settings(&ctx)["name"], "crew_url": addr["crew_url"], "have_cert": pages.0.certificate().is_some()}), 200)
}

/// Relay's certificate, which is public (the key never leaves the machine), for a phone to install.
async fn join_cert(State(ctx): State<Ctx>) -> Response {
    let Some(cert) = pages(&ctx).ok().and_then(|p| p.0.certificate()) else { return detail(404, "Relay has no certificate yet.") };
    let mut r = Response::new(Body::from(cert));
    let h = r.headers_mut();
    h.insert("content-type", HeaderValue::from_static("application/x-x509-ca-cert"));
    h.insert("content-disposition", HeaderValue::from_static("attachment; filename=\"relay.crt\""));
    h.insert("cache-control", HeaderValue::from_static("no-cache"));
    r
}

/// A person's own confirm page: the token is the proof, so no sign-in is needed, because it can do nothing but confirm that one notification.
fn notification_page(ctx: &Ctx, row: Option<Value>) -> Response {
    let pages = match pages(ctx) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let found = row.is_some();
    let row = row.unwrap_or(Value::Null);
    pages.0.render(
        "crew/notification.html",
        &json!({"app_name": current_settings(ctx)["name"], "found": found, "message": row["message"].as_str().unwrap_or(""), "sender": row["sender"].as_str().unwrap_or(""),
                "sent_ts": row["sent_ts"].as_i64().unwrap_or(0), "confirmed": !row["confirmed_at"].is_null() && found}),
        if found { 200 } else { 404 },
    )
}

async fn notification_open(State(ctx): State<Ctx>, Path(token): Path<String>) -> Response {
    let pool = match pool(&ctx) {
        Ok(p) => p,
        Err(r) => return r,
    };
    match notifications::by_token(&pool, &token).await {
        Ok(row) => notification_page(&ctx, row),
        Err(e) => fail(e),
    }
}

async fn notification_confirm(State(ctx): State<Ctx>, Path(token): Path<String>) -> Response {
    let pool = match pool(&ctx) {
        Ok(p) => p,
        Err(r) => return r,
    };
    match notifications::confirm(&pool, &token).await {
        Ok(row) => notification_page(&ctx, row),
        Err(e) => fail(e),
    }
}

/// Match names now, instead of waiting for Planning Center to change.
async fn people_scan(State(ctx): State<Ctx>) -> Response {
    if ctx.host.using::<PlanLink>(PLAN_LINK).is_none() {
        return detail(400, "Turn Planning Center on to match names.");
    }
    let pool = match pool(&ctx) {
        Ok(p) => p,
        Err(r) => return r,
    };
    crate::pager::sync_now(&ctx.host, &pool, &ctx.seen, true).await;
    people_get(State(ctx)).await
}

// ------------------------------------------------------------------------------------------------------------ web push
async fn push_key(State(ctx): State<Ctx>) -> Response {
    let pool = match pool(&ctx) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let secrets = ctx.host.using::<relay_core::caps::SecretsCap>(relay_core::caps::SECRETS);
    match notifications::public_key(&pool, secrets.as_ref().map(|s| &*s.0)).await {
        Ok(key) => Json(json!({"key": key})).into_response(),
        Err(e) => fail(e),
    }
}

async fn push_state(State(ctx): State<Ctx>, req: Request) -> Response {
    let c = start!(ctx, req, false);
    match notifications::subscribed(&c.pool, c.me.id).await {
        Ok(on) => Json(json!({"enabled": on})).into_response(),
        Err(e) => fail(e),
    }
}

async fn push_subscribe(State(ctx): State<Ctx>, req: Request) -> Response {
    let c = start!(ctx, req, true);
    match notifications::subscribe(&c.pool, c.me.id, &c.body, &user_agent(&c.parts)).await {
        Ok(()) => Json(json!({"enabled": true})).into_response(),
        Err(e) => fail(e),
    }
}

async fn push_unsubscribe(State(ctx): State<Ctx>, req: Request) -> Response {
    let c = start!(ctx, req, true);
    if let Err(e) = notifications::unsubscribe(&c.pool, c.me.id, &c.body["endpoint"]).await {
        return fail(e);
    }
    match notifications::subscribed(&c.pool, c.me.id).await {
        Ok(on) => Json(json!({"enabled": on})).into_response(),
        Err(e) => fail(e),
    }
}

// ------------------------------------------------------------------------------------------- booth-off and "No sound?"
/// The booth-off screen (#234): is capture running, and this person's call time and position. Only the person's own teams and next call time; nothing about
/// anyone else.
async fn crew_today(State(ctx): State<Ctx>, req: Request) -> Response {
    let c = start!(ctx, req, false);
    let tracks = tracks(&ctx);
    let name = namer(c.dir.clone());
    let pid = match checklists::external_id(&c.pool, c.me.id).await {
        Ok(p) => p,
        Err(e) => return fail(e),
    };
    let teams = crate::plan::teams_of(pid.as_deref(), &tracks);
    let schedules = schedules_of(&ctx);
    let rules = match calltimes::list_rules(&c.pool, dir_of(&c.dir), &schedules).await {
        Ok(r) => r,
        Err(e) => return fail(e),
    };
    let plan = ctx.host.using::<relay_core::caps::PlanCap>(relay_core::caps::PLAN);
    let call = calltimes::next_for(&rules, pid.as_deref(), &tracks, now(), &schedules, ctx.host.settings("timezone").and_then(|z| z.as_str().map(str::to_owned)).as_deref().unwrap_or(""), plan.as_ref().map(|p| &*p.times));
    let role = store::crew_role(&c.pool, c.me.id, &*name).await.unwrap_or_default();
    let running = match ctx.host.using::<CaptureCap>(CAPTURE) {
        Some(cap) => cap.0.state().await.is_some_and(|s| s["running"] == true),
        None => false,
    };
    let zone = ctx.host.using::<relay_core::caps::PlanCap>(relay_core::caps::PLAN).map(|p| (p.zone)()).filter(|z| !z.is_empty());
    Json(json!({"running": running, "teams": teams, "role": role, "zone": zone, "call": call})).into_response()
}

/// The "No sound?" walk, for a volunteer who cannot open the operator panel.
async fn nosound_walk(State(ctx): State<Ctx>) -> Response {
    let state = match ctx.host.using::<CaptureCap>(CAPTURE) {
        Some(cap) => cap.0.state().await,
        None => None,
    };
    match state {
        Some(s) => Json(s["nosound"].clone()).into_response(),
        None => detail(503, "The sound check is not available right now."),
    }
}

/// "This is my phone": add the network client the request came from, and check in now.
async fn devices_this(State(ctx): State<Ctx>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let (pool, who) = match (pool(&ctx), me(&ctx, &parts).await) {
        (Ok(p), Ok(w)) => (p, w),
        (Err(r), _) | (_, Err(r)) => return r,
    };
    let here = ctx.host.using::<relay_core::caps::PresenceCap>(relay_core::caps::PRESENCE).and_then(|p| p.0.by_ip(&peer_ip(&parts)));
    let Some(here) = here else { return detail(409, "Relay cannot see this phone on the church Wi-Fi. Join the Wi-Fi and try again.") };
    let label = match payload["label"].as_str().filter(|l| !l.is_empty()) {
        Some(l) => json!(l),
        None => here["name"].clone(),
    };
    if let Err(e) = devices::add(&pool, who.id, &json!("mac"), &here["mac"], &label, "self", &user_agent(&parts)).await {
        return fail(e);
    }
    let key = plan_key(&ctx);
    match store::arrival(&pool, who.id, &key).await {
        Ok(None) => {
            if let Err(e) = store::arrive(&pool, who.id, &key, "wifi", now()).await {
                return fail(e);
            }
        }
        Ok(Some(_)) => {}
        Err(e) => return fail(e),
    }
    ctx.host.note(&parts, "crew.device_add", "Added a phone for Wi-Fi check-in", "", Some(json!({"kind": "mac", "how": "this"}))).await;
    my_devices(&ctx, &pool, &who, &parts).await.map_or_else(|r| r, |v| Json(v).into_response())
}
