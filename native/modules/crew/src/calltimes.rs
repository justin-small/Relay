//! Scheduled call-time notifications (`calltimes.py`, #229): a Planning Center team is notified at a set time with the admin's own words. A rule is either
//! "N minutes before each service time of today's plan" or "a weekday at a clock time" in Planning Center's time zone. It never fires late: the minute after
//! its time is the only chance, and each rule fires once per occasion (a plan time, or a date).
//!
//! A rule aimed at a named schedule pages `minutes` before each window of that schedule (in Relay's zone), including the windows a plan's service times add
//! (`plan_times`, `plan_before` minutes ahead of each service); the call may fall the day before the window.

use relay_core::caps::{Directory, LinkTrack};
use relay_core::timewin;
use serde_json::{json, Value};
use sqlx::{Row, SqlitePool};

use crate::notifications::{self, serving_for};
use crate::plan;
use crate::refs::{clean_pick, flags};
use crate::store::{Invalid, Result};

pub const GRACE_S: f64 = 60.0;
pub const MAX_RULES: i64 = 50;
pub const TEAM_MAX: usize = 80;
pub const MAX_BEFORE_MIN: i64 = 24 * 60;

type Dir<'a> = Option<&'a dyn Directory>;

/// The service starts in `[from, to)`, epoch seconds each (`PlanCap::times`); `None` while Planning Center is off.
pub type PlanTimes<'a> = Option<&'a (dyn Fn(i64, i64) -> Vec<i64> + Send + Sync)>;

/// A rule from the admin page, checked.
pub fn clean(dir: Dir<'_>, raw: &Value, schedules: &Value) -> Result<Value> {
    clean_change(dir, raw, schedules, None)
}

/// As [`clean`], for a rule being changed. `keep` is a named schedule accepted even when it is gone: the one the rule already has, while it is being
/// turned off.
pub fn clean_change(dir: Dir<'_>, raw: &Value, schedules: &Value, keep: Option<&str>) -> Result<Value> {
    let raw = if raw.is_object() { raw } else { &Value::Null };
    let (reference, team) = clean_pick(dir, &raw["team_ref"], &raw["team"], &["team"], TEAM_MAX, "team to page", true)?;
    let mut out = json!({"team": team, "team_ref": reference, "message": notifications::clean_message(&raw["message"])?, "enabled": raw["enabled"] != Value::Bool(false),
                         "minutes": null, "weekday": null, "clock": null, "schedule_ref": ""});
    let kind = raw["kind"].as_str().unwrap_or("");
    match kind {
        "before" => {
            let m = raw["minutes"].as_i64().filter(|m| !raw["minutes"].is_boolean() && (0..=MAX_BEFORE_MIN).contains(m));
            let Some(m) = m else { return Err(Invalid::new(&format!("Minutes before the service is a whole number from 0 to {MAX_BEFORE_MIN}."))) };
            out["minutes"] = json!(m);
            let named = match &raw["schedule_ref"] {
                Value::Null => String::new(),
                Value::String(s) => s.trim().to_owned(),
                other => other.to_string(),
            };
            if !named.is_empty() && keep != Some(named.as_str()) && relay_core::schedules::find(schedules, &named).is_none() {
                return Err(Invalid::new("Choose one of the named schedules."));
            }
            out["schedule_ref"] = json!(named);
        }
        "fixed" => {
            let day = raw["weekday"].as_i64().filter(|d| !raw["weekday"].is_boolean() && (0..=6).contains(d));
            let Some(day) = day else { return Err(Invalid::new("Choose a day of the week.")) };
            let clock = raw["clock"].as_str().filter(|c| timewin::is_clock(c));
            let Some(clock) = clock else { return Err(Invalid::new("Give the time as HH:MM, for example 08:00.")) };
            out["weekday"] = json!(day);
            out["clock"] = json!(clock);
        }
        _ => return Err(Invalid::new("Choose before the service, or a day and time.")),
    }
    out["kind"] = json!(kind);
    Ok(out)
}

