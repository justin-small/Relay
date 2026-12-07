#![allow(clippy::unwrap_used, reason = "a test panics to fail")]
//! The edges of the voice front end, the roster files and the merge history (#96), found by mutation testing.

use std::path::PathBuf;

use relay_core::caps::Turn;
use relay_module_talkback::roster::{Roster, MAX_INPUTS, MAX_MAPPED};
use relay_module_talkback::speakers::{Speakers, MAX_SPEAKERS};
use relay_module_talkback::voice::{self, Model, Print, DIM, MAX_WEIGHT, RATE};

fn here(p: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests").join(p)
}

/// A fresh folder, removed when dropped.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("relay-talkback-edges-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn axis(i: usize) -> Vec<f32> {
    let mut v = vec![0.0; DIM];
    v[i] = 1.0;
    v
}

/// The reference is kaldi-native-fbank with the same options and each band's mean taken off, over the same made-up signal.
#[test]
fn features_are_kaldis() {
    let x: Vec<f32> = (0..880_u32).map(|i| ((i * i * 31 + i * 17) % 2001) as f32 / 2000.0 - 0.5).collect();
    let want: Vec<f32> = serde_json::from_str(&std::fs::read_to_string(here("voices/fbank.json")).unwrap()).unwrap();
    let (got, frames) = voice::features(&x);
    assert_eq!((frames, got.len()), (4, want.len()));
    let worst = got.iter().zip(&want).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
    assert!(worst < 2e-3, "worst difference {worst}");
    assert_eq!(voice::features(&x[..399]).1, 0);
    assert_eq!(voice::features(&x[..400]).1, 1);
}

#[test]
fn resampling_leaves_what_needs_none_and_cuts_what_would_fold_over() {
    let x = [0.25_f32, -0.5, 0.75, 0.1];
    for (from, to) in [(RATE, RATE), (0, RATE), (RATE, 0)] {
        assert_eq!(voice::resample(&x, from, to), x);
    }
    let level = |hz: f64| {
        let tone: Vec<f32> = (0..4800).map(|i| (2.0 * std::f64::consts::PI * hz * f64::from(i) / 24_000.0).sin() as f32).collect();
        let out = voice::resample(&tone, 24_000, RATE);
        let middle = &out[100..out.len() - 100];
        (2.0 * middle.iter().map(|v| v * v).sum::<f32>() / middle.len() as f32).sqrt()
    };
    assert!((level(1000.0) - 1.0).abs() < 0.02, "speech passes at its own level: {}", level(1000.0));
    assert!((level(7760.0) - 0.5).abs() < 0.05, "half level at 97% of the new Nyquist: {}", level(7760.0));
    assert!(level(9000.0) < 0.02, "what would fold over is gone: {}", level(9000.0));
    let tone = |rate: u32, i: usize| (2.0 * std::f64::consts::PI * 1000.0 * i as f64 / f64::from(rate)).sin() as f32;
    let out = voice::resample(&(0..2400).map(|i| tone(24_000, i)).collect::<Vec<_>>(), 24_000, RATE);
    assert_eq!(out.len(), 1600);
    assert!((100..1500).all(|i| (out[i] - tone(RATE, i)).abs() < 0.02), "the same wave, in step");
}

#[test]
fn pcm16_is_scaled_to_one() {
    assert_eq!(voice::from_pcm16(&[16_384, i16::MIN, 0]), [0.5, -1.0, 0.0]);
}

#[test]
fn speech_under_two_seconds_gives_no_print() {
    let model = Model::load(&here("model/campplus_en_voxceleb_16k.onnx")).unwrap();
    let x: Vec<f32> = (0..31_999_u32).map(|i| ((i * 7919) % 2001) as f32 / 4000.0 - 0.25).collect();
    assert!(model.embed(&x).is_none());
}

