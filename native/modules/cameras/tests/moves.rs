//! Presets, moves and the tally interlock through a real host and settings file, with fake cameras and a fake tally board and NDI
//! module (#956).

#[allow(dead_code, reason = "shared with camera.rs, which uses the video side")]
mod fake;

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use relay_core::caps::{BoardPress, Pressing, PtzCameras, PtzMove, TallyBoard, TallyCap, BOARD_PRESS, PTZ_NDI, TALLY};
use relay_core::config::Config;
use relay_core::{Host, Module, Registry, Shutdown};
use relay_module_cameras::service::Service;
use relay_module_cameras::{ptz, Cameras};
use serde_json::{json, Value};

/// A test that needs `tool` and cannot have it: a skip, or a failure where `RELAY_REQUIRE_TOOLS` names the tool.
fn without(tool: &str) {
    assert!(!std::env::var("RELAY_REQUIRE_TOOLS").is_ok_and(|r| r.split(',').any(|n| n == tool)), "{tool} is required here");
    eprintln!("skipped: {tool} is not installed"); // allow-skip: fails when RELAY_REQUIRE_TOOLS names the tool
}

/// Says camera 3 is on Program while `0` is set.
#[derive(Default)]
struct Tally(AtomicBool);

impl TallyBoard for Tally {
    fn publish(&self, _: &str, _: Vec<Value>) {}
    fn clear(&self, _: &str) {}
    fn cameras(&self) -> Vec<Value> {
        vec![json!({"n": 3, "program": self.0.load(Ordering::SeqCst), "preview": false})]
    }
}

struct Rig {
    service: Arc<Service>,
    tally: Arc<Tally>,
    _registry: Registry,
}

