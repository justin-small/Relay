#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! The panels' clock feed (#222): which start it counts down to, the offset and thresholds it sends, what counts as a change, and the
//! feed answered by a running server, with the speaker timer a module offers.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use relay_auth::{Auth, Cost, NewUser};
use relay_core::caps::{ItemLeft, PlanItemLeftCap, PLAN_ITEM_LEFT};
use relay_core::config::Config;
use relay_core::timewin::Date;
use relay_core::{Host, Registry, Shutdown};
use relay_server::app::{App, Options};
use relay_server::clock::{next_start, payload, signature, utc_offset_s};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const NY: &str = "America/New_York";

fn utc(y: i64, m: i64, d: i64, h: i64, min: i64) -> i64 {
    Date::new(y, m, d).days() * 86_400 + h * 3600 + min * 60
}

fn weekly(name: &str, days: &[i64], start: &str, stop: &str) -> Value {
    json!({"id": name, "name": name, "enabled": true, "plan_times": false, "plan_before": 30, "plan_after": 120,
           "windows": [{"repeat": "weekly", "days": days, "start_date": null, "end_date": null, "start_time": start, "stop_time": stop}]})
}

#[test]
fn it_counts_to_the_next_start_even_when_that_window_touches_the_one_open_now() {
    // 2026-11-22 is a Sunday; 10:00 EST is 15:00 UTC.
    let both = [weekly("Second", &[0], "10:00", "11:30"), weekly("First", &[0], "09:00", "10:00")];
    let at = utc(2026, 11, 22, 14, 30);
    assert_eq!(next_start(&both, at, NY, None), Some(("Second".to_owned(), utc(2026, 11, 22, 15, 0))));
    assert_eq!(next_start(&both, utc(2026, 11, 22, 15, 0), NY, None), Some(("First".to_owned(), utc(2026, 11, 29, 14, 0))), "one starting this instant is not still to come");
    let mut off = both;
    off[0]["enabled"] = json!(false);
    off[1]["enabled"] = json!(false);
    assert_eq!(next_start(&off, at, NY, None), None);
}

#[test]
fn a_planning_center_schedule_counts_to_the_service_not_to_its_early_start() {
    let mut s = weekly("Services", &[], "10:00", "11:00");
    s["windows"] = json!([]);
    s["plan_times"] = json!(true);
    let service = utc(2026, 11, 22, 15, 0);
    let plan = move |from: i64, to: i64| if (from..to).contains(&service) { vec![service] } else { vec![] };
    let found = next_start(&[s], service - 600, NY, Some(&plan));
    assert_eq!(found, Some(("Services".to_owned(), service)), "ten minutes before, inside the 30 minute lead");
}

#[test]
fn the_offset_follows_daylight_saving() {
    assert_eq!(utc_offset_s(utc(2026, 7, 1, 12, 0) + 59, NY), -4 * 3600);
    assert_eq!(utc_offset_s(utc(2026, 12, 1, 12, 0), NY), -5 * 3600);
    assert_eq!(utc_offset_s(utc(2026, 12, 1, 23, 59), "America/Phoenix"), -7 * 3600);
}

#[test]
fn a_panels_thresholds_go_as_whole_numbers_and_red_never_passes_amber() {
    #[allow(clippy::cast_precision_loss, reason = "epoch seconds")]
    let now = utc(2026, 11, 22, 14, 0) as f64 + 0.5;
    let sent = |t: Option<Value>| {
        let m = payload(now, &[], NY, None, t.as_ref(), None);
        (m["amber_s"].to_string(), m["red_s"].to_string())
    };
    assert_eq!(sent(None), ("120".into(), "30".into()));
    assert_eq!(sent(Some(json!({"amber_s": 300.0, "red_s": 60}))), ("300".into(), "60".into()));
    assert_eq!(sent(Some(json!({"amber_s": 10}))), ("10".into(), "10".into()));
    assert_eq!(sent(Some(json!({"red_s": -5}))), ("120".into(), "0".into()));
    let idle = payload(now, &[], NY, None, None, None);
    assert_eq!((&idle["next"], &idle["speaker"], &idle["server_time"]), (&Value::Null, &Value::Null, &json!(now)));
}

#[test]
fn time_passing_is_not_a_change_but_a_new_item_or_threshold_is() {
    let item = |id: &str, left_s: f64| ItemLeft { id: id.into(), title: "Message".into(), left_s };
    let msg = |now: f64, t: Option<&Value>, s: &ItemLeft| signature(&payload(now, &[], NY, None, t, Some(s)));
    let first = msg(1_795_000_000.0, None, &item("1", 90.0));
    assert_eq!(first, msg(1_795_000_005.0, None, &item("1", 85.0)));
    assert_ne!(first, msg(1_795_000_005.0, None, &item("2", 85.0)));
    assert_ne!(first, msg(1_795_000_005.0, Some(&json!({"amber_s": 60})), &item("1", 85.0)));
}

