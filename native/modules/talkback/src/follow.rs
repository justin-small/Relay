//! Talkback starts and stops with the schedule (#841).
//!
//! A lane that follows the schedule listens from `lead_min` minutes before a service starts until `stop_min` minutes after it ends. The services are the
//! windows of the schedules the operator picked for the engine, which core hands over as `core.schedule_windows` (`relay_core::schedules::windows`, days
//! and clock times read there by `relay_core::timewin`); this module keeps no copy of the day logic.
//!
//! The rules, in the order they bite (the engine's own scheduler has the same ones, `relay-server/src/scheduler.rs`):
//!
//! - Inside a stretch and not listening: start. A start that is refused (the bus is off, a key is missing) is shown on the panel with its reason and tried
//!   again on the next tick for as long as the stretch lasts.
//! - Services that overlap or touch, once widened by the lead and the delay, are one stretch: the lane keeps listening between them.
//! - The operator stops a lane the schedule started: it stays stopped until the next stretch. Starting it again by hand ends the hold.
//! - A lane the operator started by hand **before** a stretch is not stopped when the stretch ends, unless the lane's "also stop it" is on. One started by
//!   hand during a stretch is stopped at its end, as the captions' scheduler does.
//! - A service edited, moved or deleted while its lane listens never cuts the lane off: it is released to the operator to stop by hand. One that ends
//!   normally stops the lane after the delay.
//! - Every automatic start and stop is written to the audit log with the services that caused it.
//!
//! The decision is [`decide`], a function of the stretches, the time and what it last decided, so a test moves the clock instead of waiting.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use relay_core::caps::{ScheduleWindowsCap, SCHEDULE_WINDOWS};
use relay_core::schedules::Window;
use serde_json::{json, Value};
use tokio::task::JoinHandle;

use crate::service::Service;
use crate::settings::LaneSettings;

/// How often the schedule is read.
pub const TICK: Duration = Duration::from_secs(5);
/// How often a lane whose session gave up is tried again: a refused key stays refused until somebody changes it.
const RETRY_S: i64 = 120;
/// How far ahead services are read, for the next start shown on the panel.
const LOOKAHEAD_S: i64 = 12 * 3600;

/// The time now, UTC epoch seconds. A test gives its own.
pub type Clock = Arc<dyn Fn() -> i64 + Send + Sync>;

pub fn wall() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// A stretch of time a lane should be listening: services widened by the lead and the delay, joined where they touch or overlap. `[start, stop)`, UTC
/// epoch seconds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    pub start: i64,
    pub stop: i64,
    /// The services behind it, for the audit log and the panel.
    pub names: Vec<String>,
}

/// The stretches for `windows`, in order.
pub fn spans(windows: &[Window], lead_min: i64, stop_min: i64) -> Vec<Span> {
    let mut raw: Vec<Span> = windows
        .iter()
        .filter(|w| w.stop > w.start)
        .map(|w| Span { start: w.start.saturating_sub(lead_min.saturating_mul(60)), stop: w.stop.saturating_add(stop_min.saturating_mul(60)), names: w.names.clone() })
        .collect();
    raw.sort_by_key(|s| (s.start, s.stop));
    let mut out: Vec<Span> = Vec::new();
    for s in raw {
        match out.last_mut() {
            Some(last) if s.start <= last.stop => {
                last.stop = last.stop.max(s.stop);
                for n in s.names {
                    if !last.names.contains(&n) {
                        last.names.push(n);
                    }
                }
            }
            _ => out.push(s),
        }
    }
    out
}

/// The stretch `now` is inside.
pub fn current(spans: &[Span], now: i64) -> Option<&Span> {
    spans.iter().find(|s| s.start <= now && now < s.stop)
}

/// What the schedule has done to one lane so far.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Memory {
    /// The end of the stretch whose lane this is managing, or `None` when the lane belongs to the operator.
    pub owned_until: Option<i64>,
    /// The services of that stretch.
    pub names: Vec<String>,
    /// The start of the stretch the operator stopped the lane inside.
    pub held: Option<i64>,
    /// Now was inside a stretch at the last tick.
    pub was_active: bool,
    /// The lane was already listening when this stretch opened, so the operator started it and the schedule leaves it alone.
    pub manual: bool,
    /// When a lane whose session had given up was last started again.
    pub retried: Option<i64>,
}

