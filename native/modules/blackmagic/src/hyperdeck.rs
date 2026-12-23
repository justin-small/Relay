//! A Blackmagic HyperDeck over its Ethernet protocol (#432): TCP port 9993, plain text.
//!
//! Written from Blackmagic's "HyperDeck Ethernet Protocol" (version 1.x) and not yet run against a real recorder: the fake in `tests/` answers the way that
//! document says. On connect the deck sends `500 connection info:` with its model and protocol version. Every reply is a line `<code> <text>`: three-digit
//! codes from 100 are errors, `200 ok` is a plain answer, and a text ending in a colon is followed by `key: value` lines and a blank line. Codes from 500 are
//! unasked notifications (`508 transport info:`, `502 slot info:`, `512 remote info:`).
//!
//! What Relay does with it: asks to be told about transport, slot and remote changes, keeps the transport state (stopped, record, play, the clip and
//! timecode), each slot's disk and the recording time left on it, and the clip list. It can start and stop recording and play. Nothing here ever deletes or
//! formats a disk.

use std::collections::BTreeMap;

use serde_json::{json, Value};

use crate::textlink::{lines, Asked, Flags, Wire};
use crate::timing::mono;

pub const PORT: u16 = 9993;
pub const MAX_CLIPS: usize = 100;
pub const MAX_SLOTS: i64 = 4;
const STATUSES: [&str; 8] = ["preroll", "stopped", "play", "forward", "rewind", "jog", "shuttle", "record"];

/// What an error code means, as a fixed sentence for the page. Never the deck's own text.
pub fn refused(code: i64) -> &'static str {
    match code {
        100 => "The HyperDeck did not understand that.",
        101 => "The HyperDeck does not support that setting.",
        102 => "The HyperDeck refused that value.",
        103 => "The HyperDeck does not support that.",
        104 => "The HyperDeck's disk is full.",
        105 => "There is no disk in the HyperDeck.",
        106 => "The HyperDeck's disk has a problem.",
        107 => "The HyperDeck's timeline is empty.",
        108 => "The HyperDeck had a problem of its own.",
        109 => "That is out of range for this HyperDeck.",
        110 => "The HyperDeck has no video input.",
        111 => "Remote control is turned off on the HyperDeck.",
        120 => "The HyperDeck refused the connection.",
        150 => "The HyperDeck cannot do that in its current state.",
        151 => "The HyperDeck does not support that codec.",
        160 => "The HyperDeck does not support that format.",
        162 => "The HyperDeck's disk is not ready.",
        _ => "The HyperDeck refused that.",
    }
}

fn int(value: Option<&String>, default: i64) -> i64 {
    value.and_then(|v| v.trim().parse::<i64>().ok()).unwrap_or(default)
}

fn truthy(value: &str) -> bool {
    value.trim().eq_ignore_ascii_case("true")
}

