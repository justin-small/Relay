//! What a sweep tells you (issues 366, 365): the strongest carriers in it, a compact copy to keep as a venue baseline,
//! and what is new compared with that baseline. A sweep is rising `(frequency Hz, dBFS)` points; everything here works
//! on those, so synthetic points test it.

/// A carrier found in a sweep.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Peak {
    pub hz: f64,
    pub dbfs: f32,
    /// dB above the sweep's noise floor.
    pub over: f32,
}

/// A carrier that is new, or much stronger, than the baseline said.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Interferer {
    pub hz: f64,
    pub dbfs: f32,
    /// How far above the baseline's level there (relative to each sweep's own floor), or above its floor if the baseline
    /// had nothing there.
    pub rise_db: f32,
}

/// Peaks closer than this are one carrier (a mic's carrier is about 200 kHz wide, a TV pilot far narrower).
pub const MERGE_HZ: f64 = 50_000.0;

/// The median point: a floor that carriers do not move.
pub fn floor_of(points: &[(f64, f32)]) -> f32 {
    let mut v: Vec<f32> = points.iter().map(|p| p.1).collect();
    if v.is_empty() {
        return f32::NEG_INFINITY;
    }
    v.sort_by(f32::total_cmp);
    v.get(v.len() / 2).copied().unwrap_or(f32::NEG_INFINITY)
}

/// Peak-hold the points into `step_hz` bins, which keeps a sweep to a size worth storing and drawing. Bins start at the
/// first point's frequency. Use the bin centre, capped at the last measured frequency for a partial bin.
pub fn bin(points: &[(f64, f32)], step_hz: f64) -> Vec<(f64, f32)> {
    let Some(first) = points.first() else { return Vec::new() };
    let start = first.0;
    let stop = points.last().unwrap_or(first).0;
    let mut out: Vec<(f64, f32)> = Vec::new();
    let mut at = usize::MAX;
    for (hz, v) in points {
        let i = ((hz - start) / step_hz).max(0.0) as usize;
        if i == at {
            if let Some(last) = out.last_mut() {
                last.1 = last.1.max(*v);
            }
        } else {
            at = i;
            out.push(((start + (i as f64 + 0.5) * step_hz).min(stop), *v));
        }
    }
    out
}

/// Carriers at least `over_db` above the floor: local maxima, with those within `MERGE_HZ` of a stronger one dropped.
pub fn peaks(points: &[(f64, f32)], over_db: f32) -> Vec<Peak> {
    let floor = floor_of(points);
    let mut found: Vec<Peak> = Vec::new();
    for (i, p) in points.iter().enumerate() {
        let lo = i.saturating_sub(2);
        let hi = (i + 3).min(points.len());
        let top = points.get(lo..hi).is_some_and(|w| w.iter().all(|q| q.1 <= p.1));
        if top && p.1 > floor + over_db {
            found.push(Peak { hz: p.0, dbfs: p.1, over: p.1 - floor });
        }
    }
    found.sort_by(|a, b| b.dbfs.total_cmp(&a.dbfs));
    let mut kept: Vec<Peak> = Vec::new();
    for p in found {
        if kept.iter().all(|k| (k.hz - p.hz).abs() >= MERGE_HZ) {
            kept.push(p);
        }
    }
    kept.sort_by(|a, b| a.hz.total_cmp(&b.hz));
    kept
}

/// The strongest point within `width_hz` of `hz`, if the sweep covers it.
pub fn level_near(points: &[(f64, f32)], hz: f64, width_hz: f64) -> Option<f32> {
    let from = points.partition_point(|p| p.0 < hz - width_hz);
    points.get(from..)?.iter().take_while(|p| p.0 <= hz + width_hz).map(|p| p.1).reduce(f32::max)
}

