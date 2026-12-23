//! The crew page's Chart tab (#814): the chord chart and lyrics of the item that is LIVE, or of any other on the plan, so a musician
//! needs no Planning Center login. Charts are licensed material, so both routes are for signed-in crew only.
//!
//! What an arrangement holds is kept for a short while, so a band's phones following LIVE ask Planning Center once. A chart file is
//! fetched by the Relay host and named by an id that says nothing about Planning Center's.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::extract::{RawQuery, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};
use sha1::{Digest, Sha1};

use crate::client::{pid, Op, PcError, Services};
use crate::plan::{self, s, text};
use crate::routes::Ctx;

/// How long an arrangement is kept: an edit in Planning Center shows within this.
const KEPT: Duration = Duration::from_secs(60);
/// The most items kept at once.
const MAX_KEPT: usize = 64;
const MAX_FILES: usize = 8;
/// The largest chart file served.
const MAX_FILE: u64 = 10 * 1024 * 1024;
/// The most characters of a chart or of lyrics sent.
const MAX_TEXT: usize = 20_000;

/// One chart file: what the page calls it, and where Planning Center holds it.
#[derive(Clone, Debug)]
struct File {
    reference: String,
    name: String,
    base: String,
    id: String,
    url: String,
}

#[derive(Clone, Debug, Default)]
struct Sheet {
    arrangement: String,
    chart: String,
    chart_key: String,
    lyrics: String,
    files: Vec<File>,
}

#[derive(Default)]
pub struct Sheets {
    kept: Mutex<BTreeMap<String, (Instant, Sheet)>>,
    /// One read at a time per sheet: phones asking together wait for the first.
    reading: Mutex<BTreeMap<String, Arc<tokio::sync::Mutex<()>>>>,
}

impl Sheets {
    fn get(&self, key: &str) -> Option<Sheet> {
        let kept = self.kept.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        kept.get(key).filter(|(at, _)| at.elapsed() < KEPT).map(|(_, v)| v.clone())
    }

    fn turn(&self, key: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut reading = self.reading.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        reading.retain(|_, turn| Arc::strong_count(turn) > 1);
        Arc::clone(reading.entry(key.to_owned()).or_default())
    }

    fn put(&self, key: String, sheet: Sheet) {
        let mut kept = self.kept.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        kept.retain(|_, (at, _)| at.elapsed() < KEPT);
        while kept.len() >= MAX_KEPT {
            let Some(oldest) = kept.iter().min_by_key(|(_, (at, _))| *at).map(|(k, _)| k.clone()) else { break };
            kept.remove(&oldest);
        }
        kept.insert(key, (Instant::now(), sheet));
    }
}

fn reference(base: &str, id: &str) -> String {
    Sha1::digest(format!("{base}/{id}").as_bytes()).iter().take(12).map(|b| format!("{b:02x}")).collect()
}

/// The chart files of one attachment list: Planning Center's rendered charts and any PDF.
fn files_in(list: &Value, base: &str, out: &mut Vec<File>) {
    for row in list.as_array().into_iter().flatten() {
        let (kind, content, filename, id) = (s(row, "pco_type"), s(row, "content_type"), s(row, "filename"), text(&row["id"]));
        let chart = kind.starts_with("AttachmentChart::") || content == "application/pdf" || filename.to_lowercase().ends_with(".pdf");
        if !chart || id.is_empty() || out.len() >= MAX_FILES {
            continue;
        }
        let name = [s(row, "name"), filename, "Chart".to_owned()].into_iter().find(|n| !n.is_empty()).unwrap_or_default();
        out.push(File { reference: reference(base, &id), name: name.chars().take(120).collect(), base: base.to_owned(), id, url: s(row, "url") });
    }
}

