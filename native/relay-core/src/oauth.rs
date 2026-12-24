//! Signing Relay in to an account at another service (OAuth, #304, #1130), for any module. This code knows no service: a module describes one with
//! [`Provider`] (where to ask, and how to read the account's name), says what to ask for, and gets the whole life of a sign-in: start, finish, keep,
//! refresh, revoke, "needs signing in again", and the admin routes with their audit entries ([`routes`]).
//!
//! The operator presses **Connect**. Relay has no address a service can send the browser back to, so with Relay's own app the service sends it to Relay's
//! cloud (the broker, [`Urls::broker`]), which holds the app secret, does the `state` and PKCE checks of that round trip, swaps the sign-in for tokens and
//! keeps them until this install, polling with a secret only it was given, collects them once. Refreshing needs the secret too, so it goes through the
//! broker as well. A church that uses its own app signs in with OAuth 2.0 device authorization (RFC 8628) and Relay talks to the service directly. An
//! account remembers which way it was connected (`"via": "cloud"`), since its refresh token only works with the app that issued it.
//!
//! What is kept: the tokens, the account's name, the scopes and who connected it, as one JSON string in the [`SETTING`] field of the module's own settings
//! (the settings key is [`Provider::id`]). The module **must** name [`SETTING`] in its `secret_settings`, so it is sealed on disk and left out of what any
//! browser reads. [`Account::status`] never holds a token, no type here prints one, and every message is a fixed sentence: a service's own error text
//! never reaches a page or the log. A refreshed access token is kept in memory only, so config.json is not rewritten every hour.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::extract::{Request, State};
use axum::http::request::Parts;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{json, Map, Value};

use crate::gate::gate;
use crate::http::{Method, Request as Outgoing};
use crate::Host;

/// The field of the module's settings the account is kept in.
pub const SETTING: &str = "account";
pub const DEVICE_GRANT: &str = "urn:ietf:params:oauth:grant-type:device_code";
/// Refresh this many seconds before the access token runs out.
pub const EARLY: f64 = 120.0;
/// Never wait longer than this for a code to be entered, whatever the service says.
pub const MAX_WAIT: f64 = 30.0 * 60.0;
/// RFC 8628 3.5: add this to the interval when told to slow down.
pub const SLOW_DOWN: f64 = 5.0;
pub const CLOUD_DOWN: &str = "Relay's sign-in service did not answer. Try again in a minute.";
/// A reply larger than this is not read.
const LIMIT: usize = 4 * 1024 * 1024;

fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

/// Where one service's sign-in is.
#[derive(Clone, Debug, Default)]
pub struct Urls {
    /// The device authorization endpoint (RFC 8628).
    pub device: String,
    pub token: String,
    pub revoke: String,
    /// Relay's cloud for this service; `start`, `result` and `refresh` are under it.
    pub broker: String,
    /// Read with the access token to learn which account signed in.
    pub identity: String,
    /// Never ask more often than this, whatever the service says.
    pub min_interval: f64,
    /// A test's server answers over plain HTTP.
    pub plain: bool,
}

/// The account that signed in.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Identity {
    pub id: String,
    pub name: String,
}

/// One service, as its module describes it.
#[derive(Clone, Debug)]
pub struct Provider {
    /// The module's id: its settings key, the first half of its audit actions (`<id>.connect`) and its name in the log.
    pub id: &'static str,
    /// The service's name in the sentences the operator reads.
    pub name: &'static str,
    /// The traffic class every call leaves through (`Host::net()`).
    pub traffic: &'static str,
    pub timeout: Duration,
    pub urls: Urls,
    /// Read the account out of the identity reply `(status, body)`, or say in a fixed sentence why it cannot be.
    pub identity: fn(u16, &Value) -> Result<Identity, &'static str>,
}

/// A sign-in step failed. The text is a fixed sentence, safe to show the operator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fail {
    Problem(String),
    /// The service no longer accepts Relay's token (revoked, password changed, expired).
    NeedsSignIn(String),
}

impl Fail {
    pub fn problem(text: impl Into<String>) -> Self {
        Self::Problem(text.into())
    }

    pub fn message(&self) -> &str {
        match self {
            Self::Problem(m) | Self::NeedsSignIn(m) => m,
        }
    }
}

/// The church's own app (bring your own app), used with the device flow. An empty id means Relay's own app, whose secret only the broker holds.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Client {
    pub id: String,
    pub secret: String,
}

