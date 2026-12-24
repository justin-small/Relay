//! Who is active: the decisions of a Relay that has a spare, with no clock and no network of their own, so every order of
//! failures can be tried in a test (`tests/spare_rules.rs`).
//!
//! Two computers cannot tell "the other one is off" from "the cable between us is out" by themselves, so each also asks a
//! **witness** (the router, or addresses the operator chose). The active one steps down once it has lost the spare *and* every
//! witness: it is the one that is cut off. The spare takes over only while a witness answers, and only after the active one has
//! had time to step down ([`FENCE`] is well under [`TAKEOVER`]).

use std::cmp::Ordering;
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// Cut off this long from the spare and from every witness, the active one stops.
pub const FENCE: Duration = Duration::from_secs(4);
/// The active one silent this long, with a witness answering, and the spare takes over.
pub const TAKEOVER: Duration = Duration::from_secs(10);
/// Silent this long is "not in touch".
pub const LOST: Duration = Duration::from_secs(3);
/// How long a witness has to have answered without a gap before it counts for a takeover.
pub const STEADY: Duration = Duration::from_secs(3);
/// The active one said it was stopping for good: the spare waits only for it to be gone.
pub const GONE: Duration = Duration::from_secs(5);
/// The active one said it was restarting.
pub const BACK_SOON: Duration = Duration::from_secs(90);
/// A spare that has not met the main one since it started (the whole building's power came back) leaves it time to boot.
pub const BOOT_WAIT: Duration = Duration::from_secs(120);
/// A main one that starts with neither the spare nor a witness in reach starts anyway after this long.
pub const ALONE: Duration = Duration::from_secs(60);
/// A spare out of touch this long, while a witness still answers, is off: it no longer makes the active one step down.
pub const DISARM: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Active,
    Standby,
}

/// The active one said goodbye.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Leaving {
    /// A restart: it is back in a moment.
    BackSoon,
    /// Quit, or the computer is shutting down.
    Gone,
}

/// What one side says about itself.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Said {
    pub id: String,
    pub role: Role,
    /// The active one's own term; for a standby, the term its data is from. Every takeover makes a higher one.
    pub term: u64,
    /// This side wrote its data itself while it was active, rather than copying it.
    #[serde(default)]
    pub fresh: bool,
    /// It holds a whole copy and could take over.
    #[serde(default)]
    pub ready: bool,
    /// It was active and is handing over on purpose.
    #[serde(default)]
    pub yielding: bool,
}

impl Said {
    /// It holds a whole copy of the other one's data, not only what it wrote itself before.
    pub fn copied(&self) -> bool {
        self.ready && !self.fresh
    }

    /// Which of two holds the newer data. Never equal for two different computers.
    fn newer(&self, other: &Self) -> Ordering {
        (self.term, self.fresh).cmp(&(other.term, other.fresh)).then_with(|| other.id.cmp(&self.id))
    }
}

/// What a side knows at one look.
#[derive(Clone, Debug)]
pub struct View<'a> {
    pub me: &'a Said,
    /// The other side as it last described itself, however long ago.
    pub peer: Option<&'a Said>,
    /// Since the two last exchanged anything, or since this side started.
    pub silent: Duration,
    /// They have met since this side started.
    pub met: bool,
    /// Since a witness last answered, or since this side started.
    pub no_witness: Duration,
    /// How long a witness has answered without a gap; zero when none does now.
    pub witness_for: Duration,
    /// It was the active one when it last ran and has only just started: nothing cut it off.
    pub booting: bool,
    pub leaving: Option<Leaving>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Stay,
    /// Active: stop, and become the standby.
    StepDown,
    /// Standby: follow the active one and copy from it.
    Follow,
    /// Standby: the other one is handing over, so copy what it has last and then take over.
    TakeAfterCopy,
    /// Standby: become the active one.
    Take,
}

/// The term of a takeover: above every term either side is known to have had.
pub fn next_term(me: &Said, peer: Option<&Said>) -> u64 {
    me.term.max(peer.map_or(0, |p| p.term)).saturating_add(1)
}

/// Whether the spare, as last heard, could take over by itself. `was` is the answer at the look before.
pub fn armed(was: bool, v: &View) -> bool {
    if v.leaving.is_some() {
        return false;
    }
    if v.silent < LOST {
        return v.peer.is_some_and(|p| p.role == Role::Standby && p.ready);
    }
    was && (v.silent < DISARM || v.no_witness >= LOST)
}

/// The active one's look. `armed` is [`armed`]'s answer.
pub fn active(v: &View, armed: bool) -> Step {
    let other_active = v.silent < LOST && v.peer.is_some_and(|p| p.role == Role::Active);
    // Both active: the later takeover stays, and on a tie the lower id.
    if other_active && v.peer.is_some_and(|p| (p.term, &v.me.id) > (v.me.term, &p.id)) {
        return Step::StepDown;
    }
    if armed && v.silent >= FENCE && v.no_witness >= FENCE {
        return Step::StepDown;
    }
    Step::Stay
}

/// The standby's look.
pub fn standby(v: &View) -> Step {
    let steady = v.witness_for >= STEADY;
    let able = v.me.ready || v.me.fresh;
    if let Some(peer) = v.peer.filter(|_| v.silent < LOST && v.met) {
        return match peer.role {
            Role::Active => Step::Follow,
            Role::Standby if v.me.yielding => Step::Stay,
            Role::Standby if peer.yielding => Step::TakeAfterCopy,
            Role::Standby if able && (!(peer.ready || peer.fresh) || v.me.newer(peer) == Ordering::Greater) => Step::Take,
            Role::Standby => Step::Stay,
        };
    }
    // It wrote its data itself, and nobody is known to have taken over since.
    let newest = v.me.fresh && v.peer.is_none_or(|p| p.term <= v.me.term);
    let take = if newest {
        // One that was cut off waits for a witness; one that only just started may be on its own.
        (steady && v.silent >= LOST) || (v.booting && v.silent >= ALONE)
    } else if !able {
        false
    } else if !v.met {
        steady && v.silent >= BOOT_WAIT
    } else {
        match v.leaving {
            Some(Leaving::Gone) => v.silent >= GONE,
            Some(Leaving::BackSoon) => steady && v.silent >= BACK_SOON,
            None => steady && v.silent >= TAKEOVER,
        }
    };
    if take {
        Step::Take
    } else {
        Step::Stay
    }
}
