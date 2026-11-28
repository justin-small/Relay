//! Tests for the mutants `cargo mutants -p relay-captions -f relay-captions/src/transcript.rs` found alive (#725): the clock
//! arithmetic with a clock that does not start at zero, the exact boundaries, and the error shapes.
//!
//! Left alive on purpose (equivalent mutants, no input tells them apart):
//! - `transcript.rs` `text.len() > last_partial.len()` -> `>=`: an equal-length partial gives `grown == ""`, and `delta("")` returns
//!   before it changes anything.
//! - the guards `err.is_object()` -> `true` on the `Some(Value::String)` and `Some(v)` arms: `Value::get` answers `Some` only for an
//!   object, so the guard is already true whenever the arm matches.
//! - `Some(cut) if cut > 0` (`true`, `>=`): `body` is trimmed, so `rfind(' ')` is never `Some(0)`.

use relay_captions::transcript::{Dialect, Emit, Transcript};
use serde_json::{json, Value};

fn openai(t: &mut Transcript, text: &str, now: f64) -> Vec<Emit> {
    t.handle(&json!({"type": "session.input_transcript.delta", "delta": text}), now, now).0
}

fn fin(s: &str) -> Emit {
    Emit::Final(s.to_owned())
}

fn fault(evt: Value) -> String {
    Transcript::new(Dialect::OpenAi, None, None).handle(&evt, 0.0, 0.0).1.expect("a fault").message
}

#[test]
fn a_short_gap_after_a_clause_glues_nothing_however_late_the_clock_reads() {
    let mut t = Transcript::new(Dialect::OpenAi, None, None);
    openai(&mut t, "Hello.", 100.0);
    assert_eq!(openai(&mut t, "World", 100.1), [Emit::Delta("World".into())], "0.1 s apart is one utterance");
    let mut t = Transcript::new(Dialect::OpenAi, None, None);
    openai(&mut t, "Hello.", 100.0);
    assert_eq!(openai(&mut t, "World", 101.0), [Emit::Delta(" World".into())], "a second apart is a new one");
}

#[test]
fn the_quiet_is_measured_from_the_last_delta_not_from_zero() {
    let mut t = Transcript::new(Dialect::OpenAi, None, None);
    openai(&mut t, "Hello there.", 10.0);
    assert!(t.commit_idle(10.5).is_empty(), "half a second after a delta at 10 s is not quiet");
    assert_eq!(t.commit_idle(11.0), [fin("Hello there.")], "exactly the idle time commits");
}

#[test]
fn a_pause_of_exactly_the_backstop_commits_mid_sentence() {
    let mut t = Transcript::new(Dialect::OpenAi, None, None);
    openai(&mut t, "I like cher", 0.0);
    assert_eq!(t.commit_idle(10.0), [fin("I like")]);
    assert_eq!(t.partial(), "cher");
}

#[test]
fn a_pause_just_under_the_idle_time_waits() {
    let mut t = Transcript::new(Dialect::OpenAi, Some(2.0), None);
    openai(&mut t, "Done.", 0.0);
    assert!(t.commit_idle(1.99).is_empty());
    assert_eq!(t.commit_idle(2.0), [fin("Done.")]);
}

#[test]
fn a_delta_that_is_an_object_carries_its_text() {
    let mut t = Transcript::new(Dialect::OpenAi, None, None);
    let out = t.handle(&json!({"type": "session.input_transcript.delta", "delta": {"text": "Hi"}}), 0.0, 0.0).0;
    assert_eq!(out, [Emit::Delta("Hi".into())]);
    let out = t.handle(&json!({"type": "session.input_transcript.delta", "delta": {"other": 1}}), 0.1, 0.1).0;
    assert!(out.is_empty(), "an object with no text says nothing");
}

#[test]
fn an_error_is_worded_by_its_shape() {
    assert_eq!(fault(json!({"type": "error", "error": {"message": "boom"}})), "boom");
    assert_eq!(fault(json!({"type": "error", "error": {"message": {"a": 1}}})), r#"{"a":1}"#, "a message that is not text shows as JSON");
    assert_eq!(fault(json!({"type": "error", "error": {"code": "x"}})), "None", "an error with no message");
    assert_eq!(fault(json!({"type": "error", "error": "plain"})), "plain", "an error that is a bare string");
    assert_eq!(fault(json!({"type": "error", "error": 7})), "7", "an error that is any other value");
    assert_eq!(fault(json!({"type": "x.failed", "message": "late"})), "late", "no error object: the event itself");
}
