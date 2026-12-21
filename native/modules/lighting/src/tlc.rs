//! ShowXpress / TheLightingController (`thelightingcontroller.py`, #378): its Live API, a line protocol over TCP (port 7348).
//!
//! Lines end with CRLF and fields are separated by `|`. The client says `HELLO|<app name>|<password>`; the controller answers `HELLO`, or `ERROR|BAD PASSWORD`
//! (and `ERROR|NOT LOGGED` for anything sent before a login). Then:
//!
//! - `BUTTON_LIST` answers `BUTTON_LIST|<xml>`: pages of buttons (name, column, line, type, flash, color, pressed) and faders (index, value), as text inside
//!   `<button>` and `<fader>`.
//! - `BUTTON_PRESS|<name>` presses a button; `BUTTON_RELEASE|<name>` lets go of it.
//! - `FADER_CHANGE|<index>|<value>` moves a fader, -100 (off) to 100; 0 is the normal maximum.
//! - Pushed to a client: `BUTTON_PRESS|name`, `BUTTON_RELEASE|name`, `FADER_CHANGE|index|value`, `INTERFACE_CHANGE`.
//!
//! A button is known only by its name, so a cue id is "b" plus ten hex digits of the name's hash (ids are short plain text, names are not), mapped back from
//! the last list; a rename is a new cue. A fader is "s<index>", set as 0 to 100 percent (-100 to 0 on the controller; above 0 reads as 100). Relay never
//! writes to a page with a button whose name holds a `|` or a line break, since it could not be addressed: such buttons are left out.
//!
//! A press toggles a button (a flash button is pressed and let go), and is sent once and never retried. Pressing, releasing and moving a fader each open a
//! short connection through the "lighting" traffic class. Reading state keeps one connection open in the background that follows the controller's pushes and
//! re-reads the list every few seconds, reconnecting with a growing wait; `state()` and `levels()` answer from that copy, or read once when it is down.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use relay_core::future::BoxFuture;
use relay_core::net::Net;
use serde_json::{json, Value};
use sha1::{Digest, Sha1};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream; // allow-socket: the stream type a routed connection is
use tokio::task::JoinHandle;

use crate::backend::{failure, Backend, BackendError, Caps, Cue, Flight, Fut,Kind, Program, Timing, TRAFFIC};

pub const DEFAULT_PORT: u16 = 7348;
const APP: &str = "thelightingcontrollerclient";
/// The longest list we will read: 100 KB of XML.
pub const LIST_MAX: usize = 100_000;

pub static KIND: Kind = Kind {
    id: "thelightingcontroller",
    label: "ShowXpress / TheLightingController (Live API)",
    about: "The Live API on, with its password if one is set.",
    fields: &["host", "port", "password"],
    default_port: DEFAULT_PORT,
    caps: Caps { list: true, state: true, level: true },
    open: |p, net, t| Arc::new(TheLightingController::new(p, net, t)),
};

const REACH: &str = "Could not reach the lighting controller. Check that its software is running, and the address and port.";
const SILENT: &str = "The lighting controller did not answer.";

#[derive(Debug, Clone, PartialEq)]
pub struct Button {
    pub name: String,
    pub pressed: bool,
    pub flash: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Fader {
    pub name: String,
    pub index: i64,
    pub value: i64,
}

// ---------------------------------------------------------------------------------------------------------------- the list
/// The text of an HTML attribute or of text between tags, with the character references a list may carry made into the characters they stand for.
fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let end = rest.find(';').filter(|e| *e <= 10);
        let decoded = end.and_then(|e| {
            let name = &rest[1..e];
            match name {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some('\u{a0}'),
                _ => name.strip_prefix('#').and_then(|n| match n.strip_prefix(['x', 'X']) {
                    Some(h) => u32::from_str_radix(h, 16).ok(),
                    None => n.parse().ok(),
                }).and_then(char::from_u32),
            }
        });
        if let (Some(c), Some(e)) = (decoded, end) {
            out.push(c);
            rest = &rest[e + 1..];
        } else {
            out.push('&');
            rest = &rest[1..];
        }
    }
    out.push_str(rest);
    out
}

