//! The network map's rules (#767, `app/network_map.py`): what every source says about the devices on the network, merged into
//! one list, and what is worth a look. Pure functions of what the sources give; the registry and the sockets are elsewhere.

use std::collections::{HashMap, HashSet};
use std::net::IpAddr;

use serde_json::{json, Map, Value};

use crate::gear::{net_keys, Port, Reported};

pub const NAME_MAX: usize = 60;
pub const NOTE_MAX: usize = 300;
pub const PLACE_MAX: usize = 40;
pub const MAX_LABELS: usize = 2000;
/// As many as there can be racks (`gear::MAX_RACKS`), so none the Racks page holds is passed over.
pub const MAX_PLACES: usize = 200;
pub const MAX_PLACED: usize = 200;
/// A switch past this share of its PoE budget is listed under Needs a look.
pub const POE_NEAR: f64 = 0.85;
const KINDS: [&str; 8] = ["gateway", "switch", "ap", "client", "relay", "camera", "av", "other"];
pub const SWITCHES: [&str; 3] = ["gateway", "switch", "ap"];
/// The one network port of a device that reports no ports of its own.
pub const UPLINK_KEY: &str = "eth";

fn text(v: &Value, n: usize) -> String {
    v.as_str().map_or_default(|s| s.trim().chars().take(n).collect())
}

pub fn mac_of(v: &Value) -> String {
    let s = text(v, 24).to_lowercase().replace('-', ":");
    let ok = s.split(':').count() == 6 && s.split(':').all(|p| p.len() == 2 && p.bytes().all(|b| b.is_ascii_hexdigit()));
    if ok {
        s
    } else {
        String::new()
    }
}

fn ip_text(raw: &str) -> String {
    raw.trim().parse::<IpAddr>().map_or_default(|a| a.to_string())
}

fn host_of(v: &Value) -> String {
    let h = text(v, 80).to_lowercase();
    let h = h.trim_end_matches('.');
    h.strip_suffix(".local").unwrap_or(h).to_owned()
}

fn tags(v: &Value, most: usize) -> Vec<String> {
    v.as_array().into_iter().flatten().map(|t| text(t, 40)).filter(|t| !t.is_empty()).take(most).collect()
}

fn port_of(raw: &Value) -> Option<Value> {
    let port = raw["port"].as_i64()?;
    let truth = |k: &str| match &raw[k] {
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        _ => false,
    };
    Some(json!({"port": port, "name": text(&raw["name"], 40), "up": truth("up"), "speed": raw["speed"].as_f64(),
        "poe_w": raw["poe_w"].as_f64(), "errors": raw["errors"].as_i64().unwrap_or(0), "use": raw["use"].as_f64(),
        "client": text(&raw["client"], 80), "client_mac": mac_of(&raw["client_mac"]), "warn": text(&raw["warn"], 160),
        "uplink": truth("uplink")}))
}

/// One device from a source in the shape the merge uses; `None` when it has no way to be told apart.
pub fn clean_device(raw: &Value) -> Option<Value> {
    raw.as_object()?;
    let mut ips: Vec<String> = Vec::new();
    for v in std::iter::once(&raw["ip"]).chain(raw["ips"].as_array().into_iter().flatten()) {
        let ip = ip_text(&text(v, 45));
        if !ip.is_empty() && !ips.contains(&ip) {
            ips.push(ip);
        }
    }
    let (mac, host) = (mac_of(&raw["mac"]), host_of(&raw["host"]));
    if mac.is_empty() && ips.is_empty() && host.is_empty() {
        return None;
    }
    let kind = raw["kind"].as_str().filter(|k| KINDS.contains(k)).unwrap_or("");
    let ports: Vec<Value> = raw["ports"].as_array().into_iter().flatten().take(64).filter_map(port_of).collect();
    Some(json!({"mac": mac, "ips": ips, "host": host, "name": text(&raw["name"], 80), "kind": kind,
        "ndi": raw["ndi"].as_bool(), "dante": raw["dante"].as_bool(), "uplink_mac": mac_of(&raw["uplink_mac"]),
        "uplink_port": raw["uplink_port"].as_i64(), "port_name": text(&raw["port_name"], 40), "speed": raw["speed"].as_f64(),
        "poe_w": raw["poe_w"].as_f64(), "model": text(&raw["model"], 60), "poe_budget_w": raw["poe_budget_w"].as_f64(),
        "errors": raw["errors"].as_i64(), "tags": tags(&raw["tags"], 8), "identified_by": tags(&raw["identified_by"], 6),
        "offline": raw["offline"] == true, "missed": raw["missed"] == true, "last_seen": raw["last_seen"].as_u64(), "ports": ports}))
}

