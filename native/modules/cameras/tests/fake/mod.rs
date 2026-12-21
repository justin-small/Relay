//! Cameras that are not there, on loopback (#956): an RTSP camera, an ONVIF device with PTZ, a VISCA-over-IP camera, and RTP or
//! MPEG-TS sent to a port. All loop `clip.h264` (2 s of ffmpeg's `testsrc`). The module's tests and `relay-mock` share this file.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use base64::Engine;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UdpSocket};

const CLIP: &[u8] = include_bytes!("../clip.h264");
/// Between pictures: 15 a second.
pub const FRAME: Duration = Duration::from_millis(66);
/// What [`FRAME`] is on the 90 kHz clock.
pub const TICKS: u32 = 6000;

/// What a fake was told to do, in order.
pub type Heard = Arc<Mutex<Vec<String>>>;

fn note(heard: &Heard, line: String) {
    let mut all = heard.lock().unwrap_or_else(PoisonError::into_inner);
    if all.len() >= 200 {
        all.remove(0);
    }
    all.push(line);
}

pub fn heard(list: &Heard) -> Vec<String> {
    list.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

/// The clip's NAL units, without their start codes.
pub fn nals() -> Vec<&'static [u8]> {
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

fn kind(nal: &[u8]) -> u8 {
    nal.first().map_or(0, |b| b & 0x1f)
}

/// The clip as pictures, each the NAL units that make it up (parameter sets travel with the picture after them).
pub fn pictures() -> Vec<Vec<&'static [u8]>> {
    let mut out = Vec::new();
    let mut unit = Vec::new();
    for nal in nals() {
        unit.push(nal);
        if matches!(kind(nal), 1 | 5) {
            out.push(std::mem::take(&mut unit));
        }
    }
    out
}

pub fn sps() -> &'static [u8] {
    nals().into_iter().find(|n| kind(n) == 7).unwrap_or_default()
}

pub fn pps() -> &'static [u8] {
    nals().into_iter().find(|n| kind(n) == 8).unwrap_or_default()
}

