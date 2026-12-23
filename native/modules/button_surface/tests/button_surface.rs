//! The settings rules: what a save accepts, what a panel is given and what a press calls.

use relay_module_button_surface::settings::{clean_stored, defaults, offered, target, validate, MAX_BUTTONS};
use serde_json::{json, Value};

fn companion_button(label: &str) -> Value {
    json!({"label": label, "colour": "green", "type": "companion", "page": 2, "row": 0, "column": 3})
}

#[test]
fn a_save_gives_each_button_an_id_and_keeps_the_ones_it_has() {
    let saved = validate(&json!({"companion": " http://10.0.0.5:8000/ ", "buttons": [
        companion_button("First"),
        {"id": "b1", "label": " Second ", "type": "webhook", "url": "https://example.com/hook?t=1"},
    ]}))
    .unwrap();
    assert_eq!(saved["companion"], "http://10.0.0.5:8000");
    assert_eq!((&saved["buttons"][0]["id"], &saved["buttons"][1]["id"]), (&json!("b2"), &json!("b1")), "a new button takes none over");
    assert_eq!(saved["buttons"][1]["label"], "Second");
    assert_eq!(clean_stored(&saved), saved, "what was saved reads back as it was");
}

#[test]
fn a_save_that_is_not_right_is_refused() {
    let with = |companion: &str, button: Value| validate(&json!({"companion": companion, "buttons": [button]}));
    assert!(with("", companion_button("A")).is_err(), "no address for Companion");
    assert!(with("ftp://x", companion_button("A")).is_err());
    assert!(with("http://x", companion_button("")).is_err());
    assert!(with("http://x", companion_button(&"x".repeat(25))).is_err());
    for (key, bad) in [("page", json!(0)), ("row", json!(32)), ("column", json!(-1)), ("colour", json!("pink")), ("type", json!("shell"))] {
        let mut one = companion_button("A");
        one[key] = bad;
        assert!(with("http://x", one).is_err(), "{key}");
    }
    assert!(with("", json!({"label": "A", "type": "webhook", "url": "file:///etc/passwd"})).is_err());
    let many: Vec<Value> = (0..=MAX_BUTTONS).map(|_| companion_button("A")).collect();
    assert!(validate(&json!({"companion": "http://x", "buttons": many})).is_err());
}

#[test]
fn the_limits_are_included() {
    assert_eq!(defaults(), json!({"companion": "", "buttons": []}));
    let many: Vec<Value> = (0..MAX_BUTTONS).map(|_| companion_button(&"x".repeat(24))).collect();
    let saved = validate(&json!({"companion": "http://x", "buttons": many})).unwrap();
    assert_eq!(saved["buttons"][MAX_BUTTONS - 1]["id"], "b12");
}

#[test]
fn an_id_that_is_not_one_is_replaced() {
    for bad in ["", "B1", "a/b", "abcdefghijklmnopq"] {
        let mut one = companion_button("A");
        one["id"] = json!(bad);
        let list = json!({"companion": "http://x", "buttons": [one]});
        assert_eq!(validate(&list).unwrap()["buttons"][0]["id"], "b1", "{bad:?}");
        assert_eq!(clean_stored(&list)["buttons"][0]["id"], "b1", "{bad:?}");
    }
    let mut one = companion_button("A");
    one["id"] = json!("abcdefgh12345678");
    assert_eq!(validate(&json!({"companion": "http://x", "buttons": [one]})).unwrap()["buttons"][0]["id"], "abcdefgh12345678");
}

#[test]
fn a_panel_is_given_names_and_colours_never_addresses() {
    let saved = validate(&json!({"companion": "http://secret", "buttons": [{"label": "A", "type": "webhook", "url": "http://x/token"}]})).unwrap();
    assert_eq!(offered(&saved), vec![json!({"id": "b1", "label": "A", "colour": ""})]);
}

#[test]
fn a_press_calls_companions_location_or_the_webhook() {
    let saved = validate(&json!({"companion": "http://c:8000", "buttons": [
        companion_button("Lights"), {"label": "Bell", "type": "webhook", "url": "http://x/bell"},
    ]}))
    .unwrap();
    assert_eq!(target(&saved, &saved["buttons"][0], "Booth"), ("http://c:8000/api/location/2/0/3/press".to_owned(), Vec::new()));
    let (url, body) = target(&saved, &saved["buttons"][1], "Booth");
    assert_eq!(url, "http://x/bell");
    assert_eq!(serde_json::from_slice::<Value>(&body).unwrap(), json!({"event": "button.pressed", "id": "b2", "button": "Bell", "panel": "Booth"}));
}

#[tokio::test]
async fn a_redirect_is_not_a_delivery() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://127.0.0.1:{}/", listener.local_addr().unwrap().port());
    tokio::spawn(async move {
        let (mut s, _) = listener.accept().await.unwrap();
        let _ = s.read(&mut [0u8; 4096]).await;
        let _ = s.write_all(b"HTTP/1.1 301 Moved\r\nLocation: http://elsewhere.invalid/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
    });
    let host = relay_core::Host::new(relay_core::Shutdown::new());
    let sent = relay_module_button_surface::http::post(host.net(), &url, Vec::new(), std::time::Duration::from_secs(3)).await;
    assert_eq!(sent, Err(relay_module_button_surface::http::Failed::Moved));
}
