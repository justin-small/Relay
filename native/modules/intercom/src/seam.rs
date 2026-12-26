//! The intercom as a module that brings phones in from outside sees it (`relay_core::remote::IntercomSeam`, #277, #662): the same socket, sign-ins,
//! channels, talk leases and rooms the local phones use.

use std::sync::Arc;

use axum::extract::ws::WebSocket;
use relay_core::future::BoxFuture;
use relay_core::remote::{IntercomSeam, Joined, PhoneHooks, Refused};
use serde_json::{json, Value};
use sqlx::SqlitePool;

use crate::presence::Presence;
use crate::{devices, livekit, store};

/// How long the bridge's listen-only token lasts (`media.TOKEN_TTL_S`).
pub const LISTENER_TTL_S: i64 = 3600;

pub struct Seam {
    pub pool: SqlitePool,
    pub live: Arc<Presence>,
}

impl Seam {
    fn url(&self) -> String {
        format!("ws://127.0.0.1:{}", self.live.rooms().port())
    }
}

impl IntercomSeam for Seam {
    fn serve(&self, ws: WebSocket, ip: String, hooks: Arc<dyn PhoneHooks>) -> BoxFuture<'static, ()> {
        let live = Arc::clone(&self.live);
        Box::pin(async move { live.serve_remote(ws, &ip, hooks).await })
    }

    fn create_phone(&self, user: i64, name: Value, user_agent: String) -> BoxFuture<'static, Result<(String, Value), Refused>> {
        let pool = self.pool.clone();
        Box::pin(async move { devices::create(&pool, user, &name, &user_agent, &json!("web"), None).await.map_err(|e| Refused::new(e.text, e.status)) })
    }

    fn revoke_phone(&self, device: i64, actor: Option<i64>) -> BoxFuture<'static, ()> {
        let (pool, live) = (self.pool.clone(), Arc::clone(&self.live));
        Box::pin(async move {
            match devices::revoke(&pool, device, None, actor).await {
                Ok(Some((device, user))) => live.revoked(device, user).await,
                Ok(None) => {}
                Err(e) => tracing::warn!("intercom: a remote phone could not be signed out: {}", e.text),
            }
        })
    }

    fn phone_config(&self, user: i64) -> BoxFuture<'static, Vec<Value>> {
        let pool = self.pool.clone();
        Box::pin(async move { devices::phone_config(&pool, user).await.unwrap_or_default() })
    }

    fn channels(&self) -> BoxFuture<'static, Vec<Value>> {
        let pool = self.pool.clone();
        Box::pin(async move { store::channel_table(&pool).await.unwrap_or_default() })
    }

    fn send(&self, device: i64, message: &Value) {
        self.live.send_to(device, message);
    }

    fn hang_up(&self, device: i64, code: u16, reason: &'static str) {
        self.live.drop_device(device, code, reason);
    }

    fn listener(&self, channel: i64) -> BoxFuture<'static, Result<Joined, String>> {
        let (rooms, url) = (Arc::clone(self.live.rooms()), self.url());
        Box::pin(async move {
            rooms.ensure_room(channel).await.map_err(|e| e.0.to_owned())?;
            let (key, secret) = rooms.keys().map_err(|e| e.0.to_owned())?;
            let now = livekit::unix_now();
            let claims = json!({"iss": key, "sub": format!("bridge-{channel}"), "name": "Remote bridge", "nbf": now - 5, "exp": now + LISTENER_TTL_S,
                "video": {"roomJoin": true, "room": livekit::room_name(channel), "canSubscribe": true, "canPublish": false, "canPublishData": false, "hidden": true}});
            Ok(Joined { url, token: livekit::sign(&claims, &secret) })
        })
    }

    fn talker(&self, channel: i64, user: i64, device: i64) -> BoxFuture<'static, Result<Joined, String>> {
        let (rooms, url) = (Arc::clone(self.live.rooms()), self.url());
        Box::pin(async move {
            rooms.ensure_room(channel).await.map_err(|e| e.0.to_owned())?;
            let (key, secret) = rooms.keys().map_err(|e| e.0.to_owned())?;
            Ok(Joined { url, token: livekit::mint_token(&key, &secret, channel, user, device, "Remote", false, livekit::unix_now()) })
        })
    }

    fn log(&self, kind: &'static str, user: Option<i64>, device: Option<i64>, actor: Option<i64>, detail: Value) -> BoxFuture<'static, ()> {
        let pool = self.pool.clone();
        Box::pin(async move {
            let written = async {
                let mut tx = relay_core::db::write(&pool).await?;
                store::log_event(&mut tx, kind, user, device, None, actor, &detail).await?;
                tx.commit().await?;
                Ok::<_, store::Invalid>(())
            };
            if written.await.is_err() {
                tracing::warn!("intercom: could not log {kind}");
            }
        })
    }
}
