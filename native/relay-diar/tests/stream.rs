#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! Turn times across the silence added at pauses.

use relay_diar::stream::{Diarizer, Failed, Stream, Turn, RATE};

/// Works in 10 s chunks and reports one turn covering each chunk it finishes.
#[derive(Default)]
struct Chunks {
    fed: usize,
    done: usize,
}

impl Diarizer for Chunks {
    fn feed(&mut self, pcm: &[f32], last: bool) -> Result<Vec<Turn>, Failed> {
        self.fed += pcm.len();
        let mut turns = Vec::new();
        while self.fed - self.done >= 10 * RATE || (last && self.fed > self.done) {
            let end = (self.done + 10 * RATE).min(self.fed);
            turns.push(Turn { speaker: 0, start: self.done as f64 / RATE as f64, end: end as f64 / RATE as f64 });
            self.done = end;
        }
        Ok(turns)
    }

    fn done(&self) -> f64 {
        self.done as f64 / RATE as f64
    }
}

#[test]
fn a_pause_brings_out_the_turns_and_their_times_leave_the_added_silence_out() {
    let mut s = Stream::new(Chunks::default());
    assert!(s.hear(&vec![0.1; 3 * RATE]).unwrap().is_empty());
    assert_eq!(s.pause().unwrap(), [Turn { speaker: 0, start: 0.0, end: 3.0 }]);
    // A second pause with nothing new adds nothing.
    assert!(s.pause().unwrap().is_empty());
    // The next speech starts where the last real audio ended, not after the 7 s of silence.
    assert!(s.hear(&vec![0.1; 4 * RATE]).unwrap().is_empty());
    assert_eq!(s.pause().unwrap(), [Turn { speaker: 0, start: 3.0, end: 7.0 }]);
    // Ending with nothing new says nothing: what is left is only silence.
    assert!(s.finish().unwrap().is_empty());
}

quickcheck::quickcheck! {
    /// Whatever the pauses, turns come back in order, never later than the audio really heard.
    fn turns_stay_inside_the_audio_heard(pieces: Vec<u8>) -> bool {
        let mut s = Stream::new(Chunks::default());
        let (mut heard, mut at) = (0.0_f64, 0.0_f64);
        for p in pieces.into_iter().take(20) {
            let n = usize::from(p % 16) * RATE;
            let mut turns = s.hear(&vec![0.1; n]).unwrap();
            heard += n as f64 / RATE as f64;
            if p > 127 {
                turns.extend(s.pause().unwrap());
            }
            for t in turns {
                if t.start + 1e-6 < at || t.end > heard + 1e-6 || t.end <= t.start {
                    return false;
                }
                at = t.end;
            }
        }
        true
    }
}
