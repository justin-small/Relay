//! A fake RTSP camera on loopback that serves `clip.h264` (2 s of ffmpeg's `testsrc`), and the module's side of it, from the saved camera
//! to the MP4 a browser gets. Set `CAMERAS_DUMP=<file>` to keep that MP4 and look at it with ffprobe or a player.

use std::time::Duration;

use base64::Engine;
use relay_core::net::Net;
use relay_module_cameras::feed::{Feed, State};
use relay_module_cameras::settings::{Camera, Ptz};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const CLIP: &[u8] = include_bytes!("clip.h264");

/// The clip's NAL units, without their start codes.
fn nals() -> Vec<&'static [u8]> {
    let starts: Vec<usize> = (0..CLIP.len().saturating_sub(2)).filter(|&i| CLIP.get(i..i + 3) == Some(&[0, 0, 1])).collect();
    let ends = starts.iter().skip(1).copied().chain([CLIP.len()]);
    starts
        .iter()
        .zip(ends)
        .filter_map(|(&s, e)| {
            let mut nal = CLIP.get(s + 3..e)?;
            while let [rest @ .., 0] = nal {
                nal = rest;
            }
            Some(nal)
        })
        .collect()
}

fn rtp(seq: u16, time: u32, marker: bool, payload: &[u8]) -> Vec<u8> {
    let mut p = vec![0x80, 0x60 | (u8::from(marker) << 7)];
    p.extend(seq.to_be_bytes());
    p.extend(time.to_be_bytes());
    p.extend(7u32.to_be_bytes());
    p.extend_from_slice(payload);
    let mut framed = vec![b'$', 0];
    framed.extend(u16::try_from(p.len()).unwrap_or(0).to_be_bytes());
    framed.extend(p);
    framed
}

/// One NAL as RTP payloads: whole, or in FU-A pieces.
fn payloads(nal: &[u8]) -> Vec<Vec<u8>> {
    if nal.len() <= 1200 {
        return vec![nal.to_vec()];
    }
    let head = nal.first().copied().unwrap_or(0);
    let body = nal.get(1..).unwrap_or_default();
    let count = body.chunks(1200).count();
    body.chunks(1200)
        .enumerate()
        .map(|(i, chunk)| {
            let flags = if i == 0 { 0x80 } else if i + 1 == count { 0x40 } else { 0 };
            [&[(head & 0xe0) | 0x1c, flags | (head & 0x1f)][..], chunk].concat()
        })
        .collect()
}

async fn serve(mut socket: TcpStream) {
    let engine = base64::engine::general_purpose::STANDARD;
    let all = nals();
    let sps = all.iter().find(|n| n.first().is_some_and(|b| b & 0x1f == 7)).copied().unwrap_or_default();
    let pps = all.iter().find(|n| n.first().is_some_and(|b| b & 0x1f == 8)).copied().unwrap_or_default();
    let sdp = format!(
        "v=0\r\no=- 0 0 IN IP4 127.0.0.1\r\ns=fake\r\nt=0 0\r\nm=video 0 RTP/AVP 96\r\na=rtpmap:96 H264/90000\r\n\
         a=fmtp:96 packetization-mode=1;sprop-parameter-sets={},{}\r\na=control:trackID=0\r\n",
        engine.encode(sps),
        engine.encode(pps)
    );
    let mut request = Vec::new();
    loop {
        let mut chunk = [0; 1024];
        let Ok(n) = socket.read(&mut chunk).await else { return };
        if n == 0 {
            return;
        }
        request.extend_from_slice(chunk.get(..n).unwrap_or_default());
        if !request.windows(4).any(|w| w == b"\r\n\r\n") {
            continue;
        }
        let text = String::from_utf8_lossy(&request).into_owned();
        request.clear();
        let cseq = text.lines().find_map(|l| l.strip_prefix("CSeq:")).unwrap_or("1").trim().to_owned();
        let method = text.split_whitespace().next().unwrap_or("").to_owned();
        let (extra, body) = match method.as_str() {
            "DESCRIBE" => ("Content-Type: application/sdp\r\nContent-Base: rtsp://192.0.2.1/stream/\r\n".to_owned(), sdp.clone()),
            "SETUP" => ("Transport: RTP/AVP/TCP;unicast;interleaved=0-1\r\nSession: 1\r\n".to_owned(), String::new()),
            "PLAY" => ("Session: 1\r\nRTP-Info: url=rtsp://192.0.2.1/stream/trackID=0;seq=0;rtptime=0\r\n".to_owned(), String::new()),
            _ => (String::new(), String::new()),
        };
        let reply = format!("RTSP/1.0 200 OK\r\nCSeq: {cseq}\r\n{extra}Content-Length: {}\r\n\r\n{body}", body.len());
        if socket.write_all(reply.as_bytes()).await.is_err() {
            return;
        }
        if method == "PLAY" {
            break;
        }
    }
    let (mut seq, mut time) = (0u16, 0u32);
    loop {
        for nal in &all {
            let kind = nal.first().map_or(0, |b| b & 0x1f);
            let picture = kind == 1 || kind == 5;
            let parts = payloads(nal);
            for (i, part) in parts.iter().enumerate() {
                let marker = picture && i + 1 == parts.len();
                if socket.write_all(&rtp(seq, time, marker, part)).await.is_err() {
                    return;
                }
                seq = seq.wrapping_add(1);
            }
            if picture {
                time = time.wrapping_add(6000);
                tokio::time::sleep(Duration::from_millis(15)).await; // allow-sleep: the fake camera's frame rate
            }
        }
    }
}

