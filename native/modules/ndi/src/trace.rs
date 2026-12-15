//! The signal path's NDI hops (`trace.ndi`, #931): sources into the multiviews that show them, the faults of the router's outputs (core draws
//! the routes themselves), and a routed output to the source it makes on the network.

use std::collections::BTreeSet;

use serde_json::{json, Value};

use crate::router::KEY;

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}

fn source_point(name: &str) -> Value {
    json!({"end": [KEY, format!("src:{name}")], "id": format!("ndi:src:{name}"), "name": name, "device": "NDI"})
}

fn hop(from: &Value, to: &Value, by: &str, state: &str, why: &str) -> Value {
    json!({"from": from, "to": to, "by": by, "state": state, "why": why})
}

/// `sources` as the service lists them, `routes` as the router's snapshot does, `multiviews` from the settings.
pub fn hops(sources: &[Value], routes: &[Value], multiviews: &[Value]) -> Vec<Value> {
    let online: BTreeSet<&str> = sources.iter().filter(|s| s["online"] == true).map(|s| text(s, "name")).collect();
    let gone = |name: &str| (!online.contains(name)).then(|| format!("{name} is not on the network."));
    let mut out = Vec::new();
    for r in routes {
        let (id, name, ndi, source) = (text(r, "id"), text(r, "name"), text(r, "ndi"), text(r, "source"));
        let output = json!({"end": [KEY, format!("route:{id}")], "id": format!("ndi:route:{id}"), "name": name, "device": "NDI router"});
        if !source.is_empty() {
            let fault = gone(source).map(|why| ("offline", why)).or_else(|| (!text(r, "error").is_empty()).then(|| ("broken", "The routed output is not running.".to_owned())));
            if let Some((state, why)) = fault {
                out.push(hop(&source_point(source), &output, "NDI router", state, &why));
            }
        }
        // The output as this computer's own NDI finds it, `HOST (name)`: said only when just one source ends so.
        let suffix = format!(" ({ndi})");
        let mut made = online.iter().filter(|s| !ndi.is_empty() && s.ends_with(&suffix));
        if let (Some(seen), None) = (made.next(), made.next()) {
            out.push(hop(&output, &source_point(seen), "seen on the network", "ok", ""));
        }
    }
    for mv in multiviews {
        let view = json!({"id": format!("ndi:multiview:{}", text(mv, "id")), "name": text(mv, "name"), "device": "NDI multiview"});
        for b in mv["boxes"].as_array().into_iter().flatten() {
            let source = text(b, "source");
            // A picture another module lends is `module:key`, not an NDI source.
            if b["kind"] != "source" || source.is_empty() || (!source.contains(" (") && source.contains(':')) {
                continue;
            }
            let why = gone(source);
            out.push(hop(&source_point(source), &view, "shown in a multiview", if why.is_some() { "offline" } else { "ok" }, why.as_deref().unwrap_or("")));
        }
    }
    out
}
