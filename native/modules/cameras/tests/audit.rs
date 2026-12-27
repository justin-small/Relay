//! Regressions from the video audit (VID-23 to VID-32): stops that get lost, streams and settings, and what a camera is asked.

#[allow(dead_code, reason = "shared with camera.rs and moves.rs")]
mod fake;

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use relay_core::caps::{Pictures, TallyBoard, TallyCap, PICTURES, TALLY};
use relay_core::config::Config;
use relay_core::net::Net;
use relay_core::{Host, Module, Registry, Shutdown};
use relay_module_cameras::demux::Ts;
use relay_module_cameras::feed::{Feed, Init, Sink, State};
use relay_module_cameras::service::Service;
use relay_module_cameras::settings::{Camera, Ptz};
use relay_module_cameras::{decode, onvif, ptz, routes, Cameras};
use serde_json::{json, Value};
use tokio::io::AsyncWriteExt;
use tokio::net::{TcpListener, UdpSocket};

/// A switcher that reports no camera at all.
struct NoTally;

impl TallyBoard for NoTally {
    fn publish(&self, _: &str, _: Vec<Value>) {}
    fn clear(&self, _: &str) {}
    fn cameras(&self) -> Vec<Value> {
        Vec::new()
    }
}

struct Rig {
    service: Arc<Service>,
    _registry: Registry,
}

fn rig(cameras: Value) -> Rig {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!("relay-cameras-audit-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::SeqCst)));
    std::fs::create_dir_all(&dir).expect("dir");
    let path = dir.join("config.json");
    std::fs::write(&path, json!({"cameras": {"cameras": cameras}}).to_string()).expect("config");
    let host = Host::new(Shutdown::new());
    let registry = Registry::new(Arc::new(Config::load(&path).expect("load")), host.clone());
    host.provide("core", TALLY, Arc::new(TallyCap(Arc::new(NoTally))));
    Rig { service: Arc::new(Service::new(host)), _registry: registry }
}

fn visca_camera(port: u16) -> Value {
    json!({"id": "v1", "name": "Stage Left", "url": "rtsp://127.0.0.1/s", "ptz": "visca", "ptz_address": format!("127.0.0.1:{port}"),
        "presets": [{"number": 5, "name": "Wide"}]})
}

/// A VISCA camera that ignores the first `deaf` stops and answers each other command after `slow`.
async fn deaf_camera(deaf: usize, slow: Duration) -> (u16, fake::Heard) {
    let socket = Arc::new(UdpSocket::bind(("127.0.0.1", 0)).await.expect("bind"));
    let port = socket.local_addr().expect("addr").port();
    let told = fake::Heard::default();
    let keep = Arc::clone(&told);
    tokio::spawn(async move {
        let mut buffer = [0; 64];
        let mut left = deaf;
        while let Ok((n, from)) = socket.recv_from(&mut buffer).await {
            let packet = buffer.get(..n).unwrap_or_default();
            let (Some(kind), Some(sequence), Some(payload)) = (packet.get(..2), packet.get(4..8), packet.get(8..)) else { continue };
            if kind == [2, 0] {
                continue;
            }
            keep.lock().unwrap_or_else(PoisonError::into_inner).push(payload.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" "));
            // Pan and tilt both at rest: a stop.
            if payload.get(6..8) == Some(&[3, 3]) && left > 0 {
                left -= 1;
                continue;
            }
            let reply = [&[1, 0x11, 0, 3][..], sequence, &[0x90, 0x51, 0xFF]].concat();
            let socket = Arc::clone(&socket);
            tokio::spawn(async move {
                tokio::time::sleep(slow).await; // allow-sleep: the fake camera takes its time
                let _ = socket.send_to(&reply, from).await;
            });
        }
    });
    (port, told)
}

fn stops(told: &fake::Heard) -> usize {
    fake::heard(told).iter().filter(|line| line.ends_with("03 03 ff")).count()
}

async fn until(limit: Duration, mut done: impl FnMut() -> bool) {
    let waiting = async {
        while !done() {
            tokio::time::sleep(Duration::from_millis(50)).await; // allow-sleep: between looks
        }
    };
    tokio::time::timeout(limit, waiting).await.expect("in time");
}

#[tokio::test]
async fn a_stop_the_camera_missed_is_sent_again() {
    let (port, told) = deaf_camera(1, Duration::ZERO).await;
    let rig = rig(json!([visca_camera(port)]));
    ptz::drive(&rig.service, "v1", 1.0, 0.0, 0.0, false).await.expect("driven");
    ptz::drive(&rig.service, "v1", 0.0, 0.0, 0.0, false).await.expect("stopped");
    assert_eq!(stops(&told), 2);
}

