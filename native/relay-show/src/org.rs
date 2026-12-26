//! The church and the buildings on its campus (#1028, part of #715): the `organization` and `buildings` tables of migration 0020.
//!
//! The organization is one row: the church's name and a random id. A building has a name and a random id (`uid`) made once, kept
//! when the name changes and never given to another building. Refs are `org:relay:<uid>` and `building:relay:<uid>`, which the
//! cloud, licences and the phone app use later. Places belong to a building (`places.building_id`); equipment that modules keep in
//! their own settings carries the building's ref in a `building` field, and none means the whole church. A church with one building
//! never shows buildings (`Org::several`).

use serde_json::{json, Value};
use sqlx::{Row, SqliteConnection, SqlitePool};

use crate::screens::{Error, Result};
use crate::text::same_name;

pub const NAME_MAX: usize = 60;
pub const MAX_BUILDINGS: i64 = 20;
/// What an upgrade or a new install calls its one building until the church is named.
pub const FIRST_BUILDING: &str = "Main building";

pub fn org_ref(uid: &str) -> String {
    format!("org:relay:{uid}")
}

pub fn building_ref(uid: &str) -> String {
    format!("building:relay:{uid}")
}

pub use relay_core::screens::building_uid;

fn name_of(raw: &str) -> String {
    raw.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(NAME_MAX).collect::<String>().trim().to_owned()
}

fn now() -> String {
    relay_auth::now()
}

fn building_json(r: &sqlx::sqlite::SqliteRow) -> Value {
    let uid: String = r.get("uid");
    json!({"id": r.get::<i64, _>("id"), "uid": uid, "ref": building_ref(&uid), "name": r.get::<String, _>("name")})
}

pub struct Org {
    pool: SqlitePool,
}

impl Org {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// `{"uid", "ref", "name"}`; the name is empty until first-run setup (or an operator) gives one.
    pub async fn organization(&self) -> Result<Value> {
        let row = sqlx::query("select uid, name from organization where id = 1").fetch_optional(&self.pool).await?.ok_or_else(|| Error::Unavailable("relay.db has no organization row".into()))?;
        let uid: String = row.get("uid");
        Ok(json!({"uid": uid, "ref": org_ref(&uid), "name": row.get::<String, _>("name")}))
    }

    /// Name the church. While the one building still has the name an install starts with, it takes the church's name too.
    pub async fn set_name(&self, name: &str) -> Result<()> {
        let text = name_of(name);
        if text.is_empty() {
            return Err(Error::Refused("name"));
        }
        let mut tx = relay_core::db::write(&self.pool).await?;
        sqlx::query("update organization set name = ? where id = 1").bind(&text).execute(&mut *tx).await?;
        let rows = sqlx::query("select id, name from buildings").fetch_all(&mut *tx).await?;
        if let [only] = rows.as_slice() {
            if only.get::<String, _>("name") == FIRST_BUILDING {
                sqlx::query("update buildings set name = ? where id = ?").bind(&text).bind(only.get::<i64, _>("id")).execute(&mut *tx).await?;
            }
        }
        tx.commit().await?;
        Ok(())
    }

    /// Every building with the number of places in it, the oldest first.
    pub async fn buildings(&self) -> Result<Vec<Value>> {
        let rows = sqlx::query("select b.id, b.uid, b.name, (select count(*) from places p where p.building_id = b.id) n from buildings b order by b.id").fetch_all(&self.pool).await?;
        Ok(rows
            .iter()
            .map(|r| {
                let mut b = building_json(r);
                b["places"] = json!(r.get::<i64, _>("n"));
                b
            })
            .collect())
    }

    /// Whether the church has more than one building; with one, no page shows buildings.
    pub async fn several(&self) -> Result<bool> {
        let n: i64 = sqlx::query("select count(*) n from buildings").fetch_one(&self.pool).await?.get("n");
        Ok(n > 1)
    }

    pub async fn building(&self, id: i64) -> Result<Option<Value>> {
        Ok(sqlx::query("select id, uid, name from buildings where id = ?").bind(id).fetch_optional(&self.pool).await?.map(|r| building_json(&r)))
    }

    /// A building by its `building:relay:<uid>` ref.
    pub async fn by_ref(&self, text: &str) -> Result<Option<Value>> {
        let Some(uid) = building_uid(text) else { return Ok(None) };
        Ok(sqlx::query("select id, uid, name from buildings where uid = ?").bind(uid).fetch_optional(&self.pool).await?.map(|r| building_json(&r)))
    }

