#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! Song key out: the key parser, the bytes on the wire, and a followed plan reaching real UDP sockets as OSC and as an
//! rtpMIDI session.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use relay_core::caps::{DriveResult, LinkTrack, PlanLink, PLAN_LINK};
use relay_core::testkit::{call, Gate, Store};
use relay_core::{Host, Module, SettingsStore, Shutdown};
use relay_module_song_key::midiport::{Out, Ports};
use relay_module_song_key::rtp::Timing;
use relay_module_song_key::wire::{self, Session};
use relay_module_song_key::{key, settings, SongKey};
use serde_json::{json, Value};
use tokio::net::UdpSocket;

#[test]
fn reads_the_keys_people_type_and_nothing_else() {
    let pc = |t: &str| key::parse(t).map(|k| (k.name, k.pc));
    for (typed, name, n) in [("G", "G", 7), ("c#", "C#", 1), ("Db", "Db", 1), ("Bbm", "Bbm", 10), ("F# major", "F#", 6), ("Gmaj", "G", 7), ("A minor", "Am", 9), ("Cb", "Cb", 11), ("B#", "B#", 0), ("E♭", "Eb", 3)] {
        assert_eq!(pc(typed), Some((name.to_owned(), n)), "{typed}");
    }
    for typed in ["", "G/B", "H", "Gsus", "G or A", "Key of G", "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"] {
        assert_eq!(pc(typed), None, "{typed}");
    }
}

quickcheck::quickcheck! {
    fn any_text_reads_as_a_pitch_class_or_nothing(t: String) -> bool {
        key::parse(&t).is_none_or(|k| k.pc < 12 && key::parse(&k.name) == Some(k))
    }
    fn any_packet_is_read_without_panicking(data: Vec<u8>) -> bool {
        let _ = wire::session(&data);
        true
    }
}

#[test]
fn the_bytes_on_the_wire() {
    let g = key::parse("G").unwrap();
    assert_eq!(wire::osc_key(&g), b"/key\0\0\0\0,si\0G\0\0\0\0\0\0\x07");
    assert_eq!(wire::osc_pc(&g), b"/key/pc\0,i\0\0\0\0\0\x07");
    assert_eq!(wire::midi(2, Some(20), 7), vec![vec![0xC1, 7], vec![0xB1, 20, 7]]);
    assert_eq!(wire::midi(1, None, 7), vec![vec![0xC0, 7]]);
    assert_eq!(wire::rtp(1, 2, 3, &wire::midi(1, Some(20), 7)), [0x80, 0x61, 0, 1, 0, 0, 0, 2, 0, 0, 0, 3, 6, 0xC0, 7, 0, 0xB0, 20, 7]);
    assert_eq!(wire::session(&wire::clock(9, 1, [1, 2, 3])), Some(Session::Clock { count: 1, times: [1, 2, 3] }));
}

#[test]
fn cleans_settings() {
    let s = settings::clean(&json!({"osc_host": "bad host", "osc_port": 0, "channel": 40, "cc": 200, "rtp_port": 65535}));
    assert_eq!((s["osc_host"].clone(), s["osc_port"].clone(), s["channel"].clone(), s["cc"].clone(), s["rtp_port"].clone()), (json!(""), json!(9000), json!(1), Value::Null, json!(5004)));
    assert_eq!(settings::clean(&s), s);
}

/// A MIDI port that keeps what it is sent.
#[derive(Default)]
struct Desk(Arc<Mutex<Vec<Vec<u8>>>>);

struct Cable(Arc<Mutex<Vec<Vec<u8>>>>);

impl Out for Cable {
    fn send(&mut self, message: &[u8]) -> bool {
        self.0.lock().unwrap().push(message.to_vec());
        true
    }
}

impl Ports for Desk {
    fn names(&self) -> Vec<String> {
        vec!["Desk".to_owned()]
    }
    fn open(&self, _name: &str) -> Option<Box<dyn Out>> {
        Some(Box::new(Cable(Arc::clone(&self.0))))
    }
}

async fn read(socket: &UdpSocket) -> (Vec<u8>, std::net::SocketAddr) {
    let mut buf = [0u8; 512];
    let (n, from) = tokio::time::timeout(Duration::from_secs(5), socket.recv_from(&mut buf)).await.expect("a packet").unwrap();
    (buf[..n].to_vec(), from)
}

