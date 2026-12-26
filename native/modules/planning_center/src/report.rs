//! The service timing report (#816): planned against actual length, item by item, for each service time that was run in LIVE.
//!
//! Nothing extra is asked of Planning Center: the followed plan's items already carry their LIVE start and end. They are written down each
//! time the follower sees a change, so the record stands once the plan is no longer today's. Only titles and times are kept, never people.

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use axum::extract::{RawQuery, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqlitePool};

use crate::follower::{Follower, Track};
use crate::plan::{self, f, s};
use crate::routes::Ctx;

/// The service times kept: a church with four a week keeps about two years.
pub const SERVICES_MAX: i64 = 400;
/// Items kept of one service time.
pub const ITEMS_MAX: usize = 200;
/// Characters kept of a title.
const TITLE_MAX: usize = 200;
/// Past occurrences of one item listed.
const ROWS_MAX: i64 = 200;

const MIGRATIONS: [(&str, &str); 1] = [("0001_timing", include_str!("../../../../app/modules/planning_center/migrations/0001_timing.sql"))];

/// One service time as it is written down.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Service {
    pub plan_id: String,
    pub plan_time: String,
    pub title: String,
    pub starts_at: i64,
    pub items: Vec<Item>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub title: String,
    pub kind: String,
    pub planned_s: i64,
    pub started_at: Option<i64>,
    pub actual_s: Option<i64>,
    /// `timed`, `skipped` (never started although a later item was) or `not timed`.
    pub status: &'static str,
}

/// Whole seconds of a time Planning Center gave; `None` for a missing one.
#[allow(clippy::cast_possible_truncation, reason = "epoch seconds are far inside i64")]
fn seconds(v: &Value, key: &str) -> Option<i64> {
    f(v, key).filter(|x| *x > 0.0).map(|x| x.round() as i64)
}

/// The service times of the followed plan that LIVE has run at least one item of.
pub fn collect(track: &Track) -> Vec<Service> {
    let Some(plan) = &track.plan else { return Vec::new() };
    let mut sorted: Vec<&Value> = track.items.iter().filter(|i| i["type"] != "header").collect();
    sorted.sort_by_key(|i| plan::i(i, "sequence"));
    let mut out = Vec::new();
    for time in plan::service_times(plan) {
        let plan_time = s(&time, "id");
        let mut items: Vec<Item> = Vec::new();
        for item in &sorted {
            let held = item["times"].as_array().into_iter().flatten().find(|t| t["plan_time"] == plan_time.as_str());
            if held.is_some_and(|t| t["exclude"] == true) {
                continue;
            }
            let started_at = held.and_then(|t| seconds(t, "live_start_at"));
            let ended = held.and_then(|t| seconds(t, "live_end_at"));
            let actual_s = started_at.zip(ended).and_then(|(a, b)| b.checked_sub(a)).filter(|d| *d >= 0);
            items.push(Item {
                title: s(item, "title").chars().take(TITLE_MAX).collect(),
                kind: s(item, "type"),
                planned_s: plan::i(item, "length"),
                started_at,
                actual_s,
                status: if actual_s.is_some() { "timed" } else { "not timed" },
            });
            if items.len() >= ITEMS_MAX {
                break;
            }
        }
        let Some(last) = items.iter().rposition(|i| i.started_at.is_some()) else { continue };
        for item in items.iter_mut().take(last).filter(|i| i.started_at.is_none()) {
            item.status = "skipped";
        }
        let title = [s(plan, "title"), s(plan, "series_title"), s(plan, "dates")].into_iter().find(|t| !t.is_empty()).unwrap_or_default();
        out.push(Service { plan_id: s(plan, "id"), plan_time, title: title.chars().take(TITLE_MAX).collect(), starts_at: seconds(&time, "starts_at").unwrap_or(0), items });
    }
    out
}

/// The database the report is kept in, once the module has started.
#[derive(Default)]
pub struct Report {
    pool: Mutex<Option<SqlitePool>>,
    /// What was last written for each followed type, so an unchanged plan is not written again.
    written: Mutex<BTreeMap<String, Vec<Service>>>,
    /// Told when the follower changes; the module's task writes the record then.
    pub changed: tokio::sync::Notify,
}

