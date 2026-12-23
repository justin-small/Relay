//! The lighting settings (`service.py`'s `clean_*`): up to eight programs (each one lighting program's connection) and up to twenty cue pages. `passwords`
//! is one sealed string holding `{program id: password}` as JSON, because config.json seals only top-level string fields. An existing `config.json` loads
//! unchanged, including one from before #484 (one program's fields flat beside the pages) and before #421 (a page with no grid of its own).

use std::collections::{BTreeMap, HashMap, HashSet};

use rand::RngCore;
use serde_json::{json, Map, Value};

use crate::backend;
use crate::layout::{self, Style};

pub const MAX_PAGES: usize = 20;
pub const MAX_CUES: usize = 200;
pub const MAX_PROGRAMS: usize = 8;
const MAX_RETIRED: usize = 64;
/// A cue button's look when nothing is set: the colours the cue pages had before #421.
pub const CUE_STYLE: Style = Style { shape: "rounded", bg: "#2b5fd9", fg: "#ffffff", pressed: "#5b8bff", icon: "" };
/// A new page's grid.
pub const GRID: (i64, i64) = (4, 3);
/// The grid a page saved with free placement (#379) moves onto: fine enough to keep its shape.
pub const FREE_GRID: (i64, i64) = (8, 6);

pub fn default_settings() -> Value {
    json!({"programs": [], "pages": []})
}

fn text(value: &Value, limit: usize) -> String {
    layout::text(value, limit)
}

/// `[A-Za-z0-9_.:\-]{1,64}`
pub fn is_id(s: &str) -> bool {
    (1..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b':' | b'-'))
}

/// `[a-z0-9_\-]{1,24}`
pub fn is_program_id(s: &str) -> bool {
    (1..=24).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit() || b.is_ascii_lowercase() || matches!(b, b'_' | b'-'))
}

/// A page's screen key is 128 bits as 32 lowercase hex digits.
pub fn is_key(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// `[A-Za-z0-9]([A-Za-z0-9.\-]{0,251}[A-Za-z0-9])?`
pub fn is_host(s: &str) -> bool {
    let b = s.as_bytes();
    let edge = |c: u8| c.is_ascii_alphanumeric();
    match b.len() {
        0 => false,
        1 => edge(b[0]),
        n if n <= 253 => edge(b[0]) && edge(b[n - 1]) && b.iter().all(|c| edge(*c) || matches!(c, b'.' | b'-')),
        _ => false,
    }
}

fn new_page_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..8].to_owned()
}

/// A page's screen key: 128 random bits, as 32 hex digits.
pub fn new_key() -> String {
    let mut bytes = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// (cols, rows, cues placed) for a page saved before #421, which has no grid of its own. A free page's buttons (x/y/fw/fh, percent of the page) go to the
/// nearest cells of FREE_GRID; a grid page's (w/h cell spans, laid out by the browser in reading order) go one after another into four columns, as many rows
/// as they need.
fn legacy_places(p: &Map<String, Value>, cues: Vec<Map<String, Value>>) -> (i64, i64, Vec<Map<String, Value>>) {
    let mut raws: HashMap<&str, &Map<String, Value>> = HashMap::new();
    for c in p.get("cues").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_object) {
        if let Some(id) = c.get("id").and_then(Value::as_str) {
            raws.insert(id, c);
        }
    }
    let empty = Map::new();
    let null = Value::Null;
    let raw_of = |c: &Map<String, Value>| *raws.get(c["id"].as_str().unwrap_or("")).unwrap_or(&&empty);
    if p.get("free") == Some(&Value::Bool(true)) {
        let (cols, rows) = FREE_GRID;
        let placed: Vec<Map<String, Value>> = cues
            .into_iter()
            .map(|mut c| {
                let r = raw_of(&c);
                let (x, y, w, h) = layout::from_percent(r.get("x").unwrap_or(&null), r.get("y").unwrap_or(&null), r.get("fw").unwrap_or(&json!(25)), r.get("fh").unwrap_or(&json!(20)), cols, rows);
                c.insert("x".into(), json!(x));
                c.insert("y".into(), json!(y));
                c.insert("w".into(), json!(w));
                c.insert("h".into(), json!(h));
                c
            })
            .collect();
        return (cols, rows, layout::place(placed, cols, rows));
    }
    let cols = GRID.0;
    let spans: Vec<Map<String, Value>> = cues
        .into_iter()
        .map(|mut c| {
            let r = raw_of(&c);
            let (w, h) = (layout::number(r.get("w").unwrap_or(&null), 1, cols, 1), layout::number(r.get("h").unwrap_or(&null), 1, layout::MAX_CELLS, 1));
            c.insert("x".into(), json!(0));
            c.insert("y".into(), json!(0));
            c.insert("w".into(), json!(w));
            c.insert("h".into(), json!(h));
            c
        })
        .collect();
    let placed = layout::place(spans, cols, layout::MAX_CELLS);
    let rows = placed.iter().map(|c| c["y"].as_i64().unwrap_or(0) + c["h"].as_i64().unwrap_or(0)).fold(GRID.1, i64::max);
    (cols, rows, placed)
}

