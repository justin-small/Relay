//! `/api/admin/cameras` (the list, adding and ONVIF) and `/cameras/stream/<id>` (the picture, as fragmented MP4).

use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::extract::{Path, Request, State};
use axum::http::{header, HeaderName, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use relay_core::gate::gate;
use serde_json::{json, Value};
use tokio::sync::{broadcast, mpsc};
use tokio_stream::wrappers::ReceiverStream;

use crate::feed::{Feed, State as FeedState};
use crate::onvif;
use crate::service::Service;
use crate::settings::{self, MAX_CAMERAS};
use crate::{ptz, share, KEY};

type Ctx = Arc<Service>;

/// Longer than the feed's own limits, so its sentence is the one reported.
const WAIT: Duration = Duration::from_secs(25);
const BAD_URL: &str = "Enter an address like rtsp://192.168.1.20/stream1 (or rtmp, srt, rtp, udp, whep), with the user name and password in their own boxes.";
const UNREACHABLE: &str = "The camera could not be reached.";
const NO_VIDEO: &str = "The camera offered no video stream.";

fn detail(status: StatusCode, text: &str) -> Response {
    (status, Json(json!({"detail": text}))).into_response()
}

async fn body_object(req: Request) -> Result<(axum::http::request::Parts, Value), Response> {
    let (parts, body) = req.into_parts();
    let bytes = axum::body::to_bytes(body, 64 << 10).await.map_err(|_| detail(StatusCode::PAYLOAD_TOO_LARGE, "request too large"))?;
    match serde_json::from_slice::<Value>(&bytes) {
        Ok(v @ Value::Object(_)) => Ok((parts, v)),
        _ => Err(detail(StatusCode::UNPROCESSABLE_ENTITY, "That request is not valid.")),
    }
}

type Refusal = (StatusCode, &'static str);
const NOT_LISTED: Refusal = (StatusCode::NOT_FOUND, "That camera is not on the list.");

/// Change the settings as one step, so a preset or link saved at the same moment is not undone.
fn save(c: &Service, change: impl FnOnce(&mut Value) -> Result<(), Refusal>) -> Result<(), Response> {
    let done = c.host.update_settings(KEY, |saved| {
        if !saved.is_object() {
            *saved = json!({});
        }
        change(saved)?;
        *saved = settings::clean(saved);
        Ok(())
    });
    match done {
        Ok(done) => done.map_err(|(status, why): Refusal| detail(status, why)),
        Err(_) => Err(detail(StatusCode::INTERNAL_SERVER_ERROR, "The settings could not be saved.")),
    }
}

fn list(saved: &Value) -> Vec<Value> {
    saved["cameras"].as_array().cloned().unwrap_or_default()
}

/// Add a camera (no `id`) or change one. A password left out keeps the saved one.
///
/// # Errors
/// The reply that says why.
pub fn upsert(c: &Service, id: Option<&str>, payload: &Value) -> Result<String, Response> {
    let adding = id.is_none();
    let id = id.map_or_else(|| uuid::Uuid::new_v4().simple().to_string(), str::to_owned);
    // Sealed before the settings are held.
    let password = match payload["password"].as_str() {
        Some(p) => {
            let p: String = p.chars().take(120).collect();
            Some(c.seal(&id, &p).ok_or_else(|| detail(StatusCode::INTERNAL_SERVER_ERROR, "This computer could not store the password safely."))?)
        }
        None => None,
    };
    save(c, |saved| {
        let mut cameras = list(saved);
        let at = cameras.iter().position(|x| x["id"] == id.as_str());
        if !adding && at.is_none() {
            return Err(NOT_LISTED);
        }
        if adding && cameras.len() >= MAX_CAMERAS {
            return Err((StatusCode::BAD_REQUEST, "The camera list is full."));
        }
        let mut raw = json!({"id": id, "name": payload["name"], "url": payload["url"], "username": payload["username"]});
        // Left out of a change means kept.
        for key in ["tally", "ptz", "ptz_address", "interlock", "presets"] {
            raw[key] = payload.get(key).cloned().unwrap_or_else(|| at.and_then(|i| cameras.get(i)).map_or(Value::Null, |old| old[key].clone()));
        }
        let entry = settings::entry(&settings::camera(&raw).ok_or((StatusCode::BAD_REQUEST, BAD_URL))?);
        match at.and_then(|i| cameras.get_mut(i)) {
            Some(old) => *old = entry,
            None => cameras.push(entry),
        }
        saved["cameras"] = Value::Array(cameras);
        if let Some(sealed) = password {
            if !saved["passwords"].is_object() {
                saved["passwords"] = json!({});
            }
            saved["passwords"][&id] = json!(sealed);
        }
        Ok(())
    })?;
    c.drop_feeds(Some(&id));
    Ok(id)
}

/// Take a camera off the list.
///
/// # Errors
/// The reply that says why.
pub fn delete_camera(c: &Service, id: &str) -> Result<(), Response> {
    save(c, |saved| {
        let mut cameras = list(saved);
        let before = cameras.len();
        cameras.retain(|x| x["id"] != id);
        if cameras.len() == before {
            return Err(NOT_LISTED);
        }
        saved["cameras"] = Value::Array(cameras);
        Ok(())
    })?;
    c.drop_feeds(Some(id));
    Ok(())
}

async fn state(State(c): State<Ctx>) -> Response {
    Json(c.snapshot()).into_response()
}

async fn add(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, payload) = match body_object(req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    match upsert(&c, None, &payload) {
        Ok(id) => {
            c.host.note(&parts, "cameras.add", "Added a camera", &id, None).await;
            Json(c.snapshot()).into_response()
        }
        Err(r) => r,
    }
}

async fn change(State(c): State<Ctx>, Path(id): Path<String>, req: Request) -> Response {
    let (parts, payload) = match body_object(req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    match upsert(&c, Some(&id), &payload) {
        Ok(id) => {
            c.host.note(&parts, "cameras.change", "Changed a camera", &id, None).await;
            Json(c.snapshot()).into_response()
        }
        Err(r) => r,
    }
}

async fn remove(State(c): State<Ctx>, Path(id): Path<String>, req: Request) -> Response {
    let (parts, _) = req.into_parts();
    if let Err(r) = delete_camera(&c, &id) {
        return r;
    }
    c.host.note(&parts, "cameras.remove", "Removed a camera", &id, None).await;
    Json(c.snapshot()).into_response()
}

async fn discover(State(c): State<Ctx>) -> Response {
    match onvif::discover(c.host.net()).await {
        Ok(found) => Json(json!({"found": found})).into_response(),
        Err(why) => detail(StatusCode::BAD_GATEWAY, why),
    }
}

/// Ask an ONVIF camera for its stream address, then add it.
async fn add_onvif(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, mut payload) = match body_object(req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let address = payload["address"].as_str().unwrap_or("").trim().to_owned();
    if !onvif::is_address(&address) || address.len() > 300 {
        return detail(StatusCode::BAD_REQUEST, "Enter the camera's ONVIF address, such as http://192.168.1.20/onvif/device_service.");
    }
    let user = payload["username"].as_str().unwrap_or("").to_owned();
    let password = payload["password"].as_str().unwrap_or("").to_owned();
    let uri = match onvif::stream_uri(c.host.net(), &address, &user, &password).await {
        Ok(u) => u,
        Err(why) => return detail(StatusCode::BAD_GATEWAY, why),
    };
    // Some cameras answer with the sign-in inside the address.
    let Ok(mut url) = url::Url::parse(&uri) else { return detail(StatusCode::BAD_GATEWAY, NO_VIDEO) };
    let _ = url.set_username("");
    let _ = url.set_password(None);
    payload["url"] = json!(url.as_str());
    match upsert(&c, None, &payload) {
        Ok(id) => {
            c.host.note(&parts, "cameras.add", "Added an ONVIF camera", &id, None).await;
            Json(c.snapshot()).into_response()
        }
        Err(r) => r,
    }
}

async fn stream(State(c): State<Ctx>, Path(id): Path<String>) -> Response {
    picture(&c, &id).await
}

/// Turn a camera's share link on (a new one each time) or off. Either way the old link and its viewers end.
///
/// # Errors
/// The reply that says why.
pub fn set_share(c: &Service, id: &str, on: bool) -> Result<(), Response> {
    save(c, |saved| {
        if !settings::cameras(saved).iter().any(|x| x.id == id) {
            return Err(NOT_LISTED);
        }
        if !saved["shares"].is_object() {
            saved["shares"] = json!({});
        }
        saved["shares"][id] = if on { json!(uuid::Uuid::new_v4().simple().to_string()) } else { Value::Null };
        Ok(())
    })?;
    c.drop_feeds(Some(id));
    Ok(())
}

/// The share links that are on, by camera id: for those who may manage cameras only.
async fn shares(State(c): State<Ctx>) -> Response {
    let saved = c.saved();
    let links: serde_json::Map<String, serde_json::Value> =
        settings::cameras(&saved).into_iter().filter_map(|x| Some((x.id.clone(), json!(format!("{}/{}", share::PREFIX, settings::share(&saved, &x.id)?))))).collect();
    Json(json!({"links": links})).into_response()
}

async fn share_on(State(c): State<Ctx>, Path(id): Path<String>, req: Request) -> Response {
    let (parts, _) = req.into_parts();
    match set_share(&c, &id, true) {
        Ok(()) => {
            c.host.note(&parts, "cameras.share", "Turned on a camera's share link", &id, None).await;
            Json(c.snapshot()).into_response()
        }
        Err(r) => r,
    }
}

async fn share_off(State(c): State<Ctx>, Path(id): Path<String>, req: Request) -> Response {
    let (parts, _) = req.into_parts();
    match set_share(&c, &id, false) {
        Ok(()) => {
            c.host.note(&parts, "cameras.unshare", "Turned off a camera's share link", &id, None).await;
            Json(c.snapshot()).into_response()
        }
        Err(r) => r,
    }
}

fn number(v: &Value) -> Option<u8> {
    v.as_u64().and_then(|n| u8::try_from(n).ok())
}

/// Recall, move or stop. 409 with `program` set means the interlock held it and `override` would let it through.
async fn move_camera(State(c): State<Ctx>, Path(id): Path<String>, req: Request) -> Response {
    let (parts, payload) = match body_object(req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let force = payload["override"] == true;
    #[allow(clippy::cast_possible_truncation, reason = "a speed from -1 to 1")]
    let speed = |key: &str| payload[key].as_f64().unwrap_or(0.0) as f32;
    let done = match payload["action"].as_str() {
        Some("recall") => {
            let preset = number(&payload["preset"]).map_or_else(String::new, |n| format!("#{n}"));
            ptz::recall(&c, &id, &preset, force).await
        }
        Some("move") => ptz::drive(&c, &id, speed("pan"), speed("tilt"), speed("zoom"), force).await,
        Some("stop") => ptz::drive(&c, &id, 0.0, 0.0, 0.0, false).await,
        _ => return detail(StatusCode::UNPROCESSABLE_ENTITY, "That request is not valid."),
    };
    match done {
        Ok(warning) => {
            if force && warning == Some(ptz::MOVED_ON_PROGRAM) {
                c.host.note(&parts, "cameras.override", "Moved a camera that was on Program", &id, None).await;
            }
            // Not each move: a held button sends one every two seconds.
            if payload["action"] == "recall" {
                c.host.note(&parts, "cameras.recall", "Moved a camera to a preset", &id, None).await;
            }
            Json(json!({"ok": true, "warning": warning})).into_response()
        }
        Err(r) if r.program => (StatusCode::CONFLICT, Json(json!({"detail": r.why, "program": true}))).into_response(),
        Err(r) => detail(StatusCode::BAD_GATEWAY, r.why),
    }
}

fn after(c: &Ctx, done: Result<(), &'static str>) -> Response {
    match done {
        Ok(()) => Json(c.snapshot()).into_response(),
        Err(why) => detail(StatusCode::BAD_GATEWAY, why),
    }
}

async fn store_preset(State(c): State<Ctx>, Path(id): Path<String>, req: Request) -> Response {
    let (parts, payload) = match body_object(req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let Some(n) = number(&payload["number"]) else { return detail(StatusCode::BAD_REQUEST, "Preset numbers run from 1 to 99.") };
    let done = ptz::store(&c, &id, n, payload["name"].as_str().unwrap_or("")).await;
    if done.is_ok() {
        c.host.note(&parts, "cameras.preset", "Saved a camera preset", &id, None).await;
    }
    after(&c, done)
}

async fn forget_preset(State(c): State<Ctx>, Path((id, n)): Path<(String, u8)>, req: Request) -> Response {
    let (parts, _) = req.into_parts();
    let done = ptz::forget(&c, &id, n);
    if done.is_ok() {
        c.host.note(&parts, "cameras.preset", "Removed a camera preset", &id, None).await;
    }
    after(&c, done)
}

async fn import_presets(State(c): State<Ctx>, Path(id): Path<String>) -> Response {
    let done = ptz::import(&c, &id).await;
    after(&c, done)
}

/// The camera as `video/mp4`: the init segment, then pictures from a keyframe on. `x-codec` is what the browser's player needs.
pub(crate) async fn picture(c: &Ctx, id: &str) -> Response {
    let Some(feed) = c.feed(id) else {
        return detail(StatusCode::SERVICE_UNAVAILABLE, "That camera is not on the list, or too many cameras are being watched.");
    };
    // Subscribed before waiting, so the feed counts this browser and no keyframe is missed.
    let pictures = feed.pictures.subscribe();
    let mut watch = feed.state.subscribe();
    let state = match tokio::time::timeout(WAIT, watch.wait_for(|s| !matches!(s, FeedState::Connecting))).await {
        Ok(Ok(s)) => s.clone(),
        _ => return detail(StatusCode::SERVICE_UNAVAILABLE, UNREACHABLE),
    };
    let init = match state {
        FeedState::Playing(init) => init,
        FeedState::Failed(why) => return detail(StatusCode::SERVICE_UNAVAILABLE, why),
        FeedState::Connecting => return detail(StatusCode::SERVICE_UNAVAILABLE, UNREACHABLE),
    };
    let (tx, rx) = mpsc::channel::<Result<Bytes, Infallible>>(8);
    tokio::spawn(forward(feed, pictures, init.segment.clone(), tx));
    (
        [
            (header::CONTENT_TYPE, "video/mp4".to_owned()),
            (header::CACHE_CONTROL, "no-store".to_owned()),
            (HeaderName::from_static("x-accel-buffering"), "no".to_owned()),
            (HeaderName::from_static("x-codec"), init.codec),
        ],
        Body::from_stream(ReceiverStream::new(rx)),
    )
        .into_response()
}

/// One browser's copy, until it leaves, the camera stops or the picture's shape changes (the browser then asks again).
async fn forward(feed: Arc<Feed>, mut pictures: broadcast::Receiver<(bool, Bytes)>, init: Bytes, tx: mpsc::Sender<Result<Bytes, Infallible>>) {
    let mut watch = feed.state.subscribe();
    if tx.send(Ok(init.clone())).await.is_err() {
        return;
    }
    let mut waiting_for_keyframe = true;
    loop {
        tokio::select! {
            () = tx.closed() => break,
            changed = watch.changed() => {
                if changed.is_err() || !matches!(&*watch.borrow(), FeedState::Playing(i) if i.segment == init) {
                    break;
                }
            }
            next = pictures.recv() => match next {
                Ok((keyframe, fragment)) => {
                    waiting_for_keyframe &= !keyframe;
                    if !waiting_for_keyframe && tx.send(Ok(fragment)).await.is_err() {
                        break;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => waiting_for_keyframe = true,
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    }
}

pub fn router(c: Ctx) -> Router {
    let h = c.host.clone();
    let view = |r| gate(&h, "cameras.view", r);
    let manage = |r| gate(&h, "cameras.manage", r);
    let control = |r| gate(&h, "cameras.control", r);
    Router::new()
        .route("/api/admin/cameras/{id}/ptz", control(post(move_camera)))
        .route("/api/admin/cameras/{id}/presets", manage(put(store_preset)))
        .route("/api/admin/cameras/{id}/presets/import", manage(post(import_presets)))
        .route("/api/admin/cameras/{id}/presets/{number}", manage(delete(forget_preset)))
        .route("/api/admin/cameras", view(get(state)).merge(manage(post(add))))
        .route("/api/admin/cameras/{id}", manage(put(change)).merge(manage(delete(remove))))
        .route("/api/admin/cameras/{id}/share", manage(put(share_on)).merge(manage(delete(share_off))))
        .route("/api/admin/cameras/shares", manage(get(shares)))
        .route("/api/admin/cameras/discover", manage(post(discover)))
        .route("/api/admin/cameras/onvif", manage(post(add_onvif)))
        .route("/cameras/stream/{id}", view(get(stream)))
        .with_state(c)
}
