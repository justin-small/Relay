//! Intercom's admin and phone routes (`routes.py`): channels and members, the production label, the connection log, signed-in phones, and a phone
//! signing itself in, the live page and the watchdog's cards. Mounted by the registry, so every one answers 404 while the module is off. A route gated
//! with [`gate`] answers 401 or 403 first.

use axum::body::Body;
use axum::extract::ws::WebSocketUpgrade;
use axum::extract::{Path, RawQuery, State};
use axum::http::header::{CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_TYPE};
use axum::http::request::Parts;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use http_body_util::BodyExt;
use relay_core::access::Peer;
use relay_core::caps::{pairing_code, PanelCert, PanelsCap, PANELS, PANEL_CERT};
use relay_core::fanout;
use relay_core::gate::gate;
use serde_json::{json, Value};
use sqlx::SqlitePool;
use tokio::sync::watch;

use std::sync::Arc;
use std::time::Duration;

use crate::presence::Presence;
use crate::store::{self, Invalid};
use crate::{devices, live, livekit, rtcproxy, settings, webhook, Ctx};

const LOG_HOURS: [i64; 4] = [1, 24, 168, 720];

fn error(status: u16, text: &str) -> Response {
    (StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_REQUEST), Json(json!({"error": text}))).into_response()
}

fn pool(ctx: &Ctx) -> Result<SqlitePool, Response> {
    ctx.pool.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone().ok_or_else(|| error(503, "The user database is not available."))
}

fn fail(e: Invalid) -> Response {
    error(e.status, e.text)
}

/// The body as a JSON object up to `limit` bytes; anything else is `{}` (Python's `_json`).
async fn object(body: Body, limit: usize) -> Value {
    let mut out = Vec::new();
    let mut body = body;
    while let Some(Ok(frame)) = body.frame().await {
        if let Some(d) = frame.data_ref() {
            out.extend_from_slice(d);
            if out.len() > limit {
                return json!({});
            }
        }
    }
    serde_json::from_slice::<Value>(&out).ok().filter(Value::is_object).unwrap_or_else(|| json!({}))
}

fn user_agent(parts: &Parts) -> String {
    parts.headers.get("user-agent").and_then(|v| v.to_str().ok()).unwrap_or("").to_owned()
}

async fn actor(ctx: &Ctx, parts: &Parts) -> Option<i64> {
    ctx.host.caller(parts).await.map(|c| c.id)
}

pub fn router(ctx: Ctx) -> Router {
    let h = ctx.host.clone();
    let (view, manage, member) = (|r| gate(&h, "intercom.view", r), |r| gate(&h, "intercom.manage", r), |r| gate(&h, "intercom.use", r));
    let run = |r| gate(&h, "intercom.live", r);
    Router::new()
        .route("/api/admin/intercom/health", view(get(health_view)))
        .route("/api/admin/intercom/live", view(get(live_view)))
        .route("/api/admin/intercom/live/stream", view(get(live_stream)))
        .route("/api/admin/intercom/live/mute-all", run(post(mute_all)))
        .route("/api/admin/intercom/live/release-all", run(post(release_all)))
        .route("/api/admin/intercom/live/channels/{id}/mute", run(post(mute_channel)))
        .route("/api/admin/intercom/live/users/{id}/mute", run(post(mute_user)))
        .route("/api/admin/intercom/live/production", run(put(live_production)))
        .route("/api/admin/intercom/production/plan", manage(get(production_plan)))
        .route("/api/admin/intercom", view(get(server_view)))
        .route("/api/admin/intercom/restart", manage(post(server_restart)))
        .route("/api/admin/intercom/events", view(get(events_list)))
        .route("/api/admin/intercom/events.csv", view(get(events_csv)))
        .route("/api/admin/intercom/production", view(get(production_get)).merge(manage(put(production_set))))
        .route("/api/admin/intercom/health/thresholds", manage(put(thresholds_save)))
        .route("/api/admin/intercom/phones", manage(get(phones)))
        .route("/api/admin/intercom/phones/signout-all", manage(post(phones_sign_out_all)))
        .route("/api/admin/intercom/phones/{id}/rename", manage(post(phone_rename)))
        .route("/api/admin/intercom/phones/{id}", manage(delete(phone_sign_out)))
        .route("/api/admin/intercom/channels", manage(get(channels_list)).merge(manage(post(channel_new))))
        .route("/api/admin/intercom/channels/reorder", manage(post(channels_reorder)))
        .route("/api/admin/intercom/channels/{id}", manage(get(channel_get)).merge(manage(put(channel_save))).merge(manage(delete(channel_delete))))
        .route("/api/admin/intercom/people", manage(get(people)))
        .route("/intercom/ws", get(socket))
        .route(rtcproxy::PATH, get(signal))
        // Public on purpose: the signature in Authorization is the credential.
        .route(webhook::PATH, post(livekit_webhook))
        .route("/intercom/api/phones", member(post(phone_sign_in)))
        .route("/intercom/api/my-phones", member(get(my_phones)))
        .route("/intercom/api/my-phones/{id}/rename", member(post(my_phone_rename)))
        .route("/intercom/api/my-phones/{id}", member(delete(my_phone_sign_out)))
        .with_state(ctx)
}

