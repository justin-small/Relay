//! The connection to Relay: dial out, say hello, answer calls, reconnect with a growing pause when it drops.

use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use tokio::sync::{mpsc, Semaphore};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::Message;

use crate::capability::Registry;
use crate::config::Config;
use crate::protocol::{FromHelper, ToHelper, MAX_FRAME};

/// The release tag's version when the release build sets it (RELAY_HELPER_VERSION), else the crate's.
pub const VERSION: &str = match option_env!("RELAY_HELPER_VERSION") {
    Some(v) => v,
    None => env!("CARGO_PKG_VERSION"),
};

pub fn os_name() -> String {
    std::env::consts::OS.to_string()
}

/// Calls from Relay worked on at once.
const MAX_CALLS: usize = 16;

fn ws_config() -> WebSocketConfig {
    WebSocketConfig::default().max_message_size(Some(MAX_FRAME)).max_frame_size(Some(MAX_FRAME))
}

fn endpoint(relay_url: &str) -> String {
    format!("{}/ws/helper", relay_url.trim_end_matches('/'))
}

/// Trade a pairing code for a token and keep it in `config`. Returns the saved config.
pub async fn pair(mut config: Config, code: &str) -> Result<Config, String> {
    let request = endpoint(&config.relay_url).into_client_request().map_err(|_| "That is not a Relay address.".to_string())?;
    let (mut ws, _) = tokio_tungstenite::connect_async_tls_with_config(request, Some(ws_config()), false, crate::tls::pinned_connector(&config.tls_pin))
        .await
        .map_err(|e| format!("Cannot reach Relay: {e}"))?;
    let name = if config.name.is_empty() { default_name() } else { config.name.clone() };
    let hello = FromHelper::Pair { code: code.trim().to_string(), name: name.clone(), os: os_name(), version: VERSION.to_string() };
    ws.send(Message::text(serde_json::to_string(&hello).map_err(|e| e.to_string())?)).await.map_err(|e| e.to_string())?;
    let reply = tokio::time::timeout(Duration::from_secs(15), ws.next()).await.map_err(|_| "Relay did not answer.".to_string())?;
    match reply {
        Some(Ok(Message::Text(t))) => match serde_json::from_str::<ToHelper>(&t) {
            Ok(ToHelper::Paired { helper_id, token }) => {
                config.helper_id = helper_id;
                config.token = token;
                config.name = name;
                Ok(config)
            }
            Ok(ToHelper::Refused { reason }) => Err(reason),
            _ => Err("Relay answered with something this helper does not understand.".to_string()),
        },
        _ => Err("Relay closed the connection.".to_string()),
    }
}

fn default_name() -> String {
    std::env::var("COMPUTERNAME").or_else(|_| std::env::var("HOSTNAME")).unwrap_or_else(|_| "Show computer".to_string())
}

/// How the helper notices a connection that went quiet without closing, as one does when the computer sleeps or
/// Wi-Fi drops: it pings every `ping_every`, and gives up the connection when nothing at all (a pong, a call, a
/// ping) has arrived for `dead_after`, so `run` dials again.
#[derive(Debug, Clone, Copy)]
pub struct Keepalive {
    pub ping_every: Duration,
    pub dead_after: Duration,
}

impl Default for Keepalive {
    fn default() -> Self {
        Keepalive { ping_every: Duration::from_secs(20), dead_after: Duration::from_secs(50) }
    }
}

/// One connection, start to finish. Ok(true) means Relay refused us (stop retrying); Ok(false) means it dropped.
pub async fn session(config: &Config, registry: &Registry) -> Result<bool, String> {
    session_with(config, registry, Keepalive::default()).await
}

