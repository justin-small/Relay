//! Signing Relay in to the church's YouTube channel (`app/oauth.py`, #304, with `service.py`'s `Google` provider).
//!
//! The operator presses **Connect** and gets a link to Google's own sign-in. Relay has no address Google can send the browser back to, so Google sends it
//! to Relay's cloud (relay-cloud, `/v1/oauth/google/callback`), which holds Relay's app secret, swaps the sign-in for tokens and keeps them until this
//! install, polling with a secret only it was given, collects them once. Refreshing needs the secret too, so it goes through relay-cloud as well.
//!
//! A church that uses its own Google app signs in with OAuth 2.0 device authorization (RFC 8628): the page shows a short code to enter at
//! google.com/device, and Relay talks to Google directly with the church's client. An account remembers which way it was connected (`"via": "cloud"`),
//! since its refresh token only works with the app that issued it.
//!
//! What is kept: the tokens, the channel's name, the scopes and who connected it, as one JSON string in the module's own `account` setting, which the server
//! seals like every secret. The page reads [`Account::status`], which never holds a token. A refreshed access token is kept in memory only, so config.json is
//! not rewritten every hour. Every message here is a fixed sentence: Google's own error text never reaches a page or the log.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use relay_core::Host;
use serde_json::{json, Map, Value};

use crate::http::{Body, Http};
use crate::{now, KEY};

pub const DEVICE_GRANT: &str = "urn:ietf:params:oauth:grant-type:device_code";
/// Refresh this many seconds before the access token runs out.
pub const EARLY: f64 = 120.0;
/// Never wait longer than this for a code to be entered, whatever the service says.
pub const MAX_WAIT: f64 = 30.0 * 60.0;
/// RFC 8628 3.5: add this to the interval when told to slow down.
pub const SLOW_DOWN: f64 = 5.0;
pub const CLOUD_DOWN: &str = "Relay's sign-in service did not answer. Try again in a minute.";
pub const NAME: &str = "YouTube";

/// Where the calls go. Google's and relay-cloud's addresses are plain constants (CodeQL treats a value read from an environment variable named like OAUTH as a
/// password); a test's server answers in their place.
#[derive(Clone, Debug)]
pub struct Endpoints {
    pub api: String,
    pub device_url: String,
    pub token_url: String,
    pub revoke_url: String,
    pub cloud: String,
    /// Never ask more often than this, whatever the service says.
    pub min_interval: f64,
    /// A test's server answers over plain HTTP.
    pub plain: bool,
}

impl Default for Endpoints {
    fn default() -> Self {
        // A debug build may be pointed at relay-mock's stand-in on this computer (docs/mock-server.md). A release build has no such path.
        #[cfg(debug_assertions)]
        if let Some(base) = std::env::var("RELAY_FAKE_GOOGLE").ok().filter(|b| b.starts_with("http://127.0.0.1:")) {
            return Self {
                api: format!("{base}/youtube/v3"),
                device_url: format!("{base}/device/code"),
                token_url: format!("{base}/token"),
                revoke_url: format!("{base}/revoke"),
                cloud: format!("{base}/cloud"),
                min_interval: 1.0,
                plain: true,
            };
        }
        Self {
            api: "https://www.googleapis.com/youtube/v3".to_owned(),
            device_url: "https://oauth2.googleapis.com/device/code".to_owned(),
            token_url: "https://oauth2.googleapis.com/token".to_owned(),
            revoke_url: "https://oauth2.googleapis.com/revoke".to_owned(),
            cloud: "https://cloud.relaysystems.dev".to_owned(),
            min_interval: 1.0,
            plain: false,
        }
    }
}

impl Endpoints {
    pub fn cloud_url(&self, step: &str) -> String {
        format!("{}/v1/oauth/google/{step}", self.cloud)
    }
}

/// A sign-in step failed. The text is a fixed sentence, safe to show the operator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fail {
    Problem(String),
    /// Google no longer accepts Relay's token (revoked, password changed, expired).
    NeedsSignIn(String),
}

impl Fail {
    pub fn problem(text: impl Into<String>) -> Self {
        Self::Problem(text.into())
    }

    fn sign_in() -> Self {
        Self::NeedsSignIn(format!("{NAME} needs signing in again."))
    }

