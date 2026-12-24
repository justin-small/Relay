//! Connections (#767): `app/connections.py` and `/api/admin/connections*`. The serial, Modbus and MQTT connections an operator
//! sets up once; the transports are `relay_links`. An MQTT password is sealed at rest and never sent to a browser. A module
//! reads the saved serial ones ([`SavedLinks`]) and opens its own link, so a connection here has no live handle and its
//! `state` is null.


use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Path, Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use relay_core::caps::{SavedSerial, SerialConnections};
use relay_core::future::BoxFuture;
use relay_core::{text, Net, Registry as Modules};
use relay_links::{modbus, mqtt, serial, DEFAULT_TRAFFIC};
use serde_json::{json, Map, Value};
use sqlx::{Row, SqliteConnection, SqlitePool};

use crate::accounts::{detail, Accounts};
use crate::captions::Ext;
use crate::netroute;
use crate::schedules_routes::body_of;

pub const KINDS: [&str; 3] = ["serial", "modbus", "mqtt"];
pub const NAME_MAX: usize = 60;
const MAX_CONNECTIONS: i64 = 200;
pub const MQTT_SEAL: &str = "connections:mqtt-login";
const TEST_WAIT: Duration = Duration::from_secs(6);
const ANSWER_WAIT: Duration = Duration::from_secs(3);
const DOWN: &str = "The database is down, so connections cannot be reached right now.";

/// What a change was refused for, with its status.
#[derive(Debug, PartialEq)]
pub struct Refused(pub u16, pub String);

fn refuse(key: &str) -> Refused {
    let (status, sentence) = match key {
        "no_connection" => (404, "That connection does not exist."),
        "name" => (400, "Give the connection a name."),
        "exists" => (409, "Another connection already has that name."),
        "too_many" => (409, "That is as many connections as Relay keeps."),
        "kind" => (400, "Choose serial, Modbus or MQTT."),
        "traffic" => (400, "Relay has no such kind of traffic."),
        _ => (503, DOWN),
    };
    Refused(status, sentence.to_owned())
}

impl From<sqlx::Error> for Refused {
    fn from(e: sqlx::Error) -> Self {
        tracing::error!("connections: the database could not be used: {e}");
        refuse("down")
    }
}

impl IntoResponse for Refused {
    fn into_response(self) -> Response {
        detail(self.0, &self.1)
    }
}

/// The settings of one connection, checked.
#[derive(Debug)]
pub enum Settings {
    Serial(serial::Settings),
    Modbus(serial::Settings, modbus::Settings),
    Mqtt(Box<mqtt::Settings>),
}

impl Settings {
    fn kind(&self) -> &'static str {
        match self {
            Self::Serial(_) => "serial",
            Self::Modbus(..) => "modbus",
            Self::Mqtt(_) => "mqtt",
        }
    }

    fn to_json(&self) -> Value {
        match self {
            Self::Serial(link) => json!({"link": link.to_json()}),
            Self::Modbus(link, m) => json!({"link": link.to_json(), "modbus": m.to_json()}),
            Self::Mqtt(m) => json!({"mqtt": m.to_json()}),
        }
    }
}

#[derive(Debug)]
pub struct Clean {
    pub name: String,
    pub traffic: String,
    pub settings: Settings,
}

/// A connection from what an operator typed. `classes` are the traffic classes there are; `kept` is the saved MQTT password,
/// used when the edit leaves the password out.
pub fn clean(raw: &Value, classes: &[&str], kept: Option<&str>) -> Result<Clean, Refused> {
    let kind = raw["kind"].as_str().unwrap_or("");
    if !KINDS.contains(&kind) {
        return Err(refuse("kind"));
    }
    let name: String = text::squeeze(raw["name"].as_str().unwrap_or("")).chars().take(NAME_MAX).collect();
    if name.is_empty() {
        return Err(refuse("name"));
    }
    let traffic = raw["traffic"].as_str().filter(|t| !t.is_empty()).unwrap_or(DEFAULT_TRAFFIC).to_owned();
    if !classes.contains(&traffic.as_str()) {
        return Err(refuse("traffic"));
    }
    let wrong = |e: relay_links::Error| Refused(400, e.0);
    let settings = match kind {
        "serial" => Settings::Serial(serial::Settings::clean(&raw["link"]).map_err(wrong)?),
        "modbus" => Settings::Modbus(serial::Settings::clean(&raw["link"]).map_err(wrong)?, modbus::Settings::clean(&raw["modbus"]).map_err(wrong)?),
        _ => {
            let mut given = raw["mqtt"].as_object().cloned().unwrap_or_default();
            if let Some(password) = kept.filter(|_| !given.contains_key("password")) {
                given.insert("password".into(), json!(password));
            }
            Settings::Mqtt(Box::new(mqtt::Settings::clean(&Value::Object(given)).map_err(wrong)?))
        }
    };
    Ok(Clean { name, traffic, settings })
}

