//! The caption hub: a viewer that applies the frames it is sent (through drops and resumes) shows what the hub holds.

use std::sync::Arc;

use relay_core::hub::{Hub, PassThrough, Subscription};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tear_host::{Choice, Failure, Host, HostCtx, Hosts, Test, TestInfo, World};

const HISTORY: usize = 3;

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub enum Action {
    Delta { text: &'static str },
    /// `None` commits the open text; `Some` is the settled segment from the API.
    Final { text: Option<&'static str> },
    Reset,
    Drop { viewer: usize },
    Resume { viewer: usize },
}

/// What a browser keeps.
#[derive(Default)]
struct Viewer {
    finals_only: bool,
    sub: Option<Subscription>,
    last_id: Option<u64>,
    lines: Vec<String>,
    open: String,
}

impl Viewer {
    fn drain(&mut self) {
        while let Some(frame) = self.sub.as_mut().and_then(|s| s.try_recv().ok()) {
            let text = String::from_utf8_lossy(&frame).into_owned();
            let mut data = Value::Null;
            for line in text.lines() {
                if let Some(id) = line.strip_prefix("id: ") {
                    self.last_id = id.parse().ok();
                } else if let Some(json) = line.strip_prefix("data: ") {
                    data = serde_json::from_str(json).unwrap_or(Value::Null);
                }
            }
            self.apply(&data);
        }
    }

    fn apply(&mut self, msg: &Value) {
        let text = |v: &Value| v.as_str().unwrap_or("").to_owned();
        if msg["type"] == "snapshot" {
            self.lines = msg["lines"].as_array().into_iter().flatten().map(|l| text(&l["text"])).collect();
            self.open = text(&msg["open"]);
        } else if msg["final"] == true {
            self.lines.push(text(&msg["text"]));
            self.open.clear();
        } else if msg.get("text").is_some() {
            self.open = text(&msg["text"]);
        } else {
            self.open.push_str(&text(&msg["delta"]));
        }
    }
}

pub struct App {
    hub: Arc<Hub>,
    viewers: Vec<Viewer>,
}

impl App {
    fn truth(&self) -> Value {
        let mut sub = self.hub.subscribe("s", "en", None, false);
        let frame = sub.try_recv().map(|f| String::from_utf8_lossy(&f).into_owned()).unwrap_or_default();
        let data = frame.lines().find_map(|l| l.strip_prefix("data: ")).unwrap_or("null");
        serde_json::from_str(data).unwrap_or(Value::Null)
    }
}

struct HubHost;

impl Host for HubHost {
    type App = App;
    type Action = Value;
    type Reply = ();
    type Snap = ();

    fn open(&self, _ctx: &HostCtx) -> Result<App, Failure> {
        let hub = Hub::with(Box::new(|_| Box::new(PassThrough)), Box::new(|| 1.0));
        hub.set_history_lines(HISTORY);
        let viewers = [false, true]
            .into_iter()
            .map(|finals_only| {
                let mut v = Viewer { finals_only, sub: Some(hub.subscribe("s", "en", None, finals_only)), ..Viewer::default() };
                v.drain();
                v
            })
            .collect();
        Ok(App { hub, viewers })
    }

    fn act(&self, app: &mut App, action: Value, _ctx: &HostCtx) -> Result<(), Failure> {
        let text = |v: &Value| v["text"].as_str().map(str::to_owned);
        let at = |v: &Value| v["viewer"].as_u64().and_then(|n| usize::try_from(n).ok()).unwrap_or(0);
        if let Some(a) = action.get("Delta") {
            app.hub.publish_delta("s", "en", &text(a).unwrap_or_default());
        } else if let Some(a) = action.get("Final") {
            app.hub.publish_final("s", "en", text(a).as_deref());
        } else if action == json!("Reset") {
            app.hub.reset("s", "en");
        } else if let Some(a) = action.get("Drop") {
            if let Some(v) = app.viewers.get_mut(at(a)) {
                v.sub = None;
            }
        } else if let Some(a) = action.get("Resume") {
            if let Some(v) = app.viewers.get_mut(at(a)) {
                if v.sub.is_none() {
                    v.sub = Some(app.hub.subscribe("s", "en", v.last_id, v.finals_only));
                }
            }
        }
        app.viewers.iter_mut().for_each(Viewer::drain);
        Ok(())
    }
}

pub struct HubTest;

impl Test for HubTest {
    type State = ();
    type Action = Action2;

    fn info(&self) -> TestInfo {
        crate::info("hub-viewers", "a connected caption viewer shows what the hub holds", "hub", 16)
    }

    fn hosts(&self) -> Hosts {
        Hosts::new().host("hub", HubHost)
    }

    fn state(&self) {}

    fn choices(&self, _w: &World<'_, ()>) -> Vec<Choice<Action2>> {
        let mut all = vec![
            (Action::Delta { text: "ab " }, 5),
            (Action::Delta { text: "cd" }, 3),
            (Action::Final { text: None }, 3),
            (Action::Final { text: Some("Settled.") }, 1),
            (Action::Final { text: Some("") }, 1),
            (Action::Reset, 1),
        ];
        for viewer in 0..2 {
            all.push((Action::Drop { viewer }, 2));
            all.push((Action::Resume { viewer }, 2));
        }
        all.into_iter().map(|(a, w)| Choice::exact(Action2(serde_json::to_value(a).unwrap_or_default())).weight(w)).collect()
    }

    fn act(&self, w: &mut World<'_, ()>, action: Action2) -> Result<(), Failure> {
        w.send("hub", action.0);
        Ok(())
    }

    fn check(&self, w: &World<'_, ()>) -> Result<(), Failure> {
        let app = w.app::<App>("hub");
        let truth = app.truth();
        let held: Vec<&str> = truth["lines"].as_array().into_iter().flatten().filter_map(|l| l["text"].as_str()).collect();
        let open = truth["open"].as_str().unwrap_or("");
        for (i, v) in app.viewers.iter().enumerate().filter(|(_, v)| v.sub.is_some()) {
            // A viewer may keep older lines than the hub does; its newest ones must be the hub's.
            let tail: Vec<&str> = v.lines.iter().skip(v.lines.len().saturating_sub(held.len())).map(String::as_str).collect();
            if tail != held || (held.is_empty() && !v.lines.is_empty()) {
                return Err(Failure::assert("viewer-lines", format!("viewer {i} shows {:?}, the hub holds {held:?}", v.lines)));
            }
            if !v.finals_only && v.open != open {
                return Err(Failure::assert("viewer-open-text", format!("viewer {i} still shows {:?} as unfinished, the hub has {open:?}", v.open)));
            }
        }
        Ok(())
    }
}

/// An action as JSON: `Action` borrows its text for the choice list, so it cannot be read back.
#[derive(Serialize, Deserialize)]
pub struct Action2(Value);
