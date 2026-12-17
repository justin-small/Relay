//! What `tests/test_unifi.py` checked without a console: cleaning what an admin types, the readings over recorded answers, and presence.

mod fake;

use fake::{changes, devices, flows, health, v2_client, AP, CAM, PHONE, SW, TV};
use relay_module_unifi::controller::{client_from_integration, client_from_legacy, client_from_v2};
use relay_module_unifi::presence::Presence;
use relay_module_unifi::readings;
use relay_module_unifi::settings::{clean, clean_fingerprint, clean_host, clean_mac, public, show_fingerprint};
use serde_json::{json, Value};

fn clients() -> Vec<Value> {
    fake::clients().iter().filter_map(client_from_v2).collect()
}

#[test]
fn what_an_admin_types_is_cleaned() {
    assert_eq!(clean_host(&json!("https://192.168.1.1/network/default/dashboard")), "192.168.1.1", "a pasted console URL");
    assert_eq!(clean_host(&json!("unifi.local:8443")), "unifi.local", "host:port");
    assert_eq!(clean_host(&json!("[fe80::1]")), "fe80::1", "an IPv6 address");
    assert_eq!(clean_host(&json!("not a host!")), "", "nonsense");
    assert_eq!(clean_host(&json!("HTTPS://User@Unifi.Local:8443/x")), "unifi.local", "the user part and the case go");
    let fp = "AB".repeat(32);
    assert_eq!(clean_fingerprint(&json!(show_fingerprint(&fp))), fp, "fingerprint with colons");
    assert_eq!(clean_fingerprint(&json!("AB:CD")), "", "a short fingerprint");
    assert_eq!(clean_mac(&json!("AA-BB-CC-00-00-01")), PHONE, "MAC from dashes");
    assert_eq!(clean_mac(&json!("aabb.cc00.0001")), PHONE, "MAC from dots");
    assert_eq!(clean_mac(&json!("aa:bb")), "", "not a MAC");
    let s = clean(&json!({"host": "https://10.0.0.1", "port": "x", "site": "de fault!", "poll_s": 1, "away_s": 99999, "api_key": " k ", "probe_target": ""}));
    assert_eq!((&s["host"], &s["port"], &s["site"], &s["poll_s"], &s["away_s"], &s["api_key"], &s["probe_target"]), (&json!("10.0.0.1"), &json!(443), &json!("default"), &json!(10), &json!(3600), &json!("k"), &json!("1.1.1.1")));
    let p = public(&json!({"api_key": "k", "password": "p", "fingerprint": "AB".repeat(32), "host": "h"}));
    assert!(p.get("api_key").is_none() && p.get("password").is_none(), "public() hides the key and the password");
    assert!(p["api_key_set"] == json!(true) && p["password_set"] == json!(true));
    assert_eq!(p["fingerprint"], json!(show_fingerprint(&"AB".repeat(32))), "the fingerprint as the console shows it");
    let defaults = clean(&json!({}));
    let keys: Vec<&str> = defaults.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(keys, ["host", "port", "site", "api_key", "fingerprint", "username", "password", "probe_target", "poll_s", "away_s"], "the keys config.json holds, in order");
    assert_eq!(clean(&json!({"port": 0})), clean(&json!({})), "a zero port is the default one, as Python's `or 443`");
    assert_eq!(clean(&json!({"poll_s": "45", "away_s": 61.9}))["poll_s"], json!(45), "a number as text");
    assert_eq!(clean(&json!({"away_s": 61.9}))["away_s"], json!(61), "a float is cut toward zero");
}

