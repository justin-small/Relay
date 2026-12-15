//! Allen & Heath I/O patch from an exported show file (`test_ah_showfile.py`): the Avantis show read the way the desk shows it (two trimmed real exports,
//! Bridge-3 and Bridge-4), Bridge-5 and a dLive show built to the published layout, and refusals that say why.

mod common;

use common::*;
use relay_module_audio_mixers::showfile as sf;
use serde_json::{json, Value};

fn read_ok(data: &[u8]) -> Value {
    sf::read(data).unwrap_or_else(|e| panic!("refused: {e}"))
}

fn refused(why: &str, data: &[u8], words: &[&str]) {
    match sf::read(data) {
        Err(e) => assert!(words.iter().all(|w| e.to_string().contains(w)), "{why}: says why, got {e}"),
        Ok(_) => panic!("{why}: it was read"),
    }
}

#[test]
fn a_bridge_4_avantis_show_as_the_desk_shows_it() {
    let got = read_ok(&fixture("avantis-bridge-4.tar.gz"));
    assert_eq!((&got["family"], &got["firmware"]), (&json!("avantis"), &json!("Bridge-4")));
    assert_eq!(got["inputs"].as_array().unwrap().len(), 63);
    let first = &got["inputs"][0];
    assert_eq!((&first["channel"], &first["name"], &first["named"]), (&json!(1), &json!("Lead"), &json!(true)));
    assert_eq!(first["source"], json!({"kind": "slink", "port": null, "socket": 1, "label": "SLink socket 1"}));
    let unnamed = got["inputs"].as_array().unwrap().iter().find(|i| i["channel"] == json!(5)).unwrap();
    assert_eq!((&unnamed["name"], &unnamed["named"]), (&json!("5"), &json!(false)), "an unnamed strip holds its number");
    assert_eq!(got["outputs"][0], json!({"destination": "Local out 1", "kind": "local", "port": null, "socket": 1, "carries": "Mono Aux 1 (Wedge 1)"}));
    assert_eq!(got["verified"], json!(true));
}

#[test]
fn a_bridge_3_show_with_local_and_io_port_sockets() {
    let got = read_ok(&fixture("avantis-bridge-3.tar.gz"));
    assert_eq!(got["firmware"], json!("Bridge-3"));
    let by = |n: i64| got["inputs"].as_array().unwrap().iter().find(|i| i["channel"] == json!(n)).unwrap().clone();
    assert_eq!([by(1)["source"]["label"].clone(), by(12)["source"]["label"].clone()], [json!("Local XLR 1"), json!("Local XLR 12")]);
    assert_eq!(by(13)["source"], json!({"kind": "io_port", "port": 1, "socket": 1, "label": "I/O Port 1 socket 1"}));
    assert_eq!(by(13)["name"], json!("Kick"));
    assert_eq!((by(57)["source"]["socket"].clone(), by(59)["source"]["socket"].clone()), (json!(60), json!(53)), "the patch can skip sockets");
    let out = |d: &str| got["outputs"].as_array().unwrap().iter().find(|o| o["destination"] == json!(d)).unwrap().clone();
    assert_eq!((out("I/O Port 1 out 1")["carries"].clone(), out("I/O Port 1 out 2")["carries"].clone()), (json!("Main L"), json!("Main R")));
    assert_eq!(out("I/O Port 1 out 4")["carries"], json!("Mono Aux 2 (Wedge 2)"));
    assert_eq!((out("I/O Port 1 out 1")["kind"].clone(), out("I/O Port 1 out 1")["port"].clone()), (json!("io_port"), json!(1)));
}

