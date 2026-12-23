//! The automation engine (#933): named trigger, condition, action rules, run by core. What a rule can watch and do is whatever is
//! offered now (`relay_core::automation`), so a module that is off drops out and core names none of them. The rules live in
//! config.json under `automation`, the Automation page edits the whole list (its order is the order they run), and each firing goes
//! to the audit log. In rehearsal mode (the page's switch, or `RELAY_DEMO=1`) a rule only says what it would do unless it is marked
//! to run anyway.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};

use axum::extract::{Path, Request, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use relay_core::automation::{self, Limiter, Moment, Trigger};
use relay_core::commands::{self, Command, Risk};
use relay_core::schedules;
use relay_core::Host;
use relay_config::Settings;
use serde_json::{json, Value};
use tokio::sync::mpsc;

use crate::accounts::{detail, Accounts, Caller};
use crate::captions::Ext;
use crate::scheduler::Scheduler;

/// The settings key the rules and the rehearsal switch are kept under.
pub const KEY: &str = "automation";
const TICK: Duration = Duration::from_secs(1);
const ACTION_TIMEOUT: Duration = Duration::from_secs(15);
const QUEUE: usize = 256;
const LOG_MAX: usize = 100;
const BODY_MAX: usize = 512 * 1024;
/// Events waiting to run at once; a slow device cannot pile up tasks past this.
const RUNNING_MAX: usize = 32;

tokio::task_local! {
    /// How many rules deep the running action is, so what it sets off knows.
    static HOP: u32;
}

struct Heard {
    kind: String,
    value: String,
    hop: u32,
}

/// One named schedule as the last tick saw it.
#[derive(Clone)]
struct Seen {
    name: String,
    /// It adds the plan's service times.
    planned: bool,
    by_windows: bool,
    /// Open with the service times counted; `None` while they have never been known.
    by_plan: Option<bool>,
}

impl Seen {
    fn open(&self) -> bool {
        self.by_windows || self.by_plan == Some(true)
    }
}

#[derive(Default)]
struct Memory {
    limiter: Limiter,
    last: BTreeMap<String, String>,
    log: VecDeque<Value>,
    /// The named schedules at the last tick; `None` before the first, which reports nothing.
    open: Option<BTreeMap<String, Seen>>,
    air: relay_core::caps::HeldAir,
}

pub struct Engine {
    host: Host,
    settings: Arc<Settings>,
    scheduler: Option<Arc<Scheduler>>,
    demo: bool,
    started: Instant,
    tx: mpsc::Sender<Heard>,
    running: Arc<tokio::sync::Semaphore>,
    memory: Mutex<Memory>,
}

/// One rule that an event set off.
struct Fired {
    id: String,
    name: String,
    steps: Vec<(String, String)>,
}

impl Engine {
    /// Listen for events and start running rules.
    pub fn start(host: Host, settings: Arc<Settings>, scheduler: Option<Arc<Scheduler>>, demo: bool, shutdown: relay_core::Shutdown) -> Arc<Self> {
        let (tx, mut rx) = mpsc::channel(QUEUE);
        let engine = Arc::new(Self {
            host,
            settings,
            scheduler,
            demo,
            started: Instant::now(),
            tx,
            running: Arc::new(tokio::sync::Semaphore::new(RUNNING_MAX)),
            memory: Mutex::default(),
        });
        engine.listen();
        engine.offer_core();
        let run = Arc::clone(&engine);
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(TICK);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tokio::select! {
                    () = shutdown.wait() => break,
                    Some(heard) = rx.recv() => run.handle(&heard),
                    _ = tick.tick() => run.tick(),
                }
            }
        });
        engine
    }

    /// config.json as it is now; nothing when it cannot be read.
    fn config(&self) -> Arc<Value> {
        self.settings.get().unwrap_or_default()
    }

    /// One atomic change to config.json, off the async workers.
    async fn change(&self, change: impl FnOnce(&mut Value) -> Result<(), Response> + Send + 'static) -> Result<(), Response> {
        let settings = Arc::clone(&self.settings);
        match tokio::task::spawn_blocking(move || settings.update(change)).await {
            Ok(Ok(done)) => done.map(drop),
            _ => Err(detail(500, "The settings could not be saved.")),
        }
    }

    /// What rules did, newest first.
    pub fn history(&self) -> Vec<Value> {
        self.memory().log.iter().cloned().collect()
    }

    fn memory(&self) -> MutexGuard<'_, Memory> {
        self.memory.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Queue an event. Called on the announcer's thread, so it only reads how deep it is and hands over; a full queue drops it.
    pub fn hear(&self, kind: &str, value: &str) {
        crate::timeline::from_trigger(&self.host, kind, value);
        let hop = HOP.try_with(|h| *h).unwrap_or(0);
        let take = |s: &str| s.chars().take(automation::TEXT_MAX).collect();
        if self.tx.try_send(Heard { kind: take(kind), value: take(value), hop }).is_err() {
            tracing::warn!("automation is behind: an event was dropped");
        }
    }

    fn listen(self: &Arc<Self>) {
        let on = |topic: &str, f: fn(&Engine, &str)| {
            let me: Weak<Self> = Arc::downgrade(self);
            self.host.listen("core", topic, Arc::new(move |arg: &str| {
                if let Some(me) = me.upgrade() {
                    f(&me, arg);
                }
            }));
        };
        on(automation::EVENT, |me, arg| {
            let said: Value = serde_json::from_str(arg).unwrap_or(Value::Null);
            if let Some(kind) = said["kind"].as_str() {
                me.hear(kind, said["value"].as_str().unwrap_or(""));
            }
        });
        on(relay_core::caps::PRESENTATION_UP, |me, name| me.hear("presentation.up", name));
        on(relay_core::caps::STREAM_STARTED, |me, _| me.hear("captions.started", ""));
        on(relay_core::caps::STREAM_STOPPED, |me, _| me.hear("captions.stopped", ""));
    }

    /// The triggers core itself reports, with the values the page can offer.
    fn offer_core(self: &Arc<Self>) {
        let offer = |kind: &str, trigger: Trigger| automation::offer_trigger(&self.host, "core", kind, trigger);
        for (kind, label) in [("schedule.opened", "A schedule opens"), ("schedule.closed", "A schedule closes")] {
            let settings = Arc::clone(&self.settings);
            offer(kind, Trigger {
                label,
                values: Box::new(move || settings.get().unwrap_or_default()["schedules"].as_array().into_iter().flatten().filter_map(|s| s["name"].as_str().filter(|n| !n.is_empty()).map(str::to_owned)).collect()),
            });
        }
        offer("captions.started", Trigger::plain("Captions start"));
        offer("captions.stopped", Trigger::plain("Captions stop"));
        offer("air.on", Trigger::plain("A stream goes on air"));
        offer("air.off", Trigger::plain("Every stream is off air"));
    }

    fn rehearsal(&self, cfg: &Value) -> bool {
        self.demo || cfg[KEY]["rehearsal"] == true
    }

    /// Which schedules are open and whether anything is on air, reported when either changes. Nothing is reported from a guess: not when
    /// config.json cannot be read, and not for a plan's service times before they are known (as when Relay has only just started).
    fn tick(&self) {
        let Ok(cfg) = self.settings.get() else { return };
        let now = relay_captions::clock::wall() as i64;
        let tz = schedules::clean_zone(cfg["timezone"].as_str().unwrap_or(""));
        let answered = self.host.using::<relay_core::caps::PlanAnsweredCap>(relay_core::caps::PLAN_ANSWERED).is_none_or(|c| (c.0)());
        let mut seen = BTreeMap::new();
        for s in cfg["schedules"].as_array().into_iter().flatten() {
            let on = s["enabled"] == true;
            let by_windows = on && schedules::is_open(s, now, tz, None);
            let planned = s["plan_times"] == true;
            let by_plan = if on && planned {
                let ask = |plan: schedules::PlanSource<'_>| plan.filter(|_| answered).map(|p| schedules::is_open(s, now, tz, Some(p)));
                match &self.scheduler {
                    Some(sched) => sched.with_plan(ask),
                    None => self.host.using::<relay_core::caps::PlanCap>(relay_core::caps::PLAN).and_then(|c| ask(Some(&|from, to| (c.times)(from, to)))),
                }
            } else {
                Some(false)
            };
            seen.insert(s["id"].as_str().unwrap_or("").to_owned(), Seen { name: s["name"].as_str().unwrap_or("").to_owned(), planned, by_windows, by_plan });
        }
        let said = self.host.using::<relay_core::caps::StreamsCap>(relay_core::caps::STREAMS).map(|c| c.0.on_air());
        let (before, was_air, air) = {
            let mut m = self.memory();
            // What the plan last said stands while it cannot be asked.
            if let Some(before) = &m.open {
                for (id, s) in &mut seen {
                    s.by_plan = s.by_plan.or_else(|| before.get(id).and_then(|b| b.by_plan));
                }
            }
            let before = m.open.replace(seen.clone());
            let was = m.air.last();
            let air = said.and_then(|said| m.air.read(said, now as f64));
            (before, was, air)
        };
        if let Some(before) = before {
            for (id, s) in seen.iter().filter(|(_, s)| s.open()) {
                // Learning the service times for the first time is not the schedule opening.
                let learned = |b: &Seen| s.planned && !s.by_windows && b.by_plan.is_none();
                if before.get(id).is_none_or(|b| !b.open() && !learned(b)) {
                    self.hear("schedule.opened", &s.name);
                }
            }
            for (id, b) in before.iter().filter(|(_, b)| b.open()) {
                if !seen.get(id).is_some_and(Seen::open) {
                    self.hear("schedule.closed", &b.name);
                }
            }
        }
        if let (Some(was), Some(air)) = (was_air, air) {
            if was != air {
                self.hear(if air { "air.on" } else { "air.off" }, "");
            }
        }
    }

    fn handle(self: &Arc<Self>, heard: &Heard) {
        let cfg = self.config();
        let rehearsal = self.rehearsal(&cfg);
        let tz = schedules::clean_zone(cfg["timezone"].as_str().unwrap_or(""));
        let (date, minute) = schedules::local_of_utc((relay_captions::clock::wall() as i64).div_euclid(60), tz);
        let at = self.started.elapsed().as_secs_f64();
        let mut live = Vec::new();
        // Taken before the limiter counts anything, so a rule skipped because Relay is busy keeps its cooldown.
        let permit = Arc::clone(&self.running).try_acquire_owned().ok();
        {
            let mut m = self.memory();
            let now = Moment { rehearsal, date, minute, last: &m.last };
            let matched: Vec<Value> = cfg[KEY]["rules"].as_array().into_iter().flatten().filter(|r| automation::matches(r, &heard.kind, &heard.value, &now)).cloned().collect();
            for rule in matched {
                let fired = Fired::of(&rule);
                if permit.is_none() && !(rehearsal && rule["rehearsal_live"] != true) {
                    note(&mut m.log, &fired, heard, "skipped", "Skipped: too many rules are still running.");
                } else if let Err(why) = m.limiter.allow(&fired.id, rule["cooldown_s"].as_i64().unwrap_or(automation::COOLDOWN_DEFAULT_S), heard.hop, at) {
                    note(&mut m.log, &fired, heard, "skipped", why);
                } else if rehearsal && rule["rehearsal_live"] != true {
                    let would = self.describe(&fired);
                    note(&mut m.log, &fired, heard, "preview", &would);
                } else {
                    live.push(fired);
                }
            }
            if m.last.len() < QUEUE || m.last.contains_key(&heard.kind) {
                m.last.insert(heard.kind.clone(), heard.value.clone());
            }
        }
        let Some(permit) = permit.filter(|_| !live.is_empty()) else { return };
        let (me, heard) = (Arc::clone(self), Heard { kind: heard.kind.clone(), value: heard.value.clone(), hop: heard.hop });
        tokio::spawn(async move {
            for fired in live {
                me.run_rule(&fired, &heard).await;
            }
            drop(permit);
        });
    }

    async fn run_rule(&self, fired: &Fired, heard: &Heard) {
        let mut failed = Vec::new();
        let mut done = Vec::new();
        for (id, value) in &fired.steps {
            let Some(command) = commands::find(&self.host, id) else {
                failed.push(format!("{id} is not available: its module is off."));
                continue;
            };
            let args = rule_args(&command, value);
            let who = commands::automation(command.permission);
            let run = HOP.scope(heard.hop + 1, commands::run(&self.host, id, &args, &who));
            match tokio::time::timeout(ACTION_TIMEOUT, run).await {
                Ok(Ok(said)) => done.push(said),
                Ok(Err(why)) => failed.push(why),
                Err(_) => failed.push(format!("{}: no answer in time.", command.label)),
            }
        }
        let (outcome, said) = if failed.is_empty() { ("ran", done.join(" ")) } else { ("failed", failed.join(" ")) };
        note(&mut self.memory().log, fired, heard, outcome, &said);
        let summary = format!("Automation ran the rule {}{}", fired.name, if failed.is_empty() { "" } else { " (with problems)" });
        self.host.record("automation.fire", &summary, &fired.id).await;
    }

    /// "Would: Switch OBS scene (Message), Fire a lighting cue (Walk-in)."
    fn describe(&self, fired: &Fired) -> String {
        let steps: Vec<String> = fired
            .steps
            .iter()
            .map(|(id, value)| {
                let what = commands::find(&self.host, id).map_or_else(|| format!("{id} (its module is off)"), |c| c.label.to_owned());
                if value.is_empty() { what } else { format!("{what} ({value})") }
            })
            .collect();
        format!("Would: {}.", steps.join(", "))
    }

    fn view(&self, can: &dyn Fn(&str) -> bool) -> Value {
        let cfg = self.config();
        let triggers: Vec<Value> = self.host.using_all::<Trigger>(automation::TRIGGER).into_iter().map(|(kind, t)| json!({"kind": kind, "label": t.label, "values": (t.values)()})).collect();
        let actions: Vec<Value> = rule_commands(&self.host)
            .map(|(id, c)| {
                let arg = c.args.first();
                let choices: Vec<Value> = arg.map_or_default(|a| match &a.kind {
                    commands::Kind::OneOf(allowed) => allowed.iter().map(|v| json!(v)).collect(),
                    commands::Kind::Bool => vec![json!("on"), json!("off")],
                    _ => a.choices.as_ref().map_or_default(|f| f().into_iter().map(|(value, name)| if value == name { json!(value) } else { json!({"value": value, "name": name}) }).collect()),
                });
                json!({"id": id, "label": c.label, "takes": arg.map_or("", |a| a.about), "choices": choices, "allowed": can(c.permission)})
            })
            .collect();
        let log: Vec<Value> = self.memory().log.iter().cloned().collect();
        let rules = cfg[KEY]["rules"].as_array().cloned().unwrap_or_default();
        json!({
            "revision": revision(&rules),
            "rules": rules,
            "rehearsal": self.rehearsal(&cfg),
            "demo": self.demo,
            "triggers": triggers,
            "actions": actions,
            "log": log,
        })
    }

    /// Whether the person saving may have every action of every rule they added or changed.
    fn allowed_actions(&self, can: &dyn Fn(&str) -> bool) -> BTreeSet<String> {
        rule_commands(&self.host).filter(|(_, c)| can(c.permission)).map(|(id, _)| id).collect()
    }
}

