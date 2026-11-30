//! Alert events' admin routes (`routes.py`). Mounted by the registry, so each answers 404 while the module is off.

use std::sync::Arc;

use axum::extract::{Request, State};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use relay_core::caps::{AlertEventsCap, ALERT_EVENTS};
use relay_core::gate::gate;
use relay_core::Host;
use serde_json::{json, Map, Value};

use crate::events::{self, slug, validate};
use crate::service::Service;
use crate::web::{detail, object};
use crate::KEY;

#[derive(Clone)]
pub struct Ctx {
    pub host: Host,
    pub service: Arc<Service>,
}

async fn admin_get(State(c): State<Ctx>) -> Response {
    let mut out = c.service.settings();
    out["events"] = json!(events::EVENTS);
    out["last_error"] = json!(c.service.last_error());
    Json(out).into_response()
}

async fn admin_save(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let clean = match validate(&payload) {
        Ok(v) => v,
        Err(why) => return detail(400, why),
    };
    if c.host.replace_settings(KEY, &clean).is_err() {
        return detail(500, "The settings could not be saved.");
    }
    c.host.note(&parts, "alert_events.change", "Changed where alert events are sent", "", Some(json!({"webhook": clean["webhook"]["enabled"], "osc": clean["osc"]["enabled"]}))).await;
    Json(c.service.settings()).into_response()
}

async fn admin_test(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, _) = req.into_parts();
    let errors = c.service.deliver(&c.service.settings(), &events::test_event()).await;
    c.host.note(&parts, "alert_events.test", "Sent a test alert event", "", Some(json!({"ok": errors.is_empty()}))).await;
    Json(json!({"ok": errors.is_empty(), "detail": errors.first().copied().unwrap_or("A test event was sent.")})).into_response()
}

/// Alert state for Bitfocus Companion: `variables` are flat strings a Companion module can publish as variables, and `feedbacks` say which buttons are
/// in each state, for a button to light on. Read with an API token, like every admin route.
pub fn state(rows: &[Value], last: &Value) -> Value {
    let s = |v: &Value| v.as_str().unwrap_or("").to_owned();
    let on = rows.iter().filter(|r| r["state"] == "on").count();
    let mut variables = Map::new();
    let mut put = |k: String, v: String| {
        variables.insert(k, Value::String(v));
    };
    put("alerts_on".into(), on.to_string());
    put("last_event".into(), s(&last["event"]));
    put("last_button".into(), if last.get("button").is_some() { s(&last["button"]) } else { s(&last["text"]) });
    put("last_from".into(), s(&last["from"]));
    put("last_reply".into(), s(&last["reply"]));
    let (mut alert_on, mut seen, mut missed, mut replied) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut used: Vec<String> = Vec::new();
    for r in rows {
        let mut name = slug(r["name"].as_str().unwrap_or(""));
        while used.contains(&name) {
            name.push('_');
        }
        used.push(name.clone());
        put(format!("{name}_state"), s(&r["state"]));
        put(format!("{name}_from"), s(&r["from"]));
        put(format!("{name}_seen_on"), s(&r["seen_on"]));
        put(format!("{name}_reply"), s(&r["reply"]));
        let id = r["id"].clone();
        match r["state"].as_str().unwrap_or("") {
            "on" => alert_on.push(id),
            "seen" => {
                seen.push(id.clone());
                if r["reply"].as_str().is_some_and(|x| !x.is_empty()) {
                    replied.push(id);
                }
            }
            "missed" => missed.push(id),
            _ => {}
        }
    }
    json!({
        "buttons": rows.iter().map(|r| json!({"id": r["id"], "name": r["name"], "state": r["state"]})).collect::<Vec<_>>(),
        "variables": variables,
        "feedbacks": {"alert_on": alert_on, "alert_seen": seen, "alert_missed": missed, "alert_replied": replied},
    })
}

async fn admin_state(State(c): State<Ctx>) -> Response {
    let rows = c.host.using::<AlertEventsCap>(ALERT_EVENTS).map(|cap| cap.0.buttons()).unwrap_or_default();
    Json(state(&rows, &c.service.last())).into_response()
}

pub fn router(c: Ctx) -> Router {
    let h = c.host.clone();
    let view = |r| gate(&h, "alert_events.view", r);
    let manage = |r| gate(&h, "alert_events.manage", r);
    let base = "/api/admin/alert-events";
    Router::new()
        .route(base, view(get(admin_get)).merge(manage(post(admin_save))))
        .route(&format!("{base}/test"), manage(post(admin_test)))
        .route(&format!("{base}/state"), view(get(admin_state)))
        .with_state(c)
}
