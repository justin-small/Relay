#![allow(clippy::unwrap_used, reason = "a test panics to fail")]
//! What a spare takes from the main Relay, and what it makes of it (#1136): which files, which settings fit this computer, which
//! versions fit each other, and what the two may be told.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use proptest::prelude::*;
use relay_server::netinfo::{shared_first, Port};
use relay_server::spare::files::{self, differences, fit, match_ports, place, wanted, Entry, Here, Manifest, Nic, Sums};
use relay_server::spare::routes::read_settings;
use relay_server::spare::state::Beat;
use relay_server::spare::{can_read, link, witness};
use relay_server::tls;
use serde_json::{json, Value};

struct Dir(PathBuf);

impl Dir {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("relay-spare-{tag}-{}-{:x}", std::process::id(), rand::random::<u32>()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn write(&self, rel: &str, text: &str) {
        let path = self.0.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_path_from_the_other_computer_stays_in_the_folder() {
    for ok in ["config.json", "blocklist.txt", "signage/media/a b.mp4", "certs/admin.crt", "signage/come.mp4", "crew/lpta.png", "com10.txt", "signage/logs/x"] {
        assert!(wanted(ok), "{ok}");
    }
    let bad = [
        "", "/etc/passwd", "../x", "a/../../x", "a//b", "a/", ".hidden", "a/.b", "C:/x", "a\\b", "a:b", "con", "a/NUL.txt", "lpt1", "COM9.log", "a.", "a ", "a\0b", "a\nb",
        "relay.db", "relay.db-wal", "Relay.DB", "relay.db.bad", "secret.key", "spare.json", "recordings/x.wav", "Backups/x", "x.tmp", "a/b.LOCK", "a/b.part",
    ];
    for bad in bad {
        assert!(!wanted(bad), "{bad:?}");
    }
    assert!(!wanted(&"a/".repeat(20)) && !wanted(&"a".repeat(600)));
    assert!(wanted(&format!("{}a", "a/".repeat(15))) && !wanted(&format!("{}a", "a/".repeat(16))));
    assert!(wanted(&"a".repeat(512)) && !wanted(&"a".repeat(513)));
}

#[cfg(unix)]
#[test]
fn a_link_in_the_folder_is_neither_listed_nor_written_through() {
    let (dir, outside) = (Dir::new("link"), Dir::new("outside"));
    std::os::unix::fs::symlink(&outside.0, dir.0.join("signage")).unwrap();
    outside.write("x", "secret");
    assert_eq!(place(&dir.0, "signage/x"), None);
    assert_eq!(Sums::default().list(&dir.0).unwrap(), Manifest::new());
}

#[test]
fn the_list_has_what_is_there_and_follows_a_change() {
    let dir = Dir::new("list");
    for (rel, text) in [("config.json", "{}"), ("signage/a.png", "one"), ("logs/x", "no"), ("relay.db", "no"), (".spare-tmp/in", "no")] {
        dir.write(rel, text);
    }
    let mut sums = Sums::default();
    let first = sums.list(&dir.0).unwrap();
    assert_eq!(first.keys().collect::<Vec<_>>(), ["config.json", "signage/a.png"]);
    assert_eq!(first["config.json"], Entry { size: 2, sha256: "44136fa355b3678a1146ad16f7e8649e94fb4fc21fe77e8310c060f61caaff8a".into() });
    dir.write("signage/a.png", "changed");
    let second = sums.list(&dir.0).unwrap();
    assert_ne!(first["signage/a.png"], second["signage/a.png"]);
    assert_eq!(first["config.json"], second["config.json"]);
    assert!(Sums::default().list(&dir.0.join("gone")).is_err(), "half a list must not remove anything");
    assert_eq!(place(&dir.0, "signage/a.png"), Some(dir.0.join("signage/a.png")));
}

#[test]
fn a_file_is_read_again_only_when_its_size_or_time_changed() {
    let dir = Dir::new("sums");
    let at = |secs: u64| std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000 + secs);
    let write = |text: &str, secs: u64| {
        dir.write("a", text);
        std::fs::File::options().write(true).open(dir.0.join("a")).unwrap().set_modified(at(secs)).unwrap();
    };
    let mut sums = Sums::default();
    let mut sum = |text: &str, secs: u64| {
        write(text, secs);
        sums.list(&dir.0).unwrap()["a"].sha256.clone()
    };
    let first = sum("one", 0);
    assert_eq!(sum("two", 0), first, "same size and time: not read");
    let second = sum("two", 1);
    assert_ne!(second, first);
    assert_ne!(sum("three", 1), second);
}

#[cfg(unix)]
#[test]
fn a_file_that_cannot_be_read_fails_the_list() {
    use std::os::unix::fs::PermissionsExt;
    let dir = Dir::new("locked");
    dir.write("a", "x");
    std::fs::set_permissions(dir.0.join("a"), std::fs::Permissions::from_mode(0o000)).unwrap();
    // An administrator can read it anyway.
    if std::fs::File::open(dir.0.join("a")).is_err() {
        assert!(Sums::default().list(&dir.0).is_err());
    }
}

fn entry(n: u8) -> Entry {
    Entry { size: u64::from(n), sha256: format!("{n:064}") }
}

#[test]
fn only_what_differs_is_fetched_and_the_settings_are_never_removed() {
    let have = Manifest::from([("a".into(), entry(1)), ("b".into(), entry(1)), ("old".into(), entry(1)), ("config.json".into(), entry(9))]);
    let mut want = Manifest::from([("a".into(), entry(1)), ("b".into(), entry(2)), ("new".into(), entry(1)), ("config.json".into(), entry(3)), ("../x".into(), entry(1))]);
    let names = |v: &[&str]| v.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    assert_eq!(differences(&have, &want, ""), (names(&["b", "config.json", "new"]), names(&["old"])));
    // The settings are changed on the way in, so they are compared with what came last.
    assert_eq!(differences(&have, &want, &entry(3).sha256).0, names(&["b", "new"]));
    want.remove("config.json");
    assert_eq!(differences(&have, &want, "").1, names(&["old"]));
}

fn nic(id: &str, name: &str, ipv4: &[&str]) -> Nic {
    Nic { id: id.into(), name: name.into(), ipv4: ipv4.iter().map(|s| (*s).to_owned()).collect() }
}

#[test]
fn settings_are_made_to_fit_this_computer() {
    let theirs = [nic("mac:aa", "en0", &["192.168.1.20/24"]), nic("mac:bb", "en7", &["10.0.0.2/8"]), nic("mac:cc", "en9", &[]), nic("name:tailscale0", "tailscale0", &[])];
    let mine = [nic("mac:11", "en5", &["10.9.0.3/8"]), nic("mac:22", "en1", &["192.168.1.21/24"]), nic("mac:33", "en9", &[]), nic("name:tailscale0", "tailscale0", &[])];
    let ports = match_ports(&theirs, &mine);
    assert_eq!(ports, BTreeMap::from([("mac:aa".into(), "mac:22".into()), ("mac:bb".into(), "mac:11".into()), ("mac:cc".into(), "mac:33".into())]));

    let config = json!({
        "port": 80, "admin_port": 443, "host": "192.168.1.20", "church": "mac:aa",
        "spare": {"address": "192.168.1.10", "devices": [["Focusrite", "Scarlett"], ["only one"]]},
        "network": {"routes": {"osc": {"key": "mac:aa"}, "dante": "mac:bb"}, "names": {"mac:aa": "House"}},
        "audio_bus": {"lanes": [{"device": "Focusrite", "name": "Focusrite"}, {"device": "Built-in", "source": relay_audio::bus::SOUND_CARD}, {"device": "Stage", "source": "ndi"}], "outputs": []},
    });
    let own = json!({"port": 8080, "admin_port": 8443, "host": "0.0.0.0", "church": "old"});
    let here = Here { ports, sound: vec!["Scarlett".into()], same_computer: false };
    let fitted = fit(config.clone(), &own, &here);
    assert_eq!((&fitted["port"], &fitted["admin_port"], &fitted["host"]), (&json!(80), &json!(443), &json!("0.0.0.0")));
    assert_eq!(fitted["church"], "mac:aa", "only the network settings name a port");
    assert_eq!(fitted["network"], json!({"routes": {"osc": {"key": "mac:22"}, "dante": "mac:11"}, "names": {"mac:22": "House"}}));
    assert_eq!(fitted["audio_bus"]["lanes"][0]["device"], "Scarlett");
    assert_eq!(fitted["spare"], config["spare"], "the pairs go back unchanged");
    assert_eq!(files::devices_used(&config), ["Focusrite", "Built-in"]);
    // The pair works from either side.
    let back = Here { sound: vec!["Focusrite".into()], ..Here::default() };
    assert_eq!(fit(fitted, &own, &back)["audio_bus"]["lanes"][0]["device"], "Focusrite");

    // With both devices here, or neither, there is nothing to choose; and one computer cannot give two Relays one port.
    let both = Here { sound: vec!["Scarlett".into(), "Focusrite".into()], same_computer: true, ..Here::default() };
    let fitted = fit(config.clone(), &own, &both);
    assert_eq!((&fitted["port"], &fitted["admin_port"]), (&json!(8080), &json!(8443)));
    assert_eq!((&fitted["audio_bus"], &fitted["network"]), (&config["audio_bus"], &config["network"]));
    assert_eq!(fit(config, &json!({}), &Here::default()).get("host"), None, "the other one's own address is not taken over");
}

#[test]
fn an_older_relay_does_not_go_on_with_a_newer_ones_data() {
    for (mine, theirs, ok) in [
        ("2.1.0", "2.1.0", true),
        ("2.1.1", "2.1.0", true),
        ("v2.10.0", "2.9.9", true),
        ("2.1.0", "2.1.1", false),
        ("2.9.9", "2.10.0", false),
        ("dev", "dev", true),
        ("dev", "2.1.0", false),
        ("2.1", "2.0.0", false),
        ("2.1.0-rc1", "2.1.0", false),
    ] {
        assert_eq!(can_read(mine, theirs), ok, "{mine} reads {theirs}");
    }
}

#[test]
fn the_settings_say_what_is_wrong_and_leave_out_what_was_not_sent() {
    let read = |v: Value| read_settings(&v).map(Value::Object);
    assert_eq!(read(json!({})), Ok(json!({})));
    assert_eq!(read(json!({"address": " 192.168.1.10 "})), Ok(json!({"address": "192.168.1.10"})));
    assert_eq!(read(json!({"address": ""})), Ok(json!({"address": ""})));
    assert_eq!(
        read(json!({"witnesses": ["192.168.1.1", "", " 192.168.1.5:80 "], "devices": [[" A ", "B"]]})),
        Ok(json!({"witnesses": ["192.168.1.1", "192.168.1.5:80"], "devices": [["A", "B"]]}))
    );
    for bad in [json!({"address": "relay.local"}), json!({"address": "127.0.0.1"}), json!({"witnesses": ["router"]}), json!({"witnesses": vec!["10.0.0.1"; 5]}), json!({"devices": [["A", ""]]}), json!({"devices": vec![["A", "B"]; 33]})] {
        assert!(read_settings(&bad).is_err(), "{bad}");
    }
    assert!(read_settings(&json!({"witnesses": vec!["10.0.0.1"; 4], "devices": vec![["A", "B"]; 32]})).is_ok());
    assert_eq!(witness::read("192.168.1.1:99999"), None);
}

#[test]
fn the_shared_address_comes_first_with_the_network_of_its_port() {
    let port = |name: &str, ipv4: &[&str]| Port {
        id: format!("name:{name}"),
        name: name.into(),
        friendly_name: name.into(),
        mac: None,
        ipv4: ipv4.iter().map(|s| (*s).to_owned()).collect(),
        default_route: false,
        up: Some(true),
        virtual_: false,
        link_local_only: false,
        loopback: false,
        vpn: false,
    };
    let mut ports = [port("en0", &["10.0.0.9/8", "192.168.1.20/24", "192.168.1.10/32"]), port("en1", &["192.168.1.30/24"])];
    let other = ports[1].clone();
    shared_first(&mut ports, "192.168.1.10".parse().unwrap());
    assert_eq!(ports[0].ipv4, ["192.168.1.10/24", "10.0.0.9/8", "192.168.1.20/24"]);
    assert_eq!(ports[1], other);
    let mut alone = [port("en0", &["192.168.1.10/32"])];
    shared_first(&mut alone, "192.168.1.10".parse().unwrap());
    assert_eq!(alone[0].ipv4, ["192.168.1.10/32"]);
}

/// A listener with a panel key of its own, and that key's pin.
async fn served(dir: &Path) -> (std::net::SocketAddr, String) {
    let made = rcgen::generate_simple_self_signed(vec!["relay.test".to_owned()]).unwrap();
    tls::adopt(dir, &made.key_pair.serialize_pem(), &made.cert.pem()).unwrap();
    let (pin, config) = tls::on_disk(dir).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at = listener.local_addr().unwrap();
    let routes = axum::Router::new().route("/beat", axum::routing::get(|h: axum::http::HeaderMap| async move { axum::Json(json!({"given": h["authorization"].to_str().unwrap()})) }));
    tokio::spawn(link::serve(listener, config, routes));
    (at, pin)
}

#[tokio::test]
async fn the_link_says_its_secret_only_to_the_paired_key() {
    let (dir, other) = (Dir::new("key"), Dir::new("other"));
    let ((at, pin), (stranger, _)) = (served(&dir.0).await, served(&other.0).await);
    let within = std::time::Duration::from_secs(5);
    let client = link::Client::new(link::Trust::Key(pin), "s3cret").unwrap();
    assert_eq!(client.json(at, hyper::Method::GET, "/beat", None, within).await, Ok(json!({"given": "Bearer s3cret"})));
    assert_eq!(client.json(stranger, hyper::Method::GET, "/beat", None, within).await, Err(link::Failed::Stranger));
    assert!(matches!(client.json(at, hyper::Method::GET, "/other", None, within).await, Err(link::Failed::Refused(404, _))));
}

#[test]
fn a_key_that_does_not_fit_its_certificate_is_not_taken_over() {
    let dir = Dir::new("mixed");
    let make = || rcgen::generate_simple_self_signed(vec!["relay.test".to_owned()]).unwrap();
    assert!(tls::adopt(&dir.0, &make().key_pair.serialize_pem(), &make().cert.pem()).is_err());
    assert!(tls::adopt(&dir.0, "nonsense", &make().cert.pem()).is_err());
}

proptest! {
    /// Whatever the other computer lists, a place for it is inside the folder.
    #[test]
    fn a_place_is_always_inside(rel in "\\PC{0,40}|([a-z.]{0,4}[/\\\\]?){0,8}") {
        let root = Path::new("/nowhere/relay");
        if let Some(at) = place(root, &rel) {
            prop_assert!(at.starts_with(root) && at != root);
            prop_assert!(at.components().all(|c| c.as_os_str() != ".."));
            prop_assert_eq!(at, root.join(&rel));
        }
    }

    /// After fetching and removing what `differences` says, nothing differs any more.
    #[test]
    fn a_copy_leaves_no_difference(have in prop::collection::btree_map("[a-e]", 0..3u8, 0..5), want in prop::collection::btree_map("[a-e]", 0..3u8, 0..5)) {
        let list = |m: BTreeMap<String, u8>| m.into_iter().map(|(k, v)| (k, entry(v))).collect::<Manifest>();
        let (mut have, want) = (list(have), list(want));
        let (fetch, gone) = differences(&have, &want, "");
        for path in fetch {
            have.insert(path.clone(), want[&path].clone());
        }
        for path in gone {
            have.remove(&path);
        }
        prop_assert_eq!(have, want);
    }

    /// A beat is small and plain after it is cleaned, whatever was sent.
    #[test]
    fn a_beat_is_bounded(name in "\\PC{0,300}|[\\x00-\\x20a]{0,80}", many in 0..200usize) {
        let said = json!({"id": "x", "role": "standby", "term": 1});
        let ports: BTreeMap<String, u16> = (0..many).map(|n| (format!("p{n}"), 1)).collect();
        let beat: Beat = serde_json::from_value(json!({"said": said, "name": name, "problems": vec![name.as_str(); many], "listeners": ports, "addresses": vec!["10.0.0.1"; many], "dns": ["ok.local", "a b", ""]})).unwrap();
        let b = beat.cleaned();
        prop_assert!(b.name.chars().count() <= 60 && !b.name.chars().any(char::is_control));
        prop_assert!(b.problems.len() <= 16 && b.listeners.len() <= 64 && b.addresses.len() <= 16);
        prop_assert_eq!(b.dns, ["ok.local"]);
    }
}
