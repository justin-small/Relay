//! Crew check-in (`checkin.py`, #231): who is on the church network, and whether a position is inside the geofence. The position is only compared
//! with the church's and then dropped.

use std::collections::BTreeMap;
use std::net::IpAddr;

use relay_core::caps::LinkTrack;
use serde_json::{json, Value};
use sqlx::{Row, SqlitePool};

use crate::calltimes::{occasions_on, PlanTimes};
use crate::plan::{active_members, holds};

/// A phone that cannot place itself this closely does not count.
pub const MAX_ACCURACY_M: f64 = 150.0;

/// Metres between two points (haversine, earth radius 6371000).
pub fn distance_m(lat1: f64, lon1: f64, lat2: f64, lon2: f64) -> f64 {
    let (p1, p2) = (lat1.to_radians(), lat2.to_radians());
    let a = ((p2 - p1) / 2.0).sin().powi(2) + p1.cos() * p2.cos() * ((lon2 - lon1).to_radians() / 2.0).sin().powi(2);
    6_371_000.0 * 2.0 * a.sqrt().asin()
}

fn private(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => v.is_private() || v.is_link_local(),
        IpAddr::V6(v) => (v.segments()[0] & 0xfe00) == 0xfc00 || (v.segments()[0] & 0xffc0) == 0xfe80,
    }
}

/// True for a private LAN address. Loopback is not: it is a proxy or this machine, not a phone on the Wi-Fi.
pub fn is_lan(host: &str) -> bool {
    let Ok(ip) = host.trim_start_matches('[').trim_end_matches(']').parse::<IpAddr>() else { return false };
    let ip = match ip {
        IpAddr::V6(v) => v.to_ipv4_mapped().map_or(IpAddr::V6(v), IpAddr::V4),
        v4 @ IpAddr::V4(_) => v4,
    };
    private(ip) && !ip.is_loopback() && !ip.is_unspecified()
}

fn finite(v: &Value) -> Option<f64> {
    v.as_f64().filter(|n| n.is_finite() && v.is_number())
}

/// Whether the position (`lat`, `lon`, `accuracy` as sent) is inside the fence (`{"lat", "lon", "radius_m"}`).
pub fn inside(fence: &Value, lat: &Value, lon: &Value, accuracy: &Value) -> bool {
    if fence.is_null() || fence.as_object().is_some_and(serde_json::Map::is_empty) {
        return false;
    }
    let (Some(lat), Some(lon), Some(acc)) = (finite(lat), finite(lon), finite(accuracy)) else { return false };
    if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) || !(0.0..=MAX_ACCURACY_M).contains(&acc) {
        return false;
    }
    let (flat, flon, r) = (fence["lat"].as_f64().unwrap_or(0.0), fence["lon"].as_f64().unwrap_or(0.0), fence["radius_m"].as_f64().unwrap_or(0.0));
    distance_m(flat, flon, lat, lon) <= r
}

/// Which plan an arrival is for (`plan_key`): the followed plans' ids joined, or with none the day, in the plan's zone (else this computer's).
pub fn plan_key(tracks: &[relay_core::caps::LinkTrack], now: f64) -> String {
    let mut ids: Vec<String> = tracks
        .iter()
        .filter_map(|t| t.plan.as_ref())
        .map(|p| match &p["id"] {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        })
        .collect();
    if ids.is_empty() {
        let zone = tracks
            .first()
            .map(|t| t.zone.as_str())
            .filter(|z| !z.is_empty())
            .and_then(|z| jiff::tz::TimeZone::get(z).ok())
            .unwrap_or_else(jiff::tz::TimeZone::system);
        let at = jiff::Timestamp::from_nanosecond((now * 1e9) as i128).unwrap_or(jiff::Timestamp::UNIX_EPOCH);
        return format!("day:{}", at.to_zoned(zone).date());
    }
    ids.sort();
    ids.join("|")
}

/// The date of epoch second `at` in Relay's zone.
fn day_of(at: f64, relay_zone: &str) -> relay_core::timewin::Date {
    relay_core::schedules::local_of_utc((at / 60.0).floor() as i64, relay_core::schedules::clean_zone(relay_zone)).0
}

