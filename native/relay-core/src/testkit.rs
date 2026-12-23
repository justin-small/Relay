//! Stand-ins the module tests share (feature `testkit`, which only dev-dependencies switch on; nothing shipped has it).
//!
//! * [`Store`]: a settings store kept in memory that can refuse the next write and can hold a read open, so a test sees
//!   what a page is told when nothing was saved, and whether two saves at once both stick.
//! * [`Gate`]: an [`Authorizer`] that records which permission each request asked for, and [`Gate::audit`], which holds
//!   a module's changing routes to a table.
//! * [`Alerts`]: the alert buttons as core's behave: a press on a flashing button ends it, and an alert runs out.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::future::Future;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use axum::body::Body;
use axum::http::request::Parts;
use axum::http::{Method, Request, StatusCode};
use axum::response::Response;
use axum::Router;
use serde_json::{Map, Value};
use tower::ServiceExt as _;

use crate::access::{Authorizer, Peer};
use crate::caps::AlertButtons;
use crate::error::{AppError, ErrorCode};
use crate::future::BoxFuture;
use crate::store::SettingsStore;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What a refused write is told. A test checks it never reaches a client.
pub const REFUSED: &str = "testkit: the settings store refused this write";

/// `.0` is what is saved, by settings key: a test sets it up and reads it there without being counted or refused.
#[derive(Default)]
pub struct Store(pub Mutex<HashMap<String, Value>>, Controls);

#[derive(Default)]
struct Controls {
    /// Held for every write, and across the whole of `update`, as the server's file store holds its own.
    writing: Mutex<()>,
    refuse: AtomicUsize,
    refused: AtomicUsize,
    writes: AtomicUsize,
    pause: Mutex<Option<Duration>>,
    reads: Mutex<u64>,
    read_again: Condvar,
}

impl Store {
    /// A store that already holds `saved`.
    pub fn new(saved: HashMap<String, Value>) -> Self {
        Self(Mutex::new(saved), Controls::default())
    }

    /// What is saved at `key`, `null` when nothing is. Never paused.
    pub fn get(&self, key: &str) -> Value {
        lock(&self.0).get(key).cloned().unwrap_or(Value::Null)
    }

    /// Everything saved.
    pub fn all(&self) -> HashMap<String, Value> {
        lock(&self.0).clone()
    }

    /// Set up what is saved at `key`: not a write the module made, so never refused or counted.
    pub fn put(&self, key: &str, value: Value) {
        lock(&self.0).insert(key.to_owned(), value);
    }

    /// The next write (`save`, `replace`, or an `update` that changed something) fails and changes nothing.
    pub fn refuse_next_write(&self) {
        self.refuse_writes(1);
    }

    /// The next `n` writes fail; `0` lets writes through again.
    pub fn refuse_writes(&self, n: usize) {
        self.1.refuse.store(n, Ordering::SeqCst);
    }

    /// How many writes have been refused.
    pub fn refused(&self) -> usize {
        self.1.refused.load(Ordering::SeqCst)
    }

    /// How many writes have been saved.
    pub fn writes(&self) -> usize {
        self.1.writes.load(Ordering::SeqCst)
    }

    /// What a caller must see after [`Store::refuse_next_write`]: the write was tried, the answer is not a success and
    /// does not carry the store's own words, and nothing saved has changed since `before` ([`Store::all`]).
    ///
    /// # Panics
    ///
    /// When any of those does not hold: this is a test's assertion.
    pub fn assert_refused(&self, before: &HashMap<String, Value>, status: impl Into<u16>, answer: impl std::fmt::Display) {
        let (status, answer) = (status.into(), answer.to_string());
        assert!(self.refused() > 0, "nothing tried to save: {status} {answer}");
        assert!(!(200..300).contains(&status), "a refused write was reported as saved: {status} {answer}");
        assert!(!answer.contains(REFUSED), "the store's own words reached the client: {answer}");
        assert_eq!(&self.all(), before, "a refused write changed the settings");
    }

