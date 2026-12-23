//! Getting H.264 pictures out of what the other protocols carry: Annex B, RTP (RFC 6184) and MPEG-TS. Every byte here came off the
//! network, so reads are checked and every buffer is bounded by [`MAX_PICTURE`].

use bytes::Bytes;
use h264_reader::nal::sps::SeqParameterSet;
use h264_reader::nal::{Nal, RefNal};

use crate::feed::{Init, MAX_PICTURE};
use crate::mp4;

/// The NAL units between Annex B start codes.
pub fn annexb(data: &[u8]) -> Vec<&[u8]> {
    let mut marks = Vec::new();
    let mut i = 0usize;
    while let Some(window) = data.get(i..i.saturating_add(3)) {
        if window == [0, 0, 1] {
            marks.push(i);
            i += 3;
        } else {
            i += 1;
        }
    }
    marks
        .iter()
        .enumerate()
        .filter_map(|(n, &at)| {
            let end = marks.get(n + 1).copied().unwrap_or(data.len());
            let mut unit = data.get(at + 3..end)?;
            // The zero of a four-byte start code, and trailing padding.
            while let [rest @ .., 0] = unit {
                unit = rest;
            }
            (!unit.is_empty()).then_some(unit)
        })
        .collect()
}

/// The `avcC` record for one SPS and one PPS.
fn avcc(sps: &[u8], pps: &[u8]) -> Option<Vec<u8>> {
    let head = sps.get(1..4)?;
    let mut out = vec![1];
    out.extend_from_slice(head);
    out.extend_from_slice(&[0xff, 0xe1]);
    out.extend_from_slice(&u16::try_from(sps.len()).ok()?.to_be_bytes());
    out.extend_from_slice(sps);
    out.push(1);
    out.extend_from_slice(&u16::try_from(pps.len()).ok()?.to_be_bytes());
    out.extend_from_slice(pps);
    Some(out)
}

/// What the browser needs to start, from an `avcC` record: the size comes from its SPS.
pub fn init(record: &[u8]) -> Option<Init> {
    let len = usize::from(u16::from_be_bytes([*record.get(6)?, *record.get(7)?]));
    let sps = record.get(8..8usize.checked_add(len)?)?;
    let codec = format!("avc1.{:02x}{:02x}{:02x}", sps.get(1)?, sps.get(2)?, sps.get(3)?);
    let parsed = SeqParameterSet::from_bits(RefNal::new(sps, &[], true).rbsp_bits()).ok()?;
    let (width, height) = parsed.pixel_dimensions().ok()?;
    let segment = mp4::init_segment(u16::try_from(width).ok()?, u16::try_from(height).ok()?, record);
    Some(Init { codec, width, height, segment: segment.into() })
}

/// One picture ready to be sent: `data` is AVCC.
pub struct Unit {
    /// Set when the camera's parameters are new, before the picture that needs them.
    pub init: Option<Init>,
    pub keyframe: bool,
    pub data: Vec<u8>,
}

/// Collects the parameter sets and turns each access unit's NAL units into what goes in the MP4.
#[derive(Default)]
pub struct Assembler {
    sps: Vec<u8>,
    pps: Vec<u8>,
    changed: bool,
}

impl Assembler {
    pub fn unit<'a>(&mut self, nals: impl IntoIterator<Item = &'a [u8]>) -> Unit {
        let (mut data, mut keyframe) = (Vec::new(), false);
        for nal in nals {
            let Some(&head) = nal.first() else { continue };
            match head & 0x1f {
                7 => self.changed |= keep(&mut self.sps, nal),
                8 => self.changed |= keep(&mut self.pps, nal),
                9 => {}
                kind => {
                    keyframe |= kind == 5;
                    if data.len().saturating_add(nal.len()) <= MAX_PICTURE {
                        data.extend_from_slice(&u32::try_from(nal.len()).unwrap_or(0).to_be_bytes());
                        data.extend_from_slice(nal);
                    }
                }
            }
        }
        let mut new = None;
        if self.changed && !self.sps.is_empty() && !self.pps.is_empty() {
            new = avcc(&self.sps, &self.pps).and_then(|r| init(&r));
            self.changed = false;
        }
        Unit { init: new, keyframe, data }
    }
}