/// The call-time rules aimed at named schedule `named`, for the Schedules page's "used by".
pub async fn schedule_users(pool: &SqlitePool, named: &str) -> Vec<Value> {
    let rows = sqlx::query("select team, minutes from crew_calltimes where schedule_ref = ? order by lower(team), id").bind(named).fetch_all(pool).await.unwrap_or_default();
    rows.iter().map(|r| json!({"where": "Crew", "what": format!("Call time for {}, {} min before", r.get::<String, _>("team"), r.get::<Option<i64>, _>("minutes").map_or_else(|| "None".to_owned(), |m| m.to_string()))})).collect()
}

pub async fn list_rules(pool: &SqlitePool, dir: Dir<'_>, schedules: &Value) -> Result<Vec<Value>> {
    let rows = sqlx::query(
        "select c.id, c.team, c.team_ref, c.kind, c.minutes, c.weekday, c.clock, c.message, c.enabled, c.schedule_ref, \
         (select r.fired_at from crew_calltime_runs r where r.rule_id = c.id order by r.fired_at desc limit 1) as last_at, \
         (select cast(strftime('%s', r.fired_at) as integer) from crew_calltime_runs r where r.rule_id = c.id order by r.fired_at desc limit 1) as last_ts, \
         (select r.people from crew_calltime_runs r where r.rule_id = c.id order by r.fired_at desc limit 1) as last_people \
         from crew_calltimes c order by lower(c.team), c.id",
    )
    .fetch_all(pool)
    .await?;
    Ok(rows
        .iter()
        .map(|r| {
            let schedule_ref: String = r.get("schedule_ref");
            let f = flags(dir, &r.get::<String, _>("team_ref"), &r.get::<String, _>("team"));
            let named = if schedule_ref.is_empty() { None } else { relay_core::schedules::find(schedules, &schedule_ref) };
            let schedule_name = match named {
                Some(s) => s["name"].as_str().unwrap_or("").to_owned(),
                None if schedule_ref.is_empty() => String::new(),
                None => "(deleted)".to_owned(),
            };
            json!({"id": r.get::<i64, _>("id"), "team": f.name, "team_ref": r.get::<String, _>("team_ref"), "kind": r.get::<String, _>("kind"),
                   "minutes": r.get::<Option<i64>, _>("minutes"), "weekday": r.get::<Option<i64>, _>("weekday"), "clock": r.get::<Option<String>, _>("clock"),
                   "message": r.get::<String, _>("message"), "enabled": r.get::<i64, _>("enabled") != 0, "schedule_ref": schedule_ref,
                   "last_at": r.get::<Option<String>, _>("last_at"), "last_ts": r.get::<Option<i64>, _>("last_ts"), "last_people": r.get::<Option<i64>, _>("last_people"),
                   "missing": f.missing, "unmatched": f.unmatched, "schedule_name": schedule_name})
        })
        .collect())
}