/// Pages as `[{"id", "name", "key_on", "key", "cols", "rows", "cues": [{"id", "name", "x", "y", "w", "h", "style"}]}]`: bounded, unique page ids, a cue once
/// per page, laid out on the page's grid. A page's key is never taken from `raw` when `keys` (the saved ones, by page id) is given: only the key routes
/// change it.
pub fn clean_pages(raw: &Value, keys: Option<&HashMap<String, String>>) -> Vec<Value> {
    let mut out = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let null = Value::Null;
    for p in raw.as_array().into_iter().flatten().take(MAX_PAGES) {
        let Some(p) = p.as_object() else { continue };
        let name = text(p.get("name").unwrap_or(&null), 40);
        if name.is_empty() {
            continue;
        }
        let mut pid = p.get("id").and_then(Value::as_str).filter(|s| is_id(s)).unwrap_or("").to_owned();
        if pid.is_empty() || seen.contains(&pid) {
            pid = new_page_id();
        }
        seen.insert(pid.clone());
        let key = match keys {
            Some(k) => k.get(&pid).cloned().unwrap_or_default(),
            None => p.get("key").and_then(Value::as_str).unwrap_or("").to_owned(),
        };
        let key = if is_key(&key) { key } else { String::new() };
        let mut cues: Vec<Map<String, Value>> = Vec::new();
        let mut ids: HashSet<String> = HashSet::new();
        for c in p.get("cues").and_then(Value::as_array).into_iter().flatten().take(MAX_CUES) {
            let Some(c) = c.as_object() else { continue };
            let cid = c.get("id").and_then(Value::as_str).unwrap_or("").trim().to_owned();
            if !is_id(&cid) || ids.contains(&cid) {
                continue;
            }
            ids.insert(cid.clone());
            // Before #421 a cue kept its look flat on itself (label, shape, color, text_color).
            let style = layout::clean_style(&match c.get("style") {
                Some(s @ Value::Object(_)) => s.clone(),
                _ => Value::Object(c.clone()),
            }, &CUE_STYLE);
            let mut cue = Map::new();
            cue.insert("id".into(), json!(cid));
            let name = text(c.get("name").unwrap_or(&null), 60);
            cue.insert("name".into(), json!(if name.is_empty() { cid } else { name }));
            for k in ["x", "y", "w", "h"] {
                cue.insert(k.into(), c.get(k).cloned().unwrap_or(Value::Null));
            }
            cue.insert("style".into(), style);
            if let Some(kind) = c.get("kind").and_then(Value::as_str).filter(|k| matches!(*k, "button" | "slider")) {
                cue.insert("kind".into(), json!(kind));
            }
            if c.get("hold") == Some(&Value::Bool(true)) {
                cue.insert("hold".into(), json!(true));
            }
            cues.push(cue);
        }
        let (cols, rows, cues) = if p.contains_key("cols") || p.contains_key("rows") {
            let (cols, rows) = layout::clean_grid(p.get("cols").unwrap_or(&null), p.get("rows").unwrap_or(&null), GRID);
            (cols, rows, layout::place(cues, cols, rows))
        } else {
            legacy_places(p, cues)
        };
        out.push(json!({"id": pid, "name": name, "key_on": !key.is_empty() && p.get("key_on") == Some(&Value::Bool(true)), "key": key, "cols": cols, "rows": rows,
            "cues": cues.into_iter().map(Value::Object).collect::<Vec<_>>()}));
    }
    out
}

