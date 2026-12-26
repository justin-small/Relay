//! The viewer pages, the broadcast overlays and `/healthz` (#767): `app/main.py`'s `/`, `/transcription`, `/translation`, `/both`,
//! `/present`, `/screen`, `/status`, `/tally`, `/alert`, `/overlay`, `/overlay/{oid}`, `/api/admin/overlays*` and `/healthz`, with
//! the rules of `relay_show::overlays`. They are mounted beside the Rust captions, which say what is live; `/alert` only with the
//! Rust alerts too.


use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::Arc;

use axum::extract::{Path, RawQuery, Request, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, put};
use axum::{Json, Router};
use relay_core::caps::{ScreenPage, SCREEN_PAGE_PREFIX};
use relay_core::languages;
use relay_show::overlays;
use serde_json::{json, Map, Value};

use crate::accounts::{detail, Accounts};
use crate::captions::{change_settings, guard, Api, Ext};
use crate::schedules_routes::body_of;

/// The feeds a module offers that a page here shows in place of, or beside, the captions.
const RUNDOWN_STREAM: &str = "rundown";
const LYRICS_STREAM: &str = "lyrics";
const FEEDS: [&str; 3] = ["transcription", "translation", "both"];

/// What the pages need beyond the captions.
pub struct Viewer {
    pub api: Api,
    /// The Rust alerts, when they are served here: `/alert` is mounted only with them.
    pub alerts: Option<crate::show::Api>,
    /// The panel port that really opened, for sending a phone on the viewer port to the sign-in.
    pub admin_port: Arc<AtomicU16>,
}

type Ctx = Arc<Viewer>;

/// The query as Starlette's `query_params.get` reads it: the last value of a repeated name.
fn query_of(raw: Option<&str>) -> BTreeMap<String, String> {
    serde_urlencoded::from_str::<Vec<(String, String)>>(raw.unwrap_or_default()).unwrap_or_default().into_iter().collect()
}

fn said_yes(q: &BTreeMap<String, String>, key: &str) -> bool {
    matches!(q.get(key).map(String::as_str), Some("1" | "true" | "yes"))
}

fn get_str<'a>(q: &'a BTreeMap<String, String>, key: &str) -> &'a str {
    q.get(key).map_or("", String::as_str)
}

/// The panel is only ever served over TLS, so a plain request came in on the viewer port.
fn on_admin_port(conn: &Ext) -> bool {
    conn.as_ref().is_some_and(|c| c.0.secure)
}

fn source_of(cfg: &Value) -> &'static languages::Language {
    // One source language today; config.json is cleaned to it.
    let _ = cfg;
    &languages::SOURCE
}

fn viewer_ctx(v: &Viewer, q: &BTreeMap<String, String>) -> Map<String, Value> {
    let cfg = v.api.settings.get_value();
    let src = source_of(&cfg);
    let ctx = json!({
        "font_px": cfg["default_font_px"],
        "source_language": src.name,
        "source_label": src.label,
        "source_iso": src.iso,
        "present": said_yes(q, "present"),
    });
    ctx.as_object().cloned().unwrap_or_default()
}

fn render(v: &Viewer, template: &str, mut ctx: Map<String, Value>, extra: Value) -> Response {
    if let Value::Object(more) = extra {
        ctx.extend(more);
    }
    let mut resp = Accounts::render_page(&v.api.acc, template, Value::Object(ctx), 200);
    // Viewer pages are the browser's to cache as Python lets it: only a signed-in page is marked not to be kept.
    resp.headers_mut().remove(header::CACHE_CONTROL);
    resp
}

/// The first language being translated now in `building` (`""`: the first), for a screen nobody picks a language on.
fn first_live(v: &Viewer, building: &str) -> String {
    let other = v.api.campus.others().into_iter().find(|s| s.building == building);
    let captions = other.as_ref().map_or(&v.api.captions, |s| &s.captions);
    captions.live_targets().first().and_then(|t| t["target"].as_str()).unwrap_or("").to_owned()
}

fn iso_of(target: &str) -> &'static str {
    languages::target(target).map_or("", |l| l.iso)
}

fn offers(v: &Viewer, stream: &str) -> bool {
    v.api.registry.as_ref().is_some_and(|r| r.offers_stream(stream))
}

