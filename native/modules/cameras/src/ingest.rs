//! The protocols besides RTSP: RTMP (pulled), SRT (called), RTP or MPEG-TS sent to a port here, and WebRTC by WHEP. Each one only finds
//! the pictures; [`Sink`] sends them on. Every socket comes from `Host::net()`.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::http::Method;
use futures_util::StreamExt;
use relay_core::http::Request;
use relay_core::net::{resolve_v4, Net, UdpOptions};
use rml_rtmp::handshake::{Handshake, HandshakeProcessResult, PeerType};
use rml_rtmp::sessions::{ClientSession, ClientSessionConfig, ClientSessionEvent, ClientSessionResult};
use srt_tokio::options::CryptoMode;
use srt_tokio::SrtSocket;
use str0m::change::SdpAnswer;
use str0m::media::{Direction, MediaKind};
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, IceConnectionState, Input, Output, RtcConfig};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use url::Url;

use crate::demux::{self, Access, Assembler, Rtp, Ts};
use crate::feed::{Feed, Sink, State, QUIET};
use crate::forward::TRAFFIC;

const UNREACHABLE: &str = "The camera could not be reached.";
const REFUSED: &str = "The camera refused the connection. Check the address, user name and password.";
const STOPPED: &str = "The camera stopped sending.";
const UNREAD: &str = "The camera's stream could not be read.";
const H264_ONLY: &str = "This camera offers no H.264 video. Set its stream to H.264.";

/// Pictures are arriving (`since` the first of them): the parameters a browser starts from must come soon, or the video is not H.264.
fn expect_h264(feed: &Feed, ts: Option<&Ts>, since: &mut Option<Instant>) -> Result<(), &'static str> {
    if matches!(*feed.state.borrow(), State::Playing(_)) {
        return Ok(());
    }
    let waited = since.get_or_insert_with(Instant::now).elapsed();
    if ts.is_some_and(Ts::other_video) || waited > QUIET {
        return Err(H264_ONLY);
    }
    Ok(())
}

fn send(sink: &mut Sink<'_>, frames: &mut Assembler, (time, data): Access) {
    let unit = frames.unit(demux::annexb(&data));
    if let Some(init) = unit.init {
        sink.init(init);
    }
    sink.picture(time, unit.keyframe, &unit.data);
}

fn host_of(url: &Url) -> Result<String, &'static str> {
    url.host_str().map(|h| h.trim_matches(['[', ']']).to_owned()).filter(|h| !h.is_empty()).ok_or(UNREACHABLE)
}

