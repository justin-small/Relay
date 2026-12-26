//! The routes this slice serves (`routes.py`): the sources list and a scan. Gated by `ndi.view` and `ndi.manage` like Python's.

use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Path, Query, Request, State};
use axum::http::header;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use relay_core::caps::{PagesCap, PAGES};
use relay_core::gate::gate;
use relay_core::Host;
use bytes::Bytes;
use serde_json::{json, Value};
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;

use crate::pool::LOW;
use crate::router::NOT_SAVED;
use crate::viewer::{BOUNDARY, IDLE_WAIT};

use crate::{Service, Slot};

fn svc(slot: &Slot) -> Result<Arc<Service>, Response> {
    slot.lock().ok().and_then(|s| s.clone()).ok_or_else(|| (StatusCode::SERVICE_UNAVAILABLE, Json(json!({"detail": "NDI is not available right now"}))).into_response())
}

/// How long `?since=` is held when nothing changes.
const SNAPSHOT_WAIT: std::time::Duration = std::time::Duration::from_secs(20);

#[derive(serde::Deserialize)]
struct SnapshotQuery {
    /// The version the page has; `-1` before its first read.
    since: Option<i64>,
}

/// The state, and with `?since=` only once it differs from that version (or after [`SNAPSHOT_WAIT`]): the page asks again as
/// soon as it is answered, so an answer that did not wait was twenty requests a second and used up the rate limit (#832).
async fn snapshot(State(slot): State<Slot>, Query(q): Query<SnapshotQuery>) -> Response {
    match svc(&slot) {
        Ok(s) => {
            if let Some(since) = q.since.and_then(|v| u64::try_from(v).ok()) {
                s.wait_change(since, SNAPSHOT_WAIT).await;
            }
            Json(s.snapshot_full().await).into_response()
        }
        Err(r) => r,
    }
}

async fn scan(State(slot): State<Slot>) -> Response {
    match svc(&slot) {
        Ok(s) => {
            if !s.running() {
                return (StatusCode::CONFLICT, Json(json!({"detail": "NDI is not running."}))).into_response();
            }
            s.scan().await;
            Json(s.snapshot_full().await).into_response()
        }
        Err(r) => r,
    }
}

fn error(status: StatusCode, text: &str) -> Response {
    (status, [(header::CACHE_CONTROL, "no-store")], Json(json!({"error": text}))).into_response()
}

/// The source as MJPEG: each new JPEG as a part, until the source goes quiet or the browser leaves.
async fn stream(State(slot): State<Slot>, Path(source): Path<String>) -> Response {
    let Ok(s) = svc(&slot) else { return error(StatusCode::NOT_FOUND, "That NDI source is not available.") };
    if !s.running() || !s.known(&source) {
        return error(StatusCode::NOT_FOUND, "That NDI source is not available.");
    }
    let opened = {
        let s = Arc::clone(&s);
        let source = source.clone();
        tokio::task::spawn_blocking(move || s.open_viewer(&source)).await.ok().flatten()
    };
    let Some(feed) = opened else {
        return error(StatusCode::SERVICE_UNAVAILABLE, "Too many sources are being watched, or this one cannot be received. Try again in a moment.");
    };
    let s2 = Arc::clone(&s);
    let f2 = Arc::clone(&feed);
    mjpeg(feed, move || {
        drop(tokio::task::spawn_blocking(move || s2.close_viewer(&f2)));
    })
}

#[derive(serde::Deserialize)]
struct PanelQuery {
    #[serde(default)]
    turn: u16,
    /// `1`: the picture in its own shape instead of a panel's glass.
    #[serde(default)]
    whole: u8,
}

/// Source number `n` of the panel list as MJPEG of a panel's glass, without a sign-in: a panel has none, and only the
/// sources an operator listed for panels are reachable.
async fn panel_stream(State(slot): State<Slot>, Path(n): Path<i64>, Query(q): Query<PanelQuery>) -> Response {
    let gone = || error(StatusCode::NOT_FOUND, "That video is not available.");
    let Ok(s) = svc(&slot) else { return gone() };
    let Some(source) = s.panel_videos().into_iter().find(|(number, _)| *number == n).map(|(_, source)| source) else { return gone() };
    if !s.running() || !s.known(&source) || ![0, 90, 180, 270].contains(&q.turn) {
        return gone();
    }
    let opened = {
        let s = Arc::clone(&s);
        tokio::task::spawn_blocking(move || if q.whole == 1 { s.open_panel_whole(&source) } else { s.open_panel(&source, q.turn) }).await.ok().flatten()
    };
    let Some(feed) = opened else { return error(StatusCode::SERVICE_UNAVAILABLE, "That video cannot be received.") };
    let (s2, f2) = (Arc::clone(&s), Arc::clone(&feed));
    mjpeg(feed, move || {
        drop(tokio::task::spawn_blocking(move || s2.close_panel(&f2)));
    })
}

/// Choose the sources panels may show.
async fn admin_panel_video(State((host, slot)): State<Ctx>, request: Request) -> Response {
    let (parts, p) = parts_and_payload(request).await;
    let Ok(s) = svc(&slot) else { return bad("NDI is not available right now", StatusCode::SERVICE_UNAVAILABLE) };
    let max = crate::settings::MAX_PANEL_VIDEO;
    let names: Option<Vec<&str>> = p.get("sources").and_then(Value::as_array).filter(|a| a.len() <= max).and_then(|a| a.iter().map(Value::as_str).collect());
    let Some(names) = names else { return bad(&format!("Choose at most {max} sources, by name."), StatusCode::BAD_REQUEST) };
    let mut new = s.settings();
    new["panel_video"] = crate::settings::number_panel_video(&new["panel_video"], &names);
    if s.save_settings(&new).is_err() {
        return not_saved();
    }
    host.note(&parts, "ndi.settings", "Changed the video panels may show", "", None).await;
    Json(s.snapshot_full().await).into_response()
}