async fn index(State(v): State<Ctx>, conn: Ext, RawQuery(raw): RawQuery) -> Response {
    let q = query_of(raw.as_deref());
    // The links keep the building the visitor's link or QR code named (#1025).
    let building = get_str(&q, "building");
    let keep = if building.is_empty() { String::new() } else { format!("?{}", serde_urlencoded::to_string([("building", building)]).unwrap_or_default()) };
    render(&v, "index.html", viewer_ctx(&v, &q), json!({"show_admin": on_admin_port(&conn), "building_query": keep}))
}

fn feed_page(v: &Viewer, raw: Option<&str>, mode: &str) -> Response {
    let q = query_of(raw);
    render(v, "viewer.html", viewer_ctx(v, &q), json!({"mode": mode}))
}

async fn transcription(State(v): State<Ctx>, RawQuery(raw): RawQuery) -> Response {
    feed_page(&v, raw.as_deref(), "transcription")
}

async fn translation(State(v): State<Ctx>, RawQuery(raw): RawQuery) -> Response {
    feed_page(&v, raw.as_deref(), "translation")
}

async fn both(State(v): State<Ctx>, RawQuery(raw): RawQuery) -> Response {
    feed_page(&v, raw.as_deref(), "both")
}

async fn present(State(v): State<Ctx>, RawQuery(raw): RawQuery) -> Response {
    let q = query_of(raw.as_deref());
    let mode = FEEDS.into_iter().find(|f| get_str(&q, "mode") == *f).unwrap_or("translation");
    render(&v, "viewer.html", viewer_ctx(&v, &q), json!({"mode": mode, "present": true}))
}

async fn screen(State(v): State<Ctx>, RawQuery(raw): RawQuery) -> Response {
    let q = query_of(raw.as_deref());
    // A page a switched-on module serves on /screen (?lighting=<page>), chosen by its query parameter.
    if let Some(host) = &v.api.host {
        let mut pages = host.using_all::<ScreenPage>(SCREEN_PAGE_PREFIX);
        pages.sort_by(|a, b| a.0.cmp(&b.0));
        if let Some((_, page)) = pages.iter().find(|(name, _)| !get_str(&q, name).is_empty()) {
            let to = format!("{}?{}", page.0, raw.as_deref().unwrap_or_default());
            return (StatusCode::TEMPORARY_REDIRECT, [(header::LOCATION, to)]).into_response();
        }
    }
    let view = get_str(&q, "rundown");
    if matches!(view, "full" | "side" | "micboard") && offers(&v, RUNDOWN_STREAM) {
        return rundown(&v, &q, view);
    }
    let stream = FEEDS.into_iter().find(|f| get_str(&q, "stream") == *f).unwrap_or("translation");
    let mut lang = get_str(&q, "lang").to_uppercase();
    // A language the server fills in is only where the screen starts: the page follows the live set, unlike a chosen one.
    let lang_auto = !languages::is_target(&lang);
    if lang_auto {
        lang = first_live(&v, get_str(&q, "building"));
    }
    let number = |key: &str| q.get(key).and_then(|s| s.trim().parse::<i64>().ok());
    let lines = number("lines").unwrap_or(3).max(1);
    let font = if get_str(&q, "font").is_empty() { None } else { number("font").map(|f| f.max(8)) };
    let align = if get_str(&q, "align") == "center" { "center" } else { "bottom" };
    let mut extra = json!({
        "mode": stream,
        "screen": true,
        "screen_lang": lang,
        "screen_lang_auto": lang_auto,
        "screen_iso": iso_of(&lang),
        "screen_lines": lines,
        "screen_align": align,
        "screen_font": font,
        "screen_alert": relay_show::alerts::clean_name_str(get_str(&q, "alert")),
        "lyrics_for": if said_yes(&q, "lyrics") && offers(&v, LYRICS_STREAM) { "screen" } else { "" },
    });
    if let Some(px) = font {
        extra["font_px"] = json!(px);
    }
    shown_on_own_ports(render(&v, "viewer.html", viewer_ctx(&v, &q), extra))
}

/// A signage screen shows `/screen` in a frame, from a page on another of Relay's ports: tell the hardening layer to allow that.
fn shown_on_own_ports(mut resp: Response) -> Response {
    resp.headers_mut().insert("x-relay-framed-by", header::HeaderValue::from_static("own-ports"));
    resp
}