impl std::fmt::Debug for Client {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Client").field("id", &self.id).finish_non_exhaustive()
    }
}

#[derive(Clone, Default, PartialEq)]
pub struct Tokens {
    pub access_token: String,
    pub refresh_token: String,
    /// `0`: the service gave no expiry.
    pub expires_at: f64,
    pub scope: String,
    pub extra: Map<String, Value>,
}

impl std::fmt::Debug for Tokens {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tokens").field("expires_at", &self.expires_at).field("scope", &self.scope).finish_non_exhaustive()
    }
}

impl Tokens {
    fn stale(&self, at: f64) -> bool {
        self.expires_at != 0.0 && at >= self.expires_at - EARLY
    }

    fn to_json(&self) -> Value {
        json!({"access_token": self.access_token, "refresh_token": self.refresh_token, "expires_at": self.expires_at, "scope": self.scope, "extra": self.extra})
    }

    fn from_json(v: &Value) -> Option<Self> {
        let access = v.get("access_token")?.as_str().filter(|a| !a.is_empty())?;
        let get = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
        Some(Self {
            access_token: access.to_owned(),
            refresh_token: get("refresh_token"),
            expires_at: v.get("expires_at").and_then(Value::as_f64).unwrap_or(0.0),
            scope: get("scope"),
            extra: v.get("extra").and_then(Value::as_object).cloned().unwrap_or_default(),
        })
    }

    /// Tokens from a token response; a refresh that gives no new refresh token keeps the old one.
    fn from_reply(d: &Value, old: Option<&Tokens>) -> Self {
        let expires = num(&d["expires_in"], 0.0);
        let pick = |k: &str, kept: Option<&str>| d[k].as_str().filter(|s| !s.is_empty()).map(str::to_owned).or_else(|| kept.map(str::to_owned)).unwrap_or_default();
        Self {
            access_token: d["access_token"].as_str().unwrap_or("").to_owned(),
            refresh_token: pick("refresh_token", old.map(|o| o.refresh_token.as_str())),
            expires_at: if expires > 0.0 { now() + expires } else { 0.0 },
            scope: pick("scope", old.map(|o| o.scope.as_str())),
            extra: old.map_or_default(|o| o.extra.clone()),
        }
    }
}

/// What the operator is shown while Relay waits: enter `user_code` at `url` (device flow), or, through the broker (`session` set), open `url` and sign in.
/// `poll` is the secret that collects the tokens; it never leaves Relay.
#[derive(Clone, Default)]
struct Code {
    device_code: String,
    user_code: String,
    url: String,
    url_complete: String,
    expires_at: f64,
    interval: f64,
    session: String,
    poll: String,
}

/// What a poll for the operator's yes found.
enum Polled {
    Tokens(Tokens),
    Pending,
    SlowDown,
    Denied,
    Expired,
}

/// A positive number from a reply: the number, or `default` when it is missing, not a number, or not above zero.
fn num(v: &Value, default: f64) -> f64 {
    let n = match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse::<f64>().ok(),
        Value::Bool(b) => Some(f64::from(u8::from(*b))),
        _ => None,
    };
    n.filter(|n| n.is_finite() && *n > 0.0).unwrap_or(default)
}

/// The OAuth error code, a short fixed token like `invalid_grant` (never the description, which is free text).
fn err_code(d: &Value) -> String {
    let e = &d["error"];
    if e.is_object() {
        return e["code"].as_str().map(str::to_owned).or_else(|| e["code"].as_i64().map(|n| n.to_string())).unwrap_or_default().chars().take(40).collect();
    }
    let t: String = e.as_str().unwrap_or("").chars().take(40).collect();
    if !t.is_empty() && t.chars().filter(|c| *c != '_').all(char::is_alphanumeric) && t.chars().any(|c| c != '_') { t } else { String::new() }
}

struct Inner {
    raw: Option<String>,
    record: Map<String, Value>,
    tokens: Option<Tokens>,
    needs_sign_in: bool,
    code: Option<Code>,
    code_id: u64,
    message: String,
}

/// What a disconnect did, for the audit entry.
struct Disconnected {
    status: Value,
    /// `None` when there was no account to forget.
    revoked: Option<bool>,
    name: String,
    /// `false`: the account could not be forgotten, and Relay's access was left alone.
    saved: bool,
}

