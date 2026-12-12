//! QLC+ v4 (`qlcplus.py`, #381): the virtual console over QLC+'s web API (WebSocket, QLC+ started with `-w`).
//!
//! Messages are `|`-separated text. `QLC+API|getWidgetsList` answers `...|id|name|id|name`; `getWidgetType|id` says "Button" or "Slider"; `getWidgetStatus|id`
//! is 255 when a button is on (a slider's own value is 0 to 255); a bare `id|255` presses a button or moves a slider. A button that is a toggle in QLC+
//! toggles. Functions (scenes, chases) are `getFunctionsList`, `getFunctionStatus|id` ("Running" or "Stopped") and `setFunctionStatus|id|1/0`.
//!
//! Cue ids: a button is its widget id ("7"), a slider is "s14", a function is "f12", so one id says what it is.
//!
//! Presses and level changes each open a short connection through the "lighting" traffic class and are never retried. Reading state keeps one connection
//! open in the background: QLC+ pushes `FUNCTION|id|Running` to other clients but not widget changes, so a push or a few seconds' quiet makes it re-read every
//! status, and `state()` and `levels()` answer from that copy. If the connection is down they read once instead. QLC+'s OSC and MIDI routes are deliberately
//! not used: they need every button mapped by hand and report state poorly. The web API has no command for the virtual console's frames and pages or for a
//! blackout, so a blackout is a button in the QLC+ project.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use relay_core::future::BoxFuture;
use relay_core::net::Net;
use serde_json::{json, Value};
use tokio::net::TcpStream; // allow-socket: the stream type a routed connection is, for the WebSocket
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;

use crate::backend::{failure, Backend, BackendError, Caps, Cue, Flight, Fut,Kind, Program, Timing, TRAFFIC};

pub const DEFAULT_PORT: u16 = 9999;
const PATH: &str = "/qlcplusWS";
const MAX_MESSAGE: usize = 1 << 20;
/// Pushes skipped while waiting for one reply.
const MAX_SKIPPED: usize = 1000;

pub static KIND: Kind = Kind {
    id: "qlcplus",
    label: "QLC+ (web API)",
    about: "QLC+ started with -w, on any computer.",
    fields: &["host", "port", "functions"],
    default_port: DEFAULT_PORT,
    caps: Caps { list: true, state: true, level: true },
    open: |p, net, t| Arc::new(QlcPlus::new(p, net, t)),
};

const REACH: &str = "Could not reach QLC+. Start it with -w and check the address and port.";

/// One WebSocket to QLC+.
pub struct Ws {
    inner: WebSocketStream<TcpStream>,
    timeout: Duration,
}

/// Any failure on the link: the caller says what it means to the operator.
#[derive(Debug)]
pub struct Gone;

impl Ws {
    async fn connect(p: &Program, net: &Net, timeout: Duration) -> Result<Self, BackendError> {
        if p.host.is_empty() {
            return Err(BackendError::new("Enter QLC+'s address first."));
        }
        let port = if p.port == 0 { DEFAULT_PORT } else { p.port };
        let host = if p.host.contains(':') { format!("[{}]", p.host) } else { p.host.clone() };
        let url = format!("ws://{host}:{port}{PATH}");
        let tcp = net.connect_tcp(TRAFFIC, &p.host, port, timeout).await.map_err(|_| failure(None, REACH))?;
        let config = WebSocketConfig::default().max_message_size(Some(MAX_MESSAGE)).max_frame_size(Some(MAX_MESSAGE));
        let (inner, _) = tokio::time::timeout(timeout, tokio_tungstenite::client_async_with_config(url, tcp, Some(config)))
            .await
            .map_err(|_| failure(None, REACH))?
            .map_err(|_| failure(None, REACH))?;
        Ok(Self { inner, timeout })
    }

    async fn send(&mut self, text: String) -> Result<(), Gone> {
        tokio::time::timeout(self.timeout, self.inner.send(Message::text(text))).await.map_err(|_| Gone)?.map_err(|_| Gone)
    }

    /// The next text message; `Err` when the link is closed or broken.
    async fn recv(&mut self) -> Result<String, Gone> {
        loop {
            match self.inner.next().await {
                Some(Ok(Message::Text(t))) => return Ok(t.as_str().to_owned()),
                Some(Ok(Message::Close(_)) | Err(_)) | None => return Err(Gone),
                Some(Ok(_)) => {}
            }
        }
    }

