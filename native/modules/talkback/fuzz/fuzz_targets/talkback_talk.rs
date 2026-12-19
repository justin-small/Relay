//! A panel's talk request (#827), headers and audio length of any content: no panic, and a press never has more than
//! its thirty seconds left, however the chunks are numbered.
#![no_main]
use libfuzzer_sys::fuzz_target;
use relay_module_talkback::talk::{self, Presses, CHUNK_MAX, TALK_MAX_S};

const NAMES: [&str; 6] = ["x-panel", "x-talk-key", "x-talk-id", "x-talk-seq", "x-talk-lane", "x-talk-end"];

fuzz_target!(|data: &[u8]| {
    let mut presses = Presses::default();
    let now = std::time::Instant::now();
    // Requests are split at NUL: the header values, one a line, then two bytes of body length.
    for raw in data.split(|b| *b == 0).take(2000) {
        let Some((head, len)) = raw.split_last_chunk::<2>() else { continue };
        let len = usize::from(u16::from_le_bytes(*len));
        let mut lines = head.split(|b| *b == b'\n').map(|l| std::str::from_utf8(l).unwrap_or(""));
        let values: [&str; 6] = std::array::from_fn(|_| lines.next().unwrap_or(""));
        let header = |n: &str| NAMES.iter().position(|x| *x == n).and_then(|i| values.get(i).copied()).unwrap_or("");
        let Some(r) = talk::request(header, len) else { continue };
        assert!(r.panel.len() == 32 && r.id.len() == 32 && len <= CHUNK_MAX);
        let Some(seq) = r.seq else { continue };
        let _ = presses.chunk(r.panel, r.id, seq, len, 4, now);
        assert!(presses.left_s(r.panel) <= TALK_MAX_S);
        if r.end {
            presses.end(r.panel, r.id);
        }
    }
});