/// A module's one connection to its service: Connect, wait, connected, refresh, disconnect.
pub struct Account {
    host: Host,
    provider: Provider,
    client: Box<dyn Fn() -> Client + Send + Sync>,
    scopes: Box<dyn Fn() -> Vec<String> + Send + Sync>,
    on_change: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
    inner: Mutex<Inner>,
    guard: tokio::sync::Mutex<()>,
    task: Mutex<Option<tokio::task::JoinHandle<()>>>,
    /// Held across `connect` and `cancel`, so two sign-ins never both leave a wait running.
    connecting: tokio::sync::Mutex<()>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Account {
    /// `client` is the church's own app now (empty id: Relay's), `scopes` what to ask for now.
    pub fn new(host: Host, provider: Provider, client: Box<dyn Fn() -> Client + Send + Sync>, scopes: Box<dyn Fn() -> Vec<String> + Send + Sync>) -> Arc<Self> {
        Arc::new(Self {
            host,
            provider,
            client,
            scopes,
            on_change: Mutex::new(None),
            inner: Mutex::new(Inner { raw: None, record: Map::new(), tokens: None, needs_sign_in: false, code: None, code_id: 0, message: String::new() }),
            guard: tokio::sync::Mutex::new(()),
            task: Mutex::new(None),
            connecting: tokio::sync::Mutex::new(()),
        })
    }

    /// Called after connecting and disconnecting (check the service now).
    pub fn set_on_change(&self, f: Option<Arc<dyn Fn() + Send + Sync>>) {
        *lock(&self.on_change) = f;
    }

    fn audit(&self, what: &str, summary: String, target: String) {
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            let (host, action) = (self.host.clone(), format!("{}.{what}", self.provider.id));
            rt.spawn(async move { host.record(&action, &summary, &target).await });
        }
    }

    // ---------------------------------------------------------------- the calls
    /// POST `form` (or GET when `None`) to `url`, with `token` as the bearer token when there is one; `(status, JSON object)`. Also for a module's plain
    /// reads of its service.
    ///
    /// # Errors
    /// [`Fail::Problem`] when the service could not be reached.
    pub async fn call(&self, url: &str, form: Option<Vec<(String, String)>>, token: &str) -> Result<(u16, Value), Fail> {
        let name = self.provider.name;
        if !(url.starts_with("https://") || self.provider.urls.plain && url.starts_with("http://")) {
            return Err(Fail::problem(format!("{name} sign-in is not set up in this copy of Relay.")));
        }
        let unreachable = || Fail::problem(format!("Could not reach {name}."));
        let method = if form.is_some() { Method::POST } else { Method::GET };
        let mut request = Outgoing::new(method, url, self.provider.timeout, LIMIT).map_err(|_| unreachable())?;
        // Cloudflare (in front of Relay's cloud) refuses a default User-Agent with a 403, so name Relay.
        request = request.header("User-Agent", "Relay");
        if !token.is_empty() {
            request = request.header("Authorization", format!("Bearer {token}"));
        }
        if let Some(form) = form {
            let body = url::form_urlencoded::Serializer::new(String::new()).extend_pairs(form).finish();
            request = request.header("Content-Type", "application/x-www-form-urlencoded").body(body.into_bytes());
        }
        let reply = self.host.net().fetch(self.provider.traffic, request).await.map_err(|_| unreachable())?;
        let d: Value = serde_json::from_slice(&reply.body).unwrap_or(Value::Null);
        Ok((reply.status, if d.is_object() { d } else { json!({}) }))
    }

    fn broker(&self, step: &str) -> String {
        format!("{}/{step}", self.provider.urls.broker)
    }

    fn client_form(client: &Client) -> Vec<(String, String)> {
        let mut form = vec![("client_id".to_owned(), client.id.clone())];
        if !client.secret.is_empty() {
            form.push(("client_secret".to_owned(), client.secret.clone()));
        }
        form
    }

    async fn device_code(&self, client: &Client, scopes: &[String]) -> Result<Code, Fail> {
        let form = vec![("client_id".into(), client.id.clone()), ("scope".into(), scopes.join(" "))];
        let (status, d) = self.call(&self.provider.urls.device, Some(form), "").await?;
        if status != 200 || d["device_code"].as_str().is_none_or(str::is_empty) || d["user_code"].as_str().is_none_or(str::is_empty) {
            tracing::warn!("oauth: {} refused a sign-in code (HTTP {status}, {})", self.provider.id, err_code(&d));
            return Err(Fail::problem(format!("{} did not give a sign-in code. Try again in a minute.", self.provider.name)));
        }
        let s = |k: &str| d[k].as_str().unwrap_or("").to_owned();
        let url = if d["verification_url"].as_str().is_some_and(|u| !u.is_empty()) { s("verification_url") } else { s("verification_uri") };
        Ok(Code {
            device_code: s("device_code"),
            user_code: s("user_code"),
            url,
            url_complete: s("verification_uri_complete"),
            expires_at: now() + num(&d["expires_in"], 600.0).min(MAX_WAIT),
            interval: num(&d["interval"], 5.0).max(self.provider.urls.min_interval),
            ..Code::default()
        })
    }

