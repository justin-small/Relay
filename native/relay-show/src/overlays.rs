//! Broadcast overlay settings (`app/overlays.py`): validation, layout presets and named overlays. Pure rules.
//!
//! Every value lands in CSS or markup, so each one is an enum, a clamped number or a hex colour; anything else falls back to its
//! default rather than reaching the page (a hand-typed URL must never inject CSS). A saved overlay keeps only what differs from its
//! preset.

use relay_core::languages;
use serde_json::{json, Map, Value};

pub const NAME_MAX: usize = 60;
pub const ID_MAX: usize = 40;

const KEYS: [&str; 23] = [
    "preset", "stream", "building", "lang", "lang2", "lines", "font", "w", "h", "hold", "safe", "plate", "matte", "bg", "pos", "align", "maxw", "family", "edge", "color", "platec", "mode", "finals",
];

/// Every option with its default, in the order the page lists them (`labels` last).
pub fn defaults() -> Map<String, Value> {
    object(json!({
        "preset": "", "stream": "translation", "building": "", "lang": "", "lang2": "", "lines": 2, "font": 54, "w": 1920, "h": 1080, "hold": 4000, "safe": 5.0, "plate": 0.55,
        "matte": false, "bg": "transparent", "pos": "bottom", "align": "center", "maxw": 88, "family": "sans", "edge": "plate", "color": "FFFFFF", "platec": "000000",
        "mode": "rollup", "finals": false, "labels": true,
    }))
}

/// The four starting points the builder offers. A preset is only defaults; anything set alongside it wins.
pub fn presets() -> Map<String, Value> {
    object(json!({
        "lower": {"label": "Lower third", "pos": "bottom", "align": "center", "lines": 2, "font": 54, "maxw": 80, "edge": "plate", "plate": 0.6},
        "top": {"label": "Top strip", "pos": "top", "align": "center", "lines": 1, "font": 46, "maxw": 100, "edge": "plate", "plate": 0.75},
        "slate": {"label": "Accessibility slate", "pos": "middle", "align": "left", "lines": 6, "font": 84, "maxw": 100, "edge": "none", "plate": 0.0, "family": "hyper", "bg": "#000000", "hold": 0},
        "dual": {"label": "Two languages", "stream": "both", "pos": "bottom", "align": "center", "lines": 1, "font": 44, "maxw": 85, "edge": "plate", "plate": 0.6},
    }))
}

fn object(v: Value) -> Map<String, Value> {
    match v {
        Value::Object(m) => m,
        _ => Map::new(),
    }
}

/// Each language's own name, for the labels over two stacked feeds.
pub fn native_name(iso: &str) -> Option<&'static str> {
    Some(match iso {
        "en" => "English",
        "es" => "Español",
        "pt" => "Português",
        "fr" => "Français",
        "de" => "Deutsch",
        "it" => "Italiano",
        "ru" => "Русский",
        "zh" => "中文",
        "ja" => "日本語",
        "ko" => "한국어",
        "hi" => "हिन्दी",
        "id" => "Bahasa Indonesia",
        "vi" => "Tiếng Việt",
        "ar" => "العربية",
        "ne" => "नेपाली",
        "te" => "తెలుగు",
        "hmn" => "Hmoob",
        _ => return None,
    })
}

/// What the builder's preview plays (`/overlay?demo=1`), by ISO code; one not listed falls back to English.
pub fn samples(iso: &str) -> [&'static str; 4] {
    match iso {
        "es" => ["Buenos días, iglesia. Qué bueno estar juntos.", "Abran sus Biblias conmigo en Juan capítulo quince.", "Jesús dice: yo soy la vid y ustedes los pámpanos.", "El que permanece en mí da mucho fruto."],
        "fr" => ["Bonjour, église. Quelle joie d’être ensemble.", "Ouvrez vos Bibles avec moi à Jean chapitre quinze.", "Jésus dit : je suis le cep, vous êtes les sarments.", "Celui qui demeure en moi porte beaucoup de fruit."],
        "pt" => ["Bom dia, igreja. Que bom estarmos juntos.", "Abram suas Bíblias comigo em João capítulo quinze.", "Jesus diz: eu sou a videira, vocês são os ramos.", "Quem permanece em mim dá muito fruto."],
        "de" => ["Guten Morgen, Gemeinde. Wie schön, dass wir zusammen sind.", "Schlagt mit mir Johannes Kapitel fünfzehn auf.", "Jesus sagt: Ich bin der Weinstock, ihr seid die Reben.", "Wer in mir bleibt, bringt viel Frucht."],
        "ko" => ["좋은 아침입니다, 여러분. 함께하게 되어 기쁩니다.", "요한복음 15장을 함께 펴 주십시오.", "예수님은 나는 포도나무요 너희는 가지라고 하십니다.", "내 안에 거하는 자는 열매를 많이 맺습니다."],
        "zh" => ["弟兄姊妹早上好，很高兴我们聚在一起。", "请和我一起翻开约翰福音第十五章。", "耶稣说：我是葡萄树，你们是枝子。", "常在我里面的，就多结果子。"],
        "vi" => ["Chào buổi sáng, Hội Thánh. Thật vui khi được ở bên nhau.", "Hãy mở Kinh Thánh cùng tôi đến Giăng chương mười lăm.", "Chúa Giê-xu phán: Ta là cây nho, các ngươi là nhánh.", "Ai ở trong Ta thì kết nhiều quả."],
        _ => ["Good morning, church. It is so good to be together.", "Open your Bibles with me to John chapter fifteen.", "Jesus says, I am the vine and you are the branches.", "Whoever abides in me bears much fruit."],
    }
}