async fn read(client: &dyn Services, st: &str, plan_id: &str, item: &Value) -> Result<Sheet, PcError> {
    let mut sheet = Sheet::default();
    let (song, arrangement, item_id) = (s(item, "song_id"), s(item, "arrangement_id"), s(item, "id"));
    let cut = |t: String| t.chars().take(MAX_TEXT).collect::<String>();
    if let (Ok(song), Ok(arrangement)) = (pid(&song), pid(&arrangement)) {
        let got = client.call(Op::Arrangement { song: song.to_owned(), arrangement: arrangement.to_owned() }).await?;
        sheet = Sheet { arrangement: s(&got, "name"), chart: cut(s(&got, "chord_chart")), chart_key: s(&got, "chord_chart_key"), lyrics: cut(s(&got, "lyrics")), files: Vec::new() };
        let list = client.call(Op::ArrangementAttachments { song: song.to_owned(), arrangement: arrangement.to_owned() }).await?;
        files_in(&list, &format!("/services/v2/songs/{song}/arrangements/{arrangement}/attachments"), &mut sheet.files);
    }
    let (st, plan_id, item_id) = (pid(st)?, pid(plan_id)?, pid(&item_id)?);
    let list = client.call(Op::ItemAttachments { st: st.to_owned(), plan: plan_id.to_owned(), item: item_id.to_owned() }).await?;
    files_in(&list, &format!("/services/v2/service_types/{st}/plans/{plan_id}/items/{item_id}/attachments"), &mut sheet.files);
    Ok(sheet)
}

/// What was asked for: the service type, the item, and the file.
struct Asked {
    st: String,
    item: String,
    file: String,
}

fn asked(raw: Option<String>) -> Asked {
    let q: BTreeMap<String, String> = url::form_urlencoded::parse(raw.unwrap_or_default().as_bytes()).into_owned().collect();
    let get = |k: &str| q.get(k).cloned().unwrap_or_default();
    Asked { st: get("type"), item: get("item"), file: get("file") }
}

/// The followed service type asked for, else the one LIVE is running, else the first with a plan.
fn chosen(c: &Ctx, want: &str) -> Option<crate::follower::Track> {
    let with_plan: Vec<_> = c.follower.tracks().into_iter().filter(|t| t.plan.is_some()).collect();
    if let Some(t) = with_plan.iter().find(|t| t.st == want) {
        return Some(t.clone());
    }
    let at = crate::follower::now();
    let running = with_plan.iter().position(|t| plan::running(t.live.as_ref(), at)).unwrap_or(0);
    with_plan.into_iter().nth(running)
}

/// The plan's items without its headers, the LIVE one, and the one to show: the asked one, else LIVE's, else the first song.
fn pick(track: &crate::follower::Track, want: &str) -> (Vec<Value>, String, Option<Value>) {
    let items: Vec<Value> = track.items.iter().filter(|i| i["type"] != "header").cloned().collect();
    let current = track.live.as_ref().filter(|l| plan::running(Some(l), crate::follower::now())).map_or_default(|l| s(&l["current"], "item"));
    let by = |id: &str| items.iter().find(|i| s(i, "id") == id).cloned();
    let shown = by(want).or_else(|| by(&current)).or_else(|| items.iter().find(|i| i["type"] == "song").cloned()).or_else(|| items.first().cloned());
    let live = by(&current).map_or_default(|_| current.clone());
    (items, live, shown)
}

async fn sheet_for(c: &Ctx, st: &str, plan_id: &str, item: &Value) -> Result<Sheet, Response> {
    let key = format!("{st}:{plan_id}:{}:{}", s(item, "id"), s(item, "arrangement_id"));
    if let Some(found) = c.sheets.get(&key) {
        return Ok(found);
    }
    let turn = c.sheets.turn(&key);
    let _held = turn.lock().await;
    if let Some(found) = c.sheets.get(&key) {
        return Ok(found);
    }
    let Some(client) = c.follower.client() else { return Err(refused(503, "Planning Center is not connected.")) };
    match read(client.as_ref(), st, plan_id, item).await {
        Ok(sheet) => {
            c.sheets.put(key, sheet.clone());
            Ok(sheet)
        }
        Err(e) => {
            tracing::warn!("Planning Center chart: {}", e.detail());
            Err(refused(e.route_status(), e.operator_message()))
        }
    }
}

fn refused(status: u16, sentence: &str) -> Response {
    (StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY), Json(json!({"detail": sentence}))).into_response()
}