fn keep(slot: &mut Vec<u8>, nal: &[u8]) -> bool {
    if slot == nal || nal.len() > 1024 {
        return false;
    }
    nal.clone_into(slot);
    true
}

/// One finished access unit: its 90 kHz time and its NAL units in Annex B.
pub type Access = (i64, Bytes);

const START: [u8; 4] = [0, 0, 0, 1];

/// H.264 out of RTP packets.
#[derive(Default)]
pub struct Rtp {
    nals: Vec<u8>,
    fragment: Vec<u8>,
    sequence: Option<u16>,
    broken: bool,
    time: Option<(u32, i64)>,
}

/// The parts of an RTP packet: payload type, marker, sequence, timestamp, payload.
pub fn rtp_packet(packet: &[u8]) -> Option<(u8, bool, u16, u32, &[u8])> {
    let first = *packet.first()?;
    if first >> 6 != 2 {
        return None;
    }
    let second = *packet.get(1)?;
    let sequence = u16::from_be_bytes([*packet.get(2)?, *packet.get(3)?]);
    let time = u32::from_be_bytes(packet.get(4..8)?.try_into().ok()?);
    let mut at = 12 + 4 * usize::from(first & 0x0f);
    if first & 0x10 != 0 {
        let words = u16::from_be_bytes([*packet.get(at + 2)?, *packet.get(at + 3)?]);
        at = at.checked_add(4 + 4 * usize::from(words))?;
    }
    let pad = if first & 0x20 != 0 { usize::from(*packet.last()?) } else { 0 };
    let payload = packet.get(at..packet.len().checked_sub(pad)?)?;
    Some((second & 0x7f, second & 0x80 != 0, sequence, time, payload))
}

impl Rtp {
    fn nal(&mut self, nal: &[u8]) {
        if self.nals.len().saturating_add(nal.len()) > MAX_PICTURE {
            self.broken = true;
            return;
        }
        self.nals.extend_from_slice(&START);
        self.nals.extend_from_slice(nal);
    }

    fn finish(&mut self) -> Option<Access> {
        let nals = std::mem::take(&mut self.nals);
        let broken = std::mem::take(&mut self.broken);
        let time = self.time?.1;
        (!broken && !nals.is_empty()).then(|| (time, nals.into()))
    }

    /// Take one packet; a picture comes out when its last packet (or the next picture's first) arrives.
    pub fn push(&mut self, marker: bool, sequence: u16, time: u32, payload: &[u8]) -> Vec<Access> {
        let mut out = Vec::new();
        let lost = self.sequence.is_some_and(|s| s.wrapping_add(1) != sequence);
        self.sequence = Some(sequence);
        match self.time {
            Some((old, at)) if old != time => {
                out.extend(self.finish());
                self.time = Some((time, at.wrapping_add(i64::from(time.wrapping_sub(old).cast_signed()))));
            }
            None => self.time = Some((time, i64::from(time))),
            Some(_) => {}
        }
        if lost {
            self.broken = true;
            self.fragment.clear();
        }
        let Some(&head) = payload.first() else { return out };
        match head & 0x1f {
            1..=23 => self.nal(payload),
            24 => {
                let mut rest = payload.get(1..).unwrap_or_default();
                while let [a, b, tail @ ..] = rest {
                    let len = usize::from(u16::from_be_bytes([*a, *b]));
                    let Some(nal) = tail.get(..len) else { break };
                    self.nal(nal);
                    rest = tail.get(len..).unwrap_or_default();
                }
            }
            28 => {
                if let Some(&fu) = payload.get(1) {
                    if fu & 0x80 != 0 {
                        self.fragment.clear();
                        self.fragment.push((head & 0xe0) | (fu & 0x1f));
                    }
                    if !self.fragment.is_empty() && self.fragment.len().saturating_add(payload.len()) <= MAX_PICTURE {
                        self.fragment.extend_from_slice(payload.get(2..).unwrap_or_default());
                        if fu & 0x40 != 0 {
                            let whole = std::mem::take(&mut self.fragment);
                            self.nal(&whole);
                        }
                    }
                }
            }
            _ => {}
        }
        if marker {
            out.extend(self.finish());
        }
        out
    }
}

