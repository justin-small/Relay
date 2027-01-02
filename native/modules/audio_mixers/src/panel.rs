//! The desks on a touch panel (#569), read-only: a channel wall of sixteen strips a page, a micboard naming who is on each mic
//! from Planning Center, and the desk and its mics under the panel's Status view. A mute the desk has not said stays unknown.

use std::collections::{BTreeMap, BTreeSet};
use std::convert::Infallible;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use futures_core::Stream;
use relay_core::caps::{self, RundownNow, RUNDOWN_NOW};
use relay_core::routes::{RoutesCap, ROUTES};
use serde_json::{json, Value};
use tokio::sync::{mpsc, OwnedSemaphorePermit};
use tokio::time::Instant;

use crate::models::parse_strip;
use crate::service::{Desk, Service};
use crate::KEY;

/// The most panels following a desk at once.
pub const STREAMS_MAX: usize = 64;
/// Strips on one page of the wall, and tiles on the micboard.
pub const PAGE: usize = 16;
/// The most pages a desk is offered as: 128 inputs.
pub const PAGES_MAX: usize = 8;
/// The most inputs a view that scrolls holds.
const WHOLE_MAX: usize = 256;
/// The most mics listed under the Status view.
const STATUS_MICS: usize = 12;
const HEARTBEAT: Duration = Duration::from_secs(10);
/// The soonest a changed desk is told again: a fader moving says many things a second.
const PACE: Duration = Duration::from_millis(250);

fn cut(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

/// A desk's inputs. One Relay cannot hear keeps its names; whether they are muted and their levels are unknown.
fn inputs(d: &Desk) -> Vec<(u32, crate::mirror::Strip)> {
    let up = d.driver.connected();
    // Past 64, only inputs the desk has named: an Avantis on 1.x firmware stops there.
    let has = |n: u32, s: &crate::mirror::Strip| n <= 64 || d.mirror.model.id != "avantis" || s.name.is_some();
    d.mirror.read().strips.iter().filter_map(|s| parse_strip(&s.key).filter(|(kind, n)| *kind == "in" && has(*n, s)).map(|(_, n)| (n, if up { s.clone() } else { crate::mirror::Strip { muted: None, db: None, ..s.clone() } }))).collect()
}

/// What the panels' menu offers, and what the Status view lists: `{"desks": [{ref, name, pages}], "status": {scene, mics}}`.
pub fn offers(service: &Service) -> Value {
    let desks = service.desks();
    let listed: Vec<Value> = desks
        .iter()
        .map(|d| json!({"ref": caps::page_ref(KEY, d.id()), "name": cut(&d.cfg.name, 40), "pages": inputs(d).len().div_ceil(PAGE).clamp(1, PAGES_MAX)}))
        .collect();
    let mics: Vec<Value> = desks
        .iter()
        .flat_map(|d| inputs(d))
        .filter_map(|(_, s)| s.name.as_deref().filter(|n| !n.is_empty()).map(|n| json!({"name": cut(n, 12), "muted": s.muted})))
        .take(STATUS_MICS)
        .collect();
    let scene = desks.first().filter(|d| d.driver.connected()).map_or_default(|d| cut(&d.mirror.scene_name(), 40));
    let status = if listed.is_empty() { Value::Null } else { json!({"scene": scene, "mics": mics}) };
    json!({"desks": listed, "status": status})
}

/// How much of a desk one view holds: a panel's glass, or the signage app, which scrolls.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Fit {
    Panel,
    /// Every input on one page, with whole names.
    Whole,
}

impl Fit {
    const fn page(self) -> usize {
        match self {
            Fit::Panel => PAGE,
            Fit::Whole => WHOLE_MAX,
        }
    }
    const fn name(self) -> usize {
        match self {
            Fit::Panel => 12,
            Fit::Whole => 40,
        }
    }
    const fn person(self) -> usize {
        match self {
            Fit::Panel => 24,
            Fit::Whole => 80,
        }
    }
}

/// One page of a desk's inputs. `desk` is the ref the menu offered.
pub fn wall(service: &Service, desk: &str, page: usize, fit: Fit) -> Value {
    let Some(d) = service.desks().into_iter().find(|d| caps::page_ref(KEY, d.id()) == desk) else {
        return json!({"type": "desk", "view": "wall", "gone": true});
    };
    let all = inputs(&d);
    let pages = all.len().div_ceil(fit.page()).clamp(1, PAGES_MAX);
    let page = page.clamp(1, pages);
    let strips: Vec<Value> = all
        .iter()
        .skip((page - 1) * fit.page())
        .take(fit.page())
        .map(|(n, s)| json!({"n": n, "name": cut(&s.shown(), fit.name()), "colour": s.colour, "db": s.db.map(|db| (db * 10.0).round() / 10.0), "muted": s.muted}))
        .collect();
    json!({"type": "desk", "view": "wall", "name": cut(&d.cfg.name, 40), "connected": d.driver.connected(), "scene": cut(&d.mirror.scene_name(), 40),
           "page": page, "pages": pages, "strips": strips})
}