    /// Send `QLC+API|<parts>` and return the reply's fields after the command name.
    async fn ask(&mut self, parts: &[&str]) -> Result<Vec<String>, Gone> {
        self.send(format!("QLC+API|{}", parts.join("|"))).await?;
        // One deadline for the whole answer: pushes arriving meanwhile must not put it off.
        let timeout = self.timeout;
        let answer = async {
            for _ in 0..=MAX_SKIPPED {
                let msg = self.recv().await?;
                let mut it = msg.splitn(3, '|');
                if it.next() == Some("QLC+API") && it.next() == Some(parts[0]) {
                    return Ok(msg.split('|').skip(2).map(str::to_owned).collect());
                }
            }
            Err(Gone)
        };
        tokio::time::timeout(timeout, answer).await.map_err(|_| Gone)?
    }

    async fn close(mut self) {
        let _ = tokio::time::timeout(self.timeout, self.inner.close(None)).await;
    }
}

fn is_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn pairs(fields: &[String]) -> impl Iterator<Item = (&str, &str)> {
    fields.as_chunks::<2>().0.iter().map(|[a, b]| (a.as_str(), b.as_str()))
}

/// Every button and slider on the virtual console, then (when the setting is on) every function.
async fn scan(ws: &mut Ws, functions: bool) -> Result<Vec<Cue>, Gone> {
    let f = ws.ask(&["getWidgetsList"]).await?;
    let mut out = Vec::new();
    for (wid, name) in pairs(&f) {
        if !is_digits(wid) {
            continue;
        }
        let kind = ws.ask(&["getWidgetType", wid]).await?;
        let name = name.trim();
        match kind.get(1).map(String::as_str) {
            Some("Button") => out.push(Cue::button(wid, if name.is_empty() { wid } else { name })),
            Some("Slider") => out.push(Cue { id: format!("s{wid}"), name: if name.is_empty() { format!("Slider {wid}") } else { name.to_owned() }, kind: "slider" }),
            _ => {}
        }
    }
    if functions {
        let f = ws.ask(&["getFunctionsList"]).await?;
        for (fid, name) in pairs(&f) {
            if is_digits(fid) {
                let name = name.trim();
                out.push(Cue { id: format!("f{fid}"), name: if name.is_empty() { format!("Function {fid}") } else { name.to_owned() }, kind: "function" });
            }
        }
    }
    Ok(out)
}

type Statuses = (BTreeMap<String, bool>, BTreeMap<String, i64>);

async fn statuses(ws: &mut Ws, cues: &[Cue]) -> Result<Statuses, Gone> {
    let (mut on, mut pct) = (BTreeMap::new(), BTreeMap::new());
    for c in cues {
        match c.kind {
            "button" => {
                let r = ws.ask(&["getWidgetStatus", &c.id]).await?;
                on.insert(c.id.clone(), r.get(1).map(String::as_str) == Some("255"));
            }
            "slider" => {
                let r = ws.ask(&["getWidgetStatus", &c.id[1..]]).await?;
                let level = match r.get(1) {
                    Some(raw) if is_digits(raw) => ((raw.parse::<f64>().unwrap_or(0.0).clamp(0.0, 255.0)) * 100.0 / 255.0).round_ties_even() as i64,
                    _ => 0,
                };
                pct.insert(c.id.clone(), level);
            }
            _ => {
                let r = ws.ask(&["getFunctionStatus", &c.id[1..]]).await?;
                on.insert(c.id.clone(), r.first().map(String::as_str) == Some("Running"));
            }
        }
    }
    Ok((on, pct))
}

#[derive(Default)]
struct Copy {
    live: bool,
    cues: Vec<Cue>,
    on: BTreeMap<String, bool>,
    pct: BTreeMap<String, i64>,
}

pub struct QlcPlus {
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

impl QlcPlus {
    pub fn new(p: Program, net: Net, t: Timing) -> Self {
        Self { p, net, t, copy: Arc::default(), task: Mutex::new(None), reading: Flight::default(),closed: AtomicBool::new(false) }
    }

    /// A short connection; a failure anywhere in what runs on it is one sentence for the operator.
    async fn session(&self) -> Result<Ws, BackendError> {
        Ws::connect(&self.p, &self.net, self.t.timeout).await
    }

    /// Read everything once on a new short connection.
    async fn read_once(&self) -> Result<(), BackendError> {
        let mut ws = self.session().await?;
        let got = async {
            let cues = scan(&mut ws, self.p.functions).await?;
            let (on, pct) = statuses(&mut ws, &cues).await?;
            Ok::<_, Gone>((cues, on, pct))
        }
        .await;
        ws.close().await;
        let (cues, on, pct) = got.map_err(|_| failure(None, REACH))?;
        let mut c = lock(&self.copy);
        (c.cues, c.on, c.pct) = (cues, on, pct);
        Ok(())
    }

