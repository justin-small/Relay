//! Push-to-talk from a panel (#827): the words somebody says into a panel land in a talkback lane under the panel's name.
//!
//! `POST /talkback/_panel/talk` on the viewer port, one request per 100 ms of speech:
//!
//! | header | |
//! |---|---|
//! | `x-panel`, `x-talk-key` | the panel's id and the key Relay gave it when the operator let it talk |
//! | `x-talk-id` | 32 hex digits, new for every press |
//! | `x-talk-seq` | 0, 1, 2, … within a press |
//! | `x-talk-lane` | the lane, read on the first chunk |
//! | `x-talk-end: 1` | the button was let go |
//!
//! The body is mono 16-bit little-endian PCM at [`AUDIO_RATE`], at most [`CHUNK_MAX`] bytes. A talk is over when the
//! button is let go, after [`TALK_MAX_S`] seconds of audio, or after [`IDLE`] without a chunk. A chunk is taken only in
//! order and a press id only once, so a captured request cannot be played again. The key crosses the LAN in the clear,
//! the same trust as the panel's buttons; nothing is taken through remote access, and no audio is stored.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use axum::extract::{DefaultBodyLimit, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use bytes::Bytes;
use relay_core::caps::{Fed, Feed, PanelsCap,Session, SessionRequest, TranscriptionCap, AUDIO_RATE, PANELS, TRANSCRIPTION};
use serde_json::{json, Value};

use crate::routes::Ctx;
use crate::service::Lane;

/// The longest one press is heard for.
pub const TALK_MAX_S: usize = 30;
const BYTES_PER_S: usize = AUDIO_RATE as usize * 2;
const TALK_MAX_BYTES: usize = TALK_MAX_S * BYTES_PER_S;
/// The most one request may carry: a fifth of a second.
pub const CHUNK_MAX: usize = BYTES_PER_S / 5;
/// A press with no chunk for this long is over: the panel or its Wi-Fi went.
pub const IDLE: Duration = Duration::from_secs(3);
/// Silence sent after the button is let go, so the backend hears that the sentence ended.
const TAIL: Duration = Duration::from_millis(1200);
/// How long a release waits for a session still connecting, so a short message on a slow link is not thrown away.
const CONNECT_WAIT: Duration = Duration::from_secs(8);
/// Press ids remembered, so one cannot be used twice.
const SPENT_MAX: usize = 256;

/// Why a chunk was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum No {
    /// The operator has not let this panel talk, or the key is not the one it was given.
    NotAllowed,
    /// A chunk out of order, a press already used, or a chunk of a press that is over.
    Stale,
    /// Every talk Relay will open at once is in use.
    Busy,
    /// The press reached [`TALK_MAX_S`].
    TooLong,
}

struct Press {
    id: String,
    next: u64,
    bytes: usize,
    last: Instant,
}

/// The presses under way: who may send what next. No audio passes through it.
#[derive(Default)]
pub struct Presses {
    open: HashMap<String, Press>,
    spent: VecDeque<String>,
}

impl Presses {
    /// Take chunk `seq` of press `id` from `panel`, `len` bytes long. `max` is the most presses open at once.
    /// `Ok(true)` for the first chunk of a press.
    pub fn chunk(&mut self, panel: &str, id: &str, seq: u64, len: usize, max: usize, now: Instant) -> Result<bool, No> {
        if let Some(p) = self.open.get_mut(panel).filter(|p| p.id == id) {
            if seq != p.next {
                return Err(No::Stale);
            }
            if p.bytes.saturating_add(len) > TALK_MAX_BYTES {
                return Err(No::TooLong);
            }
            p.next += 1;
            p.bytes += len;
            p.last = now;
            return Ok(false);
        }
        if seq != 0 || self.spent.iter().any(|s| s == id) {
            return Err(No::Stale);
        }
        // A new press replaces the panel's old one, which the caller has closed.
        if !self.open.contains_key(panel) && self.open.len() >= max {
            return Err(No::Busy);
        }
        if self.spent.len() >= SPENT_MAX {
            self.spent.pop_front();
        }
        self.spent.push_back(id.to_owned());
        self.open.insert(panel.to_owned(), Press { id: id.to_owned(), next: 1, bytes: len, last: now });
        Ok(true)
    }

