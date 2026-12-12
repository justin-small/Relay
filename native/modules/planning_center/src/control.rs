//! Next / Previous / Take control / Release from a caption panel (#80) or the admin page (`pccontrol.py`).
//!
//! `POST /api/panels/{id}/service/{next|previous|take_control|release}` with `{"key": "<the panel's control key>", "type": "<service type id>"}`
//! on the viewer port, like everything a panel sends: no login and plain HTTP. What bounds a stranger on the LAN:
//!
//! * a panel may press only while the operator has set its service mode to "control" or "both" in admin. Every panel starts "off";
//! * it must send the random key Relay gave it when control was turned on;
//! * a quarter second between presses from one panel (the panel itself sends one at a time, so this only stops a flood);
//! * the press goes to a service type Relay follows, and to today's plan for it.
//!
//! The panel never holds the Planning Center token. Relay presses the button as the token's owner, and the answer (the new LIVE state) goes
//! straight to every panel on the Service feed.
//!
//! What Planning Center does, checked against a real account: the action paths are `.../plans/{plan}/live/{action}`, with no LIVE id; Next and
//! Previous are refused (403) unless the token's owner has control; `toggle_control` takes control, and releases it when the owner already has
//! it. So Take control does nothing when Relay's person already has control, and Release does nothing when they don't.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};

use relay_core::caps::{PanelsCap, PANELS};
use relay_core::Host;
use serde_json::{json, Value};
use subtle::ConstantTimeEq;

use crate::client::{Kind, Op, Services};
use crate::feed::ServiceFeed;
use crate::follower::{now, Follower, Listener};
use crate::plan::s;

pub const ACTIONS: [&str; 4] = ["next", "previous", "take_control", "release"];
pub const MIN_GAP_S: f64 = 0.25;
/// The longest a press waits for the one ahead of it.
const TURN_WAIT: std::time::Duration = std::time::Duration::from_secs(5);
pub const LOG_MAX: usize = 100;
pub const BODY_MAX_BYTES: usize = 512;
/// The most presses one try at moving LIVE makes.
pub const MAX_DRIVE_STEPS: u32 = 12;

/// What a panel is told when a press does not go through: a short code it words itself, and an HTTP status. The reason stays in Relay's log.
pub fn status_of(code: &str) -> u16 {
    match code {
        "not_allowed" | "bad_key" => 403,
        "too_fast" => 429,
        "not_followed" | "no_plan" | "not_controlling" => 409,
        "not_connected" => 503,
        _ => 502,
    }
}

/// How the admin page words a refusal (a panel words the code itself).
pub fn admin_words(code: &str) -> &'static str {
    match code {
        "not_followed" => "Relay is not following that service type.",
        "no_plan" => "There is no plan today for that service type.",
        "not_controlling" => "Take control first: Planning Center lets only the person running LIVE move it.",
        "not_connected" => "Connect to Planning Center first.",
        "unreachable" => "Planning Center did not answer. Try again.",
        "refused" => "Planning Center refused that. The log has the reason.",
        "too_fast" => "Another press is still going through. Try again in a moment.",
        _ => "",
    }
}

/// A press that did not go through, as one of the fixed codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Refused(pub &'static str);

impl Refused {
    pub fn status(self) -> u16 {
        status_of(self.0)
    }
}

pub struct Control {
    host: Host,
    follower: Arc<Follower>,
    feed: Arc<ServiceFeed>,
    actions: Mutex<VecDeque<Value>>,
    last: Mutex<BTreeMap<String, f64>>,
    me: Mutex<Option<String>>,
    lock: tokio::sync::Mutex<()>,
    clock: Box<dyn Fn() -> f64 + Send + Sync>,
    /// Called after each press, for the admin status stream.
    on_action: Mutex<Option<Listener>>,
}

impl Control {
    pub fn new(host: Host, follower: Arc<Follower>, feed: Arc<ServiceFeed>) -> Arc<Self> {
        let started = std::time::Instant::now();
        Self::with_clock(host, follower, feed, Box::new(move || started.elapsed().as_secs_f64()))
    }