// ---------------------------------------------------------------------------------------------------------- the media server

/// LiveKit's state and log tail. No key, secret or config text: they never leave the server.
async fn server_view(State(ctx): State<Ctx>) -> Response {
    match ctx.server() {
        Some(server) => Json(server.view()).into_response(),
        None => error(503, "The intercom is starting."),
    }
}

async fn server_restart(State(ctx): State<Ctx>) -> Response {
    if let Some(server) = ctx.server() {
        server.restart().await;
    }
    server_view(State(ctx)).await
}

// ---------------------------------------------------------------------------------------------------------- the log

fn since(hours: Option<&str>) -> (String, i64) {
    let h = hours.and_then(|h| h.trim().parse::<i64>().ok()).filter(|h| LOG_HOURS.contains(h)).unwrap_or(24);
    (format!("-{h} hours"), h)
}

fn query_of(raw: &Option<String>, key: &str) -> Option<String> {
    raw.as_deref()?.split('&').find_map(|p| p.split_once('=').filter(|(k, _)| *k == key).map(|(_, v)| v.replace('+', " ")))
}

async fn since_iso(pool: &SqlitePool, modifier: &str) -> Result<String, Invalid> {
    Ok(sqlx::query_scalar("select strftime('%Y-%m-%dT%H:%M:%SZ', 'now', ?)").bind(modifier).fetch_one(pool).await?)
}

/// The most log rows the page is sent.
const EVENTS_SHOWN: i64 = 500;

async fn events_list(State(ctx): State<Ctx>, RawQuery(q): RawQuery) -> Response {
    let pool = match pool(&ctx) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let (modifier, hours) = since(query_of(&q, "hours").as_deref());
    let kind: String = query_of(&q, "kind").unwrap_or_default().chars().take(40).collect();
    let from = match since_iso(&pool, &modifier).await {
        Ok(s) => s,
        Err(e) => return fail(e),
    };
    match store::events_since(&pool, &from, &kind, EVENTS_SHOWN + 1).await {
        Ok(mut rows) => {
            let shown = usize::try_from(EVENTS_SHOWN).unwrap_or(usize::MAX);
            let more = rows.len() > shown;
            rows.truncate(shown);
            Json(json!({"events": rows, "hours": hours, "more": more})).into_response()
        }
        Err(e) => fail(e),
    }
}

/// A CSV cell a spreadsheet will not run as a formula.
fn cell(v: &Value) -> String {
    let text = v.as_str().map_or_else(|| compact(v), str::to_owned);
    // The guard looks at the text itself: a quoted cell starts with a quote.
    let text = if text.starts_with(['=', '+', '-', '@', '\t', '\r']) { format!("'{text}") } else { text };
    if text.contains([',', '"', '\n', '\r']) { format!("\"{}\"", text.replace('"', "\"\"")) } else { text }
}

/// JSON with sorted keys and no spaces (`json.dumps(sort_keys=True, separators=(",", ":"))`).
fn compact(v: &Value) -> String {
    match v {
        Value::Object(m) => {
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            format!("{{{}}}", keys.iter().map(|k| format!("{}:{}", Value::String((*k).clone()), compact(&m[*k]))).collect::<Vec<_>>().join(","))
        }
        Value::Array(a) => format!("[{}]", a.iter().map(compact).collect::<Vec<_>>().join(",")),
        other => other.to_string(),
    }
}

