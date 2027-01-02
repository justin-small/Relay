//! The pages that are up and what ProPresenter is told (`paging.py`'s `Pager`).
//!
//! A kids worker opens their room's link, taps a child, and Relay pages that child's Check-Ins security code. How it reaches the audience screen is the
//! operator's choice (`mode`):
//!
//! * `queue`: it waits on Relay's Parent paging page until the ProPresenter operator presses Show, then Relay triggers the ProPresenter message with the
//!   code in its token;
//! * `fill`: Relay only writes the code into the message's token; the operator shows the message from ProPresenter;
//! * `auto`: Relay triggers the message at once.
//!
//! Every code that is up shares the one message: its token holds them all, oldest first. A page ends when the operator clears it, every room that
//! asked for it has tapped "Parent arrived", or its code has been up `timeout_min` minutes (a page that never reached ProPresenter does not time out).
//! Switching the module off clears the message. Pages live in memory: a restart of Relay ends them all (and may leave what ProPresenter shows as it
//! was). The screen only ever gets the code, never a name.

use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use relay_core::caps::{Failure, MessageCalls, ProMessages, PRO_MESSAGES};
use relay_core::Host;
use serde_json::{json, Value};
use tokio::sync::Notify;

use crate::settings::{self, token_hex};
use crate::KEY;

pub const MAX_PAGES: usize = 20;
/// Between codes in the token.
pub const CODE_GAP: &str = "   ";
/// How long switching off waits for ProPresenter to clear the message.
const TAKE_DOWN: Duration = Duration::from_secs(3);

/// A request that cannot be done: a fixed sentence and the HTTP status.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused {
    pub message: &'static str,
    pub status: u16,
}

impl Refused {
    pub const fn new(message: &'static str, status: u16) -> Self {
        Self { message, status }
    }
}

/// A room that paged a child with the page's code.
#[derive(Clone, Debug)]
pub struct Asker {
    pub room_id: String,
    pub room: String,
    /// The Check-Ins id, so the room's list can mark the child; never sent on.
    pub kid: String,
}

#[derive(Clone, Debug)]
pub struct Page {
    pub id: String,
    pub code: String,
    pub at: f64,
    /// Queue mode: the operator pressed Show.
    pub shown: bool,
    /// When ProPresenter first took the code; the timeout counts from here.
    pub up_at: Option<f64>,
    /// Brothers and sisters share a code, so more than one room may be waiting for the same parent.
    pub askers: Vec<Asker>,
}

impl Page {
    pub fn of_room(&self, room_id: &str) -> bool {
        self.askers.iter().any(|a| a.room_id == room_id)
    }

    /// The names of the rooms waiting, in the order they asked.
    fn rooms(&self) -> String {
        let mut names: Vec<&str> = Vec::new();
        for a in &self.askers {
            if !names.contains(&a.room.as_str()) {
                names.push(&a.room);
            }
        }
        names.join(", ")
    }
}

/// The message a code was written to, so it can be cleared after the setup changes.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Up {
    message: String,
    token: String,
    fill: bool,
}

impl Up {
    fn of(s: &Value) -> Self {
        Self { message: s["message"].as_str().unwrap_or("").to_owned(), token: s["token"].as_str().unwrap_or("").to_owned(), fill: s["mode"] == "fill" }
    }

    /// Whether writing to `next` would leave this one's code behind.
    fn left_behind_by(&self, next: &Self) -> bool {
        self.message != next.message || self.token != next.token || (self.fill && !next.fill)
    }
}

#[derive(Default)]
struct State {
    pages: Vec<Page>,
    /// The codes ProPresenter last took, `None` before the first write.
    sent: Option<String>,
    /// The message that may hold a code.
    up: Option<Up>,
    /// A write was not answered: what ProPresenter shows is not known.
    doubt: bool,
    /// The message was last shown by Relay (so ending it should hide it).
    triggered: bool,
    /// A fixed sentence: the last ProPresenter write that failed.
    error: &'static str,
    /// Write again even if the codes did not change (the setup changed).
    force: bool,
    rev: u64,
}

