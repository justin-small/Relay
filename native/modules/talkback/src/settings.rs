//! The settings: a list of Talkback lanes (#842), each with a name, an audio bus lane (0 is none), a backend (`""` follows the captions') and a source
//! language (`""` follows the captions').
//!
//! Before #842 Talkback was one lane, saved as `{"lane", "backend", "source_language"}`. Those keys still load: with no `lanes` list they become one lane
//! named "Talkback", with the same values, and cleaning writes the list back (see `Service::migrate`) so the old keys are really gone.
//! Cleaning what is already clean changes nothing, for any input.

use relay_core::languages;
use serde_json::{json, Value};

/// The bus has 32 lanes.
pub const MAX_LANES: i64 = 32;
/// The most Talkback lanes that can be saved. How many may listen at once is the transcription seam's own cap (`Transcription::max_sessions`).
pub const MAX_TALK_LANES: usize = 8;
const MAX_BACKEND: usize = 40;
const MAX_NAME: usize = 40;
const MAX_ID: usize = 32;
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
}

impl LaneSettings {
    pub fn to_value(&self) -> Value {
        json!({"id": self.id, "name": self.name, "lane": self.lane, "backend": self.backend, "source_language": self.source_language, "shared_ok": self.shared_ok})
    }

    /// What a one-lane config was: the three keys. Pages and scripts written for one lane read this.
    pub fn legacy(&self) -> Value {
        json!({"lane": self.lane, "backend": self.backend, "source_language": self.source_language})
    }
}

pub fn defaults() -> Value {
    json!({"lanes": [LaneSettings { id: FIRST_ID.to_owned(), name: FIRST_NAME.to_owned(), lane: 0, backend: String::new(), source_language: String::new(), shared_ok: false }.to_value()]})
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
        out.push(LaneSettings { id, name, lane, backend, source_language, shared_ok });
    }
    if out.is_empty() {
        out.push(LaneSettings { id: FIRST_ID.to_owned(), name: FIRST_NAME.to_owned(), lane: 0, backend: String::new(), source_language: String::new(), shared_ok: false });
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

pub fn clean_settings(raw: &Value) -> Value {
    json!({"lanes": lanes(raw).iter().map(LaneSettings::to_value).collect::<Vec<_>>()})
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
