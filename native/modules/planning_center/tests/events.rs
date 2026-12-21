#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! What Planning Center announces and hears (#666): `plan.changed` when the followed plans change, the offered service feeds when one is
//! followed or dropped (the panels' pickers), and a rename in the directory rewriting the names saved in the rundown.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use relay_core::caps::{Described, DirItem, Directory, DirectoryCap, CUE_HEARD, DIRECTORY,DIRECTORY_CHANGED, OFFERED_CHANGED, PLAN_CHANGED, PlanItemLeftCap, PLAN_ITEM_LEFT};
use relay_core::{Host, Module, SettingsStore, Shutdown};
use relay_module_planning_center::client::Services;
use relay_module_planning_center::follower::{MakeClient, Track};
use relay_module_planning_center::PlanningCenter;
use serde_json::{json, Value};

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

fn rig(saved: &Value) -> (PlanningCenter, Host, Arc<Store>) {
    let store = Arc::new(Store(Mutex::new(HashMap::new())));
    store.replace("planning_center", &relay_module_planning_center::settings::clean_stored(saved)).unwrap();
    let host = Host::new(Shutdown::new()).with_store(std::sync::Arc::clone(&store) as _);
    // No client: nothing is fetched, the follower is driven by hand.
    let maker: MakeClient = Arc::new(|_| None::<Arc<dyn Services>>);
    let module = PlanningCenter::with_client(maker);
    module.attach(&host);
    (module, host, store)
}

fn counter(host: &Host, topic: &str) -> Arc<AtomicUsize> {
    let n = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&n);
    host.listen("test", topic, Arc::new(move |_| {
        seen.fetch_add(1, Ordering::SeqCst);
    }));
    n
}

#[tokio::test]
async fn a_changed_plan_is_announced_once_and_a_followed_type_reaches_the_pickers() {
    let (module, host, _store) = rig(&json!({"app_id": "id", "secret": "s", "service_types": ["77"]}));
    let (plans, offered) = (counter(&host, PLAN_CHANGED), counter(&host, OFFERED_CHANGED));
    let follower = Arc::clone(&module.ctx().unwrap().follower);
    follower.put_track(Track::new("77"));
    follower.put_name("77", "Sunday");
    follower.apply_live("77", json!({"current": {}}), Some(1.0));
    assert_eq!(plans.load(Ordering::SeqCst), 1, "the followed plans changed: plan.changed was announced");
    assert_eq!(offered.load(Ordering::SeqCst), 1, "a followed service type now shows on the panels");
    follower.apply_live("77", json!({"current": {}}), Some(2.0));
    assert_eq!((plans.load(Ordering::SeqCst), offered.load(Ordering::SeqCst)), (1, 1), "nothing changed, nothing announced");
}

/// A directory that lists one position under whatever name it is given.
struct Names(Mutex<String>);

impl Directory for Names {
    fn positions(&self) -> Vec<DirItem> {
        Vec::new()
    }
    fn describe(&self, reference: &str, saved: &str) -> Described {
        if reference == "position:pco:1/2" {
            return Described { name: self.0.lock().unwrap().clone(), missing: false, unmatched: false };
        }
        Described { name: saved.to_owned(), missing: false, unmatched: reference.is_empty() && !saved.is_empty() }
    }
    fn knows(&self, reference: &str) -> bool {
        reference == "position:pco:1/2"
    }
}