/// The commands a rule can run: a rule keeps one value, so no command that needs two, nothing a person alone may do, and nothing that
/// only reads (a rule has no use for the answer).
fn rule_commands(host: &Host) -> impl Iterator<Item = (String, Arc<Command>)> {
    commands::all(host).into_iter().filter(|(_, c)| c.risk != Risk::Blocked && !c.reads_only() && c.args.len() <= 1)
}

/// A rule's one value, as the arguments of its command.
fn rule_args(command: &Command, value: &str) -> serde_json::Map<String, Value> {
    command.args.first().filter(|_| !value.is_empty()).map(|a| (a.name.to_owned(), json!(value))).into_iter().collect()
}

impl Fired {
    fn of(rule: &Value) -> Self {
        let text = |v: &Value| v.as_str().unwrap_or("").to_owned();
        Self {
            id: text(&rule["id"]),
            name: text(&rule["name"]),
            steps: rule["actions"].as_array().into_iter().flatten().map(|s| (text(&s["action"]), text(&s["value"]))).collect(),
        }
    }
}

fn note(log: &mut VecDeque<Value>, fired: &Fired, heard: &Heard, outcome: &str, said: &str) {
    log.push_front(json!({
        "at": relay_captions::clock::wall() as i64,
        "rule": fired.name,
        "trigger": heard.kind,
        "value": heard.value,
        "outcome": outcome,
        "detail": said,
    }));
    log.truncate(LOG_MAX);
}

