//! The admin routes. Mounted by the registry, so each answers 404 while the module is off.

use axum::extract::{Path, Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use http_body_util::{BodyExt, Limited};
use relay_core::gate::gate;
use serde_json::{json, Value};

use crate::timer::{Kind, SET_MAX_S, UNTIL_MAX_S};
use crate::{clean, now, Ctx, KEY};

/// The largest body any action needs.
const BODY_MAX: usize = 4096;
/// Says [`SET_MAX_S`] in minutes, as the admin page does.
const OUT_OF_RANGE: &str = "Set a countdown from 0 to 600 minutes, in whole seconds.";

fn refuse(status: StatusCode, text: &str) -> Response {
    (status, Json(json!({"detail": text}))).into_response()
}

async fn object(req: Request) -> Result<Value, Response> {
    let body = Limited::new(req.into_body(), BODY_MAX).collect().await.map_err(|_| refuse(StatusCode::PAYLOAD_TOO_LARGE, "That request is too large."))?.to_bytes();
    if body.is_empty() {
        return Ok(json!({}));
    }
    match serde_json::from_slice::<Value>(&body) {
        Ok(v @ Value::Object(_)) => Ok(v),
        _ => Err(refuse(StatusCode::UNPROCESSABLE_ENTITY, "That request is not valid.")),
    }
}

async fn state(State(c): State<Ctx>) -> Response {
    Json(c.clock.view(&c.host)).into_response()
}

async fn act(State(c): State<Ctx>, Path(action): Path<String>, req: Request) -> Response {
    let body = match object(req).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let at = now();
    let number = |k: &str| body[k].as_i64();
    let text = |k: &str| body[k].as_str().unwrap_or("").to_owned();
    match action.as_str() {
        "set" => {
            let label = text("label");
            if !body["until"].is_null() {
                let Some(end) = body["until"].as_f64().filter(|e| e.is_finite() && *e - at <= UNTIL_MAX_S) else {
                    return refuse(StatusCode::BAD_REQUEST, "Pick a time within the next day to count to.");
                };
                c.clock.act(|s| s.count_to(end, &label, at));
            } else if body["kind"] == "up" {
                c.clock.act(|s| s.set(Kind::Up, 0, &label));
            } else if body["seconds"].is_null() {
                return refuse(StatusCode::BAD_REQUEST, "Say how long to count down, or what time to count to.");
            } else {
                let Some(seconds) = number("seconds").filter(|n| (0..=SET_MAX_S).contains(n)) else {
                    return refuse(StatusCode::BAD_REQUEST, OUT_OF_RANGE);
                };
                c.clock.act(|s| s.set(Kind::Down, seconds, &label));
            }
        }
        "follow" => {
            let on = body["on"] == true;
            c.clock.act(|s| s.follow = on);
        }
        "start" => c.clock.act(|s| s.start(at)),
        "pause" => c.clock.act(|s| s.pause(at)),
        "reset" => c.clock.act(crate::timer::Stage::reset),
        "add" => {
            let Some(seconds) = number("seconds") else { return refuse(StatusCode::BAD_REQUEST, "Say how many seconds to add.") };
            c.clock.act(|s| s.add(seconds));
        }
        "message" => c.clock.act(|s| s.say(&text("text"), number("seconds").unwrap_or(0), at)),
        "clear" => c.clock.act(crate::timer::Stage::clear_message),
        _ => return refuse(StatusCode::NOT_FOUND, "There is no such action."),
    }
    // Running the clock by hand takes it back from Planning Center.
    if matches!(action.as_str(), "set" | "start" | "pause" | "reset" | "add") {
        c.clock.act(|s| s.follow = false);
    }
    Json(c.clock.view(&c.host)).into_response()
}

async fn times(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let body = match object(Request::from_parts(parts.clone(), body)).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    if c.host.replace_settings(KEY, &clean(&body)).is_err() {
        return refuse(StatusCode::INTERNAL_SERVER_ERROR, "The settings could not be saved.");
    }
    c.host.note(&parts, "stage_timer.times", "Changed the stage timer's warning times", KEY, None).await;
    c.clock.act(|_| {});
    Json(c.clock.view(&c.host)).into_response()
}

pub fn router(c: Ctx) -> Router {
    let h = c.host.clone();
    Router::new()
        .route("/api/admin/stage-timer", gate(&h, "stage_timer.view", get(state)))
        .route("/api/admin/stage-timer/times", gate(&h, "stage_timer.manage", put(times)))
        .route("/api/admin/stage-timer/do/{action}", gate(&h, "stage_timer.control", post(act)))
        .with_state(c)
}