/// Two neighbouring ports for a peer.
async fn pair() -> (UdpSocket, UdpSocket, u16) {
    loop {
        let control = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let port = control.local_addr().unwrap().port();
        if let Ok(data) = UdpSocket::bind(("127.0.0.1", port.wrapping_add(1))).await {
            return (control, data, port);
        }
    }
}

/// Accept the invitation on one port of the session.
async fn accept(socket: &UdpSocket) {
    let (invite, from) = read(socket).await;
    assert_eq!(&invite[..4], b"\xff\xffIN");
    let token = u32::from_be_bytes(invite[8..12].try_into().unwrap());
    socket.send_to(&wire::invite(*b"OK", token, 1, "Desk"), from).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_song_going_live_sends_its_key_once_on_every_output() {
    let osc = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let (control, data, rtp_port) = pair().await;
    let store = Arc::new(Store::default());
    store.replace("song_key", &json!({"osc_host": "127.0.0.1", "osc_port": osc.local_addr().unwrap().port(), "rtp_host": "127.0.0.1", "rtp_port": rtp_port, "midi_port": "Desk"})).unwrap();
    let host = Host::new(Shutdown::new()).with_store(Arc::clone(&store) as _);
    let live = Arc::new(Mutex::new("1".to_owned()));
    let theirs = Arc::clone(&live);
    let late = Arc::new(Mutex::new(Vec::<Value>::new()));
    let added = Arc::clone(&late);
    let tracks = move || {
        let mut items = vec![json!({"id": "1", "type": "header", "title": "Welcome"}), json!({"id": "2", "type": "song", "title": "Amazing Grace", "key": "G"}), json!({"id": "3", "type": "song", "title": "How Great", "key": "Bb"})];
        items.extend(added.lock().unwrap().iter().cloned());
        vec![LinkTrack {
            service_type: "100".to_owned(),
            items,
            live: Some(json!({"current": {"item": theirs.lock().unwrap().clone()}})),
            ..LinkTrack::default()
        }]
    };
    host.provide("planning_center", PLAN_LINK, Arc::new(PlanLink { connected: Box::new(|| true), tracks: Box::new(tracks), drive: Box::new(|_, _, _, _| Box::pin(async { DriveResult::default() })) }));
    let desk = Desk::default();
    let sent = Arc::clone(&desk.0);
    let timing = Timing { invite: Duration::from_secs(2), sync: Duration::from_millis(200), lost: Duration::from_secs(5) };
    let module = SongKey::with(Arc::new(desk), Duration::from_millis(20), timing);
    module.attach(&host);
    module.start(host.clone(), json!({})).await.unwrap();

    accept(&control).await;
    accept(&data).await;
    // The first clock sync shows the link is up before a song moves.
    let (sync, from) = read(&data).await;
    assert!(matches!(wire::session(&sync), Some(Session::Clock { count: 0, .. })));
    data.send_to(&wire::clock(1, 1, [1, 2, 0]), from).await.unwrap();

    "2".clone_into(&mut live.lock().unwrap());
    assert_eq!(read(&osc).await.0, wire::osc_key(&key::parse("G").unwrap()));
    assert_eq!(read(&osc).await.0, wire::osc_pc(&key::parse("G").unwrap()));
    let midi = loop {
        let (p, _) = read(&data).await;
        if wire::session(&p).is_none() {
            break p;
        }
    };
    assert_eq!(&midi[12..], [2, 0xC0, 7]);

    // ProPresenter naming the song already sent sends nothing more; naming the next one does, and LIVE catching up does not repeat it.
    host.announce("presentation.up", "Amazing Grace");
    host.announce("presentation.up", "How Great");
    assert_eq!(read(&osc).await.0, wire::osc_key(&key::parse("Bb").unwrap()));
    read(&osc).await;
    "3".clone_into(&mut live.lock().unwrap());
    let mut buf = [0u8; 64];
    assert!(tokio::time::timeout(Duration::from_millis(200), osc.recv_from(&mut buf)).await.is_err(), "the same song is not sent twice");
    assert_eq!(*sent.lock().unwrap(), vec![vec![0xC0, 7], vec![0xC0, 10]]);
    // LIVE naming a song the plan does not have yet is kept until the plan brings it.
    "9".clone_into(&mut live.lock().unwrap());
    assert!(tokio::time::timeout(Duration::from_millis(200), osc.recv_from(&mut buf)).await.is_err(), "nothing to send yet");
    late.lock().unwrap().push(json!({"id": "9", "type": "song", "title": "New One", "key": "D"}));
    assert_eq!(read(&osc).await.0, wire::osc_key(&key::parse("D").unwrap()));
    module.stop().await;
}

/// Accept every invitation that comes, old ones included. A key arriving meanwhile is a failure.
async fn rejoin(socket: &UdpSocket) {
    let mut buf = [0u8; 512];
    loop {
        let (n, from) = socket.recv_from(&mut buf).await.unwrap();
        if buf.starts_with(b"\xff\xffIN") {
            let token = u32::from_be_bytes(buf[8..12].try_into().unwrap());
            socket.send_to(&wire::invite(*b"OK", token, 1, "Desk"), from).await.unwrap();
        }
        assert!(buf.starts_with(b"\xff\xffIN") || wire::session(&buf[..n]).is_some(), "coming back sends no key by itself");
    }
}

/// The admin page's view, or the answer to a send.
async fn ask(module: &SongKey, method: &str, uri: &str) -> Value {
    let (status, text) = call(module.routes(), method, uri, &json!({})).await.unwrap();
    assert_eq!(status, 200, "{text}");
    serde_json::from_str(&text).unwrap()
}

/// Look at the page until `seen` says so.
async fn shows(module: &SongKey, seen: impl Fn(&Value) -> bool) -> Value {
    let mut every = tokio::time::interval(Duration::from_millis(10));
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            every.tick().await;
            let page = ask(module, "GET", "/api/admin/song-key").await;
            if seen(&page) {
                return page;
            }
        }
    })
    .await
    .expect("the page shows it")
}

