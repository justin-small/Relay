//! The shared layout schema (`app/layout.py`, #421) as the cue pages use it: a grid of items, each with a place on the grid and a look. Items never
//! overlap: `place` keeps the first of two that would, moves the later one to the first free spot, or drops it when the grid is full. Nothing a browser
//! sends reaches a page as CSS: a colour is `#rrggbb`, a shape and an icon are from fixed lists.

use std::collections::HashSet;

use relay_core::text::squeeze;
use serde_json::{json, Map, Value};

pub const MAX_CELLS: i64 = 24;
const SHAPES: [&str; 4] = ["rounded", "rect", "pill", "circle"];
const ICONS: [&str; 12] = ["", "light", "mic", "cam", "star", "music", "cc", "clock", "arrow", "bell", "play", "stop"];
const LABEL_MAX: usize = 60;

/// A look's defaults: the cue page's colours (the page overrides some of them).
#[derive(Clone, Debug)]
pub struct Style {
    pub shape: &'static str,
    pub bg: &'static str,
    pub fg: &'static str,
    pub pressed: &'static str,
    pub icon: &'static str,
}

/// The layout schema's own defaults (`DEFAULT_STYLE`).
pub const DEFAULT_STYLE: Style = Style { shape: "rounded", bg: "#18181b", fg: "#fafafa", pressed: "#3f3f46", icon: "" };

/// Plain text on one line: whitespace squeezed, cut to `limit` characters, `""` for anything that is not a string.
pub fn text(value: &Value, limit: usize) -> String {
    value.as_str().map(|s| squeeze(s).chars().take(limit).collect()).unwrap_or_default()
}

fn is_color(s: &str) -> bool {
    s.len() == 7 && s.starts_with('#') && s[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

fn color(value: Option<&Value>, default: &str) -> String {
    match value.and_then(Value::as_str) {
        Some(s) if is_color(s) => s.to_lowercase(),
        _ => default.to_owned(),
    }
}

/// A whole number in `low..=high`; `default` for a boolean, a string or anything else that is not a number. A fraction is cut toward zero.
pub fn number(value: &Value, low: i64, high: i64, default: i64) -> i64 {
    let Value::Number(n) = value else { return default };
    let v = if let Some(i) = n.as_i64() {
        i
    } else if let Some(u) = n.as_u64() {
        i64::try_from(u).unwrap_or(i64::MAX)
    } else {
        n.as_f64().map_or(default, |f| f as i64)
    };
    v.clamp(low, high)
}

/// A look that is safe to put in a style attribute. `defaults` fills what `raw` lacks or gets wrong. The older lighting names (`color`, `text_color`) are
/// still read, so a page saved before #421 keeps its colours.
pub fn clean_style(raw: &Value, defaults: &Style) -> Value {
    let r = raw.as_object();
    let get = |k: &str| r.and_then(|o| o.get(k));
    let shape = get("shape").and_then(Value::as_str).filter(|s| SHAPES.contains(s)).unwrap_or(defaults.shape);
    let icon = get("icon").and_then(Value::as_str).filter(|s| ICONS.contains(s)).unwrap_or(defaults.icon);
    json!({
        "label": text(get("label").unwrap_or(&Value::Null), LABEL_MAX),
        "shape": shape,
        "bg": color(get("bg").or_else(|| get("color")), defaults.bg),
        "fg": color(get("fg").or_else(|| get("text_color")), defaults.fg),
        "pressed": color(get("pressed"), defaults.pressed),
        "icon": icon,
    })
}

pub fn clean_grid(cols: &Value, rows: &Value, default: (i64, i64)) -> (i64, i64) {
    (number(cols, 1, MAX_CELLS, default.0), number(rows, 1, MAX_CELLS, default.1))
}

fn free(taken: &HashSet<(i64, i64)>, x: i64, y: i64, w: i64, h: i64) -> bool {
    (x..x + w).all(|cx| (y..y + h).all(|cy| !taken.contains(&(cx, cy))))
}

fn first_free(taken: &HashSet<(i64, i64)>, cols: i64, rows: i64, w: i64, h: i64) -> Option<(i64, i64)> {
    (0..=rows - h).find_map(|y| (0..=cols - w).find(|x| free(taken, *x, y, w, h)).map(|x| (x, y)))
}

/// Each item with whole-cell `x`, `y`, `w`, `h` inside the grid and over no other item. An item that does not fit where it asks is moved to the first free
/// spot of its size, then of one cell; with no room left it is dropped. The item's other keys are kept as they are.
pub fn place(items: Vec<Map<String, Value>>, cols: i64, rows: i64) -> Vec<Map<String, Value>> {
    let mut out = Vec::new();
    let mut taken: HashSet<(i64, i64)> = HashSet::new();
    let null = Value::Null;
    for mut it in items {
        let mut w = number(it.get("w").unwrap_or(&null), 1, cols, 1);
        let mut h = number(it.get("h").unwrap_or(&null), 1, rows, 1);
        let mut x = number(it.get("x").unwrap_or(&null), 0, cols - w, 0);
        let mut y = number(it.get("y").unwrap_or(&null), 0, rows - h, 0);
        if !free(&taken, x, y, w, h) {
            let spot = match first_free(&taken, cols, rows, w, h) {
                Some(s) => s,
                None => {
                    w = 1;
                    h = 1;
                    match first_free(&taken, cols, rows, 1, 1) {
                        Some(s) => s,
                        None => continue,
                    }
                }
            };
            (x, y) = spot;
        }
        for cx in x..x + w {
            for cy in y..y + h {
                taken.insert((cx, cy));
            }
        }
        it.insert("x".into(), json!(x));
        it.insert("y".into(), json!(y));
        it.insert("w".into(), json!(w));
        it.insert("h".into(), json!(h));
        out.push(it);
    }
    out
}

/// A box given as a percentage of the page (left, top, width, height) as the nearest whole cells: how a lighting page saved with free placement (#379)
/// moves onto the grid. Halves go to the even cell, as Python's `round` does.
pub fn from_percent(x: &Value, y: &Value, w: &Value, h: &Value, cols: i64, rows: i64) -> (i64, i64, i64, i64) {
    let cell = |v: &Value, n: i64| (number(v, 0, 100, 0) as f64 / 100.0 * n as f64).round_ties_even() as i64;
    let (cx, cy) = (cell(x, cols).min(cols - 1), cell(y, rows).min(rows - 1));
    (cx, cy, 1.max((cols - cx).min(cell(w, cols))), 1.max((rows - cy).min(cell(h, rows))))
}
