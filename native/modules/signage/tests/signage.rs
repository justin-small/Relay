#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! Signage on a real SQLite file made by the module's own migrations, with a fake directory of core screens: what `tests/test_signage.py`,
//! `test_signage_routes.py` and `test_signage_web.py` check of the Python module, minus the sources other modules provide.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::http::request::Parts;
use axum::http::{header, Method, Request, StatusCode};
use axum::response::Response;
use http_body_util::BodyExt;
use relay_core::future::BoxFuture;
use relay_core::caps::{BoardWidgets, ScheduleUsers, BOARD_WIDGETS, SCHEDULE_USERS_PREFIX};
use relay_core::screens::{AlertsCap, LinksCap, ListenerPorts, PageOutputs, ScreenDirectory, ScreenResult, ScreensCap, ALERTS, DB, LINKS, LISTENER_PORTS, NDI_OUTPUTS, SCREENS};
use relay_core::timewin::Date;
use relay_core::testkit::Store as Settings;
use relay_core::{Authorizer, Host, Module, SettingsStore, Shutdown};
use relay_module_signage::devices;
use relay_module_signage::live::Live;
use relay_module_signage::media::{self, Media};
use relay_module_signage::store::{Error, Store};
use relay_module_signage::{Service, Signage};
use serde_json::{json, Value};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use tower::ServiceExt;

/// An in-memory directory of core screens.
#[derive(Default)]
struct Directory {
    screens: Mutex<Vec<(i64, String, Vec<String>)>>,
}

impl ScreenDirectory for Directory {
    fn by_key<'a>(&'a self, key: &'a str) -> BoxFuture<'a, ScreenResult<Option<Value>>> {
        Box::pin(async move { Ok(self.screens.lock().unwrap().iter().find(|(_, _, k)| k.iter().any(|x| x == key)).map(|(id, n, _)| json!({"id": id, "name": n}))) })
    }
    fn adopt<'a>(&'a self, key: &'a str, name: &'a str, _heard: bool) -> BoxFuture<'a, ScreenResult<Value>> {
        Box::pin(async move {
            let mut s = self.screens.lock().unwrap();
            if let Some((id, n, k)) = s.iter_mut().find(|(_, n, _)| n.to_lowercase() == name.to_lowercase()) {
                k.push(key.to_owned());
                return Ok(json!({"id": *id, "name": n.clone()}));
            }
            let id = s.len() as i64 + 1;
            s.push((id, name.to_owned(), vec![key.to_owned()]));
            Ok(json!({"id": id, "name": name}))
        })
    }
    fn move_key<'a>(&'a self, old: &'a str, new: &'a str) -> BoxFuture<'a, ScreenResult<()>> {
        Box::pin(async move {
            for (_, _, k) in self.screens.lock().unwrap().iter_mut() {
                for x in k.iter_mut().filter(|x| x.as_str() == old) {
                    new.clone_into(x);
                }
            }
            Ok(())
        })
    }
    fn forget_key<'a>(&'a self, key: &'a str) -> BoxFuture<'a, ScreenResult<()>> {
        Box::pin(async move {
            for (_, _, k) in self.screens.lock().unwrap().iter_mut() {
                k.retain(|x| x != key);
            }
            Ok(())
        })
    }
    fn rename<'a>(&'a self, id: i64, name: &'a str, _panel_ok: bool) -> BoxFuture<'a, ScreenResult<i64>> {
        Box::pin(async move {
            if let Some(s) = self.screens.lock().unwrap().iter_mut().find(|(i, _, _)| *i == id) {
                name.clone_into(&mut s.1);
            }
            Ok(id)
        })
    }
    fn keys(&self, id: i64) -> BoxFuture<'_, ScreenResult<Vec<String>>> {
        Box::pin(async move { Ok(self.screens.lock().unwrap().iter().find(|(i, _, _)| *i == id).map_or_default(|(_, _, k)| k.clone())) })
    }
    fn get(&self, id: i64) -> BoxFuture<'_, ScreenResult<Option<Value>>> {
        Box::pin(async move {
            Ok(self.screens.lock().unwrap().iter().find(|(i, _, _)| *i == id).map(|(i, n, _)| {
                // A screen named `Held <kind> <ref>` is held on that by hand, as the Screens page does it.
                let (kind, held) = n.strip_prefix("Held ").and_then(|r| r.split_once(' ')).unwrap_or_default();
                json!({"id": i, "name": n, "normal_kind": "", "normal_ref": "", "during_kind": "", "during_ref": "", "during_schedule": "", "hold_kind": kind, "hold_ref": held, "last_board": ""})
            }))
        })
    }
    fn touch<'a>(&'a self, _id: i64, _address: &'a str) -> BoxFuture<'a, ScreenResult<()>> {
        Box::pin(async { Ok(()) })
    }
}

/// Every route open, and every audit entry kept.
#[derive(Default)]
struct Open(Mutex<Vec<String>>);

impl Authorizer for Open {
    fn require<'a>(&'a self, _r: &'a Parts, _p: &'static str) -> BoxFuture<'a, Result<(), Response>> {
        Box::pin(async { Ok(()) })
    }
    fn note<'a>(&'a self, _r: &'a Parts, action: &'a str, _s: &'a str, _t: &'a str, _d: Option<Value>) -> BoxFuture<'a, ()> {
        Box::pin(async move { self.0.lock().unwrap().push(action.to_owned()) })
    }
}