/// What to do with a lane now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Nothing,
    /// Start it; if that works, the schedule owns it until `until`.
    Start { until: i64 },
    /// Stop it: its stretch is over.
    Stop,
    /// Its stretch went away before its end; the lane keeps listening and is the operator's.
    Release,
}

/// The decision. `running`: the lane is listening. `also_stop`: the lane's setting. Updates `mem`; a [`Action::Start`] is recorded by the caller only once the
/// start worked (a refused one leaves `mem` as it was, so it is tried again).
pub fn decide(spans: &[Span], now: i64, running: bool, also_stop: bool, mem: &mut Memory) -> Action {
    let Some(s) = current(spans, now) else {
        mem.was_active = false;
        mem.manual = false;
        mem.held = None;
        return match (running, mem.owned_until.take()) {
            (true, Some(until)) if now >= until => Action::Stop,
            (true, Some(_)) => Action::Release,
            _ => Action::Nothing,
        };
    };
    let was_active = std::mem::replace(&mut mem.was_active, true);
    if running {
        if !was_active && mem.owned_until.is_none() {
            // It was already listening when the stretch opened: the operator's, unless they said the schedule may stop it too.
            mem.manual = !also_stop;
        }
        // Ours already, started by hand during this stretch, or the operator's that the schedule may stop too.
        if mem.owned_until.is_some() || !mem.manual {
            mem.owned_until = Some(s.stop);
            mem.names.clone_from(&s.names);
        }
        mem.held = None;
        return Action::Nothing;
    }
    mem.manual = false;
    if mem.owned_until.take().is_some() {
        // It was ours and it is not listening: the operator stopped it. Leave it until the next stretch.
        mem.held = Some(s.start);
        return Action::Nothing;
    }
    if mem.held == Some(s.start) {
        return Action::Nothing;
    }
    Action::Start { until: s.stop }
}

/// "Sunday Service, Rehearsal", or a plain word when a window has no name.
fn label(names: &[String]) -> String {
    if names.is_empty() { "a service".to_owned() } else { names.join(", ") }
}

/// Everything the schedule keeps about the lanes.
#[derive(Default)]
pub struct Follower {
    memory: Mutex<HashMap<String, Memory>>,
    /// What each lane's card shows of the schedule, as of the last tick.
    views: Mutex<HashMap<String, Value>>,
    /// The reason a start was last refused, per lane, so a refusal that repeats every tick is logged once.
    refusals: Mutex<HashMap<String, String>>,
    task: Mutex<Option<JoinHandle<()>>>,
}

impl Follower {
    /// What a lane's card shows: whether it follows the schedule, whether a stretch is open, when the next starts, and why a start was refused.
    pub fn view(&self, id: &str) -> Value {
        self.views.lock().unwrap_or_else(PoisonError::into_inner).get(id).cloned().unwrap_or_else(|| json!({"follow": false}))
    }

    fn set_view(&self, id: &str, v: Value) {
        self.views.lock().unwrap_or_else(PoisonError::into_inner).insert(id.to_owned(), v);
    }

    /// Stop ticking (the module is stopping).
    pub fn abort(&self) {
        if let Some(t) = self.task.lock().unwrap_or_else(PoisonError::into_inner).take() {
            t.abort();
        }
    }
}

/// The lane's card: what the panel says of the schedule.
fn card(e: &LaneSettings, spans: &[Span], now: i64, refused: Option<&str>, owned: bool) -> Value {
    let now_span = current(spans, now);
    let next = spans.iter().find(|s| s.start > now);
    json!({
        "follow": true,
        "active": now_span.is_some(),
        "owned": owned,
        "until": now_span.map(|s| s.stop),
        "services": now_span.map_or_else(Vec::new, |s| s.names.clone()),
        "next_start": next.map(|s| s.start),
        "next_services": next.map_or_else(Vec::new, |s| s.names.clone()),
        "lead_min": e.lead_min,
        "stop_min": e.stop_min,
        "refused": refused,
    })
}