async fn events_csv(State(ctx): State<Ctx>, RawQuery(q): RawQuery) -> Response {
    let pool = match pool(&ctx) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let (modifier, _) = since(query_of(&q, "hours").as_deref());
    let rows = match since_iso(&pool, &modifier).await {
        Ok(from) => store::events_since(&pool, &from, "", 50000).await,
        Err(e) => Err(e),
    };
    let rows = match rows {
        Ok(r) => r,
        Err(e) => return fail(e),
    };
    let mut out = String::from("\u{feff}time (UTC),event,person,phone,channel,by,detail\r\n");
    for r in &rows {
        let detail = r.get("detail").filter(|d| d.as_object().is_some_and(|o| !o.is_empty())).map_or_default(cell);
        let mut cells: Vec<String> = ["at", "kind", "user", "device", "channel", "actor"].iter().map(|k| cell(&r[*k])).collect();
        cells.push(detail);
        out.push_str(&cells.join(","));
        out.push_str("\r\n");
    }
    let stamp: String = sqlx::query_scalar("select strftime('%Y%m%d-%H%M', 'now')").fetch_one(&pool).await.unwrap_or_default();
    Response::builder()
        .header(CONTENT_TYPE, "text/csv; charset=utf-8")
        .header(CONTENT_DISPOSITION, format!("attachment; filename=\"intercom-log-{stamp}.csv\""))
        .header(CACHE_CONTROL, "no-store")
        .body(Body::from(out))
        .unwrap_or_else(|_| error(500, "Internal error"))
}

async fn thresholds_save(State(ctx): State<Ctx>, parts: Parts, body: Body) -> Response {
    let d = object(body, 2048).await;
    // `{}` for the thresholds is "back to the defaults"; a body that says nothing known is refused, not taken for that.
    let Some(sent) = d.get("thresholds").and_then(Value::as_object) else { return error(400, "Send the thresholds to save.") };
    let known = settings::clean_thresholds(&Value::Null);
    if !sent.is_empty() && !sent.keys().any(|k| known.get(k).is_some()) {
        return error(400, "Those are not thresholds Relay knows.");
    }
    let thresholds = settings::clean_thresholds(&d["thresholds"]);
    let saved = ctx.host.update_settings(settings::KEY, |stored| {
        if stored.as_object().is_none_or(serde_json::Map::is_empty) {
            *stored = settings::defaults();
        }
        stored["thresholds"] = thresholds;
        Ok::<(), ()>(())
    });
    if saved.is_err() {
        return error(500, "Internal error");
    }
    if let Ok(pool) = pool(&ctx) {
        let who = actor(&ctx, &parts).await;
        if let Ok(mut tx) = relay_core::db::write(&pool).await {
            if store::log_event(&mut tx, "thresholds_changed", None, None, None, who, &json!({})).await.is_ok() {
                tx.commit().await.ok();
            }
        }
    }
    // The whole health view: the page draws the answer.
    health_view(State(ctx)).await
}

// ---------------------------------------------------------------------------------------------------------- phones

/// A phone as the pages see it: no credential, no hash. A phone is "On intercom" only while its socket is open.
fn phone(row: &Value, live: Option<&Presence>) -> Value {
    let online = live.is_some_and(|l| row["id"].as_i64().is_some_and(|id| l.online(id)));
    let status = if online { "On intercom" } else if row["stale"] == json!(true) { "Expired" } else { "Idle" };
    json!({"id": row["id"], "user_id": row["user_id"], "user": row["user"], "name": row["name"], "platform": row["platform"], "signed_in": row["signed_in"],
           "last_seen": row["last_seen"], "renews_at": row["renews_at"], "status": status})
}

async fn phone_sign_in(State(ctx): State<Ctx>, parts: Parts, body: Body) -> Response {
    let (pool, Some(me)) = (match pool(&ctx) { Ok(p) => p, Err(r) => return r }, ctx.host.caller(&parts).await) else { return error(401, "Sign in required") };
    let d = object(body, 2048).await;
    match devices::create(&pool, me.id, d.get("name").unwrap_or(&Value::Null), &user_agent(&parts), d.get("platform").unwrap_or(&Value::Null), None).await {
        Ok((credential, row)) => {
            // So signing out of Relay here ends it, even if it never connects.
            if let (Some((_, key)), Some(id)) = (ctx.host.session(&parts).await, row["id"].as_i64()) {
                if let Err(e) = devices::bind_session(&pool, id, &key).await {
                    return fail(e);
                }
            }
            Json(json!({"credential": credential, "phone": row})).into_response()
        }
        Err(e) => fail(e),
    }
}

async fn my_phones(State(ctx): State<Ctx>, parts: Parts) -> Response {
    let (pool, Some(me)) = (match pool(&ctx) { Ok(p) => p, Err(r) => return r }, ctx.host.caller(&parts).await) else { return error(401, "Sign in required") };
    match devices::listing(&pool, Some(me.id)).await {
        Ok(rows) => Json(json!({"phones": rows.iter().map(|r| phone(r, presence(&ctx).as_deref())).collect::<Vec<_>>()})).into_response(),
        Err(e) => fail(e),
    }
}

