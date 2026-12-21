//! Accounts over HTTP (#655): the sign-in, PIN, password and sign-out forms of `app/main.py`, the signed-in user's own routes
//! (`/api/admin/me*`), users, trusted devices, API tokens and the audit log. The rules are in `relay-auth`; this file is what
//! `require(...)` and the route functions of Python do: find who is asking, check the permission, answer with the fixed
//! sentence of the refusal, and write the audit entry once the change succeeded.
//!
//! The session cookie is `relay_admin`, kept as its sha256 in `sessions`. First-run setup (`/admin/setup`, `/admin/import`) is
//! in `setup.rs`.

// axum's `Response` is the error half of every helper here (the answer to send instead): that is the idiom, and each is built once.

use std::path::PathBuf;
use std::sync::Arc;

use axum::extract::{Path, Request, State};
use axum::http::header::{HeaderMap, HeaderValue, SET_COOKIE};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use relay_auth::lockout::{self, Lockout, FAIL_DELAY};
use relay_auth::{Actor, Auth, Error, NewUser, Record, Refusal, Search, User, UserChanges};
use serde_json::{json, Map, Value};
use subtle::ConstantTimeEq;

use crate::pages::Pages;
use crate::serve::Conn;

macro_rules! need {
    ($acc:expr, $who:expr, $need:expr) => {
        match $acc.user_for(&$who, &$need).await {
            Ok(u) => u,
            Err(resp) => return resp,
        }
    };
}

mod admin;
mod audit;
mod me;
mod page;
mod phones;
mod request;
mod setup;
pub mod setupcode;
mod signin;

pub use phones::routes as phone_routes;
pub use setup::{routes as first_run_routes, FirstRun};
pub use page::{home_tools, route as admin_route, shell_view, Shell};
pub(crate) use request::detail;
use request::{failure, Need, Who};

pub const ADMIN_COOKIE: &str = "relay_admin";
pub const DEVICE_COOKIE: &str = "relay_device";
const DEVICE_COOKIE_MAX_AGE: i64 = 2 * 365 * 24 * 3600;
pub const HOME_PATH: &str = "/home";
const DB_DOWN: &str = "The user database is not available. Relay is still captioning; try again in a moment.";
const SIGNIN_REQUIRED: &str = "Sign in required";
const NOT_ALLOWED: &str = "Not allowed";
const BAD_REQUEST: &str = "That request is not valid.";
const MISMATCH: &str = "The two passwords do not match.";
const BAD_API_TOKEN: &str = "That API token is not valid, has expired, or its user is turned off.";

/// What the account routes share.
pub struct Accounts {
    pub(crate) auth: Auth,
    lockout: Lockout,
    pages: Pages,
    config_path: PathBuf,
    /// Waits this long after a failed sign-in (`lockout::FAIL_DELAY`); the tests set it to nothing.
    fail_delay: std::time::Duration,
    /// Where a refused sign-in is written for the Security page (#691); unset until the server hands it over.
    rejections: std::sync::OnceLock<Arc<crate::harden::Rejections>>,
    /// The modules, which hold the parts of a phone (`devices.part.<kind>`); unset until the server hands it over.
    host: std::sync::OnceLock<relay_core::Host>,
    /// config.json with its secrets opened: the admin token and the first-run OpenAI key.
    settings: std::sync::OnceLock<Arc<relay_config::Settings>>,
    /// `RELAY_SETUP_CODE=1`, unless the server says otherwise.
    setup_code: std::sync::OnceLock<bool>,
    first_run_lock: tokio::sync::Mutex<()>,
    /// The passes out to commands being run now.
    lent: std::sync::Mutex<std::collections::HashMap<String, User>>,
}

/// What [`Accounts::lend`] gives: the credential is worth nothing once this is dropped.
pub struct Pass<'a> {
    accounts: &'a Accounts,
    credential: String,
}

impl Pass<'_> {
    pub fn credential(&self) -> &str {
        &self.credential
    }
}

impl Drop for Pass<'_> {
    fn drop(&mut self) {
        self.accounts.lent().remove(&self.credential);
    }
}

pub type Shared = Arc<Accounts>;

/// Who asked, for a route outside this file: the user and the address the audit entry names.
pub struct Caller {
    pub user: User,
    ip: String,
}

