#![no_main]
//! What a spare is sent by the other computer (#1136): any list of files leads only to places inside the folder, and any beat is
//! small once it is cleaned.

use std::path::Path;

use libfuzzer_sys::fuzz_target;
use relay_server::spare::files::{differences, place, Manifest};
use relay_server::spare::state::Beat;

fuzz_target!(|data: &[u8]| {
    let root = Path::new("/nowhere/relay");
    if let Ok(text) = std::str::from_utf8(data) {
        if let Some(at) = place(root, text) {
            assert!(at.starts_with(root) && at != root && at.components().all(|c| c.as_os_str() != ".."));
        }
    }
    if let Ok(list) = serde_json::from_slice::<Manifest>(data) {
        let (fetch, gone) = differences(&Manifest::new(), &list, "");
        assert!(gone.is_empty() && fetch.iter().all(|p| place(root, p).is_some()));
    }
    if let Ok(beat) = serde_json::from_slice::<Beat>(data) {
        let b = beat.cleaned();
        assert!(b.name.chars().count() <= 60 && b.problems.len() <= 16 && b.addresses.len() <= 16 && b.listeners.len() <= 64);
    }
});