/// Names the list as it is now, so a save made from an older one is refused.
fn revision(rules: &[Value]) -> String {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hash = DefaultHasher::new();
    for rule in rules {
        rule.to_string().hash(&mut hash);
    }
    format!("{:016x}", hash.finish())
}

fn new_id() -> String {
    use std::hash::{BuildHasher, Hasher};
    format!("{:016x}", std::collections::hash_map::RandomState::new().build_hasher().finish())
}

// ------------------------------------------------------------------------------------------------------------- module health

/// How often the modules' health is looked at.
const HEALTH_EVERY: Duration = Duration::from_secs(5);
use relay_core::timeline::Level;

/// Report a module that stops working, and one that works again, as rule triggers: nobody has to have the Modules page open.
pub fn watch_modules(host: Host, registry: Arc<relay_core::Registry>, shutdown: relay_core::Shutdown) {
    for (kind, label) in [("module.failed", "A module stops working"), ("module.recovered", "A module works again")] {
        let registry = Arc::clone(&registry);
        automation::offer_trigger(&host, "core", kind, Trigger {
            label,
            values: Box::new(move || registry.modules().iter().map(|m| m.manifest().name.to_owned()).collect()),
        });
    }
    tokio::spawn(async move {
        let mut down = BTreeMap::new();
        let mut look = tokio::time::interval(HEALTH_EVERY);
        look.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                () = shutdown.wait() => break,
                _ = look.tick() => {
                    for (failed, name) in registry.health_changes(&mut down) {
                        let kind = if failed { "module.failed" } else { "module.recovered" };
                        host.announce(automation::EVENT, &json!({"kind": kind, "value": name}).to_string());
                        let id = registry.modules().iter().map(|m| m.manifest()).find(|m| m.name == name).map_or("relay", |m| m.id);
                        let (level, what) = if failed { (Level::Error, "stopped working") } else { (Level::Info, "works again") };
                        relay_core::timeline::add(&host, id, relay_core::timeline::Kind::Connection, level, &format!("{name} {what}"));
                    }
                }
            }
        }
    });
}