impl Accounts {
    pub fn new(auth: Auth, pages: Pages, config_path: PathBuf) -> Arc<Accounts> {
        Self::with_fail_delay(auth, pages, config_path, FAIL_DELAY)
    }

    /// As [`Accounts::new`], waiting `fail_delay` after a failed sign-in instead of `lockout::FAIL_DELAY`; the tests pass nothing.
    pub fn with_fail_delay(auth: Auth, pages: Pages, config_path: PathBuf, fail_delay: std::time::Duration) -> Arc<Accounts> {
        // The lock-outs are kept beside config.json (#691), so a restart does not forgive them.
        let lockout = match config_path.parent().filter(|d| d.is_dir()) {
            Some(dir) => Lockout::persisted(dir.join("lockouts.json")),
            None => Lockout::new(),
        };
        Arc::new(Self { auth, lockout, pages, config_path, fail_delay, rejections: std::sync::OnceLock::new(), host: std::sync::OnceLock::new(), settings: std::sync::OnceLock::new(), setup_code: std::sync::OnceLock::new(), first_run_lock: tokio::sync::Mutex::new(()), lent: std::sync::Mutex::default() })
    }

    /// Hand over the settings store, which knows the modules' secrets too; without it one is opened beside config.json.
    pub fn set_settings(&self, settings: Arc<relay_config::Settings>) {
        let _ = self.settings.set(settings);
    }

    fn settings(&self) -> &relay_config::Settings {
        self.settings.get_or_init(|| Arc::new(relay_config::Settings::new(&self.config_path)))
    }

    /// Whether this install uses a one-time setup code, instead of what `RELAY_SETUP_CODE` says.
    pub fn set_setup_code(&self, on: bool) {
        let _ = self.setup_code.set(on);
    }

    fn setup_code(&self) -> bool {
        *self.setup_code.get_or_init(setupcode::enabled_by_env)
    }

    /// Whether the headers carry a signed-in Owner's or Admin's session, who the rate limit allows more (#832).
    pub async fn is_operator(&self, headers: &axum::http::HeaderMap) -> bool {
        let token = request::Who::of(headers, None).cookie(ADMIN_COOKIE);
        self.auth.session_user(&token).await.ok().flatten().is_some_and(|u| matches!(u.role.as_str(), "owner" | "admin"))
    }

    /// The signed-in session behind the headers: its account, and the key that names it.
    pub async fn session(&self, headers: &axum::http::HeaderMap, conn: Option<crate::serve::Conn>) -> Option<(i64, String)> {
        let token = request::Who::of(headers, conn).cookie(ADMIN_COOKIE);
        let user = self.auth.session_user(&token).await.ok().flatten()?;
        Some((user.id, relay_auth::Auth::session_key(&token)))
    }

    /// Hand over the refusal log, so a sign-in refused for a lock-out shows on the Security page.
    pub fn set_rejections(&self, log: Arc<crate::harden::Rejections>) {
        let _ = self.rejections.set(log);
    }

    /// Time left on a lock-out for this address or this account (`account` is a name, or `#<id>` for a PIN), or `None`. A refusal is logged.
    fn locked_for(&self, ip: &str, account: Option<&str>, path: &str) -> Option<std::time::Duration> {
        let left = self.lockout.locked(ip).or_else(|| account.filter(|a| !a.is_empty()).and_then(|a| self.lockout.user_locked(a)));
        if left.is_some() {
            if let Some(log) = self.rejections.get() {
                log.record(crate::harden::Why::Lockout, ip, path);
            }
        }
        left
    }

    /// Who is locked out now, for the Security page: an address or `user:<name>`, and the seconds left.
    pub fn lockouts(&self) -> Vec<(String, u64)> {
        self.lockout.active().into_iter().map(|(k, left)| (k, left.as_secs())).collect()
    }

    /// How long sign-in from `ip` stays locked, if it is.
    pub fn locked(&self, ip: &str) -> Option<std::time::Duration> {
        self.lockout.locked(ip)
    }
}

