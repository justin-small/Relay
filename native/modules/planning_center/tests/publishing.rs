#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! The Publishing calls (`test_youtube_schedule.py`'s "Publishing calls against a fake Planning Center", #411) and the `plan.api` capability the YouTube module
//! reads them through (#673), against a fake Planning Center on 127.0.0.1 over real sockets.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use relay_core::caps::{PlanApi, PLAN_API};
use relay_core::{Host, Net, SettingsStore, Shutdown};
use relay_module_planning_center::client::{Client, Services};
use relay_module_planning_center::follower::MakeClient;
use relay_module_planning_center::publishing::Publishing;
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

type Seen = Arc<Mutex<Vec<(String, String, Value, String)>>>;

/// `(method, path, body, content-type)` of every request, and a fake that answers the Publishing paths the Python test's did.
async fn fake() -> (String, Seen) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let seen: Seen = Arc::default();
    let s = Arc::clone(&seen);
    let at = base.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else { return };
            let (s, at) = (Arc::clone(&s), at.clone());
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                let head_end = loop {
                    let n = sock.read(&mut chunk).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                    if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        break i + 4;
                    }
                };
                let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
                let mut lines = head.split("\r\n");
                let mut first = lines.next().unwrap_or("").split(' ');
                let (method, path) = (first.next().unwrap_or("").to_owned(), first.next().unwrap_or("").to_owned());
                let headers: HashMap<String, String> = lines.take_while(|l| !l.is_empty()).filter_map(|l| l.split_once(": ")).map(|(k, v)| (k.to_lowercase(), v.to_owned())).collect();
                let want: usize = headers.get("content-length").and_then(|v| v.parse().ok()).unwrap_or(0);
                while buf.len() < head_end + want {
                    let n = sock.read(&mut chunk).await.unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                }
                let body: Value = serde_json::from_slice(&buf[head_end..]).unwrap_or(Value::Null);
                s.lock().unwrap().push((method.clone(), path.clone(), body.clone(), headers.get("content-type").cloned().unwrap_or_default()));
                let reply = answer(&method, &path, &body).replace("AT", &at);
                let text = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len());
                let _ = sock.write_all(text.as_bytes()).await;
            });
        }
    });
    (base, seen)
}

fn answer(method: &str, path: &str, body: &Value) -> String {
    let doc = if method == "PATCH" {
        json!({"data": {"type": "EpisodeTime", "id": body["data"]["id"], "attributes": {"video_url": body["data"]["attributes"]["video_url"], "streaming_service": "youtube"}}})
    } else if path.starts_with("/publishing/v2/channels?") {
        json!({"data": [{"id": "1", "attributes": {"name": "Live", "enable_watch_live": true}}, {"id": "2", "attributes": {"name": "Old", "archived": true}}]})
    } else if path.starts_with("/publishing/v2/channels/1/episodes") {
        json!({"data": [{"id": "10", "attributes": {"title": "Sunday", "published_live_at": "2026-11-15T14:45:00Z"}, "relationships": {"episode_times": {"data": [{"type": "EpisodeTime", "id": "100"}]}}}],
               "included": [{"type": "EpisodeTime", "id": "100", "attributes": {"starts_at": "2026-11-15T15:00:00Z", "video_url": "https://www.youtube.com/watch?v=old"}}]})
    } else if path.starts_with("/publishing/v2/episodes/10/episode_times") {
        json!({"data": [{"type": "EpisodeTime", "id": "100", "attributes": {"video_url": "https://www.youtube.com/watch?v=old"}},
                        {"type": "EpisodeTime", "id": "101", "attributes": {"video_url": "https://www.youtube.com/watch?v=new"}}]})
    } else if path.starts_with("/services/v2/service_types/1/plans/2/items?") {
        json!({"data": [{"id": "5", "type": "Item", "attributes": {"item_type": "song", "title": "New Song", "sequence": 1},
                         "relationships": {"song": {"data": {"type": "Song", "id": "30"}}, "arrangement": {"data": {"type": "Arrangement", "id": "40"}}}}]})
    } else if path.starts_with("/services/v2/songs/30/arrangements/40/attachments?") {
        json!({"data": [
            {"id": "8", "attributes": {"filename": "New Song Chord Chart.pdf", "content_type": "application/pdf"}},
            {"id": "lyric_chart-40", "attributes": {"pco_type": "AttachmentChart::Lyric"}}]})
    } else if path.ends_with("/attachments/lyric_chart-40/open") {
        json!({"data": {"type": "AttachmentActivity", "attributes": {"attachment_url": "AT/sheet.pdf"}}})
    } else {
        json!({"data": []})
    };
    doc.to_string()
}

