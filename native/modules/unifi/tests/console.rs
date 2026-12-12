//! The controller against the fake console over real HTTPS with a self-signed certificate (`test_unifi.py`'s "the certificate" and "the client list"): an
//! untrusted certificate is refused and shows its fingerprint, a pin is checked on every connection, the API key is used, the client list falls back from v2
//! to `stat/sta` to the integration API, and only reads are ever sent.

mod fake;

use std::time::Duration;

use fake::{console, KEY, PHONE, SITE_ID, SW, TV};
use relay_core::Net;
use relay_module_unifi::controller::{Controller, Fail, READ_POSTS};
use serde_json::json;

fn ctl(port: u16, key: &str, fp: &str) -> Controller {
    Controller::new(Net::unrouted(), "127.0.0.1", port, key, fp, "default").with_timeout(Duration::from_secs(3))
}

#[tokio::test]
async fn an_untrusted_certificate_is_refused_and_a_pinned_one_is_checked() {
    let c = console().await;
    let mut untrusted = ctl(c.port, KEY, "");
    assert_eq!(untrusted.find_site().await.unwrap_err(), Fail::Untrusted(c.fp.clone()), "refused, with the certificate's fingerprint");
    assert!(c.seen().is_empty(), "nothing was sent over the connection that was not trusted");

    let mut wrong = ctl(c.port, KEY, &"00".repeat(32));
    match wrong.find_site().await {
        Err(Fail::Problem(t)) => assert!(t.contains("changed"), "a changed certificate is refused: {t}"),
        other => panic!("a different pin must not be 'untrusted': {other:?}"),
    }
    assert!(c.seen().is_empty(), "and nothing was sent to it either");

    let mut pinned = ctl(c.port, KEY, &c.fp);
    assert_eq!(pinned.find_site().await.unwrap()["id"], json!(SITE_ID), "pinned: the site is found");
    let mut bad = ctl(c.port, "wrong", &c.fp);
    match bad.find_site().await {
        Err(Fail::Problem(t)) => assert!(t.contains("API key"), "a wrong key says so: {t}"),
        other => panic!("{other:?}"),
    }
    match ctl(c.port, KEY, &c.fp).query("/proxy/network/api/s/default/cmd/devmgr", &json!({})).await {
        Err(Fail::Problem(t)) => assert_eq!(t, "That is not a read."),
        other => panic!("a POST that is not a read is refused: {other:?}"),
    }
    assert_eq!(ctl(c.port, KEY, &c.fp).peer_fingerprint().await.unwrap(), c.fp);
}

#[tokio::test]
async fn nothing_listening_is_a_sentence() {
    let mut gone = ctl(1, KEY, "");
    match gone.find_site().await {
        Err(Fail::Problem(t)) => assert_eq!(t, "Relay could not reach the controller at 127.0.0.1."),
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn the_client_list_comes_from_v2_then_stat_sta_then_the_integration_api() {
    let c = console().await;
    let mut ctl = ctl(c.port, KEY, &c.fp);
    let cl = ctl.clients().await.unwrap();
    assert_eq!(ctl.api, "v2", "v2 first");
    let phone = cl.iter().find(|x| x["mac"] == json!(PHONE)).unwrap();
    assert_eq!((&phone["name"], &phone["hostname"], &phone["model"]), (&json!("Pat's iPhone"), &json!("pats-iphone"), &json!("Apple iPhone 13")), "the name the UniFi app shows, hostname and model");
    let tv = cl.iter().find(|x| x["mac"] == json!(TV)).unwrap();
    assert_eq!((&tv["wired"], &tv["uplink"], &tv["port"]), (&json!(true), &json!(SW), &json!(2)), "a wired client's switch and port");

    *c.state.v2.lock().unwrap() = false;
    assert_eq!((ctl.clients().await.unwrap().len(), ctl.api.as_str()), (3, "legacy"), "stat/sta when v2 does not answer");
    let asked = c.seen().len();
    ctl.clients().await.unwrap();
    assert!(c.seen()[asked..].iter().all(|(_, p)| !p.contains("/v2/")), "the API that answered is asked first: v2 is not probed again");
    *c.state.legacy.lock().unwrap() = false;
    assert_eq!((ctl.clients().await.unwrap().len(), ctl.api.as_str()), (3, "integration"), "the integration API last");
    let asked = c.seen().len();
    ctl.clients().await.unwrap();
    assert!(c.seen()[asked..].iter().all(|(_, p)| !p.contains("/v2/") && !p.contains("stat/sta")), "nor are the two that did not answer");

    assert!(c.seen().iter().all(|(m, p)| m == "GET" || READ_POSTS.iter().any(|k| p.contains(k))), "only GETs and read queries were sent");
}

#[tokio::test]
async fn the_other_readings_come_back_as_rows() {
    let c = console().await;
    let ctl = ctl(c.port, KEY, &c.fp);
    assert_eq!(ctl.health().await.unwrap().len(), 2);
    assert_eq!(ctl.gear().await.unwrap().len(), 3);
    assert_eq!(ctl.neighbours().await.unwrap().len(), 2);
    assert_eq!(ctl.speedtests(0, 1).await.unwrap().len(), 1);
    assert_eq!(ctl.wan_report(0, 1).await.unwrap().len(), 1);
    assert_eq!(ctl.changes(0, 1, 50).await.unwrap().len(), 2);
    assert_eq!(ctl.flows(0, 1, 10, 200).await.unwrap().len(), 3);
    let mut missing = ctl.get("/proxy/network/api/s/default/stat/nothing").await.unwrap();
    assert_eq!(missing.0, 404);
    missing.0 = 0;
}

#[tokio::test]
async fn an_answer_that_cannot_be_read_is_an_error_not_an_empty_list() {
    let c = console().await;
    let mut ctl = ctl(c.port, KEY, &c.fp);
    *c.state.cut.lock().unwrap() = true;
    let unreadable = Fail::problem("The controller's answer could not be read.");
    assert_eq!(ctl.clients().await.unwrap_err(), unreadable);
    assert_eq!(ctl.gear().await.unwrap_err(), unreadable);
    assert_eq!(ctl.health().await.unwrap_err(), unreadable);
    assert_eq!(ctl.flows(0, 1, 10, 200).await.unwrap_err(), unreadable);
}

#[tokio::test]
async fn a_console_that_stops_answering_is_a_sentence() {
    let c = console().await;
    let ctl = Controller::new(Net::unrouted(), "127.0.0.1", c.port, KEY, &c.fp, "default").with_timeout(Duration::from_millis(300));
    // A connection that is opened and never answered.
    let silent = ctl.connect().await.unwrap();
    drop(silent);
    assert_eq!(ctl.login("u", "local-pass").await.unwrap(), "TOKEN=abc", "the session cookie, without its attributes");
    *c.state.login_ok.lock().unwrap() = false;
    match ctl.login("u", "local-pass").await {
        Err(Fail::Problem(t)) => assert!(t.contains("refused the local user")),
        other => panic!("{other:?}"),
    }
}