    /// Send one save with the next write refused, and check it with [`Store::assert_refused`]. Returns the answer, so a
    /// test can hold it to the sentence the page shows.
    ///
    /// # Panics
    ///
    /// When the request cannot be made, or the refused write was not refused to the caller.
    pub async fn refuses(&self, router: Router, method: &str, uri: &str, body: &Value) -> String {
        let (before, refused) = (self.all(), self.refused());
        self.refuse_next_write();
        let answer = call(router, method, uri, body).await;
        self.refuse_writes(0);
        assert!(answer.is_some(), "{method} {uri} got no answer");
        let (status, text) = answer.unwrap_or_default();
        assert!(self.refused() > refused, "{method} {uri} did not try to save: {status} {text}");
        self.assert_refused(&before, status, &text);
        text
    }

    /// Send two saves at once, each as `(method, uri, body)` on its own task, with reads held open (see
    /// [`Store::pause_reads`]): a handler that reads, changes and saves in separate steps loses one of the two. Returns
    /// each answer's status, `0` for none. Needs a multi-threaded runtime.
    pub async fn at_once(&self, router: Router, first: (&'static str, String, Value), second: (&'static str, String, Value)) -> [u16; 2] {
        self.pause_reads(Some(Duration::from_millis(300)));
        let send = |(method, uri, body): (&'static str, String, Value)| {
            let router = router.clone();
            tokio::spawn(async move { call(router, method, &uri, &body).await.map_or(0, |r| r.0.as_u16()) })
        };
        let (one, two) = (send(first), send(second));
        let answers = [one.await.unwrap_or(0), two.await.unwrap_or(0)];
        self.pause_reads(None);
        answers
    }

    /// Run `saving` on its own task, and make `change` to what is saved at `key` from elsewhere as soon as it has read
    /// the settings and before it can save them: a save built from that read, in a step of its own, undoes the change.
    /// Deterministic where [`Store::at_once`] would depend on which request saves last. Needs a multi-threaded runtime.
    pub async fn meanwhile<F>(self: &Arc<Self>, key: &'static str, change: impl FnOnce(&mut Value) + Send + 'static, saving: F) -> Option<F::Output>
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
    {
        self.pause_reads(Some(Duration::from_millis(300)));
        let before = *lock(&self.1.reads);
        let saving = tokio::spawn(saving);
        let store = Arc::clone(self);
        let elsewhere = tokio::task::spawn_blocking(move || {
            let unread = store.1.read_again.wait_timeout_while(lock(&store.1.reads), Duration::from_secs(5), |n| *n == before);
            drop(unread.unwrap_or_else(PoisonError::into_inner));
            {
                let _writing = lock(&store.1.writing);
                change(lock(&store.0).entry(key.to_owned()).or_insert_with(|| Value::Object(Map::new())));
            }
            *lock(&store.1.reads) += 1;
            store.1.read_again.notify_all();
        });
        let answer = saving.await.ok();
        elsewhere.await.ok()?;
        self.pause_reads(None);
        answer
    }

    /// Hold each read open until another read comes, or for `longest`. Two handlers that read, change and save then both
    /// read before either saves, so one change is lost; two that go through `update` cannot, and both stick. Needs a
    /// multi-threaded runtime.
    pub fn pause_reads(&self, longest: Option<Duration>) {
        *lock(&self.1.pause) = longest;
    }

