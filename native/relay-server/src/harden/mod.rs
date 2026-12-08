//! Server hardening in the core (#691): request limits, Host and Origin checks, rate limits, connection caps, security headers, a
//! Content-Security-Policy and a log of what was refused. Built once, as layers on the axum server, for every listener (panel,
//! viewer and module ports). These are core, not a module: nothing here talks to another product.
//!
//! * [`limits`]: the numbers, read from config.json's `"security"`.
//! * [`layer`]: the request layer, applied to every router (`Server::router`).
//! * [`body`]: a request body cut off at its cap or when it stalls.
//! * [`hosts`]: the Host allow-list and the Origin rule.
//! * [`rate`]: the shared rate table. [`conns`]: connection caps. [`reject`]: the rejected-request log.
//! * [`csp`]: the Content-Security-Policy, with the hash of each inline script a page carries.

pub mod body;
pub mod conns;
pub mod csp;
pub mod hosts;
pub mod layer;
pub mod limits;
mod pages;
pub mod rate;
pub mod reject;
pub mod routes;

use std::sync::{Arc, OnceLock, RwLock};

use axum::http::HeaderMap;
use relay_core::future::BoxFuture;
use serde_json::{json, Value};

pub use limits::{Class, Limits, Rate};
pub use reject::{Rejections, Why};

/// Everything the layers share. One per server; the accounts and the Security page hold the same one.
pub struct Hardening {
    limits: RwLock<Arc<Limits>>,
    pub hosts: hosts::Hosts,
    pub rate: rate::RateTable,
    pub rejections: Arc<Rejections>,
    pub conns: Arc<conns::Conns>,
    operators: OnceLock<Operators>,
}

/// Says whether a request's headers carry an Owner's or an Admin's session. The accounts provide it once they are open.
pub type Operators = Box<dyn Fn(HeaderMap) -> BoxFuture<'static, bool> + Send + Sync>;

impl Hardening {
    pub fn new(limits: Limits) -> Arc<Self> {
        Arc::new(Self {
            limits: RwLock::new(Arc::new(limits)),
            hosts: hosts::Hosts::default(),
            rate: rate::RateTable::default(),
            rejections: Arc::new(Rejections::default()),
            conns: Arc::new(conns::Conns::default()),
            operators: OnceLock::new(),
        })
    }

    pub fn set_operators(&self, operators: Operators) {
        let _ = self.operators.set(operators);
    }

    /// False until the accounts have said how to tell.
    pub async fn is_operator(&self, headers: HeaderMap) -> bool {
        match self.operators.get() {
            Some(ask) => ask(headers).await,
            None => false,
        }
    }

    pub fn limits(&self) -> Arc<Limits> {
        self.limits.read().map_or_default(|l| Arc::clone(&l))
    }

    pub fn set_limits(&self, limits: Limits) {
        if let Ok(mut slot) = self.limits.write() {
            *slot = Arc::new(limits);
        }
    }

    /// Which protections are on, for the Security page.
    pub fn protections(&self) -> Value {
        let l = self.limits();
        json!([
            {"id": "body", "label": "Request body size", "on": true, "detail": "Counted on the stream, so a chunked body is held to the same cap."},
            {"id": "timeouts", "label": "Header, idle and body timeouts", "on": true, "detail": "A slow client is dropped."},
            {"id": "connections", "label": "Connections per address and in total", "on": true, "detail": "One client cannot hold every socket."},
            {"id": "host", "label": "Host allow-list", "on": !self.hosts.open(), "detail": "Only the addresses and names Relay knows are answered (stops DNS rebinding)."},
            {"id": "origin", "label": "Cross-site check", "on": true, "detail": "A write or websocket from another site's page is refused."},
            {"id": "rate", "label": "Rate limits", "on": true, "detail": "Sign-in, API tokens, pairing and every other route, per address."},
            {"id": "headers", "label": "Security headers", "on": true, "detail": "The same on every port."},
            {"id": "csp", "label": "Content-Security-Policy", "on": l.csp, "detail": "Only Relay's own scripts run on its pages."},
        ])
    }
}
