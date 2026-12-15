//! The signal path's OBS hops (`trace.obs`, #931): each audio input into the scene on air, and that scene to the stream and the recording.
//! Capture inputs are also connectors (`gear.obs`), so a cable into one can be recorded.

use serde_json::{json, Value};

use crate::machine::PathState;

/// The connectors a computer's capture inputs are.
pub fn connectors(id: &str, name: &str, inputs: &[String]) -> Value {
    let items: Vec<Value> = inputs.iter().map(|n| json!({"key": format!("in:{n}"), "kind": "other", "direction": "in", "gear_name": n})).collect();
    json!({"key": format!("obs:{id}"), "name": name, "kind": "computer", "items": items})
}

pub fn hops(id: &str, computer: &str, s: &PathState) -> Vec<Value> {
    let on = format!("OBS ({computer})");
    let program = if s.program.is_empty() || !s.connected {
        json!({"id": format!("obs:{id}:program"), "name": "Scene on air", "device": on})
    } else {
        let key = format!("{id}:{}", s.program);
        json!({"end": [crate::KEY, key], "id": format!("obs:{key}"), "name": s.program, "device": on})
    };
    let hop = |from: &Value, to: &Value, state: &str, why: &str| json!({"from": from, "to": to, "by": "reported by OBS", "state": state, "why": why});
    let mut out = Vec::new();
    for (output, active, idle) in [("Stream", s.streaming, "OBS is not streaming."), ("Recording", s.recording, "OBS is not recording.")] {
        let to = json!({"id": format!("obs:{id}:{}", output.to_lowercase()), "name": output, "device": on});
        let (state, why) = if !s.connected {
            ("offline", "Relay cannot reach OBS.")
        } else if active {
            ("ok", "")
        } else {
            ("offline", idle)
        };
        out.push(hop(&program, &to, state, why));
    }
    if !s.connected {
        return out;
    }
    for input in &s.inputs {
        let mut from = json!({"id": format!("obs:{id}:in:{}", input.name), "name": input.name, "device": on});
        if input.capture {
            from["port"] = json!([format!("obs:{id}"), format!("in:{}", input.name)]);
        }
        let shown = |visible: bool| s.items.iter().flatten().any(|i| i.source == input.name && i.visible == visible);
        let (state, why) = if input.muted {
            ("muted", "It is muted in OBS.")
        } else if s.everywhere.contains(&input.name) || shown(true) {
            ("ok", "")
        } else if s.items.is_none() {
            ("unknown", "OBS has not said what is in the scene on air.")
        } else if s.items.iter().flatten().any(|i| i.nests && i.visible) {
            ("unknown", "It may be inside a group or a scene in the scene on air.")
        } else if shown(false) {
            ("broken", "It is hidden in the scene on air.")
        } else {
            ("broken", "It is not in the scene on air.")
        };
        out.push(hop(&from, &program, state, why));
    }
    out
}
