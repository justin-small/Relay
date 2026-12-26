//! Which provider and model an AI task uses (`app/aimodels.py`, #495): the part captions need, `normalize` and `resolve` for the
//! translation task, on the settings as config.json stores them, and what the AI models page reads: every task's route and the
//! model lists of Vercel and OpenRouter (`routes`, [`Catalogue`]).
//!
//! Every task goes through the one Vercel AI Gateway key by default, and can be moved to an OpenRouter key instead. The OpenAI key stays
//! selectable per task as a fallback, and is used on its own when a task wants one of the others but only the OpenAI key is saved, with
//! a sentence saying why.

use std::time::{Duration, Instant};

use relay_core::future::BoxFuture;
use serde_json::{json, Value};

pub const VERCEL: &str = "vercel";
pub const OPENROUTER: &str = "openrouter";
pub const OPENAI: &str = "openai";
pub const VERCEL_CHAT_URL: &str = "https://ai-gateway.vercel.sh/v1/chat/completions";
pub const OPENROUTER_CHAT_URL: &str = "https://openrouter.ai/api/v1/chat/completions";
pub const OPENAI_CHAT_URL: &str = "https://api.openai.com/v1/chat/completions";
pub const MODEL_ID_MAX: usize = 120;

/// One AI task: what it is called and what it starts on.
pub struct Task {
    pub id: &'static str,
    pub label: &'static str,
    /// The catalogue type it picks from: `language` or `speech`.
    pub kind: &'static str,
    /// The Vercel model id.
    pub model: &'static str,
    /// The OpenRouter model id.
    pub openrouter_model: &'static str,
    /// The model used through the OpenAI key.
    pub openai_model: &'static str,
    pub note: &'static str,
}

pub const TASKS: [Task; 4] = [
    Task {
        id: "translation",
        label: "Translation",
        kind: "language",
        model: "openai/gpt-6-luna",
        openrouter_model: "openai/gpt-6-luna",
        openai_model: "gpt-6-luna",
        note: "Each finished caption line, into every language that is on.",
    },
    Task {
        id: "command_center",
        label: "Command Center chat",
        kind: "language",
        model: "anthropic/claude-sonnet-5.5",
        openrouter_model: "anthropic/claude-sonnet-5.5",
        openai_model: "gpt-6-luna",
        note: "The Command Center chat that drives Relay.",
    },
    Task {
        id: "summaries",
        label: "Summaries and notes",
        kind: "language",
        model: "openai/gpt-6-luna",
        openrouter_model: "openai/gpt-6-luna",
        openai_model: "gpt-6-luna",
        note: "The post-service pack's summary and notes (#143). Not built yet: saved for when it is.",
    },
    Task {
        id: "speech",
        label: "Spoken translation",
        kind: "speech",
        model: "openai/tts-1",
        openrouter_model: "elevenlabs/eleven-flash-v2.5",
        openai_model: "tts-1",
        note: "Text to speech per language (#256). Not built yet: saved for when it is.",
    },
];

pub fn task(id: &str) -> Option<&'static Task> {
    TASKS.iter().find(|t| t.id == id)
}

/// Where one task's requests go right now, and why that is not what the operator chose (`None`: it is).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Route {
    pub task: &'static str,
    pub provider: &'static str,
    pub model: String,
    pub key: String,
    pub url: &'static str,
    pub warning: Option<String>,
}

impl Route {
    pub fn label(&self) -> &'static str {
        match self.provider {
            VERCEL => "Vercel AI Gateway",
            OPENROUTER => "OpenRouter",
            _ => "OpenAI key",
        }
    }
}

/// The provider a task is set to: Vercel unless it names another.
fn provider_of(saved: Option<&Value>) -> &'static str {
    match saved.and_then(Value::as_str) {
        Some(OPENAI) => OPENAI,
        Some(OPENROUTER) => OPENROUTER,
        _ => VERCEL,
    }
}

fn model_id(value: Option<&Value>, fallback: &str) -> String {
    let text = value.and_then(Value::as_str).unwrap_or("").trim();
    if text.is_empty() || text.chars().count() > MODEL_ID_MAX || text.chars().any(char::is_whitespace) {
        fallback.to_owned()
    } else {
        text.to_owned()
    }
}

