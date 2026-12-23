//! The front and back of each Blackmagic device, drawn from a model spec (the rack redesign), and its connectors (#540).
//!
//! A spec lists a face's buttons, screens and connectors with their places. A button Relay can press carries an action; the rest are drawn dimmed and say why.
//! The server builds the spec from what the device reports, so the server knows every connector a model has: [`connectors`] lists them as the ports a gear
//! feed carries, and the page (`static/bmdraw.js`) only draws what it is given, with the live state it reads itself.
//!
//! A drawing is chosen by the operator (the device's `drawing`) or picked from the product name ([`auto`]).

use std::collections::BTreeMap;

use serde_json::{json, Map, Value};

use crate::settings::DRAWINGS;

const NOT_AUDIO: &str = "Audio is mixed on the switcher; Relay does not change it.";

/// What a drawing needs from a device snapshot.
#[derive(Debug, Default, Clone)]
pub struct View {
    pub kind: String,
    pub product: String,
    pub inputs: BTreeMap<i64, String>,
    pub dsk: i64,
    pub macros: Vec<Value>,
    pub external: i64,
    pub remote: bool,
    pub n_inputs: i64,
    pub n_outputs: i64,
}

fn merge(mut base: Map<String, Value>, extra: Value) -> Value {
    if let Value::Object(e) = extra {
        base.extend(e);
    }
    Value::Object(base)
}

fn obj(v: Value) -> Map<String, Value> {
    match v {
        Value::Object(m) => m,
        _ => Map::new(),
    }
}

#[allow(clippy::too_many_arguments, reason = "a drawing's button, as the Python helper took them")]
fn btn(id: &str, x: f64, y: f64, w: f64, h: f64, label: &str, act: Option<&str>, extra: Value) -> Value {
    merge(obj(json!({"t": "btn", "id": id, "x": x, "y": y, "w": w, "h": h, "label": label, "act": act})), extra)
}

fn port(id: &str, kind: &str, x: f64, y: f64, label: &str, dir: &str, extra: Value) -> Value {
    merge(obj(json!({"t": "port", "id": id, "kind": kind, "x": x, "y": y, "label": label, "dir": dir})), extra)
}

fn cap(x: f64, y: f64, label: &str, anchor: &str) -> Value {
    json!({"t": "text", "x": x, "y": y, "label": label, "anchor": anchor, "cls": "hw-cap"})
}

fn none() -> Value {
    json!({})
}

// ----------------------------------------------------------------------------------------------------------------------------------- ATEM
fn source_rows(items: &mut Vec<Value>, x0: f64, step: f64, w: f64, y_p: f64, y_v: f64, srcs: &[(i64, String)]) {
    items.push(cap(x0 - 10.0, y_p + 21.0, "PROGRAM", "end"));
    items.push(cap(x0 - 10.0, y_v + 21.0, "PREVIEW", "end"));
    for (i, (n, k)) in srcs.iter().enumerate() {
        let x = x0 + i as f64 * step;
        items.push(btn(&format!("pgm{n}"), x, y_p, w, 32.0, k, Some(&format!("pgm:{n}")), json!({"src": n})));
        items.push(btn(&format!("pvw{n}"), x, y_v, w, 32.0, k, Some(&format!("pvw:{n}")), json!({"src": n, "name": 1})));
    }
}

fn atem_sources(v: &View, count: i64, extra_id: i64, extra_k: &str) -> Vec<(i64, String)> {
    let mut out: Vec<(i64, String)> = (1..=count).map(|n| (n, n.to_string())).collect();
    out.push((0, "BLK".to_owned()));
    if v.inputs.contains_key(&extra_id) {
        out.push((extra_id, extra_k.to_owned()));
    }
    out
}

fn dsk_buttons(items: &mut Vec<Value>, v: &View, x: f64, y1: f64, y2: f64) {
    if v.dsk >= 1 {
        items.push(btn("dsk1", x, y1, 46.0, 32.0, "DSK 1", Some("dsk:0"), json!({"tipText": "Downstream key 1: take it on or off with its own transition"})));
    } else {
        items.push(btn("dsk1", x, y1, 46.0, 32.0, "DSK", None, json!({"why": "This switcher has no downstream key."})));
    }
    if v.dsk >= 2 {
        items.push(btn("dsk2", x, y2, 46.0, 32.0, "DSK 2", Some("dsk:1"), json!({"tipText": "Downstream key 2: take it on or off with its own transition"})));
    }
}

