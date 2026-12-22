#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! Joining two gear records that turn out to be one device, on a real SQLite file made from the app's migrations.

use relay_show::gear::Registry;
use relay_show::screens::Screens;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};

#[tokio::test]
async fn joining_two_records_keeps_the_cables_and_the_rack_unit() {
    let path = std::env::temp_dir().join(format!("relay-show-gear-{}-{}.db", std::process::id(), relay_show::alerts::token_hex(4)));
    let pool = SqlitePoolOptions::new()
        .max_connections(2)
        .connect_with(SqliteConnectOptions::new().filename(&path).create_if_missing(true).foreign_keys(true))
        .await
        .unwrap();
    for sql in [
        include_str!("../../../app/migrations/0008_screens_places.sql"),
        include_str!("../../../app/migrations/0011_gear_racks.sql"),
        include_str!("../../../app/migrations/0012_ports.sql"),
        include_str!("../../../app/migrations/0013_cables.sql"),
        include_str!("../../../app/migrations/0017_racks.sql"),
        include_str!("../../../app/migrations/0020_organization.sql"),
    ] {
        sqlx::raw_sql(sql).execute(&pool).await.unwrap();
    }
    let reg = Registry::new(pool.clone());
    let kept = reg.adopt(&["mac:aa:bb:cc:00:00:01".to_owned()], "switch", "switch", "", true).await.unwrap();
    let other = reg.adopt(&["mac:aa:bb:cc:00:00:02".to_owned()], "switch again", "switch", "", true).await.unwrap();
    let far = reg.adopt(&["mac:aa:bb:cc:00:00:03".to_owned()], "camera", "camera", "", true).await.unwrap();
    // Both records have the same connector; the cable is on the one that goes.
    let mine = reg.port_adopt(kept.id, "eth1", "eth", "both", "ETH 1", true).await.unwrap();
    let theirs = reg.port_adopt(other.id, "eth1", "eth", "both", "ETH 1", true).await.unwrap();
    let end = reg.port_adopt(far.id, "eth0", "eth", "both", "ETH", true).await.unwrap();
    reg.cable_add(theirs.id, end.id, "grey, under the floor").await.unwrap();
    let place = Screens::new(pool.clone()).place_add("Booth").await.unwrap()["id"].as_i64().unwrap();
    let rack = reg.rack_add(place, "Rack 1").await.unwrap();
    reg.set_rack(other.id, rack, 0).await.unwrap();
    sqlx::query("update gear set unit = 7, units = 2 where id = ?").bind(other.id).execute(&pool).await.unwrap();

    let joined = reg.adopt(&["mac:aa:bb:cc:00:00:01".to_owned(), "mac:aa:bb:cc:00:00:02".to_owned()], "", "", "", true).await.unwrap();

    assert_eq!(joined.id, kept.id);
    let cables = reg.cables().await.unwrap();
    assert_eq!(cables.len(), 1, "{cables:?}");
    let ends: (i64, i64, String) = sqlx::query_as("select port_a, port_b, note from cables").fetch_one(&pool).await.unwrap();
    assert!([ends.0, ends.1].contains(&mine.id) && [ends.0, ends.1].contains(&end.id), "{ends:?}");
    assert_eq!(ends.2, "grey, under the floor");
    let racked: (Option<i64>, Option<i64>, i64) = sqlx::query_as("select rack_id, unit, units from gear where id = ?").bind(kept.id).fetch_one(&pool).await.unwrap();
    assert_eq!(racked, (Some(rack), Some(7), 2));
    drop(pool);
    let _ = std::fs::remove_file(path);
}
