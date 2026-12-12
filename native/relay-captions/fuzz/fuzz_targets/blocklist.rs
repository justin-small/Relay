#![no_main]
//! The blocklist's streaming match (`redact.rs`), for any terms and any way the captions arrive in pieces: it never panics, and a
//! term that is one plain word is never on screen as a whole word, in the stream or in one pass.
//!
//! Input: terms (one per line), a NUL, the speech, a NUL, then the cut sizes (one byte each).

use libfuzzer_sys::fuzz_target;
use relay_captions::redact::Redactor;
use relay_core::hub::Redact;

/// Words as the matcher sees them: the underscore joins (Python's `\w`), so "P_" is not the word "P".
fn words(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(|c: char| !(c.is_alphanumeric() || c == '_')).filter(|w| !w.is_empty()).map(str::to_lowercase)
}

/// An apostrophe after a letter or digit carries a word on ("don't"), so the stream does not treat what follows it as a new word.
/// Such words are skipped, going by what was said: a removal can change what is in front of the apostrophe on screen.
fn inside_word(text: &str, word: &str) -> bool {
    let folded = text.to_lowercase();
    folded.match_indices(word).any(|(i, _)| folded[..i].strip_suffix(['\'', '\u{2019}']).is_some_and(|head| head.ends_with(char::is_alphanumeric)))
}

fuzz_target!(|data: &[u8]| {
    let mut parts = data.splitn(3, |b| *b == 0);
    let terms: Vec<String> = String::from_utf8_lossy(parts.next().unwrap_or_default()).lines().map(str::to_owned).collect();
    let speech = String::from_utf8_lossy(parts.next().unwrap_or_default()).into_owned();
    let cuts = parts.next().unwrap_or_default();

    let mut redactor = Redactor::new(&terms);
    let mut shown = String::new();
    let (mut rest, mut i) = (speech.as_str(), 0);
    while !rest.is_empty() {
        let want = 1 + cuts.get(i).copied().unwrap_or(7) as usize % 9;
        i += 1;
        let mut end = want.min(rest.len());
        while !rest.is_char_boundary(end) {
            end += 1;
        }
        let (head, tail) = rest.split_at(end);
        shown.push_str(&redactor.feed(head));
        rest = tail;
    }
    shown.push_str(&redactor.flush());
    let whole = redactor.whole(&speech);

    let plain: Vec<String> = terms.iter().map(|t| t.trim().to_lowercase()).filter(|t| !t.is_empty() && t.chars().all(|c| c.is_ascii_alphanumeric())).collect();
    for output in [&shown, &whole] {
        for w in words(output) {
            assert!(!plain.contains(&w) || inside_word(&speech, &w), "{w:?} was banned and is on screen: {output:?}");
        }
    }
});