    /// The building ref of the place the screen known by `key` is in, or of the place `key` names (`place:relay:<id>`); `None` for no
    /// screen or no place.
    pub async fn ref_of_key(&self, key: &str) -> Result<Option<String>> {
        let query = if let Some(place) = key.strip_prefix("place:relay:") {
            sqlx::query("select b.uid from places p join buildings b on b.id = p.building_id where p.id = ?").bind(place.parse::<i64>().unwrap_or(-1))
        } else {
            sqlx::query("select b.uid from screen_keys k join screens s on s.id = k.screen_id join places p on p.id = s.place_id join buildings b on b.id = p.building_id where k.key = ?").bind(key)
        };
        let row = query.fetch_optional(&self.pool).await?;
        Ok(row.map(|r| building_ref(&r.get::<String, _>("uid"))))
    }

    /// The oldest building: where a place made without a building goes.
    pub async fn first(&self) -> Result<Value> {
        let row = sqlx::query("select id, uid, name from buildings order by id limit 1").fetch_optional(&self.pool).await?;
        row.map(|r| building_json(&r)).ok_or_else(|| Error::Unavailable("relay.db has no building".into()))
    }

    pub async fn building_add(&self, name: &str) -> Result<Value> {
        let text = name_of(name);
        if text.is_empty() {
            return Err(Error::Refused("name"));
        }
        if self.taken(&text, None).await? {
            return Err(Error::Refused("building_name_taken"));
        }
        let n: i64 = sqlx::query("select count(*) n from buildings").fetch_one(&self.pool).await?.get("n");
        if n >= MAX_BUILDINGS {
            return Err(Error::Refused("too_many"));
        }
        let row = sqlx::query("insert into buildings (uid, name, created_at) values (lower(hex(randomblob(8))), ?, ?) returning id, uid, name").bind(&text).bind(now()).fetch_one(&self.pool).await?;
        Ok(building_json(&row))
    }

    pub async fn building_rename(&self, id: i64, name: &str) -> Result<()> {
        let text = name_of(name);
        if text.is_empty() {
            return Err(Error::Refused("name"));
        }
        if self.taken(&text, Some(id)).await? {
            return Err(Error::Refused("building_name_taken"));
        }
        if sqlx::query("update buildings set name = ? where id = ?").bind(&text).bind(id).execute(&self.pool).await?.rows_affected() == 0 {
            return Err(Error::Refused("no_building"));
        }
        Ok(())
    }

    /// Remove a building. Its places go to `move_to` (a place whose name is already used there stops it); the last building cannot go,
    /// and one that still has places needs somewhere for them to go.
    pub async fn building_delete(&self, id: i64, move_to: Option<i64>) -> Result<()> {
        let mut tx = relay_core::db::write(&self.pool).await?;
        if Self::deletable(&mut tx, id, move_to).await? > 0 {
            sqlx::query("update places set building_id = ? where building_id = ?").bind(move_to).bind(id).execute(&mut *tx).await?;
        }
        sqlx::query("delete from buildings where id = ?").bind(id).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(())
    }

    /// What `building_delete` would say, without removing anything.
    pub async fn can_delete(&self, id: i64, move_to: Option<i64>) -> Result<()> {
        let mut tx = self.pool.begin().await?; // read-only-tx: it only asks, on one snapshot, and never writes
        Self::deletable(&mut tx, id, move_to).await.map(|_| ())
    }

    /// How many places the building holds, when it may be removed.
    async fn deletable(tx: &mut SqliteConnection, id: i64, move_to: Option<i64>) -> Result<i64> {
        if move_to == Some(id) {
            return Err(Error::Refused("same_building"));
        }
        if sqlx::query("select 1 from buildings where id = ?").bind(id).fetch_optional(&mut *tx).await?.is_none() {
            return Err(Error::Refused("no_building"));
        }
        let n: i64 = sqlx::query("select count(*) n from buildings").fetch_one(&mut *tx).await?.get("n");
        if n <= 1 {
            return Err(Error::Refused("last_building"));
        }
        let held: i64 = sqlx::query("select count(*) n from places where building_id = ?").bind(id).fetch_one(&mut *tx).await?.get("n");
        if held > 0 {
            let Some(target) = move_to else { return Err(Error::Refused("needs_target")) };
            if sqlx::query("select 1 from buildings where id = ?").bind(target).fetch_optional(&mut *tx).await?.is_none() {
                return Err(Error::Refused("no_building"));
            }
            let clash = sqlx::query("select 1 from places a join places b on b.building_id = ? and b.name = a.name collate nocase where a.building_id = ?").bind(target).bind(id).fetch_optional(&mut *tx).await?;
            if clash.is_some() {
                return Err(Error::Refused("place_name_taken"));
            }
        }
        Ok(held)
    }

