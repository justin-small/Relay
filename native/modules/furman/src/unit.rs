//! What one sequencer last said, and which of its troubles are new.

/// Polls with no answer before a unit is called lost: one lost reply is nothing.
pub const MISSES: u8 = 2;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Unit {
    pub model: String,
    pub serial: String,
    pub firmware: String,
    /// `PROTECT=`, `OK` when all is well.
    pub protect: Option<String>,
    /// `ALARM=`: the force off input is active.
    pub forced_off: Option<bool>,
    /// `KEY=`, `REM` when the key switch is in REMOTE.
    pub key: Option<String>,
    pub outlets: [Option<bool>; 3],
    pub volts: Option<f64>,
    pub amps: Option<f64>,
    pub watts: Option<f64>,
    pub misses: u8,
    /// Whether it has ever answered a status query.
    pub heard: bool,
}

/// The troubles worth an alert.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Trouble {
    pub lost: bool,
    pub protect: bool,
    pub forced_off: bool,
    pub key: bool,
}

impl Trouble {
    pub fn any(self) -> bool {
        self.lost || self.protect || self.forced_off || self.key
    }

    /// What changed from `before`, as sentences after the unit's name, and whether anything got worse.
    pub fn since(self, before: Self) -> (Vec<&'static str>, bool) {
        let changes = [
            (before.lost, self.lost, "stopped answering", "is answering again"),
            (before.protect, self.protect, "reports a protection fault", "no longer reports a protection fault"),
            (before.forced_off, self.forced_off, "is forced off", "is no longer forced off"),
            (before.key, self.key, "has its key switch out of REMOTE", "has its key switch back in REMOTE"),
        ];
        let worse = changes.iter().any(|(was, is, ..)| !was && *is);
        (changes.iter().filter(|(was, is, ..)| was != is).map(|&(_, is, on, off)| if is { on } else { off }).collect(), worse)
    }
}

impl Unit {
    /// Its troubles now. A lost unit keeps the ones it last had, so an unanswered poll clears nothing.
    pub fn trouble(&self, chain_lost: bool) -> Trouble {
        Trouble {
            lost: chain_lost || self.misses >= MISSES,
            protect: self.protect.as_deref().is_some_and(|p| !p.eq_ignore_ascii_case("OK")),
            forced_off: self.forced_off == Some(true),
            key: self.key.as_deref().is_some_and(|k| !k.eq_ignore_ascii_case("REM")),
        }
    }
}
