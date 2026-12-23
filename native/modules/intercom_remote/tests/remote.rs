#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! The remote intercom without a network (`tests/test_intercom_remote.py`): a real database, and a stand-in for each of the intercom's seam, Relay's
//! cloud and the audio side. The audio side's own `libwebrtc` calls need real sessions and are not checked here.

use std::collections::{BTreeSet, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::extract::ws::WebSocket;
use axum::http::request::Parts;
use axum::http::{Request, StatusCode};
use axum::response::Response;
use axum::Router;
use http_body_util::BodyExt;
use relay_bus::config::{input_id, Config, LaneSpec};
use relay_bus::engine::Engine;
use relay_bus::fake::FakeBackend;
use relay_core::access::Caller;
use relay_core::future::BoxFuture;
use relay_core::remote::{BridgeCap, CloudCap, CloudFailure, IntercomCap, IntercomSeam, Joined, Phone, PhoneHooks, Refused, RelayCloud, BRIDGE, CLOUD, INTERCOM};
use relay_core::testkit::Store;
use relay_core::{Authorizer, Host, Module, Shutdown};
use relay_module_intercom_remote::bridge::{backoff, mic_name, track_name, State};
use relay_module_intercom_remote::cloud::{Realtime, TURN_REUSE};
use relay_module_intercom_remote::media::{ice_config, watch_publisher, Media};
use relay_module_intercom_remote::mixbus::{Mix, MixBus, FRAME, LANES, MAX_PHONES};
use relay_module_intercom_remote::{routes, IntercomRemote};
use serde_json::{json, Value};
use sqlx::sqlite::SqlitePoolOptions;
use sqlx::SqlitePool;
use tower::ServiceExt;

type Log = Arc<Mutex<Vec<String>>>;

fn note(log: &Log, line: String) {
    log.lock().unwrap().push(line);
}

fn has(log: &Log, line: &str) -> bool {
    log.lock().unwrap().iter().any(|l| l == line)
}

fn count(log: &Log, start: &str) -> usize {
    log.lock().unwrap().iter().filter(|l| l.starts_with(start)).count()
}

/// Poll until `f` is true.
async fn eventually(what: &str, mut f: impl FnMut() -> bool) {
    let end = std::time::Instant::now() + Duration::from_secs(5);
    while !f() {
        assert!(std::time::Instant::now() < end, "never happened: {what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

struct Accounts;

impl Authorizer for Accounts {
    fn require<'a>(&'a self, request: &'a Parts, _permission: &'static str) -> BoxFuture<'a, Result<(), Response>> {
        let admin = request.headers.contains_key("x-admin");
        Box::pin(async move {
            if admin {
                return Ok(());
            }
            let mut no = Response::new(Body::empty());
            *no.status_mut() = StatusCode::UNAUTHORIZED;
            Err(no)
        })
    }
    fn caller<'a>(&'a self, _request: &'a Parts) -> BoxFuture<'a, Option<Caller>> {
        Box::pin(async { Some(Caller { id: 1, username: "ada".into(), name: "Ada".into(), role: "owner".into(), permissions: BTreeSet::new() }) })
    }
    fn user_can<'a>(&'a self, user_id: i64, permission: &'a str) -> BoxFuture<'a, bool> {
        Box::pin(async move { permission == "intercom.use" && user_id != 3 })
    }
    fn password<'a>(&'a self, username: &'a str, password: &'a str) -> BoxFuture<'a, Option<(i64, String)>> {
        Box::pin(async move {
            let id = match username {
                "ada" => 1,
                "ben" => 2,
                "cy" => 3,
                _ => return None,
            };
            (password == "correct horse").then(|| (id, username.to_uppercase()))
        })
    }
}

/// Relay's cloud: what was asked, and answers a test can change.
#[derive(Default)]
struct Cloud {
    calls: Log,
    sessions: Mutex<u32>,
    failures: Mutex<VecDeque<CloudFailure>>,
    turn_fails: Mutex<bool>,
    down: Mutex<bool>,
    bodies: Mutex<Vec<(String, Value)>>,
    close_fails: Mutex<bool>,
}

struct CloudSide(Arc<Cloud>);

impl RelayCloud for CloudSide {
    fn enrolled(&self) -> bool {
        true
    }
    fn call(&self, method: &'static str, path: String, body: Option<Value>) -> BoxFuture<'static, Result<Value, CloudFailure>> {
        let me = Arc::clone(&self.0);
        Box::pin(async move {
            note(&me.calls, format!("{method} {path}"));
            let mut given = Vec::new();
            if let Some(body) = body {
                // A pulled track is given a mid of the track's own name, as Cloudflare gives each one a mid.
                for t in body["tracks"].as_array().into_iter().flatten() {
                    if let Some(name) = t["trackName"].as_str() {
                        given.push(json!({"trackName": name, "mid": format!("m-{name}")}));
                    }
                }
                me.bodies.lock().unwrap().push((path.clone(), body));
            }
            if path.ends_with("/tracks/close") && *me.close_fails.lock().unwrap() {
                return Err(CloudFailure { kind: "x".into(), status: 502, text: "no".into() });
            }
            if path == "/v1/realtime/turn" {
                if *me.turn_fails.lock().unwrap() {
                    return Err(CloudFailure { kind: "x".into(), status: 429, text: "no".into() });
                }
                return Ok(json!({"iceServers": [{"urls": ["stun:stun.cloudflare.com:3478"]},
                    {"urls": ["turns:turn.cloudflare.com:443?transport=tcp"], "username": "u", "credential": "c"}]}));
            }
            if path == "/v1/realtime/sessions" {
                if let Some(e) = me.failures.lock().unwrap().pop_front() {
                    return Err(e);
                }
                let mut n = me.sessions.lock().unwrap();
                *n += 1;
                return Ok(json!({"sessionId": format!("sess{n}")}));
            }
            Ok(json!({"sessionDescription": {"type": "answer", "sdp": "v=0"}, "tracks": given}))
        })
    }
    fn reachable(&self) -> BoxFuture<'static, bool> {
        let up = !*self.0.down.lock().unwrap();
        Box::pin(async move { up })
    }
}

struct FakeMedia {
    calls: Log,
    up: Mutex<bool>,
    mix: Arc<MixBus>,
    listen_fails: Mutex<Option<i64>>,
    talk_fails: Mutex<bool>,
}

impl FakeMedia {
    fn new() -> Arc<Self> {
        Arc::new(Self { calls: Log::default(), up: Mutex::new(true), mix: Arc::new(MixBus::default()), listen_fails: Mutex::default(), talk_fails: Mutex::default() })
    }
}

struct Audio(Arc<FakeMedia>);

