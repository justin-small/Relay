//! Stage timer (#930): a countdown or count-up clock and messages to the stage, run from the admin page and shown on confidence
//! screens (`/static/modules/stage_timer/screen.html`) and touch panels over `/stream?stream=stage`. It needs no other product.
//! A module: off, it offers no stream, route or page.

mod routes;
mod stream;
pub mod timer;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use axum::http::HeaderMap;
use axum::response::Response;
use axum::Router;
use relay_core::future::BoxFuture;
use relay_core::{caps, AdminPage, AppError, Host, Manifest, Module, Permission};
use serde_json::{json, Value};
use tokio::sync::{watch, Semaphore};

use crate::timer::Stage;

pub const KEY: &str = "stage_timer";
pub const STREAM: &str = "stage";
/// The most screens and panels following the clock at once.
pub const STREAMS_MAX: usize = 128;
const WARN_S: i64 = 120;
const ALERT_S: i64 = 30;

pub const MANIFEST: Manifest = Manifest {
    id: KEY,
    name: "Stage timer",
    version: "1.0.0",
    summary: "A countdown clock and messages to the stage, on confidence screens and panels.",
    settings_key: KEY,
    guide: "https://github.com/justin-small/relay#stage-timer",
    uses: &[],
    route_prefixes: &["/api/admin/stage-timer"],
    renamed_from: "",
    section: "Show",
};

pub const PERMISSIONS: &[Permission] = &[
    Permission { id: "stage_timer.view", label: "See the stage timer", group: "Stage timer", min_role: "viewer" },
    Permission { id: "stage_timer.control", label: "Run the stage timer and send stage messages", group: "Stage timer", min_role: "operator" },
    Permission { id: "stage_timer.manage", label: "Change the stage timer's warning times", group: "Stage timer", min_role: "admin" },
];

const PAGES: &[AdminPage] = &[AdminPage {
    id: "stagetimer",
    title: "Stage timer",
    template: "stage_timer.html",
    icon: r#"<circle cx="8" cy="9" r="5.5"/><path d="M8 9V6M6.5 1.5h3"/>"#,
    permission: "",
    tab_of: "",
}];

/// Seconds since 1970.
pub fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

/// The clock every screen follows. It lives in memory: a restart of Relay clears it.
pub struct Clock {
    /// When this clock was made, in milliseconds since 1970: a screen that is told another one knows that Relay restarted.
    run: u64,
    stage: Mutex<Stage>,
    /// Moves when something shown changes.
    changed: watch::Sender<u64>,
    streams: Arc<Semaphore>,
}

impl Default for Clock {
    fn default() -> Self {
        let run = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(0));
        Self { run, stage: Mutex::default(), changed: watch::Sender::new(0), streams: Arc::new(Semaphore::new(STREAMS_MAX)) }
    }
}

impl Clock {
    pub fn act(&self, f: impl FnOnce(&mut Stage)) {
        f(&mut self.stage.lock().unwrap_or_else(PoisonError::into_inner));
        self.changed.send_modify(|v| *v = v.wrapping_add(1));
    }

    pub fn view(&self, host: &Host) -> Value {
        let s = settings(host);
        let (warn, alert) = (s["warn_s"].as_i64().unwrap_or(WARN_S), s["alert_s"].as_i64().unwrap_or(ALERT_S));
        let lock = || self.stage.lock().unwrap_or_else(PoisonError::into_inner);
        // Asked without the clock's lock held: another module answers it.
        let live = host.using::<caps::PlanItemLeftCap>(caps::PLAN_ITEM_LEFT);
        let item = if lock().follow { live.as_ref().and_then(|c| (c.0)("")) } else { None };
        let at = now();
        let mut stage = lock();
        stage.expire(at);
        let mut v = match item {
            Some(i) if stage.follow => stage.view_item(at, warn, alert, &i.title, i.left_s),
            _ => stage.view(at, warn, alert),
        };
        v["can_follow"] = json!(live.is_some());
        v["run"] = json!(self.run);
        v
    }
}

fn settings(host: &Host) -> Value {
    clean(&host.settings(KEY).unwrap_or(Value::Null))
}

fn clean(raw: &Value) -> Value {
    let pick = |k: &str, or: i64| raw[k].as_i64().filter(|n| (0..=3600).contains(n)).unwrap_or(or);
    let warn = pick("warn_s", WARN_S);
    json!({"warn_s": warn, "alert_s": pick("alert_s", ALERT_S).min(warn)})
}

#[derive(Clone)]
pub struct Ctx {
    pub host: Host,
    pub clock: Arc<Clock>,
}

#[derive(Default)]
pub struct StageTimer {
    ctx: OnceLock<Ctx>,
}

impl StageTimer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn ctx(&self) -> Option<&Ctx> {
        self.ctx.get()
    }
}

impl Module for StageTimer {
    fn manifest(&self) -> &Manifest {
        &MANIFEST
    }

    fn defaults(&self) -> Value {
        clean(&Value::Null)
    }

    fn clean(&self, raw: &Value) -> Value {
        clean(raw)
    }

    fn permissions(&self) -> &'static [Permission] {
        PERMISSIONS
    }

    fn admin_pages(&self) -> &'static [AdminPage] {
        PAGES
    }

    fn admin_scripts(&self) -> &'static [&'static str] {
        &["stage_timer.js"]
    }

    fn routes(&self) -> Router {
        self.ctx.get().map_or_else(Router::new, |c| routes::router(c.clone()))
    }

    fn streams(&self) -> &'static [&'static str] {
        &[STREAM]
    }

    fn stream(&self, name: &str, query: &BTreeMap<String, String>, _headers: &HeaderMap) -> Option<Response> {
        let c = self.ctx.get().filter(|_| name == STREAM)?;
        let Ok(permit) = Arc::clone(&c.clock.streams).try_acquire_owned() else {
            return Some(stream::full());
        };
        Some(stream::follow(c.clone(), permit, query.contains_key("ping")))
    }

    fn attach(&self, host: &Host) {
        let _ = self.ctx.set(Ctx { host: host.clone(), clock: Arc::default() });
    }

    fn detach(&self, host: &Host) {
        host.withdraw_all(KEY);
    }

    fn start(&self, host: Host, _settings: Value) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async move {
            host.provide(KEY, caps::PANEL_STAGE, Arc::new(caps::PanelStage));
            Ok(())
        })
    }

    fn stop(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {
            if let Some(c) = self.ctx.get() {
                c.host.withdraw_all(KEY);
            }
        })
    }
}
