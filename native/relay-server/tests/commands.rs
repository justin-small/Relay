//! The command registry (#324) sending real requests through real accounts: who a command runs as, what it may do, and that the pass it
//! runs on is worth nothing to anyone else.

#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]

use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, post};
use axum::{Json, Router};
use relay_auth::{Auth, Cost};
use relay_core::commands::{self, Arg, Command, Risk};
use relay_core::{Host, Shutdown};
use relay_server::accounts::{Accounts, Shared};
use relay_server::pages::Pages;
use relay_server::serve::Conn;
use serde_json::{json, Map, Value};
use tower::ServiceExt;

/// A route gated as any other: it answers with what it was sent and who sent it.
async fn say(State(acc): State<Shared>, conn: Option<axum::Extension<Conn>>, req: Request) -> Response {
    let who = match acc.caller(req.headers(), conn.map(|c| c.0), Some("admin.open")).await {
        Ok(w) => w,
        Err(r) => return r,
    };
    let path = req.uri().to_string();
    let body = axum::body::to_bytes(req.into_body(), 1 << 16).await.unwrap();
    let body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    if body["text"] == "refuse" {
        return (StatusCode::CONFLICT, Json(json!({"detail": "Not this time."}))).into_response();
    }
    assert!(body["text"] != "who" || who.user.username == "automation");
    assert!(path.starts_with("/say/"), "{path}");
    Json(json!({"ok": true})).into_response()
}

struct Rig {
    host: Host,
    accounts: Shared,
    router: Router,
    dir: std::path::PathBuf,
}

impl Drop for Rig {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.dir).ok();
    }
}

async fn rig(name: &str) -> Rig {
    let dir = std::env::temp_dir().join(format!("relay-commands-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("config.json"), "{}").unwrap();
    let auth = Auth::open(&dir.join("relay.db"), Cost::fast()).await.unwrap();
    let app_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../app");
    let accounts = Accounts::new(auth, Pages::new(&app_dir), dir.join("config.json"));
    let host = Host::new(Shutdown::default());
    let router = Router::new().route("/say/{who}", post(say)).route("/say/{who}", delete(say)).with_state(Arc::clone(&accounts));
    let own = relay_server::commands::provide_dispatch(&host, Arc::clone(&accounts));
    own.set(router.clone()).unwrap();
    commands::offer(&host, "test", "test.say", Command::post("Say", "Say something.", "admin.open", Risk::Safe, "/say/{who}").arg(Arg::text("who", "Who")).arg(Arg::text("text", "What")));
    commands::offer(&host, "test", "test.no", Command::post("No", "Never run.", "admin.open", Risk::Blocked, "/say/{who}").arg(Arg::text("who", "Who")));
    commands::offer(&host, "test", "test.off", Command::post("Off", "Not now.", "admin.open", Risk::Safe, "/say/x").when(|| false));
    Rig { host, accounts, router, dir }
}

fn args(v: Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap()
}

#[tokio::test]
async fn a_command_runs_its_route_as_the_person_it_runs_for() {
    let r = rig("run").await;
    let who = commands::automation("admin.open");
    let run = |id: &'static str, a: Value| {
        let (host, who) = (r.host.clone(), who.clone());
        async move { commands::run(&host, id, &args(a), &who).await }
    };
    // A value with a slash stays one part of the path.
    assert_eq!(run("test.say", json!({"who": "a/b", "text": "who"})).await, Ok("Done.".to_owned()));
    assert_eq!(run("test.say", json!({"who": "x", "text": "refuse"})).await, Err("Not this time.".to_owned()));
    assert!(run("test.say", json!({"who": "..", "text": "hi"})).await.is_err());
    assert!(run("test.say", json!({"who": "x"})).await.is_err(), "a missing argument is refused");
    assert!(run("test.say", json!({"who": "x", "text": "hi", "extra": 1})).await.is_err(), "an unknown argument is refused");
    assert!(run("test.no", json!({"who": "x"})).await.is_err(), "a blocked command never runs");
    assert!(run("test.off", json!({})).await.is_err(), "an unavailable command does not run");
    assert!(run("test.gone", json!({})).await.is_err());
    let other = commands::automation("alerts.send");
    assert_eq!(commands::run(&r.host, "test.say", &args(json!({"who": "x", "text": "hi"})), &other).await, Err("Your role cannot do that.".to_owned()));
    r.host.withdraw_all("test");
    assert!(commands::all(&r.host).is_empty(), "a module that stops takes its commands with it");
}

#[tokio::test]
async fn a_lent_pass_works_only_in_process_and_only_while_lent() {
    let r = rig("pass").await;
    let ask = |credential: String, socket: bool| {
        let router = r.router.clone();
        async move {
            let mut req = Request::post("/say/x").header(header::AUTHORIZATION, format!("Bearer {credential}")).body(Body::empty()).unwrap();
            if socket {
                req.extensions_mut().insert(Conn { peer: "192.168.1.9:50000".parse::<SocketAddr>().unwrap(), local_port: 8443, secure: true });
            }
            router.oneshot(req).await.unwrap().status()
        }
    };
    let pass = r.accounts.lend(commands::automation("admin.open"));
    let credential = pass.credential().to_owned();
    assert_eq!(ask(credential.clone(), false).await, StatusCode::OK);
    assert_eq!(ask(credential.clone(), true).await, StatusCode::UNAUTHORIZED, "the same pass off a socket");
    drop(pass);
    assert_eq!(ask(credential, false).await, StatusCode::UNAUTHORIZED, "after it was given back");
}