/// A connection as a browser may see it: an MQTT password is only whether there is one.
pub fn public(mut conn: Value) -> Value {
    if let Some(m) = conn["settings"]["mqtt"].as_object_mut() {
        let has = m.remove("password").is_some_and(|p| p.as_str().is_some_and(|p| !p.is_empty()));
        m.insert("has_password".into(), json!(has));
    }
    conn
}

/// Keys in order, as Python stores them.
fn sorted(v: &Value) -> Value {
    match v {
        Value::Object(m) => {
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            Value::Object(keys.into_iter().map(|k| (k.clone(), sorted(&m[k]))).collect::<Map<_, _>>())
        }
        Value::Array(a) => Value::Array(a.iter().map(sorted).collect()),
        other => other.clone(),
    }
}

pub async fn check_tables(pool: &SqlitePool) -> Result<(), String> {
    sqlx::query("select 1 from connections limit 1")
        .fetch_optional(pool)
        .await
        .map(|_| ())
        .map_err(|e| format!("relay.db has no connections table yet ({e})"))
}

/// What modules are told of the saved serial connections (`core.serial_connections`).
pub struct SavedLinks(pub SqlitePool);

impl SerialConnections for SavedLinks {
    fn list(&self) -> BoxFuture<'_, Option<Vec<SavedSerial>>> {
        Box::pin(async move {
            let rows = sqlx::query("select id, name, traffic, settings from connections where kind = 'serial' order by lower(name)").fetch_all(&self.0).await;
            let rows = rows.map_err(|e| tracing::warn!("connections: the database could not be used: {e}")).ok()?;
            Some(rows.iter().map(|r| {
                let settings: Value = serde_json::from_str(&r.get::<String, _>("settings")).unwrap_or(Value::Null);
                SavedSerial { id: r.get("id"), name: r.get("name"), traffic: r.get("traffic"), link: settings["link"].clone() }
            }).collect())
        })
    }
}

pub struct Connections {
    pub acc: Arc<Accounts>,
    pub pool: SqlitePool,
    pub net: Net,
    pub modules: Arc<Modules>,
    /// For the machine's secret key.
    pub settings: Arc<relay_config::Settings>,
}

