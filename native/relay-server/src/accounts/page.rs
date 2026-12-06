//! The operator panel's page (`GET /admin`, #719): the sign-in, password and first-run gates of `_page_gate`, then `admin.html`
//! with the sidebar, tabs, scripts and styles of the modules that are on, from the registry.

use std::sync::Arc;

use axum::extract::{Request, State};
use axum::response::Response;
use relay_core::Registry;
use serde_json::{json, Map, Value};

use super::request::{Who, failure, see_other};
use super::{Accounts, Conn, ADMIN_COOKIE, HOME_PATH, Shared};

/// What the page asks of the rest of the server.
pub struct Shell {
    pub registry: Arc<Registry>,
}

const SHELL_CHOICES: [(&str, &[&str]); 7] = [
    ("ui_preset", &["relay", "softpop", "tangerine", "brutalist"]),
    ("ui_mode", &["light", "dark", "system"]),
    ("ui_sidebar", &["inset", "sidebar", "floating"]),
    ("ui_collapse", &["icon", "offcanvas"]),
    ("ui_layout", &["centered", "full"]),
    ("ui_navbar", &["sticky", "scroll"]),
    ("ui_font", &["system", "rounded", "serif", "mono"]),
];

/// The panel's look from a person's preferences: every key `prefs.SHELL_DEFAULTS` has, each an allowed value. The first choice
/// is the default, except the mode, which is dark.
pub fn shell_view(stored: &Value) -> Value {
    let mut out = Map::new();
    for (name, allowed) in SHELL_CHOICES {
        let chosen = stored.get(name).and_then(Value::as_str).filter(|v| allowed.contains(v));
        let default = if name == "ui_mode" { "dark" } else { allowed[0] };
        out.insert(name.into(), json!(chosen.unwrap_or(default)));
    }
    out.insert("ui_collapsed".into(), json!(stored.get("ui_collapsed") == Some(&Value::Bool(true))));
    Value::Object(out)
}

impl Accounts {
    pub(super) async fn admin_page(State((acc, shell)): State<(Arc<Accounts>, Arc<Shell>)>, conn: Option<axum::Extension<Conn>>, req: Request) -> Response {
        let who = Who::of(req.headers(), conn.map(|c| c.0));
        let pw = req.uri().query().is_some_and(|q| q.split('&').any(|p| p == "pw=1"));
        match acc.any_users().await {
            Ok(true) => {}
            Ok(false) => return acc.setup_page(&who, crate::accounts::setup::Shown::default(), 200),
            Err(e) => return failure(e),
        }
        let user = match acc.auth.session_user(&who.cookie(ADMIN_COOKIE)).await {
            Ok(Some(u)) => u,
            Ok(None) => return Accounts::login_page(&acc, &who, "", 200, "", pw, None).await,
            Err(e) => return failure(e),
        };
        if user.must_change_password {
            return Accounts::password_page(&acc, "", 200, false);
        }
        if !user.can("admin.open") {
            return see_other(HOME_PATH);
        }
        let me = match Accounts::me_payload(&acc, &who, &user).await {
            Ok(v) => v,
            Err(r) => return r,
        };
        let can = |p: &str| user.can(p);
        let view = shell.registry.admin_view(&can);
        let tabs: Map<String, Value> = view.tabs.into_iter().map(|(k, v)| (k, Value::Array(v))).collect();
        let look = shell_view(&me["prefs"]["core"]);
        Accounts::render(
            &acc,
            "admin.html",
            json!({"me": me, "module_nav": view.nav, "module_tabs": tabs, "module_scripts": view.scripts, "module_styles": view.styles, "look": look, "hardening": true}),
            200,
        )
    }
}

/// What core itself offers on a home page (`CORE_HOME_TOOLS`): title, what it is for, path, permission.
const CORE_HOME_TOOLS: [(&str, &str, &str, &str); 1] = [("Alerts", "Flash a screen to get someone's attention", "/alert", "alerts.send")];

/// The features a user can open outside the operator panel: core's, then those of the modules that are on.
pub fn home_tools(registry: &Registry, can: &dyn Fn(&str) -> bool) -> Vec<Value> {
    let core = CORE_HOME_TOOLS.iter().filter(|t| can(t.3)).map(|t| json!({"title": t.0, "note": t.1, "path": t.2}));
    core.chain(registry.user_nav(can)).collect()
}