/// A host with these cameras saved.
fn rig(cameras: Value) -> Rig {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!("relay-cameras-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::SeqCst)));
    std::fs::create_dir_all(&dir).expect("dir");
    let path = dir.join("config.json");
    std::fs::write(&path, json!({"cameras": {"cameras": cameras}}).to_string()).expect("config");
    let host = Host::new(Shutdown::new());
    let registry = Registry::new(Arc::new(Config::load(&path).expect("load")), host.clone());
    let tally = Arc::new(Tally::default());
    host.provide("core", TALLY, Arc::new(TallyCap(Arc::clone(&tally) as _)));
    Rig { service: Arc::new(Service::new(host)), tally, _registry: registry }
}

fn visca_camera(port: u16, interlock: &str) -> Value {
    json!({"id": "v1", "name": "Stage Left", "url": "rtsp://127.0.0.1/s", "tally": 3, "ptz": "visca", "ptz_address": format!("127.0.0.1:{port}"),
        "interlock": interlock, "presets": [{"number": 5, "name": "Wide"}]})
}

#[tokio::test]
async fn a_camera_on_program_is_held_until_overridden_and_no_trigger_can() {
    let (port, told) = fake::visca_camera(0).await.expect("fake");
    let rig = rig(json!([visca_camera(port, "block")]));
    rig.tally.0.store(true, Ordering::SeqCst);

    let held = ptz::recall(&rig.service, "v1", "Wide", false).await.expect_err("held");
    assert!(held.program);
    assert!(ptz::drive(&rig.service, "v1", 1.0, 0.0, 0.0, false).await.is_err());
    assert_eq!(ptz::by_name(&rig.service, "stage left / wide").await, Err(ptz::ON_PROGRAM));
    assert!(fake::heard(&told).is_empty(), "nothing was sent");

    // Stopping is never held back.
    ptz::drive(&rig.service, "v1", 0.0, 0.0, 0.0, false).await.expect("stop");
    assert_eq!(ptz::recall(&rig.service, "v1", "Wide", true).await.expect("overridden"), Some(ptz::MOVED_ON_PROGRAM));
    assert_eq!(fake::heard(&told).last().map(String::as_str), Some("81 01 04 3f 02 05 ff"));

    rig.tally.0.store(false, Ordering::SeqCst);
    assert_eq!(ptz::by_name(&rig.service, "Stage Left / Wide").await.expect("moved"), "Moved Stage Left to Wide.");
}

#[tokio::test]
async fn a_warning_lets_the_move_through() {
    let (port, _) = fake::visca_camera(0).await.expect("fake");
    let rig = rig(json!([visca_camera(port, "warn")]));
    rig.tally.0.store(true, Ordering::SeqCst);
    assert_eq!(ptz::recall(&rig.service, "v1", "Wide", false).await.expect("moved"), Some(ptz::MOVED_ON_PROGRAM));
}

#[tokio::test]
async fn a_move_nobody_stops_ends_by_itself() {
    let (port, told) = fake::visca_camera(0).await.expect("fake");
    let rig = rig(json!([visca_camera(port, "block")]));
    ptz::drive(&rig.service, "v1", 1.0, 0.0, 0.0, false).await.expect("driven");
    let stopped = async {
        while !fake::heard(&told).iter().any(|line| line.ends_with("03 03 ff")) {
            tokio::time::sleep(Duration::from_millis(100)).await; // allow-sleep: between looks at what the fake heard
        }
    };
    tokio::time::timeout(Duration::from_secs(8), stopped).await.expect("stopped");
}

#[tokio::test]
async fn presets_are_stored_imported_and_forgotten() {
    let (device, told) = fake::onvif_camera(0, String::new(), None).await.expect("fake");
    let rig = rig(json!([{"id": "o1", "name": "Balcony", "url": "rtsp://127.0.0.1/s", "ptz": "onvif", "ptz_address": device}]));
    let names = |rig: &Rig| rig.service.cameras()[0].ptz.presets.iter().map(|p| (p.number, p.name.clone(), p.token.clone())).collect::<Vec<_>>();

    ptz::store(&rig.service, "o1", 2, "Altar").await.expect("stored");
    assert_eq!(names(&rig), [(2, "Altar".to_owned(), "p9".to_owned())]);

    ptz::import(&rig.service, "o1").await.expect("imported");
    assert_eq!(names(&rig).iter().map(|p| (p.0, p.2.as_str())).collect::<Vec<_>>(), [(1, "p1"), (2, "p9"), (3, "p2")]);
    assert_eq!(ptz::choices(&rig.service.cameras()), ["Balcony / Wide", "Balcony / Altar", "Balcony / Pulpit & choir"]);

    ptz::forget(&rig.service, "o1", 2).expect("forgotten");
    ptz::recall(&rig.service, "o1", "pulpit & choir", false).await.expect("recalled");
    // The camera knows the preset by Relay's own name; the operator's is Relay's to keep.
    assert_eq!(fake::heard(&told), ["set Relay 2", "goto p2"]);
}

#[tokio::test]
async fn ndi_cameras_are_moved_by_the_ndi_module() {
    let rig = rig(json!([{"id": "n1", "name": "NDI", "url": "", "ptz": "ndi", "ptz_address": "PTZ (Cam 1)", "presets": [{"number": 4, "name": "Band"}]}]));
    assert_eq!(ptz::by_name(&rig.service, "NDI / Band").await, Err("Switch the NDI module on to move NDI cameras."));

    let sent: Arc<Mutex<Vec<(String, PtzMove)>>> = Arc::default();
    let keep = Arc::clone(&sent);
    let ndi = PtzCameras {
        send: Box::new(move |source, command| {
            keep.lock().unwrap_or_else(PoisonError::into_inner).push((source, command));
            Box::pin(async { true })
        }),
    };
    rig.service.host.provide("core", PTZ_NDI, Arc::new(ndi));
    ptz::by_name(&rig.service, "NDI / Band").await.expect("moved");
    assert_eq!(*sent.lock().unwrap_or_else(PoisonError::into_inner), [("PTZ (Cam 1)".to_owned(), PtzMove::Recall(4))]);
}

#[tokio::test]
async fn a_multiview_box_gets_decoded_pictures() {
    if relay_module_cameras::decode::ffmpeg().is_none() {
        without("ffmpeg");
        return;
    }
    let port = fake::rtsp_camera(0).await.expect("fake");
    let rig = rig(json!([{"id": "c1", "name": "Door", "url": format!("rtsp://127.0.0.1:{port}/s")}]));
    let tap = relay_module_cameras::decode::open(&rig.service, &tokio::runtime::Handle::current(), "c1", 64, 48).expect("tap");
    let picture = async {
        loop {
            if let Some((rgb, _)) = tap.latest() {
                return rgb;
            }
            tokio::time::sleep(Duration::from_millis(50)).await; // allow-sleep: between looks for a decoded picture
        }
    };
    let rgb = tokio::time::timeout(Duration::from_secs(8), picture).await.expect("decoded");
    assert_eq!(rgb.len(), 64 * 48 * 3);
    // testsrc is colour bars: not a blank box.
    assert!(rgb.iter().any(|&b| b > 100) && rgb.iter().any(|&b| b < 50));
}

#[tokio::test]
async fn a_board_button_recalls_a_preset() {
    let (port, told) = fake::visca_camera(0).await.expect("fake");
    let rig = rig(json!([visca_camera(port, "block")]));
    let module = Cameras::new();
    module.attach(&rig.service.host);
    module.start(rig.service.host.clone(), json!({})).await.expect("started");
    let button = rig.service.host.using::<BoardPress>(&format!("{BOARD_PRESS}cameras")).expect("offered");
    let press = |shot: &str| {
        let parts = axum::http::Request::new(()).into_parts().0;
        (button.0)(Pressing { item: json!({"props": {"shot": shot}}), body: Value::Null, parts })
    };

    assert_eq!(press("v1:5").await, json!({"ok": true}));
    assert_eq!(fake::heard(&told), ["81 01 04 3f 02 05 ff"]);
    assert_eq!(press("").await, json!({"ok": false, "error": "Choose a camera preset for this button."}));
    // A button can no more override the interlock than a slide tag can.
    rig.tally.0.store(true, Ordering::SeqCst);
    assert_eq!(press("v1:5").await, json!({"ok": false, "error": ptz::ON_PROGRAM}));
    assert_eq!(fake::heard(&told).len(), 1);
}

#[test]
fn saving_presets_does_not_undo_a_change_made_meanwhile() {
    const ROUNDS: u32 = 300;
    let mut cameras = vec![
        json!({"id": "o1", "name": "Balcony", "url": "rtsp://127.0.0.1/s", "ptz": "onvif"}),
        json!({"id": "c2", "name": "0", "url": "rtsp://127.0.0.1/s"}),
    ];
    // A full list takes long enough to copy and clean that the two writers overlap.
    let presets: Vec<Value> = (1..=50).map(|n| json!({"number": n, "name": format!("Preset {n}")})).collect();
    cameras.extend((0..12).map(|i| json!({"id": format!("f{i}"), "name": "Filler", "url": "rtsp://127.0.0.1/s", "ptz": "onvif", "presets": presets})));
    let rig = rig(Value::Array(cameras));
    // Forgetting goes on as long as the counting does.
    let done = AtomicBool::new(false);
    std::thread::scope(|threads| {
        threads.spawn(|| {
            while !done.load(Ordering::SeqCst) {
                ptz::forget(&rig.service, "o1", 1).expect("saved");
            }
        });
        // Count in the other camera's name: a write lost to a stale copy leaves the count short.
        for round in 0..ROUNDS {
            // Back-to-back writes would keep the lock from the other thread; the uneven gap lands them all over its work.
            std::thread::sleep(Duration::from_micros(u64::from(round % 7) * 40)); // allow-sleep: lets the other writer in
            let count = |saved: &mut Value| {
                let n: u32 = saved["cameras"][1]["name"].as_str().and_then(|n| n.parse().ok()).ok_or(())?;
                saved["cameras"][1]["name"] = json!((n + 1).to_string());
                Ok::<_, ()>(())
            };
            rig.service.host.update_settings("cameras", count).expect("saved").expect("counted");
        }
        done.store(true, Ordering::SeqCst);
    });
    assert_eq!(rig.service.cameras()[1].name, ROUNDS.to_string());
}

#[tokio::test]
async fn discovery_collects_the_addresses_that_answer() {
    let camera = tokio::net::UdpSocket::bind(("127.0.0.1", 0)).await.expect("bind");
    let target = camera.local_addr().expect("addr");
    tokio::spawn(async move {
        let mut buffer = vec![0; 4096];
        let (n, from) = camera.recv_from(&mut buffer).await.expect("asked");
        assert!(String::from_utf8_lossy(&buffer[..n]).contains("NetworkVideoTransmitter"));
        // One camera answering twice, another with two addresses, and replies that are no use.
        for addresses in ["http://10.0.0.2/onvif", "http://10.0.0.2/onvif", "http://10.0.0.3/a https://10.0.0.3/b", "ftp://x"] {
            let reply = format!("<d:ProbeMatches><d:XAddrs>{addresses}</d:XAddrs></d:ProbeMatches>");
            camera.send_to(reply.as_bytes(), from).await.expect("sent");
        }
        camera.send_to(b"not xml", from).await.expect("sent");
    });
    let found = relay_module_cameras::onvif::discover_at(&relay_core::net::Net::unrouted(), target).await;
    assert_eq!(found, Ok(vec!["http://10.0.0.2/onvif".to_owned(), "http://10.0.0.3/a".to_owned()]));
}
