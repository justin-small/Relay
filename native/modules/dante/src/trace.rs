//! The signal path's Dante hops (`trace.dante`, #931): each subscription from its transmit channel to its receive channel, and from a receiver
//! on this computer to Relay's input. No network: it reads what the last scan found.

use std::collections::{BTreeMap, BTreeSet};

use relay_core::text::fold;
use serde_json::{json, Value};

/// The most hops one answer holds, so a very large network cannot fill memory.
const MAX_HOPS: usize = 4096;

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}

fn list<'a>(v: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> {
    v.get(key).and_then(Value::as_array).into_iter().flatten()
}

fn hop(from: &Value, to: &Value, by: &str, state: &str, why: &str) -> Value {
    json!({"from": from, "to": to, "by": by, "state": state, "why": why})
}

/// Each subscription as a hop, a receive channel on this computer that takes nothing as a broken one, and this computer's receivers into Relay.
pub fn hops(devices: &[Value], local: &BTreeSet<String>) -> Vec<Value> {
    let mut sources: BTreeMap<String, (&Value, &str)> = BTreeMap::new();
    for d in devices {
        for c in list(d, "transmit").filter_map(Value::as_str) {
            sources.entry(fold(&format!("{c}@{}", text(d, "name")))).or_insert((d, c));
        }
    }
    let relay = json!({"id": "dante:relay", "name": "Relay's input", "device": "This computer"});
    let mut out = Vec::new();
    for d in devices {
        let here = list(d, "ips").filter_map(Value::as_str).any(|ip| local.contains(ip));
        for s in list(d, "subscriptions") {
            if out.len() >= MAX_HOPS {
                return out;
            }
            let channel = s["channel"].as_i64().unwrap_or(0);
            let to = json!({"id": format!("dante:rx:{}:{channel}", text(d, "key")), "name": format!("Receive channel {channel}"), "device": d["name"]});
            let source = text(s, "source");
            if text(s, "status") == "none" || source.is_empty() {
                // An empty receive channel elsewhere is on no path anyone asks about; on this computer it is Relay's own silence.
                if here {
                    let none = json!({"id": format!("dante:none:{}:{channel}", text(d, "key")), "name": "Nothing subscribed", "device": d["name"]});
                    out.push(hop(&none, &to, "reported by Dante", "broken", "This receive channel takes nothing."));
                    out.push(hop(&to, &relay, "this computer's Dante receiver", "ok", ""));
                }
                continue;
            }
            // `channel@.` is a channel of the receiving device itself.
            let source = source.strip_suffix("@.").map_or_else(|| source.to_owned(), |c| format!("{c}@{}", text(d, "name")));
            let found = sources.get(&fold(&source)).copied();
            let from = found.map_or_else(
                || json!({"id": format!("dante:tx:{source}"), "name": source, "device": ""}),
                |(tx, c)| {
                    let key = format!("{}:tx:{c}", text(tx, "key"));
                    json!({"end": ["dante", key], "id": format!("dante:tx:{key}"), "name": c, "device": tx["name"]})
                },
            );
            let silent = found.map(|(tx, _)| tx).into_iter().chain([d]).find(|x| x["reachable"] == json!(false));
            let (state, why) = if let Some(x) = silent {
                ("offline", format!("{} does not answer on its control port.", text(x, "name")))
            } else if text(s, "status") == "unresolved" {
                ("broken", "It is set to this channel but cannot find it.".to_owned())
            } else {
                ("ok", String::new())
            };
            out.push(hop(&from, &to, "reported by Dante", state, &why));
            if here {
                out.push(hop(&to, &relay, "this computer's Dante receiver", "ok", ""));
            }
        }
    }
    out
}
