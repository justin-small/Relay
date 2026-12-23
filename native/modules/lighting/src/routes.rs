//! Lighting's routes (`routes.py`): the admin page's, and the cue page on a tablet screen (no sign-in: the link's per-page key is its whole authority).
//! Mounted by the registry, so every one answers 404 while the module is off.


use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::extract::{Path, RawQuery, Request, State};
use axum::http::request::Parts;
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use relay_core::access::Peer;
use relay_core::gate::{gate, gate_in, Buildings};
use relay_core::Host;
use serde_json::{json, Map, Value};

use crate::builder;
use crate::service::Service;
use crate::settings::{bare_of, clean_pages, clean_programs, clean_settings, is_slider, new_key, retired_of, route, runtime_programs, with_fresh_ids};
use crate::web::{error, object, object_or_empty, object_up_to, query_param};
use crate::KEY;

#[derive(Clone)]
pub struct Ctx {
    pub host: Host,
    pub service: Arc<Service>,
    pub guard: Arc<Guard>,
}

const SHOW_MAX: usize = 16 << 20;

/// The screen's limits: how many presses and how many wrong keys one client address may make in a window.
pub struct Guard {
    pub window: Duration,
    pub max_presses: usize,
    pub max_bad_keys: usize,
    presses: Mutex<HashMap<IpAddr, Vec<Instant>>>,
    bad: Mutex<HashMap<IpAddr, Vec<Instant>>>,
}

impl Default for Guard {
    fn default() -> Self {
        Self { window: Duration::from_secs(10), max_presses: 20, max_bad_keys: 8, presses: Mutex::default(), bad: Mutex::default() }
    }
}

impl Guard {
    /// True when `who` already used the window's presses; otherwise counts this one.
    fn limited(&self, who: IpAddr) -> bool {
        let now = Instant::now();
        let mut t = self.presses.lock().unwrap_or_else(PoisonError::into_inner);
        if t.len() > 2000 {
            t.retain(|_, v| v.last().is_some_and(|l| now.duration_since(*l) <= self.window));
        }
        let mut recent: Vec<Instant> = t.get(&who).into_iter().flatten().copied().filter(|a| now.duration_since(*a) < self.window).collect();
        if recent.len() >= self.max_presses {
            t.insert(who, recent);
            return true;
        }
        recent.push(now);
        t.insert(who, recent);
        false
    }

    fn locked(&self, who: IpAddr) -> bool {
        let t = self.bad.lock().unwrap_or_else(PoisonError::into_inner);
        let hits = t.get(&who).map_or(&[][..], Vec::as_slice);
        hits.len() >= self.max_bad_keys && hits.last().is_some_and(|l| l.elapsed() < self.window)
    }

    fn bad_key(&self, who: IpAddr) {
        let now = Instant::now();
        let mut t = self.bad.lock().unwrap_or_else(PoisonError::into_inner);
        let mut hits: Vec<Instant> = t.get(&who).into_iter().flatten().copied().filter(|a| now.duration_since(*a) < self.window).collect();
        let keep = self.max_bad_keys.saturating_sub(1).min(hits.len());
        hits.drain(..hits.len() - keep);
        hits.push(now);
        t.insert(who, hits);
    }

    /// Forget every count (a test's way to start a window afresh).
    pub fn reset(&self) {
        self.presses.lock().unwrap_or_else(PoisonError::into_inner).clear();
        self.bad.lock().unwrap_or_else(PoisonError::into_inner).clear();
    }
}

fn who(parts: &Parts) -> IpAddr {
    parts.extensions.get::<Peer>().map_or(IpAddr::from([0, 0, 0, 0]), |p| p.0)
}

/// What a press came to: `Err((status, sentence))`.
pub type Pressed = Result<(), (u16, String)>;