impl Accounts {
    /// A pass to ask this server's own routes as `who`, good until it is dropped and only for a request that came off no socket
    /// (a command, #324).
    pub fn lend(&self, who: relay_core::access::Caller) -> Pass<'_> {
        use std::hash::{BuildHasher, Hasher};
        let random = || std::collections::hash_map::RandomState::new().build_hasher().finish();
        let credential = format!("own-{:016x}{:016x}", random(), random());
        // `permission@building` entries are what a building role adds (`User::all_permissions`).
        let mut scope = std::collections::BTreeSet::new();
        let mut in_buildings: std::collections::BTreeMap<String, std::collections::BTreeSet<String>> = std::collections::BTreeMap::new();
        for held in &who.permissions {
            let (perm, building) = held.split_once('@').map_or((held.as_str(), None), |(p, b)| (p, Some(b)));
            scope.insert(perm.to_owned());
            if let Some(b) = building {
                in_buildings.entry(b.to_owned()).or_default().insert(perm.to_owned());
            }
        }
        let user = User { id: who.id, username: who.username, name: who.name, role: who.role, disabled: false, must_change_password: false, pin_set: false, token_id: 0, scope: (who.id != 0).then_some(scope), in_buildings };
        self.lent().insert(credential.clone(), user);
        Pass { accounts: self, credential }
    }

    fn lent(&self) -> std::sync::MutexGuard<'_, std::collections::HashMap<String, User>> {
        self.lent.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn borrowed(&self, credential: &str) -> Option<User> {
        self.lent().get(credential).cloned()
    }

    async fn any_users(&self) -> Result<bool, Error> {
        Ok(self.auth.count_users().await? > 0)
    }

    async fn user_for(&self, who: &Who, need: &Need) -> Result<User, Response> {
        let user = match who.bearer() {
            Some(cred) => {
                if let Some(user) = who.own.then(|| self.borrowed(&cred)).flatten() {
                    Some(user)
                } else {
                    let Some(user) = self.auth.token_user(&cred).await.map_err(failure)? else { return Err(detail(401, BAD_API_TOKEN)) };
                    if !need.tokens {
                        return Err(detail(403, NOT_ALLOWED));
                    }
                    Some(user)
                }
            }
            None => self.auth.session_user(&who.cookie(ADMIN_COOKIE)).await.map_err(failure)?,
        };
        let user = match user {
            Some(u) => Some(u),
            None => self.setup_owner(who).await.map_err(failure)?,
        };
        let Some(user) = user else { return Err(detail(401, SIGNIN_REQUIRED)) };
        if user.must_change_password && !need.pending_ok {
            return Err(detail(403, "password_change_required"));
        }
        if need.perm.is_some_and(|p| !need.building.as_deref().map_or_else(|| user.can(p), |b| user.can_in(p, b))) {
            return Err(detail(403, NOT_ALLOWED));
        }
        Ok(user)
    }

    /// For a route that lives outside this file (the admin status stream, #656): is the caller signed in, with `perm`? The refusal is
    /// the response to send (`require(perm)` in `app/users.py`).
    pub async fn require(&self, headers: &HeaderMap, conn: Option<Conn>, perm: &'static str) -> Result<(), Response> {
        let who = Who::of(headers, conn);
        self.user_for(&who, &Need { perm: Some(perm), pending_ok: false, tokens: true, building: None }).await.map(|_| ())
    }

    /// As [`Accounts::caller`], for something that belongs to `building`: a role held there counts too.
    pub async fn caller_in(&self, headers: &HeaderMap, conn: Option<Conn>, perm: &'static str, building: &str) -> Result<Caller, Response> {
        let who = Who::of(headers, conn);
        let need = Need { perm: Some(perm), pending_ok: false, tokens: true, building: Some(building.to_owned()) };
        let user = self.user_for(&who, &need).await?;
        Ok(Caller { user, ip: who.ip })
    }

    /// The signed-in user behind a request, for a route that lives outside this file (the audio routes, #657): `perm` None is "just
    /// signed in". The refusal is the response to send. Keep the [`Caller`] to write the audit entry once the change succeeded.
    pub async fn caller(&self, headers: &HeaderMap, conn: Option<Conn>, perm: Option<&'static str>) -> Result<Caller, Response> {
        let who = Who::of(headers, conn);
        let user = self.user_for(&who, &Need { perm, pending_ok: false, tokens: true, building: None }).await?;
        Ok(Caller { user, ip: who.ip })
    }

    /// Write one audit entry for `caller` (never fails the request).
    pub async fn record(&self, caller: &Caller, action: &str, summary: &str, target: &str, detail: Option<Value>) {
        self.auth.record(action, summary, Record { actor: Some(&caller.user), target, detail: detail.as_ref(), ip: &caller.ip }).await;
    }

    /// Write one audit entry with no signed-in user: a module's own doing.
    pub async fn record_system(&self, action: &str, summary: &str, target: &str) {
        self.auth.record(action, summary, Record { actor: None, target, detail: None, ip: "" }).await;
    }

    /// `x-admin-token` is honoured only while no account exists, and then acts as an Owner with no row (id 0).
    async fn setup_owner(&self, who: &Who) -> Result<Option<User>, Error> {
        let supplied = who.headers.get("x-admin-token").and_then(|v| v.to_str().ok()).unwrap_or("");
        if supplied.is_empty() || self.any_users().await? {
            return Ok(None);
        }
        // Sealed on disk, by either server.
        let real = self.admin_token();
        if real.is_empty() || !bool::from(supplied.as_bytes().ct_eq(real.as_bytes())) {
            return Ok(None);
        }
        Ok(Some(User {
            id: 0,
            username: "setup".into(),
            name: "Setup token".into(),
            role: "owner".into(),
            disabled: false,
            must_change_password: false,
            pin_set: false,
            token_id: 0,
            scope: None,
            in_buildings: std::collections::BTreeMap::new(),
        }))
    }

    async fn note(&self, who: &Who, user: &User, action: &str, summary: &str, target: &str, detail: Option<Value>) {
        self.auth.record(action, summary, Record { actor: Some(user), target, detail: detail.as_ref(), ip: &who.ip }).await;
    }

    /// Count a failed attempt and make it cost the fixed delay; the one that starts a lock-out is written to the audit log.
    async fn fail(&self, ip: &str, account: Option<&str>) {
        tokio::time::sleep(self.fail_delay).await;
        if let Some(a) = account.filter(|a| !a.is_empty()) {
            self.lockout.user_failed(a);
        }
        if self.lockout.failed(ip) {
            let summary = format!(
                "Sign-in from this address locked for {} min after {} failed attempts",
                lockout::LOCKOUT.as_secs() / 60,
                lockout::MAX_FAILS
            );
            self.auth.record("auth.locked", &summary, Record { ip, ..Default::default() }).await;
        }
    }
}


