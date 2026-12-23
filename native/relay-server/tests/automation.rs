//! The automation engine (#933) running real rules from a real config.json against actions offered on the host.

use std::sync::Arc;
use std::time::Duration;

use relay_core::automation;
use relay_core::caps::TagActionFn;
use relay_core::commands::{self, Arg, Command, Risk};
use relay_core::{Host, Shutdown};
use relay_server::automation::Engine;
use serde_json::{json, Value};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver};

struct Rig {
    engine: Arc<Engine>,
    host: Host,
    ran: UnboundedReceiver<String>,
    shutdown: Shutdown,
    dir: std::path::PathBuf,
}

impl Drop for Rig {
    fn drop(&mut self) {
        self.shutdown.trigger();
        std::fs::remove_dir_all(&self.dir).ok();
    }
}

fn rule(id: &str, on: &str, actions: Value) -> Value {
    json!({"id": id, "name": id, "enabled": true, "trigger": {"kind": on, "value": ""}, "when": {}, "actions": actions, "cooldown_s": 1})
}

/// An engine over `automation`, with a `test.say` action that reports its value and a `test.emit` that reports the event it names.
fn rig(name: &str, settings: Value) -> Rig {
    let dir = std::env::temp_dir().join(format!("relay-automation-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a folder");
    let config = dir.join("config.json");
    std::fs::write(&config, json!({"automation": settings}).to_string()).expect("a config");
    let shutdown = Shutdown::default();
    let host = Host::new(shutdown.clone());
    let (tx, ran) = unbounded_channel();
    for (id, emits) in [("test.say", false), ("test.emit", true)] {
        let (tx, told) = (tx.clone(), host.clone());
        let run: Box<TagActionFn> = Box::new(move |value| {
            let (tx, host) = (tx.clone(), told.clone());
            Box::pin(async move {
                let value = value.unwrap_or_default();
                if emits {
                    automation::event(&host, &value, "");
                }
                tx.send(value.clone()).ok();
                Ok(value)
            })
        });
        commands::offer(&host, "test", id, Command::call("Test", "A test action.", "admin.open", Risk::Safe, run).arg(Arg::text("value", "Value")));
    }
    let engine = Engine::start(host.clone(), Arc::new(relay_config::Settings::new(&config)), None, false, shutdown.clone());
    Rig { engine, host, ran, shutdown, dir }
}

async fn next(ran: &mut UnboundedReceiver<String>) -> String {
    tokio::time::timeout(Duration::from_secs(5), ran.recv()).await.expect("an action ran in time").expect("the channel is open")
}

#[tokio::test]
async fn rules_run_their_actions_in_the_order_listed() {
    let mut r = rig("order", json!({"rules": [
        rule("one", "test.go", json!([{"action": "test.say", "value": "a"}, {"action": "test.say", "value": "b"}])),
        rule("two", "test.go", json!([{"action": "test.say", "value": "c"}])),
    ]}));
    automation::event(&r.host, "test.go", "x");
    assert_eq!([next(&mut r.ran).await, next(&mut r.ran).await, next(&mut r.ran).await], ["a", "b", "c"]);
}

#[tokio::test]
async fn rehearsal_shows_what_would_happen_and_runs_only_the_rules_marked_to() {
    let mut live = rule("live", "test.go", json!([{"action": "test.say", "value": "live"}]));
    live["rehearsal_live"] = json!(true);
    let mut r = rig("rehearsal", json!({"rehearsal": true, "rules": [rule("dry", "test.go", json!([{"action": "test.say", "value": "dry"}])), live]}));
    automation::event(&r.host, "test.go", "");
    assert_eq!(next(&mut r.ran).await, "live");
    let previews: Vec<Value> = r.engine.history().into_iter().filter(|e| e["outcome"] == "preview").collect();
    assert_eq!(previews.len(), 1);
    assert_eq!((previews[0]["rule"].as_str(), previews[0]["detail"].as_str()), (Some("dry"), Some("Would: Test (dry).")));
    // The dry rule's value was never sent: the next thing the action reports is the live rule's again, if anything.
    assert!(r.ran.try_recv().is_err());
}

#[tokio::test]
async fn rules_that_set_each_other_off_are_stopped() {
    let emit = |next: &str| json!([{"action": "test.emit", "value": next}]);
    let mut r = rig("loop", json!({"rules": [
        rule("a", "test.a", emit("test.b")),
        rule("b", "test.b", emit("test.c")),
        rule("c", "test.c", emit("test.a")),
        rule("d", "test.a", emit("test.a")),
        rule("end", "test.end", json!([{"action": "test.say", "value": "end"}])),
    ]}));
    automation::event(&r.host, "test.a", "");
    // a and d answer the first event, then b, then c. What c sets off is three rules deep, so it runs nothing.
    let mut ran = Vec::new();
    for _ in 0..4 {
        ran.push(next(&mut r.ran).await);
    }
    ran.sort_unstable();
    assert_eq!(ran, ["test.a", "test.a", "test.b", "test.c"]);
    // Events are handled in turn, so once this one has run, the ones before it have been decided.
    automation::event(&r.host, "test.end", "");
    assert_eq!(next(&mut r.ran).await, "end");
    let stopped: Vec<Value> = r.engine.history().into_iter().filter(|e| e["detail"].as_str().is_some_and(|d| d.contains("setting each other off"))).collect();
    assert_eq!(stopped.iter().map(|e| e["rule"].as_str().unwrap_or("")).collect::<std::collections::BTreeSet<_>>(), ["a", "d"].into());
}

#[tokio::test]
async fn a_stream_that_cannot_be_seen_is_not_off_air() {
    use relay_core::caps::{StreamBoard, StreamEntry, StreamsCap, STREAMS};
    let say = |id: &str, on: &str| rule(id, on, json!([{"action": "test.say", "value": id}]));
    let mut r = rig("air", json!({"rules": [say("off", "air.off")]}));
    let status = Arc::new(relay_server::status::StreamStatus::new());
    let entry = |on_air| StreamEntry { label: "OBS".into(), on_air, health: "ok".into(), live_since: None, viewers: None, detail: String::new() };
    let board = relay_server::modcaps::StreamBoardForModules(Arc::clone(&status));
    board.publish("obs", entry(Some(true))).expect("published");
    r.host.provide("test", STREAMS, Arc::new(StreamsCap(Arc::new(relay_server::modcaps::StreamBoardForModules(Arc::clone(&status))))));
    // Long enough for two ticks each time.
    assert!(tokio::time::timeout(Duration::from_millis(2200), r.ran.recv()).await.is_err());
    board.publish("obs", entry(None)).expect("published");
    assert!(tokio::time::timeout(Duration::from_millis(2200), r.ran.recv()).await.is_err(), "unknown fires nothing");
    board.publish("obs", entry(Some(false))).expect("published");
    assert_eq!(next(&mut r.ran).await, "off");
}

fn plan_now() -> Arc<relay_core::caps::PlanCap> {
    Arc::new(relay_core::caps::PlanCap {
        service_types: Box::new(Vec::new),
        offered: Box::new(Vec::new),
        label: Box::new(String::new),
        starts_at: Box::new(|| None),
        times: Box::new(|_, _| vec![std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0))]),
        people: Box::new(Vec::new),
        teams: Box::new(Vec::new),
        zone: Box::new(String::new),
    })
}

#[tokio::test]
async fn a_schedule_of_service_times_fires_nothing_when_the_plan_first_answers() {
    let say = |id: &str, on: &str| rule(id, on, json!([{"action": "test.say", "value": id}]));
    let rules = json!({"rules": [say("open", "schedule.opened"), say("shut", "schedule.closed")]});
    let settings = |enabled: bool| json!({"automation": rules, "schedules": [{"id": "s1", "name": "Service", "enabled": enabled, "plan_times": true, "plan_before": 30, "plan_after": 120, "windows": []}]});
    let mut r = rig("planned", rules.clone());
    std::fs::write(r.dir.join("config.json"), settings(true).to_string()).expect("a config");
    // Two ticks with no plan to ask, then two with one that says the service is on.
    assert!(tokio::time::timeout(Duration::from_millis(2200), r.ran.recv()).await.is_err());
    r.host.provide("test", relay_core::caps::PLAN, plan_now());
    assert!(tokio::time::timeout(Duration::from_millis(2200), r.ran.recv()).await.is_err(), "learning the times is not opening");
    // It was open all the same: switching it off closes it.
    std::fs::write(r.dir.join("config.json"), settings(false).to_string()).expect("a config");
    assert_eq!(next(&mut r.ran).await, "shut");
}