/// `/screen?rundown=...`: the production team's board. The side view shows this same `/screen`'s captions in a frame.
fn rundown(v: &Viewer, q: &BTreeMap<String, String>, view: &str) -> Response {
    let pick = |key: &str, allowed: [&str; 2]| allowed.into_iter().find(|a| get_str(q, key) == *a).unwrap_or(allowed[0]).to_owned();
    let digits = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
    let captions: Vec<(&String, &String)> = q.iter().filter(|(k, _)| !matches!(k.as_str(), "rundown" | "layout" | "cards" | "team" | "time" | "type")).collect();
    let time = get_str(q, "time");
    let kind = get_str(q, "type");
    let extra = json!({
        "rundown_view": view,
        "rundown_layout": pick("layout", ["fit", "compact"]),
        "rundown_cards": pick("cards", ["person", "position"]),
        "rundown_team": get_str(q, "team").chars().take(80).collect::<String>(),
        "rundown_time": if digits(time) && time.len() == 4 { time } else { "" },
        "rundown_type": if digits(kind) { kind } else { "" },
        "rundown_captions": if view == "side" { format!("/screen?{}", serde_urlencoded::to_string(&captions).unwrap_or_default()) } else { String::new() },
    });
    shown_on_own_ports(render(v, "rundown.html", viewer_ctx(v, q), extra))
}

async fn status_page(State(v): State<Ctx>, RawQuery(raw): RawQuery) -> Response {
    let q = query_of(raw.as_deref());
    render(&v, "status.html", viewer_ctx(&v, &q), json!({}))
}

async fn tally_page(State(v): State<Ctx>, RawQuery(raw): RawQuery) -> Response {
    let q = query_of(raw.as_deref());
    let view = ["camera", "operator", "board"].into_iter().find(|view| get_str(&q, "view") == *view).unwrap_or("camera");
    let camera = q.get("camera").map_or(0, |c| c.trim().parse::<i64>().unwrap_or(0)).clamp(0, 999);
    render(&v, "tally.html", viewer_ctx(&v, &q), json!({"view": view, "camera": camera}))
}

/// One caption feed on an overlay: a translation into `target`, or the original speech when `stream` is transcription.
fn overlay_feed(v: &Viewer, stream: &str, target: &str) -> Value {
    if stream == "transcription" {
        let src = source_of(&v.api.settings.get_value());
        return json!({"stream": stream, "lang": src.name, "iso": src.iso, "label": overlays::native_name(src.iso).unwrap_or(src.label)});
    }
    let iso = iso_of(target);
    let label = if target.is_empty() { String::new() } else { overlays::native_name(iso).map_or_else(|| relay_captions::engine::target_label(target), str::to_owned) };
    json!({"stream": stream, "lang": target, "iso": iso, "label": label})
}

/// One overlay drawn from resolved settings.
fn overlay_page(v: &Viewer, q: &BTreeMap<String, String>, s: &Map<String, Value>) -> Response {
    let text = |k: &str| s.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
    let (mut lang, lang2, stream) = (text("lang"), text("lang2"), text("stream"));
    let lang_auto = lang.is_empty();
    if lang_auto {
        lang = first_live(v, s.get("building").and_then(Value::as_str).unwrap_or(""));
    }
    let feeds = match stream.as_str() {
        "transcription" => vec![overlay_feed(v, "transcription", "")],
        // Two stacked feeds: the first language over the second, which is the original speech unless a second translation is named.
        "both" => {
            let second = if !lang2.is_empty() && lang2 != lang { overlay_feed(v, "translation", &lang2) } else { overlay_feed(v, "transcription", "") };
            vec![overlay_feed(v, "translation", &lang), second]
        }
        _ => vec![overlay_feed(v, "translation", &lang)],
    };
    let int = |k: &str| s.get(k).and_then(Value::as_f64).unwrap_or(0.0);
    let pad = |side: &str| (int(side) * int("safe") / 100.0).round_ties_even() as i64;
    let plate = text("platec");
    let rgb: Vec<String> = [0, 2, 4].iter().map(|i| u8::from_str_radix(plate.get(*i..*i + 2).unwrap_or("00"), 16).unwrap_or(0).to_string()).collect();
    let demo = said_yes(q, "demo").then(|| {
        feeds.iter().map(|f| (f["lang"].as_str().unwrap_or("").to_owned(), json!(overlays::samples(f["iso"].as_str().unwrap_or(""))))).collect::<Map<String, Value>>()
    });
    let extra = json!({
        "mode": stream,
        "overlay": true,
        "ov": s,
        "overlay_labels": s.get("labels") == Some(&Value::Bool(true)) && feeds.len() > 1,
        "overlay_feeds": feeds,
        "overlay_lang_auto": lang_auto,
        // Title-safe inset in px on the fixed canvas, so the layout does not depend on the browser-source window's size.
        "overlay_pad_x": pad("w"),
        "overlay_pad_y": pad("h"),
        "overlay_platec": rgb.join(","),
        "overlay_demo": demo,
        "lyrics_for": if said_yes(q, "lyrics") && offers(v, LYRICS_STREAM) { "overlay" } else { "" },
    });
    render(v, "viewer.html", viewer_ctx(v, q), extra)
}

