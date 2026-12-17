//! Turning the controller's answers into what Relay shows (`readings.py`, #358): internet health, the gear with its ports and firmware, Wi-Fi quality, the
//! console's change log, and NDI and Dante traffic. Pure functions over the JSON the controller sent. Everything stays a JSON object, so the page reads exactly
//! what it read.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{json, Map, Value};

use crate::controller::truthy;
use crate::settings::{clean_mac, text};

/// A link this full is worth a look.
pub const HOT: f64 = 0.70;
/// New errors on a port between two reads that are worth a warning.
pub const ERRORS_RISING: i64 = 10;

/// The last read's errors per port: `mac → port → errors`.
pub type Counters = BTreeMap<String, BTreeMap<i64, i64>>;

/// A number, never a boolean (`readings._n`).
fn n(v: &Value) -> Option<f64> {
    if let Value::Number(x) = v { x.as_f64() } else { None }
}

/// A number the console may send as text (PoE power, voltage and current come as `"4.20"`).
fn f(v: &Value) -> Option<f64> {
    match v {
        Value::String(s) => s.trim().parse::<f64>().ok(),
        other => n(other),
    }
}

fn t(v: &Value) -> String {
    text(v, 80)
}

/// Python's `a or b` over two optional numbers: a zero is not an answer.
fn or_n(a: Option<f64>, b: Option<f64>) -> Option<f64> {
    match a {
        Some(x) if x != 0.0 => a,
        _ => b,
    }
}

fn or_v<'a>(a: &'a Value, b: &'a Value) -> &'a Value {
    if truthy(a) { a } else { b }
}

fn num(x: Option<f64>) -> Value {
    x.map_or(Value::Null, |x| json!(x))
}

fn items(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}

fn py_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "None".to_owned(),
        Value::Bool(b) => if *b { "True" } else { "False" }.to_owned(),
        other => other.to_string(),
    }
}

/// Python's `int(x)` on a float: cut toward zero.
fn int(x: f64) -> i64 {
    x.trunc() as i64
}

/// Python's `round(x)`: halves go to the even number.
fn round(x: f64) -> i64 {
    x.round_ties_even() as i64
}

fn round_to(x: f64, places: i32) -> f64 {
    let k = 10f64.powi(places);
    (x * k).round_ties_even() / k
}

// ---------------------------------------------------------------- internet health
/// Now: throughput, latency, drops and availability of the WAN, from stat/health's `www` and `wan`.
pub fn internet(health: &[Value]) -> Value {
    let empty = json!({});
    let sub = |name: &str| health.iter().find(|x| x["subsystem"] == json!(name)).unwrap_or(&empty);
    let (www, wan) = (sub("www"), sub("wan"));
    let up = if wan["uptime_stats"].is_object() { wan["uptime_stats"]["WAN"].clone() } else { Value::Null };
    let up = if truthy(&up) { up } else { json!({}) };
    let monitors: Vec<Value> = items(&up["monitors"]).filter(|m| m.is_object()).map(|m| json!({"target": text(&m["target"], 60), "latency_ms": num(n(&m["latency_average"])), "availability": num(n(&m["availability"]))})).collect();
    let rx = or_n(n(&www["rx_bytes-r"]), n(&wan["rx_bytes-r"]));
    let tx = or_n(n(&www["tx_bytes-r"]), n(&wan["tx_bytes-r"]));
    let status = text(or_v(&www["status"], &wan["status"]), 20);
    json!({
        "status": if status.is_empty() { "unknown".to_owned() } else { status },
        "isp": t(or_v(&wan["isp_name"], &wan["isp_organization"])),
        "down_bps": num(rx.map(|x| x * 8.0)),
        "up_bps": num(tx.map(|x| x * 8.0)),
        "latency_ms": num(n(&www["latency"])),
        "drops": num(n(&www["drops"])),
        "availability": num(n(&up["availability"])),
        "uptime_s": num(n(&www["uptime"])),
        "speedtest": {"down_mbps": num(n(&www["xput_down"])), "up_mbps": num(n(&www["xput_up"])), "ping_ms": num(n(&www["speedtest_ping"])), "at": num(n(&www["speedtest_lastrun"]))},
        "monitors": monitors,
    })
}

