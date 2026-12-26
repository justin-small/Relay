//! The settings routes (#724): `app/main.py`'s `POST /api/admin/config`, `GET /api/admin/ai` and `GET /api/admin/ai/models`, with the
//! permission table `CONFIG_PERMISSIONS` and the same checks and sentences. A saved setting is applied by calling the captions engine
//! (`restart`, `apply_parts`, `apply_ai`) and the hub directly, so a changed lane, language, key, AI model, `stream_captions` or
//! blocklist takes effect at once.


use std::path::PathBuf;
use std::sync::Arc;

use axum::extract::{Query, Request, State};
use axum::response::{IntoResponse, Response};
use axum::Json;
use relay_captions::redact;
use relay_captions::transcribe::DEFAULT_BACKEND;
use serde_json::{json, Map, Value};

use crate::accounts::detail;
use crate::captions::{guard, Api, Ext};

/// What each field of `POST /api/admin/config` needs. A field that is not here is not applied. The order is the audit entry's.
pub const CONFIG_PERMISSIONS: [(&str, &str); 16] = [
    ("audio_lane", "audio.manage"),
    ("source_language", "audio.manage"),
    ("default_font_px", "settings.manage"),
    ("speaking_indicator_vad", "settings.manage"),
    ("history_lines", "settings.manage"),
    ("stream_captions", "settings.manage"),
    ("timezone", "settings.manage"),
    ("realtime", "settings.manage"),
    ("ai", "settings.manage"),
    ("openai_api_key", "credentials.manage"),
    ("vercel_api_key", "credentials.manage"),
    ("openrouter_api_key", "credentials.manage"),
    ("elevenlabs_api_key", "credentials.manage"),
    ("backup_passphrase", "credentials.manage"),
    ("recording", "recordings.manage"),
    ("blocklist", "blocklist.manage"),
];

/// The US zones the time zone picker offers (`app/schedules.py`'s `US_TIMEZONES`).
pub const US_TIMEZONES: [&str; 7] = ["America/New_York", "America/Chicago", "America/Denver", "America/Phoenix", "America/Los_Angeles", "America/Anchorage", "Pacific/Honolulu"];

const NOT_ALLOWED: &str = "Not allowed";
const NOT_VALID: &str = "That request is not valid.";
const SOURCE_UNKNOWN: &str = "Relay cannot listen for that language.";
const ZONE: &str = "Pick a US time zone.";
const PASSPHRASE_SHORT: &str = "The backup passphrase needs at least 10 characters.";
const NOT_SAVED: &str = "The settings could not be saved right now. Try again in a moment.";
const BODY_LIMIT: usize = 1 << 20;
/// The AI providers' keys.
const AI_KEYS: [&str; 4] = ["openai_api_key", "vercel_api_key", "openrouter_api_key", "elevenlabs_api_key"];

/// Python's `bool(value)`.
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

/// A non-empty key, trimmed: what the page sent when the operator typed one (an empty box leaves the saved key alone).
fn key_of(v: Option<&Value>) -> Option<Value> {
    let s = v?.as_str()?.trim();
    (!s.is_empty()).then(|| json!(s))
}

/// The terms the operator saved, as `parse_terms_report` takes them: a string split on lines and commas, or a list.
fn blocklist_parts(v: &Value) -> Option<Vec<String>> {
    match v {
        Value::String(s) => Some(redact::split_terms(s)),
        Value::Array(a) => Some(a.iter().map(|p| p.as_str().map_or_else(|| p.to_string(), str::to_owned)).collect()),
        other if !truthy(other) => Some(Vec::new()),
        _ => None,
    }
}

/// The blocklist as written, and what the file held before.
struct Blocklist {
    path: PathBuf,
    previous: Option<Vec<u8>>,
    terms: Vec<String>,
    duplicates: usize,
    dropped: usize,
}

impl Blocklist {
    fn put_back(self) {
        let undone = match self.previous {
            Some(bytes) => std::fs::write(&self.path, bytes),
            None => std::fs::remove_file(&self.path),
        };
        if let Err(e) = undone {
            tracing::error!("the blocklist could not be put back: {e}");
        }
    }
}

