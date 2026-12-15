//! The signal path's desk hops (`trace.audio_mixers`, #931): each input's send into a mix, marked where a mute, a fader or an unreachable desk
//! stops it. Sends nothing: it reads each desk's mirror. A desk's main bus is not mirrored, so only mixes are drawn.

use serde_json::{json, Value};

use crate::mirror::Strip;
use crate::models::{parse_strip, OFF_DB};
use crate::service::{Desk, Service};

fn at_bottom(db: Option<f64>) -> bool {
    db.is_some_and(|v| v <= OFF_DB)
}

/// Why the send of `input` into `mix` passes nothing, or cannot be told; `("ok", "")` otherwise.
pub fn judge(desk: &str, connected: bool, input: &Strip, mix: &Strip, on: bool, level: Option<f64>) -> (&'static str, String) {
    if !connected {
        return ("offline", format!("Relay cannot hear {desk}."));
    }
    for s in [input, mix] {
        if s.muted == Some(true) {
            return ("muted", format!("{} is muted on {desk}.", s.shown()));
        }
    }
    if !on {
        return ("broken", format!("{} is not sent to {}.", input.shown(), mix.shown()));
    }
    if at_bottom(level) {
        return ("muted", "The send level is all the way down.".to_owned());
    }
    for s in [input, mix] {
        if at_bottom(s.db) {
            return ("muted", format!("{}'s fader is all the way down (a pre-fader send still passes).", s.shown()));
        }
    }
    if input.muted.is_none() || mix.muted.is_none() {
        return ("unknown", format!("{desk} has not said whether it is muted."));
    }
    ("ok", String::new())
}

fn desk_hops(d: &Desk, out: &mut Vec<Value>) {
    let connected = d.driver.connected();
    let state = d.mirror.read();
    let point = |s: &Strip| {
        let key = format!("{}:{}", d.id(), s.key);
        json!({"end": [crate::KEY, key], "id": format!("audio_mixers:{key}"), "name": s.shown(), "device": d.cfg.name})
    };
    let of = |kind: &'static str| state.strips.iter().filter(move |s| parse_strip(&s.key).is_some_and(|(k, _)| k == kind));
    for mix in of("mix") {
        let Some((_, n)) = parse_strip(&mix.key) else { continue };
        let send = |s: &Strip| s.sends.get(&n).copied().unwrap_or((None, None));
        // Sends that are off are many, and no connection. They are drawn only for a mix nothing is sent to, to say why it is silent.
        let fed = of("in").any(|s| send(s).0 == Some(true));
        for input in of("in") {
            let (on, level) = send(input);
            let Some(on) = on else { continue };
            if !on && (fed || input.name.as_deref().is_none_or(str::is_empty)) {
                continue;
            }
            let (state, why) = judge(&d.cfg.name, connected, input, mix, on, level);
            out.push(json!({"from": point(input), "to": point(mix), "by": "reported by the desk", "state": state, "why": why}));
        }
    }
}

pub fn hops(service: &Service) -> Vec<Value> {
    let mut out = Vec::new();
    for d in service.desks() {
        desk_hops(&d, &mut out);
    }
    out
}