// ------------------------------------------------------------------------------------------------------------------- routes

#[derive(Clone)]
struct Ctx {
    engine: Arc<Engine>,
    acc: Arc<Accounts>,
}

pub fn routes(engine: Arc<Engine>, acc: Arc<Accounts>) -> Router {
    Router::new()
        .route("/api/admin/automation", get(show))
        .route("/api/admin/automation/rules", put(save))
        .route("/api/admin/automation/rehearsal", post(rehearsal))
        .route("/api/admin/automation/rules/{id}/preview", post(preview))
        .with_state(Ctx { engine, acc })
}

async fn guard(c: &Ctx, conn: Ext, headers: &HeaderMap, perm: &'static str) -> Result<Caller, Response> {
    c.acc.caller(headers, conn.map(|x| x.0), Some(perm)).await
}

async fn body_of(req: Request) -> Result<Value, Response> {
    let raw = axum::body::to_bytes(req.into_body(), BODY_MAX).await.unwrap_or_default();
    match serde_json::from_slice::<Value>(&raw) {
        Ok(v @ Value::Object(_)) => Ok(v),
        _ => Err(detail(422, "That request is not valid.")),
    }
}

fn answer(c: &Ctx, who: &Caller) -> Response {
    Json(c.engine.view(&|p| who.user.can(p))).into_response()
}

