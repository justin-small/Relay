//! Telling voices apart on this machine (#96): the features a speaker model reads, the model, and the comparing of what it says.
//!
//! No audio and no cloud service is used. A model file the operator installs (3D-Speaker CAM++, English, 16 kHz, 29 MB, Apache-2.0; `docs/modules.md`
//! "Talkback voices") is run by `tract`, a Rust ONNX runtime, on the server's own CPU: about 25 ms for four seconds of speech on one core.
//!
//! What leaves this file is a **voice print**: 512 numbers that describe a voice well enough to tell it from another and not well enough to rebuild the voice.
//! It is still biometric data, so [`crate::roster`] stores one only for a person the operator named.

use std::path::Path;

use tract_onnx::prelude::*;

/// The rate the model reads.
pub const RATE: u32 = 16_000;
/// The rate the server's lane tap gives (`relay_core::caps::AUDIO_RATE`).
pub const TAP_RATE: u32 = 24_000;
/// The length of a voice print.
pub const DIM: usize = 512;
/// Mel bands of the features the model was trained on.
const BANDS: usize = 80;
const FRAME: usize = 400;
const SHIFT: usize = 160;
const FFT: usize = 512;
/// The least speech that gives a print worth comparing, in seconds. A shorter span says too little of the voice.
pub const MIN_SECONDS: f64 = 2.0;
/// The most speech kept per speaker to make a print from, in seconds.
pub const MAX_SECONDS: f64 = 12.0;
/// How alike two prints must be (cosine, -1 to 1) for one to be suggested as the other. Measured on 26 real speakers, 4 s clips: no two different people
/// reached 0.6 (0 false matches in 6,450 comparisons) and 2.7% of the same person fell under it (`docs/modules.md`).
pub const THRESHOLD: f32 = 0.6;
/// How far the best match must lead the next person's, so two similar voices in the roster are not told apart by a hair.
pub const MARGIN: f32 = 0.05;
/// Each confirmed match moves a print by this share of the new sample at most; older samples fade as the count grows ([`Print::blend`]).
pub const MAX_WEIGHT: u32 = 8;

// ------------------------------------------------------------------------------------------------------------------------------ resampling
/// `x` at rate `from` as rate `to`, by windowed-sinc interpolation (a low-pass at the lower Nyquist, so nothing folds over).
pub fn resample(x: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to || x.is_empty() || from == 0 || to == 0 {
        return x.to_vec();
    }
    const TAPS: i64 = 16;
    let ratio = f64::from(from) / f64::from(to);
    let cut = (1.0 / ratio).min(1.0) * 0.97;
    let n_out = (x.len() as f64 / ratio).floor() as usize;
    let mut out = Vec::with_capacity(n_out);
    for i in 0..n_out {
        let centre = i as f64 * ratio;
        let base = centre.floor() as i64;
        let mut acc = 0.0_f64;
        for k in (base - TAPS + 1)..=(base + TAPS) {
            let Some(&s) = usize::try_from(k).ok().and_then(|k| x.get(k)) else { continue };
            let d = centre - k as f64;
            let sinc = if d.abs() < 1e-9 { 1.0 } else { (std::f64::consts::PI * d * cut).sin() / (std::f64::consts::PI * d * cut) };
            let w = 0.5 + 0.5 * (std::f64::consts::PI * d / TAPS as f64).cos();
            acc += f64::from(s) * sinc * w * cut;
        }
        out.push(acc as f32);
    }
    out
}

/// PCM16 as floats in -1..1.
pub fn from_pcm16(pcm: &[i16]) -> Vec<f32> {
    pcm.iter().map(|&s| f32::from(s) / 32768.0).collect()
}

// ------------------------------------------------------------------------------------------------------------------------------ features
fn fft(re: &mut [f32; FFT], im: &mut [f32; FFT]) {
    let n = FFT;
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let ang = -2.0 * std::f64::consts::PI / len as f64;
        for start in (0..n).step_by(len) {
            for k in 0..len / 2 {
                let (s, c) = (ang * k as f64).sin_cos();
                let (c, s) = (c as f32, s as f32);
                let (a, b) = (start + k, start + k + len / 2);
                let (tr, ti) = (re[b] * c - im[b] * s, re[b] * s + im[b] * c);
                re[b] = re[a] - tr;
                im[b] = im[a] - ti;
                re[a] += tr;
                im[a] += ti;
            }
        }
        len <<= 1;
    }
}

