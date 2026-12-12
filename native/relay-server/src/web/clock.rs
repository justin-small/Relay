//! The clock feed (#222): what a panel's Clock view needs to tell the time, count down to the next service and time the speaker.
//!
//! ```text
//! GET /stream?stream=clock&panel=<id>
//!
//! {"type": "clock", "utc_offset_s": -18000, "next": {"name": "Sunday", "starts_at": 1794590000},
//!  "speaker": {"id": "12", "title": "Message", "left_s": 312.4}, "amber_s": 120, "red_s": 30, "server_time": 1794589000.2}
//! ```
//!
//! The panel counts the time itself between messages. `utc_offset_s` is Relay's one time zone as of `server_time`. `next` is the
//! earliest start still to come of the schedules picked for the engine; a schedule that follows Planning Center counts to the service
//! time itself, not to the early start of its window. `speaker` is the time left of the plan item that is LIVE, while a module offers
//! it. The thresholds are the panel's own, set in admin.
//!
//! Each message is the whole state: one when something changes and again every [`status::TICK`].

use std::sync::{Arc, Mutex, PoisonError};

use axum::response::Response;
use relay_core::caps::ItemLeft;
use relay_core::fanout::{self, Fanout, Framed, Sent};
use tokio::sync::watch;
use relay_core::hub::sse_frame;
use relay_core::schedules::{self, PlanSource};
use relay_core::Shutdown;
use serde_json::{json, Value};

use crate::status;
use crate::streams::event_stream;

pub const STREAM: &str = "clock";
/// The thresholds of a panel with none of its own, as the ProPresenter timers have them.
pub const AMBER_S: f64 = 120.0;
pub const RED_S: f64 = 30.0;
/// How far ahead a service is counted down to.
const AHEAD_S: i64 = 8 * 86_400;

/// The earliest start after `now` (UTC epoch seconds) of the enabled schedules, with the name of the schedule.
///
/// Each occurrence is read on its own, not merged: a second service that starts as the first one's window ends is still counted down to.
pub fn next_start(scheds: &[Value], now: i64, tz: &str, plan: PlanSource<'_>) -> Option<(String, i64)> {
    scheds
        .iter()
        .filter(|s| s["enabled"] == true)
        .flat_map(|s| {
            let mut at_service = s.clone();
            at_service["plan_before"] = json!(0);
            schedules::occurrences(&at_service, now, now + AHEAD_S, tz, plan)
        })
        .filter(|w| w.start > now)
        .min_by_key(|w| w.start)
        .map(|w| (w.names.first().cloned().unwrap_or_default(), w.start))
}

/// Seconds Relay's time zone is ahead of UTC at `now`.
pub fn utc_offset_s(now: i64, tz: &str) -> i64 {
    let minute = now.div_euclid(60);
    let (date, local) = schedules::local_of_utc(minute, tz);
    (date.days() * 1440 + local - minute) * 60
}

/// One message. `thresholds` is the panel's own `{"amber_s", "red_s"}`, either of which may be missing.
pub fn payload(now: f64, scheds: &[Value], tz: &str, plan: PlanSource<'_>, thresholds: Option<&Value>, speaker: Option<&ItemLeft>) -> Value {
    #[allow(clippy::cast_possible_truncation, reason = "epoch seconds")]
    let next = next_start(scheds, now.floor() as i64, tz, plan);
    message(now, tz, next, thresholds, speaker)
}

/// [`payload`] with the next start already found.
fn message(now: f64, tz: &str, next: Option<(String, i64)>, thresholds: Option<&Value>, speaker: Option<&ItemLeft>) -> Value {
    #[allow(clippy::cast_possible_truncation, reason = "epoch seconds")]
    let at = now.floor() as i64;
    // Whole numbers on the wire: the panel reads them as such.
    #[allow(clippy::cast_possible_truncation, reason = "thresholds are under a day")]
    let own = |key: &str, default: f64| thresholds.and_then(|t| t[key].as_f64()).unwrap_or(default).max(0.0).round() as i64;
    let amber = own("amber_s", AMBER_S);
    json!({
        "type": "clock",
        "utc_offset_s": utc_offset_s(at, tz),
        "next": next.map(|(name, starts_at)| json!({"name": name, "starts_at": starts_at})),
        "speaker": speaker.map(|s| json!({"id": s.id, "title": s.title, "left_s": s.left_s})),
        "amber_s": amber,
        "red_s": own("red_s", RED_S).min(amber),
        "server_time": now,
    })
}

