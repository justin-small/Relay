#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! The phone socket over a real TCP connection to the module's router, with a stand-in LiveKit behind it: signing in, the messages a phone sends, talk
//! leases reaching other phones and the media server, and every way a socket ends.

mod common;

use std::time::Duration;

use axum::http::Method;
use common::{with_live_fake, Fake, Rig};
use futures_util::{SinkExt, StreamExt};
use relay_core::Module;
use relay_module_intercom::livekit::{identity, room_name};
use relay_module_intercom::Intercom;
use serde_json::{json, Value};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;

const WAIT: Duration = Duration::from_secs(4);

/// What came next on a socket.
#[derive(Debug)]
enum Got {
    Json(Value),
    Closed(u16),
    Gone,
}

struct Site {
    rig: Rig,
    fake: Fake,
    addr: std::net::SocketAddr,
    main: i64,
    room: String,
    ada: (i64, String),
    ben: (i64, String),
}

/// Channel "Main" (one at a time would hide a second talker, so a party line of 4): Ada talks, Ben listens; each has a phone.
async fn site() -> Site {
    let (rig, fake) = with_live_fake().await;
    let main = rig.channel("Main", "party", 4, &[(1, true, true, 1), (2, false, true, 5)]).await;
    let ada = rig.phone(1).await;
    let ben = rig.phone(2).await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let router = rig.module.routes();
    tokio::spawn(async move { axum::serve(listener, router).await.ok() });
    Site { rig, fake, addr, main, room: room_name(main), ada, ben }
}

impl Site {
    async fn connect(&self) -> Ws {
        tokio_tungstenite::connect_async(format!("ws://{}/intercom/ws", self.addr)).await.expect("upgrade").0
    }

    /// A socket from a browser signed in to Relay as `user` in `session`, which has said hello with this credential.
    async fn browser(&self, user: i64, session: &str, credential: &str) -> Ws {
        let mut request = format!("ws://{}/intercom/ws", self.addr).into_client_request().expect("request");
        request.headers_mut().insert("x-user", user.to_string().parse().unwrap());
        request.headers_mut().insert("x-session", session.parse().unwrap());
        let mut ws = tokio_tungstenite::connect_async(request).await.expect("upgrade").0;
        say(&mut ws, json!({"type": "hello", "credential": credential})).await;
        ws
    }

    /// A socket that has said hello with this credential and read its welcome.
    async fn phone(&self, who: &(i64, String)) -> (Ws, Value) {
        let mut ws = self.connect().await;
        say(&mut ws, json!({"type": "hello", "credential": who.1})).await;
        let welcome = match next(&mut ws).await {
            Got::Json(v) => v,
            other => panic!("expected a welcome, got {other:?}"),
        };
        assert_eq!(welcome["type"], "welcome", "{welcome}");
        (ws, welcome)
    }

    /// The module's rooms see this phone join, with the track it publishes (muted).
    fn joined(&self, user: i64, device: i64, publish: bool) {
        self.fake.join(&self.room, &identity(user, device), true, publish);
    }
}

async fn say(ws: &mut Ws, v: Value) {
    ws.send(Message::Text(v.to_string().into())).await.expect("send");
}

async fn next(ws: &mut Ws) -> Got {
    loop {
        match tokio::time::timeout(WAIT, ws.next()).await.expect("the socket said nothing in time") {
            None | Some(Err(_)) => return Got::Gone,
            Some(Ok(Message::Text(t))) => return Got::Json(serde_json::from_str(t.as_str()).expect("json")),
            Some(Ok(Message::Close(frame))) => return Got::Closed(frame.map_or(1005, |f| u16::from(f.code))),
            Some(Ok(_)) => {}
        }
    }
}

/// The next message of a type, skipping others. A close is returned as `Err`.
async fn until(ws: &mut Ws, kind: &str) -> Result<Value, Got> {
    loop {
        match next(ws).await {
            Got::Json(v) if v["type"] == kind => return Ok(v),
            Got::Json(_) => {}
            other => return Err(other),
        }
    }
}

async fn closed_with(ws: &mut Ws) -> u16 {
    loop {
        match next(ws).await {
            Got::Closed(code) => return code,
            Got::Gone => return 1006,
            Got::Json(_) => {}
        }
    }
}

