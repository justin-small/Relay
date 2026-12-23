//! The routes, mounted by the registry, so each answers 404 while the module is off.
//!
//! `/api/mcp` is the MCP server for outside clients: an API key in `Authorization`, never a sign-in cookie. `/api/admin/mcp*` is
//! the Command Center page. A yes to a `confirm` call is taken only from a signed-in browser, so nothing holding a key can
//! approve its own call.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::convert::Infallible;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use axum::body::Body;
use axum::extract::{Path, Request, State};
use axum::http::request::Parts;
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use http_body_util::BodyExt;
use relay_core::access::Caller;
use relay_core::commands::{self, Risk};
use relay_core::gate::gate;
use relay_core::Host;
use serde_json::{json, Map, Value};
use sqlx::SqlitePool;
use tokio::sync::{mpsc, oneshot};

use crate::approvals::Approvals;
use crate::history::{self, Conversation};
use crate::limit::Limit;
use crate::protocol::{self, Message};
use crate::run::{self, Ran};
use crate::tools::{self, Tool};
use crate::{chat, settings, KEY};

const MAX_BODY: usize = 64 * 1024;
const SESSIONS: usize = 200;
const ELICIT_WAIT: Duration = Duration::from_secs(120);
/// Shorter than the minute most MCP clients wait for an answer.
const APPROVAL_WAIT: Duration = Duration::from_secs(50);
const SESSION_HEADER: &str = "mcp-session-id";
const BUSY: &str = "Still working on your last message.";

/// An MCP client that has said hello.
#[derive(Clone)]
struct Session {
    id: String,
    user: i64,
    client: String,
    /// It can ask its own person to say yes.
    elicits: bool,
}

pub struct Inner {
    pub host: Host,
    pool: Mutex<Option<SqlitePool>>,
    pub approvals: Approvals,
    chats: Limit,
    pub calls: Limit,
    /// A person over their limit is written to the audit log once a minute, so a looping client cannot fill it.
    over: Limit,
    sessions: Mutex<VecDeque<Session>>,
    /// What this server has asked a client and awaits, by `session` and request id.
    asked: Mutex<BTreeMap<(String, String), oneshot::Sender<Value>>>,
    /// Who has a chat turn running: one at a time each.
    busy: Mutex<BTreeSet<i64>>,
    counter: AtomicU64,
}

pub type Ctx = Arc<Inner>;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Held while a person's chat turn runs.
struct Turning {
    ctx: Ctx,
    user: i64,
}

impl Drop for Turning {
    fn drop(&mut self) {
        lock(&self.ctx.busy).remove(&self.user);
    }
}

impl Inner {
    pub fn new(host: Host) -> Self {
        Self {
            host,
            pool: Mutex::default(),
            approvals: Approvals::default(),
            chats: Limit::new(20),
            calls: Limit::new(120),
            over: Limit::new(1),
            sessions: Mutex::default(),
            asked: Mutex::default(),
            busy: Mutex::default(),
            counter: AtomicU64::new(0),
        }
    }

    pub fn settings(&self) -> Value {
        settings::clean(&self.host.settings(KEY).unwrap_or_default())
    }

    pub fn use_database(&self, pool: Option<SqlitePool>) {
        *lock(&self.pool) = pool;
    }

    fn pool(&self) -> Option<SqlitePool> {
        lock(&self.pool).clone()
    }

    /// The module is going off: nothing waits any longer and no client is remembered.
    pub fn clear(&self) {
        self.approvals.clear();
        lock(&self.sessions).clear();
        lock(&self.asked).clear();
    }

    /// Record that someone was turned away for asking too often.
    pub async fn too_often(&self, parts: &Parts, user: i64, what: &str) {
        if self.over.allow(user) {
            run::refused(&self.host, parts, what, "Too many requests in a minute.").await;
        }
    }

    fn number(&self) -> u64 {
        self.counter.fetch_add(1, Ordering::Relaxed) + 1
    }

