//! The codecs and pure rules (`test_audio_mixers.py`'s first sections): Allen & Heath addresses and the fader law, the MIDI stream, the SQ, AH-Net frames,
//! the X32 and WING addresses, Yamaha RCP lines, the fader law and strip lists, and the cleaning of settings. No sockets.

use relay_module_audio_mixers::ah::{self, Address, Ah, Midi, MidiParser, Sq, SqValue, Sysex};
use relay_module_audio_mixers::board::strip_list;
use relay_module_audio_mixers::models::{db_to_pos, model, pos_to_db, OFF_DB};
use relay_module_audio_mixers::osc::{self, Arg};
use relay_module_audio_mixers::settings::clean_settings;
use relay_module_audio_mixers::wing_meters::{self, Meters};
use relay_module_audio_mixers::yamaha::{self, Line, Val};
use relay_module_audio_mixers::behringer as bh;
use serde_json::json;

fn m(id: &str) -> &'static relay_module_audio_mixers::models::Model {
    model(id).unwrap_or_else(|| panic!("no model {id}"))
}

#[test]
fn allen_heath_fader_law_and_addresses() {
    assert_eq!(ah::ah_level(0.0), 0x6B);
    assert_eq!(ah::ah_level(10.0), 0x7F);
    assert_eq!(ah::ah_level(-10.0), 0x57);
    assert_eq!(ah::ah_level(-90.0), 0);
    assert_eq!(ah::ah_db(0x57), -10.0);
    assert_eq!(ah::ah_db(0), OFF_DB);
    let av = Ah::new(m("avantis"), 1);
    let at = |k, n| av.address(k, n).unwrap();
    assert_eq!(at("in", 3), Address { channel: 0, number: 2 });
    assert_eq!(at("mix", 2), Address { channel: 2, number: 1 });
    assert_eq!(at("main", 1), Address { channel: 4, number: 0x30 });
    assert_eq!(at("dca", 1), Address { channel: 4, number: 0x36 });
    assert_eq!(av.mute(at("in", 1), true), vec![0x90, 0, 0x7F, 0x90, 0, 0]);
    assert_eq!(av.fader(at("in", 1), 0.0), vec![0xB0, 0x63, 0, 0xB0, 0x62, 0x17, 0xB0, 0x06, 0x6B]);
    assert_eq!(av.scene(130), vec![0xB0, 0, 1, 0xC0, 1]);
    let mut frame = ah::SYSEX.to_vec();
    frame.extend([0, 0x02, 4]);
    frame.extend(b"Pastor\xF7");
    assert!(matches!(av.sysex(&frame), Some(Sysex::Name(k, v)) if k == "in5" && v == "Pastor"));
    let mut frame = ah::SYSEX.to_vec();
    frame.extend([2, 0x05, 0, 4, 0xF7]);
    assert!(matches!(av.sysex(&frame), Some(Sysex::Colour(k, v)) if k == "mix1" && v == "blue"));
    let mut want = ah::SYSEX.to_vec();
    want.extend([0, 0x0D, 0, 2, 1, 0x6B, 0xF7]);
    assert_eq!(av.send(1, 2, Some(0.0)), Some(want));
    let gld = Ah::new(m("gld"), 3);
    assert_eq!(gld.address("in", 1), Some(Address { channel: 2, number: 0x20 }));
    assert_eq!(gld.address("main", 1), None);
    let qu = Ah::new(m("qu16"), 1);
    assert_eq!(qu.ask_name(qu.address("in", 1).unwrap())[..8], ah::SYSEX_QU);
    assert_eq!(qu.address("main", 1), Some(Address { channel: 0, number: 0x67 }));
    assert_eq!(qu.send(1, 1, Some(0.0)), None);
}

