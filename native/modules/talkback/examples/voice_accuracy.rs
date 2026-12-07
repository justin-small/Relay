#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! Measures voice matching on your own recordings (#884), for example clips cut from a real talkback feed:
//!
//! ```text
//! cargo run --release -p relay-module-talkback --example voice_accuracy -- <model.onnx> <folder of clips>
//! ```
//!
//! Name each clip `<person>_<anything>.wav` (16-bit PCM) or `.flac`, any sample rate, at least 2 seconds of one person speaking, at least 3 clips each. A
//! person's first two clips (by name) are what Relay would have saved; the rest are tried against them. For each threshold it prints:
//! - missed: a saved person was not suggested;
//! - wrong: a saved person was suggested as someone else;
//! - stranger: a person who is not saved was suggested as someone.

use std::collections::BTreeMap;
use std::path::Path;

use relay_module_talkback::voice::{self, Model, Print, MARGIN, RATE, THRESHOLD};

/// The first channel of a clip, and its sample rate.
fn read(path: &Path) -> Result<(Vec<f32>, u32), String> {
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("flac")) {
        let mut r = claxon::FlacReader::open(path).map_err(|e| e.to_string())?;
        let info = r.streaminfo();
        let scale = (1_u64 << (info.bits_per_sample - 1)) as f32;
        let all: Result<Vec<i32>, _> = r.samples().collect();
        let first = all.map_err(|e| e.to_string())?.into_iter().step_by(info.channels as usize).map(|s| s as f32 / scale).collect();
        return Ok((first, info.sample_rate));
    }
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    if bytes.get(..4) != Some(b"RIFF") || bytes.get(8..12) != Some(b"WAVE") {
        return Err("not a WAV file".to_owned());
    }
    let (mut at, mut format) = (12, None);
    while let Some(head) = bytes.get(at..at + 8) {
        let len = u32::from_le_bytes(head[4..8].try_into().unwrap()) as usize;
        let body = &bytes[at + 8..bytes.len().min(at + 8 + len)];
        match &head[..4] {
            b"fmt " if body.len() >= 16 => {
                let (kind, channels, bits) = (u16::from_le_bytes([body[0], body[1]]), u16::from_le_bytes([body[2], body[3]]), u16::from_le_bytes([body[14], body[15]]));
                if !matches!(kind, 1 | 0xFFFE) || bits != 16 || channels == 0 {
                    return Err("only 16-bit PCM WAV is read".to_owned());
                }
                format = Some((usize::from(channels), u32::from_le_bytes(body[4..8].try_into().unwrap())));
            }
            b"data" => {
                let (channels, rate) = format.ok_or("no format before the sound")?;
                let pcm: Vec<i16> = body.chunks_exact(2 * channels).map(|f| i16::from_le_bytes([f[0], f[1]])).collect();
                return Ok((voice::from_pcm16(&pcm), rate));
            }
            _ => {}
        }
        at += 8 + len + len % 2;
    }
    Err("no sound in the file".to_owned())
}

/// Who `voice` is taken for at `threshold`: the rule of [`voice::best`] with the threshold as a variable.
fn suggest<'a>(voice: &[f32], saved: impl Iterator<Item = (&'a String, &'a Print)>, threshold: f32) -> Option<&'a String> {
    let mut scored: Vec<(&String, f32)> = saved.map(|(n, p)| (n, voice::cosine(voice, &p.vec))).collect();
    scored.sort_by(|a, b| b.1.total_cmp(&a.1));
    let (name, top) = *scored.first()?;
    (top >= threshold && top - scored.get(1).map_or(-1.0, |s| s.1) >= MARGIN).then_some(name)
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [model, folder] = args.as_slice() else { return Err("usage: voice_accuracy <model.onnx> <folder of clips>".to_owned()) };
    let model = Model::load(Path::new(model))?;
    let mut files: Vec<_> = std::fs::read_dir(folder).map_err(|e| e.to_string())?.filter_map(|e| Some(e.ok()?.path())).collect();
    files.sort();
    let mut prints: BTreeMap<String, Vec<Vec<f32>>> = BTreeMap::new();
    for path in files {
        if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("wav") || e.eq_ignore_ascii_case("flac")) {
            continue;
        }
        let Some((person, _)) = path.file_stem().and_then(|s| s.to_str()).and_then(|s| s.split_once('_')) else { continue };
        match read(&path).map(|(x, rate)| model.embed(&voice::resample(&x, rate, RATE))) {
            Ok(Some(print)) => prints.entry(person.to_owned()).or_default().push(print),
            Ok(None) => println!("skipped {}: too short", path.display()),
            Err(why) => println!("skipped {}: {why}", path.display()),
        }
    }
    prints.retain(|person, p| p.len() >= 3 || { println!("skipped {person}: fewer than 3 usable clips"); false });
    if prints.len() < 2 {
        return Err("at least 2 people with 3 clips each are needed".to_owned());
    }
    let saved: BTreeMap<String, Print> = prints
        .iter()
        .map(|(name, p)| {
            let mut print = Print::new(p[0].clone());
            print.blend(&p[1]);
            (name.clone(), print)
        })
        .collect();
    let trials: usize = prints.values().map(|p| p.len() - 2).sum();
    println!("{} people, {trials} clips tried. Relay uses {THRESHOLD}.", prints.len());
    println!("threshold  missed   wrong  stranger");
    for step in 8_u8..=16 {
        let threshold = f32::from(step) * 0.05;
        let (mut missed, mut wrong, mut stranger) = (0, 0, 0);
        for (name, p) in &prints {
            for voice in &p[2..] {
                match suggest(voice, saved.iter(), threshold) {
                    Some(found) if found == name => {}
                    Some(_) => wrong += 1,
                    None => missed += 1,
                }
                stranger += usize::from(suggest(voice, saved.iter().filter(|(n, _)| *n != name), threshold).is_some());
            }
        }
        let share = |n: usize| 100.0 * n as f64 / trials as f64;
        println!("{threshold:>9.2}  {:>5.1}%  {:>5.1}%  {:>7.1}%", share(missed), share(wrong), share(stranger));
    }
    Ok(())
}