fn mel(f: f64) -> f64 {
    1127.0 * (1.0 + f / 700.0).ln()
}

/// The triangular mel filters (80 of them over 20 Hz to 7.6 kHz, as sherpa-onnx extracts them for this model), each as `(first bin, weights)`.
fn filters() -> Vec<(usize, Vec<f32>)> {
    let (lo, hi) = (mel(20.0), mel(f64::from(RATE) / 2.0 - 400.0));
    let step = (hi - lo) / (BANDS as f64 + 1.0);
    let bin_hz = f64::from(RATE) / FFT as f64;
    (0..BANDS)
        .map(|b| {
            let (left, centre, right) = (lo + step * b as f64, lo + step * (b as f64 + 1.0), lo + step * (b as f64 + 2.0));
            let mut first = None;
            let mut w = Vec::new();
            for i in 0..FFT / 2 {
                let m = mel(bin_hz * i as f64);
                let v = if m > left && m < right { if m <= centre { (m - left) / (centre - left) } else { (right - m) / (right - centre) } } else { 0.0 };
                if v > 0.0 {
                    first.get_or_insert(i);
                    w.push(v as f32);
                } else if first.is_some() {
                    break;
                }
            }
            (first.unwrap_or(0), w)
        })
        .collect()
}

/// The log-mel features of 16 kHz speech in -1..1 (`frames x 80`, row by row), with the mean of each band taken off: the way the model was trained
/// (25 ms frames every 10 ms, pre-emphasis 0.97, a Povey window, 20 Hz to 7.6 kHz).
pub fn features(samples: &[f32]) -> (Vec<f32>, usize) {
    if samples.len() < FRAME {
        return (Vec::new(), 0);
    }
    let frames = 1 + (samples.len() - FRAME) / SHIFT;
    let window: Vec<f32> = (0..FRAME).map(|i| (0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / (FRAME as f64 - 1.0)).cos()).powf(0.85) as f32).collect();
    let bank = filters();
    let mut out = vec![0.0_f32; frames * BANDS];
    let (mut re, mut im) = ([0.0_f32; FFT], [0.0_f32; FFT]);
    for f in 0..frames {
        let raw = &samples[f * SHIFT..f * SHIFT + FRAME];
        let mean = raw.iter().sum::<f32>() / FRAME as f32;
        let mut x: Vec<f32> = raw.iter().map(|s| s - mean).collect();
        for i in (1..FRAME).rev() {
            x[i] -= 0.97 * x[i - 1];
        }
        x[0] -= 0.97 * x[0];
        re.fill(0.0);
        im.fill(0.0);
        for i in 0..FRAME {
            re[i] = x[i] * window[i];
        }
        fft(&mut re, &mut im);
        for (b, (first, w)) in bank.iter().enumerate() {
            let e: f32 = w.iter().enumerate().map(|(k, w)| w * (re[first + k] * re[first + k] + im[first + k] * im[first + k])).sum();
            out[f * BANDS + b] = e.max(f32::EPSILON).ln();
        }
    }
    for b in 0..BANDS {
        let mean = (0..frames).map(|f| out[f * BANDS + b]).sum::<f32>() / frames as f32;
        for f in 0..frames {
            out[f * BANDS + b] -= mean;
        }
    }
    (out, frames)
}

// ------------------------------------------------------------------------------------------------------------------------------ the model
type Plan = std::sync::Arc<TypedRunnableModel>;

/// A speaker model, loaded.
pub struct Model {
    plan: Plan,
}

impl std::fmt::Debug for Model {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Model")
    }
}