fn client(base: &str) -> Client {
    Client::new(Net::unrouted(), "id", "secret").with_base(base)
}

#[tokio::test]
async fn channels_episodes_and_the_video_link() {
    let (base, seen) = fake().await;
    let c = client(&base);
    let channels = c.channels().await.unwrap();
    let rows: Vec<(&str, bool)> = channels.as_array().unwrap().iter().map(|x| (x["id"].as_str().unwrap(), x["watch_live"].as_bool().unwrap())).collect();
    assert_eq!(rows, [("1", true)], "archived channels left out");

    let eps = c.episodes("1").await.unwrap();
    assert_eq!((&eps[0]["title"], &eps[0]["times"][0]["video_url"]), (&json!("Sunday"), &json!("https://www.youtube.com/watch?v=old")), "an episode with its included time");
    assert_eq!(eps[0]["live_at"], json!(1_794_753_900.0), "its live date as epoch seconds");

    let out = c.set_episode_video("10", "https://www.youtube.com/watch?v=new").await.unwrap();
    let patches: Vec<_> = seen.lock().unwrap().iter().filter(|r| r.0 == "PATCH").cloned().collect();
    assert_eq!(patches.iter().map(|p| p.1.as_str()).collect::<Vec<_>>(), ["/publishing/v2/episodes/10/episode_times/100"], "only the time without the link is changed");
    assert_eq!(patches[0].2, json!({"data": {"type": "EpisodeTime", "id": "100", "attributes": {"video_url": "https://www.youtube.com/watch?v=new"}}}), "a JSON:API body");
    assert_eq!(patches[0].3, "application/json", "sent as JSON");
    let urls: Vec<&str> = out.as_array().unwrap().iter().map(|t| t["video_url"].as_str().unwrap()).collect();
    assert_eq!(urls, ["https://www.youtube.com/watch?v=new"; 2], "both times now carry it");

    let before = seen.lock().unwrap().len();
    assert!(c.episodes("1/../../services").await.is_err(), "an id that is not digits is refused");
    assert!(c.set_episode_video("x", "https://example.com").await.is_err());
    assert_eq!(seen.lock().unwrap().len(), before, "and never reaches a path");
}

struct Store(Mutex<Value>);

impl SettingsStore for Store {
    fn read(&self, key: &str) -> Option<Value> {
        (key == "planning_center").then(|| self.0.lock().unwrap().clone())
    }
    fn save(&self, _: &str, changes: &Value) -> Result<(), relay_core::AppError> {
        for (k, v) in changes.as_object().into_iter().flatten() {
            self.0.lock().unwrap()[k] = v.clone();
        }
        Ok(())
    }
    fn replace(&self, _: &str, value: &Value) -> Result<(), relay_core::AppError> {
        *self.0.lock().unwrap() = value.clone();
        Ok(())
    }
    fn add_secret(&self, _: &str, _: &str) {}
}