async fn my_phone_rename(State(ctx): State<Ctx>, Path(id): Path<i64>, parts: Parts, body: Body) -> Response {
    let (pool, Some(me)) = (match pool(&ctx) { Ok(p) => p, Err(r) => return r }, ctx.host.caller(&parts).await) else { return error(401, "Sign in required") };
    let d = object(body, 2048).await;
    match devices::rename(&pool, id, d.get("name").unwrap_or(&Value::Null), Some(me.id)).await {
        Ok(()) => Json(json!({"ok": true})).into_response(),
        Err(e) => fail(e),
    }
}

async fn my_phone_sign_out(State(ctx): State<Ctx>, Path(id): Path<i64>, parts: Parts) -> Response {
    let (pool, Some(me)) = (match pool(&ctx) { Ok(p) => p, Err(r) => return r }, ctx.host.caller(&parts).await) else { return error(401, "Sign in required") };
    sign_out(&ctx, &pool, id, Some(me.id), Some(me.id)).await
}

async fn sign_out(ctx: &Ctx, pool: &SqlitePool, id: i64, owner: Option<i64>, by: Option<i64>) -> Response {
    match devices::revoke(pool, id, owner, by).await {
        Ok(Some((device, user))) => {
            if let Some(live) = presence(ctx) {
                live.revoked(device, user).await;
            }
            Json(json!({"ok": true})).into_response()
        }
        Ok(None) => error(404, "That phone is not signed in any more."),
        Err(e) => fail(e),
    }
}

async fn phones(State(ctx): State<Ctx>) -> Response {
    let pool = match pool(&ctx) {
        Ok(p) => p,
        Err(r) => return r,
    };
    match devices::listing(&pool, None).await {
        Ok(rows) => Json(json!({"phones": rows.iter().map(|r| phone(r, presence(&ctx).as_deref())).collect::<Vec<_>>()})).into_response(),
        Err(e) => fail(e),
    }
}

async fn phones_sign_out_all(State(ctx): State<Ctx>, parts: Parts) -> Response {
    let pool = match pool(&ctx) {
        Ok(p) => p,
        Err(r) => return r,
    };
    match devices::revoke_all(&pool, actor(&ctx, &parts).await).await {
        Ok(gone) => {
            if let Some(live) = presence(&ctx) {
                for (device, user) in &gone {
                    live.revoked(*device, *user).await;
                }
            }
            Json(json!({"signed_out": gone.len()})).into_response()
        }
        Err(e) => fail(e),
    }
}

async fn phone_rename(State(ctx): State<Ctx>, Path(id): Path<i64>, body: Body) -> Response {
    let pool = match pool(&ctx) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let d = object(body, 2048).await;
    match devices::rename(&pool, id, d.get("name").unwrap_or(&Value::Null), None).await {
        Ok(()) => Json(json!({"ok": true})).into_response(),
        Err(e) => fail(e),
    }
}

async fn phone_sign_out(State(ctx): State<Ctx>, Path(id): Path<i64>, parts: Parts) -> Response {
    let pool = match pool(&ctx) {
        Ok(p) => p,
        Err(r) => return r,
    };
    sign_out(&ctx, &pool, id, None, actor(&ctx, &parts).await).await
}

// ---------------------------------------------------------------------------------------------------------- channels

async fn channels_list(State(ctx): State<Ctx>) -> Response {
    let pool = match pool(&ctx) {
        Ok(p) => p,
        Err(r) => return r,
    };
    match store::channel_table(&pool).await {
        Ok(rows) => Json(json!({"channels": rows})).into_response(),
        Err(e) => fail(e),
    }
}

/// What phones may use changed: the phones of `users` are sent it (`None` is every phone, an empty list is none: only the label's readers follow).
fn told(ctx: &Ctx, users: Option<&[i64]>) {
    let ids = users.map_or_else(|| "*".to_owned(), |u| u.iter().map(ToString::to_string).collect::<Vec<_>>().join(","));
    ctx.host.announce(crate::CONFIG_CHANGED, &ids);
}

/// A member's rights on a channel changed (or, with no user, the channel went): the live rooms and talk leases follow.
fn rights_changed(ctx: &Ctx, user: Option<i64>, channel: i64) {
    ctx.host.announce(crate::MEMBER_CHANGED, &format!("{},{channel}", user.map_or_else(|| "-".to_owned(), |u| u.to_string())));
}

fn presence(ctx: &Ctx) -> Option<Arc<Presence>> {
    ctx.live.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
}

