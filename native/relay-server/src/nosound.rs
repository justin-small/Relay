//! The "No sound?" walk (`app/nosound.py`, #263): from Relay's own input upstream, one step at a time. Core owns the first steps
//! (is Relay capturing, is sound arriving); a module that knows a link further upstream adds its steps under `nosound.<id>`, and core
//! never names one. Read-only: it reads what Relay already knows and sends nothing.

use relay_core::caps::NoSoundSteps;
use relay_core::Host;
use serde_json::{json, Value};

const MAX_STEPS: usize = 12;
const TEXT_MAX: usize = 200;
const TITLE_MAX: usize = 60;
const PREFIX: &str = "nosound.";

fn text(value: &Value, limit: usize) -> String {
    value.as_str().map(|s| s.chars().filter(|c| !c.is_control()).collect::<String>().trim().chars().take(limit).collect()).unwrap_or_default()
}

fn step(id: &str, title: &str, state: &str, checked: &str, look: &str) -> Value {
    let state = if ["ok", "fail", "unknown", "skipped"].contains(&state) { state } else { "unknown" };
    let clean = |s: &str, n| text(&json!(s), n);
    json!({"id": clean(id, 40), "title": clean(title, TITLE_MAX), "state": state, "checked": clean(checked, TEXT_MAX), "look": clean(look, TEXT_MAX)})
}

/// The modules' steps, nearest to Relay first.
pub fn module_steps(host: Option<&Host>, audio: &Value) -> Vec<Value> {
    let mut found = host.map(|h| h.using_all::<NoSoundSteps>(PREFIX)).unwrap_or_default();
    found.sort_by_key(|(name, s)| (s.order, name.clone()));
    let mut out = Vec::new();
    for (name, module) in found {
        for s in (module.steps)(audio) {
            if s.is_object() && out.len() < MAX_STEPS {
                let or = |key: &str, fallback: &str| s[key].as_str().unwrap_or(fallback).to_owned();
                out.push(step(&or("id", &name), &or("title", &name), &or("state", "unknown"), &or("checked", ""), &or("look", "")));
            }
        }
    }
    out
}

/// The whole walk for one reading of the input: `{"verdict", "stopped_at", "steps"}`. `upstream` is asked only when the input is
/// silent or lost; everything after the first failing step is "skipped".
pub fn walk(audio: &Value, running: bool, upstream: impl FnOnce() -> Vec<Value>) -> Value {
    let seen = crate::status::input_state(audio, running);
    let (state, dbfs) = (seen["state"].as_str().unwrap_or("off").to_owned(), seen["dbfs"].as_i64().unwrap_or(-60));
    let done = |verdict: &str, at: &str, steps: Vec<Value>| json!({"verdict": verdict, "stopped_at": at, "steps": steps});
    if state == "off" {
        let first = step("capture", "Relay is listening", "fail", "Relay is not capturing sound right now.", "Ask the operator to start Relay, then check again.");
        return done("off", "capture", vec![first]);
    }
    let mut steps = vec![step("capture", "Relay is listening", "ok", "Relay is capturing.", "")];
    let device = text(&audio["device"], TITLE_MAX);
    let named = |before: &str| if device.is_empty() { String::new() } else { format!("{before}{device}") };
    steps.push(match state.as_str() {
        "lost" => {
            let in_brackets = if device.is_empty() { String::new() } else { format!(" ({device})") };
            step("input", "Sound reaches Relay", "fail", &format!("Relay lost its input{in_brackets}."), "Check that the input device is plugged in and powered, then check again.")
        }
        "silent" => step("input", "Sound reaches Relay", "fail", &format!("Relay's input is silent ({dbfs} dB){}.", named(" on ")), "Look further back along the signal, below."),
        _ => {
            let clipping = state == "clipping";
            let how = if clipping { " but it is too loud and clipping." } else { "." };
            step("input", "Sound reaches Relay", "ok", &format!("Sound is arriving ({dbfs} dB){how}"), if clipping { "Turn the level down at the source." } else { "" })
        }
    });
    if state == "ok" || state == "clipping" {
        return done("sound", "", steps);
    }
    steps.extend(upstream());
    // The input step failing is the symptom; the cause is the first failing step after it.
    if let Some(cause) = steps.iter().skip(2).position(|s| s["state"] == "fail").map(|i| i + 2) {
        for s in steps.iter_mut().skip(cause + 1) {
            s["state"] = json!("skipped");
            s["checked"] = json!("Not looked at: an earlier step already found the fault.");
            s["look"] = json!("");
        }
        let at = steps[cause]["id"].as_str().unwrap_or("").to_owned();
        return done("stopped", &at, steps);
    }
    if state == "lost" {
        return done("stopped", "input", steps);
    }
    steps.push(step("source", "The microphone or desk", "unknown", "Relay found nothing wrong between itself and the source.", "Check the microphone is on and not muted, and the sound desk channel is up and not muted."));
    done("unknown", "source", steps)
}
