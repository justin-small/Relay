//! Reading a roster of mics with a tuner that sees one 2.4 MHz slice at a time (issues 362, 364).
//!
//! The RTL-SDR puts a spike at its tuner centre, so a mic is read 300 kHz off the centre, never on it. Mics within
//! about a megahertz of each other share one tune; the rest need a tune each, so the reader hops.

/// How far above a mic the tuner centre sits.
pub const OFFSET_HZ: f64 = 300_000.0;
/// Closest a mic may sit to the tuner centre without reading the spike.
pub const MIN_OFFSET_HZ: f64 = 150_000.0;
/// Farthest from the centre a mic is read: the capture's edges roll off.
pub const MAX_OFFSET_HZ: f64 = 960_000.0;
/// A mic's carrier is read as the strongest bin this wide around its frequency.
pub const WIDTH_HZ: f64 = 150_000.0;

/// Mics read from one tune.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub center: u32,
    /// Indexes into the frequencies that were grouped.
    pub members: Vec<usize>,
}

/// Which mics share a tune. Frequencies are in Hz; one that no tuner can reach (above `u32`) is left out.
pub fn group(freqs_hz: &[f64]) -> Vec<Group> {
    let mut order: Vec<usize> = (0..freqs_hz.len()).filter(|&i| freqs_hz.get(i).is_some_and(|f| *f > 0.0 && *f < 4e9)).collect();
    order.sort_by(|&a, &b| freqs_hz.get(a).unwrap_or(&0.0).total_cmp(freqs_hz.get(b).unwrap_or(&0.0)));
    let mut taken = vec![false; freqs_hz.len()];
    let mut out = Vec::new();
    for &first in &order {
        if taken.get(first).copied().unwrap_or(true) {
            continue;
        }
        let center = freqs_hz.get(first).copied().unwrap_or(0.0) + OFFSET_HZ;
        let mut members = Vec::new();
        for &j in &order {
            let off = (freqs_hz.get(j).copied().unwrap_or(0.0) - center).abs();
            if !taken.get(j).copied().unwrap_or(true) && (MIN_OFFSET_HZ..=MAX_OFFSET_HZ).contains(&off) {
                members.push(j);
                if let Some(t) = taken.get_mut(j) {
                    *t = true;
                }
            }
        }
        out.push(Group { center: center as u32, members });
    }
    out
}

/// One mic's reading from a spectrum taken at `center`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reading {
    pub dbfs: f32,
    /// The spectrum's noise floor (its median bin).
    pub floor: f32,
}

impl Reading {
    /// dB above the floor: what says a carrier is there, whatever the gain.
    pub fn over(&self) -> f32 {
        self.dbfs - self.floor
    }
}

/// Read the mic at `freq_hz` from a spectrum (`dsp::power_spectrum`) taken at tuner centre `center`.
pub fn measure(spec: &[f32], rate: u32, center: u32, freq_hz: f64) -> Reading {
    Reading { dbfs: crate::dsp::level_at(spec, rate, freq_hz - f64::from(center), WIDTH_HZ), floor: crate::dsp::noise_floor(spec) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp;

    #[test]
    fn mics_within_a_megahertz_share_a_tune_and_none_sits_on_the_spike() {
        let f = [518.425e6, 518.9e6, 519.3e6, 540.0e6];
        let g = group(&f);
        assert_eq!(g.len(), 2);
        assert_eq!(g[0].members, vec![0, 1, 2]);
        assert_eq!(g[1].members, vec![3]);
        for grp in &g {
            for &m in &grp.members {
                let off = (f[m] - f64::from(grp.center)).abs();
                assert!((MIN_OFFSET_HZ..=MAX_OFFSET_HZ).contains(&off), "{off}");
            }
        }
    }

    #[test]
    fn a_mic_near_the_first_tunes_centre_gets_a_tune_of_its_own() {
        // 518.6 is 100 kHz from the centre the first mic picks (518.725): that is the spike.
        let g = group(&[518.425e6, 518.625e6]);
        assert_eq!(g.len(), 2);
        assert!(g.iter().all(|x| x.members.len() == 1));
    }

    #[test]
    fn every_mic_is_in_exactly_one_group_and_nonsense_is_left_out() {
        let f = [600e6, 470e6, 471e6, 472.5e6, 0.0, 5e9, 608e6];
        let g = group(&f);
        let mut seen: Vec<usize> = g.iter().flat_map(|x| x.members.clone()).collect();
        seen.sort_unstable();
        assert_eq!(seen, vec![0, 1, 2, 3, 6]);
        assert!(group(&[]).is_empty());
    }

    #[test]
    fn two_mics_read_through_one_capture() {
        let rate = 2_400_000;
        let center = group(&[518.425e6, 519.0e6])[0].center;
        let raw = dsp::synth(rate, &[(518.425e6 - f64::from(center), 0.4), (519.0e6 - f64::from(center), 0.1)], 1 << 17, 0.05); // noise dithers the 8-bit rounding, which would otherwise leave spurs
        let spec = dsp::power_spectrum(&raw, 4096);
        let (a, b) = (measure(&spec, rate, center, 518.425e6), measure(&spec, rate, center, 519.0e6));
        assert!((a.dbfs - b.dbfs - 12.0).abs() < 2.0, "{a:?} {b:?}");
        assert!(a.over() > 30.0 && b.over() > 20.0);
        // 518.8 would read the DC spike the 8-bit conversion leaves at the centre; 518.9 is clear of it and of both mics.
        let quiet = measure(&spec, rate, center, 518.9e6);
        assert!(quiet.over() < 12.0, "{quiet:?}");
    }
}
