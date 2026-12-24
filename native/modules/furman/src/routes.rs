//! The admin routes; each answers 404 while the module is off.

use std::sync::Arc;

use axum::extract::State;
use axum::http::request::Parts;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use relay_core::gate::gate;
use serde_json::{json, Value};

use crate::proto::{Action, OUTLETS, UNIT_MAX};
use crate::service::Service;
use crate::{settings, KEY};

fn refuse(status: StatusCode, text: &str) -> Response {
    (status, Json(json!({"detail": text}))).into_response()
}

fn bad(text: &str) -> Response {
    refuse(StatusCode::BAD_REQUEST, text)
}

async fn view(State(s): State<Arc<Service>>) -> Json<Value> {
    Json(s.view().await)
}

async fn save(State(s): State<Arc<Service>>, parts: Parts, Json(payload): Json<Value>) -> Response {
    let cleaned = settings::clean(&payload);
    let host = s.host();
    let saved = host.update_settings(KEY, |stored| {
        *stored = cleaned;
        Ok::<(), ()>(())
    });
    if saved.is_err() {
        return bad("The settings could not be saved.");
    }
    s.wake();
    host.note(&parts, "furman.settings", "Changed the Furman settings", "", None).await;
    Json(s.view().await).into_response()
}

/// `{"action", "unit"?, "outlet"?}` as the commands to send and what to write in the audit log.
fn planned(payload: &Value, known: &[u8]) -> Result<(Vec<Action>, String), &'static str> {
    let unit = match &payload["unit"] {
        Value::Null => None,
        v => Some(v.as_u64().and_then(|n| u8::try_from(n).ok()).filter(|n| *n <= UNIT_MAX).ok_or("Choose a sequencer.")?),
    };
    let which = unit.map_or_else(|| "the whole chain".to_owned(), |n| format!("sequencer {n}"));
    let outlet = || payload["outlet"].as_u64().and_then(|n| u8::try_from(n).ok()).filter(|n| (1..=OUTLETS).contains(n)).ok_or("Choose outlet 1, 2 or 3.");
    match payload["action"].as_str() {
        Some("sequence_on") => Ok((vec![Action::SequenceOn(unit)], format!("Sequenced {which} on"))),
        Some("sequence_off") => Ok((vec![Action::SequenceOff(unit)], format!("Sequenced {which} off"))),
        // `!ALL_OFF` with no number reaches only the primary, so each unit is told by number.
        Some("all_off") => {
            let units = unit.map_or_else(|| known.to_vec(), |n| vec![n]);
            if units.is_empty() {
                return Err("No sequencer has answered yet.");
            }
            Ok((units.into_iter().map(Action::AllOff).collect(), format!("Switched all outlets off on {which}")))
        }
        Some(action @ ("bank_on" | "bank_off")) => {
            let (unit, outlet) = (unit.ok_or("Choose a sequencer.")?, outlet()?);
            let (made, word): (Action, _) = if action == "bank_on" { (Action::BankOn(unit, outlet), "on") } else { (Action::BankOff(unit, outlet), "off") };
            Ok((vec![made], format!("Switched outlet {outlet} {word} on sequencer {unit}")))
        }
        _ => Err("Choose sequence on, sequence off, all off or an outlet."),
    }
}

async fn control(State(s): State<Arc<Service>>, parts: Parts, Json(payload): Json<Value>) -> Response {
    let (actions, said) = match planned(&payload, &s.units()) {
        Ok(planned) => planned,
        Err(why) => return bad(why),
    };
    let done = s.run(&actions).await;
    let summary = if done.is_ok() { said.clone() } else { format!("{said}: not confirmed") };
    s.host().note(&parts, "furman.control", &summary, "", None).await;
    match done {
        Ok(()) => Json(json!({"ok": true, "detail": said})).into_response(),
        Err(why) => refuse(StatusCode::BAD_GATEWAY, why),
    }
}

async fn discover(State(s): State<Arc<Service>>, parts: Parts) -> Json<Value> {
    s.discover();
    s.host().note(&parts, "furman.discover", "Looked for Furman sequencers again", "", None).await;
    Json(s.view().await)
}

async fn enumerate(State(s): State<Arc<Service>>, parts: Parts) -> Response {
    let done = s.run(&[Action::Enumerate]).await;
    let summary = if done.is_ok() { "Numbered the Furman chain again" } else { "Numbered the Furman chain again: not confirmed" };
    s.host().note(&parts, "furman.enumerate", summary, "", None).await;
    match done {
        Ok(()) => {
            s.discover();
            Json(s.view().await).into_response()
        }
        Err(why) => refuse(StatusCode::BAD_GATEWAY, why),
    }
}

pub fn router(s: Arc<Service>) -> Router {
    let host = s.host().clone();
    Router::new()
        .route("/api/admin/furman", gate(&host, "furman.view", get(view)))
        .route("/api/admin/furman/settings", gate(&host, "furman.manage", put(save)))
        .route("/api/admin/furman/control", gate(&host, "furman.control", post(control)))
        .route("/api/admin/furman/discover", gate(&host, "furman.manage", post(discover)))
        .route("/api/admin/furman/enumerate", gate(&host, "furman.manage", post(enumerate)))
        .with_state(s)
}