fn macro_extra(mac: Option<&Value>, none_text: &str) -> Value {
    match mac {
        Some(m) => {
            let name = m["name"].as_str().filter(|n| !n.is_empty()).unwrap_or("Macro");
            json!({"tipText": format!("Run macro {}: {name}", m["slot"].as_i64().unwrap_or(0) + 1)})
        }
        None => json!({"why": none_text}),
    }
}

#[allow(clippy::too_many_arguments, reason = "where the row sits and what each button looks like")]
fn macro_buttons(items: &mut Vec<Value>, v: &View, x0: f64, y: f64, step: f64, w: f64, h: f64, count: usize) {
    for m in 0..count {
        let mac = v.macros.get(m);
        let act = mac.map(|m| format!("macro:{}", m["slot"].as_i64().unwrap_or(0)));
        items.push(btn(&format!("mac{m}"), x0 + m as f64 * step, y, w, h, &(m + 1).to_string(), act.as_deref(), macro_extra(mac, "No macro recorded in this slot.")));
    }
}

fn tvs(v: &View, inputs: i64, title: &str) -> Value {
    let (mut f, mut b): (Vec<Value>, Vec<Value>) = (Vec::new(), Vec::new());
    let n = inputs.min(12);
    let step = if n > 10 { 36.0 } else { 44.0 };
    let bw = step - 6.0;
    f.push(json!({"t": "lcd", "x": 40, "y": 22, "w": 168, "h": 98, "key": "atem"}));
    let srcs = atem_sources(v, n, 3010, "MP1");
    source_rows(&mut f, 300.0, step, bw, 26.0, 70.0, &srcs);
    let xr = 300.0 + srcs.len() as f64 * step + 14.0;
    dsk_buttons(&mut f, v, xr, 26.0, 70.0);
    f.push(btn("cut", xr + 62.0, 26.0, 56.0, 32.0, "CUT", Some("cut"), json!({"big": 1})));
    f.push(btn("auto", xr + 62.0, 70.0, 56.0, 32.0, "AUTO", Some("auto"), json!({"big": 1})));
    f.push(cap(290.0, 142.0, "MACRO", "end"));
    macro_buttons(&mut f, v, 300.0, 124.0, 44.0, 38.0, 28.0, 6);
    f.push(btn("ftb", 588.0, 124.0, 56.0, 28.0, "FTB", Some("ftb"), none()));
    f.push(btn("rec", 656.0, 124.0, 46.0, 28.0, "REC", None, json!({"why": "Recording is started on the switcher or in ATEM Software Control."})));
    f.push(btn("stream", 712.0, 124.0, 60.0, 28.0, "STREAM", None, json!({"why": "Streaming is started on the switcher."})));
    f.push(json!({"t": "text", "x": 40, "y": 150, "label": title, "cls": "hw-brand"}));
    let bstep = if n > 8 { 34.0 } else { 50.0 };
    for i in 1..=n {
        b.push(port(&format!("in{i}"), "sdi", 40.0 + i as f64 * bstep, 56.0, &format!("IN {i}"), "in", json!({"input": i})));
    }
    for (k, label) in ["PGM", "AUX 1", "AUX 2", "AUX 3", "AUX 4"].iter().enumerate() {
        b.push(port(&format!("out{k}"), "sdi", 90.0 + k as f64 * 50.0, 128.0, label, "out", json!({"out": k})));
    }
    let xa = 490f64.max(40.0 + (n + 1) as f64 * bstep);
    b.push(port("mv", "hdmi", 380.0, 128.0, "MULTIVIEW", "out", none()));
    b.push(port("ref", "sdi", xa, 56.0, "REF IN", "in", none()));
    b.push(port("xlr1", "xlr", xa + 70.0, 56.0, "AUDIO 1", "in", none()));
    b.push(port("xlr2", "xlr", xa + 120.0, 56.0, "AUDIO 2", "in", none()));
    b.push(port("tb", "eth", 560.0, 128.0, "TALKBACK", "", none()));
    b.push(port("eth", "eth", 680f64.max(xa + 190.0), 56.0, "ETHERNET", "", json!({"net": 1})));
    b.push(port("usb", "usb", 740f64.max(xa + 250.0), 56.0, "USB-C", "", none()));
    b.push(port("pwr", "iec", 870.0, 88.0, "AC 100–240V", "", json!({"power": 1})));
    b.push(json!({"t": "zone", "x": 52, "y": 22, "w": xa - 72.0, "h": 152, "label": "VIDEO"}));
    // The front has room for twelve; every further input still gets its connector, in rows under the others.
    let mut back = 176;
    for i in (n + 1)..=inputs {
        let (row, col) = ((i - n - 1) / 20, (i - n - 1) % 20);
        b.push(port(&format!("in{i}"), "sdi", 74.0 + col as f64 * 42.0, 204.0 + row as f64 * 56.0, &format!("IN {i}"), "in", json!({"input": i})));
        back = 240 + row * 56;
    }
    json!({"form": "rack", "u": 2, "front": {"w": 960, "h": 176, "items": f}, "back": {"w": 960, "h": back, "items": b}})
}

