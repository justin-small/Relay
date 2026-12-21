//! The tools: the command list, as one person may use it, and the pipelines made of it. Also how a call is put into words for
//! the person asked to approve it, and how what comes back is made safe to hand to a model.

use std::collections::BTreeSet;
use std::sync::Arc;

use relay_core::access::Caller;
use relay_core::commands::{self, Arg, Command, Kind, Risk};
use relay_core::Host;
use serde_json::{json, Map, Value};

/// A tool's name, in the only characters a model API takes (`^[a-zA-Z0-9_-]{1,64}$`).
const NAME_MAX: usize = 64;
/// The most of a command's choices listed in its argument's description.
const CHOICES_MAX: usize = 60;
/// The most of one answer handed to a model or an MCP client.
pub const STATE_MAX: usize = 24 * 1024;

#[derive(Clone)]
pub enum Act {
    Command(Arc<Command>),
    /// The commands a pipeline runs, in order, with their arguments.
    Pipeline(Vec<(String, Arc<Command>, Map<String, Value>)>),
}

#[derive(Clone)]
pub struct Tool {
    pub name: String,
    /// The command's id, or the pipeline's.
    pub id: String,
    pub label: String,
    pub about: String,
    /// The permissions a person needs, all of them.
    pub needs: BTreeSet<&'static str>,
    /// Whether a person says yes before it runs.
    pub confirm: bool,
    pub reads_only: bool,
    pub act: Act,
}

impl Tool {
    pub fn may(&self, who: &Caller) -> bool {
        // A role in one building offers the tool; the route it calls still asks about the building it acts in (#1024).
        self.needs.iter().all(|p| who.can_anywhere(p))
    }
}

/// The name a tool is served under. Sound desks are `desk-`, wireless `rf-` and `YouTube` `stream-`, as the people running them
/// say it.
pub fn name_of(id: &str) -> String {
    let (owner, rest) = id.split_once('.').unwrap_or((id, ""));
    let owner = match owner {
        "audio_mixers" => "desk",
        "wireless_mics" => "rf",
        "youtube" => "stream",
        other => other,
    };
    let joined = if rest.is_empty() { owner.to_owned() } else { format!("{owner}-{rest}") };
    joined.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '-' }).take(NAME_MAX).collect()
}

fn switched_off(settings: &Value) -> BTreeSet<&str> {
    settings["disabled"].as_array().into_iter().flatten().filter_map(Value::as_str).collect()
}

fn command_tool(id: String, command: Arc<Command>) -> Tool {
    Tool {
        name: name_of(&id),
        label: command.label.to_owned(),
        about: command.about.to_owned(),
        needs: BTreeSet::from([command.permission]),
        confirm: command.risk == Risk::Confirm,
        reads_only: command.reads_only(),
        act: Act::Command(command),
        id,
    }
}

/// A saved pipeline as a tool, or `None` while one of its steps cannot be run: its module is off, it is switched off here, or
/// only a person may do it.
pub fn pipeline_tool(host: &Host, settings: &Value, saved: &Value) -> Option<Tool> {
    let off = switched_off(settings);
    let id = saved["id"].as_str()?;
    let mut steps = Vec::new();
    let mut needs = BTreeSet::new();
    let (mut confirm, mut reads_only) = (false, true);
    for step in saved["steps"].as_array()? {
        let command_id = step["command"].as_str()?;
        let command = commands::find(host, command_id).filter(|c| c.risk != Risk::Blocked && c.available() && !off.contains(command_id))?;
        needs.insert(command.permission);
        confirm |= command.risk == Risk::Confirm;
        reads_only &= command.reads_only();
        steps.push((command_id.to_owned(), command, step["args"].as_object().cloned().unwrap_or_default()));
    }
    let name = saved["name"].as_str().unwrap_or(id);
    let about = saved["description"].as_str().filter(|d| !d.is_empty()).map_or_else(|| format!("The saved pipeline {name}."), str::to_owned);
    Some(Tool {
        name: format!("pipeline-{id}").chars().take(NAME_MAX).collect(),
        id: format!("pipeline.{id}"),
        label: name.to_owned(),
        about,
        needs,
        confirm,
        reads_only,
        act: Act::Pipeline(steps),
    })
}

/// Every tool this person may use now: the commands and pipelines that are on, that their role allows, and never a blocked one.
pub fn usable(host: &Host, settings: &Value, who: &Caller) -> Vec<Tool> {
    let off = switched_off(settings);
    let commands = commands::all(host)
        .into_iter()
        .filter(|(id, c)| c.risk != Risk::Blocked && c.available() && !off.contains(id.as_str()))
        .map(|(id, c)| command_tool(id, c));
    let pipelines = settings["pipelines"].as_array().into_iter().flatten().filter_map(|p| pipeline_tool(host, settings, p));
    commands.chain(pipelines).filter(|t| t.may(who)).collect()
}

/// The tool of this name, if this person may use it now.
pub fn find(host: &Host, settings: &Value, who: &Caller, name: &str) -> Option<Tool> {
    usable(host, settings, who).into_iter().find(|t| t.name == name)
}

/// Every command an admin can switch on or off, whether or not this person may run it.
pub fn listed(host: &Host, settings: &Value, who: &Caller) -> Vec<Value> {
    let off = switched_off(settings);
    commands::all(host)
        .into_iter()
        .filter(|(_, c)| c.risk != Risk::Blocked)
        .map(|(id, c)| {
            json!({
                "id": id, "name": name_of(&id), "group": name_of(&id).split_once('-').map_or("", |p| p.0), "label": c.label, "description": c.about,
                "risk": c.risk.as_str(), "permission": c.permission, "reads_only": c.reads_only(), "available": c.available(),
                "on": !off.contains(id.as_str()), "mine": who.can_anywhere(c.permission),
                "args": c.args.iter().map(|a| json!({"name": a.name, "about": a.about, "required": a.required, "list": matches!(a.kind, Kind::List), "choices": choices(a)})).collect::<Vec<_>>(),
            })
        })
        .collect()
}

