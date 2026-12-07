//! The speaker-labelled feed (#95): `GET /stream?stream=talkback[&lane=<lane id>]`, Server-Sent Events, one lane's lines and who said them.
//!
//! The feed is separate from the caption streams: they are not touched, and nothing here is listed in `/api/targets` or on the viewer's menu. It is off until the
//! operator turns it on (`settings::feed_on`), because talkback is private and the viewer port has no sign-in; the PIN (#97) comes after this.
//!
//! What a reader is sent, each as `data: <json>`:
//!
//! * `{"type": "catchup", "epoch", "lane_id", "lane_name", "since", "lost", "reset"}`, first. With `Last-Event-ID` it says what the reconnect missed (`lost`
//!   lines left the ring; `reset` when the server restarted, so the reader drops the ids it holds and takes what follows as the whole story).
//! * `{"type": "line", "id", "seq", "ts", "from", "text", "lane_id", "lane_name", "speaker", "name", "confidence", "epoch"}` for each finished line. The frame
//!   carries `id: <epoch>-<seq>`, which a browser sends back as `Last-Event-ID`. `speaker`, `name` and `confidence` are `null` until a turn labels the line.
//! * `{"type": "delta", "text", ...}` while a line is being said: the words come first.
//! * `{"type": "label", "id", "seq", "speaker", "name", "confidence", ...}` when a turn ends and says who spoke a line already sent.
//! * `{"type": "speakers", "speakers": [{"id", "name"}], "merged"?: {"from", "into"}}` after the catch-up and whenever a speaker first speaks, is renamed or
//!   is merged into another: a reader relabels the lines it holds by speaker id.
//! * `{"type": "heartbeat", "server_time"}` every [`HEARTBEAT`] of quiet.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::body::Body;
use axum::http::{header, HeaderMap, HeaderValue};
use axum::response::Response;
use bytes::Bytes;
use serde_json::{json, Value};
use tokio::sync::mpsc;

use crate::service::{Lane, Service};
use crate::web::detail;

/// The feed's name in `/stream?stream=<name>`.
pub const STREAM: &str = "talkback";
/// How long a quiet feed waits before it says it is still there.
pub const HEARTBEAT: Duration = Duration::from_secs(15);
/// Events a reader may fall behind by. One that falls further is let go: it reconnects and is caught up.
pub const QUEUE: usize = 256;
/// The lines a reader that has none is given.
pub const FIRST_LINES: usize = 50;

/// The id of a line's frame: the server's epoch and the line's id, `<epoch>-<seq>`.
pub fn event_id(epoch: &str, seq: u64) -> String {
    format!("{epoch}-{seq}")
}

/// `(epoch, seq)` out of a `Last-Event-ID`, or `None` if it is not one of ours.
pub fn parse_event_id(raw: &str) -> Option<(String, u64)> {
    let (epoch, seq) = raw.trim().rsplit_once('-')?;
    (!epoch.is_empty() && epoch.bytes().all(|b| b.is_ascii_hexdigit())).then_some(())?;
    Some((epoch.to_owned(), seq.parse().ok()?))
}

fn frame(event: &Value, id: Option<&str>) -> Bytes {
    Bytes::from(match id {
        Some(id) => format!("id: {id}\ndata: {event}\n\n"),
        None => format!("data: {event}\n\n"),
    })
}

fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

/// A finished line as the feed sends it.
fn line_event(line: &Value, epoch: &str) -> Value {
    let mut event = json!({"type": "line", "epoch": epoch});
    if let (Some(e), Some(l)) = (event.as_object_mut(), line.as_object()) {
        e.extend(l.iter().map(|(k, v)| (k.clone(), v.clone())));
    }
    event
}

/// What an open feed holds. Dropping it (the reader went away) leaves the lane's listeners.
struct Open {
    service: Arc<Service>,
    rx: mpsc::Receiver<Value>,
    /// Frames to send before anything live: the catch-up, the lines, the speakers.
    first: VecDeque<Bytes>,
    /// The newest line sent, so a line that is both in the catch-up and live is sent once.
    seen: u64,
    epoch: String,
    leave: Option<Box<dyn FnOnce() + Send>>,
}

impl Drop for Open {
    fn drop(&mut self) {
        if let Some(leave) = self.leave.take() {
            leave();
        }
    }
}

