//! One fake as the control page sees it.

use std::sync::Arc;

use serde_json::{json, Value};

use crate::link::Link;

/// The ports are `base` plus a fixed number each, so what is typed into Relay stays right from one run to the next.
#[derive(Clone, Copy)]
pub struct Ports(pub u16);

impl Ports {
    /// Base 0 asks the system for any free port (the tests).
    pub fn at(self, offset: u16) -> u16 {
        if self.0 == 0 {
            0
        } else {
            self.0 + offset
        }
    }
}

pub struct Action {
    name: &'static str,
    label: &'static str,
    /// What to type for it; `None` for a plain button.
    takes: Option<&'static str>,
}

impl Action {
    pub const fn button(name: &'static str, label: &'static str) -> Self {
        Self { name, label, takes: None }
    }

    pub const fn field(name: &'static str, label: &'static str, takes: &'static str) -> Self {
        Self { name, label, takes: Some(takes) }
    }
}

type Act = Box<dyn Fn(&str, &str) -> Result<(), String> + Send + Sync>;

pub struct Device {
    pub id: &'static str,
    pub name: String,
    pub module: &'static str,
    pub setup: Vec<(String, String)>,
    /// Environment variables Relay needs to reach it.
    pub env: Vec<(&'static str, String)>,
    /// The way in first, then any way back the fake has to Relay, so offline stops both.
    links: Vec<Arc<Link>>,
    state: Box<dyn Fn() -> Value + Send + Sync>,
    actions: Vec<(&'static str, &'static str, Option<&'static str>)>,
    act: Option<Act>,
}

impl Device {
    pub fn new(id: &'static str, name: &str, module: &'static str) -> Self {
        Self { id, name: name.to_owned(), module, setup: Vec::new(), env: Vec::new(), links: Vec::new(), state: Box::new(|| json!({})), actions: Vec::new(), act: None }
    }

    pub fn setup(mut self, fields: &[(&str, &str)]) -> Self {
        self.setup = fields.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect();
        self
    }

    pub fn env(mut self, name: &'static str, value: &str) -> Self {
        self.env.push((name, value.to_owned()));
        self
    }

    pub fn link(mut self, link: Arc<Link>) -> Self {
        self.links.push(link);
        self
    }

    pub fn state(mut self, f: impl Fn() -> Value + Send + Sync + 'static) -> Self {
        self.state = Box::new(f);
        self
    }

    pub fn actions(mut self, actions: &[Action], act: impl Fn(&str, &str) -> Result<(), String> + Send + Sync + 'static) -> Self {
        self.actions = actions.iter().map(|a| (a.name, a.label, a.takes)).collect();
        self.act = Some(Box::new(act));
        self
    }

    pub fn act(&self, action: &str, value: &str) -> Result<(), String> {
        match action {
            "offline" | "online" if !self.links.is_empty() => {
                self.links.iter().for_each(|l| l.set_online(action == "online"));
                Ok(())
            }
            _ => match &self.act {
                Some(act) if self.actions.iter().any(|a| a.0 == action) => act(action, value),
                _ => Err(format!("There is no action called {action}.")),
            },
        }
    }

    pub fn describe(&self) -> Value {
        json!({
            "id": self.id, "name": self.name, "module": self.module,
            "setup": self.setup, "env": self.env,
            "online": self.links.first().map(|l| l.online()),
            "heard": self.links.first().map(|l| l.heard()),
            "state": (self.state)(),
            "actions": self.actions.iter().map(|(n, l, t)| json!({"name": n, "label": l, "takes": t})).collect::<Vec<_>>(),
        })
    }
}

/// Flip a JSON boolean and say what it is now.
pub fn toggle(v: &mut Value) -> bool {
    let now = *v != json!(true);
    *v = json!(now);
    now
}