struct Rig {
    module: Signage,
    store: Arc<Service>,
    router: axum::Router,
    audit: Arc<Open>,
    dir: std::path::PathBuf,
    host: Host,
    settings: Arc<Settings>,
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn st(r: &Rig) -> &Store {
    &r.store.store
}

async fn rig() -> Rig {
    let dir = std::env::temp_dir().join(format!("relay-signage-{}-{:08x}", std::process::id(), rand::random::<u32>()));
    std::fs::create_dir_all(&dir).unwrap();
    let pool = SqlitePoolOptions::new().max_connections(2).connect_with(SqliteConnectOptions::new().filename(dir.join("relay.db")).create_if_missing(true).foreign_keys(true)).await.unwrap();
    let settings = Arc::new(Settings::new(HashMap::from([
        ("signage".to_owned(), json!({"port": 8090, "override_until": "next_change", "alert_screens": "all", "alert_groups": []})),
        ("timezone".to_owned(), json!("America/New_York")),
        ("schedules".to_owned(), json!([{"id": "svc1", "name": "Sunday services", "enabled": true, "windows": [{"repeat": "weekly", "days": [0], "start_time": "10:00", "stop_time": "12:00"}]}])),
    ])));
    let port = relay_core::ViewerPort::default();
    port.set(8080);
    let host = Host::new(Shutdown::new()).with_store(std::sync::Arc::clone(&settings) as _).with_viewer_port(port);
    let audit = Arc::new(Open::default());
    host.set_authorizer(std::sync::Arc::clone(&audit) as _);
    let media = Media::new(&dir, &dir.join("backups"));
    let store = Store::open(pool, Arc::new(Directory::default()), Arc::new(Live::default()), host.clone(), media).await.unwrap();
    let service = Service { store, app_dir: std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../app"), stopped: Shutdown::new(), feeds: Arc::default() };
    let module = Signage::with_service(host.clone(), service);
    let router = module.routes();
    let store = module_service(&module);
    Rig { module, store, router, audit, dir, host, settings }
}

#[tokio::test]
async fn a_refused_save_is_not_reported_as_saved() {
    let r = rig().await;
    let said = r.settings.refuses(r.router.clone(), "PUT", "/api/admin/signage/settings", &json!({"override_until": "cleared"})).await;
    assert!(said.contains("The signage settings could not be saved."), "{said}");
}

/// A screen is a panel feed (#211): the pane is told its pictures, and each is resized to the pane.
#[tokio::test]
async fn a_panel_is_sent_a_screens_pictures_at_its_pane_size() {
    use relay_core::Module as _;
    let r = rig().await;
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(64, 64, image::Rgb([255, 0, 0])).write_to(&mut png, image::ImageFormat::Png).unwrap();
    let media = upload(&r, "Red.png", png.into_inner()).await;
    let playlist = st(&r).playlist_create(&json!("Lobby")).await.unwrap()["id"].as_i64().unwrap();
    st(&r).playlist_set_items(playlist, &json!([{"source": "media", "ref": media["id"], "duration_s": 5, "transition": "fade"}])).await.unwrap();
    let screen = st(&r).screen_save(None, &json!({"name": "Lobby TV", "slug": "lobby-tv", "playlist_id": playlist})).await.unwrap()["id"].to_string();

    let ask = |screen: &str| {
        let q = [("screen".to_owned(), screen.to_owned())].into_iter().collect();
        r.module.stream("signage", &q, &axum::http::HeaderMap::new()).unwrap()
    };
    assert_eq!(ask("x").status(), StatusCode::BAD_REQUEST);
    let mut body = ask(&screen).into_body();
    let frame = body.frame().await.unwrap().unwrap().into_data().unwrap();
    let said: Value = serde_json::from_slice(frame.strip_prefix(b"data: ").unwrap()).unwrap();
    assert_eq!((said["state"].as_str(), said["name"].as_str(), said["items"][0]["s"].as_i64(), said["items"][0]["fade"].as_bool()), (Some("ok"), Some("Lobby TV"), Some(5), Some(true)), "{said}");

    let url = format!("/signage/_/panel/320x160/fit/{}", said["items"][0]["img"].as_str().unwrap());
    let (s, jpeg, h) = send_raw(&r, Method::GET, &url, None, "").await;
    assert_eq!((s, h[header::CONTENT_TYPE].to_str().unwrap()), (StatusCode::OK, "image/jpeg"));
    let shown = image::load_from_memory(&jpeg).unwrap().into_rgb8();
    assert_eq!(shown.dimensions(), (320, 160));
    assert!(shown.get_pixel(160, 80)[0] > 200 && shown.get_pixel(4, 80)[0] < 40, "the picture sits in the middle, on black");
    for bad in ["4000x160", "321x160"] {
        assert_eq!(send_raw(&r, Method::GET, &url.replace("320x160", bad), None, "").await.0, StatusCode::NOT_FOUND, "{bad}");
    }
}

/// CREW-22: a panel's feed and a TV's feed end when the module is switched off, not only when Relay shuts down.
#[tokio::test]
async fn switching_the_module_off_ends_the_open_streams() {
    use relay_core::Module as _;
    let r = rig().await;
    let screen = st(&r).screen_save(None, &json!({"name": "Lobby TV", "slug": "lobby-tv"})).await.unwrap()["id"].to_string();
    let q = [("screen".to_owned(), screen)].into_iter().collect();
    let mut panel = r.module.stream("signage", &q, &axum::http::HeaderMap::new()).unwrap().into_body();
    let request = Request::builder().uri("/signage/_/events/lobby-tv").body(Body::empty()).unwrap();
    let mut tv = r.router.clone().oneshot(request).await.unwrap().into_body();
    panel.frame().await.unwrap().unwrap();
    tv.frame().await.unwrap().unwrap();

    r.module.stop().await;
    for body in [panel, tv] {
        tokio::time::timeout(Duration::from_secs(5), body.collect()).await.expect("the stream ends").unwrap();
    }
}

/// The signage app (#1143, #1144): a device shows a code until it is entered, then follows whichever screen it is given.
#[tokio::test]
async fn a_device_is_added_by_its_code_and_follows_the_screen_it_is_given() {
    let r = rig().await;
    let lobby = st(&r).screen_save(None, &json!({"name": "Lobby TV", "slug": "lobby-tv"})).await.unwrap()["id"].clone();
    let cafe = st(&r).screen_save(None, &json!({"name": "Cafe", "slug": "cafe"})).await.unwrap()["id"].clone();
    let hello = || async { send(&r, Method::POST, "/signage/_/device", Some(json!({"key": "ab".repeat(16), "name": "Lobby  Chromecast", "model": "Chromecast", "platform": "Android TV 12", "version": "1.0"}))).await };

    let (s, first, _) = hello().await;
    let code = first["code"].as_str().unwrap().to_owned();
    assert_eq!((s, first["status"].as_str(), code.len()), (StatusCode::OK, Some("waiting"), 6));
    assert_eq!(first["viewer_port"], 8080, "where a live display finds its feeds");
    assert_eq!(hello().await.1["code"], code.as_str(), "the code does not change while it is on the screen");

    let add = |code: String, screen: Value| send(&r, Method::POST, "/api/admin/signage/devices", Some(json!({"code": code, "screen_id": screen})));
    assert_eq!(add("222222".into(), lobby.clone()).await.0, StatusCode::NOT_FOUND);
    assert_eq!(add(code.clone(), json!(99)).await.0, StatusCode::NOT_FOUND);
    assert_eq!(add(code.clone(), Value::Null).await.0, StatusCode::BAD_REQUEST);
    let typed = format!("{} {}", code[..3].to_lowercase(), &code[3..]);
    let (s, device, _) = add(typed, lobby.clone()).await;
    assert_eq!((s, device["name"].as_str(), device["screen_id"] == lobby, device["seen_s"].as_i64()), (StatusCode::OK, Some("Lobby Chromecast"), true, Some(0)));
    assert!(device.get("key_hash").is_none(), "{device}");
    let shown = hello().await.1;
    assert_eq!((&shown["path"], &shown["viewer_port"]), (&json!("/signage/lobby-tv"), &json!(8080)));
    assert_eq!(add(format!("{code}2"), lobby.clone()).await.0, StatusCode::NOT_FOUND, "one letter too many is not the code");
    assert_eq!(devices::read_code(&format!("{code}2")), None);
    for (model, platform, version) in [("Chromecast", "Android TV 12", "1.1"), ("Chromecast", "Android TV 14", "1.1"), ("Chromecast HD", "Android TV 14", "1.1")] {
        let updated = json!({"key": "AB".repeat(16), "name": "Other", "model": model, "platform": platform, "version": version});
        assert_eq!(send(&r, Method::POST, "/signage/_/device", Some(updated)).await.0, StatusCode::OK);
        let d = st(&r).devices().await.unwrap().remove(0);
        assert_eq!([&d["name"], &d["model"], &d["platform"], &d["app_version"]], ["Lobby Chromecast", model, platform, version]);
    }
    assert_eq!(add(code, lobby.clone()).await.0, StatusCode::NOT_FOUND, "a code works once");

    let path = format!("/api/admin/signage/devices/{}", device["id"]);
    let (s, moved, _) = send(&r, Method::PUT, &path, Some(json!({"screen_id": cafe}))).await;
    assert_eq!((s, moved["name"].as_str()), (StatusCode::OK, Some("Lobby Chromecast")));
    assert_eq!(hello().await.1["path"], "/signage/cafe");
    assert_eq!(send(&r, Method::PUT, &path, Some(json!({"name": " "}))).await.0, StatusCode::BAD_REQUEST);

    // Its screen is deleted: still added, with nothing to show until it is given another.
    st(&r).screen_delete(cafe.as_i64().unwrap()).await.unwrap();
    let said = hello().await.1;
    assert_eq!((said["status"].as_str(), said["path"].is_null()), (Some("paired"), true));
    let (_, page, _) = send(&r, Method::GET, "/api/admin/signage", None).await;
    assert_eq!((page["devices"][0]["platform"].as_str(), page["devices"][0]["screen_id"].is_null()), (Some("Android TV 12"), true));

    assert_eq!(send(&r, Method::DELETE, &path, None).await.0, StatusCode::OK);
    assert_eq!(send(&r, Method::DELETE, &path, None).await.0, StatusCode::NOT_FOUND);
    assert_eq!(hello().await.1["status"], "waiting");
    assert_eq!(*r.audit.0.lock().unwrap(), ["signage.device_add", "signage.device_update", "signage.device_delete"]);
}

#[tokio::test]
async fn a_hello_that_is_not_a_devices_is_refused_and_only_so_many_may_wait() {
    let r = rig().await;
    let hello = |key: String| send(&r, Method::POST, "/signage/_/device", Some(json!({"key": key})));
    for key in ["", "short", &"g".repeat(32), &"a".repeat(65)] {
        assert_eq!(hello(key.to_owned()).await.0, StatusCode::BAD_REQUEST, "{key}");
    }
    assert_eq!(send(&r, Method::POST, "/signage/_/device", Some(json!([]))).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(send(&r, Method::POST, "/signage/_/device", Some(json!({"name": "x".repeat(3000)}))).await.0, StatusCode::PAYLOAD_TOO_LARGE);
    for i in 0..devices::WAITING_MAX {
        assert_eq!(hello(format!("{i:032x}")).await.0, StatusCode::OK);
    }
    assert_eq!(hello("f".repeat(32)).await.0, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(hello(format!("{:032x}", 0)).await.0, StatusCode::OK, "one already waiting keeps its code");
}

quickcheck::quickcheck! {
    /// Whatever is typed, a code read from it is six characters a device could be showing.
    fn a_typed_code_is_read_or_refused(typed: String) -> bool {
        devices::read_code(&typed).is_none_or(|c| c.len() == 6 && c.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit()) && !c.contains(['I', 'O', '0', '1']))
    }

    fn a_code_is_read_in_any_case_and_spacing(picks: Vec<u8>, dash: bool) -> bool {
        let chars = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
        let code: String = (0..6).map(|i| char::from(chars[usize::from(picks.get(i).copied().unwrap_or(0)) % 32])).collect();
        let typed = format!(" {}{}{}", code[..3].to_lowercase(), if dash { "-" } else { " " }, &code[3..]);
        devices::read_code(&typed) == Some(code)
    }
}

fn module_service(m: &Signage) -> Arc<Service> {
    m.slot().lock().unwrap().clone().unwrap()
}

async fn send(r: &Rig, method: Method, uri: &str, body: Option<Value>) -> (StatusCode, Value, axum::http::HeaderMap) {
    let (status, bytes, headers) = send_raw(r, method, uri, body.map(|b| b.to_string().into_bytes()), "application/json").await;
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null), headers)
}

async fn send_raw(r: &Rig, method: Method, uri: &str, body: Option<Vec<u8>>, ctype: &str) -> (StatusCode, Vec<u8>, axum::http::HeaderMap) {
    let mut req = Request::builder().method(method).uri(uri);
    if body.is_some() {
        req = req.header(header::CONTENT_TYPE, ctype);
    }
    let mut req = req.body(body.map_or_else(Body::empty, Body::from)).unwrap();
    req.extensions_mut().insert("127.0.0.1:1".parse::<SocketAddr>().unwrap());
    let resp = r.router.clone().oneshot(req).await.unwrap();
    let (parts, body) = resp.into_parts();
    (parts.status, body.collect().await.unwrap().to_bytes().to_vec(), parts.headers)
}

/// A tiny JPEG-shaped file (the type is read from its first bytes) with a distinguishing tail.
fn jpeg(tag: u8) -> Vec<u8> {
    let mut v = vec![0xff, 0xd8, 0xff, 0xe0, 0, 16, b'J', b'F', b'I', b'F', 0, 1, 1, 0, 0, 1];
    v.extend(std::iter::repeat_n(tag, 200));
    v
}

async fn upload(r: &Rig, name: &str, bytes: Vec<u8>) -> Value {
    let (s, b, _) = send_raw(r, Method::POST, &format!("/api/admin/signage/media?name={name}&width=640&height=360"), Some(bytes), "application/octet-stream").await;
    assert_eq!(s, StatusCode::OK, "{}", String::from_utf8_lossy(&b));
    serde_json::from_slice(&b).unwrap()
}

#[tokio::test]
async fn a_video_can_be_read_in_parts_so_a_player_can_seek() {
    let r = rig().await;
    let file = jpeg(7);
    let name = format!("{}.jpg", upload(&r, "Seek.jpg", file.clone()).await["sha256"].as_str().unwrap());
    let ask = |range: Option<&'static str>| {
        let mut req = Request::builder().uri(format!("/signage/_/media/{name}"));
        if let Some(range) = range {
            req = req.header(header::RANGE, range);
        }
        let router = r.router.clone();
        async move {
            let (parts, body) = router.oneshot(req.body(Body::empty()).unwrap()).await.unwrap().into_parts();
            (parts.status, body.collect().await.unwrap().to_bytes().to_vec(), parts.headers)
        }
    };
    let said = |h: &axum::http::HeaderMap, k: header::HeaderName| h.get(k).map_or_default(|v| v.to_str().unwrap().to_owned());