/// `rtmp://host[:1935]/app/stream`.
pub async fn rtmp(feed: &Feed, net: &Net, url: &Url) -> Result<(), &'static str> {
    const PATH: &str = "An RTMP address ends in an application and a stream name.";
    let host = host_of(url)?;
    let (app, key) = url.path().trim_start_matches('/').rsplit_once('/').ok_or(PATH)?;
    let key = url.query().map_or_else(|| key.to_owned(), |q| format!("{key}?{q}"));
    let mut socket = net.connect_tcp(TRAFFIC, &host, url.port().unwrap_or(1935), Duration::from_secs(5)).await.map_err(|_| UNREACHABLE)?;

    let mut handshake = Handshake::new(PeerType::Client);
    let hello = handshake.generate_outbound_p0_and_p1().map_err(|_| REFUSED)?;
    socket.write_all(&hello).await.map_err(|_| UNREACHABLE)?;
    let mut buffer = vec![0u8; 64 << 10];
    let early = loop {
        let n = tokio::time::timeout(QUIET, socket.read(&mut buffer)).await.map_err(|_| UNREACHABLE)?.map_err(|_| UNREACHABLE)?;
        if n == 0 {
            return Err(REFUSED);
        }
        match handshake.process_bytes(buffer.get(..n).unwrap_or_default()).map_err(|_| REFUSED)? {
            HandshakeProcessResult::InProgress { response_bytes } => socket.write_all(&response_bytes).await.map_err(|_| UNREACHABLE)?,
            HandshakeProcessResult::Completed { response_bytes, remaining_bytes } => {
                socket.write_all(&response_bytes).await.map_err(|_| UNREACHABLE)?;
                break remaining_bytes;
            }
        }
    };

    let mut config = ClientSessionConfig::new();
    config.tc_url = Some(format!("rtmp://{host}:{}/{app}", url.port().unwrap_or(1935)));
    let (mut session, mut results) = ClientSession::new(config).map_err(|_| REFUSED)?;
    results.push(session.request_connection(app.to_owned()).map_err(|_| REFUSED)?);
    results.extend(session.handle_input(&early).map_err(|_| UNREAD)?);
    let mut sink = Sink::new(feed);
    loop {
        let mut queue = std::mem::take(&mut results).into_iter();
        for result in queue.by_ref() {
            match result {
                ClientSessionResult::OutboundResponse(packet) => socket.write_all(&packet.bytes).await.map_err(|_| STOPPED)?,
                ClientSessionResult::RaisedEvent(ClientSessionEvent::ConnectionRequestAccepted) => {
                    let ask = session.request_playback(key.clone()).map_err(|_| REFUSED)?;
                    if let ClientSessionResult::OutboundResponse(packet) = ask {
                        socket.write_all(&packet.bytes).await.map_err(|_| STOPPED)?;
                    }
                }
                ClientSessionResult::RaisedEvent(ClientSessionEvent::ConnectionRequestRejected { .. }) => return Err(REFUSED),
                ClientSessionResult::RaisedEvent(ClientSessionEvent::VideoDataReceived { data, timestamp }) => {
                    // FLV's AVC tag: frame and codec, packet type, three bytes of composition time.
                    let (Some(&head), Some(&kind), Some(body)) = (data.first(), data.get(1), data.get(5..)) else { continue };
                    if head & 0x0f != 7 {
                        return Err(H264_ONLY);
                    }
                    if kind == 0 {
                        sink.init(demux::init(body).ok_or(UNREAD)?);
                    } else if kind == 1 {
                        sink.picture(i64::from(timestamp.value) * 90, head >> 4 == 1, body);
                    }
                }
                _ => {}
            }
        }
        let n = tokio::time::timeout(QUIET, socket.read(&mut buffer)).await.map_err(|_| STOPPED)?.map_err(|_| STOPPED)?;
        if n == 0 {
            return Ok(());
        }
        results = session.handle_input(buffer.get(..n).unwrap_or_default()).map_err(|_| UNREAD)?;
    }
}

/// `srt://host:port`: Relay calls the camera. The user name is the stream id and the password the passphrase.
/// The caller picks the cipher and a camera set to the other one refuses, so `?cryptomode=2` (libsrt's own name) asks for AES-GCM.
pub async fn srt(feed: &Feed, net: &Net, url: &Url, username: &str, password: &str) -> Result<(), &'static str> {
    let port = url.port().ok_or("An SRT address needs a port.")?;
    let mode = match url.query_pairs().find(|(name, _)| name == "cryptomode").as_ref().map(|(_, value)| value.as_ref()) {
        None | Some("0" | "1") => CryptoMode::Ctr,
        Some("2") if password.is_empty() => return Err("AES-GCM needs a passphrase. Enter it as the password."),
        Some("2") => CryptoMode::Gcm,
        Some(_) => return Err("An SRT cryptomode is 1 (AES-CTR) or 2 (AES-GCM)."),
    };
    let remote: SocketAddr = resolve_v4(&host_of(url)?, port).await.map_err(|_| UNREACHABLE)?;
    let socket = net.udp(TRAFFIC, &UdpOptions::default()).map_err(|_| UNREACHABLE)?;
    let mut builder = SrtSocket::builder().socket(socket).latency(Duration::from_millis(200));
    if !password.is_empty() {
        if !(10..=79).contains(&password.len()) {
            return Err("An SRT passphrase is 10 to 79 characters.");
        }
        builder = builder.encryption(16, password.to_owned()).set(|o| o.encryption.crypto_mode = mode);
    }
    let stream_id = (!username.is_empty()).then_some(username);
    let mut stream = tokio::time::timeout(QUIET, builder.call(remote, stream_id)).await.map_err(|_| UNREACHABLE)?.map_err(|_| REFUSED)?;
    let (mut sink, mut ts, mut frames) = (Sink::new(feed), Ts::default(), Assembler::default());
    let mut since = None;
    loop {
        let item = tokio::time::timeout(QUIET, stream.next()).await.map_err(|_| STOPPED)?;
        let Some(item) = item else { return Ok(()) };
        let (_, data) = item.map_err(|_| UNREAD)?;
        for access in ts.push(&data) {
            send(&mut sink, &mut frames, access);
        }
        expect_h264(feed, Some(&ts), &mut since)?;
    }
}