/// One source's devices, in priority order: the first to give a name or a kind wins.
pub struct Source {
    pub id: String,
    pub label: String,
    /// Seconds since its last good read, when it is not answering now.
    pub stale: Option<u64>,
    pub devices: Vec<Value>,
}

#[derive(Default)]
struct Dev {
    row: Map<String, Value>,
    /// `ndi` and `dante`: what each source label says.
    says: [Vec<(String, bool)>; 2],
}

fn blank() -> Dev {
    let row = json!({"id": "", "mac": "", "ips": [], "host": "", "name": "", "kind": "", "ndi": null, "dante": null,
        "uplink_mac": "", "uplink_port": null, "port_name": "", "speed": null, "poe_w": null, "errors": null, "model": "",
        "poe_budget_w": null, "tags": [], "identified_by": [], "ports": [], "seen_by": [], "stale_by": [], "missed_by": [], "last_seen": null, "notes": []});
    Dev { row: row.as_object().cloned().unwrap_or_default(), says: Default::default() }
}

fn push_new(row: &mut Map<String, Value>, key: &str, value: &Value) {
    if let Some(list) = row.get_mut(key).and_then(Value::as_array_mut) {
        if !list.contains(value) {
            list.push(value.clone());
        }
    }
}

fn s<'a>(row: &'a Map<String, Value>, key: &str) -> &'a str {
    row.get(key).and_then(Value::as_str).unwrap_or("")
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect()
}

fn fold(dev: &mut Dev, d: &Value, src: &Source) {
    // A source that only knows a device by its address (a client list names it by MAC) is not the name a later source gives it.
    let bare = |name: &str| {
        let own = s(&dev.row, "mac");
        name.eq_ignore_ascii_case(own) || dev.row.get("ips").and_then(Value::as_array).is_some_and(|ips| ips.iter().any(|i| i.as_str() == Some(name)))
    };
    if !s(&dev.row, "name").is_empty() && bare(s(&dev.row, "name")) && d["name"].as_str().is_some_and(|n| !n.is_empty() && !bare(n) && !n.eq_ignore_ascii_case(&mac_of(&d["mac"]))) {
        dev.row.insert("name".into(), d["name"].clone());
    }
    for key in ["mac", "host", "name", "kind", "uplink_mac", "port_name", "model"] {
        if s(&dev.row, key).is_empty() && d[key].as_str().is_some_and(|v| !v.is_empty()) {
            dev.row.insert(key.into(), d[key].clone());
        }
    }
    for key in ["uplink_port", "speed", "poe_w", "errors", "poe_budget_w"] {
        if dev.row.get(key).is_none_or(Value::is_null) && !d[key].is_null() {
            dev.row.insert(key.into(), d[key].clone());
        }
    }
    for key in ["ips", "tags", "identified_by"] {
        for v in d[key].as_array().into_iter().flatten() {
            push_new(&mut dev.row, key, v);
        }
    }
    if dev.row.get("ports").and_then(Value::as_array).is_none_or(Vec::is_empty) && d["ports"].as_array().is_some_and(|p| !p.is_empty()) {
        dev.row.insert("ports".into(), d["ports"].clone());
    }
    for (i, key) in ["ndi", "dante"].into_iter().enumerate() {
        if let Some(v) = d[key].as_bool() {
            match dev.says[i].iter_mut().find(|(l, _)| *l == src.label) {
                Some(said) => said.1 |= v,
                None => dev.says[i].push((src.label.clone(), v)),
            }
        }
    }
    // A module whose last read of the device failed says so, whatever another source last saw.
    if d["offline"] == true {
        dev.row.insert("offline".into(), json!(true));
    }
    push_new(&mut dev.row, "seen_by", &json!(src.id));
    // A source that reports from memory says when it last heard the device, and whether its latest look missed it.
    if d["missed"] == true {
        push_new(&mut dev.row, "missed_by", &json!(src.id));
    }
    if d["last_seen"].as_u64() > dev.row.get("last_seen").and_then(Value::as_u64) {
        dev.row.insert("last_seen".into(), d["last_seen"].clone());
    }
    if src.stale.is_some() {
        push_new(&mut dev.row, "stale_by", &json!(src.id));
    }
}

