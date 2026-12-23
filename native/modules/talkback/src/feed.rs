//! The speaker-labelled feed (#95): `GET /stream?stream=talkback[&lane=<lane id>]`, Server-Sent Events, one lane's lines and who said them.
//!
//! The feed is separate from the caption streams: they are not touched, and nothing here is listed in `/api/targets` or on the viewer's menu. Talkback is private:
//! a guest on the viewer port needs the token a lane's PIN gives (without one the answer is the same 403 whatever else is true), and a member reads the same
//! feed signed in at `GET /talkback/member/stream` ([`crate::member`]). Either way a lane the reader may not read is answered exactly as one that does not
//! exist (#843, [`crate::access`]).
//!
//! What a reader is sent, each as `data: <json>`:
//!
//! * `{"type": "catchup", "epoch", "lane_id", "lane_name", "since", "lost", "reset"}`, first. With `Last-Event-ID` it says what the reconnect missed (`lost`
//!   lines left the ring; `reset` when the server restarted, so the reader drops the ids it holds and takes what follows as the whole story).
//! * `{"type": "line", "id", "seq", "ts", "from", "text", "lane_id", "lane_name", "speaker", "name", "confidence", "epoch"}` for each finished line. The frame
//!   carries `id: <epoch>-<seq>`, which a browser sends back as `Last-Event-ID`. `speaker`, `name` and `confidence` are `null` until a turn labels the line.
//! * `{"type": "delta", "text", ...}` while a line is being said: the words come first. An empty `text` takes them down: the line will not be finished.
//! * `{"type": "label", "id", "seq", "speaker", "name", "confidence", ...}` when a turn ends and says who spoke a line already sent.
//! * `{"type": "speakers", "speakers": [{"id", "name"}], "merged"?: {"from", "into"}}` after the catch-up and whenever a speaker first speaks, is renamed or
//!   is merged into another: a reader relabels the lines it holds by speaker id.
//! * `{"type": "state", "listening", "lane_id"}` after the speakers, and within [`LOOK`] whenever the lane stops or starts listening: `false` for a lane that is
//!   stopped or whose session failed. Why it failed is not said here.
//! * `{"type": "heartbeat", "server_time"}` every [`HEARTBEAT`] of quiet.

use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::body::Body;
use axum::http::{header, HeaderMap, HeaderValue};
use axum::response::Response;
use bytes::Bytes;
use relay_core::fanout;
use serde_json::{json, Value};
use tokio::sync::{broadcast, watch};

use crate::access::{Members, TokenId};
use crate::service::{Lane, Service};
use crate::web::detail;

/// The feed's name in `/stream?stream=<name>`.
pub const STREAM: &str = "talkback";
/// How long a quiet feed waits before it says it is still there.
pub const HEARTBEAT: Duration = Duration::from_secs(15);
/// How often a watched lane is asked whether it is still listening, once for all its readers. A session that fails says so to nobody.
pub const LOOK: Duration = Duration::from_secs(1);
/// Events a reader may fall behind by. One that falls further is let go: it reconnects and is caught up.
pub const QUEUE: usize = 256;
/// The lines a reader that has none is given.
pub const FIRST_LINES: usize = 50;
/// What a request without a good token is told.
pub const LOCKED: &str = "Enter the talkback PIN.";
/// What a request for a lane the reader may not read, or that does not exist, is told.
pub const NO_LANE: &str = "There is no such talkback lane.";
/// How often a member's stream looks again at whether their account may still read.
const RECHECK: Duration = Duration::from_secs(5);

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

/// A live event of one lane, written out once for every reader of it.
pub(crate) struct LiveFrame {
    /// A finished line's id, so one already in a reader's catch-up is not sent to it twice.
    seq: Option<u64>,
    frame: Bytes,
}