pub fn speedtests(rows: &[Value]) -> Vec<Value> {
    let mut out: Vec<(f64, Value)> = rows
        .iter()
        .map(|r| {
            let at = n(&r["time"]).unwrap_or(0.0) / 1000.0;
            (at, json!({"at": at, "down_mbps": num(n(&r["xput_download"])), "up_mbps": num(n(&r["xput_upload"])), "ping_ms": num(n(&r["latency"]))}))
        })
        .filter(|(at, _)| *at != 0.0)
        .collect();
    out.sort_by(|a, b| b.0.total_cmp(&a.0));
    out.into_iter().map(|(_, v)| v).collect()
}

/// The controller's own 5-minute WAN report: bytes per 5 minutes become average bits per second.
pub fn wan_report(rows: &[Value]) -> Vec<Value> {
    let mut out: Vec<(f64, Value)> = Vec::new();
    for r in rows {
        let at = n(&r["time"]).unwrap_or(0.0) / 1000.0;
        if at != 0.0 {
            let (rx, tx) = (n(&r["wan-rx_bytes"]), n(&r["wan-tx_bytes"]));
            out.push((at, json!({"at": at, "down_bps": num(rx.map(|x| x * 8.0 / 300.0)), "up_bps": num(tx.map(|x| x * 8.0 / 300.0)), "latency_ms": num(n(&r["latency_avg"])), "clients": num(n(&r["num_sta"]))})));
        }
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out.into_iter().map(|(_, v)| v).collect()
}

// ---------------------------------------------------------------- gear, ports and firmware
fn kind_of(v: &Value) -> String {
    let s = py_str(v);
    match s.as_str() {
        "udm" | "ugw" | "uxg" => "gateway".to_owned(),
        "usw" => "switch".to_owned(),
        "uap" => "access point".to_owned(),
        _ => if truthy(v) { s } else { String::new() },
    }
}

/// `speed_caps` is a bit mask: 10/100/1000 half and full, then 2.5G, 5G, 10G. The fastest it can do.
fn max_speed(caps: &Value) -> Option<i64> {
    let caps = caps.as_i64().filter(|c| *c > 0)?;
    [(1 << 12, 10000), (1 << 11, 5000), (1 << 10, 2500), (1 << 5, 1000), (1 << 4, 1000), (1 << 3, 100), (1 << 2, 100), (1 << 1, 10), (1, 10)].into_iter().find(|(bit, _)| caps & bit != 0).map(|(_, mbps)| mbps)
}

fn state_is_one(v: &Value) -> bool {
    matches!(v, Value::Bool(true)) || n(v) == Some(1.0)
}

/// Each switch, AP and gateway: firmware, ports (what is plugged in, speed, PoE, traffic, new errors) and the warnings worth showing. `before` is the last
/// read's port counters, for errors rising.
pub fn gear(devices: &[Value], clients: &[Value], before: &Counters) -> Vec<Value> {
    let mut on_port: BTreeMap<(String, i64), &Value> = BTreeMap::new();
    for c in clients {
        if truthy(&c["wired"]) && truthy(&c["uplink"]) {
            if let (Some(up), Some(port)) = (c["uplink"].as_str(), c["port"].as_i64()) {
                on_port.insert((up.to_owned(), port), c);
            }
        }
    }
    let mut out: Vec<Value> = Vec::new();
    for d in devices {
        let mac = clean_mac(&d["mac"]);
        if mac.is_empty() {
            continue;
        }
        let name = Some(t(&d["name"])).filter(|s| !s.is_empty()).or_else(|| Some(t(&d["model"])).filter(|s| !s.is_empty())).unwrap_or_else(|| mac.clone());
        let (mut ports, mut warns): (Vec<Value>, Vec<String>) = (Vec::new(), Vec::new());
        let empty = json!({});
        let uplink = if d["uplink"].is_object() { &d["uplink"] } else { &empty };
        for p in items(&d["port_table"]) {
            let Some(idx) = p["port_idx"].as_i64() else { continue };
            let up = truthy(&p["up"]);
            let speed = if up { n(&p["speed"]) } else { None };
            let best = max_speed(&p["speed_caps"]);
            let errors = int(n(&p["rx_errors"]).unwrap_or(0.0) + n(&p["tx_errors"]).unwrap_or(0.0));
            let prev = before.get(&mac).and_then(|m| m.get(&idx)).copied();
            let new_errors = match prev {
                Some(prev) if errors >= prev => errors - prev,
                _ => 0,
            };
            let rate = (n(&p["rx_bytes-r"]).unwrap_or(0.0) + n(&p["tx_bytes-r"]).unwrap_or(0.0)) * 8.0;
            let speed_set = speed.filter(|s| *s != 0.0);
            let usage = speed_set.map(|s| rate / (s * 1_000_000.0));
            let who = on_port.get(&(mac.clone(), idx)).copied();
            let duplex = if up { Some(truthy(&p["full_duplex"])) } else { None };
            let poe = p.get("poe_enable").map(truthy);
            let poe_w = f(&p["poe_power"]);
            let poe_good = p.get("poe_good").cloned();
            let warn = if let (true, Some(s), Some(b)) = (up, speed_set, best) {
                if s < b as f64 && s <= 100.0 { format!("Linked at {} Mbps; the port can do {b} Mbps. Check the cable.", int(s)) } else { String::new() }
            } else {
                String::new()
            };
            let warn = if !warn.is_empty() {
                warn
            } else if up && duplex == Some(false) {
                "Linked at half duplex. Check the cable and the other end's settings.".to_owned()
            } else if poe == Some(true) && poe_good == Some(Value::Bool(false)) && up {
                "Power over Ethernet is on but the device is not drawing power properly.".to_owned()
            } else if new_errors >= ERRORS_RISING {
                format!("{new_errors} new errors since the last read. Check the cable.")
            } else if let Some(u) = usage.filter(|u| *u >= HOT) {
                format!("{}% used.", round(u * 100.0))
            } else {
                String::new()
            };
            if !warn.is_empty() {
                warns.push(format!("{name} port {idx}: {warn}"));
            }
            let client = who.map_or_default(|w| py_str(or_v(&w["name"], or_v(&w["hostname"], &w["mac"]))));
            ports.push(json!({
                "port": idx, "name": text(&p["name"], 40), "up": up, "speed": num(speed), "best": best, "duplex": duplex, "uplink": truthy(&p["is_uplink"]),
                "poe": poe, "poe_w": num(poe_w), "poe_good": poe_good, "bps": rate, "use": num(usage.map(|u| round_to(u, 3))), "errors": errors,
                "new_errors": new_errors, "client": client, "client_mac": who.map(|w| w["mac"].clone()).unwrap_or(json!("")), "warn": warn,
            }));
        }
        let version = text(or_v(&d["version"], &d["displayable_version"]), 40);
        let target = text(&d["upgrade_to_firmware"], 40);
        let upgradable = truthy(&d["upgradable"]);
        let poe_total: f64 = ports.iter().map(|p| p["poe_w"].as_f64().unwrap_or(0.0)).sum();
        let any_poe = ports.iter().any(|p| p["poe_w"].as_f64().is_some_and(|w| w != 0.0));
        // A gateway's `ip` is its address on the internet side; the one the network reaches it at is `lan_ip`.
        let address = Some(text(&d["lan_ip"], 45)).filter(|a| !a.is_empty()).unwrap_or_else(|| text(&d["ip"], 45));
        out.push(json!({
            "mac": mac, "name": name, "model": t(&d["model"]), "kind": kind_of(&d["type"]),
            "ip": address, "online": state_is_one(&d["state"]), "version": version,
            "update": if upgradable && !target.is_empty() { target } else if upgradable { "available".to_owned() } else { String::new() },
            "uptime_s": num(n(&d["uptime"])),
            "uplink": if truthy(uplink) { json!({"to": t(&uplink["uplink_device_name"]), "port": uplink["uplink_remote_port"].clone(), "speed": num(n(&uplink["speed"])), "type": text(&uplink["type"], 20)}) } else { Value::Null },
            "poe_w": if any_poe { json!(round_to(poe_total, 1)) } else { Value::Null },
            "poe_budget_w": num(n(&d["total_max_power"])),
            "ports": ports, "warnings": warns,
            "radios": radios(d),
        }));
    }
    let rank = |k: &str| match k {
        "gateway" => 0,
        "switch" => 1,
        "access point" => 2,
        _ => 3,
    };
    out.sort_by_key(|g| (rank(g["kind"].as_str().unwrap_or("")), g["name"].as_str().unwrap_or("").to_lowercase()));
    out
}

pub fn counters(gear_list: &[Value]) -> Counters {
    gear_list
        .iter()
        .map(|g| (g["mac"].as_str().unwrap_or("").to_owned(), items(&g["ports"]).filter_map(|p| Some((p["port"].as_i64()?, p["errors"].as_i64()?))).collect()))
        .collect()
}

// ---------------------------------------------------------------- Wi-Fi quality
fn band(v: &Value) -> String {
    match py_str(v).as_str() {
        "ng" => "2.4 GHz".to_owned(),
        "na" => "5 GHz".to_owned(),
        "6e" => "6 GHz".to_owned(),
        other => if truthy(v) { other.to_owned() } else { String::new() },
    }
}

pub fn radios(d: &Value) -> Vec<Value> {
    items(&d["radio_table_stats"])
        .filter(|r| r.is_object())
        .map(|r| {
            json!({"band": band(&r["radio"]), "channel": r["channel"].clone(), "clients": int(n(&r["num_sta"]).unwrap_or(0.0)), "busy_pct": num(n(&r["cu_total"])),
                   "retries_pct": num(n(&r["tx_retries_pct"])), "satisfaction": num(n(&r["satisfaction"]).filter(|s| *s >= 0.0)), "power_dbm": num(n(&r["tx_power"]))})
        })
        .collect()
}

fn same_value(a: &Value, b: &Value) -> bool {
    match (n(a), n(b)) {
        (Some(x), Some(y)) => x == y,
        _ => a == b,
    }
}

/// Per AP radio: channel, how busy it is, retries, and how many other networks share the channel; and the clients with the weakest signal.
pub fn wifi(gear_list: &[Value], clients: &[Value], neighbours: &[Value]) -> Value {
    let mut aps: Vec<Value> = Vec::new();
    for g in gear_list {
        for r in items(&g["radios"]) {
            let same = neighbours.iter().filter(|x| same_value(&x["channel"], &r["channel"]) && !truthy(&x["is_ubnt"])).count();
            let (busy, retries) = (r["busy_pct"].as_f64(), r["retries_pct"].as_f64());
            let warn = if let Some(b) = busy.filter(|b| *b >= 70.0) {
                format!("Channel {} is {}% busy.", py_str(&r["channel"]), int(b))
            } else if let Some(x) = retries.filter(|x| *x >= 20.0) {
                format!("{}% of transmissions are retried.", int(x))
            } else {
                String::new()
            };
            let mut row = r.as_object().cloned().unwrap_or_default();
            row.insert("ap".into(), g["name"].clone());
            row.insert("neighbours".into(), json!(same));
            row.insert("warn".into(), json!(warn));
            aps.push(Value::Object(row));
        }
    }
    let mut weak: Vec<&Value> = clients.iter().filter(|c| !truthy(&c["wired"]) && c["signal"].is_i64()).collect();
    weak.sort_by_key(|c| c["signal"].as_i64().unwrap_or(0));
    let weak: Vec<Value> = weak
        .into_iter()
        .take(10)
        .map(|c| json!({"name": py_str(or_v(&c["name"], or_v(&c["hostname"], &c["mac"]))), "signal": c["signal"].clone(), "ap": c["uplink_name"].as_str().unwrap_or(""), "ssid": c["ssid"].as_str().unwrap_or("")}))
        .collect();
    json!({"radios": aps, "weak": weak, "neighbours": neighbours.len()})
}

// ---------------------------------------------------------------- the console's change log
static PLACE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{([A-Z_]+)\}").unwrap_or_else(|_| unreachable!("a fixed pattern")));
static EMPTY_OR_RUN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\(\s*\)|\s{2,}").unwrap_or_else(|_| unreachable!("a fixed pattern")));
static BEFORE_STOP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+([.,)])").unwrap_or_else(|_| unreachable!("a fixed pattern")));
static SOURCE_IP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*Source IP:\s*\.?$").unwrap_or_else(|_| unreachable!("a fixed pattern")));