/// Channel offsets, numbers and NRPNs as in Allen & Heath's "Avantis TCP/IP Protocol" (V1.10), base channel 12.
#[test]
fn the_avantis_strips_and_assigns() {
    let av = Ah::new(m("avantis"), 12);
    let at = |k, n| av.address(k, n).unwrap();
    for (kind, n, channel, number) in [
        ("in", 64, 11, 0x3F),
        ("grp", 1, 12, 0x00),
        ("sgrp", 20, 12, 0x53),
        ("mix", 40, 13, 0x27),
        ("smix", 1, 13, 0x40),
        ("mtx", 2, 14, 0x01),
        ("smtx", 1, 14, 0x40),
        ("fxs", 12, 15, 0x0B),
        ("sfxs", 1, 15, 0x10),
        ("fxr", 12, 15, 0x2B),
        ("main", 3, 15, 0x32),
        ("dca", 16, 15, 0x45),
        ("mgrp", 8, 15, 0x4D),
    ] {
        assert_eq!(at(kind, n), Address { channel, number }, "{kind}{n}");
        assert_eq!(av.strip_at(channel, number), Some(format!("{kind}{n}").as_str()));
    }
    let a = at("in", 2);
    let nrpn = |parameter, value| vec![0xBB, 0x63, 1, 0xBB, 0x62, parameter, 0xBB, 0x06, value];
    assert_eq!(av.main_assign(a, true), nrpn(0x18, 0x7F));
    assert_eq!(av.main_assign(a, false), nrpn(0x18, 0x3F));
    assert_eq!(av.dca_assign(a, 16, true), nrpn(0x40, 0x4F));
    assert_eq!(av.dca_assign(a, 1, false), nrpn(0x40, 0x00));
    assert_eq!(av.mute_group_assign(a, 8, true), nrpn(0x40, 0x57));
    assert_eq!(av.mute_group_assign(a, 1, false), nrpn(0x40, 0x10));
    let mut want = ah::SYSEX.to_vec();
    want.extend([11, 0x0D, 1, 13, 0x40, 0x6B, 0xF7]);
    assert_eq!(av.send_between(a, at("smix", 1), Some(0.0)), want);
    // Preamps: not in the published document; dlive-midi-tools' bytes, checked against Director.
    assert_eq!(av.preamp_gain(64, 5.0), vec![0xEB, 64, 0]);
    assert_eq!(av.preamp_gain(3, 20.0), vec![0xEB, 3, 0x23]);
    assert_eq!(av.preamp_gain(0, 99.0), vec![0xEB, 0, 0x7F]);
    let switch = |command, value| {
        let mut want = ah::SYSEX.to_vec();
        want.extend([11, command, 3, value, 0xF7]);
        want
    };
    assert_eq!(av.preamp_pad(3, true), switch(0x09, 0x7F));
    assert_eq!(av.preamp_phantom(3, false), switch(0x0C, 0x00));
}

#[test]
fn the_midi_stream() {
    let mut p = MidiParser::new();
    // Running status, the second note cut short.
    assert_eq!(p.feed(&[0x90, 1, 0x7F, 1]), vec![Midi::Note { ch: 0, note: 1, vel: 0x7F }]);
    assert_eq!(p.feed(&[0x00, 0xF0, 0x01]), vec![Midi::Note { ch: 0, note: 1, vel: 0 }]);
    assert_eq!(p.feed(&[0x02, 0xF7, 0xC0, 5]), vec![Midi::Sysex(vec![0xF0, 1, 2, 0xF7]), Midi::Pc { ch: 0, program: 5 }]);
    assert_eq!(p.feed(&[0xB0, 0x63, 0x90, 2, 0x3F]), vec![Midi::Note { ch: 0, note: 2, vel: 0x3F }], "a new status cuts a message short");
    assert_eq!(p.feed(&[0xB1, 0xF8, 0x06, 0x10]), vec![Midi::Cc { ch: 1, ctl: 6, val: 0x10 }], "real-time bytes are skipped");
}

#[test]
fn the_sq() {
    let sq = Sq::new(m("sq5"), 1);
    assert_eq!(ah::sq_level(0.0), ((0x3B5C >> 7) as u8, (0x3B5C & 0x7F) as u8));
    let (c, f) = ah::sq_level(-10.0);
    assert_eq!(ah::sq_db(c, f), -10.0);
    assert_eq!(sq.mute("in", 1, true), vec![0xB0, 0x63, 0, 0xB0, 0x62, 0, 0xB0, 0x06, 0, 0xB0, 0x26, 1]);
    assert_eq!(sq.value(0x00, 0x45 + 1, 0, 1), Some(SqValue::Mute("mix2".into(), true)));
    let (msb, lsb) = ah::param(ah::sq_level_base("in"), 1);
    let (c, f) = ah::sq_level(-5.0);
    assert_eq!(sq.value(msb, lsb, c, f), Some(SqValue::Level("in2".into(), -5.0)));
    let off = ah::SQ_MIXES + 2; // input 2, mix 3
    let (msb, lsb) = ah::param(ah::SQ_SEND_LEVEL, off);
    let (c, f) = ah::sq_level(0.0);
    assert_eq!(sq.value(msb, lsb, c, f), Some(SqValue::Send("in2".into(), 3, None, Some(0.0))));
    assert_eq!(sq.ask_all().len(), 9 * ((48 + 12 + 1 + 8) * 2 + 48 * 12 * 2));
}

