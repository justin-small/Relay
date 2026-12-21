//! A desk's part of a "Test against my gear" trace (#936) keeps no name.

use relay_core::bench::{Dir, Frame};
use relay_module_audio_mixers::ah::SYSEX;
use relay_module_audio_mixers::bench::render;

fn shown(family: &str, bytes: Vec<u8>) -> String {
    render(family, vec![Frame { ms: 1, dir: Dir::Heard, bytes }]).into_iter().map(|(_, _, line)| line).collect::<Vec<_>>().join("\n")
}

#[test]
fn a_yamaha_name_is_left_out() {
    let line = shown("yamaha", b"OK get MIXER:Current/InCh/Label/Name 0 0 \"Pastor\"\n".to_vec());
    assert!(line.contains("Label/Name 0 0 <text>") && !line.contains("Pastor"), "{line}");
    let escaped = shown("yamaha", b"NOTIFY set MIXER:X 0 0 \"a \\\"Pastor\\\" b\"\n".to_vec());
    assert!(!escaped.contains("Pastor"), "{escaped}");
}

#[test]
fn an_allen_and_heath_name_is_left_out() {
    let mut name = if SYSEX.first() == Some(&0xF0) { Vec::new() } else { vec![0xF0] };
    name.extend_from_slice(&SYSEX);
    name.extend_from_slice(&[0x00, 0x02, 0x00]);
    name.extend_from_slice(b"Pastor");
    name.push(0xF7);
    let line = shown("ah", name);
    assert!(line.starts_with("sysex ") && line.ends_with("<text>") && !line.contains("50 61 73"), "{line}");
}

#[test]
fn an_osc_string_is_left_out() {
    // "/ch/01/config/name" ,s "Pastor", each padded to four bytes.
    let line = shown("x32", b"/ch/01/config/name\0\0,s\0\0Pastor\0\0".to_vec());
    assert_eq!(line, "/ch/01/config/name <text>");
}