    /// Tokens once the operator has said yes; otherwise pending, slow down, denied or expired.
    async fn poll(&self, client: &Client, code: &Code) -> Result<Polled, Fail> {
        let mut form = Self::client_form(client);
        form.push(("device_code".into(), code.device_code.clone()));
        form.push(("grant_type".into(), DEVICE_GRANT.into()));
        let (status, d) = self.call(&self.provider.urls.token, Some(form), "").await?;
        if status == 200 && d["access_token"].as_str().is_some_and(|a| !a.is_empty()) {
            return Ok(Polled::Tokens(Tokens::from_reply(&d, None)));
        }
        match err_code(&d).as_str() {
            "authorization_pending" => Ok(Polled::Pending),
            "slow_down" => Ok(Polled::SlowDown),
            "access_denied" => Ok(Polled::Denied),
            "expired_token" => Ok(Polled::Expired),
            e => {
                tracing::warn!("oauth: {} refused the sign-in (HTTP {status}, {e})", self.provider.id);
                Err(Fail::problem(format!("{} refused the sign-in. Try again.", self.provider.name)))
            }
        }
    }

    /// Ask the broker for a sign-in link; the operator opens it and the service comes back to the broker.
    async fn cloud_start(&self, scopes: &[String]) -> Result<Code, Fail> {
        let Ok((status, d)) = self.call(&self.broker("start"), Some(vec![("scopes".into(), scopes.join(" "))]), "").await else {
            return Err(Fail::problem(CLOUD_DOWN));
        };
        let s = |k: &str| d[k].as_str().unwrap_or("").to_owned();
        let (url, session, poll) = (s("url"), s("session"), s("poll"));
        if status != 201 || !url.starts_with("https://") || session.is_empty() || poll.is_empty() {
            tracing::warn!("oauth: relay-cloud did not start a {} sign-in (HTTP {status}, {})", self.provider.id, err_code(&d));
            return Err(Fail::problem(CLOUD_DOWN));
        }
        Ok(Code {
            url,
            session,
            poll,
            expires_at: now() + num(&d["expires_in"], 900.0).min(MAX_WAIT),
            interval: num(&d["interval"], 2.0).max(self.provider.urls.min_interval),
            ..Code::default()
        })
    }

    /// Like [`Self::poll`], through the broker. A failed request is pending (asked again), so a moment without network does not end the sign-in.
    async fn cloud_poll(&self, code: &Code) -> Result<Polled, Fail> {
        let form = vec![("session".to_owned(), code.session.clone()), ("poll".to_owned(), code.poll.clone())];
        let Ok((status, d)) = self.call(&self.broker("result"), Some(form), "").await else { return Ok(Polled::Pending) };
        let state = if status == 200 { d["status"].as_str().unwrap_or("") } else { "" };
        let t = &d["tokens"];
        if state == "done" && t.is_object() && t["access_token"].as_str().is_some_and(|a| !a.is_empty()) {
            return Ok(Polled::Tokens(Tokens::from_reply(t, None)));
        }
        match state {
            "denied" => Ok(Polled::Denied),
            "expired" => Ok(Polled::Expired),
            "failed" => Err(Fail::problem(format!("{} did not finish the sign-in. Press Connect to try again.", self.provider.name))),
            _ => Ok(Polled::Pending),
        }
    }

    fn sign_in_again(&self) -> Fail {
        Fail::NeedsSignIn(format!("{} needs signing in again.", self.provider.name))
    }

