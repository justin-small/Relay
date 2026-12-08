#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! Shared by the rooms and live tests: the accounts, the settings, a migrated database with a few users, and a stand-in for LiveKit's room service that
//! checks the signed token on every call, as the real one does, and keeps rooms, phones and tracks the test can look at and change.

#![allow(dead_code, reason = "a helper that not every test uses")]

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::http::request::Parts;
use axum::http::{Method, Request, StatusCode};
use axum::response::Response;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use http_body_util::BodyExt;
use relay_core::access::Caller;
use relay_core::future::BoxFuture;
use relay_core::{Authorizer, Host, Module, SettingsStore, Shutdown};
use relay_module_intercom::livekit;
use relay_module_intercom::Intercom;
use ring::hmac;
use serde_json::{json, Value};
use sqlx::sqlite::SqlitePoolOptions;
use sqlx::SqlitePool;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tower::ServiceExt;

pub struct Accounts;

fn caller_of(parts: &Parts) -> Option<Caller> {
    let id: i64 = parts.headers.get("x-user")?.to_str().ok()?.parse().ok()?;
    let perms: BTreeSet<String> = parts.headers.get("x-perms").and_then(|v| v.to_str().ok()).unwrap_or("").split(',').filter(|p| !p.is_empty()).map(str::to_owned).collect();
    Some(Caller { id, username: format!("user{id}"), name: String::new(), role: "member".into(), permissions: perms })
}

fn status(code: StatusCode) -> Response {
    let mut r = Response::new(Body::empty());
    *r.status_mut() = code;
    r
}

impl Authorizer for Accounts {
    fn require<'a>(&'a self, request: &'a Parts, permission: &'static str) -> BoxFuture<'a, Result<(), Response>> {
        Box::pin(async move {
            match caller_of(request) {
                None => Err(status(StatusCode::UNAUTHORIZED)),
                Some(c) if c.can(permission) => Ok(()),
                Some(_) => Err(status(StatusCode::FORBIDDEN)),
            }
        })
    }
    fn caller<'a>(&'a self, request: &'a Parts) -> BoxFuture<'a, Option<Caller>> {
        Box::pin(async move { caller_of(request) })
    }
    fn session<'a>(&'a self, request: &'a Parts) -> BoxFuture<'a, Option<(i64, String)>> {
        Box::pin(async move { Some((caller_of(request)?.id, request.headers.get("x-session")?.to_str().ok()?.to_owned())) })
    }
    fn user_can<'a>(&'a self, _user_id: i64, permission: &'a str) -> BoxFuture<'a, bool> {
        Box::pin(async move { permission == "intercom.use" })
    }
    fn people(&self) -> BoxFuture<'_, Option<Vec<Value>>> {
        Box::pin(async { Some(vec![json!({"id": 1, "name": "Ada Admin", "username": "ada"}), json!({"id": 2, "name": "Ben Member", "username": "ben"}), json!({"id": 3, "name": "Cy Other", "username": "cy"})]) })
    }
}

pub struct Store(Mutex<HashMap<String, Value>>);

impl SettingsStore for Store {
    fn read(&self, key: &str) -> Option<Value> {
        self.0.lock().unwrap().get(key).cloned()
    }
    fn save(&self, key: &str, changes: &Value) -> Result<(), relay_core::AppError> {
        let mut m = self.0.lock().unwrap();
        let mut cur = m.get(key).cloned().unwrap_or_else(|| json!({}));
        for (k, v) in changes.as_object().into_iter().flatten() {
            cur[k] = v.clone();
        }
        m.insert(key.to_owned(), cur);
        Ok(())
    }
    fn replace(&self, key: &str, value: &Value) -> Result<(), relay_core::AppError> {
        self.0.lock().unwrap().insert(key.to_owned(), value.clone());
        Ok(())
    }
    fn add_secret(&self, _key: &str, _field: &str) {}
}

pub const ADMIN: &str = "intercom.view,intercom.manage,intercom.use,intercom.live";
pub const MEMBER: &str = "intercom.use";

/// The module started on a real database, its key pair in a folder of its own and its LiveKit on the port given.
pub struct Rig {
    pub module: Arc<Intercom>,
    pub host: Host,
    pub pool: SqlitePool,
    pub folder: std::path::PathBuf,
}

