#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! The crew chart (#814), plan notes (#815) and the service timing report (#816), followed from a Planning Center answered from tables.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::http::request::Parts;
use axum::http::{Request, StatusCode};
use axum::response::Response;
use bytes::Bytes;
use http_body_util::BodyExt;
use relay_core::future::BoxFuture;
use relay_core::{Authorizer, Host, Module, SettingsStore, Shutdown};
use relay_module_planning_center::client::{Download, Op, PcError, Rate, Services};
use relay_module_planning_center::follower::{now, MakeClient, Track};
use relay_module_planning_center::{report, rundown, PlanningCenter};
use serde_json::{json, Value};
use tower::ServiceExt;

struct Pc {
    start: f64,
    /// What the open attachment holds.
    file: Mutex<Vec<u8>>,
}

impl Pc {
    fn item(&self, id: &str, title: &str, kind: &str, sequence: i64, ran: Option<(f64, Option<f64>)>) -> Value {
        let times = ran.map_or_else(Vec::new, |(from, to)| vec![json!({"item": id, "plan_time": "5", "live_start_at": self.start + from, "live_end_at": to.map(|t| self.start + t), "exclude": false})]);
        json!({"id": id, "title": title, "type": kind, "sequence": sequence, "length": 300, "position": "during", "key": "G",
               "song_id": if kind == "song" { "900" } else { "" }, "arrangement_id": if kind == "song" { "901" } else { "" }, "notes": [], "times": times})
    }
}

impl Services for Pc {
    fn call(&self, op: Op) -> BoxFuture<'_, Result<Value, PcError>> {
        Box::pin(async move {
            Ok(match op {
                Op::PlansFrom { .. } => json!([{"id": "1", "title": "Sunday", "dates": "Today", "sort_date": self.start,
                    "times": [{"id": "5", "type": "service", "name": "", "starts_at": self.start, "ends_at": self.start + 3600.0}]}]),
                Op::Items { .. } => json!([
                    self.item("11", "Worship", "header", 1, None),
                    self.item("12", "=Opener", "song", 2, Some((0.0, Some(360.0)))),
                    self.item("13", "Video", "media", 3, None),
                    self.item("14", "Sermon", "item", 4, Some((360.0, Some(560.0)))),
                    self.item("15", "Closing", "song", 5, None),
                ]),
                Op::Live { .. } => json!({"id": "1", "controller": null, "current": null, "next": null}),
                Op::NoteCategories { .. } => json!([{"id": "3", "name": "Parking"}]),
                Op::PlanNotes { .. } => json!([{"category_id": "3", "category": "Parking", "content": "Use lot B", "team_ids": []},
                                               {"category_id": "4", "category": "Pastoral", "content": "Private", "team_ids": []}]),
                Op::Arrangement { .. } => json!({"name": "Original", "chord_chart": "G    C\nHello", "chord_chart_key": "A", "lyrics": "Hello"}),
                Op::ArrangementAttachments { .. } => json!([{"id": "77", "name": "Lead sheet", "filename": "lead.pdf", "content_type": "application/pdf", "url": "https://files.example/lead.pdf"}]),
                Op::OpenAttachment { .. } => json!("https://files.example/signed"),
                Op::ServiceTypes => json!([{"id": "7", "name": "Morning"}]),
                Op::TimeZone => json!("UTC"),
                Op::ItemAttachments { .. } | Op::Teams { .. } | Op::TeamMembers { .. } | Op::NeededPositions { .. } => json!([]),
                _ => Value::Null,
            })
        })
    }

    fn rate(&self) -> Rate {
        Rate::default()
    }

    fn download<'a>(&'a self, _url: &'a str, _limit: u64) -> BoxFuture<'a, Result<Download, PcError>> {
        Box::pin(async move {
            let (tx, rx) = tokio::sync::mpsc::channel(1);
            let file = self.file.lock().unwrap().clone();
            let _ = tx.send(Ok(Bytes::from(file))).await;
            Ok(rx)
        })
    }
}

