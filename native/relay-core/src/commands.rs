//! The command registry (#324): the one list of what can be done to Relay. Core and modules offer a [`Command`] each as the capability
//! `command.<id>`, so a switched-off module's commands vanish with `withdraw_all`. Automation rules (#933) run from this list, and the AI
//! layer (Command Center, #494) reads it instead of reaching into code.
//!
//! Most commands are a request to a route Relay already has: the route keeps its own checks, sign-in gate and audit entry, and nothing
//! is written twice. The server provides [`Dispatch`], which sends that request in-process as the person the command runs for.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Map, Value};

use crate::access::Caller;
use crate::caps::TagActionFn;
use crate::future::BoxFuture;
use crate::Host;

/// Prefix of the capability one command is offered as: `command.<id>`.
pub const COMMAND: &str = "command.";
/// The capability that sends a command's request: [`Dispatch`], from the server.
pub const DISPATCH: &str = "commands.dispatch";
/// The capability that says whether Relay is in rehearsal: [`Rehearsal`], from the server.
pub const REHEARSAL: &str = "commands.rehearsal";
/// How long after a change its state is read back, so the device's answer has arrived.
pub const SETTLE: Duration = Duration::from_millis(400);
/// The longest text one argument may be.
pub const TEXT_MAX: usize = 500;
/// The most items one list argument may hold.
pub const LIST_MAX: usize = 100;

/// What running a command can do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Risk {
    /// Only reads, or is easily undone without anyone in the room noticing.
    Safe,
    /// The room, a stream or a recording sees or hears it: ask a person first.
    Confirm,
    /// Never run from here: accounts, keys, configuration import, or anything that sends credentials or cannot be undone.
    Blocked,
}

impl Risk {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Safe => "safe",
            Self::Confirm => "confirm",
            Self::Blocked => "blocked",
        }
    }
}

/// What one argument may hold.
#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Text,
    Integer { min: i64, max: i64 },
    Number { min: f64, max: f64 },
    Bool,
    OneOf(&'static [&'static str]),
    /// Several short texts or ids.
    List,
}

/// The values to offer for an argument, as `(value, name)`. Read when the list is read.
pub type Choices = dyn Fn() -> Vec<(String, String)> + Send + Sync;

pub struct Arg {
    pub name: &'static str,
    pub about: &'static str,
    pub kind: Kind,
    pub required: bool,
    pub choices: Option<Box<Choices>>,
}

impl Arg {
    fn new(name: &'static str, about: &'static str, kind: Kind) -> Self {
        Self { name, about, kind, required: true, choices: None }
    }

    #[must_use]
    pub fn text(name: &'static str, about: &'static str) -> Self {
        Self::new(name, about, Kind::Text)
    }

    #[must_use]
    pub fn integer(name: &'static str, about: &'static str, min: i64, max: i64) -> Self {
        Self::new(name, about, Kind::Integer { min, max })
    }

    #[must_use]
    pub fn number(name: &'static str, about: &'static str, min: f64, max: f64) -> Self {
        Self::new(name, about, Kind::Number { min, max })
    }

    #[must_use]
    pub fn boolean(name: &'static str, about: &'static str) -> Self {
        Self::new(name, about, Kind::Bool)
    }

