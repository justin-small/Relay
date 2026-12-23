//! The stream-mix report (#149, #604), the Rust form of `app/mixreport.py`: while the stream mix carries sound, one row a second
//! of loudness, true peak, correlation and octave levels, saved per service, and a verdict on it afterwards. The maths is a
//! loudness probe in `relay-bus`; this saves its rows and judges them.
//!
//! Files: `<state folder>/mixreports/<session>.jsonl`, a header line then one JSON row per second.

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use relay_bus::analysis::loudness::Row;
use relay_bus::{ProbeHub, ProbeSpec};
use serde_json::{json, Map, Value};

use crate::bus::AudioBus;

pub const OCTAVE_LABELS: [&str; 10] = ["31", "63", "125", "250", "500", "1k", "2k", "4k", "8k", "16k"];
const MAX_FILES: usize = 100;
/// A file stops growing after six hours of sound, one row a second. The sound-level log stops at the same size.
pub(crate) const MAX_ROWS: usize = 3600 * 6;
/// What starts the id of a file of sound heard with no captions session running.
pub(crate) const DAY_PREFIX: &str = "day-";
const SERIES_POINTS: usize = 600;
const BASS_HEAVY_DB: f64 = 8.0;
const THIN_DB: f64 = -12.0;
const WANDER_LU: f64 = 12.0;

/// Year, month, day, hour, minute, second of a Unix time in the zone Relay writes times in.
pub type Zone = fn(f64) -> [u32; 6];

fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

fn number(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok(),
        Value::Bool(b) => Some(f64::from(u8::from(*b))),
        _ => None,
    }
    .filter(|n: &f64| !n.is_nan())
}

fn r1(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}

/// The saved setting, whatever was written: lanes inside the bus, numbers inside their ranges.
pub fn normalize(raw: &Value) -> Value {
    let lane = |k: &str, d: i64| number(&raw[k]).map_or(d, |n| (n.trunc() as i64).clamp(1, AudioBus::lane_count()));
    let num = |k: &str, lo: f64, hi: f64, d: f64| number(&raw[k]).map_or(d, |n| r1(n.clamp(lo, hi)));
    json!({
        "enabled": truthy(&raw["enabled"]),
        "left": lane("left", 1),
        "right": lane("right", 2),
        "silence_dbfs": num("silence_dbfs", -90.0, -10.0, -50.0),
        "target_lufs": num("target_lufs", -40.0, -5.0, -16.0),
        "tolerance_lu": num("tolerance_lu", 0.5, 10.0, 2.0),
        "peak_limit_dbfs": num("peak_limit_dbfs", -20.0, 0.0, -1.0),
        "rehearsal": truthy(&raw["rehearsal"]),
    })
}

/// A number as the report's sentences write it: always with a decimal point.
fn said(v: f64) -> String {
    if v.fract() == 0.0 {
        format!("{v:.1}")
    } else {
        v.to_string()
    }
}

fn energy_mean(values: &[f64]) -> f64 {
    10.0 * (values.iter().map(|v| 10f64.powf(v / 10.0)).sum::<f64>() / values.len() as f64).log10()
}

fn max_of(values: &[f64]) -> Option<f64> {
    values.iter().copied().reduce(f64::max)
}

