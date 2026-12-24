//! What a timeline entry never carries (#1147).

use quickcheck::quickcheck;
use relay_core::timeline::{scrub, SUMMARY_MAX};

fn said(text: &str) -> String {
    scrub(text, SUMMARY_MAX)
}

/// Made at run time, so no scanner reads a literal as a real one.
fn made() -> String {
    format!("{}{}", "a1b2c3d4".repeat(4), std::process::id())
}

#[test]
fn secrets_are_hidden() {
    let secret = made();
    for text in [
        format!("Reconnected to rtmp://live.example.com/app/{secret}"),
        format!("Opened https://admin:{secret}@10.0.0.2/path?key={secret}"),
        format!("Saved password={secret}"),
        format!("Saved password: {secret}"),
        format!("Sent Authorization: Bearer {secret}"),
        format!("The access_token:{secret} was refused"),
        format!("Key {secret} added"),
        format!("POST /api/admin/hooks/{secret}"),
    ] {
        let out = said(&text);
        assert!(!out.contains(&secret), "{text} -> {out}");
    }
}

#[test]
fn ordinary_sentences_are_kept() {
    for text in ["Switched the OBS module on", "Vocal 1 has dropped out: no carrier at 518.000 MHz.", "Scene changed: Walk-in (song key: F#)", "POST /api/admin/obs/scene"] {
        assert_eq!(said(text), text);
    }
}

#[test]
fn an_address_keeps_its_host_only() {
    assert_eq!(said("to http://user:pw@desk.local:80/a/b"), "to http://desk.local:80/…");
    assert_eq!(said("to http://desk.local/"), "to http://desk.local");
}

quickcheck! {
    fn always_one_bounded_line(text: String, max: u8) -> bool {
        let out = scrub(&text, usize::from(max));
        out.chars().count() <= usize::from(max) && !out.chars().any(char::is_control)
    }
}
