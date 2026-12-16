//! Thin wrappers over rubato's asynchronous sinc resampler. Everything is built up front so that `feed` and the
//! realtime callers allocate nothing.

use audioadapter_buffers::direct::InterleavedSlice;
use rubato::{
    calculate_cutoff, Async, FixedAsync, Resampler, SincInterpolationParameters, SincInterpolationType,
    WindowFunction,
};

/// An async sinc resampler. 64 taps with linear interpolation between 256 oversampled filters is the "fast"
/// preset from rubato's own examples: for ratios within a fraction of a percent of 1 (our drift correction) the
/// error is far below anything audible, and it costs a few MFLOPs per lane.
pub(crate) fn new_async(ratio: f64, max_relative: f64, chunk: usize, channels: usize, fixed: FixedAsync) -> Option<Async<f32>> {
    let window = WindowFunction::Blackman2;
    let sinc_len = 64;
    let params = SincInterpolationParameters {
        sinc_len,
        f_cutoff: calculate_cutoff(sinc_len, window),
        oversampling_factor: 256,
        interpolation: SincInterpolationType::Linear,
        window,
    };
    // Refused only for a zero rate, chunk or channel count.
    Async::<f32>::new_sinc(ratio, max_relative, &params, chunk, channels, fixed).ok()
}

/// Fixed-size input chunks in, a varying number of output frames out; the ratio never changes. Used to bring a
/// device's rate to 48 kHz on the way in, and 48 kHz to a device's rate on the way out. Input of any length is
/// accepted: it is staged until a whole chunk is there.
/// A format no resampler can be built for (a zero rate) yields nothing: silent, not at the wrong pitch.
pub(crate) struct FixedIn {
    rs: Option<Async<f32>>,
    channels: usize,
    chunk: usize,
    stage: Vec<f32>,
    filled: usize,
    out: Vec<f32>,
    out_frames_max: usize,
}

impl FixedIn {
    pub fn new(in_rate: u32, out_rate: u32, channels: usize, chunk: usize) -> Self {
        let rs = new_async(f64::from(out_rate) / f64::from(in_rate), 1.0, chunk, channels, FixedAsync::Input);
        let out_frames_max = rs.as_ref().map_or(0, Resampler::output_frames_max);
        Self { rs, channels, chunk, stage: vec![0.0; chunk * channels], filled: 0, out: vec![0.0; out_frames_max * channels], out_frames_max }
    }

    /// Output frames per call, at most.
    pub fn out_frames_max(&self) -> usize {
        self.out_frames_max
    }

    /// Take interleaved `data` (a whole number of frames); call `emit` with each interleaved block produced.
    pub fn feed(&mut self, mut data: &[f32], mut emit: impl FnMut(&[f32])) {
        let ch = self.channels;
        let full = self.chunk * ch;
        while !data.is_empty() {
            let take = (full - self.filled).min(data.len());
            self.stage[self.filled..self.filled + take].copy_from_slice(&data[..take]);
            self.filled += take;
            data = &data[take..];
            if self.filled < full {
                break;
            }
            self.filled = 0;
            let input = InterleavedSlice::new(&self.stage[..], ch, self.chunk);
            let output = InterleavedSlice::new_mut(&mut self.out[..], ch, self.out_frames_max);
            let produced = match (self.rs.as_mut(), input, output) {
                (Some(rs), Ok(input), Ok(mut output)) => rs.process_into_buffer(&input, &mut output, None).map_or(0, |(_, n)| n),
                _ => 0,
            };
            if produced > 0 {
                emit(&self.out[..produced * ch]);
            }
        }
    }
}

/// Resample a whole mono clip. Not for the realtime thread: it allocates.
pub(crate) fn resample_offline(x: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to || x.is_empty() {
        return x.to_vec();
    }
    let Some(mut rs) = new_async(f64::from(to) / f64::from(from), 1.0, 1024, 1, FixedAsync::Input) else {
        return Vec::new();
    };
    let need = rs.process_all_needed_output_len(x.len());
    let mut out = vec![0.0f32; need];
    let input = InterleavedSlice::new(x, 1, x.len());
    let output = InterleavedSlice::new_mut(&mut out[..], 1, need);
    let written = match (input, output) {
        (Ok(input), Ok(mut output)) => rs.process_all_into_buffer(&input, &mut output, x.len(), None).map_or(0, |(_, n)| n),
        _ => 0,
    };
    out.truncate(written.min(need));
    out
}
