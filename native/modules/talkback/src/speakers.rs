//! Who is speaking on a lane (#95): the speakers a backend that tells voices apart has reported, the names the operator gave them, and the matching of a
//! line to the turn it was said in.
//!
//! The ids come from the backend and are steady for one session of one lane. The roster is bounded ([`MAX_SPEAKERS`]) and a name is cut at [`MAX_NAME`], so a
//! backend that invents a new voice for every breath cannot grow it without end. A backend that cannot tell voices apart reports no turns, and every line
//! stays unlabelled (`speaker: null`).

use std::collections::VecDeque;

use relay_core::caps::Turn;
use serde_json::{json, Value};

/// The most speakers one lane keeps. A turn from one past that adds no speaker and labels nothing.
pub const MAX_SPEAKERS: usize = 32;
/// The longest name a speaker may be given, in characters.
pub const MAX_NAME: usize = 40;
/// The longest speaker id kept, in characters.
pub const MAX_ID: usize = 40;
/// How many turns are kept to label lines said a moment later.
pub const MAX_TURNS: usize = 64;

/// Why a rename or merge did not happen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// There is no such speaker.
    Unknown,
    /// A speaker cannot be merged into itself.
    Same,
    /// The roster of saved names is full, and this name is not in it.
    Full,
}

/// The id as kept: control characters out, cut at [`MAX_ID`]. `None` for one that is nothing.
pub fn clean_id(raw: &str) -> Option<String> {
    let id: String = raw.trim().chars().filter(|c| !c.is_control()).take(MAX_ID).collect();
    let id = id.trim().to_owned();
    (!id.is_empty()).then_some(id)
}

/// A name as kept: trimmed, control characters out, cut at [`MAX_NAME`]. Cleaning a clean name changes nothing. Empty means "no name".
pub fn clean_name(raw: &str) -> String {
    let cut: String = raw.trim().chars().filter(|c| !c.is_control()).take(MAX_NAME).collect();
    cut.trim().to_owned()
}

/// The shortest span a line is taken to cover, in seconds, so a line said in an instant still meets the turn it was said in.
pub const MIN_SPAN: f64 = 0.01;

/// A line's own span against a turn: how many seconds they share (0 when they do not meet).
fn overlap(from: f64, to: f64, turn: &Turn) -> f64 {
    let to = to.max(from + MIN_SPAN);
    (to.min(turn.end.max(turn.start + MIN_SPAN)) - from.max(turn.start)).max(0.0)
}

/// What a lane knows about its speakers.
#[derive(Debug, Default)]
pub struct Speakers {
    /// `(id, name)` in the order they first spoke; a name of `""` is not known.
    roster: Vec<(String, String)>,
    turns: VecDeque<Turn>,
    /// `(from, into)` of each merge, so a backend that goes on reporting a merged speaker's id is heard as the speaker it was merged into and the merged one never
    /// comes back.
    merged: Vec<(String, String)>,
}

impl Speakers {
    pub fn is_empty(&self) -> bool {
        self.roster.is_empty()
    }

    pub fn len(&self) -> usize {
        self.roster.len()
    }

    /// The name given to `id`, or `""`.
    pub fn name_of(&self, id: &str) -> &str {
        self.roster.iter().find(|(i, _)| i == id).map_or("", |(_, n)| n.as_str())
    }

    pub fn knows(&self, id: &str) -> bool {
        self.roster.iter().any(|(i, _)| i == id)
    }

    /// The speaker a backend's `id` means now: itself, or the one it was merged into (and that one's, if it was merged in turn).
    pub fn resolve(&self, id: &str) -> String {
        let mut now = id;
        // A merge never points at a speaker already merged away, so the chain is short; the bound is for the sake of a damaged one.
        for _ in 0..=self.merged.len() {
            match self.merged.iter().find(|(from, _)| from == now) {
                Some((_, into)) => now = into,
                None => break,
            }
        }
        now.to_owned()
    }

