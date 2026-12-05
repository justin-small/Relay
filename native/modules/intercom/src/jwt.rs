//! Reading the HS256 tokens that come back to Relay: LiveKit's webhook signature and a phone's join token. [`crate::livekit::sign`] makes them.

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use ring::hmac;
use serde_json::Value;

fn decode(part: &str) -> Option<Vec<u8>> {
    URL_SAFE_NO_PAD.decode(part.trim_end_matches('=')).ok()
}

/// The claims of a token signed with `secret` for `key`, else `None`. Times are the caller's to check.
pub fn claims(token: &str, key: &str, secret: &str) -> Option<Value> {
    let mut parts = token.split('.');
    let (head, body, sig) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() {
        return None;
    }
    let header: Value = serde_json::from_slice(&decode(head)?).ok()?;
    if header["alg"] != "HS256" {
        return None;
    }
    let signed = hmac::Key::new(hmac::HMAC_SHA256, secret.as_bytes());
    hmac::verify(&signed, format!("{head}.{body}").as_bytes(), &decode(sig)?).ok()?;
    let claims: Value = serde_json::from_slice(&decode(body)?).ok()?;
    (claims.is_object() && claims["iss"] == key).then_some(claims)
}

/// Whether `now` is inside the token's `nbf`..`exp`, give or take `leeway` seconds. A missing time is not checked.
#[allow(clippy::cast_precision_loss)] // a unix time is far inside f64's exact range
pub fn in_time(claims: &Value, now: i64, leeway: i64) -> bool {
    let over = claims["exp"].as_f64().is_some_and(|e| (now - leeway) as f64 > e);
    let early = claims["nbf"].as_f64().is_some_and(|n| ((now + leeway) as f64) < n);
    !over && !early
}
