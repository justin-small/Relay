//! What one search learned, joined to what was known. One device can answer on several addresses, an address can move to
//! another device, and a device can stay silent for a search; none of those make a second entry or lose the first.

use serde_json::{json, Value};

pub const MOST: usize = 512;
/// Said of a device known only by its name at a new address.
pub const NAME_ONLY: &str = "Matched by name at a new address. Its hardware address was not read, so it may be a replacement.";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Seen {
    pub ip: String,
    pub name: String,
    pub descr: String,
    /// `sysServices`: bit 2 is a bridge, bit 3 a router.
    pub services: i64,
    pub macs: Vec<String>,
    /// LLDP: `(local port number, neighbour's name, neighbour's port)`.
    pub neighbours: Vec<(i64, String, String)>,
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect()
}

/// Whether a stored device and an answer are one device: a shared hardware address, or the same name and description when
/// neither side has one. Without either, only the same address.
fn same(old: &Value, new: &Seen) -> bool {
    let macs = strings(&old["macs"]);
    if !macs.is_empty() && !new.macs.is_empty() {
        return new.macs.iter().any(|m| macs.contains(m));
    }
    let named = !new.name.is_empty() && old["name"].as_str() == Some(&new.name) && old["descr"].as_str() == Some(&new.descr);
    named || (new.name.is_empty() && strings(&old["ips"]).contains(&new.ip))
}

fn entry(seen: &Seen, now: u64) -> Value {
    let neighbours: Vec<Value> = seen.neighbours.iter().map(|(port, name, their)| json!({"port": port, "name": name, "their": their})).collect();
    json!({"ips": [seen.ip], "name": seen.name, "descr": seen.descr, "services": seen.services, "macs": seen.macs,
           "neighbours": neighbours, "first": now, "last": now, "note": ""})
}

/// Take one search's answers into the list.
pub fn merge(known: &mut Vec<Value>, answers: &[Seen], now: u64) {
    for seen in answers {
        // Another device now answers on this address: it leaves the old one, which says so.
        for old in known.iter_mut().filter(|o| !same(o, seen) && strings(&o["ips"]).contains(&seen.ip)) {
            let left: Vec<String> = strings(&old["ips"]).into_iter().filter(|i| *i != seen.ip).collect();
            old["ips"] = json!(left);
            old["note"] = json!(format!("Its address {} now belongs to {}.", seen.ip, if seen.name.is_empty() { "another device" } else { &seen.name }));
        }
        let Some(old) = known.iter_mut().find(|o| same(o, seen)) else {
            known.push(entry(seen, now));
            continue;
        };
        let mut fresh = entry(seen, now);
        fresh["first"] = old["first"].clone();
        // A device that answers its name while its tables time out keeps the tables it gave before.
        for table in ["macs", "neighbours"] {
            if fresh[table].as_array().is_some_and(Vec::is_empty) && old[table].is_array() {
                fresh[table] = old[table].clone();
            }
        }
        // Only its name ties it to the old entry's hardware address, and it is somewhere new: an identical replacement looks just the same. It says so
        // until a hardware address is read.
        let moved = old["last"].as_u64() != Some(now) && !strings(&old["ips"]).contains(&seen.ip);
        if seen.macs.is_empty() && !strings(&old["macs"]).is_empty() && (moved || old["note"] == NAME_ONLY) {
            fresh["note"] = json!(NAME_ONLY);
        }
        // Seen twice in this search: it answers on both addresses.
        if old["last"].as_u64() == Some(now) {
            let mut ips = strings(&old["ips"]);
            if !ips.contains(&seen.ip) {
                ips.push(seen.ip.clone());
            }
            fresh["ips"] = json!(ips);
        } else if !old["name"].as_str().unwrap_or("").is_empty() && old["name"] != fresh["name"] {
            fresh["note"] = json!(format!("Was called {}.", old["name"].as_str().unwrap_or("")));
        }
        *old = fresh;
    }
    // Keep the most recently seen.
    known.sort_by_key(|o| std::cmp::Reverse(o["last"].as_u64().unwrap_or(0)));
    known.truncate(MOST);
}

fn kind(device: &Value) -> &'static str {
    let services = device["services"].as_i64().unwrap_or(0);
    let descr = device["descr"].as_str().unwrap_or("").to_lowercase();
    if descr.contains("access point") {
        "ap"
    } else if services & 2 != 0 || descr.contains("switch") {
        "switch"
    } else if services & 4 != 0 {
        "gateway"
    } else {
        ""
    }
}

/// The devices as the network map takes them. A device a switch hears over LLDP on a port is joined to that port, unless
/// it is itself a switch (two switches hear each other; which is above the other is not ours to guess). A neighbour that
/// does not answer itself is listed by the name the switch hears. One not heard since `since` says so.
pub fn gear(known: &[Value], since: u64) -> Vec<Value> {
    let mut out: Vec<Value> = known
        .iter()
        .filter(|d| !strings(&d["ips"]).is_empty())
        .map(|d| {
            let name = d["name"].as_str().unwrap_or("");
            let mut device = json!({"ips": d["ips"], "mac": strings(&d["macs"]).into_iter().next(), "name": name, "kind": kind(d),
                                    "model": d["descr"].as_str().unwrap_or("").chars().take(60).collect::<String>(), "identified_by": ["SNMP"],
                                    "last_seen": d["last"], "missed": d["last"].as_u64().unwrap_or(0) < since});
            if kind(d) != "switch" && !name.is_empty() {
                let upstream = known.iter().filter(|s| kind(s) == "switch").find_map(|s| {
                    let n = s["neighbours"].as_array()?.iter().find(|n| n["name"].as_str() == Some(name))?;
                    Some((strings(&s["macs"]).into_iter().next()?, n["port"].clone()))
                });
                if let (Some((mac, port)), Some(map)) = (upstream, device.as_object_mut()) {
                    map.insert("uplink_mac".to_owned(), json!(mac));
                    map.insert("uplink_port".to_owned(), port);
                    map.insert("identified_by".to_owned(), json!(["SNMP", "LLDP"]));
                }
            }
            device
        })
        .collect();
    let mut listed: Vec<String> = known.iter().filter_map(|d| d["name"].as_str()).map(str::to_lowercase).collect();
    for switch in known.iter().filter(|s| kind(s) == "switch") {
        let Some(mac) = strings(&switch["macs"]).into_iter().next() else { continue };
        for n in switch["neighbours"].as_array().into_iter().flatten() {
            let name = n["name"].as_str().unwrap_or("");
            // Only a name that can stand as a host name can be told apart from the next one.
            let host = !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b));
            if !host || listed.contains(&name.to_lowercase()) || out.len() >= MOST {
                continue;
            }
            listed.push(name.to_lowercase());
            out.push(json!({"host": name, "name": name, "uplink_mac": mac, "uplink_port": n["port"], "identified_by": ["LLDP"],
                            "last_seen": switch["last"], "missed": switch["last"].as_u64().unwrap_or(0) < since}));
        }
    }
    out
}
