//! What the Network and Racks pages do beyond the map: the printed lists (#825), racks drawn to scale (#706), network
//! alerts (#822), known-good snapshots (#823) and the pre-service check (#824). Core only: a module adds to the check by
//! providing `preflight.<id>`, and says which devices it already alerts for with `netwatch.covers.<id>`.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;
use std::time::Instant;

use axum::extract::{Path, Request, State};
use axum::http::{header, HeaderMap, HeaderValue};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use relay_core::caps::{AlertButtonsCap, NetCovers, PreService, Preflight, Readiness, ALERT_BUTTONS, NETWATCH_COVERS_PREFIX, PREFLIGHT_PREFIX, PRE_SERVICE, READINESS_PREFIX};
use relay_core::text::same_name;
use relay_show::gear::{self, squeeze};
use relay_show::netdocs::{self, Sheets, Where};
use relay_show::netwatch::{self, Open};
use relay_show::screens::Error;
use relay_show::{netmap, netsnap, racks, routecheck};
use serde_json::{json, Map, Value};
use sqlx::{Row, SqlitePool};

use crate::accounts::{detail, Caller};
use crate::network_routes::{failed, guard, manage, said, Ctx};
use crate::schedules_routes::body_of;
use crate::serve::Conn;

type St = State<Arc<Ctx>>;
type Peer = Option<axum::Extension<Conn>>;

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

fn down(e: sqlx::Error, what: &str) -> Response {
    failed(Error::from(e), 400, what)
}

fn config(ctx: &Ctx, key: &str) -> Value {
    let _ = ctx.n.modules.config().reload();
    ctx.n.modules.config().get(key).unwrap_or(Value::Null)
}

fn set_config(ctx: &Ctx, key: &str, value: Value) -> Result<(), Response> {
    ctx.n.modules.config().update(|m| {
        m.insert(key.to_owned(), value);
    })
    .map_err(|_| detail(500, "The settings could not be saved."))
}

async fn viewing(ctx: &Ctx, conn: Peer, headers: &HeaderMap) -> Result<Caller, Response> {
    guard(ctx, conn, headers, "network.view").await
}

/// The body of a change, from someone who may make one.
async fn changing(ctx: &Ctx, conn: Peer, req: Request) -> Result<(Caller, Value), Response> {
    let who = manage(ctx, conn, req.headers()).await?;
    Ok((who, body_of(req).await?))
}

// ------------------------------------------------------------------------------------------------- printed lists (#825)

struct Loaded {
    gear: Vec<(gear::Gear, Vec<String>)>,
    ports: BTreeMap<i64, Vec<gear::Port>>,
    cables: Vec<gear::Cable>,
    racks: Vec<racks::Rack>,
    slots: HashMap<i64, racks::Slot>,
    places: HashMap<i64, String>,
}

async fn load(ctx: &Ctx) -> Result<Loaded, Error> {
    Ok(Loaded {
        gear: ctx.n.gear.listing().await?,
        ports: ctx.n.gear.all_ports().await?,
        cables: ctx.n.gear.cables().await?,
        racks: ctx.n.gear.rack_list().await?,
        slots: ctx.n.gear.slots().await?.into_iter().map(|s| (s.gear, s)).collect(),
        places: ctx.n.places.places().await?.iter().filter_map(|p| Some((p["id"].as_i64()?, p["name"].as_str()?.to_owned()))).collect(),
    })
}

impl Loaded {
    fn sheets(&self) -> (Vec<Value>, Vec<Value>) {
        let gear: Vec<gear::Gear> = self.gear.iter().map(|(g, _)| g.clone()).collect();
        let at: HashMap<i64, Where> = gear
            .iter()
            .map(|g| {
                let rack = g.rack_id.and_then(|r| self.racks.iter().find(|x| x.id == r)).map_or_default(|r| r.name.clone());
                let place = g.place_id.and_then(|p| self.places.get(&p)).cloned().unwrap_or_default();
                (g.id, Where { rack, place, unit: self.slots.get(&g.id).and_then(|s| s.unit) })
            })
            .collect();
        let sheets = Sheets { gear: &gear, ports: &self.ports, cables: &self.cables, at: &at };
        (sheets.cable_list(), sheets.patch())
    }
}

async fn documents(State(ctx): St, conn: Peer, req: Request) -> Response {
    if let Err(r) = viewing(&ctx, conn, req.headers()).await {
        return r;
    }
    match load(&ctx).await {
        Ok(all) => {
            let (cables, patch) = all.sheets();
            Json(json!({"cables": cables, "patch": patch})).into_response()
        }
        Err(e) => failed(e, 400, "the cable list cannot be read"),
    }
}

