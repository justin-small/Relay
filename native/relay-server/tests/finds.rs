#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, reason = "a test panics to fail")]
//! Find devices with every module's own signs: what each device in a made-up church is taken for, and that what is added is
//! what the module then has. The replies are written from each product's protocol, not recorded from the product.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, OnceLock};

use quickcheck::quickcheck;
use relay_core::finds::{mentions, settings_to_add_to, Facts, Field, Found, Known, Service, Setup, Way};
use relay_core::guess::{self, Heard, Match};
use relay_core::testkit::{call, Gate, Store};
use relay_core::{Host, Shutdown};
use relay_server::{look, mdnsscan};
use serde_json::{json, Value};

/// A test address (RFC 5737): nothing answers there.
const IP: &str = "192.0.2.10";

fn known() -> &'static [Known] {
    static KNOWN: OnceLock<Vec<Known>> = OnceLock::new();
    KNOWN.get_or_init(|| {
        let all = relay_server::modules::all();
        all.iter().map(|m| Known { module: m.manifest().id, name: m.manifest().name, enabled: false, signs: m.signs() }).filter(|k| !k.signs.is_empty()).collect()
    })
}

enum Said {
    Port(u16, Vec<u8>),
    Snmp(&'static str),
}

struct Case {
    what: &'static str,
    facts: Facts,
    said: Vec<Said>,
    /// The module and its sign.
    is: (&'static str, &'static str),
}

/// Every module reads every reply that comes from a port it asks, as in a real search.
fn heard(said: &[Said]) -> Vec<Heard> {
    let mut out = Vec::new();
    for k in known() {
        for s in k.signs {
            for p in s.probes {
                let port = match p.way {
                    Way::Tcp(n) | Way::Udp(n) | Way::Group(n, _) | Way::Same(n) => n,
                    Way::Snmp(_) => 0,
                };
                out.extend(said.iter().filter_map(|r| match r {
                    Said::Port(n, bytes) if *n == port => (p.reads)(bytes),
                    Said::Snmp(text) if port == 0 => (p.reads)(text.as_bytes()),
                    _ => None,
                }.map(|answer| Heard { module: k.module, sign: s.id, answer })));
            }
        }
    }
    out
}

fn best(c: &Case) -> Option<Match> {
    guess::matches(&c.facts, &heard(&c.said), known()).into_iter().next()
}

/// Whose signs are for devices no module works with; written as an empty module below.
const GENERAL: &str = "network_discovery";
/// The makers of the addresses below, as the search reads them.
const MAKERS: [(&str, &str); 14] = [
    ("7c:2e:0d", "Blackmagic Design"),
    ("ac:44:f2", "Yamaha"),
    ("00:0e:dd", "Shure"),
    ("ac:cc:8e", "Axis"),
    ("74:ac:b9", "Ubiquiti"),
    ("00:c0:b7", "APC"),
    ("00:1d:c1", "Audinate"),
    ("d", "Private address"),
    ("00:0e:58", "Sonos"),
    ("00:11:32", "Synology"),
    ("e4:5f:01", "Raspberry Pi"),
    ("00:60:74", "QSC"),
    ("00:1b:d3", "Panasonic"),
    ("b8:27:eb", ""),
];

struct About(Case);

impl About {
    fn new(what: &'static str, module: &'static str, sign: &'static str) -> Self {
        let module = if module.is_empty() { GENERAL } else { module };
        Self(Case { what, facts: Facts { ip: IP.to_owned(), ..Facts::default() }, said: Vec::new(), is: (module, sign) })
    }
    fn mac(mut self, mac: &str) -> Self {
        mac.clone_into(&mut self.0.facts.mac);
        MAKERS.iter().find(|(start, _)| mac.starts_with(start)).map_or("", |(_, maker)| maker).clone_into(&mut self.0.facts.maker);
        self
    }
    fn host(mut self, name: &str) -> Self {
        name.clone_into(&mut self.0.facts.hostname);
        self
    }
    fn open(mut self, ports: &[u16]) -> Self {
        self.0.facts.ports.extend(ports);
        self
    }
    fn web(mut self, words: &str) -> Self {
        words.clone_into(&mut self.0.facts.web);
        self
    }
    fn announces(mut self, kind: &str, name: &str, port: u16, text: &[(&str, &str)]) -> Self {
        let text = text.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect();
        self.0.facts.services.push(Service { kind: kind.to_owned(), name: name.to_owned(), port, text, ..Service::default() });
        self
    }
    fn snmp(mut self, descr: &str, id: &str) -> Self {
        (self.0.facts.snmp_descr, self.0.facts.snmp_id) = (descr.to_owned(), id.to_owned());
        self
    }
    fn says(mut self, port: u16, bytes: impl Into<Vec<u8>>) -> Self {
        self.0.said.push(Said::Port(port, bytes.into()));
        self
    }
    fn model(mut self, text: &'static str) -> Self {
        self.0.said.push(Said::Snmp(text));
        self
    }
}

fn osc(texts: &[&str]) -> Vec<u8> {
    let mut out = Vec::new();
    for t in texts {
        out.extend(t.as_bytes());
        out.extend(vec![0; 4 - t.len() % 4]);
    }
    out
}

fn ubiquiti(items: &[(u8, &str)]) -> Vec<u8> {
    let body: Vec<u8> = items.iter().flat_map(|(kind, v)| [&[*kind, 0, u8::try_from(v.len()).unwrap()], v.as_bytes()].concat()).collect();
    [&[1, 0, 0, u8::try_from(body.len()).unwrap()], body.as_slice()].concat()
}

fn art_poll_reply() -> Vec<u8> {
    let mut b = vec![0; 239];
    b[..8].copy_from_slice(b"Art-Net\0");
    b[8..10].copy_from_slice(&[0x00, 0x21]);
    b[10..14].copy_from_slice(&[192, 0, 2, 10]);
    b[14..16].copy_from_slice(&[0x36, 0x19]);
    b[26..30].copy_from_slice(b"Wash");
    b[44..54].copy_from_slice(b"Stage node");
    b[173] = 1;
    b[174] = 0x80;
    b
}

fn page(status: &str, extra: &str, body: &str) -> String {
    format!("HTTP/1.1 {status}\r\n{extra}\r\n{body}")
}

const OBS: &str = r#"{"op":0,"d":{"obsWebSocketVersion":"5.5.2","rpcVersion":1,"authentication":{"challenge":"a","salt":"b"}}}"#;
const ONVIF: &str = r#"<?xml version="1.0"?><s:Envelope xmlns:s="http://www.w3.org/2003/05/soap-envelope"><s:Body><d:ProbeMatches xmlns:d="http://schemas.xmlsoap.org/ws/2005/04/discovery"><d:ProbeMatch><d:Types>dn:NetworkVideoTransmitter</d:Types><d:Scopes>onvif://www.onvif.org/type/ptz onvif://www.onvif.org/hardware/PT20X onvif://www.onvif.org/name/Balcony%20cam</d:Scopes><d:XAddrs>http://169.254.4.4/onvif/device_service http://192.0.2.10:8080/onvif/device_service</d:XAddrs></d:ProbeMatch></d:ProbeMatches></s:Body></s:Envelope>"#;

fn obs() -> Vec<u8> {
    [page("101 Switching Protocols", "Upgrade: websocket\r\n", "").into_bytes(), vec![0x81, 126, 0, u8::try_from(OBS.len()).unwrap()], OBS.as_bytes().to_vec()].concat()
}

fn corpus() -> Vec<Case> {
    let hub = "PROTOCOL PREAMBLE:\r\nVersion: 2.8\r\n\r\nVIDEOHUB DEVICE:\r\nDevice present: true\r\nModel name: Smart Videohub 20 x 20\r\nFriendly name: Booth router\r\n\r\n";
    // A new session: flags 2, 20 bytes long, session 0x1337.
    let hello = [0x10, 0x14, 0x13, 0x37, 0, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0];
    let all = vec![
        About::new("ATEM Constellation, with the router inside it", "blackmagic", "atem").mac("7c:2e:0d:00:00:01").announces("_blackmagic._tcp", "ATEM 2 M-E", 9910, &[("class", "AtemSwitcher")]).open(&[9990]).says(9910, hello)
            .says(9990, hub.replace("Smart Videohub 20 x 20", "ATEM 2 M/E Constellation HD")),
        About::new("ATEM that did not answer", "blackmagic", "atem").mac("7c:2e:0d:00:00:02").host("atem-mini"),
        About::new("HyperDeck", "blackmagic", "hyperdeck").mac("7c:2e:0d:00:00:03").open(&[9993]).says(9993, "500 connection info:\r\nprotocol version: 1.11\r\nmodel: HyperDeck Studio HD Plus\r\n\r\n"),
        About::new("Videohub", "blackmagic", "videohub").mac("7c:2e:0d:00:00:04").open(&[9990]).says(9990, hub),
        About::new("Blackmagic converter", "blackmagic", "other").mac("7c:2e:0d:00:00:05"),
        About::new("X32", "audio_mixers", "x32").says(10023, osc(&["/xinfo", ",ssss", IP, "FOH", "X32", "4.06"])),
        About::new("M32", "audio_mixers", "x32").says(10023, osc(&["/xinfo", ",ssss", IP, "FOH", "M32R", "4.06"])),
        About::new("WING", "audio_mixers", "wing").says(2222, "WING,192.0.2.10,FOH,ngc-full,00000,3.0.5"),
        About::new("Yamaha CL5 with Dante", "audio_mixers", "yamaha").mac("ac:44:f2:00:00:01").announces("_netaudio-arc._udp", "CL5", 4440, &[]).open(&[49280]).says(49280, "OK devinfo productname \"CL5\"\n"),
        About::new("Allen & Heath SQ", "audio_mixers", "allen_heath").open(&[51325]),
        About::new("Shure ULXD4Q", "wireless_mics", "receiver").mac("00:0e:dd:00:00:01").open(&[2202]).says(2202, "< REP DEVICE_ID {Rack 1} >< REP MODEL {ULXD4Q-G50} >"),
        About::new("Shure receiver that knows no MODEL", "wireless_mics", "receiver").mac("00:0e:dd:00:00:02").open(&[2202]).says(2202, "< REP DEVICE_ID Rack2 >< REP ERR >"),
        About::new("Shure ceiling microphone", "wireless_mics", "other").mac("00:0e:dd:00:00:03").open(&[2202]).says(2202, "< REP DEVICE_ID {Lobby} >< REP MODEL {MXA920-S} >"),
        About::new("ONVIF camera", "cameras", "onvif").open(&[554, 80]).says(3702, ONVIF),
        About::new("Axis camera with ONVIF off", "cameras", "onvif").mac("ac:cc:8e:00:00:01").open(&[554]),
        About::new("PTZ camera known by its page", "cameras", "onvif").open(&[554, 80]).web("PTZOptics"),
        About::new("Windows computer with OBS", "obs", "obs").host("DESKTOP-4F2K").open(&[135, 445, 4455]).says(4455, obs()),
        About::new("Mac with ProPresenter", "propresenter", "propresenter").host("mac-studio").announces("_proapiv1ws._tcp", "Slides", 50001, &[]).open(&[50001, 5900])
            .says(50001, page("200 OK", "", r#"{"name":"Slides","platform":"mac","host_description":"ProPresenter 21.1","api_version":"v1"}"#)),
        About::new("UniFi console", "unifi", "console").mac("74:ac:b9:00:00:01").web("UniFi OS").says(10001, ubiquiti(&[(0x0b, "Gateway"), (0x0c, "UDMPROSE")])),
        About::new("UniFi access point", "unifi", "gear").mac("74:ac:b9:00:00:02").says(10001, ubiquiti(&[(0x0b, "Foyer"), (0x15, "U6-LR")])),
        About::new("UniFi switch that did not answer", "unifi", "gear").mac("74:ac:b9:00:00:03"),
        About::new("APC UPS", "ups", "ups").mac("00:c0:b7:00:00:01").snmp("APC Web/SNMP Management Card", "1.3.6.1.4.1.318.1.3.27").model("Smart-UPS 1500"),
        About::new("Tally Arbiter", "tally_arbiter", "tally_arbiter").host("raspberrypi").mac("b8:27:eb:00:00:01").open(&[4455, 22]).says(4455, page("200 OK", "", "<html><title>Tally Arbiter</title>")),
        About::new("Companion", "button_surface", "companion").open(&[8000]).says(8000, page("200 OK", "", "<title>Bitfocus Companion</title>")),
        About::new("QLC+", "lighting", "qlcplus").open(&[9999]).says(9999, page("200 OK", "", "<title>Q Light Controller+</title>")),
        About::new("Windows computer with TheLightingController", "lighting", "thelightingcontroller").host("DESKTOP-9QQ1").open(&[135, 445, 7348]),
        About::new("Art-Net node", "dmx", "node").says(6454, art_poll_reply()),
        About::new("Dante stage box", "dante", "device").mac("00:1d:c1:00:00:01").announces("_netaudio-arc._udp", "Rio", 4440, &[]),
        About::new("Computer that sends NDI", "ndi", "source").host("DESKTOP-77AB").open(&[135, 445]).announces("_ndi._tcp", "DESKTOP-77AB (Cam)", 5961, &[]),
        About::new("Printer that runs CUPS", "", "printer").open(&[631, 515, 80]).web("CUPS 2.4").announces("_ipp._tcp", "Office", 631, &[("ty", "HP LaserJet")]).snmp("HP ETHERNET MULTI-ENVIRONMENT", "1.3.6.1.4.1.11.2.3.9.1"),
        About::new("Apple TV", "", "apple_tv").announces("_airplay._tcp", "Lobby TV", 7000, &[("model", "AppleTV14,1")]).mac("d2:00:00:00:00:01"),
        About::new("iPhone", "", "iphone").host("Sams-iPhone").mac("d2:00:00:00:00:02"),
        About::new("Mac", "", "mac").host("Office-Mac-mini").announces("_airplay._tcp", "Office", 7000, &[("model", "Macmini9,1")]).open(&[5900, 445]),
        About::new("Windows computer", "", "windows").host("DESKTOP-1A2B").open(&[135, 445]),
        About::new("Sonos", "", "sonos").mac("00:0e:58:00:00:01").announces("_sonos._tcp", "Kitchen", 1400, &[]).open(&[1400]),
        About::new("Chromecast", "", "chromecast").announces("_googlecast._tcp", "TV", 8009, &[]).open(&[8009, 8443]),
        About::new("Synology", "", "nas").mac("00:11:32:00:00:01").open(&[80, 445, 548, 22]).web("nginx Synology NAS"),
        About::new("Raspberry Pi", "", "pi").mac("e4:5f:01:00:00:01").open(&[22]),
        About::new("Network switch over SNMP", "", "switch").snmp("GS728TP 24-Port Smart Managed Pro Switch", "1.3.6.1.4.1.4526.100.4.20").open(&[80]),
        About::new("Q-SYS core", "", "qsys").mac("00:60:74:00:00:01").web("Q-SYS Core Manager"),
        About::new("Projector", "", "projector").open(&[4352, 80]).mac("00:1b:d3:00:00:01"),
        About::new("Phone with a private address", "", "personal").mac("da:00:00:00:00:03"),
    ];
    all.into_iter().map(|a| a.0).collect()
}

/// The share taken for what it is, in percent, and the ones that were not.
fn right(cases: &[Case]) -> (usize, Vec<String>) {
    let wrong: Vec<String> = cases
        .iter()
        .filter_map(|c| {
            let got = best(c).map(|m| (m.module, m.sign.id, m.sure));
            (got.map(|g| (g.0, g.1)) != Some(c.is)).then(|| format!("{}: {got:?}", c.what))
        })
        .collect();
    ((cases.len() - wrong.len()) * 100 / cases.len(), wrong)
}

#[test]
fn nine_devices_in_ten_are_taken_for_what_they_are() {
    let (share, wrong) = right(&corpus());
    println!("{share}% right; wrong: {wrong:#?}");
    assert!(share >= 90, "{share}%: {wrong:#?}");
}

/// A device that answers no module's question is only guessed at, and must not be called sure when the guess is wrong.
#[test]
fn a_wrong_guess_is_never_called_sure() {
    let mut cases = corpus();
    for c in &mut cases {
        c.said.clear();
    }
    let (share, wrong) = right(&cases);
    println!("{share}% right without answers; wrong: {wrong:#?}");
    for c in &cases {
        let Some(m) = best(c) else { continue };
        // Another true thing about the same device: a mixer is also a Dante device.
        let also = guess::matches(&c.facts, &heard(&corpus().into_iter().find(|w| w.what == c.what).unwrap().said), known());
        if (m.module, m.sign.id) != c.is && !also.iter().any(|a| (a.module, a.sign.id) == (m.module, m.sign.id)) {
            assert_ne!(guess::level(m.sure), "sure", "{}: {} {}", c.what, m.sign.what, m.sure);
        }
    }
}

#[test]
fn a_device_nothing_is_known_about_is_not_guessed_at() {
    assert!(best(&About::new("Silent", "", "").mac("00:00:01:00:00:01").0).is_none());
}

#[test]
fn signs_are_told_apart_and_never_ask_a_printer_port() {
    for k in known() {
        let ids: BTreeSet<&str> = k.signs.iter().map(|s| s.id).collect();
        assert_eq!(ids.len(), k.signs.len(), "{}", k.module);
        for p in k.signs.iter().flat_map(|s| s.probes) {
            if let Way::Tcp(n) | Way::Udp(n) | Way::Group(n, _) | Way::Same(n) = p.way {
                assert!(!relay_core::finds::NEVER.contains(&n), "{}", k.module);
            }
        }
    }
}

/// What the operator would fill in. The UPS community string is one for all of them, so it is left as it is.
fn filled(fields: &[Field]) -> BTreeMap<String, String> {
    fields.iter().filter(|f| f.id != "community").map(|f| (f.id.to_owned(), f.choices.first().map_or("secret-1", |(v, _)| v).to_owned())).collect()
}

/// Nothing that was there `before` is gone or different, but for the keys in `may`.
fn lost(before: &Value, after: &Value, may: &[&str], at: &str) {
    match (before, after) {
        (Value::Object(b), Value::Object(_)) => b.iter().filter(|(k, _)| !may.contains(&k.as_str())).for_each(|(k, v)| lost(v, &after[k], may, &format!("{at}.{k}"))),
        // Inside a list every key counts: those devices were there already.
        (Value::Array(b), Value::Array(_)) => b.iter().enumerate().for_each(|(i, v)| lost(v, &after[i], &[], &format!("{at}[{i}]"))),
        // OBS keeps its passwords as one text holding an object.
        (Value::String(b), Value::String(a)) if a.starts_with('{') => lost(&serde_json::from_str(b).unwrap_or(json!({})), &serde_json::from_str(a).unwrap(), &[], at),
        // What was empty may be filled in: the first computer becomes the main one.
        _ => assert!(before == after || before == "", "{at}: {before} became {after}"),
    }
}

/// Each module's own route takes what its `adopt` asks for, and what was there before stays.
#[tokio::test]
async fn an_added_device_is_in_the_modules_settings() {
    let mut tried = BTreeSet::new();
    for c in corpus() {
        let Some(k) = known().iter().find(|k| k.module == c.is.0) else { continue };
        let sign = k.signs.iter().find(|s| s.id == c.is.1).unwrap();
        // Adding an ONVIF camera signs in to the camera, which is not there: its request is checked below.
        if sign.setup != Setup::Add || k.module == "cameras" || !tried.insert((k.module, sign.id)) {
            continue;
        }
        let module = relay_server::modules::all().into_iter().find(|m| m.manifest().id == k.module).unwrap();
        let store = Arc::new(Store::default());
        let gate = Arc::new(Gate::default());
        gate.holds_everything();
        let host = Host::new(Shutdown::new()).with_store(Arc::clone(&store) as _);
        host.set_authorizer(gate as _);
        let key = module.manifest().settings_key;
        let mut saved = module.clean(&module.defaults());
        for secret in module.secret_settings() {
            if saved[*secret].is_string() {
                saved[*secret] = json!("kept-secret");
            }
        }
        match k.module {
            "button_surface" => saved["buttons"] = json!([{"id": "b1", "label": "Doors", "colour": "", "type": "webhook", "url": "http://192.0.2.9/doors"}]),
            "tally_arbiter" => saved["pins"] = json!([{"n": 1, "device": "x1", "name": "Wide"}]),
            _ => {}
        }
        store.put(key, module.clean(&saved));
        module.attach(&host);
        let router = module.routes();
        // One of a kind: a second is refused with a sentence, not put in the first one's place.
        let single = ["unifi", "tally_arbiter", "button_surface"].contains(&k.module);
        let answer = heard(&c.said).into_iter().find(|h| h.module == k.module && h.sign == sign.id).map(|h| h.answer);
        let mut ips: Vec<String> = Vec::new();
        // Saving a console's address asks it for its certificate at once: this computer refuses sooner than a test address does.
        for ip in [if k.module == "unifi" { "127.0.0.1" } else { IP }, "192.0.2.11"] {
            let facts = Facts { ip: ip.to_owned(), ..c.facts.clone() };
            let found = Found { sign: sign.id.to_owned(), facts, answer: answer.clone(), name: format!("Found {}", ips.len() + 1), fields: filled(sign.fields) };
            let before = module.clean(&store.get(key));
            let plan = module.adopt(&settings_to_add_to(module.as_ref(), &before), &found);
            if single && !ips.is_empty() {
                assert!(plan.is_err(), "{}", k.module);
                continue;
            }
            let plan = plan.unwrap_or_else(|e| panic!("{} {}: {e}", k.module, sign.id));
            let (status, body) = call(router.clone(), plan.method, plan.path, &plan.body).await.expect("the route answers");
            assert!(status.is_success(), "{} {}: {status} {body}", k.module, sign.id);
            ips.push(ip.to_owned());
            let after = module.clean(&store.get(key));
            assert!(ips.iter().all(|ip| mentions(&after, std::slice::from_ref(ip))), "{} {}: not all of {ips:?} are in {after}", k.module, sign.id);
            // The one address a module has, and the switch adding turns on, are what adding is for.
            lost(&before, &after, &["host", "port", "api_key", "companion", "enabled"], &format!("{} {}", k.module, sign.id));
        }
    }
    let addable: BTreeSet<_> = known().iter().filter(|k| k.module != "cameras").flat_map(|k| k.signs.iter().filter(|s| s.setup == Setup::Add).map(|s| (k.module, s.id))).collect();
    assert_eq!(tried, addable, "every kind that can be added was");
}

#[test]
fn a_camera_is_added_at_the_address_relay_reached_it_at() {
    let module = relay_server::modules::all().into_iter().find(|m| m.manifest().id == "cameras").unwrap();
    let answer = heard(&[Said::Port(3702, ONVIF.into())]).remove(0).answer;
    assert_eq!((answer.model.as_str(), answer.name.as_str()), ("PT20X", "Balcony cam"));
    let found = |answer| Found { sign: "onvif".to_owned(), facts: Facts { ip: IP.to_owned(), ..Facts::default() }, answer, ..Found::default() };
    assert_eq!(module.adopt(&Value::Null, &found(Some(answer))).unwrap().body["address"], "http://192.0.2.10:8080/onvif/device_service");
    assert_eq!(module.adopt(&Value::Null, &found(None)).unwrap().body["address"], "http://192.0.2.10/onvif/device_service");
}

fn read_all(bytes: &[u8]) {
    for p in known().iter().flat_map(|k| k.signs).flat_map(|s| s.probes) {
        let _ = (p.reads)(bytes);
    }
}

quickcheck! {
    fn any_reply_is_read_without_trouble(bytes: Vec<u8>) -> bool {
        read_all(&bytes);
        true
    }

    /// A real reply cut short and with one byte changed.
    fn a_broken_reply_is_read_without_trouble(which: usize, cut: usize, at: usize, byte: u8) -> bool {
        let said: Vec<Vec<u8>> = corpus().into_iter().flat_map(|c| c.said).filter_map(|s| if let Said::Port(_, b) = s { Some(b) } else { None }).collect();
        let mut bytes = said[which % said.len()].clone();
        bytes.truncate(cut % (bytes.len() + 1));
        let len = bytes.len().max(1);
        if let Some(b) = bytes.get_mut(at % len) {
            *b = byte;
        }
        read_all(&bytes);
        true
    }

    fn any_address_table_is_read(text: String) -> bool {
        look::address_table(&text).len() <= text.lines().count()
    }
}

#[test]
fn the_address_table_of_each_system_is_read() {
    let mac = "? (10.0.0.1) at 0:e:58:1:2:3 on en0 ifscope [ethernet]\n? (10.0.0.9) at (incomplete) on en0 ifscope [ethernet]\n? (224.0.0.251) at 1:0:5e:0:0:fb on en0 ifscope permanent [ethernet]\n";
    let windows = "Interface: 10.0.0.5 --- 0x4\r\n  Internet Address      Physical Address      Type\r\n  10.0.0.1              00-0e-58-01-02-03     dynamic\r\n  10.0.0.255            ff-ff-ff-ff-ff-ff     static\r\n";
    let linux = "IP address       HW type     Flags       HW address            Mask     Device\n10.0.0.1         0x1         0x2         00:0e:58:01:02:03     *        eth0\n10.0.0.9         0x1         0x0         00:00:00:00:00:00     *        eth0\n";
    for table in [mac, windows, linux] {
        let read: Vec<(String, String)> = look::address_table(table).into_iter().map(|n| (n.ip, n.mac)).collect();
        assert_eq!(read, [("10.0.0.1".to_owned(), "00:0e:58:01:02:03".to_owned())], "{table}");
    }
}

#[test]
fn an_announcement_is_put_together_from_its_records() {
    use mdnsscan::{Record, Value as V};
    let r = |name: &str, value| Record { name: name.to_owned(), value };
    let full = "Booth._ndi._tcp.local";
    // The address comes first, as it may.
    let records = [
        r("booth.local", V::Address("10.0.0.7".to_owned())),
        r(full, V::Srv(5961, "Booth.local".to_owned())),
        r(full, V::Txt([("model".to_owned(), "x".to_owned())].into())),
        r("_ndi._tcp.local", V::Ptr(full.to_owned())),
    ];
    let found = look::services(&records, &["_ndi._tcp".to_owned()].into());
    assert_eq!(found, [Service { kind: "_ndi._tcp".into(), name: "Booth".into(), host: "booth.local".into(), port: 5961, ips: vec!["10.0.0.7".into()], text: [("model".to_owned(), "x".to_owned())].into() }]);}
