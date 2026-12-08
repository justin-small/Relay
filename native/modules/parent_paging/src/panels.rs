//! A kids room's caption panel pages parents (#313), as the room's web page does. A panel speaks to these routes over the operator (HTTPS)
//! port only (`panel_prefixes`), never through the remote access tunnel, because the answer lists children's names.
//!
//! The panel makes its own 32 hex digit key and only ever sends it inside that TLS connection. It trusts nothing yet, so both ends show the
//! same **pairing code**, made from the key and the certificate each of them saw ([`pairing_code`]). The operator pairs the panel with a room
//! only after checking that the two codes match: a machine in the middle would show the panel its own certificate and the codes would differ.
//! From then on the panel keeps that certificate's fingerprint and sends nothing to any other, and Relay keeps only the key's SHA-256.
//!
//! ```text
//! POST /paging/_panel/state    {"panel", "key"}           {"state": "pair" | "no_room" | "ok", "room", "kids", "pages", "note", "more"}
//! POST /paging/_panel/page     {"panel", "key", "kid"}    {"ok": true, "page": {..}}
//! POST /paging/_panel/arrived  {"panel", "key", "page"}   {"ok": true}
//! ```

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use relay_core::caps::{PanelCert, PanelsCap, PANELS, PANEL_CERT};
use relay_core::Host;
use ring::digest::{digest, SHA256};
use serde_json::{json, Value};

use crate::settings;

/// A panel that has stopped asking is forgotten this long after.
pub const PENDING_FOR: Duration = Duration::from_secs(60);
/// The most panels that can be waiting to be paired.
pub const PENDING_MAX: usize = 64;
/// The most children a panel is sent: what it has room for.
pub const KIDS_MAX: usize = 60;

pub fn is_key(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

pub fn sha256_hex(text: &str) -> String {
    hex(digest(&SHA256, text.as_bytes()).as_ref())
}

/// What both ends show before pairing: the first 64 bits of SHA-256 over `<certificate fingerprint, 64 lowercase hex>:<key>`, in four
/// groups. Long enough that no key can be searched for to match another certificate. `firmware/relay-display/main/paging_format.h` makes
/// the same.
pub fn pairing_code(fingerprint: &str, key: &str) -> String {
    let fingerprint: String = fingerprint.chars().filter(char::is_ascii_hexdigit).map(|c| c.to_ascii_lowercase()).collect();
    let full = sha256_hex(&format!("{fingerprint}:{key}")).to_ascii_uppercase();
    format!("{} {} {} {}", &full[0..4], &full[4..8], &full[8..12], &full[12..16])
}

/// The panels asking to be paired: id to the key it last sent.
#[derive(Default)]
pub struct Pending(Mutex<BTreeMap<String, (String, Instant)>>);

impl Pending {
    pub fn ask(&self, panel: &str, key: &str) {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        all.retain(|_, (_, at)| at.elapsed() < PENDING_FOR);
        if all.len() < PENDING_MAX || all.contains_key(panel) {
            all.insert(panel.to_owned(), (key.to_owned(), Instant::now()));
        }
    }

    pub fn key(&self, panel: &str) -> Option<String> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).get(panel).filter(|(_, at)| at.elapsed() < PENDING_FOR).map(|(k, _)| k.clone())
    }

    pub fn ids(&self) -> Vec<String> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).iter().filter(|(_, (_, at))| at.elapsed() < PENDING_FOR).map(|(id, _)| id.clone()).collect()
    }

    pub fn forget(&self, panel: &str) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).remove(panel);
    }

    pub fn clear(&self) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).clear();
    }
}

/// The panel's name when core has heard of it.
pub fn name_of(host: &Host, panel: &str) -> Option<String> {
    host.using::<PanelsCap>(PANELS).filter(|p| p.0.known(panel)).map(|p| p.0.display_name(panel))
}

pub fn code_for(host: &Host, key: &str) -> Option<String> {
    host.using::<PanelCert>(PANEL_CERT).map(|c| pairing_code(&(c.fingerprint)(), key))
}

/// The panels for the admin page: each paired one, and each waiting with its code.
pub fn listing(host: &Host, saved: &Value, pending: &Pending) -> Vec<Value> {
    let paired = saved["panels"].as_object().cloned().unwrap_or_default();
    let mut ids: Vec<String> = paired.keys().cloned().chain(pending.ids()).collect();
    ids.sort();
    ids.dedup();
    ids.iter()
        .map(|id| {
            let code = pending.key(id).filter(|k| paired.get(id).is_none_or(|p| p["key_sha"] != sha256_hex(k).as_str())).and_then(|k| code_for(host, &k));
            json!({
                "id": id,
                "name": name_of(host, id).unwrap_or_else(|| "A panel".to_owned()),
                "room": paired.get(id).map_or("", |p| p["room"].as_str().unwrap_or("")),
                "paired": paired.contains_key(id),
                "code": code,
            })
        })
        .collect()
}

/// Who a request is: `Ok(None)` is a panel that is not paired with this key.
pub fn paired_room(saved: &Value, panel: &str, key: &str) -> Option<String> {
    let entry = saved["panels"].get(panel)?;
    // The hash is compared, not the key: how far the comparison gets says nothing about the key.
    (entry["key_sha"] == sha256_hex(key).as_str()).then(|| entry["room"].as_str().unwrap_or("").to_owned())
}

/// The setup with `panel` paired to `room`.
pub fn with_pairing(saved: &Value, panel: &str, room: &str, key_sha: &str) -> Value {
    let mut next = saved.clone();
    let mut panels = saved["panels"].as_object().cloned().unwrap_or_default();
    panels.insert(panel.to_owned(), json!({"room": room, "key_sha": key_sha}));
    next["panels"] = Value::Object(panels);
    settings::clean_stored(&next)
}