pub fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

pub struct Pager {
    host: Host,
    st: Mutex<State>,
    wake: Notify,
    /// One write to ProPresenter at a time.
    writing: tokio::sync::Mutex<()>,
}

impl Pager {
    pub fn new(host: Host) -> Self {
        Self { host, st: Mutex::new(State::default()), wake: Notify::new(), writing: tokio::sync::Mutex::new(()) }
    }

    fn st(&self) -> MutexGuard<'_, State> {
        self.st.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn settings(&self) -> Value {
        settings::clean_stored(&self.host.settings(KEY).unwrap_or_else(|| json!({})))
    }

    pub fn reset(&self) {
        let mut st = self.st();
        st.pages.clear();
        st.sent = None;
        st.up = None;
        st.doubt = false;
        st.triggered = false;
        st.error = "";
        st.force = false;
        st.rev += 1;
    }

    /// Let the worker tell ProPresenter now rather than on its next round.
    pub fn poke(&self) {
        self.wake.notify_one();
    }

    pub async fn woken(&self, within: Duration) {
        let _ = tokio::time::timeout(within, self.wake.notified()).await;
    }

    fn changed(&self, st: &mut State) {
        st.rev += 1;
        self.wake.notify_one();
    }

    pub fn error(&self) -> &'static str {
        self.st().error
    }

    pub fn rev(&self) -> u64 {
        self.st().rev
    }

    pub fn count(&self) -> usize {
        self.st().pages.len()
    }

    pub fn pages(&self) -> Vec<Page> {
        self.st().pages.clone()
    }

    /// Ask the next sync to write again (the message, token or way changed after something was sent).
    pub fn force_if_sent(&self) {
        let mut st = self.st();
        st.force = st.sent.is_some();
    }

    /// `shown` or `sent` only for a code ProPresenter took; `pending` while it has not.
    fn status_of(page: &Page, mode: &str, sent: Option<&str>) -> &'static str {
        if mode == "queue" && !page.shown {
            "waiting"
        } else if !sent.is_some_and(|s| s.split(CODE_GAP).any(|c| c == page.code)) {
            "pending"
        } else if mode == "fill" {
            "sent"
        } else {
            "shown"
        }
    }

    pub fn view(&self, page: &Page, now: f64, mode: &str) -> Value {
        let status = Self::status_of(page, mode, self.st().sent.as_deref());
        let room_id = page.askers.first().map_or("", |a| a.room_id.as_str());
        json!({"id": page.id, "room_id": room_id, "room": page.rooms(), "code": page.code, "age_s": (now - page.at).max(0.0) as i64, "status": status})
    }

    pub fn for_room(&self, room_id: &str) -> Vec<Page> {
        self.st().pages.iter().filter(|p| p.of_room(room_id)).cloned().collect()
    }

    /// The pages whose code goes into the ProPresenter message's token.
    fn on_screen(pages: &[Page], mode: &str) -> Vec<Page> {
        pages.iter().filter(|p| mode != "queue" || p.shown).cloned().collect()
    }

    pub fn codes(&self, mode: &str) -> String {
        let st = self.st();
        Self::on_screen(&st.pages, mode).iter().map(|p| p.code.as_str()).collect::<Vec<_>>().join(CODE_GAP)
    }

    /// The token text ProPresenter last took: `None` before it has taken any, and while a write is unanswered. Taken is
    /// not seen: nothing says what a screen shows.
    pub fn accepted(&self) -> Option<String> {
        let st = self.st();
        st.sent.clone().filter(|_| !st.doubt)
    }

    /// A write was not answered, so the token may hold the old text or the new.
    pub fn unanswered(&self) -> bool {
        self.st().doubt
    }

    // -- what people do ----------------------------------------------------------------------------------------------
    /// A kids worker paged `kid` (`{"id", "code"}`) from `room`. The same code already up is that page, which this room then also waits on.
    /// `fresh` is true when the page is new to this room.
    pub fn page(&self, room: &Value, kid: &Value) -> Result<(Page, bool), Refused> {
        let code = kid["code"].as_str().unwrap_or("");
        let text = |v: &Value| v.as_str().unwrap_or("").to_owned();
        let asker = Asker { room_id: text(&room["id"]), room: text(&room["name"]), kid: text(&kid["id"]) };
        let mut st = self.st();
        if let Some(p) = st.pages.iter_mut().find(|p| p.code == code) {
            let fresh = !p.of_room(&asker.room_id);
            let added = !p.askers.iter().any(|a| a.room_id == asker.room_id && a.kid == asker.kid);
            if added {
                p.askers.push(asker);
            }
            let p = p.clone();
            if added {
                self.changed(&mut st);
            }
            return Ok((p, fresh));
        }
        if st.pages.len() >= MAX_PAGES {
            return Err(Refused::new("Too many parents are being paged right now. Try again when one has arrived.", 429));
        }
        let p = Page { id: token_hex(4), code: code.to_owned(), at: now(), shown: false, up_at: None, askers: vec![asker] };
        st.pages.push(p.clone());
        self.changed(&mut st);
        Ok((p, true))
    }

    pub fn show(&self, pid: &str) -> Result<Page, Refused> {
        let mut st = self.st();
        let Some(p) = st.pages.iter_mut().find(|p| p.id == pid) else { return Err(ENDED) };
        p.shown = true;
        let p = p.clone();
        self.changed(&mut st);
        Ok(p)
    }

    /// End one page. With `room_id`, only that room is done with it: the page stays while another room waits.
    pub fn end(&self, pid: &str, room_id: Option<&str>) -> Result<Page, Refused> {
        let mut st = self.st();
        let Some(i) = st.pages.iter().position(|p| p.id == pid) else { return Err(ENDED) };
        let Some(page) = st.pages.get_mut(i) else { return Err(ENDED) };
        if let Some(r) = room_id {
            if !page.of_room(r) {
                return Err(ENDED);
            }
            page.askers.retain(|a| a.room_id != r);
        }
        let done = room_id.is_none() || page.askers.is_empty();
        let p = if done { st.pages.remove(i) } else { page.clone() };
        self.changed(&mut st);
        Ok(p)
    }

    pub fn end_all(&self) -> usize {
        let mut st = self.st();
        let n = st.pages.len();
        st.pages.clear();
        self.changed(&mut st);
        n
    }

    pub fn end_room(&self, room_id: &str) {
        let mut st = self.st();
        if !st.pages.iter().any(|p| p.of_room(room_id)) {
            return;
        }
        for p in &mut st.pages {
            p.askers.retain(|a| a.room_id != room_id);
        }
        st.pages.retain(|p| !p.askers.is_empty());
        self.changed(&mut st);
    }

    /// Take down every page whose code has been up for `timeout_min` minutes (never when that is 0). Returns how many.
    pub fn expire_at(&self, now: f64) -> usize {
        let minutes = self.settings()["timeout_min"].as_i64().unwrap_or(0);
        if minutes == 0 {
            return 0;
        }
        let mut st = self.st();
        let before = st.pages.len();
        st.pages.retain(|p| p.up_at.is_none_or(|up| now - up < (minutes * 60) as f64));
        let gone = before - st.pages.len();
        if gone > 0 {
            self.changed(&mut st);
        }
        gone
    }

    // -- ProPresenter ------------------------------------------------------------------------------------------------
    /// Tell ProPresenter what should be up, if that changed since it was last told.
    pub async fn sync(&self) {
        let _one = self.writing.lock().await;
        let s = self.settings();
        let mode = s["mode"].as_str().unwrap_or("queue").to_owned();
        let codes = self.codes(&mode);
        let target = Up::of(&s);
        let old = self.st().up.clone().filter(|up| up.left_behind_by(&target));
        if let Some(old) = old {
            // The setup changed: clear the message the code is in before writing another.
            match self.retire(&old).await {
                Ok(()) => self.forget_up(),
                // It refused (renamed or deleted there): it cannot be cleared, and must not block the new one.
                Err(Fault::Pro(f)) if f.kind == "http" => self.forget_up(),
                Err(e) => return self.failed(&e),
            }
            if codes.is_empty() {
                return;
            }
        }
        let before = {
            let mut st = self.st();
            if !st.doubt {
                if st.sent.is_none() && codes.is_empty() {
                    st.error = ""; // Nothing was ever sent and nothing is up: leave ProPresenter alone.
                    return;
                }
                if st.sent.as_deref() == Some(codes.as_str()) && st.error.is_empty() && !st.force {
                    Self::mark_up(&mut st);
                    return;
                }
            }
            let before = st.up.clone();
            if !codes.is_empty() {
                st.up = Some(target); // Before the write: switching off may cut it short.
            }
            before
        };
        match self.write(&s, &codes).await {
            Ok(()) => {
                let mut st = self.st();
                if codes.is_empty() {
                    st.up = None;
                }
                st.sent = Some(codes);
                st.doubt = false;
                st.error = "";
                st.force = false;
                Self::mark_up(&mut st);
                st.rev += 1;
            }
            Err(e) => {
                if e.reached_nothing() {
                    self.st().up = before;
                } else {
                    self.st().doubt = true;
                }
                self.failed(&e);
            }
        }
    }

    /// Start the timeout of each page whose code ProPresenter has.
    fn mark_up(st: &mut State) {
        let State { pages, sent, .. } = st;
        let Some(sent) = sent.as_deref() else { return };
        let at = now();
        for p in pages {
            if p.up_at.is_none() && sent.split(CODE_GAP).any(|c| c == p.code) {
                p.up_at = Some(at);
            }
        }
    }

    fn failed(&self, e: &Fault) {
        let why = e.sentence();
        tracing::warn!("parent paging: ProPresenter was not updated: {why}");
        let mut st = self.st();
        st.error = why;
        st.rev += 1;
    }

    fn forget_up(&self) {
        let mut st = self.st();
        st.up = None;
        st.sent = None;
        st.doubt = false;
        st.force = false;
        st.triggered = false;
        st.error = "";
        st.rev += 1;
    }

    /// Empty and hide the message `up`.
    async fn retire(&self, up: &Up) -> Result<(), Fault> {
        let pp = self.messages()?;
        let calls: &dyn MessageCalls = &*pp.0;
        let mid = format!("/v1/message/{}", quote(&up.message));
        if up.fill {
            let msg = calls.read(mid.clone()).await?;
            calls.put(mid.clone(), with_token(&msg, &up.token, "")?).await?;
        }
        calls.action(format!("{mid}/clear")).await?;
        Ok(())
    }

    /// Switching off: clear any code Relay put there, without waiting long for ProPresenter.
    pub async fn take_down(&self) {
        let _one = self.writing.lock().await;
        let Some(up) = self.st().up.clone() else { return };
        match tokio::time::timeout(TAKE_DOWN, self.retire(&up)).await {
            Ok(Ok(())) => self.forget_up(),
            Ok(Err(e)) => self.failed(&e),
            Err(_) => tracing::warn!("parent paging: ProPresenter did not answer in time to clear the message"),
        }
    }

    fn messages(&self) -> Result<std::sync::Arc<ProMessages>, Refused> {
        self.host.using::<ProMessages>(PRO_MESSAGES).filter(|m| m.0.configured()).ok_or(Refused::new("ProPresenter is not set up.", 400))
    }

    pub async fn write(&self, s: &Value, codes: &str) -> Result<(), Fault> {
        let pp = self.messages()?;
        let calls: &dyn MessageCalls = &*pp.0;
        let message = s["message"].as_str().unwrap_or("");
        let token = s["token"].as_str().unwrap_or("");
        let mid = format!("/v1/message/{}", quote(message));
        if s["mode"] == "fill" {
            let msg = calls.read(mid.clone()).await?;
            let body = with_token(&msg, token, codes)?;
            calls.put(mid.clone(), body).await?;
            let triggered = self.st().triggered;
            if codes.is_empty() && triggered {
                calls.action(format!("{mid}/clear")).await?;
                self.st().triggered = false;
            }
            return Ok(());
        }
        if codes.is_empty() {
            calls.action(format!("{mid}/clear")).await?;
            self.st().triggered = false;
        } else {
            calls.post(format!("{mid}/trigger"), Some(json!([{"name": token, "text": {"text": codes}}]))).await?;
            self.st().triggered = true;
        }
        Ok(())
    }

    /// For the admin "test" and the module's own checks: the message exists and has the token.
    pub async fn check_message(&self, s: &Value) -> Result<(), Fault> {
        let pp = self.messages()?;
        let msg = pp.0.read(format!("/v1/message/{}", quote(s["message"].as_str().unwrap_or(""))).to_owned()).await?;
        with_token(&msg, s["token"].as_str().unwrap_or(""), "")?;
        Ok(())
    }
}

