//! Board widgets (`board_widgets` and `board_data` in `__init__.py`): fader banks, mute and scene buttons, a channel wall, mic states and meters.

use std::sync::Arc;

use serde_json::{json, Value};

use crate::models::{db_text, db_to_pos, has_strip, pos_to_db, Model};
use crate::service::{Desk, Service};

pub const MAX_FADERS: usize = 16;
pub const MAX_ROWS: usize = 12;

fn mute_style() -> Value {
    json!({"bg": "#22252b", "fg": "#ffffff", "pressed": "#dc2626", "shape": "rounded", "icon": "mic"})
}

fn scene_style() -> Value {
    json!({"bg": "#1d2a3a", "fg": "#ffffff", "pressed": "#2f81f7", "shape": "rounded", "icon": "play"})
}

fn with_label(style: Value, label: &str) -> Value {
    let mut s = style;
    s["label"] = json!(label);
    s
}

/// `"main1, in1-8"` -> `["main1", "in1", ..., "in8"]`: only strips the desk has, at most [`MAX_FADERS`].
pub fn strip_list(spec: &str, model: &Model) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for part in spec.replace(';', ",").split(',') {
        let t: String = part.trim().to_lowercase().chars().filter(|c| *c != ' ').collect();
        let Some(kind) = ["in", "mix", "main", "dca"].into_iter().find(|k| t.starts_with(k)) else { continue };
        let rest = &t[kind.len()..];
        let (a, b) = match rest.split_once('-') {
            Some((a, b)) => (a, Some(b)),
            None => (rest, None),
        };
        let num = |s: &str| (!s.is_empty() && s.len() <= 3 && s.bytes().all(|c| c.is_ascii_digit())).then(|| s.parse::<u32>().ok()).flatten();
        let Some(a) = num(a) else { continue };
        let b = match b {
            Some(b) => match num(b) {
                Some(b) => b,
                None => continue,
            },
            None => a,
        };
        for n in a..=b.min(a + MAX_FADERS as u32) {
            let key = format!("{kind}{n}");
            if has_strip(model, &key) && !out.contains(&key) {
                out.push(key);
            }
        }
    }
    out.truncate(MAX_FADERS);
    out
}

pub fn definitions(service: &Service) -> Vec<Value> {
    let desks: Vec<Value> = service.settings()["desks"].as_array().into_iter().flatten().map(|d| json!([d["id"], d["name"]])).collect();
    let first = desks.first().map_or(json!(""), |d| d[0].clone());
    let desk = json!({"key": "desk", "label": "Desk", "type": "select", "options": desks, "default": first});
    let ctl = "audio_mixers.control";
    let note = |text: &str| json!({"key": "_", "type": "note", "label": text});
    let text = |key: &str, label: &str, default: &str| json!({"key": key, "label": label, "type": "text", "default": default});
    vec![
        json!({"type": "audio_mixers.faders", "name": "Fader bank", "group": "Audio Mixers", "kind": "fader", "w": 6, "h": 4, "style": {"label": "Faders"}, "press_permission": ctl,
               "fields": [desk, text("strips", "Strips (like main1, mix1-4, in1-8)", "main1, in1-8")]}),
        json!({"type": "audio_mixers.mute", "name": "Mute button", "group": "Audio Mixers", "kind": "button", "w": 2, "h": 1, "style": with_label(mute_style(), "Mute"), "press_permission": ctl,
               "fields": [desk, text("strip", "Strip (like in3, mix1, main1)", "in1"), note("Lit while muted. A press mutes or unmutes it.")]}),
        json!({"type": "audio_mixers.scene", "name": "Recall scene", "group": "Audio Mixers", "kind": "button", "w": 2, "h": 1, "style": with_label(scene_style(), "Scene"), "press_permission": ctl,
               "fields": [desk, text("scene", "Scene number", "1"), note("Lit while that scene is the desk's current one.")]}),
        json!({"type": "audio_mixers.wall", "name": "Channel wall", "group": "Audio Mixers", "kind": "list", "w": 4, "h": 4, "style": {"label": "Channels"},
               "fields": [desk, text("strips", "Strips (like in1-12)", "in1-12")]}),
        json!({"type": "audio_mixers.mics", "name": "Mic states", "group": "Audio Mixers", "kind": "list", "w": 3, "h": 4, "style": {"label": "Mics"}, "fields": []}),
        json!({"type": "audio_mixers.meters", "name": "Desk meters", "group": "Audio Mixers", "kind": "list", "w": 4, "h": 4, "style": {"label": "Meters"},
               "fields": [desk, text("strips", "Strips (like in1-8; X32 and M32 only)", "in1-8")]}),
    ]
}

/// What each of the module's items on a board shows now: `{item id: data}`.
pub fn data(service: &Arc<Service>, items: &[Value]) -> Value {
    let mut out = serde_json::Map::new();
    for it in items {
        let (t, p) = (it["type"].as_str().unwrap_or(""), &it["props"]);
        let id = it["id"].as_str().map_or_else(|| it["id"].to_string(), str::to_owned);
        if t == "audio_mixers.mics" {
            let lines = service.mic_lines();
            let rows: Vec<Value> = lines.iter().take(MAX_ROWS).map(|l| json!({"text": l})).collect();
            out.insert(id, json!({"rows": if rows.is_empty() { vec![json!({"text": "No named mics"})] } else { rows }}));
            continue;
        }
        let Some(d) = chosen_desk(service, p) else {
            let why = if p["desk"].as_str().is_some_and(|i| !i.is_empty()) { "That desk is gone" } else { "No desk set up" };
            out.insert(id, json!({"lines": [why], "rows": [{"text": why}], "strips": []}));
            continue;
        };
        out.insert(id, one(&d, t, p));
    }
    Value::Object(out)
}

