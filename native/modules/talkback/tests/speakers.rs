//! The speaker roster (#95): who a line is given to, what a rename or merge does, what is refused. The cases a mutation of `speakers.rs` showed unheld.

use relay_core::caps::Turn;
use relay_module_talkback::speakers::{clean_id, clean_name, Refused, Speakers, MAX_ID, MAX_NAME};
use serde_json::json;

fn turn(speaker: &str, start: f64, end: f64) -> Turn {
    Turn { speaker: speaker.to_owned(), confidence: 0.5, start, end }
}

#[test]
fn a_line_said_in_an_instant_is_given_to_the_turn_it_was_said_in() {
    let mut s = Speakers::default();
    assert!(s.note(&turn("a", 4.0, 6.0)));
    assert_eq!(s.who(5.0, 5.0).map(|w| w.0), Some("a".to_owned()), "an instant inside a turn");
    assert_eq!(s.who(6.5, 6.5), None, "an instant after it");
    assert_eq!(s.who(3.0, 3.0), None, "an instant before it");
    let mut s = Speakers::default();
    assert!(s.note(&turn("a", 5.0, 5.0)));
    assert_eq!(s.who(5.0, 5.0).map(|w| w.0), Some("a".to_owned()), "a turn that is itself an instant still labels the line said then");
    assert_eq!(s.who(4.0, 4.5), None, "and not one said before it");
}

#[test]
fn a_line_that_spans_two_speakers_goes_to_the_one_with_the_most_overlap_and_a_tie_to_the_first() {
    let mut s = Speakers::default();
    s.note(&turn("a", 0.0, 4.0));
    s.note(&turn("b", 4.0, 10.0));
    assert_eq!(s.who(2.0, 8.0).map(|w| w.0), Some("b".to_owned()), "two seconds of a, four of b");
    assert_eq!(s.who(1.0, 5.0).map(|w| w.0), Some("a".to_owned()), "three seconds of a, one of b");
    assert_eq!(s.who(2.0, 6.0).map(|w| w.0), Some("a".to_owned()), "two each: the one who spoke first");
    // overlap adds up across a speaker's turns, and the confidence is the surest of them
    let mut s = Speakers::default();
    s.note(&Turn { speaker: "a".into(), confidence: 0.4, start: 0.0, end: 1.0 });
    s.note(&Turn { speaker: "a".into(), confidence: 0.9, start: 2.0, end: 3.0 });
    s.note(&turn("b", 1.0, 2.5));
    assert_eq!(s.who(0.0, 3.0), Some(("a".to_owned(), 0.9)), "two seconds against one and a half");
    // only the turns that meet the line count towards its confidence
    let mut s = Speakers::default();
    s.note(&Turn { speaker: "a".into(), confidence: 0.4, start: 0.0, end: 1.0 });
    s.note(&Turn { speaker: "a".into(), confidence: 0.9, start: 50.0, end: 51.0 });
    assert_eq!(s.who(0.0, 1.0), Some(("a".to_owned(), 0.4)), "a turn far away says nothing about this line");
}

#[test]
fn a_turn_that_is_not_a_span_or_has_no_speaker_is_dropped() {
    let mut s = Speakers::default();
    assert!(s.is_empty());
    for (id, start, end) in [("", 0.0, 1.0), ("   ", 0.0, 1.0), ("a", f64::NAN, 1.0), ("a", 0.0, f64::NAN), ("a", f64::INFINITY, 1.0), ("a", 0.0, f64::INFINITY), ("a", 2.0, 1.0)] {
        assert!(!s.note(&turn(id, start, end)), "{id:?} {start} {end}");
    }
    assert!(s.is_empty(), "none of them made a speaker");
    assert!(s.note(&turn("a", 1.0, 1.0)), "a turn of no length is still a turn");
    assert!(!s.is_empty());
    assert_eq!(s.len(), 1);
    let mut s = Speakers::default();
    assert!(s.note(&Turn { speaker: "a".into(), confidence: f64::NAN, start: 0.0, end: 1.0 }));
    assert_eq!(s.who(0.0, 1.0), Some(("a".to_owned(), 0.0)), "a confidence that is not a number is none");
    assert!(s.note(&Turn { speaker: "b".into(), confidence: 7.0, start: 5.0, end: 6.0 }));
    assert_eq!(s.who(5.0, 6.0), Some(("b".to_owned(), 1.0)), "and one above 1 is 1");
}