#[test]
fn ah_net_frames() {
    assert!(ah::ahnet_hello().starts_with(&[0xE0, 0x00, 0x04, 0x01, 0x03]));
    assert!(ah::ahnet_hello_ok(&[0xE0, 0, 4, 2, 3, 9, 9, 0xE7]));
    let frame = vec![0xF0, 0, 1, 0x20, 0x02, 0x00, 0x28, 0x10, 0x00, 0x00, 0x02, 0x76, 0x00, 0xF7];
    assert_eq!(ah::ahnet_fader(&frame), Some((3, -10.0)));
    let mut name = hex("f00001000a000c00020148");
    name.extend(b"Sunday AM\x00\xf7");
    assert_eq!(ah::ahnet_scene_name(&name).as_deref(), Some("Sunday AM"));
    let session = vec![0xE0, 0, 4, 2, 3, 1, 1, 0xE7];
    let mut buf = session.clone();
    buf.extend(&frame[..5]);
    assert_eq!(ah::ahnet_frames(&mut buf), vec![session], "a session frame, then wait");
    buf.extend(&frame[5..]);
    assert_eq!(ah::ahnet_frames(&mut buf), vec![frame], "the object frame completes");
}

fn hex(s: &str) -> Vec<u8> {
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap_or(0)).collect()
}

#[test]
fn x32_and_wing_addresses() {
    assert_eq!(bh::x32_strip("/ch/03/mix/fader"), Some(("in3".to_owned(), "fader")));
    assert_eq!(bh::x32_strip("/ch/03/config/name"), Some(("in3".to_owned(), "name")));
    assert_eq!(bh::x32_strip("/main/st/mix/on"), Some(("main1".to_owned(), "on")));
    assert_eq!(bh::x32_strip("/dca/2/fader"), Some(("dca2".to_owned(), "fader")));
    assert_eq!(bh::x32_strip("/dca/2/mix/fader"), None, "not a DCA mix");
    assert_eq!(bh::x32_send("/ch/04/mix/02/level"), Some((4, 2, "level")));
    assert_eq!(bh::x32_db(0.75), 0.0);
    assert_eq!(bh::x32_level(-10.0), 0.5);
    let mut blob = 2i32.to_le_bytes().to_vec();
    blob.extend(1.0f32.to_le_bytes());
    blob.extend(0.0f32.to_le_bytes());
    assert_eq!(bh::x32_meters(&blob), Some(vec![Some(0.0), None]));
    assert_eq!(bh::wing_number(&[Arg::from("-10.0"), Arg::Float(0.5), Arg::Float(-10.0)]), Some(-10.0));
    assert_eq!(bh::wing_number(&[Arg::Int(1)]), Some(1.0));
    assert_eq!(bh::wing_number(&[Arg::from("-oo")]), Some(OFF_DB));
    // A real desk answered colour 7 (yellow) as `,sfi "7" 0.35 6`: the text counts from 1, the last number from 0.
    let yellow = [Arg::from("7"), Arg::Float(0.353), Arg::Int(6)];
    assert_eq!(bh::wing_colour_number(&yellow), Some(7.0));
    assert_eq!(bh::wing_colour(bh::wing_colour_number(&yellow)), "yellow");
    assert_eq!(bh::wing_colour(bh::wing_colour_number(&[Arg::from("9"), Arg::Float(0.47), Arg::Int(8)])), "red");
    assert_eq!(bh::wing_colour(bh::wing_colour_number(&[Arg::Int(9)])), "red");
    assert_eq!(bh::wing_colour_value("red"), 9.0);
    assert_eq!(bh::wing_scenes(&[Arg::from("$scenes list [Walk in, Worship ,Sermon]")]), Some(vec!["Walk in".to_owned(), "Worship".to_owned(), "Sermon".to_owned()]));
    assert_eq!(osc::parse(&osc::message("/meters/0", &[Arg::Blob(vec![1, 2, 3])])), vec![("/meters/0".to_owned(), vec![Arg::Blob(vec![1, 2, 3])])]);
}

#[test]
fn wing_meter_messages() {
    let meters = Meters::new(m("wing"));
    // The meter channel, the port, the report's id, forty channels and sixteen buses counted from 0, and back to the desk's own channel.
    let mut want = hex("DFD3D31F90D4524C4159DC");
    want.extend((0..40).flat_map(|n| [0xA0, n]).chain((0..16).flat_map(|n| [0xA2, n])));
    want.extend(hex("DEDFD1"));
    assert_eq!(meters.subscribe(8080), want);
    assert_eq!(meters.subscribe(0xDFDF)[..8], hex("DFD3D3DFDEDFDED4"), "a DF in the port is escaped");
    assert_eq!(wing_meters::renew(), hex("DFD3D4524C4159DFD1"));

    let mut packet = b"RLAY".to_vec();
    packet.extend(vec![0x80; 56 * 16]);
    packet[4..8].copy_from_slice(&hex("F600F380"));
    packet[4 + 40 * 16..][..8].copy_from_slice(&hex("00000000FA00FA01"));
    let got: Vec<(&str, f64)> = meters.read(&packet).unwrap().collect();
    assert_eq!((got.len(), got[0], got[40]), (56, ("in1", -10.0), ("mix1", -6.0 + 1.0 / 256.0)));
    assert!(meters.read(&packet[..packet.len() - 1]).is_none(), "cut short");
    assert_eq!(meters.read(&[packet.as_slice(), &[1, 2, 3]].concat()).unwrap().count(), 56, "more than was asked for is ignored");
    packet[0] = b'X';
    assert!(meters.read(&packet).is_none(), "another report");
}

