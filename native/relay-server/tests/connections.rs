//! Connection caps and keepalive, and the name and id panels know this Relay by.

use std::net::IpAddr;
use std::time::Duration;

use relay_server::announce::{self, Announcer, Where};
use relay_server::harden::Limits;
use relay_server::serve::{keep_alive, panel_reserve, share};
use serde_json::json;
use tokio::net::{TcpListener, TcpStream};

fn ip(text: &str) -> IpAddr {
    text.parse().expect("an address")
}

#[test]
fn viewers_behind_one_address_have_their_own_larger_cap() {
    let limits = Limits::default();
    let (viewers, _) = share(&limits, ip("10.0.0.7"), false, usize::MAX);
    let (panel, _) = share(&limits, ip("10.0.0.7"), true, usize::MAX);
    assert!(viewers >= 200, "200 phones behind one router");
    assert!(viewers > panel);
    assert_eq!(Limits::read(&json!({"conns_per_viewer": 900})).conns_per_viewer, 900);
}

#[test]
fn a_full_viewer_port_leaves_room_for_the_panel_and_this_computer() {
    let limits = Limits::default();
    let room = 1000;
    let viewers = share(&limits, ip("10.0.0.7"), false, room).1;
    let panel = share(&limits, ip("10.0.0.7"), true, room).1;
    let local = share(&limits, ip("127.0.0.1"), false, room).1;
    assert_eq!(panel, room);
    assert_eq!(local, room);
    assert_eq!(viewers, room - panel_reserve(room));
    assert!(viewers < panel);
}

#[tokio::test]
async fn an_accepted_connection_notices_a_client_that_vanished() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let _client = TcpStream::connect(listener.local_addr().expect("address")).await.expect("connect");
    let (sock, _) = listener.accept().await.expect("accept");
    keep_alive(&sock);
    let options = socket2::SockRef::from(&sock);
    assert!(options.keepalive().expect("readable"));
    #[cfg(any(target_os = "linux", target_os = "android"))]
    assert_eq!(options.tcp_user_timeout().expect("readable"), Some(Duration::from_secs(120)));
}

#[test]
fn the_saved_name_outlasts_a_change_of_host_name() {
    let dir = std::env::temp_dir().join(format!("relay-announce-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("folder");
    let settings = relay_config::Settings::new(&dir.join("config.json"));
    let first = announce::identity(&settings, "sound-mac");
    let later = announce::identity(&settings, "dhcp-10-0-0-7");
    assert_eq!(first, later);
    assert_eq!(first.0, "sound-mac");
    assert!(!first.1.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_address_announced_is_one_the_viewer_pages_answer_on() {
    let own = |a: &[&str]| a.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    assert_eq!(announce::address_for(&own(&["10.0.0.5"]), &own(&["0.0.0.0"])), (Some("10.0.0.5".to_owned()), false));
    let elsewhere = announce::address_for(&own(&["10.0.0.5"]), &own(&["127.0.0.1", "192.168.1.9"]));
    assert_eq!(elsewhere, (Some("192.168.1.9".to_owned()), true));
}

#[test]
fn an_announcer_that_could_not_start_tries_again() {
    let mut fail = true;
    let start = Box::new(move || {
        if std::mem::take(&mut fail) {
            Err(mdns_sd::Error::Msg("port in use".to_owned()))
        } else {
            mdns_sd::ServiceDaemon::new()
        }
    });
    let mut announcer = Announcer::starting_with("Test", "0", "id", start, Duration::ZERO);
    let at = Where { ip: "127.0.0.1".to_owned(), port: 8080, listeners: vec![("signage.screens".to_owned(), 8090)] };
    announcer.update(Some(at.clone()));
    assert!(announcer.current().is_none() && announcer.problem().is_some());
    announcer.update(Some(at.clone()));
    assert_eq!(announcer.current(), Some(&at));
    assert!(announcer.problem().is_none());
    announcer.stop();
}
