#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! The seam a module uses to bring phones in from outside (#277): the same socket, with that module's hooks. A remote phone is let in only when they say so,
//! is given no LiveKit token, may send longer messages and its own kinds, and every way it leaves is reported.

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::ws::WebSocketUpgrade;
use axum::extract::State;
use axum::routing::get;
use common::{with_live_fake, Fake, Rig};
use futures_util::{SinkExt, StreamExt};
use relay_core::future::BoxFuture;
use relay_core::remote::{IntercomCap, Phone, PhoneHooks, INTERCOM};
use serde_json::{json, Value};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;

const WAIT: Duration = Duration::from_secs(4);

#[derive(Default)]
struct Hooks {
    down: Mutex<bool>,
    refuse: Mutex<bool>,
    opened: Mutex<Vec<Phone>>,
    closed: Mutex<Vec<(Phone, &'static str)>>,
    changed: Mutex<Vec<Phone>>,
}

impl PhoneHooks for Hooks {
    fn unavailable(&self) -> Option<u16> {
        self.down.lock().unwrap().then_some(4503)
    }
    fn allow(&self, _phone: Phone) -> BoxFuture<'_, bool> {
        let yes = !*self.refuse.lock().unwrap();
        Box::pin(async move { yes })
    }
    fn opened(&self, phone: Phone) -> BoxFuture<'_, ()> {
        Box::pin(async move { self.opened.lock().unwrap().push(phone) })
    }
    fn closed(&self, phone: Phone, reason: &'static str) {
        self.closed.lock().unwrap().push((phone, reason));
    }
    fn changed(&self, phone: Phone) {
        self.changed.lock().unwrap().push(phone);
    }
    fn handle<'a>(&'a self, _phone: Phone, data: &'a Value) -> BoxFuture<'a, Option<Value>> {
        Box::pin(async move { data["type"].as_str().filter(|t| t.starts_with("cf.")).map(|_| json!({"type": "cf.ack"})) })
    }
    fn max_message(&self) -> usize {
        13_000
    }
}

struct Site {
    rig: Rig,
    _fake: Fake,
    addr: std::net::SocketAddr,
    hooks: Arc<Hooks>,
    ada: (i64, String),
}

impl Site {
    fn seam(&self) -> Arc<IntercomCap> {
        self.rig.host.using::<IntercomCap>(INTERCOM).expect("the intercom offers its seam")
    }
}

async fn upgrade(State((host, hooks)): State<(relay_core::Host, Arc<Hooks>)>, ws: WebSocketUpgrade) -> axum::response::Response {
    let cap = host.using::<IntercomCap>(INTERCOM).expect("seam");
    ws.on_upgrade(move |socket| cap.0.serve(socket, "203.0.113.5".to_owned(), hooks))
}

async fn site() -> Site {
    let (rig, fake) = with_live_fake().await;
    rig.channel("Main", "party", 4, &[(1, true, true, 1)]).await;
    let ada = rig.phone(1).await;
    let hooks = Arc::new(Hooks::default());
    let router = axum::Router::new().route("/remote", get(upgrade)).with_state((rig.host.clone(), Arc::clone(&hooks)));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await.ok() });
    Site { rig, _fake: fake, addr, hooks, ada }
}

async fn say(ws: &mut Ws, v: Value) {
    ws.send(Message::Text(v.to_string().into())).await.expect("send");
}

/// The next reply, or the close code.
async fn next(ws: &mut Ws) -> Result<Value, u16> {
    loop {
        match tokio::time::timeout(WAIT, ws.next()).await.expect("the socket said nothing in time") {
            None | Some(Err(_)) => return Err(1006),
            Some(Ok(Message::Text(t))) => return Ok(serde_json::from_str(t.as_str()).expect("json")),
            Some(Ok(Message::Close(frame))) => return Err(frame.map_or(1005, |f| u16::from(f.code))),
            Some(Ok(_)) => {}
        }
    }
}

async fn reply(ws: &mut Ws, kind: &str) -> Value {
    loop {
        let got = next(ws).await.expect("still open");
        if got["type"] == kind {
            return got;
        }
    }
}

async fn closed_with(ws: &mut Ws) -> u16 {
    loop {
        if let Err(code) = next(ws).await {
            return code;
        }
    }
}

async fn connect(site: &Site) -> Ws {
    let mut ws = tokio_tungstenite::connect_async(format!("ws://{}/remote", site.addr)).await.expect("upgrade").0;
    say(&mut ws, json!({"type": "hello", "credential": site.ada.1})).await;
    ws
}