fn write_blocklist(path: PathBuf, parsed: &redact::ParsedTerms) -> std::io::Result<Blocklist> {
    let previous = match std::fs::read(&path) {
        Ok(bytes) => Some(bytes),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    let terms = redact::write_blocklist_file(&path, &parsed.terms)?;
    Ok(Blocklist { path, previous, terms, duplicates: parsed.duplicates, dropped: parsed.dropped })
}

/// The modules, provided to the settings reads under this name, so each shows its settings its own way.
pub const MODULE_VIEWS: &str = "settings.module_views";

pub struct ModuleViews(pub Arc<relay_core::Registry>);

/// Anything still sealed is a secret nobody opened: it never leaves.
fn unsealed(v: &mut Value) {
    match v {
        Value::String(s) if relay_config::secretbox::is_sealed(s) => s.clear(),
        Value::Array(a) => a.iter_mut().for_each(unsealed),
        Value::Object(o) => o.values_mut().for_each(unsealed),
        _ => {}
    }
}

impl ModuleViews {
    /// Python's `clean_config` and `redact_config` over `cfg`: every module's settings, saved or not, as the module lets an admin
    /// browser see them, and every module's switch.
    pub fn apply(&self, cfg: &mut Map<String, Value>, secrets: &relay_config::SecretBox) {
        let mut switches = cfg.get("modules").and_then(Value::as_object).cloned().unwrap_or_default();
        for module in self.0.modules() {
            let m = module.manifest();
            let mut s = module.defaults();
            match (s.as_object_mut(), cfg.get(m.settings_key).and_then(Value::as_object)) {
                (Some(base), Some(saved)) => base.extend(saved.clone()),
                (None, Some(saved)) => s = Value::Object(saved.clone()),
                _ => {}
            }
            // Opened only so the module can say whether each is set.
            for field in module.secret_settings() {
                if let Some(sealed) = s[*field].as_str().filter(|v| relay_config::secretbox::is_sealed(v)) {
                    s[*field] = json!(secrets.unseal(sealed, &format!("config:{}.{field}", m.settings_key)).unwrap_or_default());
                }
            }
            let mut view = module.public(&module.clean(&s));
            if let Some(o) = view.as_object_mut() {
                for field in module.secret_settings() {
                    if o.get(*field).is_some_and(Value::is_string) {
                        o.remove(*field);
                    }
                }
            }
            unsealed(&mut view);
            cfg.insert(m.settings_key.to_owned(), view);
            switches.entry(m.id.to_owned()).or_insert_with(|| json!({"enabled": self.0.enabled(m.id)}));
        }
        cfg.insert("modules".into(), Value::Object(switches));
    }
}

/// What `config.py` `_normalise` adds that the settings file may not hold yet.
fn core_blocks(c: &mut Map<String, Value>) {
    let alerts = relay_show::alerts::clean_stored(c.get("alerts").unwrap_or(&Value::Null));
    c.insert("alerts".into(), alerts);
    // A config from before #526 names no schedules for the engine: then every one drives it.
    let schedules = c.get("schedules").cloned().unwrap_or_else(|| json!([]));
    let picked: Vec<Value> = match c.get("engine_schedules").and_then(Value::as_array) {
        Some(refs) => refs.iter().filter(|r| r.as_str().is_some_and(|r| relay_core::schedules::find(&schedules, r).is_some())).cloned().collect(),
        None => schedules
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|s| s["id"].as_str())
            .map(|id| json!(format!("{}{id}", relay_core::schedules::REF_PREFIX)))
            .collect(),
    };
    c.insert("engine_schedules".into(), Value::Array(picked));
    c.entry("engine_cue").or_insert_with(|| json!(""));
    // The pages expect a captions block; captions save nothing of their own in it.
    c.entry("captions").or_insert_with(|| json!({}));
}

