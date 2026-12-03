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
use relay_core::Shutdown;
use relay_show::tally::{Tally, STREAM, TICK_S};

use crate::forward::Upstream;
use crate::modcaps::ChannelList;
use crate::show;
use crate::streams::{event_stream, Query};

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

/// The whole state now, again on each change, and again every few seconds so a screen's silence timer never fires.
pub fn feed(tally: Arc<Tally>) -> Response {
    event_stream(move |tx| async move {
        let (mut last, mut sent) = (None, tokio::time::Instant::now());
        loop {
            let version = tally.version();
            if last != Some(version) || sent.elapsed().as_secs_f64() >= TICK_S {
                last = Some(version);
                sent = tokio::time::Instant::now();
                let epoch = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64());
                if tx.send(Bytes::from(format!("data: {}\n\n", tally.payload(epoch)))).await.is_err() {
                    break;
                }
            }
            tokio::select! {
                () = tokio::time::sleep(Duration::from_millis(250)) => {}
                () = tx.closed() => break,
            }
        }
    })
}

#[derive(Clone)]
struct Feeds {
    tally: Arc<Tally>,
    alerts: Option<show::Api>,
    upstream: Option<Arc<Upstream>>,
}

/// `/stream` without the caption engine: the tally feed, the alert feed when the alerts run here, every other feed to the app behind the server (the
/// caption feeds are still published there).
pub fn routes(tally: Arc<Tally>, alerts: Option<show::Api>, upstream: Option<Arc<Upstream>>) -> Router {
    Router::new().route("/stream", get(stream)).with_state(Feeds { tally, alerts, upstream })
}

async fn stream(State(feeds): State<Feeds>, req: Request) -> Response {
    let q = Query::parse(req.uri().query());
    match (q.get("stream"), &feeds.alerts) {
        (Some(STREAM), _) => return feed(Arc::clone(&feeds.tally)),
        (Some("alert"), Some(api)) => return show::sender_stream(api),
        _ => {}
    }
    match &feeds.upstream {
        Some(up) => up.forward(req).await,
        None => crate::forward::nothing_here(),
    }
}
