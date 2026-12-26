//! The gear registry (#767): `app/gear.py`, `app/ports.py` and `app/cables.py` on `relay.db` (Python migrations 0011 to 0013).
//!
//! One record per piece of equipment, found again by its keys (`mac:`, `ip:`, `host:`, `dante:`, `blackmagic:`, `relay:this`),
//! with its ports and the cables between them. Refs are `gear:relay:<id>`, `rack:relay:<id>`, `port:relay:<id>` and
//! `cable:relay:<id>`.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde_json::{json, Value};
use sqlx::sqlite::{SqliteConnection, SqliteRow};
use sqlx::{Row, SqlitePool};
use tokio::sync::Mutex;

use crate::screens::{Error, Result};

pub const NAME_MAX: usize = 60;
pub const NOTE_MAX: usize = 300;
pub const RACK_MAX: usize = 40;
pub const MAX_GEAR: i64 = 2000;
pub const MAX_RACKS: i64 = 200;
pub const MAX_PORTS: i64 = 20000;
pub const MAX_PER_GEAR: i64 = 512;
pub const MAX_CABLES: i64 = 5000;
/// A cable a person recorded; any other `by` is the module that reports it.
pub const OPERATOR: &str = "operator";
pub const PORT_KINDS: [&str; 10] = ["eth", "sfp", "sdi", "hdmi", "xlr", "trs", "usb", "iec", "dc", "other"];

/// The fixed sentence for a refusal.
pub fn sentence(key: &str) -> &'static str {
    match key {
        "name" => "Give it a name.",
        "no_gear" => "That gear does not exist.",
        "no_rack" => "That rack does not exist.",
        "no_place" => "That place does not exist.",
        "too_many" => "That is as many as Relay keeps.",
        "no_port" => "Pick a port for each end of the cable.",
        "port_gone" => "That port does not exist.",
        "key" => "That is not a port Relay can keep.",
        "no_cable" => "That cable does not exist.",
        "same" => "A cable joins two different ports.",
        "exists" => "Those two ports are already cabled.",
        "too_many_cables" => "That is as many cables as Relay keeps.",
        "reported" => "That cable is reported by a module. Add a note to it, or remove it where it is reported.",
        "rack_exists" => "There is already a rack with that name.",
        "height" => "A rack is 12, 24, 42 or 48 units high.",
        "too_short" => "Gear sits above that height. Move it down first.",
        "no_room" => "Those units are taken or off the rack.",
        "not_manual" => "Only gear added by hand can be deleted; this one is reported by a source.",
        _ => "That cannot be done.",
    }
}

pub fn gear_ref(id: i64) -> String {
    format!("gear:relay:{id}")
}

pub fn port_ref(id: i64) -> String {
    format!("port:relay:{id}")
}

pub fn cable_ref(id: i64) -> String {
    format!("cable:relay:{id}")
}

/// The id in `port:relay:5`, or `None` for anything else.
pub fn port_id(text: &str) -> Option<i64> {
    let rest = text.strip_prefix("port:relay:")?;
    (!rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit())).then(|| rest.parse().ok()).flatten()
}

/// Whitespace squeezed and cut to `limit` characters.
pub fn squeeze(raw: &str, limit: usize) -> String {
    raw.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(limit).collect::<String>().trim().to_owned()
}

/// `^[a-z]{2,12}:[^\s]{1,90}$`
pub fn valid_key(key: &str) -> bool {
    key.split_once(':').is_some_and(|(head, rest)| {
        (2..=12).contains(&head.len()) && head.bytes().all(|b| b.is_ascii_lowercase()) && (1..=90).contains(&rest.chars().count()) && !rest.chars().any(char::is_whitespace)
    })
}

fn valid_port_key(key: &str) -> bool {
    (1..=200).contains(&key.chars().count()) && !key.chars().any(|c| (c as u32) < 0x20)
}

