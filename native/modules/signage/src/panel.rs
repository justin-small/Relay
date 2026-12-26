//! A screen as a panel feed (#211): what a panel is sent over `/stream?stream=signage`, and its pictures resized to the pane.
//! Panels play images only; video, web pages and countdowns are left out.

use std::convert::Infallible;
use std::path::Path;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::http::{header, HeaderValue};
use axum::response::Response;
use futures_core::Stream;
use image::{DynamicImage, ImageDecoder, ImageReader, Limits, RgbImage};
use serde_json::{json, Value};
use tokio::sync::{mpsc, OwnedSemaphorePermit};

use crate::store::Store;
use crate::{media, routes, Service};

pub const STREAM: &str = "signage";
/// The most pictures a panel is told about: its line buffer is small.
pub const ITEMS_MAX: usize = 16;
/// The most panel streams open at once.
pub const STREAMS_MAX: usize = 128;
/// The most resized pictures kept on disk.
const CACHE_MAX: usize = 200;
/// A pane side, in pixels. A multiple of 16 keeps the panel's JPEG decoder from padding the picture.
const SIDE: std::ops::RangeInclusive<u32> = 160..=1280;
const DEFAULT_S: i64 = 10;
const HEARTBEAT_S: u32 = 15;

/// `WxH`, or `None` when it is not a pane size.
pub fn pane_size(w: &str, h: &str) -> Option<(u32, u32)> {
    let side = |s: &str| s.parse::<u32>().ok().filter(|n| SIDE.contains(n) && n % 16 == 0);
    Some((side(w)?, side(h)?))
}

/// What a panel needs of a player item that is an uploaded image: its stored name, whether it fills the pane, and its seconds.
/// The panel asks for `/signage/_/panel/<w>x<h>/<fit|fill>/<img>` itself, at its pane's size.
fn picture(item: &Value, seconds: &Value) -> Option<Value> {
    let name = item["url"].as_str()?.strip_prefix(media::PUBLIC_PREFIX)?;
    // A playlist's seconds are kept as a decimal.
    #[allow(clippy::cast_possible_truncation, reason = "clamped to a day first")]
    let seconds = seconds.as_f64().filter(|s| *s > 0.0).map_or(DEFAULT_S, |s| s.ceil().min(86_400.0) as i64);
    (item["type"] == "image" && media::parse_file_name(name).is_some()).then(|| json!({"img": name, "fill": item["fit"] == "fill", "s": seconds}))
}

/// What a panel is told, from what a browser screen would be told. `path` is the screen's own page on `port`, for the signage app, which
/// plays all of it and not only its pictures.
pub fn view(payload: &Value, port: i64) -> Value {
    if payload["gone"] == true {
        return json!({"type": STREAM, "state": "gone", "items": []});
    }
    let items: Vec<Value> = payload["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|i| {
            let mut p = picture(i, &i["duration_s"])?;
            p["fade"] = json!(i["transition"] == "fade");
            Some(p)
        })
        .take(ITEMS_MAX)
        .collect();
    let state = if payload["board"].is_object() { "board" } else { "ok" };
    let mut out = json!({"type": STREAM, "state": state, "name": payload["screen"]["name"], "port": port, "items": items});
    if let Some(slug) = payload["screen"]["slug"].as_str() {
        out["path"] = json!(Store::player_path(slug));
    }
    let taken = &payload["takeover"];
    if let Some(mut push) = picture(&taken["item"], &taken["seconds"]) {
        push["once"] = json!(taken["mode"] == "once");
        push["id"] = taken["id"].clone();
        out["push"] = push;
    }
    out
}

struct Frames(mpsc::Receiver<Bytes>);

impl Stream for Frames {
    type Item = Result<Bytes, Infallible>;
    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.0.poll_recv(cx).map(|f| f.map(Ok))
    }
}

async fn now(s: &Service, id: i64) -> Option<Value> {
    let screens = s.store.screens().await.ok()?;
    let payload = match screens.iter().find(|x| x["id"].as_i64() == Some(id)) {
        Some(screen) => routes::player_payload(s, screen).await.ok()?,
        None => json!({"gone": true}),
    };
    Some(view(&payload, routes::served_port(&s.store.host)))
}

/// The event stream for one pane: the screen's pictures now, and again whenever they change.
pub fn stream(s: Arc<Service>, id: i64, permit: OwnedSemaphorePermit) -> Response {
    let (tx, rx) = mpsc::channel::<Bytes>(4);
    let shutdown = s.store.host.shutdown.clone();
    tokio::spawn(async move {
        let _permit = permit;
        let mut last = None::<Value>;
        let (mut seen, mut quiet) = (None, 0_u32);
        loop {
            // Edits, alerts and the minute hand (a slot starting, a date turning) can each change what plays.
            let key = (s.store.live_version(), s.store.alert_sig(), crate::store::epoch_secs() / 60);
            if seen.as_ref() != Some(&key) {
                if let Some(next) = now(&s, id).await {
                    seen = Some(key);
                    if last.as_ref() != Some(&next) {
                        if tx.send(Bytes::from(format!("data: {next}\n\n"))).await.is_err() {
                            return;
                        }
                        last = Some(next);
                        quiet = 0;
                    }
                }
            }
            tokio::select! {
                () = tokio::time::sleep(Duration::from_secs(1)) => {}
                () = tx.closed() => return,
                () = shutdown.wait() => return,
                () = s.stopped.wait() => return,
            }
            quiet += 1;
            if quiet >= HEARTBEAT_S {
                quiet = 0;
                if tx.send(Bytes::from_static(b": keepalive\n\n")).await.is_err() {
                    return;
                }
            }
        }
    });
    let mut resp = Response::new(Body::from_stream(Frames(rx)));
    let h = resp.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/event-stream"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache, no-transform"));
    h.insert("x-accel-buffering", HeaderValue::from_static("no"));
    resp
}