    fn take_refusal(&self) -> Result<(), AppError> {
        let one_less = |n: usize| n.checked_sub(1);
        let mut left = self.1.refuse.load(Ordering::SeqCst);
        while let Some(next) = one_less(left) {
            match self.1.refuse.compare_exchange(left, next, Ordering::SeqCst, Ordering::SeqCst) {
                Ok(_) => {
                    self.1.refused.fetch_add(1, Ordering::SeqCst);
                    return Err(AppError::new(ErrorCode::Internal).because(REFUSED));
                }
                Err(now) => left = now,
            }
        }
        self.1.writes.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    fn pause(&self) {
        let Some(longest) = *lock(&self.1.pause) else { return };
        let mut reads = lock(&self.1.reads);
        *reads += 1;
        let mine = *reads;
        self.1.read_again.notify_all();
        drop(self.1.read_again.wait_timeout_while(reads, longest, |n| *n == mine).unwrap_or_else(PoisonError::into_inner));
    }

    fn snapshot(&self, key: &str) -> Option<Value> {
        let value = lock(&self.0).get(key).cloned();
        self.pause();
        value
    }
}

impl SettingsStore for Store {
    fn read(&self, key: &str) -> Option<Value> {
        self.snapshot(key)
    }

    fn save(&self, key: &str, changes: &Value) -> Result<(), AppError> {
        let _writing = lock(&self.1.writing);
        self.take_refusal()?;
        let mut data = lock(&self.0);
        let slot = data.entry(key.to_owned()).or_insert_with(|| Value::Object(Map::new()));
        if let (Some(into), Some(from)) = (slot.as_object_mut(), changes.as_object()) {
            for (k, v) in from {
                into.insert(k.clone(), v.clone());
            }
        }
        Ok(())
    }

    fn replace(&self, key: &str, value: &Value) -> Result<(), AppError> {
        let _writing = lock(&self.1.writing);
        self.take_refusal()?;
        lock(&self.0).insert(key.to_owned(), value.clone());
        Ok(())
    }

    fn update(&self, key: &str, change: &mut dyn FnMut(&mut Value) -> bool) -> Result<(), AppError> {
        let _writing = lock(&self.1.writing);
        let mut value = self.snapshot(key).filter(Value::is_object).unwrap_or_else(|| Value::Object(Map::new()));
        if change(&mut value) {
            self.take_refusal()?;
            lock(&self.0).insert(key.to_owned(), value);
        }
        Ok(())
    }

    fn add_secret(&self, _key: &str, _field: &str) {}
}

/// One changing route and the permission it must ask for.
#[derive(Clone, Copy, Debug)]
pub struct Route {
    pub method: &'static str,
    /// As the router declares it, `{id}` and all.
    pub path: &'static str,
    pub permission: &'static str,
}

pub const fn route(method: &'static str, path: &'static str, permission: &'static str) -> Route {
    Route { method, path, permission }
}

/// Accounts for a test: the caller holds everything until told otherwise.
#[derive(Default)]
pub struct Gate {
    asked: Mutex<Vec<&'static str>>,
    /// `None`: everything.
    holds: Mutex<Option<BTreeSet<String>>>,
}

impl Gate {
    /// The caller holds these and nothing else.
    pub fn holds(&self, permissions: &[&str]) {
        *lock(&self.holds) = Some(permissions.iter().map(|p| (*p).to_owned()).collect());
    }

    pub fn holds_everything(&self) {
        *lock(&self.holds) = None;
    }

    /// What has been asked for since the last call, in order.
    pub fn asked(&self) -> Vec<&'static str> {
        std::mem::take(&mut *lock(&self.asked))
    }