    let (s, body, h) = ask(None).await;
    assert_eq!((s, body == file), (StatusCode::OK, true));
    assert_eq!((said(&h, header::ACCEPT_RANGES), said(&h, header::CONTENT_LENGTH), said(&h, header::CONTENT_TYPE)), ("bytes".to_owned(), file.len().to_string(), "image/jpeg".to_owned()));

    let (s, body, h) = ask(Some("bytes=4-9")).await;
    assert_eq!((s, body.as_slice()), (StatusCode::PARTIAL_CONTENT, &file[4..10]));
    assert_eq!((said(&h, header::CONTENT_RANGE), said(&h, header::CONTENT_LENGTH)), (format!("bytes 4-9/{}", file.len()), "6".to_owned()));
    assert_eq!(said(&h, header::CACHE_CONTROL), "public, max-age=31536000, immutable");

    let (s, body, _) = ask(Some("bytes=-3")).await;
    assert_eq!((s, body.as_slice()), (StatusCode::PARTIAL_CONTENT, &file[file.len() - 3..]));

    let (s, _, h) = ask(Some("bytes=9000-")).await;
    assert_eq!((s, said(&h, header::CONTENT_RANGE)), (StatusCode::RANGE_NOT_SATISFIABLE, format!("bytes */{}", file.len())));
    assert_eq!(said(&h, header::CACHE_CONTROL), "", "a refusal is not kept for a year");
}

fn epoch_of(y: i64, m: i64, d: i64, hh: i64, mm: i64) -> i64 {
    Date::new(y, m, d).days() * 86400 + hh * 3600 + mm * 60
}