    /// A session id a client cannot guess from another's: `RandomState` is seeded from the system.
    fn session_id(&self) -> String {
        use std::hash::{BuildHasher, Hasher, RandomState};
        let part = || {
            let mut h = RandomState::new().build_hasher();
            h.write_u64(self.number());
            h.finish()
        };
        format!("{:016x}{:016x}", part(), part())
    }

    fn turn(self: &Arc<Self>, user: i64) -> Option<Turning> {
        lock(&self.busy).insert(user).then(|| Turning { ctx: Arc::clone(self), user })
    }
}

fn error(status: StatusCode, text: &str) -> Response {
    (status, Json(json!({"detail": text}))).into_response()
}

async fn bytes(body: Body) -> Result<axum::body::Bytes, Response> {
    Ok(http_body_util::Limited::new(body, MAX_BODY).collect().await.map_err(|_| error(StatusCode::PAYLOAD_TOO_LARGE, "That request is too large."))?.to_bytes())
}

async fn object(body: Body) -> Result<Value, Response> {
    match serde_json::from_slice::<Value>(&bytes(body).await?) {
        Ok(v @ Value::Object(_)) => Ok(v),
        _ => Err(error(StatusCode::UNPROCESSABLE_ENTITY, "That request is not valid.")),
    }
}

async fn signed_in(ctx: &Inner, parts: &Parts) -> Result<Caller, Response> {
    ctx.host.caller(parts).await.ok_or_else(|| error(StatusCode::UNAUTHORIZED, "Sign in first."))
}

/// A request from a signed-in browser rather than from something holding a key.
fn browser(parts: &Parts) -> Result<(), Response> {
    if parts.headers.contains_key(header::AUTHORIZATION) {
        return Err(error(StatusCode::FORBIDDEN, "Only a person signed in to Relay can say yes."));
    }
    Ok(())
}

// ====================================================================================================== the MCP server

/// A page on another site must not drive the server through someone's browser, so an `Origin` that is sent has to be this one's.
fn same_origin(headers: &HeaderMap) -> bool {
    let Some(origin) = headers.get(header::ORIGIN) else { return true };
    let host = headers.get(header::HOST).and_then(|h| h.to_str().ok()).unwrap_or("");
    let origin = origin.to_str().unwrap_or("");
    !host.is_empty() && origin.split_once("://").is_some_and(|(_, rest)| rest.eq_ignore_ascii_case(host))
}

/// The person whose API key this is, holding `mcp.use`.
async fn client(ctx: &Inner, parts: &Parts) -> Result<Caller, Response> {
    let unsigned = || {
        let mut r = error(StatusCode::UNAUTHORIZED, "Send a Relay API key: Authorization: Bearer <key>.");
        r.headers_mut().insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer realm=\"Relay\""));
        r
    };
    let bearer = parts.headers.get(header::AUTHORIZATION).and_then(|h| h.to_str().ok()).is_some_and(|h| h.get(..7).is_some_and(|p| p.eq_ignore_ascii_case("bearer ")));
    if !bearer {
        return Err(unsigned());
    }
    let authorizer = ctx.host.authorizer().ok_or_else(unsigned)?;
    authorizer.require(parts, "mcp.use").await?;
    ctx.host.caller(parts).await.ok_or_else(unsigned)
}

fn listed(tool: &Tool) -> Value {
    let about = if tool.confirm { format!("{} Relay asks a person before it runs.", tool.about) } else { tool.about.clone() };
    json!({
        "name": tool.name, "title": tool.label, "description": about, "inputSchema": tools::schema(tool),
        "annotations": {"title": tool.label, "readOnlyHint": tool.reads_only, "destructiveHint": tool.confirm},
    })
}

fn event(message: &Value) -> Result<String, Infallible> {
    Ok(format!("event: message\ndata: {message}\n\n"))
}

