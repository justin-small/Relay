//! A Blackmagic Videohub or Smart Videohub over its Ethernet protocol (#433): TCP port 9990, plain text.
//!
//! Written from Blackmagic's "Videohub Ethernet Protocol" (version 2.x). Reading was checked on 2026-11-17 against the router inside an ATEM 2 M/E
//! Constellation HD (protocol 2.7, 45 x 16): the prelude, labels, routing, locks and ping all parsed. Writes (route, labels, locks) have only run against the
//! fake in `tests/`. On connect the router sends everything it knows as blocks, each a heading line ending in a colon, lines of content, and a blank line:
//! `PROTOCOL PREAMBLE:`, `VIDEOHUB DEVICE:` (model, unique id, how many inputs and outputs), `INPUT LABELS:`, `OUTPUT LABELS:`, `VIDEO OUTPUT LOCKS:`,
//! `VIDEO OUTPUT ROUTING:` and last `END PRELUDE:`. After that it sends a block again whenever something changes. A command is the same shape
//! (`VIDEO OUTPUT ROUTING:` then `<output> <input>` lines, all from zero); the router answers `ACK` or `NAK`.
//!
//! A lock is `O` (held by this connection), `L` (held by another control surface) or `U` (free). Relay never forces another surface's lock open, and it does
//! not send a change for an output another surface holds. A lock Relay takes is the router's to release when the connection closes.

use std::collections::BTreeMap;

use serde_json::{json, Value};

use crate::settings::{clean_label, LABEL_MAX, MAX_PORTS};
use crate::textlink::{lines, Asked, Flags, Wire};

pub const PORT: u16 = 9990;
/// Why the router refused a command, as a fixed sentence for the page.
pub const REFUSED: &str = "The Videohub refused that.";

fn int(value: &str, default: i64) -> i64 {
    value.trim().parse::<i64>().unwrap_or(default)
}