/// The multipart body for one browser: each new JPEG as a part, until the source goes quiet or the browser leaves; then `close` runs.
fn mjpeg<F: crate::viewer::Frames>(feed: Arc<F>, close: impl FnOnce() + Send + 'static) -> Response {
    let (tx, rx) = mpsc::channel::<Result<Bytes, std::convert::Infallible>>(2);
    tokio::spawn(async move {
        let mut seq = 0;
        loop {
            // A quiet source must not keep a browser that has left until `IDLE_WAIT`.
            let next = tokio::select! {
                () = tx.closed() => None,
                next = feed.next(seq, IDLE_WAIT) => next,
            };
            let Some((n, part)) = next else { break };
            seq = n;
            if tx.send(Ok(part)).await.is_err() {
                break;
            }
        }
        close();
    });
    (
        [(header::CONTENT_TYPE, format!("multipart/x-mixed-replace; boundary={BOUNDARY}")), (header::CACHE_CONTROL, "no-store".to_owned()), (header::HeaderName::from_static("x-accel-buffering"), "no".to_owned())],
        Body::from_stream(ReceiverStream::new(rx)),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    #[tokio::test]
    async fn a_browser_that_leaves_a_quiet_source_is_closed_at_once() {
        let (closed, was_closed) = tokio::sync::oneshot::channel();
        let response = super::mjpeg(crate::viewer::Feed::new("quiet"), move || {
            let _ = closed.send(());
        });
        drop(response);
        // Well inside `IDLE_WAIT`, which is all that used to end it.
        assert!(tokio::time::timeout(Duration::from_secs(2), was_closed).await.is_ok_and(|r| r.is_ok()));
    }
}

/// A multiview composed once however many browsers watch it, as MJPEG.
async fn multiview_stream(State(slot): State<Slot>, Path(mid): Path<String>) -> Response {
    let Ok(s) = svc(&slot) else { return error(StatusCode::NOT_FOUND, "That multiview is not available.") };
    let opened = if s.running() {
        let (s2, mid2) = (Arc::clone(&s), mid.clone());
        tokio::task::spawn_blocking(move || s2.open_multiview(&mid2)).await.ok().flatten()
    } else {
        None
    };
    let Some(comp) = opened else { return error(StatusCode::NOT_FOUND, "That multiview is not available.") };
    let (s2, c2) = (Arc::clone(&s), Arc::clone(&comp));
    mjpeg(Arc::clone(&comp), move || {
        drop(tokio::task::spawn_blocking(move || s2.close_multiview(&c2)));
    })
}

fn bad(text: &str, status: StatusCode) -> Response {
    (status, Json(json!({"detail": text}))).into_response()
}

fn not_saved() -> Response {
    bad(NOT_SAVED, StatusCode::INTERNAL_SERVER_ERROR)
}

fn akey(source: &str, low: bool) -> String {
    if low {
        format!("{source}{LOW}")
    } else {
        source.to_owned()
    }
}

fn online(s: &Service, source: &Value) -> Option<String> {
    let name = source.as_str()?;
    s.known(name).then(|| name.to_owned())
}

/// The audio peak in dBFS (null when there is none), each channel's peak and RMS, the loudness, whether the source is audio only, and the
/// frame size: for the viewer's meters and caption.
async fn level(State(slot): State<Slot>, Path(source): Path<String>) -> Response {
    let Ok(s) = svc(&slot) else { return error(StatusCode::NOT_FOUND, "That NDI source is not available.") };
    let Some(src) = s.sources().into_iter().find(|x| x["name"] == source && x["online"] == true) else {
        return error(StatusCode::NOT_FOUND, "That NDI source is not available.");
    };
    let mut out = json!({"db": s.audio_level(&source), "width": src["width"], "height": src["height"], "fps": src["fps"]});
    if let (Some(o), Some(extra)) = (out.as_object_mut(), s.audio_state(&source).as_object()) {
        o.extend(extra.clone());
    }
    ([(header::CACHE_CONTROL, "no-store")], Json(out)).into_response()
}

#[derive(serde::Deserialize)]
struct AnalysisQuery {
    source: String,
    #[serde(default)]
    low: bool,
    scopes: Option<bool>,
}

async fn analysis_open(State(slot): State<Slot>, Json(payload): Json<Value>) -> Response {
    let low = match payload.get("low") {
        None => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return bad("Low bandwidth is on or off.", StatusCode::BAD_REQUEST),
    };
    let Ok(s) = svc(&slot) else { return bad("That NDI source is not available.", StatusCode::NOT_FOUND) };
    let Some(source) = online(&s, &payload["source"]).filter(|_| s.running()) else { return bad("That NDI source is not available.", StatusCode::NOT_FOUND) };
    let opened = {
        let s = Arc::clone(&s);
        let source = source.clone();
        tokio::task::spawn_blocking(move || s.analysis_open(&source, low)).await.ok().flatten()
    };
    match opened {
        Some(key) => Json(s.analysis_snapshot(&key, true)).into_response(),
        None => bad("That source cannot be received.", StatusCode::CONFLICT),
    }
}

/// The newest numbers. Asking also keeps the analysis open. `scopes=false` leaves out the picture scopes.
async fn analysis_read(State(slot): State<Slot>, Query(q): Query<AnalysisQuery>) -> Response {
    let Ok(s) = svc(&slot) else { return bad("That analysis is not open.", StatusCode::NOT_FOUND) };
    let key = akey(&q.source, q.low);
    if !s.analysis_is_open(&key) {
        return bad("That analysis is not open.", StatusCode::NOT_FOUND);
    }
    let s2 = Arc::clone(&s);
    let (source, low, want) = (q.source.clone(), q.low, q.scopes.unwrap_or(true));
    let snap = tokio::task::spawn_blocking(move || {
        s2.analysis_open(&source, low);
        s2.analysis_snapshot(&akey(&source, low), want)
    })
    .await;
    match snap {
        Ok(v) => ([(header::CACHE_CONTROL, "no-store")], Json(v)).into_response(),
        Err(_) => bad("That analysis is not open.", StatusCode::NOT_FOUND),
    }
}

async fn analysis_close(State(slot): State<Slot>, Query(q): Query<AnalysisQuery>) -> Response {
    if let Ok(s) = svc(&slot) {
        // Letting go of the receiver joins its thread.
        let key = akey(&q.source, q.low);
        let _ = tokio::task::spawn_blocking(move || s.analysis_close(&key)).await;
    }
    Json(json!({"ok": true})).into_response()
}

fn key_of(payload: &Value) -> String {
    akey(payload["source"].as_str().unwrap_or(""), payload["low"].as_bool().unwrap_or(false))
}

/// Start the loudness and clip counts again.
async fn analysis_reset(State(slot): State<Slot>, Json(payload): Json<Value>) -> Response {
    match svc(&slot) {
        Ok(s) if s.reset_audio(&key_of(&payload)) => Json(json!({"ok": true})).into_response(),
        _ => bad("That analysis is not open.", StatusCode::NOT_FOUND),
    }
}

/// Record per-frame timing to a CSV for `seconds` (1 to 3600). Needs the analysis open.
async fn analysis_record(State((host, slot)): State<(Host, Slot)>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let Ok(bytes) = axum::body::to_bytes(body, 64 * 1024).await else { return bad("That request is not valid.", StatusCode::BAD_REQUEST) };
    let payload: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    let seconds = payload.get("seconds").cloned().unwrap_or(json!(60));
    let Some(seconds) = seconds.as_i64().filter(|n| (1..=3600).contains(n) && !seconds.is_boolean()) else {
        return bad("A recording is a whole number of seconds from 1 to 3600.", StatusCode::BAD_REQUEST);
    };
    let Ok(s) = svc(&slot) else { return bad("That NDI source is not available.", StatusCode::NOT_FOUND) };
    if online(&s, &payload["source"]).is_none() {
        return bad("That NDI source is not available.", StatusCode::NOT_FOUND);
    }
    let key = key_of(&payload);
    let started = tokio::task::spawn_blocking(move || s.start_recording(&key, seconds)).await.ok().flatten();
    let Some(rec) = started else { return bad("Open the analysis first.", StatusCode::CONFLICT) };
    host.note(&parts, "ndi.analysis", "Recorded NDI frame timing", payload["source"].as_str().unwrap_or(""), None).await;
    Json(rec.status()).into_response()
}

async fn analysis_record_stop(State(slot): State<Slot>, Json(payload): Json<Value>) -> Response {
    if let Ok(s) = svc(&slot) {
        s.stop_recording(&key_of(&payload));
    }
    Json(json!({"ok": true})).into_response()
}

/// The newest recording for the source, as a CSV to send to whoever runs the network.
async fn analysis_download(State(slot): State<Slot>, Query(q): Query<AnalysisQuery>) -> Response {
    let rec = svc(&slot).ok().and_then(|s| s.last_recording(&akey(&q.source, q.low)));
    let Some(rec) = rec else { return bad("There is no recording for that source yet.", StatusCode::NOT_FOUND) };
    let Some((file, data)) = tokio::task::spawn_blocking(move || rec.contents()).await.ok().flatten() else { return bad("There is no recording for that source yet.", StatusCode::NOT_FOUND) };
    ([(header::CONTENT_TYPE, "text/csv".to_owned()), (header::CACHE_CONTROL, "no-store".to_owned()), (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{file}\""))], data).into_response()
}