#[test]
fn a_merge_keeps_the_names_that_were_given_and_refuses_what_it_cannot_do() {
    let mut s = Speakers::default();
    for id in ["a", "b", "c"] {
        s.note(&turn(id, 0.0, 1.0));
    }
    assert_eq!(s.rename("a", "Dana"), Ok("Dana".to_owned()));
    assert_eq!(s.merge("a", "a"), Err(Refused::Same), "not into itself");
    assert_eq!(s.merge("a", "nobody"), Err(Refused::Unknown));
    assert_eq!(s.merge("nobody", "a"), Err(Refused::Unknown));
    assert_eq!(s.len(), 3, "a refused merge changes nothing");
    assert_eq!(s.merge("a", "b"), Ok(()));
    assert_eq!(s.view(), vec![json!({"id": "b", "name": "Dana"}), json!({"id": "c", "name": null})], "b had no name, so it takes a's");
    s.rename("c", "Sam").unwrap_or_default();
    assert_eq!(s.merge("b", "c"), Ok(()));
    assert_eq!(s.view(), vec![json!({"id": "c", "name": "Sam"})], "c had a name, so it keeps it");
    assert_eq!(s.rename("a", "x"), Err(Refused::Unknown), "a is gone");
    assert!(!s.knows("a") && s.knows("c"));
    assert_eq!(s.who(0.0, 1.0).map(|w| w.0), Some("c".to_owned()), "and its turns are c's now");

    // a speaker who is not part of the merge keeps their own turns
    let mut s = Speakers::default();
    s.note(&turn("a", 0.0, 1.0));
    s.note(&turn("b", 2.0, 3.0));
    s.note(&turn("d", 4.0, 5.0));
    assert_eq!(s.merge("a", "b"), Ok(()));
    assert_eq!(s.who(4.0, 5.0).map(|w| w.0), Some("d".to_owned()), "d is still d");
    assert_eq!(s.who(0.0, 1.0).map(|w| w.0), Some("b".to_owned()), "and a's turn is b's");
}

#[test]
fn ids_and_names_are_cleaned_and_cut() {
    assert_eq!(clean_id("  speaker_0 "), Some("speaker_0".to_owned()));
    assert_eq!(clean_id("\u{7}\n"), None);
    assert_eq!(clean_id(&"x".repeat(MAX_ID + 9)).map(|i| i.chars().count()), Some(MAX_ID));
    assert_eq!(clean_name(" Dana\u{0}\n "), "Dana");
    assert_eq!(clean_name(&format!("{}  tail", "n".repeat(MAX_NAME - 1))).chars().count(), MAX_NAME - 1, "a cut that lands after a space is trimmed");
}

/// Renaming a saved person keeps their print and their place in the last session; renaming onto somebody else makes them one.
#[test]
fn a_saved_person_is_renamed_or_folded_into_another() {
    let dir = std::env::temp_dir().join(format!("relay-talkback-rename-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut roster = relay_module_talkback::roster::Roster::open(&dir);
    for name in ["Dana", "Sam"] {
        assert!(roster.add(name).is_ok());
    }
    assert!(roster.learn("Dana", &vec![0.5; relay_module_talkback::voice::DIM]));
    roster.remember(3, "speaker_0", "Dana");
    assert_eq!(roster.rename("dana", "  "), None);
    assert_eq!(roster.rename("nobody", "x"), None);
    assert_eq!(roster.rename("dana", "DANA"), Some("DANA".to_owned()), "only the spelling");
    assert_eq!(roster.people(), [("DANA", true), ("Sam", false)]);
    assert_eq!(roster.rename("Dana", "sam"), Some("Sam".to_owned()), "one person, spelled as saved");
    assert_eq!(roster.people(), [("Sam", true)], "who keeps the print");
    assert_eq!(roster.last(3), [("speaker_0".to_owned(), "Sam".to_owned())]);
    assert_eq!(relay_module_talkback::roster::Roster::open(&dir).people(), [("Sam", true)], "and it is saved");
    let _ = std::fs::remove_dir_all(&dir);
}
