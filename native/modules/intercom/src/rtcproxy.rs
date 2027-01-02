//! The `/intercom/rtc` WebSocket proxy (`rtcproxy.py`, #238): phones reach LiveKit through Relay's HTTPS origin, never directly.
//!
//! livekit-server listens on 127.0.0.1 only. A phone's LiveKit client opens `wss://<relay>/intercom/rtc?access_token=...` (the token Relay minted for one
//! `ch-<id>` room) and this relays frames to LiveKit's own `/rtc` signalling socket. The token is checked first (signature, expiry, a join for one of our
//! rooms, a phone that is connected to Relay right now), so nothing else on the LAN reaches LiveKit's signalling. Media does not pass through here.

use std::sync::Arc;
use std::time::Duration;

use axum::extract::ws::{CloseFrame, Message, WebSocket};
use futures_util::{SinkExt, StreamExt};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::Message as Up;
use tokio_tungstenite::WebSocketStream;

use crate::presence::{Presence, CODE_SIGNED_OUT, CODE_TRY_AGAIN, SEND_WAIT};
use crate::{jwt, livekit};

pub const PATH: &str = "/intercom/rtc";
pub const LEEWAY_S: i64 = 30;
pub const MAX_QUERY: usize = 4096;
pub const MAX_FRAME: usize = 1024 * 1024;
pub const UPSTREAM_WAIT: Duration = Duration::from_secs(5);

/// `(user id, device id)` when `token` is a live join token we signed for one `ch-<id>` room, else `None`. A token with no expiry, or an admin or
/// room-service token, is never accepted from a phone.
pub fn check_token(token: &str, key: &str, secret: &str, now: i64) -> Option<(i64, i64)> {
    let claims = jwt::claims(token, key, secret)?;
    if !claims["exp"].is_number() || !jwt::in_time(&claims, now, LEEWAY_S) {
        return None;
    }
    let room = claims["video"]["room"].as_str()?.strip_prefix("ch-")?;
    let ours = (1..=9).contains(&room.len()) && room.bytes().all(|b| b.is_ascii_digit());
    if claims["video"]["roomJoin"] != serde_json::json!(true) || !ours {
        return None;
    }
    livekit::who(claims["sub"].as_str()?)
}

/// The join token a phone sent: `access_token` in the query, else a bearer header.
pub fn token_from(query: &str, authorization: &str) -> String {
    let got = query.split('&').find_map(|p| p.strip_prefix("access_token=")).unwrap_or("");
    if !got.is_empty() {
        return got.to_owned();
    }
    authorization.get(..7).filter(|p| p.eq_ignore_ascii_case("bearer ")).map_or_default(|_| authorization[7..].trim().to_owned())
}

/// Open LiveKit's own signalling socket on this computer, the phone's query string passed through unchanged.
pub async fn connect(net: &relay_core::Net, port: u16, query: &str, bearer: Option<&str>) -> Option<WebSocketStream<impl AsyncRead + AsyncWrite + Unpin>> {
    let url = format!("ws://127.0.0.1:{port}/rtc{}{query}", if query.is_empty() { "" } else { "?" });
    let mut request = url.into_client_request().ok()?;
    // The panel supplies its join token in a header. Keep it out of the URL and forward only the
    // credential Relay validated, never arbitrary client headers.
    if let Some(token) = bearer {
        let mut value = axum::http::HeaderValue::from_str(&format!("Bearer {token}")).ok()?;
        value.set_sensitive(true);
        request.headers_mut().insert(axum::http::header::AUTHORIZATION, value);
    }
    let work = Box::pin(async {
        let stream = net.connect_tcp(livekit::TRAFFIC, "127.0.0.1", port, UPSTREAM_WAIT).await.ok()?;
        let config = WebSocketConfig::default().max_message_size(Some(MAX_FRAME)).max_frame_size(Some(MAX_FRAME));
        tokio_tungstenite::client_async_with_config(request, stream, Some(config)).await.ok().map(|(ws, _)| ws)
    });
    timeout(UPSTREAM_WAIT, work).await.ok().flatten()
}

fn closing(code: u16, reason: &'static str) -> Message {
    Message::Close(Some(CloseFrame { code, reason: reason.into() }))
}

/// Relay frames both ways until either end closes, or the phone is signed out.
pub async fn pump<S: AsyncRead + AsyncWrite + Unpin>(live: Arc<Presence>, device_id: i64, user_id: i64, mut phone: WebSocket, upstream: Option<WebSocketStream<S>>) {
    let Some(mut upstream) = upstream else {
        phone.send(closing(CODE_TRY_AGAIN, "try_again")).await.ok();
        return;
    };
    let mut cut = live.cut_signal(device_id);
    // Checked after subscribing, so a sign-out that landed during the upgrade is not missed.
    if live.user_of(device_id) != Some(user_id) {
        phone.send(closing(CODE_SIGNED_OUT, "signed_out")).await.ok();
        return;
    }
    loop {
        tokio::select! {
            got = phone.recv() => {
                let sent = match got {
                    Some(Ok(Message::Binary(b))) => timeout(SEND_WAIT, upstream.send(Up::Binary(b))).await.map(|r| r.is_ok()),
                    Some(Ok(Message::Text(t))) => timeout(SEND_WAIT, upstream.send(Up::text(t.as_str()))).await.map(|r| r.is_ok()),
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
                    _ => break,
                };
                if !matches!(sent, Ok(true)) {
                    break;
                }
            }
            got = upstream.next() => {
                let sent = match got {
                    Some(Ok(Up::Binary(b))) => timeout(SEND_WAIT, phone.send(Message::Binary(b))).await.map(|r| r.is_ok()),
                    Some(Ok(Up::Text(t))) => timeout(SEND_WAIT, phone.send(Message::Text(t.as_str().into()))).await.map(|r| r.is_ok()),
                    Some(Ok(Up::Ping(_) | Up::Pong(_) | Up::Frame(_))) => continue,
                    _ => break,
                };
                if !matches!(sent, Ok(true)) {
                    break;
                }
            }
            _ = cut.recv() => {
                timeout(SEND_WAIT, phone.send(closing(CODE_SIGNED_OUT, "signed_out"))).await.ok();
                break;
            }
        }
    }
    timeout(SEND_WAIT, upstream.close(None)).await.ok();
    timeout(SEND_WAIT, phone.send(Message::Close(None))).await.ok();
}
