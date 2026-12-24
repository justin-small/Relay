//! The connection to Relay: dial out, say hello, answer calls, reconnect with a growing pause when it drops, and start
//! over when the settings file changes, so pairing again needs no restart.

use std::io::Write;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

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

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// How long the address it was paired with gets when there are others to try.
const FIRST_TIMEOUT: Duration = Duration::from_secs(5);
/// The other addresses kept and tried.
const MAX_OTHERS: usize = 8;
const SEND_TIMEOUT: Duration = Duration::from_secs(10);
/// A connection that lasted this long was a working one: the next pause is a second again.
const HEALTHY: Duration = Duration::from_secs(10);
const LONGEST_PAUSE: Duration = Duration::from_secs(30);

type Socket = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// Dial Relay's helper socket where it was paired, then at the other addresses Relay named, all at once.
async fn dial(config: &Config) -> Result<Socket, String> {
    let others = other_urls(config);
    if others.is_empty() {
        return dial_at(config, &config.relay_url, CONNECT_TIMEOUT).await;
    }
    match dial_at(config, &config.relay_url, FIRST_TIMEOUT).await {
        Ok(ws) => Ok(ws),
        Err(why) => {
            let tries = others.iter().map(|url| Box::pin(dial_at(config, url, CONNECT_TIMEOUT)));
            futures_util::future::select_ok(tries).await.map(|(ws, _)| ws).map_err(|_| why)
        }
    }
}

/// Only for a pinned Relay: the pin and its key vouch for whoever answers there, before the token is sent.
fn other_urls(config: &Config) -> Vec<String> {
    if config.tls_pin.is_empty() || !config.relay_url.starts_with("wss://") {
        return Vec::new();
    }
    clean_addresses(&config.others).iter().map(|a| format!("wss://{a}")).collect()
}

/// The ones that are an IP address and a port, sorted, each once.
pub fn clean_addresses(raw: &[String]) -> Vec<String> {
    let read = raw.iter().take(4 * MAX_OTHERS).filter_map(|a| a.parse::<std::net::SocketAddr>().ok()).filter(|a| a.port() != 0 && !a.ip().is_unspecified());
    let once: std::collections::BTreeSet<_> = read.collect();
    once.iter().take(MAX_OTHERS).map(ToString::to_string).collect()
}

async fn dial_at(config: &Config, url: &str, within: Duration) -> Result<Socket, String> {
    let request = endpoint(url).into_client_request().map_err(|_| "That is not a Relay address.".to_string())?;
    let connector = crate::tls::pinned_connector(&config.tls_pin, &config.tls_key).map_err(|_| "The pinned certificate could not be set up.".to_string())?;
    let connecting = tokio_tungstenite::connect_async_tls_with_config(request, Some(ws_config()), false, connector);
    match tokio::time::timeout(within, connecting).await {
        Ok(Ok((ws, _))) => Ok(ws),
        Ok(Err(e)) => Err(format!("Cannot reach Relay: {e}")),
        Err(_) => Err("Cannot reach Relay: it did not answer in time.".to_string()),
    }
}

/// Send one message, giving up on a connection that no longer takes them.
async fn send<S>(sink: &mut S, message: Message) -> Result<(), String>
where
    S: futures_util::Sink<Message> + Unpin,
    S::Error: std::fmt::Display,
{
    match tokio::time::timeout(SEND_TIMEOUT, sink.send(message)).await {
        Ok(sent) => sent.map_err(|e| e.to_string()),
        Err(_) => Err("Relay stopped taking messages.".to_string()),
    }
}

fn ws_config() -> WebSocketConfig {
    WebSocketConfig::default().max_message_size(Some(MAX_FRAME)).max_frame_size(Some(MAX_FRAME))
}

fn endpoint(relay_url: &str) -> String {
    format!("{}/ws/helper", relay_url.trim_end_matches('/'))
}

