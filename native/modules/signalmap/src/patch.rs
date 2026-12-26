//! The patch list (`patch.py`): reads a pasted patch list and joins it with the live Dante routing. No network and no database.
//!
//! A patch row is CH, NAME, PORT, SOCKET, UPSTREAM (the columns a stage plot or a console patch sheet has). [`join`] finds each row's Dante transmit channel by
//! its name and says what the live routing does with it, so a row whose channel nobody receives, or whose subscription cannot resolve, stands out.

use std::collections::{BTreeMap, BTreeSet};

use relay_core::text::{fold, squeeze};
use serde_json::{json, Map, Value};

pub const COLUMNS: [&str; 5] = ["ch", "name", "port", "socket", "upstream"];
pub const MAX_ROWS: usize = 512;
pub const MAX_CELL: usize = 80;
pub const MAX_TEXT: usize = 100_000;

fn head(c: &str) -> Option<&'static str> {
    Some(match c {
        "ch" | "channel" | "chan" | "no" | "#" => "ch",
        "name" | "source" => "name",
        "port" | "input" => "port",
        "socket" => "socket",
        "upstream" | "from" => "upstream",
        _ => return None,
    })
}

/// Python's `str.strip()`: Unicode white space, and the four separators `\x1c`..`\x1f` Rust's `trim` leaves.
pub fn strip(text: &str) -> &str {
    text.trim_matches(|c: char| c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c))
}

/// Python's `str.splitlines()`: lines end at `\n`, `\r`, `\r\n` and the other separators Python knows.
fn lines_of(raw: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut chars = raw.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        if matches!(c, '\n' | '\r' | '\u{b}' | '\u{c}' | '\u{1c}' | '\u{1d}' | '\u{1e}' | '\u{85}' | '\u{2028}' | '\u{2029}') {
            out.push(&raw[start..i]);
            let mut end = i + c.len_utf8();
            if c == '\r' && chars.peek().is_some_and(|(_, n)| *n == '\n') {
                end += 1;
                chars.next();
            }
            start = end;
        }
    }
    if start < raw.len() {
        out.push(&raw[start..]);
    }
    out
}

fn split(line: &str) -> Vec<String> {
    for sep in ['\t', '|', ','] {
        if line.contains(sep) {
            return line.split(sep).map(|c| strip(c).to_owned()).collect();
        }
    }
    vec![strip(line).to_owned()]
}

/// `(rows, problems)`. A header line naming the columns is used when present; otherwise the order is CH, NAME, PORT, SOCKET, UPSTREAM. Blank lines are
/// skipped. A line without a name is reported, not guessed.
pub fn parse(raw: &str) -> (Vec<Value>, Vec<String>) {
    let mut rows = Vec::new();
    let mut problems = Vec::new();
    let mut order: Vec<&'static str> = COLUMNS.to_vec();
    let mut lines: Vec<&str> = lines_of(raw).into_iter().filter(|l| !strip(l).is_empty()).collect();
    if let Some(first) = lines.first() {
        let cells: Vec<String> = split(first).iter().map(|c| fold(c)).collect();
        if cells.iter().any(|c| c == "name") && cells.iter().all(|c| c.is_empty() || head(c).is_some()) {
            order = cells.iter().map(|c| head(c).unwrap_or("")).collect();
            lines.remove(0);
        }
    }
    for (n, line) in lines.iter().enumerate() {
        if rows.len() >= MAX_ROWS {
            problems.push(format!("Only the first {MAX_ROWS} rows are kept."));
            break;
        }
        let mut row: BTreeMap<&str, String> = COLUMNS.iter().map(|c| (*c, String::new())).collect();
        for (key, cell) in order.iter().zip(split(line)) {
            if !key.is_empty() {
                row.insert(key, squeeze(&cell).chars().take(MAX_CELL).collect());
            }
        }
        if row["name"].is_empty() {
            problems.push(format!("Line {} has no name: {}", n + 1, strip(line).chars().take(40).collect::<String>()));
            continue;
        }
        rows.push(Value::Object(COLUMNS.iter().map(|c| ((*c).to_owned(), json!(row[c]))).collect()));
    }
    (rows, problems)
}

