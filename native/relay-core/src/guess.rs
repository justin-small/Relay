//! What a device is, from everything learned about it and the signs the modules gave ([`crate::finds`]). An answer in a product's own
//! protocol settles it. Without one, each clue is a separate reason to believe, and they add up: two that are each right three times
//! in four are together right about fifteen times in sixteen.

use crate::finds::{Answer, Facts, Known, Setup, Sign};

/// The least sure guess worth showing.
pub const LEAST: u8 = 30;
/// Sure enough to be shown as what the device is, next to others it also is.
pub const ALSO: u8 = 75;
/// Clues never make it as sure as an answer does.
const CLUES_MOST: f64 = 95.0;

/// What one probe of one module's sign heard.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Heard {
    pub module: &'static str,
    pub sign: &'static str,
    pub answer: Answer,
}

#[derive(Clone)]
pub struct Match {
    pub module: &'static str,
    pub sign: &'static Sign,
    pub sure: u8,
    pub why: Vec<String>,
    pub answer: Option<Answer>,
}

fn weigh(sign: &Sign, facts: &Facts) -> (u8, Vec<String>) {
    let mut doubt = 1.0;
    let mut why = Vec::new();
    for (clue, sure) in sign.clues.iter().filter(|(c, _)| c.fits(facts)) {
        doubt *= 1.0 - f64::from(*sure) / 100.0;
        let reason = clue.why();
        if !why.contains(&reason) {
            why.push(reason);
        }
    }
    let sure = ((1.0 - doubt) * 100.0).min(CLUES_MOST).round();
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "between 0 and 95")]
    (sure as u8, why)
}

fn weighed(module: &'static str, sign: &'static Sign, facts: &Facts, heard: &[Heard]) -> Match {
    let (sure, mut why) = weigh(sign, facts);
    let best = heard.iter().filter(|h| h.module == module && h.sign == sign.id).max_by_key(|h| h.answer.sure);
    if best.is_some() {
        why.insert(0, "it answered as one".to_owned());
    }
    Match { module, sign, sure: best.map_or(sure, |h| h.answer.sure.max(sure)), why, answer: best.map(|h| h.answer.clone()) }
}

fn useful(setup: Setup) -> bool {
    matches!(setup, Setup::Add | Setup::SwitchOn)
}

/// Every likely match, the surest first. A computer can be several things at once: a Mac running two programs Relay works with
/// matches both.
pub fn matches(facts: &Facts, heard: &[Heard], known: &[Known]) -> Vec<Match> {
    let mut all: Vec<Match> = known.iter().flat_map(|k| k.signs.iter().map(|s| weighed(k.module, s, facts, heard))).collect();
    // "Something else by this maker" is no news about a device its module knows exactly.
    let exact: Vec<&str> = all.iter().filter(|m| useful(m.sign.setup) && m.sure >= ALSO).map(|m| m.module).collect();
    all.retain(|m| m.answer.is_some() || useful(m.sign.setup) || !exact.contains(&m.module));
    let settled = all.iter().any(|m| m.answer.is_some() && m.sure >= 85);
    // Once the device has said what it is, an open port says little about what else it might be.
    let least = if settled { ALSO } else { LEAST };
    all.retain(|m| m.sure >= least);
    // A computer that runs a program Relay works with is listed as that program first.
    let runs = all.iter().any(|m| useful(m.sign.setup) && level(m.sure) != "maybe");
    // Stable, so of two as sure, the first module's comes first.
    all.sort_by_key(|m| (runs && m.sign.setup == Setup::Computer, std::cmp::Reverse(m.sure), m.answer.is_none(), !useful(m.sign.setup)));
    all.truncate(8);
    all
}

pub fn level(sure: u8) -> &'static str {
    match sure {
        85.. => "sure",
        60.. => "likely",
        LEAST.. => "maybe",
        _ => "unknown",
    }
}

/// The name the device goes by, or empty: the one it gave, its announced or host name, else nothing.
pub fn name(facts: &Facts, best: Option<&Match>) -> String {
    let answered = best.and_then(|m| m.answer.as_ref()).map(|a| a.name.trim()).filter(|n| !n.is_empty());
    let host = Some(facts.hostname.trim_end_matches(".local")).filter(|h| !h.is_empty());
    let announced = facts.services.iter().map(|s| s.name.trim()).find(|n| !n.is_empty());
    let name = answered.or(host).or(announced).unwrap_or("");
    name.chars().filter(|c| !c.is_control()).take(60).collect()
}
