//! The smallest fragmented MP4 a browser's Media Source plays: an init segment for one H.264 track, then one `moof`+`mdat` per picture, so a
//! picture is on screen as soon as it arrives. The camera's own bytes are copied, never re-encoded.

/// The track's clock: RTP's for video.
pub const TIMESCALE: u32 = 90_000;

fn bx(kind: [u8; 4], body: &[u8]) -> Vec<u8> {
    let len = u32::try_from(body.len().saturating_add(8)).unwrap_or(u32::MAX);
    let mut out = Vec::with_capacity(body.len().saturating_add(8));
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(&kind);
    out.extend_from_slice(body);
    out
}

/// A "full box": a version byte and three flag bytes before the body.
fn full(kind: [u8; 4], version: u8, flags: u32, body: &[u8]) -> Vec<u8> {
    let mut b = ((u32::from(version) << 24) | (flags & 0x00ff_ffff)).to_be_bytes().to_vec();
    b.extend_from_slice(body);
    bx(kind, &b)
}

fn u32s(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_be_bytes()).collect()
}

const MATRIX: [u32; 9] = [0x0001_0000, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000];

/// `ftyp` + `moov` for a track of `width` x `height` whose `avcC` contents are `avcc`.
pub fn init_segment(width: u16, height: u16, avcc: &[u8]) -> Vec<u8> {
    track(width, height, *b"avc1", *b"avcC", avcc)
}

/// The same for H.265, with the `hvcC` contents. Only browsers that can play H.265 ask to be shown it.
pub fn init_segment_hevc(width: u16, height: u16, hvcc: &[u8]) -> Vec<u8> {
    track(width, height, *b"hvc1", *b"hvcC", hvcc)
}

fn track(width: u16, height: u16, entry: [u8; 4], config_kind: [u8; 4], config: &[u8]) -> Vec<u8> {
    let mut ftyp = b"isom".to_vec();
    ftyp.extend_from_slice(&u32s(&[0x200]));
    ftyp.extend_from_slice(b"isomiso5avc1mp41");

    let mut mvhd = u32s(&[0, 0, 1000, 0, 0x0001_0000]);
    mvhd.extend_from_slice(&[0x01, 0x00, 0, 0]); // volume, reserved
    mvhd.extend_from_slice(&[0; 8]);
    mvhd.extend(u32s(&MATRIX));
    mvhd.extend_from_slice(&[0; 24]);
    mvhd.extend(u32s(&[2])); // next track id

    let mut tkhd = u32s(&[0, 0, 1, 0, 0]);
    tkhd.extend_from_slice(&[0; 16]); // reserved, layer, group, volume
    tkhd.extend(u32s(&MATRIX));
    tkhd.extend(u32s(&[u32::from(width) << 16, u32::from(height) << 16]));

    let mut mdhd = u32s(&[0, 0, TIMESCALE, 0]);
    mdhd.extend_from_slice(&[0x55, 0xc4, 0, 0]); // "und"

    let mut hdlr = vec![0; 4];
    hdlr.extend_from_slice(b"vide");
    hdlr.extend_from_slice(&[0; 12]);
    hdlr.extend_from_slice(b"Relay\0");

    let mut avc1 = vec![0; 6];
    avc1.extend_from_slice(&1u16.to_be_bytes()); // data reference
    avc1.extend_from_slice(&[0; 16]);
    avc1.extend_from_slice(&width.to_be_bytes());
    avc1.extend_from_slice(&height.to_be_bytes());
    avc1.extend(u32s(&[0x0048_0000, 0x0048_0000, 0]));
    avc1.extend_from_slice(&1u16.to_be_bytes()); // frames per sample
    avc1.extend_from_slice(&[0; 32]); // compressor name
    avc1.extend_from_slice(&[0x00, 0x18, 0xff, 0xff]); // depth
    avc1.extend(bx(config_kind, config));

    let mut stsd = u32s(&[1]);
    stsd.extend(bx(entry, &avc1));
    let stbl = [
        full(*b"stsd", 0, 0, &stsd),
        full(*b"stts", 0, 0, &u32s(&[0])),
        full(*b"stsc", 0, 0, &u32s(&[0])),
        full(*b"stsz", 0, 0, &u32s(&[0, 0])),
        full(*b"stco", 0, 0, &u32s(&[0])),
    ]
    .concat();
    let dref = [u32s(&[1]), full(*b"url ", 0, 1, &[])].concat();
    let minf = [full(*b"vmhd", 0, 1, &[0; 8]), bx(*b"dinf", &full(*b"dref", 0, 0, &dref)), bx(*b"stbl", &stbl)].concat();
    let mdia = [full(*b"mdhd", 0, 0, &mdhd), full(*b"hdlr", 0, 0, &hdlr), bx(*b"minf", &minf)].concat();
    let trak = [full(*b"tkhd", 0, 7, &tkhd), bx(*b"mdia", &mdia)].concat();
    let mvex = full(*b"trex", 0, 0, &u32s(&[1, 1, 0, 0, 0]));
    let moov = [full(*b"mvhd", 0, 0, &mvhd), bx(*b"trak", &trak), bx(*b"mvex", &mvex)].concat();
    [bx(*b"ftyp", &ftyp), bx(*b"moov", &moov)].concat()
}

/// One picture: `data` is its NAL units with four-byte lengths (AVCC), `decode_time` and `duration` in [`TIMESCALE`] ticks.
pub fn fragment(sequence: u32, decode_time: u64, duration: u32, keyframe: bool, data: &[u8]) -> Vec<u8> {
    let size = u32::try_from(data.len()).unwrap_or(u32::MAX);
    // sample_depends_on 2 (nothing) for a keyframe, else 1 and "not a sync sample".
    let flags: u32 = if keyframe { 0x0200_0000 } else { 0x0101_0000 };
    let moof = |offset: u32| {
        let tfhd = full(*b"tfhd", 0, 0x02_0000, &u32s(&[1])); // default-base-is-moof
        let tfdt = full(*b"tfdt", 1, 0, &decode_time.to_be_bytes());
        // data offset, sample duration, sample size, sample flags
        let trun = full(*b"trun", 0, 0x0701, &u32s(&[1, offset, duration, size, flags]));
        let traf = [tfhd, tfdt, trun].concat();
        bx(*b"moof", &[full(*b"mfhd", 0, 0, &u32s(&[sequence])), bx(*b"traf", &traf)].concat())
    };
    let offset = u32::try_from(moof(0).len().saturating_add(8)).unwrap_or(u32::MAX);
    let mut out = moof(offset);
    out.extend(bx(*b"mdat", data));
    out
}