fn mini(v: &View, inputs: i64, title: &str) -> Value {
    let (mut f, mut b): (Vec<Value>, Vec<Value>) = (Vec::new(), Vec::new());
    f.push(json!({"t": "zone", "x": 24, "y": 28, "w": 236, "h": 230, "label": "AUDIO"}));
    let names: Vec<String> = ["M1", "M2"].iter().map(|s| (*s).to_owned()).chain((1..=inputs).map(|k| k.to_string())).collect();
    for (i, c) in names.iter().enumerate() {
        let (col, row) = ((i % 5) as f64, (i / 5) as f64);
        f.push(btn(&format!("a{c}"), 40.0 + col * 42.0, 56.0 + row * 96.0, 34.0, 22.0, c, None, json!({"small": 1, "why": NOT_AUDIO})));
        f.push(btn(&format!("afv{c}"), 40.0 + col * 42.0, 84.0 + row * 96.0, 34.0, 22.0, "AFV", None, json!({"small": 1, "why": NOT_AUDIO})));
    }
    f.push(json!({"t": "lcd", "x": 300, "y": 28, "w": 140, "h": 62, "key": "atem"}));
    source_rows(&mut f, 370.0, 40.0, 34.0, 112.0, 160.0, &atem_sources(v, inputs, 6000, "SS"));
    f.push(cap(360.0, 236.0, "TRANSITION", "end"));
    for (i, label) in ["MIX", "DIP", "WIPE", "DVE", "STING"].iter().enumerate() {
        f.push(btn(&format!("tr{label}"), 370.0 + i as f64 * 46.0, 216.0, 40.0, 28.0, label, None, json!({"small": 1, "why": "Relay uses the transition already chosen on the switcher."})));
    }
    dsk_buttons(&mut f, v, 790.0, 112.0, 160.0);
    f.push(btn("cut", 850.0, 112.0, 58.0, 32.0, "CUT", Some("cut"), json!({"big": 1})));
    f.push(btn("auto", 850.0, 160.0, 58.0, 32.0, "AUTO", Some("auto"), json!({"big": 1})));
    f.push(btn("ftb", 850.0, 216.0, 58.0, 28.0, "FTB", Some("ftb"), none()));
    let mac = v.macros.first();
    let act = mac.map(|m| format!("macro:{}", m["slot"].as_i64().unwrap_or(0)));
    f.push(btn("macro", 790.0, 216.0, 46.0, 28.0, "MACRO", act.as_deref(), macro_extra(mac, "No macro recorded on the switcher.")));
    f.push(json!({"t": "knob", "x": 660, "y": 58, "r": 30, "why": "Moves the DVE; not from Relay."}));
    f.push(btn("rec", 720.0, 34.0, 56.0, 26.0, "REC", None, json!({"why": "Recording is started on the switcher."})));
    f.push(btn("onair", 786.0, 34.0, 56.0, 26.0, "ON AIR", None, json!({"why": "Streaming is started on the switcher."})));
    f.push(btn("stream", 852.0, 34.0, 56.0, 26.0, "STREAM", None, json!({"why": "Streaming is started on the switcher."})));
    f.push(json!({"t": "text", "x": 24, "y": 300, "label": title, "cls": "hw-brand"}));
    let step = if inputs > 4 { 50.0 } else { 60.0 };
    for i in 1..=inputs {
        b.push(port(&format!("in{i}"), "hdmi", 14.0 + i as f64 * step, 54.0, &format!("HDMI {i}"), "in", json!({"input": i})));
    }
    b.push(port("out0", "hdmi", 490.0, 54.0, "OUT 1", "out", json!({"out": 0})));
    if inputs > 4 {
        b.push(port("out1", "hdmi", 545.0, 54.0, "OUT 2", "out", json!({"out": 1})));
    }
    b.push(port("mic1", "mini", 610.0, 54.0, "MIC 1", "in", none()));
    b.push(port("mic2", "mini", 660.0, 54.0, "MIC 2", "in", none()));
    if inputs > 4 {
        b.push(port("hs", "mini", 714.0, 54.0, "HEADSET", "", none()));
    }
    b.push(port("eth", "eth", 776.0, 54.0, "ETHERNET", "", json!({"net": 1})));
    b.push(port("usb1", "usb", 834.0, 54.0, "USB-C 1", "", none()));
    if inputs > 4 {
        b.push(port("usb2", "usb", 882.0, 54.0, "USB-C 2", "", none()));
    }
    b.push(port("pwr", "barrel", 930.0, 54.0, "12V", "", json!({"power": 1})));
    json!({"form": "desk", "front": {"w": 960, "h": 320, "items": f}, "back": {"w": 960, "h": 110, "items": b}})
}