pub fn annexb(unit: &[&[u8]]) -> Vec<u8> {
    unit.iter().flat_map(|nal| [&[0, 0, 0, 1][..], nal].concat()).collect()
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

/// The RTP packets of one picture, the last one marked.
pub fn packets(unit: &[&[u8]], seq: &mut u16, time: u32) -> Vec<Vec<u8>> {
    let parts: Vec<Vec<u8>> = unit.iter().flat_map(|nal| payloads(nal)).collect();
    let last = parts.len().saturating_sub(1);
    parts
        .iter()
        .enumerate()
        .map(|(i, part)| {
            *seq = seq.wrapping_add(1);
            // Payload type 96, and the marker bit on the picture's last packet.
            let mut p = vec![0x80, 0x60 | (u8::from(i == last) << 7)];
            p.extend(seq.to_be_bytes());
            p.extend(time.to_be_bytes());
            p.extend(7u32.to_be_bytes());
            p.extend_from_slice(part);
            p
        })
        .collect()
}

/// MPEG-TS out of H.264: the tables and the pictures, nothing else.
#[derive(Default)]
pub struct Muxer {
    counter: u8,
}

impl Muxer {
    const PMT: u16 = 0x1000;
    const VIDEO: u16 = 0x100;

    fn packet(&mut self, pid: u16, start: bool, payload: &[u8]) -> Vec<u8> {
        let [high, low] = pid.to_be_bytes();
        let mut p = vec![0x47, high | (u8::from(start) << 6), low];
        let room = 184usize.saturating_sub(payload.len());
        self.counter = (self.counter + 1) & 0x0f;
        if room == 0 {
            p.push(0x10 | self.counter);
        } else {
            // An adaptation field of stuffing fills what the payload does not.
            p.push(0x30 | self.counter);
            p.push(u8::try_from(room - 1).unwrap_or(0));
            if room > 1 {
                p.push(0);
                p.extend(std::iter::repeat_n(0xff, room - 2));
            }
        }
        p.extend_from_slice(payload);
        p
    }

    fn table(&mut self, pid: u16, id: u8, body: &[u8]) -> Vec<u8> {
        let length = u8::try_from(5 + body.len() + 4).unwrap_or(0);
        let mut s = vec![0, id, 0xb0, length, 0, 1, 0xc1, 0, 0];
        s.extend_from_slice(body);
        s.extend_from_slice(&[0; 4]);
        self.packet(pid, true, &s)
    }

    /// The tables, then one picture at `time` on the 90 kHz clock.
    pub fn picture(&mut self, unit: &[&[u8]], time: u32) -> Vec<u8> {
        let [pmt_high, pmt_low] = Self::PMT.to_be_bytes();
        let [video_high, video_low] = Self::VIDEO.to_be_bytes();
        let mut out = self.table(0, 0, &[0, 1, 0xe0 | pmt_high, pmt_low]);
        out.extend(self.table(Self::PMT, 2, &[0xe0 | video_high, video_low, 0xf0, 0, 0x1b, 0xe0 | video_high, video_low, 0xf0, 0]));
        let t = u64::from(time);
        #[allow(clippy::cast_possible_truncation, reason = "each shift leaves at most eight bits")]
        let pts = [0x21 | ((t >> 29) & 0x0e) as u8, (t >> 22) as u8, 1 | (t >> 14) as u8, (t >> 7) as u8, 1 | (t << 1) as u8];
        let mut pes = vec![0, 0, 1, 0xe0, 0, 0, 0x80, 0x80, 5];
        pes.extend(pts);
        pes.extend(annexb(unit));
        for (i, chunk) in pes.chunks(184).enumerate() {
            out.extend(self.packet(Self::VIDEO, i == 0, chunk));
        }
        out
    }
}

/// What [`send_to`] sends.
#[derive(Clone, Copy)]
pub enum Wire {
    Rtp,
    /// MPEG-TS, seven packets to a datagram.
    Ts,
}

/// Send the clip to `target` until the task is stopped.
pub async fn send_to(target: SocketAddr, wire: Wire) {
    let Ok(socket) = UdpSocket::bind(("127.0.0.1", 0)).await else { return };
    let (mut seq, mut time, mut muxer) = (0u16, 0u32, Muxer::default());
    loop {
        for unit in pictures() {
            let datagrams = match wire {
                Wire::Rtp => packets(&unit, &mut seq, time),
                Wire::Ts => muxer.picture(&unit, time).chunks(7 * 188).map(<[u8]>::to_vec).collect(),
            };
            for datagram in datagrams {
                // Nobody listening yet is not an error for a sender.
                let _ = socket.send_to(&datagram, target).await;
            }
            time = time.wrapping_add(TICKS);
            tokio::time::sleep(FRAME).await; // allow-sleep: the fake camera's frame rate
        }
    }
}

async fn rtsp(mut socket: TcpStream) {
    let engine = base64::engine::general_purpose::STANDARD;
    let sdp = format!(
        "v=0\r\no=- 0 0 IN IP4 127.0.0.1\r\ns=fake\r\nt=0 0\r\nm=video 0 RTP/AVP 96\r\na=rtpmap:96 H264/90000\r\n\
         a=fmtp:96 packetization-mode=1;sprop-parameter-sets={},{}\r\na=control:trackID=0\r\n",
        engine.encode(sps()),
        engine.encode(pps())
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
        for unit in pictures() {
            for packet in packets(&unit, &mut seq, time) {
                let mut framed = vec![b'$', 0];
                framed.extend(u16::try_from(packet.len()).unwrap_or(0).to_be_bytes());
                framed.extend(packet);
                if socket.write_all(&framed).await.is_err() {
                    return;
                }
            }
            time = time.wrapping_add(TICKS);
            tokio::time::sleep(FRAME).await; // allow-sleep: the fake camera's frame rate
        }
    }
}

/// An RTSP camera on `port` (0: any). The port it got.
pub async fn rtsp_camera(port: u16) -> std::io::Result<u16> {
    let listener = TcpListener::bind(("127.0.0.1", port)).await?;
    let port = listener.local_addr()?.port();
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            tokio::spawn(rtsp(socket));
        }
    });
    Ok(port)
}

/// Read one HTTP request: its head and its body.
pub async fn http_request(socket: &mut TcpStream) -> Option<(String, String)> {
    let mut got = Vec::new();
    loop {
        let mut chunk = [0; 2048];
        let n = socket.read(&mut chunk).await.ok()?;
        if n == 0 || got.len() > 1 << 20 {
            return None;
        }
        got.extend_from_slice(chunk.get(..n)?);
        let text = String::from_utf8_lossy(&got);
        let Some((head, body)) = text.split_once("\r\n\r\n") else { continue };
        let length: usize = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:")?.trim().parse().ok()).unwrap_or(0);
        if body.len() >= length {
            return Some((head.to_owned(), body.to_owned()));
        }
    }
}