// ------------------------------------------------------------------------------------------------ router (#298)
type Ctx = (Host, Slot);

/// The request's parts and its JSON body (empty and unreadable bodies are `null`).
async fn parts_and_payload(request: Request) -> (axum::http::request::Parts, Value) {
    let (parts, body) = request.into_parts();
    let payload = match axum::body::to_bytes(body, 64 * 1024).await {
        Ok(b) => serde_json::from_slice(&b).unwrap_or(Value::Null),
        Err(_) => Value::Null,
    };
    (parts, payload)
}

/// A router change that failed answers 409 with the sentence; one that worked is audited and answers the new snapshot.
async fn router_done(host: &Host, parts: &axum::http::request::Parts, s: &Service, what: &str, err: &str) -> Response {
    if !err.is_empty() {
        return bad(err, if err == NOT_SAVED { StatusCode::INTERNAL_SERVER_ERROR } else { StatusCode::CONFLICT });
    }
    host.note(parts, "ndi.router", what, "", None).await;
    Json(s.snapshot_full().await).into_response()
}

fn router_of(slot: &Slot) -> Result<(Arc<Service>, crate::router::Router), Response> {
    let s = svc(slot)?;
    match s.router() {
        Some(r) => Ok((s, r)),
        None => Err(bad("NDI routing is not available right now.", StatusCode::SERVICE_UNAVAILABLE)),
    }
}

