//! The audit log route (`/api/admin/audit`).

use super::request::{Who, Need, SIGNED, failure};
use super::{json, Accounts, Conn, Value, Actor, Search, State, Arc, Request, Response, IntoResponse, Json};

#[derive(serde::Deserialize, Default)]
struct AuditQuery {
    #[serde(default)]
    who: String,
    #[serde(default)]
    kind: String,
    #[serde(default)]
    q: String,
    #[serde(default)]
    days: i64,
    #[serde(default)]
    before: i64,
}

impl Accounts {
    /// Change an account's name as the account behind `request` (a module's "accept the spelling"). The sentence is for the page.
    pub async fn rename_user(&self, parts: &axum::http::request::Parts, user_id: i64, name: &str) -> Result<(), &'static str> {
        const REFUSED: &str = "You cannot change that account's name.";
        let actor = self.caller(&parts.headers, parts.extensions.get::<Conn>().copied(), None).await.map_err(|_| REFUSED)?;
        self.auth.update_user(user_id, relay_auth::UserChanges { name: Some(name), role: None, disabled: None }, Some(&actor.user)).await.map(|_| ()).map_err(|_| REFUSED)
    }

    /// The accounts that are turned on, as a module's person picker shows them.
    pub async fn people(&self) -> Option<Vec<Value>> {
        let rows = self.auth.list_users().await.ok()?;
        Some(rows.into_iter().filter(|u| !u.disabled).map(|u| serde_json::json!({"id": u.id, "name": if !u.name.is_empty() { u.name } else if !u.username.is_empty() { u.username } else { format!("#{}", u.id) }})).collect())
    }

    /// Whose username and password these are, for a module's own sign-in page.
    pub async fn password(&self, username: &str, password: &str) -> Option<(i64, String)> {
        let user = self.auth.authenticate(username, password).await.ok()?;
        let name = if user.name.is_empty() { user.username.clone() } else { user.name.clone() };
        Some((user.id, name))
    }

    /// Whether the account holds `permission` and is not turned off.
    pub async fn user_can(&self, user_id: i64, permission: &str) -> bool {
        matches!(self.auth.get_user(user_id).await, Ok(Some(u)) if !u.disabled && u.can(permission))
    }

    /// The log searched for a module (`audit.search`): `{"entries", "more"}`.
    pub async fn audit_search(&self, actor: Option<&str>, kind: &str, days: Option<i64>, before: Option<i64>) -> Option<Value> {
        let actor = match actor {
            Some("system") => Some(Actor::System),
            Some(id) if !id.is_empty() && id.len() < 10 && id.bytes().all(|b| b.is_ascii_digit()) => id.parse().ok().map(Actor::Id),
            _ => None,
        };
        let search = Search { actor, kind: Some(kind).filter(|k| !k.is_empty()), q: None, days: days.filter(|d| (1..=3650).contains(d)), before: before.filter(|b| *b > 0), limit: None };
        let found = self.auth.search_audit(search).await.ok()?;
        Some(json!({"entries": found.entries, "more": found.more}))
    }

    pub(super) async fn api_audit(State(acc): State<Arc<Accounts>>, conn: Option<axum::Extension<Conn>>, req: Request) -> Response {
        let who = Who::of(req.headers(), conn.map(|c| c.0));
        let _ = need!(acc, who, Need { perm: Some("audit.view"), ..SIGNED });
        let q: AuditQuery = req.uri().query().and_then(|q| serde_urlencoded::from_str(q).ok()).unwrap_or_default();
        let actor = if q.who == "system" {
            Some(Actor::System)
        } else if q.who.is_ascii() && !q.who.is_empty() && q.who.len() < 10 && q.who.bytes().all(|b| b.is_ascii_digit()) {
            q.who.parse().ok().map(Actor::Id)
        } else {
            None
        };
        let kind: String = q.kind.chars().take(64).collect();
        let text: String = q.q.trim().chars().take(100).collect();
        let search = Search {
            actor,
            kind: Some(kind.as_str()).filter(|k| !k.is_empty()),
            q: Some(text.as_str()).filter(|t| !t.is_empty()),
            days: Some(q.days).filter(|d| (1..=3650).contains(d)),
            before: Some(q.before).filter(|b| *b > 0),
            limit: None,
        };
        let found = match acc.auth.search_audit(search).await {
            Ok(f) => f,
            Err(e) => return failure(e),
        };
        let (people, kinds) = match acc.auth.audit_filters().await {
            Ok(found) => found,
            Err(e) => return failure(e),
        };
        let people: Vec<Value> = people.into_iter().map(|(id, name, username)| json!({"id": id, "name": name, "username": username})).collect();
        Json(json!({"entries": found.entries, "more": found.more, "people": people, "kinds": kinds, "keep_days": relay_auth::KEEP_DAYS})).into_response()
    }
}
