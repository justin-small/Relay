//! Two computers, a switch between them and a router on it, in a world with a clock of its own: every order of crashes, starts,
//! pulled cables, a dead router and planned switches, tried against `spare::rules` (#1136).
//!
//! The computers here keep and tell what `spare/mod.rs` keeps and tells, at the same pace: a look every quarter second, a beat
//! every second, a restart that takes a moment.

use std::time::Duration;

use proptest::prelude::*;
use relay_server::spare::rules::{self, Leaving, Role, Said, Step, View};

const LOOK: u64 = 250;
const SECOND: u64 = 1000;
/// A change of role stops one server and starts another.
const RESTART: u64 = 2 * SECOND;
const COPY: u64 = SECOND;

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

fn said(id: &str, role: Role, term: u64) -> Said {
    Said { id: id.into(), role, term, fresh: role == Role::Active, ready: role == Role::Active, yielding: false }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum State {
    Off,
    /// Between two runs until then.
    Starting(u64),
    On,
}

struct Computer {
    state: State,
    cable: bool,
    me: Said,
    peer: Said,
    was_active: bool,
    /// Written by a takeover for the start that follows it.
    go: bool,
    // What a run knows, new at every start.
    started: u64,
    booting: bool,
    met: bool,
    heard: u64,
    leaving: Option<Leaving>,
    witness_ok: u64,
    witness_since: Option<u64>,
    armed: bool,
    copied_for: u64,
}

impl Computer {
    fn new(me: Said, peer: Said) -> Self {
        let mut c = Self { state: State::On, cable: true, me, peer, was_active: false, go: false, started: 0, booting: false, met: false, heard: 0, leaving: None, witness_ok: 0, witness_since: None, armed: false, copied_for: 0 };
        c.run(0);
        c
    }

    fn run(&mut self, now: u64) {
        self.state = State::On;
        self.booting = (self.me.role == Role::Active || self.was_active) && !self.go;
        if !self.go && self.me.role == Role::Active {
            self.me.role = Role::Standby;
            self.me.fresh = true;
            self.was_active = true;
        }
        self.go = false;
        (self.started, self.heard, self.witness_ok) = (now, now, now);
        (self.met, self.armed, self.leaving, self.witness_since, self.copied_for) = (false, false, None, None, 0);
    }

    fn active(&self) -> bool {
        self.state == State::On && self.me.role == Role::Active
    }

    fn hear(&mut self, other: &Said, leaving: Option<Leaving>, now: u64) {
        self.peer = other.clone();
        self.leaving = leaving;
        self.heard = now;
        self.met = true;
        if other.role == Role::Active {
            self.me.yielding = false;
        }
    }

    fn told(&self, now: u64) -> Said {
        let mut me = self.me.clone();
        me.yielding &= ms(now - self.started) < rules::DISARM;
        me
    }

    fn step(&mut self, now: u64) -> Step {
        let me = self.told(now);
        let v = View {
            me: &me,
            peer: Some(&self.peer),
            silent: ms(now - self.heard),
            met: self.met,
            no_witness: ms(now - self.witness_ok),
            witness_for: self.witness_since.map_or(Duration::ZERO, |at| ms(now - at)),
            booting: self.booting,
            leaving: self.leaving,
        };
        self.armed = rules::armed(self.armed, &v);
        if me.role == Role::Active { rules::active(&v, self.armed) } else { rules::standby(&v) }
    }
}

struct World {
    now: u64,
    router: bool,
    two: [Computer; 2],
}

#[derive(Clone, Copy, Debug)]
enum Event {
    Crash(usize),
    Quit(usize),
    Start(usize),
    Cable(usize),
    Router,
    Switch,
}

impl World {
    /// Just paired: the first is in charge, the second has nothing yet.
    fn paired() -> Self {
        let (a, b) = (said("a", Role::Active, 1), said("b", Role::Standby, 0));
        let mut first = Computer::new(a.clone(), b.clone());
        (first.me, first.booting, first.was_active) = (a.clone(), false, false);
        Self { now: 0, router: true, two: [first, Computer::new(b, a)] }
    }

    /// Paired, copied, and running for a while.
    fn steady() -> Self {
        let mut w = Self::paired();
        w.go_on(20 * SECOND);
        assert!(w.two[0].active() && w.two[1].me.ready && w.two[0].armed);
        w
    }

    fn talk(&self) -> bool {
        self.two.iter().all(|c| c.cable && c.state == State::On)
    }

    fn actives(&self) -> usize {
        self.two.iter().filter(|c| c.active()).count()
    }

    fn tell(&mut self, from: usize, leaving: Option<Leaving>) {
        if self.talk() {
            let said = self.two[from].told(self.now);
            let now = self.now;
            self.two[1 - from].hear(&said, leaving, now);
        }
    }

    fn happen(&mut self, e: Event) {
        match e {
            Event::Crash(n) => self.two[n].state = State::Off,
            Event::Quit(n) => {
                if self.two[n].state == State::On {
                    self.tell(n, Some(Leaving::Gone));
                }
                self.two[n].state = State::Off;
            }
            Event::Start(n) => {
                if self.two[n].state == State::Off {
                    self.two[n].state = State::Starting(self.now + RESTART);
                }
            }
            Event::Cable(n) => self.two[n].cable = !self.two[n].cable,
            Event::Router => self.router = !self.router,
            Event::Switch => {
                let ready = self.talk() && self.two.iter().any(|c| c.me.copied());
                if let Some(c) = self.two.iter_mut().find(|c| c.active() && ready) {
                    (c.me.role, c.me.fresh, c.me.ready, c.me.yielding, c.was_active) = (Role::Standby, true, true, true, false);
                    c.state = State::Starting(self.now + RESTART);
                }
            }
        }
    }

    fn tick(&mut self) {
        self.now += LOOK;
        let now = self.now;
        for c in &mut self.two {
            if matches!(c.state, State::Starting(at) if at <= now) {
                c.run(now);
            }
            if c.cable && self.router {
                c.witness_ok = now;
                c.witness_since.get_or_insert(now);
            } else {
                c.witness_since = None;
            }
        }
        if now.is_multiple_of(SECOND) {
            self.tell(0, None);
            self.tell(1, None);
        }
        for n in 0..2 {
            if self.two[n].state != State::On {
                continue;
            }
            let step = self.two[n].step(now);
            let reaches = self.talk();
            let theirs = self.two[1 - n].me.clone();
            let c = &mut self.two[n];
            match step {
                Step::Stay => {}
                Step::StepDown => {
                    (c.me.role, c.me.fresh, c.me.ready, c.me.yielding, c.was_active) = (Role::Standby, true, true, false, false);
                    c.state = State::Starting(now + RESTART);
                }
                Step::Follow | Step::TakeAfterCopy => {
                    if !reaches {
                        c.copied_for = 0;
                        continue;
                    }
                    c.me.ready &= !c.me.fresh;
                    (c.me.fresh, c.was_active) = (false, false);
                    c.copied_for += LOOK;
                    if c.copied_for >= COPY {
                        (c.me.ready, c.me.term) = (true, theirs.term);
                        if step == Step::TakeAfterCopy {
                            self.take(n);
                        }
                    }
                }
                Step::Take => self.take(n),
            }
        }
    }

    fn take(&mut self, n: usize) {
        let now = self.now;
        let c = &mut self.two[n];
        c.me = Said { term: rules::next_term(&c.me, Some(&c.peer)), role: Role::Active, fresh: true, ready: true, yielding: false, id: c.me.id.clone() };
        (c.go, c.was_active) = (true, false);
        self.tell(n, Some(Leaving::BackSoon));
        self.two[n].state = State::Starting(now + RESTART);
    }

    fn go_on(&mut self, time: u64) {
        let until = self.now + time;
        while self.now < until {
            self.tick();
        }
    }

    /// Go on until exactly one is in charge, never two; how long that took.
    fn until_one(&mut self, within: u64) -> u64 {
        let from = self.now;
        while self.actives() != 1 {
            assert!(self.now - from < within, "nobody in charge after {within} ms");
            self.tick();
            assert!(self.actives() < 2, "two in charge");
        }
        self.now - from
    }
}

#[test]
fn a_crash_is_taken_over_in_seconds_and_the_old_one_comes_back_as_the_spare() {
    let mut w = World::steady();
    w.happen(Event::Crash(0));
    let took = w.until_one(15 * SECOND);
    assert!(w.two[1].active() && took >= 9 * SECOND, "{took}");
    w.happen(Event::Start(0));
    for _ in 0..400 {
        w.tick();
        assert!(w.two[1].active() && w.actives() == 1);
    }
    assert!(w.two[0].me.copied() && w.two[0].me.term == w.two[1].me.term);
}

#[test]
fn quitting_hands_over_sooner_than_a_crash_and_needs_no_router() {
    let mut w = World::steady();
    w.happen(Event::Router);
    w.go_on(10 * SECOND);
    assert!(w.two[0].active(), "a dead router alone changes nothing");
    w.happen(Event::Quit(0));
    assert!(w.until_one(9 * SECOND) >= 5 * SECOND && w.two[1].active());
}

#[test]
fn the_one_whose_cable_is_out_stops_before_the_other_starts() {
    let mut w = World::steady();
    w.happen(Event::Cable(0));
    let mut stopped = None;
    for _ in 0..80 {
        w.tick();
        assert!(w.actives() < 2);
        if !w.two[0].active() {
            stopped.get_or_insert(w.now);
        }
    }
    assert!(w.two[1].active() && stopped.is_some());
    w.happen(Event::Cable(0));
    w.go_on(20 * SECOND);
    assert!(w.two[1].active() && w.two[0].me.copied(), "and it does not take back by itself");
}

#[test]
fn the_spares_own_cable_or_a_spare_that_is_off_disturbs_nobody() {
    for e in [Event::Cable(1), Event::Crash(1)] {
        let mut w = World::steady();
        w.happen(e);
        for _ in 0..1000 {
            w.tick();
            assert!(w.two[0].active() && w.actives() == 1, "{e:?}");
        }
        // It is known to be off by now, so a dead router does not stop the one in charge either.
        w.happen(Event::Router);
        w.go_on(60 * SECOND);
        assert!(w.two[0].active(), "{e:?}");
    }
}

#[test]
fn after_a_power_cut_the_one_that_was_in_charge_goes_on() {
    for (first, second) in [(0, 1), (1, 0)] {
        let mut w = World::steady();
        w.happen(Event::Crash(0));
        w.happen(Event::Crash(1));
        w.go_on(60 * SECOND);
        w.happen(Event::Start(first));
        w.go_on(5 * SECOND);
        w.happen(Event::Start(second));
        w.until_one(20 * SECOND);
        assert!(w.two[0].active(), "started {first} first");
    }
}

#[test]
fn either_one_starts_on_its_own() {
    // The main one, with the spare and the router both gone.
    let mut w = World::steady();
    for e in [Event::Crash(0), Event::Crash(1), Event::Router] {
        w.happen(e);
    }
    w.happen(Event::Start(0));
    assert!(w.until_one(70 * SECOND) >= 60 * SECOND);
    // The spare, when the main one never comes back.
    let mut w = World::steady();
    w.happen(Event::Crash(0));
    w.happen(Event::Crash(1));
    w.happen(Event::Start(1));
    assert!(w.until_one(130 * SECOND) >= 120 * SECOND && w.two[1].active());
}

#[test]
fn a_planned_switch_changes_places_and_one_that_nobody_takes_goes_back() {
    let mut w = World::steady();
    w.happen(Event::Switch);
    w.until_one(15 * SECOND);
    assert!(w.two[1].active());
    w.go_on(20 * SECOND);
    assert!(w.two[1].active() && w.two[0].me.copied());

    let mut w = World::steady();
    w.happen(Event::Switch);
    w.happen(Event::Crash(1));
    w.until_one(20 * SECOND);
    assert!(w.two[0].active());
}

#[test]
fn a_spare_without_a_whole_copy_never_takes_over() {
    let mut w = World::paired();
    w.tick();
    w.happen(Event::Crash(0));
    w.go_on(600 * SECOND);
    assert_eq!(w.actives(), 0);
}

fn event() -> impl Strategy<Value = Event> {
    let n = || 0..2usize;
    prop_oneof![
        3 => n().prop_map(Event::Crash),
        1 => n().prop_map(Event::Quit),
        4 => n().prop_map(Event::Start),
        3 => n().prop_map(Event::Cable),
        1 => Just(Event::Router),
        1 => Just(Event::Switch),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 512, ..ProptestConfig::default() })]

    /// Whatever happened, once everything is back there is one in charge and the other has its data. The one that
    /// runs stays, even when the other was in charge for a while since: what that one wrote is set aside, not merged.
    #[test]
    fn everything_back_ends_with_one_in_charge(events in prop::collection::vec((event(), 0..60_000u64), 0..12)) {
        let mut w = World::steady();
        for (e, wait) in events {
            w.happen(e);
            let mut both = 0;
            for _ in 0..wait / LOOK {
                w.tick();
                // Two in charge is only possible while they cannot talk; once they do, one goes within two beats.
                both = if w.actives() == 2 && w.talk() { both + LOOK } else { 0 };
                prop_assert!(both <= 2 * SECOND, "two in charge, in touch, for {both} ms after {e:?}");
            }
        }
        w.router = true;
        for n in 0..2 {
            w.two[n].cable = true;
            w.happen(Event::Start(n));
        }
        w.go_on(180 * SECOND);
        prop_assert_eq!(w.actives(), 1);
        let (on, by) = if w.two[0].active() { (0, 1) } else { (1, 0) };
        prop_assert!(w.two[by].me.copied() && w.two[by].me.term == w.two[on].me.term);
        let before = w.two[on].me.term;
        w.go_on(300 * SECOND);
        prop_assert!(w.two[on].active() && w.two[on].me.term == before, "and it stays so");
    }

    /// One thing going wrong in a pair that is well never puts two in charge, and somebody is within seconds.
    #[test]
    fn one_failure_never_puts_two_in_charge(which in 0..6usize, wait in 0..40u64) {
        let mut w = World::steady();
        w.go_on(wait * LOOK);
        w.happen([Event::Crash(0), Event::Crash(1), Event::Cable(0), Event::Cable(1), Event::Router, Event::Quit(0)][which]);
        for _ in 0..16 * SECOND / LOOK {
            w.tick();
            prop_assert!(w.actives() < 2);
        }
        for _ in 0..400 {
            w.tick();
            prop_assert_eq!(w.actives(), 1);
        }
    }
}