    #[must_use]
    pub fn one_of(name: &'static str, about: &'static str, allowed: &'static [&'static str]) -> Self {
        Self::new(name, about, Kind::OneOf(allowed))
    }

    #[must_use]
    pub fn list(name: &'static str, about: &'static str) -> Self {
        Self::new(name, about, Kind::List)
    }

    #[must_use]
    pub fn optional(mut self) -> Self {
        self.required = false;
        self
    }

    #[must_use]
    pub fn choices(mut self, choices: Box<Choices>) -> Self {
        self.choices = Some(choices);
        self
    }

    /// `value` as this argument takes it. Text is accepted for a number or a yes/no, which is how a saved rule keeps one.
    fn read(&self, value: &Value) -> Result<Value, String> {
        let refused = || format!("{} is not a value {} takes.", short(value), self.name);
        let text = value.as_str().map(str::trim);
        match &self.kind {
            Kind::Text => match text {
                Some(t) if !t.is_empty() && t.chars().count() <= TEXT_MAX => Ok(json!(t)),
                _ => value.as_i64().map(|n| json!(n.to_string())).ok_or_else(refused),
            },
            Kind::Integer { min, max } => value.as_i64().or_else(|| text?.parse().ok()).filter(|n| (min..=max).contains(&n)).map(|n| json!(n)).ok_or_else(refused),
            Kind::Number { min, max } => value.as_f64().or_else(|| text?.parse().ok()).filter(|n: &f64| *n >= *min && *n <= *max).map(|n| json!(n)).ok_or_else(refused),
            Kind::Bool => match (value.as_bool(), text) {
                (Some(b), _) => Ok(json!(b)),
                (None, Some("true" | "on" | "yes")) => Ok(json!(true)),
                (None, Some("false" | "off" | "no")) => Ok(json!(false)),
                _ => Err(refused()),
            },
            Kind::OneOf(allowed) => text.filter(|t| allowed.contains(t)).map(|t| json!(t)).ok_or_else(refused),
            Kind::List => {
                let items = value.as_array().map_or_else(|| std::slice::from_ref(value), Vec::as_slice);
                let fits = |v: &Value| v.is_i64() || v.as_str().is_some_and(|s| !s.is_empty() && s.chars().count() <= TEXT_MAX);
                (items.len() <= LIST_MAX && items.iter().all(fits)).then(|| json!(items)).ok_or_else(refused)
            }
        }
    }

    fn describe(&self) -> Value {
        let mut v = json!({"name": self.name, "description": self.about, "required": self.required});
        match &self.kind {
            Kind::Text => v["type"] = json!("text"),
            Kind::Integer { min, max } => (v["type"], v["min"], v["max"]) = (json!("integer"), json!(min), json!(max)),
            Kind::Number { min, max } => (v["type"], v["min"], v["max"]) = (json!("number"), json!(min), json!(max)),
            Kind::Bool => v["type"] = json!("boolean"),
            Kind::OneOf(allowed) => (v["type"], v["allowed"]) = (json!("choice"), json!(allowed)),
            Kind::List => v["type"] = json!("list"),
        }
        if let Some(choices) = &self.choices {
            v["choices"] = choices().into_iter().map(|(value, name)| json!({"value": value, "name": name})).collect();
        }
        v
    }
}

fn short(v: &Value) -> String {
    v.as_str().map_or_else(|| v.to_string(), str::to_owned).chars().take(60).collect()
}

/// How a command is carried out.
pub enum Handler {
    /// A route of this server. `{name}` in the path is filled from that argument; the other arguments, and `fixed`, are the JSON body,
    /// or the query of a `DELETE`.
    Request { method: &'static str, path: &'static str, fixed: Vec<(&'static str, Value)> },
    /// A function, for what has no route. It gets the value of the one argument, if the command has one.
    Call(Box<TagActionFn>),
}

pub struct Command {
    /// What a page calls it.
    pub label: &'static str,
    /// One line saying what it does, written for a model.
    pub about: &'static str,
    /// The permission needed to run it.
    pub permission: &'static str,
    pub risk: Risk,
    pub args: Vec<Arg>,
    pub handler: Handler,
    /// The route that shows the state this command changes, read after it runs.
    pub read_back: Option<&'static str>,
    /// The fields of its answers that hold words heard in the room.
    heard: &'static [&'static str],
    available: Option<Box<dyn Fn() -> bool + Send + Sync>>,
}

impl Command {
    fn new(label: &'static str, about: &'static str, permission: &'static str, risk: Risk, handler: Handler) -> Self {
        Self { label, about, permission, risk, args: Vec::new(), handler, read_back: None, heard: &[], available: None }
    }

    fn request(label: &'static str, about: &'static str, permission: &'static str, risk: Risk, method: &'static str, path: &'static str) -> Self {
        Self::new(label, about, permission, risk, Handler::Request { method, path, fixed: Vec::new() })
    }

    #[must_use]
    pub fn post(label: &'static str, about: &'static str, permission: &'static str, risk: Risk, path: &'static str) -> Self {
        Self::request(label, about, permission, risk, "POST", path)
    }

    #[must_use]
    pub fn put(label: &'static str, about: &'static str, permission: &'static str, risk: Risk, path: &'static str) -> Self {
        Self::request(label, about, permission, risk, "PUT", path)
    }

    #[must_use]
    pub fn delete(label: &'static str, about: &'static str, permission: &'static str, risk: Risk, path: &'static str) -> Self {
        Self::request(label, about, permission, risk, "DELETE", path)
    }