struct Store(Mutex<HashMap<String, Value>>);

impl SettingsStore for Store {
    fn read(&self, key: &str) -> Option<Value> {
        self.0.lock().unwrap().get(key).cloned()
    }
    fn save(&self, key: &str, changes: &Value) -> Result<(), relay_core::AppError> {
        let mut m = self.0.lock().unwrap();
        let mut cur = m.get(key).cloned().unwrap_or_else(|| json!({}));
        for (k, v) in changes.as_object().into_iter().flatten() {
            cur[k] = v.clone();
        }
        m.insert(key.to_owned(), cur);
        Ok(())
    }
    fn replace(&self, key: &str, value: &Value) -> Result<(), relay_core::AppError> {
        self.0.lock().unwrap().insert(key.to_owned(), value.clone());
        Ok(())
    }
    fn add_secret(&self, _key: &str, _field: &str) {}
}

#[derive(Default)]
struct Gate {
    refuse: Mutex<Vec<&'static str>>,
}

impl Authorizer for Gate {
    fn require<'a>(&'a self, _r: &'a Parts, permission: &'static str) -> BoxFuture<'a, Result<(), Response>> {
        Box::pin(async move {
            if self.refuse.lock().unwrap().contains(&permission) {
                let mut r = Response::new(Body::empty());
                *r.status_mut() = StatusCode::FORBIDDEN;
                return Err(r);
            }
            Ok(())
        })
    }
}

struct Rig {
    module: PlanningCenter,
    pc: Arc<Pc>,
    gate: Arc<Gate>,
}

async fn rig() -> Rig {
    let pc = Arc::new(Pc { start: now().floor(), file: Mutex::new(b"%PDF-1.7 chart".to_vec()) });
    let saved = json!({"app_id": "id", "secret": "secret", "service_types": ["7"], "note_categories": ["3"]});
    let store = Arc::new(Store(Mutex::new(HashMap::from([("planning_center".to_owned(), saved)]))));
    let host = Host::new(Shutdown::new()).with_store(Arc::clone(&store) as _);
    let gate = Arc::new(Gate::default());
    host.set_authorizer(Arc::clone(&gate) as _);
    let held = Arc::clone(&pc);
    let maker: MakeClient = Arc::new(move |_: &Value| Some(Arc::clone(&held) as Arc<dyn Services>));
    let module = PlanningCenter::with_client(maker);
    module.attach(&host);
    let ctx = module.ctx().unwrap();
    let pool = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    ctx.report.open(pool).await.unwrap();
    ctx.follower.tick(pc.start).await;
    ctx.report.record(&ctx.follower).await;
    Rig { module, pc, gate }
}

async fn get(r: &Rig, uri: &str) -> (StatusCode, Vec<u8>) {
    let res = r.module.routes().oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap()).await.unwrap();
    let status = res.status();
    (status, res.into_body().collect().await.unwrap().to_bytes().to_vec())
}

async fn json_of(r: &Rig, uri: &str) -> Value {
    let (status, body) = get(r, uri).await;
    assert_eq!(status, StatusCode::OK, "{uri}");
    serde_json::from_slice(&body).unwrap()
}

