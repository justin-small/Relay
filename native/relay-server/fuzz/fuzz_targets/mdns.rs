//! Bytes anything on the network could answer an mDNS question with.
#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let mut found = std::collections::BTreeMap::new();
    relay_server::mdnsscan::collect(&[data.to_vec()], &mut found);
});