/// The console's admin activity (v2 `system-log/admin-activity` on Network 10): sign-ins (`ADMIN_ACCESS`, with `admin.name`, `platform`, `ip`) and setting
/// changes (`meta.actor`, `meta.section`, `meta.display_property_*`, and `updates` with the property changed). `message` is a template (`{ADMIN} made a change to
/// {SETTING_NAME} ...`), filled here from those fields; a placeholder with nothing to fill it is dropped.
pub fn changes(rows: &[Value]) -> Vec<Value> {
    let empty = json!({});
    let mut out: Vec<(f64, Value)> = Vec::new();
    for r in rows {
        let meta = if r["meta"].is_object() { &r["meta"] } else { &empty };
        let admin = if r["admin"].is_object() { &r["admin"] } else { &empty };
        let props: Vec<String> = items(&r["updates"]).filter(|u| u.is_object() && truthy(&u["property"])).map(|u| text(&u["property"], 60)).collect();
        let who = text(or_v(&meta["actor"], &admin["name"]), 60);
        let setting = Some(text(&meta["display_property_name"], 60)).filter(|s| !s.is_empty()).unwrap_or_else(|| props.iter().take(3).cloned().collect::<Vec<_>>().join(", "));
        let section = text(&meta["section"], 40).to_lowercase();
        let object = text(&meta["display_property_value"], 80);
        let fill: BTreeMap<&str, String> = BTreeMap::from([("ADMIN", who.clone()), ("PLATFORM", text(&r["platform"], 30)), ("IP", text(&r["ip"], 45)), ("SECTION", section.clone()), ("OBJECT", object.clone()), ("SETTING_NAME", setting)]);
        let message = text(&r["message"], 300);
        let filled = PLACE.replace_all(&message, |m: &regex::Captures| fill.get(&m[1]).cloned().unwrap_or_default()).into_owned();
        let spaced = EMPTY_OR_RUN.replace_all(&filled, " ").into_owned();
        let tight = BEFORE_STOP.replace_all(&spaced, "$1").trim().to_owned();
        let trimmed = SOURCE_IP.replace_all(&tight, ".").replace("..", ".");
        let at = n(&r["timestamp"]).unwrap_or(0.0) / 1000.0;
        out.push((at, json!({"at": at, "key": text(&r["key"], 60), "text": trimmed, "who": who, "section": section, "what": object, "properties": props.iter().take(10).collect::<Vec<_>>(), "change": r["key"] != json!("ADMIN_ACCESS")})));
    }
    out.sort_by(|a, b| b.0.total_cmp(&a.0));
    out.into_iter().map(|(_, v)| v).collect()
}

