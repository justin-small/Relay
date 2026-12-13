//! Looks, timers, messages and props made, changed and deleted from Relay (#634), over ProPresenter's own API. A change keeps everything Relay
//! does not edit: the object is read, the edited fields are put into it, and the whole is written back. View-only refuses every write (the client).
//! ProPresenter has no call that creates a prop (or a macro), so a prop can only be renamed or deleted.

use serde_json::{json, Map, Value};

use crate::client::text;
use crate::control::{seg, Control, ControlError, Done};
use crate::extras::ident;

const NAME_MAX: usize = 100;
const TEXT_MAX: usize = 500;
const LIST_MAX: usize = 200;
const SECONDS_MAX: i64 = 86_400;
/// The layers a look turns on and off for each screen.
pub const LAYERS: [&str; 6] = ["slide", "media", "video_input", "props", "messages", "announcements"];
const PERIODS: [&str; 3] = ["am", "pm", "24_hour"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Looks,
    Timers,
    Messages,
    Props,
}

impl Kind {
    pub fn parse(s: &str) -> Option<Kind> {
        match s {
            "looks" => Some(Kind::Looks),
            "timers" => Some(Kind::Timers),
            "messages" => Some(Kind::Messages),
            "props" => Some(Kind::Props),
            _ => None,
        }
    }

    fn list_path(self) -> &'static str {
        match self {
            Kind::Looks => "/v1/looks",
            Kind::Timers => "/v1/timers",
            Kind::Messages => "/v1/messages",
            Kind::Props => "/v1/props",
        }
    }

    fn item_path(self, uuid: &str) -> Result<String, ControlError> {
        let one = match self {
            Kind::Looks => "look",
            Kind::Timers => "timer",
            Kind::Messages => "message",
            Kind::Props => "prop",
        };
        Ok(format!("/v1/{one}/{}", seg(uuid)?))
    }
}

/// What the page shows and edits of one object.
pub fn editable(kind: Kind, o: &Value) -> Value {
    let (uuid, name) = ident(o);
    let mut out = json!({"uuid": uuid, "name": name});
    match kind {
        Kind::Looks => {
            out["screens"] = o["screens"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|s| LAYERS.iter().map(|l| ((*l).to_owned(), json!(s[*l] == true))).collect::<Map<_, _>>())
                .map(Value::Object)
                .collect();
        }
        Kind::Timers => {
            let (kind, seconds) = if o["count_down_to_time"].is_object() {
                out["period"] = json!(text(&o["count_down_to_time"], "period"));
                ("until", o["count_down_to_time"]["time_of_day"].as_i64())
            } else if o["elapsed"].is_object() {
                ("elapsed", o["elapsed"]["start_time"].as_i64())
            } else {
                ("countdown", o["countdown"]["duration"].as_i64())
            };
            out["type"] = json!(kind);
            out["seconds"] = json!(seconds.unwrap_or(0));
            out["overrun"] = json!(o["allows_overrun"] == true);
        }
        Kind::Messages => out["text"] = json!(o["message"].as_str().unwrap_or("")),
        Kind::Props => {}
    }
    out
}

/// The `{name}` placeholders in a message's text, in order, each once.
pub fn token_names(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for part in text.split('{').skip(1) {
        if let Some((name, _)) = part.split_once('}') {
            if !name.trim().is_empty() && !out.iter().any(|n| n == name) {
                out.push(name.to_owned());
            }
        }
    }
    out
}

