//! Audio bytes of any length and content through the voice front end (#96): no panic, and a print is only ever finite and DIM long.
#![no_main]
use libfuzzer_sys::fuzz_target;
use relay_module_talkback::voice;

fuzz_target!(|data: &[u8]| {
    let pcm: Vec<i16> = data.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
    let floats = voice::from_pcm16(&pcm);
    let (frames, n) = voice::features(&floats);
    assert_eq!(frames.len() % 80, 0);
    assert!(n == 0 || frames.iter().all(|x| x.is_finite()));
    let rate = 1 + u32::from(data.first().copied().unwrap_or(0)) * 400;
    let _ = voice::resample(&floats, rate, voice::RATE);
    let vec: Vec<f32> = data.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
    if let Some(u) = voice::unit(vec.clone()) {
        assert_eq!(u.len(), voice::DIM);
        assert!(u.iter().all(|x| x.is_finite()));
        let c = voice::cosine(&u, &u);
        assert!(c.is_finite());
    }
    let _ = voice::best(&vec, [("A", vec.as_slice())], &[]);
});