async fn document_csv(State(ctx): St, Path(file): Path<String>, conn: Peer, req: Request) -> Response {
    if let Err(r) = viewing(&ctx, conn, req.headers()).await {
        return r;
    }
    let all = match load(&ctx).await {
        Ok(all) => all,
        Err(e) => return failed(e, 400, "the cable list cannot be read"),
    };
    let (cables, patch) = all.sheets();
    let (name, body) = match file.as_str() {
        "cables.csv" => ("relay-cables.csv", netdocs::cables_csv(&cables)),
        "labels.csv" => ("relay-cable-labels.csv", netdocs::labels_csv(&cables)),
        "patch.csv" => ("relay-patch-sheet.csv", netdocs::patch_csv(&patch)),
        _ => return detail(404, "Not Found"),
    };
    let mut out = body.into_response();
    let h = out.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/csv; charset=utf-8"));
    if let Ok(v) = HeaderValue::from_str(&format!("attachment; filename=\"{name}\"")) {
        h.insert(header::CONTENT_DISPOSITION, v);
    }
    out
}

// ------------------------------------------------------------------------------------------------------- racks (#706)

async fn racks_view(ctx: &Ctx) -> Result<Value, Error> {
    let all = load(ctx).await?;
    let gear: Vec<Value> = all
        .gear
        .iter()
        .map(|(g, keys)| {
            let slot = all.slots.get(&g.id).copied().unwrap_or_default();
            let ports: Vec<Value> = all.ports.get(&g.id).into_iter().flatten().map(|p| json!({"id": p.id, "ref": gear::port_ref(p.id), "key": p.key, "shown": p.shown(), "kind": p.kind, "note": p.note, "up": p.link_up, "speed": p.speed_mbps, "missing": p.missing})).collect();
            json!({"id": g.id, "name": g.name, "kind": g.kind, "model": g.model, "rack": g.rack_id, "unit": slot.unit, "units": slot.units.max(1),
                   "manual": !keys.is_empty() && keys.iter().all(|k| k.starts_with(racks::MANUAL)), "ports": ports})
        })
        .collect();
    let cables: Vec<Value> = all.cables.iter().map(|c| json!({"id": c.id, "label": netdocs::cable_id(c.id), "a": c.a.id, "b": c.b.id, "reported": c.reported(), "by": c.by, "note": c.note})).collect();
    let shelves: Vec<Value> = all.racks.iter().map(|r| json!({"id": r.id, "name": r.name, "place": r.place, "height": r.height})).collect();
    let library: Vec<Value> = racks::LIBRARY.iter().map(|(kind, units, ports, _)| json!({"kind": kind, "units": units, "ports": ports})).collect();
    let mut places: Vec<&String> = all.places.values().collect();
    places.sort();
    Ok(json!({"racks": shelves, "gear": gear, "cables": cables, "library": library, "heights": racks::HEIGHTS, "places": places, "max_units": racks::MAX_UNITS}))
}

async fn racks_after(ctx: &Ctx) -> Response {
    match racks_view(ctx).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => failed(e, 400, "racks cannot be read"),
    }
}

async fn racks_get(State(ctx): St, conn: Peer, req: Request) -> Response {
    if let Err(r) = viewing(&ctx, conn, req.headers()).await {
        return r;
    }
    racks_after(&ctx).await
}

/// The place with this name, made when there is none.
async fn place_of(ctx: &Ctx, name: &str) -> Result<i64, Error> {
    let found = match ctx.n.places.place_by_name(name).await? {
        Some(p) => p,
        None => ctx.n.places.place_add(name).await?,
    };
    found["id"].as_i64().ok_or(Error::Refused("no_place"))
}

async fn rack_save(State(ctx): St, conn: Peer, req: Request) -> Response {
    let (who, body) = match changing(&ctx, conn, req).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let (name, place) = (body["name"].as_str().unwrap_or(""), squeeze(body["place"].as_str().unwrap_or(""), netmap::PLACE_MAX));
    if place.is_empty() {
        return said(400, "Choose where the rack is.");
    }
    let saved: Result<i64, Error> = async { ctx.n.gear.rack_save(body["id"].as_i64(), place_of(&ctx, &place).await?, name, body["height"].as_i64().unwrap_or(42)).await }.await;
    match saved {
        Ok(id) => {
            ctx.n.acc.record(&who, "network.rack", "Saved a rack", &format!("rack:relay:{id}"), Some(json!({"name": name, "place": place}))).await;
            racks_after(&ctx).await
        }
        Err(e) => failed(e, 400, "racks cannot be saved"),
    }
}

async fn rack_delete(State(ctx): St, Path(id): Path<i64>, conn: Peer, req: Request) -> Response {
    let who = match manage(&ctx, conn, req.headers()).await {
        Ok(w) => w,
        Err(r) => return r,
    };
    if let Err(e) = ctx.n.gear.rack_delete(id).await {
        return failed(e, 400, "racks cannot be changed");
    }
    ctx.n.acc.record(&who, "network.rack_delete", "Deleted a rack", &format!("rack:relay:{id}"), None).await;
    racks_after(&ctx).await
}

/// Gear of a library kind, made with its ports.
async fn add_by_hand(ctx: &Ctx, kind: &str) -> Result<(i64, i64), Error> {
    let &(kind, units, ports, port_kind) = racks::LIBRARY.iter().find(|l| l.0 == kind).ok_or(Error::Refused("no_gear"))?;
    let same = ctx.n.gear.listing().await?.iter().filter(|(g, _)| g.kind == kind).count();
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let made = ctx.n.gear.adopt(&[format!("{}{stamp}", racks::MANUAL)], &format!("{kind} {}", same + 1), kind, "", false).await?;
    for n in 1..=ports {
        ctx.n.gear.port_adopt(made.id, &n.to_string(), port_kind, "both", "", false).await?;
    }
    Ok((made.id, units))
}

