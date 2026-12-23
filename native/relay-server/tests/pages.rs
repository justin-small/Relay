#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! Pages and static files (#654): every template renders as recorded.
//!
//! `tests/pages/*.json` hold a template's name, a context and the HTML that comes out (first recorded from the Python
//! server). Each is rendered again here from the same context and must match byte for byte, except where
//! `tests/pages_allowed.txt` lists the file, with the reason, as a reviewed difference.
//!
//! After changing a template on purpose, record the new HTML and read the diff before committing it:
//!
//!     RELAY_RECORD_PAGES=1 cargo nextest run -p relay-server --test pages
//!
//! A new template needs a new file here: its name, a context that draws it and an empty `html`; the same command fills
//! the HTML in. A template that none of the renders draws fails the test.

use std::fs;
use std::path::{Path, PathBuf};

use relay_server::pages::{static_file, static_url, Pages};
use serde_json::Value;

fn app_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../app")
}

fn captured() -> Vec<(String, Value)> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/pages");
    let mut out: Vec<(String, Value)> = fs::read_dir(dir)
        .expect("tests/pages is there")
        .filter_map(std::result::Result::ok)
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .map(|e| (e.file_name().to_string_lossy().into_owned(), serde_json::from_str(&fs::read_to_string(e.path()).unwrap()).unwrap()))
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// `static()` links end in `?v=<the file's modification time>`, which is different on every machine (a CI checkout is newer than
/// the capture). The version's format is checked by `static_urls_carry_the_files_version`; here it is one fixed word.
fn without_versions(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(at) = rest.find("?v=") {
        out.push_str(&rest[..at + 3]);
        rest = &rest[at + 3..];
        let hex = rest.bytes().take_while(u8::is_ascii_hexdigit).count();
        out.push('V');
        rest = &rest[hex..];
    }
    out.push_str(rest);
    out
}

/// The first line where two texts differ, with a little around it.
fn first_difference(a: &str, b: &str) -> String {
    let at = a.bytes().zip(b.bytes()).position(|(x, y)| x != y).unwrap_or(a.len().min(b.len()));
    let from = (0..=at.saturating_sub(60)).rev().find(|i| a.is_char_boundary(*i) && b.is_char_boundary(*i)).unwrap_or(0);
    let to = |s: &str| (at + 60).min(s.len());
    let to_a = (0..=to(a)).rev().find(|i| a.is_char_boundary(*i)).unwrap_or(0);
    let to_b = (0..=to(b)).rev().find(|i| b.is_char_boundary(*i)).unwrap_or(0);
    format!("recorded: {:?}\nrendered: {:?}", &a[from..to_a], &b[from..to_b])
}

/// Write what the template renders now into a recorded page, leaving its context alone.
fn record(file: &str, mut page: Value, html: String) {
    page["html"] = Value::String(html);
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/pages").join(file);
    fs::write(path, serde_json::to_string(&page).unwrap()).unwrap();
}

#[test]
fn every_captured_page_renders_as_recorded() {
    let recording = std::env::var_os("RELAY_RECORD_PAGES").is_some();
    let pages = Pages::new(&app_dir());
    let allowed = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/pages_allowed.txt")).unwrap_or_default();
    let allowed: Vec<&str> = allowed.lines().map(|l| l.split('#').next().unwrap_or("").trim()).filter(|l| !l.is_empty()).collect();
    let all = captured();
    assert!(!all.is_empty(), "no recorded pages in tests/pages");
    let mut failures = Vec::new();
    for (file, page) in &all {
        let (name, context, want) = (page["template"].as_str().unwrap(), &page["context"], page["html"].as_str().unwrap());
        if allowed.iter().any(|a| file.starts_with(a)) {
            continue;
        }
        match pages.render(name, context) {
            Ok(got) if without_versions(&got) == without_versions(want) => {}
            Ok(got) if recording => record(file, page.clone(), got),
            Ok(got) => failures.push(format!("{file}\n{}", first_difference(&without_versions(want), &without_versions(&got)))),
            Err(e) => failures.push(format!("{file}\n  {e:#}")),
        }
    }
    assert!(failures.is_empty(), "{} of {} pages differ:\n\n{}", failures.len(), all.len(), failures.join("\n\n"));
}

