//! What Relay needs of its media server (`livekit.py` keys, `rooms.py` tokens and the room service): the API key pair, the signed tokens, and the calls to
//! LiveKit's own JSON API on 127.0.0.1. The API secret stays on this computer; phones only ever hold tokens. Nothing LiveKit says is passed on: a failed call
//! is [`RoomError`], a fixed sentence.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request};
use hyper_util::rt::TokioIo;
use relay_core::caps::Secrets;
use relay_core::Net;
use ring::hmac;
use serde_json::{json, Value};

/// LiveKit's signalling port, bound to 127.0.0.1 only.
pub const SIGNAL_PORT: u16 = 7880;
/// LiveKit's media goes out the port the operator chose for this class (#348).
pub const TRAFFIC: &str = "intercom";
pub const KEY_NAME: &str = "relay";
pub const TOKEN_TTL_S: i64 = 300;
pub const ADMIN_TTL_S: i64 = 60;
pub const CALL_TIMEOUT: Duration = Duration::from_secs(3);
const PURPOSE: &str = "intercom:livekit-secret";

/// A LiveKit call failed. The text is fixed; nothing from LiveKit is passed on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomError(pub &'static str);

pub fn state_folder() -> PathBuf {
    relay_core::paths::state_dir().join("livekit")
}

fn b64(raw: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(raw)
}

/// An HS256 JWT.
pub fn sign(claims: &Value, secret: &str) -> String {
    let head = b64(br#"{"alg":"HS256","typ":"JWT"}"#);
    let body = b64(claims.to_string().as_bytes());
    let key = hmac::Key::new(hmac::HMAC_SHA256, secret.as_bytes());
    let mac = hmac::sign(&key, format!("{head}.{body}").as_bytes());
    format!("{head}.{body}.{}", b64(mac.as_ref()))
}

pub fn room_name(channel_id: i64) -> String {
    format!("ch-{channel_id}")
}

pub fn identity(user_id: i64, device_id: i64) -> String {
    format!("u{user_id}-d{device_id}")
}

/// `(user id, device id)` from an identity (`u<digits>-d<digits>`, one to nine digits each).
pub fn who(ident: &str) -> Option<(i64, i64)> {
    let rest = ident.strip_prefix('u')?;
    let (user, device) = rest.split_once("-d")?;
    let ok = |s: &str| (1..=9).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit());
    (ok(user) && ok(device)).then(|| (user.parse().unwrap_or(0), device.parse().unwrap_or(0)))
}

/// A token for one room. Publishing is off at join; only Relay can turn it on, in the running room.
#[allow(clippy::too_many_arguments, reason = "every field of the token's claims")]
pub fn mint_token(key: &str, secret: &str, channel_id: i64, user_id: i64, device_id: i64, name: &str, can_subscribe: bool, now: i64) -> String {
    let name: String = name.chars().take(80).collect();
    sign(
        &json!({"iss": key, "sub": identity(user_id, device_id), "name": name, "nbf": now - 5, "exp": now + TOKEN_TTL_S,
                "video": {"roomJoin": true, "room": room_name(channel_id), "canSubscribe": can_subscribe, "canPublish": false,
                          "canPublishSources": ["microphone"], "canPublishData": false, "hidden": false}}),
        secret,
    )
}

/// For LiveKit's room service. Calls on one room need that room named in the token as well.
fn admin_token(key: &str, secret: &str, room: &str, now: i64) -> String {
    let mut video = json!({"roomCreate": true, "roomAdmin": true, "roomList": true});
    if !room.is_empty() {
        video["room"] = json!(room);
    }
    sign(&json!({"iss": key, "nbf": now - 5, "exp": now + ADMIN_TTL_S, "video": video}), secret)
}

pub fn unix_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0))
}

/// The API key and secret, made on first use and kept in the state folder (`keys.json`, owner-only, the secret sealed). A secret this computer can no
/// longer open is replaced: phones just reconnect with new tokens. `None` when the file cannot be written.
pub fn keys(secrets: Option<&dyn Secrets>) -> Option<(String, String)> {
    cached_keys(&state_folder(), secrets)
}

