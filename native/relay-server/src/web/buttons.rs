//! The buttons feed (#223, #380): what a panel's Buttons view draws, and a press on a module's page.
//!
//! ```text
//! GET /stream?stream=buttons[&page=<id>]
//!
//! {"type": "buttons", "buttons": [{"id": "b1", "label": "Lights up", "colour": "green"}]}
//! {"type": "buttons", "title": "Worship", "more": 0, "buttons": [{"id": "..", "label": "Verse", "colour": "blue", "on": true}]}
//!
//! POST /api/panels/<panel>/pages/<page>/<button>   {"key": "<the panel's button key>"}
//! ```
//!
//! A module offers the buttons: its own (`panel.buttons`, which it takes the press for) or named pages (`panel.pages.<module>`), whose
//! press comes here: the panel's key and its pace are checked, then the module does it. Each message is the whole state: one when
//! something changes and again every [`status::TICK`].

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use http_body_util::{BodyExt, Limited};
use relay_core::caps::{PanelButtons, PanelPages, PanelsCap, PANELS, PANEL_BUTTONS, PANEL_PAGES};
use relay_core::future::BoxFuture;
use relay_core::hub::sse_frame;
use relay_core::{Host, Shutdown};
use serde_json::{json, Value};
use subtle::ConstantTimeEq;

use crate::status;
use crate::streams::event_stream;

pub const STREAM: &str = "buttons";
/// The most buttons a panel draws.
pub const PAGE_BUTTONS_MAX: usize = 24;
/// Between two presses from one panel.
pub const MIN_GAP: Duration = Duration::from_millis(500);
const BODY_MAX_BYTES: usize = 512;

#[allow(clippy::needless_pass_by_value, reason = "the list is built for this message")]
pub fn payload(buttons: Vec<Value>) -> Value {
    json!({"type": "buttons", "buttons": buttons})
}

/// The module that has `page`, and the page's name.
fn find(host: &Host, page: &str) -> Option<(Arc<PanelPages>, String)> {
    host.using_all::<PanelPages>(PANEL_PAGES).into_iter().find_map(|(_, p)| {
        let name = (p.list)().into_iter().find(|(id, _)| id == page)?.1;
        Some((p, name))
    })
}

async fn read_page(host: &Host, page: &str) -> Value {
    let Some((provider, title)) = find(host, page) else { return payload(vec![]) };
    let mut buttons = (provider.read)(page.to_owned()).await.unwrap_or_default();
    let more = buttons.len().saturating_sub(PAGE_BUTTONS_MAX);
    buttons.truncate(PAGE_BUTTONS_MAX);
    json!({"type": "buttons", "title": title, "more": more, "buttons": buttons})
}

pub type Read = Arc<dyn Fn() -> BoxFuture<'static, Value> + Send + Sync>;

/// What a feed sends now: a module's page, or with none the operator's own buttons.
pub fn reader(host: Host, page: Option<String>) -> Read {
    Arc::new(move || {
        let (host, page) = (host.clone(), page.clone());
        Box::pin(async move {
            match page {
                Some(page) => read_page(&host, &page).await,
                None => payload(host.using::<PanelButtons>(PANEL_BUTTONS).map_or_default(|b| (b.0)())),
            }
        })
    })
}

/// The event stream: `read` gives the message now.
pub fn feed(read: Read, shutdown: Shutdown) -> Response {
    event_stream(move |tx| async move {
        let (mut last, mut last_sent): (Option<Value>, Option<tokio::time::Instant>) = (None, None);
        loop {
            let msg = read().await;
            if last.as_ref() != Some(&msg) || last_sent.is_none_or(|t| t.elapsed() >= status::TICK) {
                last_sent = Some(tokio::time::Instant::now());
                if tx.send(sse_frame(&msg, None)).await.is_err() {
                    break;
                }
                last = Some(msg);
            }
            tokio::select! {
                () = tokio::time::sleep(status::POLL) => {}
                () = tx.closed() => break,
                () = shutdown.wait() => break,
            }
        }
    })
}

#[derive(Clone)]
struct Pages {
    host: Host,
    last: Arc<Mutex<BTreeMap<String, Instant>>>,
}

fn answer(status: u16, error: &str) -> Response {
    let code = StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY);
    (code, Json(if error.is_empty() { json!({"ok": true}) } else { json!({"ok": false, "error": error}) })).into_response()
}

/// A press. What bounds a stranger on the LAN is what bounds #223's: the operator's switch for this panel, the key Relay gave it then,
/// half a second between presses, and only a button on a page a module offers. Nothing is logged until the key has been checked.
async fn press(State(s): State<Pages>, Path((panel, page, button)): Path<(String, String, String)>, body: Body) -> Response {
    let Some(panels) = s.host.using::<PanelsCap>(PANELS).filter(|p| p.0.known(&panel)) else { return answer(404, "unknown_panel") };
    let Some(want) = panels.0.button_key(&panel) else { return answer(403, "not_allowed") };
    let Ok(read) = Limited::new(body, BODY_MAX_BYTES).collect().await else { return answer(413, "refused") };
    let sent: Value = serde_json::from_slice(&read.to_bytes()).unwrap_or(Value::Null);
    if !sent["key"].as_str().is_some_and(|k| bool::from(k.as_bytes().ct_eq(want.as_bytes()))) {
        return answer(403, "bad_key");
    }
    {
        let mut last = s.last.lock().unwrap_or_else(PoisonError::into_inner);
        let now = Instant::now();
        if last.get(&panel).is_some_and(|t| now.duration_since(*t) < MIN_GAP) {
            return answer(429, "too_fast");
        }
        last.insert(panel.clone(), now);
    }
    let Some((provider, _)) = find(&s.host, &page) else { return answer(404, "unknown_button") };
    let name = panels.0.display_name(&panel);
    match (provider.press)(page, button, name).await {
        Ok(()) => answer(200, ""),
        Err("unknown_button") => answer(404, "unknown_button"),
        Err(why) => answer(502, why),
    }
}

pub fn routes(host: Host) -> Router {
    Router::new().route("/api/panels/{panel}/pages/{page}/{button}", post(press)).with_state(Pages { host, last: Arc::default() })
}
