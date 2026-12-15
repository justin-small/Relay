//! Signal flow (#821): one graph of cables, routes and what modules know, and the walk along it from any point. No database and no
//! network: the server fills a [`Graph`] and [`Graph::walk`] answers with the tree upstream or downstream.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Value};

/// The most hops one walk draws, so a large matrix cannot answer without end.
pub const MAX_HOPS: usize = 500;
/// The deepest a path goes.
pub const MAX_DEPTH: usize = 64;

/// What a point is, which decides what to say where nothing more is known.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Side {
    /// Takes a signal in (an input connector, a route destination): something should feed it.
    Takes,
    /// Gives a signal out (an output connector, a route source): it should go somewhere.
    Gives,
    /// Either, or a point that is complete by itself (a microphone in a patch list).
    #[default]
    Unknown,
}

#[derive(Clone, Debug, Default)]
pub struct Node {
    pub name: String,
    pub device: String,
    pub side: Side,
    /// A connector, so a missing link is a missing cable; otherwise a missing route.
    pub connector: bool,
}

/// The states that say a hop passes no signal now.
pub const FAULTS: [&str; 3] = ["muted", "offline", "broken"];

/// One hop, from where the signal is to where it goes.
#[derive(Clone, Debug, Default)]
pub struct Edge {
    pub from: String,
    pub to: String,
    /// Where the knowledge came from ("operator", "reported by gear", "patch list").
    pub by: String,
    /// `"ok"`, `"differs"` (two things Relay knows disagree), `"unknown"` (asked for, and nothing can confirm it) or one of [`FAULTS`].
    pub state: String,
    pub why: String,
    /// A cable whose direction nothing says: it is followed both ways.
    pub either: bool,
}

#[derive(Default)]
pub struct Graph {
    nodes: BTreeMap<String, Node>,
    edges: Vec<Edge>,
}

struct Walk<'a> {
    graph: &'a Graph,
    up: bool,
    next: BTreeMap<&'a str, Vec<(usize, &'a str)>>,
    path: Vec<&'a str>,
    drawn: BTreeSet<&'a str>,
    left: usize,
}

impl Graph {
    /// Add a point; the first one said under an id stands.
    pub fn node(&mut self, id: &str, node: Node) {
        self.nodes.entry(id.to_owned()).or_insert(node);
    }

    /// Add a hop between two points already added. One naming an unknown point, or itself, is dropped, and so is a repeat.
    /// A fault wins over a plain `"ok"` for the same two points: a route the gear has is no good news where its channel is muted.
    pub fn edge(&mut self, edge: Edge) {
        let known = self.nodes.contains_key(&edge.from) && self.nodes.contains_key(&edge.to);
        let same = |e: &Edge| e.from == edge.from && e.to == edge.to;
        let fault = |e: &Edge| FAULTS.contains(&e.state.as_str());
        if !known || (edge.state == "ok" && self.edges.iter().any(|e| same(e) && fault(e))) {
            return;
        }
        if fault(&edge) {
            self.edges.retain(|e| !(same(e) && e.state == "ok"));
        }
        if edge.from != edge.to &&!self.edges.iter().any(|e| e.from == edge.from && e.to == edge.to && e.by == edge.by) {
            self.edges.push(edge);
        }
    }

    /// Every point, by device and then name.
    pub fn points(&self) -> Vec<Value> {
        let mut out: Vec<(&Node, &String)> = self.nodes.iter().map(|(id, n)| (n, id)).collect();
        out.sort_by(|a, b| (&a.0.device, &a.0.name, a.1).cmp(&(&b.0.device, &b.0.name, b.1)));
        out.into_iter().map(|(n, id)| json!({"id": id, "name": n.name, "device": n.device})).collect()
    }

    /// The tree from `start` against the signal (`up`) or with it: `{"id", "name", "device", "end", "note", "links": [{"by", "state", "why", "node"}]}`.
    /// `end` is `""`, `"loop"` (already on this path), `"shown"` (drawn elsewhere in the tree), `"more"` (too much to draw) or `"gap"` (nothing known
    /// beyond a point that should have something, with the sentence in `note`). `None` when there is no such point.
    pub fn walk(&self, start: &str, up: bool) -> Option<Value> {
        let (start, _) = self.nodes.get_key_value(start)?;
        let mut next: BTreeMap<&str, Vec<(usize, &str)>> = BTreeMap::new();
        for (i, e) in self.edges.iter().enumerate() {
            let (from, to) = if up { (&e.to, &e.from) } else { (&e.from, &e.to) };
            next.entry(from).or_default().push((i, to));
            if e.either {
                next.entry(to).or_default().push((i, from));
            }
        }
        Some(Walk { graph: self, up, next, path: Vec::new(), drawn: BTreeSet::new(), left: MAX_HOPS }.visit(start, None))
    }
}

impl<'a> Walk<'a> {
    fn visit(&mut self, id: &'a str, came: Option<usize>) -> Value {
        let node = self.graph.nodes.get(id).cloned().unwrap_or_default();
        // A cable followed both ways must not be walked straight back.
        let onward: Vec<(usize, &'a str)> = self.next.get(id).map_or_default(|v| v.iter().copied().filter(|(i, _)| Some(*i) != came).collect());
        let (mut end, mut note, mut links) = ("", "", Vec::new());
        if self.path.contains(&id) {
            (end, note) = ("loop", "The signal comes back here: this is a loop.");
        } else if onward.is_empty() {
            let wants = if self.up { Side::Takes } else { Side::Gives };
            if node.side == wants || (came.is_none() && node.side == Side::Unknown && node.connector) {
                end = "gap";
                note = match (self.up, node.connector) {
                    (true, true) => "No cable is recorded into this connector.",
                    (true, false) => "Nothing Relay knows feeds this.",
                    (false, true) => "No cable is recorded out of this connector.",
                    (false, false) => "Relay knows nothing that takes this.",
                };
            } else if node.connector {
                end = "gap";
                note = if self.up { "Relay does not know what feeds this inside the device." } else { "Relay does not know where this goes inside the device." };
            }
        } else if self.drawn.contains(id) {
            (end, note) = ("shown", "Shown above.");
        } else if self.path.len() >= MAX_DEPTH {
            (end, note) = ("more", "The path goes on further than Relay draws.");
        } else {
            self.drawn.insert(id);
            self.path.push(id);
            for (i, to) in onward {
                if self.left == 0 {
                    (end, note) = ("more", "There is more than Relay draws at once.");
                    break;
                }
                self.left -= 1;
                let e = &self.graph.edges[i];
                let (by, state, why) = (e.by.clone(), e.state.clone(), e.why.clone());
                links.push(json!({"by": by, "state": state, "why": why, "node": self.visit(to, Some(i))}));
            }
            self.path.pop();
        }
        json!({"id": id, "name": node.name, "device": node.device, "end": end, "note": note, "links": links})
    }
}
