//! The sound-level log and the live loudness alerts (#149). While a meter hears something, one row a second of its A and C levels
//! is saved per service, with the plan item that was live, so a service can be reviewed and compared afterwards. The same tick
//! says when an operator's ceiling or floor has been passed for long enough to raise an alert.
//!
//! Files: `<state folder>/spllog/<session>.jsonl`, a header line then one JSON row per second.

use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use serde_json::{json, Map, Value};

use crate::mixreport::{self, Service, Zone, DAY_PREFIX, MAX_ROWS};

/// A meter hears nothing at or under this C level, in dB below full scale: an open input with nothing on it.
const SILENT_DBFS: f64 = -90.0;
const SERIES_POINTS: usize = 600;
/// How many services the week-to-week list reads.
const TREND_SESSIONS: usize = 26;
/// A second alert for the same thing waits at least this long.
const AGAIN_AFTER_S: f64 = 60.0;
/// A level that dips for less than this has not stopped being too loud.
const CLEAR_AFTER_S: f64 = 5.0;
const TITLE_MAX: usize = 120;

fn r1(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}

/// The saved setting, whatever was written.
pub fn normalize(raw: &Value) -> Value {
    let num = |k: &str, lo: f64, hi: f64, d: f64| raw[k].as_f64().filter(|n| n.is_finite()).map_or(d, |n| r1(n.clamp(lo, hi)));
    let on = |k: &str| raw[k].as_bool().unwrap_or(false);
    let button: String = raw["button"].as_str().unwrap_or("").chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')).take(64).collect();
    json!({
        "log": on("log"),
        "button": button,
        "after_s": num("after_s", 1.0, 600.0, 10.0).trunc() as i64,
        "weighting": if raw["weighting"] == "c" { "c" } else { "a" },
        "spl": on("spl"),
        "quiet": on("quiet"),
        "quiet_lufs": num("quiet_lufs", -60.0, -5.0, -30.0),
        "clip": on("clip"),
    })
}

/// One condition being watched: how long it has held, and when it last raised an alert.
#[derive(Debug, Default, Clone)]
pub struct Watch {
    since: Option<f64>,
    last_over: f64,
    raised: bool,
    alerted_at: Option<f64>,
}

impl Watch {
    /// Feed one look. `true` once when `over` has held for `after` seconds; not again until it has cleared.
    pub fn step(&mut self, over: bool, now: f64, after: f64) -> bool {
        if !over {
            if now - self.last_over >= CLEAR_AFTER_S {
                self.since = None;
                self.raised = false;
            }
            return false;
        }
        self.last_over = now;
        let since = *self.since.get_or_insert(now);
        // `after` seconds of looks, a second apart: the first look is already one of them.
        if self.raised || now - since + 1.0 < after || self.alerted_at.is_some_and(|t| now - t < AGAIN_AFTER_S) {
            return false;
        }
        self.raised = true;
        self.alerted_at = Some(now);
        true
    }
}

#[derive(Default)]
struct State {
    session: Option<String>,
    rows: usize,
    error: &'static str,
    watches: HashMap<String, Watch>,
    /// What last raised an alert, for the page.
    said: Option<(f64, String)>,
}

/// What a tick sees.
pub struct Look<'a> {
    /// The saved `levels` setting.
    pub config: &'a Value,
    /// [`crate::metering::Metering::snapshots`].
    pub meters: &'a [Value],
    /// The stream-mix report's latest saved row, and its true-peak limit.
    pub mix: Option<&'a Value>,
    /// A meter is open on the stream mix ([`crate::mixreport::Recorder::listening`]), so no new row means no sound.
    pub mix_listening: bool,
    pub peak_limit_dbfs: f64,
    /// The plan item that is live, or empty.
    pub item: &'a str,
    pub rehearsal: bool,
}

pub struct SplLog {
    root: PathBuf,
    zone: Zone,
    service: Service,
    state: Mutex<State>,
}

