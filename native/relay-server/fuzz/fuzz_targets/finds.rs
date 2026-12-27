//! Bytes any device on the network could answer a module's question with, in a search for devices.
#![no_main]
use std::sync::OnceLock;

use libfuzzer_sys::fuzz_target;
use relay_core::finds::Sign;

fuzz_target!(|data: &[u8]| {
    static SIGNS: OnceLock<Vec<&'static Sign>> = OnceLock::new();
    let signs = SIGNS.get_or_init(|| relay_server::modules::all().iter().flat_map(|m| m.signs()).collect());
    for probe in signs.iter().flat_map(|s| s.probes) {
        let _ = (probe.reads)(data);
    }
    relay_server::look::address_table(&String::from_utf8_lossy(data));
});