/// Copy every template under `into`, each ending with a mark of its own name, and return the names.
fn marked_templates(into: &Path) -> Vec<String> {
    let root = app_dir();
    let mut dirs = vec![(PathBuf::from("templates"), String::new())];
    for m in fs::read_dir(root.join("modules")).unwrap().flatten() {
        let id = m.file_name().to_string_lossy().into_owned();
        dirs.push((Path::new("modules").join(&id).join("templates"), format!("{id}/")));
    }
    let mut names = Vec::new();
    for (dir, prefix) in dirs {
        let Ok(entries) = fs::read_dir(root.join(&dir)) else { continue };
        fs::create_dir_all(into.join(&dir)).unwrap();
        for e in entries.flatten() {
            let file = e.file_name().to_string_lossy().into_owned();
            // Pages include some that are not templates (the logo's SVG).
            if !file.ends_with(".html") {
                fs::copy(e.path(), into.join(&dir).join(&file)).unwrap();
                continue;
            }
            let name = format!("{prefix}{file}");
            let text = fs::read_to_string(e.path()).unwrap();
            fs::write(into.join(&dir).join(&file), format!("{text}{}", mark(&name))).unwrap();
            names.push(name);
        }
    }
    names
}

fn mark(name: &str) -> String {
    format!("\u{2}{name}\u{2}")
}

#[test]
fn every_template_is_drawn_by_a_captured_page() {
    // What the renders really draw, not what a recording says it does: a page, or a part one included (a module's admin
    // page comes in through `admin.html`).
    let copy = std::env::temp_dir().join(format!("relay-pages-{}", std::process::id()));
    let names = marked_templates(&copy);
    let pages = Pages::new(&copy);
    let drawn: String = captured()
        .iter()
        .map(|(file, p)| pages.render(p["template"].as_str().unwrap(), &p["context"]).unwrap_or_else(|e| panic!("{file}: {e:#}")))
        .collect();
    fs::remove_dir_all(&copy).unwrap();
    assert!(names.len() > 50, "the templates were not found: {names:?}");
    // `crew/offline.html` has no Jinja in it: the route sends the file as it is.
    let missing: Vec<&String> = names.iter().filter(|n| n.as_str() != "crew/offline.html" && !drawn.contains(&mark(n))).collect();
    assert!(missing.is_empty(), "{} templates that no captured page draws: {missing:?}", missing.len());
}

#[test]
fn static_urls_carry_the_files_version() {
    let root = app_dir();
    let url = static_url(&root, "relay-ui.js");
    assert!(url.starts_with("/static/relay-ui.js?v="), "{url}");
    assert!(url["/static/relay-ui.js?v=".len()..].chars().all(|c| c.is_ascii_hexdigit()), "{url}");
    assert_eq!(static_url(&root, "no-such-file.js"), "/static/no-such-file.js");
    assert!(static_file(&root, "../templates/admin.html").is_none());
    assert!(static_file(&root, "modules/../x").is_none());
}

mod serving {
    use super::app_dir;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use relay_server::statics;
    use tower::ServiceExt;

    async fn get(path: &str, inm: Option<&str>) -> axum::response::Response {
        let mut req = Request::builder().uri(path);
        if let Some(t) = inm {
            req = req.header("if-none-match", t);
        }
        statics::routes(&app_dir()).oneshot(req.body(Body::empty()).unwrap()).await.unwrap()
    }

    #[tokio::test]
    async fn a_file_asked_for_by_its_current_version_is_kept_and_a_stale_version_is_not() {
        let current = relay_server::pages::static_url(&app_dir(), "relay-ui.js");
        assert_eq!(get(&current, None).await.headers()["cache-control"], "public, max-age=31536000, immutable");
        assert_eq!(get("/static/relay-ui.js?v=1", None).await.headers()["cache-control"], "no-cache");
    }

    #[tokio::test]
    async fn a_static_file_is_served_with_revalidation_headers() {
        let res = get("/static/relay-ui.js", None).await;
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(res.headers()["cache-control"], "no-cache");
        assert!(res.headers()["content-type"].to_str().unwrap().contains("javascript"));
        assert!(res.headers().contains_key("etag") && res.headers().contains_key("last-modified"));
    }

    #[tokio::test]
    async fn an_unchanged_file_is_a_304_by_its_etag() {
        let etag = get("/static/tokens.css", None).await.headers()["etag"].to_str().unwrap().to_owned();
        assert_eq!(get("/static/tokens.css", Some(&etag)).await.status(), StatusCode::NOT_MODIFIED);
        assert_eq!(get("/static/tokens.css", Some("\"other\"")).await.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn a_module_serves_its_own_static_files_and_nothing_outside() {
        assert_eq!(get("/static/modules/propresenter/ppsongs.js", None).await.status(), StatusCode::OK);
        assert_eq!(get("/static/modules/propresenter/nothing.js", None).await.status(), StatusCode::NOT_FOUND);
        assert_eq!(get("/static/modules/nope/x.js", None).await.status(), StatusCode::NOT_FOUND);
        assert_eq!(get("/static/..%2Ftemplates%2Fadmin.html", None).await.status(), StatusCode::NOT_FOUND);
        assert_eq!(get("/static/", None).await.status(), StatusCode::NOT_FOUND);
    }
}
