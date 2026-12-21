#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! The church and its buildings on a real SQLite file made from the core migrations (#1028): setup naming, adding, renaming and
//! removing buildings, places per building, the upgrade of an install that already has places, and equipment a module keeps.

use relay_show::org::{self, Org};
use relay_show::screens::{Error, Screens};
use serde_json::{json, Value};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};

const PLACES: &str = include_str!("../../../app/migrations/0008_screens_places.sql");
const ORGANIZATION: &str = include_str!("../../../app/migrations/0020_organization.sql");

async fn open(migrations: &[&'static str]) -> (sqlx::SqlitePool, std::path::PathBuf) {
    let path = std::env::temp_dir().join(format!("relay-show-org-{}-{}.db", std::process::id(), relay_show::alerts::token_hex(4)));
    let pool = SqlitePoolOptions::new().max_connections(2).connect_with(SqliteConnectOptions::new().filename(&path).create_if_missing(true).foreign_keys(true)).await.unwrap();
    for sql in migrations {
        sqlx::raw_sql(*sql).execute(&pool).await.unwrap();
    }
    (pool, path)
}

#[tokio::test]
async fn an_upgrade_makes_one_building_and_puts_every_place_in_it() {
    // An install from before buildings: places, a screen in one of them, and nothing about a church.
    let (pool, path) = open(&[PLACES]).await;
    sqlx::query("insert into places (name, created_at) values ('Foyer', 'x'), ('Stage', 'x')").execute(&pool).await.unwrap();
    sqlx::query("insert into screens (name, place_id, created_at) values ('Foyer TV', 1, 'x')").execute(&pool).await.unwrap();
    sqlx::raw_sql(ORGANIZATION).execute(&pool).await.unwrap();

    let (org, screens) = (Org::new(pool.clone()), Screens::new(pool.clone()));
    let buildings = org.buildings().await.unwrap();
    assert_eq!(buildings.len(), 1);
    assert_eq!((buildings[0]["name"].clone(), buildings[0]["places"].clone()), (json!(org::FIRST_BUILDING), json!(2)), "every place is in the one building");
    assert!(!org.several().await.unwrap(), "one building shows no buildings");
    let places = screens.places().await.unwrap();
    assert_eq!(places.iter().map(|p| p["name"].clone()).collect::<Vec<_>>(), vec![json!("Foyer"), json!("Stage")], "nothing people see changed");
    assert!(places.iter().all(|p| p["building_ref"] == buildings[0]["ref"]));
    assert_eq!(screens.get(1).await.unwrap().unwrap()["place_id"], json!(1), "a screen keeps its place");
    let church = org.organization().await.unwrap();
    assert_eq!(church["name"], "");
    assert!(church["ref"].as_str().unwrap().starts_with("org:relay:"));
    pool.close().await;
    let _ = std::fs::remove_file(path);
}

#[tokio::test]
async fn buildings_are_added_renamed_and_removed_and_their_ids_stay_theirs() {
    let (pool, path) = open(&[PLACES, ORGANIZATION]).await;
    let org = Org::new(pool.clone());
    let main = org.first().await.unwrap();

    // Naming the church names the building an install starts with, once.
    org.set_name("  Grace   Church ").await.unwrap();
    assert_eq!(org.organization().await.unwrap()["name"], "Grace Church");
    assert_eq!(org.first().await.unwrap()["name"], "Grace Church");
    assert_eq!(org.first().await.unwrap()["ref"], main["ref"], "a name change keeps the building's id");
    assert_eq!(org.set_name("   ").await, Err(Error::Refused("name")));

    let youth = org.building_add("Youth Sanctuary").await.unwrap();
    assert_eq!(org.building_add("youth  SANCTUARY").await, Err(Error::Refused("building_name_taken")));
    assert_eq!(org.building_add("").await, Err(Error::Refused("name")));
    assert!(org.several().await.unwrap());
    org.set_name("Grace Community").await.unwrap();
    assert_eq!(org.first().await.unwrap()["name"], "Grace Church", "a building already named by hand is left alone");
    org.building_rename(youth["id"].as_i64().unwrap(), "Youth Hall").await.unwrap();
    assert_eq!(org.building_rename(youth["id"].as_i64().unwrap(), "grace church").await, Err(Error::Refused("building_name_taken")));
    assert_eq!(org.building_rename(999, "Nope").await, Err(Error::Refused("no_building")));
    let renamed = org.building(youth["id"].as_i64().unwrap()).await.unwrap().unwrap();
    assert_eq!((renamed["name"].clone(), renamed["ref"].clone()), (json!("Youth Hall"), youth["ref"].clone()));
    assert_eq!(org.by_ref(youth["ref"].as_str().unwrap()).await.unwrap().unwrap()["id"], youth["id"]);
    assert_eq!(org.by_ref("building:relay:00000000").await.unwrap(), None);
    assert_eq!(org.by_ref("place:relay:1").await.unwrap(), None);

    // A removed building's id is never given to another one.
    assert_eq!(org.building_delete(youth["id"].as_i64().unwrap(), None).await, Ok(()), "an empty building just goes");
    let again = org.building_add("Youth Sanctuary").await.unwrap();
    assert_ne!((again["id"].clone(), again["uid"].clone()), (youth["id"].clone(), youth["uid"].clone()));
    assert_eq!(org.building_delete(main["id"].as_i64().unwrap(), None).await, Ok(()), "the oldest can go while another is left");
    assert_eq!(org.building_delete(again["id"].as_i64().unwrap(), None).await, Err(Error::Refused("last_building")));
    pool.close().await;
    let _ = std::fs::remove_file(path);
}

#[tokio::test]
async fn a_place_name_is_unique_inside_its_building_and_removing_a_building_moves_its_places() {
    let (pool, path) = open(&[PLACES, ORGANIZATION]).await;
    let (org, screens) = (Org::new(pool.clone()), Screens::new(pool.clone()));
    let main = org.first().await.unwrap();
    let youth = org.building_add("Youth Sanctuary").await.unwrap();
    let (m, y) = (main["id"].as_i64().unwrap(), youth["id"].as_i64().unwrap());

    let a = screens.place_add_in("Stage", m).await.unwrap();
    let b = screens.place_add_in("Stage", y).await.unwrap();
    assert_ne!(a["id"], b["id"], "two buildings each have a Stage");
    assert_eq!(screens.place_add_in("stage", m).await.unwrap()["id"], a["id"], "inside one building a name is one place");
    assert_eq!(screens.place_add("Booth").await.unwrap()["building_id"], json!(m), "with no building a place goes in the first");
    assert_eq!(screens.place_add_in("Booth", 999).await, Err(Error::Refused("no_building")));
    assert_eq!(screens.place_rename(b["id"].as_i64().unwrap(), "Booth").await, Ok(()), "another building's Booth is not this one's");
    assert_eq!(screens.place_rename(b["id"].as_i64().unwrap(), "STAGE").await, Ok(()));
    assert_eq!(screens.place_add_in("Booth", y).await.unwrap()["building_ref"], youth["ref"]);
    assert_eq!(screens.place_rename(a["id"].as_i64().unwrap(), "booth").await, Err(Error::Refused("name_taken")));

    // A place moves only where its name is free; its screens go with it.
    let tv = screens.adopt("board:tv", "Stage TV", "browser", "", "", true).await.unwrap();
    screens.set_place(tv["id"].as_i64().unwrap(), b["id"].as_i64()).await.unwrap();
    assert_eq!(screens.place_set_building(b["id"].as_i64().unwrap(), m).await, Err(Error::Refused("name_taken")));
    screens.place_rename(b["id"].as_i64().unwrap(), "Youth stage").await.unwrap();
    screens.place_set_building(b["id"].as_i64().unwrap(), m).await.unwrap();
    assert_eq!(screens.building_of(b["id"].as_i64().unwrap()).await.unwrap().unwrap()["ref"], main["ref"]);
    assert_eq!(screens.set_place(tv["id"].as_i64().unwrap(), b["id"].as_i64()).await, Ok(()));
    assert_eq!(screens.place_set_building(999, m).await, Err(Error::Refused("no_place")));
    assert_eq!(screens.place_set_building(a["id"].as_i64().unwrap(), 999).await, Err(Error::Refused("no_building")));

    // Removing a building with places needs somewhere to put them, and its places take their new building's.
    let (extra_a, extra_b) = (org.building_add("Hall").await.unwrap(), org.building_add("Annex").await.unwrap());
    screens.place_add_in("Kitchen", extra_a["id"].as_i64().unwrap()).await.unwrap();
    screens.place_add_in("Kitchen", extra_b["id"].as_i64().unwrap()).await.unwrap();
    assert_eq!(org.building_delete(extra_a["id"].as_i64().unwrap(), None).await, Err(Error::Refused("needs_target")));
    assert_eq!(org.building_delete(extra_a["id"].as_i64().unwrap(), Some(extra_b["id"].as_i64().unwrap())).await, Err(Error::Refused("place_name_taken")));
    assert_eq!(org.building_delete(extra_a["id"].as_i64().unwrap(), Some(999)).await, Err(Error::Refused("no_building")));
    assert_eq!(org.buildings().await.unwrap().len(), 4, "a refused removal leaves everything");
    screens.place_rename(screens.place_by_name_in("Kitchen", extra_a["id"].as_i64().unwrap()).await.unwrap().unwrap()["id"].as_i64().unwrap(), "Hall kitchen").await.unwrap();
    org.building_delete(extra_a["id"].as_i64().unwrap(), Some(extra_b["id"].as_i64().unwrap())).await.unwrap();
    let annex = screens.place_by_name_in("Hall kitchen", extra_b["id"].as_i64().unwrap()).await.unwrap().unwrap();
    assert_eq!(annex["building_ref"], extra_b["ref"]);
    pool.close().await;
    let _ = std::fs::remove_file(path);
}

#[test]
fn equipment_a_module_keeps_is_counted_assigned_and_moved_by_the_building_field() {
    let (main, youth) = ("building:relay:aaaa", "building:relay:bbbb");
    let mut cfg = json!({
        "blackmagic": {"devices": [{"id": "d1", "building": main}, {"id": "d2", "building": youth}, {"id": "d3"}]},
        "audio_mixers": {"mixers": [{"id": 7, "building": youth}]},
        "boards": [{"id": "lobby", "name": "Lobby"}],
    });
    assert_eq!((org::equipment_in(&cfg, main), org::equipment_in(&cfg, youth), org::equipment_in(&cfg, "building:relay:cccc")), (1, 2, 0));
    assert_eq!(org::move_equipment(&mut cfg, youth, main), 2);
    assert_eq!(org::equipment_in(&cfg, main), 3);
    assert!(org::assign_equipment(&mut cfg["blackmagic"], "devices", "d3", youth));
    assert_eq!(cfg["blackmagic"]["devices"][2]["building"], json!(youth));
    assert_eq!(org::assignments(&cfg)["blackmagic/devices/d3"], json!(youth));
    assert!(org::assign_equipment(&mut cfg["audio_mixers"], "mixers", "7", ""), "a number id is found by its text");
    assert_eq!(cfg["audio_mixers"]["mixers"][0].get("building"), None, "the whole church has no building field");
    assert_eq!(org::assignments(&cfg).get("audio_mixers/mixers/7"), None);
    assert!(!org::assign_equipment(&mut cfg["blackmagic"], "devices", "missing", main));
    assert!(!org::assign_equipment(&mut cfg["blackmagic"], "cables", "d3", main), "only the named list");
    assert_eq!(cfg["boards"], Value::from(vec![json!({"id": "lobby", "name": "Lobby"})]), "what is not equipment is left alone");
}

#[tokio::test]
async fn a_screen_is_in_its_places_building() {
    let (pool, path) = open(&[PLACES, ORGANIZATION]).await;
    let (org, screens) = (Org::new(pool.clone()), Screens::new(pool.clone()));
    let youth = org.building_add("Youth Sanctuary").await.unwrap();
    let place = screens.place_add_in("Stage", youth["id"].as_i64().unwrap()).await.unwrap();
    let tv = screens.adopt("panel:tv", "Stage panel", "panel", "", "", true).await.unwrap();
    assert_eq!(org.ref_of_key("panel:tv").await.unwrap(), None, "a screen in no place is in no building");
    screens.set_place(tv["id"].as_i64().unwrap(), place["id"].as_i64()).await.unwrap();
    assert_eq!(org.ref_of_key("panel:tv").await.unwrap().as_deref(), youth["ref"].as_str());
    assert_eq!(org.ref_of_key("panel:other").await.unwrap(), None);
    pool.close().await;
    let _ = std::fs::remove_file(path);
}
