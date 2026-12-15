//! The OBS signal path hops (#931).

use relay_module_obs::machine::{PathInput, PathState, SceneItem};
use relay_module_obs::trace::{connectors, hops};
use serde_json::{json, Value};

fn input(name: &str, muted: bool) -> PathInput {
    PathInput { name: name.to_owned(), muted, capture: name == "Desk feed" }
}

fn item(source: &str, visible: bool, nests: bool) -> SceneItem {
    SceneItem { source: source.to_owned(), visible, nests }
}

fn state(items: Option<Vec<SceneItem>>) -> PathState {
    PathState {
        connected: true,
        program: "Main".to_owned(),
        inputs: vec![input("Desk feed", false), input("Muted", true), input("Hidden", false), input("Elsewhere", false), input("Desktop", false)],
        items,
        everywhere: vec!["Desktop".to_owned()],
        streaming: false,
        recording: true,
    }
}

fn has(got: &[Value], name: &str, state: &str) -> bool {
    states(got).iter().any(|(n, s)| n == name && s == state)
}

fn states(got: &[Value]) -> Vec<(String, String)> {
    // A hop out of the scene is told by where it goes, a hop into it by where it comes from.
    let text = |v: &Value| v.as_str().unwrap_or("").to_owned();
    got.iter()
        .map(|h| {
            let out_of_scene = ["Main", "Scene on air"].iter().any(|s| h["from"]["name"] == *s);
            (text(if out_of_scene { &h["to"]["name"] } else { &h["from"]["name"] }), text(&h["state"]))
        })
        .collect()
}

#[test]
fn each_input_is_judged_against_the_scene_on_air() {
    let got = hops("m1", "PC", &state(Some(vec![item("Desk feed", true, false), item("Hidden", false, false)])));
    for (name, state) in [("Stream", "offline"), ("Recording", "ok"), ("Desk feed", "ok"), ("Muted", "muted"), ("Hidden", "broken"), ("Elsewhere", "broken"), ("Desktop", "ok")] {
        assert!(has(&got, name, state), "{name} should be {state}: {got:?}");
    }
    assert_eq!(got[2]["from"]["port"], json!(["obs:m1", "in:Desk feed"]));
    assert_eq!(got[2]["to"]["end"], json!(["obs", "m1:Main"]));
    assert_eq!(connectors("m1", "PC", &["Desk feed".to_owned()])["items"][0]["key"], "in:Desk feed");

    // A group or a nested scene may hold the input, so it is not called broken.
    let nested = hops("m1", "PC", &state(Some(vec![item("Group", true, true)])));
    assert!(has(&nested, "Elsewhere", "unknown"));
    assert!(has(&hops("m1", "PC", &state(None)), "Elsewhere", "unknown"));

    let gone = hops("m1", "PC", &PathState { connected: false, ..state(None) });
    assert_eq!((gone.len(), has(&gone, "Stream", "offline"), has(&gone, "Recording", "offline")), (2, true, true));
}