pub async fn chart(State(c): State<Ctx>, RawQuery(raw): RawQuery) -> Response {
    let want = asked(raw);
    let types: Vec<Value> = c.follower.tracks().iter().filter(|t| t.plan.is_some()).map(|t| json!({"id": t.st, "name": c.follower.label(&t.st)})).collect();
    let Some(track) = chosen(&c, &want.st) else { return Json(json!({"types": types, "plan": null, "items": [], "live": null, "item": null})).into_response() };
    let plan_id = track.plan.as_ref().map_or_default(|p| s(p, "id"));
    let (items, live, shown) = pick(&track, &want.item);
    let item = match &shown {
        None => Value::Null,
        Some(item) => {
            let mut out = json!({"id": item["id"], "title": item["title"], "type": item["type"], "key": item["key"], "files": []});
            if item["type"] == "song" {
                let sheet = match sheet_for(&c, &track.st, &plan_id, item).await {
                    Ok(sheet) => sheet,
                    Err(r) => return r,
                };
                out["arrangement"] = json!(sheet.arrangement);
                out["chart"] = json!(sheet.chart);
                out["chart_key"] = json!(sheet.chart_key);
                out["lyrics"] = json!(sheet.lyrics);
                out["files"] = sheet.files.iter().map(|f| json!({"ref": f.reference, "name": f.name})).collect();
            }
            out
        }
    };
    Json(json!({
        "types": types, "type": track.st, "plan": track.plan.as_ref().map(|p| json!({"title": p["title"], "dates": p["dates"]})),
        "items": items.iter().map(|i| json!({"id": i["id"], "title": i["title"], "type": i["type"], "key": i["key"]})).collect::<Vec<_>>(),
        "live": if live.is_empty() { Value::Null } else { json!(live) }, "item": item,
    }))
    .into_response()
}

pub async fn file(State(c): State<Ctx>, RawQuery(raw): RawQuery) -> Response {
    let want = asked(raw);
    let gone = || refused(404, "That file is no longer on the plan.");
    let Some(track) = chosen(&c, &want.st).filter(|t| t.st == want.st) else { return gone() };
    let plan_id = track.plan.as_ref().map_or_default(|p| s(p, "id"));
    let Some(item) = track.items.iter().find(|i| s(i, "id") == want.item && i["type"] == "song") else { return gone() };
    let sheet = match sheet_for(&c, &track.st, &plan_id, item).await {
        Ok(sheet) => sheet,
        Err(r) => return r,
    };
    let Some(found) = sheet.files.iter().find(|f| f.reference == want.file) else { return gone() };
    let Some(client) = c.follower.client() else { return refused(503, "Planning Center is not connected.") };
    match fetch(client.as_ref(), found).await {
        // Only a PDF is passed on: anything else from an upload could run as a page of Relay's.
        Ok(bytes) if bytes.starts_with(b"%PDF") => {
            let mut r = Response::new(Body::from(bytes));
            let h = r.headers_mut();
            h.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/pdf"));
            h.insert(header::CONTENT_DISPOSITION, HeaderValue::from_static("inline; filename=\"chart.pdf\""));
            h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
            h.insert(header::CACHE_CONTROL, HeaderValue::from_static("private, max-age=60"));
            r
        }
        Ok(_) => refused(415, "That file is not a PDF."),
        Err(e) => {
            tracing::warn!("Planning Center chart file: {}", e.detail());
            refused(e.route_status(), e.operator_message())
        }
    }
}

async fn fetch(client: &dyn Services, file: &File) -> Result<Vec<u8>, PcError> {
    // `open` answers with the address to fetch; an attachment that already carries one does without it.
    let opened = client.call(Op::OpenAttachment { base: file.base.clone(), id: file.id.clone() }).await.map(|v| text(&v));
    let url = match opened {
        Ok(url) if !url.is_empty() => url,
        _ => file.url.clone(),
    };
    let mut chunks = client.download(&url, MAX_FILE).await?;
    let mut out = Vec::new();
    while let Some(chunk) = chunks.recv().await {
        out.extend_from_slice(&chunk?);
    }
    Ok(out)
}