impl SplLog {
    pub fn new(root: PathBuf, zone: Zone, service: Service) -> Arc<Self> {
        Arc::new(Self { root, zone, service, state: Mutex::new(State::default()) })
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn zone(&self) -> Zone {
        self.zone
    }

    pub fn status(&self) -> Value {
        let s = self.state();
        json!({"session": s.session, "rows": s.rows, "error": s.error,
               "alert": s.said.as_ref().map(|(t, w)| json!({"t": *t as i64, "why": w}))})
    }

    /// Save this second, and say why when an alert should be raised now. Writes a file: not for an async worker.
    pub fn tick(&self, look: &Look<'_>, now: f64) -> Option<String> {
        let cfg = normalize(look.config);
        if cfg["log"] == true {
            self.log(look, now);
        }
        self.watch(&cfg, look, now)
    }

    fn watch(&self, cfg: &Value, look: &Look<'_>, now: f64) -> Option<String> {
        let after = cfg["after_s"].as_f64().unwrap_or(10.0);
        let key = if cfg["weighting"] == "c" { "c_slow" } else { "a_slow" };
        let mut seen: Vec<(String, bool, f64, String)> = Vec::new();
        if cfg["spl"] == true {
            // Only a calibrated room meter gives a number a ceiling can be set against.
            for m in look.meters.iter().filter(|m| m["state"] == "ok" && m["kind"] == "room" && m["calibrated"] == true) {
                let (Some(id), Some(level), Some(limit)) = (m["id"].as_str(), m[key].as_f64(), m["limit_db"].as_f64()) else { continue };
                let why = format!("{} is over {limit} dB", m["name"].as_str().unwrap_or(id));
                seen.push((format!("spl:{id}"), level > limit, after, why));
            }
        }
        // A row older than a few seconds is from before the sound stopped: silent seconds write none.
        let mix = look.mix.filter(|r| r["t"].as_f64().is_some_and(|t| now - t < 3.0));
        if cfg["quiet"] == true {
            let floor = cfg["quiet_lufs"].as_f64().unwrap_or(-30.0);
            // Dead air during a service is as quiet as a stream gets.
            let dead = mix.is_none() && look.mix_listening && (self.service)().is_some();
            let quiet = dead || mix.and_then(|r| r["s"].as_f64()).is_some_and(|s| s < floor);
            seen.push(("quiet".to_owned(), quiet, after, format!("The stream mix is under {floor} LUFS")));
        }
        if cfg["clip"] == true {
            let clipped = mix.and_then(|r| r["tp"].as_f64()).is_some_and(|tp| tp > look.peak_limit_dbfs);
            seen.push(("clip".to_owned(), clipped, 1.0, "The stream mix is clipping".to_owned()));
        }
        let mut state = self.state();
        state.watches.retain(|k, _| seen.iter().any(|s| s.0 == *k));
        let mut raised = None;
        for (k, over, after, why) in seen {
            if state.watches.entry(k).or_default().step(over, now, after) {
                state.said = Some((now, why.clone()));
                raised = Some(why);
            }
        }
        raised
    }

    fn log(&self, look: &Look<'_>, now: f64) {
        let meters: Map<String, Value> = look
            .meters
            .iter()
            .filter(|m| m["state"] == "ok" && hears(m))
            .filter_map(|m| Some((m["id"].as_str()?.to_owned(), json!([m["a_slow"].as_f64()?, m["c_slow"].as_f64()?, u8::from(m["calibrated"] == true)]))))
            .collect();
        if meters.is_empty() {
            return;
        }
        let title: String = look.item.chars().filter(|c| !c.is_control()).take(TITLE_MAX).collect();
        let mut row = json!({"t": now as i64, "it": title, "m": meters});
        if look.rehearsal {
            row["r"] = json!(1);
        }
        self.save(&row, now);
    }

    fn save(&self, row: &Value, now: f64) {
        let (id, started, label) = mixreport::session_for(&self.service, self.zone, now);
        let mut state = self.state();
        let write = |state: &mut State| -> std::io::Result<()> {
            mixreport::private_dir(&self.root)?;
            let path = mixreport::session_path(&self.root, &id);
            let fresh = !path.exists();
            if state.session.as_ref() != Some(&id) {
                state.rows = if fresh { 0 } else { BufReader::new(fs::File::open(&path)?).split(b'\n').count().saturating_sub(1) };
                state.session = Some(id.clone());
            }
            if state.rows >= MAX_ROWS {
                return Ok(());
            }
            let mut text = String::new();
            if fresh {
                text = format!("{}\n", json!({"v": 1, "id": id, "started": started, "label": label}));
            }
            text.push_str(&format!("{row}\n"));
            fs::OpenOptions::new().create(true).append(true).open(&path)?.write_all(text.as_bytes())?;
            state.rows += 1;
            if fresh {
                mixreport::prune(&self.root);
            }
            Ok(())
        };
        state.error = match write(&mut state) {
            Ok(()) => "",
            Err(e) => {
                tracing::error!("the sound-level log was not saved: {e}");
                "Could not save the sound log. Check the disk has room."
            }
        };
    }
}

/// Whether a meter's input carries sound. A silent input reads 0 dB, or a level far under the offset.
fn hears(meter: &Value) -> bool {
    let offset = meter["calibration_db"].as_f64().unwrap_or(110.0);
    meter["c_slow"].as_f64().is_some_and(|c| c > 0.0 && c - offset > SILENT_DBFS)
}

/// Levels added up as energy: an average of decibels would read too low.
#[derive(Default)]
struct Sum {
    seconds: u64,
    a: f64,
    c: f64,
    max_a: f64,
    max_c: f64,
    over_warn: u64,
    over_limit: u64,
    uncalibrated: bool,
}

impl Sum {
    fn add(&mut self, v: &Value, warn: f64, limit: f64) {
        let (Some(a), Some(c)) = (v[0].as_f64(), v[1].as_f64()) else { return };
        self.seconds += 1;
        self.a += 10f64.powf(a / 10.0);
        self.c += 10f64.powf(c / 10.0);
        self.max_a = if self.seconds == 1 { a } else { self.max_a.max(a) };
        self.max_c = if self.seconds == 1 { c } else { self.max_c.max(c) };
        self.over_warn += u64::from(a > warn);
        self.over_limit += u64::from(a > limit);
        self.uncalibrated |= v[2] != 1;
    }