    pub fn message(&self) -> &str {
        match self {
            Self::Problem(m) | Self::NeedsSignIn(m) => m,
        }
    }
}

/// The church's own app (bring your own app), used with the device flow. An empty id means Relay's own app, whose secret only relay-cloud holds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Client {
    pub id: String,
    pub secret: String,
}

/// What the operator is shown while Relay waits: enter `user_code` at `url` (device flow), or, through relay-cloud (`session` set), open `url` and sign in.
/// `poll` is the secret that collects the tokens; it never leaves Relay.
#[derive(Clone, Debug, Default)]
pub struct Code {
    pub device_code: String,
    pub user_code: String,
    pub url: String,
    pub url_complete: String,
    pub expires_at: f64,
    pub interval: f64,
    pub session: String,
    pub poll: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tokens {
    pub access_token: String,
    pub refresh_token: String,
    /// `0`: the service gave no expiry.
    pub expires_at: f64,
    pub scope: String,
    pub extra: Map<String, Value>,
}

impl Tokens {
    pub fn stale(&self, at: f64) -> bool {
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
}

/// What a poll for the operator's yes found.
#[derive(Debug)]
pub enum Polled {
    Tokens(Tokens),
    Pending,
    SlowDown,
    Denied,
    Expired,
}

/// A positive number from a reply (`_num`): the number, or `default` when it is missing, not a number, or not above zero.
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

/// Google's sign-in: the steps of RFC 8628 and relay-cloud's, with every call out through the `youtube` traffic class.
#[derive(Clone)]
pub struct Provider {
    pub http: Http,
    pub ends: Endpoints,
}

impl Provider {
    pub fn new(http: Http, ends: Endpoints) -> Self {
        Self { http, ends }
    }

    /// POST `form` (or GET when `None`) to `url`; `(status, JSON object)`. A connection that fails is a [`Fail::Problem`].
    pub async fn call(&self, url: &str, form: Option<Vec<(String, String)>>, token: &str) -> Result<(u16, Value), Fail> {
        if !(url.starts_with("https://") || self.ends.plain && url.starts_with("http://")) {
            return Err(Fail::problem(format!("{NAME} sign-in is not set up in this copy of Relay.")));
        }
        // Cloudflare (in front of relay-cloud) refuses a default User-Agent with a 403, so name Relay.
        let mut headers = vec![("User-Agent".to_owned(), "Relay".to_owned())];
        if !token.is_empty() {
            headers.push(("Authorization".to_owned(), format!("Bearer {token}")));
        }
        let (method, body) = match form {
            Some(f) => ("POST", Body::Form(f)),
            None => ("GET", Body::None),
        };
        match self.http.request(method, url, &headers, body).await {
            Ok((status, raw)) => {
                let d: Value = serde_json::from_slice(&raw).unwrap_or(Value::Null);
                Ok((status, if d.is_object() { d } else { json!({}) }))
            }
            Err(_) => Err(Fail::problem(format!("Could not reach {NAME}."))),
        }
    }

    fn client_form(client: &Client) -> Vec<(String, String)> {
        let mut form = vec![("client_id".to_owned(), client.id.clone())];
        if !client.secret.is_empty() {
            form.push(("client_secret".to_owned(), client.secret.clone()));
        }
        form
    }

    pub async fn device_code(&self, client: &Client, scopes: &[String]) -> Result<Code, Fail> {
        let (status, d) = self.call(&self.ends.device_url, Some(vec![("client_id".into(), client.id.clone()), ("scope".into(), scopes.join(" "))]), "").await?;
        if status != 200 || d["device_code"].as_str().is_none_or(str::is_empty) || d["user_code"].as_str().is_none_or(str::is_empty) {
            tracing::warn!("oauth: google refused a sign-in code (HTTP {status}, {})", err_code(&d));
            return Err(Fail::problem(format!("{NAME} did not give a sign-in code. Try again in a minute.")));
        }
        let s = |k: &str| d[k].as_str().unwrap_or("").to_owned();
        let url = if d["verification_url"].as_str().is_some_and(|u| !u.is_empty()) { s("verification_url") } else { s("verification_uri") };
        Ok(Code {
            device_code: s("device_code"),
            user_code: s("user_code"),
            url,
            url_complete: s("verification_uri_complete"),
            expires_at: now() + num(&d["expires_in"], 600.0).min(MAX_WAIT),
            interval: num(&d["interval"], 5.0).max(self.ends.min_interval),
            ..Code::default()
        })
    }