/// The earliest call time today across the rules for this person's teams; `None` when no rule applies.
fn call_time(held: &[&Value], rules: &[Value], plan: &Plan<'_>, now: f64, zone: &str) -> Option<f64> {
    rules
        .iter()
        .filter(|r| r["enabled"] == true)
        .filter(|r| held.iter().any(|m| holds(m, r["team_ref"].as_str().unwrap_or(""), r["team"].as_str().unwrap_or(""))))
        .flat_map(|r| {
            // A rule on a named schedule also looks at tomorrow's windows, so tonight's page goes out: that call time is tomorrow's, not today's.
            let lead = if r["schedule_ref"].as_str().is_some_and(|s| !s.is_empty()) { r["minutes"].as_i64().unwrap_or(0) as f64 * 60.0 } else { 0.0 };
            let today = day_of(now, plan.relay_zone);
            occasions_on(r, plan.tracks, now, zone, plan.schedules, plan.relay_zone, plan.times).into_iter().filter(move |o| lead == 0.0 || day_of(o.at + lead, plan.relay_zone) == today)
        })
        .map(|o| o.at)
        .reduce(f64::min)
}

/// What the board is worked out against: today's followed plans, and the named schedules a call time may be aimed at.
pub struct Plan<'a> {
    pub tracks: &'a [LinkTrack],
    pub schedules: &'a Value,
    pub relay_zone: &'a str,
    pub times: PlanTimes<'a>,
}

/// Everyone on today's plan against their call time (`checkin.board`): arrived, arrived late, overdue or waiting. Arrivals older than
/// [`ARRIVAL_KEPT_S`](crate::store::ARRIVAL_KEPT_S) are forgotten.
pub async fn board(pool: &SqlitePool, rules: &[Value], plan: &Plan<'_>, now: f64) -> crate::store::Result<Value> {
    let key = plan_key(plan.tracks, now);
    crate::store::forget_old_arrivals(pool, now).await?;
    let arrivals: BTreeMap<i64, (i64, String)> = sqlx::query("select user_id, cast(strftime('%s', arrived_at) as integer) as ts, method from crew_arrivals where plan_id = ?")
        .bind(&key)
        .fetch_all(pool)
        .await?
        .iter()
        .map(|r| (r.get("user_id"), (r.get("ts"), r.get("method"))))
        .collect();
    let links: BTreeMap<String, i64> = sqlx::query("select external_id, user_id from person_links where provider = 'pco'").fetch_all(pool).await?.iter().map(|r| (r.get("external_id"), r.get("user_id"))).collect();
    let names: BTreeMap<i64, String> = sqlx::query("select id, name from users").fetch_all(pool).await?.iter().map(|r| (r.get("id"), r.get("name"))).collect();
    // Each person once, in the order the plan first names them.
    let mut people: Vec<(&str, Vec<&Value>)> = Vec::new();
    for member in active_members(plan.tracks, None) {
        let id = member["person"].as_str().unwrap_or("");
        match people.iter_mut().find(|(p, _)| *p == id) {
            Some((_, held)) => held.push(member),
            None => people.push((id, vec![member])),
        }
    }
    let zone = plan.tracks.first().map_or("", |t| t.zone.as_str());
    let mut rows: Vec<(Option<f64>, String, Value)> = Vec::new();
    for (person, held) in people {
        let user = links.get(person).copied();
        let call = if zone.is_empty() { None } else { call_time(&held, rules, plan, now, zone) };
        let arrived = user.and_then(|u| arrivals.get(&u));
        let state = match (user, arrived) {
            (None, _) => "no_account",
            (Some(_), Some((ts, _))) if call.is_some_and(|c| *ts as f64 > c) => "late_arrival",
            (Some(_), Some(_)) => "arrived",
            (Some(_), None) if call.is_some_and(|c| now > c) => "overdue",
            (Some(_), None) => "waiting",
        };
        let name = user.and_then(|u| names.get(&u)).filter(|n| !n.is_empty()).cloned().unwrap_or_else(|| held[0]["name"].as_str().unwrap_or("").to_owned());
        let mut teams: Vec<&str> = held.iter().filter_map(|m| m["team"].as_str()).collect();
        teams.sort_unstable();
        teams.dedup();
        let row = json!({"user_id": user, "name": name, "teams": teams, "call_ts": call, "arrived_ts": arrived.map(|a| a.0), "method": arrived.map_or("", |a| a.1.as_str()), "state": state});
        rows.push((call, name.to_lowercase(), row));
    }
    // Those with a call time first, soonest first, then by name.
    rows.sort_by(|a, b| a.0.is_none().cmp(&b.0.is_none()).then(a.0.unwrap_or(0.0).total_cmp(&b.0.unwrap_or(0.0))).then_with(|| a.1.cmp(&b.1)));
    let people: Vec<Value> = rows.into_iter().map(|r| r.2).collect();
    let arrived = people.iter().filter(|p| !p["arrived_ts"].is_null()).count();
    let total = people.iter().filter(|p| p["state"] != "no_account").count();
    Ok(json!({"plan": key, "people": people, "arrived": arrived, "total": total}))
}
