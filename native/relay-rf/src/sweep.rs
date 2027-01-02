//! Band sweep (issue 366): hop the tuner across a band using the middle of each capture, and stitch one spectrum.
use crate::{dsp, IqSource};

/// The tuner puts a DC spike at its centre, so each hop keeps only the stretch from 5% to 37.5% of the sample rate
/// ABOVE its centre (the far edges roll off). The next hop's centre sits one stretch higher, so the stretches meet
/// with no overlap, no gap, and no hop's spike inside what it keeps.
const SKIP: f64 = 0.05;
const KEEP_TO: f64 = 0.375;

pub struct Plan {
    pub centers: Vec<u32>,
    pub step_hz: f64,
}

pub fn plan(start_hz: u32, stop_hz: u32, rate: u32) -> Plan {
    let step_hz = f64::from(rate) * (KEEP_TO - SKIP);
    let mut centers = vec![];
    let mut c = f64::from(start_hz) - f64::from(rate) * SKIP;
    while c + f64::from(rate) * SKIP < f64::from(stop_hz) {
        centers.push(c as u32);
        c += step_hz;
    }
    Plan { centers, step_hz }
}

pub struct Sweep {
    /// (frequency Hz, dBFS) points, rising.
    pub points: Vec<(f64, f32)>,
    pub seconds: f64,
}

pub fn run<S: IqSource>(src: &mut S, start: u32, stop: u32, bins: usize, frames: usize) -> Result<Sweep, String> {
    let rate = src.sample_rate();
    let p = plan(start, stop, rate);
    let t0 = std::time::Instant::now();
    let mut points = vec![];
    let mut raw = vec![0u8; bins * frames * 2];
    for &c in &p.centers {
        src.tune(c)?;
        let mut got = 0;
        // what was captured before the retune still holds the old frequency
        src.flush()?;
        while got < raw.len() {
            let n = src.read(&mut raw[got..])?;
            if n == 0 {
                return Err("short read".into());
            }
            got += n;
        }
        let spec = dsp::fft_shift(&dsp::power_spectrum(&raw, bins));
        let (lo, hi) = (((0.5 + SKIP) * bins as f64) as usize, ((0.5 + KEEP_TO) * bins as f64) as usize);
        for (i, v) in spec.iter().enumerate().take(hi).skip(lo) {
            // The first bin rounds down and the last hop can extend beyond the band.
            let hz = f64::from(c) + (i as f64 - bins as f64 / 2.0) * f64::from(rate) / bins as f64;
            if (f64::from(start)..=f64::from(stop)).contains(&hz) {
                points.push((hz, *v));
            }
        }
    }
    Ok(Sweep { points, seconds: t0.elapsed().as_secs_f64() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_covers_the_band_and_no_hop_keeps_its_own_centre() {
        let p = plan(470_000_000, 608_000_000, 2_400_000);
        assert_eq!(p.centers.len(), 177); // 138 MHz / 780 kHz
        for w in p.centers.windows(2) {
            assert_eq!(w[1] - w[0], 780_000);
        }
        let first_kept = f64::from(p.centers[0]) + 2_400_000.0 * SKIP;
        let last_kept = f64::from(*p.centers.last().unwrap()) + 2_400_000.0 * KEEP_TO;
        assert!(first_kept <= 470_000_000.0 + 1.0 && last_kept >= 608_000_000.0);
    }

    #[test]
    fn a_carrier_at_a_hop_centre_is_still_seen_and_no_spike_is_invented() {
        // Fake puts a DC spike (a tone at offset 0) in every capture, like the real tuner.
        let mut f = Fake { center: 0, tone_hz: 521_300_000.0, dc: true };
        let s = run(&mut f, 500_000_000, 540_000_000, 2048, 8).unwrap();
        let top = s.points.iter().max_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
        assert!((top.0 - 521_300_000.0).abs() < 2_500.0, "peak at {}", top.0);
        let floor = crate::dsp::noise_floor(&s.points.iter().map(|p| p.1).collect::<Vec<_>>());
        let strong = s.points.iter().filter(|p| p.1 > floor + 20.0).count();
        assert!(strong < 40, "spikes leaked into the sweep: {strong} strong points");
    }

    #[test]
    fn sweep_clips_both_edges_even_for_a_partial_hop() {
        let start = 515_000_000;
        for width in [25_000, 780_000, 780_001, 10_000_000, 15_000_000] {
            let stop = start + width;
            let mut radio = Fake { center: 0, tone_hz: 515_010_000.0, dc: false };
            let trace = run(&mut radio, start, stop, 2048, 1).unwrap();
            let first = trace.points.first().unwrap().0;
            let last = trace.points.last().unwrap().0;
            assert!((0.0..2_400.0).contains(&(first - f64::from(start))));
            assert!((0.0..2_400.0).contains(&(f64::from(stop) - last)));
            assert!(trace.points.windows(2).all(|pair| pair[0].0 < pair[1].0));
        }
    }

    struct Fake {
        center: u32,
        tone_hz: f64,
        dc: bool,
    }
    impl IqSource for Fake {
        fn tune(&mut self, hz: u32) -> Result<(), String> {
            self.center = hz;
            Ok(())
        }
        fn read(&mut self, buf: &mut [u8]) -> Result<usize, String> {
            let off = self.tone_hz - f64::from(self.center);
            let mut tones = vec![(off, 0.5)];
            if self.dc {
                tones.push((0.0, 0.3));
            }
            let raw = dsp::synth(2_400_000, &tones, buf.len() / 2, 0.01); // synth drops out-of-band tones
            buf.copy_from_slice(&raw);
            Ok(buf.len())
        }
        fn sample_rate(&self) -> u32 {
            2_400_000
        }
    }
}