pub async fn session_with(config: &Config, registry: &Registry, keep: Keepalive) -> Result<bool, String> {
    let request = endpoint(&config.relay_url).into_client_request().map_err(|_| "That is not a Relay address.".to_string())?;
    let (ws, _) = tokio_tungstenite::connect_async_tls_with_config(request, Some(ws_config()), false, crate::tls::pinned_connector(&config.tls_pin))
        .await
        .map_err(|e| format!("Cannot reach Relay: {e}"))?;
    let (mut sink, mut stream) = ws.split();
    let hello = FromHelper::Hello {
        helper_id: config.helper_id.clone(),
        name: config.name.clone(),
        os: os_name(),
        version: VERSION.to_string(),
        capabilities: registry.infos(),
    };
    // The token travels in the first frame, not the address: addresses end up in logs.
    let mut first = serde_json::to_value(&hello).map_err(|e| e.to_string())?;
    first["token"] = serde_json::Value::String(config.token.clone());
    sink.send(Message::text(first.to_string())).await.map_err(|e| e.to_string())?;

    let (tx, mut rx) = mpsc::channel::<FromHelper>(64);
    let writer = tokio::spawn(async move {
        let mut beat = tokio::time::interval(keep.ping_every);
        beat.tick().await;
        loop {
            tokio::select! {
                msg = rx.recv() => {
                    let Some(msg) = msg else { break };
                    let Ok(text) = serde_json::to_string(&msg) else { continue };
                    if sink.send(Message::text(text)).await.is_err() {
                        break;
                    }
                }
                _ = beat.tick() => {
                    if sink.send(Message::Ping(Vec::new().into())).await.is_err() {
                        break;
                    }
                }
            }
        }
    });
    let mut refused = false;
    let calls = Arc::new(Semaphore::new(MAX_CALLS));
    loop {
        // A read that waits longer than `dead_after` means the connection is dead even though nothing closed it.
        let Ok(next) = tokio::time::timeout(keep.dead_after, stream.next()).await else { break };
        let Some(frame) = next else { break };
        let Ok(frame) = frame else { break };
        let Message::Text(text) = frame else {
            if matches!(frame, Message::Close(_)) {
                break;
            }
            continue;
        };
        match serde_json::from_str::<ToHelper>(&text) {
            Ok(ToHelper::Call { id, cap, op, args }) => {
                // Answered at once rather than queued: waiting here would stop the pings being read.
                let Ok(slot) = Arc::clone(&calls).try_acquire_owned() else {
                    let _ = tx.try_send(FromHelper::err(id, "The helper is busy. Try again in a moment.".to_string()));
                    continue;
                };
                let (registry, tx) = (registry.clone(), tx.clone());
                tokio::spawn(async move {
                    let _slot = slot;
                    let answer = match registry.call(&cap, &op, args).await {
                        Ok(data) => FromHelper::ok(id, data),
                        Err(message) => FromHelper::err(id, message),
                    };
                    let _ = tx.send(answer).await;
                });
            }
            Ok(ToHelper::Ping) => {
                let _ = tx.send(FromHelper::Pong).await;
            }
            Ok(ToHelper::Refused { .. }) => {
                refused = true;
                break;
            }
            Ok(ToHelper::Welcome { .. } | ToHelper::Paired { .. }) | Err(_) => {}
        }
    }
    drop(tx);
    writer.abort();
    Ok(refused)
}

/// Stay connected until Relay refuses this helper: reconnect after 1 s, doubling to at most 30 s.
pub async fn run(config: Config, registry: Registry) -> Result<(), String> {
    let mut pause = Duration::from_secs(1);
    loop {
        match session(&config, &registry).await {
            Ok(true) => return Err("Relay refused this helper. Pair it again from Relay's admin page.".to_string()),
            Ok(false) => pause = Duration::from_secs(1),
            Err(_) => pause = (pause * 2).min(Duration::from_secs(30)),
        }
        tokio::time::sleep(pause).await;
    }
}

pub fn registry_for(config: &Config, opener: Arc<dyn crate::propresenter::Opener>) -> Registry {
    let mut r = Registry::new();
    let scratch = std::env::temp_dir().join("relay-helper");
    r.register(Arc::new(crate::propresenter::ProPresenter::new(config.propresenter.clone(), opener, scratch)));
    r
}
