//! The internet health history (`test_unifi.py`'s "history"): a row a minute for 48 hours folded into 5-minute rows kept for 30 days, read back across both
//! tables, the peaks, and Relay's own probe.

mod fake;

use relay_core::Net;
use relay_module_unifi::history::{fold, kept, migrate, probe, record, series, worst};
use serde_json::json;
use sqlx::sqlite::SqlitePoolOptions;
use sqlx::SqlitePool;
use tokio::net::TcpListener;

async fn pool() -> SqlitePool {
    let pool = SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.expect("database");
    migrate(&pool).await.expect("migrated");
    pool
}

async fn count(pool: &SqlitePool, sql: &'static str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(pool).await.expect("a count")
}

#[tokio::test]
async fn minutes_fold_into_five_minute_rows_and_nothing_is_kept_past_thirty_days() {
    let pool = pool().await;
    let t = 2_000_000_000.0;
    for i in 0..(3 * 24 * 60 / 10) {
        let i = f64::from(i);
        let sample = json!({"down_bps": 1e6 * (i % 7.0), "latency_ms": 20.0 + i % 3.0, "ext_loss": if i % 50.0 == 0.0 { 33.3 } else { 0.0 }, "availability": 100.0});
        record(&pool, &sample, t - i * 600.0).await.unwrap();
    }
    fold(&pool, t).await.unwrap();
    assert_eq!(count(&pool, "select count(*) from unifi_wan_1m where ts < 2000000000 - 48 * 3600 - 300").await, 0, "no minute rows older than 48 hours");
    assert!(count(&pool, "select count(*) from unifi_wan_5m").await > 0, "they became 5-minute rows");
    let rows = series(&pool, 72.0, t).await.unwrap();
    assert!(rows.len() >= 400, "72 hours read back across both tables: {}", rows.len());
    assert!(rows[0]["ts"].as_i64() < rows[rows.len() - 1]["ts"].as_i64(), "oldest first");
    assert!(rows[0].get("gw_ms").is_some() && rows[0]["gw_ms"].is_null(), "a column the sample did not have is null");
    let pk = worst(&series(&pool, 72.0, t).await.unwrap());
    assert_eq!((&pk["down_bps"], &pk["ext_loss"], &pk["latency_ms"]), (&json!(6e6), &json!(33.3), &json!(22.0)), "peaks");
    fold(&pool, t + 31.0 * 86400.0).await.unwrap();
    assert!(series(&pool, 24.0 * 30.0, t + 31.0 * 86400.0).await.unwrap().is_empty(), "nothing kept past 30 days");
}

#[tokio::test]
async fn a_second_sample_in_the_same_minute_replaces_the_first() {
    let pool = pool().await;
    record(&pool, &json!({"down_bps": 1.0}), 600.0).await.unwrap();
    record(&pool, &json!({"down_bps": 2.0}), 630.0).await.unwrap();
    assert_eq!(count(&pool, "select count(*) from unifi_wan_1m").await, 1);
    assert_eq!(series(&pool, 1.0, 700.0).await.unwrap()[0]["down_bps"], json!(2.0));
}

#[tokio::test]
async fn a_long_view_is_one_row_per_fifteen_minutes() {
    let pool = pool().await;
    let t = 2_000_000_000.0;
    for i in 0..2400 {
        record(&pool, &json!({"down_bps": 10.0}), t - f64::from(i) * 60.0).await.unwrap();
    }
    assert_eq!(series(&pool, 48.0, t).await.unwrap().len(), 2400, "a day and a half of minutes is drawn as they are");
    sqlx::query("insert into unifi_wan_5m (ts, down_bps) values (?, ?)").bind(1_999_000_000i64).bind(40.0).execute(&pool).await.unwrap();
    for i in 0..200 {
        sqlx::query("insert or ignore into unifi_wan_5m (ts, down_bps) values (?, ?)").bind(1_999_000_000i64 - (i + 1) * 300).bind(40.0).execute(&pool).await.unwrap();
    }
    let long = series(&pool, 720.0, t).await.unwrap();
    assert!(long.len() < 1000, "folded: {}", long.len());
    assert!(long.windows(2).all(|w| w[0]["ts"].as_i64() < w[1]["ts"].as_i64()), "oldest first");
    assert!(long.iter().all(|r| r["ts"].as_i64().unwrap() % 900 == 0), "on the quarter hours");
}

#[tokio::test]
async fn the_probe_times_a_listening_port_and_counts_a_closed_one_as_lost() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (ms, loss) = probe(&Net::unrouted(), "127.0.0.1", port, 2).await;
    assert!(ms.is_some() && loss == 0.0, "Relay's probe reaches a listening port");
    drop(listener);
    assert_eq!(probe(&Net::unrouted(), "127.0.0.1", port, 1).await, (None, 100.0), "a closed port is lost");
}

/// BLD-22: a long view's rows are averages, so its peaks are read from the rows as kept.
#[tokio::test]
async fn peaks_come_from_the_rows_before_they_are_folded() {
    let pool = pool().await;
    let t = 2_000_000_000.0;
    for i in 0..2400 {
        let down = if i == 1000 { 1000.0 } else { 10.0 };
        record(&pool, &json!({ "down_bps": down }), t - f64::from(i) * 60.0).await.unwrap();
    }
    assert!(worst(&series(&pool, 72.0, t).await.unwrap())["down_bps"].as_f64().unwrap() < 1000.0, "the chart's rows average the peak away");
    assert_eq!(worst(&kept(&pool, 72.0, t).await.unwrap())["down_bps"], json!(1000.0));
}
