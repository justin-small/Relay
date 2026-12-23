#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! The audit findings for the follower, the feeds and the chart (PRES-18, 19, 21, 22, 24, 25, 26, 44).

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::http::request::Parts;
use axum::http::{HeaderMap, Request};
use axum::response::Response;
use http_body_util::BodyExt;
use relay_core::caps::{PlanCap, PLAN};
use relay_core::future::BoxFuture;
use relay_core::{Authorizer, Host, Module, SettingsStore, Shutdown};
use relay_module_planning_center::client::{Download, Kind, Op, PcError, Rate, Services};
use relay_module_planning_center::follower::{now, Follower, MakeClient};
use relay_module_planning_center::{plan, PlanningCenter};
use serde_json::{json, Value};
use tower::ServiceExt;

#[derive(Default)]
struct Account {
    asked: HashMap<&'static str, u32>,
    failing: Vec<&'static str>,
    live: Value,
    /// Set to have a button answer arrive while the next LIVE poll is on its way.
    pressed: Option<(Arc<Follower>, Value)>,
}

struct World(Mutex<Account>);

impl World {
    fn asked(&self, what: &str) -> u32 {
        self.0.lock().unwrap().asked.get(what).copied().unwrap_or(0)
    }
    fn fail(&self, what: &[&'static str]) {
        self.0.lock().unwrap().failing = what.to_vec();
    }
}

impl Services for World {
    fn call(&self, op: Op) -> BoxFuture<'_, Result<Value, PcError>> {
        Box::pin(async move {
            let name = match op {
                Op::PlansFrom { .. } => "plans",
                Op::ServiceTypes => "types",
                Op::Live { .. } => "live",
                Op::Items { .. } => "items",
                Op::Arrangement { .. } => "arrangement",
                Op::ArrangementAttachments { .. } => "arrangement_files",
                Op::ItemAttachments { .. } => "item_files",
                Op::TimeZone => "zone",
                _ => "other",
            };
            tokio::task::yield_now().await;
            let mut a = self.0.lock().unwrap();
            *a.asked.entry(name).or_default() += 1;
            if a.failing.contains(&name) {
                return Err(PcError::new(Kind::Network, "down"));
            }
            let at = now();
            Ok(match name {
                "zone" => json!("UTC"),
                "types" => json!([{"id": "7", "name": "Sunday"}]),
                "plans" => json!([{"id": "700", "title": "Today", "times": [
                    {"id": "reh", "type": "rehearsal", "starts_at": at + 60.0, "ends_at": at + 120.0},
                    {"id": "pt", "type": "service", "starts_at": at + 600.0, "ends_at": at + 4000.0}]}]),
                "items" => json!([{"id": "1", "type": "song", "title": "One", "song_id": "5", "arrangement_id": "6"}]),
                "live" => {
                    if let Some((follower, newer)) = a.pressed.take() {
                        follower.apply_live("7", newer, None);
                    }
                    a.live.clone()
                }
                "arrangement" => json!({"name": "Default", "chord_chart": "G"}),
                "arrangement_files" | "item_files" => json!([]),
                _ => Value::Null,
            })
        })
    }

    fn rate(&self) -> Rate {
        Rate::default()
    }

    fn download<'a>(&'a self, _url: &'a str, _limit: u64) -> BoxFuture<'a, Result<Download, PcError>> {
        Box::pin(async { Err(PcError::new(Kind::Http, "no files here")) })
    }
}

struct Store(Mutex<HashMap<String, Value>>);

impl SettingsStore for Store {
    fn read(&self, key: &str) -> Option<Value> {
        self.0.lock().unwrap().get(key).cloned()
    }
    fn save(&self, _key: &str, _changes: &Value) -> Result<(), relay_core::AppError> {
        Ok(())
    }
    fn replace(&self, key: &str, value: &Value) -> Result<(), relay_core::AppError> {
        self.0.lock().unwrap().insert(key.to_owned(), value.clone());
        Ok(())
    }
    fn add_secret(&self, _key: &str, _field: &str) {}
}

struct Open;

impl Authorizer for Open {
    fn require<'a>(&'a self, _r: &'a Parts, _permission: &'static str) -> BoxFuture<'a, Result<(), Response>> {
        Box::pin(async { Ok(()) })
    }
}

fn rig() -> (PlanningCenter, Arc<World>, Host, Arc<Follower>) {
    let store = Arc::new(Store(Mutex::new(HashMap::new())));
    let saved = json!({"app_id": "id", "secret": "s", "service_types": ["7"], "rundown": {"screen": true}});
    store.replace("planning_center", &relay_module_planning_center::settings::clean_stored(&saved)).unwrap();
    let host = Host::new(Shutdown::new()).with_store(store);
    let world = Arc::new(World(Mutex::new(Account::default())));
    let w = Arc::clone(&world);
    let maker: MakeClient = Arc::new(move |_| Some(Arc::clone(&w) as Arc<dyn Services>));
    host.set_authorizer(Arc::new(Open));
    let module = PlanningCenter::with_client(maker);
    module.attach(&host);
    let follower = Arc::clone(&module.ctx().unwrap().follower);
    (module, world, host, follower)
}