fn cut(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// `HH:MM:SS:FF` (or `;` before the frames), else nothing.
fn timecode(value: &str) -> String {
    let v = value.trim();
    let b = v.as_bytes();
    let ok = b.len() == 11 && b.iter().enumerate().all(|(i, c)| if matches!(i, 2 | 5 | 8) { *c == b':' || *c == b';' } else { c.is_ascii_digit() });
    if ok {
        v.to_owned()
    } else {
        String::new()
    }
}

/// `"name start duration"` split from the right into its last two words and the rest (Python's `rsplit(None, 2)`).
fn rsplit_two(s: &str) -> Option<(String, String, String)> {
    let s = s.trim();
    let end = s.len();
    let d_start = s.rfind(char::is_whitespace)? + 1;
    let before = s[..d_start].trim_end();
    let s_start = before.rfind(char::is_whitespace)? + 1;
    let name = before[..s_start].trim_end();
    if name.is_empty() {
        return None;
    }
    Some((name.to_owned(), before[s_start..].to_owned(), s[d_start..end].to_owned()))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slot {
    pub id: i64,
    pub status: String,
    pub volume: String,
    pub seconds_left: i64,
    pub video_format: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Clip {
    pub id: i64,
    pub name: String,
    pub start: String,
    pub duration: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct State {
    pub model: String,
    pub protocol: String,
    pub status: String,
    pub slot: i64,
    pub clip_id: i64,
    pub video_format: String,
    pub looped: bool,
    pub timecode: String,
    pub slots: BTreeMap<i64, Slot>,
    pub clips: Vec<Clip>,
    pub remote_enabled: bool,
    pub remote_override: bool,
    pub notice: String,
}

impl Default for State {
    fn default() -> Self {
        Self { model: String::new(), protocol: String::new(), status: String::new(), slot: 0, clip_id: 0, video_format: String::new(), looped: false, timecode: String::new(), slots: BTreeMap::new(), clips: Vec::new(), remote_enabled: true, remote_override: false, notice: String::new() }
    }
}

type Pending = (i64, String, BTreeMap<String, String>, Vec<String>);

pub struct DeckWire {
    pub state: State,
    pending: Option<Pending>,
    slot_asked: f64,
    transport_asked: f64,
    scale: f64,
    asked: Asked,
}

impl DeckWire {
    pub fn new(scale: f64) -> Self {
        Self { state: State::default(), pending: None, slot_asked: 0.0, transport_asked: 0.0, scale, asked: Asked::default() }
    }

    pub fn current_clip(&self) -> Option<&Clip> {
        self.state.clips.iter().find(|c| c.id == self.state.clip_id)
    }

    fn line(&mut self, line: &str, flags: &mut Flags, out: &mut Vec<String>) -> bool {
        if let Some((code, head, mut fields, mut extra)) = self.pending.take() {
            if line.trim().is_empty() {
                self.message(code, &head, &fields, &extra, flags, out);
                return true;
            }
            if let Some((key, value)) = line.split_once(':') {
                fields.entry(key.trim().to_lowercase()).or_insert_with(|| value.trim().to_owned());
            }
            extra.push(line.trim().to_owned());
            self.pending = Some((code, head, fields, extra));
            return false;
        }
        let text = line.trim();
        if text.is_empty() {
            return false;
        }
        let (code_text, head) = text.split_once(' ').unwrap_or((text, ""));
        if !(code_text.len() == 3 && code_text.bytes().all(|b| b.is_ascii_digit())) {
            return false;
        }
        let code: i64 = code_text.parse().unwrap_or(0);
        if let Some(h) = head.strip_suffix(':') {
            self.pending = Some((code, h.trim().to_lowercase(), BTreeMap::new(), Vec::new()));
            false
        } else {
            self.message(code, &head.trim().to_lowercase(), &BTreeMap::new(), &[], flags, out);
            true
        }
    }

    fn message(&mut self, code: i64, _head: &str, f: &BTreeMap<String, String>, lines: &[String], flags: &mut Flags, out: &mut Vec<String>) {
        let st = &mut self.state;
        let get = |k: &str| f.get(k).map_or("", String::as_str);
        match code {
            500 => {
                st.model = cut(get("model"), 60);
                st.protocol = cut(get("protocol version"), 10);
                flags.connected = true;
                flags.error.clear();
                out.push("notify: remote: true transport: true slot: true\r\ntransport info\r\nslot info: slot id: 1\r\nslot info: slot id: 2\r\nclips get\r\n".to_owned());
                self.slot_asked = mono();
            }
            208 | 508 => {
                let was = st.status.clone();
                if STATUSES.contains(&get("status")) {
                    get("status").clone_into(&mut st.status);
                }
                if was == "record" && st.status != "record" {
                    out.push("clips get\r\n".to_owned()); // a finished recording is a new clip
                }
                st.slot = int(f.get("slot id"), st.slot);
                st.clip_id = int(f.get("clip id"), st.clip_id);
                if f.contains_key("video format") {
                    st.video_format = cut(get("video format"), 30);
                }
                if f.contains_key("loop") {
                    st.looped = truthy(get("loop"));
                }
                let tc = timecode(if f.get("display timecode").is_some_and(|v| !v.is_empty()) { get("display timecode") } else { get("timecode") });
                if !tc.is_empty() {
                    st.timecode = tc;
                }
            }
            202 | 502 => {
                let sid = int(f.get("slot id"), 0);
                if (1..=MAX_SLOTS).contains(&sid) {
                    st.slots.insert(sid, Slot { id: sid, status: cut(get("status"), 20), volume: cut(get("volume name"), 40), seconds_left: int(f.get("recording time"), 0).max(0), video_format: cut(get("video format"), 30) });
                }
            }
            205 => {
                let mut clips = Vec::new();
                for raw in lines {
                    let Some((num, rest)) = raw.split_once(':') else { continue };
                    let num = num.trim();
                    if num.is_empty() || !num.bytes().all(|b| b.is_ascii_digit()) {
                        continue;
                    }
                    if let (Some((name, start, duration)), Ok(id)) = (rsplit_two(rest), num.parse::<i64>()) {
                        clips.push(Clip { id, name: cut(&name, 80), start: cut(&start, 11), duration: cut(&duration, 11) });
                    }
                    if clips.len() >= MAX_CLIPS {
                        break;
                    }
                }
                st.clips = clips;
            }
            212 | 512 => {
                st.remote_enabled = f.get("enabled").is_none_or(|v| truthy(v));
                st.remote_override = truthy(get("override"));
            }
            _ => {}
        }
        // 500, 502, 508 and 512 come unasked; every other code answers the oldest command.
        match code {
            100..=199 => {
                refused(code).clone_into(&mut st.notice);
                self.asked.answer(Some(refused(code)));
            }
            // A ping's "ok" says nothing about the command that was refused before it.
            200..=299 if !self.asked.answer(None) && code == 200 => st.notice.clear(),
            _ => {}
        }
    }
}

impl Wire for DeckWire {
    const NAME: &'static str = "HyperDeck";
    const PING_S: f64 = 10.0;

    fn reset(&mut self) {
        self.state = State::default();
        self.pending = None;
        self.slot_asked = 0.0;
        self.transport_asked = 0.0;
        self.asked = Asked::default();
    }

    fn sent(&mut self, text: &str) {
        for command in text.lines().filter(|l| !l.trim().is_empty()) {
            self.asked.push(command == "ping");
        }
    }

    fn asked(&self) -> &Asked {
        &self.asked
    }

    fn consume(&mut self, buf: &[u8], flags: &mut Flags, out: &mut Vec<String>) -> (usize, bool) {
        let (ls, used) = lines(buf);
        let mut changed = false;
        for l in ls {
            changed |= self.line(&l, flags, out);
        }
        (used, changed)
    }

    fn ping(&mut self, out: &mut Vec<String>) {
        out.push("ping\r\n".to_owned());
    }

    fn tick(&mut self, now: f64, flags: &Flags, out: &mut Vec<String>) {
        if !flags.connected {
            return;
        }
        // The deck announces a slot only when its disk changes; the recording time left moves every minute, so ask.
        let every = (if self.state.status == "record" { 5.0 } else { 30.0 }) * self.scale;
        if now - self.slot_asked >= every && (1..=MAX_SLOTS).contains(&self.state.slot) {
            self.slot_asked = now;
            out.push(format!("slot info: slot id: {}\r\n", self.state.slot));
        }
        // The timecode comes with the transport, which the deck only announces when it changes.
        if matches!(self.state.status.as_str(), "record" | "play") && now - self.transport_asked >= self.scale {
            self.transport_asked = now;
            out.push("transport info\r\n".to_owned());
        }
    }
}

/// The deck as the admin page shows it.
pub fn snapshot(w: &DeckWire) -> Value {
    let st = &w.state;
    let clip = w.current_clip();
    json!({
        "protocol": st.protocol, "status": st.status, "slot": st.slot, "timecode": st.timecode, "video_format": st.video_format, "loop": st.looped,
        "remote_enabled": st.remote_enabled,
        "clip": if st.clip_id != 0 { json!({"id": st.clip_id, "name": clip.map_or("", |c| c.name.as_str())}) } else { Value::Null },
        "slots": st.slots.values().map(|s| json!({"id": s.id, "status": s.status, "volume": s.volume, "seconds_left": s.seconds_left, "video_format": s.video_format})).collect::<Vec<_>>(),
        "clips": st.clips.iter().map(|c| json!({"id": c.id, "name": c.name, "start": c.start, "duration": c.duration})).collect::<Vec<_>>(),
        "notice": st.notice,
    })
}
