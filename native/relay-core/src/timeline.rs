//! The incident timeline's way in (#1147): core and modules say what just changed, and the server keeps a bounded list of it.
//! A module calls [`add`]; the server offers the [`Timeline`] that keeps it. Nothing here blocks, so it may be called
//! from a watcher or a listener. Every entry is [`scrub`]bed before it is kept: still, never put a secret in one.

use std::sync::Arc;

use crate::module::Host;

/// The name the server offers its [`Timeline`] under.
pub const TIMELINE: &str = "core.timeline";

/// The longest summary kept, in characters.
pub const SUMMARY_MAX: usize = 240;
/// The longest source or actor kept.
pub const NAME_MAX: usize = 80;

const HIDDEN: &str = "[hidden]";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A device, program or service lost or back.
    Connection,
    /// A module switched on or off.
    Module,
    Alert,
    /// Something a person did.
    Action,
    Stream,
    Mic,
    /// A cue, a scene, a schedule or a rule.
    Cue,
}

impl Kind {
    pub const ALL: [Kind; 7] = [Kind::Connection, Kind::Module, Kind::Alert, Kind::Action, Kind::Stream, Kind::Mic, Kind::Cue];

    pub const fn word(self) -> &'static str {
        match self {
            Kind::Connection => "connection",
            Kind::Module => "module",
            Kind::Alert => "alert",
            Kind::Action => "action",
            Kind::Stream => "stream",
            Kind::Mic => "mic",
            Kind::Cue => "cue",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Info,
    Warning,
    Error,
}

impl Level {
    pub const fn word(self) -> &'static str {
        match self {
            Level::Info => "info",
            Level::Warning => "warning",
            Level::Error => "error",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
    pub kind: Kind,
    pub level: Level,
    /// A module's id, or the part of core.
    pub source: String,
    /// The person who did it, `""` when nobody did.
    pub actor: String,
    /// One sentence people read.
    pub summary: String,
}

/// What keeps the entries. The function must not block: it hands the entry over and returns.
pub struct Timeline(pub Box<dyn Fn(Event) + Send + Sync>);

/// Put one entry on the timeline. Nothing happens on a server that keeps none.
pub fn add(host: &Host, source: &str, kind: Kind, level: Level, summary: &str) {
    add_by(host, source, kind, level, "", summary);
}

/// The same, for something a person did.
pub fn add_by(host: &Host, source: &str, kind: Kind, level: Level, actor: &str, summary: &str) {
    let timeline: Option<Arc<Timeline>> = host.using(TIMELINE);
    if let Some(timeline) = timeline {
        (timeline.0)(Event { kind, level, source: clip(source, NAME_MAX), actor: scrub(actor, NAME_MAX), summary: scrub(summary, SUMMARY_MAX) });
    }
}

fn clip(text: &str, max: usize) -> String {
    text.chars().map(|c| if c.is_control() { ' ' } else { c }).take(max).collect()
}

/// `text` with anything that looks like a secret replaced, on one line, at most `max` characters. It hides what an address
/// carries besides its host (a password, a stream key, a query), what follows a word such as `token=` or `Bearer`, and long
/// runs of letters and digits mixed (keys and tokens).
pub fn scrub(text: &str, max: usize) -> String {
    // Far more than is kept, so that a secret cut by the final clip was already seen whole.
    let text = clip(text, max.saturating_mul(4));
    let mut out: Vec<String> = Vec::new();
    let mut hide_next = false;
    for word in text.split_whitespace() {
        if std::mem::take(&mut hide_next) {
            if word.eq_ignore_ascii_case("bearer") || word.eq_ignore_ascii_case("basic") {
                hide_next = true;
                out.push(word.to_owned());
            } else {
                out.push(HIDDEN.to_owned());
            }
            continue;
        }
        if word.eq_ignore_ascii_case("bearer") {
            hide_next = true;
            out.push(word.to_owned());
        } else if let Some((scheme, rest)) = word.split_once("://") {
            out.push(address(scheme, rest));
        } else if let Some((name, mark, value)) = named_secret(word) {
            hide_next = value.is_empty();
            out.push(format!("{name}{mark}{}", if value.is_empty() { "" } else { HIDDEN }));
        } else {
            out.push(opaque(word));
        }
    }
    out.join(" ").chars().take(max).collect()
}

/// `name=value` or `name:value` where the name says the value is a secret.
fn named_secret(word: &str) -> Option<(&str, char, &str)> {
    const NAMES: [&str; 10] = ["password", "passwd", "pwd", "secret", "token", "apikey", "api_key", "streamkey", "stream_key", "pin"];
    let at = word.find(['=', ':'])?;
    let (name, rest) = (word.get(..at)?, word.get(at..)?);
    let mark = rest.chars().next()?;
    let plain = name.trim_matches(|c: char| !c.is_ascii_alphanumeric()).to_ascii_lowercase();
    NAMES.iter().any(|n| plain.ends_with(n)).then(|| (name, mark, rest.get(1..).unwrap_or("")))
}

/// An address cut down to its scheme and host.
fn address(scheme: &str, rest: &str) -> String {
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = (rest.get(..end).unwrap_or(rest), rest.get(end..).unwrap_or(""));
    let host = authority.rsplit_once('@').map_or(authority, |(_, host)| host);
    let more = if tail.len() > 1 { "/…" } else { "" };
    format!("{scheme}://{host}{more}")
}

/// Hide each long run of mixed letters and digits inside `word`.
fn opaque(word: &str) -> String {
    let secret = |run: &str| {
        let keyish = ["sk-", "sk_", "rk_", "ghp_", "eyJ"].iter().any(|p| run.starts_with(p)) && run.len() >= 12;
        keyish || (run.len() >= 24 && run.bytes().any(|b| b.is_ascii_digit()) && run.bytes().any(|b| b.is_ascii_alphabetic()))
    };
    let part = |c: char| c.is_ascii_alphanumeric() || matches!(c, '+' | '_' | '-' | '=');
    let mut out = String::new();
    let mut run = String::new();
    for c in word.chars() {
        if part(c) {
            run.push(c);
            continue;
        }
        out.push_str(if secret(&run) { HIDDEN } else { &run });
        run.clear();
        out.push(c);
    }
    out.push_str(if secret(&run) { HIDDEN } else { &run });
    out
}
