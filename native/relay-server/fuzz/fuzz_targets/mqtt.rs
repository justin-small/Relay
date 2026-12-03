//! Bytes a broker could send: no panic, and a packet never takes more than there was.
#![no_main]
use libfuzzer_sys::fuzz_target;
use relay_links::mqtt;

fuzz_target!(|data: &[u8]| {
    if let Ok(Some((p, used))) = mqtt::decode(data) {
        assert!(used <= data.len());
        if p.kind == mqtt::PUBLISH {
            let _ = mqtt::published(p.flags, &p.body);
        }
    }
});
