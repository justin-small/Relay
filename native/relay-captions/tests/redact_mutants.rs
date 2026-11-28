//! Cases `cargo mutants -p relay-captions -f relay-captions/src/redact.rs` found nothing checking (#725): each one fails on a changed
//! operator in the matcher, the hold-back, the tidying or the file helpers.

use relay_captions::redact::{file_mtime, Redactor};
use relay_core::hub::Redact;

fn r(terms: &[&str]) -> Redactor {
    Redactor::new(&terms.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>())
}

fn stream(terms: &[&str], deltas: &[&str]) -> Vec<String> {
    let mut red = r(terms);
    let mut out: Vec<String> = deltas.iter().map(|d| red.feed(d)).collect();
    out.push(red.flush());
    out
}

#[test]
fn no_terms_means_nothing_is_held_and_nothing_is_touched() {
    let mut none = r(&[]);
    assert!(!none.active());
    assert_eq!(none.feed("hello "), "hello ", "a stream with no terms passes straight through");
    assert_eq!(none.flush(), "");
    assert_eq!(none.whole("  a  b\t"), "  a  b\t", "and a whole string is returned as it came, spaces and all");
    let some = r(&["damn", "heck"]);
    assert!(some.active());
    assert_eq!(some.terms(), ["damn", "heck"]);
}

#[test]
fn a_word_that_continues_one_already_on_screen_is_not_a_word_start() {
    // "don'" is on screen when "damn" arrives: it is "don'damn", one word, so there is nothing to remove, for either apostrophe.
    assert_eq!(stream(&["damn"], &["I don'", "damn it"]), ["I don'", "damn it", ""]);
    assert_eq!(stream(&["damn"], &["I don\u{2019}", "damn it"]), ["I don\u{2019}", "damn it", ""]);
    // An apostrophe that ends the buffer is not a lookahead past the end.
    assert_eq!(stream(&["damn"], &["it'"]), ["it'", ""]);
}

#[test]
fn a_word_that_cannot_open_a_term_is_not_held_back() {
    // "hello" is a whole word and no term starts with it: it is shown at once, not kept until the next word arrives.
    assert_eq!(stream(&["holy crap"], &["hello ", "world"]), ["hello", " world", ""]);
    // "holy" could open "holy crap": it waits, and goes when the next word shows it was not.
    assert_eq!(stream(&["holy crap"], &["oh holy ", "smoke"]), ["oh", " holy smoke", ""]);
}

#[test]
fn a_reset_drops_what_was_held() {
    let mut red = r(&["holy crap"]);
    assert_eq!(red.feed("holy"), "");
    red.reset();
    assert_eq!(red.feed("crap here"), "crap here", "the held \"holy\" is gone, so \"crap\" is alone");
    // and the line it ended is forgotten: the next one starts fresh, so its leading space is dropped
    let mut red = r(&["damn"]);
    assert_eq!(red.feed("Done. "), "Done.");
    assert_eq!(red.feed(" yes"), " yes", "mid-line, the space between the words stays");
    red.reset();
    assert_eq!(red.feed(" yes"), "yes");
}

#[test]
fn a_term_waiting_for_its_second_word_may_end_the_text() {
    // Separators at the very end of the text, where the matcher must stop rather than read past it.
    let mut red = r(&["holy crap"]);
    assert_eq!(red.whole("oh holy "), "oh holy");
    assert_eq!(red.whole("oh holy  \t"), "oh holy");
    assert_eq!(red.whole("oh holy crap"), "oh");
}

#[test]
fn the_word_after_a_removed_lowercase_word_is_not_capitalised() {
    let mut red = r(&["damn"]);
    assert_eq!(red.whole("Stop. damn what"), "Stop. what");
    assert_eq!(red.whole("Stop. Damn what"), "Stop. What", "a capital that opened the sentence passes to the next word");
}

#[test]
fn tidying_keeps_a_single_tab_and_collapses_a_run() {
    let mut red = r(&["damn"]);
    assert_eq!(red.whole("a\tb"), "a\tb");
    assert_eq!(red.whole("a \t b"), "a b");
    assert_eq!(red.whole("a  damn  b"), "a b");
}

#[test]
fn the_modified_time_is_the_files_and_zero_when_it_is_missing() {
    let here = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    let mtime = file_mtime(&here);
    assert!(mtime > 1.0e9, "a file written after 2001 has a time after 1e9 seconds: {mtime}");
    assert!(mtime < 4.0e9, "and before 2096: {mtime}");
    assert_eq!(file_mtime(&here.with_file_name("no-such-file")), 0.0);
    let dir = std::env::temp_dir().join(format!("relay-mtime-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let one = dir.join("one");
    std::fs::write(&one, "x").unwrap();
    let first = file_mtime(&one);
    assert!(first > 1.0e9 && first < 4.0e9, "a file made now: {first}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_word_with_an_apostrophe_is_held_whole_and_a_trailing_apostrophe_is_not_part_of_the_word() {
    // "don't" is one word: "don't stop" is removed however it arrives, and "don't go" is let through once "go" shows it is not the term.
    assert_eq!(stream(&["don't stop"], &["I don't ", "stop now"]), ["I", " now", ""]);
    assert_eq!(stream(&["don't stop"], &["I don't ", "go now"]), ["I", " don't go now", ""]);
    // "holy'" is the word "holy" and a mark after it, so it is still held for "crap" (which the mark keeps from matching).
    assert_eq!(stream(&["holy crap"], &["oh holy' ", "crap"]), ["oh", "", " holy' crap"]);
}

#[test]
fn a_sentence_end_with_no_space_after_it_still_starts_a_sentence() {
    // The "." arrived with the last fragment and the next one opens with a capital word that is removed: the line goes on capitalised.
    assert_eq!(stream(&["damn"], &["Hi.", "Damn there"]), ["Hi.", " There", ""]);
}
