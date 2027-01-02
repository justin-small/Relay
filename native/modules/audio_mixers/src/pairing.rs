//! Which touch panels may mix which desk (#1276). A panel speaks to `/mixer/_panel/…` over the operator (HTTPS) port only, never through the
//! remote access tunnel.
//!
//! The panel makes its own 32 hex digit key and sends it only inside that TLS connection. Both ends show the same code, made from the key and
//! the certificate each of them saw ([`relay_core::caps::pairing_code`]), and the operator pairs the panel only after comparing the two: with a
//! machine in the middle they would differ. Relay keeps the key's SHA-256, the one desk the panel may use and what it may do there.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use relay_core::caps::{pairing_code, PanelCert, PanelsCap, PANELS, PANEL_CERT};
use relay_core::Host;
use ring::digest::{digest, SHA256};
use serde_json::{json, Map, Value};

/// A panel that has stopped asking is forgotten this long after.
pub const PENDING_FOR: Duration = Duration::from_secs(60);
/// A code left on a panel's screen stops working this long after it was first shown.
pub const CODE_FOR: Duration = Duration::from_secs(600);
/// The most panels waiting to be paired, and the most kept as paired.
pub const PANELS_MAX: usize = 64;

/// What a paired panel may do on its desk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    /// See everything, change nothing.
    Monitor,
    /// Move faders and sends, and mute.
    Mix,
    /// Also names, colours, assignments, preamps and scenes.
    Full,
}

impl Access {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "monitor" => Some(Self::Monitor),
            "mix" => Some(Self::Mix),
            "full" => Some(Self::Full),
            _ => None,
        }
    }

    pub const fn id(self) -> &'static str {
        match self {
            Self::Monitor => "monitor",
            Self::Mix => "mix",
            Self::Full => "full",
        }
    }

    /// Whether it covers one of the desk's control actions. An action nobody has thought about is refused.
    pub fn allows(self, action: &str) -> bool {
        match action {
            "mute" | "level" | "send" => self != Self::Monitor,
            "name" | "colour" | "assign" | "preamp" | "scene" | "pan" | "pre" | "group" => self == Self::Full,
            _ => false,
        }
    }
}

/// A panel's own binding.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Paired {
    pub desk: String,
    pub access: Access,
}

pub fn is_key(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub fn sha256_hex(text: &str) -> String {
    digest(&SHA256, text.as_bytes()).as_ref().iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

struct Ask {
    key: String,
    desk: String,
    first: Instant,
    last: Instant,
}

impl Ask {
    fn waiting(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.last) < PENDING_FOR
    }

    fn valid(&self, now: Instant) -> bool {
        self.waiting(now) && now.saturating_duration_since(self.first) < CODE_FOR
    }
}

/// What came of a panel asking to be paired.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asked {
    /// Its code is new to the operator's page.
    New,
    Waiting,
    /// The code is too old: the panel makes another key.
    Expired,
    /// Too many others are waiting.
    Full,
}

/// The panels asking to be paired.
#[derive(Default)]
pub struct Pending(Mutex<BTreeMap<String, Ask>>);

impl Pending {
    fn all(&self) -> MutexGuard<'_, BTreeMap<String, Ask>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn ask(&self, panel: &str, key: &str, desk: &str, now: Instant) -> Asked {
        let mut all = self.all();
        all.retain(|_, a| a.waiting(now));
        if let Some(a) = all.get_mut(panel).filter(|a| a.key == key) {
            a.last = now;
            let moved = a.desk != desk;
            desk.clone_into(&mut a.desk);
            return match (a.valid(now), moved) {
                (false, _) => Asked::Expired,
                (true, true) => Asked::New,
                (true, false) => Asked::Waiting,
            };
        }
        if all.len() >= PANELS_MAX && !all.contains_key(panel) {
            return Asked::Full;
        }
        all.insert(panel.to_owned(), Ask { key: key.to_owned(), desk: desk.to_owned(), first: now, last: now });
        Asked::New
    }

    /// The key and the desk asked for, while the panel's code is good.
    pub fn get(&self, panel: &str, now: Instant) -> Option<(String, String)> {
        self.all().get(panel).filter(|a| a.valid(now)).map(|a| (a.key.clone(), a.desk.clone()))
    }

    fn ids(&self, now: Instant) -> Vec<String> {
        self.all().iter().filter(|(_, a)| a.valid(now)).map(|(id, _)| id.clone()).collect()
    }

    pub fn forget(&self, panel: &str) {
        self.all().remove(panel);
    }

    pub fn clear(&self) {
        self.all().clear();
    }
}

/// The panel's name when core has heard of it.
pub fn name_of(host: &Host, panel: &str) -> Option<String> {
    host.using::<PanelsCap>(PANELS).filter(|p| p.0.known(panel)).map(|p| p.0.display_name(panel))
}

pub fn code_for(host: &Host, key: &str) -> Option<String> {
    host.using::<PanelCert>(PANEL_CERT).map(|c| pairing_code(&(c.fingerprint)(), key))
}

/// The saved pairings that still make sense: a real key hash, a known access and a desk that is set up. A panel whose desk was removed is
/// unpaired.
pub fn clean(raw: &Value, desks: &Map<String, Value>) -> Map<String, Value> {
    raw.as_object()
        .into_iter()
        .flatten()
        .filter_map(|(id, p)| {
            let (desk, sha) = (p["desk"].as_str()?, p["key_sha"].as_str()?);
            let access = Access::parse(p["access"].as_str()?)?;
            let good = is_key(id) && desks.contains_key(desk) && sha.len() == 64 && sha.bytes().all(|b| b.is_ascii_hexdigit());
            good.then(|| (id.clone(), json!({"desk": desk, "access": access.id(), "key_sha": sha})))
        })
        .take(PANELS_MAX)
        .collect()
}

/// The desk `panel` is paired with, when `key` is the one it was paired by. The hash is compared, not the key: how far the comparison gets
/// says nothing about the key.
pub fn paired(saved: &Value, panel: &str, key: &str) -> Option<Paired> {
    let entry = saved["panels"].get(panel)?;
    let desk = entry["desk"].as_str()?.to_owned();
    let access = Access::parse(entry["access"].as_str()?)?;
    (entry["key_sha"] == sha256_hex(key).as_str()).then_some(Paired { desk, access })
}

/// The panels for the setup page: each paired one, and each waiting with its code and the desk it asks for. Never a key or its hash.
pub fn listing(host: &Host, saved: &Value, pending: &Pending) -> Vec<Value> {
    let now = Instant::now();
    let kept = saved["panels"].as_object().cloned().unwrap_or_default();
    let mut ids: Vec<String> = kept.keys().cloned().chain(pending.ids(now)).collect();
    ids.sort();
    ids.dedup();
    ids.iter()
        .map(|id| {
            let entry = kept.get(id);
            let asked = pending.get(id, now).filter(|(k, _)| entry.is_none_or(|p| p["key_sha"] != sha256_hex(k).as_str()));
            json!({
                "id": id,
                "name": name_of(host, id).unwrap_or_else(|| "A panel".to_owned()),
                "paired": entry.is_some(),
                "desk": entry.map_or(Value::Null, |p| p["desk"].clone()),
                "access": entry.map_or(Value::Null, |p| p["access"].clone()),
                "code": asked.as_ref().and_then(|(k, _)| code_for(host, k)),
                "wants": asked.map(|(_, d)| d),
            })
        })
        .collect()
}