/// [`keys_in`], read once per folder: every token and room call needs the pair, and LiveKit holds the one it was started with.
pub fn cached_keys(folder: &Path, secrets: Option<&dyn Secrets>) -> Option<(String, String)> {
    static READ: Mutex<BTreeMap<PathBuf, (String, String)>> = Mutex::new(BTreeMap::new());
    // Held while reading, so two first callers cannot each make a secret of their own.
    let mut read = READ.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(pair) = read.get(folder) {
        return Some(pair.clone());
    }
    let pair = keys_in(folder, secrets)?;
    read.insert(folder.to_owned(), pair.clone());
    Some(pair)
}

pub fn keys_in(folder: &Path, secrets: Option<&dyn Secrets>) -> Option<(String, String)> {
    let file = folder.join("keys.json");
    if let Some(got) = std::fs::read_to_string(&file).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()) {
        if let (Some(key), Some(stored)) = (got["key"].as_str(), got["secret"].as_str().filter(|s| !s.is_empty())) {
            let opened = secrets.map_or_else(|| Some(stored.to_owned()), |s| s.unseal(stored, PURPOSE));
            if let Some(secret) = opened.filter(|s| !s.is_empty()) {
                if secrets.is_some_and(|s| !s.is_sealed(stored)) {
                    write_private(&file, &json!({"key": key, "secret": seal(&secret, secrets)}).to_string()).ok()?;
                }
                return Some((key.to_owned(), secret));
            }
        }
    }
    std::fs::create_dir_all(folder).ok()?;
    let secret = crate::devices::new_credential();
    write_private(&file, &json!({"key": KEY_NAME, "secret": seal(&secret, secrets)}).to_string()).ok()?;
    Some((KEY_NAME.to_owned(), secret))
}

fn seal(secret: &str, secrets: Option<&dyn Secrets>) -> String {
    secrets.and_then(|s| s.seal(secret, PURPOSE)).unwrap_or_else(|| secret.to_owned())
}

/// Write `file` owner-only, replacing it whole.
pub(crate) fn write_private(file: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    let tmp = file.with_extension("tmp");
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(&tmp)?.write_all(text.as_bytes())?;
    std::fs::rename(&tmp, file)
}

/// One call to LiveKit's room service on this computer, through `Net` (which never routes loopback out a network port). A room or participant
/// that is not there (404) is an empty answer.
pub async fn call(net: &Net, port: u16, keys: &(String, String), method: &str, body: &Value) -> Result<Value, RoomError> {
    let down = RoomError("LiveKit did not answer.");
    let room = body["room"].as_str().or_else(|| body["name"].as_str()).unwrap_or("");
    let payload = body.to_string().into_bytes();
    let request = Request::builder()
        .method(Method::POST)
        .uri(format!("/twirp/livekit.RoomService/{method}"))
        .header("Host", format!("127.0.0.1:{port}"))
        .header("Authorization", format!("Bearer {}", admin_token(&keys.0, &keys.1, room, unix_now())))
        .header("Content-Type", "application/json")
        .header("Connection", "close")
        .header("Content-Length", payload.len())
        .body(Full::new(Bytes::from(payload)))
        .map_err(|_| down.clone())?;
    let work = async {
        let stream = net.connect_tcp(TRAFFIC, "127.0.0.1", port, CALL_TIMEOUT).await.ok()?;
        let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(stream)).await.ok()?;
        let driver = tokio::spawn(connection);
        let response = sender.send_request(request).await.ok()?;
        let status = response.status().as_u16();
        let bytes = response.into_body().collect().await.ok()?.to_bytes();
        driver.abort();
        Some((status, bytes))
    };
    let (status, bytes) = tokio::time::timeout(CALL_TIMEOUT, work).await.ok().flatten().ok_or(down)?;
    match status {
        404 => Ok(json!({})),
        200..=299 if bytes.is_empty() => Ok(json!({})),
        200..=299 => serde_json::from_slice(&bytes).map_err(|_| RoomError("LiveKit answered with something unreadable.")),
        _ => Err(RoomError("LiveKit did not answer.")),
    }
}
