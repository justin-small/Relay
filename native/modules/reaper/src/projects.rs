//! Service project folders (#711): one REAPER project per scheduled service, made by the Relay Helper on the computer that
//! runs REAPER. Relay names it from the schedule's start and name; the helper owns the folder, the template and the paths.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use relay_core::caps::{HelpersCap, ScheduleWindowsCap, HELPERS, SCHEDULE_WINDOWS};
use relay_core::schedules::{local_of_utc, Window};
use relay_core::Host;
use serde_json::{json, Value};

/// How often the coming services' projects are made while the operator has that on.
pub const EVERY: Duration = Duration::from_mins(10);
pub const DAYS_MAX: i64 = 31;
const DAYS: i64 = 7;
/// The most services listed or made at once.
const MAX_SERVICES: usize = 60;
const NAME_CHARS: usize = 80;
const DAY: i64 = 86_400;

pub const NO_HELPER: &str = "No Relay Helper with a REAPER project folder is connected. Start relay-helper on the REAPER computer.";
pub const NO_SERVICE: &str = "That service is no longer in the schedules.";

pub fn clean(raw: &Value) -> Value {
    json!({
        "auto": raw["auto"].as_bool().unwrap_or(false),
        "days": raw["days"].as_i64().unwrap_or(DAYS).clamp(1, DAYS_MAX),
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Service {
    pub start: i64,
    /// The folder and project name: `2026-12-13 1030 Sunday`.
    pub name: String,
    pub schedule: String,
}

/// The name a window's project has, in the Relay zone. Characters no file system takes become spaces.
pub fn project_name(w: &Window) -> String {
    let (date, minute) = local_of_utc(w.start.div_euclid(60), &w.tz);
    let label: String = w.names.join(" + ").chars().map(|c| if c.is_control() || r#"/\:*?"<>|"#.contains(c) { ' ' } else { c }).collect();
    let name = format!("{:04}-{:02}-{:02} {:02}{:02} {label}", date.y, date.m, date.d, minute / 60, minute % 60);
    let name: String = relay_core::text::squeeze(&name).chars().take(NAME_CHARS).collect();
    name.trim_end_matches(['.', ' ']).to_owned()
}

fn now() -> i64 {
    i64::try_from(SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())).unwrap_or(i64::MAX)
}

/// The services on now or starting within `days`.
pub fn coming(host: &Host, days: i64) -> Vec<Service> {
    let Some(windows) = host.using::<ScheduleWindowsCap>(SCHEDULE_WINDOWS) else { return Vec::new() };
    let now = now();
    (windows.0)(now, now + days.clamp(1, DAYS_MAX) * DAY)
        .iter()
        .take(MAX_SERVICES)
        .map(|w| Service { start: w.start, name: project_name(w), schedule: w.names.join(" + ") })
        .collect()
}

/// The connected helper that makes projects, by name.
pub fn helper(host: &Host) -> Option<String> {
    host.using::<HelpersCap>(HELPERS)?.0.find("reaper", "create")
}

async fn call(host: &Host, op: &str, args: Value) -> Result<Value, String> {
    let helpers = host.using::<HelpersCap>(HELPERS).filter(|h| h.0.find("reaper", op).is_some()).ok_or_else(|| NO_HELPER.to_owned())?;
    helpers.0.call("reaper", op, args).await.map_err(|e| e.0)
}

/// The project names that exist on the REAPER computer.
pub async fn made(host: &Host) -> Result<Vec<String>, String> {
    let out = call(host, "list", json!({})).await?;
    Ok(out["projects"].as_array().into_iter().flatten().filter_map(|n| n.as_str().map(str::to_owned)).collect())
}

/// Make one service's project: `{"created", "exists", "name"}`.
pub async fn create(host: &Host, days: i64, start: i64, replace: bool) -> Result<Value, String> {
    let service = coming(host, days).into_iter().find(|s| s.start == start).ok_or_else(|| NO_SERVICE.to_owned())?;
    let out = call(host, "create", json!({"name": service.name, "replace": replace})).await?;
    Ok(json!({"created": out["created"] == true, "exists": out["exists"] == true, "name": service.name}))
}

pub async fn open(host: &Host, days: i64, start: i64) -> Result<String, String> {
    let service = coming(host, days).into_iter().find(|s| s.start == start).ok_or_else(|| NO_SERVICE.to_owned())?;
    call(host, "open", json!({"name": service.name})).await?;
    Ok(service.name)
}

/// Make every coming service's project that is not there, never replacing one: how many were new.
pub async fn sync(host: &Host, days: i64) -> Result<usize, String> {
    let mut new = 0;
    for service in coming(host, days) {
        let out = call(host, "create", json!({"name": service.name, "replace": false})).await?;
        new += usize::from(out["created"] == true);
    }
    Ok(new)
}