// ---------------------------------------------------------------- the routes

/// Every route this file answers.
pub fn routes(acc: Shared) -> Router {
    Router::new()
        .route("/admin/login", post(Accounts::admin_login))
        .route("/admin/login/pin", post(Accounts::admin_login_pin))
        .route("/admin/password", post(Accounts::admin_password))
        .route("/admin/logout", post(Accounts::admin_logout))
        .route("/api/admin/me", get(Accounts::api_me))
        .route("/api/admin/me/password", post(Accounts::api_me_password))
        .route("/api/admin/me/pin", post(Accounts::api_me_pin_set).delete(Accounts::api_me_pin_clear))
        .route("/api/admin/me/tokens", get(Accounts::api_me_tokens).post(Accounts::api_me_token_create))
        .route("/api/admin/me/tokens/{id}", delete(Accounts::api_me_token_revoke))
        .route("/api/admin/tokens", get(Accounts::api_tokens))
        .route("/api/admin/tokens/{id}", delete(Accounts::api_token_revoke))
        .route("/api/admin/users", get(Accounts::api_users).post(Accounts::api_user_create))
        .route("/api/admin/users/{id}", put(Accounts::api_user_update).delete(Accounts::api_user_delete))
        .route("/api/admin/users/{id}/password", post(Accounts::api_user_password))
        .route("/api/admin/users/{id}/signout", post(Accounts::api_user_signout))
        .route("/api/admin/users/{id}/buildings", put(Accounts::api_user_buildings))
        .route("/api/admin/trusted-devices", get(Accounts::api_devices).post(Accounts::api_device_trust))
        .route("/api/admin/trusted-devices/{id}", delete(Accounts::api_device_revoke))
        .route("/api/admin/audit", get(Accounts::api_audit))
        .with_state(acc)
}
