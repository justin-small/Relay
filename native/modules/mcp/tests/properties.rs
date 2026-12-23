//! What holds for any input: the messages a client sends, and the settings a file holds.

#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]

use quickcheck::quickcheck;
use relay_module_mcp::{protocol, settings, tools};
use serde_json::{json, Value};

quickcheck! {
    fn any_bytes_are_a_message_or_a_refusal(body: Vec<u8>) -> bool {
        match protocol::parse(&body) {
            Ok(_) => true,
            Err((code, why)) => code < 0 && !why.is_empty(),
        }
    }

    fn a_pipeline_id_is_one_a_tool_name_can_hold(name: String) -> bool {
        let slug = settings::slug(&name);
        slug.len() <= 40 && slug.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
    }

    fn cleaning_twice_changes_nothing(disabled: Vec<String>, names: Vec<String>, command: String) -> bool {
        let pipelines: Vec<Value> = names.iter().map(|n| json!({"name": n, "steps": [{"command": command, "args": {"a": n}}]})).collect();
        let once = settings::clean(&json!({"disabled": disabled, "pipelines": pipelines}));
        settings::clean(&once) == once && once["pipelines"].as_array().unwrap().len() <= settings::PIPELINES_MAX
    }

    fn a_tool_name_is_one_a_model_takes(id: String) -> bool {
        let name = tools::name_of(&id);
        name.len() <= 64 && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    }

    fn what_is_handed_on_is_bounded(text: String, times: u8) -> bool {
        let value = json!({"a": text.repeat(usize::from(times) * 16)});
        tools::bounded(&value).to_string().len() <= tools::STATE_MAX * 7
    }
}

#[test]
fn a_name_cut_just_after_a_space_stays_as_it_was_cleaned() {
    let name = format!("{}\u{2000}more", "a".repeat(settings::NAME_MAX - 1));
    let once = settings::clean(&json!({"pipelines": [{"name": name, "steps": [{"command": "obs.scene"}]}]}));
    assert_eq!(once["pipelines"][0]["name"], json!("a".repeat(settings::NAME_MAX - 1)));
    assert_eq!(settings::clean(&once), once);
}

#[test]
fn secrets_are_blanked_wherever_they_sit() {
    let hidden = tools::redact(&json!({"machines": [{"password": "p", "stream_key": "k", "url": "https://x/?key=abc", "name": "PC"}], "has_password": true}));
    assert_eq!(hidden, json!({"machines": [{"password": "(hidden)", "stream_key": "(hidden)", "url": "(hidden)", "name": "PC"}], "has_password": true}));
}

#[test]
fn only_a_plain_yes_is_a_yes() {
    assert!(protocol::accepted(&json!({"action": "accept"})));
    for no in [json!({"action": "decline"}), json!({"action": "cancel"}), json!({}), Value::Null, json!({"action": "accept", "content": {"allow": false}})] {
        assert!(!protocol::accepted(&no), "{no}");
    }
}

#[test]
fn a_long_turn_is_shortened_to_what_may_be_sent() {
    use relay_module_mcp::history::{fitted, BYTES_MAX};
    let answer = "x".repeat(24 * 1024);
    let mut messages = vec![serde_json::json!({"role": "user", "content": "read everything"})];
    for i in 0..64 {
        messages.push(serde_json::json!({"role": "tool", "tool_call_id": i.to_string(), "content": answer}));
    }
    let sent = fitted(&messages);
    let size: usize = sent.iter().map(|m| m.to_string().len()).sum();
    assert_eq!(sent.len(), messages.len(), "every call keeps an answer");
    assert!(size <= BYTES_MAX, "{size}");
    assert_eq!(sent.last(), messages.last(), "the newest answer is whole");
}