/// Press, release or set the level of one cue, once. The audit note names the page and the cue ("Lighting: Worship, Verse"); with no request, `source`
/// says where a system press came from ("... (from a ProPresenter slide tag)").
#[allow(clippy::too_many_arguments, reason = "the arguments are separate facts that do not form a type of their own")]
pub async fn do_cue(c: &Ctx, verb: &str, cue: &Value, request: Option<&Parts>, page_only: bool, level: Option<i64>, by_name: bool, source: &str) -> Pressed {
    let Some(cue_id) = cue.as_str() else { return Err((400, "Choose a cue.".to_owned())) };
    let mut cue_id = cue_id.to_owned();
    if by_name {
        let Some((_, named)) = c.service.page_cue_named(&cue_id) else { return Err((404, "No cue with that name is on a lighting page.".to_owned())) };
        named["id"].as_str().unwrap_or("").clone_into(&mut cue_id);
    }
    let Some((label, cue_id)) = c.service.find(&cue_id, page_only).await else { return Err((404, "That cue is not on a lighting page.".to_owned())) };
    // "hold": the caller sends the release itself. Anything else that presses a Hold cue gets a tap, so it never stays on.
    let held = verb == "hold";
    let verb = if held { "press" } else { verb };
    if let Err(e) = c.service.act(verb, &cue_id, level).await {
        return Err((502, e.0));
    }
    if verb == "press" && !held && c.service.is_hold(&cue_id) {
        if let Err(e) = c.service.act("release", &cue_id, None).await {
            return Err((502, e.0));
        }
    }
    let detail = level.map_or(String::new(), |l| format!(" to {l}%"));
    if let Some(parts) = request {
        c.host.note(parts, &format!("lighting.{verb}"), &format!("Lighting: {label}{detail}"), &cue_id, None).await;
    } else if !source.is_empty() {
        c.host.record(&format!("lighting.{verb}"), &format!("Lighting: {label}{detail} (from {source})"), &cue_id).await;
    }
    Ok(())
}

/// The hook other modules reach (a slide tag, a board): only a cue on a page, never the program's whole list. `{"ok": true}` or `{"ok": false, "error"}`.
pub async fn fire(c: &Ctx, cue: &str, request: Option<&Parts>, by_name: bool, source: &str) -> Value {
    match do_cue(c, "press", &json!(cue), request, true, None, by_name, source).await {
        Ok(()) => json!({"ok": true}),
        Err((_, e)) => json!({"ok": false, "error": e}),
    }
}

fn reply(r: Pressed) -> Response {
    match r {
        Ok(()) => Json(json!({"ok": true})).into_response(),
        Err((status, text)) => error(status, &text),
    }
}

async fn body(req: Request) -> Result<(Parts, Value), Response> {
    let (parts, b) = req.into_parts();
    Ok((parts, object(b).await?))
}

/// A body with a show file in it: bigger than other requests, still bounded.
async fn show_body(req: Request) -> Result<(Parts, Value), Response> {
    let (parts, b) = req.into_parts();
    let got = object_up_to(b, SHOW_MAX).await.map_err(|r| if r.status() == StatusCode::PAYLOAD_TOO_LARGE { error(413, "That show file is too large for the builder (the limit is 16 MB).") } else { r })?;
    Ok((parts, got))
}

async fn admin_state(State(c): State<Ctx>) -> Response {
    Json(c.service.snapshot().await).into_response()
}

/// The settings a program had flat beside the pages before #484, blanked on every save so an old password does not stay in config.json.
/// Each key of `changes` over what is saved, as `Host::save_settings` does.
fn merge(stored: &mut Value, changes: Map<String, Value>) {
    if let Some(o) = stored.as_object_mut() {
        o.extend(changes);
    }
}

fn legacy_flat() -> Map<String, Value> {
    let Value::Object(o) = json!({"backend": "", "host": "", "port": 0, "password": "", "functions": false, "console": "EX", "fade": ""}) else { unreachable!() };
    o
}

const PROGRAM_FIELDS: [&str; 7] = ["name", "backend", "host", "port", "functions", "console", "fade"];

fn non_empty(v: &Value) -> Option<&str> {
    v.as_str().filter(|s| !s.is_empty())
}