/// An argument's choices, `(value, name)`, as they are now.
fn choices(arg: &Arg) -> Vec<(String, String)> {
    arg.choices.as_ref().map_or_else(Vec::new, |c| c().into_iter().take(CHOICES_MAX).collect())
}

fn argument_schema(arg: &Arg) -> Value {
    let mut about = arg.about.to_owned();
    let choices = choices(arg);
    // Choices are what is saved now, not the only values taken, so they are described rather than made an `enum`.
    if !choices.is_empty() {
        let list: Vec<String> = choices.iter().map(|(v, n)| if n.is_empty() || n == v { v.clone() } else { format!("{v} ({n})") }).collect();
        about = format!("{about}. One of: {}", list.join(", "));
    }
    let mut out = match &arg.kind {
        Kind::Text => json!({"type": "string"}),
        Kind::Integer { min, max } => json!({"type": "integer", "minimum": min, "maximum": max}),
        Kind::Number { min, max } => json!({"type": "number", "minimum": min, "maximum": max}),
        Kind::Bool => json!({"type": "boolean"}),
        Kind::OneOf(allowed) => json!({"type": "string", "enum": allowed}),
        Kind::List => json!({"type": "array", "items": {"type": "string"}}),
    };
    out["description"] = json!(about);
    out
}

/// The JSON schema of what a tool takes. A pipeline takes nothing: its arguments are saved in it.
pub fn schema(tool: &Tool) -> Value {
    let args: &[Arg] = match &tool.act {
        Act::Command(c) => &c.args,
        Act::Pipeline(_) => &[],
    };
    let properties: Map<String, Value> = args.iter().map(|a| (a.name.to_owned(), argument_schema(a))).collect();
    let required: Vec<&str> = args.iter().filter(|a| a.required).map(|a| a.name).collect();
    json!({"type": "object", "properties": properties, "required": required, "additionalProperties": false})
}

/// Whether the arguments are ones the tool takes; the fixed sentence about the first that is not.
pub fn check(tool: &Tool, args: &Map<String, Value>) -> Result<(), String> {
    match &tool.act {
        Act::Command(c) => c.check(args).map(|_| ()),
        Act::Pipeline(steps) if args.is_empty() => steps.iter().try_for_each(|(_, c, saved)| c.check(saved).map(|_| ())),
        Act::Pipeline(_) => Err("A pipeline takes no arguments.".to_owned()),
    }
}

fn shown(value: &Value) -> String {
    let text = match value {
        Value::String(s) => s.clone(),
        Value::Bool(b) => if *b { "yes" } else { "no" }.to_owned(),
        Value::Array(a) => a.iter().map(shown).collect::<Vec<_>>().join(", "),
        other => other.to_string(),
    };
    text.chars().take(80).collect()
}

fn command_words(command: &Command, args: &Map<String, Value>) -> String {
    let said: Vec<String> = command
        .args
        .iter()
        .filter_map(|a| {
            let value = args.get(a.name).filter(|v| !v.is_null())?;
            // A saved id is said by its name.
            let text = shown(value);
            let named = choices(a).into_iter().find(|(v, n)| *v == text && !n.is_empty()).map(|(_, n)| n);
            Some(format!("{}: {}", a.name.replace('_', " "), named.unwrap_or(text)))
        })
        .collect();
    if said.is_empty() {
        command.label.to_owned()
    } else {
        format!("{} ({})", command.label, said.join(", "))
    }
}

/// A call in plain words, as the person asked to approve it reads it.
pub fn words(tool: &Tool, args: &Map<String, Value>) -> String {
    match &tool.act {
        Act::Command(c) => command_words(c, args),
        Act::Pipeline(steps) => {
            let steps: Vec<String> = steps.iter().enumerate().map(|(i, (_, c, a))| format!("{}. {}", i + 1, command_words(c, a))).collect();
            format!("{}: {}", tool.label, steps.join("; "))
        }
    }
}

const SECRET: [&str; 8] = ["password", "secret", "token", "passphrase", "api_key", "stream_key", "private_key", "psk"];

/// `value` with anything that reads as a secret blanked. The admin routes already leave secrets out; this is the second lock on
/// what goes to an AI provider or a client.
pub fn redact(value: &Value) -> Value {
    match value {
        Value::Object(o) => Value::Object(
            o.iter()
                .map(|(k, v)| {
                    let low = k.to_ascii_lowercase();
                    let secret = (low == "pin" || SECRET.iter().any(|s| low.contains(s))) && (v.is_string() || v.is_number()) && v.as_str() != Some("");
                    (k.clone(), if secret { json!("(hidden)") } else { redact(v) })
                })
                .collect(),
        ),
        Value::Array(a) => Value::Array(a.iter().map(redact).collect()),
        Value::String(s) if s.contains("key=") || s.contains("token=") => json!("(hidden)"),
        other => other.clone(),
    }
}

/// An answer as text for a model: secrets blanked, and no longer than [`STATE_MAX`].
pub fn bounded(value: &Value) -> Value {
    let clean = redact(value);
    let text = clean.to_string();
    if text.len() <= STATE_MAX {
        return clean;
    }
    let mut end = STATE_MAX;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    json!({"truncated": true, "start": text.get(..end).unwrap_or_default()})
}