    /// Something that only reads: a `GET` of a route, answered with what it says. Always [`Risk::Safe`]; its arguments are the query.
    #[must_use]
    pub fn get(label: &'static str, about: &'static str, permission: &'static str, path: &'static str) -> Self {
        Self::request(label, about, permission, Risk::Safe, "GET", path)
    }

    /// Say which route shows the state this command changes: it is read after the command runs, as the same person.
    #[must_use]
    pub fn reads(mut self, path: &'static str) -> Self {
        // A command that only reads already answers with what it read.
        if !self.reads_only() {
            self.read_back = Some(path);
        }
        self
    }

    /// Name the fields of its answers that hold words heard in the room (#326). They are taken out, at any depth, before anything
    /// that runs commands sees the answer: what was said must never reach a model as something it might act on.
    #[must_use]
    pub fn heard(mut self, fields: &'static [&'static str]) -> Self {
        self.heard = fields;
        self
    }

    /// Whether it only reads.
    #[must_use]
    pub fn reads_only(&self) -> bool {
        matches!(self.handler, Handler::Request { method: "GET", .. })
    }

    #[must_use]
    pub fn call(label: &'static str, about: &'static str, permission: &'static str, risk: Risk, run: Box<TagActionFn>) -> Self {
        Self::new(label, about, permission, risk, Handler::Call(run))
    }

    #[must_use]
    pub fn arg(mut self, arg: Arg) -> Self {
        self.args.push(arg);
        self
    }

    /// Something every request of this command carries.
    #[must_use]
    pub fn with(mut self, key: &'static str, value: impl Into<Value>) -> Self {
        if let Handler::Request { fixed, .. } = &mut self.handler {
            fixed.push((key, value.into()));
        }
        self
    }

    /// Say when it can be run, beyond its module being on.
    #[must_use]
    pub fn when(mut self, available: impl Fn() -> bool + Send + Sync + 'static) -> Self {
        self.available = Some(Box::new(available));
        self
    }

    #[must_use]
    pub fn available(&self) -> bool {
        self.available.as_ref().is_none_or(|f| f())
    }

    /// The given arguments checked and in their declared types.
    ///
    /// # Errors
    /// A sentence naming the argument that is missing, unknown or wrong.
    pub fn check(&self, given: &Map<String, Value>) -> Result<Map<String, Value>, String> {
        if let Some(unknown) = given.keys().find(|k| self.args.iter().all(|a| a.name != k.as_str())) {
            return Err(format!("{} is not an argument of this command.", unknown.chars().take(60).collect::<String>()));
        }
        let mut out = Map::new();
        for arg in &self.args {
            match given.get(arg.name).filter(|v| !v.is_null() && v.as_str() != Some("")) {
                Some(v) => {
                    out.insert(arg.name.to_owned(), arg.read(v)?);
                }
                None if arg.required => return Err(format!("Say what {} is: {}", arg.name, arg.about)),
                None => {}
            }
        }
        Ok(out)
    }

    /// The description an AI layer or a page reads.
    #[must_use]
    pub fn describe(&self, id: &str) -> Value {
        let mut v = json!({
            "id": id,
            "label": self.label,
            "description": self.about,
            "permission": self.permission,
            "risk": self.risk.as_str(),
            "available": self.available(),
            "reads_only": self.reads_only(),
            "read_back": self.read_back,
            "args": self.args.iter().map(Arg::describe).collect::<Vec<_>>(),
        });
        if let Handler::Request { method, path, .. } = &self.handler {
            v["route"] = json!({"method": method, "path": path});
        }
        v
    }
}

/// A request a command makes of this server.
#[derive(Debug, PartialEq)]
pub struct Sent {
    pub method: &'static str,
    /// The path, with its query if any.
    pub path: String,
    pub body: Value,
}

fn encode(s: &str) -> String {
    s.bytes().fold(String::new(), |mut out, b| {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
        out
    })
}

fn plain(v: &Value) -> String {
    v.as_str().map_or_else(|| v.to_string(), str::to_owned)
}