    /// Send every row of `table` as someone who holds nothing: each must answer 403 having asked first for its own
    /// permission. A row with the permission `""` is one anybody may call: it must ask for none. `sources` are the files
    /// that declare the module's routes (`include_str!`): a changing route in them with no row, or a row with no route, is
    /// a problem too. Returns what is wrong, empty when nothing is.
    pub async fn audit(&self, router: Router, table: &[Route], sources: &[&str]) -> Vec<String> {
        let mut problems = Vec::new();
        self.holds(&[]);
        for row in table {
            self.asked();
            let status = call(router.clone(), row.method, &concrete(row.path), &Value::Object(Map::new())).await.map(|r| r.0);
            let asked = self.asked();
            let right = if row.permission.is_empty() {
                asked.is_empty()
            } else {
                status == Some(StatusCode::FORBIDDEN) && asked.first() == Some(&row.permission)
            };
            if !right {
                problems.push(format!("{} {}: wanted {:?}, asked {asked:?} and answered {status:?}", row.method, row.path, row.permission));
            }
        }
        self.holds_everything();
        let mut found: Vec<(String, String)> = sources.iter().flat_map(|s| changing_routes(s)).collect();
        // The longest paths take their rows first, so a path built from a variable alone cannot take another's.
        found.sort_by_key(|(_, path)| std::cmp::Reverse(path.len()));
        let mut rows: Vec<&Route> = table.iter().collect();
        for (method, path) in found {
            match rows.iter().position(|r| r.method == method && r.path.ends_with(&path)) {
                Some(at) => drop(rows.remove(at)),
                None => problems.push(format!("{method} ..{path} is not in the table")),
            }
        }
        problems.extend(rows.iter().map(|r| format!("{} {} is in the table but no router declares it", r.method, r.path)));
        problems
    }
}

impl Authorizer for Gate {
    fn require<'a>(&'a self, _request: &'a Parts, permission: &'static str) -> BoxFuture<'a, Result<(), Response>> {
        Box::pin(async move {
            lock(&self.asked).push(permission);
            if lock(&self.holds).as_ref().is_none_or(|h| h.contains(permission)) {
                return Ok(());
            }
            let mut refused = Response::new(Body::empty());
            *refused.status_mut() = StatusCode::FORBIDDEN;
            Err(refused)
        })
    }
}

/// One request with a JSON body, as a page sends it: the status and the answer's text. `None` when it could not be made
/// or answered.
pub async fn call(router: Router, method: &str, uri: &str, body: &Value) -> Option<(StatusCode, String)> {
    let method = Method::from_bytes(method.as_bytes()).ok()?;
    let mut request = Request::builder().method(method).uri(uri).header("content-type", "application/json").header("host", "relay.local:8443").body(Body::from(body.to_string())).ok()?;
    request.extensions_mut().insert(Peer([10, 0, 0, 9].into()));
    let answer = router.oneshot(request).await.ok()?;
    let status = answer.status();
    // Far more than a settings page answers with.
    let bytes = axum::body::to_bytes(answer.into_body(), 4 * 1024 * 1024).await.ok()?;
    Some((status, String::from_utf8_lossy(&bytes).into_owned()))
}

/// `/x/{id}/y` with `1` for each parameter.
fn concrete(path: &str) -> String {
    path.split('/').map(|part| if part.starts_with('{') { "1" } else { part }).collect::<Vec<_>>().join("/")
}

/// The path a `.route(` names: the literal in it, without the variable a `format!` puts in front.
fn declared_path(first: &str) -> String {
    let literal = first.split_once('"').and_then(|(_, rest)| rest.rsplit_once('"')).map_or("", |(inside, _)| inside);
    if !first.contains("format!") {
        return literal.to_owned();
    }
    let rest = match literal.strip_prefix('{') {
        Some(after) if !after.starts_with('{') => after.split_once('}').map_or(literal, |(_, rest)| rest),
        _ => literal,
    };
    rest.replace("{{", "{").replace("}}", "}")
}