#[test]
fn clients_are_read_from_each_api() {
    let v2 = client_from_v2(&v2_client(PHONE, "Pat's iPhone", "192.168.1.20", false, None, "Pats-IPhone", AP)).unwrap();
    assert_eq!((&v2["name"], &v2["hostname"], &v2["model"], &v2["ssid"], &v2["signal"], &v2["rx_bps"], &v2["tx_bps"]), (&json!("Pat's iPhone"), &json!("pats-iphone"), &json!("Apple iPhone 13"), &json!("Church"), &json!(-58), &json!(8000), &json!(4000)));
    let tv = client_from_v2(&v2_client(TV, "Lobby TV", "192.168.1.21", true, Some(2), "", SW)).unwrap();
    assert_eq!((&tv["wired"], &tv["uplink"], &tv["port"], &tv["ssid"], &tv["signal"]), (&json!(true), &json!(SW), &json!(2), &json!(""), &Value::Null), "a wired client's switch and port");
    assert!(client_from_v2(&json!({"mac": "nope"})).is_none() && client_from_v2(&json!("x")).is_none());
    let private = client_from_v2(&v2_client("02:00:00:00:00:01", "Pat", "1.2.3.4", false, None, "", AP)).unwrap();
    assert_eq!(private["private"], json!(true), "a locally administered address is a private Wi-Fi address");
    let legacy = client_from_legacy(&json!({"mac": TV, "ip": "1.2.3.4", "is_wired": true, "sw_mac": SW, "sw_port": 3, "vlan": 20, "is_locally_administered": false})).unwrap();
    assert_eq!((&legacy["uplink"], &legacy["port"], &legacy["vlan"]), (&json!(SW), &json!(3), &json!(20)));
    let integration = client_from_integration(&json!({"macAddress": "AA:BB:CC:00:00:09", "ipAddress": "1.2.3.5", "name": "Cam", "type": "WIRED", "uplinkDeviceId": "ABC", "access": {"type": "GUEST"}})).unwrap();
    assert_eq!((&integration["mac"], &integration["wired"], &integration["uplink"], &integration["guest"]), (&json!("aa:bb:cc:00:00:09"), &json!(true), &json!("abc"), &json!(true)));
}

#[test]
fn presence_makes_joins_roams_and_leaves() {
    let mut pr = Presence::new();
    let a = json!({"mac": PHONE, "uplink": AP, "port": null});
    let kinds = |e: Vec<Value>| e.iter().map(|e| e["kind"].as_str().unwrap().to_owned()).collect::<Vec<_>>();
    assert!(pr.update(std::slice::from_ref(&a), 0.0, 300.0).is_empty(), "the first read makes no joins");
    assert_eq!(kinds(pr.update(&[a.clone(), json!({"mac": TV, "uplink": SW, "port": 2})], 30.0, 300.0)), ["join"], "a new client joins");
    let roam = pr.update(&[a.clone(), json!({"mac": TV, "uplink": SW, "port": 4})], 60.0, 300.0);
    assert_eq!(kinds(roam.clone()), ["roam"], "moving port is a roam");
    assert_eq!((&roam[0]["from_port"], &roam[0]["port"]), (&json!(2), &json!(4)));
    assert!(pr.update(std::slice::from_ref(&a), 90.0, 300.0).is_empty(), "missing for a while is not a leave yet");
    assert!(pr.online().iter().any(|c| c["mac"] == json!(TV)), "still online while missing");
    assert!(pr.update(&[a.clone(), json!({"mac": TV, "uplink": SW, "port": 4})], 120.0, 300.0).is_empty(), "back within the grace: nothing");
    pr.update(std::slice::from_ref(&a), 150.0, 300.0);
    assert_eq!(kinds(pr.update(std::slice::from_ref(&a), 460.0, 300.0)), ["leave"], "gone past the grace: a leave");
    let heard = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink = std::sync::Arc::clone(&heard);
    let id = pr.listen(move |e| sink.lock().unwrap().push(e["mac"].as_str().unwrap().to_owned()));
    pr.update(&[a.clone(), json!({"mac": CAM})], 500.0, 300.0);
    pr.unlisten(id);
    pr.update(&[a.clone(), json!({"mac": CAM}), json!({"mac": TV})], 530.0, 300.0);
    assert_eq!(*heard.lock().unwrap(), [CAM], "listeners hear events until stopped");
    pr.set(PHONE, "ip", json!("192.168.1.20"));
    assert_eq!(pr.by_ip("192.168.1.20").unwrap()["mac"], json!(PHONE), "by address");
    assert!(pr.by_ip("").is_none() && pr.by_ip("9.9.9.9").is_none());
    assert!(pr.events.len() <= 300 && pr.events[0]["kind"] == json!("join"), "newest first");
}

