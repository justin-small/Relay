//! Running a tool, the same for the chat and for an outside client: as the person who asked, with the state read back after, and
//! nothing that asks for a yes run at all while this is a rehearsal.

use axum::http::request::Parts;
use relay_core::access::Caller;
use relay_core::{commands, Host};
use serde_json::{json, Map, Value};

use crate::tools::{self, Act, Tool};

/// What a call came to.
#[derive(Clone, Debug)]
pub struct Ran {
    pub ok: bool,
    pub said: String,
    /// What it read, or how things stand after it, with secrets blanked and its size capped.
    pub state: Option<Value>,
}

impl Ran {
    pub fn not(said: impl Into<String>) -> Self {
        Self { ok: false, said: said.into(), state: None }
    }
}

/// Whether a person has to say yes before this runs now. In a rehearsal nothing of that kind runs, so there is nothing to ask.
pub fn asks(host: &Host, tool: &Tool) -> bool {
    tool.confirm && !commands::rehearsing(host)
}

pub async fn run(host: &Host, tool: &Tool, args: &Map<String, Value>, who: &Caller) -> Ran {
    if let Err(why) = tools::check(tool, args) {
        return Ran::not(why);
    }
    if tool.confirm && commands::rehearsing(host) {
        return Ran { ok: true, said: format!("Rehearsal: nothing was run. It would: {}", tools::words(tool, args)), state: None };
    }
    match &tool.act {
        Act::Command(_) => match commands::run_reading(host, &tool.id, args, who).await {
            Ok(done) => Ran { ok: true, said: done.said, state: done.state.as_ref().map(tools::bounded) },
            Err(why) => Ran::not(why),
        },
        Act::Pipeline(steps) => {
            let mut done = Vec::new();
            for (at, (id, _, args)) in steps.iter().enumerate() {
                match commands::run_reading(host, id, args, who).await {
                    Ok(step) => done.push(json!({"step": id, "said": step.said, "state": step.state})),
                    Err(why) => {
                        let said = format!("Stopped at step {} of {}: {why}", at + 1, steps.len());
                        done.push(json!({"step": id, "said": why}));
                        return Ran { ok: false, said, state: Some(tools::bounded(&json!({"steps": done}))) };
                    }
                }
            }
            Ran { ok: true, said: format!("Ran {} steps.", steps.len()), state: Some(tools::bounded(&json!({"steps": done}))) }
        }
    }
}

/// The audit line of one call: who (from the request), what, with which arguments, and how it went.
pub async fn audit(host: &Host, parts: &Parts, tool: &Tool, args: &Map<String, Value>, ran: &Ran) {
    let words: String = tools::words(tool, args).chars().take(200).collect();
    let summary = if ran.ok { words } else { format!("Failed: {words}") };
    let detail = json!({"tool": tool.name, "args": tools::redact(&Value::Object(args.clone())), "ok": ran.ok, "result": ran.said});
    host.note(parts, "mcp.call", &summary, &tool.id, Some(detail)).await;
}

/// The audit line of something that was not run.
pub async fn refused(host: &Host, parts: &Parts, what: &str, why: &str) {
    let what: String = what.chars().take(200).collect();
    host.note(parts, "mcp.refused", &format!("Not run: {what}"), "", Some(json!({"why": why}))).await;
}
