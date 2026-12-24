//! Gear on a serial port of the computer itself. A cable goes to one computer, so no list of port names could move it: the spare
//! says which connections it could not open, by looking for a port of the same name here.

use std::path::Path;
use std::time::Duration;

use serde_json::Value;
use sqlx::sqlite::SqliteConnectOptions;
use sqlx::{ConnectOptions, Connection, Row};

use super::{blocking, lock, Spare};

/// The most connections looked at; the Connections page keeps no more.
const MOST: i64 = 200;

/// A saved connection on a serial port of the computer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wired {
    pub name: String,
    pub device: String,
}

/// The ones in this copy of the database. One that cannot be read (an older database has no such table) has none.
pub async fn wired(db: &Path) -> Vec<Wired> {
    let options = SqliteConnectOptions::new().filename(db).busy_timeout(Duration::from_secs(5)).disable_statement_logging();
    let Ok(mut conn) = options.connect().await else { return Vec::new() };
    let rows = sqlx::query("select name, settings from connections where kind in ('serial', 'modbus') order by lower(name) limit ?").bind(MOST).fetch_all(&mut conn).await;
    let _ = conn.close().await;
    let read = |row: &sqlx::sqlite::SqliteRow| {
        let settings: Value = serde_json::from_str(&row.try_get::<String, _>("settings").ok()?).ok()?;
        let link = settings.get("link").filter(|l| l["kind"] == "serial")?;
        Some(Wired { name: row.try_get("name").ok()?, device: link["device"].as_str()?.to_owned() })
    };
    rows.unwrap_or_default().iter().filter_map(read).collect()
}

/// A sentence for each connection whose port is not among `here`.
pub fn missing(wired: &[Wired], here: &[String]) -> Vec<String> {
    let gone = wired.iter().filter(|w| !here.contains(&w.device));
    gone.map(|w| format!("There is no serial port {} on this computer, so \"{}\" would not connect.", w.device, w.name)).collect()
}

impl Spare {
    pub(super) async fn look_for_serial(&self) {
        let wired = lock(&self.inner).serial.clone();
        let problems = if wired.is_empty() {
            Vec::new()
        } else {
            let mut here: Vec<String> = relay_links::serial::list_ports().await.iter().filter_map(|p| p["device"].as_str().map(str::to_owned)).collect();
            // A name the system does not list, like a link under /dev, still opens.
            let devices: Vec<String> = wired.iter().map(|w| w.device.clone()).filter(|d| d.starts_with('/')).collect();
            here.extend(blocking(move || devices.into_iter().filter(|d| Path::new(d).exists()).collect::<Vec<_>>()).await.unwrap_or_default());
            missing(&wired, &here)
        };
        lock(&self.inner).serial_problems = problems;
    }
}