#[test]
fn yamaha_rcp_lines() {
    assert_eq!(yamaha::parse("NOTIFY set MIXER:Current/InCh/Fader/Level 4 0 -1000 \"-10.00\""), Some(Line::Level("in5".into(), -10.0)));
    assert_eq!(yamaha::parse("OK get MIXER:Current/St/Fader/On 0 0 1"), Some(Line::On("main1".into(), true)), "on means unmuted");
    assert_eq!(yamaha::parse("OK get MIXER:Current/InCh/Label/Name 0 0 \"Lead Vox\""), Some(Line::Name("in1".into(), "Lead Vox".into())));
    assert_eq!(yamaha::parse("OK get MIXER:Current/Mix/Label/Color 1 0 \"SkyBlue\""), Some(Line::Colour("mix2".into(), "cyan".into())));
    assert_eq!(yamaha::parse("OK get MIXER:Current/InCh/Fader/Level 0 0 -32768"), Some(Line::Level("in1".into(), OFF_DB)));
    assert_eq!(yamaha::parse("NOTIFY set MIXER:Current/InCh/ToMix/On 2 3 1"), Some(Line::SendOn(3, 4, true)));
    assert_eq!(yamaha::parse("NOTIFY sscurrent_ex scene_a 12"), Some(Line::Scene(12)));
    assert_eq!(yamaha::parse("OK ssinfo_ex scene_a 12 \"Sermon\" \"\" 0"), Some(Line::SceneName(12, "Sermon".into())));
    assert_eq!(yamaha::set_cmd("in", 2, "Label/Name", &Val::Text("A \"b\"")), "set MIXER:Current/InCh/Label/Name 1 0 \"A b\"\n");
    assert_eq!(yamaha::library(m("cl5")), "scene_a");
}

#[test]
fn the_fader_law_and_strip_lists() {
    for db in [10.0, 0.0, -10.0, -30.0, -60.0] {
        assert_eq!(pos_to_db(db_to_pos(Some(db))), db, "{db} dB round trip");
    }
    assert_eq!(pos_to_db(0.0), OFF_DB);
    assert_eq!(strip_list("main1, in1-3, mix9, nope", m("x32")), ["main1", "in1", "in2", "in3", "mix9"]);
    assert_eq!(strip_list("in30-40", m("x32")), ["in30", "in31", "in32"]);
}

/// Only what a desk can do is offered: its own colours, and its MIDI channels up to sixteen.
#[test]
fn colours_and_midi_channels_are_the_desks_own() {
    let desk = |id: &str| relay_module_audio_mixers::models::model(id).unwrap();
    assert!(!desk("x32").colour_choices().contains(&"orange"));
    assert!(!desk("wing").colour_choices().contains(&"white"));
    assert_eq!((desk("sq5").midi_channels(), desk("avantis").midi_channels(), desk("x32").midi_channels()), (16, 12, 0));
    let s = clean_settings(&json!({"desks": [{"model": "sq5", "midi_channel": 16}]}));
    assert_eq!(s["desks"][0]["midi_channel"], json!(16));
}

#[test]
fn settings_are_cleaned() {
    let s = clean_settings(&json!({
        "desks": [{"model": "x32", "host": "10.0.0.5", "name": "FOH"}, {"model": "nope"}, {"model": "avantis", "ahnet": true, "midi_channel": 99}],
        "watchdog": {"on": true, "user_id": 3, "mutes": ["desk1:main1", "desk1:in99", "x:in1"]},
    }));
    let models: Vec<&str> = s["desks"].as_array().unwrap().iter().map(|d| d["model"].as_str().unwrap()).collect();
    assert_eq!(models, ["x32", "avantis"], "unknown models dropped");
    assert_eq!(s["desks"][1]["ahnet"], json!(true), "AH-Net only on Avantis");
    assert_eq!(s["desks"][1]["midi_channel"], json!(12), "a bad MIDI channel is the Avantis's factory one");
    assert_eq!(s["watchdog"]["mutes"], json!(["desk1:main1"]), "watched mutes on strips the desk has");
    assert_eq!(clean_settings(&json!({"desks": [{"model": "x32", "host": "a b"}]}))["desks"][0]["host"], json!(""));
}