/// Devices are one when they share a MAC address, else an IP address, else a host name.
pub fn merge(sources: &[Source]) -> Vec<Value> {
    let mut out: Vec<Dev> = Vec::new();
    let (mut by_mac, mut by_ip, mut by_host) = (HashMap::new(), HashMap::new(), HashMap::new());
    for src in sources {
        for raw in &src.devices {
            let Some(d) = clean_device(raw) else { continue };
            let mac = d["mac"].as_str().unwrap_or("").to_owned();
            let ips = strings(&d["ips"]);
            let host = d["host"].as_str().unwrap_or("").to_owned();
            let found = (!mac.is_empty())
                .then(|| by_mac.get(&mac))
                .flatten()
                .or_else(|| ips.iter().find_map(|i| by_ip.get(i)))
                .or_else(|| (!host.is_empty()).then(|| by_host.get(&host)).flatten())
                .copied();
            let at = found.unwrap_or_else(|| {
                out.push(blank());
                out.len() - 1
            });
            fold(&mut out[at], &d, src);
            let row = &out[at].row;
            if !s(row, "mac").is_empty() {
                by_mac.insert(s(row, "mac").to_owned(), at);
            }
            for ip in row.get("ips").map_or_default(strings) {
                by_ip.insert(ip, at);
            }
            if !s(row, "host").is_empty() {
                by_host.insert(s(row, "host").to_owned(), at);
            }
        }
    }
    let mut seen_ids: HashSet<String> = HashSet::new();
    let mut rows: Vec<Map<String, Value>> = Vec::new();
    for mut dev in out {
        for (i, (key, label)) in [("ndi", "NDI"), ("dante", "Dante")].into_iter().enumerate() {
            let yes: Vec<&str> = dev.says[i].iter().filter(|(_, v)| *v).map(|(l, _)| l.as_str()).collect();
            let no: Vec<&str> = dev.says[i].iter().filter(|(_, v)| !*v).map(|(l, _)| l.as_str()).collect();
            let value = if !yes.is_empty() { json!(true) } else if !no.is_empty() { json!(false) } else { Value::Null };
            dev.row.insert(key.into(), value);
            if !yes.is_empty() && !no.is_empty() {
                let note = json!(format!("{} say this is {label}; {} say it is not.", yes.join(", "), no.join(", ")));
                push_new(&mut dev.row, "notes", &note);
            }
        }
        let first_ip = dev.row.get("ips").and_then(|v| v[0].as_str()).unwrap_or("").to_owned();
        let (mac, host) = (s(&dev.row, "mac").to_owned(), s(&dev.row, "host").to_owned());
        let mut id = [&mac, &first_ip, &host].into_iter().find(|v| !v.is_empty()).cloned().unwrap_or_default();
        while seen_ids.contains(&id) {
            id.push('+'); // two merged rows can end up with one id: keep them apart
        }
        seen_ids.insert(id.clone());
        dev.row.insert("id".into(), json!(id));
        if s(&dev.row, "kind").is_empty() {
            let av = dev.row["ndi"] == json!(true) || dev.row["dante"] == json!(true);
            dev.row.insert("kind".into(), json!(if av { "av" } else { "client" }));
        }
        if s(&dev.row, "name").is_empty() {
            let name = [&host, &first_ip, &mac].into_iter().find(|v| !v.is_empty()).cloned().unwrap_or_default();
            dev.row.insert("name".into(), json!(name));
        }
        rows.push(dev.row);
    }
    let macs: HashMap<String, String> = rows.iter().filter(|r| !s(r, "mac").is_empty()).map(|r| (s(r, "mac").to_owned(), s(r, "id").to_owned())).collect();
    for row in &mut rows {
        let parent = macs.get(s(row, "uplink_mac")).filter(|p| p.as_str() != s(row, "id")).cloned().unwrap_or_default();
        row.insert("parent".into(), json!(parent));
    }
    rows.into_iter().map(Value::Object).collect()
}