/// Ask the client's own person, over the stream that answers the call, then run it or not.
fn ask_client(ctx: Ctx, parts: Parts, session: Session, id: Value, tool: Tool, args: Map<String, Value>, who: Caller) -> Response {
    let (send, stream) = mpsc::channel::<Value>(2);
    let number = ctx.number();
    let key = (session.id, format!("relay-{number}"));
    let (answer, heard) = oneshot::channel();
    lock(&ctx.asked).insert(key.clone(), answer);
    let words = tools::words(&tool, &args);
    tokio::spawn(async move {
        if send.send(protocol::elicit(number, &words)).await.is_err() {
            return;
        }
        let said = tokio::time::timeout(ELICIT_WAIT, heard).await;
        lock(&ctx.asked).remove(&key);
        let yes = matches!(&said, Ok(Ok(result)) if protocol::accepted(result));
        let ran = if yes {
            // Looked up again: the role, the switches and the modules may have changed while the question waited.
            match tools::find(&ctx.host, &ctx.settings(), &who, &tool.name) {
                Some(now) => run_and_record(&ctx, &parts, &now, &args, &who).await,
                None => Ran::not("It is not available any more."),
            }
        } else {
            run::refused(&ctx.host, &parts, &words, "Nobody said yes.").await;
            Ran::not("Not run: the person did not say yes.")
        };
        // A client that has gone needs no answer.
        drop(send.send(protocol::called(&id, ran.ok, &ran.said, ran.state.as_ref())).await);
    });
    let body = Body::from_stream(futures_util::stream::unfold(stream, |mut rx| async move { rx.recv().await.map(|m| (event(&m), rx)) }));
    ([(header::CONTENT_TYPE, "text/event-stream"), (header::CACHE_CONTROL, "no-store")], body).into_response()
}

/// Takes the question off the page however the wait ends, a client that gives up included.
struct Asked<'a>(&'a Inner, u64);

impl Drop for Asked<'_> {
    fn drop(&mut self) {
        self.0.approvals.drop_one(self.1);
    }
}

/// Wait for a yes on the Command Center page.
async fn ask_page(ctx: &Ctx, parts: &Parts, client: &str, tool: &Tool, args: &Map<String, Value>, who: &Caller) -> Ran {
    let words = tools::words(tool, args);
    let Some((id, heard)) = ctx.approvals.ask(who, client, words.clone(), tool.needs.clone()) else {
        return Ran::not("Not run: too many calls are already waiting for a yes.");
    };
    let asked = Asked(ctx, id);
    let said = tokio::time::timeout(APPROVAL_WAIT, heard).await;
    drop(asked);
    let why = match said {
        Ok(Ok(true)) => {
            return match tools::find(&ctx.host, &ctx.settings(), who, &tool.name) {
                Some(now) => run_and_record(ctx, parts, &now, args, who).await,
                None => Ran::not("It is not available any more."),
            };
        }
        Ok(_) => "Not run: the person said no.",
        Err(_) => "Not run: nobody said yes on Relay's Command Center page in time. Ask the person to open it, then call again.",
    };
    run::refused(&ctx.host, parts, &words, why).await;
    Ran::not(why)
}

/// A task of its own: a client that goes away must not leave a run half done or unrecorded.
async fn run_and_record(ctx: &Ctx, parts: &Parts, tool: &Tool, args: &Map<String, Value>, who: &Caller) -> Ran {
    let (ctx, parts, tool, args, who) = (Arc::clone(ctx), parts.clone(), tool.clone(), args.clone(), who.clone());
    let done = tokio::spawn(async move {
        let ran = run::run(&ctx.host, &tool, &args, &who).await;
        run::audit(&ctx.host, &parts, &tool, &args, &ran).await;
        ran
    });
    done.await.unwrap_or_else(|_| Ran::not("That did not work."))
}