impl Service {
    /// Read the schedule once, at `now`, and start or stop each lane that follows it.
    pub async fn follow_tick(self: &Arc<Self>, now: i64) {
        let follower = &self.shared.follower;
        let cap = self.shared.host.using::<ScheduleWindowsCap>(SCHEDULE_WINDOWS);
        let lanes = self.lanes();
        {
            let ids: Vec<String> = lanes.iter().map(|l| l.id().to_owned()).collect();
            follower.memory.lock().unwrap_or_else(PoisonError::into_inner).retain(|k, _| ids.contains(k));
            follower.refusals.lock().unwrap_or_else(PoisonError::into_inner).retain(|k, _| ids.contains(k));
            follower.views.lock().unwrap_or_else(PoisonError::into_inner).retain(|k, _| ids.contains(k));
        }
        for lane in lanes {
            let e = lane.entry();
            let id = lane.id().to_owned();
            let Some(cap) = cap.as_ref().filter(|_| e.follow) else {
                // Not following (or no schedule to follow): what the schedule did to this lane is forgotten, and the lane is the operator's.
                follower.memory.lock().unwrap_or_else(PoisonError::into_inner).remove(&id);
                follower.refusals.lock().unwrap_or_else(PoisonError::into_inner).remove(&id);
                follower.set_view(&id, json!({"follow": e.follow, "missing": e.follow, "refused": null}));
                continue;
            };
            let windows = (cap.0)(now - e.stop_min * 60 - 60, now + LOOKAHEAD_S);
            let all = spans(&windows, e.lead_min, e.stop_min);
            let mut running = lane.running();
            // A lane the schedule holds whose session gave up (a refused key, say) is started again, at most every RETRY_S.
            if lane.gave_up() && current(&all, now).is_some() {
                let again = {
                    let mut m = follower.memory.lock().unwrap_or_else(PoisonError::into_inner);
                    m.get_mut(&id).is_some_and(|mem| {
                        let due = mem.owned_until.is_some() && mem.retried.is_none_or(|at| now - at >= RETRY_S);
                        if due {
                            mem.retried = Some(now);
                            mem.owned_until = None;
                        }
                        due
                    })
                };
                if again {
                    lane.stop().await;
                    running = false;
                }
            }
            let (action, mut mem) = {
                let mut m = follower.memory.lock().unwrap_or_else(PoisonError::into_inner);
                let mem = m.entry(id.clone()).or_default();
                let action = decide(&all, now, running, e.also_stop, mem);
                (action, mem.clone())
            };
            let mut refused: Option<String> = None;
            match action {
                Action::Nothing => {}
                Action::Release => tracing::info!("talkback: the service behind lane {} went away; the lane keeps listening until it is stopped by hand", e.name),
                Action::Start { until } => {
                    let names = current(&all, now).map_or_else(Vec::new, |s| s.names.clone());
                    match lane.start().await {
                        Ok(_) => {
                            mem.owned_until = Some(until);
                            mem.names.clone_from(&names);
                            self.shared.host.record("talkback.auto_start", &format!("Started talkback lane {} for {}", e.name, label(&names)), &e.name).await;
                        }
                        Err(r) => refused = Some(r.message),
                    }
                }
                Action::Stop => {
                    lane.stop().await;
                    self.shared.host.record("talkback.auto_stop", &format!("Stopped talkback lane {} after {}", e.name, label(&mem.names)), &e.name).await;
                    mem.names.clear();
                }
            }
            follower.memory.lock().unwrap_or_else(PoisonError::into_inner).insert(id.clone(), mem.clone());
            {
                let mut r = follower.refusals.lock().unwrap_or_else(PoisonError::into_inner);
                match &refused {
                    Some(why) if r.get(&id) != Some(why) => {
                        tracing::warn!("talkback: lane {} did not start with the schedule: {why}", e.name);
                        r.insert(id.clone(), why.clone());
                    }
                    Some(_) => {}
                    None => {
                        // A refusal stays on the card while the stretch lasts and the lane is still not listening.
                        if lane.running() || current(&all, now).is_none() {
                            r.remove(&id);
                        }
                    }
                }
                refused = r.get(&id).cloned();
            }
            follower.set_view(&id, card(&e, &all, now, refused.as_deref(), mem.owned_until.is_some()));
        }
    }

    /// Tick on `clock` until the module stops or the server shuts down.
    pub fn follow(self: &Arc<Self>, clock: Clock) {
        let me = Arc::clone(self);
        let task = tokio::spawn(async move {
            loop {
                me.follow_tick(clock()).await;
                tokio::select! {
                    () = me.shared.host.shutdown.wait() => break,
                    () = tokio::time::sleep(TICK) => {}
                }
            }
        });
        if let Some(old) = self.shared.follower.task.lock().unwrap_or_else(PoisonError::into_inner).replace(task) {
            old.abort();
        }
    }
}