/// The request for checked arguments `args`.
///
/// # Errors
/// A sentence, when the path needs a value that is missing or cannot be in a path.
pub fn request_of(method: &'static str, path: &str, fixed: &[(&str, Value)], mut args: Map<String, Value>) -> Result<Sent, String> {
    let mut filled = String::new();
    let mut rest = path;
    while let Some((before, after)) = rest.split_once('{') {
        let Some((name, after)) = after.split_once('}') else { return Err("This command cannot be run.".to_owned()) };
        let value = args.remove(name).map(|v| plain(&v)).filter(|v| !matches!(v.as_str(), "" | "." | ".."));
        let Some(value) = value else { return Err(format!("Say what {name} is.")) };
        filled.push_str(before);
        filled.push_str(&encode(&value));
        rest = after;
    }
    filled.push_str(rest);
    for (key, value) in fixed {
        args.insert((*key).to_owned(), value.clone());
    }
    if (method == "DELETE" || method == "GET") && !args.is_empty() {
        let query: Vec<String> = args.iter().map(|(k, v)| format!("{}={}", encode(k), encode(&plain(v)))).collect();
        return Ok(Sent { method, path: format!("{filled}?{}", query.join("&")), body: Value::Null });
    }
    let body = if method == "GET" { Value::Null } else { Value::Object(args) };
    Ok(Sent { method, path: filled, body })
}

/// What the server answered, as what a person is told.
///
/// # Errors
/// The route's own fixed sentence when it refused, or that it was not done.
pub fn outcome(status: u16, body: &Value) -> Result<String, String> {
    let said = || ["detail", "error", "message"].iter().find_map(|k| body[*k].as_str().filter(|s| !s.is_empty())).map(str::to_owned);
    if (200..300).contains(&status) && body["ok"] != json!(false) {
        return Ok("Done.".to_owned());
    }
    // A refusal that names itself by a key (`error`) also carries a sentence (`message`); the sentence is the one to show.
    Err(body["message"].as_str().filter(|s| !s.is_empty()).map(str::to_owned).or_else(said).unwrap_or_else(|| "It was not done.".to_owned()))
}

/// Sends one [`Sent`] to this server as a person, and answers with the status and JSON body.
pub type SendFn = dyn Fn(Sent, Caller) -> BoxFuture<'static, (u16, Value)> + Send + Sync;

pub struct Dispatch(pub Box<SendFn>);

pub struct Rehearsal(pub Box<dyn Fn() -> bool + Send + Sync>);

/// Whether Relay is in rehearsal: a change the room would notice is only described then.
#[must_use]
pub fn rehearsing(host: &Host) -> bool {
    host.using::<Rehearsal>(REHEARSAL).is_some_and(|r| (r.0)())
}

/// Offer `command` as `id` under `owner`, who withdraws it.
pub fn offer(host: &Host, owner: &str, id: &str, command: Command) {
    host.provide(owner, &format!("{COMMAND}{id}"), Arc::new(command));
}

/// Every command offered now, by id.
#[must_use]
pub fn all(host: &Host) -> Vec<(String, Arc<Command>)> {
    host.using_all::<Command>(COMMAND)
}

#[must_use]
pub fn find(host: &Host, id: &str) -> Option<Arc<Command>> {
    host.using::<Command>(&format!("{COMMAND}{id}"))
}

/// What the offered command behind the request `method path` is called. `None` when no command sends that request, or when several
/// that differ only in what they send do.
#[must_use]
pub fn label_of(host: &Host, method: &str, path: &str) -> Option<&'static str> {
    let fits = |template: &str| {
        let (mut wanted, mut got) = (template.split('/'), path.split('/'));
        loop {
            match (wanted.next(), got.next()) {
                (None, None) => return true,
                (Some(w), Some(g)) if w == g || (w.starts_with('{') && !g.is_empty()) => {}
                _ => return false,
            }
        }
    };
    let mut labels = all(host).into_iter().filter_map(|(_, c)| match &c.handler {
        Handler::Request { method: m, path: p, .. } if *m == method && fits(p) => Some(c.label),
        _ => None,
    });
    let first = labels.next()?;
    labels.all(|l| l == first).then_some(first)
}

/// Who a saved automation rule runs a command as: allowed that one command, because whoever saved the rule was.
#[must_use]
pub fn automation(permission: &str) -> Caller {
    Caller { id: 0, username: "automation".into(), name: "Automation".into(), role: "owner".into(), permissions: BTreeSet::from([permission.to_owned()]) }
}

