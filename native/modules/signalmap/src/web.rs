//! Small helpers the routes use: FastAPI-shaped `{"detail": ...}` answers.

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::json;

/// `{"detail": text}`: what the admin page's script reads, as FastAPI's `HTTPException` answered.
pub fn detail(status: u16, text: &str) -> Response {
    (StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_REQUEST), Json(json!({"detail": text}))).into_response()
}