fn text_of<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}

fn list<'a>(v: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> {
    v.get(key).and_then(Value::as_array).into_iter().flatten()
}

/// Every transmit channel as `(channel, channel@device, device)`, in device order.
fn transmits(devices: &[Value]) -> impl Iterator<Item = (&str, String, &Value)> {
    devices.iter().flat_map(|d| list(d, "transmit").filter_map(Value::as_str).map(move |c| (c, format!("{c}@{}", text_of(d, "name")), d)))
}

/// Each transmit channel under the folded form of its name and of `name@device`, so a row is looked up rather than searched
/// for: `[(channel@device, device)]`.
fn candidates(devices: &[Value]) -> BTreeMap<String, Vec<(String, &Value)>> {
    let mut out: BTreeMap<String, Vec<(String, &Value)>> = BTreeMap::new();
    for (c, full, d) in transmits(devices) {
        let (short, long) = (fold(c), fold(&full));
        if !short.is_empty() && short != long {
            out.entry(short).or_default().push((full.clone(), d));
        }
        out.entry(long).or_default().push((full, d));
    }
    out
}

/// The patch text for a desk whose show file Relay read (`patch.audio_mixers`): one tab-separated line per named input channel, PORT the kind of source and
/// its port, SOCKET its socket number, UPSTREAM the desk's own label.
pub fn from_desk(desk: &Value) -> String {
    let mut lines = vec!["CH\tName\tPort\tSocket\tUpstream".to_owned()];
    for r in list(desk, "inputs") {
        let s = r.get("source").filter(|s| s.is_object()).cloned().unwrap_or(Value::Null);
        let named = match r.get("named") {
            Some(Value::Bool(b)) => *b,
            Some(Value::Null) | None => false,
            Some(Value::Number(n)) => n.as_f64() != Some(0.0),
            Some(Value::String(t)) => !t.is_empty(),
            Some(_) => true,
        };
        let name = display(r.get("name"));
        if !named || name.is_empty() {
            continue;
        }
        let kind = text_of(&s, "kind").replace('_', " ");
        let port = match s.get("port") {
            Some(Value::Null | Value::Bool(false)) | None => String::new(),
            Some(Value::Number(n)) if n.as_f64() == Some(0.0) => String::new(),
            Some(p) => display(Some(p)),
        };
        let port = [kind, port].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" ");
        let socket = match s.get("socket") {
            Some(Value::Null | Value::Bool(false)) | None => String::new(),
            Some(Value::Number(n)) if n.as_f64() == Some(0.0) => String::new(),
            Some(x) => display(Some(x)),
        };
        let cells = [display(r.get("channel")), name, port, socket, text_of(&s, "label").to_owned()];
        lines.push(cells.iter().map(|c| squeeze(c)).collect::<Vec<_>>().join("\t"));
    }
    lines.join("\n") + "\n"
}

/// A cell as Python's `str(x)` or `x or ""` gave it.
fn display(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
    }
}

