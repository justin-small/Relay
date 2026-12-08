//! The two refusals a person reads (#834, #835): a page of its own for a navigation that is over a limit or asks for
//! nothing. Each is whole in itself (inline style and script, no other request), so it draws when nothing else loads.

use axum::http::header::{HeaderMap, ACCEPT, CONTENT_TYPE};
use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};

const STYLE: &str = ":root{color-scheme:light dark}body{margin:0;min-height:100vh;display:grid;place-content:center;justify-items:center;gap:12px;padding:24px;font:16px/1.5 system-ui,sans-serif;text-align:center}h1{margin:0;font-size:22px}p{margin:0}";

const COUNTDOWN: &str = "(function(){var o=document.getElementById('s'),n=+o.textContent;setInterval(function(){if(n>0)o.textContent=--n},1000)})();";

/// Is a browser asking for a page to show (rather than a script, a stylesheet or data)?
pub fn navigation(headers: &HeaderMap) -> bool {
    let value = |name: &str| headers.get(name).and_then(|v| v.to_str().ok());
    match value("sec-fetch-mode") {
        Some(mode) => mode == "navigate",
        None => value(ACCEPT.as_str()).is_some_and(|v| v.contains("text/html")),
    }
}

fn page(status: StatusCode, title: &str, head: &str, body: &str) -> Response {
    let html = format!(
        "<!doctype html>\n<html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">{head}<title>{title}</title><style>{STYLE}</style></head><body><h1>{title}</h1>{body}</body></html>\n"
    );
    (status, [(CONTENT_TYPE, HeaderValue::from_static("text/html; charset=utf-8"))], html).into_response()
}

/// A 429 that says how long to wait and loads the page again by itself.
pub fn too_many(seconds: u64) -> Response {
    page(
        StatusCode::TOO_MANY_REQUESTS,
        "Too many requests",
        &format!("<meta http-equiv=\"refresh\" content=\"{seconds}\">"),
        &format!("<p>Too many requests from this address. Retrying in <span id=\"s\">{seconds}</span> seconds.</p><script>{COUNTDOWN}</script>"),
    )
}

pub fn not_found() -> Response {
    page(StatusCode::NOT_FOUND, "Page not found", "", "<p>There is nothing at this address, or the feature it belongs to is switched off.</p><p><a href=\"/\">Go to the home page</a></p>")
}