    /// With a clock of the caller's: a test moves it instead of sleeping.
    pub fn with_clock(host: Host, follower: Arc<Follower>, feed: Arc<ServiceFeed>, clock: Box<dyn Fn() -> f64 + Send + Sync>) -> Arc<Self> {
        Arc::new(Self {
            host,
            follower,
            feed,
            actions: Mutex::new(VecDeque::new()),
            last: Mutex::new(BTreeMap::new()),
            me: Mutex::new(None),
            lock: tokio::sync::Mutex::new(()),
            clock,
            on_action: Mutex::new(None),
        })
    }

    pub fn set_on_action(&self, listener: Option<Listener>) {
        *self.on_action.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = listener;
    }

    /// The panels' registry, while the server owns it; `None` otherwise.
    fn panels(&self) -> Option<Arc<PanelsCap>> {
        self.host.using::<PanelsCap>(PANELS)
    }

    /// Whether `id` names a panel the registry knows.
    pub fn knows_panel(&self, id: &str) -> bool {
        self.panels().is_some_and(|p| p.0.known(id))
    }

    // -- checks ---------------------------------------------------------------------------------------------------------------------
    /// Refused unless this panel may control and sent its key. Not logged: anyone on the LAN can get this far, and must not be able to flood
    /// the operator's list.
    fn authorize(&self, pid: &str, body: &Value) -> Result<(), Refused> {
        let want = self.panels().and_then(|p| p.0.control_key(pid)).ok_or(Refused("not_allowed"))?;
        match body.get("key").and_then(Value::as_str) {
            Some(key) if bool::from(key.as_bytes().ct_eq(want.as_bytes())) => Ok(()),
            _ => Err(Refused("bad_key")),
        }
    }

    /// The service type to act on, or a refusal.
    fn target(&self, pid: &str, body: &Value) -> Result<String, Refused> {
        let at = (self.clock)();
        {
            let mut last = self.last.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if at - last.get(pid).copied().unwrap_or(-1e9) < MIN_GAP_S {
                return Err(Refused("too_fast"));
            }
            last.insert(pid.to_owned(), at);
        }
        let offered: Vec<String> = self.feed.offered().iter().map(|o| s(o, "service_type")).collect();
        if offered.is_empty() && self.follower.client().is_none() {
            return Err(Refused("not_connected"));
        }
        let configured = self.panels().map_or_default(|p| s(&p.0.service(pid), "service_type"));
        let mut st = if configured.is_empty() { s(body, "type") } else { configured };
        if st.is_empty() && offered.len() == 1 {
            st.clone_from(&offered[0]);
        }
        if !offered.contains(&st) {
            return Err(Refused("not_followed"));
        }
        match self.follower.track(&st) {
            Some(t) if t.plan.is_some() => Ok(st),
            _ => Err(Refused("no_plan")),
        }
    }

    async fn my_id(&self, client: &dyn Services) -> Result<String, crate::client::PcError> {
        if let Some(id) = self.follower.me_id().filter(|i| !i.is_empty()) {
            return Ok(id);
        }
        let cached = self.me.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
        if let Some(c) = cached {
            return Ok(c);
        }
        let id = s(&json!({"id": client.call(Op::Me).await?}), "id");
        *self.me.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(id.clone());
        Ok(id)
    }

    // -- the press ------------------------------------------------------------------------------------------------------------------
    /// Carry out one press. Returns the panel's Service feed message with the new state; a refusal otherwise. Every attempt that gets past the
    /// key is logged.
    pub async fn press(&self, pid: &str, action: &str, body: &Value) -> Result<Value, Refused> {
        self.authorize(pid, body)?;
        let mut st: String = s(body, "type").chars().take(20).collect();
        let result = async {
            st = self.target(pid, body)?;
            let _turn = self.turn().await?; // one press at a time across panels: no interleaved toggles
            self.press_once(&st, action).await
        }
        .await;
        match result {
            Ok(did) => {
                self.record(pid, &st, action, if did { "ok" } else { "unchanged" }, None);
                Ok(self.feed.payload(&st, None))
            }
            Err(r) => {
                self.record(pid, &st, action, r.0, None);
                Err(r)
            }
        }
    }