    /// Keep a turn, and the speaker if new. `false` when the turn is dropped: no usable id, a span that is not a span, or a roster that is full. A turn of a
    /// speaker who was merged into another is that other's.
    pub fn note(&mut self, turn: &Turn) -> bool {
        let Some(id) = clean_id(&turn.speaker) else { return false };
        let id = self.resolve(&id);
        if !(turn.start.is_finite() && turn.end.is_finite() && turn.end >= turn.start) {
            return false;
        }
        if !self.knows(&id) {
            if self.roster.len() >= MAX_SPEAKERS {
                return false;
            }
            self.roster.push((id.clone(), String::new()));
        }
        if self.turns.len() == MAX_TURNS {
            self.turns.pop_front();
        }
        let confidence = if turn.confidence.is_finite() { turn.confidence.clamp(0.0, 1.0) } else { 0.0 };
        self.turns.push_back(Turn { speaker: id, confidence, start: turn.start, end: turn.end });
        true
    }

    /// Who said what was said between `from` and `to`: the speaker whose turns overlap it most, with the most sure of those turns' confidence. A line that
    /// spans two speakers goes to the one with the most overlap (the backend does not time its words, so it cannot be cut at the boundary); a tie goes to the
    /// speaker who spoke first. `None` when no turn overlaps.
    pub fn who(&self, from: f64, to: f64) -> Option<(String, f64)> {
        let mut best: Option<(String, f64, f64)> = None; // id, overlap, confidence
        for (id, _) in &self.roster {
            let (mut total, mut confidence) = (0.0_f64, 0.0_f64);
            for t in self.turns.iter().filter(|t| &t.speaker == id) {
                let o = overlap(from, to, t);
                if o > 0.0 {
                    total += o;
                    confidence = confidence.max(t.confidence);
                }
            }
            if total > 0.0 && best.as_ref().is_none_or(|(_, o, _)| total > *o) {
                best = Some((id.clone(), total, confidence));
            }
        }
        best.map(|(id, _, c)| (id, c))
    }

    /// The ids of the speakers called `name` (the same name by [`relay_core::text::same_name`]).
    pub fn called(&self, name: &str) -> Vec<String> {
        self.roster.iter().filter(|(_, n)| relay_core::text::same_name(n, name)).map(|(i, _)| i.clone()).collect()
    }

    /// The ids of every speaker that has a name.
    pub fn named(&self) -> Vec<String> {
        self.roster.iter().filter(|(_, n)| !n.is_empty()).map(|(i, _)| i.clone()).collect()
    }

    /// Give `id` a name (`""` takes it away). Returns the name as kept.
    pub fn rename(&mut self, id: &str, name: &str) -> Result<String, Refused> {
        let kept = clean_name(name);
        let entry = self.roster.iter_mut().find(|(i, _)| i == id).ok_or(Refused::Unknown)?;
        entry.1.clone_from(&kept);
        Ok(kept)
    }

    /// Fold `from` into `into`: `from` is gone, its turns count as `into`'s, and `into` takes `from`'s name if it had none.
    pub fn merge(&mut self, from: &str, into: &str) -> Result<(), Refused> {
        if from == into {
            return Err(Refused::Same);
        }
        if !self.knows(from) || !self.knows(into) {
            return Err(Refused::Unknown);
        }
        let gone = self.roster.iter().position(|(i, _)| i == from).map(|p| self.roster.remove(p));
        if let (Some((_, name)), Some(keep)) = (gone, self.roster.iter_mut().find(|(i, _)| i == into)) {
            if keep.1.is_empty() {
                keep.1 = name;
            }
        }
        for t in self.turns.iter_mut().filter(|t| t.speaker == from) {
            into.clone_into(&mut t.speaker);
        }
        for m in &mut self.merged {
            if m.1 == from {
                into.clone_into(&mut m.1);
            }
        }
        if self.merged.len() >= 4 * MAX_SPEAKERS {
            self.merged.remove(0);
        }
        self.merged.push((from.to_owned(), into.to_owned()));
        Ok(())
    }

    /// `[{"id", "name"}]` in the order they first spoke; `name` is `null` when none was given.
    pub fn view(&self) -> Vec<Value> {
        self.roster.iter().map(|(id, name)| json!({"id": id, "name": if name.is_empty() { Value::Null } else { json!(name) }})).collect()
    }
}