async fn router_add(State((host, slot)): State<Ctx>, request: Request) -> Response {
    let (parts, p) = parts_and_payload(request).await;
    let (s, r) = match router_of(&slot) {
        Ok(x) => x,
        Err(e) => return e,
    };
    let err = r.add_output(p["name"].as_str().unwrap_or("")).await.err().unwrap_or_default();
    router_done(&host, &parts, &s, "Added a routed NDI output", &err).await
}

async fn router_remove(State((host, slot)): State<Ctx>, Path(oid): Path<String>, request: Request) -> Response {
    let (parts, _) = parts_and_payload(request).await;
    let (s, r) = match router_of(&slot) {
        Ok(x) => x,
        Err(e) => return e,
    };
    let err = r.remove_output(&oid).await;
    router_done(&host, &parts, &s, "Removed a routed NDI output", err).await
}

async fn router_route(State((host, slot)): State<Ctx>, Path(oid): Path<String>, request: Request) -> Response {
    let (parts, p) = parts_and_payload(request).await;
    let (s, r) = match router_of(&slot) {
        Ok(x) => x,
        Err(e) => return e,
    };
    let src = match p.get("source") {
        None => "",
        Some(Value::String(t)) => t.as_str(),
        Some(_) => return bad("A source is a name, or empty for none.", StatusCode::BAD_REQUEST),
    };
    let err = r.route(&oid, src).await;
    router_done(&host, &parts, &s, "Routed an NDI output", &err).await
}

async fn router_audio(State((host, slot)): State<Ctx>, Path(oid): Path<String>, request: Request) -> Response {
    let (parts, p) = parts_and_payload(request).await;
    let (s, r) = match router_of(&slot) {
        Ok(x) => x,
        Err(e) => return e,
    };
    let src = match p.get("source") {
        None => "",
        Some(Value::String(t)) => t.as_str(),
        Some(_) => return bad("A source is a name, or empty for the picture's own sound.", StatusCode::BAD_REQUEST),
    };
    let err = r.set_audio(&oid, src).await;
    router_done(&host, &parts, &s, "Set the sound of an NDI output", &err).await
}

async fn salvo_save(State((host, slot)): State<Ctx>, request: Request) -> Response {
    let (parts, p) = parts_and_payload(request).await;
    let (s, r) = match router_of(&slot) {
        Ok(x) => x,
        Err(e) => return e,
    };
    let err = r.save_salvo(p["name"].as_str().unwrap_or(""), p["id"].as_str().unwrap_or("")).await.err().unwrap_or_default();
    router_done(&host, &parts, &s, "Saved an NDI preset", &err).await
}

async fn salvo_delete(State((host, slot)): State<Ctx>, Path(sid): Path<String>, request: Request) -> Response {
    let (parts, _) = parts_and_payload(request).await;
    let (s, r) = match router_of(&slot) {
        Ok(x) => x,
        Err(e) => return e,
    };
    let err = if r.delete_salvo(&sid).await { "" } else { "That preset does not exist." };
    router_done(&host, &parts, &s, "Deleted an NDI preset", err).await
}

async fn salvo_take(State((host, slot)): State<Ctx>, Path(sid): Path<String>, request: Request) -> Response {
    let (parts, _) = parts_and_payload(request).await;
    let (s, r) = match router_of(&slot) {
        Ok(x) => x,
        Err(e) => return e,
    };
    let err = r.take(&sid).await;
    router_done(&host, &parts, &s, "Took an NDI preset", &err).await
}

/// Which page outputs are on, and their size and frame rate.
async fn admin_outputs(State((host, slot)): State<Ctx>, request: Request) -> Response {
    let (parts, p) = parts_and_payload(request).await;
    let Ok(s) = svc(&slot) else { return bad("NDI is not available right now", StatusCode::SERVICE_UNAVAILABLE) };
    let cur = s.settings();
    let max = crate::outputs::MAX_ON;
    let too_many = || bad(&format!("Switch on at most {max} outputs."), StatusCode::BAD_REQUEST);
    let on: Vec<String> = match p.get("on") {
        None => cur["out_on"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_owned)).collect(),
        Some(Value::Array(a)) if a.iter().all(Value::is_string) => a.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect(),
        Some(_) => return too_many(),
    };
    let known: Vec<String> = s.page_defs().iter().filter_map(|d| d["id"].as_str().map(str::to_owned)).collect();
    let saved: Vec<String> = cur["out_on"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_owned)).collect();
    // A saved output whose page is not offered just now (its module is off) stays on; the page cannot send it.
    let mut on = on;
    for id in &saved {
        if !known.contains(id) && !on.contains(id) {
            on.push(id.clone());
        }
    }
    let mut uniq = on.clone();
    uniq.sort();
    uniq.dedup();
    if uniq.len() > max {
        return too_many();
    }
    if on.iter().any(|v| !known.contains(v) && !saved.contains(v)) {
        return bad("One of those outputs does not exist.", StatusCode::BAD_REQUEST);
    }
    let size = match p.get("size") {
        None => cur["out_size"].clone(),
        Some(v) if v.as_str().is_some_and(|x| crate::outputs::SIZES.iter().any(|(n, _, _)| *n == x)) => v.clone(),
        Some(_) => return bad("The size is 1280x720 or 1920x1080.", StatusCode::BAD_REQUEST),
    };
    let fps = match p.get("fps") {
        None => cur["out_fps"].clone(),
        Some(v) if v.as_i64().is_some_and(|f| (5..=30).contains(&f)) && v.is_i64() => v.clone(),
        Some(_) => return bad("Frames per second is a whole number from 5 to 30.", StatusCode::BAD_REQUEST),
    };
    let mut changes = serde_json::Map::new();
    for (sent, key, value) in [("on", "out_on", json!(on)), ("size", "out_size", size), ("fps", "out_fps", fps)] {
        if p.get(sent).is_some() {
            changes.insert(key.to_owned(), value);
        }
    }
    if s.save_settings(&Value::Object(changes)).is_err() {
        return not_saved();
    }
    host.note(&parts, "ndi.outputs", "Changed which pages Relay sends as NDI", "", None).await;
    if s.running() {
        s.sync_pages().await;
    }
    Json(s.snapshot_full().await).into_response()
}