impl Report {
    /// Apply the migrations that have not run and keep the report in `pool`.
    pub async fn open(&self, pool: SqlitePool) -> Result<(), sqlx::Error> {
        let mut tx = relay_core::db::write(&pool).await?;
        sqlx::query("create table if not exists schema_migrations (namespace text not null, version text not null, applied_at text not null default (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')), primary key (namespace, version))")
            .execute(&mut *tx)
            .await?;
        let done: Vec<String> = sqlx::query_scalar("select version from schema_migrations where namespace = 'planning_center'").fetch_all(&mut *tx).await?;
        for (version, sql) in MIGRATIONS {
            if done.iter().any(|d| d == version) {
                continue;
            }
            sqlx::raw_sql(sql).execute(&mut *tx).await?;
            sqlx::query("insert into schema_migrations (namespace, version) values ('planning_center', ?)").bind(version).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        *self.pool.lock().unwrap_or_else(PoisonError::into_inner) = Some(pool);
        self.written.lock().unwrap_or_else(PoisonError::into_inner).clear();
        Ok(())
    }

    fn pool(&self) -> Option<SqlitePool> {
        self.pool.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Write down what LIVE has run of the followed plans.
    pub async fn record(&self, follower: &Follower) {
        let Some(pool) = self.pool() else { return };
        for track in follower.tracks() {
            let services = collect(&track);
            if services.is_empty() || self.written.lock().unwrap_or_else(PoisonError::into_inner).get(&track.st) == Some(&services) {
                continue;
            }
            match save(&pool, &track.st, &follower.label(&track.st), &services).await {
                Ok(()) => {
                    self.written.lock().unwrap_or_else(PoisonError::into_inner).insert(track.st, services);
                }
                Err(e) => tracing::warn!("Planning Center: the service timing was not saved: {e}"),
            }
        }
    }
}

async fn save(pool: &SqlitePool, st: &str, name: &str, services: &[Service]) -> Result<(), sqlx::Error> {
    let mut tx = relay_core::db::write(pool).await?;
    for service in services {
        let id: i64 = sqlx::query_scalar(
            "insert into pc_services (service_type, service_name, plan_id, plan_time, plan_title, starts_at) values (?, ?, ?, ?, ?, ?) \
             on conflict (plan_id, plan_time) do update set service_name = excluded.service_name, plan_title = excluded.plan_title, \
             starts_at = excluded.starts_at, updated_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now') returning id",
        )
        .bind(st)
        .bind(name)
        .bind(&service.plan_id)
        .bind(&service.plan_time)
        .bind(&service.title)
        .bind(relay_core::timewin::iso(service.starts_at))
        .fetch_one(&mut *tx)
        .await?;
        sqlx::query("delete from pc_service_items where service_id = ?").bind(id).execute(&mut *tx).await?;
        for (seq, item) in (0_i64..).zip(&service.items) {
            sqlx::query("insert into pc_service_items (service_id, seq, title, title_key, kind, planned_s, actual_start_at, actual_s, status) values (?, ?, ?, ?, ?, ?, ?, ?, ?)")
                .bind(id)
                .bind(seq)
                .bind(&item.title)
                .bind(relay_core::text::fold(&item.title))
                .bind(&item.kind)
                .bind(item.planned_s)
                .bind(item.started_at.map(relay_core::timewin::iso))
                .bind(item.actual_s)
                .bind(item.status)
                .execute(&mut *tx)
                .await?;
        }
    }
    sqlx::query("delete from pc_services where id not in (select id from pc_services order by starts_at desc, id desc limit ?)").bind(SERVICES_MAX).execute(&mut *tx).await?;
    sqlx::query("delete from pc_service_items where service_id not in (select id from pc_services)").execute(&mut *tx).await?;
    tx.commit().await
}

// ------------------------------------------------------------------------------------------------------------------------ reading it

fn text(r: &SqliteRow, key: &str) -> String {
    r.try_get::<Option<String>, _>(key).ok().flatten().unwrap_or_default()
}

fn number(r: &SqliteRow, key: &str) -> Option<i64> {
    r.try_get::<Option<i64>, _>(key).ok().flatten()
}

fn item_json(r: &SqliteRow) -> Value {
    let (planned, actual) = (number(r, "planned_s").unwrap_or(0), number(r, "actual_s"));
    json!({"title": text(r, "title"), "type": text(r, "kind"), "planned_s": planned, "actual_s": actual,
           "difference_s": actual.map(|a| a.saturating_sub(planned)), "started_at": text(r, "actual_start_at"), "status": text(r, "status")})
}

/// Every service kept, newest first, with the totals of its timed items, and the titles that can be compared across them.
async fn overview(pool: &SqlitePool) -> Result<Value, sqlx::Error> {
    let services = sqlx::query(
        "select s.id, s.service_name, s.plan_title, s.starts_at, count(i.seq) as items, count(i.actual_s) as timed, \
         sum(case when i.actual_s is not null then i.planned_s end) as planned_s, sum(i.actual_s) as actual_s \
         from pc_services s left join pc_service_items i on i.service_id = s.id group by s.id order by s.starts_at desc, s.id desc",
    )
    .fetch_all(pool)
    .await?;
    let titles = sqlx::query("select title_key, max(title) as title, count(*) as n from pc_service_items where title_key <> '' group by title_key having n > 1 order by title_key limit 500")
        .fetch_all(pool)
        .await?;
    Ok(json!({
        "services": services.iter().map(|r| json!({"id": number(r, "id"), "service_type": text(r, "service_name"), "title": text(r, "plan_title"),
            "starts_at": text(r, "starts_at"), "items": number(r, "items"), "timed": number(r, "timed"),
            "planned_s": number(r, "planned_s"), "actual_s": number(r, "actual_s")})).collect::<Vec<_>>(),
        "titles": titles.iter().map(|r| json!({"key": text(r, "title_key"), "title": text(r, "title")})).collect::<Vec<_>>(),
    }))
}

async fn one_service(pool: &SqlitePool, id: i64) -> Result<Value, sqlx::Error> {
    let items = sqlx::query("select title, kind, planned_s, actual_start_at, actual_s, status from pc_service_items where service_id = ? order by seq").bind(id).fetch_all(pool).await?;
    Ok(json!({"items": items.iter().map(item_json).collect::<Vec<_>>()}))
}

/// One item, by its title, in each service it was part of.
async fn across(pool: &SqlitePool, title: &str) -> Result<Value, sqlx::Error> {
    let rows = sqlx::query(
        "select s.service_name, s.plan_title, s.starts_at, i.title, i.kind, i.planned_s, i.actual_start_at, i.actual_s, i.status \
         from pc_service_items i join pc_services s on s.id = i.service_id where i.title_key = ? order by s.starts_at desc, i.seq limit ?",
    )
    .bind(relay_core::text::fold(title))
    .bind(ROWS_MAX)
    .fetch_all(pool)
    .await?;
    Ok(json!({"rows": rows.iter().map(|r| {
        let mut out = item_json(r);
        out["service_type"] = json!(text(r, "service_name"));
        out["plan"] = json!(text(r, "plan_title"));
        out["starts_at"] = json!(text(r, "starts_at"));
        out
    }).collect::<Vec<_>>()}))
}

/// A CSV field: quoted, and never one a spreadsheet would run as a formula.
pub fn csv_field(value: &str) -> String {
    let guard = if value.starts_with(['=', '+', '-', '@', '\t', '\r']) { "'" } else { "" };
    format!("\"{guard}{}\"", value.replace('"', "\"\""))
}

async fn csv_text(pool: &SqlitePool, zone: &plan::Zone, service: Option<i64>) -> Result<String, sqlx::Error> {
    let rows = sqlx::query(
        "select s.service_name, s.plan_title, s.starts_at, i.title, i.kind, i.planned_s, i.actual_start_at, i.actual_s, i.status \
         from pc_service_items i join pc_services s on s.id = i.service_id where ?1 is null or s.id = ?1 order by s.starts_at desc, s.id, i.seq",
    )
    .bind(service)
    .fetch_all(pool)
    .await?;
    let at = |iso: &str| plan::parse_time(&json!(iso));
    let mut out = String::from("Service type,Plan,Date,Service time,Item,Type,Planned seconds,Actual start,Actual seconds,Difference seconds,Status\r\n");
    for r in &rows {
        let starts = at(&text(r, "starts_at"));
        let (planned, actual) = (number(r, "planned_s").unwrap_or(0), number(r, "actual_s"));
        let fields = [
            csv_field(&text(r, "service_name")),
            csv_field(&text(r, "plan_title")),
            starts.map_or_default(|t| plan::iso_day(zone.day_of(t))),
            starts.map_or_default(|t| zone.clock(t)),
            csv_field(&text(r, "title")),
            csv_field(&text(r, "kind")),
            planned.to_string(),
            at(&text(r, "actual_start_at")).map_or_default(|t| zone.clock(t)),
            actual.map_or_default(|a| a.to_string()),
            actual.map_or_default(|a| a.saturating_sub(planned).to_string()),
            csv_field(&text(r, "status")),
        ];
        out.push_str(&fields.join(","));
        out.push_str("\r\n");
    }
    Ok(out)
}

fn query(raw: Option<String>, name: &str) -> Option<String> {
    url::form_urlencoded::parse(raw.unwrap_or_default().as_bytes()).find(|(k, _)| k == name).map(|(_, v)| v.into_owned())
}

fn unavailable() -> Response {
    (StatusCode::SERVICE_UNAVAILABLE, Json(json!({"detail": "The timing report is not available right now."}))).into_response()
}

/// Every service; with `service=<id>` its items, with `item=<title>` that item across services.
pub async fn list(State(c): State<Ctx>, RawQuery(raw): RawQuery) -> Response {
    let Some(pool) = c.report.pool() else { return unavailable() };
    let got = if let Some(id) = query(raw.clone(), "service") {
        one_service(&pool, id.parse().unwrap_or(0)).await
    } else if let Some(title) = query(raw, "item") {
        across(&pool, &title).await
    } else {
        overview(&pool).await
    };
    match got {
        Ok(v) => Json(v).into_response(),
        Err(e) => {
            tracing::warn!("Planning Center: the service timing was not read: {e}");
            unavailable()
        }
    }
}

/// The report as CSV: one service with `service=<id>`, else all of them.
pub async fn csv(State(c): State<Ctx>, RawQuery(raw): RawQuery) -> Response {
    let Some(pool) = c.report.pool() else { return unavailable() };
    let service = query(raw, "service").map(|id| id.parse().unwrap_or(0));
    match csv_text(&pool, &c.follower.zone(), service).await {
        Ok(body) => {
            let mut out = body.into_response();
            out.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("text/csv; charset=utf-8"));
            out.headers_mut().insert(header::CONTENT_DISPOSITION, HeaderValue::from_static("attachment; filename=\"service-timing.csv\""));
            out
        }
        Err(e) => {
            tracing::warn!("Planning Center: the service timing was not read: {e}");
            unavailable()
        }
    }
}
