//! The church and its buildings (#1028, part of #715): `/api/admin/buildings*`, `/api/admin/organization`, and moving a place or a piece
//! of module equipment into a building. The tables and rules are `relay_show::org`; this file checks who may ask, writes the audit
//! log and carries equipment that modules keep in their own settings (a `building` field holding `building:relay:<id>`) along when
//! a building goes. A church with one building never shows buildings: the page data says `several: false` and the shared building
//! picker draws nothing.

use std::sync::Arc;

use axum::extract::{Path, Query, Request, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, put};
use axum::{Json, Router};
use relay_show::org::{self, building_uid};
use relay_show::screens::Error;
use serde_json::{json, Value};

use crate::accounts::Caller;
use crate::captions::{change_settings, guard, Api, Ext};
use crate::schedules_routes::body_of;

pub struct Ctx {
    api: Api,
    show: crate::show::Api,
}

type St = State<Arc<Ctx>>;

/// The church, its buildings (with how many places and pieces of equipment each holds) and whether to show buildings at all.
async fn frame(ctx: &Ctx) -> Result<Value, Error> {
    let cfg = ctx.api.settings.get_value();
    let mut buildings = ctx.show.org.buildings().await?;
    for b in &mut buildings {
        b["equipment"] = json!(org::equipment_in(&cfg, b["ref"].as_str().unwrap_or("")));
    }
    Ok(json!({"organization": ctx.show.org.organization().await?, "several": buildings.len() > 1, "buildings": buildings, "assigned": org::assignments(&cfg), "limits": {"name": org::NAME_MAX}}))
}

async fn done(ctx: &Ctx, who: &Caller, outcome: Result<(), Error>, action: &str, said: &str, target: &str) -> Response {
    if let Err(e) = outcome {
        return crate::screens_routes::failed(e);
    }
    ctx.api.acc.record(who, action, said, target, None).await;
    match frame(ctx).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => crate::screens_routes::failed(e),
    }
}

macro_rules! managed {
    ($ctx:expr, $conn:expr, $headers:expr) => {
        match guard(&$ctx.api, $conn, $headers, "settings.manage").await {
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
    if let Err(r) = guard(&ctx.api, conn, &headers, "settings.view").await {
        return r;
    }
    match frame(&ctx).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => crate::screens_routes::failed(e),
    }
}

async fn rename_church(State(ctx): St, conn: Ext, req: Request) -> Response {
    let who = managed!(ctx, conn, req.headers());
    let payload = body!(req);
    let outcome = ctx.show.org.set_name(payload.get("name").and_then(Value::as_str).unwrap_or("")).await;
    done(&ctx, &who, outcome, "org.rename", "Named the church", "").await
}

async fn create(State(ctx): St, conn: Ext, req: Request) -> Response {
    let who = managed!(ctx, conn, req.headers());
    let payload = body!(req);
    let made = ctx.show.org.building_add(payload.get("name").and_then(Value::as_str).unwrap_or("")).await;
    let target = made.as_ref().map_or_default(|b| b["ref"].as_str().unwrap_or("").to_owned());
    done(&ctx, &who, made.map(|_| ()), "buildings.create", "Added a building", &target).await
}

async fn rename(State(ctx): St, Path(id): Path<i64>, conn: Ext, req: Request) -> Response {
    let who = managed!(ctx, conn, req.headers());
    let payload = body!(req);
    let outcome = ctx.show.org.building_rename(id, payload.get("name").and_then(Value::as_str).unwrap_or("")).await;
    let target = ctx.show.org.building(id).await.ok().flatten().map_or_default(|b| b["ref"].as_str().unwrap_or("").to_owned());
    done(&ctx, &who, outcome, "buildings.rename", "Renamed a building", &target).await
}

#[derive(serde::Deserialize, Default)]
struct Target {
    move_to: Option<i64>,
}

/// Remove a building. What it holds (places, and the equipment modules assigned to it) goes to `?move_to=<building id>`, which is
/// required while it holds anything.
async fn remove(State(ctx): St, Path(id): Path<i64>, Query(to): Query<Target>, conn: Ext, headers: HeaderMap) -> Response {
    let who = managed!(ctx, conn, &headers);
    let (from, into) = match (ctx.show.org.building(id).await, to.move_to) {
        (Ok(Some(from)), Some(t)) => (from, ctx.show.org.building(t).await.ok().flatten()),
        (Ok(Some(from)), None) => (from, None),
        (Ok(None), _) => return crate::screens_routes::failed(Error::Refused("no_building")),
        (Err(e), _) => return crate::screens_routes::failed(e),
    };
    match ctx.show.org.several().await {
        Ok(true) => {}
        Ok(false) => return crate::screens_routes::failed(Error::Refused("last_building")),
        Err(e) => return crate::screens_routes::failed(e),
    }
    let from_ref = from["ref"].as_str().unwrap_or("").to_owned();
    let held = org::equipment_in(&ctx.api.settings.get_value(), &from_ref);
    if to.move_to.is_some() && into.is_none() {
        return crate::screens_routes::failed(Error::Refused("no_building"));
    }
    if held > 0 && into.is_none() {
        return crate::screens_routes::failed(Error::Refused("needs_target"));
    }
    if let Err(e) = ctx.show.org.can_delete(id, to.move_to).await {
        return crate::screens_routes::failed(e);
    }
    // The oldest building uses the church's own caption settings, so removing it hands them to the next one.
    let all = match ctx.show.org.buildings().await {
        Ok(all) => all,
        Err(e) => return crate::screens_routes::failed(e),
    };
    let mut refs = all.iter().filter_map(|b| b["ref"].as_str());
    let next = (refs.next() == Some(from_ref.as_str())).then(|| refs.next().map(str::to_owned)).flatten();
    ctx.api.campus.sync().await;
    let captioning = |building: &str| ctx.api.campus.all().iter().any(|site| site.building == building && site.captions.running());
    if captioning(&from_ref) || next.as_deref().is_some_and(captioning) {
        return crate::screens_routes::failed(Error::Refused("captions_running"));
    }
    // Settings first: a write that fails leaves the building, and everything in it, as it was.
    let mut moved = 0;
    if held > 0 || next.is_some() {
        let to_ref = into.as_ref().and_then(|b| b["ref"].as_str()).unwrap_or("").to_owned();
        let change = move |cfg: &mut Value| {
            if let Some(next) = &next {
                crate::campus::promote(cfg, next);
            }
            Ok(if held > 0 { org::move_equipment(cfg, &from_ref, &to_ref) } else { 0 })
        };
        match change_settings(&ctx.api.settings, change).await {
            Ok((n, _)) => moved = n,
            Err(r) => return r,
        }
    }
    if let Err(e) = ctx.show.org.building_delete(id, to.move_to).await {
        return crate::screens_routes::failed(e);
    }
    let detail = json!({"moved_equipment": moved, "to": into.as_ref().map_or(json!(""), |b| b["ref"].clone())});
    ctx.api.acc.record(&who, "buildings.delete", "Removed a building", from["ref"].as_str().unwrap_or(""), Some(detail)).await;
    match frame(&ctx).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => crate::screens_routes::failed(e),
    }
}

