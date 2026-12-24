//! What the server hands modules through `Host` (#662): their settings with secrets opened and sealed, and the accounts that
//! decide who may call a gated route.

use std::sync::Arc;

use axum::http::request::Parts;
use axum::response::Response;
use relay_core::future::BoxFuture;
use relay_core::{AppError, Authorizer, SettingsStore};
use serde_json::{json, Value};

use crate::accounts::Shared;
use crate::serve::Conn;

/// Settings read and saved through `relay_config::Settings`, which opens a secret on the way in and seals it on the way out.
pub struct SealedStore(pub Arc<relay_config::Settings>);

impl SettingsStore for SealedStore {
    fn read(&self, settings_key: &str) -> Option<Value> {
        self.0.get().ok()?.get(settings_key).cloned()
    }

    fn save(&self, settings_key: &str, changes: &Value) -> Result<(), AppError> {
        self.0.save(&json!({ settings_key: changes }), &[]).map(|_| ())
    }

    fn replace(&self, settings_key: &str, value: &Value) -> Result<(), AppError> {
        self.0.save(&json!({ settings_key: value }), &[settings_key]).map(|_| ())
    }

    fn update(&self, settings_key: &str, change: &mut dyn FnMut(&mut Value) -> bool) -> Result<(), AppError> {
        self.0
            .update(|cfg| {
                let mut value = cfg.get(settings_key).filter(|v| v.is_object()).cloned().unwrap_or_else(|| json!({}));
                if !change(&mut value) {
                    return Err(());
                }
                if let Some(root) = cfg.as_object_mut() {
                    root.insert(settings_key.to_owned(), value);
                }
                Ok(())
            })
            .map(drop)
    }

    fn add_secret(&self, settings_key: &str, field: &str) {
        self.0.add_secret(settings_key, field);
    }
}

/// The accounts, as the module routes' guard.
pub struct AccountsAuthorizer(pub Shared);

impl Authorizer for AccountsAuthorizer {
    fn require<'a>(&'a self, request: &'a Parts, permission: &'static str) -> BoxFuture<'a, Result<(), Response>> {
        Box::pin(async move { self.0.require(&request.headers, request.extensions.get::<Conn>().copied(), permission).await })
    }

    fn note<'a>(&'a self, request: &'a Parts, action: &'a str, summary: &'a str, target: &'a str, detail: Option<Value>) -> BoxFuture<'a, ()> {
        Box::pin(async move { self.write(request, action, summary, target, detail).await })
    }

    fn who<'a>(&'a self, request: &'a Parts) -> BoxFuture<'a, Option<String>> {
        Box::pin(async move {
            let caller = self.0.caller(&request.headers, request.extensions.get::<Conn>().copied(), None).await.ok()?;
            Some(if caller.user.name.is_empty() { caller.user.username } else { caller.user.name }).filter(|n| !n.is_empty())
        })
    }

    fn caller<'a>(&'a self, request: &'a Parts) -> BoxFuture<'a, Option<relay_core::access::Caller>> {
        Box::pin(async move {
            let c = self.0.caller(&request.headers, request.extensions.get::<Conn>().copied(), None).await.ok()?;
            Some(relay_core::access::Caller {
                id: c.user.id,
                username: c.user.username.clone(),
                name: c.user.name.clone(),
                role: c.user.role.clone(),
                permissions: c.user.all_permissions(),
            })
        })
    }

    fn require_in<'a>(&'a self, request: &'a Parts, permission: &'static str, building: &'a str) -> BoxFuture<'a, Result<(), Response>> {
        Box::pin(async move { self.0.caller_in(&request.headers, request.extensions.get::<Conn>().copied(), permission, building).await.map(drop) })
    }

    fn session<'a>(&'a self, request: &'a Parts) -> BoxFuture<'a, Option<(i64, String)>> {
        Box::pin(async move { self.0.session(&request.headers, request.extensions.get::<Conn>().copied()).await })
    }

    fn rename_user<'a>(&'a self, request: &'a Parts, user_id: i64, name: &'a str) -> BoxFuture<'a, Result<(), &'static str>> {
        Box::pin(async move { self.0.rename_user(request, user_id, name).await })
    }

    fn user_can<'a>(&'a self, user_id: i64, permission: &'a str) -> BoxFuture<'a, bool> {
        Box::pin(async move { self.0.user_can(user_id, permission).await })
    }

    fn audit_search<'a>(&'a self, actor: Option<&'a str>, kind: &'a str, days: Option<i64>, before: Option<i64>) -> BoxFuture<'a, Option<Value>> {
        Box::pin(async move { self.0.audit_search(actor, kind, days, before).await })
    }

    fn people(&self) -> BoxFuture<'_, Option<Vec<Value>>> {
        Box::pin(async move { self.0.people().await })
    }

    fn password<'a>(&'a self, username: &'a str, password: &'a str) -> BoxFuture<'a, Option<(i64, String)>> {
        Box::pin(async move { self.0.password(username, password).await })
    }

    fn record<'a>(&'a self, action: &'a str, summary: &'a str, target: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async move { self.0.record_system(action, summary, target).await })
    }
}

