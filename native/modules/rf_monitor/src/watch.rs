//! When a mic has dropped out, and when a carrier is one nobody expects. Both are small state machines that are fed
//! readings and say what changed, so a test can drive them with numbers and no radio.

/// Hysteresis: a dropped-out mic must come back this many dB above the margin before the alarm clears, so a mic that
/// hovers at the threshold does not flap.
pub const RETURN_DB: f32 = 3.0;

/// This many readings in a row must show a carrier before a mic counts as heard, or as back. One alone can be a burst of
/// noise: next to a real rack they reach 20 dB and more on a mic that is off.
pub const SURE_READINGS: u8 = 3;

/// What one mic's watch says changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    /// Its carrier has been below the margin for the dropout time, after having been there.
    Dropout,
    /// It is back after a dropout.
    Back,
}

/// One mic. A mic that has never been heard since Relay started watching is simply off, not dropped out.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Mic {
    heard: bool,
    /// Readings in a row that showed its carrier.
    strong: u8,
    /// Since it went quiet: all readings, and those that showed its carrier all the same.
    since_quiet: (u32, u32),
    below_since: Option<f64>,
    pub alarmed: bool,
}

impl Mic {
    /// The carrier has been heard since watching began (or since `forget`).
    pub fn heard(&self) -> bool {
        self.heard
    }

    /// The mic is on its way out of the room: stop expecting it until it is heard again.
    pub fn forget(&mut self) {
        *self = Mic::default();
    }

    /// When a mic that was heard went quiet, until it is surely there again.
    pub fn quiet_since(&self) -> Option<f64> {
        self.below_since
    }

    /// Feed one new reading: `over` is dB above the noise floor, or `None` when there is no new one (the SDR is not
    /// answering, which is the device's problem and not the mic's). `now` is seconds from any fixed start.
    pub fn step(&mut self, now: f64, over: Option<f32>, margin_db: f32, dropout_s: f64) -> Option<Change> {
        let over = over?;
        if over >= margin_db {
            let clear = !self.alarmed || over >= margin_db + RETURN_DB;
            self.strong = if clear { self.strong.saturating_add(1) } else { 0 };
            if self.strong < SURE_READINGS {
                let (all, shown) = (self.since_quiet.0.saturating_add(1), self.since_quiet.1.saturating_add(1));
                self.since_quiet = (all, shown);
                // Bursts are rare. A carrier that shows more often than one reading in five is weak, not gone.
                if !self.alarmed && shown >= 2 && shown.saturating_mul(5) > all {
                    self.below_since = None;
                }
                return None;
            }
            self.heard = true;
            self.below_since = None;
            return std::mem::take(&mut self.alarmed).then_some(Change::Back);
        }
        self.strong = 0;
        if !self.heard {
            return None;
        }
        if self.below_since.is_none() {
            self.since_quiet = (0, 0);
        }
        self.since_quiet.0 = self.since_quiet.0.saturating_add(1);
        let since = *self.below_since.get_or_insert(now);
        if !self.alarmed && now - since >= dropout_s {
            self.alarmed = true;
            return Some(Change::Dropout);
        }
        None
    }
}

/// How long an SDR may give no readings before that is told.
pub const LOST_S: f64 = 10.0;

/// One SDR's readings. A radio that never gave one since watching began is the health line's to report.
#[derive(Clone, Copy, Debug, Default)]
pub struct Source {
    seen: bool,
    since: Option<f64>,
    lost: bool,
}

impl Source {
    /// Feed whether the radio is giving readings. `now` is seconds from any fixed start.
    pub fn step(&mut self, now: f64, reading: bool) -> Option<Change> {
        if reading {
            self.seen = true;
            self.since = None;
            return std::mem::take(&mut self.lost).then_some(Change::Back);
        }
        if !self.seen || self.lost {
            return None;
        }
        let since = *self.since.get_or_insert(now);
        self.lost = now - since >= LOST_S;
        self.lost.then_some(Change::Dropout)
    }

    /// The radio is busy with something else: the clock does not run.
    pub fn pause(&mut self) {
        self.since = None;
    }
}

/// Carriers that are not on the roster are told once, and only when two sweeps in a row show them: one sweep can catch
/// a passing transmitter or a spur that comes and goes.
#[derive(Debug, Default)]
pub struct Strangers {
    last: Vec<f64>,
    told: Vec<f64>,
}

/// Two carriers closer than this are the same one (a sweep's bins move a little between runs).
pub const SAME_HZ: f64 = 100_000.0;