impl LiveFrame {
    pub(crate) fn new(event: &Value, epoch: &str) -> Self {
        let seq = if event["type"] == "line" { event["seq"].as_u64() } else { None };
        Self { seq, frame: frame(event, seq.map(|seq| event_id(epoch, seq)).as_deref()) }
    }
}

/// What an open feed holds. Dropping it (the reader went away) leaves the lane's listeners.
struct Open {
    service: Arc<Service>,
    rx: broadcast::Receiver<Arc<LiveFrame>>,
    /// Whether the lane is listening, and the frame that says so, shared by its readers.
    look: watch::Receiver<Option<(bool, Bytes)>>,
    /// Frames to send before anything live: the catch-up, the lines, the speakers.
    first: VecDeque<Bytes>,
    /// The newest line sent, so a line that is both in the catch-up and live is sent once.
    seen: u64,
    reader: Reader,
    lane: Arc<Lane>,
    /// What the reader was last told about the lane listening.
    listening: bool,
}

/// Who an open feed is for, and how it hears that they may no longer read.
pub(crate) enum Reader {
    /// A guest's token, and word of tokens being dropped.
    Guest { token: TokenId, revoked: watch::Receiver<u64> },
    /// A signed-in member: their account, what [`Members::mark`] said before they were checked, and when their account was last looked at.
    /// `session` names the browser sign-in that opened it, when one did.
    Member { user: i64, session: Option<String>, mark: (u64, u64), changes: watch::Receiver<Members>, looked: Instant },
}

/// Why a waiting feed woke.
enum Woke {
    /// Something that may end the feed happened.
    Look,
    /// `None`: this reader fell too far behind, or there is nothing left to hear.
    Heard(Option<Arc<LiveFrame>>),
    Lane(Option<(bool, Bytes)>),
    Quiet,
}

impl Open {
    /// Whether the reader may still be sent this lane. `look` asks the accounts again now.
    async fn allowed(&mut self, look: bool) -> bool {
        match &mut self.reader {
            Reader::Guest { token, .. } => self.service.access.may(token, self.lane.id(), Instant::now()),
            Reader::Member { user, session, mark, changes, looked } => {
                let user = *user;
                if changes.borrow().ended(user, *mark) || session.as_deref().is_some_and(|k| changes.borrow().session_over(k)) ||!self.service.members().get(self.lane.id()).is_some_and(|m| m.contains(&user)) {
                    return false;
                }
                if !look && looked.elapsed() < RECHECK {
                    return true;
                }
                *looked = Instant::now();
                self.service.shared.host.user_can(user, crate::member::PERMISSION).await
            }
        }
    }

    /// Wait for the next event, a change that may end the feed, or `until`.
    async fn wait(&mut self, until: tokio::time::Instant) -> Woke {
        // Also wake to look at a member's account again, or at a guest's token running out.
        let recheck = match &self.reader {
            Reader::Guest { .. } => RECHECK,
            Reader::Member { looked, .. } => RECHECK.saturating_sub(looked.elapsed()),
        };
        let until = until.min(tokio::time::Instant::now() + recheck);
        let ended = async {
            match &mut self.reader {
                // A revocation wakes the stream at once instead of at the next line or heartbeat.
                Reader::Guest { revoked, .. } => drop(revoked.changed().await),
                Reader::Member { changes, .. } => drop(changes.changed().await),
            }
        };
        tokio::select! {
            () = ended => Woke::Look,
            heard = self.rx.recv() => Woke::Heard(heard.ok()),
            lane = fanout::next(&mut self.look) => Woke::Lane(lane),
            () = tokio::time::sleep_until(until) => Woke::Quiet,
        }
    }

    /// The frame for a live event, or `None` for one the reader has already had.
    fn live(&mut self, heard: &LiveFrame) -> Option<Bytes> {
        if let Some(seq) = heard.seq {
            if seq <= self.seen {
                return None;
            }
            self.seen = seq;
        }
        Some(heard.frame.clone())
    }
}