#[tokio::test]
async fn media_is_named_by_its_content_and_its_type_is_read_from_its_bytes() {
    assert_eq!(media::sniff(&jpeg(1)), Some("jpg"));
    assert_eq!(media::sniff(b"\x89PNG\r\n\x1a\n\0\0\0\0"), Some("png"));
    assert_eq!(media::sniff(b"RIFF\0\0\0\0WEBPVP8 "), Some("webp"));
    assert_eq!(media::sniff(b"GIF89a\0\0\0\0\0\0"), Some("gif"));
    assert_eq!(media::sniff(b"\0\0\0\x18ftypmp42\0\0"), Some("mp4"));
    assert_eq!(media::sniff(b"\x1a\x45\xdf\xa3\0\0\0\0\0\0\0\0"), Some("webm"));
    assert_eq!(media::sniff(b"MZ\x90\0\0\0\0\0\0\0\0\0"), None);
    assert!(media::parse_file_name(&format!("{}.jpg", "a".repeat(64))).is_some());
    assert!(media::parse_file_name("../etc/passwd").is_none() && media::parse_file_name(&format!("{}.exe", "a".repeat(64))).is_none());

    let r = rig().await;
    let a = upload(&r, "Welcome.jpg", jpeg(1)).await;
    let again = upload(&r, "Same.jpg", jpeg(1)).await;
    assert_eq!(a["sha256"], again["sha256"], "the same bytes are one file");
    assert_eq!((a["kind"].clone(), a["mime"].clone(), a["width"].clone(), a["name"].clone()), (json!("image"), json!("image/jpeg"), json!(640), json!("Welcome.jpg")));
    let name = format!("{}.jpg", a["sha256"].as_str().unwrap());
    let (s, body, h) = send_raw(&r, Method::GET, &format!("/signage/_/media/{name}"), None, "").await;
    assert_eq!((s, body.len(), h["cache-control"].to_str().unwrap()), (StatusCode::OK, jpeg(1).len(), "public, max-age=31536000, immutable"));
    assert_eq!(send(&r, Method::GET, "/signage/_/media/..%2Fconfig.json", None).await.0, StatusCode::NOT_FOUND);
    assert!(r.dir.join("backups").join("signage-media").join(&name).is_file(), "a copy goes in the backups folder");
    let (s, b, _) = send_raw(&r, Method::POST, "/api/admin/signage/media", Some(b"MZ this is a program, not a picture".to_vec()), "application/octet-stream").await;
    assert_eq!(s, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    assert!(String::from_utf8_lossy(&b).contains("not an image or video signage can play"));
    let lib = send(&r, Method::GET, "/api/admin/signage", None).await.1;
    assert_eq!(lib["media"].as_array().unwrap().len(), 2, "two rows, one file");

    // a thumbnail is made by the browser; the server only keeps it
    let id = a["id"].as_str().unwrap();
    let (s, _, _) = send_raw(&r, Method::PUT, &format!("/api/admin/signage/media/{id}/thumb"), Some(b"RIFF\0\0\0\0WEBPVP8 data".to_vec()), "image/webp").await;
    assert_eq!(s, StatusCode::OK);
    let (s, _, h) = send_raw(&r, Method::GET, &format!("/api/admin/signage/media/{id}/thumb"), None, "").await;
    assert_eq!((s, h["content-type"].to_str().unwrap()), (StatusCode::OK, "image/webp"));
    // a browser that cannot make WebP sends a JPEG, and it is served as one
    assert_eq!(send_raw(&r, Method::PUT, &format!("/api/admin/signage/media/{id}/thumb"), Some(jpeg(1)), "image/webp").await.0, StatusCode::OK);
    let (_, _, h) = send_raw(&r, Method::GET, &format!("/api/admin/signage/media/{id}/thumb"), None, "").await;
    assert_eq!(h["content-type"].to_str().unwrap(), "image/jpeg");
    assert_eq!(send_raw(&r, Method::PUT, &format!("/api/admin/signage/media/{id}/thumb"), Some(b"not an image at all".to_vec()), "image/webp").await.0, StatusCode::UNSUPPORTED_MEDIA_TYPE);

    // renaming, and deleting a file a playlist uses is refused with the playlist's name
    assert_eq!(send(&r, Method::PATCH, &format!("/api/admin/signage/media/{id}"), Some(json!({"name": "  Hello   there "}))).await.0, StatusCode::OK);
    let pl = send(&r, Method::POST, "/api/admin/signage/playlists", Some(json!({"name": "Lobby loop"}))).await.1;
    let pid = pl["id"].as_i64().unwrap();
    assert_eq!(send(&r, Method::PUT, &format!("/api/admin/signage/playlists/{pid}/items"), Some(json!({"items": [{"ref": id, "duration_s": 5}]}))).await.0, StatusCode::OK);
    let (s, body, _) = send(&r, Method::DELETE, &format!("/api/admin/signage/media/{id}"), None).await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert_eq!(body["error"], "That file is in use in Lobby loop. Take it out of those playlists first.");
    send(&r, Method::PUT, &format!("/api/admin/signage/playlists/{pid}/items"), Some(json!({"items": []}))).await;
    assert_eq!(send(&r, Method::DELETE, &format!("/api/admin/signage/media/{id}"), None).await.0, StatusCode::OK);
    assert!(r.dir.join("signage").join("media").join(&name).is_file(), "the other row still names the file");
    let other = again["id"].as_str().unwrap();
    send(&r, Method::DELETE, &format!("/api/admin/signage/media/{other}"), None).await;
    assert!(!r.dir.join("signage").join("media").join(&name).exists(), "the last row going takes the file");
    assert!(r.audit.0.lock().unwrap().contains(&"signage.media_upload".to_owned()));
}

#[tokio::test]
async fn playlists_groups_and_screens_check_what_they_are_given() {
    let r = rig().await;
    let m = upload(&r, "One.jpg", jpeg(2)).await;
    let mid = m["id"].as_str().unwrap();
    let s = st(&r);
    assert_eq!(s.playlist_create(&json!("  ")).await, Err(Error::Invalid("Give the playlist a name.".into(), 400)));
    let p = s.playlist_create(&json!(" Sunday  loop ")).await.unwrap();
    let pid = p["id"].as_i64().unwrap();
    assert_eq!(p["name"], "Sunday loop");
    let bad: Vec<(Value, &str)> = vec![
        (json!([{"ref": "nope"}]), "An item names a file that is not in the library."),
        (json!([{"ref": mid, "duration_s": -1}]), "A duration must be between 0 seconds and a day."),
        (json!([{"ref": mid, "duration_s": "slow"}]), "A duration must be a number of seconds."),
        (json!([{"ref": mid, "start_date": "2026-02-30"}]), "That date does not exist."),
        (json!([{"ref": mid, "start_date": "12/25/2026"}]), "Dates are written YYYY-MM-DD."),
        (json!([{"ref": mid, "start_date": "2026-12-25", "end_date": "2026-12-01"}]), "An item ends before it starts."),
        (json!([{"ref": mid, "transition": "spin"}]), "Transition is cut or fade, and fit is fit or fill."),
        (json!([{"ref": ""}]), "An item has no file or source."),
        (json!(["x"]), "Each item must be an object."),
    ];
    for (items, why) in bad {
        assert_eq!(s.playlist_set_items(pid, &items).await, Err(Error::Invalid(why.into(), 400)), "{why}");
    }
    s.playlist_set_items(pid, &json!([{"ref": mid, "duration_s": 7, "start_date": "2026-12-01", "end_date": "2026-12-31"}, {"ref": mid}])).await.unwrap();
    let lists = s.playlists().await.unwrap();
    assert_eq!(lists[0]["items"].as_array().unwrap().len(), 2);
    assert_eq!((lists[0]["items"][0]["name"].clone(), lists[0]["items"][1]["duration_s"].clone(), lists[0]["items"][1]["transition"].clone()), (json!("One.jpg"), json!(10.0), json!("fade")));
    let copy = s.playlist_duplicate(pid, "").await.unwrap();
    assert_eq!(copy["name"], "Sunday loop (copy)");
    assert_eq!(s.playlist_set_items(999, &json!([])).await, Err(Error::Invalid("That playlist does not exist.".into(), 404)));
    assert_eq!(s.playlist_delete(copy["id"].as_i64().unwrap()).await, Ok(()));

    let g = s.group_save(None, &json!({"name": "Foyer", "playlist_id": pid})).await.unwrap();
    assert_eq!(g["playlist_id"], pid);
    assert_eq!(s.group_save(None, &json!({"name": "X", "playlist_id": 999})).await, Err(Error::Invalid("That playlist does not exist.".into(), 404)));
    let sc = s.screen_save(None, &json!({"name": "Lobby Left", "slug": "lobby-left", "group_id": g["id"], "sound": true})).await.unwrap();
    assert_eq!((sc["slug"].clone(), sc["sound"].clone(), sc["core_id"].clone()), (json!("lobby-left"), json!(true), json!(1)));
    assert_eq!(s.screen_save(None, &json!({"name": "Dup", "slug": "lobby-left"})).await, Err(Error::Invalid("Another screen already uses that address.".into(), 409)));
    assert_eq!(s.screen_save(None, &json!({"name": "Bad", "slug": "Bad Slug"})).await, Err(Error::Invalid("The address name uses lowercase letters, numbers and dashes, like lobby-left.".into(), 400)));
    assert_eq!(s.screen_save(None, &json!({"name": "G", "slug": "g", "group_id": 99})).await, Err(Error::Invalid("That group does not exist.".into(), 404)));
    let renamed = s.screen_save(sc["id"].as_i64(), &json!({"name": "Lobby L", "slug": "lobby-l", "group_id": g["id"]})).await.unwrap();
    assert_eq!(renamed["name"], "Lobby L", "the core screen follows the rename");
    assert_eq!(s.screen_by_slug("lobby-l").await.unwrap().unwrap()["core_id"], sc["core_id"], "and keeps its core screen when the address moves");
    assert!(s.screen_by_slug("lobby-left").await.unwrap().is_none());
    let made = s.ensure_screen(&json!({"id": 50, "name": "Hall TV"})).await.unwrap();
    assert_eq!(made["slug"], "hall-tv");
    s.set_default_playlist(made["core_id"].as_i64().unwrap(), Some(pid)).await.unwrap();
    assert_eq!(s.screen_by_slug("hall-tv").await.unwrap().unwrap()["playlist_id"], pid);
    s.screen_delete(made["id"].as_i64().unwrap()).await.unwrap();
    assert_eq!(s.screen_delete(made["id"].as_i64().unwrap()).await, Err(Error::Invalid("That screen does not exist.".into(), 404)));
}

#[tokio::test]
async fn what_a_screen_plays_follows_overrides_slots_and_defaults() {
    let r = rig().await;
    let m = upload(&r, "A.jpg", jpeg(3)).await;
    let mid = m["id"].as_str().unwrap();
    let s = st(&r);
    let mut ids = Vec::new();
    for name in ["Default", "Group", "Sunday", "Range", "Hand"] {
        let p = s.playlist_create(&json!(name)).await.unwrap();
        s.playlist_set_items(p["id"].as_i64().unwrap(), &json!([{"ref": mid}])).await.unwrap();
        ids.push(p["id"].as_i64().unwrap());
    }
    let g = s.group_save(None, &json!({"name": "Foyer", "playlist_id": ids[1]})).await.unwrap();
    let lone = s.screen_save(None, &json!({"name": "Alone", "slug": "alone", "playlist_id": ids[0]})).await.unwrap();
    let grouped = s.screen_save(None, &json!({"name": "Grouped", "slug": "grouped", "group_id": g["id"], "playlist_id": ids[0]})).await.unwrap();
    let nothing = s.screen_save(None, &json!({"name": "Bare", "slug": "bare"})).await.unwrap();

    // 2026-11-22 is a Sunday; 15:00 UTC is 10:00 in New York
    let sun_10 = epoch_of(2026, 11, 22, 15, 0);
    let plan = |sc: &Value, at: i64| {
        let (sc, s) = (sc.clone(), st(&r));
        async move { s.resolve(&sc, at, None, None).await.unwrap() }
    };
    assert_eq!((plan(&lone, sun_10).await["layer"].clone(), plan(&grouped, sun_10).await["layer"].clone(), plan(&nothing, sun_10).await["layer"].clone()), (json!("screen"), json!("group"), json!("none")));
    assert_eq!(plan(&grouped, sun_10).await["playlist_id"], ids[1], "a group's playlist beats the screen's own");
    assert_eq!(plan(&nothing, sun_10).await["why"], "Nothing assigned");

    // slots: bad ones are refused, good ones win by level, then a date range over a weekly slot
    for (slot, why) in [
        (json!({"target": "all"}), "Choose a playlist."),
        (json!({"target": "screen", "playlist_id": ids[2], "days": [0]}), "Choose a screen or a group."),
        (json!({"target": "all", "playlist_id": ids[2]}), "Choose the days of the week, or a range of dates."),
        (json!({"target": "all", "playlist_id": ids[2], "days": [9]}), "Days are 0 (Sunday) to 6 (Saturday)."),
        (json!({"target": "all", "playlist_id": ids[2], "days": [0], "start_time": "09:00"}), "Give both a start and an end time, or neither for the whole day."),
        (json!({"target": "all", "playlist_id": ids[2], "days": [0], "start_time": "9am", "end_time": "10:00"}), "Times are written HH:MM, 24-hour."),
        (json!({"target": "all", "playlist_id": ids[2], "days": [0], "start_time": "09:00", "end_time": "09:00"}), "The start and end time must differ."),
        (json!({"target": "all", "playlist_id": ids[2], "start_date": "2026-12-01"}), "A date range needs both a first and a last day."),
        (json!({"target": "all", "playlist_id": ids[2], "start_date": "2026-12-05", "end_date": "2026-12-01"}), "The range ends before it starts."),
        (json!({"target": "all", "playlist_id": ids[2], "schedule_ref": "bogus"}), "Choose one of the named schedules."),
    ] {
        assert_eq!(s.slot_save(None, &slot).await, Err(Error::Invalid(why.into(), 400)), "{why}");
    }
    assert_eq!(s.slot_save(None, &json!({"target": "all", "playlist_id": 999, "days": [0]})).await, Err(Error::Invalid("That playlist does not exist.".into(), 404)));
    let weekly = s.slot_save(None, &json!({"target": "all", "playlist_id": ids[2], "days": [0], "start_time": "09:00", "end_time": "11:30"})).await.unwrap();
    assert_eq!(weekly["days"], "0");
    let slots = s.slots().await.unwrap();
    assert_eq!(slots[0]["summary"], "Sun 9:00 AM-11:30 AM");
    assert_eq!(plan(&lone, sun_10).await["playlist_id"], ids[2], "a slot beats the default");
    assert_eq!(plan(&lone, epoch_of(2026, 11, 22, 17, 0)).await["layer"], "screen", "outside its hours the default is back");
    let range = s.slot_save(None, &json!({"target": "all", "playlist_id": ids[3], "start_date": "2026-11-20", "end_date": "2026-11-25"})).await.unwrap();
    let both = plan(&lone, sun_10).await;
    assert_eq!((both["playlist_id"].clone(), both["layer"].clone()), (json!(ids[3]), json!("schedule")), "a date range beats a weekly slot");
    assert!(both["why"].as_str().unwrap().ends_with("(1 other slot also match)"), "{}", both["why"]);
    let own = s.slot_save(None, &json!({"target": "screen", "target_id": lone["id"], "playlist_id": ids[4], "days": [0]})).await.unwrap();
    assert_eq!(plan(&lone, sun_10).await["playlist_id"], ids[4], "a screen's own slot beats the all-screens ones");
    assert_eq!(plan(&grouped, sun_10).await["playlist_id"], ids[3]);
    s.slot_delete(own["id"].as_i64().unwrap()).await.unwrap();
    s.slot_delete(range["id"].as_i64().unwrap()).await.unwrap();

    // a slot that names a schedule from the Schedules page covers its windows (Sundays 10:00 to 12:00)
    let named = s.slot_save(None, &json!({"target": "all", "playlist_id": ids[3], "schedule_ref": "schedule:relay:svc1"})).await.unwrap();
    assert_eq!(named["summary"], Value::Null);
    assert_eq!(s.slots().await.unwrap().iter().find(|x| x["id"] == named["id"]).unwrap()["summary"], "Schedule: Sunday services");
    assert_eq!(plan(&lone, sun_10).await["playlist_id"], ids[3]);
    assert_eq!(plan(&lone, epoch_of(2026, 11, 22, 14, 0)).await["layer"], "schedule", "09:00 matches the weekly slot, not the named one");
    assert_eq!(s.schedule_users("schedule:relay:svc1").await.unwrap()[0]["what"], "Slot on all screens");
    s.slot_delete(named["id"].as_i64().unwrap()).await.unwrap();

    // an override put on by hand lasts until the next change, or until cleared
    let until = s.override_set("screen", lone["id"].as_i64().unwrap(), ids[4], "next_change").await.unwrap();
    assert_eq!(until["expires_at"].as_str().unwrap().len(), 20, "an expiry is worked out from the schedule");
    assert_eq!(s.override_set("all", 0, ids[4], "cleared").await.unwrap()["expires_at"], "");
    assert_eq!(s.override_set("everything", 0, ids[4], "cleared").await, Err(Error::Invalid("Choose a screen, a group or all screens.".into(), 400)));
    assert_eq!(s.override_set("group", 99, ids[4], "cleared").await, Err(Error::Invalid("That group does not exist.".into(), 404)));
    let (now, over) = (epoch_of(2026, 11, 22, 15, 0), s.overrides().await.unwrap());
    assert_eq!(s.resolve(&nothing, now, None, Some(&over)).await.unwrap()["layer"], "override", "an override reaches a screen with nothing else");
    assert_eq!(s.resolve(&lone, now, None, Some(&over)).await.unwrap()["why"], "Put on by hand for this screen", "the more specific one wins");
    // a module's tag layer (ProPresenter's slide-note tags) is above the override and the schedule, and gone when the module takes it back
    let claimed = lone["id"].clone();
    r.host.provide("propresenter", "signage.layer.tag", Arc::new(relay_core::caps::SignageLayer(Box::new(move |screen: &Value, _now: i64| (screen["id"] == claimed).then(|| json!({"playlist_id": 4242, "why": "Put on by a tag"}))))));
    let tagged = s.resolve(&lone, now, None, Some(&over)).await.unwrap();
    assert_eq!((tagged["layer"].clone(), tagged["playlist_id"].clone(), tagged["why"].clone()), (json!("tag"), json!(4242), json!("Put on by a tag")), "a tag beats an override");
    assert_eq!(s.resolve(&nothing, now, None, Some(&over)).await.unwrap()["layer"], "override", "a screen the tag does not name is as before");
    r.host.withdraw_all("propresenter");
    assert_eq!(s.resolve(&lone, now, None, Some(&over)).await.unwrap()["layer"], "override", "the layer goes with the module");
    s.override_clear("screen", lone["id"].as_i64().unwrap()).await.unwrap();
    s.override_clear("all", 0).await.unwrap();
    assert_eq!(s.override_clear("all", 0).await, Err(Error::Invalid("There is no override to clear there.".into(), 404)));

    // the player's state: only items in date today, and the media url
    let state = s.player_state(&lone, epoch_of(2026, 11, 22, 17, 0)).await.unwrap();
    assert_eq!((state["screen"]["slug"].clone(), state["playlist"]["name"].clone(), state["today"].clone()), (json!("alone"), json!("Default"), json!("2026-11-22")));
    assert!(state["items"][0]["url"].as_str().unwrap().starts_with("/signage/_/media/"));
}

#[tokio::test]
async fn takeovers_banner_and_the_player_routes() {
    let r = rig().await;
    let m = upload(&r, "Push.jpg", jpeg(4)).await;
    let mid = m["id"].as_str().unwrap();
    let s = st(&r);
    let lone = s.screen_save(None, &json!({"name": "Alone", "slug": "alone"})).await.unwrap();
    let other = s.screen_save(None, &json!({"name": "Other", "slug": "other"})).await.unwrap();

    // push one file to one screen for a set time, and a live view to all
    assert_eq!(s.push_set("screen", 99, mid, "cleared", 0).await, Err(Error::Invalid("That screen does not exist.".into(), 404)));
    assert_eq!(s.push_set("screen", lone["id"].as_i64().unwrap(), "nope", "cleared", 0).await, Err(Error::Invalid("That file is not in the media library.".into(), 404)));
    assert_eq!(s.push_set("all", 0, mid, "seconds", 0).await, Err(Error::Invalid("Choose a time from 1 second to 24 hours.".into(), 400)));
    assert_eq!(s.live_view_set("all", 0, "weather").await, Err(Error::Invalid("Choose live captions or the service view.".into(), 400)));
    let pushed = s.push_set("screen", lone["id"].as_i64().unwrap(), mid, "once", 0).await.unwrap();
    s.live_view_set("all", 0, "captions").await.unwrap();
    let taken = s.takeover_rows().await.unwrap();
    assert_eq!(taken.iter().map(|t| t["label"].clone()).collect::<Vec<_>>(), vec![json!("Push.jpg"), json!("Live captions (translation)")]);
    assert_eq!(s.takeover_pick(&lone, &taken).unwrap()["kind"], "push", "a push beats a live view");
    assert_eq!(s.takeover_pick(&other, &taken).unwrap()["kind"], "live");
    let payload = s.takeover_payload(&lone, &taken).await.unwrap().unwrap();
    assert_eq!((payload["seconds"].clone(), payload["item"]["type"].clone(), payload["item"]["id"].clone()), (json!(10), json!("image"), json!(-pushed["id"].as_i64().unwrap())));
    let live = s.takeover_payload(&other, &taken).await.unwrap().unwrap();
    assert_eq!((live["path"].clone(), live["label"].clone()), (json!("/screen?stream=translation"), json!("Live captions (translation)")));
    // a "once" push the screen has played to its end is skipped
    s.finish_playing("alone", pushed["id"].as_i64().unwrap());
    assert_eq!(s.takeover_pick(&lone, &taken).unwrap()["kind"], "live");

    // what a board shows of it, and the button that ends it
    let items = vec![json!({"id": "t", "type": "signage.takeovers"}), json!({"id": "r", "type": "signage.return"})];
    let shown = relay_module_signage::board::data(Arc::clone(&r.store), items.clone()).await;
    assert_eq!((shown["t"]["rows"][0]["text"].clone(), shown["r"]["lit"].clone()), (json!("Alone: Push.jpg"), json!(true)));
    let press = |kind: &str| {
        let parts = Request::builder().body(()).unwrap().into_parts().0;
        relay_module_signage::board::press(Arc::clone(&r.store), r.host.clone(), relay_core::caps::Pressing { item: json!({"id": "r", "type": kind}), body: Value::Null, parts })
    };
    assert_eq!(press("signage.takeovers").await, json!({"ok": false, "error": "That button is off."}));
    assert_eq!(press("signage.return").await, json!({"ok": true}));
    let shown = relay_module_signage::board::data(Arc::clone(&r.store), items).await;
    assert_eq!((shown["t"]["rows"][0]["text"].clone(), shown["r"]["lit"].clone()), (json!("Every screen is playing its playlist"), json!(false)));
    s.live_view_set("all", 0, "captions").await.unwrap();
    let again = s.push_set("screen", lone["id"].as_i64().unwrap(), mid, "once", 0).await.unwrap();
    s.finish_playing("alone", again["id"].as_i64().unwrap());

    // alerts show as a banner on the chosen screens
    r.host.provide("test", ALERTS, Arc::new(AlertsCap(Box::new(|| vec![json!({"id": "a1", "to": "FOH booth", "from": "Drums"}), json!({"id": "a2", "to": "Stage", "from": ""})]))));
    assert_eq!(s.banner(&lone).unwrap(), json!({"text": "FOH booth (from Drums)", "count": 2}));
    assert_eq!(s.alert_sig(), vec!["a1".to_owned(), "a2".to_owned()]);
    r.settings.save("signage", &json!({"alert_screens": "none"})).unwrap();
    assert!(s.banner(&lone).is_none());
    r.settings.save("signage", &json!({"alert_screens": "groups", "alert_groups": [7]})).unwrap();
    assert!(s.banner(&lone).is_none(), "a screen in no group is not in the chosen groups");
    r.settings.save("signage", &json!({"alert_screens": "all"})).unwrap();

    // what the routes say: the player page, its state, the events, and a screen that is not there
    let (status, page, h) = send_raw(&r, Method::GET, "/signage/alone", None, "").await;
    let page = String::from_utf8(page).unwrap();
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains("<title>Alone</title>") && page.contains("var slug = \"alone\";") && page.contains("/signage/_/events/'"), "{page}");
    assert_eq!((h["referrer-policy"].to_str().unwrap(), h["cache-control"].to_str().unwrap()), ("no-referrer", "no-cache"));
    assert_eq!(send(&r, Method::GET, "/signage/nope", None).await.0, StatusCode::NOT_FOUND);
    assert_eq!(send(&r, Method::GET, "/signage/Bad%20Slug", None).await.0, StatusCode::NOT_FOUND);
    let (status, state, h) = send(&r, Method::GET, "/signage/_/state/alone", None).await;
    assert_eq!((status, h["cache-control"].to_str().unwrap()), (StatusCode::OK, "no-store"));
    assert_eq!((state["screen"]["name"].clone(), state["takeover"]["kind"].clone(), state["banner"]["count"].clone()), (json!("Alone"), json!("live"), json!(2)));
    assert!(state["server_time"].as_i64().unwrap() > 1_700_000_000_000);
    let (status, js, h) = send_raw(&r, Method::GET, "/signage/_/player.js", None, "").await;
    assert_eq!((status, h["content-type"].to_str().unwrap(), js.starts_with(b"/*") || !js.is_empty()), (StatusCode::OK, "text/javascript", true));
    // a TV's browser can be years old: CSS `inset` (Chrome 87) left the whole screen black on Android 8
    assert!(!page.contains("inset:") && !String::from_utf8(js).unwrap().contains("inset:"));

    // the player reports what it shows, and that it finished a push
    assert_eq!(send(&r, Method::POST, "/signage/_/now/alone", Some(json!({"item": 4, "label": "Slide"}))).await.1, json!({"ok": true}));
    assert_eq!(st(&r).now_playing("alone").unwrap().label, "Slide");
    // and which items would not load, by name on the Signage page
    let list = s.playlist_create(&json!("Loop")).await.unwrap()["id"].as_i64().unwrap();
    s.playlist_set_items(list, &json!([{"source": "media", "ref": mid}])).await.unwrap();
    let item = s.playlists().await.unwrap()[0]["items"][0]["id"].as_i64().unwrap();
    let skipped: Vec<Value> = [json!(item), json!("x"), json!(999_999)].into_iter().chain((0..50).map(|n| json!(-n))).collect();
    assert_eq!(send(&r, Method::POST, "/signage/_/now/alone", Some(json!({"item": 4, "label": "Slide", "skipped": skipped}))).await.0, StatusCode::OK);
    assert_eq!(st(&r).now_playing("alone").unwrap().skipped.len(), 8, "no more than a screen would send");
    let screens = send(&r, Method::GET, "/api/admin/signage", None).await.1["screens"].clone();
    let alone = screens.as_array().unwrap().iter().find(|x| x["slug"] == "alone").unwrap();
    assert_eq!(alone["now"]["skipped"], json!(["Push.jpg"]));
    assert_eq!(send_raw(&r, Method::POST, "/signage/_/now/alone", Some(b"{nope".to_vec()), "application/json").await.0, StatusCode::BAD_REQUEST);
    assert_eq!(send(&r, Method::POST, "/signage/_/done/alone", Some(json!({"id": 3}))).await.0, StatusCode::OK);
    assert_eq!(send(&r, Method::POST, "/signage/_/now/nope", Some(json!({}))).await.0, StatusCode::NOT_FOUND);

    // the event stream opens with the state, and sends again when something changes
    let mut req = Request::builder().method(Method::GET).uri("/signage/_/events/alone").body(Body::empty()).unwrap();
    req.extensions_mut().insert("127.0.0.1:1".parse::<SocketAddr>().unwrap());
    let resp = r.router.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.headers()["content-type"], "text/event-stream");
    let mut body = resp.into_body();
    let first = next_event(&mut body).await;
    assert_eq!(first["screen"]["slug"], "alone");
    s.takeover_clear_all().await.unwrap();
    let second = next_event(&mut body).await;
    assert_eq!(second["takeover"], Value::Null, "clearing the takeovers reaches the player");
    s.screen_delete(lone["id"].as_i64().unwrap()).await.unwrap();
    assert_eq!(next_event(&mut body).await, json!({"gone": true}), "a deleted screen is told it is gone");
}

