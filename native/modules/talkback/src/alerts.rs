//! Keyword alerts (#839): the operator's list of words and phrases, and the decision of when one has been said.
//!
//! A phrase matches whole words only, ignoring case, accents and punctuation. Text is matched while it is still being said, so two things can happen that a
//! match on finished lines would not see:
//!
//! * The newest word may be unfinished (a backend can send "go" and then "ing"), so a match that ends the text so far waits until something follows it or
//!   nothing has for [`SETTLE`].
//! * The finished line repeats what the partial text already said. [`Tracker`] counts what has fired in the line, so the same words never fire twice.
//!
//! A hit that fired from partial text is never taken back, even when the engine then corrects the words; the service marks it `partial`.

use std::collections::BTreeMap;
use std::time::Duration;

use relay_core::text::{squeeze, strip_accents};
use serde_json::{json, Value};

use crate::outward::Action;

pub const MAX_ALERTS: usize = 20;
pub const MAX_PHRASES: usize = 10;
pub const MAX_PHRASE_CHARS: usize = 60;
pub const MAX_NAME_CHARS: usize = 40;
pub const MAX_COOLDOWN_S: i64 = 3600;
pub const DEFAULT_COOLDOWN_S: i64 = 10;
/// The most hits kept.
pub const MAX_HITS: usize = 100;
/// How long a match that ends the partial text waits for the rest of its last word.
pub const SETTLE: Duration = Duration::from_millis(600);

/// One alert as saved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Alert {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub phrases: Vec<String>,
    /// The talkback lanes it listens to; none means every lane.
    pub lanes: Vec<String>,
    /// Seconds after it fires on a lane before it may fire on that lane again.
    pub cooldown_s: i64,
    /// Its hits are told to the rest of Relay (#840). Off unless the operator turns it on: talkback is private.
    pub share: bool,
    /// What Relay does when it fires.
    pub action: Option<Action>,
}

impl Alert {
    pub fn to_value(&self) -> Value {
        json!({"id": self.id, "name": self.name, "enabled": self.enabled, "phrases": self.phrases, "lanes": self.lanes, "cooldown_s": self.cooldown_s,
            "share": self.share, "action": self.action.as_ref().map(Action::to_value)})
    }
}

/// A word of some text: where it is (in characters) and how it is compared.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Word {
    pub start: usize,
    pub end: usize,
    pub key: String,
}

/// The words of `text`: runs of letters and digits (with the marks on them), folded. Everything else separates.
pub fn words(text: &str) -> Vec<Word> {
    let mut out = Vec::new();
    let mut open: Option<(usize, String)> = None;
    // The space on the end closes a last word.
    for (at, c) in text.chars().chain(std::iter::once(' ')).enumerate() {
        let mark = || strip_accents(c.encode_utf8(&mut [0; 4])).is_empty();
        if c.is_alphanumeric() || (open.is_some() && mark()) {
            open.get_or_insert_with(|| (at, String::new())).1.push(c);
        } else if let Some((start, raw)) = open.take() {
            let key: String = strip_accents(&raw.to_lowercase()).chars().filter(|c| c.is_alphanumeric()).collect();
            if !key.is_empty() {
                out.push(Word { start, end: at, key });
            }
        }
    }
    out
}

fn keys(text: &str) -> Vec<String> {
    words(text).into_iter().map(|w| w.key).collect()
}

/// Whether the words of `phrase` are said in `text`, in order and side by side.
pub fn contains(text: &str, phrase: &str) -> bool {
    let (said, wanted) = (keys(text), keys(phrase));
    !wanted.is_empty() && said.windows(wanted.len()).any(|w| w == wanted)
}

/// One line of text, at most `max` characters, with controls and runs of space made one space.
fn tidy(raw: &str, max: usize) -> String {
    let plain: String = raw.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    squeeze(&squeeze(&plain).chars().take(max).collect::<String>())
}

/// A phrase as saved, or `None` when it has no word to listen for.
pub fn clean_phrase(raw: &str) -> Option<String> {
    let phrase = tidy(raw, MAX_PHRASE_CHARS);
    (!words(&phrase).is_empty()).then_some(phrase)
}