/// Ask a lane whether it is listening every [`LOOK`], for all its readers at once.
async fn look(out: watch::Sender<Option<(bool, Bytes)>>, lane: Arc<Lane>) {
    let mut last = None;
    loop {
        let listening = lane.listening();
        if last != Some(listening) {
            last = Some(listening);
            out.send_replace(Some((listening, frame(&state_event(&lane, listening), None))));
        }
        tokio::time::sleep(LOOK).await;
    }
}

fn state_event(lane: &Lane, listening: bool) -> Value {
    json!({"type": "state", "listening": listening, "lane_id": lane.id()})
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

/// The guest feed for the request, or the refusal: 403 without a good token, then 404 for a lane the token does not open.
pub fn stream(service: &Arc<Service>, query: &BTreeMap<String, String>, headers: &HeaderMap) -> Response {
    // Subscribed before the token is checked, so a revocation in between is not missed.
    let revoked = service.access.watch();
    let now = Instant::now();
    let Some(token) = service.access.reader(headers, now) else {
        return detail(403, LOCKED);
    };
    let opens = service.access.opens(&token, now);
    let mine: Vec<Arc<Lane>> = service.lanes().into_iter().filter(|l| opens.contains(l.id())).collect();
    serve(service, &mine, query.get("lane").map(String::as_str), headers, Reader::Guest { token, revoked })
}

/// The feed of the lane `wanted` out of `mine`, the lanes the reader may read (the first of them if none is named).
pub(crate) fn serve(service: &Arc<Service>, mine: &[Arc<Lane>], wanted: Option<&str>, headers: &HeaderMap, reader: Reader) -> Response {
    let found = match wanted.filter(|l| !l.is_empty()) {
        Some(id) => mine.iter().find(|l| l.id() == id),
        None => mine.first(),
    };
    let Some(lane) = found.map(Arc::clone) else {
        return detail(404, NO_LANE);
    };
    let last = headers.get("last-event-id").and_then(|v| v.to_str().ok()).and_then(parse_event_id);

    // Listen first, so nothing said while the catch-up is built is lost; a line heard twice is sent once (`Open::seen`).
    // A reader that stopped reading is let go: it reconnects with `Last-Event-ID` and is caught up.
    let rx = service.hear(lane.id());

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
    let watched = Arc::clone(&lane);
    let mut shared = service.looks.subscribe((lane.id().to_owned(), Arc::as_ptr(&lane) as usize), |out| look(out, watched));
    // What the lane's readers were last told, so this one agrees with them; the lane itself when it is the first.
    let listening = shared.borrow_and_update().as_ref().map_or_else(|| lane.listening(), |(on, _)| *on);
    first.push_back(frame(&state_event(&lane, listening), None));

    let open = Open { service: Arc::clone(service), rx, look: shared, first, seen, reader, lane, listening };
    let body = futures_util::stream::unfold(open, |mut o| async move {
        // A reader who may no longer read is sent nothing more.
        if !o.allowed(false).await {
            return None;
        }
        if let Some(f) = o.first.pop_front() {
            return Some((Ok::<_, std::convert::Infallible>(f), o));
        }
        let quiet = tokio::time::Instant::now() + HEARTBEAT;
        loop {
            let woke = o.wait(quiet).await;
            if !o.allowed(matches!(woke, Woke::Look)).await {
                return None;
            }
            match woke {
                Woke::Heard(Some(heard)) => {
                    if let Some(f) = o.live(&heard) {
                        return Some((Ok(f), o));
                    }
                }
                Woke::Lane(Some((listening, f))) => {
                    if listening != o.listening {
                        o.listening = listening;
                        return Some((Ok(f), o));
                    }
                }
                Woke::Heard(None) | Woke::Lane(None) => return None,
                Woke::Quiet if tokio::time::Instant::now() >= quiet => return Some((Ok(frame(&json!({"type": "heartbeat", "server_time": now()}), None)), o)),
                Woke::Quiet | Woke::Look => {}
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