    async fn taken(&self, name: &str, own: Option<i64>) -> Result<bool> {
        let rows = sqlx::query("select id, name from buildings").fetch_all(&self.pool).await?;
        Ok(rows.iter().any(|r| same_name(&r.get::<String, _>("name"), name) && Some(r.get::<i64, _>("id")) != own))
    }
}

/// How many objects in `cfg` (anywhere in the settings) carry `building` as their `building` field: the equipment in a building.
pub fn equipment_in(cfg: &Value, building: &str) -> usize {
    match cfg {
        Value::Object(map) => usize::from(map.get("building").and_then(Value::as_str) == Some(building)) + map.values().map(|v| equipment_in(v, building)).sum::<usize>(),
        Value::Array(items) => items.iter().map(|v| equipment_in(v, building)).sum(),
        _ => 0,
    }
}

/// Move every object in `cfg` that is in building `from` to `to` (`""` for the whole church). Returns how many moved.
pub fn move_equipment(cfg: &mut Value, from: &str, to: &str) -> usize {
    match cfg {
        Value::Object(map) => {
            let mut moved = 0;
            if map.get("building").and_then(Value::as_str) == Some(from) {
                map.insert("building".to_owned(), json!(to));
                moved += 1;
            }
            moved + map.values_mut().map(|v| move_equipment(v, from, to)).sum::<usize>()
        }
        Value::Array(items) => items.iter_mut().map(|v| move_equipment(v, from, to)).sum(),
        _ => 0,
    }
}

// ------------------------------------------------------------------------------------------------------------------ for modules
use relay_core::future::BoxFuture;
use relay_core::screens::{BuildingDirectory, ScreenError, ScreenResult};

fn lift<T>(r: Result<T>) -> ScreenResult<T> {
    r.map_err(|e| match e {
        Error::Refused(k) => ScreenError::Refused(crate::screens::sentence(k)),
        Error::Unavailable(_) => ScreenError::Unavailable,
    })
}

/// What a module sees of the buildings: the server hands it `Arc<dyn BuildingDirectory>` as `"core.buildings"`.
impl BuildingDirectory for Org {
    fn all(&self) -> BoxFuture<'_, ScreenResult<Vec<Value>>> {
        Box::pin(async move { lift(self.buildings().await) })
    }
    fn get<'a>(&'a self, building: &'a str) -> BoxFuture<'a, ScreenResult<Option<Value>>> {
        Box::pin(async move { lift(self.by_ref(building).await) })
    }
    fn several(&self) -> BoxFuture<'_, ScreenResult<bool>> {
        Box::pin(async move { lift(Org::several(self).await) })
    }
    fn of_key<'a>(&'a self, key: &'a str) -> BoxFuture<'a, ScreenResult<Option<String>>> {
        Box::pin(async move { lift(self.ref_of_key(key).await) })
    }
}

fn id_text(item: &Value) -> Option<String> {
    let id = item.get("id")?;
    id.as_str().map(str::to_owned).or_else(|| id.is_number().then(|| id.to_string()))
}

/// Set the `building` of the equipment `id` in the list `list` of one module's settings (`""` removes it: the whole church).
/// Whether it was found.
pub fn assign_equipment(module: &mut Value, list: &str, id: &str, building: &str) -> bool {
    let Some(items) = module.get_mut(list).and_then(Value::as_array_mut) else { return false };
    let mut found = false;
    for item in items.iter_mut().filter(|i| id_text(i).as_deref() == Some(id)) {
        let Some(map) = item.as_object_mut() else { continue };
        if building.is_empty() {
            map.remove("building");
        } else {
            map.insert("building".to_owned(), json!(building));
        }
        found = true;
    }
    found
}

/// Which building each piece of equipment is in, as `{"<module>/<list>/<id>": ref}`; what belongs to the whole church is left out.
pub fn assignments(cfg: &Value) -> Value {
    let mut out = serde_json::Map::new();
    for (module, block) in cfg.as_object().into_iter().flatten() {
        for (list, items) in block.as_object().into_iter().flatten() {
            for item in items.as_array().into_iter().flatten() {
                if let (Some(id), Some(building)) = (id_text(item), item.get("building").and_then(Value::as_str).filter(|b| !b.is_empty())) {
                    out.insert(format!("{module}/{list}/{id}"), json!(building));
                }
            }
        }
    }
    Value::Object(out)
}