fn cut(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct State {
    pub version: String,
    pub model: String,
    pub uid: String,
    pub present: bool,
    pub inputs: i64,
    pub outputs: i64,
    pub input_labels: BTreeMap<i64, String>,
    pub output_labels: BTreeMap<i64, String>,
    pub routing: BTreeMap<i64, i64>,
    pub locks: BTreeMap<i64, String>,
    pub ready: bool,
    pub notice: String,
}

impl Default for State {
    fn default() -> Self {
        Self { version: String::new(), model: String::new(), uid: String::new(), present: true, inputs: 0, outputs: 0, input_labels: BTreeMap::new(), output_labels: BTreeMap::new(), routing: BTreeMap::new(), locks: BTreeMap::new(), ready: false, notice: String::new() }
    }
}

pub struct HubWire {
    pub state: State,
    block: Option<(String, Vec<String>)>,
    /// What each ACK or NAK answers, oldest first.
    asked: Asked,
}

impl Default for HubWire {
    fn default() -> Self {
        Self::new()
    }
}

impl HubWire {
    pub fn new() -> Self {
        Self { state: State::default(), block: None, asked: Asked::default() }
    }

    /// False for an output another control surface holds.
    pub fn can_route(&self, output: i64) -> bool {
        self.state.locks.get(&output).map_or("U", String::as_str) != "L"
    }

    fn line(&mut self, line: &str, flags: &mut Flags) -> bool {
        let Some((head, mut rows)) = self.block.take() else {
            let head = line.trim();
            if !head.is_empty() {
                self.block = Some((head.to_owned(), Vec::new()));
            }
            return false;
        };
        if line.trim().is_empty() {
            self.apply(&head, &rows, flags);
            return true;
        }
        rows.push(line.trim().to_owned());
        self.block = Some((head, rows));
        false
    }

    fn pairs(rows: &[String]) -> Vec<(i64, String)> {
        rows.iter()
            .filter_map(|row| {
                let (first, rest) = row.split_once(' ').unwrap_or((row.as_str(), ""));
                let n = first.trim().parse::<i64>().ok()?;
                (0..MAX_PORTS).contains(&n).then(|| (n, rest.trim().to_owned()))
            })
            .collect()
    }

    fn apply(&mut self, head: &str, rows: &[String], flags: &mut Flags) {
        let st = &mut self.state;
        let name = head.trim_end_matches(':').trim().to_uppercase();
        match name.as_str() {
            "ACK" | "NAK" => {
                let refused = (name == "NAK").then_some(REFUSED);
                // A ping's answer says nothing about the command that was refused before it.
                if !self.asked.answer(refused) || refused.is_some() {
                    refused.unwrap_or_default().clone_into(&mut st.notice);
                }
            }
            "PROTOCOL PREAMBLE" => {
                for row in rows {
                    if let Some((k, v)) = row.split_once(':') {
                        if k.trim().eq_ignore_ascii_case("version") {
                            st.version = cut(v.trim(), 10);
                        }
                    }
                }
            }
            "VIDEOHUB DEVICE" => {
                for row in rows {
                    let (k, v) = row.split_once(':').unwrap_or((row.as_str(), ""));
                    let (k, v) = (k.trim().to_lowercase(), v.trim());
                    match k.as_str() {
                        "model name" => st.model = cut(v, 60),
                        "unique id" => st.uid = cut(v, 40).to_lowercase(),
                        "device present" => st.present = !v.eq_ignore_ascii_case("false"),
                        "video inputs" => st.inputs = int(v, 0).clamp(0, MAX_PORTS),
                        "video outputs" => st.outputs = int(v, 0).clamp(0, MAX_PORTS),
                        _ => {}
                    }
                }
            }
            "INPUT LABELS" => {
                for (n, label) in Self::pairs(rows) {
                    st.input_labels.insert(n, cut(&label, LABEL_MAX));
                }
            }
            "OUTPUT LABELS" => {
                for (n, label) in Self::pairs(rows) {
                    st.output_labels.insert(n, cut(&label, LABEL_MAX));
                }
            }
            "VIDEO OUTPUT ROUTING" => {
                for (n, src) in Self::pairs(rows) {
                    let s = int(&src, -1);
                    if (0..MAX_PORTS).contains(&s) {
                        st.routing.insert(n, s);
                    }
                }
            }
            "VIDEO OUTPUT LOCKS" => {
                for (n, mode) in Self::pairs(rows) {
                    if matches!(mode.as_str(), "O" | "L" | "U") {
                        st.locks.insert(n, mode);
                    }
                }
            }
            "END PRELUDE" => {
                st.ready = true;
                flags.connected = true;
                flags.error.clear();
            }
            _ => {}
        }
    }
}

impl Wire for HubWire {
    const NAME: &'static str = "Videohub";
    const PING_S: f64 = 10.0;

    fn reset(&mut self) {
        self.state = State::default();
        self.block = None;
        self.asked = Asked::default();
    }

    fn consume(&mut self, buf: &[u8], flags: &mut Flags, _out: &mut Vec<String>) -> (usize, bool) {
        let (ls, used) = lines(buf);
        let mut changed = false;
        for l in ls {
            changed |= self.line(&l, flags);
        }
        (used, changed)
    }

    fn ping(&mut self, out: &mut Vec<String>) {
        out.push("PING:\n\n".to_owned());
    }

    fn sent(&mut self, text: &str) {
        self.asked.push(text.starts_with("PING:"));
    }

    fn asked(&self) -> &Asked {
        &self.asked
    }
}

// ------------------------------------------------------------------------------------------------------------------------ commands
/// A routing block: `(output -> input)` changes, locked outputs and numbers out of range already left out.
pub fn route_text(pairs: &BTreeMap<i64, i64>) -> Option<String> {
    if pairs.is_empty() {
        return None;
    }
    Some(format!("VIDEO OUTPUT ROUTING:\n{}\n", pairs.iter().map(|(o, i)| format!("{o} {i}\n")).collect::<String>()))
}

pub fn labels_text(kind: &str, labels: &BTreeMap<i64, String>) -> Option<String> {
    if labels.is_empty() {
        return None;
    }
    let head = if kind == "input" { "INPUT LABELS:" } else { "OUTPUT LABELS:" };
    Some(format!("{head}\n{}\n", labels.iter().map(|(n, t)| format!("{n} {}\n", clean_label(&json!(t)))).collect::<String>()))
}

pub fn lock_text(output: i64, take: bool) -> String {
    format!("VIDEO OUTPUT LOCKS:\n{output} {}\n\n", if take { 'O' } else { 'U' })
}

/// The router as the admin page shows it.
pub fn snapshot(w: &HubWire) -> Value {
    let st = &w.state;
    json!({
        "version": st.version, "notice": st.notice, "present": st.present,
        "inputs": (0..st.inputs).map(|n| json!({"n": n, "label": st.input_labels.get(&n).map_or("", String::as_str)})).collect::<Vec<_>>(),
        "outputs": (0..st.outputs).map(|n| json!({"n": n, "label": st.output_labels.get(&n).map_or("", String::as_str), "input": st.routing.get(&n), "lock": st.locks.get(&n).map_or("U", String::as_str)})).collect::<Vec<_>>(),
    })
}