/// The rtpMIDI link drops during a key change (#1228): the page says the key was missed, coming back sends nothing by itself, and
/// Send key sends the current one once.
#[tokio::test(flavor = "multi_thread")]
async fn a_key_missed_while_rtpmidi_was_down_goes_only_when_it_is_sent_by_hand() {
    let (control, data, rtp_port) = pair().await;
    let store = Arc::new(Store::default());
    store.put("song_key", json!({"rtp_host": "127.0.0.1", "rtp_port": rtp_port, "planning_center": false}));
    let host = Host::new(Shutdown::new()).with_store(store as _);
    let gate = Arc::new(Gate::default());
    gate.holds_everything();
    host.set_authorizer(gate);
    let tracks = || vec![LinkTrack { service_type: "100".to_owned(), items: vec![json!({"id": "2", "type": "song", "title": "Amazing Grace", "key": "G"})], ..LinkTrack::default() }];
    host.provide("planning_center", PLAN_LINK, Arc::new(PlanLink { connected: Box::new(|| true), tracks: Box::new(tracks), drive: Box::new(|_, _, _, _| Box::pin(async { DriveResult::default() })) }));
    let timing = Timing { invite: Duration::from_millis(500), sync: Duration::from_millis(200), lost: Duration::from_secs(60) };
    let module = SongKey::with(Arc::new(Desk::default()), Duration::from_millis(20), timing);
    module.attach(&host);
    module.start(host.clone(), json!({})).await.unwrap();
    accept(&control).await;
    accept(&data).await;
    shows(&module, |p| p["rtp"] == "up").await;

    let (_, relay) = read(&data).await;
    data.send_to(&wire::invite(*b"BY", 0, 1, "Desk"), relay).await.unwrap();
    shows(&module, |p| p["rtp"] == "waiting").await;
    host.announce("presentation.up", "Amazing Grace");
    let page = shows(&module, |p| p["last"].is_object()).await;
    assert_eq!((&page["last"]["key"], &page["last"]["missed"]), (&json!("G"), &json!(["rtpMIDI is down"])));

    // The desk comes back: it answers each invitation until one session is whole.
    tokio::select! {
        () = rejoin(&control) => {}
        () = rejoin(&data) => {}
        _ = shows(&module, |p| p["rtp"] == "up") => {}
    }

    let page = ask(&module, "POST", "/api/admin/song-key/send").await;
    assert_eq!((&page["last"]["key"], &page["last"]["missed"]), (&json!("G"), &json!([])));
    let midi = loop {
        let (p, _) = read(&data).await;
        if wire::session(&p).is_none() {
            break p;
        }
    };
    assert_eq!(midi[2..4], [0, 1], "the first message of the new session: nothing went before it");
    assert_eq!(&midi[12..], [2, 0xC0, 7]);
    module.stop().await;
}