fn network(cidr: &str) -> Option<(u32, u32)> {
    let (addr, bits) = cidr.split_once('/')?;
    let addr: std::net::Ipv4Addr = addr.parse().ok()?;
    let bits: u32 = bits.parse().ok().filter(|b| *b <= 32)?;
    let mask = u32::MAX.checked_shl(32 - bits).unwrap_or(0);
    Some((u32::from(addr) & mask, mask))
}

/// For a device no source placed behind a switch, the Relay port whose subnet holds its address. `ports` is `(id, ipv4 CIDRs)`.
pub fn assign_ports(devices: &mut [Value], ports: &[(String, Vec<String>)]) {
    let nets: Vec<(u32, u32, &str)> = ports.iter().flat_map(|(id, addrs)| addrs.iter().filter_map(move |a| network(a).map(|(n, m)| (n, m, id.as_str())))).collect();
    for dev in devices {
        let mut via = "";
        if dev["parent"].as_str().is_none_or(str::is_empty) && dev["kind"] != "relay" {
            via = strings(&dev["ips"])
                .iter()
                .filter_map(|ip| ip.parse::<std::net::Ipv4Addr>().ok())
                .find_map(|a| nets.iter().find(|(n, m, _)| u32::from(a) & m == *n).map(|(_, _, id)| *id))
                .unwrap_or("");
        }
        dev["via"] = json!(via);
    }
}

/// The gear keys of a merged device.
pub fn device_keys(d: &Value) -> Vec<String> {
    let host = d["host"].as_str().unwrap_or("");
    let mut out = net_keys(d["mac"].as_str().unwrap_or(""), &strings(&d["ips"]), host);
    if d["kind"] == "relay" {
        out.push("relay:this".into());
    }
    if d["dante"] == json!(true) && !host.is_empty() {
        out.push(format!("dante:{host}"));
    }
    out
}

/// A switch's ports as core ports report them: the key is its number.
pub fn reported_ports(d: &Value) -> Vec<Reported> {
    d["ports"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| {
            let name = p["name"].as_str().unwrap_or("");
            Some(Reported {
                key: p["port"].as_i64()?.to_string(),
                kind: if name.to_lowercase().contains("sfp") { "sfp" } else { "eth" }.to_owned(),
                direction: "both".to_owned(),
                gear_name: name.to_owned(),
                link_up: p["up"].as_bool(),
                speed_mbps: p["speed"].as_f64(),
                poe_w: p["poe_w"].as_f64(),
                errors: p["errors"].as_i64(),
            })
        })
        .collect()
}