fn as_object(q: &BTreeMap<String, String>) -> Map<String, Value> {
    q.iter().map(|(k, v)| (k.clone(), json!(v))).collect()
}

async fn overlay(State(v): State<Ctx>, RawQuery(raw): RawQuery) -> Response {
    let q = query_of(raw.as_deref());
    overlay_page(&v, &q, &overlays::resolve(&as_object(&q)))
}

fn saved(api: &Api) -> Vec<Value> {
    overlays::clean_list(&api.settings.get_value()["overlays"])
}

async fn named_overlay(State(v): State<Ctx>, Path(oid): Path<String>, RawQuery(raw): RawQuery) -> Response {
    let q = query_of(raw.as_deref());
    let Some(found) = saved(&v.api).into_iter().find(|o| o["id"] == oid.as_str()) else { return detail(404, "unknown overlay") };
    let mut merged = found["settings"].as_object().cloned().unwrap_or_default();
    merged.extend(as_object(&q));
    overlay_page(&v, &q, &overlays::resolve(&merged))
}

/// What the Broadcast overlay page needs: the saved overlays and the options the builder offers.
fn frame(v: &Viewer) -> Value {
    let src = source_of(&v.api.settings.get_value());
    json!({
        "overlays": saved(&v.api),
        "defaults": overlays::defaults(),
        "presets": overlays::presets(),
        "targets": languages::target_names(src.name).into_iter().map(|t| json!({"target": t, "label": relay_captions::engine::target_label(t)})).collect::<Vec<_>>(),
        "live": v.api.captions.live_targets().iter().map(|t| t["target"].clone()).collect::<Vec<_>>(),
        "source_label": src.label,
    })
}

/// Change the saved list and answer with the page's data, `saved` naming the one just written (`change` gives its id).
async fn store(v: &Viewer, change: impl FnOnce(&mut Vec<Value>) -> Result<Option<Value>, Response> + Send + 'static) -> Response {
    let done = change_settings(&v.api.settings, move |cfg| {
        let mut items = overlays::clean_list(&cfg["overlays"]);
        let id = change(&mut items)?;
        cfg["overlays"] = Value::Array(items);
        Ok(id)
    })
    .await;
    let id = match done {
        Ok((id, _)) => id,
        Err(r) => return r,
    };
    let mut out = frame(v);
    if let Some(id) = id {
        out["saved"] = id;
    }
    Json(out).into_response()
}

fn refused(key: &str) -> Response {
    (StatusCode::BAD_REQUEST, Json(json!({"error": overlays::message(key)}))).into_response()
}

fn ids_but(items: &[Value], skip: &str) -> Vec<String> {
    items.iter().filter_map(|o| o["id"].as_str()).filter(|id| *id != skip).map(str::to_owned).collect()
}

async fn list(State(v): State<Ctx>, conn: Ext, headers: HeaderMap) -> Response {
    if let Err(r) = guard(&v.api, conn, &headers, "overlays.view").await {
        return r;
    }
    Json(frame(&v)).into_response()
}