async fn rack_gear(State(ctx): St, Path(rack): Path<i64>, conn: Peer, req: Request) -> Response {
    let (who, body) = match changing(&ctx, conn, req).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let unit = body["unit"].as_i64();
    let done: Result<i64, Error> = async {
        let (gear, size) = match (body["gear"].as_i64(), body["kind"].as_str()) {
            (Some(gear), _) => (gear, ctx.n.gear.slots().await?.iter().find(|s| s.gear == gear).map_or(1, |s| s.units.max(1))),
            (None, Some(kind)) => add_by_hand(&ctx, kind).await?,
            (None, None) => return Err(Error::Refused("no_gear")),
        };
        let size = body["units"].as_i64().unwrap_or(size);
        if let Err(e) = ctx.n.gear.rack_put(gear, rack, unit, size).await {
            // Gear made for a place that turned out taken is not left behind.
            if body["gear"].is_null() {
                ctx.n.gear.gear_delete_manual(gear).await?;
            }
            return Err(e);
        }
        Ok(gear)
    }
    .await;
    match done {
        Ok(gear) => {
            ctx.n.acc.record(&who, "network.rack_gear", "Changed what is in a rack", &gear::gear_ref(gear), Some(json!({"rack": rack, "unit": unit}))).await;
            racks_after(&ctx).await
        }
        Err(e) => {
            let status = if e == Error::Refused("no_room") { 409 } else { 400 };
            failed(e, status, "racks cannot be changed")
        }
    }
}

async fn gear_delete(State(ctx): St, Path(id): Path<i64>, conn: Peer, req: Request) -> Response {
    let who = match manage(&ctx, conn, req.headers()).await {
        Ok(w) => w,
        Err(r) => return r,
    };
    if let Err(e) = ctx.n.gear.gear_delete_manual(id).await {
        return failed(e, 409, "gear cannot be deleted");
    }
    ctx.n.acc.record(&who, "network.gear_delete", "Deleted gear added by hand", &gear::gear_ref(id), None).await;
    racks_after(&ctx).await
}

// ------------------------------------------------------------------------------------------------------ alerts (#822)

async fn open_problems(pool: &SqlitePool) -> Result<BTreeMap<String, Open>, sqlx::Error> {
    let rows = sqlx::query("select key, title, detail, since, alerted from network_problems").fetch_all(pool).await?;
    Ok(rows.iter().map(|r| (r.get("key"), Open { title: r.get("title"), detail: r.get("detail"), since: r.get("since"), alerted: r.get::<i64, _>("alerted") != 0 })).collect())
}

async fn keep_problems(pool: &SqlitePool, was: &BTreeMap<String, Open>, is: &BTreeMap<String, Open>) -> Result<(), sqlx::Error> {
    for key in was.keys().filter(|k| !is.contains_key(*k)) {
        sqlx::query("delete from network_problems where key = ?").bind(key).execute(pool).await?;
    }
    for (key, o) in is.iter().filter(|(k, o)| was.get(*k) != Some(o)) {
        sqlx::query("insert or replace into network_problems (key, title, detail, since, alerted) values (?, ?, ?, ?, ?)")
            .bind(key)
            .bind(&o.title)
            .bind(&o.detail)
            .bind(o.since)
            .bind(o.alerted)
            .execute(pool)
            .await?;
    }
    Ok(())
}

/// The map ids a module that is on already alerts for.
fn covered(ctx: &Ctx, devices: &[Value]) -> BTreeSet<String> {
    let flags: BTreeSet<&str> = ctx.n.host.using_all::<NetCovers>(NETWATCH_COVERS_PREFIX).iter().flat_map(|(_, c)| c.0.iter().copied()).collect();
    devices.iter().filter(|d| flags.iter().any(|f| d[*f] == json!(true))).filter_map(|d| d["id"].as_str().map(str::to_owned)).collect()
}

/// Raise or stop the alert. True only when it was raised now: a problem found while the button is missing or already
/// flashing is not marked alerted, so it is raised at a later look.
fn press_alert(ctx: &Ctx, button: &str, on: bool) -> bool {
    let Some(buttons) = ctx.n.host.using::<AlertButtonsCap>(ALERT_BUTTONS) else { return false };
    if !on {
        // Only the alert raised here is stopped: one a person pressed on the same button stays.
        if let Some((id, raised)) = ctx.raised() {
            let mine = raised.is_none_or(|alert| buttons.0.latest(&id).is_none_or(|(latest, _)| latest == alert));
            if mine && buttons.0.is_on(&id) {
                buttons.0.cancel(&id);
            }
            ctx.set_raised(None);
        }
        return false;
    }
    let Some((id, _)) = buttons.0.buttons().into_iter().find(|(_, name)| same_name(name, button)) else {
        tracing::debug!("network: there is no alert button named {button}, so only the Network page shows this");
        return false;
    };
    let pressed = !buttons.0.is_on(&id) && buttons.0.press(&id, "Network");
    if pressed {
        let alert = buttons.0.latest(&id).map(|(alert, _)| alert);
        ctx.set_raised(Some((id, alert)));
    }
    pressed
}