async fn fake_camera() -> Camera {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.expect("bind");
    let port = listener.local_addr().expect("addr").port();
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            tokio::spawn(serve(socket));
        }
    });
    Camera { ptz: Ptz::default(), id: "c1".to_owned(), name: "Door".to_owned(), url: format!("rtsp://127.0.0.1:{port}/stream"), username: String::new(), tally: 0 }
}

#[tokio::test]
async fn a_cameras_pictures_arrive_as_fragmented_mp4() {
    let feed = Feed::start(Net::unrouted(), fake_camera().await, String::new());
    let mut pictures = feed.pictures.subscribe();
    let mut state = feed.state.subscribe();
    let state = tokio::time::timeout(Duration::from_secs(5), state.wait_for(|s| !matches!(s, State::Connecting)))
        .await
        .expect("answers in time")
        .expect("feed alive")
        .clone();
    let State::Playing(init) = state else { panic!("not playing: {state:?}") };
    assert_eq!((init.width, init.height), (320, 240));
    assert!(init.codec.starts_with("avc1."));

    let mut mp4 = init.segment.to_vec();
    let mut keyframes = 0;
    let mut count = 0;
    while count < 45 {
        let (keyframe, fragment) = tokio::time::timeout(Duration::from_secs(5), pictures.recv()).await.expect("a picture in time").expect("kept up");
        if count == 0 && !keyframe {
            continue;
        }
        keyframes += usize::from(keyframe);
        count += 1;
        assert_eq!(fragment.get(4..8), Some(&b"moof"[..]));
        mp4.extend_from_slice(&fragment);
    }
    assert!(keyframes >= 2, "{keyframes}");
    if let Ok(path) = std::env::var("CAMERAS_DUMP") {
        std::fs::write(path, &mp4).expect("write dump");
    }
    feed.stop();
}

#[tokio::test]
async fn a_camera_that_is_not_there_says_so_without_detail() {
    let port = TcpListener::bind(("127.0.0.1", 0)).await.expect("bind").local_addr().expect("addr").port();
    let camera = Camera { ptz: Ptz::default(), id: "c1".to_owned(), name: "Door".to_owned(), url: format!("rtsp://127.0.0.1:{port}/x"), username: String::new(), tally: 0 };
    let feed = Feed::start(Net::unrouted(), camera, String::new());
    let mut state = feed.state.subscribe();
    let state = tokio::time::timeout(Duration::from_secs(5), state.wait_for(|s| !matches!(s, State::Connecting))).await.expect("in time").expect("alive").clone();
    assert!(matches!(state, State::Failed("The camera could not be reached.")), "{state:?}");
}