/// The widget's desk. Only a widget with no desk chosen takes the first: one whose desk is gone shows and does nothing.
fn chosen_desk(service: &Service, p: &Value) -> Option<Arc<Desk>> {
    match p["desk"].as_str().filter(|i| !i.is_empty()) {
        Some(id) => service.desk(id),
        None => service.desks().into_iter().next(),
    }
}

fn one(d: &Desk,t: &str, p: &Value) -> Value {
    let m = &d.mirror;
    let spec = p["strips"].as_str().unwrap_or("");
    match t {
        "audio_mixers.mute" => json!({"lit": d.driver.connected() && m.strip(p["strip"].as_str().unwrap_or("")).is_some_and(|s| s.muted == Some(true))}),
        "audio_mixers.scene" => {
            let want = p["scene"].as_str().map_or_else(|| p["scene"].to_string(), |s| s.trim().to_owned());
            json!({"lit": d.driver.connected() && m.scene().is_some_and(|n| n.to_string() == want)})
        }
        "audio_mixers.faders" => {
            if !d.driver.connected() {
                return json!({"strips": []});
            }
            let strips: Vec<Value> = strip_list(spec, m.model)
                .iter()
                .filter_map(|k| m.strip(k))
                .map(|s| json!({"id": s.key, "label": s.shown().chars().take(12).collect::<String>(), "pos": db_to_pos(s.db), "db": db_text(s.db), "muted": s.muted}))
                .collect();
            json!({"strips": strips})
        }
        "audio_mixers.wall" => {
            if !d.driver.connected() {
                return json!({"rows": [{"text": format!("{}: not connected", d.cfg.name)}]});
            }
            let rows: Vec<Value> = strip_list(spec, m.model)
                .iter()
                .take(MAX_ROWS)
                .filter_map(|k| m.strip(k))
                .map(|s| {
                    let state = match s.muted {
                        None => "?",
                        Some(true) => "MUTED",
                        Some(false) => "",
                    };
                    let shown: String = s.shown().chars().take(12).collect();
                    json!({"text": format!("{shown}  {}  {state}", db_text(s.db)).trim_end(), "current": s.muted == Some(false)})
                })
                .collect();
            json!({"rows": rows})
        }
        "audio_mixers.meters" => {
            if !d.driver.connected() {
                return json!({"rows": [{"text": format!("{}: not connected", d.cfg.name)}]});
            }
            let rows: Vec<Value> = strip_list(spec, m.model)
                .iter()
                .take(MAX_ROWS)
                .filter_map(|k| m.strip(k))
                .map(|s| {
                    let bar = s.meter.map_or(String::new(), |v| "▮".repeat(usize::try_from(((v + 60.0) / 5.0).round_ties_even().clamp(0.0, 12.0) as i64).unwrap_or(0)));
                    let shown: String = s.shown().chars().take(10).collect();
                    let level = s.meter.map_or(String::new(), |v| format!("{v:.0}"));
                    json!({"text": format!("{shown:<10} {} {level}", if bar.is_empty() { "·" } else { &bar })})
                })
                .collect();
            json!({"rows": if rows.is_empty() { vec![json!({"text": "This desk sends no meters"})] } else { rows }})
        }
        _ => Value::Null,
    }
}

/// A press on a mute or scene button, or a move on a fader bank. `Ok` is what was done, in words for the audit log, with its action.
pub fn press(service: &Service, item: &Value, body: &Value) -> Result<(String, String), String> {
    let (t, p) = (item["type"].as_str().unwrap_or(""), &item["props"]);
    let Some(d) = chosen_desk(service, p) else { return Err("This button's desk is gone, or none is set up.".to_owned()) };
    let (said, what) = match t {
        "audio_mixers.mute" => {
            let strip = p["strip"].as_str().unwrap_or("");
            let Some(s) = d.mirror.strip(strip) else { return Err("Set which channel this button mutes.".to_owned()) };
            let mute = s.muted != Some(true);
            (service.control(d.id(), "mute", Some(strip), &json!(mute)), format!("{} {}", if mute { "muted" } else { "unmuted" }, s.shown()))
        }
        "audio_mixers.scene" => {
            let raw = p["scene"].as_str().map_or_else(|| p["scene"].to_string(), |s| s.trim().to_owned());
            let Some(n) = raw.parse::<u32>().ok().filter(|_| raw.bytes().all(|c| c.is_ascii_digit())) else { return Err("Set the scene number for this button.".to_owned()) };
            (service.control(d.id(), "scene", None, &json!(n)), format!("recalled scene {n}"))
        }
        "audio_mixers.faders" => {
            let on_bank = strip_list(p["strips"].as_str().unwrap_or(""), d.mirror.model);
            let Some(strip) = body["strip"].as_str().filter(|s| on_bank.iter().any(|k| k == s)) else { return Err("That fader is not on this bank.".to_owned()) };
            let shown = d.mirror.strip(strip).map_or_else(|| strip.to_owned(), |s| s.shown());
            if let Some(mute) = body["mute"].as_bool() {
                (service.control(d.id(), "mute", Some(strip), &json!(mute)), format!("{} {shown}", if mute { "muted" } else { "unmuted" }))
            } else if let Some(pos) = body["pos"].as_f64() {
                let db = pos_to_db(pos);
                (service.control(d.id(), "level", Some(strip), &json!(db)), format!("set {shown} to {db:.1} dB"))
            } else {
                return Err("Move the fader or press its mute.".to_owned());
            }
        }
        _ => return Err("That button does nothing.".to_owned()),
    };
    if !said.is_empty() {
        return Err(said);
    }
    Ok((format!("audio_mixers.{}", t.split_once('.').map_or(t, |x| x.1)), format!("{}: {what} (from a board)", d.cfg.name)))
}