/// An alert does not outlast a restart, so a problem still there is raised again.
pub async fn forget_alerted(ctx: &Ctx) {
    if let Err(e) = sqlx::query("update network_problems set alerted = 0").execute(ctx.n.gear.pool()).await {
        tracing::warn!("network: the problems could not be read for alerts: {e}");
    }
}

/// One look for problems to alert, with the Network page open or not. Nothing is read while no kind is chosen.
pub async fn watch(ctx: &Ctx) {
    let settings = netwatch::Settings::read(&config(ctx, "network_alerts"));
    let pool = ctx.n.gear.pool();
    let Ok(was) = open_problems(pool).await else { return };
    let map = if settings.need_map() {
        match ctx.snapshot(false).await {
            Ok(map) => map,
            Err(e) => {
                tracing::warn!("network: the map could not be read for alerts: {e:?}");
                return;
            }
        }
    } else {
        Value::Null
    };
    let list = |k: &str| map[k].as_array().cloned().unwrap_or_default();
    let mut issues = list("issues");
    let skip = covered(ctx, &list("devices"));
    if !settings.devices.is_empty() && !map.is_null() {
        let Ok(gear) = ctx.n.gear.by_keys().await else { return };
        let known = gear.into_iter().map(|(key, g)| (key, g.name)).collect();
        issues.extend(netwatch::missing(&settings, &list("devices"), &list("sources"), &known));
    }
    if settings.kinds.contains("module") {
        issues.extend(ctx.n.modules.failing().into_iter().map(|(id, name, why)| json!({"level": "err", "kind": "module", "module": id, "title": format!("{name} has a problem"), "detail": why})));
    }
    if settings.kinds.contains("spare") {
        let spare = ctx.n.host.using::<crate::spare::Spare>(crate::spare::SPARE);
        issues.extend(spare.iter().filter_map(|s| s.trouble()));
    }
    let mut step = netwatch::step(&was, &netwatch::wanted(&issues, &settings, &skip), &settings, now());
    if !step.raised.is_empty() {
        if !press_alert(ctx, &settings.button, true) {
            for key in &step.raised {
                if let Some(open) = step.open.get_mut(key) {
                    open.alerted = false;
                }
            }
        }
    } else if step.cleared {
        press_alert(ctx, &settings.button, false);
    }
    if let Err(e) = keep_problems(pool, &was, &step.open).await {
        tracing::warn!("network: problems were not recorded: {e}");
    }
}

async fn alerts_view(ctx: &Ctx) -> Response {
    let settings = netwatch::Settings::read(&config(ctx, "network_alerts"));
    let open = match open_problems(ctx.n.gear.pool()).await {
        Ok(o) => o,
        Err(e) => return down(e, "network alerts cannot be read"),
    };
    let open: Vec<Value> = open.values().map(|o| json!({"title": o.title, "detail": o.detail, "since": o.since, "alerted": o.alerted})).collect();
    let buttons: Vec<String> = ctx.n.host.using::<AlertButtonsCap>(ALERT_BUTTONS).map_or_default(|b| b.0.buttons().into_iter().map(|(_, name)| name).collect());
    Json(json!({"settings": settings.json(), "kinds": netwatch::KINDS, "buttons": buttons, "open": open})).into_response()
}

async fn alerts_get(State(ctx): St, conn: Peer, req: Request) -> Response {
    if let Err(r) = viewing(&ctx, conn, req.headers()).await {
        return r;
    }
    alerts_view(&ctx).await
}

async fn alerts_save(State(ctx): St, conn: Peer, req: Request) -> Response {
    let (who, body) = match changing(&ctx, conn, req).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let clean = netwatch::Settings::read(&body).json();
    if let Err(r) = set_config(&ctx, "network_alerts", clean.clone()) {
        return r;
    }
    ctx.n.acc.record(&who, "network.alerts", "Changed which network problems alert", "", Some(clean)).await;
    alerts_view(&ctx).await
}

// --------------------------------------------------------------------------------------------------- snapshots (#823)

/// What Relay and its modules are set to, as a browser may see it (secrets left out), and the routes asked for.
async fn settings_now(ctx: &Ctx) -> Value {
    let _ = ctx.n.modules.config().reload();
    let mut modules = Map::new();
    for m in ctx.n.modules.modules() {
        let manifest = m.manifest();
        // A module's settings are saved under its own key at the top of the config, not under "modules" (which holds the on/off
        // switches). Secrets are left out here whatever the module's `public` does, so a snapshot never holds one.
        let mut raw = ctx.n.host.settings(manifest.settings_key).unwrap_or(Value::Null);
        if let Some(map) = raw.as_object_mut() {
            for secret in m.secret_settings() {
                map.remove(*secret);
            }
        }
        modules.insert(manifest.id.to_owned(), json!({"on": ctx.n.modules.enabled(manifest.id), "settings": m.public(&m.clean(&raw))}));
    }
    let mut routes = Map::new();
    if let Some(routing) = &ctx.n.routing {
        for view in routing.listing("", None).await.unwrap_or_default() {
            let names: Vec<&str> = view["wanted"].as_array().into_iter().flatten().filter_map(|s| s["name"].as_str()).collect();
            if !names.is_empty() {
                routes.insert(view["name"].as_str().unwrap_or("").replace('.', " "), json!(names.join(", ")));
            }
        }
    }
    json!({"modules": modules, "network": config(ctx, "network"), "routes": routes})
}

