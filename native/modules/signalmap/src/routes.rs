//! The admin routes (`routes.py`). Mounted by the registry, so each answers 404 while the module is off.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, PoisonError};

use axum::extract::{Request, State};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, put};
use axum::{Json, Router};
use relay_core::caps::{DeviceList, GearFeed, InterfacesCap, PatchList, DANTE_ROUTING, GEAR_UNIFI, INTERFACES, PATCH_PREFIX};
use relay_core::gate::gate;
use relay_core::Host;
use serde_json::{json, Value};
use sqlx::SqlitePool;

use crate::patch;
use crate::web::detail;

const AUDIO_MIXERS: &str = "audio_mixers";

#[derive(Clone)]
pub struct Ctx {
    pub host: Host,
    pub pool: Arc<Mutex<Option<SqlitePool>>>,
}

impl Ctx {
    fn pool(&self) -> Option<SqlitePool> {
        self.pool.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn unavailable() -> Response {
        detail(503, "The database is not available yet.")
    }

    /// The saved patch as `(saved_at, saved_by, source, origin)`.
    async fn saved(&self) -> Result<Option<(String, String, String, String)>, Response> {
        let Some(pool) = self.pool() else { return Err(Self::unavailable()) };
        sqlx::query_as::<_, (String, String, String, String)>("select saved_at, saved_by, source, origin from signalmap_patch where id = 1").fetch_optional(&pool).await.map_err(|_| Self::unavailable())
    }

    /// The Dante devices as Dante last read them, or `None` while Dante is off or has not scanned.
    fn live(&self) -> Option<Vec<Value>> {
        let read = self.host.using::<DeviceList>(DANTE_ROUTING)?;
        let devices: Vec<Value> = (read.0)()
            .iter()
            .map(|d| json!({"key": d["key"], "name": d["name"], "ips": if d["ips"].is_null() { json!([]) } else { d["ips"].clone() }, "reachable": d.get("reachable").cloned().unwrap_or(Value::Null), "model": d["model"], "missed": d["missed"], "transmit": d["transmit"], "subscriptions": d.get("subscriptions").cloned().unwrap_or(Value::Null)}))
            .collect();
        (!devices.is_empty()).then_some(devices)
    }

    /// Desks whose show-file patch the sound desk module holds (empty while it is off).
    fn desks(&self) -> Vec<Value> {
        self.host.using::<PatchList>(&format!("{PATCH_PREFIX}{AUDIO_MIXERS}")).map_or_default(|p| (p.0)())
    }

    fn unifi(&self) -> Option<Vec<Value>> {
        let feed = self.host.using::<GearFeed>(GEAR_UNIFI)?;
        Some(match (feed.0)() {
            Some(v) => v["devices"].as_array().cloned().unwrap_or_default(),
            None => Vec::new(),
        })
    }

    /// The addresses of this computer, which mark the receiver that is Relay's input.
    fn local(&self) -> BTreeSet<String> {
        self.host.using::<InterfacesCap>(INTERFACES).map_or_default(|f| (f.0)().into_iter().flat_map(|p| p.addresses).collect())
    }

    /// What the signal path asks for (`trace.signalmap`). Without the database there is no patch list, so no hops.
    pub async fn hops(&self) -> Vec<Value> {
        let rows = self.saved().await.ok().flatten().map_or_default(|s| patch::parse(&s.2).0);
        let devices = self.live();
        let local = self.local();
        let joined = patch::join(&rows, devices.as_deref(), &BTreeMap::new(), &local);
        patch::hops(joined["rows"].as_array().map_or(&[], Vec::as_slice), devices.as_deref().unwrap_or(&[]))
    }

    async fn state(&self) -> Response {
        let saved = match self.saved().await {
            Ok(s) => s,
            Err(r) => return r,
        };
        let (rows, problems) = saved.as_ref().map_or((Vec::new(), Vec::new()), |s| patch::parse(&s.2));
        let devices = self.live();
        let unifi = self.unifi();
        let net = patch::switch_ports(devices.as_deref().unwrap_or(&[]), unifi.as_deref());
        let local = self.local();
        let desks = self.desks();
        // The show file the list was filled from, and whether the sound desk module has read another for that desk since.
        let origin = saved.as_ref().and_then(|s| serde_json::from_str::<Value>(&s.3).ok()).filter(Value::is_object).map(|mut o| {
            let read_at = |v: &Value| v["read_at"].as_f64().unwrap_or(0.0);
            o["newer"] = json!(desks.iter().any(|d| d["desk"] == o["desk"] && read_at(d) > read_at(&o)));
            o
        });
        let mut out = json!({
            "saved": saved.as_ref().map_or(Value::Null, |s| json!({"at": s.0, "by": s.1, "text": s.2, "origin": origin})),
            "problems": problems,
            "dante": self.host.using::<DeviceList>(DANTE_ROUTING).is_some(),
            "unifi": unifi.is_some(),
            "desks": desks.iter().map(|d| json!({
                "id": d["desk"], "name": d["name"], "model": d["model"], "read_at": d["read_at"], "file": d.get("file").cloned().unwrap_or_else(|| json!("")),
                "channels": d["inputs"].as_array().map_or(0, |i| i.iter().filter(|r| r["named"].as_bool().unwrap_or(false)).count()),
            })).collect::<Vec<_>>(),
        });
        if let (Some(o), Value::Object(joined)) = (out.as_object_mut(), patch::join(&rows, devices.as_deref(), &net, &local)) {
            o.extend(joined);
        }
        Json(out).into_response()
    }

    async fn store(&self, parts: &axum::http::request::Parts, raw: &str, count: usize, what: &str, origin: &str) -> Result<(), Response> {
        let Some(pool) = self.pool() else { return Err(Self::unavailable()) };
        let who = self.host.caller(parts).await.map_or_default(|c| c.shown().to_owned());
        let wrote = sqlx::query(
            "insert into signalmap_patch (id, saved_at, saved_by, source, origin) values (1, strftime('%Y-%m-%dT%H:%M:%SZ', 'now'), ?, ?, ?) \
             on conflict(id) do update set saved_at = excluded.saved_at, saved_by = excluded.saved_by, source = excluded.source, origin = excluded.origin",
        )
        .bind(who)
        .bind(raw)
        .bind(origin)
        .execute(&pool)
        .await;
        if wrote.is_err() {
            return Err(Self::unavailable());
        }
        self.host.note(parts, "signalmap.save", &format!("{what} of {count} rows"), "", None).await;
        Ok(())
    }
}

async fn admin_state(State(c): State<Ctx>) -> Response {
    c.state().await
}

/// A JSON body, or `None` when it is not JSON at all (Python read that as no body).
async fn body_of(body: axum::body::Body) -> Option<Value> {
    use http_body_util::BodyExt;
    let bytes = body.collect().await.ok()?.to_bytes();
    serde_json::from_slice(&bytes).ok()
}

/// Replace the patch list: `{"text": "CH,NAME,PORT,SOCKET,UPSTREAM\n1,Kick,..."}`.
async fn save(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let body = body_of(body).await;
    let Some(raw) = body.as_ref().and_then(|b| b.get("text")).and_then(Value::as_str).filter(|t| t.chars().count() <= patch::MAX_TEXT) else {
        return detail(400, "Send the patch list as text.");
    };
    let (rows, problems) = patch::parse(raw);
    if rows.is_empty() {
        let why: Vec<&str> = problems.iter().take(3).map(String::as_str).collect();
        return detail(400, &format!("Relay found no rows with a name. {}", why.join(" ")));
    }
    if let Err(r) = c.store(&parts, raw, rows.len(), "Saved a patch list", "").await {
        return r;
    }
    c.state().await
}

/// Replace the patch list with the one read from a desk's show file: `{"desk": "<desk id>"}`.
async fn import_desk(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let body = body_of(body).await;
    let want = body.as_ref().and_then(|b| b.get("desk")).cloned().unwrap_or(Value::Null);
    let Some(desk) = c.desks().into_iter().find(|d| d["desk"] == want) else {
        return detail(404, "That desk has no patch read from a show file. Read one on the Sound desk page.");
    };
    let raw = patch::from_desk(&desk);
    let (rows, _) = patch::parse(&raw);
    if rows.is_empty() {
        return detail(400, "That show has no named input channels.");
    }
    let name = desk["name"].as_str().unwrap_or("").to_owned();
    let origin = json!({"desk": desk["desk"], "name": desk["name"], "file": desk["file"], "read_at": desk["read_at"]}).to_string();
    if let Err(r) = c.store(&parts, &raw, rows.len(), &format!("Imported {name}'s patch"), &origin).await {
        return r;
    }
    c.state().await
}

async fn clear(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, _) = req.into_parts();
    let Some(pool) = c.pool() else { return Ctx::unavailable() };
    if sqlx::query("delete from signalmap_patch where id = 1").execute(&pool).await.is_err() {
        return Ctx::unavailable();
    }
    c.host.note(&parts, "signalmap.clear", "Removed the patch list", "", None).await;
    c.state().await
}

pub fn router(c: Ctx) -> Router {
    let h = c.host.clone();
    let view = |r| gate(&h, "signalmap.view", r);
    let manage = |r| gate(&h, "signalmap.manage", r);
    Router::new()
        .route("/api/admin/signalmap", view(get(admin_state)))
        .route("/api/admin/signalmap/patch", manage(put(save).delete(clear)))
        .route("/api/admin/signalmap/import", manage(axum::routing::post(import_desk)))
        .with_state(c)
}
