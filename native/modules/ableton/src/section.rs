//! Which part of the song Live is in. Live calls them locators or cue points; a worship team names them Verse, Chorus,
//! Bridge. The section the playhead is in is the last marker at or before it.

use serde_json::Value;

/// Markers closer than this to the playhead count as already reached (Live reports beats as floating point).
const SLACK: f64 = 1e-6;
const MOST: usize = 500;

/// One marker: a name and its position in beats.
pub type Cue = (String, f64);

/// The markers in a snapshot's `cues` (`[[name, beats], ...]`), in time order. Anything that is not a name with a finite,
/// non-negative time is skipped.
pub fn parse(cues: &Value) -> Vec<Cue> {
    let mut out: Vec<Cue> = cues
        .as_array()
        .into_iter()
        .flatten()
        .take(MOST)
        .filter_map(|c| {
            let name: String = c.get(0)?.as_str()?.chars().filter(|ch| !ch.is_control()).take(60).collect();
            let time = c.get(1)?.as_f64().filter(|t| t.is_finite() && *t >= 0.0)?;
            Some((name, time))
        })
        .collect();
    out.sort_by(|a, b| a.1.total_cmp(&b.1));
    out
}

/// The marker the playhead is in, and the one after it. `None` before the first marker (or after the last for `next`).
pub fn at(cues: &[Cue], time: f64) -> (Option<&Cue>, Option<&Cue>) {
    let split = cues.partition_point(|c| c.1 <= time + SLACK);
    (split.checked_sub(1).and_then(|i| cues.get(i)), cues.get(split))
}