    /// A new access token for `tokens`, the way the account was connected.
    async fn refresh(&self, via: &str, tokens: &Tokens) -> Result<Tokens, Fail> {
        // A refresh token works only with the app that issued it: Relay's (through the broker) or the church's.
        let client = (self.client)();
        let refresh = ("refresh_token".to_owned(), tokens.refresh_token.clone());
        let (status, d) = if via == "cloud" {
            self.call(&self.broker("refresh"), Some(vec![refresh]), "").await?
        } else if !client.id.is_empty() {
            let mut form = Self::client_form(&client);
            form.push(refresh);
            form.push(("grant_type".into(), "refresh_token".into()));
            self.call(&self.provider.urls.token, Some(form), "").await?
        } else {
            return Err(self.sign_in_again()); // the church's app was removed
        };
        if status == 200 && d["access_token"].as_str().is_some_and(|a| !a.is_empty()) {
            return Ok(Tokens::from_reply(&d, Some(tokens)));
        }
        let e = err_code(&d);
        if matches!(e.as_str(), "invalid_grant" | "unauthorized_client" | "invalid_client") || status == 401 {
            return Err(self.sign_in_again());
        }
        tracing::warn!("oauth: {} refused a refresh (HTTP {status}, {e})", self.provider.id);
        Err(Fail::problem(format!("{} did not answer as expected. Relay will try again.", self.provider.name)))
    }

    /// Ask the service to forget Relay's access. Best effort: true when it said so.
    async fn revoke(&self, tokens: &Tokens) -> bool {
        let token = if tokens.refresh_token.is_empty() { &tokens.access_token } else { &tokens.refresh_token };
        matches!(self.call(&self.provider.urls.revoke, Some(vec![("token".into(), token.clone())]), "").await, Ok((200, _)))
    }

    /// The account `tokens` belong to.
    ///
    /// # Errors
    /// [`Fail::Problem`] with the fixed sentence the provider gave, or when the service could not be reached.
    pub async fn identity(&self, tokens: &Tokens) -> Result<Identity, Fail> {
        let (status, d) = self.call(&self.provider.urls.identity, None, &tokens.access_token).await?;
        (self.provider.identity)(status, &d).map_err(|why| {
            tracing::warn!("oauth: reading which {} account signed in failed (HTTP {status})", self.provider.id);
            Fail::problem(why)
        })
    }

    // ---------------------------------------------------------------- what is kept
    /// Read the stored account again when it changed (a restore, a sibling save).
    fn load(&self) {
        let raw = self.host.settings(self.provider.id).and_then(|s| s[SETTING].as_str().map(str::to_owned)).unwrap_or_default();
        let mut i = lock(&self.inner);
        if i.raw.as_deref() == Some(raw.as_str()) {
            return;
        }
        i.needs_sign_in = false;
        let rec = if raw.is_empty() {
            Map::new()
        } else if let Ok(Value::Object(o)) = serde_json::from_str::<Value>(&raw) {
            o
        } else {
            tracing::warn!("oauth: the stored {} account could not be read; it needs connecting again", self.provider.id);
            Map::new()
        };
        i.tokens = rec.get("tokens").and_then(Tokens::from_json);
        i.record = rec;
        i.raw = Some(raw);
    }

    fn store(&self, record: &Map<String, Value>) -> bool {
        let raw = if record.is_empty() { String::new() } else { serde_json::to_string(record).unwrap_or_default() };
        let saved = self.host.save_settings(self.provider.id, &json!({ SETTING: raw })).is_ok();
        if !saved {
            tracing::warn!("oauth: the {} account could not be saved", self.provider.id);
        }
        lock(&self.inner).raw = None;
        self.load();
        saved
    }

    /// [`Self::store`], only while the saved account is still `had`: one disconnected or replaced during a refresh stays so.
    fn store_over(&self, had: Option<&str>, record: &Map<String, Value>) {
        let raw = serde_json::to_string(record).unwrap_or_default();
        let done = self.host.update_settings(self.provider.id, |saved| {
            if saved[SETTING].as_str() != had {
                return Err(());
            }
            saved[SETTING] = json!(raw);
            Ok(())
        });
        if done.is_err() {
            tracing::warn!("oauth: the {} account could not be saved", self.provider.id);
        }
        lock(&self.inner).raw = None;
        self.load();
    }

    pub fn connected(&self) -> bool {
        self.load();
        lock(&self.inner).tokens.is_some()
    }