#[tokio::test]
async fn a_stop_that_fails_leaves_the_automatic_one() {
    let (port, told) = deaf_camera(3, Duration::ZERO).await;
    let rig = rig(json!([visca_camera(port)]));
    ptz::drive(&rig.service, "v1", 1.0, 0.0, 0.0, false).await.expect("driven");
    assert!(ptz::drive(&rig.service, "v1", 0.0, 0.0, 0.0, false).await.is_err());
    assert_eq!(stops(&told), 3);
    until(Duration::from_secs(12), || stops(&told) == 4).await;
}

#[tokio::test]
async fn a_quick_tap_reaches_the_camera_as_move_then_stop() {
    let (port, told) = deaf_camera(0, Duration::from_millis(100)).await;
    let rig = rig(json!([visca_camera(port)]));
    let (moved, stopped) = tokio::join!(ptz::drive(&rig.service, "v1", 1.0, 0.0, 0.0, false), ptz::drive(&rig.service, "v1", 0.0, 0.0, 0.0, false));
    moved.expect("moved");
    stopped.expect("stopped");
    let kinds: Vec<bool> = fake::heard(&told).iter().filter(|l| l.starts_with("81 01 06 01")).map(|l| l.ends_with("03 03 ff")).collect();
    assert_eq!(kinds, [false, true]);
    // Each move is pan and tilt, then zoom: the two commands do not interleave.
    assert_eq!(fake::heard(&told).iter().map(|l| &l[..11]).collect::<Vec<_>>(), ["81 01 06 01", "81 01 04 07", "81 01 06 01", "81 01 04 07"]);
}

#[tokio::test]
async fn a_move_sent_again_keeps_going() {
    let (port, told) = deaf_camera(0, Duration::ZERO).await;
    let rig = rig(json!([visca_camera(port)]));
    ptz::drive(&rig.service, "v1", 1.0, 0.0, 0.0, false).await.expect("driven");
    tokio::time::sleep(Duration::from_secs(3)).await; // allow-sleep: the button is still held
    ptz::drive(&rig.service, "v1", 1.0, 0.0, 0.0, false).await.expect("driven again");
    tokio::time::sleep(Duration::from_secs(3)).await; // allow-sleep: shows the first move's stop does not come
    assert_eq!(stops(&told), 0);
    until(Duration::from_secs(5), || stops(&told) == 1).await;
}

#[tokio::test]
async fn switching_off_lets_no_feed_start() {
    let port = TcpListener::bind(("127.0.0.1", 0)).await.expect("bind").local_addr().expect("addr").port();
    let rig = rig(json!([{"id": "c1", "name": "Door", "url": format!("rtsp://127.0.0.1:{port}/s")}]));
    rig.service.set_running(false);
    assert!(rig.service.feed("c1").is_none());
    rig.service.set_running(true);
    assert!(rig.service.feed("c1").is_some());
}

/// A test that needs `tool` and cannot have it: a skip, or a failure where `RELAY_REQUIRE_TOOLS` names the tool.
fn without(tool: &str) {
    assert!(!std::env::var("RELAY_REQUIRE_TOOLS").is_ok_and(|r| r.split(',').any(|n| n == tool)), "{tool} is required here");
    eprintln!("skipped: {tool} is not installed"); // allow-skip: fails when RELAY_REQUIRE_TOOLS names the tool
}

#[tokio::test]
async fn a_multiview_left_open_stops_connecting_when_the_module_is_off() {
    if decode::ffmpeg().is_none() {
        without("ffmpeg");
        return;
    }
    let camera = TcpListener::bind(("127.0.0.1", 0)).await.expect("bind");
    let port = camera.local_addr().expect("addr").port();
    let called = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&called);
    tokio::spawn(async move {
        // Hangs up at once, so the box keeps trying.
        while camera.accept().await.is_ok() {
            count.fetch_add(1, Ordering::SeqCst);
        }
    });
    let rig = rig(json!([{"id": "c1", "name": "Door", "url": format!("rtsp://127.0.0.1:{port}/s")}]));
    let module = Cameras::new();
    module.attach(&rig.service.host);
    module.start(rig.service.host.clone(), json!({})).await.expect("started");
    let pictures = rig.service.host.using::<Pictures>(&format!("{PICTURES}cameras")).expect("offered");
    let tap = (pictures.open)("c1", 64, 48).expect("tap");
    until(Duration::from_secs(8), || called.load(Ordering::SeqCst) > 0).await;

    module.stop().await;
    tokio::time::sleep(Duration::from_millis(500)).await; // allow-sleep: a call already on its way lands
    let before = called.load(Ordering::SeqCst);
    tokio::time::sleep(Duration::from_secs(5)).await; // allow-sleep: shows the box, which tries every 3 s, calls no more
    assert_eq!(called.load(Ordering::SeqCst), before);
    assert_eq!(tap.note(), None, "off is not the camera limit");
}