/// The numbers and verdicts for a list of rows. Every verdict is `{check, status: pass|warn|fail, text}`.
pub fn judge(rows: &[Value], cfg: &Value) -> Value {
    let cfg = normalize(cfg);
    let set = |k: &str| cfg[k].as_f64().unwrap_or_default();
    let mut out = Map::new();
    out.insert("seconds".into(), json!(rows.len()));
    out.insert("oct_labels".into(), json!(OCTAVE_LABELS));
    if rows.is_empty() {
        out.insert("verdicts".into(), json!([{"check": "Sound", "status": "warn", "text": "No sound was recorded."}]));
        out.insert("overall".into(), json!("warn"));
        return Value::Object(out);
    }
    let column = |k: &str| rows.iter().filter_map(|r| r[k].as_f64()).collect::<Vec<_>>();
    let (ms, ss, cos) = (column("m"), column("s"), column("co"));
    let peaks: Vec<f64> = rows.iter().filter_map(|r| r["tp"].as_f64().or_else(|| r["pk"].as_f64())).collect();
    // The programme loudness is the meter's own running value (exact BS.1770 gating) at the last row.
    let last = |k: &str| rows.iter().rev().find_map(|r| r[k].as_f64());
    let integrated = last("i");
    let correlation = (!cos.is_empty()).then(|| cos.iter().sum::<f64>() / cos.len() as f64);
    out.insert("integrated_lufs".into(), json!(integrated));
    out.insert("loudness_range".into(), json!(last("lra")));
    out.insert("loudest_momentary".into(), json!(max_of(&ms).map(r1)));
    out.insert("max_short_term".into(), json!(max_of(&ss).map(r1)));
    out.insert("peak_dbfs".into(), json!(max_of(&peaks).map(r1)));
    out.insert("correlation".into(), json!(correlation.map(|c| (c * 100.0).round() / 100.0)));
    let octs: Vec<Vec<f64>> = rows
        .iter()
        .filter_map(|r| r["oct"].as_array().filter(|o| o.len() == OCTAVE_LABELS.len()))
        .map(|o| o.iter().filter_map(Value::as_f64).collect::<Vec<_>>())
        .filter(|o| o.len() == OCTAVE_LABELS.len())
        .collect();
    let avg: Vec<f64> = if octs.is_empty() {
        Vec::new()
    } else {
        (0..OCTAVE_LABELS.len()).map(|i| r1(energy_mean(&octs.iter().map(|o| o[i]).collect::<Vec<_>>()))).collect()
    };
    out.insert("octaves".into(), json!(avg));

    let mut verdicts: Vec<(&str, &str, String)> = Vec::new();
    let (target, tolerance, limit) = (set("target_lufs"), set("tolerance_lu"), set("peak_limit_dbfs"));
    match integrated {
        None => verdicts.push(("Loudness", "warn", "Too quiet to measure the programme loudness.".into())),
        Some(i) => {
            let off = i - target;
            if off.abs() <= tolerance {
                verdicts.push(("Loudness", "pass", format!("{} LUFS integrated, within {} LU of the {} target.", said(i), said(tolerance), said(target))));
            } else {
                let status = if off.abs() <= 2.0 * tolerance { "warn" } else { "fail" };
                let word = if off > 0.0 { "louder" } else { "quieter" };
                verdicts.push(("Loudness", status, format!("{} LUFS integrated: {:.1} LU {word} than the {} target.", said(i), off.abs(), said(target))));
            }
        }
    }
    if let Some(top) = max_of(&peaks) {
        let over = peaks.iter().filter(|p| **p > limit).count();
        if over > 0 {
            let s = if over == 1 { "" } else { "s" };
            verdicts.push(("Peaks", if top >= 0.0 { "fail" } else { "warn" }, format!("True peak reached {} dBTP; {over} second{s} above {}.", said(top), said(limit))));
        } else {
            verdicts.push(("Peaks", "pass", format!("True peak {} dBTP, under the {} limit.", said(top), said(limit))));
        }
    }
    if ss.len() >= 10 {
        let spread = max_of(&ss).unwrap_or_default() - ss.iter().copied().reduce(f64::min).unwrap_or_default();
        let (status, end) = if spread > WANDER_LU { ("warn", ": the level wandered.") } else { ("pass", ".") };
        verdicts.push(("Consistency", status, format!("Short-term loudness ranged {spread:.1} LU{end}")));
    }
    if let Some(mean) = correlation {
        let negative = 100.0 * cos.iter().filter(|c| **c < 0.0).count() as f64 / cos.len() as f64;
        verdicts.push(if negative > 25.0 {
            ("Phase", "fail", format!("{negative:.0}% of the time left and right were out of phase: the mix may vanish in mono."))
        } else if negative > 10.0 {
            ("Phase", "warn", format!("{negative:.0}% of the time left and right were out of phase."))
        } else if mean > 0.98 {
            ("Phase", "pass", "The mix is effectively mono (left and right match).".into())
        } else {
            ("Phase", "pass", format!("Left and right agree (correlation {mean:.2})."))
        });
    }
    if avg.len() == OCTAVE_LABELS.len() {
        let tilt = energy_mean(&avg[0..3]) - energy_mean(&avg[3..7]);
        verdicts.push(if tilt > BASS_HEAVY_DB {
            ("Balance", "warn", format!("Bass heavy: the low octaves sit {tilt:.0} dB above the mids."))
        } else if tilt < THIN_DB {
            ("Balance", "warn", format!("Thin: the low octaves sit {:.0} dB under the mids.", -tilt))
        } else {
            ("Balance", "pass", "Low end and mids are in proportion.".into())
        });
    }
    let overall = if verdicts.iter().any(|v| v.1 == "fail") {
        "fail"
    } else if verdicts.iter().any(|v| v.1 == "warn") {
        "warn"
    } else {
        "pass"
    };
    out.insert("overall".into(), json!(overall));
    out.insert("verdicts".into(), verdicts.into_iter().map(|(check, status, text)| json!({"check": check, "status": status, "text": text})).collect());
    Value::Object(out)
}

