//! Racks drawn to scale (#706): each rack's height, and the units each piece of gear fills. Gear is the same core record the
//! Network page shows; this only adds where in the rack it sits.

use sqlx::{Row, SqliteConnection};

use crate::gear::{squeeze, Registry, MAX_RACKS, RACK_MAX};
use crate::screens::{Error, Result};

pub const HEIGHTS: [i64; 4] = [12, 24, 42, 48];
pub const MAX_UNITS: i64 = 10;

/// The device library: what can be added by hand, its size in units, how many ports it has and their kind.
pub const LIBRARY: [(&str, i64, u32, &str); 10] = [
    ("Cable Manager", 1, 0, "eth"),
    ("Firewall", 1, 8, "eth"),
    ("Gateway", 1, 8, "eth"),
    ("Miscellaneous", 1, 0, "other"),
    ("Patch Panel", 1, 24, "eth"),
    ("Rack Tray", 2, 0, "other"),
    ("Router", 1, 8, "eth"),
    ("Server", 2, 4, "eth"),
    ("Switch", 1, 24, "eth"),
    ("UPS", 2, 1, "iec"),
];

/// The prefix of the key of gear added by hand: only such gear can be deleted.
pub const MANUAL: &str = "manual:";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rack {
    pub id: i64,
    pub name: String,
    pub place_id: i64,
    pub place: String,
    pub height: i64,
}

/// Where one piece of gear sits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Slot {
    pub gear: i64,
    pub rack: Option<i64>,
    pub unit: Option<i64>,
    pub units: i64,
}

/// Whether `units` units from `unit` up are inside a rack of this height and filled by none of `taken` (`(unit, units)`).
pub fn fits(height: i64, unit: i64, units: i64, taken: &[(i64, i64)]) -> bool {
    if unit < 1 || !(1..=MAX_UNITS).contains(&units) {
        return false;
    }
    let Some(top) = unit.checked_add(units - 1) else { return false };
    top <= height && taken.iter().all(|&(u, n)| top < u || unit > u.saturating_add(n).saturating_sub(1))
}

async fn height_of(conn: &mut SqliteConnection, rack: i64) -> Result<i64> {
    Ok(sqlx::query("select height from racks where id = ?").bind(rack).fetch_optional(conn).await?.ok_or(Error::Refused("no_rack"))?.get("height"))
}

async fn others_in(conn: &mut SqliteConnection, rack: i64, but: i64) -> Result<Vec<(i64, i64)>> {
    let rows = sqlx::query("select unit, units from gear where rack_id = ? and id != ? and unit is not null").bind(rack).bind(but).fetch_all(conn).await?;
    Ok(rows.iter().map(|r| (r.get("unit"), r.get("units"))).collect())
}

impl Registry {
    pub async fn rack_list(&self) -> Result<Vec<Rack>> {
        let rows = sqlx::query("select r.id, r.name, r.place_id, r.height, p.name place from racks r join places p on p.id = r.place_id order by r.position, p.name collate nocase, r.name collate nocase")
            .fetch_all(self.pool())
            .await?;
        Ok(rows.iter().map(|r| Rack { id: r.get("id"), name: r.get("name"), place_id: r.get("place_id"), place: r.get("place"), height: r.get("height") }).collect())
    }

    /// Where every piece of gear sits.
    pub async fn slots(&self) -> Result<Vec<Slot>> {
        let rows = sqlx::query("select id, rack_id, unit, units from gear").fetch_all(self.pool()).await?;
        Ok(rows.iter().map(|r| Slot { gear: r.get("id"), rack: r.get("rack_id"), unit: r.get("unit"), units: r.get("units") }).collect())
    }