/// Trade a pairing code for a token and keep it in `config`. Returns the saved config.
pub async fn pair(mut config: Config, code: &str) -> Result<Config, String> {
    // They belonged to whichever Relay this computer was paired with before.
    config.tls_key.clear();
    config.others.clear();
    let mut ws = dial(&config).await?;
    let name = if config.name.is_empty() { default_name() } else { config.name.clone() };
    let hello = FromHelper::Pair { code: code.trim().to_string(), name: name.clone(), os: os_name(), version: VERSION.to_string() };
    send(&mut ws, Message::text(serde_json::to_string(&hello).map_err(|e| e.to_string())?)).await?;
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

/// The computer's own name: Windows sets a variable; a Mac keeps it in its settings and exports nothing.
fn default_name() -> String {
    let ask = |program: &str, args: &[&str]| {
        let out = crate::child::hidden(program).args(args).output().ok().filter(|o| o.status.success())?;
        Some(String::from_utf8_lossy(&out.stdout).trim().to_string()).filter(|n| !n.is_empty())
    };
    std::env::var("COMPUTERNAME")
        .ok()
        .or_else(|| if cfg!(target_os = "macos") { ask("scutil", &["--get", "ComputerName"]) } else { None })
        .or_else(|| ask("hostname", &[]))
        .unwrap_or_else(|| "Show computer".to_string())
}

/// A line for the log. Never panics: a background helper on Windows has let go of its console.
fn log(line: &str) {
    let _ = writeln!(std::io::stderr(), "{line}");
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
    session_at(config, registry, keep, None).await
}

/// A [`session_with`] that keeps what Relay tells it in the settings file.
async fn session_at(config: &Config, registry: &Registry, keep: Keepalive, settings: Option<&Path>) -> Result<bool, String> {
    let ws = dial(config).await?;
    let (mut sink, stream) = ws.split();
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
    send(&mut sink, Message::text(first.to_string())).await?;
    Ok(converse_with(sink, stream, registry, keep, |told| learn(config, settings, &told)).await)
}

/// What Relay says of itself over a connection.
enum Told {
    /// The key behind its certificate.
    Key(String),
    /// Where else it may answer.
    Addresses(Vec<String>),
}

/// Remember what a Relay the pin vouched for says of itself. A new key changes the settings, so `serve` connects again with it;
/// other addresses are for the next time it has to dial.
fn learn(config: &Config, settings: Option<&Path>, told: &Told) {
    let Some(path) = settings.filter(|_| !config.tls_pin.is_empty()) else { return };
    // Read again, so that nothing changed meanwhile is written over.
    let Ok(mut now) = Config::load(path) else { return };
    if now.tls_pin != config.tls_pin || now.token != config.token {
        return;
    }
    let before = now.clone();
    match told {
        Told::Key(key) if now.tls_key.is_empty() => {
            let Ok(key) = crate::tls::clean_pin(key) else { return };
            now.tls_key = key;
        }
        Told::Key(_) => {}
        Told::Addresses(all) => {
            let others = clean_addresses(all);
            // None that can be used says nothing about the ones it has.
            if !others.is_empty() {
                now.others = others;
            }
        }
    }
    if now != before {
        if let Err(e) = now.save(path) {
            log(&e);
        }
    }
}

/// The connection after the `hello`: answer calls and ping until either half ends. True means Relay refused us.
pub async fn converse<Si, St>(sink: Si, stream: St, registry: &Registry, keep: Keepalive) -> bool
where
    Si: futures_util::Sink<Message> + Unpin + Send + 'static,
    Si::Error: std::fmt::Display,
    St: futures_util::Stream<Item = Result<Message, tokio_tungstenite::tungstenite::Error>> + Unpin,
{
    converse_with(sink, stream, registry, keep, |_| {}).await
}

/// `told` gets what Relay says of itself.
async fn converse_with<Si, St>(mut sink: Si, mut stream: St, registry: &Registry, keep: Keepalive, told: impl Fn(Told)) -> bool
where
    Si: futures_util::Sink<Message> + Unpin + Send + 'static,
    Si::Error: std::fmt::Display,
    St: futures_util::Stream<Item = Result<Message, tokio_tungstenite::tungstenite::Error>> + Unpin,
{
    let (tx, mut rx) = mpsc::channel::<FromHelper>(64);
    let mut writer = tokio::spawn(async move {
        let mut beat = tokio::time::interval(keep.ping_every);
        beat.tick().await;
        loop {
            tokio::select! {
                msg = rx.recv() => {
                    let Some(msg) = msg else { break };
                    let Ok(text) = serde_json::to_string(&msg) else { continue };
                    if send(&mut sink, Message::text(text)).await.is_err() {
                        break;
                    }
                }
                _ = beat.tick() => {
                    if send(&mut sink, Message::Ping(Vec::new().into())).await.is_err() {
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
        // A writer that has ended means no call can be answered any more, however much still arrives.
        let next = tokio::select! {
            _ = &mut writer => break,
            next = tokio::time::timeout(keep.dead_after, stream.next()) => next,
        };
        let Ok(next) = next else { break };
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
            Ok(ToHelper::Welcome { key_pin, .. }) => {
                log("Connected to Relay.");
                told(Told::Key(key_pin));
            }
            Ok(ToHelper::Addresses { addresses }) => told(Told::Addresses(addresses)),
            Ok(ToHelper::Paired { .. }) | Err(_) => {}
        }
    }
    drop(tx);
    writer.abort();
    refused
}

/// How long a helper that was refused waits before it asks again.
const AFTER_REFUSAL: Duration = Duration::from_secs(300);

/// The pause to take after a connection that lasted `up`, when `pause` was next, and the one after it.
pub fn pauses(pause: Duration, up: Duration) -> (Duration, Duration) {
    let now = if up >= HEALTHY { Duration::from_secs(1) } else { pause };
    (now, (now * 2).min(LONGEST_PAUSE))
}

/// Stay connected until Relay refuses this helper: reconnect after 1 s, doubling to at most 30 s, and start over only
/// after a connection that stayed up, so one Relay closes at once is not retried every second.
pub async fn run(config: Config, registry: Registry) -> Result<(), String> {
    run_at(config, registry, None).await
}

async fn run_at(mut config: Config, registry: Registry, settings: Option<&Path>) -> Result<(), String> {
    let mut pause = Duration::from_secs(1);
    let mut said = String::new();
    loop {
        // Learned over the last connection.
        if let Some(now) = settings.and_then(|path| Config::load(path).ok()) {
            config.others = now.others;
        }
        let began = Instant::now();
        let why = match session_at(&config, &registry, Keepalive::default(), settings).await {
            Ok(true) => return Err("Relay refused this helper. Pair it again from Relay's admin page.".to_string()),
            Ok(false) => "Lost the connection to Relay.".to_string(),
            Err(e) => e,
        };
        // Said once, not at every retry, so a Relay that is off for a night does not fill the log.
        if why != said || began.elapsed() >= HEALTHY {
            log(&format!("{why} Trying again."));
            said = why;
        }
        let (now, next) = pauses(pause, began.elapsed());
        pause = next;
        // Up to a fifth more, so that many helpers do not come back in step.
        let spread = u32::from(uuid::Uuid::new_v4().as_bytes()[0]);
        tokio::time::sleep(now + now * spread / 1280).await;
    }
}

/// Return once the settings file reads as something other than `current`. A file caught half written is not a change, nor are
/// other addresses for Relay: a connection that works is not dropped for them.
async fn changed(path: &Path, current: &Config, every: Duration) {
    loop {
        tokio::time::sleep(every).await;
        if Config::load(path).is_ok_and(|c| Config { others: current.others.clone(), ..c } != *current) {
            return;
        }
    }
}

/// `relay-helper run`: stay connected with what the settings file says now, and start over when it changes (paired,
/// paired again, a new port or project folder). `waiting` is the helper started at login: it outlives not being paired
/// yet and being refused, where one run by hand says so and stops.
pub async fn serve(path: &Path, waiting: bool, every: Duration, registry: impl Fn(&Config) -> Registry) -> Result<(), String> {
    loop {
        let config = Config::load(path)?;
        if config.token.is_empty() || config.relay_url.is_empty() {
            if !waiting {
                return Err("Pair this computer first: relay-helper pair <relay address> <code>".to_string());
            }
            log("Not paired yet. Waiting: run relay-helper pair <relay address> <code>");
            changed(path, &config, every).await;
            continue;
        }
        tokio::select! {
            ended = run_at(config.clone(), registry(&config), Some(path)) => {
                let Err(why) = ended else { return ended };
                if !waiting {
                    return Err(why);
                }
                log(&why);
                // Asked again now and then: a refusal can be Relay's passing trouble.
                tokio::select! {
                    () = changed(path, &config, every) => {}
                    () = tokio::time::sleep(AFTER_REFUSAL) => {}
                }
            }
            () = changed(path, &config, every) => log("The settings changed. Connecting again."),
        }
    }
}

pub fn registry_for(config: &Config, opener: Arc<dyn crate::propresenter::Opener>) -> Registry {
    let mut r = Registry::new();
    let scratch = std::env::temp_dir().join("relay-helper");
    r.register(Arc::new(crate::propresenter::ProPresenter::new(config.propresenter.clone(), opener, scratch)));
    // Offered only once a folder is chosen, so Relay picks a computer that records.
    if !config.reaper.projects.is_empty() {
        r.register(Arc::new(crate::reaper::Reaper::new(config.reaper.clone(), Arc::new(crate::reaper::SystemLauncher))));
    }
    // Offered only on the computer the operator said runs Live.
    if config.ableton.enabled {
        r.register(Arc::new(crate::ableton::Ableton::new(config.ableton.clone(), Arc::new(crate::ableton::SystemLive))));
    }
    // Offered only on the computer the operator said plays the music.
    if config.music.enabled && cfg!(target_os = "macos") {
        r.register(Arc::new(crate::music::Music::new(Arc::new(crate::music::Osascript))));
    }
    r
}