/// The keys of a box seen on the network: its MAC, its addresses and its host name.
pub fn net_keys(mac: &str, ips: &[String], host: &str) -> Vec<String> {
    let mut out = Vec::new();
    if !mac.is_empty() {
        out.push(format!("mac:{mac}"));
    }
    out.extend(ips.iter().filter(|i| !i.is_empty()).map(|i| format!("ip:{i}")));
    if !host.is_empty() {
        out.push(format!("host:{host}"));
    }
    out
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Gear {
    pub id: i64,
    pub name: String,
    pub named: bool,
    pub kind: String,
    pub model: String,
    pub drawing: String,
    pub notes: String,
    pub place_id: Option<i64>,
    pub rack_id: Option<i64>,
    pub position: i64,
}

impl Gear {
    fn read(r: &SqliteRow) -> Self {
        Self {
            id: r.get("id"),
            name: r.get("name"),
            named: r.get::<i64, _>("named") != 0,
            kind: r.get("kind"),
            model: r.get("model"),
            drawing: r.get("drawing"),
            notes: r.get("notes"),
            place_id: r.get("place_id"),
            rack_id: r.get("rack_id"),
            position: r.get("position"),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Port {
    pub id: i64,
    pub gear_id: i64,
    pub key: String,
    pub kind: String,
    pub direction: String,
    pub gear_name: String,
    pub name: String,
    pub note: String,
    pub position: i64,
    pub link_up: Option<bool>,
    pub speed_mbps: Option<f64>,
    pub poe_w: Option<f64>,
    pub errors: Option<i64>,
    pub missing: bool,
    pub last_seen: String,
    pub created_at: String,
}

impl Port {
    fn read(r: &SqliteRow) -> Self {
        Self {
            id: r.get("id"),
            gear_id: r.get("gear_id"),
            key: r.get("key"),
            kind: r.get("kind"),
            direction: r.get("direction"),
            gear_name: r.get("gear_name"),
            name: r.get("name"),
            note: r.get("note"),
            position: r.get("position"),
            link_up: r.get::<Option<i64>, _>("link_up").map(|v| v != 0),
            speed_mbps: r.get("speed_mbps"),
            poe_w: r.get("poe_w"),
            errors: r.get("errors"),
            missing: r.get::<i64, _>("missing") != 0,
            last_seen: r.get("last_seen"),
            created_at: r.get("created_at"),
        }
    }

    pub fn shown(&self) -> &str {
        [&self.name, &self.gear_name, &self.key].into_iter().find(|s| !s.is_empty()).map_or("", String::as_str)
    }

    pub fn json(&self) -> Value {
        json!({"id": self.id, "gear_id": self.gear_id, "key": self.key, "kind": self.kind, "direction": self.direction, "gear_name": self.gear_name,
               "name": self.name, "note": self.note, "position": self.position, "link_up": self.link_up, "speed_mbps": self.speed_mbps,
               "poe_w": self.poe_w, "errors": self.errors, "missing": self.missing, "last_seen": self.last_seen, "created_at": self.created_at,
               "ref": port_ref(self.id), "gear_ref": gear_ref(self.gear_id), "shown": self.shown()})
    }
}

/// What a source says about one port now.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reported {
    pub key: String,
    pub kind: String,
    pub direction: String,
    pub gear_name: String,
    pub link_up: Option<bool>,
    pub speed_mbps: Option<f64>,
    pub poe_w: Option<f64>,
    pub errors: Option<i64>,
}

fn kind_of(raw: &str) -> &str {
    if PORT_KINDS.contains(&raw) {
        raw
    } else {
        ""
    }
}

fn direction_of(raw: &str) -> Option<&str> {
    matches!(raw, "in" | "out" | "both").then_some(raw)
}

fn tenth(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

impl Reported {
    /// A port a module reports as JSON; `None` with no usable key.
    pub fn from_json(raw: &Value) -> Option<Self> {
        let text = |k: &str| raw[k].as_str().unwrap_or("").to_owned();
        let key = raw["key"].as_str().filter(|k| valid_port_key(k))?.to_owned();
        Some(Self {
            key,
            kind: text("kind"),
            direction: text("direction"),
            gear_name: text("gear_name"),
            link_up: raw["link_up"].as_bool(),
            speed_mbps: raw["speed_mbps"].as_f64(),
            poe_w: raw["poe_w"].as_f64(),
            errors: raw["errors"].as_i64(),
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Cable {
    pub id: i64,
    pub a: Port,
    pub b: Port,
    pub by: String,
    pub note: String,
    pub missing: bool,
}

impl Cable {
    pub fn reported(&self) -> bool {
        self.by != OPERATOR
    }
}

pub struct Registry {
    pool: SqlitePool,
    /// One change at a time: a read and the write that follows it are one step.
    write: Mutex<()>,
}

/// Whether `relay.db` has the gear, port and cable tables.
pub async fn check_tables(pool: &SqlitePool) -> std::result::Result<(), String> {
    for (table, probe) in [("racks", "select 1 from racks limit 1"), ("gear", "select 1 from gear limit 1"), ("gear_keys", "select 1 from gear_keys limit 1"), ("ports", "select 1 from ports limit 1"), ("cables", "select 1 from cables limit 1")] {
        if let Err(e) = sqlx::query(probe).fetch_optional(pool).await {
            return Err(format!("relay.db has no {table} table yet ({e})"));
        }
    }
    Ok(())
}

/// A closet as the Network page saves it: the rack's name, the place to make it in when there is no rack of that name,
/// and its gear top to bottom.
#[derive(Clone, Debug, Default)]
pub struct Closet {
    pub name: String,
    pub place: Option<i64>,
    pub gear: Vec<i64>,
}

async fn count(conn: &mut SqliteConnection, sql: &'static str) -> Result<i64> {
    Ok(sqlx::query(sql).fetch_one(conn).await?.get("n"))
}

async fn gear_by_id(conn: &mut SqliteConnection, id: i64) -> Result<Option<Gear>> {
    Ok(sqlx::query("select * from gear where id = ?").bind(id).fetch_optional(conn).await?.as_ref().map(Gear::read))
}

async fn port_by_key_in(conn: &mut SqliteConnection, gear: i64, key: &str) -> Result<Option<Port>> {
    Ok(sqlx::query("select * from ports where gear_id = ? and key = ?").bind(gear).bind(key).fetch_optional(conn).await?.as_ref().map(Port::read))
}

async fn port_by_id(conn: &mut SqliteConnection, id: i64) -> Result<Option<Port>> {
    Ok(sqlx::query("select * from ports where id = ?").bind(id).fetch_optional(conn).await?.as_ref().map(Port::read))
}

async fn insert_port(conn: &mut SqliteConnection, gear: i64, key: &str, now: &str) -> Result<i64> {
    if gear_by_id(conn, gear).await?.is_none() {
        return Err(Error::Refused("no_gear"));
    }
    let mine: i64 = sqlx::query("select count(*) n from ports where gear_id = ?").bind(gear).fetch_one(&mut *conn).await?.get("n");
    if count(conn, "select count(*) n from ports").await? >= MAX_PORTS || mine >= MAX_PER_GEAR {
        return Err(Error::Refused("too_many"));
    }
    Ok(sqlx::query("insert into ports (gear_id, key, created_at) values (?, ?, ?)").bind(gear).bind(key).bind(now).execute(conn).await?.last_insert_rowid())
}

/// `other` is the same box as `into`: `into` keeps its keys and ports, and fills what it has blank.
async fn merge(conn: &mut SqliteConnection, into: i64, other: i64) -> Result<()> {
    let ports: Vec<Port> = sqlx::query("select * from ports where gear_id = ?").bind(other).fetch_all(&mut *conn).await?.iter().map(Port::read).collect();
    sqlx::query("update gear_keys set gear_id = ? where gear_id = ?").bind(into).bind(other).execute(&mut *conn).await?;
    for port in ports {
        match port_by_key_in(conn, into, &port.key).await? {
            None => {
                sqlx::query("update ports set gear_id = ? where id = ?").bind(into).bind(port.id).execute(&mut *conn).await?;
            }
            Some(mine) => {
                sqlx::query("update ports set note = case when note = '' then ? else note end, name = case when name = '' then ? else name end where id = ?")
                    .bind(port.note)
                    .bind(port.name)
                    .bind(mine.id)
                    .execute(&mut *conn)
                    .await?;
                // Its cables move to the kept port first (deleting a port deletes its cables). One that would then join a
                // port to itself, or repeat a cable the kept port has, stays behind and goes with the port; a note on the
                // repeat moves to the kept cable.
                sqlx::query(
                    "update cables set note = coalesce((select o.note from cables o where o.note != '' \
                     and ((o.port_a = ?2 and o.port_b in (cables.port_a, cables.port_b)) or (o.port_b = ?2 and o.port_a in (cables.port_a, cables.port_b)))), '') \
                     where note = '' and ?1 in (port_a, port_b)",
                )
                .bind(mine.id)
                .bind(port.id)
                .execute(&mut *conn)
                .await?;
                sqlx::query("update or ignore cables set port_a = ?1 where port_a = ?2").bind(mine.id).bind(port.id).execute(&mut *conn).await?;
                sqlx::query("update or ignore cables set port_b = ?1 where port_b = ?2").bind(mine.id).bind(port.id).execute(&mut *conn).await?;
                sqlx::query("delete from ports where id = ?").bind(port.id).execute(&mut *conn).await?;
            }
        }
    }
    sqlx::query(
        "update gear set name = case when named = 0 and (select named from gear where id = ?2) then (select name from gear where id = ?2) else name end, \
         named = max(named, (select named from gear where id = ?2)), \
         kind = case when kind = '' then (select kind from gear where id = ?2) else kind end, \
         model = case when model = '' then (select model from gear where id = ?2) else model end, \
         drawing = case when drawing = '' then (select drawing from gear where id = ?2) else drawing end, \
         notes = case when notes = '' then (select notes from gear where id = ?2) else notes end, \
         place_id = coalesce(place_id, (select place_id from gear where id = ?2)), \
         position = case when rack_id is not null then position else (select position from gear where id = ?2) end, \
         unit = case when rack_id is null then (select unit from gear where id = ?2) when rack_id = (select rack_id from gear where id = ?2) then coalesce(unit, (select unit from gear where id = ?2)) else unit end, \
         units = case when rack_id is null or (unit is null and rack_id = (select rack_id from gear where id = ?2)) then (select units from gear where id = ?2) else units end, \
         rack_id = coalesce(rack_id, (select rack_id from gear where id = ?2)), \
         last_seen = max(last_seen, (select last_seen from gear where id = ?2)) where id = ?1",
    )
    .bind(into)
    .bind(other)
    .execute(&mut *conn)
    .await?;
    sqlx::query("delete from gear where id = ?").bind(other).execute(conn).await?;
    Ok(())
}

const CABLE_ROWS: &str = "select * from cables order by id";

impl Registry {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool, write: Mutex::new(()) }
    }

    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    /// One change at a time, for the changes made outside this file.
    pub(crate) async fn lock_writes(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.write.lock().await
    }

    // -- gear ------------------------------------------------------------------------------------------------
    /// The gear these keys stand for, made the first time they are seen. Keys that two records hold merge them. `name` is what the
    /// source calls it and follows the source until an operator names it; `heard` marks it as heard from now.
    pub async fn adopt(&self, keys: &[String], name: &str, kind: &str, model: &str, heard: bool) -> Result<Gear> {
        let mut wanted: Vec<&str> = Vec::new();
        for k in keys.iter().filter(|k| valid_key(k)) {
            if !wanted.contains(&k.as_str()) {
                wanted.push(k);
            }
        }
        if wanted.is_empty() {
            return Err(Error::Refused("no_gear"));
        }
        let (text, now) = (squeeze(name, NAME_MAX), relay_auth::now());
        let _one = self.write.lock().await;
        let mut tx = relay_core::db::write(&self.pool).await?;
        let mut ids = BTreeSet::new();
        for k in &wanted {
            for r in sqlx::query("select gear_id from gear_keys where key = ?").bind(k).fetch_all(&mut *tx).await? {
                ids.insert(r.get::<i64, _>("gear_id"));
            }
        }
        let gid = if let Some(&first) = ids.first() {
            for &other in ids.iter().skip(1) {
                merge(&mut tx, first, other).await?;
            }
            first
        } else {
            if count(&mut tx, "select count(*) n from gear").await? >= MAX_GEAR {
                return Err(Error::Refused("too_many"));
            }
            let shown = if text.is_empty() { wanted[0].split_once(':').map_or("", |s| s.1).chars().take(NAME_MAX).collect() } else { text.clone() };
            sqlx::query("insert into gear (name, kind, model, created_at) values (?, ?, ?, ?)").bind(shown).bind(kind).bind(model).bind(&now).execute(&mut *tx).await?.last_insert_rowid()
        };
        for k in &wanted {
            sqlx::query("insert or ignore into gear_keys (key, gear_id) values (?, ?)").bind(k).bind(gid).execute(&mut *tx).await?;
        }
        // A record that has a MAC is known by it alone.
        sqlx::query("delete from gear_keys where gear_id = ?1 and (key like 'ip:%' or key like 'host:%') and exists (select 1 from gear_keys where gear_id = ?1 and key like 'mac:%')")
            .bind(gid)
            .execute(&mut *tx)
            .await?;
        sqlx::query("update gear set name = case when named = 0 and ?1 != '' then ?1 else name end, kind = case when kind = '' then ?2 else kind end, model = case when model = '' then ?3 else model end, last_seen = case when ?4 then ?5 else last_seen end where id = ?6")
            .bind(&text)
            .bind(kind)
            .bind(model.chars().take(NAME_MAX).collect::<String>())
            .bind(heard)
            .bind(&now)
            .bind(gid)
            .execute(&mut *tx)
            .await?;
        let gear = gear_by_id(&mut tx, gid).await?.ok_or(Error::Refused("no_gear"))?;
        tx.commit().await?;
        Ok(gear)
    }

    pub async fn by_key(&self, key: &str) -> Result<Option<Gear>> {
        Ok(sqlx::query("select g.* from gear g join gear_keys k on k.gear_id = g.id where k.key = ?").bind(key).fetch_optional(&self.pool).await?.as_ref().map(Gear::read))
    }

    pub async fn by_id(&self, gid: i64) -> Result<Option<Gear>> {
        let mut conn = self.pool.acquire().await?;
        gear_by_id(&mut conn, gid).await
    }

    pub async fn keys_of(&self, gid: i64) -> Result<Vec<String>> {
        let rows = sqlx::query("select key from gear_keys where gear_id = ? order by key").bind(gid).fetch_all(&self.pool).await?;
        Ok(rows.iter().map(|r| r.get("key")).collect())
    }

    /// An older feature dropped this id (a device was deleted); the gear stays.
    pub async fn forget_key(&self, key: &str) -> Result<()> {
        sqlx::query("delete from gear_keys where key = ?").bind(key).execute(&self.pool).await?;
        Ok(())
    }

    /// What a module knows about its own box. An empty `model` keeps the one held; `drawing` is always written.
    pub async fn set_details(&self, gid: i64, kind: &str, model: &str, drawing: &str) -> Result<()> {
        let done = sqlx::query("update gear set kind = ?1, model = case when ?2 = '' then model else ?2 end, drawing = ?3 where id = ?4")
            .bind(kind.chars().take(20).collect::<String>())
            .bind(model.chars().take(NAME_MAX).collect::<String>())
            .bind(drawing.chars().take(40).collect::<String>())
            .bind(gid)
            .execute(&self.pool)
            .await?;
        if done.rows_affected() == 0 {
            return Err(Error::Refused("no_gear"));
        }
        Ok(())
    }

    /// Out of any rack, and straight in `place` (or in none).
    pub async fn set_place(&self, gid: i64, place: Option<i64>) -> Result<()> {
        let done = sqlx::query("update gear set place_id = ?, rack_id = null, unit = null where id = ?").bind(place).bind(gid).execute(&self.pool).await?;
        if done.rows_affected() == 0 {
            return Err(Error::Refused("no_gear"));
        }
        Ok(())
    }

    /// The position after the last gear in this rack, or outside any rack with `None`.
    pub async fn next_position(&self, rack: Option<i64>) -> Result<i64> {
        Ok(sqlx::query("select coalesce(max(position), -1) + 1 n from gear where rack_id is ?").bind(rack).fetch_one(&self.pool).await?.get("n"))
    }

    pub async fn set_position(&self, gid: i64, position: i64) -> Result<()> {
        sqlx::query("update gear set position = ? where id = ?").bind(position.max(0)).bind(gid).execute(&self.pool).await?;
        Ok(())
    }

    /// Every gear record by every key it has.
    pub async fn by_keys(&self) -> Result<HashMap<String, Gear>> {
        let rows: HashMap<i64, Gear> = sqlx::query("select * from gear").fetch_all(&self.pool).await?.iter().map(|r| (r.get("id"), Gear::read(r))).collect();
        let keys = sqlx::query("select key, gear_id from gear_keys").fetch_all(&self.pool).await?;
        Ok(keys.iter().filter_map(|r| Some((r.get::<String, _>("key"), rows.get(&r.get::<i64, _>("gear_id"))?.clone()))).collect())
    }

    /// Every gear record with its keys, by place, rack, position then name.
    pub async fn listing(&self) -> Result<Vec<(Gear, Vec<String>)>> {
        let mut keyed: BTreeMap<i64, Vec<String>> = BTreeMap::new();
        for r in sqlx::query("select key, gear_id from gear_keys order by key").fetch_all(&self.pool).await? {
            keyed.entry(r.get("gear_id")).or_default().push(r.get("key"));
        }
        let rows = sqlx::query("select g.* from gear g left join places p on p.id = g.place_id left join racks r on r.id = g.rack_id order by (p.name is null), p.name collate nocase, r.name collate nocase, g.position, g.name collate nocase, g.id")
            .fetch_all(&self.pool)
            .await?;
        Ok(rows.iter().map(Gear::read).map(|g| (g.clone(), keyed.remove(&g.id).unwrap_or_default())).collect())
    }

    /// An operator names it. Empty text hands the name back to the source.
    pub async fn rename(&self, gid: i64, name: &str) -> Result<()> {
        let text = squeeze(name, NAME_MAX);
        let done = if text.is_empty() {
            sqlx::query("update gear set named = 0 where id = ?").bind(gid).execute(&self.pool).await?
        } else {
            sqlx::query("update gear set name = ?, named = 1 where id = ?").bind(text).bind(gid).execute(&self.pool).await?
        };
        if done.rows_affected() == 0 {
            return Err(Error::Refused("no_gear"));
        }
        Ok(())
    }

    pub async fn set_notes(&self, gid: i64, notes: &str) -> Result<()> {
        let done = sqlx::query("update gear set notes = ? where id = ?").bind(squeeze(notes, NOTE_MAX)).bind(gid).execute(&self.pool).await?;
        if done.rows_affected() == 0 {
            return Err(Error::Refused("no_gear"));
        }
        Ok(())
    }

    // -- racks -----------------------------------------------------------------------------------------------
    /// Every rack as `(id, name)`, by position, place then name.
    pub async fn racks(&self) -> Result<Vec<(i64, String)>> {
        let rows = sqlx::query("select r.id, r.name from racks r join places p on p.id = r.place_id order by r.position, p.name collate nocase, r.name collate nocase").fetch_all(&self.pool).await?;
        Ok(rows.iter().map(|r| (r.get("id"), r.get("name"))).collect())
    }

    /// The first rack with this name, in any place.
    pub async fn rack_by_name(&self, name: &str) -> Result<Option<i64>> {
        let row = sqlx::query("select id from racks where name = ? collate nocase order by id").bind(squeeze(name, RACK_MAX)).fetch_optional(&self.pool).await?;
        Ok(row.map(|r| r.get("id")))
    }

    /// A rack in a place. A name the place already has returns that rack.
    pub async fn rack_add(&self, place: i64, name: &str) -> Result<i64> {
        let text = squeeze(name, RACK_MAX);
        if text.is_empty() {
            return Err(Error::Refused("name"));
        }
        let _one = self.write.lock().await;
        if let Some(r) = sqlx::query("select id from racks where name = ? collate nocase and place_id = ?").bind(&text).bind(place).fetch_optional(&self.pool).await? {
            return Ok(r.get("id"));
        }
        let n: i64 = sqlx::query("select count(*) n from racks").fetch_one(&self.pool).await?.get("n");
        if n >= MAX_RACKS {
            return Err(Error::Refused("too_many"));
        }
        Ok(sqlx::query("insert into racks (place_id, name, created_at) values (?, ?, ?)").bind(place).bind(text).bind(relay_auth::now()).execute(&self.pool).await?.last_insert_rowid())
    }

    pub async fn rack_set_position(&self, rid: i64, position: i64) -> Result<()> {
        sqlx::query("update racks set position = ? where id = ?").bind(position.max(0)).bind(rid).execute(&self.pool).await?;
        Ok(())
    }

    /// Remove a rack; its gear stays in the place, out of any rack.
    pub async fn rack_delete(&self, rid: i64) -> Result<()> {
        sqlx::query("update gear set unit = null where rack_id = ?").bind(rid).execute(&self.pool).await?;
        sqlx::query("delete from racks where id = ?").bind(rid).execute(&self.pool).await?;
        Ok(())
    }

    /// Put gear in a rack, which is also its place, at this position.
    pub async fn set_rack(&self, gid: i64, rack: i64, position: i64) -> Result<()> {
        sqlx::query("update gear set unit = case when rack_id = ?1 then unit else null end, rack_id = ?1, place_id = (select place_id from racks where id = ?1), position = ?2 where id = ?3 and exists (select 1 from racks where id = ?1)")
            .bind(rack)
            .bind(position)
            .bind(gid)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// The Network page's save, in one transaction: each closet's rack (made in its `place` when there is none) takes its
    /// gear in order, `unplaced` gear leaves its rack, and a rack named in `removed` goes only when it holds nothing. Racks
    /// and gear that are not named are left alone.
    pub async fn save_closets(&self, closets: &[Closet], unplaced: &[i64], removed: &[String]) -> Result<()> {
        let _one = self.write.lock().await;
        let mut tx = relay_core::db::write(&self.pool).await?;
        for &gid in unplaced {
            sqlx::query("update gear set rack_id = null, unit = null where id = ?").bind(gid).execute(&mut *tx).await?;
        }
        for (position, closet) in closets.iter().enumerate() {
            let name = squeeze(&closet.name, RACK_MAX);
            let found: Option<i64> = sqlx::query_scalar("select id from racks where name = ? collate nocase order by id").bind(&name).fetch_optional(&mut *tx).await?;
            let rack = if let Some(id) = found {
                id
            } else {
                let Some(place) = closet.place else { return Err(Error::Refused("name")) };
                if count(&mut tx, "select count(*) n from racks").await? >= MAX_RACKS {
                    return Err(Error::Refused("too_many"));
                }
                sqlx::query("insert into racks (place_id, name, created_at) values (?, ?, ?)").bind(place).bind(&name).bind(relay_auth::now()).execute(&mut *tx).await?.last_insert_rowid()
            };
            sqlx::query("update racks set position = ? where id = ?").bind(i64::try_from(position).unwrap_or(i64::MAX)).bind(rack).execute(&mut *tx).await?;
            for (i, &gid) in closet.gear.iter().enumerate() {
                sqlx::query("update gear set unit = case when rack_id = ?1 then unit else null end, rack_id = ?1, place_id = (select place_id from racks where id = ?1), position = ?2 where id = ?3")
                    .bind(rack)
                    .bind(i64::try_from(i).unwrap_or(i64::MAX))
                    .bind(gid)
                    .execute(&mut *tx)
                    .await?;
            }
        }
        for name in removed {
            sqlx::query("delete from racks where name = ? collate nocase and not exists (select 1 from gear where rack_id = racks.id)")
                .bind(squeeze(name, RACK_MAX))
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// The gear in a rack, top to bottom.
    pub async fn in_rack(&self, rid: i64) -> Result<Vec<Gear>> {
        let rows = sqlx::query("select * from gear where rack_id = ? order by position, name collate nocase, id").bind(rid).fetch_all(&self.pool).await?;
        Ok(rows.iter().map(Gear::read).collect())
    }

    // -- ports -----------------------------------------------------------------------------------------------
    pub async fn port(&self, id: i64) -> Result<Option<Port>> {
        let mut conn = self.pool.acquire().await?;
        port_by_id(&mut conn, id).await
    }

    pub async fn port_by_key(&self, gear: i64, key: &str) -> Result<Option<Port>> {
        let mut conn = self.pool.acquire().await?;
        port_by_key_in(&mut conn, gear, key).await
    }

    /// The ports of one piece of gear, in the order its source lists them.
    pub async fn ports_of(&self, gear: i64) -> Result<Vec<Port>> {
        let rows = sqlx::query("select * from ports where gear_id = ? order by position, id").bind(gear).fetch_all(&self.pool).await?;
        Ok(rows.iter().map(Port::read).collect())
    }

    /// Every port, by gear.
    pub async fn all_ports(&self) -> Result<BTreeMap<i64, Vec<Port>>> {
        let mut out: BTreeMap<i64, Vec<Port>> = BTreeMap::new();
        for r in sqlx::query("select * from ports order by gear_id, position, id").fetch_all(&self.pool).await? {
            out.entry(r.get("gear_id")).or_default().push(Port::read(&r));
        }
        Ok(out)
    }

    /// The port `key` on this gear, made the first time. With `heard`, what is given fills in and the port is marked there.
    pub async fn port_adopt(&self, gear: i64, key: &str, kind: &str, direction: &str, gear_name: &str, heard: bool) -> Result<Port> {
        if !valid_port_key(key) {
            return Err(Error::Refused("key"));
        }
        let now = relay_auth::now();
        let _one = self.write.lock().await;
        let mut tx = relay_core::db::write(&self.pool).await?;
        let id = match port_by_key_in(&mut tx, gear, key).await? {
            Some(p) => p.id,
            None => insert_port(&mut tx, gear, key, &now).await?,
        };
        if heard {
            sqlx::query("update ports set kind = case when ?1 != '' then ?1 else kind end, direction = case when ?2 != '' then ?2 else direction end, gear_name = case when ?3 != '' then ?3 else gear_name end, missing = 0, last_seen = ?4 where id = ?5")
                .bind(kind_of(kind))
                .bind(direction_of(direction).unwrap_or(""))
                .bind(squeeze(gear_name, NAME_MAX))
                .bind(&now)
                .bind(id)
                .execute(&mut *tx)
                .await?;
        }
        let port = port_by_id(&mut tx, id).await?.ok_or(Error::Refused("port_gone"))?;
        tx.commit().await?;
        Ok(port)
    }

    /// What a source reports now for one piece of gear: every port it has, in order. One it no longer reports is marked missing,
    /// not dropped, so its note stays. Writes only what changed.
    pub async fn ports_sync(&self, gear: i64, reported: &[Reported]) -> Result<()> {
        let now = relay_auth::now();
        let _one = self.write.lock().await;
        let mut tx = relay_core::db::write(&self.pool).await?;
        if gear_by_id(&mut tx, gear).await?.is_none() {
            return Err(Error::Refused("no_gear"));
        }
        let have: Vec<Port> = sqlx::query("select * from ports where gear_id = ?").bind(gear).fetch_all(&mut *tx).await?.iter().map(Port::read).collect();
        let mut seen: Vec<&str> = Vec::new();
        for raw in reported {
            if !valid_port_key(&raw.key) || seen.contains(&raw.key.as_str()) {
                continue;
            }
            let position = seen.len() as i64;
            seen.push(&raw.key);
            let want = Port {
                kind: kind_of(&raw.kind).to_owned(),
                direction: direction_of(&raw.direction).unwrap_or("both").to_owned(),
                gear_name: squeeze(&raw.gear_name, NAME_MAX),
                position,
                link_up: raw.link_up,
                speed_mbps: raw.speed_mbps.filter(|v| v.is_finite()).map(tenth),
                poe_w: raw.poe_w.filter(|v| v.is_finite()).map(tenth),
                errors: raw.errors,
                ..Port::default()
            };
            let old = match have.iter().find(|p| p.key == raw.key) {
                Some(p) => p.clone(),
                None => match insert_port(&mut tx, gear, &raw.key, &now).await {
                    Ok(id) => port_by_id(&mut tx, id).await?.ok_or(Error::Refused("port_gone"))?,
                    Err(Error::Refused(_)) => {
                        tracing::warn!("ports: too many to keep another on gear {gear}");
                        continue;
                    }
                    Err(e) => return Err(e),
                },
            };
            let same = old.kind == want.kind
                && old.direction == want.direction
                && old.gear_name == want.gear_name
                && old.position == want.position
                && !old.missing
                && old.link_up == want.link_up
                && old.speed_mbps == want.speed_mbps
                && old.poe_w == want.poe_w
                && old.errors == want.errors;
            if !same || old.last_seen.is_empty() {
                sqlx::query("update ports set kind = ?, direction = ?, gear_name = ?, position = ?, missing = 0, link_up = ?, speed_mbps = ?, poe_w = ?, errors = ?, last_seen = ? where id = ?")
                    .bind(want.kind)
                    .bind(want.direction)
                    .bind(want.gear_name)
                    .bind(want.position)
                    .bind(want.link_up.map(i64::from))
                    .bind(want.speed_mbps)
                    .bind(want.poe_w)
                    .bind(want.errors)
                    .bind(&now)
                    .bind(old.id)
                    .execute(&mut *tx)
                    .await?;
            }
        }
        for old in have.iter().filter(|p| !p.missing && !seen.contains(&p.key.as_str())) {
            sqlx::query("update ports set missing = 1, link_up = null where id = ?").bind(old.id).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub async fn port_set_note(&self, id: i64, note: &str) -> Result<()> {
        let done = sqlx::query("update ports set note = ? where id = ?").bind(squeeze(note, NOTE_MAX)).bind(id).execute(&self.pool).await?;
        if done.rows_affected() == 0 {
            return Err(Error::Refused("port_gone"));
        }
        Ok(())
    }

    /// A Relay-only name for the port. Empty text shows the gear's own name again.
    pub async fn port_rename(&self, id: i64, name: &str) -> Result<()> {
        let done = sqlx::query("update ports set name = ? where id = ?").bind(squeeze(name, NAME_MAX)).bind(id).execute(&self.pool).await?;
        if done.rows_affected() == 0 {
            return Err(Error::Refused("port_gone"));
        }
        Ok(())
    }

    pub async fn port_delete(&self, id: i64) -> Result<()> {
        sqlx::query("delete from ports where id = ?").bind(id).execute(&self.pool).await?;
        Ok(())
    }

    // -- cables ----------------------------------------------------------------------------------------------
    /// Every cable, oldest first.
    pub async fn cables(&self) -> Result<Vec<Cable>> {
        let rows = sqlx::query(CABLE_ROWS).fetch_all(&self.pool).await?;
        let mut conn = self.pool.acquire().await?;
        let mut out = Vec::new();
        for r in rows {
            let (Some(a), Some(b)) = (port_by_id(&mut conn, r.get("port_a")).await?, port_by_id(&mut conn, r.get("port_b")).await?) else { continue };
            out.push(Cable { id: r.get("id"), a, b, by: r.get("by"), note: r.get("note"), missing: r.get::<i64, _>("missing") != 0 });
        }
        Ok(out)
    }

    async fn joined(conn: &mut SqliteConnection, a: i64, b: i64) -> Result<bool> {
        Ok(sqlx::query("select 1 from cables where min(port_a, port_b) = ? and max(port_a, port_b) = ?").bind(a.min(b)).bind(a.max(b)).fetch_optional(conn).await?.is_some())
    }

    /// An operator's cable between two ports.
    pub async fn cable_add(&self, a: i64, b: i64, note: &str) -> Result<i64> {
        if a == b {
            return Err(Error::Refused("same"));
        }
        let _one = self.write.lock().await;
        let mut tx = relay_core::db::write(&self.pool).await?;
        if port_by_id(&mut tx, a).await?.is_none() || port_by_id(&mut tx, b).await?.is_none() {
            return Err(Error::Refused("no_port"));
        }
        if Self::joined(&mut tx, a, b).await? {
            return Err(Error::Refused("exists"));
        }
        if count(&mut tx, "select count(*) n from cables").await? >= MAX_CABLES {
            return Err(Error::Refused("too_many_cables"));
        }
        let id = sqlx::query("insert into cables (port_a, port_b, by, note, created_at) values (?, ?, ?, ?, ?)")
            .bind(a)
            .bind(b)
            .bind(OPERATOR)
            .bind(squeeze(note, NOTE_MAX))
            .bind(relay_auth::now())
            .execute(&mut *tx)
            .await?
            .last_insert_rowid();
        tx.commit().await?;
        Ok(id)
    }

    /// A note on any cable, reported or not.
    pub async fn cable_set_note(&self, id: i64, note: &str) -> Result<()> {
        let done = sqlx::query("update cables set note = ? where id = ?").bind(squeeze(note, NOTE_MAX)).bind(id).execute(&self.pool).await?;
        if done.rows_affected() == 0 {
            return Err(Error::Refused("no_cable"));
        }
        Ok(())
    }

    /// Remove a cable an operator recorded. A reported one stays: its source owns it.
    pub async fn cable_remove(&self, id: i64) -> Result<()> {
        let _one = self.write.lock().await;
        let row = sqlx::query("select by from cables where id = ?").bind(id).fetch_optional(&self.pool).await?.ok_or(Error::Refused("no_cable"))?;
        if row.get::<String, _>("by") != OPERATOR {
            return Err(Error::Refused("reported"));
        }
        sqlx::query("delete from cables where id = ?").bind(id).execute(&self.pool).await?;
        Ok(())
    }

    /// Every cable the source `by` reports now, as port ids. One it no longer reports is marked missing; a pair an operator
    /// cabled is left as theirs.
    pub async fn cables_sync(&self, by: &str, reported: &[(i64, i64)]) -> Result<()> {
        let now: BTreeMap<(i64, i64), (i64, i64)> = reported.iter().filter(|(a, b)| a != b).map(|&(a, b)| ((a.min(b), a.max(b)), (a, b))).collect();
        let _one = self.write.lock().await;
        let mut tx = relay_core::db::write(&self.pool).await?;
        let mut have: BTreeMap<(i64, i64), (i64, bool)> = BTreeMap::new();
        for r in sqlx::query("select id, port_a, port_b, missing from cables where by = ?").bind(by).fetch_all(&mut *tx).await? {
            let (a, b): (i64, i64) = (r.get("port_a"), r.get("port_b"));
            have.insert((a.min(b), a.max(b)), (r.get("id"), r.get::<i64, _>("missing") != 0));
        }
        for (key, &(a, b)) in &now {
            if let Some(&(id, missing)) = have.get(key) {
                if missing {
                    sqlx::query("update cables set missing = 0 where id = ?").bind(id).execute(&mut *tx).await?;
                }
                continue;
            }
            if Self::joined(&mut tx, a, b).await? || port_by_id(&mut tx, a).await?.is_none() || port_by_id(&mut tx, b).await?.is_none() {
                continue;
            }
            if count(&mut tx, "select count(*) n from cables").await? >= MAX_CABLES {
                tracing::warn!("cables: too many to keep another from {by}");
                break;
            }
            sqlx::query("insert into cables (port_a, port_b, by, created_at) values (?, ?, ?, ?)").bind(a).bind(b).bind(by).bind(relay_auth::now()).execute(&mut *tx).await?;
        }
        for (key, &(id, missing)) in &have {
            if !now.contains_key(key) && !missing {
                sqlx::query("update cables set missing = 1 where id = ?").bind(id).execute(&mut *tx).await?;
            }
        }
        tx.commit().await?;
        Ok(())
    }
}
