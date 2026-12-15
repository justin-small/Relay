//! The SDR against the receivers (#365): the SDR sees carriers in dBFS and a receiver reports dBm, so they cannot be
//! compared directly. What can be compared is *whether* each sees the mic, and, once there are enough mics heard by both,
//! whether one mic's level sits far from the offset the others show (the dongle's own calibration, found from the data).

use serde_json::{json, Value};

/// A mic seen by both is flagged when its level is this far from the offset the rest show.
pub const DISAGREE_DB: f64 = 10.0;
/// Fewest mics heard by both before the offset means anything.
pub const ENOUGH: usize = 3;

/// What the SDR read for one mic.
#[derive(Clone, Copy, Debug)]
pub struct Sdr {
    pub dbfs: f32,
    pub over: f32,
}

/// What a receiver says about the same mic.
#[derive(Clone, Copy, Debug)]
pub struct Receiver {
    pub present: bool,
    pub rf_dbm: Option<i64>,
}

pub struct Mic<'a> {
    pub name: &'a str,
    pub mhz: f64,
    pub sdr: Option<Sdr>,
    pub receiver: Option<Receiver>,
}

pub struct Report {
    /// Median of (receiver dBm - SDR dBFS) over the mics both hear, when there are enough.
    pub offset_db: Option<f64>,
    pub findings: Vec<Value>,
}

fn finding(name: &str, level: &str, text: String) -> Value {
    json!({"name": name, "level": level, "text": text})
}

pub fn check(mics: &[Mic<'_>], margin_db: f32) -> Report {
    let both: Vec<(&Mic<'_>, f64)> = mics
        .iter()
        .filter_map(|m| {
            let (sdr, rx) = (m.sdr?, m.receiver?);
            (sdr.over >= margin_db && rx.present).then_some(())?;
            Some((m, rx.rf_dbm? as f64 - f64::from(sdr.dbfs)))
        })
        .collect();
    let offset_db = (both.len() >= ENOUGH).then(|| {
        let mut v: Vec<f64> = both.iter().map(|b| b.1).collect();
        v.sort_by(f64::total_cmp);
        v.get(v.len() / 2).copied().unwrap_or(0.0)
    });
    let mut findings = Vec::new();
    for m in mics {
        let (Some(sdr), Some(rx)) = (m.sdr, m.receiver) else { continue };
        let seen = sdr.over >= margin_db;
        if rx.present && !seen {
            findings.push(finding(
                m.name,
                "bad",
                format!("The receiver hears {} but the SDR sees no carrier at {:.3} MHz. Check the roster frequency, the antenna and the gain.", m.name, m.mhz),
            ));
        } else if !rx.present && seen {
            findings.push(finding(
                m.name,
                "warn",
                format!("The SDR sees a carrier at {:.3} MHz but the receiver does not hear {}. The frequency may be another transmitter's, or the receiver is on another channel.", m.mhz, m.name),
            ));
        }
    }
    if let Some(offset) = offset_db {
        for (m, this) in &both {
            if (this - offset).abs() > DISAGREE_DB {
                findings.push(finding(
                    m.name,
                    "warn",
                    format!("{}'s level disagrees: the receiver and the SDR differ by {this:.0} dB here, but by {offset:.0} dB for most mics.", m.name),
                ));
            }
        }
    }
    Report { offset_db, findings }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mic(name: &str, dbfs: f32, over: f32, present: bool, rf: Option<i64>) -> Mic<'_> {
        Mic { name, mhz: 518.425, sdr: Some(Sdr { dbfs, over }), receiver: Some(Receiver { present, rf_dbm: rf }) }
    }

    #[test]
    fn mics_both_hear_agree_and_the_offset_is_the_median() {
        let mics = [mic("A", -30.0, 40.0, true, Some(-60)), mic("B", -35.0, 35.0, true, Some(-66)), mic("C", -40.0, 30.0, true, Some(-69))];
        let r = check(&mics, 10.0);
        assert!(r.findings.is_empty(), "{:?}", r.findings);
        assert_eq!(r.offset_db, Some(-30.0));
    }

    #[test]
    fn the_receiver_hearing_what_the_sdr_cannot_is_the_loud_finding() {
        let r = check(&[mic("Pastor", -70.0, 2.0, true, Some(-55))], 10.0);
        assert_eq!(r.findings.len(), 1);
        assert_eq!(r.findings[0]["level"], "bad");
        assert!(r.findings[0]["text"].as_str().is_some_and(|t| t.contains("antenna")));
        assert_eq!(r.offset_db, None);
    }

    #[test]
    fn the_sdr_seeing_what_the_receiver_cannot_is_a_warning() {
        let r = check(&[mic("Choir", -30.0, 40.0, false, None)], 10.0);
        assert_eq!(r.findings.len(), 1);
        assert_eq!(r.findings[0]["level"], "warn");
    }

    #[test]
    fn a_mic_far_from_the_others_offset_is_flagged_only_when_there_are_enough_to_know() {
        let mut mics = vec![mic("A", -30.0, 40.0, true, Some(-60)), mic("B", -35.0, 35.0, true, Some(-65))];
        assert!(check(&mics, 10.0).findings.is_empty(), "two mics are not enough to call one wrong");
        mics.push(mic("C", -40.0, 30.0, true, Some(-70)));
        mics.push(mic("D", -30.0, 40.0, true, Some(-30)));
        let r = check(&mics, 10.0);
        assert_eq!(r.findings.len(), 1, "{:?}", r.findings);
        assert_eq!(r.findings[0]["name"], "D");
    }

    #[test]
    fn a_mic_with_no_reading_on_either_side_says_nothing() {
        let none = Mic { name: "X", mhz: 520.0, sdr: None, receiver: Some(Receiver { present: true, rf_dbm: Some(-60) }) };
        let other = Mic { name: "Y", mhz: 521.0, sdr: Some(Sdr { dbfs: -30.0, over: 40.0 }), receiver: None };
        assert!(check(&[none, other], 10.0).findings.is_empty());
    }
}
