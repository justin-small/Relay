//! The signal path's Dante hops (#931).

use std::collections::BTreeSet;

use relay_module_dante::trace::hops;
use serde_json::{json, Value};

#[test]
fn each_subscription_is_a_hop_and_a_fault_is_said_on_it() {
    let devices = [
        json!({"key": "box", "name": "Box", "ips": ["10.0.0.5"], "reachable": true, "transmit": ["Kick"], "subscriptions": []}),
        json!({"key": "gone", "name": "Gone", "ips": [], "reachable": false, "transmit": ["Talk"], "subscriptions": []}),
        json!({"key": "pc", "name": "PC", "ips": ["10.0.0.60"], "reachable": true, "transmit": [], "subscriptions": [
            {"channel": 1, "source": "kick@BOX", "status": "ok"},
            {"channel": 2, "source": "Talk@Gone", "status": "ok"},
            {"channel": 3, "source": "Snare@Box", "status": "unresolved"},
            {"channel": 4, "source": "", "status": "none"},
        ]}),
    ];
    let got = hops(&devices, &BTreeSet::from(["10.0.0.60".to_owned()]));
    let into = |channel: i64| got.iter().find(|h| h["to"]["id"] == format!("dante:rx:pc:{channel}")).unwrap();
    let state = |h: &Value| h["state"].as_str().unwrap().to_owned();

    assert_eq!((&into(1)["from"]["end"], state(into(1))), (&json!(["dante", "box:tx:Kick"]), "ok".to_owned()));
    assert_eq!(state(into(2)), "offline");
    assert_eq!((state(into(3)), &into(3)["from"]["name"]), ("broken".to_owned(), &json!("Snare@Box")));
    assert_eq!((state(into(4)), &into(4)["from"]["name"]), ("broken".to_owned(), &json!("Nothing subscribed")));
    assert_eq!(got.iter().filter(|h| h["to"]["name"] == "Relay's input").count(), 4, "{got:?}");

    // Elsewhere an empty receive channel is on no path, and nothing goes into Relay.
    let elsewhere = hops(&devices, &BTreeSet::new());
    assert_eq!(elsewhere.len(), 3, "{elsewhere:?}");
}
