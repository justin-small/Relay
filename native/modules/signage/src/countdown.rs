//! The countdown item (#820): "Service starts in 04:59", counting to the next opening of a named schedule. The server picks the time;
//! the screen counts by Relay's clock.

use relay_core::caps::{PlanStartsCap, PLAN_STARTS};
use relay_core::schedules;
use serde_json::{json, Value};

use crate::store::Store;

const DAY_S: i64 = 86_400;
/// While one time is open, a countdown to another one only takes the message's place this close to it.
const OVERLAP_S: i64 = 3600;

pub fn choices(all: &Value) -> Vec<Value> {
    all.as_array().into_iter().flatten().map(|s| json!({"ref": format!("{}{}", schedules::REF_PREFIX, s["id"].as_str().unwrap_or("")), "name": s["name"], "kind": "countdown"})).collect()
}

pub fn describe(all: &Value, reference: &str) -> Value {
    match schedules::find(all, reference) {
        Some(s) => json!({"name": format!("Countdown: {}", s["name"].as_str().unwrap_or("")), "thumb": "", "missing": s["enabled"] != true}),
        None => json!({"name": "Countdown: deleted schedule", "thumb": "", "missing": true}),
    }
}

/// What the player shows for countdown item `it` at `now`, or why it is skipped.
pub fn resolve(store: &Store, it: &Value, now_secs: i64) -> Result<Value, String> {
    let all = store.named_schedules();
    let Some(sched) = schedules::find(&all, it["ref"].as_str().unwrap_or("")) else { return Err("Its schedule was deleted".to_owned()) };
    if sched["enabled"] != true {
        return Err("Its schedule is switched off".to_owned());
    }
    // A service's window opens before it: the countdown is to the service itself.
    let mut at_time = sched.clone();
    at_time["plan_before"] = json!(0);
    let window_s = it["window_min"].as_i64().unwrap_or(60).saturating_mul(60);
    let planned = store.host.using::<PlanStartsCap>(PLAN_STARTS);
    let plan = |from: i64, to: i64| planned.as_ref().map_or_default(|p| (p.0)(from, to));
    let found = schedules::occurrences(&at_time, now_secs - 2 * DAY_S, now_secs + window_s + 1, &store.tz_name(), Some(&plan));
    let next = found.iter().map(|w| w.start).filter(|s| *s > now_secs && *s - now_secs <= window_s).min();
    let zero = it["zero_text"].as_str().unwrap_or("");
    let open = found.iter().filter(|w| !zero.is_empty() && w.start <= now_secs && now_secs < w.stop).map(|w| w.start).max();
    let target = match (next, open) {
        (Some(n), Some(_)) if n - now_secs <= OVERLAP_S => n,
        (_, Some(o)) => o,
        (Some(n), None) => n,
        (None, None) => return Err("Its next time is further away than the item shows".to_owned()),
    };
    Ok(json!({"type": "countdown", "target_ms": target * 1000, "heading": it["heading"], "zero_text": zero}))
}