/// What the hooks were told, once there are `n` of it.
async fn at_least<T: Clone>(told: &Mutex<Vec<T>>, n: usize) -> Vec<T> {
    let end = tokio::time::Instant::now() + WAIT;
    loop {
        let got = told.lock().unwrap().clone();
        if got.len() >= n {
            return got;
        }
        assert!(tokio::time::Instant::now() < end, "never told");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

async fn closes(hooks: &Hooks, n: usize) -> Vec<(Phone, &'static str)> {
    at_least(&hooks.closed, n).await
}

#[tokio::test]
async fn a_remote_phone_has_its_own_messages_longer_ones_and_no_token() {
    let s = site().await;
    let mut ws = connect(&s).await;
    reply(&mut ws, "welcome").await;
    say(&mut ws, json!({"type": "token", "channel": 1})).await;
    assert_eq!(reply(&mut ws, "error").await["text"], "Not available remotely.");
    say(&mut ws, json!({"type": "cf.open"})).await;
    reply(&mut ws, "cf.ack").await;
    say(&mut ws, json!({"type": "cf.renegotiate", "pad": "x".repeat(9000)})).await;
    reply(&mut ws, "cf.ack").await;
    say(&mut ws, json!({"type": "cf.renegotiate", "pad": "x".repeat(13_000)})).await;
    assert_eq!(reply(&mut ws, "error").await["text"], "Message too large.");
    let opened = s.hooks.opened.lock().unwrap().clone();
    assert_eq!((opened.len(), opened[0].user, opened[0].device), (1, 1, s.ada.0));
    assert_ne!(opened[0].conn, 0);
    let via: String = sqlx::query_scalar("select via from intercom_sessions order by id desc limit 1").fetch_one(&s.rig.pool).await.unwrap();
    assert_eq!(via, "remote");
    ws.close(None).await.ok();
    assert_eq!(closes(&s.hooks, 1).await[0].0, opened[0]);
}

#[tokio::test]
async fn the_hooks_say_who_comes_in_and_when_nobody_can() {
    let s = site().await;
    *s.hooks.down.lock().unwrap() = true;
    assert_eq!(closed_with(&mut connect(&s).await).await, 4503, "retry later, keep the sign-in");
    *s.hooks.down.lock().unwrap() = false;
    *s.hooks.refuse.lock().unwrap() = true;
    assert_eq!(closed_with(&mut connect(&s).await).await, 4401);
    assert!(s.hooks.opened.lock().unwrap().is_empty() && s.hooks.closed.lock().unwrap().is_empty());
}

#[tokio::test]
async fn hanging_up_through_the_seam_tells_the_phone_first_and_says_why() {
    let s = site().await;
    let mut ws = connect(&s).await;
    reply(&mut ws, "welcome").await;
    let seam = s.seam();
    seam.0.send(s.ada.0, &json!({"type": "link", "state": "lost"}));
    seam.0.hang_up(s.ada.0, 4503, "link_lost");
    assert_eq!(reply(&mut ws, "link").await["state"], "lost");
    assert_eq!(closed_with(&mut ws).await, 4503);
    assert_eq!(closes(&s.hooks, 1).await[0].1, "link_lost");
}

#[tokio::test]
async fn the_hooks_hear_of_every_change_to_what_the_phone_may_use() {
    let s = site().await;
    let mut ws = connect(&s).await;
    reply(&mut ws, "welcome").await;
    say(&mut ws, json!({"type": "choice", "channel": 1, "talk_selected": false, "listen_selected": false, "volume": 40})).await;
    assert_eq!(at_least(&s.hooks.changed, 1).await[0].user, 1);
    s.rig.host.announce(relay_module_intercom::CONFIG_CHANGED, "1");
    at_least(&s.hooks.changed, 2).await;
}

#[tokio::test]
async fn the_bridge_gets_a_hidden_listener_and_a_talker_under_the_phones_own_name() {
    let s = site().await;
    let seam = s.seam();
    let listener = seam.0.listener(1).await.expect("listener");
    let claims = |token: &str| -> Value {
        use base64::Engine as _;
        let body = token.split('.').nth(1).expect("a token");
        serde_json::from_slice(&base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(body).expect("base64")).expect("claims")
    };
    let heard = claims(&listener.token);
    assert_eq!((heard["sub"].clone(), heard["video"]["hidden"].clone(), heard["video"]["canPublish"].clone()), (json!("bridge-1"), json!(true), json!(false)));
    assert!(listener.url.starts_with("ws://127.0.0.1:"));
    let talker = seam.0.talker(1, 1, s.ada.0).await.expect("talker");
    assert_eq!(claims(&talker.token)["sub"], json!(relay_module_intercom::livekit::identity(1, s.ada.0)));
}