impl Media for Audio {
    fn open(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move { note(&self.0.calls, "open".into()) })
    }
    fn close(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move { note(&self.0.calls, "close".into()) })
    }
    fn alive(&self) -> bool {
        *self.0.up.lock().unwrap()
    }
    fn session(&self) -> String {
        "mixes".into()
    }
    fn listen<'a>(&'a self, channel: i64, name: &'a str) -> BoxFuture<'a, Result<(), CloudFailure>> {
        Box::pin(async move {
            if *self.0.listen_fails.lock().unwrap() == Some(channel) {
                return Err(CloudFailure { kind: "x".into(), status: 0, text: "no mix".into() });
            }
            self.0.mix.open_channel(channel);
            note(&self.0.calls, format!("listen {channel} {name}"));
            Ok(())
        })
    }
    fn unlisten(&self, channel: i64) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            self.0.mix.close_channel(channel);
            note(&self.0.calls, format!("unlisten {channel}"));
        })
    }
    fn talk<'a>(&'a self, channel: i64, user: i64, device: i64, cf: &'a str, name: &'a str) -> BoxFuture<'a, Result<(), CloudFailure>> {
        Box::pin(async move {
            note(&self.0.calls, format!("talk {channel} {user} {device} {cf} {name}"));
            if *self.0.talk_fails.lock().unwrap() {
                return Err(CloudFailure { kind: "x".into(), status: 0, text: "no talk".into() });
            }
            Ok(())
        })
    }
    fn untalk(&self, channel: i64, device: i64) -> BoxFuture<'_, ()> {
        Box::pin(async move { note(&self.0.calls, format!("untalk {channel} {device}")) })
    }
    fn listen_phone<'a>(&'a self, conn: u64, device: i64, channels: &'a [i64], name: &'a str) -> BoxFuture<'a, Result<bool, CloudFailure>> {
        Box::pin(async move {
            let room = self.0.mix.open_phone(conn, device, channels);
            if room {
                note(&self.0.calls, format!("listen_phone {device} {name}"));
            }
            Ok(room)
        })
    }
    fn unlisten_phone(&self, conn: u64) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            self.0.mix.close_phone(conn);
            note(&self.0.calls, format!("unlisten_phone {conn}"));
        })
    }
    fn mix(&self) -> Option<Arc<MixBus>> {
        Some(Arc::clone(&self.0.mix))
    }
}

/// The intercom's side: phones are rows of the real table, everything else is written down.
struct Intercom {
    pool: SqlitePool,
    calls: Log,
    /// What the phones are told they may use; a test changes it.
    config: Arc<Mutex<Vec<Value>>>,
}

/// 0 and 1, as the intercom gives them (SQLite's own values), never JSON booleans.
fn usual_config() -> Vec<Value> {
    vec![
        json!({"id": 1, "can_listen": 1, "listen_selected": 1, "can_talk": 1, "talk_selected": 1}),
        json!({"id": 2, "can_listen": 1, "listen_selected": 1, "can_talk": 1, "talk_selected": 0}),
        json!({"id": 3, "can_listen": 0, "listen_selected": 1, "can_talk": 0, "talk_selected": 1}),
    ]
}

impl IntercomSeam for Intercom {
    fn serve(&self, _ws: WebSocket, _ip: String, _hooks: Arc<dyn PhoneHooks>) -> BoxFuture<'static, ()> {
        Box::pin(async {})
    }
    fn create_phone(&self, user: i64, _name: Value, _agent: String) -> BoxFuture<'static, Result<(String, Value), Refused>> {
        let pool = self.pool.clone();
        Box::pin(async move {
            let id: i64 = sqlx::query_scalar("insert into intercom_devices (user_id, name, credential_hash, issued_at) values (?, 'Remote', 'h', '2026-01-01T00:00:00Z') returning id")
                .bind(user)
                .fetch_one(&pool)
                .await
                .map_err(|e| Refused::new(e.to_string(), 500))?;
            Ok(("secret-credential".to_owned(), json!({"id": id, "name": "Remote"})))
        })
    }
    fn revoke_phone(&self, device: i64, _actor: Option<i64>) -> BoxFuture<'static, ()> {
        let (pool, calls) = (self.pool.clone(), Arc::clone(&self.calls));
        Box::pin(async move {
            note(&calls, format!("revoke {device}"));
            sqlx::query("update intercom_devices set revoked_at = 'now' where id = ?").bind(device).execute(&pool).await.unwrap();
        })
    }
    fn phone_config(&self, _user: i64) -> BoxFuture<'static, Vec<Value>> {
        let now = self.config.lock().unwrap().clone();
        Box::pin(async move { now })
    }
    fn channels(&self) -> BoxFuture<'static, Vec<Value>> {
        Box::pin(async { vec![json!({"id": 1, "name": "General", "mode": "party"}), json!({"id": 2, "name": "Stage"})] })
    }
    fn send(&self, device: i64, message: &Value) {
        note(&self.calls, format!("send {device} {}", message["type"].as_str().unwrap_or("")));
    }
    fn hang_up(&self, device: i64, code: u16, reason: &'static str) {
        note(&self.calls, format!("hang_up {device} {code} {reason}"));
    }
    fn listener(&self, _channel: i64) -> BoxFuture<'static, Result<Joined, String>> {
        Box::pin(async { Err("no".to_owned()) })
    }
    fn talker(&self, _channel: i64, _user: i64, _device: i64) -> BoxFuture<'static, Result<Joined, String>> {
        Box::pin(async { Err("no".to_owned()) })
    }
    fn log(&self, kind: &'static str, user: Option<i64>, _device: Option<i64>, _actor: Option<i64>, detail: Value) -> BoxFuture<'static, ()> {
        let calls = Arc::clone(&self.calls);
        Box::pin(async move { note(&calls, format!("log {kind} {} {detail}", user.unwrap_or(0))) })
    }
}

async fn database() -> SqlitePool {
    let pool = SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    sqlx::raw_sql(include_str!("../../../relay-auth/schema.sql")).execute(&pool).await.unwrap();
    for sql in [
        include_str!("../../../../app/modules/intercom/migrations/0001_intercom.sql"),
        include_str!("../../../../app/modules/intercom/migrations/0002_device_lookup.sql"),
        include_str!("../../../../app/modules/intercom/migrations/0003_channel_version.sql"),
        include_str!("../../../../app/modules/intercom/migrations/0004_watchdog.sql"),
        include_str!("../../../../app/modules/intercom/migrations/0005_core_device.sql"),
    ] {
        sqlx::raw_sql(sql).execute(&pool).await.unwrap();
    }
    for (id, name) in [(1, "ada"), (2, "ben"), (3, "cy")] {
        sqlx::query("insert into users (id, username, name, role, password_hash, created_at, updated_at) values (?, ?, ?, 'member', '', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')")
            .bind(id)
            .bind(name)
            .bind(name.to_uppercase())
            .execute(&pool)
            .await
            .unwrap();
    }
    pool
}

struct Rig {
    module: IntercomRemote,
    host: Host,
    pool: SqlitePool,
    cloud: Arc<Cloud>,
    media: Arc<FakeMedia>,
    intercom: Log,
    config: Arc<Mutex<Vec<Value>>>,
    router: Router,
    store: Arc<Store>,
}

