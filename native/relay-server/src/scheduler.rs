//! The engine's scheduler (#723): `app/scheduler.py`. A background task ticks every few seconds and compares now with the merged windows of
//! the schedules the operator picked for the engine (`engine_schedules`, windows in `relay_core::schedules`), and starts and stops the
//! stream of the captions engine here. The rules, in the order they bite:
//!
//! - Inside a window and not running: start. A server restarted mid-window catches up the same way; a window missed entirely is not run
//!   after the fact.
//! - Inside a window and already running (a manual start, or an earlier window that ran into this one): leave it alone, and stop it at
//!   this window's end.
//! - The operator presses Stop inside a window: that window is held and nothing restarts until the next scheduled start. A manual Start
//!   clears the hold.
//! - A manual Start outside any window is never stopped by the scheduler.
//! - A schedule edited or deleted while its session is live never cuts the session off; it is released to the operator to stop by hand.
//! - A start that fails (no key, no audio device) is retried on the next tick for as long as the window is open.
//! - In rehearsal mode (`RELAY_DEMO=1`) a scheduled start is skipped: a rehearsal must never open a billed session.
//!
//! A cue (#883, `engine_cue`: something a module hears, [`relay_core::caps::CUE_HEARD`]) may start the stream early: only within [`EARLY_S`] before a
//! picked window, which then stops it as usual, so a cue heard by mistake cannot leave a billed session running. It never lifts a hold.
//!
//! The hold is in memory only, so a restart during a held window starts the session again: the catch-up rule wins over a stop nobody can
//! remember. The Planning Center service times a schedule may add come from the module while it is on (`plan.times`).

use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::Duration;

use relay_captions::engine::{Captions, Settings};
use relay_core::caps::{PlanBuildingTimesCap, PlanCap, CUE_HEARD, PLAN, PLAN_BUILDING_TIMES};
use relay_core::schedules::{self, PlanSource, Window};
use relay_core::Host;
use serde_json::{json, Value};

const TICK: Duration = Duration::from_secs(5);
/// How long before a window a cue may start the stream.
pub const EARLY_S: i64 = 3600;

/// The time now, UTC epoch seconds.
pub type Clock = Arc<dyn Fn() -> i64 + Send + Sync>;

fn wall() -> i64 {
    relay_captions::clock::wall() as i64
}

/// What changes what the panel shows: the active schedule, who started the session, the hold and the next start and stop.
type Signature = (Option<String>, Option<String>, bool, Option<i64>, Option<i64>);

#[derive(Default)]
struct State {
    /// End (UTC) of the window whose session this runner is managing, or `None` when the session, if any, belongs to the operator.
    owned_until: Option<i64>,
    owned_tz: String,
    /// Start and end (UTC) of the window the operator stopped inside.
    held: Option<(i64, i64)>,
    /// Start (UTC) of the window a cue started the stream ahead of.
    early: Option<i64>,
    /// Which schedule started the live session, for the panel.
    started_by: Option<String>,
    fail: Option<String>,
    sig: Option<Signature>,
}

/// Whether window `w` shares any time with the held stretch.
fn overlaps(held: Option<(i64, i64)>, w: &Window) -> bool {
    held.is_some_and(|(start, end)| w.start < end && start < w.stop)
}