const TESTS_BAD_NAME: &str = "Give each test source its own name (letters, numbers, spaces), and use a size from the list.";

/// The test sources (a list; one without an id is new) and which are on.
async fn admin_tests(State((host, slot)): State<Ctx>, request: Request) -> Response {
    let (parts, p) = parts_and_payload(request).await;
    let Ok(s) = svc(&slot) else { return bad("NDI is not available right now", StatusCode::SERVICE_UNAVAILABLE) };
    let cur = s.settings();
    let raw = p.get("tests").cloned().unwrap_or_else(|| cur["tests"].clone());
    let Some(list) = raw.as_array().filter(|a| a.iter().all(Value::is_object)) else { return bad("The test sources are a list.", StatusCode::BAD_REQUEST) };
    let max = crate::settings::MAX_TESTS;
    if list.len() > max {
        return bad(&format!("Keep at most {max} test sources."), StatusCode::BAD_REQUEST);
    }
    let tests: Vec<Value> = list
        .iter()
        .map(|t| {
            let mut t = t.clone();
            if t["id"].as_str().is_none_or(str::is_empty) {
                t["id"] = json!(crate::settings::new_id());
            }
            t
        })
        .collect();
    let clean = crate::settings::clean_tests(Some(&json!(tests)));
    let clean_list = clean.as_array().cloned().unwrap_or_default();
    if clean_list.len() != tests.len() {
        return bad(TESTS_BAD_NAME, StatusCode::BAD_REQUEST);
    }
    let ids: Vec<&str> = clean_list.iter().filter_map(|t| t["id"].as_str()).collect();
    let max_on = crate::settings::MAX_TEST_ON;
    let on: Vec<String> = match p.get("on") {
        None => cur["tests_on"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_owned)).collect(),
        Some(Value::Array(a)) if a.iter().all(Value::is_string) => a.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect(),
        Some(_) => return bad(&format!("Switch on at most {max_on} test sources at once."), StatusCode::BAD_REQUEST),
    };
    let mut uniq = on.clone();
    uniq.sort();
    uniq.dedup();
    if on.iter().any(|v| !ids.contains(&v.as_str())) || uniq.len() > max_on {
        return bad(&format!("Switch on at most {max_on} test sources at once."), StatusCode::BAD_REQUEST);
    }
    let taken: Vec<String> = s.page_defs().iter().map(|d| crate::router::ndi_name(d["name"].as_str().unwrap_or("")).to_lowercase()).collect();
    if clean_list.iter().any(|t| taken.contains(&crate::testpatterns::test_ndi_name(t).to_lowercase())) {
        return bad("A page output already has that name.", StatusCode::BAD_REQUEST);
    }
    let mut changes = serde_json::Map::new();
    for (sent, key, value) in [("tests", "tests", clean), ("on", "tests_on", json!(on))] {
        if p.get(sent).is_some() {
            changes.insert(key.to_owned(), value);
        }
    }
    if s.save_settings(&Value::Object(changes)).is_err() {
        return not_saved();
    }
    // Only once the list without them is written: a removed source's picture goes with it.
    for gone in cur["tests"].as_array().into_iter().flatten().filter_map(|t| t["id"].as_str()).filter(|i| !ids.contains(i)) {
        s.forget_test(gone);
    }
    host.note(&parts, "ndi.tests", "Changed the NDI test patterns", "", None).await;
    if s.running() {
        let s2 = Arc::clone(&s);
        let _ = tokio::task::spawn_blocking(move || s2.sync_tests()).await;
    }
    Json(s.snapshot_full().await).into_response()
}