/// A start or end tag read from `<...>`: (name, attributes, closed with `/>`).
fn tag(inner: &str) -> (String, Vec<(String, String)>, bool) {
    let inner = inner.trim_end_matches('/').trim_end();
    let b = inner.as_bytes();
    let mut i = 0;
    while i < b.len() && !b[i].is_ascii_whitespace() {
        i += 1;
    }
    let name = inner[..i].to_lowercase();
    let mut attrs = Vec::new();
    while i < b.len() {
        while i < b.len() && (b[i].is_ascii_whitespace() || b[i] == b'/') {
            i += 1;
        }
        let start = i;
        while i < b.len() && !b[i].is_ascii_whitespace() && b[i] != b'=' {
            i += 1;
        }
        if start == i {
            break;
        }
        let key = inner[start..i].to_lowercase();
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        let mut value = String::new();
        if i < b.len() && b[i] == b'=' {
            i += 1;
            while i < b.len() && b[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < b.len() && (b[i] == b'"' || b[i] == b'\'') {
                let q = b[i];
                i += 1;
                let v = i;
                while i < b.len() && b[i] != q {
                    i += 1;
                }
                value = unescape(&inner[v..i]);
                i += 1;
            } else {
                let v = i;
                while i < b.len() && !b[i].is_ascii_whitespace() {
                    i += 1;
                }
                value = unescape(&inner[v..i]);
            }
        }
        attrs.push((key, value));
    }
    (name, attrs, false)
}

enum Open {
    Button { name: String, pressed: bool, flash: bool },
    Fader { name: String, index: i64, value: i64 },
}

/// The text inside a BUTTON_LIST reply. Not an XML library: the list comes off the network, and this reads only the few tags it needs and never follows an
/// entity or a DTD.
pub fn parse_list(xml: &str) -> (Vec<Button>, Vec<Fader>) {
    let xml = truncate(xml, LIST_MAX);
    let (mut buttons, mut faders) = (Vec::new(), Vec::new());
    let mut cur: Option<Open> = None;
    let mut i = 0;
    let bytes = xml.as_bytes();
    let mut text_from = 0;
    let data = |cur: &mut Option<Open>, s: &str| {
        let s = unescape(s);
        match cur {
            Some(Open::Button { name, .. } | Open::Fader { name, .. }) => name.push_str(&s),
            None => {}
        }
    };
    while i < bytes.len() {
        if bytes[i] != b'<' || !bytes.get(i + 1).is_some_and(|c| c.is_ascii_alphabetic() || *c == b'/' || *c == b'!' || *c == b'?') {
            i += 1;
            continue;
        }
        data(&mut cur, &xml[text_from..i]);
        if xml[i..].starts_with("<!--") {
            i = xml[i + 4..].find("-->").map_or(bytes.len(), |e| i + 4 + e + 3);
            text_from = i;
            continue;
        }
        let Some(end) = xml[i..].find('>') else {
            // An unfinished tag at the end is text, as the HTML reader treats it.
            text_from = i;
            break;
        };
        let inner = &xml[i + 1..i + end];
        i += end + 1;
        text_from = i;
        if inner.starts_with('!') || inner.starts_with('?') {
            continue;
        }
        if let Some(close) = inner.strip_prefix('/') {
            end_tag(&close.trim().to_lowercase(), &mut cur, &mut buttons, &mut faders);
            continue;
        }
        let self_closing = inner.trim_end().ends_with('/');
        let (name, attrs, _) = tag(inner);
        let get = |k: &str| attrs.iter().find(|(a, _)| a == k).map(|(_, v)| v.as_str());
        if name == "button" {
            cur = Some(Open::Button { name: String::new(), pressed: get("pressed") == Some("1"), flash: get("flash") == Some("1") });
        } else if name == "fader" {
            let value = get("value").filter(|v| !v.is_empty()).map_or(Some(0.0), |v| v.trim().parse::<f64>().ok().filter(|f| f.is_finite()));
            let index = get("index").and_then(|v| v.trim().parse::<i64>().ok());
            if let (Some(value), Some(index)) = (value, index) {
                cur = Some(Open::Fader { name: String::new(), index, value: value as i64 });
            }
        }
        if self_closing {
            end_tag(&name, &mut cur, &mut buttons, &mut faders);
        }
    }
    if text_from < bytes.len() {
        data(&mut cur, &xml[text_from..]);
    }
    (buttons, faders)
}

fn truncate(s: &str, max: usize) -> &str {
    let mut end = s.len().min(max);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

fn end_tag(name: &str, cur: &mut Option<Open>, buttons: &mut Vec<Button>, faders: &mut Vec<Fader>) {
    match (cur.take(), name) {
        (Some(Open::Button { name: n, pressed, flash }), "button") => {
            let n = n.trim().to_owned();
            if !n.is_empty() && !n.contains(['|', '\r', '\n']) {
                buttons.push(Button { name: n, pressed, flash });
            }
        }
        (Some(Open::Fader { name: n, index, value }), "fader") => faders.push(Fader { name: n.trim().to_owned(), index, value }),
        (other, _) => *cur = other,
    }
}

/// A button's id: "b" and ten hex digits of its name's hash.
pub fn button_id(name: &str) -> String {
    let digest = Sha1::digest(name.as_bytes()); // an id, not a secret
    format!("b{}", digest.iter().take(5).map(|b| format!("{b:02x}")).collect::<String>())
}

/// The controller's fader value (-100 to 100) as a percent (0 to 100).
pub fn percent(raw: i64) -> i64 {
    (raw + 100).clamp(0, 100)
}

// ------------------------------------------------------------------------------------------------------------------ the link
/// Pushes skipped while waiting for one reply.
const MAX_SKIPPED: usize = 1000;

struct Link {
    stream: TcpStream,
    buf: Vec<u8>,
    timeout: std::time::Duration,
}

enum Fail {
    Auth,
    Gone,
}

impl Link {
    /// One line without its CRLF, or `Gone` when the link breaks, is quiet for the timeout or holds a longer line than a list may be.
    async fn line(&mut self) -> Result<String, Fail> {
        let timeout = self.timeout;
        tokio::time::timeout(timeout, self.line_unbounded()).await.map_err(|_| Fail::Gone)?
    }

    async fn line_unbounded(&mut self) -> Result<String, Fail> {
        loop {
            if let Some(at) = self.buf.windows(2).position(|w| w == b"\r\n") {
                let raw: Vec<u8> = self.buf.drain(..at + 2).take(at).collect();
                return Ok(String::from_utf8_lossy(&raw).into_owned());
            }
            if self.buf.len() > LIST_MAX + 1024 {
                return Err(Fail::Gone);
            }
            let mut chunk = [0u8; 8192];
            match self.stream.read(&mut chunk).await {
                Ok(0) | Err(_) => return Err(Fail::Gone),
                Ok(n) => self.buf.extend_from_slice(&chunk[..n]),
            }
        }
    }

    async fn send(&mut self, parts: &[&str]) -> Result<(), Fail> {
        let line = format!("{}\r\n", parts.join("|"));
        tokio::time::timeout(self.timeout, self.stream.write_all(line.as_bytes())).await.map_err(|_| Fail::Gone)?.map_err(|_| Fail::Gone)
    }

    /// Sign in: one deadline for the answer, however much else the controller says first.
    async fn hello(&mut self, password: &str) -> Result<(), Fail> {
        self.send(&["HELLO", APP, password]).await?;
        let timeout = self.timeout;
        let answer = async {
            for _ in 0..=MAX_SKIPPED {
                let line = self.line().await?;
                if line.starts_with("HELLO") {
                    return Ok(());
                }
                if line.starts_with("ERROR") {
                    return Err(Fail::Auth);
                }
            }
            Err(Fail::Gone)
        };
        tokio::time::timeout(timeout, answer).await.map_err(|_| Fail::Gone)?
    }

    async fn read_list(&mut self) -> Result<(Vec<Button>, Vec<Fader>), Fail> {
        self.send(&["BUTTON_LIST"]).await?;
        let timeout = self.timeout;
        let list = async {
            for _ in 0..=MAX_SKIPPED {
                let line = self.line().await?;
                if let Some(xml) = line.strip_prefix("BUTTON_LIST|") {
                    return Ok(parse_list(xml));
                }
            }
            Err(Fail::Gone)
        };
        tokio::time::timeout(timeout, list).await.map_err(|_| Fail::Gone)?
    }

    async fn close(mut self) {
        let _ = tokio::time::timeout(self.timeout, self.stream.shutdown()).await;
    }
}

async fn login(p: &Program, net: &Net, t: &Timing) -> Result<Link, Fail> {
    if p.host.is_empty() {
        return Err(Fail::Gone);
    }
    let port = if p.port == 0 { DEFAULT_PORT } else { p.port };
    let stream = net.connect_tcp(TRAFFIC, &p.host, port, t.timeout).await.map_err(|_| Fail::Gone)?;
    let mut link = Link { stream, buf: Vec::new(), timeout: t.timeout };
    link.hello(&p.password).await?;
    Ok(link)
}

#[derive(Default)]
struct Copy {
    live: bool,
    cues: Vec<Cue>,
    names: BTreeMap<String, String>,
    on: BTreeMap<String, bool>,
    pct: BTreeMap<String, i64>,
}

impl Copy {
    fn apply(&mut self, buttons: &[Button], faders: &[Fader]) {
        let (mut cues, mut names, mut on, mut pct) = (Vec::new(), BTreeMap::new(), BTreeMap::new(), BTreeMap::new());
        for b in buttons {
            let cid = button_id(&b.name);
            if names.contains_key(&cid) {
                continue; // two buttons with one name cannot be told apart
            }
            names.insert(cid.clone(), b.name.clone());
            let shown = b.name.replace('~', " ");
            let shown = shown.trim();
            cues.push(Cue::button(cid.clone(), if shown.is_empty() { b.name.as_str() } else { shown }));
            on.insert(cid, b.pressed);
        }
        for f in faders {
            let cid = format!("s{}", f.index);
            let shown = f.name.replace('~', " ");
            let shown = shown.trim();
            cues.push(Cue { id: cid.clone(), name: if shown.is_empty() { format!("Fader {}", f.index) } else { shown.to_owned() }, kind: "slider" });
            pct.insert(cid, percent(f.value));
        }
        (self.cues, self.names, self.on, self.pct) = (cues, names, on, pct);
    }

    /// One pushed line from the controller: a button went down or up, or a fader moved.
    fn push(&mut self, line: &str) {
        let parts: Vec<&str> = line.split('|').collect();
        match parts[0] {
            "BUTTON_PRESS" | "BUTTON_RELEASE" if parts.len() >= 2 => {
                if let Some(v) = self.on.get_mut(&button_id(parts[1])) {
                    *v = parts[0] == "BUTTON_PRESS";
                }
            }
            "FADER_CHANGE" if parts.len() >= 3 => {
                if let (Ok(i), Ok(v)) = (parts[1].trim().parse::<i64>(), parts[2].trim().parse::<f64>()) {
                    if let Some(p) = self.pct.get_mut(&format!("s{i}")) {
                        *p = percent(v as i64);
                    }
                }
            }
            _ => {}
        }
    }
}

pub struct TheLightingController {
    p: Program,
    net: Net,
    t: Timing,
    copy: Arc<Mutex<Copy>>,
    task: Mutex<Option<JoinHandle<()>>>,
    reading: Flight,
    /// Set by `close`: a call still running on a replaced backend must not start the held connection again.
    closed: AtomicBool,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A login failure as the sentence the operator reads.
fn login_error(f: Fail, route_msg: Option<&str>) -> BackendError {
    match f {
        Fail::Auth => BackendError::new("The controller refused the password. Set the Live API password in Relay to match the controller's."),
        Fail::Gone => BackendError::new(route_msg.unwrap_or(REACH)),
    }
}

impl TheLightingController {
    pub fn new(p: Program, net: Net, t: Timing) -> Self {
        Self { p, net, t, copy: Arc::default(), task: Mutex::new(None), reading: Flight::default(),closed: AtomicBool::new(false) }
    }

    async fn open(&self) -> Result<Link, BackendError> {
        if self.p.host.is_empty() {
            return Err(BackendError::new("Enter the lighting computer's address first."));
        }
        let port = if self.p.port == 0 { DEFAULT_PORT } else { self.p.port };
        let stream = self.net.connect_tcp(TRAFFIC, &self.p.host, port, self.t.timeout).await.map_err(|_| failure(None, REACH))?;
        let mut link = Link { stream, buf: Vec::new(), timeout: self.t.timeout };
        match link.hello(&self.p.password).await {
            Ok(()) => Ok(link),
            Err(f) => {
                link.close().await;
                Err(login_error(f, None))
            }
        }
    }

    /// A short logged-in connection. A failure in what runs on it is one sentence for the operator.
    async fn with<T, F>(&self, f: F) -> Result<T, BackendError>
    where
        F: for<'l> FnOnce(&'l mut Link) -> BoxFuture<'l, Result<T, BackendError>>,
    {
        let mut link = self.open().await?;
        let got = f(&mut link).await;
        link.close().await;
        got
    }

    async fn read_once(&self) -> Result<(), BackendError> {
        let (buttons, faders) = self.with(|l| Box::pin(async move { l.read_list().await.map_err(|_| BackendError::new(SILENT)) })).await?;
        lock(&self.copy).apply(&buttons, &faders);
        Ok(())
    }

    fn start_live(&self) {
        let mut task = lock(&self.task);
        if self.closed.load(Ordering::SeqCst) || task.as_ref().is_some_and(|t| !t.is_finished()) {
            return;
        }
        let (p, net, t, copy) = (self.p.clone(), self.net.clone(), self.t.clone(), Arc::clone(&self.copy));
        *task = Some(tokio::spawn(async move {
            let mut wait = t.retry_min;
            loop {
                let _ = hold(&p, &net, &t, &copy, &mut wait).await;
                lock(&copy).live = false;
                tokio::time::sleep(wait).await;
                wait = t.retry_max.min(wait * 2);
            }
        }));
    }

    async fn fresh(&self) -> Result<(), BackendError> {
        if lock(&self.copy).live {
            return Ok(());
        }
        self.reading
            .run(Box::pin(async {
                self.read_once().await?;
                self.start_live();
                Ok(())
            }))
            .await
    }
}

/// What is on after Relay's own press: the controller may not push a change back, so ask. A failure leaves the copy for
/// the held connection to correct, since the press itself was sent.
async fn reread(link: &mut Link, copy: &Mutex<Copy>) {
    if let Ok((buttons, faders)) = link.read_list().await {
        lock(copy).apply(&buttons, &faders);
    }
}

/// The held connection: follows the controller's pushes and re-reads the list every `refresh` of quiet.
async fn hold(p: &Program, net: &Net, t: &Timing, copy: &Mutex<Copy>, wait: &mut std::time::Duration) -> Result<(), Fail> {
    let mut link = login(p, net, t).await?;
    let (b, f) = link.read_list().await?;
    {
        let mut c = lock(copy);
        c.apply(&b, &f);
        c.live = true;
    }
    *wait = t.retry_min;
    loop {
        // The quiet is `refresh`, not the per-line timeout.
        let line = tokio::time::timeout(t.refresh, link.line_unbounded()).await;
        match line {
            Err(_) => {
                let (b, f) = link.read_list().await?;
                lock(copy).apply(&b, &f);
            }
            Ok(line) => {
                let line = line?;
                lock(copy).push(&line);
                if line.starts_with("INTERFACE_CHANGE") {
                    let (b, f) = link.read_list().await?;
                    lock(copy).apply(&b, &f);
                }
            }
        }
    }
}

impl Backend for TheLightingController {
    fn caps(&self) -> Caps {
        KIND.caps
    }

    fn list_cues(&self) -> Fut<'_, Vec<Cue>> {
        Box::pin(async move {
            self.fresh().await?;
            Ok(lock(&self.copy).cues.clone())
        })
    }

    fn state(&self) -> Fut<'_, BTreeMap<String, bool>> {
        Box::pin(async move {
            self.fresh().await?;
            Ok(lock(&self.copy).on.clone())
        })
    }

    fn levels(&self) -> Fut<'_, BTreeMap<String, i64>> {
        Box::pin(async move {
            self.fresh().await?;
            Ok(lock(&self.copy).pct.clone())
        })
    }

    fn cached_state(&self) -> Option<BTreeMap<String, bool>> {
        let c = lock(&self.copy);
        c.live.then(|| c.on.clone())
    }

    fn press<'a>(&'a self, cue: &'a str) -> Fut<'a, ()> {
        Box::pin(async move {
            if cue.starts_with('s') && cue.get(1..).is_some_and(|r| !r.is_empty() && r.bytes().all(|b| b.is_ascii_digit())) {
                return Err(BackendError::new("That is a fader: set its level instead."));
            }
            let (hold_for, settle, cue, copy) = (self.t.flash_hold, self.t.settle, cue.to_owned(), Arc::clone(&self.copy));
            self.with(|l| {
                Box::pin(async move {
                    let silent = |_| BackendError::new(SILENT);
                    let (buttons, _) = l.read_list().await.map_err(silent)?;
                    let b = buttons.into_iter().find(|b| button_id(&b.name) == cue).ok_or_else(|| BackendError::new("The controller no longer has that button."))?;
                    if b.flash {
                        l.send(&["BUTTON_PRESS", &b.name]).await.map_err(silent)?;
                        tokio::time::sleep(hold_for).await;
                        l.send(&["BUTTON_RELEASE", &b.name]).await.map_err(silent)?;
                    } else {
                        l.send(&[if b.pressed { "BUTTON_RELEASE" } else { "BUTTON_PRESS" }, &b.name]).await.map_err(silent)?;
                    }
                    tokio::time::sleep(settle).await;
                    reread(l, &copy).await;
                    Ok(())
                })
            })
            .await
        })
    }

    fn release<'a>(&'a self, cue: &'a str) -> Fut<'a, ()> {
        Box::pin(async move {
            let (settle, cue, copy) = (self.t.settle, cue.to_owned(), Arc::clone(&self.copy));
            self.with(|l| {
                Box::pin(async move {
                    let silent = |_| BackendError::new(SILENT);
                    let (buttons, _) = l.read_list().await.map_err(silent)?;
                    let b = buttons.into_iter().find(|b| button_id(&b.name) == cue).ok_or_else(|| BackendError::new("The controller no longer has that button."))?;
                    l.send(&["BUTTON_RELEASE", &b.name]).await.map_err(silent)?;
                    tokio::time::sleep(settle).await;
                    reread(l, &copy).await;
                    Ok(())
                })
            })
            .await
        })
    }

    fn set_level<'a>(&'a self, cue: &'a str, percent: i64) -> Fut<'a, ()> {
        Box::pin(async move {
            let Some(index) = cue.strip_prefix('s').filter(|r| !r.is_empty() && r.bytes().all(|b| b.is_ascii_digit())) else {
                return Err(BackendError::new("That is not a fader."));
            };
            let (index, value, settle) = (index.to_owned(), (percent.clamp(0, 100) - 100).to_string(), self.t.settle);
            self.with(|l| {
                Box::pin(async move {
                    l.send(&["FADER_CHANGE", &index, &value]).await.map_err(|_| BackendError::new(SILENT))?;
                    tokio::time::sleep(settle).await;
                    Ok(())
                })
            })
            .await
        })
    }

    fn test(&self) -> BoxFuture<'_, Value> {
        Box::pin(async move {
            let got = self.with(|l| Box::pin(async move { l.read_list().await.map_err(|_| BackendError::new(SILENT)) })).await;
            match got {
                Err(e) => json!({"ok": false, "detail": e.0}),
                Ok((b, f)) => {
                    let (n, f) = (b.len(), f.len());
                    json!({"ok": true, "detail": format!("Connected to the lighting controller. Found {n} button{} and {f} fader{}.", if n == 1 { "" } else { "s" }, if f == 1 { "" } else { "s" })})
                }
            }
        })
    }

    fn close(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            let task = {
                let mut task = lock(&self.task);
                self.closed.store(true, Ordering::SeqCst);
                task.take()
            };
            lock(&self.copy).live = false;
            if let Some(t) = task {
                t.abort();
                let _ = t.await;
            }
        })
    }
}