/// The config an admin browser may see.
pub(crate) async fn redacted(api: &Api) -> Value {
    let mut cfg = api.settings.redacted();
    if let Some(c) = cfg.as_object_mut() {
        let legacy = c.get("realtime").and_then(|r| r["text_model"].as_str()).unwrap_or("").to_owned();
        let ai = relay_captions::aimodels::normalize(c.get("ai"), &legacy);
        c.insert("ai".into(), ai);
        core_blocks(c);
        if let Some(views) = api.host.as_ref().and_then(|h| h.using::<ModuleViews>(MODULE_VIEWS)) {
            views.apply(c, api.settings.secretbox());
        }
        unsealed(&mut cfg);
    }
    cfg
}

pub async fn admin_config(State(api): State<Api>, conn: Ext, req: Request) -> Response {
    let who = match guard(&api, conn, req.headers(), "settings.view").await {
        Ok(w) => w,
        Err(r) => return r,
    };
    let raw = axum::body::to_bytes(req.into_body(), BODY_LIMIT).await.unwrap_or_default();
    let Ok(Value::Object(payload)) = serde_json::from_slice::<Value>(&raw) else { return detail(422, NOT_VALID) };

    // Every supplied field is checked before any is applied: one that the role may not change refuses the whole request, so nothing is
    // half saved.
    if CONFIG_PERMISSIONS.iter().any(|(field, perm)| payload.contains_key(*field) && !who.user.can(perm)) {
        return detail(403, NOT_ALLOWED);
    }

    // Refused rather than quietly read as English, which would restart captions and report success with nothing changed.
    if payload.get("source_language").is_some_and(|v| !v.as_str().is_some_and(relay_core::languages::is_source)) {
        return detail(400, SOURCE_UNKNOWN);
    }

    let mut updates = Map::new();
    for field in ["audio_lane", "source_language", "default_font_px", "speaking_indicator_vad", "history_lines"] {
        if let Some(v) = payload.get(field) {
            updates.insert(field.to_owned(), v.clone());
        }
    }
    if let Some(v) = payload.get("stream_captions") {
        updates.insert("stream_captions".to_owned(), json!(truthy(v)));
    }
    if let Some(zone) = payload.get("timezone") {
        // The one Relay time zone: every schedule, signage slot, board row and call time reads it.
        if !zone.as_str().is_some_and(|z| US_TIMEZONES.contains(&z)) {
            return detail(400, ZONE);
        }
        updates.insert("timezone".to_owned(), zone.clone());
    }
    for field in AI_KEYS {
        // Null removes the saved key; an empty box leaves it alone.
        if payload.get(field).is_some_and(Value::is_null) {
            updates.insert(field.to_owned(), Value::Null);
        } else if let Some(key) = key_of(payload.get(field)) {
            updates.insert(field.to_owned(), key);
        }
    }
    if let Some(phrase) = payload.get("backup_passphrase") {
        // Only the key derived from it is kept; null or "" removes it.
        let Ok(setting) = relay_config::backup::passphrase_setting(phrase.as_str().unwrap_or("")) else { return detail(400, PASSPHRASE_SHORT) };
        updates.insert("backup_key".to_owned(), json!(setting));
    }
    if let Some(rt @ Value::Object(_)) = payload.get("realtime") {
        updates.insert("realtime".to_owned(), rt.clone());
    }
    if let Some(ai @ Value::Object(_)) = payload.get("ai") {
        // Which provider and model each AI task uses (`relay_captions::aimodels` normalises what is sent).
        updates.insert("ai".to_owned(), match ai.get("tasks") {
            Some(tasks @ Value::Object(_)) => json!({"tasks": tasks}),
            _ => json!({}),
        });
    }
    if let Some(rec @ Value::Object(_)) = payload.get("recording") {
        updates.insert("recording".to_owned(), rec.clone());
    }
    let terms = match payload.get("blocklist") {
        Some(v) => match blocklist_parts(v) {
            Some(parts) => Some(redact::parse_terms_report(&parts)),
            None => return detail(422, NOT_VALID),
        },
        None => None,
    };

    // The blocklist file (the source of truth; the panel is one way to edit it) is written first, and put back if the settings then
    // cannot be saved, so the request is kept or refused whole.
    let before = api.settings.get_value();
    let mut blocklist = None;
    if let Some(parsed) = terms {
        let path = api.settings.blocklist_path_for(&before);
        let Ok(Ok(written)) = tokio::task::spawn_blocking(move || write_blocklist(path, &parsed)).await else { return detail(500, NOT_SAVED) };
        blocklist = Some(written);
    }
    let saved = { let (settings, updates) = (Arc::clone(&api.settings), Value::Object(updates.clone())); tokio::task::spawn_blocking(move || settings.save_checked(&updates)).await };
    let Ok(Ok(cfg)) = saved else {
        if let Some(written) = blocklist {
            let _ = tokio::task::spawn_blocking(move || written.put_back()).await;
        }
        return detail(500, NOT_SAVED);
    };
    let captions = &api.captions;
    captions.hub().set_history_lines(cfg.get("history_lines").and_then(Value::as_i64).unwrap_or(40).max(1) as usize);
    if updates.contains_key("timezone") {
        relay_captions::clock::set_zone(cfg.get("timezone").and_then(Value::as_str).unwrap_or(""));
        // The scheduler reads the new zone when woken.
        api.scheduler.poke().await;
    }
    // The names of the fields changed, never their values (the keys are among them).
    let changed: Vec<&str> = { let mut c: Vec<&str> = CONFIG_PERMISSIONS.iter().map(|(f, _)| *f).filter(|f| payload.contains_key(*f)).collect(); c.sort_unstable(); c };
    let summary = format!("Changed settings: {}", if changed.is_empty() { "nothing".to_owned() } else { changed.join(", ") });
    api.acc.record(&who, "settings.change", &summary, "", Some(json!({"fields": changed}))).await;
    // Takes effect on the next start: an event already being recorded keeps writing where it began, rather than losing its file
    // mid-run.
    let keep = cfg.pointer("/recording/keep_runs").and_then(Value::as_i64).unwrap_or(20);
    captions.recorder().lock().unwrap_or_else(std::sync::PoisonError::into_inner).configure(&api.settings.recordings_path_for(&cfg), keep);
    // The other buildings' engines read the same church settings (#1025); their own folders and lanes are theirs.
    let others = api.campus.others();
    for site in &others {
        site.captions.hub().set_history_lines(cfg.get("history_lines").and_then(Value::as_i64).unwrap_or(40).max(1) as usize);
        site.captions.recorder().lock().unwrap_or_else(std::sync::PoisonError::into_inner).configure(&site.settings.recordings_path(), keep);
        if updates.contains_key("timezone") {
            site.scheduler.poke().await;
        }
    }

    let mut report = None;
    if let Some(written) = blocklist {
        captions.hub().set_blocklist(&written.terms);
        captions.push_status();
        for site in &others {
            site.captions.hub().set_blocklist(&written.terms);
            site.captions.push_status();
        }
        // Collapsed or cut-off entries vanish from the textarea; say so.
        report = Some(json!({"terms": written.terms.len(), "duplicates": written.duplicates, "dropped": written.dropped, "max_terms": redact::MAX_TERMS}));
    }

    // Changes that alter the audio path or model behaviour need a session cycle. The Appearance page sends its caption timing with
    // every save, so these count only when what is saved differs.
    let differs = |k: &str| updates.contains_key(k) && before.get(k) != cfg.get(k);
    let has = |keys: &[&str]| keys.iter().any(|k| updates.contains_key(*k));
    let every = std::iter::once((captions, true)).chain(others.iter().map(|s| (&s.captions, false)));
    for (engine, first) in every {
        if updates.contains_key("stream_captions") {
            engine.apply_parts().await;
        }
        // The lane set here is the first building's.
        if engine.running() && (differs("source_language") || differs("realtime") || (first && differs("audio_lane"))) {
            engine.restart().await;
        } else if engine.running() && has(&AI_KEYS) {
            // Captions keep running; only a session that gave up is opened again.
            engine.apply_keys().await;
        } else if engine.running() && has(&["ai"]) {
            // A translation provider change moves the translator only.
            engine.apply_ai().await;
        }
    }

    let mut body = json!({"config": redacted(&api).await, "status": captions.status()});
    if let Some(report) = report {
        body["blocklist_report"] = report;
    }
    Json(body).into_response()
}

