#![no_main]
//! Anything on the network can send an SNMP "answer".

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = relay_core::snmp::parse(data);
    let _ = relay_core::snmp::read_request(data);
});
