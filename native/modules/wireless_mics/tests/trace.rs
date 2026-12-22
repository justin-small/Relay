//! The receivers' connectors and signal path hops (#931).

use relay_module_wireless_mics::trace::{connectors, hops};
use serde_json::json;

#[test]
fn each_channel_runs_to_its_output_and_to_dante_at_the_same_address() {
    let settings = json!({"receivers": [{"id": "r1", "name": "Rack", "host": "10.0.0.9", "channels": 2}]});
    let ports = connectors(&settings);
    assert_eq!((&ports["ports"][0]["key"], &ports["ports"][0]["items"][1]["key"]), (&json!("shure:r1"), &json!("out2")));

    let cards = [
        json!({"key": "r1:1", "source": "shure", "channel": 1, "name": "Vox", "online": true, "present": true, "muted": false}),
        json!({"key": "r1:2", "source": "shure", "channel": 2, "name": "Host", "online": true, "present": true, "muted": true}),
    ];
    let got = hops(&settings, &cards, &[]);
    assert_eq!(got.len(), 2);
    assert_eq!((&got[0]["to"]["port"], &got[0]["state"], &got[1]["state"]), (&json!(["shure:r1", "out1"]), &json!("ok"), &json!("muted")));

    let dante = [json!({"key": "ulxd", "name": "ULXD", "ips": ["10.0.0.9"], "transmit": ["Band", "One", "Two"], "names": {"1": "One", "2": "Two", "3": "Band"}})];
    let got = hops(&settings, &cards, &dante);
    let on_dante: Vec<_> = got.iter().filter(|h| h["by"] == "same address on Dante").collect();
    assert_eq!((&on_dante[0]["to"]["end"], &on_dante[0]["state"]), (&json!(["dante", "ulxd:tx:One"]), &json!("unknown")));
    assert_eq!(on_dante[1]["state"], "muted");

    let down = [json!({"key": "r1:1", "source": "shure", "channel": 1, "name": "Vox", "online": false})];
    assert_eq!(hops(&settings, &down, &[])[0]["state"], "offline");
}
