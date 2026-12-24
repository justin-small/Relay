//! Network problems as alerts (#822): which of the map's "needs a look" items the operator asked to hear about, how long
//! one has to last, and raising each once. Pure decisions; the caller keeps the state in `network_problems` and presses the
//! alert button.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Value};

/// The kinds an operator can choose, as `netmap::issues` marks them; `module` is a module that has stopped working, `spare` a spare
/// server that is gone or could not take over.
pub const KINDS: [&str; 7] = ["port", "poe", "offline", "source", "note", "module", "spare"];
/// The kinds that are not read from the map.
const OFF_MAP: [&str; 2] = ["module", "spare"];
pub const AFTER_MIN: i64 = 10;
pub const AFTER_MAX: i64 = 3600;
pub const AFTER_DEFAULT: i64 = 60;
const BUTTON_DEFAULT: &str = "Network";
/// Only this many problems are followed at once.
const MAX_OPEN: usize = 200;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub kinds: BTreeSet<String>,
    /// Map ids of the devices to alert for; empty means every device.
    pub devices: BTreeSet<String>,
    pub after_s: i64,
    /// The alert button raised, by name.
    pub button: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self { kinds: BTreeSet::new(), devices: BTreeSet::new(), after_s: AFTER_DEFAULT, button: BUTTON_DEFAULT.to_owned() }
    }
}

impl Settings {
    /// What config holds under `network_alerts`, with anything not allowed left out. Every kind is off until chosen.
    pub fn read(raw: &Value) -> Self {
        let strings = |k: &str| raw[k].as_array().into_iter().flatten().filter_map(Value::as_str);
        let button = raw["button"].as_str().map(str::trim).filter(|b| !b.is_empty()).unwrap_or(BUTTON_DEFAULT);
        Self {
            kinds: strings("kinds").filter(|k| KINDS.contains(k)).map(str::to_owned).collect(),
            devices: strings("devices").filter(|d| crate::netmap::valid_id(d)).take(500).map(str::to_owned).collect(),
            after_s: raw["after_s"].as_i64().unwrap_or(AFTER_DEFAULT).clamp(AFTER_MIN, AFTER_MAX),
            button: button.chars().take(40).collect(),
        }
    }

    /// Whether a chosen kind needs the map to be read.
    pub fn need_map(&self) -> bool {
        self.kinds.iter().any(|k| !OFF_MAP.contains(&k.as_str()))
    }

    pub fn json(&self) -> Value {
        json!({"kinds": self.kinds, "devices": self.devices, "after_s": self.after_s, "button": self.button})
    }
}

/// A problem being followed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Open {
    pub title: String,
    pub detail: String,
    pub since: i64,
    pub alerted: bool,
}

/// A stable name for one issue: its wording (an error count, say) may change while it stays the same problem.
pub fn key_of(issue: &Value) -> String {
    let text = |k: &str| issue[k].as_str().map_or_else(|| issue[k].as_i64().map_or_else(String::new, |n| n.to_string()), str::to_owned);
    let kind = text("kind");
    match kind.as_str() {
        "port" => format!("port:{}:{}", text("switch"), text("port")),
        "module" => format!("module:{}", text("module")),
        // There is one spare, whatever is wrong with it and whatever it is called.
        "spare" => kind,
        "poe" | "offline" => format!("{kind}:{}", text("device")),
        _ => format!("{kind}:{}", text("title")),
    }
}

/// An "offline" issue for each device the operator chose by ID that the map no longer lists: a source that works but has
/// stopped naming a device leaves nothing on the map to mark. Nothing is said while a source that is on has not reported
/// at all, as its devices are not on the map yet. `known` is Relay's name for each device it keeps.
pub fn missing(settings: &Settings, devices: &[Value], sources: &[Value], known: &BTreeMap<String, String>) -> Vec<Value> {
    let waiting = sources.iter().any(|s| s["on"] == json!(true) && s["count"] == json!(0) && s["error"].as_str().is_some_and(|e| !e.is_empty()));
    if waiting {
        return Vec::new();
    }
    let listed: BTreeSet<String> = devices.iter().flat_map(|d| d["id"].as_str().map(str::to_owned).into_iter().chain(crate::netmap::device_keys(d))).collect();
    settings
        .devices
        .iter()
        .filter(|id| !listed.contains(*id))
        // Only one Relay has seen, so a mistyped ID raises nothing.
        .filter_map(|id| known.get(id).map(|name| (id, if name.is_empty() { id } else { name })))
        .map(|(id, name)| json!({"level": "err", "kind": "offline", "title": format!("{name} is not answering"), "detail": "Nothing reports it any more.", "device": id, "switch": ""}))
        .collect()
}

/// The issues the settings ask about. `covered` is the devices another part of Relay already alerts for.
pub fn wanted<'a>(issues: &'a [Value], settings: &Settings, covered: &BTreeSet<String>) -> Vec<&'a Value> {
    issues
        .iter()
        .filter(|i| {
            let device = i["device"].as_str().unwrap_or("");
            let switch = i["switch"].as_str().unwrap_or("");
            settings.kinds.contains(i["kind"].as_str().unwrap_or(""))
                && !covered.contains(device)
                && (settings.devices.is_empty() || device.is_empty() || settings.devices.contains(device) || settings.devices.contains(switch))
        })
        .collect()
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Step {
    pub open: BTreeMap<String, Open>,
    /// Problems that have now lasted long enough, for the first time.
    pub raised: Vec<String>,
    /// Nothing alerted is left, so the alert can stop.
    pub cleared: bool,
}