    /// Make a rack, or change the one with this id. A move takes its gear to the new place; a shorter rack is refused while
    /// gear sits above the new height. A rack name is used once across places: the Network page's closets go by name.
    pub async fn rack_save(&self, id: Option<i64>, place: i64, name: &str, height: i64) -> Result<i64> {
        let name = squeeze(name, RACK_MAX);
        if name.is_empty() {
            return Err(Error::Refused("name"));
        }
        if !HEIGHTS.contains(&height) {
            return Err(Error::Refused("height"));
        }
        let _one = self.lock_writes().await;
        let mut tx = self.pool().begin_with("BEGIN IMMEDIATE").await?;
        if sqlx::query("select 1 from racks where name = ? collate nocase and id != ?").bind(&name).bind(id.unwrap_or(0)).fetch_optional(&mut *tx).await?.is_some() {
            return Err(Error::Refused("rack_exists"));
        }
        let rack = if let Some(rack) = id {
            height_of(&mut tx, rack).await?;
            if others_in(&mut tx, rack, 0).await?.iter().any(|&(u, n)| u.saturating_add(n).saturating_sub(1) > height) {
                return Err(Error::Refused("too_short"));
            }
            sqlx::query("update racks set name = ?, place_id = ?, height = ? where id = ?").bind(&name).bind(place).bind(height).bind(rack).execute(&mut *tx).await?;
            sqlx::query("update gear set place_id = ? where rack_id = ?").bind(place).bind(rack).execute(&mut *tx).await?;
            rack
        } else {
            let n: i64 = sqlx::query("select count(*) n from racks").fetch_one(&mut *tx).await?.get("n");
            if n >= MAX_RACKS {
                return Err(Error::Refused("too_many"));
            }
            sqlx::query("insert into racks (place_id, name, height, created_at) values (?, ?, ?, ?)")
                .bind(place)
                .bind(&name)
                .bind(height)
                .bind(relay_auth::now())
                .execute(&mut *tx)
                .await?
                .last_insert_rowid()
        };
        tx.commit().await?;
        Ok(rack)
    }

    /// Put gear in a rack filling `units` units from `unit` up, or with `unit` `None` take it out of the rack (it stays in
    /// the rack's place).
    pub async fn rack_put(&self, gear: i64, rack: i64, unit: Option<i64>, units: i64) -> Result<()> {
        if !(1..=MAX_UNITS).contains(&units) {
            return Err(Error::Refused("no_room"));
        }
        let _one = self.lock_writes().await;
        let mut tx = self.pool().begin_with("BEGIN IMMEDIATE").await?;
        let height = height_of(&mut tx, rack).await?;
        let done = if let Some(unit) = unit {
            if !fits(height, unit, units, &others_in(&mut tx, rack, gear).await?) {
                return Err(Error::Refused("no_room"));
            }
            sqlx::query("update gear set rack_id = ?1, place_id = (select place_id from racks where id = ?1), unit = ?2, units = ?3 where id = ?4")
                .bind(rack)
                .bind(unit)
                .bind(units)
                .bind(gear)
                .execute(&mut *tx)
                .await?
        } else {
            sqlx::query("update gear set rack_id = null, unit = null where id = ? and rack_id = ?").bind(gear).bind(rack).execute(&mut *tx).await?
        };
        if done.rows_affected() == 0 {
            return Err(Error::Refused("no_gear"));
        }
        tx.commit().await?;
        Ok(())
    }

    /// Delete gear added by hand, with its ports and their cables. Gear a source reports is refused: it would come back.
    pub async fn gear_delete_manual(&self, gear: i64) -> Result<()> {
        let keys = self.keys_of(gear).await?;
        if keys.is_empty() || !keys.iter().all(|k| k.starts_with(MANUAL)) {
            return Err(Error::Refused("not_manual"));
        }
        let _one = self.lock_writes().await;
        sqlx::query("delete from gear where id = ?").bind(gear).execute(self.pool()).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn units_must_be_free_and_inside_the_rack() {
        assert!(fits(42, 1, 1, &[]));
        assert!(fits(42, 42, 1, &[]));
        assert!(!fits(42, 42, 2, &[]));
        assert!(!fits(42, 0, 1, &[]));
        assert!(!fits(42, 5, 2, &[(6, 1)]));
        assert!(!fits(42, 6, 1, &[(5, 2)]));
        assert!(fits(42, 7, 1, &[(5, 2)]));
        assert!(!fits(42, i64::MAX, 2, &[]));
    }
}