async fn call(ctx: &Ctx, parts: Parts, session: Option<Session>, id: Value, params: &Value, who: Caller) -> Response {
    let answer = |ran: &Ran| Json(protocol::called(&id, ran.ok, &ran.said, ran.state.as_ref())).into_response();
    let Some(name) = params["name"].as_str() else { return Json(protocol::error(&id, protocol::INVALID_PARAMS, "Name the tool.")).into_response() };
    let args = match &params["arguments"] {
        Value::Null => Map::new(),
        Value::Object(o) => o.clone(),
        _ => return Json(protocol::error(&id, protocol::INVALID_PARAMS, "Arguments are a JSON object.")).into_response(),
    };
    if !ctx.calls.allow(who.id) {
        ctx.too_often(&parts, who.id, name).await;
        return answer(&Ran::not("Too many calls in a minute. Wait a moment."));
    }
    let Some(tool) = tools::find(&ctx.host, &ctx.settings(), &who, name) else {
        run::refused(&ctx.host, &parts, name, "no such tool for this key").await;
        return answer(&Ran::not("There is no tool of that name, or this key cannot use it."));
    };
    if let Err(why) = tools::check(&tool, &args) {
        run::refused(&ctx.host, &parts, name, &why).await;
        return answer(&Ran::not(why));
    }
    if !run::asks(&ctx.host, &tool) {
        return answer(&run_and_record(ctx, &parts, &tool, &args, &who).await);
    }
    let streams = parts.headers.get(header::ACCEPT).and_then(|h| h.to_str().ok()).is_some_and(|a| a.contains("text/event-stream"));
    let client = session.as_ref().map_or_else(|| "An MCP client".to_owned(), |s| s.client.clone());
    match session.filter(|s| s.elicits && streams) {
        Some(session) => ask_client(Arc::clone(ctx), parts, session, id, tool, args, who),
        None => answer(&ask_page(ctx, &parts, &client, &tool, &args, &who).await),
    }
}

fn session_of(ctx: &Inner, headers: &HeaderMap, who: &Caller) -> Result<Option<Session>, Response> {
    let Some(sent) = headers.get(SESSION_HEADER).and_then(|h| h.to_str().ok()) else { return Ok(None) };
    let found = lock(&ctx.sessions).iter().find(|s| s.id == sent && s.user == who.id).cloned();
    found.map(Some).ok_or_else(|| error(StatusCode::NOT_FOUND, "That session has ended. Connect again."))
}