/// `rtp://address:port` or `udp://address:port`: the camera sends to Relay. The address is `0.0.0.0`, one of this computer's, or a
/// multicast group. H.264 over RTP, or MPEG-TS with or without RTP around it.
pub async fn listen(feed: &Feed, net: &Net, url: &Url) -> Result<(), &'static str> {
    let port = url.port().ok_or("This address needs a port.")?;
    let ip: Ipv4Addr = host_of(url)?.parse().map_err(|_| "Use an IP address: 0.0.0.0, this computer's, or a multicast group.")?;
    let options = UdpOptions {
        port,
        host: (!ip.is_multicast() && !ip.is_unspecified()).then_some(IpAddr::V4(ip)),
        group: ip.is_multicast().then_some(ip),
        reuse: true,
        recv_buffer: 4 << 20,
        broadcast: false,
    };
    let socket = net.udp(TRAFFIC, &options).map_err(|_| "Relay could not listen on that port.")?;
    let (mut sink, mut rtp, mut ts, mut frames) = (Sink::new(feed), Rtp::default(), Ts::default(), Assembler::default());
    let mut buffer = vec![0u8; 64 << 10];
    let mut since = None;
    loop {
        let (n, _) = tokio::time::timeout(QUIET, socket.recv_from(&mut buffer)).await.map_err(|_| "Nothing is arriving on that port.")?.map_err(|_| UNREAD)?;
        let datagram = buffer.get(..n).unwrap_or_default();
        let accesses = if datagram.first() == Some(&0x47) && n % 188 == 0 {
            ts.push(datagram)
        } else {
            match demux::rtp_packet(datagram) {
                Some((33, _, _, _, payload)) => ts.push(payload),
                // 72 to 76 are RTCP sharing the port.
                Some((kind, marker, sequence, time, payload)) if !(72..=76).contains(&kind) => rtp.push(marker, sequence, time, payload),
                _ => continue,
            }
        };
        for access in accesses {
            send(&mut sink, &mut frames, access);
        }
        expect_h264(feed, Some(&ts), &mut since)?;
    }
}

/// A WHEP session at the far end, deleted when this is dropped.
struct Session {
    net: Net,
    delete: Request,
}

impl Session {
    /// `location` is the reply's, against the `address` asked. One on another server is left alone: the token is not its.
    fn open(net: &Net, address: &str, location: &str, password: &str) -> Option<Self> {
        let asked = Url::parse(address).ok()?;
        let at = asked.join(location).ok().filter(|at| at.origin() == asked.origin())?;
        let mut delete = Request::new(Method::DELETE, at.as_str(), Duration::from_secs(5), 4 << 10).ok()?;
        if !password.is_empty() {
            delete = delete.header("authorization", format!("Bearer {password}"));
        }
        Some(Self { net: net.clone(), delete })
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let Ok(runtime) = tokio::runtime::Handle::try_current() else { return };
        let (net, delete) = (self.net.clone(), self.delete.clone());
        runtime.spawn(async move {
            // A far end that is gone times the session out itself.
            let _ = net.fetch(TRAFFIC, delete).await;
        });
    }
}

