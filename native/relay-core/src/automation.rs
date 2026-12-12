//! Automation (#933): trigger, condition, action rules. What a module can be told to do and what it can report are offered as capabilities
//! (`automation.action.<id>`, `automation.trigger.<kind>`), so core runs them without naming a module. This file holds those two offers,
//! the event a module announces, and the parts of a rule that decide without touching anything: reading a saved rule, whether an event
//! matches it, and the limits that stop rules setting each other off for ever. The server runs them (`relay-server`'s `automation`).

use std::collections::{BTreeMap, VecDeque};

use serde_json::{json, Value};

use crate::caps::TagActionFn;
use crate::timewin;

/// Announced with `{"kind": "<trigger>", "value": "<what>"}` when something a rule may watch happens.
pub const EVENT: &str = "automation.event";
/// Prefix of the capability a part of Relay provides for one thing a rule can do: `automation.action.<id>`.
pub const ACTION: &str = "automation.action.";
/// Prefix of the capability a part of Relay provides for one thing a rule can watch: `automation.trigger.<kind>`.
pub const TRIGGER: &str = "automation.trigger.";

pub type ChoicesFn = dyn Fn() -> Vec<String> + Send + Sync;

/// One thing a rule can do, offered while it can be done.
pub struct Action {
    /// What the page calls it.
    pub label: &'static str,
    /// The permission a person needs to put it in a rule.
    pub permission: &'static str,
    /// What its value is, for the page; empty when it takes none.
    pub takes: &'static str,
    /// Values to offer; other text may still be typed.
    pub choices: Box<ChoicesFn>,
    pub run: Box<TagActionFn>,
}

/// One thing a rule can watch, offered while it can happen.
pub struct Trigger {
    pub label: &'static str,
    /// Values it is known to report, for the page.
    pub values: Box<ChoicesFn>,
}

impl Trigger {
    /// A trigger with no list of values.
    #[must_use]
    pub fn plain(label: &'static str) -> Self {
        Self { label, values: Box::new(Vec::new) }
    }
}

/// Offer an action as `automation.action.<id>` under `owner`, who withdraws it.
pub fn offer_action(host: &crate::Host, owner: &str, id: &str, action: Action) {
    host.provide(owner, &format!("{ACTION}{id}"), std::sync::Arc::new(action));
}

/// Offer a trigger as `automation.trigger.<kind>` under `owner`.
pub fn offer_trigger(host: &crate::Host, owner: &str, kind: &str, trigger: Trigger) {
    host.provide(owner, &format!("{TRIGGER}{kind}"), std::sync::Arc::new(trigger));
}

/// Tell the rules something happened. Does nothing when no server listens.
pub fn event(host: &crate::Host, kind: &str, value: &str) {
    host.announce(EVENT, &json!({"kind": kind, "value": value}).to_string());
}

// -- rules ------------------------------------------------------------------------------------------------------------------

pub const MAX_RULES: usize = 100;
pub const MAX_ACTIONS: usize = 10;
pub const TEXT_MAX: usize = 200;
pub const COOLDOWN_DEFAULT_S: i64 = 5;
pub const COOLDOWN_MAX_S: i64 = 3600;
/// How many times one thing may set off another through rules before it stops.
pub const MAX_HOPS: u32 = 3;
/// Rules fired across all of them in [`WINDOW_S`].
pub const MAX_PER_WINDOW: usize = 30;
pub const WINDOW_S: f64 = 60.0;

fn text(v: &Value) -> String {
    v.as_str().unwrap_or("").trim().chars().take(TEXT_MAX).collect()
}

fn name_like(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '_')
}