async fn create(State(v): State<Ctx>, conn: Ext, req: Request) -> Response {
    let who = match guard(&v.api, conn, req.headers(), "overlays.manage").await {
        Ok(w) => w,
        Err(r) => return r,
    };
    let payload = match body_of(req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let answer = store(&v, move |items| {
        let new = overlays::validate(payload.as_object().unwrap_or(&Map::new()), &ids_but(items, ""), None).map_err(refused)?;
        let id = new["id"].clone();
        items.push(new);
        Ok(Some(id))
    })
    .await;
    if answer.status().is_success() {
        v.api.acc.record(&who, "overlays.create", "Added an overlay", "", None).await;
    }
    answer
}

async fn update(State(v): State<Ctx>, Path(oid): Path<String>, conn: Ext, req: Request) -> Response {
    let who = match guard(&v.api, conn, req.headers(), "overlays.manage").await {
        Ok(w) => w,
        Err(r) => return r,
    };
    let payload = match body_of(req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let target = oid.clone();
    let answer = store(&v, move |items| {
        let Some(at) = items.iter().position(|o| o["id"] == target.as_str()) else { return Err(detail(404, "unknown overlay")) };
        items[at] = overlays::validate(payload.as_object().unwrap_or(&Map::new()), &ids_but(items, &target), Some(&target)).map_err(refused)?;
        Ok(Some(items[at]["id"].clone()))
    })
    .await;
    if answer.status().is_success() {
        v.api.acc.record(&who, "overlays.change", "Changed an overlay", &oid, None).await;
    }
    answer
}

async fn remove(State(v): State<Ctx>, Path(oid): Path<String>, conn: Ext, headers: HeaderMap) -> Response {
    let who = match guard(&v.api, conn, &headers, "overlays.manage").await {
        Ok(w) => w,
        Err(r) => return r,
    };
    let target = oid.clone();
    let answer = store(&v, move |items| {
        let before = items.len();
        items.retain(|o| o["id"] != target.as_str());
        if items.len() == before {
            return Err(detail(404, "unknown overlay"));
        }
        Ok(None)
    })
    .await;
    if answer.status().is_success() {
        v.api.acc.record(&who, "overlays.delete", "Deleted an overlay", &oid, None).await;
    }
    answer
}

async fn healthz(State(v): State<Ctx>) -> Response {
    Json(json!({"ok": true, "running": v.api.captions.running()})).into_response()
}

/// The host a request named, without its port.
fn host_name(headers: &HeaderMap) -> String {
    let host = headers.get(header::HOST).and_then(|h| h.to_str().ok()).unwrap_or("");
    let name = match host.rsplit_once(':') {
        Some((name, port)) if port.chars().all(|c| c.is_ascii_digit()) => name,
        _ => host,
    };
    if name.is_empty() {
        "localhost".to_owned()
    } else {
        name.to_owned()
    }
}

/// The musicians' page. With sign-in required it is served only on the operator port, to an account holding `alerts.send`.
async fn alert_page(State(v): State<Ctx>, conn: Ext, req: Request) -> Response {
    let q = query_of(req.uri().query());
    let required = v.alerts.as_ref().is_some_and(|a| a.alerts.settings()["require_signin"] == true);
    if !required {
        return render(&v, "alert.html", viewer_ctx(&v, &q), json!({"account": null}));
    }
    if !on_admin_port(&conn) {
        let to = crate::listen::link("https", &host_name(req.headers()), v.admin_port.load(Ordering::Relaxed), "/alert");
        return (StatusCode::SEE_OTHER, [(header::LOCATION, to)]).into_response();
    }
    let (parts, _) = req.into_parts();
    match Accounts::module_gate(&v.api.acc, &parts, Some("alerts.send")).await {
        Ok(who) => {
            let mut ctx = viewer_ctx(&v, &q);
            ctx.insert("account".to_owned(), json!(who.name));
            Accounts::render_page(&v.api.acc, "alert.html", Value::Object(ctx), 200)
        }
        Err(r) => r,
    }
}

pub fn routes(viewer: Viewer) -> Router {
    let alerts = viewer.alerts.is_some();
    let router = Router::new()
        .route("/", get(index))
        .route("/transcription", get(transcription))
        .route("/translation", get(translation))
        .route("/both", get(both))
        .route("/present", get(present))
        .route("/screen", get(screen))
        .route("/status", get(status_page))
        .route("/tally", get(tally_page))
        .route("/overlay", get(overlay))
        .route("/overlay/{oid}", get(named_overlay))
        .route("/healthz", get(healthz))
        .route("/api/admin/overlays", get(list).post(create))
        .route("/api/admin/overlays/{oid}", put(update).delete(remove));
    let router = if alerts { router.route("/alert", get(alert_page)) } else { router };
    router.with_state(Arc::new(viewer))
}
