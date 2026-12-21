//! The receiver's part of a "Test against my gear" trace (#936) keeps no name.

use relay_core::bench::{Dir, Frame};
use relay_module_wireless_mics::bench::render;

#[test]
fn names_are_left_out_and_readings_are_kept() {
    let heard = |text: &str| Frame { ms: 1, dir: Dir::Heard, bytes: text.as_bytes().to_vec() };
    let lines: Vec<String> = render(vec![
        heard("< REP 1 CHAN_NAME {Pastor Ann  } >< REP DEVICE_ID {Grace Church} >"),
        heard("< REP 1 BATT_CHA"),
        heard("RGE 080 >"),
    ])
    .into_iter()
    .map(|(_, _, line)| line)
    .collect();
    let all = lines.join("\n");
    assert!(!all.contains("Pastor") && !all.contains("Grace"), "{all}");
    assert!(all.contains("BATT_CHARGE 080"), "{all}");
    assert_eq!(lines.len(), 3, "{all}");
}