/// `ai` as saved: every task present, providers known, model ids plain. A config written before #495 named the translation model in
/// `realtime.text_model` (an OpenAI id): it becomes the translation's OpenAI model, and its Vercel and OpenRouter ids when it is not the old default.
pub fn normalize(raw: Option<&Value>, legacy_text_model: &str) -> Value {
    let saved = raw.and_then(|r| r.get("tasks")).filter(|t| t.is_object());
    let mut out = serde_json::Map::new();
    for t in &TASKS {
        let cur = saved.and_then(|s| s.get(t.id)).filter(|c| c.is_object());
        let (mut openai_default, mut vercel_default, mut openrouter_default) = (t.openai_model.to_owned(), t.model.to_owned(), t.openrouter_model.to_owned());
        if t.id == "translation" && !legacy_text_model.is_empty() && cur.is_none() {
            legacy_text_model.clone_into(&mut openai_default);
            if legacy_text_model != t.openai_model && !legacy_text_model.contains('/') {
                vercel_default = format!("openai/{legacy_text_model}");
                openrouter_default.clone_from(&vercel_default);
            }
        }
        out.insert(
            t.id.to_owned(),
            json!({
                "provider": provider_of(cur.and_then(|c| c.get("provider"))),
                "model": model_id(cur.and_then(|c| c.get("model")), &vercel_default),
                "openrouter_model": model_id(cur.and_then(|c| c.get("openrouter_model")), &openrouter_default),
                "openai_model": model_id(cur.and_then(|c| c.get("openai_model")), &openai_default),
            }),
        );
    }
    json!({ "tasks": out })
}

fn key(cfg: &Value, provider: &str) -> String {
    let setting = match provider {
        VERCEL => "vercel_api_key",
        OPENROUTER => "openrouter_api_key",
        _ => "openai_api_key",
    };
    cfg.get(setting).and_then(Value::as_str).unwrap_or("").trim().to_owned()
}

fn route(t: &'static Task, saved: &Value, cfg: &Value, provider: &'static str, warning: Option<String>) -> Route {
    let (model, url) = match provider {
        VERCEL => (saved["model"].as_str().unwrap_or(t.model), VERCEL_CHAT_URL),
        OPENROUTER => (saved["openrouter_model"].as_str().unwrap_or(t.openrouter_model), OPENROUTER_CHAT_URL),
        _ => (saved["openai_model"].as_str().unwrap_or(t.openai_model), OPENAI_CHAT_URL),
    };
    Route { task: t.id, provider, model: model.to_owned(), key: key(cfg, provider), url, warning }
}

/// The provider a task runs on: the chosen one when its key is saved. When Vercel or OpenRouter is chosen but only the OpenAI key is, the
/// OpenAI key with a warning. A task switched to the OpenAI key stays on it. With no usable key the chosen provider comes back with
/// an empty key, so the caller can say which key is missing.
pub fn resolve(cfg: &Value, task_id: &str) -> Option<Route> {
    let t = task(task_id)?;
    let legacy = cfg.get("realtime").and_then(|r| r.get("text_model")).and_then(Value::as_str).unwrap_or("");
    let all = normalize(cfg.get("ai"), legacy);
    let saved = &all["tasks"][t.id];
    let wanted = provider_of(saved.get("provider"));
    if !key(cfg, wanted).is_empty() || wanted == OPENAI {
        return Some(route(t, saved, cfg, wanted, None));
    }
    if !key(cfg, OPENAI).is_empty() {
        let chosen = if wanted == OPENROUTER { "OpenRouter" } else { "the Vercel AI Gateway" };
        let warning = format!("{} is set to {chosen}, but its key is not saved, so the OpenAI key is used.", t.label);
        tracing::warn!("{warning}");
        return Some(route(t, saved, cfg, OPENAI, Some(warning)));
    }
    Some(route(t, saved, cfg, wanted, None))
}

/// Every task with what it is set to and what it runs on, for the AI models page.
pub fn routes(cfg: &Value) -> Vec<Value> {
    let legacy = cfg.get("realtime").and_then(|r| r.get("text_model")).and_then(Value::as_str).unwrap_or("");
    let ai = normalize(cfg.get("ai"), legacy);
    TASKS
        .iter()
        .filter_map(|t| {
            let r = resolve(cfg, t.id)?;
            let saved = &ai["tasks"][t.id];
            Some(json!({
                "id": t.id, "label": t.label, "kind": t.kind, "note": t.note,
                "provider": saved["provider"], "model": saved["model"], "openrouter_model": saved["openrouter_model"], "openai_model": saved["openai_model"],
                "running_provider": r.provider, "running_model": r.model, "has_key": !r.key.is_empty(), "warning": r.warning,
            }))
        })
        .collect()
}

// ------------------------------------------------------------------ the providers' model lists

pub const CATALOGUE_URL: &str = "https://ai-gateway.vercel.sh/v1/models";
/// Every kind of model; a plain `/models` lists only the ones that answer in text.
pub const OPENROUTER_CATALOGUE_URL: &str = "https://openrouter.ai/api/v1/models?output_modalities=all";
pub const CATALOGUE_TTL: Duration = Duration::from_secs(3600);
/// The catalogue's model types each task can pick from.
const PICKABLE_TYPES: [&str; 3] = ["language", "transcription", "speech"];

