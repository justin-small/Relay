//! The buttons feed (#223): what a panel's Buttons view draws.
//!
//! ```text
//! GET /stream?stream=buttons&panel=<id>
//!
//! {"type": "buttons", "buttons": [{"id": "b1", "label": "Lights up", "colour": "green"}]}
//! ```
//!
//! A module offers the buttons (`panel.buttons`) and takes the press; nothing here says what one does. Each message is the whole
//! state: one when something changes and again every [`status::TICK`].

use std::sync::Arc;

use axum::response::Response;
use relay_core::hub::sse_frame;
use relay_core::Shutdown;
use serde_json::{json, Value};

use crate::status;
use crate::streams::event_stream;

pub const STREAM: &str = "buttons";

#[allow(clippy::needless_pass_by_value, reason = "the list is built for this message")]
pub fn payload(buttons: Vec<Value>) -> Value {
    json!({"type": "buttons", "buttons": buttons})
}

/// The event stream: `read` gives the message now.
pub fn feed(read: Arc<dyn Fn() -> Value + Send + Sync>, shutdown: Shutdown) -> Response {
    event_stream(move |tx| async move {
        let (mut last, mut last_sent): (Option<Value>, Option<tokio::time::Instant>) = (None, None);
        loop {
            let msg = read();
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