async fn next_event(body: &mut Body) -> Value {
    let mut text = String::new();
    loop {
        let chunk = tokio::time::timeout(Duration::from_secs(5), body.frame()).await.expect("an event arrives").expect("the stream is open").unwrap();
        if let Some(d) = chunk.data_ref() {
            text.push_str(&String::from_utf8_lossy(d));
        }
        while let Some(end) = text.find("\n\n") {
            let frame: String = text.drain(..end + 2).collect();
            if let Some(j) = frame.strip_prefix("data: ") {
                let mut v: Value = serde_json::from_str(j.trim_end()).unwrap();
                if v.get("gone").is_some() {
                    v.as_object_mut().unwrap().remove("server_time");
                }
                return v;
            }
        }
    }
}

#[tokio::test]
async fn admin_routes_are_audited_and_settings_are_checked() {
    let r = rig().await;
    let (s, state, _) = send(&r, Method::GET, "/api/admin/signage", None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!((state["timezone"].clone(), state["named_schedules"][0]["summary"].clone(), state["sources"][0]["kind"].clone(), state["views"].as_array().unwrap().len()),
        (json!("America/New_York"), json!("Every Sun · 10:00 AM – 12:00 PM"), json!("media"), 3));
    assert_eq!(state["timezones"].as_array().unwrap().len(), 7);
    assert!(state["settings"]["port"].is_number(), "never saved, the page still gets every setting: {state}");
    for (body, why) in [
        (json!({"port": 80}), "The port is a number from 1024 to 65535."),
        (json!({"port": "x"}), "The port is a number from 1024 to 65535."),
        (json!({"override_until": "never"}), "A hand-chosen playlist lasts until the next scheduled change or until cleared."),
        (json!({"alert_screens": "some"}), "Alerts show on all screens, on chosen groups, or not at all."),
        (json!({"alert_groups": ["a"]}), "Choose groups from the list."),
        (json!({}), "Nothing to change."),
    ] {
        let (s, b, _) = send(&r, Method::PUT, "/api/admin/signage/settings", Some(body)).await;
        assert_eq!((s, b["error"].as_str().unwrap()), (StatusCode::BAD_REQUEST, why));
    }
    let (s, b, _) = send(&r, Method::PUT, "/api/admin/signage/settings", Some(json!({"port": 8123, "alert_screens": "groups"}))).await;
    assert_eq!((s, b["settings"]["port"].clone(), b["settings"]["alert_screens"].clone()), (StatusCode::OK, json!(8123), json!("groups")));
    assert_eq!(send(&r, Method::PUT, "/api/admin/signage/settings", Some(json!(["not", "an", "object"]))).await.0, StatusCode::UNPROCESSABLE_ENTITY);
    let (s, g, _) = send(&r, Method::POST, "/api/admin/signage/groups", Some(json!({"name": "Foyer"}))).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(send(&r, Method::PUT, &format!("/api/admin/signage/groups/{}", g["id"]), Some(json!({"name": "Foyer 2"}))).await.1["name"], "Foyer 2");
    assert_eq!(send(&r, Method::DELETE, "/api/admin/signage/groups/x", None).await.0, StatusCode::NOT_FOUND);
    assert_eq!(send(&r, Method::DELETE, &format!("/api/admin/signage/groups/{}", g["id"]), None).await.0, StatusCode::OK);
    assert_eq!(send(&r, Method::DELETE, &format!("/api/admin/signage/groups/{}", g["id"]), None).await.0, StatusCode::NOT_FOUND);
    assert_eq!(send(&r, Method::GET, "/api/admin/signage/sources/propresenter_slide", None).await.0, StatusCode::NOT_FOUND);
    assert_eq!(send(&r, Method::GET, "/api/admin/signage/sources/media", None).await.1, json!({"choices": []}));
    let seen = r.audit.0.lock().unwrap().clone();
    for a in ["signage.settings", "signage.group_create", "signage.group_update", "signage.group_delete"] {
        assert!(seen.contains(&a.to_owned()), "{a} in {seen:?}");
    }
    assert!(st(&r).live_version() > 0, "every change bumps the version the players watch");
}

/// What the server hands the module about its own listener.
fn listener_at(host: &Host, port: Arc<Mutex<Option<u16>>>) {
    host.provide("core", LISTENER_PORTS, Arc::new(ListenerPorts(Box::new(move |key: &str| if key == "signage.screens" { *port.lock().unwrap() } else { None }))));
}

#[tokio::test]
async fn a_screens_address_shows_the_port_that_was_opened() {
    let r = rig().await;
    assert_eq!(send(&r, Method::POST, "/api/admin/signage/screens", Some(json!({"name": "Lobby", "slug": "lobby"}))).await.0, StatusCode::OK);
    r.host.provide("core", LINKS, Arc::new(LinksCap(Box::new(|_: &str| vec!["10.0.0.5".to_owned()]))));
    let read = || async {
        let b = send(&r, Method::GET, "/api/admin/signage", None).await.1;
        (b["port"].clone(), b["screens"][0]["urls"][0].clone())
    };
    assert_eq!(read().await, (json!({"configured": 8090, "bound": null, "restart": false}), json!("http://10.0.0.5:8090/signage/lobby")), "nothing says which ports are open");
    let port = Arc::new(Mutex::new(Some(8095)));
    listener_at(&r.host, Arc::clone(&port));
    assert_eq!(read().await, (json!({"configured": 8090, "bound": 8095, "restart": true}), json!("http://10.0.0.5:8095/signage/lobby")));
    *port.lock().unwrap() = Some(8090);
    assert_eq!(read().await.0, json!({"configured": 8090, "bound": 8090, "restart": false}));
    *port.lock().unwrap() = None;
    assert_eq!(read().await.0, json!({"configured": 8090, "bound": null, "restart": true}), "the port could not be opened");
}

#[tokio::test]
async fn while_signage_is_on_each_screen_is_offered_as_a_page_and_its_schedules_and_widgets_are() {
    let r = rig().await;
    let host = Host::new(Shutdown::new()).with_store(std::sync::Arc::clone(&r.settings) as _);
    let pool = SqlitePoolOptions::new().connect_with(SqliteConnectOptions::new().filename(r.dir.join("on.db")).create_if_missing(true)).await.unwrap();
    host.provide("core", DB, Arc::new(pool));
    host.provide("core", SCREENS, Arc::new(ScreensCap(Arc::new(Directory::default()))));
    listener_at(&host, Arc::new(Mutex::new(Some(8095))));
    std::env::set_var("RELAY_HOME", &r.dir);
    let module = Signage::new();
    module.attach(&host);
    module.start(host.clone(), json!({})).await.unwrap();
    let pages = || host.using_all::<PageOutputs>(NDI_OUTPUTS).into_iter().flat_map(|(_, p)| (p.0)()).collect::<Vec<_>>();
    assert!(pages().is_empty());
    let r2 = module.routes();
    let mut req = Request::builder().method(Method::POST).uri("/api/admin/signage/screens").header(header::CONTENT_TYPE, "application/json").body(Body::from(json!({"name": "Lobby", "slug": "lobby"}).to_string())).unwrap();
    req.extensions_mut().insert("127.0.0.1:1".parse::<SocketAddr>().unwrap());
    host.set_authorizer(std::sync::Arc::clone(&r.audit) as _);
    assert_eq!(r2.oneshot(req).await.unwrap().status(), StatusCode::OK);
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while pages().is_empty() {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await; // allow-sleep: polls the list the module's task fills
        }
    })
    .await
    .expect("the new screen is offered");
    assert_eq!(pages(), vec![json!({"id": "signage:lobby", "name": "Signage (Lobby)", "group": "Signage", "url": "http://127.0.0.1:8095/signage/lobby", "alpha": false})]);
    assert!(host.using::<ScheduleUsers>(&format!("{SCHEDULE_USERS_PREFIX}signage")).is_some());
    assert!(host.using::<BoardWidgets>(&format!("{BOARD_WIDGETS}signage")).is_some());
    module.stop().await;
    assert!(pages().is_empty() && host.using::<ScheduleUsers>(&format!("{SCHEDULE_USERS_PREFIX}signage")).is_none(), "a module that is off offers nothing");
}