/// The phone's socket. It signs in with its device credential, not a cookie or a password.
async fn socket(State(ctx): State<Ctx>, parts: Parts, upgrade: WebSocketUpgrade) -> Response {
    let Some(live) = presence(&ctx) else { return error(503, "The intercom is starting.") };
    let ip = parts.extensions.get::<Peer>().map_or_default(|p| p.0.to_string());
    let session = ctx.host.session(&parts).await;
    upgrade.max_message_size(16 * 1024).on_upgrade(move |ws| async move { live.serve(ws, &ip, session).await }).into_response()
}

/// The proxy to LiveKit's signalling, for a phone that is signed in right now. Refused before the upgrade.
async fn signal(State(ctx): State<Ctx>, parts: Parts, RawQuery(q): RawQuery, upgrade: WebSocketUpgrade) -> Response {
    let refuse = || error(403, "Sign in to the intercom first.");
    let Some(live) = presence(&ctx) else { return refuse() };
    let ip = parts.extensions.get::<Peer>().map_or_default(|p| p.0.to_string());
    if live.too_many_bad(&ip, false) {
        return refuse();
    }
    let query: String = q.unwrap_or_default().chars().take(rtcproxy::MAX_QUERY).collect();
    let authorization = parts.headers.get("authorization").and_then(|v| v.to_str().ok()).unwrap_or("");
    let token = rtcproxy::token_from(&query, authorization);
    let has_authorization = !authorization.is_empty();
    let Ok((key, secret)) = live.rooms().keys() else { return refuse() };
    let who = rtcproxy::check_token(&token, &key, &secret, livekit::unix_now()).filter(|(user, device)| live.user_of(*device) == Some(*user));
    let Some((user, device)) = who else {
        live.too_many_bad(&ip, true);
        return refuse();
    };
    let net = ctx.host.net().clone();
    let port = live.rooms().port();
    upgrade
        .max_message_size(rtcproxy::MAX_FRAME)
        .on_upgrade(move |ws| async move {
            let upstream = rtcproxy::connect(&net, port, &query, has_authorization.then_some(token.as_str())).await;
            rtcproxy::pump(live, device, user, ws, upstream).await;
        })
        .into_response()
}

/// An event from livekit-server: logged, and the live rooms brought into line.
async fn livekit_webhook(State(ctx): State<Ctx>, parts: Parts, body: Body) -> Response {
    let (Ok(pool), Some(live)) = (pool(&ctx), presence(&ctx)) else { return error(503, "The intercom is starting.") };
    let Ok(body) = axum::body::to_bytes(body, webhook::MAX_BODY).await else { return error(413, "Too large.") };
    let authorization = parts.headers.get("authorization").and_then(|v| v.to_str().ok()).unwrap_or("");
    let signed = live.rooms().keys().is_ok_and(|(key, secret)| webhook::verify(authorization, &body, &key, &secret, livekit::unix_now()));
    if !signed {
        return error(401, "Unauthorized");
    }
    if let Some(event) = webhook::parse(&body) {
        if webhook::record(&pool, &event).await.is_err() {
            tracing::warn!("intercom: a LiveKit event could not be logged");
        }
        live.rooms().event(event.kind, event.channel, event.user, event.device).await;
    }
    Json(json!({"ok": true})).into_response()
}

async fn channel_new(State(ctx): State<Ctx>, parts: Parts, body: Body) -> Response {
    let pool = match pool(&ctx) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let d = object(body, 65536).await;
    match store::new_channel(&pool, &d, actor(&ctx, &parts).await).await {
        Ok(row) => {
            let name = row["name"].as_str().unwrap_or_default();
            ctx.host.note(&parts, "intercom.channel_add", &format!("Added the intercom channel {name}"), &row["id"].to_string(), None).await;
            ctx.gear_changed(&pool).await;
            told(&ctx, Some(&[]));
            Json(json!({"channel": row})).into_response()
        }
        Err(e) => fail(e),
    }
}

async fn channels_reorder(State(ctx): State<Ctx>, parts: Parts, body: Body) -> Response {
    let pool = match pool(&ctx) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let d = object(body, 65536).await;
    match store::reorder_channels(&pool, d.get("ids").unwrap_or(&Value::Null), actor(&ctx, &parts).await).await {
        Ok(()) => {
            ctx.gear_changed(&pool).await;
            told(&ctx, None);
            Json(json!({"ok": true})).into_response()
        }
        Err(e) => fail(e),
    }
}

