//! Phones (`/api/admin/phones*`, `/api/admin/me/phones*`, app/devices.py, #528): every core device with its owner and the parts it holds. A module's part
//! comes from the `devices.part.<kind>` it provides while it is on; sign-in trust and a password session are core's own.

use relay_auth::{Phone, PhoneRefusal};
use relay_core::caps::{DevicePart, DEVICE_PART_PREFIX};

use super::request::{detail, failure, body_object, text, Who, Need, SIGNED};
use super::{json, Response, Accounts, Arc, Value, IntoResponse, Json, Request, User, State, Conn, Path, Shared, Router, get, put, post};

const SIGNIN: &str = "signin";
const SESSION: &str = "session";

fn refused(r: PhoneRefusal) -> Response {
    detail(r.status(), r.message())
}

impl Accounts {
    /// Let the phones list ask the modules for their parts.
    pub fn set_host(&self, host: relay_core::Host) {
        let _ = self.host.set(host);
    }

    fn parts(&self) -> Vec<(String, Arc<DevicePart>)> {
        let mut found = self.host.get().map_or_default(|h| h.using_all::<DevicePart>(DEVICE_PART_PREFIX));
        found.sort_by(|a, b| a.0.cmp(&b.0));
        found
    }

    /// One phone as the list shows it: its own fields and the parts it holds, `[{"kind", "label", "detail"}]`.
    async fn phone_json(&self, p: &Phone, parts: &[(String, Arc<DevicePart>)]) -> Value {
        let mut held = Vec::new();
        if p.pin_sign_in {
            held.push(json!({"kind": SIGNIN, "label": "Sign-in", "detail": ["Signs in with a PIN"]}));
        }
        if p.signed_in {
            held.push(json!({"kind": SESSION, "label": "Signed in", "detail": ["Signed in to Relay in this browser"]}));
        }
        for (kind, part) in parts {
            let lines = (part.describe)(p.id).await;
            if !lines.is_empty() {
                held.push(json!({"kind": kind, "label": part.label, "detail": lines}));
            }
        }
        json!({"id": p.id, "ref": format!("device:relay:{}", p.id), "user_id": p.user_id, "user": p.user, "name": p.name, "platform": p.platform,
               "last_seen": p.last_seen, "created": p.created, "parts": held})
    }

    async fn phones_of(&self, user_id: Option<i64>) -> Response {
        let rows = match self.auth.list_phones(user_id).await {
            Ok(r) => r,
            Err(e) => return failure(e),
        };
        let parts = self.parts();
        let mut out = Vec::new();
        for p in &rows {
            out.push(self.phone_json(p, &parts).await);
        }
        Json(json!({"phones": out})).into_response()
    }

    async fn phone_rename(&self, id: i64, who: &Who, user: &User, req: Request, scope: Option<i64>) -> Response {
        let body = match body_object(&axum::body::to_bytes(req.into_body(), 1 << 16).await.unwrap_or_default()) {
            Ok(b) => b,
            Err(r) => return r,
        };
        let was = match self.auth.phone_of(id, scope).await {
            Ok(p) => p.map(|p| p.name),
            Err(e) => return failure(e),
        };
        let name = text(&body, "name");
        match self.auth.rename_phone(id, name, scope).await {
            Ok(Ok(())) => {
                let summary = if scope.is_some() { "Renamed one of their phones" } else { "Renamed a phone" };
                let was = was.unwrap_or_default();
                self.note(who, user, "phone.rename", summary, &was, Some(json!({"name": name.trim()}))).await;
                self.phones_of(scope).await
            }
            Ok(Err(why)) => refused(why),
            Err(e) => failure(e),
        }
    }

    async fn phone_forget(&self, id: i64, who: &Who, user: &User, scope: Option<i64>) -> Response {
        // Every module's part ends before the device goes. Whose phone it is comes first, so nobody ends another person's.
        let mut kinds: Vec<String> = Vec::new();
        match self.auth.phone_of(id, scope).await {
            Ok(Some(_)) => {
                for (_, part) in self.parts() {
                    if !(part.describe)(id).await.is_empty() {
                        kinds.push(part.kind.clone());
                    }
                    (part.revoke)(id).await;
                }
            }
            Ok(None) => return refused(PhoneRefusal::NoDevice),
            Err(e) => return failure(e),
        }
        let gone = match self.auth.revoke_phone(id, scope).await {
            Ok(Some(g)) => g,
            Ok(None) => return refused(PhoneRefusal::NoDevice),
            Err(e) => return failure(e),
        };
        if gone.pin_sign_in {
            kinds.push(SIGNIN.into());
        }
        if gone.signed_in {
            kinds.push(SESSION.into());
        }
        let summary = if scope.is_some() {
            "Forgot one of their phones: signed it out of sign-in, intercom, check-in and push"
        } else {
            "Forgot a phone: signed it out of sign-in, intercom, check-in and push"
        };
        self.note(who, user, "phone.revoke", summary, &gone.name, Some(json!({"parts": kinds}))).await;
        self.phones_of(scope).await
    }

