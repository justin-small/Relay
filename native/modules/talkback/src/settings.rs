//! The settings: a list of Talkback lanes (#842), each with a name, an audio bus lane (0 is none), a backend (`""` follows the captions') and a source
//! language (`""` follows the captions').
//!
//! Before #842 Talkback was one lane, saved as `{"lane", "backend", "source_language"}`. Those keys still load: with no `lanes` list they become one lane
//! named "Talkback", with the same values, and cleaning writes the list back (see `Service::migrate`) so the old keys are really gone.
//! Cleaning what is already clean changes nothing, for any input.

use std::collections::{BTreeMap, BTreeSet};

use relay_core::languages;
use serde_json::{json, Value};

use crate::access;
use crate::alerts::{self, Alert};

/// The bus has 32 lanes.
pub const MAX_LANES: i64 = 32;
/// The most Talkback lanes that can be saved. How many may listen at once is the transcription seam's own cap (`Transcription::max_sessions`).
pub const MAX_TALK_LANES: usize = 8;
const MAX_BACKEND: usize = 40;
const MAX_NAME: usize = 40;
const MAX_ID: usize = 32;
/// The most minutes a lane may start before a service or stop after it.
pub const MAX_MINUTES: i64 = 240;
/// How early a lane starts before a service when the operator has not said.
pub const DEFAULT_LEAD_MIN: i64 = 15;
/// The most members one lane may have.
pub const MAX_MEMBERS: usize = 500;
/// The id and name the single lane of an older config gets.
pub const FIRST_ID: &str = "talkback";
pub const FIRST_NAME: &str = "Talkback";

/// One Talkback lane as saved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaneSettings {
    /// Names the lane in routes and events; never changes once saved, so a rename does not lose a lane's transcript.
    pub id: String,
    pub name: String,
    /// The audio bus lane, 1 to 32, or 0 for none.
    pub lane: i64,
    pub backend: String,
    pub source_language: String,
    /// The operator confirmed that this lane may share its bus lane with another Talkback lane.
    pub shared_ok: bool,
    /// Start and stop with the schedule (#841): off unless the operator turns it on, because a started lane is billed.
    pub follow: bool,
    /// Minutes before a service starts that the lane starts (0: not before).
    pub lead_min: i64,
    /// Minutes after a service ends that the lane stops (0: when it ends).
    pub stop_min: i64,
    /// The schedule may also stop a lane the operator started by hand before the service, when the service ends.
    pub also_stop: bool,
}

impl LaneSettings {
    pub fn to_value(&self) -> Value {
        json!({
            "id": self.id, "name": self.name, "lane": self.lane, "backend": self.backend, "source_language": self.source_language, "shared_ok": self.shared_ok,
            "follow": self.follow, "lead_min": self.lead_min, "stop_min": self.stop_min, "also_stop": self.also_stop,
        })
    }

    /// A lane with nothing chosen yet, as an older config's single lane starts out.
    pub fn blank(id: &str, name: &str) -> Self {
        Self {
            id: id.to_owned(),
            name: name.to_owned(),
            lane: 0,
            backend: String::new(),
            source_language: String::new(),
            shared_ok: false,
            follow: false,
            lead_min: DEFAULT_LEAD_MIN,
            stop_min: 0,
            also_stop: false,
        }
    }

    /// What a one-lane config was: the three keys. Pages and scripts written for one lane read this.
    pub fn legacy(&self) -> Value {
        json!({"lane": self.lane, "backend": self.backend, "source_language": self.source_language})
    }
}

pub fn defaults() -> Value {
    json!({"lanes": [LaneSettings::blank(FIRST_ID, FIRST_NAME).to_value()]})
}

/// A backend id as saved: trimmed, lower case, at most 40 characters, and trimmed again because the cut can land after a space. Cleaning what is already
/// clean changes nothing. (Python's `strip()` also took `\x1c`..`\x1f`, which no backend id has; they are not trimmed now.)
fn clean_backend(raw: &str) -> String {
    let cut: String = raw.trim().to_lowercase().chars().take(MAX_BACKEND).collect();
    cut.trim().to_owned()
}

fn clean_name(raw: &str) -> String {
    let cut: String = raw.trim().chars().filter(|c| !c.is_control()).take(MAX_NAME).collect();
    cut.trim().to_owned()
}