fn camera(url: String) -> Camera {
    Camera { ptz: Ptz::default(), id: "c1".to_owned(), name: "Door".to_owned(), url, username: String::new(), tally: 0 }
}

async fn why_it_failed(feed: &Feed, limit: Duration) -> &'static str {
    let mut state = feed.state.subscribe();
    let settled = tokio::time::timeout(limit, state.wait_for(|s| !matches!(s, State::Connecting))).await.expect("answers in time").expect("feed alive").clone();
    match settled {
        State::Failed(why) => why,
        other => panic!("{other:?}"),
    }
}

/// Sends what `datagram` makes to a listening feed, and answers why the feed gave up.
async fn sent(scheme: &str, limit: Duration, mut datagram: impl FnMut(u16) -> Vec<u8> + Send + 'static) -> &'static str {
    let port = UdpSocket::bind(("127.0.0.1", 0)).await.expect("bind").local_addr().expect("addr").port();
    let feed = Feed::start(Net::unrouted(), camera(format!("{scheme}://127.0.0.1:{port}")), String::new());
    let _watching = feed.pictures.subscribe();
    let sender = tokio::spawn(async move {
        let socket = UdpSocket::bind(("127.0.0.1", 0)).await.expect("bind");
        for n in (0..=u16::MAX).cycle() {
            let _ = socket.send_to(&datagram(n), ("127.0.0.1", port)).await;
            tokio::time::sleep(Duration::from_millis(100)).await; // allow-sleep: the fake camera's frame rate
        }
    });
    let why = why_it_failed(&feed, limit).await;
    sender.abort();
    why
}

const H264_ONLY: &str = "This camera offers no H.264 video. Set its stream to H.264.";

#[tokio::test]
async fn h265_in_a_transport_stream_says_to_use_h264() {
    let mut muxer = fake::Muxer::default();
    let why = sent("udp", Duration::from_secs(5), move |_| {
        let mut ts = muxer.picture(&[&[0x26, 0x01, 0xaf]], 0);
        // The program map is the second packet; its video's stream type becomes H.265.
        let at = ts[188..376].iter().position(|&b| b == 0x1b).expect("stream type");
        ts[188 + at] = 0x24;
        ts
    })
    .await;
    assert_eq!(why, H264_ONLY);
}

#[tokio::test]
async fn h265_over_rtp_says_to_use_h264() {
    let why = sent("rtp", Duration::from_secs(15), |n| {
        let mut seq = n;
        // An H.265 key picture: a NAL type H.264 does not start a browser from.
        fake::packets(&[&[0x26, 0x01, 0xaf, 0x08]], &mut seq, u32::from(n) * 9000).remove(0)
    })
    .await;
    assert_eq!(why, H264_ONLY);
}

#[test]
fn a_program_map_with_h264_is_not_other_video() {
    let mut ts = Ts::default();
    ts.push(&fake::Muxer::default().picture(&[&[0x65, 1]], 0));
    assert!(!ts.other_video());
}

/// The decode time in a fragment's `tfdt` box.
fn decode_time(fragment: &[u8]) -> u64 {
    let at = fragment.windows(4).position(|w| w == b"tfdt").expect("tfdt") + 4;
    let version = fragment[at];
    let body = &fragment[at + 4..];
    if version == 1 {
        u64::from_be_bytes(body[..8].try_into().expect("eight"))
    } else {
        u64::from(u32::from_be_bytes(body[..4].try_into().expect("four")))
    }
}

#[test]
fn decode_times_never_go_back_when_the_camera_clock_wraps() {
    // The feed's task never runs on this runtime, which is never driven, so the state stays as the sink sets it.
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
    let _inside = runtime.enter();
    let top = 1i64 << 33;
    // A transport stream's 33-bit clock wrapping, and RTMP's milliseconds doing so.
    for wrap in [top, (1i64 << 32) * 90] {
        let feed = Feed::start(Net::unrouted(), camera("udp://127.0.0.1:1".to_owned()), String::new());
        let mut pictures = feed.pictures.subscribe();
        let mut sink = Sink::new(&feed);
        sink.init(Init { codec: String::new(), width: 2, height: 2, segment: Vec::new().into() });
        let mut times = Vec::new();
        for n in 0..10 {
            sink.picture((wrap - 5 * 3000 + n * 3000).rem_euclid(wrap), true, &[1]);
            times.push(decode_time(&pictures.try_recv().expect("sent").1));
        }
        assert_eq!(times, (0..10).map(|n| n * 3000).collect::<Vec<u64>>());
    }
}

#[test]
fn saving_a_camera_does_not_undo_a_change_made_meanwhile() {
    const ROUNDS: u32 = 100;
    let mut cameras = vec![
        json!({"id": "o1", "name": "Balcony", "url": "rtsp://127.0.0.1/s", "ptz": "onvif"}),
        json!({"id": "c2", "name": "0", "url": "rtsp://127.0.0.1/s"}),
    ];
    let presets: Vec<Value> = (1..=50).map(|n| json!({"number": n, "name": format!("Preset {n}")})).collect();
    cameras.extend((0..12).map(|i| json!({"id": format!("f{i}"), "name": "Filler", "url": "rtsp://127.0.0.1/s", "ptz": "onvif", "presets": presets})));
    let rig = rig(Value::Array(cameras));
    let done = AtomicBool::new(false);
    std::thread::scope(|threads| {
        threads.spawn(|| {
            let change = json!({"name": "Balcony", "url": "rtsp://127.0.0.1/s"});
            while !done.load(Ordering::SeqCst) {
                assert!(routes::set_share(&rig.service, "o1", true).is_ok());
                assert!(routes::upsert(&rig.service, Some("o1"), &change).is_ok());
                let added = routes::upsert(&rig.service, None, &change).expect("added");
                assert!(routes::delete_camera(&rig.service, &added).is_ok());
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
async fn an_unknown_tally_warns() {
    let (port, told) = fake::visca_camera(0).await.expect("fake");
    let mut saved = visca_camera(port);
    saved["tally"] = json!(3);
    saved["interlock"] = json!("block");
    let rig = rig(json!([saved]));
    assert_eq!(ptz::recall(&rig.service, "v1", "Wide", false).await.expect("moved"), Some(ptz::TALLY_UNKNOWN));
    assert_eq!(ptz::drive(&rig.service, "v1", 1.0, 0.0, 0.0, false).await.expect("moved"), Some(ptz::TALLY_UNKNOWN));
    assert!(!fake::heard(&told).is_empty());
}

#[tokio::test]
async fn a_whep_session_is_deleted_on_leaving() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.expect("bind");
    let url = format!("whep+http://{}/whep", listener.local_addr().expect("addr"));
    let asked: Arc<Mutex<Vec<String>>> = Arc::default();
    let keep = Arc::clone(&asked);
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let Some((head, _)) = fake::http_request(&mut socket).await else { continue };
            keep.lock().unwrap_or_else(PoisonError::into_inner).push(head);
            // An answer that cannot be used ends the feed at once.
            let _ = socket.write_all(b"HTTP/1.1 201 Created\r\nLocation: /whep/session/7\r\nContent-Length: 2\r\nConnection: close\r\n\r\nno").await;
        }
    });
    let token = format!("token-{}", std::process::id());
    let feed = Feed::start(Net::unrouted(), camera(url), token.clone());
    let _watching = feed.pictures.subscribe();
    why_it_failed(&feed, Duration::from_secs(8)).await;
    until(Duration::from_secs(5), || asked.lock().unwrap_or_else(PoisonError::into_inner).len() == 2).await;
    let delete = asked.lock().unwrap_or_else(PoisonError::into_inner)[1].to_ascii_lowercase();
    assert!(delete.starts_with("delete /whep/session/7 "), "{delete}");
    assert!(delete.contains(&format!("authorization: bearer {token}")));
}

#[tokio::test]
async fn a_watched_camera_that_fails_is_counted() {
    let port = TcpListener::bind(("127.0.0.1", 0)).await.expect("bind").local_addr().expect("addr").port();
    let rig = rig(json!([{"id": "c1", "name": "Door", "url": format!("rtsp://127.0.0.1:{port}/s")}]));
    assert_eq!(rig.service.failing(), 0);
    let feed = rig.service.feed("c1").expect("feed");
    why_it_failed(&feed, Duration::from_secs(8)).await;
    assert_eq!(rig.service.failing(), 1);
    // Trying again is still failing, not fine.
    let _again = rig.service.feed("c1").expect("feed");
    assert_eq!(rig.service.failing(), 1);
    // A feed Relay ended is no failure.
    rig.service.drop_feeds(None);
    assert_eq!(rig.service.failing(), 0);
}

#[tokio::test]
async fn onvif_signs_with_the_camera_clock() {
    const THEIRS: &str = "2001-02-03T04:05:";
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.expect("bind");
    let device = format!("http://{}/onvif/device_service", listener.local_addr().expect("addr"));
    let here = device.clone();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let Some((_, asked)) = fake::http_request(&mut socket).await else { continue };
            let body = if asked.contains("GetSystemDateAndTime") {
                "<tt:UTCDateTime><tt:Time><tt:Hour>4</tt:Hour><tt:Minute>5</tt:Minute><tt:Second>6</tt:Second></tt:Time>\
                 <tt:Date><tt:Year>2001</tt:Year><tt:Month>2</tt:Month><tt:Day>3</tt:Day></tt:Date></tt:UTCDateTime>"
                    .to_owned()
            } else if !onvif::elements(&asked, "Created").first().is_some_and(|c| c.starts_with(THEIRS)) {
                fake::http_reply(&mut socket, "401 Unauthorized", "text/plain", "").await;
                continue;
            } else {
                format!("<tt:Media><tt:XAddr>{here}</tt:XAddr></tt:Media><trt:Profiles token=\"m\"/><tt:Uri>rtsp://10.0.0.2/s</tt:Uri>")
            };
            fake::http_reply(&mut socket, "200 OK", "application/soap+xml", &body).await;
        }
    });
    let password = format!("pass-{}", std::process::id());
    assert_eq!(onvif::stream_uri(&Net::unrouted(), &device, "admin", &password).await.as_deref(), Ok("rtsp://10.0.0.2/s"));
}