    pub(super) async fn api_phones(State(acc): State<Arc<Accounts>>, conn: Option<axum::Extension<Conn>>, req: Request) -> Response {
        let who = Who::of(req.headers(), conn.map(|c| c.0));
        let _ = need!(acc, who, Need { perm: Some("users.view"), ..SIGNED });
        acc.phones_of(None).await
    }

    pub(super) async fn api_phone_rename(State(acc): State<Arc<Accounts>>, conn: Option<axum::Extension<Conn>>, Path(id): Path<i64>, req: Request) -> Response {
        let who = Who::of(req.headers(), conn.map(|c| c.0));
        let user = need!(acc, who, Need { perm: Some("users.manage"), ..SIGNED });
        acc.phone_rename(id, &who, &user, req, None).await
    }

    pub(super) async fn api_phone_forget(State(acc): State<Arc<Accounts>>, conn: Option<axum::Extension<Conn>>, Path(id): Path<i64>, req: Request) -> Response {
        let who = Who::of(req.headers(), conn.map(|c| c.0));
        let user = need!(acc, who, Need { perm: Some("users.manage"), ..SIGNED });
        acc.phone_forget(id, &who, &user, None).await
    }

    pub(super) async fn api_phone_merge(State(acc): State<Arc<Accounts>>, conn: Option<axum::Extension<Conn>>, Path(id): Path<i64>, req: Request) -> Response {
        let who = Who::of(req.headers(), conn.map(|c| c.0));
        let user = need!(acc, who, Need { perm: Some("users.manage"), ..SIGNED });
        let body = match body_object(&axum::body::to_bytes(req.into_body(), 1 << 16).await.unwrap_or_default()) {
            Ok(b) => b,
            Err(r) => return r,
        };
        let Some(into) = body.get("into").and_then(Value::as_i64) else { return refused(PhoneRefusal::NoDevice) };
        let name_of = |p: Option<Phone>| p.map_or_default(|p| p.name);
        let (from, to) = match (acc.auth.phone_of(id, None).await, acc.auth.phone_of(into, None).await) {
            (Ok(from), Ok(to)) => (name_of(from), name_of(to)),
            (Err(e), _) | (_, Err(e)) => return failure(e),
        };
        match acc.auth.merge_phones(into, id, None).await {
            Ok(Ok(())) => {
                acc.note(&who, &user, "phone.merge", "Merged two phones into one", &to, Some(json!({"merged": from}))).await;
                acc.phones_of(None).await
            }
            Ok(Err(why)) => refused(why),
            Err(e) => failure(e),
        }
    }

    pub(super) async fn api_me_phones(State(acc): State<Arc<Accounts>>, conn: Option<axum::Extension<Conn>>, req: Request) -> Response {
        let who = Who::of(req.headers(), conn.map(|c| c.0));
        let user = need!(acc, who, Need { tokens: false, ..SIGNED });
        acc.phones_of(Some(user.id)).await
    }

    pub(super) async fn api_me_phone_rename(State(acc): State<Arc<Accounts>>, conn: Option<axum::Extension<Conn>>, Path(id): Path<i64>, req: Request) -> Response {
        let who = Who::of(req.headers(), conn.map(|c| c.0));
        let user = need!(acc, who, Need { tokens: false, ..SIGNED });
        acc.phone_rename(id, &who, &user, req, Some(user.id)).await
    }

    pub(super) async fn api_me_phone_forget(State(acc): State<Arc<Accounts>>, conn: Option<axum::Extension<Conn>>, Path(id): Path<i64>, req: Request) -> Response {
        let who = Who::of(req.headers(), conn.map(|c| c.0));
        let user = need!(acc, who, Need { tokens: false, ..SIGNED });
        acc.phone_forget(id, &who, &user, Some(user.id)).await
    }
}

/// The phones routes, for the server to merge when it serves them (see the file's note).
pub fn routes(acc: Shared) -> Router {
    Router::new()
        .route("/api/admin/phones", get(Accounts::api_phones))
        .route("/api/admin/phones/{id}", put(Accounts::api_phone_rename).delete(Accounts::api_phone_forget))
        .route("/api/admin/phones/{id}/merge", post(Accounts::api_phone_merge))
        .route("/api/admin/me/phones", get(Accounts::api_me_phones))
        .route("/api/admin/me/phones/{id}", put(Accounts::api_me_phone_rename).delete(Accounts::api_me_phone_forget))
        .with_state(acc)
}
