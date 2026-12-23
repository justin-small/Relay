//! What an admin chooses: the tools that are switched off, and the pipelines (a saved, named sequence of tools that runs as one).
//! Everything saved is bounded here, so a settings file cannot grow without end.

use serde_json::{json, Map, Value};

pub const DISABLED_MAX: usize = 1_000;
pub const PIPELINES_MAX: usize = 50;
pub const STEPS_MAX: usize = 20;
pub const NAME_MAX: usize = 60;
const ABOUT_MAX: usize = 200;
const ID_MAX: usize = 80;
const ARGS_MAX: usize = 16;
const TEXT_MAX: usize = 500;

pub fn defaults() -> Value {
    json!({"disabled": [], "pipelines": []})
}

/// A command's id, as modules write them: `obs.scene`.
pub fn is_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= ID_MAX && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// The part of a pipeline's tool name made from its name: `Start the service` is `start_the_service`.
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.trim().chars() {
        if out.len() >= 40 {
            break;
        }
        if c.is_ascii_alphanumeric() || c == '-' {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('_') && !out.is_empty() {
            out.push('_');
        }
    }
    out.trim_end_matches('_').to_owned()
}

fn clip(v: &Value, max: usize) -> String {
    // Trimmed again after the cut, which can end on a space that the next cleaning would take off.
    v.as_str().unwrap_or("").trim().chars().take(max).collect::<String>().trim_end().to_owned()
}

fn scalar(v: &Value) -> Option<Value> {
    match v {
        Value::Bool(_) | Value::Number(_) => Some(v.clone()),
        Value::String(s) => Some(json!(s.chars().take(TEXT_MAX).collect::<String>())),
        _ => None,
    }
}

fn arguments(v: &Value) -> Map<String, Value> {
    let mut out = Map::new();
    for (k, v) in v.as_object().into_iter().flatten().filter(|(k, _)| is_id(k)).take(ARGS_MAX) {
        let kept = match v {
            Value::Array(list) => Some(Value::Array(list.iter().take(64).filter_map(scalar).collect())),
            other => scalar(other),
        };
        if let Some(kept) = kept {
            out.insert(k.clone(), kept);
        }
    }
    out
}

fn pipeline(v: &Value) -> Option<Value> {
    let name = clip(&v["name"], NAME_MAX);
    let id = slug(&name);
    let steps: Vec<Value> = v["steps"]
        .as_array()?
        .iter()
        .take(STEPS_MAX)
        .filter_map(|s| {
            let command = s["command"].as_str().filter(|c| is_id(c))?;
            Some(json!({"command": command, "args": arguments(&s["args"])}))
        })
        .collect();
    (!id.is_empty() && !steps.is_empty()).then(|| json!({"id": id, "name": name, "description": clip(&v["description"], ABOUT_MAX), "steps": steps}))
}

/// Why one of these pipelines would not be kept as sent: cleaning drops it, and the page would think it was saved.
pub fn refusal(list: &Value) -> Option<String> {
    let mut ids: Vec<String> = Vec::new();
    for p in list.as_array().into_iter().flatten() {
        let name = clip(&p["name"], NAME_MAX);
        let Some(kept) = pipeline(p) else {
            return Some(if slug(&name).is_empty() {
                "A pipeline's name needs a letter or a number (a to z, 0 to 9).".to_owned()
            } else {
                format!("The pipeline {name} has no step that can run.")
            });
        };
        let id = kept["id"].as_str().unwrap_or("").to_owned();
        if ids.contains(&id) {
            return Some(format!("Two pipelines are too alike to tell apart: rename {name}."));
        }
        ids.push(id);
    }
    (ids.len() > PIPELINES_MAX).then(|| format!("At most {PIPELINES_MAX} pipelines."))
}

pub fn clean(raw: &Value) -> Value {
    let disabled: Vec<&str> = raw["disabled"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|i| is_id(i)).take(DISABLED_MAX).collect();
    let mut pipelines: Vec<Value> = Vec::new();
    for p in raw["pipelines"].as_array().into_iter().flatten().filter_map(pipeline) {
        if pipelines.len() < PIPELINES_MAX && pipelines.iter().all(|q| q["id"] != p["id"]) {
            pipelines.push(p);
        }
    }
    json!({"disabled": disabled, "pipelines": pipelines})
}