    /// Tokens once the operator has said yes; otherwise pending, slow down, denied or expired.
    pub async fn poll(&self, client: &Client, code: &Code) -> Result<Polled, Fail> {
        let mut form = Self::client_form(client);
        form.push(("device_code".into(), code.device_code.clone()));
        form.push(("grant_type".into(), DEVICE_GRANT.into()));
        let (status, d) = self.call(&self.ends.token_url, Some(form), "").await?;
        if status == 200 && d["access_token"].as_str().is_some_and(|a| !a.is_empty()) {
            return Ok(Polled::Tokens(Self::tokens(&d, None)));
        }
        match err_code(&d).as_str() {
            "authorization_pending" => Ok(Polled::Pending),
            "slow_down" => Ok(Polled::SlowDown),
            "access_denied" => Ok(Polled::Denied),
            "expired_token" => Ok(Polled::Expired),
            e => {
                tracing::warn!("oauth: google refused the sign-in (HTTP {status}, {e})");
                Err(Fail::problem(format!("{NAME} refused the sign-in. Try again.")))
            }
        }
    }

    /// Tokens from a token response; a refresh that gives no new refresh token keeps the old one.
    pub fn tokens(d: &Value, old: Option<&Tokens>) -> Tokens {
        let expires = num(&d["expires_in"], 0.0);
        let pick = |k: &str, kept: Option<&str>| d[k].as_str().filter(|s| !s.is_empty()).map(str::to_owned).or_else(|| kept.map(str::to_owned)).unwrap_or_default();
        Tokens {
            access_token: d["access_token"].as_str().unwrap_or("").to_owned(),
            refresh_token: pick("refresh_token", old.map(|o| o.refresh_token.as_str())),
            expires_at: if expires > 0.0 { now() + expires } else { 0.0 },
            scope: pick("scope", old.map(|o| o.scope.as_str())),
            extra: old.map_or_default(|o| o.extra.clone()),
        }
    }

    pub async fn refresh(&self, client: &Client, tokens: &Tokens) -> Result<Tokens, Fail> {
        if tokens.refresh_token.is_empty() {
            return Err(Fail::sign_in());
        }
        let mut form = Self::client_form(client);
        form.push(("refresh_token".into(), tokens.refresh_token.clone()));
        form.push(("grant_type".into(), "refresh_token".into()));
        let (status, d) = self.call(&self.ends.token_url, Some(form), "").await?;
        Self::refreshed(status, &d, tokens)
    }

    fn refreshed(status: u16, d: &Value, tokens: &Tokens) -> Result<Tokens, Fail> {
        if status == 200 && d["access_token"].as_str().is_some_and(|a| !a.is_empty()) {
            return Ok(Self::tokens(d, Some(tokens)));
        }
        let e = err_code(d);
        if matches!(e.as_str(), "invalid_grant" | "unauthorized_client" | "invalid_client") || status == 401 {
            return Err(Fail::sign_in());
        }
        tracing::warn!("oauth: google refused a refresh (HTTP {status}, {e})");
        Err(Fail::problem(format!("{NAME} did not answer as expected. Relay will try again.")))
    }

    /// Ask relay-cloud for a sign-in link; the operator opens it and Google comes back to relay-cloud.
    pub async fn cloud_start(&self, scopes: &[String]) -> Result<Code, Fail> {
        let Ok((status, d)) = self.call(&self.ends.cloud_url("start"), Some(vec![("scopes".into(), scopes.join(" "))]), "").await else {
            return Err(Fail::problem(CLOUD_DOWN));
        };
        let s = |k: &str| d[k].as_str().unwrap_or("").to_owned();
        let (url, session, poll) = (s("url"), s("session"), s("poll"));
        if status != 201 || !url.starts_with("https://") || session.is_empty() || poll.is_empty() {
            tracing::warn!("oauth: relay-cloud did not start a google sign-in (HTTP {status}, {})", err_code(&d));
            return Err(Fail::problem(CLOUD_DOWN));
        }
        Ok(Code {
            url,
            session,
            poll,
            expires_at: now() + num(&d["expires_in"], 900.0).min(MAX_WAIT),
            interval: num(&d["interval"], 2.0).max(self.ends.min_interval),
            ..Code::default()
        })
    }