#[test]
fn a_peer_refusing_or_leaving_is_read_and_a_long_command_list_is_cut_at_fifteen_bytes() {
    let packet = |name: &[u8]| [&[0xff, 0xff][..], name, &[0, 0, 0, 2, 0, 0, 0, 9, 0, 0, 0, 1]].concat();
    assert_eq!(wire::session(&packet(b"NO")), Some(Session::Refused { token: 9 }));
    assert_eq!(wire::session(&packet(b"BY")), Some(Session::Bye));
    // Four of 3 bytes and the delta times between them are exactly 15, so they fit and the fifth is left out.
    let many = vec![vec![0xB0, 1, 2]; 5];
    let sent = wire::rtp(1, 2, 3, &many);
    assert_eq!((sent[12], sent.len()), (15, 28));
}

/// TEST-24 (PRES-27): two songs go up in quick succession and the first one's plan lookup is the slow one. The desk must
/// end on the second song's key. The first lookup is held until the second has had its chance to overtake it, so a
/// listener that handled each announcement on its own task would send Bb and then G.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_slow_lookup_cannot_send_the_song_before_last_after_the_last_one() {
    let osc = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let store = Arc::new(Store::default());
    store.put("song_key", json!({"osc_host": "127.0.0.1", "osc_port": osc.local_addr().unwrap().port(), "planning_center": false}));
    let host = Host::new(Shutdown::new()).with_store(Arc::clone(&store) as _);
    let (entered, was_entered) = std::sync::mpsc::channel();
    let (release, released) = std::sync::mpsc::channel::<()>();
    let held = Mutex::new(Some(released));
    let tracks = move || {
        let first = held.lock().unwrap().take();
        if let Some(released) = first {
            let _ = entered.send(());
            // Bounded, so a failing run ends.
            let _ = released.recv_timeout(Duration::from_secs(5));
        }
        let items = vec![json!({"id": "2", "type": "song", "title": "Amazing Grace", "key": "G"}), json!({"id": "3", "type": "song", "title": "How Great", "key": "Bb"})];
        vec![LinkTrack { service_type: "100".to_owned(), items, ..LinkTrack::default() }]
    };
    host.provide("planning_center", PLAN_LINK, Arc::new(PlanLink { connected: Box::new(|| true), tracks: Box::new(tracks), drive: Box::new(|_, _, _, _| Box::pin(async { DriveResult::default() })) }));
    let second = Duration::from_secs(1);
    let module = SongKey::with(Arc::new(Desk::default()), Duration::from_millis(20), Timing { invite: second, sync: second, lost: second });
    module.attach(&host);
    module.start(host.clone(), json!({})).await.unwrap();

    host.announce("presentation.up", "Amazing Grace");
    tokio::task::spawn_blocking(move || was_entered.recv_timeout(Duration::from_secs(5))).await.unwrap().expect("the first song is being looked up");
    host.announce("presentation.up", "How Great");
    let mut buf = [0u8; 64];
    let mut sent = Vec::new();
    if let Ok(got) = tokio::time::timeout(Duration::from_millis(500), osc.recv_from(&mut buf)).await {
        sent.push(buf[..got.unwrap().0].to_vec());
    }
    release.send(()).unwrap();
    while sent.len() < 4 {
        sent.push(read(&osc).await.0);
    }
    let g = key::parse("G").unwrap();
    let bb = key::parse("Bb").unwrap();
    assert_eq!(sent, [wire::osc_key(&g), wire::osc_pc(&g), wire::osc_key(&bb), wire::osc_pc(&bb)]);
    module.stop().await;
}