#[test]
fn the_controllers_answers_become_what_the_page_shows() {
    let net = readings::internet(&health());
    assert_eq!((&net["status"], &net["latency_ms"], &net["drops"], &net["availability"], &net["down_bps"]), (&json!("ok"), &json!(21.0), &json!(2.0), &json!(99.5), &json!(2_000_000.0)), "internet now");
    assert_eq!(net["monitors"][0]["target"], json!("1.1.1.1"));
    let c = clients();
    let g = readings::gear(&devices(), &c, &std::collections::BTreeMap::default());
    assert_eq!(g.iter().map(|x| x["kind"].as_str().unwrap()).collect::<Vec<_>>(), ["gateway", "switch", "access point"], "gateway first, then switch, then AP");
    let mut gateway = devices()[0].clone();
    gateway["ip"] = json!("203.0.113.7");
    assert_eq!(readings::gear(std::slice::from_ref(&gateway), &c, &std::collections::BTreeMap::default())[0]["ip"], json!("203.0.113.7"), "no LAN address: its only one");
    gateway["lan_ip"] = json!("10.10.0.1");
    assert_eq!(readings::gear(&[gateway], &c, &std::collections::BTreeMap::default())[0]["ip"], json!("10.10.0.1"), "a gateway is at its LAN address, not the one on the internet");
    let sw = &g[1];
    assert_eq!(sw["update"], json!("2.1.7"), "firmware update");
    assert_eq!(sw["ports"][1]["client"], json!("Lobby TV"), "who is on the port");
    assert!(sw["ports"][1]["warn"].as_str().unwrap().contains("100 Mbps"), "100 Mbps on a gigabit port is a warning");
    assert!(sw["ports"][0]["warn"].as_str().unwrap().contains("81% used"), "an uplink 81% full is a warning");
    assert_eq!((&sw["ports"][1]["poe_w"], &sw["poe_w"]), (&json!(4.2), &json!(4.2)), "PoE draw");
    assert_eq!(sw["uplink"]["to"], json!("Office gateway"));
    let mut worse = devices()[1].clone();
    worse["port_table"][2]["rx_errors"] = json!(25);
    let g2 = readings::gear(&[worse], &c, &readings::counters(&g));
    assert!(g2[0]["ports"][2]["warn"].as_str().unwrap().contains("20 new errors"), "rising errors are a warning");
    let w = readings::wifi(&g, &c, &[json!({"channel": 11, "is_ubnt": false}), json!({"channel": 11, "is_ubnt": true})]);
    let ng = &w["radios"][0];
    assert_eq!((&ng["warn"].as_str().unwrap()[..13], &ng["neighbours"], &ng["satisfaction"]), ("Channel 11 is", &json!(1), &Value::Null), "a busy channel, neighbours not counting our own");
    assert_eq!(w["weak"][0]["signal"], json!(-58));
    let ch = readings::changes(changes()["data"].as_array().unwrap());
    assert_eq!(ch[0]["text"], json!("Pat Admin made a change to name in Church wifi settings."), "the change log, newest first, as sentences");
    assert_eq!((&ch[1]["change"], &ch[1]["text"]), (&json!(false), &json!("Pat Admin accessed UniFi Network using the web. Source IP: 192.168.1.9")), "a sign-in");
    let av = readings::av(flows()["data"].as_array().unwrap(), &c, 300.0);
    let kinds = |mac: &str| av.iter().find(|x| x["mac"] == json!(mac)).map(|x| x["kinds"].clone());
    assert_eq!((kinds(CAM), kinds(PHONE)), (Some(json!(["ndi"])), Some(json!(["ndi"]))), "NDI on both ends of the flow");
    assert_eq!(kinds(TV), Some(json!(["ptp"])), "PTP clocking");
    let cam = av.iter().find(|x| x["mac"] == json!(CAM)).unwrap();
    assert_eq!((cam["bps"].as_f64().unwrap() / 1e6).round(), 100.0, "an NDI stream's rate");
    let st = readings::speedtests(&[json!({"time": 1_700_000_000_000i64, "xput_download": 900.0})]);
    assert_eq!(st[0]["down_mbps"], json!(900.0), "speed tests");
}

#[test]
fn flows_are_told_apart_by_their_ports() {
    use readings::flow_kind;
    assert_eq!(flow_kind("UDP", Some(319), None), "ptp");
    assert_eq!(flow_kind("UDP", Some(8700), Some(1)), "dante");
    assert_eq!(flow_kind("UDP", Some(14400), None), "dante", "an audio flow");
    assert_eq!(flow_kind("TCP", None, Some(5961)), "ndi");
    assert_eq!(flow_kind("TCP", Some(8700), None), "", "Dante is UDP only");
    assert_eq!(flow_kind("ICMP", Some(5961), None), "");
}

#[test]
fn the_change_log_fills_its_templates_and_drops_what_it_cannot_fill() {
    let rows = [json!({"key": "X", "message": "{ADMIN} changed ({OBJECT}) {SETTING_NAME}  today . Source IP: {IP}", "meta": {"actor": "Pat"}, "timestamp": 1000})];
    let ch = readings::changes(&rows);
    assert_eq!(ch[0]["text"], json!("Pat changed   today."), "an empty bracket goes (its neighbours' spaces stay, as Python's regexes leave them), a space before a stop goes, and the missing address too");
}