fn panel_name(ctx: &Ctx, panel: &str) -> Option<String> {
    ctx.host.using::<PanelsCap>(PANELS).filter(|p| p.0.known(panel)).map(|p| p.0.display_name(panel))
}

fn panel_code(ctx: &Ctx, key: &str) -> Option<String> {
    ctx.host.using::<PanelCert>(PANEL_CERT).map(|c| pairing_code(&(c.fingerprint)(), key))
}

/// The panels that can be added to a channel: those asking to be paired (with the code each shows), then those
/// already paired.
async fn waiting_panels(ctx: &Ctx, pool: &SqlitePool) -> Vec<Value> {
    let asking = presence(ctx).map_or_default(|p| p.panels.all());
    let mut out: Vec<Value> = asking
        .iter()
        .filter_map(|(panel, key)| Some(json!({"panel": panel, "name": panel_name(ctx, panel)?, "code": panel_code(ctx, key)?})))
        .collect();
    for (panel, name) in crate::panels::known(pool).await.unwrap_or_default() {
        if !asking.iter().any(|(p, _)| *p == panel) {
            out.push(json!({"panel": panel, "name": name}));
        }
    }
    out
}

/// The save's panels. One that sends the code of a waiting panel is paired with that panel's key.
fn wanted_panels(ctx: &Ctx, list: &Value) -> Result<Vec<crate::panels::Wanted>, Invalid> {
    let list = list.as_array().ok_or(Invalid::new("The panel list is missing."))?;
    let asking = presence(ctx).map_or_default(|p| p.panels.all());
    let mut want: Vec<crate::panels::Wanted> = Vec::new();
    for item in list.iter().take(crate::panels::PENDING_MAX) {
        let panel = item["panel"].as_str().ok_or(Invalid::new("A panel is missing."))?;
        let pair = match item["code"].as_str() {
            Some(code) => Some(
                asking
                    .iter()
                    .find(|(p, key)| p == panel && panel_code(ctx, key).as_deref() == Some(code))
                    .map(|(_, key)| key.clone())
                    .ok_or(Invalid::with(409, "That panel is not waiting with that code. Open its intercom screen and try again."))?,
            ),
            None => None,
        };
        let priority = match item.get("priority") {
            Some(v) => v.as_i64().filter(|p| (1..=9).contains(p)).ok_or(Invalid::new("Priority must be a whole number from 1 to 9."))?,
            None => 5,
        };
        let on = |k: &str| item[k].as_bool().unwrap_or_else(|| item[k].as_i64().is_some_and(|i| i != 0));
        want.retain(|w| w.panel != panel);
        want.push(crate::panels::Wanted {
            panel: panel.to_owned(),
            name: panel_name(ctx, panel).unwrap_or_else(|| "Panel".to_owned()),
            can_talk: on("can_talk"),
            can_listen: on("can_listen"),
            priority,
            pair,
        });
    }
    Ok(want)
}

async fn channel_get(State(ctx): State<Ctx>, Path(id): Path<i64>) -> Response {
    let pool = match pool(&ctx) {
        Ok(p) => p,
        Err(r) => return r,
    };
    match store::channel_view(&pool, id).await {
        Ok(Some(mut row)) => {
            row["waiting"] = Value::Array(waiting_panels(&ctx, &pool).await);
            Json(json!({"channel": row})).into_response()
        }
        Ok(None) => error(404, "That channel does not exist."),
        Err(e) => fail(e),
    }
}

async fn channel_save(State(ctx): State<Ctx>, Path(id): Path<i64>, parts: Parts, body: Body) -> Response {
    let pool = match pool(&ctx) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let d = object(body, 65536).await;
    let wanted = match d.get("panels") {
        Some(list) => match wanted_panels(&ctx, list) {
            Ok(w) => Some(w),
            Err(e) => return fail(e),
        },
        None => None,
    };
    match store::save_channel(&pool, id, &d, wanted.as_deref(), actor(&ctx, &parts).await).await {
        Ok(saved) => {
            if let (Some(live), Some(wanted)) = (presence(&ctx), &wanted) {
                crate::panels::paired(&live.panels, wanted);
            }
            let mut who = saved.touched.clone();
            if saved.settings_changed {
                who.extend(saved.members.iter().copied());
            }
            for user in &saved.touched {
                rights_changed(&ctx, Some(*user), id);
            }
            ctx.gear_changed(&pool).await;
            told(&ctx, Some(&who));
            Json(json!({"channel": saved.channel})).into_response()
        }
        Err(e) => fail(e),
    }
}

