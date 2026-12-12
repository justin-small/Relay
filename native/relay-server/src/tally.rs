//! The camera screens' feed (`app/tally.py`'s `/stream?stream=tally`) on the state the switcher modules publish into (`core.tally`). The server holds
//! both whatever else it was started with (#754). `/stream` is the caption engine's when that runs here; otherwise it is [`routes`]'.

use std::sync::Arc;
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::{Request, State};
use axum::response::Response;
use axum::routing::get;
use axum::Router;
use relay_core::caps::ChannelCatalog;
use relay_core::fanout::{self, Framed, Sent};
use relay_core::Shutdown;
use relay_show::tally::{Tally, STREAM, TICK_S};
use serde_json::{json, Value};
use tokio::sync::watch;
use tokio::time::Instant;

use crate::modcaps::ChannelList;
use crate::show;
use crate::streams::{event_stream, Query};

/// A copy of the frame a screen has just been given is left out this long.
const SAME: Duration = Duration::from_secs(1);

/// Keep the tally's channel names current while any camera points at a channel.
pub fn follow_names(tally: Arc<Tally>, channels: Arc<ChannelList>, shutdown: Shutdown) {
    tokio::spawn(async move {
        loop {
            tokio::select! {
                () = shutdown.wait() => break,
                () = tokio::time::sleep(Duration::from_millis(250)) => {}
            }
            if tally.linked() {
                channels.refresh().await;
                tally.set_names(channels.names());
            }
        }
    });
}

fn epoch() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

/// The whole state (`None`) or one camera, as a frame.
fn framed(tally: &Tally, camera: Option<i64>) -> Framed {
    if let Some(n) = camera {
        let msg = camera_payload(tally, n).to_string();
        return Framed { frame: Bytes::from(format!("data: {msg}\n\n")), sig: Arc::from(msg) };
    }
    let version = tally.version();
    Framed { sig: Arc::from(version.to_string()), frame: Bytes::from(format!("data: {}\n\n", tally.payload(epoch()))) }
}

/// The one producer for a feed: the frame now, again when what it says changes, and every few seconds.
async fn produce(out: watch::Sender<Option<Framed>>, tally: Arc<Tally>, camera: Option<i64>, shutdown: Shutdown) {
    let mut changes = tally.changes();
    let tick = Duration::from_secs_f64(TICK_S);
    let (mut last, mut sent): (Option<Arc<str>>, Instant) = (None, Instant::now());
    loop {
        changes.borrow_and_update();
        let next = framed(&tally, camera);
        if last.as_ref() != Some(&next.sig) || sent.elapsed() >= tick {
            (last, sent) = (Some(Arc::clone(&next.sig)), Instant::now());
            out.send_replace(Some(next));
        }
        tokio::select! {
            got = changes.changed() => if got.is_err() { break },
            () = tokio::time::sleep_until(sent + tick) => {}
            () = shutdown.wait() => break,
        }
    }
}

/// One screen's stream: its own first frame, then what the shared producer publishes.
fn follow(tally: Arc<Tally>, camera: Option<i64>, shutdown: Shutdown) -> Response {
    event_stream(move |tx| async move {
        let mut shared = tally.feeds.subscribe(camera, |out| produce(out, Arc::clone(&tally), camera, shutdown.clone()));
        shared.borrow_and_update();
        let first = framed(&tally, camera);
        let mut sent = Sent::new(&first);
        if tx.send(first.frame).await.is_err() {
            return;
        }
        loop {
            tokio::select! {
                got = fanout::next(&mut shared) => match got {
                    Some(f) => if sent.wants(&f, SAME) && tx.send(f.frame).await.is_err() { break },
                    None => break,
                },
                () = tx.closed() => break,
                () = shutdown.wait() => break,
            }
        }
    })
}

/// The whole state now, again on each change, and again every few seconds so a screen's silence timer never fires.
pub fn feed(tally: Arc<Tally>, shutdown: Shutdown) -> Response {
    follow(tally, None, shutdown)
}

/// What a panel's tally view (#246) draws: one camera. `active` says a switcher is publishing at all.
pub fn camera_payload(tally: &Tally, n: i64) -> Value {
    let all = tally.payload(0.0);
    let found = all["cameras"].as_array().into_iter().flatten().find(|c| c["n"] == json!(n));
    let flag = |k: &str| found.is_some_and(|c| c[k] == json!(true));
    json!({
        "type": "tally",
        "camera": n,
        "name": found.map_or_else(|| format!("Camera {n}"), |c| c["name"].as_str().unwrap_or("").to_owned()),
        "program": flag("program"),
        "preview": flag("preview"),
        "active": all["active"],
        "known": found.is_some(),
    })
}

/// The tally feed a query asks for: one camera with `camera=<n>`, else the whole state.
pub fn feed_for(tally: Arc<Tally>, query: &Query, shutdown: Shutdown) -> Response {
    let camera = query.get("camera").and_then(|c| c.parse().ok()).filter(|n| (1..=999).contains(n));
    follow(tally, camera, shutdown)
}

#[derive(Clone)]
struct Feeds {
    tally: Arc<Tally>,
    alerts: Option<show::Api>,
    shutdown: Shutdown,
}

/// `/stream` without the caption engine: the tally feed, and the alert feed when the alerts run.
pub fn routes(tally: Arc<Tally>, alerts: Option<show::Api>, shutdown: Shutdown) -> Router {
    Router::new().route("/stream", get(stream)).with_state(Feeds { tally, alerts, shutdown })
}

async fn stream(State(feeds): State<Feeds>, req: Request) -> Response {
    let q = Query::parse(req.uri().query());
    match (q.get("stream"), &feeds.alerts) {
        (Some(STREAM), _) => feed_for(Arc::clone(&feeds.tally), &q, feeds.shutdown.clone()),
        (Some("alert"), Some(api)) => show::sender_stream(api),
        _ => crate::serve::nothing_here(),
    }
}
