//! Cameras for the other ways in: RTMP (Relay pulls), SRT (Relay calls) and WebRTC by WHEP. Each serves the clip on loopback.
//! Apart from `fake`, so `relay-mock` can leave these libraries out.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Instant;

use bytes::Bytes;
use futures_util::SinkExt;
use rml_rtmp::handshake::{Handshake, HandshakeProcessResult, PeerType};
use rml_rtmp::sessions::{ServerSession, ServerSessionConfig, ServerSessionEvent, ServerSessionResult};
use rml_rtmp::time::RtmpTimestamp;
use srt_tokio::options::{CryptoMode, KeyNegotiation};
use srt_tokio::SrtSocket;
use str0m::change::SdpOffer;
use str0m::format::Codec;
use str0m::media::{MediaTime, Mid};
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, Input, Output, Rtc, RtcConfig};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UdpSocket};

use super::fake::{annexb, http_reply, http_request, pictures, pps, sps, Muxer, FRAME, TICKS};

fn is(nal: &[u8], kind: u8) -> bool {
    nal.first().is_some_and(|b| b & 0x1f == kind)
}

/// An FLV video tag: frame and codec, packet type, no composition time.
fn tag(keyframe: bool, packet: u8, body: &[u8]) -> Bytes {
    [&[if keyframe { 0x17 } else { 0x27 }, packet, 0, 0, 0][..], body].concat().into()
}

/// The `avcC` record of the clip's parameter sets.
fn record() -> Vec<u8> {
    let (sps, pps) = (sps(), pps());
    let size = |n: &[u8]| u16::try_from(n.len()).unwrap_or(0).to_be_bytes();
    let mut out = vec![1];
    out.extend_from_slice(sps.get(1..4).unwrap_or_default());
    out.extend([0xff, 0xe1]);
    out.extend(size(sps));
    out.extend_from_slice(sps);
    out.push(1);
    out.extend(size(pps));
    out.extend_from_slice(pps);
    out
}

/// Send what a session produced. A play request is accepted, and its stream id answered.
async fn pump(socket: &mut TcpStream, session: &mut ServerSession, mut results: Vec<ServerSessionResult>) -> Option<Option<u32>> {
    let mut playing = None;
    while !results.is_empty() {
        let mut more = Vec::new();
        for result in results {
            match result {
                ServerSessionResult::OutboundResponse(packet) => socket.write_all(&packet.bytes).await.ok()?,
                ServerSessionResult::RaisedEvent(ServerSessionEvent::ConnectionRequested { request_id, .. }) => {
                    more.extend(session.accept_request(request_id).ok()?);
                }
                ServerSessionResult::RaisedEvent(ServerSessionEvent::PlayStreamRequested { request_id, stream_id, .. }) => {
                    more.extend(session.accept_request(request_id).ok()?);
                    playing = Some(stream_id);
                }
                _ => {}
            }
        }
        results = more;
    }
    Some(playing)
}

async fn rtmp_client(mut socket: TcpStream) -> Option<()> {
    let mut handshake = Handshake::new(PeerType::Server);
    let mut buffer = vec![0u8; 8192];
    let early = loop {
        let n = socket.read(&mut buffer).await.ok().filter(|n| *n > 0)?;
        match handshake.process_bytes(buffer.get(..n)?).ok()? {
            HandshakeProcessResult::InProgress { response_bytes } => socket.write_all(&response_bytes).await.ok()?,
            HandshakeProcessResult::Completed { response_bytes, remaining_bytes } => {
                socket.write_all(&response_bytes).await.ok()?;
                break remaining_bytes;
            }
        }
    };
    let (mut session, mut results) = ServerSession::new(ServerSessionConfig::new()).ok()?;
    results.extend(session.handle_input(&early).ok()?);
    let stream = loop {
        if let Some(stream) = pump(&mut socket, &mut session, results).await? {
            break stream;
        }
        let n = socket.read(&mut buffer).await.ok().filter(|n| *n > 0)?;
        results = session.handle_input(buffer.get(..n)?).ok()?;
    };
    let header = session.send_video_data(stream, tag(true, 0, &record()), RtmpTimestamp::new(0), false).ok()?;
    socket.write_all(&header.bytes).await.ok()?;
    let mut millis = 0;
    loop {
        for unit in pictures() {
            let keyframe = unit.iter().any(|n| is(n, 5));
            let body: Vec<u8> = unit
                .iter()
                .filter(|n| !is(n, 7) && !is(n, 8))
                .flat_map(|n| [&u32::try_from(n.len()).unwrap_or(0).to_be_bytes()[..], n].concat())
                .collect();
            let packet = session.send_video_data(stream, tag(keyframe, 1, &body), RtmpTimestamp::new(millis), false).ok()?;
            socket.write_all(&packet.bytes).await.ok()?;
            millis += 66;
            tokio::time::sleep(FRAME).await; // allow-sleep: the fake camera's frame rate
        }
    }
}

/// An RTMP server with one live stream; its address.
pub async fn rtmp_camera() -> std::io::Result<String> {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
    let url = format!("rtmp://{}/live/cam", listener.local_addr()?);
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            tokio::spawn(rtmp_client(socket));
        }
    });
    Ok(url)
}