impl Connections {
    fn classes(&self) -> Vec<&'static str> {
        netroute::classes(&self.modules).iter().map(|c| c.id).collect()
    }

    /// A row as saved, with the password opened.
    fn row(&self, r: &sqlx::sqlite::SqliteRow) -> Value {
        let mut settings: Value = serde_json::from_str(&r.get::<String, _>("settings")).unwrap_or_else(|_| json!({}));
        if let Some(m) = settings["mqtt"].as_object_mut() {
            let sealed = m.get("password").and_then(Value::as_str).unwrap_or("").to_owned();
            let opened = self.settings.secretbox().unseal(&sealed, MQTT_SEAL).unwrap_or_default();
            m.insert("password".into(), json!(opened));
        }
        json!({"id": r.get::<i64, _>("id"), "name": r.get::<String, _>("name"), "kind": r.get::<String, _>("kind"),
               "traffic": r.get::<String, _>("traffic"), "settings": settings,
               "created_at": r.get::<String, _>("created_at"), "updated_at": r.get::<String, _>("updated_at")})
    }

    fn pack(&self, settings: &Settings) -> Result<String, Refused> {
        let mut stored = settings.to_json();
        if let Settings::Mqtt(m) = settings {
            let sealed = if m.password.is_empty() {
                String::new()
            } else {
                self.settings.secretbox().seal(&m.password, MQTT_SEAL).map_err(|_| Refused(500, "The password could not be sealed, so nothing was saved.".to_owned()))?
            };
            stored["mqtt"]["password"] = json!(sealed);
        }
        Ok(sorted(&stored).to_string())
    }

    async fn get(&self, cid: i64) -> Result<Option<Value>, Refused> {
        Ok(sqlx::query("select * from connections where id = ?").bind(cid).fetch_optional(&self.pool).await?.map(|r| self.row(&r)))
    }

    async fn listing(&self) -> Result<Vec<Value>, Refused> {
        Ok(sqlx::query("select * from connections order by lower(name)").fetch_all(&self.pool).await?.iter().map(|r| self.row(r)).collect())
    }

    async fn taken(tx: &mut SqliteConnection, name: &str, except: Option<i64>) -> Result<bool, Refused> {
        let rows = sqlx::query("select id, name from connections").fetch_all(tx).await?;
        Ok(rows.iter().any(|r| text::same_name(&r.get::<String, _>("name"), name) && Some(r.get::<i64, _>("id")) != except))
    }

    /// The saved MQTT password's sealed text, when this computer cannot open it.
    async fn unopened(&self, cid: i64) -> Result<Option<String>, Refused> {
        let row = sqlx::query("select settings from connections where id = ?").bind(cid).fetch_optional(&self.pool).await?;
        let stored: Value = row.and_then(|r| serde_json::from_str(&r.get::<String, _>("settings")).ok()).unwrap_or(Value::Null);
        let sealed = stored["mqtt"]["password"].as_str().unwrap_or("");
        Ok((!sealed.is_empty() && self.settings.secretbox().unseal(sealed, MQTT_SEAL).is_none()).then(|| sealed.to_owned()))
    }

    /// Save a new connection (`cid` None) or change one.
    async fn save(&self, raw: &Value, cid: Option<i64>) -> Result<Value, Refused> {
        let kept = match cid {
            Some(cid) => {
                let old = self.get(cid).await?.ok_or_else(|| refuse("no_connection"))?;
                old["settings"]["mqtt"]["password"].as_str().map(str::to_owned)
            }
            None => None,
        };
        let new = clean(raw, &self.classes(), kept.as_deref())?;
        let mut packed = self.pack(&new.settings)?;
        // A password this computer cannot open reads as empty: a change that gives no new one keeps the sealed text.
        if let (Some(cid), Settings::Mqtt(m)) = (cid, &new.settings) {
            if m.password.is_empty() && raw["mqtt"].get("password").is_none() {
                if let Some(sealed) = self.unopened(cid).await? {
                    let mut stored: Value = serde_json::from_str(&packed).unwrap_or_else(|_| json!({}));
                    stored["mqtt"]["password"] = json!(sealed);
                    packed = sorted(&stored).to_string();
                }
            }
        }
        // Taking the write lock first keeps two operators from both passing the name check.
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        if cid.is_none() && sqlx::query("select count(*) n from connections").fetch_one(&mut *tx).await?.get::<i64, _>("n") >= MAX_CONNECTIONS {
            return Err(refuse("too_many"));
        }
        if Self::taken(&mut tx, &new.name, cid).await? {
            return Err(refuse("exists"));
        }
        let now = relay_auth::now();
        let id = match cid {
            Some(cid) => {
                sqlx::query("update connections set name = ?, kind = ?, traffic = ?, settings = ?, updated_at = ? where id = ?")
                    .bind(&new.name).bind(new.settings.kind()).bind(&new.traffic).bind(packed).bind(now).bind(cid).execute(&mut *tx).await?;
                cid
            }
            None => sqlx::query("insert into connections (name, kind, traffic, settings, created_at, updated_at) values (?, ?, ?, ?, ?, ?)")
                .bind(&new.name).bind(new.settings.kind()).bind(&new.traffic).bind(packed).bind(&now).bind(&now).execute(&mut *tx).await?.last_insert_rowid(),
        };
        tx.commit().await?;
        self.get(id).await?.ok_or_else(|| refuse("no_connection"))
    }

    async fn remove(&self, cid: i64) -> Result<Value, Refused> {
        let old = self.get(cid).await?.ok_or_else(|| refuse("no_connection"))?;
        sqlx::query("delete from connections where id = ?").bind(cid).execute(&self.pool).await?;
        Ok(old)
    }

    /// Try settings as typed (nothing is saved) over a handle of their own.
    async fn test(&self, raw: &Value, probe: &Value, cid: Option<i64>) -> Result<Value, Refused> {
        let kept = match cid {
            Some(cid) => self.get(cid).await?.and_then(|c| c["settings"]["mqtt"]["password"].as_str().map(str::to_owned)),
            None => None,
        };
        let new = clean(raw, &self.classes(), kept.as_deref())?;
        let net = self.net.clone();
        Ok(match new.settings {
            Settings::Mqtt(m) => {
                let client = mqtt::Client::new(*m, net, &new.traffic);
                client.start().await;
                let out = test_mqtt(&client).await;
                client.close().await;
                out
            }
            Settings::Serial(settings) => {
                let link = serial::Link::new(settings, net, &new.traffic);
                link.start().await;
                let out = test_serial(&link, probe).await;
                link.close().await;
                out
            }
            Settings::Modbus(settings, m) => {
                let link = Arc::new(serial::Link::new(settings, net, &new.traffic));
                link.start().await;
                let out = test_modbus(&modbus::Client::new(Arc::clone(&link), m), probe).await;
                link.close().await;
                out
            }
        })
    }
}

