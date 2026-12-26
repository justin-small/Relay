//! Who may call a module's routes (#662): the module names the permission a route needs, and the server's accounts decide.
//!
//! Core knows no account. It defines [`Authorizer`], which the server implements over its accounts (`relay-server`'s
//! `Accounts::require`), and (in `gate`) the helper that puts one permission in front of a route. A module declares the
//! permissions it adds ([`Permission`], Python's `Module.permissions`) and the server registers them with the role table.
//!
//! Until the server hands its accounts over, a gated route refuses everything (401): a module never runs open.

use std::net::IpAddr;

use axum::http::request::Parts;
use axum::http::HeaderMap;
use axum::response::Response;

use crate::future::BoxFuture;

/// One permission a module adds: `<area>.<action>`, the sentence the Users page shows, its group, and the lowest role that holds it
/// (`member`, `viewer`, `operator`, `admin` or `owner`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Permission {
    pub id: &'static str,
    pub label: &'static str,
    pub group: &'static str,
    pub min_role: &'static str,
}

/// Set on every request by the server's listener: the address it came from, for a module that limits a public route by client.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Peer(pub std::net::IpAddr);

/// Set on a module's admin change, so that core writes an audit entry only when the handler did not write its own.
#[derive(Clone, Debug, Default)]
pub struct Noted(std::sync::Arc<std::sync::atomic::AtomicBool>);

impl Noted {
    pub fn set(&self) {
        self.0.store(true, std::sync::atomic::Ordering::Relaxed);
    }

    #[must_use]
    pub fn is_set(&self) -> bool {
        self.0.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Say that this request changed nothing, so core writes no audit entry for it: a route that only reads but is a `POST`, to
    /// keep the checks a change gets. Never for a route that saves or sends anything.
    pub fn only_read(request: &Parts) {
        if let Some(noted) = request.extensions.get::<Self>() {
            noted.set();
        }
    }
}

/// Who is asking, for a limit or a log: `peer`, or, from a proxy on this computer (the remote access tunnel, a reverse proxy), the address it forwards
/// for. That is the **last** one of `X-Forwarded-For`: a proxy adds the address it saw at the end, and anything before it is whatever the client sent.
pub fn client_ip(peer: IpAddr, headers: &HeaderMap) -> IpAddr {
    if !peer.to_canonical().is_loopback() {
        return peer;
    }
    let last = headers.get_all("x-forwarded-for").iter().next_back().and_then(|v| v.to_str().ok()).and_then(|v| v.rsplit(',').next());
    last.and_then(|v| v.trim().parse().ok()).unwrap_or(peer)
}

/// Who made a request, as a module that keeps a person's own rows needs to know them: the account and everything its role may do.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Caller {
    pub id: i64,
    pub username: String,
    /// The display name, else empty.
    pub name: String,
    pub role: String,
    pub permissions: std::collections::BTreeSet<String>,
}

impl Caller {
    /// Church-wide. A building role's entries are `permission@building ref`, so they never match here.
    pub fn can(&self, permission: &str) -> bool {
        self.permissions.contains(permission)
    }

    /// Church-wide, or in at least one building. For what to offer someone; the route that does it still asks about the
    /// building it acts in.
    pub fn can_anywhere(&self, permission: &str) -> bool {
        self.can(permission) || self.permissions.iter().any(|p| p.split_once('@').is_some_and(|(held, _)| held == permission))
    }

    /// The name to show: the display name, else the username.
    pub fn shown(&self) -> &str {
        if self.name.is_empty() { &self.username } else { &self.name }
    }
}

pub trait Authorizer: Send + Sync + 'static {
    /// Is the caller of this request signed in (or holding an API token) with `permission`? `Err` is the response to send.
    fn require<'a>(&'a self, request: &'a Parts, permission: &'static str) -> BoxFuture<'a, Result<(), Response>>;

    /// As [`Authorizer::require`], for something that belongs to `building` (#1024): a role held there counts too. The default
    /// asks about the whole church, so nothing opens by accident.
    fn require_in<'a>(&'a self, request: &'a Parts, permission: &'static str, _building: &'a str) -> BoxFuture<'a, Result<(), Response>> {
        self.require(request, permission)
    }

    /// Write an audit entry for whoever made `request`, once the change succeeded. Never fails the request; the default writes nothing.
    fn note<'a>(&'a self, _request: &'a Parts, _action: &'a str, _summary: &'a str, _target: &'a str, _detail: Option<serde_json::Value>) -> BoxFuture<'a, ()> {
        Box::pin(async {})
    }

    /// The name of whoever made `request` (their display name, else their username), for a module that puts it in its own history. `None` when it is
    /// not known; the default knows nobody.
    fn who<'a>(&'a self, _request: &'a Parts) -> BoxFuture<'a, Option<String>> {
        Box::pin(async { None })
    }

    /// The signed-in account behind `request` (cookie or API token), or `None`. The default knows nobody.
    fn caller<'a>(&'a self, _request: &'a Parts) -> BoxFuture<'a, Option<Caller>> {
        Box::pin(async { None })
    }

    /// The browser sign-in behind `request`: the account's id, and a key that names this session and no other (never the cookie itself). It is what
    /// `caps::SESSION_ENDED` carries. `None` without a signed-in session; the default knows nobody.
    fn session<'a>(&'a self, _request: &'a Parts) -> BoxFuture<'a, Option<(i64, String)>> {
        Box::pin(async { None })
    }

    /// Whether this account (by id, not a request) holds `permission`: a module that acts on someone else's behalf (a quiet push to a person who opted in)
    /// asks it. `false` for an account that is off or unknown.
    fn user_can<'a>(&'a self, _user_id: i64, _permission: &'a str) -> BoxFuture<'a, bool> {
        Box::pin(async { false })
    }

    /// Check a username and password for a module that signs people in on its own page (the remote intercom's phones): the account's id and name.
    /// `None` for a wrong name or password and for an account that is off, so the module cannot tell them apart.
    fn password<'a>(&'a self, _username: &'a str, _password: &'a str) -> BoxFuture<'a, Option<(i64, String)>> {
        Box::pin(async { None })
    }

    /// The accounts that are turned on, `[{"id", "name"}]` (name, else username, else `#id`), for a module's page that picks a person (the audio desks'
    /// watchdog). `None` when the server cannot list them.
    fn people(&self) -> BoxFuture<'_, Option<Vec<serde_json::Value>>> {
        Box::pin(async { None })
    }

    /// Change an account's display name on behalf of whoever made `request` (they need the standing to change that account). `Err` is the sentence to show.
    fn rename_user<'a>(&'a self, _request: &'a Parts, _user_id: i64, _name: &'a str) -> BoxFuture<'a, Result<(), &'static str>> {
        Box::pin(async { Err("You cannot change that account's name.") })
    }

    /// Search the audit log (`audit.search`): `actor` is a user id or `"system"`, `kind` an area (`"crew"`) or a whole action, newest first. `None` when the
    /// server keeps no log. `{"entries": [...], "more": bool}`.
    fn audit_search<'a>(&'a self, _actor: Option<&'a str>, _kind: &'a str, _days: Option<i64>, _before: Option<i64>) -> BoxFuture<'a, Option<serde_json::Value>> {
        Box::pin(async { None })
    }

    /// Write an audit entry with no request behind it (a module acting on its own: OBS starting a stream because Start was pressed). Never fails.
    fn record<'a>(&'a self, _action: &'a str, _summary: &'a str, _target: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async {})
    }
}
