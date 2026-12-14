#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! Service project folders (#711): names from the schedules, what Relay asks the helper to do, and that a scheduled run
//! never asks to replace.

use std::sync::{Arc, Mutex};

use relay_core::caps::{HelperError, HelperSeen, Helpers,HelpersCap, ScheduleWindowsCap, HELPERS, SCHEDULE_WINDOWS};
use relay_core::future::BoxFuture;
use relay_core::schedules::Window;
use relay_core::{Host, Shutdown};
use relay_module_reaper::projects;
use relay_module_reaper::settings::clean_settings;
use serde_json::{json, Value};

#[derive(Default)]
struct Helper {
    calls: Mutex<Vec<(String, Value)>>,
}

impl Helpers for Helper {
    fn find(&self, cap: &str, _op: &str) -> Option<String> {
        (cap == "reaper").then(|| "Record PC".to_owned())
    }
    fn paired(&self) -> usize {
        1
    }
    fn list(&self, _cap: &str, _op: &str) -> Vec<HelperSeen> {
        Vec::new()
    }
    fn call_on<'a>(&'a self, _id: &'a str, cap: &'a str, op: &'a str, args: Value) -> BoxFuture<'a, Result<Value, HelperError>> {
        self.call(cap, op, args)
    }
    fn call<'a>(&'a self, _cap: &'a str, op: &'a str, args: Value) -> BoxFuture<'a, Result<Value, HelperError>> {
        self.calls.lock().unwrap().push((op.to_owned(), args));
        Box::pin(async { Ok(json!({"created": true, "exists": false})) })
    }
}

fn window(start: i64, name: &str) -> Window {
    Window { start, stop: start + 3600, names: vec![name.to_owned()], ids: vec!["1".to_owned()], tz: "America/New_York".to_owned() }
}

#[test]
fn a_name_is_the_day_time_and_schedule_and_is_one_folder() {
    let start = 1_797_157_800; // 2026-12-13 10:30 UTC
    assert_eq!(projects::project_name(&window(start, "Sunday: AM/PM ..")), "2026-12-13 0530 Sunday AM PM", "in the Relay zone");
    assert!(projects::project_name(&window(start, &"x".repeat(200))).chars().count() <= 80);
}

#[test]
fn the_projects_block_is_kept_only_once_saved() {
    assert_eq!(clean_settings(&json!({})), json!({"machines": []}));
    assert_eq!(clean_settings(&json!({"projects": {"auto": true, "days": 99}}))["projects"], json!({"auto": true, "days": 31}));
}

#[tokio::test]
async fn asks_the_helper_by_name_only_and_a_scheduled_run_never_replaces() {
    let host = Host::new(Shutdown::new());
    let now = i64::try_from(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs()).unwrap();
    let windows = vec![window(now + 3600, "Sunday"), window(now + 7200, "Evening")];
    host.provide("core", SCHEDULE_WINDOWS, Arc::new(ScheduleWindowsCap(Box::new(move |_, _| windows.clone()))));
    assert_eq!(projects::sync(&host, 7).await, Err(projects::NO_HELPER.to_owned()), "no helper is said");

    let helper = Arc::new(Helper::default());
    host.provide("core", HELPERS, Arc::new(HelpersCap(Arc::clone(&helper) as _)));
    assert_eq!(projects::sync(&host, 7).await, Ok(2));
    assert!(helper.calls.lock().unwrap().iter().all(|(op, a)| op == "create" && a["replace"] == false && a.as_object().unwrap().len() == 2));
    assert_eq!(projects::create(&host, 7, now + 1, false).await, Err(projects::NO_SERVICE.to_owned()));
    assert_eq!(projects::create(&host, 7, now + 3600, true).await.unwrap()["created"], json!(true));
    assert_eq!(helper.calls.lock().unwrap().last().unwrap().1["replace"], json!(true));
}
