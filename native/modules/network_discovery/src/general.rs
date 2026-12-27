//! Devices found on most networks that no module works with, so the list can still say what they are.

use relay_core::finds::{Clue, Setup, Sign};

const fn sign(id: &'static str, what: &'static str, clues: &'static [(Clue, u8)]) -> Sign {
    Sign { id, what, probes: &[], clues, setup: Setup::Listed(""), fields: &[] }
}

const fn computer(id: &'static str, what: &'static str, clues: &'static [(Clue, u8)]) -> Sign {
    Sign { id, what, probes: &[], clues, setup: Setup::Computer, fields: &[] }
}

use Clue::{Announces, AnnouncesWord, Gateway, Hostname, Maker, Port, Snmp, SnmpId, Web};

pub const SIGNS: &[Sign] = &[
    sign("relay", "Another Relay", &[(Announces("_relay-captions._tcp"), 95)]),
    sign(
        "printer",
        "Printer",
        &[(Announces("_ipp._tcp"), 88), (Announces("_ipps._tcp"), 88), (Announces("_printer._tcp"), 85), (Announces("_pdl-datastream._tcp"), 88), (Snmp("printer"), 75), (Snmp("laserjet"), 85), (Snmp("jetdirect"), 90), (Port(631), 25), (Port(515), 55)],
    ),
    sign("apple_tv", "Apple TV", &[(AnnouncesWord("_airplay._tcp", "appletv"), 95), (Announces("_appletv-v2._tcp"), 80), (Hostname("apple-tv"), 80)]),
    sign("homepod", "HomePod", &[(AnnouncesWord("_airplay._tcp", "audioaccessory"), 95), (Hostname("homepod"), 80)]),
    sign("iphone", "iPhone or iPad", &[(Announces("_apple-mobdev2._tcp"), 80), (Hostname("iphone"), 85), (Hostname("ipad"), 85)]),
    computer(
        "mac",
        "Mac",
        &[(AnnouncesWord("_airplay._tcp", "macbook"), 92), (AnnouncesWord("_airplay._tcp", "macmini"), 92), (AnnouncesWord("_airplay._tcp", "imac"), 92), (AnnouncesWord("_airplay._tcp", "macpro"), 92), (AnnouncesWord("_airplay._tcp", "mac1"), 85), (Hostname("macbook"), 85), (Hostname("mac-mini"), 85), (Hostname("imac"), 80), (Hostname("mac-studio"), 85), (Announces("_rfb._tcp"), 45), (Announces("_afpovertcp._tcp"), 45), (Port(5900), 20), (Port(548), 35)],
    ),
    computer("windows", "Windows computer", &[(Port(3389), 70), (Port(135), 65), (Port(445), 30), (Hostname("desktop-"), 60), (Hostname("laptop-"), 60), (Snmp("windows"), 85)]),
    sign("chromecast", "Chromecast or Google speaker", &[(Announces("_googlecast._tcp"), 85), (Port(8009), 45)]),
    sign("android_tv", "Android TV", &[(Announces("_androidtvremote2._tcp"), 90)]),
    sign("sonos", "Sonos speaker", &[(Announces("_sonos._tcp"), 95), (Maker("Sonos"), 92), (Port(1400), 35)]),
    sign("roku", "Roku", &[(Maker("Roku"), 88), (Port(8060), 45), (AnnouncesWord("_airplay._tcp", "roku"), 85)]),
    sign("smart_tv", "Smart TV", &[(Announces("_viziocast._tcp"), 90), (AnnouncesWord("_airplay._tcp", "samsung"), 85), (AnnouncesWord("_airplay._tcp", "vizio"), 85), (Hostname("samsung"), 50), (Hostname("bravia"), 80)]),
    sign("nas", "Network storage", &[(Maker("Synology"), 88), (Maker("QNAP"), 85), (Web("synology"), 85), (Web("qnap"), 80), (Snmp("diskstation"), 85), (Announces("_adisk._tcp"), 35)]),
    computer("pi", "Raspberry Pi", &[(Maker("Raspberry Pi"), 85), (Hostname("raspberrypi"), 85)]),
    sign("esp", "Smart home or caption panel", &[(Maker("Espressif"), 65), (Announces("_esphomelib._tcp"), 88), (Announces("_hap._tcp"), 35)]),
    sign("ma", "grandMA lighting desk", &[(Maker("MA Lighting"), 88), (Web("grandma"), 80)]),
    sign("qsys", "Q-SYS audio processor", &[(Maker("QSC"), 80), (Web("q-sys"), 85)]),
    sign("crestron", "Crestron control system", &[(Maker("Crestron"), 85), (Web("crestron"), 80)]),
    sign("projector", "Projector or display", &[(Port(4352), 75), (Web("projector"), 75), (Maker("Panasonic"), 45), (Hostname("projector"), 70)]),
    sign("meraki", "Cisco Meraki network device", &[(Maker("Cisco Meraki"), 88)]),
    sign("router", "Router", &[(Gateway, 80), (Web("router"), 40), (Snmp("router"), 50)]),
    sign("switch", "Network switch", &[(Snmp("switch"), 82), (SnmpId("1.3.6.1.4.1.9"), 60), (SnmpId("1.3.6.1.4.1.4526"), 70), (Web("switch"), 45), (Maker("NETGEAR"), 50)]),
    sign("personal", "Phone, tablet or laptop", &[(Maker(crate::makers::PRIVATE), 55)]),
    computer("linux", "Linux computer or server", &[(Snmp("linux"), 55), (Port(22), 35), (Announces("_ssh._tcp"), 20)]),
];
