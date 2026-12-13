//! The pre-service route check (#824): what each destination should be taking, against what its gear says it takes now.
//! It only compares; nothing here changes a route.

use std::collections::BTreeSet;

use serde_json::{json, Value};

fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}

fn refs(v: &Value) -> BTreeSet<&str> {
    v.as_array().into_iter().flatten().filter_map(|s| s["ref"].as_str().or_else(|| s["source"].as_str())).collect()
}

fn names(v: &Value) -> String {
    v.as_array().into_iter().flatten().filter_map(|s| s["shown"].as_str().or_else(|| s["name"].as_str())).collect::<Vec<_>>().join(", ")
}

/// A preset's destinations against the core route listing. `actual` `None` for a destination means its gear cannot say, so
/// it is `unknown`; one that matches is left out. Each row: destination, expected, actual, state (`differs` | `unknown`).
pub fn compare(salvo: &Value, views: &[Value]) -> Vec<Value> {
    let mut destinations: Vec<&str> = Vec::new();
    let cells: Vec<&Value> = salvo["routes"].as_array().into_iter().flatten().collect();
    for c in &cells {
        let d = text(c, "destination");
        if !d.is_empty() && !destinations.contains(&d) {
            destinations.push(d);
        }
    }
    destinations
        .into_iter()
        .filter_map(|d| {
            let expected: BTreeSet<&str> = cells.iter().filter(|c| text(c, "destination") == d).filter_map(|c| c["source"].as_str()).collect();
            let expected_names: Vec<&str> = cells.iter().filter(|c| text(c, "destination") == d).filter_map(|c| c["source_name"].as_str()).collect();
            let shown = cells.iter().find(|c| text(c, "destination") == d).map_or("", |c| text(c, "destination_name"));
            let view = views.iter().find(|v| text(v, "destination") == d);
            let actual = view.and_then(|v| v["actual"].as_array().map(|_| &v["actual"]));
            let name = view.map_or(shown, |v| if text(v, "name").is_empty() { shown } else { text(v, "name") });
            let row = |state: &str, actual: String| json!({"destination": d, "name": name, "expected": expected_names.join(", "), "actual": actual, "state": state});
            match actual {
                None => Some(row("unknown", String::new())),
                Some(a) if refs(a) == expected => None,
                Some(a) => Some(row("differs", names(a))),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_differences_and_unknowns_are_listed() {
        let salvo = json!({"routes": [
            {"destination": "channel:relay:1", "destination_name": "Lobby", "source": "channel:relay:5", "source_name": "Cam 1"},
            {"destination": "channel:relay:2", "destination_name": "Stage", "source": "channel:relay:5", "source_name": "Cam 1"},
            {"destination": "channel:relay:3", "destination_name": "Foyer", "source": "channel:relay:5", "source_name": "Cam 1"}]});
        let views = [
            json!({"destination": "channel:relay:1", "actual": [{"ref": "channel:relay:5"}]}),
            json!({"destination": "channel:relay:2", "actual": [{"ref": "channel:relay:6", "shown": "Cam 2"}]}),
            json!({"destination": "channel:relay:3", "actual": null}),
        ];
        let out = compare(&salvo, &views);
        assert_eq!(out.len(), 2);
        assert_eq!((out[0]["state"].as_str(), out[0]["actual"].as_str()), (Some("differs"), Some("Cam 2")));
        assert_eq!(out[1]["state"], "unknown");
    }
}