    /// Like [`poll`](Self::poll), through relay-cloud. A failed request is pending (asked again), so a moment without network does not end the sign-in.
    pub async fn cloud_poll(&self, code: &Code) -> Result<Polled, Fail> {
        let form = vec![("session".to_owned(), code.session.clone()), ("poll".to_owned(), code.poll.clone())];
        let Ok((status, d)) = self.call(&self.ends.cloud_url("result"), Some(form), "").await else { return Ok(Polled::Pending) };
        let state = if status == 200 { d["status"].as_str().unwrap_or("") } else { "" };
        let t = &d["tokens"];
        if state == "done" && t.is_object() && t["access_token"].as_str().is_some_and(|a| !a.is_empty()) {
            return Ok(Polled::Tokens(Self::tokens(t, None)));
        }
        match state {
            "denied" => Ok(Polled::Denied),
            "expired" => Ok(Polled::Expired),
            "failed" => Err(Fail::problem(format!("{NAME} did not finish the sign-in. Press Connect to try again."))),
            _ => Ok(Polled::Pending),
        }
    }

    pub async fn cloud_refresh(&self, tokens: &Tokens) -> Result<Tokens, Fail> {
        if tokens.refresh_token.is_empty() {
            return Err(Fail::sign_in());
        }
        let (status, d) = self.call(&self.ends.cloud_url("refresh"), Some(vec![("refresh_token".into(), tokens.refresh_token.clone())]), "").await?;
        Self::refreshed(status, &d, tokens)
    }

    /// Ask Google to forget Relay's access. Best effort: true when it said so.
    pub async fn revoke(&self, tokens: &Tokens) -> bool {
        let token = if tokens.refresh_token.is_empty() { &tokens.access_token } else { &tokens.refresh_token };
        matches!(self.call(&self.ends.revoke_url, Some(vec![("token".into(), token.clone())]), "").await, Ok((200, _)))
    }

    /// The channel that signed in, `{"id", "name"}`.
    pub async fn identity(&self, tokens: &Tokens) -> Result<Value, Fail> {
        let (status, d) = self.call(&format!("{}/channels?part=snippet&mine=true", self.ends.api), None, &tokens.access_token).await?;
        let Some(items) = d["items"].as_array().filter(|_| status == 200) else {
            tracing::warn!("youtube: reading the channel failed (HTTP {status})");
            return Err(Fail::problem("YouTube did not say which channel this is. Try again."));
        };
        let Some(ch) = items.first() else { return Err(Fail::problem("That Google account has no YouTube channel. Sign in with the church's channel.")) };
        let ch = if ch.is_object() { ch.clone() } else { json!({}) };
        let name = ch["snippet"]["title"].as_str().unwrap_or("").chars().take(120).collect::<String>();
        Ok(json!({"id": ch["id"].as_str().unwrap_or(""), "name": name}))
    }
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

/// What a disconnect did, for the route's audit entry.
pub struct Disconnected {
    pub status: Value,
    /// `None` when there was no account to forget.
    pub revoked: Option<bool>,
    pub name: String,
    /// `false`: the account could not be forgotten, and Relay's access was left alone.
    pub saved: bool,
}

/// The module's one connection to YouTube: Connect, wait, connected, refresh, disconnect.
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

    pub fn provider(&self) -> &Provider {
        &self.provider
    }

    /// Called after connecting and disconnecting (check the service now).
    pub fn set_on_change(&self, f: Option<Arc<dyn Fn() + Send + Sync>>) {
        *lock(&self.on_change) = f;
    }

    fn audit(&self, action: &'static str, summary: String, target: String) {
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            let host = self.host.clone();
            rt.spawn(async move { host.record(action, &summary, &target).await });
        }
    }