    fn leq(&self, total: f64) -> f64 {
        r1(10.0 * (total / self.seconds as f64).log10())
    }

    fn json(&self) -> Value {
        json!({"seconds": self.seconds, "leq_a": self.leq(self.a), "leq_c": self.leq(self.c), "max_a": r1(self.max_a), "max_c": r1(self.max_c),
               "over_warn_s": self.over_warn, "over_limit_s": self.over_limit, "calibrated": !self.uncalibrated})
    }
}

/// The name, warn and limit of a meter as it is set now; one that was removed keeps its id.
fn meter(config: &Value, id: &str) -> (String, f64, f64) {
    let m = config["meters"].as_array().into_iter().flatten().find(|m| m["id"] == id);
    let text = m.and_then(|m| m["name"].as_str()).unwrap_or(id).to_owned();
    let level = |k: &str, d: f64| m.and_then(|m| m[k].as_f64()).unwrap_or(d);
    (text, level("warn_db", 85.0), level("limit_db", 95.0))
}

fn meters_of(row: &Value) -> impl Iterator<Item = (&String, &Value)> {
    row["m"].as_object().into_iter().flatten()
}

/// Ids in the order first seen, each with what was added up for it.
fn sums<'a>(rows: impl Iterator<Item = &'a Value>, config: &Value) -> Vec<(String, Sum)> {
    let mut out: Vec<(String, Sum)> = Vec::new();
    for row in rows {
        for (id, v) in meters_of(row) {
            let at = out.iter().position(|(k, _)| k == id).unwrap_or_else(|| {
                out.push((id.clone(), Sum::default()));
                out.len() - 1
            });
            let (_, warn, limit) = meter(config, id);
            if let Some((_, sum)) = out.get_mut(at) {
                sum.add(v, warn, limit);
            }
        }
    }
    out
}

/// The plan items in the order they were live; seconds with none are one item with an empty title.
fn items(rows: &[Value]) -> Vec<String> {
    let mut seen: Vec<String> = Vec::new();
    for row in rows {
        let title = row["it"].as_str().unwrap_or("");
        if !seen.iter().any(|s| s == title) {
            seen.push(title.to_owned());
        }
    }
    seen
}