/// Create a rule, or replace one. Returns its id.
pub async fn save(pool: &SqlitePool, rule: &Value, rule_id: Option<i64>) -> Result<i64> {
    let s = |k: &str| rule[k].as_str().unwrap_or("").to_owned();
    let (minutes, weekday, clock) = (rule["minutes"].as_i64(), rule["weekday"].as_i64(), rule["clock"].as_str().map(str::to_owned));
    let enabled = i64::from(rule["enabled"].as_bool().unwrap_or(true));
    match rule_id {
        None => {
            let n: i64 = sqlx::query_scalar("select count(*) from crew_calltimes").fetch_one(pool).await?;
            if n >= MAX_RULES {
                return Err(Invalid::new(&format!("At most {MAX_RULES} call times.")));
            }
            Ok(sqlx::query_scalar(
                "insert into crew_calltimes (team, team_ref, kind, minutes, weekday, clock, message, enabled, schedule_ref, created_at) \
                 values (?, ?, ?, ?, ?, ?, ?, ?, ?, strftime('%Y-%m-%dT%H:%M:%SZ', 'now')) returning id",
            )
            .bind(s("team"))
            .bind(s("team_ref"))
            .bind(s("kind"))
            .bind(minutes)
            .bind(weekday)
            .bind(clock)
            .bind(s("message"))
            .bind(enabled)
            .bind(s("schedule_ref"))
            .fetch_one(pool)
            .await?)
        }
        Some(id) => {
            let n = sqlx::query(
                "update crew_calltimes set team = ?, team_ref = ?, kind = ?, minutes = ?, weekday = ?, clock = ?, message = ?, enabled = ?, schedule_ref = ? where id = ?",
            )
            .bind(s("team"))
            .bind(s("team_ref"))
            .bind(s("kind"))
            .bind(minutes)
            .bind(weekday)
            .bind(clock)
            .bind(s("message"))
            .bind(enabled)
            .bind(s("schedule_ref"))
            .bind(id)
            .execute(pool)
            .await?
            .rows_affected();
            if n == 0 {
                return Err(Invalid::with(404, "No such call time."));
            }
            Ok(id)
        }
    }
}

pub async fn delete(pool: &SqlitePool, rule_id: i64) -> Result<()> {
    if sqlx::query("delete from crew_calltimes where id = ?").bind(rule_id).execute(pool).await?.rows_affected() == 0 {
        return Err(Invalid::with(404, "No such call time."));
    }
    Ok(())
}

// --------------------------------------------------------------------------------------------------- when a rule is due
/// One moment a rule is aimed at today: the key it is claimed under, the epoch second to fire at and the plan time it is for.
#[derive(Clone, Debug, PartialEq)]
pub struct Occasion {
    pub key: String,
    pub at: f64,
    pub time_id: Option<String>,
}

fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// The moments this rule is aimed at today (`occasions`), `zone` being the plan's. A rule on a named schedule has none here.
pub fn occasions(rule: &Value, tracks: &[LinkTrack], now: f64, zone: &str) -> Vec<Occasion> {
    occasions_on(rule, tracks, now, zone, &Value::Null, relay_core::schedules::DEFAULT_TIMEZONE, None)
}

/// As [`occasions`], with the named schedules and Relay's own zone, which a rule aimed at a schedule needs.
pub fn occasions_on(rule: &Value, tracks: &[LinkTrack], now: f64, zone: &str, schedules: &Value, relay_zone: &str, plan: PlanTimes<'_>) -> Vec<Occasion> {
    let (reference, team) = (rule["team_ref"].as_str().unwrap_or(""), rule["team"].as_str().unwrap_or(""));
    if serving_for(tracks, reference, team, None).is_empty() {
        return Vec::new(); // nobody on that team is serving today
    }
    let kind = rule["kind"].as_str().unwrap_or("");
    if kind == "before" {
        if let Some(named) = rule["schedule_ref"].as_str().filter(|s| !s.is_empty()) {
            return schedule_occasions(rule, named, schedules, now, relay_zone, plan);
        }
        let minutes = rule["minutes"].as_i64().unwrap_or(0) as f64;
        let mut out = Vec::new();
        for t in tracks {
            let plan = t.plan.clone().unwrap_or(Value::Null);
            for pt in t.times.iter().chain(plan["times"].as_array().filter(|_| t.times.is_empty()).into_iter().flatten()) {
                if pt["type"] == "service" {
                    if let Some(start) = pt["starts_at"].as_f64() {
                        out.push(Occasion { key: format!("{}:{}", text(&plan["id"]), text(&pt["id"])), at: start - minutes * 60.0, time_id: Some(text(&pt["id"])) });
                    }
                }
            }
        }
        return out;
    }
    let tz = jiff::tz::TimeZone::get(zone).unwrap_or(jiff::tz::TimeZone::UTC);
    let stamp = jiff::Timestamp::from_nanosecond((now * 1e9) as i128).unwrap_or(jiff::Timestamp::UNIX_EPOCH);
    let date = stamp.to_zoned(tz.clone()).date();
    if i64::from(date.weekday().to_sunday_zero_offset()) != rule["weekday"].as_i64().unwrap_or(-1) {
        return Vec::new(); // Sunday = 0
    }
    let mins = timewin::minutes(rule["clock"].as_str().unwrap_or("00:00"));
    let Ok(at) = date.at((mins / 60) as i8, (mins % 60) as i8, 0, 0).to_zoned(tz) else { return Vec::new() };
    vec![Occasion { key: date.to_string(), at: at.timestamp().as_nanosecond() as f64 / 1e9, time_id: None }]
}