pub struct Scheduler {
    settings: Arc<dyn Settings>,
    /// The building whose service times this follows (#1025); `""` while the church has one.
    building: Mutex<String>,
    host: Option<Host>,
    clock: Clock,
    /// Whether this is a rehearsal (`RELAY_DEMO=1`).
    demo: Arc<dyn Fn() -> bool + Send + Sync>,
    captions: OnceLock<Weak<Captions>>,
    state: Mutex<State>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Scheduler {
    pub fn new(settings: Arc<dyn Settings>, host: Option<Host>) -> Arc<Self> {
        Self::with_clock(settings, host, Arc::new(wall), Arc::new(relay_captions::demo::demo_mode))
    }

    /// As [`Scheduler::new`], with a clock of its own and its own answer to "is this a rehearsal" (a test moves both).
    pub fn with_clock(settings: Arc<dyn Settings>, host: Option<Host>, clock: Clock, demo: Arc<dyn Fn() -> bool + Send + Sync>) -> Arc<Self> {
        Arc::new(Self { settings, building: Mutex::default(), host, clock, demo, captions: OnceLock::new(), state: Mutex::new(State { owned_tz: schedules::DEFAULT_TIMEZONE.to_owned(), ..State::default() }) })
    }

    /// The engine whose stream this starts and stops.
    pub fn attach(&self, captions: &Arc<Captions>) {
        let _ = self.captions.set(Arc::downgrade(captions));
    }

    /// Follow this building's service times.
    pub fn set_building(&self, building: &str) {
        building.clone_into(&mut lock(&self.building));
    }

    fn engine(&self) -> Option<Arc<Captions>> {
        self.captions.get().and_then(Weak::upgrade)
    }

    fn running(&self) -> bool {
        self.engine().is_some_and(|c| c.stream_status()["running"].as_bool().unwrap_or(false))
    }

    /// Tick until `shutdown`.
    pub fn run(self: &Arc<Self>, shutdown: relay_core::Shutdown) {
        if let Some(host) = &self.host {
            let (me, runtime) = (Arc::downgrade(self), tokio::runtime::Handle::current());
            host.listen(
                "core",
                CUE_HEARD,
                Arc::new(move |cue: &str| {
                    let Some(me) = me.upgrade() else { return };
                    let id = serde_json::from_str::<Value>(cue).ok().and_then(|c| c["id"].as_str().map(str::to_owned)).unwrap_or_default();
                    runtime.spawn(async move { me.heard(&id, (me.clock)()).await });
                }),
            );
        }
        let me = Arc::clone(self);
        tokio::spawn(async move {
            loop {
                // A removed building's engine is gone, and its scheduler with it (#1025).
                if me.captions.get().is_some_and(|c| c.strong_count() == 0) {
                    break;
                }
                me.tick((me.clock)()).await;
                tokio::select! {
                    () = shutdown.wait() => break,
                    () = tokio::time::sleep(TICK) => {}
                }
            }
        });
    }

    /// The named schedules the operator picked to start and stop the engine, the time zone and the plan's service times.
    pub fn setup(&self) -> (Vec<Value>, String) {
        let cfg = self.settings.get();
        let picked = cfg["engine_schedules"].as_array().map_or(&[][..], Vec::as_slice);
        let scheds = picked.iter().filter_map(|r| r.as_str().and_then(|r| schedules::find(&cfg["schedules"], r))).cloned().collect();
        (scheds, schedules::clean_zone(cfg["timezone"].as_str().unwrap_or("")).to_owned())
    }

    /// Run `f` with today's Planning Center service times while that module is on.
    pub fn with_plan<T>(&self, f: impl FnOnce(PlanSource<'_>) -> T) -> T {
        let building = lock(&self.building).clone();
        let own = self.host.as_ref().filter(|_| !building.is_empty()).and_then(|h| h.using::<PlanBuildingTimesCap>(PLAN_BUILDING_TIMES));
        if let Some(plan) = own {
            let times = move |from: i64, to: i64| (plan.0)(&building, from, to);
            return f(Some(&times));
        }
        match self.host.as_ref().and_then(|h| h.using::<PlanCap>(PLAN)) {
            Some(plan) => {
                let times = move |from: i64, to: i64| (plan.times)(from, to);
                f(Some(&times))
            }
            None => f(None),
        }
    }

    /// A window of the schedules the operator picked for the engine is open now (what the REAPER module follows).
    pub fn window_open(&self) -> bool {
        let (scheds, tz) = self.setup();
        let now = (self.clock)();
        self.with_plan(|plan| schedules::current_window(&scheds, now, &tz, plan)).is_some()
    }

    /// The windows of the schedules picked for the engine that overlap `[from, to]` (UTC epoch seconds), merged where they touch (what Talkback follows).
    pub fn windows_between(&self, from: i64, to: i64) -> Vec<Window> {
        let (scheds, tz) = self.setup();
        self.with_plan(|plan| schedules::windows(&scheds, from, to, &tz, plan))
    }

    // ---- the decision ---------------------------------------------------------------------------------------------------------
    pub async fn tick(&self, now: i64) {
        // Settings that cannot be read are not "no schedules": decide nothing until they can.
        if !self.settings.get().is_object() {
            return;
        }
        let (scheds, tz) = self.setup();
        let mut win = self.with_plan(|plan| schedules::current_window(&scheds, now, &tz, plan));
        let running = self.running();
        let (mut stop, mut start) = (false, None);
        let early = {
            let mut st = lock(&self.state);
            if !running || win.is_some() {
                st.early = None;
            }
            st.early
        };
        // A stream started early is already its window's, so the window is not taken to have changed under it.
        if let (None, Some(at)) = (&win, early) {
            win = self.with_plan(|plan| schedules::next_window(&scheds, now, &tz, plan)).filter(|w| w.start == at);
        }
        {
            let mut st = lock(&self.state);
            if !running {
                st.started_by = None;
            }
            // A hold lasts to the end of the window that was stopped, however that window is edited or whether it is seen meanwhile.
            if st.held.is_some_and(|(_, end)| now >= end) {
                st.held = None;
            }
            match &win {
                None => {
                    if let Some(owned) = st.owned_until.take() {
                        if running && now >= owned {
                            stop = true;
                        } else if running {
                            tracing::info!("Schedule changed under a live session: leaving it running for the operator to stop");
                        }
                    }
                    st.fail = None;
                }
                Some(w) if overlaps(st.held, w) => st.held = st.held.map(|(start, end)| (start.min(w.start), end.max(w.stop))),
                Some(w) if running => {
                    st.owned_until = Some(w.stop);
                    st.owned_tz.clone_from(&w.tz);
                }
                Some(w) => start = Some(w.clone()),
            }
        }
        if stop {
            tracing::info!("Scheduled window ended: stopping");
            if let Some(c) = self.engine() {
                c.stop().await;
            }
            lock(&self.state).started_by = None;
        }
        if let Some(w) = start {
            self.start(&w).await;
        }
        self.push_if_changed(now);
    }

    async fn start(&self, win: &Window) {
        let label = win.names.join(", ");
        if (self.demo)() {
            // A rehearsal must never open a billed session, and a schedule coming due mid-rehearsal is the easy way to do it by
            // accident. Skip quietly (logged once per window), rather than retrying the engine's refusal every tick.
            let mut st = lock(&self.state);
            if st.fail.as_deref() != Some("demo") {
                tracing::info!("Scheduled start ({label}) skipped: rehearsal mode");
                st.fail = Some("demo".to_owned());
            }
            return;
        }
        let Some(engine) = self.engine() else { return };
        if let Err(refused) = engine.start().await {
            let mut st = lock(&self.state);
            if st.fail.as_deref() != Some(refused.message.as_str()) {
                tracing::warn!("Scheduled start ({label}) failed, will retry: {}", refused.message);
                st.fail = Some(refused.message);
            }
            return;
        }
        let mut st = lock(&self.state);
        st.fail = None;
        st.owned_until = Some(win.stop);
        st.owned_tz.clone_from(&win.tz);
        st.started_by = Some(label.clone());
        tracing::info!("Scheduled start: {label}, until {}", schedules::fmt_instant(win.stop, &win.tz));
    }

    // ---- cues -----------------------------------------------------------------------------------------------------------------
    /// A module heard cue `id`. Starts the stream if it is the one picked and a picked window is open or about to open.
    pub async fn heard(&self, id: &str, now: i64) {
        if id.is_empty() || self.settings.get()["engine_cue"].as_str() != Some(id) || self.running() {
            return;
        }
        let (scheds, tz) = self.setup();
        let win = self.with_plan(|plan| schedules::current_window(&scheds, now, &tz, plan).or_else(|| schedules::next_window(&scheds, now, &tz, plan)));
        let Some(win) = win.filter(|w| w.start - now <= EARLY_S && !overlaps(lock(&self.state).held, w)) else { return };
        self.start(&win).await;
        if self.running() && win.start > now {
            lock(&self.state).early = Some(win.start);
        }
        self.push_if_changed(now);
    }

    // ---- operator hooks -------------------------------------------------------------------------------------------------------
    /// The operator pressed Stop: hold the current window, if any.
    pub fn manual_stop(&self) {
        let now = (self.clock)();
        let (scheds, tz) = self.setup();
        let win = self.with_plan(|plan| schedules::current_window(&scheds, now, &tz, plan));
        let mut st = lock(&self.state);
        st.held = win.map(|w| (w.start, w.stop));
        st.early = None;
        st.owned_until = None;
        st.started_by = None;
    }

    /// The operator pressed Start: release any hold. Inside a window the next tick adopts the session and stops it at the window's end.
    pub fn manual_start(&self) {
        let mut st = lock(&self.state);
        st.held = None;
        st.started_by = None;
    }

    /// Look again straight away, after the time zone or the schedules changed.
    pub async fn poke(&self) {
        self.tick((self.clock)()).await;
    }

    // ---- status ---------------------------------------------------------------------------------------------------------------
    /// What the admin pages show of the schedule (`app/scheduler.py` `status`).
    pub fn status(&self) -> Value {
        self.status_at((self.clock)())
    }

    pub fn status_at(&self, now: i64) -> Value {
        let (scheds, tz) = self.setup();
        let running = self.running();
        let (win, nxt) = self.with_plan(|plan| (schedules::current_window(&scheds, now, &tz, plan), schedules::next_window(&scheds, now, &tz, plan)));
        let st = lock(&self.state);
        let stop = match (&st.owned_until, &nxt) {
            (Some(at), _) if running => Some(json!({"at": *at as f64, "label": schedules::fmt_instant(*at, &st.owned_tz)})),
            (_, Some(n)) => Some(json!({"at": n.stop as f64, "label": schedules::fmt_instant(n.stop, &n.tz)})),
            _ => None,
        };
        json!({
            "count": scheds.len(),
            "enabled": scheds.iter().filter(|s| s["enabled"] == true).count(),
            "active_schedule": win.as_ref().map(|w| w.names.join(", ")),
            "started_by_schedule": if running { st.started_by.clone() } else { None },
            "held": win.as_ref().is_some_and(|w| overlaps(st.held, w)),
            "next_scheduled_start": nxt.as_ref().map(|n| json!({"at": n.start as f64, "label": schedules::fmt_instant(n.start, &n.tz), "names": n.names})),
            "next_scheduled_stop": stop,
        })
    }

    /// Push the admin status when what the schedule shows changed, and not otherwise.
    fn push_if_changed(&self, now: i64) {
        let st = self.status_at(now);
        let at = |k: &str| st[k]["at"].as_f64().map(|f| f as i64);
        let sig: Signature = (st["active_schedule"].as_str().map(str::to_owned), st["started_by_schedule"].as_str().map(str::to_owned), st["held"] == true, at("next_scheduled_start"), at("next_scheduled_stop"));
        {
            let mut state = lock(&self.state);
            if state.sig.as_ref() == Some(&sig) {
                return;
            }
            state.sig = Some(sig);
        }
        if let Some(c) = self.engine() {
            c.push_status();
        }
    }
}