    /// For an admin page: never a token. While a sign-in waits it holds the link or code to finish it, so give it only to someone who may connect
    /// ([`Self::status_for`] does that).
    pub fn status(&self) -> Value {
        self.load();
        let i = lock(&self.inner);
        let state = if i.code.is_some() {
            "waiting"
        } else if i.tokens.is_none() {
            "disconnected"
        } else if i.needs_sign_in {
            "sign_in"
        } else {
            "connected"
        };
        let mut out = json!({"state": state, "service": self.provider.name, "message": i.message});
        if let Some(t) = &i.tokens {
            let mut scopes: Vec<&str> = t.scope.split_whitespace().collect();
            scopes.sort_unstable();
            scopes.dedup();
            let r = &i.record;
            out["account"] = json!(r.get("name").and_then(Value::as_str).unwrap_or(""));
            out["scopes"] = json!(scopes);
            out["connected_at"] = r.get("connected_at").filter(|v| v.as_i64().is_some_and(|n| n != 0)).cloned().unwrap_or(json!(0));
            out["connected_by"] = json!(r.get("connected_by").and_then(Value::as_str).unwrap_or(""));
        }
        if let Some(c) = &i.code {
            out["code"] = json!(c.user_code);
            out["url"] = json!(c.url);
            out["url_complete"] = json!(c.url_complete);
            out["expires_at"] = json!(c.expires_at);
        }
        out
    }

    /// [`Self::status`] for the caller of `request`: without `manage`, a waiting sign-in's link and code are left out, so nobody else can finish it with
    /// their own account.
    pub async fn status_for(&self, request: &Parts, manage: &str) -> Value {
        let mut out = self.status();
        if !self.host.caller(request).await.is_some_and(|c| c.can(manage)) {
            if let Some(o) = out.as_object_mut() {
                for k in ["code", "url", "url_complete", "expires_at"] {
                    o.remove(k);
                }
            }
        }
        out
    }

    /// `("warn", sentence)` when the account needs the operator; `None` while it is fine or was never connected.
    pub fn health(&self) -> Option<(&'static str, String)> {
        self.load();
        let i = lock(&self.inner);
        (i.tokens.is_some() && i.needs_sign_in).then(|| ("warn", format!("{} needs signing in again.", self.provider.name)))
    }

    /// The scopes the connected account was granted.
    pub fn granted(&self) -> Vec<String> {
        self.load();
        lock(&self.inner).tokens.as_ref().map_or_default(|t| t.scope.split_whitespace().map(str::to_owned).collect())
    }

    // ---------------------------------------------------------------- connect
    /// Start a sign-in (a link through the broker, or a device code with the church's own app) and wait for the operator to finish it. Replaces a wait
    /// already running. `actor` is kept as who connected it.
    ///
    /// # Errors
    /// [`Fail::Problem`] when the sign-in could not be started.
    pub async fn connect(self: &Arc<Self>, actor: Option<String>) -> Result<Value, Fail> {
        let _connecting = self.connecting.lock().await;
        self.end_wait().await;
        lock(&self.inner).message.clear();
        let client = (self.client)();
        let scopes = (self.scopes)();
        let code = if client.id.is_empty() { self.cloud_start(&scopes).await? } else { self.device_code(&client, &scopes).await? };
        let id = {
            let mut i = lock(&self.inner);
            i.code_id += 1;
            i.code = Some(code.clone());
            i.code_id
        };
        let me = Arc::clone(self);
        *lock(&self.task) = Some(tokio::spawn(async move { me.wait(code, client, actor, id).await }));
        Ok(self.status())
    }

    pub async fn cancel(&self) {
        let _connecting = self.connecting.lock().await;
        self.end_wait().await;
    }

    async fn end_wait(&self) {
        let task = lock(&self.task).take();
        lock(&self.inner).code = None;
        if let Some(t) = task {
            t.abort();
            let _ = t.await;
        }
    }

    /// The module is stopping: stop waiting for a sign-in.
    pub async fn close(&self) {
        self.cancel().await;
    }

    async fn wait(self: Arc<Self>, code: Code, client: Client, actor: Option<String>, id: u64) {
        let mut interval = code.interval;
        let mut ran_out = true;
        while now() < code.expires_at {
            tokio::time::sleep(Duration::from_secs_f64(interval)).await;
            let got = if code.session.is_empty() { self.poll(&client, &code).await } else { self.cloud_poll(&code).await };
            match got {
                Err(e) => {
                    e.message().clone_into(&mut lock(&self.inner).message);
                    ran_out = false;
                    break;
                }
                Ok(Polled::SlowDown) => interval += SLOW_DOWN,
                Ok(Polled::Denied) => {
                    "Sign-in was declined.".clone_into(&mut lock(&self.inner).message);
                    ran_out = false;
                    break;
                }
                Ok(Polled::Expired) => break,
                Ok(Polled::Tokens(t)) => {
                    self.connected_with(t, actor.as_deref(), if code.session.is_empty() { "device" } else { "cloud" }).await;
                    ran_out = false;
                    break;
                }
                Ok(Polled::Pending) => {}
            }
        }
        let mut i = lock(&self.inner);
        if ran_out {
            if code.session.is_empty() {
                "The code ran out before it was entered. Press Connect for a new one."
            } else {
                "The sign-in link ran out before it was used. Press Connect for a new one."
            }
            .clone_into(&mut i.message);
        }
        if i.code_id == id {
            i.code = None;
        }
    }