pub async fn pool() -> SqlitePool {
    let pool = SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.expect("database");
    sqlx::raw_sql(include_str!("../../../../relay-auth/schema.sql")).execute(&pool).await.expect("core tables");
    for (id, username, name) in [(1, "ada", "Ada Admin"), (2, "ben", "Ben Member"), (3, "cy", "Cy Other")] {
        sqlx::query("insert into users (id, username, name, role, password_hash, created_at, updated_at) values (?, ?, ?, 'member', '', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')")
            .bind(id)
            .bind(username)
            .bind(name)
            .execute(&pool)
            .await
            .expect("user");
    }
    pool
}

/// The module with a stand-in LiveKit that shares its key pair. The module's own background loops talk to a port nothing listens on, so a test that
/// drives a `Rooms` of its own is not undone by them.
pub async fn with_fake() -> (Rig, Fake) {
    let folder = folder();
    let fake = Fake::start(&folder).await;
    (rig(1, folder).await, fake)
}

/// As [`with_fake`], but the module itself uses the stand-in.
pub async fn with_live_fake() -> (Rig, Fake) {
    let folder = folder();
    let fake = Fake::start(&folder).await;
    (rig(fake.port, folder).await, fake)
}

pub async fn rig(port: u16, folder: std::path::PathBuf) -> Rig {
    let pool = pool().await;
    let store = Arc::new(Store(Mutex::new(HashMap::new())));
    let host = Host::new(Shutdown::new()).with_store(store);
    host.set_authorizer(Arc::new(Accounts));
    host.provide("core", relay_core::screens::DB, Arc::new(pool.clone()));
    let module = Arc::new(Intercom::new().with_signal_port(port).with_key_folder(folder.clone()));
    module.attach(&host);
    module.start(host.clone(), json!({})).await.expect("start");
    Rig { module, host, pool, folder }
}

pub fn folder() -> std::path::PathBuf {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!("relay-intercom-{}-{}", std::process::id(), NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst)));
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).expect("folder");
    dir
}

impl Rig {
    pub async fn call(&self, method: Method, uri: &str, who: Option<(&str, &str)>, body: Option<Value>) -> (StatusCode, Value) {
        let mut req = Request::builder().method(method).uri(uri).header("content-type", "application/json").header("user-agent", "Mozilla/5.0 (iPhone)");
        if let Some((id, perms)) = who {
            req = req.header("x-user", id).header("x-perms", perms);
        }
        let req = req.body(body.map_or_else(Body::empty, |b| Body::from(b.to_string()))).unwrap();
        let res = self.module.routes().oneshot(req).await.unwrap();
        let code = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        (code, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    pub async fn admin(&self, method: Method, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
        self.call(method, uri, Some(("1", ADMIN)), body).await
    }

    /// A channel with these members `(user, can_talk, can_listen, priority)`; returns its id.
    pub async fn channel(&self, name: &str, mode: &str, max_talkers: i64, members: &[(i64, bool, bool, i64)]) -> i64 {
        let (_, made) = self.admin(Method::POST, "/api/admin/intercom/channels", Some(json!({"name": name, "mode": mode, "max_talkers": max_talkers, "latch_seconds": 30}))).await;
        let id = made["channel"]["id"].as_i64().expect("channel id");
        let members: Vec<Value> = members.iter().map(|m| json!({"user_id": m.0, "can_talk": m.1, "can_listen": m.2, "priority": m.3})).collect();
        let (code, body) = self
            .admin(Method::PUT, &format!("/api/admin/intercom/channels/{id}"), Some(json!({"version": 1, "name": name, "mode": mode, "max_talkers": max_talkers, "latch_seconds": 30, "members": members})))
            .await;
        assert_eq!(code, StatusCode::OK, "{body}");
        id
    }

    /// A phone for a user; returns `(device id, credential)`.
    pub async fn phone(&self, user: i64) -> (i64, String) {
        let (code, body) = self.call(Method::POST, "/intercom/api/phones", Some((&user.to_string(), MEMBER)), Some(json!({"name": format!("Phone {user}")}))).await;
        assert_eq!(code, StatusCode::OK, "{body}");
        (body["phone"]["id"].as_i64().expect("device id"), body["credential"].as_str().expect("credential").to_owned())
    }
}

#[derive(Clone, Debug)]
pub struct Track {
    pub sid: String,
    pub muted: bool,
}

#[derive(Clone, Debug)]
pub struct Participant {
    pub identity: String,
    pub can_subscribe: bool,
    pub can_publish: bool,
    pub tracks: Vec<Track>,
}

#[derive(Default)]
pub struct State {
    pub rooms: HashMap<String, Vec<Participant>>,
    /// Every call that was accepted: `(method, body)`.
    pub calls: Vec<(String, Value)>,
    /// Calls refused for a bad token.
    pub refused: usize,
    /// Answer every call 500 while set.
    pub broken: bool,
}

/// A LiveKit room service on a loopback port. Its API secret is the one the module wrote to its key folder.
pub struct Fake {
    pub port: u16,
    pub state: Arc<Mutex<State>>,
}

fn b64(raw: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(raw)
}

/// Whether `token` is an HS256 JWT signed with `secret`, unexpired, whose grants name the room service.
fn verified(token: &str, key: &str, secret: &str, now: i64) -> bool {
    let parts: Vec<&str> = token.split('.').collect();
    let [head, body, sig] = parts[..] else { return false };
    let mac = hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, secret.as_bytes()), format!("{head}.{body}").as_bytes());
    if b64(mac.as_ref()) != sig {
        return false;
    }
    let Some(claims) = URL_SAFE_NO_PAD.decode(body).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()) else { return false };
    claims["iss"] == key && claims["exp"].as_i64().is_some_and(|e| e > now) && claims["video"]["roomAdmin"] == json!(true)
}