/// The rows thinned to at most 600 for a graph: each point is the loudest in its stretch.
pub fn series(rows: &[Value]) -> Vec<Value> {
    let point = |r: &Value| json!({"t": r["t"], "m": r["m"], "s": r["s"], "pk": r["pk"]});
    if rows.len() <= SERIES_POINTS {
        return rows.iter().map(point).collect();
    }
    let step = rows.len() as f64 / SERIES_POINTS as f64;
    (0..SERIES_POINTS)
        .map(|i| {
            let chunk = &rows[(i as f64 * step) as usize..(((i + 1) as f64 * step) as usize).min(rows.len())];
            let chunk = if chunk.is_empty() { &rows[rows.len() - 1..] } else { chunk };
            let loud = |r: &Value| r["m"].as_f64().unwrap_or(-999.0);
            // The first of equals, as Python's `max`.
            point(chunk.iter().fold(&chunk[0], |top, r| if loud(r) > loud(top) { r } else { top }))
        })
        .collect()
}

pub fn csv_text(rows: &[Value], zone: Zone) -> String {
    let mut head: Vec<String> = ["time", "momentary_lufs", "short_term_lufs", "integrated_lufs", "sample_peak_dbfs", "true_peak_dbtp", "lr_correlation"]
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
    head.extend(OCTAVE_LABELS.iter().map(|l| format!("{l}_hz_dbfs")));
    head.push("rehearsal".to_owned());
    let mut out = head.join(",") + "\n";
    // Only numbers go into a cell, so a file edited by hand cannot put a formula in a spreadsheet.
    let cell = |v: &Value| if v.is_number() { v.to_string() } else { String::new() };
    for r in rows {
        let time = r["t"].as_f64().map_or_else(String::new, |t| {
            let [y, mo, d, h, mi, s] = zone(t);
            format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}:{s:02}")
        });
        let mut cells = vec![time];
        cells.extend(["m", "s", "i", "pk", "tp", "co"].iter().map(|k| cell(&r[*k])));
        cells.extend((0..OCTAVE_LABELS.len()).map(|i| cell(&r["oct"][i])));
        cells.push(if truthy(&r["r"]) { "1" } else { "0" }.to_owned());
        out.push_str(&cells.join(","));
        out.push('\n');
    }
    out
}

/// Whether `id` can name a saved session: no path in it.
pub fn valid_id(id: &str) -> bool {
    (1..=40).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// The file a moment belongs to: its id, when it started and what it is. The sound-level log files its services the same way.
pub(crate) fn session_for(service: &Service, zone: Zone, now: f64) -> (String, f64, &'static str) {
    if let Some(t) = service() {
        let [y, mo, d, h, mi, s] = zone(t);
        return (format!("{y:04}{mo:02}{d:02}-{h:02}{mi:02}{s:02}"), t, "Captions session");
    }
    let [y, mo, d, h, mi, s] = zone(now);
    let midnight = now.floor() - f64::from(h * 3600 + mi * 60 + s);
    (format!("{DAY_PREFIX}{y:04}{mo:02}{d:02}"), midnight, "No captions session running")
}

pub(crate) fn session_path(root: &Path, id: &str) -> PathBuf {
    root.join(format!("{id}.jsonl"))
}

/// The session files, with their ids. Names that could not be a session's are left out.
fn files(root: &Path) -> Vec<(String, PathBuf)> {
    let Ok(entries) = fs::read_dir(root) else { return Vec::new() };
    entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "jsonl"))
        .filter_map(|p| p.file_stem().and_then(|s| s.to_str()).map(str::to_owned).map(|id| (id, p)))
        .filter(|(id, _)| valid_id(id))
        .collect()
}