async fn snapshots_list(ctx: &Ctx) -> Response {
    let rows = match sqlx::query("select id, name, created_at from network_snapshots order by id desc").fetch_all(ctx.n.gear.pool()).await {
        Ok(r) => r,
        Err(e) => return down(e, "snapshots cannot be read"),
    };
    let list: Vec<Value> = rows.iter().map(|r| json!({"id": r.get::<i64, _>("id"), "name": r.get::<String, _>("name"), "at": r.get::<String, _>("created_at")})).collect();
    let ignore = config(ctx, "network_snapshot_ignore");
    Json(json!({"snapshots": list, "ignore": ignore["devices"].as_array().cloned().unwrap_or_default(), "ignore_clients": ignore["clients"] != json!(false)})).into_response()
}

async fn snapshots_get(State(ctx): St, conn: Peer, req: Request) -> Response {
    if let Err(r) = viewing(&ctx, conn, req.headers()).await {
        return r;
    }
    snapshots_list(&ctx).await
}

async fn snapshot_save(State(ctx): St, conn: Peer, req: Request) -> Response {
    let (who, body) = match changing(&ctx, conn, req).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let name = squeeze(body["name"].as_str().unwrap_or(""), gear::NAME_MAX);
    if name.is_empty() {
        return said(400, "Give it a name.");
    }
    let map = match ctx.snapshot(true).await {
        Ok(m) => m,
        Err(e) => return failed(e, 400, "the network map cannot be read"),
    };
    if let Err(r) = keep_snapshot(&ctx, &name, &map).await {
        return r;
    }
    ctx.n.acc.record(&who, "network.snapshot", "Saved a network snapshot", "", Some(json!({ "name": name }))).await;
    snapshots_list(&ctx).await
}

/// Save the network and settings as they are now, keeping the newest [`netsnap::KEEP`].
async fn keep_snapshot(ctx: &Ctx, name: &str, map: &Value) -> Result<(), Response> {
    let mut taken = netsnap::take(map, &settings_now(ctx).await);
    // The routes by channel, which names alone cannot put back. A snapshot without this cannot be rolled back to.
    if let Some(routes) = routes_now(ctx).await {
        taken["restore"] = json!({ "routes": routes });
    }
    let pool = ctx.n.gear.pool();
    let saved = async {
        sqlx::query("insert into network_snapshots (name, body, created_at) values (?, ?, ?)").bind(name).bind(taken.to_string()).bind(relay_auth::now()).execute(pool).await?;
        sqlx::query("delete from network_snapshots where id not in (select id from network_snapshots order by id desc limit ?)").bind(netsnap::KEEP).execute(pool).await
    }
    .await;
    saved.map(|_| ()).map_err(|e| down(e, "snapshots cannot be saved"))
}

/// Every destination with a route asked for: `{destination: {"name", "sources": [[source, gain_db]]}}`. `None` when the
/// routes cannot be read.
async fn routes_now(ctx: &Ctx) -> Option<Map<String, Value>> {
    let Some(routing) = &ctx.n.routing else { return Some(Map::new()) };
    let mut out = Map::new();
    for view in &routing.listing("", None).await.ok()? {
        let mut sources: Vec<Value> = view["wanted"].as_array().into_iter().flatten().map(|s| json!([s["ref"], s["gain_db"]])).collect();
        sources.sort_by_key(ToString::to_string);
        if let (Some(dest), false) = (view["destination"].as_str(), sources.is_empty()) {
            out.insert(dest.to_owned(), json!({"name": view["name"], "sources": sources}));
        }
    }
    Some(out)
}

/// Put back the routes a snapshot holds, leaving alone each destination that is already as it was.
async fn restore_routes(ctx: &Ctx, saved: &Value, done: &mut Vec<String>, problems: &mut Vec<String>) {
    let (Some(routing), Some(saved)) = (&ctx.n.routing, saved.as_object()) else { return };
    let Some(now) = routes_now(ctx).await else {
        problems.push("The routes cannot be read, so none were changed.".to_owned());
        return;
    };
    let dests: BTreeSet<&String> = saved.keys().chain(now.keys()).collect();
    for dest in dests {
        let (was, is) = (saved.get(dest), now.get(dest));
        if was.map(|w| &w["sources"]) == is.map(|i| &i["sources"]) {
            continue;
        }
        let name = was.or(is).and_then(|v| v["name"].as_str()).unwrap_or(dest);
        let wanted: Vec<(Value, Value)> = was.and_then(|w| w["sources"].as_array()).into_iter().flatten().map(|s| (s[0].clone(), s[1].clone())).collect();
        match routing.replace(&json!(dest), &wanted, true).await {
            Ok(got) => {
                done.push(format!("Put back the route to {name}."));
                problems.extend(got["problems"].as_array().into_iter().flatten().filter_map(Value::as_str).map(|p| format!("{name}: {p}")));
            }
            Err(_) => problems.push(format!("The route to {name} could not be put back.")),
        }
    }
}

