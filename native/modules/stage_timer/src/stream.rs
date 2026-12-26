//! The clock as an event stream: its state now, and again whenever something shown changes. A running clock is counted by whoever
//! shows it, so nothing is sent for the seconds passing.

use std::convert::Infallible;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use futures_core::Stream;
use serde_json::Value;
use tokio::sync::{mpsc, OwnedSemaphorePermit};

use crate::Ctx;

/// A comment this often keeps a quiet connection open and lets a follower notice a dead one.
const HEARTBEAT_S: u32 = 10;
/// The same for a follower that asks for it (`&ping=1`): a browser never tells its page of a comment. Never sent unasked, because
/// the signage apps take whatever is on this stream for the clock and would show a blank one.
const PING: &[u8] = b"data: {\"type\":\"ping\"}\n\n";

struct Frames(mpsc::Receiver<Bytes>);

impl Stream for Frames {
    type Item = Result<Bytes, Infallible>;
    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.0.poll_recv(cx).map(|f| f.map(Ok))
    }
}

pub fn full() -> Response {
    (StatusCode::SERVICE_UNAVAILABLE, "Too many screens are following the stage timer.").into_response()
}

/// What counts as a change: everything but the server's clock.
fn shown(mut v: Value) -> Value {
    if let Some(o) = v.as_object_mut() {
        o.remove("server_time");
    }
    v
}

pub fn follow(c: Ctx, permit: OwnedSemaphorePermit, ping: bool) -> Response {
    let (tx, rx) = mpsc::channel::<Bytes>(4);
    let mut changed = c.clock.changed.subscribe();
    let shutdown = c.host.shutdown.clone();
    tokio::spawn(async move {
        let _permit = permit;
        let mut last = None::<Value>;
        let mut quiet = 0_u32;
        loop {
            let view = c.clock.view(&c.host);
            let now = shown(view.clone());
            if last.as_ref() != Some(&now) {
                if tx.send(Bytes::from(format!("data: {view}\n\n"))).await.is_err() {
                    return;
                }
                last = Some(now);
                quiet = 0;
            }
            tokio::select! {
                got = changed.changed() => if got.is_err() { return },
                // A message's time runs out, or the warning times change.
                () = tokio::time::sleep(Duration::from_secs(1)) => quiet += 1,
                () = tx.closed() => return,
                () = shutdown.wait() => return,
            }
            if quiet >= HEARTBEAT_S {
                quiet = 0;
                if tx.send(Bytes::from_static(if ping { PING } else { b": keepalive\n\n" })).await.is_err() {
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