/// Save the lighting programs. `programs` is the whole list; a program keeps its saved password unless one is sent. Before #484 the body was one program's
/// fields: that edits the first program (or makes it).
async fn admin_settings(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, payload) = match body(req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    // Read and written in one step, so a page edit saved at the same time is not undone.
    let saved = c.host.update_settings(KEY, |stored| {
        let cur = runtime_programs(stored);
        let saved_settings = clean_settings(stored);
        let (bare, mut retired) = (bare_of(&saved_settings), retired_of(&saved_settings));
        let sent: Vec<Value> = if let Some(list) = payload["programs"].as_array() { list.clone() } else {
            let mut first = cur.first().cloned().unwrap_or_else(|| json!({"id": "main"}));
            for k in PROGRAM_FIELDS {
                if let Some(v) = payload.get(k) {
                    first[k] = v.clone();
                }
            }
            first["password"] = json!(non_empty(&payload["password"]).or_else(|| cur.first().and_then(|f| f["password"].as_str())).unwrap_or(""));
            std::iter::once(first).chain(cur.iter().skip(1).cloned()).collect()
        };
        let passwords: HashMap<&str, &str> = cur.iter().map(|p| (p["id"].as_str().unwrap_or(""), p["password"].as_str().unwrap_or(""))).collect();
        let items: Vec<Value> = with_fresh_ids(sent, &cur, &retired)
            .iter()
            .filter(|i| i.is_object())
            .map(|i| {
                let mut i = i.clone();
                let keep = non_empty(&i["password"]).map_or_else(|| passwords.get(i["id"].as_str().unwrap_or("")).copied().unwrap_or("").to_owned(), str::to_owned);
                i["password"] = json!(keep);
                i
            })
            .collect();
        let items_value = Value::Array(items.clone());
        for (raw, prog) in items.iter().zip(clean_programs(&items_value)) {
            if raw["host"].as_str().is_some_and(|h| !h.trim().is_empty()) && prog["host"] == json!("") {
                return Err("That is not an address: use the lighting computer's IP address, like 192.168.1.50.");
            }
        }
        let kept: Vec<Value> = clean_programs(&items_value);
        retired.extend(cur.iter().filter_map(|p| p["id"].as_str()).filter(|id| !kept.iter().any(|p| p["id"] == *id)).map(str::to_owned));
        let new = clean_settings(&json!({"programs": items, "pages": saved_settings["pages"], "bare": bare, "retired": retired}));
        merge(stored, legacy_flat());
        merge(stored, new.as_object().cloned().unwrap_or_default());
        Ok(new)
    });
    let new = match saved {
        Ok(Ok(new)) => new,
        Ok(Err(why)) => return error(400, why),
        Err(_) => return error(500, "The settings could not be saved."),
    };
    c.service.restart().await;
    let target = new["programs"].as_array().into_iter().flatten().map(|p| p["backend"].as_str().filter(|b| !b.is_empty()).unwrap_or("(none)").to_owned()).collect::<Vec<_>>().join(", ");
    c.host.note(&parts, "lighting.settings", "Changed the lighting programs", if target.is_empty() { "(none)" } else { &target }, None).await;
    Json(c.service.snapshot().await).into_response()
}

async fn admin_pages(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, payload) = match body(req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let Some(pages) = payload["pages"].as_array() else { return error(400, "Send the list of pages.") };
    // What each cue is, as its program says now: a level is never drawn as a button. A program that cannot be asked keeps what was saved.
    let listed = c.service.listed().await;
    let saved = c.host.update_settings(KEY, |stored| {
        let mut cur = clean_settings(stored);
        let keys: HashMap<String, String> = cur["pages"].as_array().into_iter().flatten().map(|p| (p["id"].as_str().unwrap_or("").to_owned(), p["key"].as_str().unwrap_or("").to_owned())).collect();
        let on: HashMap<String, bool> = cur["pages"].as_array().into_iter().flatten().map(|p| (p["id"].as_str().unwrap_or("").to_owned(), p["key_on"] == json!(true))).collect();
        // The key and its switch are changed only by the routes below, never by what the page editor sends back.
        let sent: Vec<Value> = pages
            .iter()
            .map(|p| {
                let mut p = p.clone();
                if p.is_object() {
                    p["key_on"] = json!(p["id"].as_str().and_then(|id| on.get(id)).copied().unwrap_or(false));
                }
                p
            })
            .collect();
        cur["pages"] = json!(clean_pages(&Value::Array(sent), Some(&keys)));
        for cue in cur["pages"].as_array_mut().into_iter().flatten().filter_map(|p| p["cues"].as_array_mut()).flatten() {
            if let Some((_, known)) = listed.iter().find(|(r, _)| cue["id"] == r.as_str()) {
                cue["kind"] = json!(known.kind);
            }
        }
        merge(stored, cur.as_object().cloned().unwrap_or_default());
        Ok::<_, ()>(())
    });
    if saved.is_err() {
        return error(500, "The settings could not be saved.");
    }
    c.host.note(&parts, "lighting.pages", "Changed the lighting cue pages", "", None).await;
    Json(c.service.snapshot().await).into_response()
}