/// A tile per mic of the next plan that is on a desk's channel; with no plan, a tile per named desk input.
pub async fn micboard(service: &Service, fit: Fit) -> Value {
    let mut tiles = Vec::new();
    let mut connected = false;
    if let Some(rundown) = service.host().using::<RundownNow>(RUNDOWN_NOW) {
        let msg = (rundown.0)("", "");
        let world = match service.host().using::<RoutesCap>(ROUTES) {
            Some(r) => r.0.channels().await.unwrap_or_default(),
            None => Vec::new(),
        };
        let mut seen = BTreeSet::new();
        for m in msg["mics"].as_array().into_iter().flatten() {
            let mut refs: Vec<&str> = vec![m["channel_ref"].as_str().unwrap_or("")];
            refs.extend(m["channel_refs"].as_array().into_iter().flatten().filter_map(Value::as_str));
            let strip = refs
                .into_iter()
                .filter(|r| !r.is_empty())
                .filter_map(|r| world.iter().find(|c| c["ref"].as_str() == Some(r)))
                .flat_map(|c| c["ends"].as_array().into_iter().flatten())
                .filter(|e| e["provider"] == json!(KEY) && e["missing"] != json!(true))
                .find_map(|e| {
                    let key = e["key"].as_str()?;
                    let (d, strip) = service.end(key)?;
                    seen.insert(key.to_owned()).then_some((d, strip))
                });
            let Some((d, strip)) = strip else { continue };
            let up = d.driver.connected();
            connected |= up;
            let heard = d.mirror.strip(&strip);
            let person = m["person"]["name"].as_str().unwrap_or("");
            let who = if person.is_empty() { heard.as_ref().map_or_default(crate::mirror::Strip::shown) } else { person.to_owned() };
            tiles.push(json!({"n": cut(m["mic"].as_str().unwrap_or(""), 4), "who": cut(&who, fit.person()), "role": cut(m["position"].as_str().unwrap_or(""), fit.person()),
                              "muted": heard.filter(|_| up).and_then(|s| s.muted)}));
            if tiles.len() == fit.page() {
                break;
            }
        }
    }
    if tiles.is_empty() {
        for d in service.desks() {
            connected |= d.driver.connected();
            for (n, s) in inputs(&d) {
                if tiles.len() < fit.page() && s.name.as_deref().is_some_and(|n| !n.is_empty()) {
                    tiles.push(json!({"n": n.to_string(), "who": cut(&s.shown(), fit.person()), "role": "", "muted": s.muted}));
                }
            }
        }
    }
    json!({"type": "desk", "view": "mics", "connected": connected, "tiles": tiles})
}

pub(crate) struct Frames(pub(crate) mpsc::Receiver<Bytes>);

impl Stream for Frames {
    type Item = Result<Bytes, Infallible>;
    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.0.poll_recv(cx).map(|f| f.map(Ok))
    }
}

/// The names of the people on the mics stay on this network: the remote access tunnel marks what it forwards.
pub fn local_only(headers: &HeaderMap) -> Option<Response> {
    let tunnelled = ["cf-ray", "cf-connecting-ip", "cf-visitor"].iter().any(|h| headers.contains_key(*h));
    tunnelled.then(|| (StatusCode::FORBIDDEN, "The sound desk is shown on this network only.").into_response())
}

pub fn full() -> Response {
    (StatusCode::SERVICE_UNAVAILABLE, "Too many panels are following the sound desk.").into_response()
}

/// `/stream?stream=desk&view=mics` or `&view=wall&desk=<ref>&page=<n>`: the whole view, and again when it changes.
/// `&whole=1` puts every input on one page with its whole name, for a screen that scrolls.
pub fn follow(service: Arc<Service>, query: &BTreeMap<String, String>, permit: OwnedSemaphorePermit) -> Response {
    let fit = if query.get("whole").map(String::as_str) == Some("1") { Fit::Whole } else { Fit::Panel };
    let mics = query.get("view").map(String::as_str) == Some("mics");
    let desk = query.get("desk").cloned().unwrap_or_default();
    let page = query.get("page").and_then(|p| p.parse().ok()).unwrap_or(1);
    let (tx, rx) = mpsc::channel::<Bytes>(4);
    let mut changed = service.versions();
    let shutdown = service.host().shutdown.clone();
    tokio::spawn(async move {
        let _permit = permit;
        let mut last = None::<Value>;
        // Counted from the last thing sent: a desk's meters end the wait below many times a second.
        let mut sent = Instant::now();
        loop {
            let view = if mics { micboard(&service, fit).await } else { wall(&service, &desk, page, fit) };
            if last.as_ref() != Some(&view) {
                if tx.send(Bytes::from(format!("data: {view}\n\n"))).await.is_err() {
                    return;
                }
                last = Some(view);
                sent = Instant::now();
            }
            tokio::select! {
                got = changed.changed() => {
                    if got.is_err() { return }
                    tokio::time::sleep(PACE).await;
                }
                // A new plan puts other people on the mics without the desk saying anything.
                () = tokio::time::sleep(Duration::from_secs(5)) => {}
                () = tx.closed() => return,
                () = shutdown.wait() => return,
            }
            if sent.elapsed() >= HEARTBEAT {
                sent = Instant::now();
                if tx.send(Bytes::from_static(b": keepalive\n\n")).await.is_err() {
                    return;
                }
            }
        }
    });
    let mut resp = Response::new(Body::from_stream(Frames(rx)));
    let h = resp.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/event-stream"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache, no-transform"));
    h.insert("x-accel-buffering", HeaderValue::from_static("no"));
    resp
}