/// H.264 out of an MPEG transport stream (SRT, and TS sent over UDP or RTP).
#[derive(Default)]
pub struct Ts {
    pmt: Option<u16>,
    video: Option<u16>,
    other: bool,
    pes: Vec<u8>,
}

/// Stream types of video that is not H.264: MPEG-1, MPEG-2, MPEG-4 Part 2, JPEG 2000, H.265, H.266, AVS and VC-1.
const OTHER_VIDEO: [u8; 9] = [0x01, 0x02, 0x10, 0x21, 0x24, 0x33, 0x42, 0xd2, 0xea];

fn pes_access(pes: &[u8]) -> Option<Access> {
    if pes.get(..3)? != [0, 0, 1] {
        return None;
    }
    let flags = *pes.get(7)?;
    let start = 9 + usize::from(*pes.get(8)?);
    let time = if flags & 0x80 != 0 {
        let p = pes.get(9..14)?;
        let [a, b, c, d, e] = [p.first()?, p.get(1)?, p.get(2)?, p.get(3)?, p.get(4)?].map(|x| i64::from(*x));
        ((a >> 1) & 7) << 30 | b << 22 | (c >> 1) << 15 | d << 7 | e >> 1
    } else {
        0
    };
    Some((time, Bytes::copy_from_slice(pes.get(start..)?)))
}

/// The section of a PAT or PMT packet, without its CRC.
fn section(payload: &[u8]) -> Option<&[u8]> {
    let start = 1 + usize::from(*payload.first()?);
    let section = payload.get(start..)?;
    let len = usize::from(u16::from_be_bytes([section.get(1)? & 0x0f, *section.get(2)?]));
    section.get(..(3 + len).checked_sub(4)?)
}

fn pid(high: u8, low: u8) -> u16 {
    u16::from_be_bytes([high & 0x1f, low])
}

impl Ts {
    /// The program map names video, and none of it is H.264.
    pub fn other_video(&self) -> bool {
        self.other && self.video.is_none()
    }

    pub fn push(&mut self, data: &[u8]) -> Vec<Access> {
        let mut out = Vec::new();
        for packet in data.as_chunks::<188>().0 {
            let [0x47, b1, b2, b3, ..] = *packet else { continue };
            let start = b1 & 0x40 != 0;
            let at = match (b3 >> 4) & 3 {
                1 => 4,
                3 => 5 + usize::from(packet.get(4).copied().unwrap_or(0)),
                _ => continue,
            };
            let Some(payload) = packet.get(at..) else { continue };
            let id = pid(b1, b2);
            if id == 0 && start {
                let entries = section(payload).and_then(|s| s.get(8..)).unwrap_or_default();
                self.pmt = entries.as_chunks::<4>().0.iter().find_map(|&[a, b, c, d]| (a != 0 || b != 0).then(|| pid(c, d)));
            } else if Some(id) == self.pmt && start {
                let Some(s) = section(payload) else { continue };
                let skip = s.get(10..12).map_or(0, |l| usize::from(u16::from_be_bytes([l.first().copied().unwrap_or(0) & 0x0f, l.get(1).copied().unwrap_or(0)])));
                let mut rest = s.get(12 + skip..).unwrap_or_default();
                while let [kind, a, b, c, d, tail @ ..] = rest {
                    if *kind == 0x1b {
                        self.video = Some(pid(*a, *b));
                        break;
                    }
                    self.other |= OTHER_VIDEO.contains(kind);
                    rest = tail.get(usize::from(u16::from_be_bytes([c & 0x0f, *d]))..).unwrap_or_default();
                }
            } else if Some(id) == self.video {
                if start {
                    out.extend(pes_access(&std::mem::take(&mut self.pes)));
                } else if self.pes.is_empty() {
                    continue;
                }
                if self.pes.len().saturating_add(payload.len()) <= MAX_PICTURE {
                    self.pes.extend_from_slice(payload);
                }
            }
        }
        out
    }
}