    fn start_live(&self) {
        let mut task = lock(&self.task);
        if self.closed.load(Ordering::SeqCst) || task.as_ref().is_some_and(|t| !t.is_finished()) {
            return;
        }
        let (p, net, t, copy) = (self.p.clone(), self.net.clone(), self.t.clone(), Arc::clone(&self.copy));
        *task = Some(tokio::spawn(async move {
            loop {
                let _ = hold(&p, &net, &t, &copy).await;
                lock(&copy).live = false;
                tokio::time::sleep(t.retry).await;
            }
        }));
    }

    async fn fresh(&self) -> Result<(), BackendError> {
        if lock(&self.copy).live {
            return Ok(());
        }
        self.reading
            .run(async {
                self.read_once().await?;
                self.start_live();
                Ok(())
            })
            .await
    }

    async fn toggle_function(&self, fid: &str) -> Result<(), BackendError> {
        let mut ws = self.session().await?;
        let got = async {
            let running = ws.ask(&["getFunctionStatus", fid]).await?.first().map(String::as_str) == Some("Running");
            ws.send(format!("QLC+API|setFunctionStatus|{fid}|{}", i32::from(!running))).await?;
            tokio::time::sleep(self.t.settle).await;
            Ok::<_, Gone>(())
        }
        .await;
        ws.close().await;
        got.map_err(|_| failure(None, REACH))
    }

    async fn send_one(&self, text: String) -> Result<(), BackendError> {
        let mut ws = self.session().await?;
        let got = ws.send(text).await;
        if got.is_ok() {
            tokio::time::sleep(self.t.settle).await; // let QLC+ read it before we close
        }
        ws.close().await;
        got.map_err(|_| failure(None, REACH))
    }
}

/// The held connection: scan, then re-read every status on a push or after `refresh` of quiet.
async fn hold(p: &Program, net: &Net, t: &Timing, copy: &Mutex<Copy>) -> Result<(), Gone> {
    let mut ws = Ws::connect(p, net, t.timeout).await.map_err(|_| Gone)?;
    let cues = scan(&mut ws, p.functions).await?;
    lock(copy).cues.clone_from(&cues);
    loop {
        let (on, pct) = statuses(&mut ws, &cues).await?;
        {
            let mut c = lock(copy);
            (c.on, c.pct, c.live) = (on, pct, true);
        }
        if let Ok(first) = tokio::time::timeout(t.refresh, ws.recv()).await {
            first?;
            // A burst of pushes is one re-read; one that never pauses is read anyway.
            let end = tokio::time::Instant::now() + t.timeout;
            while tokio::time::Instant::now() < end {
                let Ok(next) = tokio::time::timeout(t.drain, ws.recv()).await else { break };
                next?;
            }
        }
    }
}

impl Backend for QlcPlus {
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
            let rest = cue.get(1..).unwrap_or("");
            if cue.starts_with('s') && is_digits(rest) {
                return Err(BackendError::new("That is a slider: set its level instead."));
            }
            if cue.starts_with('f') && is_digits(rest) {
                return self.toggle_function(rest).await;
            }
            if !is_digits(cue) {
                return Err(BackendError::new("That is not a QLC+ button."));
            }
            self.send_one(format!("{cue}|255")).await
        })
    }

    fn set_level<'a>(&'a self, cue: &'a str, percent: i64) -> Fut<'a, ()> {
        Box::pin(async move {
            let rest = cue.get(1..).unwrap_or("");
            if !(cue.starts_with('s') && is_digits(rest)) {
                return Err(BackendError::new("That is not a slider."));
            }
            self.send_one(format!("{rest}|{}", (percent.clamp(0, 100) as f64 * 255.0 / 100.0).round_ties_even() as i64)).await
        })
    }

    fn test(&self) -> BoxFuture<'_, Value> {
        Box::pin(async move {
            let mut ws = match self.session().await {
                Ok(w) => w,
                Err(e) => return json!({"ok": false, "detail": e.0}),
            };
            let got = scan(&mut ws, self.p.functions).await;
            ws.close().await;
            let Ok(cues) = got else { return json!({"ok": false, "detail": failure(None, REACH).0}) };
            let count = |k: &str| cues.iter().filter(|c| c.kind == k).count();
            let plural = |n: usize, word: &str| format!("{n} {word}{}", if n == 1 { "" } else { "s" });
            let mut bits = vec![plural(count("button"), "button"), plural(count("slider"), "slider")];
            if self.p.functions {
                bits.push(plural(count("function"), "function"));
            }
            json!({"ok": true, "detail": format!("Connected to QLC+. Found {}.", bits.join(", "))})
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
