//! Static files (#654): `/static/<file>` from `app/static/` and `/static/modules/<id>/<file>` from that module's `static/`
//! (`RevalidatedStaticFiles` in `app/main.py`). Same files for the pages that link them (`relay-ui.js`, `components.css`,
//! `tokens.css`), served whether the module is on or off. A URL naming the file's current version (`?v=`, as
//! `static_url` writes it) is kept for a year, so a reload asks for nothing (#832); any other is `Cache-Control: no-cache`
//! with an `ETag` and a `Last-Modified`, so an unchanged file is a cheap 304. A changed file is linked by a new version,
//! so it is never kept from before an update.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Path as UrlPath, Request, State};
use axum::http::header::{CACHE_CONTROL, ETAG, IF_MODIFIED_SINCE, IF_NONE_MATCH};
use axum::http::{HeaderValue, StatusCode, Uri};
use axum::response::Response;
use axum::routing::get;
use axum::Router;
use sha2::{Digest, Sha256};
use tower::ServiceExt;
use tower_http::services::ServeDir;

use crate::pages::{static_file, static_url};

/// `GET /static/{path}`; `app_dir` holds `static/` and `modules/<id>/static/`.
pub fn routes(app_dir: &Path) -> Router {
    Router::new().route("/static/{*path}", get(serve)).with_state(Arc::new(app_dir.to_path_buf()))
}

async fn serve(State(root): State<Arc<PathBuf>>, UrlPath(path): UrlPath<String>, req: Request) -> Response {
    let Some(file) = static_file(&root, &path) else { return nothing() };
    let (Some(dir), Some(name)) = (file.parent(), file.file_name().and_then(|n| n.to_str())) else { return nothing() };
    let current = req.uri().query().is_some_and(|q| static_url(&root, &path).split_once('?').is_some_and(|(_, v)| v == q));
    let if_none_match = req.headers().get(IF_NONE_MATCH).cloned();

    let cache = HeaderValue::from_static(if current { "public, max-age=31536000, immutable" } else { "no-cache" });
    let tag = match tokio::fs::metadata(&file).await {
        Ok(m) if m.is_file() => etag(&m),
        _ => return nothing(),
    };
    // An unchanged file is answered before it is opened. A cache in between may have made the tag weak (`W/`).
    if let (Some(sent), Some(mine)) = (&if_none_match, &tag) {
        if sent.as_bytes().split(|b| *b == b',').any(|t| t.trim_ascii().strip_prefix(b"W/").unwrap_or(t.trim_ascii()) == mine.as_bytes()) {
            let mut not_modified = Response::new(Body::empty());
            *not_modified.status_mut() = StatusCode::NOT_MODIFIED;
            not_modified.headers_mut().insert(ETAG, mine.clone());
            not_modified.headers_mut().insert(CACHE_CONTROL, cache);
            return not_modified;
        }
    }

    // ServeDir does the type, the ranges and `If-Modified-Since`; it is given only this one file's folder and name.
    let (mut parts, _) = req.into_parts();
    let Ok(uri) = format!("/{name}").parse::<Uri>() else { return nothing() };
    parts.uri = uri;
    // A tag that did not match outranks the date.
    if if_none_match.is_some() {
        parts.headers.remove(IF_MODIFIED_SINCE);
    }
    let inner = Request::from_parts(parts, Body::empty());
    let Ok(res) = ServeDir::new(dir).append_index_html_on_directories(false).oneshot(inner).await;
    let mut res = res.map(Body::new);

    if !matches!(res.status(), StatusCode::OK | StatusCode::PARTIAL_CONTENT | StatusCode::NOT_MODIFIED) {
        return nothing();
    }
    let headers = res.headers_mut();
    headers.insert(CACHE_CONTROL, cache);
    if let Some(tag) = tag {
        headers.insert(ETAG, tag);
    }
    res
}

/// An ETag from what changes when the file does: its modification time and size.
fn etag(file: &std::fs::Metadata) -> Option<HeaderValue> {
    let modified = file.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
    let digest = Sha256::digest(format!("{}-{}", modified.as_nanos(), file.len()));
    HeaderValue::from_str(&format!("\"{}\"", digest.iter().take(16).map(|b| format!("{b:02x}")).collect::<String>())).ok()
}

fn nothing() -> Response {
    let mut r = Response::new(Body::from(r#"{"detail":"Not found"}"#));
    *r.status_mut() = StatusCode::NOT_FOUND;
    r.headers_mut().insert("content-type", HeaderValue::from_static("application/json"));
    r
}
