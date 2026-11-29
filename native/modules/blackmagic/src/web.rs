//! Small helpers the routes use: JSON bodies in, `{"error": ...}` out.

use axum::body::Body;
use axum::http::request::Parts;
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

async fn bytes(body: Body) -> Result<Vec<u8>, Response> {
    let mut out = Vec::new();
    let mut body = body;
    while let Some(frame) = body.frame().await {
        let Ok(frame) = frame else { return Err(detail(400, "Bad request")) };
        if let Some(d) = frame.data_ref() {
            out.extend_from_slice(d);
            if out.len() > 1 << 20 {
                return Err(detail(413, "request too large"));
            }
        }
    }
    Ok(out)
}

/// The request's parts (for the audit log) and its body as a JSON object, or the 422 FastAPI gives a body that is not one.
pub async fn object(req: axum::extract::Request) -> Result<(Parts, Value), Response> {
    let (parts, body) = req.into_parts();
    match serde_json::from_slice::<Value>(&bytes(body).await?) {
        Ok(v @ Value::Object(_)) => Ok((parts, v)),
        _ => Err(detail(422, "That request is not valid.")),
    }
}

/// Like [`object`], but a request with no body at all is an empty object.
pub async fn object_or_empty(req: axum::extract::Request) -> Result<(Parts, Value), Response> {
    let (parts, body) = req.into_parts();
    let raw = bytes(body).await?;
    if raw.iter().all(u8::is_ascii_whitespace) {
        return Ok((parts, json!({})));
    }
    match serde_json::from_slice::<Value>(&raw) {
        Ok(v @ Value::Object(_)) => Ok((parts, v)),
        Ok(Value::Null) => Ok((parts, json!({}))),
        _ => Err(detail(422, "That request is not valid.")),
    }
}

/// A whole number from `low` to `high`, else `None` (a boolean or a fraction is not one).
pub fn int(value: &Value, low: i64, high: i64) -> Option<i64> {
    value.as_i64().filter(|v| (low..=high).contains(v))
}