/// Put a place in another building: `{"building_id"}`. Its screens, gear and racks follow, because they take their building from it.
async fn move_place(State(ctx): St, Path(pid): Path<i64>, conn: Ext, req: Request) -> Response {
    let who = managed!(ctx, conn, req.headers());
    let payload = body!(req);
    let Some(building) = payload.get("building_id").and_then(Value::as_i64) else { return crate::screens_routes::failed(Error::Refused("no_building")) };
    let outcome = ctx.show.screens.place_set_building(pid, building).await;
    let target = relay_show::screens::place_ref(pid);
    let said = match ctx.show.org.building(building).await {
        Ok(Some(b)) => format!("Moved a place to {}", b["name"].as_str().unwrap_or("a building")),
        _ => "Moved a place to another building".to_owned(),
    };
    done(&ctx, &who, outcome, "buildings.move_place", &said, &target).await
}

/// Put one piece of a module's equipment in a building: `{"module", "list", "id", "building"}`, `building` a ref or `""` for the whole
/// church. The field is kept in the module's own settings, on the object with that id in that list; this checks the building and writes
/// the audit entry.
async fn assign(State(ctx): St, conn: Ext, req: Request) -> Response {
    let who = managed!(ctx, conn, req.headers());
    let payload = body!(req);
    let text = |k: &str| payload.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
    let (module, list, id, wanted) = (text("module"), text("list"), text("id"), text("building"));
    if module.is_empty() || list.is_empty() || id.is_empty() {
        return crate::accounts::detail(400, "Say which equipment to move.");
    }
    let building = if wanted.is_empty() {
        None
    } else if building_uid(&wanted).is_none() {
        return crate::screens_routes::failed(Error::Refused("no_building"));
    } else {
        match ctx.show.org.by_ref(&wanted).await {
            Ok(Some(b)) => Some(b),
            Ok(None) => return crate::screens_routes::failed(Error::Refused("no_building")),
            Err(e) => return crate::screens_routes::failed(e),
        }
    };
    let (key, to) = (module.clone(), wanted.clone());
    let (in_list, wanted_id) = (list.clone(), id.clone());
    let changed = change_settings(&ctx.api.settings, move |cfg| {
        let found = cfg.get_mut(key.as_str()).is_some_and(|block| org::assign_equipment(block, &in_list, &wanted_id, &to));
        if found {
            Ok(())
        } else {
            Err(crate::accounts::detail(404, "That equipment was not found."))
        }
    })
    .await;
    if let Err(r) = changed {
        return r;
    }
    let said = match &building {
        Some(b) => format!("Moved equipment to {}", b["name"].as_str().unwrap_or("a building")),
        None => "Moved equipment to the whole church".to_owned(),
    };
    ctx.api.acc.record(&who, "buildings.assign", &said, &format!("{module}:{list}:{id}"), Some(json!({"building": wanted}))).await;
    match frame(&ctx).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => crate::screens_routes::failed(e),
    }
}

pub fn routes(api: Api, show: crate::show::Api) -> Router {
    Router::new()
        .route("/api/admin/buildings", get(list).post(create))
        .route("/api/admin/buildings/equipment", put(assign))
        .route("/api/admin/buildings/{id}", put(rename).delete(remove))
        .route("/api/admin/organization", put(rename_church))
        .route("/api/admin/places/{pid}/building", put(move_place))
        .with_state(Arc::new(Ctx { api, show }))
}
