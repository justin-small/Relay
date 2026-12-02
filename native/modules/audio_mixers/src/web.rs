//! Small helpers the routes use: FastAPI-shaped `{"detail": ...}` and the page's own `{"error": ...}` answers, and JSON bodies in.

use axum::body::Body;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use http_body_util::BodyExt;
use serde_json::{json, Value};

/// `{"error": text}`: what this page's script reads (`_bad` in `routes.py`).
pub fn bad(text: &str, status: u16) -> Response {
    (StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_REQUEST), Json(json!({"error": text}))).into_response()
}

/// `{"detail": text}`: the shape FastAPI gives a body that is not valid.
pub fn detail(status: u16, text: &str) -> Response {
    (StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_REQUEST), Json(json!({"detail": text}))).into_response()
}

/// The body, up to `limit` bytes, or the response to refuse it with.
pub async fn bytes(body: Body, limit: usize, too_big: Response) -> Result<Vec<u8>, Response> {
    let mut out = Vec::new();
    let mut body = body;
    let mut too_big = Some(too_big);
    while let Some(frame) = body.frame().await {
        let Ok(frame) = frame else { return Err(detail(400, "Bad request")) };
        if let Some(d) = frame.data_ref() {
            out.extend_from_slice(d);
            if out.len() > limit {
                return Err(too_big.take().unwrap_or_else(|| detail(413, "request too large")));
            }
        }
    }
    Ok(out)
}

/// The body as a JSON object, or the 422 FastAPI gives a body that is not one.
pub async fn object(body: Body) -> Result<Value, Response> {
    let out = bytes(body, 1 << 20, detail(413, "request too large")).await?;
    match serde_json::from_slice::<Value>(&out) {
        Ok(v @ Value::Object(_)) => Ok(v),
        _ => Err(detail(422, "That request is not valid.")),
    }
}