#[tokio::test]
async fn a_rename_in_planning_center_rewrites_the_saved_names_while_the_module_is_on() {
    let saved = json!({"rundown": {"leader_position_ref": "position:pco:1/2", "leader_position": "Worship Leader"}});
    let (module, host, store) = rig(&saved);
    let names = Arc::new(Names(Mutex::new("Worship Leader".to_owned())));
    host.provide("core", DIRECTORY, Arc::new(DirectoryCap(std::sync::Arc::clone(&names) as _)));
    let leader = || store.read("planning_center").unwrap()["rundown"]["leader_position"].as_str().unwrap().to_owned();
    module.start(host.clone(), json!({})).await.unwrap();

    *names.0.lock().unwrap() = "Vocal Lead".to_owned();
    host.announce(DIRECTORY_CHANGED, "other");
    tokio::time::sleep(Duration::from_millis(100)).await; // allow-sleep: shows another provider's rename changes nothing
    assert_eq!(leader(), "Worship Leader", "a rename in another provider is not ours");

    host.announce(DIRECTORY_CHANGED, "pco");
    for _ in 0..50 {
        if leader() == "Vocal Lead" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(leader(), "Vocal Lead", "the saved name follows the rename");
    assert_eq!(store.read("planning_center").unwrap()["rundown"]["leader_position_ref"], "position:pco:1/2", "and the ref stays");

    module.stop().await;
    *names.0.lock().unwrap() = "Soloist".to_owned();
    host.announce(DIRECTORY_CHANGED, "pco");
    tokio::time::sleep(Duration::from_millis(100)).await; // allow-sleep: shows a module that is off hears nothing
    assert_eq!(leader(), "Vocal Lead", "switched off, it hears nothing");
}

#[tokio::test]
async fn the_picked_cue_is_flagged_on_the_rundown_for_a_minute() {
    let (module, host, _store) = rig(&json!({"rundown": {"cue": "heard:one"}}));
    module.start(host.clone(), json!({})).await.unwrap();
    let follower = Arc::clone(&module.ctx().unwrap().follower);
    let say = |id: &str| host.announce(CUE_HEARD, &json!({"id": id, "name": "Stand by", "where": "Production", "at": 1000.0}).to_string());

    say("heard:other");
    assert_eq!(follower.flagged(1000.0), Value::Null, "a cue nobody picked is not shown");
    host.announce(CUE_HEARD, "not json");
    say("heard:one");
    assert_eq!(follower.flagged(1059.0), json!({"name": "Stand by", "where": "Production", "at": 1000.0}));
    assert_eq!(follower.flagged(1060.0), Value::Null, "and it goes after a minute");
    module.stop().await;
}

/// A track whose second item has been LIVE for a minute of its five.
fn live_track(st: &str, item: &str, title: &str) -> Track {
    let started = relay_module_planning_center::follower::now() - 60.0;
    let mut track = Track::new(st);
    track.plan = Some(json!({"id": "700", "title": "Sunday", "times": []}));
    track.items = vec![json!({"id": item, "title": title, "length": 300, "sequence": 1, "position": "during"})];
    track.live = Some(json!({"current": {"id": "x", "item": item, "plan_time": "t", "live_start_at": started, "live_end_at": null}, "next": null, "controller": null}));
    track
}

#[tokio::test]
async fn the_time_left_of_the_live_item_is_offered_while_the_module_is_on() {
    let (module, host, _store) = rig(&json!({"service_types": ["7", "8"]}));
    module.start(host.clone(), json!({})).await.unwrap();
    let follower = Arc::clone(&module.ctx().unwrap().follower);
    let ask = |st: &str| host.using::<PlanItemLeftCap>(PLAN_ITEM_LEFT).and_then(|c| (c.0)(st));
    follower.put_track(Track::new("7"));
    assert!(ask("").is_none(), "nothing is LIVE");
    follower.put_track(live_track("8", "i8", "Message"));
    let found = ask("").expect("the first followed type with an item running");
    assert_eq!((found.id.as_str(), found.title.as_str()), ("i8", "Message"));
    assert!(found.left_s > 230.0 && found.left_s <= 240.0, "{}", found.left_s);
    assert!(ask("7").is_none(), "a panel on the other service type is not given this one's");
    assert_eq!(ask("8").map(|i| i.id), Some("i8".to_owned()));
    module.stop().await;
    assert!(ask("").is_none(), "switched off, nothing is offered");
}

const NORTH: &str = "building:relay:00000000000000aa";
const SOUTH: &str = "building:relay:00000000000000bb";

#[test]
fn a_building_follows_its_own_service_types_or_the_whole_churchs() {
    use relay_module_planning_center::settings::{clean_stored, followed, types_in};
    let st = clean_stored(&json!({"service_types": ["7"], "building_types": {(SOUTH): ["8", "8", "x"], (NORTH): [], "nonsense": ["9"]}}));
    assert_eq!(st["building_types"], json!({(SOUTH): ["8"]}), "only real buildings and ids, one with none dropped");
    assert_eq!(followed(&st), ["7", "8"]);
    assert_eq!((types_in(&st, SOUTH), types_in(&st, NORTH), types_in(&st, "")), (vec!["8".to_owned()], vec!["7".to_owned()], followed(&st)));
}

#[tokio::test]
async fn each_buildings_rundown_is_its_own_plan() {
    let (module, host, _store) = rig(&json!({"service_types": ["7"], "building_types": {(SOUTH): ["8"]}, "rundown": {"screen": true}}));
    let follower = Arc::clone(&module.ctx().unwrap().follower);
    for (st, title) in [("7", "Main"), ("8", "South")] {
        let mut track = live_track(st, "i", title);
        track.plan = Some(json!({"id": st, "title": title, "times": []}));
        follower.put_track(track);
    }
    for (building, service_type) in [(SOUTH, "8"), (NORTH, "7")] {
        let query = std::collections::BTreeMap::from([("building".to_owned(), building.to_owned())]);
        let res = module.stream("rundown", &query, &axum::http::HeaderMap::new()).expect("rundown stream");
        let frame = http_body_util::BodyExt::frame(&mut res.into_body()).await.unwrap().unwrap();
        let msg: Value = serde_json::from_str(String::from_utf8_lossy(frame.data_ref().unwrap()).trim().strip_prefix("data: ").unwrap()).unwrap();
        assert_eq!(msg["service_type"], service_type, "{building}: {msg}");
    }
    module.start(host.clone(), json!({})).await.unwrap();
    let title = |who: &str| host.using::<PlanItemLeftCap>(PLAN_ITEM_LEFT).and_then(|c| (c.0)(who)).map(|i| i.title);
    for (building, want) in [(SOUTH, "South"), (NORTH, "Main")] {
        assert_eq!(title(building).as_deref(), Some(want), "the speaker timer of {building}");
    }
    module.stop().await;
}