    /// The same press from the admin page or /screen's operator (#148): the signed-in user is already checked by the route, so no panel key or
    /// gap. Logged with the panels' presses under the user's name.
    pub async fn press_admin(&self, st: &str, action: &str, who: &str) -> Result<bool, Refused> {
        let offered: Vec<String> = self.feed.offered().iter().map(|o| s(o, "service_type")).collect();
        let mut st = st.to_owned();
        if offered.is_empty() && self.follower.client().is_none() {
            self.record("admin", &st, action, "not_connected", Some(who));
            return Err(Refused("not_connected"));
        }
        if st.is_empty() && offered.len() == 1 {
            st = offered[0].clone();
        }
        let result = async {
            if !offered.contains(&st) {
                return Err(Refused("not_followed"));
            }
            if self.follower.track(&st).is_none_or(|t| t.plan.is_none()) {
                return Err(Refused("no_plan"));
            }
            let _turn = self.turn().await?;
            self.press_once(&st, action).await
        }
        .await;
        match result {
            Ok(did) => {
                self.record("admin", &st, action, if did { "ok" } else { "unchanged" }, Some(who));
                Ok(did)
            }
            Err(r) => {
                self.record("admin", &st, action, r.0, Some(who));
                Err(r)
            }
        }
    }

    /// The turn to press. A press ahead may be waiting out a rate limit: a button is not left hanging behind it.
    async fn turn(&self) -> Result<tokio::sync::MutexGuard<'_, ()>, Refused> {
        tokio::time::timeout(TURN_WAIT, self.lock.lock()).await.map_err(|_| Refused("too_fast"))
    }

    async fn press_once(&self, st: &str, action: &str) -> Result<bool, Refused> {
        let client = self.follower.client().ok_or(Refused("not_connected"))?;
        let plan = self.follower.track(st).and_then(|t| t.plan).map(|p| s(&p, "id")).ok_or(Refused("no_plan"))?;
        let st_owned = st.to_owned();
        let result: Result<Option<Value>, crate::client::PcError> = async {
            if matches!(action, "take_control" | "release") {
                let live = client.call(Op::Live { st: st_owned.clone(), plan: plan.clone() }).await?;
                let me = self.my_id(client.as_ref()).await?;
                let mine = live["controller"].is_object() && s(&live["controller"], "id") == me;
                if mine == (action == "take_control") {
                    self.follower.apply_live(st, live, None);
                    return Ok(None); // already as asked: toggling would undo it
                }
                Ok(Some(client.call(Op::LiveAction { st: st_owned.clone(), plan: plan.clone(), action: "toggle_control" }).await?))
            } else {
                let name = if action == "next" { "go_to_next_item" } else { "go_to_previous_item" };
                Ok(Some(client.call(Op::LiveAction { st: st_owned.clone(), plan: plan.clone(), action: name }).await?))
            }
        }
        .await;
        match result {
            Ok(Some(live)) => {
                self.follower.apply_live(st, live, None);
                Ok(true)
            }
            Ok(None) => Ok(false),
            Err(exc) if exc.kind == Kind::Network => Err(Refused("unreachable")),
            Err(exc) if exc.status == Some(403) && matches!(action, "next" | "previous") => Err(Refused("not_controlling")),
            Err(exc) => {
                tracing::warn!("Planning Center refused {action} for service type {st}: {}", exc.detail());
                Err(Refused("refused"))
            }
        }
    }

    // -- ProPresenter drives LIVE (the link) ------------------------------------------------------------------------------------
    /// Move the plan's LIVE to one of the plan items in `targets` (ids), using the same Next / Previous presses as a panel, one press at a time under
    /// the same lock. `order` is the plan's item ids in order.
    ///
    /// It NEVER takes control: it first reads LIVE fresh and does nothing unless Relay's own token is the controller. It goes forward to the first target
    /// after the current item; backwards only when `allow_back` and then to the nearest target behind, never past it; and it stops as soon as an answer
    /// shows it arrived, overshot or did not move. No secret reaches the result or the log: only the fixed codes and the controller's display name.
    pub async fn drive(&self, st: &str, order: &[String], targets: &[String], allow_back: bool) -> relay_core::caps::DriveResult {
        let _turn = self.lock.lock().await;
        let done = |result: &str, steps: u32, who: &str| {
            self.record("propresenter", st, "drive", &if steps == 0 { result.to_owned() } else { format!("{result} ({steps} step{})", if steps == 1 { "" } else { "s" }) }, Some("ProPresenter"));
            relay_core::caps::DriveResult { result: result.to_owned(), steps, who: who.to_owned() }
        };
        let Some(client) = self.follower.client() else { return done("not_connected", 0, "") };
        let Some(plan) = self.follower.track(st).and_then(|t| t.plan).map(|p| s(&p, "id")) else { return done("no_plan", 0, "") };
        let fetched = async {
            let live = client.call(Op::Live { st: st.to_owned(), plan: plan.clone() }).await?;
            let me = self.my_id(client.as_ref()).await?;
            Ok::<_, crate::client::PcError>((live, me))
        }
        .await;
        let (live, me) = match fetched {
            Ok(got) => got,
            Err(exc) => {
                tracing::warn!("Planning Center would not answer for ProPresenter's LIVE advance ({:?})", exc.kind);
                return done(if exc.kind == Kind::Network { "unreachable" } else { "refused" }, 0, "");
            }
        };
        self.follower.apply_live(st, live.clone(), None);
        let ctrl = &live["controller"];
        if !ctrl.is_object() {
            return done("nobody", 0, "");
        }
        if s(ctrl, "id") != me {
            let name = s(ctrl, "name");
            return done("someone_else", 0, if name.is_empty() { "Someone" } else { &name });
        }
        let cur = live["current"]["item"].as_str().map(str::to_owned);
        let position = |id: &str| order.iter().position(|o| o == id);
        let at: Option<i64> = match &cur {
            Some(c) => position(c).map(|p| p as i64),
            None => Some(-1),
        };
        let Some(at) = at else { return done("unknown_item", 0, "") };
        if cur.as_deref().is_some_and(|c| targets.iter().any(|t| t == c)) {
            return done("already", 0, "");
        }
        let places: Vec<i64> = targets.iter().filter_map(|t| position(t)).map(|p| p as i64).collect();
        let ahead = places.iter().copied().filter(|p| *p > at).min();
        let behind = places.iter().copied().filter(|p| *p < at).max();
        let (goal, action) = match (ahead, behind) {
            (Some(g), _) => (g, "next"),
            (None, Some(g)) if allow_back => (g, "previous"),
            (None, Some(_)) => return done("behind", 0, ""),
            (None, None) => return done("not_in_plan", 0, ""),
        };
        let mut steps = 0u32;
        while steps < MAX_DRIVE_STEPS {
            if let Err(r) = self.press_once(st, action).await {
                return done(if r.0 == "not_controlling" { "lost_control" } else { r.0 }, steps, "");
            }
            steps += 1;
            let now_at = self.follower.track(st).and_then(|t| t.live).and_then(|l| l["current"]["item"].as_str().map(str::to_owned));
            let here = now_at.as_deref().and_then(position).map(|p| p as i64);
            if now_at.as_deref().is_some_and(|c| targets.iter().any(|t| t == c)) {
                return done(if action == "next" { "advanced" } else { "went_back" }, steps, "");
            }
            if here.is_none_or(|h| (action == "next" && h > goal) || (action == "previous" && h < goal)) {
                return done("overshot", steps, ""); // a skipped item (excluded or a header): stop where it landed
            }
        }
        done("too_far", steps, "")
    }

    fn record(&self, pid: &str, st: &str, action: &str, result: &str, name: Option<&str>) {
        let name = name.map(str::to_owned).or_else(|| self.panels().map(|p| p.0.display_name(pid))).unwrap_or_default();
        let entry = json!({"at": now(), "panel": pid, "panel_name": name, "service_type": st, "action": action, "result": result});
        {
            let mut log = self.actions.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            log.push_front(entry);
            log.truncate(LOG_MAX);
        }
        tracing::info!("Panel {name} ({}): {action} on service type {st} -> {result}", pid.chars().take(8).collect::<String>());
        if let Some(l) = self.on_action.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone() {
            l();
        }
    }

    pub fn recent(&self) -> Vec<Value> {
        self.actions.lock().unwrap_or_else(std::sync::PoisonError::into_inner).iter().cloned().collect()
    }
}