/// `whep://host/path` (HTTPS) or `whep+http://`: WebRTC. The password, if any, is the bearer token.
pub async fn whep(feed: &Feed, net: &Net, url: &Url, password: &str) -> Result<(), &'static str> {
    let address = match url.scheme() {
        "whep" => url.as_str().replacen("whep:", "https:", 1),
        _ => url.as_str().replacen("whep+http:", "http:", 1),
    };
    let socket = net.udp(TRAFFIC, &UdpOptions::default()).map_err(|_| UNREACHABLE)?;
    let port = socket.local_addr().map_err(|_| UNREACHABLE)?.port();
    let host = host_of(url)?;
    let near = if host == "127.0.0.1" || host == "localhost" {
        IpAddr::V4(Ipv4Addr::LOCALHOST)
    } else {
        net.routed_address(TRAFFIC).or_else(|| net.lan_address()).ok_or(UNREACHABLE)?
    };
    let local = SocketAddr::new(near, port);

    let mut rtc = RtcConfig::new().set_crypto_provider(Arc::new(str0m::crypto::from_feature_flags())).build(Instant::now());
    rtc.add_local_candidate(Candidate::host(local, "udp").map_err(|_| UNREACHABLE)?);
    let mut change = rtc.sdp_api();
    change.add_media(MediaKind::Video, Direction::RecvOnly, None, None, None);
    let (offer, pending) = change.apply().ok_or(UNREAD)?;

    let mut request = Request::new(Method::POST, &address, Duration::from_secs(5), 64 << 10).map_err(|_| UNREACHABLE)?.header("content-type", "application/sdp").body(offer.to_sdp_string());
    if !password.is_empty() {
        request = request.header("authorization", format!("Bearer {password}"));
    }
    let reply = net.fetch(TRAFFIC, request).await.map_err(|_| UNREACHABLE)?;
    if !(200..300).contains(&reply.status) {
        return Err(REFUSED);
    }
    // Held until the feed ends, however it ends.
    let _session = reply.header("location").and_then(|at| Session::open(net, &address, at, password));
    let answer = SdpAnswer::from_sdp_string(&String::from_utf8_lossy(&reply.body)).map_err(|_| UNREAD)?;
    rtc.sdp_api().accept_answer(pending, answer).map_err(|_| UNREAD)?;

    let (mut sink, mut frames) = (Sink::new(feed), Assembler::default());
    let mut buffer = vec![0u8; 2048];
    let (mut heard, mut since) = (Instant::now(), None);
    loop {
        let deadline = match rtc.poll_output().map_err(|_| UNREAD)? {
            Output::Timeout(at) => at,
            Output::Transmit(t) => {
                // A candidate that cannot be reached is normal while ICE looks for one that can.
                let _ = socket.send_to(&t.contents, t.destination).await;
                continue;
            }
            Output::Event(Event::MediaData(media)) => {
                heard = Instant::now();
                #[allow(clippy::cast_possible_wrap, reason = "a 90 kHz clock takes millions of years to reach the sign bit")]
                let time = media.time.numer() as i64;
                send(&mut sink, &mut frames, (time, bytes::Bytes::copy_from_slice(&media.data)));
                expect_h264(feed, None, &mut since)?;
                continue;
            }
            Output::Event(Event::IceConnectionStateChange(IceConnectionState::Disconnected)) => return Err(STOPPED),
            Output::Event(_) => continue,
        };
        if heard.elapsed() > QUIET {
            return Err(STOPPED);
        }
        let deadline = tokio::time::Instant::from_std(deadline.min(heard + QUIET));
        let input = match tokio::time::timeout_at(deadline, socket.recv_from(&mut buffer)).await {
            Ok(Ok((n, source))) => {
                let Ok(contents) = buffer.get(..n).unwrap_or_default().try_into() else { continue };
                Input::Receive(Instant::now(), Receive { proto: Protocol::Udp, source, destination: local, contents })
            }
            Ok(Err(_)) => continue,
            Err(_) => Input::Timeout(Instant::now()),
        };
        rtc.handle_input(input).map_err(|_| UNREAD)?;
    }
}