const ENDED: Refused = Refused::new("That page has already ended.", 404);

/// Why a ProPresenter write did not happen.
#[derive(Debug)]
pub enum Fault {
    Refused(Refused),
    Pro(Failure),
}

impl Fault {
    /// The write is known not to have changed anything in ProPresenter.
    fn reached_nothing(&self) -> bool {
        match self {
            Self::Refused(_) => true,
            Self::Pro(f) => matches!(f.kind, "view_only" | "http"),
        }
    }

    /// The fixed sentence the operator is shown.
    pub fn sentence(&self) -> &'static str {
        match self {
            Self::Refused(r) => r.message,
            Self::Pro(f) => pro_refusal(*f),
        }
    }
}

impl From<Refused> for Fault {
    fn from(r: Refused) -> Self {
        Self::Refused(r)
    }
}

impl From<Failure> for Fault {
    fn from(f: Failure) -> Self {
        Self::Pro(f)
    }
}

/// A fixed sentence for the admin page, by kind: never the other side's own text.
pub fn pro_refusal(f: Failure) -> &'static str {
    match f.kind {
        "view_only" => "ProPresenter is in view-only mode in Relay, so the page was not sent.",
        "http" => "ProPresenter refused it. Check that the message name is right and the message has the token.",
        "network" | "timeout" => "Could not reach ProPresenter.",
        _ => "ProPresenter could not be updated.",
    }
}

/// ProPresenter's message `msg` with its text token `token` set to `text`; refused when it has no such token.
pub fn with_token(msg: &Value, token: &str, text: &str) -> Result<Value, Refused> {
    let Some(tokens) = msg.get("tokens").and_then(Value::as_array) else { return Err(Refused::new("ProPresenter did not send that message.", 400)) };
    let mut found = false;
    let tokens: Vec<Value> = tokens
        .iter()
        .map(|t| {
            if t.get("name").and_then(Value::as_str) == Some(token) && t.get("text").is_some() {
                found = true;
                let mut t = t.clone();
                t["text"] = json!({"text": text});
                t
            } else {
                t.clone()
            }
        })
        .collect();
    if !found {
        return Err(Refused::new("The ProPresenter message has no text token with that name.", 400));
    }
    let mut out = msg.clone();
    out["tokens"] = Value::Array(tokens);
    Ok(out)
}

/// `urllib.parse.quote(text, safe="")`: everything but letters, digits and `_.-~` is percent-encoded.
pub fn quote(text: &str) -> String {
    text.bytes().map(|b| if b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-' | b'~') { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}