/// Put back each module's settings and on/off switch. Secrets, and anything a module does not show, stay as they are.
async fn restore_modules(ctx: &Ctx, saved: &Value, done: &mut Vec<String>, problems: &mut Vec<String>) {
    for module in ctx.n.modules.modules() {
        let manifest = module.manifest();
        let was = &saved[manifest.id];
        let (Some(on), shown) = (was["on"].as_bool(), &was["settings"]) else { continue };
        let changed = ctx.n.host.update_settings(manifest.settings_key, |stored| {
            let now = module.public(&module.clean(stored));
            if *shown == now || !shown.is_object() {
                return Err(());
            }
            let next = module.clean(&netsnap::merge(stored, &now, shown));
            if module.public(&next) == now {
                return Err(());
            }
            *stored = next;
            Ok(())
        });
        let changed = match changed {
            Ok(c) => c.is_ok(),
            Err(e) => {
                tracing::error!(module = manifest.id, "settings were not rolled back: {e}");
                problems.push(format!("The {} settings could not be saved.", manifest.name));
                continue;
            }
        };
        let was_on = ctx.n.modules.enabled(manifest.id);
        if !changed && on == was_on {
            continue;
        }
        // Switched off and on again, so a running module takes its old settings.
        let switched = async {
            if was_on && (changed || !on) {
                ctx.n.modules.set_enabled(manifest.id, false).await?;
            }
            if on && (changed || !was_on) {
                ctx.n.modules.set_enabled(manifest.id, true).await?;
            }
            Ok::<(), relay_core::AppError>(())
        }
        .await;
        if changed {
            done.push(format!("Put back the {} settings.", manifest.name));
        }
        if on != was_on {
            done.push(format!("Switched {} {}.", manifest.name, if on { "on" } else { "off" }));
        }
        if let Err(e) = switched {
            tracing::error!(module = manifest.id, "module did not restart after a rollback: {e}");
            problems.push(format!("{} did not start. Its health on the Modules page says why.", manifest.name));
        }
    }
}

/// One rollback at a time.
static ROLLING_BACK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn snapshot_rollback(State(ctx): St, Path(id): Path<i64>, conn: Peer, req: Request) -> Response {
    let who = match manage(&ctx, conn, req.headers()).await {
        Ok(w) => w,
        Err(r) => return r,
    };
    // It changes modules' settings and switches too, so it takes the right to do that.
    if let Err(r) = guard(&ctx, conn, req.headers(), "modules.manage").await {
        return r;
    }
    let _one = ROLLING_BACK.lock().await;
    let row = match sqlx::query("select name, body from network_snapshots where id = ?").bind(id).fetch_optional(ctx.n.gear.pool()).await {
        Ok(Some(r)) => r,
        Ok(None) => return detail(404, "That snapshot does not exist."),
        Err(e) => return down(e, "snapshots cannot be read"),
    };
    let name: String = row.get("name");
    let saved: Value = serde_json::from_str(&row.get::<String, _>("body")).unwrap_or(Value::Null);
    if !saved["restore"].is_object() {
        return said(409, "This snapshot was saved before Relay could roll back. Save a new one.");
    }
    let map = match ctx.snapshot(false).await {
        Ok(m) => m,
        Err(e) => return failed(e, 400, "the network map cannot be read"),
    };
    // What is there now, so a rollback can itself be undone.
    if let Err(r) = keep_snapshot(&ctx, &squeeze(&format!("Before rolling back to {name}"), gear::NAME_MAX), &map).await {
        return r;
    }
    // A task of its own: a browser that goes away must not leave it half done.
    let owner = Arc::clone(&ctx);
    let job = tokio::spawn(async move {
        let (mut done, mut problems) = (Vec::new(), Vec::new());
        restore_modules(&owner, &saved["settings"]["modules"], &mut done, &mut problems).await;
        restore_routes(&owner, &saved["restore"]["routes"], &mut done, &mut problems).await;
        (done, problems)
    });
    let Ok((done, problems)) = job.await else { return detail(500, "The rollback stopped part way. Compare with the snapshot to see what is left.") };
    ctx.n.acc.record(&who, "network.rollback", "Rolled back to a network snapshot", &id.to_string(), Some(json!({"name": name, "changed": done.len(), "problems": problems.len()}))).await;
    Json(json!({"done": done, "problems": problems})).into_response()
}