/// The fixed sentence for a refused overlay, by key.
pub fn message(key: &str) -> &'static str {
    match key {
        "name" => "Give the overlay a name.",
        "name_long" => "Keep the name to 60 characters.",
        "id" => "Use lowercase letters, numbers and hyphens for the link name.",
        "id_taken" => "Another overlay already uses that link name.",
        _ => "That overlay is not valid.",
    }
}

/// Python's `str(value)` for the JSON values an option can arrive as.
fn text_of(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Bool(true) => "True".to_owned(),
        Value::Bool(false) => "False".to_owned(),
        other => other.to_string(),
    }
}

/// Python's `float(value)`.
fn float_of(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::Bool(b) => Some(f64::from(u8::from(*b))),
        Value::String(s) => s.trim().parse::<f64>().ok(),
        _ => None,
    }
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Bool(b) => *b,
        other => matches!(text_of(other).trim().to_lowercase().as_str(), "1" | "true" | "yes" | "on"),
    }
}

fn one_of(v: &Value, allowed: &[&str]) -> Option<Value> {
    let val = text_of(v).trim().to_lowercase();
    allowed.contains(&val.as_str()).then(|| json!(val))
}

fn hex(s: &str) -> Option<&str> {
    let digits = s.strip_prefix('#').unwrap_or(s);
    (!digits.is_empty() && digits.bytes().all(|b| b.is_ascii_hexdigit())).then_some(digits)
}

/// One option checked; `None` when the value is not acceptable (the caller keeps the default).
fn clean_one(key: &str, raw: &Value) -> Option<Value> {
    if raw.is_null() {
        return None;
    }
    let int = |lo: i64, hi: i64| float_of(raw).filter(|f| f.is_finite()).map(|f| json!((f.trunc() as i64).clamp(lo, hi)));
    let float = |lo: f64, hi: f64| float_of(raw).filter(|f| !f.is_nan()).map(|f| json!((f.clamp(lo, hi) * 1000.0).round() / 1000.0));
    match key {
        "lines" => int(1, 12),
        "font" => int(8, 400),
        "w" | "h" => int(16, 8192),
        "hold" => int(0, 600_000),
        "maxw" => int(20, 100),
        "safe" => float(0.0, 45.0),
        "plate" => float(0.0, 1.0),
        "stream" => one_of(raw, &["translation", "transcription", "both"]),
        "pos" => one_of(raw, &["bottom", "middle", "top"]),
        "align" => one_of(raw, &["center", "left", "right"]),
        "family" => one_of(raw, &["sans", "serif", "rounded", "hyper", "mono"]),
        "edge" => one_of(raw, &["plate", "outline", "shadow", "none"]),
        "mode" => one_of(raw, &["rollup", "popon"]),
        "matte" | "finals" | "labels" => Some(json!(truthy(raw))),
        "color" | "platec" => hex(text_of(raw).trim()).filter(|d| d.len() == 6).map(|d| json!(d.to_ascii_uppercase())),
        // A building ref, or "" for the first building.
        "building" => {
            let val = text_of(raw).trim().to_owned();
            (val.is_empty() || val.strip_prefix("building:relay:").is_some_and(|id| !id.is_empty() && id.len() <= ID_MAX && id.bytes().all(|b| b.is_ascii_alphanumeric()))).then(|| json!(val))
        }
        "lang" | "lang2" => {
            let val = text_of(raw).trim().to_uppercase();
            (val.is_empty() || languages::is_target(&val)).then(|| json!(val))
        }
        "preset" => {
            let val = text_of(raw).trim().to_lowercase();
            (val.is_empty() || presets().contains_key(&val)).then(|| json!(val))
        }
        "bg" => {
            let val = text_of(raw).trim().to_owned();
            if val == "transparent" {
                return Some(json!(val));
            }
            if let Some(d) = hex(&val).filter(|d| matches!(d.len(), 3 | 4 | 6 | 8)) {
                return Some(json!(format!("#{}", d.to_ascii_uppercase())));
            }
            ((1..=20).contains(&val.len()) && val.bytes().all(|b| b.is_ascii_alphabetic())).then(|| json!(val))
        }
        _ => None,
    }
}