/// Carriers in `now` that the baseline did not have, or that are `tolerance_db` or more stronger. Each sweep is read
/// against its own floor, so a different gain does not look like interference. Two sweeps of the same room differ by about
/// 2 dB on average, so a tolerance under 4 will cry wolf.
pub fn new_against(baseline: &[(f64, f32)], now: &[(f64, f32)], over_db: f32, tolerance_db: f32) -> Vec<Interferer> {
    let (base_floor, floor) = (floor_of(baseline), floor_of(now));
    peaks(now, over_db)
        .into_iter()
        .filter_map(|p| {
            let before = level_near(baseline, p.hz, MERGE_HZ).map_or(0.0, |b| b - base_floor);
            let rise = (p.dbfs - floor) - before;
            (rise >= tolerance_db).then_some(Interferer { hz: p.hz, dbfs: p.dbfs, rise_db: rise })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A flat floor at -60 with carriers (frequency, dBFS) every 5 kHz across 500 to 510 MHz.
    fn sweep(carriers: &[(f64, f32)]) -> Vec<(f64, f32)> {
        (0..2000)
            .map(|i| {
                let hz = 500e6 + f64::from(i) * 5_000.0;
                let v = carriers
                    .iter()
                    .filter(|(c, _)| (c - hz).abs() < 30_000.0)
                    .map(|(c, v)| v - ((c - hz).abs() / 5_000.0) as f32 * 3.0)
                    .fold(-60.0, f32::max);
                (hz, v)
            })
            .collect()
    }

    #[test]
    fn the_floor_ignores_carriers() {
        let s = sweep(&[(502e6, -20.0), (505e6, -25.0)]);
        assert!((floor_of(&s) + 60.0).abs() < 0.01);
        assert!(floor_of(&[]).is_infinite());
    }

    #[test]
    fn peaks_are_found_once_each_and_in_order() {
        let s = sweep(&[(505e6, -25.0), (502e6, -20.0), (507e6, -58.0)]);
        let p = peaks(&s, 10.0);
        assert_eq!(p.len(), 2, "{p:?}"); // the -58 one is only 2 dB over the floor
        assert!((p[0].hz - 502e6).abs() < 5_000.0 && (p[1].hz - 505e6).abs() < 5_000.0);
        assert!((p[0].over - 40.0).abs() < 0.5);
    }

    #[test]
    fn binning_keeps_the_strongest_point_and_shrinks_the_sweep() {
        let s = sweep(&[(502e6, -20.0)]);
        let b = bin(&s, 25_000.0);
        assert_eq!(b.len(), 400);
        assert!(b.iter().any(|p| (p.0 - 502e6).abs() < 25_000.0 && p.1 > -21.0));
        assert!(bin(&[], 25_000.0).is_empty());
        let partial = [(0.0, -30.0), (25_000.0, -40.0), (26_000.0, -20.0)];
        assert_eq!(bin(&partial, 25_000.0), [(12_500.0, -30.0), (26_000.0, -20.0)]);
        assert_eq!(bin(&[(100.0, -10.0)], 25_000.0), [(100.0, -10.0)]);
    }

    #[test]
    fn level_near_reads_the_neighbourhood() {
        let s = sweep(&[(502e6, -20.0)]);
        assert!(level_near(&s, 502e6, 10_000.0).is_some_and(|v| v > -21.0));
        assert!(level_near(&s, 509e6, 10_000.0).is_some_and(|v| v < -59.0));
        assert_eq!(level_near(&s, 400e6, 10_000.0), None);
    }

    #[test]
    fn only_what_is_new_or_much_stronger_than_the_baseline_is_flagged() {
        let base = sweep(&[(502e6, -20.0), (505e6, -30.0)]);
        // 502 unchanged, 505 now 12 dB stronger, 508 is new, and the whole sweep sits 5 dB higher (a gain change).
        let now: Vec<(f64, f32)> = sweep(&[(502e6, -20.0), (505e6, -18.0), (508e6, -35.0)]);
        let flagged = new_against(&base, &now, 10.0, 6.0);
        let at: Vec<f64> = flagged.iter().map(|i| (i.hz / 1e6).round()).collect();
        assert_eq!(at, vec![505.0, 508.0], "{flagged:?}");
        let louder: Vec<(f64, f32)> = base.iter().map(|p| (p.0, p.1 + 5.0)).collect();
        assert!(new_against(&base, &louder, 10.0, 6.0).is_empty(), "a gain change is not interference");
    }
}
