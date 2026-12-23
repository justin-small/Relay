//! A helper program left by a run of Relay that died is ended at the next start, and nothing else is.

#![cfg(unix)]
#![allow(clippy::unwrap_used, reason = "a test panics to fail")]

use relay_core::child::{end_leftover, remember};

#[test]
fn the_child_written_down_is_ended_and_a_stranger_with_its_id_is_not() {
    let file = std::env::temp_dir().join(format!("relay-child-{}.pid", std::process::id()));
    let mut left = std::process::Command::new("sleep").arg("60").spawn().unwrap();
    remember(&file, left.id());
    let kept = std::fs::read_to_string(&file).unwrap();

    // The same id, but not the process that was written down.
    std::fs::write(&file, format!("{}\nsomething else", left.id())).unwrap();
    end_leftover(&file);
    assert!(left.try_wait().unwrap().is_none(), "left alone");
    assert!(!file.exists(), "forgotten");

    std::fs::write(&file, kept).unwrap();
    end_leftover(&file);
    assert!(!left.wait().unwrap().success(), "ended");
}