/// Each window of the rule's named schedule that starts today or tomorrow (Relay's zone), `minutes` before it. A schedule that is gone or off has none, so its call
/// times go quiet rather than fire at the wrong time.
fn schedule_occasions(rule: &Value, named: &str, schedules: &Value, now: f64, relay_zone: &str, plan: PlanTimes<'_>) -> Vec<Occasion> {
    use relay_core::schedules::{find, local_of_utc, localize};
    let Some(sched) = find(schedules, named).filter(|s| s["enabled"] != false) else { return Vec::new() };
    let zone = relay_core::schedules::clean_zone(relay_zone);
    let (today, _) = local_of_utc((now / 60.0).floor() as i64, zone);
    let minutes = rule["minutes"].as_i64().unwrap_or(0) as f64;
    // Tomorrow too: a call time may fall the evening before the window it is for (`minutes` is a day at most).
    let (day_from, day_to) = (localize(today, 0, zone), localize(today.plus(2), 0, zone));
    let mut out = Vec::new();
    for w in sched["windows"].as_array().into_iter().flatten() {
        let Some(start) = timewin::clean_clock(&w["start_time"], false) else { continue };
        let (first, last) = (w["start_date"].as_str().and_then(timewin::Date::parse), w["end_date"].as_str().and_then(timewin::Date::parse));
        for day in [today, today.plus(1)] {
            let falls = if w["repeat"] == "once" {
                first == Some(day)
            } else {
                let days: Vec<i64> = w["days"].as_array().map_or_default(|a| a.iter().filter_map(Value::as_i64).collect());
                days.contains(&day.weekday()) && first.is_none_or(|f| day >= f) && last.is_none_or(|l| day <= l)
            };
            let at = localize(day, timewin::minutes(&start), zone);
            if falls && (day_from..day_to).contains(&at) {
                out.push(Occasion { key: format!("{named}:{}", timewin::iso(at * 60)), at: at as f64 * 60.0 - minutes * 60.0, time_id: None });
            }
        }
    }
    if let (Some(times), true) = (plan, sched["plan_times"] == true) {
        let (before, after) = (sched["plan_before"].as_i64().unwrap_or(30) * 60, sched["plan_after"].as_i64().unwrap_or(120) * 60);
        let (from, to) = (day_from * 60, day_to * 60);
        for at in times(from - after, to + before) {
            let start = at - before;
            if (from..to).contains(&start) {
                out.push(Occasion { key: format!("{named}:{}", timewin::iso(start)), at: start as f64 - minutes * 60.0, time_id: None });
            }
        }
    }
    out
}