async fn channel_delete(State(ctx): State<Ctx>, Path(id): Path<i64>, parts: Parts) -> Response {
    let pool = match pool(&ctx) {
        Ok(p) => p,
        Err(r) => return r,
    };
    match store::remove_channel(&pool, id, actor(&ctx, &parts).await).await {
        Ok(Some(users)) => {
            rights_changed(&ctx, None, id);
            ctx.gear_changed(&pool).await;
            told(&ctx, Some(&users));
            Json(json!({"ok": true})).into_response()
        }
        Ok(None) => error(404, "That channel does not exist."),
        Err(e) => fail(e),
    }
}

/// Relay accounts that may use the intercom, for the Add a user search (name or username contains `q`, at most 50).
async fn people(State(ctx): State<Ctx>, RawQuery(q): RawQuery) -> Response {
    let needle: String = query_of(&q, "q").unwrap_or_default().trim().to_lowercase().chars().take(60).collect();
    let Some(list) = ctx.host.people().await else { return Json(json!({"people": []})).into_response() };
    let mut out = Vec::new();
    for p in list {
        let id = p["id"].as_i64().unwrap_or(0);
        let name = p["name"].as_str().unwrap_or("");
        if (needle.is_empty() || name.to_lowercase().contains(&needle)) && ctx.host.user_can(id, "intercom.use").await {
            out.push(json!({"id": id, "name": name, "username": p.get("username").and_then(Value::as_str).unwrap_or("")}));
        }
    }
    out.truncate(50);
    Json(json!({"people": out})).into_response()
}

async fn production_get(State(ctx): State<Ctx>) -> Response {
    let pool = match pool(&ctx) {
        Ok(p) => p,
        Err(r) => return r,
    };
    match store::production(&pool).await {
        Ok(label) => Json(json!({"label": label, "plan_available": plan_label(&ctx).is_some()})).into_response(),
        Err(e) => fail(e),
    }
}

/// Today's plan name from whichever module follows plans; `None` when none is switched on.
fn plan_label(ctx: &Ctx) -> Option<String> {
    ctx.host.using::<relay_core::caps::PlanCap>(relay_core::caps::PLAN).map(|p| (p.label)())
}

async fn production_plan(State(ctx): State<Ctx>) -> Response {
    match plan_label(&ctx) {
        Some(label) => Json(json!({"label": label})).into_response(),
        None => error(404, "No plan source is switched on."),
    }
}

// ---------------------------------------------------------------------------------------------------------- the watchdog and the live page

async fn health_view(State(ctx): State<Ctx>) -> Response {
    match ctx.watchdog() {
        Some(w) => Json(w.view()).into_response(),
        None => error(503, "The intercom is starting."),
    }
}

/// What the live page needs: the database, the phones, the arbiter and the watchdog.
async fn snapshot(ctx: &Ctx) -> Result<Value, Response> {
    let pool = pool(ctx)?;
    let (Some(phones), Some(watchdog)) = (ctx.live(), ctx.watchdog()) else { return Err(error(503, "The intercom is starting.")) };
    live::snapshot(&pool, &phones, phones.arbiter(), &watchdog).await.map_err(fail)
}

async fn live_view(State(ctx): State<Ctx>) -> Response {
    match snapshot(&ctx).await {
        Ok(v) => Json(v).into_response(),
        Err(r) => r,
    }
}

/// The one producer of the live page's frames: the state now, after every change, and every couple of seconds.
async fn live_produce(out: watch::Sender<Option<bytes::Bytes>>, ctx: Ctx) {
    let mut changes = ctx.changed.subscribe();
    loop {
        changes.borrow_and_update();
        let Ok(state) = snapshot(&ctx).await else { return };
        out.send_replace(Some(bytes::Bytes::from(format!("data: {state}\n\n"))));
        tokio::select! {
            got = changes.changed() => {
                if got.is_err() {
                    return;
                }
                tokio::time::sleep(Duration::from_secs_f64(live::COALESCE_S)).await;
            }
            () = tokio::time::sleep(Duration::from_secs_f64(live::REFRESH_S)) => {}
            () = ctx.host.shutdown.wait() => return,
        }
    }
}

/// The page's open stream: the whole state at once, after every change, and every couple of seconds. It ends with the module or the server.
async fn live_stream(State(ctx): State<Ctx>) -> Response {
    let shared = ctx.live_feed.subscribe((), |out| live_produce(out, ctx.clone()));
    let events = futures_util::stream::unfold((shared, ctx.host.shutdown),|(mut shared, shutdown)| async move {
        let frame = tokio::select! {
            got = fanout::next(&mut shared) => got?,
            () = shutdown.wait() => return None,
        };
        Some((Ok::<_, std::convert::Infallible>(frame), (shared, shutdown)))
    });
    Response::builder()
        .header(CONTENT_TYPE, "text/event-stream")
        .header(CACHE_CONTROL, "no-store")
        .header("X-Accel-Buffering", "no")
        .body(Body::from_stream(events))
        .unwrap_or_else(|_| error(500, "Internal error"))
}