/// The `(METHOD, path)` of every changing route in a source file: each `.route(path, ...)` whose handlers name
/// `post`, `put`, `patch` or `delete`.
pub fn changing_routes(source: &str) -> Vec<(String, String)> {
    let code: String = source.lines().filter(|l| !l.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n");
    let mut found = Vec::new();
    for call in code.split(".route(").skip(1) {
        // Up to the bracket that closes `.route(`.
        let mut depth = 1_usize;
        let end = call
            .char_indices()
            .find(|(_, c)| {
                match c {
                    '(' => depth += 1,
                    ')' => depth -= 1,
                    _ => {}
                }
                depth == 0
            })
            .map_or(call.len(), |(i, _)| i);
        let Some((call, _)) = call.split_at_checked(end) else { continue };
        let Some((first, handlers)) = call.split_once(',') else { continue };
        let path = declared_path(first);
        for method in ["post", "put", "patch", "delete"] {
            let named = handlers.match_indices(method).any(|(at, _)| {
                let before = handlers.get(..at).and_then(|s| s.chars().next_back());
                let after = handlers.get(at + method.len()..).and_then(|s| s.chars().next());
                before.is_none_or(|c| !c.is_alphanumeric() && c != '_') && after == Some('(')
            });
            if named {
                found.push((method.to_ascii_uppercase(), path.clone()));
            }
        }
    }
    found
}

#[derive(Default)]
struct Board {
    buttons: Vec<(String, String)>,
    /// The newest alert on each button: its number and `on`, `seen`, `cancelled` or `missed`.
    latest: BTreeMap<String, (u64, &'static str)>,
    raised: u64,
    presses: Vec<(String, String)>,
    cancels: Vec<String>,
}

/// The alert buttons.
#[derive(Default)]
pub struct Alerts(Mutex<Board>);

impl Alerts {
    /// Buttons as `(id, name)`.
    pub fn new(buttons: &[(&str, &str)]) -> Self {
        let alerts = Self::default();
        alerts.set_buttons(buttons);
        alerts
    }

    pub fn set_buttons(&self, buttons: &[(&str, &str)]) {
        lock(&self.0).buttons = buttons.iter().map(|(id, name)| ((*id).to_owned(), (*name).to_owned())).collect();
    }

    /// Every press asked for, `(button, sender)`.
    pub fn presses(&self) -> Vec<(String, String)> {
        lock(&self.0).presses.clone()
    }

    /// Every cancel asked for.
    pub fn cancels(&self) -> Vec<String> {
        lock(&self.0).cancels.clone()
    }

    pub fn flashing(&self, id: &str) -> bool {
        lock(&self.0).latest.get(id).is_some_and(|a| a.1 == "on")
    }

    /// The alert on `id` reaches its auto-stop with nobody answering.
    pub fn run_out(&self, id: &str) {
        self.end(id, "missed");
    }

    /// Somebody taps it off on a panel.
    pub fn answer(&self, id: &str) {
        self.end(id, "seen");
    }

    fn end(&self, id: &str, how: &'static str) {
        if let Some(alert) = lock(&self.0).latest.get_mut(id).filter(|a| a.1 == "on") {
            alert.1 = how;
        }
    }
}

impl AlertButtons for Alerts {
    fn buttons(&self) -> Vec<(String, String)> {
        lock(&self.0).buttons.clone()
    }

    fn exists(&self, id: &str) -> bool {
        lock(&self.0).buttons.iter().any(|b| b.0 == id)
    }

    fn is_on(&self, id: &str) -> bool {
        self.flashing(id)
    }

    fn press(&self, id: &str, sender: &str) -> bool {
        let mut board = lock(&self.0);
        board.presses.push((id.to_owned(), sender.to_owned()));
        if !board.buttons.iter().any(|b| b.0 == id) {
            return false;
        }
        if board.latest.get(id).is_some_and(|a| a.1 == "on") {
            if let Some(alert) = board.latest.get_mut(id) {
                alert.1 = "cancelled";
            }
        } else {
            board.raised += 1;
            let n = board.raised;
            board.latest.insert(id.to_owned(), (n, "on"));
        }
        true
    }

    fn cancel(&self, id: &str) -> bool {
        lock(&self.0).cancels.push(id.to_owned());
        self.end(id, "cancelled");
        self.exists(id)
    }

    fn latest(&self, id: &str) -> Option<(String, String)> {
        lock(&self.0).latest.get(id).map(|(n, state)| (n.to_string(), (*state).to_owned()))
    }
}
