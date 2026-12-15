//! What the signal path and the cabling know of the receivers (#931): each receiver's outputs as connectors (`gear.wireless_mics`), and the
//! hops from each radio channel to its output and, where a Dante device has the receiver's address, to that device's channel (`trace.wireless_mics`).

use serde_json::{json, Value};

/// The gear key's head for a receiver's connectors.
const HEAD: &str = "shure";

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}

/// Each receiver's outputs, one a channel, so a cable from one can be recorded.
pub fn connectors(settings: &Value) -> Value {
    let ports: Vec<Value> = settings["receivers"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|r| {
            let items: Vec<Value> = (1..=r["channels"].as_i64().unwrap_or(4)).map(|n| json!({"key": format!("out{n}"), "kind": "xlr", "direction": "out", "gear_name": format!("Output {n}")})).collect();
            json!({"key": format!("{HEAD}:{}", text(r, "id")), "name": r["name"], "kind": "av", "items": items})
        })
        .collect();
    json!({"ports": ports})
}

/// `cards` are the page's cards; `dante` the devices Dante last read (none while it is off).
pub fn hops(settings: &Value, cards: &[Value], dante: &[Value]) -> Vec<Value> {
    let mut out = Vec::new();
    for r in settings["receivers"].as_array().into_iter().flatten() {
        let (id, receiver, address) = (text(r, "id"), text(r, "name"), text(r, "host"));
        let on_dante = dante.iter().find(|d| !address.is_empty() && d["ips"].as_array().is_some_and(|ips| ips.iter().any(|ip| ip == address)));
        for card in cards.iter().filter(|c| c["source"] == "shure" && text(c, "key").split_once(':').is_some_and(|(rx, _)| rx == id)) {
            let n = card["channel"].as_i64().unwrap_or(0);
            let mic = json!({"id": format!("wireless_mics:{id}:{n}"), "name": card["name"], "device": receiver});
            let (state, why) = if card["online"] != json!(true) {
                ("offline", "Relay cannot reach the receiver.")
            } else if card["present"] != json!(true) {
                ("offline", "The transmitter is off or out of range.")
            } else if card["muted"] == json!(true) {
                ("muted", "The transmitter is muted.")
            } else {
                ("ok", "")
            };
            let output = json!({"port": [format!("{HEAD}:{id}"), format!("out{n}")], "id": format!("wireless_mics:{id}:out{n}"), "name": format!("Output {n}"), "device": receiver});
            out.push(json!({"from": mic, "to": output, "by": "reported by the receiver", "state": state, "why": why}));
            let index = usize::try_from(n).ok().and_then(|n| n.checked_sub(1));
            let found = on_dante.zip(index).and_then(|(d, i)| Some((d, d["transmit"].get(i)?.as_str()?)));
            if let Some((d, c)) = found {
                let key = format!("{}:tx:{c}", text(d, "key"));
                let to = json!({"end": ["dante", key], "id": format!("dante:tx:{key}"), "name": c, "device": d["name"]});
                let (state, why) = if state == "ok" { ("unknown", "Relay matched them by address and channel number.") } else { (state, why) };
                out.push(json!({"from": mic, "to": to, "by": "same address on Dante", "state": state, "why": why}));
            }
        }
    }
    out
}
