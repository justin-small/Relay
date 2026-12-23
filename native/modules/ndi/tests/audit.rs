#![allow(clippy::unwrap_used, reason = "a test panics to fail")]
//! Regressions from the December 2026 audit of the module (issue 1058).
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use relay_core::caps::PictureTap;
use relay_core::{Host, Shutdown};
use relay_module_ndi::analysis::{self, Analyzer};
use relay_module_ndi::discovery::Found;
use relay_module_ndi::multiview::{Clock, Env, Multiviews};
use relay_module_ndi::pool::Pool;
use relay_module_ndi::service::Service;
use relay_module_ndi::settings::clean_settings;
use relay_module_ndi::viewer::{Frames, Limits};
use relay_module_ndi::watch::Ctx;
use relay_ndi::recv::{Audio, Video};
use serde_json::{json, Value};

fn wait_for(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(5);
    while !f() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(10)); // allow-sleep: polls what another thread changes
    }
}

fn dead_pool() -> Arc<Pool> {
    Pool::with_opener(Arc::default(), None, Arc::new(|_, _| Err("no such source".to_owned())))
}

fn sound() -> Audio {
    Audio { rate: 48000, channels: 1, samples: 4, data: vec![0.5; 4].into(), peak_db: -6.0, levels: vec![(-6.0, -9.0)].into(), timecode: i64::MAX, timestamp: 0 }
}

#[test]
fn drops_that_stopped_no_longer_count_against_a_source() {
    let a = Analyzer::new(std::env::temp_dir().join("relay-ndi-audit-drops"));
    let v = Video { width: 4, height: 2, fps: 30.0, fourcc: "BGRA", data: vec![0; 32].into(), timecode: i64::MAX, timestamp: 0, metadata: String::new() };
    let start = Instant::now().checked_sub(Duration::from_secs(4)).unwrap();
    for i in 0..120 {
        a.on_video("CAM", "CAM", false, &v, start + Duration::from_secs_f64(f64::from(i) / 30.0));
    }
    a.on_perf_at("CAM", 5, analysis::now() - 30.0);
    a.on_perf("CAM", 5);
    assert_eq!(a.health("CAM").0, "ok", "the drop was long ago");
    a.on_perf("CAM", 6);
    assert_eq!(a.health("CAM").1, "Dropping frames");
}

#[test]
fn a_low_receivers_sound_feeds_the_meters_only_when_there_is_no_full_one() {
    let a = Analyzer::new(std::env::temp_dir().join("relay-ndi-audit-levels"));
    a.on_audio("CAM\u{0}low", "CAM", true, &sound());
    assert_eq!(a.audio_levels("CAM"), Some(vec![-6.0]));
    let mut full = sound();
    full.levels = vec![(-3.0, -9.0)].into();
    a.on_audio("CAM", "CAM", false, &full);
    a.on_audio("CAM\u{0}low", "CAM", true, &sound());
    assert_eq!(a.audio_levels("CAM"), Some(vec![-3.0]), "the full receiver's sound wins");
}