fn no(detail: impl Into<String>) -> Value {
    json!({"ok": false, "detail": detail.into()})
}

fn yes(detail: impl Into<String>) -> Value {
    json!({"ok": true, "detail": detail.into()})
}

fn or_could_not(error: String) -> Value {
    no(if error.is_empty() { "Could not connect.".to_owned() } else { error })
}

/// Bytes a device sent, as text an operator can read: printable characters, `\r` and `\n`, the rest as `\xNN`.
pub fn shown(data: &[u8]) -> String {
    data.iter()
        .take(200)
        .map(|&b| match b {
            32..=126 => char::from(b).to_string(),
            13 => "\\r".to_owned(),
            10 => "\\n".to_owned(),
            9 => "\\t".to_owned(),
            0 => "\\0".to_owned(),
            _ => format!("\\x{b:02x}"),
        })
        .collect()
}

/// What to send, as typed: text or a number.
fn typed(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) if n.as_f64() != Some(0.0) => n.to_string(),
        _ => String::new(),
    }
}

async fn test_serial(link: &serial::Link, probe: &Value) -> Value {
    if !link.settle(TEST_WAIT).await {
        return or_could_not(link.state().last_error);
    }
    let send = typed(&probe["send"]);
    if send.is_empty() {
        return yes(if link.settings().kind() == "udp" { "The UDP socket opened. UDP has no connection, so nothing was sent." } else { "Connected." });
    }
    let named = |key: &str| probe[key].as_str().filter(|s| !s.is_empty());
    let end = serial::terminator(named("terminator").unwrap_or("cr")).unwrap_or(b"\r");
    let until = serial::terminator(named("until").or(named("terminator")).unwrap_or("cr")).unwrap_or(b"\r");
    let mut data = send.into_bytes();
    data.truncate(200);
    data.extend_from_slice(end);
    match link.request(&data, &[until], ANSWER_WAIT, serial::BUFFER_MAX).await {
        Ok(reply) => {
            let hex: Vec<String> = reply.iter().take(200).map(|b| format!("{b:02x}")).collect();
            json!({"ok": true, "detail": "The device answered.", "reply": shown(&reply), "hex": hex.join(" ")})
        }
        Err(e) => no(e.0),
    }
}

async fn test_modbus(client: &modbus::Client, probe: &Value) -> Value {
    if !client.link().settle(TEST_WAIT).await {
        return or_could_not(client.link().state().last_error);
    }
    let address = match &probe["address"] {
        Value::Null => Some(0),
        Value::String(s) if s.is_empty() => Some(0),
        Value::String(s) => s.trim().parse::<i64>().ok(),
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
        _ => None,
    };
    let Some(address) = address else { return no("The address to read must be a number.") };
    let Ok(at) = u16::try_from(address) else { return no("A Modbus address is 0 to 65535.") };
    match client.read_holding_registers(at, 1, None).await {
        Ok(values) => json!({"ok": true, "detail": format!("The device answered: register {address} is {}.", values.first().copied().unwrap_or(0)), "values": values}),
        Err(e) if e.code.is_some() => yes(format!("The device answered, but not with a value: {}", e.message)),
        Err(e) => no(e.message),
    }
}

async fn test_mqtt(client: &mqtt::Client) -> Value {
    if !client.settle(TEST_WAIT).await {
        return or_could_not(client.state().last_error);
    }
    let topic = format!("relay/test/{:012x}", rand::random::<u64>() & 0xffff_ffff_ffff);
    let (tx, rx) = tokio::sync::oneshot::channel();
    let tx = std::sync::Mutex::new(Some(tx));
    let handler: mqtt::Handler = Arc::new(move |_, _, _| {
        if let Some(tx) = tx.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take() {
            let _ = tx.send(());
        }
    });
    let sent = match client.subscribe(&topic, 1, handler).await {
        Ok(()) => client.publish(&topic, b"relay", 1, false).await,
        Err(e) => Err(e),
    };
    let out = match sent {
        Err(e) => no(format!("Connected, but the broker would not take a test message: {e}")),
        Ok(()) => match tokio::time::timeout(ANSWER_WAIT, rx).await {
            Ok(Ok(())) => yes("Connected, and the broker passed a test message back."),
            _ => no("Connected, but the broker did not pass a test message back. Check its access rules."),
        },
    };
    let _ = client.unsubscribe(&topic).await;
    out
}

