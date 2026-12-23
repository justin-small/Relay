#![allow(clippy::unwrap_used, reason = "a test panics to fail")]
//! The voice model against real recordings of 16 people (`tests/voices`, tagged in its `manifest.json`) and against an independent implementation (sherpa-onnx).

use std::path::PathBuf;

use relay_module_talkback::voice::{self, Model, Print, THRESHOLD};
use serde_json::Value;

pub fn here(p: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests").join(p)
}

pub fn model() -> Model {
    Model::load(&here("model/campplus_en_voxceleb_16k.onnx")).expect("the model in tests/model loads")
}

/// One clip: 16 kHz mono floats.
pub fn clip(name: &str) -> Vec<f32> {
    let mut r = claxon::FlacReader::open(here(&format!("voices/{name}"))).expect("clip opens");
    let scale = f32::from(1_u16 << (r.streaminfo().bits_per_sample - 1));
    assert_eq!(r.streaminfo().sample_rate, 16_000);
    r.samples().map(|s| s.expect("sample") as f32 / scale).collect()
}

/// `(file, speaker)` of every clip.
pub fn manifest() -> Vec<(String, String)> {
    let v: Value = serde_json::from_str(&std::fs::read_to_string(here("voices/manifest.json")).unwrap()).unwrap();
    v.as_array().unwrap().iter().map(|e| (e["file"].as_str().unwrap().to_owned(), e["speaker"].as_str().unwrap().to_owned())).collect()
}

#[test]
fn prints_match_an_independent_implementation() {
    let m = model();
    let reference: Value = serde_json::from_str(&std::fs::read_to_string(here("voices/reference.json")).unwrap()).unwrap();
    for (file, want) in reference.as_object().unwrap() {
        let want: Vec<f32> = want.as_array().unwrap().iter().map(|v| v.as_f64().unwrap() as f32).collect();
        let got = m.embed(&clip(file)).expect("a print");
        let c = voice::cosine(&got, &want);
        println!("{file}: {c}");
        // 0.989 is the best that onnxruntime gets from kaldi-native-fbank's own features too: sherpa-onnx differs from both in a detail not worth chasing.
        assert!(c > 0.98, "{file}: this crate's print and sherpa's agree to {c}");
    }
}

#[test]
fn the_same_person_is_matched_and_two_people_are_not() {
    let m = model();
    let clips = manifest();
    let prints: Vec<(String, String, Vec<f32>)> = clips.iter().map(|(f, s)| (f.clone(), s.clone(), m.embed(&clip(f)).unwrap())).collect();
    let mut speakers: Vec<&str> = prints.iter().map(|p| p.1.as_str()).collect();
    speakers.dedup();
    assert_eq!(speakers.len(), 16);
    // Enrol each person on their first two clips; test on their other two against everybody.
    let enrolled: Vec<(String, Print)> = speakers
        .iter()
        .map(|s| {
            let mut mine = prints.iter().filter(|p| p.1 == *s);
            let mut print = Print::new(mine.next().unwrap().2.clone());
            print.blend(&mine.next().unwrap().2);
            ((*s).to_owned(), print)
        })
        .collect();
    let (mut same, mut same_hit, mut other, mut other_hit, mut suggested_wrong, mut suggested_right) = (0, 0, 0, 0, 0, 0);
    let mut worst_other = -1.0_f32;
    for s in &speakers {
        for p in prints.iter().filter(|p| p.1 == *s).skip(2) {
            for (who, print) in &enrolled {
                let score = voice::cosine(&p.2, &print.vec);
                if who == s {
                    same += 1;
                    same_hit += usize::from(score >= THRESHOLD);
                } else {
                    other += 1;
                    other_hit += usize::from(score >= THRESHOLD);
                    worst_other = worst_other.max(score);
                }
            }
            match voice::best(&p.2, enrolled.iter().map(|(n, p)| (n.as_str(), p.vec.as_slice())), &[]) {
                Some((n, _)) if n == *s => suggested_right += 1,
                Some(_) => suggested_wrong += 1,
                None => {}
            }
        }
    }
    println!("same person: {same_hit}/{same} at or over {THRESHOLD}; different people: {other_hit}/{other} (highest {worst_other}); suggested right {suggested_right}, wrong {suggested_wrong} of 32");
    assert_eq!(other_hit, 0, "two different people must never be taken for each other");
    assert_eq!(suggested_wrong, 0);
    assert!(same_hit * 10 >= same * 9, "the same person is matched at least nine times in ten: {same_hit}/{same}");
}

#[test]
fn a_damaged_model_is_reported_in_a_fixed_sentence() {
    let path = std::env::temp_dir().join(format!("relay-voice-damaged-{}.onnx", std::process::id()));
    std::fs::write(&path, b"not a model").expect("write");
    assert_eq!(Model::load(&path).expect_err("damaged"), "The voice model could not be read. Download it again.");
    std::fs::remove_file(path).ok();
}

#[test]
fn speech_too_short_makes_no_print() {
    let m = model();
    assert!(m.embed(&clip("1272_0.flac")[..16_000]).is_none());
    assert!(m.embed(&[]).is_none());
}

#[test]
fn resampling_keeps_a_voice_recognisable() {
    let m = model();
    let x = clip("1272_0.flac");
    let up = voice::resample(&x, 16_000, 24_000);
    assert!((up.len() as i64 - 96_000).abs() <= 1);
    let back = voice::resample(&up, 24_000, 16_000);
    let (a, b) = (m.embed(&x).unwrap(), m.embed(&back).unwrap());
    assert!(voice::cosine(&a, &b) > 0.95);
}