/// A float rounded to three places, as a JSON number.
fn fade_of(value: &Value) -> Value {
    match value {
        Value::Number(n) => match n.as_f64() {
            Some(f) if (0.0..=3600.0).contains(&f) => json!((f * 1000.0).round_ties_even() / 1000.0),
            _ => json!(""),
        },
        _ => json!(""),
    }
}

/// One lighting program's connection: `{"id", "name", "backend", "host", "port", "password", "functions", "console", "fade"}`.
pub fn clean_program(raw: &Value) -> Value {
    let r = raw.as_object().cloned().unwrap_or_default();
    let null = Value::Null;
    let backend = r.get("backend").and_then(Value::as_str).unwrap_or("");
    let host = r.get("host").and_then(Value::as_str).map(str::trim).filter(|h| is_host(h)).unwrap_or("");
    let port = match r.get("port") {
        Some(Value::Number(n)) => n.as_i64().filter(|p| (0..=65535).contains(p)).unwrap_or(0),
        _ => 0,
    };
    let password: String = r.get("password").and_then(Value::as_str).unwrap_or("").chars().take(200).collect();
    let console = r.get("console").and_then(Value::as_str).map(str::trim).filter(|c| (1..=8).contains(&c.len()) && c.bytes().all(|b| b.is_ascii_alphanumeric())).unwrap_or("EX");
    let pid = r.get("id").and_then(Value::as_str).filter(|s| is_program_id(s)).unwrap_or("");
    json!({"id": pid, "name": text(r.get("name").unwrap_or(&null), 40), "backend": if is_id(backend) { backend } else { "" }, "host": host, "port": port,
        "password": password, "functions": r.get("functions") == Some(&Value::Bool(true)), "console": console, "fade": fade_of(r.get("fade").unwrap_or(&null))})
}

/// Programs as a bounded list with unique ids; a program with no id gets one, and none has an empty name.
pub fn clean_programs(raw: &Value) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for item in raw.as_array().into_iter().flatten().take(MAX_PROGRAMS) {
        if !item.is_object() {
            continue;
        }
        let mut prog = clean_program(item);
        let id = prog["id"].as_str().unwrap_or("").to_owned();
        if id.is_empty() || seen.contains(&id) {
            #[allow(clippy::maybe_infinite_iter, reason = "`find` stops at the first free id, long before the range runs out")]
            let fresh = std::iter::once("main".to_owned()).chain((2..).map(|n| format!("p{n}"))).find(|i| !seen.contains(i)).unwrap_or_default();
            prog["id"] = json!(fresh);
        }
        seen.insert(prog["id"].as_str().unwrap_or("").to_owned());
        let kind = prog["backend"].as_str().and_then(backend::kind);
        let label = kind.map_or("", |k| k.label);
        let name = prog["name"].as_str().unwrap_or("");
        let name = if !name.is_empty() {
            name.to_owned()
        } else if !label.is_empty() {
            label.to_owned()
        } else if !prog["backend"].as_str().unwrap_or("").is_empty() {
            prog["backend"].as_str().unwrap_or("").to_owned()
        } else {
            "Lighting program".to_owned()
        };
        prog["name"] = json!(name);
        out.push(prog);
    }
    out
}

/// The `passwords` setting: one sealed string holding `{program id: password}` as JSON, or the object itself.
pub fn passwords(raw: &Value) -> BTreeMap<String, String> {
    let parsed;
    let d = match raw {
        Value::Object(o) => Some(o),
        Value::String(s) if !s.is_empty() => match serde_json::from_str::<Value>(s) {
            Ok(Value::Object(o)) => {
                parsed = o;
                Some(&parsed)
            }
            _ => None,
        },
        _ => None,
    };
    d.into_iter().flatten().filter_map(|(k, v)| v.as_str().filter(|v| !v.is_empty() && is_program_id(k)).map(|v| (k.clone(), v.chars().take(200).collect()))).collect()
}

