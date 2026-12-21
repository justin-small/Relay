//! "Test against my gear" (#936): what a module's bench check is made of. A module opens its own connection to the gear, runs
//! its steps, and hands back the results with, when the operator asked for it, the messages that crossed that connection.
//!
//! A report is meant to be attached to an issue, so nothing in it may name a person, a place or an address. The module renders
//! each message and drops every free-text field as it does; [`scrub`] then takes out addresses and whatever else it is told is
//! secret.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use serde_json::{json, Value};

/// For each direction, the first messages (the handshake) and the latest (what the checks did) are kept, so a desk asked a
/// thousand questions neither pushes its own answers out of the trace nor exhausts memory: 256 KiB at most in all.
const MAX_FRAMES: usize = 150;
const MAX_BYTES: usize = 64 * 1024;
const MAX_FRAME: usize = 4096;
/// What stands in for a name or anything else the operator typed.
pub const TEXT: &str = "<text>";
const ADDRESS: &str = "<address>";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    Sent,
    Heard,
}

pub struct Frame {
    pub ms: u128,
    pub dir: Dir,
    pub bytes: Vec<u8>,
}

#[derive(Default)]
struct Kept {
    first: Vec<Frame>,
    first_bytes: usize,
    latest: VecDeque<Frame>,
    latest_bytes: usize,
}

impl Kept {
    fn push(&mut self, frame: Frame) {
        let size = frame.bytes.len();
        // Once a message has gone to the latest, so do the ones after it: the first stay an unbroken run.
        if self.latest.is_empty() && self.first.len() < MAX_FRAMES && self.first_bytes + size <= MAX_BYTES {
            self.first_bytes += size;
            self.first.push(frame);
            return;
        }
        self.latest_bytes += size;
        self.latest.push_back(frame);
        while self.latest.len() > MAX_FRAMES || self.latest_bytes > MAX_BYTES {
            let Some(old) = self.latest.pop_front() else { break };
            self.latest_bytes -= old.bytes.len();
        }
    }
}

/// Where a bench connection puts what it sends and hears.
pub struct Tap {
    began: Instant,
    /// Sent, then heard.
    kept: Mutex<[Kept; 2]>,
}

impl Tap {
    pub fn new() -> Arc<Self> {
        Arc::new(Self { began: Instant::now(), kept: Mutex::default() })
    }

    pub fn record(&self, dir: Dir, bytes: &[u8]) {
        let bytes: Vec<u8> = bytes.iter().take(MAX_FRAME).copied().collect();
        let ms = self.began.elapsed().as_millis();
        let mut kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        let [sent, heard] = &mut *kept;
        let side = if dir == Dir::Sent { sent } else { heard };
        side.push(Frame { ms, dir, bytes });
    }

    /// Everything kept, oldest first; the tap is left empty.
    pub fn take(&self) -> Vec<Frame> {
        let kept = std::mem::take(&mut *self.kept.lock().unwrap_or_else(PoisonError::into_inner));
        let mut frames: Vec<Frame> = kept.into_iter().flat_map(|k| k.first.into_iter().chain(k.latest)).collect();
        frames.sort_by_key(|f| f.ms);
        frames
    }
}

/// How a step went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Pass,
    Fail,
    /// The gear answered, but not as Relay expects.
    Unexpected,
    /// Only a person looking at the gear can tell.
    Check,
    /// Not something this gear does, or not asked for.
    Skipped,
}

impl Outcome {
    pub const fn word(self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::Fail => "fail",
            Self::Unexpected => "unexpected",
            Self::Check => "check",
            Self::Skipped => "skipped",
        }
    }
}

pub fn step(label: &str, outcome: Outcome, detail: impl Into<String>) -> Value {
    json!({"label": label, "result": outcome.word(), "detail": detail.into()})
}

/// `a.b.c.d`, with or without a port, or a colon-separated IPv6 or hardware address.
fn is_address(word: &str) -> bool {
    // Any part of it: "cp:10.0.0.5" (from "tcp:10.0.0.5") is still an address.
    let v4 = word.split([':', '-']).any(|part| part.parse::<std::net::Ipv4Addr>().is_ok());
    let groups: Vec<&str> = word.split([':', '-']).collect();
    let mac = groups.len() == 6 && groups.iter().all(|g| g.len() == 2 && g.bytes().all(|b| b.is_ascii_hexdigit()));
    v4 || mac || word.parse::<std::net::Ipv6Addr>().is_ok()
}

/// `text` without network addresses and without any of `secrets` (a host name, a desk's name).
pub fn scrub(text: &str, secrets: &[&str]) -> String {
    let mut text = text.to_owned();
    for secret in secrets.iter().filter(|s| s.len() > 1) {
        text = text.replace(secret, TEXT);
    }
    let mut out = String::with_capacity(text.len());
    let part = |c: char| c.is_ascii_hexdigit() || matches!(c, '.' | ':' | '-');
    let mut rest = text.as_str();
    while !rest.is_empty() {
        let end = rest.find(|c| !part(c)).unwrap_or(rest.len());
        let (word, after) = rest.split_at(end);
        let bare = word.trim_end_matches(['.', ':', '-']);
        if is_address(bare) {
            out.push_str(ADDRESS);
            out.push_str(word.strip_prefix(bare).unwrap_or(""));
        } else {
            out.push_str(word);
        }
        let next = after.find(part).unwrap_or(after.len());
        let (between, more) = after.split_at(next);
        out.push_str(between);
        rest = more;
    }
    out
}

/// The trace as the report carries it: one line per message, as `render` reads the bytes, with addresses and `secrets` taken out.
pub fn trace(lines: Vec<(u128, Dir, String)>, secrets: &[&str]) -> Vec<Value> {
    lines.into_iter().map(|(ms, dir, line)| json!({"ms": u64::try_from(ms).unwrap_or(u64::MAX), "dir": if dir == Dir::Sent { "sent" } else { "heard" }, "data": scrub(&line, secrets)})).collect()
}
