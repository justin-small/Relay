//! Any bytes in the roster and print files (#96): the roster opens, stays within its bounds and saves again.
#![no_main]
use libfuzzer_sys::fuzz_target;
use relay_module_talkback::roster::{Roster, MAX_PEOPLE};

fuzz_target!(|data: &[u8]| {
    let dir = std::env::temp_dir().join(format!("relay-fuzz-roster-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let half = data.len() / 2;
    let _ = std::fs::write(dir.join("roster.json"), &data[..half]);
    let _ = std::fs::write(dir.join("prints.json"), &data[half..]);
    let mut roster = Roster::open(&dir);
    assert!(roster.people().len() <= MAX_PEOPLE);
    for (_, v) in roster.voices() {
        assert_eq!(v.len(), relay_module_talkback::voice::DIM);
    }
    let _ = roster.save();
    let _ = std::fs::remove_dir_all(&dir);
});