// ----------------------------------------------------------------------------------------------------------------------------- HyperDeck
fn deck(v: &View) -> Value {
    let (mut f, mut b): (Vec<Value>, Vec<Value>) = (Vec::new(), Vec::new());
    let elsewhere = "Relay records, stops and plays; pick clips on the deck.";
    f.push(json!({"t": "lcd", "x": 40, "y": 12, "w": 168, "h": 64, "key": "deck"}));
    f.push(json!({"t": "slot", "x": 228, "y": 18, "w": 128, "h": 14, "label": "SLOT 1", "slot": 1}));
    f.push(json!({"t": "slot", "x": 228, "y": 48, "w": 128, "h": 14, "label": "SLOT 2", "slot": 2}));
    f.push(btn("prev", 420.0, 26.0, 46.0, 34.0, "⏮", None, json!({"why": elsewhere})));
    f.push(btn("rec", 476.0, 26.0, 46.0, 34.0, "REC", Some("record"), json!({"tone": "rec"})));
    f.push(btn("stop", 532.0, 26.0, 46.0, 34.0, "STOP", Some("stop"), none()));
    f.push(btn("play", 588.0, 26.0, 46.0, 34.0, "PLAY", Some("play"), none()));
    f.push(btn("next", 644.0, 26.0, 46.0, 34.0, "⏭", None, json!({"why": elsewhere})));
    let why = if v.remote { "Remote is on, so Relay can control the deck." } else { "Remote is off on the deck: Relay can look but not control it." };
    f.push(btn("rem", 712.0, 26.0, 46.0, 34.0, "REM", None, json!({"lit": v.remote, "why": why})));
    f.push(json!({"t": "knob", "x": 860, "y": 44, "r": 30, "why": "Jog and shuttle are on the deck."}));
    f.push(json!({"t": "text", "x": 228, "y": 80, "label": if v.product.is_empty() { "HyperDeck" } else { v.product.as_str() }, "cls": "hw-brand"}));
    b.push(port("sdiin", "sdi", 90.0, 44.0, "SDI IN", "in", json!({"rec": 1})));
    b.push(port("sdiout", "sdi", 140.0, 44.0, "SDI OUT", "out", none()));
    b.push(port("hdmiin", "hdmi", 210.0, 44.0, "HDMI IN", "in", none()));
    b.push(port("hdmiout", "hdmi", 270.0, 44.0, "HDMI OUT", "out", none()));
    b.push(port("ref", "sdi", 340.0, 44.0, "REF IN", "in", none()));
    b.push(port("tcin", "xlr", 400.0, 44.0, "TC IN", "in", none()));
    b.push(port("tcout", "xlr", 450.0, 44.0, "TC OUT", "out", none()));
    b.push(port("eth", "eth", 560.0, 44.0, "ETHERNET", "", json!({"net": 1})));
    b.push(port("usb", "usb", 620.0, 44.0, "USB-C", "", none()));
    b.push(port("pwr", "iec", 860.0, 44.0, "AC", "", json!({"power": 1})));
    json!({"form": "rack", "u": 1, "front": {"w": 960, "h": 88, "items": f}, "back": {"w": 960, "h": 88, "items": b}})
}