/// The saved sessions, newest first by when each started: an id is not a date, as `day-` ids sort after every service's.
pub fn list_sessions(root: &Path) -> Vec<Value> {
    let mut found: Vec<(f64, String, PathBuf, Value)> = files(root)
        .into_iter()
        .filter_map(|(id, path)| {
            let line = BufReader::new(fs::File::open(&path).ok()?).split(b'\n').next()?.ok()?;
            let head: Value = serde_json::from_slice(&line).ok()?;
            Some((head["started"].as_f64().unwrap_or_default(), id, path, head))
        })
        .collect();
    found.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    found
        .into_iter()
        .take(MAX_FILES)
        .filter_map(|(_, id, path, head)| {
            let rows = BufReader::new(fs::File::open(path).ok()?).split(b'\n').count().saturating_sub(1);
            let label = head["label"].as_str().unwrap_or("");
            Some(json!({"id": id, "started": head["started"], "label": label, "seconds": rows}))
        })
        .collect()
}

/// (header, rows) of a saved session, or `None` when there is no such one. Bad lines are skipped.
pub fn read_session(root: &Path, id: &str) -> Option<(Value, Vec<Value>)> {
    if !valid_id(id) {
        return None;
    }
    let mut lines = BufReader::new(fs::File::open(session_path(root, id)).ok()?).split(b'\n');
    let head: Value = serde_json::from_slice(&lines.next()?.ok()?).ok()?;
    let rows = lines.map_while(Result::ok).filter_map(|l| serde_json::from_slice::<Value>(&l).ok()).filter(Value::is_object).take(MAX_ROWS).collect();
    Some((head, rows))
}

pub(crate) fn private_dir(root: &Path) -> std::io::Result<()> {
    let mut make = fs::DirBuilder::new();
    make.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut make, 0o700);
    make.create(root)
}

pub(crate) fn prune(root: &Path) {
    let mut found: Vec<_> = files(root).into_iter().map(|(_, p)| (p.metadata().and_then(|m| m.modified()).ok(), p)).collect();
    found.sort_by_key(|f| std::cmp::Reverse(f.0));
    for (_, path) in found.into_iter().skip(MAX_FILES) {
        if let Err(e) = fs::remove_file(&path) {
            tracing::warn!("an old audio report was not removed: {e}");
        }
    }
}

/// When the captions session that is running now started, or `None` with none running.
pub type Service = Box<dyn Fn() -> Option<f64> + Send + Sync>;

#[derive(Default)]
struct State {
    config: Value,
    /// probe id, left lane, right lane
    probe: Option<(u64, i64, i64)>,
    /// The session the probe's integrated loudness belongs to.
    programme: Option<String>,
    session: Option<String>,
    rows: usize,
    latest: Option<Value>,
    error: &'static str,
    /// Dropped to end the thread that ticks.
    stop: Option<Sender<()>>,
}

/// Keeps a loudness probe on the stream mix's two lanes and saves the rows it writes, a second at a time.
pub struct Recorder {
    probes: ProbeHub,
    root: PathBuf,
    zone: Zone,
    service: Service,
    state: Mutex<State>,
}

impl Recorder {
    pub fn new(bus: &AudioBus, root: PathBuf, zone: Zone, service: Service) -> Arc<Self> {
        Arc::new(Self { probes: bus.probe_hub(), root, zone, service, state: Mutex::new(State { config: normalize(&Value::Null), ..State::default() }) })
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

    /// Open, move or close the probe to match the saved setting. Lanes that did not change keep the probe, so the programme's
    /// integrated loudness is not lost to a change of target or tolerance.
    pub fn apply(self: &Arc<Self>, cfg: &Value) {
        let cfg = normalize(cfg);
        let mut state = self.state();
        state.config = cfg.clone();
        if cfg["enabled"] != true {
            state.stop = None;
            self.close(&mut state);
            return;
        }
        if state.stop.is_none() {
            (state.session, state.rows, state.latest, state.programme, state.error) = (None, 0, None, None, "");
            let (stop, wait) = channel::<()>();
            let me = Arc::downgrade(self);
            let spawned = std::thread::Builder::new().name("relay-mixreport".to_owned()).spawn(move || {
                while wait.recv_timeout(Duration::from_secs(1)) == Err(RecvTimeoutError::Timeout) {
                    let Some(me) = me.upgrade() else { return };
                    me.tick(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64()));
                }
            });
            match spawned {
                Ok(_) => state.stop = Some(stop),
                Err(e) => tracing::error!("the stream-mix report did not start: {e}"),
            }
        }
        let (left, right) = (cfg["left"].as_i64().unwrap_or(1), cfg["right"].as_i64().unwrap_or(2));
        let silence = cfg["silence_dbfs"].as_f64().unwrap_or(-50.0);
        if let Some((id, l, r)) = state.probe {
            if (l, r) == (left, right) {
                if let Err(e) = self.probes.set_silence(id, silence) {
                    tracing::warn!("the stream-mix silence level was not changed: {e}");
                }
                return;
            }
        }
        self.close(&mut state);
        match self.probes.open(ProbeSpec::Loudness { left: left as usize, right: right as usize, silence_dbfs: silence }) {
            Ok(id) => state.probe = Some((id, left, right)),
            Err(e) => tracing::error!("the stream-mix meter did not open: {e}"),
        }
    }

