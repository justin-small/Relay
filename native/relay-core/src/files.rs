//! Send a file from disk a piece at a time, so a large one is never held whole in memory and a browser can seek in it.

use std::path::Path;

use axum::body::Body;
use axum::http::{header, HeaderMap, HeaderValue, Request, StatusCode};
use axum::response::Response;
use tower_http::services::ServeFile;

/// The file at `path` as `content_type`, answering the `Range` and `If-Modified-Since` headers in `asked` (206, 416, 304). `None`
/// when there is no file to read. The caller has already decided this path may be served, and adds its own cache headers.
pub async fn serve(path: &Path, asked: &HeaderMap, content_type: &str) -> Option<Response> {
    let mut request = Request::new(());
    *request.headers_mut() = asked.clone();
    let response = ServeFile::new(path).try_call(request).await.ok()?;
    if response.status() == StatusCode::NOT_FOUND {
        return None;
    }
    let mut response = response.map(Body::new);
    if matches!(response.status(), StatusCode::OK | StatusCode::PARTIAL_CONTENT) {
        let kind = HeaderValue::from_str(content_type).unwrap_or(HeaderValue::from_static("application/octet-stream"));
        response.headers_mut().insert(header::CONTENT_TYPE, kind);
    }
    Some(response)
}