fn valid_id(id: &str) -> bool {
    (1..=MAX_ID).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

fn clean_bus_lane(raw: Option<&Value>) -> i64 {
    match raw {
        Some(Value::Number(n)) => n.as_i64().filter(|l| (1..=MAX_LANES).contains(l)).unwrap_or(0),
        _ => 0,
    }
}

/// Whole minutes from 0 to [`MAX_MINUTES`]; anything else (not a whole number, out of range, missing) is `default`.
fn clean_minutes(raw: Option<&Value>, default: i64) -> i64 {
    match raw {
        Some(Value::Number(n)) => n.as_i64().filter(|m| (0..=MAX_MINUTES).contains(m)).unwrap_or(default),
        _ => default,
    }
}

/// The lane's own fields from an object (`id` and `name` are left for the caller to settle).
fn fields(raw: &Value) -> (i64, String, String) {
    let lane = clean_bus_lane(raw.get("lane"));
    let backend = raw.get("backend").and_then(Value::as_str).map_or_default(clean_backend);
    let language = raw.get("source_language").and_then(Value::as_str).filter(|l| languages::is_source(l)).unwrap_or("").to_owned();
    (lane, backend, language)
}

/// The lanes of any stored value, cleaned: one to [`MAX_TALK_LANES`] of them, each with an id nobody else has and a name.
pub fn lanes(raw: &Value) -> Vec<LaneSettings> {
    let list: Vec<&Value> = match raw.get("lanes") {
        Some(Value::Array(a)) => a.iter().filter(|e| e.is_object()).take(MAX_TALK_LANES).collect(),
        // An older config: the three keys are the one lane.
        _ => vec![raw],
    };
    let mut out: Vec<LaneSettings> = Vec::new();
    for (i, entry) in list.into_iter().enumerate() {
        let (lane, backend, source_language) = fields(entry);
        let wanted = entry.get("id").and_then(Value::as_str).filter(|id| valid_id(id)).filter(|id| !out.iter().any(|l| l.id == *id));
        let id = wanted.map_or_else(|| fresh_id(&out, i), str::to_owned);
        let named = entry.get("name").and_then(Value::as_str).map_or_default(clean_name);
        let name = if named.is_empty() { if i == 0 { FIRST_NAME.to_owned() } else { format!("Lane {}", i + 1) } } else { named };
        let shared_ok = entry.get("shared_ok").and_then(Value::as_bool).unwrap_or(false);
        let follow = entry.get("follow").and_then(Value::as_bool).unwrap_or(false);
        let also_stop = entry.get("also_stop").and_then(Value::as_bool).unwrap_or(false);
        let lead_min = clean_minutes(entry.get("lead_min"), DEFAULT_LEAD_MIN);
        let stop_min = clean_minutes(entry.get("stop_min"), 0);
        out.push(LaneSettings { id, name, lane, backend, source_language, shared_ok, follow, lead_min, stop_min, also_stop });
    }
    if out.is_empty() {
        out.push(LaneSettings::blank(FIRST_ID, FIRST_NAME));
    }
    out
}

/// An id for a lane that was saved without a good one: the first of the old single lane's `talkback`, then `lane-2`, `lane-3`, ... nobody has.
fn fresh_id(taken: &[LaneSettings], index: usize) -> String {
    if index == 0 {
        return FIRST_ID.to_owned();
    }
    // At most MAX_TALK_LANES ids are taken, so a free number comes within a few steps.
    let mut n = index + 1;
    loop {
        let id = format!("lane-{n}");
        if !taken.iter().any(|l| l.id == id) {
            return id;
        }
        n += 1;
    }
}

/// The one reading PIN of a config from before #843.
fn old_pin(raw: &Value) -> Option<&str> {
    raw.get("pin_hash").and_then(Value::as_str).filter(|h| access::is_hash(h))
}

/// Each lane's guest PIN hash (#843). Saved as one string of JSON (`{"<lane id>": "<hash>"}`), so it is sealed on disk and kept from the admin browser like
/// any secret. A config from before #843 had one PIN for everything: with no `lane_pins` it becomes the PIN of every lane it had.
pub fn lane_pins(raw: &Value) -> BTreeMap<String, String> {
    let ids = lanes(raw).into_iter().map(|l| l.id);
    match raw.get("lane_pins") {
        Some(saved) => {
            let saved: BTreeMap<String, Value> = saved.as_str().and_then(|s| serde_json::from_str(s).ok()).unwrap_or_default();
            ids.filter_map(|id| saved.get(&id).and_then(Value::as_str).filter(|h| access::is_hash(h)).map(str::to_owned).map(|h| (id, h))).collect()
        }
        None => old_pin(raw).map_or_default(|hash| ids.map(|id| (id, hash.to_owned())).collect()),
    }
}

/// Who is on each lane (#843): `{"<lane id>": [account id]}`. A lane that is gone is dropped with its members.
pub fn members(raw: &Value) -> BTreeMap<String, BTreeSet<i64>> {
    let saved = raw.get("members").and_then(Value::as_object);
    lanes(raw)
        .into_iter()
        .filter_map(|l| {
            let ids: BTreeSet<i64> = saved?.get(&l.id)?.as_array()?.iter().filter_map(Value::as_i64).filter(|id| *id > 0).take(MAX_MEMBERS).collect();
            (!ids.is_empty()).then_some((l.id, ids))
        })
        .collect()
}

/// Whether the operator has voice matching on (#96): suggesting a saved name for a new speaker by the sound of their voice. Off unless they said so; a voice
/// print is biometric data.
pub fn fingerprint_on(raw: &Value) -> bool {
    raw.get("fingerprint") == Some(&Value::Bool(true))
}

/// The keyword alerts (#839). None until the operator adds one.
pub fn alerts(raw: &Value) -> Vec<Alert> {
    let Some(saved) = raw.get("alerts") else { return Vec::new() };
    let ids: Vec<String> = lanes(raw).into_iter().map(|l| l.id).collect();
    alerts::clean(Some(saved), &ids)
}

pub fn clean_settings(raw: &Value) -> Value {
    let mut out = json!({"lanes": lanes(raw).iter().map(LaneSettings::to_value).collect::<Vec<_>>()});
    let pins = lane_pins(raw);
    if !pins.is_empty() {
        out["lane_pins"] = json!(json!(pins).to_string());
    }
    let members = members(raw);
    if !members.is_empty() {
        out["members"] = json!(members);
    }
    if fingerprint_on(raw) {
        out["fingerprint"] = json!(true);
    }
    let alerts = alerts(raw);
    if !alerts.is_empty() {
        out["alerts"] = json!(alerts.iter().map(Alert::to_value).collect::<Vec<_>>());
    }
    out
}

/// Whether the stored value is the shape this module writes: a `lanes` list and nothing from the one-lane days. When it is not, the module saves the cleaned
/// value back with `replace` so the old keys are gone.
pub fn is_current(raw: &Value) -> bool {
    raw == &clean_settings(raw)
}

/// A request that still speaks of one lane (`lane`, `backend`, `source_language`, no `lanes`) changes the first lane and leaves the others as they are.
pub fn apply_legacy(current: &[LaneSettings], payload: &Value) -> Vec<LaneSettings> {
    let mut out = current.to_vec();
    if let Some(first) = out.first_mut() {
        let (lane, backend, language) = fields(payload);
        first.lane = lane;
        first.backend = backend;
        first.source_language = language;
    }
    out
}

/// Bus lanes more than one Talkback lane listens to, each with the ids of the lanes that share it.
pub fn shared_bus_lanes(lanes: &[LaneSettings]) -> Vec<(i64, Vec<String>)> {
    let mut out: Vec<(i64, Vec<String>)> = Vec::new();
    for l in lanes.iter().filter(|l| l.lane != 0) {
        match out.iter_mut().find(|(bus, _)| *bus == l.lane) {
            Some((_, ids)) => ids.push(l.id.clone()),
            None => out.push((l.lane, vec![l.id.clone()])),
        }
    }
    out.retain(|(_, ids)| ids.len() > 1);
    out
}

/// The shared bus lanes the operator has **not** confirmed: a lane is confirmed when every Talkback lane on it says so.
pub fn unconfirmed_shares(lanes: &[LaneSettings]) -> Vec<(i64, Vec<String>)> {
    shared_bus_lanes(lanes).into_iter().filter(|(_, ids)| ids.iter().any(|id| lanes.iter().any(|l| l.id == *id && !l.shared_ok))).collect()
}