impl AccountsAuthorizer {
    async fn write(&self, request: &Parts, action: &str, summary: &str, target: &str, detail: Option<Value>) {
        if let Ok(caller) = self.0.caller(&request.headers, request.extensions.get::<Conn>().copied(), None).await {
            self.0.record(&caller, action, summary, target, detail).await;
        }
    }
}

/// Register every module's permissions with the role table, so the Users page lists them and `can` knows them.
pub fn register_permissions(modules: &[Arc<dyn relay_core::Module>]) -> Result<(), String> {
    for module in modules {
        let perms: Vec<relay_auth::perms::Permission> = module
            .permissions()
            .iter()
            .map(|p| relay_auth::perms::Permission {
                id: p.id.into(),
                label: p.label.into(),
                group: p.group.into(),
                min_role: p.min_role.into(),
            })
            .collect();
        relay_auth::perms::register(&perms).map_err(|e| format!("module {}: {e}", module.manifest().id))?;
    }
    Ok(())
}

/// The pages a module serves itself: the sign-in gate and templates from the accounts, and the navs from the registry.
pub struct ModulePages {
    pub accounts: Shared,
    pub registry: Arc<relay_core::Registry>,
    pub config_path: std::path::PathBuf,
    pub install_name: String,
}

impl relay_core::caps::PageService for ModulePages {
    fn gate<'a>(&'a self, request: &'a Parts, permission: &'a str) -> BoxFuture<'a, Result<relay_core::access::Caller, Response>> {
        Box::pin(async move { crate::accounts::Accounts::module_gate(&self.accounts, request, Some(permission)).await })
    }

    fn render(&self, template: &str, context: &Value, status: u16) -> Response {
        crate::accounts::Accounts::render_page(&self.accounts, template, context.clone(), status)
    }

    fn user_nav(&self, can: &dyn Fn(&str) -> bool) -> Vec<Value> {
        self.registry.user_nav(can)
    }

    fn crew_nav(&self, can: &dyn Fn(&str) -> bool) -> Vec<Value> {
        self.registry.crew_nav(can)
    }

    fn crew_scripts(&self, can: &dyn Fn(&str) -> bool) -> Vec<String> {
        self.registry.crew_scripts(can)
    }

    fn crew_styles(&self, can: &dyn Fn(&str) -> bool) -> Vec<String> {
        self.registry.crew_styles(can)
    }

    fn admin_port(&self) -> u16 {
        relay_core::Config::load(&self.config_path).map_or(crate::listen::DEFAULT_ADMIN_PORT, |c| crate::app::Settings::read(&c).admin_port)
    }

    fn certificate(&self) -> Option<Vec<u8>> {
        std::fs::read(crate::tls::cert_dir().join("admin.crt")).ok()
    }

    fn local_name(&self) -> Option<String> {
        // The saved name is the one that is announced, on this computer or on the spare that took over (#1194).
        let saved = relay_core::Config::load(&self.config_path).ok().and_then(|c| c.get(crate::announce::NAME_KEY));
        let name = crate::announce::name_in(&serde_json::json!({ crate::announce::NAME_KEY: saved }), &self.install_name);
        Some(format!("{}.local", crate::announce::host_label(&name)))
    }
}

/// The machine's secret key, for the modules that keep something sealed in relay.db.
pub struct SealedSecrets(pub Arc<relay_config::Settings>);

impl relay_core::caps::Secrets for SealedSecrets {
    fn seal(&self, text: &str, purpose: &str) -> Option<String> {
        self.0.secretbox().seal(text, purpose).ok()
    }

    fn unseal(&self, value: &str, purpose: &str) -> Option<String> {
        self.0.secretbox().unseal(value, purpose)
    }

    fn is_sealed(&self, value: &str) -> bool {
        relay_config::secretbox::is_sealed(value)
    }
}

/// Whether the caption engine is capturing, and the "No sound?" walk as it stands.
pub struct EngineCapture {
    pub captions: Arc<relay_captions::engine::Captions>,
    pub host: relay_core::Host,
}

impl relay_core::caps::Capture for EngineCapture {
    fn state(&self) -> BoxFuture<'_, Option<Value>> {
        Box::pin(async move {
            let (running, status) = (self.captions.running(), self.captions.status());
            let walk = crate::nosound::walk(&status["audio"], running, || crate::nosound::module_steps(Some(&self.host), &status["audio"]));
            Some(serde_json::json!({"running": running, "nosound": walk}))
        })
    }
}