#[test]
fn source_types() {
    let mut recs = none();
    for (i, r) in [(0, (0, 12)), (1, (0, 13)), (2, (3, 0)), (3, (2, 4)), (4, (0x25, 3)), (5, (0x26, 0)), (6, (0x30, 9))] {
        recs[i] = r;
    }
    let got = read_ok(&show("Bridge-4", &avantis_dat(&recs)));
    let labels: Vec<&str> = got["inputs"].as_array().unwrap().iter().map(|i| i["source"]["label"].as_str().unwrap()).collect();
    assert_eq!(labels, ["Local AES L", "Local AES R", "SLink socket 1", "I/O Port 2 socket 5", "USB 3", "Signal generator", "Source type 0x30 index 9"]);
    assert_eq!(got["inputs"][0]["name"], json!("Vox"), "channel 1 named from the section");
    let mut recs = none();
    let types = [0x09u8, 0x0A, 0x0A, 0x0D, 0x0D, 0x0D, 0x0E, 0x0F, 0x04, 0x05, 0x10, 0x10, 0x1B, 0x19, 0x44];
    let idx = [0u16, 0, 1, 0, 1, 2, 0, 1, 6, 6, 1, 2, 3, 2, 0];
    for k in 0..types.len() {
        recs[1061 + k] = (types[k], idx[k]);
    }
    recs[1077 + 127] = (0x0B, 2);
    recs[1370 + 5] = (0x0C, 3);
    recs[1498 + 39] = (0x04, 0);
    let got = read_ok(&show("Bridge-4", &avantis_dat(&recs)));
    let carries: Vec<&str> = got["outputs"].as_array().unwrap()[..15].iter().map(|o| o["carries"].as_str().unwrap()).collect();
    assert_eq!(
        carries,
        ["Mono Group 1", "Stereo Group 1 L", "Stereo Group 1 R", "Main L", "Main R", "Main M", "Mono Matrix 1", "Stereo Matrix 1 R", "Direct out of input 7", "Insert 1 send of input 7", "PAFL R", "PAFL 2 L", "Monitor bus 4", "FX rack output 3", "type 0x44 index 0"]
    );
    let last = |d: &str| got["outputs"].as_array().unwrap().iter().find(|o| o["destination"] == json!(d)).unwrap()["carries"].clone();
    assert_eq!((last("SLink out 128"), last("I/O Port 2 out 6"), last("ME out 40")), (json!("Mono Aux 3"), json!("Stereo Aux 2 R"), json!("Direct out of input 1 (Vox)")));
}

#[test]
fn a_bridge_5_show_moves_the_io_port_and_me_outputs() {
    let mut recs = vec![(sf::NONE_AVANTIS, 0); sf::AVANTIS_RECORDS_BRIDGE_5];
    recs[0] = (3, 0);
    recs[1061] = (0x0B, 0); // Local out 1 and SLink out 1 stay where they were
    recs[1077] = (0x0B, 1);
    recs[1238] = (0x2A, 0); // one of the new records: not a socket
    recs[1258] = (0x0D, 0);
    recs[1386] = (0x0D, 1);
    recs[1514 + 39] = (0x04, 0);
    let got = read_ok(&show("Bridge-5", &avantis_dat(&recs)));
    assert_eq!((&got["firmware"], &got["inputs"][0]["source"]["label"]), (&json!("Bridge-5"), &json!("SLink socket 1")));
    let outs: Vec<(&str, &str)> = got["outputs"].as_array().unwrap().iter().map(|o| (o["destination"].as_str().unwrap(), o["carries"].as_str().unwrap())).collect();
    assert_eq!(
        outs,
        [("Local out 1", "Mono Aux 1"), ("SLink out 1", "Mono Aux 2"), ("I/O Port 1 out 1", "Main L"), ("I/O Port 2 out 1", "Main R"), ("ME out 40", "Direct out of input 1 (Vox)")]
    );
}