fn link(parts: &Parts, page: &Value) -> String {
    let host = parts.headers.get(header::HOST).and_then(|h| h.to_str().ok()).unwrap_or("");
    let scheme = parts.headers.get("x-forwarded-proto").and_then(|h| h.to_str().ok()).filter(|s| matches!(*s, "http" | "https")).unwrap_or("https");
    format!("{scheme}://{host}/lighting/screen?lighting={}&key={}", page["id"].as_str().unwrap_or(""), page["key"].as_str().unwrap_or(""))
}

/// Switch a page's screen on or off, or rotate its key (the old link stops working at once). Answers with the link to open on a tablet: the only place the
/// key is ever sent.
async fn admin_screen(State(c): State<Ctx>, Path(page_id): Path<String>, req: Request) -> Response {
    let (parts, payload) = match body(req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let (on, rotate) = (payload["on"] == json!(true), payload["rotate"] == json!(true));
    let saved = c.host.update_settings(KEY, |stored| {
        let mut cur = clean_settings(stored);
        let Some(page) = cur["pages"].as_array_mut().and_then(|pages| pages.iter_mut().find(|p| p["id"] == json!(page_id))) else { return Err((404, "There is no such page.")) };
        if on && (page["key"].as_str().unwrap_or("").is_empty() || rotate) {
            page["key"] = json!(new_key());
        } else if rotate {
            return Err((400, "Turn the screen on first."));
        }
        page["key_on"] = json!(on);
        let page = page.clone();
        merge(stored, cur.as_object().cloned().unwrap_or_default());
        Ok(page)
    });
    let page = match saved {
        Ok(Ok(page)) => page,
        Ok(Err((code, why))) => return error(code, why),
        Err(_) => return error(500, "The settings could not be saved."),
    };
    let summary = format!("{} the lighting screen for {}{}", if on { "Turned on" } else { "Turned off" }, page["name"].as_str().unwrap_or(""), if rotate { " with a new key" } else { "" });
    c.host.note(&parts, "lighting.screen", &summary, &page_id, None).await;
    Json(json!({"on": on, "link": if on { link(&parts, &page) } else { String::new() }})).into_response()
}

async fn admin_screen_link(State(c): State<Ctx>, Path(page_id): Path<String>, req: Request) -> Response {
    let (parts, _) = req.into_parts();
    let cur = c.service.settings();
    let Some(page) = cur["pages"].as_array().into_iter().flatten().find(|p| p["id"] == json!(page_id)) else { return error(404, "There is no such page.") };
    let on = page["key_on"] == json!(true);
    Json(json!({"on": on, "link": if on { link(&parts, page) } else { String::new() }})).into_response()
}

/// Test one program (`program`: its id) or, with none named, every program: ok only when all answer.
pub async fn run_test(c: &Ctx, want: &str) -> Value {
    let programs: Vec<Value> = c.service.programs().into_iter().filter(|p| want.is_empty() || p["id"] == json!(want)).collect();
    if programs.is_empty() {
        return json!({"ok": false, "detail": "Choose the lighting program first."});
    }
    let mut results = Vec::new();
    for prog in &programs {
        let id = prog["id"].as_str().unwrap_or("");
        match c.service.backend(id) {
            None => results.push(json!({"ok": false, "detail": "Choose the lighting program first."})),
            Some(b) => {
                let result = b.test().await;
                c.service.tested(id, &result);
                results.push(result);
            }
        }
    }
    if results.len() == 1 {
        return results.remove(0);
    }
    let detail = programs.iter().zip(&results).map(|(p, r)| format!("{}: {}", p["name"].as_str().unwrap_or(""), r["detail"].as_str().unwrap_or(""))).collect::<Vec<_>>().join(" ");
    json!({"ok": results.iter().all(|r| r["ok"] == json!(true)), "detail": detail})
}

async fn admin_test(State(c): State<Ctx>, req: Request) -> Response {
    let (_, payload) = match object_or_empty(req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    Json(run_test(&c, payload["program"].as_str().unwrap_or("")).await).into_response()
}

async fn admin_press(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, payload) = match body(req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let verb = if payload["hold"] == json!(true) { "hold" } else { "press" };
    reply(do_cue(&c, verb, &payload["cue"], Some(&parts), false, None, false, "").await)
}

async fn admin_release(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, payload) = match body(req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    reply(do_cue(&c, "release", &payload["cue"], Some(&parts), false, None, false, "").await)
}

/// The Refresh button: read the programs' cues again.
async fn admin_refresh(State(c): State<Ctx>) -> Response {
    c.service.rescan().await;
    Json(c.service.snapshot().await).into_response()
}

async fn admin_level(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, payload) = match body(req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let level = match &payload["level"] {
        Value::Number(n) => n.as_i64().filter(|l| (0..=100).contains(l)),
        _ => None,
    };
    let Some(level) = level else { return error(400, "Choose a level from 0 to 100.") };
    reply(do_cue(&c, "set_level", &payload["cue"], Some(&parts), false, Some(level), false, "").await)
}

// ====================================================================================================== the show builder
// The admin page sends the show file with each request; Relay keeps no copy of it.

/// What is in a show file, for the builder's lists.
async fn builder_read(req: Request) -> Response {
    let (_, payload) = match show_body(req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let show = match builder::read(payload["show"].as_str().unwrap_or("")) {
        Ok(s) => s,
        Err(e) => return error(400, &e),
    };
    let fixtures: Vec<Value> = show.fixtures.iter().map(|f| json!({"id": f.id, "name": f.name})).collect();
    let functions: Vec<Value> = show.functions.iter().filter(|f| f.kind == "Scene" || f.kind == "Chaser").map(|f| json!({"name": f.name, "kind": f.kind.to_lowercase()})).collect();
    Json(json!({"fixtures": fixtures, "functions": functions})).into_response()
}

/// The show file with the new scenes, chasers and timed show in it. Nothing is sent to the lighting program but questions about its channels.
async fn builder_build(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, payload) = match show_body(req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let show = match builder::read(payload["show"]["file"].as_str().unwrap_or("")) {
        Ok(s) => s,
        Err(e) => return error(400, &e),
    };
    let Some(program) = c.service.programs().iter().filter_map(|p| c.service.backend(p["id"].as_str().unwrap_or(""))).find(|b| b.can_build()) else {
        return error(400, "Connect QLC+ on the Program tab first: it tells Relay what each channel does.");
    };
    let mut types = HashMap::new();
    for f in &show.fixtures {
        let got = match program.channel_types(f.universe, f.address, f.channels).await {
            Ok(t) => t,
            Err(e) => return error(502, &e.0),
        };
        if got.iter().all(String::is_empty) {
            return error(409, &format!("QLC+ has no fixture where the file has \"{}\": open this show file in QLC+ first.", f.name));
        }
        types.insert(f.id, got);
    }
    match builder::build(&show, &payload, &types) {
        Ok(file) => {
            c.host.note(&parts, "lighting.build", "Built scenes into a copy of a show file", "", None).await;
            no_store(Json(json!({"file": file})).into_response())
        }
        Err(e) => error(400, &e),
    }
}

// ====================================================================================================== the cue page on a screen
// A cue page on a browser screen: plain HTTP with no sign-in, so a tablet at the lighting desk needs nothing but its link. The link's per-page key is the
// whole authority: it can press the cues on that page and nothing else.

fn too_many() -> Response {
    (StatusCode::TOO_MANY_REQUESTS, Json(json!({"error": "slow"}))).into_response()
}

fn refused() -> Response {
    (StatusCode::NOT_FOUND, Json(json!({"error": "refused"}))).into_response()
}

fn no_store(mut r: Response) -> Response {
    r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r
}

/// The page when the key is right, else the answer to send. Wrong keys are counted, never logged.
fn checked(c: &Ctx, peer: IpAddr, page_id: &str, key: &str) -> Result<Value, Response> {
    if c.guard.locked(peer) {
        return Err(too_many());
    }
    c.service.screen_page(page_id, key).ok_or_else(|| {
        c.guard.bad_key(peer);
        refused()
    })
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;")
}

/// JSON safe to put inside a `<script>`: no `<`, `>`, `&` or `'` survives, so nothing can close the tag.
fn script_json(v: &Value) -> String {
    v.to_string().replace('<', "\\u003c").replace('>', "\\u003e").replace('&', "\\u0026").replace('\'', "\\u0027")
}

const SCREEN_HEAD: &str = "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1, viewport-fit=cover\">\n<meta name=\"referrer\" content=\"no-referrer\">\n<link rel=\"stylesheet\" href=\"/static/tokens.css\"><title>";
const SCREEN_BODY: &str = "</title>\n<link rel=\"stylesheet\" href=\"/static/layout.css\">\n<style>\nhtml, body { margin: 0; height: 100%; background: #111; color: #fff; font:16px/1.2 var(--font); }\nbody { -webkit-user-select: none; user-select: none; touch-action: manipulation; }\n#ltScreen { box-sizing: border-box; height: 100%; padding: 12px; --rl-gap: 12px; }\n#ltToast { position: fixed; left: 50%; bottom: 20px; transform: translateX(-50%); background: #7a1f1f; color: #fff; padding: 10px 18px; border-radius: 8px; font-size: 18px; }\n</style>\n</head>\n<body>\n<main id=\"ltScreen\" data-page=\"";
const SCREEN_MID: &str = "\"></main>\n<div id=\"ltToast\" role=\"status\" aria-live=\"polite\" hidden></div>\n<script id=\"ltData\" type=\"application/json\">";
const SCREEN_TAIL: &str = "</script>\n<script src=\"/static/relay-ui.js\"></script>\n<script src=\"/static/layout-render.js\"></script>\n<script src=\"/static/modules/lighting/screen.js\"></script>\n</body>\n</html>\n";

/// `/lighting/screen?lighting=<page>&key=<key>`: the page of buttons. The same plain 404 whether the page does not exist, its screen is off or the key is wrong.
async fn screen_page(State(c): State<Ctx>, RawQuery(q): RawQuery, req: Request) -> Response {
    let peer = who(&req.into_parts().0);
    let page = match checked(&c, peer, &query_param(q.as_deref(), "lighting"), &query_param(q.as_deref(), "key")) {
        Ok(p) => p,
        Err(r) if r.status() == StatusCode::TOO_MANY_REQUESTS => return r,
        Err(_) => return (StatusCode::NOT_FOUND, "Not found").into_response(),
    };
    let cues: Vec<Value> = page["cues"].as_array().into_iter().flatten().filter(|cue| !is_slider(cue)).map(|cue| json!({"id": cue["id"],"name": cue["name"], "x": cue["x"], "y": cue["y"], "w": cue["w"], "h": cue["h"], "style": cue["style"], "hold": cue["hold"] == json!(true)})).collect();
    let shown = json!({"id": page["id"], "name": page["name"], "cols": page["cols"], "rows": page["rows"], "cues": cues});
    let data = script_json(&json!({"page": shown, "key": page["key"]}));
    let html = format!("{SCREEN_HEAD}{}{SCREEN_BODY}{}{SCREEN_MID}{data}{SCREEN_TAIL}", escape(page["name"].as_str().unwrap_or("")), escape(page["id"].as_str().unwrap_or("")));
    let mut r = Response::new(axum::body::Body::from(html));
    let h = r.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/html; charset=utf-8"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    h.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    r
}

async fn screen_state(State(c): State<Ctx>, Path(page_id): Path<String>, RawQuery(q): RawQuery, req: Request) -> Response {
    let peer = who(&req.into_parts().0);
    let page = match checked(&c, peer, &page_id, &query_param(q.as_deref(), "key")) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let lit = c.service.states().await;
    // A cue no program reports on is left out: nothing says it is off.
    let state: Map<String, Value> = page["cues"].as_array().into_iter().flatten().filter_map(|cue| cue["id"].as_str()).filter_map(|id| lit.get(id).map(|on| (id.to_owned(), json!(on)))).collect();
    no_store(Json(json!({"state": state})).into_response())
}

/// One press from a screen. Answers `{"ok": true}` or `{"error": "unreachable" | "refused" | "slow"}`: a short code, never the lighting program's own
/// words. It is logged only after the key checked out.
async fn screen_press(State(c): State<Ctx>, Path(page_id): Path<String>, RawQuery(q): RawQuery, req: Request) -> Response {
    let (parts, b) = req.into_parts();
    let peer = who(&parts);
    let payload = match object(b).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let page = match checked(&c, peer, &page_id, &query_param(q.as_deref(), "key")) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let on_page: HashSet<&str> = page["cues"].as_array().into_iter().flatten().filter_map(|x| x["id"].as_str()).collect();
    let Some(cue) = payload["cue"].as_str().filter(|x| on_page.contains(x)) else { return refused() };
    let verb = if payload["release"] == json!(true) {
        // Only a Hold cue is let go of (on QLC+ 5 a release toggles an ordinary button). Never rate limited: a refused one would leave it on.
        if !c.service.is_hold(cue) {
            return refused();
        }
        "release"
    } else {
        if c.guard.limited(peer) {
            return too_many();
        }
        if payload["hold"] == json!(true) { "hold" } else { "press" }
    };
    match do_cue(&c, verb, &json!(cue), None, true, None, false, &format!("the {} screen", page["name"].as_str().unwrap_or(""))).await {
        Ok(()) => Json(json!({"ok": true})).into_response(),
        Err((status, _)) => (StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY), Json(json!({"error": if status < 500 { "refused" } else { "unreachable" }}))).into_response(),
    }
}

/// The buildings `cue` acts in: those of the pages it is on and of its program (`program:cue`, else the first). `None` when
/// none of them is in a building.
pub(crate) fn cue_buildings(settings: &Value, cue: &str) -> Option<Vec<String>> {
    let building = |item: &Value| item.get("building").and_then(Value::as_str).filter(|b| !b.is_empty()).map(str::to_owned);
    // The same program a press reaches: a Lightkey id of the bare program holds a colon of its own.
    let reached = route(settings, cue).map(|(id, _)| id);
    let program = settings["programs"].as_array().into_iter().flatten().find(|p| reached.as_deref().is_some_and(|id| p["id"] == id));
    let on = |page: &&Value| page["cues"].as_array().into_iter().flatten().any(|c| c["id"] == cue);
    let found: Vec<String> = settings["pages"].as_array().into_iter().flatten().filter(on).filter_map(building).chain(program.and_then(building)).collect();
    (!found.is_empty()).then_some(found)
}

pub fn router(c: Ctx) -> Router {
    let h = c.host.clone();
    let view = |r| gate(&h, "lighting.view", r);
    // A role in the building of the cue's page and program is enough to run the cue (#1024).
    let settings = h.clone();
    let of_cue: Buildings = Arc::new(move |asked| cue_buildings(&settings.settings("lighting")?, asked.body.get("cue")?.as_str()?));
    let control = |r| gate_in(&h, "lighting.control", Arc::clone(&of_cue), r);
    let manage = |r| gate(&h, "lighting.manage", r);
    let base = "/api/admin/lighting";
    Router::new()
        .route(base, view(get(admin_state)))
        .route(&format!("{base}/settings"), manage(put(admin_settings)))
        .route(&format!("{base}/pages"), manage(put(admin_pages)))
        .route(&format!("{base}/pages/{{id}}/screen"), manage(put(admin_screen)))
        .route(&format!("{base}/pages/{{id}}/link"), manage(get(admin_screen_link)))
        .route(&format!("{base}/test"), manage(post(admin_test)))
        .route(&format!("{base}/press"), control(post(admin_press)))
        .route(&format!("{base}/release"), control(post(admin_release)))
        .route(&format!("{base}/level"), control(post(admin_level)))
        .route(&format!("{base}/refresh"), manage(post(admin_refresh)))
        .route(&format!("{base}/builder/read"), manage(post(builder_read)))
        .route(&format!("{base}/builder"), manage(post(builder_build)))
        .route("/lighting/screen", get(screen_page))
        .route("/lighting/_/state/{id}", get(screen_state))
        .route("/lighting/_/press/{id}", post(screen_press))
        .with_state(c)
}