#[tokio::test]
async fn the_timing_report_marks_what_was_skipped_or_never_timed() {
    let r = rig().await;
    // A second look at the same plan writes nothing twice.
    r.module.ctx().unwrap().report.record(&r.module.ctx().unwrap().follower).await;
    let all = json_of(&r, "/api/admin/planning-center/report").await;
    let services = all["services"].as_array().unwrap();
    assert_eq!(services.len(), 1);
    assert_eq!((services[0]["service_type"].as_str(), services[0]["timed"].as_i64(), services[0]["planned_s"].as_i64(), services[0]["actual_s"].as_i64()), (Some("Morning"), Some(2), Some(600), Some(560)));

    let one = json_of(&r, &format!("/api/admin/planning-center/report?service={}", services[0]["id"])).await;
    let rows: Vec<(&str, &str, Option<i64>)> = one["items"].as_array().unwrap().iter().map(|i| (i["title"].as_str().unwrap(), i["status"].as_str().unwrap(), i["difference_s"].as_i64())).collect();
    assert_eq!(rows, [("=Opener", "timed", Some(60)), ("Video", "skipped", None), ("Sermon", "timed", Some(-100)), ("Closing", "not timed", None)], "headers left out");

    let sermon = json_of(&r, "/api/admin/planning-center/report?item=sermon").await;
    assert_eq!(sermon["rows"].as_array().unwrap().len(), 1);

    let (status, csv) = get(&r, "/api/admin/planning-center/report.csv").await;
    let csv = String::from_utf8(csv).unwrap();
    assert_eq!(status, StatusCode::OK);
    assert!(csv.contains("\"'=Opener\""), "a title is never a formula: {csv}");
    assert!(csv.contains(",300,") && csv.contains("\"skipped\""), "{csv}");
}

#[test]
fn a_service_live_never_ran_is_not_recorded() {
    let mut track = Track::new("7");
    track.plan = Some(json!({"id": "1", "title": "Sunday", "times": [{"id": "5", "type": "service", "starts_at": 1000.0}]}));
    track.items = vec![json!({"id": "1", "title": "Song", "type": "song", "length": 60, "sequence": 1, "times": []})];
    assert!(report::collect(&track).is_empty());
    assert_eq!(report::csv_field("@a\"b"), "\"'@a\"\"b\"");
}

#[tokio::test]
async fn the_crew_chart_shows_a_song_and_serves_its_pdf() {
    let r = rig().await;
    let page = json_of(&r, "/api/crew/planning-center/chart").await;
    assert_eq!((page["item"]["title"].as_str(), page["item"]["chart_key"].as_str(), page["live"].clone()), (Some("=Opener"), Some("A"), Value::Null));
    assert_eq!(page["items"].as_array().unwrap().len(), 4, "headers left out");
    let file = page["item"]["files"][0]["ref"].as_str().unwrap().to_owned();
    assert_eq!(file.len(), 24, "an id of Relay's own, not Planning Center's");
    let uri = format!("/api/crew/planning-center/chart/file?type=7&item=12&file={file}");
    assert_eq!(get(&r, &uri).await, (StatusCode::OK, b"%PDF-1.7 chart".to_vec()));
    *r.pc.file.lock().unwrap() = b"<script>".to_vec();
    assert_eq!(get(&r, &uri).await.0, StatusCode::UNSUPPORTED_MEDIA_TYPE, "only a PDF is passed on");
    assert_eq!(get(&r, "/api/crew/planning-center/chart/file?type=7&item=12&file=000").await.0, StatusCode::NOT_FOUND);
    let other = json_of(&r, "/api/crew/planning-center/chart?item=14").await;
    assert_eq!((other["item"]["type"].as_str(), other["item"]["files"].clone()), (Some("item"), json!([])));

    r.gate.refuse.lock().unwrap().push("planning_center.chart");
    for uri in ["/api/crew/planning-center/chart", uri.as_str()] {
        assert_eq!(get(&r, uri).await.0, StatusCode::FORBIDDEN, "{uri}");
    }
}

#[tokio::test]
async fn only_notes_of_chosen_categories_reach_the_rundown() {
    let r = rig().await;
    let ctx = r.module.ctx().unwrap();
    let track = ctx.follower.track("7").unwrap();
    assert_eq!(track.notes.len(), 1, "the other category is not even kept");
    let settings = ctx.follower.settings();
    let (out, _) = rundown::build(&track, &settings, r.pc.start, &ctx.follower.zone(), "", &mut rand::thread_rng());
    assert_eq!(out["plan_notes"], json!([{"category": "Parking", "text": "Use lot B", "teams": [], "team_ids": []}]));
    assert!(!out.to_string().contains("Private"));
}