/// The screens a panel's menu may pick, kept current for a caller that cannot wait on the database.
pub async fn refresh_offers(s: &Service, offers: &Mutex<Vec<(i64, String)>>) {
    let Ok(screens) = s.store.screens().await else { return };
    let list = screens.iter().filter_map(|x| Some((x["id"].as_i64()?, x["name"].as_str()?.to_owned()))).collect();
    if let Ok(mut o) = offers.lock() {
        *o = list;
    }
}

/// The image at `src` as a `w` x `h` baseline JPEG, fitted inside on black or filling it.
pub fn render(src: &Path, w: u32, h: u32, fill: bool) -> Option<Vec<u8>> {
    let mut reader = ImageReader::open(src).ok()?.with_guessed_format().ok()?;
    let mut limits = Limits::default();
    (limits.max_image_width, limits.max_image_height) = (Some(16_384), Some(16_384));
    reader.limits(limits);
    let mut decoder = reader.into_decoder().ok()?;
    let turned = decoder.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = DynamicImage::from_decoder(decoder).ok()?;
    img.apply_orientation(turned);
    let filter = image::imageops::FilterType::Triangle;
    let scaled = if fill { img.resize_to_fill(w, h, filter) } else { img.resize(w, h, filter) }.into_rgba8();
    let mut canvas = RgbImage::new(w, h);
    let (left, top) = (w.saturating_sub(scaled.width()) / 2, h.saturating_sub(scaled.height()) / 2);
    for (x, y, p) in scaled.enumerate_pixels() {
        let [r, g, b, a] = p.0;
        let on_black = |c: u8| u8::try_from(u16::from(c) * u16::from(a) / 255).unwrap_or(u8::MAX);
        if let Some(out) = canvas.get_pixel_mut_checked(left + x, top + y) {
            out.0 = [on_black(r), on_black(g), on_black(b)];
        }
    }
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 82).encode_image(&canvas).ok()?;
    Some(out)
}

/// Keep `jpeg` as `file`, dropping the oldest pictures past [`CACHE_MAX`].
pub fn keep(file: &Path, jpeg: &[u8]) {
    let Some(folder) = file.parent() else { return };
    let tmp = file.with_extension(format!("{}.tmp", crate::rand_hex(8)));
    if std::fs::create_dir_all(folder).and_then(|()| std::fs::write(&tmp, jpeg)).and_then(|()| std::fs::rename(&tmp, file)).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return;
    }
    let Ok(dir) = std::fs::read_dir(folder) else { return };
    let mut kept: Vec<_> = dir.filter_map(Result::ok).filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path()))).collect();
    if kept.len() > CACHE_MAX {
        kept.sort();
        for (_, old) in kept.iter().take(kept.len() - CACHE_MAX) {
            let _ = std::fs::remove_file(old);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_uploaded_pictures_reach_a_panel() {
        let name = format!("{}.png", "a".repeat(64));
        let url = format!("{}{name}", media::PUBLIC_PREFIX);
        let payload = json!({"screen": {"name": "Lobby", "slug": "lobby-tv"}, "items": [
            {"type": "image", "url": url, "duration_s": 5, "transition": "fade", "fit": "fill"},
            {"type": "video", "url": url},
            {"type": "page", "url": "/elsewhere"},
            {"type": "countdown"},
        ], "takeover": {"id": 4, "mode": "once", "seconds": 8, "item": {"type": "image", "url": url, "fit": "fit"}}});
        let v = view(&payload, 8090);
        assert_eq!(v["items"], json!([{"img": name, "fill": true, "s": 5, "fade": true}]));
        assert_eq!(v["push"], json!({"img": name, "fill": false, "s": 8, "once": true, "id": 4}));
        assert_eq!((&v["port"], &v["path"]), (&json!(8090), &json!("/signage/lobby-tv")), "where the signage app plays all of it");
        assert_eq!(view(&json!({"gone": true}), 1)["state"], "gone");
    }

    #[test]
    fn pane_sizes_are_bounded() {
        assert_eq!(pane_size("800", "1280"), Some((800, 1280)));
        for (w, h) in [("0", "160"), ("161", "160"), ("1296", "160"), ("160", "x"), ("99999999999", "160")] {
            assert_eq!(pane_size(w, h), None, "{w}x{h}");
        }
    }
}