impl Accounts {
    /// `GET /home`: where an account that never opens the operator panel lands (#175). `?password=1` is the password form.
    async fn home_page(State((acc, shell)): State<(Arc<Accounts>, Arc<Shell>)>, req: Request) -> Response {
        let (parts, _) = req.into_parts();
        let user = match Accounts::module_gate(&acc, &parts, None).await {
            Ok(u) => u,
            Err(r) => return r,
        };
        if parts.uri.query().is_some_and(|q| q.split('&').any(|p| p == "password=1")) {
            return Accounts::password_page(&acc, "", 200, true);
        }
        let can = |p: &str| user.permissions.iter().any(|held| held.as_str() == p);
        let tools = home_tools(&shell.registry, &can);
        Accounts::render(&acc, "home.html", json!({"user": {"name": user.name}, "tools": tools, "admin": can("admin.open")}), 200)
    }
}

/// `GET /admin` and `GET /home`.
pub fn route(acc: Shared, shell: Arc<Shell>) -> axum::Router {
    axum::Router::new()
        .route("/admin", axum::routing::get(Accounts::admin_page))
        .route("/home", axum::routing::get(Accounts::home_page))
        .route("/api/admin/me/prefs", axum::routing::get(prefs::list))
        .route("/api/admin/me/prefs/{scope}/{name}", axum::routing::put(prefs::set).delete(prefs::delete))
        .with_state((acc, shell))
}

/// A person's own preferences (#173, `/api/admin/me/prefs`). Not entered in the audit log: they are the person's own, not a change
/// to Relay.
mod prefs {
    use std::sync::Arc;

    use axum::extract::{Path, Request, State};
    use axum::http::HeaderMap;
    use axum::response::{IntoResponse, Response};
    use axum::Json;
    use serde_json::{json, Value};

    use super::Shell;
    use crate::accounts::{detail, Shared};
    use crate::schedules_routes::body_of;
    use crate::serve::Conn;

    type Ctx = State<(Shared, Arc<Shell>)>;
    type Peer = Option<axum::Extension<Conn>>;

    fn failed() -> Response {
        detail(500, "Something went wrong inside Relay")
    }

    /// Core's scope, or a module there is (its own code may use any scope it likes).
    fn known(shell: &Shell, scope: &str) -> bool {
        scope == "core" || shell.registry.ids().contains(&scope)
    }

    pub async fn list(State((acc, _)): Ctx, conn: Peer, headers: HeaderMap) -> Response {
        let who = match acc.caller(&headers, conn.map(|c| c.0), None).await {
            Ok(w) => w,
            Err(r) => return r,
        };
        if who.user.id == 0 {
            return Json(json!({"prefs": {}})).into_response();
        }
        match acc.auth.all_prefs(who.user.id).await {
            Ok(prefs) => Json(json!({"prefs": prefs})).into_response(),
            Err(_) => failed(),
        }
    }

    pub async fn set(State((acc, shell)): Ctx, Path((scope, name)): Path<(String, String)>, conn: Peer, req: Request) -> Response {
        let who = match acc.caller(req.headers(), conn.map(|c| c.0), None).await {
            Ok(w) => w,
            Err(r) => return r,
        };
        let payload = match body_of(req).await {
            Ok(p) => p,
            Err(r) => return r,
        };
        let Some(value) = payload.get("value").cloned() else { return detail(400, "Send the preference as {\"value\": ...}.") };
        if !known(&shell, &scope) {
            return detail(404, "There is no such preference scope.");
        }
        match acc.auth.set_pref(who.user.id, &scope, &name, &value).await {
            Ok(Ok(())) => Json(json!({"ok": true, "scope": scope, "name": name, "value": value})).into_response(),
            Ok(Err(why)) => detail(400, &why),
            Err(_) => failed(),
        }
    }

    pub async fn delete(State((acc, shell)): Ctx, Path((scope, name)): Path<(String, String)>, conn: Peer, headers: HeaderMap) -> Response {
        let who = match acc.caller(&headers, conn.map(|c| c.0), None).await {
            Ok(w) => w,
            Err(r) => return r,
        };
        if !known(&shell, &scope) {
            return detail(404, "There is no such preference scope.");
        }
        let gone: Value = match acc.auth.delete_pref(who.user.id, &scope, &name).await {
            Ok(Ok(gone)) => json!(gone),
            Ok(Err(why)) => return detail(400, why),
            Err(_) => return failed(),
        };
        Json(json!({"ok": true, "deleted": gone})).into_response()
    }
}