pub async fn http_reply(socket: &mut TcpStream, status: &str, kind: &str, body: &str) {
    let reply = format!("HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
    // A caller that has gone needs no answer.
    let _ = socket.write_all(reply.as_bytes()).await;
}

async fn onvif_call(mut socket: TcpStream, address: String, video: String, login: Option<(String, String)>, told: Heard) {
    let Some((_, asked)) = http_request(&mut socket).await else { return };
    let part = |name: &str| relay_module_cameras::onvif::elements(&asked, name).first().map_or_else(String::new, |t| (*t).to_owned());
    if let Some((user, password)) = &login {
        // The digest is checked the way a camera does: from the nonce and time sent, and the password it knows.
        let nonce = base64::engine::general_purpose::STANDARD.decode(part("Nonce")).unwrap_or_default();
        let want = relay_module_cameras::onvif::security(user, password, &nonce, &part("Created"));
        if !asked.contains(&want) {
            return http_reply(&mut socket, "401 Unauthorized", "text/plain", "").await;
        }
    }
    let called = asked.split("<s:Body><").nth(1).and_then(|b| b.split([' ', '/', '>']).next()).unwrap_or("").to_owned();
    let body = match called.as_str() {
        // As some devices answer: every service, whatever category was asked for, the device's own first.
        "GetCapabilities" => format!(
            "<tt:Device><tt:XAddr>http://127.0.0.1:1/onvif/device_service</tt:XAddr></tt:Device><tt:Media><tt:XAddr>{address}</tt:XAddr></tt:Media><tt:PTZ><tt:XAddr>{address}</tt:XAddr></tt:PTZ>"
        ),
        "GetProfiles" => r#"<trt:Profiles token="main" fixed="true"/>"#.to_owned(),
        "GetStreamUri" => format!("<tt:Uri>{video}</tt:Uri>"),
        "GetPresets" => r#"<tptz:Preset token="p1"><tt:Name>Wide</tt:Name></tptz:Preset><tptz:Preset token="p2"><tt:Name>Pulpit &amp; choir</tt:Name></tptz:Preset>"#.to_owned(),
        "GotoPreset" => {
            note(&told, format!("goto {}", part("PresetToken")));
            String::new()
        }
        "SetPreset" => {
            note(&told, format!("set {}", part("PresetName")));
            "<tptz:PresetToken>p9</tptz:PresetToken>".to_owned()
        }
        "ContinuousMove" => {
            let at = |tag: &str| asked.split_once(tag).and_then(|(_, t)| t.split_once(" xmlns")).map_or_else(String::new, |(v, _)| v.to_owned());
            note(&told, format!("move {} zoom {}", at("<PanTilt "), at("<Zoom ")));
            String::new()
        }
        "Stop" => {
            note(&told, "stop".to_owned());
            String::new()
        }
        _ => return http_reply(&mut socket, "400 Bad Request", "text/plain", "").await,
    };
    http_reply(&mut socket, "200 OK", "application/soap+xml", &format!("<s:Envelope><s:Body>{body}</s:Body></s:Envelope>")).await;
}

/// An ONVIF device on `port` (0: any) that gives `video` as its stream, and asks for `login` when there is one. Its device
/// service address, and what it was told to do.
pub async fn onvif_camera(port: u16, video: String, login: Option<(String, String)>) -> std::io::Result<(String, Heard)> {
    let listener = TcpListener::bind(("127.0.0.1", port)).await?;
    let address = format!("http://{}/onvif/device_service", listener.local_addr()?);
    let (here, told) = (address.clone(), Heard::default());
    let keep = Arc::clone(&told);
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            tokio::spawn(onvif_call(socket, here.clone(), video.clone(), login.clone(), Arc::clone(&keep)));
        }
    });
    Ok((address, told))
}

/// A VISCA-over-IP camera on UDP `port` (0: any): it acknowledges and completes each command as a Sony one does, and refuses
/// preset numbers above 99. The port, and each command's bytes in hex.
pub async fn visca_camera(port: u16) -> std::io::Result<(u16, Heard)> {
    let socket = UdpSocket::bind(("127.0.0.1", port)).await?;
    let port = socket.local_addr()?.port();
    let told = Heard::default();
    let keep = Arc::clone(&told);
    tokio::spawn(async move {
        let mut buffer = [0; 64];
        while let Ok((n, from)) = socket.recv_from(&mut buffer).await {
            let packet = buffer.get(..n).unwrap_or_default();
            let (Some(kind), Some(sequence), Some(payload)) = (packet.get(..2), packet.get(4..8), packet.get(8..)) else { continue };
            let answer = |kind: [u8; 2], body: &[u8]| [&kind[..], &[0, u8::try_from(body.len()).unwrap_or(0)], sequence, body].concat();
            if kind == [2, 0] {
                let _ = socket.send_to(&answer([2, 1], &[1]), from).await;
                continue;
            }
            note(&keep, payload.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" "));
            let refused = payload.get(2..4) == Some(&[0x04, 0x3F]) && payload.get(5).is_some_and(|n| *n > 99);
            let replies: &[&[u8]] = if refused { &[&[0x90, 0x60, 0x02, 0xFF]] } else { &[&[0x90, 0x41, 0xFF], &[0x90, 0x51, 0xFF]] };
            for body in replies {
                let _ = socket.send_to(&answer([1, 0x11], body), from).await;
            }
        }
    });
    Ok((port, told))
}