async fn snapshot_delete(State(ctx): St, Path(id): Path<i64>, conn: Peer, req: Request) -> Response {
    let who = match manage(&ctx, conn, req.headers()).await {
        Ok(w) => w,
        Err(r) => return r,
    };
    if let Err(e) = sqlx::query("delete from network_snapshots where id = ?").bind(id).execute(ctx.n.gear.pool()).await {
        return down(e, "snapshots cannot be changed");
    }
    ctx.n.acc.record(&who, "network.snapshot_delete", "Deleted a network snapshot", &id.to_string(), None).await;
    snapshots_list(&ctx).await
}

async fn snapshot_compare(State(ctx): St, Path(id): Path<i64>, conn: Peer, req: Request) -> Response {
    if let Err(r) = viewing(&ctx, conn, req.headers()).await {
        return r;
    }
    let row = match sqlx::query("select name, body from network_snapshots where id = ?").bind(id).fetch_optional(ctx.n.gear.pool()).await {
        Ok(Some(r)) => r,
        Ok(None) => return detail(404, "That snapshot does not exist."),
        Err(e) => return down(e, "snapshots cannot be read"),
    };
    let saved: Value = serde_json::from_str(&row.get::<String, _>("body")).unwrap_or(Value::Null);
    let map = match ctx.snapshot(false).await {
        Ok(m) => m,
        Err(e) => return failed(e, 400, "the network map cannot be read"),
    };
    let ignore = config(&ctx, "network_snapshot_ignore");
    let skip: BTreeSet<String> = ignore["devices"].as_array().into_iter().flatten().filter_map(|d| d.as_str().map(str::to_owned)).collect();
    let mut out = netsnap::compare(&saved, &map, &settings_now(&ctx).await, &skip, ignore["clients"] != json!(false));
    out["name"] = json!(row.get::<String, _>("name"));
    Json(out).into_response()
}

async fn snapshot_ignore(State(ctx): St, conn: Peer, req: Request) -> Response {
    let (who, body) = match changing(&ctx, conn, req).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let devices: Vec<&str> = body["devices"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|d| netmap::valid_id(d)).take(500).collect();
    let clean = json!({"devices": devices, "clients": body["clients"] != json!(false)});
    if let Err(r) = set_config(&ctx, "network_snapshot_ignore", clean.clone()) {
        return r;
    }
    ctx.n.acc.record(&who, "network.snapshot_ignore", "Changed what snapshots ignore", "", Some(clean)).await;
    snapshots_list(&ctx).await
}

// --------------------------------------------------------------------------------------------- pre-service check (#824)

/// A kind of route and the presets there are for it: core's salvos by scope, and each module's own.
async fn checks_view(ctx: &Ctx) -> Response {
    match checks(ctx).await {
        Ok(v) => Json(v).into_response(),
        Err(r) => r,
    }
}

/// What is ready and what is not, beyond routes: every provider of [`READINESS_PREFIX`].
fn readiness(ctx: &Ctx) -> Vec<Value> {
    ctx.n.host.using_all::<Readiness>(READINESS_PREFIX).iter().map(|(_, r)| json!({"label": r.label, "rows": (r.check)()})).filter(|r| r["rows"].as_array().is_some_and(|a| !a.is_empty())).collect()
}

/// Offer the check to modules that show it to the crew ([`PRE_SERVICE`]). It says the same to everyone, so people who ask while one
/// check runs share the next (#1213): nobody gets an answer older than their question.
pub fn offer(ctx: &Arc<Ctx>) {
    // Weak: the host would otherwise keep the context that keeps the host.
    let weak = Arc::downgrade(ctx);
    let last: Arc<tokio::sync::Mutex<Option<(Instant, Value)>>> = Arc::default();
    ctx.n.host.provide("core", PRE_SERVICE, Arc::new(PreService(Box::new(move || {
        let (weak, last) = (std::sync::Weak::clone(&weak), Arc::clone(&last));
        Box::pin(async move {
            let asked = Instant::now();
            let mut last = last.lock().await;
            if let Some((_, said)) = last.as_ref().filter(|(began, _)| *began >= asked) {
                return said.clone();
            }
            let Some(ctx) = weak.upgrade() else { return Value::Null };
            let began = Instant::now();
            let said = crew_checks(&ctx).await;
            *last = Some((began, said.clone()));
            said
        })
    }))));
}

/// Only what the crew can act on: no preset lists, gear addresses or health detail.
async fn crew_checks(ctx: &Ctx) -> Value {
    let Ok(all) = checks(ctx).await else { return Value::Null };
    let list = |k: &str| all[k].as_array().cloned().unwrap_or_default();
    let routes: Vec<Value> = list("routes").iter().filter(|r| r["state"] != "unset" && r["state"] != "off").map(|r| json!({"label": r["label"], "state": r["state"]})).collect();
    let modules: Vec<Value> = list("modules").iter().filter(|m| m["health"] == "error").map(|m| json!({"name": m["name"], "health": m["health"]})).collect();
    json!({"routes": routes, "ready": list("ready"), "modules": modules})
}