fn valid_id(id: &str) -> bool {
    (1..=32).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

/// The alerts of any stored list, cleaned. `lanes` are the talkback lanes there are. One with no phrase is dropped. One whose lanes are all gone is turned off
/// rather than left to listen to every lane.
pub fn clean(raw: Option<&Value>, lanes: &[String]) -> Vec<Alert> {
    let mut out: Vec<Alert> = Vec::new();
    for entry in raw.and_then(Value::as_array).into_iter().flatten() {
        if out.len() == MAX_ALERTS {
            break;
        }
        let mut phrases: Vec<String> = Vec::new();
        for p in entry.get("phrases").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).filter_map(clean_phrase) {
            if phrases.len() < MAX_PHRASES && !phrases.iter().any(|have| keys(have) == keys(&p)) {
                phrases.push(p);
            }
        }
        let Some(first) = phrases.first() else { continue };
        let named = entry.get("name").and_then(Value::as_str).map_or_default(|n| tidy(n, MAX_NAME_CHARS));
        let name = if named.is_empty() { tidy(first, MAX_NAME_CHARS) } else { named };
        let free = |id: &str| !out.iter().any(|a| a.id == id);
        let kept = entry.get("id").and_then(Value::as_str).filter(|id| valid_id(id) && free(id)).map(str::to_owned);
        let id = kept.unwrap_or_else(|| {
            let mut n = out.len() + 1;
            while !free(&format!("alert-{n}")) {
                n += 1;
            }
            format!("alert-{n}")
        });
        let asked: Vec<&str> = entry.get("lanes").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).collect();
        let on: Vec<String> = lanes.iter().filter(|l| asked.contains(&l.as_str())).cloned().collect();
        let orphaned = !asked.is_empty() && on.is_empty();
        let enabled = !orphaned && entry.get("enabled").and_then(Value::as_bool).unwrap_or(true);
        let cooldown_s = entry.get("cooldown_s").and_then(Value::as_i64).filter(|s| (0..=MAX_COOLDOWN_S).contains(s)).unwrap_or(DEFAULT_COOLDOWN_S);
        let share = entry.get("share").and_then(Value::as_bool).unwrap_or(false);
        let action = entry.get("action").and_then(Action::clean);
        out.push(Alert { id, name, enabled, phrases, lanes: on, cooldown_s, share, action });
    }
    out
}

/// An alert as one lane listens for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    pub id: String,
    pub name: String,
    pub cooldown_s: i64,
    pub share: bool,
    pub action: Option<Action>,
    phrases: Vec<Vec<String>>,
}

/// The rules for `lane`: the enabled alerts that listen to it.
pub fn rules(alerts: &[Alert], lane: &str) -> Vec<Rule> {
    alerts
        .iter()
        .filter(|a| a.enabled && (a.lanes.is_empty() || a.lanes.iter().any(|l| l == lane)))
        .map(|a| Rule { id: a.id.clone(), name: a.name.clone(), cooldown_s: a.cooldown_s, share: a.share, action: a.action.clone(), phrases: a.phrases.iter().map(|p| keys(p)).filter(|k| !k.is_empty()).collect() })
        .collect()
}

/// Where a rule's phrases are said in `said`, as `(first word, words)`, in order and not overlapping; the longest phrase wins where two start together.
fn find(rule: &Rule, said: &[Word]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < said.len() {
        let longest = rule.phrases.iter().filter(|p| said.len() - i >= p.len() && p.iter().zip(&said[i..]).all(|(k, w)| *k == w.key)).map(Vec::len).max();
        match longest {
            Some(n) => {
                out.push((i, n));
                i += n;
            }
            None => i += 1,
        }
    }
    out
}

/// The parts of `text` any rule matches, as `[from, to]` character offsets, in order and not overlapping: what a screen highlights.
pub fn marks(rules: &[Rule], text: &str) -> Vec<[usize; 2]> {
    if rules.is_empty() {
        return Vec::new();
    }
    let said = words(text);
    let mut spans: Vec<[usize; 2]> = rules.iter().flat_map(|r| find(r, &said)).map(|(i, n)| [said[i].start, said[i + n - 1].end]).collect();
    spans.sort_unstable();
    let mut out: Vec<[usize; 2]> = Vec::new();
    for [from, to] in spans {
        match out.last_mut() {
            Some(last) if from <= last[1] => last[1] = last[1].max(to),
            _ => out.push([from, to]),
        }
    }
    out
}

/// An alert that fired: which, and the words as they were said.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub alert_id: String,
    pub alert: String,
    pub matched: String,
    pub share: bool,
    pub action: Option<Action>,
}