// ------------------------------------------------------------------------------------------------------------------ handlers
type St = State<Arc<Connections>>;

async fn guard(acc: &Accounts, conn: Ext, headers: &axum::http::HeaderMap, perm: &'static str) -> Result<crate::accounts::Caller, Response> {
    acc.caller(headers, conn.map(|c| c.0), Some(perm)).await
}

async fn list(State(ctx): St, conn: Ext, req: Request) -> Response {
    if let Err(r) = guard(&ctx.acc, conn, req.headers(), "connections.view").await {
        return r;
    }
    let rows = match ctx.listing().await {
        Ok(rows) => rows,
        Err(e) => return e.into_response(),
    };
    let rows: Vec<Value> = rows.into_iter().map(|c| {
        let mut c = public(c);
        c["state"] = Value::Null;
        c
    }).collect();
    let mut traffic = ctx.classes();
    traffic.sort_unstable();
    Json(json!({"connections": rows, "serial_ports": serial::list_ports().await, "kinds": KINDS, "traffic": traffic})).into_response()
}

async fn add(State(ctx): St, conn: Ext, req: Request) -> Response {
    let who = match guard(&ctx.acc, conn, req.headers(), "connections.manage").await {
        Ok(w) => w,
        Err(r) => return r,
    };
    let body = match body_of(req).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    match ctx.save(&body, None).await {
        Ok(c) => {
            let summary = format!("Added the {} connection {}", c["kind"].as_str().unwrap_or(""), c["name"].as_str().unwrap_or(""));
            ctx.acc.record(&who, "connection.add", &summary, &c["id"].to_string(), None).await;
            Json(json!({"connection": public(c)})).into_response()
        }
        Err(e) => e.into_response(),
    }
}

async fn test(State(ctx): St, conn: Ext, req: Request) -> Response {
    if let Err(r) = guard(&ctx.acc, conn, req.headers(), "connections.manage").await {
        return r;
    }
    let body = match body_of(req).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    match ctx.test(&body["connection"], &body["probe"], body["id"].as_i64()).await {
        Ok(out) => Json(out).into_response(),
        Err(e) => e.into_response(),
    }
}

async fn change(State(ctx): St, Path(cid): Path<String>, conn: Ext, req: Request) -> Response {
    let who = match guard(&ctx.acc, conn, req.headers(), "connections.manage").await {
        Ok(w) => w,
        Err(r) => return r,
    };
    let Ok(cid) = cid.parse::<i64>() else { return detail(StatusCode::UNPROCESSABLE_ENTITY.as_u16(), "That request is not valid.") };
    let body = match body_of(req).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    match ctx.save(&body, Some(cid)).await {
        Ok(c) => {
            let summary = format!("Changed the connection {}", c["name"].as_str().unwrap_or(""));
            ctx.acc.record(&who, "connection.change", &summary, &cid.to_string(), None).await;
            Json(json!({"connection": public(c)})).into_response()
        }
        Err(e) => e.into_response(),
    }
}

async fn remove(State(ctx): St, Path(cid): Path<String>, conn: Ext, req: Request) -> Response {
    let who = match guard(&ctx.acc, conn, req.headers(), "connections.manage").await {
        Ok(w) => w,
        Err(r) => return r,
    };
    let Ok(cid) = cid.parse::<i64>() else { return detail(422, "That request is not valid.") };
    match ctx.remove(cid).await {
        Ok(old) => {
            let summary = format!("Removed the connection {}", old["name"].as_str().unwrap_or(""));
            ctx.acc.record(&who, "connection.remove", &summary, &cid.to_string(), None).await;
            Json(json!({"ok": true})).into_response()
        }
        Err(e) => e.into_response(),
    }
}

pub fn routes(state: Connections) -> Router {
    Router::new()
        .route("/api/admin/connections", get(list).post(add))
        .route("/api/admin/connections/test", post(test))
        .route("/api/admin/connections/{connection_id}", post(change).delete(remove))
        .with_state(Arc::new(state))
}