async fn checks(ctx: &Ctx) -> Result<Value, Response> {
    let chosen = config(ctx, "network_checks");
    let (salvos, views) = match &ctx.n.routing {
        Some(routing) => match (routing.salvos(None).await, routing.listing("", None).await) {
            (Ok(s), Ok(v)) => (s, v),
            _ => return Err(said(503, "The database is down, so routes cannot be checked right now.")),
        },
        None => (Vec::new(), Vec::new()),
    };
    let off = |kind: &str| {
        let id = kind.split(':').next().unwrap_or("");
        ctx.n.modules.ids().contains(&id) && !ctx.n.modules.enabled(id)
    };
    let mut kinds: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for s in &salvos {
        let scope = s["scope"].as_str().unwrap_or("");
        kinds.entry(scope.to_owned()).or_default().push(json!({"id": s["id"], "name": s["name"]}));
    }
    let providers = ctx.n.host.using_all::<Preflight>(PREFLIGHT_PREFIX);
    let mut labels: HashMap<String, String> = HashMap::new();
    for (name, p) in &providers {
        let key = name.clone();
        labels.insert(key.clone(), p.label.to_owned());
        kinds.insert(key, (p.presets)().await);
    }
    // A kind chosen before and now gone (its module off) still shows.
    for (kind, _) in chosen.as_object().into_iter().flatten() {
        kinds.entry(kind.clone()).or_default();
    }
    let mut out = Vec::new();
    for (kind, presets) in kinds {
        let preset = chosen[&kind].as_i64().filter(|p| presets.iter().any(|x| x["id"] == json!(p)));
        let provider = providers.iter().find(|(name, _)| *name == kind);
        let module = provider.is_none() && off(&kind);
        let gone = module || (provider.is_none() && ctx.n.modules.ids().contains(&kind.as_str()) && presets.is_empty());
        let differs = match (preset, provider) {
            _ if gone => Vec::new(),
            (Some(id), Some((_, p))) => (p.check)(id).await,
            (Some(id), None) => salvos.iter().find(|s| s["id"] == json!(id)).map_or_default(|s| routecheck::compare(s, &views)),
            (None, _) => Vec::new(),
        };
        let state = if gone {
            "off"
        } else if preset.is_none() {
            "unset"
        } else if differs.iter().any(|d| d["state"] == json!("differs")) {
            "differs"
        } else if differs.is_empty() {
            "ok"
        } else {
            "unknown"
        };
        let label = labels.get(&kind).cloned().unwrap_or_else(|| kind.clone());
        out.push(json!({"kind": kind, "label": label, "presets": presets, "preset": preset, "state": state, "rows": differs}));
    }
    let health = ctx.n.modules.health_states();
    let modules: Vec<Value> = ctx
        .n
        .modules
        .modules()
        .iter()
        .filter_map(|m| {
            let id = m.manifest().id;
            Some(json!({"id": id, "name": m.manifest().name, "health": health.get(id)?}))
        })
        .collect();
    Ok(json!({"routes": out, "ready": readiness(ctx), "modules": modules}))
}

async fn checks_get(State(ctx): St, conn: Peer, req: Request) -> Response {
    if let Err(r) = viewing(&ctx, conn, req.headers()).await {
        return r;
    }
    checks_view(&ctx).await
}

async fn checks_save(State(ctx): St, conn: Peer, req: Request) -> Response {
    let (who, body) = match changing(&ctx, conn, req).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let Some(kind) = body["kind"].as_str().filter(|k| !k.is_empty() && k.len() <= 100) else { return said(400, "Choose a kind of route.") };
    let mut chosen = config(&ctx, "network_checks").as_object().cloned().unwrap_or_default();
    match body["preset"].as_i64() {
        Some(p) => {
            chosen.insert(kind.to_owned(), json!(p));
        }
        None => {
            chosen.remove(kind);
        }
    }
    if chosen.len() > 100 {
        return said(400, gear::sentence("too_many"));
    }
    if let Err(r) = set_config(&ctx, "network_checks", Value::Object(chosen)) {
        return r;
    }
    ctx.n.acc.record(&who, "network.checks", "Chose the expected preset for a pre-service check", kind, Some(json!({"preset": body["preset"]}))).await;
    checks_view(&ctx).await
}

pub fn routes(ctx: Arc<Ctx>) -> Router {
    Router::new()
        .route("/api/admin/network/docs", get(documents))
        .route("/api/admin/network/docs/{file}", get(document_csv))
        .route("/api/admin/network/racks", get(racks_get).post(rack_save))
        .route("/api/admin/network/racks/{id}", delete(rack_delete))
        .route("/api/admin/network/racks/{id}/gear", post(rack_gear))
        .route("/api/admin/network/gear/{id}", delete(gear_delete))
        .route("/api/admin/network/alerts", get(alerts_get).post(alerts_save))
        .route("/api/admin/network/snapshots", get(snapshots_get).post(snapshot_save))
        .route("/api/admin/network/snapshots/ignore", post(snapshot_ignore))
        .route("/api/admin/network/snapshots/{id}", delete(snapshot_delete))
        .route("/api/admin/network/snapshots/{id}/compare", get(snapshot_compare))
        .route("/api/admin/network/snapshots/{id}/rollback", post(snapshot_rollback))
        .route("/api/admin/network/checks", get(checks_get).post(checks_save))
        .with_state(ctx)
}
