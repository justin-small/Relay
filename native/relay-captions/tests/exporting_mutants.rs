//! Tests for the mutants `cargo mutants -p relay-captions -f relay-captions/src/exporting.rs` found alive (#725).

use relay_captions::clock::utc;
use relay_captions::exporting::{build_exports, finetune_jsonl, pair_lines, split_streams, transcript_text, Pair, Row, PAIR_TOLERANCE_S};
use serde_json::{json, Value};

fn row(stream: &str, lang: &str, t0: f64, t1: f64, text: &str) -> Row {
    Row::from_json(&json!({"stream": stream, "lang": lang, "seq": 1, "t0": t0, "t1": t1, "text": text}))
}

fn pair(confidence: &'static str, source: &str, target: &str) -> Pair {
    Pair { t0: 0.0, time: "00:00:00".into(), confidence, source: source.into(), target: target.into(), source_seq: vec![], target_seq: Value::Null }
}

#[test]
fn an_unknown_language_is_named_with_each_word_capitalised() {
    let lines = [row("translation", "mIXed cASE", 1.0, 2.0, "x")];
    let text = transcript_text(&json!({"run_id": "r"}), "mIXed cASE", &lines, utc);
    assert!(text.starts_with("# Mixed Case transcript"), "{text}");
}

#[test]
fn a_pair_time_is_rounded_to_a_thousandth() {
    let pairs = pair_lines(&[], &[row("translation", "es", 1.23456, 1.5, "hola")], PAIR_TOLERANCE_S, utc);
    assert_eq!(pairs[0].t0, 1.235);
    assert_eq!(pairs[0].confidence, "unpaired");
}

#[test]
fn a_translation_between_two_equally_near_sources_pairs_with_the_earlier() {
    // Neither overlaps it nor ends within the tolerance before it; both start 2 s from it.
    let source = [row("transcription", "en", 1.0, 1.4, "A"), row("transcription", "en", 5.0, 6.0, "B")];
    let pairs = pair_lines(&source, &[row("translation", "es", 3.0, 3.2, "x")], PAIR_TOLERANCE_S, utc);
    let loose = pairs.iter().find(|p| p.confidence == "loose").expect("a loose pair");
    assert_eq!(loose.source, "A");
}

#[test]
fn only_confident_whole_pairs_go_to_the_fine_tuning_file() {
    let pairs = [
        pair("exact", "one", "uno"),
        pair("exact", "two", ""),
        pair("exact", "", "tres"),
        pair("loose", "four", "cuatro"),
        pair("split", "five", "cinco"),
    ];
    let out = finetune_jsonl("ENGLISH", "es", &pairs);
    let rows: Vec<Value> = out.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(rows.len(), 1, "{out}");
    assert_eq!(rows[0]["messages"][1]["content"], "one");
    assert_eq!(rows[0]["messages"][2]["content"], "uno");
    assert_eq!(finetune_jsonl("ENGLISH", "es", &[pair("loose", "a", "b")]), "");
}

#[test]
fn a_run_with_an_empty_source_language_is_english_and_a_missing_source_makes_no_source_file() {
    let rows = [row("transcription", "en", 1.0, 2.0, "Hello"), row("translation", "es", 1.0, 2.0, "Hola")];
    let files = build_exports(&json!({"run_id": "r", "source_language": "", "started": 0.0, "ended": 0.0}), &rows, utc);
    assert!(files.contains_key("transcript-ENGLISH.txt"), "{:?}", files.keys().collect::<Vec<_>>());
    let manifest = &files["manifest.txt"];
    assert!(manifest.contains("  source   English (1 lines)"), "{manifest}");
    assert!(manifest.contains("  started  —\n  ended    —\n"), "a zero time is no time: {manifest}");

    let only_targets = build_exports(&json!({"run_id": "r"}), &[row("translation", "es", 1.0, 2.0, "Hola")], utc);
    assert!(!only_targets.contains_key("transcript-ENGLISH.txt"));
    assert!(only_targets.contains_key("transcript-es.txt"));
}

#[test]
fn rows_are_split_by_stream_and_sorted_by_start() {
    let rows = [row("translation", "es", 5.0, 6.0, "b"), row("translation", "es", 1.0, 2.0, "a"), row("transcription", "en", 3.0, 4.0, "s"), row("other", "en", 0.0, 1.0, "z")];
    let (source, targets) = split_streams(&rows);
    assert_eq!(source.len(), 1);
    assert_eq!(targets["es"].iter().map(|r| r.text.as_str()).collect::<Vec<_>>(), ["a", "b"]);
}