/// The picture a test source of the "Your own picture" kind shows: the PNG is the request body.
async fn admin_test_image(State((host, slot)): State<Ctx>, Path(tid): Path<String>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let Ok(s) = svc(&slot) else { return bad("NDI is not available right now", StatusCode::SERVICE_UNAVAILABLE) };
    if !s.settings()["tests"].as_array().into_iter().flatten().any(|t| t["id"] == tid.as_str()) {
        return bad("That test source does not exist.", StatusCode::NOT_FOUND);
    }
    let Ok(raw) = axum::body::to_bytes(body, crate::testpatterns::MAX_IMAGE + 1024).await else { return bad("That picture is over 5 MB.", StatusCode::BAD_REQUEST) };
    let raw = raw.to_vec();
    let why = {
        let raw = raw.clone();
        tokio::task::spawn_blocking(move || crate::testpatterns::check_image(&raw)).await.unwrap_or("That PNG could not be read.")
    };
    if !why.is_empty() {
        return bad(why, StatusCode::BAD_REQUEST);
    }
    let path = s.test_image_path(&tid);
    if let Some(dir) = path.parent() {
        let _ = tokio::fs::create_dir_all(dir).await;
    }
    if tokio::fs::write(&path, &raw).await.is_err() {
        return bad("The picture could not be saved.", StatusCode::INTERNAL_SERVER_ERROR);
    }
    host.note(&parts, "ndi.tests", "Uploaded a picture for an NDI test pattern", &tid, None).await;
    if s.running() {
        // Draw it again: the running source loaded the old picture when it started.
        let (s2, t2) = (Arc::clone(&s), tid.clone());
        let _ = tokio::task::spawn_blocking(move || s2.restart_test(&t2)).await;
    }
    Json(s.snapshot_full().await).into_response()
}

const VIEW_NAMES: [(&str, &str); 4] = [("view_fps", "Frames per second"), ("view_quality", "Picture quality"), ("view_width", "The widest picture"), ("view_max", "Sources watched at once")];

/// The search settings, the viewer's limits and the watch list. Only the keys sent change; the answer is the new snapshot.
async fn admin_settings(State((host, slot)): State<Ctx>, request: Request) -> Response {
    let (parts, p) = parts_and_payload(request).await;
    let Ok(s) = svc(&slot) else { return bad("NDI is not available right now", StatusCode::SERVICE_UNAVAILABLE) };
    let Some(payload) = p.as_object() else { return bad("That request is not valid.", StatusCode::UNPROCESSABLE_ENTITY) };
    let cur = s.settings();
    let ok_list = |k: &str, f: &dyn Fn(&Value) -> bool| payload.get(k).or(Some(&cur[k])).and_then(Value::as_array).is_some_and(|a| a.iter().all(f));
    if !ok_list("extra_ips", &|v| !crate::settings::clean_ip(v).is_empty()) {
        return bad("Extra addresses must be IP addresses, like 192.168.20.5.", StatusCode::BAD_REQUEST);
    }
    if !ok_list("servers", &|v| !crate::settings::clean_server(v).is_empty()) {
        return bad("A discovery server is an address like 192.168.1.20 or 192.168.1.20:5959.", StatusCode::BAD_REQUEST);
    }
    if payload.get("mdns").is_some_and(|v| !v.is_boolean()) {
        return bad("Multicast DNS is on or off.", StatusCode::BAD_REQUEST);
    }
    for (key, lo, hi, _) in crate::settings::VIEW_LIMITS {
        if payload.get(key).is_some_and(|v| !v.as_i64().is_some_and(|n| (lo..=hi).contains(&n))) {
            let name = VIEW_NAMES.iter().find(|(k, _)| *k == key).map_or(key, |(_, n)| *n);
            return bad(&format!("{name} is a whole number from {lo} to {hi}."), StatusCode::BAD_REQUEST);
        }
    }
    if payload.get("view_bandwidth").is_some_and(|v| !matches!(v.as_str(), Some("high" | "low"))) {
        return bad("Picture detail is high or low.", StatusCode::BAD_REQUEST);
    }
    if let Some(t) = payload.get("tally") {
        if !t.as_object().is_some_and(|o| o.values().all(|n| n.is_i64() && (1..=999).contains(&n.as_i64().unwrap_or(0)))) {
            return bad("A camera number is a whole number from 1 to 999.", StatusCode::BAD_REQUEST);
        }
    }
    if payload.get("multiviews").is_some_and(|v| !v.is_array()) {
        return bad("Multiviews are a list.", StatusCode::BAD_REQUEST);
    }
    let mut changes = payload.clone();
    if let Some(w) = payload.get("watch") {
        let (lo, hi) = (3, 300);
        let flags = ["on", "auto", "sound"];
        let Some(w) = w.as_object().filter(|w| flags.iter().all(|k| w.get(*k).is_none_or(Value::is_boolean))) else { return bad("Watching a source is on or off.", StatusCode::BAD_REQUEST) };
        if w.get("hold").is_some_and(|h| !h.as_i64().is_some_and(|h| (lo..=hi).contains(&h)) || !h.is_i64()) {
            return bad(&format!("The hold time is a whole number of seconds from {lo} to {hi}."), StatusCode::BAD_REQUEST);
        }
        let max = crate::settings::MAX_WATCH_SOURCES;
        if w.get("sources").is_some_and(|l| !l.as_array().is_some_and(|a| a.len() <= max && a.iter().all(Value::is_string))) {
            return bad(&format!("Watch at most {max} sources, by name."), StatusCode::BAD_REQUEST);
        }
        if let Some(sc) = w.get("schedule") {
            match sc.as_str() {
                Some(name) if name.is_empty() || s.schedule_exists(name) => {}
                _ => return bad("That schedule does not exist.", StatusCode::BAD_REQUEST),
            }
        }
        let mut merged = cur["watch"].as_object().cloned().unwrap_or_default();
        merged.extend(w.clone());
        changes.insert("watch".into(), Value::Object(merged));
    }
    let keys = ["servers", "mdns", "extra_ips", "groups", "interval", "tally", "multiviews", "watch", "view_bandwidth", "view_fps", "view_quality", "view_width", "view_max"];
    let mut merged = cur.as_object().cloned().unwrap_or_default();
    merged.extend(changes.into_iter().filter(|(k, _)| keys.contains(&k.as_str())));
    let new = crate::settings::clean_settings(&Value::Object(merged));
    let empty = |k: &str| new[k].as_array().is_none_or(Vec::is_empty);
    if new["mdns"] == false && empty("servers") && empty("extra_ips") {
        return bad("With multicast DNS off, add a discovery server or an extra address, or nothing can be found.", StatusCode::BAD_REQUEST);
    }
    // Only what was sent is written, so a save of something else made meanwhile stays. The watch settings are merged where they are saved.
    let sent: serde_json::Map<String, Value> = payload.iter().filter(|(k, _)| keys.contains(&k.as_str())).map(|(k, v)| (k.clone(), if k == "watch" { v.clone() } else { new[k].clone() })).collect();
    if s.save_settings(&Value::Object(sent)).is_err() {
        return not_saved();
    }
    host.note(&parts, "ndi.settings", "Changed the NDI search settings", "", None).await;
    if s.running() {
        s.scan().await;
    }
    Json(s.snapshot_full().await).into_response()
}

