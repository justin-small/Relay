//! The admin routes. The helper checks the arguments and words every refusal.

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::State;
use axum::http::request::Parts;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use relay_core::gate::gate;
use serde_json::{json, Value};

use crate::players::{Players, Refused, NO_HELPER};

/// A playlist name or link and a player: nothing longer is a request.
const MAX_BODY: usize = 4096;

type St = State<Arc<Players>>;

fn error(status: StatusCode, text: &str) -> Response {
    (status, Json(json!({"error": text}))).into_response()
}

fn refused(why: Refused) -> Response {
    match why {
        Refused::NoHelper => error(StatusCode::CONFLICT, NO_HELPER),
        Refused::Said(text) => error(StatusCode::BAD_GATEWAY, &text),
    }
}

/// `{"helper": name or null, "players": [...]}`: the page's whole picture, never an error for a helper that is away.
async fn state(State(players): St) -> Response {
    let Some(helper) = players.helper() else { return Json(json!({"helper": null, "players": [], "note": NO_HELPER})).into_response() };
    match players.status().await {
        Ok(all) => Json(json!({"helper": helper, "players": all, "note": ""})).into_response(),
        Err(why) => refused(why),
    }
}

async fn playlists(State(players): St) -> Response {
    match players.run("playlists", json!({})).await {
        Ok(out) => Json(out).into_response(),
        // A read with no music computer connected answers, with nothing to list.
        Err(Refused::NoHelper) => Json(json!({"playlists": [], "note": NO_HELPER})).into_response(),
        Err(why) => refused(why),
    }
}

/// Send `op` on to the helper with only the fields it takes, and note who did it.
async fn run(players: Arc<Players>, parts: Parts, body: Bytes, op: &str) -> Response {
    let Some(sent) = (body.len() <= MAX_BODY).then(|| serde_json::from_slice::<Value>(&body).ok()).flatten().filter(Value::is_object) else {
        return error(StatusCode::UNPROCESSABLE_ENTITY, "That request is not valid.");
    };
    let mut args = json!({"player": sent["player"]});
    for key in ["level", "playlist"] {
        if !sent[key].is_null() {
            args[key] = sent[key].clone();
        }
    }
    match players.run(op, args).await {
        Ok(out) => {
            // The volume slider is not an event worth a line each time it moves.
            if op != "volume" {
                let app = if sent["player"] == "spotify" { "Spotify" } else { "Apple Music" };
                players.host.note(&parts, &format!("music.{op}"), &format!("{app}: {op}"), "", None).await;
            }
            Json(out).into_response()
        }
        Err(why) => refused(why),
    }
}

pub(crate) fn router(players: Arc<Players>) -> Router {
    let host = players.host.clone();
    let view = |route| gate(&host, "music.view", route);
    let mut router = Router::new().route("/api/admin/music", view(get(state))).route("/api/admin/music/playlists", view(get(playlists)));
    for op in ["play", "pause", "next", "previous", "volume", "open"] {
        let act = move |State(players): St, parts: Parts, body: Bytes| run(players, parts, body, op);
        router = router.route(&format!("/api/admin/music/{op}"), gate(&host, "music.control", post(act)));
    }
    router.with_state(players)
}