#[tokio::test]
async fn the_capability_uses_the_token_saved_now_and_answers_in_fixed_sentences() {
    let (base, _) = fake().await;
    let store = Arc::new(Store(Mutex::new(json!({}))));
    let host = Host::new(Shutdown::new()).with_store(std::sync::Arc::clone(&store) as _);
    let make: MakeClient = Arc::new(move |s: &Value| {
        let (id, secret) = (s["app_id"].as_str()?, s["secret"].as_str()?);
        (!id.is_empty() && !secret.is_empty()).then(|| Arc::new(Client::new(Net::unrouted(), id, secret).with_base(&base)) as Arc<dyn Services>)
    });
    host.provide("planning_center", PLAN_API, Arc::new(PlanApi(Arc::new(Publishing::new(host.clone(), make)))));
    let api = host.using::<PlanApi>(PLAN_API).expect("offered");

    assert!(!api.0.connected(), "no token yet");
    assert_eq!(api.0.channels().await.unwrap_err(), "Planning Center is off or not connected.");
    *store.0.lock().unwrap() = json!({"app_id": "id", "secret": "secret"});
    assert!(api.0.connected(), "a token saved is used at once");
    let channels = api.0.channels().await.unwrap();
    assert_eq!(channels[0]["name"], json!("Live"));
    assert_eq!(api.0.episodes("1".into()).await.unwrap()[0]["id"], json!("10"));
    assert_eq!(api.0.set_episode_video("10".into(), "https://www.youtube.com/watch?v=new".into()).await.unwrap().as_array().unwrap().len(), 2);
    let err = api.0.episodes("1/../x".into()).await.unwrap_err();
    assert_eq!(err, "Planning Center sent something Relay could not read.", "a fixed sentence, never the detail");
}

#[tokio::test]
async fn check_ins_reads_use_the_saved_token_and_reach_only_check_ins() {
    use relay_core::caps::{PlanCheckins, PLAN_CHECKINS};
    let (base, seen) = fake().await;
    let store = Arc::new(Store(Mutex::new(json!({}))));
    let host = Host::new(Shutdown::new()).with_store(std::sync::Arc::clone(&store) as _);
    let make: MakeClient = Arc::new(move |s: &Value| {
        let (id, secret) = (s["app_id"].as_str()?, s["secret"].as_str()?);
        (!id.is_empty() && !secret.is_empty()).then(|| Arc::new(Client::new(Net::unrouted(), id, secret).with_base(&base)) as Arc<dyn Services>)
    });
    host.provide("planning_center", PLAN_CHECKINS, Arc::new(PlanCheckins(Arc::new(Publishing::new(host.clone(), make)))));
    let reads = host.using::<PlanCheckins>(PLAN_CHECKINS).expect("offered");
    assert!(!reads.0.connected());
    assert_eq!(reads.0.get("/check-ins/v2/events".into(), vec![]).await.unwrap_err().kind, "off", "no token: off");
    *store.0.lock().unwrap() = json!({"app_id": "id", "secret": "secret"});
    assert!(reads.0.connected());
    let doc = reads.0.get("/check-ins/v2/events".into(), vec![("filter".into(), "not_archived".into())]).await.unwrap();
    assert_eq!(doc, json!({"data": []}));
    assert!(seen.lock().unwrap().iter().any(|r| r.0 == "GET" && r.1.starts_with("/check-ins/v2/events?") && r.1.contains("filter=not_archived")), "the read went out with its query");
    let before = seen.lock().unwrap().len();
    for path in ["/services/v2/service_types", "/check-ins/../services/v2", "/check-ins/v2//events", "/check-ins/v2/events?x=1", "check-ins/v2/events"] {
        assert_eq!(reads.0.get(path.into(), vec![]).await.unwrap_err().kind, "http", "{path}");
    }
    assert_eq!(seen.lock().unwrap().len(), before, "nothing but Check-Ins is ever asked");
}

#[tokio::test]
async fn a_plan_song_comes_with_its_lyric_sheet_and_not_its_chord_chart() {
    let (base, seen) = fake().await;
    let got = client(&base).songs("1", "2").await.unwrap();
    assert_eq!(got[0]["title"], "New Song");
    assert_eq!(got[0]["pdf"], "eyJkYXRhIjpbXX0=", "the bytes at the address `open` answered with");
    let asked: Vec<(String, String)> = seen.lock().unwrap().iter().map(|r| (r.0.clone(), r.1.clone())).collect();
    assert!(asked.iter().any(|(m, p)| m == "POST" && p.ends_with("/arrangements/40/attachments/lyric_chart-40/open")), "{asked:?}");
}