#[test]
fn a_dlive_show() {
    let none4 = [(sf::NONE_DLIVE, 0); 4];
    let with = |first: (u8, u16), rest: (u8, u16)| [first, rest, rest, rest];
    let _ = none4;
    let got = read_ok(&show("14", &dlive_dat(0, [(0, 4), (sf::NONE_DLIVE, 0), (sf::NONE_DLIVE, 0), (sf::NONE_DLIVE, 0)])));
    assert_eq!((&got["family"], &got["firmware"]), (&json!("dlive"), &json!("14")));
    assert_eq!(got["verified"], json!(false), "not yet verified on a real export");
    let rows: Vec<(Value, Value, Value)> = got["inputs"].as_array().unwrap().iter().map(|i| (i["channel"].clone(), i["name"].clone(), i["source"]["label"].clone())).collect();
    assert_eq!(rows, [(json!(1), json!("Pastor"), json!("MixRack socket 5")), (json!(2), json!("2"), json!("MixRack socket 5")), (json!(3), json!("Keys"), json!("MixRack socket 5"))]);
    let got = read_ok(&show("13", &dlive_dat(2, [(0, 0), (3, 9), (sf::NONE_DLIVE, 0), (sf::NONE_DLIVE, 0)])));
    assert_eq!(got["inputs"][0]["source"], json!({"kind": "io_port", "port": 2, "socket": 10, "label": "MixRack I/O Port 2 socket 10"}), "the active source B is the one listed");
    let got = read_ok(&show("14", &dlive_dat(1, with((1, 50), (0, 0)))));
    assert_eq!(got["inputs"][0]["source"]["label"], json!("Surface I/O Port 4 socket 7"));
    let got = read_ok(&show("14", &dlive_dat(1, with((1, 3), (0, 0)))));
    assert_eq!(got["inputs"][0]["source"]["kind"], json!("local"));
}

#[test]
fn a_file_that_is_not_a_readable_show() {
    let b4 = fixture("avantis-bridge-4.tar.gz");
    refused("empty", b"", &["Nothing"]);
    refused("not gzip", b"PK\x03\x04 a zip", &["not a show file", "Qu"]);
    refused("gzip but not a tar", &gz(b"hello"), &["not a show file"]);
    refused("a truncated archive", &b4[..300], &["not a show file"]);
    refused("a tar with no show in it", &targz(&[("readme.txt", b"hi")]), &["no Show/Version.dat", "Qu shows"]);
    let mut big = vec![0x1f, 0x8b];
    big.resize(sf::MAX_UPLOAD + 2, 0);
    refused("too large", &big, &["too large"]);
    refused("a show with no live scene", &targz(&[("Show/Version.dat", b"Bridge-4\n")]), &["no live scene"]);
    refused("another Avantis format", &show("Bridge-6", &avantis_dat(&none())), &["Bridge-6", "Nothing was read"]);
    refused("a Bridge-5 show with the older record count", &show("Bridge-5", &avantis_dat(&none())), &["1830 patch records", "1590"]);
    refused("an unknown format", &show("7", &avantis_dat(&none())), &["not one Relay reads"]);
    refused("a scene alone", &targz(&[("StageBoxScene65535.dat", &avantis_dat(&none()))]), &["which desk"]);
    let mut lone = vec![0u8; 64];
    lone.extend(name_block("Input Channel", &["a".to_owned()]));
    refused("no mapper", &show("Bridge-4", &lone), &["no Channel Mapper"]);
    refused("a different number of records", &show("Bridge-4", &avantis_dat(&none()[..1500])), &["1500 patch records", "1830"]);
    let mut other = vec![0u8; 64];
    let mut p = vec![7u8];
    p.extend(vec![0u8; 100]);
    other.extend(sect("Channel Mapper", &p));
    refused("dLive with another mapper", &show("14", &other), &["patch section Relay does not know"]);
    match sf::walk_limited(&targz(&[("Show/big.dat", &vec![7u8; 100_000])]), 1000) {
        Err(e) => assert!(e.to_string().contains("far more"), "{e}"),
        Ok(_) => panic!("an archive that expands too far was read"),
    }
}

#[test]
fn the_stored_shape() {
    let mut good = read_ok(&fixture("avantis-bridge-3.tar.gz"));
    good["file"] = json!("FOH.tar.gz");
    good["read_at"] = json!(5.0);
    assert_eq!(sf::clean_patch(&good), Some(good.clone()), "a good patch round-trips");
    assert_eq!((sf::clean_patch(&json!("x")), sf::clean_patch(&json!({"family": "qu"})), sf::clean_patch(&Value::Null)), (None, None, None), "junk is dropped");
    let bad = sf::clean_patch(&json!({"family": "dlive", "inputs": [1, {"source": "x"}, {"channel": "9", "source": {"label": 4}}], "outputs": ["x"], "firmware": 7, "verified": "yes"})).expect("cleaned");
    assert_eq!((&bad["firmware"], &bad["verified"], bad["inputs"].as_array().unwrap().len(), &bad["outputs"]), (&json!(""), &json!(true), 1, &json!([])), "bad rows are cleaned");
}