/// The programs with each one's password put back in, for opening a backend. Before #484 the program's settings sat flat beside the pages; they become the
/// first program, "main".
pub fn runtime_programs(raw: &Value) -> Vec<Value> {
    let raw = if raw.is_object() { raw.clone() } else { json!({}) };
    let programs: Option<Value> = match raw.get("programs") {
        Some(p @ Value::Array(_)) => Some(p.clone()),
        _ if raw["backend"].as_str().is_some_and(|b| !b.is_empty()) => {
            let mut flat = raw.clone();
            flat["id"] = json!("main");
            Some(json!([flat]))
        }
        _ => None,
    };
    let saved = passwords(&raw["passwords"]);
    let programs = programs.unwrap_or(Value::Null);
    let mut out = clean_programs(&programs);
    let items: Vec<&Value> = programs.as_array().into_iter().flatten().filter(|i| i.is_object()).take(out.len()).collect();
    for (prog, item) in out.iter_mut().zip(items) {
        let sent = item["password"].as_str().unwrap_or("");
        let old = saved.get(item["id"].as_str().unwrap_or("")).map_or("", String::as_str);
        let chosen = if sent.is_empty() { old } else { sent };
        prog["password"] = json!(chosen.chars().take(200).collect::<String>());
    }
    out
}

/// `json.dumps(map, sort_keys=True)`: Python's separators and its `\uXXXX` for what is not ASCII, so a file Python wrote and one Rust wrote read the same.
fn dumps(map: &BTreeMap<String, String>) -> String {
    let quote = |s: &str| {
        let mut o = String::from("\"");
        for c in s.chars() {
            match c {
                '"' => o.push_str("\\\""),
                '\\' => o.push_str("\\\\"),
                '\n' => o.push_str("\\n"),
                '\r' => o.push_str("\\r"),
                '\t' => o.push_str("\\t"),
                '\u{8}' => o.push_str("\\b"),
                '\u{c}' => o.push_str("\\f"),
                c if (c as u32) < 0x20 || (c as u32) > 0x7e => {
                    let mut buf = [0u16; 2];
                    for u in c.encode_utf16(&mut buf) {
                        o.push_str(&format!("\\u{u:04x}"));
                    }
                }
                c => o.push(c),
            }
        }
        o.push('"');
        o
    };
    format!("{{{}}}", map.iter().map(|(k, v)| format!("{}: {}", quote(k), quote(v))).collect::<Vec<_>>().join(", "))
}

/// The stored form: `{"programs": [...], "passwords": "<sealed JSON>", "pages": [...]}`.
pub fn clean_settings(raw: &Value) -> Value {
    let programs = runtime_programs(raw);
    let pw: BTreeMap<String, String> = programs.iter().filter(|p| !p["password"].as_str().unwrap_or("").is_empty()).map(|p| (p["id"].as_str().unwrap_or("").to_owned(), p["password"].as_str().unwrap_or("").to_owned())).collect();
    let stripped: Vec<Value> = programs
        .into_iter()
        .map(|p| Value::Object(p.as_object().into_iter().flatten().filter(|(k, _)| *k != "password").map(|(k, v)| (k.clone(), v.clone())).collect()))
        .collect();
    let mut out = json!({"programs": stripped, "passwords": if pw.is_empty() { String::new() } else { dumps(&pw) }, "pages": clean_pages(&raw["pages"], None)});
    let bare = bare_of(&json!({"bare": raw["bare"], "programs": out["programs"]}));
    if !bare.is_empty() {
        out["bare"] = json!(bare);
    }
    let retired = retired_of(raw);
    if !retired.is_empty() {
        out["retired"] = json!(retired);
    }
    out
}