/// What one lane has fired: in the line being said, and when each alert last did.
#[derive(Debug, Default)]
pub struct Tracker {
    /// Matches of each alert in the partial text that have been dealt with.
    used: BTreeMap<String, usize>,
    /// Matches already dealt with that the *next* finished line will repeat, because the engine cut this line short of them.
    carried: BTreeMap<String, usize>,
    last: BTreeMap<String, f64>,
}

impl Tracker {
    /// Fire the matches `spans` of `rule` that its cooldown allows.
    fn fire(&mut self, rule: &Rule, text: &str, said: &[Word], spans: &[(usize, usize)], now: f64, out: &mut Vec<Found>) {
        for &(i, n) in spans {
            #[allow(clippy::cast_precision_loss, reason = "a cooldown is at most an hour")]
            let cooldown = rule.cooldown_s as f64;
            if self.last.get(&rule.id).is_some_and(|t| now - t < cooldown) {
                continue;
            }
            self.last.insert(rule.id.clone(), now);
            let (from, to) = (said[i].start, said[i + n - 1].end);
            out.push(Found { alert_id: rule.id.clone(), alert: rule.name.clone(), matched: text.chars().skip(from).take(to - from).collect(), share: rule.share, action: rule.action.clone() });
        }
    }

    /// The line so far is `text`. `settled` says nothing has followed it for [`SETTLE`]. Returns what fired, and whether a match is waiting for its last
    /// word to be finished.
    pub fn partial(&mut self, rules: &[Rule], text: &str, settled: bool, now: f64) -> (Vec<Found>, bool) {
        let mut out = Vec::new();
        let mut waiting = false;
        if rules.is_empty() {
            return (out, waiting);
        }
        let said = words(text);
        let unfinished = !settled && said.last().is_some_and(|w| w.end == text.chars().count());
        for rule in rules {
            let spans = find(rule, &said);
            let open = unfinished && spans.last().is_some_and(|(i, n)| i + n == said.len());
            let ready = spans.len() - usize::from(open);
            // A word that grew ("go" into "going") takes its match with it.
            let used = self.used.get(&rule.id).copied().unwrap_or(0).min(spans.len());
            if ready > used {
                self.fire(rule, text, &said, &spans[used..ready], now, &mut out);
            }
            self.used.insert(rule.id.clone(), used.max(ready));
            waiting |= spans.len() > used.max(ready);
        }
        (out, waiting)
    }

    /// The line is finished as `text`; `partial` is what was matched while it was said. Returns what had not fired yet.
    pub fn finish(&mut self, rules: &[Rule], text: &str, partial: &str, now: f64) -> Vec<Found> {
        let mut out = Vec::new();
        let used = std::mem::take(&mut self.used);
        let carried = std::mem::take(&mut self.carried);
        if rules.is_empty() {
            return out;
        }
        let (said, heard) = (words(text), words(partial));
        let cut_short = said.len() < heard.len() && said.iter().zip(&heard).all(|(a, b)| a.key == b.key);
        for rule in rules {
            let spans = find(rule, &said);
            let done = used.get(&rule.id).copied().unwrap_or(0);
            let skip = (done + carried.get(&rule.id).copied().unwrap_or(0)).min(spans.len());
            self.fire(rule, text, &said, &spans[skip..], now, &mut out);
            if cut_short {
                let later = find(rule, &heard).into_iter().take(done).filter(|(i, _)| *i >= said.len()).count();
                if later > 0 {
                    self.carried.insert(rule.id.clone(), later);
                }
            }
        }
        out
    }

    /// A whole line from somewhere else (a panel), while the lane's own line may be half said: that line is left as it was, and the cooldowns are shared.
    pub fn aside(&mut self, rules: &[Rule], text: &str, now: f64) -> Vec<Found> {
        let (used, carried) = (std::mem::take(&mut self.used), std::mem::take(&mut self.carried));
        let out = self.finish(rules, text, "", now);
        (self.used, self.carried) = (used, carried);
        out
    }

    /// The line was dropped, or a new session begins. Cooldowns stay.
    pub fn reset(&mut self) {
        self.used.clear();
        self.carried.clear();
    }

    /// The front of the partial text was cut off (it grew too long): what was dealt with there no longer counts.
    pub fn cut(&mut self, rules: &[Rule], before: &str, after: &str) {
        let (before, after) = (words(before), words(after));
        for rule in rules {
            let gone = find(rule, &before).len().saturating_sub(find(rule, &after).len());
            if let Some(n) = self.used.get_mut(&rule.id) {
                *n = n.saturating_sub(gone);
            }
        }
    }
}