// ---------------------------------------------------------------------------------------------------------------------------- Videohub
fn hub(v: &View) -> Value {
    let (mut f, mut b): (Vec<Value>, Vec<Value>) = (Vec::new(), Vec::new());
    let (nin, nout) = (v.n_inputs.max(1), v.n_outputs.max(1));
    let (cols, step, x0) = if nout > 12 { (10, 44.0, 250.0) } else { (12, 38.0, 250.0) };
    let rows = (nout + cols - 1) / cols;
    let u = (if rows > 2 { ((rows * 40 + 24) as f64 / 88.0).ceil() as i64 } else { 1 }).max(if nin.max(nout) > 12 { 2 } else { 1 });
    let h = 88.0 * u as f64;
    f.push(json!({"t": "lcd", "x": 40, "y": 12, "w": 160, "h": h - 24.0, "key": "hub"}));
    f.push(cap(x0 - 8.0, 32.0, "OUT", "end"));
    for i in 1..=nout {
        let (row, col) = ((i - 1) / cols, (i - 1) % cols);
        f.push(btn(&format!("dst{i}"), x0 + col as f64 * step, 12.0 + row as f64 * 40.0, step - 6.0, 30.0, &i.to_string(), Some(&format!("dst:{i}")), json!({"dst": i})));
    }
    let x1 = x0 + cols as f64 * step + 18.0;
    f.push(btn("take", x1, 12.0, 56.0, 30.0, "TAKE", Some("take"), json!({"big": 1})));
    f.push(btn("lock", x1, 52.0, 56.0, 30.0, "LOCK", Some("lock"), json!({"manage": 1})));
    f.push(json!({"t": "knob", "x": (x1 + 110.0).min(900.0), "y": h / 2.0, "r": 26, "why": "Choose the input in Relay: click it on the back, or pick it in the side panel."}));
    let (bx0, bstep) = (70.0, 40f64.min(760.0 / nin.max(nout) as f64));
    let compact = bstep < 30.0;
    for k in 1..=nin {
        b.push(port(&format!("in{k}"), "sdi", bx0 + (k - 1) as f64 * bstep, h * 0.3, &k.to_string(), "in", json!({"input": k, "compact": 1, "tiny": compact})));
    }
    for k in 1..=nout {
        b.push(port(&format!("out{k}"), "sdi", bx0 + (k - 1) as f64 * bstep, h * 0.74, &k.to_string(), "out", json!({"out": k, "compact": 1, "tiny": compact})));
    }
    b.push(cap(40.0, h * 0.3 + 4.0, "IN", "end"));
    b.push(cap(40.0, h * 0.74 + 4.0, "OUT", "end"));
    b.push(port("ref", "sdi", 860.0, h * 0.3, "REF", "in", json!({"compact": 1})));
    b.push(port("eth", "eth", 860.0, h * 0.74, "ETH", "", json!({"compact": 1, "net": 1})));
    b.push(port("pwr", "iec", 920.0, h / 2.0, "AC", "", json!({"compact": 1, "power": 1})));
    json!({"form": "rack", "u": u, "front": {"w": 960, "h": h, "items": f}, "back": {"w": 960, "h": h, "items": b}})
}