/// The program whose cues are known by their bare ids: the first one ever saved. It never passes to another program, so removing it
/// leaves its cues refused rather than meaning the next program's.
pub fn bare_of(settings: &Value) -> String {
    let saved = settings["bare"].as_str().filter(|s| is_program_id(s));
    saved.or_else(|| settings["programs"].as_array().and_then(|p| p.first()).and_then(|p| p["id"].as_str())).unwrap_or("").to_owned()
}

/// Ids of programs that were removed: never given to another, or the old one's cues would fire its cues.
pub fn retired_of(settings: &Value) -> Vec<String> {
    let all: Vec<String> = settings["retired"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|s| is_program_id(s)).map(str::to_owned).collect();
    all.iter().skip(all.len().saturating_sub(MAX_RETIRED)).cloned().collect()
}

/// (program id, the program's own cue id) for Relay's id of a cue: `<program>:<cue>` for a program other than the bare one, else a
/// cue of the bare program. `None` when the program it belonged to was removed.
pub fn route(settings: &Value, cue: &str) -> Option<(String, String)> {
    let bare = bare_of(settings);
    let has = |id: &str| settings["programs"].as_array().into_iter().flatten().any(|p| p["id"] == id);
    if let Some((head, rest)) = cue.split_once(':') {
        if head != bare && has(head) {
            return Some((head.to_owned(), rest.to_owned()));
        }
        if retired_of(settings).iter().any(|r| r == head) {
            return None;
        }
    }
    has(&bare).then(|| (bare.clone(), cue.to_owned()))
}

/// The programs as sent, each with an id that no removed program held: a new one gets one here.
pub fn with_fresh_ids(sent: Vec<Value>, current: &[Value], retired: &[String]) -> Vec<Value> {
    let mut taken: HashSet<String> = current.iter().chain(&sent).filter_map(|p| p["id"].as_str().map(str::to_owned)).chain(retired.iter().cloned()).collect();
    sent.into_iter()
        .map(|mut p| {
            let usable = p["id"].as_str().is_some_and(|id| is_program_id(id) && !retired.iter().any(|r| r == id));
            if p.is_object() && !usable {
                #[allow(clippy::maybe_infinite_iter, reason = "`find` stops at the first free id, long before the range runs out")]
                let fresh = std::iter::once("main".to_owned()).chain((2..).map(|n| format!("p{n}"))).find(|i| !taken.contains(i)).unwrap_or_default();
                taken.insert(fresh.clone());
                p["id"] = json!(fresh);
            }
            p
        })
        .collect()
}

/// A cue that is a level, which no button can press: as saved with the page, else (a page saved before the kind was) by QLC+'s ids.
pub fn is_slider(cue: &Value) -> bool {
    if let Some(kind) = cue["kind"].as_str() {
        return kind == "slider";
    }
    let id = cue["id"].as_str().unwrap_or("");
    let own = id.rsplit_once(':').map_or(id, |(_, own)| own);
    own == "gm" || own.strip_prefix(['s', 'm']).is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// What a read of the settings shows: no password and no key, only whether there is one.
pub fn public(settings: &Value) -> Value {
    let mut s = clean_settings(settings);
    let pw = passwords(&s["passwords"]);
    if let Some(o) = s.as_object_mut() {
        o.remove("passwords");
    }
    for prog in s["programs"].as_array_mut().into_iter().flatten() {
        let has = pw.contains_key(prog["id"].as_str().unwrap_or(""));
        prog["has_password"] = json!(has);
    }
    for p in s["pages"].as_array_mut().into_iter().flatten() {
        let key = p.as_object_mut().and_then(|o| o.remove("key")).unwrap_or(Value::Null);
        p["has_key"] = json!(key.as_str().is_some_and(|k| !k.is_empty()));
    }
    s
}

/// The id Relay uses for a program's own cue: bare for the first program (what pages saved before #484 hold), `<program>:<cue>` for the others, so two
/// programs can both have a cue "1".
pub fn cue_ref(program_id: &str, cue_id: &str, first: bool) -> String {
    if first {
        cue_id.to_owned()
    } else {
        format!("{program_id}:{cue_id}")
    }
}