/// The booth's NDI Bridge machines (a name, Host or Join, address and port). Relay only lists and checks them.
async fn admin_bridge(State((host, slot)): State<Ctx>, request: Request) -> Response {
    let (parts, p) = parts_and_payload(request).await;
    let Ok(s) = svc(&slot) else { return bad("NDI is not available right now", StatusCode::SERVICE_UNAVAILABLE) };
    let max = crate::settings::MAX_MACHINES;
    let Some(raw) = p.get("machines").and_then(Value::as_array).filter(|a| a.len() <= max) else { return bad(&format!("Keep at most {max} Bridge machines."), StatusCode::BAD_REQUEST) };
    let clean = crate::settings::clean_machines(Some(&json!(raw)));
    if clean.as_array().map_or(0, Vec::len) != raw.len() {
        return bad("Give each machine its own name and an address like 203.0.113.5 or bridge.example.org, with a port from 1 to 65535.", StatusCode::BAD_REQUEST);
    }
    if s.save_settings(&json!({"bridge": clean})).is_err() {
        return not_saved();
    }
    host.note(&parts, "ndi.bridge", "Changed the NDI Bridge machines", "", None).await;
    if s.running() {
        s.check_bridge().await;
    }
    Json(s.snapshot_full().await).into_response()
}

fn page_missing(text: &str) -> Response {
    (StatusCode::NOT_FOUND, [(header::CACHE_CONTROL, "no-store")], text.to_owned()).into_response()
}

/// `/ndi/view/<source>`: one source in the browser. Signed-out visitors get the sign-in; a role without `ndi.view` is refused.
async fn view_page(State((host, slot)): State<Ctx>, Path(source): Path<String>, request: Request) -> Response {
    let (parts, _) = request.into_parts();
    let Some(pages) = host.using::<PagesCap>(PAGES) else { return bad("The pages are not available.", StatusCode::SERVICE_UNAVAILABLE) };
    if let Err(r) = pages.0.gate(&parts, "ndi.view").await {
        return r;
    }
    let Ok(s) = svc(&slot) else { return page_missing("That NDI source is not available.") };
    let src = s.sources().into_iter().find(|x| x["name"] == source.as_str() && x["online"] == true).filter(|_| s.running());
    let Some(src) = src else { return page_missing("That NDI source is not available.") };
    let title = if src["source"].as_str().is_some_and(|t| !t.is_empty()) { src["source"].clone() } else { src["name"].clone() };
    let camera = s.settings()["tally"][&source].as_i64().unwrap_or(0);
    pages.0.render("ndi/view.html", &json!({"data": {"source": source, "title": title, "machine": src["machine"], "camera": camera}}), 200)
}

/// `/ndi/multiview/<id>`: a saved multiview in the browser.
async fn multiview_page(State((host, slot)): State<Ctx>, Path(mid): Path<String>, request: Request) -> Response {
    let (parts, _) = request.into_parts();
    let Some(pages) = host.using::<PagesCap>(PAGES) else { return bad("The pages are not available.", StatusCode::SERVICE_UNAVAILABLE) };
    if let Err(r) = pages.0.gate(&parts, "ndi.view").await {
        return r;
    }
    let mv = svc(&slot).ok().filter(|s| s.running()).and_then(|s| s.multiview(&mid));
    let Some(mv) = mv else { return page_missing("That multiview is not available.") };
    pages.0.render("ndi/multiview.html", &json!({"data": {"id": mv["id"], "title": mv["name"]}}), 200)
}

/// One of the few places to listen, given back when dropped.
struct ListenerSlot(Arc<Service>);

impl Drop for ListenerSlot {
    fn drop(&mut self) {
        self.0.give_listener();
    }
}

#[derive(serde::Deserialize)]
struct ListenQuery {
    #[serde(default)]
    ch: String,
}