/// What a command did.
#[derive(Debug, PartialEq)]
pub struct Done {
    /// The sentence a person is told.
    pub said: String,
    /// What it read: a read-only command's answer, or the state after a change. `None` when it has no read-back, or the person may
    /// not see it.
    pub state: Option<Value>,
}

/// Run command `id` for `who`.
///
/// # Errors
/// A sentence saying why it was not done.
pub async fn run(host: &Host, id: &str, args: &Map<String, Value>, who: &Caller) -> Result<String, String> {
    let command = allowed(host, id, who)?;
    Ok(perform(host, &command, args, who).await?.said)
}

/// As [`run`], then read back what the command changed, so what is reported is what actually happened.
///
/// # Errors
/// A sentence saying why it was not done.
pub async fn run_reading(host: &Host, id: &str, args: &Map<String, Value>, who: &Caller) -> Result<Done, String> {
    let command = allowed(host, id, who)?;
    let mut done = perform(host, &command, args, who).await?;
    if let (Some(path), Some(dispatch)) = (command.read_back, host.using::<Dispatch>(DISPATCH)) {
        tokio::time::sleep(SETTLE).await;
        let (status, body) = (dispatch.0)(Sent { method: "GET", path: path.to_owned(), body: Value::Null }, who.clone()).await;
        done.state = (200..300).contains(&status).then(|| without(body, command.heard));
    }
    Ok(done)
}

/// Command `id`, if `who` may run it now.
///
/// # Errors
/// A sentence saying why not.
pub fn allowed(host: &Host, id: &str, who: &Caller) -> Result<Arc<Command>, String> {
    let Some(command) = find(host, id) else { return Err(format!("{id} is not available: its module is off.")) };
    if command.risk == Risk::Blocked {
        return Err("That can only be done by a person, on its own page.".to_owned());
    }
    // A role in one building lets the command be tried; the route it calls asks about the building it acts in (#1024).
    if !who.can_anywhere(command.permission) {
        return Err("Your role cannot do that.".to_owned());
    }
    if !command.available() {
        return Err(format!("{} is not available now.", command.label));
    }
    Ok(command)
}

/// `value` with every member named in `fields` removed, however deep.
fn without(mut value: Value, fields: &[&str]) -> Value {
    match &mut value {
        _ if fields.is_empty() => {}
        Value::Object(o) => {
            o.retain(|k, _| !fields.contains(&k.as_str()));
            o.values_mut().for_each(|v| *v = without(v.take(), fields));
        }
        Value::Array(a) => a.iter_mut().for_each(|v| *v = without(v.take(), fields)),
        _ => {}
    }
    value
}

async fn perform(host: &Host, command: &Command, args: &Map<String, Value>, who: &Caller) -> Result<Done, String> {
    let args = command.check(args)?;
    match &command.handler {
        Handler::Call(call) => Ok(Done { said: call(args.values().next().map(plain)).await?, state: None }),
        Handler::Request { method, path, fixed } => {
            let sent = request_of(method, path, fixed, args)?;
            let Some(dispatch) = host.using::<Dispatch>(DISPATCH) else { return Err("Commands cannot be run here.".to_owned()) };
            let (status, body) = (dispatch.0)(sent, who.clone()).await;
            if *method == "GET" && (200..300).contains(&status) {
                return Ok(Done { said: "Read.".to_owned(), state: Some(without(body, command.heard)) });
            }
            // A route that knows better than a second read what the change left behind says it in `state`.
            let said = outcome(status, &body)?;
            Ok(Done { said, state: body.get("state").filter(|s| !s.is_null()).map(|s| without(s.clone(), command.heard)) })
        }
    }
}

/// Choices read from a saved list: `settings_key`'s array `list` (or `settings_key` itself when `list` is empty), each item's `id`
/// named by its `name`.
pub fn saved(host: &Host, settings_key: &'static str, list: &'static str) -> Box<Choices> {
    let host = host.clone();
    Box::new(move || {
        let settings = host.settings(settings_key).unwrap_or_default();
        let items = if list.is_empty() { &settings } else { &settings[list] };
        items
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|item| {
                let id = item["id"].as_str().map(str::to_owned).or_else(|| item["id"].as_i64().map(|n| n.to_string()))?;
                let name = item["name"].as_str().filter(|n| !n.is_empty()).unwrap_or(&id).to_owned();
                Some((id, name))
            })
            .collect()
    })
}