/// One service: each meter over the whole of it and per plan item, and a thinned A level for the graph. `config` is the meters' setting.
pub fn report(rows: &[Value], config: &Value) -> Value {
    let named = |found: Vec<(String, Sum)>| -> Vec<Value> {
        found
            .into_iter()
            .filter(|(_, s)| s.seconds > 0)
            .map(|(id, s)| {
                let mut out = s.json();
                out["name"] = json!(meter(config, &id).0);
                out["id"] = json!(id);
                out
            })
            .collect()
    };
    let by_item: Vec<Value> = items(rows)
        .into_iter()
        .map(|title| {
            let these = rows.iter().filter(|r| r["it"].as_str().unwrap_or("") == title);
            json!({"meters": named(sums(these, config)), "item": title})
        })
        .collect();
    json!({"seconds": rows.len(), "meters": named(sums(rows.iter(), config)), "items": by_item, "series": series(rows)})
}

/// At most 600 points: each is the loudest A level of each meter in its stretch.
fn series(rows: &[Value]) -> Vec<Value> {
    let size = rows.len().div_ceil(SERIES_POINTS).max(1);
    rows.chunks(size)
        .map(|chunk| {
            let mut loud: Map<String, Value> = Map::new();
            for (id, v) in chunk.iter().flat_map(meters_of) {
                let Some(a) = v[0].as_f64() else { continue };
                if loud.get(id).and_then(Value::as_f64).is_none_or(|top| a > top) {
                    loud.insert(id.clone(), json!(a));
                }
            }
            json!({"t": chunk.first().map_or(Value::Null, |r| r["t"].clone()), "a": loud})
        })
        .collect()
}

/// A text cell: quoted, and never read by a spreadsheet as a formula.
fn text_cell(s: &str) -> String {
    let guard = if s.starts_with(['=', '+', '-', '@', '\t', '\r']) { "'" } else { "" };
    format!("\"{guard}{}\"", s.replace('"', "\"\""))
}

fn num_cell(v: &Value) -> String {
    if v.is_number() {
        v.to_string()
    } else {
        String::new()
    }
}

/// Every second of a service, a line for each meter.
pub fn csv_seconds(rows: &[Value], config: &Value, zone: Zone) -> String {
    let mut out = "time,item,meter,a_slow_db,c_slow_db,calibrated,rehearsal\n".to_owned();
    for row in rows {
        let time = row["t"].as_f64().map_or_else(String::new, |t| {
            let [y, mo, d, h, mi, s] = zone(t);
            format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}:{s:02}")
        });
        for (id, v) in meters_of(row) {
            let cells = [
                time.clone(),
                text_cell(row["it"].as_str().unwrap_or("")),
                text_cell(&meter(config, id).0),
                num_cell(&v[0]),
                num_cell(&v[1]),
                u8::from(v[2] == 1).to_string(),
                u8::from(row["r"] == 1).to_string(),
            ];
            out.push_str(&cells.join(","));
            out.push('\n');
        }
    }
    out
}

/// The averages for each plan item, a line for each meter.
pub fn csv_items(rows: &[Value], config: &Value) -> String {
    let mut out = "item,meter,seconds,leq_a_db,leq_c_db,max_a_db,max_c_db,seconds_over_warn,seconds_over_limit,calibrated\n".to_owned();
    let report = report(rows, config);
    for item in report["items"].as_array().into_iter().flatten() {
        for m in item["meters"].as_array().into_iter().flatten() {
            let mut cells = vec![text_cell(item["item"].as_str().unwrap_or("")), text_cell(m["name"].as_str().unwrap_or(""))];
            cells.extend(["seconds", "leq_a", "leq_c", "max_a", "max_c", "over_warn_s", "over_limit_s"].iter().map(|k| num_cell(&m[*k])));
            cells.push(u8::from(m["calibrated"] == true).to_string());
            out.push_str(&cells.join(","));
            out.push('\n');
        }
    }
    out
}

/// The saved sessions, newest first. The last services also carry every meter's figures, rehearsal seconds left out; a `day-`
/// file of sound outside captions is listed without them, so it is not compared with the services.
pub fn trends(root: &Path, config: &Value) -> Vec<Value> {
    let mut services = 0;
    mixreport::list_sessions(root)
        .into_iter()
        .filter_map(|mut head| {
            let id = head["id"].as_str()?;
            if services == TREND_SESSIONS || id.starts_with(DAY_PREFIX) {
                return Some(head);
            }
            let (_, rows) = mixreport::read_session(root, id)?;
            services += 1;
            let kept: Vec<Value> = rows.into_iter().filter(|r| r["r"].is_null()).collect();
            head["meters"] = report(&kept, config)["meters"].clone();
            Some(head)
        })
        .collect()
}
