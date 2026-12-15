//! Clean-frequency finder (issue 368): choose N channels from a sweep that avoid occupied spectrum and keep
//! third-order intermodulation products (2a-b) off every chosen channel.

/// Third-order products 2a-b and 2b-a for every pair.
pub fn third_order(freqs: &[f64]) -> Vec<f64> {
    let mut v = vec![];
    for (i, a) in freqs.iter().enumerate() {
        for b in &freqs[i + 1..] {
            v.push(2.0 * a - b);
            v.push(2.0 * b - a);
        }
    }
    v
}

#[cfg(test)]
fn clashes(set: &[f64], guard: f64) -> bool {
    let p = third_order(set);
    set.iter().any(|f| p.iter().any(|x| (x - f).abs() < guard))
}

/// Adding `f` to `set` makes a third-order product land on a member, or on `f` itself. Only products that involve `f`
/// count: whatever `set` already does among itself is not `f`'s doing.
fn adds_clash(set: &[f64], f: f64, guard: f64) -> bool {
    let hits = |x: f64| set.iter().chain(std::iter::once(&f)).any(|m| (x - m).abs() < guard);
    set.iter().any(|a| hits(2.0 * f - a) || hits(2.0 * a - f))
        || set.iter().enumerate().any(|(i, a)| set.iter().skip(i + 1).any(|b| (2.0 * a - b - f).abs() < guard || (2.0 * b - a - f).abs() < guard))
}

/// `occupied(f)` says a candidate frequency has a carrier or interferer. Greedy from the band bottom.
pub fn pick(start: f64, stop: f64, step: f64, n: usize, spacing: f64, guard: f64, occupied: impl Fn(f64) -> bool) -> Vec<f64> {
    pick_among(&[], start, stop, step, n, spacing, guard, occupied)
}

/// As `pick`, for a room that already has mics on `fixed` frequencies: the new channels keep clear of those too, and
/// only the new ones are returned.
#[allow(clippy::too_many_arguments, reason = "the band, the spacing rules and the occupied test are each one plain number or closure")]
pub fn pick_among(fixed: &[f64], start: f64, stop: f64, step: f64, n: usize, spacing: f64, guard: f64, occupied: impl Fn(f64) -> bool) -> Vec<f64> {
    let mut chosen: Vec<f64> = fixed.to_vec();
    let mut f = start;
    while f <= stop && chosen.len() < fixed.len() + n {
        if !occupied(f) && chosen.iter().all(|c| (c - f).abs() >= spacing) && !adds_clash(&chosen, f, guard) {
            chosen.push(f);
        }
        f += step;
    }
    chosen.split_off(fixed.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn products_are_computed() {
        let p = third_order(&[600.0, 610.0]);
        assert!(p.contains(&590.0) && p.contains(&620.0));
    }

    #[test]
    fn picks_n_clean_channels_without_clashes() {
        let busy = |f: f64| (f - 510e6).abs() < 1e6; // an interferer at 510 MHz
        let got = pick(500e6, 520e6, 25e3, 6, 400e3, 100e3, busy);
        assert_eq!(got.len(), 6);
        assert!(got.iter().all(|f| (f - 510e6).abs() >= 1e6));
        assert!(!clashes(&got, 100e3));
    }

    #[test]
    fn new_channels_keep_clear_of_the_mics_already_in_the_room() {
        let fixed = [510.0e6, 510.4e6];
        let got = pick_among(&fixed, 505e6, 515e6, 25e3, 4, 300e3, 100e3, |_| false);
        assert_eq!(got.len(), 4);
        assert!(got.iter().all(|f| fixed.iter().all(|x| (x - f).abs() >= 300e3)));
        let all: Vec<f64> = fixed.iter().chain(&got).copied().collect();
        assert!(!clashes(&all, 100e3), "{got:?}");
    }

    #[test]
    fn a_room_whose_mics_already_clash_still_gets_new_channels() {
        // 2*500.2 - 500.4 = 500.0 lands on the first mic: the fixed set clashes by itself.
        let fixed = [500.0e6, 500.2e6, 500.4e6];
        let got = pick_among(&fixed, 520e6, 530e6, 25e3, 3, 300e3, 50e3, |_| false);
        assert_eq!(got.len(), 3);
    }

    #[test]
    fn gives_fewer_when_the_band_is_full() {
        assert!(pick(500e6, 501e6, 25e3, 6, 400e3, 100e3, |_| false).len() < 6);
    }
}