#[test]
fn a_new_recording_deletes_the_one_before() {
    let dir = std::env::temp_dir().join(format!("relay-ndi-audit-rec-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let a = Analyzer::new(dir.clone());
    a.watch("CAM", true);
    a.record("CAM", 5).unwrap();
    std::thread::sleep(Duration::from_millis(1100)); // allow-sleep: the file is named to the second
    a.record("CAM", 5).unwrap();
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
}

#[test]
fn a_lent_picture_is_not_a_source_the_watch_can_lose() {
    let settings = json!({"multiviews": [{"id": "m", "name": "M", "layout": "2x2", "boxes": [{"kind": "source", "source": "cameras:front"}, {"kind": "source", "source": "PC (Cam: 1)"}]}]});
    let s = Service::with_pool(Host::new(Shutdown::new()), settings, Some(dead_pool()));
    assert_eq!(Ctx::auto(&s), ["PC (Cam: 1)".to_owned()]);
}

#[test]
fn a_source_whose_pictures_arrive_stays_online_when_discovery_loses_it() {
    let s = Service::with_pool(Host::new(Shutdown::new()), json!({}), Some(dead_pool()));
    let found = |name: &str| Found { name: name.to_owned(), machine: "PC".into(), source: name.to_owned(), host: String::new(), address: String::new(), port: 0, groups: vec![], converter: None };
    let long_ago = analysis::now() - 300.0;
    s.merge_at(vec![found("Quiet"), found("Live")], long_ago);
    s.merge_at(vec![], long_ago + 15.0);
    s.merge_at(vec![], long_ago + 30.0);
    assert!(!s.known("Quiet") && !s.known("Live"));
    s.analyzer().on_audio("Live", "Live", false, &sound());
    assert!(s.known("Live") && !s.known("Quiet"));
}

#[test]
fn eight_panel_feeds_play_at_once() {
    let s = Service::with_pool(Host::new(Shutdown::new()), json!({}), Some(dead_pool()));
    let feeds: Vec<_> = (0..8).filter_map(|i| s.open_panel(&format!("Source {i}"), 0)).collect();
    assert_eq!(feeds.len(), 8);
}

struct Still;

impl PictureTap for Still {
    fn latest(&self) -> Option<(Arc<[u8]>, Instant)> {
        None
    }
    fn note(&self) -> Option<&'static str> {
        Some("Only 8 cameras can be live")
    }
}

fn env(saved: &Arc<Mutex<Value>>, lending: &Arc<AtomicBool>) -> Env {
    let limits = Limits::from_settings(&clean_settings(&json!({"view_fps": 30, "view_width": 640})));
    let (saved, lending) = (Arc::clone(saved), Arc::clone(lending));
    Env {
        pool: dead_pool(),
        analysis: Arc::new(Analyzer::new(std::env::temp_dir().join("relay-ndi-audit-mv"))),
        limits: Arc::new(move || limits),
        settings: Arc::new(move || saved.lock().unwrap().clone()),
        clock: Arc::new(|| Clock { secs_of_day: 0 }),
        cameras: Arc::new(Vec::new),
        service_start: Arc::new(|| None),
        now: Arc::new(|| 0.0),
        lent: Arc::new(move |_, _, _| lending.load(Ordering::SeqCst).then(|| (Box::new(Still) as Box<dyn PictureTap>, 0))),
    }
}

fn wall(box_: &Value) -> Value {
    json!({"multiviews": [{"id": "m", "name": "M", "layout": "2x2", "boxes": [box_]}]})
}

#[tokio::test(flavor = "multi_thread")]
async fn a_saved_change_reaches_browsers_already_watching() {
    let saved = Arc::new(Mutex::new(wall(&json!({"kind": "clock"}))));
    let mvs = Multiviews::new(env(&saved, &Arc::default()));
    let viewer = mvs.open("m").unwrap();
    let (seq, before) = viewer.next(0, Duration::from_secs(5)).await.expect("a picture");
    *saved.lock().unwrap() = wall(&json!({"kind": "empty"}));
    mvs.sync();
    let mut at = seq;
    let after = loop {
        let (n, part) = viewer.next(at, Duration::from_secs(5)).await.expect("the same stream goes on");
        at = n;
        if part != before {
            break part;
        }
    };
    assert_ne!(after, before);
    *saved.lock().unwrap() = json!({"multiviews": []});
    mvs.sync();
    assert!(viewer.next(at, Duration::from_secs(5)).await.is_none(), "a deleted multiview's stream ends");
    mvs.close(&viewer);
    assert!(mvs.count().is_empty());
}

#[test]
fn a_lent_box_asks_again_once_its_lender_is_on_and_says_why_it_is_empty() {
    let saved = Arc::new(Mutex::new(wall(&json!({"kind": "source", "source": "cameras:front"}))));
    let lending = Arc::new(AtomicBool::new(false));
    let e = env(&saved, &lending);
    let pool = Arc::clone(&e.pool);
    let mvs = Multiviews::new(e);
    let c = mvs.open("m").unwrap();
    assert!(pool.receivers("cameras:front").is_empty(), "never looked for on NDI");
    let other = env(&saved, &lending);
    let without = c.compose(&other).rgb;
    lending.store(true, Ordering::SeqCst);
    wait_for("the box to ask again", || c.compose(&other).rgb != without);
    mvs.close_all();
}

#[test]
fn letting_go_of_a_receiver_waiting_to_try_again_is_immediate() {
    let pool = dead_pool();
    let lease = pool.acquire("S", false, None, None).unwrap();
    wait_for("the refusal", || !pool.error("S").is_empty());
    let at = Instant::now();
    drop(lease);
    assert!(at.elapsed() < Duration::from_secs(1), "did not wait for the next try");
    assert!(pool.receivers("S").is_empty());
}

#[test]
fn saves_made_at_the_same_time_all_survive() {
    let host = Host::new(Shutdown::new()).with_store(Arc::new(relay_core::testkit::Store::default()));
    let s = Arc::new(Service::with_pool(host, json!({"watch": {"on": false, "sound": false}}), Some(dead_pool())));
    let changes = [json!({"watch": {"on": true}}), json!({"watch": {"sound": true}}), json!({"mdns": false}), json!({"interval": 30})];
    let start = Arc::new(std::sync::Barrier::new(changes.len()));
    let saves: Vec<_> = changes
        .into_iter()
        .map(|change| {
            let (s, start) = (Arc::clone(&s), Arc::clone(&start));
            std::thread::spawn(move || {
                start.wait();
                s.save_settings(&change)
            })
        })
        .collect();
    for save in saves {
        let _ = save.join();
    }
    let kept = s.settings();
    assert_eq!((&kept["watch"]["on"], &kept["watch"]["sound"], &kept["mdns"], &kept["interval"]), (&json!(true), &json!(true), &json!(false), &json!(30)));
}
