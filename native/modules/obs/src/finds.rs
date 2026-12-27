//! What tells OBS from another program on its port, for a search of the network ([`relay_core::finds`]).

use relay_core::finds::{with_one_more, Adopt, Answer, Clue, Field, Found, Probe, Setup, Sign, Way};
use serde_json::{json, Value};

use crate::settings::{DEFAULT_PORT, MAX_MACHINES};

pub const SIGNS: &[Sign] = &[Sign {
    id: "obs",
    what: "OBS Studio",
    probes: &[Probe { way: Way::Tcp(4455), ask, reads: read }],
    clues: &[(Clue::Port(4455), 45)],
    setup: Setup::Add,
    fields: &[Field::secret("password", "OBS WebSocket password")],
}];

/// OBS says hello as soon as the WebSocket is open. Relay then hangs up without signing in.
fn ask() -> Vec<u8> {
    b"GET / HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: cmVsYXktcmVsYXktcmVsYQ==\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Protocol: obswebsocket.json\r\n\r\n".to_vec()
}

fn read(got: &[u8]) -> Option<Answer> {
    let text = String::from_utf8_lossy(got);
    let (head, frame) = text.split_once("\r\n\r\n")?;
    if !head.starts_with("HTTP/1.1 101") {
        return None;
    }
    let hello: Value = serde_json::from_str(frame.get(frame.find('{')?..=frame.rfind('}')?)?).ok()?;
    hello["d"]["obsWebSocketVersion"].as_str()?;
    let answer = Answer::new("", "");
    Some(if hello["d"]["authentication"].is_object() { answer.needs(&["password"]) } else { answer })
}

/// # Errors
/// The list is full.
pub fn adopt(settings: &Value, found: &Found) -> Result<Adopt, &'static str> {
    let password = found.fields.get("password").map_or("", String::as_str);
    let machines = with_one_more(&settings["machines"], MAX_MACHINES, json!({"name": found.name, "host": found.facts.ip, "port": DEFAULT_PORT, "password": password}))?;
    Ok(Adopt::new("PUT", "/api/admin/obs/settings", json!({"machines": machines})))
}