impl Fake {
    /// Start it, checking tokens against the key pair in `folder` (made if it is not there yet).
    pub async fn start(folder: &std::path::Path) -> Fake {
        let (key, secret) = livekit::keys_in(folder, None).expect("keys");
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let port = listener.local_addr().unwrap().port();
        let state = Arc::new(Mutex::new(State::default()));
        let shared = Arc::clone(&state);
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else { return };
                let (state, key, secret) = (Arc::clone(&shared), key.clone(), secret.clone());
                tokio::spawn(async move {
                    let mut raw = Vec::new();
                    let mut buf = [0u8; 4096];
                    let (head_end, length) = loop {
                        let Ok(n) = socket.read(&mut buf).await else { return };
                        if n == 0 {
                            return;
                        }
                        raw.extend_from_slice(&buf[..n]);
                        if let Some(at) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                            let head = String::from_utf8_lossy(&raw[..at]).to_ascii_lowercase();
                            let length = head.lines().find_map(|l| l.strip_prefix("content-length:")).and_then(|v| v.trim().parse::<usize>().ok()).unwrap_or(0);
                            break (at + 4, length);
                        }
                    };
                    while raw.len() < head_end + length {
                        let Ok(n) = socket.read(&mut buf).await else { return };
                        if n == 0 {
                            return;
                        }
                        raw.extend_from_slice(&buf[..n]);
                    }
                    let head = String::from_utf8_lossy(&raw[..head_end]).into_owned();
                    let body: Value = serde_json::from_slice(&raw[head_end..head_end + length]).unwrap_or(Value::Null);
                    let first = head.lines().next().unwrap_or("");
                    let method = first.split(' ').nth(1).and_then(|p| p.strip_prefix("/twirp/livekit.RoomService/")).unwrap_or("").to_owned();
                    let token = head.lines().find_map(|l| l.strip_prefix("authorization: Bearer ").or_else(|| l.strip_prefix("Authorization: Bearer "))).unwrap_or("").trim().to_owned();
                    let (code, answer) = {
                        let mut s = state.lock().unwrap();
                        if !verified(&token, &key, &secret, livekit::unix_now()) {
                            s.refused += 1;
                            (401, json!({"msg": "no"}))
                        } else if s.broken {
                            (500, json!({"msg": "broken"}))
                        } else {
                            s.calls.push((method.clone(), body.clone()));
                            handle(&mut s, &method, &body)
                        }
                    };
                    let text = answer.to_string();
                    let reply = format!("HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}", text.len());
                    socket.write_all(reply.as_bytes()).await.ok();
                    socket.shutdown().await.ok();
                });
            }
        });
        Fake { port, state }
    }

    pub fn join(&self, room: &str, identity: &str, can_subscribe: bool, can_publish: bool) {
        let mut s = self.state.lock().unwrap();
        let list = s.rooms.entry(room.to_owned()).or_default();
        list.retain(|p| p.identity != identity);
        list.push(Participant { identity: identity.to_owned(), can_subscribe, can_publish, tracks: vec![] });
    }

    pub fn leave(&self, room: &str, identity: &str) {
        if let Some(list) = self.state.lock().unwrap().rooms.get_mut(room) {
            list.retain(|p| p.identity != identity);
        }
    }

    /// The phone publishes a microphone track, open (a phone that unmuted itself) or muted.
    pub fn publish(&self, room: &str, identity: &str, sid: &str, muted: bool) {
        let mut s = self.state.lock().unwrap();
        let p = s.rooms.get_mut(room).and_then(|l| l.iter_mut().find(|p| p.identity == identity)).expect("participant");
        p.tracks.retain(|t| t.sid != sid);
        p.tracks.push(Track { sid: sid.to_owned(), muted });
    }

    pub fn participant(&self, room: &str, identity: &str) -> Option<Participant> {
        self.state.lock().unwrap().rooms.get(room).and_then(|l| l.iter().find(|p| p.identity == identity).cloned())
    }

    pub fn muted(&self, room: &str, identity: &str, sid: &str) -> Option<bool> {
        self.participant(room, identity)?.tracks.iter().find(|t| t.sid == sid).map(|t| t.muted)
    }

    pub fn has_room(&self, room: &str) -> bool {
        self.state.lock().unwrap().rooms.contains_key(room)
    }

    pub fn calls(&self, method: &str) -> Vec<Value> {
        self.state.lock().unwrap().calls.iter().filter(|c| c.0 == method).map(|c| c.1.clone()).collect()
    }

    pub fn set_broken(&self, on: bool) {
        self.state.lock().unwrap().broken = on;
    }
}

