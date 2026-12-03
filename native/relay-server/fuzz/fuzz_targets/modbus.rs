//! Bytes a Modbus device could send.
#![no_main]
use libfuzzer_sys::fuzz_target;
use relay_links::modbus;

fuzz_target!(|data: &[u8]| {
    if let Some(head) = data.get(..7).and_then(|h| <[u8; 7]>::try_from(h).ok()) {
        let _ = modbus::tcp_header(head);
    }
    let count = usize::from(data.first().copied().unwrap_or(0));
    let _ = modbus::answer(data.to_vec(), modbus::READ_HOLDING);
    let _ = modbus::bits_of(data, count);
    let _ = modbus::words_of(data, count);
    let _ = modbus::crc16(data);
});
