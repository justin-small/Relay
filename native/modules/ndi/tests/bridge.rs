#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! The Bridge machines, the sdk restart flag and the operator's picture detail (#658).

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use relay_core::{Host, Shutdown};
use relay_module_ndi::bridge::{check, start_text, via, view, why_not};
use relay_module_ndi::pool::{Changes, Pool};
use relay_module_ndi::settings::{clean_settings, defaults, sdk_keys};
use relay_module_ndi::viewer::{Limits, Viewers};
use serde_json::{json, Value};

fn machines() -> Vec<Value> {
    clean_settings(&json!({"bridge": [
        {"id": "aaaa", "name": "Main", "role": "host", "address": "203.0.113.5", "port": 5990},
        {"id": "bbbb", "name": "Remote", "role": "join", "address": "bridge.example.org"}
    ]}))["bridge"]
        .as_array()
        .cloned()
        .unwrap()
}

#[test]
fn a_source_from_a_bridge_machine_says_which() {
    let m = machines();
    assert_eq!(via("203.0.113.5:5961", &m), "Main");
    assert_eq!(via("BRIDGE.example.org", &m), "Remote", "a bare address, any case");
    assert_eq!(via("198.51.100.9:5961", &m), "");
    assert_eq!(via("", &m), "");
}

#[test]
fn start_text_leaves_the_key_to_the_operator() {
    let m = machines();
    let host = start_text(&m[0]);
    assert_eq!(host["windows"], "NDI Bridge.exe /host /autorun");
    assert!(host["linux"].as_str().unwrap().contains("TCP 5990"));
    let join = start_text(&m[1]);
    let linux = join["linux"].as_str().unwrap();
    assert!(linux.contains("bridge.example.org:5990") && linux.contains("YOUR-ENCRYPTION-KEY"), "{linux}");
    assert_eq!(join["notes"].as_array().unwrap().len(), 2);
}

#[test]
fn the_page_gets_each_machine_with_its_check_and_start_text() {
    let m = machines();
    let v = view(&m, &json!({"aaaa": {"reachable": false, "error": "no"}}));
    assert_eq!(v[0]["reachable"], false);
    assert_eq!(v[0]["error"], "no");
    assert!(v[0]["start"]["windows"].is_string());
    assert!(v[1].get("reachable").is_none(), "a Join is never checked");
}

#[tokio::test]
async fn a_host_that_answers_is_reachable_and_one_that_does_not_is_not() {
    let host = Host::new(Shutdown::new());
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let closed = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let m = vec![
        json!({"id": "up", "name": "Up", "role": "host", "address": "127.0.0.1", "port": port}),
        json!({"id": "down", "name": "Down", "role": "host", "address": "127.0.0.1", "port": closed}),
        json!({"id": "join", "name": "Join", "role": "join", "address": "127.0.0.1", "port": port}),
    ];
    let got = check(host.net(), &m).await;
    assert_eq!(got["up"]["reachable"], true);
    assert_eq!(got["down"]["reachable"], false);
    assert!(!got["down"]["error"].as_str().unwrap().is_empty(), "a failure says why");
    assert!(got.get("join").is_none());
}

#[test]
fn only_what_the_sdk_reads_at_start_counts_for_a_restart() {
    let a = defaults();
    let mut b = a.clone();
    b["view_fps"] = json!(30);
    assert_eq!(sdk_keys(&a), sdk_keys(&b), "viewer limits are not the SDK's");
    let c = clean_settings(&json!({"servers": ["10.0.0.9"]}));
    assert_ne!(sdk_keys(&a), sdk_keys(&c));
}

#[test]
fn picture_detail_is_high_unless_low() {
    assert_eq!(defaults()["view_bandwidth"], "high");
    assert_eq!(clean_settings(&json!({"view_bandwidth": "low"}))["view_bandwidth"], "low");
    assert_eq!(clean_settings(&json!({"view_bandwidth": "medium"}))["view_bandwidth"], "high");
    assert_eq!(clean_settings(&json!({"view_bandwidth": 3}))["view_bandwidth"], "high");
    assert!(!Limits::from_settings(&defaults()).low);
    assert!(Limits::from_settings(&json!({"view_bandwidth": "low"})).low);
}

#[test]
fn the_viewer_takes_nds_reduced_stream_on_low_and_keeps_its_receiver_until_the_last_viewer_leaves() {
    let opened = Arc::new(Mutex::new(Vec::<bool>::new()));
    let count = Arc::new(AtomicUsize::new(0));
    let pool = {
        let (opened, count) = (Arc::clone(&opened), Arc::clone(&count));
        Pool::with_opener(Arc::new(Changes::default()), None, Arc::new(move |_, bandwidth| {
            opened.lock().unwrap().push(bandwidth == relay_ndi::recv::Bandwidth::Lowest);
            count.fetch_add(1, Ordering::SeqCst);
            Err("no such source".to_owned())
        }))
    };
    let low = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let viewers = {
        let low = Arc::clone(&low);
        Viewers::new(Arc::clone(&pool), Arc::new(move || Limits::from_settings(&json!({"view_bandwidth": if low.load(Ordering::SeqCst) { "low" } else { "high" }}))))
    };
    let first = viewers.open("CAM").expect("feed");
    let end = std::time::Instant::now() + Duration::from_secs(5);
    while count.load(Ordering::SeqCst) < 1 {
        assert!(std::time::Instant::now() < end, "the receiver was never tried");
        std::thread::sleep(Duration::from_millis(10)); // allow-sleep: polls a counter a thread bumps
    }
    low.store(false, Ordering::SeqCst);
    let second = viewers.open("CAM").expect("same feed");
    assert!(Arc::ptr_eq(&first, &second), "an open feed keeps its receiver when the setting changes");
    assert_eq!(*opened.lock().unwrap(), vec![true], "one receiver, the low one");
}

#[test]
fn a_host_that_did_not_answer_is_explained_in_a_short_sentence() {
    let advice = "Nothing answered on that address and port. Check the port forward.";
    assert_eq!(why_not("connection refused"), "connection refused", "the network's own short words are kept");
    assert_eq!(why_not("timed out"), advice);
    assert_eq!(why_not(&"x".repeat(119)), "x".repeat(119), "just under the limit is kept");
    assert_eq!(why_not(&"x".repeat(120)), advice, "a long message is replaced");
    assert_eq!(why_not(&"x".repeat(500)), advice);
}