fn handle(s: &mut State, method: &str, body: &Value) -> (u16, Value) {
    let room = body["room"].as_str().or_else(|| body["name"].as_str()).unwrap_or("").to_owned();
    let identity = body["identity"].as_str().unwrap_or("").to_owned();
    match method {
        "CreateRoom" => {
            s.rooms.entry(room.clone()).or_default();
            (200, json!({"name": room}))
        }
        "DeleteRoom" => {
            s.rooms.remove(&room);
            (200, json!({}))
        }
        "ListParticipants" => match s.rooms.get(&room) {
            None => (404, json!({"code": "not_found"})),
            Some(list) => {
                let out: Vec<Value> = list
                    .iter()
                    .map(|p| json!({"identity": p.identity, "permission": {"canSubscribe": p.can_subscribe, "canPublish": p.can_publish},
                                    "tracks": p.tracks.iter().map(|t| json!({"sid": t.sid, "type": "AUDIO", "muted": t.muted})).collect::<Vec<_>>()}))
                    .collect();
                (200, json!({"participants": out}))
            }
        },
        "RemoveParticipant" => match s.rooms.get_mut(&room) {
            Some(list) if list.iter().any(|p| p.identity == identity) => {
                list.retain(|p| p.identity != identity);
                (200, json!({}))
            }
            _ => (404, json!({"code": "not_found"})),
        },
        "UpdateParticipant" => match s.rooms.get_mut(&room).and_then(|l| l.iter_mut().find(|p| p.identity == identity)) {
            Some(p) => {
                p.can_subscribe = body["permission"]["canSubscribe"].as_bool().unwrap_or(false);
                p.can_publish = body["permission"]["canPublish"].as_bool().unwrap_or(false);
                (200, json!({}))
            }
            None => (404, json!({"code": "not_found"})),
        },
        "MutePublishedTrack" => {
            let sid = body["trackSid"].as_str().unwrap_or("");
            match s.rooms.get_mut(&room).and_then(|l| l.iter_mut().find(|p| p.identity == identity)).and_then(|p| p.tracks.iter_mut().find(|t| t.sid == sid)) {
                Some(t) => {
                    t.muted = body["muted"].as_bool().unwrap_or(false);
                    (200, json!({}))
                }
                None => (404, json!({"code": "not_found"})),
            }
        }
        _ => (404, json!({})),
    }
}