/// A public GET that answers JSON: a provider's model list.
pub trait Get: Send + Sync + 'static {
    fn get<'a>(&'a self, url: &'a str) -> BoxFuture<'a, Result<Value, String>>;
}

fn num(value: &Value) -> Option<f64> {
    match value {
        Value::Number(n) => n.as_f64(),
        Value::Bool(b) => Some(f64::from(u8::from(*b))),
        Value::String(s) => s.trim().parse::<f64>().ok().filter(|f| f.is_finite()),
        _ => None,
    }
}

/// Dollars for a picker: cents above a dime, else up to three places ($0.05, $0.005). Rounded first, since a per-token price times a
/// million lands just under the figure (0.0000001 * 1e6 is 0.0999...).
fn money(value: f64) -> String {
    let value = (value * 1e6).round() / 1e6;
    if value == 0.0 {
        return "$0".to_owned();
    }
    if value >= 0.1 {
        return format!("${value:.2}");
    }
    let text = format!("{value:.3}");
    format!("${}", text.trim_end_matches('0').trim_end_matches('.'))
}

/// A short price for a picker ("$0.10 in, $0.50 out per 1M tokens"), and whether the model is free (`None`: the catalogue lists no
/// price).
pub fn price(pricing: Option<&Value>) -> (String, Option<bool>) {
    let flat: Vec<(&str, f64)> = pricing
        .and_then(Value::as_object)
        .map_or_default(|o| o.iter().filter(|(_, v)| matches!(v, Value::String(_) | Value::Number(_) | Value::Bool(_))).filter_map(|(k, v)| num(v).map(|f| (k.as_str(), f))).collect());
    if flat.is_empty() {
        return ("price not listed".to_owned(), None);
    }
    if flat.iter().all(|(_, v)| *v == 0.0) {
        return ("free".to_owned(), Some(true));
    }
    let get = |k: &str| flat.iter().find(|(n, _)| *n == k).map(|(_, v)| *v);
    let per_second = get("transcription_duration_cost_per_second").filter(|v| *v != 0.0).or_else(|| get("speech_output_cost_per_second"));
    if let Some(per_second) = per_second.filter(|v| *v != 0.0) {
        return (format!("{} per hour of audio", money(per_second * 3600.0)), Some(false));
    }
    if let Some(chars) = get("speech_input_character_cost").filter(|v| *v != 0.0) {
        return (format!("{} per 1M characters", money(chars * 1e6)), Some(false));
    }
    match (get("input"), get("output")) {
        (Some(i), Some(o)) => (format!("{} in, {} out per 1M tokens", money(i * 1e6), money(o * 1e6)), Some(false)),
        (Some(i), None) => (format!("{} per 1M tokens", money(i * 1e6)), Some(false)),
        _ => ("price not listed".to_owned(), None),
    }
}

fn shown(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Bool(b) => if *b { "True" } else { "False" }.to_owned(),
        other => other.to_string(),
    }
}

/// One of `OpenRouter`'s models in the shape of Vercel's: a model that only writes is `language`, one that speaks is `speech`, and
/// anything else (pictures, embeddings, recorded transcription) is left out, since no task takes it.
fn from_openrouter(m: &Value) -> Option<Value> {
    let outputs = m.pointer("/architecture/output_modalities")?.as_array()?;
    let kind = match outputs.as_slice() {
        [one] if one == "text" => "language",
        [one] if one == "speech" => "speech",
        _ => return None,
    };
    let of = |k: &str| m.get("pricing").and_then(|p| p.get(k)).and_then(num);
    let pricing = match (of("prompt"), of("completion")) {
        // The router models' price depends on where they send each request.
        (Some(i), Some(o)) if i < 0.0 || o < 0.0 => json!({}),
        // A voice with no charge for what it says is priced by the character it reads.
        (Some(i), Some(0.0)) if kind == "speech" && i > 0.0 => json!({"speech_input_character_cost": i}),
        (Some(i), Some(o)) => json!({"input": i, "output": o}),
        _ => json!({}),
    };
    Some(json!({"id": m.get("id")?, "name": m.get("name"), "type": kind, "pricing": pricing}))
}

/// `OpenRouter`'s list, as [`trim`] gives Vercel's.
pub fn trim_openrouter(models: &[Value]) -> Vec<Value> {
    trim(&models.iter().filter_map(from_openrouter).collect::<Vec<_>>())
}