/// A map id or `<switch id>#<port>`: `^[0-9a-z:.\-]{1,90}\+*(#\d{1,4})?$`.
pub fn valid_id(v: &str) -> bool {
    let (id, port) = match v.split_once('#') {
        Some((id, port)) => (id, Some(port)),
        None => (v, None),
    };
    let id = id.trim_end_matches('+');
    (1..=90).contains(&id.len())
        && id.bytes().all(|b| b.is_ascii_digit() || b.is_ascii_lowercase() || matches!(b, b':' | b'.' | b'-'))
        && port.is_none_or(|p| (1..=4).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit()))
}

/// The gear key a map id stands for, `None` for one that is not an id.
pub fn id_key(map_id: &str) -> Option<String> {
    if !valid_id(map_id) || map_id.contains('#') {
        return None;
    }
    let text = map_id.trim_end_matches('+');
    Some(if !mac_of(&json!(text)).is_empty() && !text.contains('-') {
        format!("mac:{text}")
    } else if !ip_text(text).is_empty() {
        format!("ip:{text}")
    } else {
        format!("host:{text}")
    })
}

/// The id the Network page uses for gear: the MAC, else an address, else a host name.
pub fn map_id(keys: &[String]) -> String {
    ["mac:", "ip:", "host:"].iter().find_map(|head| keys.iter().find_map(|k| k.strip_prefix(head))).unwrap_or("").to_owned()
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Place {
    pub name: String,
    pub gear: Vec<String>,
}

/// The closets an operator saved, tidied: empty names, repeats and ids that are not ids go.
pub fn clean_places(raw: &Value) -> Vec<Place> {
    let mut out: Vec<Place> = Vec::new();
    let (mut names, mut gear) = (HashSet::new(), HashSet::new());
    for p in raw.as_array().into_iter().flatten().filter(|p| p.is_object()) {
        let name = text(&p["name"], PLACE_MAX).split_whitespace().collect::<Vec<_>>().join(" ");
        if name.is_empty() || out.len() >= MAX_PLACES || !names.insert(name.to_lowercase()) {
            continue;
        }
        let ids = strings(&p["gear"]).into_iter().filter(|g| valid_id(g) && !g.contains('#') && gear.len() < MAX_PLACED && gear.insert(g.clone())).collect();
        out.push(Place { name, gear: ids });
    }
    out
}

/// Names and notes saved in config before they moved onto gear and ports.
pub fn clean_labels(raw: &Value, cap: usize, names: bool) -> Vec<(String, String)> {
    let items = raw.as_object().into_iter().flatten();
    items
        .filter_map(|(k, v)| {
            let mut t = text(v, cap);
            if names {
                t = t.split_whitespace().collect::<Vec<_>>().join(" ");
            }
            (valid_id(k) && !t.is_empty() && !(names && k.contains('#'))).then(|| (k.clone(), t))
        })
        .take(MAX_LABELS)
        .collect()
}

fn number(v: f64) -> String {
    // Python's `:g` for the values a PoE budget takes.
    let s = format!("{v:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// What is worth a look, worst first. Only from what the sources report; Relay itself probes nothing.
pub fn issues(devices: &[Value], sources: &[Value]) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    let by_mac: HashMap<&str, &Value> = devices.iter().filter_map(|d| d["mac"].as_str().filter(|m| !m.is_empty()).map(|m| (m, d))).collect();
    let name = |d: &Value| d["name"].as_str().unwrap_or("").to_owned();
    for g in devices.iter().filter(|g| g["kind"].as_str().is_some_and(|k| SWITCHES.contains(&k))) {
        for p in g["ports"].as_array().into_iter().flatten() {
            let Some(warn) = p["warn"].as_str().filter(|w| !w.is_empty()) else { continue };
            let who = by_mac.get(p["client_mac"].as_str().unwrap_or("")).copied();
            let named = who.map(&name).or_else(|| p["client"].as_str().filter(|c| !c.is_empty()).map(str::to_owned)).unwrap_or_else(|| format!("Port {}", p["port"]));
            out.push(json!({"level": "warn", "kind": "port", "title": format!("{named}: {} port {}", name(g), p["port"]), "detail": warn,
                "device": who.map_or(&g["id"], |w| &w["id"]), "port": p["port"], "switch": g["id"]}));
        }
        if let (Some(budget), Some(used)) = (g["poe_budget_w"].as_f64(), g["poe_w"].as_f64()) {
            if budget != 0.0 && used != 0.0 && used >= POE_NEAR * budget {
                out.push(json!({"level": "warn", "kind": "poe", "title": format!("{} is near its PoE limit", name(g)),
                    "detail": format!("{} of {} W in use. Another powered device on it may not start.", number(used), number(budget)),
                    "device": g["id"], "port": null, "switch": g["id"]}));
            }
        }
    }
    for d in devices {
        let seen = strings(&d["seen_by"]);
        let stale = strings(&d["stale_by"]);
        let old = (d["ndi"] == json!(true) || d["dante"] == json!(true)) && !seen.is_empty() && seen.iter().all(|s| stale.contains(s));
        if old || d["offline"] == json!(true) {
            let detail = if old { "Every source that saw it is showing an older read." } else { "Relay's last attempt to reach it failed." };
            out.push(json!({"level": "err", "kind": "offline", "title": format!("{} is not answering", name(d)),
                "detail": detail, "device": d["id"], "port": null, "switch": d["parent"]}));
        }
        for n in d["notes"].as_array().into_iter().flatten() {
            out.push(json!({"level": "info", "kind": "note", "title": name(d),"detail": n, "device": d["id"], "port": null, "switch": d["parent"]}));
        }
    }
    for src in sources {
        if src["on"] == json!(true) && src["error"].as_str().is_some_and(|e| !e.is_empty()) {
            out.push(json!({"level": "err", "kind": "source", "title": format!("{} is not answering", src["label"].as_str().unwrap_or("")),
                "detail": src["error"], "device": "", "port": null, "switch": ""}));
        }
    }
    out.sort_by_key(|i| match i["level"].as_str() {
        Some("err") => 0,
        Some("warn") => 1,
        _ => 2,
    });
    out
}

/// A switch's ports as the page draws them: what Relay keeps (a missing one too), with what the source says now about each.
pub fn drawn_ports(live: &Value, rows: &[Port]) -> Vec<Value> {
    let now: HashMap<String, &Value> = live.as_array().into_iter().flatten().filter_map(|p| Some((p["port"].as_i64()?.to_string(), p))).collect();
    rows.iter()
        .filter_map(|r| {
            let number: i64 = r.key.parse().ok().filter(|_| r.key.bytes().all(|b| b.is_ascii_digit()))?;
            let p = now.get(&r.key).and_then(|v| v.as_object()).cloned().unwrap_or_default();
            let get = |k: &str, or: Value| p.get(k).cloned().unwrap_or(or);
            let (client, client_mac, usage, warn, uplink) =
                (get("client", json!("")), get("client_mac", json!("")), get("use", Value::Null), get("warn", json!("")), get("uplink", json!(false)));
            let mut out = p.clone();
            let name = if r.name.is_empty() { &r.gear_name } else { &r.name };
            for (k, v) in json!({"port": number, "name": name, "up": r.link_up == Some(true), "link": r.link_up, "speed": r.speed_mbps,
                "poe_w": r.poe_w, "errors": r.errors.unwrap_or(0), "ref": crate::gear::port_ref(r.id), "gear_name": r.gear_name,
                "relay_name": r.name, "missing": r.missing, "client": client, "client_mac": client_mac, "use": usage, "warn": warn,
                "uplink": uplink})
            .as_object()
            .into_iter()
            .flatten()
            {
                out.insert(k.clone(), v.clone());
            }
            Some(Value::Object(out))
        })
        .collect()
}