/// An operator's override: done in the arbiter, logged with who did it, shown at once.
async fn done(ctx: &Ctx, parts: &Parts, kind: &str, user: Option<i64>, channel: Option<i64>) -> Response {
    let by = actor(ctx, parts).await;
    let logged = match pool(ctx) {
        Ok(pool) => store::note(&pool, kind, user, channel, by, &json!({})).await,
        Err(r) => return r,
    };
    ctx.bump();
    match logged {
        Ok(()) => Json(json!({"ok": true})).into_response(),
        Err(e) => fail(e),
    }
}

/// `on` is true unless the page says false.
async fn wants_on(body: Body) -> bool {
    object(body, 1024).await.get("on") != Some(&Value::Bool(false))
}

async fn mute_all(State(ctx): State<Ctx>, parts: Parts, body: Body) -> Response {
    let Some(phones) = ctx.live() else { return error(503, "The intercom is starting.") };
    let on = wants_on(body).await;
    phones.arbiter().mute_all(on).await;
    done(&ctx, &parts, if on { "mute_all" } else { "unmute_all" }, None, None).await
}

async fn release_all(State(ctx): State<Ctx>, parts: Parts) -> Response {
    let Some(phones) = ctx.live() else { return error(503, "The intercom is starting.") };
    phones.arbiter().release_all().await;
    done(&ctx, &parts, "release_all", None, None).await
}

async fn mute_channel(State(ctx): State<Ctx>, Path(id): Path<i64>, parts: Parts, body: Body) -> Response {
    let (pool, Some(phones)) = (match pool(&ctx) { Ok(p) => p, Err(r) => return r }, ctx.live()) else { return error(503, "The intercom is starting.") };
    match store::channel_exists(&pool, id).await {
        Ok(true) => {}
        Ok(false) => return error(404, "That channel does not exist."),
        Err(e) => return fail(e),
    }
    let on = wants_on(body).await;
    phones.arbiter().mute_channel(id, on).await;
    done(&ctx, &parts, if on { "mute_channel" } else { "unmute_channel" }, None, Some(id)).await
}

async fn mute_user(State(ctx): State<Ctx>, Path(id): Path<i64>, parts: Parts, body: Body) -> Response {
    let (pool, Some(phones)) = (match pool(&ctx) { Ok(p) => p, Err(r) => return r }, ctx.live()) else { return error(503, "The intercom is starting.") };
    let (sql, row) = if crate::panels::is_panel(id) {
        ("select count(*) from intercom_panels where n = ?", id - crate::panels::BASE)
    } else {
        ("select count(*) from users where id = ?", id)
    };
    match sqlx::query_scalar::<_, i64>(sql).bind(row).fetch_one(&pool).await {
        Ok(0) => return error(404, "That user does not exist."),
        Ok(_) => {}
        Err(e) => return fail(e.into()),
    }
    let on = wants_on(body).await;
    phones.arbiter().mute_user(id, on).await;
    done(&ctx, &parts, if on { "mute_user" } else { "unmute_user" }, Some(id), None).await
}

/// Set the label, or with `{"use_plan": true}` take today's plan name.
async fn live_production(State(ctx): State<Ctx>, parts: Parts, body: Body) -> Response {
    let pool = match pool(&ctx) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let d = object(body, 1024).await;
    let text = if d["use_plan"] == json!(true) {
        let Some(label) = plan_label(&ctx) else { return error(404, "No plan is available to use.") };
        json!(label)
    } else {
        d["label"].clone()
    };
    match store::set_production(&pool, &text, actor(&ctx, &parts).await).await {
        Ok(label) => {
            told(&ctx, None);
            ctx.bump();
            Json(json!({"label": label})).into_response()
        }
        Err(e) => fail(e),
    }
}

async fn production_set(State(ctx): State<Ctx>, parts: Parts, body: Body) -> Response {
    let pool = match pool(&ctx) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let d = object(body, 1024).await;
    match store::set_production(&pool, d.get("label").unwrap_or(&Value::Null), actor(&ctx, &parts).await).await {
        Ok(label) => {
            told(&ctx, None);
            Json(json!({"label": label})).into_response()
        }
        Err(e) => fail(e),
    }
}