/// The next `data:` frame of an open stream, whatever chunks it arrives in.
async fn next_frame(stream: &mut TcpStream, seen: &mut String) -> Value {
    loop {
        if let Some(start) = seen.find("data: ") {
            if let Some(end) = seen[start..].find("\n\n") {
                let frame = serde_json::from_str(&seen[start + 6..start + end]).expect("a frame is JSON");
                seen.drain(..start + end + 2);
                return frame;
            }
        }
        let mut chunk = [0u8; 1024];
        // Longer than the feed's five second repeat.
        let read = tokio::time::timeout(Duration::from_secs(10), stream.read(&mut chunk)).await;
        let n = read.unwrap_or_else(|_| panic!("no frame arrived: {seen}")).unwrap();
        assert!(n > 0, "the stream stayed open: {seen}");
        seen.push_str(std::str::from_utf8(&chunk[..n]).unwrap());
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_server_answers_the_clock_feed_with_the_speaker_a_module_offers() {
    let dir = std::env::temp_dir().join(format!("relay-clockfeed-{}-{:x}", std::process::id(), rand::random::<u32>()));
    std::fs::create_dir_all(&dir).unwrap();
    let config = dir.join("config.json");
    std::fs::write(
        &config,
        json!({"port": 0, "admin_port": 0, "host": "127.0.0.1", "admin_host": "127.0.0.1", "timezone": NY,
               "schedules": [weekly("daily", &[0, 1, 2, 3, 4, 5, 6], "10:00", "11:00")], "engine_schedules": ["schedule:relay:daily"]})
        .to_string(),
    )
    .unwrap();
    // The only test in this file that reads the environment.
    std::env::set_var("RELAY_HOME", &dir);
    std::env::set_var("RELAY_DATABASE", dir.join("relay.db"));
    std::env::set_var("RELAY_CERT_DIR", dir.join("certs"));
    let auth = Auth::open(&dir.join("relay.db"), Cost::fast()).await.unwrap();
    let password = format!("{:016x}{:016x}", rand::random::<u64>(), rand::random::<u64>());
    auth.create_user(NewUser { username: "admin", name: "admin", role: "admin", password: &password, temporary: false }, None).await.unwrap();

    let shutdown = Shutdown::new();
    let host = Host::new(shutdown.clone());
    let registry = Registry::new(Arc::new(Config::load(&config).unwrap()), host.clone());
    let options = Options {
        config_path: config.clone(),
        settings: Arc::new(relay_config::Settings::new(&config)),
        app_dir: PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../app"),
        version: "9.9.9".into(),
        install_name: "Test".into(),
        announce: false,
        tick: Duration::from_secs(3600),
        // The clock reads the scheduler, which starts with the audio bus and the caption engine.
        audio: true,
    };
    let app = App::start(options, Arc::new(registry), host.clone(), shutdown.clone()).await.unwrap();
    let run = tokio::spawn(Arc::clone(&app).run());

    let mut stream = TcpStream::connect(("127.0.0.1", app.viewer_port())).await.unwrap();
    let request = format!("GET /stream?stream=clock&panel=0123456789abcdef0123456789abcdef HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n\r\n", app.viewer_port());
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut seen = String::new();
    let first = next_frame(&mut stream, &mut seen).await;
    assert_eq!((&first["type"], &first["next"]["name"], &first["speaker"], &first["amber_s"]), (&json!("clock"), &json!("daily"), &Value::Null, &json!(120)), "{first}");

    // A module that times the speaker comes on: the change is sent without waiting for the next tick.
    let cap = PlanItemLeftCap(Box::new(|_: &str| Some(ItemLeft { id: "7".into(), title: "Message".into(), left_s: 312.5 })));
    host.provide("test", PLAN_ITEM_LEFT, Arc::new(cap));
    let timed = next_frame(&mut stream, &mut seen).await;
    assert_eq!(timed["speaker"], json!({"id": "7", "title": "Message", "left_s": 312.5}));

    // With nothing new, the same state comes again after the tick and not before it.
    let sent = std::time::Instant::now();
    let again = next_frame(&mut stream, &mut seen).await;
    assert_eq!(again["speaker"], timed["speaker"]);
    assert!(sent.elapsed() >= Duration::from_secs(4), "repeated after {:?}", sent.elapsed());

    drop(stream);
    shutdown.trigger();
    let _ = tokio::time::timeout(Duration::from_secs(5), run).await;
    let _ = std::fs::remove_dir_all(&dir);
}
