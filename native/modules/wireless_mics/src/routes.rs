//! The admin routes (`routes.py`). Mounted by the registry, so each answers 404 while the module is off.

use std::sync::Arc;

use axum::extract::{Request, State};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, put};
use axum::{Json, Router};
use relay_core::caps::{DirectoryCap, DIRECTORY};
use relay_core::gate::gate;
use relay_core::Host;
use serde_json::{json, Value};

use crate::service::Wireless;
use crate::settings::validate;
use crate::web::{detail, object};
use crate::KEY;

#[derive(Clone)]
pub struct Ctx {
    pub host: Host,
    pub service: Arc<Wireless>,
}

impl Ctx {
    fn directory(&self) -> Option<Arc<DirectoryCap>> {
        self.host.using::<DirectoryCap>(DIRECTORY)
    }

    /// What the page shows, with the positions to pick from.
    async fn state(&self) -> Value {
        let dir = self.directory();
        if let Some(d) = &dir {
            d.0.refresh().await;
        }
        let mut out = self.service.snapshot();
        out["positions"] = json!(dir.map_or_else(Vec::new, |d| d.0.positions().into_iter().map(|p| json!({"ref": p.reference, "name": p.name, "team": p.team})).collect()));
        out
    }
}

async fn admin_state(State(c): State<Ctx>) -> Response {
    Json(c.state().await).into_response()
}

async fn admin_settings(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let dir = c.directory();
    if let Some(d) = &dir {
        d.0.refresh().await;
    }
    let s = match validate(&payload, dir.as_ref().map(|d| &*d.0)) {
        Ok(s) => s,
        Err(e) => return detail(400, e.0),
    };
    if c.host.replace_settings(KEY, &s).is_err() {
        return detail(500, "The settings could not be saved.");
    }
    c.service.restart().await;
    let count = |k: &str| s[k].as_array().map_or(0, Vec::len);
    c.host.note(&parts, "wireless_mics.settings", "Changed the wireless mics", &format!("{} receivers, {} manual", count("receivers"), count("manual")), None).await;
    Json(c.state().await).into_response()
}

pub fn router(c: Ctx) -> Router {
    let h = c.host.clone();
    let view = |r| gate(&h, "wireless_mics.view", r);
    let manage = |r| gate(&h, "wireless_mics.manage", r);
    Router::new().route("/api/admin/wireless-mics", view(get(admin_state))).route("/api/admin/wireless-mics/settings", manage(put(admin_settings))).with_state(c)
}