/// An SRT listener that sends MPEG-TS to whoever calls, encrypted when there is a key length and passphrase. Without one
/// it sends in the clear, and takes a caller that has a passphrase all the same. Its address.
pub async fn srt_camera(encryption: Option<(u16, &'static str)>, mode: CryptoMode) -> std::io::Result<String> {
    let socket = UdpSocket::bind(("127.0.0.1", 0)).await?;
    let address = socket.local_addr()?;
    tokio::spawn(async move {
        // A listener's options need the port even when the socket is already bound to it.
        let mut builder = SrtSocket::builder().local_port(address.port()).socket(socket);
        if let Some((key_length, passphrase)) = encryption {
            builder = builder.encryption(key_length, passphrase).set(|o| o.encryption.crypto_mode = mode);
        } else {
            builder = builder.set(|o| o.encryption.key_negotiation = KeyNegotiation::AllowAsymmetric);
        }
        let Ok(mut stream) = builder.listen().await else { return };
        let (mut muxer, mut time) = (Muxer::default(), 0u32);
        loop {
            for unit in pictures() {
                for chunk in muxer.picture(&unit, time).chunks(7 * 188) {
                    if stream.send((Instant::now(), Bytes::copy_from_slice(chunk))).await.is_err() {
                        return;
                    }
                }
                time = time.wrapping_add(TICKS);
                tokio::time::sleep(FRAME).await; // allow-sleep: the fake camera's frame rate
            }
        }
    });
    Ok(format!("srt://{address}"))
}

/// A WebRTC peer that sends the clip once the other side has connected.
async fn peer(mut rtc: Rtc, socket: UdpSocket, local: SocketAddr) {
    let mut buffer = vec![0u8; 2048];
    let mut mid: Option<Mid> = None;
    let (mut connected, mut next, mut time, mut index) = (false, Instant::now(), 0u64, 0usize);
    let all = pictures();
    while rtc.is_alive() {
        let deadline = match rtc.poll_output() {
            Ok(Output::Timeout(at)) => at,
            Ok(Output::Transmit(t)) => {
                let _ = socket.send_to(&t.contents, t.destination).await;
                continue;
            }
            Ok(Output::Event(Event::MediaAdded(added))) => {
                mid = Some(added.mid);
                continue;
            }
            Ok(Output::Event(Event::Connected)) => {
                connected = true;
                next = Instant::now();
                continue;
            }
            Ok(Output::Event(_)) => continue,
            Err(_) => return,
        };
        if connected && Instant::now() >= next {
            let mut unit = all.get(index % all.len().max(1)).cloned().unwrap_or_default();
            // Whoever joins late starts at a keyframe, so each one carries its parameter sets.
            if unit.iter().any(|n| is(n, 5)) && !unit.iter().any(|n| is(n, 7)) {
                unit.splice(0..0, [sps(), pps()]);
            }
            if let Some(writer) = mid.and_then(|mid| rtc.writer(mid)) {
                let pt = writer.payload_params().find(|p| p.spec().codec == Codec::H264).map(str0m::format::PayloadParams::pt);
                if let Some(pt) = pt {
                    if writer.write(pt, Instant::now(), MediaTime::from_90khz(time), annexb(&unit)).is_err() {
                        return;
                    }
                }
            }
            time += u64::from(TICKS);
            index += 1;
            next += FRAME;
            continue;
        }
        let wake = if connected { deadline.min(next) } else { deadline };
        let input = match tokio::time::timeout_at(tokio::time::Instant::from_std(wake), socket.recv_from(&mut buffer)).await {
            Ok(Ok((n, source))) => {
                let Ok(contents) = buffer.get(..n).unwrap_or_default().try_into() else { continue };
                Input::Receive(Instant::now(), Receive { proto: Protocol::Udp, source, destination: local, contents })
            }
            Ok(Err(_)) => continue,
            Err(_) => Input::Timeout(Instant::now()),
        };
        if rtc.handle_input(input).is_err() {
            return;
        }
    }
}

async fn whep_call(mut socket: TcpStream, token: Option<&'static str>) -> Option<()> {
    let (head, body) = http_request(&mut socket).await?;
    if let Some(token) = token {
        if !head.to_ascii_lowercase().contains(&format!("authorization: bearer {token}")) {
            http_reply(&mut socket, "401 Unauthorized", "text/plain", "").await;
            return None;
        }
    }
    let udp = UdpSocket::bind(("127.0.0.1", 0)).await.ok()?;
    let local = udp.local_addr().ok()?;
    let mut rtc = RtcConfig::new().set_crypto_provider(Arc::new(str0m::crypto::from_feature_flags())).build(Instant::now());
    rtc.add_local_candidate(Candidate::host(local, "udp").ok()?);
    let answer = rtc.sdp_api().accept_offer(SdpOffer::from_sdp_string(&body).ok()?).ok()?;
    http_reply(&mut socket, "201 Created", "application/sdp", &answer.to_sdp_string()).await;
    Box::pin(peer(rtc, udp, local)).await;
    Some(())
}

/// A WHEP endpoint, asking for `token` as a bearer token when there is one. Its address.
pub async fn whep_camera(token: Option<&'static str>) -> std::io::Result<String> {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
    let url = format!("whep+http://{}/whep", listener.local_addr()?);
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            tokio::spawn(whep_call(socket, token));
        }
    });
    Ok(url)
}