#[tokio::test]
async fn a_plan_list_that_cannot_be_read_is_asked_for_again_only_after_the_wait() {
    let (_m, world, _host, follower) = rig();
    world.fail(&["plans"]);
    let start = now();
    for n in 0..20 {
        follower.tick(start + f64::from(n) * 0.5).await;
    }
    assert_eq!(world.asked("plans"), 1);
    follower.tick(start + 30.0).await;
    assert_eq!(world.asked("plans"), 2);
}

#[tokio::test]
async fn a_name_that_was_not_read_is_asked_for_again() {
    let (_m, world, _host, follower) = rig();
    world.fail(&["types"]);
    let start = now();
    follower.tick(start).await;
    assert_eq!(follower.label("7"), "Service type 7");
    world.fail(&[]);
    follower.tick(start + 1.0).await;
    assert_eq!(world.asked("types"), 1, "not at once");
    follower.tick(start + 30.0).await;
    assert_eq!(follower.label("7"), "Sunday");
}

#[tokio::test]
async fn a_good_live_poll_does_not_hide_a_plan_that_cannot_be_read() {
    let (_m, world, _host, follower) = rig();
    let start = now();
    follower.tick(start).await;
    world.fail(&["plans"]);
    follower.tick(start + 400.0).await;
    let track = follower.track("7").unwrap();
    assert!(world.asked("live") >= 2);
    assert!(track.error.is_some() && !track.reachable);
}

#[tokio::test]
async fn a_poll_sent_before_a_button_press_is_dropped() {
    let (_m, world, _host, follower) = rig();
    let start = now();
    follower.tick(start).await;
    let item = |id: &str| json!({"current": {"item": id, "plan_time": "pt", "live_start_at": 1.0, "id": id}});
    {
        let mut a = world.0.lock().unwrap();
        a.live = item("old");
        a.pressed = Some((Arc::clone(&follower), item("new")));
    }
    follower.tick(start + 400.0).await;
    assert_eq!(follower.track("7").unwrap().live.unwrap()["current"]["item"], "new");
}

#[test]
fn an_item_left_out_of_the_service_time_does_not_count_as_behind() {
    let items = [
        json!({"id": "a", "position": "during", "sequence": 1, "length": 300, "times": [{"plan_time": "pt", "exclude": true}]}),
        json!({"id": "b", "position": "during", "sequence": 2, "length": 300}),
    ];
    let live = json!({"current": {"item": "b", "plan_time": "pt", "live_start_at": 1000.0}});
    let plan_doc = json!({"times": [{"id": "pt", "live_starts_at": 1000.0}]});
    let out = plan::timers(Some(&plan_doc), &items, Some(&live), 1010.0, None);
    assert_eq!(out["service_over_s"], 0.0);
}

#[tokio::test]
async fn the_next_service_countdown_does_not_count_to_a_rehearsal() {
    let (m, _world, host, follower) = rig();
    m.start(host.clone(), Value::Null).await.unwrap();
    let start = now();
    follower.tick(start).await;
    let cap = host.using::<PlanCap>(PLAN).unwrap();
    assert!((cap.starts_at)().unwrap() > start + 500.0);
    m.stop().await;
}

#[tokio::test]
async fn phones_asking_for_one_sheet_together_ask_planning_center_once() {
    let (m, world, _host, follower) = rig();
    follower.tick(now()).await;
    let ask = || m.routes().oneshot(Request::get("/api/crew/planning-center/chart").body(Body::empty()).unwrap());
    let (a, b, c) = tokio::join!(ask(), ask(), ask());
    for r in [a, b, c] {
        assert_eq!(r.unwrap().status(), 200);
    }
    assert_eq!((world.asked("arrangement"), world.asked("arrangement_files"), world.asked("item_files")), (1, 1, 1));
}

#[tokio::test]
async fn switching_the_module_off_ends_the_service_and_rundown_streams() {
    let (m, _world, host, follower) = rig();
    m.start(host, Value::Null).await.unwrap();
    follower.tick(now()).await;
    let query = BTreeMap::from([("type".to_owned(), "7".to_owned())]);
    let mut service = m.stream("service", &query, &HeaderMap::new()).unwrap().into_body();
    let mut rundown = m.stream("rundown", &query, &HeaderMap::new()).unwrap().into_body();
    service.frame().await.unwrap().unwrap();
    rundown.frame().await.unwrap().unwrap();
    m.stop().await;
    let ended = async {
        while service.frame().await.is_some() {}
        while rundown.frame().await.is_some() {}
    };
    tokio::time::timeout(std::time::Duration::from_secs(5), ended).await.unwrap();
}