/// Only the recognised, valid options in `raw`, normalised.
pub fn clean(raw: &Map<String, Value>) -> Map<String, Value> {
    KEYS.iter().copied().chain(["labels"]).filter_map(|key| Some((key.to_owned(), clean_one(key, raw.get(key)?)?))).collect()
}

/// The full settings for one overlay: defaults, then the preset's, then whatever `raw` sets.
pub fn resolve(raw: &Map<String, Value>) -> Map<String, Value> {
    let given = clean(raw);
    let preset = given.get("preset").and_then(Value::as_str).and_then(|p| presets().get(p).and_then(Value::as_object).cloned()).unwrap_or_default();
    let mut out = defaults();
    for (k, v) in clean(&preset).into_iter().chain(given) {
        out.insert(k, v);
    }
    if out["mode"] == "popon" {
        out.insert("finals".to_owned(), json!(true)); // pop-on shows finished sentences only, by definition
    }
    out
}

/// `app/text.py` `slug`, with the overlay's limit and fallback.
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let cut: String = out.trim_matches('-').chars().take(ID_MAX).collect();
    match cut.trim_matches('-') {
        "" => "overlay".to_owned(),
        s => s.to_owned(),
    }
}

/// `[a-z0-9](?:[a-z0-9-]{0,38}[a-z0-9])?`
pub fn valid_id(id: &str) -> bool {
    let ends = |c: Option<char>| c.is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
    id.len() <= ID_MAX && ends(id.chars().next()) && ends(id.chars().last()) && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// A value Python's `str(x or "")` would give.
fn word(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null | Value::Bool(false)) => String::new(),
        Some(Value::Number(n)) if n.as_f64() == Some(0.0) => String::new(),
        Some(Value::Array(a)) if a.is_empty() => String::new(),
        Some(Value::Object(o)) if o.is_empty() => String::new(),
        Some(v) => text_of(v),
    }
}

/// A named overlay from the admin page, checked. `taken` holds the other overlays' ids; `oid` is this overlay's id when it is an
/// edit. The error is a key for [`message`].
pub fn validate(payload: &Map<String, Value>, taken: &[String], oid: Option<&str>) -> Result<Value, &'static str> {
    let name = word(payload.get("name")).trim().to_owned();
    if name.is_empty() {
        return Err("name");
    }
    if name.chars().count() > NAME_MAX {
        return Err("name_long");
    }
    let given = word(payload.get("id"));
    let typed = given.trim().to_lowercase();
    let mut wanted = if typed.is_empty() { oid.filter(|o| !o.is_empty()).map_or_else(|| slug(&name), str::to_owned) } else { typed };
    if !valid_id(&wanted) {
        return Err("id");
    }
    if taken.contains(&wanted) {
        if !given.is_empty() {
            return Err("id_taken");
        }
        let base: String = wanted.chars().take(ID_MAX - 3).collect();
        let mut n = 2;
        while taken.contains(&format!("{base}-{n}")) {
            n += 1;
        }
        wanted = format!("{base}-{n}");
    }
    let settings = payload.get("settings").and_then(Value::as_object).map_or_default(clean);
    Ok(json!({"id": wanted, "name": name, "settings": settings}))
}

/// The stored list, with anything malformed (a hand edit of config.json) dropped.
pub fn clean_list(items: &Value) -> Vec<Value> {
    let mut out = Vec::new();
    let mut taken: Vec<String> = Vec::new();
    for item in items.as_array().into_iter().flatten() {
        let Some(item) = item.as_object() else { continue };
        if let Ok(ov) = validate(item, &taken, None) {
            taken.push(ov["id"].as_str().unwrap_or("").to_owned());
            out.push(ov);
        }
    }
    out
}