// ---------------------------------------------------------------- NDI and Dante
const DANTE_UDP: [i64; 12] = [4440, 4444, 4455, 8700, 8701, 8702, 8703, 8704, 8705, 8706, 8708, 8800];

/// `"ptp"`, `"dante"`, `"ndi"` or `""` for a flow's protocol and ports.
pub fn flow_kind(proto: &str, sport: Option<i64>, dport: Option<i64>) -> &'static str {
    let ports: Vec<i64> = [sport, dport].into_iter().flatten().collect();
    if proto == "UDP" && ports.iter().any(|p| matches!(p, 319 | 320)) {
        return "ptp";
    }
    if proto == "UDP" && ports.iter().any(|p| DANTE_UDP.contains(p) || (14336..14601).contains(p)) {
        return "dante";
    }
    if matches!(proto, "TCP" | "UDP") && ports.iter().any(|p| (5960..6000).contains(p)) {
        return "ndi";
    }
    ""
}

/// Which clients carry NDI or Dante, from the console's traffic flows (source and destination ports): bytes over the window as an average rate, the peers,
/// and the switch port or AP they are on.
pub fn av(flows: &[Value], clients: &[Value], window_s: f64) -> Vec<Value> {
    let by_mac: BTreeMap<&str, &Value> = clients.iter().filter_map(|c| Some((c["mac"].as_str()?, c))).collect();
    let by_ip: BTreeMap<&str, &Value> = clients.iter().filter_map(|c| Some((c["ip"].as_str().filter(|s| !s.is_empty())?, c))).collect();
    struct Row {
        mac: String,
        name: String,
        ip: String,
        kinds: BTreeSet<&'static str>,
        bytes: f64,
        peers: BTreeSet<String>,
        wired: bool,
    }
    let mut seen: Vec<Row> = Vec::new();
    let empty = json!({});
    let find = |end: &Value| -> Option<&Value> {
        let mac = clean_mac(&end["mac"]);
        by_mac.get(mac.as_str()).copied().or_else(|| end["ip"].as_str().and_then(|ip| by_ip.get(ip).copied()))
    };
    for fl in flows {
        let src = if fl["source"].is_object() { &fl["source"] } else { &empty };
        let dst = if fl["destination"].is_object() { &fl["destination"] } else { &empty };
        let proto = if truthy(&fl["protocol"]) { py_str(&fl["protocol"]).to_uppercase() } else { String::new() };
        let kind = flow_kind(&proto, src["port"].as_i64(), dst["port"].as_i64());
        if kind.is_empty() {
            continue;
        }
        let total = if fl["traffic_data"].is_object() { n(&fl["traffic_data"]["bytes_total"]).unwrap_or(0.0) } else { 0.0 };
        for (end, other) in [(src, dst), (dst, src)] {
            let Some(c) = find(end) else { continue };
            let mac = c["mac"].as_str().unwrap_or("").to_owned();
            let at = if let Some(i) = seen.iter().position(|r| r.mac == mac) { i } else {
                seen.push(Row { mac: mac.clone(), name: py_str(or_v(&c["name"], or_v(&c["hostname"], &c["mac"]))), ip: c["ip"].as_str().unwrap_or("").to_owned(), kinds: BTreeSet::new(), bytes: 0.0, peers: BTreeSet::new(), wired: truthy(&c["wired"]) });
                seen.len() - 1
            };
            seen[at].kinds.insert(kind);
            seen[at].bytes += total;
            if let Some(peer) = find(other) {
                seen[at].peers.insert(py_str(or_v(&peer["name"], or_v(&peer["hostname"], &peer["mac"]))));
            }
        }
    }
    seen.sort_by(|a, b| b.bytes.total_cmp(&a.bytes));
    seen.into_iter()
        .map(|r| {
            json!({"mac": r.mac, "name": r.name, "ip": r.ip, "kinds": r.kinds.into_iter().collect::<Vec<_>>(), "bytes": r.bytes, "peers": r.peers.into_iter().take(8).collect::<Vec<_>>(),
                   "where": "", "wired": r.wired, "bps": if window_s == 0.0 { Value::Null } else { json!(r.bytes * 8.0 / window_s) }})
        })
        .collect()
}

/// Everything above as one object per key, for a caller that wants a map of names (`mac → name`).
pub fn names(clients: &[Value]) -> Map<String, Value> {
    clients.iter().filter_map(|c| Some((c["mac"].as_str()?.to_owned(), json!(py_str(or_v(&c["name"], or_v(&c["hostname"], &c["mac"]))))))).collect()
}