async fn show(State(c): State<Ctx>, conn: Ext, req: Request) -> Response {
    match guard(&c, conn, req.headers(), "automation.view").await {
        Ok(who) => answer(&c, &who),
        Err(r) => r,
    }
}

/// `{"rules": [...], "revision": "..."}`: the whole list, in the order they run, and the revision it was made from. 409
/// when the list has changed since.
async fn save(State(c): State<Ctx>, conn: Ext, req: Request) -> Response {
    let who = match guard(&c, conn, req.headers(), "automation.manage").await {
        Ok(w) => w,
        Err(r) => return r,
    };
    let payload = match body_of(req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let Some(raw) = payload["rules"].as_array() else { return detail(422, "That request is not valid.") };
    let Some(seen) = payload["revision"].as_str().map(str::to_owned) else { return detail(422, "That request is not valid.") };
    if raw.len() > automation::MAX_RULES {
        return detail(400, "There can be at most 100 rules.");
    }
    let mut rules: Vec<Value> = Vec::new();
    for r in raw {
        let mut rule = match automation::clean_rule(r, new_id) {
            Ok(v) => v,
            Err(why) => return detail(400, why),
        };
        if rules.iter().any(|o| o["id"] == rule["id"]) {
            rule["id"] = json!(new_id());
        }
        rules.push(rule);
    }
    let allowed = c.engine.allowed_actions(&|p| who.user.can(p));
    let count = rules.len();
    let saved = c.engine.change(move |cfg| {
        let mut auto = cfg.get(KEY).filter(|v| v.is_object()).cloned().unwrap_or_else(|| json!({}));
        // A rule left exactly as it was (moved, or kept while another changed) needs nothing new of the person saving.
        let kept = auto["rules"].as_array().cloned().unwrap_or_default();
        if revision(&kept) != seen {
            return Err(detail(409, "The rules changed since this page read them. Check the list, then make your change again."));
        }
        let changed = rules.iter().filter(|r| !kept.contains(r));
        if changed.flat_map(|r| r["actions"].as_array().into_iter().flatten()).any(|s| !s["action"].as_str().is_some_and(|a| allowed.contains(a))) {
            return Err(detail(403, "Your role cannot use one of those actions, or it is not available now."));
        }
        auto["rules"] = Value::Array(rules);
        cfg[KEY] = auto;
        Ok(())
    })
    .await;
    if let Err(r) = saved {
        return r;
    }
    c.acc.record(&who, "automation.change", "Changed the automation rules", "", Some(json!({"rules": count}))).await;
    answer(&c, &who)
}

/// `{"on": true}`: rehearsal mode.
async fn rehearsal(State(c): State<Ctx>, conn: Ext, req: Request) -> Response {
    let who = match guard(&c, conn, req.headers(), "automation.manage").await {
        Ok(w) => w,
        Err(r) => return r,
    };
    let payload = match body_of(req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let Some(on) = payload["on"].as_bool() else { return detail(422, "That request is not valid.") };
    let saved = c.engine.change(move |cfg| {
        let mut auto = cfg.get(KEY).filter(|v| v.is_object()).cloned().unwrap_or_else(|| json!({}));
        auto["rehearsal"] = json!(on);
        cfg[KEY] = auto;
        Ok(())
    })
    .await;
    if let Err(r) = saved {
        return r;
    }
    let summary = if on { "Turned automation's rehearsal mode on" } else { "Turned automation's rehearsal mode off" };
    c.acc.record(&who, "automation.rehearsal", summary, "", None).await;
    answer(&c, &who)
}

/// What one saved rule would do, running nothing.
async fn preview(State(c): State<Ctx>, Path(id): Path<String>, conn: Ext, req: Request) -> Response {
    if let Err(r) = guard(&c, conn, req.headers(), "automation.view").await {
        return r;
    }
    let cfg = c.engine.config();
    let Some(rule) = cfg[KEY]["rules"].as_array().into_iter().flatten().find(|r| r["id"] == id.as_str()) else { return detail(404, "There is no such rule.") };
    Json(json!({"detail": c.engine.describe(&Fired::of(rule))})).into_response()
}
