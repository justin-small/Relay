//! What an admin browser sees of the modules' settings in this server's own redacted config: each module's defaults and view,
//! and never a secret (Python's `clean_config` and `redact_config`).

use std::sync::Arc;

use relay_config::secretbox::{SecretBox, Store};
use relay_core::future::BoxFuture;
use relay_core::{AppError, Config, Host, Manifest, Module, Registry, Shutdown};
use relay_server::settings_routes::ModuleViews;
use serde_json::{json, Map, Value};

struct Stub {
    manifest: Manifest,
    /// Whether it has its own view; without one the server's drop of secrets is all there is.
    viewed: bool,
}

impl Module for Stub {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }
    fn defaults(&self) -> Value {
        json!({"host": "desk.local", "password": "", "scenes": []})
    }
    fn secret_settings(&self) -> &'static [&'static str] {
        &["password", "scenes"]
    }
    fn public(&self, s: &Value) -> Value {
        let mut out = s.clone();
        if self.viewed {
            out["password_set"] = json!(s["password"].as_str().is_some_and(|p| !p.is_empty()));
        }
        out
    }
    fn start(&self, _host: Host, _settings: Value) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async { Ok(()) })
    }
    fn stop(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }
}

fn stub(id: &'static str, viewed: bool) -> Arc<dyn Module> {
    let manifest = Manifest { id, name: id, version: "1.0.0", summary: "A stub.", settings_key: id, guide: "", uses: &[], route_prefixes: &[], renamed_from: "", section: "" };
    Arc::new(Stub { manifest, viewed })
}

#[test]
fn a_modules_view_has_its_defaults_and_switch_and_never_a_secret() {
    let dir = std::env::temp_dir().join(format!("relay-settings-views-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("config.json"), "{}").unwrap();
    let config = Arc::new(Config::load(&dir.join("config.json")).unwrap());
    let mut registry = Registry::new(config, Host::new(Shutdown::new()));
    registry.register(stub("desk", true)).unwrap();
    registry.register(stub("plain", false)).unwrap();
    registry.register(stub("fresh", true)).unwrap();
    let secrets = SecretBox::with_store(&dir, Store::File);
    // Made at run time: a literal password in a test is flagged.
    let word = format!("word-{}", std::process::id());
    let sealed = secrets.seal(&word, "config:desk.password").unwrap();
    let foreign = secrets.seal(&word, "config:elsewhere.password").unwrap();
    let mut cfg: Map<String, Value> = serde_json::from_value(json!({
        "desk": {"password": sealed, "scenes": ["one"]},
        "plain": {"password": word, "note": {"old": [foreign]}},
        "modules": {"desk": {"enabled": true}},
    }))
    .unwrap();
    ModuleViews(Arc::new(registry)).apply(&mut cfg, &secrets);
    let shown = Value::Object(cfg.clone()).to_string();
    assert!(!shown.contains(&word) && !shown.contains("enc:v1:"), "{shown}");
    // A saved secret is opened only to say it is there; a list kept sealed stays a list.
    assert_eq!(cfg["desk"], json!({"host": "desk.local", "password_set": true, "scenes": ["one"]}));
    assert_eq!(cfg["plain"], json!({"host": "desk.local", "scenes": [], "note": {"old": [""]}}));
    assert_eq!(cfg["fresh"], json!({"host": "desk.local", "password_set": false, "scenes": []}), "never saved: its defaults");
    assert_eq!((&cfg["modules"]["desk"], &cfg["modules"]["fresh"]), (&json!({"enabled": true}), &json!({"enabled": false})));
    let _ = std::fs::remove_dir_all(&dir);
}
