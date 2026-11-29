//! The Boards widgets and the hooks other modules call, with no NDI runtime.

use relay_module_ndi::widgets::{data, definitions};
use serde_json::json;

fn sources() -> Vec<serde_json::Value> {
    vec![
        json!({"name": "CAM A (HDMI)", "machine": "CAM A", "source": "HDMI", "online": true, "width": 1920, "height": 1080, "fps": 29.97}),
        json!({"name": "Old/Box", "machine": "Old", "source": "", "online": false, "width": 0, "height": 0, "fps": 0}),
    ]
}

#[test]
fn four_widgets_and_the_source_choices() {
    let defs = definitions(&sources());
    let types: Vec<&str> = defs.iter().map(|d| d["type"].as_str().unwrap()).collect();
    assert_eq!(types, ["ndi.summary", "ndi.sources", "ndi.source", "ndi.view"]);
    assert_eq!(defs[2]["fields"][0]["options"], json!([["CAM A (HDMI)", "CAM A (HDMI)"], ["Old/Box", "Old/Box"]]));
}

#[test]
fn what_each_widget_shows() {
    let items = vec![
        json!({"id": "a", "type": "ndi.summary"}),
        json!({"id": "b", "type": "ndi.sources"}),
        json!({"id": "c", "type": "ndi.source", "props": {"source": "CAM A (HDMI)"}}),
        json!({"id": "d", "type": "ndi.view", "props": {"source": "CAM A (HDMI)"}}),
        json!({"id": "e", "type": "ndi.view", "props": {"source": "Old/Box"}}),
        json!({"id": "f", "type": "ndi.source", "props": {"source": "nope"}}),
        json!({"id": "g", "type": "other.thing"}),
    ];
    let tally = json!({"CAM A (HDMI)": 2});
    let out = data(&items, &sources(), &tally, &[json!({"n": 2, "program": false, "preview": true})]);
    assert_eq!(out["a"]["lines"], json!(["1 online", "1 offline"]));
    assert_eq!(out["b"]["rows"][0], json!({"text": "CAM A (HDMI) 1920x1080 29.97 fps", "current": true}));
    assert_eq!(out["b"]["rows"][1], json!({"text": "Old/Box (offline)", "current": false}));
    assert_eq!(out["c"]["lines"], json!(["HDMI", "Online", "1920x1080 29.97 fps"]));
    assert_eq!(out["d"], json!({"image": "/ndi/stream/CAM%20A%20%28HDMI%29", "note": "", "tally": "preview"}));
    assert_eq!(out["e"]["note"], "Offline");
    assert_eq!(out["f"]["lines"], json!(["Not found"]));
    assert!(out.get("g").is_none(), "another module's item is not ours to answer");
    let program = data(&items[3..4], &sources(), &tally, &[json!({"n": 2, "program": true, "preview": true})]);
    assert_eq!(program["d"]["tally"], "program");
    let nothing = data(&items[..2], &[], &tally, &[]);
    assert_eq!(nothing["a"]["lines"], json!(["No sources found"]));
    assert_eq!(nothing["b"]["rows"], json!([{"text": "No sources found"}]));
}

#[test]
fn while_ndi_is_not_running_the_hooks_say_nothing_and_a_dropped_service_does_nothing() {
    use relay_core::ndi::NdiHooks;
    use relay_core::{Host, Shutdown};
    use relay_module_ndi::hooks::Hooks;
    use relay_module_ndi::service::Service;
    use std::sync::Arc;

    let service = Arc::new(Service::new(Host::new(Shutdown::new()), json!({})));
    let hooks = Hooks(Arc::downgrade(&service));
    assert!(hooks.sources().is_empty());
    assert!(hooks.subscribe("CAM", Arc::new(|_| {})).is_none(), "nothing to receive from while NDI is off");
    assert!(hooks.register_output("Program", 1280, 720, 30.0).is_none());
    assert_eq!(service.board_data(&[json!({"id": "a", "type": "ndi.summary"})])["a"]["lines"], json!(["No sources found"]));
    drop(service);
    assert!(hooks.subscribe("CAM", Arc::new(|_| {})).is_none() && hooks.register_output("P", 1, 1, 30.0).is_none(), "a hook kept past the module does nothing");
}

#[test]
fn the_edges_of_what_a_widget_says() {
    let one = |fps: f64| vec![json!({"name": "A", "machine": "A", "source": "", "online": true, "width": 1280, "height": 720, "fps": fps})];
    let row = |s: &[serde_json::Value]| data(&[json!({"id": "b", "type": "ndi.sources"})], s, &json!({}), &[])["b"]["rows"][0]["text"].clone();
    assert_eq!(row(&one(0.0)), "A 1280x720", "no rate, no fps");
    assert_eq!(row(&one(25.0)), "A 1280x720 25 fps");
    let two_up = vec![one(30.0)[0].clone(), json!({"name": "B", "online": true})];
    let summary = |s: &[serde_json::Value]| data(&[json!({"id": "a", "type": "ndi.summary"})], s, &json!({}), &[])["a"]["lines"].clone();
    assert_eq!(summary(&two_up), json!(["2 online", "None offline"]));
    let mixed = vec![one(30.0)[0].clone(), json!({"name": "B", "online": false}), json!({"name": "C", "online": false})];
    assert_eq!(summary(&mixed), json!(["1 online", "2 offline"]));
    let view = |cams: &[serde_json::Value], tally: serde_json::Value| data(&[json!({"id": "v", "type": "ndi.view", "props": {"source": "A"}})], &one(30.0), &tally, cams)["v"]["tally"].clone();
    assert_eq!(view(&[json!({"n": 2, "program": false, "preview": false})], json!({"A": 2})), "", "a camera on neither shows nothing");
    assert_eq!(view(&[json!({"n": 0, "program": true})], json!({})), "", "no camera number is not camera 0");
}