async fn rig_with(cloud: Arc<Cloud>) -> Rig {
    let pool = database().await;
    let store = Arc::new(Store::default());
    let host = Host::new(Shutdown::new()).with_store(Arc::clone(&store) as _);
    host.set_authorizer(Arc::new(Accounts));
    host.provide("core", relay_core::screens::DB, Arc::new(pool.clone()));
    let intercom = Log::default();
    let config = Arc::new(Mutex::new(usual_config()));
    let side = Intercom { pool: pool.clone(), calls: Arc::clone(&intercom), config: Arc::clone(&config) };
    host.provide("intercom", INTERCOM, Arc::new(IntercomCap(Arc::new(side))));
    host.provide("remote_access", CLOUD, Arc::new(CloudCap(Arc::new(CloudSide(Arc::clone(&cloud))))));
    let media = FakeMedia::new();
    let fake = Arc::clone(&media);
    let module = IntercomRemote::new().with_media(Arc::new(move |_, _| Arc::new(Audio(Arc::clone(&fake)))));
    module.attach(&host);
    let router = module.routes();
    module.start(host.clone(), json!({})).await.unwrap();
    Rig { module, host, pool, cloud, media, intercom, config, router, store }
}

/// Started, and connected to the stand-in cloud.
async fn rig() -> Rig {
    let r = rig_with(Arc::default()).await;
    let running = r.module.running().unwrap();
    eventually("connected", || running.bridge.connected()).await;
    r
}

