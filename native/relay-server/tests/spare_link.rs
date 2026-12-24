#![allow(clippy::unwrap_used, reason = "a test panics to fail")]
//! The spare's own link and leaving the pair (#1202): which addresses the link answers on, what the spare says it has no port for,
//! and what each side keeps when the pairing is ended on the spare.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use proptest::prelude::*;
use relay_auth::{Auth, Cost};
use relay_server::netinfo::Port;
use relay_server::spare::files::{missing_ports, unmatched, Nic};
use relay_server::spare::port::{open, route, Keeping, EVERYWHERE, FIRST, LONGEST, QUIET};
use relay_server::spare::rules::{Role, LOST, TAKEOVER};
use relay_server::spare::serial::{missing, wired, Wired};
use relay_server::spare::state::{self, Beat, Peer, Saved};
use relay_server::spare::Spare;
use serde_json::{json, Value};

const HERE: &str = "127.0.0.1";
const LAN: &str = "10.0.0.5";

struct Dir(PathBuf);

/// Where this process's Relay keeps its state. Leaving a pair moves the database at `RELAY_DATABASE` away, and without these that is
/// the one of the Relay installed on this computer, so every folder a test makes sets them first.
fn state_root() -> &'static std::path::Path {
    static ROOT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    ROOT.get_or_init(|| {
        let root = std::env::temp_dir().join(format!("relay-link-root-{}-{:x}", std::process::id(), rand::random::<u32>()));
        std::fs::create_dir_all(&root).unwrap();
        std::env::set_var("RELAY_HOME", &root);
        std::env::set_var("RELAY_CONFIG", root.join("config.json"));
        std::env::set_var("RELAY_DATABASE", root.join("relay.db"));
        std::env::set_var("RELAY_CERT_DIR", root.join("certs"));
        std::env::set_var("RELAY_KEY_STORE", "file");
        root
    })
}

