//! The NDI signal path hops (#931).

use relay_module_ndi::trace::hops;
use serde_json::json;

#[test]
fn multiviews_router_faults_and_a_routed_outputs_own_source() {
    let sources = [json!({"name": "CAM (one)", "online": true}), json!({"name": "RELAY (Lobby)", "online": true}), json!({"name": "CAM (two)", "online": false})];
    let routes = [
        json!({"id": "a", "name": "Lobby", "ndi": "Lobby", "source": "CAM (two)", "error": ""}),
        json!({"id": "b", "name": "Hall", "ndi": "Hall", "source": "CAM (one)", "error": "boom"}),
    ];
    let multiviews = [json!({"id": "m", "name": "Wall", "boxes": [
        {"kind": "source", "source": "CAM (one)"}, {"kind": "source", "source": "CAM (two)"}, {"kind": "clock", "source": ""}, {"kind": "source", "source": "pro:slide"},
    ]})];
    let got = hops(&sources, &routes, &multiviews);
    let found = |from: &str, to: &str| got.iter().find(|h| h["from"]["name"] == from && h["to"]["name"] == to).map(|h| h["state"].as_str().unwrap().to_owned());

    assert_eq!(found("CAM (two)", "Lobby").as_deref(), Some("offline"));
    assert_eq!(found("CAM (one)", "Hall").as_deref(), Some("broken"));
    assert!(!got.iter().any(|h| h.to_string().contains("boom")), "the error's own text is not passed on");
    assert_eq!(found("Lobby", "RELAY (Lobby)").as_deref(), Some("ok"));
    assert_eq!(found("CAM (one)", "Wall").as_deref(), Some("ok"));
    assert_eq!(found("CAM (two)", "Wall").as_deref(), Some("offline"));
    assert_eq!(got.len(), 5, "{got:?}");
}