impl Open {
    /// The frame for a live event, or `None` for one the reader has already had.
    fn live(&mut self, event: &Value) -> Option<Bytes> {
        match event["type"].as_str()? {
            "line" => {
                let seq = event["seq"].as_u64()?;
                if seq <= self.seen {
                    return None;
                }
                self.seen = seq;
                Some(frame(event, Some(&event_id(&self.epoch, seq))))
            }
            _ => Some(frame(event, None)),
        }
    }
}

/// What a reader that reconnects is told first, and the lines it missed (every line the ring holds when it has none or the server restarted).
fn opening(lane: &Lane, last: Option<(String, u64)>) -> (Vec<Value>, Value) {
    let epoch = lane.epoch();
    let (lines, since, lost, reset) = match last {
        Some((their_epoch, seq)) => {
            let c = lane.since(seq, Some(&their_epoch));
            (c.lines, json!(seq), c.lost, c.reset)
        }
        None => (lane.recent(FIRST_LINES), Value::Null, 0, false),
    };
    let head = json!({"type": "catchup", "epoch": epoch, "lane_id": lane.id(), "lane_name": lane.name(), "since": since, "lost": lost, "reset": reset});
    (lines, head)
}

/// The feed for the request, or the refusal: 403 while the operator has it off, 404 for a lane that does not exist.
pub fn stream(service: &Arc<Service>, query: &BTreeMap<String, String>, headers: &HeaderMap) -> Response {
    if !service.feed_enabled() {
        return detail(403, "The talkback feed is off.");
    }
    let lane = match query.get("lane").filter(|l| !l.is_empty()) {
        Some(id) => match service.lane(id) {
            Some(l) => l,
            None => return detail(404, "There is no such talkback lane."),
        },
        None => service.first(),
    };
    let last = headers.get("last-event-id").and_then(|v| v.to_str().ok()).and_then(parse_event_id);

    // Listen first, so nothing said while the catch-up is built is lost; a line heard twice is sent once (`Open::seen`).
    let (tx, rx) = mpsc::channel::<Value>(QUEUE);
    let slot = Arc::new(Mutex::new(Some(tx)));
    let (lane_id, ear_slot) = (lane.id().to_owned(), Arc::clone(&slot));
    let leave = service.subscribe(Box::new(move |e| {
        if e["lane_id"] != json!(lane_id) || !matches!(e["type"].as_str(), Some("line" | "delta" | "label" | "speakers")) {
            return;
        }
        let mut held = ear_slot.lock().unwrap_or_else(PoisonError::into_inner);
        // A reader that stopped reading, or went away, is let go: it reconnects with `Last-Event-ID` and is caught up.
        if held.as_ref().is_some_and(|tx| tx.try_send(e.clone()).is_err()) {
            *held = None;
        }
    }));

    let epoch = lane.epoch();
    let (lines, head) = opening(&lane, last);
    let mut first = VecDeque::new();
    first.push_back(frame(&head, None));
    let mut seen = 0;
    for l in &lines {
        let seq = l["seq"].as_u64().unwrap_or(0);
        seen = seen.max(seq);
        first.push_back(frame(&line_event(l, &epoch), Some(&event_id(&epoch, seq))));
    }
    first.push_back(frame(&lane.speakers_message(), None));

    let open = Open { service: Arc::clone(service), rx, first, seen, epoch, leave: Some(leave) };
    let body = futures_util::stream::unfold(open, |mut o| async move {
        if let Some(f) = o.first.pop_front() {
            return Some((Ok::<_, std::convert::Infallible>(f), o));
        }
        loop {
            // Turning the feed off lets every reader go.
            if !o.service.feed_enabled() {
                return None;
            }
            match tokio::time::timeout(HEARTBEAT, o.rx.recv()).await {
                Ok(Some(event)) => {
                    // Turned off while this waited: nothing more is sent.
                    if !o.service.feed_enabled() {
                        return None;
                    }
                    if let Some(f) = o.live(&event) {
                        return Some((Ok(f), o));
                    }
                }
                Ok(None) => return None,
                Err(_) => return Some((Ok(frame(&json!({"type": "heartbeat", "server_time": now()}), None)), o)),
            }
        }
    });
    let mut response = Response::new(Body::from_stream(body));
    let h = response.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/event-stream"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache, no-transform"));
    h.insert("x-accel-buffering", HeaderValue::from_static("no"));
    response
}
