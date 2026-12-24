//! When to raise a native notification (#786): the server went down, captions stopped on their own, or the main computer
//! of a spare is gone, while nobody could see the window. Anything the operator asked for (Stop, Restart, Quit) says nothing.

use std::time::{Duration, Instant};

use crate::backend::{Snapshot, Status};

/// How long the server has to stay up before its next failure is news again. A crash loop comes up for a moment
/// each time, and one notification covers all of it.
const SETTLED: Duration = Duration::from_secs(60);

#[derive(Debug, PartialEq, Eq)]
pub struct Note {
    pub title: &'static str,
    pub body: String,
}

#[derive(Default)]
pub struct Watcher {
    live_since: Option<Instant>,
    /// This outage has been seen to, by a notification or by the operator looking at the window.
    told: bool,
    dropped: bool,
    /// The main computer of this spare was gone at the last look.
    alone: bool,
}

impl Watcher {
    /// The notification a new backend state calls for, if any.
    pub fn see(&mut self, snap: &Snapshot, hidden: bool, now: Instant) -> Option<Note> {
        let note = match snap.status {
            Status::Running | Status::Capturing => {
                self.live_since.get_or_insert(now);
                let news = snap.dropped && !self.dropped;
                self.dropped = snap.dropped;
                let gone = snap.standby && !snap.message.is_empty();
                if gone && !std::mem::replace(&mut self.alone, gone) {
                    return hidden.then(|| Note { title: "The main Relay does not answer", body: snap.message.clone() });
                }
                self.alone = gone;
                news.then(|| Note { title: "Captions have stopped", body: "Relay is still running. Open it to see why.".into() })
            }
            Status::Error => {
                if self.live_since.take().is_some_and(|since| now.duration_since(since) >= SETTLED) {
                    self.told = false;
                }
                self.dropped = false;
                (!std::mem::replace(&mut self.told, true)).then(|| Note { title: "Relay is not running", body: snap.message.clone() })
            }
            // Starting straight from a live server is a restart someone asked for: what follows is news.
            Status::Starting => {
                if self.live_since.take().is_some() {
                    self.told = false;
                }
                self.dropped = false;
                None
            }
            Status::Stopped => None,
        };
        note.filter(|_| hidden)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(status: Status, dropped: bool) -> Snapshot {
        Snapshot { status, info: None, message: "why".into(), standby: false, log_tail: String::new(), dropped }
    }

    #[test]
    fn a_spare_whose_main_computer_is_gone_says_so_once_each_time() {
        let (mut w, now) = (Watcher::default(), Instant::now());
        let mut see = |message: &str| {
            let snap = Snapshot { message: message.into(), standby: true, ..snap(Status::Running, false) };
            w.see(&snap, true, now).map(|n| (n.title, n.body))
        };
        assert_eq!(see(""), None);
        assert_eq!(see("Main is gone."), Some(("The main Relay does not answer", "Main is gone.".into())));
        assert_eq!(see("Main is gone, and so is the network."), None);
        assert_eq!(see(""), None);
        assert!(see("Main is gone.").is_some());
    }

    struct Run(Watcher, Instant);

    impl Run {
        fn new() -> Self {
            Run(Watcher::default(), Instant::now())
        }
        fn at(&mut self, secs: u64, status: Status) -> Option<&'static str> {
            self.0.see(&snap(status, false), true, self.1 + Duration::from_secs(secs)).map(|n| n.title)
        }
    }

    const DOWN: Option<&str> = Some("Relay is not running");

    #[test]
    fn a_crash_loop_is_one_notification() {
        let mut r = Run::new();
        assert_eq!(r.at(0, Status::Running), None);
        assert_eq!(r.at(5, Status::Error), DOWN);
        for t in [6, 20, 40] {
            assert_eq!(r.at(t, Status::Starting), None);
            assert_eq!(r.at(t + 1, Status::Running), None);
            assert_eq!(r.at(t + 4, Status::Error), None);
        }
    }

    #[test]
    fn a_crash_after_a_settled_run_is_news_again() {
        let mut r = Run::new();
        assert_eq!(r.at(0, Status::Error), DOWN);
        r.at(1, Status::Starting);
        r.at(2, Status::Capturing);
        r.at(30, Status::Running);
        assert_eq!(r.at(62, Status::Error), DOWN);
    }

    #[test]
    fn what_the_operator_asks_for_says_nothing_and_rearms() {
        let mut r = Run::new();
        assert_eq!(r.at(0, Status::Capturing), None);
        assert_eq!(r.at(1, Status::Running), None); // Stop
        assert_eq!(r.at(2, Status::Starting), None); // Restart
        assert_eq!(r.at(3, Status::Error), DOWN);
        assert_eq!(r.at(4, Status::Stopped), None); // Quit
    }

    #[test]
    fn dropped_captions_are_told_once_per_drop() {
        let (mut w, now) = (Watcher::default(), Instant::now());
        let mut see = |dropped| w.see(&snap(Status::Running, dropped), true, now).map(|n| n.title);
        assert_eq!(see(true), Some("Captions have stopped"));
        assert_eq!(see(true), None);
        assert_eq!(see(false), None);
        assert_eq!(see(true), Some("Captions have stopped"));
    }

    #[test]
    fn what_was_seen_in_the_window_is_not_told_later() {
        let (mut w, now) = (Watcher::default(), Instant::now());
        assert_eq!(w.see(&snap(Status::Running, true), false, now), None);
        assert_eq!(w.see(&snap(Status::Running, true), true, now), None);
        assert_eq!(w.see(&snap(Status::Error, false), false, now), None);
        assert_eq!(w.see(&snap(Status::Error, false), true, now), None);
    }
}