impl Rig {
    async fn call(&self, method: &str, path: &str, admin: bool, body: Option<Value>, ip: &str) -> (StatusCode, Value) {
        // As the tunnel sends it: from this computer, with the phone's address forwarded.
        let mut request = Request::builder().method(method).uri(path).header("x-forwarded-for", ip).extension(relay_core::access::Peer(std::net::Ipv4Addr::LOCALHOST.into()));
        if admin {
            request = request.header("x-admin", "1");
        }
        let response = self.router.clone().oneshot(request.body(Body::from(body.map_or_default(|b| b.to_string()))).unwrap()).await.unwrap();
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    async fn sign_in(&self, user: &str, password: &str, ip: &str) -> (StatusCode, Value) {
        self.call("POST", "/intercom/remote/api/sign-in", false, Some(json!({"username": user, "password": password})), ip).await
    }

    async fn allow(&self, user: i64, on: bool) -> StatusCode {
        self.call("POST", &format!("/api/admin/intercom-remote/users/{user}/allow"), true, Some(json!({"allowed": on})), "a").await.0
    }

    fn hooks(&self) -> Arc<dyn PhoneHooks> {
        std::sync::Arc::clone(&self.module.running().unwrap().hooks) as _
    }

    /// Ada's remote phone, signed in, and let onto its socket.
    async fn phone(&self) -> Phone {
        assert_eq!(self.allow(1, true).await, StatusCode::OK);
        let (status, body) = self.sign_in("ada", "correct horse", "phone").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let phone = Phone { device: body["phone"]["id"].as_i64().unwrap(), user: 1, conn: 1 };
        assert!(self.hooks().allow(phone).await);
        self.hooks().opened(phone).await;
        phone
    }

    async fn say(&self, phone: Phone, message: Value) -> Value {
        self.hooks().handle(phone, &message).await.expect("a reply")
    }
}

#[tokio::test]
async fn turn_credentials_are_reused_and_without_them_there_is_still_stun() {
    let host = Host::new(Shutdown::new());
    let cloud = Arc::new(Cloud::default());
    host.provide("remote_access", CLOUD, Arc::new(CloudCap(Arc::new(CloudSide(Arc::clone(&cloud))))));
    tokio::time::pause();
    let realtime = Realtime::new(host);
    let servers = realtime.ice_servers().await;
    assert_eq!(servers.as_array().unwrap().len(), 2);
    realtime.ice_servers().await;
    assert_eq!(count(&cloud.calls, "POST /v1/realtime/turn"), 1, "reused by the install's phones");
    *cloud.turn_fails.lock().unwrap() = true;
    tokio::time::advance(TURN_REUSE + Duration::from_secs(1)).await;
    assert_eq!(realtime.ice_servers().await, json!([{"urls": ["stun:stun.cloudflare.com:3478"]}]));
    realtime.ice_servers().await;
    assert_eq!(count(&cloud.calls, "POST /v1/realtime/turn"), 2, "a failure is not retried for every phone");
    *cloud.turn_fails.lock().unwrap() = false;
    tokio::time::advance(Duration::from_secs(61)).await;
    assert_eq!(realtime.ice_servers().await.as_array().unwrap().len(), 2, "TURN is back");
}

#[test]
fn turn_is_used_relay_only_and_stun_alone_is_not() {
    use livekit::webrtc::peer_connection_factory::IceTransportsType;
    let turn = ice_config(&json!([{"urls": ["stun:a"]}, {"urls": ["turns:b"], "username": "u", "credential": "c"}]));
    assert_eq!(turn.ice_transport_type, IceTransportsType::Relay);
    assert_eq!((turn.ice_servers.len(), turn.ice_servers[1].password.as_str()), (2, "c"));
    assert_ne!(ice_config(&json!([{"urls": ["stun:a"]}])).ice_transport_type, IceTransportsType::Relay);
}

#[test]
fn backoff_and_track_names() {
    assert_eq!((0..9).map(backoff).collect::<Vec<_>>(), [1, 2, 4, 8, 16, 30, 30, 30, 30]);
    assert_eq!((track_name(7), mic_name(12)), ("ch7".to_owned(), "mic12".to_owned()));
}

#[tokio::test]
async fn the_bridge_connects_notices_the_link_go_and_comes_back() {
    let cloud = Arc::new(Cloud::default());
    let refusal = CloudFailure { kind: "network".into(), status: 0, text: "No cloud.".into() };
    cloud.failures.lock().unwrap().extend([refusal.clone(), refusal]);
    // The paused clock jumps to the next timer whenever everything is waiting; the database is not needed again once the module has started.
    let r = rig_with(Arc::clone(&cloud)).await;
    tokio::time::pause();
    let bridge = Arc::clone(&r.module.running().unwrap().bridge);
    let wait_for = |want: State| {
        let bridge = Arc::clone(&bridge);
        async move {
            for _ in 0..100_000 {
                if bridge.state().0 == want {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            panic!("never {want:?}");
        }
    };
    wait_for(State::Connected).await;
    assert_eq!(count(&cloud.calls, "POST /v1/realtime/sessions"), 3, "two refusals, then a session");
    *r.media.up.lock().unwrap() = false;
    wait_for(State::Reconnecting).await;
    let health = r.host.using::<BridgeCap>(BRIDGE).and_then(|b| (b.0)()).unwrap();
    assert_eq!(health.state, "reconnecting");
    *r.media.up.lock().unwrap() = true;
    wait_for(State::Connected).await;
    assert_eq!(bridge.view(0)["restarts"], 2, "once after the refusals, once after the loss");
    assert!(has(&r.media.calls, "close"));
    r.module.stop().await;
    assert_eq!(bridge.state().0, State::Off);
    assert!(r.host.using::<BridgeCap>(BRIDGE).is_none(), "the health card goes with the module");
}

#[tokio::test]
async fn only_an_allowed_user_signs_in_and_every_refusal_reads_the_same() {
    let r = rig().await;
    let (status, body) = r.sign_in("ada", "correct horse", "1").await;
    assert_eq!((status, body["error"].as_str().unwrap()), (StatusCode::FORBIDDEN, routes::NO), "nobody is allowed until an admin says so");
    assert_eq!(r.allow(1, true).await, StatusCode::OK);
    assert_eq!(r.allow(3, true).await, StatusCode::OK);
    assert_eq!(r.allow(99, true).await, StatusCode::NOT_FOUND);
    for (user, password) in [("ada", "wrong"), ("ben", "correct horse"), ("cy", "correct horse"), ("nobody", "x")] {
        let (status, body) = r.sign_in(user, password, user).await;
        assert_eq!((status, body["error"].as_str().unwrap()), (StatusCode::FORBIDDEN, routes::NO), "{user}");
    }
    let (status, body) = r.sign_in("ada", "correct horse", "2").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!((body["credential"].as_str().unwrap(), body["socket"].as_str().unwrap()), ("secret-credential", "/intercom/remote/ws"));
    let (_, view) = r.call("GET", "/api/admin/intercom-remote", true, None, "a").await;
    let ada = view["people"].as_array().unwrap().iter().find(|p| p["id"] == 1).unwrap();
    assert_eq!((ada["allowed"].clone(), ada["phones"].clone()), (json!(1), json!(1)));
    assert_eq!(view["bridge"]["state"], "connected");
    assert_eq!(view["main_lanes"].as_array().unwrap().len(), LANES);
    assert!(has(&r.intercom, "log remote_allowed 1 {}") && has(&r.intercom, "log remote_signed_in 1 {}"));
}

#[tokio::test]
async fn a_signed_in_app_needs_no_password_but_still_needs_to_be_allowed() {
    let r = rig().await;
    // The test's accounts know every request as Ada: that is a phone app holding Ada's session.
    let send = || r.call("POST", "/intercom/remote/api/sign-in", false, Some(json!({"name": "Relay Crew app"})), "app");
    let (status, body) = send().await;
    assert_eq!((status, body["error"].as_str().unwrap()), (StatusCode::FORBIDDEN, routes::NO));
    assert_eq!(r.allow(1, true).await, StatusCode::OK);
    let (status, body) = send().await;
    assert_eq!((status, body["user"]["id"].clone()), (StatusCode::OK, json!(1)), "{body}");
    let (status, _) = r.sign_in("ada", <&str>::default(), "app").await;
    assert_eq!(status, StatusCode::FORBIDDEN, "a username is checked against its password, session or not");
}

#[tokio::test]
async fn thirty_tries_from_one_address_then_even_the_right_password_waits() {
    assert_eq!(routes::SIGN_INS_PER_WINDOW, 30);
    let r = rig().await;
    r.allow(1, true).await;
    for _ in 0..routes::SIGN_INS_PER_WINDOW {
        assert_eq!(r.sign_in("x", "y", "9.9.9.9").await.0, StatusCode::FORBIDDEN);
    }
    assert_eq!(r.sign_in("ada", "correct horse", "9.9.9.9").await.0, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(r.sign_in("ada", "correct horse", "8.8.8.8").await.0, StatusCode::OK);
}

#[tokio::test]
async fn an_address_named_by_anyone_but_the_tunnel_is_not_believed_and_an_account_has_its_own_limit() {
    let r = rig().await;
    r.allow(1, true).await;
    let from_the_network = |i: usize, user: &str| {
        let request = Request::builder()
            .method("POST")
            .uri("/intercom/remote/api/sign-in")
            .header("x-forwarded-for", format!("1.2.3.{i}"))
            .header("cf-connecting-ip", format!("1.2.3.{i}"))
            .extension(relay_core::access::Peer(std::net::Ipv4Addr::new(192, 0, 2, 7).into()));
        r.router.clone().oneshot(request.body(Body::from(json!({"username": user, "password": "no"}).to_string())).unwrap())
    };
    for i in 0..routes::SIGN_INS_PER_WINDOW {
        assert_eq!(from_the_network(i, "someone").await.unwrap().status(), StatusCode::FORBIDDEN);
    }
    assert_eq!(from_the_network(99, "other").await.unwrap().status(), StatusCode::TOO_MANY_REQUESTS);
    // Another address each time, one account.
    for i in 0..routes::SIGN_INS_PER_WINDOW {
        assert_eq!(r.sign_in("Grace", "no", &format!("10.0.0.{i}")).await.0, StatusCode::FORBIDDEN);
    }
    assert_eq!(r.sign_in("grace", "no", "10.0.1.1").await.0, StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn the_admin_routes_want_a_permission_and_the_public_ones_are_only_the_fixed_list() {
    let r = rig().await;
    for (method, path) in [("GET", "/api/admin/intercom-remote"), ("POST", "/api/admin/intercom-remote/users/1/allow"), ("POST", "/api/admin/intercom-remote/users/1/cut"), ("PUT", "/api/admin/intercom-remote/feeds")] {
        assert_eq!(r.call(method, path, false, None, "a").await.0, StatusCode::UNAUTHORIZED, "{path}");
    }
    assert_eq!(r.call("GET", "/intercom/remote/", false, None, "a").await.0, StatusCode::OK);
    assert_eq!(r.call("GET", "/intercom/remote/phone.js", false, None, "a").await.0, StatusCode::OK);
    assert!(routes::REMOTE_ROUTES.iter().all(|(_, p)| p.starts_with("/intercom/remote/")));
    assert_eq!(r.module.microphone_pages(), ["/intercom/remote/"]);
}

#[tokio::test]
async fn a_remote_phone_listens_and_talks_through_cloudflare_and_lets_go_when_it_leaves() {
    let r = rig().await;
    let phone = r.phone().await;
    let hooks = r.hooks();
    assert_eq!(hooks.unavailable(), None);
    assert!(hooks.handle(phone, &json!({"type": "ping"})).await.is_none(), "the intercom's own messages are left to it");
    assert_eq!(r.say(phone, json!({"type": "cf.pull"})).await["text"], "Open a session first.");
    let opened = r.say(phone, json!({"type": "cf.open"})).await;
    assert_eq!(opened["type"], "cf.session");
    assert_eq!(opened["iceServers"].as_array().unwrap().len(), 2);
    let cf = opened["sessionId"].as_str().unwrap().to_owned();

    // Relay picks the tracks, whatever the phone names.
    assert_eq!(r.say(phone, json!({"type": "cf.pull", "tracks": [{"trackName": "someone-elses"}]})).await["type"], "cf.pulled");
    let (_, pulled) = r.cloud.bodies.lock().unwrap().last().cloned().unwrap();
    assert_eq!(pulled["tracks"], json!([{"location": "remote", "trackName": "ch1", "sessionId": "mixes"}, {"location": "remote", "trackName": "ch2", "sessionId": "mixes"}]));
    assert!(has(&r.media.calls, "listen 1 ch1") && has(&r.media.calls, "listen 2 ch2"));

    let push = json!({"type": "cf.push", "sessionDescription": {"type": "offer", "sdp": "v=0"}, "mid": "0"});
    assert_eq!(r.say(phone, push).await["type"], "cf.pushed");
    let (_, pushed) = r.cloud.bodies.lock().unwrap().last().cloned().unwrap();
    assert_eq!(pushed["tracks"][0]["trackName"], mic_name(phone.device));
    assert_eq!(count(&r.media.calls, "talk"), 0, "nothing until the phone says it is connected");
    let asked = r.cloud.calls.lock().unwrap().len();
    assert_eq!(r.say(phone, json!({"type": "cf.pull"})).await["text"], "Audio is still connecting. Try again.");
    assert_eq!(r.cloud.calls.lock().unwrap().len(), asked, "refused without asking Cloudflare");
    assert_eq!(r.say(phone, json!({"type": "cf.connected"})).await["type"], "cf.ack");
    let talking = format!("talk 1 1 {} {cf} {}", phone.device, mic_name(phone.device));
    eventually("the microphone reaches the channel it is set to talk on", || has(&r.media.calls, &talking)).await;
    assert_eq!(count(&r.media.calls, "talk"), 1);
    let ready = format!("send {} cf.talk_ready", phone.device);
    eventually("told that it may talk", || has(&r.intercom, &ready)).await;

    for bad in [json!({"type": "offer", "sdp": ""}), json!({"type": "pranswer", "sdp": "v=0"}), json!({"type": "offer", "sdp": "x".repeat(12_001)})] {
        assert_eq!(r.say(phone, json!({"type": "cf.push", "sessionDescription": bad, "mid": "0"})).await["type"], "error");
    }
    assert_eq!(r.say(phone, json!({"type": "cf.renegotiate", "sessionDescription": {"type": "answer", "sdp": "x".repeat(9000)}})).await["type"], "cf.renegotiated");
    assert_eq!(r.say(phone, json!({"type": "cf.diag", "ice": "checking", "local": vec!["host"; 50]})).await["type"], "cf.ack");
    assert_eq!(r.say(phone, json!({"type": "cf.nonsense"})).await["text"], "Unknown request.");
    assert!(hooks.max_message() > 12_000);

    hooks.closed(phone, "gone");
    let closed = format!("DELETE /v1/realtime/sessions/{cf}");
    eventually("its session and mixes are freed", || has(&r.cloud.calls, &closed) && has(&r.media.calls, "unlisten 1") && has(&r.media.calls, "unlisten 2")).await;
    assert!(has(&r.media.calls, &format!("untalk 1 {}", phone.device)));
    assert!(has(&r.intercom, r"log remote_session_started 1 {}") && has(&r.intercom, r#"log remote_session_ended 1 {"reason":"gone"}"#));
}

#[tokio::test]
async fn a_mix_that_cannot_start_leaves_none_running() {
    let r = rig().await;
    let phone = r.phone().await;
    r.say(phone, json!({"type": "cf.open"})).await;
    *r.media.listen_fails.lock().unwrap() = Some(2);
    assert_eq!(r.say(phone, json!({"type": "cf.pull"})).await["text"], "no mix");
    assert!(has(&r.media.calls, "unlisten 1"));
    assert!(r.module.running().unwrap().bridge.heard().is_empty());
}

#[tokio::test]
async fn a_local_phone_is_not_let_in_and_losing_the_link_or_the_module_cuts_the_remote_ones() {
    let r = rig().await;
    let phone = r.phone().await;
    let local: i64 = sqlx::query_scalar("insert into intercom_devices (user_id, name, credential_hash, issued_at) values (1, 'Local', 'h', 'x') returning id").fetch_one(&r.pool).await.unwrap();
    assert!(!r.hooks().allow(Phone { device: local, user: 1, conn: 0 }).await, "a local credential is not a remote one");
    let hooks = r.hooks();
    r.module.stop().await;
    assert!(has(&r.intercom, &format!("send {} link", phone.device)) && has(&r.intercom, &format!("hang_up {} 4503 module_off", phone.device)));
    assert_eq!(hooks.unavailable(), Some(4503), "told to retry, not to sign in again");
    assert!(!hooks.allow(phone).await);
}

#[tokio::test]
async fn taking_remote_access_away_signs_the_phones_out() {
    let r = rig().await;
    let phone = r.phone().await;
    assert_eq!(r.allow(1, false).await, StatusCode::OK);
    assert!(has(&r.intercom, &format!("revoke {}", phone.device)) && has(&r.intercom, &format!("hang_up {} 4403 remote_removed", phone.device)));
    assert!(!r.hooks().allow(phone).await);
    assert_eq!(r.sign_in("ada", "correct horse", "z").await.0, StatusCode::FORBIDDEN);
    let (_, cut) = r.call("POST", "/api/admin/intercom-remote/users/1/cut", true, None, "a").await;
    assert_eq!(cut["cut"], 0);
}

/// A phone hearing channels 1 and 2 by their own tracks and talking on 1, and its Cloudflare session: it pulled before it offered its microphone.
async fn on_air(r: &Rig) -> (Phone, String) {
    let phone = r.phone().await;
    let cf = r.say(phone, json!({"type": "cf.open"})).await["sessionId"].as_str().unwrap().to_owned();
    assert_eq!(r.say(phone, json!({"type": "cf.pull"})).await["type"], "cf.pulled");
    r.say(phone, json!({"type": "cf.push", "sessionDescription": {"type": "offer", "sdp": "v=0"}, "mid": "0"})).await;
    r.say(phone, json!({"type": "cf.connected"})).await;
    eventually("talking", || count(&r.media.calls, "talk 1 ") == 1).await;
    (phone, cf)
}

/// Connect audio as the page and the app do: the microphone first, then what it pulls. Returns the tracks it was told to pull.
async fn connect_talker(r: &Rig, phone: Phone) -> Value {
    r.say(phone, json!({"type": "cf.open"})).await;
    r.say(phone, json!({"type": "cf.push", "sessionDescription": {"type": "offer", "sdp": "v=0"}, "mid": "0"})).await;
    r.say(phone, json!({"type": "cf.connected"})).await;
    let pulled = r.say(phone, json!({"type": "cf.pull"})).await;
    assert_eq!((pulled["type"].clone(), pulled["channels"].clone()), (json!("cf.pulled"), json!([1, 2])), "{pulled}");
    let bodies = r.cloud.bodies.lock().unwrap();
    bodies.iter().rev().find(|(_, body)| body["tracks"][0]["location"] == "remote").unwrap().1["tracks"].clone()
}

#[tokio::test]
async fn a_talking_phone_pulls_one_return_of_its_own_in_place_of_the_channels() {
    let r = rig().await;
    let phone = r.phone().await;
    assert_eq!(connect_talker(&r, phone).await, json!([{"location": "remote", "trackName": "ph1", "sessionId": "mixes"}]));
    assert!(has(&r.media.calls, &format!("listen_phone {} ph1", phone.device)));
    assert!(has(&r.media.calls, "listen 1 ch1") && has(&r.media.calls, "listen 2 ch2"), "the channels' mixes feed it, and listeners still have them");

    // One channel taken away: the same track carries the other, so nothing is closed on the phone's session.
    r.config.lock().unwrap().retain(|c| c["id"] != 2);
    r.hooks().changed(phone);
    eventually("channel 2 is let go", || has(&r.media.calls, "unlisten 2")).await;
    assert!(closed_tracks(&r).is_empty());
    assert_eq!(count(&r.media.calls, "unlisten_phone"), 0);
    // The last one too.
    r.config.lock().unwrap().clear();
    r.hooks().changed(phone);
    eventually("its return stops", || has(&r.media.calls, "unlisten_phone 1") && has(&r.media.calls, "unlisten 1")).await;
    assert_eq!(closed_tracks(&r), [json!({"tracks": [{"mid": "m-ph1"}], "force": true})]);
    assert_eq!(count(&r.intercom, "hang_up"), 0);
}

#[tokio::test]
async fn a_talking_phone_that_leaves_gives_its_return_back() {
    let r = rig().await;
    let phone = r.phone().await;
    connect_talker(&r, phone).await;
    r.hooks().closed(phone, "gone");
    eventually("freed", || has(&r.media.calls, "unlisten_phone 1") && has(&r.media.calls, "unlisten 1") && has(&r.media.calls, "unlisten 2")).await;
    assert_eq!(closed_tracks(&r)[0]["tracks"], json!([{"mid": "m-ph1"}]));
}

#[tokio::test]
async fn a_talker_past_the_limit_still_hears_the_channels() {
    let r = rig().await;
    let phone = r.phone().await;
    for conn in 100..100 + MAX_PHONES as u64 {
        assert!(r.media.mix.open_phone(conn, 1000, &[1]));
    }
    let tracks = connect_talker(&r, phone).await;
    assert_eq!((tracks[0]["trackName"].clone(), tracks[1]["trackName"].clone()), (json!("ch1"), json!("ch2")));
    assert_eq!(count(&r.media.calls, "listen_phone"), 0);
}

#[tokio::test]
async fn a_phones_return_leaves_out_only_its_own_microphone() {
    let mix = MixBus::default();
    mix.open_channel(1);
    mix.open_channel(2);
    assert!(mix.add_track(1, "1/ann/t") && mix.add_track(1, "1/bea/t") && mix.add_track(2, "2/cat/t"));
    let tracks = [("1/ann/t", 1000), ("1/bea/t", 2000), ("2/cat/t", 4000)];
    assert!(mix.open_phone(1, 10, &[1]), "made before the microphone is published");
    mix.set_own(10, "ann");
    assert!(mix.open_phone(2, 20, &[1, 2]));
    mix.set_own(20, "bea");
    assert!(hears(&mix, &mut Mix::phone(1), &tracks, 2000).await, "ann hears bea, not herself, nor a channel she does not hear");
    assert!(hears(&mix, &mut Mix::phone(2), &tracks, 5000).await, "bea hears ann and cat");
    assert!(settles(&mix, 1, &tracks, 3000).await, "the channel's mix still has everyone");

    // A microphone that joins another channel later is left out there too.
    assert!(mix.add_track(2, "2/ann/u"));
    let more = [tracks[0], tracks[1], tracks[2], ("2/ann/u", 8000)];
    assert!(mix.open_phone(1, 10, &[1, 2]));
    assert!(hears(&mix, &mut Mix::phone(1), &more, 6000).await, "bea and cat");

    mix.forget_own(10);
    assert!(hears(&mix, &mut Mix::phone(2), &tracks, 4000).await, "ann's tracks went with her microphone: only cat is left for bea");
    assert!(settles(&mix, 1, &tracks, 2000).await);
    mix.close_phone(1);
    mix.close_phone(2);
    assert_eq!(mix.status().outputs.len(), 2, "only the channels' are left");
    mix.close();
}

#[tokio::test]
async fn returns_are_bounded_and_the_engine_can_wire_them_all() {
    let mix = MixBus::default();
    mix.open_channel(1);
    assert!(mix.add_track(1, "1/a/t"));
    for conn in 0..MAX_PHONES as u64 {
        assert!(mix.open_phone(conn, 100, &[1]));
    }
    assert!(!mix.open_phone(99, 100, &[1]), "no more");
    assert!(mix.open_phone(0, 100, &[1]), "one that has a return may change it");
    let status = mix.status();
    assert_eq!(status.outputs.len(), MAX_PHONES + 1);
    assert!(status.outputs.iter().all(|o| o.error.is_none()), "one lane reaches every output");
    for conn in [0, MAX_PHONES as u64 - 1] {
        assert!(hears(&mix, &mut Mix::phone(conn), &[("1/a/t", 1000)], 1000).await);
    }
    mix.close_phone(0);
    assert!(mix.open_phone(99, 100, &[1]), "room again");
    mix.close();
}

fn closed_tracks(r: &Rig) -> Vec<Value> {
    r.cloud.bodies.lock().unwrap().iter().filter(|(path, _)| path.ends_with("/tracks/close")).map(|(_, body)| body.clone()).collect()
}

#[tokio::test]
async fn a_channel_taken_away_stops_in_cloudflare_without_the_phone_doing_anything() {
    let r = rig().await;
    let (phone, _) = on_air(&r).await;
    // Nothing changed: nothing is closed.
    r.hooks().changed(phone);
    // Off channel 1 altogether.
    r.config.lock().unwrap().retain(|c| c["id"] != 1);
    r.hooks().changed(phone);
    let untalk = format!("untalk 1 {}", phone.device);
    eventually("channel 1 is closed", || has(&r.media.calls, "unlisten 1") && has(&r.media.calls, &untalk)).await;
    assert_eq!(closed_tracks(&r), [json!({"tracks": [{"mid": "m-ch1"}], "force": true})]);
    assert!(!has(&r.media.calls, "unlisten 2"), "the other channel plays on");
    // Listen unticked on the other one.
    r.config.lock().unwrap()[0]["listen_selected"] = json!(0);
    r.hooks().changed(phone);
    eventually("channel 2 is closed", || has(&r.media.calls, "unlisten 2")).await;
    assert_eq!(closed_tracks(&r).last().unwrap()["tracks"], json!([{"mid": "m-ch2"}]));
    assert_eq!(count(&r.intercom, "hang_up"), 0);
}

#[tokio::test]
async fn a_phone_whose_audio_will_not_close_is_hung_up_on() {
    let r = rig().await;
    let (phone, _) = on_air(&r).await;
    *r.cloud.close_fails.lock().unwrap() = true;
    r.config.lock().unwrap().clear();
    r.hooks().changed(phone);
    let gone = format!("hang_up {} 4503 audio_reset", phone.device);
    eventually("hung up", || has(&r.intercom, &gone)).await;
}

#[tokio::test]
async fn connecting_audio_again_starts_a_new_session_and_closes_the_old_one() {
    let r = rig().await;
    let (phone, first) = on_air(&r).await;
    let second = r.say(phone, json!({"type": "cf.open"})).await["sessionId"].as_str().unwrap().to_owned();
    assert_ne!(first, second);
    assert!(has(&r.cloud.calls, &format!("DELETE /v1/realtime/sessions/{first}")));
    assert_eq!(closed_tracks(&r)[0]["tracks"], json!([{"mid": "m-ch1"}, {"mid": "m-ch2"}]));
    assert!(has(&r.media.calls, "unlisten 1") && has(&r.media.calls, "unlisten 2"));
}

#[tokio::test]
async fn sign_out_on_the_phone_revokes_it_on_the_server() {
    let r = rig().await;
    let phone = r.phone().await;
    assert_eq!(r.say(phone, json!({"type": "signout"})).await["type"], "signed_out");
    assert!(has(&r.intercom, &format!("revoke {}", phone.device)));
}

#[tokio::test]
async fn a_phone_whose_microphone_never_reaches_the_rooms_is_told_and_starts_over() {
    let r = rig().await;
    let phone = r.phone().await;
    *r.media.talk_fails.lock().unwrap() = true;
    r.say(phone, json!({"type": "cf.open"})).await;
    r.say(phone, json!({"type": "cf.push", "sessionDescription": {"type": "offer", "sdp": "v=0"}, "mid": "0"})).await;
    // The tries are seconds apart, and the database is not needed for them.
    tokio::time::pause();
    r.say(phone, json!({"type": "cf.connected"})).await;
    let (told, gone) = (format!("send {} error", phone.device), format!("hang_up {} 4503 talk_failed", phone.device));
    eventually("told and hung up on", || has(&r.intercom, &told) && has(&r.intercom, &gone)).await;
    assert_eq!(count(&r.media.calls, "talk "), 3);
    assert!(!has(&r.intercom, &format!("send {} cf.talk_ready", phone.device)));
}

#[tokio::test]
async fn the_log_keeps_only_changes_into_and_out_of_connected() {
    let cloud = Arc::new(Cloud::default());
    let r = rig_with(Arc::clone(&cloud)).await;
    let running = r.module.running().unwrap();
    eventually("the first connect is logged", || count(&r.intercom, "log bridge_state") == 1).await;
    tokio::time::pause();
    let refusal = CloudFailure { kind: "network".into(), status: 0, text: "No cloud.".into() };
    cloud.failures.lock().unwrap().extend(std::iter::repeat_n(refusal, 10));
    *r.media.up.lock().unwrap() = false;
    while running.bridge.connected() {
        tokio::time::sleep(Duration::from_secs(1)).await; // allow-sleep: the clock is paused, so this only moves it on
    }
    *r.media.up.lock().unwrap() = true;
    while !cloud.failures.lock().unwrap().is_empty() {
        tokio::time::sleep(Duration::from_secs(1)).await; // allow-sleep: the clock is paused, so this only moves it on
    }
    assert_eq!(count(&r.intercom, "log bridge_state"), 2, "up, then the one loss, whatever the tries");
}

#[tokio::test]
async fn a_publisher_room_that_disconnects_is_noticed() {
    use livekit::prelude::{DisconnectReason, RoomEvent};
    use std::sync::atomic::{AtomicBool, Ordering};
    let (send, events) = tokio::sync::mpsc::unbounded_channel();
    let gone = Arc::new(AtomicBool::new(false));
    let watch = watch_publisher(events, Arc::clone(&gone));
    send.send(RoomEvent::Disconnected { reason: DisconnectReason::UnknownReason.into() }).unwrap();
    watch.await.unwrap();
    assert!(gone.load(Ordering::SeqCst));
}

#[tokio::test]
async fn a_feed_says_why_it_is_not_carried() {
    let r = rig().await;
    let (status, _) = r.call("PUT", "/api/admin/intercom-remote/feeds", true, Some(json!({"feeds": [{"channel": 1, "lane": 1}]})), "a").await;
    assert_eq!(status, StatusCode::OK);
    r.module.running().unwrap().bridge.pull_tracks(&[1]).await.unwrap();
    let (_, view) = r.call("GET", "/api/admin/intercom-remote", true, None, "a").await;
    assert_eq!(view["feeds"][0]["state"], "no_engine", "not the lane limit: there is no main bus");
}

/// A stand-in for the main bus: one lane, fed by the test.
fn main_bus() -> Arc<Engine> {
    let engine = Arc::new(Engine::new(FakeBackend::new()));
    let mut config = Config { enabled: true, ..Config::default() };
    config.lanes.push(LaneSpec { lane: 1, name: "Pastor".into(), source: "test".into(), device: Some("mic".into()), channel: relay_bus::config::ChannelSel::Index(0) });
    engine.apply(&config).unwrap();
    engine
}

struct Bus(Arc<Engine>);

impl relay_core::lanes::LaneBus for Bus {
    fn config(&self) -> Value {
        json!({"lanes": [{"lane": 1, "name": "Pastor"}]})
    }
    fn running(&self) -> bool {
        true
    }
    fn push(&self, _input_id: &str, _data: &[f32], _channels: usize, _rate: u32) -> bool {
        false
    }
    fn pull(&self, _output_id: &str, _frames: usize) -> Option<Vec<f32>> {
        None
    }
    fn set_status(&self, _driver: &str, _inputs: Value, _outputs: Value) {}
    fn engine(&self) -> Option<Arc<dyn std::any::Any + Send + Sync>> {
        Some(Arc::clone(&self.0) as Arc<dyn std::any::Any + Send + Sync>)
    }
}

#[tokio::test]
async fn saved_feeds_are_checked_and_carried_only_on_channels_being_heard() {
    let r = rig().await;
    let main = main_bus();
    r.host.provide("core", relay_core::lanes::LANES, Arc::new(relay_core::lanes::LanesCap(Arc::new(Bus(main)))));
    let put = |feeds: Value| r.call("PUT", "/api/admin/intercom-remote/feeds", true, Some(json!({"feeds": feeds})), "a");
    // Feeds of channels since deleted are dropped, not refused, so that the list can be saved again.
    r.host.replace_settings("intercom_remote", &json!({"feeds": [{"channel": 7, "lane": 1}, {"channel": 8, "lane": 1}]})).unwrap();
    let (status, view) = put(json!([{"channel": 8, "lane": 1}])).await;
    assert_eq!((status, view["feeds"].clone()), (StatusCode::OK, json!([])), "{view}");
    assert_eq!(put(json!("x")).await.1["error"], "Send the list of feeds.");
    assert!(put(json!([{"channel": 1, "lane": 33}])).await.1["error"].as_str().unwrap().contains("from -60 to 12 dB"));
    assert_eq!(put(json!([{"channel": 7, "lane": 1}])).await.1["error"], "That intercom channel does not exist.");
    let (status, view) = put(json!([{"channel": 1, "lane": 1, "gain_db": 99}, {"channel": 2, "lane": 2}])).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["feeds"][0], json!({"channel": 1, "lane": 1, "gain_db": 12.0, "state": "waiting", "carried": 0, "refused": 0, "dropped": 0}));
    assert_eq!(view["main_lanes"], json!([{"lane": 1, "name": "Pastor"}]));
    r.module.running().unwrap().bridge.pull_tracks(&[1]).await.unwrap();
    let (_, view) = r.call("GET", "/api/admin/intercom-remote", true, None, "a").await;
    assert_eq!((view["feeds"][0]["state"].clone(), view["feeds"][1]["state"].clone()), (json!("carried"), json!("waiting")));
    assert_eq!(view["mixer"]["outputs"][0]["channel"], 1);
    let (_, view) = put(json!([])).await;
    assert_eq!(view["feeds"], json!([]));
    assert!(r.media.mix.feed_status(1, 1).is_none(), "a removed feed stops");
}

/// Pull 20 ms after pushing each track once, as a caller's clock does, until the mix reads `want`.
async fn settles(mix: &MixBus, channel: i64, tracks: &[(&str, i16)], want: i32) -> bool {
    hears(mix, &mut Mix::new(channel), tracks, want).await
}

/// [`settles`], for any output.
async fn hears(mix: &MixBus, out: &mut Mix, tracks: &[(&str, i16)], want: i32) -> bool {
    for _ in 0..250 {
        for (key, level) in tracks {
            mix.push(key, &[*level; FRAME]);
        }
        let got = i32::from(*mix.pull_into(out).last().unwrap());
        if (got - want).abs() <= 3 {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    false
}

#[tokio::test]
async fn the_mixer_sums_clips_and_keeps_channels_apart() {
    let mix = MixBus::default();
    mix.open_channel(1);
    assert_eq!(mix.pull(1), vec![0; FRAME], "no sources is silence");
    assert!(mix.add_track(1, "1/a") && mix.add_track(1, "1/b"));
    assert!(settles(&mix, 1, &[("1/a", 1000), ("1/b", 2500)], 3500).await);
    mix.drop_track("1/b");
    assert!(settles(&mix, 1, &[("1/a", 1000)], 1000).await, "a dropped track leaves the mix");
    assert!(mix.add_track(1, "1/c") && mix.add_track(1, "1/d"));
    assert!(settles(&mix, 1, &[("1/c", 30000), ("1/d", 30000)], 32767).await, "clipped, not wrapped");
    mix.push("1/never", &[1; FRAME]);
    mix.close_channel(1);
    assert_eq!(mix.pull(1), vec![0; FRAME], "a closed channel is silence");
    mix.open_channel(2);
    mix.open_channel(3);
    assert!(mix.add_track(2, "2/a") && !mix.add_track(9, "9/a"));
    assert!(settles(&mix, 3, &[("2/a", 4000)], 0).await, "the other channel stays silent");
    assert!(settles(&mix, 2, &[("2/a", 4000)], 4000).await);
    let taken = (0..LANES).filter(|i| mix.add_track(3, &format!("3/{i}"))).count();
    assert_eq!(taken, LANES - 1, "32 lanes in all");
    mix.close();
}

#[tokio::test]
async fn main_bus_audio_reaches_a_channel_through_a_link_with_a_gain() {
    let (main, mix) = (main_bus(), MixBus::default());
    let id = input_id("test", &Some("mic".into()));
    mix.open_channel(4);
    assert!(!mix.add_feed(8, &main, 1, 0.0), "a feed needs a listened channel");
    assert!(mix.add_feed(4, &main, 1, 0.0));
    let heard = |level: f32, want: i32| {
        let (main, mix, id) = (&main, &mix, &id);
        async move {
            for _ in 0..250 {
                main.push(id, &[level; FRAME], 1, 48_000).ok();
                if (i32::from(*mix.pull(4).last().unwrap()) - want).abs() <= 8 {
                    return true;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            false
        }
    };
    assert!(heard(0.1, 3277).await);
    let carried = mix.feed_status(4, 1).unwrap();
    assert!(carried.carried > 0 && carried.dropped == 0);
    assert!(mix.add_feed(4, &main, 1, -20.0));
    assert!(heard(0.5, 1638).await, "-20 dB is a tenth");
    mix.drop_feed(4, 1);
    assert!(mix.feed_status(4, 1).is_none());
    assert!(main.status().taps.is_empty(), "the tap on the main bus is released");
}

#[tokio::test]
async fn the_migration_waits_for_another_writer_instead_of_giving_up() {
    use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode};
    let dir = std::env::temp_dir().join(format!("relay-remote-migrate-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let options = SqliteConnectOptions::new().filename(dir.join("relay.db")).create_if_missing(true).journal_mode(SqliteJournalMode::Wal);
    let pool = SqlitePoolOptions::new().max_connections(4).connect_with(options).await.unwrap();
    for sql in [
        "create table users (id integer primary key)",
        "create table intercom_devices (id integer primary key)",
        "create table intercom_sessions (id integer primary key autoincrement, device_id integer, user_id integer, via text, started_at text, ended_at text, end_reason text)",
        "create table other (n integer)",
    ] {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }
    let mut writer = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
    sqlx::query("insert into other values (1)").execute(&mut *writer).await.unwrap();
    let waiting = tokio::spawn({
        let pool = pool.clone();
        async move { relay_module_intercom_remote::store::migrate(&pool).await }
    });
    tokio::time::sleep(Duration::from_millis(200)).await; // the migration is now waiting for the lock
    writer.commit().await.unwrap();
    waiting.await.unwrap().expect("migrated");
    pool.close().await;
    std::fs::remove_dir_all(&dir).ok();
}

/// TEST-05: a save the store refused is never answered as saved, and changes nothing.
#[tokio::test]
async fn a_refused_save_is_not_reported_as_saved() {
    let r = rig().await;
    let before = r.store.all();
    r.store.refuse_next_write();
    let (code, said) = r.call("PUT", "/api/admin/intercom-remote/feeds", true, Some(serde_json::json!({"feeds": [{"channel": 1, "lane": 1}]})), "a").await;
    r.store.assert_refused(&before, code, &said);
}