    /// Forget the panel's press, if it is `id`.
    pub fn end(&mut self, panel: &str, id: &str) -> bool {
        let ours = self.open.get(panel).is_some_and(|p| p.id == id);
        if ours {
            self.open.remove(panel);
        }
        ours
    }

    /// Whether the panel's press `id` has had nothing for [`IDLE`].
    pub fn idle(&self, panel: &str, id: &str, now: Instant) -> Option<bool> {
        self.open.get(panel).filter(|p| p.id == id).map(|p| now.saturating_duration_since(p.last) >= IDLE)
    }

    /// Seconds the panel's press has left.
    pub fn left_s(&self, panel: &str) -> usize {
        self.open.get(panel).map_or(0, |p| TALK_MAX_BYTES.saturating_sub(p.bytes) / BYTES_PER_S)
    }
}

struct Live {
    id: String,
    session: Arc<dyn Session>,
    feed: Arc<Feed>,
}

#[derive(Default)]
pub struct Talks {
    presses: Mutex<Presses>,
    live: Mutex<HashMap<String, Live>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Talks {
    /// Close the panel's press `id`: a moment of silence, then the session.
    fn close(self: &Arc<Self>, panel: &str, id: &str) {
        lock(&self.presses).end(panel, id);
        let live = {
            let mut all = lock(&self.live);
            if all.get(panel).is_some_and(|l| l.id == id) { all.remove(panel) } else { None }
        };
        if let Some(live) = live {
            tokio::spawn(async move {
                (live.feed)(&vec![0; BYTES_PER_S * 6 / 5]);
                // A session still connecting has the words waiting: give it time to take them.
                let until = Instant::now() + CONNECT_WAIT;
                while live.session.state().0 == "connecting" && Instant::now() < until {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
                tokio::time::sleep(TAIL).await;
                live.session.stop().await;
            });
        }
    }

    /// End a press that stops arriving.
    fn watch(self: &Arc<Self>, panel: String, id: String) {
        let talks = Arc::clone(self);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_millis(500)).await;
                let idle = lock(&talks.presses).idle(&panel, &id, Instant::now());
                match idle {
                    Some(false) => {}
                    Some(true) => return talks.close(&panel, &id),
                    None => return,
                }
            }
        });
    }
}

fn same_key(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |d, (x, y)| d | (x ^ y)) == 0
}

fn hex32(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn answer(status: StatusCode, body: Value) -> Response {
    (status, Json(body)).into_response()
}

fn no(why: No) -> Response {
    let (status, code) = match why {
        No::NotAllowed => (StatusCode::FORBIDDEN, "not_allowed"),
        No::Stale => (StatusCode::CONFLICT, "stale"),
        No::Busy => (StatusCode::CONFLICT, "busy"),
        No::TooLong => (StatusCode::CONFLICT, "too_long"),
    };
    answer(status, json!({"ok": false, "code": code}))
}

async fn open(c: &Ctx, lane: &Arc<Lane>, who: String) -> Result<Fed, Response> {
    let failed = || answer(StatusCode::CONFLICT, json!({"ok": false, "code": "no_transcription"}));
    let cap = c.host.using::<TranscriptionCap>(TRANSCRIPTION).ok_or_else(failed)?;
    if cap.0.demo() {
        return Err(failed());
    }
    let entry = lane.entry();
    let heard = Arc::clone(lane);
    let request = SessionRequest {
        name: format!("talk {who}"),
        lane: 0,
        backend: entry.backend,
        language: entry.source_language,
        on_delta: Arc::new(|_| {}),
        on_final: Arc::new(move |text| heard.panel_line(&who, text)),
        on_turn: None,
        on_merge: None,
        on_audio: None,
    };
    cap.0.open_fed(request).await.map_err(|_| failed())
}

fn header<'a>(headers: &'a HeaderMap, name: &str) -> &'a str {
    headers.get(name).and_then(|v| v.to_str().ok()).unwrap_or("")
}