    // ---------------------------------------------------------------- what is kept
    /// Read the stored account again when it changed (a restore, a sibling save).
    fn load(&self) {
        let raw = self.host.settings(KEY).and_then(|s| s["account"].as_str().map(str::to_owned)).unwrap_or_default();
        let mut i = lock(&self.inner);
        if i.raw.as_deref() == Some(raw.as_str()) {
            return;
        }
        i.needs_sign_in = false;
        let rec = if raw.is_empty() {
            Map::new()
        } else if let Ok(Value::Object(o)) = serde_json::from_str::<Value>(&raw) { o } else {
            tracing::warn!("oauth: the stored youtube account could not be read; it needs connecting again");
            Map::new()
        };
        i.tokens = rec.get("tokens").and_then(Tokens::from_json);
        i.record = rec;
        i.raw = Some(raw);
    }

    fn store(&self, record: &Map<String, Value>) -> bool {
        let raw = if record.is_empty() { String::new() } else { serde_json::to_string(record).unwrap_or_default() };
        let saved = self.host.save_settings(KEY, &json!({"account": raw})).is_ok();
        if !saved {
            tracing::warn!("oauth: the youtube account could not be saved");
        }
        lock(&self.inner).raw = None;
        self.load();
        saved
    }

    /// [`Self::store`], only while the saved account is still `had`: one disconnected or replaced during a refresh stays so.
    fn store_over(&self, had: Option<&str>, record: &Map<String, Value>) {
        let raw = serde_json::to_string(record).unwrap_or_default();
        let done = self.host.update_settings(KEY, |saved| {
            if saved["account"].as_str() != had {
                return Err(());
            }
            saved["account"] = json!(raw);
            Ok(())
        });
        if done.is_err() {
            tracing::warn!("oauth: the youtube account could not be saved");
        }
        lock(&self.inner).raw = None;
        self.load();
    }

    pub fn connected(&self) -> bool {
        self.load();
        lock(&self.inner).tokens.is_some()
    }

    /// For the module's page: never a token.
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
        let mut out = json!({"state": state, "service": NAME, "message": i.message});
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
        if state == "waiting" {
            if let Some(c) = &i.code {
                out["code"] = json!(c.user_code);
                out["url"] = json!(c.url);
                out["url_complete"] = json!(c.url_complete);
                out["expires_at"] = json!(c.expires_at);
            }
        }
        out
    }

    /// `("warn", sentence)` when the account needs the operator; `None` while it is fine or was never connected.
    pub fn health(&self) -> Option<(&'static str, String)> {
        self.load();
        let i = lock(&self.inner);
        (i.tokens.is_some() && i.needs_sign_in).then(|| ("warn", format!("{NAME} needs signing in again.")))
    }

    /// The scopes the connected account was granted.
    pub fn granted(&self) -> Vec<String> {
        self.load();
        lock(&self.inner).tokens.as_ref().map_or_default(|t| t.scope.split_whitespace().map(str::to_owned).collect())
    }