/// Poll until `f` is true (or fail after the harness's few seconds).
async fn eventually(what: &str, mut f: impl FnMut() -> bool) {
    let end = tokio::time::Instant::now() + WAIT;
    while !f() {
        assert!(tokio::time::Instant::now() < end, "never happened: {what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn a_phone_signs_in_is_welcomed_and_answers_a_ping() {
    let s = site().await;
    let (mut ws, welcome) = s.phone(&s.ada).await;
    assert_eq!((welcome["device"]["id"].clone(), welcome["user"]["name"].clone(), welcome["rtc_path"].clone()), (json!(s.ada.0), json!("Ada Admin"), json!("/intercom/rtc")));
    assert_eq!(welcome["channels"].as_array().unwrap().len(), 1);
    assert_eq!(welcome["channels"][0]["id"], s.main);
    assert!(welcome["activity"][s.main.to_string()]["talkers"].as_array().unwrap().is_empty());
    assert!(welcome.get("credential").is_none(), "no new credential until one is due");
    say(&mut ws, json!({"type": "ping"})).await;
    assert_eq!(until(&mut ws, "pong").await.unwrap()["type"], "pong");
    let (_, mine) = s.rig.call(Method::GET, "/intercom/api/my-phones", Some(("1", common::MEMBER)), None).await;
    assert_eq!(mine["phones"][0]["status"], "On intercom");
    let sessions: i64 = sqlx::query_scalar("select count(*) from intercom_sessions where ended_at is null").fetch_one(&s.rig.pool).await.unwrap();
    assert_eq!(sessions, 1, "a session is open while the phone is on");
    ws.close(None).await.ok();
    eventually("the session closes", || true).await;
    let end = tokio::time::Instant::now() + WAIT;
    loop {
        let open: i64 = sqlx::query_scalar("select count(*) from intercom_sessions where ended_at is null").fetch_one(&s.rig.pool).await.unwrap();
        if open == 0 {
            break;
        }
        assert!(tokio::time::Instant::now() < end, "the session never closed");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn a_bad_first_message_is_turned_away_and_a_flood_of_them_is_slowed() {
    let s = site().await;
    for first in [json!({"type": "hello", "credential": "nope"}), json!({"type": "hello"}), json!({"type": "ping"}), json!([1, 2])] {
        let mut ws = s.connect().await;
        say(&mut ws, first).await;
        assert_eq!(closed_with(&mut ws).await, 4401);
    }
    let mut ws = s.connect().await;
    ws.send(Message::Text("not json".into())).await.unwrap();
    assert_eq!(closed_with(&mut ws).await, 4401);
    for _ in 0..5 {
        let mut ws = s.connect().await;
        say(&mut ws, json!({"type": "hello", "credential": "nope"})).await;
        assert_eq!(closed_with(&mut ws).await, 4401);
    }
    let mut ws = s.connect().await;
    assert_eq!(closed_with(&mut ws).await, 4429, "ten bad ones from one address in a minute: the next is turned away before it speaks");
    // A good phone from another address is unaffected; here all share one, so the limit still holds for it too.
    let mut ws = s.connect().await;
    say(&mut ws, json!({"type": "hello", "credential": s.ada.1})).await;
    assert_eq!(closed_with(&mut ws).await, 4429);
}

#[tokio::test]
async fn too_large_and_unknown_messages_do_not_end_the_socket() {
    let s = site().await;
    let (mut ws, _) = s.phone(&s.ada).await;
    say(&mut ws, json!({"type": "ping", "pad": "x".repeat(5000)})).await;
    let got = until(&mut ws, "error").await.unwrap();
    assert_eq!(got["text"], "Message too large.");
    ws.send(Message::Text("not json".into())).await.unwrap();
    ws.send(Message::Text("[1]".into())).await.unwrap();
    say(&mut ws, json!({"type": "who knows"})).await;
    say(&mut ws, json!({"type": "stats", "data": {"rtt": 12}})).await;
    say(&mut ws, json!({"type": "ping"})).await;
    assert!(until(&mut ws, "pong").await.is_ok(), "still on");
}

#[tokio::test]
async fn choosing_talk_arms_the_phone_in_the_media_server() {
    let s = site().await;
    let (mut ws, _) = s.phone(&s.ada).await;
    s.joined(1, s.ada.0, false);
    say(&mut ws, json!({"type": "choice", "channel": s.main, "talk_selected": true, "listen_selected": true, "volume": 80})).await;
    eventually("armed", || s.fake.participant(&s.room, &identity(1, s.ada.0)).is_some_and(|p| p.can_publish)).await;
    say(&mut ws, json!({"type": "choice", "channel": s.main, "talk_selected": false, "listen_selected": true})).await;
    eventually("disarmed", || s.fake.participant(&s.room, &identity(1, s.ada.0)).is_some_and(|p| !p.can_publish)).await;
    say(&mut ws, json!({"type": "choice", "channel": s.main + 40, "talk_selected": true})).await;
    assert_eq!(until(&mut ws, "error").await.unwrap(), json!({"type": "error", "for": "choice", "text": "You are not on that channel."}));
    say(&mut ws, json!({"type": "choice", "channel": s.main, "talk_selected": true, "volume": 400})).await;
    assert_eq!(until(&mut ws, "error").await.unwrap()["text"], "Volume is a whole number from 0 to 100.");
    let saved: i64 = sqlx::query_scalar("select volume from intercom_user_choices where user_id = 1").fetch_one(&s.rig.pool).await.unwrap();
    assert_eq!(saved, 100, "a refused choice changes nothing (the last good one had no volume, so the default)");
}

#[tokio::test]
async fn a_phone_is_given_a_token_for_its_channel_only_and_not_too_many() {
    let s = site().await;
    let (mut ws, _) = s.phone(&s.ben).await;
    say(&mut ws, json!({"type": "token", "channel": s.main})).await;
    let got = until(&mut ws, "token").await.unwrap();
    assert_eq!((got["room"].clone(), got["expires_in"].clone()), (json!(s.room), json!(300)));
    assert_eq!(got["token"].as_str().unwrap().split('.').count(), 3);
    say(&mut ws, json!({"type": "token", "channel": s.main + 9})).await;
    assert_eq!(until(&mut ws, "error").await.unwrap(), json!({"type": "error", "for": "token", "channel": s.main + 9, "text": "You are not on that channel."}));
    for _ in 0..28 {
        say(&mut ws, json!({"type": "token", "channel": s.main})).await;
    }
    say(&mut ws, json!({"type": "token", "channel": s.main})).await;
    let slow = loop {
        match until(&mut ws, "error").await {
            Ok(e) if e["text"] == "Too many requests. Wait a moment." => break e,
            Ok(_) => {}
            Err(other) => panic!("closed before the limit message: {other:?}"),
        }
    };
    assert_eq!(slow["text"], "Too many requests. Wait a moment.");
    assert_eq!(closed_with(&mut ws).await, 4429);
    // The count follows the phone to its next socket.
    let (mut again, _) = s.phone(&s.ben).await;
    say(&mut again, json!({"type": "token", "channel": s.main})).await;
    assert!(until(&mut again, "error").await.is_ok());
    assert_eq!(closed_with(&mut again).await, 4429);
}

#[tokio::test]
async fn a_talk_lease_unmutes_the_track_and_tells_the_listeners_and_its_end_undoes_it() {
    let s = site().await;
    let (mut ada, _) = s.phone(&s.ada).await;
    let (mut ben, _) = s.phone(&s.ben).await;
    s.joined(1, s.ada.0, false);
    say(&mut ada, json!({"type": "choice", "channel": s.main, "talk_selected": true, "listen_selected": true})).await;
    eventually("armed", || s.fake.participant(&s.room, &identity(1, s.ada.0)).is_some_and(|p| p.can_publish)).await;
    s.fake.publish(&s.room, &identity(1, s.ada.0), "TR_ADA", true);

    say(&mut ada, json!({"type": "talk.request", "channels": [s.main], "seq": 7, "latched": false})).await;
    assert_eq!(until(&mut ada, "talk.granted").await.unwrap(), json!({"type": "talk.granted", "channel": s.main, "seq": 7}));
    eventually("unmuted", || s.fake.muted(&s.room, &identity(1, s.ada.0), "TR_ADA") == Some(false)).await;
    let seen = until(&mut ben, "activity").await.unwrap();
    assert_eq!((seen["channel"].clone(), seen["talkers"].clone(), seen["waiting"].clone()), (json!(s.main), json!([{"user_id": 1, "name": "Ada Admin"}]), json!(0)));
    assert_eq!(seen["listening"], 2, "both are on and hearing");

    say(&mut ada, json!({"type": "talk.beat"})).await;
    say(&mut ada, json!({"type": "talk.release", "channels": [s.main]})).await;
    let over = until(&mut ben, "activity").await.unwrap();
    assert_eq!(over["talkers"], json!([]));
    eventually("muted again", || s.fake.muted(&s.room, &identity(1, s.ada.0), "TR_ADA") == Some(true)).await;
}

#[tokio::test]
async fn a_phone_is_told_when_the_room_service_will_not_open_its_microphone() {
    let s = site().await;
    let (mut ada, _) = s.phone(&s.ada).await;
    s.joined(1, s.ada.0, true);
    s.fake.publish(&s.room, &identity(1, s.ada.0), "TR_ADA", true);
    s.fake.set_broken(true);
    say(&mut ada, json!({"type": "talk.request", "channels": [s.main], "seq": 1})).await;
    assert_eq!(until(&mut ada, "talk.released").await.unwrap(), json!({"type": "talk.released", "channel": s.main, "reason": "no_audio"}));
    s.fake.set_broken(false);
}

#[tokio::test]
async fn clearing_talk_on_a_channel_lets_go_of_it() {
    let s = site().await;
    let (mut ada, _) = s.phone(&s.ada).await;
    s.joined(1, s.ada.0, true);
    say(&mut ada, json!({"type": "talk.request", "channels": [s.main], "seq": 1})).await;
    assert!(until(&mut ada, "talk.granted").await.is_ok());
    say(&mut ada, json!({"type": "choice", "channel": s.main, "talk_selected": false, "listen_selected": true})).await;
    assert_eq!(until(&mut ada, "talk.released").await.unwrap()["reason"], "not_selected");
}

#[tokio::test]
async fn a_listener_who_asks_to_talk_is_refused() {
    let s = site().await;
    let (mut ben, _) = s.phone(&s.ben).await;
    say(&mut ben, json!({"type": "talk.request", "channels": [s.main], "seq": 1})).await;
    assert_eq!(until(&mut ben, "talk.denied").await.unwrap(), json!({"type": "talk.denied", "channel": s.main, "reason": "not_allowed", "seq": 1}));
}

#[tokio::test]
async fn a_phone_that_drops_lets_go_of_the_lease_and_the_room_is_muted() {
    let s = site().await;
    let (mut ada, _) = s.phone(&s.ada).await;
    let (mut ben, _) = s.phone(&s.ben).await;
    s.joined(1, s.ada.0, true);
    s.fake.publish(&s.room, &identity(1, s.ada.0), "TR_ADA", true);
    say(&mut ada, json!({"type": "talk.request", "channels": [s.main], "seq": 1})).await;
    assert!(until(&mut ada, "talk.granted").await.is_ok());
    assert_eq!(until(&mut ben, "activity").await.unwrap()["talkers"].as_array().unwrap().len(), 1);
    drop(ada);
    let over = until(&mut ben, "activity").await.unwrap();
    assert_eq!(over["talkers"], json!([]));
    eventually("muted", || s.fake.muted(&s.room, &identity(1, s.ada.0), "TR_ADA") == Some(true)).await;
}

#[tokio::test]
async fn signing_a_phone_out_hangs_up_on_it_and_takes_it_out_of_the_room() {
    let s = site().await;
    let (mut ws, _) = s.phone(&s.ada).await;
    s.joined(1, s.ada.0, false);
    let (code, _) = s.rig.call(Method::DELETE, &format!("/intercom/api/my-phones/{}", s.ada.0), Some(("1", common::MEMBER)), None).await;
    assert_eq!(code, 200);
    assert_eq!(closed_with(&mut ws).await, 4403);
    eventually("out of the room", || s.fake.participant(&s.room, &identity(1, s.ada.0)).is_none()).await;
    let mut again = s.connect().await;
    say(&mut again, json!({"type": "hello", "credential": s.ada.1})).await;
    assert_eq!(closed_with(&mut again).await, 4403, "dead, and the phone is told it was signed out so it does not sign itself in again");
}

#[tokio::test]
async fn an_account_signed_out_everywhere_is_taken_out_of_the_room_too() {
    let s = site().await;
    let (mut ws, _) = s.phone(&s.ada).await;
    s.joined(1, s.ada.0, false);
    s.rig.host.announce(relay_core::caps::USER_SIGNED_OUT, "1");
    assert_eq!(closed_with(&mut ws).await, 4403);
    eventually("out of the room", || s.fake.participant(&s.room, &identity(1, s.ada.0)).is_none()).await;
}

#[tokio::test]
async fn an_account_that_lost_the_permission_is_hung_up_on_and_not_let_back() {
    let s = site().await;
    let (mut ws, _) = s.phone(&s.ada).await;
    s.rig.barred.lock().unwrap().insert(1);
    // Seen on the watchdog's next pass, which may be a few seconds off.
    let code = tokio::time::timeout(Duration::from_secs(12), async {
        loop {
            match ws.next().await {
                Some(Ok(Message::Close(frame))) => break frame.map_or(1005, |f| u16::from(f.code)),
                Some(Ok(_)) => {}
                _ => break 1006,
            }
        }
    })
    .await
    .expect("hung up");
    assert_eq!(code, 4403);
    let mut again = s.connect().await;
    say(&mut again, json!({"type": "hello", "credential": s.ada.1})).await;
    assert_eq!(closed_with(&mut again).await, 4403);
}

#[tokio::test]
async fn a_failed_read_of_the_channels_never_tells_a_phone_it_has_none() {
    let s = site().await;
    let (mut ws, _) = s.phone(&s.ada).await;
    sqlx::query("alter table intercom_user_choices rename to intercom_unreadable").execute(&s.rig.pool).await.unwrap();

    let (code, _) = s.rig.admin(Method::PUT, "/api/admin/intercom/production", Some(json!({"label": "Sunday"}))).await;
    assert_eq!(code, 200);
    say(&mut ws, json!({"type": "ping"})).await;
    loop {
        match next(&mut ws).await {
            Got::Json(v) if v["type"] == "pong" => break,
            Got::Json(v) => assert_ne!(v["type"], "config", "{v}"),
            other => panic!("closed: {other:?}"),
        }
    }
    let mut new = s.connect().await;
    say(&mut new, json!({"type": "hello", "credential": s.ben.1})).await;
    assert_eq!(closed_with(&mut new).await, 1013, "try again, not a welcome with nothing in it");
}

#[tokio::test]
async fn a_session_left_open_by_a_crash_is_closed_at_the_next_start() {
    let s = site().await;
    let (_ws, _) = s.phone(&s.ada).await;
    let open = "select count(*) from intercom_sessions where ended_at is null";
    assert_eq!(sqlx::query_scalar::<_, i64>(open).fetch_one(&s.rig.pool).await.unwrap(), 1);
    // A second start on the same database, with the first never stopped, is what follows a crash.
    let folder = common::folder();
    let module = Intercom::new().with_signal_port(1).with_key_folder(folder.clone());
    let again = common::rig_on(s.rig.pool.clone(), module, folder).await;
    assert_eq!(sqlx::query_scalar::<_, i64>(open).fetch_one(&again.pool).await.unwrap(), 0);
    let why: String = sqlx::query_scalar("select end_reason from intercom_sessions").fetch_one(&again.pool).await.unwrap();
    assert_eq!(why, "restart");
}

#[tokio::test]
async fn a_quiet_phone_that_pings_is_kept_and_a_silent_one_is_dropped() {
    let folder = common::folder();
    let limit = Duration::from_millis(600);
    let module = Intercom::new().with_signal_port(1).with_key_folder(folder.clone()).with_idle_limit(limit);
    let rig = common::rig_on(common::pool().await, module, folder).await;
    rig.channel("Main", "party", 4, &[(1, true, true, 1), (2, false, true, 5)]).await;
    let (ada, ben) = (rig.phone(1).await, rig.phone(2).await);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/intercom/ws", listener.local_addr().unwrap());
    let router = rig.module.routes();
    tokio::spawn(async move { axum::serve(listener, router).await.ok() });
    let mut sockets = Vec::new();
    for credential in [&ada.1, &ben.1] {
        let mut ws = tokio_tungstenite::connect_async(&url).await.unwrap().0;
        say(&mut ws, json!({"type": "hello", "credential": credential})).await;
        assert!(until(&mut ws, "welcome").await.is_ok());
        sockets.push(ws);
    }
    let (mut quiet, mut silent) = (sockets.remove(0), sockets.remove(0));
    for _ in 0..8 {
        tokio::time::sleep(limit / 4).await; // allow-sleep: the phone stays on for twice the limit, pinging
        say(&mut quiet, json!({"type": "ping"})).await;
        assert!(until(&mut quiet, "pong").await.is_ok(), "still on");
    }
    closed_with(&mut silent).await;
}

#[tokio::test]
async fn signing_out_of_relay_ends_the_phone_used_from_that_browser_and_only_that_one() {
    let s = site().await;
    let mut ada = s.browser(1, "ada-laptop", &s.ada.1).await;
    until(&mut ada, "welcome").await.unwrap();
    let mut ben = s.browser(2, "ben-phone", &s.ben.1).await;
    until(&mut ben, "welcome").await.unwrap();
    s.rig.host.announce(relay_core::caps::SESSION_ENDED, "ada-laptop");
    assert_eq!(closed_with(&mut ada).await, 4401);
    let mut again = s.connect().await;
    say(&mut again, json!({"type": "hello", "credential": s.ada.1})).await;
    assert_eq!(closed_with(&mut again).await, 4401, "no working credential, and the next person may sign in");
    say(&mut ben, json!({"type": "ping"})).await;
    assert!(until(&mut ben, "pong").await.is_ok());
}

#[tokio::test]
async fn another_person_never_inherits_a_credential_left_in_the_browser() {
    let s = site().await;
    let mut ben = s.browser(2, "shared", &s.ada.1).await;
    assert_eq!(closed_with(&mut ben).await, 4401);
    let revoked: i64 = sqlx::query_scalar("select revoked_at is not null from intercom_devices where id = ?").bind(s.ada.0).fetch_one(&s.rig.pool).await.unwrap();
    assert_eq!(revoked, 1);
}

#[tokio::test]
async fn a_refused_token_names_its_channel_so_the_phone_can_ask_again() {
    let s = site().await;
    let (mut ws, _) = s.phone(&s.ada).await;
    s.fake.set_broken(true);
    say(&mut ws, json!({"type": "token", "channel": s.main})).await;
    let refused = until(&mut ws, "error").await.unwrap();
    assert_eq!((refused["for"].clone(), refused["channel"].clone()), (json!("token"), json!(s.main)));
}

#[tokio::test]
async fn signing_everyone_out_hangs_up_on_every_phone() {
    let s = site().await;
    let (mut ada, _) = s.phone(&s.ada).await;
    let (mut ben, _) = s.phone(&s.ben).await;
    let (code, _) = s.rig.admin(Method::POST, "/api/admin/intercom/phones/signout-all", Some(json!({}))).await;
    assert_eq!(code, 200);
    assert_eq!(closed_with(&mut ada).await, 4403);
    assert_eq!(closed_with(&mut ben).await, 4403);
}

#[tokio::test]
async fn the_same_phone_signing_in_again_replaces_the_first_socket() {
    let s = site().await;
    let (mut first, _) = s.phone(&s.ada).await;
    let (mut second, _) = s.phone(&s.ada).await;
    assert_eq!(closed_with(&mut first).await, 4409);
    say(&mut second, json!({"type": "ping"})).await;
    assert!(until(&mut second, "pong").await.is_ok(), "the new one stays");
}

#[tokio::test]
async fn a_change_to_a_channel_reaches_the_phones_on_it() {
    let s = site().await;
    let (mut ben, _) = s.phone(&s.ben).await;
    let uri = format!("/api/admin/intercom/channels/{}", s.main);
    let (_, now) = s.rig.admin(Method::GET, &uri, None).await;
    let version = now["channel"]["version"].as_i64().unwrap();
    let (code, body) = s
        .rig
        .admin(Method::PUT, &uri, Some(json!({"version": version, "name": "Main stage", "mode": "party", "max_talkers": 4, "latch_seconds": 30,
                                            "members": [{"user_id": 1, "can_talk": true, "can_listen": true, "priority": 1}, {"user_id": 2, "can_talk": true, "can_listen": true, "priority": 5}]})))
        .await;
    assert_eq!(code, 200, "{body}");
    let config = until(&mut ben, "config").await.unwrap();
    let ch = &config["channels"][0];
    assert_eq!((ch["name"].clone(), ch["can_talk"].clone()), (json!("Main stage"), json!(1)));
    let (_, _) = s.rig.admin(Method::PUT, "/api/admin/intercom/settings", Some(json!({"production": "Sunday"}))).await;
}

#[tokio::test]
async fn forgetting_the_phone_in_core_signs_it_out_and_hangs_up() {
    let s = site().await;
    let (mut ws, _) = s.phone(&s.ada).await;
    let core: i64 = sqlx::query_scalar("select device_id from intercom_devices where id = ?").bind(s.ada.0).fetch_one(&s.rig.pool).await.unwrap();
    let parts = s.rig.host.using_all::<relay_core::caps::DevicePart>(relay_core::caps::DEVICE_PART_PREFIX);
    (parts[0].1.revoke)(core).await;
    assert_eq!(closed_with(&mut ws).await, 4403);
}
