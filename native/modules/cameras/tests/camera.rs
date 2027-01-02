//! Each way in and each way of moving a camera, against fakes on loopback (#956). Set `CAMERAS_DUMP=<file>` to keep the MP4 made
//! from RTSP and look at it with ffprobe or a player.

mod fake;
mod ingest;

use std::sync::LazyLock;
use std::time::Duration;

use relay_core::caps::PtzMove;
use relay_core::net::Net;
use relay_module_cameras::feed::{Feed, State};
use relay_module_cameras::settings::{Camera, Ptz};
use relay_module_cameras::{onvif, ptz};
use srt_tokio::options::CryptoMode;
use tokio::net::{TcpListener, UdpSocket};

// Made at run time, so no password is written in the source.
static PASSWORD: LazyLock<String> = LazyLock::new(|| format!("pass-{}", std::process::id()));
static PASSPHRASE: LazyLock<String> = LazyLock::new(|| format!("phrase-{:012}", std::process::id()));
static TOKEN: LazyLock<String> = LazyLock::new(|| format!("token-{}", std::process::id()));

fn camera(url: String) -> Camera {
    Camera { ptz: Ptz::default(), id: "c1".to_owned(), name: "Door".to_owned(), url, username: String::new(), tally: 0 }
}

async fn settled(feed: &Feed) -> State {
    let mut state = feed.state.subscribe();
    let settled = tokio::time::timeout(Duration::from_secs(8), state.wait_for(|s| !matches!(s, State::Connecting))).await.expect("answers in time").expect("feed alive").clone();
    settled
}

/// The camera plays: the size is read, and `count` fragments arrive from a keyframe on. The MP4.
async fn plays(url: String, password: &str, count: usize) -> Vec<u8> {
    let feed = Feed::start(Net::unrouted(), camera(url), password.to_owned());
    let mut pictures = feed.pictures.subscribe();
    let init = match settled(&feed).await {
        State::Playing(init) => init,
        other => panic!("not playing: {other:?}"),
    };
    assert_eq!((init.width, init.height), (320, 240));
    assert!(init.codec.starts_with("avc1."), "{}", init.codec);

    let mut mp4 = init.segment.to_vec();
    let mut got = 0;
    while got < count {
        let (keyframe, fragment) = tokio::time::timeout(Duration::from_secs(8), pictures.recv()).await.expect("a picture in time").expect("kept up");
        if got == 0 && !keyframe {
            continue;
        }
        got += 1;
        assert_eq!(fragment.get(4..8), Some(&b"moof"[..]));
        mp4.extend_from_slice(&fragment);
    }
    feed.stop();
    mp4
}

