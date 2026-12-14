//! Where one spoken line ends. The offline models read whole clips, so the room's audio is cut into phrases at its pauses, with the
//! phrase so far read again now and then for the open line.

/// What the models are fed.
pub const RATE: usize = 16_000;
const FRAME: usize = RATE / 50;
/// Root-mean-square above this (about -42 dBFS) is speech.
const SPEECH_RMS: f64 = 260.0;
/// A pause this long ends a line.
const PAUSE: usize = RATE * 6 / 10;
/// Kept from before the first speech, so its opening sound is not cut off.
const LEAD: usize = RATE * 3 / 10;
/// A line is never longer than this; it is cut at its quietest point near the end.
const LONGEST: usize = RATE * 12;
const CUT_WINDOW: usize = RATE * 3;
/// How much new audio before the open line is read again.
const PARTIAL_EVERY: usize = RATE * 3 / 2;

#[derive(Debug, PartialEq, Eq)]
pub enum Cut {
    /// Read this for the open line.
    Partial(Vec<i16>),
    /// Read this and commit it.
    Final(Vec<i16>),
}

#[derive(Default)]
pub struct Segmenter {
    buffer: Vec<i16>,
    rest: Vec<i16>,
    speaking: bool,
    quiet: usize,
    unread: usize,
}

fn rms(frame: &[i16]) -> f64 {
    if frame.is_empty() {
        return 0.0;
    }
    (frame.iter().map(|&s| f64::from(s) * f64::from(s)).sum::<f64>() / frame.len() as f64).sqrt()
}

impl Segmenter {
    /// Add audio; returns what is ready to be read.
    pub fn push(&mut self, pcm: &[i16]) -> Vec<Cut> {
        let mut out = Vec::new();
        self.rest.extend_from_slice(pcm);
        let whole = self.rest.len() / FRAME * FRAME;
        let audio: Vec<i16> = self.rest.drain(..whole).collect();
        for frame in audio.as_chunks::<FRAME>().0 {
            let loud = rms(frame) >= SPEECH_RMS;
            self.buffer.extend_from_slice(frame);
            if !self.speaking {
                if loud {
                    self.speaking = true;
                } else {
                    let extra = self.buffer.len().saturating_sub(LEAD);
                    self.buffer.drain(..extra);
                    continue;
                }
            }
            self.quiet = if loud { 0 } else { self.quiet + frame.len() };
            self.unread += frame.len();
            if self.quiet >= PAUSE {
                out.extend(self.finish());
            } else if self.buffer.len() >= LONGEST {
                out.push(self.split());
            } else if self.unread >= PARTIAL_EVERY {
                self.unread = 0;
                out.push(Cut::Partial(self.buffer.clone()));
            }
        }
        out
    }

    /// The audio stopped: commit what was said.
    pub fn finish(&mut self) -> Option<Cut> {
        let said = std::mem::take(&mut self.speaking);
        let buffer = std::mem::take(&mut self.buffer);
        (self.quiet, self.unread) = (0, 0);
        self.rest.clear();
        said.then_some(Cut::Final(buffer))
    }

    pub fn pending(&self) -> bool {
        self.speaking
    }

    fn split(&mut self) -> Cut {
        let from = self.buffer.len().saturating_sub(CUT_WINDOW);
        let quietest = self
            .buffer
            .get(from..)
            .unwrap_or_default()
            .as_chunks::<FRAME>()
            .0
            .iter()
            .map(|frame| rms(frame))
            .enumerate()
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map_or(self.buffer.len(), |(i, _)| from + (i + 1) * FRAME);
        let tail = self.buffer.split_off(quietest.min(self.buffer.len()));
        let head = std::mem::replace(&mut self.buffer, tail);
        self.unread = self.buffer.len();
        Cut::Final(head)
    }
}

/// 24 kHz little-endian PCM (what every session is fed) to 16 kHz samples: two out for every three in. `carry` holds the bytes
/// that did not make a group of three.
pub fn to_16k(carry: &mut Vec<u8>, pcm: &[u8]) -> Vec<i16> {
    carry.extend_from_slice(pcm);
    let whole = carry.len() / 6 * 6;
    let mut out = Vec::with_capacity(whole / 3);
    for [a, b, c, d, e, f] in carry.drain(..whole).collect::<Vec<_>>().as_chunks::<6>().0 {
        let (s0, s1, s2) = (i16::from_le_bytes([*a, *b]), i16::from_le_bytes([*c, *d]), i16::from_le_bytes([*e, *f]));
        out.push(s0);
        out.push(i16::midpoint(s1, s2));
    }
    out
}

/// A mono 16-bit WAV file of `samples` at [`RATE`].
pub fn wav(samples: &[i16]) -> Vec<u8> {
    let data = u32::try_from(samples.len() * 2).unwrap_or(u32::MAX);
    let rate = RATE as u32;
    let mut out = Vec::with_capacity(44 + samples.len() * 2);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&data.saturating_add(36).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    for part in [&16_u32.to_le_bytes()[..], &1_u16.to_le_bytes(), &1_u16.to_le_bytes(), &rate.to_le_bytes(), &(rate * 2).to_le_bytes(), &2_u16.to_le_bytes(), &16_u16.to_le_bytes()] {
        out.extend_from_slice(part);
    }
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data.to_le_bytes());
    for s in samples {
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}
