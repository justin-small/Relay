//! The clock and the message, as plain state: every rule is here and takes the time it is asked at, so a test needs none.

use serde_json::{json, Value};

/// The longest a clock counts either way.
pub const MAX_S: i64 = 100 * 3600;
/// The longest countdown that can be set. The admin page's Minutes field has the same limit.
pub const SET_MAX_S: i64 = 600 * 60;
/// The furthest off a time to count to may be: the same time tomorrow, on the day the clocks go back.
pub const UNTIL_MAX_S: f64 = 25.0 * 3600.0;
pub const LABEL_MAX: usize = 40;
pub const MESSAGE_MAX: usize = 120;
/// The longest a message may be set to stay.
pub const MESSAGE_MAX_S: i64 = 3600;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Down,
    Up,
}

#[derive(Debug, Clone, Default)]
pub struct Stage {
    kind: Kind,
    label: String,
    /// What a countdown is reset to.
    total_s: i64,
    /// While running: when a countdown ends, or when a count-up began (epoch seconds).
    at: Option<f64>,
    /// While stopped: the seconds left (below zero is overtime), or counted.
    held_s: i64,
    message: Option<(String, Option<f64>)>,
    /// Whether the clock shows Planning Center's LIVE item while there is one.
    pub follow: bool,
}

#[allow(clippy::cast_possible_truncation, reason = "every value is clamped to MAX_S")]
fn whole(seconds: f64) -> i64 {
    seconds.round().clamp(-(MAX_S as f64), MAX_S as f64) as i64
}

/// Printable text only, trimmed and cut to `max` characters.
pub fn clean_text(s: &str, max: usize) -> String {
    let printable: String = s.chars().map(|c| if c.is_whitespace() { ' ' } else { c }).filter(|c| !c.is_control()).collect();
    printable.trim().chars().take(max).collect::<String>().trim_end().to_owned()
}

impl Stage {
    /// A new clock, stopped: a countdown from `seconds`, or a count up from zero.
    pub fn set(&mut self, kind: Kind, seconds: i64, label: &str) {
        self.kind = kind;
        self.label = clean_text(label, LABEL_MAX);
        self.total_s = if kind == Kind::Down { seconds.clamp(0, MAX_S) } else { 0 };
        self.held_s = self.total_s;
        self.at = None;
    }

    /// Count down to `end` (epoch seconds), running at once.
    pub fn count_to(&mut self, end: f64, label: &str, now: f64) {
        let left = whole(end - now).max(0);
        self.set(Kind::Down, left, label);
        self.at = Some(now + left as f64);
    }

    pub fn start(&mut self, now: f64) {
        if self.at.is_none() {
            self.at = Some(match self.kind {
                Kind::Down => now + self.held_s as f64,
                Kind::Up => now - self.held_s as f64,
            });
        }
    }

    pub fn pause(&mut self, now: f64) {
        if let Some(at) = self.at.take() {
            self.held_s = match self.kind {
                Kind::Down => whole(at - now),
                Kind::Up => whole(now - at).max(0),
            };
        }
    }

    pub fn reset(&mut self) {
        self.at = None;
        self.held_s = self.total_s;
    }

    /// Add (or with a negative number take) seconds: more time on a countdown, more counted on a count-up.
    pub fn add(&mut self, seconds: i64) {
        let seconds = seconds.clamp(-MAX_S, MAX_S);
        match (self.at, self.kind) {
            (Some(at), Kind::Down) => self.at = Some(at + seconds as f64),
            (Some(at), Kind::Up) => self.at = Some(at - seconds as f64),
            (None, Kind::Down) => self.held_s = self.held_s.saturating_add(seconds).clamp(-MAX_S, MAX_S),
            (None, Kind::Up) => self.held_s = self.held_s.saturating_add(seconds).clamp(0, MAX_S),
        }
    }

    /// Show `text` to the stage, for `seconds` or (0) until it is cleared. Empty text clears.
    pub fn say(&mut self, text: &str, seconds: i64, now: f64) {
        let text = clean_text(text, MESSAGE_MAX);
        let seconds = seconds.clamp(0, MESSAGE_MAX_S);
        self.message = (!text.is_empty()).then(|| (text, (seconds > 0).then_some(now + seconds as f64)));
    }

    pub fn clear_message(&mut self) {
        self.message = None;
    }

    /// [`Stage::view`] with the clock replaced by a LIVE item that has `left_s` to run; the message stays the operator's.
    pub fn view_item(&self, now: f64, warn_s: i64, alert_s: i64, title: &str, left_s: f64) -> Value {
        let mut v = self.view(now, warn_s, alert_s);
        let end = (now + left_s).round();
        v["kind"] = json!("down");
        v["label"] = json!(clean_text(title, LABEL_MAX));
        v["running"] = json!(true);
        v["at"] = json!(end);
        v["held"] = json!(whole(left_s));
        v["total"] = json!(whole(left_s).max(0));
        v
    }

    /// Drop a message whose time is up; whether one was.
    pub fn expire(&mut self, now: f64) -> bool {
        let over = self.message.as_ref().is_some_and(|(_, until)| until.is_some_and(|u| u <= now));
        if over {
            self.message = None;
        }
        over
    }

    /// What a screen or panel is told. It counts from `at` against `server_time` itself, so a running clock needs no updates.
    pub fn view(&self, now: f64, warn_s: i64, alert_s: i64) -> Value {
        json!({
            "type": "stage",
            "kind": if self.kind == Kind::Up { "up" } else { "down" },
            "label": self.label,
            "running": self.at.is_some(),
            "at": self.at,
            "held": self.held_s,
            "total": self.total_s,
            "warn": warn_s,
            "alert": alert_s,
            "message": self.message.as_ref().map(|(text, until)| json!({"text": text, "until": until})),
            "follow": self.follow,
            "server_time": now,
        })
    }
}