/// Which switch port each Dante device is plugged into, by the device's Dante name, from UniFi's map list (`gear.unifi`): `{"switch", "port", "label", "speed"}`.
/// A device UniFi does not see wired is left out.
pub fn switch_ports(devices: &[Value], unifi: Option<&[Value]>) -> BTreeMap<String, Value> {
    let Some(unifi) = unifi.filter(|u| !u.is_empty()) else { return BTreeMap::new() };
    let gear: BTreeMap<&str, &Value> = unifi
        .iter()
        .filter(|g| matches!(text_of(g, "kind"), "switch" | "gateway") || g.get("ports").is_some_and(|p| p.as_array().is_some_and(|a| !a.is_empty())))
        .filter_map(|g| Some((g.get("mac")?.as_str()?, g)))
        .collect();
    // An address two entries claim on different ports (a replaced box and the one before it) says nothing about which port it is.
    let mut by_ip: BTreeMap<&str, Option<&Value>> = BTreeMap::new();
    for g in unifi.iter().filter(|g| !text_of(g, "ip").is_empty() && !text_of(g, "uplink_mac").is_empty() && g.get("uplink_port").is_some_and(|p| !p.is_null())) {
        let port = |v: &Value| (v["uplink_mac"].clone(), v["uplink_port"].clone());
        by_ip.entry(text_of(g, "ip")).and_modify(|have| *have = have.filter(|h| port(h) == port(g))).or_insert(Some(g));
    }
    let mut out = BTreeMap::new();
    for d in devices {
        let c = list(d, "ips").filter_map(Value::as_str).find_map(|ip| by_ip.get(ip).copied().flatten());
        let sw = c.and_then(|c| gear.get(text_of(c, "uplink_mac")).copied());
        if let (Some(c), Some(sw)) = (c, sw) {
            let label = match text_of(c, "port_name") {
                "" => list(sw, "ports").find(|p| p.get("port") == c.get("uplink_port")).map_or("", |p| text_of(p, "name")).to_owned(),
                given => given.to_owned(),
            };
            out.insert(text_of(d, "name").to_owned(), json!({"switch": sw["name"], "port": c["uplink_port"], "label": label, "speed": c.get("speed").cloned().unwrap_or(Value::Null)}));
        }
    }
    out
}

/// Each row with `live`: `{"state", "source", "receivers", "why"}` where state is one of `unknown` (Dante is off or not scanned yet), `missing` (no such
/// transmit channel), `offline` (its device does not answer), `unsubscribed` (nobody receives it), `broken` (a receive channel names it but cannot find it),
/// `ambiguous` (more than one channel has the name; `candidates` says which, and on which device) or `ok`. Also `unpatched`: transmit channels no row names.
pub fn join(rows: &[Value], devices: Option<&[Value]>, net: &BTreeMap<String, Value>, local: &BTreeSet<String>) -> Value {
    let Some(devices) = devices else {
        let unknown: Vec<Value> = rows.iter().map(|r| with_live(r, json!({"state": "unknown", "source": "", "receivers": [], "why": "Dante is off or has not looked yet."}))).collect();
        return json!({"rows": unknown, "unpatched": [], "counts": {"unknown": rows.len()}});
    };
    let mut out = Vec::new();
    let mut used = BTreeSet::new();
    let channels = candidates(devices);
    let mut listeners: BTreeMap<String, Vec<(&Value, &Value)>> = BTreeMap::new();
    for d in devices {
        for s in list(d, "subscriptions").filter(|s| text_of(s, "status") != "none") {
            let source = fold(text_of(s, "source"));
            if !source.is_empty() {
                listeners.entry(source).or_default().push((d, s));
            }
        }
    }
    let receivers = |source: &str| -> Vec<Value> {
        listeners
            .get(&fold(source))
            .into_iter()
            .flatten()
            .map(|(d, s)| json!({"device": d["name"], "channel": s["channel"], "status": s["status"], "relay": list(d, "ips").filter_map(Value::as_str).any(|ip| local.contains(ip))}))
            .collect()
    };
    for r in rows {
        let found = channels.get(&fold(text_of(r, "name"))).map_or(&[][..], Vec::as_slice);
        used.extend(found.iter().map(|(s, _)| s.clone()));
        let live = if found.len() > 1 {
            // Which one the desk means cannot be told from the name, so none is chosen and none is called received.
            let candidates: Vec<Value> = found
                .iter()
                .map(|(source, d)| {
                    let name = text_of(d, "name");
                    json!({"source": source, "device": name, "ips": list(d, "ips").collect::<Vec<_>>(), "model": text_of(d, "model"), "reachable": d.get("reachable").cloned().unwrap_or(Value::Null),
                           "missed": d.get("missed").and_then(Value::as_u64).unwrap_or(0) > 0, "via": net.get(name).cloned().unwrap_or(Value::Null), "receivers": receivers(source)})
                })
                .collect();
            let why = format!("{} Dante channels have this name. Write it as {} in the patch list to say which one.", found.len(), found.first().map_or("name@device", |(s, _)| s));
            json!({"state": "ambiguous", "source": "", "device": "", "via": Value::Null, "receivers": [], "candidates": candidates, "why": why})
        } else if let Some((source, dev)) = found.first() {
            let recv = receivers(source);
            let name = text_of(dev, "name");
            let (state, why) = if dev.get("reachable") == Some(&json!(false)) {
                ("offline", format!("{name} does not answer on its control port."))
            } else if recv.iter().any(|x| x["status"] == "unresolved") {
                ("broken", "A receive channel is set to it but cannot find it.".to_owned())
            } else if recv.is_empty() {
                ("unsubscribed", "No receive channel listens to it.".to_owned())
            } else {
                ("ok", String::new())
            };
            json!({"state": state, "source": source, "device": name, "via": net.get(name).cloned().unwrap_or(Value::Null), "receivers": recv, "why": why})
        } else {
            json!({"state": "missing", "source": "", "receivers": [], "why": "No Dante channel has this name."})
        };
        out.push(with_live(r, live));
    }
    let mut counts = Map::new();
    for r in &out {
        let state = r["live"]["state"].as_str().unwrap_or("").to_owned();
        let n = counts.get(&state).and_then(Value::as_i64).unwrap_or(0);
        counts.insert(state, json!(n + 1));
    }
    let mut unpatched: Vec<String> = transmits(devices).map(|(_, full, _)| full).filter(|f| !used.contains(f)).collect();
    unpatched.sort();
    json!({"rows": out, "unpatched": unpatched, "counts": counts})
}