impl Model {
    /// Read the ONNX file at `path`. The error is a sentence for the panel.
    pub fn load(path: &Path) -> Result<Self, String> {
        let bad = |e: TractError| {
            tracing::warn!("talkback: the voice model could not be read: {e}");
            "The voice model could not be read. Download it again.".to_owned()
        };
        let mut model = tract_onnx::onnx().model_for_path(path).map_err(bad)?;
        let t = model.symbols.sym("T");
        model.set_input_fact(0, f32::fact([1.to_dim(), t.to_dim(), BANDS.to_dim()]).into()).map_err(bad)?;
        let plan = model.into_optimized().map_err(bad)?.into_runnable().map_err(bad)?;
        Ok(Self { plan })
    }

    /// The voice print of 16 kHz speech (-1..1), length 1: or `None` when the speech is too short or the model fails.
    pub fn embed(&self, speech: &[f32]) -> Option<Vec<f32>> {
        if (speech.len() as f64) < MIN_SECONDS * f64::from(RATE) {
            return None;
        }
        let (feat, frames) = features(speech);
        let input = tract_ndarray::Array3::from_shape_vec((1, frames, BANDS), feat).ok()?;
        let out = self.plan.run(tvec!(Tensor::from(input).into())).ok()?;
        let v: Vec<f32> = out[0].to_plain_array_view::<f32>().ok()?.iter().copied().collect();
        unit(v)
    }
}

/// `v` scaled to length 1, or `None` for a vector that is not DIM finite numbers with some size.
pub fn unit(mut v: Vec<f32>) -> Option<Vec<f32>> {
    if v.len() != DIM || !v.iter().all(|x| x.is_finite()) {
        return None;
    }
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    // Huge finite numbers square to infinity, which would scale the print to all zeros.
    if !norm.is_finite() || norm < 1e-6 {
        return None;
    }
    for x in &mut v {
        *x /= norm;
    }
    Some(v)
}

/// How alike two unit prints are, -1 to 1 (0 for prints of different lengths).
pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() {
        return 0.0;
    }
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

// ------------------------------------------------------------------------------------------------------------------------------ comparing
/// What is kept of one named person's voice: the print and how many samples it holds (up to [`MAX_WEIGHT`], so old samples age out).
#[derive(Clone, Debug, PartialEq)]
pub struct Print {
    pub vec: Vec<f32>,
    pub n: u32,
}

impl Print {
    pub fn new(vec: Vec<f32>) -> Self {
        Self { vec, n: 1 }
    }

    /// Fold one more sample (a unit print) in: the new one counts for `1 / (n + 1)`, never less than `1 / (MAX_WEIGHT + 1)`, so the print follows a voice that
    /// changes and no one sample can take it over.
    pub fn blend(&mut self, new: &[f32]) {
        if new.len() != self.vec.len() {
            return;
        }
        let w = self.n.min(MAX_WEIGHT) as f32;
        let mixed: Vec<f32> = self.vec.iter().zip(new).map(|(a, b)| a * w + b).collect();
        if let Some(u) = unit(mixed) {
            self.vec = u;
            self.n = (self.n + 1).min(MAX_WEIGHT);
        }
    }
}

/// Who `voice` sounds like among `people` (`(name, print)`): the best one at or over [`THRESHOLD`] that leads the next by [`MARGIN`], skipping the names in
/// `rejected`. `None` when nobody is close enough or two are too close to choose; the operator is only ever *suggested* a name.
pub fn best<'a>(voice: &[f32], people: impl IntoIterator<Item = (&'a str, &'a [f32])>, rejected: &[String]) -> Option<(String, f32)> {
    let mut scored: Vec<(&str, f32)> = people.into_iter().map(|(n, p)| (n, cosine(voice, p))).collect();
    scored.sort_by(|a, b| b.1.total_cmp(&a.1));
    let (name, top) = *scored.first()?;
    let next = scored.get(1).map_or(-1.0, |s| s.1);
    // The margin is held against the runner-up whether or not the runner-up was rejected: a voice two people share is nobody's to suggest.
    (top >= THRESHOLD && top - next >= MARGIN && !rejected.iter().any(|r| relay_core::text::same_name(r, name))).then(|| (name.to_owned(), top))
}