#[tokio::test]
async fn a_screen_is_turned_by_quarter_turns_and_keeps_its_turn_when_a_save_leaves_it_out() {
    let r = rig().await;
    let s = st(&r).screen_save(None, &json!({"name": "Door", "slug": "door"})).await.unwrap();
    assert_eq!(s["rotation"], 0);
    let id = s["id"].as_i64();
    let s = st(&r).screen_save(id, &json!({"name": "Door", "slug": "door", "rotation": 270})).await.unwrap();
    assert_eq!(s["rotation"], 270);
    let s = st(&r).screen_save(id, &json!({"name": "Door", "slug": "door"})).await.unwrap();
    assert_eq!(s["rotation"], 270);
    assert!(matches!(st(&r).screen_save(id, &json!({"name": "Door", "slug": "door", "rotation": 45})).await, Err(Error::Invalid(..))));
    let (_, state, _) = send(&r, Method::GET, "/signage/_/state/door", None).await;
    assert_eq!(state["screen"]["rotation"], 270);
}

/// A playlist holding one uploaded picture limited by `limits`, and what plays at each moment.
async fn limited(r: &Rig, limits: Value) -> i64 {
    let media = upload(r, "Kids.jpg", jpeg(3)).await;
    let list = st(r).playlist_create(&json!("Kids")).await.unwrap()["id"].as_i64().unwrap();
    let mut item = limits;
    item["ref"] = media["id"].clone();
    st(r).playlist_set_items(list, &json!([item])).await.unwrap();
    list
}