#[tokio::test]
async fn a_preset_list_that_stops_early_is_read_as_far_as_it_goes() {
    // As a real PTZ camera sent it: 200 OK, then the connection closes before the end the length promised.
    const LIST: &str = "<s:Envelope><s:Body><p:Preset token=\"1\"><t:Name>Wide</t:Name></p:Preset><p:Preset token=\"2\"><t:Name>Pulpit</t:Name></p:Preset>";
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.expect("bind");
    let device = format!("http://{}/onvif/device_service", listener.local_addr().expect("addr"));
    let here = device.clone();
    let tail = Arc::new(Mutex::new(String::new()));
    let sends = Arc::clone(&tail);
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let Some((_, asked)) = fake::http_request(&mut socket).await else { continue };
            if asked.contains("GetPresets") || asked.contains("GetStreamUri") {
                let list = format!("{LIST}{}", sends.lock().unwrap_or_else(PoisonError::into_inner));
                let short = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{list}", list.len() + 83);
                let _ = socket.write_all(short.as_bytes()).await;
                continue;
            }
            let body = format!("<tt:Media><tt:XAddr>{here}</tt:XAddr></tt:Media><tt:PTZ><tt:XAddr>{here}</tt:XAddr></tt:PTZ><trt:Profiles token=\"m\"/>");
            fake::http_reply(&mut socket, "200 OK", "application/soap+xml", &body).await;
        }
    });
    let net = Net::unrouted();
    let both = vec![("1".to_owned(), "Wide".to_owned()), ("2".to_owned(), "Pulpit".to_owned())];
    assert_eq!(onvif::presets(&net, &device, "", "").await, Ok(both));
    // A name cut in half is left out, not kept as another name.
    "<p:Preset token=\"3\"><t:Name>Bapt".clone_into(&mut tail.lock().unwrap_or_else(PoisonError::into_inner));
    let presets = onvif::presets(&net, &device, "", "").await.expect("presets");
    assert_eq!(presets.get(2), Some(&("3".to_owned(), String::new())));
    // Any other reply that stops early is still refused.
    "<tt:Uri>rtsp://10.0.0.2/s</tt:Uri>".clone_into(&mut tail.lock().unwrap_or_else(PoisonError::into_inner));
    assert!(onvif::stream_uri(&net, &device, "", "").await.is_err());
}

#[test]
fn an_onvif_camera_on_https_is_found() {
    assert_eq!(onvif::xaddrs("<d:XAddrs>https://10.0.0.3/onvif ftp://x</d:XAddrs>"), ["https://10.0.0.3/onvif"]);
    assert_eq!(onvif::camera_time("<UTCDateTime/>"), None);
}