async fn mcp_post(State(ctx): State<Ctx>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    if !same_origin(&parts.headers) {
        return error(StatusCode::FORBIDDEN, "That request came from another site.");
    }
    let who = match client(&ctx, &parts).await {
        Ok(who) => who,
        Err(r) => return r,
    };
    let body = match bytes(body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let message = match protocol::parse(&body) {
        Ok(m) => m,
        Err((code, why)) => return (StatusCode::BAD_REQUEST, Json(protocol::error(&Value::Null, code, why))).into_response(),
    };
    if let Message::Request { id, method, params } = &message {
        if method == "initialize" {
            let session = Session {
                id: ctx.session_id(),
                user: who.id,
                client: params["clientInfo"]["name"].as_str().filter(|n| !n.is_empty()).unwrap_or("An MCP client").chars().take(60).collect(),
                elicits: params["capabilities"]["elicitation"].is_object(),
            };
            let header = HeaderValue::from_str(&session.id);
            let mut sessions = lock(&ctx.sessions);
            while sessions.len() >= SESSIONS {
                sessions.pop_front();
            }
            sessions.push_back(session);
            drop(sessions);
            let mut r = Json(protocol::hello(id, params["protocolVersion"].as_str().unwrap_or(""))).into_response();
            if let Ok(value) = header {
                r.headers_mut().insert(SESSION_HEADER, value);
            }
            return r;
        }
    }
    let session = match session_of(&ctx, &parts.headers, &who) {
        Ok(s) => s,
        Err(r) => return r,
    };
    match message {
        Message::Notification { .. } => StatusCode::ACCEPTED.into_response(),
        Message::Response { id, result } => {
            if let (Some(session), Some(id)) = (session, id.as_str()) {
                if let Some(waiting) = lock(&ctx.asked).remove(&(session.id, id.to_owned())) {
                    drop(waiting.send(result));
                }
            }
            StatusCode::ACCEPTED.into_response()
        }
        Message::Request { id, method, params } => match method.as_str() {
            "ping" => Json(protocol::result(&id, json!({}))).into_response(),
            "tools/list" => {
                let list: Vec<Value> = tools::usable(&ctx.host, &ctx.settings(), &who).iter().map(listed).collect();
                Json(protocol::result(&id, json!({"tools": list}))).into_response()
            }
            "tools/call" => call(&ctx, parts, session, id, &params, who).await,
            _ => Json(protocol::error(&id, protocol::UNKNOWN_METHOD, "This server only has tools.")).into_response(),
        },
    }
}

/// No stream of the server's own: every answer goes back on its request.
async fn mcp_get() -> Response {
    let mut r = error(StatusCode::METHOD_NOT_ALLOWED, "Post a JSON-RPC message here.");
    r.headers_mut().insert(header::ALLOW, HeaderValue::from_static("POST, DELETE"));
    r
}

async fn mcp_delete(State(ctx): State<Ctx>, req: Request) -> Response {
    let (parts, _) = req.into_parts();
    let who = match client(&ctx, &parts).await {
        Ok(who) => who,
        Err(r) => return r,
    };
    if let Some(sent) = parts.headers.get(SESSION_HEADER).and_then(|h| h.to_str().ok()) {
        lock(&ctx.sessions).retain(|s| s.id != sent || s.user != who.id);
    }
    StatusCode::OK.into_response()
}

// ====================================================================================================== the page

fn pipelines(ctx: &Inner, saved: &Value) -> Vec<Value> {
    saved["pipelines"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|p| {
            let mut p = p.clone();
            let tool = tools::pipeline_tool(&ctx.host, saved, &p);
            p["available"] = json!(tool.is_some());
            p["tool"] = json!(tool.map(|t| t.name));
            p
        })
        .collect()
}

async fn state(ctx: &Inner, who: &Caller) -> Value {
    let saved = ctx.settings();
    let route = chat::route(ctx);
    let conversations = match ctx.pool() {
        Some(pool) => history::list(&pool, who.id).await.unwrap_or_default(),
        None => Vec::new(),
    };
    json!({
        "ai": {"model": route.as_ref().map(|r| r.model.clone()), "ready": route.as_ref().is_some_and(|r| !r.key.is_empty()), "warning": route.and_then(|r| r.warning)},
        "rehearsal": commands::rehearsing(&ctx.host),
        "manage": who.can("mcp.manage"),
        "tools": tools::listed(&ctx.host, &saved, who),
        "pipelines": pipelines(ctx, &saved),
        "conversations": conversations,
        "approvals": ctx.approvals.waiting(who),
    })
}

async fn admin_state(State(ctx): State<Ctx>, req: Request) -> Response {
    let (parts, _) = req.into_parts();
    match signed_in(&ctx, &parts).await {
        Ok(who) => Json(state(&ctx, &who).await).into_response(),
        Err(r) => r,
    }
}

fn view(conversation: &Conversation) -> Value {
    let pending: Vec<Value> = conversation.pending.iter().map(|p| json!({"call": p["call"], "words": p["words"]})).collect();
    json!({"id": conversation.id, "title": conversation.title, "log": conversation.log, "pending": pending})
}

fn no_database() -> Response {
    error(StatusCode::SERVICE_UNAVAILABLE, "Conversations cannot be kept right now.")
}

/// The person's conversation `id`, or a new one when there is none yet.
async fn open(pool: &SqlitePool, user: i64, id: Option<i64>) -> Result<Conversation, Response> {
    let Some(id) = id else { return Ok(Conversation::default()) };
    match history::get(pool, user, id).await {
        Ok(Some(c)) => Ok(c),
        Ok(None) => Err(error(StatusCode::NOT_FOUND, "There is no such conversation.")),
        Err(_) => Err(no_database()),
    }
}

async fn admin_conversation(State(ctx): State<Ctx>, Path(id): Path<i64>, req: Request) -> Response {
    let (parts, _) = req.into_parts();
    let who = match signed_in(&ctx, &parts).await {
        Ok(who) => who,
        Err(r) => return r,
    };
    let Some(pool) = ctx.pool() else { return no_database() };
    match open(&pool, who.id, Some(id)).await {
        Ok(c) => Json(view(&c)).into_response(),
        Err(r) => r,
    }
}

async fn admin_forget(State(ctx): State<Ctx>, Path(id): Path<i64>, req: Request) -> Response {
    let (parts, _) = req.into_parts();
    let who = match signed_in(&ctx, &parts).await {
        Ok(who) => who,
        Err(r) => return r,
    };
    let Some(pool) = ctx.pool() else { return no_database() };
    match history::delete(&pool, who.id, id).await {
        Ok(true) => Json(state(&ctx, &who).await).into_response(),
        Ok(false) => error(StatusCode::NOT_FOUND, "There is no such conversation."),
        Err(_) => no_database(),
    }
}

/// One turn of the chat: `message` as typed, or `answers` to what is waiting.
async fn turn(ctx: Ctx, req: Request, deciding: bool) -> Response {
    let (parts, body) = req.into_parts();
    let who = match signed_in(&ctx, &parts).await {
        Ok(who) => who,
        Err(r) => return r,
    };
    if deciding {
        if let Err(r) = browser(&parts) {
            return r;
        }
    }
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    if !ctx.chats.allow(who.id) {
        ctx.too_often(&parts, who.id, payload["message"].as_str().unwrap_or("A chat request")).await;
        return error(StatusCode::TOO_MANY_REQUESTS, "That is a lot at once. Wait a minute.");
    }
    let Some(pool) = ctx.pool() else { return no_database() };
    let Some(turning) = ctx.turn(who.id) else { return error(StatusCode::CONFLICT, BUSY) };
    // A browser that goes away must not leave calls run and unrecorded, so the turn is a task of its own.
    let done = tokio::spawn(async move {
        let _turning = turning;
        let mut conversation = open(&pool, who.id, payload["conversation"].as_i64()).await?;
        let kept = conversation.clone();
        let taken = if deciding {
            let answers: BTreeMap<String, bool> = payload["answers"].as_object().into_iter().flatten().filter_map(|(k, v)| Some((k.clone(), v.as_bool()?))).collect();
            chat::decide(&ctx, &parts, &who, kept, &answers).await
        } else {
            chat::send(&ctx, &parts, &who, kept, payload["message"].as_str().unwrap_or("")).await
        };
        conversation = taken.map_err(|(status, why)| error(status, why))?;
        history::save(&pool, who.id, &mut conversation).await.map_err(|_| no_database())?;
        Ok::<_, Response>(Json(view(&conversation)).into_response())
    });
    match done.await {
        Ok(Ok(r) | Err(r)) => r,
        Err(_) => error(StatusCode::INTERNAL_SERVER_ERROR, "That did not work."),
    }
}

async fn admin_chat(State(ctx): State<Ctx>, req: Request) -> Response {
    turn(ctx, req, false).await
}

async fn admin_confirm(State(ctx): State<Ctx>, req: Request) -> Response {
    turn(ctx, req, true).await
}

async fn admin_approvals(State(ctx): State<Ctx>, req: Request) -> Response {
    let (parts, _) = req.into_parts();
    match signed_in(&ctx, &parts).await {
        Ok(who) => Json(json!({"approvals": ctx.approvals.waiting(&who)})).into_response(),
        Err(r) => r,
    }
}

async fn admin_approve(State(ctx): State<Ctx>, Path(id): Path<u64>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let who = match signed_in(&ctx, &parts).await {
        Ok(who) => who,
        Err(r) => return r,
    };
    if let Err(r) = browser(&parts) {
        return r;
    }
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let Some(yes) = payload["allow"].as_bool() else { return error(StatusCode::BAD_REQUEST, "Say yes or no.") };
    let Some(words) = ctx.approvals.answer(id, &who, yes) else { return error(StatusCode::NOT_FOUND, "That is no longer waiting.") };
    let did = if yes { "Allowed" } else { "Refused" };
    let summary: String = format!("{did}: {words}").chars().take(200).collect();
    ctx.host.note(&parts, "mcp.approve", &summary, "", None).await;
    Json(json!({"approvals": ctx.approvals.waiting(&who)})).into_response()
}

/// Save one list of the settings and answer with the page's state.
async fn save(ctx: Ctx, req: Request, key: &'static str, summary: &'static str) -> Response {
    let (parts, body) = req.into_parts();
    let who = match signed_in(&ctx, &parts).await {
        Ok(who) => who,
        Err(r) => return r,
    };
    let payload = match object(body).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    if !payload[key].is_array() {
        return error(StatusCode::BAD_REQUEST, "Send the whole list.");
    }
    let blocked = payload["pipelines"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|p| p["steps"].as_array().into_iter().flatten())
        .any(|s| s["command"].as_str().and_then(|c| commands::find(&ctx.host, c)).is_some_and(|c| c.risk == Risk::Blocked));
    if blocked {
        return error(StatusCode::BAD_REQUEST, "A step only a person may do cannot be part of a pipeline.");
    }
    if key == "pipelines" {
        if let Some(why) = settings::refusal(&payload[key]) {
            return error(StatusCode::BAD_REQUEST, &why);
        }
    }
    // One step, so the other list saved meanwhile is not undone.
    let done = ctx.host.update_settings(KEY, |stored| {
        let mut whole = settings::clean(stored);
        whole[key] = payload[key].clone();
        let whole = settings::clean(&whole);
        stored.clone_from(&whole);
        Ok::<_, ()>(whole)
    });
    let Ok(Ok(whole)) = done else { return error(StatusCode::INTERNAL_SERVER_ERROR, "The settings could not be saved.") };
    ctx.host.note(&parts, "mcp.settings", summary, "", Some(json!({key: whole[key]}))).await;
    Json(state(&ctx, &who).await).into_response()
}

async fn admin_tools(State(ctx): State<Ctx>, req: Request) -> Response {
    save(ctx, req, "disabled", "Changed which tools Command Center offers").await
}

async fn admin_pipelines(State(ctx): State<Ctx>, req: Request) -> Response {
    save(ctx, req, "pipelines", "Changed Command Center's pipelines").await
}

pub fn router(ctx: Ctx) -> Router {
    let h = ctx.host.clone();
    let using = |r| gate(&h, "mcp.use", r);
    let manage = |r| gate(&h, "mcp.manage", r);
    let base = "/api/admin/mcp";
    Router::new()
        // Signed in by its own check: an API key only.
        .route("/api/mcp", post(mcp_post).get(mcp_get).delete(mcp_delete))
        .route(base, using(get(admin_state)))
        .route(&format!("{base}/conversations/{{id}}"), using(get(admin_conversation).delete(admin_forget)))
        .route(&format!("{base}/chat"), using(post(admin_chat)))
        .route(&format!("{base}/chat/confirm"), using(post(admin_confirm)))
        .route(&format!("{base}/approvals"), using(get(admin_approvals)))
        .route(&format!("{base}/approvals/{{id}}"), using(post(admin_approve)))
        .route(&format!("{base}/tools"), manage(put(admin_tools)))
        .route(&format!("{base}/pipelines"), manage(put(admin_pipelines)))
        .with_state(ctx)
}