/// The catalogue reduced to what a picker shows, for the types a task can take, cheapest-free first.
pub fn trim(models: &[Value]) -> Vec<Value> {
    let mut out: Vec<(String, bool, String, Value)> = Vec::new();
    for m in models {
        let (Some(kind), Some(id)) = (m.get("type").and_then(Value::as_str).filter(|t| PICKABLE_TYPES.contains(t)), m.get("id").and_then(Value::as_str)) else { continue };
        let (label, mut free) = price(m.get("pricing"));
        if m.get("tags").and_then(Value::as_array).is_some_and(|t| t.iter().any(|t| t == "free")) {
            free = Some(true);
        }
        let name = match m.get("name") {
            Some(n) if !(n.is_null() || n == "" || n == false || n == 0 || n == &json!([]) || n == &json!({})) => shown(n),
            _ => id.to_owned(),
        };
        let id_short: String = id.chars().take(MODEL_ID_MAX).collect();
        let free = free.unwrap_or(false);
        out.push((
            kind.to_owned(),
            !free,
            id_short.clone(),
            json!({
                "id": id_short, "name": name.chars().take(80).collect::<String>(), "type": kind,
                "price": if free { "free".to_owned() } else { label }, "free": free,
                "streaming": kind == "transcription" && ["-realtime", "-streaming", "-live"].iter().any(|s| id.ends_with(s)),
            }),
        ));
    }
    out.sort_by(|a, b| (&a.0, a.1, &a.2).cmp(&(&b.0, b.1, &b.2)));
    out.into_iter().map(|(_, _, _, v)| v).collect()
}

struct Held {
    models: Vec<Value>,
    at: Option<Instant>,
    failed: Option<Instant>,
    error: Option<String>,
}

/// After a failed fetch, the next one waits this long, unless asked for.
const RETRY_AFTER: Duration = Duration::from_secs(30);

/// A provider's model list, fetched when asked for and kept for an hour. A failed fetch keeps the last list.
pub struct Catalogue {
    url: String,
    /// Whose list it is, and how it is read.
    whose: &'static str,
    trim: fn(&[Value]) -> Vec<Value>,
    ttl: Duration,
    held: std::sync::Mutex<Held>,
    /// One fetch at a time. `held` is never locked across it.
    fetching: tokio::sync::Mutex<()>,
}

impl Default for Catalogue {
    fn default() -> Self {
        Self::new(CATALOGUE_URL, CATALOGUE_TTL)
    }
}

impl Catalogue {
    pub fn new(url: &str, ttl: Duration) -> Self {
        Self::of("Vercel", trim, url, ttl)
    }

    pub fn openrouter() -> Self {
        Self::of("OpenRouter", trim_openrouter, OPENROUTER_CATALOGUE_URL, CATALOGUE_TTL)
    }

    fn of(whose: &'static str, trim: fn(&[Value]) -> Vec<Value>, url: &str, ttl: Duration) -> Self {
        Self { url: url.to_owned(), whose, trim, ttl, held: std::sync::Mutex::new(Held { models: Vec::new(), at: None, failed: None, error: None }), fetching: tokio::sync::Mutex::default() }
    }

    fn held(&self) -> std::sync::MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn wants_fetch(&self, refresh: bool) -> bool {
        let held = self.held();
        refresh
            || (held.failed.is_none_or(|at| at.elapsed() >= RETRY_AFTER) && (held.models.is_empty() || held.at.is_none_or(|at| at.elapsed() > self.ttl)))
    }

    fn view(&self) -> Value {
        let held = self.held();
        json!({"models": held.models, "error": held.error})
    }

    /// `{"models": [...], "error": null or a sentence}`.
    pub async fn get(&self, fetch: &dyn Get, refresh: bool) -> Value {
        if !self.wants_fetch(refresh) {
            return self.view();
        }
        // Somebody is already fetching: an old list will do; with none, wait for theirs.
        let _turn = if let Ok(turn) = self.fetching.try_lock() {
            turn
        } else {
            if !refresh && !self.held().models.is_empty() {
                return self.view();
            }
            self.fetching.lock().await
        };
        if self.wants_fetch(refresh) {
            let got = fetch.get(&self.url).await.and_then(|data| {
                let list = data.get("data").and_then(Value::as_array).map_or_default(|a| (self.trim)(a));
                if list.is_empty() {
                    Err("empty list".to_owned())
                } else {
                    Ok(list)
                }
            });
            let mut held = self.held();
            match got {
                Ok(models) => {
                    held.models = models;
                    held.at = Some(Instant::now());
                    held.failed = None;
                    held.error = None;
                }
                Err(why) => {
                    tracing::warn!("{} model list could not be read: {why}", self.whose);
                    held.failed = Some(Instant::now());
                    held.error = Some(format!("{}'s model list could not be read, so only the saved models are offered.", self.whose));
                }
            }
        }
        self.view()
    }
}