#[test]
fn a_print_needs_some_size_and_blending_moves_it() {
    let mut tiny = vec![0.0; DIM];
    tiny[0] = 1e-9;
    assert!(voice::unit(tiny.clone()).is_none());
    tiny[0] = 1e-6;
    assert!(voice::unit(tiny).is_some(), "the least size that counts");

    let mut p = Print::new(axis(0));
    p.blend(&[1.0]);
    assert_eq!(p, Print::new(axis(0)), "another length is ignored");
    for n in 2..=MAX_WEIGHT + 2 {
        p.blend(&axis(1));
        assert_eq!(p.n, n.min(MAX_WEIGHT));
    }
    assert!(p.vec[1] > p.vec[0]);
}

fn turn(id: &str) -> Turn {
    Turn { speaker: id.into(), confidence: 1.0, start: 0.0, end: 1.0 }
}

#[test]
fn a_later_merge_moves_only_what_pointed_at_the_one_merged() {
    let mut s = Speakers::default();
    for id in ["a", "b", "c", "d", "e"] {
        s.note(&turn(id));
    }
    s.merge("a", "b").unwrap();
    s.merge("c", "d").unwrap();
    s.merge("b", "e").unwrap();
    assert_eq!((s.resolve("a"), s.resolve("c")), ("e".to_owned(), "d".to_owned()));
}

#[test]
fn the_merge_history_holds_four_rooms_of_speakers() {
    let mut s = Speakers::default();
    s.note(&turn("keep"));
    for i in 0..4 * MAX_SPEAKERS {
        s.note(&turn(&format!("s{i}")));
        s.merge(&format!("s{i}"), "keep").unwrap();
    }
    assert_eq!(s.resolve("s0"), "keep");
}

#[test]
fn a_folder_with_no_files_is_no_problem_and_one_that_cannot_be_read_is() {
    let dir = Folder::new("read");
    assert_eq!(Roster::open(&dir.0).problem(), None);
    std::fs::create_dir(dir.0.join("roster.json")).unwrap();
    assert!(Roster::open(&dir.0).problem().is_some());
}

#[test]
fn names_prints_and_the_last_mapping_come_back_after_a_restart() {
    let dir = Folder::new("restart");
    let mut r = Roster::open(&dir.0);
    r.add("Ana").unwrap();
    assert!(r.learn("Ana", &axis(3)));
    r.remember(2, "s1", "Ana");
    let again = Roster::open(&dir.0);
    assert_eq!(again.people(), [("Ana", true)]);
    assert_eq!(again.voices(), [("Ana", axis(3).as_slice())]);
    assert_eq!(again.last(2), [("s1".to_owned(), "Ana".to_owned())]);
    assert_eq!(again.known("  ana "), Some("Ana"));
    assert_eq!(again.known("Ben"), None);
}

#[test]
fn a_saved_mapping_row_without_an_id_or_a_name_is_dropped() {
    let dir = Folder::new("rows");
    std::fs::write(dir.0.join("roster.json"), r#"{"people":[],"last":{"1":[["","Ana"],["s2",""],["s3","Ben"]]}}"#).unwrap();
    assert_eq!(Roster::open(&dir.0).last(1), [("s3".to_owned(), "Ben".to_owned())]);
}

#[test]
fn only_a_whole_mapping_for_a_bounded_number_of_inputs_is_remembered() {
    let dir = Folder::new("remember");
    let mut r = Roster::open(&dir.0);
    for (input, id, name) in [(0, "s", "Ana"), (-1, "s", "Ana"), (1, "", "Ana"), (1, "s", "")] {
        r.remember(input, id, name);
        assert!(r.last(input).is_empty(), "{input} {id:?} {name:?}");
    }
    let max = i64::try_from(MAX_INPUTS).unwrap();
    for input in 1..=max + 1 {
        r.remember(input, "s", "Ana");
    }
    assert!(r.last(max + 1).is_empty(), "one input too many");
    r.remember(1, "s", "Ben");
    assert_eq!(r.last(1), [("s".to_owned(), "Ben".to_owned())], "a known input is still updated when full");
    for id in 0..MAX_MAPPED {
        r.remember(2, &format!("x{id}"), "Ana");
    }
    assert_eq!(r.last(2).len(), MAX_MAPPED, "one speaker too many");
}