/// What counts as a change: everything but the two things that move by themselves.
pub fn signature(msg: &Value) -> String {
    let mut shown = msg.clone();
    if let Some(o) = shown.as_object_mut() {
        o.remove("server_time");
        if let Some(speaker) = o.get_mut("speaker").and_then(Value::as_object_mut) {
            speaker.remove("left_s");
        }
    }
    shown.to_string()
}

/// What makes two panels' messages the same one.
#[derive(Clone, PartialEq, Eq, Hash, Default)]
pub struct Key {
    pub service_type: String,
    /// The panel's own thresholds as JSON, `""` for none.
    pub thresholds: String,
}

/// The next start as last found, and the second it was found in.
type Found = Option<(i64, Option<(String, i64)>)>;

/// The open clock feeds, shared by the panels whose messages are the same.
#[derive(Default)]
pub struct Feeds {
    live: Arc<Fanout<Key, Framed>>,
    found: Mutex<Found>,
}

impl Feeds {
    /// [`payload`], with the eight-day scan for the next start made once a second however many feeds there are.
    pub fn read(&self, now: f64, scheds: &[Value], tz: &str, plan: PlanSource<'_>, thresholds: Option<&Value>, speaker: Option<&ItemLeft>) -> Value {
        #[allow(clippy::cast_possible_truncation, reason = "epoch seconds")]
        let at = now.floor() as i64;
        let mut found = self.found.lock().unwrap_or_else(PoisonError::into_inner);
        let next = match &*found {
            Some((then, next)) if *then == at => next.clone(),
            _ => {
                let next = next_start(scheds, at, tz, plan);
                *found = Some((at, next.clone()));
                next
            }
        };
        drop(found);
        message(now, tz, next, thresholds, speaker)
    }
}

/// How a feed asks which message its panel gets, and for that message.
pub struct Source {
    pub key: Box<dyn Fn() -> Key + Send + Sync>,
    pub read: Box<dyn Fn(&Key) -> Value + Send + Sync>,
}

fn framed(source: &Source, key: &Key) -> Framed {
    let msg = (source.read)(key);
    Framed { sig: Arc::from(signature(&msg)), frame: sse_frame(&msg, None) }
}

async fn produce(out: watch::Sender<Option<Framed>>, source: Arc<Source>, key: Key, shutdown: Shutdown) {
    let (mut last, mut sent): (Option<Arc<str>>, tokio::time::Instant) = (None, tokio::time::Instant::now());
    loop {
        let next = framed(&source, &key);
        if last.as_ref() != Some(&next.sig) || sent.elapsed() >= status::TICK {
            (last, sent) = (Some(Arc::clone(&next.sig)), tokio::time::Instant::now());
            out.send_replace(Some(next));
        }
        tokio::select! {
            () = tokio::time::sleep(status::POLL) => {}
            () = shutdown.wait() => break,
        }
    }
}

/// One panel's event stream. A panel whose settings change moves to the other shared message within [`status::POLL`].
pub fn feed(feeds: Arc<Feeds>, source: Arc<Source>, shutdown: Shutdown) -> Response {
    event_stream(move |tx| async move {
        'key: loop {
            let key = (source.key)();
            let mut shared = feeds.live.subscribe(key.clone(), |out| produce(out, Arc::clone(&source), key.clone(), shutdown.clone()));
            shared.borrow_and_update();
            // This panel's own first message, so the time in it is now.
            let first = framed(&source, &key);
            let mut sent = Sent::new(&first);
            if tx.send(first.frame).await.is_err() {
                break;
            }
            let mut look = tokio::time::interval(status::POLL);
            loop {
                tokio::select! {
                    got = fanout::next(&mut shared) => match got {
                        Some(f) => if sent.wants(&f, status::POLL) && tx.send(f.frame).await.is_err() { break 'key },
                        None => break 'key,
                    },
                    _ = look.tick() => if (source.key)() != key { continue 'key },
                    () = tx.closed() => break 'key,
                    () = shutdown.wait() => break 'key,
                }
            }
        }
    })
}
