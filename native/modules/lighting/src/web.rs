//! Small helpers the routes use: JSON bodies in, `{"error": ...}` out.

use axum::body::Body;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use http_body_util::BodyExt;
use serde_json::{json, Value};

/// `{"error": text}`: what the admin page's own script reads.
pub fn error(status: u16, text: &str) -> Response {
    (StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_REQUEST), Json(json!({"error": text}))).into_response()
}

/// `{"detail": text}`: what FastAPI answers a body that is not an object.
pub fn detail(status: u16, text: &str) -> Response {
    (StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_REQUEST), Json(json!({"detail": text}))).into_response()
}

/// The body as a JSON object, or the 422 FastAPI gives a body that is not one.
pub async fn object(body: Body) -> Result<Value, Response> {
    object_up_to(body, 1 << 20).await
}

/// [`object`] with its own size limit.
pub async fn object_up_to(body: Body, limit: usize) -> Result<Value, Response> {
    let mut out = Vec::new();
    let mut body = body;
    while let Some(frame) = body.frame().await {
        let Ok(frame) = frame else { return Err(detail(400, "Bad request")) };
        if let Some(d) = frame.data_ref() {
            out.extend_from_slice(d);
            if out.len() > limit {
                return Err(detail(413, "request too large"));
            }
        }
    }
    match serde_json::from_slice::<Value>(&out) {
        Ok(v @ Value::Object(_)) => Ok(v),
        _ => Err(detail(422, "That request is not valid.")),
    }
}

/// The value of `name` in a raw query string, percent-decoded (`+` is a space).
pub fn query_param(query: Option<&str>, name: &str) -> String {
    for pair in query.unwrap_or("").split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k == name {
                return decode(v);
            }
        }
    }
    String::new()
}

fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() && b[i + 1].is_ascii_hexdigit() && b[i + 2].is_ascii_hexdigit() => {
                out.push(u8::from_str_radix(&s[i + 1..i + 3], 16).unwrap_or(b'%'));
                i += 2;
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Like [`object`], but a request with no body at all is an empty object.
pub async fn object_or_empty(req: axum::extract::Request) -> Result<(axum::http::request::Parts, Value), Response> {
    let (parts, b) = req.into_parts();
    let mut raw = Vec::new();
    let mut b = b;
    while let Some(frame) = b.frame().await {
        let Ok(frame) = frame else { return Err(detail(400, "Bad request")) };
        if let Some(d) = frame.data_ref() {
            raw.extend_from_slice(d);
            if raw.len() > 1 << 20 {
                return Err(detail(413, "request too large"));
            }
        }
    }
    if raw.iter().all(u8::is_ascii_whitespace) {
        return Ok((parts, json!({})));
    }
    match serde_json::from_slice::<Value>(&raw) {
        Ok(v @ Value::Object(_)) => Ok((parts, v)),
        Ok(Value::Null) => Ok((parts, json!({}))),
        _ => Err(detail(422, "That request is not valid.")),
    }
}
