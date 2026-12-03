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
//! Every code that is up shares the one message: its token holds them all, oldest first. A page ends when the operator clears it, the kids worker taps
//! "Parent arrived", or it has been up `timeout_min` minutes. Pages live in memory: a restart of Relay ends them all (and leaves whatever ProPresenter
//! shows as it was). The screen only ever gets the code, never a name.

use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use relay_core::caps::{Failure, MessageCalls, ProMessages, PRO_MESSAGES};
use relay_core::Host;
use serde_json::{json, Value};
use tokio::sync::Notify;

use crate::settings::{self, token_hex};
use crate::KEY;

pub const MAX_PAGES: usize = 20;
/// Between codes in the token.
pub const CODE_GAP: &str = "   ";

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

#[derive(Clone, Debug)]
pub struct Page {
    pub id: String,
    pub room_id: String,
    pub room: String,
    pub code: String,
    pub at: f64,
    /// Queue mode: the operator pressed Show.
    pub shown: bool,
    /// The Check-Ins id, so the room's list can mark the child; never sent on.
    pub kid: String,
}

#[derive(Default)]
struct State {
    pages: Vec<Page>,
    /// The codes ProPresenter was last told, `None` before the first write.
    sent: Option<String>,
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
        st.triggered = false;
        st.error = "";
        st.force = false;
        st.rev += 1;
    }

    /// Let the worker tell ProPresenter now rather than on its next round.
    pub fn poke(&self) {
        self.wake.notify_one();
    }

    pub async fn woken(&self, within: std::time::Duration) {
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

    pub fn status_of(page: &Page, mode: &str) -> &'static str {
        if mode == "fill" {
            "sent"
        } else if mode == "auto" || page.shown {
            "shown"
        } else {
            "waiting"
        }
    }

    pub fn view(page: &Page, now: f64, mode: &str) -> Value {
        json!({"id": page.id, "room_id": page.room_id, "room": page.room, "code": page.code, "age_s": (now - page.at).max(0.0) as i64, "status": Self::status_of(page, mode)})
    }

    pub fn for_room(&self, room_id: &str) -> Vec<Page> {
        self.st().pages.iter().filter(|p| p.room_id == room_id).cloned().collect()
    }

    /// The pages whose code goes into the ProPresenter message's token.
    fn on_screen(pages: &[Page], mode: &str) -> Vec<Page> {
        pages.iter().filter(|p| mode != "queue" || p.shown).cloned().collect()
    }

    pub fn codes(&self, mode: &str) -> String {
        let st = self.st();
        Self::on_screen(&st.pages, mode).iter().map(|p| p.code.as_str()).collect::<Vec<_>>().join(CODE_GAP)
    }

    // -- what people do ----------------------------------------------------------------------------------------------
    /// A kids worker paged `kid` (`{"id", "code"}`) from `room`. The same code already up is that page. `fresh` is true when a page was made.
    pub fn page(&self, room: &Value, kid: &Value) -> Result<(Page, bool), Refused> {
        let code = kid["code"].as_str().unwrap_or("");
        let mut st = self.st();
        if let Some(p) = st.pages.iter().find(|p| p.code == code) {
            return Ok((p.clone(), false));
        }
        if st.pages.len() >= MAX_PAGES {
            return Err(Refused::new("Too many parents are being paged right now. Try again when one has arrived.", 429));
        }
        let p = Page {
            id: token_hex(4),
            room_id: room["id"].as_str().unwrap_or("").to_owned(),
            room: room["name"].as_str().unwrap_or("").to_owned(),
            code: code.to_owned(),
            at: now(),
            shown: false,
            kid: kid["id"].as_str().unwrap_or("").to_owned(),
        };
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

    /// End one page; with `room_id`, only when it is that room's.
    pub fn end(&self, pid: &str, room_id: Option<&str>) -> Result<Page, Refused> {
        let mut st = self.st();
        let Some(i) = st.pages.iter().position(|p| p.id == pid) else { return Err(ENDED) };
        if room_id.is_some_and(|r| st.pages[i].room_id != r) {
            return Err(ENDED);
        }
        let p = st.pages.remove(i);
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
        let before = st.pages.len();
        st.pages.retain(|p| p.room_id != room_id);
        if st.pages.len() != before {
            self.changed(&mut st);
        }
    }

    /// Take down every page that has been up for `timeout_min` minutes (never when that is 0). Returns how many.
    pub fn expire_at(&self, now: f64) -> usize {
        let minutes = self.settings()["timeout_min"].as_i64().unwrap_or(0);
        if minutes == 0 {
            return 0;
        }
        let mut st = self.st();
        let before = st.pages.len();
        st.pages.retain(|p| now - p.at < (minutes * 60) as f64);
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
        {
            let st = self.st();
            if st.sent.is_none() && codes.is_empty() {
                return; // Nothing was ever sent and nothing is up: leave ProPresenter alone.
            }
            if st.sent.as_deref() == Some(codes.as_str()) && st.error.is_empty() && !st.force {
                return;
            }
        }
        match self.write(&s, &codes).await {
            Ok(()) => {
                let mut st = self.st();
                st.sent = Some(codes);
                st.error = "";
                st.force = false;
                st.rev += 1;
            }
            Err(e) => {
                let why = e.sentence();
                tracing::warn!("parent paging: ProPresenter was not updated: {why}");
                self.st().error = why;
            }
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