/// One look: what was open, what is wrong now, and the time.
pub fn step(open: &BTreeMap<String, Open>, now_wrong: &[&Value], settings: &Settings, now: i64) -> Step {
    let mut out = Step::default();
    for issue in now_wrong.iter().take(MAX_OPEN) {
        let key = key_of(issue);
        let text = |k: &str| issue[k].as_str().unwrap_or("").chars().take(300).collect::<String>();
        let mut held = open.get(&key).cloned().unwrap_or_else(|| Open { since: now, ..Open::default() });
        (held.title, held.detail) = (text("title"), text("detail"));
        if !held.alerted && now.saturating_sub(held.since) >= settings.after_s {
            held.alerted = true;
            out.raised.push(key.clone());
        }
        out.open.insert(key, held);
    }
    out.cleared = open.values().any(|o| o.alerted) && !out.open.values().any(|o| o.alerted);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn issue(device: &str, detail: &str) -> Value {
        json!({"kind": "offline", "device": device, "switch": "", "title": "Camera is not answering", "detail": detail})
    }

    #[test]
    fn a_problem_alerts_once_after_it_has_lasted_and_clears_when_it_ends() {
        let s = Settings::read(&json!({"kinds": ["offline"], "after_s": 30}));
        let a = issue("mac:aa", "one");
        let list = vec![a];
        let now_wrong = wanted(&list, &s, &BTreeSet::new());
        let first = step(&BTreeMap::new(), &now_wrong, &s, 100);
        assert!(first.raised.is_empty() && !first.cleared);
        let second = step(&first.open, &now_wrong, &s, 130);
        assert_eq!(second.raised.len(), 1);
        let again = step(&second.open, &now_wrong, &s, 200);
        assert!(again.raised.is_empty() && !again.cleared);
        let gone = step(&again.open, &[], &s, 210);
        assert!(gone.cleared && gone.open.is_empty());
    }

    #[test]
    fn a_chosen_device_that_leaves_the_map_is_not_answering() {
        let s = Settings::read(&json!({"kinds": ["offline"], "devices": ["ip:10.0.0.5", "ip:10.0.0.6"]}));
        let known = BTreeMap::from([("ip:10.0.0.5".to_owned(), "Stage box".to_owned())]);
        let working = vec![json!({"on": true, "count": 0, "error": ""})];
        let gone = missing(&s, &[], &working, &known);
        assert_eq!(gone.len(), 1, "an ID Relay never saw raises nothing");
        assert_eq!(gone[0]["title"], "Stage box is not answering");
        assert!(missing(&s, &[json!({"id": "ip:10.0.0.5"})], &working, &known).is_empty());
        let not_yet = vec![json!({"on": true, "count": 0, "error": "It is not reporting right now."})];
        assert!(missing(&s, &[], &not_yet, &known).is_empty());
    }

    #[test]
    fn a_module_that_stops_working_is_one_problem_whichever_devices_are_chosen() {
        let list = vec![json!({"kind": "module", "module": "obs", "title": "OBS has a problem"})];
        let s = Settings::read(&json!({"kinds": ["module"], "devices": ["mac:bb"]}));
        assert_eq!(wanted(&list, &s, &BTreeSet::new()).len(), 1);
        assert_eq!(key_of(&list[0]), "module:obs");
    }

    #[test]
    fn the_spare_is_one_problem_while_what_is_wrong_with_it_changes() {
        let s = Settings::read(&json!({"kinds": ["spare"], "devices": ["mac:bb"], "after_s": 30}));
        let said = |detail: &str| vec![json!({"kind": "spare", "title": "The spare, Booth, is not ready", "detail": detail})];
        let (gone, copying) = (said("Does not answer"), said("Still copying"));
        let first = step(&BTreeMap::new(), &wanted(&gone, &s, &BTreeSet::new()), &s, 100);
        let second = step(&first.open, &wanted(&copying, &s, &BTreeSet::new()), &s, 130);
        assert_eq!(second.raised, ["spare"], "the time it is not ready goes on counting");
    }

    #[test]
    fn the_map_is_read_only_for_the_kinds_on_it() {
        let need = |kinds: Value| Settings::read(&json!({"kinds": kinds})).need_map();
        assert!(!need(json!([])) && !need(json!(["module", "spare"])));
        assert!(need(json!(["port"])) && need(json!(["spare", "offline"])));
    }

    #[test]
    fn nothing_alerts_until_it_is_chosen_and_covered_devices_are_left_to_their_owner() {
        let list = vec![issue("mac:aa", "x")];
        assert!(wanted(&list, &Settings::default(), &BTreeSet::new()).is_empty());
        let s = Settings::read(&json!({"kinds": ["offline"]}));
        assert!(wanted(&list, &s, &BTreeSet::from(["mac:aa".to_owned()])).is_empty());
        let only = Settings::read(&json!({"kinds": ["offline"], "devices": ["mac:bb"]}));
        assert!(wanted(&list, &only, &BTreeSet::new()).is_empty());
    }
}