/// The source's sound as endless 16-bit stereo PCM (little endian) for a browser to play; `ch=1,2` picks channels (counted from 1; none means
/// all). The sample rate is in the `X-Rate` header and the source's channel count in `X-Channels`.
async fn listen(State(slot): State<Slot>, Path(source): Path<String>, Query(q): Query<ListenQuery>) -> Response {
    let Ok(s) = svc(&slot) else { return error(StatusCode::NOT_FOUND, "That NDI source is not available.") };
    if !s.running() || !s.known(&source) {
        return error(StatusCode::NOT_FOUND, "That NDI source is not available.");
    }
    let Some(pick) = crate::listen::parse_channels(&q.ch) else { return error(StatusCode::BAD_REQUEST, "Channels are numbers from 1, like 1,2.") };
    if !s.take_listener() {
        return error(StatusCode::SERVICE_UNAVAILABLE, &format!("At most {} people can listen at once. Try again later.", crate::listen::MAX_LISTENERS));
    }
    // Given back however this ends, including a browser that leaves while the first sound is awaited.
    let slot_held = ListenerSlot(Arc::clone(&s));
    let (s3, name) = (Arc::clone(&s), source.clone());
    let stream = tokio::task::spawn_blocking(move || s3.open_listen_stream(&name, pick)).await.ok().flatten();
    let first = match &stream {
        Some(st) => st.next(crate::listen::FIRST_WAIT).await,
        None => None,
    };
    let (Some(stream), Some(first)) = (stream, first) else {
        return error(StatusCode::NOT_FOUND, "That source is not sending any sound.");
    };
    let (rate, channels) = (first.0, first.1);
    let (tx, rx) = mpsc::channel::<Result<Bytes, std::convert::Infallible>>(4);
    tokio::spawn(async move {
        let _slot_held = slot_held;
        let mut next = Some(first);
        while let Some((_, _, data)) = next.take() {
            if tx.send(Ok(Bytes::from(data))).await.is_err() {
                break;
            }
            next = tokio::select! {
                () = tx.closed() => None,
                next = stream.next(crate::listen::IDLE_WAIT) => next,
            };
        }
        drop(tokio::task::spawn_blocking(move || stream.close()));
    });
    (
        [
            (header::CONTENT_TYPE, "application/octet-stream".to_owned()),
            (header::CACHE_CONTROL, "no-store".to_owned()),
            (header::HeaderName::from_static("x-rate"), rate.to_string()),
            (header::HeaderName::from_static("x-channels"), channels.to_string()),
            (header::HeaderName::from_static("x-accel-buffering"), "no".to_owned()),
        ],
        Body::from_stream(ReceiverStream::new(rx)),
    )
        .into_response()
}

pub fn router(host: Host, slot: Slot) -> Router {
    Router::new()
        .route("/api/admin/ndi", gate(&host, "ndi.view", get(snapshot)))
        .route("/api/admin/ndi/scan", gate(&host, "ndi.manage", post(scan)))
        .route("/ndi/stream/{*source}", gate(&host, "ndi.view", get(stream)))
        .route("/ndi/multiview/{mid}/stream", gate(&host, "ndi.view", get(multiview_stream)))
        .route("/ndi/listen/{*source}", gate(&host, "ndi.view", get(listen)))
        .route("/ndi/level/{*source}", gate(&host, "ndi.view", get(level)))
        .route("/api/admin/ndi/analysis/open", gate(&host, "ndi.view", post(analysis_open)))
        .route("/api/admin/ndi/analysis", gate(&host, "ndi.view", get(analysis_read).delete(analysis_close)))
        .route("/api/admin/ndi/analysis/reset", gate(&host, "ndi.view", post(analysis_reset)))
        .route("/api/admin/ndi/analysis/record/stop", gate(&host, "ndi.manage", post(analysis_record_stop)))
        .route("/api/admin/ndi/analysis/recording", gate(&host, "ndi.view", get(analysis_download)))
        .route("/panel-video/{n}", get(panel_stream))
        .with_state(std::sync::Arc::clone(&slot))
        .merge(
            Router::new()
                .route("/ndi/view/{*source}", get(view_page))
                .route("/ndi/multiview/{mid}", get(multiview_page))
                .route("/api/admin/ndi/settings", gate(&host, "ndi.manage", axum::routing::put(admin_settings)))
                .route("/api/admin/ndi/panel-video", gate(&host, "ndi.manage", axum::routing::put(admin_panel_video)))
                .route("/api/admin/ndi/bridge", gate(&host, "ndi.manage", axum::routing::put(admin_bridge)))
                .route("/api/admin/ndi/outputs", gate(&host, "ndi.manage", axum::routing::put(admin_outputs)))
                .route("/api/admin/ndi/tests", gate(&host, "ndi.manage", axum::routing::put(admin_tests)))
                .route("/api/admin/ndi/tests/{tid}/image", gate(&host, "ndi.manage", axum::routing::put(admin_test_image)))
                .route("/api/admin/ndi/router/outputs", gate(&host, "ndi.manage", post(router_add)))
                .route("/api/admin/ndi/router/outputs/{oid}", gate(&host, "ndi.manage", axum::routing::delete(router_remove)))
                .route("/api/admin/ndi/router/outputs/{oid}/source", gate(&host, "ndi.manage", axum::routing::put(router_route)))
                .route("/api/admin/ndi/router/outputs/{oid}/audio", gate(&host, "ndi.manage", axum::routing::put(router_audio)))
                .route("/api/admin/ndi/router/salvos", gate(&host, "ndi.manage", post(salvo_save)))
                .route("/api/admin/ndi/router/salvos/{sid}", gate(&host, "ndi.manage", axum::routing::delete(salvo_delete)))
                .route("/api/admin/ndi/router/salvos/{sid}/take", gate(&host, "ndi.manage", post(salvo_take)))
                .with_state((host.clone(), std::sync::Arc::clone(&slot))),
        )
        .merge(Router::new().route("/api/admin/ndi/analysis/record", gate(&host, "ndi.manage", post(analysis_record))).with_state((host.clone(), slot)))
}