    async fn connected_with(&self, tokens: Tokens, actor: Option<&str>, via: &str) {
        let who = match self.identity(&tokens).await {
            Ok(w) => w,
            Err(e) => {
                e.message().clone_into(&mut lock(&self.inner).message);
                self.revoke(&tokens).await;
                return;
            }
        };
        let name = if who.name.is_empty() { who.id.clone() } else { who.name };
        let mut rec = Map::new();
        rec.insert("tokens".into(), tokens.to_json());
        rec.insert("id".into(), json!(who.id));
        rec.insert("name".into(), json!(name));
        rec.insert("via".into(), json!(via));
        rec.insert("connected_at".into(), json!(now() as i64));
        rec.insert("connected_by".into(), json!(actor.unwrap_or("")));
        let had = self.connected();
        if !self.store(&rec) {
            "Relay could not save the sign-in, so it was not kept. Check this computer's disk, then press Connect again.".clone_into(&mut lock(&self.inner).message);
            // Revoking takes back the whole grant, an account already saved included.
            if !had {
                self.revoke(&tokens).await;
            }
            return;
        }
        lock(&self.inner).message.clear();
        let service = self.provider.name;
        let summary = match actor {
            Some(a) => format!("Connected {service} (sign-in started by {a})"),
            None => format!("Connected {service}"),
        };
        self.audit("connect", summary, name.clone());
        tracing::info!("oauth: {} connected as {name}", self.provider.id);
        self.changed();
    }

    fn changed(&self) {
        let f = lock(&self.on_change).clone();
        if let Some(f) = f {
            f();
        }
    }

    // ---------------------------------------------------------------- use
    /// A current access token, refreshed when it is about to run out.
    ///
    /// # Errors
    /// [`Fail::NeedsSignIn`] when the service no longer accepts Relay, and [`Fail::Problem`] when it could not be asked (ask again next time).
    pub async fn token(&self) -> Result<String, Fail> {
        let _held = self.guard.lock().await;
        self.load();
        let (t, needs, via, had) = {
            let i = lock(&self.inner);
            (i.tokens.clone(), i.needs_sign_in, i.record.get("via").and_then(Value::as_str).unwrap_or("").to_owned(), i.raw.clone())
        };
        let Some(t) = t else { return Err(Fail::NeedsSignIn(format!("{} is not connected.", self.provider.name))) };
        if needs {
            return Err(self.sign_in_again());
        }
        if !t.stale(now()) {
            return Ok(t.access_token);
        }
        if t.refresh_token.is_empty() {
            self.signed_out();
            return Err(self.sign_in_again());
        }
        let new = self.refresh(&via, &t).await;
        // The account may have been disconnected or replaced while the service answered: what came back is not the new account's.
        self.load();
        let same = lock(&self.inner).raw == had;
        let new = match new {
            Ok(n) => n,
            Err(e) => {
                if same && matches!(e, Fail::NeedsSignIn(_)) {
                    self.signed_out();
                }
                return Err(e);
            }
        };
        if same && new.refresh_token != t.refresh_token {
            // A rotated refresh token must be kept.
            let mut rec = lock(&self.inner).record.clone();
            rec.insert("tokens".into(), new.to_json());
            self.store_over(had.as_deref(), &rec);
        }
        // Still `had` when nothing needed saving (or the save failed); a saved rotation was read back by `store_over`.
        let mut i = lock(&self.inner);
        if i.raw == had {
            i.tokens = Some(new.clone());
        }
        Ok(new.access_token)
    }