#[tokio::test]
async fn an_item_shows_only_while_its_schedule_is_open_and_a_copy_keeps_the_schedule() {
    let r = rig().await;
    let list = limited(&r, json!({"schedule_ref": "schedule:relay:svc1"})).await;
    let copy = st(&r).playlist_duplicate(list, "").await.unwrap()["id"].as_i64().unwrap();
    // The schedule is Sundays 10:00 to 12:00; 2026-11-22 is a Sunday and New York is five hours behind UTC then.
    for pid in [list, copy] {
        let count = |at: i64| {
            let store = st(&r);
            async move { store.playable_items(pid, at).await.unwrap().len() }
        };
        assert_eq!(count(epoch_of(2026, 11, 22, 14, 59)).await, 0, "before 10:00");
        assert_eq!(count(epoch_of(2026, 11, 22, 15, 0)).await, 1);
        assert_eq!(count(epoch_of(2026, 11, 22, 17, 0)).await, 0, "12:00 is outside");
        assert_eq!(count(epoch_of(2026, 11, 23, 16, 0)).await, 0, "a Monday");
    }
    let used = st(&r).schedule_users("schedule:relay:svc1").await.unwrap();
    assert_eq!(used.iter().map(|u| u["what"].as_str().unwrap()).collect::<Vec<_>>(), ["Item in playlist Kids", "Item in playlist Kids (copy)"]);

    r.settings.replace("schedules", &json!([{"id": "svc1", "name": "Sunday services", "enabled": false, "windows": []}])).unwrap();
    assert_eq!(st(&r).playlists().await.unwrap()[0]["items"][0]["not_showing"], "Its schedule is switched off");
    r.settings.replace("schedules", &json!([])).unwrap();
    assert_eq!(st(&r).playlists().await.unwrap()[0]["items"][0]["not_showing"], "Its schedule was deleted");
    assert!(st(&r).playable_items(list, epoch_of(2026, 11, 22, 15, 0)).await.unwrap().is_empty());

    for bad in [json!({"schedule_ref": "svc1"}), json!({"window_min": 0})] {
        let mut item = bad;
        item["ref"] = json!("countdown-is-not-media");
        item["source"] = json!("other");
        assert!(matches!(st(&r).playlist_set_items(list, &json!([item])).await, Err(Error::Invalid(..))), "{item}");
    }
}

