//! Who is on the network (`presence.py`, #356, #358): each poll of the controller's client list is compared with the last, which gives joins, roams (a client
//! moved to another AP or switch port) and leaves.
//!
//! A phone drops off Wi-Fi for a while when its screen is off, so a client missing from a poll is kept as online until it has been gone for `away_s` seconds;
//! only then is it a leave. The first poll after starting fills the list without making joins, so a restart does not look like everyone arriving at once.
//!
//! In memory only: the last [`KEEP`] events, for the admin page. A listener must not call back into the presence it hears from.

use serde_json::{json, Value};

use crate::controller::truthy;

pub const KEEP: usize = 300;

type Listener = Box<dyn Fn(&Value) + Send + Sync>;

#[derive(Default)]
pub struct Presence {
    /// Each client in the order it first appeared, with `since`, `seen` and `missing` (seconds, `null` while seen).
    clients: Vec<(String, Value)>,
    /// Newest first.
    pub events: Vec<Value>,
    listeners: Vec<(u64, Listener)>,
    next_id: u64,
    primed: bool,
}

fn stamped(c: &Value, since: f64, seen: f64) -> Value {
    let mut o = c.as_object().cloned().unwrap_or_default();
    o.insert("since".into(), json!(since));
    o.insert("seen".into(), json!(seen));
    o.insert("missing".into(), Value::Null);
    Value::Object(o)
}

fn event(kind: &str, c: &Value, now: f64, before: Option<&Value>) -> Value {
    let pick = |a: &Value, b: &Value| if truthy(a) { a.clone() } else if truthy(b) { b.clone() } else { json!("") };
    let mut e = json!({
        "ts": now, "kind": kind, "mac": c["mac"], "name": pick(&c["name"], &c["hostname"]), "hostname": if truthy(&c["hostname"]) { c["hostname"].clone() } else { json!("") },
        "ip": if truthy(&c["ip"]) { c["ip"].clone() } else { json!("") }, "wired": truthy(&c["wired"]),
        "uplink": if truthy(&c["uplink"]) { c["uplink"].clone() } else { json!("") }, "port": c["port"].clone(),
    });
    if let Some(b) = before {
        e["from_uplink"] = if truthy(&b["uplink"]) { b["uplink"].clone() } else { json!("") };
        e["from_port"] = b["port"].clone();
    }
    e
}

impl Presence {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        self.clients.clear();
        self.events.clear();
        self.primed = false;
    }

    /// Call `f(event)` for every join, roam and leave. Returns what [`Presence::unlisten`] takes.
    pub fn listen(&mut self, f: impl Fn(&Value) + Send + Sync + 'static) -> u64 {
        self.next_id += 1;
        self.listeners.push((self.next_id, Box::new(f)));
        self.next_id
    }

    pub fn unlisten(&mut self, id: u64) {
        self.listeners.retain(|(i, _)| *i != id);
    }

    fn index(&self, mac: &str) -> Option<usize> {
        self.clients.iter().position(|(m, _)| m == mac)
    }

    /// Take one poll's client list. Returns the events it made (also kept and sent to listeners).
    pub fn update(&mut self, found: &[Value], now: f64, away_s: f64) -> Vec<Value> {
        let mut seen: Vec<(String, &Value)> = Vec::new();
        for c in found {
            if let Some(mac) = c["mac"].as_str().filter(|m| !m.is_empty()) {
                match seen.iter().position(|(m, _)| m == mac) {
                    Some(i) => seen[i].1 = c,
                    None => seen.push((mac.to_owned(), c)),
                }
            }
        }
        let mut events: Vec<Value> = Vec::new();
        if !self.primed {
            self.clients = seen.iter().map(|(m, c)| (m.clone(), stamped(c, now, now))).collect();
            self.primed = true;
            return events;
        }
        for (mac, c) in &seen {
            let prev = self.index(mac).map(|i| self.clients[i].1.clone());
            let back = prev.as_ref().is_none_or(|p| p["missing"].as_f64().is_some_and(|m| now - m >= away_s));
            if back {
                let fresh = stamped(c, now, now);
                match self.index(mac) {
                    Some(i) => self.clients[i].1 = fresh,
                    None => self.clients.push((mac.clone(), fresh)),
                }
                events.push(event("join", c, now, None));
                continue;
            }
            let Some(prev) = prev else { continue };
            if (&c["uplink"], &c["port"]) != (&prev["uplink"], &prev["port"]) && truthy(&c["uplink"]) {
                events.push(event("roam", c, now, Some(&prev)));
            }
            let since = prev["since"].as_f64().unwrap_or(now);
            if let Some(i) = self.index(mac) {
                self.clients[i].1 = stamped(c, since, now);
            }
        }
        let mut gone: Vec<String> = Vec::new();
        for (mac, prev) in &mut self.clients {
            if seen.iter().any(|(m, _)| m == mac) {
                continue;
            }
            if prev["missing"].is_null() {
                prev["missing"] = json!(now);
            }
            if now - prev["missing"].as_f64().unwrap_or(now) >= away_s {
                gone.push(mac.clone());
                events.push(event("leave", prev, now, None));
            }
        }
        self.clients.retain(|(m, _)| !gone.contains(m));
        for e in &events {
            self.events.insert(0, e.clone());
            for (_, f) in &self.listeners {
                f(e);
            }
        }
        self.events.truncate(KEEP);
        events
    }

    /// Clients on the network now (including ones missing for less than `away_s`).
    pub fn online(&self) -> Vec<Value> {
        self.clients.iter().map(|(_, c)| c.clone()).collect()
    }

    /// The online client with this address, for "this is my phone". Only a present one, never a missing one.
    pub fn by_ip(&self, ip: &str) -> Option<Value> {
        if ip.is_empty() {
            return None;
        }
        self.clients.iter().map(|(_, c)| c).find(|c| c["ip"].as_str() == Some(ip) && c["missing"].is_null()).cloned()
    }

    /// For a test: change a field of a client already here.
    pub fn set(&mut self, mac: &str, key: &str, value: Value) {
        if let Some(i) = self.index(mac) {
            self.clients[i].1[key] = value;
        }
    }
}