/// A rule as it is stored, or the sentence saying what is wrong with it. `new_id` names a rule that has no id yet.
///
/// # Errors
/// A fixed sentence naming the part that cannot be saved.
pub fn clean_rule(raw: &Value, new_id: impl FnOnce() -> String) -> Result<Value, &'static str> {
    let name = text(&raw["name"]);
    if name.is_empty() {
        return Err("Give every rule a name.");
    }
    let kind = text(&raw["trigger"]["kind"]);
    if !name_like(&kind) {
        return Err("Choose what starts every rule.");
    }
    let when = &raw["when"];
    let only = match when["only"].as_str().unwrap_or("any") {
        only @ ("any" | "service" | "rehearsal") => only,
        _ => return Err("Choose service, rehearsal or both."),
    };
    let mut days: Vec<i64> = when["days"].as_array().into_iter().flatten().filter_map(Value::as_i64).filter(|d| (0..7).contains(d)).collect();
    days.sort_unstable();
    days.dedup();
    let (from, to) = (text(&when["from"]), text(&when["to"]));
    let (from, to) = match (from.is_empty(), to.is_empty()) {
        (true, true) => (String::new(), String::new()),
        (false, false) => match (timewin::clean_clock_str(&from, false), timewin::clean_clock_str(&to, false)) {
            (Some(from), Some(to)) if from != to => (from, to),
            _ => return Err("Give the time window two different times of day."),
        },
        _ => return Err("Give the time window both a start and an end."),
    };
    let last_kind = text(&when["last"]["kind"]);
    let last = if last_kind.is_empty() {
        Value::Null
    } else if name_like(&last_kind) && !text(&when["last"]["value"]).is_empty() {
        json!({"kind": last_kind, "value": text(&when["last"]["value"])})
    } else {
        return Err("Say what the last value must be.");
    };
    let steps = raw["actions"].as_array().map_or_default(Vec::as_slice);
    if steps.is_empty() {
        return Err("Give every rule at least one action.");
    }
    if steps.len() > MAX_ACTIONS {
        return Err("A rule can have at most 10 actions.");
    }
    let mut actions = Vec::new();
    for step in steps {
        let action = text(&step["action"]);
        if !name_like(&action) {
            return Err("Choose every action.");
        }
        actions.push(json!({"action": action, "value": text(&step["value"])}));
    }
    let id = text(&raw["id"]);
    let id = if !id.is_empty() && id.len() <= 32 && id.chars().all(|c| c.is_ascii_alphanumeric()) { id } else { new_id() };
    Ok(json!({
        "id": id,
        "name": name,
        "enabled": raw["enabled"] != false,
        "trigger": {"kind": kind, "value": text(&raw["trigger"]["value"])},
        "when": {"only": only, "days": days, "from": from, "to": to, "last": last},
        "actions": actions,
        "rehearsal_live": raw["rehearsal_live"] == true,
        "cooldown_s": raw["cooldown_s"].as_i64().unwrap_or(COOLDOWN_DEFAULT_S).clamp(1, COOLDOWN_MAX_S),
    }))
}

/// When an event happened, for a rule's conditions. `last` holds the newest value of each trigger kind.
pub struct Moment<'a> {
    pub rehearsal: bool,
    pub date: timewin::Date,
    pub minute: i64,
    pub last: &'a BTreeMap<String, String>,
}

/// Whether a cleaned rule is set off by `kind` = `value` at `now`.
#[must_use]
pub fn matches(rule: &Value, kind: &str, value: &str, now: &Moment<'_>) -> bool {
    let trigger = &rule["trigger"];
    let want = trigger["value"].as_str().unwrap_or("");
    if rule["enabled"] != true || trigger["kind"] != kind || !(want.is_empty() || crate::text::same_name(want, value)) {
        return false;
    }
    let when = &rule["when"];
    match when["only"].as_str() {
        Some("service") if now.rehearsal => return false,
        Some("rehearsal") if !now.rehearsal => return false,
        _ => {}
    }
    if let Some(last) = when["last"].as_object() {
        let seen = last.get("kind").and_then(Value::as_str).and_then(|k| now.last.get(k));
        if !seen.is_some_and(|s| crate::text::same_name(last.get("value").and_then(Value::as_str).unwrap_or(""), s)) {
            return false;
        }
    }
    let days = when["days"].as_array().map_or_default(Vec::as_slice);
    let day_ok = |d: timewin::Date| days.is_empty() || days.iter().any(|x| x.as_i64() == Some(d.weekday()));
    let (from, to) = (when["from"].as_str().unwrap_or(""), when["to"].as_str().unwrap_or(""));
    if from.is_empty() {
        return day_ok(now.date);
    }
    // A window over midnight belongs to the day it opens.
    timewin::window_start(now.date, now.minute, timewin::minutes(from), timewin::minutes(to), day_ok).is_some()
}

/// Stops a rule firing again too soon, and all of them together firing too often.
#[derive(Default)]
pub struct Limiter {
    last: BTreeMap<String, f64>,
    recent: VecDeque<f64>,
}

impl Limiter {
    /// Count rule `id` as fired at `now` (seconds, from any steady start), or say why it may not.
    ///
    /// # Errors
    /// The sentence for the rule's history.
    pub fn allow(&mut self, id: &str, cooldown_s: i64, hop: u32, now: f64) -> Result<(), &'static str> {
        if hop >= MAX_HOPS {
            return Err("Stopped: rules were setting each other off.");
        }
        #[allow(clippy::cast_precision_loss, reason = "a cooldown is at most an hour")]
        let cooldown = cooldown_s as f64;
        if self.last.get(id).is_some_and(|t| now - t < cooldown) {
            return Err("Skipped: it fired too recently.");
        }
        while self.recent.front().is_some_and(|t| now - t >= WINDOW_S) {
            self.recent.pop_front();
        }
        if self.recent.len() >= MAX_PER_WINDOW {
            return Err("Skipped: too many rules fired in the last minute.");
        }
        self.recent.push_back(now);
        if self.last.len() > MAX_RULES * 2 {
            self.last.retain(|_, t| now - *t < COOLDOWN_MAX_S as f64);
        }
        self.last.insert(id.to_owned(), now);
        Ok(())
    }
}