async fn fails(url: String, password: &str) -> &'static str {
    let feed = Feed::start(Net::unrouted(), camera(url), password.to_owned());
    match settled(&feed).await {
        State::Failed(why) => why,
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn rtsp_pictures_arrive_as_fragmented_mp4() {
    let port = fake::rtsp_camera(0).await.expect("fake");
    let mp4 = plays(format!("rtsp://127.0.0.1:{port}/stream"), <&str>::default(), 45).await;
    if let Ok(path) = std::env::var("CAMERAS_DUMP") {
        std::fs::write(path, &mp4).expect("write dump");
    }
}

#[tokio::test]
async fn rtmp_is_pulled() {
    plays(ingest::rtmp_camera().await.expect("fake"), <&str>::default(), 35).await;
}

#[tokio::test]
async fn srt_is_called() {
    plays(ingest::srt_camera(None, CryptoMode::Auto).await.expect("fake"), <&str>::default(), 35).await;
}

#[tokio::test]
async fn srt_with_a_passphrase_plays_whatever_key_length_the_camera_uses() {
    for key_length in [0, 16, 24, 32] {
        plays(ingest::srt_camera(Some((key_length, &PASSPHRASE)), CryptoMode::Auto).await.expect("fake"), &PASSPHRASE, 5).await;
    }
}

const REFUSED: &str = "The camera refused the connection. Check the address, user name and password.";

#[tokio::test]
async fn an_srt_camera_that_sends_in_the_clear_is_refused_when_there_is_a_passphrase() {
    let url = ingest::srt_camera(None, CryptoMode::Auto).await.expect("fake");
    assert_eq!(fails(url, &PASSPHRASE).await, REFUSED);
}

#[tokio::test]
async fn an_srt_camera_set_to_aes_gcm_plays_when_its_address_asks_for_it() {
    for key_length in [16, 32] {
        let url = ingest::srt_camera(Some((key_length, &PASSPHRASE)), CryptoMode::Gcm).await.expect("fake");
        plays(format!("{url}?cryptomode=2"), &PASSPHRASE, 5).await;
    }
    let url = ingest::srt_camera(Some((16, &PASSPHRASE)), CryptoMode::Gcm).await.expect("fake");
    assert_eq!(fails(url, &PASSPHRASE).await, REFUSED, "AES-CTR unless asked");
    assert_eq!(fails("srt://127.0.0.1:9?cryptomode=2".to_owned(), <&str>::default()).await, "AES-GCM needs a passphrase. Enter it as the password.");
    assert_eq!(fails("srt://127.0.0.1:9?cryptomode=gcm".to_owned(), &PASSPHRASE).await, "An SRT cryptomode is 1 (AES-CTR) or 2 (AES-GCM).");
}

#[tokio::test]
async fn an_srt_passphrase_of_the_wrong_length_is_refused_before_calling() {
    assert_eq!(fails("srt://127.0.0.1:9".to_owned(), &(std::process::id() % 1000).to_string()).await, "An SRT passphrase is 10 to 79 characters.");
}

#[tokio::test]
async fn whep_over_webrtc() {
    plays(ingest::whep_camera(Some(&TOKEN)).await.expect("fake"), &TOKEN, 35).await;
}

#[tokio::test]
async fn a_whep_token_that_is_wrong_says_refused() {
    let url = ingest::whep_camera(Some(&TOKEN)).await.expect("fake");
    assert_eq!(fails(url, &format!("not-{}", *TOKEN)).await, REFUSED);
}

async fn sent_here(scheme: &str, wire: fake::Wire) {
    // A port nothing holds just now.
    let port = UdpSocket::bind(("127.0.0.1", 0)).await.expect("bind").local_addr().expect("addr").port();
    let sender = tokio::spawn(fake::send_to(([127, 0, 0, 1], port).into(), wire));
    plays(format!("{scheme}://127.0.0.1:{port}"), <&str>::default(), 35).await;
    sender.abort();
}

#[tokio::test]
async fn h264_over_rtp_sent_to_a_port() {
    sent_here("rtp", fake::Wire::Rtp).await;
}

#[tokio::test]
async fn transport_stream_sent_to_a_port() {
    sent_here("udp", fake::Wire::Ts).await;
}

#[tokio::test]
async fn a_camera_that_is_not_there_says_so_without_detail() {
    let port = TcpListener::bind(("127.0.0.1", 0)).await.expect("bind").local_addr().expect("addr").port();
    assert_eq!(fails(format!("rtsp://127.0.0.1:{port}/x"), <&str>::default()).await, "The camera could not be reached.");
}

fn login() -> Option<(String, String)> {
    Some(("admin".to_owned(), PASSWORD.clone()))
}

#[tokio::test]
async fn onvif_gives_the_video_address_to_the_right_password_only() {
    let net = Net::unrouted();
    let (device, _) = fake::onvif_camera(0, "rtsp://127.0.0.1:1/s".to_owned(), login()).await.expect("fake");
    assert_eq!(onvif::stream_uri(&net, &device, "admin", &PASSWORD).await.as_deref(), Ok("rtsp://127.0.0.1:1/s"));
    assert!(onvif::stream_uri(&net, &device, "admin", &format!("not-{}", *PASSWORD)).await.is_err());
}

#[tokio::test]
async fn onvif_moves_and_presets() {
    let net = Net::unrouted();
    let (device, told) = fake::onvif_camera(0, String::new(), login()).await.expect("fake");
    let presets = onvif::presets(&net, &device, "admin", &PASSWORD).await.expect("presets");
    assert_eq!(presets, [("p1".to_owned(), "Wide".to_owned()), ("p2".to_owned(), "Pulpit & choir".to_owned())]);
    for (command, token) in [
        (PtzMove::Recall(1), "p2"),
        (PtzMove::Recall(7), ""),
        (PtzMove::Drive { pan: 1.0, tilt: -0.5, zoom: 0.25 }, ""),
        (PtzMove::Drive { pan: 0.0, tilt: 0.0, zoom: 0.0 }, ""),
    ] {
        onvif::ptz(&net, &device, "admin", &PASSWORD, command, token).await.expect("taken");
    }
    assert_eq!(onvif::ptz(&net, &device, "admin", &PASSWORD, PtzMove::Store(3), "").await.as_deref(), Ok("p9"));
    assert_eq!(fake::heard(&told), ["goto p2", "goto 7", r#"move x="1" y="-0.5" zoom x="0.25""#, "stop", "set Relay 3"]);
}

#[tokio::test]
async fn visca_moves_and_presets() {
    let net = Net::unrouted();
    let (port, told) = fake::visca_camera(0).await.expect("fake");
    let address = format!("127.0.0.1:{port}");
    ptz::send_visca(&net, &address, PtzMove::Recall(5)).await.expect("recalled");
    ptz::send_visca(&net, &address, PtzMove::Drive { pan: 1.0, tilt: -0.5, zoom: 0.0 }).await.expect("driven");
    assert_eq!(fake::heard(&told), ["81 01 04 3f 02 05 ff", "81 01 06 01 18 0a 02 02 ff", "81 01 04 07 00 ff"]);
    assert_eq!(ptz::send_visca(&net, &address, PtzMove::Recall(120)).await, Err("The camera did not take the command."));
}

#[tokio::test]
async fn a_late_visca_reply_does_not_answer_for_the_next_command() {
    // Accepts the first command twice over (ACK and completion) and refuses the second.
    let socket = UdpSocket::bind(("127.0.0.1", 0)).await.expect("bind");
    let address = socket.local_addr().expect("addr").to_string();
    tokio::spawn(async move {
        let mut buffer = [0; 64];
        while let Ok((n, from)) = socket.recv_from(&mut buffer).await {
            let packet = buffer.get(..n).unwrap_or_default();
            let (Some(&[1, 0]), Some(sequence)) = (packet.get(..2), packet.get(4..8)) else { continue };
            let replies: &[u8] = if sequence == [0, 0, 0, 1] { &[0x41, 0x51] } else { &[0x60] };
            for &code in replies {
                let _ = socket.send_to(&[&[1, 0x11, 0, 3][..], sequence, &[0x90, code, 0xFF]].concat(), from).await;
            }
        }
    });
    let moved = ptz::send_visca(&Net::unrouted(), &address, PtzMove::Drive { pan: 1.0, tilt: 0.0, zoom: 1.0 }).await;
    assert_eq!(moved, Err("The camera did not take the command."));
}