    pub fn stop(&self) {
        let mut state = self.state();
        state.stop = None;
        self.close(&mut state);
    }

    fn close(&self, state: &mut State) {
        if let Some((id, ..)) = state.probe.take() {
            if let Err(e) = self.probes.close(id) {
                tracing::debug!("the stream-mix meter was already gone: {e}");
            }
        }
    }

    /// Take the rows the probe wrote since the last tick and save those where the mix carried sound.
    fn tick(&self, now: f64) {
        let Some((probe, ..)) = self.state().probe else { return };
        let Ok(fresh) = self.probes.take_rows(probe) else { return };
        let programme = self.session_for(now).0;
        {
            let mut state = self.state();
            let changed = state.programme.as_ref().is_some_and(|p| *p != programme);
            state.programme = Some(programme);
            if changed {
                // A new service: its integrated loudness starts from nothing.
                if let Err(e) = self.probes.reset(probe) {
                    tracing::warn!("the stream-mix meter was not reset: {e}");
                }
                return;
            }
        }
        self.record(&fresh, now);
    }

    /// Save the seconds of `fresh` that carried sound; the last one is the second that ends at `now`. Returns what was saved.
    pub fn record(&self, fresh: &[Row], now: f64) -> Vec<Value> {
        let rehearsal = truthy(&self.state().config["rehearsal"]);
        let mut saved = Vec::new();
        for (i, r) in fresh.iter().enumerate().filter(|(_, r)| r.sound) {
            let mut row = json!({
                "t": (now - (fresh.len() - 1 - i) as f64) as i64,
                "m": r.momentary.map(r1), "s": r.short_term.map(r1), "i": r.integrated.map(r1),
                "lra": r1(r.range_lu), "pk": r1(r.sample_peak_dbfs), "tp": r1(r.true_peak_dbtp),
                "co": r.correlation, "oct": r.octaves.map(r1),
            });
            if rehearsal {
                row["r"] = json!(1);
            }
            self.save(&row, now);
            saved.push(row);
        }
        saved
    }

    /// The file this moment belongs to: its id, when it started and what it is.
    fn session_for(&self, now: f64) -> (String, f64, &'static str) {
        session_for(&self.service, self.zone, now)
    }

    fn save(&self, row: &Value, now: f64) {
        let (id, started, label) = self.session_for(now);
        let mut state = self.state();
        state.latest = Some(row.clone());
        let write = |state: &mut State| -> std::io::Result<()> {
            private_dir(&self.root)?;
            let path = session_path(&self.root, &id);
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
                prune(&self.root);
            }
            Ok(())
        };
        state.error = match write(&mut state) {
            Ok(()) => "",
            Err(e) => {
                tracing::error!("the stream-mix report was not saved: {e}");
                "Could not save the report. Check the disk has room."
            }
        };
    }

    /// Whether a meter is open on the stream mix, so that no new row means no sound.
    pub fn listening(&self) -> bool {
        let s = self.state();
        s.stop.is_some() && s.probe.is_some()
    }

    pub fn status(&self) -> Value {
        let s = self.state();
        json!({"running": s.stop.is_some(), "session": s.session, "rows": s.rows, "latest": s.latest, "error": s.error, "labels": OCTAVE_LABELS})
    }
}