/// The point for the transmit channel `source` (`channel@device`): core's channel when Dante has it, else itself by name.
fn transmit_point(channels: &BTreeMap<String, (&str, &Value)>, source: &str) -> Value {
    if let Some((c, d)) = channels.get(&fold(source)) {
        let key = format!("{}:tx:{c}", text_of(d, "key"));
        return json!({"end": ["dante", key], "id": format!("dante:tx:{key}"), "name": c, "device": d["name"]});
    }
    json!({"id": format!("dante:tx:{source}"), "name": source, "device": ""})
}

fn hop(from: &Value, to: &Value, by: &str, state: &str, why: &str) -> Value {
    json!({"from": from, "to": to, "by": by, "state": state, "why": why})
}

/// The signal path's hops (`trace.signalmap`, #821): each patch row to its Dante channel. Dante's subscriptions are the Dante module's own hops
/// (#931). `joined` is the rows [`join`] answered.
pub fn hops(joined: &[Value], devices: &[Value]) -> Vec<Value> {
    let mut out = Vec::new();
    let mut channels = BTreeMap::new();
    for (c, full, d) in transmits(devices) {
        channels.entry(fold(&full)).or_insert((c, d));
    }
    for (i, r) in joined.iter().enumerate() {
        let at = [text_of(r, "upstream"), text_of(r, "port"), text_of(r, "socket")].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" / ");
        let row = json!({"id": format!("signalmap:row:{i}"), "name": r["name"], "device": if at.is_empty() { "Patch list".to_owned() } else { at }});
        let live = &r["live"];
        let why = text_of(live, "why");
        let (to, state) = match text_of(live, "state") {
            "unknown" => (json!({"id": format!("signalmap:desk:{i}"), "name": format!("CH {}", text_of(r, "ch")), "device": "Desk"}), "unknown"),
            "missing" => (json!({"id": format!("signalmap:missing:{i}"), "name": "Not on Dante", "device": ""}), "differs"),
            "ambiguous" => (json!({"id": format!("signalmap:ambiguous:{i}"), "name": "More than one channel has this name", "device": ""}), "unknown"),
            state => (transmit_point(&channels, text_of(live, "source")), if matches!(state, "offline" | "unsubscribed") { "differs" } else { "ok" }),
        };
        out.push(hop(&row, &to, "patch list", state, if state == "ok" { "" } else { why }));
    }
    out
}

fn with_live(row: &Value, live: Value) -> Value {
    let mut r = row.clone();
    r["live"] = live;
    r
}