    // ---------------------------------------------------------------- connect
    /// Start a sign-in (a link through relay-cloud, or a device code with the church's own app) and wait for the operator to finish it. Replaces a wait
    /// already running.
    pub async fn connect(self: &Arc<Self>, actor: Option<String>) -> Result<Value, Fail> {
        let _connecting = self.connecting.lock().await;
        self.end_wait().await;
        lock(&self.inner).message.clear();
        let client = (self.client)();
        let scopes = (self.scopes)();
        let code = if client.id.is_empty() { self.provider.cloud_start(&scopes).await? } else { self.provider.device_code(&client, &scopes).await? };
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

    /// The module is stopping: stop waiting for a code.
    pub async fn close(&self) {
        self.cancel().await;
    }

    async fn wait(self: Arc<Self>, code: Code, client: Client, actor: Option<String>, id: u64) {
        let mut interval = code.interval;
        let mut ran_out = true;
        while now() < code.expires_at {
            tokio::time::sleep(Duration::from_secs_f64(interval)).await;
            let got = if code.session.is_empty() { self.provider.poll(&client, &code).await } else { self.provider.cloud_poll(&code).await };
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
        {
            let mut i = lock(&self.inner);
            if ran_out {
                if code.session.is_empty() {
                    "The code ran out before it was entered. Press Connect for a new one."
                } else {
                    "The sign-in link ran out before it was used. Press Connect for a new one."
                }.clone_into(&mut i.message);
            }
            if i.code_id == id {
                i.code = None;
            }
        }
    }

    async fn connected_with(&self, tokens: Tokens, actor: Option<&str>, via: &str) {
        let who = match self.provider.identity(&tokens).await {
            Ok(w) => w,
            Err(e) => {
                e.message().clone_into(&mut lock(&self.inner).message);
                self.revoke_quietly(&tokens).await;
                return;
            }
        };
        let name = who["name"].as_str().filter(|n| !n.is_empty()).or_else(|| who["id"].as_str()).unwrap_or("").to_owned();
        let mut rec = Map::new();
        rec.insert("tokens".into(), tokens.to_json());
        rec.insert("id".into(), json!(who["id"].as_str().unwrap_or("")));
        rec.insert("name".into(), json!(name));
        rec.insert("via".into(), json!(via));
        rec.insert("connected_at".into(), json!(now() as i64));
        rec.insert("connected_by".into(), json!(actor.unwrap_or("")));
        let had = self.connected();
        if !self.store(&rec) {
            "Relay could not save the sign-in, so it was not kept. Check this computer's disk, then press Connect again.".clone_into(&mut lock(&self.inner).message);
            // Revoking takes back the whole grant, an account already saved included.
            if !had {
                self.revoke_quietly(&tokens).await;
            }
            return;
        }
        lock(&self.inner).message.clear();
        self.audit("youtube.connect", format!("Connected {NAME}"), name.clone());
        tracing::info!("oauth: youtube connected as {name}");
        self.changed();
    }

    fn changed(&self) {
        let f = lock(&self.on_change).clone();
        if let Some(f) = f {
            f();
        }
    }

    // ---------------------------------------------------------------- use
    /// A current access token, refreshed when it is about to run out. [`Fail::NeedsSignIn`] when Google no longer accepts Relay, and [`Fail::Problem`] when it
    /// could not be asked (Relay asks again next time).
    pub async fn token(&self) -> Result<String, Fail> {
        let _held = self.guard.lock().await;
        self.load();
        let (t, needs, via, had) = {
            let i = lock(&self.inner);
            (i.tokens.clone(), i.needs_sign_in, i.record.get("via").and_then(Value::as_str).unwrap_or("").to_owned(), i.raw.clone())
        };
        let Some(t) = t else { return Err(Fail::NeedsSignIn(format!("{NAME} is not connected."))) };
        if needs {
            return Err(Fail::sign_in());
        }
        if !t.stale(now()) {
            return Ok(t.access_token);
        }
        if t.refresh_token.is_empty() {
            self.signed_out();
            return Err(Fail::sign_in());
        }
        // A refresh token works only with the app that issued it: Relay's (through relay-cloud) or the church's.
        let client = (self.client)();
        let new = if via == "cloud" {
            self.provider.cloud_refresh(&t).await
        } else if !client.id.is_empty() {
            self.provider.refresh(&client, &t).await
        } else {
            Err(Fail::sign_in()) // the church's app was removed
        };
        let new = match new {
            Ok(n) => n,
            Err(e) => {
                if matches!(e, Fail::NeedsSignIn(_)) {
                    self.signed_out();
                }
                return Err(e);
            }
        };
        if new.refresh_token != t.refresh_token {
            // A rotated refresh token must be kept.
            let mut rec = lock(&self.inner).record.clone();
            rec.insert("tokens".into(), new.to_json());
            self.store_over(had.as_deref(), &rec);
        }
        lock(&self.inner).tokens = Some(new.clone());
        Ok(new.access_token)
    }

    /// Google refused a token Relay thought was good (HTTP 401): refresh before the next call, or, with nothing to refresh with, ask the operator to sign in
    /// again.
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
        tracing::warn!("oauth: youtube needs signing in again");
        self.audit("youtube.signed_out", format!("{NAME} stopped accepting Relay's sign-in"), name);
    }

    // ---------------------------------------------------------------- disconnect
    /// Forget the account here and ask Google to forget Relay's access.
    pub async fn disconnect(&self) -> Disconnected {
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
            let ok = self.revoke_quietly(&t).await;
            if !ok {
                lock(&self.inner).message = format!("Relay forgot the account, but {NAME} did not confirm it removed Relay's access. Remove it from the account's security settings.");
            }
            revoked = Some(ok);
        }
        self.changed();
        Disconnected { status: self.status(), revoked, name, saved: true }
    }

    async fn revoke_quietly(&self, t: &Tokens) -> bool {
        self.provider.revoke(t).await
    }
}