/// A look at exact times, for the edges the world above only passes by.
fn view<'a>(me: &'a Said, peer: &'a Said, silent: Duration) -> View<'a> {
    View { me, peer: Some(peer), silent, met: true, no_witness: Duration::ZERO, witness_for: rules::STEADY, booting: false, leaving: None }
}

#[test]
fn each_limit_holds_to_the_moment() {
    let (main, mut spare) = (said("a", Role::Active, 1), said("b", Role::Standby, 1));
    let just = |d: Duration| d.saturating_sub(ms(1));
    assert!(!rules::armed(true, &view(&main, &spare, Duration::ZERO)), "a spare that has nothing yet");
    spare.ready = true;
    assert!(rules::armed(false, &view(&main, &spare, just(rules::LOST))) && !rules::armed(false, &view(&main, &spare, rules::LOST)));
    assert!(rules::armed(true, &view(&main, &spare, just(rules::DISARM))) && !rules::armed(true, &view(&main, &spare, rules::DISARM)));
    let cut_off = View { no_witness: rules::LOST, ..view(&main, &spare, rules::DISARM) };
    assert!(rules::armed(true, &cut_off) && !rules::armed(true, &View { no_witness: just(rules::LOST), ..cut_off }));

    let later = said("b", Role::Active, 2);
    assert_eq!(rules::active(&view(&main, &later, just(rules::LOST)), false), Step::StepDown);
    assert_eq!(rules::active(&view(&main, &later, rules::LOST), false), Step::Stay, "what it said long ago");
    assert_eq!(rules::standby(&view(&spare, &main, just(rules::LOST))), Step::Follow);
    assert_eq!(rules::standby(&view(&spare, &main, rules::LOST)), Step::Stay);

    for (leaving, after) in [(None, rules::TAKEOVER), (Some(Leaving::Gone), rules::GONE), (Some(Leaving::BackSoon), rules::BACK_SOON)] {
        let at = |silent| View { leaving, ..view(&spare, &main, silent) };
        assert_eq!((rules::standby(&at(just(after))), rules::standby(&at(after))), (Step::Stay, Step::Take), "{leaving:?}");
        let no_witness = View { witness_for: Duration::ZERO, ..at(after) };
        assert_eq!(rules::standby(&no_witness) == Step::Take, leaving == Some(Leaving::Gone), "{leaving:?}");
    }
}