#[tokio::test]
async fn a_countdown_counts_to_the_schedules_next_time_and_is_skipped_far_from_it() {
    let r = rig().await;
    let list = st(&r).playlist_create(&json!("Lobby")).await.unwrap()["id"].as_i64().unwrap();
    let item = |zero: &str| json!([{"source": "countdown", "ref": "schedule:relay:svc1", "heading": "Service starts in", "zero_text": zero, "window_min": 60}]);
    st(&r).playlist_set_items(list, &item("")).await.unwrap();
    let service = epoch_of(2026, 11, 22, 15, 0); // 10:00 in New York
    let at = |now: i64| {
        let store = st(&r);
        async move { store.playable_items(list, now).await.unwrap() }
    };
    assert!(at(service - 3601).await.is_empty(), "further away than the window");
    let shown = at(service - 299).await;
    assert_eq!((shown[0]["type"].as_str(), shown[0]["target_ms"].as_i64()), (Some("countdown"), Some(service * 1000)));
    assert!(at(service + 60).await.is_empty(), "nothing to say at zero, so it is skipped");

    st(&r).playlist_set_items(list, &item("We have started")).await.unwrap();
    assert_eq!(at(service + 60).await[0]["target_ms"].as_i64(), Some(service * 1000), "the message stays while the schedule is open");

    r.settings.replace("schedules", &json!([{"id": "svc1", "name": "Sunday services", "enabled": false, "windows": []}])).unwrap();
    assert!(at(service - 299).await.is_empty());
    let shown = st(&r).playlists().await.unwrap();
    assert_eq!(shown[0]["items"][0]["not_showing"], "Its schedule is switched off");
    assert_eq!(shown[0]["items"][0]["missing"], true);
}

#[tokio::test]
async fn a_schedule_that_follows_the_services_opens_for_signage() {
    let r = rig().await;
    let service = epoch_of(2026, 11, 22, 15, 0);
    r.host.provide("test", relay_core::caps::PLAN_STARTS, Arc::new(relay_core::caps::PlanStartsCap(Box::new(move |from, to| if (from..to).contains(&service) { vec![service] } else { Vec::new() }))));
    r.settings.replace("schedules", &json!([{"id": "svc1", "name": "Services", "enabled": true, "windows": [], "plan_times": true, "plan_before": 30, "plan_after": 60}])).unwrap();
    let (date, minute) = relay_core::schedules::local_of_utc((service - 600) / 60, &st(&r).tz_name());
    assert!(st(&r).open_ref("schedule:relay:svc1", date, minute), "inside the margin before the service");
    assert!(!st(&r).open_ref("schedule:relay:svc1", date, minute - 120), "and not two hours before");
}

#[tokio::test]
async fn two_once_pushes_to_different_targets_both_stay_finished() {
    let r = rig().await;
    let s = st(&r);
    let mid = upload(&r, "Once.jpg", jpeg(9)).await["id"].as_str().unwrap().to_owned();
    let screen = s.screen_save(None, &json!({"name": "Hall", "slug": "hall"})).await.unwrap();
    let mine = s.push_set("screen", screen["id"].as_i64().unwrap(), &mid, "once", 0).await.unwrap();
    let all = s.push_set("all", 0, &mid, "once", 0).await.unwrap();
    for p in [&mine, &all] {
        s.finish_playing("hall", p["id"].as_i64().unwrap());
    }
    let taken = s.takeover_rows().await.unwrap();
    assert_eq!(s.takeover_pick(&screen, &taken), None);
}

#[tokio::test]
async fn a_file_being_pushed_cannot_be_deleted() {
    let r = rig().await;
    let mid = upload(&r, "Live.jpg", jpeg(10)).await["id"].as_str().unwrap().to_owned();
    st(&r).push_set("all", 0, &mid, "cleared", 0).await.unwrap();
    let (status, body, _) = send(&r, Method::DELETE, &format!("/api/admin/signage/media/{mid}"), None).await;
    assert_eq!((status, body["error"].clone()), (StatusCode::CONFLICT, json!("That file is being pushed to screens. End the takeover first.")));
    st(&r).takeover_clear_all().await.unwrap();
    assert_eq!(send(&r, Method::DELETE, &format!("/api/admin/signage/media/{mid}"), None).await.0, StatusCode::OK);
}

#[tokio::test]
async fn seconds_given_without_a_mode_give_the_push_an_end() {
    let r = rig().await;
    let mid = upload(&r, "Timed.jpg", jpeg(11)).await["id"].as_str().unwrap().to_owned();
    let (status, row, _) = send(&r, Method::PUT, "/api/admin/signage/takeover", Some(json!({"kind": "push", "target": "all", "media_id": mid, "seconds": 30}))).await;
    assert_eq!((status, row["mode"].clone()), (StatusCode::OK, json!("seconds")), "{row}");
    assert_ne!(row["expires_at"], "");
}

#[tokio::test]
async fn the_free_disk_space_is_known_and_an_upload_must_leave_some() {
    let r = rig().await;
    let state = send(&r, Method::GET, "/api/admin/signage", None).await.1;
    assert!(state["storage"]["free"].as_i64().unwrap() > 0, "{}", state["storage"]);
    assert!(media::room_for(media::KEEP_FREE + 20, 10));
    assert!(!media::room_for(media::KEEP_FREE + 19, 10), "the library and its backup copy each take the size");
    assert!(!media::room_for(u64::MAX - 1, u64::MAX));
}

#[test]
fn a_backup_copy_goes_once_every_snapshot_is_newer_than_its_deletion() {
    let dir = std::env::temp_dir().join(format!("relay-signage-mirror-{:08x}", rand::random::<u32>()));
    let backups = dir.join("backups");
    let media = Media::new(&dir, &backups);
    let sha = "a".repeat(64);
    let name = format!("{sha}.jpg");
    std::fs::create_dir_all(media.mirror_dir()).unwrap();
    std::fs::write(media.mirror_dir().join(&name), jpeg(1)).unwrap();
    std::fs::write(backups.join("relay-20200101-000000.db.enc"), b"x").unwrap();
    assert_eq!(media.prune_mirror(&[]), 0, "a snapshot from before the deletion may name it");
    assert_eq!(media.prune_mirror(&[]), 0);
    std::fs::rename(backups.join("relay-20200101-000000.db.enc"), backups.join("relay-29990101-000000.db.enc")).unwrap();
    assert_eq!(media.prune_mirror(std::slice::from_ref(&sha)), 0, "the library has it again, so the count starts over");
    assert_eq!(media.prune_mirror(&[]), 1, "deleted before the only snapshot kept");
    assert!(!media.mirror_dir().join(&name).exists());
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn the_admin_list_and_preview_show_what_the_screens_page_set() {
    let r = rig().await;
    let s = st(&r);
    let pid = s.playlist_create(&json!("Held loop")).await.unwrap()["id"].as_i64().unwrap();
    s.screen_save(None, &json!({"name": format!("Held signage {pid}"), "slug": "held"})).await.unwrap();
    s.screen_save(None, &json!({"name": "Held board b1", "slug": "boarded"})).await.unwrap();
    r.settings.save("boards", &json!({})).unwrap();
    r.settings.replace("boards", &json!([{"id": "b1", "name": "Lobby board"}])).unwrap();
    let mid = upload(&r, "Over.jpg", jpeg(12)).await["id"].as_str().unwrap().to_owned();
    s.push_set("all", 0, &mid, "cleared", 0).await.unwrap();

    let admin = send(&r, Method::GET, "/api/admin/signage", None).await.1;
    let of = |slug: &str| admin["screens"].as_array().unwrap().iter().find(|x| x["slug"] == slug).unwrap().clone();
    let player = send(&r, Method::GET, "/signage/_/state/held", None).await.1;
    assert_eq!((of("held")["playing_playlist"]["id"].clone(), player["playlist"]["id"].clone()), (json!(pid), json!(pid)));
    assert_eq!(of("held")["playing_playlist"]["why"], "Chosen on the Screens page");
    let boarded = of("boarded");
    assert_eq!((boarded["board"].clone(), boarded["playing_playlist"].clone(), boarded["taken_over"].clone()), (json!("Lobby board"), Value::Null, Value::Null), "{boarded}");

    let preview = send(&r, Method::GET, "/api/admin/signage/preview?screen=held", None).await.1;
    assert_eq!(preview["playlist"]["id"], json!(pid));
    assert!(preview["takeover"]["item"]["url"].as_str().unwrap().starts_with("/api/admin/signage/file/"), "{preview}");
}

#[tokio::test]
async fn an_override_until_the_next_change_is_quick_with_many_slots() {
    let r = rig().await;
    let s = st(&r);
    let schedules: Vec<Value> = (0..200).map(|i| json!({"id": format!("off{i}"), "name": format!("Off {i}"), "enabled": false, "windows": [{"repeat": "weekly", "days": [0, 1, 2, 3, 4, 5, 6], "start_time": "10:00", "stop_time": "12:00"}]})).collect();
    r.settings.replace("schedules", &json!(schedules)).unwrap();
    let pid = s.playlist_create(&json!("Loop")).await.unwrap()["id"].as_i64().unwrap();
    for i in 0..200 {
        s.slot_save(None, &json!({"target": "all", "playlist_id": pid, "schedule_ref": format!("schedule:relay:off{i}")})).await.unwrap();
    }
    s.screen_save(None, &json!({"name": "Busy", "slug": "busy"})).await.unwrap();
    let began = std::time::Instant::now();
    let row = s.override_set("all", 0, pid, "next_change").await.unwrap();
    assert!(began.elapsed() < Duration::from_secs(10), "{:?}", began.elapsed());
    assert_eq!(row["expires_at"], "", "nothing on the schedule ever changes");
}