/// `object` with what `want` says changed; `None` when `want` is not usable.
pub fn apply(kind: Kind, mut object: Value, want: &Value) -> Option<Value> {
    let name = want["name"].as_str()?.trim();
    if name.is_empty() || name.chars().count() > NAME_MAX {
        return None;
    }
    if !object["id"].is_object() {
        object["id"] = json!({"uuid": "", "index": 0});
    }
    object["id"]["name"] = json!(name);
    match kind {
        Kind::Looks => {
            // Layers by screen position, as ProPresenter applies them; a screen not mentioned stays as it is.
            if let (Some(screens), Some(wanted)) = (object["screens"].as_array_mut(), want["screens"].as_array()) {
                for (screen, w) in screens.iter_mut().zip(wanted) {
                    for layer in LAYERS {
                        if let Some(on) = w[layer].as_bool() {
                            screen[layer] = json!(on);
                        }
                    }
                }
            }
        }
        Kind::Timers => {
            let seconds = want["seconds"].as_i64().filter(|s| (0..=SECONDS_MAX).contains(s))?;
            let timer = match want["type"].as_str()? {
                "countdown" => ("countdown", json!({"duration": seconds})),
                "until" => ("count_down_to_time", json!({"time_of_day": seconds, "period": want["period"].as_str().filter(|p| PERIODS.contains(p))?})),
                "elapsed" => ("elapsed", json!({"start_time": seconds, "end_time": object["elapsed"]["end_time"].clone()})),
                _ => return None,
            };
            let map = object.as_object_mut()?;
            for old in ["countdown", "count_down_to_time", "elapsed"] {
                map.remove(old);
            }
            map.insert(timer.0.to_owned(), timer.1);
            map.insert("name".to_owned(), json!(name));
            map.insert("allows_overrun".to_owned(), json!(want["overrun"] == true));
        }
        Kind::Messages => {
            let said = want["text"].as_str().filter(|t| !t.trim().is_empty() && t.chars().count() <= TEXT_MAX)?;
            let old = object["tokens"].as_array().cloned().unwrap_or_default();
            object["message"] = json!(said);
            // A token that is still in the text keeps what it was (a timer or clock token stays one).
            object["tokens"] = token_names(said)
                .into_iter()
                .map(|n| old.iter().find(|t| t["name"] == n.as_str()).cloned().unwrap_or_else(|| json!({"name": n, "text": {"text": ""}})))
                .collect();
        }
        Kind::Props => {}
    }
    Some(object)
}

/// A new, empty object of `kind`; a look starts from what is on the screens now.
fn blank(kind: Kind, live_look: Value) -> Value {
    let id = json!({"uuid": "", "name": "", "index": 0});
    match kind {
        Kind::Looks => json!({"id": id, "screens": live_look["screens"].clone()}),
        Kind::Messages => json!({"id": id, "message": "", "tokens": [], "theme": {"uuid": "", "name": "", "index": 0}, "visible_on_network": true, "is_active": false}),
        Kind::Timers | Kind::Props => json!({"id": id}),
    }
}

impl Control {
    async fn raw(&self, kind: Kind) -> Done<Vec<Value>> {
        let got = self.get(kind.list_path()).await?;
        Ok(got.as_array().into_iter().flatten().take(LIST_MAX).cloned().collect())
    }

    async fn one(&self, kind: Kind, uuid: &str) -> Done<Value> {
        self.raw(kind).await?.into_iter().find(|o| ident(o).0 == uuid).ok_or(ControlError::Invalid)
    }

    pub async fn objects(&self, kind: Kind) -> Done<Value> {
        Ok(json!({"objects": self.raw(kind).await?.iter().map(|o| editable(kind, o)).collect::<Vec<_>>()}))
    }

    pub async fn create(&self, kind: Kind, want: &Value) -> Done {
        if kind == Kind::Props {
            return Err(ControlError::Invalid);
        }
        let live = if kind == Kind::Looks { self.get("/v1/look/current").await? } else { Value::Null };
        let object = apply(kind, blank(kind, live), want).ok_or(ControlError::Invalid)?;
        self.follower().need_client()?.post(kind.list_path(), Some(&object)).await?;
        Ok(None)
    }

    pub async fn change(&self, kind: Kind, uuid: &str, want: &Value) -> Done {
        let path = kind.item_path(uuid)?;
        let object = apply(kind, self.one(kind, uuid).await?, want).ok_or(ControlError::Invalid)?;
        self.follower().need_client()?.put(&path, &object).await?;
        Ok(None)
    }

    pub async fn remove(&self, kind: Kind, uuid: &str) -> Done {
        self.follower().need_client()?.delete(&kind.item_path(uuid)?).await?;
        Ok(None)
    }
}
