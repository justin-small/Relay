//! What the offline engines ask of the computer (#1216): how many threads each process gets, and whether one keeps up with the
//! speech it is given.
//!
//! A process's compute threads spin while they wait for each other, and `parakeet.cpp` says to keep all of them together at or
//! below the number of physical cores, because past that every request slows down (`docs/concurrency.md` of v0.6.1). A process is
//! told its number once, as it starts, so what is left is shared out as feeds start and is never taken back from a running one.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// The most threads one process gets, and what the first one gets where the computer has them.
const MOST: usize = 4;
/// The least a transcriber gets while others run, however full the computer is.
pub(super) const LEAST_SPEECH: usize = 2;
/// The least a diarizer gets.
pub(super) const LEAST_SPEAKERS: usize = 1;

/// The threads the running processes hold between them.
pub(super) struct Threads {
    computer: usize,
    held: Arc<AtomicUsize>,
}

/// One process's threads, given back when this is dropped.
pub(super) struct Share {
    pub(super) threads: usize,
    held: Arc<AtomicUsize>,
}

impl Threads {
    /// For a computer that runs `computer` threads at once.
    pub(super) fn new(computer: usize) -> Self {
        Self { computer: computer.max(1), held: Arc::default() }
    }

    pub(super) fn of_this_computer() -> Self {
        Self::new(std::thread::available_parallelism().map_or(1, std::num::NonZero::get))
    }

    pub(super) fn take(&self, least: usize) -> Share {
        let before = self.held.update(Ordering::Relaxed, Ordering::Relaxed, |held| held + share(self.computer, held, least));
        Share { threads: share(self.computer, before, least), held: Arc::clone(&self.held) }
    }
}

impl Drop for Share {
    fn drop(&mut self) {
        self.held.fetch_sub(self.threads, Ordering::Relaxed);
    }
}

/// A process alone gets what it can use. The next ones divide what is left of half the computer's threads: two of them usually
/// share a physical core, and the rest of Relay runs here too.
fn share(computer: usize, held: usize, least: usize) -> usize {
    if held == 0 {
        return computer.min(MOST);
    }
    (computer / 2).saturating_sub(held).clamp(least.min(computer), MOST)
}

/// Whole lines looked at together.
const LINES: usize = 3;
/// Less time than this spent reading them says nothing: one short line can be slow by chance.
const TELLING: Duration = Duration::from_secs(5);
/// Once behind, reading has to be this much faster than speech to count as keeping up.
const CAUGHT_UP: f64 = 0.75;

/// Whether an engine reads whole lines faster than they are spoken. The open line's previews are not counted: they are skipped
/// when audio is waiting.
#[derive(Default)]
pub(super) struct Pace {
    lines: VecDeque<(Duration, Duration)>,
    behind: bool,
}

impl Pace {
    /// A line of `spoken` took `took` to read. `Some` when the engine has just fallen behind (`true`) or caught up.
    pub(super) fn read(&mut self, spoken: Duration, took: Duration) -> Option<bool> {
        self.lines.push_back((spoken, took));
        if self.lines.len() > LINES {
            self.lines.pop_front();
        }
        let spoken: Duration = self.lines.iter().map(|l| l.0).sum();
        let took: Duration = self.lines.iter().map(|l| l.1).sum();
        let behind = if self.behind { took > spoken.mul_f64(CAUGHT_UP) } else { took >= TELLING && took > spoken };
        (behind != std::mem::replace(&mut self.behind, behind)).then_some(behind)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(seconds: f64) -> Duration {
        Duration::from_secs_f64(seconds)
    }

    #[test]
    fn one_feed_gets_what_it_did_and_more_share_what_is_left() {
        // The computer of #1216: captions and two talkback lanes that name speakers.
        let pc = Threads::new(12);
        let captions = pc.take(LEAST_SPEECH);
        let lanes: Vec<Share> = [LEAST_SPEECH, LEAST_SPEAKERS, LEAST_SPEECH, LEAST_SPEAKERS].map(|least| pc.take(least)).into();
        assert_eq!((captions.threads, lanes.iter().map(|l| l.threads).collect::<Vec<_>>()), (4, vec![2, 1, 2, 1]));
        drop(lanes);
        assert_eq!(pc.take(LEAST_SPEECH).threads, 2, "beside the captions");
        drop(captions);
        assert_eq!(pc.take(LEAST_SPEECH).threads, 4, "alone again");
    }

    #[test]
    fn a_share_fits_the_computer() {
        for computer in 1..=64 {
            for held in 0..=64 {
                for least in [LEAST_SPEECH, LEAST_SPEAKERS] {
                    let got = share(computer, held, least);
                    assert!((1..=MOST.min(computer)).contains(&got), "{got} of {computer} with {held} held");
                    assert!(held == 0 || got <= least || held + got <= computer / 2, "{got} of {computer} with {held} held");
                }
            }
        }
        assert_eq!(share(32, 8, LEAST_SPEECH), 4, "a large computer has enough for each");
        assert_eq!(Threads::new(0).take(LEAST_SPEECH).threads, 1);
    }

    #[test]
    fn an_engine_slower_than_speech_is_behind_until_it_is_clearly_faster() {
        let mut pace = Pace::default();
        assert_eq!(pace.read(s(4.0), s(1.0)), None);
        assert_eq!(pace.read(s(1.0), s(3.0)), None, "a slow short line");
        assert_eq!(pace.read(s(6.0), s(12.0)), Some(true), "16 s to read 11 s");
        assert_eq!(pace.read(s(6.0), s(1.0)), None, "still behind: 16 s for 13 s");
        assert_eq!(pace.read(s(6.0), s(1.0)), None, "14 s for 18 s is not clearly faster");
        assert_eq!(pace.read(s(6.0), s(1.0)), Some(false));
        assert_eq!(pace.read(s(6.0), s(1.0)), None);
    }

    #[test]
    fn one_line_that_takes_far_too_long_is_enough() {
        assert_eq!(Pace::default().read(s(8.5), s(56.0)), Some(true));
        assert_eq!(Pace::default().read(s(8.5), s(8.5)), None, "just in time");
    }
}