#[test]
fn of_two_standbys_the_one_with_the_newer_data_starts() {
    let make = |id: &str, term, fresh, ready| Said { fresh, ready, ..said(id, Role::Standby, term) };
    let step = |me: &Said, peer: &Said| rules::standby(&view(me, peer, Duration::ZERO));
    for (me, peer, first) in [
        (make("a", 2, false, true), make("b", 1, false, true), true),
        (make("a", 1, true, true), make("b", 1, false, true), true),
        (make("a", 1, false, true), make("b", 1, false, true), true),
        (make("b", 1, false, true), make("a", 0, false, false), true),
        (make("a", 0, false, true), make("b", 1, false, false), true),
    ] {
        assert_eq!((step(&me, &peer), step(&peer, &me)), (if first { Step::Take } else { Step::Stay }, Step::Stay), "{me:?} {peer:?}");
    }
    let (nothing, neither) = (make("a", 5, false, false), make("b", 0, false, false));
    assert_eq!((step(&nothing, &neither), step(&neither, &nothing)), (Step::Stay, Step::Stay));
    assert_eq!(step(&make("a", 0, false, true), &make("b", 1, true, false)), Step::Stay, "it wrote newer data itself");
    let handing = Said { yielding: true, ..make("b", 1, true, true) };
    assert_eq!((step(&make("a", 9, false, true), &handing), step(&handing, &make("a", 0, false, true))), (Step::TakeAfterCopy, Step::Stay));
    assert!(make("a", 1, false, true).copied() && !make("a", 1, true, true).copied() && !make("a", 1, false, false).copied());
}