// -------------------------------------------------------------------------------------------------------------------- picking a drawing
/// The drawing a device gets when none is chosen, from its kind and product name.
pub fn auto(kind: &str, product: &str, model: &str) -> &'static str {
    let text = format!("{product} {model}").to_lowercase();
    match kind {
        "hyperdeck" => "hyperdeck-studio",
        "videohub" => "videohub",
        _ if text.contains("television studio hd8") || text.contains("tvs hd8") => "tvs-hd8",
        _ if text.contains("mini extreme") => "mini-extreme",
        _ if text.contains("atem mini") => "mini-pro",
        _ => "atem-rack",
    }
}

/// What a drawing needs from a device snapshot.
pub fn view(dev: &Value) -> View {
    let inputs: BTreeMap<i64, String> = dev["inputs"].as_array().into_iter().flatten().filter_map(|i| Some((i["id"].as_i64()?, i["name"].as_str()?.to_owned()))).collect();
    let product = dev["product"].as_str().filter(|p| !p.is_empty()).or(dev["model"].as_str()).unwrap_or("").to_owned();
    View {
        kind: dev["kind"].as_str().unwrap_or("").to_owned(),
        product,
        external: inputs.keys().filter(|i| (1..=40).contains(*i)).count() as i64,
        inputs,
        dsk: dev["downstream_keyers"].as_i64().unwrap_or(0),
        macros: dev["macros"].as_array().cloned().unwrap_or_default(),
        remote: dev["hyperdeck"]["remote_enabled"] != json!(false),
        n_inputs: dev["videohub"]["inputs"].as_array().map_or(0, |a| a.len() as i64),
        n_outputs: dev["videohub"]["outputs"].as_array().map_or(0, |a| a.len() as i64),
    }
}

/// The drawing a snapshot is drawn as: the one chosen, else the automatic one.
pub fn drawing_of(dev: &Value) -> &'static str {
    let chosen = dev["drawing"].as_str().unwrap_or("");
    DRAWINGS.iter().map(|(k, _)| *k).find(|k| *k == chosen).unwrap_or_else(|| auto(dev["kind"].as_str().unwrap_or(""), dev["product"].as_str().unwrap_or(""), dev["model"].as_str().unwrap_or("")))
}

/// Both faces of a device, from its snapshot.
pub fn spec(dev: &Value) -> Value {
    let v = view(dev);
    match drawing_of(dev) {
        "tvs-hd8" => tvs(&v, 8, "ATEM Television Studio HD8"),
        "atem-rack" => tvs(&v, (if v.external == 0 { 8 } else { v.external }).clamp(4, 40), if v.product.is_empty() { "ATEM switcher" } else { v.product.as_str() }),
        "mini-extreme" => mini(&v, 8, "ATEM Mini Extreme"),
        "mini-pro" => mini(&v, 4, if v.product.is_empty() { "ATEM Mini" } else { v.product.as_str() }),
        "hyperdeck-studio" => deck(&v),
        _ => hub(&v),
    }
}

fn port_kind(kind: &str) -> &'static str {
    match kind {
        "sdi" => "sdi",
        "hdmi" => "hdmi",
        "eth" => "eth",
        "usb" => "usb",
        "xlr" => "xlr",
        "mini" => "trs",
        "iec" => "iec",
        "barrel" => "dc",
        _ => "other",
    }
}

/// Every connector on the back, as a gear feed reports ports.
pub fn connectors(face: &Value) -> Vec<Value> {
    face["back"]["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|it| it["t"] == "port")
        .map(|it| {
            let direction = match it["dir"].as_str().unwrap_or("") {
                "in" => "in",
                "out" => "out",
                _ => "both",
            };
            json!({"key": it["id"], "kind": port_kind(it["kind"].as_str().unwrap_or("")), "direction": direction, "gear_name": it["label"]})
        })
        .collect()
}