/// The AI models page: each task's provider and model and what it runs on now, the transcription backends, and which keys are saved.
pub async fn admin_ai(State(api): State<Api>, conn: Ext, req: Request) -> Response {
    if let Err(r) = guard(&api, conn, req.headers(), "settings.manage").await {
        return r;
    }
    let cfg = api.settings.get_value();
    let rt = cfg.get("realtime").cloned().unwrap_or(Value::Null);
    let text = |name: &str| rt.get(name).filter(|v| truthy(v)).cloned();
    let default_openai = relay_config::settings::defaults().pointer("/realtime/transcribe_model").cloned().unwrap_or(Value::Null);
    let transcription = {
        let backends = api.captions.backends();
        let (running, warning) = backends.resolve(&cfg);
        json!({
            "backend": text("backend").unwrap_or_else(|| json!(DEFAULT_BACKEND)),
            "scribe_model": rt.get("scribe_model").cloned().unwrap_or(Value::Null),
            "openai_model": text("transcribe_model").unwrap_or(default_openai),
            "running": running.id, "warning": warning,
            "offline": api.offline.status(),
            "offline_model": relay_captions::offline::install::chosen(rt.get("offline_model").and_then(Value::as_str)).id,
            "offline_fallback": rt.get("offline_fallback").cloned().unwrap_or(Value::Bool(false)),
            "offline_after_s": rt.get("offline_after_s").cloned().unwrap_or(Value::Null),
            "backends": backends.list().iter().map(|b| json!({"id": b.id, "label": b.label, "available": b.available(&cfg), "price_per_hour": b.price_per_hour})).collect::<Vec<_>>(),
        })
    };
    let has = |k: &str| key_of(cfg.get(k)).is_some();
    Json(json!({
        "tasks": relay_captions::aimodels::routes(&cfg),
        "transcription": transcription,
        "keys": {"vercel": has("vercel_api_key"), "openai": has("openai_api_key"), "openrouter": has("openrouter_api_key"), "elevenlabs": has("elevenlabs_api_key")},
    }))
    .into_response()
}

