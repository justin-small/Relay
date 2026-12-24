//! Internet health history (`history.py`, #358): a row a minute for 48 hours, folded into 5-minute rows kept for 30 days, in `relay.db`, in the tables Python's
//! migration made (`unifi_wan_1m`, `unifi_wan_5m`).
//!
//! Each minute holds what the console reports (throughput, latency, drops, availability) and Relay's own probe: a TCP connection to the gateway and to an
//! outside target, timed, three tries a minute. A failed connection counts as a lost probe. TCP rather than ICMP because ICMP needs privileges Relay does not
//! run with on every computer.

use std::time::{Duration, Instant};

use relay_core::Net;
use serde_json::{json, Map, Value};
use sqlx::{Row, SqlitePool};

use crate::controller::TRAFFIC;

pub const COLUMNS: [&str; 9] = ["down_bps", "up_bps", "latency_ms", "drops", "availability", "gw_ms", "gw_loss", "ext_ms", "ext_loss"];
pub const KEEP_1M_S: f64 = 48.0 * 3600.0;
pub const KEEP_5M_S: f64 = 30.0 * 86400.0;
pub const PROBE_PORT: u16 = 443;
pub const PROBE_TRIES: u32 = 3;
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(2);

const SERIES: &str = "select ts, down_bps, up_bps, latency_ms, drops, availability, gw_ms, gw_loss, ext_ms, ext_loss from unifi_wan_5m where ts >= ? union all select ts, down_bps, up_bps, latency_ms, drops, availability, gw_ms, gw_loss, ext_ms, ext_loss from unifi_wan_1m where ts >= ? order by ts";

/// The table Python's migration made, applied the first time the module starts under the namespace `unifi` (the same rows `db.migrate` writes).
const MIGRATIONS: [(&str, &str); 1] = [("0001_wan", include_str!("../../../../app/modules/unifi/migrations/0001_wan.sql"))];

pub async fn migrate(pool: &SqlitePool) -> Result<(), sqlx::Error> {
    sqlx::query("create table if not exists schema_migrations (namespace text not null, version text not null, applied_at text not null default (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')), primary key (namespace, version))")
        .execute(pool)
        .await?;
    // The write lock at the start: a transaction that reads and then writes is refused with "database is locked" at once.
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let done: Vec<String> = sqlx::query_scalar("select version from schema_migrations where namespace = 'unifi'").fetch_all(&mut *tx).await?;
    for (version, sql) in MIGRATIONS {
        if done.iter().any(|d| d == version) {
            continue;
        }
        sqlx::raw_sql(sql).execute(&mut *tx).await?;
        sqlx::query("insert into schema_migrations (namespace, version) values ('unifi', ?)").bind(version).execute(&mut *tx).await?;
    }
    tx.commit().await
}

/// `(average connect time in ms, percent lost)` for `tries` TCP connections.
pub async fn probe(net: &Net, host: &str, port: u16, tries: u32) -> (Option<f64>, f64) {
    let (mut times, mut lost) = (Vec::new(), 0u32);
    for _ in 0..tries {
        let t0 = Instant::now();
        match net.connect_tcp(TRAFFIC, host, port, PROBE_TIMEOUT).await {
            Ok(sock) => {
                times.push(t0.elapsed().as_secs_f64() * 1000.0);
                drop(sock);
            }
            Err(_) => lost += 1,
        }
    }
    let avg = (!times.is_empty()).then(|| (times.iter().sum::<f64>() / times.len() as f64 * 10.0).round_ties_even() / 10.0);
    (avg, (100.0 * f64::from(lost) / f64::from(tries.max(1)) * 10.0).round_ties_even() / 10.0)
}

fn at(now: f64) -> i64 {
    now.floor() as i64
}

/// Keep one minute (a second sample in the same minute replaces the first).
pub async fn record(pool: &SqlitePool, sample: &Value, now: f64) -> Result<(), sqlx::Error> {
    let ts = at(now) / 60 * 60;
    let mut q = sqlx::query("insert or replace into unifi_wan_1m (ts, down_bps, up_bps, latency_ms, drops, availability, gw_ms, gw_loss, ext_ms, ext_loss) values (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)").bind(ts);
    for c in COLUMNS {
        q = q.bind(sample[c].as_f64());
    }
    q.execute(pool).await.map(|_| ())
}

