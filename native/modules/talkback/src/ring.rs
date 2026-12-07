//! The ring of finished lines, each with an id that only goes up, and the catch-up a reconnecting client asks for ("everything since line N").
//!
//! Ids start at 1 and are never reused while the server runs. They restart from 1 when the server does, so the service pairs them with an epoch (see
//! `Service::epoch`): a client that sends the epoch it last saw is told when it changed (`Catchup::reset`) and starts over instead of trusting its old ids.

use std::collections::VecDeque;

use serde_json::{json, Value};

/// What a reconnect missed.
#[derive(Clone, Debug, PartialEq)]
pub struct Catchup {
    /// The lines after the id asked for, oldest first, each once. After a reset, every line the ring holds.
    pub lines: Vec<Value>,
    /// How many lines after the id asked for have left the ring, so the client cannot be given them.
    pub lost: u64,
    /// The ids the client holds are not this server's (it restarted, or the id is ahead of anything said): drop them and use `lines` as the whole story.
    pub reset: bool,
}

#[derive(Debug)]
pub struct Ring {
    lines: VecDeque<Value>,
    cap: usize,
    last: u64,
}

impl Ring {
    pub fn new(cap: usize) -> Self {
        Self { lines: VecDeque::new(), cap: cap.max(1), last: 0 }
    }

    /// The id of the newest line ever kept (0 before the first).
    pub fn last(&self) -> u64 {
        self.last
    }

    /// Keep a line and give it the next id. The oldest line goes when the ring is full.
    pub fn push(&mut self, ts: f64, text: &str) -> Value {
        self.push_with(ts, text, &Value::Null)
    }

    /// [`Ring::push`], and the fields of `extra` (an object; anything else adds nothing) go on the line too: which lane said it.
    pub fn push_with(&mut self, ts: f64, text: &str, extra: &Value) -> Value {
        self.last += 1;
        let mut line = json!({"seq": self.last, "id": self.last, "ts": ts, "text": text});
        if let (Some(l), Some(x)) = (line.as_object_mut(), extra.as_object()) {
            for (k, v) in x.iter().filter(|(k, _)| !matches!(k.as_str(), "seq" | "id" | "ts" | "text")) {
                l.insert(k.clone(), v.clone());
            }
        }
        if self.lines.len() == self.cap {
            self.lines.pop_front();
        }
        self.lines.push_back(line.clone());
        line
    }

    /// Let `f` change each kept line in place (who said it); it answers whether it did. Returns the lines it changed, as they are now, oldest first. A line
    /// keeps its id, place and text whatever `f` does, so a relabel never loses or repeats one.
    pub fn amend(&mut self, mut f: impl FnMut(&mut Value) -> bool) -> Vec<Value> {
        let mut changed = Vec::new();
        for line in &mut self.lines {
            let (id, seq, text) = (line["id"].clone(), line["seq"].clone(), line["text"].clone());
            if f(line) {
                line["id"] = id;
                line["seq"] = seq;
                line["text"] = text;
                changed.push(line.clone());
            }
        }
        changed
    }

    /// The newest `limit` lines (at least one, at most the ring), oldest first.
    pub fn recent(&self, limit: usize) -> Vec<Value> {
        let n = limit.clamp(1, self.cap);
        self.lines.iter().skip(self.lines.len().saturating_sub(n)).cloned().collect()
    }

    /// What was said after line `since`. `since` of 0 is "from the start". `epoch_changed` is the caller's word that the client's epoch is not ours.
    pub fn since(&self, since: u64, epoch_changed: bool) -> Catchup {
        if epoch_changed || since > self.last {
            return Catchup { lines: self.lines.iter().cloned().collect(), lost: 0, reset: true };
        }
        let lines: Vec<Value> = self.lines.iter().filter(|l| l["seq"].as_u64().is_some_and(|s| s > since)).cloned().collect();
        let first_kept = self.lines.front().and_then(|l| l["seq"].as_u64()).unwrap_or(0); // an empty ring has lost nothing: it only ever holds no lines before the first is said
        Catchup { lines, lost: first_kept.saturating_sub(since + 1), reset: false }
    }
}