impl Dir {
    fn new(tag: &str) -> Self {
        state_root();
        let dir = std::env::temp_dir().join(format!("relay-link-{tag}-{}-{:x}", std::process::id(), rand::random::<u32>()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn port(id: &str, ip: &str, up: bool) -> Port {
    Port {
        id: id.to_owned(),
        name: id.trim_start_matches("name:").to_owned(),
        friendly_name: String::new(),
        mac: None,
        ipv4: vec![format!("{ip}/24")],
        default_route: false,
        up: Some(up),
        virtual_: false,
        vpn: false,
        loopback: false,
        link_local_only: false,
    }
}

#[test]
fn the_link_keeps_to_a_chosen_port_only_while_it_works() {
    let network = json!({"routes": {"spare": "name:en1"}});
    let other = || port("name:en0", "192.168.1.5", true);
    assert_eq!(route(&network, &[other(), port("name:en1", LAN, true)]).as_deref(), Some(LAN));
    assert_eq!(route(&network, &[other(), port("name:en1", LAN, false)]), None, "a port that is down");
    assert_eq!(route(&network, &[other()]), None, "a port that is gone");
    assert_eq!(route(&json!({}), &[other()]), None, "no port chosen");
    // A file edited by hand cannot make the link depend on one port.
    let strict = json!({"routes": {"spare": "name:en1"}, "policy": {"spare": "strict"}});
    assert_eq!(route(&strict, &[other()]), None);
}

#[test]
fn a_link_that_goes_quiet_is_open_everywhere_until_it_is_steady_again() {
    let (mut keeping, start) = (Keeping::default(), Instant::now());
    let mut at = |silent: Duration, secs: u64| keeping.hosts(Some(LAN), silent, start + Duration::from_secs(secs));
    let (narrow, wide) = (vec![LAN.to_owned(), HERE.to_owned()], vec![EVERYWHERE.to_owned()]);
    let first = FIRST.as_secs();
    assert_eq!(at(Duration::ZERO, 0), narrow);
    assert_eq!(at(QUIET, first), wide, "before either computer decides anything");
    assert_eq!(at(Duration::ZERO, first + 1), wide);
    assert_eq!(at(Duration::ZERO, 2 * first - 1), wide);
    assert_eq!(at(Duration::ZERO, 2 * first), narrow);
    // The port failed again at once, so it is left alone for twice as long.
    assert_eq!(at(QUIET, 2 * first + 5), wide);
    assert_eq!(at(Duration::ZERO, 4 * first + 4), wide);
    assert_eq!(at(Duration::ZERO, 4 * first + 5), narrow);
    // It held for a while this time, so the wait starts over.
    assert_eq!(at(QUIET, 9 * first), wide);
    assert_eq!(at(Duration::ZERO, 10 * first), narrow);
    // Exactly that long is long enough.
    assert_eq!(at(QUIET, 11 * first), wide);
    assert_eq!(at(Duration::ZERO, 12 * first), narrow);
}

#[test]
fn a_link_with_no_port_of_its_own_is_always_open_everywhere() {
    let (mut keeping, now) = (Keeping::default(), Instant::now());
    assert_eq!(keeping.hosts(None, Duration::ZERO, now), [EVERYWHERE]);
    assert_eq!(keeping.hosts(Some(HERE), Duration::ZERO, now), [HERE], "each address once");
}

proptest! {
    /// Whatever the network does, a computer that hears nothing answers on every port before the other one could give it up,
    /// and one that hears the other goes back to its port in the end.
    #[test]
    fn a_silent_link_is_never_kept_to_one_port(looks in proptest::collection::vec((0u64..8, 1u64..400), 1..80)) {
        let (mut keeping, mut now) = (Keeping::default(), Instant::now());
        for (silent, later) in looks {
            now += Duration::from_secs(later);
            let silent = Duration::from_secs(silent);
            let hosts = keeping.hosts(Some(LAN), silent, now);
            if silent >= LOST {
                prop_assert_eq!(hosts, vec![EVERYWHERE.to_owned()]);
            }
        }
        prop_assert_eq!(keeping.hosts(Some(LAN), Duration::ZERO, now + LONGEST), vec![LAN.to_owned(), HERE.to_owned()]);
    }
}

#[test]
fn a_link_moves_to_another_port_when_its_own_is_taken() {
    let hosts = [HERE.to_owned()];
    let (held, first) = open(&hosts, 0).unwrap();
    assert_eq!(held[0].local_addr().unwrap().port(), first);
    let (_other, second) = open(&hosts, first).unwrap();
    assert_ne!(first, second);
    drop(held);
    assert_eq!(open(&hosts, first).unwrap().1, first, "its own again once that is free");
    assert!(open(&[], 0).is_err());
}

#[test]
fn a_chosen_port_with_no_match_here_is_named_as_the_operator_knows_it() {
    let nic = |id: &str, name: &str| Nic { id: id.into(), name: name.into(), ipv4: Vec::new() };
    let config = json!({"network": {
        "routes": {"crew": "name:en0", "viewers": "name:en5", "discovery": "name:en6", "connections": "name:en7", "translation": Value::Null},
        "known_ports": {"name:en5": {"friendly_name": "Dante"}, "name:en7": {"friendly_name": "", "name": "USB LAN"}},
    }});
    let mine = [nic("name:en0", "en0")];
    assert_eq!(missing_ports(&config, &mine).into_iter().collect::<Vec<_>>(), ["name:en5", "name:en6", "name:en7"]);
    assert_eq!(unmatched(&config, &[nic("name:en6", "Ethernet 6")], &mine), ["Dante", "Ethernet 6", "USB LAN"]);
    assert_eq!(unmatched(&config, &[], &mine), ["Dante", "en6", "USB LAN"]);
    assert!(unmatched(&json!({}), &[], &mine).is_empty());
}

#[tokio::test]
async fn a_serial_port_the_spare_does_not_have_is_named_with_its_connection() {
    let dir = Dir::new("serial");
    let db = dir.0.join("relay.db");
    assert!(wired(&db).await.is_empty(), "no database yet");
    let auth = Auth::open(&db, Cost::fast()).await.unwrap();
    let rows = [
        ("Lift", "serial", json!({"link": {"kind": "serial", "device": "/dev/tty.usb1"}})),
        ("Boiler", "modbus", json!({"link": {"kind": "serial", "device": "COM4"}})),
        ("Matrix", "serial", json!({"link": {"kind": "tcp", "host": "10.0.0.9", "port": 23}})),
    ];
    for (name, kind, settings) in rows {
        let add = "insert into connections (name, kind, traffic, settings, created_at, updated_at) values (?, ?, ?, ?, ?, ?)";
        sqlx::query(add).bind(name).bind(kind).bind("connections").bind(settings.to_string()).bind("").bind("").execute(auth.pool()).await.unwrap();
    }
    let found = wired(&db).await;
    let one = |name: &str, device: &str| Wired { name: name.into(), device: device.into() };
    assert_eq!(found, [one("Boiler", "COM4"), one("Lift", "/dev/tty.usb1")], "one behind a network serial server needs no port here");
    assert_eq!(missing(&found, &["COM4".to_owned()]), ["There is no serial port /dev/tty.usb1 on this computer, so \"Lift\" would not connect."]);
}

/// A pair as `spare.json` keeps it, seen from a computer in `role`.
fn pair(role: Role, fresh: bool) -> Saved {
    let mut me = state::standby("a".repeat(32));
    (me.role, me.fresh, me.ready, me.term) = (role, fresh, true, 3);
    let mut said = state::standby("b".repeat(32));
    said.term = 3;
    let peer = Peer { said, name: "Main".into(), addresses: vec!["192.0.2.1".into()], link: Vec::new(), port: 0, dns: Vec::new(), nics: Vec::new() };
    Saved::new(me, String::new(), 0, false, peer)
}

#[test]
fn a_pair_made_before_this_version_goes_on() {
    let dir = Dir::new("old");
    let mut old = serde_json::to_value(pair(Role::Standby, false)).unwrap();
    old.as_object_mut().unwrap().remove("left");
    old["peer"].as_object_mut().unwrap().remove("link");
    std::fs::write(dir.0.join(state::FILE), old.to_string()).unwrap();
    let read = state::load(&dir.0).unwrap().unwrap();
    assert!(!read.left && read.peer.link.is_empty());
    let beat: Beat = serde_json::from_value(json!({"said": old["me"]})).unwrap();
    assert!(!beat.left && beat.link.is_empty());
    let beat: Beat = serde_json::from_value(json!({"said": old["me"], "link": ["10.0.0.5", "::1", "evil.example"]})).unwrap();
    assert_eq!(beat.cleaned().link, ["10.0.0.5"]);
}

fn opened(dir: &Dir) -> Arc<Spare> {
    Spare::open(Arc::new(relay_config::Settings::new(&dir.0.join("config.json"))), "1.0.0", "Spare").unwrap()
}

#[tokio::test]
async fn only_a_spare_that_holds_nothing_of_its_own_can_leave() {
    let dir = Dir::new("leave");
    std::fs::write(dir.0.join("config.json"), "{}").unwrap();
    assert_eq!(opened(&dir).leave_stopped().await, Err("This computer is not a spare."));
    for (role, fresh, why) in [(Role::Active, true, "was in charge when Relay last ran"), (Role::Standby, true, "may hold the newest changes")] {
        state::store(&dir.0, Some(&pair(role, fresh))).unwrap();
        let refused = opened(&dir).leave_stopped().await.unwrap_err();
        assert!(refused.contains(why), "{refused}");
        assert!(!state::load(&dir.0).unwrap().unwrap().forget, "nothing is changed");
    }

    // A running Relay holds the link's port, and would write its own state over this.
    let running = std::net::TcpListener::bind((HERE, 0)).unwrap();
    let mut saved = pair(Role::Standby, false);
    saved.port = running.local_addr().unwrap().port();
    state::store(&dir.0, Some(&saved)).unwrap();
    assert_eq!(opened(&dir).leave_stopped().await, Err("Relay is running on this computer. Stop it first."));
    assert!(!state::load(&dir.0).unwrap().unwrap().forget);
    drop(running);

    let db = state_root().join("relay.db");
    assert_eq!(std::env::var_os("RELAY_DATABASE").as_deref(), Some(db.as_os_str()), "never the installed Relay's");
    std::fs::write(&db, "a copy").unwrap();
    let said = opened(&dir).leave_stopped().await.unwrap();
    assert!(said.contains("remove the spare on its Spare server page too"), "the other one did not hear it: {said}");
    // The next start is that of a new install, with the copy kept aside.
    let next = opened(&dir);
    assert!(!next.is_paired() && state::load(&dir.0).unwrap().is_none() && !db.exists());
    let kept = std::fs::read_dir(dir.0.join("backups")).unwrap().flatten().any(|d| d.path().join("relay.db").exists());
    assert!(kept, "the copy is in the backups");
}

#[tokio::test]
async fn a_spare_says_why_it_does_not_take_over_from_a_silent_main() {
    let open_as = |tag: &str, role: Role, ready: bool| {
        let dir = Dir::new(tag);
        std::fs::write(dir.0.join("config.json"), "{}").unwrap();
        let mut saved = pair(role, false);
        saved.me.ready = ready;
        // A spare that cannot open the pair's secret is not ready, whatever the file says.
        let settings = relay_config::Settings::new(&dir.0.join("config.json"));
        saved.secret = settings.secretbox().seal("a secret", state::PURPOSE).unwrap();
        state::store(&dir.0, Some(&saved)).unwrap();
        (opened(&dir), dir)
    };
    let (cut_off, _a) = open_as("alone-cut-off", Role::Standby, true);
    let (no_copy, _b) = open_as("alone-no-copy", Role::Standby, false);
    let (active, _c) = open_as("alone-active", Role::Active, true);
    assert_eq!((cut_off.alone(), no_copy.alone()), (None, None), "a normal takeover comes first");
    let later = Instant::now() + TAKEOVER + LOST;
    let said = cut_off.alone_at(later).unwrap();
    assert!(said.starts_with("The main computer, Main, does not answer.") && said.contains("reaches nothing else on the network"), "{said}");
    let said = no_copy.alone_at(later).unwrap();
    assert!(said.contains("does not have a whole copy"), "{said}");
    assert_eq!(active.alone_at(later), None, "the one in charge has no main computer");
}

#[tokio::test]
async fn a_helper_is_told_every_address_of_the_two() {
    let dir = Dir::new("answers");
    std::fs::write(dir.0.join("config.json"), json!({"spare": {"address": "192.0.2.9"}}).to_string()).unwrap();
    assert!(opened(&dir).answers_at(443).is_empty(), "no spare");
    let mut saved = pair(Role::Active, true);
    state::store(&dir.0, Some(&saved)).unwrap();
    assert_eq!(opened(&dir).answers_at(8443), ["192.0.2.1:8443", "192.0.2.9:8443"]);
    assert!(opened(&dir).answers_at(0).is_empty(), "the panel is not open yet");
    saved.same_computer = true;
    state::store(&dir.0, Some(&saved)).unwrap();
    assert!(opened(&dir).answers_at(8443).is_empty(), "the two differ in their ports");
}