/// What one request says it is, before anyone checks who sent it.
pub struct Request<'a> {
    pub panel: &'a str,
    pub key: &'a str,
    pub id: &'a str,
    /// `None` when `x-talk-seq` is not a number.
    pub seq: Option<u64>,
    pub lane: &'a str,
    pub end: bool,
}

/// Read a request's headers, `header` giving `""` for one that is not there, and check its body's length.
/// `None` for one that cannot be a chunk.
pub fn request<'a>(header: impl Fn(&str) -> &'a str, len: usize) -> Option<Request<'a>> {
    let (panel, id) = (header("x-panel"), header("x-talk-id"));
    if !hex32(panel) || !hex32(id) || len > CHUNK_MAX || !len.is_multiple_of(2) {
        return None;
    }
    let seq = header("x-talk-seq").parse().ok();
    Some(Request { panel, key: header("x-talk-key"), id, seq, lane: header("x-talk-lane"), end: header("x-talk-end") == "1" })
}

async fn talk(State((c, talks)): State<(Ctx, Arc<Talks>)>, headers: HeaderMap, body: Bytes) -> Response {
    if ["cf-ray", "cf-connecting-ip", "cf-visitor"].iter().any(|h| headers.contains_key(*h)) {
        return no(No::NotAllowed);
    }
    let Some(Request { panel, key, id, seq, lane, end }) = request(|n| header(&headers, n), body.len()) else {
        return answer(StatusCode::BAD_REQUEST, json!({"ok": false, "code": "bad_request"}));
    };
    let Some(panels) = c.host.using::<PanelsCap>(PANELS) else { return no(No::NotAllowed) };
    if !panels.0.talk_key(panel).is_some_and(|k| same_key(&k, key)) {
        return no(No::NotAllowed);
    }
    let Some(seq) = seq else { return no(No::Stale) };
    let max = c.host.using::<TranscriptionCap>(TRANSCRIPTION).map_or(0, |t| t.0.max_sessions());
    let taken = lock(&talks.presses).chunk(panel, id, seq, body.len(), max, Instant::now());
    let first = match taken {
        Ok(first) => first,
        Err(why) => {
            if why == No::TooLong {
                talks.close(panel, id);
            }
            return no(why);
        }
    };
    if first {
        // The press this one replaces.
        let old = lock(&talks.live).remove(panel);
        if let Some(old) = old {
            // Not waited for: the panel gives up on an answer after two seconds.
            tokio::spawn(async move { old.session.stop().await });
        }
        let Some(lane) = c.service.lane(lane) else {
            talks.close(panel, id);
            return answer(StatusCode::NOT_FOUND, json!({"ok": false, "code": "no_lane"}));
        };
        let name = panels.0.display_name(panel);
        let who = if name.is_empty() { "Panel".to_owned() } else { name };
        match open(&c, &lane, who).await {
            Ok((session, feed)) => {
                lock(&talks.live).insert(panel.to_owned(), Live { id: id.to_owned(), session, feed: Arc::new(feed) });
                talks.watch(panel.to_owned(), id.to_owned());
            }
            Err(refusal) => {
                talks.close(panel, id);
                return refusal;
            }
        }
    }
    let live = lock(&talks.live).get(panel).filter(|l| l.id == id).map(|l| (Arc::clone(&l.session), Arc::clone(&l.feed)));
    let Some((session, feed)) = live else { return no(No::Stale) };
    // Taking audio is not hearing it: a session that has failed is said so, not fed.
    if matches!(session.state().0, "error" | "reconnecting") {
        talks.close(panel, id);
        return answer(StatusCode::CONFLICT, json!({"ok": false, "code": "no_transcription"}));
    }
    if !body.is_empty() {
        feed(&body);
    }
    let left_s = lock(&talks.presses).left_s(panel);
    if end {
        talks.close(panel, id);
    }
    answer(StatusCode::OK, json!({"ok": true, "left_s": left_s}))
}

pub fn router(c: Ctx) -> Router {
    Router::new().route("/talkback/_panel/talk", post(talk)).layer(DefaultBodyLimit::max(CHUNK_MAX)).with_state((c, Arc::new(Talks::default())))
}
