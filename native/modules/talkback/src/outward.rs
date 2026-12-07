//! What a keyword alert does outside Talkback (#840): the hit other parts of Relay are told, the one action an alert may carry, and the guard that keeps a
//! chatty phrase from flooding them or Relay's own words from setting it off again.
//!
//! Talkback names nothing here. An action presses one of core's alert buttons, shows one of core's saved stage messages, or runs a `tag.action.<name>` that
//! whoever can do it has offered.

use std::collections::{BTreeMap, VecDeque};

use relay_core::caps::{AlertButtonsCap, TagAction, ALERT_BUTTONS, TAG_ACTION};
use relay_core::Host;
use serde_json::{json, Value};

use crate::alerts;

/// The most characters of the line, and of the matched words, that leave Talkback.
pub const MAX_LINE: usize = 500;
pub const MAX_MATCHED: usize = 120;
/// At most this many hits are told to the rest of Relay in any [`WINDOW_S`] seconds, over all alerts and lanes.
pub const BURST: usize = 10;
pub const WINDOW_S: f64 = 10.0;
/// One alert runs its action at most once in this many seconds, whatever its cooldown and however many lanes hear it.
pub const ACTION_GAP_S: f64 = 10.0;
/// How long words Relay said itself are not listened for, and how many sayings are remembered.
pub const OWN_WORDS_S: f64 = 30.0;
pub const MAX_OWN: usize = 16;
pub const MAX_TARGET: usize = 64;
pub const MAX_VALUE: usize = 80;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Press an alert button: `target` is its id.
    Flash,
    /// Show a saved stage message: `target` is its id.
    Message,
    /// Run `tag.action.<target>` with `value`.
    Run,
}

impl Kind {
    pub fn key(self) -> &'static str {
        match self {
            Self::Flash => "flash",
            Self::Message => "message",
            Self::Run => "run",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Action {
    pub kind: Kind,
    pub target: String,
    pub value: String,
}

/// Whether `name` may be run: a plain action name. `alert` is left to [`Kind::Flash`], which says who pressed.
pub fn runnable(name: &str) -> bool {
    !name.is_empty() && name != "alert" && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

impl Action {
    /// A saved or sent action, `None` when it is not one.
    pub fn clean(raw: &Value) -> Option<Self> {
        let kind = match raw.get("kind")?.as_str()? {
            "flash" => Kind::Flash,
            "message" => Kind::Message,
            "run" => Kind::Run,
            _ => return None,
        };
        let target = raw.get("target")?.as_str()?;
        if target.is_empty() || target.chars().count() > MAX_TARGET || target.chars().any(char::is_control) || (kind == Kind::Run && !runnable(target)) {
            return None;
        }
        let value = raw.get("value").and_then(Value::as_str).filter(|_| kind == Kind::Run).unwrap_or_default();
        let value: String = value.chars().filter(|c| !c.is_control()).take(MAX_VALUE).collect();
        Some(Self { kind, target: target.to_owned(), value: value.trim().to_owned() })
    }

    pub fn to_value(&self) -> Value {
        json!({"kind": self.kind.key(), "target": self.target, "value": self.value})
    }

    /// Do it, as `sender`. What happened, in a sentence for the audit log.
    pub async fn run(&self, host: &Host, sender: &str) -> String {
        if self.kind == Kind::Run {
            let Some(action) = host.using::<TagAction>(&format!("{TAG_ACTION}{}", self.target)) else {
                return format!("Nothing in Relay offers the {} action now.", self.target);
            };
            let value = (!self.value.is_empty()).then(|| self.value.clone());
            return (action.0)(value).await.unwrap_or_else(|why| why);
        }
        let Some(alerts) = host.using::<AlertButtonsCap>(ALERT_BUTTONS) else { return "Alerts are not running.".to_owned() };
        if self.kind == Kind::Message {
            let shown = alerts.0.show_message(&self.target, sender);
            return if shown { "Showed a stage message." } else { "The stage message could not be shown." }.to_owned();
        }
        // Pressing a button that is flashing would end its alert.
        if alerts.0.is_on(&self.target) {
            return "The alert was already flashing.".to_owned();
        }
        let pressed = alerts.0.press(&self.target, sender);
        if pressed { "Raised an alert." } else { "The alert button is gone." }.to_owned()
    }
}

/// At most `max` characters of `line` that still show `matched`.
pub fn excerpt(line: &str, matched: &str, max: usize) -> String {
    let total = line.chars().count();
    if total <= max {
        return line.to_owned();
    }
    // The last saying: partial text grows at its end.
    let at = line.rfind(matched).map_or(total, |b| line[..b].chars().count());
    let start = at.saturating_sub(max.saturating_sub(matched.chars().count()) / 2).min(total - max);
    line.chars().skip(start).take(max).collect()
}

/// The hit as the rest of Relay is told it, from a hit as Talkback keeps it.
pub fn payload(hit: &Value) -> Value {
    let line = hit["line"].as_str().unwrap_or_default();
    let matched = hit["matched"].as_str().unwrap_or_default();
    let speaker = if hit["name"].is_null() { &hit["speaker"] } else { &hit["name"] };
    json!({
        "alert_id": hit["alert_id"], "alert": hit["alert"], "lane_id": hit["lane_id"], "lane": hit["lane_name"],
        "matched": matched.chars().take(MAX_MATCHED).collect::<String>(), "line": excerpt(line, matched, MAX_LINE), "speaker": speaker, "at": hit["at"],
    })
}

/// What has gone out lately, and what Relay has said itself. Times are seconds since the Unix epoch.
#[derive(Debug, Default)]
pub struct Guard {
    sent: VecDeque<f64>,
    acted: BTreeMap<String, f64>,
    own: VecDeque<(f64, String)>,
}

impl Guard {
    pub fn own_words(&mut self, text: &str, now: f64) {
        if self.own.len() == MAX_OWN {
            self.own.pop_front();
        }
        self.own.push_back((now, text.to_owned()));
    }

    /// Whether `matched` is among words Relay said itself just now.
    pub fn is_own(&self, matched: &str, now: f64) -> bool {
        self.own.iter().any(|(at, said)| now - at < OWN_WORDS_S && alerts::contains(said, matched))
    }

    /// Whether another hit may be told to the rest of Relay now; if so it is counted.
    pub fn may_send(&mut self, now: f64) -> bool {
        while self.sent.front().is_some_and(|at| now - at >= WINDOW_S) {
            self.sent.pop_front();
        }
        let room = self.sent.len() < BURST;
        if room {
            self.sent.push_back(now);
        }
        room
    }

    /// Whether `alert`'s action may run now; if so the wait starts.
    pub fn may_act(&mut self, alert: &str, now: f64) -> bool {
        let free = self.acted.get(alert).is_none_or(|at| now - at >= ACTION_GAP_S);
        if free {
            self.acted.insert(alert.to_owned(), now);
        }
        free
    }
}
