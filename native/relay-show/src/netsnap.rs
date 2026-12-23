//! Known-good snapshots of the network (#823): what the map, the switch ports and the cables said when it worked, and what
//! differs now.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Map, Value};

/// How many snapshots are kept.
pub const KEEP: i64 = 20;

fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}

fn strings(v: &Value) -> Vec<&str> {
    v.as_array().into_iter().flatten().filter_map(Value::as_str).collect()
}

/// The part of a labelled map worth comparing later. `settings` is what Relay and its modules were set to, secrets left out.
pub fn take(map: &Value, settings: &Value) -> Value {
    let devices: Vec<Value> = map["devices"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|d| {
            let speeds: Map<String, Value> = d["ports"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|p| p["speed"].is_number())
                .map(|p| (p["port"].to_string(), p["speed"].clone()))
                .collect();
            json!({"id": d["id"], "name": d["name"], "kind": d["kind"], "ips": d["ips"], "parent": d["parent"], "uplink_port": d["uplink_port"],
                   "speeds": speeds, "seen_by": d["seen_by"]})
        })
        .collect();
    let cables: Vec<Value> = map["cables"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| c["missing"] != json!(true))
        .map(|c| {
            let end = |e: &str| format!("{} {}", text(&c[e], "gear"), text(&c[e], "shown"));
            json!({"refs": [c["a"]["ref"], c["b"]["ref"]], "a": end("a"), "b": end("b"), "by": c["by"]})
        })
        .collect();
    json!({"devices": devices, "cables": cables, "settings": settings})
}

/// Settings `stored` moved back to how they looked (`then`), given how they look `now`. Only what differs is taken, so what a
/// view leaves out (secrets, tokens) stays. List entries are matched by `id`, `room` or `name`, never by position.
pub fn merge(stored: &Value, now: &Value, then: &Value) -> Value {
    if now == then {
        return stored.clone();
    }
    match (then, stored) {
        (Value::Object(then), Value::Object(had)) => {
            let mut out = had.clone();
            for (k, v) in then {
                if now.get(k) != Some(v) {
                    out.insert(k.clone(), merge(had.get(k).unwrap_or(&Value::Null), &now[k.as_str()], v));
                }
            }
            Value::Object(out)
        }
        (Value::Array(then), Value::Array(had)) => {
            let same = |a: &Value, b: &Value| ["id", "room", "name"].iter().any(|k| !a[*k].is_null() && a[*k] == b[*k]);
            let shown = now.as_array().map_or_default(Vec::as_slice);
            let entry = |v: &Value| match had.iter().find(|h| same(h, v)) {
                Some(h) => merge(h, shown.iter().find(|n| same(n, v)).unwrap_or(&Value::Null), v),
                None => v.clone(),
            };
            Value::Array(then.iter().map(entry).collect())
        }
        _ => then.clone(),
    }
}

/// The sources that cannot be trusted now: off, showing an older read, or failing.
fn quiet(map: &Value) -> BTreeSet<&str> {
    map["sources"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|s| s["on"] != json!(true) || s["stale"].is_number() || !text(s, "error").is_empty())
        .filter_map(|s| s["id"].as_str())
        .collect()
}

fn pair(c: &Value) -> (String, String) {
    let refs = strings(&c["refs"]);
    let (a, b) = (refs.first().copied().unwrap_or(""), refs.get(1).copied().unwrap_or(""));
    if a <= b {
        (a.to_owned(), b.to_owned())
    } else {
        (b.to_owned(), a.to_owned())
    }
}

fn flat(prefix: &str, v: &Value, out: &mut BTreeMap<String, Value>) {
    match v {
        Value::Object(m) if !m.is_empty() => {
            for (k, v) in m {
                let name = if prefix.is_empty() { k.clone() } else { format!("{prefix}.{k}") };
                flat(&name, v, out);
            }
        }
        _ => {
            out.insert(prefix.to_owned(), v.clone());
        }
    }
}

/// Which settings changed, by dotted name. Values are not shown: a name says where to look.
fn settings_changes(old: &Value, new: &Value) -> Vec<String> {
    let (mut a, mut b) = (BTreeMap::new(), BTreeMap::new());
    flat("", old, &mut a);
    flat("", new, &mut b);
    let keys: BTreeSet<&String> = a.keys().chain(b.keys()).collect();
    keys.into_iter().filter(|k| !k.is_empty() && a.get(*k) != b.get(*k)).take(200).cloned().collect()
}