impl Strangers {
    /// Feed the carriers (Hz) one sweep found that no mic, ignore list or baseline explains. Returns those to tell now.
    pub fn step(&mut self, found: &[f64]) -> Vec<f64> {
        let again = |list: &[f64], f: f64| list.iter().any(|x| (x - f).abs() < SAME_HZ);
        let fresh: Vec<f64> = found.iter().copied().filter(|f| again(&self.last, *f) && !again(&self.told, *f)).collect();
        self.told.retain(|t| again(found, *t)); // gone: tell again if it returns
        self.told.extend(&fresh);
        self.last = found.to_vec();
        fresh
    }

    /// Carriers being told about now: still there at the last sweep.
    pub fn active(&self) -> &[f64] {
        &self.told
    }

    /// Stop alarming about carriers that are now expected.
    pub fn drop_expected(&mut self, expected: impl Fn(f64) -> bool) {
        self.told.retain(|f| !expected(*f));
        self.last.retain(|f| !expected(*f));
    }

    pub fn clear(&mut self) {
        *self = Strangers::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MARGIN: f32 = 10.0;

    /// A mic whose carrier has been there for enough readings, the last at 0 s.
    fn heard() -> Mic {
        let mut m = Mic::default();
        for t in [-1.0, -0.5, 0.0] {
            assert_eq!(m.step(t, Some(30.0), MARGIN, 5.0), None);
        }
        assert!(m.heard());
        m
    }

    #[test]
    fn bursts_on_a_mic_that_is_off_never_make_it_heard() {
        let mut m = Mic::default();
        for t in 0..300 {
            // two readings in a row at 25 dB, again and again
            let over = if t % 10 < 2 { 25.0 } else { 3.0 };
            assert_eq!(m.step(f64::from(t), Some(over), MARGIN, 5.0), None);
        }
        assert!(!m.heard() && !m.alarmed);
    }

    #[test]
    fn a_weak_mic_that_hovers_at_the_margin_is_not_a_dropout_until_it_is_gone() {
        let mut m = heard();
        for t in 1..200 {
            // every third reading shows it, as a far-off mic does
            let over = if t % 3 == 0 { 13.0 } else { 8.0 };
            assert_eq!(m.step(f64::from(t) / 2.0, Some(over), MARGIN, 5.0), None, "at reading {t}");
        }
        let gone: Vec<Change> = (200..240).filter_map(|t| m.step(f64::from(t) / 2.0, Some(3.0), MARGIN, 5.0)).collect();
        assert_eq!(gone, vec![Change::Dropout]);
    }

    #[test]
    fn bursts_do_not_put_off_a_long_dropout_time_for_ever() {
        let mut m = heard();
        let said: Vec<Change> = (1..=260).filter_map(|t| m.step(f64::from(t) / 2.0, Some(if t % 20 == 0 { 25.0 } else { 3.0 }), MARGIN, 120.0)).collect();
        assert_eq!(said, vec![Change::Dropout]);
    }

    #[test]
    fn a_burst_neither_clears_a_dropout_nor_puts_it_off() {
        let mut m = heard();
        m.step(1.0, Some(2.0), MARGIN, 5.0);
        m.step(4.0, Some(25.0), MARGIN, 5.0);
        assert_eq!(m.quiet_since(), Some(1.0), "still the moment it went quiet");
        assert_eq!(m.step(6.0, Some(2.0), MARGIN, 5.0), Some(Change::Dropout));
        assert_eq!(m.step(7.0, Some(25.0), MARGIN, 5.0), None);
        assert_eq!(m.step(8.0, Some(2.0), MARGIN, 5.0), None);
        assert!(m.alarmed);
    }

    #[test]
    fn a_mic_that_was_never_on_does_not_drop_out() {
        let mut m = Mic::default();
        for t in 0..60 {
            assert_eq!(m.step(f64::from(t), Some(1.0), MARGIN, 5.0), None);
        }
        assert!(!m.heard() && !m.alarmed);
    }

    #[test]
    fn a_mic_that_goes_quiet_is_a_dropout_after_the_time_and_once() {
        let mut m = heard();
        assert_eq!(m.step(1.0, Some(2.0), MARGIN, 5.0), None);
        assert_eq!(m.step(5.9, Some(2.0), MARGIN, 5.0), None, "five seconds have not passed since it went quiet");
        assert_eq!(m.step(6.0, Some(2.0), MARGIN, 5.0), Some(Change::Dropout));
        assert_eq!(m.step(30.0, Some(2.0), MARGIN, 5.0), None, "said once");
        assert!(m.alarmed);
    }

    #[test]
    fn a_blip_shorter_than_the_time_is_not_a_dropout() {
        let mut m = heard();
        m.step(1.0, Some(0.0), MARGIN, 5.0);
        for t in [1.5, 2.0, 2.5] {
            assert_eq!(m.step(t, Some(30.0), MARGIN, 5.0), None);
        }
        // the clock starts again at the next quiet reading
        assert_eq!(m.step(3.0, Some(0.0), MARGIN, 5.0), None);
        assert_eq!(m.step(7.0, Some(0.0), MARGIN, 5.0), None);
        assert_eq!(m.step(8.0, Some(0.0), MARGIN, 5.0), Some(Change::Dropout));
    }

    #[test]
    fn it_clears_only_when_clearly_back() {
        let mut m = heard();
        m.step(1.0, Some(0.0), MARGIN, 1.0);
        assert_eq!(m.step(2.0, Some(0.0), MARGIN, 1.0), Some(Change::Dropout));
        for t in [2.5, 3.0, 3.5, 4.0] {
            assert_eq!(m.step(t, Some(10.5), MARGIN, 1.0), None, "hovering at the margin is not back");
        }
        assert!(m.alarmed);
        assert_eq!(m.step(4.5, Some(13.0), MARGIN, 1.0), None);
        assert_eq!(m.step(5.0, Some(13.0), MARGIN, 1.0), None);
        assert_eq!(m.step(5.5, Some(13.0), MARGIN, 1.0), Some(Change::Back));
        assert!(!m.alarmed);
        assert_eq!(m.step(6.0,Some(0.0), MARGIN, 1.0), None, "a new quiet spell starts a new clock");
    }

    #[test]
    fn no_reading_changes_nothing_so_a_lost_sdr_is_not_a_dropout() {
        let mut m = heard();
        m.step(1.0, Some(0.0), MARGIN, 1.0);
        for t in 2..100 {
            assert_eq!(m.step(f64::from(t), None, MARGIN, 1.0), None);
        }
        assert!(!m.alarmed);
    }

    #[test]
    fn forgetting_a_mic_ends_the_alarm_and_the_expectation() {
        let mut m = heard();
        m.step(1.0, Some(0.0), MARGIN, 1.0);
        m.step(2.0, Some(0.0), MARGIN, 1.0);
        assert!(m.alarmed);
        m.forget();
        assert_eq!(m, Mic::default());
        assert_eq!(m.step(50.0, Some(0.0), MARGIN, 1.0), None);
    }

    #[test]
    fn a_radio_that_stops_is_told_once_and_once_when_it_returns() {
        let mut r = Source::default();
        assert_eq!(r.step(0.0, false), None, "never read: nothing was lost");
        assert_eq!(r.step(99.0, false), None);
        r.step(100.0, true);
        let said: Vec<Change> = (101..160).filter_map(|t| r.step(f64::from(t), false)).collect();
        assert_eq!(said, vec![Change::Dropout]);
        assert_eq!(r.step(160.0, true), Some(Change::Back));
        assert_eq!(r.step(161.0, true), None);
    }

    #[test]
    fn an_alarm_ends_when_its_carrier_becomes_expected() {
        let mut s = Strangers::default();
        s.step(&[521.3e6]);
        s.step(&[521.3e6]);
        s.drop_expected(|f| (f - 521.3e6).abs() < SAME_HZ);
        assert!(s.active().is_empty());
    }

    #[test]
    fn a_stranger_is_told_when_two_sweeps_in_a_row_show_it_and_only_once() {
        let mut s = Strangers::default();
        assert!(s.step(&[521.3e6]).is_empty(), "one sweep could be a passing transmitter");
        assert_eq!(s.step(&[521.31e6, 530e6]), vec![521.31e6]);
        assert!(s.step(&[521.3e6, 530.02e6]).iter().all(|f| (f - 530e6).abs() < 1e5), "521.3 is not told twice");
        assert_eq!(s.active().len(), 2);
    }

    #[test]
    fn a_stranger_that_leaves_is_told_again_when_it_returns() {
        let mut s = Strangers::default();
        s.step(&[521.3e6]);
        assert_eq!(s.step(&[521.3e6]).len(), 1);
        s.step(&[]);
        assert!(s.active().is_empty());
        s.step(&[521.3e6]);
        assert_eq!(s.step(&[521.3e6]).len(), 1);
        s.clear();
        assert!(s.active().is_empty());
    }
}
