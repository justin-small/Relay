//! Keeping turns coming on a gated feed. The model works in chunks of about 21 s of audio, and a quiet channel sends none, so
//! at a pause the stream is fed silence until everything heard has been worked on. Turn times are given back without that
//! silence, in the audio that was really heard.

use std::collections::VecDeque;

pub const RATE: usize = 16_000;
/// Silence fed at one step.
const STEP: usize = RATE / 2;
/// The most silence one pause is given: a chunk and its look-ahead, with room to spare.
const MAX_PAD: usize = 30 * RATE;
/// Pauses remembered; a turn is never older than these reach back.
const MAX_PADS: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Turn {
    pub speaker: u32,
    pub start: f64,
    pub end: f64,
}

/// The diarizer stopped working; there is nothing to do but stop asking it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Failed;

/// The diarizer: audio in, turns that have ended out.
pub trait Diarizer {
    fn feed(&mut self, pcm: &[f32], last: bool) -> Result<Vec<Turn>, Failed>;
    /// Seconds of the audio fed that have been worked on.
    fn done(&self) -> f64;
}

pub struct Stream<D> {
    engine: D,
    /// Samples fed, silence included.
    fed: usize,
    /// Where the last real audio ends, in samples fed.
    real_end: usize,
    /// `(start, length)` of each stretch of silence added, in samples fed.
    pads: VecDeque<(usize, usize)>,
    /// Silence in stretches no longer remembered.
    forgotten: usize,
}

impl<D: Diarizer> Stream<D> {
    pub fn new(engine: D) -> Self {
        Self { engine, fed: 0, real_end: 0, pads: VecDeque::new(), forgotten: 0 }
    }

    pub fn hear(&mut self, pcm: &[f32]) -> Result<Vec<Turn>, Failed> {
        let turns = self.engine.feed(pcm, false)?;
        self.fed += pcm.len();
        self.real_end = self.fed;
        Ok(self.real(turns))
    }

    /// The feed went quiet: add silence until the last of what was heard is worked on.
    pub fn pause(&mut self) -> Result<Vec<Turn>, Failed> {
        let mut turns = Vec::new();
        let mut added = 0;
        let end = self.real_end as f64 / RATE as f64;
        let silence = vec![0.0; STEP];
        while self.engine.done() < end && added < MAX_PAD {
            turns.extend(self.engine.feed(&silence, false)?);
            self.pad(STEP);
            added += STEP;
        }
        Ok(self.real(turns))
    }

    /// The feed ended: close every open turn.
    pub fn finish(&mut self) -> Result<Vec<Turn>, Failed> {
        let turns = self.engine.feed(&vec![0.0; STEP], true)?;
        self.pad(STEP);
        Ok(self.real(turns))
    }

    fn pad(&mut self, length: usize) {
        match self.pads.back_mut() {
            Some((start, len)) if *start + *len == self.fed => *len += length,
            _ => self.pads.push_back((self.fed, length)),
        }
        self.fed += length;
        if self.pads.len() > MAX_PADS {
            self.forgotten += self.pads.pop_front().map_or(0, |p| p.1);
        }
    }

    /// Seconds of real audio at `at` seconds of what was fed.
    fn heard(&self, at: f64) -> f64 {
        let sample = at.max(0.0) * RATE as f64;
        let silent: f64 = self.pads.iter().map(|&(start, len)| (sample - start as f64).clamp(0.0, len as f64)).sum();
        (sample - silent - self.forgotten as f64).max(0.0) / RATE as f64
    }

    /// Turns in the time of the real audio, without any that lie wholly in added silence.
    fn real(&self, turns: Vec<Turn>) -> Vec<Turn> {
        turns.into_iter().map(|t| Turn { speaker: t.speaker, start: self.heard(t.start), end: self.heard(t.end) }).filter(|t| t.end > t.start).collect()
    }
}