/// What differs between a snapshot and now. `ignore` holds device ids that come and go, and `ignore_clients` drops phones
/// and laptops. A device whose every source is quiet is unknown, not missing.
pub fn compare(saved: &Value, map: &Value, settings: &Value, ignore: &BTreeSet<String>, ignore_clients: bool) -> Value {
    let skip = |d: &&Value| !(ignore.contains(text(d, "id")) || ignore_clients && text(d, "kind") == "client");
    let now = take(map, settings);
    let index = |v: &Value| -> BTreeMap<String, Value> { v["devices"].as_array().into_iter().flatten().filter(skip).map(|d| (text(d, "id").to_owned(), d.clone())).collect() };
    let (was, is) = (index(saved), index(&now));
    let quiet = quiet(map);
    let shown = |d: &Value| json!({"id": d["id"], "name": d["name"]});
    let (mut missing, mut unknown, mut moved, mut speeds) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for (id, old) in &was {
        let seers = strings(&old["seen_by"]);
        let silent = !seers.is_empty() && seers.iter().all(|s| quiet.contains(s));
        let Some(new) = is.get(id) else {
            if silent { unknown.push(shown(old)) } else { missing.push(shown(old)) }
            continue;
        };
        if silent {
            unknown.push(shown(old));
            continue;
        }
        let spot = |d: &Value| (text(d, "parent").to_owned(), d["uplink_port"].as_i64());
        let (a, b) = (spot(old), spot(new));
        if a.1.is_some() && b.1.is_some() && a != b {
            let at = |(p, n): &(String, Option<i64>)| format!("{} port {}", is.get(p).or_else(|| was.get(p)).map_or(p.as_str(), |d| text(d, "name")), n.unwrap_or_default());
            moved.push(json!({"name": new["name"], "was": at(&a), "now": at(&b)}));
        }
        for (port, speed) in old["speeds"].as_object().into_iter().flatten() {
            let after = &new["speeds"][port];
            if after.is_number() && after != speed {
                speeds.push(json!({"name": new["name"], "port": port, "was": speed, "now": after}));
            }
        }
    }
    let added: Vec<Value> = is.iter().filter(|(id, _)| !was.contains_key(*id)).map(|(_, d)| shown(d)).collect();
    let cables = |v: &Value| -> BTreeMap<(String, String), Value> { v["cables"].as_array().into_iter().flatten().map(|c| (pair(c), c.clone())).collect() };
    let (old_c, new_c) = (cables(saved), cables(&now));
    // A module that is quiet has not removed its cables.
    let cables_added: Vec<&Value> = new_c.iter().filter(|(k, _)| !old_c.contains_key(*k)).map(|(_, c)| c).collect();
    let cables_gone: Vec<&Value> = old_c.iter().filter(|(k, c)| !new_c.contains_key(*k) && !quiet.contains(text(c, "by"))).map(|(_, c)| c).collect();
    json!({"added": added, "missing": missing, "unknown": unknown, "moved": moved, "speeds": speeds, "cables_added": cables_added,
           "cables_removed": cables_gone, "settings": settings_changes(&saved["settings"], settings)})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(devices: Value, on: bool) -> Value {
        json!({"devices": devices, "cables": [], "sources": [{"id": "unifi", "on": on, "stale": null, "error": ""}]})
    }

    fn cam(port: i64) -> Value {
        json!({"id": "mac:aa", "name": "Camera", "kind": "camera", "parent": "mac:sw", "uplink_port": port, "seen_by": ["unifi"]})
    }

    #[test]
    fn rolling_back_keeps_what_a_view_does_not_show() {
        let stored = json!({"token": "s3", "poll": 9, "machines": [{"id": "b", "host": "two", "key": "kb"}, {"id": "a", "host": "new", "key": "ka"}]});
        let now = json!({"token_set": true, "poll": 9, "machines": [{"id": "b", "host": "two", "has_key": true}, {"id": "a", "host": "new", "has_key": true}]});
        let then = json!({"token_set": false, "poll": 5, "machines": [{"id": "a", "host": "old", "has_key": false}]});
        let got = super::merge(&stored, &now, &then);
        assert_eq!((got["token"].as_str(), got["poll"].as_i64()), (Some("s3"), Some(5)));
        assert_eq!((got["machines"].as_array().map(Vec::len), got["machines"][0]["host"].as_str(), got["machines"][0]["key"].as_str()), (Some(1), Some("old"), Some("ka")));
        assert_eq!(super::merge(&stored, &now, &now), stored);
    }

    #[test]
    fn a_move_is_a_move_and_a_quiet_source_is_unknown_not_missing() {
        let saved = take(&map(json!([cam(3)]), true), &json!({"a": {"b": 1}}));
        let moved = compare(&saved, &map(json!([cam(4)]), true), &json!({"a": {"b": 2}}), &BTreeSet::new(), true);
        assert_eq!(moved["moved"][0]["now"], "mac:sw port 4");
        assert_eq!(moved["settings"], json!(["a.b"]));
        let off = compare(&saved, &map(json!([]), false), &json!({}), &BTreeSet::new(), true);
        assert_eq!(off["unknown"].as_array().map(Vec::len), Some(1));
        assert_eq!(off["missing"], json!([]));
        let gone = compare(&saved, &map(json!([]), true), &json!({}), &BTreeSet::new(), true);
        assert_eq!(gone["missing"][0]["name"], "Camera");
    }
}