/// Download an offline transcription model (and the engine, the first time) while the internet is still there. The progress is in
/// `GET /api/admin/ai`.
pub async fn admin_offline_download(State(api): State<Api>, conn: Ext, req: Request) -> Response {
    if let Err(r) = guard(&api, conn, req.headers(), "settings.manage").await {
        return r;
    }
    let body = match crate::show::body_value(req).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    match api.offline.download(body.get("model").and_then(Value::as_str).unwrap_or("")) {
        Ok(()) => Json(api.offline.status()).into_response(),
        Err(why) => detail(400, why),
    }
}

/// Vercel's model list for the pickers, with each model's price and whether it is free (cached for an hour), and OpenRouter's under
/// `openrouter`, which is only asked for once its key is saved (`null` until then).
pub async fn admin_ai_models(State(api): State<Api>, conn: Ext, Query(q): Query<Vec<(String, String)>>, req: Request) -> Response {
    if let Err(r) = guard(&api, conn, req.headers(), "settings.manage").await {
        return r;
    }
    let refresh = match q.iter().find(|(k, _)| k == "refresh").map(|(_, v)| v.trim().to_lowercase()) {
        None => false,
        Some(v) if ["1", "true", "t", "yes", "y", "on"].contains(&v.as_str()) => true,
        Some(v) if ["0", "false", "f", "no", "n", "off", ""].contains(&v.as_str()) => false,
        Some(_) => return detail(422, NOT_VALID),
    };
    let openrouter = async {
        if key_of(api.settings.get_value().get("openrouter_api_key")).is_some() {
            api.openrouter_catalogue.get(api.fetch.as_ref(), refresh).await
        } else {
            Value::Null
        }
    };
    let (mut list, openrouter) = tokio::join!(api.catalogue.get(api.fetch.as_ref(), refresh), openrouter);
    list["openrouter"] = openrouter;
    Json(list).into_response()
}