/// The next call time for this person (booth-off screen, #234): the soonest enabled rule for a team they serve on today whose moment has not passed.
/// `{"ts", "team"}`, or `None`.
pub fn next_for(rules: &[Value], person: Option<&str>, tracks: &[LinkTrack], now: f64, schedules: &Value, relay_zone: &str, plan: PlanTimes<'_>) -> Option<Value> {
    let zone = tracks.first().map(|t| t.zone.as_str()).filter(|z| !z.is_empty())?;
    let mine = plan::held(person, tracks);
    let mut best: Option<(f64, String)> = None;
    for rule in rules {
        let (reference, team) = (rule["team_ref"].as_str().unwrap_or(""), rule["team"].as_str().unwrap_or(""));
        if rule["enabled"] != true || !mine.iter().any(|m| plan::holds(m, reference, team)) {
            continue;
        }
        let named = rule["schedule_ref"].as_str().is_some_and(|s| !s.is_empty());
        let day = |at: f64| relay_core::schedules::local_of_utc((at / 60.0).floor() as i64, relay_core::schedules::clean_zone(relay_zone)).0;
        // A named schedule also gives tomorrow's windows: only a call that falls today belongs on today's screen.
        for o in occasions_on(rule, tracks, now, zone, schedules, relay_zone, plan).into_iter().filter(|o| !named || day(o.at) == day(now)) {
            let serves = serving_for(tracks, reference, team, o.time_id.as_deref()).iter().any(|r| Some(r["person"].as_str().unwrap_or("")) == person);
            if serves && o.at >= now && best.as_ref().is_none_or(|b| o.at < b.0) {
                best = Some((o.at, team.to_owned()));
            }
        }
    }
    best.map(|(ts, team)| json!({"ts": ts, "team": team}))
}

/// Claim this occasion and store its notifications, all or nothing, so a failure never looks like a rule that was sent to nobody. A team past
/// [`MAX_RECIPIENTS`](notifications::MAX_RECIPIENTS) gets several. Returns how many people, or `None` when the occasion had already fired.
async fn fire(pool: &SqlitePool, rule: i64, key: &str, message: &Value, ids: &[i64], now: f64) -> Result<Option<usize>> {
    let mut tx = relay_core::db::write(pool).await?;
    let claimed = sqlx::query("insert into crew_calltime_runs (rule_id, occasion, fired_at) values (?, ?, strftime('%Y-%m-%dT%H:%M:%SZ', ?, 'unixepoch')) on conflict do nothing")
        .bind(rule)
        .bind(key)
        .bind(now)
        .execute(&mut *tx)
        .await?
        .rows_affected();
    if claimed == 0 {
        return Ok(None);
    }
    let mut note = None;
    for group in ids.chunks(notifications::MAX_RECIPIENTS) {
        note = Some(notifications::create_in(&mut tx, message, None, group, now).await?);
    }
    sqlx::query("update crew_calltime_runs set notification_id = ?, people = ? where rule_id = ? and occasion = ?")
        .bind(note)
        .bind(ids.len() as i64)
        .bind(rule)
        .bind(key)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Some(ids.len()))
}

/// Notify every rule whose moment is this minute. Returns how many notifications were sent. Never late, once per occasion.
pub async fn run(pool: &SqlitePool, dir: Dir<'_>, schedules: &Value, relay_zone: &str, tracks: &[LinkTrack], now: f64, plan: PlanTimes<'_>) -> Result<Vec<(i64, String, usize)>> {
    let Some(zone) = tracks.first().map(|t| t.zone.clone()).filter(|z| !z.is_empty()) else { return Ok(Vec::new()) };
    let mut sent = Vec::new();
    for rule in list_rules(pool, dir, schedules).await? {
        if rule["enabled"] != true {
            continue;
        }
        let rid = rule["id"].as_i64().unwrap_or(0);
        for o in occasions_on(&rule, tracks, now, &zone, schedules, relay_zone, plan) {
            if !(o.at <= now && now < o.at + GRACE_S) {
                continue; // early, or the minute has passed: never late
            }
            let team = json!([{"ref": rule["team_ref"], "name": rule["team"]}]);
            let (ids, _) = notifications::resolve(pool, &json!([]), &team, tracks, o.time_id.as_deref()).await?;
            match fire(pool, rid, &o.key, &rule["message"], &ids, now).await {
                Ok(Some(people)) => sent.push((rid, rule["team"].as_str().unwrap_or("").to_owned(), people)),
                Ok(None) => {} // already fired for this occasion
                // Nothing was claimed, so the next look within the minute tries again; the other rules still run.
                Err(e) => tracing::warn!("crew: call time {rid} could not be stored: {}", e.text),
            }
        }
    }
    Ok(sent)
}
