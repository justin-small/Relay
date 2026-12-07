//! The audio a lane keeps while voices are being matched (#96): a short tape of what it just heard, and for each speaker the speech to make a print from.
//!
//! Nothing here is written to disk, and nothing is kept at all unless the operator has voice matching on and a model is installed. The tape holds the last
//! [`TAPE_SECONDS`] and each speaker's speech is cut at [`crate::voice::MAX_SECONDS`]; both are in memory and go when the session ends.

use std::collections::{BTreeMap, VecDeque};

use crate::voice::{from_pcm16, resample, MAX_SECONDS, MIN_SECONDS, RATE, TAP_RATE};

/// How much of what was just heard the tape keeps, in seconds: longer than the longest wait between a line and the turn that says who spoke it.
pub const TAPE_SECONDS: f64 = 45.0;

/// The last [`TAPE_SECONDS`] of a lane's audio, each chunk with the time it began.
#[derive(Debug, Default)]
pub struct Tape {
    chunks: VecDeque<(f64, Vec<i16>)>,
}

impl Tape {
    /// Keep a chunk heard from `began` (seconds since the Unix epoch). Chunks older than the tape's length go.
    pub fn push(&mut self, began: f64, pcm: &[i16]) {
        if pcm.is_empty() || !began.is_finite() {
            return;
        }
        // A chunk that began before the one before it is a clock that stepped back: the tape starts over rather than hold two timelines.
        if self.chunks.back().is_some_and(|(t, _)| began < *t) {
            self.chunks.clear();
        }
        self.chunks.push_back((began, pcm.to_vec()));
        while self.chunks.front().is_some_and(|(t, _)| began - *t > TAPE_SECONDS) {
            self.chunks.pop_front();
        }
    }

    /// What was heard between `from` and `to` (seconds since the Unix epoch), as 16 kHz floats; gaps (silence the tap left out) are not filled.
    pub fn between(&self, from: f64, to: f64) -> Vec<f32> {
        let rate = f64::from(TAP_RATE);
        let mut out: Vec<i16> = Vec::new();
        for (began, pcm) in &self.chunks {
            let end = began + pcm.len() as f64 / rate;
            if end <= from || *began >= to {
                continue;
            }
            let a = ((from - began).max(0.0) * rate) as usize;
            let b = (((to - began) * rate).ceil() as usize).min(pcm.len());
            if a < b {
                out.extend_from_slice(&pcm[a..b]);
            }
        }
        resample(&from_pcm16(&out), TAP_RATE, RATE)
    }

    pub fn clear(&mut self) {
        self.chunks.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.chunks.is_empty()
    }
}

/// One speaker's speech so far.
#[derive(Debug, Default)]
struct Speech {
    audio: Vec<f32>,
    /// Samples added since a print was last made from it.
    fresh: usize,
    /// A print is being made from it now.
    busy: bool,
}

/// The speech of each speaker of one session.
#[derive(Debug, Default)]
pub struct Heard {
    by: BTreeMap<String, Speech>,
}

impl Heard {
    /// Add speech to a speaker's. The oldest is dropped so no more than [`MAX_SECONDS`] is kept.
    pub fn add(&mut self, speaker: &str, speech: &[f32]) {
        if speech.is_empty() {
            return;
        }
        let s = self.by.entry(speaker.to_owned()).or_default();
        s.audio.extend_from_slice(speech);
        s.fresh += speech.len();
        let cap = (MAX_SECONDS * f64::from(RATE)) as usize;
        if s.audio.len() > cap {
            s.audio.drain(..s.audio.len() - cap);
        }
    }

    /// If `speaker` has `seconds` (at least [`MIN_SECONDS`]) of new speech and no print is being made, take what there is to make one from, and mark it busy.
    pub fn take(&mut self, speaker: &str, seconds: f64) -> Option<Vec<f32>> {
        let need = (seconds.max(MIN_SECONDS) * f64::from(RATE)) as usize;
        let s = self.by.get_mut(speaker)?;
        (!s.busy && s.fresh >= need && s.audio.len() >= need).then(|| {
            s.busy = true;
            s.fresh = 0;
            s.audio.clone()
        })
    }

    /// A print was made (or failed): the speaker may have another made when there is new speech.
    pub fn done(&mut self, speaker: &str) {
        if let Some(s) = self.by.get_mut(speaker) {
            s.busy = false;
        }
    }

    /// `from`'s speech becomes `into`'s.
    pub fn merge(&mut self, from: &str, into: &str) {
        if let Some(gone) = self.by.remove(from) {
            // A print being made for `from` finishes into nothing (it finds no such speaker); `into` may start its own meanwhile.
            self.add(into, &gone.audio);
        }
    }

    pub fn clear(&mut self) {
        self.by.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.by.is_empty()
    }
}