/// Average minutes older than 48 hours into 5-minute rows, and drop 5-minute rows older than 30 days.
pub async fn fold(pool: &SqlitePool, now: f64) -> Result<(), sqlx::Error> {
    let cut = at(now - KEEP_1M_S) / 300 * 300;
    // One transaction: a stop part-way must not leave the same minutes in both tables.
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::query("insert or replace into unifi_wan_5m (ts, down_bps, up_bps, latency_ms, drops, availability, gw_ms, gw_loss, ext_ms, ext_loss) select (ts / 300) * 300, avg(down_bps), avg(up_bps), avg(latency_ms), avg(drops), avg(availability), avg(gw_ms), avg(gw_loss), avg(ext_ms), avg(ext_loss) from unifi_wan_1m where ts < ? group by ts / 300")
        .bind(cut)
        .execute(&mut *tx)
        .await?;
    sqlx::query("delete from unifi_wan_1m where ts < ?").bind(cut).execute(&mut *tx).await?;
    sqlx::query("delete from unifi_wan_5m where ts < ?").bind(at(now - KEEP_5M_S)).execute(&mut *tx).await?;
    tx.commit().await
}

fn row_of(r: &sqlx::sqlite::SqliteRow) -> Map<String, Value> {
    let mut o = Map::new();
    o.insert("ts".into(), json!(r.get::<i64, _>("ts")));
    for c in COLUMNS {
        o.insert(c.into(), r.get::<Option<f64>, _>(c).map_or(Value::Null, |x| json!(x)));
    }
    o
}

/// Rows for the last `hours`, oldest first: minutes where they are kept, 5-minute rows before that.
pub async fn series(pool: &SqlitePool, hours: f64, now: f64) -> Result<Vec<Value>, sqlx::Error> {
    Ok(thin(kept(pool, hours, now).await?, hours))
}

/// Every row kept for the last `hours`, oldest first: what peaks are read from.
pub async fn kept(pool: &SqlitePool, hours: f64, now: f64) -> Result<Vec<Value>, sqlx::Error> {
    let start = at(now - hours * 3600.0);
    let rows = sqlx::query(SERIES).bind(start).bind(start).fetch_all(pool).await?;
    Ok(rows.iter().map(|r| Value::Object(row_of(r))).collect())
}

/// The rows as a chart needs them.
#[must_use]
pub fn thin(rows: Vec<Value>, hours: f64) -> Vec<Value> {
    if hours > 48.0 && rows.len() > 2000 {
        // A long view: one row per 15 minutes is plenty to draw.
        let step = 900;
        let mut out: Vec<Map<String, Value>> = Vec::new();
        let mut counts: Vec<[i64; 9]> = Vec::new();
        for r in &rows {
            let b = r["ts"].as_i64().unwrap_or(0) / step * step;
            if out.last().is_none_or(|o| o["ts"].as_i64() != Some(b)) {
                let mut fresh = Map::new();
                fresh.insert("ts".into(), json!(b));
                for c in COLUMNS {
                    fresh.insert(c.into(), Value::Null);
                }
                out.push(fresh);
                counts.push([0; 9]);
            }
            let (Some(bucket), Some(count)) = (out.last_mut(), counts.last_mut()) else { continue };
            for (i, c) in COLUMNS.iter().enumerate() {
                if let Some(x) = r[*c].as_f64() {
                    let n = count[i];
                    bucket.insert((*c).into(), json!((bucket[*c].as_f64().unwrap_or(0.0) * n as f64 + x) / (n + 1) as f64));
                    count[i] = n + 1;
                }
            }
        }
        return out.into_iter().map(Value::Object).collect();
    }
    rows
}

/// Peaks over the window, for a service report: busiest upload and download, worst latency and loss.
#[must_use]
pub fn worst(rows: &[Value]) -> Value {
    let peak = |c: &str| rows.iter().filter_map(|r| r[c].as_f64()).fold(None, |m: Option<f64>, x| Some(m.map_or(x, |m| m.max(x))));
    let low = rows.iter().filter_map(|r| r["availability"].as_f64()).fold(None, |m: Option<f64>, x| Some(m.map_or(x, |m| m.min(x))));
    let num = |x: Option<f64>| x.map_or(Value::Null, |x| json!(x));
    json!({"down_bps": num(peak("down_bps")), "up_bps": num(peak("up_bps")), "latency_ms": num(peak("latency_ms")), "ext_loss": num(peak("ext_loss")), "gw_loss": num(peak("gw_loss")), "availability": num(low), "minutes": rows.len()})
}
