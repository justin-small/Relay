//! What tells a network camera from other gear, for a search of the network ([`relay_core::finds`]).

use relay_core::finds::{Adopt, Answer, Clue, Field, Found, Probe, Setup, Sign, Way};
use serde_json::json;

use crate::onvif;

pub const SIGNS: &[Sign] = &[Sign {
    id: "onvif",
    what: "Network camera",
    probes: &[Probe { way: Way::Group(3702, [239, 255, 255, 250]), ask: || onvif::probe().into_bytes(), reads: read }],
    clues: &[
        (Clue::Port(554), 65),
        (Clue::Announces("_rtsp._tcp"), 70),
        (Clue::Announces("_axis-video._tcp"), 90),
        (Clue::Maker("Axis"), 75),
        (Clue::Maker("Hikvision"), 75),
        (Clue::Maker("Dahua"), 75),
        (Clue::Web("network camera"), 75),
        (Clue::Web("ptz"), 60),
    ],
    setup: Setup::Add,
    fields: &[Field::text("username", "Camera user name"), Field::secret("password", "Camera password")],
}];

/// The part after `onvif://www.onvif.org/<kind>/` of a camera's scopes, unescaped.
fn scope(scopes: &str, kind: &str) -> String {
    let start = format!("onvif://www.onvif.org/{kind}/");
    let raw = scopes.split_whitespace().find_map(|s| s.strip_prefix(&start)).unwrap_or("");
    percent(raw).replace('_', " ").trim().chars().filter(|c| !c.is_control()).take(60).collect()
}

fn percent(raw: &str) -> String {
    let mut out = Vec::new();
    let mut bytes = raw.bytes();
    while let Some(b) = bytes.next() {
        let mut ahead = bytes.clone();
        let hex = |b: Option<u8>| b.and_then(|b| char::from(b).to_digit(16)).and_then(|d| u8::try_from(d).ok());
        if let (b'%', Some(high), Some(low)) = (b, hex(ahead.next()), hex(ahead.next())) {
            out.push(high << 4 | low);
            bytes = ahead;
        } else {
            out.push(b);
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn read(got: &[u8]) -> Option<Answer> {
    let xml = String::from_utf8_lossy(got);
    let addresses = onvif::xaddrs(&xml);
    // Computers and printers answer this question about other things.
    if addresses.is_empty() || !xml.to_lowercase().contains("onvif") {
        return None;
    }
    let scopes = onvif::elements(&xml, "Scopes").join(" ");
    Some(Answer::new(scope(&scopes, "hardware"), scope(&scopes, "name")).key(addresses.join(" ")))
}

pub fn adopt(found: &Found) -> Adopt {
    // A camera may list an address on a network Relay cannot reach; the one it answered from is right.
    let here = format!("//{}", found.facts.ip);
    let at = |a: &&str| a.split_once(&here).is_some_and(|(_, rest)| rest.starts_with([':', '/']));
    let address = found.key().split_whitespace().find(at).map_or_else(|| format!("http://{}/onvif/device_service", found.facts.ip), str::to_owned);
    Adopt::new(
        "POST",
        "/api/admin/cameras/onvif",
        json!({"address": address, "name": found.name, "username": found.field("username"), "password": found.fields.get("password").map_or("", String::as_str)}),
    )
}
