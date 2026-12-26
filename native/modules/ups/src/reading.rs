//! What a UPS says, and what that means. No network here.

use relay_core::snmp::Value;

/// UPS-MIB (RFC 1628).
const STD_MODEL: &[u32] = &[1, 3, 6, 1, 2, 1, 33, 1, 1, 2, 0];
const STD_BATTERY: &[u32] = &[1, 3, 6, 1, 2, 1, 33, 1, 2, 1, 0];
const STD_MINUTES: &[u32] = &[1, 3, 6, 1, 2, 1, 33, 1, 2, 3, 0];
const STD_CHARGE: &[u32] = &[1, 3, 6, 1, 2, 1, 33, 1, 2, 4, 0];
const STD_SOURCE: &[u32] = &[1, 3, 6, 1, 2, 1, 33, 1, 4, 1, 0];
const STD_LOAD: &[u32] = &[1, 3, 6, 1, 2, 1, 33, 1, 4, 4, 1, 5, 1];
/// APC `PowerNet`.
const APC_MODEL: &[u32] = &[1, 3, 6, 1, 4, 1, 318, 1, 1, 1, 1, 1, 1, 0];
const APC_BATTERY: &[u32] = &[1, 3, 6, 1, 4, 1, 318, 1, 1, 1, 2, 1, 1, 0];
const APC_CHARGE: &[u32] = &[1, 3, 6, 1, 4, 1, 318, 1, 1, 1, 2, 2, 1, 0];
/// Time ticks: hundredths of a second.
const APC_RUNTIME: &[u32] = &[1, 3, 6, 1, 4, 1, 318, 1, 1, 1, 2, 2, 3, 0];
const APC_SOURCE: &[u32] = &[1, 3, 6, 1, 4, 1, 318, 1, 1, 1, 4, 1, 1, 0];
const APC_LOAD: &[u32] = &[1, 3, 6, 1, 4, 1, 318, 1, 1, 1, 4, 2, 3, 0];

pub const ASK: [&[u32]; 12] = [STD_MODEL, STD_BATTERY, STD_MINUTES, STD_CHARGE, STD_SOURCE, STD_LOAD, APC_MODEL, APC_BATTERY, APC_CHARGE, APC_RUNTIME, APC_SOURCE, APC_LOAD];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Source {
    #[default]
    Unknown,
    Mains,
    Battery,
    Bypass,
}

impl Source {
    /// How it was at the first answer, for the timeline.
    pub fn at_first(self) -> &'static str {
        match self {
            Self::Unknown => "but it does not say where its power comes from",
            Self::Mains => "on mains power",
            Self::Battery => "on battery",
            Self::Bypass => "on bypass",
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::Mains => "mains",
            Self::Battery => "battery",
            Self::Bypass => "bypass",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Reading {
    pub model: String,
    pub source: Source,
    /// The UPS itself says its battery is low or worn out.
    pub battery_low: bool,
    pub charge: Option<i64>,
    pub minutes: Option<i64>,
    pub load: Option<i64>,
}

/// `None` when the device answered but has none of these variables, so is not a UPS Relay can read.
pub fn read(binds: &[(Vec<u32>, Value)]) -> Option<Reading> {
    let get = |oid: &[u32]| binds.iter().find(|(o, _)| o == oid).map(|(_, v)| v).filter(|v| **v != Value::Missing);
    let number = |oid: &[u32]| get(oid).and_then(Value::number);
    let percent = |a: &[u32], b: &[u32]| number(a).or_else(|| number(b)).filter(|n| (0..=200).contains(n));
    let source = match (number(STD_SOURCE), number(APC_SOURCE)) {
        (Some(5), _) | (_, Some(3)) => Source::Battery,
        (Some(3 | 6 | 7), _) | (None, Some(2 | 4 | 12)) => Source::Mains,
        (Some(4), _) | (None, Some(6 | 9 | 10)) => Source::Bypass,
        _ => Source::Unknown,
    };
    let reading = Reading {
        model: get(STD_MODEL).or_else(|| get(APC_MODEL)).map_or_default(Value::text).chars().take(60).collect(),
        source,
        battery_low: matches!(number(STD_BATTERY), Some(3 | 4)) || matches!(number(APC_BATTERY), Some(3 | 4)),
        charge: percent(STD_CHARGE, APC_CHARGE),
        minutes: number(STD_MINUTES).or_else(|| number(APC_RUNTIME).map(|t| t / 6000)).filter(|n| (0..100_000).contains(n)),
        load: percent(STD_LOAD, APC_LOAD),
    };
    let nothing = number(STD_SOURCE).is_none() && number(APC_SOURCE).is_none() && reading.charge.is_none() && number(STD_BATTERY).is_none() && number(APC_BATTERY).is_none();
    (!nothing).then_some(reading)
}

/// How many polls in a row go unanswered before a UPS is called lost: one dropped datagram is nothing.
pub const MISSES: u32 = 3;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub reading: Option<Reading>,
    pub misses: u32,
    pub lost: bool,
    pub on_battery: bool,
    pub low: bool,
}

impl State {
    pub fn alarmed(&self) -> bool {
        self.lost || self.on_battery || self.low
    }
}

/// Take in one poll's answer and say what changed, as sentences without the UPS's name.
pub fn step(state: &mut State, got: Option<Reading>, low_pct: i64) -> Vec<&'static str> {
    let mut said = Vec::new();
    let Some(reading) = got else {
        state.misses = state.misses.saturating_add(1);
        if state.misses >= MISSES && !state.lost {
            state.lost = true;
            said.push("stopped answering");
        }
        return said;
    };
    state.misses = 0;
    if state.lost {
        state.lost = false;
        said.push("is answering again");
    }
    // An answer that does not say where the power comes from leaves what was known.
    let on_battery = match reading.source {
        Source::Battery => true,
        Source::Unknown => state.on_battery,
        Source::Mains | Source::Bypass => false,
    };
    if on_battery != state.on_battery {
        said.push(if on_battery { "is running on battery" } else { "has mains power again" });
        state.on_battery = on_battery;
    }
    // A full battery charging after an outage is not an alarm: low counts while on battery, or when the UPS says so.
    let low = reading.battery_low || (on_battery && reading.charge.is_some_and(|c| c <= low_pct));
    if low != state.low {
        said.push(if low { "has a low battery" } else { "no longer has a low battery" });
        state.low = low;
    }
    state.reading = Some(reading);
    said
}
