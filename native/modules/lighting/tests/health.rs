#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! Health says a program is ready only once it has answered (audit DEV-02, missing test 7).

mod fake;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use fake::{rig, until};
use relay_core::net::Net;
use relay_core::HealthState;
use relay_module_lighting::backend::{self, Backend, BackendError, Caps, Cue, Fut, Kind, Program, Timing};
use serde_json::json;

/// Whether the program on "back.later" is answering yet.
static UP: AtomicBool = AtomicBool::new(false);

struct Listing {
    host: String,
}

impl Backend for Listing {
    fn caps(&self) -> Caps {
        Caps { list: true, state: false, level: false }
    }
    fn list_cues(&self) -> Fut<'_, Vec<Cue>> {
        let ok = self.host != "back.later" || UP.load(Ordering::SeqCst);
        Box::pin(async move { if ok { Ok(Vec::new()) } else { Err(BackendError::new("Could not reach it.")) } })
    }
    fn press<'a>(&'a self, _cue: &'a str) -> Fut<'a, ()> {
        Box::pin(async { Ok(()) })
    }
}

fn open(p: Program, _net: Net, _t: Timing) -> Arc<dyn Backend> {
    Arc::new(Listing { host: p.host })
}

static LISTING: Kind = Kind { id: "listing", label: "Listing program", about: "", fields: &["host", "port"], default_port: 0, caps: Caps { list: true, state: false, level: false }, open };

#[tokio::test]
async fn a_program_is_ready_only_once_it_has_answered() {
    backend::register(&LISTING);
    let r = rig();
    r.save(json!({"programs": [
        {"id": "main", "name": "Sanctuary", "backend": "listing", "host": "there"},
        {"id": "p2", "name": "Youth room", "backend": "listing", "host": "back.later"}]}));
    r.start().await;

    // Nobody has opened a page or pressed anything: the probe at start is what finds this out.
    assert!(until(5.0, || r.health().detail.contains("Youth room: Could not reach it.")).await, "{}", r.health().detail);
    assert_eq!(r.health().state, HealthState::Warn);

    UP.store(true, Ordering::SeqCst);
    assert!(until(5.0, || r.health().state == HealthState::Ok).await, "asked again: {}", r.health().detail);
    assert_eq!(r.health().detail, "2 programs ready");

    UP.store(false, Ordering::SeqCst);
    assert!(until(5.0, || r.health().state == HealthState::Warn).await, "and noticed when it goes away again");

    // A program that cannot answer is never called ready.
    r.stop().await;
    r.save(json!({"programs": [{"id": "main", "name": "Lobby", "backend": "lightkey", "host": "127.0.0.1"}]}));
    r.start().await;
    assert_eq!((r.health().state, r.health().detail.as_ref()), (HealthState::Ok, "Sending to Lobby, which cannot answer"));
    r.stop().await;
}