    /// The service refused a token Relay thought was good (HTTP 401): refresh before the next call, or, with nothing to refresh with, ask the operator to
    /// sign in again.
    pub fn refused(&self) {
        self.load();
        let mut i = lock(&self.inner);
        let Some(t) = i.tokens.as_mut() else { return };
        if t.refresh_token.is_empty() {
            drop(i);
            self.signed_out();
        } else {
            t.expires_at = 1.0;
        }
    }

    fn signed_out(&self) {
        let name = {
            let mut i = lock(&self.inner);
            if i.needs_sign_in {
                return;
            }
            i.needs_sign_in = true;
            i.record.get("name").and_then(Value::as_str).unwrap_or("").to_owned()
        };
        tracing::warn!("oauth: {} needs signing in again", self.provider.id);
        self.audit("signed_out", format!("{} stopped accepting Relay's sign-in", self.provider.name), name);
    }

    // ---------------------------------------------------------------- disconnect
    /// Forget the account here and ask the service to forget Relay's access.
    async fn disconnect(&self) -> Disconnected {
        self.cancel().await;
        self.load();
        let (t, name) = {
            let i = lock(&self.inner);
            (i.tokens.clone(), i.record.get("name").and_then(Value::as_str).unwrap_or("").to_owned())
        };
        if !self.store(&Map::new()) {
            "Relay could not save the change, so the account is still connected. Try Disconnect again.".clone_into(&mut lock(&self.inner).message);
            return Disconnected { status: self.status(), revoked: None, name, saved: false };
        }
        lock(&self.inner).message.clear();
        let mut revoked = None;
        if let Some(t) = t {
            let ok = self.revoke(&t).await;
            if !ok {
                lock(&self.inner).message =
                    format!("Relay forgot the account, but {} did not confirm it removed Relay's access. Remove it from the account's security settings.", self.provider.name);
            }
            revoked = Some(ok);
        }
        self.changed();
        Disconnected { status: self.status(), revoked, name, saved: true }
    }
}

// ---------------------------------------------------------------- the admin routes
#[derive(Clone)]
struct Ctx {
    account: Arc<Account>,
    manage: &'static str,
}

/// `a | b`: the keys of `a`, then those of `b` (which win).
fn merged(mut a: Value, b: Value) -> Value {
    if let (Some(a), Some(b)) = (a.as_object_mut(), b.as_object()) {
        for (k, v) in b {
            a.insert(k.clone(), v.clone());
        }
    }
    a
}

async fn status_route(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, _) = req.into_parts();
    Json(c.account.status_for(&parts, c.manage).await).into_response()
}

async fn connect_route(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, _) = req.into_parts();
    let actor = c.account.host.who(&parts).await;
    match c.account.connect(actor).await {
        Ok(out) => {
            let p = &c.account.provider;
            c.account.host.note(&parts, &format!("{}.connect_start", p.id), &format!("Started connecting {}", p.name), "", None).await;
            Json(merged(json!({"ok": true}), out)).into_response()
        }
        Err(e) => Json(merged(json!({"ok": false, "error": e.message()}), c.account.status())).into_response(),
    }
}

async fn cancel_route(State(c): State<Ctx>) -> Response {
    c.account.cancel().await;
    Json(merged(json!({"ok": true}), c.account.status())).into_response()
}

async fn disconnect_route(State(c): State<Ctx>, req: Request) -> Response {
    let (parts, _) = req.into_parts();
    let done = c.account.disconnect().await;
    if let Some(revoked) = done.revoked {
        let p = &c.account.provider;
        c.account.host.note(&parts, &format!("{}.disconnect", p.id), &format!("Disconnected {}", p.name), &done.name, Some(json!({"revoked": revoked}))).await;
    }
    Json(merged(json!({"ok": done.saved}), done.status)).into_response()
}

/// The routes core's `oauth.js` card asks, under `base` (`/api/admin/<module>/account`): the status for `view`, and Connect, Cancel and Disconnect for
/// `manage`, which the module declares with `min_role: "admin"` so only Admins and Owners hold it. Connect and Disconnect are written to the audit log.
pub fn routes(account: Arc<Account>, base: &str, view: &'static str, manage: &'static str) -> Router {
    let h = account.host.clone();
    Router::new()
        .route(base, gate(&h, view, get(status_route)))
        .route(&format!("{base}/connect"), gate(&h, manage, post(connect_route)))
        .route(&format!("{base}/cancel"), gate(&h, manage, post(cancel_route)))
        .route(&format!("{base}/disconnect"), gate(&h, manage, post(disconnect_route)))
        .with_state(Ctx { account, manage })
}
