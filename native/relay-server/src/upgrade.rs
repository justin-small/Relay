//! What Python rewrote in an older config.json each time it loaded it (`app/config.py`), done once to the file (#664): an
//! old install's saved audio input becomes a bus lane (#599), and an old `blocklist` array becomes the blocklist file. Run
//! at start-up and after an import. The old keys are removed, so a second run changes nothing.

use std::path::Path;

use serde_json::Value;

const INPUT_KEYS: [&str; 3] = ["audio_source", "audio_device", "input_channel"];

fn blocklist_target(config: &Path, cfg: &Value) -> std::path::PathBuf {
    let set = std::env::var("RELAY_BLOCKLIST").ok().filter(|v| !v.is_empty());
    let name = set.or_else(|| cfg["blocklist_file"].as_str().filter(|v| !v.is_empty()).map(str::to_owned)).unwrap_or_else(|| "blocklist.txt".into());
    // An absolute name replaces the folder.
    config.parent().map(Path::to_path_buf).unwrap_or_default().join(name)
}

/// Rewrite `config` if it still holds an old key. A file that is missing or not a JSON object is left for the loader to refuse.
pub fn config(config: &Path) -> Result<(), String> {
    let Ok(text) = std::fs::read_to_string(config) else { return Ok(()) };
    let Ok(mut cfg) = serde_json::from_str::<Value>(&text) else { return Ok(()) };
    if !cfg.is_object() {
        return Ok(());
    }
    let mut changed = false;
    let terms: Vec<String> = cfg["blocklist"].as_array().into_iter().flatten().filter_map(|t| t.as_str().map(str::to_owned)).collect();
    if !terms.is_empty() {
        let target = blocklist_target(config, &cfg);
        if !target.exists() {
            relay_captions::redact::write_blocklist_file(&target, &terms).map_err(|e| format!("the old blocklist could not be written: {e}"))?;
        }
    }
    if INPUT_KEYS.iter().any(|k| cfg.get(k).is_some()) {
        relay_audio::normalize::migrate_legacy_input(&mut cfg);
        changed = true;
    }
    if let Some(object) = cfg.as_object_mut() {
        changed |= object.remove("blocklist").is_some();
        for key in INPUT_KEYS {
            object.remove(key);
        }
    }
    if !changed {
        return Ok(());
    }
    let text = serde_json::to_string_pretty(&cfg).map_err(|e| e.to_string())?;
    relay_config::private::write_private(config, &config.with_extension("json.tmp"), &text).map_err(|e| format!("config.json could not be rewritten: {e}"))
}
